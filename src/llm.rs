//! JSON-mode chat completions over a fallback chain of models from several providers.
//! Model specs look like `gemini:gemini-3.5-flash-lite`, `groq:qwen/qwen3.8-27b` or
//! `openrouter:google/gemma-4-31b-it:free`; append `#reasoning=<none|minimal|low|medium|high>`
//! to set the thinking effort. `chatgpt:<model>` uses the signed-in ChatGPT plan (see chatgpt.rs).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

const GEMINI_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models";
const OPENROUTER_URL: &str = "https://openrouter.ai/api/v1/chat/completions";
const GROQ_URL: &str = "https://api.groq.com/openai/v1/chat/completions";
const OPENAI_URL: &str = "https://api.openai.com/v1/chat/completions";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Provider {
    Gemini,
    OpenRouter,
    Groq,
    OpenAi,
    /// Responses API on the user's ChatGPT plan (Sign in with ChatGPT).
    ChatGpt,
}

fn parse_spec(spec: &str) -> (Provider, &str) {
    let spec = base_spec(spec);
    if let Some(name) = spec.strip_prefix("gemini:") {
        (Provider::Gemini, name)
    } else if let Some(name) = spec.strip_prefix("openrouter:") {
        (Provider::OpenRouter, name)
    } else if let Some(name) = spec.strip_prefix("groq:") {
        (Provider::Groq, name)
    } else if let Some(name) = spec.strip_prefix("openai:") {
        (Provider::OpenAi, name)
    } else if let Some(name) = spec.strip_prefix("chatgpt:") {
        (Provider::ChatGpt, name)
    } else if spec.contains('/') {
        (Provider::OpenRouter, spec)
    } else {
        (Provider::Gemini, spec)
    }
}

/// The model spec without `#options`; usage and budgets are tracked per base spec.
pub fn base_spec(spec: &str) -> &str {
    spec.split('#').next().unwrap_or(spec).trim()
}

fn reasoning_option(spec: &str) -> Option<&str> {
    spec.split_once('#')?.1.split('&').find_map(|kv| kv.strip_prefix("reasoning="))
}

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keys {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openai: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gemini: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groq: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openrouter: Option<String>,
}

/// Partial update from Settings: `None` keeps the existing key, empty/whitespace clears it,
/// non-empty sets or replaces it.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct KeysPatch {
    pub openai: Option<String>,
    pub gemini: Option<String>,
    pub groq: Option<String>,
    pub openrouter: Option<String>,
}

fn clean_key(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn mask_key(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() >= 10 {
        let head: String = chars[..4].iter().collect();
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("{head}…{tail}")
    } else {
        "••••".into()
    }
}

impl Keys {
    pub fn normalized(mut self) -> Self {
        self.openai = clean_key(self.openai);
        self.gemini = clean_key(self.gemini);
        self.groq = clean_key(self.groq);
        self.openrouter = clean_key(self.openrouter);
        self
    }

    pub fn any(&self) -> bool {
        [&self.openai, &self.gemini, &self.groq, &self.openrouter].iter().any(|k| k.is_some())
    }

    pub fn load(path: &Path) -> Result<Self> {
        let raw = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e).with_context(|| format!("{} lesen", path.display())),
        };
        let keys: Self = serde_json::from_str(&raw).with_context(|| format!("{} ungültig", path.display()))?;
        Ok(keys.normalized())
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let data = serde_json::to_vec_pretty(self)?;
        std::fs::write(&tmp, data)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn apply_patch(&mut self, patch: KeysPatch) {
        if let Some(v) = patch.openai { self.openai = clean_key(Some(v)); }
        if let Some(v) = patch.gemini { self.gemini = clean_key(Some(v)); }
        if let Some(v) = patch.groq { self.groq = clean_key(Some(v)); }
        if let Some(v) = patch.openrouter { self.openrouter = clean_key(Some(v)); }
    }

    pub fn status_json(&self) -> Value {
        let entry = |k: &Option<String>| match k {
            Some(s) => json!({ "set": true, "hint": mask_key(s) }),
            None => json!({ "set": false, "hint": "" }),
        };
        json!({
            "openai": entry(&self.openai),
            "gemini": entry(&self.gemini),
            "groq": entry(&self.groq),
            "openrouter": entry(&self.openrouter),
        })
    }
}

pub struct Llm {
    http: reqwest::Client,
    keys: Mutex<Keys>,
    keys_path: Option<PathBuf>,
    chatgpt: Arc<crate::chatgpt::ChatGpt>,
    /// Models that recently failed/rate-limited: `(until, hard)`.
    /// Hard cooldowns (plan limits, 429, permanent 4xx) are never retried until expiry;
    /// soft cooldowns (brief 5xx/timeout) can still act as a last-resort fallback.
    cooldown: Mutex<HashMap<String, (Instant, bool)>>,
    /// Tokens consumed per call (base spec, tokens), drained by the caller via `take_usage`.
    usage: Mutex<Vec<(String, u64)>>,
}

pub struct Request<'a> {
    pub models: &'a [String],
    pub system: &'a str,
    pub user: &'a str,
    pub temperature: f32,
    pub timeout: Duration,
}

/// Downgrades `#reasoning=medium`/`high`/`xhigh` to `low` for lightweight interactive calls
/// (word lookups, `+ Karte`, hints, translation), leaving other specs unchanged.
pub fn fast_spec(spec: &str) -> String {
    let Some((base, opts)) = spec.split_once('#') else {
        return spec.to_string();
    };
    let mut changed = false;
    let parts: Vec<String> = opts
        .split('&')
        .map(|part| {
            if let Some(val) = part.strip_prefix("reasoning=")
                && matches!(val, "medium" | "high" | "xhigh")
            {
                changed = true;
                return "reasoning=low".to_string();
            }
            part.to_string()
        })
        .collect();
    if changed { format!("{base}#{}", parts.join("&")) } else { spec.to_string() }
}

/// How a failed call affects the model.
enum Failure {
    /// Transient overload (5xx, dropped connection): retry the same model shortly.
    Busy(anyhow::Error),
    /// Rate limited, timed out, or misconfigured: avoid the model (or the whole ChatGPT plan) for a while.
    Cooldown { duration: Duration, plan_wide: bool, hard: bool, err: anyhow::Error },
    /// Request-specific error: just move on to the next model.
    Skip(anyhow::Error),
}

const BUSY_RETRIES: u32 = 2;
const BUSY_COOLDOWN: Duration = Duration::from_secs(15);

fn classify(status: u16, msg: &str, retry_after: Option<Duration>) -> Failure {
    match status {
        429 => Failure::Cooldown {
            duration: retry_after.unwrap_or(Duration::from_secs(60)),
            plan_wide: false,
            hard: true,
            err: anyhow!("Rate-Limit erreicht: {msg}"),
        },
        401 | 403 | 404 => Failure::Cooldown {
            duration: Duration::from_secs(600),
            plan_wide: false,
            hard: true,
            err: anyhow!("Fehler {status}: {msg}"),
        },
        400 => Failure::Cooldown {
            duration: Duration::from_secs(300),
            plan_wide: false,
            hard: true,
            err: anyhow!("Fehler 400: {msg}"),
        },
        500..=599 => Failure::Busy(anyhow!("nicht verfügbar ({status}): {msg}")),
        _ => Failure::Skip(anyhow!("Fehler {status}: {msg}")),
    }
}

fn network(e: reqwest::Error) -> Failure {
    if e.is_timeout() {
        Failure::Cooldown { duration: Duration::from_secs(60), plan_wide: false, hard: false, err: anyhow!("Zeitüberschreitung") }
    } else {
        Failure::Busy(anyhow!(e).context("Anfrage fehlgeschlagen"))
    }
}

impl Llm {
    pub fn new(keys: Keys, chatgpt: Arc<crate::chatgpt::ChatGpt>) -> Result<Self> {
        let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).build()?;
        Ok(Self {
            http,
            keys: Mutex::new(keys.normalized()),
            keys_path: None,
            chatgpt,
            cooldown: Mutex::new(HashMap::new()),
            usage: Mutex::new(Vec::new()),
        })
    }

    pub fn with_keys_path(keys: Keys, path: PathBuf, chatgpt: Arc<crate::chatgpt::ChatGpt>) -> Result<Self> {
        let mut llm = Self::new(keys, chatgpt)?;
        llm.keys_path = Some(path);
        Ok(llm)
    }

    fn key(&self, provider: Provider) -> Option<String> {
        if provider == Provider::ChatGpt {
            // Plan auth uses sign-in state rather than an API key.
            return self.chatgpt.active().then(String::new);
        }
        let keys = self.keys.lock().unwrap_or_else(|e| e.into_inner());
        match provider {
            Provider::Gemini => keys.gemini.clone(),
            Provider::OpenRouter => keys.openrouter.clone(),
            Provider::Groq => keys.groq.clone(),
            Provider::OpenAi => keys.openai.clone(),
            Provider::ChatGpt => unreachable!("handled above"),
        }
    }

    /// Masked key status for Settings (never exposes raw secrets over HTTP).
    pub fn keys_status(&self) -> Value {
        self.keys.lock().unwrap_or_else(|e| e.into_inner()).status_json()
    }

    /// Persists key changes to `api-keys.json` and updates the live client immediately.
    pub fn update_keys(&self, patch: KeysPatch) -> Result<Value> {
        let mut next = self.keys.lock().unwrap_or_else(|e| e.into_inner()).clone();
        next.apply_patch(patch);
        if let Some(path) = &self.keys_path {
            next.save(path)?;
        }
        let status = next.status_json();
        *self.keys.lock().unwrap_or_else(|e| e.into_inner()) = next;
        self.cooldown.lock().unwrap_or_else(|e| e.into_inner()).clear();
        Ok(status)
    }

    /// Whether a key is configured for the spec's provider.
    pub fn available(&self, spec: &str) -> bool {
        self.key(parse_spec(spec).0).is_some()
    }

    /// All token usage recorded since the last call (including responses that were rejected).
    pub fn take_usage(&self) -> Vec<(String, u64)> {
        std::mem::take(&mut *self.usage.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Clears all active cooldowns (e.g. after settings or ChatGPT login changes).
    pub fn clear_cooldown(&self) {
        self.cooldown.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn cooldown_state(&self, spec: &str) -> Option<(Duration, bool)> {
        let now = Instant::now();
        let map = self.cooldown.lock().unwrap_or_else(|e| e.into_inner());
        let base = base_spec(spec);
        let a = map.get(base).filter(|(until, _)| *until > now).map(|(u, h)| (*u - now, *h));
        let b = (parse_spec(spec).0 == Provider::ChatGpt)
            .then(|| map.get("chatgpt").filter(|(until, _)| *until > now).map(|(u, h)| (*u - now, *h)))
            .flatten();
        match (a, b) {
            (Some((da, ha)), Some((db, hb))) => Some((da.max(db), ha || hb)),
            (Some(x), None) | (None, Some(x)) => Some(x),
            (None, None) => None,
        }
    }

    /// Whether the spec (or its plan) is currently cooling down after a failure or rate limit.
    pub fn cooling(&self, spec: &str) -> bool {
        self.cooldown_state(spec).is_some()
    }

    fn set_cooldown(&self, key: &str, d: Duration, hard: bool) {
        let mut map = self.cooldown.lock().unwrap_or_else(|e| e.into_inner());
        map.insert(key.to_string(), (Instant::now() + d.min(Duration::from_secs(6 * 3600)), hard));
    }

    /// Try each usable model in order (soft-cooling models last; hard-cooling models skipped);
    /// returns the value and the model spec that produced it.
    pub async fn json<T: DeserializeOwned>(&self, req: Request<'_>) -> Result<(T, String)> {
        let usable: Vec<&String> = req.models.iter().filter(|m| self.key(parse_spec(m).0).is_some()).collect();
        if usable.is_empty() {
            bail!("Kein nutzbares Modell in {:?}: API-Schlüssel fehlt oder Tagesbudget aufgebraucht", req.models);
        }
        let mut ready = Vec::new();
        let mut soft_cooling = Vec::new();
        let mut min_hard_wait: Option<Duration> = None;
        for m in usable {
            match self.cooldown_state(m) {
                None => ready.push(m),
                Some((_, false)) => soft_cooling.push(m),
                Some((rem, true)) => {
                    min_hard_wait = Some(min_hard_wait.map_or(rem, |cur| cur.min(rem)));
                }
            }
        }
        let order: Vec<&String> = ready.into_iter().chain(soft_cooling).collect();
        if order.is_empty() {
            let mins = min_hard_wait.map(|d| d.as_secs().div_ceil(60).max(1)).unwrap_or(1);
            bail!("Alle Modelle pausieren gerade (Limit oder Konfigurationsfehler) – in ca. {mins} Min. erneut versuchen.");
        }
        let mut errors = Vec::new();
        for (idx, spec) in order.iter().enumerate() {
            let has_fallback = idx + 1 < order.len();
            let (mut json_retries, mut busy_retries, mut backoff) =
                (1, if has_fallback { 1 } else { BUSY_RETRIES }, Duration::from_millis(1000));
            loop {
                let failure = match self.complete(spec, &req).await {
                    Ok(text) => match parse_json(&text).and_then(|v| Ok(serde_json::from_value::<T>(v)?)) {
                        Ok(v) => return Ok((v, (*spec).clone())),
                        Err(e) if json_retries > 0 => {
                            json_retries -= 1;
                            errors.push(format!("{spec}: ungültiges JSON ({e:#})"));
                            continue;
                        }
                        Err(e) => Failure::Skip(e.context("ungültiges JSON")),
                    },
                    Err(Failure::Busy(e)) if busy_retries > 0 => {
                        busy_retries -= 1;
                        errors.push(format!("{spec}: {e:#}"));
                        tokio::time::sleep(backoff).await;
                        backoff *= 2;
                        continue;
                    }
                    Err(Failure::Busy(e)) => Failure::Cooldown { duration: BUSY_COOLDOWN, plan_wide: false, hard: false, err: e },
                    Err(f) => f,
                };
                match failure {
                    Failure::Cooldown { duration, plan_wide, hard, err } => {
                        let key = if plan_wide { "chatgpt" } else { base_spec(spec) };
                        self.set_cooldown(key, duration, hard);
                        errors.push(format!("{spec}: {err:#}"));
                    }
                    Failure::Skip(e) | Failure::Busy(e) => errors.push(format!("{spec}: {e:#}")),
                }
                break;
            }
        }
        bail!("Kein Modell hat geantwortet — {}", errors.join(" | "))
    }

    async fn complete(&self, spec: &str, req: &Request<'_>) -> Result<String, Failure> {
        let (provider, name) = parse_spec(spec);
        let key = self.key(provider).unwrap_or_default();
        let reasoning = reasoning_option(spec);
        if provider == Provider::ChatGpt {
            let plan_reasoning = reasoning.filter(|r| *r != "none");
            let (text, tokens) = self.chatgpt.respond(name, req.system, req.user, plan_reasoning, req.timeout).await.map_err(plan_failure)?;
            self.usage.lock().unwrap_or_else(|e| e.into_inner()).push((base_spec(spec).to_string(), tokens));
            if text.trim().is_empty() {
                return Err(Failure::Skip(anyhow!("leere Antwort")));
            }
            return Ok(text);
        }
        let (builder, body) = match provider {
            Provider::Gemini => {
                let mut config = json!({"temperature": req.temperature, "responseMimeType": "application/json"});
                match reasoning {
                    Some("none") => config["thinkingConfig"] = json!({"thinkingBudget": 0}),
                    Some(level) => config["thinkingConfig"] = json!({"thinkingLevel": level}),
                    None => {}
                }
                let body = json!({
                    "systemInstruction": {"parts": [{"text": req.system}]},
                    "contents": [{"role": "user", "parts": [{"text": req.user}]}],
                    "generationConfig": config,
                });
                (self.http.post(format!("{GEMINI_URL}/{name}:generateContent")).header("x-goog-api-key", key), body)
            }
            Provider::ChatGpt => unreachable!("handled above"),
            Provider::OpenRouter | Provider::Groq | Provider::OpenAi => {
                let mut body = json!({
                    "model": name,
                    "messages": [{"role": "system", "content": req.system}, {"role": "user", "content": req.user}],
                    "response_format": {"type": "json_object"},
                });
                let builder = match provider {
                    Provider::Groq => {
                        // No max_tokens: Groq counts it against the output-tokens-per-minute limit.
                        body["temperature"] = json!(req.temperature);
                        if let Some(effort) = reasoning.filter(|r| *r != "none") {
                            body["reasoning_effort"] = json!(effort);
                        }
                        self.http.post(GROQ_URL).bearer_auth(key)
                    }
                    Provider::OpenAi => {
                        // Reasoning models only accept the default temperature; non-reasoning models take `req.temperature`.
                        body["max_completion_tokens"] = json!(16000);
                        match reasoning {
                            Some("none") | None => body["temperature"] = json!(req.temperature),
                            Some(effort) => body["reasoning_effort"] = json!(effort),
                        }
                        self.http.post(OPENAI_URL).bearer_auth(key)
                    }
                    _ => {
                        // Generous cap: reasoning models spend thousands of tokens before answering.
                        body["temperature"] = json!(req.temperature);
                        body["max_tokens"] = json!(16000);
                        match reasoning {
                            Some("none") => body["reasoning"] = json!({"enabled": false}),
                            Some(effort) => body["reasoning"] = json!({"effort": effort}),
                            None => {}
                        }
                        self.http.post(OPENROUTER_URL).bearer_auth(key).header("X-Title", "Deutsch Trainer")
                    }
                };
                (builder, body)
            }
        };
        let resp = builder.timeout(req.timeout).json(&body).send().await.map_err(network)?;
        let status = resp.status().as_u16();
        let retry_after = crate::chatgpt::parse_retry_after(resp.headers());
        let bytes = resp.bytes().await.map_err(network)?;
        let v: Value = match serde_json::from_slice(&bytes) {
            Ok(v) => v,
            Err(e) => {
                if status >= 400 {
                    let snippet: String = String::from_utf8_lossy(&bytes).chars().take(200).collect();
                    let msg = snippet.trim();
                    return Err(classify(status, if msg.is_empty() { "request failed" } else { msg }, retry_after));
                }
                return Err(Failure::Skip(anyhow!("Antwort kein JSON ({e})")));
            }
        };

        if let Some(err) = v.get("error") {
            // Prefer the HTTP status; OpenRouter sometimes reports errors in a 200 body instead.
            let code = if status >= 400 { status } else { err["code"].as_u64().map_or(500, |c| c as u16) };
            let msg = err["metadata"]["raw"].as_str().or(err["message"].as_str()).unwrap_or("unknown error");
            return Err(classify(code, msg, retry_delay(err).or(retry_after)));
        }
        if status >= 400 {
            return Err(classify(status, "request failed", retry_after));
        }

        let tokens = v["usageMetadata"]["totalTokenCount"].as_u64().or(v["usage"]["total_tokens"].as_u64()).unwrap_or(0);
        self.usage.lock().unwrap_or_else(|e| e.into_inner()).push((base_spec(spec).to_string(), tokens));

        let finish_reason = v["candidates"][0]["finishReason"]
            .as_str()
            .or(v["promptFeedback"]["blockReason"].as_str())
            .or(v["choices"][0]["finish_reason"].as_str());
        if matches!(finish_reason, Some("length" | "MAX_TOKENS")) {
            return Err(Failure::Skip(anyhow!("Antwort abgeschnitten ({})", finish_reason.unwrap_or("length"))));
        }

        let text: String = match provider {
            Provider::Gemini => v["candidates"][0]["content"]["parts"]
                .as_array()
                .map(|parts| {
                    parts
                        .iter()
                        .filter(|p| p["thought"].as_bool() != Some(true))
                        .filter_map(|p| p["text"].as_str())
                        .collect()
                })
                .unwrap_or_default(),
            Provider::OpenRouter | Provider::Groq | Provider::OpenAi => {
                v["choices"][0]["message"]["content"].as_str().unwrap_or_default().to_string()
            }
            Provider::ChatGpt => unreachable!("handled above"),
        };
        if text.trim().is_empty() {
            return Err(Failure::Skip(anyhow!("leere Antwort ({})", finish_reason.unwrap_or("no content"))));
        }
        Ok(text)
    }
}

/// How a failed plan request affects the model (codes from the Sign in with ChatGPT docs).
/// Plan errors never switch billing silently; the chain simply moves on to the next model.
fn plan_failure(e: crate::chatgpt::CallError) -> Failure {
    let msg = format!("ChatGPT-Plan: {} [{}]", e.message, e.code);
    match (e.status, e.code.as_str()) {
        // Usage limit reached: cool down the plan and fall through to other models.
        (_, "subscription_sharing_usage_limit_exceeded") => {
            Failure::Cooldown { duration: Duration::from_secs(30 * 60), plan_wide: true, hard: true, err: anyhow!(msg) }
        }
        // Short per-model rate limit (honor Retry-After).
        (429, _) => Failure::Cooldown { duration: e.retry_after.unwrap_or(Duration::from_secs(60)), plan_wide: false, hard: true, err: anyhow!(msg) },
        // Model/route unavailable for this account: avoid repeated retries.
        (_, "subscription_sharing_user_not_eligible" | "subscription_sharing_route_not_supported") => {
            Failure::Cooldown { duration: Duration::from_secs(6 * 3600), plan_wide: true, hard: true, err: anyhow!(msg) }
        }
        (401 | 403, _) => Failure::Cooldown { duration: Duration::from_secs(600), plan_wide: true, hard: true, err: anyhow!(msg) },
        (400 | 404, _) => Failure::Cooldown { duration: Duration::from_secs(300), plan_wide: false, hard: true, err: anyhow!(msg) },
        (408, _) => Failure::Cooldown { duration: Duration::from_secs(60), plan_wide: false, hard: false, err: anyhow!(msg) },
        (500..=599, _) => Failure::Busy(anyhow!(msg)),
        _ => Failure::Skip(anyhow!(msg)),
    }
}

/// Gemini puts a `google.rpc.RetryInfo` with e.g. `"retryDelay": "37s"` into 429 errors.
fn retry_delay(err: &Value) -> Option<Duration> {
    err["details"].as_array()?.iter().find_map(|d| {
        let secs: f64 = d["retryDelay"].as_str()?.trim_end_matches('s').parse().ok()?;
        Some(Duration::from_secs_f64(secs.max(1.0)))
    })
}

/// Extract the JSON object from a completion (prefers fenced ```json blocks, tolerates stray text)
/// and drop nulls so `#[serde(default)]` fields fill in.
fn parse_json(content: &str) -> Result<Value> {
    let candidate = extract_fenced(content).unwrap_or(content);
    let start = candidate.find('{').context("no JSON object in completion")?;
    let end = candidate.rfind('}').context("no JSON object in completion")?;
    let slice = candidate.get(start..=end).context("no JSON object in completion")?;
    let mut v: Value = serde_json::from_str(slice)?;
    strip_nulls(&mut v);
    Ok(v)
}

fn extract_fenced(content: &str) -> Option<&str> {
    let fence = content.find("```json").or_else(|| content.find("```"))?;
    let rest = &content[fence + 3..];
    let after_header = rest.find('\n').map(|i| &rest[i + 1..])?;
    let close = after_header.find("```")?;
    let body = after_header[..close].trim();
    (body.starts_with('{') && body.ends_with('}')).then_some(body)
}

fn strip_nulls(v: &mut Value) {
    match v {
        Value::Object(map) => {
            map.retain(|_, x| !x.is_null());
            map.values_mut().for_each(strip_nulls);
        }
        Value::Array(items) => {
            items.retain(|x| !x.is_null());
            items.iter_mut().for_each(strip_nulls);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_json_and_retry_delay() {
        let v = parse_json("```json\n{\"a\": 1, \"b\": null, \"c\": [{\"d\": null}, null, 2]}\n```").unwrap();
        assert_eq!(v, json!({"a": 1, "c": [{}, 2]}));
        let v2 = parse_json("Note {ignore} here:\n```json\n{\"ok\": true}\n```\nDone }").unwrap();
        assert_eq!(v2, json!({"ok": true}));
        assert!(parse_json("} {").is_err());

        assert_eq!(fast_spec("chatgpt:gpt-6.1-terra#reasoning=medium"), "chatgpt:gpt-6.1-terra#reasoning=low");
        assert_eq!(fast_spec("openai:gpt-6#reasoning=high"), "openai:gpt-6#reasoning=low");
        assert_eq!(fast_spec("openai:gpt-6#reasoning=xhigh"), "openai:gpt-6#reasoning=low");
        assert_eq!(fast_spec("openai:gpt-6#reasoning=low"), "openai:gpt-6#reasoning=low");
        assert_eq!(fast_spec("openai:gpt-6#reasoning=none"), "openai:gpt-6#reasoning=none");
        assert_eq!(fast_spec("gemini:gemini-3.5-flash"), "gemini:gemini-3.5-flash");

        assert!(parse_spec("gemini:gemini-3.5-flash-lite") == (Provider::Gemini, "gemini-3.5-flash-lite"));
        assert!(parse_spec("openrouter:google/gemma-4-31b-it:free") == (Provider::OpenRouter, "google/gemma-4-31b-it:free"));
        assert!(parse_spec("google/gemma-4-31b-it:free") == (Provider::OpenRouter, "google/gemma-4-31b-it:free"));
        assert!(parse_spec("gemma-4-31b-it") == (Provider::Gemini, "gemma-4-31b-it"));
        assert!(parse_spec("groq:qwen/qwen3.8-27b") == (Provider::Groq, "qwen/qwen3.8-27b"));
        let spec = "openrouter:baidu/ernie-5.5-flash-preview:free#reasoning=low";
        assert!(parse_spec(spec) == (Provider::OpenRouter, "baidu/ernie-5.5-flash-preview:free"));
        assert_eq!(reasoning_option(spec), Some("low"));
        assert_eq!(reasoning_option("gemini:gemini-3.5-flash-lite"), None);
        assert!(parse_spec("openai:gpt-6-luna#reasoning=low") == (Provider::OpenAi, "gpt-6-luna"));
        assert_eq!(base_spec("openai:gpt-6-luna#reasoning=low"), "openai:gpt-6-luna");
        assert!(parse_spec("chatgpt:gpt-6.2-sol#reasoning=low") == (Provider::ChatGpt, "gpt-6.2-sol"));

        let err = json!({"details": [{"@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": "37s"}]});
        assert_eq!(retry_delay(&err), Some(Duration::from_secs(37)));
    }

    #[test]
    fn keys_save_load_patch_and_mask() {
        let dir = std::env::temp_dir().join(format!("deutsch-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("api-keys.json");
        let cg = Arc::new(crate::chatgpt::ChatGpt::load(dir.join("chatgpt-auth.json")).unwrap());
        let llm = Llm::with_keys_path(Keys::default(), path.clone(), cg).unwrap();
        assert!(!llm.available("openai:gpt-4.1-mini"));

        let st = llm
            .update_keys(KeysPatch {
                openai: Some("  sk-proj-1234567890abcd  ".into()),
                gemini: Some("short".into()),
                ..Default::default()
            })
            .unwrap();
        assert!(llm.available("openai:gpt-4.1-mini"));
        assert!(llm.available("gemini:gemini-2.5-flash"));
        assert_eq!(st["openai"]["set"], true);
        assert_eq!(st["openai"]["hint"], "sk-p…abcd");
        assert!(!st.to_string().contains("1234567890"));
        assert_eq!(st["gemini"]["hint"], "••••");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Reload from disk matches; None preserves existing keys, empty clears.
        let reloaded = Keys::load(&path).unwrap();
        assert_eq!(reloaded.openai.as_deref(), Some("sk-proj-1234567890abcd"));
        let st2 = llm.update_keys(KeysPatch { openai: Some("   ".into()), ..Default::default() }).unwrap();
        assert!(!llm.available("openai:gpt-4.1-mini"));
        assert!(llm.available("gemini:gemini-2.5-flash"));
        assert_eq!(st2["openai"]["set"], false);
        assert_eq!(st2["gemini"]["set"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
