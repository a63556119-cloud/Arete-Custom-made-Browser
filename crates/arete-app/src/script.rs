//! One time- and memory-limited QuickJS context per permitted document.
//! The worker has no native JS modules. All messages back to the UI are
//! checked against the original navigation and the live DOM arena.
use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use arete_dom::{Document, NodeData, NodeId};
use arete_network::{FetchOptions, FetchResponse, Request, Session, Url};
use rquickjs::{Context, Runtime};
use serde::Deserialize;
use serde_json::{Value, json};
use winit::event_loop::EventLoopProxy;

use crate::{UserEvent, browser::Tab};

pub type Storage = HashMap<String, String>;

pub fn eligible(tab: &Tab) -> bool {
    tab.web.html
        && tab
            .web
            .response
            .as_ref()
            .is_some_and(|response| response.body.len() <= 4 * 1024 * 1024)
        && tab.doc.node_count() <= 15000
}

/// Enforced `script-src` (or fallback `default-src`) source lists, one per
/// policy. Report-only policies are ignored.
fn script_policies(doc: &Document, response: Option<&FetchResponse>) -> Vec<Vec<String>> {
    let mut texts = Vec::new();
    if let Some(response) = response {
        texts.extend(
            response
                .headers
                .iter()
                .filter(|(name, _)| name == "content-security-policy")
                .map(|(_, value)| value.clone()),
        );
    }
    for id in doc.descendants(doc.root()) {
        if doc.element_name(id) == Some("meta")
            && doc
                .attr(id, "http-equiv")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("content-security-policy"))
            && let Some(content) = doc.attr(id, "content")
        {
            texts.push(content.to_string());
        }
    }
    let mut policies = Vec::new();
    for text in texts {
        for policy in text.split(',') {
            let mut script = None;
            let mut default = None;
            for directive in policy.split(';') {
                let mut parts = directive.split_whitespace();
                let Some(name) = parts.next() else { continue };
                // Source keywords are case-insensitive. Base64 and paths are not.
                let values: Vec<String> = parts
                    .map(|v| {
                        let lower = v.to_ascii_lowercase();
                        if v.starts_with('\'') {
                            for prefix in ["'nonce-", "'sha256-", "'sha384-", "'sha512-"] {
                                if lower.starts_with(prefix) {
                                    return format!("{prefix}{}", &v[prefix.len()..]);
                                }
                            }
                            lower
                        } else {
                            v.to_owned()
                        }
                    })
                    .collect();
                match name.to_ascii_lowercase().as_str() {
                    "script-src" | "script-src-elem" => script = Some(values),
                    "default-src" => default = Some(values),
                    _ => {}
                }
            }
            if let Some(list) = script.or(default) {
                policies.push(list);
            }
        }
    }
    policies
}

/// Whether one script element satisfies every enforced policy. Inline code is
/// matched by nonce or `sha256-` hash; external code by `'self'`, `*` or a
/// host source (scheme, host, port and path prefix).
fn script_allowed(
    policies: &[Vec<String>],
    page: &Url,
    nonce: Option<&str>,
    src: Option<&str>,
    code: &str,
) -> bool {
    if policies.is_empty() {
        return true;
    }
    let hash = format!("'sha256-{}'", base64(&sha256(code.as_bytes())));
    let resolved = src.and_then(|s| page.join(s).ok());
    policies.iter().all(|sources| {
        // A nonce or hash source makes 'unsafe-inline' ineffective.
        let nonce_or_hash = sources.iter().any(|s| {
            s.starts_with("'nonce-")
                || s.starts_with("'sha256-")
                || s.starts_with("'sha384-'")
                || s.starts_with("'sha512-'")
        });
        sources.iter().any(|source| match source.as_str() {
            "'none'" => false,
            "'unsafe-inline'" => src.is_none() && !nonce_or_hash,
            "'self'" => resolved
                .as_ref()
                .is_some_and(|url| url.origin() == page.origin()),
            "*" => resolved
                .as_ref()
                .is_some_and(|url| matches!(url.scheme(), "http" | "https")),
            _ if source.starts_with("'nonce-") => {
                nonce.is_some_and(|n| source == &format!("'nonce-{n}'"))
            }
            _ if source.starts_with("'sha") => src.is_none() && hash == *source,
            _ => resolved
                .as_ref()
                .is_some_and(|url| source_matches(url, source)),
        })
    })
}

fn source_matches(url: &Url, source: &str) -> bool {
    let Ok(rule) = Url::parse(source) else {
        return false;
    };
    if !matches!(rule.scheme(), "http" | "https")
        || url.scheme() != rule.scheme()
        || url.port_or_known_default() != rule.port_or_known_default()
    {
        return false;
    }
    let host_matches = match (rule.host_str(), url.host_str()) {
        (Some(rule_host), Some(host)) => match rule_host.strip_prefix("*.") {
            Some(base) => host == base || host.ends_with(&format!(".{base}")),
            None => host == rule_host,
        },
        _ => false,
    };
    host_matches && (rule.path() == "/" || url.path().starts_with(rule.path()))
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - i * 6)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn sha256(data: &[u8]) -> [u8; 32] {
    #[rustfmt::skip]
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for block in message.chunks(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v[7] = v[6];
            v[6] = v[5];
            v[5] = v[4];
            v[4] = v[3].wrapping_add(t1);
            v[3] = v[2];
            v[2] = v[1];
            v[1] = v[0];
            v[0] = t1.wrapping_add(t2);
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[derive(Default, Deserialize)]
pub struct Changes {
    #[serde(default)]
    ops: Vec<(usize, String, String)>,
    title: Option<String>,
    delay: Option<u64>,
    pub storage: Option<Storage>,
    #[serde(default)]
    prevented: bool,
    #[serde(skip)]
    pub submitter: Option<NodeId>,
    #[serde(default)]
    pub requests: Vec<(u32, String)>,
}

impl Changes {
    pub fn apply(self, tab: &mut Tab) {
        let mut styles = false;
        let mut changed = false;
        for (n, key, value) in self.ops.into_iter().take(512) {
            if value.len() > 65536 || tab.web.mutations + value.len() > 8 * 1024 * 1024 {
                continue;
            }
            tab.web.mutations += value.len() + 32;
            if key == "create"
                && n >= 1_000_000
                && tab.web.created.len() < 2048
                && !tab.web.created.contains_key(&n)
                && (matches!(value.as_str(), "text" | "button") || passive_element(&value))
            {
                let id = if value == "text" {
                    tab.doc.create_text("")
                } else {
                    tab.doc.create_element(&value)
                };
                tab.web.created.insert(n, id);
                continue;
            }
            let id = tab.web.created.get(&n).copied().unwrap_or(NodeId(n));
            if id.0 >= tab.doc.node_count()
                || (tab.doc.element(id).is_none() && !tab.doc.node(id).is_text())
            {
                continue;
            }
            match key.as_str() {
                "append" | "insert" => {
                    // Only script-created or still-detached nodes are moved.
                    // This keeps page-provided identifiers out of the host arena.
                    let (child_key, before_key) = if key == "insert" {
                        let (child, before) =
                            value.split_once(',').unwrap_or((value.as_str(), "0"));
                        (child.parse::<usize>().ok(), before.parse::<usize>().ok())
                    } else {
                        (value.parse::<usize>().ok(), None)
                    };
                    let Some(&child) = child_key.and_then(|n| tab.web.created.get(&n)) else {
                        continue;
                    };
                    let ancestors = tab.doc.ancestors(id);
                    if child == id
                        || ancestors.contains(&child)
                        || ancestors.len() >= 96
                        || !ancestors.contains(&tab.doc.root())
                        || (tab.doc.parent(child).is_some()
                            && !tab.web.created.values().any(|&c| c == child))
                    {
                        continue;
                    }
                    let reference = before_key
                        .filter(|b| *b != 0)
                        .map(|b| tab.web.created.get(&b).copied().unwrap_or(NodeId(b)))
                        .filter(|&r| tab.doc.parent(r) == Some(id));
                    tab.doc.insert_before(id, child, reference);
                }
                "remove" => {
                    let child = value
                        .parse::<usize>()
                        .ok()
                        .map(|n| tab.web.created.get(&n).copied().unwrap_or(NodeId(n)));
                    if let Some(child) = child
                        && child.0 < tab.doc.node_count()
                    {
                        tab.doc.remove_child(id, child);
                    }
                }
                "bindtext" => {
                    // Connect a JS textContent replacement to the new host text node.
                    if let Ok(key) = value.parse::<usize>()
                        && key >= 1_000_000
                        && tab.web.created.len() < 2048
                        && let [child] = tab.doc.children(id)
                        && tab.doc.text(*child).is_some()
                    {
                        tab.web.created.entry(key).or_insert(*child);
                    }
                    continue;
                }
                "removeattr" => tab.doc.remove_attr(id, &value),
                "text" => {
                    styles |= tab.doc.element_name(id) == Some("style")
                        || tab
                            .doc
                            .parent(id)
                            .is_some_and(|p| tab.doc.element_name(p) == Some("style"));
                    if let NodeData::Text(data) = &mut tab.doc.node_mut(id).data {
                        *data = value;
                    } else {
                        // A replaced Text object can remain reachable in JavaScript.
                        // Detach it so writes through the old reference stay detached.
                        tab.doc.detach_children(id);
                        if !value.is_empty() {
                            tab.doc.set_text_content(id, &value);
                        }
                    }
                }
                "value" if tab.doc.element_name(id) == Some("textarea") => {
                    tab.doc.set_text_content(id, &value)
                }
                "class" | "style" | "value" | "title" | "href" | "placeholder" | "id" => {
                    tab.doc.set_attr(id, &key, &value)
                }
                _ if key.starts_with("data-") || key.starts_with("aria-") => {
                    tab.doc.set_attr(id, &key, &value)
                }
                "hidden" | "checked" | "disabled" => {
                    if value == "true" {
                        tab.doc.set_attr(id, &key, "");
                    } else {
                        tab.doc.remove_attr(id, &key);
                    }
                }
                _ => continue,
            }
            changed = true;
        }
        if let Some(title) = self.title {
            tab.title = title
                .chars()
                .filter(|c| !c.is_control())
                .take(256)
                .collect();
        }
        if styles {
            tab.rebuild_sheets();
        }
        if changed {
            tab.invalidate_layout();
        }
    }
}

pub struct Handle {
    viewport: (f32, f32, f32),
    tx: mpsc::SyncSender<Value>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Handle {
    pub fn resize(&mut self, view: (f32, f32, f32)) {
        if view != self.viewport
            && self
                .tx
                .try_send(json!(["resize", view.0, view.1, view.2]))
                .is_ok()
        {
            self.viewport = view;
        }
    }
    pub fn response(&self, id: u32, status: u16, body: String) {
        let _ = self.tx.try_send(json!(["response", id, status, body]));
    }

    pub fn submit(&self, form: NodeId, source: NodeId, click: bool) -> bool {
        self.tx
            .try_send(json!(["submit", form.0, source.0, click]))
            .is_ok()
    }

    pub fn event(&self, id: NodeId, kind: &str, value: &str, checked: bool) {
        let _ = self.tx.try_send(json!([id.0, kind, value, checked]));
    }

    pub fn start(
        tab: &Tab,
        viewport: (f32, f32, f32),
        network: Arc<Session>,
        local: Storage,
        shields: bool,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Option<Self> {
        if !eligible(tab) {
            return None;
        }
        let page = Url::parse(&tab.url).ok()?;
        let doc = tab.doc.clone();
        let policies = script_policies(&doc, tab.web.response.as_deref());
        let nav = tab.doc_nav;
        let (tx, rx) = mpsc::sync_channel(48);
        let cancel = Arc::new(AtomicBool::new(false));
        let token = cancel.clone();
        std::thread::Builder::new()
            .name("arete-script".into())
            .stack_size(4 * 1024 * 1024)
            .spawn(move || {
                let _on_exit = WorkerExit { nav, proxy: &proxy };
                let Some((data, scripts)) = snapshot(&doc, &policies, &page) else {
                    return;
                };
                let origin = page.origin().ascii_serialization();
                let Ok(vm) = Vm::new(json!([
                    data,
                    doc.title(),
                    page.as_str(),
                    origin,
                    local,
                    viewport
                ])) else {
                    return;
                };
                // A single deadline for parser-blocking downloads prevents
                // sixteen unavailable scripts from stalling readiness for 96s.
                let deadline = Instant::now() + Duration::from_secs(10);
                let request = |src: &str| {
                    let remaining = deadline.checked_duration_since(Instant::now())?;
                    let url = page.join(src).ok()?;
                    let options = FetchOptions {
                        timeout: remaining.min(Duration::from_secs(6)),
                        cancel: Some(token.clone()),
                    };
                    network
                        .request(
                            url.as_str(),
                            &options,
                            Request::SameOrigin {
                                page: &page,
                                shields,
                            },
                            None,
                        )
                        .ok()
                };
                let mut budget = 2 * 1024 * 1024;
                for (src, mut code) in scripts.into_iter().take(16) {
                    if token.load(Ordering::Relaxed) {
                        return;
                    }
                    if let Some(src) = src {
                        let Some(r) = request(&src) else { continue };
                        let mime = r
                            .content_type()
                            .unwrap_or("")
                            .split(';')
                            .next()
                            .unwrap_or("")
                            .trim()
                            .to_ascii_lowercase();
                        if !r.is_success()
                            || r.body.len() > budget
                            || !matches!(
                                mime.as_str(),
                                "application/javascript"
                                    | "text/javascript"
                                    | "application/ecmascript"
                                    | "text/ecmascript"
                                    | "application/x-javascript"
                            )
                        {
                            continue;
                        }
                        code = r.text();
                    }
                    if code.len() > budget {
                        break;
                    }
                    budget -= code.len();
                    if vm.eval(&code).is_err() && vm.expired() {
                        return;
                    }
                }
                let mut input = json!(["ready"]);
                let mut fetches = 0;
                let mut last_request = 0;
                while !token.load(Ordering::Relaxed) {
                    let Ok(mut changes) = vm.step(&input) else {
                        break;
                    };
                    // A page can replace the JS bridge. Enforce unique job
                    // keys and resource limits independently on the host.
                    changes.requests.truncate(16);
                    changes.requests.retain(|(id, src)| {
                        if *id <= last_request || fetches >= 64 || src.len() > 8192 {
                            return false;
                        }
                        last_request = *id;
                        fetches += 1;
                        true
                    });
                    let delay = changes.delay;
                    if (!changes.ops.is_empty()
                        || !changes.requests.is_empty()
                        || changes.submitter.is_some()
                        || changes.title.is_some()
                        || changes.storage.is_some())
                        && proxy.send_event(UserEvent::Script(nav, changes)).is_err()
                    {
                        break;
                    }
                    if let Some(ms) = delay {
                        input = match rx.recv_timeout(Duration::from_millis(ms.clamp(20, 60000))) {
                            Ok(event) => event,
                            Err(mpsc::RecvTimeoutError::Timeout) => json!(["tick"]),
                            _ => break,
                        };
                    } else if let Ok(event) = rx.recv() {
                        input = event;
                    } else {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            tx,
            cancel,
            viewport,
        })
    }
}

struct WorkerExit<'a> {
    nav: u64,
    proxy: &'a EventLoopProxy<UserEvent>,
}

impl Drop for WorkerExit<'_> {
    fn drop(&mut self) {
        let _ = self.proxy.send_event(UserEvent::ScriptEnded(self.nav));
    }
}

type Sources = Vec<(Option<String>, String)>;
fn snapshot(doc: &Document, policies: &[Vec<String>], page: &Url) -> Option<(Vec<Value>, Sources)> {
    let mut nodes = vec![];
    let mut scripts = vec![];
    for id in doc.descendants(doc.root()) {
        if let Some(text) = doc.text(id) {
            nodes.push(json!([id.0, doc.parent(id)?.0, null, null, text]));
            continue;
        }
        let Some(el) = doc.element(id) else { continue };
        if el.name == "script"
            && el.attr("integrity").is_none()
            && !doc
                .ancestors(id)
                .iter()
                .any(|&a| matches!(doc.element_name(a), Some("noscript" | "template")))
            && matches!(
                el.attr("type")
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase()
                    .as_str(),
                "" | "text/javascript"
                    | "application/javascript"
                    | "text/ecmascript"
                    | "application/ecmascript"
                    | "application/x-javascript"
            )
        {
            let code = doc.text_content(id);
            if script_allowed(policies, page, el.attr("nonce"), el.attr("src"), &code) {
                scripts.push((el.attr("src").map(str::to_owned), code));
            }
        }
        let text = if el.name == "textarea" {
            doc.text_content(id)
        } else {
            String::new()
        };
        nodes.push(json!([id.0, doc.parent(id)?.0, el.name, el.attrs, text]));
    }
    Some((nodes, scripts))
}

/// Allow only passive layout elements in fragments and JS-created subtrees.
/// Host mutations are independently checked against this list when applied.
fn passive_element(name: &str) -> bool {
    matches!(
        name,
        "div"
            | "span"
            | "p"
            | "main"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "br"
            | "strong"
            | "small"
            | "em"
            | "a"
            | "ul"
            | "ol"
            | "li"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "pre"
            | "code"
            | "aside"
            | "nav"
            | "b"
            | "i"
            | "u"
            | "s"
            | "mark"
            | "time"
            | "blockquote"
            | "figure"
            | "figcaption"
            | "hr"
            | "dl"
            | "dt"
            | "dd"
            | "table"
            | "thead"
            | "tbody"
            | "tfoot"
            | "tr"
            | "td"
            | "th"
            | "caption"
            | "sup"
            | "sub"
            | "kbd"
    )
}

/// The only native operation exported to the DOM shim is a pure parser.
/// It receives no host document, network session or filesystem capability.
/// Return rows in preorder, with parent indexes into the returned data only.
fn fragment_json(markup: String) -> String {
    if markup.len() > 32 * 1024 {
        return "null".into();
    }
    let doc = arete_html::parse(&format!("<body>{markup}"));
    let Some(body) = doc.find_first_element("body") else {
        return "[]".into();
    };
    let mut pending: Vec<_> = doc
        .children(body)
        .iter()
        .rev()
        .map(|&id| (id, None::<usize>))
        .collect();
    let mut rows = Vec::new();
    let base = Url::parse("https://fragment.invalid/").expect("constant URL");
    while let Some((id, parent)) = pending.pop() {
        if rows.len() >= 160 {
            return "null".into();
        }
        if let Some(text) = doc.text(id) {
            rows.push(json!([parent, null, [], text]));
            continue;
        }
        let Some(el) = doc.element(id) else { continue };
        let name = el.name.as_str();
        if matches!(
            name,
            "script"
                | "style"
                | "template"
                | "iframe"
                | "object"
                | "embed"
                | "noscript"
                | "svg"
                | "math"
                | "textarea"
                | "title"
                | "select"
        ) {
            continue;
        }
        let owner = if passive_element(name) {
            let attrs: Vec<_> = el
                .attrs
                .iter()
                .filter(|(k, v)| {
                    let key = k.as_str();
                    if key == "href" && name == "a" {
                        return base.join(v).is_ok_and(|u| {
                            matches!(u.scheme(), "https" | "http")
                                && u.username().is_empty()
                                && u.password().is_none()
                        });
                    }
                    matches!(key, "id" | "class" | "title" | "hidden")
                        || ((key.starts_with("data-") || key.starts_with("aria-"))
                            && key.bytes().all(|b| {
                                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
                            }))
                })
                .collect();
            let index = rows.len();
            rows.push(json!([parent, name, attrs, ""]));
            Some(index)
        } else {
            parent
        };
        pending.extend(doc.children(id).iter().rev().map(|&child| (child, owner)));
    }
    Value::Array(rows).to_string()
}

struct Vm {
    context: Context,
    deadline: std::rc::Rc<std::cell::Cell<Instant>>,
}

impl Vm {
    fn new(data: Value) -> rquickjs::Result<Self> {
        let runtime = Runtime::new()?;
        runtime.set_memory_limit(24 * 1024 * 1024);
        runtime.set_max_stack_size(512 * 1024);
        let deadline = std::rc::Rc::new(std::cell::Cell::new(
            Instant::now() + Duration::from_millis(400),
        ));
        let limit = deadline.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= limit.get())));
        let context = Context::full(&runtime)?;
        context.with(|ctx| {
            ctx.globals().set(
                "__mediaTest",
                rquickjs::Function::new(ctx.clone(), |query: String, w: f64, h: f64| {
                    query.len() <= 2048
                        && w.is_finite()
                        && h.is_finite()
                        && arete_css::parse_media_list(&query).matches_size(w as f32, h as f32)
                })?,
            )?;
            ctx.globals().set("__resolveWebURL",rquickjs::Function::new(ctx.clone(),|input:String,base:String|->Option<String>{
                if input.len()>16384||base.len()>16384{return None}
                let u=if base.is_empty(){Url::parse(&input).ok()?}else{Url::parse(&base).ok()?.join(&input).ok()?};
                let hostname=u.host_str().unwrap_or_default();
                let port=u.port().map(|n|n.to_string()).unwrap_or_default();
                let host=if port.is_empty(){hostname.to_owned()}else{format!("{hostname}:{port}")};
                Some(json!({"href":u.as_str(),"protocol":format!("{}:",u.scheme()),"origin":u.origin().ascii_serialization(),
                "hostname":hostname,"port":port,"host":host,"pathname":u.path(),"search":u.query().filter(|s|!s.is_empty()).map(|s|format!("?{s}")).unwrap_or_default(),
                "hash":u.fragment().filter(|s|!s.is_empty()).map(|s|format!("#{s}")).unwrap_or_default()}).to_string())
            })?)?;
            ctx.globals().set("__initial", data.to_string())?;
            ctx.globals().set(
                "__parseFragment",
                rquickjs::Function::new(ctx.clone(), fragment_json)?,
            )?;
            ctx.eval::<(), _>(include_str!("dom.js"))
        })?;
        Ok(Self { context, deadline })
    }
    fn expired(&self) -> bool {
        Instant::now() >= self.deadline.get()
    }
    fn eval(&self, code: &str) -> rquickjs::Result<()> {
        self.deadline
            .set(Instant::now() + Duration::from_millis(100));
        self.context.with(|ctx| ctx.eval::<(), _>(code))
    }
    fn step(&self, event: &Value) -> Result<Changes, ()> {
        self.deadline
            .set(Instant::now() + Duration::from_millis(100));
        self.context.with(|ctx| {
            ctx.globals()
                .set("__event", event.to_string())
                .map_err(|_| ())?;
            ctx.eval::<(), _>("__dispatch(JSON.parse(__event))")
                .map_err(|_| ())?;
            ctx.drain_jobs().map_err(|_| ())?;
            let result = ctx.eval::<String, _>("__changes()").map_err(|_| ())?;
            if result.len() > 512 * 1024 {
                return Err(());
            }
            let mut changes: Changes = serde_json::from_str(&result).map_err(|_| ())?;
            // Only a Rust-originated user gesture can request a submission.
            // A script can veto that gesture, never supply a new target id.
            if event[0] == "submit" && !changes.prevented {
                changes.submitter = event[2].as_u64().map(|n| NodeId(n as usize));
            }
            Ok(changes)
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn query_driven_pages_can_request_relative_data() {
        let doc = arete_html::parse("<body></body>");
        let page =
            Url::parse("https://example.org:8443/find/search?q=rust+css&q=second#more").unwrap();
        let (data, _) = snapshot(&doc, &[], &page).unwrap();
        let vm = Vm::new(json!([
            data,
            "",
            page.as_str(),
            page.origin().ascii_serialization(),
            {}
        ]))
        .unwrap();
        vm.eval(
            r#"const params=new URLSearchParams(location.search);
            const target=new URL("../results?tag=1&tag=2",document.baseURI);
            target.searchParams.set("q",params.get("q"));
            document.title=location.host+location.pathname+" "+params.getAll("q").join(",");
            fetch(target);"#,
        )
        .unwrap();
        let c = vm.step(&json!(["ready"])).unwrap();
        assert_eq!(
            c.title.as_deref(),
            Some("example.org:8443/find/search rust css,second")
        );
        assert_eq!(
            c.requests[0].1,
            "https://example.org:8443/results?tag=1&tag=2&q=rust+css"
        );
    }
    #[test]
    fn resize_and_media_queries_follow_the_same_viewport() {
        let doc = arete_html::parse("<html><body></body></html>");
        let (data, _) = snapshot(&doc, &[], &Url::parse("https://example.org").unwrap()).unwrap();
        let vm = Vm::new(json!([
            data,
            "",
            "https://example.org",
            "https://example.org",
            {},
            [960, 600, 1]
        ]))
        .unwrap();
        vm.eval(r#"
            const mq=matchMedia("(width < 720px)");
            if(mq.matches || innerWidth!==960) throw Error("initial viewport");
            let hits=0;
            mq.addEventListener("change",e=>{if(e.matches) hits++});
            window.addEventListener("resize",()=>document.title=[hits,document.documentElement.clientWidth,innerHeight,devicePixelRatio].join("/"));
        "#).unwrap();
        assert_eq!(
            vm.step(&json!(["resize", 500, 400, 2]))
                .unwrap()
                .title
                .as_deref(),
            Some("1/500/400/2")
        );
        assert_eq!(
            vm.step(&json!(["resize", 540, 400, 2]))
                .unwrap()
                .title
                .as_deref(),
            Some("1/540/400/2")
        );
        assert!(
            vm.step(&json!(["resize", 540, 400, 2]))
                .unwrap()
                .title
                .is_none()
        );
    }

    use super::*;
    #[test]
    fn submit_listeners_can_cancel_a_user_action_but_cannot_invent_one() {
        let doc = arete_html::parse("<form><button>Submit</button></form>");
        let form = doc.find_first_element("form").unwrap().0;
        let button = doc.find_first_element("button").unwrap();
        let (data, _) = snapshot(&doc, &[], &Url::parse("https://example.org/").unwrap()).unwrap();
        let vm = Vm::new(json!([
            data,
            "",
            "https://example.org/",
            "https://example.org",
            {}
        ]))
        .unwrap();
        let event = json!(["submit", form, button.0, true]);
        assert_eq!(vm.step(&event).unwrap().submitter, Some(button));
        vm.eval(
            "document.querySelector('form').onsubmit=e=>{e.preventDefault();document.title='Held'}",
        )
        .unwrap();
        let changes = vm.step(&event).unwrap();
        assert_eq!(changes.submitter, None);
        assert_eq!(changes.title.as_deref(), Some("Held"));
        vm.eval("globalThis.__changes=()=>JSON.stringify({submitter:2})")
            .unwrap();
        assert_eq!(vm.step(&json!(["tick"])).unwrap().submitter, None);
    }

    #[test]
    fn detached_subtree_attaches_to_the_live_document_with_stable_event_targets() {
        let mut b = crate::browser::Browser::new(&Default::default());
        let tab = &mut b.tabs[0];
        tab.render_html("<main id='root'></main>", "https://example.org/", 1);
        let (data, _) =
            snapshot(&tab.doc, &[], &Url::parse("https://example.org/").unwrap()).unwrap();
        let vm = Vm::new(json!([
            data,
            "Title",
            "https://example.org/",
            "https://example.org",
            {}
        ]))
        .unwrap();
        vm.eval("let card=document.createElement('div');let btn=document.createElement('button');btn.id='go';btn.classList.add('active');btn.textContent='Play';card.appendChild(btn);document.getElementById('root').appendChild(card);card.onclick=e=>e.target.innerText='Clicked';").unwrap();
        vm.step(&json!(["ready"])).unwrap().apply(tab);
        let id = tab.doc.get_element_by_id("go").unwrap();
        assert_eq!(tab.doc.text_content(id), "Play");
        assert_eq!(tab.doc.attr(id, "class"), Some("active"));
        let key = tab.web.created.iter().find(|(_, n)| **n == id).unwrap().0;
        vm.step(&json!([key, "click", "", false]))
            .unwrap()
            .apply(tab);
        assert_eq!(tab.doc.text_content(id), "Clicked");
    }

    #[test]
    fn fragment_mutations_preserve_order_and_remain_inert() {
        let mut b = crate::browser::Browser::new(&Default::default());
        let tab = &mut b.tabs[0];
        tab.render_html("<main>original</main>", "https://example.org/", 1);
        let (rows, _) =
            snapshot(&tab.doc, &[], &Url::parse("https://example.org/").unwrap()).unwrap();
        let vm = Vm::new(json!([
            rows,
            "Title",
            "https://example.org/",
            "https://example.org",
            {}
        ]))
        .unwrap();
        vm.eval(r#"
            const m=document.querySelector("main");
            m.innerHTML='<section id="r"><p>A &amp; B</p></section><script>document.title="Bad"</script>';
            const card=document.querySelector("main > section");
            if(card.innerHTML!=="<p>A &amp; B</p>" || m.querySelector("main > p"))throw Error("fragment tree");
            card.insertAdjacentHTML("afterbegin",'<strong>Lead:</strong>');
            card.insertAdjacentHTML("beforeend",'<a href="/article" onclick="document.title=1">Read</a>');
            const link=card.lastElementChild;
            if(link.hasAttribute("onclick")||link.previousElementSibling.localName!=="p")throw Error("unsafe handler");
            link.click();
            card.firstChild.outerHTML="<b>New:</b>";
            card.insertAdjacentHTML("afterend",'<a id="bad" href="javascript:alert(1)">Safe</a>');
            if(m.lastElementChild.hasAttribute("href")||document.querySelector("script"))throw Error("unsafe markup");
            if(typeof __parseFragment!=="undefined")throw Error("native parser leaked");
        "#).unwrap();
        vm.step(&json!(["ready"])).unwrap().apply(tab);
        let main = tab.doc.find_first_element("main").unwrap();
        assert_eq!(tab.doc.text_content(main), "New:A & BReadSafe");
        let link = tab.doc.find_first_element("a").unwrap();
        assert_eq!(tab.doc.attr(link, "href"), Some("/article"));
        assert!(tab.doc.attr(link, "onclick").is_none());
        assert!(tab.doc.find_first_element("script").is_none());
        assert!(
            tab.doc
                .attr(tab.doc.get_element_by_id("bad").unwrap(), "href")
                .is_none()
        );
        vm.eval(r#"
            let rejected=false;
            try{m.innerHTML="<i>x</i>".repeat(180);}catch(err){rejected=err instanceof RangeError;}
            if(!rejected || m.textContent!=="New:A & BReadSafe")throw Error("non-atomic oversize update");
            m.innerHTML="";
        "#).unwrap();
        vm.step(&json!(["tick"])).unwrap().apply(tab);
        assert!(tab.doc.children(main).is_empty());
    }

    #[test]
    fn mixed_text_and_microtask_observers() {
        let mut b = crate::browser::Browser::new(&Default::default());
        let tab = &mut b.tabs[0];
        tab.render_html(
            "<main>Hello <strong>web</strong>!</main>",
            "https://example.org/",
            1,
        );
        let (data, _) =
            snapshot(&tab.doc, &[], &Url::parse("https://example.org/").unwrap()).unwrap();
        let vm = Vm::new(json!([
            data,
            "Title",
            "https://example.org/",
            "https://example.org",
            {}
        ]))
        .unwrap();
        vm.eval(r#"const m=document.querySelector("main");
          if(m.children.length!==1||m.childNodes.length!==3||m.textContent!=="Hello web!")throw Error("mixed content");
          const observer=new MutationObserver((records,obs)=>{
            obs.disconnect();
            document.title=records.map(r=>r.type).join(",")+":"+records[0].oldValue;
          });
          observer.observe(m,{subtree:true,childList:true,characterDataOldValue:true,attributeFilter:["class"]});
          m.firstChild.data="Welcome ";
          m.firstElementChild.className="updated";
          m.setAttribute("title","ignored");
          m.appendChild(document.createElement("br"));
        "#).unwrap();
        vm.step(&json!(["ready"])).unwrap().apply(tab);
        assert_eq!(tab.title, "characterData,attributes,childList:Hello ");
        assert_eq!(
            tab.doc
                .text_content(tab.doc.find_first_element("main").unwrap()),
            "Welcome web!"
        );
    }

    #[test]
    fn compound_selectors_and_dataset_update_live_document() {
        let mut b = crate::browser::Browser::new(&Default::default());
        let tab = &mut b.tabs[0];
        tab.render_html(
            "<main id='list'><section class='result'><a data-kind='web'>Link</a></section></main>",
            "https://example.org/",
            1,
        );
        let (rows, _) =
            snapshot(&tab.doc, &[], &Url::parse("https://example.org/").unwrap()).unwrap();
        let vm = Vm::new(json!([
            rows,
            "Title",
            "https://example.org/",
            "https://example.org",
            {}
        ]))
        .unwrap();
        vm.eval(
            r#"const link=document.querySelector("main#list .result a[data-kind='web']");
            const box=link.closest("section.result");
            if(box.contains(link) && document.getElementsByClassName("result").length===1){
                link.dataset.loaded="yes";
                link.append(" opened");
            }"#,
        )
        .unwrap();
        vm.step(&json!(["ready"])).unwrap().apply(tab);
        let a = tab.doc.find_first_element("a").unwrap();
        assert_eq!(tab.doc.attr(a, "data-loaded"), Some("yes"));
        assert_eq!(tab.doc.text_content(a), "Link opened");
    }

    #[test]
    fn script_can_insert_text_and_reorder_nodes() {
        let mut b = crate::browser::Browser::new(&Default::default());
        let tab = &mut b.tabs[0];
        tab.render_html(
            "<main id='root'><p id='one'>First</p></main>",
            "https://example.org/",
            1,
        );
        let (data, _) =
            snapshot(&tab.doc, &[], &Url::parse("https://example.org/").unwrap()).unwrap();
        let vm = Vm::new(json!([
            data,
            "Title",
            "https://example.org/",
            "https://example.org",
            {}
        ]))
        .unwrap();
        vm.eval("const root=document.getElementById('root');const fresh=document.createElement('p');fresh.id='two';fresh.textContent='Second';root.insertBefore(fresh,document.getElementById('one'));root.appendChild(document.createTextNode(' tail'));").unwrap();
        vm.step(&json!(["ready"])).unwrap().apply(tab);
        let root = tab.doc.get_element_by_id("root").unwrap();
        let names: Vec<_> = tab
            .doc
            .children(root)
            .iter()
            .map(|&c| tab.doc.element_name(c).unwrap_or("#text"))
            .collect();
        assert_eq!(names, vec!["p", "p", "#text"]);
        assert_eq!(
            tab.doc.children(root)[0],
            tab.doc.get_element_by_id("two").unwrap()
        );
        vm.eval("document.getElementById('one').remove();").unwrap();
        vm.step(&json!(["tick"])).unwrap().apply(tab);
        assert!(tab.doc.get_element_by_id("one").is_none());
    }

    #[test]
    fn sha256_and_base64_match_known_vectors() {
        let hex: String = sha256(b"abc").iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(base64(b"abc"), "YWJj");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
    }

    #[test]
    fn policy_preserves_nonce_case() {
        let doc = arete_html::parse(
            r#"<meta http-equiv="Content-Security-Policy" content="script-src 'nonce-AbCd123'">"#,
        );
        let policy = script_policies(&doc, None);
        let page = Url::parse("https://example.org/").unwrap();
        assert!(script_allowed(&policy, &page, Some("AbCd123"), None, ""));
        assert!(!script_allowed(&policy, &page, Some("abcd123"), None, ""));
    }

    #[test]
    fn csp_filters_inline_nonce_hash_and_external_sources() {
        let doc = arete_html::parse(
            "<meta http-equiv='Content-Security-Policy' content=\"script-src 'nonce-good' https://example.org\">\
             <script nonce='good'>document.title='a'</script><script>document.title='b'</script>\
             <script src='/ok.js'></script><script src='https://evil.example/x.js'></script>",
        );
        let policies = script_policies(&doc, None);
        let page = Url::parse("https://example.org/").unwrap();
        assert!(script_allowed(&policies, &page, Some("good"), None, ""));
        assert!(!script_allowed(&policies, &page, None, None, ""));
        assert!(script_allowed(&policies, &page, None, Some("/ok.js"), ""));
        assert!(!script_allowed(
            &policies,
            &page,
            None,
            Some("https://evil.example/x.js"),
            ""
        ));
        assert_eq!(snapshot(&doc, &policies, &page).unwrap().1.len(), 2);
        let hash = vec![format!("'sha256-{}'", base64(&sha256(b"inline")))];
        assert!(script_allowed(
            std::slice::from_ref(&hash),
            &page,
            None,
            None,
            "inline"
        ));
        assert!(!script_allowed(&[hash], &page, None, None, "other"));
        assert!(!script_allowed(
            &[vec!["'unsafe-inline'".into(), "'nonce-x'".into()]],
            &page,
            None,
            None,
            "inline"
        ));
    }

    #[test]
    fn dom_events_promises_and_timer_update_live_nodes() {
        let doc = arete_html::parse("<button id='go'>Go</button><p id='result'></p>");
        let (data, _) = snapshot(&doc, &[], &Url::parse("https://example.org/").unwrap()).unwrap();
        let vm = Vm::new(json!([
            data,
            "Title",
            "https://example.org/",
            "https://example.org",
            {}
        ]))
        .unwrap();
        vm.eval("document.querySelector('#go').addEventListener('click', async () => {document.title='Clicked'; localStorage.setItem('k', 'v'); document.querySelector('#result').textContent=await (await fetch('/test')).text()})").unwrap();
        let c = vm
            .step(&json!([
                doc.get_element_by_id("go").unwrap().0,
                "click",
                "",
                false
            ]))
            .unwrap();
        assert_eq!(c.title.as_deref(), Some("Clicked"));
        assert_eq!(c.storage.unwrap()["k"], "v");
        let c = vm
            .step(&json!(["response", c.requests[0].0, 200, "success"]))
            .unwrap();
        assert_eq!(c.ops[0].0, doc.get_element_by_id("result").unwrap().0);
        assert_eq!(c.ops[0].2, "success");
        vm.eval("setTimeout(()=>document.title='timer',0)").unwrap();
        assert_eq!(
            vm.step(&json!(["tick"])).unwrap().title.as_deref(),
            Some("timer")
        );
    }
}
