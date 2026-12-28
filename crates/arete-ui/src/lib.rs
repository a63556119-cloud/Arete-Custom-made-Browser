//! Arete Espresso browser chrome: design tokens, layout, hit testing and
//! scene building. The chrome is native application UI, not a web view.

use arete_render::{FontFamily, ImageLayer, RectPrimitive, Scene, TextAlign, TextPrimitive};
use arete_types::{Color, Rect};

mod menu;
pub mod tokens {
    use arete_types::Color;

    // Legacy neutral tokens kept for generic surfaces.
    pub const BG: Color = Color::rgb(0x05, 0x05, 0x05);
    pub const SURFACE: Color = Color::rgb(0x0D, 0x0D, 0x12);
    pub const SURFACE_2: Color = Color::rgb(0x14, 0x15, 0x1E);
    pub const SURFACE_3: Color = Color::rgb(0x1A, 0x1B, 0x29);
    pub const BORDER: Color = Color::rgb(0x1E, 0x20, 0x2C);
    pub const BORDER_STRONG: Color = Color::rgb(0x2C, 0x2F, 0x40);
    pub const TEXT: Color = Color::rgb(0xF2, 0xF4, 0xF8);
    pub const TEXT_MUTED: Color = Color::rgb(0x8A, 0x90, 0xA3);
    pub const TEXT_DIM: Color = Color::rgb(0x4A, 0x4E, 0x60);
    pub const BLUE: Color = Color::rgb(0x7D, 0xA7, 0xFF);
    pub const VIOLET: Color = Color::rgb(0x9B, 0x7D, 0xFF);
    pub const CYAN: Color = Color::rgb(0x8A, 0xEF, 0xFF);
    pub const AMBER: Color = Color::rgb(0xFF, 0xB8, 0x6B);
    pub const DANGER: Color = Color::rgb(0xFF, 0x6B, 0x7A);

    // Arete Espresso palette.
    pub const ESPRESSO: Color = Color::rgb(0x10, 0x09, 0x06);
    pub const ESPRESSO_2: Color = Color::rgb(0x1A, 0x0E, 0x08);
    pub const ESPRESSO_3: Color = Color::rgb(0x24, 0x15, 0x0D);
    pub const SEAM: Color = Color::rgb(0x49, 0x32, 0x24);
    pub const SEAM_SOFT: Color = Color::rgb(0x3A, 0x27, 0x1D);
    pub const IVORY: Color = Color::rgb(0xFB, 0xEB, 0xD3);
    pub const IVORY_SOFT: Color = Color::rgb(0xE7, 0xD5, 0xBB);
    pub const IVORY_MUTED: Color = Color::rgb(0xB8, 0xA5, 0x8C);
    pub const IVORY_DIM: Color = Color::rgb(0x8D, 0x7A, 0x66);
    pub const PIN: Color = Color::rgb(0x9C, 0x75, 0x54);
    pub const PIN_LINE: Color = Color::rgba(0x9C, 0x75, 0x54, 235);
    pub const PIN_DIM: Color = Color::rgb(0x6B, 0x50, 0x3B);
    pub const RING: Color = Color::rgb(0xB0, 0x73, 0x3A);
    pub const HOVER: Color = Color::rgba(0xFB, 0xEB, 0xD3, 22);
    pub const HOVER_SOFT: Color = Color::rgba(0xFB, 0xEB, 0xD3, 12);
    pub const SELECTED: Color = Color::rgba(0xFB, 0xEB, 0xD3, 18);
    pub const PANEL: Color = Color::rgba(0x10, 0x09, 0x06, 246);
    pub const TILE_HOVER: Color = Color::rgba(0xFB, 0xEB, 0xD3, 16);
    pub const TILE_FILL: Color = Color::rgba(0x10, 0x09, 0x06, 0);
    pub const SEARCH_FILL: Color = Color::rgba(0x10, 0x09, 0x06, 0);
    pub const ACTIVE_TAB_FILL: Color = Color::rgba(0x14, 0x0B, 0x07, 210);
}

pub const TOOLBAR_HEIGHT: f32 = 54.0;
/// The dock floats over the page, so the page viewport always spans the full
/// content area and expanding the dock never reflows it.
pub const RAIL_COLLAPSED: f32 = 0.0;
pub const RAIL_EXPANDED: f32 = 0.0;
pub const DOCK_INSET: f32 = 16.0;
pub const DOCK_COLLAPSED: f32 = 52.0;
pub const DOCK_EXPANDED: f32 = 246.0;
pub const DOCK_RADIUS: f32 = 22.0;
/// Minimum interactive target inside the dock.
pub const DOCK_TARGET: f32 = 40.0;
/// Reference artwork/layout canvas inside the content viewport.
pub const DESIGN_WIDTH: f32 = 1606.0;
pub const DESIGN_HEIGHT: f32 = 887.0;
pub const MAX_PINS: usize = 8;

/// Supplied monochrome espresso icons, bundled into the executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u64)]
pub enum Icon {
    Back = 0,
    Forward = 1,
    Reload = 2,
    Star = 3,
    Gear = 4,
    Menu = 5,
    Panel = 6,
    Search = 7,
    Sliders = 8,
    Plus = 9,
    Close = 10,
    Globe = 11,
    Youtube = 12,
    Reddit = 13,
    Wikipedia = 14,
    Linkedin = 15,
}

impl Icon {
    pub const ALL: [Icon; 16] = [
        Icon::Back,
        Icon::Forward,
        Icon::Reload,
        Icon::Star,
        Icon::Gear,
        Icon::Menu,
        Icon::Panel,
        Icon::Search,
        Icon::Sliders,
        Icon::Plus,
        Icon::Close,
        Icon::Globe,
        Icon::Youtube,
        Icon::Reddit,
        Icon::Wikipedia,
        Icon::Linkedin,
    ];

    /// Renderer texture id; wallpaper uses id 1, icons start at 100.
    pub fn texture_id(self) -> u64 {
        100 + self as u64
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinIcon {
    Youtube,
    Reddit,
    Wikipedia,
    Linkedin,
    Globe,
}

impl PinIcon {
    pub fn from_key(key: &str) -> Self {
        match key {
            "youtube" => PinIcon::Youtube,
            "reddit" => PinIcon::Reddit,
            "wikipedia" => PinIcon::Wikipedia,
            "linkedin" => PinIcon::Linkedin,
            _ => PinIcon::Globe,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            PinIcon::Youtube => "youtube",
            PinIcon::Reddit => "reddit",
            PinIcon::Wikipedia => "wikipedia",
            PinIcon::Linkedin => "linkedin",
            PinIcon::Globe => "globe",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            PinIcon::Youtube => Icon::Youtube,
            PinIcon::Reddit => Icon::Reddit,
            PinIcon::Wikipedia => Icon::Wikipedia,
            PinIcon::Linkedin => Icon::Linkedin,
            PinIcon::Globe => Icon::Globe,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuItem {
    Compatibility,
    NewWindow,
    Profile,
    Privacy,
    Passwords,
    Find,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Fullscreen,
    Exit,
    NewTab,
    Private,
    Duplicate,
    PinTab,
    Reopen,
    History,
    Bookmarks,
    Downloads,
    Save,
    Settings,
    Extensions,
    Shields,
    Script,
    SimpleView,
    SavePassword,
    FillPassword,
    Reload,
    Customize,
    Sidebar,
    About,
    CloseTab,
}

impl MenuItem {
    pub const ALL: [MenuItem; 20] = [
        Self::NewTab,
        Self::Private,
        Self::Compatibility,
        Self::Script,
        Self::History,
        Self::Bookmarks,
        Self::Downloads,
        Self::Passwords,
        Self::Extensions,
        Self::Privacy,
        Self::Find,
        Self::SimpleView,
        Self::Save,
        Self::Reload,
        Self::Reopen,
        Self::Shields,
        Self::Customize,
        Self::Sidebar,
        Self::Settings,
        Self::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MenuItem::NewTab => "New tab",
            Self::Compatibility => "Open in Arete Web",
            Self::NewWindow => "New window",
            Self::Profile => "Arete profile",
            Self::Privacy => "Privacy and site data",
            Self::Passwords => "Passwords",
            Self::Find => "Find in page",
            Self::ZoomIn => "+",
            Self::ZoomOut => "−",
            Self::ZoomReset => "Reset zoom",
            Self::Fullscreen => "⛶",
            Self::Exit => "Exit",
            MenuItem::Private => "New private window",
            MenuItem::Duplicate => "Duplicate tab",
            MenuItem::PinTab => "Pin tab",
            MenuItem::Reopen => "Reopen closed tab",
            MenuItem::History => "History",
            MenuItem::Bookmarks => "Bookmarks",
            MenuItem::Downloads => "Downloads",
            MenuItem::Save => "Save to Downloads",
            MenuItem::Settings => "Settings",
            MenuItem::Extensions => "Extensions",
            MenuItem::Shields => "Disable Shields for site",
            MenuItem::Script => "Allow site JavaScript",
            MenuItem::SavePassword => "Save password",
            MenuItem::FillPassword => "Fill password",
            MenuItem::Reload => "Reload",
            MenuItem::SimpleView => "Toggle simple view   F9",
            MenuItem::Customize => "Customize",
            MenuItem::Sidebar => "Pin / unpin tabs",
            MenuItem::About => "About Arete",
            MenuItem::CloseTab => "Close tab",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormField {
    Name,
    Url,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabSlot {
    pub index: usize,
    pub row: Rect,
    pub close: Rect,
    pub icon: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RailPinSlot {
    pub index: usize,
    pub icon: Rect,
    /// Larger clickable/hover area around the shortcut icon.
    pub hit: Rect,
    pub edit: Rect,
    pub remove: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PinSlot {
    pub tile: Rect,
    pub icon: Rect,
    pub label: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PinRowLayout {
    pub index: usize,
    pub row: Rect,
    pub up: Rect,
    pub down: Rect,
    pub edit: Rect,
    pub remove: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MenuLayout {
    pub grouped: bool,
    pub limit: usize,
    pub offset: usize,
    pub zoom: f32,
    pub private: bool,
    pub panel: Rect,
    pub items: Vec<(MenuItem, Rect)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CustomizeLayout {
    pub panel: Rect,
    pub close: Rect,
    pub rows: Vec<PinRowLayout>,
    pub name_field: Rect,
    pub url_field: Rect,
    pub error_y: f32,
    pub save: Rect,
    pub cancel: Rect,
    pub clock_toggle: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTarget {
    None,
    Viewport,
    Sidebar,
    NewTab,
    Tab(usize),
    CloseTab(usize),
    Back,
    Forward,
    Reload,
    UrlField,
    PanelToggle,
    LeftGrip,
    RightGrip,
    Star,
    Gear,
    Menu,
    MenuItem(MenuItem),
    SearchField,
    SearchSubmit,
    Pin(usize),
    RailPin(usize),
    PinAdd,
    Customize,
    CustomizeClose,
    CustomizeField(FormField),
    CustomizeSave,
    CustomizeCancel,
    PinEdit(usize),
    PinRemove(usize),
    PinUp(usize),
    PinDown(usize),
    ClockToggle,
    ScenePrev,
    SceneNext,
    Overlay,
    DismissOverlay,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChromeLayout {
    pub window: Rect,
    pub sidebar: Rect,
    pub grips: [Rect; 2],
    pub focus_mode: bool,
    pub toolbar: Rect,
    pub viewport: Rect,
    pub collapsed: bool,
    pub back: Rect,
    pub forward: Rect,
    pub reload: Rect,
    pub url_field: Rect,
    pub star: Rect,
    pub gear: Rect,
    pub menu_button: Rect,
    pub new_tab: Rect,
    /// Persistent pinned-websites dock, anchored upper right.
    pub pin_dock: Rect,
    pub pin_scroll: f32,
    /// Whether the pinned dock is showing its expanded list. Independent of
    /// the website dock's `collapsed` state.
    pub pin_expanded: bool,
    /// Landing-scene controls kept for layout compatibility; no longer
    /// hit-tested or drawn.
    pub scene_up: Rect,
    pub scene_down: Rect,
    pub scene_track: Rect,
    pub tabs: Vec<TabSlot>,
    pub rail_pins: Vec<RailPinSlot>,
    pub rail_gear: Rect,
    pub rail_panel: Rect,
    pub sidebar_scroll: f32,
    pub sidebar_content_height: f32,
    pub newtab: bool,
    pub newtab_origin: (f32, f32),
    pub newtab_scale: f32,
    pub search: Rect,
    pub search_arrow: Rect,
    pub pin_add: Rect,
    pub pins: Vec<PinSlot>,
    pub customize_button: Rect,
    pub menu_panel: Option<MenuLayout>,
    pub customize_panel: Option<CustomizeLayout>,
}

impl ChromeLayout {
    pub fn compute(width: f32, height: f32, collapsed: bool) -> Self {
        let width = width.max(0.0);
        let height = height.max(0.0);
        let window = Rect::new(0.0, 0.0, width, height);
        let toolbar_h = TOOLBAR_HEIGHT.min(height);
        let toolbar = Rect::new(0.0, 0.0, width, toolbar_h);
        let dock_w = if collapsed {
            DOCK_COLLAPSED
        } else {
            DOCK_EXPANDED
        }
        .min((width - DOCK_INSET * 2.0).max(0.0));
        // Anchored to the upper-left of the content area; expansion grows
        // rightward from the same left edge.
        let sidebar = Rect::new(
            DOCK_INSET,
            toolbar.bottom() + DOCK_INSET,
            dock_w,
            (height - toolbar.bottom() - DOCK_INSET * 2.0).max(0.0),
        );
        let viewport = Rect::new(
            0.0,
            toolbar.bottom(),
            width,
            (height - toolbar.bottom()).max(0.0),
        );

        let start = if width >= 760. { 104. } else { 8. };
        let back = Rect::new(start, 12., 30., 30.);
        let forward = back.translate(38., 0.);
        let reload = back.translate(76., 0.);
        let menu_button = Rect::new(width - 42., 12., 30., 30.);
        let gear = menu_button.translate(-38., 0.);
        let url_w = (width - 2. * (reload.right() + 14.)).clamp(72., 760.);
        let url_field = Rect::new((width - url_w) * 0.5, 9., url_w, 36.);
        let star = Rect::new(url_field.right() - 34., 15., 24., 24.);
        // The dock is tab-only; utilities live in the toolbar menu. These
        // fields remain for layout compatibility but are never hit-tested.
        let rail_gear = Rect::new(0.0, 0.0, 0.0, 0.0);
        let rail_panel = Rect::new(0.0, 0.0, 0.0, 0.0);

        Self {
            window,
            sidebar,
            grips: [Rect::new(0., 0., 0., 0.); 2],
            focus_mode: false,
            toolbar,
            viewport,
            collapsed,
            back,
            forward,
            reload,
            url_field,
            star,
            gear,
            menu_button,
            // Independent circular New Tab button in the upper-right corner,
            // horizontally aligned with the dock's top edge.
            new_tab: Rect::new(sidebar.x + 2.0, sidebar.y + 8.0, 48.0, 48.0),
            pin_dock: Rect::new(
                (width - DOCK_INSET - DOCK_COLLAPSED).max(DOCK_INSET),
                sidebar.y,
                DOCK_COLLAPSED,
                sidebar.h,
            ),
            pin_scroll: 0.0,
            pin_expanded: false,
            scene_up: Rect::new(
                viewport.x + 22.0,
                (viewport.bottom() - 52.0).max(viewport.y + 8.0),
                36.0,
                36.0,
            ),
            scene_down: Rect::new(
                viewport.x + 66.0,
                (viewport.bottom() - 52.0).max(viewport.y + 8.0),
                36.0,
                36.0,
            ),
            scene_track: Rect::new(
                viewport.x + 120.0,
                (viewport.bottom() - 36.0).max(viewport.y + 8.0),
                73.0,
                4.0,
            ),
            tabs: Vec::new(),
            rail_pins: Vec::new(),
            rail_gear,
            rail_panel,
            sidebar_scroll: 0.0,
            sidebar_content_height: 0.0,
            newtab: false,
            newtab_origin: (viewport.x, viewport.y),
            newtab_scale: 1.0,
            search: Rect::new(0.0, 0.0, 0.0, 0.0),
            search_arrow: Rect::new(0.0, 0.0, 0.0, 0.0),
            pin_add: Rect::new(0.0, 0.0, 0.0, 0.0),
            pins: Vec::new(),
            customize_button: Rect::new(0.0, 0.0, 0.0, 0.0),
            menu_panel: None,
            customize_panel: None,
        }
    }

    pub fn with_sidebar_scroll(mut self, scroll: f32) -> Self {
        self.sidebar_scroll = scroll.max(0.0);
        self
    }

    pub fn with_pin_scroll(mut self, scroll: f32) -> Self {
        self.pin_scroll = scroll.max(0.0);
        self
    }

    /// Paint, hover and clicks must share exactly the same moving bounds.
    pub fn with_dock_motion(mut self, left: f32, right: f32) -> Self {
        let limit = ((self.window.w - 3.0 * DOCK_INSET) / 2.0).max(0.0);
        let width = |t: f32| {
            (DOCK_COLLAPSED + (DOCK_EXPANDED - DOCK_COLLAPSED) * t.clamp(0.0, 1.0)).min(limit)
        };
        self.sidebar.w = width(left);
        self.collapsed = self.sidebar.w < 152.0;
        self.pin_dock.w = width(right);
        self.pin_dock.x = self.window.w - DOCK_INSET - self.pin_dock.w;
        self.pin_expanded = self.pin_dock.w >= 152.0;
        self
    }

    /// Slide whole drawers, including input regions, without resizing content.
    pub fn drawers(mut self, left: f32, right: f32, focus: bool) -> Self {
        let width = DOCK_EXPANDED.min((self.window.w - 2. * DOCK_INSET).max(0.));
        let distance = width + DOCK_INSET + 6.;
        self.sidebar.x = DOCK_INSET - distance * (1. - left.clamp(0., 1.));
        self.sidebar.w = width;
        self.collapsed = false;
        self.pin_dock.x =
            self.window.w - DOCK_INSET - width + distance * (1. - right.clamp(0., 1.));
        self.pin_dock.w = width;
        self.pin_expanded = true;
        self.focus_mode = focus;
        // Keep the handles within reach of even the single-tab panel.
        let y = self.viewport.y + (self.viewport.h * 0.12).clamp(25., 60.);
        self.grips = [
            Rect::new(9., y, 12., 64.),
            Rect::new(self.window.w - 21., y, 12., 64.),
        ];
        if focus {
            self.grips = [Rect::new(0., 0., 0., 0.); 2];
        }
        self
    }

    pub fn centered_field(mut self, progress: f32, media: bool) -> Self {
        let reserve = if media { 266. } else { 0. };
        let max = (self.window.w - 2. * (self.reload.right() + 14.).max(reserve)).max(72.);
        let idle = (self.window.w * 0.53).min(756.).min(max);
        let w = idle + (max.min(900.) - idle).max(0.) * progress.clamp(0., 1.);
        self.url_field.x = (self.window.w - w) * 0.5;
        self.url_field.w = w;
        self.star.x = self.url_field.right() - 34.;
        self
    }

    pub fn edge(&self, x: f32, y: f32) -> Option<usize> {
        if self.focus_mode || !self.viewport.contains(x, y) {
            return None;
        }
        if x < 2. || self.grips[0].contains(x, y) {
            Some(0)
        } else if !self.grips[1].is_empty()
            && (x >= self.window.w - 2. || self.grips[1].contains(x, y))
        {
            Some(1)
        } else {
            None
        }
    }

    pub fn in_drawer(&self, side: usize, x: f32, y: f32) -> bool {
        let r = if side == 0 {
            self.sidebar
        } else {
            self.pin_dock
        };
        self.viewport.contains(x, y)
            && y >= r.y - DOCK_INSET
            && y < r.bottom() + 8.
            && if side == 0 {
                x < r.right() + 4.
            } else {
                x >= r.x - 4.
            }
    }

    pub fn with_pin_expanded(self, expanded: bool) -> Self {
        let left = if self.collapsed { 0.0 } else { 1.0 };
        self.with_dock_motion(left, if expanded { 1.0 } else { 0.0 })
    }

    pub fn with_pin_dock(mut self, count: usize) -> Self {
        self.rail_pins.clear();
        if self.newtab {
            // The dual docks need the center lane clear even when a panel opens.
            let dx = self.viewport.x + (self.viewport.w - self.search.w) / 2. - self.search.x;
            self.search.x += dx;
            self.search_arrow.x += dx;
            if self.window.w >= 500. {
                self.search.w = (self.window.w * 0.39).clamp(360., 580.);
                self.search.x = (self.window.w - self.search.w) * 0.5;
                self.search.h = self.search.h.max(44.);
                self.search_arrow =
                    Rect::new(self.search.right() - 56., self.search.y, 56., self.search.h);
            }
        }
        let step = if self.pin_expanded { 42.0 } else { 44.0 };
        let pad = 10.0;
        let content = count as f32 * step + pad * 2.0;
        let available = (self.window.h - self.toolbar.bottom() - DOCK_INSET * 2.0).max(0.0);
        if count == 0 {
            self.grips[1] = Rect::new(0., 0., 0., 0.);
        }
        let limit = (available * 0.65).max(68.);
        let h = content
            .min(20. + ((limit - 20.) / step).floor() * step)
            .max(68.);
        self.pin_dock = Rect::new(
            self.pin_dock.x,
            self.toolbar.bottom() + DOCK_INSET,
            self.pin_dock.w,
            h,
        );
        let dock = self.pin_dock;
        self.pin_scroll = self.pin_scroll.min((content - h).max(0.0));
        let y0 = dock.y + pad - self.pin_scroll;
        for i in 0..count {
            let row = if self.pin_expanded {
                Rect::new(
                    dock.x + 8.0,
                    y0 + i as f32 * step,
                    (dock.w - 16.0).max(80.0),
                    36.0,
                )
            } else {
                Rect::new(dock.x + 6.0, y0 + i as f32 * step, DOCK_TARGET, 40.0)
            };
            self.rail_pins.push(RailPinSlot {
                index: i,
                icon: if self.pin_expanded {
                    Rect::new(row.x + 8.0, row.y + 9.0, 18.0, 18.0)
                } else {
                    row.inset(10.0, 10.0)
                },
                hit: row,
                edit: if self.pin_expanded {
                    Rect::new(row.right() - 54.0, row.y + 8.0, 20.0, 20.0)
                } else {
                    Rect::new(0.0, 0.0, 0.0, 0.0)
                },
                remove: if self.pin_expanded {
                    Rect::new(row.right() - 28.0, row.y + 8.0, 20.0, 20.0)
                } else {
                    Rect::new(0.0, 0.0, 0.0, 0.0)
                },
            });
        }
        self
    }

    /// Compute tab slots for `count` tabs, honoring collapsed rail and scroll.
    pub fn with_tabs(mut self, count: usize) -> Self {
        self.tabs.clear();
        self.rail_pins.clear();
        let step = if self.collapsed { 52.0 } else { 42.0 };
        let row_h = if self.collapsed { 44.0 } else { 36.0 };
        let pad = 10.0;
        // The New Tab button stays fixed at the top; open tabs scroll beneath.
        let top = 64.0;
        let content = top + count as f32 * step + pad;
        let available = (self.window.h - self.toolbar.bottom() - DOCK_INSET * 2.0).max(0.0);
        let limit = (available * 0.65).max(68.0);
        let limit = if !self.collapsed && limit >= top + pad + step {
            top + pad + ((limit - top - pad) / step).floor() * step
        } else {
            limit
        };
        let dock_h = content.min(limit).max(68.0);
        // The upper anchor never moves; the capsule grows downward with tabs
        // and scrolls once it reaches 65% of the available height.
        self.sidebar = Rect::new(
            self.sidebar.x,
            self.toolbar.bottom() + DOCK_INSET,
            self.sidebar.w,
            dock_h,
        );
        let rail = self.sidebar;
        self.new_tab = if self.collapsed {
            Rect::new(rail.x + 2.0, rail.y + 8.0, 48.0, 48.0)
        } else {
            Rect::new(rail.x + 10., rail.y + 10., rail.w - 20., 40.)
        };
        self.sidebar_scroll = self.sidebar_scroll.min((content - dock_h).max(0.0));
        let y0 = rail.y + top - self.sidebar_scroll;
        for i in 0..count {
            let row = if self.collapsed {
                Rect::new(rail.x + 6.0, y0 + i as f32 * step, DOCK_TARGET, row_h)
            } else {
                Rect::new(
                    rail.x + 8.0,
                    y0 + i as f32 * step,
                    (rail.w - 16.0).max(80.0),
                    row_h,
                )
            };
            self.tabs.push(TabSlot {
                index: i,
                row,
                close: if self.collapsed {
                    Rect::new(0.0, 0.0, 0.0, 0.0)
                } else {
                    Rect::new(row.right() - 30.0, row.y + 8.0, 20.0, 20.0)
                },
                icon: if self.collapsed {
                    row.inset(10.0, 12.0)
                } else {
                    Rect::new(row.x + 10.0, row.y + 9.0, 18.0, 18.0)
                },
            });
        }
        self.sidebar_content_height = content - top;
        self
    }

    /// Lay out the new-tab clock, search and pinned-site group using a uniform
    /// scale of the 1606x887 reference content canvas.
    pub fn with_newtab(mut self, newtab: bool) -> Self {
        self.newtab = newtab;
        if !newtab || self.viewport.w <= 0.0 || self.viewport.h <= 0.0 {
            return self;
        }
        let vp = self.viewport;
        let s = (vp.w / DESIGN_WIDTH)
            .min(vp.h / DESIGN_HEIGHT)
            .max((vp.w / 1060.).min(0.78).min(vp.h / 800.))
            .clamp(0.34, 1.35);
        let ox = vp.x + (vp.w - DESIGN_WIDTH * s) * 0.5;
        let oy = vp.y + (vp.h - DESIGN_HEIGHT * s) * 0.5;
        self.newtab_origin = (ox, oy);
        self.newtab_scale = s;
        let d = |x: f32, y: f32, w: f32, h: f32| Rect::new(ox + x * s, oy + y * s, w * s, h * s);
        let shift = (vp.x - ox).max(0.);
        self.search = d(59.0, 558.0, 420.0, 59.0).translate(shift, 0.);
        self.search_arrow = d(411.0, 558.0, 68.0, 59.0).translate(shift, 0.);
        self.pin_add = d(1510.0, 388.0, 40.0, 40.0).translate(-shift, 0.);
        self.customize_button = d(1410.0, 802.0, 152.0, 36.0).translate(-shift, 0.);
        self
    }

    /// Lay out pinned site tiles, wrapping into rows of four, and (in the
    /// collapsed rail while the new tab is active) rail shortcut icons.
    pub fn with_pins(mut self, count: usize) -> Self {
        self.pins.clear();
        self.rail_pins.clear();
        let count = count.min(MAX_PINS);
        if self.newtab {
            let s = self.newtab_scale;
            let (ox, oy) = self.newtab_origin;
            for i in 0..count {
                let col = i % 4;
                let row = i / 4;
                let x = ox + (1098.0 + 119.0 * col as f32) * s - (self.viewport.x - ox).max(0.);
                let y = oy + (457.0 + 146.0 * row as f32) * s;
                let tile = Rect::new(x, y, 96.0 * s, 96.0 * s);
                let icon_size = 44.0 * s;
                let icon = Rect::new(
                    tile.x + (tile.w - icon_size) * 0.5,
                    tile.y + (tile.h - icon_size) * 0.5,
                    icon_size,
                    icon_size,
                );
                let label = Rect::new(
                    x - 6.0 * s,
                    tile.bottom() + 12.0 * s,
                    tile.w + 12.0 * s,
                    (20.0 * s).max(18.0),
                );
                self.pins.push(PinSlot { tile, icon, label });
            }
        }

        self
    }

    /// Open the menu / customize overlays and compute their panels.
    pub fn with_overlays(
        mut self,
        menu_open: bool,
        customize_open: bool,
        pin_count: usize,
    ) -> Self {
        let vp = self.viewport;
        if menu_open {
            let w = 242.0_f32.min((self.window.w - 12.0).max(140.0));
            let row_h = 33.0;
            let h = row_h * MenuItem::ALL.len() as f32 + 8.0;
            let x = (self.menu_button.right() - w).clamp(6.0, (self.window.w - w - 6.0).max(6.0));
            let panel = Rect::new(x, self.toolbar.bottom() + 4.0, w, h);
            let items = MenuItem::ALL
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    (
                        *item,
                        Rect::new(
                            panel.x + 4.0,
                            panel.y + 4.0 + i as f32 * row_h,
                            w - 8.0,
                            row_h,
                        ),
                    )
                })
                .collect();
            self.menu_panel = Some(MenuLayout {
                panel,
                items,
                grouped: false,
                limit: 0,
                offset: 0,
                zoom: 1.,
                private: false,
            });
        }
        if customize_open {
            let w = 392.0_f32.min((vp.w - 12.0).max(240.0));
            let rows = pin_count.min(MAX_PINS);
            // header + label + rows + two fields + error slot + buttons + clock row + padding
            let h = 272.0 + rows as f32 * 34.0;
            let x = (vp.right() - w - 12.0).max(vp.x + 6.0);
            let y = (vp.y + 12.0).min((vp.bottom() - h - 4.0).max(vp.y + 4.0));
            let panel = Rect::new(x, y, w, h);
            let pad = 16.0;
            let inner_x = panel.x + pad;
            let inner_w = (panel.w - pad * 2.0).max(80.0);
            let close = Rect::new(panel.right() - 38.0, panel.y + 10.0, 28.0, 28.0);
            let mut row_y = panel.y + 74.0;
            let mut pin_rows = Vec::new();
            for i in 0..rows {
                let row = Rect::new(inner_x, row_y, inner_w, 30.0);
                let btn = 24.0;
                let remove = Rect::new(row.right() - btn, row_y + 3.0, btn, btn);
                let edit = Rect::new(remove.x - 40.0, row_y + 3.0, 36.0, btn);
                let down = Rect::new(edit.x - btn, row_y + 3.0, btn, btn);
                let up = Rect::new(down.x - btn, row_y + 3.0, btn, btn);
                pin_rows.push(PinRowLayout {
                    index: i,
                    row,
                    up,
                    down,
                    edit,
                    remove,
                });
                row_y += 34.0;
            }
            row_y += 8.0;
            let name_field = Rect::new(inner_x, row_y, inner_w, 34.0);
            row_y += 40.0;
            let url_field = Rect::new(inner_x, row_y, inner_w, 34.0);
            let error_y = url_field.bottom() + 5.0;
            row_y = url_field.bottom() + 26.0;
            let save = Rect::new(inner_x, row_y, 138.0, 34.0);
            let cancel = Rect::new(save.right() + 8.0, row_y, 82.0, 34.0);
            row_y += 48.0;
            let clock_toggle = Rect::new(inner_x, row_y, inner_w, 28.0);
            self.customize_panel = Some(CustomizeLayout {
                panel,
                close,
                rows: pin_rows,
                name_field,
                url_field,
                error_y,
                save,
                cancel,
                clock_toggle,
            });
        }
        self
    }

    /// Visible scrollable area for tabs / pinned shortcuts. The bottom strip
    /// stays reserved for the collapse toggle and settings gear.
    pub fn sidebar_content_clip(&self) -> Rect {
        let s = self.sidebar;
        // The New Tab button owns the top strip; tabs scroll beneath it.
        Rect::new(
            s.x + 2.0,
            s.y + 62.0,
            (s.w - 4.0).max(0.0),
            (s.h - 64.0).max(0.0),
        )
    }

    pub fn grouped_menu(&mut self, items: &[MenuItem], offset: usize, zoom: f32, private: bool) {
        menu::arrange(self, items, offset, zoom, private)
    }
    pub fn menu_items(&mut self, anchor: Option<(f32, f32)>, items: &[MenuItem]) {
        let Some(menu) = &mut self.menu_panel else {
            return;
        };
        let p = &mut menu.panel;
        p.h = items.len() as f32 * 33. + 8.;
        if let Some((x, y)) = anchor {
            p.x = x;
            p.y = y;
        }
        p.x = p.x.min(self.window.w - p.w - 6.).max(4.);
        p.y = p.y.min(self.window.h - p.h - 6.).max(4.);
        menu.items = items
            .iter()
            .enumerate()
            .map(|(n, item)| {
                (
                    *item,
                    Rect::new(p.x + 4., p.y + 4. + 33. * n as f32, p.w - 8., 33.),
                )
            })
            .collect();
    }

    pub fn suggestion(&self, n: usize) -> Rect {
        let r = self.url_field;
        Rect::new(r.x, r.bottom() + 6. + 34. * n as f32, r.w, 34.)
    }

    pub fn playback(&self, stop: bool) -> Rect {
        Rect::new(
            self.window.w - if stop { 165. } else { 242. },
            10.,
            72.,
            33.,
        )
    }

    pub fn find_bar(&self) -> Rect {
        Rect::new(
            self.viewport.right() - 410.,
            self.viewport.y + 10.,
            390.,
            46.,
        )
    }

    pub fn find_buttons(&self) -> [Rect; 3] {
        let bar = self.find_bar();
        [108., 74., 40.].map(|offset| Rect::new(bar.right() - offset, bar.y + 7., 32., 32.))
    }

    pub fn hit_test(&self, x: f32, y: f32) -> HitTarget {
        if let Some(custom) = &self.customize_panel {
            for row in &custom.rows {
                if row.remove.contains(x, y) {
                    return HitTarget::PinRemove(row.index);
                }
                if row.edit.contains(x, y) {
                    return HitTarget::PinEdit(row.index);
                }
                if row.up.contains(x, y) {
                    return HitTarget::PinUp(row.index);
                }
                if row.down.contains(x, y) {
                    return HitTarget::PinDown(row.index);
                }
            }
            if custom.close.contains(x, y) {
                return HitTarget::CustomizeClose;
            }
            if custom.name_field.contains(x, y) {
                return HitTarget::CustomizeField(FormField::Name);
            }
            if custom.url_field.contains(x, y) {
                return HitTarget::CustomizeField(FormField::Url);
            }
            if custom.save.contains(x, y) {
                return HitTarget::CustomizeSave;
            }
            if custom.cancel.contains(x, y) {
                return HitTarget::CustomizeCancel;
            }
            if custom.clock_toggle.contains(x, y) {
                return HitTarget::ClockToggle;
            }
            if custom.panel.contains(x, y) {
                return HitTarget::Overlay;
            }
            return HitTarget::DismissOverlay;
        }
        if let Some(menu) = &self.menu_panel {
            for (item, rect) in &menu.items {
                if rect.contains(x, y) {
                    return HitTarget::MenuItem(*item);
                }
            }
            if self.menu_button.contains(x, y) {
                return HitTarget::Menu;
            }
            if menu.panel.contains(x, y) {
                return HitTarget::Overlay;
            }
            return HitTarget::DismissOverlay;
        }

        for (idx, r) in self.grips.iter().enumerate() {
            if r.contains(x, y)
                && !r.is_empty()
                && (if idx == 0 {
                    self.sidebar.right() <= 0.
                } else {
                    self.pin_dock.x >= self.window.w
                })
            {
                return if idx == 0 {
                    HitTarget::LeftGrip
                } else {
                    HitTarget::RightGrip
                };
            }
        }
        if self.newtab && !self.sidebar.contains(x, y) && !self.pin_dock.contains(x, y) {
            if self.search.contains(x, y) {
                if self.search_arrow.contains(x, y) {
                    return HitTarget::SearchSubmit;
                }
                return HitTarget::SearchField;
            }
            for (i, slot) in self.pins.iter().enumerate() {
                if slot.tile.contains(x, y) || slot.label.contains(x, y) {
                    return HitTarget::Pin(i);
                }
            }
        }

        if self.back.contains(x, y) {
            return HitTarget::Back;
        }
        if self.forward.contains(x, y) {
            return HitTarget::Forward;
        }
        if self.reload.contains(x, y) {
            return HitTarget::Reload;
        }
        if self.gear.contains(x, y) {
            return HitTarget::Gear;
        }
        if self.menu_button.contains(x, y) {
            return HitTarget::Menu;
        }
        if self.star.contains(x, y) {
            return HitTarget::Star;
        }
        if self.url_field.contains(x, y) {
            return HitTarget::UrlField;
        }
        let content_clip = self.sidebar_content_clip();
        if self.pin_dock.contains(x, y) {
            for slot in &self.rail_pins {
                if self.pin_expanded && slot.remove.contains(x, y) {
                    return HitTarget::PinRemove(slot.index);
                }
                if self.pin_expanded && slot.edit.contains(x, y) {
                    return HitTarget::PinEdit(slot.index);
                }
                if slot.hit.contains(x, y) {
                    return HitTarget::RailPin(slot.index);
                }
            }
            return HitTarget::Sidebar;
        }
        if self.new_tab.contains(x, y) {
            return HitTarget::NewTab;
        }
        for slot in &self.tabs {
            let visible = slot.row.intersect(&content_clip);
            if visible.is_empty() {
                continue;
            }
            if !self.collapsed && slot.close.contains(x, y) && visible.contains(x, y) {
                return HitTarget::CloseTab(slot.index);
            }
            if visible.contains(x, y) {
                return HitTarget::Tab(slot.index);
            }
        }
        // The expanded dock overlays the page, so its empty space must not
        // fall through to the viewport underneath.
        if self.sidebar.contains(x, y) {
            return HitTarget::Sidebar;
        }
        if self.viewport.contains(x, y) {
            return HitTarget::Viewport;
        }
        HitTarget::None
    }
}

// ---------------------------------------------------------------------------
// View model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    Internal,
    Secure,
    Insecure,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct TabView {
    pub title: String,
    pub active: bool,
    pub loading: bool,
    pub newtab: bool,
    pub favicon: Option<u64>,
    pub pinned: bool,
    pub audio: bool,
}

#[derive(Debug, Clone)]
pub struct PinView {
    pub label: String,
    pub icon: PinIcon,
}

#[derive(Debug, Clone, Copy)]
pub struct ScrollInfo {
    pub content_height: f32,
    pub scroll_y: f32,
}

#[derive(Debug, Clone)]
pub struct ChromeView {
    pub tabs: Vec<TabView>,
    pub address_text: String,
    pub address_focused: bool,
    pub address_caret: bool,
    pub address_selection: bool,
    pub address_offset: f32,
    pub search_offset: f32,
    pub search_selection: bool,
    pub suggestions: Vec<String>,
    pub suggestion: Option<usize>,
    pub shields_off: bool,
    pub scripts_allowed: bool,
    pub private: bool,
    pub playing: Option<bool>,
    pub security: Security,
    pub can_back: bool,
    pub can_forward: bool,
    pub status_text: Option<String>,
    pub scroll: Option<ScrollInfo>,
    pub newtab: bool,
    pub clock: String,
    pub period: String,
    pub date: String,
    /// Base (design-canvas) clock size after fitting the 410 px column.
    pub clock_font_size: f32,
    /// Shaped advance width of the clock at `clock_font_size`, in design px.
    pub clock_width: f32,
    pub period_font_size: f32,
    pub date_font_size: f32,
    pub search_text: String,
    pub search_focused: bool,
    pub search_caret: bool,
    pub pins: Vec<PinView>,
    pub star_active: bool,
    pub menu_open: bool,
    pub customize_open: bool,
    pub customize_name: String,
    pub customize_url: String,
    pub customize_focus: Option<FormField>,
    pub customize_editing: bool,
    pub customize_error: Option<String>,
    pub clock_24h: bool,
    pub cursor: (f32, f32),
    /// Dock expansion progress, 0 (icon rail) to 1 (full list).
    pub dock_expand: f32,
    /// Continuous selection position in tab-index space for the icon rail.
    pub selection: f32,
    /// Continuous landing-scene position, 0..=2.
    pub scene: f32,
    /// Whether the cinematic landing environments (rather than Espresso
    /// artwork) are active.
    pub scenic: bool,
    /// Hover/press scale of the circular New Tab button.
    pub new_tab_scale: f32,
    /// Pinned-website dock expansion progress, 0..1.
    pub pin_expand: f32,
    /// Continuous selection position in pinned-site index space.
    pub pin_selection: f32,
}

// ---------------------------------------------------------------------------
// Scene building
// ---------------------------------------------------------------------------

fn rect(scene: &mut Scene, r: Rect, color: Color, radius: f32) {
    if r.w > 0.0 && r.h > 0.0 && color.a > 0 {
        scene.ui_rects.push(RectPrimitive {
            rect: r,
            color,
            radius,
            clip: None,
            stroke: 0.0,
        });
    }
}

fn rect_clipped(scene: &mut Scene, r: Rect, clip: Rect, color: Color, radius: f32) {
    let visible = r.intersect(&clip);
    if r.w > 0.0 && r.h > 0.0 && !visible.is_empty() && color.a > 0 {
        scene.ui_rects.push(RectPrimitive {
            rect: r,
            color,
            radius,
            clip: Some(clip),
            stroke: 0.0,
        });
    }
}

fn outline(scene: &mut Scene, r: Rect, color: Color, radius: f32, stroke: f32) {
    if r.w > 0.0 && r.h > 0.0 && color.a > 0 && stroke > 0.0 {
        scene.ui_rects.push(RectPrimitive {
            rect: r,
            color,
            radius,
            clip: None,
            stroke,
        });
    }
}

fn bordered(scene: &mut Scene, r: Rect, fill: Color, border: Color, radius: f32) {
    rect(scene, r, fill, radius);
    outline(scene, r, border, radius, 1.0);
}

fn text(scene: &mut Scene, t: TextPrimitive) {
    if !t.text.is_empty() {
        scene.ui_text.push(t);
    }
}

fn icon(scene: &mut Scene, icon: Icon, rect: Rect, opacity: f32, clip: Option<Rect>) {
    if rect.w <= 0.0 || rect.h <= 0.0 || opacity <= 0.0 {
        return;
    }
    scene.ui_images.push(ImageLayer {
        image: icon.texture_id(),
        rect,
        uv: [0.0, 0.0, 1.0, 1.0],
        opacity: opacity.clamp(0.0, 1.0),
        clip,
    });
}

fn scaled(r: Rect, factor: f32) -> Rect {
    let w = r.w * factor;
    let h = r.h * factor;
    Rect::new(r.x + (r.w - w) * 0.5, r.y + (r.h - h) * 0.5, w, h)
}

fn estimate_width(s: &str, size: f32, family: FontFamily) -> f32 {
    let factor = match family {
        FontFamily::Sans => 0.53,
        FontFamily::Mono => 0.60,
        FontFamily::Inter => 0.53,
        FontFamily::Bodoni => 0.53,
        FontFamily::BodoniItalic => 0.47,
    };
    s.chars().count() as f32 * size * factor
}

/// Approximate text width for hit boxes and caret placement.
pub fn estimate_text_width(s: &str, font_size: f32, mono: bool) -> f32 {
    s.chars().count() as f32 * font_size * if mono { 0.60 } else { 0.53 }
}

pub struct FindView<'a> {
    pub query: &'a str,
    pub counter: String,
    pub selected: bool,
    pub caret: bool,
    pub width: f32,
}

pub fn add_find_bar(
    scene: &mut Scene,
    layout: &ChromeLayout,
    view: FindView<'_>,
    cursor: (f32, f32),
) {
    use tokens::*;
    let bar = layout.find_bar();
    bordered(scene, bar, ESPRESSO, SEAM, 10.);
    icon(
        scene,
        Icon::Search,
        Rect::new(bar.x + 13., bar.y + 14., 18., 18.),
        0.85,
        None,
    );
    let field = Rect::new(bar.x + 40., bar.y + 8., 154., 30.);
    let empty = view.query.is_empty();
    let end = view.width.min(field.w - 2.);
    if view.selected && !empty {
        rect(
            scene,
            Rect::new(field.x, field.y + 3., end + 2., 24.),
            SEAM,
            3.,
        );
    } else if view.caret {
        rect(
            scene,
            Rect::new(field.x + end, bar.y + 14., 1.5, 18.),
            IVORY,
            0.5,
        );
    }
    text(
        scene,
        TextPrimitive::new(
            if empty { "Find in page" } else { view.query },
            field.x + end - view.width + 1.,
            bar.y + 13.,
            15.,
            if empty { IVORY_MUTED } else { IVORY },
        )
        .inter()
        .clip(field),
    );
    text(
        scene,
        TextPrimitive::new(view.counter, field.right(), bar.y + 14., 13., IVORY_SOFT)
            .inter()
            .align(TextAlign::Center)
            .max_width(84.),
    );
    for (r, glyph) in
        layout
            .find_buttons()
            .into_iter()
            .zip([Icon::Back, Icon::Forward, Icon::Close])
    {
        let hot = r.contains(cursor.0, cursor.1);
        if hot {
            rect(scene, r, HOVER, 6.);
        }
        icon(
            scene,
            glyph,
            r.inset(7., 7.),
            if hot { 1. } else { 0.82 },
            None,
        );
    }
}

fn drawer_surface(scene: &mut Scene, panel: Rect) {
    rect(
        scene,
        Rect::new(panel.x + 1.0, panel.y + 3.0, panel.w, panel.h),
        Color::rgba(0, 0, 0, 60),
        DOCK_RADIUS,
    );
    rect(
        scene,
        panel,
        Color::rgba(0x1A, 0x0E, 0x08, 224),
        DOCK_RADIUS,
    );
    outline(
        scene,
        panel,
        Color::rgba(0x49, 0x32, 0x24, 200),
        DOCK_RADIUS,
        1.0,
    );
    outline(
        scene,
        panel.inset(1.0, 1.0),
        Color::rgba(0xFB, 0xEB, 0xD3, 12),
        DOCK_RADIUS - 1.0,
        1.0,
    );
}

/// Build the chrome plane (rects, images and text) for the current state.
pub fn build_chrome_scene(layout: &ChromeLayout, view: &ChromeView, scene: &mut Scene) {
    use tokens::*;

    let hover = layout.hit_test(view.cursor.0, view.cursor.1);
    let sidebar = layout.sidebar;
    let overlay_open = view.menu_open || view.customize_open;

    // ---- Floating navigation dock ---------------------------------------
    // The panel width animates between the icon rail and the full list; the
    // page viewport never depends on it, so expansion overlays content.
    if sidebar.right() > 0. && !overlay_open {
        let dock = sidebar;
        let content_clip = layout.sidebar_content_clip().intersect(&dock);
        drawer_surface(scene, dock);
        // The floating selection surface glides between tab positions.
        if !layout.tabs.is_empty() && !view.tabs.is_empty() {
            let step = if layout.collapsed { 52. } else { 42. };
            let first_y = layout.tabs[0].row.y;
            let last = (view.tabs.len() - 1) as f32;
            let selection = view.selection.clamp(0.0, last);
            let y = first_y + selection * step;
            let surface = Rect::new(
                dock.x + 7.,
                y - 1.,
                dock.w - 14.,
                if layout.collapsed { 48. } else { 38. },
            );
            rect_clipped(
                scene,
                surface,
                content_clip,
                Color::rgba(0x9C, 0x75, 0x54, 90),
                16.0,
            );
            rect_clipped(
                scene,
                surface.inset(1.0, 1.0),
                content_clip,
                Color::rgba(0x24, 0x15, 0x0D, 236),
                15.0,
            );
        }

        for slot in &layout.tabs {
            let Some(tab) = view.tabs.get(slot.index) else {
                continue;
            };
            let row = slot.row;
            if row.intersect(&content_clip).is_empty() {
                continue;
            }
            let hot = matches!(hover, HitTarget::Tab(i) if i == slot.index)
                || matches!(hover, HitTarget::CloseTab(i) if i == slot.index);
            if layout.collapsed {
                let distance = (slot.index as f32 - view.selection).abs();
                let near = (-distance * distance * 0.9).exp();
                let scale = 1.0 + 0.14 * near;
                let opacity = 0.60 + 0.40 * near;
                if hot {
                    rect_clipped(scene, row, content_clip, HOVER, 12.0);
                }
                if tab.newtab {
                    text(
                        scene,
                        TextPrimitive::new("A", row.x, row.y + 5.5, 27.0, IVORY)
                            .bodoni_italic()
                            .line_height(31.0)
                            .align(TextAlign::Center)
                            .max_width(row.w)
                            .clip(content_clip),
                    );
                } else if let Some(image) = tab.favicon {
                    scene.ui_images.push(ImageLayer {
                        image,
                        rect: scaled(slot.icon, scale),
                        uv: [0., 0., 1., 1.],
                        opacity,
                        clip: Some(content_clip),
                    });
                } else {
                    icon(
                        scene,
                        Icon::Globe,
                        scaled(slot.icon, scale),
                        opacity,
                        Some(content_clip),
                    );
                }
                if tab.loading {
                    rect_clipped(
                        scene,
                        Rect::new(row.right() - 11.0, row.bottom() - 11.0, 6.0, 6.0),
                        content_clip,
                        AMBER,
                        3.0,
                    );
                }
            } else {
                if hot {
                    rect_clipped(scene, row, content_clip, HOVER_SOFT, 9.0);
                }
                if tab.newtab {
                    text(
                        scene,
                        TextPrimitive::new("A", row.x + 10.0, row.y + 4.5, 20.0, IVORY)
                            .bodoni_italic()
                            .line_height(25.0)
                            .max_width(24.0)
                            .clip(content_clip),
                    );
                } else if let Some(image) = tab.favicon {
                    scene.ui_images.push(ImageLayer {
                        image,
                        rect: slot.icon,
                        uv: [0., 0., 1., 1.],
                        opacity: 1.,
                        clip: Some(content_clip),
                    });
                } else {
                    icon(
                        scene,
                        Icon::Globe,
                        Rect::new(row.x + 8.0, row.y + 6.0, 24.0, 24.0),
                        if tab.active { 0.95 } else { 0.65 },
                        Some(content_clip),
                    );
                }
                let text_x = row.x + 40.0;
                let max_w =
                    (slot.close.x - text_x - if tab.audio || tab.loading { 24. } else { 6. })
                        .max(20.);
                text(
                    scene,
                    TextPrimitive::new(
                        &tab.title,
                        text_x,
                        row.y + 8.5,
                        14.0,
                        if tab.active { IVORY } else { IVORY_MUTED },
                    )
                    .inter()
                    .weight(if tab.active { 600 } else { 400 })
                    .max_width(max_w)
                    .clip(Rect::new(text_x, row.y, max_w, row.h).intersect(&content_clip)),
                );
                if tab.loading {
                    rect_clipped(
                        scene,
                        Rect::new(slot.close.x - 9.0, row.y + 15.0, 6.0, 6.0),
                        content_clip,
                        AMBER,
                        3.0,
                    );
                }
                if tab.audio {
                    text(
                        scene,
                        TextPrimitive::new("♪", slot.close.x - 17.0, row.y + 8.0, 14.0, IVORY_SOFT)
                            .inter()
                            .clip(content_clip),
                    );
                }
                let close_hot = matches!(hover, HitTarget::CloseTab(i) if i == slot.index);
                if close_hot {
                    rect_clipped(scene, slot.close, content_clip, HOVER, 5.0);
                }
                icon(
                    scene,
                    Icon::Close,
                    Rect::new(slot.close.x + 1.0, slot.close.y + 1.0, 18.0, 18.0),
                    if close_hot { 1.0 } else { 0.62 },
                    Some(content_clip),
                );
            }
        }

        for slot in &layout.tabs {
            if view.tabs.get(slot.index).is_some_and(|t| t.pinned) {
                rect_clipped(
                    scene,
                    Rect::new(slot.row.x + 3., slot.row.y + 6., 3., slot.row.h - 12.),
                    content_clip,
                    IVORY_SOFT,
                    1.5,
                );
            }
        }
        let hot = hover == HitTarget::NewTab;
        let r = layout.new_tab;
        bordered(scene, r, if hot { SELECTED } else { HOVER_SOFT }, SEAM, 12.);
        let plus = Rect::new(r.x + 13., r.y + 10., 20., 20.);
        icon(
            scene,
            Icon::Plus,
            scaled(plus, view.new_tab_scale),
            1.,
            None,
        );
        if !layout.collapsed {
            text(
                scene,
                TextPrimitive::new("New tab", r.x + 44., r.y + 10., 14., IVORY)
                    .inter()
                    .weight(600)
                    .clip(r),
            );
            text(
                scene,
                TextPrimitive::new("Ctrl+T", r.right() - 63., r.y + 12., 12., IVORY_MUTED)
                    .inter()
                    .max_width(50.)
                    .align(TextAlign::Right)
                    .clip(r),
            );
        }
    }

    // ---- Pinned websites dock (upper right) ------------------------------
    if layout.pin_dock.x < layout.window.w && !overlay_open {
        let base = layout.pin_dock;
        let panel = base;
        drawer_surface(scene, panel);
        let clip = Rect::new(panel.x + 2.0, panel.y + 2.0, panel.w - 4.0, panel.h - 4.0);
        let step = if !layout.pin_expanded { 44.0 } else { 42.0 };
        if !view.pins.is_empty() {
            let last = (view.pins.len() - 1) as f32;
            let selection = view.pin_selection.clamp(0.0, last);
            let y = base.y + 10.0 - layout.pin_scroll + selection * step;
            rect_clipped(
                scene,
                Rect::new(base.x + 4.0, y - 2.0, (panel.w - 8.0).max(20.0), 44.0),
                clip,
                Color::rgba(0x9C, 0x75, 0x54, 85),
                16.0,
            );
            rect_clipped(
                scene,
                Rect::new(base.x + 5.0, y - 1.0, (panel.w - 10.0).max(18.0), 42.0),
                clip,
                Color::rgba(0x24, 0x15, 0x0D, 190),
                15.0,
            );
        }
        for slot in &layout.rail_pins {
            let Some(pin) = view.pins.get(slot.index) else {
                continue;
            };
            let distance = (slot.index as f32 - view.pin_selection).abs();
            let near = (-distance * distance * 0.9).exp();
            let scale = 1.0 + 0.12 * near;
            let opacity = 0.62 + 0.38 * near;
            let hot = hover == HitTarget::RailPin(slot.index);
            if hot {
                rect_clipped(scene, slot.hit, clip, HOVER, 9.);
            }
            icon(
                scene,
                pin.icon.icon(),
                scaled(slot.icon, scale),
                if hot { 1.0 } else { opacity },
                Some(clip),
            );
            if layout.pin_expanded {
                text(
                    scene,
                    TextPrimitive::new(
                        &pin.label,
                        slot.hit.x + 32.0,
                        slot.hit.y + 9.0,
                        13.5,
                        IVORY,
                    )
                    .inter()
                    .max_width((slot.hit.w - 96.0).max(20.0))
                    .clip(
                        Rect::new(slot.hit.x + 32., slot.hit.y, slot.hit.w - 96., slot.hit.h)
                            .intersect(&clip),
                    ),
                );
                let edit_hot = hover == HitTarget::PinEdit(slot.index);
                let remove_hot = hover == HitTarget::PinRemove(slot.index);
                icon(
                    scene,
                    Icon::Sliders,
                    slot.edit.inset(2.0, 2.0),
                    if edit_hot { 1.0 } else { 0.55 },
                    Some(clip),
                );
                icon(
                    scene,
                    Icon::Close,
                    slot.remove.inset(2.0, 2.0),
                    if remove_hot { 1.0 } else { 0.55 },
                    Some(clip),
                );
            }
        }
    }

    if !overlay_open && !layout.focus_mode {
        for (i, r) in layout.grips.iter().enumerate() {
            if r.is_empty()
                || (i == 0 && sidebar.right() > 0.)
                || (i == 1 && layout.pin_dock.x < layout.window.w)
            {
                continue;
            }
            let hot = r.contains(view.cursor.0, view.cursor.1);
            let strip = r.inset(3., 6.);
            rect(scene, strip, Color::rgba(30, 18, 13, 115), 3.);
            rect(
                scene,
                strip.inset(1.5, 2.),
                IVORY.with_alpha_factor(if hot { 1. } else { 0.68 }),
                2.,
            );
        }
    }

    // ---- Toolbar ---------------------------------------------------------
    let toolbar = layout.toolbar;
    rect(scene, toolbar, ESPRESSO, 0.0);
    if toolbar.h > 1.0 {
        rect(
            scene,
            Rect::new(0.0, toolbar.bottom() - 1.0, toolbar.w, 1.0),
            SEAM,
            0.0,
        );
    }
    if layout.window.w >= 760. {
        text(
            scene,
            TextPrimitive::new(
                if view.private { "Private" } else { "Arete" },
                19.0,
                10.0,
                24.0,
                IVORY,
            )
            .bodoni_italic(),
        );
    }

    nav_button(
        scene,
        layout.back,
        Icon::Back,
        view.can_back,
        hover == HitTarget::Back,
    );
    nav_button(
        scene,
        layout.forward,
        Icon::Forward,
        view.can_forward,
        hover == HitTarget::Forward,
    );
    nav_button(
        scene,
        layout.reload,
        if view.tabs.iter().any(|t| t.active && t.loading) {
            Icon::Close
        } else {
            Icon::Reload
        },
        true,
        hover == HitTarget::Reload,
    );

    let field = layout.url_field;
    let field_hover = hover == HitTarget::UrlField;
    let border = if view.address_focused {
        IVORY
    } else if field_hover {
        Color::rgb(0xC4, 0x9A, 0x72)
    } else {
        PIN
    };
    bordered(
        scene,
        field,
        if view.address_focused {
            Color::rgb(0x1D, 0x11, 0x0A)
        } else {
            Color::rgb(0x16, 0x0D, 0x08)
        },
        border,
        10.0,
    );
    let insecure = matches!(view.security, Security::Insecure) && !view.address_focused;
    let addr_x = field.x + if insecure { 113.0 } else { 17.0 };
    if insecure {
        text(
            scene,
            TextPrimitive::new(
                "Not secure",
                field.x + 16.,
                field.y + 8.,
                14.,
                Color::rgb(240, 157, 115),
            )
            .inter(),
        );
    }
    let addr_clip = field.inset(6.0, 4.0);
    let addr_clip = Rect::new(
        addr_clip.x,
        addr_clip.y,
        (addr_clip.w - 34.0).max(20.0),
        addr_clip.h,
    );
    let offset = (view.address_offset - addr_clip.w + 23.).max(0.);
    if view.address_selection {
        rect(
            scene,
            Rect::new(
                addr_x - 2.,
                field.y + 6.,
                (view.address_offset + 4.).min(addr_clip.w - 12.),
                24.,
            ),
            SEAM,
            4.,
        );
    }
    text(
        scene,
        TextPrimitive::new(
            &view.address_text,
            addr_x - offset,
            field.y + 6.5,
            16.0,
            IVORY,
        )
        .inter()
        .max_width((field.w - 60.0).max(20.0))
        .clip(addr_clip),
    );
    if view.address_focused && view.address_caret && !view.address_selection {
        let w = view.address_offset - offset;
        let caret_x = (addr_x + w + 1.0).min(layout.star.x - 8.0);
        rect(
            scene,
            Rect::new(caret_x, field.y + 9.0, 1.5, 19.0),
            IVORY,
            0.75,
        );
    }
    let star_hover = hover == HitTarget::Star;
    if star_hover || view.star_active {
        rect(
            scene,
            layout.star.inset(-3.0, -3.0),
            if view.star_active { PIN_DIM } else { HOVER },
            7.0,
        );
    }
    icon(
        scene,
        Icon::Star,
        layout.star,
        if view.star_active || star_hover {
            1.0
        } else {
            0.9
        },
        None,
    );

    nav_button(
        scene,
        layout.gear,
        Icon::Gear,
        true,
        hover == HitTarget::Gear,
    );
    let menu_hover = hover == HitTarget::Menu;
    if menu_hover || view.menu_open {
        rect(
            scene,
            Rect::new(
                layout.menu_button.x + 1.0,
                layout.menu_button.y + 1.0,
                28.0,
                28.0,
            ),
            if view.menu_open { SELECTED } else { HOVER },
            7.0,
        );
    }
    icon(
        scene,
        Icon::Menu,
        Rect::new(
            layout.menu_button.x + 2.5,
            layout.menu_button.y + 2.5,
            25.0,
            25.0,
        ),
        if menu_hover || view.menu_open {
            1.0
        } else {
            0.86
        },
        None,
    );

    // ---- New-tab landing art --------------------------------------------
    if view.newtab && !overlay_open {
        let s = layout.newtab_scale;
        let (_ox, oy) = layout.newtab_origin;

        // Clock, AM/PM period and italic date.
        let clock_design = if view.clock_font_size > 0.0 {
            view.clock_font_size
        } else {
            138.0
        };
        let clock_size = clock_design * s;
        let period_w = if view.period.is_empty() {
            0.
        } else {
            (16. + view.period_font_size * 1.6) * s
        };
        let clock_x = (layout.window.w - view.clock_width * s - period_w) * 0.5;
        let clock_top = oy + 454.0 * s - clock_size * 0.8725;
        text(
            scene,
            TextPrimitive::new(&view.clock, clock_x, clock_top, clock_size, IVORY)
                .bodoni()
                .line_height(clock_size * 1.02),
        );
        if !view.period.is_empty() {
            let period_design = if view.period_font_size > 0.0 {
                view.period_font_size
            } else {
                32.0
            };
            let period_size = period_design * s;
            let clock_w = if view.clock_width > 0.0 {
                view.clock_width
            } else {
                estimate_width(&view.clock, clock_design, FontFamily::Bodoni)
            };
            let period_x = clock_x + clock_w * s + 16.0 * s;
            let period_top = oy + (400.0 - 0.1125 * period_design) * s;
            text(
                scene,
                TextPrimitive::new(&view.period, period_x, period_top, period_size, IVORY)
                    .bodoni()
                    .line_height(period_size * 1.02),
            );
        }
        let date_design = if view.date_font_size > 0.0 {
            view.date_font_size
        } else {
            37.0
        };
        let date_size = date_design * s;
        let date_top = oy + (479.0 - 0.16216 * date_design) * s;
        text(
            scene,
            TextPrimitive::new(&view.date, 0., date_top, date_size, IVORY)
                .bodoni_italic()
                .max_width(layout.window.w)
                .align(TextAlign::Center)
                .line_height(date_size * 1.2),
        );

        // Search field.
        let search = layout.search;
        let search_radius = search.h * 0.5;
        let search_hot = hover == HitTarget::SearchField || hover == HitTarget::SearchSubmit;
        let search_border = if view.search_focused {
            IVORY
        } else if search_hot {
            Color::rgb(0xC9, 0x9C, 0x74)
        } else {
            PIN_LINE
        };
        bordered(
            scene,
            search,
            if view.search_focused {
                Color::rgba(20, 12, 9, 209)
            } else {
                Color::rgba(20, 12, 9, 148)
            },
            search_border,
            search_radius,
        );
        let search_icon = (25.0 * s).max(18.);
        icon(
            scene,
            Icon::Search,
            Rect::new(
                search.x + 22.5 * s,
                search.y + (search.h - search_icon) * 0.5,
                search_icon,
                search_icon,
            ),
            0.92,
            None,
        );
        let placeholder = "Search or enter a URL";
        let search_text = if view.search_text.is_empty() {
            placeholder
        } else {
            &view.search_text
        };
        let search_color = if view.search_text.is_empty() {
            IVORY.with_alpha_factor(0.86)
        } else {
            IVORY
        };
        let search_font = (18.0 * s).max(14.);
        let search_text_x = search.x + (56.0 * s).max(42.);
        let search_text_top = search.y + (search.h - search_font * 1.35) * 0.5 + 1.0 * s;
        let text_max = (layout.search_arrow.x - search_text_x - 8.0 * s).max(20.0);
        let search_clip = Rect::new(
            search_text_x - 2.0 * s,
            search.y + 4.0 * s,
            text_max + 4.0 * s,
            search.h - 8.0 * s,
        );
        let offset = (view.search_offset - search_clip.w + 6.).max(0.);
        if view.search_selection {
            rect(
                scene,
                Rect::new(
                    search_text_x,
                    search.y + search.h * 0.26,
                    view.search_offset.min(search_clip.w),
                    search.h * 0.48,
                ),
                SEAM,
                4.,
            );
        }
        text(
            scene,
            TextPrimitive::new(
                search_text,
                search_text_x - offset,
                search_text_top,
                search_font,
                search_color,
            )
            .inter()
            .max_width(text_max)
            .clip(search_clip),
        );
        if view.search_focused && view.search_caret && !view.search_selection {
            let w = view.search_offset - offset;
            let caret_x = (search_text_x + w + 1.0 * s).min(layout.search_arrow.x - 8.0 * s);
            rect(
                scene,
                Rect::new(
                    caret_x,
                    search.y + (search.h - 22.0 * s) * 0.5,
                    1.5 * s,
                    22.0 * s,
                ),
                IVORY,
                0.75,
            );
        }
        let arrow_size = (26.0 * s).max(17.);
        let arrow_color = if search_hot || view.search_focused {
            IVORY
        } else {
            IVORY_SOFT
        };
        text(
            scene,
            TextPrimitive::new(
                "→",
                search.x,
                search.y + (search.h - arrow_size * 1.35) * 0.5 + 1.0 * s,
                arrow_size,
                arrow_color,
            )
            .inter()
            .align(TextAlign::Right)
            .max_width(search.w - 24.0 * s),
        );
    }

    // ---- Scrollbar and link status pill ----------------------------------
    if let Some(scroll) = view.scroll
        && !view.newtab
    {
        let vp = layout.viewport;
        if scroll.content_height > vp.h && vp.h > 0.0 {
            let track = Rect::new(vp.right() - 9.0, vp.y + 4.0, 6.0, (vp.h - 8.0).max(0.0));
            let ratio = (vp.h / scroll.content_height).clamp(0.0, 1.0);
            let thumb_h = (track.h * ratio).max(28.0).min(track.h);
            let max_scroll = (scroll.content_height - vp.h).max(1.0);
            let t = (scroll.scroll_y / max_scroll).clamp(0.0, 1.0);
            let thumb_y = track.y + t * (track.h - thumb_h);
            rect(
                scene,
                Rect::new(track.x, thumb_y, track.w, thumb_h),
                PIN_DIM,
                3.0,
            );
        }
    }
    if let Some(status) = &view.status_text
        && !status.is_empty()
    {
        let est_w = (status.chars().count() as f32 * 6.9 + 24.0).clamp(90.0, 540.0);
        let vp = layout.viewport;
        let pill = Rect::new(
            vp.x + 12.0,
            (vp.bottom() - 38.0).max(vp.y + 8.0),
            est_w.min((vp.w - 24.0).max(80.0)),
            25.0,
        );
        bordered(scene, pill, PANEL, SEAM, 6.0);
        text(
            scene,
            TextPrimitive::new(status, pill.x + 10.0, pill.y + 5.0, 12.0, IVORY_SOFT)
                .inter()
                .max_width((pill.w - 20.0).max(20.0))
                .clip(pill),
        );
    }

    if let Some(paused) = view.playing {
        for stop in [false, true] {
            let r = layout.playback(stop);
            rect(
                scene,
                r,
                if r.contains(view.cursor.0, view.cursor.1) {
                    PIN_DIM
                } else {
                    ESPRESSO_3
                },
                7.,
            );
            text(
                scene,
                TextPrimitive::new(
                    if stop {
                        "Stop"
                    } else if paused {
                        "Resume"
                    } else {
                        "Pause"
                    },
                    r.x,
                    r.y + 7.,
                    14.,
                    IVORY,
                )
                .inter()
                .align(TextAlign::Center)
                .max_width(r.w),
            );
        }
    }
    for (i, s) in view.suggestions.iter().enumerate() {
        let r = layout.suggestion(i);
        let selected = view.suggestion == Some(i) || r.contains(view.cursor.0, view.cursor.1);
        rect(scene, r, if selected { SEAM } else { ESPRESSO_2 }, 0.);
        text(
            scene,
            TextPrimitive::new(s, r.x + 16., r.y + 6., 15., IVORY)
                .inter()
                .clip(r.inset(10., 0.)),
        );
    }
    // ---- Overlay veil, menu and customize panels -------------------------
    if overlay_open {
        rect(
            scene,
            layout.viewport,
            Color::rgba(0x08, 0x05, 0x03, 110),
            0.0,
        );
    }

    if view.menu_open
        && let Some(menu) = &layout.menu_panel
    {
        if menu.grouped {
            menu::paint(menu, view, hover, scene)
        } else {
            rect(scene, menu.panel, SEAM, 11.0);
            rect(scene, menu.panel.inset(1.0, 1.0), ESPRESSO, 10.0);
            for (item, r) in &menu.items {
                let hot = hover == HitTarget::MenuItem(*item);
                if hot {
                    rect(scene, *r, HOVER, 6.0);
                }
                text(
                    scene,
                    TextPrimitive::new(
                        match item {
                            MenuItem::Shields if view.shields_off => "Enable Shields for site",
                            MenuItem::Script if view.scripts_allowed => "Block site JavaScript",
                            MenuItem::PinTab if view.tabs.iter().any(|t| t.active && t.pinned) => {
                                "Unpin tab"
                            }
                            _ => item.label(),
                        },
                        r.x + 12.0,
                        r.y + 8.0,
                        14.0,
                        if hot { IVORY } else { IVORY_SOFT },
                    )
                    .inter(),
                );
            }
        }
    }
    if view.customize_open
        && let Some(custom) = &layout.customize_panel
    {
        rect(scene, custom.panel, PIN, 14.0);
        rect(scene, custom.panel.inset(1.0, 1.0), PANEL, 13.0);

        text(
            scene,
            TextPrimitive::new(
                "Customize",
                custom.panel.x + 16.0,
                custom.panel.y + 12.0,
                27.0,
                IVORY,
            )
            .bodoni_italic(),
        );
        let close_hot = hover == HitTarget::CustomizeClose;
        if close_hot {
            rect(scene, custom.close, HOVER, 6.0);
        }
        icon(
            scene,
            Icon::Close,
            Rect::new(custom.close.x + 4.0, custom.close.y + 4.0, 20.0, 20.0),
            if close_hot { 1.0 } else { 0.78 },
            None,
        );
        text(
            scene,
            TextPrimitive::new(
                "PINNED SITES",
                custom.panel.x + 16.0,
                custom.panel.y + 50.0,
                11.0,
                IVORY_MUTED,
            )
            .inter()
            .weight(600),
        );

        for row in &custom.rows {
            let Some(pin) = view.pins.get(row.index) else {
                continue;
            };
            icon(
                scene,
                pin.icon.icon(),
                Rect::new(row.row.x, row.row.y + 4.0, 22.0, 22.0),
                0.9,
                None,
            );
            let label_x = row.row.x + 30.0;
            let label_w = (row.up.x - label_x - 6.0).max(20.0);
            text(
                scene,
                TextPrimitive::new(&pin.label, label_x, row.row.y + 6.0, 14.0, IVORY)
                    .inter()
                    .max_width(label_w)
                    .clip(Rect::new(label_x, row.row.y, label_w, row.row.h)),
            );
            let up_hot = hover == HitTarget::PinUp(row.index) && row.index > 0;
            let down_hot =
                hover == HitTarget::PinDown(row.index) && row.index + 1 < view.pins.len();
            let edit_hot = hover == HitTarget::PinEdit(row.index);
            let remove_hot = hover == HitTarget::PinRemove(row.index);
            if up_hot {
                rect(scene, row.up, HOVER, 5.0);
            }
            if down_hot {
                rect(scene, row.down, HOVER, 5.0);
            }
            if edit_hot {
                rect(scene, row.edit, HOVER, 5.0);
            }
            if remove_hot {
                rect(scene, row.remove, HOVER, 5.0);
            }
            text(
                scene,
                TextPrimitive::new(
                    "↑",
                    row.up.x + 7.0,
                    row.up.y + 3.0,
                    15.0,
                    if row.index > 0 { IVORY_SOFT } else { IVORY_DIM },
                )
                .inter(),
            );
            text(
                scene,
                TextPrimitive::new(
                    "↓",
                    row.down.x + 7.0,
                    row.down.y + 3.0,
                    15.0,
                    if row.index + 1 < view.pins.len() {
                        IVORY_SOFT
                    } else {
                        IVORY_DIM
                    },
                )
                .inter(),
            );
            text(
                scene,
                TextPrimitive::new(
                    "Edit",
                    row.edit.x + 7.0,
                    row.edit.y + 4.0,
                    12.0,
                    if edit_hot { IVORY } else { IVORY_MUTED },
                )
                .inter(),
            );
            icon(
                scene,
                Icon::Close,
                Rect::new(row.remove.x + 3.0, row.remove.y + 3.0, 18.0, 18.0),
                if remove_hot { 1.0 } else { 0.6 },
                None,
            );
        }

        form_field(
            scene,
            "Site name",
            &view.customize_name,
            custom.name_field,
            view.customize_focus == Some(FormField::Name),
            hover == HitTarget::CustomizeField(FormField::Name),
        );
        form_field(
            scene,
            "https://example.com",
            &view.customize_url,
            custom.url_field,
            view.customize_focus == Some(FormField::Url),
            hover == HitTarget::CustomizeField(FormField::Url),
        );
        if let Some(err) = &view.customize_error {
            text(
                scene,
                TextPrimitive::new(
                    err,
                    custom.url_field.x + 2.0,
                    custom.error_y,
                    12.0,
                    Color::rgb(0xE0, 0x8A, 0x6A),
                )
                .inter()
                .max_width(custom.url_field.w)
                .clip(Rect::new(
                    custom.url_field.x,
                    custom.error_y,
                    custom.url_field.w,
                    16.0,
                )),
            );
        }

        let save_hot = hover == HitTarget::CustomizeSave;
        bordered(
            scene,
            custom.save,
            if save_hot {
                Color::rgba(0x9C, 0x75, 0x54, 120)
            } else {
                Color::rgba(0x9C, 0x75, 0x54, 52)
            },
            PIN,
            8.0,
        );
        let save_label = if view.customize_editing {
            "Save changes"
        } else {
            "Add site"
        };
        text(
            scene,
            TextPrimitive::new(save_label, custom.save.x, custom.save.y + 8.0, 14.0, IVORY)
                .inter()
                .align(TextAlign::Center)
                .max_width(custom.save.w),
        );
        let cancel_hot = hover == HitTarget::CustomizeCancel;
        bordered(
            scene,
            custom.cancel,
            if cancel_hot {
                HOVER
            } else {
                Color::TRANSPARENT
            },
            SEAM_SOFT,
            8.0,
        );
        text(
            scene,
            TextPrimitive::new(
                if view.customize_editing {
                    "Cancel"
                } else {
                    "Clear"
                },
                custom.cancel.x,
                custom.cancel.y + 8.0,
                14.0,
                IVORY_MUTED,
            )
            .inter()
            .align(TextAlign::Center)
            .max_width(custom.cancel.w),
        );

        let clock_hot = hover == HitTarget::ClockToggle;
        if clock_hot {
            rect(scene, custom.clock_toggle, HOVER_SOFT, 6.0);
        }
        let check = Rect::new(
            custom.clock_toggle.x + 2.0,
            custom.clock_toggle.y + 5.0,
            18.0,
            18.0,
        );
        bordered(scene, check, ESPRESSO_2, PIN, 4.0);
        if view.clock_24h {
            rect(scene, check.inset(4.0, 4.0), IVORY, 2.0);
        }
        text(
            scene,
            TextPrimitive::new(
                "24-hour clock",
                custom.clock_toggle.x + 28.0,
                custom.clock_toggle.y + 5.5,
                14.0,
                IVORY_SOFT,
            )
            .inter(),
        );
    }
}

fn nav_button(scene: &mut Scene, r: Rect, icon_kind: Icon, enabled: bool, hovered: bool) {
    use tokens::*;
    if enabled && hovered {
        rect(scene, r, HOVER, 8.0);
    }
    icon(
        scene,
        icon_kind,
        r,
        if enabled {
            if hovered { 1.0 } else { 0.86 }
        } else {
            0.56
        },
        None,
    );
}

fn form_field(
    scene: &mut Scene,
    placeholder: &str,
    value: &str,
    r: Rect,
    focused: bool,
    hovered: bool,
) {
    use tokens::*;
    let border = if focused {
        IVORY
    } else if hovered {
        PIN
    } else {
        SEAM_SOFT
    };
    bordered(scene, r, ESPRESSO_2, border, 8.0);
    let shown = if value.is_empty() { placeholder } else { value };
    let color = if value.is_empty() { IVORY_DIM } else { IVORY };
    let clip = r.inset(8.0, 3.0);
    text(
        scene,
        TextPrimitive::new(shown, r.x + 10.0, r.y + 7.0, 14.0, color)
            .inter()
            .max_width((r.w - 20.0).max(20.0))
            .clip(clip),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_panels_release_page_and_keep_toolbar_centered() {
        for width in [900., 960., 1280., 1920.] {
            for t in [0., 0.5, 1.] {
                let l = ChromeLayout::compute(width, 620., true)
                    .drawers(0., 0., false)
                    .centered_field(t, false)
                    .with_tabs(60)
                    .with_pin_dock(6);
                assert_eq!(l.hit_test(40., 105.), HitTarget::Viewport);
                assert_eq!(l.hit_test(width - 40., 105.), HitTarget::Viewport);
                assert_eq!(l.hit_test(16., l.grips[0].y + 10.), HitTarget::LeftGrip);
                assert_eq!(
                    l.hit_test(width - 16., l.grips[1].y + 10.),
                    HitTarget::RightGrip
                );
                assert!((l.url_field.x + l.url_field.w * 0.5 - width * 0.5).abs() < 0.01);
                assert!(l.url_field.x >= l.reload.right() && l.url_field.right() <= l.gear.x);
            }
        }
    }
    #[test]
    fn handles_and_panel_trajectories_are_mirrored() {
        for w in [800., 960., 1280., 1920.] {
            for t in [0., 0.25, 0.5, 0.75, 1.] {
                let l = ChromeLayout::compute(w, 800., true)
                    .drawers(t, t, false)
                    .with_tabs(1)
                    .with_newtab(true)
                    .with_pin_dock(6);
                let [left, right] = l.grips;
                assert_eq!(left.x, w - right.right());
                assert_eq!(left.y, right.y);
                assert!(left.bottom() <= l.sidebar.bottom());
                assert!((l.sidebar.right() + l.pin_dock.x - w).abs() < 0.01);
                assert_eq!(l.edge(left.x + 5., left.y + 5.), Some(0));
                assert_eq!(l.edge(right.x + 7., right.y + 5.), Some(1));
                if t == 1. {
                    assert_eq!(
                        l.hit_test(l.new_tab.x + 22., l.new_tab.y + 18.),
                        HitTarget::NewTab
                    );
                }
            }
        }
    }

    #[test]
    fn transient_tabs_keep_header_and_last_row_clickable() {
        let frame = |scroll| {
            ChromeLayout::compute(960., 620., true)
                .drawers(1., 0., false)
                .with_sidebar_scroll(scroll)
                .with_tabs(60)
                .with_newtab(true)
                .with_pin_dock(6)
        };
        let start = frame(0.);
        let end = frame(10000.);
        assert_eq!(start.new_tab, end.new_tab);
        for (l, i) in [(&start, 0), (&end, 59)] {
            let t = l.tabs[i];
            assert_eq!(
                l.hit_test(l.new_tab.x + 20., l.new_tab.y + 14.),
                HitTarget::NewTab
            );
            assert_eq!(l.hit_test(t.row.x + 50., t.row.y + 15.), HitTarget::Tab(i));
            assert_eq!(
                l.hit_test(t.close.x + 5., t.close.y + 5.),
                HitTarget::CloseTab(i)
            );
            assert_eq!(t.row.intersect(&l.sidebar_content_clip()), t.row);
            assert!(l.sidebar.right() < l.search.x);
        }
        let pins = ChromeLayout::compute(960., 620., true)
            .drawers(0., 1., false)
            .with_tabs(2)
            .with_pin_dock(6);
        assert_ne!(
            pins.hit_test(942., pins.grips[1].y + 15.),
            HitTarget::RightGrip
        );
    }

    #[test]
    fn both_panels_animate_and_scrolled_rows_are_clickable() {
        let frame = |t| {
            ChromeLayout::compute(1280., 800., true)
                .with_dock_motion(t, t)
                .with_tabs(4)
                .with_pin_scroll(84.)
                .with_pin_dock(20)
        };
        let start = frame(0.);
        let mid = frame(0.25);
        let end = frame(1.);
        assert!(mid.sidebar.w > start.sidebar.w && mid.sidebar.w < end.sidebar.w);
        assert_eq!(mid.sidebar.w, mid.pin_dock.w);
        let home = ChromeLayout::compute(1280., 800., true)
            .with_dock_motion(1., 1.)
            .with_tabs(50)
            .with_newtab(true)
            .with_pin_dock(6);
        assert!((home.search.x + home.search.w * 0.5 - 640.).abs() < 0.1);
        assert!(home.search.x > home.sidebar.right() && home.search.right() < home.pin_dock.x);
        assert_eq!(end.pin_dock.w, DOCK_EXPANDED);
        assert_eq!(start.pin_dock.right(), end.pin_dock.right());
        assert_eq!(start.viewport, end.viewport);
        let row = &end.rail_pins[2];
        assert_eq!(
            end.hit_test(row.hit.x + 12., row.hit.y + 10.),
            HitTarget::RailPin(2)
        );
        assert_eq!(
            end.hit_test(row.edit.x + 5., row.edit.y + 5.),
            HitTarget::PinEdit(2)
        );
    }

    #[test]
    fn layout_regions_follow_espresso_geometry() {
        let l = ChromeLayout::compute(1672.0, 941.0, true).with_tabs(1);
        assert_eq!(l.toolbar, Rect::new(0.0, 0.0, 1672.0, 54.0));
        assert_eq!(l.sidebar.w, DOCK_COLLAPSED);
        assert_eq!(l.sidebar.h, 126.0);
        // Upper-left anchor, 16 px below the toolbar and from the edge.
        assert_eq!(l.sidebar.y, 54.0 + DOCK_INSET);
        assert_eq!(l.sidebar.x, DOCK_INSET);
        // New Tab is the first control in the upper-left dock.
        assert_eq!(l.new_tab.y, l.sidebar.y + 8.0);
        assert_eq!(l.new_tab.x, DOCK_INSET + 2.0);
        assert_eq!(l.new_tab.w, 48.0);
        // The pinned websites dock is anchored at the upper right.
        assert_eq!(l.pin_dock.right(), 1672.0 - DOCK_INSET);
        assert_eq!(l.pin_dock.y, l.sidebar.y);
        assert_eq!(l.viewport, Rect::new(0.0, 54.0, 1672.0, 887.0));
        assert!(l.url_field.x > l.reload.right());
        assert!(l.menu_button.right() <= l.window.w);

        let expanded = ChromeLayout::compute(1280.0, 800.0, false).with_tabs(2);
        assert_eq!(expanded.sidebar.w, DOCK_EXPANDED);
        assert_eq!(expanded.sidebar.x, DOCK_INSET);
        // Expansion overlays the page; the viewport must not reflow.
        assert_eq!(
            expanded.viewport,
            ChromeLayout::compute(1280.0, 800.0, true).viewport
        );

        // Long lists cap at 65% of the space below the toolbar and keep the
        // same upper anchor.
        let many = ChromeLayout::compute(1672.0, 941.0, true).with_tabs(60);
        let available = 941.0 - 54.0 - DOCK_INSET * 2.0;
        assert!(
            (many.sidebar.h - available * 0.65).abs() < 0.5,
            "{}",
            many.sidebar.h
        );
        assert_eq!(many.sidebar.y, l.sidebar.y);
    }

    #[test]
    fn newtab_controls_scale_and_place_at_reference_coordinates() {
        let l = ChromeLayout::compute(1672.0, 941.0, true)
            .with_tabs(1)
            .with_newtab(true)
            .with_pins(4)
            .with_overlays(false, false, 4);
        assert_eq!(l.pins.len(), 4);
        // Reference-canvas coordinates, allowing for the small scale change
        // caused by the floating dock's viewport.
        for (actual, expected) in [
            (l.search.x, 92.0),
            (l.search.y, 612.0),
            (l.search.w, 420.0),
            (l.search.h, 59.0),
            (l.pins[0].tile.x, 1131.0),
            (l.pins[0].tile.y, 511.0),
            (l.pins[0].tile.w, 96.0),
            (l.pins[1].tile.x, 1250.0),
        ] {
            assert!((actual - expected).abs() < 0.5, "{actual} vs {expected}");
        }

        // Wraps after four tiles.
        let wrapped = ChromeLayout::compute(1672.0, 941.0, true)
            .with_newtab(true)
            .with_pins(6);
        assert!(wrapped.pins[4].tile.y > wrapped.pins[0].tile.y + 100.0);
        assert!((wrapped.pins[4].tile.x - wrapped.pins[0].tile.x).abs() < 0.1);
    }

    #[test]
    fn hit_test_targets_and_overlays() {
        let l = ChromeLayout::compute(1672.0, 941.0, true)
            .with_tabs(2)
            .with_newtab(true)
            .with_pins(4)
            .with_overlays(false, false, 4);
        let first = l.tabs[0].row;
        assert_eq!(l.hit_test(first.x + 5.0, first.y + 5.0), HitTarget::Tab(0));
        assert_eq!(
            l.hit_test(l.sidebar.x + 3.0, l.sidebar.bottom() - 3.0),
            HitTarget::Sidebar
        );
        let slot = l.tabs[1].row;
        assert_eq!(l.hit_test(slot.x + 5.0, slot.y + 5.0), HitTarget::Tab(1));
        assert_eq!(
            l.hit_test(l.new_tab.x + 5.0, l.new_tab.y + 5.0),
            HitTarget::NewTab
        );
        let b = l.back;
        assert_eq!(l.hit_test(b.x + 4.0, b.y + 4.0), HitTarget::Back);
        let u = l.url_field;
        assert_eq!(l.hit_test(u.x + 4.0, u.y + 4.0), HitTarget::UrlField);
        let s = l.search;
        assert_eq!(l.hit_test(s.x + 9.0, s.y + 9.0), HitTarget::SearchField);
        let pin = l.pins[2].tile;
        assert_eq!(l.hit_test(pin.x + 5.0, pin.y + 5.0), HitTarget::Pin(2));
        assert_eq!(l.hit_test(800.0, 400.0), HitTarget::Viewport);

        let menu = l.clone().with_overlays(true, false, 4);
        assert_eq!(
            menu.hit_test(menu.menu_button.x + 3.0, menu.menu_button.y + 3.0),
            HitTarget::Menu
        );
        let mp = menu.menu_panel.as_ref().unwrap();
        let item = mp.items[0].1;
        assert_eq!(
            menu.hit_test(item.x + 5.0, item.y + 5.0),
            HitTarget::MenuItem(MenuItem::NewTab)
        );

        let custom = l.clone().with_overlays(false, true, 4);
        let cp = custom.customize_panel.as_ref().unwrap();
        assert_eq!(
            custom.hit_test(cp.close.x + 3.0, cp.close.y + 3.0),
            HitTarget::CustomizeClose
        );
        assert_eq!(
            custom.hit_test(cp.save.x + 3.0, cp.save.y + 3.0),
            HitTarget::CustomizeSave
        );
        assert_eq!(
            custom.hit_test(cp.clock_toggle.x + 3.0, cp.clock_toggle.y + 3.0),
            HitTarget::ClockToggle
        );
        let row = cp.rows[0];
        assert_eq!(
            custom.hit_test(row.remove.x + 2.0, row.remove.y + 2.0),
            HitTarget::PinRemove(0)
        );
        assert_eq!(
            custom.hit_test(row.down.x + 2.0, row.down.y + 2.0),
            HitTarget::PinDown(0)
        );
    }

    #[test]
    fn chrome_scene_has_espresso_content() {
        let layout = ChromeLayout::compute(1672.0, 941.0, true)
            .with_tabs(1)
            .with_newtab(true)
            .with_pin_dock(2);
        let view = sample_view();
        let mut scene = Scene::new(tokens::ESPRESSO);
        build_chrome_scene(&layout, &view, &mut scene);
        assert!(!scene.ui_rects.is_empty());
        assert!(!scene.ui_images.is_empty());
        assert!(scene.ui_text.iter().any(|t| t.text == "Arete"));
        assert!(scene.ui_text.iter().any(|t| t.text == "11:08"));
        assert!(
            scene
                .ui_text
                .iter()
                .any(|t| t.text == "Friday, 18 December")
        );

        assert!(scene.ui_text.iter().any(|t| t.text == "arete://newtab"));
        assert!(
            scene
                .ui_images
                .iter()
                .any(|i| i.image == Icon::Youtube.texture_id())
        );
    }

    fn sample_view() -> ChromeView {
        ChromeView {
            tabs: vec![TabView {
                title: "New Tab".into(),
                active: true,
                loading: false,
                newtab: true,
                favicon: None,
                pinned: false,
                audio: false,
            }],
            address_text: "arete://newtab".into(),
            address_focused: false,
            address_caret: false,
            address_selection: false,
            address_offset: 0.,
            search_offset: 0.,
            search_selection: false,
            suggestions: vec![],
            suggestion: None,
            shields_off: false,
            scripts_allowed: false,
            private: false,
            playing: None,
            security: Security::Internal,
            can_back: false,
            can_forward: false,
            status_text: None,
            scroll: None,
            newtab: true,
            clock: "11:08".into(),
            period: "AM".into(),
            date: "Friday, 18 December".into(),
            clock_font_size: 138.0,
            clock_width: 0.0,
            period_font_size: 32.0,
            date_font_size: 37.0,
            search_text: String::new(),
            search_focused: false,
            search_caret: false,
            pins: vec![
                PinView {
                    label: "YouTube".into(),
                    icon: PinIcon::Youtube,
                },
                PinView {
                    label: "Reddit".into(),
                    icon: PinIcon::Reddit,
                },
            ],
            star_active: false,
            menu_open: false,
            customize_open: false,
            customize_name: String::new(),
            customize_url: String::new(),
            customize_focus: None,
            customize_editing: false,
            customize_error: None,
            clock_24h: false,
            cursor: (-1.0, -1.0),
            dock_expand: 1.0,
            selection: 0.0,
            scene: 0.0,
            scenic: true,
            new_tab_scale: 1.0,
            pin_expand: 1.0,
            pin_selection: 0.0,
        }
    }
}
