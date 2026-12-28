//! Measure layout of saved HTML using embedded styles, without running scripts or network requests.
use arete_css::{collect_style_sheets, compute_for_viewport};
use arete_layout::{Viewport, layout_document};
use cosmic_text::FontSystem;
fn main() {
    let mut fonts = FontSystem::new();
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).expect("read HTML file");
        let doc = arete_html::parse(&String::from_utf8_lossy(&bytes));
        let sheets = collect_style_sheets(&doc);
        for width in [960., 1366., 1920.] {
            let styles = compute_for_viewport(&doc, &sheets, width, 768.);
            let layout = layout_document(
                &doc,
                &styles,
                Viewport {
                    width,
                    height: 768.,
                },
                &mut fonts,
            );
            let furthest = layout
                .boxes
                .iter()
                .filter(|b| b.owner != doc.root())
                .max_by(|a, b| a.rect.right().total_cmp(&b.rect.right()));
            let right = furthest.map_or(0., |b| b.rect.right());
            let tag = furthest
                .and_then(|b| doc.element_name(b.owner))
                .unwrap_or("-");
            println!(
                "{path} width={width} overflow={} tag={tag} text_runs={} links={}",
                (right - width).max(0.),
                layout.text_runs.len(),
                layout.links.len()
            );
        }
    }
}
