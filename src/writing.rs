//! Writing practice: full texts (guided, open, rewrite, custom) and short
//! 2–4 sentence drills ("Sätze" with history), independent of FSRS.

use axum::Json;
use axum::extract::{Path, State};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiResult, bad_request, not_found};
use crate::prompts::{self, SENTENCE_KINDS, SentenceTask, WritingPhrase};
use crate::{Shared, ai, db, util};

fn word_target(level: &str) -> [u32; 2] {
    match level {
        "guided" => [60, 100],
        "open" => [120, 180],
        "rewrite" => [80, 140],
        _ => [80, 200],
    }
}

/// CEFR level for task and suggestions (B1–C2).
fn default_cefr() -> String {
    "B2".into()
}

fn tidy_phrases(mut phrases: Vec<WritingPhrase>, cands: &[(String, String)]) -> Vec<WritingPhrase> {
    let mut seen = std::collections::HashSet::new();
    phrases.retain_mut(|p| {
        p.de = p.de.trim().to_string();
        if p.de.is_empty() || !seen.insert(p.de.to_lowercase()) {
            return false;
        }
        if !cands.iter().any(|(id, _)| *id == p.id) {
            p.id.clear();
        }
        true
    });
    phrases.truncate(4);
    phrases
}

fn tidy_writing_task(mut t: prompts::WritingTask, level: &str, cands: &[(String, String)]) -> prompts::WritingTask {
    t.title = t.title.trim().to_string();
    t.task = t.task.trim().to_string();
    t.source = t.source.trim().to_string();
    if level == "rewrite" {
        if t.source.is_empty() && !t.task.is_empty() {
            t.source = std::mem::take(&mut t.task);
        }
        if t.task.is_empty() {
            t.task = "Flüssig und natürlich umschreiben".into();
        }
    } else {
        t.source.clear();
    }
    t.phrases = tidy_phrases(t.phrases, cands);
    t
}

fn recent_writing_titles(conn: &rusqlite::Connection) -> anyhow::Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT title FROM writings ORDER BY id DESC LIMIT 10")?;
    Ok(stmt.query_map([], |r| r.get::<_, String>(0))?.filter_map(|r| r.ok()).collect())
}

#[derive(Deserialize)]
pub struct TaskReq {
    level: String,
    #[serde(default = "default_cefr")]
    cefr: String,
    #[serde(default)]
    topic: String,
}

pub async fn task(State(st): State<Shared>, Json(req): Json<TaskReq>) -> ApiResult {
    let words = word_target(&req.level);
    let (cands, avoid) = {
        let db = st.db();
        (crate::forms_api::phrase_candidates(&st, &db, 20)?, recent_writing_titles(&db)?)
    };
    let topic = match req.topic.trim() {
        "" => util::pick(&prompts::TOPICS).to_string(),
        t => t.to_string(),
    };
    let list: Vec<String> = cands.iter().map(|(id, de)| format!("{id} | {de}")).collect();
    let (system, user) = prompts::writing_task(&req.level, &topic, &list.join("\n"), &req.cefr, &avoid);
    let raw: prompts::WritingTask = if req.level == "rewrite" {
        ai::ask(&st, &system, &user, 0.9).await?
    } else {
        ai::ask_fast(&st, &system, &user, 0.9).await?
    };
    let t = tidy_writing_task(raw, &req.level, &cands);
    Ok(Json(json!({ "title": t.title, "task": t.task, "source": t.source, "words": words, "phrases": t.phrases })))
}

#[derive(Deserialize)]
pub struct SubmitReq {
    level: String,
    title: String,
    task: String,
    #[serde(default)]
    source: String,
    text: String,
    #[serde(default, alias = "suggested")]
    phrases: Vec<WritingPhrase>,
    #[serde(default = "default_cefr")]
    cefr: String,
}

fn store_writing_attempt(
    conn: &rusqlite::Connection,
    req: &SubmitReq,
    text: &str,
    fb: &prompts::WritingFeedback,
    now: i64,
) -> anyhow::Result<(i64, i64, Value, usize, i64)> {
    let words = text.split_whitespace().count() as i64;
    let feedback = serde_json::to_value(fb)?;
    let used: Vec<String> = fb.used.iter().filter(|u| req.phrases.iter().any(|p| !p.id.is_empty() && p.id == **u)).cloned().collect();
    let (id, attempt_id, credited) = db::with_tx(conn, || {
        conn.execute(
            "INSERT INTO writings (created_at, level, title, task, source, text, feedback, words, cefr) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![now, req.level, req.title, req.task, req.source.trim(), text, feedback.to_string(), words, req.cefr],
        )?;
        let id = conn.last_insert_rowid();
        let attempt_id = ai::record_feedback(conn, "write", id, None, text, &feedback, &fb.errors, now)?;
        let credited = crate::forms_api::credit_used(conn, &used, now)?;
        Ok((id, attempt_id, credited))
    })?;
    Ok((id, attempt_id, feedback, credited, words))
}

pub async fn submit(State(st): State<Shared>, Json(req): Json<SubmitReq>) -> ApiResult {
    let text = req.text.trim();
    if text.split_whitespace().count() < 5 {
        return Err(bad_request("Bitte schreib mindestens ein paar Sätze"));
    }
    let phrases: Vec<String> = req
        .phrases
        .iter()
        .filter(|p| !p.de.trim().is_empty())
        .map(|p| if p.id.is_empty() { p.de.clone() } else { format!("{} | {}", p.id, p.de) })
        .collect();
    let fb = grade(&st, &req.level, &req.task, req.source.trim(), text, &phrases.join("\n"), &req.cefr).await?;
    let (id, attempt_id, feedback, credited, words) = store_writing_attempt(&st.db(), &req, text, &fb, util::now())?;
    crate::error_practice::spawn_curate_now(st.clone());
    Ok(Json(json!({ "id": id, "attempt_id": attempt_id, "feedback": feedback, "credited": credited, "words": words })))
}

async fn grade(st: &Shared, level: &str, task: &str, source: &str, text: &str, phrases: &str, cefr: &str) -> anyhow::Result<prompts::WritingFeedback> {
    let prompt = if level == "rewrite" || !source.is_empty() {
        prompts::writing_rewrite_grade(task, source, text, phrases, st.cur.tag_list(), cefr)
    } else {
        prompts::writing_grade(task, text, phrases, st.cur.tag_list(), cefr)
    };
    ai::grade_timeout(st, prompt, text, 0.1, std::time::Duration::from_secs(90)).await
}

/// Rechecks a writing at its original CEFR level without double-crediting suggested phrases.
pub async fn recheck(st: &Shared, attempt: &db::Attempt) -> ApiResult {
    let (level, task, source, text, cefr): (String, String, String, String, String) = st
        .db()
        .query_row("SELECT level, task, source, text, cefr FROM writings WHERE id = ?1", [attempt.ref_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .optional()?
        .ok_or_else(|| not_found("Text"))?;
    let cefr = if cefr.is_empty() { default_cefr() } else { cefr };
    let fb = grade(st, &level, &task, &source, &text, "", &cefr).await?;
    let feedback = serde_json::to_value(&fb)?;
    let db = st.db();
    db::with_tx(&db, || {
        db.execute("UPDATE writings SET feedback = ?2 WHERE id = ?1", params![attempt.ref_id, feedback.to_string()])?;
        ai::replace_feedback(&db, attempt, &feedback, &fb.errors)
    })?;
    Ok(Json(json!({ "id": attempt.ref_id, "attempt_id": attempt.id, "feedback": feedback })))
}

// ---------- sentence drills (2–4 sentences, no FSRS impact) ----------

fn pick_kind(requested: Option<&str>) -> &'static str {
    if let Some(k) = requested.and_then(|r| SENTENCE_KINDS.iter().copied().find(|k| *k == r)) {
        return k;
    }
    util::pick(&SENTENCE_KINDS)
}

fn sentence_target(kind: &str) -> [u32; 2] {
    match kind {
        "ausdruck" => [2, 3],
        _ => [2, 4],
    }
}

fn fallback_title(t: &SentenceTask) -> String {
    if !t.title.is_empty() {
        return t.title.clone();
    }
    let src = if !t.starter.is_empty() {
        t.starter.as_str()
    } else if !t.chunks.is_empty() {
        t.chunks[0].as_str()
    } else {
        t.prompt.as_str()
    };
    let words: Vec<&str> = src.split_whitespace().take(5).collect();
    if words.is_empty() { "Übung".into() } else { words.join(" ") }
}

fn tidy_sentence_task(mut t: SentenceTask, kind: &str) -> SentenceTask {
    t.kind = kind.to_string();
    t.title = t.title.trim().to_string();
    t.prompt = t.prompt.trim().to_string();
    t.starter = t.starter.trim().trim_end_matches(['…', '.']).trim().to_string();
    t.source.clear();
    t.chunks = t.chunks.into_iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).take(3).collect();
    if kind == "anfang" {
        t.chunks.clear();
    } else {
        t.starter.clear();
    }
    t.title = fallback_title(&t);
    t.sentences = sentence_target(kind);
    t
}

/// Grades a short response (Schreiben → Sätze or Lesen reaction), delegating legacy `umschreiben` rows to `writing_rewrite_grade`.
pub(crate) async fn grade_short(
    st: &Shared,
    task: &SentenceTask,
    answer: &str,
    cefr: &str,
) -> anyhow::Result<prompts::SentenceFeedback> {
    if task.kind == "umschreiben" && !task.source.is_empty() {
        let prompt = prompts::writing_rewrite_grade(&task.prompt, &task.source, answer, &task.chunks.join("\n"), st.cur.tag_list(), cefr);
        let wfb: prompts::WritingFeedback = ai::grade_timeout(st, prompt, answer, 0.1, std::time::Duration::from_secs(75)).await?;
        return Ok(prompts::SentenceFeedback {
            corrected: wfb.corrected,
            errors: wfb.errors,
            improvements: wfb.improvements,
            comment: wfb.comment,
            model: wfb.model,
        });
    }
    let prompt = prompts::sentence_grade(task, answer, cefr, st.cur.tag_list());
    ai::grade_timeout(st, prompt, answer, 0.1, std::time::Duration::from_secs(75)).await
}

/// Wraps `SentenceFeedback` with `_task` and `_cefr` metadata for attempt storage/rechecks; returns `(public_feedback, stored_feedback)`.
pub(crate) fn pack_short_feedback(task: &SentenceTask, cefr: &str, fb: &prompts::SentenceFeedback) -> anyhow::Result<(Value, Value)> {
    let feedback = serde_json::to_value(fb)?;
    let mut stored = feedback.clone();
    stored["_task"] = serde_json::to_value(task)?;
    stored["_cefr"] = json!(cefr);
    Ok((feedback, stored))
}

/// Extracts `(task, cefr)` from a stored short-grading attempt (`sentence` or `read`).
pub(crate) fn unpack_short_attempt(attempt: &db::Attempt, default_level: &str) -> (SentenceTask, String) {
    let task: SentenceTask = serde_json::from_value(attempt.feedback["_task"].clone()).unwrap_or_default();
    let cefr = attempt.feedback["_cefr"].as_str().filter(|s| !s.is_empty()).unwrap_or(default_level).to_string();
    (task, cefr)
}

fn recent_sentence_avoid(conn: &rusqlite::Connection) -> anyhow::Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT title, task FROM sentence_tasks ORDER BY id DESC LIMIT 10")?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .filter_map(|r| r.ok())
        .map(|(title, raw)| {
            let t: SentenceTask = serde_json::from_str(&raw).unwrap_or_default();
            if !t.source.is_empty() {
                let lead: String = t.source.chars().take(60).collect();
                format!("{title}: {lead}")
            } else if !t.chunks.is_empty() {
                format!("{title} ({})", t.chunks.join(", "))
            } else if !t.starter.is_empty() {
                format!("{title}: {}", t.starter)
            } else {
                title
            }
        })
        .collect();
    Ok(rows)
}

#[derive(Deserialize)]
pub struct SentenceTaskReq {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default = "default_cefr")]
    cefr: String,
    #[serde(default)]
    topic: String,
}

pub async fn sentence_task(State(st): State<Shared>, Json(req): Json<SentenceTaskReq>) -> ApiResult {
    let kind = pick_kind(req.kind.as_deref());
    let topic = match req.topic.trim() {
        "" => util::pick(&prompts::TOPICS).to_string(),
        t => t.to_string(),
    };
    let (avoid, inspiration) = {
        let db = st.db();
        let avoid = recent_sentence_avoid(&db)?;
        let inspiration = crate::forms_api::random_phrases(&st, &db, 10, &avoid)?;
        (avoid, inspiration)
    };
    let (system, user) = prompts::sentence_task(kind, &topic, &req.cefr, &inspiration, &avoid);
    let raw: SentenceTask = ai::ask_fast(&st, &system, &user, 0.9).await?;
    let task = tidy_sentence_task(raw, kind);
    let now = util::now();
    let db = st.db();
    db.execute(
        "INSERT INTO sentence_tasks (created_at, kind, cefr, title, task) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![now, task.kind, req.cefr, task.title, serde_json::to_string(&task)?],
    )?;
    let id = db.last_insert_rowid();
    Ok(Json(json!({ "id": id, "created_at": now, "cefr": req.cefr, "task": task })))
}

#[derive(Deserialize)]
pub struct SentenceGradeReq {
    #[serde(default)]
    id: Option<i64>,
    task: SentenceTask,
    #[serde(default = "default_cefr")]
    cefr: String,
    answer: String,
}

fn store_sentence_attempt(
    conn: &rusqlite::Connection,
    task_id: Option<i64>,
    task: &SentenceTask,
    cefr: &str,
    answer: &str,
    fb: &prompts::SentenceFeedback,
    now: i64,
) -> anyhow::Result<(i64, i64, Value)> {
    let (feedback, stored) = pack_short_feedback(task, cefr, fb)?;
    let (id, attempt_id) = db::with_tx(conn, || {
        let existing_ok = match task_id {
            Some(id) => conn
                .query_row("SELECT 1 FROM sentence_tasks WHERE id = ?1", [id], |_| Ok(()))
                .optional()?
                .is_some(),
            None => false,
        };
        let id = if existing_ok {
            task_id.unwrap()
        } else {
            let kind = pick_kind(Some(&task.kind));
            let clean = tidy_sentence_task(task.clone(), kind);
            conn.execute(
                "INSERT INTO sentence_tasks (created_at, kind, cefr, title, task) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![now, clean.kind, cefr, clean.title, serde_json::to_string(&clean)?],
            )?;
            conn.last_insert_rowid()
        };
        let attempt_id = ai::record_feedback(conn, "sentence", id, None, answer, &stored, &fb.errors, now)?;
        conn.execute(
            "UPDATE sentence_tasks SET answer = ?2, feedback = ?3, attempt_id = ?4 WHERE id = ?1",
            params![id, answer, feedback.to_string(), attempt_id],
        )?;
        Ok((id, attempt_id))
    })?;
    Ok((id, attempt_id, feedback))
}

fn replace_sentence_attempt(
    conn: &rusqlite::Connection,
    attempt: &db::Attempt,
    task: &SentenceTask,
    cefr: &str,
    fb: &prompts::SentenceFeedback,
) -> anyhow::Result<Value> {
    let (feedback, stored) = pack_short_feedback(task, cefr, fb)?;
    db::with_tx(conn, || {
        ai::replace_feedback(conn, attempt, &stored, &fb.errors)?;
        if attempt.ref_id > 0 {
            conn.execute("UPDATE sentence_tasks SET feedback = ?2 WHERE id = ?1", params![attempt.ref_id, feedback.to_string()])?;
        }
        Ok(())
    })?;
    Ok(feedback)
}

pub async fn sentence_grade(State(st): State<Shared>, Json(req): Json<SentenceGradeReq>) -> ApiResult {
    let answer = req.answer.trim();
    if answer.split_whitespace().count() < 3 {
        return Err(bad_request("Bitte schreib mindestens einen kurzen Satz"));
    }
    let fb = grade_short(&st, &req.task, answer, &req.cefr).await?;
    let (id, attempt_id, feedback) = store_sentence_attempt(&st.db(), req.id, &req.task, &req.cefr, answer, &fb, util::now())?;
    crate::error_practice::maybe_spawn_curate(st.clone());
    Ok(Json(json!({ "id": id, "attempt_id": attempt_id, "feedback": feedback })))
}

pub async fn recheck_sentence(st: &Shared, attempt: &db::Attempt) -> ApiResult {
    let (task, cefr) = unpack_short_attempt(attempt, "B2");
    let fb = grade_short(st, &task, &attempt.answer, &cefr).await?;
    let feedback = replace_sentence_attempt(&st.db(), attempt, &task, &cefr, &fb)?;
    Ok(Json(json!({ "id": attempt.ref_id, "attempt_id": attempt.id, "feedback": feedback })))
}

/// Past and open sentence drills, newest first.
pub async fn sentence_list(State(st): State<Shared>) -> ApiResult {
    let db = st.db();
    let mut stmt = db.prepare(
        "SELECT id, created_at, kind, cefr, title, answer, json_array_length(json_extract(feedback, '$.errors'))
         FROM sentence_tasks ORDER BY id DESC LIMIT 100",
    )?;
    let rows: Vec<Value> = stmt
        .query_map([], |r| {
            let answer: Option<String> = r.get(5)?;
            let words = answer.as_deref().map_or(0, |a| a.split_whitespace().count());
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "created_at": r.get::<_, i64>(1)?,
                "kind": r.get::<_, String>(2)?,
                "cefr": r.get::<_, String>(3)?,
                "title": r.get::<_, String>(4)?,
                "done": answer.is_some(),
                "words": words,
                "errors": r.get::<_, Option<i64>>(6)?.unwrap_or(0),
            }))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Json(json!({ "sentences": rows })))
}

pub async fn sentence_get(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    let db = st.db();
    let row = db
        .query_row(
            "SELECT created_at, cefr, task, answer, feedback, attempt_id FROM sentence_tasks WHERE id = ?1",
            [id],
            |r| {
                let task: Value = serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default();
                let answer: Option<String> = r.get(3)?;
                let feedback: Option<Value> = r.get::<_, Option<String>>(4)?.and_then(|s| serde_json::from_str(&s).ok());
                let words = answer.as_deref().map_or(0, |a| a.split_whitespace().count());
                Ok(json!({
                    "id": id,
                    "created_at": r.get::<_, i64>(0)?,
                    "cefr": r.get::<_, String>(1)?,
                    "task": task,
                    "answer": answer,
                    "words": words,
                    "feedback": feedback,
                    "attempt_id": r.get::<_, Option<i64>>(5)?,
                }))
            },
        )
        .optional()?
        .ok_or_else(|| not_found("Übung"))?;
    Ok(Json(row))
}

pub async fn sentence_delete(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    st.db().execute("DELETE FROM sentence_tasks WHERE id = ?1", [id])?;
    Ok(Json(json!({ "ok": true })))
}

/// Past writings, newest first.
pub async fn list(State(st): State<Shared>) -> ApiResult {
    let db = st.db();
    let mut stmt = db.prepare(
        "SELECT id, created_at, level, title, words, json_array_length(json_extract(feedback, '$.errors')) FROM writings ORDER BY id DESC LIMIT 100",
    )?;
    let rows: Vec<Value> = stmt
        .query_map([], |r| {
            Ok(json!({ "id": r.get::<_, i64>(0)?, "created_at": r.get::<_, i64>(1)?, "level": r.get::<_, String>(2)?,
                "title": r.get::<_, String>(3)?, "words": r.get::<_, i64>(4)?, "errors": r.get::<_, Option<i64>>(5)?.unwrap_or(0) }))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Json(json!({ "writings": rows })))
}

pub async fn get(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    let db = st.db();
    let row = db
        .query_row("SELECT created_at, level, title, task, source, text, feedback, words, cefr FROM writings WHERE id = ?1", [id], |r| {
            Ok(json!({ "id": id, "created_at": r.get::<_, i64>(0)?, "level": r.get::<_, String>(1)?, "title": r.get::<_, String>(2)?,
                "task": r.get::<_, String>(3)?, "source": r.get::<_, String>(4)?, "text": r.get::<_, String>(5)?,
                "feedback": serde_json::from_str::<Value>(&r.get::<_, String>(6)?).unwrap_or_default(), "words": r.get::<_, i64>(7)?,
                "cefr": r.get::<_, String>(8)? }))
        })
        .optional()?
        .ok_or_else(|| not_found("Text"))?;
    let mut row = row;
    row["attempt_id"] = json!(db::attempt_for(&db, "write", id)?.last().map(|a| a.0));
    Ok(Json(row))
}

pub async fn delete(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    st.db().execute("DELETE FROM writings WHERE id = ?1", [id])?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curriculum::Curriculum;
    use crate::prompts::{ErrorItem, SentenceFeedback};

    #[test]
    fn writing_rewrite_and_sentences() {
        // `tidy_sentence_task` normalizes each kind and caps chunks at 3.
        let anfang = tidy_sentence_task(
            SentenceTask {
                kind: "".into(), title: " Rückblick ".into(), prompt: " Alltag ".into(),
                starter: "Im Nachhinein wäre es besser gewesen, … ".into(), source: "ignored".into(),
                chunks: vec!["x".into()], sentences: [0, 0],
            },
            "anfang",
        );
        assert_eq!((anfang.kind.as_str(), anfang.title.as_str(), anfang.starter.as_str(), anfang.sentences), ("anfang", "Rückblick", "Im Nachhinein wäre es besser gewesen,", [2, 4]));
        assert!(anfang.source.is_empty() && anfang.chunks.is_empty());

        let ausdruck = tidy_sentence_task(
            SentenceTask {
                prompt: "Abwägung im Job".into(), starter: "x".into(), source: "ignored".into(),
                chunks: vec![" in Betracht ziehen ".into(), "".into(), "allerdings".into(), "auf Dauer".into(), "extra".into()],
                ..Default::default()
            },
            "ausdruck",
        );
        assert_eq!((ausdruck.title.as_str(), ausdruck.sentences), ("in Betracht ziehen", [2, 3]));
        assert_eq!(ausdruck.chunks, vec!["in Betracht ziehen", "allerdings", "auf Dauer"]);
        assert!(ausdruck.starter.is_empty() && ausdruck.source.is_empty());

        // Sentence attempts & rechecks store improvements and never touch FSRS cards.
        let conn = db::open(":memory:").unwrap();
        let cur = Curriculum::load().unwrap();
        db::sync_cards(&conn, &cur).unwrap();
        let before_cards = db::all_cards(&conn).unwrap();
        let before_forms = db::form_cards(&conn).unwrap();

        let task = SentenceTask {
            kind: "ausdruck".into(), title: "Wohnung und Arbeitsweg".into(), prompt: "Umzug".into(),
            chunks: vec!["in Kauf nehmen".into(), "auf Dauer".into()], sentences: [2, 3], ..Default::default()
        };
        let fb = SentenceFeedback {
            corrected: "Ich nehme den Weg in Kauf.".into(),
            errors: vec![ErrorItem { wrong: "die Weg".into(), right: "den Weg".into(), tag: "genus".into(), explanation: "Maskulinum: der Weg.".into(), ..Default::default() }],
            comment: "Gut eingesetzt.".into(),
            ..Default::default()
        };
        let (task_id, attempt_id, _) = store_sentence_attempt(&conn, None, &task, "B2", "Ich nehme die Weg in Kauf.", &fb, 1_700_000_000).unwrap();
        let attempt = db::get_attempt(&conn, attempt_id).unwrap().unwrap();
        assert_eq!((attempt.kind.as_str(), attempt.ref_id, attempt.feedback["_cefr"].as_str()), ("sentence", task_id, Some("B2")));
        assert_eq!(recent_sentence_avoid(&conn).unwrap().len(), 1);

        replace_sentence_attempt(&conn, &attempt, &task, "B2", &SentenceFeedback { corrected: "Ich nehme den Weg in Kauf.".into(), comment: "Passt.".into(), ..Default::default() }).unwrap();
        assert_eq!(conn.query_row::<i64, _, _>("SELECT COUNT(*) FROM errors WHERE attempt_id = ?1", [attempt_id], |r| r.get(0)).unwrap(), 0);
        assert!(conn.query_row::<String, _, _>("SELECT feedback FROM sentence_tasks WHERE id = ?1", [task_id], |r| r.get(0)).unwrap().contains("Passt."));

        for (id, c) in &db::all_cards(&conn).unwrap() {
            let b = &before_cards[id];
            assert_eq!((c.state, c.due, c.priority), (b.state, b.due, b.priority));
        }
        assert_eq!(before_forms.len(), db::form_cards(&conn).unwrap().len());

        // Writing rewrite task tidying, fallback, and persistence.
        let wt = tidy_writing_task(
            prompts::WritingTask {
                title: " Verspätete Lieferung ".into(), task: " Sachlich und knapp formulieren ".into(),
                source: " Ich habe ein Paket bestellt. Es ist noch nicht da. ".into(),
                phrases: vec![
                    WritingPhrase { de: " bislang ".into(), id: "bad-id".into() },
                    WritingPhrase { de: "eintreffen".into(), id: "wortschatz:1".into() },
                    WritingPhrase { de: "bislang".into(), id: "".into() },
                ],
            },
            "rewrite",
            &[("wortschatz:1".into(), "eintreffen".into())],
        );
        assert_eq!((wt.source.as_str(), wt.phrases.len(), wt.phrases[0].id.as_str(), wt.phrases[1].id.as_str()), ("Ich habe ein Paket bestellt. Es ist noch nicht da.", 2, "", "wortschatz:1"));
        let wt_fb = tidy_writing_task(prompts::WritingTask { title: "Test".into(), task: "Satz eins. Satz zwei.".into(), ..Default::default() }, "rewrite", &[]);
        assert_eq!((wt_fb.source.as_str(), wt_fb.task.as_str()), ("Satz eins. Satz zwei.", "Flüssig und natürlich umschreiben"));

        let req = SubmitReq {
            level: "rewrite".into(), title: wt.title, task: wt.task, source: wt.source,
            text: "Mein am Montag bestelltes Paket ist bislang nicht eingetroffen.".into(),
            phrases: wt.phrases, cefr: "C1".into(),
        };
        let wfb = prompts::WritingFeedback {
            corrected: req.text.clone(),
            improvements: vec![crate::prompts::Improvement { original: "bestelltes Paket".into(), better: "aufgegebene Bestellung".into(), why: "Sachlicher".into() }],
            model: "Da meine am Montag aufgegebene Bestellung bislang nicht eingetroffen ist, bitte ich um eine kurze Rückmeldung.".into(),
            ..Default::default()
        };
        let (wid, aid, _, _, words) = store_writing_attempt(&conn, &req, &req.text, &wfb, 1_700_000_000).unwrap();
        assert!(words >= 8);
        let (saved_src, saved_fb): (String, String) = conn.query_row("SELECT source, feedback FROM writings WHERE id = ?1", [wid], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(saved_src, "Ich habe ein Paket bestellt. Es ist noch nicht da.");
        assert!(saved_fb.contains("kurze Rückmeldung"));
        assert_eq!(conn.query_row::<i64, _, _>("SELECT COUNT(*) FROM improvements WHERE attempt_id = ?1", [aid], |r| r.get(0)).unwrap(), 1);
    }
}
