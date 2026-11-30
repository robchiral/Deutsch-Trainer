//! Sign in with ChatGPT for a locally hosted app: OAuth (PKCE, loopback callback) against
//! auth.openai.com, a local credential file, token renewal, and Responses API calls that are
//! billed to the user's ChatGPT plan instead of an API key.
//! See https://developers.openai.com/siwc/token-sharing-open-source

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const AUTHORIZE_URL: &str = "https://auth.openai.com/api/accounts/authorize";
const TOKEN_URL: &str = "https://auth.openai.com/api/accounts/oauth/token";
const DISCOVERY_URL: &str = "https://auth.openai.com/.well-known/openid-configuration";
const ISSUER: &str = "https://auth.openai.com";
const RESOURCE: &str = "https://api.openai.com/v1";
const RESPONSES_URL: &str = "https://api.openai.com/v1/responses";
const MODELS_URL: &str = "https://api.openai.com/v1/models";
const SCOPES: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
/// Without this granted scope, requests must not use the plan.
const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
const APP_NAME: &str = "Deutsch Trainer";
/// Refresh this long before the access token expires.
const REFRESH_MARGIN_SECS: i64 = 120;

/// One local credential record (one ChatGPT account on this machine).
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Credentials {
    /// Stable, opaque id of this installation (`urn:uuid:…`), kept across sign-ins and sign-outs.
    ext_agent_host_id: String,
    /// Issued at the first registration (`oaiapp_…`) and reused for later sign-ins.
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    subject: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_at: i64,
    #[serde(default)]
    scopes: Vec<String>,
    #[serde(default)]
    saved_at: i64,
}

impl Credentials {
    fn plan_allowed(&self) -> bool {
        self.access_token.is_some() && self.scopes.iter().any(|s| s == PLAN_SCOPE)
    }
}

/// An authorization attempt waiting for the browser to come back to the callback.
struct Pending {
    state: String,
    nonce: String,
    verifier: String,
    redirect_uri: String,
    /// Saved client id for a returning account; `None` for a first registration.
    client_id: Option<String>,
    created: i64,
}

/// Why a plan request failed – status and machine-readable code as returned by OpenAI.
#[derive(Debug)]
pub struct CallError {
    pub status: u16,
    pub code: String,
    pub message: String,
    pub retry_after: Option<Duration>,
}

impl CallError {
    fn new(status: u16, code: &str, message: impl Into<String>) -> Self {
        Self { status, code: code.to_string(), message: message.into(), retry_after: None }
    }

    fn with_retry_after(mut self, retry_after: Option<Duration>) -> Self {
        self.retry_after = retry_after;
        self
    }
}

pub struct ChatGpt {
    path: PathBuf,
    http: reqwest::Client,
    /// Async lock: also serialises token refreshes, so a rotating refresh token is never used twice.
    creds: tokio::sync::Mutex<Credentials>,
    /// Mirrors `plan_allowed()` for synchronous checks (model availability).
    active: AtomicBool,
    pending: std::sync::Mutex<Option<Pending>>,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Form-encoded POST body (application/x-www-form-urlencoded).
fn form(builder: reqwest::RequestBuilder, pairs: &[(&str, &str)]) -> reqwest::RequestBuilder {
    let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish();
    builder.header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded").body(body)
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).expect("system random number generator");
    buf
}

fn random_token() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

fn uuid_v4() -> String {
    let mut b = random_bytes::<16>();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Claims of an ID token. It comes straight from the token endpoint over TLS (not through the
/// browser), so – as OpenID Connect allows for that case – the claims are checked, not the signature.
fn id_token_claims(id_token: &str) -> Result<Value> {
    let payload = id_token.split('.').nth(1).context("ID-Token hat kein gültiges Format")?;
    let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).context("ID-Token nicht lesbar")?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn validate_id_token(claims: &Value, client_id: &str, nonce: &str) -> Result<()> {
    if claims["iss"].as_str() != Some(ISSUER) {
        bail!("ID-Token: unerwarteter Aussteller");
    }
    let aud_ok = match &claims["aud"] {
        Value::String(a) => a == client_id,
        Value::Array(list) => list.iter().any(|a| a.as_str() == Some(client_id)),
        _ => false,
    };
    if !aud_ok {
        bail!("ID-Token: gehört nicht zu dieser Anmeldung");
    }
    if claims["exp"].as_i64().is_none_or(|exp| exp <= now()) {
        bail!("ID-Token abgelaufen");
    }
    if claims["nonce"].as_str() != Some(nonce) {
        bail!("ID-Token: Nonce stimmt nicht");
    }
    if claims["sub"].as_str().is_none_or(str::is_empty) {
        bail!("ID-Token ohne Konto-ID");
    }
    Ok(())
}

/// Codes after which a refresh token can never work again: sign in anew.
const DEAD_REFRESH: [&str; 6] =
    ["invalid_grant", "invalid_refresh_token", "token_expired", "refresh_token_expired", "refresh_token_invalidated", "refresh_token_reused"];

impl ChatGpt {
    /// Loads the credential file next to the database, creating a host id on first use.
    pub fn load(path: PathBuf) -> Result<Self> {
        let mut creds: Credentials = match std::fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str(&raw).with_context(|| format!("{} lesen", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Credentials::default(),
            Err(e) => return Err(e.into()),
        };
        let fresh = creds.ext_agent_host_id.is_empty();
        if fresh {
            creds.ext_agent_host_id = format!("urn:uuid:{}", uuid_v4());
        }
        let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).build()?;
        let me = Self {
            path,
            http,
            active: AtomicBool::new(creds.plan_allowed()),
            creds: tokio::sync::Mutex::new(creds.clone()),
            pending: std::sync::Mutex::new(None),
        };
        if fresh {
            me.write(&creds)?;
        }
        Ok(me)
    }

    /// Whether requests can use the ChatGPT plan right now.
    pub fn active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    /// Writes the credentials atomically and readable only by the owner; never logged.
    fn write(&self, creds: &Credentials) -> Result<()> {
        if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        let _ = std::fs::remove_file(&tmp);
        {
            use std::io::Write;
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut f = opts.open(&tmp)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
            }
            f.write_all(serde_json::to_string_pretty(creds)?.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &self.path)?;
        self.active.store(creds.plan_allowed(), Ordering::Relaxed);
        Ok(())
    }

    pub async fn status(&self) -> Value {
        let c = self.creds.lock().await;
        json!({
            "connected": c.access_token.is_some(),
            "registered": c.client_id.is_some(),
            "email": c.email,
            "plan": c.plan_allowed(),
        })
    }

    /// Starts sign-in: returns the URL to open in the browser.
    pub async fn start_login(&self, port: u16) -> Result<String> {
        let c = self.creds.lock().await;
        let (state, nonce, verifier) = (random_token(), random_token(), random_token());
        let redirect_uri = format!("http://127.0.0.1:{port}/auth/callback");
        let mut params = vec![
            ("client_id", c.client_id.clone().unwrap_or_else(|| "dynamic_agent_client".into())),
            ("ext_agent_host_id", c.ext_agent_host_id.clone()),
            ("response_type", "code".into()),
            ("redirect_uri", redirect_uri.clone()),
            ("scope", SCOPES.into()),
            ("resource", RESOURCE.into()),
            ("state", state.clone()),
            ("nonce", nonce.clone()),
            ("code_challenge_method", "S256".into()),
            ("code_challenge", pkce_challenge(&verifier)),
        ];
        match (&c.client_id, &c.id_token, &c.email) {
            (None, ..) => params.push(("agent_name_hint", APP_NAME.into())),
            (Some(_), id_token, email) => {
                if let Some(t) = id_token {
                    params.push(("id_token_hint", t.clone()));
                }
                if let Some(e) = email {
                    params.push(("login_hint", e.clone()));
                }
            }
        }
        let url = url::Url::parse_with_params(AUTHORIZE_URL, &params)?;
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(Pending { state, nonce, verifier, redirect_uri, client_id: c.client_id.clone(), created: now() });
        Ok(url.into())
    }

    /// Handles the browser's return to `/auth/callback`: checks state, exchanges the code,
    /// validates the ID token and the plan permission, and saves the credentials.
    pub async fn finish_login(&self, query: &HashMap<String, String>) -> Result<()> {
        let pending = self.pending.lock().unwrap_or_else(|e| e.into_inner()).take().context("Keine Anmeldung offen – bitte erneut starten")?;
        if query.get("state") != Some(&pending.state) || now() - pending.created > 15 * 60 {
            bail!("Anmeldung ungültig oder abgelaufen – bitte erneut starten");
        }
        if let Some(err) = query.get("error") {
            if err == "access_denied" {
                bail!("Anmeldung abgebrochen oder Nutzung des ChatGPT-Plans nicht erlaubt");
            }
            bail!("Anmeldung fehlgeschlagen: {err}");
        }
        let code = query.get("code").context("Antwort ohne Code")?;
        let client_id = match (&pending.client_id, query.get("client_id")) {
            (Some(saved), Some(returned)) if saved != returned => bail!("Anmeldung gehört zu einem anderen Client"),
            (Some(saved), _) => saved.clone(),
            (None, Some(issued)) if issued != "dynamic_agent_client" => issued.clone(),
            (None, _) => bail!("Registrierung unvollständig (keine Client-ID) – bitte erneut starten"),
        };
        let pairs = [
            ("grant_type", "authorization_code"),
            ("client_id", client_id.as_str()),
            ("code", code.as_str()),
            ("code_verifier", pending.verifier.as_str()),
            ("redirect_uri", pending.redirect_uri.as_str()),
            ("resource", RESOURCE),
        ];
        let resp = form(self.http.post(TOKEN_URL), &pairs).timeout(Duration::from_secs(20)).send().await?;
        let status = resp.status();
        let tok: Value = resp.json().await.unwrap_or_default();
        if !status.is_success() {
            bail!("Code-Austausch fehlgeschlagen ({status}): {}", tok["error"].as_str().unwrap_or("unbekannt"));
        }
        let id_token = tok["id_token"].as_str().context("Antwort ohne ID-Token")?;
        let claims = id_token_claims(id_token)?;
        validate_id_token(&claims, &client_id, &pending.nonce)?;
        let mut c = self.creds.lock().await;
        let subject = claims["sub"].as_str().unwrap_or_default().to_string();
        if c.client_id.as_deref() == Some(client_id.as_str()) && c.subject.as_ref().is_some_and(|s| *s != subject) {
            bail!("Angemeldet wurde ein anderes Konto als das gespeicherte");
        }
        let scopes: Vec<String> = tok["scope"].as_str().unwrap_or_default().split_whitespace().map(String::from).collect();
        c.client_id = Some(client_id);
        c.subject = Some(subject);
        c.email = claims["email"].as_str().map(String::from);
        c.id_token = Some(id_token.to_string());
        c.access_token = tok["access_token"].as_str().map(String::from);
        c.refresh_token = tok["refresh_token"].as_str().map(String::from);
        c.expires_at = now() + tok["expires_in"].as_i64().unwrap_or(3600);
        c.scopes = scopes;
        c.saved_at = now();
        self.write(&c)?;
        if !c.plan_allowed() {
            bail!("Angemeldet, aber die Nutzung des ChatGPT-Plans wurde nicht erlaubt");
        }
        Ok(())
    }

    /// A valid access token, refreshed shortly before it expires.
    async fn access_token(&self) -> Result<String, CallError> {
        let mut c = self.creds.lock().await;
        if !c.plan_allowed() {
            return Err(CallError::new(401, "not_signed_in", "nicht mit ChatGPT angemeldet"));
        }
        if c.expires_at - now() < REFRESH_MARGIN_SECS {
            self.refresh(&mut c).await?;
        }
        Ok(c.access_token.clone().unwrap_or_default())
    }

    /// Forces a token refresh after an unexpected 401, skipping if another caller already rotated it.
    async fn force_refresh(&self, failed_token: &str) -> Result<String, CallError> {
        let mut c = self.creds.lock().await;
        if !c.plan_allowed() {
            return Err(CallError::new(401, "not_signed_in", "nicht mit ChatGPT angemeldet"));
        }
        if c.access_token.as_deref() == Some(failed_token) {
            self.refresh(&mut c).await?;
        }
        c.access_token.clone().ok_or_else(|| CallError::new(401, "not_signed_in", "nicht mit ChatGPT angemeldet"))
    }

    async fn refresh(&self, c: &mut Credentials) -> Result<(), CallError> {
        let (Some(client_id), Some(refresh)) = (c.client_id.clone(), c.refresh_token.clone()) else {
            c.access_token = None;
            let _ = self.write(c);
            return Err(CallError::new(401, "not_signed_in", "Anmeldung abgelaufen – bitte erneut mit ChatGPT anmelden"));
        };
        let pairs = [("grant_type", "refresh_token"), ("client_id", client_id.as_str()), ("refresh_token", refresh.as_str()), ("resource", RESOURCE)];
        let resp = form(self.http.post(TOKEN_URL), &pairs)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    CallError::new(408, "timeout", "Token-Erneuerung: Zeitüberschreitung")
                } else {
                    CallError::new(503, "network", format!("Token-Erneuerung fehlgeschlagen: {e}"))
                }
            })?;
        let status = resp.status().as_u16();
        let tok: Value = resp.json().await.unwrap_or_default();
        if status >= 400 {
            let code = tok["error"].as_str().or(tok["error"]["code"].as_str()).unwrap_or("refresh_failed").to_string();
            if DEAD_REFRESH.contains(&code.as_str()) {
                // Dead refresh token: clear tokens, keep account/client id for re-login.
                c.access_token = None;
                c.refresh_token = None;
                let _ = self.write(c);
                return Err(CallError::new(401, &code, "Anmeldung abgelaufen – bitte erneut mit ChatGPT anmelden"));
            }
            return Err(CallError::new(status, &code, "Token-Erneuerung fehlgeschlagen"));
        }
        let Some(access) = tok["access_token"].as_str().filter(|s| !s.is_empty()) else {
            return Err(CallError::new(503, "invalid_token_response", "Token-Antwort unvollständig"));
        };
        c.access_token = Some(access.to_string());
        if let Some(r) = tok["refresh_token"].as_str().filter(|s| !s.is_empty()) {
            c.refresh_token = Some(r.to_string());
        }
        if let Some(t) = tok["id_token"].as_str().filter(|s| !s.is_empty()) {
            c.id_token = Some(t.to_string());
        }
        if let Some(s) = tok["scope"].as_str() {
            c.scopes = s.split_whitespace().map(String::from).collect();
        }
        c.expires_at = now() + tok["expires_in"].as_i64().unwrap_or(3600);
        c.saved_at = now();
        self.write(c).map_err(|e| CallError::new(500, "storage", format!("Anmeldedaten speichern: {e}")))
    }

    /// Signs out: forgets local tokens immediately (keeping client id and host id for later sign-in)
    /// and then revokes the renewable session remotely on a best-effort basis without holding locks.
    pub async fn sign_out(&self) -> Result<bool> {
        let revoke_pair = {
            let mut c = self.creds.lock().await;
            let pair = c.client_id.clone().zip(c.refresh_token.clone());
            c.access_token = None;
            c.refresh_token = None;
            c.id_token = None;
            c.scopes.clear();
            self.write(&c)?;
            pair
        };
        let mut revoked = false;
        if let Some((client_id, refresh)) = revoke_pair
            && let Ok(disc) = self.http.get(DISCOVERY_URL).timeout(Duration::from_secs(10)).send().await
            && let Ok(disc) = disc.json::<Value>().await
            && let Some(endpoint) = disc["revocation_endpoint"].as_str()
        {
            let pairs = [("token", refresh.as_str()), ("token_type_hint", "refresh_token"), ("client_id", client_id.as_str())];
            revoked = form(self.http.post(endpoint), &pairs)
                .timeout(Duration::from_secs(10))
                .send()
                .await
                .is_ok_and(|r| r.status().is_success());
        }
        Ok(revoked)
    }

    /// Models available to the signed-in account: (slug, display name).
    pub async fn models(&self) -> Result<Vec<(String, String)>> {
        let token = self.access_token().await.map_err(|e| anyhow!(e.message))?;
        let mut resp = self.http.get(MODELS_URL).bearer_auth(&token).timeout(Duration::from_secs(20)).send().await?;
        if resp.status().as_u16() == 401 {
            let fresh = self.force_refresh(&token).await.map_err(|e| anyhow!(e.message))?;
            resp = self.http.get(MODELS_URL).bearer_auth(&fresh).timeout(Duration::from_secs(20)).send().await?;
        }
        let status = resp.status();
        let v: Value = resp.json().await.unwrap_or_default();
        if !status.is_success() {
            bail!("Modellliste nicht verfügbar ({status})");
        }
        let list = v["models"].as_array().or(v["data"].as_array()).cloned().unwrap_or_default();
        Ok(list
            .iter()
            .filter(|m| m["visibility"].as_str().is_none_or(|vis| vis == "list"))
            .filter_map(|m| {
                let slug = m["slug"].as_str().or(m["id"].as_str())?;
                Some((slug.to_string(), m["display_name"].as_str().unwrap_or(slug).to_string()))
            })
            .collect())
    }

    async fn send_respond(&self, token: &str, body: &Value, timeout: Duration) -> Result<reqwest::Response, CallError> {
        self.http
            .post(RESPONSES_URL)
            .bearer_auth(token)
            .header(reqwest::header::ACCEPT_ENCODING, "identity")
            .timeout(timeout)
            .json(body)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    CallError::new(408, "timeout", "Zeitüberschreitung")
                } else {
                    CallError::new(503, "network", e.to_string())
                }
            })
    }

    /// One Responses API request on the user's plan, streamed to completion. Returns the text
    /// and the total token count.
    pub async fn respond(&self, model: &str, system: &str, user: &str, reasoning: Option<&str>, timeout: Duration) -> Result<(String, u64), CallError> {
        let token = self.access_token().await?;
        // Plan endpoint requirements: store=false, stream=true, instructions + input (no temperature/max_output_tokens).
        let mut body = json!({
            "model": model,
            "instructions": system,
            "input": [{"role": "user", "content": user}],
            "store": false,
            "stream": true,
        });
        if let Some(effort) = reasoning {
            body["reasoning"] = json!({ "effort": effort });
        }
        let mut resp = self.send_respond(&token, &body, timeout).await?;
        if resp.status().as_u16() == 401 {
            let fresh = self.force_refresh(&token).await?;
            resp = self.send_respond(&fresh, &body, timeout).await?;
        }
        let status = resp.status().as_u16();
        if status >= 400 {
            let retry_after = parse_retry_after(resp.headers());
            let v: Value = resp.json().await.unwrap_or_default();
            let code = v["error"]["code"].as_str().unwrap_or("http_error");
            let msg = v["error"]["message"].as_str().or(v["detail"].as_str()).unwrap_or("Anfrage abgelehnt");
            let param = v["error"]["param"].as_str().map(|p| format!(" ({p})")).unwrap_or_default();
            return Err(CallError::new(status, code, format!("{msg}{param}")).with_retry_after(retry_after));
        }
        let mut sse = SseDecoder::default();
        loop {
            let chunk = resp.chunk().await.map_err(|e| {
                if e.is_timeout() {
                    CallError::new(408, "timeout", "Zeitüberschreitung beim Lesen der Antwort")
                } else {
                    CallError::new(503, "network", format!("Verbindung abgebrochen: {e}"))
                }
            })?;
            let Some(chunk) = chunk else { break };
            sse.feed(&chunk)?;
        }
        sse.finish()
    }
}

#[derive(Default, Deserialize)]
struct SseEvent {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    delta: String,
    response: Option<SseResponse>,
    code: Option<String>,
    message: Option<String>,
    error: Option<SseError>,
}

#[derive(Default, Deserialize)]
struct SseResponse {
    usage: Option<SseUsage>,
    error: Option<SseError>,
    incomplete_details: Option<SseIncomplete>,
}

#[derive(Default, Deserialize)]
struct SseUsage {
    #[serde(default)]
    total_tokens: u64,
}

#[derive(Default, Deserialize)]
struct SseError {
    code: Option<String>,
    message: Option<String>,
}

#[derive(Default, Deserialize)]
struct SseIncomplete {
    reason: Option<String>,
}

#[derive(Default)]
struct SseDecoder {
    raw: Vec<u8>,
    state: SseState,
}

#[derive(Default)]
struct SseState {
    text: String,
    tokens: u64,
    done: bool,
}

/// Finds the earliest SSE event boundary (`\n\n` or `\r\n\r\n`), returning `(frame_end, sep_len)`.
fn find_frame_end(buf: &[u8]) -> Option<(usize, usize)> {
    let mut i = 0;
    while i + 1 < buf.len() {
        if buf[i] == b'\n' && buf[i + 1] == b'\n' {
            return Some((i, 2));
        }
        if i + 3 < buf.len() && buf[i] == b'\r' && buf[i + 1] == b'\n' && buf[i + 2] == b'\r' && buf[i + 3] == b'\n' {
            return Some((i, 4));
        }
        i += 1;
    }
    None
}

/// Parses a numeric `Retry-After` header in seconds (clamped to >= 1 s).
pub(crate) fn parse_retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.trim().parse::<f64>().ok())
        .map(|s| Duration::from_secs_f64(s.max(1.0)))
}

fn sse_error_status(code: &str) -> u16 {
    match code {
        "subscription_sharing_usage_limit_exceeded" | "rate_limit_exceeded" => 429,
        "server_error" => 503,
        c if c.ends_with("_unavailable") => 503,
        _ => 400,
    }
}

impl SseDecoder {
    fn feed(&mut self, chunk: &[u8]) -> Result<(), CallError> {
        self.raw.extend_from_slice(chunk);
        let mut pos = 0;
        while let Some((rel, sep)) = find_frame_end(&self.raw[pos..]) {
            let end = pos + rel;
            let frame = String::from_utf8_lossy(&self.raw[pos..end]);
            self.state.handle_frame(&frame)?;
            pos = end + sep;
        }
        if pos > 0 {
            self.raw.drain(..pos);
        }
        Ok(())
    }

    fn finish(mut self) -> Result<(String, u64), CallError> {
        if !self.state.done && !self.raw.is_empty() {
            let tail = std::mem::take(&mut self.raw);
            let frame = String::from_utf8_lossy(&tail);
            self.state.handle_frame(&frame)?;
        }
        if !self.state.done {
            return Err(CallError::new(503, "stream_ended", "Antwort ohne Abschluss beendet"));
        }
        Ok((self.state.text, self.state.tokens))
    }
}

impl SseState {
    fn handle_frame(&mut self, event: &str) -> Result<(), CallError> {
        for data in event.lines().filter_map(|l| l.strip_prefix("data:")).map(str::trim) {
            let Ok(ev) = serde_json::from_str::<SseEvent>(data) else { continue };
            match ev.kind.as_str() {
                "response.output_text.delta" => self.text.push_str(&ev.delta),
                "response.completed" => {
                    self.tokens = ev.response.and_then(|r| r.usage).map_or(0, |u| u.total_tokens);
                    self.done = true;
                }
                "response.failed" => {
                    let err = ev.response.and_then(|r| r.error);
                    let code = err.as_ref().and_then(|e| e.code.as_deref()).unwrap_or("response_failed");
                    let msg = err.as_ref().and_then(|e| e.message.as_deref()).unwrap_or("Antwort fehlgeschlagen");
                    return Err(CallError::new(sse_error_status(code), code, msg));
                }
                "response.incomplete" => {
                    let reason = ev
                        .response
                        .and_then(|r| r.incomplete_details)
                        .and_then(|d| d.reason)
                        .unwrap_or_else(|| "unvollständig".into());
                    return Err(CallError::new(400, "incomplete", format!("Antwort unvollständig ({reason})")));
                }
                "error" => {
                    let code = ev.code.as_deref().or(ev.error.as_ref().and_then(|e| e.code.as_deref())).unwrap_or("stream_error");
                    let msg = ev.message.as_deref().or(ev.error.as_ref().and_then(|e| e.message.as_deref())).unwrap_or("Fehler im Stream");
                    return Err(CallError::new(sse_error_status(code), code, msg));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_pkce_host_id_and_id_token() {
        // RFC 7636, Appendix B
        assert_eq!(pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");

        let id = uuid_v4();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
        assert!(matches!(&id[19..20], "8" | "9" | "a" | "b"));

        let claims = json!({"iss": ISSUER, "aud": "oaiapp_1", "exp": now() + 600, "nonce": "n", "sub": "user-1"});
        let token = format!("x.{}.y", URL_SAFE_NO_PAD.encode(claims.to_string()));
        let parsed = id_token_claims(&token).unwrap();
        assert!(validate_id_token(&parsed, "oaiapp_1", "n").is_ok());
        assert!(validate_id_token(&parsed, "oaiapp_2", "n").is_err(), "wrong audience");
        assert!(validate_id_token(&parsed, "oaiapp_1", "other").is_err(), "wrong nonce");
        let expired = json!({"iss": ISSUER, "aud": ["oaiapp_1"], "exp": now() - 1, "nonce": "n", "sub": "user-1"});
        assert!(validate_id_token(&expired, "oaiapp_1", "n").is_err(), "expired");
    }

    #[test]
    fn sse_decoder_handles_split_utf8_crlf_and_eof() {
        let mut dec = SseDecoder::default();
        let part1 = b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"Gr\xc3";
        let part2 = b"\xbc\xc3\x9fe\"}\r\n\r\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"total_tokens\":42}}}";
        dec.feed(part1).unwrap();
        dec.feed(part2).unwrap();
        let (text, tokens) = dec.finish().unwrap();
        assert_eq!(text, "Grüße");
        assert_eq!(tokens, 42);
    }
}
