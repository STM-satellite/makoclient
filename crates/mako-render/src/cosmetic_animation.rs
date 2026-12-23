use std::f32::consts::{PI, TAU};

use glam::{Mat4, Vec3};
use serde_json::{Map, Value};

pub const MIN_LOOP_SECONDS: f32 = 1.0;
pub const MAX_LOOP_SECONDS: f32 = 60.0;
pub const MAX_BOB: f32 = 4.0;
pub const MAX_TURNS: f32 = 4.0;
pub const MAX_TILT: f32 = 20.0;
pub const MAX_PULSE: f32 = 0.5;
pub const MAX_SPARKLES: u8 = 16;
const MAX_CYCLES_PER_SECOND: f32 = 2.0;
const SPARKLE_RISE: f32 = 3.5;
const SPARKLE_INSET: f32 = 0.8;
const GOLDEN: f32 = 0.618_034;
const SILVER: f32 = 0.414_214;
const BRONZE: f32 = 0.302_776;
const COPPER: f32 = 0.754_878;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Animation {
    pub loop_seconds: f32,
    pub bob: f32,
    pub bob_cycles: u8,
    pub turns: i8,
    pub tilt: f32,
    pub tilt_cycles: u8,
    pub glow: Option<f32>,
    pub glow_cycles: u8,
    pub sparkles: u8,
    pub sparkle_cycles: u8,
}

impl Animation {
    pub const HALO: Self = Self {
        loop_seconds: 12.0,
        bob: 0.7,
        bob_cycles: 4,
        turns: 1,
        tilt: 6.0,
        tilt_cycles: 3,
        glow: Some(0.3),
        glow_cycles: 4,
        sparkles: 8,
        sparkle_cycles: 6,
    };

    /// Reads the `mako_animation` object of a geometry file. It comes from the network, so every value is bounded
    /// and anything unknown or of the wrong kind is left out.
    pub fn from_value(value: &Value) -> Option<Self> {
        let map = value.as_object()?;
        let number = |key: &str, low: f32, high: f32| {
            map.get(key)
                .and_then(Value::as_f64)
                .map(|found| (found as f32).clamp(low, high))
        };
        let loop_seconds =
            number("loop_seconds", MIN_LOOP_SECONDS, MAX_LOOP_SECONDS).unwrap_or(8.0);
        Some(Self {
            loop_seconds,
            bob: number("bob", 0.0, MAX_BOB).unwrap_or(0.0),
            bob_cycles: cycles(map, "bob_cycles", loop_seconds),
            turns: number("turns", -MAX_TURNS, MAX_TURNS).map_or(0, |turns| turns.round() as i8),
            tilt: number("tilt", 0.0, MAX_TILT).unwrap_or(0.0),
            tilt_cycles: cycles(map, "tilt_cycles", loop_seconds),
            glow: number("glow", 0.0, MAX_PULSE),
            glow_cycles: cycles(map, "glow_cycles", loop_seconds),
            sparkles: number("sparkles", 0.0, f32::from(MAX_SPARKLES))
                .map_or(0, |count| count.round() as u8),
            sparkle_cycles: cycles(map, "sparkle_cycles", loop_seconds),
        })
    }

    /// How far through its loop the animation is, from 0 to 1. `owner` shifts the loop so that two players do not
    /// move together; 0 does not shift it.
    pub fn phase(&self, seconds: f64, owner: u128) -> f32 {
        let folded = (owner >> 64) as u64 ^ owner as u64;
        let shift = (folded.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as f64 / f64::from(1 << 24);
        let turns = seconds / f64::from(self.loop_seconds) + shift;
        wrap(turns.rem_euclid(1.0) as f32)
    }

    /// The movement at `phase` in pixels of the player's body space, about `pivot`.
    pub fn motion(&self, phase: f32, pivot: Vec3) -> Mat4 {
        let phase = wrap(phase);
        let angle = |cycles: u8| TAU * f32::from(cycles) * phase;
        let rise = self.bob * angle(self.bob_cycles).sin();
        let tilt = self.tilt.to_radians();
        let sway = angle(self.tilt_cycles);
        Mat4::from_translation(pivot - Vec3::Y * rise)
            * Mat4::from_rotation_x(tilt * sway.sin())
            * Mat4::from_rotation_z(tilt * 0.6 * sway.cos())
            * Mat4::from_rotation_y(TAU * f32::from(self.turns) * phase)
            * Mat4::from_translation(-pivot)
    }

    /// The brightness of a glowing model at `phase`, or `None` for a model that is lit by the world.
    pub fn brightness(&self, phase: f32) -> Option<f32> {
        let breath = 0.5 - 0.5 * (TAU * f32::from(self.glow_cycles) * wrap(phase)).cos();
        self.glow.map(|pulse| 1.0 - pulse * breath)
    }

    /// Where sparkle `index` is at `phase` and how strong it is, from 0 to 1. A sparkle is born in the middle of
    /// the model's box, rises and fades; its strength is 0 where it starts again. Each one has its own speed and
    /// place, a whole number of rises per loop.
    pub fn sparkle(&self, index: u8, phase: f32, (low, high): (Vec3, Vec3)) -> (Vec3, f32) {
        let phase = wrap(phase);
        let cycles = self.sparkle_cycles.saturating_sub(index % 3).max(1);
        let life = (phase * f32::from(cycles) + scatter(index, GOLDEN)).rem_euclid(1.0);
        let around = TAU
            * (f32::from(index) / f32::from(self.sparkles.max(1)) + f32::from(self.turns) * phase)
            + scatter(index, SILVER)
            - 0.5;
        let centre = (low + high) * 0.5;
        let radius = ((high.x - low.x).min(high.z - low.z) * 0.5 - SPARKLE_INSET).max(0.0)
            * (0.85 + 0.25 * scatter(index, BRONZE));
        let at = centre
            + Vec3::new(
                radius * around.cos(),
                -SPARKLE_RISE * life,
                radius * around.sin(),
            );
        (at, (PI * life).sin().max(0.0))
    }

    /// How big sparkle `index` is next to the biggest one.
    pub fn sparkle_size(&self, index: u8) -> f32 {
        0.6 + 0.4 * scatter(index, COPPER)
    }
}

fn scatter(index: u8, step: f32) -> f32 {
    (f32::from(index) * step).fract()
}

fn cycles(map: &Map<String, Value>, key: &str, loop_seconds: f32) -> u8 {
    let most = (loop_seconds * MAX_CYCLES_PER_SECOND).floor().max(1.0);
    map.get(key)
        .and_then(Value::as_f64)
        .map_or(1.0, |found| (found as f32).round().clamp(1.0, most)) as u8
}

fn wrap(phase: f32) -> f32 {
    if phase.is_finite() {
        phase.rem_euclid(1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const BOUNDS: (Vec3, Vec3) = (Vec3::new(-7.5, -15.0, -7.0), Vec3::new(7.5, -11.0, 7.5));

    fn parse(text: &str) -> Option<Animation> {
        Animation::from_value(&serde_json::from_str(text).unwrap())
    }

    #[test]
    fn the_loop_closes_without_a_jump() {
        let halo = Animation::HALO;
        let pivot = Vec3::new(0.0, -12.0, 0.0);
        let point = Vec3::new(6.0, -12.0, 1.0);
        let at = |phase: f32| halo.motion(phase, pivot).transform_point3(point);
        assert!((at(0.0) - at(0.999_999)).length() < 1e-3);
        assert!((at(0.0) - at(1.0)).length() < 1e-6);
        let end = halo.brightness(0.999_999).unwrap();
        assert!((halo.brightness(0.0).unwrap() - end).abs() < 1e-3);
        for index in 0..halo.sparkles {
            let (first, strength) = halo.sparkle(index, 0.0, BOUNDS);
            let (last, faded) = halo.sparkle(index, 0.999_999, BOUNDS);
            assert!((strength - faded).abs() < 1e-3);
            assert!((first - last).length() < 1e-2 || strength < 1e-3);
        }
        for step in 0..1200 {
            let (now, next) = (step as f32 / 1200.0, (step + 1) as f32 / 1200.0);
            assert!((at(now) - at(next)).length() < 0.1, "{now}");
        }
    }

    #[test]
    fn the_halo_stays_above_the_head() {
        let halo = Animation::HALO;
        let pivot = Vec3::new(0.0, -12.0, 0.0);
        let corners = [(-6.0, -6.0), (6.0, -6.0), (-6.0, 6.0), (6.0, 6.0)];
        for step in 0..240 {
            let motion = halo.motion(step as f32 / 240.0, pivot);
            for (x, z) in corners {
                let low = motion.transform_point3(Vec3::new(x, -11.0, z));
                assert!(low.y < -8.5, "{low}");
            }
        }
    }

    #[test]
    fn values_from_the_network_are_bounded_and_unknown_ones_are_ignored() {
        let wild = parse(
            r#"{"loop_seconds":1e30,"bob":99,"bob_cycles":1e9,"turns":-99,"tilt":-3,
                "glow":7,"sparkles":1e9,"sparkle_cycles":-4,"spin_the_world":true}"#,
        )
        .unwrap();
        assert_eq!(wild.loop_seconds, MAX_LOOP_SECONDS);
        assert_eq!(wild.bob, MAX_BOB);
        assert_eq!(wild.bob_cycles, 120);
        assert_eq!(wild.turns, -4);
        assert_eq!(wild.tilt, 0.0);
        assert_eq!(wild.glow, Some(MAX_PULSE));
        assert_eq!(wild.sparkles, MAX_SPARKLES);
        assert_eq!(wild.sparkle_cycles, 1);
        let odd = parse(r#"{"bob":"high","glow":null,"turns":[1]}"#).unwrap();
        assert_eq!((odd.bob, odd.glow, odd.turns), (0.0, None, 0));
        assert_eq!(odd.brightness(0.3), None);
        assert_eq!(parse("3"), None);
        assert_eq!(parse(r#""halo""#), None);
    }

    #[test]
    fn the_phase_follows_time_and_differs_between_players() {
        let halo = Animation::HALO;
        assert_eq!(halo.phase(0.0, 0), 0.0);
        assert!((halo.phase(3.0, 0) - 0.25).abs() < 1e-6);
        assert!((halo.phase(12.0 * 1000.0 + 3.0, 0) - 0.25).abs() < 1e-6);
        let (a, b) = (halo.phase(3.0, 0xa1 << 100), halo.phase(3.0, 0xb2 << 100));
        assert!((a - b).abs() > 0.01, "{a} {b}");
        assert_eq!(
            halo.motion(f32::NAN, Vec3::ZERO),
            halo.motion(0.0, Vec3::ZERO)
        );
    }
}
