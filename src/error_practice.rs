//! Targeted error practice and error history: curates high-value free-production errors and
//! idiomatic upgrades from the last 14 days into one-and-done German exercises without FSRS.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use anyhow::{Result, bail};
use axum::Json;
use axum::extract::{Path, Query, State};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiResult, bad_request, not_found};
use crate::bank::{self, Exercise, Verdict};
use crate::curriculum::Curriculum;
use crate::db::FREE_KINDS_SQL;
use crate::prompts::{self, DrillFeedback, ErrorCuration, ErrorFocus};
use crate::{Shared, ai, db, util};

/// Rolling 14-day window; older targets expire automatically.
pub const WINDOW_SECS: i64 = 14 * 86_400;
/// Fallback lookback for on-demand Extra-Runde when no targets were cleared in the last 14 days.
const EXTRA_FALLBACK_WINDOW_SECS: i64 = 30 * 86_400;
/// Default number of exercises in one Extra-Runde session (used to avoid prefetching past the end).
const EXTRA_ROUND_SIZE: usize = 5;
/// Max deduplicated candidates sent to one curation call.
const MAX_CANDIDATES: usize = 100;
/// Max sequential curation batches per run when more than `MAX_CANDIDATES` queue up.
const MAX_BATCHES_PER_RUN: usize = 3;
const INFLIGHT_CURATE: &str = "error_curate";

/// Batched background curation thresholds (for startup / mid-session callers): >=6 new candidates immediately,
/// else after 20 min idle (30 min retry backoff). Finished-task boundaries bypass batching via `spawn_curate_now`.
const BG_MIN_BATCH: usize = 6;
const BG_IDLE_SECS: i64 = 20 * 60;
const BG_ERROR_COOLDOWN: i64 = 30 * 60;
static LAST_BG_ERROR: AtomicI64 = AtomicI64::new(0);

/// Mechanical/non-transferable tags excluded from curation.
const EXCLUDED_TAGS_SQL: &str = "('rechtschreibung', 'gross-klein', 'kommasetzung', 'bedeutung')";

const WORD_ORDER_TAGS: [&str; 6] = [
    "v2-vorfeld",
    "verbletzt",
    "satzklammer",
    "mittelfeld",
    "negation-position",
    "verbalkomplex-nebensatz",
];
const TRANSFORM_TAGS: [&str; 8] = [
    "passiv-grundformen",
    "passiv-perfekt",
    "passiv-modalverb",
    "passiv-modal-vergangenheit",
    "indirekte-fragen",
    "nominalisierung",
    "nominal-temporal",
    "nominal-kausal",
];

/// Batched response shape for `prompts::error_practice_generate_batch`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawBatchItem {
    id: i64,
    #[serde(flatten)]
    exercise: RawExercise,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawBatchResponse {
    exercises: Vec<RawBatchItem>,
}

/// Lenient parser for AI-generated exercises (ignores unexpected fields).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct RawExercise {
    #[serde(rename = "type")]
    kind: String,
    instruction: String,
    text: String,
    answers: Vec<Vec<String>>,
    prefix: String,
    suffix: String,
    tiles: Vec<String>,
    solutions: Vec<String>,
    wrong: Option<String>,
    correct: Vec<String>,
    task: String,
    source: String,
    explanation: String,
}

impl RawExercise {
    fn into_bank(self, target_id: i64, item: &str) -> Exercise {
        self.into_exercise(format!("ep-{target_id}"), item)
    }

    pub(crate) fn into_exercise(self, id: String, item: &str) -> Exercise {
        let mut ex = Exercise {
            id,
            item: item.to_string(),
            kind: self.kind.trim().to_string(),
            instruction: self.instruction.trim().to_string(),
            text: self.text.trim().to_string(),
            answers: self
                .answers
                .into_iter()
                .map(|g| g.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
                .collect(),
            options: Vec::new(),
            answer: String::new(),
            prefix: self.prefix.trim().to_string(),
            suffix: self.suffix.trim().to_string(),
            tiles: self.tiles.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            solutions: self.solutions.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            wrong: self.wrong.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            correct: self.correct.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            task: self.task.trim().to_string(),
            source: self.source.trim().to_string(),
            explanation: self.explanation.trim().to_string(),
        };
        if ex.kind == "umformen" && ex.task.is_empty() && !ex.instruction.is_empty() {
            ex.task = ex.instruction.clone();
        }
        ex
    }
}

#[derive(Debug, Clone)]
pub struct ErrorTarget {
    pub id: i64,
    pub kind: String,
    pub category: String,
    pub tag: String,
    pub focus: String,
    pub wrong: String,
    pub right: String,
    pub explanation: String,
    pub source_created_at: i64,
    pub exercise: Option<String>,
    pub previous_prompts: Vec<String>,
    pub attempts: i64,
    pub hits: i64,
}

impl ErrorTarget {
    fn as_focus(&self) -> ErrorFocus<'_> {
        ErrorFocus {
            kind: &self.kind,
            category: &self.category,
            focus: &self.focus,
            wrong: &self.wrong,
            right: &self.right,
            explanation: &self.explanation,
        }
    }
}

const TARGET_COLS: &str = "id, kind, category, tag, focus, wrong, right, explanation, source_created_at, exercise, previous_prompts, attempts, hits";

fn target_from_row(r: &rusqlite::Row) -> rusqlite::Result<ErrorTarget> {
    let prev: String = r.get(10)?;
    Ok(ErrorTarget {
        id: r.get(0)?,
        kind: r.get(1)?,
        category: r.get(2)?,
        tag: r.get(3)?,
        focus: r.get(4)?,
        wrong: r.get(5)?,
        right: r.get(6)?,
        explanation: r.get(7)?,
        source_created_at: r.get(8)?,
        exercise: r.get(9)?,
        previous_prompts: serde_json::from_str(&prev).unwrap_or_default(),
        attempts: r.get(11)?,
        hits: r.get(12)?,
    })
}

/// Maps a target to its display category (curriculum category, "Wortwahl", or "Idiomatischer").
fn category_for(cur: &Curriculum, kind: &str, tag: &str) -> String {
    if kind == "improvement" {
        return "Idiomatischer".into();
    }
    if let Some(item) = cur.get(tag) {
        return item.category.clone();
    }
    if tag == "wortwahl" {
        return "Wortwahl".into();
    }
    "Sonstiges".into()
}

/// Passed when target and meaning are right with no substantive errors.
pub(crate) fn is_passed(fb: &DrillFeedback) -> bool {
    fb.target == "correct"
        && fb.meaning_ok != Some(false)
        && !fb.errors.iter().any(|e| !crate::curriculum::is_mechanical_tag(&e.tag))
}

/// Picks a fast local-graded exercise type for a grammar topic (used by Üben miss follow-ups).
pub(crate) fn pick_type_for_tag(tag: &str) -> &'static str {
    let choices: &[&str] = if WORD_ORDER_TAGS.contains(&tag) {
        &["satzbau", "satzbau", "fehler"]
    } else if TRANSFORM_TAGS.contains(&tag) {
        &["luecke", "luecke", "umformen"]
    } else {
        &["luecke", "luecke", "fehler"]
    };
    util::pick(choices)
}

/// Picks a German exercise type (`luecke`, `fehler`, `satzbau`, `umformen`) for the target.
fn pick_exercise_type(t: &ErrorTarget) -> &'static str {
    let choices: &[&str] = if WORD_ORDER_TAGS.contains(&t.tag.as_str()) {
        &["satzbau", "satzbau", "umformen"]
    } else if TRANSFORM_TAGS.contains(&t.tag.as_str()) {
        &["umformen", "luecke"]
    } else if t.kind == "improvement" {
        let lower = format!("{} {}", t.focus, t.explanation).to_lowercase();
        if ["pronomen", "mittelfeld", "stellung", "reihenfolge", "position"].iter().any(|k| lower.contains(k)) {
            &["satzbau", "fehler"]
        } else {
            &["fehler", "luecke"]
        }
    } else if t.tag == "wortwahl" {
        &["fehler", "luecke"]
    } else {
        &["luecke", "luecke", "fehler"]
    };
    util::pick(choices)
}

fn long_parenthetical_cue(text: &str) -> Option<String> {
    let mut s = text;
    while let Some(i) = s.find(bank::GAP) {
        s = &s[i + bank::GAP.len()..];
        let t = s.trim_start();
        if let Some(rest) = t.strip_prefix('(')
            && let Some(end) = rest.find(')')
        {
            let cue = rest[..end].trim();
            if cue.split_whitespace().count() > 5 {
                return Some(cue.to_string());
            }
            s = &rest[end + 1..];
        }
    }
    None
}

pub(crate) fn validate_generated(ex: &Exercise, expected_type: Option<&str>) -> Result<(), String> {
    if let Some(t) = expected_type
        && ex.kind != t
    {
        return Err(format!("erwarteter Typ '{t}', erhalten '{}'", ex.kind));
    }
    if !matches!(ex.kind.as_str(), "luecke" | "fehler" | "satzbau" | "umformen") {
        return Err(format!("nicht unterstützter Typ '{}'", ex.kind));
    }
    bank::validate_shape(ex)?;
    if ex.kind == "fehler" && ex.wrong.is_none() {
        return Err("fehler-Übung braucht ein konkretes 'wrong'".into());
    }
    if ex.kind == "luecke" {
        if let Some(leaked) = bank::answer_elsewhere(&ex.text, ex.answers.iter().flat_map(|a| a.iter()), 4) {
            return Err(format!("Antwort '{leaked}' steht schon an anderer Stelle im Satz"));
        }
        if let Some(cue) = long_parenthetical_cue(&ex.text) {
            return Err(format!("Klammerhinweis '({cue})' ist zu lang – höchstens 3–5 Wörter als Grundform oder knapper Hinweis"));
        }
        if let Some(cue) = bank::choice_parenthetical_cue(&ex.text) {
            return Err(format!("Klammerhinweis '({cue})' enthält Auswahlmöglichkeiten mit '/' – keine Auswahl in einer Lücke vorgeben"));
        }
    }
    Ok(())
}

fn parse_cached_exercise(raw: &str) -> Option<Exercise> {
    let ex: Exercise = serde_json::from_str(raw).ok()?;
    validate_generated(&ex, None).ok()?;
    Some(ex)
}

pub(crate) fn exercise_snippet(ex: &Exercise) -> String {
    let s = match ex.kind.as_str() {
        "luecke" | "fehler" => ex.text.as_str(),
        "satzbau" => ex.solutions.first().map_or("", String::as_str),
        _ => ex.source.as_str(),
    };
    s.trim().chars().take(120).collect()
}

pub(crate) fn exercise_prompt_for_ai(ex: &Exercise) -> String {
    match ex.kind.as_str() {
        "luecke" | "fehler" => ex.text.clone(),
        "satzbau" => format!("{} [{}] {}", ex.prefix, ex.tiles.join(" / "), ex.suffix).trim().to_string(),
        _ => ex.source.clone(),
    }
}

/// Reconstructs the learner's response as a full German sentence for AI checking.
pub(crate) fn reconstruct_sentence(ex: &Exercise, response: &Value) -> Option<String> {
    match ex.kind.as_str() {
        "luecke" => {
            let gaps: Vec<&str> = response["gaps"].as_array()?.iter().map(|v| v.as_str().unwrap_or_default().trim()).collect();
            if gaps.is_empty() || gaps.iter().all(|g| g.is_empty()) {
                return None;
            }
            Some(bank::fill_gaps_clean(&ex.text, &gaps))
        }
        "fehler" => {
            let sel = bank::selection(&ex.text, response)?;
            let fix = response["fix"].as_str().unwrap_or_default().trim();
            if fix.is_empty() {
                return None;
            }
            let sent = bank::replace_span(&ex.text, sel, fix);
            (sent.trim() != ex.text.trim()).then_some(sent)
        }
        "umformen" => {
            let text = response["text"].as_str().unwrap_or_default().trim();
            (!text.is_empty()).then(|| text.to_string())
        }
        _ => None,
    }
}

/// Extracts the sentence from `answer` containing `needle` (preferring word boundaries).
pub(crate) fn extract_sentence(answer: &str, needle: &str) -> String {
    let answer = answer.trim();
    if answer.is_empty() {
        return String::new();
    }
    let needle = needle.trim();
    if !needle.is_empty() {
        let mut fallback: Option<String> = None;
        for para in answer.split('\n') {
            for s in crate::text::split_sentences(para.trim()) {
                if crate::text::contains_whole_phrase(&s, needle) {
                    return truncate_chars(s.trim(), 220);
                }
                if fallback.is_none() && s.contains(needle) {
                    fallback = Some(s);
                }
            }
        }
        if let Some(s) = fallback {
            return truncate_chars(s.trim(), 220);
        }
    }
    if answer.chars().count() <= 180 {
        crate::text::squash_ws(answer)
    } else {
        String::new()
    }
}

pub(crate) fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn open_targets(conn: &Connection, category: Option<&str>, now: i64) -> Result<Vec<ErrorTarget>> {
    let cutoff = now - WINDOW_SECS;
    let cat = category.filter(|c| !c.is_empty() && *c != "alle");
    let mut stmt = conn.prepare(&format!(
        "SELECT {TARGET_COLS} FROM error_targets
         WHERE cleared_at IS NULL AND dismissed_at IS NULL AND source_created_at >= ?1 AND (?2 IS NULL OR category = ?2)
         ORDER BY COALESCE(last_tried_at, 0) ASC, hits DESC, source_created_at DESC, id DESC"
    ))?;
    let rows = stmt.query_map(params![cutoff, cat], target_from_row)?.collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// Cleared (non-dismissed) targets eligible for an Extra-Runde: last 14 days, falling back to 30 days.
/// Prioritizes targets not yet practiced today, then higher recurrence/attempts and least recently practiced.
fn cleared_targets(conn: &Connection, category: Option<&str>, now: i64) -> Result<Vec<ErrorTarget>> {
    let cat = category.filter(|c| !c.is_empty() && *c != "alle");
    let today = util::day_bounds(now).0;
    let mut stmt = conn.prepare(&format!(
        "SELECT {TARGET_COLS} FROM error_targets
         WHERE cleared_at IS NOT NULL AND dismissed_at IS NULL AND cleared_at >= ?1 AND (?2 IS NULL OR category = ?2)
         ORDER BY CASE WHEN COALESCE(last_tried_at, 0) < ?3 THEN 0 ELSE 1 END ASC,
                  hits DESC, attempts DESC, COALESCE(last_tried_at, 0) ASC, cleared_at ASC, id DESC"
    ))?;
    let recent: Vec<ErrorTarget> = stmt
        .query_map(params![now - WINDOW_SECS, cat, today], target_from_row)?
        .collect::<rusqlite::Result<_>>()?;
    if !recent.is_empty() {
        return Ok(recent);
    }
    Ok(stmt
        .query_map(params![now - EXTRA_FALLBACK_WINDOW_SECS, cat, today], target_from_row)?
        .collect::<rusqlite::Result<_>>()?)
}

fn count_extra_available(conn: &Connection, category: Option<&str>, now: i64) -> Result<usize> {
    let cat = category.filter(|c| !c.is_empty() && *c != "alle");
    let count_since = |cutoff: i64| -> rusqlite::Result<usize> {
        conn.query_row(
            "SELECT COUNT(*) FROM error_targets
             WHERE cleared_at IS NOT NULL AND dismissed_at IS NULL AND cleared_at >= ?1 AND (?2 IS NULL OR category = ?2)",
            params![cutoff, cat],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n.max(0) as usize)
    };
    let recent = count_since(now - WINDOW_SECS)?;
    Ok(if recent > 0 { recent } else { count_since(now - EXTRA_FALLBACK_WINDOW_SECS)? })
}

/// Total open targeted-practice items in the rolling 14-day window (for Start / stats).
pub fn count_open_all(conn: &Connection, now: i64) -> Result<usize> {
    count_open_targets(conn, None, now)
}

fn count_open_targets(conn: &Connection, category: Option<&str>, now: i64) -> Result<usize> {
    let cutoff = now - WINDOW_SECS;
    let cat = category.filter(|c| !c.is_empty() && *c != "alle");
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM error_targets
         WHERE cleared_at IS NULL AND dismissed_at IS NULL AND source_created_at >= ?1 AND (?2 IS NULL OR category = ?2)",
        params![cutoff, cat],
        |r| r.get(0),
    )?;
    Ok(n as usize)
}

fn count_open_by_category(conn: &Connection, now: i64) -> Result<HashMap<String, usize>> {
    let cutoff = now - WINDOW_SECS;
    let mut stmt = conn.prepare(
        "SELECT category, COUNT(*) FROM error_targets
         WHERE cleared_at IS NULL AND dismissed_at IS NULL AND source_created_at >= ?1
         GROUP BY category",
    )?;
    let mut out = HashMap::new();
    for row in stmt.query_map([cutoff], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
        let (cat, n) = row?;
        out.insert(cat, n as usize);
    }
    Ok(out)
}

fn get_target(conn: &Connection, id: i64) -> Result<Option<ErrorTarget>> {
    Ok(conn
        .query_row(&format!("SELECT {TARGET_COLS} FROM error_targets WHERE id = ?1"), [id], target_from_row)
        .optional()?)
}

#[derive(Debug, Clone)]
struct Candidate {
    key: String,
    kind: String,
    source_id: i64,
    tag: String,
    category: String,
    wrong: String,
    right: String,
    explanation: String,
    created_at: i64,
}

struct CandidateBatch {
    /// Deduplicated candidates for AI curation (capped at `MAX_CANDIDATES` per call).
    items: Vec<Candidate>,
    /// Raw `(kind, source_id)` pairs to mark processed after curation.
    raw_ids: Vec<(String, i64)>,
    /// True when more than `MAX_CANDIDATES` distinct candidates remain uncurated.
    truncated: bool,
}

fn uncurated_errors_sql(select: &str, order: &str) -> String {
    format!(
        "SELECT {select} FROM errors e JOIN attempts a ON a.id = e.attempt_id
         WHERE e.created_at >= ?1 AND a.kind IN {FREE_KINDS_SQL}
           AND COALESCE(json_extract(a.feedback, '$.local'), 0) = 0 AND e.tag NOT IN {EXCLUDED_TAGS_SQL}
           AND NOT EXISTS (SELECT 1 FROM error_curation_log l WHERE l.kind = 'error' AND l.source_id = e.id) {order}"
    )
}

fn uncurated_improvements_sql(select: &str, order: &str) -> String {
    format!(
        "SELECT {select} FROM improvements i JOIN attempts a ON a.id = i.attempt_id
         WHERE i.created_at >= ?1 AND a.kind IN {FREE_KINDS_SQL}
           AND COALESCE(json_extract(a.feedback, '$.local'), 0) = 0
           AND NOT EXISTS (SELECT 1 FROM error_curation_log l WHERE l.kind = 'improvement' AND l.source_id = i.id) {order}"
    )
}

/// Collects uncurated free-production errors and idiomatic upgrades (including back-translation comparisons)
/// from the last 14 days.
fn collect_uncurated(conn: &Connection, cur: &Curriculum, now: i64) -> Result<CandidateBatch> {
    let cutoff = now - WINDOW_SECS;

    let mut raw: Vec<Candidate> = Vec::new();
    let mut err_stmt = conn.prepare(&uncurated_errors_sql(
        "e.id, e.tag, e.wrong, e.correct, e.explanation, e.created_at",
        "ORDER BY e.created_at DESC, e.id DESC",
    ))?;
    for row in err_stmt.query_map([cutoff], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
        ))
    })? {
        let (id, tag, wrong, right, explanation, created_at) = row?;
        let category = category_for(cur, "error", &tag);
        raw.push(Candidate {
            key: format!("E{id}"),
            kind: "error".into(),
            source_id: id,
            tag,
            category,
            wrong,
            right,
            explanation,
            created_at,
        });
    }

    let mut imp_stmt = conn.prepare(&uncurated_improvements_sql(
        "i.id, i.original, i.better, i.why, i.created_at",
        "ORDER BY i.created_at DESC, i.id DESC",
    ))?;
    for row in imp_stmt.query_map([cutoff], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
        ))
    })? {
        let (id, original, better, why, created_at) = row?;
        raw.push(Candidate {
            key: format!("I{id}"),
            kind: "improvement".into(),
            source_id: id,
            tag: "idiomatisch".into(),
            category: "Idiomatischer".into(),
            wrong: original,
            right: better,
            explanation: why,
            created_at,
        });
    }

    raw.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.source_id.cmp(&a.source_id)));

    let mut seen: HashSet<(String, String, String, String)> = HashSet::new();
    let mut items = Vec::new();
    let mut raw_ids = Vec::new();
    let mut truncated = false;

    for c in raw {
        let dedup = (c.kind.clone(), c.tag.clone(), c.wrong.trim().to_lowercase(), c.right.trim().to_lowercase());
        if seen.contains(&dedup) {
            raw_ids.push((c.kind, c.source_id));
            continue;
        }
        if items.len() >= MAX_CANDIDATES {
            truncated = true;
            continue;
        }
        seen.insert(dedup);
        raw_ids.push((c.kind.clone(), c.source_id));
        items.push(c);
    }

    Ok(CandidateBatch { items, raw_ids, truncated })
}

fn target_json(cur: &Curriculum, t: &ErrorTarget) -> Value {
    json!({
        "id": t.id,
        "kind": t.kind,
        "category": t.category,
        "tag": t.tag,
        "tag_title": cur.tag_title(&t.tag),
        "focus": t.focus,
        "wrong": t.wrong,
        "right": t.right,
        "explanation": t.explanation,
        "attempts": t.attempts,
        "hits": t.hits,
        "source_created_at": t.source_created_at,
    })
}

/// Lightweight count of uncurated free-production errors and improvements in the 14-day window.
fn count_uncurated(conn: &Connection, now: i64) -> Result<usize> {
    let cutoff = now - WINDOW_SECS;
    let err_n: i64 = conn.query_row(&uncurated_errors_sql("COUNT(*)", ""), [cutoff], |r| r.get(0))?;
    let imp_n: i64 = conn.query_row(&uncurated_improvements_sql("COUNT(*)", ""), [cutoff], |r| r.get(0))?;
    Ok((err_n + imp_n).max(0) as usize)
}

fn curation_ready_by_batch(conn: &Connection, uncurated: usize, now: i64, immediate: bool) -> bool {
    if uncurated == 0 {
        return false;
    }
    if immediate || uncurated >= BG_MIN_BATCH {
        return true;
    }
    let last: i64 = conn.query_row("SELECT COALESCE(MAX(curated_at), 0) FROM error_curation_log", [], |r| r.get(0)).unwrap_or(0);
    now - last >= BG_IDLE_SECS
}

fn try_start_bg_curate(st: &Shared, now: i64) {
    if now - LAST_BG_ERROR.load(Ordering::Relaxed) >= BG_ERROR_COOLDOWN
        && let Ok(guard) = st.try_inflight(INFLIGHT_CURATE)
    {
        spawn_curate_task(st.clone(), guard);
    }
}

fn build_overview(st: &Shared, now: i64, spawn_bg: bool) -> Result<Value> {
    let (open, cleared_14d, extra_available, uncurated, should_curate, ai_ready) = {
        let db = st.db();
        let cutoff = now - WINDOW_SECS;
        let open = open_targets(&db, None, now)?;
        let cleared_14d: i64 = db.query_row(
            "SELECT COUNT(*) FROM error_targets WHERE cleared_at IS NOT NULL AND cleared_at >= ?1",
            [cutoff],
            |r| r.get(0),
        )?;
        let extra_available = count_extra_available(&db, None, now)?;
        let uncurated = count_uncurated(&db, now)?;
        let settings = db::get_settings(&db)?;
        let ai_ready = ai::ready_with(&db, &st.llm, &settings, now).unwrap_or(false);
        let should_curate = spawn_bg && ai_ready && curation_ready_by_batch(&db, uncurated, now, false);
        (open, cleared_14d, extra_available, uncurated, should_curate, ai_ready)
    };

    if should_curate {
        try_start_bg_curate(st, now);
    }
    // Warm up to 4 uncached open targets in one batched AI call so clicking "Üben" avoids cold waits.
    if spawn_bg && ai_ready {
        let to_warm: Vec<ErrorTarget> = open
            .iter()
            .filter(|t| t.exercise.as_deref().and_then(parse_cached_exercise).is_none())
            .take(4)
            .cloned()
            .collect();
        if !to_warm.is_empty() {
            spawn_prefetch_batch(st.clone(), to_warm, false);
        }
    }

    let mut grouped: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for t in &open {
        grouped.entry(t.category.clone()).or_default().push(target_json(&st.cur, t));
    }
    let mut categories: Vec<Value> = grouped
        .into_iter()
        .map(|(name, items)| json!({ "name": name, "count": items.len(), "items": items }))
        .collect();
    categories.sort_by(|a, b| {
        b["count"]
            .as_u64()
            .cmp(&a["count"].as_u64())
            .then_with(|| a["name"].as_str().cmp(&b["name"].as_str()))
    });

    Ok(json!({
        "total_open": open.len(),
        "cleared_14d": cleared_14d,
        "extra_available": extra_available,
        "uncurated": uncurated,
        "curating": st.is_inflight(INFLIGHT_CURATE),
        "ai_ready": ai_ready,
        "categories": categories,
    }))
}

fn format_local_ts(ts: i64) -> String {
    use chrono::{Local, TimeZone};
    Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| ts.to_string())
}

fn parse_target_id(raw: &str) -> Option<i64> {
    let s = raw.trim();
    let num = s.strip_prefix('T').or_else(|| s.strip_prefix('t')).unwrap_or(s);
    num.trim().parse().ok()
}

fn apply_curation(conn: &Connection, batch: &CandidateBatch, picks: ErrorCuration, now: i64) -> Result<usize> {
    let total_returned = picks.picks.len() + picks.reinforce.len();
    db::with_tx(conn, || {
        let by_key: HashMap<String, &Candidate> = batch.items.iter().map(|c| (c.key.to_ascii_uppercase(), c)).collect();
        let mut used_keys: HashSet<String> = HashSet::new();
        let mut linked_targets: HashMap<(String, i64), i64> = HashMap::new();
        let mut applied = 0usize;

        for r in picks.reinforce {
            let key = r.id.trim().to_ascii_uppercase();
            let Some(c) = by_key.get(&key) else {
                continue;
            };
            if used_keys.contains(&key) {
                continue;
            }
            let Some(target_id) = parse_target_id(&r.target) else {
                continue;
            };
            let updated = conn.execute(
                "UPDATE error_targets
                 SET hits = hits + 1, source_created_at = MAX(source_created_at, ?2)
                 WHERE id = ?1 AND cleared_at IS NULL AND dismissed_at IS NULL",
                params![target_id, c.created_at],
            )?;
            if updated > 0 {
                used_keys.insert(key);
                linked_targets.insert((c.kind.clone(), c.source_id), target_id);
                applied += 1;
            }
        }

        for pick in picks.picks {
            let key = pick.id.trim().to_ascii_uppercase();
            if !used_keys.insert(key.clone()) {
                continue;
            }
            let Some(c) = by_key.get(&key) else {
                continue;
            };
            // This mistake became a phrase card while the curation was running.
            if crate::phrases::has_card(conn, &c.kind, c.source_id)? {
                applied += 1;
                continue;
            }
            let focus = {
                let f = pick.focus.trim();
                if f.is_empty() {
                    if c.wrong.is_empty() { c.right.clone() } else { format!("{} → {}", c.wrong, c.right) }
                } else {
                    f.to_string()
                }
            };
            conn.execute(
                "INSERT INTO error_targets
                    (kind, category, tag, focus, wrong, right, explanation, source_kind, source_id, source_created_at, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![c.kind, c.category, c.tag, focus, c.wrong, c.right, c.explanation, c.kind, c.source_id, c.created_at, now],
            )?;
            linked_targets.insert((c.kind.clone(), c.source_id), conn.last_insert_rowid());
            applied += 1;
        }

        if total_returned > 0 && applied == 0 {
            bail!("Kuratierungsantwort enthielt keine gültigen Kandidaten-IDs");
        }

        for (kind, source_id) in &batch.raw_ids {
            let target_id = linked_targets.get(&(kind.clone(), *source_id)).copied();
            conn.execute(
                "INSERT INTO error_curation_log (kind, source_id, curated_at, target_id) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(kind, source_id) DO UPDATE SET curated_at = excluded.curated_at, target_id = COALESCE(excluded.target_id, target_id)",
                params![kind, source_id, now, target_id],
            )?;
        }
        Ok(applied)
    })
}

async fn run_curation_locked(st: &Shared) -> Result<usize> {
    let mut total = 0usize;
    for _ in 0..MAX_BATCHES_PER_RUN {
        let now = util::now();
        let cutoff = now - WINDOW_SECS;
        let (batch, open_lines, cleared_lines, dismissed_lines) = {
            let db = st.db();
            let batch = collect_uncurated(&db, &st.cur, now)?;
            if batch.items.is_empty() {
                break;
            }
            let min_cand_ts = batch.items.iter().map(|c| c.created_at).min().unwrap_or(now);
            // A target cleared strictly before every candidate in this batch can never suppress any of them.
            let cleared_cutoff = cutoff.max(min_cand_ts);
            let open = open_targets(&db, None, now)?;
            let open_lines: Vec<String> = open.iter().take(150).map(|t| format!("T{} | [{}] {}", t.id, t.tag, t.focus)).collect();
            let mut cl_stmt = db.prepare(
                "SELECT tag, focus, cleared_at FROM error_targets
                 WHERE cleared_at IS NOT NULL AND cleared_at >= ?1
                 ORDER BY cleared_at DESC LIMIT 80",
            )?;
            let cleared_lines: Vec<String> = cl_stmt
                .query_map([cleared_cutoff], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .map(|(tag, focus, ts)| format!("cleared {} | [{tag}] {focus}", format_local_ts(ts)))
                .collect();
            let mut dis_stmt = db.prepare(
                "SELECT tag, focus FROM error_targets
                 WHERE dismissed_at IS NOT NULL AND dismissed_at >= ?1
                 ORDER BY dismissed_at DESC LIMIT 60",
            )?;
            let dismissed_lines: Vec<String> = dis_stmt
                .query_map([cutoff], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .map(|(tag, focus)| format!("[{tag}] {focus}"))
                .collect();
            (batch, open_lines.join("\n"), cleared_lines.join("\n"), dismissed_lines.join("\n"))
        };
        let truncated = batch.truncated;
        let cand_lines: Vec<String> = batch
            .items
            .iter()
            .map(|c| {
                format!(
                    "{} | {} | {} | {} | {} → {} | {}",
                    c.key,
                    format_local_ts(c.created_at),
                    c.category,
                    c.tag,
                    if c.wrong.is_empty() { "(fehlt)" } else { &c.wrong },
                    c.right,
                    truncate_chars(&c.explanation, 120)
                )
            })
            .collect();
        let (system, user) = prompts::error_curate(&cand_lines.join("\n"), &open_lines, &cleared_lines, &dismissed_lines);
        let picks: ErrorCuration = ai::ask_fast_timeout(st, &system, &user, 0.2, Duration::from_secs(90)).await?;
        total += apply_curation(&st.db(), &batch, picks, now)?;
        if !truncated {
            break;
        }
    }
    Ok(total)
}

fn spawn_curate_task(st: Shared, guard: crate::InflightGuard) {
    tokio::spawn(async move {
        let _guard = guard;
        if let Err(e) = run_curation_locked(&st).await {
            LAST_BG_ERROR.store(util::now(), Ordering::Relaxed);
            eprintln!("error_practice bg curate: {e:#}");
        }
    });
}

fn spawn_curate_bg(st: Shared, immediate: bool) {
    let now = util::now();
    if st.is_inflight(INFLIGHT_CURATE) || now - LAST_BG_ERROR.load(Ordering::Relaxed) < BG_ERROR_COOLDOWN {
        return;
    }
    let should_run = (|| -> Result<bool> {
        let db = st.db();
        let settings = db::get_settings(&db)?;
        if !ai::ready_with(&db, &st.llm, &settings, now)? {
            return Ok(false);
        }
        let uncurated = count_uncurated(&db, now)?;
        Ok(curation_ready_by_batch(&db, uncurated, now, immediate))
    })()
    .unwrap_or(false);
    if should_run {
        try_start_bg_curate(&st, now);
    }
}

/// Triggers background curation once enough candidates accumulate or after idle time.
pub fn maybe_spawn_curate(st: Shared) {
    crate::phrases::maybe_spawn(&st);
    spawn_curate_bg(st, false);
}

/// Triggers background curation immediately at a finished-task boundary if any uncurated items exist.
pub fn spawn_curate_now(st: Shared) {
    crate::phrases::maybe_spawn(&st);
    spawn_curate_bg(st, true);
}

async fn generate_exercise(st: &Shared, t: &ErrorTarget) -> Result<Exercise> {
    let ex_type = pick_exercise_type(t);
    let item = st.cur.get(&t.tag);
    let focus = t.as_focus();
    let mut retry_note: Option<String> = None;
    for _ in 0..2 {
        let (system, user) = prompts::error_practice_generate(&focus, item, ex_type, &t.previous_prompts, retry_note.as_deref());
        let raw: RawExercise = ai::ask(st, &system, &user, 0.7).await?;
        let ex = raw.into_bank(t.id, &t.tag);
        match validate_generated(&ex, Some(ex_type)) {
            Ok(()) => return Ok(ex),
            Err(err) => retry_note = Some(err),
        }
    }
    bail!("Konnte keine gültige Übung erzeugen ({})", retry_note.unwrap_or_default())
}

fn cached_exercise(conn: &Connection, target_id: i64) -> Result<Option<Exercise>> {
    Ok(get_target(conn, target_id)?.and_then(|x| x.exercise).and_then(|raw| parse_cached_exercise(&raw)))
}

fn cache_exercise_sql(allow_cleared: bool) -> &'static str {
    if allow_cleared {
        "UPDATE error_targets SET exercise = ?2 WHERE id = ?1 AND dismissed_at IS NULL"
    } else {
        "UPDATE error_targets SET exercise = ?2 WHERE id = ?1 AND cleared_at IS NULL AND dismissed_at IS NULL"
    }
}

/// Returns the cached exercise for a target or generates one (deduplicated with prefetch).
async fn exercise_for(st: &Shared, t: &ErrorTarget, allow_cleared: bool) -> Result<Exercise> {
    let tid = t.id;
    let target = t.clone();
    st.cached_or_spawn(
        format!("ep:{tid}"),
        Duration::from_secs(50),
        "Die Aufgabe dauert ungewöhnlich lange – bitte nochmal versuchen.",
        move |conn| cached_exercise(conn, tid),
        move |st_bg| async move {
            let ex = generate_exercise(&st_bg, &target).await?;
            st_bg.db().execute(cache_exercise_sql(allow_cleared), params![target.id, serde_json::to_string(&ex)?])?;
            Ok(ex)
        },
    )
    .await
}

/// Generates up to 4 exercises in one LLM call for background prefetch; invalid entries are skipped
/// (cold `exercise_for` retries single-target if the learner reaches them).
async fn generate_exercises_batch(st: &Shared, targets: &[ErrorTarget]) -> Result<Vec<(i64, Exercise)>> {
    if targets.is_empty() {
        return Ok(Vec::new());
    }
    if targets.len() == 1 {
        let ex = generate_exercise(st, &targets[0]).await?;
        return Ok(vec![(targets[0].id, ex)]);
    }
    let types: Vec<&'static str> = targets.iter().map(pick_exercise_type).collect();
    let specs: Vec<prompts::BatchErrorSpec<'_>> = targets
        .iter()
        .zip(&types)
        .map(|(t, &ex_type)| prompts::BatchErrorSpec {
            id: t.id,
            target: t.as_focus(),
            item: st.cur.get(&t.tag),
            ex_type,
            avoid: &t.previous_prompts,
        })
        .collect();
    let (system, user) = prompts::error_practice_generate_batch(&specs);
    let resp: RawBatchResponse = ai::ask_timeout(st, &system, &user, 0.7, Duration::from_secs(75)).await?;
    let by_id: HashMap<i64, (&ErrorTarget, &str)> = targets.iter().zip(types).map(|(t, ty)| (t.id, (t, ty))).collect();
    let mut seen = HashSet::new();
    let mut valid = Vec::new();
    for item in resp.exercises {
        if !seen.insert(item.id) {
            continue;
        }
        let Some(&(t, expected_type)) = by_id.get(&item.id) else {
            continue;
        };
        let ex = item.exercise.into_bank(t.id, &t.tag);
        match validate_generated(&ex, Some(expected_type)) {
            Ok(()) => valid.push((t.id, ex)),
            Err(err) => eprintln!("error_practice batch item {} skipped: {err}", t.id),
        }
    }
    Ok(valid)
}

fn spawn_prefetch_batch(st: Shared, targets: Vec<ErrorTarget>, allow_cleared: bool) {
    let mut claimed: Vec<(ErrorTarget, crate::InflightGuard)> = Vec::new();
    for t in targets {
        if claimed.len() >= 4 {
            break;
        }
        if let Ok(guard) = st.try_inflight(format!("ep:{}", t.id)) {
            claimed.push((t, guard));
        }
    }
    if claimed.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let (targets, _guards): (Vec<_>, Vec<_>) = claimed.into_iter().unzip();
        let todo: Vec<ErrorTarget> = {
            let db = st.db();
            targets
                .into_iter()
                .filter(|t| cached_exercise(&db, t.id).ok().flatten().is_none())
                .collect()
        };
        if todo.is_empty() {
            return;
        }
        match generate_exercises_batch(&st, &todo).await {
            Ok(generated) => {
                let db = st.db();
                let sql = cache_exercise_sql(allow_cleared);
                for (id, ex) in generated {
                    if let Ok(raw) = serde_json::to_string(&ex) {
                        let _ = db.execute(sql, params![id, raw]);
                    }
                }
            }
            Err(e) => eprintln!("error_practice batch prefetch: {e:#}"),
        }
    });
}

fn needs_warm_batch(upcoming: &[ErrorTarget]) -> Vec<ErrorTarget> {
    let uncached = |t: &ErrorTarget| t.exercise.as_deref().and_then(parse_cached_exercise).is_none();
    if upcoming.iter().take(2).any(uncached) {
        upcoming.iter().filter(|t| uncached(t)).cloned().collect()
    } else {
        Vec::new()
    }
}

/// Prefetches up to 3 upcoming exercises in one batched call whenever the next 2 slots aren't already warm.
fn spawn_prefetch(st: Shared, category: Option<String>, current_id: i64) {
    tokio::spawn(async move {
        let batch = {
            let db = st.db();
            let now = util::now();
            let Ok(settings) = db::get_settings(&db) else { return };
            if !ai::ready_with(&db, &st.llm, &settings, now).unwrap_or(false) {
                return;
            }
            match open_targets(&db, category.as_deref(), now) {
                Ok(list) => {
                    let upcoming: Vec<ErrorTarget> = list.iter().filter(|t| t.id != current_id).take(3).cloned().collect();
                    if upcoming.is_empty() {
                        needs_warm_batch(&list)
                    } else {
                        needs_warm_batch(&upcoming)
                    }
                }
                Err(_) => return,
            }
        };
        if !batch.is_empty() {
            spawn_prefetch_batch(st, batch, false);
        }
    });
}

/// Prefetches up to 3 remaining unseen cleared targets during an Extra-Runde (stopping at `EXTRA_ROUND_SIZE`).
fn spawn_prefetch_extra(st: Shared, category: Option<String>, seen: HashSet<i64>) {
    let left = EXTRA_ROUND_SIZE.saturating_sub(seen.len());
    if left == 0 {
        return;
    }
    tokio::spawn(async move {
        let batch = {
            let db = st.db();
            let now = util::now();
            let Ok(settings) = db::get_settings(&db) else { return };
            if !ai::ready_with(&db, &st.llm, &settings, now).unwrap_or(false) {
                return;
            }
            match cleared_targets(&db, category.as_deref(), now) {
                Ok(list) => {
                    let upcoming: Vec<ErrorTarget> = list.into_iter().filter(|t| !seen.contains(&t.id)).take(left.min(3)).collect();
                    needs_warm_batch(&upcoming)
                }
                Err(_) => return,
            }
        };
        if !batch.is_empty() {
            spawn_prefetch_batch(st, batch, true);
        }
    });
}

pub(crate) fn public_exercise_json(ex: &Exercise) -> Value {
    let mut v = bank::public_json(ex);
    if ex.kind == "fehler" {
        v["no_error"] = json!(false);
    }
    v
}

struct AttemptOutcome<'a> {
    response: &'a Value,
    sentence: Option<&'a str>,
    graded: &'a bank::Graded,
    passed: bool,
    extra: bool,
    item_id: Option<&'a str>,
    category: Option<&'a str>,
    now: i64,
}

fn record_attempt_outcome(conn: &Connection, t: &ErrorTarget, ex: &Exercise, out: &AttemptOutcome<'_>) -> Result<i64> {
    let answer_str = out.sentence.unwrap_or(&out.graded.wrong);
    let stored = json!({
        "verdict": if out.passed { Verdict::Richtig } else { out.graded.verdict },
        "passed": out.passed,
        "solution": out.graded.solution,
        "explanation": ex.explanation,
        "ai": Value::Null,
        "_exercise": ex,
        "_response": out.response,
        "_sentence": out.sentence.unwrap_or(""),
        "_category": out.category.unwrap_or(""),
        "_extra": out.extra,
    });
    let mut prev = t.previous_prompts.clone();
    let snippet = exercise_snippet(ex);
    if !snippet.is_empty() && !prev.contains(&snippet) {
        prev.push(snippet);
        if prev.len() > 6 {
            prev.drain(..prev.len() - 6);
        }
    }
    let mark_cleared = !out.extra && out.passed;
    db::with_tx(conn, || {
        // Write directly via `insert_attempt` so error practice never logs new errors or touches FSRS.
        let attempt_id = db::insert_attempt(conn, "repair", t.id, out.item_id, answer_str, &stored, out.passed, out.now)?;
        conn.execute(
            "UPDATE error_targets
             SET attempts = attempts + 1,
                 last_tried_at = ?2,
                 cleared_at = CASE WHEN ?4 THEN ?2 ELSE cleared_at END,
                 exercise = NULL,
                 previous_prompts = ?3
             WHERE id = ?1",
            params![t.id, out.now, serde_json::to_string(&prev)?, mark_cleared],
        )?;
        Ok(attempt_id)
    })
}

fn apply_recheck_outcome(conn: &Connection, attempt: &db::Attempt, fb: &DrillFeedback, now: i64) -> Result<bool> {
    let passed = is_passed(fb);
    let is_extra = attempt.feedback["_extra"].as_bool().unwrap_or(false);
    let mut stored = attempt.feedback.clone();
    stored["passed"] = json!(passed);
    stored["verdict"] = json!(if passed { Verdict::Richtig } else { Verdict::Falsch });
    stored["ai"] = serde_json::to_value(fb)?;
    db::with_tx(conn, || {
        conn.execute("UPDATE attempts SET feedback = ?2, correct = ?3 WHERE id = ?1", params![attempt.id, stored.to_string(), passed])?;
        if !is_extra {
            if passed {
                conn.execute(
                    "UPDATE error_targets SET cleared_at = COALESCE(cleared_at, ?2), exercise = NULL WHERE id = ?1",
                    params![attempt.ref_id, now],
                )?;
            } else {
                conn.execute("UPDATE error_targets SET cleared_at = NULL, exercise = NULL WHERE id = ?1", [attempt.ref_id])?;
            }
        }
        Ok(passed)
    })
}

struct FeedbackView<'a> {
    attempt_id: i64,
    passed: bool,
    extra: bool,
    verdict: Verdict,
    note: &'a str,
    ai: Value,
    ai_answer: &'a str,
    ai_accepted: bool,
    can_recheck: bool,
    remaining: usize,
}

fn feedback_json(cur: &Curriculum, target: &ErrorTarget, ex: &Exercise, g: &bank::Graded, view: FeedbackView<'_>) -> Value {
    json!({
        "attempt_id": view.attempt_id,
        "passed": view.passed,
        "extra": view.extra,
        "verdict": view.verdict,
        "note": view.note,
        "solution": g.solution,
        "expected": g.right,
        "alternatives": g.alternatives,
        "gaps": g.gaps,
        "explanation": ex.explanation,
        "ai": view.ai,
        "ai_answer": view.ai_answer,
        "ai_accepted": view.ai_accepted,
        "can_recheck": view.can_recheck,
        "target": target_json(cur, target),
        "remaining": view.remaining,
    })
}

// ---------- handlers ----------

pub async fn overview(State(st): State<Shared>) -> ApiResult {
    Ok(Json(build_overview(&st, util::now(), true)?))
}

pub async fn curate(State(st): State<Shared>) -> ApiResult {
    match st.try_inflight(INFLIGHT_CURATE) {
        Ok(guard) => {
            let (tx, rx) = tokio::sync::oneshot::channel();
            let st_bg = st.clone();
            tokio::spawn(async move {
                let _guard = guard;
                let _ = tx.send(run_curation_locked(&st_bg).await);
            });
            rx.await.map_err(|_| anyhow::anyhow!("Kuratierung abgebrochen"))??;
        }
        Err(rx) => {
            crate::wait_inflight(rx, Duration::from_secs(90)).await;
        }
    }
    Ok(Json(build_overview(&st, util::now(), false)?))
}

#[derive(Deserialize)]
pub struct NextQuery {
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    skip: Option<i64>,
    #[serde(default)]
    extra: Option<String>,
    #[serde(default)]
    target_id: Option<i64>,
    #[serde(default)]
    seen: Option<String>,
}

fn is_truthy(raw: Option<&str>) -> bool {
    matches!(raw.map(str::trim), Some("1" | "true" | "TRUE" | "yes"))
}

fn parse_seen_ids(raw: Option<&str>) -> HashSet<i64> {
    raw.unwrap_or_default()
        .split(',')
        .filter_map(|s| s.trim().parse::<i64>().ok())
        .collect()
}

pub(crate) fn target_card_json(cur: &Curriculum, tag: &str) -> Option<Value> {
    cur.get(tag).map(|i| {
        json!({
            "id": i.id, "level": i.level, "category": i.category, "title": i.title,
            "kurz": i.kurz, "rule": i.rule, "examples": i.examples,
        })
    })
}

fn next_item_json(cur: &Curriculum, extra: bool, remaining: usize, target: &ErrorTarget, ex: &Exercise) -> Value {
    json!({
        "done": false,
        "extra": extra,
        "remaining": remaining,
        "target": target_json(cur, target),
        "card": target_card_json(cur, &target.tag),
        "exercise": public_exercise_json(ex),
    })
}

pub async fn next(State(st): State<Shared>, Query(q): Query<NextQuery>) -> ApiResult {
    let now = util::now();
    let cat = q.category.as_deref().map(str::trim).filter(|c| !c.is_empty() && *c != "alle");
    if is_truthy(q.extra.as_deref()) {
        if let Some(tid) = q.target_id {
            let (picked, open_remaining) = {
                let db = st.db();
                let target = db
                    .query_row(
                        &format!("SELECT {TARGET_COLS} FROM error_targets WHERE id = ?1 AND dismissed_at IS NULL"),
                        [tid],
                        target_from_row,
                    )
                    .optional()?
                    .ok_or_else(|| not_found("Übungspunkt"))?;
                let open_remaining = count_open_targets(&db, cat, now)?;
                (target, open_remaining)
            };
            let ex = exercise_for(&st, &picked, true).await?;
            return Ok(Json(next_item_json(&st.cur, true, open_remaining, &picked, &ex)));
        }

        let mut seen = parse_seen_ids(q.seen.as_deref());
        let available: Vec<ErrorTarget> = {
            let db = st.db();
            cleared_targets(&db, cat, now)?.into_iter().filter(|t| !seen.contains(&t.id)).collect()
        };
        if available.is_empty() {
            return Ok(Json(json!({ "done": true, "extra": true, "remaining": 0 })));
        }
        let picked = q
            .skip
            .and_then(|s| available.iter().find(|t| t.id != s))
            .unwrap_or(&available[0])
            .clone();
        let ex = exercise_for(&st, &picked, true).await?;
        seen.insert(picked.id);
        spawn_prefetch_extra(st.clone(), cat.map(str::to_string), seen);
        return Ok(Json(next_item_json(&st.cur, true, available.len(), &picked, &ex)));
    }

    let (open, extra_available) = {
        let db = st.db();
        let open = open_targets(&db, cat, now)?;
        let extra_available = if open.is_empty() { count_extra_available(&db, cat, now)? } else { 0 };
        (open, extra_available)
    };
    if open.is_empty() {
        return Ok(Json(json!({ "done": true, "extra": false, "remaining": 0, "extra_available": extra_available })));
    }
    let picked = q
        .skip
        .and_then(|s| open.iter().find(|t| t.id != s))
        .unwrap_or(&open[0])
        .clone();
    let ex = exercise_for(&st, &picked, false).await?;
    spawn_prefetch(st.clone(), cat.map(str::to_string), picked.id);

    Ok(Json(next_item_json(&st.cur, false, open.len(), &picked, &ex)))
}

#[derive(Deserialize)]
pub struct AnswerReq {
    target_id: i64,
    response: Value,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    extra: bool,
}

pub async fn answer(State(st): State<Shared>, Json(req): Json<AnswerReq>) -> ApiResult {
    let target = get_target(&st.db(), req.target_id)?.ok_or_else(|| not_found("Übungspunkt"))?;
    let ex = target
        .exercise
        .as_deref()
        .and_then(parse_cached_exercise)
        .ok_or_else(|| bad_request("Für diesen Punkt gibt es gerade keine offene Aufgabe – bitte neu laden."))?;

    let g = bank::grade(&ex, &req.response);
    let sentence = reconstruct_sentence(&ex, &req.response);
    // Targeted error practice excludes orthography/casing/punctuation tags, so pure casing/umlaut slips pass locally just like AI recheck.
    let passed = matches!(g.verdict, Verdict::Richtig | Verdict::Fast);
    let can_recheck = !passed && sentence.is_some() && matches!(ex.kind.as_str(), "luecke" | "fehler" | "umformen");

    let now = util::now();
    let item_id = st.cur.get(&target.tag).map(|i| i.id.as_str());
    let cat = req.category.as_deref().map(str::trim).filter(|c| !c.is_empty() && *c != "alle");
    let (attempt_id, remaining) = {
        let db = st.db();
        let aid = record_attempt_outcome(
            &db,
            &target,
            &ex,
            &AttemptOutcome { response: &req.response, sentence: sentence.as_deref(), graded: &g, passed, extra: req.extra, item_id, category: cat, now },
        )?;
        let remaining = count_open_targets(&db, cat, now)?;
        (aid, remaining)
    };
    if !req.extra {
        spawn_prefetch(st.clone(), cat.map(str::to_string), target.id);
    }

    Ok(Json(feedback_json(
        &st.cur,
        &target,
        &ex,
        &g,
        FeedbackView {
            attempt_id,
            passed,
            extra: req.extra,
            verdict: g.verdict,
            note: &g.note,
            ai: Value::Null,
            ai_answer: sentence.as_deref().unwrap_or(""),
            ai_accepted: false,
            can_recheck,
            remaining,
        },
    )))
}

/// Rechecks a typed error-practice answer via AI and updates target completion state.
pub async fn recheck(st: &Shared, attempt: &db::Attempt) -> ApiResult {
    let target = get_target(&st.db(), attempt.ref_id)?.ok_or_else(|| not_found("Übungspunkt"))?;
    let ex: Exercise = serde_json::from_value(attempt.feedback["_exercise"].clone())
        .map_err(|_| bad_request("Aufgabe zu diesem Versuch fehlt"))?;
    let sentence = attempt.feedback["_sentence"].as_str().unwrap_or(&attempt.answer).trim().to_string();
    if sentence.is_empty() {
        return Err(bad_request("Diese Antwort lässt sich nicht neu prüfen"));
    }
    let solution = attempt.feedback["solution"].as_str().unwrap_or_default().to_string();
    let focus = target.as_focus();
    let prompt = prompts::error_practice_grade(
        &focus,
        bank::instruction(&ex),
        &exercise_prompt_for_ai(&ex),
        &solution,
        &sentence,
        st.cur.tag_list(),
    );
    let fb: DrillFeedback = ai::grade(st, prompt, &sentence, 0.1).await?;
    let now = util::now();
    let is_extra = attempt.feedback["_extra"].as_bool().unwrap_or(false);
    let cat = attempt.feedback["_category"].as_str().filter(|c| !c.is_empty());
    let (passed, remaining) = {
        let db = st.db();
        let passed = apply_recheck_outcome(&db, attempt, &fb, now)?;
        let remaining = count_open_targets(&db, cat, now)?;
        (passed, remaining)
    };
    let g = bank::grade(&ex, &attempt.feedback["_response"]);
    let ai_accepted = passed && g.verdict != Verdict::Richtig;
    let verdict = if passed { Verdict::Richtig } else { Verdict::Falsch };
    let note = if passed { "" } else { g.note.as_str() };
    let can_recheck = !passed && matches!(ex.kind.as_str(), "luecke" | "fehler" | "umformen");
    Ok(Json(feedback_json(
        &st.cur,
        &target,
        &ex,
        &g,
        FeedbackView {
            attempt_id: attempt.id,
            passed,
            extra: is_extra,
            verdict,
            note,
            ai: serde_json::to_value(&fb)?,
            ai_answer: &sentence,
            ai_accepted,
            can_recheck,
            remaining,
        },
    )))
}

pub async fn dismiss(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    let changed = st.db().execute("UPDATE error_targets SET dismissed_at = ?2, exercise = NULL WHERE id = ?1", params![id, util::now()])?;
    if changed == 0 {
        return Err(not_found("Übungspunkt"));
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize, Default)]
pub struct ReopenReq {
    #[serde(default)]
    category: Option<String>,
}

fn reopen_target(conn: &Connection, id: i64, now: i64) -> Result<bool> {
    let Some(sc) = conn
        .query_row("SELECT source_created_at FROM error_targets WHERE id = ?1", [id], |r| r.get::<_, i64>(0))
        .optional()?
    else {
        return Ok(false);
    };
    let new_sc = if sc < now - WINDOW_SECS { now } else { sc };
    conn.execute(
        "UPDATE error_targets SET cleared_at = NULL, dismissed_at = NULL, exercise = NULL, source_created_at = ?2 WHERE id = ?1",
        params![id, new_sc],
    )?;
    Ok(true)
}

/// Explicitly reopens a cleared target back into the active 14-day queue (e.g. after missing an extra exercise).
pub async fn reopen(State(st): State<Shared>, Path(id): Path<i64>, body: Option<Json<ReopenReq>>) -> ApiResult {
    let now = util::now();
    let req = body.map(|Json(r)| r).unwrap_or_default();
    let cat = req.category.as_deref().map(str::trim).filter(|c| !c.is_empty() && *c != "alle");
    let db = st.db();
    if !reopen_target(&db, id, now)? {
        return Err(not_found("Übungspunkt"));
    }
    let remaining = count_open_targets(&db, cat, now)?;
    Ok(Json(json!({ "ok": true, "remaining": remaining })))
}

// ---------- error history & manual add ----------

#[derive(Deserialize)]
pub struct HistoryQuery {
    #[serde(default)]
    days: Option<i64>,
    #[serde(default)]
    source: Option<String>,
}

fn status_rank(s: Option<&str>) -> u8 {
    match s {
        Some("open") => 3,
        Some("cleared") => 2,
        Some("dismissed") => 1,
        _ => 0,
    }
}

/// Filterable error history with sentence context and practice status.
pub async fn history(State(st): State<Shared>, Query(q): Query<HistoryQuery>) -> ApiResult {
    let now = util::now();
    let days = match q.days.unwrap_or(7) {
        1 => 1,
        14 => 14,
        30 => 30,
        _ => 7,
    };
    let source = match q.source.as_deref() {
        Some("all") => "all",
        Some("idiomatic") => "idiomatic",
        _ => "free",
    };
    let since = util::day_offset(now, -(days - 1));
    let open_cutoff = now - WINDOW_SECS;

    struct RawRow {
        kind: &'static str,
        source_id: i64,
        attempt_kind: String,
        created_at: i64,
        tag: String,
        wrong: String,
        right: String,
        explanation: String,
        answer: String,
    }

    let (status_map, raw_rows, open_by_cat) = {
        let db = st.db();
        // Load target status per `(source_kind, source_id)` (including reinforced sources linked in `error_curation_log`).
        let target_since = since.min(open_cutoff);
        let mut status_map: HashMap<(String, i64), &'static str> = HashMap::new();
        {
            let mut st_q = db.prepare(
                "SELECT source_kind, source_id, source_created_at, cleared_at, dismissed_at
                 FROM error_targets WHERE source_created_at >= ?1
                 UNION ALL
                 SELECT l.kind, l.source_id, t.source_created_at, t.cleared_at, t.dismissed_at
                 FROM error_curation_log l JOIN error_targets t ON t.id = l.target_id
                 WHERE t.source_created_at >= ?1",
            )?;
            for row in st_q.query_map([target_since], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                ))
            })? {
                let (sk, sid, sc, cl, dis) = row?;
                let st_val = if cl.is_some() {
                    "cleared"
                } else if dis.is_some() {
                    "dismissed"
                } else if sc >= open_cutoff {
                    "open"
                } else {
                    continue;
                };
                let entry = status_map.entry((sk, sid)).or_insert(st_val);
                if status_rank(Some(st_val)) > status_rank(Some(*entry)) {
                    *entry = st_val;
                }
            }
        }

        let mut raw_rows: Vec<RawRow> = Vec::new();
        if source != "idiomatic" {
            let kind_filter = if source == "free" {
                format!("AND a.kind IN {FREE_KINDS_SQL} AND COALESCE(json_extract(a.feedback, '$.local'), 0) = 0")
            } else {
                String::new()
            };
            let mut stmt = db.prepare(&format!(
                "SELECT e.id, e.tag, e.wrong, e.correct, e.explanation, e.created_at, a.kind, a.answer
                 FROM errors e JOIN attempts a ON a.id = e.attempt_id
                 WHERE e.created_at >= ?1 AND e.tag <> 'rechtschreibung' {kind_filter}
                 ORDER BY e.created_at DESC, e.id DESC"
            ))?;
            for row in stmt.query_map([since], |r| {
                Ok(RawRow {
                    kind: "error",
                    source_id: r.get(0)?,
                    tag: r.get(1)?,
                    wrong: r.get(2)?,
                    right: r.get(3)?,
                    explanation: r.get(4)?,
                    created_at: r.get(5)?,
                    attempt_kind: r.get(6)?,
                    answer: r.get(7)?,
                })
            })? {
                raw_rows.push(row?);
            }
        }

        {
            let kind_filter = if source == "all" {
                String::new()
            } else {
                format!("AND a.kind IN {FREE_KINDS_SQL} AND COALESCE(json_extract(a.feedback, '$.local'), 0) = 0")
            };
            let mut stmt = db.prepare(&format!(
                "SELECT i.id, i.original, i.better, i.why, i.created_at, a.kind, a.answer
                 FROM improvements i JOIN attempts a ON a.id = i.attempt_id
                 WHERE i.created_at >= ?1 {kind_filter}
                 ORDER BY i.created_at DESC, i.id DESC"
            ))?;
            for row in stmt.query_map([since], |r| {
                Ok(RawRow {
                    kind: "improvement",
                    source_id: r.get(0)?,
                    tag: "idiomatisch".into(),
                    wrong: r.get(1)?,
                    right: r.get(2)?,
                    explanation: r.get(3)?,
                    created_at: r.get(4)?,
                    attempt_kind: r.get(5)?,
                    answer: r.get(6)?,
                })
            })? {
                raw_rows.push(row?);
            }
        }

        let open_by_cat = count_open_by_category(&db, now)?;
        (status_map, raw_rows, open_by_cat)
    };

    let mut raw = raw_rows;
    raw.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.source_id.cmp(&a.source_id)));

    // Deduplicate identical entries, keeping the newest timestamp/context and total count.
    let mut index: HashMap<(String, String, String, String), usize> = HashMap::new();
    let mut items: Vec<Value> = Vec::new();
    let mut counts: Vec<i64> = Vec::new();
    let mut statuses: Vec<Option<&'static str>> = Vec::new();

    for e in raw {
        let practice_status = status_map.get(&(e.kind.to_string(), e.source_id)).copied();
        let key = (e.kind.to_string(), e.tag.clone(), e.wrong.trim().to_lowercase(), e.right.trim().to_lowercase());
        if let Some(&idx) = index.get(&key) {
            counts[idx] += 1;
            if status_rank(practice_status) > status_rank(statuses[idx]) {
                statuses[idx] = practice_status;
                items[idx]["practice_status"] = json!(practice_status);
            }
            continue;
        }
        let sentence = if matches!(e.attempt_kind.as_str(), "bank" | "form") {
            String::new()
        } else {
            extract_sentence(&e.answer, &e.wrong)
        };
        let category = category_for(&st.cur, e.kind, &e.tag);
        let idx = items.len();
        index.insert(key, idx);
        counts.push(1);
        statuses.push(practice_status);
        items.push(json!({
            "kind": e.kind,
            "source_id": e.source_id,
            "attempt_kind": e.attempt_kind,
            "created_at": e.created_at,
            "day": util::day_bounds(e.created_at).0,
            "category": category,
            "tag": e.tag,
            "tag_title": st.cur.tag_title(&e.tag),
            "wrong": e.wrong,
            "right": e.right,
            "explanation": e.explanation,
            "sentence": sentence,
            "count": 1,
            "practice_status": practice_status,
        }));
    }
    for (item, c) in items.iter_mut().zip(counts) {
        item["count"] = json!(c);
    }

    Ok(Json(json!({
        "days": days,
        "source": source,
        "total": items.len(),
        "open_by_category": open_by_cat,
        "items": items,
    })))
}

#[derive(Deserialize)]
pub struct AddTargetReq {
    kind: String,
    source_id: i64,
}

/// Manually adds a history entry to targeted error practice without an AI call.
pub async fn add_manual(State(st): State<Shared>, Json(req): Json<AddTargetReq>) -> ApiResult {
    let now = util::now();
    let kind = req.kind.as_str();
    if !matches!(kind, "error" | "improvement") {
        return Err(bad_request("Unbekannte Eintragsart"));
    }
    let db = st.db();
    let existing: Option<(i64, i64)> = db
        .query_row(
            "SELECT id, source_created_at FROM error_targets WHERE source_kind = ?1 AND source_id = ?2 ORDER BY id DESC LIMIT 1",
            params![kind, req.source_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((id, sc)) = existing {
        // Bump timestamp into the active 14-day window if the entry is older.
        let new_sc = if sc < now - WINDOW_SECS { now } else { sc };
        db.execute(
            "UPDATE error_targets SET cleared_at = NULL, dismissed_at = NULL, exercise = NULL, source_created_at = ?2 WHERE id = ?1",
            params![id, new_sc],
        )?;
        return Ok(Json(json!({ "ok": true, "id": id, "status": "open" })));
    }

    let (tag, wrong, right, explanation, created_at): (String, String, String, String, i64) = if kind == "error" {
        db.query_row(
            "SELECT tag, wrong, correct, explanation, created_at FROM errors WHERE id = ?1",
            [req.source_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?
        .ok_or_else(|| not_found("Fehler"))?
    } else {
        db.query_row(
            "SELECT original, better, why, created_at FROM improvements WHERE id = ?1",
            [req.source_id],
            |r| Ok(("idiomatisch".into(), r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .ok_or_else(|| not_found("Vorschlag"))?
    };

    let category = category_for(&st.cur, kind, &tag);
    let focus = if kind == "improvement" {
        if wrong.trim().is_empty() {
            truncate_chars(&format!("„{}“", right.trim()), 70)
        } else {
            truncate_chars(&format!("„{}“ statt „{}“", right.trim(), wrong.trim()), 70)
        }
    } else if wrong.trim().is_empty() {
        truncate_chars(&format!("{}: {}", st.cur.tag_title(&tag), right.trim()), 70)
    } else {
        truncate_chars(&format!("{}: {} → {}", st.cur.tag_title(&tag), wrong.trim(), right.trim()), 70)
    };
    let source_ts = if created_at < now - WINDOW_SECS { now } else { created_at };
    let id = db::with_tx(&db, || {
        db.execute(
            "INSERT INTO error_targets
                (kind, category, tag, focus, wrong, right, explanation, source_kind, source_id, source_created_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![kind, category, tag, focus, wrong, right, explanation, kind, req.source_id, source_ts, now],
        )?;
        let id = db.last_insert_rowid();
        db.execute(
            "INSERT OR IGNORE INTO error_curation_log (kind, source_id, curated_at) VALUES (?1, ?2, ?3)",
            params![kind, req.source_id, now],
        )?;
        Ok(id)
    })?;
    Ok(Json(json!({ "ok": true, "id": id, "status": "open" })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prompts::{CuratedPick, ErrorItem, ReinforcedTarget};

    #[test]
    fn curation_filtering_reinforcement_and_guards() {
        let cur = Curriculum::load().unwrap();
        let conn = db::open(":memory:").unwrap();
        let now = 1_800_000_000;
        let old = now - WINDOW_SECS - 60;

        // Collects only free-production errors (excluding noise tags) and improvements/comparisons in the last 14 days.
        let a_write = db::insert_attempt(&conn, "write", 1, None, "x", &json!({}), false, now - 100).unwrap();
        db::insert_error(&conn, a_write, "v2-vorfeld", "ich gehe", "gehe ich", "Verb auf Pos 2", now - 100).unwrap();
        for bad_tag in ["rechtschreibung", "kommasetzung", "gross-klein", "bedeutung"] {
            db::insert_error(&conn, a_write, bad_tag, "a", "b", "x", now - 100).unwrap();
        }
        let a_talk = db::insert_attempt(&conn, "talk", 1, None, "x", &json!({}), false, now - 90).unwrap();
        db::insert_error(&conn, a_talk, "wortwahl", "Argument", "Streit", "falscher Freund", now - 90).unwrap();
        let fb_sent = json!({ "improvements": [{ "original": "ohne Problem", "better": "einwandfrei", "why": "idiomatischer" }] });
        let _ = ai::record_feedback(&conn, "sentence", 1, None, "x", &fb_sent, &[], now - 80).unwrap();
        let fb_tr = json!({ "comparison": [{ "learner": "Sport machen", "original": "Sport treiben", "note": "feste Verbindung" }] });
        let _ = ai::record_feedback(&conn, "translate", 1, None, "x", &fb_tr, &[], now - 75).unwrap();
        for kind in ["bank", "form", "repair"] {
            let a = db::insert_attempt(&conn, kind, 1, None, "x", &fb_sent, false, now - 70).unwrap();
            db::insert_error(&conn, a, "kasus-artikel", "der", "den", "Akk", now - 70).unwrap();
            db::store_improvements(&conn, a, &fb_sent, now - 70).unwrap();
        }
        let a_old = db::insert_attempt(&conn, "write", 2, None, "x", &fb_sent, false, old).unwrap();
        db::insert_error(&conn, a_old, "verbletzt", "a", "b", "x", old).unwrap();
        db::store_improvements(&conn, a_old, &fb_sent, old).unwrap();

        let batch = collect_uncurated(&conn, &cur, now).unwrap();
        let cats: Vec<(&str, &str)> = batch.items.iter().map(|c| (c.kind.as_str(), c.category.as_str())).collect();
        assert_eq!(batch.items.len(), 4);
        assert!(cats.contains(&("error", "Wortstellung")) && cats.contains(&("error", "Wortwahl")));
        assert_eq!(cats.iter().filter(|&&c| c == ("improvement", "Idiomatischer")).count(), 2);

        // All-bogus returned IDs fail without stamping `error_curation_log`.
        let bogus = ErrorCuration { picks: vec![CuratedPick { id: "E99999".into(), focus: "Falsch".into() }], reinforce: vec![] };
        assert!(apply_curation(&conn, &batch, bogus, now).is_err());
        assert_eq!(collect_uncurated(&conn, &cur, now).unwrap().items.len(), 4);

        // Uncapped curation + overlap reinforcement (case-insensitive key, deduplicating picks, linking target_id, refreshing window).
        let conn2 = db::open(":memory:").unwrap();
        let older = now - 10 * 86_400;
        let a0 = db::insert_attempt(&conn2, "write", 1, None, "x", &json!({}), false, older).unwrap();
        db::insert_error(&conn2, a0, "v2-vorfeld", "ich gehe", "gehe ich", "Verb auf Pos 2", older).unwrap();
        let b0 = collect_uncurated(&conn2, &cur, older).unwrap();
        let init = ErrorCuration { picks: vec![CuratedPick { id: b0.items[0].key.clone(), focus: "Verb auf Position 2".into() }], reinforce: vec![] };
        assert_eq!(apply_curation(&conn2, &b0, init, older).unwrap(), 1);
        let old_tid = open_targets(&conn2, None, older).unwrap()[0].id;

        let a = db::insert_attempt(&conn2, "write", 2, None, "x", &json!({}), false, now).unwrap();
        let mut first_err_id = 0;
        for i in 0..20 {
            db::insert_error(&conn2, a, "wortwahl", &format!("w{i}"), &format!("r{i}"), "e", now).unwrap();
            if i == 0 {
                first_err_id = conn2.last_insert_rowid();
            }
        }
        let b1 = collect_uncurated(&conn2, &cur, now).unwrap();
        let reinforce_item = b1.items.iter().find(|c| c.source_id == first_err_id).unwrap();
        let reinforce_key = reinforce_item.key.clone();
        let mut pick_list: Vec<CuratedPick> = b1
            .items
            .iter()
            .filter(|c| c.key != reinforce_key)
            .take(18)
            .map(|c| CuratedPick { id: c.key.clone(), focus: format!("Fokus {}", c.wrong) })
            .collect();
        pick_list.push(CuratedPick { id: reinforce_key.clone(), focus: "Duplikat".into() });
        let cur_res = ErrorCuration {
            picks: pick_list,
            reinforce: vec![ReinforcedTarget { id: reinforce_key.to_lowercase(), target: format!("t{old_tid}") }],
        };
        assert_eq!(apply_curation(&conn2, &b1, cur_res, now).unwrap(), 19);
        assert!(collect_uncurated(&conn2, &cur, now).unwrap().items.is_empty());

        let open = open_targets(&conn2, None, now + 5 * 86_400).unwrap();
        assert_eq!((open.len(), open[0].id, open[0].hits, open[0].source_created_at), (19, old_tid, 2, now));
        let logged_tid: Option<i64> = conn2
            .query_row("SELECT target_id FROM error_curation_log WHERE kind = 'error' AND source_id = ?1", [first_err_id], |r| r.get(0))
            .unwrap();
        assert_eq!(logged_tid, Some(old_tid));
    }

    #[test]
    fn ueben_practice_validation_and_recheck() {
        // Validation rejects leaked answers, long cues, missing `fehler` span, and legacy free-text cache; handles multi-word `satzbau`.
        let luecke = Exercise {
            id: "ep-1".into(), item: "idiomatisch".into(), kind: "luecke".into(),
            text: "Die Wartezeit ___ (sich belaufen auf) zwanzig Minuten.".into(),
            answers: vec![vec!["beträgt".into()]], explanation: "Regel".into(), ..Default::default()
        };
        assert!(validate_generated(&luecke, Some("luecke")).is_ok());
        assert_eq!(reconstruct_sentence(&luecke, &json!({ "gaps": ["dauert"] })).as_deref(), Some("Die Wartezeit dauert zwanzig Minuten."));
        assert!(validate_generated(&Exercise { text: "Sie beträgt immer – die Dauer ___ zwanzig Minuten.".into(), ..luecke.clone() }, Some("luecke")).is_err());
        assert!(validate_generated(&Exercise { text: "Sie hat ___ (sich eindeutig über die gemeinsame Zusammenarbeit einigen) müssen.".into(), answers: vec![vec!["klare Absprachen treffen".into()]], ..luecke }, Some("luecke")).is_err());
        assert!(validate_generated(&Exercise { kind: "fehler".into(), text: "Der Satz ist korrekt.".into(), wrong: None, explanation: "x".into(), ..Default::default() }, Some("fehler")).is_err());
        assert!(parse_cached_exercise(r#"{"task_type":"translate","prompt":"Old","reference":"Alt"}"#).is_none());

        let satzbau = Exercise {
            id: "ep-sb".into(), item: "v2-vorfeld".into(), kind: "satzbau".into(),
            prefix: "Als es regnete,".into(), suffix: ".".into(),
            tiles: vec!["wir".into(), "ins Café".into(), "liefen".into(), "schnell".into()],
            solutions: vec!["liefen wir schnell ins Café".into()], explanation: "Verb auf Position 2.".into(), ..Default::default()
        };
        assert!(validate_generated(&satzbau, Some("satzbau")).is_ok());
        assert_eq!(bank::grade(&satzbau, &json!({ "order": ["liefen", "wir", "schnell", "ins Café"] })).verdict, Verdict::Richtig);

        // History sentence extraction prefers whole-word boundary matches.
        assert_eq!(
            extract_sentence("Gestern war ich im Park. Wenn die Fahrtzeit weniger als drei Stunden ist, nehme ich den Zug. Danach trinke ich Kaffee.", "weniger als drei Stunden ist"),
            "Wenn die Fahrtzeit weniger als drei Stunden ist, nehme ich den Zug."
        );
        assert_eq!(extract_sentence("Ich arbeite ganztägig am Schreibtisch. Mit Tipps ist es ganz leichter gewesen.", "ganz"), "Mit Tipps ist es ganz leichter gewesen.");

        // One-and-done retry, local pass, and AI recheck never touch FSRS or log new errors.
        let cur = Curriculum::load().unwrap();
        let conn = db::open(":memory:").unwrap();
        db::sync_cards(&conn, &cur).unwrap();
        let now = 1_800_000_000;
        let ex = Exercise {
            id: "ep-1".into(), item: "v2-vorfeld".into(), kind: "luecke".into(),
            text: "Obwohl es regnet, ___ (gehen) wir spazieren.".into(),
            answers: vec![vec!["gehen".into()]], explanation: "Verb auf Pos 2.".into(), ..Default::default()
        };
        conn.execute(
            "INSERT INTO error_targets (kind, category, tag, focus, wrong, right, explanation, source_kind, source_id, source_created_at, created_at, exercise)
             VALUES ('error', 'Wortstellung', 'v2-vorfeld', 'Verb auf Pos 2', 'ich gehe', 'gehe ich', 'Regel', 'error', 1, ?1, ?1, ?2)",
            params![now, serde_json::to_string(&ex).unwrap()],
        )
        .unwrap();
        let tid = conn.last_insert_rowid();
        let t = get_target(&conn, tid).unwrap().unwrap();

        let resp_bad = json!({ "gaps": ["gehe"] });
        let g_bad = bank::grade(&ex, &resp_bad);
        assert_eq!(g_bad.verdict, Verdict::Falsch);
        record_attempt_outcome(&conn, &t, &ex, &AttemptOutcome {
            response: &resp_bad, sentence: Some("Obwohl es regnet, gehe wir spazieren."), graded: &g_bad,
            passed: false, extra: false, item_id: Some("v2-vorfeld"), category: Some("Wortstellung"), now: now + 10,
        }).unwrap();
        let after_fail = get_target(&conn, tid).unwrap().unwrap();
        assert!(after_fail.exercise.is_none() && after_fail.previous_prompts == vec!["Obwohl es regnet, ___ (gehen) wir spazieren."]);
        assert_eq!(open_targets(&conn, Some("Wortstellung"), now + 10).unwrap().len(), 1);
        assert_eq!(conn.query_row::<i64, _, _>("SELECT COUNT(*) FROM errors", [], |r| r.get(0)).unwrap(), 0);
        assert_eq!(db::get_card(&conn, "v2-vorfeld").unwrap().unwrap().state, crate::fsrs::NEW);

        let ex2 = Exercise { text: "Weil es schneit, ___ (bleiben) wir zu Hause.".into(), answers: vec![vec!["bleiben".into()]], ..ex.clone() };
        let resp_ok = json!({ "gaps": ["bleiben"] });
        let g_ok = bank::grade(&ex2, &resp_ok);
        let aid = record_attempt_outcome(&conn, &after_fail, &ex2, &AttemptOutcome {
            response: &resp_ok, sentence: Some("Weil es schneit, bleiben wir zu Hause."), graded: &g_ok,
            passed: true, extra: false, item_id: Some("v2-vorfeld"), category: Some("Wortstellung"), now: now + 20,
        }).unwrap();
        assert!(open_targets(&conn, Some("Wortstellung"), now + 20).unwrap().is_empty());
        let after_pass = get_target(&conn, tid).unwrap().unwrap();
        assert_eq!(after_pass.previous_prompts.len(), 2, "passed prompt is also recorded for fresh bonus exercises");

        // Stateless extra practice (miss + failed AI recheck) preserves cleared_at and open queue while recording prompt.
        let ex3 = Exercise { text: "Während er liest, ___ (kochen) sie Suppe.".into(), answers: vec![vec!["kocht".into()]], ..ex.clone() };
        let g_ex_bad = bank::grade(&ex3, &json!({ "gaps": ["koche"] }));
        let extra_aid = record_attempt_outcome(&conn, &after_pass, &ex3, &AttemptOutcome {
            response: &json!({ "gaps": ["koche"] }), sentence: Some("Während er liest, koche sie Suppe."), graded: &g_ex_bad,
            passed: false, extra: true, item_id: Some("v2-vorfeld"), category: Some("Wortstellung"), now: now + 25,
        }).unwrap();
        assert!(open_targets(&conn, Some("Wortstellung"), now + 25).unwrap().is_empty());
        let cleared_ts: Option<i64> = conn.query_row("SELECT cleared_at FROM error_targets WHERE id = ?1", [tid], |r| r.get(0)).unwrap();
        assert_eq!(cleared_ts, Some(now + 20));
        assert_eq!(get_target(&conn, tid).unwrap().unwrap().previous_prompts.len(), 3);

        let fail_fb = DrillFeedback {
            meaning_ok: Some(true), target: "incorrect".into(), corrected: "b".into(),
            errors: vec![ErrorItem { wrong: "a".into(), right: "b".into(), tag: "v2-vorfeld".into(), explanation: "x".into(), ..Default::default() }],
            ..Default::default()
        };
        let extra_att = db::get_attempt(&conn, extra_aid).unwrap().unwrap();
        assert!(!apply_recheck_outcome(&conn, &extra_att, &fail_fb, now + 27).unwrap());
        assert!(open_targets(&conn, Some("Wortstellung"), now + 27).unwrap().is_empty(), "extra recheck never reopens cleared_at");

        // Extra-Runde pool falls back from 14d to 30d; explicit reopen bumps old targets back into the open queue.
        let later_20d = now + 20 * 86_400;
        assert_eq!(count_extra_available(&conn, Some("Wortstellung"), later_20d).unwrap(), 1);
        assert_eq!(cleared_targets(&conn, Some("Wortstellung"), later_20d).unwrap()[0].id, tid);
        assert!(reopen_target(&conn, tid, later_20d).unwrap());
        assert_eq!(open_targets(&conn, Some("Wortstellung"), later_20d).unwrap().len(), 1);

        // Normal recheck failing reopens a cleared normal target.
        conn.execute("UPDATE error_targets SET cleared_at = ?2 WHERE id = ?1", params![tid, now + 20]).unwrap();
        let att = db::get_attempt(&conn, aid).unwrap().unwrap();
        assert!(!apply_recheck_outcome(&conn, &att, &fail_fb, now + 30).unwrap());
        assert_eq!(open_targets(&conn, Some("Wortstellung"), now + 30).unwrap().len(), 1);
        assert!(db::get_card(&conn, "v2-vorfeld").unwrap().unwrap().state == crate::fsrs::NEW && db::form_cards(&conn).unwrap().is_empty());

        // Batch exercise response deserializes mixed exercise types cleanly.
        let batch_raw: RawBatchResponse = serde_json::from_str(r#"{
            "exercises": [
                {"id": 10, "type": "luecke", "instruction": "Ergänze.", "text": "Das ___ gut.", "answers": [["klappt"]], "explanation": "Verb."},
                {"id": 11, "type": "fehler", "instruction": "Korrigiere.", "text": "Ich mache Sport gern.", "wrong": "mache Sport", "correct": ["treibe Sport"], "explanation": "Kollokation."}
            ]
        }"#).unwrap();
        assert_eq!(batch_raw.exercises.len(), 2);
        let ex_a = batch_raw.exercises.into_iter().map(|b| (b.id, b.exercise.into_bank(b.id, "wortwahl"))).collect::<Vec<_>>();
        assert!(validate_generated(&ex_a[0].1, Some("luecke")).is_ok());
        assert!(validate_generated(&ex_a[1].1, Some("fehler")).is_ok());
    }
}
