//! Arete CSS: stylesheet parsing, media queries, cascade and computed styles.
//!
//! Implemented subset: rule parsing, selector lists, descendant/child
//! combinators, class/id/type/attribute selectors, specificity ordering,
//! `!important`, inline `style` attributes, inheritance for inherited text
//! properties, simple `@media` width conditions, and the box/text properties
//! listed in `apply_style_declaration`/`apply_box_declaration`.
//! See docs/WEB_COMPATIBILITY.md for the supported subset.

mod conditions;
mod responsive;
pub mod selector;
mod typography;
pub mod values;

use std::sync::{Arc, OnceLock};

use arete_dom::{Document, NodeData, NodeId};
use arete_types::{Color, Dim, Edges};

pub use selector::{Selector, Specificity};
pub use values::{Length, parse_color, parse_number};

#[derive(Debug, Clone, PartialEq)]
pub struct Declaration {
    pub name: String,
    pub value: String,
    pub important: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MediaCondition {
    Screen,
    All,
    MinWidth(f32),
    MaxWidth(f32),
    MinHeight(f32),
    MaxHeight(f32),
    Landscape(bool),
    Any(Vec<MediaList>),
    Both(Box<(MediaCondition, MediaCondition)>),
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaList {
    pub conditions: Vec<MediaCondition>,
}

impl MediaList {
    pub fn matches(&self, viewport_width: f32) -> bool {
        self.matches_size(viewport_width, f32::NAN)
    }

    pub fn matches_size(&self, viewport_width: f32, height: f32) -> bool {
        self.conditions
            .iter()
            .all(|c| c.test(viewport_width, height))
    }
}
impl MediaCondition {
    fn test(&self, viewport_width: f32, height: f32) -> bool {
        match self {
            MediaCondition::Both(pair) => {
                pair.0.test(viewport_width, height) && pair.1.test(viewport_width, height)
            }
            MediaCondition::Any(queries) => queries
                .iter()
                .any(|q| q.matches_size(viewport_width, height)),
            MediaCondition::MinHeight(h) => height >= *h,
            MediaCondition::MaxHeight(h) => height <= *h,
            MediaCondition::Landscape(horizontal) => {
                height.is_finite() && (viewport_width > height) == *horizontal
            }
            MediaCondition::Screen | MediaCondition::All => true,
            MediaCondition::MinWidth(w) => viewport_width >= *w,
            MediaCondition::MaxWidth(w) => viewport_width <= *w,
            MediaCondition::Unknown => false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
    pub media: MediaList,
}

#[derive(Debug, Clone, Default)]
pub struct Stylesheet {
    pub media: MediaList,
    pub rules: Arc<[Rule]>,
}

/// Parse a stylesheet (including `@media` blocks and comments).
pub fn parse_stylesheet(text: &str) -> Stylesheet {
    let cleaned = strip_comments(text);
    let mut rules = Vec::new();
    parse_rule_list(&cleaned, MediaList::default(), &mut rules, 0);
    Stylesheet {
        rules: rules.into(),
        media: MediaList::default(),
    }
}

// CSS structural delimiters are ASCII. Scan byte slices without allocating a
// Vec<char> or copying every nested rule. Ignore escaped and quoted delimiters.
fn structural(bytes: &[u8], i: &mut usize) -> Option<u8> {
    let mut quote = None;
    while let Some(&c) = bytes.get(*i) {
        *i += 1;
        match c {
            b'\\' => *i = (*i + 1).min(bytes.len()),
            _ if quote == Some(c) => quote = None,
            _ if quote.is_some() => {}
            b'\'' | b'"' => quote = Some(c),
            _ => return Some(c),
        }
    }
    None
}

fn strip_comments(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains("/*") {
        return text.into();
    }
    let mut out = String::with_capacity(text.len());
    let (mut i, mut start) = (0, 0);
    let bytes = text.as_bytes();
    while let Some(c) = structural(bytes, &mut i) {
        if c == b'/' && bytes.get(i) == Some(&b'*') {
            out.push_str(&text[start..i - 1]);
            out.push(' ');
            i += 1;
            i = text[i..].find("*/").map_or(text.len(), |at| i + at + 2);
            start = i;
        }
    }
    out.push_str(&text[start..]);
    out.into()
}

fn parse_rule_list(text: &str, media: MediaList, rules: &mut Vec<Rule>, level: u8) {
    if level > 16 {
        return;
    }
    let bytes = text.as_bytes();
    let mut i = 0;
    'rules: while i < bytes.len() {
        let start = i;
        let mut parens = 0usize;
        loop {
            let Some(c) = structural(bytes, &mut i) else {
                break 'rules;
            };
            match c {
                b'(' | b'[' => parens += 1,
                b')' | b']' => parens = parens.saturating_sub(1),
                b'{' if parens == 0 => break,
                b';' | b'}' if parens == 0 => continue 'rules,
                _ => {}
            }
        }
        let prelude = text[start..i - 1].trim();
        let content = i;
        let mut depth = 1usize;
        while let Some(c) = structural(bytes, &mut i) {
            match c {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        let body = &text[content..i - usize::from(depth == 0)];
        if prelude.starts_with('@') {
            let lower = prelude.to_ascii_lowercase();
            if let Some(cond_text) = lower.strip_prefix("@media") {
                let mut combined = media.clone();
                combined
                    .conditions
                    .extend(parse_media_list(cond_text).conditions);
                parse_rule_list(body, combined, rules, level + 1);
            } else if lower.starts_with("@layer ")
                || lower == "@layer"
                || lower
                    .strip_prefix("@supports")
                    .is_some_and(|s| conditions::supports(s, 0) == Some(true))
            {
                parse_rule_list(body, media.clone(), rules, level + 1);
            }
        } else {
            let selectors = selector::parse_selector_list(prelude);
            if !selectors.is_empty() {
                let declarations = parse_declarations(body);
                if !declarations.is_empty() {
                    rules.push(Rule {
                        selectors,
                        declarations,
                        media: media.clone(),
                    });
                }
            }
        }
    }
}

/// Evaluate an absolute or viewport-relative source size for an HTML image.
pub fn image_slot(value: &str, width: f32, height: f32) -> Option<f32> {
    if value.contains('%') {
        return None;
    }
    responsive::size(value, 16., 16., (width, height), 0)?
        .px()
        .filter(|v| v.is_finite() && *v > 0.)
}

pub fn parse_media_list(text: &str) -> MediaList {
    if text.trim().is_empty() {
        return MediaList::default();
    }
    let parts = selector::split_top_level(text, ',');
    if parts.len() > 1 {
        return MediaList {
            conditions: vec![MediaCondition::Any(
                parts.into_iter().map(parse_media_query).collect(),
            )],
        };
    }
    parse_media_query(text)
}

fn parse_media_query(text: &str) -> MediaList {
    use MediaCondition::*;
    let lower = text.to_ascii_lowercase();
    let compact = lower
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(")and", ") and")
        .replace("and(", "and (");
    let conditions = compact
        .split(" and ")
        .map(|part| {
            let part = part.trim();
            if matches!(part, "screen" | "only screen" | "all") {
                return Screen;
            }
            let Some(expr) = part.strip_prefix('(').and_then(|s| s.strip_suffix(')')) else {
                return Unknown;
            };
            let expr = expr.trim();
            if expr.contains(['<', '>', '=']) {
                return conditions::range(expr).unwrap_or(Unknown);
            }
            let Some((key, value)) = expr.split_once(':') else {
                return Unknown;
            };
            let value = value.trim();
            match key.trim() {
                "width" | "height" => {
                    conditions::range(&format!("{}={value}", key.trim())).unwrap_or(Unknown)
                }
                "min-width" => parse_px(value).map(MinWidth).unwrap_or(Unknown),
                "max-width" => parse_px(value).map(MaxWidth).unwrap_or(Unknown),
                "min-height" => parse_px(value).map(MinHeight).unwrap_or(Unknown),
                "max-height" => parse_px(value).map(MaxHeight).unwrap_or(Unknown),
                "orientation" if value == "landscape" => Landscape(true),
                "orientation" if value == "portrait" => Landscape(false),
                _ => Unknown,
            }
        })
        .collect();
    MediaList { conditions }
}

fn parse_px(text: &str) -> Option<f32> {
    let t = text.trim();
    Length::parse(t)
        .and_then(|l| l.resolve(16., 16., None))
        .or_else(|| parse_number(t))
}

/// Parse a declaration block body (`prop: value; ...`).
pub fn parse_declarations(body: &str) -> Vec<Declaration> {
    let mut out = Vec::new();
    for part in selector::split_top_level(body, ';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some(colon) = part.find(':') else {
            continue;
        };
        let raw_name = part[..colon].trim();
        if raw_name.is_empty() {
            continue;
        }
        // Custom property names are case-sensitive; standard properties are not.
        let name = if raw_name.starts_with("--") {
            raw_name.to_string()
        } else {
            let lower = raw_name.to_ascii_lowercase();
            // Logical properties in the engine's horizontal LTR writing mode.
            match lower.as_str() {
                "inline-size" => "width",
                "block-size" => "height",
                "min-inline-size" => "min-width",
                "min-block-size" => "min-height",
                "max-inline-size" => "max-width",
                "max-block-size" => "max-height",
                "margin-inline-start" => "margin-left",
                "margin-inline-end" => "margin-right",
                "margin-block-start" => "margin-top",
                "margin-block-end" => "margin-bottom",
                "padding-inline-start" => "padding-left",
                "padding-inline-end" => "padding-right",
                "padding-block-start" => "padding-top",
                "padding-block-end" => "padding-bottom",
                _ => &lower,
            }
            .to_owned()
        };
        let mut value = part[colon + 1..].trim().to_string();
        let mut important = false;
        let lower = value.to_ascii_lowercase();
        if lower.ends_with("!important") {
            important = true;
            value = value[..value.len() - "!important".len()].trim().to_string();
        }
        if value.is_empty() {
            continue;
        }
        out.push(Declaration {
            name,
            value,
            important,
        });
    }
    out
}

/// The default user-agent stylesheet used for web documents.
pub fn ua_stylesheet() -> &'static Stylesheet {
    static UA: OnceLock<Stylesheet> = OnceLock::new();
    UA.get_or_init(|| parse_stylesheet(UA_CSS))
}

const UA_CSS: &str = r#"
html { display: block; color: #1a1a1a; line-height: 1.4; }
head, title, meta, link, style, script, noscript, template { display: none; }
[hidden], input[type=hidden] { display: none !important; }
body { display: block; margin: 8px; }
center { display:block; text-align:center; }
center table { margin-left:auto; margin-right:auto; }
div, p, section, article, aside, header, footer, main, nav, ul, ol, li, dl, dt, dd,
blockquote, pre, table, thead, tbody, tfoot, tr, td, th, form, fieldset, legend, hr,
h1, h2, h3, h4, h5, h6, address, figure, figcaption, details, summary { display: block; }
span, a, b, strong, i, em, u, s, small, big, code, kbd, samp, label, button, input,
textarea, select, img, br, sub, sup, mark, time, abbr { display: inline; }
img, svg, audio, video { display: inline-block; max-width: 100%; }
input, button, textarea, select { display: inline-block; text-align: left; box-sizing: border-box; width: 230px; max-width: 100%; padding: 6px 10px; margin: 4px 0; color: #211b17; background: white; border: 1px solid #9d9087; border-radius: 5px; }
button, input[type=submit], input[type=button] { width: 136px; text-align: center; background: #f0ece9; }
input[type=checkbox], input[type=radio] { width: 34px; }
p { margin: 16px 0; }
h1 { font-size: 32px; font-weight: bold; margin: 21px 0; }
h2 { font-size: 24px; font-weight: bold; margin: 19px 0; }
h3 { font-size: 19px; font-weight: bold; margin: 18px 0; }
h4 { font-size: 16px; font-weight: bold; margin: 21px 0; }
h5 { font-size: 13px; font-weight: bold; margin: 22px 0; }
h6 { font-size: 11px; font-weight: bold; margin: 24px 0; }
ul, ol { margin: 16px 0; padding-left: 40px; }
a { color: #0b57d0; text-decoration: underline; }
strong, b { font-weight: bold; }
em, i { font-style: italic; }
code, pre, kbd, samp { font-family: monospace; }
pre { background-color: #f4f4f4; padding: 12px; white-space: pre; margin: 16px 0; }
blockquote { margin: 16px 40px; }
hr { margin: 8px 0; border-top: 1px solid #cccccc; }
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    Block,
    Inline,
    Flex,
    Grid,
    None,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Position {
    #[default]
    Static,
    Relative,
    Absolute,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum BackgroundSize {
    #[default]
    Auto,
    Cover,
    Contain,
    Width(Dim),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ObjectFit {
    #[default]
    Fill,
    Contain,
    Cover,
    None,
    ScaleDown,
}

pub fn background_url(value: &str) -> Option<&str> {
    let (_, rest) = value.split_once("url(")?;
    let url = rest.split_once(')')?.0.trim().trim_matches(['"', '\'']);
    (!url.is_empty() && !url.starts_with('#') && url.len() <= 8192).then_some(url)
}

#[derive(Debug, Clone, Copy)]
pub enum Track {
    Fixed(Dim),
    Fraction(f32),
    AutoFit(f32),
    AutoFill(f32),
}

#[derive(Debug, Default, Clone, Copy)]
pub enum GridLine {
    #[default]
    Auto,
    Line(i16),
    Span(u16),
}

impl GridLine {
    fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split_ascii_whitespace();
        let line = match parts.next()? {
            "auto" => Self::Auto,
            "span" => Self::Span(parts.next()?.parse().ok().filter(|&n| n > 0)?),
            number => Self::Line(number.parse().ok().filter(|&n| n != 0)?),
        };
        parts.next().is_none().then_some(line)
    }
}

fn grid_columns(value: &str) -> Option<Vec<Track>> {
    let mut value = value.trim();
    let mut count = 1;
    if let Some(args) = value
        .strip_prefix("repeat(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let (repeat, inner) = args.split_once(',')?;
        value = inner.trim();
        if matches!(repeat.trim(), "auto-fit" | "auto-fill") {
            let (min, _) = value.strip_prefix("minmax(")?.split_once(',')?;
            let minimum = parse_px(min.trim())?.max(1.);
            return Some(vec![if repeat.trim() == "auto-fit" {
                Track::AutoFit(minimum)
            } else {
                Track::AutoFill(minimum)
            }]);
        }
        count = repeat.trim().parse::<usize>().ok()?.clamp(1, 64);
    }
    let clean = value.replace(", ", ",");
    let mut tracks = Vec::new();
    for part in clean.split_ascii_whitespace().take(64) {
        let size = part
            .strip_prefix("minmax(")
            .and_then(|v| v.strip_suffix(')'))
            .and_then(|v| v.split_once(','))
            .map_or(part, |(_, v)| v);
        tracks.push(if let Some(fr) = size.strip_suffix("fr") {
            Track::Fraction(parse_number(fr)?.max(0.0))
        } else if size == "auto" {
            Track::Fraction(1.0)
        } else if let Some(pct) = size.strip_suffix('%') {
            Track::Fixed(Dim::Percent(parse_number(pct)?.max(0.0)))
        } else {
            Track::Fixed(Dim::Px(parse_px(size)?.max(0.0)))
        });
    }
    Some(
        tracks
            .iter()
            .copied()
            .cycle()
            .take((tracks.len() * count).min(64))
            .collect(),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexDirection {
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexWrap {
    NoWrap,
    Wrap,
    WrapReverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignContent {
    Stretch,
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JustifyContent {
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignItems {
    Stretch,
    FlexStart,
    Center,
    FlexEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxSizing {
    ContentBox,
    BorderBox,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontFamilyKind {
    Sans,
    Serif,
    Mono,
    Inter,
    Bodoni,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhiteSpace {
    Normal,
    Pre,
    PreWrap,
    PreLine,
    NoWrap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderStyle {
    None,
    Solid,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineHeight {
    Normal,
    Number(f32),
    Px(f32),
}

impl LineHeight {
    pub fn resolve(self, font_size: f32) -> f32 {
        match self {
            LineHeight::Normal => font_size * 1.2,
            LineHeight::Number(n) => font_size * n,
            LineHeight::Px(px) => px,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct EdgesDim {
    pub top: Dim,
    pub right: Dim,
    pub bottom: Dim,
    pub left: Dim,
}

impl EdgesDim {
    pub fn resolve(&self, basis: f32) -> Edges {
        Edges {
            top: self.top.resolve(basis),
            right: self.right.resolve(basis),
            bottom: self.bottom.resolve(basis),
            left: self.left.resolve(basis),
        }
    }

    pub fn is_zero(&self) -> bool {
        self.top.resolve(0.0) == 0.0
            && self.right.resolve(0.0) == 0.0
            && self.bottom.resolve(0.0) == 0.0
            && self.left.resolve(0.0) == 0.0
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Border {
    pub width: Edges,
    pub color: Color,
    pub style: BorderStyle,
}

impl Default for Border {
    fn default() -> Self {
        Self {
            width: Edges::ZERO,
            color: Color::rgb(0, 0, 0),
            style: BorderStyle::None,
        }
    }
}

impl Border {
    pub fn visible_widths(&self) -> Edges {
        match self.style {
            BorderStyle::None => Edges::ZERO,
            BorderStyle::Solid => self.width,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ComputedStyle {
    pub display: Display,
    pub inline_box: bool,
    pub position: Position,
    pub inset: [Option<Dim>; 4],
    clipped: bool,
    pub clip_vertical: bool,
    invisible: bool,
    pub box_sizing: BoxSizing,
    pub color: Color,
    /// Resolved CSS custom properties declared or inherited by this element.
    pub custom_props: std::sync::Arc<Vec<(String, String)>>,
    pub grid_columns: Vec<Track>,
    pub grid_column: [GridLine; 2],
    pub aspect_ratio: Option<f32>,
    pub object_fit: ObjectFit,
    pub background_color: Color,
    pub background_image: Option<Arc<str>>,
    pub background_position: [Dim; 2],
    pub background_size: BackgroundSize,
    pub offscreen_text: bool,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub font_family: FontFamilyKind,
    pub line_height: LineHeight,
    pub text_align: TextAlign,
    pub underline: bool,
    pub line_through: bool,
    pub margin: EdgesDim,
    /// `true` for `margin-{top,right,bottom,left}: auto`, in T/R/B/L order.
    pub margin_auto: [bool; 4],
    pub padding: EdgesDim,
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub justify_content: JustifyContent,
    pub align_content: AlignContent,
    pub align_items: AlignItems,
    pub justify_items: AlignItems,
    pub justify_self: Option<AlignItems>,
    /// `align-self`; `None` is `auto` (defer to the container's `align-items`).
    pub align_self: Option<AlignItems>,
    pub row_gap: Dim,
    pub column_gap: Dim,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    /// `None` is `flex-basis: auto` (use width/height or content size).
    pub flex_basis: Option<Dim>,
    pub order: i32,
    pub border: Border,
    pub width: Option<Dim>,
    pub height: Option<Dim>,
    pub min_width: Option<Dim>,
    pub max_width: Option<Dim>,
    pub min_height: Option<Dim>,
    pub max_height: Option<Dim>,
    pub border_radius: f32,
    pub white_space: WhiteSpace,
}

impl ComputedStyle {
    pub fn initial() -> Self {
        Self {
            display: Display::Inline,
            inline_box: false,
            position: Position::Static,
            inset: [None; 4],
            clipped: false,
            clip_vertical: false,
            invisible: false,
            box_sizing: BoxSizing::ContentBox,
            color: Color::rgb(0, 0, 0),
            custom_props: Default::default(),
            grid_columns: Vec::new(),
            grid_column: [GridLine::Auto; 2],
            aspect_ratio: None,
            object_fit: ObjectFit::Fill,
            background_color: Color::TRANSPARENT,
            background_image: None,
            background_position: [Dim::ZERO; 2],
            background_size: BackgroundSize::Auto,
            offscreen_text: false,
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            font_family: FontFamilyKind::Sans,
            line_height: LineHeight::Normal,
            text_align: TextAlign::Left,
            underline: false,
            line_through: false,
            margin: EdgesDim::default(),
            margin_auto: [false; 4],
            padding: EdgesDim::default(),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            justify_content: JustifyContent::FlexStart,
            align_content: AlignContent::Stretch,
            align_items: AlignItems::Stretch,
            justify_items: AlignItems::Stretch,
            justify_self: None,
            align_self: None,
            row_gap: Dim::ZERO,
            column_gap: Dim::ZERO,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: None,
            order: 0,
            border: Border::default(),
            width: None,
            height: None,
            min_width: None,
            max_width: None,
            min_height: None,
            max_height: None,
            border_radius: 0.0,
            white_space: WhiteSpace::Normal,
        }
    }

    /// Create a style inheriting the inherited properties from `parent`.
    pub fn inherit_from(parent: &ComputedStyle) -> Self {
        let mut s = Self::initial();
        s.color = parent.color;
        s.font_size = parent.font_size;
        s.font_weight = parent.font_weight;
        s.italic = parent.italic;
        s.font_family = parent.font_family;
        s.line_height = parent.line_height;
        s.text_align = parent.text_align;
        s.white_space = parent.white_space;
        s.custom_props = parent.custom_props.clone();
        s
    }

    pub fn resolved_line_height(&self) -> f32 {
        self.line_height.resolve(self.font_size)
    }
}

#[derive(Debug, Clone, Default)]
pub struct ComputedStyles {
    pub map: Vec<Option<ComputedStyle>>,
}

impl ComputedStyles {
    pub fn get(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.map.get(id.0).and_then(|s| s.as_ref())
    }
}

/// One author stylesheet reference in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetSource {
    /// `<style>` element contents.
    Inline(String),
    /// `<link rel="stylesheet" href=...>`, with the raw `href` attribute.
    External(String),
}

/// Collect author stylesheet references (`<style>` and
/// `<link rel="stylesheet">`) in document order. External hrefs are returned
/// unresolved; callers resolve them against the document URL and load them.
pub fn collect_sheet_sources(doc: &Document) -> Vec<SheetSource> {
    sheet_inputs(doc).into_iter().map(|(s, _)| s).collect()
}

pub fn sheet_inputs(doc: &Document) -> Vec<(SheetSource, MediaList)> {
    let mut sources = Vec::new();
    for id in doc.descendants(doc.root()) {
        if !matches!(doc.element_name(id), Some("style" | "link"))
            || doc.attr(id, "disabled").is_some()
            || doc
                .attr(id, "type")
                .is_some_and(|s| !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case("text/css"))
            || doc
                .ancestors(id)
                .iter()
                .any(|&a| doc.element_name(a) == Some("template"))
        {
            continue;
        }
        let condition = doc.attr(id, "media").unwrap_or_default().trim();
        if condition.eq_ignore_ascii_case("print") || condition.eq_ignore_ascii_case("only print") {
            continue;
        }
        let media = parse_media_list(condition);
        match doc.element_name(id) {
            Some("style") => {
                let text = doc.text_content(id);
                if !text.trim().is_empty() {
                    sources.push((SheetSource::Inline(text), media));
                }
            }
            Some("link") => {
                let rel = doc.attr(id, "rel").unwrap_or("");
                let is_stylesheet = rel
                    .split_ascii_whitespace()
                    .any(|token| token.eq_ignore_ascii_case("stylesheet"));
                if is_stylesheet
                    && !rel
                        .split_ascii_whitespace()
                        .any(|s| s.eq_ignore_ascii_case("alternate"))
                    && let Some(href) = doc.attr(id, "href")
                    && !href.trim().is_empty()
                {
                    sources.push((SheetSource::External(href.trim().to_string()), media));
                }
            }
            _ => {}
        }
    }
    sources
}

/// Compute styles for every element in the document, loading external
/// stylesheets through `resolve` (returning the stylesheet text for a
/// resolved URL). Unresolved or missing sheets are skipped; inline `<style>`
/// and external sheets keep document order so the cascade is correct.
pub fn compute_document_with_resolver<F>(
    doc: &Document,
    viewport_width: f32,
    resolve: F,
) -> ComputedStyles
where
    F: Fn(&str) -> Option<String>,
{
    let mut sheets = Vec::new();
    for (source, media) in sheet_inputs(doc) {
        let text = match source {
            SheetSource::Inline(t) => t,
            SheetSource::External(href) => {
                let Some(t) = resolve(&href) else {
                    continue;
                };
                t
            }
        };
        sheets.push(Stylesheet {
            media,
            ..parse_stylesheet(&text)
        });
    }
    compute_document(doc, &sheets, viewport_width)
}

/// Compute styles for every element in the document.
pub fn compute_document(
    doc: &Document,
    author_sheets: &[Stylesheet],
    viewport_width: f32,
) -> ComputedStyles {
    compute_for_viewport(doc, author_sheets, viewport_width, f32::NAN)
}

/// Dimensions are CSS pixels, after application zoom and display scaling.
pub fn compute_for_viewport(
    doc: &Document,
    author_sheets: &[Stylesheet],
    viewport_width: f32,
    height: f32,
) -> ComputedStyles {
    cascade(doc, author_sheets, viewport_width, height, false)
}

/// A user-selected fallback for pages with unsupported or broken CSS.
/// Ignore both inline declarations and author sheets, retaining HTML semantics.
pub fn simple_view(doc: &Document, width: f32, height: f32) -> ComputedStyles {
    static BASE: OnceLock<Stylesheet> = OnceLock::new();
    let base=BASE.get_or_init(||parse_stylesheet("body {margin:24px auto; padding:0 76px; max-width:760px; line-height:1.55; font-size:17px} pre {white-space:normal} li {margin-bottom:8px}"));
    cascade(doc, std::slice::from_ref(base), width, height, true)
}

fn cascade(
    doc: &Document,
    author_sheets: &[Stylesheet],
    viewport_width: f32,
    height: f32,
    simple: bool,
) -> ComputedStyles {
    let ua = ua_stylesheet();
    let mut sheets = RuleIndex {
        simple,
        viewport: (viewport_width, height),
        ..Default::default()
    };
    for rule in std::iter::once(ua)
        .chain(author_sheets)
        .filter(|s| s.media.matches_size(viewport_width, height))
        .flat_map(|s| s.rules.iter())
    {
        if rule.media.matches_size(viewport_width, height) {
            sheets.insert(rule);
        }
    }
    let mut map: Vec<Option<ComputedStyle>> = vec![None; doc.node_count()];
    compute_subtree(doc, &sheets, doc.root(), None, 16.0, &mut map);
    ComputedStyles { map }
}

/// Collect `<style>` element contents from the document, in document order.
pub fn collect_style_sheets(doc: &Document) -> Vec<Stylesheet> {
    let mut sheets = Vec::new();
    for (source, media) in sheet_inputs(doc) {
        if let SheetSource::Inline(text) = source {
            sheets.push(Stylesheet {
                media,
                ..parse_stylesheet(&text)
            });
        }
    }
    sheets
}

/// Resolve plain dimension tokens after custom-property substitution. Keep
/// percentages for the layout phase where the containing block is known.
fn viewport_lengths(value: &str, (w, h): (f32, f32)) -> Option<String> {
    if !value.contains(['v', 'V']) || value.contains(['(', '"', '\'']) {
        return None;
    }
    let mut changed = false;
    let mut out = String::new();
    for token in value.split_ascii_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        if let Some(index) = token.find(|c: char| c.is_ascii_alphabetic())
            && let Ok(n) = token[..index].parse::<f32>()
        {
            let unit = token[index..].to_ascii_lowercase();
            let base = match unit.as_str() {
                "vw" | "dvw" | "svw" | "lvw" | "vi" => w,
                "vh" | "dvh" | "svh" | "lvh" | "vb" => h,
                "vmin" if h.is_finite() => w.min(h),
                "vmax" if h.is_finite() => w.max(h),
                _ => f32::NAN,
            };
            let px = n * base / 100.;
            if px.is_finite() {
                out.push_str(&format!("{px}px"));
                changed = true;
                continue;
            }
        }
        out.push_str(token);
    }
    changed.then_some(out)
}

fn compute_subtree(
    doc: &Document,
    sheets: &RuleIndex<'_>,
    node: NodeId,
    parent: Option<&ComputedStyle>,
    root_font: f32,
    map: &mut [Option<ComputedStyle>],
) {
    for &child in doc.children(node) {
        match &doc.node(child).data {
            NodeData::Element(_) => {
                let mut style = match parent {
                    Some(p) => ComputedStyle::inherit_from(p),
                    None => ComputedStyle::initial(),
                };
                // HTML presentation hints precede the author cascade.
                if !sheets.simple {
                    let tag = doc.element_name(child).unwrap_or_default();
                    if matches!(
                        tag,
                        "div"
                            | "p"
                            | "td"
                            | "th"
                            | "tr"
                            | "thead"
                            | "tbody"
                            | "tfoot"
                            | "h1"
                            | "h2"
                            | "h3"
                            | "h4"
                            | "h5"
                            | "h6"
                    ) && let Some(a) = doc.attr(child, "align")
                    {
                        style.text_align = match a.trim().to_ascii_lowercase().as_str() {
                            "center" | "middle" => TextAlign::Center,
                            "right" => TextAlign::Right,
                            "left" => TextAlign::Left,
                            _ => style.text_align,
                        };
                    }
                    if matches!(tag, "table" | "td" | "th" | "tr") {
                        for (name, slot) in
                            [("width", &mut style.width), ("height", &mut style.height)]
                        {
                            if let Some(raw) = doc.attr(child, name).map(str::trim) {
                                let percent = raw.ends_with('%');
                                let n = raw
                                    .strip_suffix('%')
                                    .or_else(|| raw.strip_suffix("px"))
                                    .unwrap_or(raw);
                                if let Ok(n) = n.trim().parse::<f32>()
                                    && n.is_finite()
                                    && n > 0.
                                {
                                    *slot = Some(if percent {
                                        Dim::Percent(n.min(1000.))
                                    } else {
                                        Dim::Px(n.min(32768.))
                                    });
                                }
                            }
                        }
                        if tag == "table"
                            && doc
                                .attr(child, "align")
                                .is_some_and(|v| v.eq_ignore_ascii_case("center"))
                        {
                            style.margin_auto = [false, true, false, true];
                        }
                    }
                }
                let parent_font = parent.map(|p| p.font_size).unwrap_or(16.0);
                let mut decls = gather_declarations(doc, sheets, child);
                decls.sort_by_key(|d| (d.important as u8, d.inline as u8, d.specificity, d.order));

                // CSS custom properties cascade first; inherited resolved values
                // already live in `style.custom_props`.
                let mut own_custom: Vec<(String, String)> = Vec::new();
                for d in &decls {
                    if !d.decl.name.starts_with("--") {
                        continue;
                    }
                    let name = d.decl.name.clone();
                    let value = d.decl.value.trim().to_string();
                    if let Some(slot) = own_custom.iter_mut().find(|(n, _)| *n == name) {
                        slot.1 = value;
                    } else {
                        own_custom.push((name, value));
                    }
                }
                if !own_custom.is_empty() {
                    let mut raw = (*style.custom_props).clone();
                    for (name, value) in &own_custom {
                        if let Some(slot) = raw.iter_mut().find(|(n, _)| n == name) {
                            slot.1 = value.clone();
                        } else {
                            raw.push((name.clone(), value.clone()));
                        }
                    }
                    for (name, value) in &own_custom {
                        let resolved =
                            resolve_css_vars(value, &raw, 0).unwrap_or_else(|| value.clone());
                        let props = std::sync::Arc::make_mut(&mut style.custom_props);
                        if let Some(slot) = props.iter_mut().find(|(n, _)| n == name) {
                            slot.1 = resolved;
                        } else {
                            props.push((name.clone(), resolved));
                        }
                    }
                }

                // Substitute var() against this element's custom properties;
                // declarations with an unresolvable reference are dropped.
                let decls: Vec<MatchedDecl> = decls
                    .into_iter()
                    .filter(|d| !d.decl.name.starts_with("--"))
                    .filter_map(|mut d| {
                        if d.decl.value.len() > 65536 {
                            return None;
                        }
                        if d.decl
                            .value
                            .as_bytes()
                            .windows(4)
                            .any(|w| w.eq_ignore_ascii_case(b"var("))
                        {
                            d.decl.value = resolve_css_vars(&d.decl.value, &style.custom_props, 0)?;
                        }
                        if (is_box_property(&d.decl.name)
                            || matches!(
                                d.decl.name.as_str(),
                                "font-size" | "line-height" | "gap" | "flex" | "flex-basis"
                            ))
                            && let Some(resolved) = viewport_lengths(&d.decl.value, sheets.viewport)
                        {
                            d.decl.value = resolved;
                        }
                        Some(d)
                    })
                    .collect();

                let decls = typography::expand(decls);
                // Pass 1: font-size first so em-based values resolve correctly.
                for d in decls.iter().filter(|d| d.decl.name == "font-size") {
                    apply_style_declaration(
                        &mut style,
                        &d.decl,
                        parent_font,
                        root_font,
                        sheets.viewport,
                    );
                }
                // Pass 2: remaining non-box declarations in cascade order.
                for d in decls
                    .iter()
                    .filter(|d| d.decl.name != "font-size" && !is_box_property(&d.decl.name))
                {
                    apply_style_declaration(
                        &mut style,
                        &d.decl,
                        parent_font,
                        root_font,
                        sheets.viewport,
                    );
                }
                // Pass 3: box properties, after final font metrics are known.
                for d in decls.iter().filter(|d| is_box_property(&d.decl.name)) {
                    apply_box_declaration(&mut style, &d.decl, root_font, sheets.viewport);
                }
                if style.position == Position::Absolute && style.display == Display::Inline {
                    style.display = Display::Block;
                }
                if style.invisible
                    || style.clipped
                    || doc.attr(child, "hidden").is_some()
                    || (doc.element_name(child) == Some("input")
                        && doc
                            .attr(child, "type")
                            .is_some_and(|v| v.eq_ignore_ascii_case("hidden")))
                {
                    style.display = Display::None;
                }
                let child_root = if doc.element_name(child) == Some("html") {
                    style.font_size
                } else {
                    root_font
                };
                compute_subtree(doc, sheets, child, Some(&style), child_root, map);
                // An inline wrapper around a block subtree must not flatten its
                // descendants into a single text run (e.g. a custom element).
                if style.display == Display::Inline
                    && doc.children(child).iter().any(|id| {
                        map[id.0].as_ref().is_some_and(|s| {
                            s.position != Position::Absolute
                                && matches!(
                                    s.display,
                                    Display::Block | Display::Flex | Display::Grid
                                )
                        })
                    })
                {
                    style.display = Display::Block;
                }
                map[child.0] = Some(style);
            }
            _ => {
                compute_subtree(doc, sheets, child, parent, root_font, map);
            }
        }
    }
}

struct MatchedDecl {
    decl: Declaration,
    specificity: Specificity,
    order: usize,
    important: bool,
    inline: bool,
}

type Bucket<'a> = std::collections::HashMap<&'a str, Vec<usize>>;

#[derive(Default)]
struct RuleIndex<'a> {
    simple: bool,
    viewport: (f32, f32),
    rules: Vec<&'a Rule>,
    ids: Bucket<'a>,
    classes: Bucket<'a>,
    tags: Bucket<'a>,
    universal: Vec<usize>,
}

impl<'a> RuleIndex<'a> {
    fn insert(&mut self, rule: &'a Rule) {
        use selector::SimpleSelector::*;
        let i = self.rules.len();
        self.rules.push(rule);
        for selector in &rule.selectors {
            let Some(compound) = selector.compounds.last() else {
                continue;
            };
            let bucket = match compound
                .simples
                .iter()
                .rev()
                .find(|v| matches!(v, Id(_) | Class(_) | Type(_)))
            {
                Some(Id(id)) => self.ids.entry(id).or_default(),
                Some(Class(c)) => self.classes.entry(c).or_default(),
                Some(Type(tag)) => self.tags.entry(tag).or_default(),
                _ => &mut self.universal,
            };
            bucket.push(i);
        }
    }

    fn candidates(&self, element: &arete_dom::ElementData) -> Vec<usize> {
        let mut matches = self.universal.clone();
        if let Some(v) = self.tags.get(element.name.as_str()) {
            matches.extend(v);
        }
        if let Some(v) = element.attr("id").and_then(|id| self.ids.get(id)) {
            matches.extend(v);
        }
        for class in element.classes() {
            if let Some(v) = self.classes.get(class) {
                matches.extend(v);
            }
        }
        matches.sort_unstable();
        matches.dedup();
        matches
    }
}

fn gather_declarations(doc: &Document, sheets: &RuleIndex<'_>, node: NodeId) -> Vec<MatchedDecl> {
    let mut out = Vec::new();
    for order in sheets.candidates(doc.element(node).unwrap()) {
        let rule = sheets.rules[order];
        let mut best: Option<Specificity> = None;
        for sel in &rule.selectors {
            if sel.matches(doc, node) {
                let spec = sel.specificity();
                if best.map(|b| spec > b).unwrap_or(true) {
                    best = Some(spec);
                }
            }
        }
        if let Some(spec) = best {
            for d in &rule.declarations {
                out.push(MatchedDecl {
                    decl: d.clone(),
                    specificity: spec,
                    order,
                    important: d.important,
                    inline: false,
                });
            }
        }
    }
    if !sheets.simple
        && let Some(inline_style) = doc.attr(node, "style")
    {
        let order = sheets.rules.len();
        for d in parse_declarations(inline_style) {
            out.push(MatchedDecl {
                important: d.important,
                inline: true,
                specificity: Specificity {
                    ids: u32::MAX,
                    classes: 0,
                    types: 0,
                },
                order,
                decl: d,
            });
        }
    }
    out
}

fn is_box_property(name: &str) -> bool {
    matches!(
        name,
        "margin"
            | "margin-inline"
            | "margin-block"
            | "padding-inline"
            | "padding-block"
            | "margin-top"
            | "margin-right"
            | "margin-bottom"
            | "margin-left"
            | "padding"
            | "padding-top"
            | "padding-right"
            | "padding-bottom"
            | "padding-left"
            | "width"
            | "height"
            | "min-width"
            | "max-width"
            | "min-height"
            | "max-height"
            | "border"
            | "border-width"
            | "border-style"
            | "border-color"
            | "border-top"
            | "border-right"
            | "border-bottom"
            | "border-left"
            | "border-top-width"
            | "border-right-width"
            | "border-bottom-width"
            | "border-left-width"
            | "border-top-style"
            | "border-right-style"
            | "border-bottom-style"
            | "border-left-style"
            | "border-top-color"
            | "border-right-color"
            | "border-bottom-color"
            | "border-left-color"
            | "border-radius"
            | "box-sizing"
            | "flex-direction"
            | "flex-wrap"
            | "flex-flow"
            | "justify-content"
            | "align-content"
            | "align-items"
            | "place-items"
            | "place-self"
            | "justify-self"
            | "justify-items"
            | "align-self"
            | "gap"
            | "row-gap"
            | "column-gap"
            | "flex-grow"
            | "flex-shrink"
            | "flex-basis"
            | "flex"
            | "order"
    )
}

fn non_negative(dim: Dim) -> Dim {
    match dim {
        Dim::Px(v) => Dim::Px(v.max(0.0)),
        Dim::Percent(p) => Dim::Percent(p.max(0.0)),
        Dim::Responsive { .. } => dim,
    }
}

/// Substitute `var(--name[, fallback])` references in a declaration value.
/// Returns `None` when a reference cannot be resolved; `depth` bounds cycles.
fn resolve_css_vars(value: &str, custom: &[(String, String)], depth: usize) -> Option<String> {
    expand_variables(value, custom, depth, &mut 512)
}

fn expand_variables(
    value: &str,
    custom: &[(String, String)],
    depth: usize,
    budget: &mut usize,
) -> Option<String> {
    if depth > 16 || *budget == 0 || value.len() > 65536 {
        return None;
    }
    *budget -= 1;
    if !value
        .as_bytes()
        .windows(4)
        .any(|b| b.eq_ignore_ascii_case(b"var("))
    {
        return Some(value.into());
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    loop {
        let lower = rest.to_ascii_lowercase();
        let Some(idx) = lower.find("var(") else {
            out.push_str(rest);
            return Some(out);
        };
        out.push_str(&rest[..idx]);
        let after = &rest[idx + 4..];
        let mut level = 1i32;
        let mut end = None;
        for (i, ch) in after.char_indices() {
            match ch {
                '(' => level += 1,
                ')' => {
                    level -= 1;
                    if level == 0 {
                        end = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = end?;
        let inner = &after[..end];
        let (name, fallback) = match split_top_level_comma(inner) {
            Some((n, f)) => (n.trim(), Some(f.trim())),
            None => (inner.trim(), None),
        };
        let found = if name.starts_with("--") && name.len() > 2 {
            custom.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v)
        } else {
            None
        };
        let replacement = match found {
            Some(v) => expand_variables(v, custom, depth + 1, budget)?,
            None => {
                let f = fallback?;
                expand_variables(f, custom, depth + 1, budget)?
            }
        };
        if out.len() + replacement.len() > 65536 {
            return None;
        }
        out.push_str(&replacement);
        rest = &after[end + 1..];
    }
}

fn split_top_level_comma(s: &str) -> Option<(&str, &str)> {
    let mut level = 0i32;
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => level += 1,
            ')' => level -= 1,
            ',' if level == 0 => return Some((&s[..i], &s[i + 1..])),
            _ => {}
        }
    }
    None
}

fn apply_style_declaration(
    style: &mut ComputedStyle,
    decl: &Declaration,
    parent_font: f32,
    root_font: f32,
    viewport: (f32, f32),
) {
    match decl.name.as_str() {
        "color" => {
            if let Some(c) = parse_color(&decl.value) {
                style.color = c;
            }
        }
        "background-color" => {
            if let Some(c) = parse_color(&decl.value) {
                style.background_color = c;
            }
        }
        "background" => {
            style.background_image = background_url(&decl.value).map(Arc::from);
            style.background_position = [Dim::ZERO; 2];
            style.background_size = BackgroundSize::Auto;
            if decl.value.trim().eq_ignore_ascii_case("none") {
                style.background_color = Color::TRANSPARENT;
            } else if let Some(c) = parse_color(&decl.value) {
                style.background_color = c;
            }
        }
        "background-image" => {
            style.background_image = background_url(&decl.value).map(Arc::from);
        }
        "background-position" => {
            let mut parts = decl.value.split_ascii_whitespace();
            let dim = |part: &str| match part {
                "left" | "top" => Some(Dim::ZERO),
                "center" => Some(Dim::Percent(50.)),
                "right" | "bottom" => Some(Dim::Percent(100.)),
                _ => Length::parse(part).map(|v| to_dim(v, style.font_size, root_font)),
            };
            if let Some(x) = parts.next().and_then(dim)
                && let Some(y) = dim(parts.next().unwrap_or("center"))
            {
                style.background_position = [x, y];
            }
        }
        "background-size" => {
            style.background_size = match decl.value.trim() {
                "cover" => BackgroundSize::Cover,
                "contain" => BackgroundSize::Contain,
                v => Length::parse(v)
                    .map(|l| BackgroundSize::Width(to_dim(l, style.font_size, root_font)))
                    .unwrap_or_default(),
            };
        }
        "position" => {
            style.position = match decl.value.trim() {
                "relative" => Position::Relative,
                "absolute" => Position::Absolute,
                "static" => Position::Static,
                _ => style.position,
            };
        }
        "top" | "right" | "bottom" | "left" => {
            let side = match decl.name.as_str() {
                "top" => 0,
                "right" => 1,
                "bottom" => 2,
                _ => 3,
            };
            style.inset[side] =
                Length::parse(&decl.value).map(|l| to_dim(l, style.font_size, root_font));
        }
        "inset" => {
            if let Some(lengths) = parse_edges_lengths(&decl.value) {
                style.inset = lengths.map(|l| Some(to_dim(l, style.font_size, root_font)));
            }
        }
        "overflow" | "overflow-y" => {
            if let Some(value) = decl.value.split_ascii_whitespace().next_back() {
                style.clip_vertical = matches!(value, "hidden" | "clip" | "scroll" | "auto")
            }
        }
        "visibility" => style.invisible = matches!(decl.value.trim(), "hidden" | "collapse"),
        "clip" => {
            style.clipped = decl.value.strip_prefix("rect(").and_then(|v|v.strip_suffix(')')).is_some_and(|v|{
                let mut sides=v.split([',',' ']).filter(|s| !s.is_empty());
                matches!((sides.next(), sides.next(), sides.next(), sides.next()), (Some(t),Some(r),Some(b),Some(l)) if t==b || r==l)
            });
        }
        "clip-path" => style.clipped = decl.value.trim() == "inset(50%)",
        "text-indent" => {
            style.offscreen_text = Length::parse(&decl.value)
                .and_then(|l| l.resolve(style.font_size, root_font, None))
                .is_some_and(|v| v < -900.);
        }
        "display" => {
            let v = decl.value.trim().to_ascii_lowercase();
            style.inline_box = matches!(v.as_str(), "inline-block" | "inline-grid" | "inline-flex");
            style.display = match v.as_str() {
                "none" => Display::None,
                "inline" => Display::Inline,
                "grid" | "inline-grid" => Display::Grid,
                "block" | "list-item" | "inline-block" | "table" | "table-row" | "table-cell"
                | "flow-root" => Display::Block,
                "flex" | "inline-flex" => Display::Flex,
                _ => style.display,
            };
        }
        "grid-template-columns" => {
            if let Some(tracks) = grid_columns(&decl.value) {
                style.grid_columns = tracks;
            }
        }
        "grid-column" => {
            let (start, end) = decl.value.split_once('/').unwrap_or((&decl.value, "auto"));
            if let (Some(a), Some(b)) = (GridLine::parse(start), GridLine::parse(end)) {
                style.grid_column = [a, b];
            }
        }
        "grid-column-start" | "grid-column-end" => {
            if let Some(line) = GridLine::parse(&decl.value) {
                style.grid_column[usize::from(decl.name == "grid-column-end")] = line;
            }
        }
        "aspect-ratio" => {
            let (w, h) = decl.value.split_once('/').unwrap_or((&decl.value, "1"));
            if decl.value == "auto" {
                style.aspect_ratio = None;
            } else if let (Some(w), Some(h)) = (parse_number(w), parse_number(h))
                && w > 0.
                && h > 0.
                && (w / h).is_finite()
            {
                style.aspect_ratio = Some(w / h);
            }
        }
        "object-fit" => {
            style.object_fit = match decl.value.as_str() {
                "fill" => ObjectFit::Fill,
                "contain" => ObjectFit::Contain,
                "cover" => ObjectFit::Cover,
                "none" => ObjectFit::None,
                "scale-down" => ObjectFit::ScaleDown,
                _ => style.object_fit,
            };
        }
        "font-size" => {
            if let Some(px) = typography::font_size(&decl.value, parent_font, root_font, viewport) {
                style.font_size = px;
            }
        }
        "font-weight" => {
            let v = decl.value.trim().to_ascii_lowercase();
            style.font_weight = match v.as_str() {
                "normal" => 400,
                "bold" | "bolder" => 700,
                "lighter" => 300,
                _ => parse_number(&v)
                    .map(|n| n.clamp(100.0, 900.0) as u16)
                    .unwrap_or(style.font_weight),
            };
        }
        "font-style" => {
            let v = decl.value.trim().to_ascii_lowercase();
            style.italic = matches!(v.as_str(), "italic" | "oblique");
        }
        "font-family" => {
            let v = decl.value.to_ascii_lowercase();
            style.font_family = if v.contains("bodoni moda") {
                FontFamilyKind::Bodoni
            } else if v
                .split(',')
                .next()
                .is_some_and(|n| n.trim_matches([' ', '"', '\'']) == "inter")
            {
                FontFamilyKind::Inter
            } else if v.contains("monospace")
                || v.contains("courier")
                || v.contains("consolas")
                || v.contains("menlo")
            {
                FontFamilyKind::Mono
            } else if v.contains("serif") && !v.contains("sans-serif")
                || v.contains("georgia")
                || v.contains("times")
            {
                FontFamilyKind::Serif
            } else {
                FontFamilyKind::Sans
            };
        }
        "line-height" => {
            let v = decl.value.trim();
            if v.eq_ignore_ascii_case("normal") {
                style.line_height = LineHeight::Normal;
            } else if let Some(n) = parse_number(v).filter(|v| *v >= 0.) {
                style.line_height = LineHeight::Number(n);
            } else if let Some(d) = responsive::size(v, style.font_size, root_font, viewport, 0) {
                let n = d.resolve(style.font_size);
                if n.is_finite() && n >= 0. {
                    style.line_height = LineHeight::Px(n);
                }
            }
        }
        "text-align" => {
            let v = decl.value.trim().to_ascii_lowercase();
            style.text_align = match v.as_str() {
                "center" => TextAlign::Center,
                "right" | "end" => TextAlign::Right,
                "left" | "start" => TextAlign::Left,
                _ => style.text_align,
            };
        }
        "text-decoration" | "text-decoration-line" => {
            let v = decl.value.to_ascii_lowercase();
            style.underline = v.contains("underline");
            style.line_through = v.contains("line-through");
            if v.trim() == "none" {
                style.underline = false;
                style.line_through = false;
            }
        }
        "white-space" => {
            let v = decl.value.trim().to_ascii_lowercase();
            style.white_space = match v.as_str() {
                "pre" => WhiteSpace::Pre,
                "pre-wrap" | "break-spaces" => WhiteSpace::PreWrap,
                "pre-line" => WhiteSpace::PreLine,
                "nowrap" => WhiteSpace::NoWrap,
                "normal" => WhiteSpace::Normal,
                _ => style.white_space,
            };
        }
        _ => {}
    }
}

fn apply_box_declaration(
    style: &mut ComputedStyle,
    decl: &Declaration,
    root_font: f32,
    viewport: (f32, f32),
) {
    let font = style.font_size;
    match decl.name.as_str() {
        "margin-inline" | "margin-block" | "padding-inline" | "padding-block" => {
            let margin = decl.name.starts_with("margin");
            if typography::components(&decl.value, false).len() <= 2
                && let Some(([start, end, ..], [a, b, ..])) =
                    parse_margin_values(&decl.value, font, root_font, viewport)
                && (margin || !(a || b))
            {
                let edges = if margin {
                    &mut style.margin
                } else {
                    &mut style.padding
                };
                if decl.name.ends_with("inline") {
                    (edges.left, edges.right) = (start, end);
                    if margin {
                        style.margin_auto[3] = a;
                        style.margin_auto[1] = b;
                    }
                } else {
                    (edges.top, edges.bottom) = (start, end);
                    if margin {
                        style.margin_auto[0] = a;
                        style.margin_auto[2] = b;
                    }
                }
            }
        }
        "margin" => {
            if let Some((dims, autos)) = parse_margin_values(&decl.value, font, root_font, viewport)
            {
                style.margin = EdgesDim {
                    top: dims[0],
                    right: dims[1],
                    bottom: dims[2],
                    left: dims[3],
                };
                style.margin_auto = autos;
            }
        }
        "padding" => {
            if let Some(([top, right, bottom, left], auto)) =
                parse_margin_values(&decl.value, font, root_font, viewport)
                && !auto.contains(&true)
            {
                style.padding = EdgesDim {
                    top,
                    right,
                    bottom,
                    left,
                };
            }
        }
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
            let idx = match decl.name.as_str() {
                "margin-top" => 0,
                "margin-right" => 1,
                "margin-bottom" => 2,
                _ => 3,
            };
            if decl.value.trim().eq_ignore_ascii_case("auto") {
                style.margin_auto[idx] = true;
                match idx {
                    0 => style.margin.top = Dim::ZERO,
                    1 => style.margin.right = Dim::ZERO,
                    2 => style.margin.bottom = Dim::ZERO,
                    _ => style.margin.left = Dim::ZERO,
                }
            } else if let Some(dim) = responsive::size(&decl.value, font, root_font, viewport, 0) {
                set_edge_dim(&mut style.margin, &decl.name, dim);
                style.margin_auto[idx] = false;
            }
        }
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            if let Some(dim) = responsive::size(&decl.value, font, root_font, viewport, 0) {
                set_edge_dim(&mut style.padding, &decl.name, dim);
            }
        }
        "width" | "height" | "min-width" | "max-width" | "min-height" | "max-height" => {
            let v = decl.value.trim();
            let value = if v.eq_ignore_ascii_case("auto") && !decl.name.starts_with("max-")
                || v.eq_ignore_ascii_case("none") && decl.name.starts_with("max-")
            {
                None
            } else if let Some(dim) = responsive::size(v, font, root_font, viewport, 0) {
                Some(non_negative(dim))
            } else {
                return;
            };
            match decl.name.as_str() {
                "width" => style.width = value,
                "height" => style.height = value,
                "min-width" => style.min_width = value,
                "max-width" => style.max_width = value,
                "min-height" => style.min_height = value,
                _ => style.max_height = value,
            }
        }
        "border" => {
            let (width, color, bstyle) = parse_border_shorthand(&decl.value, font, root_font);
            style.border.width = Edges::uniform(width);
            if let Some(c) = color {
                style.border.color = c;
            }
            style.border.style = bstyle;
        }
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let (width, color, bstyle) = parse_border_shorthand(&decl.value, font, root_font);
            let side = decl.name.trim_start_matches("border-");
            set_edge_f32(&mut style.border.width, side, width);
            if let Some(c) = color {
                style.border.color = c;
            }
            style.border.style = bstyle;
        }
        "border-width" => {
            if let Some(values) = parse_edges_lengths(&decl.value) {
                let [t, r, b, l] = values;
                style.border.width = Edges {
                    top: t.resolve(font, root_font, None).unwrap_or(0.0),
                    right: r.resolve(font, root_font, None).unwrap_or(0.0),
                    bottom: b.resolve(font, root_font, None).unwrap_or(0.0),
                    left: l.resolve(font, root_font, None).unwrap_or(0.0),
                };
            }
        }
        "border-color" => {
            if let Some(c) = parse_color(&decl.value) {
                style.border.color = c;
            }
        }
        "border-style" => {
            let v = decl.value.trim().to_ascii_lowercase();
            style.border.style = if v.contains("none") || v.contains("hidden") {
                BorderStyle::None
            } else if v.contains("solid")
                || v.contains("dashed")
                || v.contains("dotted")
                || v.contains("double")
            {
                BorderStyle::Solid
            } else {
                style.border.style
            };
        }
        "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" => {
            if let Some(len) = Length::parse(&decl.value)
                && let Some(px) = len.resolve(font, root_font, None)
            {
                let side = decl
                    .name
                    .trim_start_matches("border-")
                    .trim_end_matches("-width");
                set_edge_f32(&mut style.border.width, side, px);
            }
        }
        "border-top-style" | "border-right-style" | "border-bottom-style" | "border-left-style" => {
            let v = decl.value.trim().to_ascii_lowercase();
            if v == "none" || v == "hidden" {
                style.border.style = BorderStyle::None;
            } else if v == "solid" || v == "dashed" || v == "dotted" || v == "double" {
                style.border.style = BorderStyle::Solid;
            }
        }
        "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => {
            if let Some(c) = parse_color(&decl.value) {
                style.border.color = c;
            }
        }
        "box-sizing" => {
            let v = decl.value.trim().to_ascii_lowercase();
            style.box_sizing = match v.as_str() {
                "border-box" => BoxSizing::BorderBox,
                "content-box" => BoxSizing::ContentBox,
                _ => style.box_sizing,
            };
        }
        "border-radius" => {
            if let Some(len) = Length::parse(&decl.value)
                && let Some(px) = len.resolve(font, root_font, None)
            {
                style.border_radius = px.max(0.0);
            }
        }
        "flex-direction" => {
            style.flex_direction = match decl.value.trim().to_ascii_lowercase().as_str() {
                "row" => FlexDirection::Row,
                "row-reverse" => FlexDirection::RowReverse,
                "column" => FlexDirection::Column,
                "column-reverse" => FlexDirection::ColumnReverse,
                _ => style.flex_direction,
            };
        }
        "flex-wrap" => {
            style.flex_wrap = match decl.value.trim().to_ascii_lowercase().as_str() {
                "wrap" => FlexWrap::Wrap,
                "wrap-reverse" => FlexWrap::WrapReverse,
                "nowrap" => FlexWrap::NoWrap,
                _ => style.flex_wrap,
            };
        }
        "flex-flow" => {
            for token in decl.value.split_ascii_whitespace() {
                match token.to_ascii_lowercase().as_str() {
                    "row" => style.flex_direction = FlexDirection::Row,
                    "row-reverse" => style.flex_direction = FlexDirection::RowReverse,
                    "column" => style.flex_direction = FlexDirection::Column,
                    "column-reverse" => style.flex_direction = FlexDirection::ColumnReverse,
                    "nowrap" => style.flex_wrap = FlexWrap::NoWrap,
                    "wrap" => style.flex_wrap = FlexWrap::Wrap,
                    "wrap-reverse" => style.flex_wrap = FlexWrap::WrapReverse,
                    _ => {}
                }
            }
        }
        "align-content" => {
            if let Some(a) = parse_align_content(&decl.value) {
                style.align_content = a;
            }
        }
        "justify-content" => {
            let v = decl.value.trim().to_ascii_lowercase();
            let v = v.strip_prefix("safe ").unwrap_or(&v).trim();
            style.justify_content = match v {
                "flex-start" | "start" | "left" | "normal" => JustifyContent::FlexStart,
                "center" => JustifyContent::Center,
                "flex-end" | "end" | "right" => JustifyContent::FlexEnd,
                "space-between" => JustifyContent::SpaceBetween,
                "space-around" => JustifyContent::SpaceAround,
                "space-evenly" => JustifyContent::SpaceEvenly,
                _ => style.justify_content,
            };
        }
        "justify-items" => {
            if let Some(a) = parse_align_items(&decl.value) {
                style.justify_items = a;
            }
        }
        "justify-self" => {
            if decl.value.trim().eq_ignore_ascii_case("auto") {
                style.justify_self = None;
            } else if let Some(a) = parse_align_items(&decl.value) {
                style.justify_self = Some(a);
            }
        }
        "place-items" | "place-self" => {
            let mut parts = decl.value.split_ascii_whitespace();
            if let Some(first) = parts.next() {
                let second = parts.next().unwrap_or(first);
                if parts.next().is_none()
                    && let (Some(a), Some(j)) =
                        (parse_align_items(first), parse_align_items(second))
                {
                    if decl.name == "place-items" {
                        style.align_items = a;
                        style.justify_items = j;
                    } else {
                        style.align_self = Some(a);
                        style.justify_self = Some(j);
                    }
                }
            }
        }
        "align-items" => {
            if let Some(a) = parse_align_items(&decl.value) {
                style.align_items = a;
            }
        }
        "align-self" => {
            if decl.value.trim().eq_ignore_ascii_case("auto") {
                style.align_self = None;
            } else if let Some(a) = parse_align_items(&decl.value) {
                style.align_self = Some(a);
            }
        }
        "gap" | "row-gap" | "column-gap" => {
            let parts = typography::components(&decl.value, false);
            let dim = |s: &str| {
                if s.eq_ignore_ascii_case("normal") {
                    Some(Dim::ZERO)
                } else {
                    responsive::size(s, font, root_font, viewport, 0).map(non_negative)
                }
            };
            if let [one] = parts.as_slice()
                && let Some(v) = dim(one)
            {
                if decl.name != "column-gap" {
                    style.row_gap = v;
                }
                if decl.name != "row-gap" {
                    style.column_gap = v;
                }
            } else if decl.name == "gap"
                && let [a, b] = parts.as_slice()
                && let (Some(row), Some(col)) = (dim(a), dim(b))
            {
                style.row_gap = row;
                style.column_gap = col;
            }
        }
        "flex-grow" => {
            if let Some(n) = parse_number(&decl.value) {
                style.flex_grow = n.max(0.0);
            }
        }
        "flex-shrink" => {
            if let Some(n) = parse_number(&decl.value) {
                style.flex_shrink = n.max(0.0);
            }
        }
        "flex-basis" => {
            let v = decl.value.trim();
            if v.eq_ignore_ascii_case("auto") || v.eq_ignore_ascii_case("content") {
                style.flex_basis = None;
            } else if let Some(len) = Length::parse(v) {
                style.flex_basis = Some(to_dim(len, font, root_font));
            }
        }
        "flex" => apply_flex_shorthand(style, &decl.value, font, root_font),
        "order" => {
            if let Some(n) = parse_number(&decl.value) {
                style.order = n as i32;
            }
        }
        _ => {}
    }
}

fn parse_align_content(value: &str) -> Option<AlignContent> {
    let v = value.trim().to_ascii_lowercase();
    let v = v.strip_prefix("safe ").unwrap_or(&v).trim();
    Some(match v {
        "stretch" | "normal" => AlignContent::Stretch,
        "flex-start" | "start" | "left" => AlignContent::FlexStart,
        "center" => AlignContent::Center,
        "flex-end" | "end" | "right" => AlignContent::FlexEnd,
        "space-between" => AlignContent::SpaceBetween,
        "space-around" => AlignContent::SpaceAround,
        "space-evenly" => AlignContent::SpaceEvenly,
        _ => return None,
    })
}

fn parse_align_items(value: &str) -> Option<AlignItems> {
    let v = value.trim().to_ascii_lowercase();
    let v = v.strip_prefix("safe ").unwrap_or(&v).trim();
    Some(match v {
        "stretch" | "normal" => AlignItems::Stretch,
        "flex-start" | "start" | "self-start" | "baseline" | "first baseline" => {
            AlignItems::FlexStart
        }
        "center" => AlignItems::Center,
        "flex-end" | "end" | "self-end" => AlignItems::FlexEnd,
        _ => return None,
    })
}

fn apply_flex_shorthand(style: &mut ComputedStyle, value: &str, font: f32, root_font: f32) {
    let tokens: Vec<&str> = value.split_ascii_whitespace().collect();
    if tokens.is_empty() {
        return;
    }
    if tokens.len() == 1 {
        match tokens[0].to_ascii_lowercase().as_str() {
            "none" => {
                style.flex_grow = 0.0;
                style.flex_shrink = 0.0;
                style.flex_basis = None;
                return;
            }
            "auto" => {
                style.flex_grow = 1.0;
                style.flex_shrink = 1.0;
                style.flex_basis = None;
                return;
            }
            "initial" => {
                style.flex_grow = 0.0;
                style.flex_shrink = 1.0;
                style.flex_basis = None;
                return;
            }
            _ => {}
        }
    }
    let mut grow = 0.0_f32;
    let mut shrink = 1.0_f32;
    let mut basis = None;
    let mut saw_basis = false;
    let mut numbers = 0;
    for t in &tokens {
        let lower = t.to_ascii_lowercase();
        if lower == "auto" || lower == "content" {
            if saw_basis {
                return;
            }
            basis = None;
            saw_basis = true;
        } else if let Some(n) = parse_number(t) {
            if numbers == 0 {
                grow = n.max(0.0);
            } else if numbers == 1 && !saw_basis {
                shrink = n.max(0.0);
            } else if !saw_basis && n == 0.0 {
                // Unitless zero is a valid `flex-basis` (`flex: 1 1 0`).
                basis = Some(Dim::Px(0.0));
                saw_basis = true;
            } else {
                return;
            }
            numbers += 1;
        } else if let Some(len) = Length::parse(t) {
            if saw_basis {
                return;
            }
            basis = Some(to_dim(len, font, root_font));
            saw_basis = true;
        } else {
            return;
        }
    }
    if !saw_basis {
        // Omitting `flex-basis` in the shorthand means `0%`.
        basis = Some(Dim::Percent(0.0));
    }
    if numbers == 0 {
        // A bare basis (`flex: 100px`) implies `1 1`.
        grow = 1.0;
        shrink = 1.0;
    }
    style.flex_grow = grow;
    style.flex_shrink = shrink;
    style.flex_basis = basis;
}

fn parse_margin_values(
    value: &str,
    font: f32,
    root_font: f32,
    viewport: (f32, f32),
) -> Option<([Dim; 4], [bool; 4])> {
    let parts = typography::components(value, false);
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut vals = Vec::with_capacity(parts.len());
    for p in parts {
        if p.eq_ignore_ascii_case("auto") {
            vals.push((Dim::ZERO, true));
        } else {
            vals.push((responsive::size(p, font, root_font, viewport, 0)?, false));
        }
    }
    let (t, r, b, l) = match vals.len() {
        1 => (vals[0], vals[0], vals[0], vals[0]),
        2 => (vals[0], vals[1], vals[0], vals[1]),
        3 => (vals[0], vals[1], vals[2], vals[1]),
        _ => (vals[0], vals[1], vals[2], vals[3]),
    };
    Some(([t.0, r.0, b.0, l.0], [t.1, r.1, b.1, l.1]))
}

fn set_edge_dim(edges: &mut EdgesDim, property: &str, value: Dim) {
    match property {
        "margin-top" | "padding-top" => edges.top = value,
        "margin-right" | "padding-right" => edges.right = value,
        "margin-bottom" | "padding-bottom" => edges.bottom = value,
        "margin-left" | "padding-left" => edges.left = value,
        _ => {}
    }
}

fn set_edge_f32(edges: &mut Edges, side: &str, value: f32) {
    match side {
        "top" => edges.top = value,
        "right" => edges.right = value,
        "bottom" => edges.bottom = value,
        "left" => edges.left = value,
        _ => {}
    }
}

fn to_dim(len: Length, font: f32, root_font: f32) -> Dim {
    match len {
        Length::Px(v) => Dim::Px(v),
        Length::Em(v) => Dim::Px(v * font),
        Length::Rem(v) => Dim::Px(v * root_font),
        Length::Percent(p) => Dim::Percent(p),
    }
}

fn parse_edges_lengths(value: &str) -> Option<[Length; 4]> {
    let parts: Vec<&str> = value.split_ascii_whitespace().collect();
    let lens: Vec<Length> = parts
        .iter()
        .map(|p| Length::parse(p))
        .collect::<Option<Vec<_>>>()?;
    match lens.len() {
        1 => Some([lens[0], lens[0], lens[0], lens[0]]),
        2 => Some([lens[0], lens[1], lens[0], lens[1]]),
        3 => Some([lens[0], lens[1], lens[2], lens[1]]),
        4 => Some([lens[0], lens[1], lens[2], lens[3]]),
        _ => None,
    }
}

fn parse_border_shorthand(
    value: &str,
    font: f32,
    root_font: f32,
) -> (f32, Option<Color>, BorderStyle) {
    let mut width = 0.0;
    let mut color = None;
    let mut style = BorderStyle::None;
    for token in value.split_ascii_whitespace() {
        let lower = token.to_ascii_lowercase();
        if lower == "none" || lower == "hidden" {
            style = BorderStyle::None;
        } else if matches!(
            lower.as_str(),
            "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge"
        ) {
            style = BorderStyle::Solid;
        } else if let Some(len) = Length::parse(token) {
            width = len.resolve(font, root_font, None).unwrap_or(0.0);
        } else if let Some(c) = parse_color(token) {
            color = Some(c);
        }
    }
    (width, color, style)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arete_html::parse;

    fn style_of(doc: &Document, styles: &ComputedStyles, name: &str) -> ComputedStyle {
        let id = doc.find_first_element(name).unwrap();
        styles.get(id).unwrap().clone()
    }

    #[test]
    fn parse_rules_and_declarations() {
        let sheet = parse_stylesheet(
            "/* c */ h1, p.note { color: #ff0000; margin: 0 auto !important; } @media (min-width: 600px) { .x { display: none } }",
        );
        assert_eq!(sheet.rules.len(), 2);
        assert_eq!(sheet.rules[0].selectors.len(), 2);
        assert_eq!(sheet.rules[0].declarations.len(), 2);
        assert!(sheet.rules[0].declarations[1].important);
        assert_eq!(
            sheet.rules[1].media.conditions,
            vec![MediaCondition::MinWidth(600.0)]
        );
    }

    #[test]
    fn cascade_precedence() {
        let doc = parse(
            "<body><style>p { color: #0000ff } .x { color: #00ff00 } #y { color: #ff0000 }</style><p class='x' id='y'>t</p></body>",
        );
        let sheets = collect_style_sheets(&doc);
        let styles = compute_document(&doc, &sheets, 800.0);
        let p = style_of(&doc, &styles, "p");
        assert_eq!(p.color, Color::rgb(255, 0, 0));
    }

    #[test]
    fn inline_style_beats_sheet_and_important_wins() {
        let doc = parse(
            "<body><style>p { color: #0000ff !important; }</style><p style='color: #00ff00'>t</p></body>",
        );
        let sheets = collect_style_sheets(&doc);
        let styles = compute_document(&doc, &sheets, 800.0);
        let p = style_of(&doc, &styles, "p");
        assert_eq!(p.color, Color::rgb(0, 0, 255));
    }

    #[test]
    fn author_body_background_overrides_the_ua_canvas() {
        let doc = parse(
            "<head><style>body { background-color: #0b0e14; color: #e6ecff; }</style></head>\
             <body><h1>x</h1></body>",
        );
        let sheets = collect_style_sheets(&doc);
        let styles = compute_document(&doc, &sheets, 800.0);
        let body = style_of(&doc, &styles, "body");
        assert_eq!(body.background_color, Color::rgb(11, 14, 20));
        assert_eq!(body.color, Color::rgb(230, 236, 255));
    }

    #[test]
    fn sheet_sources_keep_document_order() {
        let doc = parse(
            "<head><style>p { color: #111111 }</style>\
             <link rel='stylesheet' href='/a.css'>\
             <style>p { color: #222222 }</style>\
             <link rel='Stylesheet Preload' href='/b.css'>\
             <link rel='icon' href='/favicon.ico'></head><body><p>t</p></body>",
        );
        assert_eq!(
            collect_sheet_sources(&doc),
            vec![
                SheetSource::Inline("p { color: #111111 }".to_string()),
                SheetSource::External("/a.css".to_string()),
                SheetSource::Inline("p { color: #222222 }".to_string()),
                SheetSource::External("/b.css".to_string()),
            ]
        );
    }

    #[test]
    fn external_sheets_participate_in_cascade() {
        let doc = parse(
            "<head><style>.title { color: #00ff00 }</style>\
             <link rel='stylesheet' href='site.css'></head>\
             <body><h1 class='title'>t</h1></body>",
        );
        // The external sheet loads after the inline sheet in document order and
        // therefore wins when specificity ties.
        let styles = compute_document_with_resolver(&doc, 800.0, |href| {
            (href == "site.css").then(|| ".title { color: #0000ff }".to_string())
        });
        let title = style_of(&doc, &styles, "h1");
        assert_eq!(title.color, Color::rgb(0, 0, 255));

        // A failed/missing sheet is skipped without breaking inline sheets.
        let styles = compute_document_with_resolver(&doc, 800.0, |_| None);
        let title = style_of(&doc, &styles, "h1");
        assert_eq!(title.color, Color::rgb(0, 255, 0));
    }

    #[test]
    fn inheritance_and_em_sizes() {
        let doc = parse(
            "<body><div style='font-size: 20px'><span style='font-size: 2em'>x</span></div></body>",
        );
        let styles = compute_document(&doc, &[], 800.0);
        let span = style_of(&doc, &styles, "span");
        assert_eq!(span.font_size, 40.0);
        let body = style_of(&doc, &styles, "body");
        assert_eq!(span.color, body.color);
    }

    #[test]
    fn ua_defaults() {
        let doc = parse(
            "<body><head><style></style></head><p>x</p><span>y</span><script>z</script></body>",
        );
        let styles = compute_document(&doc, &[], 800.0);
        assert_eq!(style_of(&doc, &styles, "p").display, Display::Block);
        assert_eq!(style_of(&doc, &styles, "span").display, Display::Inline);
        assert_eq!(style_of(&doc, &styles, "script").display, Display::None);
        assert_eq!(style_of(&doc, &styles, "style").display, Display::None);
    }

    #[test]
    fn box_shorthands() {
        let doc = parse(
            "<body><div style='margin: 10px 20px; padding: 1em; width: 50%; border-top: 2px solid #333333'>x</div></body>",
        );
        let styles = compute_document(&doc, &[], 800.0);
        let div = style_of(&doc, &styles, "div");
        assert_eq!(div.margin.top.resolve(100.0), 10.0);
        assert_eq!(div.margin.right.resolve(100.0), 20.0);
        assert_eq!(div.padding.top.resolve(100.0), 16.0);
        assert_eq!(div.width, Some(Dim::Percent(50.0)));
        assert_eq!(div.border.width.top, 2.0);
        assert_eq!(div.border.width.left, 0.0);
        assert_eq!(div.border.style, BorderStyle::Solid);
        assert_eq!(div.border.color, Color::rgb(0x33, 0x33, 0x33));
    }

    #[test]
    fn responsive_lengths_and_media_follow_resize() {
        let doc=parse("<style>div{--size:50vw;width:var(--size);height:25dvh;margin:2vmin 1vw}
        @media print,screen and (width >= 64em) { @media (orientation:landscape) and (min-height : 600px) {div{width:80vw}} }</style><div></div>");
        let sheets = collect_style_sheets(&doc);
        let probe = |w, h| style_of(&doc, &compute_for_viewport(&doc, &sheets, w, h), "div");
        let wide = probe(1200., 720.);
        assert_eq!(wide.width, Some(Dim::Px(960.)));
        assert_eq!(wide.height, Some(Dim::Px(180.)));
        assert_eq!(wide.margin.right, Dim::Px(12.));
        assert_eq!(probe(600., 900.).width, Some(Dim::Px(300.)));
        assert_eq!(probe(1200., 400.).width, Some(Dim::Px(600.)));
    }

    #[test]
    fn responsive_typography_respects_root_and_shorthand_order() {
        let doc = parse(
            "<style>html{font-size:125%}main{--type:italic 600 clamp(1rem, 3vw, 2rem) / 1.25 monospace; font:var(--type);font-weight:700;gap:calc(1rem + 4px) 1em; padding: 0 clamp(10px, 2vw, 32px);margin-inline: calc(50% - 10px) auto}</style><main>text</main>",
        );
        let sheets = collect_style_sheets(&doc);
        for (w, size, pad) in [(400., 20., 10.), (1000., 30., 20.), (2000., 40., 32.)] {
            let styles = compute_for_viewport(&doc, &sheets, w, 900.);
            assert_eq!(style_of(&doc, &styles, "body").font_size, 20.);
            let main = style_of(&doc, &styles, "main");
            assert_eq!(main.font_size, size);
            assert_eq!(main.font_weight, 700);
            assert_eq!(main.font_family, FontFamilyKind::Mono);
            assert!(main.italic);
            assert_eq!(main.resolved_line_height(), size * 1.25);
            assert_eq!(main.row_gap.resolve(w), 24.);
            assert_eq!(main.column_gap.resolve(w), size);
            assert_eq!(main.padding.left.resolve(w), pad);
            assert_eq!(main.margin.left.resolve(100.), 40.);
            assert!(main.margin_auto[1]);
        }
    }

    #[test]
    fn media_filtering() {
        let doc = parse(
            "<body><style>@media (max-width: 500px) { p { color: #ff0000 } }</style><p>t</p></body>",
        );
        let sheets = collect_style_sheets(&doc);
        let narrow = compute_document(&doc, &sheets, 400.0);
        let wide = compute_document(&doc, &sheets, 900.0);
        assert_eq!(style_of(&doc, &narrow, "p").color, Color::rgb(255, 0, 0));
        assert_ne!(style_of(&doc, &wide, "p").color, Color::rgb(255, 0, 0));
    }

    #[test]
    fn custom_properties_inherit_and_substitute() {
        let doc = parse(
            "<head><style>\
             :root { --accent: #7da7ff; --space: 12px; --chain: var(--accent); }\
             body { color: var(--accent); }\
             .box { padding: var(--space); background-color: var(--missing, #112233); }\
             .chain { color: var(--chain); }\
             </style></head>\
             <body><div class='box'>x</div><p class='chain'>y</p></body>",
        );
        let sheets = collect_style_sheets(&doc);
        let styles = compute_document(&doc, &sheets, 800.0);
        assert_eq!(
            style_of(&doc, &styles, "body").color,
            Color::rgb(125, 167, 255)
        );
        let div = style_of(&doc, &styles, "div");
        assert_eq!(div.padding.top.resolve(800.0), 12.0);
        assert_eq!(div.background_color, Color::rgb(17, 34, 51));
        assert_eq!(
            style_of(&doc, &styles, "p").color,
            Color::rgb(125, 167, 255)
        );
    }

    #[test]
    fn unresolved_custom_property_drops_the_declaration() {
        let doc = parse(
            "<body><style>p { color: #00ff00; background-color: #ff0000; }\
             p.bad { color: var(--nope); background-color: var(--nope, #0000ff); }</style>\
             <p class='bad'>t</p></body>",
        );
        let sheets = collect_style_sheets(&doc);
        let styles = compute_document(&doc, &sheets, 800.0);
        let p = style_of(&doc, &styles, "p");
        // `color: var(--nope)` is invalid and the earlier rule's green survives.
        assert_eq!(p.color, Color::rgb(0, 255, 0));
        // Fallback applies for the background.
        assert_eq!(p.background_color, Color::rgb(0, 0, 255));
    }

    #[test]
    fn custom_property_cycles_do_not_hang() {
        let doc = parse(
            "<head><style>:root { --a: var(--b); --b: var(--a); } p { color: var(--a); }</style></head>\
             <body><p>t</p></body>",
        );
        let sheets = collect_style_sheets(&doc);
        let styles = compute_document(&doc, &sheets, 800.0);
        let p = style_of(&doc, &styles, "p");
        // Falls back to the inherited UA body color rather than looping.
        assert_eq!(p.color, Color::rgb(0x1a, 0x1a, 0x1a));
    }

    #[test]
    fn box_sizing_border_box_parses() {
        let doc = parse(
            "<body><style>.a { box-sizing: border-box; } .b { box-sizing: content-box; }</style>\
             <div class='a'>x</div><div class='b'>y</div></body>",
        );
        let sheets = collect_style_sheets(&doc);
        let styles = compute_document(&doc, &sheets, 800.0);
        assert_eq!(
            style_of(&doc, &styles, "div").box_sizing,
            BoxSizing::BorderBox
        );
    }

    #[test]
    fn flex_properties_parse() {
        let doc = parse(
            "<body><style>\
             .row { display: flex; flex-direction: column; justify-content: space-between; align-items: center; gap: 8px 12px; }\
             .item { flex: 1 0 120px; align-self: flex-end; order: 3; }\
             .auto { flex: auto; }\
             .none { flex: none; }\
             .one { flex: 1; }\
             </style>\
             <div class='row'><p class='item'>a</p><p class='auto'>b</p><p class='none'>c</p><p class='one'>d</p></div></body>",
        );
        let sheets = collect_style_sheets(&doc);
        let styles = compute_document(&doc, &sheets, 800.0);
        let row = style_of(&doc, &styles, "div");
        assert_eq!(row.display, Display::Flex);
        assert_eq!(row.flex_direction, FlexDirection::Column);
        assert_eq!(row.justify_content, JustifyContent::SpaceBetween);
        assert_eq!(row.align_items, AlignItems::Center);
        assert_eq!(row.row_gap, Dim::Px(8.0));
        assert_eq!(row.column_gap, Dim::Px(12.0));
        let paragraphs: Vec<_> = doc
            .descendants(doc.root())
            .into_iter()
            .filter(|&n| doc.element_name(n) == Some("p"))
            .collect();
        let item = styles.get(paragraphs[0]).unwrap();
        assert_eq!(item.flex_grow, 1.0);
        assert_eq!(item.flex_shrink, 0.0);
        assert_eq!(item.flex_basis, Some(Dim::Px(120.0)));
        assert_eq!(item.align_self, Some(AlignItems::FlexEnd));
        assert_eq!(item.order, 3);
        let auto = styles.get(paragraphs[1]).unwrap();
        assert_eq!(
            (auto.flex_grow, auto.flex_shrink, auto.flex_basis),
            (1.0, 1.0, None)
        );
        let none = styles.get(paragraphs[2]).unwrap();
        assert_eq!(
            (none.flex_grow, none.flex_shrink, none.flex_basis),
            (0.0, 0.0, None)
        );
        let one = styles.get(paragraphs[3]).unwrap();
        assert_eq!(one.flex_grow, 1.0);
        assert_eq!(one.flex_shrink, 1.0);
        assert_eq!(one.flex_basis, Some(Dim::Percent(0.0)));
    }

    #[test]
    fn flex_shorthand_handles_zero_basis_and_omitted_basis() {
        let doc = parse(
            "<body><style>\
             .zero { flex: 1 1 0; }\
             .pair { flex: 2 3; }\
             .bare { flex: 100px; }\
             .basis-first { flex: 80px 2; }\
             </style>\
             <div class='zero'>a</div><div class='pair'>b</div><div class='bare'>c</div><div class='basis-first'>d</div></body>",
        );
        let sheets = collect_style_sheets(&doc);
        let styles = compute_document(&doc, &sheets, 800.0);
        let divs: Vec<_> = doc
            .descendants(doc.root())
            .into_iter()
            .filter(|&n| doc.element_name(n) == Some("div"))
            .collect();
        let zero = styles.get(divs[0]).unwrap();
        assert_eq!(
            (zero.flex_grow, zero.flex_shrink, zero.flex_basis),
            (1.0, 1.0, Some(Dim::Px(0.0)))
        );
        let pair = styles.get(divs[1]).unwrap();
        assert_eq!(
            (pair.flex_grow, pair.flex_shrink, pair.flex_basis),
            (2.0, 3.0, Some(Dim::Percent(0.0)))
        );
        let bare = styles.get(divs[2]).unwrap();
        assert_eq!(
            (bare.flex_grow, bare.flex_shrink, bare.flex_basis),
            (1.0, 1.0, Some(Dim::Px(100.0)))
        );
        let basis_first = styles.get(divs[3]).unwrap();
        assert_eq!(
            (
                basis_first.flex_grow,
                basis_first.flex_shrink,
                basis_first.flex_basis
            ),
            (2.0, 1.0, Some(Dim::Px(80.0)))
        );
    }

    #[test]
    fn margin_auto_flags_are_tracked() {
        let doc = parse(
            "<body><style>.page { width: 600px; margin: 10px auto 0; } .left { margin-left: auto; margin-top: 4px; }</style>\
             <div class='page'>x</div><div class='left'>y</div></body>",
        );
        let sheets = collect_style_sheets(&doc);
        let styles = compute_document(&doc, &sheets, 800.0);
        let div = style_of(&doc, &styles, "div");
        assert_eq!(div.margin_auto, [false, true, false, true]);
        assert_eq!(div.margin.top, Dim::Px(10.0));
        assert_eq!(div.margin.bottom, Dim::Px(0.0));
        let divs: Vec<_> = doc
            .descendants(doc.root())
            .into_iter()
            .filter(|&n| doc.element_name(n) == Some("div"))
            .collect();
        let style = styles.get(divs[1]).unwrap();
        assert_eq!(style.margin_auto, [false, false, false, true]);
        assert_eq!(style.margin.top, Dim::Px(4.0));
    }

    #[test]
    fn flex_wrap_flow_align_content_and_size_limits_parse() {
        let doc = parse(
            "<body><style>\
             .wrap { display: flex; flex-wrap: wrap; align-content: space-between; min-width: 120px; max-width: 400px; min-height: 50px; max-height: 300px; }\
             .flow { display: inline-flex; flex-flow: column wrap-reverse; }\
             .reset { max-width: none; min-height: auto; }\
             </style>\
             <div class='wrap'>a</div><div class='flow'>b</div><div class='reset'>c</div></body>",
        );
        let sheets = collect_style_sheets(&doc);
        let styles = compute_document(&doc, &sheets, 800.0);
        let wrap = style_of(&doc, &styles, "div");
        assert_eq!(wrap.flex_wrap, FlexWrap::Wrap);
        assert_eq!(wrap.align_content, AlignContent::SpaceBetween);
        assert_eq!(wrap.min_width, Some(Dim::Px(120.0)));
        assert_eq!(wrap.max_width, Some(Dim::Px(400.0)));
        assert_eq!(wrap.min_height, Some(Dim::Px(50.0)));
        assert_eq!(wrap.max_height, Some(Dim::Px(300.0)));
        let divs: Vec<_> = doc
            .descendants(doc.root())
            .into_iter()
            .filter(|&n| doc.element_name(n) == Some("div"))
            .collect();
        let flow = styles.get(divs[1]).unwrap();
        assert_eq!(flow.display, Display::Flex);
        assert_eq!(flow.flex_direction, FlexDirection::Column);
        assert_eq!(flow.flex_wrap, FlexWrap::WrapReverse);
        let reset = styles.get(divs[2]).unwrap();
        assert_eq!(reset.max_width, None);
        assert_eq!(reset.min_height, None);
    }
}

#[cfg(test)]
#[test]
fn quoted_css_delimiters_preserve_following_rules() {
    let css = r#"/* a */ [title="a;b"] {--label:"emoji 🦀 } /* text */"; color:red} @media screen { .note { --q:"a\";b"; width:50% } } p{height:42px}"#;
    let sheet = parse_stylesheet(css);
    assert_eq!(sheet.rules.len(), 3);
    assert!(sheet.rules[0].declarations[0].value.contains("/* text */"));
    assert_eq!(sheet.rules[1].declarations[1].value, "50%");
    assert_eq!(sheet.rules[2].declarations[0].value, "42px");
}
