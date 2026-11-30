//! Lesen: German texts you read anyway; double-clicking a word or selecting a phrase explains it
//! in context and can turn it into a card in Eigene Karten. One cached background AI pass prepares
//! each reading (hides stray non-prose paragraphs, extracts C1–C2 phrases, and writes a reaction prompt).

use std::collections::HashSet;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::{ApiResult, bad_request, not_found};
use crate::prompts::{self, ReadingPrep, SentenceTask};
use crate::{Shared, ai, db, util};

/// Splits stored reading text into normalized paragraphs (shared by the AI prep numbering and the UI).
pub fn split_paragraphs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            if !cur.is_empty() {
                out.push(cur.join(" "));
                cur.clear();
            }
        } else {
            cur.extend(t.split_whitespace());
        }
    }
    if !cur.is_empty() {
        out.push(cur.join(" "));
    }
    out
}

/// Formats paragraphs as `[0] ...` for the AI prep call. For very long essays, includes the head plus
/// the last four paragraphs with their true indices so trailing bios/footnotes are still caught.
fn format_numbered(paras: &[String]) -> String {
    const MAX_CHARS: usize = 14_000;
    const HEAD_CHARS: usize = 10_000;
    const TAIL_COUNT: usize = 4;
    let total: usize = paras.iter().map(|p| p.len() + 8).sum();
    if total <= MAX_CHARS || paras.len() <= TAIL_COUNT + 2 {
        return paras.iter().enumerate().map(|(i, p)| format!("[{i}] {p}")).collect::<Vec<_>>().join("\n\n");
    }
    let tail_start = paras.len() - TAIL_COUNT;
    let mut lines = Vec::new();
    let mut used = 0;
    for (i, p) in paras[..tail_start].iter().enumerate() {
        if used + p.len() > HEAD_CHARS && !lines.is_empty() {
            lines.push("[...]".into());
            break;
        }
        used += p.len();
        lines.push(format!("[{i}] {p}"));
    }
    for (i, p) in paras[tail_start..].iter().enumerate() {
        lines.push(format!("[{}] {p}", tail_start + i));
    }
    lines.join("\n\n")
}

/// Validates and cleans the AI prep response (never allows dropping more than a third of the article).
fn tidy_prep(mut prep: ReadingPrep, paras: &[String]) -> ReadingPrep {
    let para_count = paras.len();
    prep.drop_paragraphs.retain(|&i| i < para_count);
    prep.drop_paragraphs.sort_unstable();
    prep.drop_paragraphs.dedup();
    if prep.drop_paragraphs.len() * 3 > para_count || para_count.saturating_sub(prep.drop_paragraphs.len()) < 2 {
        prep.drop_paragraphs.clear();
    }
    let dropped: HashSet<usize> = prep.drop_paragraphs.iter().copied().collect();
    let kept_text: String = paras
        .iter()
        .enumerate()
        .filter(|(i, _)| !dropped.contains(i))
        .map(|(_, p)| p.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    prep.glosses = prep
        .glosses
        .into_iter()
        .filter(|g| !g.de.trim().is_empty())
        .map(prompts::tidy_gloss)
        .map(|mut g| {
            if !kept_text.is_empty() && !crate::text::contains_whole_phrase(&kept_text, &g.stelle) {
                g.stelle = if crate::text::contains_whole_phrase(&kept_text, &g.de) { g.de.clone() } else { String::new() };
            }
            g
        })
        .take(10)
        .collect();
    prep.reaction_prompt = prep.reaction_prompt.trim().to_string();
    let mut seen = HashSet::new();
    prep.reaction_phrases = prep
        .reaction_phrases
        .into_iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty() && seen.insert(p.to_lowercase()))
        .take(3)
        .collect();
    prep
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct SavedReaction {
    answer: String,
    feedback: Value,
    attempt_id: i64,
}

pub async fn list(State(st): State<Shared>) -> ApiResult {
    let db = st.db();
    let mut stmt = db.prepare("SELECT id, created_at, title, reaction IS NOT NULL FROM readings ORDER BY id DESC LIMIT 100")?;
    let rows: Vec<Value> = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "created_at": r.get::<_, i64>(1)?,
                "title": r.get::<_, String>(2)?,
                "reacted": r.get::<_, bool>(3)?,
            }))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Json(json!({ "readings": rows })))
}

#[derive(Deserialize)]
pub struct NewReading {
    #[serde(default)]
    title: String,
    text: String,
}

pub async fn create(State(st): State<Shared>, Json(req): Json<NewReading>) -> ApiResult {
    let text = req.text.trim();
    if text.split_whitespace().count() < 5 {
        return Err(bad_request("Bitte einen deutschen Text einfügen"));
    }
    // Default title to the start of the text.
    let title = match req.title.trim() {
        "" => {
            let words: Vec<&str> = text.split_whitespace().take(6).collect();
            format!("{} …", words.join(" "))
        }
        t => t.to_string(),
    };
    let db = st.db();
    db.execute("INSERT INTO readings (created_at, title, text) VALUES (?1, ?2, ?3)", params![util::now(), title, text])?;
    Ok(Json(json!({ "id": db.last_insert_rowid() })))
}

pub async fn get(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    let (title, text, created_at, prep, reaction): (String, String, i64, Option<String>, Option<String>) = st
        .db()
        .query_row("SELECT title, text, created_at, prep, reaction FROM readings WHERE id = ?1", [id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .optional()?
        .ok_or_else(|| not_found("Text"))?;
    let paragraphs = split_paragraphs(&text);
    Ok(Json(json!({
        "id": id,
        "title": title,
        "text": text,
        "paragraphs": paragraphs,
        "created_at": created_at,
        "prep": prep.and_then(|s| serde_json::from_str::<Value>(&s).ok()),
        "reaction": reaction.and_then(|s| serde_json::from_str::<Value>(&s).ok()),
    })))
}

pub async fn delete(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    st.db().execute("DELETE FROM readings WHERE id = ?1", [id])?;
    Ok(Json(json!({ "ok": true })))
}

fn cached_prep(conn: &rusqlite::Connection, id: i64) -> anyhow::Result<Option<Value>> {
    let raw: Option<Option<String>> = conn.query_row("SELECT prep FROM readings WHERE id = ?1", [id], |r| r.get(0)).optional()?;
    Ok(raw.flatten().and_then(|s| serde_json::from_str(&s).ok()))
}

/// Runs the single cached AI pass on a reading: non-prose paragraph cleanup, C1–C2 phrases, and a
/// reaction prompt. Deduplicated across concurrent opens; finishes caching even if the caller leaves.
pub async fn prepare(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    let (title, text, existing): (String, String, Option<String>) = st
        .db()
        .query_row("SELECT title, text, prep FROM readings WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?
        .ok_or_else(|| not_found("Text"))?;
    if let Some(prep) = existing.and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
        return Ok(Json(json!({ "prep": prep })));
    }

    let prep = st
        .cached_or_spawn(
            format!("read_prep:{id}"),
            Duration::from_secs(90),
            "Die Vorbereitung dauert ungewöhnlich lange – bitte noch einmal versuchen.",
            |conn| cached_prep(conn, id),
            move |st_bg| async move {
                let paras = split_paragraphs(&text);
                let numbered = format_numbered(&paras);
                let (system, user) = prompts::reading_prepare(&title, &numbered);
                let raw: ReadingPrep = ai::ask_fast_timeout(&st_bg, &system, &user, 0.3, Duration::from_secs(90)).await?;
                let clean = tidy_prep(raw, &paras);
                let value = serde_json::to_value(&clean)?;
                if !clean.reaction_prompt.is_empty() {
                    st_bg.db().execute("UPDATE readings SET prep = ?2 WHERE id = ?1", params![id, value.to_string()])?;
                }
                Ok(value)
            },
        )
        .await?;
    Ok(Json(json!({ "prep": prep })))
}

#[derive(Deserialize)]
pub struct ReactReq {
    answer: String,
}

fn reaction_task(title: &str, prep: Option<&ReadingPrep>) -> SentenceTask {
    let prompt = prep
        .map(|p| p.reaction_prompt.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("Kurze Reaktion auf den Artikel „{title}“."));
    let chunks = prep.map(|p| p.reaction_phrases.clone()).unwrap_or_default();
    SentenceTask { kind: "reaktion".into(), title: title.to_string(), prompt, chunks, sentences: [2, 4], ..Default::default() }
}

fn store_reaction(
    conn: &rusqlite::Connection,
    reading_id: i64,
    task: &SentenceTask,
    answer: &str,
    fb: &prompts::SentenceFeedback,
    now: i64,
) -> anyhow::Result<(i64, Value)> {
    let (feedback, stored) = crate::writing::pack_short_feedback(task, "C1", fb)?;
    let attempt_id = db::with_tx(conn, || {
        let attempt_id = ai::record_feedback(conn, "read", reading_id, None, answer, &stored, &fb.errors, now)?;
        let saved = SavedReaction { answer: answer.to_string(), feedback: feedback.clone(), attempt_id };
        conn.execute("UPDATE readings SET reaction = ?2 WHERE id = ?1", params![reading_id, serde_json::to_string(&saved)?])?;
        Ok(attempt_id)
    })?;
    Ok((attempt_id, feedback))
}

fn replace_reaction(
    conn: &rusqlite::Connection,
    attempt: &db::Attempt,
    task: &SentenceTask,
    cefr: &str,
    fb: &prompts::SentenceFeedback,
) -> anyhow::Result<Value> {
    let (feedback, stored) = crate::writing::pack_short_feedback(task, cefr, fb)?;
    db::with_tx(conn, || {
        ai::replace_feedback(conn, attempt, &stored, &fb.errors)?;
        if attempt.ref_id > 0 {
            let saved = SavedReaction { answer: attempt.answer.clone(), feedback: feedback.clone(), attempt_id: attempt.id };
            conn.execute("UPDATE readings SET reaction = ?2 WHERE id = ?1", params![attempt.ref_id, serde_json::to_string(&saved)?])?;
        }
        Ok(())
    })?;
    Ok(feedback)
}

/// Grades the learner's 2–4 sentence reaction to an article using the same grading as Schreiben → Sätze.
pub async fn react(State(st): State<Shared>, Path(id): Path<i64>, Json(req): Json<ReactReq>) -> ApiResult {
    let answer = req.answer.trim();
    if answer.split_whitespace().count() < 3 {
        return Err(bad_request("Bitte schreib mindestens einen kurzen Satz"));
    }
    let (title, prep_raw): (String, Option<String>) = st
        .db()
        .query_row("SELECT title, prep FROM readings WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .ok_or_else(|| not_found("Text"))?;
    let prep: Option<ReadingPrep> = prep_raw.and_then(|s| serde_json::from_str(&s).ok());
    let task = reaction_task(&title, prep.as_ref());
    let fb = crate::writing::grade_short(&st, &task, answer, "C1").await?;
    let (attempt_id, feedback) = store_reaction(&st.db(), id, &task, answer, &fb, util::now())?;
    crate::error_practice::maybe_spawn_curate(st.clone());
    Ok(Json(json!({ "attempt_id": attempt_id, "answer": answer, "feedback": feedback })))
}

/// Rechecks a graded reading reaction.
pub async fn recheck(st: &Shared, attempt: &db::Attempt) -> ApiResult {
    let (task, cefr) = crate::writing::unpack_short_attempt(attempt, "C1");
    let fb = crate::writing::grade_short(st, &task, &attempt.answer, &cefr).await?;
    let feedback = replace_reaction(&st.db(), attempt, &task, &cefr, &fb)?;
    Ok(Json(json!({ "attempt_id": attempt.id, "answer": attempt.answer, "feedback": feedback })))
}

#[derive(Deserialize)]
pub struct ExplainReq {
    sentence: String,
    phrase: String,
}

/// One AI call: the expression in dictionary form (or the whole phrase), its meaning here, a note and
/// a gap sentence for the card.
pub async fn explain(State(st): State<Shared>, Json(req): Json<ExplainReq>) -> ApiResult {
    let phrase = req.phrase.trim();
    if phrase.is_empty() || phrase.split_whitespace().count() > 12 {
        return Err(bad_request("Bitte ein Wort oder einen kurzen Ausdruck markieren"));
    }
    // Deduplicate repeated or concurrent lookups of the same sentence+phrase.
    let sentence = req.sentence.trim().to_string();
    let phrase_owned = phrase.to_string();
    let key = format!("lesen:{sentence}|{phrase}");
    let key_bg = key.clone();
    let value = st
        .cached_or_spawn(
            format!("lesen_explain:{key}"),
            Duration::from_secs(45),
            "Die Erklärung dauert ungewöhnlich lange – bitte noch einmal versuchen.",
            |conn| Ok(db::cache_get(conn, &key)?.and_then(|s| serde_json::from_str::<Value>(&s).ok())),
            move |st_bg| async move {
                let r = ai::phrase_card(&st_bg, &phrase_owned, &sentence).await?;
                let value = serde_json::to_value(&r)?;
                db::cache_put(&st_bg.db(), &key_bg, &value.to_string(), util::now())?;
                Ok(value)
            },
        )
        .await?;
    Ok(Json(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_prep_and_reactions() {
        let text = "Erster Absatz\nmit Umbruch.\n\n  Zweiter Absatz.  \n\n\nDritter Absatz.";
        let paras = split_paragraphs(text);
        assert_eq!(paras, vec!["Erster Absatz mit Umbruch.", "Zweiter Absatz.", "Dritter Absatz."]);
        assert!(format_numbered(&paras).starts_with("[0] Erster Absatz mit Umbruch.\n\n[1] Zweiter Absatz."));

        let raw = ReadingPrep {
            drop_paragraphs: vec![9, 0, 9, 99],
            glosses: vec![prompts::Gloss {
                de: " in Kauf nehmen ".into(),
                stelle: " nahm das in Kauf ".into(),
                en: " to accept ".into(),
                satz: "Er ___ das Risiko.".into(),
                antworten: vec!["nahm in Kauf".into()],
            }],
            reaction_prompt: "  Stimmst du der Autorin zu?  ".into(),
            reaction_phrases: vec!["in Kauf nehmen".into(), "In Kauf nehmen".into(), "aufs Spiel setzen".into(), "a".into(), "b".into()],
        };
        let long_paras: Vec<String> = (0..10)
            .map(|i| if i == 2 { "Er nahm das in Kauf und ging weiter.".into() } else { format!("Absatz {i}.") })
            .collect();
        let clean = tidy_prep(raw, &long_paras);
        assert_eq!(clean.drop_paragraphs, vec![0, 9]);
        assert_eq!(clean.glosses[0].stelle, "nahm das in Kauf");
        assert_eq!(clean.reaction_prompt, "Stimmst du der Autorin zu?");
        assert_eq!(clean.reaction_phrases, vec!["in Kauf nehmen", "aufs Spiel setzen", "a"]);
        assert!(tidy_prep(ReadingPrep { drop_paragraphs: vec![0, 1, 2, 3], ..Default::default() }, &long_paras[..5]).drop_paragraphs.is_empty());

        let conn = db::open(":memory:").unwrap();
        conn.execute("INSERT INTO readings (created_at, title, text) VALUES (1, 'Test', 'Absatz eins.\n\nAbsatz zwei.')", []).unwrap();
        let rid = conn.last_insert_rowid();
        let task = reaction_task("Test", None);
        let fb = prompts::SentenceFeedback {
            corrected: "Ich finde das wichtig.".into(),
            errors: vec![prompts::ErrorItem { wrong: "wichtige".into(), right: "wichtig".into(), tag: "adjektivdeklination".into(), explanation: "prädikativ".into(), ..Default::default() }],
            comment: "Gut.".into(),
            ..Default::default()
        };
        let (aid, _) = store_reaction(&conn, rid, &task, "Ich finde das wichtige.", &fb, 1_700_000_000).unwrap();
        let attempt = db::get_attempt(&conn, aid).unwrap().unwrap();
        assert_eq!(attempt.kind, "read");
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM cards", [], |r| r.get::<_, i64>(0)).unwrap(), 0);

        let fb2 = prompts::SentenceFeedback { corrected: "Ich finde das wichtig.".into(), comment: "Passt.".into(), ..Default::default() };
        replace_reaction(&conn, &attempt, &task, "C1", &fb2).unwrap();
        let saved: SavedReaction = serde_json::from_str(&conn.query_row::<String, _, _>("SELECT reaction FROM readings WHERE id = ?1", [rid], |r| r.get(0)).unwrap()).unwrap();
        assert_eq!(saved.feedback["comment"], "Passt.");
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM errors WHERE attempt_id = ?1", [aid], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }
}
