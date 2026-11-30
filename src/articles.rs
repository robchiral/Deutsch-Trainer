//! New articles for Lesen: the latest pieces from German C1–C2 sources (RSS), imported as clean text
//! with one click – no AI involved. Only freely available articles (Die Zeit and Süddeutsche Zeitung
//! are deliberately omitted because they block automated requests).

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::{ApiResult, bad_request, not_found};
use crate::{Shared, db, util};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// Full text is in the feed (`content:encoded`).
    Feed,
    /// Full text on the article page.
    Page,
}

#[derive(Clone, Copy)]
struct Source {
    id: &'static str,
    name: &'static str,
    feed: &'static str,
    mode: Mode,
    /// Mixed free/paywalled publication: each page is checked when the list is refreshed so only
    /// freely readable articles appear.
    check_free: bool,
}

static SOURCES: [Source; 10] = [
    Source { id: "gdg", name: "Geschichte der Gegenwart", feed: "https://geschichtedergegenwart.ch/feed/", mode: Mode::Page, check_free: false },
    Source { id: "merkur", name: "Merkur", feed: "https://www.merkur-zeitschrift.de/feed/", mode: Mode::Feed, check_free: false },
    Source { id: "blaetter", name: "Blätter", feed: "https://www.blaetter.de/rss.xml", mode: Mode::Page, check_free: true },
    Source { id: "54books", name: "54books", feed: "https://54books.de/feed/", mode: Mode::Feed, check_free: false },
    Source { id: "faz", name: "FAZ", feed: "https://www.faz.net/rss/aktuell/", mode: Mode::Page, check_free: true },
    Source { id: "spiegel", name: "Der Spiegel", feed: "https://www.spiegel.de/index.rss", mode: Mode::Page, check_free: true },
    Source { id: "taz", name: "taz", feed: "https://taz.de/!p4608;rss/", mode: Mode::Page, check_free: false },
    Source { id: "spektrum", name: "Spektrum.de", feed: "https://www.spektrum.de/alias/rss/spektrum-de-rss-feed/996406", mode: Mode::Page, check_free: true },
    Source { id: "netzpolitik", name: "Netzpolitik.org", feed: "https://netzpolitik.org/feed/", mode: Mode::Feed, check_free: false },
    Source { id: "correctiv", name: "Correctiv", feed: "https://correctiv.org/feed/", mode: Mode::Page, check_free: false },
];

pub fn source_ids() -> Vec<String> {
    SOURCES.iter().map(|s| s.id.to_string()).collect()
}

pub fn source_list() -> Vec<(&'static str, &'static str)> {
    SOURCES.iter().map(|s| (s.id, s.name)).collect()
}

/// Feeds refresh once per learning day (after midnight); manual refresh forces reload.
fn feed_cache_fresh(cached_at: i64, now: i64) -> bool {
    cached_at >= util::day_bounds(now).0
}

/// Fallback items kept when a checked feed yields no qualifying articles today (drops older items so
/// stale lists don't linger indefinitely).
const FALLBACK_MAX_AGE: i64 = 14 * 86_400;
/// Cooldown after a transport timeout so a single unresponsive host doesn't stall every Lesen open.
const TIMEOUT_COOLDOWN: i64 = 30 * 60;

fn timeout_cooldowns() -> &'static Mutex<HashMap<&'static str, i64>> {
    static MAP: OnceLock<Mutex<HashMap<&'static str, i64>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn in_timeout_cooldown(id: &'static str, now: i64) -> bool {
    timeout_cooldowns().lock().unwrap_or_else(|e| e.into_inner()).get(id).is_some_and(|&until| until > now)
}

fn set_timeout_cooldown(id: &'static str, until: Option<i64>) {
    let mut map = timeout_cooldowns().lock().unwrap_or_else(|e| e.into_inner());
    match until {
        Some(t) => {
            map.insert(id, t);
        }
        None => {
            map.remove(id);
        }
    }
}

const PER_SOURCE: usize = 6;
/// Mixed free/paywalled feeds scan deeper before filtering, so enough free articles remain.
const CHECK_SCAN: usize = 30;
/// Shorter texts are teasers, live tickers, wire briefs or behind a paywall.
const MIN_WORDS: usize = 400;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Item {
    source: String,
    title: String,
    link: String,
    date: i64,
    teaser: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    content: String,
}

fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent("DeutschTrainer/1.0 (personal reader)")
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_default()
    })
}

type ArticleCache = Mutex<VecDeque<(String, Vec<String>)>>;

/// Small in-memory cache of already-fetched free article paragraphs so clicking an article
/// checked during feed refresh opens instantly without downloading the page twice.
fn article_cache() -> &'static ArticleCache {
    static CACHE: OnceLock<ArticleCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn cache_article_paras(url: String, paras: Vec<String>) {
    let mut cache = article_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|(u, _)| u != &url);
    cache.push_back((url, paras));
    while cache.len() > 60 {
        cache.pop_front();
    }
}

fn cached_article_paras(url: &str) -> Option<Vec<String>> {
    article_cache().lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(u, _)| u == url).map(|(_, p)| p.clone())
}

/// Decodes the HTML entities that occur in feeds and articles; drops soft hyphens.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|&e| e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" | "thinsp" | "ensp" | "emsp" => Some(' '),
            "shy" => Some('\u{ad}'),
            "auml" => Some('ä'),
            "ouml" => Some('ö'),
            "uuml" => Some('ü'),
            "Auml" => Some('Ä'),
            "Ouml" => Some('Ö'),
            "Uuml" => Some('Ü'),
            "szlig" => Some('ß'),
            "bdquo" => Some('„'),
            "ldquo" => Some('“'),
            "rdquo" => Some('”'),
            "sbquo" => Some('‚'),
            "lsquo" => Some('‘'),
            "rsquo" => Some('’'),
            "laquo" => Some('«'),
            "raquo" => Some('»'),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            "hellip" => Some('…'),
            "euro" => Some('€'),
            "copy" => Some('©'),
            "middot" => Some('·'),
            "bull" => Some('•'),
            "sect" => Some('§'),
            "deg" => Some('°'),
            "times" => Some('×'),
            _ => ent
                .strip_prefix("#x")
                .or_else(|| ent.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.replace('\u{ad}', "")
}

/// Removes HTML tags (`<tag …>`, `</tag>`, `<!-- … -->`), leaving standalone `<` (e.g. `3 < 5`) intact.
fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' && chars.peek().is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '/' | '!' | '?')) {
            let mut tag = String::new();
            for x in chars.by_ref() {
                if x == '>' {
                    break;
                }
                if tag.len() < 8 {
                    tag.push(x.to_ascii_lowercase());
                }
            }
            let name = tag.trim_start_matches('/').split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
            if matches!(name, "br" | "p" | "div" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote") {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn unwrap_cdata(s: &str) -> String {
    let raw = s.trim();
    raw.strip_prefix("<![CDATA[")
        .and_then(|x| x.strip_suffix("]]>"))
        .map(str::to_string)
        .unwrap_or_else(|| unescape(raw))
}

fn clean(s: &str) -> String {
    crate::text::squash_ws(&unescape(&strip_tags(s.trim().trim_start_matches("<![CDATA[").trim_end_matches("]]>"))))
}

/// Cleans an RSS text element, which may wrap HTML either in CDATA or as XML-escaped entities (`&lt;p&gt;`).
fn clean_rss(s: &str) -> String {
    clean(&strip_tag_blocks(&unwrap_cdata(s), &["figcaption"]))
}

/// Content of the first `<name …>…</name>` in `xml`.
fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}");
    let mut from = 0;
    while let Some(i) = xml[from..].find(&open).map(|i| i + from) {
        let after = &xml[i + open.len()..];
        // `<link>` must not match `<linkfoo>`.
        if after.starts_with('>') || after.starts_with(' ') {
            let start = i + open.len() + after.find('>')? + 1;
            let end = xml[start..].find(&format!("</{name}>"))? + start;
            return Some(&xml[start..end]);
        }
        from = i + open.len();
    }
    None
}

/// At most `max` characters, cut at a word boundary with "…".
fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    format!("{} …", cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head).trim_end_matches([',', ';', ':']))
}

/// Parses RSS/Atom timestamps, including RFC 2822 dates without a weekday (e.g. taz).
fn parse_date(s: &str) -> i64 {
    chrono::DateTime::parse_from_rfc2822(s)
        .or_else(|_| chrono::DateTime::parse_from_rfc3339(s))
        .or_else(|_| chrono::DateTime::parse_from_str(s, "%d %b %Y %H:%M:%S %z"))
        .map_or(0, |d| d.timestamp())
}

fn parse_feed(source: &str, xml: &str, limit: usize) -> Vec<Item> {
    xml.split("<item")
        .skip(1)
        .filter_map(|chunk| {
            let it = chunk.split("</item>").next()?;
            let title = clean_rss(tag(it, "title")?);
            let link = clean(tag(it, "link")?);
            let date = tag(it, "pubDate").or_else(|| tag(it, "dc:date")).map_or(0, |d| parse_date(&clean(d)));
            let mut teaser_text = clean_rss(tag(it, "description").unwrap_or_default());
            if let Some(rest) = teaser_text.strip_prefix(&title) {
                teaser_text = rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '–' | '—' | '-' | '|' | '·')).to_string();
            }
            let teaser = shorten(&teaser_text, 220);
            let content = tag(it, "content:encoded").map(unwrap_cdata).unwrap_or_default();
            (!title.is_empty() && (link.starts_with("http://") || link.starts_with("https://")))
                .then(|| Item { source: source.into(), title, link, date, teaser, content })
        })
        .filter(|i| !is_live(i))
        .take(limit)
        .collect()
}

/// Filters out live blogs and news tickers.
fn is_live(i: &Item) -> bool {
    let (title, link) = (i.title.to_lowercase(), i.link.to_lowercase());
    ["liveblog", "liveticker", "live-blog", "live-ticker", "newsblog", "+++"].iter().any(|w| title.contains(w) || link.contains(w))
        || i.teaser.contains("+++")
        || title.starts_with("live:")
}

/// Structured page data (schema.org JSON-LD): whether the article is free, and its full text.
fn page_data(html: &str) -> (Option<bool>, Option<String>) {
    fn find(v: &serde_json::Value, free: &mut Option<bool>, body: &mut Option<String>) {
        match v {
            serde_json::Value::Object(map) => {
                for (k, x) in map {
                    match (k.as_str(), x) {
                        ("isAccessibleForFree", serde_json::Value::Bool(b)) if *free != Some(false) => *free = Some(*b),
                        ("isAccessibleForFree", serde_json::Value::String(t)) if *free != Some(false) => {
                            *free = Some(t.eq_ignore_ascii_case("true"))
                        }
                        ("articleBody", serde_json::Value::String(t)) if body.as_ref().is_none_or(|b| b.len() < t.len()) => *body = Some(t.clone()),
                        _ => find(x, free, body),
                    }
                }
            }
            serde_json::Value::Array(items) => items.iter().for_each(|x| find(x, free, body)),
            _ => {}
        }
    }
    let (mut free, mut body) = (None, None);
    for part in html.split("application/ld+json").skip(1) {
        let Some(json) = part.split_once('>').and_then(|(_, rest)| rest.split("</script>").next()) else { continue };
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(json.trim()) {
            find(&v, &mut free, &mut body);
        }
    }
    (free, body.map(|b| unescape(&b)))
}

/// Explicit paywall markers on sites whose JSON-LD omits `isAccessibleForFree` (Blätter) or as a
/// backup alongside it (Spektrum, Der Spiegel). Checked on raw HTML before `<noscript>` removal.
fn is_paywalled(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    (lower.contains("um die verbleibenden") && lower.contains("des textes gelesen"))
        || lower.contains("sie haben bereits ein abo? hier anmelden")
        || lower.contains("im abo erhalten sie exklusiven zugang")
        || lower.contains("sie haben bereits ein print-abo?")
        || lower.contains("sie haben bereits ein digital-abo?")
}

/// Plain article text into paragraphs: existing line breaks, otherwise groups of about four sentences.
fn split_paragraphs(text: &str) -> Vec<String> {
    let lines: Vec<String> = text.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect();
    if lines.len() > 2 {
        return lines;
    }
    let sentences = crate::text::split_sentences(&text.split_whitespace().collect::<Vec<_>>().join(" "));
    sentences.chunks(4).map(|c| c.join(" ")).collect()
}

/// Removes non-prose `<name …>…</name>` blocks in a single pass (scripts, styles, noscript paywalls, captions, asides).
fn strip_tag_blocks(html: &str, names: &[&str]) -> String {
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len());
    let mut pos = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<'
            && let Some(&name) = names.iter().find(|&&n| {
                let end = i + 1 + n.len();
                end <= bytes.len()
                    && bytes[i + 1..end].eq_ignore_ascii_case(n.as_bytes())
                    && bytes.get(end).is_some_and(|b| matches!(b, b'>' | b' ' | b'\t' | b'\n' | b'\r' | b'/'))
            })
        {
            out.push_str(&html[pos..i]);
            let after_name = i + 1 + name.len();
            let Some(gt_rel) = bytes[after_name..].iter().position(|&b| b == b'>') else {
                pos = bytes.len();
                break;
            };
            let gt = after_name + gt_rel;
            let self_closing = html[after_name..gt].trim_end().ends_with('/');
            if self_closing {
                pos = gt + 1;
                i = pos;
                continue;
            }
            // Scan forward case-insensitively for `</name>`.
            let mut j = gt + 1;
            let mut closed = None;
            while j + 2 + name.len() < bytes.len() {
                if bytes[j] == b'<'
                    && bytes[j + 1] == b'/'
                    && bytes[j + 2..j + 2 + name.len()].eq_ignore_ascii_case(name.as_bytes())
                    && bytes[j + 2 + name.len()] == b'>'
                {
                    closed = Some(j + 3 + name.len());
                    break;
                }
                j += 1;
            }
            match closed {
                Some(next) => {
                    pos = next;
                    i = next;
                }
                None => {
                    pos = bytes.len();
                    break;
                }
            }
        } else {
            i += 1;
        }
    }
    out.push_str(&html[pos..]);
    out
}

/// Strips HTML comments (`<!-- … -->`).
fn strip_comments(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find("<!--") {
        out.push_str(&rest[..i]);
        match rest[i + 4..].find("-->") {
            Some(e) => rest = &rest[i + 4 + e + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Finds the matching `</article>` for `<article` starting at `start`, handling nested `<article>` cards.
fn matching_article_end(lower: &str, start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut pos = start;
    while pos < lower.len() {
        let next_open = lower[pos..].find("<article").map(|o| pos + o).filter(|&i| {
            lower[i + 8..].starts_with(|c: char| c == '>' || c.is_ascii_whitespace())
        });
        let next_close = lower[pos..].find("</article>").map(|c| pos + c);
        match (next_open, next_close) {
            (Some(o), Some(c)) if o < c => {
                depth += 1;
                pos = o + 8;
            }
            (_, Some(c)) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(c);
                }
                pos = c + 10;
            }
            _ => return None,
        }
    }
    None
}

/// Paragraphs of the article: the `<article>` with the most paragraphs (or the whole page), without
/// short bits, navigation, captions, subscription/donation and embed-consent notices, script residue
/// and repeats (FAZ has the teaser in two header variants, one of them hidden).
fn paragraphs(html: &str) -> Vec<String> {
    const BOILER: [&str; 19] = [
        "abonn", "newsletter", "cookie", "©", "lesen sie auch", "mehr zum thema", "zur startseite", "anzeige", "registrieren",
        "datenschutz", "document.", "getelementbyid", "externe inhalte anzuzeigen", "externe inhalte angezeigt",
        "erschien zuerst auf", "unterstützt unsere arbeit", "wir machen die arbeit, die sonst keiner macht",
        "correctiv spotlight", "taz zahl ich",
    ];
    let stripped = strip_tag_blocks(&strip_comments(html), &["script", "style", "noscript", "figcaption", "aside", "footer", "nav"]);
    let stripped_lower = stripped.to_ascii_lowercase();
    let mut scope = stripped.as_str();
    let mut best = 0;
    let mut pos = 0;
    while let Some(rel) = stripped_lower[pos..].find("<article") {
        let i = pos + rel;
        if !stripped_lower[i + 8..].starts_with(|c: char| c == '>' || c.is_ascii_whitespace()) {
            pos = i + 8;
            continue;
        }
        let Some(end) = matching_article_end(&stripped_lower, i) else { break };
        let candidate = &stripped[i..end];
        let n = stripped_lower[i..end].matches("<p").count();
        if n > best && n >= 3 {
            best = n;
            scope = candidate;
        }
        pos = end + 10;
    }
    let mut out = Vec::new();
    for part in scope.split("<p").skip(1) {
        if !part.starts_with(|c: char| c == '>' || c.is_ascii_whitespace()) {
            continue;
        }
        let Some(body) = part.split_once('>').map(|(_, b)| b) else { continue };
        let text = clean(body.split("</p>").next().unwrap_or_default());
        let lower = text.to_lowercase();
        if text.split_whitespace().count() >= 6
            && !text.starts_with('Δ')
            && !lower.starts_with("bild:")
            && !lower.starts_with("foto:")
            && !lower.starts_with("foto von ")
            && !BOILER.iter().any(|b| lower.contains(b))
            && !out.contains(&text)
        {
            out.push(text);
        }
    }
    out
}

enum FetchOutcome {
    /// Feed responded over HTTP (200 with 0+ qualifying items, or non-2xx error).
    Checked(Vec<Item>),
    /// Transport failure (offline, DNS, connection error, or timeout).
    NetError { timeout: bool },
}

enum FeedStep {
    Cached(Vec<Item>),
    StaleRefreshing(Vec<Item>),
    Checked(Vec<Item>),
    NetError(Vec<Item>),
}

impl FeedStep {
    fn into_items(self) -> Vec<Item> {
        match self {
            Self::Cached(items) | Self::StaleRefreshing(items) | Self::Checked(items) | Self::NetError(items) => items,
        }
    }
}

fn parse_cached(raw: &str, min_date: Option<i64>) -> Vec<Item> {
    serde_json::from_str::<Vec<Item>>(raw)
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !is_live(i) && min_date.is_none_or(|d| i.date == 0 || i.date >= d))
        .collect()
}

/// Decides which items to show and whether to stamp `ai_cache` with `now`.
/// Checked feeds with 0 qualifying items keep recent cached items (<=14 d) and stamp today to
/// avoid refetching; transport errors keep cached items without stamping so reconnects refresh.
fn apply_fetch(cached: Option<&str>, outcome: FetchOutcome, now: i64) -> (Vec<Item>, Option<Vec<Item>>) {
    match outcome {
        FetchOutcome::Checked(fresh) if !fresh.is_empty() => (fresh.clone(), Some(fresh)),
        FetchOutcome::Checked(_) => {
            let fallback = cached.map(|v| parse_cached(v, Some(now - FALLBACK_MAX_AGE))).unwrap_or_default();
            (fallback.clone(), Some(fallback))
        }
        FetchOutcome::NetError { .. } => (cached.map(|v| parse_cached(v, None)).unwrap_or_default(), None),
    }
}

async fn fetch_source(source: &Source) -> FetchOutcome {
    let scan = if source.check_free {
        CHECK_SCAN
    } else if source.mode == Mode::Feed {
        PER_SOURCE * 2
    } else {
        PER_SOURCE
    };
    let mut fresh = match http().get(source.feed).send().await {
        Ok(r) if r.status().is_success() => match r.text().await {
            Ok(xml) => parse_feed(source.id, &xml, scan),
            Err(e) => {
                eprintln!("Feed {}: {e}", source.name);
                return FetchOutcome::NetError { timeout: e.is_timeout() };
            }
        },
        Ok(r) if r.status().as_u16() == 429 || r.status().is_server_error() => {
            eprintln!("Feed {}: HTTP {} (transient)", source.name, r.status());
            return FetchOutcome::NetError { timeout: false };
        }
        Ok(r) => {
            eprintln!("Feed {}: HTTP {}", source.name, r.status());
            return FetchOutcome::Checked(Vec::new());
        }
        Err(e) => {
            eprintln!("Feed {}: {e}", source.name);
            return FetchOutcome::NetError { timeout: e.is_timeout() };
        }
    };
    if source.check_free && !fresh.is_empty() {
        let (kept, any_response, any_timeout) = only_free(fresh, PER_SOURCE).await;
        if !any_response {
            return FetchOutcome::NetError { timeout: any_timeout };
        }
        fresh = kept;
    } else if source.mode == Mode::Feed {
        fresh.retain(|i| i.content.is_empty() || article_text(&i.content).is_ok());
        fresh.truncate(PER_SOURCE);
    }
    FetchOutcome::Checked(fresh)
}

async fn refresh_source(st: &Shared, source: &Source) -> FeedStep {
    let outcome = fetch_source(source).await;
    let timeout = matches!(outcome, FetchOutcome::NetError { timeout: true });
    let now = util::now();
    let key = format!("feed:{}", source.id);
    let cached = db::cache_entry(&st.db(), &key).ok().flatten();
    let (items, to_cache) = apply_fetch(cached.as_ref().map(|(v, _)| v.as_str()), outcome, now);
    if let Some(store) = to_cache {
        if let Ok(json) = serde_json::to_string(&store) {
            let _ = db::cache_put(&st.db(), &key, &json, now);
        }
        set_timeout_cooldown(source.id, None);
        FeedStep::Checked(items)
    } else {
        if timeout {
            set_timeout_cooldown(source.id, Some(now + TIMEOUT_COOLDOWN));
        }
        FeedStep::NetError(items)
    }
}

async fn feed_step(st: &Shared, source: &Source, force: bool, swr: bool) -> FeedStep {
    let key = format!("feed:{}", source.id);
    let now = util::now();
    if !force {
        let cached = db::cache_entry(&st.db(), &key).ok().flatten();
        if let Some((value, at)) = &cached
            && feed_cache_fresh(*at, now)
        {
            return FeedStep::Cached(parse_cached(value, None));
        }
        if in_timeout_cooldown(source.id, now) {
            return FeedStep::Cached(cached.map(|(v, _)| parse_cached(&v, None)).unwrap_or_default());
        }
        // Stale-while-revalidate: serve cached items immediately and refresh in the background
        // so the first daily open of Lesen never blocks 15–60 s on paywall probes.
        if swr
            && let Some((value, _)) = &cached
        {
            let stale_items = parse_cached(value, None);
            if !stale_items.is_empty() {
                if let Ok(guard) = st.try_inflight(key.clone()) {
                    let st_bg = st.clone();
                    let src = *source;
                    tokio::spawn(async move {
                        let _guard = guard;
                        let _ = refresh_source(&st_bg, &src).await;
                    });
                }
                return FeedStep::StaleRefreshing(stale_items);
            }
        }
    } else {
        set_timeout_cooldown(source.id, None);
    }

    match st.try_inflight(key.clone()) {
        Ok(guard) => {
            if !force
                && let Some((value, at)) = db::cache_entry(&st.db(), &key).ok().flatten()
                && feed_cache_fresh(at, util::now())
            {
                return FeedStep::Cached(parse_cached(&value, None));
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            let st_bg = st.clone();
            let src = *source;
            tokio::spawn(async move {
                let _guard = guard;
                let _ = tx.send(refresh_source(&st_bg, &src).await);
            });
            match rx.await {
                Ok(step) => step,
                Err(_) => {
                    let cached = db::cache_entry(&st.db(), &key).ok().flatten();
                    FeedStep::NetError(cached.map(|(v, _)| parse_cached(&v, None)).unwrap_or_default())
                }
            }
        }
        Err(rx) => {
            crate::wait_inflight(rx, Duration::from_secs(90)).await;
            let cached = db::cache_entry(&st.db(), &key).ok().flatten();
            FeedStep::Cached(cached.map(|(v, _)| parse_cached(&v, None)).unwrap_or_default())
        }
    }
}

async fn feed(st: &Shared, source: &Source, force: bool) -> Vec<Item> {
    feed_step(st, source, force, false).await.into_items()
}

/// The article's paragraphs, or why it can't be read: not free, or too short (teaser, cut-off text).
/// Shared by the list check and the import, so the list only shows what can be opened in full.
fn article_text(html: &str) -> Result<Vec<String>, &'static str> {
    let (free, body) = page_data(html);
    if free == Some(false) || is_paywalled(html) {
        return Err("Dieser Artikel ist nicht frei verfügbar");
    }
    let mut paras = paragraphs(html);
    // Prefer JSON-LD articleBody when it is substantially longer than DOM extraction.
    let words = |p: &[String]| p.iter().map(|x| x.split_whitespace().count()).sum::<usize>();
    if let Some(body) = body {
        let full = split_paragraphs(&body);
        if words(&full) * 10 > words(&paras) * 12 {
            paras = full;
        }
    }
    if words(&paras) < MIN_WORDS {
        return Err("Dieser Artikel ist zu kurz oder nicht vollständig verfügbar");
    }
    Ok(paras)
}

/// Keeps up to `want` articles that can be read in full using a bounded sliding window (≤5 concurrent
/// probes, 10 s timeout each), stopping early once the first `want` free articles in feed order are ready.
/// Also caches parsed paragraphs in memory so importing an article doesn't download it a second time.
async fn only_free(items: Vec<Item>, want: usize) -> (Vec<Item>, bool, bool) {
    const MAX_CONCURRENT: usize = 5;
    let mut set = tokio::task::JoinSet::new();
    let mut next_idx = 0usize;
    let mut results: Vec<Option<Option<Vec<String>>>> = vec![None; items.len()];
    let mut any_response = false;
    let mut any_timeout = false;

    let spawn_one = |set: &mut tokio::task::JoinSet<_>, idx: usize, link: String| {
        set.spawn(async move {
            match http().get(&link).timeout(Duration::from_secs(10)).send().await {
                Ok(r) if r.status().is_success() => {
                    let paras = r.text().await.ok().and_then(|html| article_text(&html).ok());
                    (idx, link, paras, true, false)
                }
                Ok(_) => (idx, link, None, true, false),
                Err(e) => (idx, link, None, false, e.is_timeout()),
            }
        });
    };

    while next_idx < items.len() && set.len() < MAX_CONCURRENT {
        spawn_one(&mut set, next_idx, items[next_idx].link.clone());
        next_idx += 1;
    }

    while let Some(joined) = set.join_next().await {
        if let Ok((idx, link, paras, responded, timed_out)) = joined {
            any_response |= responded;
            any_timeout |= timed_out;
            if let Some(p) = &paras {
                cache_article_paras(link, p.clone());
            }
            results[idx] = Some(paras);
        }
        // Check if a contiguous resolved prefix already contains `want` qualifying articles,
        // and stop spawning further URLs once `total_hits >= want` (later items can never enter top `want`).
        let mut prefix_hits = 0usize;
        let mut prefix_open = true;
        let mut total_hits = 0usize;
        for slot in &results {
            match slot {
                Some(Some(_)) => {
                    total_hits += 1;
                    if prefix_open {
                        prefix_hits += 1;
                    }
                }
                Some(None) => {}
                None => prefix_open = false,
            }
        }
        if prefix_hits >= want {
            set.abort_all();
            break;
        }
        if next_idx < items.len() && total_hits < want {
            spawn_one(&mut set, next_idx, items[next_idx].link.clone());
            next_idx += 1;
        }
    }

    let mut out = Vec::new();
    for (item, slot) in items.into_iter().zip(results) {
        if let Some(Some(paras)) = slot {
            let mut item = item;
            if let Some(first) = paras.first()
                && (item.teaser.is_empty() || item.teaser.starts_with("Blätter Redaktion"))
            {
                item.teaser = shorten(first, 220);
            }
            out.push(item);
            if out.len() >= want {
                break;
            }
        }
    }
    (out, any_response, any_timeout)
}

/// The latest articles of the sources switched on in the settings.
#[derive(Deserialize)]
pub struct ListQuery {
    /// Force reload instead of using the cached feed.
    #[serde(default)]
    refresh: bool,
}

pub async fn list(State(st): State<Shared>, axum::extract::Query(q): axum::extract::Query<ListQuery>) -> ApiResult {
    let enabled = db::get_settings(&st.db())?.article_sources;
    let sources: Vec<&'static Source> = SOURCES.iter().filter(|s| enabled.iter().any(|e| e == s.id)).collect();
    let (feeds, refreshing) = futures_join(&st, &sources, q.refresh).await;
    let out: Vec<_> = sources
        .iter()
        .zip(feeds)
        .map(|(s, items)| {
            json!({
                "id": s.id, "name": s.name,
                "items": items.iter().map(|i| json!({ "title": i.title, "link": i.link, "date": i.date, "teaser": i.teaser })).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(Json(json!({ "sources": out, "refreshing": refreshing })))
}

/// All feeds at once (each may take a few seconds when cold or forced; stale feeds refresh in the background).
async fn futures_join(st: &Shared, sources: &[&'static Source], force: bool) -> (Vec<Vec<Item>>, bool) {
    let mut set = tokio::task::JoinSet::new();
    for (i, s) in sources.iter().enumerate() {
        let (st, s) = (st.clone(), **s);
        set.spawn(async move { (i, feed_step(&st, &s, force, !force).await) });
    }
    let mut steps: Vec<FeedStep> = (0..sources.len()).map(|_| FeedStep::Cached(Vec::new())).collect();
    while let Some(Ok((i, step))) = set.join_next().await {
        steps[i] = step;
    }
    let refreshing = steps.iter().any(|s| matches!(s, FeedStep::StaleRefreshing(_)));
    // If other feeds reached the network, cache a single unreachable host until tomorrow.
    if steps.iter().any(|s| matches!(s, FeedStep::Checked(_))) {
        let now = util::now();
        let to_store: Vec<(String, String)> = sources
            .iter()
            .zip(&steps)
            .filter_map(|(s, step)| {
                let FeedStep::NetError(items) = step else { return None };
                let fallback: Vec<Item> = items
                    .iter()
                    .filter(|i| !is_live(i) && (i.date == 0 || i.date >= now - FALLBACK_MAX_AGE))
                    .cloned()
                    .collect();
                serde_json::to_string(&fallback).ok().map(|json| (format!("feed:{}", s.id), json))
            })
            .collect();
        if !to_store.is_empty() {
            let db = st.db();
            let _ = db::with_tx(&db, || {
                for (k, v) in &to_store {
                    db::cache_put(&db, k, v, now)?;
                }
                Ok(())
            });
        }
    }
    (steps.into_iter().map(FeedStep::into_items).collect(), refreshing)
}

#[derive(Deserialize)]
pub struct ImportReq {
    source: String,
    link: String,
}

/// Fetches the article, extracts its text and adds it to Lesen (once; a second click opens it again).
pub async fn import(State(st): State<Shared>, Json(req): Json<ImportReq>) -> ApiResult {
    let source = SOURCES.iter().find(|s| s.id == req.source).ok_or_else(|| bad_request("Unbekannte Quelle"))?;
    // Check cached feed items first (even if midnight just passed) so clicking a listed article never 404s.
    let cached_item = db::cache_get(&st.db(), &format!("feed:{}", source.id))?
        .and_then(|raw| parse_cached(&raw, None).into_iter().find(|i| i.link == req.link));
    let item = match cached_item {
        Some(i) => i,
        None => feed(&st, source, false).await.into_iter().find(|i| i.link == req.link).ok_or_else(|| not_found("Artikel"))?,
    };
    let title = format!("{} ({})", item.title, source.name);
    let key = format!("import:{}", item.link);
    let _guard = loop {
        if let Some(id) = st.db().query_row("SELECT id FROM readings WHERE title = ?1", [&title], |r| r.get::<_, i64>(0)).optional()? {
            return Ok(Json(json!({ "id": id })));
        }
        match st.try_inflight(key.clone()) {
            Ok(g) => {
                if let Some(id) = st.db().query_row("SELECT id FROM readings WHERE title = ?1", [&title], |r| r.get::<_, i64>(0)).optional()? {
                    return Ok(Json(json!({ "id": id })));
                }
                break g;
            }
            Err(rx) => {
                if !crate::wait_inflight(rx, Duration::from_secs(30)).await {
                    return Err(bad_request("Import dauert ungewöhnlich lange – bitte nochmal versuchen."));
                }
            }
        }
    };
    let paras = if let Some(paras) = cached_article_paras(&item.link) {
        paras
    } else {
        let html = match source.mode {
            Mode::Feed if !item.content.is_empty() => item.content.clone(),
            _ => http().get(&item.link).send().await?.error_for_status()?.text().await?,
        };
        article_text(&html).map_err(bad_request)?
    };
    let db = st.db();
    db.execute("INSERT INTO readings (created_at, title, text) VALUES (?1, ?2, ?3)", params![util::now(), title, paras.join("\n\n")])?;
    Ok(Json(json!({ "id": db.last_insert_rowid() })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feed_parsing_and_article_extraction() {
        // RSS parsing, entities, CDATA, pubDate formats, teaser shortening, and liveblog filtering.
        let xml = r#"<rss><channel><title>X</title><item><title><![CDATA[Streit &amp; Wasser]]></title>
            <link>https://example.org/a</link><pubDate>Mon, 23 Nov 2026 10:00:00 +0100</pubDate>
            <description>Der &#8222;Kulturkampf&#8220; ums Wasser</description></item>
            <item><title>Ohne Wochentag</title>
            <link>https://example.org/b</link><pubDate>23 Nov 2026 19:45:00 +0100</pubDate>
            <description>&lt;span class="field"&gt;Ohne Wochentag&lt;/span&gt; – &lt;figcaption&gt;Symbolbild&lt;/figcaption&gt;&lt;p&gt;Ein Satz mit 3 &amp;lt; 5.&lt;/p&gt;</description></item>
            </channel></rss>"#;
        let items = parse_feed("faz", xml, 8);
        assert_eq!(items.len(), 2);
        assert_eq!((items[0].title.as_str(), items[0].teaser.as_str()), ("Streit & Wasser", "Der „Kulturkampf“ ums Wasser"));
        assert!(items[0].date > 0 && items[1].date > 0);
        assert_eq!(items[1].teaser, "Ein Satz mit 3 < 5.");
        assert_eq!(shorten("eins zwei drei vier", 12), "eins zwei …");
        assert_eq!(unescape("&bdquo;Gr&uuml;&szlig;e&ldquo; &ndash; Test&#X2014;ok"), "„Grüße“ – Test—ok");
        let live = |title: &str, teaser: &str| is_live(&Item { title: title.into(), teaser: teaser.into(), link: "https://x".into(), ..Item::default() });
        assert!(live("Liveblog Ukrainekrieg: Schiff sinkt", "") && live("Krieg", "Angriff +++ Pause") && !live("Streit", "Der Kulturkampf"));

        // JSON-LD page_data, paywall heuristics, and sticky `isAccessibleForFree: false`.
        let ld = r#"<script type="application/ld+json">{"@type":"NewsArticle","isAccessibleForFree":"False","articleBody":"Erster Satz. Zweiter Satz &amp; mehr."}</script>"#;
        assert_eq!(page_data(ld), (Some(false), Some("Erster Satz. Zweiter Satz & mehr.".into())));
        assert_eq!(page_data("<p>ohne Daten</p>"), (None, None));
        let body = (0..420).map(|i| format!("Wort{i}")).collect::<Vec<_>>().join(" ");
        assert!(article_text(&format!("<article><p>{body}</p><p>Sie haben etwa 9% des Textes gelesen. Um die verbleibenden 91% zu lesen, haben Sie die folgenden Möglichkeiten:</p></article>")).is_err());
        assert!(article_text(&format!("<article><p>{body}</p><noscript><p><a href=\"/login/\">Sie haben bereits ein Abo? Hier anmelden!</a></p></noscript></article>")).is_err());
        assert!(article_text(&format!(r#"<script type="application/ld+json">{{"isAccessibleForFree":true}}</script><article><p>{body}</p></article>"#)).is_ok());
        let paid_conflict = format!(
            r#"<script type="application/ld+json">{{"@type":"NewsArticle","isAccessibleForFree":false}}</script>
               <script type="application/ld+json">{{"@type":"WebSite","isAccessibleForFree":true}}</script>
               <article><p>Text {body}</p></article>"#
        );
        assert!(article_text(&paid_conflict).is_err());

        // Boilerplate removal, nested `<article>` preservation, comments/nav/footer stripping.
        let html = r#"<nav><p>Startseite Politik Wirtschaft Kultur Sport Wissen mehr</p></nav>
            <article><figure><figcaption><p>Foto: Ein langes Bildzitat aus dem Archiv der Redaktion.</p></figcaption></figure>
            <p class="source">Bild: Spitzenkandidatin beim Sonderparteitag der Partei im Herbst.</p>
            <p class="x">Als 1960 der Zulas&shy;sungs&shy;antrag auf ihrem Schreibtisch landete, war vieles anders.</p>
            <p>Jetzt den Newsletter abonnieren und nichts mehr verpassen, jeden Tag.</p>
            <p>Δ document.getElementById( "ak_js_2" ).setAttribute( "value", 1 );</p>
            <p class="p1-intro" data-ab-article-header-variant-hidden>Als 1960 der Zulassungsantrag auf ihrem Schreibtisch landete, war vieles anders.</p>
            <p>Um externe Inhalte anzuzeigen, ist Ihre widerrufliche Zustimmung nötig. Weitere Informationen .</p>
            <aside><p>Lesen Sie dazu auch unseren ausführlichen Hintergrundbericht aus der letzten Woche.</p></aside>
            <p>Die Behörde verweigerte die Zulassung, weil die Daten nicht genügten.</p>
            <p>Der Beitrag Testtitel erschien zuerst auf 54books.</p></article>"#;
        let p = paragraphs(html);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p[0].starts_with("Als 1960 der Zulassungsantrag"));

        let nested = format!(
            r#"<article><nav><p>Menü eins zwei drei vier fünf sechs</p></nav><!-- <p>Kommentar eins zwei drei vier fünf sechs</p> -->
               <p>Erster Absatz {body}</p><article><p>Eingebetteter Hinweis eins zwei drei vier fünf sechs.</p></article>
               <p>Zweiter Absatz nach dem eingebetteten Artikel mit vielen Wörtern hier drin.</p>
               <footer><p>Fußzeile eins zwei drei vier fünf sechs sieben</p></footer></article>"#
        );
        let text = article_text(&nested).unwrap().join("\n");
        assert!(text.contains("Erster Absatz") && text.contains("Zweiter Absatz"));
        assert!(!text.contains("Menü") && !text.contains("Kommentar") && !text.contains("Fußzeile"));
    }

    #[test]
    fn feed_caching_and_fallback() {
        let now = 1_750_000_000;
        let (day_start, _) = util::day_bounds(now);
        assert!(feed_cache_fresh(day_start, now) && feed_cache_fresh(day_start + 60, now) && !feed_cache_fresh(day_start - 1, now));

        let cached = serde_json::to_string(&vec![
            Item { source: "spiegel".into(), title: "Neu".into(), link: "https://spiegel.de/a".into(), date: now - 2 * 86_400, ..Item::default() },
            Item { source: "spiegel".into(), title: "Alt".into(), link: "https://spiegel.de/b".into(), date: now - 20 * 86_400, ..Item::default() },
            Item { source: "spiegel".into(), title: "Liveblog: Test".into(), link: "https://spiegel.de/c".into(), date: now - 3600, ..Item::default() },
        ])
        .unwrap();

        let (items, to_cache) = apply_fetch(Some(&cached), FetchOutcome::Checked(Vec::new()), now);
        let stored = to_cache.expect("empty checked feed must stamp today's cache");
        assert_eq!((items.len(), items[0].title.as_str(), stored.len()), (1, "Neu", 1));

        let (empty_items, empty_store) = apply_fetch(None, FetchOutcome::Checked(Vec::new()), now);
        assert!(empty_items.is_empty() && empty_store.expect("must cache empty list").is_empty());

        let (offline_items, offline_store) = apply_fetch(Some(&cached), FetchOutcome::NetError { timeout: false }, now);
        assert_eq!(offline_items.len(), 2);
        assert!(offline_store.is_none());

        let conn = db::open(":memory:").unwrap();
        db::cache_put(&conn, "feed:spiegel", &cached, day_start - 86_400).unwrap();
        assert!(!feed_cache_fresh(db::cache_entry(&conn, "feed:spiegel").unwrap().unwrap().1, now));
        db::cache_put(&conn, "feed:spiegel", &serde_json::to_string(&stored).unwrap(), now).unwrap();
        assert!(feed_cache_fresh(db::cache_entry(&conn, "feed:spiegel").unwrap().unwrap().1, now));
    }

    #[tokio::test]
    async fn paywalled_source_fetches_once_per_day_and_deduplicates_inflight() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let rss_hits = Arc::new(AtomicUsize::new(0));
        let hits_bg = rss_hits.clone();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let article_url = format!("http://{addr}/article");
        let rss_xml = format!(
            r#"<rss><channel><item><title>Plus-Artikel</title><link>{article_url}</link><pubDate>Mon, 23 Nov 2026 10:00:00 +0100</pubDate><description>Teaser</description></item></channel></rss>"#
        );
        let app = axum::Router::new()
            .route(
                "/feed.xml",
                axum::routing::get(move || {
                    let hits = hits_bg.clone();
                    let xml = rss_xml.clone();
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(80)).await;
                        xml
                    }
                }),
            )
            .route(
                "/article",
                axum::routing::get(|| async {
                    r#"<script type="application/ld+json">{"isAccessibleForFree":false}</script><article><p>Paywall</p></article>"#
                }),
            );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let dir = std::env::temp_dir().join(format!("deutsch-articles-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("test.db").display().to_string();
        let cur = crate::curriculum::Curriculum::load().unwrap();
        let conn = db::open(&db_path).unwrap();
        let (bank, _) = crate::bank::Bank::load(std::path::Path::new("data/uebungen"), &cur).unwrap();
        let (forms, _) = crate::forms::Forms::load(std::path::Path::new("data/formen"), &cur).unwrap();
        let chatgpt = Arc::new(crate::chatgpt::ChatGpt::load(dir.join("auth.json")).unwrap());
        let keys = crate::llm::Keys { gemini: None, openrouter: None, groq: None, openai: None };
        let st = Arc::new(crate::AppState {
            db_path,
            port: 0,
            chatgpt: chatgpt.clone(),
            db: Mutex::new(conn),
            llm: crate::llm::Llm::new(keys, chatgpt).unwrap(),
            cur,
            bank,
            forms,
            inflight: Mutex::new(HashMap::new()),
        });

        let now = util::now();
        let (day_start, _) = util::day_bounds(now);
        let stale = serde_json::to_string(&vec![Item {
            source: "testsrc".into(),
            title: "Alter freier Artikel".into(),
            link: "https://example.org/old".into(),
            date: now - 2 * 86_400,
            ..Item::default()
        }])
        .unwrap();
        db::cache_put(&st.db(), "feed:testsrc", &stale, day_start - 86_400).unwrap();

        let feed_url: &'static str = Box::leak(format!("http://{addr}/feed.xml").into_boxed_str());
        let source = Source { id: "testsrc", name: "Test", feed: feed_url, mode: Mode::Page, check_free: true };

        // Two concurrent opens on a stale paywalled source: only one network fetch runs.
        let (a, b) = tokio::join!(feed(&st, &source, false), feed(&st, &source, false));
        assert_eq!(rss_hits.load(Ordering::SeqCst), 1);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].title, "Alter freier Artikel");
        assert_eq!(b.len(), 1);

        // Subsequent opens the same day hit the cache with zero HTTP calls.
        let c = feed(&st, &source, false).await;
        assert_eq!(rss_hits.load(Ordering::SeqCst), 1);
        assert_eq!(c.len(), 1);

        // Explicit refresh forces a new fetch.
        let _ = feed(&st, &source, true).await;
        assert_eq!(rss_hits.load(Ordering::SeqCst), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
