//! Browser state: tabs, history, navigation and address bar model.
//! Independent of windowing/GPU so it can be unit tested.

use arete_css::Stylesheet;
use arete_dom::Document;
use arete_layout::{PageLayout, Viewport, layout_document};
use arete_network::{FetchResponse, NetworkError, Url};
use arete_render::Renderer;
use arete_types::Rect;

use crate::pages;
use crate::settings::Settings;
use crate::web::Web;

pub const NEWTAB_URL: &str = "arete://newtab";

/// Maximum external stylesheets fetched for one document. Bounded so a page
/// cannot spawn unbounded network work, while leaving room for sites that
/// split their cascade across dozens of files (MDN uses more than 16). The
/// six-slot scheduler still limits concurrency.
pub const MAX_EXTERNAL_STYLESHEETS: usize = 64;

/// Decode, parse and rebase external CSS on the fetch worker. No window state
/// is accessed here, and redirects determine the base for relative assets.
pub fn parse_external_css(result: Result<FetchResponse, NetworkError>) -> Option<Stylesheet> {
    if let Ok(response) = result
        && response.is_success()
        && pages::is_css_content_type(response.content_type())
    {
        let mut sheet = arete_css::parse_stylesheet(&response.text());
        for rule in std::sync::Arc::make_mut(&mut sheet.rules) {
            for decl in &mut rule.declarations {
                if matches!(decl.name.as_str(), "background" | "background-image")
                    && let Some(src) = arete_css::background_url(&decl.value)
                    && !src.starts_with("data:")
                {
                    let resolved = resolve_href(&response.final_url, src);
                    decl.value = decl.value.replacen(src, &resolved, 1);
                }
            }
        }
        Some(sheet)
    } else {
        None
    }
}

/// Only document data crosses from the worker. History, active selection,
/// scroll restoration and window state stay on the UI thread.
pub struct PreparedPage {
    final_url: String,
    source: Option<std::sync::Arc<FetchResponse>>,
    html_doc: bool,
    doc: Document,
    title: String,
    sheets: Vec<Stylesheet>,
    slots: std::collections::HashMap<String, Vec<usize>>,
    fetches: Vec<SheetFetch>,
}
pub fn prepare_page(
    requested: &str,
    nav_id: u64,
    result: Result<FetchResponse, NetworkError>,
) -> Box<PreparedPage> {
    let mut source = None;
    let mut html_doc = false;
    let (html, final_url) = match result {
        Ok(response) => {
            let final_url = if response.final_url.is_empty() {
                response.requested_url.clone()
            } else {
                response.final_url.clone()
            };
            let mime = response
                .content_type()
                .unwrap_or("")
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let html = if !response.is_success() {
                pages::http_error_page(&final_url, response.status)
            } else if response
                .header("content-disposition")
                .is_some_and(|v| v.to_ascii_lowercase().starts_with("attachment"))
            {
                pages::download_page(&final_url, response.body.len())
            } else if pages::is_html_content_type(response.content_type()) {
                html_doc = true;
                response.text()
            } else if matches!(
                mime.as_str(),
                "text/plain"
                    | "application/json"
                    | "text/css"
                    | "application/xml"
                    | "text/javascript"
            ) {
                format!(
                    "<title>{}</title><pre>{}</pre>",
                    pages::escape_html(&final_url),
                    pages::escape_html(&response.text())
                )
            } else if mime.starts_with("image/") {
                format!(
                    "<title>Image</title><body style='background:#151210'><img src='{}'></body>",
                    pages::escape_html(&final_url)
                )
            } else if mime.starts_with("audio/") || mime.starts_with("video/") {
                let tag = if mime.starts_with("video/") {
                    "video"
                } else {
                    "audio"
                };
                pages::shell(
                    "Media",
                    &format!(
                        "<h1>Media</h1><{tag} controls src='{}'></{tag}>",
                        pages::escape_html(&final_url)
                    ),
                )
            } else {
                pages::unsupported_content_page(&final_url, response.content_type())
            };
            if response.is_success() {
                source = Some(std::sync::Arc::new(response));
            }
            (html, final_url)
        }
        Err(error) => {
            let url = requested.to_owned();
            (pages::network_error_page(&url, &error), url)
        }
    };

    let mut parsed = Tab::new(0, &final_url);
    parsed.render_html(&html, &final_url, nav_id);
    Box::new(PreparedPage {
        final_url,
        source,
        html_doc,
        doc: parsed.doc,
        title: parsed.title,
        sheets: parsed.sheets,
        slots: parsed.sheet_slots,
        fetches: parsed.sheet_fetches,
    })
}

pub type TabId = u64;

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub url: String,
    pub scroll_y: f32,
}

/// A network fetch the app layer must schedule on a worker thread. The browser
/// model never performs I/O itself: callers drain these with
/// [`Browser::take_pending_fetches`] and post results back through
/// [`Browser::complete_fetch`] or [`Browser::apply_stylesheet`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingFetch {
    pub tab_id: TabId,
    pub nav_id: u64,
    pub url: String,
    pub form: Option<String>,
}

pub struct Tab {
    pub id: TabId,
    pub url: String,
    pub title: String,
    pub history: Vec<HistoryEntry>,
    pub history_index: usize,
    pub scroll_y: f32,
    pub content_height: f32,
    pub scroll_x: f32,
    pub overflow_x: f32,
    pub hover_href: Option<String>,
    pub loading: bool,
    pub pinned: bool,
    pub suspended: bool,
    pub last_used: std::time::Instant,
    pub web: Web,
    pub find: Option<crate::find::Find>,
    pending_nav: Option<u64>,
    refresh_count: usize,
    opener: Option<TabId>,
    script_retry: Option<String>,
    /// Navigation id that owns the currently displayed document. Stylesheet
    /// results are only applied while this matches.
    pub doc_nav: u64,
    pub doc: Document,
    sheets: Vec<Stylesheet>,
    // A URL can occur more than once in cascade order.
    sheet_slots: std::collections::HashMap<String, Vec<usize>>,
    /// External stylesheet requests for the current document: resolved
    /// absolute URL, fetched CSS text (once available) and in-flight state.
    sheet_fetches: Vec<SheetFetch>,
    pub layout: Option<PageLayout>,
    layout_key: (u32, u32),
}

#[derive(Debug, Clone)]
struct SheetFetch {
    url: String,
    css: Option<Stylesheet>,
    requested: bool,
}

/// A stylesheet fetch queued for the app layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSheetFetch {
    pub tab_id: TabId,
    pub doc_nav: u64,
    pub url: String,
}

impl Tab {
    fn new(id: TabId, url: &str) -> Self {
        let mut tab = Self {
            id,
            url: String::new(),
            title: String::new(),
            history: Vec::new(),
            history_index: 0,
            scroll_y: 0.0,
            content_height: 0.0,
            scroll_x: 0.,
            overflow_x: 0.,
            hover_href: None,
            loading: false,
            pinned: false,
            suspended: false,
            last_used: std::time::Instant::now(),
            web: Web::default(),
            find: None,
            pending_nav: None,
            refresh_count: 0,
            opener: None,
            script_retry: None,
            doc_nav: 0,
            doc: Document::new(),
            sheets: Vec::new(),
            sheet_slots: Default::default(),
            sheet_fetches: Vec::new(),
            layout: None,
            layout_key: (0, 0),
        };
        tab.history.push(HistoryEntry {
            url: url.to_string(),
            scroll_y: 0.0,
        });
        tab.history_index = 0;
        tab
    }

    /// Load `url` into this tab (no history mutation). Returns `true` when the
    /// URL must be fetched over the network; `nav_id` identifies this load so
    /// stale fetch results are ignored.
    fn open(&mut self, url: &str, restore_scroll: f32, nav_id: u64) -> bool {
        self.suspended = false;
        self.refresh_count = 0;
        self.script_retry = None;
        self.url = url.to_string();
        self.scroll_y = restore_scroll;
        self.hover_href = None;
        let needs_fetch = pages::is_http_url(url);
        self.loading = needs_fetch;
        self.pending_nav = needs_fetch.then_some(nav_id);
        let html = pages::page_for_url(url);
        self.render_html(&html, url, nav_id);
        needs_fetch
    }

    pub fn render_html(&mut self, html: &str, url: &str, nav_id: u64) {
        self.scroll_x = 0.;
        self.overflow_x = 0.;
        self.web = Web::default();
        self.find = None;
        let start = std::time::Instant::now();
        self.doc = arete_html::parse(html);
        self.doc_nav = nav_id;
        self.sheet_fetches.clear();
        self.index_sheets(url, true);
        log::debug!(
            "nav={nav_id} parsed HTML and inline CSS in {:?} ({} nodes)",
            start.elapsed(),
            self.doc.node_count()
        );
        self.title = self
            .doc
            .title()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| title_for_url(url));
        self.invalidate_layout();
        self.content_height = 0.0;
    }

    pub fn rebuild_sheets(&mut self) {
        self.index_sheets(&self.url.clone(), false);
    }

    // One DOM pass for inline declarations and external links. Duplicate
    // references share a request while retaining independent media conditions.
    fn index_sheets(&mut self, base: &str, discover: bool) {
        self.sheet_slots.clear();
        let mut sheets = Vec::new();
        for (source, media) in arete_css::sheet_inputs(&self.doc) {
            match source {
                arete_css::SheetSource::Inline(text) => sheets.push(Stylesheet {
                    media,
                    ..arete_css::parse_stylesheet(&text)
                }),
                arete_css::SheetSource::External(href) => {
                    let resolved = resolve_href(base, &href);
                    if discover
                        && self.sheet_fetches.len() < MAX_EXTERNAL_STYLESHEETS
                        && pages::is_http_url(&resolved)
                        && !self.sheet_slots.contains_key(&resolved)
                    {
                        self.sheet_fetches.push(SheetFetch {
                            url: resolved.clone(),
                            css: None,
                            requested: false,
                        });
                    }
                    if let Some(fetch) = self.sheet_fetches.iter().find(|s| s.url == resolved) {
                        self.sheet_slots
                            .entry(resolved)
                            .or_default()
                            .push(sheets.len());
                        sheets.push(Stylesheet {
                            media,
                            ..fetch.css.clone().unwrap_or_default()
                        });
                    }
                }
            }
        }
        sheets.extend_from_slice(&self.web.extensions);
        self.sheets = sheets;
    }

    /// Invalidate the layout cache so the next frame recomputes styles.
    pub fn invalidate_layout(&mut self) {
        self.layout = None;
        self.layout_key = (0, 0);
    }

    pub fn reveal_x(&mut self, rect: Rect, width: f32) {
        if rect.x < self.scroll_x || rect.right() > self.scroll_x + width {
            self.scroll_x = (rect.x - 80.).clamp(0., self.overflow_x);
        }
    }

    pub fn original_web_target(&self) -> &str {
        self.script_retry
            .as_deref()
            .filter(|url| crate::library::origin(url) == crate::library::origin(&self.url))
            .unwrap_or(&self.url)
    }
    pub fn can_back(&self) -> bool {
        self.history_index > 0 || self.opener.is_some()
    }

    pub fn can_forward(&self) -> bool {
        self.history_index + 1 < self.history.len()
    }

    fn immediate_refresh(&self, scripting: bool) -> Option<String> {
        let response = self.web.response.as_ref()?;
        if !self.web.html
            || response.header("content-security-policy").is_some_and(|v| {
                v.split(';')
                    .any(|d| d.trim_start().to_ascii_lowercase().starts_with("sandbox"))
            })
        {
            return None;
        }
        let doc = &self.doc;
        let content = response.header("refresh").or_else(|| {
            doc.descendants(doc.root()).into_iter().find_map(|id| {
                if doc.element_name(id) != Some("meta")
                    || !doc
                        .attr(id, "http-equiv")?
                        .trim()
                        .eq_ignore_ascii_case("refresh")
                    || doc
                        .ancestors(id)
                        .iter()
                        .any(|&a| match doc.element_name(a) {
                            Some("template") => true,
                            Some("noscript") => scripting,
                            _ => false,
                        })
                {
                    return None;
                }
                doc.attr(id, "content")
            })
        })?;
        let (delay, rest) = content.split_once(';')?;
        if delay.trim().parse::<u32>().ok()? != 0 {
            return None;
        }
        let (key, target) = rest.split_once('=')?;
        let target = target.trim().trim_matches(['"', '\'']);
        if !key.trim().eq_ignore_ascii_case("url") || target.is_empty() {
            return None;
        }
        let page = Url::parse(&self.url).ok()?;
        let next = page.join(target).ok()?;
        arete_network::validate_url(next.as_str()).ok()?;
        if (page.scheme() == "https" && next.scheme() != "https") || page == next {
            return None;
        }
        Some(next.into())
    }

    // Fragment traversal keeps the live DOM, outstanding sheets and form values.
    fn local_navigation(&mut self, target: &str, restore: Option<f32>) -> bool {
        if self.loading
            || !self.web.html
            || self.suspended
            || self.web.script.is_some()
            || (!target.contains('#') && restore.is_none())
            || target.split('#').next() != self.url.split('#').next()
            || (restore.is_some() && target == self.url)
        {
            return false;
        }
        self.url = target.to_owned();
        self.hover_href = None;
        self.web.fragment = None;
        if let Some(y) = restore {
            self.scroll_y = y;
        } else {
            self.web.fragment = target.split_once('#').map(|(_, f)| decode_fragment(f));
            self.jump_to_fragment();
        }
        true
    }

    fn jump_to_fragment(&mut self) {
        let Some(layout) = &self.layout else { return };
        let Some(fragment) = self.web.fragment.take() else {
            return;
        };
        let max = (self.content_height - f32::from_bits(self.layout_key.1)).max(0.);
        if fragment.is_empty() {
            self.scroll_y = 0.;
            self.scroll_x = 0.;
            return;
        }
        if let Some(id) = self.doc.get_element_by_id(&fragment)
            && let Some(b) = layout.boxes.iter().find(|b| b.owner == id)
        {
            self.scroll_y = b.rect.y.clamp(0., max);
        } else if fragment.eq_ignore_ascii_case("top") {
            self.scroll_y = 0.;
            self.scroll_x = 0.;
        }
    }

    fn ensure_layout(&mut self, fonts: &mut cosmic_text::FontSystem, width: f32, height: f32) {
        if width < 1.0 || height < 1.0 {
            return;
        }
        let key = (width.to_bits(), height.to_bits());
        if self.layout.is_some() && self.layout_key == key {
            return;
        }
        let start = std::time::Instant::now();
        let mut styles = if self.web.simple {
            arete_css::simple_view(&self.doc, width, height)
        } else {
            arete_css::compute_for_viewport(&self.doc, &self.sheets, width, height)
        };
        self.web.apply_styles(&self.doc, &mut styles, width);
        let mut layout = layout_document(&self.doc, &styles, Viewport { width, height }, fonts);
        log::debug!(
            "nav={} CSS viewport={width}x{height} style and layout {:?}",
            self.doc_nav,
            start.elapsed()
        );
        let right = layout
            .boxes
            .iter()
            .map(|b| b.rect.right())
            .chain(layout.links.iter().map(|l| l.rect.right()))
            .chain(
                layout
                    .text_runs
                    .iter()
                    .flat_map(|t| t.buffer.layout_runs().map(move |r| t.origin.0 + r.line_w)),
            )
            .filter(|x| x.is_finite())
            .fold(width, f32::max);
        self.overflow_x = (right - width).max(0.);
        self.scroll_x = self.scroll_x.clamp(0., self.overflow_x);
        if let Some(canvas) = layout.boxes.first_mut() {
            canvas.rect.w = right;
        }
        self.web.prepare_backgrounds(&self.url, &styles, &layout);
        if let Some(find) = &mut self.find {
            find.refresh(&layout);
        }
        let content_height = layout.document_height.max(height);
        let max_scroll = (content_height - height).max(0.0);
        if !self.loading {
            self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
        }
        self.content_height = content_height;
        self.layout = Some(layout);
        self.layout_key = key;
        self.jump_to_fragment();
    }
}

fn decode_fragment(value: &str) -> String {
    percent_decode(&value.replace('+', "%2B"))
}

fn title_for_url(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("arete://") {
        let name = rest.split(['/', '?', '#']).next().unwrap_or(rest);
        if !name.is_empty() {
            let mut chars = name.chars();
            if let Some(first) = chars.next() {
                return format!("{}{}", first.to_uppercase(), chars.as_str());
            }
        }
    }
    url.to_string()
}

#[derive(Debug, Default, Clone)]
pub struct AddressBar {
    pub focused: bool,
    pub text: String,
    pub select_all: bool,
    pub caret: usize,
}

pub struct Browser {
    pub provider: u8,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub closed: Vec<String>,
    pub address: AddressBar,
    pending: Vec<PendingFetch>,
    pending_sheets: Vec<PendingSheetFetch>,
    next_tab_id: TabId,
    next_nav_id: u64,
}

impl Browser {
    pub fn new(settings: &Settings) -> Self {
        let mut browser = Self {
            provider: settings.library.provider,
            tabs: Vec::new(),
            active: 0,
            closed: settings.library.closed.clone(),
            address: AddressBar::default(),
            pending: Vec::new(),
            pending_sheets: Vec::new(),
            next_tab_id: 0,
            next_nav_id: 0,
        };
        let initial: Vec<String> = if settings.tabs.is_empty() {
            vec![NEWTAB_URL.to_string()]
        } else {
            settings.tabs.clone()
        };
        for url in initial {
            let mut tab = browser.make_tab(&url);
            tab.pinned = browser.tabs.len() < settings.pinned_tabs;
            browser.tabs.push(tab);
        }
        browser.active = settings.active.min(browser.tabs.len() - 1);
        browser
    }

    fn make_tab(&mut self, url: &str) -> Tab {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let nav_id = self.alloc_nav();
        let mut tab = Tab::new(id, url);
        if tab.open(url, 0.0, nav_id) {
            self.pending.push(PendingFetch {
                tab_id: id,
                nav_id,
                url: url.to_string(),
                form: None,
            });
        }
        tab
    }

    fn alloc_nav(&mut self) -> u64 {
        self.next_nav_id += 1;
        self.next_nav_id
    }

    fn load_tab(&mut self, index: usize, url: &str, restore_scroll: f32) {
        let nav_id = self.alloc_nav();
        let (tab_id, needs_fetch) = {
            let tab = &mut self.tabs[index];
            let needs_fetch = tab.open(url, restore_scroll, nav_id);
            (tab.id, needs_fetch)
        };
        if needs_fetch {
            self.pending.push(PendingFetch {
                tab_id,
                nav_id,
                url: url.to_string(),
                form: None,
            });
        }
        self.queue_sheet_fetches(index);
    }

    /// Queue fetches for every external stylesheet in the tab's document that
    /// has not been requested yet.
    fn queue_sheet_fetches(&mut self, index: usize) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let mut queued = Vec::new();
        for fetch in &mut tab.sheet_fetches {
            if fetch.css.is_none() && !fetch.requested {
                fetch.requested = true;
                queued.push(PendingSheetFetch {
                    tab_id: tab.id,
                    doc_nav: tab.doc_nav,
                    url: fetch.url.clone(),
                });
            }
        }
        self.pending_sheets.extend(queued);
    }

    /// Hand over every queued stylesheet fetch.
    pub fn take_pending_sheet_fetches(&mut self) -> Vec<PendingSheetFetch> {
        std::mem::take(&mut self.pending_sheets)
    }

    #[cfg(test)]
    pub fn complete_stylesheet(
        &mut self,
        tab_id: TabId,
        doc_nav: u64,
        url: &str,
        result: Result<FetchResponse, NetworkError>,
    ) -> bool {
        self.apply_stylesheet(tab_id, doc_nav, url, parse_external_css(result))
    }

    /// Apply the worker's parsed sheet only to its original navigation.
    pub fn apply_stylesheet(
        &mut self,
        tab_id: TabId,
        doc_nav: u64,
        url: &str,
        sheet: Option<Stylesheet>,
    ) -> bool {
        let Some(index) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return false;
        };
        let tab = &mut self.tabs[index];
        if tab.doc_nav != doc_nav {
            return false;
        }
        let Some(fetch) = tab.sheet_fetches.iter_mut().find(|s| s.url == url) else {
            return false;
        };
        if fetch.css.is_some() {
            return false;
        }
        if let Some(sheet) = sheet {
            // Patch only this resource. Stylesheet clones share their Arc.
            if let Some(slots) = tab.sheet_slots.get(url) {
                for &slot in slots {
                    tab.sheets[slot].rules = sheet.rules.clone();
                }
            }
            fetch.css = Some(sheet);
        } else {
            fetch.css = Some(Stylesheet::default());
            if tab.sheet_fetches.iter().all(|f| f.css.is_some()) {
                tab.sheet_slots.clear();
                tab.sheets.retain(|s| !s.rules.is_empty());
            }
            return true;
        }
        if !tab.web.simple {
            tab.invalidate_layout();
        }
        true
    }

    /// Whether the tab still waits for this document navigation. The app
    /// scheduler uses this to cancel superseded network work.
    pub fn is_document_fetch_current(&self, tab_id: TabId, nav_id: u64) -> bool {
        self.tabs
            .iter()
            .find(|tab| tab.id == tab_id)
            .is_some_and(|tab| tab.pending_nav == Some(nav_id))
    }

    /// Whether the tab still needs this external stylesheet for the current
    /// document navigation.
    pub fn is_stylesheet_fetch_current(&self, tab_id: TabId, doc_nav: u64, url: &str) -> bool {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == tab_id) else {
            return false;
        };
        tab.doc_nav == doc_nav
            && tab
                .sheet_fetches
                .iter()
                .any(|sheet| sheet.url == url && sheet.css.is_none())
    }

    /// Hand over every queued network fetch. The caller is responsible for
    /// running them (off the UI thread) and reporting each result back via
    /// [`Browser::complete_fetch`].
    pub fn take_pending_fetches(&mut self) -> Vec<PendingFetch> {
        std::mem::take(&mut self.pending)
    }

    /// Apply a completed fetch. Returns `false` when the result is stale (the
    /// tab was closed or navigated elsewhere while the fetch was in flight).
    pub fn complete_fetch(
        &mut self,
        tab_id: TabId,
        nav_id: u64,
        result: Result<FetchResponse, NetworkError>,
    ) -> bool {
        let Some(tab) = self
            .tabs
            .iter()
            .find(|t| t.id == tab_id && t.pending_nav == Some(nav_id))
        else {
            return false;
        };
        self.install_page(tab_id, nav_id, *prepare_page(&tab.url, nav_id, result))
    }
    pub fn install_page(&mut self, tab_id: TabId, nav_id: u64, prepared: PreparedPage) -> bool {
        let Some(index) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return false;
        };
        let tab = &mut self.tabs[index];
        if tab.pending_nav != Some(nav_id) {
            return false;
        }
        tab.pending_nav = None;
        tab.loading = false;

        let PreparedPage {
            final_url,
            source,
            html_doc,
            doc,
            title,
            sheets,
            slots,
            fetches,
        } = prepared;
        tab.url = final_url.clone();
        if let Some(entry) = tab.history.get_mut(tab.history_index) {
            entry.url = final_url.clone();
        }
        tab.scroll_x = 0.;
        tab.overflow_x = 0.;
        tab.web = Web::default();
        tab.find = None;
        tab.doc = doc;
        tab.doc_nav = nav_id;
        tab.title = title;
        tab.sheets = sheets;
        tab.sheet_slots = slots;
        tab.sheet_fetches = fetches;
        tab.invalidate_layout();
        tab.content_height = 0.;
        tab.web.response = source;
        tab.web.html = html_doc;
        tab.web.fragment = final_url.split_once('#').map(|(_, f)| decode_fragment(f));
        self.queue_sheet_fetches(index);
        true
    }

    /// Replace, rather than append, a zero-delay redirect so Back returns to
    /// the referring page. Each hop gets its own navigation id and a fresh GET.
    pub fn follow_refresh(&mut self, nav: u64, scripting: bool) -> bool {
        let Some(index) = self.tabs.iter().position(|t| t.doc_nav == nav) else {
            return false;
        };
        let tab = &mut self.tabs[index];
        let Some(target) = tab.immediate_refresh(scripting) else {
            return false;
        };
        let count = tab.refresh_count;
        let retry = if !scripting
            && tab.immediate_refresh(true).is_none()
            && crate::library::origin(&target) == crate::library::origin(&tab.url)
        {
            Some(tab.url.clone())
        } else {
            None
        };
        if count >= arete_network::MAX_REDIRECTS {
            let error = NetworkError::TooManyRedirects("Too many page refreshes".into());
            let url = tab.url.clone();
            tab.render_html(&pages::network_error_page(&url, &error), &url, nav);
        } else {
            tab.history[tab.history_index] = HistoryEntry {
                url: target.clone(),
                scroll_y: 0.,
            };
            self.load_tab(index, &target, 0.);
            self.tabs[index].refresh_count = count + 1;
            self.tabs[index].script_retry = retry;
        }
        true
    }

    /// Stop the active tab's in-flight document load and show an honest
    /// "Load stopped" page. Returns `false` when nothing was loading.
    pub fn stop_loading(&mut self) -> bool {
        let nav_id = self.alloc_nav();
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return false;
        };
        if !tab.loading && tab.pending_nav.is_none() {
            return false;
        }
        tab.pending_nav = None;
        tab.loading = false;
        let url = tab.url.clone();
        let html = pages::stopped_page(&url);
        tab.render_html(&html, &url, nav_id);
        true
    }

    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn active_urls(&self) -> Vec<String> {
        self.tabs.iter().map(|t| t.url.clone()).collect()
    }

    pub fn ensure_active_layout(&mut self, renderer: &mut Renderer, vp_w: f32, vp_h: f32) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.ensure_layout(renderer.font_system_mut(), vp_w, vp_h);
        }
    }

    pub fn link_at(&self, x: f32, y: f32, vp: &Rect) -> Option<String> {
        let tab = self.tabs.get(self.active)?;
        let layout = tab.layout.as_ref()?;
        let px = x - vp.x + tab.scroll_x;
        let py = y - vp.y + tab.scroll_y;
        for link in layout.links.iter().rev() {
            if !link.href.is_empty() && link.rect.contains(px, py) {
                let resolved = link_destination(&tab.url, &link.href);
                if pages::is_http_url(&resolved)
                    || (tab.url.starts_with("arete://")
                        && (resolved.starts_with("arete://") || resolved.starts_with("action:")))
                    || (!tab.web.html && (resolved == NEWTAB_URL || resolved == "action:save"))
                {
                    return Some(resolved);
                }
            }
        }
        None
    }

    pub fn set_hover(&mut self, href: Option<String>) -> bool {
        if let Some(tab) = self.tabs.get_mut(self.active)
            && tab.hover_href != href
        {
            tab.hover_href = href;
            return true;
        }
        false
    }

    pub fn scroll_by(&mut self, dy: f32, vp_h: f32) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            let max = (tab.content_height - vp_h).max(0.0);
            tab.scroll_y = (tab.scroll_y + dy).clamp(0.0, max);
        }
    }

    // ---- Navigation -------------------------------------------------------

    pub fn navigate(&mut self, input: &str) {
        let url = normalize_with_provider(input, self.provider);
        self.go(url);
    }

    pub fn go(&mut self, url: String) {
        self.visit(url, true);
    }
    fn visit(&mut self, url: String, allow_fragment: bool) {
        let index = self.active;
        let restore_scroll = {
            let tab = &mut self.tabs[index];
            tab.history[tab.history_index].scroll_y = tab.scroll_y;
            if url == tab.url {
                // A same-address reload is not a new history branch.
                tab.scroll_y
            } else {
                tab.history.truncate(tab.history_index + 1);
                tab.history.push(HistoryEntry {
                    url: url.clone(),
                    scroll_y: 0.0,
                });
                tab.history_index = tab.history.len() - 1;
                0.0
            }
        };
        if !allow_fragment || !self.tabs[index].local_navigation(&url, None) {
            self.load_tab(index, &url, restore_scroll);
        }
        self.address.focused = false;
        self.address.select_all = false;
    }

    pub fn retry_with_scripts(&mut self) {
        let i = self.active;
        let tab = &mut self.tabs[i];
        if let Some(url) = tab.script_retry.take()
            && crate::library::origin(&url) == crate::library::origin(&tab.url)
        {
            tab.history[tab.history_index] = HistoryEntry {
                url: url.clone(),
                scroll_y: 0.,
            };
            self.load_tab(i, &url, 0.);
        } else {
            self.reload();
        }
    }

    pub fn open_panel(&mut self, url: &str) {
        let source = self.active_tab().id;
        self.new_tab(url);
        self.tabs[self.active].opener = Some(source);
    }

    pub fn leave_panel(&mut self) {
        let i = self.active;
        if self.tabs[i].opener.is_some() || self.tabs[i].history_index == 0 {
            self.close_tab(i);
        } else {
            self.back();
        }
    }

    pub fn back(&mut self) {
        if self.active_tab().history_index == 0 && self.active_tab().opener.is_some() {
            self.close_tab(self.active);
            return;
        }
        let index = self.active;
        let entry = {
            let tab = &mut self.tabs[index];
            if tab.history_index == 0 {
                return;
            }
            tab.history[tab.history_index].scroll_y = tab.scroll_y;
            tab.history_index -= 1;
            tab.history[tab.history_index].clone()
        };
        if !self.tabs[index].local_navigation(&entry.url, Some(entry.scroll_y)) {
            self.load_tab(index, &entry.url, entry.scroll_y);
        }
        self.address.focused = false;
        self.address.select_all = false;
    }

    pub fn forward(&mut self) {
        let index = self.active;
        let entry = {
            let tab = &mut self.tabs[index];
            if tab.history_index + 1 >= tab.history.len() {
                return;
            }
            tab.history[tab.history_index].scroll_y = tab.scroll_y;
            tab.history_index += 1;
            tab.history[tab.history_index].clone()
        };
        if !self.tabs[index].local_navigation(&entry.url, Some(entry.scroll_y)) {
            self.load_tab(index, &entry.url, entry.scroll_y);
        }
        self.address.focused = false;
        self.address.select_all = false;
    }

    pub fn reload(&mut self) {
        let index = self.active;
        let url = self.tabs[index].url.clone();
        let scroll = self.tabs[index].scroll_y;
        self.load_tab(index, &url, scroll);
    }

    pub fn follow_link(&mut self, href: &str) {
        let base = self.tabs[self.active].url.clone();
        let target = resolve_href(&base, href);
        self.go(target);
    }

    pub fn submit(&mut self, url: String, form: Option<String>) {
        self.visit(url, false);
        let tab = self.active_tab().id;
        if let Some(job) = self.pending.last_mut()
            && job.tab_id == tab
        {
            job.form = form;
        }
    }

    pub fn toggle_pinned(&mut self, index: usize) {
        let active = self.active_tab().id;
        let mut tab = self.tabs.remove(index);
        tab.pinned = !tab.pinned;
        let boundary = self.tabs.iter().take_while(|t| t.pinned).count();
        self.tabs.insert(boundary, tab);
        self.active = self.tabs.iter().position(|t| t.id == active).unwrap();
    }

    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from == to || self.tabs[from].pinned != self.tabs[to].pinned {
            return;
        }
        let active = self.active_tab().id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self.tabs.iter().position(|t| t.id == active).unwrap();
    }

    pub fn suspend_background(&mut self, startup: bool) {
        let mut keep: Vec<_> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(i, t)| *i != self.active && !t.suspended && pages::is_http_url(&t.url))
            .map(|(i, t)| (t.last_used, i))
            .collect();
        keep.sort_unstable_by(|a, b| b.cmp(a));
        for (rank, (last, i)) in keep.into_iter().enumerate() {
            let tab = &mut self.tabs[i];
            if !startup && (tab.web.dirty || (rank < 4 && last.elapsed().as_secs() < 300)) {
                continue;
            }
            tab.web = Web::default();
            tab.find = None;
            tab.pending_nav = None;
            tab.loading = false;
            tab.doc_nav = 0;
            tab.doc = Document::new();
            tab.sheet_fetches.clear();
            tab.sheets.clear();
            tab.sheet_slots.clear();
            tab.invalidate_layout();
            tab.suspended = true;
            if startup {
                tab.title = tab.url.clone();
            }
        }
    }

    pub fn wake_active(&mut self) {
        self.tabs[self.active].last_used = std::time::Instant::now();
        if self.active_tab().suspended {
            self.reload();
        }
    }

    // ---- Tabs -------------------------------------------------------------

    pub fn new_tab(&mut self, url: &str) {
        let tab = self.make_tab(url);
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.unfocus_address();
    }

    pub fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.unfocus_address();
        if self.tabs.len() == 1 {
            self.closed.push(self.tabs[0].url.clone());
            let replacement = self.make_tab(NEWTAB_URL);
            self.tabs[0] = replacement;
            self.active = 0;
            return;
        }
        let removed = self.tabs.remove(index);
        for tab in &mut self.tabs {
            if tab.opener == Some(removed.id) {
                tab.opener = removed.opener;
            }
        }
        if self.active == index
            && let Some(id) = removed.opener
            && let Some(pos) = self.tabs.iter().position(|t| t.id == id)
        {
            self.closed.push(removed.url);
            self.active = pos;
            return;
        }
        self.closed.push(removed.url);
        if index < self.active {
            self.active -= 1;
        } else if index == self.active && self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
    }

    pub fn reopen_closed(&mut self) {
        if let Some(url) = self.closed.pop() {
            self.new_tab(&url);
        }
    }

    pub fn select_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
            self.unfocus_address();
        }
    }

    pub fn cycle_tab(&mut self, delta: isize) {
        let n = self.tabs.len() as isize;
        if n == 0 {
            return;
        }
        self.active = (self.active as isize + delta).rem_euclid(n) as usize;
        self.unfocus_address();
    }

    pub fn select_tab_number(&mut self, number: usize) {
        if number == 9 {
            if !self.tabs.is_empty() {
                self.select_tab(self.tabs.len() - 1);
            }
        } else if number >= 1 && number <= self.tabs.len() {
            self.select_tab(number - 1);
        }
    }

    /// Open a tab without changing the active tab (middle-click behavior).
    pub fn new_background_tab(&mut self, url: &str) {
        let tab = self.make_tab(url);
        self.tabs.push(tab);
    }

    // ---- Address bar ------------------------------------------------------

    pub fn focus_address(&mut self, select_all: bool) {
        self.address.focused = true;
        self.address.text = self.tabs[self.active].url.clone();
        self.address.caret = self.address.text.len();
        self.address.select_all = select_all;
    }

    pub fn unfocus_address(&mut self) {
        self.address.focused = false;
        self.address.select_all = false;
    }

    pub fn address_type(&mut self, text: &str) {
        if !self.address.focused {
            return;
        }
        if self.address.select_all {
            self.address.text.clear();
            self.address.select_all = false;
            self.address.caret = 0;
        }
        let at = self.address.caret.min(self.address.text.len());
        self.address.text.insert_str(at, text);
        self.address.caret = at + text.len();
    }

    pub fn address_backspace(&mut self) {
        if !self.address.focused {
            return;
        }
        if self.address.select_all {
            self.address.text.clear();
            self.address.select_all = false;
            self.address.caret = 0;
            return;
        }
        if let Some((idx, _)) = self.address.text[..self.address.caret]
            .char_indices()
            .next_back()
        {
            self.address.text.remove(idx);
            self.address.caret = idx;
        }
    }

    pub fn address_select_all(&mut self) {
        if self.address.focused {
            self.address.select_all = true;
        }
    }

    pub fn commit_address(&mut self) {
        let text = self.address.text.trim().to_string();
        if text.is_empty() {
            self.unfocus_address();
            return;
        }
        self.navigate(&text);
    }

    pub fn cancel_address(&mut self) {
        self.unfocus_address();
    }
}

// ---------------------------------------------------------------------------
// URL handling
// ---------------------------------------------------------------------------

/// Turn address-bar input into a URL: internal pages pass through, schemes are
/// preserved (so unsupported ones get an honest error page), host-like input
/// becomes https, everything else becomes an HTTPS search.
#[cfg(test)]
pub fn normalize_url(input: &str) -> String {
    normalize_with_provider(input, 0)
}
fn normalize_with_provider(input: &str, provider: u8) -> String {
    let t = input.trim();
    if t.is_empty() {
        return NEWTAB_URL.to_string();
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("arete://search?")
        && let Some(q) = query_param(t, "q")
    {
        return search_url(&q, provider);
    }
    if lower.starts_with("arete://") {
        return format!("arete://{}", &t[8..]);
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return t.to_string();
    }
    if lower.starts_with("arete:") {
        return format!("arete://{}", t[6..].trim_start_matches('/'));
    }
    if has_scheme(t) {
        return t.to_string();
    }
    let authority = t.split(['/', '?', '#']).next().unwrap_or_default();
    if !t.chars().any(char::is_whitespace)
        && (looks_like_host(authority) || authority.starts_with('['))
    {
        return format!("https://{t}");
    }
    search_url(t, provider)
}

fn search_url(t: &str, provider: u8) -> String {
    // Choose a different provider only on an explicit prefix. Never forward
    // failed requests to another search service automatically.
    if let Some((prefix, query)) = t.split_once(char::is_whitespace) {
        let query = query.trim();
        if !query.is_empty() {
            let destination = match prefix {
                "!b" => Some("https://www.bing.com/search?q="),
                "!w" => Some("https://en.wikipedia.org/w/index.php?search="),
                "!g" => Some("https://www.google.com/search?q="),
                _ => None,
            };
            if let Some(destination) = destination {
                return format!("{destination}{}", percent_encode(query));
            }
        }
    }
    let base = match provider {
        1 => "https://www.bing.com/search?q=",
        2 => "https://www.google.com/search?q=",
        3 => "https://en.wikipedia.org/w/index.php?search=",
        _ => "https://html.duckduckgo.com/html/?q=",
    };
    format!("{base}{}", percent_encode(t))
}

fn has_scheme(s: &str) -> bool {
    if let Some((scheme, _)) = s.split_once("://") {
        return !scheme.is_empty()
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    }
    false
}

fn looks_like_host(t: &str) -> bool {
    if t.chars().any(char::is_whitespace)
        || t.contains('/')
        || t.starts_with('.')
        || t.ends_with('.')
    {
        return false;
    }
    let host = match t.split_once(':') {
        Some((h, port)) => {
            if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
            h
        }
        None => t,
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        return true;
    }
    match parts.split_last() {
        Some((tld, labels)) => {
            !labels.is_empty()
                && labels.iter().all(|l| !l.is_empty())
                && tld.len() >= 2
                && tld.chars().all(|c| c.is_ascii_alphabetic())
        }
        None => false,
    }
}

// The configured HTML search provider sometimes wraps an HTTPS result
// in a tracking redirect. Show the real target on hover and go straight
// to it. Never treat an arbitrary site's query parameter as a destination.
fn link_destination(base: &str, href: &str) -> String {
    let resolved = resolve_href(base, href);
    if base.starts_with("https://html.duckduckgo.com/html/")
        && let Ok(wrapper) = Url::parse(&resolved)
        && wrapper.scheme() == "https"
        && wrapper.host_str() == Some("duckduckgo.com")
        && wrapper.path() == "/l/"
        && wrapper.port().is_none()
        && let Some((_, value)) = wrapper.query_pairs().find(|(key, _)| key == "uddg")
        && let Ok(url) = Url::parse(&value)
        && url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && arete_network::validate_url(url.as_str()).is_ok()
    {
        return url.into();
    }
    resolved
}

pub fn resolve_href(base: &str, href: &str) -> String {
    let href = href.trim();
    if href.is_empty() {
        return base.to_string();
    }
    if let Ok(base) = Url::parse(base)
        && let Ok(url) = base.join(href)
    {
        return url.to_string();
    }
    if href.starts_with("arete:") || has_scheme(href) {
        return href.to_string();
    }
    let Some((scheme, rest)) = base.split_once("://") else {
        return href.to_string();
    };
    if let Some(stripped) = href.strip_prefix("//") {
        return format!("{scheme}://{stripped}");
    }
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let origin = format!("{scheme}://{authority}");
    if href.starts_with('/') {
        return format!("{origin}{href}");
    }
    if href.starts_with('#') {
        let no_frag = base.split('#').next().unwrap_or(base);
        return format!("{no_frag}{href}");
    }
    let dir = match path.rfind('/') {
        Some(i) => &path[..=i],
        None => "/",
    };
    format!("{origin}{dir}{href}")
}

pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn percent_decode(s: &str) -> String {
    fn hex(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn query_param(url: &str, key: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    let query = query.split('#').next().unwrap_or(query);
    for pair in query.split('&') {
        let (k, v) = match pair.split_once('=') {
            Some(kv) => kv,
            None => (pair, ""),
        };
        if k == key {
            return Some(percent_decode(v));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn immediate_refresh_replaces_a_result_interstitial_and_obeys_script_policy() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("https://search.example/query");
        b.navigate("https://search.example/redirect");
        let job = b.take_pending_fetches().pop().unwrap();
        let html = "<body><noscript><meta http-equiv='Refresh' content='0;URL=https://other.example/article?a=1&amp;b=2'></noscript></body>";
        let response = html_response(&job.url, &job.url, 200, "text/html", html);
        b.complete_fetch(job.tab_id, job.nav_id, Ok(response));
        assert!(!b.follow_refresh(job.nav_id, true));
        assert!(b.follow_refresh(job.nav_id, false));
        let next = b.take_pending_fetches().remove(0);
        assert_eq!(next.url, "https://other.example/article?a=1&b=2");
        assert!(next.form.is_none());
        assert!(!b.follow_refresh(job.nav_id, false));
        b.back();
        assert_eq!(b.active_tab().url, "https://search.example/query");
        b.forward();
        assert_eq!(b.active_tab().url, next.url);
    }

    #[test]
    fn refresh_rejects_unsafe_destinations_and_stops_loops() {
        let mut b = Browser::new(&Settings::default());
        for target in [
            "http://other.example",
            "arete://settings",
            "javascript:void(0)",
            "https://user:pw@other.example",
        ] {
            b.navigate("https://example.org/");
            let job = b.take_pending_fetches().pop().unwrap();
            let html = format!("<meta http-equiv=refresh content='0; url={target}'>");
            let response = html_response(&job.url, &job.url, 200, "text/html", &html);
            b.complete_fetch(job.tab_id, job.nav_id, Ok(response));
            assert!(!b.follow_refresh(job.nav_id, false), "{target}");
        }
        b.reload();
        for n in 0..=arete_network::MAX_REDIRECTS {
            let job = b.take_pending_fetches().pop().unwrap();
            let html = format!("<meta http-equiv=refresh content='0; url=/step{n}'>");
            let response = html_response(&job.url, &job.url, 200, "text/html", &html);
            b.complete_fetch(job.tab_id, job.nav_id, Ok(response));
            assert!(b.follow_refresh(job.nav_id, false));
        }
        assert!(b.take_pending_fetches().is_empty());
        assert_eq!(b.active_tab().title, "Too many redirects");
    }

    #[test]
    fn pin_move_suspend_and_restore_preserve_tab_identity() {
        let mut b = Browser::new(&Settings::default());
        b.new_tab("https://example.org/");
        let site = b.active_tab().id;
        b.toggle_pinned(1);
        assert_eq!(b.active, 0);
        b.new_tab("arete://welcome");
        let current = b.active_tab().id;
        b.move_tab(2, 1);
        assert_eq!(b.active_tab().id, current);
        b.move_tab(1, 0);
        assert_eq!(b.tabs[0].id, site);
        b.suspend_background(true);
        assert!(b.tabs[0].suspended);
        let old = b.take_pending_fetches().remove(0);
        assert!(!b.is_document_fetch_current(site, old.nav_id));
        b.select_tab(0);
        b.wake_active();
        let fresh = b.take_pending_fetches().remove(0);
        assert!(b.is_document_fetch_current(site, fresh.nav_id));
        assert_ne!(old.nav_id, fresh.nav_id);
    }

    #[test]
    fn form_submits_checked_named_controls_and_rejects_cross_origin_post() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("https://example.com/start");
        let fetch = b.take_pending_fetches().remove(0);
        let response = html_response(
            &fetch.url,
            &fetch.url,
            200,
            "text/html",
            "<form action='/result'><input name=q value='tea &amp; cake'><input type=checkbox name=x checked><input type=checkbox name=skip><button id='submit'>Go</button></form>",
        );
        b.complete_fetch(fetch.tab_id, fetch.nav_id, Ok(response));
        let tab = &mut b.tabs[0];
        let id = tab.doc.get_element_by_id("submit").unwrap();
        assert_eq!(
            tab.form_data(id).unwrap(),
            (
                "https://example.com/result?q=tea+%26+cake&x=on".into(),
                None
            )
        );
        let f = tab.doc.find_first_element("form").unwrap();
        tab.doc.set_attr(f, "method", "post");
        assert_eq!(
            tab.form_data(id).unwrap().1.as_deref(),
            Some("q=tea+%26+cake&x=on")
        );
        tab.doc.set_attr(f, "action", "https://other.example/");
        assert!(tab.form_data(id).is_err());
    }

    #[test]
    fn explicit_search_provider_encodes_the_entire_query() {
        assert_eq!(
            normalize_url("!b  rust & C++"),
            "https://www.bing.com/search?q=rust%20%26%20C%2B%2B"
        );
        assert_eq!(
            normalize_url("!w DOM"),
            "https://en.wikipedia.org/w/index.php?search=DOM"
        );
        assert_eq!(
            normalize_url("!g example.com"),
            "https://www.google.com/search?q=example.com"
        );
        assert_eq!(
            normalize_url("https://example.org/?q=!b"),
            "https://example.org/?q=!b"
        );
    }

    #[test]
    fn configured_provider_respects_urls_and_overrides() {
        let mut settings = Settings::default();
        settings.library.provider = 2;
        let mut b = Browser::new(&settings);
        b.navigate("rust & css");
        assert_eq!(
            b.active_tab().url,
            "https://www.google.com/search?q=rust%20%26%20css"
        );
        b.navigate("!w Rust");
        assert_eq!(
            b.active_tab().url,
            "https://en.wikipedia.org/w/index.php?search=Rust"
        );
        b.navigate("https://html.duckduckgo.com/html/?q=a");
        assert_eq!(b.active_tab().url, "https://html.duckduckgo.com/html/?q=a");
    }
    #[test]
    fn normalize_various_inputs() {
        assert_eq!(normalize_url(""), NEWTAB_URL);
        assert_eq!(normalize_url("  arete://welcome "), "arete://welcome");
        assert_eq!(normalize_url("example.com"), "https://example.com");
        assert_eq!(
            normalize_url("example.com/a?foo=1"),
            "https://example.com/a?foo=1"
        );
        assert_eq!(
            normalize_url("https://example.com/a"),
            "https://example.com/a"
        );
        assert_eq!(normalize_url("HTTP://example.com"), "HTTP://example.com");
        assert_eq!(normalize_url("ftp://example.com/x"), "ftp://example.com/x");
        assert_eq!(normalize_url("localhost:8080"), "https://localhost:8080");
        assert_eq!(
            normalize_url("hello world"),
            "https://html.duckduckgo.com/html/?q=hello%20world"
        );
        assert_eq!(normalize_url("arete:welcome"), "arete://welcome");
    }

    #[test]
    fn resolve_relative_links() {
        assert_eq!(
            resolve_href("https://example.com/a/b.html", "c.html"),
            "https://example.com/a/c.html"
        );
        assert_eq!(
            resolve_href("https://example.com/a/b.html", "/root.html"),
            "https://example.com/root.html"
        );
        assert_eq!(
            resolve_href("https://example.com/a", "//cdn.example.net/x.js"),
            "https://cdn.example.net/x.js"
        );
        assert_eq!(
            resolve_href("arete://newtab", "arete://welcome"),
            "arete://welcome"
        );
        assert_eq!(
            resolve_href("https://example.com/a/b.html#top", "#sec"),
            "https://example.com/a/b.html#sec"
        );
    }

    #[test]
    fn percent_roundtrip_and_query() {
        let enc = percent_encode("rust browser & more?");
        assert_eq!(enc, "rust%20browser%20%26%20more%3F");
        assert_eq!(percent_decode(&enc), "rust browser & more?");
        assert_eq!(
            query_param("arete://search?q=rust+browser&x=1", "q").as_deref(),
            Some("rust browser")
        );
        assert_eq!(query_param("arete://newtab", "q"), None);
    }

    #[test]
    fn home_search_result_history_preserves_forward_on_same_url_reload() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("rust & css");
        let result = b.active_tab().url.clone();
        let finish = |b: &mut Browser| {
            let job = b.take_pending_fetches().pop().unwrap();
            let page = html_response(
                &job.url,
                &job.url,
                200,
                "text/html",
                "<title>Results</title>",
            );
            assert!(b.complete_fetch(job.tab_id, job.nav_id, Ok(page)));
        };
        finish(&mut b);
        b.navigate("https://example.org/article");
        let stale = b.take_pending_fetches().pop().unwrap();
        b.back();
        assert_eq!(b.active_tab().url, result);
        finish(&mut b);
        b.back();
        assert_eq!(b.active_tab().url, NEWTAB_URL);
        assert!(!b.active_tab().loading);
        assert!(!b.complete_fetch(stale.tab_id, stale.nav_id, Err(NetworkError::Cancelled)));
        b.forward();
        finish(&mut b);
        b.navigate("rust & css");
        finish(&mut b);
        assert!(b.active_tab().can_forward());
        b.forward();
        assert_eq!(b.active_tab().url, "https://example.org/article");
        assert_eq!(b.active_tab().history.len(), 3);
    }

    #[test]
    fn tab_history_back_forward() {
        let mut b = Browser::new(&Settings::default());
        assert_eq!(b.tabs.len(), 1);
        assert_eq!(b.active_urls(), vec!["arete://newtab".to_string()]);
        assert!(!b.active_tab().can_back());

        b.navigate("arete://welcome");
        assert_eq!(b.active_tab().url, "arete://welcome");
        assert!(b.active_tab().can_back());
        assert!(!b.active_tab().can_forward());

        b.navigate("arete://engine");
        assert_eq!(b.active_tab().url, "arete://engine");
        assert_eq!(b.active_tab().title, "Welcome");

        b.back();
        assert_eq!(b.active_tab().url, "arete://welcome");
        assert!(b.active_tab().can_forward());
        b.back();
        assert_eq!(b.active_tab().url, "arete://newtab");
        assert!(!b.active_tab().can_back());

        b.forward();
        assert_eq!(b.active_tab().url, "arete://welcome");

        // New navigation truncates forward history.
        b.navigate("arete://engine");
        assert!(!b.active_tab().can_forward());
    }

    #[test]
    fn tab_lifecycle() {
        let mut b = Browser::new(&Settings::default());
        b.new_tab("arete://welcome");
        b.new_tab("arete://engine");
        assert_eq!(b.tabs.len(), 3);
        assert_eq!(b.active, 2);

        b.close_tab(2);
        assert_eq!(b.tabs.len(), 2);
        assert_eq!(b.active, 1);
        assert_eq!(b.active_tab().url, "arete://welcome");

        b.cycle_tab(-1);
        assert_eq!(b.active, 0);
        b.cycle_tab(-1);
        assert_eq!(b.active, 1);

        b.close_tab(1);
        b.close_tab(0);
        assert_eq!(b.tabs.len(), 1);
        assert_eq!(b.active_tab().url, "arete://newtab");

        b.reopen_closed();
        assert_eq!(b.tabs.len(), 2);
        assert_eq!(b.active_tab().url, "arete://newtab");

        b.reopen_closed();
        assert_eq!(b.tabs.len(), 3);
        assert_eq!(b.active_tab().url, "arete://welcome");
    }

    #[test]
    fn address_bar_editing() {
        let mut b = Browser::new(&Settings::default());
        b.focus_address(true);
        assert!(b.address.focused);
        assert_eq!(b.address.text, "arete://newtab");
        assert!(b.address.select_all);

        b.address_type("x");
        assert_eq!(b.address.text, "x");
        assert!(!b.address.select_all);

        b.address_type("y");
        assert_eq!(b.address.text, "xy");
        b.address_backspace();
        assert_eq!(b.address.text, "x");

        b.address.text.clear();
        b.address_type("arete://engine");
        b.commit_address();
        assert!(!b.address.focused);
        assert_eq!(b.active_tab().url, "arete://engine");
    }

    pub(super) fn html_response(
        requested: &str,
        final_url: &str,
        status: u16,
        content_type: &str,
        body: &str,
    ) -> FetchResponse {
        FetchResponse {
            requested_url: requested.to_string(),
            final_url: final_url.to_string(),
            status,
            headers: if content_type.is_empty() {
                Vec::new()
            } else {
                vec![("content-type".to_string(), content_type.to_string())]
            },
            body: body.as_bytes().to_vec(),
        }
    }

    #[test]
    fn http_navigation_queues_fetch_and_shows_loading_state() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("example.com");
        let tab = b.active_tab();
        assert_eq!(tab.url, "https://example.com");
        assert!(tab.loading);
        assert_eq!(tab.title, "Loading");
        let mut pending = b.take_pending_fetches();
        assert_eq!(pending.len(), 1);
        let fetch = pending.remove(0);
        assert_eq!(fetch.url, "https://example.com");
        assert_eq!(fetch.tab_id, b.active_tab().id);
        assert!(b.take_pending_fetches().is_empty());

        // Navigating to an internal page cancels the pending load.
        b.navigate("arete://welcome");
        assert!(!b.active_tab().loading);
        assert_eq!(b.active_tab().title, "Welcome");
        assert!(b.take_pending_fetches().is_empty());
    }

    #[test]
    fn fetch_completion_renders_html_and_redirected_url() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("https://example.com/old");
        let fetch = b.take_pending_fetches().remove(0);
        let response = html_response(
            "https://example.com/old",
            "https://example.com/new",
            200,
            "text/html; charset=utf-8",
            "<html><head><title>Fetched</title></head><body><p>hello</p></body></html>",
        );
        assert!(b.complete_fetch(fetch.tab_id, fetch.nav_id, Ok(response)));
        let tab = b.active_tab();
        assert!(!tab.loading);
        assert_eq!(tab.title, "Fetched");
        assert_eq!(tab.url, "https://example.com/new");
        assert_eq!(
            tab.history[tab.history_index].url,
            "https://example.com/new"
        );
        assert!(b.take_pending_fetches().is_empty());

        // A missing Content-Type is parsed as HTML.
        b.navigate("https://example.com/no-type");
        let fetch = b.take_pending_fetches().remove(0);
        let response = html_response(
            &fetch.url,
            &fetch.url,
            200,
            "",
            "<title>Sniffed</title><p>body</p>",
        );
        assert!(b.complete_fetch(fetch.tab_id, fetch.nav_id, Ok(response)));
        assert_eq!(b.active_tab().title, "Sniffed");
    }

    #[test]
    fn fetch_completion_renders_honest_http_and_network_error_pages() {
        let mut b = Browser::new(&Settings::default());

        b.navigate("https://example.com/missing");
        let fetch = b.take_pending_fetches().remove(0);
        let response = html_response(
            "https://example.com/missing",
            "https://example.com/missing",
            404,
            "text/html",
            "<h1>server body</h1>",
        );
        assert!(b.complete_fetch(fetch.tab_id, fetch.nav_id, Ok(response)));
        assert!(!b.active_tab().loading);
        assert_eq!(b.active_tab().title, "HTTP 404");
        assert_eq!(b.active_tab().url, "https://example.com/missing");

        b.navigate("https://example.com/data.bin");
        let fetch = b.take_pending_fetches().remove(0);
        let response = html_response(
            "https://example.com/data.bin",
            "https://example.com/data.bin",
            200,
            "application/pdf",
            "%PDF",
        );
        assert!(b.complete_fetch(fetch.tab_id, fetch.nav_id, Ok(response)));
        assert_eq!(b.active_tab().title, "Unsupported content type");
        assert_eq!(b.active_tab().url, "https://example.com/data.bin");

        b.navigate("https://example.com/timeout");
        let fetch = b.take_pending_fetches().remove(0);
        assert!(b.complete_fetch(
            fetch.tab_id,
            fetch.nav_id,
            Err(NetworkError::Timeout("took too long".to_string()))
        ));
        assert!(!b.active_tab().loading);
        assert_eq!(b.active_tab().title, "Connection timed out");
        assert_eq!(b.active_tab().url, "https://example.com/timeout");
    }

    #[test]
    fn stale_and_unknown_fetch_results_are_ignored() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("https://example.com/a");
        let first = b.take_pending_fetches().remove(0);
        b.navigate("https://example.com/b");
        let second = b.take_pending_fetches().remove(0);
        assert_ne!(first.nav_id, second.nav_id);
        assert_eq!(first.url, "https://example.com/a");
        assert_eq!(second.url, "https://example.com/b");

        let stale = html_response(
            &first.url,
            &first.url,
            200,
            "text/html",
            "<title>Stale</title>",
        );
        assert!(!b.complete_fetch(first.tab_id, first.nav_id, Ok(stale)));
        assert_eq!(b.active_tab().url, "https://example.com/b");
        assert!(b.active_tab().loading);

        assert!(!b.complete_fetch(
            9999,
            second.nav_id,
            Err(NetworkError::Dns("missing".to_string()))
        ));
        let current = html_response(
            &second.url,
            &second.url,
            200,
            "text/html",
            "<title>Current</title>",
        );
        assert!(b.complete_fetch(second.tab_id, second.nav_id, Ok(current)));
        assert_eq!(b.active_tab().title, "Current");
        assert!(!b.active_tab().loading);

        // Recycling the last tab mints a new tab id, so late results are stale.
        b.navigate("https://example.com/c");
        let third = b.take_pending_fetches().remove(0);
        let old_id = b.active_tab().id;
        b.close_tab(0);
        assert_ne!(b.active_tab().id, old_id);
        let late = html_response(
            &third.url,
            &third.url,
            200,
            "text/html",
            "<title>Late</title>",
        );
        assert!(!b.complete_fetch(third.tab_id, third.nav_id, Ok(late)));
        assert_eq!(b.active_tab().url, NEWTAB_URL);
    }

    #[test]
    fn external_stylesheets_are_queued_and_applied() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("https://example.com/dir/page.html");
        let fetch = b.take_pending_fetches().remove(0);
        let response = html_response(
            &fetch.url,
            &fetch.url,
            200,
            "text/html",
            "<head><style>p { color: #00ff00 }</style>\
             <link rel='stylesheet' href='site.css'>\
             <link rel='stylesheet' href='/root.css'>\
             <link rel='stylesheet' href='site.css'></head>\
             <body><p>hello</p></body>",
        );
        assert!(b.complete_fetch(fetch.tab_id, fetch.nav_id, Ok(response)));
        let sheets = b.take_pending_sheet_fetches();
        assert_eq!(
            sheets.len(),
            2,
            "duplicates and non-http sheets must be skipped"
        );
        assert_eq!(sheets[0].url, "https://example.com/dir/site.css");
        assert_eq!(sheets[1].url, "https://example.com/root.css");

        let css = html_response(
            &sheets[0].url,
            &sheets[0].url,
            200,
            "text/css; charset=utf-8",
            "p { color: #0000ff }",
        );
        assert!(b.complete_stylesheet(
            sheets[0].tab_id,
            sheets[0].doc_nav,
            &sheets[0].url,
            Ok(css)
        ));
        assert!(
            b.active_tab().layout.is_none(),
            "layout cache must be invalidated"
        );

        // The external sheet comes after the inline sheet in document order and
        // therefore overrides it (equal specificity).
        let tab = b.active_tab();
        let styles = arete_css::compute_document(&tab.doc, &tab.sheets, 1000.0);
        let p = tab
            .doc
            .descendants(tab.doc.root())
            .into_iter()
            .find(|id| tab.doc.element_name(*id) == Some("p"))
            .expect("p element");
        assert_eq!(
            styles.get(p).map(|s| s.color),
            Some(arete_types::Color::rgb(0, 0, 255))
        );

        // Re-applying the same sheet is ignored.
        let duplicate = html_response(
            &sheets[0].url,
            &sheets[0].url,
            200,
            "text/css",
            "p { color: #ff0000 }",
        );
        assert!(!b.complete_stylesheet(
            sheets[0].tab_id,
            sheets[0].doc_nav,
            &sheets[0].url,
            Ok(duplicate)
        ));

        // Unknown tabs, stale documents and unknown sheet URLs are rejected.
        assert!(!b.complete_stylesheet(
            9999,
            sheets[0].doc_nav,
            &sheets[0].url,
            Err(NetworkError::Timeout("t".to_string()))
        ));
        assert!(!b.complete_stylesheet(
            sheets[1].tab_id,
            sheets[0].doc_nav + 100,
            &sheets[1].url,
            Err(NetworkError::Timeout("t".to_string()))
        ));
        assert!(!b.complete_stylesheet(
            sheets[1].tab_id,
            sheets[1].doc_nav,
            "https://example.com/unknown.css",
            Err(NetworkError::Timeout("t".to_string()))
        ));
    }

    #[test]
    fn failed_or_wrong_type_stylesheets_are_not_applied() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("https://example.com/");
        let fetch = b.take_pending_fetches().remove(0);
        let response = html_response(
            &fetch.url,
            &fetch.url,
            200,
            "text/html",
            "<link rel='stylesheet' href='a.css'><link rel='stylesheet' href='b.css'><p>x</p>",
        );
        assert!(b.complete_fetch(fetch.tab_id, fetch.nav_id, Ok(response)));
        let sheets = b.take_pending_sheet_fetches();
        assert_eq!(sheets.len(), 2);

        // HTTP failure still resolves the request so the page is not left waiting.
        assert!(b.complete_stylesheet(
            sheets[0].tab_id,
            sheets[0].doc_nav,
            &sheets[0].url,
            Err(NetworkError::Timeout("t".to_string()))
        ));
        // A 200 response with a non-CSS content type is rejected.
        let wrong_type = html_response(
            &sheets[1].url,
            &sheets[1].url,
            200,
            "text/html",
            "p { color: #ff0000 }",
        );
        assert!(b.complete_stylesheet(
            sheets[1].tab_id,
            sheets[1].doc_nav,
            &sheets[1].url,
            Ok(wrong_type)
        ));
        assert!(b.active_tab().sheets.is_empty());
        assert!(b.take_pending_sheet_fetches().is_empty());
    }

    #[test]
    fn navigating_away_discards_old_stylesheet_results() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("https://example.com/one");
        let fetch = b.take_pending_fetches().remove(0);
        let response = html_response(
            &fetch.url,
            &fetch.url,
            200,
            "text/html",
            "<link rel='stylesheet' href='one.css'><p>one</p>",
        );
        assert!(b.complete_fetch(fetch.tab_id, fetch.nav_id, Ok(response)));
        let sheet = b.take_pending_sheet_fetches().remove(0);

        b.navigate("https://example.com/two");
        let _ = b.take_pending_fetches();
        assert!(b.take_pending_sheet_fetches().is_empty());
        let css = html_response(
            &sheet.url,
            &sheet.url,
            200,
            "text/css",
            "p { color: #ff0000 }",
        );
        assert!(!b.complete_stylesheet(sheet.tab_id, sheet.doc_nav, &sheet.url, Ok(css)));
        assert!(b.active_tab().sheet_fetches.is_empty());
    }

    #[test]
    fn fetched_body_background_lays_out_dark_box() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("https://example.com/bg");
        let fetch = b.take_pending_fetches().remove(0);
        let response = html_response(
            &fetch.url,
            &fetch.url,
            200,
            "text/html",
            "<!doctype html><html><head><title>BG</title>\
             <style>body { background-color: #0b0e14; color: #e6ecff; margin: 0; padding: 40px; }\
             h1 { color: #ffd479; }</style></head>\
             <body><h1>Body background test</h1><p>text</p></body></html>",
        );
        assert!(b.complete_fetch(fetch.tab_id, fetch.nav_id, Ok(response)));
        let tab = b.active_tab();
        let styles = arete_css::compute_document(&tab.doc, &tab.sheets, 1000.0);
        let mut fonts = cosmic_text::FontSystem::new();
        let page = arete_layout::layout_document(
            &tab.doc,
            &styles,
            Viewport {
                width: 1000.0,
                height: 800.0,
            },
            &mut fonts,
        );
        let body_box = page
            .boxes
            .iter()
            .find(|b| b.background == arete_types::Color::rgb(11, 14, 20));
        assert!(
            body_box.is_some(),
            "expected dark body box, got backgrounds {:?}",
            page.boxes.iter().map(|b| b.background).collect::<Vec<_>>()
        );
        assert!(body_box.expect("body box").rect.h > 80.0);
    }

    #[test]
    fn stop_loading_clears_pending_state_and_rejects_late_results() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("https://example.com/slow");
        let fetch = b.take_pending_fetches().remove(0);
        assert!(b.active_tab().loading);
        assert!(b.stop_loading());
        assert!(!b.active_tab().loading);
        assert!(!b.stop_loading(), "second stop is a no-op");
        assert_eq!(b.active_tab().title, "Load stopped");
        assert_eq!(b.active_tab().url, "https://example.com/slow");
        let text = b.active_tab().doc.text_content(b.active_tab().doc.root());
        assert!(text.contains("Load stopped"));

        // The late response arrives after the stop; it must not replace the page.
        let late = html_response(
            &fetch.url,
            &fetch.url,
            200,
            "text/html",
            "<title>Late</title><p>late</p>",
        );
        assert!(!b.complete_fetch(fetch.tab_id, fetch.nav_id, Ok(late)));
        assert_eq!(b.active_tab().title, "Load stopped");
        assert_eq!(b.active_tab().url, "https://example.com/slow");
    }

    #[test]
    fn back_forward_and_reload_refetch_network_urls() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("https://example.com/page");
        let fetch = b.take_pending_fetches().remove(0);
        let response = html_response(
            &fetch.url,
            &fetch.url,
            200,
            "text/html",
            "<title>Net</title>",
        );
        assert!(b.complete_fetch(fetch.tab_id, fetch.nav_id, Ok(response)));
        assert_eq!(b.active_tab().title, "Net");

        b.navigate("arete://welcome");
        assert!(b.take_pending_fetches().is_empty());
        b.back();
        assert!(b.active_tab().loading);
        assert_eq!(b.active_tab().url, "https://example.com/page");
        let back_fetch = b.take_pending_fetches().remove(0);
        assert_eq!(back_fetch.url, "https://example.com/page");

        b.forward();
        assert!(b.take_pending_fetches().is_empty());
        assert_eq!(b.active_tab().title, "Welcome");

        b.back();
        let _dropped = b.take_pending_fetches();
        b.reload();
        let reloaded = b.take_pending_fetches().remove(0);
        assert_eq!(reloaded.url, "https://example.com/page");
        assert!(reloaded.nav_id > back_fetch.nav_id);
        assert!(b.active_tab().loading);
    }

    #[test]
    fn restored_session_network_tabs_queue_fetches() {
        let settings = Settings {
            tabs: vec![
                "arete://welcome".to_string(),
                "http://example.com/restored".to_string(),
            ],
            active: 1,
            window_width: 1440,
            window_height: 900,
            ..Settings::default()
        };
        let mut b = Browser::new(&settings);
        assert_eq!(b.active, 1);
        assert_eq!(b.tabs[0].title, "Welcome");
        assert!(!b.tabs[0].loading);
        assert!(b.active_tab().loading);
        let pending = b.take_pending_fetches();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].url, "http://example.com/restored");
        assert_eq!(pending[0].tab_id, b.tabs[1].id);
    }
}

#[cfg(test)]
mod journeys {
    use super::*;
    use arete_network::FetchOptions;
    #[test]
    fn search_links_resolve_once_and_preserve_ordinary_links() {
        let base = search_url("rust", 0);
        let wrapped = "//duckduckgo.com/l/?uddg=https%3A%2F%2Frust%2Dlang.org%2F";
        assert_eq!(link_destination(&base, wrapped), "https://rust-lang.org/");
        assert_eq!(
            link_destination("https://example.org/", wrapped),
            format!("https:{wrapped}")
        );
        for invalid in [
            "javascript%3Avoid(0)",
            "arete%3A%2F%2Fhistory",
            "https%3A%2F%2Fuser%40example.org",
        ] {
            let url = format!("https://duckduckgo.com/l/?uddg={invalid}");
            assert_eq!(link_destination(&base, &url), url);
        }
    }

    #[test]
    fn legacy_search_layout_and_input_hit_targets() {
        use crate::web::{AssetId, Texture};
        let mut b = Browser::new(&Settings::default());
        b.navigate("https://example.org/");
        let f = b.take_pending_fetches().remove(0);
        let html = r#"<style>body{margin:0}#q{width:496px}#logo{padding-top:28px}</style>
        <center><div><img id=logo src="/logo.png" width=272 height=92></div>
        <form action="/search"><table width="100%"><tr><td width="25%"></td>
        <td align=center><input name=q id=q><br><span style="display:inline-block"><input id=a type=submit value="Search">
        <input id=b type=submit value="Lucky"></span></td><td width="25%" align=left><a href="/advanced">Advanced</a></td></tr></table></form>
        <div><a href="/language">Language</a></div><p><a href="/privacy">Privacy</a></p></center>"#;
        let response = tests::html_response(&f.url, &f.url, 200, "text/html", html);
        assert!(b.complete_fetch(f.tab_id, f.nav_id, Ok(response)));
        let t = &mut b.tabs[b.active];
        let logo = t.doc.get_element_by_id("logo").unwrap();
        t.web.images.insert(
            AssetId::Node(logo),
            Texture {
                id: 42,
                width: 544,
                height: 184,
            },
        );
        let mut fonts = cosmic_text::FontSystem::new();
        for w in [1920., 1366., 960., 600., 1920.] {
            let vp = Rect::new(0., 76., w, 880.);
            t.ensure_layout(&mut fonts, w, vp.h);
            let mut scene = arete_render::Scene::new(arete_types::Color::TRANSPARENT);
            t.paint_content(&mut scene, vp);
            let r = scene
                .page_images
                .iter()
                .find(|l| l.image == 42)
                .unwrap()
                .rect;
            assert_eq!([r.x, r.y, r.w, r.h], [(w - 272.) / 2., 104., 272., 92.]);
            let page = t.layout.as_ref().unwrap();
            let rect = |id: &str| {
                page.boxes
                    .iter()
                    .find(|p| Some(p.owner) == t.doc.get_element_by_id(id))
                    .unwrap()
                    .rect
            };
            let q = rect("q");
            let a = rect("a");
            let b = rect("b");
            assert!((q.x + q.w / 2. - w / 2.).abs() < 0.1, "{w} {q:?}");
            assert!(
                a.y >= q.bottom() && a.y == b.y && (a.x + b.right() - w).abs() < 0.1,
                "{w} {a:?} {b:?}"
            );
            assert_eq!(
                t.control_at(w / 2., vp.y + q.y + q.h / 2., vp),
                t.doc.get_element_by_id("q")
            );
            for href in ["/language", "/privacy"] {
                let l = page.links.iter().find(|l| l.href == href).unwrap().rect;
                assert!((l.x + l.w / 2. - w / 2.).abs() < 6., "{href} {l:?}");
            }
        }
        t.set_value(t.doc.get_element_by_id("q").unwrap(), "rust css");
        let (url, _) = t.form_data(t.doc.get_element_by_id("a").unwrap()).unwrap();
        assert!(
            url.contains("q=rust+css") || url.contains("q=rust%20css"),
            "{url}"
        );
    }

    #[test]
    fn panel_back_preserves_live_site_and_nesting() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("https://example.org/a");
        let id = b.active_tab().id;
        b.tabs[b.active].scroll_y = 376.;
        b.new_tab("https://example.net/");
        b.select_tab(0);
        b.take_pending_fetches();
        b.open_panel("arete://settings");
        assert!(b.active_tab().can_back());
        b.open_panel("arete://history");
        b.back();
        assert_eq!(b.active_tab().url, "arete://settings");
        b.move_tab(b.active, 0);
        b.leave_panel();
        assert_eq!(b.active_tab().id, id);
        assert_eq!(b.active_tab().scroll_y, 376.);
        assert!(b.take_pending_fetches().is_empty());
    }
    #[test]
    fn script_permission_retries_original_search() {
        let mut b = Browser::new(&Settings::default());
        let url = "https://example.org/search?q=rust";
        b.navigate(url);
        let f = b.take_pending_fetches().remove(0);
        let r = tests::html_response(
            url,
            url,
            200,
            "text/html",
            "<body><noscript><meta http-equiv=refresh content='0;url=/enable'></noscript></body>",
        );
        assert!(b.complete_fetch(f.tab_id, f.nav_id, Ok(r)));
        assert!(b.follow_refresh(f.nav_id, false));
        let next = b.take_pending_fetches().remove(0);
        assert_eq!(next.url, "https://example.org/enable");
        let r = tests::html_response(&next.url, &next.url, 200, "text/html", "Enable scripts");
        b.complete_fetch(next.tab_id, next.nav_id, Ok(r));
        b.retry_with_scripts();
        assert_eq!(b.take_pending_fetches()[0].url, url);
        b.back();
        assert_eq!(b.active_tab().url, NEWTAB_URL);
    }
    #[test]
    fn wide_page_click_and_reflow() {
        let mut b = Browser::new(&Settings::default());
        let t = &mut b.tabs[b.active];
        t.url = "https://example.com/".into();
        t.render_html(
            "<div style='width:1200px;text-align:right'><a href='/target'>Open</a></div>",
            "https://example.com/",
            1,
        );
        let mut fonts = cosmic_text::FontSystem::new();
        t.ensure_layout(&mut fonts, 700., 500.);
        let r = t.layout.as_ref().unwrap().links[0].rect;
        assert!(r.x > 700.);
        t.reveal_x(r, 700.);
        let x = r.x - t.scroll_x + 1.;
        assert!(x < 700.);
        assert_eq!(
            b.link_at(x, r.y + 55., &Rect::new(0., 54., 700., 500.))
                .as_deref(),
            Some("https://example.com/target")
        );
        let t = &mut b.tabs[b.active];
        t.ensure_layout(&mut fonts, 1400., 500.);
        assert_eq!(t.scroll_x, 0.);
    }

    #[test]
    fn external_media_uses_one_fetch_and_rechecks_on_resize() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("https://example.org/docs");
        let f = b.take_pending_fetches().remove(0);
        let html = "<link rel=stylesheet href=a.css media='(max-width:500px)'><link rel=stylesheet href=a.css media='(min-width:900px)'><link rel=stylesheet href=print.css media=print><link rel=stylesheet disabled href=x.css><main id=card></main>";
        let response = super::tests::html_response(&f.url, &f.url, 200, "text/html", html);
        b.complete_fetch(f.tab_id, f.nav_id, Ok(response));
        let jobs = b.take_pending_sheet_fetches();
        assert_eq!(jobs.len(), 1);
        let job = &jobs[0];
        let css =
            super::tests::html_response(&job.url, &job.url, 200, "text/css", "main{width:240px}");
        b.complete_stylesheet(job.tab_id, job.doc_nav, &job.url, Ok(css));
        let tab = b.active_tab();
        let id = tab.doc.get_element_by_id("card").unwrap();
        for (w, active) in [(480., true), (760., false), (1080., true)] {
            let styles = arete_css::compute_for_viewport(&tab.doc, &tab.sheets, w, 600.);
            assert_eq!(styles.get(id).unwrap().width.is_some(), active);
        }
    }

    #[test]
    fn local_links_restore_scroll_without_network_or_replacing_forms() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("https://example.org/docs");
        let f = b.take_pending_fetches().remove(0);
        let response = super::tests::html_response(
            &f.url,
            &f.url,
            200,
            "text/html",
            "<input><main style='height:1000px'></main><section id='a+b' style='height:800px'></section>",
        );
        b.complete_fetch(f.tab_id, f.nav_id, Ok(response));
        let mut fonts = cosmic_text::FontSystem::new();
        let t = &mut b.tabs[b.active];
        t.ensure_layout(&mut fonts, 800., 500.);
        let input = t.doc.find_first_element("input").unwrap();
        t.set_value(input, "kept");
        t.ensure_layout(&mut fonts, 800., 500.);
        t.scroll_y = 120.;
        b.follow_link("#a+b");
        let target = b.active_tab().scroll_y;
        assert!(target >= 1000.);
        b.back();
        assert_eq!(b.active_tab().scroll_y, 120.);
        b.forward();
        assert_eq!(b.active_tab().scroll_y, target);
        assert_eq!(b.active_tab().input_value(input), "kept");
        assert!(b.take_pending_fetches().is_empty());
        b.follow_link("#");
        assert_eq!(b.active_tab().scroll_y, 0.);
        b.follow_link("?other#x");
        assert_eq!(b.take_pending_fetches().len(), 1);
    }
    #[test]
    fn search_layout_link_and_return() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("rust language");
        let f = b.take_pending_fetches().remove(0);
        assert!(f.url.contains("rust%20language"));
        let response = super::tests::html_response(
            &f.url,
            &f.url,
            200,
            "text/html",
            "<style>main{width:50vw} @media(max-width:700px){main{width:90vw}}</style><main id='results'><p><a href='/rust'>Rust language</a><section style='display:none'>Extra information</section></main>",
        );
        assert!(b.complete_fetch(f.tab_id, f.nav_id, Ok(response)));
        let mut fonts = cosmic_text::FontSystem::new();
        let vp = Rect::new(0., 54., 640., 480.);
        let t = &mut b.tabs[b.active];
        let main = t.doc.get_element_by_id("results").unwrap();
        for (w, expected) in [(1200., 600.), (640., 576.)] {
            t.ensure_layout(&mut fonts, w, vp.h);
            let layout = t.layout.as_ref().unwrap();
            assert!(layout.find_text("Extra information", 1).is_empty());
            assert_eq!(
                layout
                    .boxes
                    .iter()
                    .find(|b| b.owner == main)
                    .unwrap()
                    .rect
                    .w,
                expected
            );
        }
        t.web.simple = true;
        t.invalidate_layout();
        t.ensure_layout(&mut fonts, vp.w, vp.h);
        let layout = t.layout.as_ref().unwrap();
        assert!(!layout.find_text("Extra information", 1).is_empty());
        let r = layout.links[0].rect;
        let href = b.link_at(r.x + 1., r.y + vp.y + 1., &vp).unwrap();
        assert!(href.ends_with("/rust"));
        b.follow_link(&href);
        assert!(!b.active_tab().web.simple);
        b.back();
        assert_eq!(b.active_tab().url, f.url);
    }

    /// Manual diagnostic. Only requests the supplied input, never executes scripts.
    #[test]
    #[ignore = "requires an explicit ARETE_PROBE address or search"]
    fn public_document() {
        let mut b = Browser::new(&Settings::default());
        b.navigate(&std::env::var("ARETE_PROBE").unwrap());
        let f = b.take_pending_fetches().remove(0);
        let start = std::time::Instant::now();
        let response = arete_network::fetch(&f.url, &FetchOptions::default()).unwrap();
        let fetch_time = start.elapsed();
        assert!(response.is_success(), "HTTP {}", response.status);
        b.complete_fetch(f.tab_id, f.nav_id, Ok(response));
        let t = &mut b.tabs[b.active];
        let mut fonts = cosmic_text::FontSystem::new();
        t.ensure_layout(&mut fonts, 1200., 720.);
        let l = t.layout.as_ref().unwrap();
        eprintln!(
            "title {:?}, HTTP {:?}, total {:?}, {} nodes, {} runs, {} link regions, {} external CSS requests pending",
            t.title,
            fetch_time,
            start.elapsed(),
            t.doc.node_count(),
            l.text_runs.len(),
            l.links.len(),
            t.sheet_fetches.len()
        );
        assert!(!l.text_runs.is_empty());
    }
    #[test]
    #[ignore = "live network diagnostic for DuckDuckGo HTML"]
    fn live_search() {
        let mut b = Browser::new(&Settings::default());
        b.navigate("rust language");
        let f = b.take_pending_fetches().remove(0);
        let client = arete_network::Session::default();
        let options = FetchOptions::default();
        let page = client
            .request(&f.url, &options, arete_network::Request::Document, None)
            .unwrap();
        let base = Url::parse(&page.final_url).unwrap();
        assert!(page.is_success());
        assert!(b.complete_fetch(f.tab_id, f.nav_id, Ok(page)));
        let mut fonts = cosmic_text::FontSystem::new();
        let vp = Rect::new(0., 54., 1200., 720.);
        let t = &mut b.tabs[b.active];
        t.ensure_layout(&mut fonts, vp.w, vp.h);
        let initial = t.layout.as_ref().unwrap().links.len();
        let pending = b.take_pending_sheet_fetches();
        let mut loaded = 0;
        for sheet in pending.iter().take(4) {
            let css = client.request(
                &sheet.url,
                &options,
                arete_network::Request::Resource {
                    page: &base,
                    shields: true,
                },
                None,
            );
            if css
                .as_ref()
                .is_ok_and(|r| r.is_success() && pages::is_css_content_type(r.content_type()))
            {
                loaded += 1;
            }
            b.complete_stylesheet(sheet.tab_id, sheet.doc_nav, &sheet.url, css);
        }
        let t = &mut b.tabs[b.active];
        t.ensure_layout(&mut fonts, vp.w, vp.h);
        let l = t.layout.as_ref().unwrap();
        eprintln!(
            "CSS {loaded}/{}, links {initial} -> {}, height {}",
            pending.len(),
            l.links.len(),
            l.document_height
        );
        for link in l.links.iter().take(6) {
            eprintln!(
                "{} {:?}",
                link.href.chars().take(90).collect::<String>(),
                link.rect
            );
        }
        let r = l
            .links
            .iter()
            .find(|l| {
                link_destination(&t.url, &l.href) == "https://rust-lang.org/" && l.rect.w > 4.
            })
            .unwrap()
            .rect;
        b.scroll_by((r.y - 240.).max(0.), vp.h);
        let y = vp.y + r.y - b.active_tab().scroll_y + r.h / 2.;
        let x = r.x + r.w / 2.;
        assert!(vp.contains(x, y));
        let url = b.link_at(x, y, &vp).unwrap();
        assert_eq!(url, "https://rust-lang.org/");
        b.follow_link(&url);
        let next = b.take_pending_fetches().remove(0);
        let response = client
            .request(&next.url, &options, arete_network::Request::Document, None)
            .unwrap();
        assert!(response.is_success());
        b.complete_fetch(next.tab_id, next.nav_id, Ok(response));
        if b.follow_refresh(next.nav_id, false) {
            let job = b.take_pending_fetches().remove(0);
            let response = client
                .request(&job.url, &options, arete_network::Request::Document, None)
                .unwrap();
            assert!(response.is_success());
            b.complete_fetch(job.tab_id, job.nav_id, Ok(response));
        }
        let t = &mut b.tabs[b.active];
        t.ensure_layout(&mut fonts, vp.w, vp.h);
        eprintln!("opened {:?} {}", t.title, t.url);
        assert!(
            t.url.contains("rust-lang.org") && !t.layout.as_ref().unwrap().text_runs.is_empty()
        );
        b.back();
        assert_eq!(b.active_tab().url, base.as_str());
        let back = b.take_pending_fetches().remove(0);
        let response = client
            .request(&back.url, &options, arete_network::Request::Document, None)
            .unwrap();
        assert!(response.is_success());
        b.complete_fetch(back.tab_id, back.nav_id, Ok(response));
        let t = &mut b.tabs[b.active];
        t.ensure_layout(&mut fonts, vp.w, vp.h);
        assert!(!t.layout.as_ref().unwrap().links.is_empty());
    }
}
