//! The same rectangles drive both drawing and input. The top and bottom bars
//! stay reachable when DPI scaling leaves only a few rows of usable height.
use super::*;
use MenuItem::*;
const PANEL: Color = Color::rgb(30, 31, 34);
const CARD: Color = Color::rgb(41, 43, 47);
const EDGE: Color = Color::rgb(62, 65, 70);
const INK: Color = Color::rgb(240, 242, 245);
const SOFT: Color = Color::rgb(173, 183, 196);
const ACCENT: Color = Color::rgb(164, 211, 255);

pub(super) fn arrange(
    layout: &mut ChromeLayout,
    entries: &[MenuItem],
    offset: usize,
    zoom: f32,
    private: bool,
) {
    let Some(m) = layout.menu_panel.as_mut() else {
        return;
    };
    let w = 340f32.min(layout.window.w - 12.);
    let top = layout.toolbar.bottom() + 3.;
    let height = (layout.window.h - top - 7.).max(150.);
    let row = if height < 580. { 30. } else { 34. };
    let mut list = Vec::new();
    for &item in entries {
        if matches!(item, NewTab | NewWindow | Private | About | Settings | Exit) {
            continue;
        }
        if item == History {
            list.push(Profile)
        }
        if item == Find {
            list.push(ZoomReset);
        }
        list.push(item)
    }
    let capacity = ((height - 123.) / row).floor().max(1.) as usize;
    m.limit = list.len().saturating_sub(capacity);
    m.offset = offset.min(m.limit);
    m.private = private;
    m.zoom = zoom;
    m.grouped = true;
    let h = 123. + row * capacity.min(list.len()) as f32;
    let p = Rect::new(layout.window.w - w - 8., top, w, h);
    m.panel = p;
    m.items.clear();
    let tile = (w - 32.) / 3.;
    for (n, item) in [NewTab, NewWindow, Private].iter().enumerate() {
        m.items.push((
            *item,
            Rect::new(p.x + 10. + n as f32 * (tile + 6.), p.y + 10., tile, 52.),
        ));
    }
    for (n, &item) in list.iter().skip(m.offset).take(capacity).enumerate() {
        let y = p.y + 71. + row * n as f32;
        if item == ZoomReset {
            let x = p.right() - 181.;
            for (a, l, b) in [
                (ZoomOut, 0., 35.),
                (ZoomReset, 35., 95.),
                (ZoomIn, 95., 130.),
                (Fullscreen, 130., 165.),
            ] {
                m.items.push((a, Rect::new(x + l, y, b - l, row)));
            }
        } else {
            m.items.push((item, Rect::new(p.x + 11., y, w - 22., row)));
        }
    }
    let span = (p.w - 20.) / 3.;
    for (n, item) in [Exit, Settings, About].iter().enumerate() {
        m.items.push((
            *item,
            Rect::new(p.x + 10. + span * n as f32, p.bottom() - 41., span, 32.),
        ));
    }
}
fn label(scene: &mut Scene, s: &str, r: Rect, size: f32, c: Color, align: TextAlign, bold: bool) {
    text(
        scene,
        TextPrimitive::new(s, r.x, r.y + (r.h - size * 1.35) * 0.5, size, c)
            .inter()
            .weight(if bold { 650 } else { 400 })
            .max_width(r.w)
            .align(align)
            .clip(r),
    )
}
pub(super) fn paint(m: &MenuLayout, view: &ChromeView, hover: HitTarget, scene: &mut Scene) {
    let p = m.panel;
    rect(scene, p.translate(0., 3.), Color::rgba(0, 0, 0, 80), 18.);
    bordered(scene, p, PANEL, EDGE, 17.);
    let middle = Rect::new(p.x + 9., p.y + 70., p.w - 18., p.h - 121.);
    rect(scene, middle, CARD, 12.);
    if m.limit > 0 {
        let track = middle.h - 12.;
        let thumb = (track * track / (track + m.limit as f32 * 34.)).max(14.);
        rect(
            scene,
            Rect::new(
                p.right() - 7.,
                middle.y + 6. + (track - thumb) * m.offset as f32 / m.limit as f32,
                3.,
                thumb,
            ),
            SOFT,
            1.5,
        );
    }
    for &(item, r) in &m.items {
        let hot = hover == HitTarget::MenuItem(item);
        let accent = if hot { INK } else { ACCENT };
        if matches!(item, NewTab | NewWindow | Private) {
            bordered(
                scene,
                r,
                if hot { Color::rgb(48, 68, 88) } else { PANEL },
                Color::rgb(69, 118, 157),
                11.,
            );
            let (mark, name) = match item {
                NewTab => ("+", "New tab"),
                NewWindow => ("□", "New window"),
                _ => ("◉", "Private"),
            };
            label(
                scene,
                mark,
                Rect::new(r.x, r.y + 2., r.w, 24.),
                18.,
                accent,
                TextAlign::Center,
                true,
            );
            label(
                scene,
                name,
                Rect::new(r.x, r.y + 25., r.w, 21.),
                12.,
                accent,
                TextAlign::Center,
                false,
            );
            continue;
        }
        if item == ZoomOut {
            rect(
                scene,
                Rect::new(middle.x, r.y, middle.w, r.h),
                Color::rgb(34, 36, 40),
                6.,
            );
            label(
                scene,
                "Zoom",
                Rect::new(p.x + 26., r.y, r.x - p.x - 28., r.h),
                13.,
                INK,
                TextAlign::Left,
                false,
            );
        }
        if hot {
            rect(scene, r.inset(2., 1.), Color::rgb(58, 66, 76), 8.)
        }
        if item == Fullscreen {
            let x = r.x + r.w / 2. - 7.;
            let y = r.y + r.h / 2. - 6.;
            for (dx, dy) in [(0., 0.), (14., 0.), (0., 12.), (14., 12.)] {
                rect(
                    scene,
                    Rect::new(x + dx - if dx > 0. { 4. } else { 0. }, y + dy, 5.5, 1.5),
                    accent,
                    0.5,
                );
                rect(
                    scene,
                    Rect::new(x + dx, y + dy - if dy > 0. { 4. } else { 0. }, 1.5, 5.5),
                    accent,
                    0.5,
                );
            }
            continue;
        }
        if matches!(item, Exit | Settings | About | ZoomOut | ZoomReset | ZoomIn) {
            let pct = format!("{:.0}%", m.zoom * 100.);
            let name = if item == ZoomReset {
                pct.as_str()
            } else if item == About {
                "About"
            } else {
                item.label()
            };
            label(
                scene,
                name,
                r,
                if matches!(item, ZoomIn | ZoomOut | Fullscreen) {
                    18.
                } else {
                    13.
                },
                if item == Settings { ACCENT } else { INK },
                TextAlign::Center,
                item == Settings,
            );
            continue;
        }
        let (glyph, hint) = match item {
            Compatibility => ("↗", ""),
            Profile => ("●", if m.private { "Private" } else { "Local" }),
            History => ("◷", "Ctrl+H"),
            Bookmarks => ("☆", "Ctrl+Shift+O"),
            Downloads => ("↓", "Ctrl+J"),
            Extensions => ("◇", "›"),
            Privacy => ("◈", "Ctrl+Shift+Del"),
            Passwords => ("••", "›"),
            Reopen => ("↶", "Ctrl+Shift+T"),
            Reload => ("↻", "Ctrl+R"),
            Find => ("⌕", "Ctrl+F"),
            Save => ("↓", "Ctrl+S"),
            SimpleView => ("≡", "F9"),
            Sidebar => ("▥", "Ctrl+B"),
            Customize => ("✧", "›"),
            Script => ("JS", ""),
            Shields => ("◈", ""),
            _ => ("·", ""),
        };
        let name = match item {
            Script if view.scripts_allowed => "Block site JavaScript",
            Shields if view.shields_off => "Enable Shields for site",
            SimpleView => "Simple view",
            Profile if m.private => "Private window",
            _ => item.label(),
        };
        let symbol = match item {
            Find => Some(Icon::Search),
            Bookmarks => Some(Icon::Star),
            Reload => Some(Icon::Reload),
            Sidebar => Some(Icon::Panel),
            Customize => Some(Icon::Sliders),
            _ => None,
        };
        if let Some(symbol) = symbol {
            icon(
                scene,
                symbol,
                Rect::new(r.x + 10., r.y + (r.h - 16.) / 2., 16., 16.),
                0.95,
                Some(r),
            );
        } else {
            label(
                scene,
                glyph,
                Rect::new(r.x + 5., r.y, 26., r.h),
                14.,
                ACCENT,
                TextAlign::Center,
                false,
            );
        }
        let hint_w = if hint.len() > 4 {
            97.
        } else if hint.is_empty() {
            0.
        } else {
            44.
        };
        label(
            scene,
            name,
            Rect::new(r.x + 41., r.y, r.w - 55. - hint_w, r.h),
            13.,
            INK,
            TextAlign::Left,
            item == Profile,
        );
        if !hint.is_empty() {
            label(
                scene,
                hint,
                Rect::new(r.right() - hint_w - 13., r.y, hint_w, r.h),
                12.,
                if item == Profile { ACCENT } else { SOFT },
                TextAlign::Right,
                false,
            )
        }
    }
}

#[test]
fn controls_are_reachable_at_both_scroll_extremes() {
    for height in [248., 330., 480., 768., 980.] {
        let mut all = Vec::new();
        for offset in 0..20 {
            let mut layout =
                ChromeLayout::compute(800., height, true).with_overlays(true, false, 0);
            layout.grouped_menu(&MenuItem::ALL, offset, 1., false);
            let menu = layout.menu_panel.as_ref().unwrap();
            assert!(menu.panel.bottom() <= height);
            for &(item, r) in &menu.items {
                assert_eq!(
                    layout.hit_test(r.x + r.w / 2., r.y + r.h / 2.),
                    HitTarget::MenuItem(item)
                );
                all.push(item)
            }
            if offset >= menu.limit {
                break;
            }
        }
        for item in MenuItem::ALL.into_iter().chain([
            NewWindow, Profile, Exit, ZoomIn, ZoomOut, ZoomReset, Fullscreen,
        ]) {
            assert!(all.contains(&item), "{item:?}");
        }
    }
}
