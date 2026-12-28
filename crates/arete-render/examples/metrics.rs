use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, SwashCache, Weight};

fn probe(
    name: &str,
    text: &str,
    size: f32,
    line: f32,
    family: Family,
    style: Style,
    weight: Weight,
) {
    let mut fs = FontSystem::new();
    fs.db_mut().load_font_data(
        std::fs::read("crates/arete-app/assets/espresso/fonts/BodoniModa_400Regular.ttf").unwrap(),
    );
    fs.db_mut().load_font_data(
        std::fs::read("crates/arete-app/assets/espresso/fonts/BodoniModa_400Regular_Italic.ttf")
            .unwrap(),
    );
    fs.db_mut().load_font_data(
        std::fs::read("crates/arete-app/assets/espresso/fonts/Inter_400Regular.ttf").unwrap(),
    );
    let mut swash = SwashCache::new();
    let mut b = Buffer::new_empty(Metrics::new(size, line));
    b.set_size(Some(10000.0), None);
    let attrs = Attrs::new().family(family).style(style).weight(weight);
    b.set_text(text, &attrs, Shaping::Advanced, None);
    b.shape_until_scroll(&mut fs, false);
    for run in b.layout_runs() {
        let mut minx = f32::INFINITY;
        let mut miny = f32::INFINITY;
        let mut maxx = f32::NEG_INFINITY;
        let mut maxy = f32::NEG_INFINITY;
        for g in run.glyphs.iter() {
            let pg = g.physical((0.0, run.line_y), 1.0);
            if let Some(img) = swash.get_image(&mut fs, pg.cache_key).as_ref() {
                let p = img.placement;
                if p.width == 0 || p.height == 0 {
                    continue;
                }
                minx = minx.min(pg.x as f32 + p.left as f32);
                maxx = maxx.max(pg.x as f32 + p.left as f32 + p.width as f32);
                miny = miny.min(pg.y as f32 - p.top as f32);
                maxy = maxy.max(pg.y as f32 - p.top as f32 + p.height as f32);
            }
        }
        println!(
            "{name}: size={size} line={line} -> line_top={} line_y={} line_w={} ink x={minx:.1}..{maxx:.1} (w={:.1}) y={miny:.1}..{maxy:.1} (h={:.1})",
            run.line_top,
            run.line_y,
            run.line_w,
            maxx - minx,
            maxy - miny
        );
    }
}
fn main() {
    probe(
        "clock",
        "11:08",
        138.0,
        138.0 * 1.02,
        Family::Name("Bodoni Moda"),
        Style::Normal,
        Weight::NORMAL,
    );
    probe(
        "period_guess",
        "AM",
        32.0,
        32.0 * 1.0,
        Family::Name("Bodoni Moda"),
        Style::Normal,
        Weight::NORMAL,
    );
    probe(
        "period_33",
        "AM",
        33.0,
        33.0 * 1.0,
        Family::Name("Bodoni Moda"),
        Style::Normal,
        Weight::NORMAL,
    );
    probe(
        "date",
        "Friday, 18 December",
        37.0,
        37.0 * 1.2,
        Family::Name("Bodoni Moda"),
        Style::Italic,
        Weight::NORMAL,
    );
    probe(
        "title42",
        "Pinned sites",
        42.0,
        42.0 * 1.35,
        Family::Name("Bodoni Moda"),
        Style::Italic,
        Weight::NORMAL,
    );
    probe(
        "title42_1",
        "Pinned sites",
        42.0,
        42.0,
        Family::Name("Bodoni Moda"),
        Style::Italic,
        Weight::NORMAL,
    );
    probe(
        "searchph",
        "Search or enter a URL",
        18.0,
        18.0 * 1.35,
        Family::Name("Inter"),
        Style::Normal,
        Weight::NORMAL,
    );
    probe(
        "searchph24",
        "Search or enter a URL",
        18.0,
        24.0,
        Family::Name("Inter"),
        Style::Normal,
        Weight::NORMAL,
    );
    probe(
        "label",
        "YouTube",
        15.0,
        15.0 * 1.35,
        Family::Name("Inter"),
        Style::Normal,
        Weight::NORMAL,
    );
    probe(
        "customize",
        "Customize",
        15.5,
        15.5 * 1.35,
        Family::Name("Inter"),
        Style::Normal,
        Weight::NORMAL,
    );
    probe(
        "arete27",
        "Arete",
        27.0,
        27.0 * 1.35,
        Family::Name("Bodoni Moda"),
        Style::Normal,
        Weight::NORMAL,
    );
    probe(
        "arrow",
        "→",
        26.0,
        26.0 * 1.35,
        Family::Name("Inter"),
        Style::Normal,
        Weight::NORMAL,
    );
    probe(
        "addr",
        "arete://newtab",
        15.0,
        15.0 * 1.35,
        Family::Name("Inter"),
        Style::Normal,
        Weight::NORMAL,
    );
    probe(
        "pinsadd",
        "+",
        24.0,
        24.0 * 1.35,
        Family::Name("Inter"),
        Style::Normal,
        Weight::NORMAL,
    );
}
