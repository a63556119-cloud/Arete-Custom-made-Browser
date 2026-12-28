//! Select a supported image source before enqueuing any network requests.
use arete_dom::{Document, NodeId};

fn slot_size(sizes: &str, w: f32, h: f32) -> f32 {
    if sizes.len() > 8192 {
        return w;
    }
    for item in arete_css::selector::split_top_level(sizes, ',')
        .into_iter()
        .take(32)
    {
        let item = item.trim();
        let mut depth = 0usize;
        let mut start = 0;
        for (i, c) in item.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                _ if depth == 0 && c.is_ascii_whitespace() => start = i + 1,
                _ => {}
            }
        }
        let (media, size) = item.split_at(start);
        if arete_css::parse_media_list(media).matches_size(w, h)
            && let Some(px) = arete_css::image_slot(size, w, h)
        {
            return px;
        }
    }
    w
}

fn candidate(doc: &Document, id: NodeId, (w, h, scale): (f32, f32, f32)) -> Option<&str> {
    let list = doc
        .attr(id, "srcset")
        .filter(|s| !s.is_empty())
        .or_else(|| doc.attr(id, "data-srcset"))?;
    if list.len() > 65536 || list.contains("data:") {
        return None;
    }
    let target = slot_size(doc.attr(id, "sizes").unwrap_or(""), w, h);
    let mut best = None;
    let mut density = 0.;
    for item in list.split(',').take(128) {
        let mut parts = item.split_ascii_whitespace();
        let Some(url) = parts.next() else { continue };
        let spec = parts.next().unwrap_or("1x");
        if parts.next().is_some() {
            continue;
        }
        let d = if let Some(s) = spec.strip_suffix('w') {
            s.parse::<u32>().ok().map(|n| n as f32 / target)
        } else {
            spec.strip_suffix('x').and_then(|s| s.parse::<f32>().ok())
        };
        let Some(d) = d.filter(|n| n.is_finite() && *n > 0.) else {
            continue;
        };
        if (density < scale && d > density) || (d >= scale && d < density) {
            best = Some(url);
            density = d;
        }
    }
    best
}

pub(super) fn select(doc: &Document, id: NodeId, vp: (f32, f32, f32)) -> Option<&str> {
    if let Some(parent) = doc
        .parent(id)
        .filter(|&p| doc.element_name(p) == Some("picture"))
    {
        for &s in doc
            .children(parent)
            .iter()
            .take_while(|&&s| s != id)
            .take(64)
        {
            if doc.element_name(s) != Some("source") {
                continue;
            }
            if let Some(mime) = doc.attr(s, "type")
                && !matches!(
                    mime.trim().to_ascii_lowercase().as_str(),
                    "image/png" | "image/jpeg" | "image/webp" | "image/gif" | "image/svg+xml"
                )
            {
                continue;
            }
            if arete_css::parse_media_list(doc.attr(s, "media").unwrap_or(""))
                .matches_size(vp.0, vp.1)
                && let Some(src) = candidate(doc, s, vp)
            {
                return Some(src);
            }
        }
    }
    candidate(doc, id, vp)
        .or_else(|| doc.attr(id, "src").filter(|s| !s.trim().is_empty()))
        .or_else(|| doc.attr(id, "data-src"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picture_respects_format_breakpoint_density_and_sizes() {
        let doc = arete_html::parse(
            "<picture><source type='image/avif' srcset='unsupported'><source media='(max-width: 600px)' srcset='small 1x, retina 2x'><img sizes='50vw' srcset='mid 640w, wide 1280w' src='base'></picture>",
        );
        let id = doc.find_first_element("img").unwrap();
        for (w, d, s) in [
            (500., 1., "small"),
            (500., 1.5, "retina"),
            (1000., 1., "mid"),
            (1000., 2., "wide"),
        ] {
            assert_eq!(select(&doc, id, (w, 800., d)), Some(s));
        }
    }
}

#[cfg(test)]
#[test]
fn sizes_keep_nested_function_arguments_together() {
    let sizes = "(width <= 600px) calc(100vw - 32px), min(50vw, 720px)";
    assert_eq!(slot_size(sizes, 360., 800.), 328.);
    assert_eq!(slot_size(sizes, 1024., 800.), 512.);
    assert_eq!(slot_size(sizes, 1600., 800.), 720.);
}
