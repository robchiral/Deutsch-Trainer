//! Back-translation: German texts are split into chunks and translated to English; the
//! learner translates each chunk back and compares with the original.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};
use axum::Json;
use axum::extract::{Path, State};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::ai;
use crate::api::{ApiResult, bad_request, not_found};
use crate::curriculum::Item;
use crate::db::{self, Chunk};
use crate::prompts::{self, BacktranslationFeedback, GeneratedPassage, Translations};
use crate::{Shared, text, util};

const BATCH: usize = 10;
const MAX_TRANSLATE_CONCURRENCY: usize = 3;

async fn translate_batch(st: Shared, batch: Vec<(usize, String)>) -> Result<Vec<(usize, String)>> {
    let mut missing = batch;
    let mut out = Vec::new();
    for _ in 0..2 {
        let segs: Vec<(usize, &str)> = missing.iter().enumerate().map(|(k, (_, de))| (k + 1, de.as_str())).collect();
        let (system, user) = prompts::translate_segments(&segs);
        let t: Translations = ai::ask_fast_timeout(&st, &system, &user, 0.2, Duration::from_secs(75)).await?;
        let mut filled = vec![false; missing.len()];
        for tr in t.translations {
            if tr.n >= 1 && tr.n <= missing.len() && !filled[tr.n - 1] && !tr.en.trim().is_empty() {
                filled[tr.n - 1] = true;
                out.push((missing[tr.n - 1].0, tr.en.trim().to_string()));
            }
        }
        missing = missing.into_iter().zip(filled).filter_map(|(item, ok)| (!ok).then_some(item)).collect();
        if missing.is_empty() {
            return Ok(out);
        }
    }
    bail!("Übersetzung unvollständig: {} Abschnitt(e) fehlen", missing.len())
}

async fn translate_all(st: &Shared, chunks: &[String]) -> Result<Vec<String>> {
    let sem = Arc::new(Semaphore::new(MAX_TRANSLATE_CONCURRENCY));
    let mut set = JoinSet::new();
    let indexed: Vec<(usize, String)> = chunks.iter().cloned().enumerate().collect();
    for batch in indexed.chunks(BATCH) {
        let (st, sem, batch) = (st.clone(), sem.clone(), batch.to_vec());
        set.spawn(async move {
            let _permit = sem.acquire_owned().await?;
            translate_batch(st, batch).await
        });
    }
    let mut english = vec![String::new(); chunks.len()];
    while let Some(res) = set.join_next().await {
        for (i, en) in res?? {
            english[i] = en;
        }
    }
    Ok(english)
}

#[derive(Deserialize)]
pub struct NewPassage {
    #[serde(default)]
    title: String,
    text: String,
}

pub async fn create(State(st): State<Shared>, Json(req): Json<NewPassage>) -> ApiResult {
    let chunks = text::split_chunks(&req.text);
    if chunks.is_empty() {
        return Err(bad_request("Der Text ist leer"));
    }
    let english = translate_all(&st, &chunks).await?;
    let title = match req.title.trim() {
        "" => chunks[0].split_whitespace().take(6).collect::<Vec<_>>().join(" ") + " …",
        t => t.to_string(),
    };
    let pairs: Vec<(String, String)> = chunks.into_iter().zip(english).collect();
    let id = db::insert_passage(&st.db(), &title, "paste", &pairs, util::now())?;
    Ok(Json(json!({ "id": id })))
}

#[derive(Deserialize)]
pub struct GenRequest {
    #[serde(default)]
    topic: String,
    level: String,
    text_type: String,
    sentences: u32,
}

fn recent_passage_titles(conn: &rusqlite::Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT title FROM passages ORDER BY id DESC LIMIT 10")?;
    Ok(stmt.query_map([], |r| r.get::<_, String>(0))?.filter_map(|r| r.ok()).collect())
}

pub async fn generate(State(st): State<Shared>, Json(req): Json<GenRequest>) -> ApiResult {
    let topic = match req.topic.trim() {
        "" => util::pick(&prompts::TOPICS).to_string(),
        t => t.to_string(),
    };
    let (focus, avoid) = (weak_topics(&st, 3)?, recent_passage_titles(&st.db())?);
    let (system, user) = prompts::passage_generate(&topic, &req.level, &req.text_type, req.sentences.clamp(4, 30), &focus, &avoid);
    let p: GeneratedPassage = ai::ask_timeout(&st, &system, &user, 0.8, Duration::from_secs(90)).await?;
    let segs: Vec<_> = p.segments.iter().filter(|s| !s.de.trim().is_empty() && !s.en.trim().is_empty()).collect();
    let de: Vec<&str> = segs.iter().map(|s| s.de.as_str()).collect();
    // Group generated sentences like pasted text so salutations/closings never stand alone.
    let pairs: Vec<(String, String)> = text::group(&de, &vec![false; de.len()])
        .into_iter()
        .map(|r| {
            let part = &segs[r];
            let de = part.iter().flat_map(|s| s.de.split_whitespace()).collect::<Vec<_>>().join(" ");
            let en = part.iter().flat_map(|s| s.en.split_whitespace()).collect::<Vec<_>>().join(" ");
            (de, en)
        })
        .collect();
    if pairs.is_empty() {
        return Err(anyhow::anyhow!("Das Modell hat einen leeren Text geliefert").into());
    }
    let title = if p.title.trim().is_empty() { topic } else { p.title.trim().to_string() };
    let id = db::insert_passage(&st.db(), &title, "generated", &pairs, util::now())?;
    Ok(Json(json!({ "id": id })))
}

/// Up to `n` grammar topics the learner got wrong lately (30 days; errors in free production count double, at least
/// two points), drawn weighted by frequency from the eight most frequent so consecutive texts vary.
fn weak_topics(st: &Shared, n: usize) -> Result<Vec<&Item>> {
    let counts = db::error_topic_counts(&st.db(), util::now() - 30 * 86_400)?;
    let mut pool: Vec<(&Item, i64)> =
        counts.into_iter().filter_map(|(tag, free, bank)| Some((st.cur.get(&tag)?, 2 * free + bank))).filter(|(_, w)| *w >= 2).collect();
    pool.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.id.cmp(&b.0.id)));
    pool.truncate(8);
    let mut out = Vec::new();
    while out.len() < n && !pool.is_empty() {
        let mut r = util::rand_below(pool.iter().map(|p| p.1).sum::<i64>() as usize) as i64;
        let i = pool.iter().position(|p| {
            r -= p.1;
            r < 0
        });
        out.push(pool.remove(i.unwrap_or(0)).0);
    }
    Ok(out)
}

pub async fn list(State(st): State<Shared>) -> ApiResult {
    Ok(Json(json!({ "passages": db::list_passages(&st.db())? })))
}

pub async fn get(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    let db = st.db();
    let title = db::passage_title(&db, id)?.ok_or_else(|| not_found("Text"))?;
    Ok(Json(json!({ "id": id, "title": title, "chunks": db::passage_chunks(&db, id)? })))
}

pub async fn delete(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    db::delete_passage(&st.db(), id)?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn reset(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    db::reset_passage(&st.db(), id)?;
    Ok(Json(json!({ "ok": true })))
}

async fn generate_chunk_glosses(st: &Shared, chunk: &Chunk) -> Result<Vec<prompts::Gloss>> {
    let (system, user) = prompts::chunk_glosses(&chunk.english, &chunk.german);
    let g: prompts::Glosses = ai::ask_fast(st, &system, &user, 0.2).await?;
    let glosses: Vec<prompts::Gloss> = g
        .glosses
        .into_iter()
        .filter(|x| !x.en.trim().is_empty() && text::contains_whole_phrase(&chunk.english, x.en.trim()) && !x.de.trim().is_empty())
        .map(prompts::tidy_gloss)
        .take(8)
        .collect();
    let json = serde_json::to_string(&glosses)?;
    db::set_chunk_glosses(&st.db(), chunk.id, &json)?;
    Ok(glosses)
}

/// Generates and caches phrase hints for a chunk on demand.
pub async fn glosses(State(st): State<Shared>, Path(id): Path<i64>) -> ApiResult {
    let load = |conn: &rusqlite::Connection| -> Result<Option<Value>> {
        Ok(db::chunk_glosses(conn, id)?.map(|s| serde_json::from_str::<Value>(&s).unwrap_or(json!([]))))
    };
    if let Some(hit) = load(&st.db())? {
        return Ok(Json(json!({ "glosses": hit })));
    }
    let chunk = db::get_chunk(&st.db(), id)?.ok_or_else(|| not_found("Abschnitt"))?;
    match st
        .cached_or_spawn(format!("chunk_glosses:{id}"), Duration::from_secs(45), "timeout", load, move |st_bg| async move {
            Ok(serde_json::to_value(generate_chunk_glosses(&st_bg, &chunk).await?)?)
        })
        .await
    {
        Ok(glosses) => Ok(Json(json!({ "glosses": glosses }))),
        Err(e) if e.to_string() == "timeout" => Ok(Json(json!({ "glosses": [] }))),
        Err(e) => Err(e.into()),
    }
}

pub async fn grade(st: &Shared, chunk: &Chunk, answer: &str) -> Result<BacktranslationFeedback> {
    let context = {
        let db = st.db();
        let mut parts = Vec::new();
        if chunk.idx >= 2
            && let Some(prev2) = db::chunk_german_at(&db, chunk.passage_id, chunk.idx - 2)?
        {
            parts.push(prev2);
        }
        if chunk.idx >= 1
            && let Some(prev1) = db::chunk_german_at(&db, chunk.passage_id, chunk.idx - 1)?
        {
            parts.push(prev1);
        }
        parts.join("\n")
    };
    ai::grade_timeout(
        st,
        prompts::backtranslation_grade(&chunk.english, &chunk.german, &context, answer, st.cur.tag_list()),
        answer,
        0.1,
        Duration::from_secs(75),
    )
    .await
}

/// Rechecks a back-translation attempt with the same grading prompt.
pub async fn recheck(st: &Shared, attempt: &db::Attempt) -> ApiResult {
    let chunk = db::get_chunk(&st.db(), attempt.ref_id)?.ok_or_else(|| not_found("Abschnitt"))?;
    let fb = grade(st, &chunk, &attempt.answer).await?;
    let feedback = serde_json::to_value(&fb)?;
    ai::replace_feedback(&st.db(), attempt, &feedback, &fb.errors)?;
    Ok(Json(json!({ "attempt_id": attempt.id, "feedback": feedback, "original": chunk.german })))
}

#[derive(Deserialize)]
pub struct ChunkAnswer {
    answer: String,
}

pub async fn answer(State(st): State<Shared>, Path(id): Path<i64>, Json(req): Json<ChunkAnswer>) -> ApiResult {
    let answer = req.answer.trim();
    if answer.is_empty() {
        return Err(bad_request("Bitte zuerst eine Antwort eingeben"));
    }
    let chunk = db::get_chunk(&st.db(), id)?.ok_or_else(|| not_found("Abschnitt"))?;
    let fb = grade(&st, &chunk, answer).await?;
    let feedback: Value = serde_json::to_value(&fb)?;
    let now = util::now();
    let (attempt_id, passage_done) = {
        let db = st.db();
        db::with_tx(&db, || {
            let aid = ai::record_feedback(&db, "translate", chunk.id, None, answer, &feedback, &fb.errors, now)?;
            db::mark_chunk_done(&db, chunk.id, now)?;
            let done = db::passage_all_done(&db, chunk.passage_id)?;
            Ok((aid, done))
        })?
    };
    if passage_done {
        crate::error_practice::spawn_curate_now(st.clone());
    }
    Ok(Json(json!({
        "attempt_id": attempt_id,
        "feedback": feedback,
        "original": chunk.german,
    })))
}
