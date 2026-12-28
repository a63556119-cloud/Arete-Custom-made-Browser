//! Frame-rate independent motion for native chrome transitions. Values are
//! advanced by elapsed time, never by frame count, and can be retargeted at
//! any moment so an interrupted transition continues from its current state.

use std::time::Instant;

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    value: f32,
    velocity: f32,
    target: f32,
    frequency: f32,
}

impl Spring {
    pub fn new(value: f32, frequency: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
            frequency,
        }
    }

    pub fn value(&self) -> f32 {
        self.value
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    /// Advance by `dt` seconds using the exact critically damped solution.
    /// Returns whether the spring is still in motion.
    pub fn step(&mut self, dt: f32) -> bool {
        let dt = dt.clamp(0.0, 0.1);
        let w = self.frequency;
        let offset = self.value - self.target;
        let decay = (-w * dt).exp();
        let next = (offset + (self.velocity + w * offset) * dt) * decay;
        self.velocity = (self.velocity * (1.0 - w * dt) - w * w * offset * dt) * decay;
        self.value = self.target + next;
        if (self.value - self.target).abs() < 0.001 && self.velocity.abs() < 0.02 {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }
}

/// Windows' animation preference (`SPI_GETCLIENTAREAANIMATION`). Read once at
/// startup; when animations are disabled transitions snap to their targets.
#[cfg(windows)]
pub fn reduced_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            std::ptr::addr_of_mut!(enabled).cast(),
            0,
        )
    };
    ok != 0 && enabled == 0
}

#[cfg(not(windows))]
pub fn reduced_motion() -> bool {
    false
}

/// Monotonic clock helper shared by motion users.
pub struct Ticker {
    last: Instant,
}

impl Ticker {
    pub fn new() -> Self {
        Self {
            last: Instant::now(),
        }
    }

    /// Seconds since the previous call, capped so a stalled frame does not
    /// launch an animation past its target.
    pub fn dt(&mut self) -> f32 {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.1);
        self.last = now;
        dt
    }
}

impl Default for Ticker {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_steps_are_frame_rate_independent() {
        let mut fast = Spring::new(0.0, 18.0);
        let mut slow = Spring::new(0.0, 18.0);
        fast.set_target(1.0);
        slow.set_target(1.0);
        for _ in 0..8 {
            fast.step(1.0 / 240.0);
        }
        slow.step(8.0 / 240.0);
        assert!(
            (fast.value() - slow.value()).abs() < 0.01,
            "{fast:?} {slow:?}"
        );
    }

    #[test]
    fn spring_settles_exactly_on_its_target() {
        let mut spring = Spring::new(0.0, 20.0);
        spring.set_target(250.0);
        for _ in 0..240 {
            if !spring.step(1.0 / 60.0) {
                break;
            }
        }
        assert_eq!(spring.value(), 250.0);
    }

    #[test]
    fn retargeting_keeps_position_and_velocity() {
        let mut spring = Spring::new(0.0, 18.0);
        spring.set_target(100.0);
        for _ in 0..10 {
            spring.step(1.0 / 60.0);
        }
        let mid = spring.value();
        spring.set_target(0.0);
        assert_eq!(spring.value(), mid);
        assert!(spring.step(1.0 / 60.0));
    }
}
