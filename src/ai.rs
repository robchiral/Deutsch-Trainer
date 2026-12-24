//! Task-level LLM access: uses the configured model chain, enforces daily token budgets,
//! and records usage.

use std::time::Duration;

use anyhow::Result;
use rusqlite::Connection;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::curriculum::Curriculum;
use crate::db::{self, Settings};
use crate::prompts::{self, ErrorItem, Gloss, Graded, PhraseCard};
use crate::llm::{Request, base_spec};
use crate::{AppState, util};

/// Headroom kept below a token budget for calls already in flight (prefetch runs several at once).
const BUDGET_RESERVE: i64 = 20_000;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(45);
const BACKGROUND_TIMEOUT: Duration = Duration::from_secs(240);

/// Start of the current daily quota window for a provider or model spec. Gemini resets at
/// midnight Pacific (approximated as UTC−8); OpenAI, Groq and OpenRouter at midnight UTC.
fn window_start(spec: &str, now: i64) -> i64 {
    let offset = if spec.starts_with("gemini") || (!spec.contains(':') && !spec.contains('/')) { 8 * 3600 } else { 0 };
    (now - offset).div_euclid(86_400) * 86_400 + offset
}

fn budget_reserve(budget: u64) -> i64 {
    BUDGET_RESERVE.min((budget as i64) / 5)
}

fn used_for_key(calls: &[(String, i64, i64, i64)], key: &str, now: i64) -> i64 {
    let since = window_start(key, now);
    let prefix = format!("{key}:");
    calls
        .iter()
        .filter(|(model, ts, _, _)| *ts >= since && (model == key || model.starts_with(&prefix)))
        .map(|(_, _, _, tokens)| *tokens)
        .sum()
}

fn budget_ok_db(
    conn: &Connection,
    s: &Settings,
    spec: &str,
    now: i64,
    cache: &mut std::collections::HashMap<String, i64>,
) -> Result<bool> {
    if s.token_budgets.is_empty() {
        return Ok(true);
    }
    let base = base_spec(spec);
    for (key, &budget) in &s.token_budgets {
        if base == key || base.starts_with(&format!("{key}:")) {
            let used = match cache.get(key) {
                Some(&u) => u,
                None => {
                    let u = db::tokens_used_since(conn, key, window_start(key, now))?;
                    cache.insert(key.clone(), u);
                    u
                }
            };
            if used + budget_reserve(budget) > budget as i64 {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Today's usage per model plus the state of each token budget, for the settings page.
pub fn usage_report(conn: &Connection, s: &Settings) -> Result<Value> {
    let now = util::now();
    let calls = db::calls_since(conn, now - 2 * 86_400)?;
    let mut models: std::collections::BTreeMap<String, (i64, i64)> = Default::default();
    for (model, ts, requests, tokens) in &calls {
        if *ts >= window_start(model, now) {
            let e = models.entry(model.clone()).or_default();
            e.0 += *requests;
            e.1 += *tokens;
        }
    }
    let mut budgets = Vec::new();
    for (key, &budget) in &s.token_budgets {
        let used = used_for_key(&calls, key, now);
        budgets.push(json!({ "key": key, "budget": budget, "used": used, "active": used + budget_reserve(budget) <= budget as i64 }));
    }
    Ok(json!({
        "models": models.into_iter().map(|(m, (r, t))| json!({ "model": m, "requests": r, "tokens": t })).collect::<Vec<_>>(),
        "budgets": budgets,
    }))
}

/// Shared entry point for all AI grading: run the prompt, then normalize via `tidy_feedback`.
pub async fn grade<T: DeserializeOwned + Graded>(st: &AppState, prompt: (String, String), answer: &str, temperature: f32) -> Result<T> {
    grade_timeout(st, prompt, answer, temperature, DEFAULT_TIMEOUT).await
}

/// Like `grade`, with an explicit timeout for longer free-text evaluations.
pub async fn grade_timeout<T: DeserializeOwned + Graded>(
    st: &AppState,
    (system, user): (String, String),
    answer: &str,
    temperature: f32,
    timeout: Duration,
) -> Result<T> {
    let mut fb: T = ask_timeout(st, &system, &user, temperature, timeout).await?;
    let (corrected, errors) = fb.parts();
    tidy_feedback(&st.cur, answer, corrected, errors);
    Ok(fb)
}

/// Normalizes grading output: empty correction means unchanged, drops no-op entries,
/// maps tags to known curriculum ids, and anchors each error to an actual diff.
fn tidy_feedback(cur: &Curriculum, answer: &str, corrected: &mut String, errors: &mut Vec<ErrorItem>) {
    if corrected.trim().is_empty() {
        *corrected = answer.to_string();
    }
    errors.retain(|e| !(e.wrong.trim().is_empty() && e.right.trim().is_empty()) && e.wrong.trim() != e.right.trim());
    for e in errors.iter_mut() {
        e.tag = cur.normalize_tag(&e.tag);
        e.tag_title = cur.tag_title(&e.tag);
    }
    locate_errors(answer, corrected, errors);
}

fn hunk_match_score(err: &ErrorItem, old: &str, new: &str) -> usize {
    let mut score = 0usize;
    let (ew, er, ex) = (crate::text::word_tokens(&err.wrong), crate::text::word_tokens(&err.right), crate::text::word_tokens(&err.explanation));
    let (ot, nt) = (crate::text::word_tokens(old), crate::text::word_tokens(new));
    for t in &ot {
        if ew.contains(t) {
            score += 4;
        } else if ex.contains(t) {
            score += 2;
        }
    }
    for t in &nt {
        if er.contains(t) {
            score += 4;
        } else if ex.contains(t) {
            score += 2;
        }
    }
    // Punctuation-only changes (e.g. comma insertion) match comma-tagged errors.
    if err.tag == "kommasetzung" && (old.contains(',') != new.contains(',')) {
        score += 3;
    }
    score
}

/// Models sometimes put a correction in the wrong place (e.g. a comma after the last word instead of
/// before "wenn"). Errors whose wrong/right don't occur in the texts are re-anchored to the
/// unexplained word-diff hunks when unambiguous; otherwise they're flagged as unlocated.
fn locate_errors(answer: &str, corrected: &str, errors: &mut [ErrorItem]) {
    use crate::text::{contains_whole_phrase, squash_ws};
    let (answer, corrected) = (squash_ws(answer), squash_ws(corrected));
    let same_text = answer == corrected;
    let fits = |e: &ErrorItem| {
        if same_text {
            return false;
        }
        let (w, r) = (squash_ws(&e.wrong), squash_ws(&e.right));
        (w.is_empty() || contains_whole_phrase(&answer, &w)) && (r.is_empty() || contains_whole_phrase(&corrected, &r))
    };
    let bad: Vec<usize> = (0..errors.len()).filter(|&i| !fits(&errors[i])).collect();
    if bad.is_empty() {
        return;
    }
    let explained = |old: &str, new: &str| {
        errors.iter().filter(|e| fits(e)).any(|e| {
            let (w, r) = (squash_ws(&e.wrong), squash_ws(&e.right));
            let old_match = !w.is_empty() && !old.is_empty() && (contains_whole_phrase(old, &w) || contains_whole_phrase(&w, old));
            let new_match = !r.is_empty() && !new.is_empty() && (contains_whole_phrase(new, &r) || contains_whole_phrase(&r, new));
            old_match || new_match
        })
    };
    let open: Vec<(String, String)> = crate::text::diff_hunks(&answer, &corrected).into_iter().filter(|(o, n)| !explained(o, n)).collect();
    if open.len() == 1 && bad.len() == 1 {
        let (old, new) = open.into_iter().next().unwrap();
        errors[bad[0]].wrong = old;
        errors[bad[0]].right = new;
        return;
    }
    if !open.is_empty() && open.len() == bad.len() {
        // Match by lexical/explanation overlap so out-of-order errors are never silently swapped.
        let mut pairs: Vec<(usize, usize, usize)> = Vec::new();
        for (bi, &ei) in bad.iter().enumerate() {
            for (hi, (old, new)) in open.iter().enumerate() {
                let s = hunk_match_score(&errors[ei], old, new);
                if s > 0 {
                    pairs.push((s, bi, hi));
                }
            }
        }
        pairs.sort_by(|a, b| b.0.cmp(&a.0));
        let mut used_b = vec![false; bad.len()];
        let mut used_h = vec![false; open.len()];
        for (_, bi, hi) in pairs {
            if !used_b[bi] && !used_h[hi] {
                used_b[bi] = true;
                used_h[hi] = true;
                errors[bad[bi]].wrong = open[hi].0.clone();
                errors[bad[bi]].right = open[hi].1.clone();
            }
        }
        // If exactly one unmatched bad error and one unmatched hunk remain, pair them; otherwise flag unlocated.
        let rem_b: Vec<usize> = (0..bad.len()).filter(|&i| !used_b[i]).collect();
        let rem_h: Vec<usize> = (0..open.len()).filter(|&i| !used_h[i]).collect();
        if rem_b.len() == 1 && rem_h.len() == 1 {
            errors[bad[rem_b[0]]].wrong = open[rem_h[0]].0.clone();
            errors[bad[rem_b[0]]].right = open[rem_h[0]].1.clone();
        } else {
            for bi in rem_b {
                errors[bad[bi]].unlocated = true;
            }
        }
    } else {
        for i in bad {
            errors[i].unlocated = true;
        }
    }
}

/// Stores a graded attempt, its errors, and idiomatic suggestions without modifying FSRS.
#[allow(clippy::too_many_arguments)]
pub fn record_feedback(
    conn: &Connection,
    kind: &str,
    ref_id: i64,
    item: Option<&str>,
    answer: &str,
    feedback: &Value,
    errors: &[ErrorItem],
    now: i64,
) -> Result<i64> {
    db::with_tx(conn, || {
        let attempt = db::insert_attempt(conn, kind, ref_id, item, answer, feedback, errors.is_empty(), now)?;
        db::store_errors(conn, attempt, errors, now)?;
        db::store_improvements(conn, attempt, feedback, now)?;
        Ok(attempt)
    })
}

/// Recheck: replaces feedback and errors while preserving the attempt's timestamp and rating.
pub fn replace_feedback(conn: &Connection, attempt: &db::Attempt, feedback: &Value, errors: &[ErrorItem]) -> Result<()> {
    db::replace_attempt_feedback(conn, attempt, feedback, errors)
}

fn tidy_card(mut c: PhraseCard, fallback_de: &str) -> PhraseCard {
    if c.de.trim().is_empty() {
        c.de = fallback_de.trim().to_string();
    }
    let g = prompts::tidy_gloss(Gloss { en: c.en, de: c.de, satz: c.satz, antworten: c.antworten, ..Default::default() });
    (c.en, c.de, c.satz, c.antworten) = (g.en, g.de, g.satz, g.antworten);
    c
}

/// Builds a cloze card for a reading lookup; falls back to asking for the whole expression.
pub async fn phrase_card(st: &AppState, phrase: &str, sentence: &str) -> Result<PhraseCard> {
    let (system, user) = prompts::phrase_card(phrase, sentence);
    Ok(tidy_card(ask_fast(st, &system, &user, 0.2).await?, phrase))
}

/// Builds a custom cloze card from feedback ("+ Karte") for grammar concepts or idioms.
pub async fn custom_card(st: &AppState, wrong: &str, right: &str, sentence: &str, tag: &str, explanation: &str) -> Result<PhraseCard> {
    let (system, user) = prompts::custom_card(wrong, right, sentence, tag, explanation);
    Ok(tidy_card(ask_fast(st, &system, &user, 0.3).await?, right))
}

/// Whether any model of the chain can be used right now (using an already-held DB handle and settings).
pub fn ready_with(conn: &Connection, llm: &crate::llm::Llm, s: &Settings, now: i64) -> Result<bool> {
    let mut cache = std::collections::HashMap::new();
    for m in &s.models {
        if llm.available(m) && !llm.cooling(m) && budget_ok_db(conn, s, m, now, &mut cache)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub async fn ask<T: DeserializeOwned>(st: &AppState, system: &str, user: &str, temperature: f32) -> Result<T> {
    ask_timeout(st, system, user, temperature, DEFAULT_TIMEOUT).await
}

/// Lightweight interactive call (word lookups, `+ Karte`, hints, translation): downgrades
/// `medium`/`high` reasoning specs to `low` for snappier latency.
pub async fn ask_fast<T: DeserializeOwned>(st: &AppState, system: &str, user: &str, temperature: f32) -> Result<T> {
    ask_fast_timeout(st, system, user, temperature, DEFAULT_TIMEOUT).await
}

pub async fn ask_fast_timeout<T: DeserializeOwned>(
    st: &AppState,
    system: &str,
    user: &str,
    temperature: f32,
    timeout: Duration,
) -> Result<T> {
    ask_inner(st, system, user, temperature, timeout, true).await
}

pub async fn ask_timeout<T: DeserializeOwned>(st: &AppState, system: &str, user: &str, temperature: f32, timeout: Duration) -> Result<T> {
    ask_inner(st, system, user, temperature, timeout, false).await
}

/// Background work where quality matters more than latency (phrase cards, daily sentences): the card model, then only
/// the chain's first model – a weak fallback would write weak cards; the caller simply tries again later.
pub async fn ask_background<T: DeserializeOwned>(st: &AppState, system: &str, user: &str, temperature: f32) -> Result<T> {
    let specs = background_models(&db::get_settings(&st.db())?);
    ask_models(st, &specs, system, user, temperature, BACKGROUND_TIMEOUT, false).await
}

fn background_models(s: &Settings) -> Vec<String> {
    let mut specs: Vec<String> = std::iter::once(&s.card_model).filter(|m| !m.is_empty()).chain(s.models.first()).cloned().collect();
    specs.dedup();
    specs
}

/// Whether `ask_background` has a usable model right now.
pub fn background_ready(conn: &Connection, llm: &crate::llm::Llm, s: &Settings, now: i64) -> Result<bool> {
    ready_with(conn, llm, &Settings { models: background_models(s), ..s.clone() }, now)
}

async fn ask_inner<T: DeserializeOwned>(
    st: &AppState,
    system: &str,
    user: &str,
    temperature: f32,
    timeout: Duration,
    fast: bool,
) -> Result<T> {
    let specs = db::get_settings(&st.db())?.models;
    ask_models(st, &specs, system, user, temperature, timeout, fast).await
}

async fn ask_models<T: DeserializeOwned>(
    st: &AppState,
    specs: &[String],
    system: &str,
    user: &str,
    temperature: f32,
    timeout: Duration,
    fast: bool,
) -> Result<T> {
    let models = {
        let db = st.db();
        let s = db::get_settings(&db)?;
        let now = util::now();
        let mut cache = std::collections::HashMap::new();
        let mut out = Vec::with_capacity(specs.len());
        for m in specs {
            if st.llm.available(m) && budget_ok_db(&db, &s, m, now, &mut cache)? {
                out.push(if fast { crate::llm::fast_spec(m) } else { m.clone() });
            }
        }
        out
    };
    let result = st.llm.json::<T>(Request { models: &models, system, user, temperature, timeout }).await;
    let usage = st.llm.take_usage();
    if !usage.is_empty() {
        let now = util::now();
        let db = st.db();
        db::with_tx(&db, || {
            for (model, tokens) in &usage {
                db::record_call(&db, now, model, *tokens)?;
            }
            Ok(())
        })?;
    }
    Ok(result?.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(wrong: &str, right: &str) -> ErrorItem {
        ErrorItem { wrong: wrong.into(), right: right.into(), ..Default::default() }
    }

    #[test]
    fn re_anchors_misplaced_corrections() {
        let answer = "Ich mache das Fenster zu wenn es zieht.";
        let corrected = "Ich mache das Fenster zu, wenn es zieht.";
        let mut errors = vec![err("zieht.", "zieht,")];
        locate_errors(answer, corrected, &mut errors);
        assert_eq!((errors[0].wrong.as_str(), errors[0].right.as_str()), ("zu", "zu,"));
        assert!(!errors[0].unlocated);

        // Correct entries stay untouched; unmatchable ones are flagged.
        let mut errors = vec![err("zu wenn", "zu, wenn"), err("Tür", "Tor")];
        locate_errors(answer, corrected, &mut errors);
        assert_eq!(errors[0].right, "zu, wenn");
        assert!(errors[1].unlocated);

        // Identical answer and corrected must never report a located error.
        let mut ghost = vec![err("Fenster", "Fenster")];
        locate_errors(corrected, corrected, &mut ghost);
        assert!(ghost[0].unlocated);

        // Out-of-order multi-error re-anchoring scores hunks instead of swapping by index,
        // and word-boundary checks prevent "er" from falsely matching inside "immer".
        let ans2 = "Ich gehe immer zu Schule und er kommt nicht mit.";
        let cor2 = "Ich gehe oft zur Schule und sie kommt nicht mit.";
        let mut out_of_order = vec![
            ErrorItem { wrong: "er".into(), right: "sie".into(), explanation: "Pronomen".into(), ..Default::default() },
            ErrorItem { wrong: "zu".into(), right: "zur".into(), explanation: "Präposition".into(), ..Default::default() },
        ];
        locate_errors(ans2, cor2, &mut out_of_order);
        assert_eq!((out_of_order[0].wrong.as_str(), out_of_order[0].right.as_str(), out_of_order[0].unlocated), ("er", "sie", false));
        assert_eq!((out_of_order[1].wrong.as_str(), out_of_order[1].right.as_str(), out_of_order[1].unlocated), ("zu", "zur", false));
    }

    #[test]
    fn quota_windows_and_budgets() {
        let now = 1_800_000_000; // 2027-01-15 08:00 UTC
        assert_eq!(window_start("openai:gpt-6-luna", now) % 86_400, 0);
        assert_eq!(window_start("gemini:gemini-3.5-flash-lite", now) % 86_400, 8 * 3600);
        assert_eq!(window_start("gemma-4-31b-it", now) % 86_400, 8 * 3600);
        assert!(window_start("gemini", now) <= now && now - window_start("gemini", now) < 86_400);

        let conn = db::open(":memory:").unwrap();
        let s = Settings { token_budgets: [("openai".to_string(), 100_000)].into(), ..Settings::default() };
        let check = |s: &Settings, spec: &str| {
            let mut cache = std::collections::HashMap::new();
            budget_ok_db(&conn, s, spec, now, &mut cache).unwrap()
        };
        assert!(check(&s, "openai:gpt-6-luna#reasoning=low"));
        db::record_call(&conn, now, "openai:gpt-6-luna", 85_000).unwrap();
        assert!(!check(&s, "openai:gpt-6-luna#reasoning=low"));
        assert!(check(&s, "gemini:gemini-3.5-flash-lite"));

        let small = Settings { token_budgets: [("groq".to_string(), 10_000)].into(), ..Settings::default() };
        assert!(check(&small, "groq:qwen/qwen3.8-27b"));
    }
}
