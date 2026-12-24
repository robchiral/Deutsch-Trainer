//! Schreiben: short written conversations. A question is always waiting (written ahead in the background), or the learner
//! names their own topic. Each message gets the partner's reply and a correction in one AI call; errors are logged for
//! review and stats without altering FSRS schedules. "Auswerten" closes a conversation with things to work on.

use std::sync::atomic::{AtomicI64, Ordering};

use axum::Json;
use axum::extract::{Path, Query, State};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::{ApiResult, bad_request, not_found};
use crate::{Shared, ai, db, prompts, util};

const LEVEL: &str = "B2";

// `conversations.scenario`: where a conversation comes from.
const QUESTION: &str = "frage";
const SKIPPED: &str = "uebersprungen";
const OWN_TOPIC: &str = "eigene";

/// Fewer unanswered questions than this and the next ones are written, so "Andere Frage" never waits.
const MIN_WAITING: i64 = 2;
const BATCH: usize = 3;
const PREPARE: &str = "talk_questions";
const RETRY_SECS: i64 = 10 * 60;
static FAILED_AT: AtomicI64 = AtomicI64::new(0);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Message {
    /// "partner" or "learner"
    pub role: String,
    pub text: String,
    /// For learner messages: the correction (corrected, errors, better, attempt_id).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feedback: Option<Value>,
}

/// Topics of the latest conversations and questions, so new ones differ.
fn recent_topics(conn: &Connection) -> anyhow::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT COALESCE(json_extract(setup, '$.title'), ''), COALESCE(json_extract(messages, '$[0].text'), '') FROM conversations ORDER BY id DESC LIMIT 20",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.into_iter().map(|(title, opening)| format!("{title}: {}", opening.chars().take(140).collect::<String>())).collect())
}

fn insert(conn: &Connection, source: &str, setup: &prompts::TalkSetup, now: i64) -> anyhow::Result<i64> {
    let messages = [Message { role: "partner".into(), text: setup.opening.clone(), feedback: None }];
    conn.execute(
        "INSERT INTO conversations (created_at, scenario, cefr, messages, setup) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![now, source, LEVEL, serde_json::to_string(&messages)?, serde_json::to_string(setup)?],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Trims a generated setup; None if it cannot be answered (no opening or no question).
fn tidy_setup(mut s: prompts::TalkSetup) -> Option<prompts::TalkSetup> {
    for f in [&mut s.title, &mut s.context, &mut s.role, &mut s.opening] {
        *f = f.trim().to_string();
    }
    s.scenario.clear();
    if s.title.is_empty() {
        s.title = "Unterhaltung".into();
    }
    s.opening.contains('?').then_some(s)
}

// ---------- the waiting question ----------

const WAITING_SQL: &str = "scenario = 'frage' AND json_array_length(messages) = 1";

/// Oldest unanswered question and how many are waiting.
fn waiting(conn: &Connection) -> anyhow::Result<(Option<i64>, i64)> {
    Ok(conn.query_row(&format!("SELECT MIN(id), COUNT(*) FROM conversations WHERE {WAITING_SQL}"), [], |r| Ok((r.get(0)?, r.get(1)?)))?)
}

/// Writes the next questions in the background if too few are waiting; true while they are being written.
/// After a failure the next try waits a while, unless the learner asks for it (`retry`).
pub fn maybe_prepare(st: &Shared, retry: bool) -> bool {
    if st.is_inflight(PREPARE) {
        return true;
    }
    let now = util::now();
    let wanted = || -> anyhow::Result<bool> {
        let db = st.db();
        Ok(waiting(&db)?.1 < MIN_WAITING
            && (retry || now - FAILED_AT.load(Ordering::Relaxed) >= RETRY_SECS)
            && ai::background_ready(&db, &st.llm, &db::get_settings(&db)?, now)?)
    };
    if !wanted().unwrap_or(false) {
        return false;
    }
    let Ok(guard) = st.try_inflight(PREPARE) else { return true };
    let st = st.clone();
    tokio::spawn(async move {
        let _guard = guard;
        if let Err(e) = write_questions(&st).await {
            FAILED_AT.store(util::now(), Ordering::Relaxed);
            eprintln!("Fragen für Schreiben: {e:#}");
        }
    });
    true
}

async fn write_questions(st: &Shared) -> anyhow::Result<()> {
    let avoid = recent_topics(&st.db())?;
    let mut themes: Vec<&str> = Vec::new();
    while themes.len() < BATCH {
        let t = util::pick(&prompts::TOPICS);
        if !themes.contains(&t) {
            themes.push(t);
        }
    }
    let (system, user) = prompts::talk_questions(BATCH, &themes, LEVEL, &avoid);
    let out: prompts::TalkQuestions = ai::ask_background(st, &system, &user, 0.9).await?;
    let setups: Vec<prompts::TalkSetup> = out.questions.into_iter().filter_map(tidy_setup).take(BATCH).collect();
    anyhow::ensure!(!setups.is_empty(), "keine brauchbare Frage");
    let db = st.db();
    db::with_tx(&db, || setups.iter().try_for_each(|s| insert(&db, QUESTION, s, util::now()).map(|_| ())))
}

#[derive(Deserialize)]
pub struct QuestionQuery {
    #[serde(default)]
    retry: bool,
}

pub async fn question(State(st): State<Shared>, Query(q): Query<QuestionQuery>) -> ApiResult {
    waiting_question(&st, q.retry)
}

/// The question waiting to be answered: `ready` (with the conversation), `preparing` or `off` (no AI available).
fn waiting_question(st: &Shared, retry: bool) -> ApiResult {
    let preparing = maybe_prepare(st, retry);
    let db = st.db();
    let talk = match waiting(&db)?.0 {
        Some(id) => Some(detail(&db, id)?),
        None => None,
    };
    let state = if talk.is_some() { "ready" } else if preparing { "preparing" } else { "off" };
    Ok(Json(json!({ "state": state, "talk": talk })))
}

/// "Andere Frage": the skipped one is kept for a while so it does not come back.
pub async fn skip(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    st.db().execute(&format!("UPDATE conversations SET scenario = '{SKIPPED}' WHERE id = ?1 AND {WAITING_SQL}"), [id])?;
    waiting_question(&st, false)
}

// ---------- conversations ----------

#[derive(Deserialize)]
pub struct StartReq {
    topic: String,
}

/// Starts a conversation about the learner's own topic or situation.
pub async fn start(State(st): State<Shared>, Json(req): Json<StartReq>) -> ApiResult {
    let topic = req.topic.trim();
    if topic.is_empty() {
        return Err(bad_request("Bitte ein Thema angeben"));
    }
    let avoid = recent_topics(&st.db())?;
    let (system, user) = prompts::talk_open(topic, LEVEL, &avoid[..avoid.len().min(5)]);
    let setup: prompts::TalkSetup = ai::ask_fast(&st, &system, &user, 0.8).await?;
    let setup = tidy_setup(setup).ok_or_else(|| bad_request("Die KI hat keine Frage geliefert – bitte nochmal versuchen"))?;
    let db = st.db();
    let id = insert(&db, OWN_TOPIC, &setup, util::now())?;
    Ok(Json(detail(&db, id)?))
}

struct Conversation {
    setup: prompts::TalkSetup,
    cefr: String,
    messages: Vec<Message>,
    summary: Option<Value>,
    created_at: i64,
}

fn load(db: &Connection, id: i64) -> anyhow::Result<Option<Conversation>> {
    Ok(db
        .query_row("SELECT setup, cefr, messages, summary, created_at FROM conversations WHERE id = ?1", [id], |r| {
            Ok((r.get::<_, Option<String>>(0)?, r.get(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get(4)?))
        })
        .optional()?
        .map(|(setup, cefr, m, sum, created_at)| Conversation {
            setup: setup.and_then(|x| serde_json::from_str(&x).ok()).unwrap_or_default(),
            cefr,
            messages: serde_json::from_str(&m).unwrap_or_default(),
            summary: sum.and_then(|x| serde_json::from_str(&x).ok()),
            created_at,
        }))
}

fn detail(db: &Connection, id: i64) -> Result<Value, crate::api::ApiError> {
    let mut c = load(db, id)?.ok_or_else(|| not_found("Unterhaltung"))?;
    link_attempts(db, id, &mut c.messages)?;
    Ok(json!({ "id": id, "title": c.setup.title, "context": c.setup.context, "role": c.setup.role, "messages": c.messages,
        "summary": c.summary, "created_at": c.created_at }))
}

/// Backfills missing `attempt_id`s on older saved messages in chronological order.
fn link_attempts(db: &Connection, id: i64, messages: &mut [Message]) -> anyhow::Result<()> {
    let missing = |m: &Message| m.feedback.as_ref().is_some_and(|f| f.get("attempt_id").is_none());
    if !messages.iter().any(missing) {
        return Ok(());
    }
    let mut attempts = db::attempt_for(db, "talk", id)?.into_iter();
    for m in messages.iter_mut().filter(|m| m.role == "learner") {
        let Some(fb) = m.feedback.as_mut() else { continue };
        if let Some(n) = fb.get("attempt_id").and_then(Value::as_i64) {
            attempts.by_ref().find(|a| a.0 == n);
        } else if let Some((n, _)) = attempts.by_ref().find(|a| a.1 == m.text) {
            fb["attempt_id"] = json!(n);
        }
    }
    Ok(())
}

fn clean_better(better: &str, corrected: &str, original: &str) -> String {
    let b = better.trim();
    if b.is_empty() || b.eq_ignore_ascii_case(corrected.trim()) || b.eq_ignore_ascii_case(original.trim()) {
        String::new()
    } else {
        b.to_string()
    }
}

/// Rechecks one learner message on its own using the prior conversation as context.
pub async fn recheck(st: &Shared, attempt: &db::Attempt) -> ApiResult {
    let (scene, role, cefr, recent_text) = {
        let db = st.db();
        let Conversation { setup, cefr, mut messages, .. } = load(&db, attempt.ref_id)?.ok_or_else(|| not_found("Unterhaltung"))?;
        link_attempts(&db, attempt.ref_id, &mut messages)?;
        let idx = messages
            .iter()
            .position(|m| m.feedback.as_ref().and_then(|f| f.get("attempt_id")).and_then(Value::as_i64) == Some(attempt.id))
            .ok_or_else(|| not_found("Nachricht"))?;
        let recent = &messages[idx.saturating_sub(12)..idx];
        (setup.scene().to_string(), setup.role, cefr, transcript(recent))
    };
    let prompt = prompts::talk_check(&scene, &role, &cefr, &recent_text, &attempt.answer, st.cur.tag_list());
    let mut check: prompts::TalkCheck = ai::grade_timeout(st, prompt, &attempt.answer, 0.1, std::time::Duration::from_secs(75)).await?;
    check.better = clean_better(&check.better, &check.corrected, &attempt.answer);
    let feedback = json!({ "corrected": check.corrected, "errors": check.errors, "better": check.better, "attempt_id": attempt.id });
    let db = st.db();
    db::with_tx(&db, || {
        ai::replace_feedback(&db, attempt, &feedback, &check.errors)?;
        if let Some(mut conv) = load(&db, attempt.ref_id)? {
            link_attempts(&db, attempt.ref_id, &mut conv.messages)?;
            if let Some(msg) = conv
                .messages
                .iter_mut()
                .find(|m| m.feedback.as_ref().and_then(|f| f.get("attempt_id")).and_then(Value::as_i64) == Some(attempt.id))
            {
                msg.feedback = Some(feedback.clone());
                db.execute("UPDATE conversations SET messages = ?2 WHERE id = ?1", params![attempt.ref_id, serde_json::to_string(&conv.messages)?])?;
            }
        }
        Ok(())
    })?;
    Ok(Json(json!({ "feedback": feedback })))
}

/// The errors corrected during the conversation, one per line ("wrong → right (topic)").
fn corrections(messages: &[Message]) -> String {
    let errors = messages.iter().filter_map(|m| m.feedback.as_ref()).flat_map(|f| f["errors"].as_array().cloned().unwrap_or_default());
    errors
        .map(|e| format!("{} → {} ({})", e["wrong"].as_str().unwrap_or(""), e["right"].as_str().unwrap_or(""), e["tag_title"].as_str().unwrap_or("")))
        .collect::<Vec<_>>()
        .join("\n")
}

fn transcript(messages: &[Message]) -> String {
    messages.iter().map(|m| format!("{}: {}", if m.role == "partner" { "Partner" } else { "Learner" }, m.text)).collect::<Vec<_>>().join("\n")
}

#[derive(Deserialize)]
pub struct SayReq {
    text: String,
}

pub async fn say(State(st): State<Shared>, Path(id): Path<i64>, Json(req): Json<SayReq>) -> ApiResult {
    let text = req.text.trim().to_string();
    if text.is_empty() {
        return Err(bad_request("Leere Nachricht"));
    }
    let Ok(_guard) = st.try_inflight(format!("talk_say:{id}")) else {
        return Err(bad_request("Die vorige Nachricht wird noch beantwortet"));
    };
    let (scene, role, cefr, recent_text) = {
        let Conversation { setup, cefr, messages, summary, .. } = load(&st.db(), id)?.ok_or_else(|| not_found("Unterhaltung"))?;
        if summary.is_some() {
            return Err(bad_request("Diese Unterhaltung ist schon ausgewertet"));
        }
        // Send only the last 12 messages as context.
        let recent = &messages[messages.len().saturating_sub(12)..];
        (setup.scene().to_string(), setup.role, cefr, transcript(recent))
    };
    let prompt = prompts::talk_turn(&scene, &role, &cefr, &recent_text, &text, st.cur.tag_list());
    let mut turn: prompts::TalkTurn = ai::grade_timeout(&st, prompt, &text, 0.3, std::time::Duration::from_secs(75)).await?;
    turn.better = clean_better(&turn.better, &turn.corrected, &text);
    let mut feedback = json!({ "corrected": turn.corrected, "errors": turn.errors, "better": turn.better });
    let now = util::now();
    let db = st.db();
    db::with_tx(&db, || {
        let Some(mut conv) = load(&db, id)? else {
            anyhow::bail!("Die Unterhaltung wurde gelöscht");
        };
        let attempt_id = ai::record_feedback(&db, "talk", id, None, &text, &feedback, &turn.errors, now)?;
        feedback["attempt_id"] = json!(attempt_id);
        conv.messages.push(Message { role: "learner".into(), text: text.clone(), feedback: Some(feedback.clone()) });
        conv.messages.push(Message { role: "partner".into(), text: turn.reply.clone(), feedback: None });
        // The history shows when it was answered, not when the question was written.
        let at = if conv.messages.len() == 3 { now } else { conv.created_at };
        db.execute(
            "UPDATE conversations SET messages = ?2, created_at = ?3 WHERE id = ?1",
            params![id, serde_json::to_string(&conv.messages)?, at],
        )?;
        Ok(())
    })?;
    drop(db);
    maybe_prepare(&st, false);
    crate::error_practice::maybe_spawn_curate(st.clone());
    Ok(Json(json!({ "reply": turn.reply, "feedback": feedback })))
}

pub async fn end(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    let key = format!("talk_end:{id}");
    let _guard = loop {
        match st.try_inflight(key.clone()) {
            Ok(g) => break g,
            Err(rx) => {
                if !crate::wait_inflight(rx, std::time::Duration::from_secs(90)).await {
                    return Err(bad_request("Die Zusammenfassung dauert ungewöhnlich lange – bitte nochmal versuchen."));
                }
                if let Some(conv) = load(&st.db(), id)?
                    && let Some(summary) = conv.summary
                {
                    return Ok(Json(json!({ "summary": summary })));
                }
            }
        }
    };
    let Conversation { setup, cefr, messages, summary, .. } = load(&st.db(), id)?.ok_or_else(|| not_found("Unterhaltung"))?;
    if let Some(summary) = summary {
        return Ok(Json(json!({ "summary": summary })));
    }
    if !messages.iter().any(|m| m.role == "learner") {
        return Err(bad_request("Noch keine Antwort zum Auswerten"));
    }
    let (system, user) = prompts::talk_summary(setup.scene(), &cefr, &transcript(&messages), &corrections(&messages));
    let mut summary: prompts::TalkSummary = ai::ask_fast_timeout(&st, &system, &user, 0.3, std::time::Duration::from_secs(90)).await?;
    summary.phrases = std::mem::take(&mut summary.phrases).into_iter().filter(|g| !g.de.trim().is_empty()).map(prompts::tidy_gloss).collect();
    let summary = serde_json::to_value(&summary)?;
    st.db().execute("UPDATE conversations SET summary = ?2 WHERE id = ?1", params![id, summary.to_string()])?;
    crate::error_practice::spawn_curate_now(st.clone());
    Ok(Json(json!({ "summary": summary })))
}

/// Earlier conversations, newest first; unanswered prepared questions are not part of the history.
pub async fn list(State(st): State<Shared>) -> ApiResult {
    let db = st.db();
    let mut stmt = db.prepare(&format!(
        "SELECT id, created_at, COALESCE(json_extract(setup, '$.title'), 'Unterhaltung'), json_array_length(messages) / 2, summary IS NOT NULL
         FROM conversations WHERE scenario <> '{SKIPPED}' AND NOT ({WAITING_SQL}) ORDER BY created_at DESC, id DESC LIMIT 100"
    ))?;
    let rows: Vec<Value> = stmt
        .query_map([], |r| {
            Ok(json!({ "id": r.get::<_, i64>(0)?, "created_at": r.get::<_, i64>(1)?, "title": r.get::<_, String>(2)?,
                "turns": r.get::<_, i64>(3)?, "done": r.get::<_, bool>(4)? }))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Json(json!({ "conversations": rows })))
}

pub async fn get(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    Ok(Json(detail(&st.db(), id)?))
}

pub async fn delete(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    st.db().execute("DELETE FROM conversations WHERE id = ?1", [id])?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_wait_until_answered_or_skipped() {
        let conn = db::open(":memory:").unwrap();
        let setup = |title: &str, opening: &str| prompts::TalkSetup { title: title.into(), opening: opening.into(), ..Default::default() };
        assert!(tidy_setup(setup("Ohne Frage", "Schönes Wetter heute.")).is_none());
        assert_eq!(tidy_setup(setup(" ", " Was kochst du? ")).map(|s| (s.title, s.opening)), Some(("Unterhaltung".into(), "Was kochst du?".into())));

        let ids: Vec<i64> = (0..3).map(|i| insert(&conn, QUESTION, &setup(&format!("T{i}"), "Und du?"), 10 + i).unwrap()).collect();
        insert(&conn, OWN_TOPIC, &setup("Eigenes", "Worum geht es?"), 20).unwrap();
        assert_eq!(waiting(&conn).unwrap(), (Some(ids[0]), 3), "own topics are no waiting questions");
        conn.execute(&format!("UPDATE conversations SET scenario = '{SKIPPED}' WHERE id = ?1 AND {WAITING_SQL}"), [ids[0]]).unwrap();
        conn.execute("UPDATE conversations SET messages = json_insert(messages, '$[#]', json('{\"role\":\"learner\",\"text\":\"Ja.\"}')) WHERE id = ?1", [ids[1]]).unwrap();
        assert_eq!(waiting(&conn).unwrap(), (Some(ids[2]), 1));
        assert!(recent_topics(&conn).unwrap().iter().any(|t| t.starts_with("T0: Und du?")), "a skipped question is not written again");
    }

    #[test]
    fn conversation_links_and_summary() {
        let fb = json!({ "errors": [{ "wrong": "in Kino", "right": "ins Kino", "tag_title": "Wechselpräpositionen" }] });
        let messages = [
            Message { role: "partner".into(), text: "Hallo".into(), feedback: None },
            Message { role: "learner".into(), text: "Ich gehe in Kino.".into(), feedback: Some(fb) },
        ];
        assert_eq!(corrections(&messages), "in Kino → ins Kino (Wechselpräpositionen)");

        let db = db::open(":memory:").unwrap();
        let fb = json!({ "corrected": "", "errors": [] });
        let attempt = |text: &str| db::insert_attempt(&db, "talk", 7, None, text, &fb, true, 0).unwrap();
        let (a, b, c) = (attempt("Ja."), attempt("Ja."), attempt("Nein."));
        let msg = |text: &str, fb: Option<Value>| Message { role: "learner".into(), text: text.into(), feedback: fb };
        let mut messages = vec![msg("Ja.", Some(fb.clone())), msg("Ja.", Some(json!({ "attempt_id": b }))), msg("Nein.", Some(fb.clone())), msg("offen", None)];
        link_attempts(&db, 7, &mut messages).unwrap();
        let ids: Vec<Option<i64>> = messages.iter().map(|m| m.feedback.as_ref().and_then(|f| f["attempt_id"].as_i64())).collect();
        assert_eq!(ids, [Some(a), Some(b), Some(c), None]);
    }
}
