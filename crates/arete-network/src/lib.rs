//! Arete network: HTTP(S) fetch pipeline, independent of windowing and the
//! rendering engine.
//!
//! The transport is reqwest (blocking client with native TLS verification on
//! Windows, redirect following and compressed response support). This crate
//! owns URL validation, request policy, response size limits, an honest error
//! taxonomy and charset decoding for HTML documents. It embeds no browser
//! engine and no script runtime.

mod cache;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

pub use reqwest::Url;
use reqwest::blocking::Client;
use reqwest::cookie::{CookieStore, Jar};
use reqwest::header::{ACCEPT, COOKIE, LOCATION, SET_COOKIE};

pub const USER_AGENT: &str = concat!("Arete/", env!("CARGO_PKG_VERSION"));

/// Maximum number of redirects followed for a single fetch.
pub const MAX_REDIRECTS: usize = 10;

/// Maximum response body size kept in memory (16 MiB).
pub const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

/// How many leading body bytes are inspected for a `<meta charset>` hint.
const META_SNIFF_BYTES: usize = 2048;

const ACCEPT_VALUE: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";

#[derive(Debug, Clone)]
pub struct FetchOptions {
    pub timeout: Duration,
    /// Cooperative cancellation flag. Checked before the request starts,
    /// between body chunks, and before returning a response. A fetch blocked
    /// inside DNS, connect, TLS or a single socket read cannot be interrupted
    /// until that call returns; it then stops without decoding or returning the
    /// body.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Default for FetchOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(15),
            cancel: None,
        }
    }
}

impl FetchOptions {
    /// Returns `true` when the caller has asked to cancel this fetch.
    pub fn is_cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    }

    /// Attach a cooperative cancellation flag.
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = Some(cancel);
        self
    }
}

/// A completed HTTP response. Non-2xx statuses are still `Ok` responses; the
/// caller decides how to present them.
#[derive(Debug, Clone)]
pub struct FetchResponse {
    pub requested_url: String,
    pub final_url: String,
    pub status: u16,
    /// Header names are stored lowercase; values are UTF-8 (non-UTF-8 values
    /// are omitted).
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl FetchResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn content_type(&self) -> Option<&str> {
        self.header("content-type")
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// Decode the response body to text using the Content-Type charset,
    /// a `<meta charset>` hint, BOM sniffing, or UTF-8/windows-1252 fallback.
    pub fn text(&self) -> String {
        decode_text(&self.body, self.content_type())
    }
}

/// Error taxonomy for failed fetches. Every variant is user-presentable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkError {
    InvalidUrl(String),
    UnsupportedScheme(String),
    Dns(String),
    Tls(String),
    Timeout(String),
    Connect(String),
    TooManyRedirects(String),
    TooLarge(String),
    Body(String),
    Request(String),
    Cancelled,
}

impl NetworkError {
    /// Short page/tab title describing the failure.
    pub fn title(&self) -> &'static str {
        match self {
            NetworkError::InvalidUrl(_) => "Invalid address",
            NetworkError::UnsupportedScheme(_) => "Unsupported scheme",
            NetworkError::Dns(_) => "Server not found",
            NetworkError::Tls(_) => "Secure connection failed",
            NetworkError::Timeout(_) => "Connection timed out",
            NetworkError::Connect(_) => "Can't reach this site",
            NetworkError::TooManyRedirects(_) => "Too many redirects",
            NetworkError::TooLarge(_) => "Response too large",
            NetworkError::Body(_) => "Response interrupted",
            NetworkError::Request(_) => "Request failed",
            NetworkError::Cancelled => "Load stopped",
        }
    }

    /// One-line explanation for the error page.
    pub fn explanation(&self) -> &'static str {
        match self {
            NetworkError::InvalidUrl(_) => "Arete could not understand this address.",
            NetworkError::UnsupportedScheme(_) => {
                "Arete can only fetch http:// and https:// addresses over the network."
            }
            NetworkError::Dns(_) => "The server's network address could not be resolved.",
            NetworkError::Tls(_) => {
                "A secure connection could not be established or the certificate was not trusted."
            }
            NetworkError::Timeout(_) => "The server did not respond in time.",
            NetworkError::Connect(_) => "Arete could not open a connection to the server.",
            NetworkError::TooManyRedirects(_) => {
                "The server redirected the request too many times."
            }
            NetworkError::TooLarge(_) => {
                "The response exceeded Arete's in-memory document size limit."
            }
            NetworkError::Body(_) => "The connection ended before the response was complete.",
            NetworkError::Request(_) => "The HTTP request could not be completed.",
            NetworkError::Cancelled => "The request was stopped before it completed.",
        }
    }

    /// Technical detail string shown below the explanation.
    pub fn detail(&self) -> &str {
        match self {
            NetworkError::InvalidUrl(m)
            | NetworkError::UnsupportedScheme(m)
            | NetworkError::Dns(m)
            | NetworkError::Tls(m)
            | NetworkError::Timeout(m)
            | NetworkError::Connect(m)
            | NetworkError::TooManyRedirects(m)
            | NetworkError::TooLarge(m)
            | NetworkError::Body(m)
            | NetworkError::Request(m) => m,
            NetworkError::Cancelled => "cancelled by the caller",
        }
    }
}

impl fmt::Display for NetworkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.title(), self.detail())
    }
}

impl std::error::Error for NetworkError {}

#[cfg(feature = "network-debug")]
mod diagnostic;

#[cfg(not(feature = "network-debug"))]
fn client() -> Result<&'static Client, NetworkError> {
    use std::sync::OnceLock;
    static CLIENT: OnceLock<Result<Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .user_agent(USER_AGENT)
                .redirect(reqwest::redirect::Policy::none())
                .referer(false)
                .build()
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| NetworkError::Request(format!("could not initialise HTTP client: {e}")))
}

/// Fetch a `http://` or `https://` URL and return the complete response.
///
/// Network and protocol failures are returned as [`NetworkError`]. HTTP error
/// statuses (4xx/5xx) are returned as `Ok` responses so callers can report the
/// real status code.
pub fn fetch(url: &str, options: &FetchOptions) -> Result<FetchResponse, NetworkError> {
    Session::default().request(url, options, Request::Document, None)
}

#[derive(Clone, Copy)]
pub enum Request<'a> {
    Document,
    Resource { page: &'a Url, shields: bool },
    SameOrigin { page: &'a Url, shields: bool },
}

#[derive(Default)]
struct Memory {
    cookies: HashMap<String, (Jar, usize)>,
    cache: cache::Cache,
    generation: u64,
}

/// A window owns its browsing session, including private windows. Only
/// same-origin subresources carry or set cookies, even after redirects.
#[derive(Default)]
pub struct Session {
    memory: Mutex<Memory>,
    rules: RwLock<HashSet<String>>,
}

impl Session {
    pub fn clear(&self) {
        let mut mem = self.memory.lock().unwrap();
        let generation = mem.generation.wrapping_add(1);
        *mem = Memory {
            generation,
            ..Default::default()
        };
    }

    pub fn set_rules(&self, domains: &str) -> usize {
        let rules: HashSet<_> = domains
            .lines()
            .map(str::trim)
            .filter(|d| {
                d.len() <= 253
                    && d.contains('.')
                    && d.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
            })
            .take(500_000)
            .map(str::to_ascii_lowercase)
            .collect();
        let n = rules.len();
        if n != 0 {
            *self.rules.write().unwrap() = rules;
        }
        n
    }

    fn blocked(&self, host: &str) -> bool {
        let rules = self.rules.read().unwrap();
        let mut domain = host.trim_end_matches('.');
        loop {
            if rules.contains(domain)
                || matches!(
                    domain,
                    "doubleclick.net"
                        | "googlesyndication.com"
                        | "google-analytics.com"
                        | "googletagmanager.com"
                        | "adnxs.com"
                        | "scorecardresearch.com"
                        | "adsrvr.org"
                        | "hotjar.com"
                        | "connect.facebook.net"
                        | "taboola.com"
                        | "outbrain.com"
                        | "criteo.com"
                )
            {
                return true;
            }
            let Some((_, tail)) = domain.split_once('.') else {
                return false;
            };
            domain = tail;
        }
    }

    pub fn request(
        &self,
        url: &str,
        options: &FetchOptions,
        kind: Request<'_>,
        form: Option<&str>,
    ) -> Result<FetchResponse, NetworkError> {
        #[cfg(feature = "network-debug")]
        let trace = diagnostic::Trace::new();
        let result = self.request_inner(
            url,
            options,
            kind,
            form,
            #[cfg(feature = "network-debug")]
            &trace,
        );
        #[cfg(feature = "network-debug")]
        match &result {
            Ok(r) => trace.event(format_args!(
                "complete status={} body_bytes={}",
                r.status,
                r.body.len()
            )),
            Err(e) => trace.event(format_args!("failure category={}", e.title())),
        }
        result
    }
    fn request_inner(
        &self,
        url: &str,
        options: &FetchOptions,
        kind: Request<'_>,
        form: Option<&str>,
        #[cfg(feature = "network-debug")] trace: &diagnostic::Trace,
    ) -> Result<FetchResponse, NetworkError> {
        if options.is_cancelled() {
            return Err(NetworkError::Cancelled);
        }
        let trimmed = url.trim();
        validate_url(trimmed)?;
        #[cfg(not(feature = "network-debug"))]
        let client = client()?;
        let mut current =
            Url::parse(trimmed).map_err(|e| NetworkError::InvalidUrl(e.to_string()))?;
        let start = Instant::now();

        #[cfg(feature = "network-debug")]
        let client = trace.client()?;
        let mut redirects = 0;
        let generation = self.memory.lock().unwrap().generation;
        let mut post = form;
        let (response, cache_key) = loop {
            #[cfg(feature = "network-debug")]
            trace.begin(&current, redirects);
            if options.is_cancelled() {
                return Err(NetworkError::Cancelled);
            }
            validate_url(current.as_str())?;
            let origin = current.origin();
            let key = origin.ascii_serialization();
            let (first_party, partition) = match kind {
                Request::Document => (true, None),
                Request::Resource { page, shields } | Request::SameOrigin { page, shields } => {
                    let same = page.origin() == origin;
                    if (!same && matches!(kind, Request::SameOrigin { .. }))
                        || (page.scheme() == "https" && current.scheme() != "https")
                    {
                        return Err(NetworkError::Request("Blocked by origin policy".into()));
                    }
                    if shields && self.blocked(current.host_str().unwrap_or("")) {
                        return Err(NetworkError::Request("Blocked by Arete Shields".into()));
                    }
                    (same, Some(page.origin().ascii_serialization()))
                }
            };
            let (cookie, cache_key) = {
                let mut mem = self.memory.lock().unwrap();
                if mem.generation != generation {
                    return Err(NetworkError::Cancelled);
                }
                let cookie = mem
                    .cookies
                    .get(&key)
                    .filter(|_| first_party)
                    .and_then(|(jar, _)| jar.cookies(&current));
                let cache_key = partition.filter(|_| {
                    cookie.is_none() && form.is_none() && matches!(kind, Request::Resource { .. })
                });
                if let Some(site) = &cache_key
                    && let Some(hit) = mem.cache.lookup(site, &current, Instant::now())
                {
                    #[cfg(feature = "network-debug")]
                    trace.event(format_args!(
                        "cache=hit status={} transport=unused",
                        hit.status
                    ));
                    // Copy bytes outside the shared cookie/cache lock.
                    drop(mem);
                    let mut result = (*hit).clone();
                    result.requested_url = trimmed.to_owned();
                    result.final_url = current.to_string();
                    if options.is_cancelled() {
                        return Err(NetworkError::Cancelled);
                    }
                    return Ok(result);
                }
                (cookie, cache_key)
            };
            let mut req = if let Some(body) = post {
                client
                    .post(current.clone())
                    .header("Content-Type", "application/x-www-form-urlencoded")
                    .header("Origin", &key)
                    .body(body.to_owned())
            } else {
                client.get(current.clone())
            };
            if let Some(value) = cookie {
                req = req.header(COOKIE, value);
            }
            let remaining = options
                .timeout
                .checked_sub(start.elapsed())
                .ok_or_else(|| NetworkError::Timeout("Request deadline reached".into()))?;
            #[cfg(feature = "network-debug")]
            let req = req.header(reqwest::header::ACCEPT_ENCODING, "gzip,deflate,br");
            let response = req
                .timeout(remaining)
                .header(
                    ACCEPT,
                    if matches!(kind, Request::Document) {
                        ACCEPT_VALUE
                    } else {
                        "*/*"
                    },
                )
                .send()
                .map_err(classify_reqwest_error)
                .inspect_err(|_error| {
                    #[cfg(feature = "network-debug")]
                    trace.event(format_args!(
                        "transport={}",
                        match _error {
                            NetworkError::Tls(_) => "tls_failed",
                            NetworkError::Dns(_) => "dns_failed",
                            NetworkError::Connect(_) => "tcp_failed",
                            NetworkError::Timeout(_) => "timeout",
                            _ => "unknown",
                        }
                    ));
                })?;
            #[cfg(feature = "network-debug")]
            trace.response(&response);
            if options.is_cancelled() {
                return Err(NetworkError::Cancelled);
            }
            if first_party && response.headers().contains_key(SET_COOKIE) {
                let mut mem = self.memory.lock().unwrap();
                if mem.generation != generation {
                    return Err(NetworkError::Cancelled);
                }
                if mem.cookies.len() < 256 || mem.cookies.contains_key(&key) {
                    let (jar, count) = mem.cookies.entry(key).or_default();
                    for header in response.headers().get_all(SET_COOKIE) {
                        if *count >= 512 || header.len() > 4096 {
                            continue;
                        }
                        if let Ok(value) = header.to_str() {
                            jar.add_cookie_str(value, &current);
                            *count += 1;
                        }
                    }
                }
            }
            if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                break (response, cache_key);
            }
            let Some(location) = response
                .headers()
                .get(LOCATION)
                .and_then(|s| s.to_str().ok())
            else {
                break (response, None);
            };

            redirects += 1;
            if redirects > MAX_REDIRECTS {
                return Err(NetworkError::TooManyRedirects(format!(
                    "stopped after {MAX_REDIRECTS} redirects"
                )));
            }
            let mut next = current
                .join(location)
                .map_err(|e| NetworkError::InvalidUrl(e.to_string()))?;
            // Preserve fragments across redirects unless Location explicitly
            // supplies a new fragment, including an empty '#'.
            if next.fragment().is_none() {
                next.set_fragment(current.fragment());
            }
            if matches!(response.status().as_u16(), 301..=303) {
                post = None;
            }
            if (current.scheme() == "https" && next.scheme() != "https")
                || (post.is_some() && next.origin() != origin)
            {
                return Err(NetworkError::Request("Unsafe redirect blocked".into()));
            }
            #[cfg(feature = "network-debug")]
            {
                trace.event(format_args!(
                    "redirect cross_origin={} target_scheme={}",
                    current.origin() != next.origin(),
                    next.scheme()
                ));
            }
            current = next;
        };
        if options.is_cancelled() {
            return Err(NetworkError::Cancelled);
        }

        let final_url = current.to_string();
        let status = response.status().as_u16();
        #[cfg(feature = "network-debug")]
        let (fields, response) = diagnostic::decode(response);
        #[cfg(not(feature = "network-debug"))]
        let fields = response.headers();
        let field_count = fields.len();
        let headers: Vec<(String, String)> = fields
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|v| (name.as_str().to_ascii_lowercase(), v.to_string()))
            })
            .collect();

        let limit = MAX_BODY_BYTES as u64;
        let body = read_body_limited(response.take(limit + 1), limit, options.cancel.as_deref())?;

        let result = FetchResponse {
            requested_url: trimmed.to_string(),
            final_url,
            status,
            headers,
            body,
        };
        // Never cache a response whose policy headers we could not decode.
        if result.headers.len() == field_count
            && let Some(site) = cache_key
            && let Some(ttl) = cache::lifetime(&result)
        {
            let cached = Arc::new(result.clone());
            let mut mem = self.memory.lock().unwrap();
            if mem.generation == generation {
                mem.cache
                    .store(site, &current, cached, start + ttl, Instant::now());
            }
        }
        if options.is_cancelled() {
            return Err(NetworkError::Cancelled);
        }
        Ok(result)
    }
}

/// Read a response body in bounded chunks, checking the cancellation flag
/// between reads and enforcing the in-memory size limit.
fn read_body_limited(
    mut reader: impl Read,
    limit: u64,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<u8>, NetworkError> {
    let mut body = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(NetworkError::Cancelled);
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| NetworkError::Body(e.to_string()))?;
        if n == 0 {
            return Ok(body);
        }
        if body.len() as u64 + n as u64 > limit {
            return Err(NetworkError::TooLarge(format!(
                "response body is larger than {} MiB",
                MAX_BODY_BYTES / (1024 * 1024)
            )));
        }
        body.extend_from_slice(&buf[..n]);
    }
}

/// Validate that `url` is an absolute http(s) URL with a host.
pub fn validate_url(url: &str) -> Result<(), NetworkError> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(NetworkError::InvalidUrl("empty address".to_string()));
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(NetworkError::InvalidUrl(
            "address contains whitespace or control characters".to_string(),
        ));
    }
    let rest = if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "http://") {
        rest
    } else if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "https://") {
        rest
    } else if let Some(idx) = trimmed.find("://") {
        let scheme = trimmed[..idx].to_ascii_lowercase();
        if scheme.is_empty()
            || !scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            || !scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            return Err(NetworkError::InvalidUrl(
                "address is not a valid URL".to_string(),
            ));
        }
        return Err(NetworkError::UnsupportedScheme(scheme));
    } else {
        return Err(NetworkError::InvalidUrl(
            "address must start with http:// or https://".to_string(),
        ));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or(authority);
    if host.is_empty() || host == ":" {
        return Err(NetworkError::InvalidUrl("address has no host".to_string()));
    }
    let parsed = Url::parse(trimmed).map_err(|e| NetworkError::InvalidUrl(e.to_string()))?;
    if !parsed.username().is_empty() || parsed.password().is_some() || !parsed.has_host() {
        return Err(NetworkError::InvalidUrl(
            "Use an address without embedded credentials".into(),
        ));
    }
    Ok(())
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.get(..prefix.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn classify_reqwest_error(err: reqwest::Error) -> NetworkError {
    let message = error_chain(&err);
    if err.is_timeout() {
        return NetworkError::Timeout(message);
    }
    if err.is_redirect() {
        return NetworkError::TooManyRedirects(format!("stopped after {MAX_REDIRECTS} redirects"));
    }
    if err.is_builder() {
        return NetworkError::InvalidUrl(message);
    }
    if err.is_connect() {
        return classify_connect_text(&message);
    }
    if err.is_body() || err.is_decode() {
        return NetworkError::Body(message);
    }
    NetworkError::Request(message)
}

fn error_chain(err: &(dyn std::error::Error + 'static)) -> String {
    let mut parts = vec![err.to_string()];
    let mut source = err.source();
    while let Some(inner) = source {
        let text = inner.to_string();
        if !text.is_empty() && !parts.iter().any(|p| p == &text) {
            parts.push(text);
        }
        source = inner.source();
    }
    parts.join(": ")
}

fn classify_connect_text(message: &str) -> NetworkError {
    let lower = message.to_ascii_lowercase();
    let dns_markers = [
        "dns error",
        "failed to lookup address",
        "name or service not known",
        "no such host",
        "nodename nor servname",
        "temporary failure in name resolution",
        "getaddrinfo",
    ];
    if dns_markers.iter().any(|m| lower.contains(m)) {
        return NetworkError::Dns(message.to_string());
    }
    let tls_markers = [
        "certificate",
        "tls",
        "ssl",
        "handshake",
        "schannel",
        "secure channel",
        "unknown ca",
        "hostname mismatch",
    ];
    if tls_markers.iter().any(|m| lower.contains(m)) {
        return NetworkError::Tls(message.to_string());
    }
    NetworkError::Connect(message.to_string())
}

// ---------------------------------------------------------------------------
// Character decoding
// ---------------------------------------------------------------------------

/// Decode arbitrary response bytes to text.
pub fn decode_text(body: &[u8], content_type: Option<&str>) -> String {
    if body.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&body[3..]).into_owned();
    }
    if body.starts_with(&[0xFF, 0xFE]) {
        let (text, _, _) = encoding_rs::UTF_16LE.decode(&body[2..]);
        return text.into_owned();
    }
    if body.starts_with(&[0xFE, 0xFF]) {
        let (text, _, _) = encoding_rs::UTF_16BE.decode(&body[2..]);
        return text.into_owned();
    }
    let label = content_type
        .and_then(charset_from_content_type)
        .or_else(|| sniff_meta_charset(body));
    if let Some(label) = label
        && let Some(encoding) = encoding_rs::Encoding::for_label(label.as_bytes())
    {
        if encoding == encoding_rs::UTF_8 {
            return String::from_utf8_lossy(body).into_owned();
        }
        let (text, _, _) = encoding.decode(body);
        return text.into_owned();
    }
    match std::str::from_utf8(body) {
        Ok(text) => text.to_string(),
        Err(_) => {
            let (text, _, _) = encoding_rs::WINDOWS_1252.decode(body);
            text.into_owned()
        }
    }
}

fn charset_from_content_type(content_type: &str) -> Option<String> {
    let lower = content_type.to_ascii_lowercase();
    let idx = lower.find("charset")?;
    let rest = content_type[idx + "charset".len()..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let rest = rest
        .strip_prefix('"')
        .or_else(|| rest.strip_prefix('\''))
        .unwrap_or(rest);
    let end = rest
        .find(|c: char| c == ';' || c.is_whitespace() || c == '"' || c == '\'')
        .unwrap_or(rest.len());
    let label = rest[..end].trim();
    if label.is_empty() {
        None
    } else {
        Some(label.to_string())
    }
}

fn sniff_meta_charset(body: &[u8]) -> Option<String> {
    let head_len = body.len().min(META_SNIFF_BYTES);
    let head = String::from_utf8_lossy(&body[..head_len]).to_ascii_lowercase();
    let idx = head.find("charset")?;
    let before = &head[..idx];
    let meta_pos = before.rfind("<meta")?;
    if before[meta_pos..].contains('>') {
        return None;
    }
    let after = head[idx + "charset".len()..].trim_start();
    let after = after.strip_prefix('=')?.trim_start();
    let after = after
        .strip_prefix('"')
        .or_else(|| after.strip_prefix('\''))
        .unwrap_or(after);
    let end = after
        .find(|c: char| {
            c == '"' || c == '\'' || c == ';' || c == '>' || c == '/' || c.is_whitespace()
        })
        .unwrap_or(after.len());
    let label = after[..end].trim();
    if label.is_empty()
        || !label
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    Some(label.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::{self, JoinHandle};

    fn read_request(stream: &mut TcpStream) -> String {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut buf = Vec::new();
        let mut tmp = [0u8; 512];
        loop {
            match stream.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&tmp[..n]);
                    if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    }

    fn write_response(stream: &mut TcpStream, status: &str, headers: &[&str], body: &[u8]) {
        let mut head = format!("HTTP/1.1 {status}\r\n");
        for h in headers {
            head.push_str(h);
            head.push_str("\r\n");
        }
        head.push_str(&format!(
            "Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        ));
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(body);
        let _ = stream.flush();
        // Windows can turn a close with unread input into a reset; half-close
        // and drain until the client closes so loopback responses stay intact.
        let _ = stream.shutdown(std::net::Shutdown::Write);
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let mut sink = [0u8; 128];
        while let Ok(n) = stream.read(&mut sink) {
            if n == 0 {
                break;
            }
        }
    }

    fn serve_once(
        handler: impl FnOnce(&str, &mut TcpStream) + Send + 'static,
    ) -> (std::net::SocketAddr, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test listener");
        let addr = listener.local_addr().expect("listener address");
        let handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let request = read_request(&mut stream);
                handler(&request, &mut stream);
            }
        });
        (addr, handle)
    }

    fn fast_options() -> FetchOptions {
        FetchOptions {
            timeout: Duration::from_secs(5),
            cancel: None,
        }
    }

    #[cfg(feature = "network-debug")]
    #[test]
    fn trace_redirect_gzip_and_redaction() {
        // Capture only this test's stderr, never other requests running in parallel.
        const CHILD: &str = "ARETE_TRACE_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::trace_redirect_gzip_and_redaction",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .env("NO_PROXY", "localhost,127.0.0.1")
                .env("no_proxy", "localhost,127.0.0.1")
                .output()
                .unwrap();
            let log = String::from_utf8(out.stderr).unwrap();
            assert!(out.status.success());
            assert!(!log.contains("SECRET"));
            for item in [
                "request=",
                "hop=0",
                "dns=[",
                "tcp=connected",
                "tls=n/a",
                "alpn=n/a",
                "status=302",
                "redirect cross_origin=",
                "hop=1",
                "status=200",
                "content-encoding=gzip",
                "elapsed_ms=",
                "body_bytes=5",
            ] {
                assert!(log.contains(item), "missing {item}");
            }
            return;
        }
        let (dst, done) = serve_once(|_, stream| {
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            encoder.write_all(b"hello").unwrap();
            write_response(
                stream,
                "200 OK",
                &[
                    "Content-Encoding: gzip",
                    "Authorization: SECRET-AUTH",
                    "Set-Cookie: key=SECRET-COOKIE",
                ],
                &encoder.finish().unwrap(),
            );
        });
        let (src, redirect) = serve_once(move |_, stream| {
            write_response(
                stream,
                "302 Found",
                &[&format!(
                    "Location: http://localhost:{}/SECRET-PATH",
                    dst.port()
                )],
                b"",
            );
        });
        let r = fetch(
            &format!("http://localhost:{}/?q=SECRET-QUERY", src.port()),
            &fast_options(),
        )
        .unwrap();
        assert_eq!(r.body, b"hello");
        assert!(r.header("content-encoding").is_none());
        assert!(r.header("content-length").is_none());
        redirect.join().unwrap();
        done.join().unwrap();
    }

    #[test]
    fn browser_session_stores_first_party_cookies_and_isolates_other_windows() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            for cookie in [false, true, false, false] {
                let (mut stream, _) = listener.accept().unwrap();
                let request = read_request(&mut stream);
                assert_eq!(
                    request.to_ascii_lowercase().contains("cookie: session=ok"),
                    cookie
                );
                write_response(
                    &mut stream,
                    "200 OK",
                    &["Set-Cookie: session=ok; Path=/; HttpOnly"],
                    b"ok",
                );
            }
        });
        let s = Session::default();
        for _ in 0..2 {
            s.request(&url, &fast_options(), Request::Document, None)
                .unwrap();
        }
        let other = Url::parse("http://localhost/").unwrap();
        s.request(
            &url,
            &fast_options(),
            Request::Resource {
                page: &other,
                shields: true,
            },
            None,
        )
        .unwrap();
        Session::default()
            .request(&url, &fast_options(), Request::Document, None)
            .unwrap();
        server.join().unwrap();
    }

    #[test]
    fn anonymous_asset_uses_cache_and_origin_checks_precede_cache_access() {
        let (addr, server) = serve_once(|_, stream| {
            write_response(
                stream,
                "200 OK",
                &["Cache-Control: public, max-age=600"],
                b"test",
            )
        });
        let url = format!("http://{addr}/asset");
        let s = Session::default();
        let page = Url::parse("http://localhost/").unwrap();
        let resource = Request::Resource {
            page: &page,
            shields: true,
        };
        s.request(&url, &fast_options(), resource, None).unwrap();
        server.join().unwrap();
        assert_eq!(
            s.request(&url, &fast_options(), resource, None)
                .unwrap()
                .body,
            b"test"
        );
        assert!(
            s.request(
                &url,
                &fast_options(),
                Request::SameOrigin {
                    page: &page,
                    shields: true
                },
                None
            )
            .is_err()
        );
        s.set_rules("127.0.0.1");
        assert!(matches!(
            s.request(&url, &fast_options(), resource, None),
            Err(NetworkError::Request(_))
        ));
        assert!(!s.blocked("notdoubleclick.net"));
        assert!(s.blocked("ads.doubleclick.net."));
    }

    #[test]
    fn fragments_share_bytes_but_keep_navigation_identity_and_query_isolation() {
        let (addr, server) = serve_once(|request, s| {
            assert!(request.starts_with("GET /icons?v=1 HTTP/1.1"));
            write_response(s, "200 OK", &["Cache-Control: max-age=600"], b"icons");
        });
        let s = Session::default();
        let page = Url::parse("http://example.org/").unwrap();
        let kind = Request::Resource {
            page: &page,
            shields: true,
        };
        let url = format!("http://{addr}/icons?v=1");
        s.request(&format!("{url}#home"), &fast_options(), kind, None)
            .unwrap();
        server.join().unwrap();
        let other = format!("{url}#next");
        let r = s.request(&other, &fast_options(), kind, None).unwrap();
        assert_eq!(r.requested_url, other);
        assert_eq!(r.final_url, other);
        assert_eq!(r.body, b"icons");
        let query = Url::parse(&format!("http://{addr}/icons?v=2")).unwrap();
        assert!(
            s.memory
                .lock()
                .unwrap()
                .cache
                .lookup("http://example.org", &query, Instant::now())
                .is_none()
        );
    }

    #[test]
    fn redirect_target_reuses_resource_but_retains_requested_url() {
        let (addr, server) = serve_once(|_, s| {
            write_response(s, "200 OK", &["Cache-Control: max-age=3600"], b"hello")
        });
        let page = Url::parse("http://example.org/").unwrap();
        let kind = Request::Resource {
            page: &page,
            shields: true,
        };
        let s = Session::default();
        let asset = format!("http://{addr}/target");
        s.request(&asset, &fast_options(), kind, None).unwrap();
        server.join().unwrap();
        for (suffix, expected) in [("", "#old"), ("#new", "#new"), ("#", "#")] {
            let location = format!("Location: {asset}{suffix}");
            let (redirect, worker) =
                serve_once(move |_, stream| write_response(stream, "302 Found", &[&location], b""));
            let input = format!("http://{redirect}/alias#old");
            let result = s.request(&input, &fast_options(), kind, None).unwrap();
            worker.join().unwrap();
            assert_eq!(result.requested_url, input);
            assert_eq!(result.final_url, format!("{asset}{expected}"));
            assert_eq!(result.body, b"hello");
        }
    }

    #[test]
    fn clearing_session_during_fetch_cannot_restore_cookies() {
        let (ready, started) = std::sync::mpsc::channel();
        let (finish, resume) = std::sync::mpsc::channel();
        let (addr, server) = serve_once(move |_, stream| {
            ready.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(5)).unwrap();
            write_response(stream, "200 OK", &["Set-Cookie: id=abc; Path=/"], b"done");
        });
        let session = Arc::new(Session::default());
        let s = session.clone();
        let fetcher = thread::spawn(move || {
            s.request(
                &format!("http://{addr}/"),
                &fast_options(),
                Request::Document,
                None,
            )
        });
        started.recv_timeout(Duration::from_secs(5)).unwrap();
        session.clear();
        finish.send(()).unwrap();
        assert!(matches!(
            fetcher.join().unwrap(),
            Err(NetworkError::Cancelled)
        ));
        server.join().unwrap();
        assert!(session.memory.lock().unwrap().cookies.is_empty());
    }

    #[test]
    fn validate_url_reports_scheme_and_host_problems() {
        assert!(validate_url("http://example.com/").is_ok());
        assert!(validate_url("HTTPS://example.com/a?b=1#c").is_ok());
        assert!(validate_url("http://localhost:8080/x").is_ok());
        assert!(matches!(validate_url(""), Err(NetworkError::InvalidUrl(_))));
        assert!(matches!(
            validate_url("ftp://example.com/file"),
            Err(NetworkError::UnsupportedScheme(scheme)) if scheme == "ftp"
        ));
        assert!(matches!(
            validate_url("arete://newtab"),
            Err(NetworkError::UnsupportedScheme(scheme)) if scheme == "arete"
        ));
        assert!(matches!(
            validate_url("example.com"),
            Err(NetworkError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_url("https:///path"),
            Err(NetworkError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_url("https://example.com/a b"),
            Err(NetworkError::InvalidUrl(_))
        ));
    }

    #[test]
    fn fetches_local_http_page_with_headers() {
        let (addr, handle) = serve_once(|request, stream| {
            assert!(
                request.starts_with("GET /hello?x=1 HTTP/1.1\r\n"),
                "request line: {request}"
            );
            let lower = request.to_ascii_lowercase();
            assert!(lower.contains("user-agent: arete/"), "request: {request}");
            let body = b"<html><head><title>Test Page</title></head><body>ok</body></html>";
            write_response(
                stream,
                "200 OK",
                &["Content-Type: text/html; charset=utf-8", "X-Arete: yes"],
                body,
            );
        });
        let url = format!("http://{addr}/hello?x=1");
        let response = fetch(&url, &fast_options()).expect("fetch succeeds");
        handle.join().expect("server thread");
        assert_eq!(response.status, 200);
        assert!(response.is_success());
        assert_eq!(response.requested_url, url);
        assert_eq!(response.final_url, url);
        assert_eq!(response.header("x-arete"), Some("yes"));
        assert_eq!(response.content_type(), Some("text/html; charset=utf-8"));
        assert_eq!(response.header("missing"), None);
        assert!(response.text().contains("<title>Test Page</title>"));
        assert!(USER_AGENT.starts_with("Arete/"));
    }

    #[test]
    fn follows_redirects_and_reports_final_url() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test listener");
        let addr = listener.local_addr().expect("listener address");
        let handle = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().expect("accept");
                let request = read_request(&mut stream);
                let path = request
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("");
                if path == "/old" {
                    write_response(&mut stream, "302 Found", &["Location: /new"], b"");
                } else {
                    assert_eq!(path, "/new");
                    write_response(
                        &mut stream,
                        "200 OK",
                        &["Content-Type: text/plain"],
                        b"moved",
                    );
                }
            }
        });
        let url = format!("http://{addr}/old");
        let response = fetch(&url, &fast_options()).expect("fetch succeeds");
        handle.join().expect("server thread");
        assert_eq!(response.status, 200);
        assert_eq!(response.requested_url, url);
        assert!(
            response.final_url.ends_with("/new"),
            "{}",
            response.final_url
        );
        assert_eq!(response.text(), "moved");
    }

    #[test]
    fn http_error_statuses_are_returned_as_responses() {
        let (addr, handle) = serve_once(|_, stream| {
            write_response(
                stream,
                "404 Not Found",
                &["Content-Type: text/plain"],
                b"nope",
            );
        });
        let url = format!("http://{addr}/missing");
        let response = fetch(&url, &fast_options()).expect("HTTP 404 is a valid response");
        handle.join().expect("server thread");
        assert_eq!(response.status, 404);
        assert!(!response.is_success());
        assert_eq!(response.text(), "nope");
    }

    #[test]
    fn redirect_loops_are_stopped() {
        use std::sync::atomic::AtomicUsize;

        // Serve the whole loop over one keep-alive connection so the test
        // exercises the redirect limit rather than connection-teardown races.
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test listener");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let addr = listener.local_addr().expect("listener address");
        let hops = Arc::new(AtomicUsize::new(0));
        let hops_srv = hops.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = stop.clone();
        let handle = thread::spawn(move || {
            let mut conn: Option<TcpStream> = None;
            let mut pending = Vec::new();
            let mut tmp = [0u8; 512];
            while !stop_srv.load(Ordering::Relaxed) {
                if conn.is_none() {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            stream.set_nonblocking(true).expect("nonblocking stream");
                            conn = Some(stream);
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                            continue;
                        }
                        Err(_) => break,
                    }
                }
                let Some(stream) = conn.as_mut() else {
                    continue;
                };
                match stream.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        pending.extend_from_slice(&tmp[..n]);
                        while let Some(pos) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
                            pending.drain(..pos + 4);
                            hops_srv.fetch_add(1, Ordering::SeqCst);
                            let response = b"HTTP/1.1 302 Found\r\nLocation: /loop\r\nContent-Length: 0\r\nConnection: keep-alive\r\n\r\n";
                            let mut offset = 0;
                            while offset < response.len() {
                                match stream.write(&response[offset..]) {
                                    Ok(written) => offset += written,
                                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                                        thread::sleep(Duration::from_millis(1));
                                    }
                                    Err(_) => return,
                                }
                            }
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        let url = format!("http://{addr}/loop");
        let result = fetch(&url, &fast_options());
        stop.store(true, Ordering::Relaxed);
        handle.join().expect("server thread");
        match result {
            Err(NetworkError::TooManyRedirects(_)) => {}
            other => panic!(
                "expected TooManyRedirects after {} hops, got {other:?}",
                hops.load(Ordering::SeqCst)
            ),
        }
        assert_eq!(hops.load(Ordering::SeqCst), MAX_REDIRECTS + 1);
    }

    #[test]
    fn slow_servers_hit_the_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test listener");
        let addr = listener.local_addr().expect("listener address");
        let handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = read_request(&mut stream);
                thread::sleep(Duration::from_millis(400));
            }
        });
        let url = format!("http://{addr}/slow");
        let options = FetchOptions {
            timeout: Duration::from_millis(120),
            cancel: None,
        };
        let result = fetch(&url, &options);
        handle.join().expect("server thread");
        match result {
            Err(NetworkError::Timeout(_)) => {}
            other => panic!("expected Timeout, got {other:?}"),
        }
    }

    #[test]
    fn refused_connections_are_reported_as_connect_errors() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test listener");
        let addr = listener.local_addr().expect("listener address");
        drop(listener);
        let url = format!("http://{addr}/nobody-home");
        match fetch(&url, &fast_options()) {
            Err(NetworkError::Connect(_)) => {}
            other => panic!("expected Connect, got {other:?}"),
        }
    }

    #[test]
    fn connect_error_classification() {
        assert!(matches!(
            classify_connect_text("dns error: failed to lookup address information"),
            NetworkError::Dns(_)
        ));
        assert!(matches!(
            classify_connect_text("invalid peer certificate: UnknownIssuer"),
            NetworkError::Tls(_)
        ));
        assert!(matches!(
            classify_connect_text("tcp connect error: connection refused"),
            NetworkError::Connect(_)
        ));
        assert_eq!(
            NetworkError::Timeout(String::new()).title(),
            "Connection timed out"
        );
        assert!(!NetworkError::Dns(String::new()).explanation().is_empty());
    }

    #[test]
    fn decodes_utf8_by_default_and_strips_bom() {
        assert_eq!(decode_text("café".as_bytes(), None), "café");
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice("hello".as_bytes());
        assert_eq!(decode_text(&bom, None), "hello");
        assert_eq!(decode_text(&[0xFF, 0xFE, b'H', 0, b'i', 0], None), "Hi");
        assert_eq!(decode_text(&[0xFE, 0xFF, 0, b'H', 0, b'i'], None), "Hi");
    }

    #[test]
    fn decodes_declared_legacy_charsets() {
        assert_eq!(
            decode_text(
                &[b'c', b'a', b'f', 0xE9],
                Some("text/html; charset=windows-1252")
            ),
            "café"
        );
        assert_eq!(
            decode_text(
                &[b'c', b'a', b'f', 0xE9],
                Some("text/html; charset=\"iso-8859-1\"")
            ),
            "café"
        );
        // Without a declaration, invalid UTF-8 falls back to windows-1252.
        assert_eq!(decode_text(&[0x80], None), "€");
        let _ = encoding_rs::UTF_8;
    }

    #[test]
    fn sniffs_meta_charset_from_html_head() {
        let body = b"<!doctype html><html><head><meta charset=\"windows-1252\"></head><body>caf\xE9</body></html>";
        assert_eq!(
            decode_text(body, Some("text/html")),
            "<!doctype html><html><head><meta charset=\"windows-1252\"></head><body>café</body></html>"
        );
        let http_equiv = b"<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=windows-1252\"></head><body>caf\xE9</body></html>";
        assert!(decode_text(http_equiv, None).contains("café"));
        // A charset token outside a <meta> tag is ignored.
        let plain = "<p>charset=utf-16 and café</p>".as_bytes();
        assert_eq!(
            decode_text(plain, Some("text/html")),
            "<p>charset=utf-16 and café</p>"
        );
    }

    #[test]
    fn cancellation_before_fetch_does_not_start_a_request() {
        let cancel = Arc::new(AtomicBool::new(true));
        let options = FetchOptions {
            timeout: Duration::from_secs(5),
            cancel: Some(cancel),
        };
        match fetch("http://127.0.0.1:9/never", &options) {
            Err(NetworkError::Cancelled) => {}
            other => panic!("expected Cancelled, got {other:?}"),
        }
    }

    struct CancelAfterFirstChunk {
        cancel: Arc<AtomicBool>,
        reads: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Read for CancelAfterFirstChunk {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = 4.min(buf.len());
            buf[..n].fill(b'x');
            self.reads.fetch_add(1, Ordering::SeqCst);
            self.cancel.store(true, Ordering::SeqCst);
            Ok(n)
        }
    }

    #[test]
    fn body_reader_checks_cancellation_between_chunks() {
        let cancel = Arc::new(AtomicBool::new(false));
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let reader = CancelAfterFirstChunk {
            cancel: cancel.clone(),
            reads: reads.clone(),
        };
        let result = read_body_limited(reader, 1024, Some(&cancel));
        assert!(matches!(result, Err(NetworkError::Cancelled)));
        assert_eq!(
            reads.load(Ordering::SeqCst),
            1,
            "must stop before reading another chunk"
        );
    }

    #[test]
    fn body_reader_still_enforces_the_size_limit() {
        let result = read_body_limited(std::io::repeat(b'x').take(100), 50, None);
        assert!(matches!(result, Err(NetworkError::TooLarge(_))));
    }
}
