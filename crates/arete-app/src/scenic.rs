//! Cinematic landing environments: three illustrated scenes joined by a
//! continuous, scroll-addressable parallax transition. `Travel` is a native
//! port of the supplied reference motion controller; all geometry follows the
//! reference painting math in logical pixels.

use arete_render::{ImageLayer, Renderer, Scene};
use arete_types::Rect;

use crate::DecodedImage;

const PLATES: [&[u8]; 3] = [
    include_bytes!("../assets/scenic/art/afterglow-falls.png"),
    include_bytes!("../assets/scenic/art/first-light.png"),
    include_bytes!("../assets/scenic/art/tidal-moon.png"),
];
const RIDGES: [&[u8]; 3] = [
    include_bytes!("../assets/scenic/layers/far.png"),
    include_bytes!("../assets/scenic/layers/mid.png"),
    include_bytes!("../assets/scenic/layers/near.png"),
];

const TEXTURE_BASE: u64 = 9_000_000;

#[derive(Clone, Copy)]
struct Layer {
    id: u64,
    width: u32,
    height: u32,
}

pub struct Scenic {
    plates: [Layer; 3],
    ridges: [Layer; 3],
}

impl Scenic {
    pub fn upload(renderer: &mut Renderer) -> Option<Self> {
        let mut index = 0;
        let mut upload = |bytes: &[u8], scrim: bool| -> Option<Layer> {
            let mut image: DecodedImage = crate::decode_png(bytes).ok()?;
            if scrim {
                apply_scrim(&mut image.rgba, image.width, image.height);
            }
            let id = TEXTURE_BASE + index;
            index += 1;
            renderer
                .set_image(id, image.width, image.height, &image.rgba)
                .ok()?;
            Some(Layer {
                id,
                width: image.width,
                height: image.height,
            })
        };
        let plates = [
            upload(PLATES[0], true)?,
            upload(PLATES[1], true)?,
            upload(PLATES[2], true)?,
        ];
        let ridges = [
            upload(RIDGES[0], false)?,
            upload(RIDGES[1], false)?,
            upload(RIDGES[2], false)?,
        ];
        Some(Self { plates, ridges })
    }

    /// Paint the continuous landscape for position `p` in `0..=2`.
    pub fn paint(&self, scene: &mut Scene, vp: Rect, p: f32) {
        let (w, h) = (vp.w, vp.h);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let p = p.clamp(0.0, 2.0);
        let i = (p.floor() as usize).min(1);
        let t = p - i as f32;
        let far = 1.20 - 1.74 * t;
        let mid = 1.35 - 1.91 * t;
        let near = 1.53 - 2.14 * t;
        let cut = ((far + 0.08) * h).round();
        let plate_rect = |offset: f32| {
            let scale = (w / 1672.0).max(h / 941.0) * 1.075;
            let pw = 1672.0 * scale;
            let ph = 941.0 * scale;
            let xx = (w - pw) * if w / h < 1.2 { 0.74 } else { 0.62 };
            let yy = (h - ph) * 0.5 + offset;
            Rect::new(vp.x + xx, vp.y + yy, pw, ph)
        };
        let mut image = |layer: Layer, rect: Rect, clip: Rect| {
            scene.add_image(ImageLayer {
                image: layer.id,
                rect,
                uv: [0.0, 0.0, 1.0, 1.0],
                opacity: 1.0,
                clip: Some(clip),
            });
        };
        // The incoming plate is revealed below a moving horizontal cut while
        // the outgoing plate slides up above it.
        if cut < h {
            let next = self.plates[(i + 1).min(2)];
            image(next, plate_rect((1.0 - t) * 0.123 * h), vp);
        }
        if cut > 0.0 {
            let current = self.plates[i];
            image(
                current,
                plate_rect(-t * 0.123 * h),
                Rect::new(vp.x, vp.y, vp.w, cut.min(h)),
            );
        }
        if t > 0.0 && t < 1.0 {
            let lw = w.max(1.46 * h);
            let lh = h * 1024.0 / 1152.0;
            for (layer, anchor) in self.ridges.iter().zip([far, mid, near]) {
                let y = anchor * h - lh * 0.5;
                if y < h && y + lh > 0.0 {
                    image(
                        *layer,
                        Rect::new(vp.x + (w - lw) * 0.5, vp.y + y, lw, lh),
                        vp,
                    );
                }
            }
        }
        let _ = (&self.plates[0].width, &self.plates[0].height);
    }
}

/// Composite the reference's left and bottom gradient scrim into a plate so
/// text stays legible over every environment. The renderer paints solid
/// rectangles only, so the gradient is applied once at upload time.
fn apply_scrim(rgba: &mut [u8], width: u32, height: u32) {
    let (w, h) = (width as usize, height as usize);
    let mut columns = vec![0.0_f32; w];
    for (x, column) in columns.iter_mut().enumerate() {
        let f = x as f32 / w as f32;
        *column = 0.43 * (1.0 - (f / 0.71).min(1.0)).powi(2);
    }
    let mut rows = vec![0.0_f32; h];
    for (y, row) in rows.iter_mut().enumerate() {
        let f = y as f32 / h as f32;
        *row = 0.44 * ((f - 0.76) / 0.24).clamp(0.0, 1.0);
    }
    const TINT: [f32; 3] = [10.0, 8.0, 27.0];
    for (y, row) in rows.iter().enumerate() {
        for (x, column) in columns.iter().enumerate() {
            let alpha = column.max(*row).min(0.6);
            if alpha <= 0.001 {
                continue;
            }
            let i = (y * w + x) * 4;
            for channel in 0..3 {
                let value = f32::from(rgba[i + channel]);
                rgba[i + channel] = (value * (1.0 - alpha) + TINT[channel] * alpha) as u8;
            }
        }
    }
}

/// Interruptible scene travel. Every field mirrors the reference controller:
/// a drag phase follows the pointer through a heavily damped spring, and a
/// release phase follows a timed curve whose initial momentum depends on the
/// measured gesture velocity.
#[derive(Clone, Copy, Debug)]
pub struct Travel {
    pub x: f32,
    goal: f32,
    target: f32,
    v: f32,
    phase: u8,
    measured: f32,
    reduced: bool,
    duration: f32,
    momentum: f32,
    start: f32,
    t: f32,
    lo: f32,
    hi: f32,
}

impl Travel {
    pub fn new(start: f32) -> Self {
        let x = if start.is_finite() {
            start.clamp(0.0, 2.0).round()
        } else {
            0.0
        };
        Self {
            x,
            goal: x,
            target: x,
            v: 0.0,
            phase: 0,
            measured: 0.0,
            reduced: false,
            duration: 0.0,
            momentum: 0.0,
            start: x,
            t: 0.0,
            lo: 0.0,
            hi: 2.0,
        }
    }

    pub fn index(&self) -> usize {
        self.x.round().clamp(0.0, 2.0) as usize
    }

    pub fn active(&self) -> bool {
        self.phase == 2
            || (self.phase == 1
                && ((self.x - self.target).abs() > 0.00004 || self.v.abs() > 0.0005))
    }

    fn arrive(&mut self, k: f32) {
        self.x = k;
        self.goal = k;
        self.target = k;
        self.v = 0.0;
        self.measured = 0.0;
        self.phase = 0;
    }

    pub fn set_reduced(&mut self, flag: bool) {
        if flag && !self.reduced {
            let k = if self.phase == 1 {
                self.target
            } else {
                self.goal
            };
            self.arrive(k.round());
        }
        self.reduced = flag;
    }

    pub fn go(&mut self, k: f32) {
        let k = k.clamp(0.0, 2.0).round();
        if self.reduced || (k - self.x).abs() < 0.00008 {
            self.arrive(k);
            return;
        }
        if self.phase == 2 && k == self.goal {
            return;
        }
        self.phase = 2;
        self.goal = k;
        self.target = k;
        self.start = self.x;
        self.t = 0.0;
        self.measured = 0.0;
        self.duration = 0.245 + 0.79 * (k - self.x).abs().sqrt();
        self.momentum = (self.v * self.duration / (k - self.x)).clamp(0.0, 2.4);
    }

    pub fn step(&mut self, dir: f32) {
        if dir > 0.0 {
            self.go((self.x + 0.0001).floor() + 1.0);
        } else {
            self.go((self.x - 0.0001).ceil() - 1.0);
        }
    }

    pub fn begin(&mut self) {
        self.phase = 1;
        self.target = self.x;
        self.v = 0.0;
        self.measured = 0.0;
        let b = self.x.round();
        self.lo = (b - 1.0).max(0.0);
        self.hi = (b + 1.0).min(2.0);
    }

    pub fn drag(&mut self, d: f32, dt: f32) {
        if !d.is_finite() || !dt.is_finite() {
            return;
        }
        if self.phase != 1 {
            self.begin();
        }
        let current = self.target;
        self.target = (current + d).clamp(self.lo, self.hi);
        let measured = ((self.target - current) / dt.max(0.008)).clamp(-5.0, 5.0);
        if measured * self.measured < 0.0 {
            self.measured = 0.0;
        }
        self.measured += 0.44 * (measured - self.measured);
        if (self.target - self.x) * self.v < 0.0 {
            self.v = 0.0;
        }
    }

    pub fn release(&mut self, hold: f32) {
        if self.phase != 1 {
            return;
        }
        let ahead = 0.074 * self.measured * (-4.0 * hold).exp();
        self.go((self.target + ahead).clamp(self.lo, self.hi).round());
    }

    pub fn advance(&mut self, dt: f32) {
        if dt <= 0.0 || !dt.is_finite() {
            return;
        }
        if self.phase == 1 && !self.reduced {
            let w = 42.0;
            let y = self.x - self.target;
            let u = self.v + w * y;
            let decay = (-w * dt).exp();
            self.x = self.target + (y + u * dt) * decay;
            self.v = (self.v - w * u * dt) * decay;
            if !self.active() {
                self.x = self.target;
                self.v = 0.0;
            }
        } else if self.phase == 2 {
            self.t += dt;
            let q = (self.t / self.duration).min(1.0);
            let r = 1.0 - q;
            if q == 1.0 {
                let goal = self.goal;
                self.arrive(goal);
                return;
            }
            let s = q * q * q * (10.0 + q * (-15.0 + 6.0 * q))
                + self.momentum * q * r * r * r * (1.0 + 3.0 * q);
            let ds = r * r * (30.0 * q * q + self.momentum * (1.0 + 2.0 * q - 15.0 * q * q));
            self.x = self.start + (self.goal - self.start) * s;
            self.v = (self.goal - self.start) * ds / self.duration;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(travel: &mut Travel) {
        for _ in 0..600 {
            travel.advance(1.0 / 60.0);
            if !travel.active() {
                break;
            }
        }
    }

    #[test]
    fn scrim_darkens_the_left_and_bottom_edges() {
        let (w, h) = (100u32, 100u32);
        let mut rgba = vec![255u8; (w * h * 4) as usize];
        apply_scrim(&mut rgba, w, h);
        let px = |x: usize, y: usize| rgba[(y * w as usize + x) * 4];
        assert!(px(0, 50) < px(50, 50));
        assert!(px(50, 99) < px(50, 50));
        assert_eq!(px(99, 0), 255);
    }

    #[test]
    fn go_settles_exactly_on_the_requested_scene() {
        let mut travel = Travel::new(0.0);
        travel.go(2.0);
        settle(&mut travel);
        assert_eq!(travel.x, 2.0);
        assert_eq!(travel.index(), 2);
        assert!(!travel.active());
    }

    #[test]
    fn step_moves_one_scene_and_clamps_at_the_ends() {
        let mut travel = Travel::new(0.0);
        travel.step(1.0);
        settle(&mut travel);
        assert_eq!(travel.x, 1.0);
        travel.step(-1.0);
        settle(&mut travel);
        assert_eq!(travel.x, 0.0);
        travel.step(-1.0);
        settle(&mut travel);
        assert_eq!(travel.x, 0.0);
    }

    #[test]
    fn drag_is_clamped_to_one_boundary_from_the_starting_interval() {
        let mut travel = Travel::new(0.0);
        travel.drag(5.0, 0.016);
        assert_eq!(travel.target, 1.0);
        travel.drag(-9.0, 0.016);
        assert_eq!(travel.target, 0.0);
        travel.release(0.1);
        settle(&mut travel);
        assert!(travel.x <= 1.0);
    }

    #[test]
    fn reversing_midway_keeps_position_and_settles_back() {
        let mut travel = Travel::new(0.0);
        travel.drag(0.6, 0.02);
        for _ in 0..5 {
            travel.advance(1.0 / 60.0);
        }
        let midway = travel.x;
        assert!(midway > 0.0 && midway < 0.7, "{midway}");
        travel.drag(-0.9, 0.02);
        travel.release(0.2);
        settle(&mut travel);
        assert_eq!(travel.x, 0.0);
    }

    #[test]
    fn reduced_motion_snaps_to_the_target() {
        let mut travel = Travel::new(0.0);
        travel.set_reduced(true);
        travel.drag(0.7, 0.02);
        travel.release(0.0);
        assert_eq!(travel.x, 1.0);
    }
}
