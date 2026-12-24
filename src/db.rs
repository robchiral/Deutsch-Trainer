use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::curriculum::{Curriculum, LEVELS};
use crate::fsrs;
use crate::prompts::ErrorItem;

/// Free-production attempt kinds (shared by targeted error practice and level estimation).
pub const FREE_KINDS_SQL: &str = "('talk', 'translate', 'drill')";

const SCHEMA_VERSION: i64 = 7;

const TABLES_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS cards (
    item_id TEXT PRIMARY KEY,
    state INTEGER NOT NULL DEFAULT 0,
    due INTEGER,
    stability REAL NOT NULL DEFAULT 0,
    difficulty REAL NOT NULL DEFAULT 0,
    reps INTEGER NOT NULL DEFAULT 0,
    lapses INTEGER NOT NULL DEFAULT 0,
    last_review INTEGER,
    introduced_at INTEGER,
    priority INTEGER NOT NULL DEFAULT 0,
    suspended INTEGER NOT NULL DEFAULT 0,
    pre_lapse_s REAL NOT NULL DEFAULT 0,
    pre_lapse_d REAL NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS exercises (
    id INTEGER PRIMARY KEY,
    item_id TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    payload TEXT NOT NULL,
    served_at INTEGER,
    answered_at INTEGER
);
CREATE TABLE IF NOT EXISTS attempts (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    ref_id INTEGER NOT NULL,
    item_id TEXT,
    created_at INTEGER NOT NULL,
    answer TEXT NOT NULL,
    feedback TEXT NOT NULL,
    rating INTEGER,
    correct INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS errors (
    id INTEGER PRIMARY KEY,
    attempt_id INTEGER NOT NULL REFERENCES attempts(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    tag TEXT NOT NULL,
    wrong TEXT NOT NULL,
    correct TEXT NOT NULL,
    explanation TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS improvements (
    id INTEGER PRIMARY KEY,
    attempt_id INTEGER NOT NULL REFERENCES attempts(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    original TEXT NOT NULL,
    better TEXT NOT NULL,
    why TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS error_targets (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    category TEXT NOT NULL,
    tag TEXT NOT NULL,
    focus TEXT NOT NULL,
    wrong TEXT NOT NULL,
    right TEXT NOT NULL,
    explanation TEXT NOT NULL,
    source_kind TEXT NOT NULL,
    source_id INTEGER NOT NULL,
    source_created_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    exercise TEXT,
    previous_prompts TEXT NOT NULL DEFAULT '[]',
    attempts INTEGER NOT NULL DEFAULT 0,
    hits INTEGER NOT NULL DEFAULT 1,
    last_tried_at INTEGER,
    cleared_at INTEGER,
    dismissed_at INTEGER
);
CREATE TABLE IF NOT EXISTS error_curation_log (
    kind TEXT NOT NULL,
    source_id INTEGER NOT NULL,
    curated_at INTEGER NOT NULL,
    target_id INTEGER,
    PRIMARY KEY (kind, source_id)
);
CREATE TABLE IF NOT EXISTS passages (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    source TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS chunks (
    id INTEGER PRIMARY KEY,
    passage_id INTEGER NOT NULL REFERENCES passages(id) ON DELETE CASCADE,
    idx INTEGER NOT NULL,
    german TEXT NOT NULL,
    english TEXT NOT NULL,
    done_at INTEGER,
    glosses TEXT
);
CREATE TABLE IF NOT EXISTS llm_calls (
    ts INTEGER NOT NULL,
    model TEXT NOT NULL,
    requests INTEGER NOT NULL DEFAULT 1,
    tokens INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS conversations (
    id INTEGER PRIMARY KEY,
    created_at INTEGER NOT NULL,
    scenario TEXT NOT NULL,
    cefr TEXT NOT NULL,
    messages TEXT NOT NULL,
    summary TEXT,
    setup TEXT
);
CREATE TABLE IF NOT EXISTS level_estimates (
    id INTEGER PRIMARY KEY,
    created_at INTEGER NOT NULL,
    result TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS vocab (
    id INTEGER PRIMARY KEY,
    en TEXT NOT NULL,
    de TEXT NOT NULL COLLATE NOCASE UNIQUE,
    satz TEXT NOT NULL,
    antworten TEXT NOT NULL,
    hinweis TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    archived_at INTEGER,
    quelle TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS phrase_log (
    kind TEXT NOT NULL,
    source_id INTEGER NOT NULL,
    vocab_id INTEGER,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (kind, source_id)
);
CREATE TABLE IF NOT EXISTS phrase_rejects (
    de TEXT PRIMARY KEY COLLATE NOCASE,
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS review_log (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    target TEXT NOT NULL,
    ts INTEGER NOT NULL,
    rating INTEGER NOT NULL,
    attempt_id INTEGER
);
CREATE TABLE IF NOT EXISTS review_undo (
    attempt_id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    target TEXT NOT NULL,
    snapshot TEXT,
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS form_cards (
    form_id TEXT PRIMARY KEY,
    state INTEGER NOT NULL DEFAULT 0,
    due INTEGER,
    stability REAL NOT NULL DEFAULT 0,
    difficulty REAL NOT NULL DEFAULT 0,
    reps INTEGER NOT NULL DEFAULT 0,
    lapses INTEGER NOT NULL DEFAULT 0,
    last_review INTEGER,
    introduced_at INTEGER,
    priority INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS bank_seen (
    exercise_id TEXT PRIMARY KEY,
    seen INTEGER NOT NULL DEFAULT 0,
    correct INTEGER NOT NULL DEFAULT 0,
    last_seen INTEGER,
    last_correct INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS bank_alternatives (
    id INTEGER PRIMARY KEY,
    exercise_id TEXT NOT NULL,
    response TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS stubborn (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    target TEXT NOT NULL,
    prep TEXT,
    previous_prompts TEXT NOT NULL DEFAULT '[]',
    rounds INTEGER NOT NULL DEFAULT 0,
    practiced_at INTEGER,
    dismissed_at INTEGER,
    UNIQUE (kind, target)
);
"#;

const INDEXES_SCHEMA: &str = r#"
CREATE INDEX IF NOT EXISTS exercises_item ON exercises(item_id);
CREATE INDEX IF NOT EXISTS exercises_open ON exercises(item_id) WHERE answered_at IS NULL;
CREATE INDEX IF NOT EXISTS attempts_created ON attempts(created_at, kind, correct);
CREATE INDEX IF NOT EXISTS attempts_kind_ref ON attempts(kind, ref_id);
CREATE INDEX IF NOT EXISTS attempts_kind_created ON attempts(kind, created_at);
CREATE INDEX IF NOT EXISTS attempts_form_wrong ON attempts(created_at, json_extract(feedback, '$.form_id')) WHERE kind = 'form' AND correct = 0;
CREATE INDEX IF NOT EXISTS errors_created ON errors(created_at);
CREATE INDEX IF NOT EXISTS errors_attempt ON errors(attempt_id);
CREATE INDEX IF NOT EXISTS errors_tag_created ON errors(tag, created_at, attempt_id);
CREATE INDEX IF NOT EXISTS improvements_created ON improvements(created_at);
CREATE INDEX IF NOT EXISTS improvements_attempt ON improvements(attempt_id);
CREATE INDEX IF NOT EXISTS error_targets_open ON error_targets(cleared_at, dismissed_at, source_created_at);
CREATE INDEX IF NOT EXISTS error_targets_source_created ON error_targets(source_created_at);
CREATE INDEX IF NOT EXISTS error_targets_source ON error_targets(source_kind, source_id);
CREATE INDEX IF NOT EXISTS error_curation_log_at ON error_curation_log(curated_at);
CREATE INDEX IF NOT EXISTS chunks_passage ON chunks(passage_id, idx);
CREATE INDEX IF NOT EXISTS llm_calls_ts ON llm_calls(ts, model, requests, tokens);
CREATE INDEX IF NOT EXISTS vocab_quelle ON vocab(quelle COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS review_log_target ON review_log(kind, target, ts, rating);
CREATE INDEX IF NOT EXISTS review_log_attempt ON review_log(attempt_id) WHERE attempt_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS review_undo_created ON review_undo(created_at);
CREATE INDEX IF NOT EXISTS form_cards_due ON form_cards(due) WHERE state <> 0 AND due IS NOT NULL;
"#;

pub fn open(path: &str) -> Result<Connection> {
    if path != ":memory:"
        && let Some(parent) = std::path::Path::new(path).parent().filter(|p| !p.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.set_prepared_statement_cache_capacity(64);
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA temp_store = MEMORY;
         PRAGMA foreign_keys = ON;
         PRAGMA cache_size = -16000;
         PRAGMA mmap_size = 67108864;
         PRAGMA journal_size_limit = 8388608;",
    )?;
    let user_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let had_log: bool = conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'review_log'", [], |r| r.get(0))?;
    let had_improvements: bool =
        conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'improvements'", [], |r| r.get(0))?;
    conn.execute_batch(TABLES_SCHEMA)?;
    if user_version < SCHEMA_VERSION || !had_log || !had_improvements {
        migrate_usage(&conn)?;
        migrate_attempt_correct(&conn)?;
        if !had_log {
            backfill_review_log(&conn)?;
        }
        if !had_improvements || user_version < 3 {
            backfill_improvements(&conn)?;
        }
        // Columns added after initial schema (for older databases and restored backups):
        add_column(&conn, "chunks", "glosses", "TEXT")?;
        add_column(&conn, "conversations", "setup", "TEXT")?;
        add_column(&conn, "vocab", "archived_at", "INTEGER")?;
        add_column(&conn, "vocab", "quelle", "TEXT NOT NULL DEFAULT ''")?;
        add_column(&conn, "vocab", "auto_at", "INTEGER")?;
        add_column(&conn, "cards", "pre_lapse_s", "REAL NOT NULL DEFAULT 0")?;
        add_column(&conn, "cards", "pre_lapse_d", "REAL NOT NULL DEFAULT 0")?;
        add_column(&conn, "error_targets", "hits", "INTEGER NOT NULL DEFAULT 1")?;
        add_column(&conn, "error_curation_log", "target_id", "INTEGER")?;
        if user_version < 1 {
            // Drop superseded narrow indexes once so covering indexes replace them.
            conn.execute_batch(
                "DROP INDEX IF EXISTS attempts_created;
                 DROP INDEX IF EXISTS errors_tag;
                 DROP INDEX IF EXISTS llm_calls_model_ts;
                 DROP INDEX IF EXISTS llm_calls_ts;
                 DROP INDEX IF EXISTS review_log_target;",
            )?;
        }
        if user_version < 5 {
            migrate_fsrs_v5(&conn)?;
        }
        if user_version < 7 {
            migrate_writing_v7(&conn)?;
        }
        if user_version < SCHEMA_VERSION {
            conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
    }
    conn.execute_batch(INDEXES_SCHEMA)?;
    prune_stale(&conn, crate::util::now());
    conn.execute_batch("PRAGMA optimize=0x10002;")?;
    Ok(conn)
}

/// Prunes expired cache, log, and undo entries on startup.
fn prune_stale(conn: &Connection, now: i64) {
    let day_start = crate::util::day_bounds(now).0;
    let _ = with_tx(conn, || {
        conn.execute("DELETE FROM llm_calls WHERE ts < ?1", [now - 90 * 86_400])?;
        conn.execute("DELETE FROM error_curation_log WHERE curated_at < ?1", [now - 30 * 86_400])?;
        conn.execute("DELETE FROM review_undo WHERE created_at < ?1", [now - 86_400])?;
        // Skipped questions only serve to keep new ones different.
        conn.execute("DELETE FROM conversations WHERE scenario = 'uebersprungen' AND created_at < ?1", [now - 60 * 86_400])?;
        conn.execute(
            "DELETE FROM exercises WHERE answered_at IS NULL AND (created_at < ?1 OR (created_at < ?2 AND json_extract(payload, '$.follow_up') IS NOT NULL))",
            params![now - crate::util::WEEK, day_start],
        )?;
        conn.execute(
            "UPDATE error_targets SET exercise = NULL WHERE exercise IS NOT NULL AND (cleared_at IS NOT NULL OR dismissed_at IS NOT NULL)",
            [],
        )?;
        conn.execute(
            "DELETE FROM error_targets WHERE COALESCE(cleared_at, dismissed_at, source_created_at) < ?1",
            [now - 60 * 86_400],
        )?;
        Ok(())
    });
}

/// Copies a database of an older version to the backups before `open` changes its schema.
pub fn backup_before_upgrade(path: &str) -> Result<Option<std::path::PathBuf>> {
    if path == ":memory:" || !std::path::Path::new(path).exists() {
        return Ok(None);
    }
    let conn = Connection::open(path)?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version >= SCHEMA_VERSION || !has_table(&conn, "attempts")? {
        return Ok(None);
    }
    backup_timestamped_snapshot(&conn, path, "vor-update")
}

/// Runs planner optimization and checkpoints the WAL on clean shutdown.
pub fn shutdown(conn: &Connection) {
    let _ = conn.execute_batch("PRAGMA optimize; PRAGMA wal_checkpoint(TRUNCATE);");
}

struct Savepoint<'a> {
    conn: &'a Connection,
    committed: bool,
}

impl Drop for Savepoint<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let _ = self.conn.execute_batch("ROLLBACK TO sp; RELEASE sp;");
        }
    }
}

/// Runs `f` inside a nested-safe, panic-safe SQLite savepoint so multi-statement writes commit atomically.
pub fn with_tx<T>(conn: &Connection, f: impl FnOnce() -> Result<T>) -> Result<T> {
    conn.execute_batch("SAVEPOINT sp")?;
    let mut sp = Savepoint { conn, committed: false };
    let v = f()?;
    conn.execute_batch("RELEASE sp")?;
    sp.committed = true;
    Ok(v)
}

/// Adds a column that older databases lack; true if it was added.
fn add_column(conn: &Connection, table: &str, column: &str, decl: &str) -> Result<bool> {
    let has: bool = conn.query_row("SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2", params![table, column], |r| r.get(0))?;
    if !has {
        conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"))?;
    }
    Ok(!has)
}

fn has_table(conn: &Connection, name: &str) -> Result<bool> {
    Ok(conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1", [name], |r| r.get(0))?)
}

/// Scenes of the first conversations, which were fixed in the code instead of stored: (id, title, scene, partner).
const FIXED_SCENES: [(&str, &str, &str, &str); 3] = [
    ("frei", "Freies Gespräch", "A relaxed chat between friends about the learner's day and life.", "eine Bekannte"),
    ("arzt", "Arzttermin vereinbaren", "The learner calls a doctor's practice to make an appointment and describes symptoms.", "Arztpraxis, Anmeldung"),
    ("film", "Über einen Film sprechen", "Two friends talk about a film or series one of them saw recently.", "ein Freund, der Filme liebt"),
];

/// A graded text from the former Schreiben tables.
struct OldText {
    id: i64,
    created_at: i64,
    title: String,
    task: String,
    text: String,
    cefr: String,
    feedback: serde_json::Value,
}

/// Stores an old text as a finished conversation (task → text with its correction → comment) and points its attempts there.
fn move_old_text(conn: &Connection, kind: &str, t: OldText) -> Result<()> {
    use serde_json::json;
    let attempt: Option<i64> = conn.query_row("SELECT MAX(id) FROM attempts WHERE kind = ?1 AND ref_id = ?2", params![kind, t.id], |r| r.get(0))?;
    let list = |key: &str| t.feedback[key].as_array().cloned().unwrap_or_default();
    let mut feedback = json!({ "corrected": t.feedback["corrected"].as_str().unwrap_or(&t.text), "errors": list("errors"), "better": "" });
    if let Some(id) = attempt {
        feedback["attempt_id"] = json!(id);
    }
    let field = |v: &serde_json::Value, key: &str| v[key].as_str().unwrap_or_default().trim().to_string();
    let mut focus: Vec<String> = list("improvements")
        .iter()
        .map(|i| format!("„{}“ → „{}“: {}", field(i, "original"), field(i, "better"), field(i, "why")))
        .collect();
    let model = field(&t.feedback, "model");
    if !model.is_empty() {
        focus.push(format!("Musterfassung: {model}"));
    }
    conn.execute(
        "INSERT INTO conversations (created_at, scenario, cefr, messages, summary, setup) VALUES (?1, 'text', ?2, ?3, ?4, ?5)",
        params![
            t.created_at,
            if t.cefr.is_empty() { "B2" } else { &t.cefr },
            json!([{ "role": "partner", "text": t.task }, { "role": "learner", "text": t.text, "feedback": feedback }]).to_string(),
            json!({ "summary": field(&t.feedback, "comment"), "focus": focus, "phrases": [] }).to_string(),
            json!({ "title": t.title, "context": "", "scenario": "Written exercise: answer the task in the first message.", "role": "", "opening": t.task }).to_string(),
        ],
    )?;
    conn.execute("UPDATE attempts SET kind = 'talk', ref_id = ?3 WHERE kind = ?1 AND ref_id = ?2", params![kind, t.id, conn.last_insert_rowid()])?;
    Ok(())
}

/// Version 7: Schreiben and Gespräch became one page, Lesen is gone. Old texts move into `conversations`; their attempts,
/// errors and suggestions stay. Saved articles, lookups, feeds and leftovers of older versions are dropped.
fn migrate_writing_v7(conn: &Connection) -> Result<()> {
    with_tx(conn, || {
        for (id, title, scene, role) in FIXED_SCENES {
            conn.execute(
                "UPDATE conversations SET setup = json_object('title', ?2, 'context', '', 'scenario', ?3, 'role', ?4, 'opening', '')
                 WHERE setup IS NULL AND scenario = ?1",
                params![id, title, scene, role],
            )?;
        }
        if has_table(conn, "writings")? {
            add_column(conn, "writings", "cefr", "TEXT NOT NULL DEFAULT ''")?;
            add_column(conn, "writings", "source", "TEXT NOT NULL DEFAULT ''")?;
            let mut stmt = conn.prepare("SELECT id, created_at, title, task, source, text, cefr, feedback FROM writings ORDER BY created_at, id")?;
            let rows = stmt.query_map([], |r| {
                let (task, source): (String, String) = (r.get(3)?, r.get(4)?);
                Ok(OldText {
                    id: r.get(0)?,
                    created_at: r.get(1)?,
                    title: r.get(2)?,
                    task: [task, source].into_iter().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join("\n\n"),
                    text: r.get(5)?,
                    cefr: r.get(6)?,
                    feedback: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default(),
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?.into_iter().try_for_each(|t| move_old_text(conn, "write", t))?;
        }
        if has_table(conn, "sentence_tasks")? {
            let mut stmt = conn.prepare(
                "SELECT id, created_at, title, task, answer, cefr, COALESCE(feedback, '{}') FROM sentence_tasks
                 WHERE TRIM(COALESCE(answer, '')) <> '' ORDER BY created_at, id",
            )?;
            let rows = stmt.query_map([], |r| {
                let task: serde_json::Value = serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default();
                let field = |key: &str| task[key].as_str().unwrap_or_default().trim().to_string();
                let chunks: Vec<&str> = task["chunks"].as_array().into_iter().flatten().filter_map(|c| c.as_str()).collect();
                let labelled = |label: &str, s: String| if s.is_empty() { s } else { format!("{label}: {s}") };
                Ok(OldText {
                    id: r.get(0)?,
                    created_at: r.get(1)?,
                    title: r.get(2)?,
                    task: [field("prompt"), field("source"), labelled("Satzanfang", field("starter")), labelled("Ausdrücke", chunks.join(" · "))]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                    text: r.get(4)?,
                    cefr: r.get(5)?,
                    feedback: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or_default(),
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?.into_iter().try_for_each(|t| move_old_text(conn, "sentence", t))?;
        }
        // Attempts whose text was deleted (and reactions to articles) keep their errors and counts.
        conn.execute("UPDATE attempts SET kind = 'talk', ref_id = 0 WHERE kind IN ('write', 'sentence', 'read')", [])?;
        conn.execute_batch(
            "DROP TABLE IF EXISTS writings;
             DROP TABLE IF EXISTS sentence_tasks;
             DROP TABLE IF EXISTS readings;
             DROP TABLE IF EXISTS weekly_reviews;
             DROP TABLE IF EXISTS ai_cache;
             UPDATE settings SET value = json_remove(value, '$.article_sources') WHERE key = 'settings';",
        )?;
        let unused: bool = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('vocab') WHERE name = 'chunk_id'", [], |r| r.get(0))?;
        if unused {
            conn.execute_batch("ALTER TABLE vocab DROP COLUMN chunk_id")?;
        }
        Ok(())
    })
}

/// Discards premature or degenerate FSRS fits (e.g. from <21 days of reviews or pre-v5 linear
/// optimiser runs that collapsed `w[0..2]` / `w[8]`), heals any cards whose stability was crushed
/// by those weights via `review_log` replay (never pulling due dates earlier), and lifts any
/// active cards whose stability collapsed below `fsrs::W[0]`.
fn migrate_fsrs_v5(conn: &Connection) -> Result<()> {
    let has_settings: bool = conn.query_row("SELECT COUNT(*) FROM settings WHERE key = 'settings'", [], |r| r.get(0))?;
    with_tx(conn, || {
        let mut settings = if has_settings { get_settings(conn)? } else { Settings::default() };
        let mut settings_changed = false;
        for (kind, log_kind) in [("topic", "card"), ("form", "form")] {
            let fit = if kind == "topic" { &settings.fsrs_topic } else { &settings.fsrs_form };
            let Some(f) = fit else { continue };
            let histories = review_histories(conn, log_kind)?;
            let bad = !fsrs::is_valid_weights(&f.w) || fsrs::history_span_days(&histories) < fsrs::MIN_SPAN_DAYS;
            if !bad {
                continue;
            }
            if kind == "topic" {
                settings.fsrs_topic = None;
            } else {
                settings.fsrs_form = None;
            }
            settings_changed = true;
            conn.execute("DELETE FROM settings WHERE key = ?1", [format!("fsrs_attempt_{kind}")])?;
            let profile = if kind == "topic" { settings.topic_profile() } else { settings.form_profile() };
            heal_crushed_cards(conn, log_kind, &profile)?;
        }
        if settings_changed {
            put_settings(conn, &settings)?;
        }
        // Lift any active card whose stability collapsed below a freshly failed new card.
        conn.execute("UPDATE cards SET stability = ?1 WHERE state <> 0 AND stability > 0 AND stability < ?1", [fsrs::W[0]])?;
        conn.execute("UPDATE form_cards SET stability = ?1 WHERE state <> 0 AND stability > 0 AND stability < ?1", [fsrs::W[0]])?;
        Ok(())
    })
}

fn heal_crushed_cards(conn: &Connection, log_kind: &str, profile: &fsrs::Profile) -> Result<()> {
    let rows: Vec<(String, i64, Option<i64>, f64, f64, i64)> = if log_kind == "form" {
        let mut stmt = conn.prepare(
            "SELECT fc.form_id, fc.state, fc.due, fc.stability, fc.difficulty, COALESCE(fc.introduced_at, v.created_at, 0)
             FROM form_cards fc
             LEFT JOIN vocab v ON fc.form_id = 'wortschatz:' || v.id
             WHERE fc.state <> 0",
        )?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
            .collect::<rusqlite::Result<_>>()?
    } else {
        let mut stmt = conn.prepare("SELECT item_id, state, due, stability, difficulty, COALESCE(introduced_at, 0) FROM cards WHERE state <> 0")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut log_stmt = conn.prepare("SELECT ts, rating FROM review_log WHERE kind = ?1 AND target = ?2 AND ts >= ?3 ORDER BY ts")?;
    let (table, key) = undo_table(log_kind);
    let update_review = format!("UPDATE {table} SET stability = ?2, difficulty = ?3, due = ?4 WHERE {key} = ?1");
    let update_step = format!("UPDATE {table} SET stability = ?2, difficulty = ?3 WHERE {key} = ?1");
    let mut upd_rev = conn.prepare(&update_review)?;
    let mut upd_step = conn.prepare(&update_step)?;
    for (id, state, due, stability, difficulty, since) in rows {
        let hist: fsrs::History = log_stmt
            .query_map(params![log_kind, &id, since], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?.clamp(1, 4) as u8)))?
            .collect::<rusqlite::Result<_>>()?;
        let Some(replayed) = fsrs::replay_history(&hist, profile) else { continue };
        if replayed.stability <= stability {
            continue;
        }
        let healed_d = if difficulty > 0.0 { difficulty.min(replayed.difficulty) } else { replayed.difficulty };
        if state == fsrs::REVIEW {
            let healed_due = due.map_or(replayed.due, |d| d.max(replayed.due));
            upd_rev.execute(params![id, replayed.stability, healed_d, healed_due])?;
        } else {
            upd_step.execute(params![id, replayed.stability, healed_d])?;
        }
    }
    Ok(())
}

/// Older versions kept no review log: rebuild it from rated topic attempts and form answers.
fn backfill_review_log(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "INSERT INTO review_log (kind, target, ts, rating, attempt_id)
             SELECT 'card', item_id, created_at, rating, id FROM attempts
             WHERE rating IS NOT NULL AND item_id IS NOT NULL AND kind IN ('bank', 'drill');
         INSERT INTO review_log (kind, target, ts, rating, attempt_id)
             SELECT 'form', json_extract(feedback, '$.form_id'), created_at, json_extract(feedback, '$.rating'), id FROM attempts
             WHERE kind = 'form' AND json_extract(feedback, '$.rating') IS NOT NULL;",
    )?;
    Ok(())
}

/// Backfills `improvements` from legacy `attempts.feedback` JSON (`improvements`, back-translation `comparison`, and Schreiben `better`).
fn backfill_improvements(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare(
        "SELECT a.id, a.created_at, a.feedback FROM attempts a
         WHERE (json_array_length(json_extract(a.feedback, '$.improvements')) > 0
                OR json_array_length(json_extract(a.feedback, '$.comparison')) > 0
                OR length(trim(COALESCE(json_extract(a.feedback, '$.better'), ''))) > 0)
           AND NOT EXISTS (SELECT 1 FROM improvements i WHERE i.attempt_id = a.id)",
    )?;
    let rows: Vec<(i64, i64, String)> =
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
    with_tx(conn, || {
        for (attempt_id, created_at, raw) in &rows {
            if let Ok(fb) = serde_json::from_str::<serde_json::Value>(raw) {
                store_improvements(conn, *attempt_id, &fb, *created_at)?;
            }
        }
        Ok(())
    })
}

/// Older versions derived "correct" from the feedback JSON on every query; store it once instead.
fn migrate_attempt_correct(conn: &Connection) -> Result<()> {
    add_column(conn, "bank_seen", "last_correct", "INTEGER NOT NULL DEFAULT 1")?;
    if add_column(conn, "attempts", "correct", "INTEGER NOT NULL DEFAULT 0")? {
        conn.execute_batch(
            "UPDATE attempts SET correct = CASE WHEN kind = 'bank' THEN json_extract(feedback, '$.verdict') = 'richtig'
                 ELSE COALESCE(json_array_length(json_extract(feedback, '$.errors')), 0) = 0 END;",
        )?;
    }
    Ok(())
}

/// Older versions counted requests per (quota day, model) in `llm_usage`; move them over.
fn migrate_usage(conn: &Connection) -> Result<()> {
    let old: bool = conn
        .query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'llm_usage'", [], |_| Ok(()))
        .optional()?
        .is_some();
    if old {
        conn.execute_batch(
            "INSERT INTO llm_calls (ts, model, requests) SELECT day * 86400 + 8 * 3600, model, requests FROM llm_usage;
             DROP TABLE llm_usage;",
        )?;
    }
    Ok(())
}

pub fn sync_cards(conn: &Connection, cur: &Curriculum) -> Result<()> {
    with_tx(conn, || {
        let mut stmt = conn.prepare_cached("INSERT OR IGNORE INTO cards (item_id) VALUES (?1)")?;
        for item in &cur.items {
            stmt.execute([&item.id])?;
        }
        Ok(())
    })
}

// ---------- settings ----------

/// Phrase cards: Sol finds the literal translations that Terra misses (`PROBE_ONLY=ausdruecke`); nobody waits for it.
pub const DEFAULT_CARD_MODEL: &str = "chatgpt:gpt-6.2-sol#reasoning=high";

/// Ordered by grading accuracy on `examples/probe.rs`, then availability. OpenAI is skipped once
/// its daily token budget is used up; ERNIE (Baidu) and Groq run outside Google's capacity pool.
pub const DEFAULT_MODELS: [&str; 5] = [
    "openai:gpt-6-luna#reasoning=low",
    "gemini:gemini-3.5-flash-lite",
    "openrouter:baidu/ernie-5.5-flash-preview:free",
    "groq:qwen/qwen3.8-27b",
    "gemini:gemini-3.1-flash-lite",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub new_per_day: u32,
    /// Daily new forms limit.
    pub new_forms_per_day: u32,
    pub levels: Vec<String>,
    /// Standard model chain, tried in order (later entries are fallbacks).
    pub models: Vec<String>,
    /// Model that writes phrase cards and daily sentences in the background (the chain's first model is the fallback).
    pub card_model: String,
    /// Daily token budgets keyed by provider ("openai") or base model spec ("openai:gpt-6-luna").
    /// A model is skipped once its budget is (nearly) used up; the window resets at midnight UTC
    /// (Pacific time for Gemini).
    pub token_budgets: BTreeMap<String, u64>,
    /// Target recall probability (higher = shorter intervals).
    pub retention_topic: f64,
    pub retention_form: f64,
    /// Maximum review interval in days.
    pub max_interval_topic: u32,
    pub max_interval_form: u32,
    /// Insert a short forms round every N grammar tasks in Üben (0 = off).
    pub forms_every: u32,
    /// AI tasks in Üben: "off", "exhausted", "sometimes", or "often".
    pub ai_in_practice: String,
    /// Text-to-speech playback rate (1.0 = normal).
    pub speech_rate: f64,
    /// Number of daily backups to keep, and whether to mirror to iCloud Drive.
    pub backups_keep: u32,
    pub icloud_backup: bool,
    /// Scheduler weights fitted to the learner's own reviews (None = FSRS defaults).
    pub fsrs_topic: Option<FsrsFit>,
    pub fsrs_form: Option<FsrsFit>,
    /// Extra new topics/forms unlocked for today only (stored under settings key "extra_new").
    #[serde(skip)]
    pub extra_new: u32,
    #[serde(skip)]
    pub extra_new_forms: u32,
}

/// Result of fitting the scheduler to the learner's history (see `fsrs::fit`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FsrsFit {
    pub w: Vec<f64>,
    pub fitted_at: i64,
    pub reviews: usize,
    pub loss_default: f64,
    pub loss_fitted: f64,
}

impl Settings {
    fn profile(base: fsrs::Profile, fit: &Option<FsrsFit>, retention: f64, max_days: u32) -> fsrs::Profile {
        let base = fsrs::Profile { retention, max_interval_days: max_days as f64, ..base };
        match fit
            .as_ref()
            .filter(|f| fsrs::is_valid_weights(&f.w))
            .and_then(|f| <[f64; fsrs::PARAMS]>::try_from(f.w.as_slice()).ok())
        {
            Some(w) => fsrs::Profile { w, ..base },
            None => base,
        }
    }

    /// Clamps user-submitted settings to valid ranges.
    pub fn clamp(&mut self) {
        self.retention_topic = self.retention_topic.clamp(0.80, 0.97);
        self.retention_form = self.retention_form.clamp(0.80, 0.97);
        self.max_interval_topic = self.max_interval_topic.clamp(30, 3650);
        self.max_interval_form = self.max_interval_form.clamp(30, 3650);
        self.forms_every = self.forms_every.min(30);
        if !["off", "exhausted", "sometimes", "often"].contains(&self.ai_in_practice.as_str()) {
            self.ai_in_practice = "sometimes".into();
        }
        self.speech_rate = self.speech_rate.clamp(0.6, 1.4);
        self.backups_keep = self.backups_keep.clamp(1, 365);
    }

    /// Today's effective new topic limit (base + extra).
    pub fn topic_limit(&self) -> u32 {
        self.new_per_day + self.extra_new
    }

    /// Today's effective new form limit (base + extra).
    pub fn form_limit(&self) -> u32 {
        self.new_forms_per_day + self.extra_new_forms
    }

    /// Scheduling profile for grammar topics, with personal weights if they have been fitted.
    pub fn topic_profile(&self) -> fsrs::Profile {
        Self::profile(fsrs::TOPIC, &self.fsrs_topic, self.retention_topic, self.max_interval_topic)
    }

    /// Scheduling profile for forms, with personal weights if they have been fitted.
    pub fn form_profile(&self) -> fsrs::Profile {
        Self::profile(fsrs::FORM, &self.fsrs_form, self.retention_form, self.max_interval_form)
    }
}

impl Default for Settings {
    fn default() -> Self {
        let models = std::env::var("MODELS")
            .ok()
            .map(|m| m.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect::<Vec<_>>())
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| DEFAULT_MODELS.iter().map(|m| m.to_string()).collect());
        Self {
            new_per_day: 10,
            new_forms_per_day: 15,
            levels: LEVELS.iter().map(|l| l.to_string()).collect(),
            models,
            card_model: DEFAULT_CARD_MODEL.into(),
            token_budgets: BTreeMap::from([("openai".to_string(), 950_000)]),
            retention_topic: fsrs::TOPIC.retention,
            retention_form: fsrs::FORM.retention,
            max_interval_topic: fsrs::TOPIC.max_interval_days as u32,
            max_interval_form: fsrs::FORM.max_interval_days as u32,
            forms_every: 6,
            ai_in_practice: "sometimes".into(),
            speech_rate: 1.0,
            backups_keep: 14,
            icloud_backup: true,
            fsrs_topic: None,
            fsrs_form: None,
            extra_new: 0,
            extra_new_forms: 0,
        }
    }
}

pub fn get_settings(conn: &Connection) -> Result<Settings> {
    let mut stmt = conn.prepare_cached("SELECT key, value FROM settings WHERE key IN ('settings', 'extra_new')")?;
    let (mut raw_settings, mut raw_extra): (Option<String>, Option<String>) = (None, None);
    for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (k, v) = row?;
        if k == "settings" {
            raw_settings = Some(v);
        } else if k == "extra_new" {
            raw_extra = Some(v);
        }
    }
    let mut s: Settings = raw_settings.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let (topics, forms) = parse_extra_new(raw_extra.as_deref(), crate::util::now());
    s.extra_new = topics;
    s.extra_new_forms = forms;
    Ok(s)
}

fn parse_extra_new(raw: Option<&str>, now: i64) -> (u32, u32) {
    let v: serde_json::Value = raw.and_then(|r| serde_json::from_str(r).ok()).unwrap_or_default();
    if v["day"].as_i64() != Some(crate::util::day_bounds(now).0) {
        return (0, 0);
    }
    (v["topics"].as_u64().unwrap_or(0) as u32, v["forms"].as_u64().unwrap_or(0) as u32)
}

/// Extra new topics/forms granted for the current learning day.
fn extra_new_today(conn: &Connection, now: i64) -> Result<(u32, u32)> {
    let raw: Option<String> = conn
        .prepare_cached("SELECT value FROM settings WHERE key = 'extra_new'")?
        .query_row([], |r| r.get(0))
        .optional()?;
    Ok(parse_extra_new(raw.as_deref(), now))
}

/// Grants additional new topics/forms for today.
pub fn add_extra_new(conn: &Connection, topics: u32, forms: u32, now: i64) -> Result<()> {
    let (t, f) = extra_new_today(conn, now)?;
    let v = serde_json::json!({ "day": crate::util::day_bounds(now).0, "topics": t + topics, "forms": f + forms });
    conn.execute(
        "INSERT INTO settings (key, value) VALUES ('extra_new', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [v.to_string()],
    )?;
    Ok(())
}

pub fn put_settings(conn: &Connection, s: &Settings) -> Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES ('settings', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [serde_json::to_string(s)?],
    )?;
    Ok(())
}

// ---------- cards ----------

#[derive(Debug, Clone)]
pub struct Card {
    pub item_id: String,
    pub state: i64,
    pub due: Option<i64>,
    pub stability: f64,
    pub difficulty: f64,
    pub reps: i64,
    pub lapses: i64,
    pub last_review: Option<i64>,
    pub introduced_at: Option<i64>,
    pub priority: i64,
    pub suspended: bool,
    pub pre_lapse_s: f64,
    pub pre_lapse_d: f64,
}

impl Card {
    pub fn memory(&self) -> fsrs::Memory {
        fsrs::Memory {
            state: self.state,
            stability: self.stability,
            difficulty: self.difficulty,
            last_review: self.last_review,
            pre_lapse_s: self.pre_lapse_s,
            pre_lapse_d: self.pre_lapse_d,
        }
    }
}

const CARD_COLS: &str =
    "item_id, state, due, stability, difficulty, reps, lapses, last_review, introduced_at, priority, suspended, pre_lapse_s, pre_lapse_d";

fn card_from_row(r: &rusqlite::Row) -> rusqlite::Result<Card> {
    Ok(Card {
        item_id: r.get(0)?,
        state: r.get(1)?,
        due: r.get(2)?,
        stability: r.get(3)?,
        difficulty: r.get(4)?,
        reps: r.get(5)?,
        lapses: r.get(6)?,
        last_review: r.get(7)?,
        introduced_at: r.get(8)?,
        priority: r.get(9)?,
        suspended: r.get::<_, i64>(10)? != 0,
        pre_lapse_s: r.get(11)?,
        pre_lapse_d: r.get(12)?,
    })
}

pub fn all_cards(conn: &Connection) -> Result<HashMap<String, Card>> {
    let mut stmt = conn.prepare_cached(&format!("SELECT {CARD_COLS} FROM cards"))?;
    let rows = stmt.query_map([], card_from_row)?;
    let mut map = HashMap::new();
    for c in rows {
        let c = c?;
        map.insert(c.item_id.clone(), c);
    }
    Ok(map)
}

pub fn get_card(conn: &Connection, item_id: &str) -> Result<Option<Card>> {
    Ok(conn
        .prepare_cached(&format!("SELECT {CARD_COLS} FROM cards WHERE item_id = ?1"))?
        .query_row([item_id], card_from_row)
        .optional()?)
}

pub fn save_review(conn: &Connection, card: &Card, s: &fsrs::Scheduled, now: i64) -> Result<()> {
    conn.prepare_cached(
        "UPDATE cards SET state = ?2, due = ?3, stability = ?4, difficulty = ?5, reps = reps + 1,
            lapses = lapses + ?6, last_review = ?7, introduced_at = COALESCE(introduced_at, ?7),
            pre_lapse_s = ?8, pre_lapse_d = ?9
         WHERE item_id = ?1",
    )?
    .execute(params![
        card.item_id, s.state, s.due, s.stability, s.difficulty, s.lapse as i64, now, s.pre_lapse_s, s.pre_lapse_d
    ])?;
    Ok(())
}

// ---------- exercises ----------

pub struct Exercise {
    pub id: i64,
    pub item_id: String,
    pub payload: serde_json::Value,
}

fn exercise_from_row(r: &rusqlite::Row) -> rusqlite::Result<Exercise> {
    let raw: String = r.get(2)?;
    Ok(Exercise { id: r.get(0)?, item_id: r.get(1)?, payload: serde_json::from_str(&raw).unwrap_or_default() })
}

/// An unanswered normal review exercise for this item (excludes follow-ups; prefers one already on screen).
pub fn open_exercise(conn: &Connection, item_id: &str) -> Result<Option<Exercise>> {
    Ok(conn
        .prepare_cached(
            "SELECT id, item_id, payload FROM exercises WHERE item_id = ?1 AND answered_at IS NULL
             AND json_extract(payload, '$.follow_up') IS NULL ORDER BY served_at IS NULL, id LIMIT 1",
        )?
        .query_row([item_id], exercise_from_row)
        .optional()?)
}

pub fn has_open_exercise(conn: &Connection, item_id: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached(
            "SELECT 1 FROM exercises WHERE item_id = ?1 AND answered_at IS NULL AND json_extract(payload, '$.follow_up') IS NULL LIMIT 1",
        )?
        .query_row([item_id], |_| Ok(()))
        .optional()?
        .is_some())
}

pub fn insert_exercise(conn: &Connection, item_id: &str, payload: &serde_json::Value, now: i64) -> Result<i64> {
    conn.prepare_cached("INSERT INTO exercises (item_id, created_at, payload) VALUES (?1, ?2, ?3)")?
        .execute(params![item_id, now, payload.to_string()])?;
    Ok(conn.last_insert_rowid())
}

pub fn get_exercise(conn: &Connection, id: i64) -> Result<Option<Exercise>> {
    Ok(conn
        .prepare_cached("SELECT id, item_id, payload FROM exercises WHERE id = ?1")?
        .query_row([id], exercise_from_row)
        .optional()?)
}

pub fn mark_served(conn: &Connection, id: i64, now: i64) -> Result<()> {
    conn.prepare_cached("UPDATE exercises SET served_at = COALESCE(served_at, ?2) WHERE id = ?1")?
        .execute(params![id, now])?;
    Ok(())
}

pub fn mark_answered(conn: &Connection, id: i64, now: i64) -> Result<()> {
    conn.prepare_cached("UPDATE exercises SET answered_at = COALESCE(answered_at, ?2) WHERE id = ?1")?
        .execute(params![id, now])?;
    Ok(())
}

/// An unanswered follow-up task (after a miss) for this topic, created since `since` (prefers one already on screen).
pub fn open_follow_up(conn: &Connection, item_id: &str, since: i64) -> Result<Option<Exercise>> {
    Ok(conn
        .prepare_cached(
            "SELECT id, item_id, payload FROM exercises WHERE item_id = ?1 AND answered_at IS NULL AND created_at >= ?2
             AND json_extract(payload, '$.follow_up') IS NOT NULL ORDER BY served_at IS NULL, id DESC LIMIT 1",
        )?
        .query_row(params![item_id, since], exercise_from_row)
        .optional()?)
}

/// The topic passed after all: unanswered follow-up tasks are no longer needed.
pub fn discard_follow_ups(conn: &Connection, item_id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM exercises WHERE item_id = ?1 AND answered_at IS NULL AND json_extract(payload, '$.follow_up') IS NOT NULL",
        [item_id],
    )?;
    Ok(())
}

/// How often `target` (`kind` = `'card'` or `'form'`) was rated "Nochmal" since `since`.
pub fn misses_since(conn: &Connection, kind: &str, target: &str, since: i64) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM review_log WHERE kind = ?1 AND target = ?2 AND rating = 1 AND ts >= ?3",
        params![kind, target, since],
        |r| r.get(0),
    )?)
}

pub fn recent_prompts(conn: &Connection, item_id: &str, limit: usize) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT payload FROM exercises WHERE item_id = ?1 ORDER BY id DESC LIMIT ?2")?;
    let rows = stmt.query_map(params![item_id, limit as i64], |r| r.get::<_, String>(0))?;
    Ok(rows
        .filter_map(|r| r.ok())
        .filter_map(|p| serde_json::from_str::<serde_json::Value>(&p).ok())
        .filter_map(|v| {
            v["prompt"]
                .as_str()
                .or_else(|| v["exercise"]["text"].as_str().filter(|s| !s.is_empty()))
                .or_else(|| v["exercise"]["source"].as_str().filter(|s| !s.is_empty()))
                .or_else(|| v["exercise"]["solutions"][0].as_str().filter(|s| !s.is_empty()))
                .map(str::to_string)
        })
        .collect())
}

// ---------- attempts & errors ----------

/// Errors per tag since `since`: (tag, in free production and AI tasks, in the exercise bank). Forms are left out.
pub fn error_topic_counts(conn: &Connection, since: i64) -> Result<Vec<(String, i64, i64)>> {
    let mut stmt = conn.prepare(
        "SELECT e.tag, SUM(a.kind <> 'bank'), SUM(a.kind = 'bank') FROM errors e JOIN attempts a ON a.id = e.attempt_id
         WHERE e.created_at >= ?1 AND a.kind <> 'form' GROUP BY e.tag",
    )?;
    let rows = stmt.query_map([since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The learner's latest distinct errors with one topic (wrong → right), newest first.
pub fn recent_errors_for(conn: &Connection, tag: &str, limit: usize) -> Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT e.wrong, e.correct FROM errors e JOIN attempts a ON a.id = e.attempt_id
         WHERE e.tag = ?1 AND a.kind <> 'form' AND trim(e.wrong) <> '' GROUP BY e.wrong, e.correct ORDER BY MAX(e.id) DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![tag, limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub struct Attempt {
    pub id: i64,
    pub kind: String,
    /// Linked row id (`exercises`, `chunks`, `conversations`, `error_targets` or `stubborn`; 0 for `bank`/`form`).
    pub ref_id: i64,
    pub item_id: Option<String>,
    pub rating: Option<i64>,
    pub created_at: i64,
    pub answer: String,
    pub feedback: serde_json::Value,
}

#[allow(clippy::too_many_arguments)]
pub fn insert_attempt(
    conn: &Connection,
    kind: &str,
    ref_id: i64,
    item_id: Option<&str>,
    answer: &str,
    feedback: &serde_json::Value,
    correct: bool,
    now: i64,
) -> Result<i64> {
    conn.execute(
        "INSERT INTO attempts (kind, ref_id, item_id, created_at, answer, feedback, correct) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![kind, ref_id, item_id, now, answer, feedback.to_string(), correct],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn get_attempt(conn: &Connection, id: i64) -> Result<Option<Attempt>> {
    Ok(conn
        .query_row("SELECT id, kind, ref_id, item_id, rating, created_at, answer, feedback FROM attempts WHERE id = ?1", [id], |r| {
            Ok(Attempt {
                id: r.get(0)?,
                kind: r.get(1)?,
                ref_id: r.get(2)?,
                item_id: r.get(3)?,
                rating: r.get(4)?,
                created_at: r.get(5)?,
                answer: r.get(6)?,
                feedback: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default(),
            })
        })
        .optional()?)
}

/// Deletes an attempt's errors and improvements together with their open curated targets and curation log entries.
fn clear_attempt_findings(conn: &Connection, attempt_id: i64) -> Result<()> {
    for (kind, table) in [("error", "errors"), ("improvement", "improvements")] {
        let ids = format!("SELECT id FROM {table} WHERE attempt_id = ?1");
        conn.execute(
            &format!("DELETE FROM error_targets WHERE source_kind = ?2 AND cleared_at IS NULL AND source_id IN ({ids})"),
            params![attempt_id, kind],
        )?;
        conn.execute(&format!("DELETE FROM error_curation_log WHERE kind = ?2 AND source_id IN ({ids})"), params![attempt_id, kind])?;
        conn.execute(&format!("DELETE FROM {table} WHERE attempt_id = ?1"), [attempt_id])?;
    }
    Ok(())
}

/// Replaces an attempt's feedback, errors, and improvements (dated like the original attempt) without touching FSRS.
pub fn replace_attempt_feedback(conn: &Connection, attempt: &Attempt, feedback: &serde_json::Value, errors: &[ErrorItem]) -> Result<()> {
    with_tx(conn, || {
        conn.execute(
            "UPDATE attempts SET feedback = ?2, correct = ?3 WHERE id = ?1",
            params![attempt.id, feedback.to_string(), errors.is_empty()],
        )?;
        clear_attempt_findings(conn, attempt.id)?;
        store_errors(conn, attempt.id, errors, attempt.created_at)?;
        store_improvements(conn, attempt.id, feedback, attempt.created_at)
    })
}

/// Stores an AI recheck result on a bank attempt.
pub fn set_attempt_ai_check(conn: &Connection, attempt_id: i64, check: &serde_json::Value) -> Result<()> {
    conn.execute("UPDATE attempts SET feedback = json_set(feedback, '$.ai', json(?2)) WHERE id = ?1", params![attempt_id, check.to_string()])?;
    Ok(())
}

/// The attempt that stored an answer (e.g. one in Schreiben).
pub fn attempt_for(conn: &Connection, kind: &str, ref_id: i64) -> Result<Vec<(i64, String)>> {
    let mut stmt = conn.prepare("SELECT id, answer FROM attempts WHERE kind = ?1 AND ref_id = ?2 ORDER BY id")?;
    let rows = stmt.query_map(params![kind, ref_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Store an attempt's located errors for review/statistics without modifying FSRS schedules.
pub fn store_errors(conn: &Connection, attempt_id: i64, errors: &[ErrorItem], now: i64) -> Result<()> {
    let located: Vec<&ErrorItem> = errors.iter().filter(|e| !e.unlocated).collect();
    if located.is_empty() {
        return Ok(());
    }
    let mut stmt = conn.prepare_cached(
        "INSERT INTO errors (attempt_id, created_at, tag, wrong, correct, explanation) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    for e in located {
        stmt.execute(params![attempt_id, now, &e.tag, &e.wrong, &e.right, &e.explanation])?;
    }
    Ok(())
}

/// Extracts non-trivial idiomatic suggestions (`improvements`, back-translation `comparison`, Schreiben `better`) from feedback JSON.
fn extract_improvements(feedback: &serde_json::Value) -> Vec<crate::prompts::Improvement> {
    let mut out = Vec::new();
    if let Some(list) = feedback.get("improvements").and_then(|v| v.as_array()) {
        for v in list {
            let Ok(mut i) = serde_json::from_value::<crate::prompts::Improvement>(v.clone()) else {
                continue;
            };
            i.original = i.original.trim().to_string();
            i.better = i.better.trim().to_string();
            i.why = i.why.trim().to_string();
            if !i.original.is_empty() && !i.better.is_empty() && i.original != i.better {
                out.push(i);
            }
        }
    }
    if let Some(list) = feedback.get("comparison").and_then(|v| v.as_array()) {
        for v in list {
            let Ok(c) = serde_json::from_value::<crate::prompts::Comparison>(v.clone()) else {
                continue;
            };
            let original = c.learner.trim().to_string();
            let better = c.original.trim().to_string();
            let why = c.note.trim().to_string();
            if !better.is_empty() && original != better && (!original.is_empty() || !why.is_empty()) {
                out.push(crate::prompts::Improvement { original, better, why });
            }
        }
    }
    if let Some(better) = feedback.get("better").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
        let original = feedback.get("corrected").and_then(|v| v.as_str()).map(str::trim).unwrap_or_default();
        if !original.is_empty() && !better.eq_ignore_ascii_case(original) {
            out.push(crate::prompts::Improvement {
                original: original.to_string(),
                better: better.to_string(),
                why: "Natürlicher formuliert".into(),
            });
        }
    }
    out
}

/// Stores an attempt's idiomatic suggestions for review and error practice (never touches FSRS).
pub fn store_improvements(conn: &Connection, attempt_id: i64, feedback: &serde_json::Value, now: i64) -> Result<()> {
    let items = extract_improvements(feedback);
    if items.is_empty() {
        return Ok(());
    }
    let mut stmt = conn.prepare_cached(
        "INSERT INTO improvements (attempt_id, created_at, original, better, why) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for i in items {
        stmt.execute(params![attempt_id, now, i.original, i.better, i.why])?;
    }
    Ok(())
}

/// Active custom card IDs only (avoids loading text/JSON when only counts are needed).
pub fn vocab_active_ids(conn: &Connection) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare_cached("SELECT id FROM vocab WHERE archived_at IS NULL AND COALESCE(auto_at, 1) > 0")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Last auto-fit attempt `(ts, reviews)` for a profile (`"topic"` or `"form"`), persisted even when
/// default weights win so startup `auto_fit` respects its backoff interval instead of re-running every launch.
pub fn fsrs_fit_attempt(conn: &Connection, kind: &str) -> Result<Option<(i64, usize)>> {
    let key = format!("fsrs_attempt_{kind}");
    let raw: Option<String> = conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?;
    Ok(raw.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()).and_then(|v| {
        Some((v["ts"].as_i64()?, v["reviews"].as_u64()? as usize))
    }))
}

pub fn set_fsrs_fit_attempt(conn: &Connection, kind: &str, ts: i64, reviews: usize) -> Result<()> {
    let key = format!("fsrs_attempt_{kind}");
    let val = serde_json::json!({ "ts": ts, "reviews": reviews }).to_string();
    conn.execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)", params![key, val])?;
    Ok(())
}

// ---------- exercise bank ----------

/// Per bank exercise: `(last_seen, last_correct)` for a subset of exercise IDs.
pub fn bank_last_seen_for(conn: &Connection, ids: &[&str]) -> Result<HashMap<String, (i64, bool)>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = vec!["?"; ids.len()].join(",");
    let sql = format!("SELECT exercise_id, COALESCE(last_seen, 0), last_correct FROM bank_seen WHERE exercise_id IN ({placeholders})");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(ids.iter().copied()), |r| {
        Ok((r.get::<_, String>(0)?, (r.get::<_, i64>(1)?, r.get::<_, bool>(2)?)))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// ---------- forms ----------

#[derive(Debug, Clone, Copy, Default)]
pub struct FormCard {
    pub state: i64,
    pub due: Option<i64>,
    pub stability: f64,
    pub difficulty: f64,
    pub reps: i64,
    pub last_review: Option<i64>,
    pub introduced_at: Option<i64>,
    pub priority: i64,
}

impl FormCard {
    pub fn memory(&self) -> fsrs::Memory {
        fsrs::Memory {
            state: self.state,
            stability: self.stability,
            difficulty: self.difficulty,
            last_review: self.last_review,
            pre_lapse_s: 0.0,
            pre_lapse_d: 0.0,
        }
    }
}

fn form_card_from_row(r: &rusqlite::Row, offset: usize) -> rusqlite::Result<FormCard> {
    Ok(FormCard {
        state: r.get(offset)?,
        due: r.get(offset + 1)?,
        stability: r.get(offset + 2)?,
        difficulty: r.get(offset + 3)?,
        reps: r.get(offset + 4)?,
        last_review: r.get(offset + 5)?,
        introduced_at: r.get(offset + 6)?,
        priority: r.get(offset + 7)?,
    })
}

/// All tracked form cards (missing rows are new; priority applies only to new custom cards).
pub fn form_cards(conn: &Connection) -> Result<HashMap<String, FormCard>> {
    let mut stmt =
        conn.prepare_cached("SELECT form_id, state, due, stability, difficulty, reps, last_review, introduced_at, priority FROM form_cards")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, form_card_from_row(r, 1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn form_card(conn: &Connection, form_id: &str) -> Result<Option<FormCard>> {
    Ok(conn
        .prepare_cached("SELECT state, due, stability, difficulty, reps, last_review, introduced_at, priority FROM form_cards WHERE form_id = ?1")?
        .query_row([form_id], |r| form_card_from_row(r, 0))
        .optional()?)
}

/// Saves a form review; `introduce = true` counts against the daily new-form limit.
pub fn save_form_review(conn: &Connection, form_id: &str, s: &fsrs::Scheduled, now: i64, introduce: bool) -> Result<()> {
    let introduced = introduce.then_some(now);
    conn.prepare_cached(
        "INSERT INTO form_cards (form_id, state, due, stability, difficulty, reps, lapses, last_review, introduced_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, ?8)
         ON CONFLICT(form_id) DO UPDATE SET state = ?2, due = ?3, stability = ?4, difficulty = ?5, reps = reps + 1,
             lapses = lapses + ?6, last_review = ?7, introduced_at = COALESCE(introduced_at, ?8), priority = 0",
    )?
    .execute(params![form_id, s.state, s.due, s.stability, s.difficulty, s.lapse as i64, now, introduced])?;
    Ok(())
}

/// Load-balanced fuzzing: shifts `s.due` within FSRS's ±5 % fuzz window onto the day with the
/// fewest already-scheduled reviews in `table` (`"cards"` or `"form_cards"`).
pub fn balanced_due(conn: &Connection, table: &str, s: &fsrs::Scheduled, now: i64, seed: u64) -> Result<i64> {
    let range = fsrs::fuzz_range(s, now);
    if range == 0 {
        return Ok(s.due);
    }
    let from = crate::util::day_bounds(s.due - range * 86_400).0;
    let to = crate::util::day_bounds(s.due + range * 86_400).1;
    let sql = match table {
        "cards" => "SELECT due FROM cards WHERE state = 1 AND suspended = 0 AND due >= ?1 AND due < ?2",
        "form_cards" => "SELECT due FROM form_cards WHERE state = 1 AND due >= ?1 AND due < ?2",
        _ => anyhow::bail!("unbekannte Kartentabelle: {table}"),
    };
    let mut stmt = conn.prepare_cached(sql)?;
    let mut counts: HashMap<i64, u32> = HashMap::new();
    for due in stmt.query_map(params![from, to], |r| r.get::<_, i64>(0))? {
        let day = crate::util::day_bounds(due?).0;
        *counts.entry(day).or_insert(0) += 1;
    }
    Ok(fsrs::fuzz_balanced(s, now, seed, |day| counts.get(&day).copied().unwrap_or(0)))
}

/// Flags a newly created custom card so it queues ahead of regular new forms.
pub fn flag_form(conn: &Connection, form_id: &str) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO form_cards (form_id, priority) VALUES (?1, 1)
         ON CONFLICT(form_id) DO UPDATE SET priority = priority + 1",
    )?
    .execute([form_id])?;
    Ok(())
}

/// Creates `backups/<stem>-<tag>.db` if absent, prunes old backups, and mirrors to iCloud if enabled.
pub fn backup(conn: &Connection, db_path: &str, tag: &str) -> Result<Option<std::path::PathBuf>> {
    let s = get_settings(conn)?;
    backup_with(conn, db_path, tag, if s.icloud_backup { icloud_backup_dir() } else { None }, s.backups_keep as usize)
}

/// Writes a local `VACUUM INTO` snapshot while holding the DB lock (cleanup/iCloud run in `finish_backup`).
fn backup_snapshot(conn: &Connection, db_path: &str, tag: &str) -> Result<Option<std::path::PathBuf>> {
    let dir = backup_dir(db_path);
    let stem = db_stem(db_path);
    let target = dir.join(format!("{stem}-{tag}.db"));
    if target.exists() {
        return Ok(None);
    }
    std::fs::create_dir_all(&dir)?;
    conn.execute("VACUUM INTO ?1", [target.to_string_lossy().as_ref()])?;
    Ok(Some(target))
}

/// Creates a timestamped snapshot (`manuell`, `vor-reset`, `vor-restore`), disambiguating with milliseconds.
pub fn backup_timestamped_snapshot(conn: &Connection, db_path: &str, prefix: &str) -> Result<Option<std::path::PathBuf>> {
    let now = chrono::Local::now();
    let tag = now.format(&format!("%Y-%m-%d-{prefix}-%H%M%S")).to_string();
    match backup_snapshot(conn, db_path, &tag)? {
        Some(p) => Ok(Some(p)),
        None => {
            let tag_ms = now.format(&format!("%Y-%m-%d-{prefix}-%H%M%S-%3f")).to_string();
            backup_snapshot(conn, db_path, &tag_ms)
        }
    }
}

/// Prunes old backups and copies `target` to iCloud Drive outside the DB lock.
pub fn finish_backup(db_path: &str, target: &std::path::Path, keep: usize, icloud: bool) {
    finish_backup_with(db_path, target, if icloud { icloud_backup_dir() } else { None }, keep);
}

fn finish_backup_with(db_path: &str, target: &std::path::Path, cloud: Option<std::path::PathBuf>, keep: usize) {
    let dir = backup_dir(db_path);
    let stem = db_stem(db_path);
    let _ = prune_backups(&dir, stem, keep);
    // Mirror the DB snapshot to iCloud Drive if available (credentials stay local).
    if let Some(cloud) = cloud
        && std::fs::create_dir_all(&cloud).is_ok()
    {
        if let Err(e) = std::fs::copy(target, cloud.join(target.file_name().unwrap_or_default())) {
            eprintln!("Kopie nach iCloud Drive fehlgeschlagen: {e}");
        }
        prune_backups(&cloud, stem, keep).ok();
    }
}

fn backup_dir(db_path: &str) -> std::path::PathBuf {
    let path = std::path::Path::new(db_path);
    path.parent().unwrap_or(std::path::Path::new("")).join("backups")
}

fn db_stem(db_path: &str) -> &str {
    std::path::Path::new(db_path).file_stem().and_then(|s| s.to_str()).unwrap_or("deutsch")
}

fn backup_with(conn: &Connection, db_path: &str, tag: &str, cloud: Option<std::path::PathBuf>, keep: usize) -> Result<Option<std::path::PathBuf>> {
    let Some(target) = backup_snapshot(conn, db_path, tag)? else {
        return Ok(None);
    };
    finish_backup_with(db_path, &target, cloud, keep);
    Ok(Some(target))
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupInfo {
    pub name: String,
    pub source: String,
    pub modified: i64,
    pub size: u64,
}

/// Lists local and iCloud backups, newest first.
pub fn list_backups(db_path: &str) -> Result<Vec<BackupInfo>> {
    list_backups_in(db_path, icloud_backup_dir())
}

fn list_backups_in(db_path: &str, cloud: Option<std::path::PathBuf>) -> Result<Vec<BackupInfo>> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut scan = |dir: &std::path::Path, source: &str| {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for entry in rd.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
            if name.starts_with('.') || !name.ends_with(".db") || !seen.insert(name.clone()) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs() as i64);
            out.push(BackupInfo { name, source: source.to_string(), modified, size: meta.len() });
        }
    };
    scan(&backup_dir(db_path), "local");
    if let Some(cloud) = cloud {
        scan(&cloud, "icloud");
    }
    out.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| b.name.cmp(&a.name)));
    Ok(out)
}

/// Resolves a backup filename strictly inside the local or iCloud backup directory.
pub fn resolve_backup_path(db_path: &str, name: &str, source: &str) -> Result<std::path::PathBuf> {
    resolve_backup_path_in(db_path, name, source, icloud_backup_dir())
}

fn resolve_backup_path_in(db_path: &str, name: &str, source: &str, cloud: Option<std::path::PathBuf>) -> Result<std::path::PathBuf> {
    let clean = name.trim();
    let mut comps = std::path::Path::new(clean).components();
    let single_normal = matches!((comps.next(), comps.next()), (Some(std::path::Component::Normal(_)), None));
    if !single_normal || clean.starts_with('.') || !clean.ends_with(".db") {
        anyhow::bail!("Ungültiger Sicherungsname");
    }
    let dir = match source {
        "" | "local" => backup_dir(db_path),
        "icloud" => cloud.ok_or_else(|| anyhow::anyhow!("iCloud-Ordner nicht verfügbar"))?,
        _ => anyhow::bail!("Unbekannte Sicherungsquelle"),
    };
    let path = dir.join(clean);
    if !path.is_file() {
        anyhow::bail!("Sicherung nicht gefunden");
    }
    Ok(path)
}

fn remove_db_files(path: &std::path::Path) {
    let s = path.to_string_lossy();
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(format!("{s}-wal"));
    let _ = std::fs::remove_file(format!("{s}-shm"));
}

/// Validates a SQLite backup (integrity + required tables) and writes a clean copy via `VACUUM INTO`.
fn validate_and_stage(tmp_in: &std::path::Path, staged: &std::path::Path) -> Result<()> {
    let mut head = [0u8; 16];
    {
        use std::io::Read;
        let mut f = std::fs::File::open(tmp_in)?;
        if f.read_exact(&mut head).is_err() || &head != b"SQLite format 3\0" {
            anyhow::bail!("Keine gültige SQLite-Datenbank");
        }
    }
    let _ = std::fs::remove_file(staged);
    let src = Connection::open_with_flags(tmp_in, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    // Untrusted uploads must not execute schema-level triggers/views with elevated privileges.
    src.pragma_update(None, "trusted_schema", "OFF")?;
    let check: String = src.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if check != "ok" {
        anyhow::bail!("Sicherung ist beschädigt ({check})");
    }
    let tables: i64 = src.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('settings', 'cards', 'attempts', 'errors', 'vocab')",
        [],
        |r| r.get(0),
    )?;
    if tables < 5 {
        anyhow::bail!("Datei ist keine Deutsch-Trainer-Datenbank");
    }
    src.execute("VACUUM INTO ?1", [staged.to_string_lossy().as_ref()])?;
    Ok(())
}

fn stage_restore_via(db_path: &str, write_tmp: impl FnOnce(&std::path::Path) -> Result<()>) -> Result<std::path::PathBuf> {
    if db_path == ":memory:" {
        anyhow::bail!("In-Memory-Datenbank kann nicht wiederhergestellt werden");
    }
    let stamp = format!("{}-{}", std::process::id(), crate::util::now());
    let tmp_in = std::path::PathBuf::from(format!("{db_path}.restore-in-{stamp}.tmp"));
    let staged = std::path::PathBuf::from(format!("{db_path}.restore-staged-{stamp}.db"));
    let write_res = write_tmp(&tmp_in);
    let staged_res = write_res.and_then(|()| validate_and_stage(&tmp_in, &staged));
    remove_db_files(&tmp_in);
    if let Err(e) = staged_res {
        remove_db_files(&staged);
        return Err(e);
    }
    Ok(staged)
}

/// Validates a backup file and stages a clean copy outside the DB lock.
pub fn stage_restore_file(db_path: &str, src_path: &std::path::Path) -> Result<std::path::PathBuf> {
    stage_restore_via(db_path, |tmp| {
        std::fs::copy(src_path, tmp)?;
        Ok(())
    })
}

/// Validates uploaded SQLite bytes and stages a clean copy outside the DB lock.
pub fn stage_restore_bytes(db_path: &str, bytes: &[u8]) -> Result<std::path::PathBuf> {
    if bytes.len() < 16 || &bytes[..16] != b"SQLite format 3\0" {
        anyhow::bail!("Keine gültige SQLite-Datenbank");
    }
    stage_restore_via(db_path, |tmp| {
        std::fs::write(tmp, bytes)?;
        Ok(())
    })
}

/// Atomically swaps in a staged DB after taking a safety backup; returns `(safety_path, keep, icloud)`.
pub fn swap_staged_db(
    conn: &mut Connection,
    db_path: &str,
    staged: &std::path::Path,
    cur: &Curriculum,
    form_ids: &[&str],
) -> Result<(Option<std::path::PathBuf>, usize, bool)> {
    let settings = get_settings(conn)?;
    let keep = settings.backups_keep as usize;
    let icloud = settings.icloud_backup;
    let safety = backup_timestamped_snapshot(conn, db_path, "vor-restore")?;

    // Close the active handle first so WAL/SHM files can be removed.
    let old = std::mem::replace(conn, Connection::open_in_memory()?);
    drop(old);
    let _ = std::fs::remove_file(format!("{db_path}-wal"));
    let _ = std::fs::remove_file(format!("{db_path}-shm"));

    let swap = (|| -> Result<Connection> {
        std::fs::rename(staged, db_path)?;
        let new_conn = open(db_path)?;
        sync_cards(&new_conn, cur)?;
        migrate_moved_forms(&new_conn, form_ids.iter().copied())?;
        Ok(new_conn)
    })();

    match swap {
        Ok(new_conn) => {
            *conn = new_conn;
            Ok((safety, keep, icloud))
        }
        Err(e) => {
            remove_db_files(staged);
            if let Some(ref backup_path) = safety {
                let _ = std::fs::copy(backup_path, db_path);
            }
            if let Ok(recovered) = open(db_path) {
                *conn = recovered;
            }
            Err(e)
        }
    }
}

/// True on macOS when iCloud Drive is available.
pub fn icloud_available() -> bool {
    icloud_backup_dir().is_some()
}

/// Returns the iCloud Drive backup folder when available (disabled by `NO_ICLOUD_BACKUP`).
fn icloud_backup_dir() -> Option<std::path::PathBuf> {
    if std::env::var_os("NO_ICLOUD_BACKUP").is_some() {
        return None;
    }
    let docs = std::path::PathBuf::from(std::env::var_os("HOME")?).join("Library/Mobile Documents/com~apple~CloudDocs");
    docs.is_dir().then(|| docs.join("Deutsch Trainer"))
}

/// Retains the newest `keep` backups matching `<stem>-*.db` in `dir`.
fn prune_backups(dir: &std::path::Path, stem: &str, keep: usize) -> Result<()> {
    let mut old: Vec<_> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&format!("{stem}-")) && n.ends_with(".db")))
        .collect();
    old.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    for p in old.iter().take(old.len().saturating_sub(keep)) {
        std::fs::remove_file(p).ok();
    }
    Ok(())
}

// ---------- review log (for FSRS fitting) ----------

/// `kind`: "card" (grammar topic) or "form". Returns the inserted `review_log` row id.
pub fn log_review(conn: &Connection, kind: &str, target: &str, ts: i64, rating: u8, attempt_id: Option<i64>) -> Result<i64> {
    conn.execute(
        "INSERT INTO review_log (kind, target, ts, rating, attempt_id) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![kind, target, ts, rating, attempt_id],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Chronological review histories grouped per topic or form.
pub fn review_histories(conn: &Connection, kind: &str) -> Result<Vec<fsrs::History>> {
    let mut stmt = conn.prepare("SELECT target, ts, rating FROM review_log WHERE kind = ?1 ORDER BY target, ts")?;
    let mut out: Vec<fsrs::History> = Vec::new();
    let mut last: Option<String> = None;
    for row in stmt.query_map([kind], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)))? {
        let (target, ts, rating) = row?;
        if last.as_deref() != Some(target.as_str()) {
            out.push(Vec::new());
            last = Some(target);
        }
        out.last_mut().unwrap().push((ts, rating.clamp(1, 4) as u8));
    }
    Ok(out)
}

// ---------- undo ----------

/// Table and primary key column for "card" (topic) or "form".
fn undo_table(kind: &str) -> (&'static str, &'static str) {
    if kind == "form" { ("form_cards", "form_id") } else { ("cards", "item_id") }
}

/// Pre-rating card state as JSON (`None` if a form had no row yet).
pub fn card_snapshot(conn: &Connection, kind: &str, target: &str) -> Result<Option<String>> {
    let sql = if kind == "form" {
        "SELECT json_object('state', state, 'due', due, 'stability', stability, 'difficulty', difficulty, 'reps', reps,
            'lapses', lapses, 'last_review', last_review, 'introduced_at', introduced_at, 'priority', priority)
         FROM form_cards WHERE form_id = ?1"
    } else {
        "SELECT json_object('state', state, 'due', due, 'stability', stability, 'difficulty', difficulty, 'reps', reps,
            'lapses', lapses, 'last_review', last_review, 'introduced_at', introduced_at, 'priority', priority,
            'pre_lapse_s', pre_lapse_s, 'pre_lapse_d', pre_lapse_d)
         FROM cards WHERE item_id = ?1"
    };
    Ok(conn.query_row(sql, [target], |r| r.get(0)).optional()?)
}

pub fn store_undo(conn: &Connection, attempt_id: i64, kind: &str, target: &str, snapshot: Option<&str>, now: i64) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO review_undo (attempt_id, kind, target, snapshot, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![attempt_id, kind, target, snapshot, now],
    )?;
    Ok(())
}

/// Restores a card or form row from a `card_snapshot` JSON (or deletes it when `snapshot` is `None`).
fn restore_card_snapshot(conn: &Connection, kind: &str, target: &str, snapshot: Option<&str>) -> Result<()> {
    let (table, key) = undo_table(kind);
    match snapshot {
        Some(snap) if kind == "form" => {
            conn.execute(
                "INSERT INTO form_cards (form_id, state, due, stability, difficulty, reps, lapses, last_review, introduced_at, priority)
                 VALUES (?1, json_extract(?2, '$.state'), json_extract(?2, '$.due'),
                         json_extract(?2, '$.stability'), json_extract(?2, '$.difficulty'),
                         json_extract(?2, '$.reps'), json_extract(?2, '$.lapses'),
                         json_extract(?2, '$.last_review'), json_extract(?2, '$.introduced_at'),
                         json_extract(?2, '$.priority'))
                 ON CONFLICT(form_id) DO UPDATE SET
                    state = excluded.state, due = excluded.due, stability = excluded.stability,
                    difficulty = excluded.difficulty, reps = excluded.reps, lapses = excluded.lapses,
                    last_review = excluded.last_review, introduced_at = excluded.introduced_at,
                    priority = excluded.priority",
                params![target, snap],
            )?;
        }
        Some(snap) => {
            conn.execute(
                "UPDATE cards SET state = json_extract(?2, '$.state'), due = json_extract(?2, '$.due'),
                    stability = json_extract(?2, '$.stability'), difficulty = json_extract(?2, '$.difficulty'),
                    reps = json_extract(?2, '$.reps'), lapses = json_extract(?2, '$.lapses'),
                    last_review = json_extract(?2, '$.last_review'), introduced_at = json_extract(?2, '$.introduced_at'),
                    priority = json_extract(?2, '$.priority'),
                    pre_lapse_s = COALESCE(json_extract(?2, '$.pre_lapse_s'), 0),
                    pre_lapse_d = COALESCE(json_extract(?2, '$.pre_lapse_d'), 0)
                 WHERE item_id = ?1",
                params![target, snap],
            )?;
        }
        None => {
            conn.execute(&format!("DELETE FROM {table} WHERE {key} = ?1"), [target])?;
        }
    }
    Ok(())
}

/// Restores pre-rating card state; returns `(kind, target, had_prior_row)`.
pub fn undo_review(conn: &Connection, attempt_id: i64) -> Result<Option<(String, String, bool)>> {
    with_tx(conn, || {
        let row: Option<(String, String, Option<String>)> = conn
            .query_row("SELECT kind, target, snapshot FROM review_undo WHERE attempt_id = ?1", [attempt_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        let Some((kind, target, snapshot)) = row else { return Ok(None) };
        restore_card_snapshot(conn, &kind, &target, snapshot.as_deref())?;
        conn.execute("DELETE FROM review_undo WHERE attempt_id = ?1", [attempt_id])?;
        conn.execute("DELETE FROM review_log WHERE attempt_id = ?1", [attempt_id])?;
        Ok(Some((kind, target, snapshot.is_some())))
    })
}

/// Preserves progress when a form moves to another list by rewriting orphaned `set:name` ids.
pub fn migrate_moved_forms<'a>(conn: &Connection, current: impl Iterator<Item = &'a str>) -> Result<usize> {
    let current: std::collections::HashSet<&str> = current.collect();
    let stored: Vec<String> =
        conn.prepare("SELECT form_id FROM form_cards")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    let moves: Vec<(&str, &str)> = stored
        .iter()
        .filter(|id| !current.contains(id.as_str()))
        .filter_map(|old| {
            let (_, name) = old.split_once(':')?;
            let candidates: Vec<&str> = current.iter().copied().filter(|id| id.split_once(':').is_some_and(|(_, n)| n == name)).collect();
            let [new] = candidates.as_slice() else { return None };
            Some((old.as_str(), *new))
        })
        .collect();
    if moves.is_empty() {
        return Ok(0);
    }
    with_tx(conn, || {
        for &(old, new) in &moves {
            conn.execute("UPDATE OR IGNORE form_cards SET form_id = ?2 WHERE form_id = ?1", [old, new])?;
            conn.execute("UPDATE review_log SET target = ?2 WHERE kind = 'form' AND target = ?1", [old, new])?;
            conn.execute("UPDATE review_undo SET target = ?2 WHERE kind = 'form' AND target = ?1", [old, new])?;
            conn.execute(
                "UPDATE attempts SET feedback = json_set(feedback, '$.form_id', ?2) WHERE kind = 'form' AND json_extract(feedback, '$.form_id') = ?1",
                [old, new],
            )?;
        }
        Ok(moves.len())
    })
}

/// Resets learning progress while keeping settings, passages, generated tasks, and `llm_calls`.
pub fn reset_progress(conn: &Connection) -> Result<()> {
    with_tx(conn, || {
        conn.execute_batch(
            "DELETE FROM errors;
             DELETE FROM improvements;
             DELETE FROM error_targets;
             DELETE FROM error_curation_log;
             DELETE FROM attempts;
             DELETE FROM bank_seen;
             DELETE FROM form_cards;
             DELETE FROM review_undo;
             DELETE FROM review_log;
             DELETE FROM stubborn;
             UPDATE chunks SET done_at = NULL;
             UPDATE cards SET state = 0, due = NULL, stability = 0, difficulty = 0, reps = 0, lapses = 0,
                 last_review = NULL, introduced_at = NULL, priority = 0, pre_lapse_s = 0, pre_lapse_d = 0;",
        )?;
        Ok(())
    })
}

/// Seen bank exercises: `(id, ever_correct, last_correct)`.
pub fn bank_progress(conn: &Connection) -> Result<Vec<(String, bool, bool)>> {
    let mut stmt = conn.prepare("SELECT exercise_id, correct > 0, last_correct > 0 FROM bank_seen")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn mark_bank_seen(conn: &Connection, exercise_id: &str, correct: bool, now: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO bank_seen (exercise_id, seen, correct, last_seen, last_correct) VALUES (?1, 1, ?2, ?3, ?2)
         ON CONFLICT(exercise_id) DO UPDATE SET seen = seen + 1, correct = correct + ?2, last_seen = ?3, last_correct = ?2",
        params![exercise_id, correct as i64, now],
    )?;
    Ok(())
}

/// Topic id of the most recent grammar practice attempt (`bank` or `drill`), used to avoid back-to-back repeats.
pub fn last_bank_item(conn: &Connection) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT item_id FROM attempts WHERE kind IN ('bank', 'drill') AND item_id IS NOT NULL ORDER BY created_at DESC, id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?)
}

/// Previously accepted learner/AI alternative answers for a bank exercise.
pub fn bank_alternatives_for(conn: &Connection, exercise_id: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached("SELECT DISTINCT response FROM bank_alternatives WHERE exercise_id = ?1")?;
    let rows = stmt.query_map([exercise_id], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[derive(Serialize, Deserialize)]
struct BankAcceptUndo {
    prev_verdict: String,
    prev_last_correct: i64,
    added_alternative: bool,
    errors: Vec<BankErrorSnapshot>,
}

#[derive(Serialize, Deserialize)]
struct BankErrorSnapshot {
    created_at: i64,
    tag: String,
    wrong: String,
    correct: String,
    explanation: String,
}

/// Accepts a learner's bank answer as correct (idempotently), updates `bank_seen`, clears its logged error,
/// stores the alternative response, saves an undo snapshot in `feedback`, and discards any pending miss follow-up.
pub fn accept_bank_attempt(conn: &Connection, attempt_id: i64, now: i64) -> Result<()> {
    struct AcceptMeta {
        already_correct: bool,
        item_id: Option<String>,
        ex_id: Option<String>,
        prev_verdict: Option<String>,
        answer: String,
    }
    with_tx(conn, || {
        let meta = conn
            .query_row(
                "SELECT correct, item_id, json_extract(feedback, '$.exercise_id'), json_extract(feedback, '$.verdict'), answer
                 FROM attempts WHERE id = ?1",
                [attempt_id],
                |r| {
                    Ok(AcceptMeta {
                        already_correct: r.get(0)?,
                        item_id: r.get(1)?,
                        ex_id: r.get(2)?,
                        prev_verdict: r.get(3)?,
                        answer: r.get(4)?,
                    })
                },
            )
            .optional()?;
        let Some(AcceptMeta { already_correct, item_id, ex_id, prev_verdict, answer }) = meta else {
            return Ok(());
        };
        if !already_correct {
            let errors: Vec<BankErrorSnapshot> = {
                let mut stmt = conn.prepare_cached(
                    "SELECT created_at, tag, wrong, correct, explanation FROM errors WHERE attempt_id = ?1 ORDER BY id",
                )?;
                let rows = stmt.query_map([attempt_id], |r| {
                    Ok(BankErrorSnapshot {
                        created_at: r.get(0)?,
                        tag: r.get(1)?,
                        wrong: r.get(2)?,
                        correct: r.get(3)?,
                        explanation: r.get(4)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let mut prev_last_correct = 0i64;
            let mut added_alternative = false;
            if let Some(ex_id) = ex_id.as_deref().filter(|s| !s.is_empty()) {
                prev_last_correct = conn
                    .query_row("SELECT last_correct FROM bank_seen WHERE exercise_id = ?1", [ex_id], |r| r.get(0))
                    .optional()?
                    .unwrap_or(0);
                conn.execute(
                    "UPDATE bank_seen SET correct = correct + 1, last_correct = 1 WHERE exercise_id = ?1",
                    [ex_id],
                )?;
                let trimmed = answer.trim();
                if !trimmed.is_empty() {
                    let inserted = conn.execute(
                        "INSERT INTO bank_alternatives (exercise_id, response, created_at)
                         SELECT ?1, ?2, ?3 WHERE NOT EXISTS (
                             SELECT 1 FROM bank_alternatives WHERE exercise_id = ?1 AND response = ?2
                         )",
                        params![ex_id, trimmed, now],
                    )?;
                    added_alternative = inserted > 0;
                }
            }
            let undo = serde_json::to_string(&BankAcceptUndo {
                prev_verdict: prev_verdict.unwrap_or_else(|| "falsch".into()),
                prev_last_correct,
                added_alternative,
                errors,
            })?;
            conn.execute(
                "UPDATE attempts
                 SET correct = 1,
                     feedback = json_set(feedback, '$.verdict', 'richtig', '$.accepted', json('true'), '$.accept_undo', json(?2))
                 WHERE id = ?1",
                params![attempt_id, undo],
            )?;
            conn.execute("DELETE FROM errors WHERE attempt_id = ?1", [attempt_id])?;
        }
        if let Some(item_id) = item_id.as_deref() {
            discard_follow_ups(conn, item_id)?;
        }
        Ok(())
    })
}

/// Reverts a previously accepted bank attempt, restoring its verdict, error log, `bank_seen`, and
/// removing the stored `bank_alternatives` entry if this accept added it. Returns the restored verdict.
pub fn unaccept_bank_attempt(conn: &Connection, attempt_id: i64) -> Result<Option<String>> {
    struct UnacceptMeta {
        is_correct: bool,
        created_at: i64,
        ex_id: Option<String>,
        answer: String,
        accepted: bool,
        undo_json: Option<String>,
    }
    with_tx(conn, || {
        let meta = conn
            .query_row(
                "SELECT correct, created_at, json_extract(feedback, '$.exercise_id'), answer,
                        COALESCE(json_extract(feedback, '$.accepted'), 0), json_extract(feedback, '$.accept_undo')
                 FROM attempts WHERE id = ?1 AND kind = 'bank'",
                [attempt_id],
                |r| {
                    Ok(UnacceptMeta {
                        is_correct: r.get(0)?,
                        created_at: r.get(1)?,
                        ex_id: r.get(2)?,
                        answer: r.get(3)?,
                        accepted: r.get(4)?,
                        undo_json: r.get(5)?,
                    })
                },
            )
            .optional()?;
        let Some(UnacceptMeta { is_correct, created_at, ex_id, answer, accepted, undo_json }) = meta else {
            return Ok(None);
        };
        if !is_correct || !accepted {
            return Ok(None);
        }
        let undo: BankAcceptUndo = undo_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or(BankAcceptUndo {
                prev_verdict: "falsch".into(),
                prev_last_correct: 0,
                added_alternative: true,
                errors: Vec::new(),
            });
        conn.execute(
            "UPDATE attempts
             SET correct = 0,
                 feedback = json_remove(json_set(feedback, '$.verdict', ?2), '$.accepted', '$.accept_undo')
             WHERE id = ?1",
            params![attempt_id, undo.prev_verdict],
        )?;
        let existing_errors: i64 =
            conn.query_row("SELECT COUNT(*) FROM errors WHERE attempt_id = ?1", [attempt_id], |r| r.get(0))?;
        if existing_errors == 0 {
            for e in &undo.errors {
                insert_error(conn, attempt_id, &e.tag, &e.wrong, &e.correct, &e.explanation, e.created_at)?;
            }
        }
        if let Some(ex_id) = ex_id.as_deref().filter(|s| !s.is_empty()) {
            conn.execute(
                "UPDATE bank_seen
                 SET correct = MAX(0, correct - 1),
                     last_correct = CASE WHEN last_seen = ?2 THEN ?3 ELSE last_correct END
                 WHERE exercise_id = ?1",
                params![ex_id, created_at, undo.prev_last_correct],
            )?;
            let trimmed = answer.trim();
            if undo.added_alternative && !trimmed.is_empty() {
                conn.execute(
                    "DELETE FROM bank_alternatives WHERE exercise_id = ?1 AND response = ?2",
                    params![ex_id, trimmed],
                )?;
            }
        }
        Ok(Some(undo.prev_verdict))
    })
}

#[derive(Serialize, Deserialize)]
pub struct BankSeenSnapshot {
    pub seen: i64,
    pub correct: i64,
    pub last_seen: Option<i64>,
    pub last_correct: i64,
}

#[derive(Serialize, Deserialize)]
pub struct FormCreditUndo {
    pub form_id: String,
    pub prev_snapshot: Option<String>,
    pub log_id: i64,
}

#[derive(Serialize, Deserialize)]
struct BankAnswerUndo {
    prev_seen: Option<BankSeenSnapshot>,
    credited: Vec<FormCreditUndo>,
}

pub fn bank_seen_snapshot(conn: &Connection, exercise_id: &str) -> Result<Option<BankSeenSnapshot>> {
    Ok(conn
        .query_row(
            "SELECT seen, correct, last_seen, last_correct FROM bank_seen WHERE exercise_id = ?1",
            [exercise_id],
            |r| Ok(BankSeenSnapshot { seen: r.get(0)?, correct: r.get(1)?, last_seen: r.get(2)?, last_correct: r.get(3)? }),
        )
        .optional()?)
}

/// Saves pre-answer `bank_seen` and credited-form snapshots inside a bank attempt's feedback JSON.
pub fn store_bank_answer_undo(
    conn: &Connection,
    attempt_id: i64,
    prev_seen: Option<BankSeenSnapshot>,
    credited: Vec<FormCreditUndo>,
) -> Result<()> {
    let payload = serde_json::to_string(&BankAnswerUndo { prev_seen, credited })?;
    conn.execute(
        "UPDATE attempts SET feedback = json_set(feedback, '$.answer_undo', json(?2)) WHERE id = ?1",
        params![attempt_id, payload],
    )?;
    Ok(())
}

/// Undoes an unrated bank answer: reverts any manual/AI accept, restores `bank_seen` and any
/// credited `form_cards`/`review_log` entries, and deletes the attempt and its errors.
pub fn undo_bank_answer(conn: &Connection, attempt_id: i64) -> Result<bool> {
    struct BankUndoMeta {
        rating: Option<i64>,
        is_correct: bool,
        created_at: i64,
        ex_id: Option<String>,
        accepted: bool,
        undo_json: Option<String>,
    }
    with_tx(conn, || {
        let meta = conn
            .query_row(
                "SELECT rating, correct, created_at, json_extract(feedback, '$.exercise_id'),
                        COALESCE(json_extract(feedback, '$.accepted'), 0), json_extract(feedback, '$.answer_undo')
                 FROM attempts WHERE id = ?1 AND kind = 'bank'",
                [attempt_id],
                |r| {
                    Ok(BankUndoMeta {
                        rating: r.get(0)?,
                        is_correct: r.get(1)?,
                        created_at: r.get(2)?,
                        ex_id: r.get(3)?,
                        accepted: r.get(4)?,
                        undo_json: r.get(5)?,
                    })
                },
            )
            .optional()?;
        let Some(BankUndoMeta { rating, is_correct, created_at, ex_id, accepted, undo_json }) = meta else {
            return Ok(false);
        };
        if rating.is_some() {
            return Ok(false);
        }
        if accepted {
            unaccept_bank_attempt(conn, attempt_id)?;
        }
        let was_correct = is_correct && !accepted;
        let undo: Option<BankAnswerUndo> = undo_json.as_deref().and_then(|s| serde_json::from_str(s).ok());
        if let Some(ex_id) = ex_id.as_deref().filter(|s| !s.is_empty()) {
            let cur_last_seen: Option<i64> =
                conn.query_row("SELECT last_seen FROM bank_seen WHERE exercise_id = ?1", [ex_id], |r| r.get(0)).optional()?.flatten();
            if cur_last_seen == Some(created_at) {
                match undo.as_ref().and_then(|u| u.prev_seen.as_ref()) {
                    Some(prev) => {
                        conn.execute(
                            "UPDATE bank_seen SET seen = ?2, correct = ?3, last_seen = ?4, last_correct = ?5 WHERE exercise_id = ?1",
                            params![ex_id, prev.seen, prev.correct, prev.last_seen, prev.last_correct],
                        )?;
                    }
                    None => {
                        conn.execute("DELETE FROM bank_seen WHERE exercise_id = ?1", [ex_id])?;
                    }
                }
            } else {
                conn.execute(
                    "UPDATE bank_seen SET seen = MAX(0, seen - 1), correct = MAX(0, correct - ?2) WHERE exercise_id = ?1",
                    params![ex_id, was_correct as i64],
                )?;
            }
        }
        if let Some(u) = undo {
            for credit in u.credited.into_iter().rev() {
                restore_card_snapshot(conn, "form", &credit.form_id, credit.prev_snapshot.as_deref())?;
                conn.execute("DELETE FROM review_log WHERE id = ?1", [credit.log_id])?;
            }
        }
        conn.execute("DELETE FROM errors WHERE attempt_id = ?1", [attempt_id])?;
        conn.execute("DELETE FROM attempts WHERE id = ?1 AND kind = 'bank'", [attempt_id])?;
        Ok(true)
    })
}

/// Undoes an unrated AI drill answer: deletes its attempt, errors, improvements, and open curated
/// targets, and reopens the generated exercise (`answered_at = NULL`).
pub fn undo_drill_answer(conn: &Connection, attempt_id: i64) -> Result<bool> {
    with_tx(conn, || {
        let meta: Option<(Option<i64>, i64)> = conn
            .query_row("SELECT rating, ref_id FROM attempts WHERE id = ?1 AND kind = 'drill'", [attempt_id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let Some((rating, ref_id)) = meta else {
            return Ok(false);
        };
        if rating.is_some() {
            return Ok(false);
        }
        clear_attempt_findings(conn, attempt_id)?;
        conn.execute("DELETE FROM attempts WHERE id = ?1 AND kind = 'drill'", [attempt_id])?;
        if ref_id > 0 {
            conn.execute("UPDATE exercises SET answered_at = NULL WHERE id = ?1", [ref_id])?;
        }
        Ok(true)
    })
}

// ---------- model usage ----------

pub fn record_call(conn: &Connection, ts: i64, model: &str, tokens: u64) -> Result<()> {
    conn.prepare_cached("INSERT INTO llm_calls (ts, model, requests, tokens) VALUES (?1, ?2, 1, ?3)")?
        .execute(params![ts, model, tokens as i64])?;
    Ok(())
}

/// Per-model (model, ts, requests, tokens) for calls at or after `since`, with their timestamps
/// so callers can apply provider-specific reset times.
pub fn calls_since(conn: &Connection, since: i64) -> Result<Vec<(String, i64, i64, i64)>> {
    let mut stmt = conn.prepare_cached("SELECT model, ts, requests, tokens FROM llm_calls WHERE ts >= ?1")?;
    let rows = stmt.query_map([since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Total tokens used since `since` for a provider or base-model budget key (exact match or `key:*` prefix).
pub fn tokens_used_since(conn: &Connection, key: &str, since: i64) -> Result<i64> {
    let prefix = format!("{key}:");
    Ok(conn
        .prepare_cached(
            "SELECT COALESCE(SUM(tokens), 0) FROM llm_calls
             WHERE ts >= ?1 AND (model = ?2 OR substr(model, 1, length(?3)) = ?3)",
        )?
        .query_row(params![since, key, prefix], |r| r.get(0))?)
}

pub fn set_attempt_rating(conn: &Connection, id: i64, rating: u8) -> Result<()> {
    conn.execute("UPDATE attempts SET rating = ?2 WHERE id = ?1", params![id, rating])?;
    Ok(())
}

pub fn insert_error(
    conn: &Connection,
    attempt_id: i64,
    tag: &str,
    wrong: &str,
    correct: &str,
    explanation: &str,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO errors (attempt_id, created_at, tag, wrong, correct, explanation) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![attempt_id, now, tag, wrong, correct, explanation],
    )?;
    Ok(())
}

// ---------- passages ----------

#[derive(Debug, Serialize)]
pub struct Chunk {
    pub id: i64,
    pub passage_id: i64,
    pub idx: i64,
    pub german: String,
    pub english: String,
    pub done_at: Option<i64>,
}

pub fn insert_passage(conn: &Connection, title: &str, source: &str, chunks: &[(String, String)], now: i64) -> Result<i64> {
    with_tx(conn, || {
        conn.execute("INSERT INTO passages (title, source, created_at) VALUES (?1, ?2, ?3)", params![title, source, now])?;
        let id = conn.last_insert_rowid();
        let mut stmt = conn.prepare_cached("INSERT INTO chunks (passage_id, idx, german, english) VALUES (?1, ?2, ?3, ?4)")?;
        for (i, (de, en)) in chunks.iter().enumerate() {
            stmt.execute(params![id, i as i64, de, en])?;
        }
        Ok(id)
    })
}

#[derive(Debug, Serialize)]
pub struct PassageSummary {
    pub id: i64,
    pub title: String,
    pub source: String,
    pub created_at: i64,
    pub total: i64,
    pub done: i64,
}

pub fn list_passages(conn: &Connection) -> Result<Vec<PassageSummary>> {
    let mut stmt = conn.prepare(
        "SELECT p.id, p.title, p.source, p.created_at, COUNT(c.id), COUNT(c.done_at)
         FROM passages p LEFT JOIN chunks c ON c.passage_id = p.id WHERE p.source <> 'taeglich' GROUP BY p.id ORDER BY p.created_at DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(PassageSummary {
            id: r.get(0)?,
            title: r.get(1)?,
            source: r.get(2)?,
            created_at: r.get(3)?,
            total: r.get(4)?,
            done: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// One set of daily sentences.
pub struct DailySet {
    pub id: i64,
    pub done: i64,
    pub total: i64,
    pub last_answer: Option<i64>,
    /// English of the next sentence to translate.
    pub next: Option<String>,
}

pub fn latest_daily(conn: &Connection) -> Result<Option<DailySet>> {
    Ok(conn
        .prepare_cached(
            "SELECT p.id, COUNT(c.done_at), COUNT(c.id), MAX(c.done_at),
                    (SELECT n.english FROM chunks n WHERE n.passage_id = p.id AND n.done_at IS NULL ORDER BY n.idx LIMIT 1)
             FROM passages p JOIN chunks c ON c.passage_id = p.id
             WHERE p.source = 'taeglich' GROUP BY p.id ORDER BY p.id DESC LIMIT 1",
        )?
        .query_row([], |r| Ok(DailySet { id: r.get(0)?, done: r.get(1)?, total: r.get(2)?, last_answer: r.get(3)?, next: r.get(4)? }))
        .optional()?)
}

/// English side of the last daily sentences, so new ones use other situations.
pub fn recent_daily_sentences(conn: &Connection, n: usize) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT c.english FROM chunks c JOIN passages p ON p.id = c.passage_id WHERE p.source = 'taeglich' ORDER BY c.id DESC LIMIT ?1",
    )?;
    Ok(stmt.query_map([n as i64], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
}

pub fn passage_source(conn: &Connection, id: i64) -> Result<Option<String>> {
    Ok(conn.prepare_cached("SELECT source FROM passages WHERE id = ?1")?.query_row([id], |r| r.get(0)).optional()?)
}

pub fn passage_title(conn: &Connection, id: i64) -> Result<Option<String>> {
    Ok(conn.query_row("SELECT title FROM passages WHERE id = ?1", [id], |r| r.get(0)).optional()?)
}

pub fn delete_passage(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("DELETE FROM passages WHERE id = ?1", [id])?;
    Ok(())
}

pub fn reset_passage(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("UPDATE chunks SET done_at = NULL WHERE passage_id = ?1", [id])?;
    Ok(())
}

pub fn mark_chunk_done(conn: &Connection, id: i64, now: i64) -> Result<()> {
    conn.prepare_cached("UPDATE chunks SET done_at = ?2 WHERE id = ?1")?.execute(params![id, now])?;
    Ok(())
}

pub fn passage_all_done(conn: &Connection, passage_id: i64) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT NOT EXISTS (SELECT 1 FROM chunks WHERE passage_id = ?1 AND done_at IS NULL)")?
        .query_row([passage_id], |r| r.get(0))?)
}

pub fn chunk_german_at(conn: &Connection, passage_id: i64, idx: i64) -> Result<Option<String>> {
    Ok(conn
        .prepare_cached("SELECT german FROM chunks WHERE passage_id = ?1 AND idx = ?2")?
        .query_row(params![passage_id, idx], |r| r.get(0))
        .optional()?)
}

// ---------- hints and custom cards ----------

pub fn chunk_glosses(conn: &Connection, chunk_id: i64) -> Result<Option<String>> {
    Ok(conn
        .prepare_cached("SELECT glosses FROM chunks WHERE id = ?1")?
        .query_row([chunk_id], |r| r.get(0))
        .optional()?
        .flatten())
}

pub fn set_chunk_glosses(conn: &Connection, chunk_id: i64, json: &str) -> Result<()> {
    conn.prepare_cached("UPDATE chunks SET glosses = ?2 WHERE id = ?1")?.execute(params![chunk_id, json])?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct Vocab {
    pub id: i64,
    pub en: String,
    pub de: String,
    pub satz: String,
    pub antworten: Vec<String>,
    pub hinweis: String,
    pub created_at: i64,
    /// Archived once well-known (excluded from reviews until restored).
    pub archived: bool,
    /// Feedback snippet this card was created from (empty for manual cards).
    pub quelle: String,
    /// Automatic phrase card (see `phrases.rs`): release time, 0 while it still waits; None for the learner's own cards.
    pub auto_at: Option<i64>,
}

fn row_to_vocab(r: &rusqlite::Row) -> rusqlite::Result<Vocab> {
    let antworten: String = r.get(4)?;
    Ok(Vocab {
        id: r.get(0)?,
        en: r.get(1)?,
        de: r.get(2)?,
        satz: r.get(3)?,
        antworten: serde_json::from_str(&antworten).unwrap_or_default(),
        hinweis: r.get(5)?,
        created_at: r.get(6)?,
        archived: r.get(7)?,
        quelle: r.get(8)?,
        auto_at: r.get(9)?,
    })
}

pub fn vocab_list(conn: &Connection) -> Result<Vec<Vocab>> {
    let mut stmt =
        conn.prepare_cached("SELECT id, en, de, satz, antworten, hinweis, created_at, archived_at IS NOT NULL, quelle, auto_at FROM vocab ORDER BY created_at DESC, id DESC")?;
    let rows = stmt.query_map([], row_to_vocab)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn vocab_active_list(conn: &Connection) -> Result<Vec<Vocab>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, en, de, satz, antworten, hinweis, created_at, 0, quelle, auto_at FROM vocab
         WHERE archived_at IS NULL AND COALESCE(auto_at, 1) > 0 ORDER BY created_at DESC, id DESC",
    )?;
    let rows = stmt.query_map([], row_to_vocab)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn vocab_get(conn: &Connection, id: i64) -> Result<Option<Vocab>> {
    Ok(conn
        .prepare_cached("SELECT id, en, de, satz, antworten, hinweis, created_at, archived_at IS NOT NULL, quelle, auto_at FROM vocab WHERE id = ?1")?
        .query_row([id], row_to_vocab)
        .optional()?)
}

/// Inserts or updates a custom card (case-insensitively deduplicated on `de`); returns `(id, created)`.
#[allow(clippy::too_many_arguments)]
pub fn vocab_save(
    conn: &Connection,
    id: Option<i64>,
    en: &str,
    de: &str,
    satz: &str,
    antworten: &[String],
    hinweis: &str,
    quelle: &str,
    now: i64,
) -> Result<(i64, bool)> {
    let answers = serde_json::to_string(antworten)?;
    if let Some(id) = id {
        conn.execute(
            "UPDATE vocab SET en = ?2, de = ?3, satz = ?4, antworten = ?5, hinweis = ?6 WHERE id = ?1",
            params![id, en, de, satz, answers, hinweis],
        )?;
        return Ok((id, false));
    }
    if let Some((existing, was_archived, waiting)) = conn
        .prepare_cached("SELECT id, archived_at IS NOT NULL, COALESCE(auto_at, 1) = 0 FROM vocab WHERE de = ?1")?
        .query_row([de], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?, r.get::<_, bool>(2)?)))
        .optional()?
    {
        if waiting {
            // The learner asked for an automatic card that is still waiting: it comes now.
            conn.execute("UPDATE vocab SET auto_at = ?2 WHERE id = ?1", params![existing, now])?;
            return Ok((existing, true));
        }
        if was_archived {
            vocab_set_archived(conn, existing, false, now)?;
            return Ok((existing, true));
        }
        return Ok((existing, false));
    }
    conn.execute(
        "INSERT INTO vocab (id, en, de, satz, antworten, hinweis, quelle, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![next_vocab_id(conn)?, en, de, satz, answers, hinweis, quelle, now],
    )?;
    Ok((conn.last_insert_rowid(), true))
}

/// SQLite would give a new card the id of a deleted last one, and with it that card's answers in `review_log`.
pub fn next_vocab_id(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT 1 + MAX(COALESCE((SELECT MAX(id) FROM vocab), 0), COALESCE((SELECT MAX(vocab_id) FROM phrase_log), 0),
            COALESCE((SELECT MAX(CAST(SUBSTR(target, 12) AS INTEGER)) FROM review_log WHERE target LIKE 'wortschatz:%'), 0))",
        [],
        |r| r.get(0),
    )?)
}

/// Looks up a custom card by exact `de` (case-insensitive).
pub fn vocab_by_de(conn: &Connection, de: &str) -> Result<Option<i64>> {
    Ok(conn.prepare_cached("SELECT id FROM vocab WHERE de = ?1")?.query_row([de], |r| r.get(0)).optional()?)
}

/// Looks up a custom card created from feedback source `quelle`.
pub fn vocab_by_source(conn: &Connection, quelle: &str) -> Result<Option<i64>> {
    Ok(conn
        .prepare_cached("SELECT id FROM vocab WHERE quelle = ?1 COLLATE NOCASE AND quelle <> ''")?
        .query_row([quelle], |r| r.get(0))
        .optional()?)
}

/// Archives or restores a custom card (restored cards become immediately due).
pub fn vocab_set_archived(conn: &Connection, id: i64, archived: bool, now: i64) -> Result<()> {
    with_tx(conn, || {
        conn.execute("UPDATE vocab SET archived_at = ?2 WHERE id = ?1", params![id, archived.then_some(now)])?;
        if !archived {
            conn.execute(
                "UPDATE form_cards SET due = MIN(COALESCE(due, ?2), ?2) WHERE form_id = ?1 AND state <> 0",
                params![format!("wortschatz:{id}"), now],
            )?;
        }
        Ok(())
    })
}

/// Deletes a custom card and its FSRS state. A deleted automatic card is remembered so it is not written again.
pub fn vocab_delete(conn: &Connection, id: i64) -> Result<()> {
    with_tx(conn, || {
        conn.execute(
            "INSERT OR IGNORE INTO phrase_rejects (de, created_at) SELECT de, ?2 FROM vocab WHERE id = ?1 AND auto_at IS NOT NULL",
            params![id, crate::util::now()],
        )?;
        conn.execute("DELETE FROM vocab WHERE id = ?1", [id])?;
        conn.execute("DELETE FROM form_cards WHERE form_id = ?1", [format!("wortschatz:{id}")])?;
        Ok(())
    })
}

fn chunk_from_row(r: &rusqlite::Row) -> rusqlite::Result<Chunk> {
    Ok(Chunk {
        id: r.get(0)?,
        passage_id: r.get(1)?,
        idx: r.get(2)?,
        german: r.get(3)?,
        english: r.get(4)?,
        done_at: r.get(5)?,
    })
}

pub fn get_chunk(conn: &Connection, id: i64) -> Result<Option<Chunk>> {
    Ok(conn
        .prepare_cached("SELECT id, passage_id, idx, german, english, done_at FROM chunks WHERE id = ?1")?
        .query_row([id], chunk_from_row)
        .optional()?)
}

pub fn passage_chunks(conn: &Connection, passage_id: i64) -> Result<Vec<Chunk>> {
    let mut stmt = conn.prepare_cached("SELECT id, passage_id, idx, german, english, done_at FROM chunks WHERE passage_id = ?1 ORDER BY idx")?;
    let rows = stmt.query_map([passage_id], chunk_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_db() -> (Connection, Curriculum) {
        let cur = Curriculum::load().unwrap();
        let conn = open(":memory:").unwrap();
        sync_cards(&conn, &cur).unwrap();
        (conn, cur)
    }

    fn restore_from_bytes_with(
        conn: &mut Connection,
        db_path: &str,
        bytes: &[u8],
        cur: &Curriculum,
        form_ids: &[&str],
        cloud: Option<std::path::PathBuf>,
    ) -> Result<Option<std::path::PathBuf>> {
        let staged = stage_restore_bytes(db_path, bytes)?;
        let (safety, keep, _) = swap_staged_db(conn, db_path, &staged, cur, form_ids)?;
        if let Some(ref p) = safety {
            finish_backup_with(db_path, p, cloud, keep);
        }
        Ok(safety)
    }

    fn restore_from_file_with(
        conn: &mut Connection,
        db_path: &str,
        src_path: &std::path::Path,
        cur: &Curriculum,
        form_ids: &[&str],
        cloud: Option<std::path::PathBuf>,
    ) -> Result<Option<std::path::PathBuf>> {
        let staged = stage_restore_file(db_path, src_path)?;
        let (safety, keep, _) = swap_staged_db(conn, db_path, &staged, cur, form_ids)?;
        if let Some(ref p) = safety {
            finish_backup_with(db_path, p, cloud, keep);
        }
        Ok(safety)
    }

    #[test]
    fn migrations_transactions_and_cache() {
        let (conn, _) = test_db();
        // `add_column` idempotency on older databases.
        conn.execute_batch("DROP INDEX IF EXISTS vocab_quelle; ALTER TABLE vocab DROP COLUMN quelle;").unwrap();
        assert!(add_column(&conn, "vocab", "quelle", "TEXT NOT NULL DEFAULT ''").unwrap());
        assert!(!add_column(&conn, "vocab", "quelle", "TEXT NOT NULL DEFAULT ''").unwrap());
        conn.execute("INSERT INTO vocab (en, de, satz, antworten, created_at) VALUES ('a', 'b', '___', '[]', 0)", []).unwrap();
        assert_eq!(conn.query_row("SELECT quelle FROM vocab", [], |r| r.get::<_, String>(0)).unwrap(), "");

        // Moved forms keep their FSRS state and review history.
        let s = fsrs::schedule(&FormCard::default().memory(), 3, 100, &fsrs::FORM);
        save_form_review(&conn, "wendungen:zeit-verbringen", &s, 100, true).unwrap();
        log_review(&conn, "form", "wendungen:zeit-verbringen", 100, 3, None).unwrap();
        let current = ["nomen-verb:zeit-verbringen", "wendungen:im-grunde"];
        assert_eq!(migrate_moved_forms(&conn, current.into_iter()).unwrap(), 1);
        assert!(form_card(&conn, "nomen-verb:zeit-verbringen").unwrap().is_some());
        assert!(form_card(&conn, "wendungen:zeit-verbringen").unwrap().is_none());
        assert_eq!(migrate_moved_forms(&conn, current.into_iter()).unwrap(), 0);

        // `with_tx` rolls back on error and on panic.
        let err: Result<()> = with_tx(&conn, || {
            conn.execute("INSERT INTO phrase_rejects VALUES ('fehler', 1)", [])?;
            anyhow::bail!("rollback");
        });
        let left = || conn.query_row("SELECT COUNT(*) FROM phrase_rejects", [], |r| r.get::<_, i64>(0)).unwrap();
        assert!(err.is_err() && left() == 0);
        let pan = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = with_tx(&conn, || -> Result<()> {
                conn.execute("INSERT INTO phrase_rejects VALUES ('panik', 1)", [])?;
                panic!("boom");
            });
        }));
        assert!(pan.is_err() && left() == 0);

        // v1 databases migrate cleanly.
        let dir = std::env::temp_dir().join(format!("deutsch-mig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let v1_path = dir.join("v1.db");
        let v1_str = v1_path.to_str().unwrap();
        {
            let v1 = Connection::open(v1_str).unwrap();
            v1.execute_batch(
                "PRAGMA user_version = 1;
                 CREATE TABLE cards (item_id TEXT PRIMARY KEY, state INTEGER NOT NULL DEFAULT 0, due INTEGER,
                     stability REAL NOT NULL DEFAULT 0, difficulty REAL NOT NULL DEFAULT 0, reps INTEGER NOT NULL DEFAULT 0,
                     lapses INTEGER NOT NULL DEFAULT 0, last_review INTEGER, introduced_at INTEGER,
                     priority INTEGER NOT NULL DEFAULT 0, suspended INTEGER NOT NULL DEFAULT 0);
                 INSERT INTO cards (item_id, state, stability, difficulty, reps) VALUES ('praeteritum', 1, 45.0, 4.5, 5);",
            )
            .unwrap();
        }
        let upgraded = open(v1_str).unwrap();
        assert_eq!(upgraded.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
        let c = get_card(&upgraded, "praeteritum").unwrap().unwrap();
        assert!((c.stability - 45.0).abs() < 1e-9 && (c.pre_lapse_s, c.pre_lapse_d) == (0.0, 0.0));
        drop(upgraded);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_texts_become_conversations() {
        let dir = std::env::temp_dir().join(format!("deutsch-v7-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("deutsch.db");
        let path = path.to_str().unwrap();
        assert!(backup_before_upgrade(path).unwrap().is_none(), "nothing to save before the first start");
        let (write, sentence, orphan, talk);
        {
            // A database as version 6 left it (older ones lack `cefr` and `source`).
            let c = open(path).unwrap();
            c.execute_batch(
                "CREATE TABLE writings (id INTEGER PRIMARY KEY, created_at INTEGER NOT NULL, level TEXT NOT NULL, title TEXT NOT NULL,
                     task TEXT NOT NULL, text TEXT NOT NULL, feedback TEXT NOT NULL, words INTEGER NOT NULL);
                 CREATE TABLE sentence_tasks (id INTEGER PRIMARY KEY, created_at INTEGER NOT NULL, kind TEXT NOT NULL, cefr TEXT NOT NULL DEFAULT 'B2',
                     title TEXT NOT NULL DEFAULT '', task TEXT NOT NULL, answer TEXT, feedback TEXT, attempt_id INTEGER);
                 CREATE TABLE readings (id INTEGER PRIMARY KEY, created_at INTEGER NOT NULL, title TEXT NOT NULL, text TEXT NOT NULL);
                 CREATE TABLE weekly_reviews (id INTEGER PRIMARY KEY, created_at INTEGER NOT NULL, errors INTEGER NOT NULL, result TEXT NOT NULL);
                 CREATE TABLE ai_cache (key TEXT PRIMARY KEY, value TEXT NOT NULL, created_at INTEGER NOT NULL);
                 ALTER TABLE vocab ADD COLUMN chunk_id INTEGER;
                 INSERT INTO writings VALUES (1, 100, 'guided', 'Lieferung', 'Schreib eine E-Mail.', 'Ich bin gegehen.',
                     '{\"corrected\":\"Ich bin gegangen.\",\"errors\":[{\"wrong\":\"gegehen\",\"right\":\"gegangen\",\"tag\":\"perfekt\"}],\"improvements\":[{\"original\":\"a\",\"better\":\"b\",\"why\":\"c\"}],\"comment\":\"Gut.\"}', 3);
                 INSERT INTO sentence_tasks (id, created_at, kind, title, task, answer, feedback) VALUES
                     (1, 200, 'ausdruck', 'Besuch', '{\"prompt\":\"Wie geht ihr damit um?\",\"starter\":\"\",\"chunks\":[\"in Kauf nehmen\",\"auf Dauer\"]}', 'So.', '{\"corrected\":\"So.\",\"errors\":[],\"comment\":\"\"}'),
                     (2, 300, 'anfang', 'Offen', '{}', NULL, NULL);
                 INSERT INTO conversations (id, created_at, scenario, cefr, messages) VALUES (1, 50, 'arzt', 'B2', '[{\"role\":\"partner\",\"text\":\"Guten Tag.\"}]');",
            )
            .unwrap();
            let add = |kind: &str, ref_id: i64| insert_attempt(&c, kind, ref_id, None, "x", &serde_json::json!({}), false, 100).unwrap();
            (write, sentence, orphan, talk) = (add("write", 1), add("sentence", 1), add("sentence", 9), add("talk", 1));
            insert_error(&c, write, "perfekt", "gegehen", "gegangen", "", 100).unwrap();
            let mut s = serde_json::to_value(Settings::default()).unwrap();
            s["article_sources"] = serde_json::json!(["taz"]);
            c.execute("INSERT INTO settings VALUES ('settings', ?1)", [s.to_string()]).unwrap();
            c.pragma_update(None, "user_version", 6).unwrap();
        }
        let saved = backup_before_upgrade(path).unwrap().expect("copy before the update");
        assert!(has_table(&Connection::open(&saved).unwrap(), "writings").unwrap());

        let c = open(path).unwrap();
        for gone in ["writings", "sentence_tasks", "readings", "weekly_reviews", "ai_cache"] {
            assert!(!has_table(&c, gone).unwrap(), "{gone}");
        }
        let linked = |id: i64| {
            let a = get_attempt(&c, id).unwrap().unwrap();
            assert_eq!(a.kind, "talk");
            a.ref_id
        };
        assert_eq!((linked(orphan), linked(talk)), (0, 1));
        let conv = |id: i64| -> (i64, serde_json::Value, serde_json::Value, serde_json::Value) {
            let json = |s: Option<String>| s.map_or(serde_json::Value::Null, |s| serde_json::from_str(&s).unwrap());
            c.query_row("SELECT created_at, messages, summary, setup FROM conversations WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, json(r.get(1)?), json(r.get(2)?), json(r.get(3)?)))
            })
            .unwrap()
        };
        let (at, messages, summary, setup) = conv(linked(write));
        assert_eq!((at, setup["title"].as_str(), messages[0]["text"].as_str()), (100, Some("Lieferung"), Some("Schreib eine E-Mail.")));
        assert_eq!((messages[1]["text"].as_str(), messages[1]["feedback"]["attempt_id"].as_i64()), (Some("Ich bin gegehen."), Some(write)));
        assert_eq!(messages[1]["feedback"]["errors"][0]["right"], "gegangen");
        assert_eq!((summary["summary"].as_str(), summary["focus"][0].as_str()), (Some("Gut."), Some("„a“ → „b“: c")));
        let (_, messages, ..) = conv(linked(sentence));
        assert_eq!(messages[0]["text"], "Wie geht ihr damit um?\n\nAusdrücke: in Kauf nehmen · auf Dauer");
        assert_eq!(conv(1).3["title"], "Arzttermin vereinbaren");
        assert_eq!(c.query_row("SELECT COUNT(*) FROM conversations", [], |r| r.get::<_, i64>(0)).unwrap(), 3, "unanswered tasks are dropped");
        assert_eq!(c.query_row("SELECT COUNT(*) FROM errors WHERE attempt_id = ?1", [write], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert!(!c.query_row("SELECT value FROM settings WHERE key = 'settings'", [], |r| r.get::<_, String>(0)).unwrap().contains("article_sources"));
        assert_eq!(c.query_row("SELECT COUNT(*) FROM pragma_table_info('vocab') WHERE name = 'chunk_id'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert!(backup_before_upgrade(path).unwrap().is_none(), "only once");
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backups_and_restore_roundtrip() {
        let dir = std::env::temp_dir().join(format!("deutsch-restore-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("deutsch.db");
        let path_str = db_path.to_str().unwrap();
        let cloud = dir.join("cloud");
        let cur = Curriculum::load().unwrap();

        let mut conn = open(path_str).unwrap();
        sync_cards(&conn, &cur).unwrap();
        vocab_save(&conn, None, "to notice", "bemerken", "Er ___ nichts.", &["bemerkte".into()], "", "", 100).unwrap();
        let snap = backup_with(&conn, path_str, "2026-11-20", Some(cloud.clone()), 14).unwrap().unwrap();
        assert!(snap.exists() && cloud.join("deutsch-2026-11-20.db").exists());
        assert!(backup_with(&conn, path_str, "2026-11-20", Some(cloud.clone()), 14).unwrap().is_none(), "same tag runs once");

        vocab_save(&conn, None, "to forget", "vergessen", "Er ___ alles.", &["vergaß".into()], "", "", 200).unwrap();
        assert_eq!(vocab_list(&conn).unwrap().len(), 2);

        // Listing (local preferred on duplicate name, cloud-only included) and path-traversal guards.
        std::fs::copy(&snap, cloud.join("deutsch-2026-11-19.db")).unwrap();
        let listed = list_backups_in(path_str, Some(cloud.clone())).unwrap();
        assert!(listed.iter().any(|b| b.name == "deutsch-2026-11-20.db" && b.source == "local"));
        assert!(!listed.iter().any(|b| b.name == "deutsch-2026-11-20.db" && b.source == "icloud"));
        assert!(listed.iter().any(|b| b.name == "deutsch-2026-11-19.db" && b.source == "icloud"));
        assert!(resolve_backup_path_in(path_str, "../deutsch.db", "local", Some(cloud.clone())).is_err());
        assert!(resolve_backup_path_in(path_str, "not-a-db.txt", "local", Some(cloud.clone())).is_err());
        assert!(resolve_backup_path_in(path_str, "deutsch-2026-11-20.db", "local", Some(cloud.clone())).is_ok());

        // Invalid & foreign files leave live DB intact.
        let bad = dir.join("bad.db");
        std::fs::write(&bad, b"not a sqlite file").unwrap();
        assert!(restore_from_file_with(&mut conn, path_str, &bad, &cur, &[], None).is_err());
        let foreign = dir.join("foreign.db");
        Connection::open(&foreign).unwrap().execute_batch("CREATE TABLE other (x INTEGER);").unwrap();
        assert!(restore_from_file_with(&mut conn, path_str, &foreign, &cur, &[], None).is_err());
        assert_eq!(vocab_list(&conn).unwrap().len(), 2);

        // Restoring valid snapshot rolls back and creates a safety backup; restoring safety bytes brings back both.
        let safety = restore_from_file_with(&mut conn, path_str, &snap, &cur, &[], None).unwrap().unwrap();
        assert!(safety.exists());
        let after = vocab_list(&conn).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].de, "bemerken");

        let safety_bytes = std::fs::read(&safety).unwrap();
        restore_from_bytes_with(&mut conn, path_str, &safety_bytes, &cur, &[], None).unwrap();
        assert_eq!(vocab_list(&conn).unwrap().len(), 2);

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn undo_reviews_followups_and_bank_accept() {
        let (conn, _) = test_db();
        let now = 1_800_000_000;

        // Undo restores both topic cards and newly created form rows, and works once.
        let card = get_card(&conn, "praeteritum").unwrap().unwrap();
        let snap = card_snapshot(&conn, "card", "praeteritum").unwrap();
        store_undo(&conn, 1, "card", "praeteritum", snap.as_deref(), now).unwrap();
        save_review(&conn, &card, &fsrs::schedule(&card.memory(), 3, now, &fsrs::TOPIC), now).unwrap();
        assert!(undo_review(&conn, 1).unwrap().is_some());
        let back = get_card(&conn, "praeteritum").unwrap().unwrap();
        assert_eq!((back.state, back.reps, back.introduced_at), (fsrs::NEW, 0, None));
        assert!(undo_review(&conn, 1).unwrap().is_none());

        store_undo(&conn, 2, "form", "verben:nehmen", None, now).unwrap();
        save_form_review(&conn, "verben:nehmen", &fsrs::schedule(&FormCard::default().memory(), 1, now, &fsrs::FORM), now, true).unwrap();
        undo_review(&conn, 2).unwrap();
        assert!(form_card(&conn, "verben:nehmen").unwrap().is_none());

        // Pre-lapse state persists, recovers on follow-up, and undoes cleanly (including legacy snapshots).
        conn.execute(
            "UPDATE cards SET state = ?2, due = ?3, stability = 60.0, difficulty = 5.0, reps = 6, last_review = ?4 WHERE item_id = 'praeteritum'",
            params!["praeteritum", fsrs::REVIEW, now, now - 60 * 86_400],
        )
        .unwrap();
        let mature = get_card(&conn, "praeteritum").unwrap().unwrap();
        let lapsed = fsrs::schedule(&mature.memory(), 1, now, &fsrs::TOPIC);
        save_review(&conn, &mature, &lapsed, now).unwrap();
        let in_relearn = get_card(&conn, "praeteritum").unwrap().unwrap();
        assert_eq!(in_relearn.state, fsrs::RELEARN);
        assert!((in_relearn.pre_lapse_s - 60.0).abs() < 1e-9);
        let snap2 = card_snapshot(&conn, "card", "praeteritum").unwrap();
        store_undo(&conn, 11, "card", "praeteritum", snap2.as_deref(), lapsed.due).unwrap();
        save_review(&conn, &in_relearn, &fsrs::schedule(&in_relearn.memory(), 3, lapsed.due, &fsrs::TOPIC), lapsed.due).unwrap();
        let after = get_card(&conn, "praeteritum").unwrap().unwrap();
        assert!(after.state == fsrs::REVIEW && (after.stability - 27.0).abs() < 1e-6 && after.pre_lapse_s == 0.0);
        assert!(undo_review(&conn, 11).unwrap().is_some());
        assert!((get_card(&conn, "praeteritum").unwrap().unwrap().pre_lapse_s - 60.0).abs() < 1e-9);
        let legacy_snap = r#"{"state":1,"due":1800000000,"stability":60.0,"difficulty":5.0,"reps":6,"lapses":0,"last_review":1794816000,"introduced_at":null,"priority":0}"#;
        store_undo(&conn, 12, "card", "praeteritum", Some(legacy_snap), lapsed.due).unwrap();
        assert!(undo_review(&conn, 12).unwrap().is_some());
        assert_eq!(get_card(&conn, "praeteritum").unwrap().unwrap().pre_lapse_s, 0.0);

        // Fitted weights apply only to the fitted profile; degenerate weights fall back to defaults.
        let mut w = fsrs::W.to_vec();
        w[2] = 1.5;
        let s = Settings { fsrs_form: Some(FsrsFit { w: w.clone(), fitted_at: 0, reviews: 300, loss_default: 0.4, loss_fitted: 0.3 }), ..Settings::default() };
        assert!(s.form_profile().w.to_vec() == w && s.topic_profile().w == fsrs::W);
        let mut bad_w = fsrs::W.to_vec();
        bad_w[0] = 0.01;
        bad_w[8] = 0.45;
        let bad_s = Settings { fsrs_form: Some(FsrsFit { w: bad_w.clone(), fitted_at: 0, reviews: 300, loss_default: 0.7, loss_fitted: 0.6 }), ..Settings::default() };
        assert_eq!(bad_s.form_profile().w, fsrs::W);
        log_review(&conn, "form", "verben:nehmen", now - 86_400 * 3, 3, Some(1)).unwrap();
        log_review(&conn, "form", "verben:nehmen", now, 1, Some(2)).unwrap();
        log_review(&conn, "card", "praeteritum", now - 86_400, 1, None).unwrap();
        log_review(&conn, "card", "praeteritum", now, 1, None).unwrap();
        assert_eq!(fsrs::countable_reviews(&review_histories(&conn, "form").unwrap()), 1);
        assert_eq!(misses_since(&conn, "card", "praeteritum", now - 60).unwrap(), 1);
        assert_eq!(misses_since(&conn, "form", "verben:nehmen", now - 60).unwrap(), 1);

        // v5 migration clears degenerate fits, heals crushed form_cards without pulling due dates earlier, and floors collapsed stabilities.
        let mig_path = std::env::temp_dir().join(format!("deutsch-mig-v5-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&mig_path);
        {
            let mc = open(&mig_path.display().to_string()).unwrap();
            put_settings(&mc, &bad_s).unwrap();
            set_fsrs_fit_attempt(&mc, "form", now, 300).unwrap();
            let d0 = now - 4 * 86_400;
            for &(ts, r) in &[(d0, 3u8), (d0 + 600, 3), (d0 + 2 * 86_400, 1), (d0 + 2 * 86_400 + 300, 3), (d0 + 3 * 86_400, 3), (now, 4)] {
                log_review(&mc, "form", "wendungen:mit-absicht", ts, r, None).unwrap();
            }
            // Crushed card (stuck on 1 day with s=1.16) and healthy card already scheduled far out.
            mc.execute(
                "INSERT INTO form_cards (form_id, state, due, stability, difficulty, reps, lapses, last_review, introduced_at)
                 VALUES ('wendungen:mit-absicht', 1, ?1, 1.16, 8.4, 6, 1, ?2, ?3)",
                params![now + 86_400, now, d0],
            ).unwrap();
            mc.execute(
                "INSERT INTO form_cards (form_id, state, due, stability, difficulty, reps, lapses, last_review, introduced_at)
                 VALUES ('verben:kommen', 1, ?1, 20.0, 4.0, 2, 0, ?2, ?3)",
                params![now + 14 * 86_400, now - 86_400, d0],
            ).unwrap();
            mc.execute(
                "INSERT INTO form_cards (form_id, state, due, stability, difficulty, reps, lapses, last_review, introduced_at)
                 VALUES ('rektion:collapsed', 1, ?1, 0.02, 9.9, 5, 3, ?2, ?3)",
                params![now + 86_400, now, d0],
            ).unwrap();
            mc.pragma_update(None, "user_version", 4i64).unwrap();
        }
        {
            let mc = open(&mig_path.display().to_string()).unwrap();
            let repaired_s = get_settings(&mc).unwrap();
            assert!(repaired_s.fsrs_form.is_none());
            assert!(fsrs_fit_attempt(&mc, "form").unwrap().is_none());
            let ma = form_card(&mc, "wendungen:mit-absicht").unwrap().unwrap();
            assert!(ma.stability > 5.0 && ma.due.unwrap() >= now + 4 * 86_400, "mit-absicht not healed: {ma:?}");
            let healthy = form_card(&mc, "verben:kommen").unwrap().unwrap();
            assert_eq!(healthy.due, Some(now + 14 * 86_400));
            let collapsed = form_card(&mc, "rektion:collapsed").unwrap().unwrap();
            assert!((collapsed.stability - fsrs::W[0]).abs() < 1e-9);
        }
        let _ = std::fs::remove_file(&mig_path);

        // Follow-ups stay separate from normal open exercises and discard cleanly; `accept_bank_attempt` is idempotent.
        insert_exercise(&conn, "genus", &serde_json::json!({ "prompt": "follow", "follow_up": { "answer": "x" } }), now).unwrap();
        assert!(!has_open_exercise(&conn, "genus").unwrap() && open_exercise(&conn, "genus").unwrap().is_none());
        let fu_id = open_follow_up(&conn, "genus", now - 60).unwrap().unwrap().id;
        let normal_id = insert_exercise(&conn, "genus", &serde_json::json!({ "prompt": "normal" }), now).unwrap();
        assert_eq!(open_exercise(&conn, "genus").unwrap().unwrap().id, normal_id);
        mark_answered(&conn, fu_id, now).unwrap();
        assert!(open_follow_up(&conn, "genus", now - 60).unwrap().is_none());

        mark_bank_seen(&conn, "ex-1", false, now).unwrap();
        insert_exercise(&conn, "praeteritum", &serde_json::json!({"follow_up": true}), now).unwrap();
        let aid = insert_attempt(&conn, "bank", 0, Some("praeteritum"), "Er ging nach Hause.", &serde_json::json!({"exercise_id": "ex-1", "verdict": "falsch"}), false, now).unwrap();
        insert_error(&conn, aid, "praeteritum", "ging", "lief", "x", now).unwrap();
        accept_bank_attempt(&conn, aid, now + 5).unwrap();
        accept_bank_attempt(&conn, aid, now + 10).unwrap();
        let (seen, correct, last_ok): (i64, i64, bool) = conn
            .query_row("SELECT seen, correct, last_correct FROM bank_seen WHERE exercise_id = 'ex-1'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        assert_eq!((seen, correct, last_ok), (1, 1, true));
        assert_eq!(bank_alternatives_for(&conn, "ex-1").unwrap(), vec!["Er ging nach Hause."]);
        assert!(open_follow_up(&conn, "praeteritum", 0).unwrap().is_none());
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM errors WHERE attempt_id = ?1", [aid], |r| r.get::<_, i64>(0)).unwrap(), 0);

        // Unaccepting reverts verdict, error log, `bank_seen`, and the added alternative (and is idempotent).
        assert_eq!(unaccept_bank_attempt(&conn, aid).unwrap().as_deref(), Some("falsch"));
        assert!(unaccept_bank_attempt(&conn, aid).unwrap().is_none());
        let (seen, correct, last_ok): (i64, i64, bool) = conn
            .query_row("SELECT seen, correct, last_correct FROM bank_seen WHERE exercise_id = 'ex-1'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        assert_eq!((seen, correct, last_ok), (1, 0, false));
        assert!(bank_alternatives_for(&conn, "ex-1").unwrap().is_empty());
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM errors WHERE attempt_id = ?1", [aid], |r| r.get::<_, i64>(0)).unwrap(), 1);
        let reverted = get_attempt(&conn, aid).unwrap().unwrap();
        assert_eq!(reverted.feedback["verdict"].as_str(), Some("falsch"));
        assert!(reverted.feedback.get("accepted").is_none());

        // Pre-existing alternatives survive an accept -> unaccept cycle on another attempt.
        conn.execute("INSERT INTO bank_alternatives (exercise_id, response, created_at) VALUES ('ex-1', 'Er ging heim.', ?1)", [now]).unwrap();
        let aid2 = insert_attempt(&conn, "bank", 0, Some("praeteritum"), "Er ging heim.", &serde_json::json!({"exercise_id": "ex-1", "verdict": "fast"}), false, now + 20).unwrap();
        mark_bank_seen(&conn, "ex-1", false, now + 20).unwrap();
        accept_bank_attempt(&conn, aid2, now + 25).unwrap();
        assert_eq!(unaccept_bank_attempt(&conn, aid2).unwrap().as_deref(), Some("fast"));
        assert_eq!(bank_alternatives_for(&conn, "ex-1").unwrap(), vec!["Er ging heim."]);

        // Undoing a bank answer restores `bank_seen`, credited `form_cards`/`review_log`, and deletes attempt + errors (but refuses rated attempts).
        let prev_seen = bank_seen_snapshot(&conn, "ex-fresh").unwrap();
        assert!(prev_seen.is_none());
        let credit_snap = card_snapshot(&conn, "form", "rektion:warten").unwrap();
        let credit_sched = fsrs::schedule(&fsrs::Memory::default(), 4, now + 30, &fsrs::FORM);
        save_form_review(&conn, "rektion:warten", &credit_sched, now + 30, false).unwrap();
        let credit_log_id = log_review(&conn, "form", "rektion:warten", now + 30, 4, None).unwrap();
        let aid3 = insert_attempt(&conn, "bank", 0, Some("praeteritum"), "auf | einen", &serde_json::json!({"exercise_id": "ex-fresh", "verdict": "richtig"}), true, now + 30).unwrap();
        mark_bank_seen(&conn, "ex-fresh", true, now + 30).unwrap();
        store_bank_answer_undo(&conn, aid3, prev_seen, vec![FormCreditUndo { form_id: "rektion:warten".into(), prev_snapshot: credit_snap, log_id: credit_log_id }]).unwrap();
        set_attempt_rating(&conn, aid3, 3).unwrap();
        assert!(!undo_bank_answer(&conn, aid3).unwrap());
        conn.execute("UPDATE attempts SET rating = NULL WHERE id = ?1", [aid3]).unwrap();
        assert!(undo_bank_answer(&conn, aid3).unwrap());
        assert!(get_attempt(&conn, aid3).unwrap().is_none());
        assert!(bank_seen_snapshot(&conn, "ex-fresh").unwrap().is_none());
        assert!(form_card(&conn, "rektion:warten").unwrap().is_none());
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM review_log WHERE id = ?1", [credit_log_id], |r| r.get::<_, i64>(0)).unwrap(), 0);

        // Undoing an AI drill answer deletes attempt/errors/improvements and reopens the exercise.
        let drill_ex = insert_exercise(&conn, "futur2", &serde_json::json!({ "prompt": "ai" }), now + 40).unwrap();
        mark_answered(&conn, drill_ex, now + 45).unwrap();
        assert!(open_exercise(&conn, "futur2").unwrap().is_none());
        let daid = insert_attempt(&conn, "drill", drill_ex, Some("futur2"), "wird gemacht haben", &serde_json::json!({"target": "incorrect"}), false, now + 45).unwrap();
        insert_error(&conn, daid, "futur2", "wird", "werde", "x", now + 45).unwrap();
        set_attempt_rating(&conn, daid, 1).unwrap();
        assert!(!undo_drill_answer(&conn, daid).unwrap());
        conn.execute("UPDATE attempts SET rating = NULL WHERE id = ?1", [daid]).unwrap();
        assert!(undo_drill_answer(&conn, daid).unwrap());
        assert!(get_attempt(&conn, daid).unwrap().is_none());
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM errors WHERE attempt_id = ?1", [daid], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(open_exercise(&conn, "futur2").unwrap().map(|e| e.id), Some(drill_ex));
    }

    #[test]
    fn errors_improvements_and_rechecks() {
        let dir = std::env::temp_dir().join(format!("deutsch-err-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("test.db");
        let path_str = db_path.to_str().unwrap();
        let cur = Curriculum::load().unwrap();
        let conn = open(path_str).unwrap();
        sync_cards(&conn, &cur).unwrap();
        let now = 1_800_000_000;

        // Error profile separates free production vs bank, skips forms, and deduplicates recent errors.
        let fb_empty = serde_json::json!({});
        for (kind, wrong) in [("translate", "gehte"), ("talk", "gehte"), ("bank", "denkte"), ("form", "gehte")] {
            let a = insert_attempt(&conn, kind, 0, None, "x", &fb_empty, false, 100).unwrap();
            insert_error(&conn, a, "praeteritum", wrong, "ging", "", 100).unwrap();
        }
        assert_eq!(error_topic_counts(&conn, 0).unwrap(), [("praeteritum".to_string(), 2, 1)]);
        assert_eq!(recent_errors_for(&conn, "praeteritum", 5).unwrap().len(), 2);

        // Recording/replacing feedback never pulls FSRS cards forward, skips unlocated errors,
        // stores Schreiben `better`, and deletes open (but not cleared) `error_targets` on recheck.
        let topic = &cur.items[0].id;
        let card = get_card(&conn, topic).unwrap().unwrap();
        save_review(&conn, &card, &fsrs::schedule(&card.memory(), 3, now, &fsrs::TOPIC), now).unwrap();
        let due_before = get_card(&conn, topic).unwrap().unwrap().due;

        let fb1 = serde_json::json!({
            "corrected": "Ich gehe nach Hause.",
            "better": "Ich mache mich auf den Heimweg.",
            "improvements": [
                { "original": "ohne Problem", "better": "einwandfrei", "why": "idiomatischer" },
                { "original": "gleich", "better": "gleich", "why": "no-op" }
            ]
        });
        let errs = [
            ErrorItem { wrong: "zu Hause".into(), right: "nach Hause".into(), tag: topic.clone(), explanation: "Richtung".into(), ..Default::default() },
            ErrorItem { wrong: "phantom".into(), right: "x".into(), tag: "wortwahl".into(), explanation: "ghost".into(), unlocated: true, ..Default::default() },
        ];
        let aid = crate::ai::record_feedback(&conn, "talk", 1, None, "Ich gehe zu Hause.", &fb1, &errs, now + 10).unwrap();
        assert_eq!(get_card(&conn, topic).unwrap().unwrap().due, due_before);
        assert!(form_cards(&conn).unwrap().is_empty());
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM errors WHERE attempt_id = ?1", [aid], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM improvements WHERE attempt_id = ?1", [aid], |r| r.get::<_, i64>(0)).unwrap(), 2);

        let err_id: i64 = conn.query_row("SELECT id FROM errors WHERE attempt_id = ?1", [aid], |r| r.get(0)).unwrap();
        let imp_id: i64 = conn.query_row("SELECT id FROM improvements WHERE attempt_id = ?1 LIMIT 1", [aid], |r| r.get(0)).unwrap();
        conn.execute(
            "INSERT INTO error_targets (kind, category, tag, focus, wrong, right, explanation, source_kind, source_id, source_created_at, created_at)
             VALUES ('error', 'Präpositionen', 'lokal', 'nach Hause', 'zu Hause', 'nach Hause', 'x', 'error', ?1, ?2, ?2)",
            params![err_id, now],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO error_targets (kind, category, tag, focus, wrong, right, explanation, source_kind, source_id, source_created_at, created_at, cleared_at)
             VALUES ('improvement', 'Idiomatischer', 'idiomatisch', 'Heimweg', 'a', 'b', 'x', 'improvement', ?1, ?2, ?2, ?2)",
            params![imp_id, now],
        )
        .unwrap();

        let att = get_attempt(&conn, aid).unwrap().unwrap();
        let fb2 = serde_json::json!({ "improvements": [{ "original": "kurz", "better": "knapp", "why": "besser" }] });
        crate::ai::replace_feedback(&conn, &att, &fb2, &[]).unwrap();
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM error_targets WHERE cleared_at IS NULL", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM error_targets WHERE cleared_at IS NOT NULL", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert_eq!(conn.query_row("SELECT better FROM improvements WHERE attempt_id = ?1", [aid], |r| r.get::<_, String>(0)).unwrap(), "knapp");

        // Startup backfill restores back-translation `comparison` improvements from older DBs.
        let fb_cmp = serde_json::json!({
            "comparison": [
                { "learner": "Sport machen", "original": "Sport treiben", "note": "feste Verbindung" },
                { "learner": "", "original": "Hätte ich gewusst", "note": "Bedingungssatz ohne wenn" }
            ]
        });
        let aid_tr = crate::ai::record_feedback(&conn, "translate", 1, None, "x", &fb_cmp, &[], now + 20).unwrap();
        conn.execute("DELETE FROM improvements WHERE attempt_id = ?1", [aid_tr]).unwrap();
        conn.pragma_update(None, "user_version", 2).unwrap();
        drop(conn);
        let reopened = open(path_str).unwrap();
        assert_eq!(reopened.query_row("SELECT COUNT(*) FROM improvements WHERE attempt_id = ?1", [aid_tr], |r| r.get::<_, i64>(0)).unwrap(), 2);
        drop(reopened);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
