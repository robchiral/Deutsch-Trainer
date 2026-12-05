//! HTTP handlers for the local exercise bank (graded without AI).

use std::collections::HashMap;

use axum::Json;
use axum::extract::State;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiResult, bad_request, not_found};
use crate::bank::{self, Bank, Exercise, Verdict};
use crate::prompts::{self, DrillFeedback, GeneratedExercise};
use crate::{Shared, ai, db, fsrs, util};

/// Progressive exercise tiering: new/young topics start with recognition/scaffolding;
/// established topics (REVIEW, stability >= 7 d) prioritize active production.
fn exercise_tier(kind: &str, established: bool) -> u8 {
    if established {
        match kind {
            "umformen" | "luecke" | "fehler" | "komma" => 0,
            "satzbau" => 1,
            _ => 2,
        }
    } else {
        match kind {
            "auswahl" | "satzbau" | "luecke" => 0,
            "fehler" | "komma" => 1,
            _ => 2,
        }
    }
}

/// Picks the next bank exercise: missed on a prior day first, then unseen (tiered by
/// mastery), then least recently seen. Never repeats a same-day miss.
pub fn pick_exercise<'a>(bank: &'a Bank, seen: &HashMap<String, (i64, bool)>, item: &str, card: &db::Card, today: i64) -> Option<&'a Exercise> {
    let established = card.state == fsrs::REVIEW && card.stability >= fsrs::AUTO_EASY_MIN_STABILITY;
    let mut list = bank.for_item(item);
    list.sort_by_cached_key(|e| {
        let (last, ok) = seen.get(&e.id).copied().unwrap_or((0, true));
        let retry = !ok && last < today;
        let tier = exercise_tier(&e.kind, established);
        (!retry, last > 0, if last == 0 { tier } else { 0 }, last, tier, util::rand_below(1_000_000))
    });
    list.first().copied()
}

/// Human-readable answer text for history and error logs.
pub(crate) fn response_text(ex: &Exercise, r: &Value) -> String {
    fn numbers(v: &Value) -> Vec<u64> {
        v.as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default()
    }
    fn strings(v: &Value) -> Vec<&str> {
        v.as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default()
    }
    match ex.kind.as_str() {
        "luecke" => strings(&r["gaps"]).join(" | "),
        "auswahl" => r["choice"].as_str().unwrap_or_default().to_string(),
        "satzbau" => strings(&r["order"]).join(" "),
        "fehler" => match bank::selection(&ex.text, r) {
            None => "(kein Fehler)".into(),
            Some((start, len)) => {
                let marked = bank::words(&ex.text)[start..start + len].join(" ");
                format!("{marked} → {}", r["fix"].as_str().unwrap_or_default())
            }
        },
        "komma" => {
            let commas = numbers(&r["commas"]);
            let (ws, _) = bank::comma_words(&ex.text);
            ws.iter().enumerate().map(|(i, w)| if commas.contains(&(i as u64)) { format!("{w},") } else { w.clone() }).collect::<Vec<_>>().join(" ")
        }
        _ => r["text"].as_str().unwrap_or_default().to_string(),
    }
}

/// Suggested FSRS rating from verdict, hint usage, and speed. Auto-Easy requires an
/// established card (reps >= 2, stability >= 7 d) and excludes multiple-choice.
pub(crate) fn suggest(verdict: Verdict, hint: bool, kind: &str, ms: u64, state: i64, reps: i64, stability: f64) -> (u8, &'static str) {
    let fast_ms: u64 = match kind {
        "auswahl" => 0,
        "luecke" => 8_000,
        "umformen" => 25_000,
        _ => 15_000,
    };
    match verdict {
        Verdict::Falsch => (1, ""),
        Verdict::Fast => (2, ""),
        Verdict::Richtig if hint => (2, ""),
        Verdict::Richtig if state != fsrs::REVIEW || ms == 0 => (3, ""),
        Verdict::Richtig if fast_ms > 0 && ms <= fast_ms && fsrs::can_auto_easy(state, reps, stability) => {
            (4, "Schnell und sicher – deshalb „Leicht“ als Vorschlag.")
        }
        Verdict::Richtig if ms > 4 * fast_ms.max(6_000) => (2, "Richtig, aber zögerlich – deshalb „Schwer“ als Vorschlag."),
        Verdict::Richtig => (3, ""),
    }
}

#[derive(Deserialize)]
pub struct AnswerReq {
    exercise_id: String,
    response: Value,
    /// Topic/rule hint was revealed before answering (caps suggestion at Hard).
    #[serde(default)]
    hint: bool,
    #[serde(default)]
    ms: u64,
}

pub async fn answer(State(st): State<Shared>, Json(req): Json<AnswerReq>) -> ApiResult {
    let ex = st.bank.get(&req.exercise_id).ok_or_else(|| not_found("Übung"))?;
    let extra = if matches!(ex.kind.as_str(), "luecke" | "umformen") {
        db::bank_alternatives_for(&st.db(), &ex.id)?
    } else {
        Vec::new()
    };
    let g = bank::grade_with_alternatives(ex, &req.response, &extra);
    let now = util::now();
    let feedback = json!({
        "exercise_id": ex.id, "verdict": g.verdict, "note": g.note, "solution": g.solution,
        "hint": req.hint, "ms": req.ms,
    });
    let correct = g.verdict == Verdict::Richtig;
    let answer = response_text(ex, &req.response);
    // Credit matching forms for typed answers (exclude multiple-choice).
    let produced = match ex.kind.as_str() {
        "luecke" => g.gaps.iter().map(|x| x.expected.as_str()).collect::<Vec<_>>().join(" "),
        "fehler" => ex.correct.first().cloned().unwrap_or_default(),
        "umformen" => g.solution.clone(),
        _ => String::new(),
    };
    let (attempt_id, credited, card, topic_profile) = {
        let db = st.db();
        let settings = db::get_settings(&db)?;
        let (attempt_id, credited) = db::with_tx(&db, || {
            let prev_seen = db::bank_seen_snapshot(&db, &ex.id)?;
            let attempt_id = db::insert_attempt(&db, "bank", 0, Some(&ex.item), &answer, &feedback, correct, now)?;
            if g.verdict != Verdict::Richtig {
                let tag = if g.spelling_only { "rechtschreibung" } else { ex.item.as_str() };
                let explanation = if g.spelling_only { g.note.as_str() } else { ex.explanation.as_str() };
                db::insert_error(&db, attempt_id, tag, &g.wrong, &g.right, explanation, now)?;
            }
            let (credited, credit_undos) = if correct && !produced.is_empty() && !req.hint {
                st.forms.credit_answer(&db, &g.solution, &produced, &ex.item, now, &settings.form_profile())?
            } else {
                (Vec::new(), Vec::new())
            };
            db::mark_bank_seen(&db, &ex.id, correct, now)?;
            db::store_bank_answer_undo(&db, attempt_id, prev_seen, credit_undos)?;
            Ok((attempt_id, credited))
        })?;
        let card = db::get_card(&db, &ex.item)?.ok_or_else(|| not_found("Karte"))?;
        (attempt_id, credited, card, settings.topic_profile())
    };
    let (suggested, pace) = suggest(g.verdict, req.hint, &ex.kind, req.ms, card.state, card.reps, card.stability);
    let item = st.cur.get(&ex.item);
    let response = json!({
        "attempt_id": attempt_id,
        "verdict": g.verdict,
        "note": g.note,
        "solution": g.solution,
        "expected": g.right,
        "credited_forms": credited,
        "alternatives": g.alternatives,
        "gaps": g.gaps,
        "explanation": ex.explanation,
        "item": { "id": ex.item, "title": item.map(|i| i.title.as_str()) },
        "suggested": suggested,
        "pace": pace,
        "intervals": fsrs::preview(&card.memory(), now, &topic_profile),
        // Allow learner override / AI check on typed free-answer exercises.
        "can_accept": g.verdict != Verdict::Richtig && matches!(ex.kind.as_str(), "luecke" | "umformen"),
    });
    Ok(Json(response))
}

#[derive(Deserialize)]
pub struct AcceptReq {
    attempt_id: i64,
}

pub async fn accept(State(st): State<Shared>, Json(req): Json<AcceptReq>) -> ApiResult {
    let db = st.db();
    let attempt = db::get_attempt(&db, req.attempt_id)?.ok_or_else(|| not_found("Versuch"))?;
    if attempt.kind != "bank" {
        return Err(bad_request("Nur Antworten aus der Übungsbank können übernommen werden"));
    }
    db::accept_bank_attempt(&db, attempt.id, util::now())?;
    Ok(Json(json!({ "ok": true, "suggested": 3 })))
}

pub async fn unaccept(State(st): State<Shared>, Json(req): Json<AcceptReq>) -> ApiResult {
    let db = st.db();
    let attempt = db::get_attempt(&db, req.attempt_id)?.ok_or_else(|| not_found("Versuch"))?;
    if attempt.kind != "bank" {
        return Err(bad_request("Nur Antworten aus der Übungsbank können zurückgenommen werden"));
    }
    let prev_verdict = db::unaccept_bank_attempt(&db, attempt.id)?
        .ok_or_else(|| bad_request("Diese Übernahme lässt sich nicht mehr rückgängig machen"))?;
    let suggested: u8 = if prev_verdict == "fast" { 2 } else { 1 };
    Ok(Json(json!({ "ok": true, "verdict": prev_verdict, "suggested": suggested })))
}

pub async fn undo_answer(State(st): State<Shared>, Json(req): Json<AcceptReq>) -> ApiResult {
    let db = st.db();
    if !db::undo_bank_answer(&db, req.attempt_id)? {
        return Err(bad_request("Diese Antwort lässt sich nicht mehr zurücknehmen"));
    }
    Ok(Json(json!({ "ok": true })))
}

/// AI recheck for a wrong typed bank answer (`luecke`/`umformen`): accepts it if the AI
/// finds no errors, preserved meaning, and correct target structure.
pub async fn recheck(st: &Shared, attempt: &db::Attempt) -> ApiResult {
    let ex = attempt.feedback["exercise_id"].as_str().and_then(|id| st.bank.get(id)).ok_or_else(|| not_found("Übung"))?;
    let item = st.cur.get(&ex.item).ok_or_else(|| not_found("Grammatikthema"))?;
    let (prompt, answer) = match ex.kind.as_str() {
        "luecke" => {
            let fills: Vec<&str> = attempt.answer.split(" | ").collect();
            (ex.text.clone(), bank::fill_gaps_clean(&ex.text, &fills))
        }
        "umformen" => (ex.source.clone(), attempt.answer.clone()),
        _ => return Err(bad_request("Diese Antwort lässt sich nicht mit KI prüfen")),
    };
    let task = GeneratedExercise {
        task_type: if ex.kind == "luecke" { "gap" } else { "transform" }.into(),
        instruction: bank::instruction(ex).to_string(),
        prompt,
        hint: String::new(),
        reference: attempt.feedback["solution"].as_str().unwrap_or_default().to_string(),
    };
    let fb: DrillFeedback = ai::grade(st, prompts::drill_grade(item, &task, &answer, st.cur.tag_list()), &answer, 0.1).await?;
    let accepted = fb.errors.is_empty() && fb.meaning_ok != Some(false) && fb.target == "correct";
    let fb_val = serde_json::to_value(&fb)?;
    {
        let db = st.db();
        db::with_tx(&db, || {
            if accepted {
                db::accept_bank_attempt(&db, attempt.id, util::now())?;
            }
            db::set_attempt_ai_check(&db, attempt.id, &fb_val)?;
            Ok(())
        })?;
    }
    Ok(Json(json!({ "accepted": accepted, "answer": answer, "ai": fb, "suggested": if accepted { 3 } else { 1 } })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exercise_selection_and_suggestions() {
        let test_card = |state: i64, stability: f64| db::Card {
            item_id: "plusquamperfekt".into(), state, due: None, stability, difficulty: 5.0, reps: 3,
            lapses: 0, last_review: None, introduced_at: None, priority: 0, suspended: false, pre_lapse_s: 0.0, pre_lapse_d: 0.0,
        };
        // AI check sees clean filled sentences without parenthetical hints.
        assert_eq!(bank::fill_gaps_clean("Ich ___ gestern ___ gegangen.", &["bin", "nach Hause"]), "Ich bin gestern nach Hause gegangen.");
        assert_eq!(bank::fill_gaps_clean("Ich warte auf ___ (der) Bus.", &["den"]), "Ich warte auf den Bus.");
        assert_eq!(bank::fill_gaps_clean("Er ___.", &[""]), "Er .");

        // Load bank once: verify scaffolding-to-production progression and next-day miss priority.
        let conn = db::open(":memory:").unwrap();
        let cur = crate::curriculum::Curriculum::load().unwrap();
        let (bank, _) = Bank::load(std::path::Path::new("data/uebungen"), &cur).unwrap();
        let item = "plusquamperfekt";
        let now = util::now();
        let today = util::day_bounds(now).0;
        let fresh = test_card(fsrs::NEW, 0.0);
        let mature = test_card(fsrs::REVIEW, 14.0);
        let empty = HashMap::new();
        for _ in 0..20 {
            assert_ne!(pick_exercise(&bank, &empty, item, &fresh, today).unwrap().kind, "umformen");
            assert_ne!(pick_exercise(&bank, &empty, item, &mature, today).unwrap().kind, "auswahl");
        }

        let ids: Vec<String> = bank.for_item(item).iter().map(|e| e.id.clone()).collect();
        let id_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let card = test_card(fsrs::REVIEW, 10.0);
        for (k, id) in ids.iter().enumerate() {
            db::mark_bank_seen(&conn, id, true, now - 3 * 86_400 + k as i64).unwrap();
        }
        db::mark_bank_seen(&conn, &ids[0], false, now).unwrap();
        let seen = db::bank_last_seen_for(&conn, &id_refs).unwrap();
        assert_eq!(pick_exercise(&bank, &seen, item, &card, today).unwrap().id, ids[1]);
        conn.execute("UPDATE bank_seen SET last_seen = ?1 WHERE exercise_id = ?2", rusqlite::params![now - 2 * 86_400, ids[0]]).unwrap();
        let seen = db::bank_last_seen_for(&conn, &id_refs).unwrap();
        assert_eq!(pick_exercise(&bank, &seen, item, &card, today).unwrap().id, ids[0]);

        // Speed-based Easy suggestions apply only to established non-multiple-choice topics.
        assert_eq!(suggest(Verdict::Richtig, false, "luecke", 3_000, fsrs::REVIEW, 2, 10.0).0, 4);
        assert_eq!(suggest(Verdict::Richtig, false, "luecke", 3_000, fsrs::REVIEW, 1, 10.0).0, 3);
        assert_eq!(suggest(Verdict::Richtig, false, "luecke", 3_000, fsrs::REVIEW, 3, 3.0).0, 3);
        assert_eq!(suggest(Verdict::Richtig, false, "luecke", 60_000, fsrs::REVIEW, 1, 3.0).0, 2);
        assert_eq!(suggest(Verdict::Richtig, false, "luecke", 3_000, fsrs::LEARN, 0, 1.0).0, 3);
        assert_eq!(suggest(Verdict::Richtig, false, "auswahl", 1_000, fsrs::REVIEW, 5, 30.0).0, 3);
        assert_eq!(suggest(Verdict::Richtig, true, "luecke", 3_000, fsrs::REVIEW, 5, 30.0).0, 2);
        assert_eq!(suggest(Verdict::Falsch, false, "luecke", 3_000, fsrs::REVIEW, 5, 30.0).0, 1);
    }
}
