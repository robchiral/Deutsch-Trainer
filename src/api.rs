use std::collections::HashMap;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Json, Path, Request, State};
use axum::http::{Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::ai;
use crate::curriculum::LEVELS;
use crate::db::{self, Settings};
use crate::{bank_api, forms_api};
use crate::drill;
use crate::passages;
use crate::{Shared, fsrs, util};

pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        let e = e.into();
        eprintln!("error: {e:#}");
        Self { status: StatusCode::INTERNAL_SERVER_ERROR, message: format!("{e:#}") }
    }
}

pub fn bad_request(msg: &str) -> ApiError {
    ApiError { status: StatusCode::BAD_REQUEST, message: msg.to_string() }
}

pub fn not_found(what: &str) -> ApiError {
    ApiError { status: StatusCode::NOT_FOUND, message: format!("{what} nicht gefunden") }
}

pub type ApiResult<T = Value> = Result<Json<T>, ApiError>;

pub fn router(state: Shared) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/drill/next", get(drill::next))
        .route("/api/drill/undo", post(drill::undo))
        .route("/api/drill/answer", post(drill::answer))
        .route("/api/drill/undo-answer", post(drill::undo_answer))
        .route("/api/drill/rate", post(drill::rate))
        .route("/api/drill/skip", post(drill::skip))
        .route("/api/passages", get(passages::list).post(passages::create))
        .route("/api/passages/generate", post(passages::generate))
        .route("/api/passages/{id}", get(passages::get).delete(passages::delete))
        .route("/api/daily", get(passages::daily))
        .route("/api/passages/{id}/reset", post(passages::reset))
        .route("/api/chunks/{id}/answer", post(passages::answer))
        .route("/api/bank/answer", post(bank_api::answer))
        .route("/api/forms/next", get(forms_api::next))
        .route("/api/forms/answer", post(forms_api::answer))
        .route("/api/forms/override", post(forms_api::override_typo))
        .route("/api/forms/rate", post(forms_api::rerate))
        .route("/api/forms/undo", post(forms_api::undo_answer))
        .route("/api/level", get(crate::level::get).post(crate::level::create))
        .route("/api/read", get(crate::reading::list).post(crate::reading::create))
        .route("/api/articles", get(crate::articles::list))
        .route("/api/articles/import", post(crate::articles::import))
        .route("/api/read/explain", post(crate::reading::explain))
        .route("/api/read/{id}/prepare", post(crate::reading::prepare))
        .route("/api/read/{id}/react", post(crate::reading::react))
        .route("/api/read/{id}", get(crate::reading::get).delete(crate::reading::delete))
        .route("/api/talk", get(crate::conversation::list).post(crate::conversation::start))
        .route("/api/talk/scenarios", get(crate::conversation::scenarios))
        .route("/api/talk/{id}", get(crate::conversation::get).delete(crate::conversation::delete))
        .route("/api/talk/{id}/say", post(crate::conversation::say))
        .route("/api/talk/{id}/end", post(crate::conversation::end))
        .route("/api/write", get(crate::writing::list).post(crate::writing::submit))
        .route("/api/write/task", post(crate::writing::task))
        .route("/api/write/sentences", get(crate::writing::sentence_list))
        .route("/api/write/sentences/{id}", get(crate::writing::sentence_get).delete(crate::writing::sentence_delete))
        .route("/api/write/sentence/task", post(crate::writing::sentence_task))
        .route("/api/write/sentence/grade", post(crate::writing::sentence_grade))
        .route("/api/write/{id}", get(crate::writing::get).delete(crate::writing::delete))
        .route("/api/vocab", get(forms_api::vocab_list).post(forms_api::vocab_save))
        .route("/api/vocab/card", post(forms_api::vocab_card))
        .route("/api/vocab/{id}", axum::routing::delete(forms_api::vocab_delete))
        .route("/api/vocab/{id}/archive", post(forms_api::vocab_archive))
        .route("/api/passages/chunk/{id}/glosses", get(passages::glosses))
        .route("/api/forms/overview", get(forms_api::overview))
        .route("/api/bank/accept", post(bank_api::accept))
        .route("/api/bank/unaccept", post(bank_api::unaccept))
        .route("/api/bank/undo", post(bank_api::undo_answer))
        .route("/api/recheck", post(recheck))
        .route("/api/stats", get(stats))
        .route("/api/reset", post(reset_progress))
        .route("/api/backups", get(list_backups).post(create_backup))
        .route("/api/backups/restore", post(restore_backup))
        .route("/api/backups/restore-file", post(restore_backup_file).layer(DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/badges", get(badges))
        .route("/api/chatgpt", get(chatgpt_status))
        .route("/api/chatgpt/login", post(chatgpt_login))
        .route("/api/chatgpt/logout", post(chatgpt_logout))
        .route("/api/chatgpt/models", get(chatgpt_models))
        .route("/auth/callback", get(chatgpt_callback))
        .route("/api/extra-new", post(extra_new))
        .route("/api/errors/history", get(crate::error_practice::history))
        .route("/api/error-practice/overview", get(crate::error_practice::overview))
        .route("/api/error-practice/curate", post(crate::error_practice::curate))
        .route("/api/error-practice/add", post(crate::error_practice::add_manual))
        .route("/api/error-practice/next", get(crate::error_practice::next))
        .route("/api/error-practice/answer", post(crate::error_practice::answer))
        .route("/api/error-practice/{id}/dismiss", post(crate::error_practice::dismiss))
        .route("/api/error-practice/{id}/reopen", post(crate::error_practice::reopen))
        .route("/api/stubborn", get(crate::stubborn::overview))
        .route("/api/stubborn/{id}/round", get(crate::stubborn::round))
        .route("/api/stubborn/{id}/answer", post(crate::stubborn::answer))
        .route("/api/stubborn/{id}/sentence", post(crate::stubborn::sentence))
        .route("/api/stubborn/{id}/finish", post(crate::stubborn::finish))
        .route("/api/stubborn/{id}/dismiss", post(crate::stubborn::dismiss))
        .route("/api/fsrs", get(fsrs_status))
        .route("/api/fsrs/optimize", post(fsrs_optimize))
        .route("/api/fsrs/reset", post(fsrs_reset))
        .route("/api/curriculum", get(curriculum))
        .route("/api/cards/{id}/prioritize", post(prioritize))
        .route("/api/cards/{id}/suspend", post(suspend))
        .route("/api/settings", get(get_settings).put(put_settings))
        .layer(middleware::from_fn(local_origin_guard))
        .with_state(state)
}

fn is_local_host(host: &str) -> bool {
    let bare = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    };
    matches!(bare.to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "::1")
}

/// Blocks DNS rebinding (non-local `Host`) and cross-site mutations (`Origin` / `Sec-Fetch-Site`).
async fn local_origin_guard(req: Request, next: Next) -> Response {
    if let Some(host) = req.headers().get(header::HOST).and_then(|h| h.to_str().ok())
        && !is_local_host(host.trim())
    {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "Nur lokaler Zugriff erlaubt" }))).into_response();
    }
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        if let Some(sfs) = req.headers().get("sec-fetch-site").and_then(|h| h.to_str().ok())
            && !matches!(sfs.trim(), "same-origin" | "none")
        {
            return (StatusCode::FORBIDDEN, Json(json!({ "error": "Anfrage von anderer Herkunft blockiert" }))).into_response();
        }
        if let Some(origin) = req.headers().get(header::ORIGIN).and_then(|h| h.to_str().ok()) {
            let allowed = url::Url::parse(origin.trim())
                .ok()
                .is_some_and(|u| u.scheme() == "http" && u.host_str().is_some_and(is_local_host));
            if !allowed {
                return (StatusCode::FORBIDDEN, Json(json!({ "error": "Anfrage von anderer Herkunft blockiert" }))).into_response();
            }
        }
    }
    next.run(req).await
}

async fn health() -> ApiResult {
    Ok(Json(json!({ "ok": true })))
}

async fn stats(State(st): State<Shared>) -> ApiResult {
    let now = util::now();
    let (day_start, _) = util::day_bounds(now);
    let since = util::day_offset(now, -13);
    let year_since = util::day_offset(now, -365);
    let forecast_days: Vec<i64> = (1..=15).map(|d| util::day_offset(now, d)).collect();
    let forecast_start = forecast_days[0];
    let forecast_end = forecast_days[14];

    let (settings, cards, personal_ids, form_cards, streak_dates, attempts_14d, ms_today, bank_rows, error_practice_open, stubborn_open, open_passage, daily) = {
        let db = st.db();
        crate::phrases::release_due(&db, now)?;
        let settings = db::get_settings(&db)?;
        let cards = db::all_cards(&db)?;
        let personal_ids = db::vocab_active_ids(&db)?;
        let form_cards = db::form_cards(&db)?;
        let mut stmt = db.prepare("SELECT DISTINCT date(created_at, 'unixepoch', 'localtime') FROM attempts WHERE created_at >= ?1")?;
        let streak_dates: std::collections::HashSet<String> =
            stmt.query_map([year_since], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<_>>()?;
        let mut stmt = db.prepare("SELECT created_at, kind, correct FROM attempts WHERE created_at >= ?1")?;
        let attempts_14d: Vec<(i64, String, bool)> =
            stmt.query_map([since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        // Today's study time from answer durations (capped at 2 min per answer to ignore pauses).
        let ms_today: i64 = db.query_row(
            "SELECT COALESCE(SUM(MIN(COALESCE(json_extract(feedback, '$.ms'), 0), 120000)), 0) FROM attempts WHERE created_at >= ?1",
            [day_start],
            |r| r.get(0),
        )?;
        let bank_rows = db::bank_progress(&db)?;
        let error_practice_open = crate::error_practice::count_open_all(&db, now)?;
        let stubborn_open = crate::stubborn::count_open(&st, &db, now)?;
        let open_passage = db::open_passage(&db)?;
        let daily = passages::daily_state(&db, now)?;
        (settings, cards, personal_ids, form_cards, streak_dates, attempts_14d, ms_today, bank_rows, error_practice_open, stubborn_open, open_passage, daily)
    };

    let queue = drill::build_queue(&cards, &st.cur, &settings, now, &|id| st.bank.count(id) > 0);
    let (forms_counts, forms_progress) = forms_api::summary_from(&st.forms, &personal_ids, &form_cards, settings.form_limit(), now);

    let mut levels: Vec<Value> = Vec::new();
    for level in LEVELS {
        let (mut new, mut learning, mut review, mut mature, mut suspended, mut total) = (0, 0, 0, 0, 0, 0);
        for item in st.cur.items.iter().filter(|i| i.level == level) {
            let Some(c) = cards.get(&item.id) else { continue };
            total += 1;
            if c.suspended {
                suspended += 1;
            } else if c.state == fsrs::NEW {
                new += 1;
            } else if c.state == fsrs::RELEARN || c.state == fsrs::LEARN {
                learning += 1;
            } else if c.stability >= 21.0 {
                mature += 1;
            } else {
                review += 1;
            }
        }
        levels.push(json!({ "level": level, "new": new, "learning": learning, "review": review, "mature": mature, "suspended": suspended, "total": total }));
    }

    let activity_days: Vec<i64> = (-13..=0).map(|d| util::day_offset(now, d)).collect();
    let mut activity: Vec<Value> = activity_days
        .iter()
        .map(|&d| json!({ "day": d, "drill": 0, "repair": 0, "stubborn": 0, "translate": 0, "bank": 0, "form": 0, "write": 0, "sentence": 0, "talk": 0, "read": 0 }))
        .collect();
    let mut today_total = 0usize;
    let mut today_correct = 0usize;
    for (ts, kind, ok) in &attempts_14d {
        if *ts >= day_start {
            today_total += 1;
            today_correct += *ok as usize;
        }
        let i = activity_days.partition_point(|&d| d <= *ts).saturating_sub(1).min(13);
        let n = activity[i][kind].as_i64().unwrap_or(0);
        activity[i][kind] = json!(n + 1);
        let corr = activity[i]["correct"].as_i64().unwrap_or(0);
        activity[i]["correct"] = json!(corr + *ok as i64);
    }

    let today_date = chrono::Local::now().date_naive();
    let fmt_date = |d: chrono::NaiveDate| d.format("%Y-%m-%d").to_string();
    let mut streak = 0;
    let mut date = if streak_dates.contains(&fmt_date(today_date)) {
        today_date
    } else {
        today_date - chrono::TimeDelta::days(1)
    };
    while streak_dates.contains(&fmt_date(date)) {
        streak += 1;
        date -= chrono::TimeDelta::days(1);
    }

    let minutes_today = (ms_today as f64 / 60_000.0).round() as i64;

    // 14-day review forecast starting tomorrow (DST-safe via local midnight boundaries; archived custom cards excluded).
    let (mut fc_topics, mut fc_forms) = ([0i64; 14], [0i64; 14]);
    let forecast_bucket = |due: i64| -> Option<usize> {
        if due < forecast_start || due >= forecast_end {
            return None;
        }
        Some(forecast_days.partition_point(|&d| d <= due).saturating_sub(1).min(13))
    };
    for c in cards.values().filter(|c| c.state != fsrs::NEW && !c.suspended) {
        if let Some(i) = c.due.and_then(forecast_bucket) {
            fc_topics[i] += 1;
        }
    }
    let active_vocab: std::collections::HashSet<i64> = personal_ids.iter().copied().collect();
    let custom_prefix = format!("{}:", crate::forms::VOCAB_SET);
    for (fid, fc) in &form_cards {
        if fc.state == fsrs::NEW {
            continue;
        }
        if let Some(rest) = fid.strip_prefix(&custom_prefix)
            && !rest.parse::<i64>().is_ok_and(|id| active_vocab.contains(&id))
        {
            continue;
        }
        if let Some(i) = fc.due.and_then(forecast_bucket) {
            fc_forms[i] += 1;
        }
    }
    let forecast: Vec<i64> = fc_topics.iter().zip(&fc_forms).map(|(t, f)| t + f).collect();

    // Coverage per level: single pass over bank exercises, seen exercises, and curriculum topics.
    let level_of = |item: &str| st.cur.get(item).map_or("", |i| i.level.as_str());
    let seen: Vec<(String, bool, bool)> = bank_rows.into_iter().filter(|(id, _, _)| st.bank.get(id).is_some()).collect();
    let last_right = seen.iter().filter(|(_, _, last_ok)| *last_ok).count();
    let mut ex_by_level: HashMap<&str, usize> = HashMap::new();
    for e in &st.bank.exercises {
        *ex_by_level.entry(level_of(&e.item)).or_default() += 1;
    }
    let mut seen_by_level: HashMap<&str, usize> = HashMap::new();
    for (id, _, _) in &seen {
        if let Some(e) = st.bank.get(id) {
            *seen_by_level.entry(level_of(&e.item)).or_default() += 1;
        }
    }
    let mut struct_by_level: HashMap<&str, (usize, usize)> = HashMap::new();
    for item in &st.cur.items {
        let entry = struct_by_level.entry(item.level.as_str()).or_default();
        entry.0 += 1;
        if cards.get(&item.id).is_some_and(|c| c.state != fsrs::NEW) {
            entry.1 += 1;
        }
    }
    let coverage: Vec<Value> = LEVELS
        .iter()
        .map(|level| {
            let (structures, started) = struct_by_level.get(level).copied().unwrap_or((0, 0));
            json!({
                "level": level,
                "exercises": ex_by_level.get(level).copied().unwrap_or(0),
                "seen": seen_by_level.get(level).copied().unwrap_or(0),
                "structures": structures,
                "started": started,
            })
        })
        .collect();

    Ok(Json(json!({
        "counts": queue.counts(now),
        "forms_counts": forms_counts,
        "forms_progress": forms_progress,
        "error_practice_open": error_practice_open,
        "stubborn_open": stubborn_open,
        "open_passage": open_passage,
        "daily": daily,
        "today": { "total": today_total, "correct": today_correct, "streak": streak, "minutes": minutes_today },
        "bank": { "exercises": st.bank.exercises.len(), "seen": seen.len(), "solved": seen.iter().filter(|(_, ok, _)| *ok).count(),
                  "last_right": last_right, "last_wrong": seen.len() - last_right },
        "structures": { "started": cards.values().filter(|c| c.state != fsrs::NEW).count(), "total": st.cur.items.len() },
        "coverage": coverage,
        "forecast": forecast,
        "forecast_split": { "topics": fc_topics, "forms": fc_forms },
        "levels": levels,
        "activity": activity,
    })))
}

async fn reset_progress(State(st): State<Shared>) -> ApiResult {
    let backup = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<String>> {
        let (target, keep, icloud) = {
            let db = st.db();
            let s = db::get_settings(&db)?;
            // Take a safety backup before irreversible reset.
            let target = db::backup_timestamped_snapshot(&db, &st.db_path, "vor-reset")?;
            db::reset_progress(&db)?;
            (target, s.backups_keep as usize, s.icloud_backup)
        };
        if let Some(ref p) = target {
            db::finish_backup(&st.db_path, p, keep, icloud);
        }
        Ok(target.and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())))
    })
    .await
    .map_err(anyhow::Error::from)??;
    Ok(Json(json!({ "ok": true, "backup": backup })))
}

async fn list_backups(State(st): State<Shared>) -> ApiResult {
    let path = st.db_path.clone();
    let backups = tokio::task::spawn_blocking(move || db::list_backups(&path)).await.map_err(anyhow::Error::from)??;
    Ok(Json(json!({ "backups": backups })))
}

async fn create_backup(State(st): State<Shared>) -> ApiResult {
    let (name, backups) = tokio::task::spawn_blocking(move || -> anyhow::Result<(Option<String>, Vec<db::BackupInfo>)> {
        let (created, keep, icloud) = {
            let db = st.db();
            let s = db::get_settings(&db)?;
            let created = db::backup_timestamped_snapshot(&db, &st.db_path, "manuell")?;
            (created, s.backups_keep as usize, s.icloud_backup)
        };
        if let Some(ref p) = created {
            db::finish_backup(&st.db_path, p, keep, icloud);
        }
        let backups = db::list_backups(&st.db_path)?;
        let name = created.and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        Ok((name, backups))
    })
    .await
    .map_err(anyhow::Error::from)??;
    Ok(Json(json!({ "ok": true, "name": name, "backups": backups })))
}

#[derive(Deserialize)]
struct RestoreReq {
    name: String,
    #[serde(default)]
    source: String,
}

async fn run_restore(
    st: Shared,
    stage: impl FnOnce(&str) -> anyhow::Result<std::path::PathBuf> + Send + 'static,
) -> ApiResult {
    let result = tokio::task::spawn_blocking(move || -> Result<(Option<String>, Vec<db::BackupInfo>), String> {
        let staged = stage(&st.db_path).map_err(|e| format!("{e:#}"))?;
        let form_ids: Vec<&str> = st.forms.all.iter().map(|f| f.id.as_str()).collect();
        let (safety, keep, icloud) = {
            let mut db = st.db();
            db::swap_staged_db(&mut db, &st.db_path, &staged, &st.cur, &form_ids).map_err(|e| format!("{e:#}"))?
        };
        if let Some(ref p) = safety {
            db::finish_backup(&st.db_path, p, keep, icloud);
        }
        let backups = db::list_backups(&st.db_path).map_err(|e| format!("{e:#}"))?;
        let name = safety.and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        Ok((name, backups))
    })
    .await
    .map_err(anyhow::Error::from)?
    .map_err(|msg| bad_request(&msg))?;
    Ok(Json(json!({ "ok": true, "backup": result.0, "backups": result.1 })))
}

async fn restore_backup(State(st): State<Shared>, Json(req): Json<RestoreReq>) -> ApiResult {
    run_restore(st, move |db_path| {
        let path = db::resolve_backup_path(db_path, &req.name, &req.source)?;
        db::stage_restore_file(db_path, &path)
    })
    .await
}

async fn restore_backup_file(State(st): State<Shared>, body: Bytes) -> ApiResult {
    if body.is_empty() {
        return Err(bad_request("Leere Datei"));
    }
    run_restore(st, move |db_path| db::stage_restore_bytes(db_path, &body)).await
}

// ---------- personalized FSRS fitting ----------

/// Maps "topic" / "form" to its `review_log.kind`.
fn log_kind(kind: &str) -> Option<&'static str> {
    match kind {
        "topic" => Some("card"),
        "form" => Some("form"),
        _ => None,
    }
}

fn fit_of<'a>(s: &'a Settings, kind: &str) -> &'a Option<db::FsrsFit> {
    if kind == "topic" { &s.fsrs_topic } else { &s.fsrs_form }
}

fn fit_json(fit: &Option<db::FsrsFit>) -> Value {
    match fit {
        Some(f) => json!({
            "fitted_at": f.fitted_at, "reviews": f.reviews,
            "improvement": ((1.0 - f.loss_fitted / f.loss_default) * 100.0).round(),
        }),
        None => Value::Null,
    }
}

async fn fsrs_status(State(st): State<Shared>) -> ApiResult {
    let (settings, topic_hist, form_hist) = {
        let db = st.db();
        (db::get_settings(&db)?, db::review_histories(&db, "card")?, db::review_histories(&db, "form")?)
    };
    let ((topic_reviews, topic_days), (form_reviews, form_days)) = tokio::task::spawn_blocking(move || {
        (
            (fsrs::countable_reviews(&topic_hist), fsrs::history_span_days(&topic_hist)),
            (fsrs::countable_reviews(&form_hist), fsrs::history_span_days(&form_hist)),
        )
    })
    .await?;
    Ok(Json(json!({
        "topic": { "reviews": topic_reviews, "needed": fsrs::MIN_REVIEWS, "days": topic_days, "needed_days": fsrs::MIN_SPAN_DAYS, "fit": fit_json(fit_of(&settings, "topic")) },
        "form": { "reviews": form_reviews, "needed": fsrs::MIN_REVIEWS, "days": form_days, "needed_days": fsrs::MIN_SPAN_DAYS, "fit": fit_json(fit_of(&settings, "form")) },
    })))
}

async fn run_fit_with(st: &Shared, kind: &str, histories: Vec<fsrs::History>, profile: fsrs::Profile) -> anyhow::Result<Value> {
    let Ok(_guard) = st.try_inflight(format!("fsrs_fit:{kind}")) else {
        return Ok(json!({ "accepted": false, "message": "Die Anpassung läuft gerade bereits." }));
    };
    let (reviews, days, fit) = tokio::task::spawn_blocking(move || {
        let reviews = fsrs::countable_reviews(&histories);
        let days = fsrs::history_span_days(&histories);
        let fit = (reviews >= fsrs::MIN_REVIEWS && days >= fsrs::MIN_SPAN_DAYS).then(|| fsrs::fit(&histories, &fsrs::W, &profile));
        (reviews, days, fit)
    })
    .await?;
    let Some(fit) = fit else {
        let msg = if reviews < fsrs::MIN_REVIEWS {
            format!("Noch zu wenige Wiederholungen ({reviews} von {}).", fsrs::MIN_REVIEWS)
        } else {
            format!("Noch zu kurzer Zeitraum ({days} von {} Tagen).", fsrs::MIN_SPAN_DAYS)
        };
        return Ok(json!({ "accepted": false, "reviews": reviews, "message": msg }));
    };
    let now = util::now();
    let improvement = ((1.0 - fit.loss_fitted / fit.loss_default) * 100.0).round();
    if !fit.better() {
        let _ = db::set_fsrs_fit_attempt(&st.db(), kind, now, reviews);
        return Ok(json!({ "accepted": false, "reviews": reviews, "message": "Die Standardwerte sagen deine Wiederholungen genauso gut voraus – sie bleiben." }));
    }
    let db = st.db();
    let mut settings = db::get_settings(&db)?;
    let stored = Some(db::FsrsFit { w: fit.w.to_vec(), fitted_at: now, reviews, loss_default: fit.loss_default, loss_fitted: fit.loss_fitted });
    if kind == "topic" { settings.fsrs_topic = stored } else { settings.fsrs_form = stored }
    db::put_settings(&db, &settings)?;
    let _ = db::set_fsrs_fit_attempt(&db, kind, now, reviews);
    Ok(json!({ "accepted": true, "reviews": reviews, "improvement": improvement, "message": format!("Angepasst: Vorhersagen {improvement} % genauer.") }))
}

/// Fits profile weights to review history and saves them only if held-out loss improves.
async fn run_fit(st: &Shared, kind: &str) -> anyhow::Result<Value> {
    let lk = log_kind(kind).ok_or_else(|| anyhow::anyhow!("unbekannte Art"))?;
    let (histories, profile) = {
        let db = st.db();
        let settings = db::get_settings(&db)?;
        let profile = if kind == "topic" { settings.topic_profile() } else { settings.form_profile() };
        (db::review_histories(&db, lk)?, profile)
    };
    run_fit_with(st, kind, histories, profile).await
}

struct AutoFitData {
    histories: Vec<fsrs::History>,
    profile: fsrs::Profile,
    fit: Option<db::FsrsFit>,
    attempt: Option<(i64, usize)>,
}

/// Startup auto-fit: refits when enough reviews exist and neither a saved fit nor a recent
/// rejected attempt (defaults won) is fresh (<14 days or <20% more reviews).
pub async fn auto_fit(st: Shared) {
    for kind in ["topic", "form"] {
        let loaded = (|| -> anyhow::Result<AutoFitData> {
            let db = st.db();
            let settings = db::get_settings(&db)?;
            let histories = db::review_histories(&db, log_kind(kind).unwrap())?;
            let attempt = db::fsrs_fit_attempt(&db, kind)?;
            let fit = fit_of(&settings, kind).clone();
            let profile = if kind == "topic" { settings.topic_profile() } else { settings.form_profile() };
            Ok(AutoFitData { histories, profile, fit, attempt })
        })();
        let AutoFitData { histories, profile, fit, attempt } = match loaded {
            Ok(d) => d,
            Err(e) => {
                eprintln!("Wiederholungsplan ({kind}): {e:#}");
                continue;
            }
        };
        let (histories, reviews, days) = match tokio::task::spawn_blocking(move || {
            let r = fsrs::countable_reviews(&histories);
            let d = fsrs::history_span_days(&histories);
            (histories, r, d)
        })
        .await
        {
            Ok(triple) => triple,
            Err(_) => continue,
        };
        let now = util::now();
        let legacy_fit = fit.as_ref().is_some_and(|f| !fsrs::is_valid_weights(&f.w));
        let last_ref: Option<(i64, usize)> = match (fit.as_ref(), attempt) {
            (Some(f), Some((at, ar))) => Some(if at >= f.fitted_at { (at, ar) } else { (f.fitted_at, f.reviews) }),
            (Some(f), None) => Some((f.fitted_at, f.reviews)),
            (None, Some(a)) => Some(a),
            (None, None) => None,
        };
        let due = reviews >= fsrs::MIN_REVIEWS
            && days >= fsrs::MIN_SPAN_DAYS
            && (legacy_fit || last_ref.is_none_or(|(ts, n)| now - ts >= 14 * 86_400 && reviews as f64 >= n as f64 * 1.2));
        if due {
            match run_fit_with(&st, kind, histories, profile).await {
                Ok(r) => println!("Wiederholungsplan ({kind}): {}", r["message"].as_str().unwrap_or_default()),
                Err(e) => eprintln!("Wiederholungsplan ({kind}) anpassen fehlgeschlagen: {e:#}"),
            }
        }
    }
}

#[derive(Deserialize)]
struct FsrsKindReq {
    kind: String,
}

async fn fsrs_optimize(State(st): State<Shared>, Json(req): Json<FsrsKindReq>) -> ApiResult {
    log_kind(&req.kind).ok_or_else(|| bad_request("Art muss topic oder form sein"))?;
    Ok(Json(run_fit(&st, &req.kind).await?))
}

async fn fsrs_reset(State(st): State<Shared>, Json(req): Json<FsrsKindReq>) -> ApiResult {
    log_kind(&req.kind).ok_or_else(|| bad_request("Art muss topic oder form sein"))?;
    let db = st.db();
    let mut settings = db::get_settings(&db)?;
    if req.kind == "topic" { settings.fsrs_topic = None } else { settings.fsrs_form = None }
    db::put_settings(&db, &settings)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct ExtraNewReq {
    #[serde(default)]
    topics: u32,
    #[serde(default)]
    forms: u32,
}

#[derive(Deserialize)]
struct RecheckReq {
    attempt_id: i64,
}

/// Rechecks a prior attempt via AI (or AI-checks a wrong bank answer), returning the same
/// payload shape as the original answer endpoint.
async fn recheck(State(st): State<Shared>, Json(req): Json<RecheckReq>) -> ApiResult {
    let Ok(_guard) = st.try_inflight(format!("recheck:{}", req.attempt_id)) else {
        return Err(bad_request("Diese Antwort wird gerade schon geprüft"));
    };
    let attempt = db::get_attempt(&st.db(), req.attempt_id)?.ok_or_else(|| not_found("Antwort"))?;
    match attempt.kind.as_str() {
        "drill" => drill::recheck(&st, &attempt).await,
        "translate" => passages::recheck(&st, &attempt).await,
        "write" => crate::writing::recheck(&st, &attempt).await,
        "sentence" => crate::writing::recheck_sentence(&st, &attempt).await,
        "read" => crate::reading::recheck(&st, &attempt).await,
        "talk" => crate::conversation::recheck(&st, &attempt).await,
        "repair" => crate::error_practice::recheck(&st, &attempt).await,
        "stubborn" => crate::stubborn::recheck(&st, &attempt).await,
        "bank" => bank_api::recheck(&st, &attempt).await,
        _ => Err(bad_request("Diese Antwort lässt sich nicht neu prüfen")),
    }
}

async fn extra_new(State(st): State<Shared>, Json(req): Json<ExtraNewReq>) -> ApiResult {
    db::add_extra_new(&st.db(), req.topics.min(50), req.forms.min(100), util::now())?;
    Ok(Json(json!({ "ok": true })))
}

// ---------- Sign in with ChatGPT ----------

async fn chatgpt_status(State(st): State<Shared>) -> ApiResult {
    Ok(Json(st.chatgpt.status().await))
}

/// Starts OAuth login and returns the browser authorization URL.
async fn chatgpt_login(State(st): State<Shared>) -> ApiResult {
    Ok(Json(json!({ "url": st.chatgpt.start_login(st.port).await? })))
}

async fn chatgpt_logout(State(st): State<Shared>) -> ApiResult {
    let revoked = st.chatgpt.sign_out().await?;
    Ok(Json(json!({ "ok": true, "revoked": revoked })))
}

async fn chatgpt_models(State(st): State<Shared>) -> ApiResult {
    let models = st.chatgpt.models().await?;
    Ok(Json(json!({ "models": models.into_iter().map(|(slug, name)| json!({ "slug": slug, "name": name })).collect::<Vec<_>>() })))
}

/// OAuth loopback callback: finishes sign-in and guides the user back to the Mac app.
async fn chatgpt_callback(
    State(st): State<Shared>,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> axum::response::Html<String> {
    let (title, msg) = match st.chatgpt.finish_login(&q).await {
        Ok(()) => {
            st.llm.clear_cooldown();
            ("Mit ChatGPT verbunden", "Du kannst dieses Browserfenster schließen und zum Deutsch Trainer zurückkehren.".to_string())
        }
        Err(e) => ("Anmeldung nicht abgeschlossen", format!("{e:#}")),
    };
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    axum::response::Html(format!(
        "<!doctype html><meta charset=utf-8><title>{t}</title>\
         <body style=\"font-family:-apple-system,system-ui,sans-serif;max-width:520px;margin:60px auto;line-height:1.5\">\
         <h2>{t}</h2><p>{m}</p><p><a href=\"deutschtrainer://settings\">Deutsch Trainer öffnen</a></p>\
         <script>setTimeout(() => {{ location.href = 'deutschtrainer://settings'; }}, 350)</script>",
        t = esc(title),
        m = esc(&msg),
    ))
}

/// Sidebar badge counts (due reviews + learning steps, excluding new) and Üben header counts.
async fn badges(State(st): State<Shared>) -> ApiResult {
    let now = util::now();
    let (settings, cards, personal_ids, form_cards) = {
        let db = st.db();
        crate::phrases::release_due(&db, now)?;
        (db::get_settings(&db)?, db::all_cards(&db)?, db::vocab_active_ids(&db)?, db::form_cards(&db)?)
    };
    let topics = drill::build_queue(&cards, &st.cur, &settings, now, &|id| st.bank.count(id) > 0).counts(now);
    let forms = forms_api::today_counts_from(&st.forms, &personal_ids, &form_cards, settings.form_limit(), now);
    let due = |c: &Value| c["due"].as_u64().unwrap_or(0);
    // Include newly added custom cards in the badge so they never appear unannounced.
    let flagged = forms["flagged"].as_u64().unwrap_or(0);
    Ok(Json(json!({
        "ueben": due(&topics) + due(&forms) + flagged, "grammatik": due(&topics), "formen": due(&forms) + flagged, "flagged": flagged,
        "topics": topics, "forms": forms,
    })))
}

async fn curriculum(State(st): State<Shared>) -> ApiResult {
    let (cards, errors) = {
        let db = st.db();
        let cards = db::all_cards(&db)?;
        let mut stmt = db.prepare("SELECT tag, COUNT(*) FROM errors GROUP BY tag")?;
        let errors: HashMap<String, i64> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        (cards, errors)
    };
    let items: Vec<Value> = st
        .cur
        .items
        .iter()
        .map(|i| {
            let c = cards.get(&i.id);
            json!({
                "id": i.id, "level": i.level, "category": i.category, "title": i.title, "kurz": i.kurz, "rule": i.rule,
                "examples": i.examples, "order": i.order,
                "state": c.map_or(fsrs::NEW, |c| c.state), "due": c.and_then(|c| c.due),
                "reps": c.map_or(0, |c| c.reps), "lapses": c.map_or(0, |c| c.lapses),
                "stability": c.map_or(0.0, |c| c.stability), "suspended": c.is_some_and(|c| c.suspended),
                "priority": c.map_or(0, |c| c.priority), "errors": errors.get(&i.id).copied().unwrap_or(0), "bank": st.bank.count(&i.id),
            })
        })
        .collect();
    Ok(Json(json!({ "items": items })))
}

async fn prioritize(State(st): State<Shared>, Path(id): Path<String>) -> ApiResult {
    if st.cur.get(&id).is_none() {
        return Err(not_found("Grammatikthema"));
    }
    st.db().execute(
        "UPDATE cards
         SET priority = CASE WHEN state = 0 THEN (SELECT COALESCE(MAX(priority), 0) + 1 FROM cards) ELSE priority END,
             due = CASE WHEN state <> 0 THEN ?2 ELSE due END,
             suspended = 0
         WHERE item_id = ?1",
        rusqlite::params![id, util::now()],
    )?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct SuspendReq {
    suspended: bool,
}

async fn suspend(State(st): State<Shared>, Path(id): Path<String>, Json(req): Json<SuspendReq>) -> ApiResult {
    st.db().execute("UPDATE cards SET suspended = ?2 WHERE item_id = ?1", rusqlite::params![id, req.suspended as i64])?;
    Ok(Json(json!({ "ok": true })))
}

fn settings_json(conn: &rusqlite::Connection, llm: &crate::llm::Llm, s: &Settings) -> anyhow::Result<Value> {
    let article_sources: Vec<Value> = crate::articles::source_list().into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect();
    Ok(json!({
        "settings": s,
        "levels": LEVELS,
        "article_sources": article_sources,
        "usage": ai::usage_report(conn, s)?,
        "api_keys": llm.keys_status(),
        "icloud_available": db::icloud_available(),
    }))
}

async fn get_settings(State(st): State<Shared>) -> ApiResult {
    let db = st.db();
    Ok(Json(settings_json(&db, &st.llm, &db::get_settings(&db)?)?))
}

#[derive(Deserialize)]
struct SettingsPut {
    #[serde(flatten)]
    settings: Settings,
    #[serde(default)]
    api_keys: Option<crate::llm::KeysPatch>,
}

async fn put_settings(State(st): State<Shared>, Json(req): Json<SettingsPut>) -> ApiResult {
    let mut s = req.settings;
    s.levels.retain(|l| LEVELS.contains(&l.as_str()));
    if s.levels.is_empty() {
        return Err(bad_request("Bitte mindestens ein Niveau auswählen"));
    }
    s.models = s.models.iter().map(|m| m.trim().to_string()).filter(|m| !m.is_empty()).collect();
    s.models.dedup();
    if s.models.is_empty() {
        return Err(bad_request("Bitte mindestens ein Modell angeben"));
    }
    s.card_model = s.card_model.trim().to_string();
    s.token_budgets = s.token_budgets.into_iter().map(|(k, v)| (k.trim().to_string(), v)).filter(|(k, _)| !k.is_empty()).collect();
    s.new_per_day = s.new_per_day.min(50);
    s.new_forms_per_day = s.new_forms_per_day.min(100);
    s.clamp();
    if let Some(patch) = req.api_keys {
        st.llm.update_keys(patch)?;
    } else {
        st.llm.clear_cooldown();
    }
    let out = {
        let db = st.db();
        // Preserve fitted FSRS weights; they are modified only via /api/fsrs.
        let old = db::get_settings(&db)?;
        s.fsrs_topic = old.fsrs_topic;
        s.fsrs_form = old.fsrs_form;
        db::put_settings(&db, &s)?;
        settings_json(&db, &st.llm, &s)?
    };
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_host_check_allows_only_loopback() {
        for ok in ["localhost", "localhost:3000", "127.0.0.1", "127.0.0.1:3000", "[::1]", "[::1]:3000", "LOCALHOST:8080"] {
            assert!(is_local_host(ok), "should allow {ok}");
        }
        for bad in ["evil.com", "localhost.evil.com", "192.168.1.5:3000", "127.0.0.2", ""] {
            assert!(!is_local_host(bad), "should reject {bad}");
        }
    }
}
