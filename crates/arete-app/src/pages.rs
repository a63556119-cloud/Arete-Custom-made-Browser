//! Internal Arete pages and honest error pages. Every page is an HTML document
//! rendered by Arete's own parser, CSS cascade, layout engine and renderer —
//! no web view. The new tab itself is native chrome over a transparent blank
//! document; About and settings live on ordinary arete:// pages.

use arete_network::NetworkError;

use crate::browser::query_param;

pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

pub fn page_for_url(url: &str) -> String {
    let trimmed = url.trim();
    if is_http_url(trimmed) {
        // Network URLs are normally intercepted by the browser and fetched on
        // a worker thread; this placeholder is only used if a caller asks for
        // a page directly without going through that pipeline.
        return loading_page(trimmed);
    }
    let base = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    match base {
        "arete://newtab" | "arete://newtab/" => newtab_page(),
        "arete://welcome" | "arete://welcome/" | "arete://engine" | "arete://engine/" => {
            welcome_page()
        }
        "arete://search" | "arete://search/" => {
            let q = query_param(trimmed, "q").unwrap_or_default();
            search_page(&q)
        }
        _ => {
            if base.starts_with("arete://") {
                unknown_internal_page(trimmed)
            } else {
                unsupported_address_page(trimmed)
            }
        }
    }
}

pub fn is_http_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

const COMMON_CSS: &str = r#"
html, body { background-color: #100906; margin: 0; padding: 0; }
body { color: #FBEBD3; font-family: Inter; font-size: 16px; line-height: 1.55; }
.wrap { padding: 56px 48px; max-width: 740px; margin: 0 auto; }
.eyebrow { color: #9C7554; font-size: 12px; font-weight: 600; margin: 0 0 14px 0; }
h1 { color: #FBEBD3; font-family: Bodoni Moda; font-size: 44px; line-height: 1.2; margin: 0 0 26px 0; }
.lede { color: #E7D5BB; font-size: 17px; margin: 0 0 30px 0; max-width: 660px; }
h2 { color: #FBEBD3; font-size: 20px; font-weight: 600; margin: 30px 0 10px 0; }
p { color: #E7D5BB; font-size: 14px; line-height: 1.65; margin: 0 0 12px 0; max-width: 680px; }
.code { display: block; width: 660px; padding: 14px 16px; background-color: #1A0E08; border: 1px solid #493224; border-radius: 10px; color: #FBEBD3; font-family: monospace; font-size: 13px; line-height: 1.6; margin: 0 0 16px 0; white-space: pre; }
.link, .entry { display: block; max-width: 680px; padding: 15px 18px; margin: 0 0 10px 0; background-color: #1A0E08; border: 1px solid #493224; border-radius: 10px; color: #FBEBD3; font-size: 15px; text-decoration: none; }
.entry { display: flex; align-items: center; gap: 20px; }
.entry-link { flex: 1; color: #FBEBD3; text-decoration: none; }
small { color: #B8A58C; font-size: 13px; }
.remove { width: 70px; color: #D8AD84; font-size: 14px; }
audio,video { display:block; width:220px; background:#493224; padding:14px; border-radius:10px; }
.note { color: #B8A58C; font-size: 12px; line-height: 1.6; margin: 26px 0 0 0; max-width: 680px; }
.danger { color: #E08A6A; }
#err-page { padding: 36px 0; }
.kv { color: #B8A58C; font-size: 13px; margin: 0 0 6px 0; max-width: 720px; }
.kv-label { color: #9C7554; font-weight: 600; }
"#;

pub fn shell(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html><head><title>{}</title><style>{}</style></head><body><div class=\"wrap\">{}</div></body></html>",
        escape_html(title),
        COMMON_CSS,
        body
    )
}

/// The new tab is native browser chrome painted over the wallpaper. Its
/// document stays transparent and empty so the engine has a real page to
/// manage without duplicating any landing content in HTML.
pub fn newtab_page() -> String {
    "<!doctype html><html><head><title>New Tab</title><style>html, body { background-color: transparent; margin: 0; padding: 0; }</style></head><body></body></html>".to_string()
}

fn welcome_page() -> String {
    let body = r#"
<p class="eyebrow">ABOUT ARETE · FOUNDER EDITION</p>
<h1>Welcome to Arete</h1>
<p class="lede">An independent Windows browser. Personalize your Espresso home page in Settings.</p>
<a class="link" href="arete://settings">Settings and privacy</a>
<h2>Keyboard shortcuts</h2>
<p>Ctrl+T new tab · Ctrl+W close tab · Ctrl+Shift+T reopen closed tab · Ctrl+L focus address bar · Ctrl+F find in page or focus new-tab search · Enter next match · Shift+Enter previous match · Ctrl+B toggle the tab rail · Ctrl+R or F5 reload · Alt+Left and Alt+Right history · Ctrl+Tab cycle tabs · Ctrl+1 to Ctrl+9 select tabs · Escape stops a load or dismisses an open panel.</p>
<p>Ctrl+D bookmark · Ctrl+H history · Ctrl+J downloads · Ctrl+S save · Ctrl+Shift+N private window · Right-click a tab for more options.</p>
<a class="link" href="arete://bookmarks">Bookmarks</a>
<a class="link" href="arete://newtab">Back to New Tab</a>
"#;
    shell("Welcome", body)
}

fn host_of(url: &str) -> String {
    let trimmed = url.trim();
    let after_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(after_scheme);
    let host = authority.rsplit('@').next().unwrap_or(authority);
    if host.is_empty() {
        trimmed.to_string()
    } else {
        host.to_string()
    }
}

pub fn loading_page(url: &str) -> String {
    let safe = escape_html(url);
    let host = escape_html(&host_of(url));
    let body = format!(
        r#"
<div id="err-page">
<p class="eyebrow">CONNECTING</p>
<h1>Loading {host}</h1>
<p class="kv">{safe}</p>
</div>
"#
    );
    shell("Loading", &body)
}

pub fn status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Unknown Status",
    }
}

pub fn http_error_page(url: &str, status: u16) -> String {
    let safe = escape_html(url);
    let reason = status_reason(status);
    let title = format!("HTTP {status}");
    let body = format!(
        r#"
<div id="err-page">
<p class="eyebrow danger">HTTP ERROR</p>
<h1>{status} {reason}</h1>
<p class="lede">The server could not serve this address.</p>
<p class="kv">{safe}</p>
<a class="link" href="{safe}">Try again</a>
<a class="link" href="arete://newtab">Back to New Tab</a>
</div>
"#
    );
    shell(&title, &body)
}

pub fn network_error_page(url: &str, error: &NetworkError) -> String {
    let safe_url = escape_html(url);
    let safe_detail = escape_html(error.detail());
    let title = error.title();
    let explanation = error.explanation();
    let body = format!(
        r#"
<div id="err-page">
<p class="eyebrow danger">NETWORK ERROR</p>
<h1>{title}</h1>
<p class="lede">{explanation}</p>
<p class="kv"><span class="kv-label">ADDRESS:</span> {safe_url}</p>
<p class="kv"><span class="kv-label">DETAIL:</span> {safe_detail}</p>
<a class="link" href="{safe_url}">Try again</a>
<a class="link" href="arete://newtab">Back to New Tab</a>
</div>
"#
    );
    shell(title, &body)
}

/// Honest page shown after the user stops a document load. It replaces the
/// loading placeholder; the tab keeps the requested URL so reload can retry.
pub fn stopped_page(url: &str) -> String {
    let safe_url = escape_html(url);
    let body = format!(
        r#"
<div id="err-page">
<p class="eyebrow">LOAD STOPPED</p>
<h1>Load stopped</h1>
<p class="kv"><span class="kv-label">ADDRESS:</span> {safe_url}</p>
<a class="link" href="{safe_url}">Try again</a>
<a class="link" href="arete://newtab">Back to New Tab</a>
</div>
"#
    );
    shell("Load stopped", &body)
}

/// Whether a response `Content-Type` should be parsed as an HTML document.
/// A missing header is treated as HTML (browser-style sniffing); any explicit
/// non-HTML media type is not guessed at.
pub fn is_html_content_type(content_type: Option<&str>) -> bool {
    let Some(value) = content_type else {
        return true;
    };
    let media = value
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    media.is_empty() || media == "text/html" || media == "application/xhtml+xml"
}

/// Whether a response `Content-Type` should be parsed as a CSS stylesheet.
/// Missing headers and `text/css` are accepted; other types are not guessed at.
pub fn is_css_content_type(content_type: Option<&str>) -> bool {
    let Some(value) = content_type else {
        return true;
    };
    let media = value
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    media.is_empty() || media == "text/css"
}

pub fn download_page(url: &str, size: usize) -> String {
    shell(
        "Download",
        &format!(
            "<h1>Save this file?</h1><p>{}</p><p>{size} bytes</p><a class=\"link\" href=\"action:save\">Save to Downloads</a>",
            escape_html(url)
        ),
    )
}

pub fn unsupported_content_page(url: &str, content_type: Option<&str>) -> String {
    let safe_url = escape_html(url);
    let shown_type = content_type
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown");
    let safe_type = escape_html(shown_type);
    let body = format!(
        r#"
<div id="err-page">
<p class="eyebrow">UNSUPPORTED CONTENT</p>
<h1>Arete cannot display this content type</h1>
<a class="link" href="action:save">Save to Downloads</a>
<p class="kv"><span class="kv-label">ADDRESS:</span> {safe_url}</p>
<p class="kv"><span class="kv-label">CONTENT-TYPE:</span> {safe_type}</p>
<a class="link" href="arete://newtab">Back to New Tab</a>
</div>
"#
    );
    shell("Unsupported content type", &body)
}

fn unsupported_address_page(url: &str) -> String {
    let safe = escape_html(url);
    let body = format!(
        r#"
<p class="eyebrow danger">UNSUPPORTED ADDRESS</p>
<h1>Arete cannot open this address</h1>
<p class="lede">This build understands arete:// internal pages and http/https addresses. Other schemes and file paths are not supported yet.</p>
<pre class="code">{safe}</pre>
<a class="link" href="arete://newtab">Back to New Tab</a>
"#
    );
    shell("Unsupported address", &body)
}

fn unknown_internal_page(url: &str) -> String {
    let safe = escape_html(url);
    let body = format!(
        r#"
<p class="eyebrow danger">UNKNOWN INTERNAL PAGE</p>
<h1>That arete:// page does not exist</h1>
<p class="lede">The address looks like an internal Arete page, but no such page is registered in this build.</p>
<pre class="code">{safe}</pre>
<a class="link" href="arete://newtab">Back to New Tab</a>
"#
    );
    shell("Unknown internal page", &body)
}

fn search_page(query: &str) -> String {
    let q = escape_html(query.trim());
    let shown = if q.is_empty() {
        "(empty query)".to_string()
    } else {
        q
    };
    let body = format!(
        r#"
<h1>Search</h1>
<a class="link" href="https://html.duckduckgo.com/html/?q={}">Search DuckDuckGo for {shown}</a>
<a class="link" href="arete://newtab">Back to New Tab</a>
"#,
        crate::browser::percent_encode(query)
    );
    shell("Search", &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_html_handles_markup() {
        assert_eq!(
            escape_html("<a href=\"x\">&'</a>"),
            "&lt;a href=&quot;x&quot;&gt;&amp;&#39;&lt;/a&gt;"
        );
    }

    #[test]
    fn internal_pages_parse_with_expected_titles() {
        for (url, title) in [
            ("arete://newtab", "New Tab"),
            ("arete://welcome", "Welcome"),
            ("arete://engine", "Welcome"),
            ("https://example.com/", "Loading"),
            ("ftp://example.com/file", "Unsupported address"),
            ("arete://nope", "Unknown internal page"),
            ("arete://search?q=hello", "Search"),
        ] {
            let html = page_for_url(url);
            let doc = arete_html::parse(&html);
            assert_eq!(doc.title().as_deref(), Some(title), "url {url}");
        }
    }

    #[test]
    fn newtab_document_is_transparent_and_blank() {
        let html = page_for_url("arete://newtab");
        assert!(html.contains("background-color: transparent"));
        let doc = arete_html::parse(&html);
        assert_eq!(doc.title().as_deref(), Some("New Tab"));
        assert!(html.contains("<body></body>"));
        assert!(!html.contains("Founder Edition"));
        assert!(!html.contains("slideshow"));
    }

    #[test]
    fn about_page_links_to_settings_and_shortcuts() {
        let welcome = page_for_url("arete://welcome");
        let doc = arete_html::parse(&welcome);
        let text = doc.text_content(doc.root());
        assert!(text.contains("Welcome to Arete"));
        assert!(welcome.contains("ABOUT ARETE"));
        assert!(welcome.contains("Espresso"));
        assert!(welcome.contains("arete://settings"));
        assert!(!welcome.contains("slideshow"));
        assert!(!welcome.contains("LANDING"));
        assert!(!welcome.contains("glass"));

        assert_eq!(page_for_url("arete://engine"), welcome);
    }

    #[test]
    fn loading_page_escapes_url() {
        let html = page_for_url("https://example.com/?a=<script>&b=1");
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("Loading example.com"));
    }

    #[test]
    fn search_page_shows_query() {
        let html = page_for_url("arete://search?q=rust%20browser");
        assert!(html.contains("rust browser"), "html: {html}");
    }

    #[test]
    fn http_error_page_reports_status_and_escapes_url() {
        let html = http_error_page("https://example.com/?a=<x>", 404);
        let doc = arete_html::parse(&html);
        assert_eq!(doc.title().as_deref(), Some("HTTP 404"));
        assert!(html.contains("404 Not Found"));
        assert!(html.contains("&lt;x&gt;"));
        assert!(!html.contains("<x>"));
        assert_eq!(status_reason(503), "Service Unavailable");
        assert_eq!(status_reason(599), "Unknown Status");
    }

    #[test]
    fn network_error_page_reports_taxonomy_and_escapes_detail() {
        let err = NetworkError::Timeout("timed out after <15s>".to_string());
        let html = network_error_page("https://example.com/", &err);
        let doc = arete_html::parse(&html);
        assert_eq!(doc.title().as_deref(), Some("Connection timed out"));
        assert!(html.contains("The server did not respond in time."));
        assert!(html.contains("timed out after &lt;15s&gt;"));
        assert!(!html.contains("<15s>"));

        let dns = NetworkError::Dns("no such host".to_string());
        let html = network_error_page("https://missing.invalid/", &dns);
        let doc = arete_html::parse(&html);
        assert_eq!(doc.title().as_deref(), Some("Server not found"));
    }

    #[test]
    fn html_content_type_detection() {
        assert!(is_html_content_type(None));
        assert!(is_html_content_type(Some("text/html")));
        assert!(is_html_content_type(Some("TEXT/HTML; charset=utf-8")));
        assert!(is_html_content_type(Some("application/xhtml+xml")));
        assert!(!is_html_content_type(Some("application/pdf")));
        assert!(!is_html_content_type(Some("text/plain")));
        assert!(!is_html_content_type(Some("image/png")));
    }

    #[test]
    fn css_content_type_detection() {
        assert!(is_css_content_type(None));
        assert!(is_css_content_type(Some("text/css")));
        assert!(is_css_content_type(Some("TEXT/CSS; charset=utf-8")));
        assert!(is_css_content_type(Some("")));
        assert!(!is_css_content_type(Some("text/html")));
        assert!(!is_css_content_type(Some("text/plain")));
    }

    #[test]
    fn unsupported_content_page_reports_type_and_escapes() {
        let html = unsupported_content_page(
            "https://example.com/file?x=<y>",
            Some("application/pdf; name=<evil>"),
        );
        let doc = arete_html::parse(&html);
        assert_eq!(doc.title().as_deref(), Some("Unsupported content type"));
        assert!(html.contains("Arete cannot display this content type"));
        assert!(html.contains("application/pdf; name=&lt;evil&gt;"));
        assert!(!html.contains("<evil>"));
        assert!(!html.contains("<y>"));
        let html = unsupported_content_page("https://example.com/", None);
        assert!(html.contains("unknown"));
    }

    #[test]
    fn error_pages_stay_opaque() {
        let error = http_error_page("https://example.com/", 404);
        assert!(!error.contains("background-color: transparent"));
    }
}
