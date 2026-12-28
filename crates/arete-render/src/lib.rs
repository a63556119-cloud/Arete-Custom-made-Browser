//! Arete GPU renderer built directly on wgpu 31.
//!
//! No browser engine is involved: shaders, pipelines, vertex buffers and the
//! glyph atlas are all owned by this crate. The renderer draws a [`Scene`]
//! made of colored rounded rectangles and text, in two ordered planes: page
//! content first, browser chrome second.

use std::collections::HashMap;
use std::sync::Arc;

use arete_layout::PageLayout;
use arete_types::{Color, Rect};
use bytemuck::{Pod, Zeroable};
use cosmic_text::{
    Align, Attrs, Buffer, CacheKey, Family, FontSystem, Metrics, Shaping, Style, SwashCache,
    SwashContent, Weight,
};
use wgpu::util::DeviceExt;
use winit::window::Window;

const ATLAS_SIZE: u32 = 2048;
const INITIAL_VERTEX_CAPACITY: u64 = 4096;

// ---------------------------------------------------------------------------
// Scene description
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontFamily {
    Sans,
    Mono,
    /// Inter, used by the Espresso browser chrome (fallback sans-serif).
    Inter,
    /// Bodoni Moda regular, used by the Espresso clock and headings.
    Bodoni,
    /// Bodoni Moda italic, used by the Espresso date and site headings.
    BodoniItalic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

/// A filled rectangle in logical (CSS) pixels, optionally rounded and clipped.
#[derive(Debug, Clone)]
pub struct RectPrimitive {
    pub rect: Rect,
    pub color: Color,
    pub radius: f32,
    pub clip: Option<Rect>,
    /// When greater than zero, draw a ring of this thickness (logical px)
    /// along the inside edge instead of filling the box.
    pub stroke: f32,
}

/// A pre-shaped, possibly multi-style text run (produced by the layout engine).
pub struct ShapedRun {
    pub buffer: std::sync::Arc<Buffer>,
    pub x: f32,
    pub y: f32,
    pub color: Color,
    pub clip: Option<Rect>,
}

/// A single-style text item shaped by the renderer (used by browser chrome).
#[derive(Debug, Clone)]
pub struct TextPrimitive {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub color: Color,
    pub weight: u16,
    pub family: FontFamily,
    pub max_width: Option<f32>,
    pub align: TextAlign,
    pub clip: Option<Rect>,
}

impl TextPrimitive {
    pub fn new(text: impl Into<String>, x: f32, y: f32, font_size: f32, color: Color) -> Self {
        Self {
            text: text.into(),
            x,
            y,
            font_size,
            line_height: (font_size * 1.35).max(font_size),
            color,
            weight: 400,
            family: FontFamily::Sans,
            max_width: None,
            align: TextAlign::Left,
            clip: None,
        }
    }

    pub fn mono(mut self) -> Self {
        self.family = FontFamily::Mono;
        self
    }

    pub fn inter(mut self) -> Self {
        self.family = FontFamily::Inter;
        self
    }

    pub fn bodoni(mut self) -> Self {
        self.family = FontFamily::Bodoni;
        self
    }

    pub fn bodoni_italic(mut self) -> Self {
        self.family = FontFamily::BodoniItalic;
        self
    }

    pub fn family(mut self, family: FontFamily) -> Self {
        self.family = family;
        self
    }

    pub fn weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }

    pub fn max_width(mut self, width: f32) -> Self {
        self.max_width = Some(width);
        self
    }

    pub fn clip(mut self, clip: Rect) -> Self {
        self.clip = Some(clip);
        self
    }

    pub fn align(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }

    pub fn line_height(mut self, line_height: f32) -> Self {
        self.line_height = line_height.max(self.font_size);
        self
    }
}

/// A textured image layer drawn behind the page plane, in logical pixels.
#[derive(Debug, Clone)]
pub struct ImageLayer {
    /// Renderer texture id previously uploaded with [`Renderer::set_image`].
    pub image: u64,
    /// Destination rectangle (typically the page viewport).
    pub rect: Rect,
    /// Source UV rectangle `[u0, v0, u1, v1]` (use [`cover_uv`] for cover fit).
    pub uv: [f32; 4],
    /// Blend factor, 0..=1. Used for cross-fading slides.
    pub opacity: f32,
    pub clip: Option<Rect>,
}

/// Everything to draw in one frame.
pub struct Scene {
    pub clear: Color,
    /// Background image layers, drawn first (in order) beneath page content.
    pub images: Vec<ImageLayer>,
    pub page_images: Vec<ImageLayer>,
    /// Chrome image layers (icons), drawn above chrome panels and beneath text.
    pub ui_images: Vec<ImageLayer>,
    /// Page plane: document boxes, drawn first.
    pub page_rects: Vec<RectPrimitive>,
    /// Page plane: document text, drawn above page boxes.
    pub page_text: Vec<ShapedRun>,
    /// Chrome plane: browser UI panels, drawn above page content.
    pub ui_rects: Vec<RectPrimitive>,
    /// Chrome plane: browser UI text, drawn above chrome panels.
    pub ui_text: Vec<TextPrimitive>,
}

impl Scene {
    pub fn new(clear: Color) -> Self {
        Self {
            clear,
            images: Vec::new(),
            page_images: Vec::new(),
            ui_images: Vec::new(),
            page_rects: Vec::new(),
            page_text: Vec::new(),
            ui_rects: Vec::new(),
            ui_text: Vec::new(),
        }
    }

    /// Queue a background image layer (drawn before page rectangles and text).
    pub fn add_image(&mut self, layer: ImageLayer) {
        if layer.rect.w > 0.0 && layer.rect.h > 0.0 && layer.opacity > 0.0 {
            self.images.push(layer);
        }
    }

    /// Add a laid-out page to the page plane. Content is translated by
    /// `origin`, scrolled up by `scroll_y` and clipped to `clip`. The layout is
    /// borrowed so callers can keep it cached; text buffers are cloned.
    pub fn add_page(&mut self, layout: &PageLayout, origin: (f32, f32), scroll_y: f32, clip: Rect) {
        self.add_page_inner(layout, origin, scroll_y, clip, false);
    }

    /// Like [`Scene::add_page`], but skips the layout canvas box (always box 0)
    /// so a scene background image remains visible behind a page whose own
    /// backgrounds are transparent or semi-transparent.
    pub fn add_page_over_background(
        &mut self,
        layout: &PageLayout,
        origin: (f32, f32),
        scroll_y: f32,
        clip: Rect,
    ) {
        self.add_page_inner(layout, origin, scroll_y, clip, true);
    }

    fn add_page_inner(
        &mut self,
        layout: &PageLayout,
        origin: (f32, f32),
        scroll_y: f32,
        clip: Rect,
        skip_canvas: bool,
    ) {
        let clip_s = Some(clip);
        for (index, b) in layout.boxes.iter().enumerate() {
            if skip_canvas && index == 0 {
                continue;
            }
            let r = Rect {
                x: b.rect.x + origin.0,
                y: b.rect.y + origin.1 - scroll_y,
                w: b.rect.w,
                h: b.rect.h,
            };
            if r.intersect(&clip).is_empty() {
                continue;
            }
            if b.background.a > 0 && r.w > 0.0 && r.h > 0.0 {
                self.page_rects.push(RectPrimitive {
                    rect: r,
                    color: b.background,
                    radius: b.radius,
                    clip: clip_s,
                    stroke: 0.0,
                });
            }
            let bw = &b.border_widths;
            let bc = b.border_color;
            if bc.a > 0 && (bw.top > 0.0 || bw.right > 0.0 || bw.bottom > 0.0 || bw.left > 0.0) {
                let mut band = |x: f32, y: f32, w: f32, h: f32| {
                    if w > 0.0 && h > 0.0 {
                        self.page_rects.push(RectPrimitive {
                            rect: Rect { x, y, w, h },
                            color: bc,
                            radius: 0.0,
                            clip: clip_s,
                            stroke: 0.0,
                        });
                    }
                };
                let inner_h = (r.h - bw.top - bw.bottom).max(0.0);
                band(r.x, r.y, r.w, bw.top);
                band(r.x, r.y + r.h - bw.bottom, r.w, bw.bottom);
                band(r.x, r.y + bw.top, bw.left, inner_h);
                band(r.x + r.w - bw.right, r.y + bw.top, bw.right, inner_h);
            }
        }
        for t in &layout.text_runs {
            let top = t.origin.1 + origin.1 - scroll_y;
            if top > clip.bottom() || top + t.height < clip.y {
                continue;
            }
            let color = t.color;
            for rect in decoration_primitives(
                &t.buffer,
                t.origin.0 + origin.0,
                t.origin.1 + origin.1 - scroll_y,
                color,
                clip_s,
            ) {
                self.page_rects.push(rect);
            }
            self.page_text.push(ShapedRun {
                buffer: t.buffer.clone(),
                x: t.origin.0 + origin.0,
                y: t.origin.1 + origin.1 - scroll_y,
                color,
                clip: clip_s,
            });
        }
    }
}

/// Compute the normalized source rectangle `[u0, v0, u1, v1]` that fills a
/// `target_w` x `target_h` viewport with an image using cover fit
/// (`object-fit: cover`). `focus` is a source-space point (0..=1) around which
/// to center a tighter crop, and `zoom` (>= 1) shrinks the crop window.
pub fn cover_uv(
    image_w: f32,
    image_h: f32,
    target_w: f32,
    target_h: f32,
    focus: (f32, f32),
    zoom: f32,
) -> [f32; 4] {
    let image_w = if image_w.is_finite() {
        image_w.max(1.0)
    } else {
        1.0
    };
    let image_h = if image_h.is_finite() {
        image_h.max(1.0)
    } else {
        1.0
    };
    let target_w = if target_w.is_finite() {
        target_w.max(1.0)
    } else {
        1.0
    };
    let target_h = if target_h.is_finite() {
        target_h.max(1.0)
    } else {
        1.0
    };
    let zoom = if zoom.is_finite() {
        zoom.clamp(1.0, 8.0)
    } else {
        1.0
    };
    let image_aspect = image_w / image_h;
    let target_aspect = target_w / target_h;
    let (base_w, base_h) = if image_aspect > target_aspect {
        (target_aspect / image_aspect, 1.0)
    } else {
        (1.0, image_aspect / target_aspect)
    };
    let w = (base_w / zoom).clamp(0.0, 1.0);
    let h = (base_h / zoom).clamp(0.0, 1.0);
    let fx = if focus.0.is_finite() {
        focus.0.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let fy = if focus.1.is_finite() {
        focus.1.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let u0 = (fx - w * 0.5).clamp(0.0, 1.0 - w);
    let v0 = (fy - h * 0.5).clamp(0.0, 1.0 - h);
    [u0, v0, u0 + w, v0 + h]
}

/// Build paint rectangles for underline/strikethrough/overline decoration
/// spans produced by cosmic-text. `x`/`y` are the run's top-left position in
/// logical pixels; `clip` is applied to every rectangle.
fn decoration_primitives(
    buffer: &Buffer,
    x: f32,
    y: f32,
    base_color: Color,
    clip: Option<Rect>,
) -> Vec<RectPrimitive> {
    let mut rects = Vec::new();
    for line in buffer.layout_runs() {
        for span in line.decorations {
            let glyphs = &line.glyphs[span.glyph_range.clone()];
            if glyphs.is_empty() {
                continue;
            }
            let mut x_min = f32::INFINITY;
            let mut x_max = f32::NEG_INFINITY;
            for glyph in glyphs {
                x_min = x_min.min(glyph.x);
                x_max = x_max.max(glyph.x + glyph.w);
            }
            let width = x_max - x_min;
            if width <= 0.0 {
                continue;
            }
            let data = &span.data;
            let decoration = &data.text_decoration;
            let font_size = span.font_size;
            let color = span
                .color_opt
                .map(cosmic_to_color)
                .or(decoration.underline_color_opt.map(cosmic_to_color))
                .unwrap_or(base_color);
            let thickness = (data.underline_metrics.thickness * font_size)
                .max(1.0)
                .ceil();
            let line_x = x + x_min;
            let mut push = |line_y: f32, thickness: f32| {
                rects.push(RectPrimitive {
                    rect: Rect::new(line_x, line_y, width, thickness),
                    color,
                    radius: 0.0,
                    clip,
                    stroke: 0.0,
                });
            };
            match decoration.underline {
                cosmic_text::UnderlineStyle::None => {}
                cosmic_text::UnderlineStyle::Single => {
                    push(
                        y + line.line_y - data.underline_metrics.offset * font_size,
                        thickness,
                    );
                }
                cosmic_text::UnderlineStyle::Double => {
                    let line_y = y + line.line_y - data.underline_metrics.offset * font_size;
                    push(line_y, thickness);
                    push(line_y + thickness * 2.0, thickness);
                }
            }
            if decoration.strikethrough {
                push(
                    y + line.line_y - data.strikethrough_metrics.offset * font_size,
                    thickness,
                );
            }
            if decoration.overline {
                push(
                    (y + line.line_y - data.ascent * font_size).max(y + line.line_top),
                    thickness,
                );
            }
        }
    }
    rects
}

// ---------------------------------------------------------------------------
// GPU data
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    screen: [f32; 2],
    _pad: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SolidVertex {
    pos: [f32; 2],
    color: [f32; 4],
    local: [f32; 2],
    half: [f32; 2],
    radius: f32,
    clip: [f32; 4],
    stroke: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TextVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
    clip: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ImageVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    clip: [f32; 4],
    opacity: f32,
    _pad: f32,
}

#[derive(Clone, Copy)]
struct GlyphSlot {
    uv: [f32; 4],
    width: u32,
    height: u32,
    left: i32,
    top: i32,
}

struct GpuImage {
    bind_group: wgpu::BindGroup,
    #[allow(dead_code)]
    width: u32,
    #[allow(dead_code)]
    height: u32,
}

const SOLID_ATTRS: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    0 => Float32x2,
    1 => Float32x4,
    2 => Float32x2,
    3 => Float32x2,
    4 => Float32,
    5 => Float32x4,
    6 => Float32
];

const TEXT_ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    0 => Float32x2,
    1 => Float32x2,
    2 => Float32x4,
    3 => Float32x4
];

const IMAGE_ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
    0 => Float32x2,
    1 => Float32x2,
    2 => Float32x4,
    3 => Float32
];

const SOLID_WGSL: &str = r#"
struct Globals {
    screen: vec2<f32>,
    _pad: vec2<f32>,
};
@group(0) @binding(0) var<uniform> globals: Globals;

struct SolidIn {
    @location(0) pos: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) local: vec2<f32>,
    @location(3) half: vec2<f32>,
    @location(4) radius: f32,
    @location(5) clip: vec4<f32>,
    @location(6) stroke: f32,
};

struct SolidOut {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) local: vec2<f32>,
    @location(2) half: vec2<f32>,
    @location(3) radius: f32,
    @location(4) clip: vec4<f32>,
    @location(5) stroke: f32,
};

@vertex
fn vs_solid(in: SolidIn) -> SolidOut {
    var out: SolidOut;
    let ndc = vec2<f32>(
        in.pos.x / globals.screen.x * 2.0 - 1.0,
        1.0 - in.pos.y / globals.screen.y * 2.0
    );
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.color = in.color;
    out.local = in.local;
    out.half = in.half;
    out.radius = in.radius;
    out.clip = in.clip;
    out.stroke = in.stroke;
    return out;
}

fn sd_rounded_box(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_solid(in: SolidOut) -> @location(0) vec4<f32> {
    if (in.clip.z > 0.0) {
        if (in.position.x < in.clip.x || in.position.y < in.clip.y ||
            in.position.x > in.clip.x + in.clip.z || in.position.y > in.clip.y + in.clip.w) {
            discard;
        }
    }
    var alpha = in.color.a;
    if (in.radius > 0.0 || in.stroke > 0.0) {
        let r = min(in.radius, min(in.half.x, in.half.y));
        let d = sd_rounded_box(in.local, in.half, r);
        let aa = fwidth(d) + 0.0001;
        let outer = 1.0 - smoothstep(-aa, aa, d);
        if (in.stroke > 0.0) {
            let inner_half = max(in.half - vec2<f32>(in.stroke, in.stroke), vec2<f32>(0.0, 0.0));
            let inner_r = max(r - in.stroke, 0.0);
            let di = sd_rounded_box(in.local, inner_half, inner_r);
            let inner = 1.0 - smoothstep(-aa, aa, di);
            alpha = alpha * outer * (1.0 - inner);
        } else {
            alpha = alpha * outer;
        }
    }
    return vec4<f32>(in.color.rgb, alpha);
}
"#;

const TEXT_WGSL: &str = r#"
struct Globals {
    screen: vec2<f32>,
    _pad: vec2<f32>,
};
@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var atlas_tex: texture_2d<f32>;
@group(1) @binding(1) var atlas_sampler: sampler;

struct TextIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) clip: vec4<f32>,
};

struct TextOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) clip: vec4<f32>,
};

@vertex
fn vs_text(in: TextIn) -> TextOut {
    var out: TextOut;
    let ndc = vec2<f32>(
        in.pos.x / globals.screen.x * 2.0 - 1.0,
        1.0 - in.pos.y / globals.screen.y * 2.0
    );
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = in.uv;
    out.color = in.color;
    out.clip = in.clip;
    return out;
}

@fragment
fn fs_text(in: TextOut) -> @location(0) vec4<f32> {
    if (in.clip.z > 0.0) {
        if (in.position.x < in.clip.x || in.position.y < in.clip.y ||
            in.position.x > in.clip.x + in.clip.z || in.position.y > in.clip.y + in.clip.w) {
            discard;
        }
    }
    let mask = textureSample(atlas_tex, atlas_sampler, in.uv).r;
    return vec4<f32>(in.color.rgb, in.color.a * mask);
}
"#;

const IMAGE_WGSL: &str = r#"
struct Globals {
    screen: vec2<f32>,
    _pad: vec2<f32>,
};
@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var image_tex: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;

struct ImageIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) clip: vec4<f32>,
    @location(3) opacity: f32,
};

struct ImageOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) clip: vec4<f32>,
    @location(2) opacity: f32,
};

@vertex
fn vs_image(in: ImageIn) -> ImageOut {
    var out: ImageOut;
    let ndc = vec2<f32>(
        in.pos.x / globals.screen.x * 2.0 - 1.0,
        1.0 - in.pos.y / globals.screen.y * 2.0
    );
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = in.uv;
    out.clip = in.clip;
    out.opacity = in.opacity;
    return out;
}

@fragment
fn fs_image(in: ImageOut) -> @location(0) vec4<f32> {
    if (in.clip.z > 0.0) {
        if (in.position.x < in.clip.x || in.position.y < in.clip.y ||
            in.position.x > in.clip.x + in.clip.z || in.position.y > in.clip.y + in.clip.w) {
            discard;
        }
    }
    let sample = textureSample(image_tex, image_sampler, in.uv);
    return vec4<f32>(sample.rgb, sample.a * in.opacity);
}
"#;

// ---------------------------------------------------------------------------
// Renderer
// ---------------------------------------------------------------------------

pub struct Renderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    scale: f32,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    solid_pipeline: wgpu::RenderPipeline,
    text_pipeline: wgpu::RenderPipeline,
    image_pipeline: wgpu::RenderPipeline,
    image_bind_group_layout: wgpu::BindGroupLayout,
    image_sampler: wgpu::Sampler,
    images: HashMap<u64, GpuImage>,
    atlas_texture: wgpu::Texture,
    atlas_bind_group: wgpu::BindGroup,
    atlas_next: (u32, u32),
    atlas_row_height: u32,
    glyphs: HashMap<CacheKey, Option<GlyphSlot>>,
    font_system: FontSystem,
    swash_cache: SwashCache,
    solid_buffer: wgpu::Buffer,
    solid_capacity: u64,
    text_buffer: wgpu::Buffer,
    text_capacity: u64,
    image_buffer: wgpu::Buffer,
    image_capacity: u64,
}

impl Renderer {
    pub fn new(window: Arc<Window>) -> Result<Self, String> {
        let size = window.inner_size();
        let scale = window.scale_factor() as f32;

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance
            .create_surface(window)
            .map_err(|e| format!("failed to create surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            ..Default::default()
        }))
        .map_err(|e| format!("failed to acquire GPU adapter: {e}"))?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("arete.device"),
            ..Default::default()
        }))
        .map_err(|e| format!("failed to create GPU device: {e}"))?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
                )
            })
            .unwrap_or(caps.formats[0]);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
        };
        surface.configure(&device, &config);

        let globals = Globals {
            screen: [config.width as f32, config.height as f32],
            _pad: [0.0; 2],
        };
        let globals_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("arete.globals"),
            contents: bytemuck::bytes_of(&globals),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let globals_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("arete.globals.layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let globals_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("arete.globals.bg"),
            layout: &globals_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buffer.as_entire_binding(),
            }],
        });

        let atlas_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("arete.atlas.layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                    count: None,
                },
            ],
        });

        let atlas_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("arete.glyph_atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let atlas_view = atlas_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let atlas_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("arete.atlas.sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let atlas_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("arete.atlas.bg"),
            layout: &atlas_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&atlas_sampler),
                },
            ],
        });

        let image_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("arete.image.layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let image_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("arete.image.sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let solid_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("arete.solid.wgsl"),
            source: wgpu::ShaderSource::Wgsl(SOLID_WGSL.into()),
        });
        let text_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("arete.text.wgsl"),
            source: wgpu::ShaderSource::Wgsl(TEXT_WGSL.into()),
        });
        let image_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("arete.image.wgsl"),
            source: wgpu::ShaderSource::Wgsl(IMAGE_WGSL.into()),
        });

        let solid_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("arete.solid.pipeline_layout"),
            bind_group_layouts: &[Some(&globals_bgl)],
            immediate_size: 0,
        });
        let text_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("arete.text.pipeline_layout"),
            bind_group_layouts: &[Some(&globals_bgl), Some(&atlas_bgl)],
            immediate_size: 0,
        });
        let image_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("arete.image.pipeline_layout"),
            bind_group_layouts: &[Some(&globals_bgl), Some(&image_bgl)],
            immediate_size: 0,
        });

        let blend = Some(wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        });

        let solid_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("arete.solid.pipeline"),
            layout: Some(&solid_layout),
            vertex: wgpu::VertexState {
                module: &solid_module,
                entry_point: Some("vs_solid"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<SolidVertex>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &SOLID_ATTRS,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &solid_module,
                entry_point: Some("fs_solid"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: std::slice::from_ref(&blend),
            }),
            multiview_mask: None,
            cache: None,
        });

        let text_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("arete.text.pipeline"),
            layout: Some(&text_layout),
            vertex: wgpu::VertexState {
                module: &text_module,
                entry_point: Some("vs_text"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<TextVertex>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &TEXT_ATTRS,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &text_module,
                entry_point: Some("fs_text"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: std::slice::from_ref(&blend),
            }),
            multiview_mask: None,
            cache: None,
        });

        let image_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("arete.image.pipeline"),
            layout: Some(&image_layout),
            vertex: wgpu::VertexState {
                module: &image_module,
                entry_point: Some("vs_image"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<ImageVertex>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &IMAGE_ATTRS,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &image_module,
                entry_point: Some("fs_image"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: std::slice::from_ref(&blend),
            }),
            multiview_mask: None,
            cache: None,
        });

        let mut font_system = FontSystem::new();
        let swash_cache = SwashCache::new();
        // Trigger font discovery up front so the first frame does not stall.
        font_system
            .db_mut()
            .set_monospace_family("Consolas".to_string());
        font_system
            .db_mut()
            .set_sans_serif_family("Segoe UI".to_string());

        let solid_buffer =
            Self::alloc_vertex_buffer(&device, INITIAL_VERTEX_CAPACITY, "arete.solid.vb");
        let text_buffer =
            Self::alloc_vertex_buffer(&device, INITIAL_VERTEX_CAPACITY, "arete.text.vb");
        let image_buffer =
            Self::alloc_vertex_buffer(&device, INITIAL_VERTEX_CAPACITY, "arete.image.vb");

        log::info!(
            "renderer initialized: adapter='{}' backend={:?} format={:?} size={}x{} scale={}",
            adapter.get_info().name,
            adapter.get_info().backend,
            format,
            config.width,
            config.height,
            scale
        );

        Ok(Self {
            surface,
            device,
            queue,
            config,
            scale,
            globals_buffer,
            globals_bind_group,
            solid_pipeline,
            text_pipeline,
            image_pipeline,
            image_bind_group_layout: image_bgl,
            image_sampler,
            images: HashMap::new(),
            atlas_texture,
            atlas_bind_group,
            atlas_next: (0, 0),
            atlas_row_height: 0,
            glyphs: HashMap::new(),
            font_system,
            swash_cache,
            solid_buffer,
            solid_capacity: INITIAL_VERTEX_CAPACITY,
            text_buffer,
            text_capacity: INITIAL_VERTEX_CAPACITY,
            image_buffer,
            image_capacity: INITIAL_VERTEX_CAPACITY,
        })
    }

    pub fn font_system_mut(&mut self) -> &mut FontSystem {
        &mut self.font_system
    }

    pub fn scale_factor(&self) -> f32 {
        self.scale
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        if self.config.width == width && self.config.height == height {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        let globals = Globals {
            screen: [width as f32, height as f32],
            _pad: [0.0; 2],
        };
        self.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));
    }

    pub fn set_scale_factor(&mut self, scale: f32) {
        self.scale = scale.max(0.1);
        self.glyphs.clear();
    }

    /// Upload or replace an RGBA8 image texture identified by `id`. Pixels are
    /// row-major with four bytes per pixel; `rgba` must hold
    /// `width * height * 4` bytes.
    pub fn remove_image(&mut self, id: u64) {
        self.images.remove(&id);
    }

    pub fn set_image(
        &mut self,
        id: u64,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<(), String> {
        if width == 0 || height == 0 {
            return Err("image has zero dimensions".to_string());
        }
        let expected = width as usize * height as usize * 4;
        if rgba.len() < expected {
            return Err(format!(
                "image buffer too small: got {} bytes, need {expected}",
                rgba.len()
            ));
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("arete.image"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let plan = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        };
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &rgba[..expected],
            plan,
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("arete.image.bg"),
            layout: &self.image_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.image_sampler),
                },
            ],
        });
        self.images.insert(
            id,
            GpuImage {
                bind_group,
                width,
                height,
            },
        );
        Ok(())
    }

    fn alloc_vertex_buffer(device: &wgpu::Device, size: u64, label: &str) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn ensure_solid_capacity(&mut self, needed: u64) {
        if needed > self.solid_capacity {
            let cap = needed.next_power_of_two().max(INITIAL_VERTEX_CAPACITY);
            self.solid_buffer = Self::alloc_vertex_buffer(&self.device, cap, "arete.solid.vb");
            self.solid_capacity = cap;
        }
    }

    fn ensure_text_capacity(&mut self, needed: u64) {
        if needed > self.text_capacity {
            let cap = needed.next_power_of_two().max(INITIAL_VERTEX_CAPACITY);
            self.text_buffer = Self::alloc_vertex_buffer(&self.device, cap, "arete.text.vb");
            self.text_capacity = cap;
        }
    }

    fn ensure_image_capacity(&mut self, needed: u64) {
        if needed > self.image_capacity {
            let cap = needed.next_power_of_two().max(INITIAL_VERTEX_CAPACITY);
            self.image_buffer = Self::alloc_vertex_buffer(&self.device, cap, "arete.image.vb");
            self.image_capacity = cap;
        }
    }

    /// Look up a glyph mask in the atlas, rasterizing and uploading it on miss.
    fn slot_for(&mut self, key: CacheKey) -> Option<GlyphSlot> {
        if let Some(slot) = self.glyphs.get(&key) {
            return *slot;
        }
        let slot = self.rasterize(key);
        self.glyphs.insert(key, slot);
        slot
    }

    fn rasterize(&mut self, key: CacheKey) -> Option<GlyphSlot> {
        let (w, h, left, top, mask) = {
            let image = self
                .swash_cache
                .get_image(&mut self.font_system, key)
                .as_ref()?;
            let w = image.placement.width;
            let h = image.placement.height;
            let left = image.placement.left;
            let top = image.placement.top;
            let data = &image.data;
            let mask: Vec<u8> = match image.content {
                SwashContent::Mask => data.clone(),
                SwashContent::Color => {
                    let mut out = Vec::with_capacity((w * h) as usize);
                    for px in data.as_chunks::<4>().0 {
                        let luma = (px[0].max(px[1]).max(px[2]) as u16 * px[3] as u16 / 255) as u8;
                        out.push(luma);
                    }
                    out
                }
                SwashContent::SubpixelMask => {
                    let mut out = Vec::with_capacity((w * h) as usize);
                    for px in data.as_chunks::<3>().0 {
                        out.push(px[0].max(px[1]).max(px[2]));
                    }
                    out
                }
            };
            (w, h, left, top, mask)
        };

        if w == 0 || h == 0 || mask.len() < (w * h) as usize {
            return Some(GlyphSlot {
                uv: [0.0; 4],
                width: 0,
                height: 0,
                left: 0,
                top: 0,
            });
        }

        let (mut nx, mut ny, mut rh) =
            (self.atlas_next.0, self.atlas_next.1, self.atlas_row_height);
        if nx + w + 1 > ATLAS_SIZE {
            nx = 0;
            ny += rh + 1;
            rh = 0;
        }
        if w > ATLAS_SIZE || h > ATLAS_SIZE {
            return None;
        }
        if ny + h > ATLAS_SIZE {
            self.atlas_next.1 = ATLAS_SIZE;
            return None;
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.atlas_texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: nx, y: ny, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &mask,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        rh = rh.max(h);
        self.atlas_next = (nx + w + 1, ny);
        self.atlas_row_height = rh;
        let inv = 1.0 / ATLAS_SIZE as f32;
        Some(GlyphSlot {
            uv: [
                nx as f32 * inv,
                ny as f32 * inv,
                (nx + w) as f32 * inv,
                (ny + h) as f32 * inv,
            ],
            width: w,
            height: h,
            left,
            top,
        })
    }

    fn collect_shaped(&mut self, run: &ShapedRun, out: &mut Vec<TextVertex>) {
        let s = self.scale;
        let clip = run.clip.map(|c| clip_array(c, s));
        for lrun in run.buffer.layout_runs() {
            if run.clip.is_some_and(|c| {
                run.y + lrun.line_top > c.bottom() || run.y + lrun.line_top + lrun.line_height < c.y
            }) {
                continue;
            }
            for glyph in lrun.glyphs {
                // cosmic-text scales glyph-local coordinates, but expects
                // the supplied baseline offset in physical pixels.
                let pg = glyph.physical((0.0, lrun.line_y * s), s);
                let Some(slot) = self.slot_for(pg.cache_key) else {
                    continue;
                };
                if slot.width == 0 || slot.height == 0 {
                    continue;
                }
                let color = glyph.color_opt.map(cosmic_to_color).unwrap_or(run.color);
                let x0 = run.x * s + (pg.x + slot.left) as f32;
                let y0 = run.y * s + (pg.y - slot.top) as f32;
                push_text_quad(out, x0, y0, slot, color, clip);
            }
        }
    }

    fn collect_simple(&mut self, t: &TextPrimitive, out: &mut Vec<TextVertex>) {
        if t.text.is_empty() {
            return;
        }
        let size = t.font_size.max(1.0);
        let line = t.line_height.max(size);
        let mut buffer = Buffer::new_empty(Metrics::new(size, line));
        let wrap_width = match t.max_width {
            Some(w) => w.max(1.0),
            None => 100_000.0,
        };
        buffer.set_size(Some(wrap_width), None);
        buffer.set_wrap(cosmic_text::Wrap::None);
        let weight = if t.weight >= 600 {
            Weight::BOLD
        } else {
            Weight::NORMAL
        };
        let (family, style) = match t.family {
            FontFamily::Sans => (Family::SansSerif, Style::Normal),
            FontFamily::Mono => (Family::Monospace, Style::Normal),
            FontFamily::Inter => (Family::Name("Inter"), Style::Normal),
            FontFamily::Bodoni => (Family::Name("Bodoni Moda"), Style::Normal),
            FontFamily::BodoniItalic => (Family::Name("Bodoni Moda"), Style::Italic),
        };
        let attrs = Attrs::new()
            .family(family)
            .style(style)
            .weight(weight)
            .color(cosmic_text::Color::rgba(
                t.color.r, t.color.g, t.color.b, t.color.a,
            ));
        let align = match t.align {
            TextAlign::Left => None,
            TextAlign::Center => Some(Align::Center),
            TextAlign::Right => Some(Align::Right),
        };
        buffer.set_text(&t.text, &attrs, Shaping::Advanced, align);
        buffer.shape_until_scroll(&mut self.font_system, false);
        let run = ShapedRun {
            buffer: buffer.into(),
            x: t.x,
            y: t.y,
            color: t.color,
            clip: t.clip,
        };
        self.collect_shaped(&run, out);
    }

    /// Draw a scene to the surface and present it.
    pub fn render(&mut self, scene: &Scene) -> Result<(), String> {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                match self.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(f)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                    other => return Err(format!("failed to reacquire frame: {other:?}")),
                }
            }
            other => return Err(format!("failed to acquire frame: {other:?}")),
        };

        let s = self.scale;
        let mut image_vertices: Vec<ImageVertex> = Vec::new();
        let mut image_batches: Vec<(u64, std::ops::Range<u32>)> = Vec::new();
        collect_image_batches(
            &scene.images,
            &self.images,
            &mut image_vertices,
            &mut image_batches,
            s,
        );
        let mut page_image_batches = Vec::new();
        collect_image_batches(
            &scene.page_images,
            &self.images,
            &mut image_vertices,
            &mut page_image_batches,
            s,
        );
        let mut ui_image_batches: Vec<(u64, std::ops::Range<u32>)> = Vec::new();
        collect_image_batches(
            &scene.ui_images,
            &self.images,
            &mut image_vertices,
            &mut ui_image_batches,
            s,
        );

        let mut solid: Vec<SolidVertex> =
            Vec::with_capacity((scene.page_rects.len() + scene.ui_rects.len()) * 6);
        for r in &scene.page_rects {
            push_rect_vertices(&mut solid, r, s);
        }
        let page_solid = solid.len() as u32;
        for r in &scene.ui_rects {
            push_rect_vertices(&mut solid, r, s);
        }
        let total_solid = solid.len() as u32;

        // Retire a full atlas between frames only. Reusing slots while
        // assembling a draw would replace glyphs referenced by earlier quads.
        if self.atlas_next.1 >= ATLAS_SIZE || self.glyphs.len() > 32768 {
            self.glyphs.clear();
            self.swash_cache = SwashCache::new();
            self.atlas_next = (0, 0);
            self.atlas_row_height = 0;
        }
        let mut text: Vec<TextVertex> = Vec::with_capacity(256);
        for run in &scene.page_text {
            self.collect_shaped(run, &mut text);
        }
        let page_text = text.len() as u32;
        for t in &scene.ui_text {
            self.collect_simple(t, &mut text);
        }
        let total_text = text.len() as u32;

        if !image_vertices.is_empty() {
            self.ensure_image_capacity(
                (image_vertices.len() * std::mem::size_of::<ImageVertex>()) as u64,
            );
            self.queue
                .write_buffer(&self.image_buffer, 0, bytemuck::cast_slice(&image_vertices));
        }
        if !solid.is_empty() {
            self.ensure_solid_capacity((solid.len() * std::mem::size_of::<SolidVertex>()) as u64);
            self.queue
                .write_buffer(&self.solid_buffer, 0, bytemuck::cast_slice(&solid));
        }
        if !text.is_empty() {
            self.ensure_text_capacity((text.len() * std::mem::size_of::<TextVertex>()) as u64);
            self.queue
                .write_buffer(&self.text_buffer, 0, bytemuck::cast_slice(&text));
        }

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let clear = wgpu::Color {
            r: scene.clear.r as f64 / 255.0,
            g: scene.clear.g as f64 / 255.0,
            b: scene.clear.b as f64 / 255.0,
            a: 1.0,
        };
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("arete.encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("arete.pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            if !image_batches.is_empty() {
                pass.set_pipeline(&self.image_pipeline);
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_vertex_buffer(0, self.image_buffer.slice(..));
                for (id, range) in &image_batches {
                    if let Some(image) = self.images.get(id) {
                        pass.set_bind_group(1, &image.bind_group, &[]);
                        pass.draw(range.clone(), 0..1);
                    }
                }
            }
            if page_solid > 0 {
                pass.set_pipeline(&self.solid_pipeline);
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_vertex_buffer(0, self.solid_buffer.slice(..));
                pass.draw(0..page_solid, 0..1);
            }
            if !page_image_batches.is_empty() {
                pass.set_pipeline(&self.image_pipeline);
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_vertex_buffer(0, self.image_buffer.slice(..));
                for (id, range) in page_image_batches {
                    if let Some(image) = self.images.get(&id) {
                        pass.set_bind_group(1, &image.bind_group, &[]);
                        pass.draw(range, 0..1);
                    }
                }
            }
            if page_text > 0 {
                pass.set_pipeline(&self.text_pipeline);
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_bind_group(1, &self.atlas_bind_group, &[]);
                pass.set_vertex_buffer(0, self.text_buffer.slice(..));
                pass.draw(0..page_text, 0..1);
            }
            if total_solid > page_solid {
                pass.set_pipeline(&self.solid_pipeline);
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_vertex_buffer(0, self.solid_buffer.slice(..));
                pass.draw(page_solid..total_solid, 0..1);
            }
            if !ui_image_batches.is_empty() {
                pass.set_pipeline(&self.image_pipeline);
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_vertex_buffer(0, self.image_buffer.slice(..));
                for (id, range) in &ui_image_batches {
                    if let Some(image) = self.images.get(id) {
                        pass.set_bind_group(1, &image.bind_group, &[]);
                        pass.draw(range.clone(), 0..1);
                    }
                }
            }
            if total_text > page_text {
                pass.set_pipeline(&self.text_pipeline);
                pass.set_bind_group(0, &self.globals_bind_group, &[]);
                pass.set_bind_group(1, &self.atlas_bind_group, &[]);
                pass.set_vertex_buffer(0, self.text_buffer.slice(..));
                pass.draw(page_text..total_text, 0..1);
            }
        }
        self.queue.submit(Some(encoder.finish()));
        self.queue.present(frame);
        Ok(())
    }
}

fn collect_image_batches(
    layers: &[ImageLayer],
    available: &HashMap<u64, GpuImage>,
    out: &mut Vec<ImageVertex>,
    batches: &mut Vec<(u64, std::ops::Range<u32>)>,
    scale: f32,
) {
    for layer in layers {
        if !available.contains_key(&layer.image) {
            continue;
        }
        let start = out.len() as u32;
        push_image_vertices(out, layer, scale);
        let end = out.len() as u32;
        if end == start {
            continue;
        }
        let merged = if let Some((last_id, range)) = batches.last_mut() {
            if *last_id == layer.image && range.end == start {
                range.end = end;
                true
            } else {
                false
            }
        } else {
            false
        };
        if !merged {
            batches.push((layer.image, start..end));
        }
    }
}

fn clip_array(c: Rect, s: f32) -> [f32; 4] {
    [c.x * s, c.y * s, c.w * s, c.h * s]
}

/// Convert a cosmic-text color to the renderer color type. cosmic-text packs
/// colors as `(a << 24) | (r << 16) | (g << 8) | b`.
fn cosmic_to_color(c: cosmic_text::Color) -> Color {
    let (r, g, b, a) = c.as_rgba_tuple();
    Color::rgba(r, g, b, a)
}

fn push_rect_vertices(out: &mut Vec<SolidVertex>, r: &RectPrimitive, s: f32) {
    if r.color.a == 0 || r.rect.w <= 0.0 || r.rect.h <= 0.0 {
        return;
    }
    let x0 = r.rect.x * s;
    let y0 = r.rect.y * s;
    let x1 = (r.rect.x + r.rect.w) * s;
    let y1 = (r.rect.y + r.rect.h) * s;
    let hx = (x1 - x0) * 0.5;
    let hy = (y1 - y0) * 0.5;
    let cx = x0 + hx;
    let cy = y0 + hy;
    let color = r.color.to_array();
    let clip = r.clip.map(|c| clip_array(c, s)).unwrap_or([0.0; 4]);
    let radius = r.radius.max(0.0) * s;
    let stroke = if r.stroke > 0.0 { r.stroke * s } else { 0.0 };
    let corners = [
        (x0, y0, -hx, -hy),
        (x1, y0, hx, -hy),
        (x1, y1, hx, hy),
        (x0, y0, -hx, -hy),
        (x1, y1, hx, hy),
        (x0, y1, -hx, hy),
    ];
    let _ = (cx, cy);
    for (px, py, lx, ly) in corners {
        out.push(SolidVertex {
            pos: [px, py],
            color,
            local: [lx, ly],
            half: [hx, hy],
            radius,
            clip,
            stroke,
        });
    }
}

fn push_image_vertices(out: &mut Vec<ImageVertex>, layer: &ImageLayer, s: f32) {
    if layer.opacity <= 0.0 || layer.rect.w <= 0.0 || layer.rect.h <= 0.0 {
        return;
    }
    let x0 = layer.rect.x * s;
    let y0 = layer.rect.y * s;
    let x1 = (layer.rect.x + layer.rect.w) * s;
    let y1 = (layer.rect.y + layer.rect.h) * s;
    let [u0, v0, u1, v1] = layer.uv;
    let clip = layer.clip.map(|c| clip_array(c, s)).unwrap_or([0.0; 4]);
    let opacity = layer.opacity.clamp(0.0, 1.0);
    let corners = [
        (x0, y0, u0, v0),
        (x1, y0, u1, v0),
        (x1, y1, u1, v1),
        (x0, y0, u0, v0),
        (x1, y1, u1, v1),
        (x0, y1, u0, v1),
    ];
    for (px, py, u, v) in corners {
        out.push(ImageVertex {
            pos: [px, py],
            uv: [u, v],
            clip,
            opacity,
            _pad: 0.0,
        });
    }
}

fn push_text_quad(
    out: &mut Vec<TextVertex>,
    x0: f32,
    y0: f32,
    slot: GlyphSlot,
    color: Color,
    clip: Option<[f32; 4]>,
) {
    let x1 = x0 + slot.width as f32;
    let y1 = y0 + slot.height as f32;
    let [u0, v0, u1, v1] = slot.uv;
    let c = color.to_array();
    let clip = clip.unwrap_or([0.0; 4]);
    let tl = TextVertex {
        pos: [x0, y0],
        uv: [u0, v0],
        color: c,
        clip,
    };
    let tr = TextVertex {
        pos: [x1, y0],
        uv: [u1, v0],
        color: c,
        clip,
    };
    let br = TextVertex {
        pos: [x1, y1],
        uv: [u1, v1],
        color: c,
        clip,
    };
    let bl = TextVertex {
        pos: [x0, y1],
        uv: [u0, v1],
        color: c,
        clip,
    };
    out.extend_from_slice(&[tl, tr, br, tl, br, bl]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosmic_color_converts_to_rgba_channels() {
        // cosmic-text packs `(a << 24) | (r << 16) | (g << 8) | b`; the renderer
        // must not confuse the packed alpha byte with red.
        let c = cosmic_text::Color::rgba(0x7D, 0xA7, 0xFF, 0x80);
        assert_eq!(cosmic_to_color(c), Color::rgba(0x7D, 0xA7, 0xFF, 0x80));

        let opaque = cosmic_text::Color::rgb(0x7D, 0xA7, 0xFF);
        let converted = cosmic_to_color(opaque);
        assert_eq!(converted.r, 0x7D);
        assert_eq!(converted.g, 0xA7);
        assert_eq!(converted.b, 0xFF);
        assert_eq!(converted.a, 0xFF);
    }

    #[test]
    fn cover_uv_crops_and_zooms_preserving_target_aspect() {
        // Wide image into a narrower viewport: crop the sides evenly.
        let uv = cover_uv(1600.0, 1000.0, 1000.0, 700.0, (0.5, 0.5), 1.0);
        let target_aspect = 1000.0 / 700.0;
        let du = uv[2] - uv[0];
        let dv = uv[3] - uv[1];
        assert!((du * 1600.0 / (dv * 1000.0) - target_aspect).abs() < 1e-4);
        assert!((uv[0] - (1.0 - du) * 0.5).abs() < 1e-4);
        assert_eq!((uv[1], uv[3]), (0.0, 1.0));

        // Zoomed focus near the right edge clamps the crop window inside the image.
        let zoomed = cover_uv(1600.0, 1000.0, 1000.0, 700.0, (0.8, 0.5), 1.5);
        let duz = zoomed[2] - zoomed[0];
        let dvz = zoomed[3] - zoomed[1];
        assert!((duz * 1600.0 / (dvz * 1000.0) - target_aspect).abs() < 1e-4);
        assert!(duz < du && dvz < dv);
        assert!(zoomed[0] >= 0.0 && zoomed[1] >= 0.0);
        assert!(zoomed[2] <= 1.0 && zoomed[3] <= 1.0);
        assert!((zoomed[2] - 1.0).abs() < 1e-4);

        // Portrait-ish source into a wide viewport: crop top/bottom around focus.
        let tall = cover_uv(1000.0, 1600.0, 1400.0, 700.0, (0.5, 0.5), 1.0);
        assert_eq!((tall[0], tall[2]), (0.0, 1.0));
        let tall_h = tall[3] - tall[1];
        assert!((tall_h - 0.3125).abs() < 1e-4);
        assert!((tall[1] - (1.0 - tall_h) * 0.5).abs() < 1e-4);
    }

    #[test]
    fn page_over_background_skips_the_canvas_box() {
        let canvas = arete_layout::PaintBox {
            owner: Default::default(),
            rect: Rect::new(0.0, 0.0, 800.0, 600.0),
            background: Color::rgb(255, 255, 255),
            padding: arete_types::Edges::ZERO,
            border_widths: arete_types::Edges::ZERO,
            border_color: Color::TRANSPARENT,
            radius: 0.0,
        };
        let child = arete_layout::PaintBox {
            owner: Default::default(),
            rect: Rect::new(20.0, 30.0, 120.0, 40.0),
            background: Color::rgb(10, 20, 30),
            padding: arete_types::Edges::ZERO,
            border_widths: arete_types::Edges::ZERO,
            border_color: Color::TRANSPARENT,
            radius: 4.0,
        };
        let layout = PageLayout {
            boxes: vec![canvas, child],
            text_runs: Vec::new(),
            document_height: 600.0,
            links: Vec::new(),
        };
        let clip = Rect::new(0.0, 52.0, 1000.0, 800.0);

        let mut normal = Scene::new(Color::BLACK);
        normal.add_page(&layout, (248.0, 52.0), 0.0, clip);
        assert_eq!(normal.page_rects.len(), 2);

        let mut over = Scene::new(Color::BLACK);
        over.add_page_over_background(&layout, (248.0, 52.0), 0.0, clip);
        assert_eq!(over.page_rects.len(), 1);
        assert_eq!(over.page_rects[0].color, Color::rgb(10, 20, 30));
        assert_eq!(over.page_rects[0].rect, Rect::new(268.0, 82.0, 120.0, 40.0));

        let mut layered = Scene::new(Color::BLACK);
        layered.add_image(ImageLayer {
            image: 1,
            rect: Rect::new(248.0, 52.0, 1000.0, 800.0),
            uv: [0.0, 0.0, 1.0, 1.0],
            opacity: 0.5,
            clip: Some(clip),
        });
        layered.add_image(ImageLayer {
            image: 1,
            rect: Rect::new(248.0, 52.0, 0.0, 800.0),
            uv: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            clip: Some(clip),
        });
        assert_eq!(layered.images.len(), 1);
    }

    #[test]
    fn underlined_text_produces_decoration_rectangles() {
        let mut fonts = FontSystem::new();
        let mut buffer = Buffer::new_empty(Metrics::new(18.0, 24.0));
        buffer.set_size(Some(400.0), None);
        let attrs = Attrs::new()
            .underline(cosmic_text::UnderlineStyle::Single)
            .color(cosmic_text::Color::rgb(0x7D, 0xA7, 0xFF));
        buffer.set_text("Link", &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fonts, false);

        let rects = decoration_primitives(
            &buffer,
            10.0,
            20.0,
            Color::rgb(0x7D, 0xA7, 0xFF),
            Some(Rect::new(0.0, 0.0, 500.0, 500.0)),
        );
        assert_eq!(rects.len(), 1, "one underline span");
        let underline = &rects[0];
        assert_eq!(underline.color, Color::rgb(0x7D, 0xA7, 0xFF));
        assert!(underline.rect.w > 0.0);
        assert!(underline.rect.h >= 1.0);
        assert!(underline.rect.x >= 10.0);
        assert!(
            underline.rect.y > 20.0,
            "underline sits below the run top, got {}",
            underline.rect.y
        );
    }
}
