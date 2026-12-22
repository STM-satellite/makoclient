use std::f32::consts::{FRAC_PI_2, PI};

use glam::Vec3;

/// The walk position after which the arm stroke repeats.
pub(super) const STROKE_PERIOD: f32 = 26.0;
/// Where the stroke's second and third parts start, in walk position within one period.
const PULL_START: f32 = 14.0;
const RECOVER_START: f32 = 22.0;
/// How far from straight ahead (the full half turn) the arms splay at the end of the first part.
const SPLAY: f32 = FRAC_PI_2 + 0.3;
/// The bend of the first part's curve, `BEND * p - p * p`.
const BEND: f32 = 65.0;
pub(super) const KICK_RATE: f32 = 1.0 / 3.0;
pub(super) const KICK_SWING: f32 = 0.3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Stroke {
    pub right_arm: Vec3,
    pub left_arm: Vec3,
    pub right_leg: f32,
    pub left_leg: f32,
}

/// The full swim pose at a walk position, all of it measured on the real client's model parts
/// (`1.21.11-model-pose`).
pub(super) fn stroke(limb_swing: f32) -> Stroke {
    let right_arm = arm(limb_swing.rem_euclid(STROKE_PERIOD));
    Stroke {
        right_arm,
        left_arm: Vec3::new(right_arm.x, -right_arm.y, -right_arm.z),
        right_leg: (limb_swing * KICK_RATE).cos() * KICK_SWING,
        left_leg: (limb_swing * KICK_RATE + PI).cos() * KICK_SWING,
    }
}

/// The right arm: the hands part while the splay grows along a parabola, then the arms swing
/// forward to a quarter turn as the splay closes, then drop back.
fn arm(at: f32) -> Vec3 {
    let (pitch, splay) = if at < PULL_START {
        let curve = |p: f32| BEND * p - p * p;
        (0.0, PI - SPLAY * curve(at) / curve(PULL_START))
    } else if at < RECOVER_START {
        let t = (at - PULL_START) / (RECOVER_START - PULL_START);
        (FRAC_PI_2 * t, PI - SPLAY * (1.0 - t))
    } else {
        let t = (at - RECOVER_START) / (STROKE_PERIOD - RECOVER_START);
        (FRAC_PI_2 * (1.0 - t), PI)
    };
    Vec3::new(pitch, PI, splay)
}

pub(super) const SWIM_HEAD_PITCH: f32 = -45.0;

pub(super) fn head_pitch(pitch_degrees: f32, amount: f32) -> f32 {
    (pitch_degrees + amount * (SWIM_HEAD_PITCH - pitch_degrees)).to_radians()
}

pub(super) fn blend(from: Vec3, to: Vec3, amount: f32) -> Vec3 {
    from + (to - from) * amount
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stroke_repeats_every_period() {
        for step in 0..40 {
            let at = step as f32 * 0.7;
            let a = stroke(at);
            let b = stroke(at + STROKE_PERIOD);
            assert!((a.right_arm - b.right_arm).abs().max_element() < 1e-4);
            assert!((a.left_arm - b.left_arm).abs().max_element() < 1e-4);
        }
    }

    #[test]
    fn the_stroke_has_no_jump_over_a_full_cycle() {
        let step = 0.05;
        let mut last = stroke(0.0);
        let mut at = step;
        while at <= STROKE_PERIOD * 2.0 {
            let now = stroke(at);
            assert!((now.right_arm - last.right_arm).abs().max_element() < 0.1);
            assert!((now.left_arm - last.left_arm).abs().max_element() < 0.1);
            assert!((now.right_leg - last.right_leg).abs() < 0.02);
            assert!((now.left_leg - last.left_leg).abs() < 0.02);
            last = now;
            at += step;
        }
    }

    #[test]
    fn the_arms_mirror_each_other() {
        let s = stroke(3.0);
        assert_eq!(s.right_arm.x, s.left_arm.x);
        assert_eq!(s.right_arm.z, -s.left_arm.z);
    }

    #[test]
    fn the_head_keeps_its_pitch_at_zero_and_turns_to_the_measured_angle_at_one() {
        assert!((head_pitch(30.0, 0.0) - 30f32.to_radians()).abs() < 1e-6);
        assert!((head_pitch(30.0, 1.0) + 45f32.to_radians()).abs() < 1e-6);
        assert!((head_pitch(30.0, 0.5) + 7.5f32.to_radians()).abs() < 1e-6);
    }

    #[test]
    fn blend_returns_the_walk_at_zero_and_the_stroke_at_one() {
        let walk = Vec3::new(0.3, 0.1, -0.2);
        let swim = Vec3::new(1.0, 2.0, 3.0);
        assert_eq!(blend(walk, swim, 0.0), walk);
        assert_eq!(blend(walk, swim, 1.0), swim);
    }
}
