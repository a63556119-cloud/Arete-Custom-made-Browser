//! State for transient edge panels. Persistent pinning belongs to the profile.
use arete_ui::ChromeLayout;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Drawers {
    pub open: Option<usize>,
    hover: Option<(usize, Instant)>,
    leave: Option<Instant>,
    swipe: Option<(usize, f32, Instant)>,
    drag: Option<(usize, f32)>,
    pub focus: bool,
}

impl Drawers {
    pub fn reset(&mut self) {
        *self = Self {
            focus: self.focus,
            ..Default::default()
        };
    }

    pub fn pointer(&mut self, l: &ChromeLayout, x: f32, y: f32, now: Instant) {
        if self.drag.is_some() {
            return;
        }
        let edge = l.edge(x, y);
        if let Some(side) = edge {
            self.leave = None;
            if self.open == Some(side) {
                self.hover = None;
            } else if self.hover.map(|h| h.0) != edge {
                self.hover = Some((side, now + Duration::from_millis(135)));
            }
        } else {
            self.hover = None;
            if let Some(side) = self.open {
                // Include the inset so the pointer can cross the gap and
                // follow the drawer while it is still moving into view.
                let r = if side == 0 { l.sidebar } else { l.pin_dock };
                let inside = l.in_drawer(side, x, y)
                    || (y >= l.viewport.y
                        && y < r.bottom() + 8.
                        && if side == 0 {
                            x < r.w + 20.
                        } else {
                            x >= l.window.w - r.w - 20.
                        });
                if inside {
                    self.leave = None;
                } else if self.leave.is_none() {
                    self.leave = Some(now + Duration::from_millis(165));
                }
            }
        }
    }
    pub fn grab(&mut self, side: usize, x: f32) {
        self.reset();
        self.drag = Some((side, x));
        self.open = Some(side);
    }
    pub fn drag(&self, x: f32, width: f32) -> Option<(usize, f32)> {
        let (side, start) = self.drag?;
        let dx = if side == 0 { x - start } else { start - x };
        (dx.abs() > 5.).then_some((side, (dx / width.max(1.)).clamp(0., 1.)))
    }
    pub fn release(&mut self, x: f32, width: f32, now: Instant) -> bool {
        let Some((side, _)) = self.drag else {
            return false;
        };
        let open = self.drag(x, width).is_none_or(|(_, v)| v >= 0.26);
        self.reset();
        if open {
            self.open = Some(side);
            self.leave = Some(now + Duration::from_secs(2));
        }
        true
    }
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn swipe(&mut self, delta: f32, now: Instant) -> bool {
        if self.focus || !delta.is_finite() || delta == 0. {
            return false;
        }
        let side = usize::from(delta < 0.);
        let distance = match self.swipe {
            Some((prev, amount, until)) if prev == side && now < until => amount + delta.abs(),
            _ => delta.abs(),
        };
        self.swipe = Some((side, distance, now + Duration::from_millis(140)));
        if distance >= 32. {
            self.hover = None;
            self.open = Some(side);
            self.leave = Some(now + Duration::from_millis(2100));
        }
        true
    }
    pub fn tick(&mut self, now: Instant) -> Option<Instant> {
        if let Some((side, at)) = self.hover
            && now >= at
        {
            self.open = Some(side);
            self.hover = None;
            self.leave = None;
        }
        if self.leave.is_some_and(|at| now >= at) {
            self.reset();
        }
        self.hover.map(|(_, at)| at).or(self.leave)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dwell_travel_and_leave() {
        let now = Instant::now();
        let mut state = Drawers::default();
        for (side, x) in [(0, 1.), (1, 1279.)] {
            let l = ChromeLayout::compute(1280., 800., true)
                .drawers(0., 0., false)
                .with_tabs(8)
                .with_pin_dock(6);
            state.pointer(&l, x, 180., now);
            let wake = state.tick(now).unwrap();
            assert!(state.open.is_none());
            state.tick(wake);
            assert_eq!(state.open, Some(side));
            state.pointer(&l, if side == 0 { 80. } else { 1200. }, 180., wake);
            assert!(state.tick(wake).is_none());
            state.pointer(&l, 640., 400., wake);
            let leave = state.tick(wake).unwrap();
            state.tick(leave);
            assert!(state.open.is_none());
        }
    }
    #[test]
    fn gestures_can_be_cancelled() {
        let mut state = Drawers::default();
        let now = Instant::now();
        state.grab(0, 3.);
        assert_eq!(state.drag(103., 200.), Some((0, 0.5)));
        state.release(20., 200., now);
        assert_eq!(state.open, None);
        state.swipe(15., now);
        state.swipe(20., now);
        assert_eq!(state.open, Some(0));
        state.tick(now + Duration::from_secs(3));
        assert_eq!(state.open, None);
        state.swipe(-55., now);
        assert_eq!(state.open, Some(1));
    }
}
