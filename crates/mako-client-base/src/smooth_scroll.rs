use std::time::{Duration, Instant};

use winit::event::MouseScrollDelta;

const RATE: f32 = 14.0;
const SETTLE: f32 = 0.05;
const MAX_STEP: f32 = 0.25;
pub const PIXELS_PER_LINE: f32 = 40.0;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SmoothScroll {
    offset: f32,
    target: f32,
    max: f32,
}

impl SmoothScroll {
    pub fn offset(&self) -> f32 {
        self.offset
    }

    pub fn max(&self) -> f32 {
        self.max
    }

    pub fn set_max(&mut self, max: f32) {
        self.max = if max.is_finite() { max.max(0.0) } else { 0.0 };
        self.target = self.target.clamp(0.0, self.max);
        self.offset = self.offset.clamp(0.0, self.max);
    }

    pub fn by(&mut self, delta: f32) {
        if delta.is_finite() {
            self.target = (self.target + delta).clamp(0.0, self.max);
        }
    }

    pub fn reveal(&mut self, start: f32, end: f32, view: f32) {
        if start < self.target {
            self.target = start.clamp(0.0, self.max);
        } else if end > self.target + view {
            self.target = (end - view).clamp(0.0, self.max);
        }
    }

    pub fn reset(&mut self) {
        self.offset = 0.0;
        self.target = 0.0;
    }

    /// Goes straight to `offset`; the next `set_max` limits it to the content.
    pub fn jump(&mut self, offset: f32) {
        let offset = if offset.is_finite() {
            offset.max(0.0)
        } else {
            0.0
        };
        self.offset = offset;
        self.target = offset;
    }

    pub fn finish(&mut self) {
        self.offset = self.target;
    }

    pub fn step(&mut self, seconds: f32) {
        let seconds = if seconds.is_finite() {
            seconds.clamp(0.0, MAX_STEP)
        } else {
            0.0
        };
        let rest = (self.target - self.offset) * (-RATE * seconds).exp();
        self.offset = if rest.abs() < SETTLE {
            self.target
        } else {
            self.target - rest
        };
    }
}

pub fn wheel_lines(delta: MouseScrollDelta) -> f32 {
    match delta {
        MouseScrollDelta::LineDelta(_, y) => y,
        MouseScrollDelta::PixelDelta(p) => p.y as f32 / PIXELS_PER_LINE,
    }
}

/// Turns wheel and touchpad deltas into whole list steps. Touchpads and smooth-scrolling mice send many
/// small deltas (a few pixels or a fraction of a line each); rounding each one on its own drops them all,
/// so the rest is carried over to the next event. A pause or a change of direction starts over.
#[derive(Debug, Clone, Copy, Default)]
pub struct WheelSteps {
    rest: f32,
    last: Option<Instant>,
}

impl WheelSteps {
    pub const fn new() -> Self {
        Self {
            rest: 0.0,
            last: None,
        }
    }

    const IDLE: Duration = Duration::from_millis(500);

    pub fn notches(&mut self, delta: MouseScrollDelta, now: Instant) -> i32 {
        let lines = wheel_lines(delta);
        if !lines.is_finite() {
            return 0;
        }
        let idle = self
            .last
            .is_none_or(|last| now.saturating_duration_since(last) > Self::IDLE);
        if idle || lines * self.rest < 0.0 {
            self.rest = 0.0;
        }
        self.last = Some(now);
        // A full mouse-wheel click is one line; keep it exactly one step.
        if lines.abs() >= 1.0 && lines.fract() == 0.0 {
            self.rest = 0.0;
            return lines as i32;
        }
        self.rest += lines;
        let whole = self.rest.trunc();
        self.rest -= whole;
        whole as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;

    fn run(fps: u32, seconds: f32) -> SmoothScroll {
        let mut scroll = SmoothScroll::default();
        scroll.set_max(500.0);
        scroll.by(200.0);
        let frames = (seconds * fps as f32).round() as u32;
        for _ in 0..frames {
            scroll.step(1.0 / fps as f32);
        }
        scroll
    }

    #[test]
    fn easing_converges_to_the_target() {
        let scroll = run(60, 1.0);
        assert_eq!(scroll.offset(), 200.0);
        let mut later = scroll;
        later.step(1.0 / 60.0);
        assert_eq!(later, scroll);
        let early = run(60, 0.05);
        assert!(early.offset() > 0.0 && early.offset() < 200.0);
    }

    #[test]
    fn easing_is_frame_rate_independent() {
        for seconds in [0.1, 0.2, 0.5] {
            let slow = run(30, seconds).offset();
            let fast = run(240, seconds).offset();
            assert!((slow - fast).abs() < 0.01, "{seconds}: {slow} vs {fast}");
        }
    }

    fn target(mut scroll: SmoothScroll) -> f32 {
        scroll.finish();
        scroll.offset()
    }

    #[test]
    fn target_stays_inside_the_content() {
        let mut scroll = SmoothScroll::default();
        scroll.set_max(100.0);
        scroll.by(-50.0);
        assert_eq!(target(scroll), 0.0);
        scroll.by(400.0);
        assert_eq!(target(scroll), 100.0);
        scroll.set_max(40.0);
        assert_eq!(target(scroll), 40.0);
        scroll.by(f32::NAN);
        assert_eq!(target(scroll), 40.0);
        scroll.reveal(10.0, 20.0, 15.0);
        assert_eq!(target(scroll), 10.0);
        scroll.reveal(30.0, 38.0, 15.0);
        assert_eq!(target(scroll), 23.0);
    }

    #[test]
    fn line_and_pixel_deltas_both_count() {
        assert_eq!(wheel_lines(MouseScrollDelta::LineDelta(0.0, -1.0)), -1.0);
        assert_eq!(wheel_lines(MouseScrollDelta::LineDelta(0.0, 0.25)), 0.25);
        let pixels = MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, 20.0));
        assert_eq!(wheel_lines(pixels), 0.5);
    }

    #[test]
    fn small_deltas_add_up_to_steps() {
        let mut wheel = WheelSteps::default();
        let t = Instant::now();
        let touchpad = MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, 15.0));
        let steps: i32 = (0..8)
            .map(|i| wheel.notches(touchpad, t + Duration::from_millis(i * 10)))
            .sum();
        assert_eq!(steps, 3);
        let hires = MouseScrollDelta::LineDelta(0.0, -0.25);
        let later = t + Duration::from_millis(100);
        let steps: i32 = (0..8).map(|_| wheel.notches(hires, later)).sum();
        assert_eq!(steps, -2);
    }

    #[test]
    fn wheel_clicks_stay_one_step_and_pauses_reset() {
        let mut wheel = WheelSteps::default();
        let t = Instant::now();
        assert_eq!(wheel.notches(MouseScrollDelta::LineDelta(0.0, 1.0), t), 1);
        assert_eq!(wheel.notches(MouseScrollDelta::LineDelta(0.0, -2.0), t), -2);
        assert_eq!(wheel.notches(MouseScrollDelta::LineDelta(0.0, 0.75), t), 0);
        let later = t + Duration::from_secs(1);
        assert_eq!(
            wheel.notches(MouseScrollDelta::LineDelta(0.0, 0.5), later),
            0
        );
    }
}
