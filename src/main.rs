mod ai;
mod api;
mod articles;
mod bank;
mod bank_api;
mod chatgpt;
mod conversation;
mod curriculum;
mod db;
mod drill;
mod error_practice;
mod forms;
mod forms_api;
mod level;
mod fsrs;
mod llm;
mod passages;
mod phrases;
mod prompts;
mod reading;
mod stubborn;
mod text;
mod util;
mod writing;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::Context;
use rusqlite::Connection;
use tokio::sync::{Notify, watch};

pub struct AppState {
    pub db_path: String,
    /// Port of the local server (needed for the Sign in with ChatGPT callback).
    pub port: u16,
    pub chatgpt: Arc<chatgpt::ChatGpt>,
    db: Mutex<Connection>,
    pub llm: llm::Llm,
    pub cur: curriculum::Curriculum,
    pub bank: bank::Bank,
    pub forms: forms::Forms,
    /// In-flight background/deduplicated work keyed by task id, with completion broadcast.
    pub inflight: Mutex<HashMap<String, watch::Receiver<bool>>>,
}

impl AppState {
    pub fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_inflight(&self, key: &str) -> bool {
        self.inflight.lock().unwrap_or_else(|e| e.into_inner()).contains_key(key)
    }

    /// Returns a completion receiver if `key` is currently running.
    pub fn inflight_waiter(&self, key: &str) -> Option<watch::Receiver<bool>> {
        self.inflight.lock().unwrap_or_else(|e| e.into_inner()).get(key).cloned()
    }

    /// Claims an in-flight key (e.g. prefetch, curation, reading prep) and wakes waiters on drop,
    /// including on async cancellation or error. Returns `Err(rx)` if another task already owns it.
    pub fn try_inflight(self: &Arc<Self>, key: impl Into<String>) -> Result<InflightGuard, watch::Receiver<bool>> {
        let key = key.into();
        let mut map = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rx) = map.get(&key) {
            return Err(rx.clone());
        }
        let (tx, rx) = watch::channel(false);
        map.insert(key.clone(), rx);
        Ok(InflightGuard { state: self.clone(), key, tx })
    }

    /// Returns a cached value or spawns a detached computation deduplicated by `key`.
    /// Detaching lets work finish and populate the cache even if the caller disconnects mid-request.
    pub async fn cached_or_spawn<T, L, F, Fut>(
        self: &Arc<Self>,
        key: impl Into<String>,
        wait: Duration,
        timeout_msg: &'static str,
        load: L,
        compute: F,
    ) -> anyhow::Result<T>
    where
        T: Send + 'static,
        L: Fn(&Connection) -> anyhow::Result<Option<T>>,
        F: FnOnce(Shared) -> Fut,
        Fut: std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
    {
        let key = key.into();
        let mut compute = Some(compute);
        for _ in 0..3 {
            if let Some(hit) = load(&self.db())? {
                return Ok(hit);
            }
            match self.try_inflight(key.clone()) {
                Ok(guard) => {
                    if let Some(hit) = load(&self.db())? {
                        return Ok(hit);
                    }
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    let fut = (compute.take().expect("cached_or_spawn computed once"))(self.clone());
                    tokio::spawn(async move {
                        let _guard = guard;
                        let _ = tx.send(fut.await);
                    });
                    return rx.await.map_err(|_| anyhow::anyhow!("Vorgang abgebrochen"))?;
                }
                Err(rx) => {
                    if !wait_inflight(rx, wait).await {
                        anyhow::bail!("{timeout_msg}");
                    }
                }
            }
        }
        anyhow::bail!("{timeout_msg}")
    }
}

/// Waits for an in-flight task to finish (or times out). Returns `true` if it finished before `timeout`.
pub async fn wait_inflight(mut rx: watch::Receiver<bool>, timeout: Duration) -> bool {
    tokio::time::timeout(timeout, async {
        let _ = rx.wait_for(|done| *done).await;
    })
    .await
    .is_ok()
}

pub struct InflightGuard {
    state: Shared,
    key: String,
    tx: watch::Sender<bool>,
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        self.state.inflight.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
        let _ = self.tx.send(true);
    }
}

pub type Shared = Arc<AppState>;

fn default_db_path() -> String {
    if let Ok(path) = std::env::var("DB_PATH")
        && !path.trim().is_empty()
    {
        return path;
    }
    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return std::path::PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("Deutsch Trainer")
            .join("deutsch.db")
            .to_string_lossy()
            .into_owned();
    }
    "deutsch.db".into()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let db_path = default_db_path();
    // Credentials and API keys live beside the database (excluded from git and backups).
    // `CHATGPT_AUTH` lets a test server on a database copy use the real login in place (never copy the file).
    let auth_path = std::env::var_os("CHATGPT_AUTH")
        .map_or_else(|| std::path::Path::new(&db_path).with_file_name("chatgpt-auth.json"), std::path::PathBuf::from);
    let keys_path = std::path::Path::new(&db_path).with_file_name("api-keys.json");
    let chatgpt = Arc::new(chatgpt::ChatGpt::load(auth_path)?);
    let keys = llm::Keys::load(&keys_path)?;
    if !keys.any() && !chatgpt.active() {
        eprintln!("Hinweis: Kein API-Schlüssel gesetzt und nicht mit ChatGPT angemeldet – Schreiben, Gespräch, Lesen, Rückübersetzung und die KI-Aufgaben in Üben brauchen eins von beiden (Einstellungen → KI).");
    }
    let requested_port: u16 = std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(3000);

    let cur = curriculum::Curriculum::load()?;
    let conn = db::open(&db_path).with_context(|| format!("Datenbank {db_path} öffnen"))?;
    db::sync_cards(&conn, &cur)?;
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    if let Err(e) = db::backup(&conn, &db_path, &today) {
        eprintln!("Sicherung der Datenbank fehlgeschlagen: {e:#}");
    }
    let bank_dir = std::env::var("BANK_DIR").unwrap_or_else(|_| "data/uebungen".into());
    let (bank, problems) = bank::Bank::load(std::path::Path::new(&bank_dir), &cur)?;
    for p in &problems {
        eprintln!("Übungsbank: übersprungen – {p}");
    }
    if bank.exercises.is_empty() {
        eprintln!("Hinweis: Keine Übungen in {bank_dir} gefunden – bitte aus dem Projektordner starten oder BANK_DIR setzen.");
    }
    let forms_dir = std::env::var("FORMS_DIR").unwrap_or_else(|_| "data/formen".into());
    let (forms, problems) = forms::Forms::load(std::path::Path::new(&forms_dir), &cur)?;
    for p in &problems {
        eprintln!("Formen: übersprungen – {p}");
    }
    if forms.all.is_empty() {
        eprintln!("Hinweis: Keine Formen in {forms_dir} gefunden – bitte aus dem Projektordner starten oder FORMS_DIR setzen.");
    }
    let moved = db::migrate_moved_forms(&conn, forms.all.iter().map(|f| f.id.as_str()))?;
    if moved > 0 {
        println!("Formen: Lernstand von {moved} verschobenen Formen übernommen");
    }

    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", requested_port)).await {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && std::env::var_os("DEUTSCH_PORT_FALLBACK").is_some() => {
            tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?
        }
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => anyhow::bail!(
            "Port {requested_port} ist schon belegt – läuft der Trainer bereits? \
             Bitte den anderen Prozess beenden oder mit PORT=0 starten."
        ),
        Err(e) => return Err(e.into()),
    };
    let port = listener.local_addr()?.port();
    if let Ok(port_file) = std::env::var("DEUTSCH_PORT_FILE")
        && !port_file.trim().is_empty()
    {
        let tmp = format!("{port_file}.tmp");
        std::fs::write(&tmp, format!("{port}\n"))?;
        std::fs::rename(&tmp, &port_file)?;
    }

    let state = Arc::new(AppState {
        db_path,
        port,
        chatgpt: chatgpt.clone(),
        db: Mutex::new(conn),
        llm: llm::Llm::with_keys_path(keys, keys_path, chatgpt)?,
        cur,
        bank,
        forms,
        inflight: Mutex::new(HashMap::new()),
    });

    println!(
        "Deutsch Trainer API: http://127.0.0.1:{port}  ({} Grammatikthemen, {} Übungen, {} Formen, Datenbank: {})",
        state.cur.items.len(),
        state.bank.exercises.len(),
        state.forms.all.len(),
        state.db_path
    );
    tokio::spawn(api::auto_fit(state.clone()));
    error_practice::maybe_spawn_curate(state.clone());
    passages::maybe_prepare_daily(&state);
    let shutdown = Arc::new(Notify::new());
    // When launched by the Mac app, exit if the parent dies (reparented to launchd).
    #[cfg(unix)]
    if std::env::var_os("DEUTSCH_EXIT_WITH_PARENT").is_some() {
        let notify = shutdown.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                if std::os::unix::process::parent_id() == 1 {
                    notify.notify_waiters();
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    std::process::exit(0);
                }
            }
        });
    }
    let shutdown_state = state.clone();
    axum::serve(listener, api::router(state))
        .with_graceful_shutdown(shutdown_signal(shutdown))
        .await?;
    db::shutdown(&shutdown_state.db());
    Ok(())
}

async fn shutdown_signal(parent: Arc<Notify>) {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            sig.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = parent.notified() => {}
        () = ctrl_c => {}
        () = terminate => {}
    }
}

/// Smoke test: every page's API on a fresh database answers without a server error (catches broken
/// SQL, panics and missing routes before they show up in the browser). No AI calls.
#[cfg(test)]
mod smoke {
    use super::*;

    #[tokio::test]
    async fn api_endpoints_work_on_a_fresh_database() {
        let dir = std::env::temp_dir().join(format!("deutsch-smoke-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("deutsch.db").display().to_string();
        let cur = curriculum::Curriculum::load().unwrap();
        let conn = db::open(&db_path).unwrap();
        db::sync_cards(&conn, &cur).unwrap();
        let (bank, _) = bank::Bank::load(std::path::Path::new("data/uebungen"), &cur).unwrap();
        let (forms, _) = forms::Forms::load(std::path::Path::new("data/formen"), &cur).unwrap();
        let chatgpt = Arc::new(chatgpt::ChatGpt::load(dir.join("chatgpt-auth.json")).unwrap());
        let keys_path = dir.join("api-keys.json");
        let state = Arc::new(AppState {
            db_path,
            port: 0,
            chatgpt: chatgpt.clone(),
            db: Mutex::new(conn),
            llm: llm::Llm::with_keys_path(llm::Keys::default(), keys_path.clone(), chatgpt).unwrap(),
            cur,
            bank,
            forms,
            inflight: Mutex::new(HashMap::new()),
        });
        let state_db = db::open(&state.db_path).unwrap();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, api::router(state)).await.unwrap() });
        let http = reqwest::Client::new();

        let pages = [
            "/api/health".to_string(),
            "/api/stats".into(), "/api/badges".into(), "/api/settings".into(), "/api/fsrs".into(), "/api/curriculum".into(),
            "/api/drill/next".into(), "/api/drill/next?mode=ahead".into(), "/api/forms/next?n=0".into(),
            "/api/forms/next?n=5".into(), "/api/forms/next?n=5&mode=ahead".into(), "/api/forms/overview".into(),
            "/api/errors/history".into(), "/api/error-practice/overview".into(), "/api/stubborn".into(),
            "/api/error-practice/next".into(), "/api/error-practice/next?extra=true".into(), "/api/error-practice/next?extra=1".into(),
            "/api/write".into(), "/api/write/sentences".into(), "/api/vocab".into(), "/api/passages".into(), "/api/daily".into(), "/api/chatgpt".into(),
            "/api/talk".into(), "/api/talk/scenarios".into(), "/api/level".into(), "/api/read".into(), "/api/backups".into(),
        ];
        for path in &pages {
            let r = http.get(format!("{base}{path}")).send().await.unwrap();
            assert!(r.status().is_success(), "GET {path}: {}", r.status());
        }
        let stats_resp: serde_json::Value = http.get(format!("{base}/api/stats")).send().await.unwrap().json().await.unwrap();
        assert!(stats_resp["forms_counts"]["due"].is_number() && stats_resp["forms_progress"]["total"].is_number());
        assert_eq!(stats_resp["error_practice_open"], 0);
        assert!(stats_resp["open_passage"].is_null());
        let zero_forms: serde_json::Value = http.get(format!("{base}/api/forms/next?n=0")).send().await.unwrap().json().await.unwrap();
        assert!(zero_forms["items"].as_array().unwrap().is_empty() && zero_forms["counts"]["due"].is_number());

        // Custom cards: create, list, answer, undo.
        let post = |path: &str, body: serde_json::Value| http.post(format!("{base}{path}")).json(&body).send();
        let v: serde_json::Value =
            post("/api/vocab", serde_json::json!({ "en": "to point out", "de": "darauf hinweisen" })).await.unwrap().json().await.unwrap();
        let id = format!("wortschatz:{}", v["id"]);
        let next: serde_json::Value = http.get(format!("{base}/api/forms/next?set=wortschatz&n=3")).send().await.unwrap().json().await.unwrap();
        assert_eq!(next["items"][0]["id"], id.as_str());
        assert_eq!(next["set_title"], "Eigene Karten");
        let res = post("/api/forms/answer", serde_json::json!({ "form_id": id, "answer": { "text": "darauf hinweisen" }, "ms": 3000 })).await.unwrap();
        assert!(res.status().is_success(), "answer: {}", res.status());
        let res: serde_json::Value = res.json().await.unwrap();
        assert_eq!(res["verdict"], "richtig");
        let undo = post("/api/forms/undo", serde_json::json!({ "attempt_id": res["attempt_id"] })).await.unwrap();
        assert!(undo.status().is_success());

        let settings_resp: serde_json::Value = http.get(format!("{base}/api/settings")).send().await.unwrap().json().await.unwrap();
        assert_eq!(settings_resp["article_sources"].as_array().unwrap().len(), articles::source_ids().len());
        assert_eq!(settings_resp["api_keys"]["openai"]["set"], false);

        // API keys: save via Settings, verify masked status, then clear.
        let mut put_body = settings_resp["settings"].clone();
        put_body["api_keys"] = serde_json::json!({ "openai": "sk-smoke-test-987654" });
        let saved: serde_json::Value = http.put(format!("{base}/api/settings")).json(&put_body).send().await.unwrap().json().await.unwrap();
        assert_eq!(saved["api_keys"]["openai"]["set"], true);
        assert_eq!(saved["api_keys"]["openai"]["hint"], "sk-s…7654");
        assert!(!saved.to_string().contains("smoke-test"));
        assert!(keys_path.exists());
        put_body["api_keys"] = serde_json::json!({ "openai": "" });
        let cleared: serde_json::Value = http.put(format!("{base}/api/settings")).json(&put_body).send().await.unwrap().json().await.unwrap();
        assert_eq!(cleared["api_keys"]["openai"]["set"], false);

        // Reading: cached explanations and prepped texts return immediately without AI.
        db::cache_put(&state_db, "lesen:Das spielt eine Rolle.|Rolle", r#"{"de":"eine Rolle spielen","en":"to matter"}"#, 0).unwrap();
        let hit = post("/api/read/explain", serde_json::json!({ "sentence": "Das spielt eine Rolle.", "phrase": "Rolle" })).await.unwrap();
        assert!(hit.status().is_success(), "explain: {}", hit.status());
        assert_eq!(hit.json::<serde_json::Value>().await.unwrap()["de"], "eine Rolle spielen");
        let rd: serde_json::Value = post("/api/read", serde_json::json!({ "title": "Probe", "text": "Erster Absatz mit genug Wörtern.\n\nZweiter Absatz zum Lesen." }))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let rid = rd["id"].as_i64().unwrap();
        state_db.execute("UPDATE readings SET prep = ?2 WHERE id = ?1", rusqlite::params![rid, r#"{"drop_paragraphs":[],"glosses":[],"reaction_prompt":"Stimmst du zu?","reaction_phrases":[]}"#]).unwrap();
        let got: serde_json::Value = http.get(format!("{base}/api/read/{rid}")).send().await.unwrap().json().await.unwrap();
        assert_eq!(got["paragraphs"].as_array().unwrap().len(), 2);
        assert_eq!(got["prep"]["reaction_prompt"], "Stimmst du zu?");
        let prep_hit: serde_json::Value = post(&format!("/api/read/{rid}/prepare"), serde_json::json!({})).await.unwrap().json().await.unwrap();
        assert_eq!(prep_hit["prep"]["reaction_prompt"], "Stimmst du zu?");

        // Hartnäckig: wrong on three mornings (right minutes later) makes a form stubborn; a prepared round runs without AI.
        let now = util::now();
        for d in [3, 2, 1] {
            let ts = util::day_offset(now, -d) + 9 * 3600;
            db::log_review(&state_db, "form", "rektion:bitten", ts, 1, None).unwrap();
            db::log_review(&state_db, "form", "rektion:bitten", ts + 600, 3, None).unwrap();
        }
        let ov: serde_json::Value = http.get(format!("{base}/api/stubborn")).send().await.unwrap().json().await.unwrap();
        assert_eq!(ov["open"], 1, "{ov}");
        assert_eq!((ov["items"][0]["target"].as_str(), ov["items"][0]["misses"].as_i64()), (Some("rektion:bitten"), Some(3)));
        let sid = ov["items"][0]["id"].as_i64().unwrap();
        let prep = serde_json::json!({
            "muster": "„bitten nach“ statt „bitten um“", "erklaerung": "bitten um + Akk.", "kontrast": [],
            "aufgaben": [{ "fokus": "ziel", "exercise": { "id": "st-x-0", "item": "verben-praeposition", "type": "luecke",
                "text": "Sie bittet ihn ___ ___ (die) Hilfe.", "answers": [["um"], ["die"]], "explanation": "bitten um + Akk." } }],
            "eigener_satz": "Schreib einen Satz mit „bitten um“.", "beispiel": "Ich bitte dich um Hilfe.", "wrong": "nach", "right": "um",
        });
        state_db.execute("UPDATE stubborn SET prep = ?2 WHERE id = ?1", rusqlite::params![sid, prep.to_string()]).unwrap();
        let round: serde_json::Value = http.get(format!("{base}/api/stubborn/{sid}/round")).send().await.unwrap().json().await.unwrap();
        assert_eq!(round["aufgaben"][0]["exercise"]["gaps"], 2, "{round}");
        assert!(round["aufgaben"][0]["exercise"]["answers"].is_null() && round["form"]["solution"].is_string());
        let right: serde_json::Value = post(&format!("/api/stubborn/{sid}/answer"), serde_json::json!({ "index": 0, "response": { "gaps": ["um", "die"] } }))
            .await.unwrap().json().await.unwrap();
        assert_eq!(right["passed"], true, "{right}");
        let wrong: serde_json::Value = post(&format!("/api/stubborn/{sid}/answer"), serde_json::json!({ "index": 0, "response": { "gaps": ["nach", "der"] } }))
            .await.unwrap().json().await.unwrap();
        assert_eq!((wrong["passed"].as_bool(), wrong["can_recheck"].as_bool()), (Some(false), Some(true)), "{wrong}");
        let fin: serde_json::Value = post(&format!("/api/stubborn/{sid}/finish"), serde_json::json!({})).await.unwrap().json().await.unwrap();
        assert_eq!((fin["open"].as_i64(), fin["next_id"].is_null()), (Some(0), true), "{fin}");
        let ov: serde_json::Value = http.get(format!("{base}/api/stubborn")).send().await.unwrap().json().await.unwrap();
        assert_eq!((ov["open"].as_i64(), ov["items"][0]["practiced_today"].as_bool()), (Some(0), Some(true)), "{ov}");
        let stats_after: serde_json::Value = http.get(format!("{base}/api/stats")).send().await.unwrap().json().await.unwrap();
        assert_eq!(stats_after["stubborn_open"], 0);
        assert!(post(&format!("/api/stubborn/{sid}/dismiss"), serde_json::json!({})).await.unwrap().status().is_success());
        let ov: serde_json::Value = http.get(format!("{base}/api/stubborn")).send().await.unwrap().json().await.unwrap();
        assert!(ov["items"].as_array().unwrap().is_empty(), "{ov}");

        // Deletion endpoints for writings and conversations.
        state_db.execute("INSERT INTO writings (created_at, level, title, task, text, feedback, words, cefr) VALUES (1, 'guided', 'T', 'T', 'Wort eins zwei drei vier fünf', '{}', 6, 'B2')", []).unwrap();
        let wid = state_db.last_insert_rowid();
        assert!(http.delete(format!("{base}/api/write/{wid}")).send().await.unwrap().status().is_success());
        let conv = post("/api/talk", serde_json::json!({ "category": "frei", "cefr": "B2" })).await.unwrap().json::<serde_json::Value>().await.unwrap();
        let cid = conv["id"].as_i64().unwrap();
        assert!(http.delete(format!("{base}/api/talk/{cid}")).send().await.unwrap().status().is_success());

        // Mixed practice makes the forms decision before serving early grammar follow-ups.
        let drill = async |query: &str| {
            http.get(format!("{base}/api/drill/next{query}")).send().await.unwrap().error_for_status().unwrap()
                .json::<serde_json::Value>().await.unwrap()
        };
        let mut settings = db::get_settings(&state_db).unwrap();
        settings.ai_in_practice = "off".into();
        settings.forms_every = 2;
        settings.new_forms_per_day = 10;
        db::put_settings(&state_db, &settings).unwrap();
        let grammar = drill("?since_forms=0").await;
        let topic = grammar["card"]["id"].as_str().unwrap();
        assert_eq!(drill("?since_forms=2").await["forms"]["items"].as_array().unwrap().len(), 5);
        state_db.execute("UPDATE cards SET suspended = (item_id != ?1), state = 2, due = ?2", rusqlite::params![topic, now - 10]).unwrap();
        // A due grammar review takes precedence over new forms even at the round boundary.
        assert_eq!(drill("?since_forms=2").await["card"]["id"], topic);
        state_db.execute("UPDATE cards SET due = ?1", [now + 600]).unwrap();
        assert_eq!(drill("").await["early"], true);
        assert_eq!(drill("?since_forms=0").await["forms"]["items"].as_array().unwrap().len(), 5);
        state_db.execute("UPDATE cards SET suspended = 1", []).unwrap();
        assert_eq!(drill("").await["done"], true);
        assert_eq!(drill("?since_forms=0").await["forms"]["items"].as_array().unwrap().len(), 10);

        // Backup creation and restore (with iCloud disabled).
        let mut s = db::get_settings(&state_db).unwrap();
        s.icloud_backup = false;
        db::put_settings(&state_db, &s).unwrap();
        drop(state_db);
        let mk: serde_json::Value = post("/api/backups", serde_json::json!({})).await.unwrap().json().await.unwrap();
        let bname = mk["name"].as_str().unwrap();
        let bad = http.post(format!("{base}/api/backups/restore-file")).body("not-sqlite").send().await.unwrap();
        assert_eq!(bad.status(), reqwest::StatusCode::BAD_REQUEST);
        let restored = post("/api/backups/restore", serde_json::json!({ "name": bname, "source": "local" })).await.unwrap();
        assert!(restored.status().is_success(), "restore: {}", restored.status());

        // Cross-site POST and foreign Host headers are rejected.
        let csrf = http
            .post(format!("{base}/api/backups"))
            .header("Origin", "https://evil.example")
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(csrf.status(), reqwest::StatusCode::FORBIDDEN);
        let rebind = http.get(format!("{base}/api/stats")).header("Host", "evil.example").send().await.unwrap();
        assert_eq!(rebind.status(), reqwest::StatusCode::FORBIDDEN);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
