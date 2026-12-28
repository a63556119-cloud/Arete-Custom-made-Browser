//! Arete Founder Edition — native desktop browser shell.
//!
//! Owns windowing, the network worker scheduler, input handling, profile
//! persistence and the Espresso new-tab state. Rendering and chrome layout
//! live in `arete-render` and `arete-ui`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod browser;
mod drawers;
mod find;
mod library;
mod motion;
mod pages;
mod platform;
mod preferences;
mod responsive_images;
mod scenic;
mod script;
mod settings;
mod web;

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use arete_dom::NodeId;
use arete_network::{FetchOptions, FetchResponse, NetworkError, Request, Session, Url};
use arete_render::{FontFamily, ImageLayer, Renderer, Scene};
use arete_types::Rect;
use arete_ui::{
    ChromeLayout, ChromeView, FormField, HitTarget, Icon, MAX_PINS, PinIcon, PinView, ScrollInfo,
    Security, TabView, build_chrome_scene, tokens,
};
use chrono::{Datelike, Local, Timelike};
use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, Weight};
use library::{Extension, Library, origin};
use web::AssetId;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::raw_window_handle::HasWindowHandle;
use winit::window::{CursorIcon, Window, WindowId};

use browser::{Browser, NEWTAB_URL, PendingFetch, PendingSheetFetch, TabId};
use settings::{
    PinSetting, Settings, label_from_url, normalize_pin_url, pin_icon_for_url, profile_dir,
};

const MIN_WIDTH: f64 = 900.0;
const MIN_HEIGHT: f64 = 620.0;
const CARET_BLINK: Duration = Duration::from_millis(530);
/// Maximum worker threads doing network work at once, shared by document and
/// stylesheet fetches. Further jobs wait in a UI-thread queue.
const MAX_CONCURRENT_FETCHES: usize = 6;
const CURSOR_NONE: (f32, f32) = (-1.0, -1.0);
/// Reference shell sizes used to anchor the bundled wallpaper to the uniform
/// new-tab canvas scaling.
const REFERENCE_RAIL: f32 = 66.0;
const REFERENCE_TOOLBAR: f32 = 54.0;
const WALLPAPER_TEXTURE: u64 = 1;

// ---------------------------------------------------------------------------
// Bundled Espresso assets (decoded once and cached)
// ---------------------------------------------------------------------------

const WALLPAPER_PNG: &[u8] = include_bytes!("../assets/espresso/wallpaper.png");
const FONT_BODONI_REGULAR: &[u8] =
    include_bytes!("../assets/espresso/fonts/BodoniModa_400Regular.ttf");
const FONT_BODONI_ITALIC: &[u8] =
    include_bytes!("../assets/espresso/fonts/BodoniModa_400Regular_Italic.ttf");
const FONT_INTER: &[u8] = include_bytes!("../assets/espresso/fonts/Inter_400Regular.ttf");

fn icon_png(icon: Icon) -> &'static [u8] {
    match icon {
        Icon::Back => include_bytes!("../assets/espresso/icons/back.png"),
        Icon::Forward => include_bytes!("../assets/espresso/icons/forward.png"),
        Icon::Reload => include_bytes!("../assets/espresso/icons/reload.png"),
        Icon::Star => include_bytes!("../assets/espresso/icons/star.png"),
        Icon::Gear => include_bytes!("../assets/espresso/icons/gear.png"),
        Icon::Menu => include_bytes!("../assets/espresso/icons/menu.png"),
        Icon::Panel => include_bytes!("../assets/espresso/icons/panel.png"),
        Icon::Search => include_bytes!("../assets/espresso/icons/search.png"),
        Icon::Sliders => include_bytes!("../assets/espresso/icons/sliders.png"),
        Icon::Plus => include_bytes!("../assets/espresso/icons/add.png"),
        Icon::Close => include_bytes!("../assets/espresso/icons/close.png"),
        Icon::Globe => include_bytes!("../assets/espresso/icons/globe.png"),
        Icon::Youtube => include_bytes!("../assets/espresso/icons/youtube.png"),
        Icon::Reddit => include_bytes!("../assets/espresso/icons/reddit.png"),
        Icon::Wikipedia => include_bytes!("../assets/espresso/icons/wikipedia.png"),
        Icon::Linkedin => include_bytes!("../assets/espresso/icons/linkedin.png"),
    }
}

struct DecodedImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

fn decode_png(bytes: &[u8]) -> Result<DecodedImage, String> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?
        .to_rgba8();
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Err("image has zero dimensions".to_string());
    }
    Ok(DecodedImage {
        width,
        height,
        rgba: image.into_raw(),
    })
}

fn load_bundled_fonts(renderer: &mut Renderer) {
    let db = renderer.font_system_mut().db_mut();
    db.load_font_data(FONT_BODONI_REGULAR.to_vec());
    db.load_font_data(FONT_BODONI_ITALIC.to_vec());
    db.load_font_data(FONT_INTER.to_vec());
}

fn upload_assets(
    renderer: &mut Renderer,
    wallpaper: Option<&DecodedImage>,
    icons: &[(Icon, DecodedImage)],
) {
    if let Some(wall) = wallpaper
        && let Err(err) = renderer.set_image(WALLPAPER_TEXTURE, wall.width, wall.height, &wall.rgba)
    {
        log::warn!("failed to upload Espresso wallpaper: {err}");
    }
    for (icon, image) in icons {
        if let Err(err) =
            renderer.set_image(icon.texture_id(), image.width, image.height, &image.rgba)
        {
            log::warn!("failed to upload icon texture {icon:?}: {err}");
        }
    }
}

// ---------------------------------------------------------------------------
// Clock and date
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ClockKey {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    clock_24h: bool,
}

#[derive(Debug, Clone)]
struct ClockDisplay {
    time: String,
    period: String,
    date: String,
    clock_font_size: f32,
    clock_width: f32,
    period_font_size: f32,
    date_font_size: f32,
}

impl Default for ClockDisplay {
    fn default() -> Self {
        Self {
            time: String::new(),
            period: String::new(),
            date: String::new(),
            clock_font_size: 138.0,
            clock_width: 0.0,
            period_font_size: 32.0,
            date_font_size: 37.0,
        }
    }
}

const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn clock_key_for(now: chrono::DateTime<Local>, clock_24h: bool) -> ClockKey {
    ClockKey {
        year: now.year(),
        month: now.month(),
        day: now.day(),
        hour: now.hour(),
        minute: now.minute(),
        clock_24h,
    }
}

fn clock_strings(key: ClockKey) -> (String, String, String) {
    let hour = key.hour % 24;
    let minute = key.minute % 60;
    let (time, period) = if key.clock_24h {
        (format!("{hour:02}:{minute:02}"), String::new())
    } else {
        let h12 = match hour % 12 {
            0 => 12,
            h => h,
        };
        (
            format!("{h12}:{minute:02}"),
            if hour < 12 { "AM" } else { "PM" }.to_string(),
        )
    };
    let weekday = WEEKDAYS[weekday_index(key.year, key.month, key.day) as usize];
    let month = MONTHS[(key.month as usize).saturating_sub(1).min(11)];
    let date = format!("{weekday}, {} {month}", key.day);
    (time, period, date)
}

/// Tomohiko Sakamoto's weekday calculation; 0 = Monday.
fn weekday_index(year: i32, month: u32, day: u32) -> u32 {
    const OFFSETS: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let mut y = year;
    let m = month as i32;
    if m < 3 {
        y -= 1;
    }
    let w = (y + y / 4 - y / 100
        + y / 400
        + OFFSETS[(m as usize).saturating_sub(1).min(11)]
        + day as i32)
        .rem_euclid(7);
    // Sakamoto returns 0 = Sunday; remap to 0 = Monday.
    ((w + 6) % 7) as u32
}

#[derive(Default)]
struct TabLabels(std::collections::HashMap<(String, bool, u32), String>);
impl TabLabels {
    fn fit(&mut self, fonts: &mut FontSystem, layout: &ChromeLayout, view: &mut ChromeView) {
        if layout.sidebar.right() <= 0. {
            return;
        }
        let clip = layout.sidebar_content_clip();
        for (slot, tab) in layout.tabs.iter().zip(&mut view.tabs) {
            if slot.row.intersect(&clip).is_empty() {
                continue;
            }
            let width =
                (slot.close.x - slot.row.x - 40. - if tab.loading || tab.audio { 24. } else { 6. })
                    .floor()
                    .max(20.) as u32;
            let original: String = tab
                .title
                .chars()
                .take(256)
                .map(|ch| if ch.is_control() { ' ' } else { ch })
                .collect();
            if self.0.len() >= 256 {
                self.0.clear();
            }
            let weight = if tab.active { 600 } else { 400 };
            let label = self
                .0
                .entry((original.clone(), tab.active, width))
                .or_insert_with(|| {
                    let mut fits = |t: &str| {
                        measure_text(fonts, t, 14., FontFamily::Inter, weight) <= width as f32 - 2.
                    };
                    if fits(&original) {
                        return original;
                    }
                    let mut lo = 0;
                    let mut hi = original.chars().count();
                    let prefix = |n| format!("{}…", original.chars().take(n).collect::<String>());
                    while lo + 1 < hi {
                        let mid = (lo + hi) / 2;
                        if fits(&prefix(mid)) {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    prefix(lo)
                });
            tab.title.clone_from(label);
        }
    }
}

fn measure_text(
    font_system: &mut FontSystem,
    text: &str,
    size: f32,
    family: FontFamily,
    weight: u16,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let size = size.max(1.0);
    let mut buffer = Buffer::new_empty(Metrics::new(size, size * 1.2));
    buffer.set_size(Some(100_000.0), None);
    let (family, style) = match family {
        FontFamily::Sans => (Family::SansSerif, Style::Normal),
        FontFamily::Mono => (Family::Monospace, Style::Normal),
        FontFamily::Inter => (Family::Name("Inter"), Style::Normal),
        FontFamily::Bodoni => (Family::Name("Bodoni Moda"), Style::Normal),
        FontFamily::BodoniItalic => (Family::Name("Bodoni Moda"), Style::Italic),
    };
    let weight = if weight >= 600 {
        Weight::BOLD
    } else {
        Weight::NORMAL
    };
    let attrs = Attrs::new().family(family).style(style).weight(weight);
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);
    buffer
        .layout_runs()
        .next()
        .map(|run| run.line_w)
        .unwrap_or(0.0)
}

const CLOCK_COLUMN_WIDTH: f32 = 410.0;
const CLOCK_GAP: f32 = 16.0;

fn compute_clock(
    font_system: &mut FontSystem,
    now: chrono::DateTime<Local>,
    clock_24h: bool,
) -> ClockDisplay {
    let key = clock_key_for(now, clock_24h);
    let (time, period, date) = clock_strings(key);
    let mut clock_size = 138.0_f32;
    let mut period_size = 32.0_f32;
    let mut clock_width = measure_text(font_system, &time, clock_size, FontFamily::Bodoni, 400);
    let period_width = if period.is_empty() {
        0.0
    } else {
        measure_text(font_system, &period, period_size, FontFamily::Bodoni, 400)
    };
    let total = clock_width
        + if period.is_empty() {
            0.0
        } else {
            CLOCK_GAP + period_width
        };
    if total > CLOCK_COLUMN_WIDTH {
        let factor = CLOCK_COLUMN_WIDTH / total;
        clock_size *= factor;
        period_size *= factor;
        clock_width = measure_text(font_system, &time, clock_size, FontFamily::Bodoni, 400);
    }
    let mut date_size = 37.0_f32;
    let mut date_width = measure_text(font_system, &date, date_size, FontFamily::BodoniItalic, 400);
    if date_width > CLOCK_COLUMN_WIDTH {
        date_size *= CLOCK_COLUMN_WIDTH / date_width;
        date_width = measure_text(font_system, &date, date_size, FontFamily::BodoniItalic, 400);
    }
    let _ = date_width;
    ClockDisplay {
        time,
        period,
        date,
        clock_font_size: clock_size,
        clock_width,
        period_font_size: period_size,
        date_font_size: date_size,
    }
}

fn time_until_next_minute() -> Duration {
    let now = Local::now();
    let secs = now.second().min(59);
    let nanos = now.nanosecond();
    let total =
        Duration::from_secs((60 - secs) as u64).saturating_sub(Duration::from_nanos(nanos as u64));
    total.max(Duration::from_millis(60)) + Duration::from_millis(25)
}

fn is_newtab_url(url: &str) -> bool {
    let base = url.trim().split(['?', '#']).next().unwrap_or("");
    matches!(base, "arete://newtab" | "arete://newtab/")
}

// ---------------------------------------------------------------------------
// Network worker dispatch
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum JobKey {
    Asset(u64, AssetId),
    ScriptGet(u64, u32),
    Document {
        tab_id: TabId,
        nav_id: u64,
    },
    Stylesheet {
        tab_id: TabId,
        doc_nav: u64,
        url: String,
    },
}

enum FetchJob {
    Asset(u64, AssetId, web::ImageSource),
    ScriptGet(u64, u32, String),
    Document(PendingFetch),
    Stylesheet(PendingSheetFetch),
}

impl FetchJob {
    // Stable within a priority class. An active tab's data requests should
    // not have to wait for a background gallery to finish downloading.
    fn priority(&self, active: u64) -> u8 {
        match self {
            Self::Document(_) => 0,
            Self::Stylesheet(f) if f.doc_nav == active => 1,
            Self::ScriptGet(nav, ..) if *nav == active => 2,
            Self::Asset(nav, ..) if *nav == active => 3,
            Self::Stylesheet(_) | Self::ScriptGet(..) => 4,
            Self::Asset(..) => 5,
        }
    }
    fn key(&self) -> JobKey {
        match self {
            Self::Asset(nav, id, _) => JobKey::Asset(*nav, *id),
            Self::ScriptGet(nav, id, _) => JobKey::ScriptGet(*nav, *id),
            FetchJob::Document(fetch) => JobKey::Document {
                tab_id: fetch.tab_id,
                nav_id: fetch.nav_id,
            },
            FetchJob::Stylesheet(fetch) => JobKey::Stylesheet {
                tab_id: fetch.tab_id,
                doc_nav: fetch.doc_nav,
                url: fetch.url.clone(),
            },
        }
    }
}

struct WindowState {
    window: Arc<Window>,
    renderer: Renderer,
}

enum UserEvent {
    Asset(u64, AssetId, Option<DecodedImage>),
    Media(u64, AssetId, Option<Arc<FetchResponse>>),
    Script(u64, script::Changes),
    ScriptResponse(u64, u32, u16, String),
    ScriptEnded(u64),
    Download(Result<std::path::PathBuf, String>),
    Rules(usize),
    FetchDone {
        tab_id: TabId,
        nav_id: u64,
        result: Box<browser::PreparedPage>,
    },
    StylesheetDone {
        tab_id: TabId,
        doc_nav: u64,
        url: String,
        result: Option<arete_css::Stylesheet>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CursorKind {
    Default,
    Pointer,
    Text,
}

struct App {
    private: bool,
    library: Library,
    extensions: Vec<Extension>,
    network: Arc<Session>,
    rule_count: usize,
    updating_rules: bool,
    player: Option<(u64, platform::Player)>,
    textures: HashMap<u64, usize>,
    next_texture: u64,
    context: Option<(f32, f32)>,
    drag_tab: Option<usize>,
    drag_scroll: Option<(f32, f32)>,
    suggestion: Option<usize>,
    search_caret: usize,
    notice: Option<(String, Instant)>,
    next_suspend: Instant,
    last_active: Option<TabId>,
    internal: Option<u64>,
    saving: bool,
    save_at: Option<Instant>,
    profile_dir: std::path::PathBuf,
    browser: Browser,
    initial_size: (u32, u32),
    window: Option<WindowState>,
    wallpaper: Option<DecodedImage>,
    scenic: Option<scenic::Scenic>,
    travel: scenic::Travel,
    icons: Vec<(Icon, DecodedImage)>,
    modifier_state: ModifiersState,
    cursor: (f32, f32),
    caret_visible: bool,
    next_caret_blink: Instant,
    last_cursor_kind: CursorKind,
    proxy: EventLoopProxy<UserEvent>,
    queue: VecDeque<FetchJob>,
    inflight: HashMap<JobKey, Arc<AtomicBool>>,
    // Espresso persisted state
    pins: Vec<PinSetting>,
    clock_24h: bool,
    rail_collapsed: bool,
    sidebar_scroll: f32,
    // Espresso transient state
    clock_key: Option<ClockKey>,
    clock_display: ClockDisplay,
    menu_open: bool,
    menu_offset: usize,
    settings_section: usize,
    reset_pending: bool,
    exit_requested: bool,
    secondary: bool,
    customize_open: bool,
    customize_name: String,
    customize_url: String,
    customize_focus: Option<FormField>,
    customize_select_all: bool,
    customize_editing: Option<usize>,
    customize_error: Option<String>,
    search_text: String,
    search_focused: bool,
    search_select_all: bool,
    // Native motion for the floating dock.
    dock_expand: motion::Spring,
    dock_select: motion::Spring,
    drawers: drawers::Drawers,
    tab_labels: TabLabels,
    tab_count: usize,
    entry: motion::Spring,
    address_motion: motion::Spring,
    dock_preview: Option<usize>,
    dock_accum: f32,
    dock_wheel_at: Instant,
    motion_ticker: motion::Ticker,
    reduced_motion: bool,
    // Landing-scene gesture state.
    scene_wheel_at: Instant,
    scene_hold_at: Option<Instant>,
    scene_dragging: Option<(f32, Instant)>,
    /// Browser zoom, folded into the single logical-to-physical scale so
    /// layout, hit testing and glyph rasterization all agree.
    zoom: f32,
    plus_scale: motion::Spring,
    plus_hover: bool,
    // Pinned-website dock state.
    pin_expand: motion::Spring,
    pin_select: motion::Spring,

    pin_accum: f32,
    pin_wheel_at: Instant,
    pin_scroll: f32,
}

impl App {
    fn new(proxy: EventLoopProxy<UserEvent>) -> Self {
        let dir = profile_dir();
        let private = std::env::args().any(|a| a == "--private");
        let mut settings = if private {
            Settings::default()
        } else {
            Settings::load(&dir)
        };
        let extensions = if private {
            vec![]
        } else {
            Extension::load(&dir)
        };
        let initial_size = (
            settings.window_width.clamp(MIN_WIDTH as u32, 7680),
            settings.window_height.clamp(MIN_HEIGHT as u32, 4320),
        );
        let secondary = std::env::args().any(|a| a == "--new-window");
        if secondary {
            settings.tabs = vec![NEWTAB_URL.into()];
            settings.active = 0;
            settings.pinned_tabs = 0;
        }
        let reduced_motion = motion::reduced_motion() || settings.library.reduce_motion;
        let initial_scene = settings.library.scene;
        let mut browser = Browser::new(&settings);
        if let Some(arg) = std::env::args().skip(1).find(|a| !a.starts_with('-')) {
            browser.navigate(&arg);
        } else if !settings.library.restore_active && !is_newtab_url(&browser.active_tab().url) {
            if let Some(i) = browser.tabs.iter().position(|t| is_newtab_url(&t.url)) {
                browser.select_tab(i);
            } else {
                browser.new_tab(NEWTAB_URL);
            }
        }
        browser.suspend_background(true);
        let wallpaper = match decode_png(WALLPAPER_PNG) {
            Ok(image) => {
                log::info!(
                    "Espresso wallpaper decoded: {}x{}",
                    image.width,
                    image.height
                );
                Some(image)
            }
            Err(err) => {
                log::warn!("Espresso wallpaper failed to decode: {err}");
                None
            }
        };
        let mut icons = Vec::new();
        for icon in Icon::ALL {
            match decode_png(icon_png(icon)) {
                Ok(image) => icons.push((icon, image)),
                Err(err) => log::warn!("icon asset {icon:?} failed to decode: {err}"),
            }
        }
        let tab_count = browser.tabs.len();
        let active_index = browser.active as f32;
        Self {
            private,
            extensions,
            library: settings.library,
            network: Arc::new(Session::default()),
            player: None,
            rule_count: 0,
            updating_rules: false,
            textures: HashMap::new(),
            next_texture: 1000,
            context: None,
            drag_tab: None,
            drag_scroll: None,
            suggestion: None,
            search_caret: 0,
            notice: None,
            next_suspend: Instant::now() + Duration::from_secs(60),
            last_active: None,
            internal: None,
            saving: false,
            save_at: None,
            profile_dir: dir,
            browser,
            initial_size,
            window: None,
            wallpaper,
            scenic: None,
            travel: scenic::Travel::new(initial_scene as f32),
            icons,
            modifier_state: ModifiersState::empty(),
            cursor: CURSOR_NONE,
            caret_visible: true,
            next_caret_blink: Instant::now() + CARET_BLINK,
            last_cursor_kind: CursorKind::Default,
            proxy,
            queue: VecDeque::new(),
            inflight: HashMap::new(),
            pins: settings.pins.clone(),
            clock_24h: settings.clock_24h,
            rail_collapsed: settings.rail_collapsed,
            sidebar_scroll: 0.0,
            clock_key: None,
            clock_display: ClockDisplay::default(),
            menu_open: false,
            menu_offset: 0,
            settings_section: 0,
            reset_pending: false,
            exit_requested: false,
            secondary,
            customize_open: false,
            customize_name: String::new(),
            customize_url: String::new(),
            customize_focus: None,
            customize_select_all: false,
            customize_editing: None,
            customize_error: None,
            search_text: String::new(),
            search_focused: false,
            search_select_all: false,
            dock_expand: motion::Spring::new(if settings.rail_collapsed { 0.0 } else { 1.0 }, 30.0),
            dock_select: motion::Spring::new(active_index, 18.0),
            drawers: Default::default(),
            tab_labels: TabLabels::default(),
            tab_count,
            entry: motion::Spring::new(1., 25.),
            address_motion: motion::Spring::new(0., 26.),
            dock_preview: None,
            dock_accum: 0.0,
            dock_wheel_at: Instant::now(),
            motion_ticker: motion::Ticker::new(),
            reduced_motion,
            scene_wheel_at: Instant::now(),
            scene_hold_at: None,
            scene_dragging: None,
            zoom: 1.0,
            plus_scale: motion::Spring::new(1.0, 22.0),
            plus_hover: false,
            pin_expand: motion::Spring::new(0.0, 30.0),
            pin_select: motion::Spring::new(0.0, 18.0),

            pin_accum: 0.0,
            pin_wheel_at: Instant::now(),
            pin_scroll: 0.0,
        }
    }

    fn newtab_active(&self) -> bool {
        self.browser
            .tabs
            .get(self.browser.active)
            .is_some_and(|tab| is_newtab_url(&tab.url))
    }

    // ---- Network scheduling ----------------------------------------------

    /// Move queued work from the browser model into the local queue and start
    /// up to [`MAX_CONCURRENT_FETCHES`] workers. Results return to the UI thread
    /// through the winit event-loop proxy.
    fn pump_network(&mut self) {
        self.collect_pending_fetches();
        self.cancel_obsolete_fetches();
        // Keep one slot available to a new address/search while blocking
        // image and stylesheet requests drain, even after cancellation.
        while self.inflight.len() < MAX_CONCURRENT_FETCHES {
            if self.inflight.len() == MAX_CONCURRENT_FETCHES - 1
                && !matches!(self.queue.front(), Some(FetchJob::Document(_)))
            {
                break;
            }
            let active = self.browser.active_tab().doc_nav;
            let Some(next) = self
                .queue
                .iter()
                .enumerate()
                .min_by_key(|(_, job)| job.priority(active))
                .map(|(i, _)| i)
            else {
                break;
            };
            let Some(job) = self.queue.remove(next) else {
                break;
            };
            let key = job.key();
            if self.job_is_obsolete(&key) {
                log::debug!("dropping obsolete network job {key:?}");
                continue;
            }
            self.start_job(job, key);
        }
    }

    fn collect_pending_fetches(&mut self) {
        for job in self.browser.take_pending_fetches().into_iter().rev() {
            self.queue.push_front(FetchJob::Document(job));
        }
        let active = self.browser.active_tab().id;
        if let Some(i) = self
            .queue
            .iter()
            .position(|job| matches!(job,FetchJob::Document(f) if f.tab_id==active))
            && let Some(job) = self.queue.remove(i)
        {
            self.queue.push_front(job);
        }
        let index = self
            .queue
            .iter()
            .take_while(|job| !matches!(job, FetchJob::Asset(..)))
            .count();
        for (offset, sheet) in self
            .browser
            .take_pending_sheet_fetches()
            .into_iter()
            .enumerate()
        {
            self.queue
                .insert(index + offset, FetchJob::Stylesheet(sheet));
        }
    }

    /// A queued or in-flight job is obsolete when the tab closed, the document
    /// was replaced, the navigation was superseded, or the sheet already
    /// resolved.
    fn job_is_obsolete(&self, key: &JobKey) -> bool {
        match key {
            JobKey::Asset(nav, id) => !self
                .browser
                .tabs
                .iter()
                .any(|t| t.doc_nav == *nav && t.web.current_asset(*id).is_some()),
            JobKey::ScriptGet(nav, _) => !self
                .browser
                .tabs
                .iter()
                .any(|t| t.doc_nav == *nav && t.web.script.is_some()),
            JobKey::Document { tab_id, nav_id } => {
                !self.browser.is_document_fetch_current(*tab_id, *nav_id)
            }
            JobKey::Stylesheet {
                tab_id,
                doc_nav,
                url,
            } => !self
                .browser
                .is_stylesheet_fetch_current(*tab_id, *doc_nav, url),
        }
    }

    fn cancel_obsolete_fetches(&mut self) {
        for (key, token) in &self.inflight {
            if self.job_is_obsolete(key) {
                token.store(true, Ordering::Relaxed);
            }
        }
    }

    fn start_job(&mut self, job: FetchJob, key: JobKey) {
        let cancel = Arc::new(AtomicBool::new(false));
        match job {
            FetchJob::Asset(nav, id, source) => self.start_asset(nav, id, source, key, cancel),
            FetchJob::ScriptGet(nav, id, src) => {
                let Some((page, shields)) = self.resource_page(nav) else {
                    return;
                };
                let network = self.network.clone();
                let proxy = self.proxy.clone();
                let options = FetchOptions {
                    timeout: Duration::from_secs(6),
                    cancel: Some(cancel.clone()),
                };
                let worker = thread::Builder::new()
                    .name("arete-script-get".into())
                    .spawn(move || {
                        let response = page
                            .join(&src)
                            .ok()
                            .and_then(|url| {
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
                            })
                            .filter(|r| r.body.len() <= 1024 * 1024);
                        let (status, body) =
                            response.map_or_else(|| (0, String::new()), |r| (r.status, r.text()));
                        let _ = proxy.send_event(UserEvent::ScriptResponse(nav, id, status, body));
                    });
                if worker.is_ok() {
                    self.inflight.insert(key, cancel);
                } else {
                    let _ =
                        self.proxy
                            .send_event(UserEvent::ScriptResponse(nav, id, 0, String::new()));
                }
            }
            FetchJob::Document(fetch) => self.start_document_fetch(fetch, key, cancel),
            FetchJob::Stylesheet(fetch) => self.start_stylesheet_fetch(fetch, key, cancel),
        }
    }

    fn start_document_fetch(&mut self, fetch: PendingFetch, key: JobKey, cancel: Arc<AtomicBool>) {
        let network = self.network.clone();
        let proxy = self.proxy.clone();
        let worker_cancel = cancel.clone();
        let tab_id = fetch.tab_id;
        let nav_id = fetch.nav_id;
        let url = fetch.url;
        let worker_url = url.clone();
        let spawned = thread::Builder::new()
            .name(format!("arete-fetch-{tab_id}-{nav_id}"))
            .spawn(move || {
                let started = Instant::now();
                log::info!("nav={nav_id} fetching document");
                let options = FetchOptions::default().with_cancel(worker_cancel);
                let result = network.request(
                    &worker_url,
                    &options,
                    Request::Document,
                    fetch.form.as_deref(),
                );
                match &result {
                    Ok(response) => log::info!(
                        "nav={nav_id} HTTP {} body complete in {:?}",
                        response.status,
                        started.elapsed()
                    ),
                    Err(NetworkError::Cancelled) => {
                        log::info!("nav={nav_id} fetch cancelled");
                    }
                    Err(err) => log::warn!("fetch failed for {worker_url}: {err}"),
                }
                let result = if options.is_cancelled() {
                    Err(NetworkError::Cancelled)
                } else {
                    result
                };
                let result = browser::prepare_page(&worker_url, nav_id, result);
                let _ = proxy.send_event(UserEvent::FetchDone {
                    tab_id,
                    nav_id,
                    result,
                });
            });
        if let Err(err) = spawned {
            log::error!("failed to spawn fetch thread for {url}: {err}");
            self.browser.complete_fetch(
                tab_id,
                nav_id,
                Err(NetworkError::Request(format!(
                    "could not start network worker: {err}"
                ))),
            );
            self.collect_pending_fetches();
        } else {
            self.inflight.insert(key, cancel);
        }
    }

    fn start_stylesheet_fetch(
        &mut self,
        fetch: PendingSheetFetch,
        key: JobKey,
        cancel: Arc<AtomicBool>,
    ) {
        let proxy = self.proxy.clone();
        let worker_cancel = cancel.clone();
        let tab_id = fetch.tab_id;
        let doc_nav = fetch.doc_nav;
        let Some((page, shields)) = self.resource_page(doc_nav) else {
            return;
        };
        let network = self.network.clone();
        let url = fetch.url;
        let worker_url = url.clone();
        let spawned = thread::Builder::new()
            .name(format!("arete-css-{tab_id}-{doc_nav}"))
            .spawn(move || {
                log::info!("fetching stylesheet {worker_url}");
                let options = FetchOptions::default().with_cancel(worker_cancel.clone());
                let result = network.request(
                    &worker_url,
                    &options,
                    Request::Resource {
                        page: &page,
                        shields,
                    },
                    None,
                );
                match &result {
                    Ok(response) => log::info!(
                        "fetched stylesheet {worker_url} -> HTTP {} ({} bytes)",
                        response.status,
                        response.body.len()
                    ),
                    Err(NetworkError::Cancelled) => {
                        log::info!("stylesheet fetch cancelled for {worker_url}");
                    }
                    Err(err) => log::warn!("stylesheet fetch failed for {worker_url}: {err}"),
                }
                let result = if worker_cancel.load(Ordering::Relaxed) {
                    None
                } else {
                    browser::parse_external_css(result)
                };
                let _ = proxy.send_event(UserEvent::StylesheetDone {
                    tab_id,
                    doc_nav,
                    url: worker_url,
                    result,
                });
            });
        if let Err(err) = spawned {
            log::error!("failed to spawn stylesheet thread for {url}: {err}");
            self.browser.apply_stylesheet(tab_id, doc_nav, &url, None);
            self.collect_pending_fetches();
        } else {
            self.inflight.insert(key, cancel);
        }
    }

    // ---- Geometry / layout ----------------------------------------------

    fn scale(&self) -> f32 {
        self.window
            .as_ref()
            .map(|ws| ws.renderer.scale_factor())
            .unwrap_or(self.zoom)
    }

    /// Browser zoom: the renderer scale is the single place display scaling
    /// and zoom are combined, never double-applied elsewhere.
    fn set_zoom(&mut self, zoom: f32) {
        let old = self.zoom;
        self.zoom = zoom.clamp(0.5, 2.5);
        if self.cursor != CURSOR_NONE {
            self.cursor.0 *= old / self.zoom;
            self.cursor.1 *= old / self.zoom;
        }
        if let Some(ws) = self.window.as_mut() {
            ws.renderer
                .set_scale_factor(ws.window.scale_factor() as f32 * self.zoom);
        }
        for tab in &mut self.browser.tabs {
            tab.invalidate_layout();
        }
        self.clock_key = None;
        self.request_redraw();
    }

    fn logical_size(&self) -> (f32, f32) {
        match &self.window {
            Some(ws) => {
                let s = ws.renderer.scale_factor().max(0.01);
                let (w, h) = ws.renderer.size();
                (w as f32 / s, h as f32 / s)
            }
            None => (self.initial_size.0 as f32, self.initial_size.1 as f32),
        }
    }

    fn build_layout_at(&self, lw: f32, lh: f32) -> ChromeLayout {
        let blocked = self.menu_open || self.customize_open || self.drawers.focus;
        let left = if blocked {
            0.
        } else {
            self.dock_expand.value()
        };
        let right = if blocked || self.browser.active_tab().find.is_some() || self.pins.is_empty() {
            0.
        } else {
            self.pin_expand.value()
        };
        let mut layout = ChromeLayout::compute(lw, lh, true)
            .drawers(left, right, self.drawers.focus)
            .centered_field(self.address_motion.value(), self.player.is_some())
            .with_sidebar_scroll(self.sidebar_scroll)
            .with_tabs(self.browser.tabs.len())
            .with_newtab(self.newtab_active())
            .with_pin_scroll(self.pin_scroll)
            .with_pin_dock(self.pins.len())
            .with_overlays(self.menu_open, self.customize_open, self.pins.len());
        if let Some(row) = layout.tabs.last_mut() {
            let dx = 10. * (1. - self.entry.value()).clamp(0., 1.);
            row.row.x += dx;
            row.row.w -= dx;
            row.icon.x += dx;
        }
        if self.menu_open {
            self.configure_menu(&mut layout);
        }
        layout
    }

    fn layout(&self) -> ChromeLayout {
        let (lw, lh) = self.logical_size();
        self.build_layout_at(lw, lh)
    }

    fn clamp_sidebar_scroll(&mut self) {
        let (lw, lh) = self.logical_size();
        let probe = self.build_layout_at(lw, lh);
        let clip = probe.sidebar_content_clip();
        let max = (probe.sidebar_content_height - clip.h).max(0.0);
        self.sidebar_scroll = self.sidebar_scroll.clamp(0.0, max);
    }

    fn request_redraw(&self) {
        if let Some(ws) = &self.window {
            ws.window.request_redraw();
        }
    }

    fn update_title(&self) {
        if let Some(ws) = &self.window {
            let title = format!(
                "{} — Arete{}",
                self.browser.active_tab().title,
                if self.private { " · Private" } else { "" }
            );
            ws.window.set_title(&title);
        }
    }

    fn save_settings(&self) {
        if self.private || self.secondary {
            return;
        }
        let (lw, lh) = self.logical_size();
        let mut library = self.library.clone();
        library.scene = self.travel.index();
        library.closed = self.browser.closed.iter().rev().take(24).cloned().collect();
        library.closed.reverse();
        let settings = Settings {
            library,
            pinned_tabs: self.browser.tabs.iter().take_while(|t| t.pinned).count(),
            tabs: self.browser.active_urls(),
            active: self.browser.active,
            window_width: (lw * self.zoom).round().max(1.0) as u32,
            window_height: (lh * self.zoom).round().max(1.0) as u32,
            pins: self.pins.clone(),
            clock_24h: self.clock_24h,
            rail_collapsed: self.rail_collapsed,
        };
        if let Err(err) = settings.save(&self.profile_dir) {
            log::warn!("failed to save settings: {err}");
        }
    }

    fn after_action(&mut self) {
        let count = self.browser.tabs.len();
        if count != self.tab_count {
            self.dock_preview = None;
            self.dock_accum = 0.;
            self.entry
                .snap(if count > self.tab_count { 0. } else { 1. });
            self.entry.set_target(1.);
            self.tab_count = count;
        }
        self.suggestion = None;
        self.browser.wake_active();
        let active = self.browser.active_tab().id;
        let changed = self.last_active.replace(active) != Some(active);
        if changed {
            self.unfocus_search();
            self.search_text.clear();
            self.search_caret = 0;
            if self.library.memory_saver {
                self.browser.suspend_background(false);
            }
            self.internal = None;
            self.reveal_active();
        }
        if self
            .player
            .as_ref()
            .is_some_and(|(nav, _)| *nav != self.browser.active_tab().doc_nav)
        {
            self.player = None;
        }
        if self.dock_preview.is_none() {
            self.dock_select.set_target(self.browser.active as f32);
        }
        self.refresh_internal();
        self.prune_images();
        self.clamp_sidebar_scroll();
        self.pump_network();
        self.update_title();
        self.save_at = Some(Instant::now() + Duration::from_millis(300));
        self.request_redraw();
    }

    fn refresh_hover(&mut self, layout: &ChromeLayout) {
        let href = if self.newtab_active()
            || self.menu_open
            || self.customize_open
            || layout.hit_test(self.cursor.0, self.cursor.1) != HitTarget::Viewport
        {
            None
        } else {
            self.browser
                .link_at(self.cursor.0, self.cursor.1, &layout.viewport)
        };
        self.browser
            .set_hover(href.filter(|s| !s.starts_with("action:")));
    }

    // A page that returned only a script shell needs a visible way out.
    // This is part of the browser UI. Web content cannot invoke the handoff.
    fn web_button(&self, vp: Rect) -> Option<Rect> {
        let tab = self.browser.active_tab();
        if self.private
            || self.menu_open
            || self.customize_open
            || self.drawers.focus
            || tab.loading
            || !tab.web.html
            || tab.web.simple
            || !pages::is_http_url(&tab.url)
            || vp.w < 300.
            || vp.h < 100.
        {
            return None;
        }
        let page = tab.layout.as_ref()?;
        if !page.links.is_empty() || !page.text_runs.is_empty() {
            return None;
        }
        Some(Rect::new(
            vp.x + (vp.w - 248.) / 2.,
            vp.bottom() - 72.,
            248.,
            44.,
        ))
    }

    fn desired_cursor(&self, target: HitTarget, over_link: bool) -> CursorKind {
        match target {
            HitTarget::UrlField | HitTarget::SearchField | HitTarget::CustomizeField(_) => {
                CursorKind::Text
            }
            HitTarget::NewTab
            | HitTarget::Tab(_)
            | HitTarget::CloseTab(_)
            | HitTarget::Back
            | HitTarget::Forward
            | HitTarget::Reload
            | HitTarget::LeftGrip
            | HitTarget::RightGrip
            | HitTarget::PanelToggle
            | HitTarget::Star
            | HitTarget::Gear
            | HitTarget::Menu
            | HitTarget::MenuItem(_)
            | HitTarget::SearchSubmit
            | HitTarget::Pin(_)
            | HitTarget::RailPin(_)
            | HitTarget::PinAdd
            | HitTarget::Customize
            | HitTarget::CustomizeClose
            | HitTarget::CustomizeSave
            | HitTarget::CustomizeCancel
            | HitTarget::PinEdit(_)
            | HitTarget::PinRemove(_)
            | HitTarget::PinUp(_)
            | HitTarget::PinDown(_)
            | HitTarget::ClockToggle => CursorKind::Pointer,
            HitTarget::Viewport if over_link => CursorKind::Pointer,
            _ => CursorKind::Default,
        }
    }

    fn update_cursor_icon(&mut self, layout: &ChromeLayout) {
        let target = layout.hit_test(self.cursor.0, self.cursor.1);
        let over_link = !self.newtab_active()
            && self
                .browser
                .tabs
                .get(self.browser.active)
                .and_then(|t| t.hover_href.as_ref())
                .is_some();
        let kind = self.desired_cursor(
            target,
            over_link
                || self
                    .web_button(layout.viewport)
                    .is_some_and(|r| r.contains(self.cursor.0, self.cursor.1)),
        );
        if kind != self.last_cursor_kind {
            self.last_cursor_kind = kind;
            if let Some(ws) = &self.window {
                ws.window.set_cursor(match kind {
                    CursorKind::Pointer => CursorIcon::Pointer,
                    CursorKind::Text => CursorIcon::Text,
                    CursorKind::Default => CursorIcon::Default,
                });
            }
        }
    }

    // ---- Caret / focus helpers ------------------------------------------

    fn reset_caret(&mut self) {
        self.caret_visible = true;
        self.next_caret_blink = Instant::now() + CARET_BLINK;
    }

    fn any_text_focus(&self) -> bool {
        self.browser.address.focused
            || self.browser.active_tab().find.is_some()
            || self.search_focused
            || (self.customize_open && self.customize_focus.is_some())
    }

    fn unfocus_search(&mut self) {
        self.search_focused = false;
        self.search_select_all = false;
    }

    fn unfocus_all_fields(&mut self) {
        self.browser.unfocus_address();
        self.unfocus_search();
        self.customize_focus = None;
        self.customize_select_all = false;
    }

    fn focus_search(&mut self) {
        self.menu_open = false;
        self.browser.unfocus_address();
        if self.customize_open {
            self.customize_open = false;
            self.customize_focus = None;
            self.customize_editing = None;
            self.customize_error = None;
        }
        self.search_focused = true;
        self.search_select_all = true;
        self.search_caret = self.search_text.len();
        self.reset_caret();
    }

    fn focus_address(&mut self) {
        self.suggestion = None;
        self.menu_open = false;
        if self.customize_open {
            self.customize_open = false;
            self.customize_focus = None;
            self.customize_editing = None;
            self.customize_error = None;
        }
        self.unfocus_search();
        self.browser.focus_address(true);
        self.reset_caret();
    }

    // ---- Search field editing -------------------------------------------

    fn search_insert(&mut self, text: &str) {
        if !self.search_focused {
            return;
        }
        if self.search_select_all {
            self.search_text.clear();
            self.search_caret = 0;
            self.search_select_all = false;
        }
        let insert = single_line(text);
        self.search_text.insert_str(self.search_caret, &insert);
        self.search_caret += insert.len();
        self.reset_caret();
    }

    fn search_backspace(&mut self) {
        if !self.search_focused {
            return;
        }
        if self.search_select_all {
            self.search_text.clear();
            self.search_caret = 0;
            self.search_select_all = false;
        } else if let Some((at, _)) = self.search_text[..self.search_caret]
            .char_indices()
            .next_back()
        {
            self.search_text.remove(at);
            self.search_caret = at;
        }
        self.reset_caret();
    }

    fn search_select_all(&mut self) {
        if self.search_focused {
            self.search_select_all = true;
        }
    }

    fn search_paste(&mut self) {
        if let Some(text) = clipboard_text() {
            self.search_insert(&text);
        }
    }

    fn submit_search(&mut self) {
        let query = self.search_text.trim().to_string();
        if query.is_empty() {
            self.reset_caret();
            self.request_redraw();
            return;
        }
        self.unfocus_search();
        self.search_text.clear();
        self.search_caret = 0;
        self.browser.navigate(&query);
        self.after_action();
    }

    // ---- Customize panel state ------------------------------------------

    fn open_customize(&mut self, editing: Option<usize>) {
        self.menu_open = false;
        self.browser.unfocus_address();
        self.unfocus_search();
        self.customize_open = true;
        self.customize_error = None;
        match editing {
            Some(index) if index < self.pins.len() => {
                self.customize_editing = Some(index);
                self.customize_name = self.pins[index].label.clone();
                self.customize_url = self.pins[index].url.clone();
                self.customize_focus = Some(FormField::Name);
            }
            _ => {
                self.customize_editing = None;
                self.customize_name.clear();
                self.customize_url.clear();
                self.customize_focus = Some(FormField::Name);
            }
        }
        self.customize_select_all = true;
        self.reset_caret();
    }

    fn close_customize(&mut self) {
        self.customize_open = false;
        self.customize_focus = None;
        self.customize_select_all = false;
        self.customize_editing = None;
        self.customize_error = None;
        self.customize_name.clear();
        self.customize_url.clear();
    }

    fn customize_field_mut(&mut self, field: FormField) -> &mut String {
        match field {
            FormField::Name => &mut self.customize_name,
            FormField::Url => &mut self.customize_url,
        }
    }

    fn customize_insert(&mut self, field: FormField, text: &str) {
        if self.customize_select_all {
            self.customize_field_mut(field).clear();
            self.customize_select_all = false;
        }
        self.customize_field_mut(field).push_str(&single_line(text));
        self.customize_error = None;
        self.reset_caret();
    }

    fn customize_backspace(&mut self, field: FormField) {
        if self.customize_select_all {
            self.customize_field_mut(field).clear();
            self.customize_select_all = false;
        } else {
            self.customize_field_mut(field).pop();
        }
        self.customize_error = None;
        self.reset_caret();
    }

    fn customize_paste(&mut self, field: FormField) {
        if let Some(text) = clipboard_text() {
            self.customize_insert(field, &text);
        }
    }

    fn customize_switch_field(&mut self, backwards: bool) {
        let next = match (self.customize_focus, backwards) {
            (Some(FormField::Name), false) => Some(FormField::Url),
            (Some(FormField::Url), true) => Some(FormField::Name),
            (None, true) => Some(FormField::Url),
            _ => Some(FormField::Name),
        };
        self.customize_focus = next;
        self.customize_select_all = false;
        self.reset_caret();
    }

    fn customize_submit(&mut self) {
        let url = match normalize_pin_url(&self.customize_url) {
            Ok(url) => url,
            Err(err) => {
                self.customize_error = Some(err);
                self.customize_focus = Some(FormField::Url);
                self.customize_select_all = false;
                return;
            }
        };
        let label = self.customize_name.trim();
        let label = if label.is_empty() {
            label_from_url(&url)
        } else {
            label.to_string()
        };
        let icon = pin_icon_for_url(&url).to_string();
        let updated = PinSetting { label, url, icon };
        if let Some(index) = self.customize_editing {
            if index < self.pins.len() {
                self.pins[index] = updated;
            } else {
                self.customize_editing = None;
            }
        } else {
            if self.pins.len() >= MAX_PINS {
                self.customize_error = Some(format!(
                    "You can pin up to {MAX_PINS} sites; remove one first"
                ));
                return;
            }
            self.pins.push(updated);
        }
        self.customize_error = None;
        self.customize_editing = None;
        self.customize_name.clear();
        self.customize_url.clear();
        self.customize_focus = Some(FormField::Name);
        self.customize_select_all = false;
        self.after_action();
    }

    fn default_action_for_editing(&mut self) {
        self.customize_editing = None;
        self.customize_name.clear();
        self.customize_url.clear();
        self.customize_focus = Some(FormField::Name);
        self.customize_select_all = false;
        self.customize_error = None;
        self.reset_caret();
    }

    fn remove_pin(&mut self, index: usize) {
        if index >= self.pins.len() {
            return;
        }
        self.pins.remove(index);
        match self.customize_editing {
            Some(e) if e == index => {
                self.customize_editing = None;
                self.customize_name.clear();
                self.customize_url.clear();
            }
            Some(e) if e > index => self.customize_editing = Some(e - 1),
            _ => {}
        }
        self.after_action();
    }

    fn move_pin(&mut self, index: usize, up: bool) {
        let len = self.pins.len();
        let target = if up {
            if index == 0 {
                return;
            }
            index - 1
        } else {
            if index + 1 >= len {
                return;
            }
            index + 1
        };
        self.pins.swap(index, target);
        if let Some(e) = self.customize_editing {
            if e == index {
                self.customize_editing = Some(target);
            } else if e == target {
                self.customize_editing = Some(index);
            }
        }
        self.after_action();
    }

    fn toggle_clock_format(&mut self) {
        self.clock_24h = !self.clock_24h;
        self.clock_key = None;
        self.after_action();
    }

    fn toggle_rail(&mut self) {
        self.drawers.reset();
        self.rail_collapsed = !self.rail_collapsed;
        self.sidebar_scroll = 0.0;
        self.after_action();
    }

    fn toggle_menu(&mut self) {
        self.context = None;
        if self.menu_open {
            self.menu_open = false;
            self.request_redraw();
        } else {
            if self.customize_open {
                self.close_customize();
            }
            self.browser.unfocus_address();
            self.unfocus_search();
            self.menu_offset = 0;
            self.menu_open = true;
            self.request_redraw();
        }
    }

    fn toggle_customize(&mut self) {
        if self.customize_open {
            self.close_customize();
            self.request_redraw();
        } else {
            self.open_customize(None);
            self.request_redraw();
        }
    }

    fn star_toggle(&mut self) {
        let Some(tab) = self.browser.tabs.get(self.browser.active) else {
            return;
        };
        let url = tab.url.clone();
        if !pages::is_http_url(&url) {
            self.open_internal("arete://bookmarks");
            return;
        }
        if let Some(index) = self.library.bookmarks.iter().position(|pin| pin.url == url) {
            self.library.bookmarks.remove(index);
            self.notify("Bookmark removed");
        } else if arete_network::validate_url(&url).is_ok() {
            self.library
                .bookmarks
                .insert(0, PinSetting::new(&tab.title, &url));
            self.notify("Bookmark saved");
        }
        self.after_action();
    }

    // ---- Input ----------------------------------------------------------

    fn click(&mut self, x: f32, y: f32) {
        if self.dock_preview.take().is_some() {
            self.dock_accum = 0.;
            self.dock_select.set_target(self.browser.active as f32);
        }
        let layout = self.layout();
        if matches!(
            layout.hit_test(x, y),
            HitTarget::Viewport | HitTarget::UrlField
        ) {
            self.drawers.reset();
        }
        if self.find_click(&layout, x, y) || self.popup_click(x, y, &layout) {
            return;
        }
        let target = layout.hit_test(x, y);
        if !matches!(target, HitTarget::Menu | HitTarget::MenuItem(_)) {
            self.browser.tabs[self.browser.active].web.focus = None;
        }
        match target {
            HitTarget::NewTab => {
                self.browser.new_tab(NEWTAB_URL);
                self.focus_address();
                self.plus_scale.snap(0.9);
                self.after_action();
            }
            HitTarget::Tab(i) => {
                self.browser.select_tab(i);
                self.drag_tab = Some(i);
                self.after_action();
            }
            HitTarget::CloseTab(i) => {
                self.browser.close_tab(i);
                self.after_action();
            }
            HitTarget::Back => {
                self.browser.back();
                self.unfocus_search();
                self.after_action();
            }
            HitTarget::Forward => {
                self.browser.forward();
                self.unfocus_search();
                self.after_action();
            }
            HitTarget::Reload => {
                if !self.browser.stop_loading() {
                    self.browser.reload();
                }
                self.after_action();
            }
            HitTarget::UrlField => {
                self.focus_address();
                self.request_redraw();
            }
            HitTarget::Viewport => {
                if self
                    .web_button(layout.viewport)
                    .is_some_and(|r| r.contains(x, y))
                {
                    self.activate_menu_item(arete_ui::MenuItem::Compatibility);
                    return;
                }
                self.browser.unfocus_address();
                self.unfocus_search();
                if self.newtab_active() {
                    self.scene_dragging = Some((y, Instant::now()));
                } else {
                    self.page_click(x, y, layout.viewport);
                }
                self.after_action();
            }
            HitTarget::ScenePrev => {
                self.travel.step(-1.0);
                self.request_redraw();
            }
            HitTarget::SceneNext => {
                self.travel.step(1.0);
                self.request_redraw();
            }
            HitTarget::Sidebar | HitTarget::None => {
                self.browser.unfocus_address();
                self.unfocus_search();
                self.request_redraw();
            }
            HitTarget::LeftGrip | HitTarget::RightGrip => {
                let side = usize::from(target == HitTarget::RightGrip);
                self.unfocus_all_fields();
                self.drawers.grab(side, x);
                self.request_redraw();
            }
            HitTarget::PanelToggle => self.toggle_rail(),
            HitTarget::Star => self.star_toggle(),
            HitTarget::Gear => self.toggle_customize(),
            HitTarget::Menu => self.toggle_menu(),
            HitTarget::MenuItem(item) => self.activate_menu_item(item),
            HitTarget::SearchField => {
                self.focus_search();
                self.request_redraw();
            }
            HitTarget::SearchSubmit => {
                self.focus_search();
                self.submit_search();
            }
            HitTarget::Pin(i) => {
                if let Some(url) = self.pins.get(i).map(|pin| pin.url.clone()) {
                    self.unfocus_search();
                    self.browser.unfocus_address();
                    self.browser.go(url);
                    self.after_action();
                }
            }
            HitTarget::RailPin(i) => {
                if let Some(url) = self.pins.get(i).map(|pin| pin.url.clone()) {
                    self.browser.unfocus_address();
                    self.unfocus_search();
                    self.browser.go(url);
                    self.after_action();
                }
            }
            HitTarget::PinAdd => self.open_customize(None),
            HitTarget::Customize => self.open_customize(None),
            HitTarget::CustomizeClose => self.close_customize(),
            HitTarget::CustomizeField(field) => {
                self.customize_focus = Some(field);
                self.customize_select_all = true;
                self.customize_error = None;
                self.reset_caret();
            }
            HitTarget::CustomizeSave => self.customize_submit(),
            HitTarget::CustomizeCancel => self.default_action_for_editing(),
            HitTarget::PinEdit(i) => self.open_customize(Some(i)),
            HitTarget::PinRemove(i) => self.remove_pin(i),
            HitTarget::PinUp(i) => self.move_pin(i, true),
            HitTarget::PinDown(i) => self.move_pin(i, false),
            HitTarget::ClockToggle => self.toggle_clock_format(),
            HitTarget::Overlay => {}
            HitTarget::DismissOverlay => {
                self.menu_open = false;
                self.close_customize();
            }
        }
        self.request_redraw();
    }

    fn activate_menu_item(&mut self, item: arete_ui::MenuItem) {
        use arete_ui::MenuItem;
        self.menu_open = false;
        self.context = None;
        match item {
            MenuItem::NewTab => {
                self.browser.new_tab(NEWTAB_URL);
                self.unfocus_all_fields();
                self.after_action();
            }
            MenuItem::Reload => {
                self.browser.reload();
                self.after_action();
            }
            MenuItem::Customize => self.open_customize(None),
            MenuItem::Sidebar => self.toggle_rail(),
            MenuItem::About => {
                self.unfocus_all_fields();
                self.browser.navigate("arete://welcome");
                self.after_action();
            }
            MenuItem::CloseTab => {
                let active = self.browser.active;
                self.browser.close_tab(active);
                self.after_action();
            }
            MenuItem::Fullscreen => {
                self.drawers.reset();
                self.drawers.focus = !self.drawers.focus;
                if let Some(ws) = &self.window {
                    ws.window.set_fullscreen(
                        self.drawers
                            .focus
                            .then_some(winit::window::Fullscreen::Borderless(None)),
                    );
                }
            }
            MenuItem::Exit => self.exit_requested = true,
            MenuItem::ZoomIn | MenuItem::ZoomOut | MenuItem::ZoomReset => {
                self.set_zoom(match item {
                    MenuItem::ZoomIn => self.zoom + 0.1,
                    MenuItem::ZoomOut => self.zoom - 0.1,
                    _ => 1.,
                });
                self.menu_open = true;
            }
            MenuItem::NewWindow => {
                if let Err(e) = std::env::current_exe().and_then(|exe| {
                    std::process::Command::new(exe)
                        .arg(if self.private {
                            "--private"
                        } else {
                            "--new-window"
                        })
                        .spawn()
                }) {
                    self.notify(&e.to_string());
                }
            }
            MenuItem::Find => {
                if self.newtab_active() {
                    self.focus_search()
                } else {
                    self.find_key(&Key::Character("f".into()), true, false);
                }
            }
            other => self.extra_action(other),
        }
        self.request_redraw();
    }

    fn wheel_delta(delta: MouseScrollDelta) -> f32 {
        match delta {
            MouseScrollDelta::LineDelta(_, y) => -y * 56.0,
            MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
        }
    }

    /// Wheel over the collapsed dock previews tabs. The tab is activated only
    /// after the gesture settles, so trackpad momentum cannot fire a burst of
    /// page loads or switches.
    fn dock_wheel(&mut self, dy: f32) {
        let count = self.browser.tabs.len();
        if count == 0 {
            return;
        }
        self.dock_accum += dy;
        let mut index = self.dock_preview.unwrap_or(self.browser.active);
        // Positive delta scrolls the page down, so it moves down the tab list.
        // One wheel notch is about 160 units, i.e. one tab.
        while self.dock_accum >= 160.0 {
            self.dock_accum -= 160.0;
            index = (index + 1).min(count - 1);
        }
        while self.dock_accum <= -160.0 {
            self.dock_accum += 160.0;
            index = index.saturating_sub(1);
        }
        let layout = self.layout();
        if let Some(slot) = layout.tabs.get(index) {
            let clip = layout.sidebar_content_clip();
            self.sidebar_scroll = (layout.sidebar_scroll
                + (slot.row.bottom() - clip.bottom() + 2.).max(0.)
                + (slot.row.y - clip.y - 2.).min(0.))
            .max(0.);
        }
        self.dock_preview = Some(index);
        self.dock_select.set_target(index as f32);
        self.dock_wheel_at = Instant::now();
        self.request_redraw();
    }

    /// Wheel over the pinned dock. Collapsed, it moves the selection preview
    /// and auto-scrolls the icon list; expanded, it scrolls the whole list.
    /// A pinned site is only opened by a click, never by momentum.
    fn pin_wheel(&mut self, dy: f32, layout: &ChromeLayout) {
        let count = self.pins.len();
        if count == 0 {
            return;
        }
        self.pin_wheel_at = Instant::now();
        if layout.pin_expanded && count as f32 * 42. + 20. > layout.pin_dock.h {
            let max = (count as f32 * 42.0 + 20.0 - layout.pin_dock.h).max(0.0);
            self.pin_scroll = (layout.pin_scroll + dy).clamp(0.0, max);
            self.request_redraw();
            return;
        }
        self.pin_scroll = layout.pin_scroll;
        self.pin_accum += dy;
        let mut index = self
            .pin_select
            .target()
            .round()
            .clamp(0.0, (count - 1) as f32) as usize;
        while self.pin_accum >= 160.0 {
            self.pin_accum -= 160.0;
            index = (index + 1).min(count - 1);
        }
        while self.pin_accum <= -160.0 {
            self.pin_accum += 160.0;
            index = index.saturating_sub(1);
        }
        self.pin_select.set_target(index as f32);
        let step = if layout.pin_expanded { 42. } else { 44. };
        let visible = (layout.pin_dock.h - 20.0).max(step);
        let top = index as f32 * step;
        if top < self.pin_scroll {
            self.pin_scroll = top;
        } else if top + step > self.pin_scroll + visible {
            self.pin_scroll = top + step - visible;
        }
        self.request_redraw();
    }

    fn handle_wheel(&mut self, delta: MouseScrollDelta) {
        let (cx, cy) = self.cursor;
        if cx < 0.0 || cy < 0.0 {
            return;
        }
        let layout = self.layout();
        let s = self.scale().max(0.01);
        let mut dy = Self::wheel_delta(delta);
        if self.menu_open
            && let Some(menu) = &layout.menu_panel
            && menu.grouped
            && dy.is_finite()
            && dy != 0.
        {
            self.menu_offset = if dy > 0. {
                (menu.offset + 1).min(menu.limit)
            } else {
                menu.offset.saturating_sub(1)
            };
            self.request_redraw();
            return;
        }
        if self.menu_open || self.customize_open || !dy.is_finite() {
            return;
        }
        dy = dy.clamp(-1600., 1600.);
        let mut dx = match delta {
            MouseScrollDelta::PixelDelta(p) => {
                dy /= s;
                -(p.x as f32) / s
            }
            MouseScrollDelta::LineDelta(x, _) => -x * 56.,
        };
        // Keep native page panning on overflowing pages. The edge zones
        // are explicit overrides. Shift+wheel is always reserved for content.
        if !self.modifier_state.shift_key()
            && dx.abs() > dy.abs() * 1.5
            && layout.viewport.contains(cx, cy)
            && !self.drawers.dragging()
            && (self.newtab_active()
                || self.browser.active_tab().overflow_x < 1.
                || cx <= 32.
                || cx >= layout.window.w - 32.)
            && (dx < 0. || !self.pins.is_empty())
            && self.drawers.swipe(-dx, Instant::now())
        {
            self.request_redraw();
            return;
        }
        if layout.viewport.contains(cx, cy)
            && !self.newtab_active()
            && !layout.sidebar.contains(cx, cy)
            && !layout.pin_dock.contains(cx, cy)
        {
            if self.modifier_state.shift_key() && dx == 0. {
                dx = dy;
                dy = 0.;
            }
            if dx != 0. && dx.is_finite() {
                let tab = &mut self.browser.tabs[self.browser.active];
                tab.scroll_x = (tab.scroll_x + dx).clamp(0., tab.overflow_x);
                self.refresh_hover(&layout);
                self.request_redraw();
            }
        }
        if dy == 0. {
            return;
        }
        if layout.pin_dock.contains(cx, cy)
            || (self.drawers.open == Some(1) && layout.edge(cx, cy) == Some(1))
        {
            let amount = match delta {
                MouseScrollDelta::LineDelta(_, y)
                    if self.pins.len() as f32 * 42. + 20. <= layout.pin_dock.h =>
                {
                    -y.signum() * 160.0
                }
                _ => dy,
            };
            self.pin_wheel(amount, &layout);
            return;
        }
        if layout.sidebar.contains(cx, cy)
            || (self.drawers.open == Some(0) && layout.edge(cx, cy) == Some(0))
        {
            if self.rail_collapsed
                || layout.collapsed
                || layout.sidebar_content_height <= layout.sidebar_content_clip().h
            {
                let amount = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y.signum() * 160.0,
                    _ => dy * 2.0,
                };
                self.dock_wheel(amount);
            } else {
                let clip = layout.sidebar_content_clip();
                let max = (layout.sidebar_content_height - clip.h).max(0.0);
                self.sidebar_scroll = (layout.sidebar_scroll + dy).clamp(0.0, max);
                self.request_redraw();
            }
            return;
        }
        if self.newtab_active() && layout.hit_test(cx, cy) == HitTarget::Viewport {
            let now = Instant::now();
            let dt = now
                .duration_since(self.scene_wheel_at)
                .as_secs_f32()
                .min(0.04);
            self.scene_wheel_at = now;
            let scale = (layout.viewport.h * 0.6).clamp(280.0, 520.0);
            self.travel.drag(dy / scale, dt);
            self.scene_hold_at = Some(now + Duration::from_millis(145));
            self.request_redraw();
            return;
        }
        if layout.viewport.contains(cx, cy) && !self.newtab_active() {
            self.browser.scroll_by(dy, layout.viewport.h);
            let layout = self.layout();
            self.refresh_hover(&layout);
            self.request_redraw();
        }
    }

    fn handle_key(&mut self, event: &winit::event::KeyEvent) {
        let ctrl = self.modifier_state.control_key();
        let alt = self.modifier_state.alt_key();
        let shift = self.modifier_state.shift_key();
        let key = &event.logical_key;
        if key == &Key::Named(NamedKey::F11) && !event.repeat {
            self.activate_menu_item(arete_ui::MenuItem::Fullscreen);
            return;
        }
        if ctrl
            && !alt
            && !event.repeat
            && let Some(item) = match key {
                Key::Named(NamedKey::Delete) if shift => Some(arete_ui::MenuItem::Privacy),
                Key::Character(c) if c == "," => Some(arete_ui::MenuItem::Settings),
                Key::Character(c) if !shift && c.eq_ignore_ascii_case("n") => {
                    Some(arete_ui::MenuItem::NewWindow)
                }
                _ => None,
            }
        {
            self.activate_menu_item(item);
            self.request_redraw();
            return;
        }
        if key == &Key::Named(NamedKey::Escape) && self.drawers.open.is_some() {
            self.drawers.reset();
            self.dock_preview = None;
            self.dock_accum = 0.;
            self.dock_select.set_target(self.browser.active as f32);
            self.request_redraw();
            return;
        }
        if self.edit_key(key, ctrl, alt, shift) {
            self.request_redraw();
            return;
        }

        // Landing-scene keyboard travel; webpages keep their scrolling keys.
        if self.newtab_active()
            && !ctrl
            && !alt
            && !self.any_text_focus()
            && !self.menu_open
            && !self.customize_open
            && matches!(
                key,
                Key::Named(
                    NamedKey::ArrowDown
                        | NamedKey::ArrowRight
                        | NamedKey::PageDown
                        | NamedKey::ArrowUp
                        | NamedKey::ArrowLeft
                        | NamedKey::PageUp
                        | NamedKey::Home
                        | NamedKey::End
                )
            )
        {
            match key {
                Key::Named(NamedKey::ArrowDown | NamedKey::ArrowRight | NamedKey::PageDown) => {
                    self.travel.step(1.0)
                }
                Key::Named(NamedKey::ArrowUp | NamedKey::ArrowLeft | NamedKey::PageUp) => {
                    self.travel.step(-1.0)
                }
                Key::Named(NamedKey::Home) => self.travel.go(0.0),
                Key::Named(NamedKey::End) => self.travel.go(2.0),
                _ => {}
            }
            self.request_redraw();
            return;
        }

        // Customize panel handles its own fields and dismissal first.
        if self.customize_open {
            if matches!(key, Key::Named(NamedKey::Escape)) {
                self.close_customize();
                self.request_redraw();
                return;
            }
            if matches!(key, Key::Named(NamedKey::Tab)) {
                self.customize_switch_field(shift);
                self.request_redraw();
                return;
            }
            if matches!(key, Key::Named(NamedKey::Enter)) {
                self.customize_submit();
                self.request_redraw();
                return;
            }
            if let Some(field) = self.customize_focus {
                match key {
                    Key::Named(NamedKey::Backspace) => {
                        self.customize_backspace(field);
                        self.request_redraw();
                        return;
                    }
                    Key::Character(text) if ctrl && text.eq_ignore_ascii_case("a") => {
                        self.customize_select_all = true;
                        self.request_redraw();
                        return;
                    }
                    Key::Character(text) if ctrl && text.eq_ignore_ascii_case("v") => {
                        self.customize_paste(field);
                        self.request_redraw();
                        return;
                    }
                    Key::Character(text) if !ctrl && !alt => {
                        self.customize_insert(field, text);
                        self.request_redraw();
                        return;
                    }
                    _ => {}
                }
            } else if matches!(key, Key::Named(NamedKey::Tab)) {
                self.customize_switch_field(shift);
                return;
            }
        }

        if self.menu_open && matches!(key, Key::Named(NamedKey::Escape)) {
            self.menu_open = false;
            self.request_redraw();
            return;
        }

        if self.browser.address.focused {
            match key {
                Key::Named(NamedKey::Enter) => {
                    if let Some(url) = self
                        .suggestion
                        .and_then(|i| self.suggestions().get(i).cloned())
                    {
                        self.browser.go(url);
                    } else {
                        self.browser.commit_address();
                    }
                    let layout = self.layout();
                    self.refresh_hover(&layout);
                    self.after_action();
                    return;
                }
                Key::Named(NamedKey::Escape) => {
                    self.browser.cancel_address();
                    self.request_redraw();
                    return;
                }
                Key::Named(NamedKey::Backspace) => {
                    self.browser.address_backspace();
                    self.reset_caret();
                    self.request_redraw();
                    return;
                }
                Key::Character(text) if ctrl && text.eq_ignore_ascii_case("a") => {
                    self.browser.address_select_all();
                    self.request_redraw();
                    return;
                }
                Key::Character(text) if ctrl && text.eq_ignore_ascii_case("v") => {
                    if let Some(pasted) = clipboard_text() {
                        self.browser.address_type(&single_line(&pasted));
                        self.reset_caret();
                    }
                    self.request_redraw();
                    return;
                }
                Key::Character(text)
                    if ctrl
                        && (text.eq_ignore_ascii_case("l")
                            || text.eq_ignore_ascii_case("t")
                            || text.eq_ignore_ascii_case("w")
                            || text.eq_ignore_ascii_case("r")
                            || text.eq_ignore_ascii_case("f")
                            || text.eq_ignore_ascii_case("b")) =>
                {
                    // fall through to global shortcuts
                }
                Key::Named(NamedKey::Tab) => {}
                Key::Character(text) if !ctrl && !alt => {
                    self.browser.address_type(text);
                    self.reset_caret();
                    self.request_redraw();
                    return;
                }
                _ => {}
            }
        }

        if self.search_focused {
            match key {
                Key::Named(NamedKey::Enter) => {
                    self.submit_search();
                    return;
                }
                Key::Named(NamedKey::Escape) => {
                    self.unfocus_search();
                    self.request_redraw();
                    return;
                }
                Key::Named(NamedKey::Backspace) => {
                    self.search_backspace();
                    self.request_redraw();
                    return;
                }
                Key::Character(text) if ctrl && text.eq_ignore_ascii_case("a") => {
                    self.search_select_all();
                    self.request_redraw();
                    return;
                }
                Key::Character(text) if ctrl && text.eq_ignore_ascii_case("v") => {
                    self.search_paste();
                    self.request_redraw();
                    return;
                }
                Key::Character(text)
                    if ctrl
                        && (text.eq_ignore_ascii_case("l")
                            || text.eq_ignore_ascii_case("t")
                            || text.eq_ignore_ascii_case("w")
                            || text.eq_ignore_ascii_case("r")
                            || text.eq_ignore_ascii_case("f")
                            || text.eq_ignore_ascii_case("b")) =>
                {
                    // fall through to global shortcuts
                }
                Key::Named(NamedKey::Tab) => {}
                Key::Character(text) if !ctrl && !alt => {
                    self.search_insert(text);
                    self.request_redraw();
                    return;
                }
                _ => {}
            }
        }

        match key {
            Key::Character(text) if ctrl => {
                let lower = text.to_ascii_lowercase();
                match lower.as_str() {
                    "t" if shift => {
                        self.browser.reopen_closed();
                        self.after_action();
                    }
                    "t" => {
                        self.browser.new_tab(NEWTAB_URL);
                        self.focus_address();
                        self.after_action();
                    }
                    "w" => {
                        let active = self.browser.active;
                        self.browser.close_tab(active);
                        self.after_action();
                    }
                    "d" => self.star_toggle(),
                    "h" => self.open_internal("arete://history"),
                    "j" => self.open_internal("arete://downloads"),
                    "s" => self.save_download(),
                    "n" if shift => self.extra_action(arete_ui::MenuItem::Private),
                    "o" if shift => self.open_internal("arete://bookmarks"),
                    "l" => {
                        self.focus_address();
                        self.request_redraw();
                    }
                    "f" => {
                        if self.newtab_active() {
                            self.focus_search();
                            self.request_redraw();
                        }
                    }
                    "b" => self.toggle_rail(),
                    "=" | "+" => self.set_zoom(self.zoom + 0.1),
                    "-" | "_" => self.set_zoom(self.zoom - 0.1),
                    "0" => self.set_zoom(1.0),
                    "r" => {
                        self.browser.reload();
                        self.after_action();
                    }
                    _ => {
                        if let Some(c) = lower.chars().next()
                            && let Some(n) = c.to_digit(10)
                            && n >= 1
                        {
                            self.browser.select_tab_number(n as usize);
                            self.after_action();
                        }
                    }
                }
            }
            Key::Character(text) if !ctrl && !alt && text == "/" => {
                if self.newtab_active()
                    && !self.browser.address.focused
                    && !self.search_focused
                    && !self.menu_open
                    && !self.customize_open
                {
                    self.focus_search();
                    self.request_redraw();
                }
            }
            Key::Named(NamedKey::F9) => self.extra_action(arete_ui::MenuItem::SimpleView),
            Key::Named(NamedKey::F5) => {
                self.browser.reload();
                self.after_action();
            }
            Key::Named(NamedKey::Escape) => {
                if self.menu_open {
                    self.menu_open = false;
                    self.request_redraw();
                } else if self.customize_open {
                    self.close_customize();
                    self.request_redraw();
                } else if !self.browser.address.focused
                    && !self.search_focused
                    && self.browser.stop_loading()
                {
                    self.after_action();
                } else if self.search_focused {
                    self.unfocus_search();
                    self.request_redraw();
                }
            }
            Key::Named(NamedKey::ArrowLeft) if alt => {
                self.browser.back();
                self.unfocus_search();
                self.after_action();
            }
            Key::Named(NamedKey::ArrowRight) if alt => {
                self.browser.forward();
                self.unfocus_search();
                self.after_action();
            }
            Key::Named(NamedKey::Tab) if ctrl => {
                self.browser.cycle_tab(if shift { -1 } else { 1 });
                self.after_action();
            }
            Key::Named(NamedKey::ArrowDown) if ctrl => {
                self.browser.cycle_tab(1);
                self.after_action();
            }
            Key::Named(NamedKey::ArrowUp) if ctrl => {
                self.browser.cycle_tab(-1);
                self.after_action();
            }
            Key::Named(NamedKey::PageDown) if !ctrl => self.scroll_page(1.0),
            Key::Named(NamedKey::PageUp) if !ctrl => self.scroll_page(-1.0),
            Key::Named(NamedKey::ArrowDown) => self.scroll_page(0.08),
            Key::Named(NamedKey::ArrowUp) => self.scroll_page(-0.08),
            Key::Named(NamedKey::Space) => self.scroll_page(if shift { -1. } else { 1. }),
            Key::Named(NamedKey::F6) => {
                self.focus_address();
                self.request_redraw();
            }
            Key::Named(NamedKey::Home) if alt => {
                self.browser.go(NEWTAB_URL.into());
                self.after_action();
            }
            Key::Named(NamedKey::Home)
                if !ctrl && !self.browser.address.focused && !self.search_focused =>
            {
                self.scroll_page(-1.0e9)
            }
            Key::Named(NamedKey::End)
                if !ctrl && !self.browser.address.focused && !self.search_focused =>
            {
                self.scroll_page(1.0e9)
            }
            _ => {}
        }
    }

    fn scroll_page(&mut self, factor: f32) {
        let layout = self.layout();
        let amount = if factor.abs() > 100.0 {
            factor
        } else {
            factor * layout.viewport.h * 0.85
        };
        self.browser.scroll_by(amount, layout.viewport.h);
        self.refresh_hover(&layout);
        self.request_redraw();
    }

    fn handle_repeat_backspace(&mut self) {
        if self.customize_open
            && let Some(field) = self.customize_focus
        {
            self.customize_backspace(field);
            self.request_redraw();
            return;
        }
        if self.search_focused {
            self.search_backspace();
            self.request_redraw();
            return;
        }
        if self.browser.address.focused {
            self.browser.address_backspace();
            self.reset_caret();
            self.request_redraw();
        }
    }

    fn build_view(&self) -> ChromeView {
        let tab = self.browser.active_tab();
        let is_newtab = is_newtab_url(&tab.url);
        let star_active = self.library.bookmarks.iter().any(|pin| pin.url == tab.url);
        let site = origin(&tab.url).unwrap_or_default();
        ChromeView {
            tabs: self
                .browser
                .tabs
                .iter()
                .enumerate()
                .map(|(i, t)| TabView {
                    title: t.title.clone(),
                    active: i == self.browser.active,
                    loading: t.loading,
                    newtab: is_newtab_url(&t.url),
                    pinned: t.pinned,
                    audio: self
                        .player
                        .as_ref()
                        .is_some_and(|(nav, _)| *nav == t.doc_nav),
                    favicon: t
                        .web
                        .images
                        .get(&AssetId::Node(t.doc.root()))
                        .map(|tex| tex.id),
                })
                .collect(),
            address_text: if self.browser.address.focused {
                self.browser.address.text.clone()
            } else {
                tab.url.clone()
            },
            address_focused: self.browser.address.focused,
            address_caret: self.browser.address.focused && self.caret_visible,
            address_selection: self.browser.address.focused && self.browser.address.select_all,
            address_offset: 0.,
            search_offset: 0.,
            search_selection: self.search_focused
                && self.search_select_all
                && !self.search_text.is_empty(),
            suggestions: self.suggestions(),
            suggestion: self.suggestion,
            shields_off: self.library.exceptions.contains(&site),
            scripts_allowed: self.library.scripts.contains(&site),
            private: self.private,
            playing: self.player.as_ref().map(|(_, p)| p.paused),
            security: if pages::is_http_url(&tab.url) && tab.web.response.is_none() {
                Security::Unknown
            } else {
                security_for(&tab.url)
            },
            can_back: tab.can_back(),
            can_forward: tab.can_forward(),
            status_text: if let Some((msg, _)) = &self.notice {
                Some(msg.clone())
            } else if is_newtab {
                None
            } else {
                tab.hover_href.clone().or_else(|| {
                    if tab.web.html
                        && tab
                            .layout
                            .as_ref()
                            .is_some_and(|p| p.text_runs.is_empty() && p.links.is_empty())
                    {
                        Some(
                            if tab.web.simple {
                                "No readable text. This site may need unsupported web features."
                            } else {
                                "No readable text yet. Press F9 to try simple view."
                            }
                            .into(),
                        )
                    } else {
                        None
                    }
                })
            },
            scroll: if is_newtab {
                None
            } else {
                Some(ScrollInfo {
                    content_height: tab.content_height,
                    scroll_y: tab.scroll_y,
                })
            },
            newtab: is_newtab,
            clock: self.clock_display.time.clone(),
            period: self.clock_display.period.clone(),
            date: self.clock_display.date.clone(),
            clock_font_size: self.clock_display.clock_font_size,
            clock_width: self.clock_display.clock_width,
            period_font_size: self.clock_display.period_font_size,
            date_font_size: self.clock_display.date_font_size,
            search_text: self.search_text.clone(),
            search_focused: self.search_focused,
            search_caret: self.search_focused && self.caret_visible,
            pins: self
                .pins
                .iter()
                .map(|pin| PinView {
                    label: pin.label.clone(),
                    icon: PinIcon::from_key(&pin.icon),
                })
                .collect(),
            star_active,
            menu_open: self.menu_open,
            customize_open: self.customize_open,
            customize_name: self.customize_name.clone(),
            customize_url: self.customize_url.clone(),
            customize_focus: self.customize_focus,
            customize_editing: self.customize_editing.is_some(),
            customize_error: self.customize_error.clone(),
            clock_24h: self.clock_24h,
            cursor: self.cursor,
            dock_expand: self.dock_expand.value().clamp(0.0, 1.0),
            selection: self.dock_select.value().max(0.0),
            scene: self.travel.x,
            scenic: self.library.scenic,
            new_tab_scale: self.plus_scale.value().clamp(0.8, 1.2),
            pin_expand: self.pin_expand.value().clamp(0.0, 1.0),
            pin_selection: self.pin_select.value().max(0.0),
        }
    }

    fn draw(&mut self) {
        let (logical_w, logical_h) = self.logical_size();
        if logical_w <= 0.0 || logical_h <= 0.0 {
            return;
        }
        let now = Local::now();
        let key = clock_key_for(now, self.clock_24h);
        if self.clock_key != Some(key)
            && let Some(ws) = self.window.as_mut()
        {
            self.clock_display = compute_clock(ws.renderer.font_system_mut(), now, self.clock_24h);
            self.clock_key = Some(key);
        }
        let layout = self.build_layout_at(logical_w, logical_h);
        let vp = layout.viewport;
        let newtab = self.newtab_active();

        if !newtab && let Some(ws) = self.window.as_mut() {
            self.browser
                .ensure_active_layout(&mut ws.renderer, vp.w.max(1.0), vp.h.max(1.0));
            let tab = &mut self.browser.tabs[self.browser.active];
            let screen = (
                vp.w.max(1.),
                vp.h.max(1.),
                ws.renderer.scale_factor().clamp(0.5, 4.),
            );
            if let Some(script) = &mut tab.web.script {
                script.resize(screen);
            }
            tab.web.reselect(&tab.doc, &tab.url, screen);
            if !tab.web.pending_images.is_empty() {
                for (id, src) in tab.web.pending_images.drain(..) {
                    self.queue.push_back(FetchJob::Asset(tab.doc_nav, id, src));
                }
                self.pump_network();
            }
        }

        let mut view = self.build_view();
        if let Some(ws) = &mut self.window {
            self.tab_labels
                .fit(ws.renderer.font_system_mut(), &layout, &mut view);
            if view.address_focused {
                view.address_offset = measure_text(
                    ws.renderer.font_system_mut(),
                    &view.address_text[..self.browser.address.caret],
                    16.,
                    FontFamily::Inter,
                    400,
                );
            }
            if view.search_focused {
                view.search_offset = measure_text(
                    ws.renderer.font_system_mut(),
                    &view.search_text[..self.search_caret],
                    (18. * layout.newtab_scale).max(14.),
                    FontFamily::Inter,
                    400,
                );
            }
        }
        let mut scene = Scene::new(tokens::ESPRESSO);

        if newtab && self.library.scenic {
            if let Some(scenic) = &self.scenic {
                scenic.paint(&mut scene, vp, self.travel.x);
            }
        } else if newtab && let Some(wall) = &self.wallpaper {
            let s = layout.newtab_scale;
            let (ox, oy) = layout.newtab_origin;
            let rect = Rect::new(
                ox - REFERENCE_RAIL * s,
                oy - REFERENCE_TOOLBAR * s,
                wall.width as f32 * s,
                wall.height as f32 * s,
            );
            scene.add_image(ImageLayer {
                image: WALLPAPER_TEXTURE,
                rect,
                uv: [0.0, 0.0, 1.0, 1.0],
                opacity: if self.library.dim_wallpaper {
                    0.45
                } else if vp.w < 1180. {
                    0.62
                } else {
                    1.0
                },
                clip: Some(vp),
            });
        }
        if !newtab && let Some(page) = self.browser.active_tab().layout.as_ref() {
            let scroll_y = self.browser.active_tab().scroll_y;
            let scroll_x = self.browser.active_tab().scroll_x;
            scene.add_page(page, (vp.x - scroll_x, vp.y), scroll_y, vp);
            if let Some(find) = &self.browser.active_tab().find {
                find.paint(&mut scene, vp, scroll_x, scroll_y);
            }
            self.browser.active_tab().paint_content(&mut scene, vp);
        }
        if let Some(rect) = self.web_button(vp) {
            use arete_render::{RectPrimitive, TextAlign, TextPrimitive};
            use arete_types::Color;
            let hot = rect.contains(self.cursor.0, self.cursor.1);
            let color = if hot {
                Color::rgb(57, 67, 87)
            } else {
                Color::rgb(33, 36, 43)
            };
            scene.ui_rects.push(RectPrimitive {
                rect,
                color,
                radius: 22.,
                stroke: 0.,
                clip: Some(vp),
            });
            scene.ui_text.push(
                TextPrimitive::new(
                    "Open in Arete Web",
                    rect.x,
                    rect.y + 11.,
                    15.,
                    Color::rgb(232, 240, 255),
                )
                .inter()
                .weight(600)
                .align(TextAlign::Center)
                .max_width(rect.w)
                .clip(rect),
            );
        }
        build_chrome_scene(&layout, &view, &mut scene);
        if !self.menu_open
            && !self.customize_open
            && let Some(find) = &self.browser.active_tab().find
            && let Some(ws) = self.window.as_mut()
        {
            let view = find.view(ws.renderer.font_system_mut(), self.caret_visible);
            arete_ui::add_find_bar(&mut scene, &layout, view, self.cursor);
        }
        if let Some(ws) = self.window.as_mut()
            && let Err(err) = ws.renderer.render(&scene)
        {
            log::error!("render failed: {err}");
        }
    }
}

fn single_line(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\r' | '\n' | '\t' => ' ',
            other if other.is_control() => '\0',
            other => other,
        })
        .filter(|c| *c != '\0')
        .collect()
}

fn clipboard_text() -> Option<String> {
    match arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_text()) {
        Ok(text) => Some(text),
        Err(err) => {
            log::warn!("clipboard paste failed: {err}");
            None
        }
    }
}

fn security_for(url: &str) -> Security {
    if url.starts_with("arete://") {
        Security::Internal
    } else if url.starts_with("https://") {
        Security::Secure
    } else if url.starts_with("http://") {
        Security::Insecure
    } else {
        Security::Unknown
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        let applied = match event {
            UserEvent::Asset(nav, id, image) => {
                self.inflight.remove(&JobKey::Asset(nav, id));
                if let Some(image) = image {
                    self.install_image(nav, id, image);
                }
                self.pump_network();
                return;
            }
            UserEvent::Media(nav, id, response) => {
                self.inflight.remove(&JobKey::Asset(nav, id));
                if self.browser.active_tab().doc_nav == nav {
                    self.player = None;
                    match response.map(platform::Player::play) {
                        Some(Ok(p)) => {
                            self.player = Some((nav, p));
                            self.notify("Playing media");
                        }
                        Some(Err(e)) => self.notify(&e.to_string()),
                        None => self.notify("Could not load media"),
                    }
                }
                self.pump_network();
                return;
            }
            UserEvent::ScriptResponse(nav, id, status, body) => {
                self.inflight.remove(&JobKey::ScriptGet(nav, id));
                if let Some(handle) = self
                    .browser
                    .tabs
                    .iter()
                    .find(|t| t.doc_nav == nav)
                    .and_then(|tab| tab.web.script.as_ref())
                {
                    handle.response(id, status, body);
                }
                self.pump_network();
                return;
            }
            UserEvent::ScriptEnded(nav) => {
                if let Some(tab) = self.browser.tabs.iter_mut().find(|t| t.doc_nav == nav)
                    && tab.web.script.take().is_some()
                {
                    tab.invalidate_layout();
                    if self.browser.active_tab().doc_nav == nav {
                        self.notify("Page scripts stopped. Reload to try again.");
                    }
                    self.pump_network();
                }
                return;
            }
            UserEvent::Script(nav, mut ops) => {
                if let Some(tab) = self
                    .browser
                    .tabs
                    .iter_mut()
                    .find(|t| t.doc_nav == nav && t.web.script.is_some())
                {
                    if let Some(data) = ops.storage.take()
                        && let Some(site) = origin(&tab.url)
                        && self.library.update_storage(site, data)
                    {
                        self.save_at
                            .get_or_insert(Instant::now() + Duration::from_secs(1));
                    }
                    let submitter = ops.submitter;
                    let requests = std::mem::take(&mut ops.requests);
                    ops.apply(tab);
                    if !requests.is_empty() {
                        self.queue.extend(
                            requests
                                .into_iter()
                                .map(|(id, src)| FetchJob::ScriptGet(nav, id, src)),
                        );
                        self.pump_network();
                    }
                    if self.browser.active_tab().doc_nav == nav {
                        if let Some(id) = submitter {
                            self.send_form(id);
                        }
                        self.update_title();
                        self.request_redraw();
                    }
                }
                return;
            }
            UserEvent::Rules(n) => {
                self.updating_rules = false;
                if n > 0 {
                    self.rule_count = n;
                } else if self.browser.active_tab().url == "arete://settings" {
                    self.notify("Blocklist update failed");
                }
                self.internal = None;
                self.refresh_internal();
                self.request_redraw();
                return;
            }
            UserEvent::Download(result) => {
                self.saving = false;
                match result {
                    Ok(path) => {
                        self.library.downloads.insert(0, path.display().to_string());
                        self.library.downloads.truncate(200);
                        self.notify("Saved to Downloads");
                        self.save_at = Some(Instant::now());
                    }
                    Err(err) => self.notify(&err),
                }
                self.internal = None;
                self.refresh_internal();
                return;
            }
            UserEvent::FetchDone {
                tab_id,
                nav_id,
                result,
            } => {
                self.inflight.remove(&JobKey::Document { tab_id, nav_id });
                let applied = self.browser.install_page(tab_id, nav_id, *result);
                if applied {
                    self.document_ready(nav_id);
                }
                applied
            }
            UserEvent::StylesheetDone {
                tab_id,
                doc_nav,
                url,
                result,
            } => {
                self.inflight.remove(&JobKey::Stylesheet {
                    tab_id,
                    doc_nav,
                    url: url.clone(),
                });
                let applied = self.browser.apply_stylesheet(tab_id, doc_nav, &url, result);
                self.pump_network();
                if applied && self.browser.active_tab().doc_nav == doc_nav {
                    self.request_redraw();
                }
                return;
            }
        };
        self.pump_network();
        if applied {
            if !self.newtab_active() {
                self.unfocus_search();
            }
            let layout = self.layout();
            self.refresh_hover(&layout);
            self.after_action();
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let app_icon = image::load_from_memory_with_format(
            include_bytes!("../assets/arete.ico"),
            image::ImageFormat::Ico,
        )
        .ok()
        .and_then(|im| {
            winit::window::Icon::from_rgba(im.to_rgba8().into_raw(), im.width(), im.height()).ok()
        });
        let attrs = Window::default_attributes()
            .with_window_icon(app_icon)
            .with_title("Arete")
            .with_inner_size(LogicalSize::new(
                self.initial_size.0 as f64,
                self.initial_size.1 as f64,
            ))
            .with_min_inner_size(LogicalSize::new(MIN_WIDTH, MIN_HEIGHT));
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                log::error!("failed to create window: {err}");
                event_loop.exit();
                return;
            }
        };
        if let Ok(handle) = window.window_handle()
            && let winit::raw_window_handle::RawWindowHandle::Win32(win) = handle.as_raw()
        {
            platform::theme_title_bar(win.hwnd.get());
        }
        let renderer = match Renderer::new(window.clone()) {
            Ok(r) => r,
            Err(err) => {
                log::error!("failed to initialise renderer: {err}");
                event_loop.exit();
                return;
            }
        };
        let mut renderer = renderer;
        load_bundled_fonts(&mut renderer);
        upload_assets(&mut renderer, self.wallpaper.as_ref(), &self.icons);
        if let Some(wall) = self.wallpaper.as_mut() {
            wall.rgba = Vec::new();
        }
        self.scenic = scenic::Scenic::upload(&mut renderer);
        self.travel.set_reduced(self.reduced_motion);
        self.icons.clear();
        self.clock_key = None;
        self.window = Some(WindowState { window, renderer });
        self.last_active = Some(self.browser.active_tab().id);
        self.refresh_internal();
        self.reveal_active();
        self.update_title();
        self.request_redraw();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(ws) = self.window.as_mut() {
                    ws.renderer.resize(size.width, size.height);
                }
                self.clamp_sidebar_scroll();
                if let Some(ws) = &self.window {
                    ws.window.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged {
                scale_factor,
                inner_size_writer: _,
            } => {
                if let Some(ws) = self.window.as_mut() {
                    ws.renderer
                        .set_scale_factor(scale_factor as f32 * self.zoom);
                    let (w, h) = ws.renderer.size();
                    ws.renderer.resize(w, h);
                    ws.window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::CursorMoved { position, .. } => {
                let s = self.scale().max(0.01);
                let old = self.cursor;
                self.cursor = (position.x as f32 / s, position.y as f32 / s);
                let layout = self.layout();
                if self.drawers.dragging() {
                    if let Some((side, t)) = self.drawers.drag(self.cursor.0, layout.sidebar.w) {
                        if side == 0 && self.rail_collapsed {
                            self.dock_expand.snap(t);
                        }
                        if side == 1 {
                            self.pin_expand.snap(t);
                        }
                        self.request_redraw();
                    }
                    return;
                }
                if let Some((last, when)) = self.scene_dragging {
                    let now = Instant::now();
                    let dt = (now - when).as_secs_f32();
                    let height = layout.viewport.h.max(1.0);
                    self.travel
                        .drag((last - self.cursor.1) / (height * 0.55), dt);
                    self.scene_dragging = Some((self.cursor.1, now));
                    self.request_redraw();
                    return;
                }
                if self.move_drag(&layout) {
                    return;
                }
                let previous = self.browser.active_tab().hover_href.clone();
                self.refresh_hover(&layout);
                self.update_cursor_icon(&layout);
                if !self.menu_open && !self.customize_open && self.drag_tab.is_none() {
                    self.drawers
                        .pointer(&layout, self.cursor.0, self.cursor.1, Instant::now());
                }
                self.plus_hover =
                    layout.hit_test(self.cursor.0, self.cursor.1) == HitTarget::NewTab;
                if let HitTarget::RailPin(i) = layout.hit_test(self.cursor.0, self.cursor.1) {
                    self.pin_select.set_target(i as f32);
                }
                if previous != self.browser.active_tab().hover_href
                    || layout.hit_test(old.0, old.1)
                        != layout.hit_test(self.cursor.0, self.cursor.1)
                    || self.browser.address.focused
                    || self.browser.active_tab().find.is_some()
                    || self.player.is_some()
                {
                    self.request_redraw();
                }
            }
            WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false) => {
                self.drawers.reset();
                self.drag_tab = None;
                self.drag_scroll = None;
                if self.scene_dragging.take().is_some() {
                    self.travel.release(0.);
                }

                self.plus_hover = false;
                self.cursor = CURSOR_NONE;
                self.browser.set_hover(None);
                let layout = self.layout();
                self.update_cursor_icon(&layout);
                self.request_redraw();
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if state == ElementState::Released && button == MouseButton::Left {
                    let layout = self.layout();
                    if self
                        .drawers
                        .release(self.cursor.0, layout.sidebar.w, Instant::now())
                    {
                        self.drawers
                            .pointer(&layout, self.cursor.0, self.cursor.1, Instant::now());
                        self.request_redraw();
                        return;
                    }
                    if self.drag_tab.take().is_some() {
                        self.drawers
                            .pointer(&layout, self.cursor.0, self.cursor.1, Instant::now());
                    }
                    self.drag_scroll = None;
                    if let Some((_, when)) = self.scene_dragging.take() {
                        self.travel.release(when.elapsed().as_secs_f32());
                    }
                } else if state == ElementState::Pressed
                    && matches!(button, MouseButton::Right | MouseButton::Middle)
                {
                    self.secondary_click(button);
                } else if state == ElementState::Pressed && button == MouseButton::Left {
                    let (x, y) = self.cursor;
                    self.click(x, y);
                } else if state == ElementState::Pressed && button == MouseButton::Back {
                    self.browser.back();
                    self.unfocus_search();
                    self.after_action();
                } else if state == ElementState::Pressed && button == MouseButton::Forward {
                    self.browser.forward();
                    self.unfocus_search();
                    self.after_action();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => self.handle_wheel(delta),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifier_state = modifiers.state();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed
                    && (!event.repeat
                        || (!self.modifier_state.control_key()
                            && (self.browser.active_tab().web.focus.is_some()
                                || self.browser.active_tab().find.is_some()
                                || matches!(
                                    event.logical_key,
                                    Key::Character(_)
                                        | Key::Named(
                                            NamedKey::ArrowDown
                                                | NamedKey::ArrowUp
                                                | NamedKey::ArrowLeft
                                                | NamedKey::ArrowRight
                                                | NamedKey::Delete
                                        )
                                ))))
                {
                    self.handle_key(&event);
                } else if event.state == ElementState::Pressed
                    && event.repeat
                    && matches!(event.logical_key, Key::Named(NamedKey::Backspace))
                {
                    self.handle_repeat_backspace();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.exit_requested {
            event_loop.exit();
            return;
        }
        let now = Instant::now();
        let mut deadline: Option<Instant> = None;
        if self.any_text_focus() {
            if now >= self.next_caret_blink {
                self.caret_visible = !self.caret_visible;
                self.next_caret_blink = now + CARET_BLINK;
                self.request_redraw();
            }
            deadline = Some(self.next_caret_blink);
        } else {
            self.caret_visible = true;
        }
        if self.newtab_active() {
            if self.clock_key != Some(clock_key_for(Local::now(), self.clock_24h)) {
                self.request_redraw();
            }
            let clock_tick = Instant::now() + time_until_next_minute();
            deadline = Some(deadline.map_or(clock_tick, |d| d.min(clock_tick)));
        }
        if let Some((_, player)) = &mut self.player
            && !player.paused
        {
            if let Some(check) = player.check_playback(now) {
                deadline = Some(deadline.map_or(check, |d| d.min(check)));
            } else {
                self.player = None;
                self.request_redraw();
            }
        }
        if let Some((_, until)) = self.notice {
            if now >= until {
                self.notice = None;
                self.request_redraw();
            } else {
                deadline = Some(deadline.map_or(until, |d| d.min(until)));
            }
        }
        if let Some(until) = self.save_at {
            if now >= until {
                self.save_at = None;
                self.save_settings();
            } else {
                deadline = Some(deadline.map_or(until, |d| d.min(until)));
            }
        }
        if self.browser.tabs.len() > 1 {
            if now >= self.next_suspend {
                if self.library.memory_saver {
                    self.browser.suspend_background(false);
                }
                self.prune_images();
                self.pump_network();
                self.next_suspend = now + Duration::from_secs(60);
            }
            deadline = Some(deadline.map_or(self.next_suspend, |d| d.min(self.next_suspend)));
        }
        if self.menu_open || self.customize_open || self.drawers.focus {
            self.drawers.reset();
        }
        if let Some(wake) = self.drawers.tick(now) {
            deadline = Some(deadline.map_or(wake, |d| d.min(wake)));
        }
        let left = (!self.rail_collapsed || self.drawers.open == Some(0)) && !self.drawers.focus;
        let right = self.drawers.open == Some(1) && !self.pins.is_empty();
        if !self.drawers.dragging() || self.drawers.open != Some(0) {
            self.dock_expand.set_target(if left { 1. } else { 0. });
        }
        if !self.drawers.dragging() || self.drawers.open != Some(1) {
            self.pin_expand.set_target(if right { 1. } else { 0. });
        }
        self.address_motion
            .set_target(if self.browser.address.focused { 1. } else { 0. });
        if self.dock_preview.is_some() {
            let wake = self.dock_wheel_at + Duration::from_millis(220);
            deadline = Some(deadline.map_or(wake, |d| d.min(wake)));
        }

        if let Some(until) = self.scene_hold_at {
            if now >= until {
                self.scene_hold_at = None;
                self.travel.release(0.145);
            } else {
                deadline = Some(deadline.map_or(until, |d| d.min(until)));
            }
        }

        if let Some(index) = self.dock_preview
            && now.duration_since(self.dock_wheel_at) >= Duration::from_millis(220)
        {
            self.dock_preview = None;
            self.dock_accum = 0.0;
            self.browser.select_tab(index);
            self.after_action();
        }
        self.plus_scale
            .set_target(if self.plus_hover { 1.06 } else { 1.0 });
        let dt = self.motion_ticker.dt();
        let animating = self.entry.value() != 1.
            || self.address_motion.target() != self.address_motion.value()
            || self.dock_expand.target() != self.dock_expand.value()
            || self.dock_select.target() != self.dock_select.value()
            || self.plus_scale.target() != self.plus_scale.value()
            || self.pin_expand.target() != self.pin_expand.value()
            || self.pin_select.target() != self.pin_select.value();
        if animating {
            if self.reduced_motion {
                self.entry.snap(1.);
                self.address_motion.snap(self.address_motion.target());
                self.dock_expand.snap(self.dock_expand.target());
                self.dock_select.snap(self.dock_select.target());
                self.plus_scale.snap(self.plus_scale.target());
                self.pin_expand.snap(self.pin_expand.target());
                self.pin_select.snap(self.pin_select.target());
            } else {
                self.entry.step(dt);
                self.address_motion.step(dt);
                self.dock_expand.step(dt);
                self.dock_select.step(dt);
                self.plus_scale.step(dt);
                self.pin_expand.step(dt);
                self.pin_select.step(dt);
            }
            self.request_redraw();
            if !self.reduced_motion {
                let next = Instant::now() + Duration::from_millis(16);
                deadline = Some(deadline.map_or(next, |d| d.min(next)));
            }
        }
        if self.travel.active() {
            self.travel.advance(dt);
            self.request_redraw();
            if !self.reduced_motion {
                let next = Instant::now() + Duration::from_millis(16);
                deadline = Some(deadline.map_or(next, |d| d.min(next)));
            }
        } else if self.library.scene != self.travel.index() {
            self.save_at
                .get_or_insert(Instant::now() + Duration::from_millis(300));
        }
        match deadline {
            Some(until) => event_loop.set_control_flow(ControlFlow::WaitUntil(until)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.save_settings();
    }
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let event_loop = match EventLoop::<UserEvent>::with_user_event().build() {
        Ok(el) => el,
        Err(err) => {
            eprintln!("arete: failed to start event loop: {err}");
            std::process::exit(1);
        }
    };
    event_loop.set_control_flow(ControlFlow::Wait);
    let proxy = event_loop.create_proxy();
    let mut app = App::new(proxy);
    app.load_rules(false);
    app.pump_network();
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("arete: event loop error: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn active_data_precedes_images_and_background_work() {
        let data = super::FetchJob::ScriptGet(2, 1, "/results".into());
        let image = super::FetchJob::Asset(
            2,
            super::AssetId::Background(1),
            super::web::ImageSource::Url("https://example.org/image".into()),
        );
        let bg = super::FetchJob::ScriptGet(1, 1, "/bg".into());
        assert!(data.priority(2) < image.priority(2));
        assert!(image.priority(2) < bg.priority(2));
        assert!(bg.priority(1) < data.priority(1));
    }
    use super::*;

    #[test]
    fn clock_formatting_matches_reference_shape() {
        let key = ClockKey {
            year: 2026,
            month: 12,
            day: 18,
            hour: 11,
            minute: 8,
            clock_24h: false,
        };
        let (time, period, date) = clock_strings(key);
        assert_eq!(time, "11:08");
        assert_eq!(period, "AM");
        assert_eq!(date, "Friday, 18 December");

        let afternoon = ClockKey {
            hour: 0,
            minute: 5,
            clock_24h: false,
            ..key
        };
        let (time, period, _) = clock_strings(afternoon);
        assert_eq!(time, "12:05");
        assert_eq!(period, "AM");

        let evening = ClockKey {
            hour: 19,
            minute: 45,
            clock_24h: false,
            ..key
        };
        let (time, period, _) = clock_strings(evening);
        assert_eq!(time, "7:45");
        assert_eq!(period, "PM");

        let military = ClockKey {
            hour: 19,
            minute: 45,
            clock_24h: true,
            ..key
        };
        let (time, period, _) = clock_strings(military);
        assert_eq!(time, "19:45");
        assert!(period.is_empty());
    }

    #[test]
    fn weekday_index_is_correct() {
        // 2026-12-18 is a Friday (index 4 with Monday = 0).
        assert_eq!(weekday_index(2026, 12, 18), 4);
        // 2026-12-20 is a Sunday (index 6).
        assert_eq!(weekday_index(2026, 12, 20), 6);
        // 2026-12-21 is a Monday (index 0).
        assert_eq!(weekday_index(2026, 12, 21), 0);
    }

    #[test]
    fn newtab_detection_handles_internal_urls() {
        assert!(is_newtab_url("arete://newtab"));
        assert!(is_newtab_url("arete://newtab/"));
        assert!(is_newtab_url("arete://newtab?x=1"));
        assert!(!is_newtab_url("arete://welcome"));
        assert!(!is_newtab_url("https://example.com/"));
    }

    #[test]
    fn single_line_flattens_control_characters() {
        assert_eq!(single_line("a\r\nb\tc"), "a  b c");
    }
}
