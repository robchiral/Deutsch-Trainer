//! Grammar drills: scheduling queue, exercise generation (with background prefetch), grading.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Result, bail};
use axum::Json;
use axum::extract::{Query, State};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::ai;
use crate::api::{ApiResult, bad_request, not_found};
use crate::bank::{self, Exercise as BankExercise, Verdict};
use crate::curriculum::{Curriculum, Item};
use crate::db::{self, Card, Settings};
use crate::error_practice::{self as ep, RawExercise};
use crate::prompts::{self, DrillFeedback, GeneratedExercise, Miss};
use crate::{Shared, forms_api, fsrs, util};

/// Relearning cards due within this window are shown when nothing else is left.
const LEARN_AHEAD_SECS: i64 = 20 * 60;
/// Task types balanced across translation, rewrite, and communicative situations.
const TASK_MIX: [&str; 3] = ["translate", "transform", "situation"];
/// How long `next` waits for a follow-up that is still being written before showing a fixed exercise instead.
const FOLLOW_UP_WAIT: Duration = Duration::from_secs(12);
/// From this many "Nochmal" a day on, a topic's relearning step really waits: no follow-up straight away, no Enter to skip.
const HOLD_AFTER_MISSES: i64 = 2;

pub struct Queue {
    /// Due cards in today's (deterministic) interleaved order.
    pub due: Vec<String>,
    /// Relearning cards not yet due, soonest first.
    pub soon: Vec<(i64, String)>,
    /// New cards: highest priority first, then curriculum order.
    pub new: Vec<String>,
    pub new_left: usize,
    /// Future reviews not yet reviewed today, earliest due day first, for "practice ahead".
    pub ahead: Vec<String>,
    /// Due today, broken down: learning/relearning steps, young reviews (interval < 21 days), mature reviews.
    pub learning: usize,
    pub young: usize,
    pub mature: usize,
}

/// Reviews with an interval of at least this many days count as mature ("gefestigt"), as in Anki.
pub const MATURE_DAYS: i64 = 21;

pub fn is_mature(due: i64, last_review: Option<i64>) -> bool {
    last_review.is_some_and(|l| due - l >= MATURE_DAYS * 86_400)
}

impl Queue {
    /// Reviews are never capped – everything due today is offered; only new cards have a daily limit.
    /// `later`/`later_first`: learning steps that come back later today (not yet due), so "done for today"
    /// is only said when nothing returns before midnight.
    pub fn counts(&self, now: i64) -> Value {
        let soon = self.soon.iter().filter(|(d, _)| *d <= now + LEARN_AHEAD_SECS).count();
        let day_end = util::day_bounds(now).1;
        let later: Vec<i64> = self.soon.iter().map(|(d, _)| *d).filter(|d| *d > now && *d < day_end).collect();
        json!({
            "due": self.due.len() + soon,
            "learning": self.learning + soon,
            "young": self.young,
            "mature": self.mature,
            "new_left": self.new_left.min(self.new.len()),
            "new_total": self.new.len(),
            "ahead": self.ahead.len(),
            "later": later.len(),
            "later_first": later.first(),
        })
    }
}

/// Builds today's topic queue; `keep` filters eligible topics (e.g. topics with bank exercises).
pub fn build_queue(cards: &HashMap<String, Card>, cur: &Curriculum, s: &Settings, now: i64, keep: &dyn Fn(&str) -> bool) -> Queue {
    let (day_start, day_end) = util::day_bounds(now);
    let w = s.topic_profile().w;
    let introduced_today = cards.values().filter(|c| c.introduced_at.is_some_and(|t| t >= day_start)).count();
    let mut learning_due: Vec<(i64, String)> = Vec::new();
    let mut review_due: Vec<(i64, u64, String)> = Vec::new();
    let mut soon = Vec::new();
    let mut new = Vec::new();
    let mut ahead_due: Vec<(i64, u64, String)> = Vec::new();
    let (mut learning, mut young, mut mature) = (0, 0, 0);
    for item in &cur.items {
        let Some(c) = cards.get(&item.id) else { continue };
        if c.suspended || !s.levels.contains(&item.level) || !keep(&item.id) {
            continue;
        }
        let at = c.due.unwrap_or(now);
        match c.state {
            fsrs::NEW => new.push((-c.priority, item.order, item.id.clone())),
            fsrs::LEARN | fsrs::RELEARN if at <= now => {
                learning += 1;
                learning_due.push((at, item.id.clone()));
            }
            fsrs::LEARN | fsrs::RELEARN => soon.push((at, item.id.clone())),
            _ if at < day_end => {
                if is_mature(at, c.last_review) {
                    mature += 1;
                } else {
                    young += 1;
                }
                let elapsed = c.last_review.map_or(0.0, |l| util::days_between(l, now) as f64);
                let r = fsrs::retrievability(elapsed, c.stability, &w);
                // Descending retrievability in 2% buckets: keeps normal days shuffled while protecting fresher cards in a backlog.
                let bucket = -((r * 50.0).round() as i64);
                review_due.push((bucket, util::stable_hash(&item.id, day_start), item.id.clone()));
            }
            _ => {
                // Exclude cards already reviewed today so "practice ahead" always has elapsed >= 1 day and never loops.
                if c.last_review.is_none_or(|l| l < day_start) {
                    let days_out = util::days_between(now, at);
                    ahead_due.push((days_out, util::stable_hash(&item.id, day_start), item.id.clone()));
                }
            }
        }
    }
    learning_due.sort();
    review_due.sort();
    ahead_due.sort();
    let mut due: Vec<String> = learning_due.into_iter().map(|(_, id)| id).collect();
    due.extend(review_due.into_iter().map(|(_, _, id)| id));
    soon.sort();
    new.sort();
    Queue {
        due,
        soon,
        new: new.into_iter().map(|(.., id)| id).collect(),
        new_left: (s.topic_limit() as usize).saturating_sub(introduced_today),
        ahead: ahead_due.into_iter().map(|(_, _, id)| id).collect(),
        learning,
        young,
        mature,
    }
}

/// Whether a due REVIEW card should serve an AI task instead of a bank exercise.
/// Evaluates cheap state/hash checks before querying bank exhaustion.
/// Deterministic per `(item, day)` so upcoming AI tasks can be prefetched.
fn wants_ai_lazy(mode: &str, item: &str, card: &Card, now: i64, exhausted: impl FnOnce() -> bool) -> bool {
    use std::hash::{Hash, Hasher};
    if card.state != fsrs::REVIEW || mode == "off" {
        return false;
    }
    let every = match mode {
        "often" => 3,
        "sometimes" => 5,
        _ => 0,
    };
    if every > 0 && card.due.is_some_and(|d| is_mature(d, card.last_review)) {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (item, util::day_bounds(now).0).hash(&mut h);
        if h.finish().is_multiple_of(every) {
            return true;
        }
    }
    exhausted()
}

fn wants_ai(mode: &str, item: &str, card: &Card, exhausted: bool, now: i64) -> bool {
    wants_ai_lazy(mode, item, card, now, || exhausted)
}

fn pick(q: &Queue, last: Option<&str>, mode: Option<&str>, now: i64) -> Option<String> {
    if let Some(id) = q.due.iter().find(|id| Some(id.as_str()) != last).or(q.due.first()) {
        return Some(id.clone());
    }
    if q.new_left > 0 && !q.new.is_empty() {
        return q.new.first().cloned();
    }
    if mode == Some("ahead") {
        // Serve upcoming reviews before pulling a cooling-down learning step forward.
        if let Some(id) = q.ahead.iter().find(|id| Some(id.as_str()) != last).or(q.ahead.first()) {
            return Some(id.clone());
        }
        return q.soon.first().map(|(_, id)| id.clone());
    }
    if let Some((at, id)) = q.soon.first()
        && *at <= now + LEARN_AHEAD_SECS
    {
        return Some(id.clone());
    }
    None
}

/// Extracts the structured local-graded exercise from a follow-up payload, if present.
pub(crate) fn parse_local_exercise(payload: &Value) -> Option<BankExercise> {
    if payload["local"].as_bool() != Some(true) {
        return None;
    }
    serde_json::from_value::<BankExercise>(payload["exercise"].clone()).ok()
}

/// Generates a normal review AI drill (used when bank exercises are exhausted or on mature reviews).
async fn generate(st: &Shared, item: &Item) -> Result<Value> {
    let (avoid, errors) = {
        let db = st.db();
        (db::recent_prompts(&db, &item.id, 4)?, db::recent_errors_for(&db, &item.id, 4)?)
    };
    let task_type = util::pick(&TASK_MIX[..]);
    let topic = util::pick(&prompts::TOPICS);
    let (system, user) = prompts::drill_generate(item, task_type, topic, &avoid, &errors, None);
    let mut ex: GeneratedExercise = ai::ask(st, &system, &user, 0.9).await?;
    if ex.prompt.trim().is_empty() || ex.reference.trim().is_empty() || ex.instruction.trim().is_empty() {
        bail!("Das Modell hat eine unvollständige Aufgabe geliefert");
    }
    if !prompts::TASK_TYPES.contains(&ex.task_type.as_str()) {
        ex.task_type = task_type.to_string();
    }
    let mut payload = serde_json::to_value(&ex)?;
    payload["topic"] = json!(topic);
    Ok(payload)
}

/// Generates a fast, 100% German local-graded Üben-style follow-up exercise (`luecke`/`fehler`/
/// `satzbau`/`umformen`) targeting `miss` in a fresh sentence (graded locally in 0 ms).
async fn generate_follow_up(st: &Shared, item: &Item, miss: &Miss) -> Result<Value> {
    let avoid = db::recent_prompts(&st.db(), &item.id, 4)?;
    let ex_type = ep::pick_type_for_tag(&item.id);
    let mut note: Option<String> = None;
    for _ in 0..2 {
        let (system, user) = prompts::drill_follow_up(item, miss, ex_type, &avoid, note.as_deref());
        let raw: RawExercise = ai::ask_fast_timeout(st, &system, &user, 0.7, Duration::from_secs(45)).await?;
        let ex = raw.into_exercise(format!("fu-{}-{}", item.id, util::now()), &item.id);
        match ep::validate_generated(&ex, Some(ex_type)) {
            Ok(()) => {
                return Ok(json!({
                    "local": true,
                    "exercise": ex,
                    "follow_up": miss,
                }));
            }
            Err(e) => note = Some(e),
        }
    }
    bail!("Konnte keine gültige Folgeaufgabe erzeugen ({})", note.unwrap_or_default())
}

fn follow_up_key(item: &str) -> String {
    format!("folgeaufgabe:{item}")
}

fn drill_key(item: &str) -> String {
    format!("drill:{item}")
}

/// Generates a targeted local-graded AI follow-up in the background after a "Nochmal" rating to
/// fill the topic's next learning/relearning step instead of repeating the same sentence.
fn spawn_follow_up(st: &Shared, item_id: &str, miss: Miss) {
    let at = util::now();
    let wanted = (|| -> Result<bool> {
        let db = st.db();
        let settings = db::get_settings(&db)?;
        if settings.ai_in_practice == "off" || !ai::ready_with(&db, &st.llm, &settings, at)? {
            return Ok(false);
        }
        Ok(db::open_follow_up(&db, item_id, util::day_bounds(at).0)?.is_none())
    })();
    match wanted {
        Ok(true) => {}
        Ok(false) => return,
        Err(e) => return eprintln!("Folgeaufgabe {item_id}: {e:#}"),
    }
    let Ok(guard) = st.try_inflight(follow_up_key(item_id)) else {
        return;
    };
    let (st, item_id) = (st.clone(), item_id.to_string());
    tokio::spawn(async move {
        let _guard = guard;
        let Some(item) = st.cur.get(&item_id) else {
            return;
        };
        let payload = match generate_follow_up(&st, item, &miss).await {
            Ok(p) => p,
            Err(e) => return eprintln!("Folgeaufgabe {item_id}: {e:#}"),
        };
        let db = st.db();
        // Skip storing if the card graduated or was undone while generation was in flight.
        let pending = db::get_card(&db, &item_id)
            .ok()
            .flatten()
            .is_some_and(|c| matches!(c.state, fsrs::LEARN | fsrs::RELEARN));
        if pending && let Err(e) = db::insert_exercise(&db, &item_id, &payload, util::now()) {
            eprintln!("Folgeaufgabe {item_id}: {e:#}");
        }
    });
}

/// Returns a pending follow-up for `item`, waiting briefly if one is still being generated.
async fn follow_up_for(st: &Shared, item: &str, since: i64) -> Result<Option<db::Exercise>> {
    let key = follow_up_key(item);
    let waiter = st.inflight_waiter(&key);
    if let Some(ex) = db::open_follow_up(&st.db(), item, since)? {
        return Ok(Some(ex));
    }
    if let Some(rx) = waiter {
        crate::wait_inflight(rx, FOLLOW_UP_WAIT).await;
        return db::open_follow_up(&st.db(), item, since);
    }
    Ok(None)
}

/// Returns an unanswered exercise for the item, generating one if needed. Waits for an
/// in-flight prefetch of the same item instead of generating a duplicate, and detaches
/// generation so navigating away mid-load still caches the result instead of wasting the call.
async fn exercise_for(st: &Shared, item: &Item) -> Result<db::Exercise> {
    let item_id = item.id.clone();
    let id_load = item.id.clone();
    st.cached_or_spawn(
        drill_key(&item.id),
        Duration::from_secs(60),
        "Die KI-Aufgabe dauert ungewöhnlich lange",
        move |conn| db::open_exercise(conn, &id_load),
        move |st_bg| async move {
            let item = st_bg.cur.get(&item_id).ok_or_else(|| anyhow::anyhow!("Unbekanntes Grammatikthema {item_id}"))?;
            let payload = generate(&st_bg, item).await?;
            let id = db::insert_exercise(&st_bg.db(), &item_id, &payload, util::now())?;
            Ok(db::Exercise { id, item_id, payload })
        },
    )
    .await
}

fn spawn_prefetch_targets(st: Shared, targets: Vec<String>) {
    for id in targets {
        let Ok(guard) = st.try_inflight(drill_key(&id)) else {
            continue;
        };
        let st = st.clone();
        tokio::spawn(async move {
            let _guard = guard;
            if db::has_open_exercise(&st.db(), &id).unwrap_or(true) {
                return;
            }
            if let Some(item) = st.cur.get(&id) {
                match generate(&st, item).await {
                    Ok(payload) => {
                        if let Err(e) = db::insert_exercise(&st.db(), &id, &payload, util::now()) {
                            eprintln!("prefetch {id}: {e:#}");
                        }
                    }
                    Err(e) => eprintln!("prefetch {id}: {e:#}"),
                }
            }
        });
    }
}

fn bank_exhausted_db(st: &Shared, db: &rusqlite::Connection, item: &str) -> bool {
    let ids: Vec<&str> = st.bank.for_item(item).into_iter().map(|e| e.id.as_str()).collect();
    if ids.is_empty() {
        return false;
    }
    let seen = db::bank_last_seen_for(db, &ids).unwrap_or_default();
    ids.iter().all(|id| seen.contains_key(*id))
}

fn prefetch_candidates(
    db: &rusqlite::Connection,
    ai_mode: &str,
    cards: &HashMap<String, Card>,
    due: &[String],
    exhausted: impl Fn(&str) -> bool,
    current: &str,
    now: i64,
) -> Vec<String> {
    if ai_mode == "off" {
        return Vec::new();
    }
    // Look ahead at most 4 due items and warm at most 1 upcoming uncached AI task.
    due.iter()
        .filter(|id| current.is_empty() || id.as_str() != current)
        .take(4)
        .filter(|id| cards.get(*id).is_some_and(|c| wants_ai_lazy(ai_mode, id, c, now, || exhausted(id))))
        .filter(|id| !db::has_open_exercise(db, id).unwrap_or(true))
        .take(1)
        .cloned()
        .collect()
}

/// Background-prefetches AI tasks for upcoming due reviews selected by `wants_ai`.
fn spawn_prefetch(st: Shared, current: String) {
    tokio::spawn(async move {
        let prepared = (|| -> Result<Vec<String>> {
            let db = st.db();
            let settings = db::get_settings(&db)?;
            let now = util::now();
            if settings.ai_in_practice == "off" || !ai::ready_with(&db, &st.llm, &settings, now)? {
                return Ok(Vec::new());
            }
            let cards = db::all_cards(&db)?;
            let queue = build_queue(&cards, &st.cur, &settings, now, &|id| st.bank.count(id) > 0);
            Ok(prefetch_candidates(&db, &settings.ai_in_practice, &cards, &queue.due, |id| bank_exhausted_db(&st, &db, id), &current, now))
        })();
        match prepared {
            Ok(targets) => spawn_prefetch_targets(st, targets),
            Err(e) => eprintln!("prefetch: {e:#}"),
        }
    });
}

fn card_json(item: &Item, card: &Card, now: i64, day_end: i64) -> Value {
    let due_days = (card.state == fsrs::REVIEW)
        .then_some(card.due)
        .flatten()
        .filter(|&d| d >= day_end)
        .map(|d| util::days_between(now, d));
    json!({
        "id": item.id, "level": item.level, "category": item.category, "title": item.title, "kurz": item.kurz,
        "rule": item.rule, "examples": item.examples, "is_new": card.state == fsrs::NEW,
        "learning": matches!(card.state, fsrs::LEARN | fsrs::RELEARN),
        "reps": card.reps, "lapses": card.lapses, "due_days": due_days,
    })
}

// ---------- handlers ----------

#[derive(Deserialize)]
pub struct NextQuery {
    mode: Option<String>,
    /// Present in Alles only. Count grammar exercises since the last forms round.
    since_forms: Option<u32>,
}

/// Serves the next Üben item: follow-up after a miss, AI task when selected, or bank exercise.
pub async fn next(State(st): State<Shared>, Query(q): Query<NextQuery>) -> ApiResult {
    let now = util::now();
    // Ready by the time the queue is empty, also when the app stays open past midnight.
    crate::passages::maybe_prepare_daily(&st);
    crate::phrases::release_due(&st.db(), now)?;
    let (day_start, day_end) = util::day_bounds(now);
    let (item, card, bank_ex, use_ai, ai_ready, misses, prefetch_targets, early, due_in) = {
        let db = st.db();
        let settings = db::get_settings(&db)?;
        let cards = db::all_cards(&db)?;
        let queue = build_queue(&cards, &st.cur, &settings, now, &|id| st.bank.count(id) > 0);
        let last = db::last_bank_item(&db)?;
        let picked = pick(&queue, last.as_deref(), q.mode.as_deref(), now).and_then(|id| Some((st.cur.get(&id)?, cards.get(&id)?.clone())));
        let early = picked.as_ref().is_some_and(|(_, c)| {
            matches!(c.state, fsrs::LEARN | fsrs::RELEARN) && c.due.is_some_and(|d| d > now)
        });
        let mut next_form_in = None;
        if let Some(since) = q.since_forms {
            let interleave = settings.forms_every > 0 && since >= settings.forms_every;
            // Check forms before waiting for or marking an early follow-up as served.
            if interleave || early || picked.is_none() {
                let future = q.mode.as_deref() == Some("ahead");
                let opts = forms_api::QueueOpts {
                    limit: if picked.is_none() && !interleave { 10 } else { 5 },
                    future,
                    reviews_only: !future && !queue.due.is_empty(),
                    ..Default::default()
                };
                let round = forms_api::next_round(&db, &st.forms, &settings, now, opts)?;
                if !round.items.is_empty() || picked.is_none() {
                    return Ok(Json(json!({ "forms": round })));
                }
                next_form_in = round.next_in;
            }
        }
        let Some((item, card)) = picked else {
            return Ok(Json(json!({ "done": true })));
        };
        let mut due_in = card.due.map_or(0, |d| (d - now).max(0));
        if early && let Some(wait) = next_form_in {
            due_in = due_in.min(wait);
        }
        let ids: Vec<&str> = st.bank.for_item(&item.id).into_iter().map(|e| e.id.as_str()).collect();
        let seen = db::bank_last_seen_for(&db, &ids)?;
        let bank_ex = crate::bank_api::pick_exercise(&st.bank, &seen, &item.id, &card, day_start);
        let exhausted = !ids.is_empty() && ids.iter().all(|id| seen.contains_key(*id));
        let use_ai = card.due.is_none_or(|d| d < day_end) && wants_ai(&settings.ai_in_practice, &item.id, &card, exhausted, now);
        let misses = if early { db::misses_since(&db, "card", &item.id, day_start)? } else { 0 };
        let ai_ready = settings.ai_in_practice != "off" && ai::ready_with(&db, &st.llm, &settings, now)?;
        let prefetch_targets = if ai_ready {
            prefetch_candidates(&db, &settings.ai_in_practice, &cards, &queue.due, |id| bank_exhausted_db(&st, &db, id), &item.id, now)
        } else {
            Vec::new()
        };
        (item, card, bank_ex, use_ai, ai_ready, misses, prefetch_targets, early, due_in)
    };
    if !prefetch_targets.is_empty() {
        spawn_prefetch_targets(st.clone(), prefetch_targets);
    }
    // An early learning step is only pulled forward when nothing else is due;
    // after `HOLD_AFTER_MISSES` misses in a day, `hold` enforces waiting.
    let learning = matches!(card.state, fsrs::LEARN | fsrs::RELEARN);
    let hold = misses >= HOLD_AFTER_MISSES;
    // Serve the targeted AI follow-up when available (local-graded bank shape by default, legacy free-text supported).
    if learning && ai_ready
        && let Some(ex) = follow_up_for(&st, &item.id, day_start).await?
    {
        db::mark_served(&st.db(), ex.id, util::now())?;
        let mut out = if let Some(bank_ex) = parse_local_exercise(&ex.payload) {
            json!({
                "card": card_json(item, &card, now, day_end),
                "bank": ep::public_exercise_json(&bank_ex),
                "follow_up_id": ex.id,
            })
        } else {
            exercise_json(item, &card, &ex, now, day_end)
        };
        out["ai"] = json!(true);
        out["early"] = json!(early);
        out["due_in"] = json!(due_in);
        out["hold"] = json!(hold);
        return Ok(Json(out));
    }
    // Fall back to a bank exercise if AI generation fails or is unavailable.
    if use_ai && ai_ready {
        match exercise_for(&st, item).await {
            Ok(ex) => {
                db::mark_served(&st.db(), ex.id, util::now())?;
                let mut out = exercise_json(item, &card, &ex, now, day_end);
                out["ai"] = json!(true);
                return Ok(Json(out));
            }
            Err(e) => eprintln!("KI-Aufgabe in Üben für {}: {e:#} – feste Übung stattdessen", item.id),
        }
    }
    let ex = bank_ex.ok_or_else(|| anyhow::anyhow!("Keine Übung für {}", item.id))?;
    Ok(Json(json!({
        "card": card_json(item, &card, now, day_end), "bank": crate::bank::public_json(ex), "early": early, "due_in": due_in,
        "hold": hold,
    })))
}

fn exercise_json(item: &Item, card: &Card, ex: &db::Exercise, now: i64, day_end: i64) -> Value {
    let p = &ex.payload;
    json!({
        "card": card_json(item, card, now, day_end),
        "exercise": { "id": ex.id, "task_type": p["task_type"], "instruction": p["instruction"], "prompt": p["prompt"], "hint": p["hint"] },
    })
}

#[derive(Deserialize)]
pub struct AnswerReq {
    exercise_id: i64,
    #[serde(default)]
    answer: String,
    /// Structured response for local-graded follow-ups (`luecke`/`fehler`/`satzbau`/`umformen`).
    response: Option<Value>,
    #[serde(default)]
    hint: bool,
    #[serde(default)]
    ms: u64,
}

pub async fn grade(st: &Shared, ex: &db::Exercise, answer: &str) -> Result<(DrillFeedback, GeneratedExercise)> {
    let item = st.cur.get(&ex.item_id).ok_or_else(|| anyhow::anyhow!("Unbekanntes Grammatikthema {}", ex.item_id))?;
    let task: GeneratedExercise = serde_json::from_value(ex.payload.clone()).unwrap_or_default();
    let fb: DrillFeedback = ai::grade(st, prompts::drill_grade(item, &task, answer, st.cur.tag_list()), answer, 0.1).await?;
    Ok((fb, task))
}

fn suggested_rating(fb: &DrillFeedback) -> u8 {
    let has_substantive_error = fb.errors.iter().any(|e| !crate::curriculum::is_mechanical_tag(&e.tag));
    match fb.target.as_str() {
        "correct" if fb.meaning_ok == Some(false) || has_substantive_error => 2,
        "correct" => 3,
        "partial" => 2,
        _ => 1,
    }
}

/// Builds the `Miss` passed to follow-up generation after a missed AI drill.
/// Keeps the target structure and target-specific feedback intact instead of letting
/// an avoided target or unrelated side errors hijack the next exercise.
fn follow_up_miss(item_id: &str, task: &GeneratedExercise, answer: &str, fb: &DrillFeedback) -> Miss {
    let corrected = fb.corrected.trim();
    let has_grammar_fix = fb.errors.iter().any(|e| !crate::curriculum::is_mechanical_tag(&e.tag) && e.tag != "bedeutung");
    let solution = if fb.target == "avoided"
        || corrected.is_empty()
        || corrected == answer.trim()
        || (fb.target == "incorrect" && !has_grammar_fix)
    {
        task.reference.trim().to_string()
    } else {
        corrected.to_string()
    };
    let mut notes: Vec<&str> = Vec::new();
    let comment = fb.comment.trim();
    if !comment.is_empty() {
        notes.push(comment);
    }
    for e in fb.errors.iter().filter(|e| e.tag == item_id) {
        let expl = e.explanation.trim();
        if !expl.is_empty() && !notes.iter().any(|n| n.contains(expl)) {
            notes.push(expl);
        }
    }
    if notes.is_empty() {
        for e in &fb.errors {
            let expl = e.explanation.trim();
            if !expl.is_empty() {
                notes.push(expl);
            }
        }
    }
    Miss {
        task: format!("{} {}", task.instruction, task.prompt),
        answer: answer.into(),
        solution,
        explanation: notes.join(" "),
    }
}

pub async fn answer(State(st): State<Shared>, Json(req): Json<AnswerReq>) -> ApiResult {
    let ex = db::get_exercise(&st.db(), req.exercise_id)?.ok_or_else(|| not_found("Übung"))?;
    if let Some(bank_ex) = parse_local_exercise(&ex.payload) {
        let resp = req.response.as_ref().ok_or_else(|| bad_request("Bitte zuerst eine Antwort eingeben"))?;
        let g = bank::grade(&bank_ex, resp);
        let correct = g.verdict == Verdict::Richtig;
        let answer_str = crate::bank_api::response_text(&bank_ex, resp);
        let sentence = ep::reconstruct_sentence(&bank_ex, resp);
        let can_recheck = g.verdict != Verdict::Richtig
            && sentence.is_some()
            && matches!(bank_ex.kind.as_str(), "luecke" | "fehler" | "umformen");
        let now = util::now();
        let feedback = json!({
            "local": true,
            "verdict": g.verdict,
            "note": g.note,
            "solution": g.solution,
            "hint": req.hint,
            "ms": req.ms,
            "_response": resp,
            "_sentence": sentence.as_deref().unwrap_or(""),
        });
        let (attempt_id, card, settings) = {
            let db = st.db();
            let settings = db::get_settings(&db)?;
            let attempt_id = db::with_tx(&db, || {
                let aid = db::insert_attempt(&db, "drill", ex.id, Some(&ex.item_id), &answer_str, &feedback, correct, now)?;
                if g.verdict != Verdict::Richtig {
                    let tag = if g.spelling_only { "rechtschreibung" } else { ex.item_id.as_str() };
                    let expl = if g.spelling_only { g.note.as_str() } else { bank_ex.explanation.as_str() };
                    db::insert_error(&db, aid, tag, &g.wrong, &g.right, expl, now)?;
                }
                db::mark_answered(&db, ex.id, now)?;
                Ok(aid)
            })?;
            let card = db::get_card(&db, &ex.item_id)?.ok_or_else(|| not_found("Karte"))?;
            (attempt_id, card, settings)
        };
        let (suggested, pace) = crate::bank_api::suggest(g.verdict, req.hint, &bank_ex.kind, req.ms, card.state, card.reps, card.stability);
        let item = st.cur.get(&ex.item_id);
        return Ok(Json(json!({
            "attempt_id": attempt_id,
            "verdict": g.verdict,
            "note": g.note,
            "solution": g.solution,
            "expected": g.right,
            "credited_forms": Vec::<String>::new(),
            "alternatives": g.alternatives,
            "gaps": g.gaps,
            "explanation": bank_ex.explanation,
            "item": { "id": ex.item_id, "title": item.map(|i| i.title.as_str()) },
            "suggested": suggested,
            "pace": pace,
            "intervals": fsrs::preview(&card.memory(), now, &settings.topic_profile()),
            "can_accept": false,
            "can_recheck": can_recheck,
        })));
    }

    let answer = req.answer.trim();
    if answer.is_empty() {
        return Err(bad_request("Bitte zuerst eine Antwort eingeben"));
    }
    let (fb, task) = grade(&st, &ex, answer).await?;
    let feedback = serde_json::to_value(&fb)?;
    let now = util::now();
    let (response, ai_enabled) = {
        let db = st.db();
        let attempt_id = db::with_tx(&db, || {
            let aid = ai::record_feedback(&db, "drill", ex.id, Some(&ex.item_id), answer, &feedback, &fb.errors, now)?;
            db::mark_answered(&db, ex.id, now)?;
            Ok(aid)
        })?;
        let settings = db::get_settings(&db)?;
        let response = feedback_response(&db, &ex, attempt_id, &fb, &task, &settings)?;
        (response, settings.ai_in_practice != "off")
    };
    if ai_enabled {
        spawn_prefetch(st.clone(), ex.item_id.clone());
    }
    if !fb.errors.is_empty() || !fb.improvements.is_empty() {
        crate::error_practice::maybe_spawn_curate(st.clone());
    }
    Ok(Json(response))
}

fn feedback_response(
    db: &rusqlite::Connection,
    ex: &db::Exercise,
    attempt_id: i64,
    fb: &DrillFeedback,
    task: &GeneratedExercise,
    settings: &Settings,
) -> anyhow::Result<Value> {
    let card = db::get_card(db, &ex.item_id)?.ok_or_else(|| anyhow::anyhow!("Karte {} fehlt", ex.item_id))?;
    Ok(json!({
        "attempt_id": attempt_id,
        "feedback": fb,
        "reference": task.reference,
        "suggested": suggested_rating(fb),
        "intervals": fsrs::preview(&card.memory(), util::now(), &settings.topic_profile()),
    }))
}

/// Rechecks an AI drill attempt (free-text or on-demand AI check on a local-graded follow-up).
pub async fn recheck(st: &Shared, attempt: &db::Attempt) -> ApiResult {
    let ex = db::get_exercise(&st.db(), attempt.ref_id)?.ok_or_else(|| not_found("Übung"))?;
    if let Some(bank_ex) = parse_local_exercise(&ex.payload) {
        let item = st.cur.get(&ex.item_id).ok_or_else(|| not_found("Grammatikthema"))?;
        let sentence = attempt.feedback["_sentence"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .or_else(|| ep::reconstruct_sentence(&bank_ex, &attempt.feedback["_response"]))
            .ok_or_else(|| bad_request("Diese Antwort lässt sich nicht mit KI prüfen"))?;
        let task = GeneratedExercise {
            task_type: match bank_ex.kind.as_str() {
                "luecke" => "gap",
                "fehler" => "error",
                _ => "transform",
            }
            .into(),
            instruction: bank::instruction(&bank_ex).to_string(),
            prompt: ep::exercise_prompt_for_ai(&bank_ex),
            hint: String::new(),
            reference: attempt.feedback["solution"].as_str().unwrap_or_default().to_string(),
        };
        let fb: DrillFeedback = ai::grade(st, prompts::drill_grade(item, &task, &sentence, st.cur.tag_list()), &sentence, 0.1).await?;
        let accepted = fb.errors.is_empty() && fb.meaning_ok != Some(false) && fb.target == "correct";
        let fb_val = serde_json::to_value(&fb)?;
        {
            let db = st.db();
            db::with_tx(&db, || {
                db::set_attempt_ai_check(&db, attempt.id, &fb_val)?;
                if accepted {
                    db.execute(
                        "UPDATE attempts SET correct = 1,
                         feedback = json_set(feedback, '$.verdict', 'richtig', '$.ai_accepted', json('true'))
                         WHERE id = ?1",
                        [attempt.id],
                    )?;
                    db.execute("DELETE FROM errors WHERE attempt_id = ?1", [attempt.id])?;
                    db::discard_follow_ups(&db, &ex.item_id)?;
                }
                Ok(())
            })?;
        }
        return Ok(Json(json!({ "accepted": accepted, "answer": sentence, "ai": fb, "suggested": if accepted { 3 } else { 1 } })));
    }

    let (fb, task) = grade(st, &ex, &attempt.answer).await?;
    let fb_val = serde_json::to_value(&fb)?;
    let db = st.db();
    ai::replace_feedback(&db, attempt, &fb_val, &fb.errors)?;
    if fb.target == "correct" && fb.meaning_ok != Some(false) {
        db::discard_follow_ups(&db, &ex.item_id)?;
    }
    let settings = db::get_settings(&db)?;
    Ok(Json(feedback_response(&db, &ex, attempt.id, &fb, &task, &settings)?))
}

#[derive(Deserialize)]
pub struct RateReq {
    attempt_id: i64,
    rating: u8,
}

fn miss_from_attempt(st: &Shared, db: &rusqlite::Connection, attempt: &db::Attempt, item_id: &str) -> Option<Miss> {
    match attempt.kind.as_str() {
        "bank" => {
            let ex_id = attempt.feedback["exercise_id"].as_str()?;
            let ex = st.bank.get(ex_id)?;
            let solution = attempt.feedback["solution"].as_str().unwrap_or_default().to_string();
            Some(Miss {
                task: crate::bank::task_text(ex),
                answer: attempt.answer.clone(),
                solution,
                explanation: ex.explanation.clone(),
            })
        }
        "drill" => {
            let ex = db::get_exercise(db, attempt.ref_id).ok()??;
            if let Some(bank_ex) = parse_local_exercise(&ex.payload) {
                let solution = attempt.feedback["solution"].as_str().unwrap_or_default().to_string();
                return Some(Miss {
                    task: bank::task_text(&bank_ex),
                    answer: attempt.answer.clone(),
                    solution,
                    explanation: bank_ex.explanation,
                });
            }
            let task: GeneratedExercise = serde_json::from_value(ex.payload).unwrap_or_default();
            let fb: DrillFeedback = serde_json::from_value(attempt.feedback.clone()).unwrap_or_default();
            Some(follow_up_miss(item_id, &task, &attempt.answer, &fb))
        }
        _ => None,
    }
}

pub async fn rate(State(st): State<Shared>, Json(req): Json<RateReq>) -> ApiResult {
    if !(1..=4).contains(&req.rating) {
        return Err(bad_request("Bewertung muss zwischen 1 und 4 liegen"));
    }
    let now = util::now();
    let (due, follow_up) = {
        let db = st.db();
        let attempt = db::get_attempt(&db, req.attempt_id)?.ok_or_else(|| not_found("Versuch"))?;
        if attempt.rating.is_some() {
            return Ok(Json(json!({ "ok": true })));
        }
        let item_id = attempt.item_id.clone().ok_or_else(|| bad_request("Kein bewertbarer Versuch"))?;
        let card = db::get_card(&db, &item_id)?.ok_or_else(|| not_found("Karte"))?;
        let profile = db::get_settings(&db)?.topic_profile();
        let mut next = fsrs::schedule(&card.memory(), req.rating, now, &profile);
        next.due = db::balanced_due(&db, "cards", &next, now, util::stable_hash(&item_id, now))?;
        db::with_tx(&db, || {
            let snapshot = db::card_snapshot(&db, "card", &item_id)?;
            db::store_undo(&db, attempt.id, "card", &item_id, snapshot.as_deref(), now)?;
            db::save_review(&db, &card, &next, now)?;
            db::log_review(&db, "card", &item_id, now, req.rating, Some(attempt.id))?;
            db::set_attempt_rating(&db, attempt.id, req.rating)?;
            if next.state == fsrs::REVIEW || req.rating >= 3 {
                db::discard_follow_ups(&db, &item_id)?;
            }
            Ok(())
        })?;
        let follow_up = if req.rating == 1 {
            miss_from_attempt(&st, &db, &attempt, &item_id).map(|m| (item_id, m))
        } else {
            None
        };
        (next.due, follow_up)
    };
    if let Some((item_id, miss)) = follow_up {
        spawn_follow_up(&st, &item_id, miss);
    }
    Ok(Json(json!({ "ok": true, "due": due })))
}

#[derive(Deserialize)]
pub struct UndoReq {
    attempt_id: i64,
}

/// Undoes a topic rating and restores its prior FSRS state.
pub async fn undo(State(st): State<Shared>, Json(req): Json<UndoReq>) -> ApiResult {
    let (card, profile) = {
        let db = st.db();
        let item_id = db::with_tx(&db, || {
            let prev_rating = db::get_attempt(&db, req.attempt_id)?.and_then(|a| a.rating);
            let Some((_, item_id, _)) = db::undo_review(&db, req.attempt_id)? else {
                return Ok(None);
            };
            db.execute("UPDATE attempts SET rating = NULL WHERE id = ?1", [req.attempt_id])?;
            if prev_rating == Some(1) {
                db::discard_follow_ups(&db, &item_id)?;
            }
            Ok(Some(item_id))
        })?
        .ok_or_else(|| bad_request("Diese Bewertung lässt sich nicht mehr zurücknehmen"))?;
        let card = db::get_card(&db, &item_id)?.ok_or_else(|| not_found("Karte"))?;
        let profile = db::get_settings(&db)?.topic_profile();
        (card, profile)
    };
    Ok(Json(json!({ "ok": true, "attempt_id": req.attempt_id, "intervals": fsrs::preview(&card.memory(), util::now(), &profile) })))
}

/// Undoes an unrated AI drill answer and reopens its generated exercise.
pub async fn undo_answer(State(st): State<Shared>, Json(req): Json<UndoReq>) -> ApiResult {
    let db = st.db();
    if !db::undo_drill_answer(&db, req.attempt_id)? {
        return Err(bad_request("Diese Antwort lässt sich nicht mehr zurücknehmen"));
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct SkipReq {
    exercise_id: i64,
}

pub async fn skip(State(st): State<Shared>, Json(req): Json<SkipReq>) -> ApiResult {
    db::mark_answered(&st.db(), req.exercise_id, util::now())?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str, state: i64, due: Option<i64>) -> Card {
        Card {
            item_id: id.into(),
            state,
            due,
            stability: 1.0,
            difficulty: 5.0,
            reps: 0,
            lapses: 0,
            last_review: None,
            introduced_at: None,
            priority: 0,
            suspended: false,
            pre_lapse_s: 0.0,
            pre_lapse_d: 0.0,
        }
    }

    #[test]
    fn queue_ordering_limits_and_steps() {
        let cur = Curriculum::load().unwrap();
        let now = 1_800_000_000;
        let fresh_map = || -> HashMap<String, Card> {
            cur.items.iter().map(|i| (i.id.clone(), card(&i.id, fsrs::NEW, None))).collect()
        };

        // Category interleaving among initial B1 items.
        let mut first: Vec<&Item> = cur.items.iter().collect();
        first.sort_by_key(|i| i.order);
        let cats: std::collections::HashSet<&str> = first.iter().take(8).map(|i| i.category.as_str()).collect();
        assert!(first.iter().take(8).all(|i| i.level == "B1") && cats.len() >= 6, "{cats:?}");

        // Priority on new cards, due cards ahead of new, and backlog sorted by learning step then descending retrievability.
        let mut cards = fresh_map();
        cards.get_mut("futur2").unwrap().priority = 5;
        let q = build_queue(&cards, &cur, &Settings::default(), now, &|_| true);
        assert!(q.due.is_empty() && pick(&q, None, None, now).as_deref() == Some("futur2"));

        cards.insert("praeteritum".into(), Card { stability: 5.0, last_review: Some(now - 40 * 86_400), ..card("praeteritum", fsrs::REVIEW, Some(now - 35 * 86_400)) });
        cards.insert("passiv-grundformen".into(), Card { stability: 10.0, last_review: Some(now - 10 * 86_400), ..card("passiv-grundformen", fsrs::REVIEW, Some(now - 60)) });
        cards.insert("futur1".into(), card("futur1", fsrs::LEARN, Some(now - 10)));
        let q = build_queue(&cards, &cur, &Settings::default(), now, &|_| true);
        assert_eq!(q.due, vec!["futur1", "passiv-grundformen", "praeteritum"]);

        // Learning step pulls forward when nothing else is due and takes priority once due.
        let no_new = Settings { new_per_day: 0, ..Settings::default() };
        let mut step_cards = fresh_map();
        step_cards.insert("praeteritum".into(), card("praeteritum", fsrs::LEARN, Some(now + 180)));
        assert_eq!(pick(&build_queue(&step_cards, &cur, &no_new, now, &|_| true), None, None, now).as_deref(), Some("praeteritum"));
        assert_eq!(pick(&build_queue(&step_cards, &cur, &no_new, now + 200, &|_| true), None, None, now + 200).as_deref(), Some("praeteritum"));

        // Counts split young/mature/learning and never cap due reviews.
        let ids: Vec<&str> = cur.items.iter().map(|i| i.id.as_str()).collect();
        let mut many = fresh_map();
        for (i, id) in ids.iter().take(40).enumerate() {
            let days = if i % 2 == 0 { 30 } else { 5 };
            many.insert(id.to_string(), Card { last_review: Some(now - days * 86_400), ..card(id, fsrs::REVIEW, Some(now - 60)) });
        }
        many.insert(ids[40].to_string(), card(ids[40], fsrs::LEARN, Some(now - 1)));
        let c = build_queue(&many, &cur, &no_new, now, &|_| true).counts(now);
        assert_eq!((c["young"].as_u64(), c["mature"].as_u64(), c["learning"].as_u64(), c["due"].as_u64(), c["new_left"].as_u64()), (Some(20), Some(20), Some(1), Some(41), Some(0)));

        // Practice ahead: earliest future due day first, excludes same-day reviewed cards (no loop),
        // and spaces a cooling-down learning step behind other ahead cards.
        let (day_start, day_end) = util::day_bounds(now);
        let mut ahead_cards = fresh_map();
        ahead_cards.insert("futur1".into(), Card { last_review: Some(day_start + 60), ..card("futur1", fsrs::REVIEW, Some(day_end + 3600)) });
        ahead_cards.insert("praeteritum".into(), Card { last_review: Some(day_start - 3 * 86_400), ..card("praeteritum", fsrs::REVIEW, Some(day_end + 3600)) });
        ahead_cards.insert("futur2".into(), Card { last_review: Some(day_start - 5 * 86_400), ..card("futur2", fsrs::REVIEW, Some(day_end + 3 * 86_400)) });
        ahead_cards.insert("passiv-grundformen".into(), card("passiv-grundformen", fsrs::RELEARN, Some(now + 600)));
        let q_ahead = build_queue(&ahead_cards, &cur, &no_new, now, &|_| true);
        assert_eq!(q_ahead.ahead, vec!["praeteritum", "futur2"]);
        assert_eq!(q_ahead.counts(now)["ahead"].as_u64(), Some(2));
        // Ahead serves upcoming reviews before cooling-down RELEARN, and avoids `last`.
        assert_eq!(pick(&q_ahead, None, Some("ahead"), now).as_deref(), Some("praeteritum"));
        assert_eq!(pick(&q_ahead, Some("praeteritum"), Some("ahead"), now).as_deref(), Some("futur2"));
        // Once all ahead reviews have been reviewed today, ahead falls back to pending learning steps.
        ahead_cards.get_mut("praeteritum").unwrap().last_review = Some(now);
        ahead_cards.get_mut("futur2").unwrap().last_review = Some(now);
        let q_done = build_queue(&ahead_cards, &cur, &no_new, now, &|_| true);
        assert!(q_done.ahead.is_empty());
        assert_eq!(q_done.counts(now)["ahead"].as_u64(), Some(0));
        assert_eq!(pick(&q_done, None, Some("ahead"), now).as_deref(), Some("passiv-grundformen"));
        // Without pending learning steps either, ahead finishes instead of looping on today's reviews.
        ahead_cards.remove("passiv-grundformen");
        let q_empty = build_queue(&ahead_cards, &cur, &no_new, now, &|_| true);
        assert_eq!(pick(&q_empty, None, Some("ahead"), now), None);
    }

    #[test]
    fn ai_tasks_and_follow_up_miss() {
        let now = 1_800_000_000;
        let review = |days: i64| Card { state: fsrs::REVIEW, due: Some(now), last_review: Some(now - days * 86_400), ..card("x", fsrs::REVIEW, Some(now)) };
        assert!(wants_ai("exhausted", "x", &review(3), true, now));
        assert!(!wants_ai("off", "x", &review(3), true, now));
        assert!(!wants_ai("often", "x", &card("x", fsrs::LEARN, Some(now)), true, now));
        assert!(!wants_ai("exhausted", "x", &review(60), false, now));
        let ids: Vec<String> = (0..300).map(|i| format!("t{i}")).collect();
        let hits = ids.iter().filter(|id| wants_ai("often", id, &review(30), false, now)).count();
        assert!((60..140).contains(&hits), "{hits}");
        assert!(ids.iter().all(|id| !wants_ai("often", id, &review(5), false, now)));

        let task = GeneratedExercise {
            task_type: "translate".into(),
            instruction: "Übersetzen Sie den Satz ins Deutsche.".into(),
            prompt: "After a long workout, your legs can hurt.".into(),
            hint: String::new(),
            reference: "Nach einem langen Training können einem die Beine wehtun.".into(),
        };
        let err = |tag: &str, expl: &str| prompts::ErrorItem { wrong: "w".into(), right: "r".into(), tag: tag.into(), explanation: expl.into(), ..Default::default() };

        // Avoided target (with or without side errors) preserves task.reference + comment.
        let fb_avoided = DrillFeedback {
            target: "avoided".into(),
            corrected: "Die Beine können nach einem langen Training schmerzen.".into(),
            comment: "Mit „einem“ als Dativform von „man“ wäre der Satz passend.".into(),
            errors: vec![err("kasus-praepositionen", "Nach „nach“ steht der Dativ.")],
            ..Default::default()
        };
        let m = follow_up_miss("indefinitpronomen", &task, "Die Beinen können nach ein langes Training schmerzen.", &fb_avoided);
        assert_eq!((m.solution.as_str(), m.explanation.as_str()), (task.reference.as_str(), fb_avoided.comment.as_str()));

        // Partial target keeps fb.corrected + comment + target-only error explanations.
        let fb_partial = DrillFeedback {
            target: "partial".into(),
            corrected: "Wenn wir früher losgefahren wären, wären wir pünktlich gewesen.".into(),
            comment: "Im Hauptsatz fehlt „gewesen“.".into(),
            errors: vec![err("konj2-vergangenheit", "Bei „sein“: wären + gewesen."), err("rechtschreibung", "Kleinschreibung beachten.")],
            ..Default::default()
        };
        let m3 = follow_up_miss("konj2-vergangenheit", &task, "Wenn wir früher losgefahren wären, wären wir pünktlich.", &fb_partial);
        assert_eq!(m3.solution, fb_partial.corrected);
        assert!(m3.explanation.contains("wären + gewesen") && !m3.explanation.contains("Kleinschreibung"));

        // Incorrect target where corrected only patched a typo falls back to task.reference.
        let fb_typo = DrillFeedback {
            target: "incorrect".into(),
            corrected: "Der Dorfladen ist wahrscheinlich geschlossen.".into(),
            comment: "Hier fehlt das Futur I für die Vermutung.".into(),
            errors: vec![err("rechtschreibung", "Doppel-s in „geschlossen“.")],
            ..Default::default()
        };
        let fut = GeneratedExercise { instruction: "Übersetzen Sie mit Futur I.".into(), prompt: "The village shop is probably closed.".into(), reference: "Der Dorfladen wird wohl geschlossen sein.".into(), ..Default::default() };
        let m4 = follow_up_miss("futur1", &fut, "Der Dorfladen ist wahrscheinlich geschlosen.", &fb_typo);
        assert_eq!((m4.solution.as_str(), m4.explanation.as_str()), (fut.reference.as_str(), fb_typo.comment.as_str()));

        // `prefetch_candidates` skips `exhausted` on LEARN cards and items past lookahead=4, and returns at most 1 target.
        let conn = db::open(":memory:").unwrap();
        let mut cmap = HashMap::new();
        cmap.insert("a".into(), card("a", fsrs::LEARN, Some(now)));
        cmap.insert("b".into(), review(3));
        cmap.insert("c".into(), review(3));
        cmap.insert("d".into(), review(3));
        cmap.insert("e".into(), review(3));
        cmap.insert("f".into(), review(3));
        let due = vec!["a".into(), "b".into(), "c".into(), "d".into(), "e".into(), "f".into()];
        let checked = std::cell::RefCell::new(Vec::<String>::new());
        let picks = prefetch_candidates(&conn, "exhausted", &cmap, &due, |id| {
            checked.borrow_mut().push(id.to_string());
            id == "c" || id == "d" || id == "f"
        }, "", now);
        assert_eq!(picks, vec!["c"]);
        assert_eq!(checked.borrow().as_slice(), &["b", "c"]);

        // Local-graded follow-up payload roundtrips cleanly through `parse_local_exercise`, `recent_prompts`, and `bank::grade`.
        let local_ex = BankExercise {
            id: "fu-kasus-1".into(),
            item: "kasus-artikel".into(),
            kind: "luecke".into(),
            text: "Ich rufe ___ (er) morgen früh an.".into(),
            answers: vec![vec!["ihn".into()]],
            explanation: "anrufen + Akkusativ: ihn.".into(),
            ..Default::default()
        };
        let payload = json!({ "local": true, "exercise": local_ex, "follow_up": { "answer": "ihm" } });
        let ex_id = db::insert_exercise(&conn, "kasus-artikel", &payload, now).unwrap();
        let loaded = db::open_follow_up(&conn, "kasus-artikel", now - 60).unwrap().unwrap();
        assert_eq!(loaded.id, ex_id);
        let parsed = parse_local_exercise(&loaded.payload).unwrap();
        assert_eq!(bank::grade(&parsed, &json!({ "gaps": ["ihn"] })).verdict, Verdict::Richtig);
        assert_eq!(bank::grade(&parsed, &json!({ "gaps": ["ihm"] })).verdict, Verdict::Falsch);
        assert_eq!(db::recent_prompts(&conn, "kasus-artikel", 4).unwrap(), vec!["Ich rufe ___ (er) morgen früh an."]);
    }
}
