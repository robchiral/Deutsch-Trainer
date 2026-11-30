//! HTTP handlers for Forms: queue selection, local grading, speed-based rating, and custom cards.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Query, State};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiResult, bad_request, not_found};
use crate::db::{self, FormCard};
use crate::forms::{Form, Forms};
use crate::{Shared, ai, fsrs, util};

/// Virtual set id for recently missed forms.
const HARD_SET: &str = "schwierig";

/// Window for pulling learning steps forward when nothing else is due.
const LEARN_AHEAD_SECS: i64 = 20 * 60;
/// From this many "Nochmal" a day on, a form's waiting screen holds so Enter does not skip the countdown.
const HOLD_AFTER_MISSES: i64 = 2;

struct Queue {
    picks: Vec<String>,
    /// Seconds until the next pending learning step when nothing else is queued.
    next_in: Option<i64>,
    /// Form id of the earliest pending learning step when `next_in` is set.
    soon_first: Option<String>,
    learning: usize,
    young: usize,
    mature: usize,
    new_left: usize,
    /// Newly created custom cards (bypass the daily new-form limit).
    flagged: usize,
    /// Future reviews not yet reviewed today, eligible for "practice ahead".
    ahead_count: usize,
    /// Pending same-day learning steps, earliest first.
    later: Vec<i64>,
}

impl Queue {
    /// Same shape as the topic counts: reviews are never capped, only new forms have a daily limit.
    fn counts(&self) -> Value {
        json!({
            "due": self.learning + self.young + self.mature,
            "learning": self.learning,
            "young": self.young,
            "mature": self.mature,
            "new_left": self.new_left,
            "flagged": self.flagged,
            "ahead": self.ahead_count,
            "later": self.later.len(),
            "later_first": self.later.first(),
        })
    }
}

/// Interleaves new forms across lists proportionally to list size.
fn intro_order<'a>(forms: &'a Forms, personal: &'a [Form], set: Option<&str>) -> Vec<&'a Form> {
    let mut keyed: Vec<(f64, &Form)> = Vec::new();
    for s in forms.sets.iter().filter(|s| set.is_none_or(|x| x == s.set)) {
        let list: Vec<&Form> = forms.all.iter().filter(|f| f.set == s.set).collect();
        let n = list.len() as f64;
        keyed.extend(list.into_iter().enumerate().map(|(i, f)| ((i as f64 + 0.5) / n, f)));
    }
    if !personal.is_empty() && set.is_none_or(|x| x == crate::forms::VOCAB_SET) {
        let n = personal.len() as f64;
        keyed.extend(personal.iter().enumerate().map(|(i, f)| ((i as f64 + 0.5) / n, f)));
    }
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
    keyed.into_iter().map(|(_, f)| f).collect()
}

fn load_personal(db: &rusqlite::Connection) -> anyhow::Result<Vec<Form>> {
    Ok(crate::forms::personal_forms(&db::vocab_active_list(db)?))
}

fn find_form<'a>(forms: &'a Forms, personal: &'a [Form], id: &str) -> Option<&'a Form> {
    forms.get(id).or_else(|| personal.iter().find(|f| f.id == id))
}

#[derive(Default)]
struct QueueOpts<'a> {
    set: Option<&'a str>,
    limit: usize,
    /// Pull pending learning steps forward immediately (skip waiting screen).
    ahead: bool,
    /// Practice future REVIEW forms not yet reviewed today ("Vorausüben").
    future: bool,
}

fn vocab_id(form_id: &str) -> Option<i64> {
    form_id.strip_prefix(crate::forms::VOCAB_SET)?.strip_prefix(':')?.parse().ok()
}

/// Orders `(bucket, hash, set, id)` rows by bucket while interleaving sets within each bucket.
fn interleave_by_set<'a>(mut rows: Vec<(i64, u64, &'a str, &'a str)>) -> Vec<&'a str> {
    rows.sort_by_key(|&(b, h, _, _)| (b, h));
    let mut set_counts: HashMap<(i64, &str), usize> = HashMap::new();
    let mut interleaved: Vec<(i64, usize, u64, &str)> = rows
        .into_iter()
        .map(|(b, h, set_name, id)| {
            let rank = *set_counts.entry((b, set_name)).and_modify(|x| *x += 1).or_insert(0);
            (b, rank, h, id)
        })
        .collect();
    interleaved.sort_by_key(|&(b, rank, h, _)| (b, rank, h));
    interleaved.into_iter().map(|(_, _, _, id)| id).collect()
}

/// Builds the forms queue; `ahead` pulls upcoming learning steps forward immediately and `future`
/// pulls upcoming future REVIEW forms not yet reviewed today ("Vorausüben").
fn build_queue(
    forms: &Forms,
    personal: &[Form],
    cards: &HashMap<String, FormCard>,
    per_day: u32,
    now: i64,
    w: &[f64; fsrs::PARAMS],
    opts: QueueOpts<'_>,
) -> Queue {
    let QueueOpts { set, limit: n, ahead, future } = opts;
    let (day_start, day_end) = util::day_bounds(now);
    let in_set = |f: &Form| set.is_none_or(|s| f.set == s);
    let card = |id: &str| cards.get(id).copied().unwrap_or_default();
    let custom_prefix = format!("{}:", crate::forms::VOCAB_SET);
    let introduced_today = cards
        .iter()
        .filter(|(id, c)| !id.starts_with(&custom_prefix) && c.introduced_at.is_some_and(|t| t >= day_start))
        .count();
    // Practicing a specific list bypasses the global daily new-form cap.
    let new_left = if set.is_some() { usize::MAX } else { (per_day as usize).saturating_sub(introduced_today) };

    let mut learning_due: Vec<(i64, &str)> = Vec::new();
    let mut review_due: Vec<(i64, u64, &str, &str)> = Vec::new();
    let mut future_due: Vec<(i64, u64, &str, &str)> = Vec::new();
    let mut soon: Vec<(i64, &str)> = Vec::new();
    let (mut learning, mut young, mut mature, mut ahead_count) = (0, 0, 0, 0);
    let mut later = Vec::new();
    for f in forms.all.iter().chain(personal.iter()).filter(|f| in_set(f)) {
        let c = card(&f.id);
        if matches!(c.state, fsrs::LEARN | fsrs::RELEARN) && c.due.is_some_and(|at| at > now && at < day_end) {
            later.push(c.due.unwrap_or(now));
        }
        match (c.state, c.due) {
            (fsrs::NEW, _) => {}
            (fsrs::LEARN | fsrs::RELEARN, Some(at)) if at <= now + LEARN_AHEAD_SECS => {
                learning += 1;
                if n > 0 {
                    if at <= now { learning_due.push((at, &f.id)) } else { soon.push((at, &f.id)) }
                }
            }
            // Reviews due before midnight belong to today's queue.
            (fsrs::REVIEW, Some(at)) if at < day_end => {
                if crate::drill::is_mature(at, c.last_review) {
                    mature += 1;
                } else {
                    young += 1;
                }
                if n > 0 {
                    let elapsed = c.last_review.map_or(0.0, |l| util::days_between(l, now) as f64);
                    let r = fsrs::retrievability(elapsed, c.stability, w);
                    // Descending retrievability in 2% buckets, interleaved across sets within each bucket.
                    let bucket = -((r * 50.0).round() as i64);
                    review_due.push((bucket, util::stable_hash(&f.id, day_start), f.set.as_str(), f.id.as_str()));
                }
            }
            // Future reviews not yet reviewed today are eligible for "practice ahead".
            (fsrs::REVIEW, Some(at)) if c.last_review.is_none_or(|l| l < day_start) => {
                ahead_count += 1;
                if n > 0 && future {
                    let days_out = util::days_between(now, at);
                    future_due.push((days_out, util::stable_hash(&f.id, day_start), f.set.as_str(), f.id.as_str()));
                }
            }
            _ => {}
        }
    }
    later.sort_unstable();
    // Only prioritized custom cards bypass the daily new-form limit.
    let is_priority_custom = |f: &Form| f.set == crate::forms::VOCAB_SET && cards.get(&f.id).is_some_and(|c| c.state == fsrs::NEW && c.priority > 0);
    if n == 0 {
        let flagged = personal.iter().filter(|f| in_set(f) && is_priority_custom(f)).count();
        let unseen = forms.all.iter().chain(personal.iter()).filter(|f| in_set(f) && cards.get(&f.id).is_none_or(|c| c.state == fsrs::NEW)).count();
        let fresh_left = unseen.saturating_sub(flagged);
        return Queue {
            picks: Vec::new(),
            next_in: None,
            soon_first: None,
            learning,
            young,
            mature,
            new_left: if set.is_some() { fresh_left } else { new_left.min(fresh_left) },
            flagged,
            ahead_count,
            later,
        };
    }
    learning_due.sort();
    let interleaved = interleave_by_set(review_due);
    soon.sort();
    let mut flagged: Vec<(i64, &str)> =
        personal.iter().filter(|f| in_set(f) && is_priority_custom(f)).filter_map(|f| cards.get(&f.id).map(|c| (-c.priority, f.id.as_str()))).collect();
    flagged.sort();
    let fresh: Vec<&Form> = intro_order(forms, personal, set).into_iter().filter(|f| card(&f.id).state == fsrs::NEW && !is_priority_custom(f)).collect();
    // Single-list view reports all remaining unseen forms (no daily limit).
    let fresh_left = fresh.len();

    let mut picks: Vec<String> = learning_due.iter().map(|(_, id)| id.to_string()).collect();
    picks.extend(interleaved.into_iter().map(str::to_string));
    picks.extend(flagged.iter().map(|(_, id)| id.to_string()));
    picks.extend(fresh.into_iter().take(new_left.min(n)).map(|f| f.id.clone()));
    let mut next_in = None;
    let mut soon_first = None;
    if picks.is_empty() {
        if future && !future_due.is_empty() {
            picks.extend(interleave_by_set(future_due).into_iter().map(str::to_string));
        } else if ahead {
            picks.extend(soon.iter().map(|(_, id)| id.to_string()));
        } else if let Some((at, id)) = soon.first() {
            next_in = Some(at - now);
            soon_first = Some((*id).to_string());
        }
    }
    picks.truncate(n);
    Queue {
        picks,
        next_in,
        soon_first,
        learning,
        young,
        mature,
        new_left: if set.is_some() { fresh_left } else { new_left.min(fresh_left) },
        flagged: flagged.len(),
        ahead_count,
        later,
    }
}

/// Today's form counts computed from pre-loaded card and active custom-card IDs (no DB lock needed).
pub fn today_counts_from(forms: &Forms, personal_ids: &[i64], cards: &HashMap<String, FormCard>, per_day: u32, now: i64) -> Value {
    let personal: Vec<Form> = personal_ids
        .iter()
        .map(|id| Form {
            id: format!("{}:{id}", crate::forms::VOCAB_SET),
            set: crate::forms::VOCAB_SET.into(),
            ..Default::default()
        })
        .collect();
    build_queue(forms, &personal, cards, per_day, now, &fsrs::W, QueueOpts::default()).counts()
}

/// Today's form counts and aggregate progress by area (for `/api/stats`), without loading vocab text or `hard_forms`.
pub fn summary_from(
    forms: &Forms,
    personal_ids: &[i64],
    cards: &HashMap<String, FormCard>,
    per_day: u32,
    now: i64,
) -> (Value, Value) {
    let personal: Vec<Form> = personal_ids
        .iter()
        .map(|id| Form {
            id: format!("{}:{id}", crate::forms::VOCAB_SET),
            set: crate::forms::VOCAB_SET.into(),
            ..Default::default()
        })
        .collect();
    let counts = build_queue(forms, &personal, cards, per_day, now, &fsrs::W, QueueOpts::default()).counts();
    let personal_meta = crate::forms::personal_set();
    let mut area_order: Vec<&str> = Vec::new();
    let mut area_stats: HashMap<&str, (usize, usize)> = HashMap::new();
    let mut set_group: HashMap<&str, &str> = HashMap::new();
    for s in forms.sets.iter().chain(std::iter::once(&personal_meta)) {
        set_group.insert(s.set.as_str(), s.gruppe.as_str());
        if !area_stats.contains_key(s.gruppe.as_str()) {
            area_order.push(s.gruppe.as_str());
            area_stats.insert(s.gruppe.as_str(), (0, 0));
        }
    }
    let (mut learned, mut mature, mut total) = (0usize, 0usize, 0usize);
    for f in forms.all.iter().chain(personal.iter()) {
        total += 1;
        let c = cards.get(&f.id);
        let is_learned = c.is_some_and(|c| c.state != fsrs::NEW);
        let is_mature = c.is_some_and(|c| c.state == fsrs::REVIEW && c.due.is_some_and(|d| crate::drill::is_mature(d, c.last_review)));
        if is_learned {
            learned += 1;
        }
        if is_mature {
            mature += 1;
        }
        if let Some(&g) = set_group.get(f.set.as_str())
            && let Some(entry) = area_stats.get_mut(g)
        {
            entry.0 += is_learned as usize;
            entry.1 += 1;
        }
    }
    let areas: Vec<Value> = area_order
        .into_iter()
        .map(|name| {
            let (l, t) = area_stats[name];
            json!({ "name": name, "learned": l, "total": t })
        })
        .collect();
    let progress = json!({ "learned": learned, "mature": mature, "total": total, "areas": areas });
    (counts, progress)
}

/// Today's form counts for Üben and the home page.
pub fn today_counts(st: &Shared, db: &rusqlite::Connection, per_day: u32, now: i64) -> anyhow::Result<Value> {
    let personal_ids = db::vocab_active_ids(db)?;
    let cards = db::form_cards(db)?;
    Ok(today_counts_from(&st.forms, &personal_ids, &cards, per_day, now))
}

/// Public form payload with solutions stripped.
fn public(f: &Form, c: Option<&FormCard>, now: i64, day_end: i64) -> Value {
    let is_new = c.is_none_or(|c| c.state == fsrs::NEW);
    // Prioritized new custom card (bypasses daily limit).
    let flagged = f.set == crate::forms::VOCAB_SET && c.is_some_and(|c| c.state == fsrs::NEW && c.priority > 0);
    // Active learning/relearning step.
    let learning = c.is_some_and(|c| c.state == fsrs::LEARN || c.state == fsrs::RELEARN);
    let due_days = c
        .filter(|c| c.state == fsrs::REVIEW)
        .and_then(|c| c.due)
        .filter(|&d| d >= day_end)
        .map(|d| util::days_between(now, d));
    let mut out = match f.kind.as_str() {
        "verb" => json!({ "id": f.id, "kind": f.kind, "inf": f.inf }),
        "nomen" => json!({ "id": f.id, "kind": f.kind, "wort": f.wort, "bedeutung": f.hinweis }),
        _ => json!({ "id": f.id, "kind": f.kind, "satz": f.satz, "englisch": f.englisch }),
    };
    out["set"] = json!(f.set);
    out["is_new"] = json!(is_new);
    out["learning"] = json!(learning);
    out["flagged"] = json!(flagged);
    out["due_days"] = json!(due_days);
    out
}

#[derive(Deserialize)]
pub struct NextQuery {
    #[serde(default = "five")]
    n: usize,
    set: Option<String>,
    /// Pull pending learning steps forward immediately.
    #[serde(default)]
    ahead: bool,
    /// `mode=ahead` practices future REVIEW forms not yet reviewed today ("Vorausüben").
    mode: Option<String>,
    /// Reviews only (no new forms), used between grammar reviews in Üben.
    #[serde(default)]
    reviews_only: bool,
}

fn five() -> usize {
    5
}

/// Forms missed at least twice in the last 30 days, most missed first.
fn hard_forms(db: &rusqlite::Connection, now: i64) -> anyhow::Result<Vec<String>> {
    let mut stmt = db.prepare(
        "SELECT json_extract(feedback, '$.form_id') AS f, COUNT(*) FROM attempts
         WHERE kind = 'form' AND correct = 0 AND created_at >= ?1 GROUP BY f HAVING COUNT(*) >= 2 ORDER BY COUNT(*) DESC, f",
    )?;
    let rows = stmt.query_map([now - 30 * 86_400], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Practice round for difficult forms regardless of due date (clears once answered right within 10 min).
fn hard_round(st: &Shared, db: &rusqlite::Connection, cards: &HashMap<String, FormCard>, n: usize, now: i64) -> anyhow::Result<Value> {
    let day_end = util::day_bounds(now).1;
    let recently_right: std::collections::HashSet<String> = db
        .prepare("SELECT json_extract(feedback, '$.form_id') FROM attempts WHERE kind = 'form' AND correct = 1 AND created_at >= ?1")?
        .query_map([now - 600], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<_>>()?;
    let hard = hard_forms(db, now)?;
    let personal = load_personal(db)?;
    let open: Vec<&String> = hard.iter().filter(|id| !recently_right.contains(*id)).collect();
    let items: Vec<Value> = open.iter().take(n).filter_map(|id| find_form(&st.forms, &personal, id)).map(|f| public(f, cards.get(&f.id), now, day_end)).collect();
    Ok(json!({ "items": items, "counts": { "due": open.len(), "learning": 0, "young": open.len(), "mature": 0, "new_left": 0 } }))
}

pub async fn next(State(st): State<Shared>, Query(q): Query<NextQuery>) -> ApiResult {
    let now = util::now();
    let day_end = util::day_bounds(now).1;
    let (settings, cards, personal) = {
        let db = st.db();
        let settings = db::get_settings(&db)?;
        let cards = db::form_cards(&db)?;
        if q.set.as_deref() == Some(HARD_SET) {
            return Ok(Json(hard_round(&st, &db, &cards, q.n.clamp(0, 30), now)?));
        }
        let personal = load_personal(&db)?;
        (settings, cards, personal)
    };
    let w = settings.form_profile().w;
    let mut queue = build_queue(
        &st.forms,
        &personal,
        &cards,
        settings.form_limit(),
        now,
        &w,
        QueueOpts { set: q.set.as_deref(), limit: q.n.clamp(0, 30), ahead: q.ahead, future: q.mode.as_deref() == Some("ahead") },
    );
    if q.reviews_only {
        queue.picks.retain(|id| cards.get(id).is_some_and(|c| c.state != fsrs::NEW));
    }
    let hold = if let Some(ref fid) = queue.soon_first {
        let day_start = util::day_bounds(now).0;
        db::misses_since(&st.db(), "form", fid, day_start)? >= HOLD_AFTER_MISSES
    } else {
        false
    };
    let items: Vec<Value> = queue.picks.iter().filter_map(|id| find_form(&st.forms, &personal, id)).map(|f| public(f, cards.get(&f.id), now, day_end)).collect();
    Ok(Json(json!({ "items": items, "counts": queue.counts(), "next_in": queue.next_in, "hold": hold })))
}

/// Per-list progress overview for Home and Curriculum.
pub async fn overview(State(st): State<Shared>) -> ApiResult {
    let now = util::now();
    let day_end = util::day_bounds(now).1;
    let (settings, cards, personal, hard) = {
        let db = st.db();
        (db::get_settings(&db)?, db::form_cards(&db)?, load_personal(&db)?, hard_forms(&db, now)?)
    };
    // Always list custom cards even when empty so users can add entries.
    let personal_meta = crate::forms::personal_set();
    let mut sets: Vec<Value> = st
        .forms
        .sets
        .iter()
        .chain(std::iter::once(&personal_meta))
        .map(|s| {
            let set_forms: Vec<&Form> = if s.set == crate::forms::VOCAB_SET {
                personal.iter().collect()
            } else {
                st.forms.all.iter().filter(|f| f.set == s.set).collect()
            };
            let learned = set_forms.iter().filter(|f| cards.get(&f.id).is_some_and(|c| c.state != fsrs::NEW)).count();
            // Match queue semantics: reviews due from midnight, learning steps by clock time.
            let due = set_forms
                .iter()
                .filter(|f| cards.get(&f.id).is_some_and(|c| c.state != fsrs::NEW && c.due.is_some_and(|d| d <= now || (c.state == fsrs::REVIEW && d < day_end))))
                .count();
            let mature = set_forms
                .iter()
                .filter(|f| cards.get(&f.id).is_some_and(|c| c.state == fsrs::REVIEW && c.due.is_some_and(|d| crate::drill::is_mature(d, c.last_review))))
                .count();
            // Collect curriculum topics covered by this list.
            let mut items: Vec<&str> = set_forms.iter().map(|f| f.item.as_str()).collect();
            items.sort();
            items.dedup();
            json!({ "set": s.set, "title": s.title, "gruppe": s.gruppe, "item": s.item, "items": items, "total": set_forms.len(), "learned": learned, "mature": mature, "due": due })
        })
        .collect();
    if !hard.is_empty() {
        sets.insert(0, json!({ "set": HARD_SET, "title": "Schwierige Formen", "item": "", "items": [], "total": hard.len(), "learned": 0, "due": 0, "hard": true }));
    }
    let counts = build_queue(&st.forms, &personal, &cards, settings.form_limit(), now, &settings.form_profile().w, QueueOpts::default()).counts();
    Ok(Json(json!({ "sets": sets, "counts": counts })))
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct FormAnswer {
    praet: String,
    part: String,
    aux: String,
    art: String,
    plural: String,
    text: String,
    gaps: Vec<String>,
}

#[derive(Deserialize)]
pub struct AnswerReq {
    form_id: String,
    answer: FormAnswer,
    #[serde(default)]
    ms: u64,
}

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn same(given: &str, expected: &str) -> bool {
    let (g, e) = (norm(given), norm(expected));
    // Require capitalization only when the expected answer is capitalized.
    g == e || (e.chars().next().is_some_and(char::is_lowercase) && g.to_lowercase() == e)
}

/// Grades an answer field by field: `(label, given, expected, ok)`.
fn grade(f: &Form, a: &FormAnswer) -> Vec<(String, String, String, bool)> {
    match f.kind.as_str() {
        "verb" => {
            // Accept `/`-separated alternatives (e.g. sandte/sendete).
            let any = |given: &str, expected: &str| expected.split('/').any(|x| same(given, x.trim())) || same(given, expected);
            vec![
                ("Präteritum".into(), a.praet.clone(), f.praet.clone(), any(&a.praet, &f.praet)),
                ("Partizip II".into(), a.part.clone(), f.part.clone(), any(&a.part, &f.part)),
                ("Hilfsverb".into(), a.aux.clone(), f.aux.clone(), any(&a.aux, &f.aux)),
            ]
        }
        "nomen" => {
            let none = f.plural == "-";
            let plural_ok = if none { ["", "-", "–"].contains(&norm(&a.plural).as_str()) } else { same(&a.plural, &f.plural) };
            vec![
                ("Artikel".into(), a.art.clone(), f.art.clone(), a.art == f.art),
                ("Plural".into(), a.plural.clone(), if none { "kein Plural".into() } else { f.plural.clone() }, plural_ok),
            ]
        }
        _ => {
            // Ignore capitalization on sentence-initial gaps.
            let initial = f.satz.trim_start().starts_with("___");
            let n_gaps = f.satz.matches("___").count();
            if n_gaps > 1 {
                let given: Vec<String> = if !a.gaps.is_empty() {
                    (0..n_gaps).map(|i| a.gaps.get(i).cloned().unwrap_or_default()).collect()
                } else {
                    let parts: Vec<&str> = a.text.split('|').collect();
                    (0..n_gaps).map(|i| parts.get(i).copied().unwrap_or("").trim().to_string()).collect()
                };
                let variants: Vec<Vec<&str>> = f
                    .antworten
                    .iter()
                    .map(|v| v.split('|').map(str::trim).collect::<Vec<_>>())
                    .filter(|v| v.len() == n_gaps)
                    .collect();
                let slot_ok = |i: usize, g: &str, e: &str| same(g, e) || (i == 0 && initial && norm(g).to_lowercase() == e.to_lowercase());
                // Pick closest accepted variant; break ties by longest matching prefix (flags case, not preposition).
                let best = variants
                    .iter()
                    .min_by_key(|v| {
                        let wrong: Vec<usize> = (0..n_gaps).filter(|&i| !slot_ok(i, &given[i], v[i])).collect();
                        (wrong.len(), std::cmp::Reverse(wrong.first().copied().unwrap_or(n_gaps)))
                    })
                    .cloned()
                    .unwrap_or_else(|| vec![""; n_gaps]);
                // Fixed two-gap forms label slots as Präposition and Kasus.
                let label = |i: usize| match (f.set != crate::forms::VOCAB_SET && n_gaps == crate::forms::PREP_CASE_GAPS, i) {
                    (true, 0) => "Präposition".to_string(),
                    (true, _) => "Kasus".to_string(),
                    _ => format!("Lücke {}", i + 1),
                };
                (0..n_gaps).map(|i| (label(i), given[i].clone(), best[i].to_string(), slot_ok(i, &given[i], best[i]))).collect()
            } else {
                let text = a.gaps.first().map(String::as_str).unwrap_or(&a.text);
                let ok = f.antworten.iter().any(|x| same(text, x) || (initial && norm(text).to_lowercase() == x.to_lowercase()));
                vec![("Lösung".into(), text.to_string(), f.antworten.join(" / "), ok)]
            }
        }
    }
}

fn solution_text(f: &Form) -> String {
    match f.kind.as_str() {
        "verb" => format!("{} – {} – {} {}", f.inf, f.praet, f.aux, f.part),
        "nomen" if f.plural == "-" => format!("{} {} (kein Plural)", f.art, f.wort),
        "nomen" => format!("{} {}, die {}", f.art, f.wort, f.plural),
        _ => {
            let n_gaps = f.satz.matches(crate::bank::GAP).count();
            if n_gaps == 0 || f.antworten.is_empty() {
                return f.satz.clone();
            }
            let slots: Vec<&str> = if n_gaps > 1 { f.antworten[0].split('|').map(str::trim).collect() } else { vec![f.antworten[0].as_str()] };
            crate::bank::fill_gaps_clean(&f.satz, &slots)
        }
    }
}

/// Auto-rating from correctness and speed (auto-Easy requires reps >= 2 and stability >= 7 d).
fn rating(correct: bool, ms: u64, kind: &str, gaps: usize, state: i64, reps: i64, stability: f64) -> u8 {
    let fast_ms: u64 = if kind == "verb" { 9_000 } else { 5_000 + (gaps.saturating_sub(1) as u64) * 2_500 };
    match () {
        _ if !correct => 1,
        _ if ms == 0 => 3,
        _ if ms > 3 * fast_ms => 2,
        _ if ms <= fast_ms && fsrs::can_auto_easy(state, reps, stability) => 4,
        _ => 3,
    }
}

pub async fn answer(State(st): State<Shared>, Json(req): Json<AnswerReq>) -> ApiResult {
    let owned_personal: Option<Form>;
    let f: &Form = if let Some(f) = st.forms.get(&req.form_id) {
        f
    } else if let Some(vid) = vocab_id(&req.form_id) {
        let v = db::vocab_get(&st.db(), vid)?.filter(|v| !v.archived).ok_or_else(|| not_found("Form"))?;
        owned_personal = Some(crate::forms::vocab_to_form(&v));
        owned_personal.as_ref().unwrap()
    } else {
        return Err(not_found("Form"));
    };
    let fields = grade(f, &req.answer);
    let correct = fields.iter().all(|x| x.3);
    let given: Vec<String> = fields.iter().filter(|x| !x.1.trim().is_empty()).map(|x| x.1.trim().to_string()).collect();
    let solution = solution_text(f);
    let now = util::now();
    let (attempt_id, rate, archived, intervals, next) = {
        let db = st.db();
        db::with_tx(&db, || {
            let card = db::form_card(&db, &f.id)?.unwrap_or_default();
            let snapshot = db::card_snapshot(&db, "form", &f.id)?;
            let rate = rating(correct, req.ms, &f.kind, f.satz.matches("___").count().max(1), card.state, card.reps, card.stability);
            let profile = db::get_settings(&db)?.form_profile();
            // Preview all four intervals so the user can override the auto-rating with 1–4.
            let intervals = fsrs::preview(&card.memory(), now, &profile);
            let mut next = fsrs::schedule(&card.memory(), rate, now, &profile);
            next.due = db::balanced_due(&db, "form_cards", &next, now, util::stable_hash(&f.id, now))?;
            // Custom cards bypass the daily new-form cap, so they do not consume `introduced_at` slots.
            let introduce = f.set != crate::forms::VOCAB_SET;
            db::save_form_review(&db, &f.id, &next, now, introduce)?;

            let feedback = json!({ "form_id": f.id, "verdict": if correct { "richtig" } else { "falsch" }, "rating": rate, "ms": req.ms });
            let attempt_id = db::insert_attempt(&db, "form", 0, Some(&f.item), &given.join(" · "), &feedback, correct, now)?;
            db::store_undo(&db, attempt_id, "form", &f.id, snapshot.as_deref(), now)?;
            db::log_review(&db, "form", &f.id, now, rate, Some(attempt_id))?;
            let archived = archive_if_known(&db, &f.id, &next, now)?;
            if !correct {
                let wrong: Vec<String> =
                    fields.iter().filter(|x| !x.3).map(|x| if x.1.trim().is_empty() { "–".into() } else { x.1.trim().to_string() }).collect();
                let right: Vec<String> = fields.iter().filter(|x| !x.3).map(|x| x.2.clone()).collect();
                let note = if f.hinweis.is_empty() { solution.clone() } else { f.hinweis.clone() };
                db::insert_error(&db, attempt_id, &f.item, &wrong.join(" · "), &right.join(" · "), &note, now)?;
            }
            Ok((attempt_id, rate, archived, intervals, next))
        })?
    };
    let fields: Vec<Value> =
        fields.iter().map(|(label, given, expected, ok)| json!({ "label": label, "given": given, "expected": expected, "ok": ok })).collect();
    Ok(Json(json!({
        "attempt_id": attempt_id,
        "verdict": if correct { "richtig" } else { "falsch" },
        "fields": fields,
        "solution": solution,
        "hinweis": f.hinweis,
        "rating": rate,
        "archived": archived,
        "intervals": intervals,
        "next": fsrs::format_interval(next.due - now),
    })))
}

#[derive(Deserialize)]
pub struct OverrideReq {
    attempt_id: i64,
}

/// Auto-archive custom cards once their next interval reaches 60 days (restorable anytime).
const VOCAB_ARCHIVE_DAYS: i64 = 60;

fn archive_if_known(db: &rusqlite::Connection, form_id: &str, next: &fsrs::Scheduled, now: i64) -> anyhow::Result<bool> {
    let Some(id) = vocab_id(form_id) else { return Ok(false) };
    let known = next.state == fsrs::REVIEW && next.due - now >= VOCAB_ARCHIVE_DAYS * 86_400;
    if known {
        db::vocab_set_archived(db, id, true, now)?;
    }
    Ok(known)
}

/// Restores a custom card if undo reverses an auto-archive.
fn unarchive_vocab(db: &rusqlite::Connection, form_id: &str) -> anyhow::Result<()> {
    if let Some(id) = vocab_id(form_id) {
        db.execute("UPDATE vocab SET archived_at = NULL WHERE id = ?1", [id])?;
    }
    Ok(())
}

/// Re-rates a form attempt from its pre-answer state (`typo` also marks it correct and clears errors).
fn rerate_form(db: &rusqlite::Connection, attempt_id: i64, rating: u8, typo: bool) -> anyhow::Result<Option<String>> {
    let now = util::now();
    db::with_tx(db, || {
        let Some((_, form_id, _)) = db::undo_review(db, attempt_id)? else { return Ok(None) };
        unarchive_vocab(db, &form_id)?;
        let card = db::form_card(db, &form_id)?.unwrap_or_default();
        let mut next = fsrs::schedule(&card.memory(), rating, now, &db::get_settings(db)?.form_profile());
        next.due = db::balanced_due(db, "form_cards", &next, now, attempt_id as u64)?;
        // Re-store the pre-answer snapshot so Ctrl+Z undo remains available.
        let snapshot = db::card_snapshot(db, "form", &form_id)?;
        db::store_undo(db, attempt_id, "form", &form_id, snapshot.as_deref(), now)?;
        // Keep introduced status for regular forms; custom cards bypass the daily cap.
        let introduce = !form_id.starts_with(&format!("{}:", crate::forms::VOCAB_SET));
        db::save_form_review(db, &form_id, &next, now, introduce)?;
        db::log_review(db, "form", &form_id, now, rating, Some(attempt_id))?;
        archive_if_known(db, &form_id, &next, now)?;
        if typo {
            db.execute(
                "UPDATE attempts SET correct = 1, feedback = json_set(feedback, '$.rating', ?2, '$.verdict', 'richtig', '$.override', json('true')) WHERE id = ?1",
                rusqlite::params![attempt_id, rating],
            )?;
            db.execute("DELETE FROM errors WHERE attempt_id = ?1", [attempt_id])?;
        } else {
            db.execute("UPDATE attempts SET feedback = json_set(feedback, '$.rating', ?2) WHERE id = ?1", rusqlite::params![attempt_id, rating])?;
        }
        Ok(Some(fsrs::format_interval(next.due - now)))
    })
}

/// Marks a missed form answer as a typo and re-rates it as Good.
pub async fn override_typo(State(st): State<Shared>, Json(req): Json<OverrideReq>) -> ApiResult {
    let next = rerate_form(&st.db(), req.attempt_id, 3, true)?.ok_or_else(|| bad_request("Diese Antwort lässt sich nicht mehr ändern"))?;
    Ok(Json(json!({ "ok": true, "next": next })))
}

#[derive(Deserialize)]
pub struct RerateReq {
    attempt_id: i64,
    rating: u8,
}

/// Overrides the auto-rating on the last form answer.
pub async fn rerate(State(st): State<Shared>, Json(req): Json<RerateReq>) -> ApiResult {
    if !(1..=4).contains(&req.rating) {
        return Err(bad_request("Bewertung muss 1–4 sein"));
    }
    let next = rerate_form(&st.db(), req.attempt_id, req.rating, false)?
        .ok_or_else(|| bad_request("Diese Antwort lässt sich nicht mehr ändern"))?;
    Ok(Json(json!({ "ok": true, "next": next })))
}

/// Undoes the last form answer, restoring FSRS state and deleting the attempt.
pub async fn undo_answer(State(st): State<Shared>, Json(req): Json<OverrideReq>) -> ApiResult {
    let db = st.db();
    let undone = db::with_tx(&db, || {
        let Some((_, form_id, _)) = db::undo_review(&db, req.attempt_id)? else {
            return Ok(false);
        };
        unarchive_vocab(&db, &form_id)?;
        db.execute("DELETE FROM attempts WHERE id = ?1 AND kind = 'form'", [req.attempt_id])?;
        Ok(true)
    })?;
    if !undone {
        return Err(bad_request("Diese Antwort lässt sich nicht mehr zurücknehmen"));
    }
    Ok(Json(json!({ "ok": true })))
}

// ---------- writing phrases ----------

const PHRASE_SETS: [&str; 4] = [crate::forms::VOCAB_SET, "wendungen", "nomen-verb", "funktionsverben"];

/// Filters out metalinguistic grammar-rule titles saved as custom cards (e.g. "trotz + Genitiv")
/// so only real phrases/collocations appear as Schreiben Redemittel.
fn is_grammar_rule_label(de: &str) -> bool {
    let s = de.trim();
    s.contains(" + ")
        || s.contains(" → ")
        || s.contains(": ")
        || ["Akkusativ", "Dativ", "Genitiv", "Nominativ", "Konjunktiv", "Plusquamperfekt", "Passiv", "Nebensatz", "Präteritum", "Perfekt"]
            .iter()
            .any(|term| s.contains(term))
}

/// Selects writing phrase candidates: due/active custom phrases (capped at half the pool so started
/// Wendungen aren't crowded out), then started phrases (due first), then random new.
pub fn phrase_candidates(st: &Shared, db: &rusqlite::Connection, n: usize) -> anyhow::Result<Vec<(String, String)>> {
    let personal = load_personal(db)?;
    let cards = db::form_cards(db)?;
    let mut custom: Vec<(i64, &Form)> = personal
        .iter()
        .filter(|f| !is_grammar_rule_label(&f.stichwort))
        .map(|f| {
            let key = cards.get(&f.id).and_then(|c| c.due).unwrap_or(i64::MAX);
            (key, f)
        })
        .collect();
    custom.sort_by_key(|(k, _)| *k);

    let mut bank_phrases: Vec<(u8, i64, &Form)> = st
        .forms
        .all
        .iter()
        .filter(|f| PHRASE_SETS.contains(&f.set.as_str()))
        .map(|f| {
            let c = cards.get(&f.id);
            let started = c.is_some_and(|c| c.state != fsrs::NEW);
            let rank = if started { 0 } else { 1 };
            let key = if rank == 1 { util::rand_below(1_000_000) as i64 } else { c.and_then(|c| c.due).unwrap_or(i64::MAX) };
            (rank, key, f)
        })
        .collect();
    bank_phrases.sort_by_key(|(r, k, _)| (*r, *k));

    let custom_cap = (n / 2).max(1).min(custom.len());
    let mut out: Vec<(String, String)> = custom
        .iter()
        .take(custom_cap)
        .map(|(_, f)| (f.id.clone(), f.stichwort.clone()))
        .collect();
    for (_, _, f) in bank_phrases {
        if out.len() >= n {
            break;
        }
        out.push((f.id.clone(), f.stichwort.clone()));
    }
    for (_, f) in custom.into_iter().skip(custom_cap) {
        if out.len() >= n {
            break;
        }
        out.push((f.id.clone(), f.stichwort.clone()));
    }
    Ok(out)
}

/// Random sample of German idioms/collocations avoiding `avoid`.
pub fn random_phrases(st: &Shared, db: &rusqlite::Connection, n: usize, avoid: &[String]) -> anyhow::Result<Vec<String>> {
    let personal = load_personal(db)?;
    let skip: Vec<String> = avoid.iter().map(|a| a.to_lowercase()).collect();
    let mut list: Vec<(usize, String)> = st
        .forms
        .all
        .iter()
        .chain(personal.iter().filter(|f| !is_grammar_rule_label(&f.stichwort)))
        .filter(|f| PHRASE_SETS.contains(&f.set.as_str()))
        .filter(|f| {
            let low = f.stichwort.to_lowercase();
            !skip.iter().any(|s| s.contains(&low) || low.contains(s))
        })
        .map(|f| (util::rand_below(1_000_000), f.stichwort.clone()))
        .collect();
    list.sort_by_key(|(k, _)| *k);
    Ok(list.into_iter().take(n).map(|(_, s)| s).collect())
}

/// Credits started phrases used correctly in writing as Good if due by tomorrow.
pub fn credit_used(db: &rusqlite::Connection, ids: &[String], now: i64) -> anyhow::Result<usize> {
    if ids.is_empty() {
        return Ok(0);
    }
    let profile = db::get_settings(db)?.form_profile();
    let cutoff = util::day_bounds(now).1 + 86_400;
    db::with_tx(db, || {
        let mut n = 0;
        for id in ids {
            let Some(card) = db::form_card(db, id)? else { continue };
            if card.state == fsrs::NEW || card.due.is_some_and(|d| d >= cutoff) {
                continue;
            }
            let mut next = fsrs::schedule(&card.memory(), 3, now, &profile);
            next.due = db::balanced_due(db, "form_cards", &next, now, util::stable_hash(id, now))?;
            db::save_form_review(db, id, &next, now, false)?;
            db::log_review(db, "form", id, now, 3, None)?;
            archive_if_known(db, id, &next, now)?;
            n += 1;
        }
        Ok(n)
    })
}

// ---------- custom cards ----------

fn vocab_status(archived: bool, card: Option<&db::FormCard>, now: i64) -> String {
    if archived {
        return "sicher gelernt".into();
    }
    let Some(c) = card else { return "neu".into() };
    if c.state == fsrs::NEW {
        return "neu".into();
    }
    let due = c.due.unwrap_or(0);
    if c.state == fsrs::LEARN || c.state == fsrs::RELEARN {
        return if due <= now { "fällig".into() } else { "Lernschritt".into() };
    }
    let day_end = util::day_bounds(now).1;
    if due < day_end {
        "fällig".into()
    } else {
        match util::days_between(now, due) {
            0 => "fällig".into(),
            1 => "morgen".into(),
            d => format!("in {d} Tagen"),
        }
    }
}

pub async fn vocab_list(State(st): State<Shared>) -> ApiResult {
    let (list, cards) = {
        let db = st.db();
        (db::vocab_list(&db)?, db::form_cards(&db)?)
    };
    let now = util::now();
    let vocab: Vec<Value> = list
        .into_iter()
        .map(|v| {
            let card = cards.get(&format!("{}:{}", crate::forms::VOCAB_SET, v.id));
            let mut obj = serde_json::to_value(&v).unwrap_or_default();
            if let Some(m) = obj.as_object_mut() {
                m.insert("state".into(), json!(card.map_or(fsrs::NEW, |c| c.state)));
                m.insert("due".into(), json!(card.and_then(|c| c.due).unwrap_or(0)));
                m.insert("status".into(), json!(vocab_status(v.archived, card, now)));
            }
            obj
        })
        .collect();
    Ok(Json(json!({ "vocab": vocab })))
}

#[derive(Deserialize)]
pub struct VocabReq {
    id: Option<i64>,
    en: String,
    de: String,
    #[serde(default)]
    satz: String,
    #[serde(default)]
    antworten: Vec<String>,
    #[serde(default)]
    hinweis: String,
}

/// Saves a custom card; without a sentence, prompts for the full expression directly.
fn save_vocab(db: &rusqlite::Connection, req: VocabReq, quelle: &str) -> Result<(i64, bool), crate::api::ApiError> {
    let (en, de) = (req.en.trim(), req.de.trim());
    let mut satz = req.satz.trim().to_string();
    if de.is_empty() || (en.is_empty() && (satz.is_empty() || satz == "___")) {
        return Err(bad_request("Ausdruck/Regel und Hinweis oder Satz mit ___ angeben"));
    }
    let mut antworten: Vec<String> = req.antworten.iter().map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
    if satz.is_empty() {
        satz = "___".into();
    }
    let gaps = satz.matches("___").count();
    if !(1..=3).contains(&gaps) {
        return Err(bad_request("Der Satz braucht 1 bis 3 Lücken ___"));
    }
    if antworten.is_empty() {
        if gaps == 1 {
            antworten = vec![de.to_string()];
        } else {
            return Err(bad_request("Bei mehreren Lücken die Antworten mit | trennen (z. B. auf | angewiesen)"));
        }
    } else if gaps > 1 {
        let mut clean = Vec::with_capacity(antworten.len());
        for a in &antworten {
            let parts: Vec<&str> = a.split('|').map(str::trim).collect();
            if parts.len() != gaps || parts.iter().any(|p| p.is_empty()) {
                return Err(bad_request("Bei mehreren Lücken je Antwort alle Lücken mit | trennen (z. B. auf | angewiesen)"));
            }
            clean.push(parts.join(" | "));
        }
        antworten = clean;
    }
    let now = util::now();
    if let Some(id) = req.id
        && let Some(other) = db::vocab_by_de(db, de)?
        && other != id
    {
        return Err(bad_request("Dieser Ausdruck existiert schon."));
    }
    db::with_tx(db, || {
        let (id, new) = db::vocab_save(db, req.id, en, de, &satz, &antworten, req.hinweis.trim(), quelle, now)?;
        if new {
            // Prioritize newly created custom cards ahead of the daily new-form cap.
            db::flag_form(db, &format!("{}:{id}", crate::forms::VOCAB_SET))?;
        }
        Ok((id, new))
    })
    .map_err(Into::into)
}

pub async fn vocab_save(State(st): State<Shared>, Json(req): Json<VocabReq>) -> ApiResult {
    let db = st.db();
    let (id, new) = save_vocab(&db, req, "")?;
    let card = db::vocab_get(&db, id)?;
    Ok(Json(json!({ "id": id, "new": new, "card": card })))
}

#[derive(Deserialize)]
pub struct CardReq {
    #[serde(default)]
    wrong: String,
    right: String,
    #[serde(default)]
    sentence: String,
    #[serde(default)]
    tag: String,
    #[serde(default)]
    explanation: String,
}

fn card_source_key(wrong: &str, right: &str, sentence: &str, tag: &str) -> String {
    if tag.is_empty() {
        right.to_string()
    } else {
        let ctx: String = sentence.chars().take(60).collect();
        format!("{tag}|{wrong}→{right}|{ctx}")
    }
}

fn find_existing_vocab_card(db: &rusqlite::Connection, source_key: &str, right: &str, tag: &str) -> anyhow::Result<Option<(i64, Option<db::Vocab>)>> {
    let id = match db::vocab_by_source(db, source_key)? {
        Some(id) => Some(id),
        None if tag.is_empty() => db::vocab_by_de(db, right)?,
        None => None,
    };
    let Some(id) = id else {
        return Ok(None);
    };
    let mut card = db::vocab_get(db, id)?;
    if let Some(c) = card.as_mut()
        && c.archived
    {
        db::vocab_set_archived(db, id, false, util::now())?;
        c.archived = false;
    }
    Ok(Some((id, card)))
}

/// Creates a custom cloze card from feedback via AI (falls back to the original sentence without AI).
pub async fn vocab_card(State(st): State<Shared>, Json(req): Json<CardReq>) -> ApiResult {
    let (wrong, right, sentence, tag, explanation) = (
        req.wrong.trim(),
        req.right.trim(),
        req.sentence.trim(),
        req.tag.trim(),
        req.explanation.trim(),
    );
    if right.is_empty() {
        return Err(bad_request("Kein Ausdruck angegeben"));
    }
    let source_key = card_source_key(wrong, right, sentence, tag);
    let inflight_key = format!("vocab_card:{source_key}");
    let _guard = loop {
        if let Some((id, card)) = find_existing_vocab_card(&st.db(), &source_key, right, tag)? {
            return Ok(Json(json!({ "id": id, "new": false, "card": card })));
        }
        match st.try_inflight(inflight_key.clone()) {
            Ok(g) => {
                // Re-check after acquiring the guard in case a concurrent creator just finished.
                if let Some((id, card)) = find_existing_vocab_card(&st.db(), &source_key, right, tag)? {
                    return Ok(Json(json!({ "id": id, "new": false, "card": card })));
                }
                break g;
            }
            Err(rx) => {
                if !crate::wait_inflight(rx, std::time::Duration::from_secs(45)).await {
                    return Err(bad_request("Die Karte dauert ungewöhnlich lange – bitte noch einmal versuchen."));
                }
            }
        }
    };
    let in_text = || {
        let satz = if sentence.contains(right) { sentence.replacen(right, "___", 1) } else { "___".into() };
        (satz, vec![right.to_string()])
    };
    let req = match ai::custom_card(&st, wrong, right, sentence, tag, explanation).await {
        Ok(mut c) if !c.en.trim().is_empty() || c.satz != "___" => {
            if c.satz == "___" {
                (c.satz, c.antworten) = in_text();
            }
            VocabReq { id: None, en: c.en, de: c.de, satz: c.satz, antworten: c.antworten, hinweis: c.note }
        }
        other => {
            if let Err(e) = other {
                eprintln!("Eigene Karte ohne KI: {e:#}");
            }
            let (satz, antworten) = in_text();
            let en = if !explanation.is_empty() {
                explanation.to_string()
            } else if !wrong.is_empty() {
                format!("statt „{wrong}“")
            } else {
                "Eigene Karte".to_string()
            };
            VocabReq { id: None, en, de: right.to_string(), satz, antworten, hinweis: explanation.to_string() }
        }
    };
    let db = st.db();
    let (id, new) = save_vocab(&db, req, &source_key)?;
    let card = db::vocab_get(&db, id)?;
    Ok(Json(json!({ "id": id, "new": new, "card": card })))
}

#[derive(Deserialize)]
pub struct ArchiveReq {
    archived: bool,
}

pub async fn vocab_archive(
    State(st): State<Shared>,
    axum::extract::Path(id): axum::extract::Path<i64>,
    Json(req): Json<ArchiveReq>,
) -> ApiResult {
    db::vocab_set_archived(&st.db(), id, req.archived, util::now())?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn vocab_delete(State(st): State<Shared>, axum::extract::Path(id): axum::extract::Path<i64>) -> ApiResult {
    db::vocab_delete(&st.db(), id)?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curriculum::Curriculum;

    fn forms() -> Forms {
        Forms::load(std::path::Path::new("data/formen"), &Curriculum::load().unwrap()).unwrap().0
    }

    #[test]
    fn grading_and_queue_limits() {
        let forms = forms();
        // Grading: verbs, slash variants, prep+case, capitalization, multi-gap custom cards.
        let nehmen = forms.get("verben:nehmen").unwrap();
        let ok = FormAnswer { praet: "nahm".into(), part: "genommen".into(), aux: "hat".into(), ..Default::default() };
        assert!(grade(nehmen, &ok).iter().all(|x| x.3));
        assert!(!grade(nehmen, &FormAnswer { praet: "nehmte".into(), ..ok })[0].3);
        let fahren = forms.get("verben:fahren").unwrap();
        assert!(grade(fahren, &FormAnswer { praet: "fuhr".into(), part: "gefahren".into(), aux: "ist".into(), ..Default::default() }).iter().all(|x| x.3));
        let senden = forms.get("verben:senden").unwrap();
        let weak = FormAnswer { praet: "sendete".into(), part: "gesendet".into(), aux: "hat".into(), ..Default::default() };
        assert!(grade(senden, &weak).iter().all(|x| x.3) && !grade(senden, &FormAnswer { praet: "sende".into(), ..weak })[0].3);
        let bitten = forms.get("rektion:bitten").unwrap();
        let gaps = |a: &str, b: &str| FormAnswer { gaps: vec![a.into(), b.into()], ..Default::default() };
        assert!(grade(bitten, &gaps("um", "einen")).iter().all(|x| x.3));
        let case = grade(bitten, &gaps("um", "einem"));
        assert_eq!((case[0].0.as_str(), case[0].3, case[1].0.as_str(), case[1].3, case[1].2.as_str()), ("Präposition", true, "Kasus", false, "einen"));
        assert_eq!(solution_text(bitten), "Darf ich Sie um einen Gefallen bitten?");
        let mixed = grade(forms.get("rektion:erzaehlen").unwrap(), &gaps("über", "deinem"));
        assert_eq!((mixed[0].3, mixed[1].3, mixed[1].2.as_str()), (true, false, "deinen"));
        assert!(!grade(forms.get("dativverben:danken").unwrap(), &FormAnswer { text: "ihnen".into(), ..Default::default() })[0].3);
        assert_eq!(solution_text(forms.get("praepositionen:durch").unwrap()), "Wir sind durch den Wald gewandert.");
        assert!(grade(forms.get("konj2-formen:lassen").unwrap(), &FormAnswer { text: "ließe".into(), ..Default::default() })[0].3);
        let multi = Form {
            kind: "satz".into(), set: crate::forms::VOCAB_SET.into(),
            satz: "___ länger ich warte, ___ ungeduldiger werde ich.".into(),
            antworten: vec!["Je | desto".into(), "Je | umso".into()], ..Default::default()
        };
        assert_eq!(solution_text(&multi), "Je länger ich warte, desto ungeduldiger werde ich.");
        assert!(grade(&multi, &FormAnswer { gaps: vec!["je".into(), "umso".into()], ..Default::default() }).iter().all(|x| x.3));
        let partial = grade(&multi, &FormAnswer { gaps: vec!["Je".into(), "als".into()], ..Default::default() });
        assert_eq!((partial[0].3, partial[1].3, partial[1].2.as_str(), partial[1].0.as_str()), (true, false, "desto", "Lücke 2"));

        // Queue mixing, daily limit, priority custom cards, backlog R-order, auto-Easy, soon_first, and custom cap bypass.
        let now = 1_800_000_000;
        let q = build_queue(&forms, &[], &HashMap::new(), 30, now, &fsrs::W, QueueOpts { limit: 30, ..Default::default() });
        assert_eq!(q.picks.len(), 30);
        let count = |set: &str| q.picks.iter().filter(|id| id.starts_with(&format!("{set}:"))).count();
        assert!(count("nomen") >= count("verben") && count("verben") > count("wechselpraefixe"));
        assert_eq!(build_queue(&forms, &[], &HashMap::new(), 4, now, &fsrs::W, QueueOpts { limit: 10, ..Default::default() }).picks.len(), 4);

        let personal = crate::forms::personal_forms(&[db::Vocab {
            id: 7, created_at: 0, en: "trotz + (der Regen)".into(), de: "trotz + Genitiv".into(),
            satz: "Wir gingen trotz ___ spazieren.".into(), antworten: vec!["des Regens".into()],
            hinweis: String::new(), quelle: String::new(), archived: false,
        }]);
        let cards = HashMap::from([
            ("verben:gelingen".to_string(), FormCard { priority: 2, ..Default::default() }),
            ("wortschatz:7".to_string(), FormCard { priority: 1, ..Default::default() }),
        ]);
        let q_prio = build_queue(&forms, &personal, &cards, 0, now, &fsrs::W, QueueOpts { limit: 5, ..Default::default() });
        assert_eq!((q_prio.picks, q_prio.flagged), (vec!["wortschatz:7".to_string()], 1));

        // Custom card introduced today does not consume new_forms_per_day; `new_left` is capped to fresh items.
        let custom_today = HashMap::from([(
            "wortschatz:7".to_string(),
            FormCard { state: fsrs::LEARN, due: Some(now + 600), introduced_at: Some(now - 30), ..Default::default() },
        )]);
        assert_eq!(build_queue(&forms, &personal, &custom_today, 2, now, &fsrs::W, QueueOpts { limit: 5, ..Default::default() }).new_left, 2);
        assert_eq!(build_queue(&forms, &personal, &custom_today, 100, now, &fsrs::W, QueueOpts { set: Some("wortschatz"), limit: 5, ..Default::default() }).new_left, 0);

        let backlog = HashMap::from([
            ("verben:nehmen".to_string(), FormCard { state: fsrs::REVIEW, stability: 4.0, last_review: Some(now - 30 * 86_400), due: Some(now - 26 * 86_400), ..Default::default() }),
            ("nomen:ergebnis".to_string(), FormCard { state: fsrs::REVIEW, stability: 12.0, last_review: Some(now - 10 * 86_400), due: Some(now - 60), ..Default::default() }),
            ("rektion:warten".to_string(), FormCard { state: fsrs::RELEARN, due: Some(now - 5), ..Default::default() }),
        ]);
        assert_eq!(build_queue(&forms, &[], &backlog, 0, now, &fsrs::W, QueueOpts { limit: 5, ..Default::default() }).picks, vec!["rektion:warten", "nomen:ergebnis", "verben:nehmen"]);

        assert_eq!(rating(true, 2_000, "satz", 1, fsrs::REVIEW, 1, 10.0), 3);
        assert_eq!(rating(true, 2_000, "satz", 1, fsrs::REVIEW, 3, 4.0), 3);
        assert_eq!(rating(true, 2_000, "satz", 1, fsrs::REVIEW, 2, 7.0), 4);

        let waiting = HashMap::from([("rektion:warten".to_string(), FormCard { state: fsrs::RELEARN, due: Some(now + 120), ..Default::default() })]);
        let q_wait = build_queue(&forms, &[], &waiting, 0, now, &fsrs::W, QueueOpts { limit: 5, ..Default::default() });
        assert!(q_wait.picks.is_empty() && q_wait.next_in == Some(120) && q_wait.soon_first.as_deref() == Some("rektion:warten"));

        // Practice ahead: picks earliest future REVIEW forms (excluding same-day reviews), interleaved across sets,
        // and spaces a cooling-down RELEARN form behind future reviews.
        let (day_start, day_end) = util::day_bounds(now);
        let future_cards = HashMap::from([
            ("verben:nehmen".to_string(), FormCard { state: fsrs::REVIEW, last_review: Some(day_start + 60), due: Some(day_end + 3600), ..Default::default() }),
            ("verben:fahren".to_string(), FormCard { state: fsrs::REVIEW, last_review: Some(day_start - 2 * 86_400), due: Some(day_end + 3600), ..Default::default() }),
            ("nomen:ergebnis".to_string(), FormCard { state: fsrs::REVIEW, last_review: Some(day_start - 3 * 86_400), due: Some(day_end + 3 * 86_400), ..Default::default() }),
            ("rektion:warten".to_string(), FormCard { state: fsrs::RELEARN, due: Some(now + 120), ..Default::default() }),
        ]);
        let q_f0 = build_queue(&forms, &[], &future_cards, 0, now, &fsrs::W, QueueOpts { limit: 0, ..Default::default() });
        assert_eq!(q_f0.counts()["ahead"].as_u64(), Some(2));
        let q_f = build_queue(&forms, &[], &future_cards, 0, now, &fsrs::W, QueueOpts { limit: 5, future: true, ..Default::default() });
        assert_eq!(q_f.picks, vec!["verben:fahren", "nomen:ergebnis"]);
        assert_eq!(q_f.next_in, None);
    }

    #[test]
    fn vocab_lifecycle_status_and_phrases() {
        let now = 1_800_000_000;
        let (_, day_end) = util::day_bounds(now);
        assert_eq!(vocab_status(true, None, now), "sicher gelernt");
        assert_eq!(vocab_status(false, None, now), "neu");
        assert_eq!(vocab_status(false, Some(&FormCard { state: fsrs::LEARN, due: Some(now - 10), ..Default::default() }), now), "fällig");
        assert_eq!(vocab_status(false, Some(&FormCard { state: fsrs::LEARN, due: Some(now + 600), ..Default::default() }), now), "Lernschritt");
        assert_eq!(vocab_status(false, Some(&FormCard { state: fsrs::REVIEW, due: Some(day_end - 60), ..Default::default() }), now), "fällig");
        assert_eq!(vocab_status(false, Some(&FormCard { state: fsrs::REVIEW, due: Some(day_end + 3600), ..Default::default() }), now), "morgen");
        assert_eq!(vocab_status(false, Some(&FormCard { state: fsrs::REVIEW, due: Some(day_end + 4 * 86_400), ..Default::default() }), now), "in 5 Tagen");

        let conn = db::open(":memory:").unwrap();
        let req = |en: &str, satz: &str| VocabReq {
            id: None, en: en.into(), de: "sich freuen über + Akk.".into(), satz: satz.into(),
            antworten: vec!["über".into()], hinweis: "Vergangenes: über + Akk.".into(),
        };
        assert!(save_vocab(&conn, req("", "Sie hat sich gestern sehr ___ das Geschenk gefreut."), "").is_ok());
        assert!(save_vocab(&conn, req("", ""), "").is_err());
        assert!(save_vocab(&conn, req("", "___"), "").is_err());
        assert!(save_vocab(&conn, VocabReq { id: None, en: "to depend on".into(), de: "auf etwas angewiesen sein".into(), satz: "Wir sind dringend ___ eure Hilfe ___.".into(), antworten: vec!["auf | angewiesen".into()], hinweis: String::new() }, "").is_ok());
        assert!(save_vocab(&conn, VocabReq { id: None, en: "to depend on".into(), de: "auf etwas angewiesen sein".into(), satz: "Wir sind dringend ___ eure Hilfe ___.".into(), antworten: vec!["auf angewiesen".into()], hinweis: String::new() }, "").is_err());

        // Re-saving an archived duplicate unarchives it; editing to a duplicate `de` fails with 400.
        let (id1, new1) = save_vocab(&conn, VocabReq { id: None, en: "to depend on".into(), de: "angewiesen sein".into(), satz: "Wir sind darauf ___.".into(), antworten: vec!["angewiesen".into()], hinweis: String::new() }, "").ok().unwrap();
        assert!(new1);
        db::vocab_set_archived(&conn, id1, true, now).unwrap();
        let (id1_again, revived) = save_vocab(&conn, VocabReq { id: None, en: "to depend on".into(), de: "angewiesen sein".into(), satz: "Wir sind darauf ___.".into(), antworten: vec!["angewiesen".into()], hinweis: String::new() }, "").ok().unwrap();
        assert!(id1_again == id1 && revived && !db::vocab_get(&conn, id1).unwrap().unwrap().archived);
        let (id2, _) = save_vocab(&conn, VocabReq { id: None, en: "in general".into(), de: "im Allgemeinen".into(), satz: "___ stimmt das.".into(), antworten: vec!["Im Allgemeinen".into()], hinweis: String::new() }, "").ok().unwrap();
        assert!(save_vocab(&conn, VocabReq { id: Some(id2), en: "in general".into(), de: "angewiesen sein".into(), satz: "___ stimmt das.".into(), antworten: vec!["Im Allgemeinen".into()], hinweis: String::new() }, "").is_err());

        // Grammar-rule labels are filtered out of writing Redemittel.
        assert!(is_grammar_rule_label("trotz + Genitiv") && is_grammar_rule_label("Vorfeld: Verb auf Pos 2") && is_grammar_rule_label("ich gehe → gehe ich"));
        assert!(!is_grammar_rule_label("eine Rolle spielen") && !is_grammar_rule_label("auf etwas angewiesen sein"));
    }
}
