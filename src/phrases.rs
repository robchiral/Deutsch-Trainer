//! Ausdrücke: phrase cards written automatically from the learner's own mistakes. A strong model picks the reusable
//! phrases that were translated literally and writes English → German cards, a second call solves them blind, and only
//! confirmed, non-duplicate cards join Ausdrücke – a few per day, scheduled by FSRS like every other form.

use std::collections::HashSet;
use std::sync::atomic::{AtomicI64, Ordering};

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

use crate::prompts::{self, PhraseDraft, PhraseDrafts, PhraseSolutions};
use crate::{Shared, ai, db, forms, fsrs, text, util};

/// Mistakes older than this are not turned into cards any more.
const WINDOW_SECS: i64 = 30 * 86_400;
/// New automatic cards per learning day; the rest waits.
const PER_DAY: usize = 3;
/// New cards are only written while fewer than this many wait, so they stay close to the latest mistakes.
const MAX_WAITING: usize = 2 * PER_DAY;
/// Against an ever-growing pile: while this many automatic cards are still being learned, none are written or released.
const MAX_LEARNING: usize = 10;
/// A card counts as being learned until its interval reaches three weeks.
const LEARNED_SECS: i64 = 21 * 86_400;
/// Mistakes per call.
const BATCH: usize = 14;
/// Few new mistakes wait for more, unless no card is waiting.
const MIN_BATCH: usize = 4;
const RETRY_SECS: i64 = 30 * 60;
const INFLIGHT: &str = "phrase_cards";
static FAILED_AT: AtomicI64 = AtomicI64::new(0);

/// Error tags that can hide a literally translated expression (pure grammar is trained in Üben and Fehler).
const TAGS_SQL: &str = "('wortwahl', 'verben-praeposition', 'adjektive-praeposition', 'nomen-praeposition', \
    'funktionsverbgefuege', 'lokale-praepositionen', 'temporale-praepositionen')";

/// One mistake that has not been looked at yet.
struct Source {
    id: i64,
    wrong: String,
    right: String,
    note: String,
    answer: String,
    english: String,
    /// The same correction was needed before (also longer ago or already practised).
    repeated: bool,
}

impl Source {
    fn key(&self) -> String {
        format!("E{}", self.id)
    }

    fn line(&self, rejected: Option<&str>) -> String {
        let mut own = crate::error_practice::extract_sentence(&self.answer, &self.wrong);
        if own.is_empty() {
            own = crate::error_practice::truncate_chars(&self.answer, 220);
        }
        let mut line = format!("{} | {} → {} | {} | {own} | {}", self.key(), self.wrong, self.right, self.english, self.note);
        if self.repeated {
            line.push_str(" | REPEATED");
        }
        if let Some(reason) = rejected {
            line.push_str(&format!(" | PREVIOUS CARD REJECTED, write a clearer one or none: {reason}"));
        }
        line
    }
}

/// Newest unseen mistakes, with the English source sentence for Rückübersetzung. Only real corrections: the "Idiomatischer"
/// suggestions (`improvements`) improve wording that was fine and are practised in Gezielt üben.
fn collect(conn: &Connection, now: i64) -> Result<Vec<Source>> {
    let sql = format!(
        "SELECT e.id, e.wrong, e.correct, e.explanation, a.answer, COALESCE(c.english, '')
         FROM errors e JOIN attempts a ON a.id = e.attempt_id LEFT JOIN chunks c ON a.kind = 'translate' AND c.id = a.ref_id
         WHERE e.created_at >= ?1 AND a.kind IN {kinds} AND e.tag IN {TAGS_SQL} AND TRIM(e.wrong) <> '' AND TRIM(e.correct) <> ''
           AND COALESCE(json_extract(a.feedback, '$.local'), 0) = 0
           AND NOT EXISTS (SELECT 1 FROM phrase_log l WHERE l.kind = 'error' AND l.source_id = e.id)
         ORDER BY e.created_at DESC, e.id LIMIT ?2",
        kinds = db::FREE_KINDS_SQL
    );
    let mut stmt = conn.prepare(&sql)?;
    // Same wrong or same right wording in another answer ("Das ist warum" three times in a month).
    let mut before = conn.prepare(&format!(
        "SELECT EXISTS (SELECT 1 FROM errors e JOIN attempts a ON a.id = e.attempt_id
            WHERE a.kind IN {kinds} AND a.answer <> ?1
              AND (LOWER(e.wrong) = LOWER(?2) OR LOWER(e.correct) = LOWER(?3)
                   OR (LENGTH(?2) > 7 AND INSTR(LOWER(a.answer), LOWER(?2)) > 0)))",
        kinds = db::FREE_KINDS_SQL
    ))?;
    let rows = stmt.query_map(params![now - WINDOW_SECS, BATCH as i64], |r| {
        Ok(Source {
            repeated: false,
            id: r.get(0)?,
            wrong: r.get(1)?,
            right: r.get(2)?,
            note: r.get(3)?,
            answer: r.get(4)?,
            english: r.get(5)?,
        })
    })?;
    let mut out: Vec<Source> = rows.collect::<rusqlite::Result<_>>()?;
    for s in &mut out {
        s.repeated = before.query_row(params![s.answer, s.wrong.trim(), s.right.trim()], |r| r.get(0))?;
    }
    Ok(out)
}

fn count_waiting(conn: &Connection) -> Result<usize> {
    Ok(conn.query_row("SELECT COUNT(*) FROM vocab WHERE auto_at = 0 AND archived_at IS NULL", [], |r| r.get::<_, i64>(0))? as usize)
}

/// How many more automatic cards may join before `MAX_LEARNING` are being learned at the same time.
fn free_slots(conn: &Connection) -> Result<usize> {
    let learning: i64 = conn.query_row(
        "SELECT COUNT(*) FROM vocab v LEFT JOIN form_cards f ON f.form_id = ?1 || ':' || v.id
         WHERE v.auto_at > 0 AND v.archived_at IS NULL AND COALESCE(f.state = ?2 AND f.due - f.last_review >= ?3, 0) = 0",
        params![forms::VOCAB_SET, fsrs::REVIEW, LEARNED_SECS],
        |r| r.get(0),
    )?;
    Ok(MAX_LEARNING.saturating_sub(learning as usize))
}

/// Whether a mistake already became a phrase card (then Gezielt üben does not repeat it).
pub fn has_card(conn: &Connection, kind: &str, source_id: i64) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT vocab_id FROM phrase_log WHERE kind = ?1 AND source_id = ?2")?
        .query_row(params![kind, source_id], |r| r.get::<_, Option<i64>>(0))
        .optional()?
        .flatten()
        .is_some())
}

/// Releases waiting cards into Üben, at most `PER_DAY` per learning day and only into free slots; phrases missed most
/// often come first.
pub fn release_due(conn: &Connection, now: i64) -> Result<usize> {
    if count_waiting(conn)? == 0 {
        return Ok(0);
    }
    let day_start = util::day_bounds(now).0;
    let today: i64 = conn.query_row("SELECT COUNT(*) FROM vocab WHERE auto_at >= ?1", [day_start], |r| r.get(0))?;
    let left = (PER_DAY as i64 - today).clamp(0, free_slots(conn)? as i64);
    if left == 0 {
        return Ok(0);
    }
    db::with_tx(conn, || {
        let mut stmt = conn.prepare(
            "SELECT v.id FROM vocab v WHERE v.auto_at = 0 AND v.archived_at IS NULL
             ORDER BY (SELECT COUNT(*) FROM phrase_log l WHERE l.vocab_id = v.id) DESC, v.id LIMIT ?1",
        )?;
        let ids: Vec<i64> = stmt.query_map([left], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        for id in &ids {
            conn.execute("UPDATE vocab SET auto_at = ?2 WHERE id = ?1", params![id, now])?;
            db::flag_form(conn, &format!("{}:{id}", forms::VOCAB_SET))?;
        }
        Ok(ids.len())
    })
}

/// Up to `n` of the learner's difficult phrases for the daily sentences: automatic cards at random, else recent mistakes.
pub fn seeds(conn: &Connection, now: i64, n: usize) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT de FROM vocab WHERE auto_at > 0 AND archived_at IS NULL ORDER BY RANDOM() LIMIT ?1")?;
    let mut out: Vec<String> = stmt.query_map([n as i64], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    if out.len() < n {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT e.correct || ' (nicht: ' || e.wrong || ')' FROM errors e JOIN attempts a ON a.id = e.attempt_id
             WHERE a.kind = 'translate' AND e.tag = 'wortwahl' AND e.created_at >= ?1 AND TRIM(e.wrong) <> '' ORDER BY RANDOM() LIMIT ?2",
        )?;
        let more: Vec<String> =
            stmt.query_map(params![now - WINDOW_SECS, (n - out.len()) as i64], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        out.extend(more);
    }
    Ok(out)
}

/// Comparable form of a label: "sich an etw. (Akk.) gewöhnen" = "gewöhnen an".
fn label_key(label: &str) -> String {
    const SKIP: [&str; 24] = [
        "sich", "etw", "etwas", "jmd", "jmdn", "jmdm", "jemand", "jemanden", "jemandem", "akk", "dat", "gen", "akkusativ", "dativ",
        "der", "die", "das", "ein", "eine", "einen", "zu", "tun", "nicht", "sein",
    ];
    let plain: String = label.split('(').enumerate().map(|(i, p)| if i == 0 { p } else { p.split_once(')').map_or("", |x| x.1) }).collect();
    let mut words: Vec<String> = text::word_tokens(&plain).into_iter().filter(|w| !SKIP.contains(&w.as_str())).collect();
    words.sort();
    words.join(" ")
}

/// Everything the learner already has (all form lists, own and waiting cards) or has thrown away. Cards that were
/// learned and set aside are left out on purpose: missing the phrase again brings it back.
struct Known {
    labels: Vec<String>,
    keys: HashSet<String>,
    /// Accepted answers of phrase cards; the gaps of the form lists often hold only a verb or an ending.
    answers: HashSet<String>,
}

impl Known {
    fn load(conn: &Connection, forms: &forms::Forms) -> Result<Self> {
        let mut known = Self { labels: Vec::new(), keys: HashSet::new(), answers: HashSet::new() };
        for f in forms.all.iter().filter(|f| f.kind == "satz" || f.kind == "rektion") {
            known.add(&f.label(), &[]);
            known.keys.insert(label_key(&f.stichwort));
        }
        for v in db::vocab_list(conn)?.into_iter().filter(|v| !v.archived) {
            known.add(&v.de, &v.antworten);
        }
        let mut stmt = conn.prepare("SELECT de FROM phrase_rejects")?;
        for de in stmt.query_map([], |r| r.get::<_, String>(0))? {
            known.add(&de?, &[]);
        }
        known.keys.remove("");
        Ok(known)
    }

    fn add(&mut self, label: &str, answers: &[String]) {
        self.labels.push(label.to_string());
        self.keys.insert(label_key(label));
        self.answers.extend(answers.iter().map(|a| prompts::fill_key(a)).filter(|a| a.chars().count() >= 6));
    }

    fn duplicate(&self, d: &PhraseDraft) -> bool {
        let key = label_key(&d.de);
        self.keys.contains(&key) || d.antworten.first().is_some_and(|a| self.answers.contains(&prompts::fill_key(a)))
    }
}

/// Drafts cards for `lines`, checks them and has them solved blind. Returns confirmed cards and rejected ones with the reason.
async fn write_cards(st: &Shared, lines: &[String], known: &mut Known) -> Result<(Vec<PhraseDraft>, Vec<(PhraseDraft, String)>)> {
    let (system, user) = prompts::phrase_cards(&lines.join("\n"), &known.labels.join("; "), MAX_WAITING);
    let drafts: PhraseDrafts = ai::ask_background(st, &system, &user, 0.4).await?;
    let (mut open, mut rejected) = (Vec::new(), Vec::new());
    for d in drafts.cards {
        // Duplicates are dropped for good; only flawed cards get a second try.
        if known.duplicate(&d) {
            continue;
        }
        match prompts::check_draft(&d) {
            Ok(()) => open.push(d),
            Err(e) => rejected.push((d, e)),
        }
    }
    if open.is_empty() {
        return Ok((Vec::new(), rejected));
    }
    let blind: Vec<(usize, &str, &str)> = open.iter().enumerate().map(|(i, d)| (i + 1, d.en.as_str(), d.satz.as_str())).collect();
    let (system, user) = prompts::phrase_solve(&blind);
    let solved: PhraseSolutions = ai::ask_background(st, &system, &user, 0.1).await?;
    let mut confirmed = Vec::new();
    for (i, mut d) in open.into_iter().enumerate() {
        let solution = solved.solutions.iter().find(|s| s.n == i + 1).cloned().unwrap_or_default();
        match prompts::confirm_draft(&mut d, &solution) {
            Ok(()) if known.duplicate(&d) => {}
            Ok(()) => {
                known.add(&d.de, &d.antworten);
                confirmed.push(d);
            }
            Err(e) => rejected.push((d, e)),
        }
    }
    Ok((confirmed, rejected))
}

/// Saves confirmed cards as waiting, marks all sources as seen and takes their mistakes out of Gezielt üben.
fn store(conn: &Connection, sources: &[Source], cards: &[PhraseDraft], now: i64) -> Result<usize> {
    db::with_tx(conn, || {
        for s in sources {
            conn.execute(
                "INSERT OR IGNORE INTO phrase_log (kind, source_id, vocab_id, created_at) VALUES ('error', ?1, NULL, ?2)",
                params![s.id, now],
            )?;
        }
        let mut stored = 0;
        for d in cards {
            let own: Vec<&Source> = sources.iter().filter(|s| d.ids.iter().any(|id| id.trim().eq_ignore_ascii_case(&s.key()))).collect();
            let answers: Vec<String> = d.antworten.iter().map(|a| a.trim().to_string()).collect();
            let id: Option<i64> = conn
                .query_row(
                    // A phrase that had been learned and set aside starts again with its new sentence.
                    "INSERT INTO vocab (en, de, satz, antworten, hinweis, quelle, created_at, auto_at, id) VALUES (?1, ?2, ?3, ?4, ?5, '', ?6, 0, ?7)
                     ON CONFLICT(de) DO UPDATE SET en = excluded.en, satz = excluded.satz, antworten = excluded.antworten,
                        hinweis = excluded.hinweis, archived_at = NULL, auto_at = 0 WHERE archived_at IS NOT NULL
                     RETURNING id",
                    params![d.en.trim(), d.de.trim(), d.satz.trim(), serde_json::to_string(&answers)?, d.note.trim(), now, db::next_vocab_id(conn)?],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(id) = id else { continue };
            conn.execute("DELETE FROM form_cards WHERE form_id = ?1", [format!("{}:{id}", forms::VOCAB_SET)])?;
            stored += 1;
            for s in own {
                conn.execute("UPDATE phrase_log SET vocab_id = ?2 WHERE kind = 'error' AND source_id = ?1", params![s.id, id])?;
                conn.execute(
                    "UPDATE error_targets SET dismissed_at = ?2 WHERE source_kind = 'error' AND source_id = ?1 AND cleared_at IS NULL AND dismissed_at IS NULL",
                    params![s.id, now],
                )?;
                conn.execute(
                    "INSERT OR IGNORE INTO error_curation_log (kind, source_id, curated_at) VALUES ('error', ?1, ?2)",
                    params![s.id, now],
                )?;
            }
        }
        Ok(stored)
    })
}

async fn run(st: &Shared) -> Result<()> {
    let now = util::now();
    let (sources, mut known) = {
        let db = st.db();
        (collect(&db, now)?, Known::load(&db, &st.forms)?)
    };
    let lines: Vec<String> = sources.iter().map(|s| s.line(None)).collect();
    let (mut cards, rejected) = write_cards(st, &lines, &mut known).await?;
    // One more try for good phrases with a flawed sentence, telling the model what was wrong.
    let again: Vec<String> = sources
        .iter()
        .filter_map(|s| rejected.iter().find(|(d, _)| d.ids.iter().any(|id| id.trim().eq_ignore_ascii_case(&s.key()))).map(|(_, why)| s.line(Some(why))))
        .collect();
    if !again.is_empty() {
        match write_cards(st, &again, &mut known).await {
            Ok((more, _)) => cards.extend(more),
            Err(e) => eprintln!("Ausdrücke, zweiter Versuch: {e:#}"),
        }
    }
    let db = st.db();
    let stored = store(&db, &sources, &cards, now)?;
    release_due(&db, util::now())?;
    println!("Ausdrücke: {stored} neue Karten aus {} Fehlern", sources.len());
    Ok(())
}

/// Writes new cards in the background when mistakes are waiting and the supply of cards runs low.
pub fn maybe_spawn(st: &Shared) {
    let now = util::now();
    let wanted = || -> Result<bool> {
        let db = st.db();
        let waiting = count_waiting(&db)?;
        if waiting >= MAX_WAITING.min(free_slots(&db)?) || !ai::background_ready(&db, &st.llm, &db::get_settings(&db)?, now)? {
            return Ok(false);
        }
        let open = collect(&db, now)?.len();
        Ok(open >= MIN_BATCH || (open > 0 && waiting == 0))
    };
    if now - FAILED_AT.load(Ordering::Relaxed) < RETRY_SECS || st.is_inflight(INFLIGHT) || !wanted().unwrap_or(false) {
        return;
    }
    let Ok(guard) = st.try_inflight(INFLIGHT) else { return };
    let st = st.clone();
    tokio::spawn(async move {
        let _guard = guard;
        if let Err(e) = run(&st).await {
            FAILED_AT.store(util::now(), Ordering::Relaxed);
            eprintln!("Ausdrücke: {e:#}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn attempt(conn: &Connection, kind: &str, answer: &str, at: i64) -> i64 {
        conn.execute(
            "INSERT INTO attempts (kind, ref_id, created_at, answer, feedback) VALUES (?1, 1, ?2, ?3, '{}')",
            params![kind, at, answer],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn error(conn: &Connection, attempt: i64, tag: &str, wrong: &str, right: &str, at: i64) -> i64 {
        db::insert_error(conn, attempt, tag, wrong, right, "Hinweis", at).unwrap();
        conn.last_insert_rowid()
    }

    fn draft(ids: &[String], de: &str, answer: &str) -> PhraseDraft {
        PhraseDraft {
            ids: ids.to_vec(),
            de: de.into(),
            en: "That's why I always keep a spare key.".into(),
            satz: "___ habe ich immer einen Ersatzschlüssel.".into(),
            antworten: vec![answer.into()],
            falle: "Das ist warum".into(),
            note: "Folge.".into(),
        }
    }

    #[test]
    fn collects_only_unseen_phrase_mistakes_from_free_production() {
        let conn = db::open(":memory:").unwrap();
        let a = attempt(&conn, "translate", "Das ist warum ich bleibe.", NOW - 100);
        let e = error(&conn, a, "wortwahl", "Das ist warum", "Deshalb", NOW - 100);
        error(&conn, a, "kasus-artikel", "einen", "einem", NOW - 100);
        error(&conn, a, "wortwahl", "alt", "neu", NOW - WINDOW_SECS - 1);
        // A suggestion for wording that was fine is no mistake.
        conn.execute(
            "INSERT INTO improvements (attempt_id, created_at, original, better, why) VALUES (?1, ?2, 'ich bleibe', 'ich bleibe hier', '')",
            params![a, NOW - 100],
        )
        .unwrap();
        let b = attempt(&conn, "bank", "x", NOW - 50);
        error(&conn, b, "wortwahl", "x", "y", NOW - 50);
        let found = collect(&conn, NOW).unwrap();
        assert_eq!(found.iter().map(Source::key).collect::<Vec<_>>(), [format!("E{e}")]);
        assert!(found[0].line(None).contains("Das ist warum → Deshalb"));
        assert!(found[0].line(Some("zu offen")).contains("REJECTED"));
        assert!(!found[0].repeated);
        // An earlier text with the same literal translation, even if it was corrected differently then.
        let old = attempt(&conn, "translate", "Aber das ist warum es klappt.", NOW - WINDOW_SECS - 5);
        error(&conn, old, "v2-vorfeld", "warum es", "warum", NOW - WINDOW_SECS - 5);
        let again = collect(&conn, NOW).unwrap();
        assert!(again[0].repeated && again[0].line(None).ends_with("REPEATED"));

        store(&conn, &found, &[], NOW).unwrap();
        assert!(collect(&conn, NOW).unwrap().is_empty(), "looked at once, also without a card");
        assert!(!has_card(&conn, "error", e).unwrap());
    }

    #[test]
    fn stores_waiting_cards_and_releases_a_few_per_day() {
        let conn = db::open(":memory:").unwrap();
        let a = attempt(&conn, "translate", "…", NOW - 100);
        let ids: Vec<i64> = (0..6).map(|i| error(&conn, a, "wortwahl", &format!("w{i}"), &format!("r{i}"), NOW - 100)).collect();
        conn.execute(
            "INSERT INTO error_targets (kind, category, tag, focus, wrong, right, explanation, source_kind, source_id, source_created_at, created_at)
             VALUES ('error', 'Wortwahl', 'wortwahl', 'f', 'w5', 'r5', '', 'error', ?1, ?2, ?2)",
            params![ids[5], NOW - 100],
        )
        .unwrap();
        let sources = collect(&conn, NOW).unwrap();
        let key = |i: usize| format!("E{}", ids[i]);
        let mut cards: Vec<PhraseDraft> = (0..4).map(|i| draft(&[key(i)], &format!("Ausdruck {i}"), &format!("Antwort {i}"))).collect();
        cards.push(draft(&[key(4), key(5)], "zweimal verfehlt", "Antwort 5"));
        assert_eq!(store(&conn, &sources, &cards, NOW).unwrap(), 5);
        assert!(has_card(&conn, "error", ids[5]).unwrap());
        let open: i64 = conn.query_row("SELECT COUNT(*) FROM error_targets WHERE dismissed_at IS NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(open, 0, "the card replaces the task in Gezielt üben");

        assert!(db::vocab_active_list(&conn).unwrap().is_empty(), "waiting cards are not in the queue");
        assert_eq!(release_due(&conn, NOW).unwrap(), PER_DAY);
        assert_eq!(release_due(&conn, NOW + 60).unwrap(), 0, "only a few per day");
        let active = db::vocab_active_list(&conn).unwrap();
        assert!(active.iter().any(|v| v.de == "zweimal verfehlt"), "the most frequent mistake comes first");
        assert_eq!(db::vocab_active_ids(&conn).unwrap().len(), PER_DAY);
        assert_eq!(release_due(&conn, NOW + 86_400).unwrap(), 2);
    }

    #[test]
    fn no_new_cards_while_enough_are_being_learned() {
        let conn = db::open(":memory:").unwrap();
        let cards: Vec<PhraseDraft> =
            (0..MAX_LEARNING + 2).map(|i| draft(&[], &format!("Ausdruck {i}"), &format!("Antwort {i}"))).collect();
        store(&conn, &[], &cards, NOW).unwrap();
        let day = |n: i64| NOW + n * 86_400;
        let released: usize = (0..8).map(|n| release_due(&conn, day(n)).unwrap()).sum();
        assert_eq!((released, free_slots(&conn).unwrap()), (MAX_LEARNING, 0), "the rest waits");

        // Own cards don't take a slot, short intervals don't free one.
        let ids: Vec<i64> = db::vocab_active_list(&conn).unwrap().iter().map(|v| v.id).collect();
        let review = |id: i64, days: i64| {
            conn.execute(
                "UPDATE form_cards SET state = ?2, last_review = ?3, due = ?3 + ?4 WHERE form_id = ?1",
                params![format!("wortschatz:{id}"), fsrs::REVIEW, day(8), days * 86_400],
            )
            .unwrap();
        };
        review(ids[0], 20);
        db::vocab_save(&conn, None, "own", "eigene Karte", "___", &["x".into()], "", "", day(8)).unwrap();
        assert_eq!(release_due(&conn, day(9)).unwrap(), 0);

        // One card learned, one set aside: two slots.
        review(ids[0], 21);
        assert_eq!(free_slots(&conn).unwrap(), 1);
        db::vocab_set_archived(&conn, ids[1], true, day(9)).unwrap();
        assert_eq!(release_due(&conn, day(9)).unwrap(), 2);
        assert_eq!((count_waiting(&conn).unwrap(), free_slots(&conn).unwrap()), (0, 0));
    }

    #[test]
    fn known_expressions_are_never_written_again() {
        let conn = db::open(":memory:").unwrap();
        let cur = crate::curriculum::Curriculum::load().unwrap();
        let (forms, _) = forms::Forms::load(std::path::Path::new("data/formen"), &cur).unwrap();
        let known = || Known::load(&conn, &forms).unwrap();
        // Form lists: same expression under another wording.
        assert!(known().duplicate(&draft(&[], "auf etw. (Akk.) warten", "auf | den")));
        assert!(known().duplicate(&draft(&[], "sich herausstellen", "stellt sich heraus")));
        assert!(known().duplicate(&draft(&[], "eine Entscheidung treffen", "treffen")));
        let card = draft(&["E1".into()], "deshalb", "Deshalb");
        assert!(!known().duplicate(&card));

        // Waiting card, then thrown away by the learner: both block the expression, also as the same answer.
        store(&conn, &[], std::slice::from_ref(&card), NOW).unwrap();
        assert!(known().duplicate(&card));
        assert!(known().duplicate(&draft(&[], "aus diesem Grund (Folge)", "deshalb")));
        let id = db::vocab_list(&conn).unwrap()[0].id;
        db::log_review(&conn, "form", &format!("wortschatz:{id}"), NOW, 1, None).unwrap();
        db::vocab_delete(&conn, id).unwrap();
        assert!(known().duplicate(&card));

        // Learned and set aside, then missed again: the card comes back with its new sentence.
        let other = draft(&[], "es reicht, etw. zu tun", "reicht es");
        store(&conn, &[], std::slice::from_ref(&other), NOW).unwrap();
        conn.execute("UPDATE vocab SET archived_at = ?1, auto_at = ?1", [NOW]).unwrap();
        assert!(!known().duplicate(&other));
        let fresh = PhraseDraft { satz: "Heute ___, kurz anzurufen.".into(), ..other };
        assert_eq!(store(&conn, &[], &[fresh], NOW + 10).unwrap(), 1);
        let v = &db::vocab_list(&conn).unwrap()[0];
        assert!(v.id > id, "a new card never gets the answers of a deleted one");
        assert!(!v.archived && v.auto_at == Some(0) && v.satz.starts_with("Heute"));
    }
}
