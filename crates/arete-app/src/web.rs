//! Replaced elements, web content interaction and form serialization.
use std::collections::HashMap;
use std::sync::Arc;

use arete_css::{BackgroundSize, ComputedStyles, Display, ObjectFit, Stylesheet};
use arete_dom::{Document, NodeId};
use arete_network::{FetchResponse, Url};
use arete_render::{ImageLayer, RectPrimitive, Scene};
use arete_types::{Color, Dim, Rect};

use crate::browser::{Tab, percent_encode, resolve_href};
use crate::{DecodedImage, pages, script};

#[derive(Default)]
pub struct Web {
    pub response: Option<Arc<FetchResponse>>,
    pub html: bool,
    pub simple: bool,
    pub extensions: Vec<Stylesheet>,
    pub focus: Option<NodeId>,
    pub selected: bool,
    pub dirty: bool,
    pub fragment: Option<String>,
    pub images: HashMap<AssetId, Texture>,
    responsive: HashMap<NodeId, (String, u64)>,
    last_screen: Option<(f32, f32, f32)>,
    image_layout: HashMap<NodeId, (ObjectFit, bool)>,
    backgrounds: HashMap<NodeId, Background>,
    background_urls: HashMap<String, AssetId>,
    pub pending_images: Vec<(AssetId, ImageSource)>,
    pub script: Option<script::Handle>,
    pub created: HashMap<usize, NodeId>,
    pub mutations: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum AssetId {
    Node(NodeId),
    Background(usize),
    Candidate(NodeId, u64),
}

struct Background {
    image: AssetId,
    position: [Dim; 2],
    size: BackgroundSize,
}

impl Background {
    fn destination(&self, area: Rect, texture: Texture) -> Rect {
        let w = texture.width as f32;
        let h = texture.height as f32;
        let scale = match self.size {
            BackgroundSize::Auto => 1.,
            BackgroundSize::Cover => (area.w / w).max(area.h / h),
            BackgroundSize::Contain => (area.w / w).min(area.h / h),
            BackgroundSize::Width(d) => d.resolve(area.w) / w,
        };
        Rect::new(
            area.x + self.position[0].resolve(area.w - w * scale),
            area.y + self.position[1].resolve(area.h - h * scale),
            w * scale,
            h * scale,
        )
    }
}

#[derive(Clone, Copy)]
pub struct Texture {
    pub id: u64,
    pub width: u32,
    pub height: u32,
}

impl Texture {
    fn fit(self, rect: Rect, fit: ObjectFit) -> Rect {
        let (w, h) = (self.width as f32, self.height as f32);
        let (sx, sy) = (rect.w / w, rect.h / h);
        let scale = match fit {
            ObjectFit::Fill => return rect,
            ObjectFit::Contain => sx.min(sy),
            ObjectFit::Cover => sx.max(sy),
            ObjectFit::None => 1.,
            ObjectFit::ScaleDown => sx.min(sy).min(1.),
        };
        let (w, h) = (w * scale, h * scale);
        Rect::new(rect.x + (rect.w - w) / 2., rect.y + (rect.h - h) / 2., w, h)
    }
}

pub enum ImageSource {
    Media(String),
    Url(String),
    Document(Arc<FetchResponse>),
    Svg(String),
}

impl Web {
    pub fn prepare_backgrounds(
        &mut self,
        base: &str,
        styles: &ComputedStyles,
        layout: &arete_layout::PageLayout,
    ) {
        self.backgrounds.clear();
        if !self.html {
            return;
        }
        for b in &layout.boxes {
            let Some(s) = styles.get(b.owner) else {
                continue;
            };
            let Some(src) = s.background_image.as_deref() else {
                continue;
            };
            let url = resolve_href(base, src);
            let image = if let Some(&id) = self.background_urls.get(&url) {
                id
            } else if self.background_urls.len() < 16
                && (pages::is_http_url(&url) || url.starts_with("data:image/"))
            {
                let id = AssetId::Background(self.background_urls.len());
                self.background_urls.insert(url.clone(), id);
                self.pending_images.push((id, ImageSource::Url(url)));
                id
            } else {
                continue;
            };
            self.backgrounds.insert(
                b.owner,
                Background {
                    image,
                    position: s.background_position,
                    size: s.background_size,
                },
            );
        }
    }

    pub fn images_to_load(
        &mut self,
        doc: &Document,
        url: &str,
        screen: (f32, f32, f32),
    ) -> Vec<(AssetId, ImageSource)> {
        self.last_screen = Some(screen);
        let Some(response) = &self.response else {
            return vec![];
        };
        let mut images = vec![];
        let mut icon = None;
        let mut svg_bytes = 0;
        for id in doc.descendants(doc.root()) {
            match doc.element_name(id) {
                Some("link")
                    if doc.attr(id, "rel").is_some_and(|r| {
                        r.split_ascii_whitespace()
                            .any(|s| s.eq_ignore_ascii_case("icon"))
                    }) =>
                {
                    if let Some(src) = doc.attr(id, "href") {
                        icon = Some(resolve_href(url, src));
                    }
                }
                Some("img") if images.len() < 48 => {
                    if !self.html {
                        images.push((AssetId::Node(id), ImageSource::Document(response.clone())));
                        continue;
                    }
                    if let Some(src) = crate::responsive_images::select(doc, id, screen)
                        .filter(|s| !s.is_empty() && s.len() < 2_000_000)
                    {
                        let address = resolve_href(url, src);
                        let key = if doc.attr(id, "srcset").is_some()
                            || doc.attr(id, "data-srcset").is_some()
                            || doc.parent(id).and_then(|parent| doc.element_name(parent))
                                == Some("picture")
                        {
                            self.responsive.insert(id, (address.clone(), 0));
                            AssetId::Candidate(id, 0)
                        } else {
                            AssetId::Node(id)
                        };
                        images.push((key, ImageSource::Url(address)));
                    }
                }
                Some("svg") if images.len() < 48 && svg_bytes < 512 * 1024 => {
                    let mut svg = String::new();
                    serialize_svg(doc, id, &mut svg);
                    svg_bytes += svg.len();
                    images.push((AssetId::Node(id), ImageSource::Svg(svg)));
                }
                _ => {}
            }
        }
        if self.html {
            images.insert(
                0,
                (
                    AssetId::Node(doc.root()),
                    ImageSource::Url(icon.unwrap_or_else(|| resolve_href(url, "/favicon.ico"))),
                ),
            );
        }
        images
    }

    // Keep the previous texture visible until its replacement is decoded.
    // A late worker response may never overwrite a newer candidate.
    pub fn current_asset(&self, id: AssetId) -> Option<AssetId> {
        match id {
            AssetId::Candidate(node, generation) => self
                .responsive
                .get(&node)
                .filter(|(_, live)| *live == generation)
                .map(|_| AssetId::Node(node)),
            _ => Some(id),
        }
    }
    pub fn reselect(&mut self, doc: &Document, base: &str, screen: (f32, f32, f32)) {
        if self.last_screen == Some(screen) {
            return;
        }
        self.last_screen = Some(screen);
        for (&id, (previous, generation)) in &mut self.responsive {
            let Some(src) = crate::responsive_images::select(doc, id, screen)
                .filter(|s| !s.is_empty() && s.len() < 2_000_000)
            else {
                continue;
            };
            let next = resolve_href(base, src);
            if *previous == next {
                continue;
            }
            *previous = next.clone();
            *generation += 1;
            self.pending_images
                .push((AssetId::Candidate(id, *generation), ImageSource::Url(next)));
        }
    }

    pub fn needs_intrinsic_size(&self, id: NodeId) -> bool {
        self.image_layout.get(&id).is_some_and(|&(_, auto)| auto)
    }

    pub fn apply_styles(&mut self, doc: &Document, styles: &mut ComputedStyles, width: f32) {
        self.image_layout.clear();
        if self.response.is_none() {
            return;
        }
        for node in doc.descendants(doc.root()) {
            let tag = doc.element_name(node).unwrap_or_default();
            if tag == "noscript"
                && self.script.is_none()
                && let Some(s) = &mut styles.map[node.0]
            {
                s.display = Display::Block;
            }
            if !matches!(
                tag,
                "input" | "button" | "textarea" | "select" | "img" | "svg" | "audio" | "video"
            ) {
                continue;
            }
            let Some(style) = &mut styles.map[node.0] else {
                continue;
            };
            if style.display == Display::None {
                continue;
            }
            if style.display == Display::Inline || tag != "button" {
                style.display = Display::Block;
            }
            if matches!(tag, "img" | "svg") {
                let dimension = |name| {
                    doc.attr(node, name)
                        .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
                        .filter(|f| f.is_finite() && *f > 0.0)
                        .map(|f| f.min(8192.0))
                };
                if style.width.is_none()
                    && let Some(n) = doc
                        .attr(node, "width")
                        .and_then(|s| s.trim().strip_suffix('%'))
                        .and_then(|s| s.parse::<f32>().ok())
                        .filter(|n| n.is_finite() && *n >= 0.)
                {
                    style.width = Some(Dim::Percent(n));
                }
                let natural = self.images.get(&AssetId::Node(node));
                let (attr_w, attr_h) = (dimension("width"), dimension("height"));
                let ratio = style
                    .aspect_ratio
                    .or_else(|| attr_w.zip(attr_h).map(|(w, h)| w / h))
                    .or_else(|| natural.map(|i| i.width as f32 / i.height as f32));
                let h = style.height.and_then(Dim::px).or(attr_h);
                let needs_size = style.width.is_none() && attr_w.is_none()
                    || (style.height.and_then(Dim::px).is_none() && ratio.is_none());
                self.image_layout
                    .insert(node, (style.object_fit, needs_size));
                if style.width.is_none() {
                    let w = attr_w
                        .or_else(|| h.zip(ratio).map(|(v, r)| v * r))
                        .or_else(|| natural.map(|i| i.width as f32))
                        .or(h)
                        .unwrap_or(0.);
                    style.width = Some(Dim::Px(w.min(width)));
                    // Fit intrinsic images inside the actual parent, including narrow columns.
                    if style.max_width.is_none() {
                        style.max_width = Some(Dim::Percent(100.));
                    }
                }
                // Percent, grid and flex widths resolve during layout. Use the
                // actual content width for auto heights instead of the viewport.
                if style.height.and_then(Dim::px).is_none() {
                    if let Some(ratio) = ratio {
                        style.aspect_ratio = Some(ratio);
                    } else if style.height.is_none() {
                        style.height = h.map(Dim::Px);
                    }
                }
            } else if matches!(tag, "audio" | "video") {
                // Preserve the page's player geometry. HTML attributes and
                // intrinsic dimensions only supply missing CSS values.
                let dimension = |key| {
                    doc.attr(node, key)
                        .and_then(|raw| raw.trim().parse::<f32>().ok())
                        .filter(|x| x.is_finite() && *x > 0. && *x <= 16384.)
                };
                let attr_w = dimension("width");
                let attr_h = dimension("height");
                let fallback = if tag == "video" { 300. } else { 220. };
                style
                    .width
                    .get_or_insert(Dim::Px(attr_w.unwrap_or(fallback)));
                if tag == "video" && style.height.is_none() && style.aspect_ratio.is_none() {
                    if let Some(height) = attr_h
                        && attr_w.is_none()
                    {
                        style.height = Some(Dim::Px(height));
                    } else {
                        style.aspect_ratio = Some(attr_w.zip(attr_h).map_or(2., |(w, h)| w / h));
                    }
                }
                style.background_color = Color::rgb(73, 50, 36);
                style.color = Color::rgb(251, 235, 211);
            }
            for parent in doc.ancestors(node) {
                let Some(s) = &mut styles.map[parent.0] else {
                    break;
                };
                if s.display != Display::Inline {
                    break;
                }
                s.display = Display::Block;
            }
        }
    }
}

fn serialize_svg(doc: &Document, node: NodeId, out: &mut String) {
    use std::fmt::Write;
    if out.len() > 512 * 1024 {
        return;
    }
    let Some(element) = doc.element(node) else {
        return;
    };
    let tag = element.name.as_str();
    if !matches!(
        tag,
        "svg"
            | "path"
            | "circle"
            | "ellipse"
            | "polygon"
            | "polyline"
            | "line"
            | "g"
            | "rect"
            | "defs"
            | "use"
            | "symbol"
    ) {
        return;
    }
    let _ = write!(out, "<{tag}");
    if tag == "svg" {
        out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
    }
    for (name, val) in &element.attrs {
        if name.starts_with("xmlns") || !name.bytes().all(|c| c.is_ascii_alphabetic() || c == b'-')
        {
            continue;
        }
        let key = if name == "viewbox" { "viewBox" } else { name };
        let _ = write!(out, " {key}=\"{}\"", pages::escape_html(val));
    }
    out.push('>');
    for &child in doc.children(node) {
        serialize_svg(doc, child, out);
    }
    let _ = write!(out, "</{tag}>");
}

pub fn decode_image(bytes: &[u8], icon: bool) -> Option<DecodedImage> {
    use resvg::{tiny_skia, usvg};
    let max = if icon { 48 } else { 2048 };
    if let Ok(mut reader) =
        image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()
        && reader.format().is_some()
    {
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(48 * 1024 * 1024);
        reader.limits(limits);
        let mut img = reader.decode().ok()?;
        if img.width().max(img.height()) > max {
            img = img.thumbnail(max, max);
        }
        return Some(DecodedImage {
            width: img.width(),
            height: img.height(),
            rgba: img.into_rgba8().into_raw(),
        });
    }
    if bytes.len() > 1024 * 1024 {
        return None;
    }
    let source = std::str::from_utf8(bytes).ok()?;
    if !source.contains("<svg") || source.contains("<!DOCTYPE") || source.contains("<filter") {
        return None;
    }
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let tree = usvg::Tree::from_str(source, &usvg::Options::default(), &resolvers).ok()?;
    let size = tree.size();
    let scale = (max as f32 / size.width().max(size.height())).min(1.0);
    let width = (size.width() * scale).round().clamp(1., max as f32) as u32;
    let height = (size.height() * scale).round().clamp(1., max as f32) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let rgba = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    Some(DecodedImage {
        width,
        height,
        rgba,
    })
}

impl Tab {
    pub fn paint_content(&self, scene: &mut Scene, vp: Rect) {
        let Some(layout) = &self.layout else { return };
        for b in &layout.boxes {
            if b.owner == self.doc.root() {
                continue;
            }
            let rect = b.rect.translate(vp.x - self.scroll_x, vp.y - self.scroll_y);
            if rect.intersect(&vp).is_empty() {
                continue;
            }
            if let Some(bg) = self.web.backgrounds.get(&b.owner)
                && let Some(&tex) = self.web.images.get(&bg.image)
            {
                scene.page_images.push(ImageLayer {
                    image: tex.id,
                    rect: bg.destination(rect, tex),
                    uv: [0., 0., 1., 1.],
                    clip: Some(rect.intersect(&vp)),
                    opacity: 1.,
                });
            }
            if let Some(tex) = self.web.images.get(&AssetId::Node(b.owner)) {
                // Replaced content paints inside padding and borders. Use
                // resolved values from layout, including percentage padding.
                let edge = b.border_widths;
                let pad = b.padding;
                let rect = Rect::new(
                    rect.x + edge.left + pad.left,
                    rect.y + edge.top + pad.top,
                    (rect.w - edge.horizontal() - pad.horizontal()).max(0.),
                    (rect.h - edge.vertical() - pad.vertical()).max(0.),
                );
                if rect.intersect(&vp).is_empty() {
                    continue;
                }
                let fit = self
                    .web
                    .image_layout
                    .get(&b.owner)
                    .map_or(ObjectFit::Fill, |&(fit, _)| fit);
                scene.page_images.push(ImageLayer {
                    image: tex.id,
                    rect: tex.fit(rect, fit),
                    uv: [0., 0., 1., 1.],
                    clip: Some(rect.intersect(&vp)),
                    opacity: 1.0,
                });
            }
            if self.web.focus == Some(b.owner) {
                scene.page_rects.push(RectPrimitive {
                    rect,
                    color: Color::rgb(171, 106, 49),
                    stroke: 2.,
                    radius: 5.,
                    clip: Some(vp),
                });
            }
        }
    }

    pub fn control_at(&self, x: f32, y: f32, vp: Rect) -> Option<NodeId> {
        self.layout
            .as_ref()?
            .boxes
            .iter()
            .rev()
            .find(|b| {
                b.rect
                    .contains(x - vp.x + self.scroll_x, y - vp.y + self.scroll_y)
                    && (matches!(
                        self.doc.element_name(b.owner),
                        Some("input" | "textarea" | "button" | "select" | "video" | "audio")
                    ) || (self.web.script.is_some()
                        && (self.doc.attr(b.owner, "onclick").is_some()
                            || self.doc.attr(b.owner, "id").is_some())))
            })
            .map(|b| b.owner)
    }

    pub fn input_value(&self, id: NodeId) -> String {
        if self.doc.element_name(id) == Some("textarea") {
            self.doc.text_content(id)
        } else {
            self.doc.attr(id, "value").unwrap_or_default().to_owned()
        }
    }

    pub fn set_value(&mut self, id: NodeId, value: &str) {
        if self.doc.element_name(id) == Some("textarea") {
            self.doc.set_text_content(id, value)
        } else {
            self.doc.set_attr(id, "value", value);
        }
        self.web.selected = false;
        self.web.dirty = true;
        self.invalidate_layout();
        self.event(id, "input");
    }

    pub fn event(&self, id: NodeId, kind: &str) {
        if let Some(js) = &self.web.script {
            let target = self
                .web
                .created
                .iter()
                .find_map(|(key, &node)| (node == id).then_some(NodeId(*key)))
                .unwrap_or(id);
            js.event(
                target,
                kind,
                &self.input_value(id),
                self.doc.attr(id, "checked").is_some(),
            );
        }
    }

    pub fn focus_next(&mut self, back: bool, width: f32, height: f32) {
        let Some(page) = &self.layout else {
            return;
        };
        let nodes = page
            .boxes
            .iter()
            .filter(|b| {
                matches!(
                    self.doc.element_name(b.owner),
                    Some("input" | "textarea" | "button" | "select")
                ) && self.doc.attr(b.owner, "disabled").is_none()
                    && !b.rect.is_empty()
            })
            .collect::<Vec<_>>();
        let n = nodes.len();
        if n == 0 {
            return;
        }
        let i = nodes
            .iter()
            .position(|b| Some(b.owner) == self.web.focus)
            .map_or(if back { n - 1 } else { 0 }, |i| {
                if back { (i + n - 1) % n } else { (i + 1) % n }
            });
        let b = nodes[i];
        self.web.focus = Some(b.owner);
        self.web.selected = true;
        if b.rect.y < self.scroll_y || b.rect.bottom() > self.scroll_y + height {
            self.scroll_y = (b.rect.y - 50.).clamp(0., (self.content_height - height).max(0.));
        }
        self.reveal_x(b.rect, width);
    }

    pub fn form_data(&self, id: NodeId) -> Result<(String, Option<String>), &'static str> {
        let doc = &self.doc;
        let form = doc
            .ancestors(id)
            .into_iter()
            .find(|&n| doc.element_name(n) == Some("form"))
            .ok_or("This control needs a script")?;
        let page = Url::parse(&self.url).map_err(|_| "Invalid address")?;
        let mut url = page
            .join(doc.attr(form, "action").unwrap_or(""))
            .map_err(|_| "Invalid form action")?;
        let post = doc
            .attr(form, "method")
            .is_some_and(|s| s.eq_ignore_ascii_case("post"));
        if !matches!(url.scheme(), "http" | "https")
            || (page.scheme() == "https" && url.scheme() != "https")
            || (post && page.origin() != url.origin())
        {
            return Err("Blocked unsafe form destination");
        }
        let mut pairs = Vec::new();
        for node in doc.descendants(form) {
            let Some(name) = doc.attr(node, "name").filter(|s| !s.is_empty()) else {
                continue;
            };
            if doc.attr(node, "disabled").is_some() {
                continue;
            }
            let ty = doc
                .attr(node, "type")
                .unwrap_or_default()
                .to_ascii_lowercase();
            if ty == "password" && (!post || url.scheme() != "https") {
                return Err("Passwords require a same-origin HTTPS POST");
            }
            if matches!(ty.as_str(), "checkbox" | "radio") && doc.attr(node, "checked").is_none() {
                continue;
            }
            if (ty == "submit" || doc.element_name(node) == Some("button")) && node != id {
                continue;
            }
            if matches!(ty.as_str(), "reset" | "button" | "file") {
                continue;
            }
            let value = match doc.element_name(node) {
                Some("select") => {
                    let opts = doc
                        .descendants(node)
                        .into_iter()
                        .filter(|&c| doc.element_name(c) == Some("option"))
                        .collect::<Vec<_>>();
                    let Some(&choice) = opts
                        .iter()
                        .find(|&&n| doc.attr(n, "selected").is_some())
                        .or_else(|| opts.first())
                    else {
                        continue;
                    };
                    doc.attr(choice, "value")
                        .map(str::to_owned)
                        .unwrap_or_else(|| doc.text_content(choice))
                }
                Some("input" | "button" | "textarea") => {
                    if matches!(ty.as_str(), "checkbox" | "radio")
                        && doc.attr(node, "value").is_none()
                    {
                        "on".into()
                    } else {
                        self.input_value(node)
                    }
                }
                _ => continue,
            };
            if doc.attr(node, "required").is_some() && value.is_empty() {
                return Err("Complete the required fields");
            }
            pairs.push(format!(
                "{}={}",
                percent_encode(name),
                percent_encode(&value)
            ));
        }
        let query = pairs.join("&").replace("%20", "+");
        if !post {
            url.set_query(Some(&query));
        }
        Ok((url.into(), post.then_some(query)))
    }
}

#[cfg(test)]
#[test]
fn resize_rejects_stale_images_without_duplicate_loads() {
    let doc = arete_html::parse("<img srcset='small 400w, large 900w'>");
    let id = doc.find_first_element("img").unwrap();
    let mut web = Web::default();
    web.responsive
        .insert(id, ("https://example.org/small".into(), 0));
    for w in [350., 360., 810., 860.] {
        web.reselect(&doc, "https://example.org/", (w, 600., 1.));
    }
    assert_eq!(web.pending_images.len(), 1);
    assert_eq!(web.current_asset(AssetId::Candidate(id, 0)), None);
    assert_eq!(
        web.current_asset(AssetId::Candidate(id, 1)),
        Some(AssetId::Node(id))
    );
    web.reselect(&doc, "https://example.org/", (340., 600., 1.));
    assert_eq!(web.current_asset(AssetId::Candidate(id, 1)), None);
    assert_eq!(web.pending_images.len(), 2);
}
