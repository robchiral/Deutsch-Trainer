//! Hartnäckig: grammar topics and forms the learner misses on the first try of the day again and again
//! (right minutes later in the learning step, wrong again the next morning). Detected from `review_log`; each
//! item gets AI-prepared rounds that work differently from Üben: the persistent mistake named, why it happens,
//! what it gets confused with, fresh exercises (target and contrast interleaved), and one own sentence.
//! An item clears only across days – two later learning days with a correct first try. FSRS is never touched.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Result, bail};
use axum::Json;
use axum::extract::{Path, State};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::{ApiResult, bad_request, not_found};
use crate::bank::{self, Exercise, Verdict};
use crate::error_practice::{self as ep, RawExercise};
use crate::forms::Form;
use crate::prompts::{self, Contrast, DrillFeedback, ErrorFocus, StubbornPrep};
use crate::{AppState, Shared, ai, db, util};

/// Learning days looked back for first tries.
const WINDOW_DAYS: i64 = 14;
/// First-try misses on separate learning days that make an item stubborn.
pub const MIN_COLD_MISSES: usize = 3;
/// Later learning days with a correct first try that clear it.
pub const CLEAR_AFTER: usize = 2;
/// Sentences of earlier rounds kept so new rounds don't repeat them.
const MAX_PREVIOUS: usize = 12;
/// Upcoming rounds prepared in the background.
const PREFETCH: usize = 2;
/// Compact round size: 3 local-graded exercises (ziel, kontrast, ziel), requiring at least 2 valid.
const MAX_TASKS: usize = 3;
const MIN_TASKS: usize = 2;

// ---------- detection ----------

/// The first try of an item on one learning day.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ColdTry {
    pub day: i64,
    pub ok: bool,
}

/// First tries per learning day from one item's chronological reviews `(ts, rating)`. A day doesn't count when a
/// Hartnäckig round for the item ran before its first review that day (`warm`: attempt times), nor reviews before
/// `since` (dismissal).
pub fn cold_tries(reviews: &[(i64, u8)], warm: &[i64], since: i64) -> Vec<ColdTry> {
    let mut out: Vec<ColdTry> = Vec::new();
    let mut last_day = None;
    for &(ts, rating) in reviews.iter().filter(|(ts, _)| *ts > since) {
        let (day, _) = util::day_bounds(ts);
        if last_day == Some(day) {
            continue;
        }
        last_day = Some(day);
        if warm.iter().any(|&w| w >= day && w < ts) {
            continue;
        }
        out.push(ColdTry { day, ok: rating >= 2 });
    }
    out
}

/// `(misses, correct first tries since the last miss)` if the item is stubborn right now.
pub fn assess(tries: &[ColdTry]) -> Option<(usize, usize)> {
    let misses = tries.iter().filter(|t| !t.ok).count();
    if misses < MIN_COLD_MISSES {
        return None;
    }
    let ok_since = tries.iter().rev().take_while(|t| t.ok).count();
    (ok_since < CLEAR_AFTER).then_some((misses, ok_since))
}

#[derive(Debug, Clone)]
struct Row {
    id: i64,
    kind: String,
    target: String,
    prep: Option<String>,
    previous: Vec<String>,
    rounds: i64,
    practiced_at: Option<i64>,
    dismissed_at: Option<i64>,
}

const ROW_COLS: &str = "id, kind, target, prep, previous_prompts, rounds, practiced_at, dismissed_at";

/// `(review_log.kind, target)`: "card" + topic id or "form" + form id.
type Key = (String, String);

fn row_from(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    let prev: String = r.get(4)?;
    Ok(Row {
        id: r.get(0)?,
        kind: r.get(1)?,
        target: r.get(2)?,
        prep: r.get(3)?,
        previous: serde_json::from_str(&prev).unwrap_or_default(),
        rounds: r.get(5)?,
        practiced_at: r.get(6)?,
        dismissed_at: r.get(7)?,
    })
}

fn get_row(conn: &Connection, id: i64) -> Result<Option<Row>> {
    Ok(conn.query_row(&format!("SELECT {ROW_COLS} FROM stubborn WHERE id = ?1"), [id], row_from).optional()?)
}

/// What an item is, for display and prompts.
struct Meta {
    label: String,
    group: &'static str,
    sub: String,
    /// Curriculum topic id (the topic itself, or the form's topic).
    topic: String,
    form: Option<Form>,
}

fn resolve(st: &AppState, personal: &[Form], cards: &HashMap<String, db::Card>, kind: &str, target: &str) -> Option<Meta> {
    if kind == "card" {
        let item = st.cur.get(target)?;
        if cards.get(target).is_some_and(|c| c.suspended) {
            return None;
        }
        return Some(Meta { label: item.title.clone(), group: "Grammatik", sub: item.category.clone(), topic: item.id.clone(), form: None });
    }
    let f = st.forms.get(target).or_else(|| personal.iter().find(|f| f.id == target))?.clone();
    let sub = st.forms.sets.iter().find(|s| s.set == f.set).map_or_else(|| "Eigene Karten".to_string(), |s| s.title.clone());
    Some(Meta { label: f.label(), group: "Formen", sub, topic: f.item.clone(), form: Some(f) })
}

struct Entry {
    row: Row,
    meta: Meta,
    tries: Vec<ColdTry>,
    misses: usize,
    ok_since: usize,
    practiced_today: bool,
}

/// Currently stubborn items: not practiced today first, then by misses, fewest correct days since, latest miss.
fn entries(st: &AppState, conn: &Connection, now: i64) -> Result<Vec<Entry>> {
    let since = util::day_offset(now, -(WINDOW_DAYS - 1));
    let day_start = util::day_bounds(now).0;
    let mut rows: HashMap<Key, Row> = HashMap::new();
    {
        let mut stmt = conn.prepare(&format!("SELECT {ROW_COLS} FROM stubborn"))?;
        for r in stmt.query_map([], row_from)? {
            let r = r?;
            rows.insert((r.kind.clone(), r.target.clone()), r);
        }
    }
    let mut warm: HashMap<Key, Vec<i64>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT s.kind, s.target, a.created_at FROM attempts a JOIN stubborn s ON s.id = a.ref_id
             WHERE a.kind = 'stubborn' AND a.created_at >= ?1",
        )?;
        for r in stmt.query_map([since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))? {
            let (k, t, ts) = r?;
            warm.entry((k, t)).or_default().push(ts);
        }
    }
    let mut reviews: Vec<(Key, Vec<(i64, u8)>)> = Vec::new();
    {
        let mut stmt =
            conn.prepare("SELECT kind, target, ts, rating FROM review_log WHERE kind IN ('card', 'form') AND ts >= ?1 ORDER BY kind, target, ts")?;
        for r in stmt.query_map([since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?)))? {
            let (k, t, ts, rating) = r?;
            if reviews.last().is_none_or(|(key, _)| key.0 != k || key.1 != t) {
                reviews.push(((k, t), Vec::new()));
            }
            reviews.last_mut().unwrap().1.push((ts, rating.clamp(1, 4) as u8));
        }
    }

    let mut found: Vec<(Key, Vec<ColdTry>, usize, usize)> = Vec::new();
    for (key, revs) in reviews {
        let dismissed = rows.get(&key).and_then(|r| r.dismissed_at).unwrap_or(0);
        let tries = cold_tries(&revs, warm.get(&key).map_or(&[][..], Vec::as_slice), dismissed);
        if let Some((misses, ok_since)) = assess(&tries) {
            found.push((key, tries, misses, ok_since));
        }
    }
    if found.is_empty() {
        return Ok(Vec::new());
    }
    let cards = db::all_cards(conn)?;
    let personal = crate::forms::personal_forms(&db::vocab_active_list(conn)?);
    let mut out = Vec::new();
    for (key, tries, misses, ok_since) in found {
        let Some(meta) = resolve(st, &personal, &cards, &key.0, &key.1) else { continue };
        if !rows.contains_key(&key) {
            conn.execute("INSERT OR IGNORE INTO stubborn (kind, target) VALUES (?1, ?2)", params![key.0, key.1])?;
            let row = conn.query_row(
                &format!("SELECT {ROW_COLS} FROM stubborn WHERE kind = ?1 AND target = ?2"),
                params![key.0, key.1],
                row_from,
            )?;
            rows.insert(key.clone(), row);
        }
        let row = rows.remove(&key).expect("row inserted above");
        let practiced_today = row.practiced_at.is_some_and(|t| t >= day_start);
        out.push(Entry { row, meta, tries, misses, ok_since, practiced_today });
    }
    out.sort_by_key(|e| {
        let last_miss = e.tries.iter().rev().find(|t| !t.ok).map_or(0, |t| t.day);
        (e.practiced_today, std::cmp::Reverse(e.misses), e.ok_since, std::cmp::Reverse(last_miss))
    });
    Ok(out)
}

/// Stubborn items not practiced today (Üben done screen).
pub fn count_open(st: &AppState, conn: &Connection, now: i64) -> Result<usize> {
    Ok(entries(st, conn, now)?.iter().filter(|e| !e.practiced_today).count())
}

// ---------- evidence ----------

#[derive(Debug, Clone, Serialize)]
struct Miss {
    wrong: String,
    right: String,
    count: usize,
    /// The exercise as shown (grammar topics only).
    task: String,
}

/// The learner's wrong answers to an item (wrong → right, most frequent first, then most recent).
fn misses_for(st: &AppState, conn: &Connection, kind: &str, target: &str, since: i64) -> Result<Vec<Miss>> {
    let mut stmt = conn.prepare(
        "SELECT a.id, a.kind, a.answer, a.feedback, e.wrong, e.correct, e.tag, x.payload
         FROM review_log r JOIN attempts a ON a.id = r.attempt_id
         LEFT JOIN errors e ON e.attempt_id = a.id
         LEFT JOIN exercises x ON a.kind = 'drill' AND x.id = a.ref_id
         WHERE r.kind = ?1 AND r.target = ?2 AND r.rating = 1 AND r.ts >= ?3
         ORDER BY r.ts DESC, e.id",
    )?;
    type MissRow = (i64, String, String, String, Option<String>, Option<String>, Option<String>, Option<String>);
    let rows: Vec<MissRow> = stmt
        .query_map(params![kind, target, since], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut out: Vec<Miss> = Vec::new();
    let mut add = |wrong: &str, right: &str, task: String| {
        let (wrong, right) = (wrong.trim(), right.trim());
        if right.is_empty() || wrong == right {
            return;
        }
        match out.iter_mut().find(|m| m.wrong == wrong && m.right == right) {
            Some(m) => m.count += 1,
            None => out.push(Miss { wrong: wrong.into(), right: right.into(), count: 1, task }),
        }
    };
    let mut seen_attempts: Vec<i64> = Vec::new();
    for (aid, akind, answer, feedback, wrong, right, tag, payload) in &rows {
        let fb: Value = serde_json::from_str(feedback).unwrap_or_default();
        let task = match akind.as_str() {
            "bank" => fb["exercise_id"].as_str().and_then(|id| st.bank.get(id)).map(bank::task_text).unwrap_or_default(),
            "drill" => payload
                .as_deref()
                .and_then(|p| serde_json::from_str::<Value>(p).ok())
                .map(|p| {
                    if let Some(ex) = crate::drill::parse_local_exercise(&p) {
                        bank::task_text(&ex)
                    } else {
                        format!("{} {}", p["instruction"].as_str().unwrap_or_default(), p["prompt"].as_str().unwrap_or_default())
                            .trim()
                            .to_string()
                    }
                })
                .unwrap_or_default(),
            _ => String::new(),
        };
        // Forms log their own error rows; for topics only errors with this topic's tag count (AI tasks tag others too).
        let relevant = kind == "form" || tag.as_deref() == Some(target);
        if let (Some(w), Some(r), true) = (wrong, right, relevant) {
            add(w, r, task);
            seen_attempts.push(*aid);
        } else if kind == "card" && !seen_attempts.contains(aid) && wrong.is_none() {
            let right = fb["corrected"].as_str().or(fb["solution"].as_str()).unwrap_or_default();
            add(answer, right, task);
            seen_attempts.push(*aid);
        }
    }
    // Stable sort keeps recency order among equal counts.
    out.sort_by_key(|m| std::cmp::Reverse(m.count));
    Ok(out)
}

fn evidence(entry: &Entry, misses: &[Miss]) -> String {
    let m = &entry.meta;
    let mut out = String::new();
    match &m.form {
        Some(f) => {
            let card = match f.kind.as_str() {
                "verb" => format!("Verb forms (fields: Präteritum · Partizip II · Hilfsverb): {} – {} – {} {}", f.inf, f.praet, f.aux, f.part),
                "nomen" => format!(
                    "Noun (fields: Artikel · Plural): {} {}, die {}{}",
                    f.art,
                    f.wort,
                    f.plural,
                    if f.hinweis.is_empty() { String::new() } else { format!(" ({})", f.hinweis) }
                ),
                _ => format!(
                    "Cloze card, always the same sentence in Üben: {}  →  {}{}",
                    f.satz,
                    f.antworten.join(" / "),
                    if f.englisch.is_empty() { String::new() } else { format!(" (cue: {})", f.englisch) }
                ),
            };
            out.push_str(&format!("Stubborn item: Form from the list \"{}\": {}\n{card}\n", m.sub, m.label));
            if !f.hinweis.is_empty() && f.kind != "nomen" {
                out.push_str(&format!("Note shown after answering: {}\n", f.hinweis));
            }
        }
        None => {
            out.push_str(&format!("Stubborn item: Grammar topic \"{}\" ({})\n", m.label, m.sub));
        }
    }
    out.push_str(&format!("First try of the day wrong on {} of {} learning days.\n", entry.misses, entry.tries.len()));
    if !misses.is_empty() {
        out.push_str("Learner's wrong answers (wrong → right, how often):\n");
        for x in misses.iter().take(6) {
            let task = if x.task.is_empty() { String::new() } else { format!("{} | ", x.task) };
            out.push_str(&format!("- {task}{} → {} ({}×)\n", x.wrong, x.right, x.count));
        }
    }
    out
}

fn topic_block(st: &AppState, topic: &str) -> String {
    st.cur.get(topic).map_or_else(String::new, |i| {
        format!("Grammar topic: {} ({}), {}\nRule: {}\nExamples (do NOT copy): {}\n", i.title, i.kurz, i.level, i.rule, i.examples.join(" | "))
    })
}

// ---------- rounds ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Task {
    fokus: String,
    exercise: Exercise,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Prepared {
    muster: String,
    erklaerung: String,
    kontrast: Vec<Contrast>,
    aufgaben: Vec<Task>,
    eigener_satz: String,
    beispiel: String,
    /// The typical mistake the round targets (context for AI checks).
    wrong: String,
    right: String,
}

/// Everything a background generation needs (owned, so it can outlive the request).
#[derive(Clone)]
struct GenInput {
    id: i64,
    grammar: bool,
    topic: String,
    evidence: String,
    avoid: Vec<String>,
    wrong: String,
    right: String,
}

fn gen_input(st: &AppState, conn: &Connection, entry: &Entry, now: i64) -> Result<GenInput> {
    let since = util::day_offset(now, -(WINDOW_DAYS - 1));
    let misses = misses_for(st, conn, &entry.row.kind, &entry.row.target, since)?;
    let mut ev = evidence(entry, &misses);
    if let Some(line) = entry.meta.form.as_ref().and_then(|f| st.forms.case_evidence(f)) {
        ev.push_str(&line);
        ev.push('\n');
    }
    ev.push_str(&topic_block(st, &entry.meta.topic));
    let top = misses.first();
    Ok(GenInput {
        id: entry.row.id,
        grammar: entry.row.kind == "card",
        topic: entry.meta.topic.clone(),
        evidence: ev,
        avoid: entry.row.previous.clone(),
        wrong: top.map(|m| m.wrong.clone()).unwrap_or_default(),
        right: top.map(|m| m.right.clone()).unwrap_or_default(),
    })
}

/// Validates the AI's round; invalid exercises are dropped, keeping up to `MAX_TASKS` (at least `MIN_TASKS`).
fn build_prepared(raw: StubbornPrep, input: &GenInput) -> Result<Prepared, String> {
    let (muster, erklaerung) = (raw.muster.trim(), raw.erklaerung.trim());
    if muster.is_empty() || erklaerung.is_empty() {
        return Err("'muster' oder 'erklaerung' fehlt".into());
    }
    let mut aufgaben = Vec::new();
    let mut problems = Vec::new();
    for (i, v) in raw.aufgaben.into_iter().enumerate() {
        let fokus = if v["fokus"].as_str() == Some("kontrast") { "kontrast" } else { "ziel" };
        let ex = match serde_json::from_value::<RawExercise>(v) {
            Ok(r) => r.into_exercise(format!("st-{}-{i}", input.id), &input.topic),
            Err(e) => {
                problems.push(format!("Aufgabe {}: {e}", i + 1));
                continue;
            }
        };
        match ep::validate_generated(&ex, None) {
            Ok(()) => aufgaben.push(Task { fokus: fokus.into(), exercise: ex }),
            Err(e) => problems.push(format!("Aufgabe {}: {e}", i + 1)),
        }
    }
    aufgaben.truncate(MAX_TASKS);
    if aufgaben.len() < MIN_TASKS {
        return Err(if problems.is_empty() { "zu wenige Aufgaben".into() } else { problems.join("; ") });
    }
    let kontrast: Vec<Contrast> =
        raw.kontrast.into_iter().filter(|c| !c.wendung.trim().is_empty()).take(2).map(|c| Contrast { wendung: c.wendung.trim().into(), beispiel: c.beispiel.trim().into() }).collect();
    Ok(Prepared {
        muster: muster.into(),
        erklaerung: erklaerung.into(),
        kontrast,
        aufgaben,
        eigener_satz: raw.eigener_satz.trim().into(),
        beispiel: raw.beispiel.trim().into(),
        wrong: input.wrong.clone(),
        right: input.right.clone(),
    })
}

async fn generate(st: &Shared, input: &GenInput) -> Result<Prepared> {
    let mut note: Option<String> = None;
    for _ in 0..2 {
        let (system, user) = prompts::stubborn_prepare(&input.evidence, input.grammar, &input.avoid, note.as_deref());
        let raw: StubbornPrep = ai::ask_fast_timeout(st, &system, &user, 0.6, Duration::from_secs(60)).await?;
        match build_prepared(raw, input) {
            Ok(p) => return Ok(p),
            Err(e) => note = Some(e),
        }
    }
    bail!("Konnte keine gültige Runde vorbereiten ({})", note.unwrap_or_default())
}

fn load_prepared(conn: &Connection, id: i64) -> Result<Option<Prepared>> {
    let raw: Option<String> = conn.query_row("SELECT prep FROM stubborn WHERE id = ?1", [id], |r| r.get(0)).optional()?.flatten();
    Ok(raw.and_then(|r| serde_json::from_str(&r).ok()))
}

fn store_prepared(conn: &Connection, id: i64, p: &Prepared) -> Result<()> {
    conn.execute("UPDATE stubborn SET prep = ?2 WHERE id = ?1 AND dismissed_at IS NULL", params![id, serde_json::to_string(p)?])?;
    Ok(())
}

async fn prepared_for(st: &Shared, input: GenInput) -> Result<Prepared> {
    let id = input.id;
    st.cached_or_spawn(
        format!("stubborn:{id}"),
        Duration::from_secs(100),
        "Die Runde dauert ungewöhnlich lange – bitte nochmal versuchen.",
        move |conn| load_prepared(conn, id),
        move |st_bg| async move {
            let p = generate(&st_bg, &input).await?;
            store_prepared(&st_bg.db(), id, &p)?;
            Ok(p)
        },
    )
    .await
}

/// Prepares the next rounds in the background so starting one is instant.
fn spawn_prefetch(st: &Shared, inputs: Vec<GenInput>) {
    for input in inputs {
        let Ok(guard) = st.try_inflight(format!("stubborn:{}", input.id)) else { continue };
        let st = st.clone();
        tokio::spawn(async move {
            let _guard = guard;
            if load_prepared(&st.db(), input.id).ok().flatten().is_some() {
                return;
            }
            match generate(&st, &input).await {
                Ok(p) => {
                    if let Err(e) = store_prepared(&st.db(), input.id, &p) {
                        eprintln!("stubborn prefetch {}: {e:#}", input.id);
                    }
                }
                Err(e) => eprintln!("stubborn prefetch {}: {e:#}", input.id),
            }
        });
    }
}

/// Unprepared entries within the top `PREFETCH` open items (skipping `except` and in-flight ones)
/// so repeated visits to the overview never walk down and pre-generate the entire backlog.
fn prefetch_candidates(list: &[Entry], except: Option<i64>, is_inflight: impl Fn(i64) -> bool) -> Vec<&Entry> {
    list.iter()
        .filter(|e| !e.practiced_today && Some(e.row.id) != except)
        .take(PREFETCH)
        .filter(|e| e.row.prep.is_none() && !is_inflight(e.row.id))
        .collect()
}

/// Generation inputs for unprepared items among the top `PREFETCH` open entries (skipping `except`).
fn prefetch_inputs(st: &AppState, conn: &Connection, list: &[Entry], except: Option<i64>, now: i64) -> Result<Vec<GenInput>> {
    let settings = db::get_settings(conn)?;
    if !ai::ready_with(conn, &st.llm, &settings, now)? {
        return Ok(Vec::new());
    }
    prefetch_candidates(list, except, |id| st.is_inflight(&format!("stubborn:{id}")))
        .into_iter()
        .map(|e| gen_input(st, conn, e, now))
        .collect()
}

// ---------- JSON ----------

fn item_json(st: &AppState, conn: &Connection, e: &Entry, now: i64) -> Result<Value> {
    let since = util::day_offset(now, -(WINDOW_DAYS - 1));
    let typical: Vec<Miss> = misses_for(st, conn, &e.row.kind, &e.row.target, since)?.into_iter().take(3).collect();
    let muster = e.row.prep.as_deref().and_then(|p| serde_json::from_str::<Prepared>(p).ok()).map(|p| p.muster);
    Ok(json!({
        "id": e.row.id,
        "kind": e.row.kind,
        "target": e.row.target,
        "label": e.meta.label,
        "group": e.meta.group,
        "sub": e.meta.sub,
        "misses": e.misses,
        "cold_days": e.tries.len(),
        "ok_since_miss": e.ok_since,
        "needed": CLEAR_AFTER,
        "days": e.tries,
        "typical": typical,
        "muster": muster,
        "practiced_today": e.practiced_today,
        "rounds": e.row.rounds,
    }))
}

struct AnswerView<'a> {
    attempt_id: i64,
    passed: bool,
    verdict: Verdict,
    note: &'a str,
    ai: Value,
    ai_answer: &'a str,
    ai_accepted: bool,
    can_recheck: bool,
}

fn answer_json(ex: &Exercise, g: &bank::Graded, v: AnswerView<'_>) -> Value {
    json!({
        "attempt_id": v.attempt_id,
        "passed": v.passed,
        "verdict": v.verdict,
        "note": v.note,
        "solution": g.solution,
        "expected": g.right,
        "alternatives": g.alternatives,
        "gaps": g.gaps,
        "explanation": ex.explanation,
        "ai": v.ai,
        "ai_answer": v.ai_answer,
        "ai_accepted": v.ai_accepted,
        "can_recheck": v.can_recheck,
    })
}

fn sentence_json(attempt_id: i64, answer: &str, fb: &DrillFeedback, beispiel: &str) -> Result<Value> {
    Ok(json!({
        "attempt_id": attempt_id,
        "passed": ep::is_passed(fb),
        "answer": answer,
        "ai": serde_json::to_value(fb)?,
        "beispiel": beispiel,
    }))
}

fn rechecks(kind: &str) -> bool {
    matches!(kind, "luecke" | "fehler" | "umformen")
}

// ---------- handlers ----------

pub async fn overview(State(st): State<Shared>) -> ApiResult {
    let now = util::now();
    let (body, prefetch) = {
        let db = st.db();
        let list = entries(&st, &db, now)?;
        let items: Vec<Value> = list.iter().map(|e| item_json(&st, &db, e, now)).collect::<Result<_>>()?;
        let open = list.iter().filter(|e| !e.practiced_today).count();
        let settings = db::get_settings(&db)?;
        let ai_ready = ai::ready_with(&db, &st.llm, &settings, now)?;
        let prefetch = prefetch_inputs(&st, &db, &list, None, now)?;
        (json!({ "items": items, "open": open, "practiced_today": list.len() - open, "ai_ready": ai_ready }), prefetch)
    };
    spawn_prefetch(&st, prefetch);
    Ok(Json(body))
}

pub async fn round(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    let now = util::now();
    let (item, input, meta_topic, form, next_open, prefetch) = {
        let db = st.db();
        let list = entries(&st, &db, now)?;
        let e = list.iter().find(|e| e.row.id == id).ok_or_else(|| not_found("Hartnäckiger Eintrag"))?;
        let item = item_json(&st, &db, e, now)?;
        let input = gen_input(&st, &db, e, now)?;
        let form = e.meta.form.as_ref().map(|f| json!({ "solution": crate::forms_api::solution_text(f), "hinweis": f.hinweis }));
        let next_open = list.iter().find(|x| !x.practiced_today && x.row.id != id).map(|x| (x.row.id, x.meta.label.clone()));
        let prefetch = prefetch_inputs(&st, &db, &list, Some(id), now)?;
        (item, input, (e.row.kind == "card").then(|| e.meta.topic.clone()), form, next_open, prefetch)
    };
    let p = prepared_for(&st, input).await?;
    spawn_prefetch(&st, prefetch.into_iter().take(1).collect());
    // Cap at `MAX_TASKS` so older cached 4-task preps also serve compact 3-task rounds (ziel, kontrast, ziel).
    let aufgaben: Vec<Value> = p
        .aufgaben
        .iter()
        .take(MAX_TASKS)
        .enumerate()
        .map(|(i, t)| json!({ "index": i, "fokus": t.fokus, "exercise": ep::public_exercise_json(&t.exercise) }))
        .collect();
    Ok(Json(json!({
        "item": item,
        "muster": p.muster,
        "erklaerung": p.erklaerung,
        "kontrast": p.kontrast,
        "aufgaben": aufgaben,
        "next_id": next_open.as_ref().map(|(nid, _)| *nid),
        "next_label": next_open.as_ref().map(|(_, lbl)| lbl.as_str()),
        "card": meta_topic.and_then(|t| ep::target_card_json(&st.cur, &t)),
        "form": form,
    })))
}

#[derive(Deserialize)]
pub struct AnswerReq {
    index: usize,
    response: Value,
}

pub async fn answer(State(st): State<Shared>, Path(id): Path<i64>, Json(req): Json<AnswerReq>) -> ApiResult {
    let now = util::now();
    let db = st.db();
    let row = get_row(&db, id)?.ok_or_else(|| not_found("Hartnäckiger Eintrag"))?;
    let p = load_prepared(&db, id)?.ok_or_else(|| bad_request("Diese Runde ist schon abgeschlossen – bitte neu laden."))?;
    let task = p.aufgaben.get(req.index).ok_or_else(|| bad_request("Unbekannte Aufgabe"))?;
    let ex = &task.exercise;
    let g = bank::grade(ex, &req.response);
    let sentence = ep::reconstruct_sentence(ex, &req.response);
    let passed = matches!(g.verdict, Verdict::Richtig | Verdict::Fast);
    let can_recheck = !passed && sentence.is_some() && rechecks(&ex.kind);
    let stored = json!({
        "step": "aufgabe",
        "index": req.index,
        "fokus": task.fokus,
        "verdict": g.verdict,
        "passed": passed,
        "solution": g.solution,
        "explanation": ex.explanation,
        "ai": Value::Null,
        "_exercise": ex,
        "_response": req.response,
        "_sentence": sentence.as_deref().unwrap_or(""),
        "_focus": { "muster": p.muster, "erklaerung": p.erklaerung, "wrong": p.wrong, "right": p.right },
    });
    let answer_str = sentence.as_deref().unwrap_or(&g.wrong);
    // Stored directly so Hartnäckig never logs errors or touches FSRS.
    let attempt_id = db::insert_attempt(&db, "stubborn", row.id, Some(&ex.item), answer_str, &stored, passed, now)?;
    Ok(Json(answer_json(
        ex,
        &g,
        AnswerView {
            attempt_id,
            passed,
            verdict: g.verdict,
            note: &g.note,
            ai: Value::Null,
            ai_answer: sentence.as_deref().unwrap_or(""),
            ai_accepted: false,
            can_recheck,
        },
    )))
}

#[derive(Deserialize)]
pub struct SentenceReq {
    text: String,
}

async fn grade_sentence(st: &Shared, muster: &str, erklaerung: &str, task: &str, beispiel: &str, text: &str) -> Result<DrillFeedback> {
    let prompt = prompts::stubborn_sentence_grade(muster, erklaerung, task, beispiel, text, st.cur.tag_list());
    ai::grade(st, prompt, text, 0.1).await
}

pub async fn sentence(State(st): State<Shared>, Path(id): Path<i64>, Json(req): Json<SentenceReq>) -> ApiResult {
    let text = req.text.trim().to_string();
    if text.is_empty() {
        return Err(bad_request("Bitte einen Satz schreiben"));
    }
    let (row, p) = {
        let db = st.db();
        let row = get_row(&db, id)?.ok_or_else(|| not_found("Hartnäckiger Eintrag"))?;
        let p = load_prepared(&db, id)?.ok_or_else(|| bad_request("Diese Runde ist schon abgeschlossen – bitte neu laden."))?;
        (row, p)
    };
    let fb = grade_sentence(&st, &p.muster, &p.erklaerung, &p.eigener_satz, &p.beispiel, &text).await?;
    let passed = ep::is_passed(&fb);
    let stored = json!({
        "step": "satz",
        "verdict": if passed { Verdict::Richtig } else { Verdict::Falsch },
        "passed": passed,
        "ai": serde_json::to_value(&fb)?,
        "_task": p.eigener_satz,
        "_beispiel": p.beispiel,
        "_muster": p.muster,
        "_erklaerung": p.erklaerung,
    });
    let item = p.aufgaben.first().map(|t| t.exercise.item.clone());
    let attempt_id = db::insert_attempt(&st.db(), "stubborn", row.id, item.as_deref(), &text, &stored, passed, util::now())?;
    Ok(Json(sentence_json(attempt_id, &text, &fb, &p.beispiel)?))
}

/// Ends a round: the item counts as practiced today, the next round gets fresh sentences.
pub async fn finish(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    let now = util::now();
    let (body, prefetch) = {
        let db = st.db();
        let row = get_row(&db, id)?.ok_or_else(|| not_found("Hartnäckiger Eintrag"))?;
        let mut previous = row.previous.clone();
        if let Some(p) = row.prep.as_deref().and_then(|p| serde_json::from_str::<Prepared>(p).ok()) {
            for t in &p.aufgaben {
                let s = ep::exercise_snippet(&t.exercise);
                if !s.is_empty() && !previous.contains(&s) {
                    previous.push(s);
                }
            }
        }
        if previous.len() > MAX_PREVIOUS {
            previous.drain(..previous.len() - MAX_PREVIOUS);
        }
        db.execute(
            "UPDATE stubborn SET practiced_at = ?2, rounds = rounds + 1, prep = NULL, previous_prompts = ?3 WHERE id = ?1",
            params![id, now, serde_json::to_string(&previous)?],
        )?;
        let list = entries(&st, &db, now)?;
        let next = list.iter().find(|e| !e.practiced_today && e.row.id != id);
        let open = list.iter().filter(|e| !e.practiced_today).count();
        let prefetch = prefetch_inputs(&st, &db, &list, None, now)?;
        (json!({ "ok": true, "next_id": next.map(|e| e.row.id), "next_label": next.map(|e| e.meta.label.clone()), "open": open }), prefetch)
    };
    spawn_prefetch(&st, prefetch);
    Ok(Json(body))
}

pub async fn dismiss(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    let changed = st.db().execute("UPDATE stubborn SET dismissed_at = ?2, prep = NULL WHERE id = ?1", params![id, util::now()])?;
    if changed == 0 {
        return Err(not_found("Hartnäckiger Eintrag"));
    }
    Ok(Json(json!({ "ok": true })))
}

/// "Mit KI prüfen" for a typed exercise answer, "Neu prüfen" for the own sentence.
pub async fn recheck(st: &Shared, attempt: &db::Attempt) -> ApiResult {
    let fb = &attempt.feedback;
    if fb["step"].as_str() == Some("satz") {
        let text = attempt.answer.trim();
        let s = |k: &str| fb[k].as_str().unwrap_or_default().to_string();
        let beispiel = s("_beispiel");
        let ai_fb = grade_sentence(st, &s("_muster"), &s("_erklaerung"), &s("_task"), &beispiel, text).await?;
        let passed = ep::is_passed(&ai_fb);
        let mut stored = fb.clone();
        stored["passed"] = json!(passed);
        stored["verdict"] = json!(if passed { Verdict::Richtig } else { Verdict::Falsch });
        stored["ai"] = serde_json::to_value(&ai_fb)?;
        st.db().execute("UPDATE attempts SET feedback = ?2, correct = ?3 WHERE id = ?1", params![attempt.id, stored.to_string(), passed])?;
        return Ok(Json(sentence_json(attempt.id, text, &ai_fb, &beispiel)?));
    }

    let ex: Exercise = serde_json::from_value(fb["_exercise"].clone()).map_err(|_| bad_request("Aufgabe zu diesem Versuch fehlt"))?;
    let sentence = fb["_sentence"].as_str().unwrap_or(&attempt.answer).trim().to_string();
    if sentence.is_empty() || !rechecks(&ex.kind) {
        return Err(bad_request("Diese Antwort lässt sich nicht neu prüfen"));
    }
    let f = &fb["_focus"];
    let s = |k: &str| f[k].as_str().unwrap_or_default();
    let focus = ErrorFocus { kind: "error", category: "Hartnäckig", focus: s("muster"), wrong: s("wrong"), right: s("right"), explanation: s("erklaerung") };
    let solution = fb["solution"].as_str().unwrap_or_default();
    let prompt =
        prompts::error_practice_grade(&focus, bank::instruction(&ex), &ep::exercise_prompt_for_ai(&ex), solution, &sentence, st.cur.tag_list());
    let ai_fb: DrillFeedback = ai::grade(st, prompt, &sentence, 0.1).await?;
    let passed = ep::is_passed(&ai_fb);
    let mut stored = fb.clone();
    stored["passed"] = json!(passed);
    stored["verdict"] = json!(if passed { Verdict::Richtig } else { Verdict::Falsch });
    stored["ai"] = serde_json::to_value(&ai_fb)?;
    st.db().execute("UPDATE attempts SET feedback = ?2, correct = ?3 WHERE id = ?1", params![attempt.id, stored.to_string(), passed])?;
    let g = bank::grade(&ex, &fb["_response"]);
    Ok(Json(answer_json(
        &ex,
        &g,
        AnswerView {
            attempt_id: attempt.id,
            passed,
            verdict: if passed { Verdict::Richtig } else { Verdict::Falsch },
            note: if passed { "" } else { g.note.as_str() },
            ai: serde_json::to_value(&ai_fb)?,
            ai_answer: &sentence,
            ai_accepted: passed && g.verdict != Verdict::Richtig,
            can_recheck: !passed,
        },
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;

    /// Noon of the learning day `d` days after a fixed local day.
    fn noon(d: i64) -> i64 {
        util::day_offset(1_795_000_000, d) + 12 * 3600
    }

    #[test]
    fn same_day_steps_dont_hide_the_morning_miss() {
        // ✗✗✓ on three days: only the first try of each day counts.
        let mut reviews = Vec::new();
        for d in 0..3 {
            reviews.extend([(noon(d), 1), (noon(d) + 600, 1), (noon(d) + 1200, 3)]);
        }
        let tries = cold_tries(&reviews, &[], 0);
        assert_eq!(tries.iter().map(|t| t.ok).collect::<Vec<_>>(), [false, false, false]);
        assert_eq!(assess(&tries), Some((3, 0)));
        // Two misses are not enough.
        assert_eq!(assess(&tries[..2]), None);
    }

    #[test]
    fn clears_after_two_later_days_right_first_time() {
        let mut reviews: Vec<(i64, u8)> = (0..3).map(|d| (noon(d), 1)).collect();
        reviews.push((noon(3), 3));
        assert_eq!(assess(&cold_tries(&reviews, &[], 0)), Some((3, 1)));
        reviews.push((noon(4), 2)); // "Schwer" is still a correct first try.
        assert_eq!(assess(&cold_tries(&reviews, &[], 0)), None);
        // A new miss brings it back.
        reviews.push((noon(5), 1));
        assert_eq!(assess(&cold_tries(&reviews, &[], 0)), Some((4, 0)));
    }

    #[test]
    fn round_before_the_review_makes_the_day_warm() {
        let reviews: Vec<(i64, u8)> = (0..4).map(|d| (noon(d), if d < 3 { 1 } else { 3 })).collect();
        // Practised an hour before day 3's review: that correct answer is no evidence.
        let tries = cold_tries(&reviews, &[noon(3) - 3600], 0);
        assert_eq!(tries.len(), 3);
        // Practised after the review: the day still counts.
        assert_eq!(cold_tries(&reviews, &[noon(3) + 3600], 0).len(), 4);
        // Practice the evening before doesn't warm up the next morning.
        assert_eq!(cold_tries(&reviews, &[noon(2) + 6 * 3600], 0).len(), 4);
    }

    #[test]
    fn dismissal_resets_the_count() {
        let reviews: Vec<(i64, u8)> = (0..5).map(|d| (noon(d), 1)).collect();
        let tries = cold_tries(&reviews, &[], noon(2) + DAY / 4);
        assert_eq!(tries.len(), 2);
        assert_eq!(assess(&tries), None);
    }

    fn input() -> GenInput {
        GenInput {
            id: 7,
            grammar: false,
            topic: "verben-praeposition".into(),
            evidence: String::new(),
            avoid: Vec::new(),
            wrong: "nach".into(),
            right: "um".into(),
        }
    }

    #[test]
    fn invalid_exercises_are_dropped() {
        let raw: StubbornPrep = serde_json::from_value(json!({
            "muster": "„bitten nach“ statt „bitten um“",
            "erklaerung": "bitten um + Akk. Verwechslung mit fragen nach.",
            "kontrast": [{ "wendung": "fragen nach + Dat", "beispiel": "Er fragt nach dem Weg." }, { "wendung": " ", "beispiel": "" }],
            "aufgaben": [
                { "fokus": "ziel", "type": "luecke", "text": "Sie bittet ihren Chef ___ ___ (ein) freien Tag.", "answers": [["um"], ["einen"]], "explanation": "bitten um + Akk." },
                { "fokus": "kontrast", "type": "luecke", "text": "Er fragt ___ ___ (der) Weg.", "answers": [["nach"], ["dem"]], "explanation": "fragen nach + Dat." },
                { "fokus": "ziel", "type": "fehler", "text": "Darf ich dich nach einen Rat bitten?", "wrong": "nach", "correct": ["um"], "explanation": "bitten um." },
                { "fokus": "ziel", "type": "luecke", "text": "Ohne Lücke.", "answers": [["um"]], "explanation": "x" },
                { "fokus": "ziel", "type": "luecke", "text": "Wir bitten dich ___ ___ (ein) Gefallen.", "answers": [["um"], ["einen"]], "explanation": "bitten um + Akk." }
            ]
        }))
        .unwrap();
        let p = build_prepared(raw, &input()).unwrap();
        assert_eq!(p.aufgaben.len(), MAX_TASKS);
        assert_eq!(p.aufgaben.iter().map(|t| t.fokus.as_str()).collect::<Vec<_>>(), ["ziel", "kontrast", "ziel"]);
        assert_eq!(p.kontrast.len(), 1);
        assert_eq!(p.aufgaben[0].exercise.id, "st-7-0");
        assert_eq!((p.wrong.as_str(), p.right.as_str()), ("nach", "um"));
    }

    #[test]
    fn too_few_valid_exercises_fail() {
        let raw: StubbornPrep = serde_json::from_value(json!({
            "muster": "x", "erklaerung": "y",
            "aufgaben": [{ "type": "luecke", "text": "Kein Gap.", "answers": [["a"]], "explanation": "x" }]
        }))
        .unwrap();
        assert!(build_prepared(raw, &input()).unwrap_err().contains("Aufgabe 1"));
    }

    #[test]
    fn prefetch_stays_within_top_open_entries() {
        let entry = |id: i64, prepared: bool, practiced: bool| Entry {
            row: Row {
                id,
                kind: "form".into(),
                target: format!("t{id}"),
                prep: prepared.then(|| "{}".into()),
                previous: Vec::new(),
                rounds: 0,
                practiced_at: practiced.then_some(1),
                dismissed_at: None,
            },
            meta: Meta { label: String::new(), group: "Formen", sub: String::new(), topic: String::new(), form: None },
            tries: Vec::new(),
            misses: 3,
            ok_since: 0,
            practiced_today: practiced,
        };
        // Top PREFETCH open entries already prepared: overview must not walk further down the list.
        let list = vec![entry(1, true, false), entry(2, true, false), entry(3, false, false), entry(4, false, false)];
        let ids = |xs: Vec<&Entry>| xs.into_iter().map(|e| e.row.id).collect::<Vec<_>>();
        assert_eq!(ids(prefetch_candidates(&list, None, |_| false)), Vec::<i64>::new());
        // Opening round #1 skips #1 and warms #3 (within the top PREFETCH other open entries).
        assert_eq!(ids(prefetch_candidates(&list, Some(1), |_| false)), vec![3]);
        // Once #1 is practiced today, #2 and #3 are the top PREFETCH open entries, so only #3 needs prep.
        let after = vec![entry(1, true, true), entry(2, true, false), entry(3, false, false), entry(4, false, false)];
        assert_eq!(ids(prefetch_candidates(&after, None, |_| false)), vec![3]);
    }
}
