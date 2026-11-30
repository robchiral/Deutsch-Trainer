use std::hash::{BuildHasher, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{Local, TimeDelta, TimeZone};

/// Learning day rolls over at midnight (day-spaced reviews due from 00:00; minute steps use exact time).
const DAY_ROLLOVER_HOUR: u32 = 0;

/// Seconds in a week (weekly review, level estimate).
pub const WEEK: i64 = 7 * 86_400;

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn learning_date(ts: i64) -> chrono::NaiveDate {
    let local = Local.timestamp_opt(ts, 0).single().unwrap_or_else(Local::now);
    (local - TimeDelta::hours(DAY_ROLLOVER_HOUR as i64)).date_naive()
}

fn learning_midnight(d: chrono::NaiveDate) -> Option<i64> {
    d.and_hms_opt(DAY_ROLLOVER_HOUR, 0, 0)
        .and_then(|naive| Local.from_local_datetime(&naive).earliest())
        .map(|dt| dt.timestamp())
}

/// Start and end (unix seconds) of the learning day containing `ts`, in local time.
/// Uses the next local midnight so 23 h / 25 h DST transition days stay accurate.
pub fn day_bounds(ts: i64) -> (i64, i64) {
    let date = learning_date(ts);
    let start = learning_midnight(date).unwrap_or(ts - 86_400);
    let end = date.succ_opt().and_then(learning_midnight).unwrap_or(start + 86_400);
    (start, end)
}

/// Start (unix seconds) of the local learning day `offset_days` from the day containing `ts`.
pub fn day_offset(ts: i64, offset_days: i64) -> i64 {
    learning_midnight(learning_date(ts) + TimeDelta::days(offset_days)).unwrap_or(day_bounds(ts).0 + offset_days * 86_400)
}

/// Learning days between two times (like Anki): yesterday 21:43 → today 0:27 is one day.
pub fn days_between(earlier: i64, later: i64) -> i64 {
    (((day_bounds(later).0 - day_bounds(earlier).0) as f64 / 86_400.0).round() as i64).max(0)
}

/// Uniform-ish random index in `0..n` (n > 0), using std's randomly keyed hasher.
pub fn rand_below(n: usize) -> usize {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    (h.finish() % n.max(1) as u64) as usize
}

pub fn pick<T: Copy>(items: &[T]) -> T {
    items[rand_below(items.len())]
}

/// Deterministic FNV-1a hash of an identifier plus an integer salt (e.g. day start or timestamp).
pub fn stable_hash(id: &str, salt: i64) -> u64 {
    id.bytes()
        .chain(salt.to_le_bytes())
        .fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}
