//! Arete layout: block flow, flexbox (single- and multi-line) and inline
//! text layout.
//!
//! Implements block containers, inline content grouped into paragraphs and
//! shaped with cosmic-text, box-model metrics, horizontal `margin: auto`,
//! sibling margin collapsing, background and border paint boxes, explicit
//! widths/heights, min/max width/height limits, simple overflow (document
//! height), and flexbox (row/column, reverse, wrap/wrap-reverse, grow/shrink,
//! gap, justify, align-content, align-items/self, stretch, order), grid auto-placement,
//! inline boxes and positioned descendants. Paint boxes are emitted in preorder so parent
//! backgrounds sit beneath descendants.

mod table;
use arete_css::{
    AlignContent, AlignItems, BoxSizing, ComputedStyle, ComputedStyles, Display, FlexDirection,
    FlexWrap, FontFamilyKind, JustifyContent, Position, TextAlign, WhiteSpace,
};
use arete_dom::{Document, NodeData, NodeId};
use arete_types::{Color, Dim, Edges, Rect};
use cosmic_text::{
    Align, Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style as FontStyle, UnderlineStyle,
    Weight,
};

#[derive(Debug, Clone, Copy)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone)]
pub struct PaintBox {
    pub owner: NodeId,
    pub rect: Rect,
    pub background: Color,
    pub padding: Edges,
    pub border_widths: Edges,
    pub border_color: Color,
    pub radius: f32,
}

pub struct TextRun {
    pub buffer: std::sync::Arc<Buffer>,
    pub height: f32,
    pub origin: (f32, f32),
    /// Block-level fallback color. Individual glyphs usually carry their own
    /// color from the cascade; this is used when they do not.
    pub color: Color,
    /// Node that owns the block container of this run (for future hit testing).
    pub owner: NodeId,
}

#[derive(Debug, Clone)]
pub struct LinkRegion {
    pub rect: Rect,
    pub href: String,
}

pub struct PageLayout {
    pub boxes: Vec<PaintBox>,
    pub text_runs: Vec<TextRun>,
    pub document_height: f32,
    pub links: Vec<LinkRegion>,
}

impl PageLayout {
    pub fn empty() -> Self {
        Self {
            boxes: Vec::new(),
            text_runs: Vec::new(),
            document_height: 0.0,
            links: Vec::new(),
        }
    }

    /// Search shaped text, retaining one match across soft wraps. Offsets in
    /// cosmic-text are UTF-8 byte positions, preserved by ASCII case folding.
    pub fn find_text(&self, query: &str, limit: usize) -> Vec<Vec<Rect>> {
        let mut hits = Vec::<Vec<Rect>>::new();
        if query.is_empty() || limit == 0 {
            return hits;
        }
        let query = query.to_ascii_lowercase();
        for block in &self.text_runs {
            let mut line = None;
            let mut ranges = Vec::new();
            let mut base = 0;
            for run in block.buffer.layout_runs() {
                if line != Some(run.line_i) {
                    if hits.len() == limit {
                        break;
                    }
                    line = Some(run.line_i);
                    base = hits.len();
                    ranges.clear();
                    ranges.extend(
                        run.text
                            .to_ascii_lowercase()
                            .match_indices(&query)
                            .take(limit - base)
                            .map(|(i, _)| i..i + query.len()),
                    );
                    hits.resize_with(base + ranges.len(), Vec::new);
                }
                if ranges.is_empty() || run.glyphs.is_empty() {
                    continue;
                }
                let first = run.glyphs.iter().map(|g| g.start).min().unwrap();
                let last = run.glyphs.iter().map(|g| g.end).max().unwrap();
                let start = ranges.partition_point(|r| r.end <= first);
                for (index, range) in ranges
                    .iter()
                    .enumerate()
                    .skip(start)
                    .take_while(|(_, r)| r.start < last)
                {
                    for (x, width) in run.highlight(
                        cosmic_text::Cursor::new(run.line_i, range.start),
                        cosmic_text::Cursor::new(run.line_i, range.end),
                    ) {
                        hits[base + index].push(Rect::new(
                            block.origin.0 + x,
                            block.origin.1 + run.line_top,
                            width,
                            run.line_height,
                        ));
                    }
                }
            }
            if hits.len() == limit {
                break;
            }
        }
        hits.retain(|v| !v.is_empty());
        hits
    }
}

struct LayoutContext<'a> {
    doc: &'a Document,
    styles: &'a ComputedStyles,
    fonts: &'a mut FontSystem,
    html_root: Option<NodeId>,
    viewport: Viewport,
    containing_height: Option<f32>,
    intrinsic: std::collections::HashMap<(NodeId, u32), f32>,
    positioned: std::collections::HashMap<NodeId, Vec<NodeId>>,
    out: PageLayout,
}

/// Lay out a document for the given viewport. `viewport.width` is the content
/// width available to the page (the browser viewport).
pub fn layout_document(
    doc: &Document,
    styles: &ComputedStyles,
    viewport: Viewport,
    fonts: &mut FontSystem,
) -> PageLayout {
    let mut ctx = LayoutContext {
        doc,
        styles,
        fonts,
        html_root: doc.find_first_element("html"),
        viewport,
        positioned: Default::default(),
        containing_height: Some(viewport.height),
        intrinsic: Default::default(),
        out: PageLayout::empty(),
    };

    let root = ctx.html_root.or_else(|| doc.find_first_element("body"));

    let mut total_height = 0.0;
    if let Some(root) = root {
        ctx.index_positioned(root, root);
        let root_style = ctx.style_of(root);
        let root_margin = root_style.margin.resolve(viewport.width);
        let (_, root_border_w) = resolved_block_width(&root_style, viewport.width);
        let root_x = horizontal_block_origin(
            &root_style,
            viewport.width,
            0.0,
            root_margin.left,
            root_border_w,
        );
        total_height = ctx.layout_block(root, root_x, root_margin.top, viewport.width)
            + root_margin.vertical();
        for b in &ctx.out.boxes {
            total_height = total_height.max(b.rect.bottom());
        }
        for t in &ctx.out.text_runs {
            total_height = total_height.max(t.origin.1 + t.height);
        }
    }

    // Propagate the root canvas background: the html background wins, then the
    // body background, then the browser default white. The root element's own
    // box is not painted separately; its background is the canvas, and painting
    // it post-order would cover the body.
    let html_bg = doc
        .find_first_element("html")
        .and_then(|html| styles.get(html))
        .map(|style| style.background_color)
        .filter(|color| color.a > 0);
    let body_bg = doc
        .find_first_element("body")
        .and_then(|body| styles.get(body))
        .map(|style| style.background_color)
        .filter(|color| color.a > 0);
    let canvas_color = html_bg
        .or(body_bg)
        .unwrap_or(arete_types::Color::rgb(255, 255, 255));
    let canvas = PaintBox {
        owner: doc.root(),
        rect: Rect::new(0.0, 0.0, viewport.width, total_height.max(viewport.height)),
        background: canvas_color,
        padding: Edges::ZERO,
        border_widths: Edges::ZERO,
        border_color: Color::TRANSPARENT,
        radius: 0.0,
    };
    ctx.out.boxes.insert(0, canvas);

    ctx.out.document_height = total_height.max(viewport.height);
    ctx.out
}

impl LayoutContext<'_> {
    fn index_positioned(&mut self, node: NodeId, container: NodeId) {
        for &child in self.doc.children(node) {
            let Some(style) = self.styles.get(child) else {
                continue;
            };
            if style.display == Display::None {
                continue;
            }
            if style.position == Position::Absolute {
                self.positioned.entry(container).or_default().push(child);
            }
            let parent = if style.position != Position::Static && style.display != Display::Inline {
                child
            } else {
                container
            };
            self.index_positioned(child, parent);
        }
    }

    // Resolve out-of-flow children after measuring the containing padding box.
    // A bottom inset without a top inset needs the child's actual height.
    fn layout_positioned(&mut self, container: NodeId, area: Rect) {
        let Some(children) = self.positioned.remove(&container) else {
            return;
        };
        for child in children {
            let style = self.style_of(child);
            let margin = style.margin.resolve(area.w);
            let [top, right, bottom, left] = style.inset;
            let left = left.map(|v| v.resolve(area.w));
            let right = right.map(|v| v.resolve(area.w));
            let available = (area.w
                - left.unwrap_or_default()
                - right.unwrap_or_default()
                - margin.horizontal())
            .max(0.);
            let w = if style.width.is_some() {
                resolved_block_width(&style, area.w).1
            } else if left.is_some() && right.is_some() {
                let edges = style.padding.resolve(area.w).horizontal()
                    + style.border.visible_widths().horizontal();
                let (min, max) = width_limits(&style, area.w, edges);
                clamp_border_size(available, min, max, edges)
            } else {
                self.intrinsic_border_width(child, area.w).min(available)
            };
            let auto = style.margin_auto;
            let offset = if left.is_some() && right.is_some() {
                auto_offset(auto[3], auto[1], available - w)
            } else {
                0.
            };
            let x = area.x
                + offset
                + left.map_or_else(
                    || right.map_or(margin.left, |r| area.w - r - margin.right - w),
                    |l| l + margin.left,
                );
            let y = area.y + top.map_or(0., |v| v.resolve(area.h)) + margin.top;
            let start = self.start_range();
            let h = self.layout_block_sized(child, x, y, area.w, Some(w));
            self.add_anchor(child, Rect::new(x, y, w, h));
            if let Some(bottom) = bottom {
                let remaining = area.bottom() - bottom.resolve(area.h) - margin.bottom - h - y;
                let dy = if top.is_some() {
                    auto_offset(auto[0], auto[2], remaining)
                } else {
                    remaining
                };
                self.shift_output_range(&self.finish_range(start), 0., dy);
            }
        }
    }

    fn add_anchor(&mut self, node: NodeId, rect: Rect) {
        if self.doc.element_name(node) == Some("a")
            && let Some(href) = self.doc.attr(node, "href")
        {
            self.out.links.push(LinkRegion {
                rect,
                href: href.into(),
            });
        }
    }

    fn start_range(&self) -> FlexRange {
        FlexRange {
            boxes_start: self.out.boxes.len(),
            texts_start: self.out.text_runs.len(),
            links_start: self.out.links.len(),
            boxes_end: 0,
            texts_end: 0,
            links_end: 0,
        }
    }

    fn finish_range(&self, start: FlexRange) -> FlexRange {
        FlexRange {
            boxes_end: self.out.boxes.len(),
            texts_end: self.out.text_runs.len(),
            links_end: self.out.links.len(),
            ..start
        }
    }

    fn inline_boxes(
        &mut self,
        children: &mut Vec<NodeId>,
        x: f32,
        y: &mut f32,
        width: f32,
        align: TextAlign,
    ) {
        if children.is_empty() {
            return;
        }
        let mut used = 0.;
        let mut height = 0f32;
        let mut start = self.start_range();
        let offset = |used: f32| match align {
            TextAlign::Center => (width - used).max(0.) / 2.,
            TextAlign::Right => (width - used).max(0.),
            TextAlign::Left => 0.,
        };
        for child in children.drain(..) {
            let style = self.style_of(child);
            let m = style.margin.resolve(width);
            let w = self
                .intrinsic_border_width(child, width)
                .min((width - m.horizontal()).max(0.));
            if used > 0. && used + w + m.horizontal() > width + 0.01 {
                self.shift_output_range(&self.finish_range(start), offset(used), 0.);
                *y += height;
                height = 0.;
                used = 0.;
                start = self.start_range();
            }
            let xx = x + used + m.left;
            let yy = *y + m.top;
            let h = self.layout_block_sized(child, xx, yy, width, Some(w));
            self.add_anchor(child, Rect::new(xx, yy, w, h));
            height = height.max(h + m.vertical());
            used += w + m.horizontal();
        }
        self.shift_output_range(&self.finish_range(start), offset(used), 0.);
        *y += height;
    }

    fn style_of(&self, node: NodeId) -> ComputedStyle {
        self.styles
            .get(node)
            .cloned()
            .unwrap_or_else(ComputedStyle::initial)
    }

    /// Lay out a block-level element whose border box starts at
    /// (`origin_x`, `origin_y`). Margins are applied by the caller. Returns the
    /// border-box height.
    fn layout_block(
        &mut self,
        node: NodeId,
        origin_x: f32,
        origin_y: f32,
        containing_width: f32,
    ) -> f32 {
        self.layout_block_sized(node, origin_x, origin_y, containing_width, None)
    }

    /// Lay out a block-level element. A `forced_border_width` comes from the
    /// flex algorithm, which has already resolved grow/shrink and max-width.
    fn layout_block_sized(
        &mut self,
        node: NodeId,
        origin_x: f32,
        origin_y: f32,
        containing_width: f32,
        forced_border_width: Option<f32>,
    ) -> f32 {
        let mut style = self.style_of(node);
        // Percentage heights require a definite containing block. Do not
        // substitute the viewport for an auto-height document ancestor.
        let parent_height = self.containing_height;
        if let Some(base) = parent_height {
            for dim in [
                &mut style.height,
                &mut style.min_height,
                &mut style.max_height,
            ] {
                if let Some(d @ (Dim::Percent(_) | Dim::Responsive { .. })) = *dim {
                    *dim = Some(Dim::Px(d.resolve(base)));
                }
            }
        }
        if style.display == Display::None {
            return 0.0;
        }

        let padding = style.padding.resolve(containing_width);
        let border = style.border.visible_widths();

        let (border_x, border_y) = if style.position == Position::Relative {
            let [top, right, bottom, left] = style.inset;
            let dx = left
                .map(|v| v.resolve(containing_width))
                .or_else(|| right.map(|v| -v.resolve(containing_width)));
            let vertical = |d: Dim| d.px().or_else(|| parent_height.map(|base| d.resolve(base)));
            let dy = top
                .and_then(vertical)
                .or_else(|| bottom.and_then(vertical).map(|v| -v));
            (
                origin_x + dx.unwrap_or_default(),
                origin_y + dy.unwrap_or_default(),
            )
        } else {
            (origin_x, origin_y)
        };

        let content_width = match forced_border_width {
            Some(forced) => (forced - padding.horizontal() - border.horizontal()).max(0.0),
            None => resolved_block_width(&style, containing_width).0,
        };
        let content_x = border_x + border.left + padding.left;
        let content_y = border_y + border.top + padding.top;

        let chrome_v = padding.vertical() + border.vertical();
        // Absolutely positioned non-replaced elements stretch between
        // opposite insets when height is auto. Give children a definite basis.
        if style.position == Position::Absolute
            && style.height.is_none()
            && !matches!(
                self.doc.element_name(node),
                Some("img" | "video" | "svg" | "input" | "audio")
            )
            && let (Some(base), Some(top), Some(bottom)) =
                (parent_height, style.inset[0], style.inset[2])
        {
            let content = base
                - top.resolve(base)
                - bottom.resolve(base)
                - style.margin.resolve(containing_width).vertical();
            let trim = if style.box_sizing == BoxSizing::BorderBox {
                0.
            } else {
                chrome_v
            };
            style.height = Some(Dim::Px((content - trim).max(0.)));
        }
        let (min_content_h, max_content_h) = vertical_limits(&style, chrome_v);
        let explicit_content_height = specified_content_height(&style, chrome_v)
            .or_else(|| {
                style.aspect_ratio.map(|ratio| {
                    if style.box_sizing == BoxSizing::BorderBox {
                        ((content_width + padding.horizontal() + border.horizontal()) / ratio
                            - chrome_v)
                            .clamp(0., 8192.)
                    } else {
                        (content_width / ratio).min(8192.)
                    }
                })
            })
            .map(|h| clamp_content_height(h, min_content_h, max_content_h));

        // Reserve the element's own paint box before laying out descendants so
        // boxes are painted in preorder: parent backgrounds sit beneath the
        // backgrounds and borders of nested elements.
        let tag = self.doc.element_name(node).unwrap_or_default();
        let interactive = matches!(
            tag,
            "img" | "svg" | "input" | "textarea" | "button" | "select" | "audio" | "video"
        ) || self.doc.attr(node, "id").is_some()
            || self.doc.attr(node, "onclick").is_some();
        let box_slot = if interactive
            || style.background_image.is_some()
            || style.background_color.a > 0
            || border != Edges::ZERO
        {
            let idx = self.out.boxes.len();
            self.out.boxes.push(PaintBox {
                owner: node,
                rect: Rect::new(border_x, border_y, 0.0, 0.0),
                background: Color::TRANSPARENT,
                padding: Edges::ZERO,
                border_widths: Edges::ZERO,
                border_color: Color::TRANSPARENT,
                radius: 0.0,
            });
            Some(idx)
        } else {
            None
        };

        self.containing_height = explicit_content_height;
        // Zero-height panels must not leak either text or interactive regions
        // through the next row when a page collapses an accordion.
        let collapsed = style.clip_vertical
            && min_content_h.unwrap_or_default() == 0.
            && (explicit_content_height == Some(0.) || max_content_h == Some(0.));
        let raw_content_height = if collapsed {
            0.
        } else if matches!(tag, "img" | "svg")
            || (style.offscreen_text && style.background_image.is_some())
        {
            explicit_content_height.unwrap_or(0.0)
        } else if matches!(tag, "input" | "textarea" | "select" | "audio" | "video") {
            let value = self.doc.attr(node, "value").unwrap_or_default();
            let shown = match tag {
                "audio" => "Play audio".into(),
                "video" => "Play video".into(),
                "select" => self
                    .doc
                    .children(node)
                    .iter()
                    .find(|&&id| self.doc.attr(id, "selected").is_some())
                    .or_else(|| {
                        self.doc
                            .children(node)
                            .iter()
                            .find(|&&id| self.doc.element_name(id) == Some("option"))
                    })
                    .map(|&id| self.doc.text_content(id))
                    .unwrap_or_default(),
                "textarea" => self.doc.text_content(node),
                _ => match self
                    .doc
                    .attr(node, "type")
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "password" => "•".repeat(value.chars().count().min(64)),
                    "checkbox" | "radio" => {
                        if self.doc.attr(node, "checked").is_some() {
                            "✓".into()
                        } else {
                            String::new()
                        }
                    }
                    "submit" if value.is_empty() => "Submit".into(),
                    _ => value.to_owned(),
                },
            };
            let shown = if shown.is_empty() {
                self.doc.attr(node, "placeholder").unwrap_or_default()
            } else {
                &shown
            };
            let max = (content_width / (style.font_size * 0.58)).max(1.0) as usize;
            let start = shown
                .char_indices()
                .rev()
                .nth(max.saturating_sub(1))
                .map_or(0, |(i, _)| i);
            let spans = [(shown[start..].to_string(), attrs_for(&style))];
            self.layout_text_item(&spans, &style, node, content_x, content_y, content_width)
                .max(style.resolved_line_height())
                .max(explicit_content_height.unwrap_or_default())
        } else if tag == "table"
            && style.display == Display::Block
            && let Some(h) = self.table(node, content_x, content_y, content_width)
        {
            h.max(explicit_content_height.unwrap_or_default())
        } else if style.display == Display::Grid {
            self.layout_grid(node, &style, content_x, content_y, content_width)
                .max(explicit_content_height.unwrap_or_default())
        } else if style.display == Display::Flex {
            let flex_height = self.layout_flex_children(
                node,
                &style,
                content_x,
                content_y,
                content_width,
                explicit_content_height,
                min_content_h,
            );
            flex_height.max(explicit_content_height.unwrap_or(0.0))
        } else {
            let mut cursor_y = content_y;
            // Bottom margin of the previous block sibling, awaiting collapsing
            // with the next block's top margin. Inline content materialises it.
            let mut pending_margin = 0.0_f32;
            let mut spans: Vec<(String, Attrs<'static>)> = Vec::new();
            let mut last_was_space = true;
            let mut inline_boxes = Vec::new();

            for &child in self.doc.children(node) {
                if let Some(s) = self.styles.get(child)
                    && (s.position == Position::Absolute || s.display == Display::None)
                {
                    continue;
                }
                if !inline_boxes.is_empty() {
                    if self.doc.text(child).is_some_and(|t| t.trim().is_empty()) {
                        continue;
                    }
                    if !self.styles.get(child).is_some_and(|s| s.inline_box) {
                        self.inline_boxes(
                            &mut inline_boxes,
                            content_x,
                            &mut cursor_y,
                            content_width,
                            style.text_align,
                        );
                    }
                }
                match &self.doc.node(child).data {
                    NodeData::Element(_) => {
                        let child_style = self.style_of(child);
                        match child_style.display {
                            Display::None => {}
                            Display::Block | Display::Flex | Display::Grid => {
                                self.flush_paragraph(
                                    &mut spans,
                                    &mut last_was_space,
                                    node,
                                    content_x,
                                    &mut cursor_y,
                                    content_width,
                                    &style,
                                    &mut pending_margin,
                                );
                                if child_style.inline_box {
                                    cursor_y += pending_margin;
                                    pending_margin = 0.;
                                    inline_boxes.push(child);
                                    continue;
                                }
                                let child_margin = child_style.margin.resolve(content_width);
                                cursor_y += pending_margin.max(child_margin.top);
                                let (_, child_border_w) =
                                    resolved_block_width(&child_style, content_width);
                                let child_x = horizontal_block_origin(
                                    &child_style,
                                    content_width,
                                    content_x,
                                    child_margin.left,
                                    child_border_w,
                                );
                                let child_height =
                                    self.layout_block(child, child_x, cursor_y, content_width);
                                self.add_anchor(
                                    child,
                                    Rect::new(child_x, cursor_y, child_border_w, child_height),
                                );
                                cursor_y += child_height;
                                pending_margin = child_margin.bottom;
                            }
                            Display::Inline => {
                                self.collect_inline(child, &mut spans, &mut last_was_space);
                            }
                        }
                    }
                    NodeData::Text(text) => {
                        self.push_text_span(text, &style, &mut spans, &mut last_was_space);
                    }
                    _ => {}
                }
            }

            self.inline_boxes(
                &mut inline_boxes,
                content_x,
                &mut cursor_y,
                content_width,
                style.text_align,
            );
            self.flush_paragraph(
                &mut spans,
                &mut last_was_space,
                node,
                content_x,
                &mut cursor_y,
                content_width,
                &style,
                &mut pending_margin,
            );
            cursor_y += pending_margin;

            let measured = (cursor_y - content_y).max(0.0);
            measured.max(explicit_content_height.unwrap_or(0.0))
        };
        let definite = specified_content_height(&style, chrome_v);
        let content_height = clamp_content_height(
            definite.unwrap_or(raw_content_height),
            min_content_h,
            max_content_h,
        );

        let border_height = content_height + padding.vertical() + border.vertical();
        let border_width = content_width + padding.horizontal() + border.horizontal();

        if let Some(idx) = box_slot {
            // The html element's background is propagated to the canvas and
            // must not be painted over the body box.
            let background = if Some(node) == self.html_root {
                Color::TRANSPARENT
            } else {
                style.background_color
            };
            self.out.boxes[idx] = PaintBox {
                owner: node,
                rect: Rect::new(border_x, border_y, border_width, border_height),
                background,
                padding,
                border_widths: border,
                border_color: style.border.color,
                radius: style.border_radius,
            };
        }

        if !collapsed && !self.positioned.is_empty() {
            let area = if Some(node) == self.html_root && style.position == Position::Static {
                Rect::new(0., 0., self.viewport.width, self.viewport.height)
            } else {
                Rect::new(
                    border_x + border.left,
                    border_y + border.top,
                    border_width - border.horizontal(),
                    border_height - border.vertical(),
                )
            };
            self.containing_height = Some(area.h);
            self.layout_positioned(node, area);
        }
        self.containing_height = parent_height;
        border_height
    }

    fn layout_grid(
        &mut self,
        node: NodeId,
        style: &ComputedStyle,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        use arete_css::Track;
        let mut items = self.collect_flex_items(node, style);
        items.sort_by_key(|it| it.order);
        let gap = style.column_gap.resolve(width);
        let row_gap = style.row_gap.resolve(width);
        let tracks = match style.grid_columns.as_slice() {
            [] => vec![Track::Fraction(1.0)],
            [Track::AutoFill(min)] => {
                let n = ((width + gap) / (min + gap)).floor() as usize;
                vec![Track::Fraction(1.); n.clamp(1, 64)]
            }
            [Track::AutoFit(min)] => {
                let n = ((width + gap) / (min + gap)).floor() as usize;
                vec![Track::Fraction(1.0); n.clamp(1, items.len().clamp(1, 64))]
            }
            tracks => tracks.to_vec(),
        };
        let mut free = width - gap * (tracks.len() - 1) as f32;
        let mut factors = 0.0;
        for t in &tracks {
            match t {
                Track::Fixed(d) => free -= d.resolve(width),
                Track::Fraction(f) => factors += *f,
                _ => {}
            }
        }
        let fr = free.max(0.0) / factors.max(1.0);
        let (x, gap) = justify_placement(
            style.justify_content,
            x,
            free - fr * factors,
            tracks.len(),
            gap,
        );
        let mut offsets = Vec::with_capacity(tracks.len() + 1);
        offsets.push(0.);
        for track in &tracks {
            let w = match track {
                Track::Fixed(d) => d.resolve(width),
                Track::Fraction(f) => fr * f,
                Track::AutoFit(_) | Track::AutoFill(_) => fr,
            };
            offsets.push(offsets.last().unwrap() + w + gap);
        }
        let mut top = y;
        let mut height = 0f32;
        let mut cursor = 0;
        let mut rows = Vec::new();
        let mut measured = Vec::with_capacity(items.len());
        for item in &items {
            let (column, span) = grid_position(item.style.grid_column, tracks.len());
            let mut start = column.unwrap_or(cursor);
            if start < cursor || start + span > tracks.len() {
                rows.push(height);
                top += height + row_gap;
                height = 0.;
                start = column.unwrap_or(0);
            }
            cursor = start + span;
            let cell = (offsets[cursor] - offsets[start] - gap).max(0.);
            let margin = item.style.margin.resolve(cell);
            let begin = self.start_range();
            let auto = item.style.margin_auto;
            let justify = item.style.justify_self.unwrap_or(style.justify_items);
            let mut w = resolved_block_width(&item.style, cell).1;
            if item.style.width.is_none() && (justify != AlignItems::Stretch || auto[1] || auto[3])
            {
                w = w.min(self.intrinsic_border_width_item(item, cell));
            }
            let extra = (cell - w - margin.horizontal()).max(0.);
            let dx = if auto[3] || auto[1] {
                auto_offset(auto[3], auto[1], extra)
            } else {
                axis_offset(justify, extra)
            };
            let xx = x + offsets[start] + margin.left + dx;
            let yy = top + margin.top;
            let h = match &item.kind {
                FlexItemKind::Node(child) => {
                    let h = self.layout_block_sized(*child, xx, yy, cell, Some(w));
                    self.add_anchor(*child, Rect::new(xx, yy, w, h));
                    h
                }
                FlexItemKind::Text(spans) => {
                    self.layout_text_item(spans, &item.style, node, xx, yy, w)
                }
            };
            height = height.max(h + margin.vertical());
            measured.push((rows.len(), self.finish_range(begin), h + margin.vertical()));
        }
        rows.push(height);
        let natural = top + height - y;
        let chrome =
            style.padding.resolve(width).vertical() + style.border.visible_widths().vertical();
        let required = self
            .containing_height
            .or_else(|| vertical_limits(style, chrome).0)
            .unwrap_or_default();
        let free = (required - natural).max(0.);
        let (start, spacing) =
            align_content_placement(style.align_content, 0., free, rows.len(), row_gap);
        let add = if style.align_content == AlignContent::Stretch {
            free / rows.len() as f32
        } else {
            0.
        };
        for (item, (row, range, h)) in items.iter().zip(measured) {
            let auto = item.style.margin_auto;
            let room = (rows[row] + add - h).max(0.);
            let dy = if auto[0] || auto[2] {
                auto_offset(auto[0], auto[2], room)
            } else {
                axis_offset(item.style.align_self.unwrap_or(style.align_items), room)
            };
            self.shift_output_range(
                &range,
                0.,
                start + row as f32 * (spacing - row_gap + add) + dy,
            );
        }
        natural
    }

    fn collect_inline(
        &mut self,
        node: NodeId,
        spans: &mut Vec<(String, Attrs<'static>)>,
        last_was_space: &mut bool,
    ) {
        let style = self.style_of(node);
        if style.display == Display::None || style.position == Position::Absolute {
            return;
        }
        if self.doc.element_name(node) == Some("br") {
            spans.push(("\n".to_string(), attrs_for(&style)));
            *last_was_space = true;
            return;
        }
        let start = spans.len();
        for &child in self.doc.children(node) {
            match &self.doc.node(child).data {
                NodeData::Text(text) => {
                    self.push_text_span(text, &style, spans, last_was_space);
                }
                NodeData::Element(_) => {
                    let child_style = self.style_of(child);
                    if child_style.display == Display::None {
                        continue;
                    }
                    self.collect_inline(child, spans, last_was_space);
                }
                _ => {}
            }
        }
        if self.doc.element_name(node) == Some("a") && self.doc.attr(node, "href").is_some() {
            for (_, attrs) in &mut spans[start..] {
                attrs.metadata = node.0;
            }
        }
    }

    fn push_text_span(
        &mut self,
        text: &str,
        style: &ComputedStyle,
        spans: &mut Vec<(String, Attrs<'static>)>,
        last_was_space: &mut bool,
    ) {
        let normalized = match style.white_space {
            WhiteSpace::Pre | WhiteSpace::PreWrap => text.to_string(),
            WhiteSpace::Normal | WhiteSpace::NoWrap => collapse_whitespace(text, last_was_space),
            WhiteSpace::PreLine => {
                let mut normalized = String::new();
                for (i, line) in text
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .split('\n')
                    .enumerate()
                {
                    if i != 0 {
                        if normalized.ends_with(' ') {
                            normalized.pop();
                        }
                        normalized.push('\n');
                        *last_was_space = true;
                    }
                    normalized.push_str(&collapse_whitespace(line, last_was_space));
                }
                normalized
            }
        };
        if normalized.is_empty() {
            return;
        }
        spans.push((normalized, attrs_for(style)));
    }

    #[allow(clippy::too_many_arguments)]
    fn flush_paragraph(
        &mut self,
        spans: &mut Vec<(String, Attrs<'static>)>,
        last_was_space: &mut bool,
        owner: NodeId,
        x: f32,
        cursor_y: &mut f32,
        max_width: f32,
        block_style: &ComputedStyle,
        pending_margin: &mut f32,
    ) {
        *last_was_space = true;
        if spans.is_empty() {
            return;
        }
        if spans
            .iter()
            .all(|(text, _)| text.chars().all(|c| matches!(c, ' ' | '\t')))
            && !matches!(
                block_style.white_space,
                WhiteSpace::Pre | WhiteSpace::PreWrap
            )
        {
            spans.clear();
            return;
        }

        // Inline content separates a block from its next sibling, so a pending
        // bottom margin must be materialised before the text box starts.
        *cursor_y += *pending_margin;
        *pending_margin = 0.0;

        let Some((buffer, height, _)) = self.shape_spans(spans, block_style, max_width) else {
            spans.clear();
            return;
        };
        for line in buffer.layout_runs() {
            for glyphs in line.glyphs.chunk_by(|a, b| a.metadata == b.metadata) {
                let id = glyphs[0].metadata;
                if id == 0 {
                    continue;
                }
                if let Some(href) = self.doc.attr(NodeId(id), "href") {
                    let left = glyphs.iter().map(|g| g.x).fold(f32::INFINITY, f32::min);
                    let right = glyphs
                        .iter()
                        .map(|g| g.x + g.w)
                        .fold(f32::NEG_INFINITY, f32::max);
                    self.out.links.push(LinkRegion {
                        rect: Rect::new(
                            x + left,
                            *cursor_y + line.line_top,
                            right - left,
                            line.line_height,
                        ),
                        href: href.to_owned(),
                    });
                }
            }
        }
        self.out.text_runs.push(TextRun {
            buffer: buffer.into(),
            height,
            origin: (x, *cursor_y),
            color: block_style.color,
            owner,
        });
        *cursor_y += height;
        spans.clear();
    }

    fn shape_spans(
        &mut self,
        spans: &[(String, Attrs<'static>)],
        style: &ComputedStyle,
        max_width: f32,
    ) -> Option<(Buffer, f32, f32)> {
        let base_size = style.font_size.max(1.0);
        let base_line = style.resolved_line_height().max(1.);
        let mut buffer = Buffer::new_empty(Metrics::new(base_size, base_line));
        buffer.set_size(Some(max_width.max(1.0)), None);
        if matches!(style.white_space, WhiteSpace::NoWrap | WhiteSpace::Pre) {
            buffer.set_wrap(cosmic_text::Wrap::None);
        }
        let align = match style.text_align {
            TextAlign::Left => None,
            TextAlign::Center => Some(Align::Center),
            TextAlign::Right => Some(Align::Right),
        };
        let attrs_default = Attrs::new();
        buffer.set_rich_text(
            spans.iter().map(|(t, a)| (t.as_str(), a.clone())),
            &attrs_default,
            Shaping::Advanced,
            align,
        );
        buffer.shape_until_scroll(self.fonts, false);
        let mut height = 0.0f32;
        let mut width = 0.0f32;
        for run in buffer.layout_runs() {
            height = height.max(run.line_top + run.line_height);
            width = width.max(run.line_w);
        }
        if height <= 0.0 {
            return None;
        }
        Some((buffer, height, width))
    }

    fn measure_spans_width(
        &mut self,
        spans: &[(String, Attrs<'static>)],
        style: &ComputedStyle,
    ) -> f32 {
        self.shape_spans(spans, style, 1_000_000.0)
            .map(|(_, _, width)| width)
            .unwrap_or(0.0)
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_text_item(
        &mut self,
        spans: &[(String, Attrs<'static>)],
        style: &ComputedStyle,
        owner: NodeId,
        x: f32,
        y: f32,
        max_width: f32,
    ) -> f32 {
        if let Some((buffer, height, _)) = self.shape_spans(spans, style, max_width) {
            self.out.text_runs.push(TextRun {
                buffer: buffer.into(),
                height,
                origin: (x, y),
                color: style.color,
                owner,
            });
            height
        } else {
            0.0
        }
    }

    fn collect_flex_items(&mut self, node: NodeId, container: &ComputedStyle) -> Vec<FlexItem> {
        let mut items = Vec::new();
        let mut spans: Vec<(String, Attrs<'static>)> = Vec::new();
        let mut last_was_space = true;
        for &child in self.doc.children(node) {
            match &self.doc.node(child).data {
                NodeData::Element(_) => {
                    let style = self.style_of(child);
                    if style.display == Display::None || style.position == Position::Absolute {
                        continue;
                    }
                    self.flush_anonymous_flex(
                        &mut spans,
                        &mut last_was_space,
                        container,
                        &mut items,
                    );
                    items.push(FlexItem {
                        order: style.order,
                        style,
                        kind: FlexItemKind::Node(child),
                    });
                }
                NodeData::Text(text) => {
                    self.push_text_span(text, container, &mut spans, &mut last_was_space);
                }
                _ => {}
            }
        }
        self.flush_anonymous_flex(&mut spans, &mut last_was_space, container, &mut items);
        items
    }

    fn flush_anonymous_flex(
        &mut self,
        spans: &mut Vec<(String, Attrs<'static>)>,
        last_was_space: &mut bool,
        container: &ComputedStyle,
        items: &mut Vec<FlexItem>,
    ) {
        *last_was_space = true;
        if spans.is_empty() {
            return;
        }
        if !spans
            .iter()
            .any(|(t, _)| t.chars().any(|c| !c.is_whitespace()))
        {
            spans.clear();
            return;
        }
        let mut taken = std::mem::take(spans);
        trim_spans(&mut taken);
        let mut style = ComputedStyle::inherit_from(container);
        style.display = Display::Block;
        items.push(FlexItem {
            order: style.order,
            style,
            kind: FlexItemKind::Text(taken),
        });
    }

    fn intrinsic_border_width(&mut self, node: NodeId, available: f32) -> f32 {
        // This cache belongs to one layout pass. Resizing, font and image
        // changes always start a new pass with an empty measurement cache.
        let key = (node, available.to_bits());
        if let Some(&size) = self.intrinsic.get(&key) {
            return size;
        }
        let size = self.measure_border_width(node, available);
        self.intrinsic.insert(key, size);
        size
    }

    fn measure_border_width(&mut self, node: NodeId, available: f32) -> f32 {
        let style = self.style_of(node);
        if style.display == Display::None {
            return 0.0;
        }
        let padding = style.padding.resolve(available);
        let border = style.border.visible_widths();
        let chrome = padding.horizontal() + border.horizontal();
        let (min_lim, max_lim) = width_limits(&style, available, chrome);
        if let Some(dim) = style.width {
            let resolved = dim.resolve(available).max(0.0);
            let bw = if style.box_sizing == BoxSizing::BorderBox {
                resolved
            } else {
                resolved + chrome
            };
            return clamp_border_size(bw, min_lim, max_lim, chrome);
        }
        let content = match style.display {
            Display::Flex => self.intrinsic_flex_width(node, &style, available),
            _ => self.intrinsic_block_width(node, &style, available),
        };
        clamp_border_size(content + chrome, min_lim, max_lim, chrome)
    }

    fn intrinsic_border_width_item(&mut self, item: &FlexItem, available: f32) -> f32 {
        match &item.kind {
            FlexItemKind::Node(node) => self.intrinsic_border_width(*node, available),
            FlexItemKind::Text(spans) => self.measure_spans_width(spans, &item.style),
        }
    }

    fn intrinsic_block_width(
        &mut self,
        node: NodeId,
        style: &ComputedStyle,
        available: f32,
    ) -> f32 {
        let mut spans: Vec<(String, Attrs<'static>)> = Vec::new();
        let mut last_was_space = true;
        let mut inline_width = 0.0_f32;
        let mut max_width = 0.0_f32;
        for &child in self.doc.children(node) {
            match &self.doc.node(child).data {
                NodeData::Element(_) => {
                    let child_style = self.style_of(child);
                    if child_style.position == Position::Absolute {
                        continue;
                    }
                    match child_style.display {
                        Display::None => {}
                        Display::Inline => {
                            inline_width = 0.;
                            self.collect_inline(child, &mut spans, &mut last_was_space);
                        }
                        Display::Block | Display::Flex | Display::Grid => {
                            if !spans.is_empty() {
                                max_width = max_width.max(self.measure_spans_width(&spans, style));
                                spans.clear();
                            }
                            last_was_space = true;
                            let margin = child_style.margin.resolve(available);
                            let bw = self.intrinsic_border_width(child, available);
                            let outer = margin.horizontal() + bw;
                            if child_style.inline_box {
                                inline_width += outer;
                                max_width = max_width.max(inline_width);
                            } else {
                                inline_width = 0.;
                                max_width = max_width.max(outer);
                            }
                        }
                    }
                }
                NodeData::Text(text) => {
                    if !text.trim().is_empty() {
                        inline_width = 0.;
                    }
                    self.push_text_span(text, style, &mut spans, &mut last_was_space);
                }
                _ => {}
            }
        }
        if !spans.is_empty() {
            max_width = max_width.max(self.measure_spans_width(&spans, style));
        }
        max_width
    }

    fn intrinsic_flex_width(&mut self, node: NodeId, style: &ComputedStyle, available: f32) -> f32 {
        let mut items = self.collect_flex_items(node, style);
        if items.is_empty() {
            return 0.0;
        }
        items.sort_by_key(|it| it.order);
        let row = matches!(
            style.flex_direction,
            FlexDirection::Row | FlexDirection::RowReverse
        );
        let mut sum = 0.0_f32;
        let mut max = 0.0_f32;
        for item in &items {
            let margin = item.style.margin.resolve(available);
            let intrinsic = self.intrinsic_border_width_item(item, available);
            let outer = intrinsic + margin.horizontal();
            sum += outer;
            max = max.max(outer);
        }
        if row {
            sum + style.column_gap.resolve(available) * (items.len().saturating_sub(1)) as f32
        } else {
            max
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_flex_children(
        &mut self,
        node: NodeId,
        style: &ComputedStyle,
        content_x: f32,
        content_y: f32,
        content_width: f32,
        explicit_content_height: Option<f32>,
        min_content_height: Option<f32>,
    ) -> f32 {
        let mut items = self.collect_flex_items(node, style);
        if items.is_empty() {
            return 0.0;
        }
        items.sort_by_key(|it| it.order);
        let reverse = matches!(
            style.flex_direction,
            FlexDirection::RowReverse | FlexDirection::ColumnReverse
        );
        if reverse {
            items.reverse();
        }
        match style.flex_direction {
            FlexDirection::Row | FlexDirection::RowReverse => self.layout_flex_row(
                node,
                style,
                &items,
                content_x,
                content_y,
                content_width,
                explicit_content_height,
                min_content_height,
            ),
            FlexDirection::Column | FlexDirection::ColumnReverse => self.layout_flex_column(
                node,
                style,
                &items,
                content_x,
                content_y,
                content_width,
                explicit_content_height,
                min_content_height,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_flex_row(
        &mut self,
        owner: NodeId,
        container: &ComputedStyle,
        items: &[FlexItem],
        content_x: f32,
        content_y: f32,
        content_width: f32,
        explicit_content_height: Option<f32>,
        min_content_height: Option<f32>,
    ) -> f32 {
        struct Entry {
            margin: Edges,
            border: f32,
            min_border: f32,
            max_border: Option<f32>,
        }
        let n = items.len();
        let gap = container.column_gap.resolve(content_width);
        let row_gap = container.row_gap.resolve(content_width);
        let mut entries: Vec<Entry> = Vec::with_capacity(n);
        for item in items {
            let margin = item.style.margin.resolve(content_width);
            let padding = item.style.padding.resolve(content_width);
            let border_edge = item.style.border.visible_widths();
            let chrome = padding.horizontal() + border_edge.horizontal();
            let (min_lim, max_lim) = width_limits(&item.style, content_width, chrome);
            let min_border = min_lim.unwrap_or(chrome).max(chrome);
            let raw_border = if let Some(dim) = item.style.flex_basis {
                let resolved = dim.resolve(content_width).max(0.0);
                if item.style.box_sizing == BoxSizing::BorderBox {
                    resolved
                } else {
                    resolved + chrome
                }
            } else if let Some(dim) = item.style.width {
                let resolved = dim.resolve(content_width).max(0.0);
                if item.style.box_sizing == BoxSizing::BorderBox {
                    resolved
                } else {
                    resolved + chrome
                }
            } else {
                self.intrinsic_border_width_item(item, content_width)
            };
            let base = clamp_border_size(raw_border, Some(min_border), max_lim, chrome);
            entries.push(Entry {
                margin,
                border: base,
                min_border,
                max_border: max_lim,
            });
        }

        // Greedy line breaking on the hypothetical main size (outer base
        // widths plus gaps) when flex-wrap is not nowrap.
        let wraps = container.flex_wrap != FlexWrap::NoWrap;
        let mut lines: Vec<Vec<usize>> = Vec::new();
        if wraps {
            let mut current: Vec<usize> = Vec::new();
            let mut used = 0.0_f32;
            for (idx, e) in entries.iter().enumerate() {
                let outer = e.border + e.margin.horizontal();
                let add = if current.is_empty() {
                    outer
                } else {
                    gap + outer
                };
                if !current.is_empty() && used + add > content_width + 0.01 {
                    lines.push(std::mem::take(&mut current));
                    used = outer;
                } else {
                    used += add;
                }
                current.push(idx);
            }
            if !current.is_empty() {
                lines.push(current);
            }
        } else if n > 0 {
            lines.push((0..n).collect());
        }

        struct Laid {
            item: usize,
            x: f32,
            w: f32,
            initial_y: f32,
            margin: Edges,
            height: f32,
            range: FlexRange,
            anchor_href: Option<String>,
        }
        let mut laid: Vec<Laid> = Vec::with_capacity(n);
        let mut line_laid: Vec<Vec<usize>> = Vec::with_capacity(lines.len());

        for line in &lines {
            let line_count = line.len();
            let total_gap = gap * (line_count.saturating_sub(1)) as f32;
            let total_base: f32 = line
                .iter()
                .map(|&i| entries[i].border + entries[i].margin.horizontal())
                .sum::<f32>()
                + total_gap;
            let range = line[0]..=line[line_count - 1];
            distribute_flex(
                content_width - total_base,
                entries[range.clone()]
                    .iter_mut()
                    .zip(&items[range])
                    .map(|(e, item)| (&mut e.border, &item.style, e.min_border, e.max_border)),
            );
            let outer_total: f32 = line
                .iter()
                .map(|&i| entries[i].border + entries[i].margin.horizontal())
                .sum::<f32>()
                + total_gap;
            let mut free_after = content_width - outer_total;
            let auto = line
                .iter()
                .map(|&i| {
                    let sides = items[i].style.margin_auto;
                    sides[1] as usize + sides[3] as usize
                })
                .sum::<usize>();
            if auto > 0 && free_after > 0. {
                let share = free_after / auto as f32;
                for &i in line {
                    let sides = items[i].style.margin_auto;
                    if sides[1] {
                        entries[i].margin.right = share;
                    }
                    if sides[3] {
                        entries[i].margin.left = share;
                    }
                }
                free_after = 0.;
            }
            let (mut cursor_x, step_gap) = justify_placement(
                container.justify_content,
                content_x,
                free_after,
                line_count,
                gap,
            );
            let mut indices = Vec::with_capacity(line_count);
            for &idx in line {
                let item = &items[idx];
                let e = &entries[idx];
                let x = cursor_x + e.margin.left;
                let initial_y = content_y + e.margin.top;
                let before = (
                    self.out.boxes.len(),
                    self.out.text_runs.len(),
                    self.out.links.len(),
                );
                let height = match &item.kind {
                    FlexItemKind::Node(child) => {
                        self.layout_block_sized(*child, x, initial_y, content_width, Some(e.border))
                    }
                    FlexItemKind::Text(spans) => {
                        self.layout_text_item(spans, &item.style, owner, x, initial_y, e.border)
                    }
                };
                let after = (
                    self.out.boxes.len(),
                    self.out.text_runs.len(),
                    self.out.links.len(),
                );
                let range = FlexRange {
                    boxes_start: before.0,
                    boxes_end: after.0,
                    texts_start: before.1,
                    texts_end: after.1,
                    links_start: before.2,
                    links_end: after.2,
                };
                let anchor_href = match &item.kind {
                    FlexItemKind::Node(child) if self.doc.element_name(*child) == Some("a") => {
                        self.doc.attr(*child, "href").map(|s| s.to_string())
                    }
                    _ => None,
                };
                indices.push(laid.len());
                laid.push(Laid {
                    item: idx,
                    x,
                    w: e.border,
                    initial_y,
                    margin: e.margin,
                    height,
                    range,
                    anchor_href,
                });
                cursor_x += e.margin.left + e.border + e.margin.right + step_gap;
            }
            line_laid.push(indices);
        }

        let line_count = lines.len();
        let mut line_heights: Vec<f32> = line_laid
            .iter()
            .map(|indices| {
                indices
                    .iter()
                    .map(|&li| laid[li].height + laid[li].margin.vertical())
                    .fold(0.0_f32, f32::max)
            })
            .collect();
        let lines_gap_total = row_gap * (line_count.saturating_sub(1)) as f32;
        let computed_lines_height: f32 = line_heights.iter().sum::<f32>() + lines_gap_total;
        let cross_reverse = container.flex_wrap == FlexWrap::WrapReverse;
        let single_line_default = line_heights.first().copied().unwrap_or(0.0);
        let container_cross = if wraps {
            explicit_content_height
                .unwrap_or_else(|| computed_lines_height.max(min_content_height.unwrap_or(0.0)))
        } else {
            explicit_content_height
                .unwrap_or_else(|| single_line_default.max(min_content_height.unwrap_or(0.0)))
        };

        let mut line_tops: Vec<f32> = Vec::with_capacity(line_count);
        if !wraps {
            line_heights.fill(container_cross);
            let mut y = content_y;
            for h in &line_heights {
                line_tops.push(y);
                y += *h + row_gap;
            }
        } else {
            let free_cross = (container_cross - computed_lines_height).max(0.0);
            let stretched = free_cross > 0.0
                && line_count > 0
                && container.align_content == AlignContent::Stretch;
            if stretched {
                let add = free_cross / line_count as f32;
                for h in &mut line_heights {
                    *h += add;
                }
            }
            let remaining = if stretched { 0.0 } else { free_cross };
            let (first_top, step) = align_content_placement(
                container.align_content,
                content_y,
                remaining,
                line_count,
                row_gap,
            );
            let mut cursor = first_top;
            for h in &line_heights {
                line_tops.push(cursor);
                cursor += *h + step;
            }
            if cross_reverse {
                for (idx, top) in line_tops.iter_mut().enumerate() {
                    *top = content_y + container_cross - (*top - content_y) - line_heights[idx];
                }
            }
        }

        for (line_index, indices) in line_laid.iter().enumerate() {
            let line_height = line_heights[line_index];
            let line_top = line_tops[line_index];
            for &li in indices {
                let l = &laid[li];
                let item = &items[l.item];
                let align = item.style.align_self.unwrap_or(container.align_items);
                let outer_h = l.height + l.margin.vertical();
                let auto = item.style.margin_auto;
                let stretch = align == AlignItems::Stretch
                    && !auto[0]
                    && !auto[2]
                    && item.style.height.is_none()
                    && item.style.aspect_ratio.is_none();
                let cross_offset = if auto[0] || auto[2] {
                    auto_offset(auto[0], auto[2], line_height - outer_h)
                } else if stretch {
                    0.0
                } else {
                    match align {
                        AlignItems::FlexStart => {
                            if cross_reverse && wraps {
                                line_height - outer_h
                            } else {
                                0.0
                            }
                        }
                        AlignItems::FlexEnd => {
                            if cross_reverse && wraps {
                                0.0
                            } else {
                                line_height - outer_h
                            }
                        }
                        AlignItems::Center => (line_height - outer_h) / 2.0,
                        AlignItems::Stretch => 0.0,
                    }
                };
                let padding_v = item.style.padding.resolve(content_width).vertical();
                let border_v = item.style.border.visible_widths().vertical();
                let chrome_v = padding_v + border_v;
                let (min_h_content, max_h_content) = vertical_limits(&item.style, chrome_v);
                let min_border_h = Some(min_h_content.map(|h| h + chrome_v).unwrap_or(chrome_v));
                let max_border_h = max_h_content.map(|h| h + chrome_v);
                let mut target_h = l.height;
                if stretch {
                    let available = (line_height - l.margin.vertical()).max(0.0);
                    let raw = available.max(l.height);
                    target_h = clamp_border_size(raw, min_border_h, max_border_h, chrome_v);
                }
                let final_top = line_top + l.margin.top + cross_offset;
                let dy = final_top - l.initial_y;
                if dy.abs() > 0.001 {
                    self.shift_output_range(&l.range, 0.0, dy);
                }
                if target_h > l.height {
                    self.resize_own_box(&l.range, target_h, &item.style);
                }
                if let Some(href) = &l.anchor_href {
                    self.out.links.push(LinkRegion {
                        rect: Rect::new(l.x, final_top, l.w, target_h),
                        href: href.clone(),
                    });
                }
            }
        }
        computed_lines_height.max(container_cross)
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_flex_column(
        &mut self,
        owner: NodeId,
        container: &ComputedStyle,
        items: &[FlexItem],
        content_x: f32,
        content_y: f32,
        content_width: f32,
        explicit_content_height: Option<f32>,
        min_content_height: Option<f32>,
    ) -> f32 {
        struct Entry {
            margin: Edges,
            x: f32,
            w: f32,
            final_h: f32,
            measured_h: f32,
            min_h: f32,
            max_h: Option<f32>,
            range: FlexRange,
            anchor_href: Option<String>,
        }
        let n = items.len();
        let gap = container.row_gap.resolve(content_width);
        let mut entries: Vec<Entry> = Vec::with_capacity(n);
        let mut total_base = 0.0_f32;
        for item in items {
            let margin = item.style.margin.resolve(content_width);
            let padding = item.style.padding.resolve(content_width);
            let border_edge = item.style.border.visible_widths();
            let chrome_h = padding.horizontal() + border_edge.horizontal();
            let chrome_v = padding.vertical() + border_edge.vertical();
            let align = item.style.align_self.unwrap_or(container.align_items);
            let available_cross = (content_width - margin.horizontal()).max(0.0);
            let (min_lim, max_lim) = width_limits(&item.style, content_width, chrome_h);
            let raw_w = if let Some(dim) = item.style.width {
                let resolved = dim.resolve(content_width).max(0.0);
                if item.style.box_sizing == BoxSizing::BorderBox {
                    resolved
                } else {
                    resolved + chrome_h
                }
            } else if align == AlignItems::Stretch
                && !item.style.margin_auto[3]
                && !item.style.margin_auto[1]
            {
                available_cross
            } else {
                self.intrinsic_border_width_item(item, content_width)
                    .min(available_cross)
            };
            let border_w = clamp_border_size(raw_w, min_lim, max_lim, chrome_h);
            let free_cross = (available_cross - border_w).max(0.0);
            let x = content_x
                + margin.left
                + match align {
                    _ if item.style.margin_auto[3] || item.style.margin_auto[1] => auto_offset(
                        item.style.margin_auto[3],
                        item.style.margin_auto[1],
                        free_cross,
                    ),
                    AlignItems::FlexStart | AlignItems::Stretch => 0.0,
                    AlignItems::Center => free_cross / 2.0,
                    AlignItems::FlexEnd => free_cross,
                };
            let before = (
                self.out.boxes.len(),
                self.out.text_runs.len(),
                self.out.links.len(),
            );
            let provisional_y = content_y + margin.top;
            let measured_h = match &item.kind {
                FlexItemKind::Node(child) => {
                    self.layout_block_sized(*child, x, provisional_y, content_width, Some(border_w))
                }
                FlexItemKind::Text(spans) => {
                    self.layout_text_item(spans, &item.style, owner, x, provisional_y, border_w)
                }
            };
            let after = (
                self.out.boxes.len(),
                self.out.text_runs.len(),
                self.out.links.len(),
            );
            let range = FlexRange {
                boxes_start: before.0,
                boxes_end: after.0,
                texts_start: before.1,
                texts_end: after.1,
                links_start: before.2,
                links_end: after.2,
            };
            let (min_h_content, max_h_content) = vertical_limits(&item.style, chrome_v);
            let min_h = min_h_content
                .map(|h| h + chrome_v)
                .unwrap_or(chrome_v)
                .max(chrome_v);
            let max_h = max_h_content.map(|h| h + chrome_v);
            let raw_base_h = if let Some(dim) = item.style.flex_basis
                && (explicit_content_height.is_some() || dim.px().is_some())
            {
                let resolved = dim
                    .resolve(explicit_content_height.unwrap_or_default())
                    .max(0.0);
                if item.style.box_sizing == BoxSizing::BorderBox {
                    resolved
                } else {
                    resolved + chrome_v
                }
            } else {
                measured_h
            };
            let base_h = clamp_border_size(raw_base_h, Some(min_h), max_h, chrome_v);
            total_base += base_h + margin.vertical();
            let anchor_href = match &item.kind {
                FlexItemKind::Node(child) if self.doc.element_name(*child) == Some("a") => {
                    self.doc.attr(*child, "href").map(|s| s.to_string())
                }
                _ => None,
            };
            entries.push(Entry {
                margin,
                x,
                w: border_w,
                final_h: base_h,
                measured_h,
                min_h,
                max_h,
                range,
                anchor_href,
            });
        }
        let gap_sum = gap * (n.saturating_sub(1)) as f32;
        let total_base_all = total_base + gap_sum;
        let main_space =
            explicit_content_height.or_else(|| min_content_height.map(|h| h.max(total_base_all)));
        if let Some(available_main) = main_space {
            distribute_flex(
                available_main - total_base_all,
                entries
                    .iter_mut()
                    .zip(items)
                    .map(|(e, item)| (&mut e.final_h, &item.style, e.min_h, e.max_h)),
            );
        }
        let used: f32 = entries
            .iter()
            .map(|e| e.final_h + e.margin.vertical())
            .sum::<f32>()
            + gap_sum;
        let effective_main = main_space.unwrap_or(used);
        let auto = items
            .iter()
            .map(|it| it.style.margin_auto[0] as usize + it.style.margin_auto[2] as usize)
            .sum::<usize>();
        let share = if auto == 0 {
            0.
        } else {
            (effective_main - used).max(0.) / auto as f32
        };
        let free_after = effective_main - used - share * auto as f32;
        let (mut cursor_main, step_gap) =
            justify_placement(container.justify_content, content_y, free_after, n, gap);
        for (idx, e) in entries.iter().enumerate() {
            if items[idx].style.margin_auto[0] {
                cursor_main += share;
            }
            let dy = cursor_main - content_y;
            if dy != 0.0 {
                self.shift_output_range(&e.range, 0.0, dy);
            }
            if (e.final_h - e.measured_h).abs() > 0.01 {
                self.resize_own_box(&e.range, e.final_h, &items[idx].style);
            }
            if let Some(href) = &e.anchor_href {
                self.out.links.push(LinkRegion {
                    rect: Rect::new(e.x, cursor_main + e.margin.top, e.w, e.final_h),
                    href: href.clone(),
                });
            }
            cursor_main += e.margin.top + e.final_h + e.margin.bottom + step_gap;
            if items[idx].style.margin_auto[2] {
                cursor_main += share;
            }
        }
        used
    }

    fn shift_output_range(&mut self, range: &FlexRange, dx: f32, dy: f32) {
        for b in &mut self.out.boxes[range.boxes_start..range.boxes_end] {
            b.rect.x += dx;
            b.rect.y += dy;
        }
        for t in &mut self.out.text_runs[range.texts_start..range.texts_end] {
            t.origin.0 += dx;
            t.origin.1 += dy;
        }
        for l in &mut self.out.links[range.links_start..range.links_end] {
            l.rect.x += dx;
            l.rect.y += dy;
        }
    }

    fn resize_own_box(&mut self, range: &FlexRange, height: f32, style: &ComputedStyle) {
        let has_box = style.background_color.a > 0 || style.border.visible_widths() != Edges::ZERO;
        if has_box && range.boxes_end > range.boxes_start {
            // Boxes are emitted in preorder, so the item's own box is first.
            self.out.boxes[range.boxes_start].rect.h = height;
        }
    }
}

#[derive(Clone, Copy)]
struct FlexRange {
    boxes_start: usize,
    boxes_end: usize,
    texts_start: usize,
    texts_end: usize,
    links_start: usize,
    links_end: usize,
}

enum FlexItemKind {
    Node(NodeId),
    Text(Vec<(String, Attrs<'static>)>),
}

struct FlexItem {
    kind: FlexItemKind,
    style: ComputedStyle,
    order: i32,
}

fn distribute_flex<'a>(
    free: f32,
    entries: impl Iterator<Item = (&'a mut f32, &'a ComputedStyle, f32, Option<f32>)>,
) {
    if free.abs() < 0.001 {
        return;
    }
    // Freeze items in order of space per unit of weight until the remaining
    // share fits. This avoids rescanning a long line after every size clamp.
    let mut weighted = Vec::new();
    let mut total = 0.0;
    for (size, style, min, max) in entries {
        let (weight, capacity) = if free > 0. {
            (
                f64::from(style.flex_grow),
                max.unwrap_or(f32::INFINITY) - *size,
            )
        } else {
            (f64::from(style.flex_shrink) * f64::from(*size), *size - min)
        };
        if weight > 0. && capacity > 0. {
            total += weight;
            weighted.push((size, weight, f64::from(capacity) / weight));
        }
    }
    weighted.sort_unstable_by(|a, b| a.2.total_cmp(&b.2));
    let mut remaining = f64::from(free.abs());
    for (size, weight, limit) in weighted {
        if total <= 0. {
            break;
        }
        let change = weight * (remaining / total).min(limit);
        *size += free.signum() * change as f32;
        remaining = (remaining - change).max(0.);
        total -= weight;
    }
}

/// Resolve CSS line numbers to a zero-based start and span within the explicit tracks.
fn grid_position([start, end]: [arete_css::GridLine; 2], count: usize) -> (Option<usize>, usize) {
    use arete_css::GridLine::*;
    let line = |n: i16| {
        if n < 0 {
            (count + 1).saturating_sub(n.unsigned_abs() as usize)
        } else {
            (n as usize).saturating_sub(1).min(count)
        }
    };
    let (column, span) = match (start, end) {
        (Line(a), Line(b)) => (Some(line(a).min(line(b))), line(a).abs_diff(line(b))),
        (Line(a), Span(n)) => (Some(line(a)), n as usize),
        (Line(a), _) => (Some(line(a)), 1),
        (Span(n), Line(b)) => (Some(line(b).saturating_sub(n as usize)), n as usize),
        (_, Line(b)) => (Some(line(b).saturating_sub(1)), 1),
        (Span(n), _) | (_, Span(n)) => (None, n as usize),
        _ => (None, 1),
    };
    let column = column.map(|c| c.min(count - 1));
    (column, span.clamp(1, count - column.unwrap_or(0)))
}

fn resolved_block_width(style: &ComputedStyle, containing_width: f32) -> (f32, f32) {
    let margin = style.margin.resolve(containing_width);
    let padding = style.padding.resolve(containing_width);
    let border = style.border.visible_widths();
    let chrome_h = padding.horizontal() + border.horizontal();
    let mut content_width = match style.width {
        Some(dim) => {
            let resolved = dim.resolve(containing_width).max(0.0);
            if style.box_sizing == BoxSizing::BorderBox {
                (resolved - chrome_h).max(0.0)
            } else {
                resolved
            }
        }
        None => (containing_width - margin.horizontal() - chrome_h).max(0.0),
    };
    let content_limit = |dim: Dim| {
        let limit = dim.resolve(containing_width).max(0.0);
        if style.box_sizing == BoxSizing::BorderBox {
            (limit - chrome_h).max(0.0)
        } else {
            limit
        }
    };
    if let Some(max_w) = style.max_width {
        content_width = content_width.min(content_limit(max_w));
    }
    if let Some(min_w) = style.min_width {
        content_width = content_width.max(content_limit(min_w));
    }
    let border_width = content_width + chrome_h;
    (content_width, border_width)
}

fn axis_offset(align: AlignItems, space: f32) -> f32 {
    match align {
        AlignItems::FlexEnd => space,
        AlignItems::Center => space * 0.5,
        _ => 0.,
    }
}
fn auto_offset(start: bool, end: bool, free: f32) -> f32 {
    if !start {
        0.
    } else if end {
        free.max(0.) / 2.
    } else {
        free.max(0.)
    }
}

fn horizontal_block_origin(
    style: &ComputedStyle,
    containing_width: f32,
    content_left: f32,
    margin_left: f32,
    border_width: f32,
) -> f32 {
    let left_auto = style.margin_auto[3];
    let right_auto = style.margin_auto[1];
    if !left_auto && !right_auto {
        return content_left + margin_left;
    }
    let margin = style.margin.resolve(containing_width);
    let free = (containing_width - border_width - margin.left - margin.right).max(0.0);
    let margin_left = match (left_auto, right_auto) {
        (true, true) => free / 2.0,
        (true, false) => free,
        _ => margin_left,
    };
    content_left + margin_left
}

fn width_limits(style: &ComputedStyle, available: f32, chrome: f32) -> (Option<f32>, Option<f32>) {
    let convert = |dim: Option<Dim>| {
        dim.map(|d| {
            let resolved = d.resolve(available).max(0.0);
            if style.box_sizing == BoxSizing::BorderBox {
                resolved
            } else {
                resolved + chrome
            }
        })
    };
    (convert(style.min_width), convert(style.max_width))
}

fn vertical_limits(style: &ComputedStyle, chrome_v: f32) -> (Option<f32>, Option<f32>) {
    let convert = |dim: Option<Dim>| match dim {
        Some(Dim::Px(v)) if v >= 0.0 => Some(if style.box_sizing == BoxSizing::BorderBox {
            (v - chrome_v).max(0.0)
        } else {
            v
        }),
        _ => None,
    };
    (convert(style.min_height), convert(style.max_height))
}

fn specified_content_height(style: &ComputedStyle, chrome_v: f32) -> Option<f32> {
    match style.height {
        Some(Dim::Px(v)) if v >= 0.0 => Some(if style.box_sizing == BoxSizing::BorderBox {
            (v - chrome_v).max(0.0)
        } else {
            v
        }),
        _ => None,
    }
}

fn clamp_content_height(height: f32, min: Option<f32>, max: Option<f32>) -> f32 {
    let mut out = height.max(0.0);
    if let Some(max) = max {
        out = out.min(max);
    }
    if let Some(min) = min {
        out = out.max(min);
    }
    out
}

fn clamp_border_size(size: f32, min: Option<f32>, max: Option<f32>, chrome: f32) -> f32 {
    let mut out = size.max(chrome);
    if let Some(max) = max {
        out = out.min(max.max(chrome));
    }
    if let Some(min) = min {
        out = out.max(min.max(chrome));
    }
    out
}

fn align_content_placement(
    align: AlignContent,
    start: f32,
    free: f32,
    count: usize,
    gap: f32,
) -> (f32, f32) {
    match align {
        AlignContent::Stretch | AlignContent::FlexStart => (start, gap),
        AlignContent::Center => (start + free / 2.0, gap),
        AlignContent::FlexEnd => (start + free, gap),
        AlignContent::SpaceBetween => {
            if count > 1 && free > 0.0 {
                (start, gap + free / (count - 1) as f32)
            } else {
                (start, gap)
            }
        }
        AlignContent::SpaceAround => {
            if count > 0 {
                let step = free.max(0.0) / count as f32;
                (start + step / 2.0, gap + step)
            } else {
                (start, gap)
            }
        }
        AlignContent::SpaceEvenly => {
            if count > 0 {
                let step = free.max(0.0) / (count + 1) as f32;
                (start + step, gap + step)
            } else {
                (start, gap)
            }
        }
    }
}

fn justify_placement(
    justify: JustifyContent,
    start: f32,
    free: f32,
    count: usize,
    gap: f32,
) -> (f32, f32) {
    match justify {
        JustifyContent::FlexStart => (start, gap),
        JustifyContent::Center => (start + free / 2.0, gap),
        JustifyContent::FlexEnd => (start + free, gap),
        JustifyContent::SpaceBetween => {
            if count > 1 && free > 0.0 {
                (start, gap + free / (count - 1) as f32)
            } else {
                (start, gap)
            }
        }
        JustifyContent::SpaceAround => {
            if count > 0 {
                let step = free.max(0.0) / count as f32;
                (start + step / 2.0, gap + step)
            } else {
                (start, gap)
            }
        }
        JustifyContent::SpaceEvenly => {
            if count > 0 {
                let step = free.max(0.0) / (count + 1) as f32;
                (start + step, gap + step)
            } else {
                (start, gap)
            }
        }
    }
}

fn trim_spans(spans: &mut Vec<(String, Attrs<'static>)>) {
    while let Some((text, _)) = spans.first() {
        let trimmed = text.trim_start();
        if trimmed.is_empty() {
            spans.remove(0);
        } else {
            if trimmed.len() != text.len() {
                spans[0].0 = trimmed.to_string();
            }
            break;
        }
    }
    while let Some((text, _)) = spans.last() {
        let trimmed = text.trim_end();
        if trimmed.is_empty() {
            spans.pop();
        } else {
            if trimmed.len() != text.len() {
                let last = spans.len() - 1;
                spans[last].0 = trimmed.to_string();
            }
            break;
        }
    }
}

fn collapse_whitespace(text: &str, last_was_space: &mut bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        // Keep nonbreaking spaces and typographic spaces in the shaped text.
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c') {
            if !*last_was_space {
                out.push(' ');
                *last_was_space = true;
            }
        } else {
            out.push(c);
            *last_was_space = false;
        }
    }
    out
}

pub fn attrs_for(style: &ComputedStyle) -> Attrs<'static> {
    let family = match style.font_family {
        FontFamilyKind::Sans => Family::SansSerif,
        FontFamilyKind::Serif => Family::Serif,
        FontFamilyKind::Mono => Family::Monospace,
        FontFamilyKind::Inter => Family::Name("Inter"),
        FontFamilyKind::Bodoni => Family::Name("Bodoni Moda"),
    };
    let font_style = if style.italic {
        FontStyle::Italic
    } else {
        FontStyle::Normal
    };
    let metrics = Metrics::new(
        style.font_size.max(1.0),
        style.resolved_line_height().max(1.0),
    );
    let mut attrs = Attrs::new()
        .family(family)
        .weight(Weight(style.font_weight))
        .style(font_style)
        .metrics(metrics)
        .color(cosmic_text::Color::rgba(
            style.color.r,
            style.color.g,
            style.color.b,
            style.color.a,
        ));
    if style.underline {
        attrs = attrs.underline(UnderlineStyle::Single);
    }
    if style.line_through {
        attrs = attrs.strikethrough();
    }
    attrs
}

#[cfg(test)]
mod tests {
    use super::*;
    use arete_css::{collect_style_sheets, compute_document};
    use arete_html::parse;

    fn layout_html(html: &str, width: f32) -> PageLayout {
        let doc = parse(html);
        let sheets = collect_style_sheets(&doc);
        let styles = compute_document(&doc, &sheets, width);
        let mut fonts = FontSystem::new();
        layout_document(
            &doc,
            &styles,
            Viewport {
                width,
                height: 600.0,
            },
            &mut fonts,
        )
    }

    #[test]
    fn whitespace_controls_wrapping_and_nbsp_is_kept() {
        assert_eq!(collapse_whitespace("a  \u{a0}b", &mut false), "a \u{a0}b");
        let sample = |mode: &str| {
            layout_html(
                &format!("<div style='width:70px;white-space:{mode}'>alpha beta gamma delta</div>"),
                500.,
            )
        };
        assert_eq!(
            sample("nowrap").text_runs[0].buffer.layout_runs().count(),
            1
        );
        assert_eq!(sample("pre").text_runs[0].buffer.layout_runs().count(), 1);
        assert!(sample("pre-wrap").text_runs[0].buffer.layout_runs().count() > 1);
        let lines = layout_html(
            "<div style='white-space:pre-line'>alpha   beta\n  gamma</div>",
            500.,
        );
        assert_eq!(lines.text_runs[0].buffer.layout_runs().count(), 2);
        assert!(!lines.find_text("alpha beta", 1).is_empty());
    }

    #[test]
    fn auto_fill_preserves_empty_columns_while_auto_fit_collapses_them() {
        for (repeat, expected) in [("auto-fill", 200.), ("auto-fit", 620.)] {
            let html = format!(
                "<style>body{{margin:0}}main{{display:grid;grid-template-columns:repeat({repeat}, minmax(200px, 1fr));gap:10px}}</style><main><div id=x></div></main>"
            );
            assert_eq!(
                layout_html(&html, 620.).boxes.last().unwrap().rect.w,
                expected
            );
        }
    }

    #[test]
    fn table_rows_columns_spans_and_links() {
        let page = layout_html(
            "<style>body{margin:0}td{padding:4px}tr{background:white}</style><table><tr><td id=a rowspan=2>A<td id=b><a href='/go'>Open</a><tr><td id=c>C<tr><td id=d colspan=2>D</table><main id=end></main>",
            600.,
        );
        let cells: Vec<_> = page
            .boxes
            .iter()
            .filter(|b| b.rect.w > 0. && b.rect.w < 600.)
            .collect();
        assert_eq!(cells.len(), 3);
        assert_eq!(cells[1].rect.x, cells[2].rect.x);
        assert_eq!(cells[0].rect.bottom(), cells[2].rect.bottom());
        assert!(
            cells[1]
                .rect
                .contains(page.links[0].rect.x, page.links[0].rect.y)
        );
        assert_eq!(
            page.boxes.last().unwrap().rect.y,
            page.boxes[page.boxes.len() - 2].rect.bottom()
        );
    }

    #[test]
    fn responsive_sheet_and_nested_width_survive_resize() {
        let html = "<style>body{margin:0}section{width:80%}main{width:90px;width:min(800px,calc(100% - 2rem))}</style><style media=print>main{width:8px}</style><style media='(max-width:600px)'>main{width:100%}</style><section><main id=x></main></section>";
        for (vp, w) in [(500., 400.), (900., 688.), (1600., 800.)] {
            assert_eq!(layout_html(html, vp).boxes.last().unwrap().rect.w, w);
        }
    }

    #[test]
    fn positioned_descendants_use_the_padding_box_without_consuming_flow() {
        let page = layout_html(
            "<style>body{margin:0}section{position:relative;width:300px;height:100px;padding:10px;margin:0 auto}a{position:absolute;right:10%;bottom:25%;width:90px;height:20px}aside{position:absolute;clip:rect(1px,1px,1px,1px);width:1px}</style><section><div><a href='/go'></a><aside>Invisible</aside></div></section><main id='next' style='height:60px'></main>",
            500.,
        );
        assert_eq!(page.links[0].rect, Rect::new(288., 70., 90., 20.));
        assert!(page.text_runs.is_empty());
        assert_eq!(page.boxes.last().unwrap().rect.y, 120.);
    }

    #[test]
    fn centered_inline_boxes_share_a_row_and_wrap_links() {
        let page = layout_html(
            "<style>body{margin:0;text-align:center}a{display:inline-block;width:80px;height:32px}</style><a href='/a'></a> <a href='/b'></a> <a href='/c'></a>",
            200.,
        );
        assert_eq!(page.links[0].rect, Rect::new(20., 0., 80., 32.));
        assert_eq!(page.links[1].rect, Rect::new(100., 0., 80., 32.));
        assert_eq!(page.links[2].rect, Rect::new(60., 32., 80., 32.));
    }

    #[test]
    fn grid_tracks_wrap_at_the_next_row_and_reserve_gaps() {
        let p = layout_html(
            "<style>body{margin:0;display:grid;grid-template-columns:100px 1fr 2fr;gap:12px 10px}section{height:30px;background:red}</style><section></section><section></section><section></section><section></section>",
            420.,
        );
        let boxes = p
            .boxes
            .iter()
            .filter(|b| b.background == Color::rgb(255, 0, 0))
            .map(|b| b.rect)
            .collect::<Vec<_>>();
        assert_eq!(
            boxes,
            vec![
                Rect::new(0., 0., 100., 30.),
                Rect::new(110., 0., 100., 30.),
                Rect::new(220., 0., 200., 30.),
                Rect::new(0., 42., 100., 30.)
            ]
        );
    }

    #[test]
    fn grid_spans_cover_gaps_and_wrap_at_line_boundaries() {
        let page = layout_html(
            "<style>body{margin:0}main{display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:10px}a{height:30px}</style>\
             <site-shell><main><a href='a' style='grid-column:1/-1'></a>\
             <a href='b' style='grid-column:2/span 2'></a><a href='c'></a>\
             <a href='d' style='grid-column:auto/span 2'></a>\
             <a href='e' style='grid-column-start:3;grid-column-end:5'></a></main></site-shell>",
            430.,
        );
        assert_eq!(page.links[0].rect, Rect::new(0., 0., 430., 30.));
        assert_eq!(page.links[1].rect, Rect::new(110., 40., 210., 30.));
        assert_eq!(page.links[2].rect, Rect::new(330., 40., 100., 30.));
        assert_eq!(page.links[3].rect, Rect::new(0., 80., 210., 30.));
        assert_eq!(page.links[4].rect, Rect::new(220., 80., 210., 30.));
    }

    #[test]
    fn flex_shrink_redistributes_deficit_and_images_use_the_final_width() {
        let page = layout_html(
            "<style>body{margin:0}section{display:flex;inline-size:300px;margin-inline:auto}img{width:200px;aspect-ratio:2/1}</style>\
             <section><div id='fixed' style='width:200px;min-width:180px'></div><img></section>\
             <section><a href='x' style='width:80px;height:10px;margin-inline-start:auto'></a></section>",
            400.,
        );
        assert_eq!(
            page.boxes.last().unwrap().rect,
            Rect::new(230., 0., 120., 60.)
        );
        assert_eq!(page.links[0].rect, Rect::new(270., 60., 80., 10.));
    }

    #[test]
    fn inline_link_hit_regions_follow_wrapping() {
        let page = layout_html(
            "<p>start <a href='/a'>one two <strong>three four five</strong> end</a> after</p>",
            100.,
        );
        assert!(page.links.len() >= 2);
        assert!(
            page.links
                .iter()
                .all(|l| l.href == "/a" && l.rect.w > 0. && l.rect.w <= 100.)
        );
        assert!(page.links[0].rect.x > page.links[1].rect.x);
    }

    #[test]
    fn search_counts_visible_wrapped_matches_once_and_honours_byte_offsets() {
        let page = layout_html(
            "<body>🍃 Tea <b>leaves</b><div hidden>tea leaves</div><p>tea leaves</p></body>",
            79.,
        );
        let hits = page.find_text("TEA leaves", 100);
        assert_eq!(hits.len(), 2);
        assert!(hits[0].len() >= 2);
        assert!(hits[0][0].y < hits[1][0].y);
        assert_eq!(page.find_text("tea", 1).len(), 1);
        assert!(page.find_text("", 1).is_empty());
    }

    #[test]
    fn basic_flow() {
        let page = layout_html("<body><h1>Title</h1><p>Hello world</p></body>", 800.0);
        assert!(!page.text_runs.is_empty());
        assert!(page.document_height > 40.0);
        let h1_run = &page.text_runs[0];
        assert_eq!(h1_run.origin.0, 8.0);
    }

    #[test]
    fn adjacent_block_margins_collapse_to_the_larger() {
        let page = layout_html(
            "<body style='margin: 0'>\
             <div style='height: 40px; margin-bottom: 30px; background-color: #ff0000'></div>\
             <div style='height: 10px; margin-top: 10px; background-color: #00ff00'></div>\
             </body>",
            800.0,
        );
        let red = page
            .boxes
            .iter()
            .find(|b| b.background == Color::rgb(255, 0, 0))
            .expect("red box");
        let green = page
            .boxes
            .iter()
            .find(|b| b.background == Color::rgb(0, 255, 0))
            .expect("green box");
        assert_eq!(red.rect.y, 0.0);
        assert_eq!(
            green.rect.y, 70.0,
            "gap must be max(30, 10), not 40 (red ends at 40)"
        );
    }

    #[test]
    fn first_child_top_margin_is_kept() {
        let page = layout_html(
            "<body style='margin: 0'>\
             <div style='height: 10px; margin-top: 24px; background-color: #0000ff'></div>\
             </body>",
            800.0,
        );
        let blue = page
            .boxes
            .iter()
            .find(|b| b.background == Color::rgb(0, 0, 255))
            .expect("blue box");
        assert_eq!(blue.rect.y, 24.0);
    }

    #[test]
    fn border_box_sizing_keeps_explicit_width_as_border_box() {
        let page = layout_html(
            "<body style='margin: 0'>\
             <div style='box-sizing: border-box; width: 100px; height: 60px; padding: 10px; border: 2px solid #000000; background-color: #ff0000'></div>\
             </body>",
            800.0,
        );
        let red = page
            .boxes
            .iter()
            .find(|b| b.background == Color::rgb(255, 0, 0))
            .expect("red box");
        assert_eq!(red.rect.w, 100.0);
        assert_eq!(red.rect.h, 60.0);
    }

    #[test]
    fn content_box_sizing_adds_padding_and_border() {
        let page = layout_html(
            "<body style='margin: 0'>\
             <div style='width: 100px; height: 60px; padding: 10px; border: 2px solid #000000; background-color: #00ff00'></div>\
             </body>",
            800.0,
        );
        let green = page
            .boxes
            .iter()
            .find(|b| b.background == Color::rgb(0, 255, 0))
            .expect("green box");
        assert_eq!(green.rect.w, 124.0);
        assert_eq!(green.rect.h, 84.0);
    }

    #[test]
    fn inline_content_materialises_a_pending_margin() {
        let page = layout_html(
            "<body style='margin: 0'>\
             <div style='height: 10px; margin-bottom: 20px; background-color: #ff0000'></div>\
             text\
             </body>",
            800.0,
        );
        let run = page.text_runs.first().expect("text run");
        assert_eq!(
            run.origin.1, 30.0,
            "text after a block starts below its bottom margin"
        );
        assert_eq!(page.document_height, 600.0);
    }

    #[test]
    fn display_none_is_skipped() {
        let page = layout_html(
            "<body><style>.hidden { display: none }</style><p class='hidden'>secret</p><p>visible</p></body>",
            800.0,
        );
        assert_eq!(page.text_runs.len(), 1);
    }

    #[test]
    fn underlined_links_shape_decoration_spans() {
        let page = layout_html("<body><p>plain <a href='/x'>link</a></p></body>", 800.0);
        let run = page.text_runs.first().expect("text run");
        let decorations: usize = run
            .buffer
            .layout_runs()
            .map(|line| line.decorations.len())
            .sum();
        assert!(
            decorations > 0,
            "underlined link must produce a decoration span"
        );
    }

    #[test]
    fn attrs_carry_text_decoration() {
        let mut style = ComputedStyle::initial();
        style.font_size = 18.0;
        style.underline = true;
        let attrs = attrs_for(&style);
        assert_eq!(
            attrs.text_decoration.underline,
            cosmic_text::UnderlineStyle::Single
        );
        assert!(!attrs.text_decoration.strikethrough);

        style.underline = false;
        style.line_through = true;
        let attrs = attrs_for(&style);
        assert!(attrs.text_decoration.strikethrough);
        assert_eq!(
            attrs.text_decoration.underline,
            cosmic_text::UnderlineStyle::None
        );
    }

    #[test]
    fn body_background_paints_a_box() {
        let page = layout_html(
            "<head><style>body { background-color: #0b0e14; }</style></head>\
             <body><h1>x</h1><p>text</p></body>",
            800.0,
        );
        let body = page
            .boxes
            .iter()
            .find(|b| b.background == Color::rgb(11, 14, 20))
            .expect("body background must produce a paint box");
        assert!(body.rect.w > 700.0, "body box width {}", body.rect.w);
        assert!(body.rect.h > 80.0, "body box height {}", body.rect.h);
    }

    #[test]
    fn canvas_uses_body_background_when_html_is_transparent() {
        let page = layout_html(
            "<body style='background-color: #0b0e14; margin: 0'><p>x</p></body>",
            800.0,
        );
        let canvas = page.boxes.first().expect("canvas box");
        assert_eq!(canvas.background, Color::rgb(11, 14, 20));
        assert_eq!(canvas.rect.w, 800.0);
        assert_eq!(canvas.rect.h, 600.0, "canvas fills the viewport height");
        assert!(
            !page
                .boxes
                .iter()
                .any(|b| b.background == Color::rgb(255, 255, 255)),
            "no white box may cover a propagated dark body background"
        );
    }

    #[test]
    fn canvas_prefers_html_background_and_body_paints_its_own_box() {
        let page = layout_html(
            "<html style='background-color: #000000'><body style='background-color: #ff0000; height: 200px; margin: 0'><p>x</p></body></html>",
            800.0,
        );
        assert_eq!(
            page.boxes.first().expect("canvas box").background,
            Color::rgb(0, 0, 0)
        );
        let red = page
            .boxes
            .iter()
            .find(|b| b.background == Color::rgb(255, 0, 0))
            .expect("body background box");
        assert!(red.rect.h >= 200.0);
    }

    #[test]
    fn pages_without_backgrounds_get_a_white_canvas() {
        let page = layout_html("<body><p>x</p></body>", 800.0);
        assert_eq!(
            page.boxes.first().expect("canvas box").background,
            Color::rgb(255, 255, 255)
        );
    }

    #[test]
    fn explicit_width_percent() {
        let page = layout_html(
            "<body><div style='width: 50%; background-color: #ff0000'>x</div></body>",
            800.0,
        );
        let red = page
            .boxes
            .iter()
            .find(|b| b.background == Color::rgb(255, 0, 0))
            .expect("red box");
        assert!((red.rect.w - 392.0).abs() < 0.5, "width {}", red.rect.w);
    }

    #[test]
    fn border_and_padding_affect_size() {
        let page = layout_html(
            "<body><div style='padding: 10px; border: 2px solid #000000; width: 100px; height: 50px; background-color: #00ff00'></div></body>",
            800.0,
        );
        let green = page
            .boxes
            .iter()
            .find(|b| b.background == Color::rgb(0, 255, 0))
            .expect("green box");
        assert!((green.rect.w - (100.0 + 20.0 + 4.0)).abs() < 0.5);
        assert!((green.rect.h - (50.0 + 20.0 + 4.0)).abs() < 0.5);
    }

    #[test]
    fn pre_preserves_newlines() {
        let page = layout_html(
            "<body><pre>line one\nline two\nline three</pre></body>",
            800.0,
        );
        assert!(!page.text_runs.is_empty());
        let run = &page.text_runs[0];
        let runs: Vec<_> = run.buffer.layout_runs().collect();
        assert!(runs.len() >= 3, "expected 3 lines, got {}", runs.len());
    }

    #[test]
    fn inline_styles_merge_into_one_paragraph() {
        let page = layout_html(
            "<body><p>plain <b>bold</b> <code>code</code></p></body>",
            800.0,
        );
        assert_eq!(page.text_runs.len(), 1);
    }

    #[test]
    fn block_anchor_registers_link_region() {
        let page = layout_html(
            "<body><a href='arete://welcome' style='display:block'>Welcome</a></body>",
            800.0,
        );
        assert_eq!(page.links.len(), 1);
        assert_eq!(page.links[0].href, "arete://welcome");
    }

    fn box_with_color(page: &PageLayout, color: Color) -> &PaintBox {
        page.boxes
            .iter()
            .find(|b| b.background == color)
            .unwrap_or_else(|| panic!("no box with {color:?}"))
    }

    #[test]
    fn collapsed_panels_remove_hidden_text_and_hit_regions() {
        let page = layout_html(
            "<div style='overflow:hidden;max-height:0'><a href='/hidden'>Hidden</a></div><div style='overflow-y:clip;height:0'><p>More hidden text</p></div><div style='overflow:visible;height:0'><a href='/visible'>Visible</a></div>",
            800.,
        );
        assert_eq!(page.links.len(), 1);
        assert_eq!(page.links[0].href, "/visible");
        assert_eq!(page.text_runs.len(), 1);
    }
    #[test]
    fn stage_fills_insets_and_centers_responsive_child() {
        for width in [360., 960., 1366., 1920.] {
            let page = layout_html(
                "<body style='margin:0'><div style='position:relative;height:500px'><div style='position:absolute;inset:10px 20px;max-width:900px;margin:auto;background:#ff0000'><div style='height:50%;background:#00ff00'></div></div></div></body>",
                width,
            );
            let frame = box_with_color(&page, Color::rgb(255, 0, 0)).rect;
            assert_eq!(frame.w, (width - 40.).min(900.));
            assert_eq!(frame.x, (width - frame.w) / 2.);
            assert_eq!((frame.y, frame.h), (10., 480.));
            assert_eq!(box_with_color(&page, Color::rgb(0, 255, 0)).rect.h, 240.);
        }
    }
    #[test]
    fn ratio_respects_border_box_and_padding() {
        let page = layout_html(
            "<body style='margin:0'><div style='width:640px;padding:24px 10px;box-sizing:border-box;aspect-ratio:16/9;background:#ff0000'></div></body>",
            960.,
        );
        assert_eq!(box_with_color(&page, Color::rgb(255, 0, 0)).rect.h, 360.);
    }
    #[test]
    fn responsive_alignment() {
        for width in [360., 768., 1366., 1920.] {
            let page = layout_html(
                "<body style='margin:0'><div style='margin-left:31px;margin-right:auto;width:100px;height:10px;background:#ff0000'></div><div style='display:flex;flex-direction:column;align-items:flex-end'><div style='width:200px;height:20px;margin:0 auto;background:#00ff00'></div></div><div style='display:flex;height:100px'><div style='height:20px;width:40px;margin:auto 0;background:#0000ff'></div></div></body>",
                width,
            );
            assert_eq!(box_with_color(&page, Color::rgb(255, 0, 0)).rect.x, 31.);
            assert_eq!(
                box_with_color(&page, Color::rgb(0, 255, 0)).rect.x,
                (width - 200.) / 2.
            );
            assert_eq!(box_with_color(&page, Color::rgb(0, 0, 255)).rect.y, 70.);
        }
    }
    #[test]
    fn margin_auto_centres_a_fixed_width_block() {
        let page = layout_html(
            "<body style='margin:0'><div style='width:200px; height:40px; margin:0 auto; background-color:#ff0000'></div></body>",
            800.0,
        );
        let red = box_with_color(&page, Color::rgb(255, 0, 0));
        assert!((red.rect.x - 300.0).abs() < 0.01, "x={}", red.rect.x);
        assert!((red.rect.w - 200.0).abs() < 0.01);
        assert!((red.rect.y - 0.0).abs() < 0.01);
    }

    #[test]
    fn margin_left_auto_pushes_a_block_right() {
        let page = layout_html(
            "<body style='margin:0'><div style='width:200px; height:40px; margin-left:auto; background-color:#00ff00'></div></body>",
            800.0,
        );
        let green = box_with_color(&page, Color::rgb(0, 255, 0));
        assert!((green.rect.x - 600.0).abs() < 0.01, "x={}", green.rect.x);
    }

    #[test]
    fn flex_row_lays_out_items_with_gap() {
        let page = layout_html(
            "<body style='margin:0'><div style='display:flex; gap:10px'>\
             <div style='width:100px; height:20px; background-color:#ff0000'></div>\
             <div style='width:100px; height:20px; background-color:#00ff00'></div>\
             <div style='width:100px; height:20px; background-color:#0000ff'></div>\
             </div></body>",
            800.0,
        );
        let red = box_with_color(&page, Color::rgb(255, 0, 0));
        let green = box_with_color(&page, Color::rgb(0, 255, 0));
        let blue = box_with_color(&page, Color::rgb(0, 0, 255));
        assert!((red.rect.x - 0.0).abs() < 0.01);
        assert!((green.rect.x - 110.0).abs() < 0.01, "x={}", green.rect.x);
        assert!((blue.rect.x - 220.0).abs() < 0.01, "x={}", blue.rect.x);
        assert!((red.rect.y - 0.0).abs() < 0.01);
        assert!((red.rect.h - 20.0).abs() < 0.01);
    }

    #[test]
    fn flex_grow_and_shrink_distribute_space() {
        let page = layout_html(
            "<body style='margin:0'>\
             <div style='display:flex; width:400px'>\
             <div style='flex:1; height:10px; background-color:#ff0000'></div>\
             <div style='flex:1; height:10px; background-color:#00ff00'></div>\
             </div>\
             <div style='display:flex; width:200px'>\
             <div style='flex:0 1 150px; height:10px; background-color:#0000ff'></div>\
             <div style='flex:0 1 150px; height:10px; background-color:#ffff00'></div>\
             </div></body>",
            800.0,
        );
        let red = box_with_color(&page, Color::rgb(255, 0, 0));
        let green = box_with_color(&page, Color::rgb(0, 255, 0));
        assert!((red.rect.w - 200.0).abs() < 0.01, "w={}", red.rect.w);
        assert!((green.rect.x - 200.0).abs() < 0.01, "x={}", green.rect.x);
        assert!((green.rect.w - 200.0).abs() < 0.01);
        let blue = box_with_color(&page, Color::rgb(0, 0, 255));
        let yellow = box_with_color(&page, Color::rgb(255, 255, 0));
        assert!((blue.rect.w - 100.0).abs() < 0.01, "w={}", blue.rect.w);
        assert!((yellow.rect.x - 100.0).abs() < 0.01, "x={}", yellow.rect.x);
        assert!((yellow.rect.w - 100.0).abs() < 0.01);
    }

    #[test]
    fn flex_justify_content_and_align_items() {
        let page = layout_html(
            "<body style='margin:0'>\
             <div style='display:flex; width:400px; height:60px; justify-content:space-between; align-items:center; margin-bottom:20px'>\
             <div style='width:100px; height:20px; background-color:#ff0000'></div>\
             <div style='width:100px; height:40px; background-color:#00ff00'></div>\
             </div>\
             <div style='display:flex; width:400px; justify-content:center; gap:20px'>\
             <div style='width:100px; height:10px; background-color:#0000ff'></div>\
             <div style='width:100px; height:10px; background-color:#ffff00'></div>\
             </div></body>",
            800.0,
        );
        let red = box_with_color(&page, Color::rgb(255, 0, 0));
        let green = box_with_color(&page, Color::rgb(0, 255, 0));
        assert!((red.rect.x - 0.0).abs() < 0.01);
        assert!((red.rect.y - 20.0).abs() < 0.01, "y={}", red.rect.y);
        assert!((green.rect.x - 300.0).abs() < 0.01, "x={}", green.rect.x);
        assert!((green.rect.y - 10.0).abs() < 0.01, "y={}", green.rect.y);
        let blue = box_with_color(&page, Color::rgb(0, 0, 255));
        let yellow = box_with_color(&page, Color::rgb(255, 255, 0));
        assert!((blue.rect.x - 90.0).abs() < 0.01, "x={}", blue.rect.x);
        assert!((yellow.rect.x - 210.0).abs() < 0.01, "x={}", yellow.rect.x);
        assert!((blue.rect.y - 80.0).abs() < 0.01, "y={}", blue.rect.y);
    }

    #[test]
    fn flex_column_stacks_and_grows_within_explicit_height() {
        let page = layout_html(
            "<body style='margin:0'>\
             <div style='display:flex; flex-direction:column; height:200px; width:300px'>\
             <div style='flex:1; background-color:#ff0000'></div>\
             <div style='flex:1; background-color:#00ff00'></div>\
             </div></body>",
            800.0,
        );
        let red = box_with_color(&page, Color::rgb(255, 0, 0));
        let green = box_with_color(&page, Color::rgb(0, 255, 0));
        assert!((red.rect.h - 100.0).abs() < 0.01, "h={}", red.rect.h);
        assert!((red.rect.y - 0.0).abs() < 0.01);
        assert!((green.rect.h - 100.0).abs() < 0.01, "h={}", green.rect.h);
        assert!((green.rect.y - 100.0).abs() < 0.01, "y={}", green.rect.y);
    }

    #[test]
    fn flex_column_respects_order_and_alignment() {
        let page = layout_html(
            "<body style='margin:0'>\
             <div style='display:flex; flex-direction:column; width:300px; align-items:center'>\
             <div style='order:2; width:100px; height:30px; background-color:#ff0000'></div>\
             <div style='order:1; width:100px; height:50px; background-color:#00ff00'></div>\
             </div></body>",
            800.0,
        );
        let red = box_with_color(&page, Color::rgb(255, 0, 0));
        let green = box_with_color(&page, Color::rgb(0, 255, 0));
        assert!((green.rect.y - 0.0).abs() < 0.01, "y={}", green.rect.y);
        assert!((red.rect.y - 50.0).abs() < 0.01, "y={}", red.rect.y);
        assert!((green.rect.x - 100.0).abs() < 0.01, "x={}", green.rect.x);
        assert!((red.rect.x - 100.0).abs() < 0.01, "x={}", red.rect.x);
    }

    #[test]
    fn flex_stretch_extends_item_background_to_line_height() {
        let page = layout_html(
            "<body style='margin:0'>\
             <div style='display:flex; width:400px; align-items:stretch'>\
             <div style='height:40px; width:100px; background-color:#ff0000'></div>\
             <div style='width:100px; background-color:#00ff00'></div>\
             </div></body>",
            800.0,
        );
        let green = box_with_color(&page, Color::rgb(0, 255, 0));
        assert!((green.rect.h - 40.0).abs() < 0.01, "h={}", green.rect.h);
    }

    #[test]
    fn flex_page_paints_parent_boxes_before_descendants() {
        let page = layout_html(
            "<!doctype html><html><head><style>\
             * { box-sizing: border-box; }\
             body { margin: 0; background: #050505; color: #e6ecff; font-family: sans-serif; }\
             .nav { display: flex; justify-content: space-between; align-items: center; height: 64px; padding: 0 24px; background: #0d0d12; }\
             .nav .brand { color: #7da7ff; font-weight: 700; }\
             .nav .links { display: flex; gap: 16px; }\
             .nav .links div { width: 80px; height: 24px; background: #9b7dff; }\
             .page { width: 800px; margin: 32px auto; }\
             .cards { display: flex; gap: 24px; }\
             .card { flex: 1; height: 120px; background: #8aefff; }\
             .card.red { background: #ff5555; flex: 2; }\
             .stack { display: flex; flex-direction: column; height: 160px; margin-top: 24px; }\
             .stack .a { flex: 1; background: #ffaa00; }\
             .stack .b { flex: 3; background: #00cc88; }\
             </style></head><body>\
             <div class='nav'><div class='brand'>Arete</div><div class='links'><div></div><div></div><div></div></div></div>\
             <div class='page'><div class='cards'><div class='card red'></div><div class='card'></div></div>\
             <div class='stack'><div class='a'></div><div class='b'></div></div></div></body></html>",
            1192.0,
        );
        let index_of = |color: Color| {
            page.boxes
                .iter()
                .position(|b| b.background == color)
                .unwrap_or_else(|| panic!("missing box {color:?}"))
        };
        let body = page
            .boxes
            .iter()
            .rposition(|b| b.background == Color::rgb(5, 5, 5))
            .expect("body box");
        let nav = index_of(Color::rgb(13, 13, 18));
        let violet = index_of(Color::rgb(155, 125, 255));
        assert_eq!(body, 1, "canvas box is first, body box follows");
        assert!(body < nav && nav < violet, "boxes must paint parent-first");

        assert!((page.boxes[nav].rect.w - 1192.0).abs() < 0.01);
        assert!((page.boxes[nav].rect.h - 64.0).abs() < 0.01);
        let violet_boxes: Vec<_> = page
            .boxes
            .iter()
            .filter(|b| b.background == Color::rgb(155, 125, 255))
            .collect();
        assert_eq!(violet_boxes.len(), 3);
        assert!((violet_boxes[0].rect.x - 896.0).abs() < 0.01);
        assert!((violet_boxes[0].rect.y - 20.0).abs() < 0.01);
        assert!((violet_boxes[2].rect.x - 1088.0).abs() < 0.01);

        let red = box_with_color(&page, Color::rgb(255, 85, 85));
        let cyan = box_with_color(&page, Color::rgb(138, 239, 255));
        assert!((red.rect.x - 196.0).abs() < 0.01, "x={}", red.rect.x);
        assert!((red.rect.w - 517.3333).abs() < 0.02);
        assert!((cyan.rect.x - 737.3333).abs() < 0.02);
        assert!((cyan.rect.w - 258.6667).abs() < 0.02);
        let amber = box_with_color(&page, Color::rgb(255, 170, 0));
        let green = box_with_color(&page, Color::rgb(0, 204, 136));
        assert!((amber.rect.y - 240.0).abs() < 0.01);
        assert!((amber.rect.h - 40.0).abs() < 0.01);
        assert!((green.rect.y - 280.0).abs() < 0.01);
        assert!((green.rect.h - 120.0).abs() < 0.01);
        assert_eq!(page.text_runs.len(), 1);
        assert!((page.text_runs[0].origin.0 - 24.0).abs() < 0.01);
    }

    #[test]
    fn flex_anonymous_text_becomes_a_flex_item() {
        let page = layout_html(
            "<body style='margin:0'>\
             <div style='display:flex; gap:10px; color:#00ff00'>\
             <div style='width:50px; height:10px; background-color:#ff0000'></div> Hello flex</div></body>",
            800.0,
        );
        let red = box_with_color(&page, Color::rgb(255, 0, 0));
        assert!((red.rect.x - 0.0).abs() < 0.01);
        assert_eq!(page.text_runs.len(), 1);
        let text = &page.text_runs[0];
        assert!((text.origin.0 - 60.0).abs() < 0.01, "x={}", text.origin.0);
    }

    #[test]
    fn flex_wrap_breaks_items_into_lines_with_row_gap() {
        let page = layout_html(
            "<body style='margin:0'>\
             <div style='display:flex; flex-wrap:wrap; width:300px; gap:10px 20px'>\
             <div style='width:140px; height:20px; background-color:#ff0000'></div>\
             <div style='width:140px; height:20px; background-color:#00ff00'></div>\
             <div style='width:100px; height:30px; background-color:#0000ff'></div>\
             </div></body>",
            800.0,
        );
        let red = box_with_color(&page, Color::rgb(255, 0, 0));
        let green = box_with_color(&page, Color::rgb(0, 255, 0));
        let blue = box_with_color(&page, Color::rgb(0, 0, 255));
        assert!((red.rect.x - 0.0).abs() < 0.01);
        assert!((red.rect.y - 0.0).abs() < 0.01);
        assert!((green.rect.x - 160.0).abs() < 0.01, "x={}", green.rect.x);
        assert!((green.rect.y - 0.0).abs() < 0.01, "y={}", green.rect.y);
        assert!((blue.rect.x - 0.0).abs() < 0.01, "x={}", blue.rect.x);
        assert!((blue.rect.y - 30.0).abs() < 0.01, "y={}", blue.rect.y);
        assert!((blue.rect.h - 30.0).abs() < 0.01);
    }

    #[test]
    fn flex_wrap_align_content_centers_lines_within_explicit_height() {
        let page = layout_html(
            "<body style='margin:0'>\
             <div style='display:flex; flex-wrap:wrap; width:200px; height:200px; align-content:center; row-gap:10px'>\
             <div style='width:120px; height:20px; background-color:#ff0000'></div>\
             <div style='width:120px; height:20px; background-color:#00ff00'></div>\
             <div style='width:120px; height:40px; background-color:#0000ff'></div>\
             </div></body>",
            800.0,
        );
        let red = box_with_color(&page, Color::rgb(255, 0, 0));
        let green = box_with_color(&page, Color::rgb(0, 255, 0));
        let blue = box_with_color(&page, Color::rgb(0, 0, 255));
        assert!((red.rect.y - 50.0).abs() < 0.01, "y={}", red.rect.y);
        assert!((green.rect.y - 80.0).abs() < 0.01, "y={}", green.rect.y);
        assert!((blue.rect.y - 110.0).abs() < 0.01, "y={}", blue.rect.y);
        assert!((blue.rect.h - 40.0).abs() < 0.01);
    }

    #[test]
    fn flex_wrap_reverse_stacks_lines_from_the_bottom() {
        let page = layout_html(
            "<body style='margin:0'>\
             <div style='display:flex; flex-wrap:wrap-reverse; width:200px; height:100px; align-content:flex-start; row-gap:10px'>\
             <div style='width:120px; height:20px; background-color:#ff0000'></div>\
             <div style='width:120px; height:20px; background-color:#00ff00'></div>\
             </div></body>",
            800.0,
        );
        let red = box_with_color(&page, Color::rgb(255, 0, 0));
        let green = box_with_color(&page, Color::rgb(0, 255, 0));
        assert!((red.rect.y - 80.0).abs() < 0.01, "y={}", red.rect.y);
        assert!((green.rect.y - 50.0).abs() < 0.01, "y={}", green.rect.y);
    }

    #[test]
    fn flex_items_clamp_width_by_min_and_max_width() {
        let page = layout_html(
            "<body style='margin:0'>\
             <div style='display:flex; width:400px'>\
             <div style='flex:1 1 0; max-width:100px; height:20px; background-color:#ff0000'></div>\
             <div style='flex:0 0 50px; min-width:120px; height:20px; background-color:#00ff00'></div>\
             <div style='flex:0 0 100px; max-width:60px; height:20px; background-color:#0000ff'></div>\
             <div style='width:50px; height:20px; background-color:#ffff00'></div>\
             </div></body>",
            800.0,
        );
        let red = box_with_color(&page, Color::rgb(255, 0, 0));
        let green = box_with_color(&page, Color::rgb(0, 255, 0));
        let blue = box_with_color(&page, Color::rgb(0, 0, 255));
        let yellow = box_with_color(&page, Color::rgb(255, 255, 0));
        assert!((red.rect.x - 0.0).abs() < 0.01, "x={}", red.rect.x);
        assert!((red.rect.w - 100.0).abs() < 0.01, "w={}", red.rect.w);
        assert!((green.rect.x - 100.0).abs() < 0.01, "x={}", green.rect.x);
        assert!((green.rect.w - 120.0).abs() < 0.01, "w={}", green.rect.w);
        assert!((blue.rect.x - 220.0).abs() < 0.01, "x={}", blue.rect.x);
        assert!((blue.rect.w - 60.0).abs() < 0.01, "w={}", blue.rect.w);
        assert!((yellow.rect.x - 280.0).abs() < 0.01, "x={}", yellow.rect.x);
        assert!((yellow.rect.w - 50.0).abs() < 0.01, "w={}", yellow.rect.w);
    }

    #[test]
    fn flex_column_clamps_height_by_min_and_max_height() {
        let page = layout_html(
            "<body style='margin:0'>\
             <div style='display:flex; flex-direction:column; width:100px; height:200px'>\
             <div style='flex:1 1 0; max-height:30px; background-color:#ff0000'></div>\
             <div style='flex:1 1 0; min-height:80px; background-color:#00ff00'></div>\
             <div style='flex:0 0 40px; background-color:#0000ff'></div>\
             </div></body>",
            800.0,
        );
        let red = box_with_color(&page, Color::rgb(255, 0, 0));
        let green = box_with_color(&page, Color::rgb(0, 255, 0));
        let blue = box_with_color(&page, Color::rgb(0, 0, 255));
        assert!((red.rect.y - 0.0).abs() < 0.01, "y={}", red.rect.y);
        assert!((red.rect.h - 30.0).abs() < 0.01, "h={}", red.rect.h);
        assert!((green.rect.y - 30.0).abs() < 0.01, "y={}", green.rect.y);
        assert!((green.rect.h - 130.0).abs() < 0.01, "h={}", green.rect.h);
        assert!((blue.rect.y - 160.0).abs() < 0.01, "y={}", blue.rect.y);
        assert!((blue.rect.h - 40.0).abs() < 0.01, "h={}", blue.rect.h);
    }

    #[test]
    fn block_min_and_max_sizes_honour_box_sizing() {
        let page = layout_html(
            "<body style='margin:0'>\
             <div style='width:50px; min-width:120px; height:50px; max-height:30px; background-color:#ff0000'></div>\
             <div style='box-sizing:border-box; padding:10px; width:50px; min-width:120px; height:10px; min-height:80px; background-color:#00ff00'></div>\
             <div style='box-sizing:border-box; padding:10px; width:300px; max-width:200px; height:100px; max-height:50px; background-color:#0000ff'></div>\
             </body>",
            800.0,
        );
        let red = box_with_color(&page, Color::rgb(255, 0, 0));
        let green = box_with_color(&page, Color::rgb(0, 255, 0));
        let blue = box_with_color(&page, Color::rgb(0, 0, 255));
        assert!((red.rect.w - 120.0).abs() < 0.01, "w={}", red.rect.w);
        assert!((red.rect.h - 30.0).abs() < 0.01, "h={}", red.rect.h);
        assert!((green.rect.w - 120.0).abs() < 0.01, "w={}", green.rect.w);
        assert!((green.rect.h - 80.0).abs() < 0.01, "h={}", green.rect.h);
        assert!((blue.rect.w - 200.0).abs() < 0.01, "w={}", blue.rect.w);
        assert!((blue.rect.h - 50.0).abs() < 0.01, "h={}", blue.rect.h);
    }
}
