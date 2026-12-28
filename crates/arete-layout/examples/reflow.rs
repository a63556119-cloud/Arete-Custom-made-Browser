//! Inspect the boxes produced by the real engine without a window or GPU.
use arete_css::{collect_style_sheets, compute_for_viewport};
use arete_layout::{Viewport, layout_document};
use arete_types::{Color, Rect};
use cosmic_text::FontSystem;

const HTML: &str = include_str!("reflow.html");
const IDS: [&str; 12] = [
    "forest", "clay", "iris", "outer", "center", "offset", "mid", "avatar", "badge", "player",
    "preview", "thumb",
];

fn measure(width: f32, fonts: &mut FontSystem) -> [(Rect, Color); 12] {
    let doc = arete_html::parse(HTML);
    let sheets = collect_style_sheets(&doc);
    let viewport = Viewport {
        width,
        height: 480.0,
    };
    let styles = compute_for_viewport(&doc, &sheets, width, viewport.height);
    let layout = layout_document(&doc, &styles, viewport, fonts);
    IDS.map(|id| {
        let owner = doc.get_element_by_id(id).expect("fixture section");
        let item = layout
            .boxes
            .iter()
            .find(|b| b.owner == owner && b.background.a > 0)
            .expect("missing painted section");
        (item.rect, item.background)
    })
}

fn main() {
    let mut fonts = FontSystem::new();
    let csv = std::env::args().any(|arg| arg == "--csv");
    for width in [360, 420, 421, 540, 587, 588, 840, 1024, 1280, 1366, 1920] {
        if csv {
            for (id, (r, _)) in IDS.into_iter().zip(measure(width as f32, &mut fonts)) {
                println!("{width},{id},{},{},{},{}", r.x, r.y, r.w, r.h);
            }
            continue;
        }
        println!("Viewport {width}px");
        for (id, (r, color)) in IDS.into_iter().zip(measure(width as f32, &mut fonts)) {
            println!(
                "  {id:6}  #{:02x}{:02x}{:02x}  x={:3.0} y={:3.0}  {:3.0} x {:2.0}",
                color.r, color.g, color.b, r.x, r.y, r.w, r.h
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reflows_and_restores_geometry() {
        let mut fonts = FontSystem::new();
        for (width, columns, w, h) in [
            (840, 3, 180, 96),
            (540, 2, 180, 96),
            (360, 1, 336, 64),
            (840, 3, 180, 96),
        ] {
            for (i, (r, _)) in measure(width as f32, &mut fonts).iter().take(3).enumerate() {
                let x = 12 + i % columns * (w + 12);
                let y = 12 + i / columns * (h + 12);
                assert_eq!(
                    [r.x, r.y, r.w, r.h],
                    [x as f32, y as f32, w as f32, h as f32],
                    "viewport {width}, element {i}"
                );
            }
        }
    }
}
