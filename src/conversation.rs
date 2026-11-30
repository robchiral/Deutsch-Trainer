//! Gespräch: role-play chat with an AI partner. Each learner message gets the partner's reply and a
//! short correction in one AI call; errors are logged for review and stats without altering FSRS schedules.
//! The end of a conversation gets a summary with things to work on and useful phrases.

use axum::Json;
use axum::extract::{Path, State};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::{ApiResult, bad_request, not_found};
use crate::{Shared, ai, db, prompts, util};

/// Conversation categories for the Gespräch generator: `(id, German label, prompt cue)`.
pub const CATEGORIES: [(&str, &str, &str); 6] = [
    ("alltag", "Alltag & Freizeit", "everyday life, friends, plans, hobbies, travel or personal recommendations (informal du)"),
    ("arbeit", "Arbeit & Beruf", "workplace, colleagues, manager, projects, meetings, career or job interviews"),
    ("diskussion", "Diskussion & Meinung", "a friendly debate on a current, societal, tech or work topic where the partner takes a clear stance and challenges the learner"),
    ("service", "Service & Termine", "appointments, restaurants, shops, hotels, travel or customer service with a concrete request or minor problem (formal Sie)"),
    ("wohnen", "Wohnen & Behörden", "landlord, neighbors, apartment search, repairs or everyday formalities/offices"),
    ("frei", "Freies Gespräch", "a relaxed, open chat with a friend about the learner's day, plans or whatever comes to mind (informal du)"),
];

/// Legacy fixed scenarios, kept so older saved conversations continue to resolve cleanly.
pub const SCENARIOS: [(&str, &str, &str, &str, &str); 12] = [
    ("frei", "Freies Gespräch", "A relaxed chat between friends about the learner's day and life.", "a friendly German acquaintance",
     "Hallo! Schön, dich zu sehen. Wie war dein Tag bisher?"),
    ("kollegin", "Smalltalk in der Kaffeeküche", "Small talk with a colleague in the office kitchen.", "a colleague, Sabine",
     "Ach, hallo! Na, auch eine Kaffeepause? Wie läuft's bei dir diese Woche?"),
    ("arzt", "Arzttermin vereinbaren", "The learner calls a doctor's practice to make an appointment and describes symptoms.",
     "the receptionist of a GP practice", "Praxis Dr. Weber, guten Tag. Was kann ich für Sie tun?"),
    ("vermieter", "Reparatur beim Vermieter", "The learner calls the landlord because the heating has been broken for days.",
     "the landlord, Herr Schulz", "Schulz, hallo? Worum geht's denn?"),
    ("restaurant", "Beschwerde im Restaurant", "In a restaurant: the food is cold and the order was wrong; the learner complains politely.",
     "a waiter", "So, hat's geschmeckt? Darf's noch etwas sein?"),
    ("wohnung", "Wohnungsbesichtigung", "The learner is viewing a flat and asks questions to the current tenant.",
     "the current tenant showing the flat", "Hallo, kommen Sie rein! Das ist also die Wohnung. Was möchten Sie zuerst sehen?"),
    ("bewerbung", "Bewerbungsgespräch", "A job interview for a position that suits the learner.", "an interviewer from HR",
     "Guten Tag, schön, dass Sie da sind. Erzählen Sie doch zuerst ein bisschen über sich."),
    ("amt", "Auf dem Bürgeramt", "At the citizens' office: the learner wants to register a new address and has a question about documents.",
     "a clerk at the Bürgeramt", "Guten Morgen. Ihre Wartenummer, bitte – und worum geht es?"),
    ("wochenende", "Wochenende planen", "Two friends plan what to do together at the weekend and have different wishes.", "a friend, Jonas",
     "Hey! Hast du am Wochenende schon was vor? Ich hätte Lust, mal wieder was zu unternehmen."),
    ("rueckgabe", "Rückgabe im Geschäft", "The learner wants to return a jacket that has a defect, without the receipt.", "a shop assistant",
     "Hallo, kann ich Ihnen helfen?"),
    ("diskussion", "Diskussion: Homeoffice", "A friendly discussion: should working from home be a right? The partner holds the opposite view to the learner.",
     "a friend who likes to debate", "Ich hab neulich gelesen, dass viele Firmen das Homeoffice wieder abschaffen. Wie siehst du das?"),
    ("film", "Über einen Film sprechen", "Two friends talk about a film or series one of them saw recently.", "a friend who loves films",
     "Sag mal, hast du in letzter Zeit was Gutes gesehen? Ich brauche dringend eine Empfehlung."),
];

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

fn scenario(id: &str) -> Option<(&'static str, &'static str, &'static str, &'static str, &'static str)> {
    SCENARIOS.iter().copied().find(|s| s.0 == id)
}

fn category(id: &str) -> Option<(&'static str, &'static str, &'static str)> {
    CATEGORIES.iter().copied().find(|c| c.0 == id)
}

/// Title, situation and partner role – from the stored setup (generated/custom) or legacy fixed list.
fn setup_of(id: &str, setup: Option<prompts::TalkSetup>) -> Option<prompts::TalkSetup> {
    setup.or_else(|| {
        scenario(id).map(|s| prompts::TalkSetup {
            title: s.1.into(),
            context: String::new(),
            scenario: s.2.into(),
            role: s.3.into(),
            opening: s.4.into(),
        })
    })
}

pub async fn scenarios() -> ApiResult {
    Ok(Json(json!({
        "categories": CATEGORIES.iter().map(|c| json!({ "id": c.0, "title": c.1 })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct StartReq {
    #[serde(default)]
    category: String,
    #[serde(default)]
    topic: String,
    #[serde(default = "default_cefr")]
    cefr: String,
}

fn default_cefr() -> String {
    "B2".into()
}

fn recent_titles(conn: &rusqlite::Connection) -> Vec<String> {
    let Ok(mut stmt) = conn.prepare("SELECT scenario, json_extract(setup, '$.title') FROM conversations ORDER BY id DESC LIMIT 10") else {
        return Vec::new();
    };
    stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
        .ok()
        .map(|rows| {
            rows.filter_map(|r| r.ok())
                .filter_map(|(sc, title)| title.or_else(|| scenario(&sc).map(|s| s.1.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

pub async fn start(State(st): State<Shared>, Json(req): Json<StartReq>) -> ApiResult {
    let topic = req.topic.trim();
    let cat = req.category.trim();
    let (id, setup, stored) = if cat == "frei" && topic.is_empty() {
        let s = setup_of("frei", None).unwrap();
        ("frei".to_string(), s, None)
    } else {
        let picked = if !cat.is_empty() {
            category(cat)
        } else if topic.is_empty() {
            // Random: pick one of the five situational categories (excluding free chat).
            Some(util::pick(&CATEGORIES[..5]))
        } else {
            None
        };
        let cat_desc = picked.map_or("", |c| c.2);
        let avoid = recent_titles(&st.db());
        let (system, user) = prompts::talk_open(cat_desc, topic, &req.cefr, &avoid);
        let mut s: prompts::TalkSetup = ai::ask_fast(&st, &system, &user, 0.8).await?;
        if s.opening.trim().is_empty() {
            return Err(bad_request("Die KI hat keine Eröffnung geliefert – bitte nochmal versuchen"));
        }
        if s.title.trim().is_empty() {
            s.title = picked.map_or("Gespräch", |c| c.1).into();
        }
        let stored = serde_json::to_string(&s)?;
        let id = picked.map_or("eigene", |c| c.0).to_string();
        (id, s, Some(stored))
    };
    let messages = vec![Message { role: "partner".into(), text: setup.opening.clone(), feedback: None }];
    let db = st.db();
    db.execute(
        "INSERT INTO conversations (created_at, scenario, cefr, messages, setup) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![util::now(), id, req.cefr, serde_json::to_string(&messages)?, stored],
    )?;
    Ok(Json(json!({
        "id": db.last_insert_rowid(),
        "title": setup.title,
        "context": setup.context,
        "cefr": req.cefr,
        "messages": messages,
    })))
}

struct Conversation {
    scenario: String,
    setup: Option<prompts::TalkSetup>,
    cefr: String,
    messages: Vec<Message>,
    summary: Option<Value>,
    created_at: i64,
}

fn load(db: &rusqlite::Connection, id: i64) -> anyhow::Result<Option<Conversation>> {
    Ok(db
        .query_row("SELECT scenario, cefr, messages, summary, created_at, setup FROM conversations WHERE id = ?1", [id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get(4)?, r.get::<_, Option<String>>(5)?))
        })
        .optional()?
        .map(|(scenario, cefr, m, sum, created_at, setup)| Conversation {
            scenario,
            setup: setup.and_then(|x| serde_json::from_str(&x).ok()),
            cefr,
            messages: serde_json::from_str(&m).unwrap_or_default(),
            summary: sum.and_then(|x| serde_json::from_str(&x).ok()),
            created_at,
        }))
}

/// Backfills missing `attempt_id`s on older saved messages in chronological order.
fn link_attempts(db: &rusqlite::Connection, id: i64, messages: &mut [Message]) -> anyhow::Result<()> {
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
        let Conversation { scenario: sc, setup, cefr, mut messages, .. } = load(&db, attempt.ref_id)?.ok_or_else(|| not_found("Gespräch"))?;
        link_attempts(&db, attempt.ref_id, &mut messages)?;
        let idx = messages
            .iter()
            .position(|m| m.feedback.as_ref().and_then(|f| f.get("attempt_id")).and_then(Value::as_i64) == Some(attempt.id))
            .ok_or_else(|| not_found("Nachricht"))?;
        let s = setup_of(&sc, setup).ok_or_else(|| bad_request("Unbekanntes Szenario"))?;
        let recent = &messages[idx.saturating_sub(12)..idx];
        (s.scene().to_string(), s.role, cefr, transcript(recent))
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
        let Conversation { scenario: sc, setup, cefr, messages, summary, .. } = load(&st.db(), id)?.ok_or_else(|| not_found("Gespräch"))?;
        if summary.is_some() {
            return Err(bad_request("Das Gespräch ist schon beendet"));
        }
        let s = setup_of(&sc, setup).ok_or_else(|| bad_request("Unbekanntes Szenario"))?;
        // Send only the last 12 messages as context.
        let recent = &messages[messages.len().saturating_sub(12)..];
        (s.scene().to_string(), s.role, cefr, transcript(recent))
    };
    let prompt = prompts::talk_turn(&scene, &role, &cefr, &recent_text, &text, st.cur.tag_list());
    let mut turn: prompts::TalkTurn = ai::grade_timeout(&st, prompt, &text, 0.3, std::time::Duration::from_secs(75)).await?;
    turn.better = clean_better(&turn.better, &turn.corrected, &text);
    let mut feedback = json!({ "corrected": turn.corrected, "errors": turn.errors, "better": turn.better });
    let now = util::now();
    let db = st.db();
    db::with_tx(&db, || {
        let Some(mut conv) = load(&db, id)? else {
            anyhow::bail!("Gespräch wurde gelöscht");
        };
        let attempt_id = ai::record_feedback(&db, "talk", id, None, &text, &feedback, &turn.errors, now)?;
        feedback["attempt_id"] = json!(attempt_id);
        conv.messages.push(Message { role: "learner".into(), text: text.clone(), feedback: Some(feedback.clone()) });
        conv.messages.push(Message { role: "partner".into(), text: turn.reply.clone(), feedback: None });
        db.execute("UPDATE conversations SET messages = ?2 WHERE id = ?1", params![id, serde_json::to_string(&conv.messages)?])?;
        Ok(())
    })?;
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
    let Conversation { scenario: sc, setup, cefr, messages, summary, .. } = load(&st.db(), id)?.ok_or_else(|| not_found("Gespräch"))?;
    if let Some(summary) = summary {
        return Ok(Json(json!({ "summary": summary })));
    }
    if !messages.iter().any(|m| m.role == "learner") {
        st.db().execute("DELETE FROM conversations WHERE id = ?1", [id])?;
        return Ok(Json(json!({ "deleted": true })));
    }
    let s = setup_of(&sc, setup).ok_or_else(|| bad_request("Unbekanntes Szenario"))?;
    let (system, user) = prompts::talk_summary(s.scene(), &cefr, &transcript(&messages), &corrections(&messages));
    let mut summary: prompts::TalkSummary = ai::ask_fast_timeout(&st, &system, &user, 0.3, std::time::Duration::from_secs(90)).await?;
    summary.phrases = std::mem::take(&mut summary.phrases).into_iter().filter(|g| !g.de.trim().is_empty()).map(prompts::tidy_gloss).collect();
    let summary = serde_json::to_value(&summary)?;
    st.db().execute("UPDATE conversations SET summary = ?2 WHERE id = ?1", params![id, summary.to_string()])?;
    crate::error_practice::spawn_curate_now(st.clone());
    Ok(Json(json!({ "summary": summary })))
}

pub async fn list(State(st): State<Shared>) -> ApiResult {
    let db = st.db();
    let mut stmt = db.prepare(
        "SELECT id, created_at, scenario, (SELECT COUNT(*) FROM json_each(messages) WHERE json_extract(value, '$.role') = 'learner'),
                json_extract(setup, '$.title'), summary IS NOT NULL
         FROM conversations ORDER BY id DESC LIMIT 50",
    )?;
    let rows: Vec<Value> = stmt
        .query_map([], |r| {
            let sc: String = r.get(2)?;
            let title = r.get::<_, Option<String>>(4)?.or_else(|| scenario(&sc).map(|s| s.1.to_string())).unwrap_or(sc);
            Ok(json!({ "id": r.get::<_, i64>(0)?, "created_at": r.get::<_, i64>(1)?, "title": title,
                "turns": r.get::<_, i64>(3)?, "done": r.get::<_, bool>(5)? }))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Json(json!({ "conversations": rows })))
}

pub async fn get(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    let Conversation { scenario: sc, setup, cefr, messages, summary, created_at } = {
        let db = st.db();
        let mut conv = load(&db, id)?.ok_or_else(|| not_found("Gespräch"))?;
        link_attempts(&db, id, &mut conv.messages)?;
        conv
    };
    let (title, context) = setup_of(&sc, setup).map_or((sc, String::new()), |s| (s.title, s.context));
    Ok(Json(json!({ "id": id, "title": title, "context": context, "cefr": cefr, "messages": messages, "summary": summary, "created_at": created_at })))
}

pub async fn delete(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    st.db().execute("DELETE FROM conversations WHERE id = ?1", [id])?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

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
