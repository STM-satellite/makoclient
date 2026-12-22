//! The camera tilt after the player takes damage in the 1.21.11 client: the view rolls about
//! the look axis for 10 ticks, turned towards the side the hit came from, scaled by the
//! Damage Tilt option. The timing and direction come from `mako_physics_v774::hurt`. A dead
//! player's view rolls the other way and stays so.

use glam::Mat4;
use mako_physics_v774::hurt::{HurtTimer, source_direction};

const TICK_SECONDS: f32 = 0.05;
/// The dying roll stops growing after this many ticks.
const DEATH_TICKS: u8 = 20;
/// The death's age trails the ticks of the hurt countdown by one in the recorded frames.
const DEATH_LAG: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HurtView {
    timer: HurtTimer,
    clock: f32,
    dead_ticks: u8,
}

impl HurtView {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The server says the player was hurt; `dir` is the direction of the hit in degrees,
    /// relative to where the player looks.
    pub fn hit(&mut self, dir: f32) {
        self.timer.hit(dir);
        self.clock = 0.0;
    }

    /// Same, when the damage packet only names the place the hit came from.
    pub fn hit_from(&mut self, source: [f64; 3], position: [f64; 3], yaw: f32) {
        self.hit(source_direction(source, position, yaw));
    }

    fn moving(&self, dead: bool) -> bool {
        self.timer.active() || dead && self.dead_ticks < DEATH_TICKS + DEATH_LAG
    }

    pub fn advance(&mut self, dt: f32, dead: bool) {
        if !dead {
            self.dead_ticks = 0;
        }
        if !self.moving(dead) {
            return;
        }
        self.clock += dt.max(0.0);
        while self.clock >= TICK_SECONDS && self.moving(dead) {
            self.clock -= TICK_SECONDS;
            self.timer.tick();
            if dead {
                self.dead_ticks = (DEATH_TICKS + DEATH_LAG).min(self.dead_ticks + 1);
            }
        }
        if !self.moving(dead) {
            self.clock = 0.0;
        }
    }

    /// The eye transform of the tilt for the Damage Tilt `strength` (0 to 1).
    pub fn eye(&self, strength: f32) -> Mat4 {
        let partial = (self.clock / TICK_SECONDS).clamp(0.0, 1.0);
        let dying = match self.dead_ticks.checked_sub(DEATH_LAG) {
            Some(age) => Mat4::from_rotation_z(death_roll(age, partial).to_radians()),
            None => Mat4::IDENTITY,
        };
        if !self.timer.active() || strength <= 0.0 {
            return dying;
        }
        dying * tilt_matrix(self.timer.roll(partial) * strength, self.timer.dir())
    }
}

/// The roll of a dead player `ticks` into its death, in degrees, fitted to the horizon of real
/// 1.21.11 frames (`1.21.11-shots-death`, Oracle run 50987396760).
pub fn death_roll(ticks: u8, partial: f32) -> f32 {
    let age = (f32::from(ticks) + partial).min(f32::from(DEATH_TICKS));
    40.0 - 8000.0 / (age + 200.0)
}

/// Roll about the view axis, framed by a turn about the vertical to the hit direction.
pub fn tilt_matrix(roll: f32, dir: f32) -> Mat4 {
    Mat4::from_rotation_y((-dir).to_radians())
        * Mat4::from_rotation_z(roll.to_radians())
        * Mat4::from_rotation_y(dir.to_radians())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_view_does_not_tilt() {
        assert_eq!(HurtView::default().eye(1.0), Mat4::IDENTITY);
    }

    #[test]
    fn the_tilt_lasts_ten_ticks() {
        let mut view = HurtView::default();
        view.hit(0.0);
        for _ in 0..9 {
            view.advance(TICK_SECONDS, false);
        }
        assert!(view.moving(false));
        view.advance(TICK_SECONDS, false);
        assert!(!view.moving(false));
        assert_eq!(view.eye(1.0), Mat4::IDENTITY);
    }

    #[test]
    fn strength_scales_the_roll_and_zero_turns_it_off() {
        let mut view = HurtView::default();
        view.hit(0.0);
        for _ in 0..5 {
            view.advance(TICK_SECONDS, false);
        }
        assert_eq!(view.eye(0.0), Mat4::IDENTITY);
        let full = view.timer.roll(0.0);
        let (axis, angle) = glam::Quat::from_mat4(&view.eye(0.5)).to_axis_angle();
        assert!((angle.to_degrees() - (full * 0.5).abs()).abs() < 1e-3);
        assert!(axis.z.abs() > 0.99);
    }

    #[test]
    fn a_hit_from_the_side_rolls_about_a_turned_axis() {
        let straight = tilt_matrix(10.0, 0.0);
        let turned = tilt_matrix(10.0, 90.0);
        assert_ne!(straight, turned);
        // The turn frames the roll, so it keeps its size.
        let (_, a) = glam::Quat::from_mat4(&straight).to_axis_angle();
        let (_, b) = glam::Quat::from_mat4(&turned).to_axis_angle();
        assert!((a - b).abs() < 1e-5);
    }

    #[test]
    fn a_living_player_who_is_hurt_has_no_dying_roll() {
        let mut view = HurtView::default();
        view.hit(0.0);
        view.advance(TICK_SECONDS * 2.5, false);
        let alone = tilt_matrix(view.timer.roll(0.5), 0.0);
        assert!(view.eye(1.0).abs_diff_eq(alone, 1e-3));
    }

    /// Horizon slopes of real 1.21.11 frames long after a death.
    #[test]
    fn the_dying_roll_stops_at_the_recorded_angle() {
        assert_eq!(death_roll(0, 0.0), 0.0);
        let mut view = HurtView::default();
        for _ in 0..60 {
            view.advance(TICK_SECONDS, true);
        }
        let (axis, angle) = glam::Quat::from_mat4(&view.eye(0.0)).to_axis_angle();
        assert!((angle.to_degrees() - 3.636).abs() < 0.01, "{angle}");
        assert!(axis.z > 0.99);
        view.advance(TICK_SECONDS, false);
        assert_eq!(view.eye(1.0), Mat4::IDENTITY);
    }

    /// Horizon slopes of the frames `k` ticks after `kill @p`, hurt roll and dying roll together.
    #[test]
    fn the_roll_of_a_fresh_death_matches_the_recorded_frames() {
        let measured = [
            (2, -13.64),
            (3, -9.65),
            (5, -1.99),
            (8, 1.26),
            (12, 2.23),
            (16, 2.94),
            (20, 3.60),
            (24, 3.64),
        ];
        let mut view = HurtView::default();
        view.hit(0.0);
        let mut ticks = 0;
        for (k, degrees) in measured {
            while ticks < k {
                view.advance(TICK_SECONDS, true);
                ticks += 1;
            }
            let (axis, angle) = glam::Quat::from_mat4(&view.eye(1.0)).to_axis_angle();
            let ours = angle.to_degrees() * axis.z.signum();
            assert!(
                (ours - degrees).abs() < 0.5,
                "frame {k}: ours {ours}, real {degrees}"
            );
        }
    }

    #[test]
    fn a_new_hit_restarts_the_tilt() {
        let mut view = HurtView::default();
        view.hit(0.0);
        for _ in 0..6 {
            view.advance(TICK_SECONDS, false);
        }
        view.hit(45.0);
        assert!(view.eye(1.0).abs_diff_eq(Mat4::IDENTITY, 1e-4));
        assert!(view.moving(false));
    }
}
