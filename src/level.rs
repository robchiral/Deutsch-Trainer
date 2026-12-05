//! CEFR level estimation across observable domains (writing, interaction, grammar),
//! run weekly or on demand and stored as history.

use axum::Json;
use axum::extract::State;
use rusqlite::params;
use serde_json::{Value, json};

use crate::api::{ApiResult, bad_request};
use crate::db::FREE_KINDS_SQL;
use crate::{Shared, ai, prompts, util};

const WINDOW: i64 = 30 * 86_400;
/// Below this many own sentences/texts in the last 30 days, an estimate would be guesswork.
const MIN_TEXTS: i64 = 15;
pub const SCALE: [&str; 8] = ["A2", "B1", "B1+", "B2", "B2+", "C1", "C1+", "C2"];

/// (id, title shown, description for the model)
const DOMAINS: [(&str, &str, &str); 4] = [
    ("korrektheit", "Schreiben: Korrektheit", "grammatical and orthographic accuracy in the learner's own written German"),
    ("ausdruck", "Schreiben: Wortschatz und Ausdruck", "range, precision and idiomaticity of vocabulary and phrasing, text structure"),
    ("interaktion", "Schriftliche Interaktion", "reacting appropriately in written conversations (role plays), register, keeping a conversation going"),
    ("grammatik", "Grammatikkenntnis", "knowledge of grammar rules, shown by accuracy in exercises of different CEFR levels"),
];

struct Evidence {
    text: String,
    own_texts: i64,
    talk_messages: i64,
}

fn collect(st: &Shared, now: i64) -> anyhow::Result<Evidence> {
    let since = now - WINDOW;
    let (own_texts, talk_messages, rows, bank_rows, tag_rows) = {
        let db = st.db();
        let own_texts: i64 = db.query_row(
            &format!(
                "SELECT COUNT(*) FROM attempts WHERE kind IN {FREE_KINDS_SQL} AND COALESCE(json_extract(feedback, '$.local'), 0) = 0 AND created_at >= ?1"
            ),
            [since],
            |r| r.get(0),
        )?;
        let talk_messages: i64 = db.query_row(
            "SELECT COUNT(*) FROM attempts WHERE kind = 'talk' AND created_at >= ?1",
            [since],
            |r| r.get(0),
        )?;
        // Pull per-kind samples directly in SQL so high-volume translate/drill chunks can't crowd out essays or chats.
        let pull = |sql: &str, limit: i64| -> anyhow::Result<Vec<(i64, String, String, String)>> {
            let mut stmt = db.prepare(sql)?;
            let rows = stmt
                .query_map(params![since, limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(rows)
        };
        let mut selected: Vec<(i64, String, String, String)> = Vec::new();
        selected.extend(pull("SELECT id, kind, answer, feedback FROM attempts WHERE kind = 'write' AND created_at >= ?1 ORDER BY id DESC LIMIT ?2", 12)?);
        selected.extend(pull("SELECT id, kind, answer, feedback FROM attempts WHERE kind = 'talk' AND created_at >= ?1 ORDER BY id DESC LIMIT ?2", 12)?);
        selected.extend(pull(
            "SELECT id, kind, answer, feedback FROM attempts WHERE kind IN ('sentence', 'read') AND created_at >= ?1 ORDER BY id DESC LIMIT ?2",
            10,
        )?);
        let fill = 40i64.saturating_sub(selected.len() as i64);
        if fill > 0 {
            selected.extend(pull(
                "SELECT id, kind, answer, feedback FROM attempts WHERE kind IN ('translate', 'drill') AND COALESCE(json_extract(feedback, '$.local'), 0) = 0 AND created_at >= ?1 ORDER BY id DESC LIMIT ?2",
                fill,
            )?);
        }
        selected.sort_by(|a, b| b.0.cmp(&a.0));
        let rows: Vec<(String, String, String)> = selected.into_iter().map(|(_, k, a, f)| (k, a, f)).collect();
        let mut stmt = db.prepare("SELECT item_id, correct FROM attempts WHERE kind = 'bank' AND created_at >= ?1 AND item_id IS NOT NULL")?;
        let bank_rows: Vec<(String, bool)> =
            stmt.query_map([since], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        let mut stmt = db.prepare(
            "SELECT e.tag, COUNT(*) FROM errors e JOIN attempts a ON a.id = e.attempt_id
             WHERE e.created_at >= ?1 AND a.kind <> 'form' GROUP BY e.tag ORDER BY 2 DESC LIMIT 10",
        )?;
        let tag_rows: Vec<(String, i64)> =
            stmt.query_map([since], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        (own_texts, talk_messages, rows, bank_rows, tag_rows)
    };

    let mut lines = Vec::new();
    for (kind, answer, feedback) in &rows {
        let label = match kind.as_str() {
            "write" => "Schreiben",
            "sentence" => "Schreiben (Sätze)",
            "read" => "Lesen (Reaktion)",
            "talk" => "Gespräch",
            "translate" => "Rückübersetzung",
            _ => "Kurze Aufgabe",
        };
        let fb: Value = serde_json::from_str(feedback).unwrap_or_default();
        let cefr = fb["_cefr"].as_str().filter(|s| !s.is_empty()).map(|c| format!(" {c}")).unwrap_or_default();
        let corrected = fb["corrected"].as_str();
        let errors: Vec<String> = fb["errors"]
            .as_array()
            .map(|a| a.iter().take(5).map(|e| format!("{} → {}", e["wrong"].as_str().unwrap_or(""), e["right"].as_str().unwrap_or(""))).collect())
            .unwrap_or_default();
        let fixes = corrected.map_or(0, |c| crate::text::diff_hunks(answer, c).len());
        let total_words = answer.split_whitespace().count();
        let (text, trunc_note) = if answer.chars().count() > 1200 {
            (format!("{}…", answer.chars().take(1200).collect::<String>()), format!(" ({total_words} Wörter gesamt)"))
        } else {
            (answer.clone(), String::new())
        };
        lines.push(format!(
            "[{label}{cefr}]{trunc_note} {text}\n  Korrekturen: {fixes}{}",
            if errors.is_empty() { String::new() } else { format!(" ({})", errors.join("; ")) }
        ));
    }
    // Bank exercise accuracy per level.
    let mut by_level: std::collections::BTreeMap<String, (i64, i64)> = Default::default();
    for (item, ok) in bank_rows {
        if let Some(i) = st.cur.get(&item) {
            let e = by_level.entry(i.level.clone()).or_default();
            e.0 += ok as i64;
            e.1 += 1;
        }
    }
    let accuracy: Vec<String> = by_level.iter().map(|(l, (ok, n))| format!("{l}: {ok} von {n} richtig ({} %)", ok * 100 / n.max(&1))).collect();
    // Most frequent error tags.
    let tags: Vec<String> = tag_rows.into_iter().map(|(t, n)| format!("{} ({n}×)", st.cur.tag_title(&t))).collect();
    let text = format!(
        "Grammar exercises by level (last 30 days): {}\nMost frequent error topics: {}\n\nOwn texts, newest first ({} in total, {} conversation messages):\n{}",
        if accuracy.is_empty() { "none".into() } else { accuracy.join("; ") },
        if tags.is_empty() { "none".into() } else { tags.join(", ") },
        own_texts,
        talk_messages,
        lines.join("\n")
    );
    Ok(Evidence { text, own_texts, talk_messages })
}

fn history(db: &rusqlite::Connection) -> anyhow::Result<Vec<(i64, String)>> {
    let mut stmt = db.prepare("SELECT created_at, result FROM level_estimates ORDER BY id DESC LIMIT 20")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// Latest estimates (newest first), whether a new one is due (weekly) and whether there is enough data.
pub async fn get(State(st): State<Shared>) -> ApiResult {
    let now = util::now();
    let (own_texts, raw_history) = {
        let db = st.db();
        let own_texts: i64 = db.query_row(
            &format!(
                "SELECT COUNT(*) FROM attempts WHERE kind IN {FREE_KINDS_SQL} AND COALESCE(json_extract(feedback, '$.local'), 0) = 0 AND created_at >= ?1"
            ),
            [now - WINDOW],
            |r| r.get(0),
        )?;
        (own_texts, history(&db)?)
    };
    let history: Vec<Value> = raw_history
        .into_iter()
        .map(|(at, res)| json!({ "created_at": at, "result": serde_json::from_str::<Value>(&res).unwrap_or_default() }))
        .collect();
    let enough = own_texts >= MIN_TEXTS;
    let due = enough && history.first().and_then(|h| h["created_at"].as_i64()).is_none_or(|at| now - at >= util::WEEK);
    let domains: Vec<Value> = DOMAINS.iter().map(|d| json!({ "id": d.0, "title": d.1 })).collect();
    Ok(Json(json!({
        "history": history, "due": due, "enough": enough, "own_texts": own_texts, "min_texts": MIN_TEXTS,
        "domains": domains, "scale": SCALE,
    })))
}

pub async fn create(State(st): State<Shared>) -> ApiResult {
    let Ok(_guard) = st.try_inflight("level_estimate") else {
        return Err(bad_request("Die Einschätzung wird gerade erstellt – gleich ist sie da."));
    };
    let now = util::now();
    let ev = collect(&st, now)?;
    if ev.own_texts < MIN_TEXTS {
        return Err(bad_request(&format!("Noch zu wenige eigene Texte für eine ehrliche Einschätzung ({} von {MIN_TEXTS})", ev.own_texts)));
    }
    // Include written interaction only when conversation samples exist.
    let domains: Vec<String> =
        DOMAINS.iter().filter(|d| d.0 != "interaktion" || ev.talk_messages >= 5).map(|d| format!("{}: {}", d.0, d.2)).collect();
    let (system, user) = prompts::level_estimate(&domains.join("\n"), &ev.text);
    let mut est: prompts::LevelEstimate = ai::ask_timeout(&st, &system, &user, 0.2, std::time::Duration::from_secs(90)).await?;
    est.domains.retain(|d| DOMAINS.iter().any(|x| x.0 == d.id));
    for d in &mut est.domains {
        if !SCALE.contains(&d.level.as_str()) {
            d.level = "–".into();
        }
    }
    let result = serde_json::to_value(&est)?;
    st.db().execute("INSERT INTO level_estimates (created_at, result) VALUES (?1, ?2)", params![now, result.to_string()])?;
    Ok(Json(json!({ "created_at": now, "result": result })))
}
