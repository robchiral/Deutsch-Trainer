//! FSRS-6 scheduler (21 parameters with trainable forgetting-curve decay and damped same-day
//! stability) with short-term learning steps and two profiles: grammar topics (each review is a
//! different exercise) and forms (the same fact every time).
//!
//! New items go through learning steps in the same session before they graduate to day-based
//! reviews; lapses go through a relearning step. Same-day reviews update stability with FSRS-6's
//! short-term formula instead of being ignored.

pub const NEW: i64 = 0;
pub const REVIEW: i64 = 1;
pub const RELEARN: i64 = 2;
pub const LEARN: i64 = 3;

pub const PARAMS: usize = 21;

/// FSRS-6 default weights; replaced per profile once they have been fitted to the learner's reviews.
pub const W: [f64; PARAMS] = [
    0.212, 1.2931, 2.3065, 8.2956, 6.4133, 0.8334, 3.0194, 0.001, 1.8722, 0.1666, 0.796, 1.4835,
    0.0614, 0.2629, 1.6483, 0.6014, 1.8729, 0.5425, 0.0912, 0.0658, 0.1542,
];

/// Minimum reviews and stability (days) before speed-based auto-rating promotes a pass to "Easy".
pub const AUTO_EASY_MIN_REPS: i64 = 2;
pub const AUTO_EASY_MIN_STABILITY: f64 = 7.0;

const DAY: f64 = 86_400.0;
const MIN: i64 = 60;

/// How a kind of item is scheduled.
#[derive(Debug, Clone, Copy)]
pub struct Profile {
    /// Model weights (FSRS-6 defaults, or fitted to the learner's history).
    pub w: [f64; PARAMS],
    /// Target probability of recalling the item at its next review.
    pub retention: f64,
    /// Learning steps for new items after Again, Hard, Good (the next Good graduates).
    pub learn_steps: [i64; 3],
    /// Relearning step after a lapse.
    pub relearn_secs: i64,
    pub max_interval_days: f64,
    /// Whether Easy on a new item starts at full Easy stability (~8 d) instead of Good's (~2 d).
    pub easy_new_full: bool,
    /// Two-stage lapse confirmation (`0.0` = disabled): fraction of pre-lapse stability (capped at
    /// `max_interval_days`) recovered when a `RELEARN` follow-up passes cleanly on the first try.
    pub lapse_recovery: f64,
}

/// Grammar topics: each review tests a different sentence, so intervals cap at 180 d and a single
/// miss on a mature topic recovers part of its stability if the immediate follow-up passes cleanly.
pub const TOPIC: Profile = Profile {
    w: W,
    retention: 0.9,
    learn_steps: [3 * MIN, 6 * MIN, 10 * MIN],
    relearn_secs: 10 * MIN,
    max_interval_days: 180.0,
    easy_new_full: false,
    lapse_recovery: 0.45,
};

/// Forms: atomic facts answered in seconds (classic flashcards), with fast re-testing, higher
/// target recall, and full Easy stability on new items.
pub const FORM: Profile = Profile {
    w: W,
    retention: 0.92,
    learn_steps: [MIN, 5 * MIN, 10 * MIN],
    relearn_secs: 5 * MIN,
    max_interval_days: 365.0,
    easy_new_full: true,
    lapse_recovery: 0.0,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct Memory {
    pub state: i64,
    pub stability: f64,
    pub difficulty: f64,
    pub last_review: Option<i64>,
    /// Pre-lapse stability held during `RELEARN` for profiles with `lapse_recovery > 0`.
    pub pre_lapse_s: f64,
    /// Pre-lapse difficulty held during `RELEARN` for profiles with `lapse_recovery > 0`.
    pub pre_lapse_d: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct Scheduled {
    pub state: i64,
    pub stability: f64,
    pub difficulty: f64,
    pub due: i64,
    pub lapse: bool,
    pub pre_lapse_s: f64,
    pub pre_lapse_d: f64,
}

/// Whether a card is established enough for fast recall to auto-suggest "Easy" (rating 4).
pub fn can_auto_easy(state: i64, reps: i64, stability: f64) -> bool {
    state == REVIEW && reps >= AUTO_EASY_MIN_REPS && stability >= AUTO_EASY_MIN_STABILITY
}

fn decay_factor(w: &[f64; PARAMS]) -> (f64, f64) {
    let decay = -w[20].clamp(0.05, 1.0);
    let factor = 0.9f64.powf(1.0 / decay) - 1.0;
    (decay, factor)
}

/// Estimated probability of recalling an item after `elapsed_days` given stability `stability`.
pub fn retrievability(elapsed_days: f64, stability: f64, w: &[f64; PARAMS]) -> f64 {
    if stability <= 0.0 {
        return 0.0;
    }
    let (decay, factor) = decay_factor(w);
    (1.0 + factor * elapsed_days.max(0.0) / stability).powf(decay)
}

fn interval_days(stability: f64, p: &Profile) -> f64 {
    let (decay, factor) = decay_factor(&p.w);
    (stability / factor * (p.retention.powf(1.0 / decay) - 1.0)).round().clamp(1.0, p.max_interval_days)
}

fn init_difficulty(w: &[f64; PARAMS], g: f64) -> f64 {
    (w[4] - (w[5] * (g - 1.0)).exp() + 1.0).clamp(1.0, 10.0)
}

fn next_difficulty(w: &[f64; PARAMS], d: f64, g: f64) -> f64 {
    let delta = -w[6] * (g - 3.0);
    let damped = d + delta * (10.0 - d) / 9.0;
    (w[7] * init_difficulty(w, 4.0) + (1.0 - w[7]) * damped).clamp(1.0, 10.0)
}

fn recall_stability(w: &[f64; PARAMS], d: f64, s: f64, r: f64, g: f64) -> f64 {
    let hard = if g == 2.0 { w[15] } else { 1.0 };
    let easy = if g == 4.0 { w[16] } else { 1.0 };
    (s * (1.0 + w[8].exp() * (11.0 - d) * s.powf(-w[9]) * ((w[10] * (1.0 - r)).exp() - 1.0) * hard * easy)).clamp(0.01, 36_500.0)
}

fn forget_stability(w: &[f64; PARAMS], d: f64, s: f64, r: f64) -> f64 {
    let sf = w[11] * d.powf(-w[12]) * ((s + 1.0).powf(w[13]) - 1.0) * (w[14] * (1.0 - r)).exp();
    // Never collapse below a newly failed card (`w[0]`, at least 0.2 d) so repeated lapses
    // cannot bury stability at 0.01 and trap the card on 1-day intervals across many passes.
    let floor = w[0].max(0.2).min(s);
    sf.min(s / (w[17] * w[18]).exp()).max(floor).clamp(0.01, 36_500.0)
}

/// Same-day review (learning steps, reviewing ahead): FSRS-6 short-term stability with `w[19]` damping.
fn short_term_stability(w: &[f64; PARAMS], s: f64, g: f64) -> f64 {
    let mut inc = (w[17] * (g - 3.0 + w[18])).exp() * s.max(0.01).powf(-w[19]);
    if g >= 3.0 {
        inc = inc.max(1.0);
    }
    (s * inc).clamp(0.01, 36_500.0)
}

/// Partial stability/difficulty recovery when a first-try `RELEARN` pass (`Good`/`Easy`) shows
/// that a topic miss was a narrow sub-case slip rather than full topic forgetting.
fn recover_lapse(
    w: &[f64; PARAMS],
    s_norm: f64,
    d_norm: f64,
    pre_s: f64,
    pre_d: f64,
    rating: u8,
    p: &Profile,
) -> (f64, f64) {
    if pre_s > 0.0 && p.lapse_recovery > 0.0 && rating >= 3 {
        let factor = if rating == 4 { (p.lapse_recovery * 1.25).min(0.65) } else { p.lapse_recovery };
        let rec_s = (pre_s.min(p.max_interval_days) * factor).clamp(0.01, 36_500.0);
        let s = s_norm.max(rec_s);
        let d = if pre_d > 0.0 {
            next_difficulty(w, pre_d, if rating == 4 { 3.0 } else { 2.0 })
        } else {
            d_norm
        };
        (s, d)
    } else {
        (s_norm, d_norm)
    }
}

struct Transition {
    state: i64,
    stability: f64,
    difficulty: f64,
    pre_lapse_s: f64,
    pre_lapse_d: f64,
    lapse: bool,
    /// Predicted recall probability on day-spaced reviews (`elapsed >= 1.0`), used by `replay_window`.
    recall_p: Option<f64>,
}

/// Core FSRS-6 memory transition shared by both `schedule` and `replay_window` so weight fitting
/// and live scheduling stay identical across learning steps and two-stage lapse recovery.
fn step_state(m: &Memory, rating: u8, elapsed: f64, w: &[f64; PARAMS], p: &Profile) -> Transition {
    let rating = rating.clamp(1, 4);
    let g = rating as f64;
    if m.state == NEW || m.stability <= 0.0 {
        // Easy skips the learning steps. For topics it starts with Good's stability (a couple of
        // days): one correct exercise is weak evidence for a whole structure. For forms
        // (single facts the learner says they know) it starts with Easy's (~8 days).
        let idx = if rating == 4 && !p.easy_new_full { 2 } else { (rating - 1) as usize };
        return Transition {
            state: if rating == 4 { REVIEW } else { LEARN },
            stability: w[idx].clamp(0.01, 36_500.0),
            difficulty: init_difficulty(w, g),
            pre_lapse_s: 0.0,
            pre_lapse_d: 0.0,
            lapse: false,
            recall_p: None,
        };
    }

    let (s, d) = (m.stability, m.difficulty);
    let save_pre_lapse = m.state == REVIEW && p.lapse_recovery > 0.0;
    if elapsed < 1.0 {
        let (s_norm, d_norm) = (short_term_stability(w, s, g), next_difficulty(w, d, g));
        let (state, ns, nd, pre_s, pre_d, lapse) = match (m.state, rating) {
            (LEARN | RELEARN, 1 | 2) => {
                // Already inside a same-day learning/relearning loop: damp repeated misses so
                // one hard session cannot collapse stability to 0.01 or pin difficulty at 10.
                let floor = w[0].max(0.2).min(s);
                let ns = (s + 0.5 * (s_norm - s)).max(floor);
                let nd = (d + 0.25 * (d_norm - d)).clamp(1.0, 10.0);
                (m.state, ns, nd, 0.0, 0.0, false)
            }
            (REVIEW, 1) => {
                let (ps, pd) = if save_pre_lapse { (s, d) } else { (0.0, 0.0) };
                let floor = w[0].max(0.2).min(s);
                (RELEARN, s_norm.max(floor), d_norm, ps, pd, true)
            }
            (RELEARN, 3 | 4) => {
                let (rs, rd) = recover_lapse(w, s_norm, d_norm, m.pre_lapse_s, m.pre_lapse_d, rating, p);
                (REVIEW, rs, rd, 0.0, 0.0, false)
            }
            _ => (REVIEW, s_norm, d_norm, 0.0, 0.0, false),
        };
        return Transition { state, stability: ns, difficulty: nd, pre_lapse_s: pre_s, pre_lapse_d: pre_d, lapse, recall_p: None };
    }

    let r = retrievability(elapsed, s, w);
    let new_d = next_difficulty(w, d, g);
    if rating == 1 {
        let (pre_s, pre_d) = if save_pre_lapse { (s, d) } else { (0.0, 0.0) };
        Transition {
            state: RELEARN,
            stability: forget_stability(w, d, s, r),
            difficulty: new_d,
            pre_lapse_s: pre_s,
            pre_lapse_d: pre_d,
            lapse: m.state == REVIEW,
            recall_p: Some(r),
        }
    } else {
        let s_norm = recall_stability(w, d, s, r, g);
        let (ns, nd) = if m.state == RELEARN {
            recover_lapse(w, s_norm, new_d, m.pre_lapse_s, m.pre_lapse_d, rating, p)
        } else {
            (s_norm, new_d)
        };
        Transition { state: REVIEW, stability: ns, difficulty: nd, pre_lapse_s: 0.0, pre_lapse_d: 0.0, lapse: false, recall_p: Some(r) }
    }
}

/// Compute the new memory state for `rating` (1 = Again, 2 = Hard, 3 = Good, 4 = Easy).
pub fn schedule(m: &Memory, rating: u8, now: i64, p: &Profile) -> Scheduled {
    let rating = rating.clamp(1, 4);
    // Reviews count elapsed time in learning days (midnight rollover); learning steps use exact clock time.
    let elapsed = match (m.state, m.last_review) {
        (NEW, _) => 0.0,
        (REVIEW, Some(last)) => crate::util::days_between(last, now) as f64,
        (_, last) => (now - last.unwrap_or(now)).max(0) as f64 / DAY,
    };
    let t = step_state(m, rating, elapsed, &p.w, p);
    let due = match t.state {
        REVIEW => {
            let mut days = interval_days(t.stability, p);
            // On a day-spaced review, Easy must advance past Good so the learner can always push an easy card past 1 day.
            if m.state == REVIEW && elapsed >= 1.0 && rating == 4 {
                let good_days = interval_days(step_state(m, 3, elapsed, &p.w, p).stability, p);
                days = days.max((good_days + 1.0).min(p.max_interval_days));
            }
            now + (days * DAY) as i64
        }
        RELEARN => now + if m.state == RELEARN && rating == 2 { p.relearn_secs * 2 } else { p.relearn_secs },
        _ => {
            let secs = if m.state == NEW || m.stability <= 0.0 {
                p.learn_steps[(rating - 1) as usize]
            } else if rating == 1 {
                p.learn_steps[0]
            } else {
                p.learn_steps[2]
            };
            now + secs
        }
    };
    Scheduled {
        state: t.state,
        stability: t.stability,
        difficulty: t.difficulty,
        due,
        lapse: t.lapse,
        pre_lapse_s: t.pre_lapse_s,
        pre_lapse_d: t.pre_lapse_d,
    }
}

/// Fuzz window in whole days (±5 %, at least ±1 day from 7 days on) for day-based reviews.
pub fn fuzz_range(s: &Scheduled, now: i64) -> i64 {
    let days = (s.due - now) as f64 / DAY;
    if s.state != REVIEW || days < 3.0 {
        return 0;
    }
    (days * 0.05).max(if days >= 7.0 { 1.0 } else { 0.0 }).floor() as i64
}

/// Load-balanced fuzz ("Smart Fuzz"): picks the least-loaded calendar day within the ±5 % fuzz
/// window so daily review spikes flatten out without harming retention. Ties prefer staying close
/// to the ideal interval, then break symmetrically and deterministically via `seed`.
pub fn fuzz_balanced(s: &Scheduled, now: i64, seed: u64, load_on_day: impl Fn(i64) -> u32) -> i64 {
    let range = fuzz_range(s, now);
    if range == 0 {
        return s.due;
    }
    let day_secs = DAY as i64;
    let min_due = now + day_secs;
    let mut best_due = s.due;
    let mut best_key: Option<(u32, i64, u64)> = None;
    for offset in -range..=range {
        let candidate = s.due + offset * day_secs;
        if candidate < min_due {
            continue;
        }
        let day_start = crate::util::day_bounds(candidate).0;
        let tie = (seed ^ (offset as u64).wrapping_mul(0x9e3779b97f4a7c15)).wrapping_mul(0xbf58476d1ce4e5b9);
        let key = (load_on_day(day_start), offset.abs(), tie);
        if best_key.is_none_or(|b| key < b) {
            best_key = Some(key);
            best_due = candidate;
        }
    }
    best_due
}

/// Human-readable next interval for each rating, for the rating buttons.
pub fn preview(m: &Memory, now: i64, p: &Profile) -> [String; 4] {
    [1u8, 2, 3, 4].map(|r| format_interval(schedule(m, r, now, p).due - now))
}

pub fn format_interval(secs: i64) -> String {
    let days = secs as f64 / DAY;
    if secs < 3600 {
        format!("{} Min", (secs / 60).max(1))
    } else if days < 1.0 {
        format!("{} Std", secs / 3600)
    } else if days < 31.0 {
        format!("{} T", days.round() as i64)
    } else if days < 365.0 {
        format!("{:.1} Mon", days / 30.4)
    } else {
        format!("{:.1} J", days / 365.0)
    }
}

// ---------- weight fitting ----------

/// One item's review history: (unix time, rating 1–4), oldest first.
pub type History = Vec<(i64, u8)>;

/// Day-spaced reviews and calendar span needed before initial adaptation (6 core weights);
/// full 21-weight fitting unlocks at `FULL_FIT_REVIEWS`. Requiring at least 3 weeks avoids
/// early-week selection bias where only failed/hard 1-day cards have repeated reviews.
pub const MIN_REVIEWS: usize = 150;
pub const MIN_SPAN_DAYS: usize = 21;
pub const FULL_FIT_REVIEWS: usize = 400;

/// Core subset fitted when `MIN_REVIEWS <= reviews < FULL_FIT_REVIEWS`: initial stabilities
/// (`w[0..4]`), stability growth (`w[8]`), and forgetting-curve decay (`w[20]`).
const CORE_INDICES: [usize; 6] = [0, 1, 2, 3, 8, 20];

/// Safe bounds for each weight (initial stabilities `w[0..4]` are optimised in log space;
/// `w[8]` stays >= 0.8 so stability growth cannot freeze cards on 1-day intervals).
const LO: [f64; PARAMS] = [
    0.05, 0.2, 0.5, 1.5, 1.0, 0.001, 0.001, 0.001, 0.8, 0.0, 0.001, 0.001, 0.001, 0.001, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.1,
];
const HI: [f64; PARAMS] = [
    5.0, 15.0, 30.0, 100.0, 10.0, 4.0, 4.0, 0.75, 4.5, 0.8, 3.5, 5.0, 0.25, 0.9, 4.0, 1.0, 6.0, 2.0, 2.0, 0.8, 0.8,
];

/// Whether stored fitted weights have the expected length, finite in-range values, and monotonic `w[0..4]`.
pub fn is_valid_weights(w: &[f64]) -> bool {
    w.len() == PARAMS
        && w.iter().enumerate().all(|(i, &v)| v.is_finite() && v >= LO[i] && v <= HI[i])
        && (1..4).all(|i| w[i] >= w[i - 1])
}

/// Replays a single card's chronological `(ts, rating)` history under `profile` and returns
/// its resulting scheduled state.
pub fn replay_history(history: &History, profile: &Profile) -> Option<Scheduled> {
    let mut m = Memory::default();
    let mut last: Option<Scheduled> = None;
    for &(ts, rating) in history {
        let s = schedule(&m, rating, ts, profile);
        m = Memory {
            state: s.state,
            stability: s.stability,
            difficulty: s.difficulty,
            last_review: Some(ts),
            pre_lapse_s: s.pre_lapse_s,
            pre_lapse_d: s.pre_lapse_d,
        };
        last = Some(s);
    }
    last
}

/// Replays day-normalised histories with weights `w`, scoring only day-spaced reviews whose
/// timestamp falls in `[min_ts, max_ts)`. Earlier reviews still advance each item's memory state
/// via `step_state`, allowing true chronological train/validation splits without data leakage.
fn replay_window(histories: &[History], w: &[f64; PARAMS], profile: &Profile, min_ts: i64, max_ts: i64) -> (f64, usize) {
    let (mut sum, mut n) = (0.0, 0usize);
    for h in histories {
        let mut m = Memory::default();
        for &(ts, raw_r) in h {
            if ts >= max_ts {
                break;
            }
            let r = raw_r.clamp(1, 4);
            // Elapsed learning days (timestamps are already day starts from `by_day`); same-day uses short-term.
            let elapsed = m.last_review.map_or(0.0, |last| ((ts - last) as f64 / DAY).round().max(0.0));
            let t = step_state(&m, r, elapsed, w, profile);
            if let Some(p) = t.recall_p
                && ts >= min_ts
            {
                let q = p.clamp(1e-4, 1.0 - 1e-4);
                sum -= if r > 1 { q.ln() } else { (1.0 - q).ln() };
                n += 1;
            }
            m = Memory {
                state: t.state,
                stability: t.stability,
                difficulty: t.difficulty,
                last_review: Some(ts),
                pre_lapse_s: t.pre_lapse_s,
                pre_lapse_d: t.pre_lapse_d,
            };
        }
    }
    (sum, n)
}

/// Each review's time replaced by the start of its learning day, once before replaying – so the
/// replay counts elapsed time in learning days like the scheduler, without a time-zone lookup per step.
fn by_day(histories: &[History]) -> Vec<History> {
    histories.iter().map(|h| h.iter().map(|&(ts, r)| (crate::util::day_bounds(ts).0, r)).collect()).collect()
}

fn for_each_day_spaced(histories: &[History], already_by_day: bool, mut f: impl FnMut(i64)) {
    let day_of = |ts: i64| if already_by_day { ts } else { crate::util::day_bounds(ts).0 };
    for h in histories {
        let Some(&(first_ts, _)) = h.first() else { continue };
        let mut last_day = day_of(first_ts);
        for &(ts, _) in &h[1..] {
            let day = day_of(ts);
            if ((day - last_day) as f64 / DAY).round() >= 1.0 {
                f(day);
            }
            last_day = day;
        }
    }
}

/// Number of predictable reviews (on a later learning day than the previous one) in the histories.
pub fn countable_reviews(histories: &[History]) -> usize {
    let mut count = 0usize;
    for_each_day_spaced(histories, false, |_| count += 1);
    count
}

/// Calendar span in learning days between the earliest review (of an item with at least one
/// day-spaced review) and the latest day-spaced review.
pub fn history_span_days(histories: &[History]) -> usize {
    let (mut min_day, mut max_day): (Option<i64>, Option<i64>) = (None, None);
    for h in histories {
        let Some(&(first_ts, _)) = h.first() else { continue };
        let first_day = crate::util::day_bounds(first_ts).0;
        let mut last_day = first_day;
        for &(ts, _) in &h[1..] {
            let day = crate::util::day_bounds(ts).0;
            if ((day - last_day) as f64 / DAY).round() >= 1.0 {
                min_day = Some(min_day.map_or(first_day, |m| m.min(first_day)));
                max_day = Some(max_day.map_or(day, |m| m.max(day)));
            }
            last_day = day;
        }
    }
    match (min_day, max_day) {
        (Some(lo), Some(hi)) if hi > lo => ((hi - lo) as f64 / DAY).round().max(0.0) as usize,
        _ => 0,
    }
}

#[derive(Debug, Clone)]
pub struct Fit {
    pub w: [f64; PARAMS],
    /// Mean log loss on held-out future reviews with the default and the fitted weights.
    pub loss_default: f64,
    pub loss_fitted: f64,
}

impl Fit {
    /// Only adopt fitted weights if they beat defaults on held-out reviews by at least 1 %.
    pub fn better(&self) -> bool {
        self.loss_fitted.is_finite() && self.loss_default.is_finite() && self.loss_fitted < self.loss_default * 0.99
    }
}

fn optimize_window(
    histories: &[History],
    start: &[f64; PARAMS],
    profile: &Profile,
    active: &[usize],
    max_ts: i64,
) -> [f64; PARAMS] {
    // Equivalent to ~16 pseudo-reviews of prior confidence per parameter in [0, 1] space
    // (log-scaled for initial stabilities w[0..4] so multiplicative changes regularise evenly).
    const PRIOR_STRENGTH: f64 = 16.0;
    let n_train = replay_window(histories, &W, profile, i64::MIN, max_ts).1.max(1) as f64;

    let to_w = |u: &[f64; PARAMS]| -> [f64; PARAMS] {
        let mut w = W;
        for &i in active {
            let ui = u[i].clamp(0.0, 1.0);
            w[i] = if i < 4 {
                (LO[i].ln() + ui * (HI[i].ln() - LO[i].ln())).exp()
            } else {
                LO[i] + ui * (HI[i] - LO[i])
            };
        }
        // Initial stabilities must not decrease from Again to Easy.
        for i in 1..4 {
            w[i] = w[i].max(w[i - 1]);
        }
        w
    };
    let scale = |w: &[f64; PARAMS]| -> [f64; PARAMS] {
        std::array::from_fn(|i| {
            if i < 4 {
                ((w[i].clamp(LO[i], HI[i]).ln() - LO[i].ln()) / (HI[i].ln() - LO[i].ln())).clamp(0.0, 1.0)
            } else {
                ((w[i] - LO[i]) / (HI[i] - LO[i])).clamp(0.0, 1.0)
            }
        })
    };
    let prior = scale(&W);
    let objective = |u: &[f64; PARAMS]| -> f64 {
        let (loss, _) = replay_window(histories, &to_w(u), profile, i64::MIN, max_ts);
        let penalty: f64 = active.iter().map(|&i| (u[i] - prior[i]).powi(2)).sum::<f64>() * PRIOR_STRENGTH;
        (loss + penalty) / n_train
    };

    // Adam with central-difference gradients on active parameters only, with convergence early-exit.
    let mut u = scale(start);
    let (mut m, mut v) = ([0.0f64; PARAMS], [0.0f64; PARAMS]);
    let (lr, b1, b2, eps, h) = (0.015, 0.9, 0.999, 1e-8, 1e-4);
    let mut flat_steps = 0u32;
    for step in 1..=200 {
        let mut grad = [0.0f64; PARAMS];
        for &i in active {
            let (mut up, mut down) = (u, u);
            up[i] = (u[i] + h).min(1.0);
            down[i] = (u[i] - h).max(0.0);
            let span = up[i] - down[i];
            if span > 0.0 {
                grad[i] = (objective(&up) - objective(&down)) / span;
            }
        }
        let mut max_delta = 0.0f64;
        for &i in active {
            m[i] = b1 * m[i] + (1.0 - b1) * grad[i];
            v[i] = b2 * v[i] + (1.0 - b2) * grad[i] * grad[i];
            let (mh, vh) = (m[i] / (1.0 - b1.powi(step)), v[i] / (1.0 - b2.powi(step)));
            let next = (u[i] - lr * mh / (vh.sqrt() + eps)).clamp(0.0, 1.0);
            max_delta = max_delta.max((next - u[i]).abs());
            u[i] = next;
        }
        if step >= 25 && max_delta < 1e-4 {
            flat_steps += 1;
            if flat_steps >= 5 {
                break;
            }
        } else {
            flat_steps = 0;
        }
    }
    to_w(&u)
}

/// Fits FSRS-6 weights to `histories`, starting from `start`, under `profile`'s scheduling rules.
///
/// Validates chronologically on the newest ~20 % of day-spaced reviews (no temporal leakage). When
/// `reviews < FULL_FIT_REVIEWS`, only the 6 core weights are optimised to avoid overfitting; once
/// validation beats the defaults, the final weights are refitted on 100 % of reviews.
pub fn fit(histories: &[History], start: &[f64; PARAMS], profile: &Profile) -> Fit {
    let span = history_span_days(histories);
    let histories = by_day(histories);
    let mut review_days: Vec<i64> = Vec::new();
    for_each_day_spaced(&histories, true, |day| review_days.push(day));
    let total = review_days.len();
    if total < 5 || span < MIN_SPAN_DAYS {
        return Fit { w: *start, loss_default: f64::NAN, loss_fitted: f64::NAN };
    }
    review_days.sort_unstable();
    let split_idx = (total * 4) / 5;
    let split_ts = review_days[split_idx];

    let all_indices: [usize; PARAMS] = std::array::from_fn(|i| i);
    let active: &[usize] = if total >= FULL_FIT_REVIEWS { &all_indices } else { &CORE_INDICES };

    // If all day-spaced reviews fall on a single day, fall back to an item-based 80/20 split.
    let (loss_default, loss_fitted) = {
        let (sum_d, n_test) = replay_window(&histories, &W, profile, split_ts, i64::MAX);
        let (_, n_train) = replay_window(&histories, &W, profile, i64::MIN, split_ts);
        if n_train > 0 && n_test > 0 {
            let val_w = optimize_window(&histories, start, profile, active, split_ts);
            let (sum_f, _) = replay_window(&histories, &val_w, profile, split_ts, i64::MAX);
            (sum_d / n_test as f64, sum_f / n_test as f64)
        } else {
            let train: Vec<History> = histories.iter().enumerate().filter(|(i, _)| i % 5 != 4).map(|(_, h)| h.clone()).collect();
            let test: Vec<History> = histories.iter().enumerate().filter(|(i, _)| i % 5 == 4).map(|(_, h)| h.clone()).collect();
            let val_w = optimize_window(&train, start, profile, active, i64::MAX);
            let (sum_d, n_t) = replay_window(&test, &W, profile, i64::MIN, i64::MAX);
            let (sum_f, _) = replay_window(&test, &val_w, profile, i64::MIN, i64::MAX);
            if n_t == 0 { (f64::NAN, f64::NAN) } else { (sum_d / n_t as f64, sum_f / n_t as f64) }
        }
    };

    let w = if loss_fitted.is_finite() && loss_default.is_finite() && loss_fitted < loss_default * 0.99 {
        optimize_window(&histories, start, profile, active, i64::MAX)
    } else {
        *start
    };
    Fit { w, loss_default, loss_fitted }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn new_card() -> Memory {
        Memory::default()
    }

    fn after_with(m: &Memory, rating: u8, at: i64, p: &Profile) -> (Scheduled, Memory) {
        let s = schedule(m, rating, at, p);
        (
            s,
            Memory {
                state: s.state,
                stability: s.stability,
                difficulty: s.difficulty,
                last_review: Some(at),
                pre_lapse_s: s.pre_lapse_s,
                pre_lapse_d: s.pre_lapse_d,
            },
        )
    }

    fn after(m: &Memory, rating: u8, at: i64) -> (Scheduled, Memory) {
        after_with(m, rating, at, &TOPIC)
    }

    #[test]
    fn scheduling_profiles_and_fuzzing() {
        use chrono::{Local, TimeZone};
        let at = |d: u32, h: u32, m: u32| Local.with_ymd_and_hms(2026, 11, d, h, m, 0).unwrap().timestamp();
        let card = |last: i64| Memory { state: REVIEW, stability: 2.0, difficulty: 5.0, last_review: Some(last), ..Default::default() };
        let midnight_now = at(23, 0, 27);
        // Across midnight counts as one learning day; same day stays short-term; learning steps keep minutes.
        let across = schedule(&card(at(22, 21, 43)), 3, midnight_now, &TOPIC);
        let full_day = schedule(&card(midnight_now - 86_400), 3, midnight_now, &TOPIC);
        assert_eq!(across.due, full_day.due);
        assert!((across.stability - full_day.stability).abs() < 1e-9);
        assert!(schedule(&card(at(23, 0, 5)), 3, midnight_now, &TOPIC).stability < full_day.stability);
        let learn = Memory { state: LEARN, ..card(at(22, 23, 59)) };
        assert_eq!(schedule(&learn, 1, at(23, 0, 9), &TOPIC).state, LEARN);

        // New topic steps, graduation, interval growth, and Easy differences between TOPIC and FORM.
        let dues: Vec<i64> = (1..=4).map(|r| schedule(&new_card(), r, NOW, &TOPIC).due).collect();
        assert!(dues.windows(2).all(|w| w[0] <= w[1]), "{dues:?}");
        let (good, m) = after(&new_card(), 3, NOW);
        assert_eq!((good.state, good.due), (LEARN, NOW + 10 * MIN));
        let (first, m) = after(&m, 3, good.due);
        assert_eq!(first.state, REVIEW);
        assert!(first.due - good.due >= 2 * DAY as i64);
        let (second, _) = after(&m, 3, first.due);
        assert!(second.stability > first.stability && second.due - first.due > first.due - good.due);

        let (again, m2) = after(&new_card(), 1, NOW);
        assert_eq!((again.state, again.due - NOW), (LEARN, TOPIC.learn_steps[0]));
        let (again2, _) = after(&m2, 1, again.due);
        assert_eq!((again2.state, again2.due - again.due), (LEARN, TOPIC.learn_steps[0]));

        let topic_easy = schedule(&new_card(), 4, NOW, &TOPIC);
        let form_easy = schedule(&new_card(), 4, NOW, &FORM);
        assert_eq!((topic_easy.state, form_easy.state), (REVIEW, REVIEW));
        assert!((2..=4).contains(&((topic_easy.due - NOW) / 86_400)));
        assert!((form_easy.due - NOW) / 86_400 >= 6);

        // Distinct TOPIC vs FORM profiles and max-interval caps.
        assert_eq!(schedule(&new_card(), 1, NOW, &FORM).due - NOW, MIN);
        assert_eq!(schedule(&new_card(), 1, NOW, &TOPIC).due - NOW, 3 * MIN);
        let mature = Memory { state: REVIEW, stability: 30.0, difficulty: 5.0, last_review: Some(NOW), ..Default::default() };
        let at_30 = NOW + 30 * 86_400;
        assert!(schedule(&mature, 3, at_30, &FORM).due < schedule(&mature, 3, at_30, &TOPIC).due);
        let strong = Memory { stability: 2_000.0, ..mature };
        assert_eq!(schedule(&strong, 3, at_30, &TOPIC).due - at_30, 180 * 86_400);
        assert_eq!(schedule(&strong, 3, at_30, &FORM).due - at_30, 365 * 86_400);

        // Fuzzing and load-balanced day selection.
        let short = Scheduled {
            state: REVIEW, stability: 1.0, difficulty: 5.0, due: NOW + 2 * 86_400, lapse: false, pre_lapse_s: 0.0, pre_lapse_d: 0.0,
        };
        assert_eq!(fuzz_balanced(&short, NOW, 7, |_| 99), short.due);
        let long = Scheduled { due: NOW + 40 * 86_400, ..short };
        assert_eq!(fuzz_range(&long, NOW), 2);
        let target_day = crate::util::day_bounds(long.due + 2 * 86_400).0;
        assert_eq!(crate::util::day_bounds(fuzz_balanced(&long, NOW, 42, |d| if d == target_day { 0 } else { 50 })).0, target_day);
        let ideal_day = crate::util::day_bounds(long.due).0;
        let (mut earlier, mut later) = (0, 0);
        for seed in 0..64 {
            let picked = fuzz_balanced(&long, NOW, seed, |d| if d == ideal_day { 10 } else { 0 });
            if picked < long.due { earlier += 1; } else if picked > long.due { later += 1; }
        }
        assert!(earlier > 10 && later > 10, "tie-breaking should be symmetric: earlier={earlier}, later={later}");
    }

    #[test]
    fn lapses_recovery_and_same_day_damping() {
        // Topic lapse enters RELEARN with pre-lapse recovery, monotonic follow-up intervals, and 45% recovery on Good.
        let m = Memory { state: REVIEW, stability: 60.0, difficulty: 5.0, last_review: Some(NOW), ..Default::default() };
        let t_lapse = NOW + 60 * 86_400;
        let (lapsed, m_relearn) = after(&m, 1, t_lapse);
        assert!(lapsed.lapse && lapsed.state == RELEARN && lapsed.stability < 5.0);
        assert_eq!(lapsed.due, t_lapse + TOPIC.relearn_secs);
        assert!((lapsed.pre_lapse_s - 60.0).abs() < 1e-9 && (lapsed.pre_lapse_d - 5.0).abs() < 1e-9);
        let dues: Vec<i64> = (1..=4).map(|r| schedule(&m_relearn, r, lapsed.due, &TOPIC).due).collect();
        assert!(dues[0] <= dues[1] && dues[1] < dues[2] && dues[2] < dues[3], "{dues:?}");

        let (grad_good, _) = after(&m_relearn, 3, lapsed.due);
        assert_eq!(grad_good.state, REVIEW);
        assert!((grad_good.stability - 27.0).abs() < 1e-6);
        assert_eq!((grad_good.pre_lapse_s, grad_good.pre_lapse_d), (0.0, 0.0));
        assert!((grad_good.difficulty - next_difficulty(&W, 5.0, 2.0)).abs() < 1e-9);

        let (grad_easy, _) = after(&m_relearn, 4, lapsed.due);
        assert!(grad_easy.stability > grad_good.stability && grad_easy.stability < 40.0);

        // Topics above max_interval_days step back relative to max_interval_days.
        let maxed = Memory { state: REVIEW, stability: 500.0, difficulty: 5.0, last_review: Some(NOW), ..Default::default() };
        let (lapsed_max, m_max) = after(&maxed, 1, NOW + 180 * 86_400);
        let (grad_max, _) = after(&m_max, 3, lapsed_max.due);
        assert!((grad_max.stability - TOPIC.max_interval_days * TOPIC.lapse_recovery).abs() < 1e-6);

        // Cross-day follow-up still recovers on Good, not on Hard.
        let t_later = t_lapse + 2 * 86_400;
        assert!((after(&m_relearn, 3, t_later).0.stability - 27.0).abs() < 1e-6);
        assert!(after(&m_relearn, 2, t_later).0.stability < 10.0);

        // Failing or rating Hard on the follow-up forfeits recovery and drops to full lapse stability.
        let (confirmed, m_confirmed) = after(&m_relearn, 1, lapsed.due);
        assert!(!confirmed.lapse && confirmed.state == RELEARN && confirmed.pre_lapse_s == 0.0);
        assert!(after(&m_confirmed, 3, confirmed.due).0.stability < 5.0);
        let (hard, m_hard) = after(&m_relearn, 2, lapsed.due);
        assert!(hard.state == RELEARN && hard.pre_lapse_s == 0.0 && after(&m_hard, 3, hard.due).0.stability < 5.0);

        // FORM never recovers pre-lapse stability; repeated same-day relearn misses avoid stability/difficulty collapse.
        let (f_lapsed, f_relearn) = after_with(&m, 1, t_lapse, &FORM);
        assert!(f_lapsed.pre_lapse_s == 0.0 && after_with(&f_relearn, 3, f_lapsed.due, &FORM).0.stability < 5.0);
        let m5 = Memory { state: REVIEW, stability: 5.0, difficulty: 5.0, last_review: Some(NOW), ..Default::default() };
        let mut t = NOW + 5 * 86_400;
        let (fl, mut cur) = after_with(&m5, 1, t, &FORM);
        assert_eq!(
            (schedule(&cur, 1, fl.due, &FORM).due - fl.due, schedule(&cur, 2, fl.due, &FORM).due - fl.due),
            (FORM.relearn_secs, FORM.relearn_secs * 2)
        );
        for _ in 0..8 {
            t += FORM.relearn_secs;
            cur = after_with(&cur, 1, t, &FORM).1;
        }
        assert!(cur.stability >= W[0] - 1e-9 && cur.difficulty < 9.7);

        // FSRS-6 same-day damping and retrievability(S, S) == 0.9.
        assert!(schedule(&m5, 3, NOW + 3600, &TOPIC).stability >= 5.0);
        assert!(schedule(&m5, 2, NOW + 3600, &TOPIC).stability < 5.0);
        assert!(schedule(&Memory { stability: 120.0, ..m5 }, 3, NOW + 3600, &TOPIC).stability >= 120.0);
        assert!((retrievability(15.0, 15.0, &W) - 0.9).abs() < 1e-9);

        // Repeated day-to-day lapses never collapse stability below W[0], and Easy on a REVIEW card
        // always advances past Good (never stuck on 1 day when Good is 1 day).
        let mut hard_card = Memory { state: REVIEW, stability: 0.25, difficulty: 9.5, last_review: Some(NOW), ..Default::default() };
        let mut day_t = NOW;
        for _ in 0..5 {
            day_t += 86_400;
            let (lapsed, m_rel) = after_with(&hard_card, 1, day_t, &FORM);
            assert!(lapsed.stability >= W[0] - 1e-9, "lapsed stability collapsed to {}", lapsed.stability);
            (_, hard_card) = after_with(&m_rel, 3, lapsed.due, &FORM);
        }
        let next_day = day_t + 86_400;
        let good_next = schedule(&hard_card, 3, next_day, &FORM);
        let easy_next = schedule(&hard_card, 4, next_day, &FORM);
        assert!(easy_next.due >= good_next.due + 86_400, "Easy must beat Good by >= 1d: good={}, easy={}", good_next.due - next_day, easy_next.due - next_day);
    }

    #[test]
    fn replay_and_fitting_learn_from_history() {
        // `replay_window` matches step-by-step `schedule()` on both recovered and confirmed lapses, and `countable_reviews` matches.
        let day0 = crate::util::day_bounds(NOW).0 + 12 * 3600;
        let step_at = |d: i64, mins: i64| day0 + d * 86_400 + mins * 60;
        let h_recovered: History = vec![
            (step_at(0, 0), 3), (step_at(0, 10), 3), (step_at(30, 0), 3),
            (step_at(90, 0), 1), (step_at(90, 10), 3), (step_at(120, 0), 3),
        ];
        let h_confirmed: History = vec![
            (step_at(0, 0), 3), (step_at(0, 10), 3), (step_at(30, 0), 3),
            (step_at(90, 0), 1), (step_at(90, 10), 1), (step_at(90, 20), 3), (step_at(93, 0), 3),
        ];
        for h in [&h_recovered, &h_confirmed] {
            let mut m = new_card();
            let mut expected_loss = 0.0;
            let last_day = crate::util::day_bounds(h.last().unwrap().0).0;
            for &(ts, r) in h {
                if let Some(prev) = m.last_review {
                    let elapsed = crate::util::days_between(prev, ts) as f64;
                    if elapsed >= 1.0 && crate::util::day_bounds(ts).0 >= last_day {
                        let q = retrievability(elapsed, m.stability, &W).clamp(1e-4, 1.0 - 1e-4);
                        expected_loss -= if r > 1 { q.ln() } else { (1.0 - q).ln() };
                    }
                }
                (_, m) = after(&m, r, ts);
            }
            let (replayed, n) = replay_window(&by_day(std::slice::from_ref(h)), &W, &TOPIC, last_day, i64::MAX);
            assert_eq!(n, 1);
            assert!((replayed - expected_loss).abs() < 1e-9);
        }
        let mixed = vec![h_recovered, h_confirmed, vec![(NOW, 4)], vec![]];
        assert_eq!(countable_reviews(&mixed), replay_window(&by_day(&mixed), &W, &TOPIC, i64::MIN, i64::MAX).1);

        // Fitting on simulated weaker-memory history beats defaults and moves initial stabilities downward.
        let mut seed = 42u64;
        let mut rand = move || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut truth = W;
        for s0 in truth.iter_mut().take(4) {
            *s0 *= 0.35;
        }
        truth[8] -= 0.5;
        let truth_profile = Profile { w: truth, ..TOPIC };
        let mut histories = Vec::new();
        for item in 0..250 {
            let mut t = NOW + (item as i64 % 10) * 86_400;
            let (mut m, mut h) = (new_card(), Vec::new());
            for _ in 0..6 {
                let rating = if m.state == NEW {
                    3
                } else {
                    let elapsed = (t - m.last_review.unwrap()) as f64 / DAY;
                    if rand() < retrievability(elapsed, m.stability.max(0.01), &truth) { 3 } else { 1 }
                };
                h.push((t, rating));
                let next = schedule(&m, rating, t, &truth_profile);
                let shown = schedule(&m, rating, t, &TOPIC);
                m = Memory {
                    state: next.state, stability: next.stability, difficulty: next.difficulty,
                    last_review: Some(t), pre_lapse_s: next.pre_lapse_s, pre_lapse_d: next.pre_lapse_d,
                };
                t = shown.due.max(t + 86_400);
            }
            histories.push(h);
        }
        assert!(countable_reviews(&histories) >= FULL_FIT_REVIEWS);
        assert!(history_span_days(&histories) >= MIN_SPAN_DAYS);
        let f = fit(&histories, &W, &TOPIC);
        assert!(f.better(), "fitted {:.4} vs default {:.4}", f.loss_fitted, f.loss_default);
        assert!(f.w[2] < W[2]);
        assert!(is_valid_weights(&f.w));

        // Short calendar spans (< MIN_SPAN_DAYS) refuse fitting even with many reviews, and
        // degenerate collapsed weights (e.g. w[0]=0.01, w[8]=0.45) fail validation.
        let short_span: Vec<History> = (0..100)
            .map(|i| vec![(NOW + (i % 3) * 86_400, 1), (NOW + (i % 3 + 1) * 86_400, 3), (NOW + (i % 3 + 2) * 86_400, 1)])
            .collect();
        assert!(countable_reviews(&short_span) >= MIN_REVIEWS && history_span_days(&short_span) < MIN_SPAN_DAYS);
        assert!(!fit(&short_span, &W, &FORM).better());
        let mut bad = W;
        bad[0] = 0.01;
        bad[8] = 0.45;
        assert!(!is_valid_weights(&bad));
    }
}
