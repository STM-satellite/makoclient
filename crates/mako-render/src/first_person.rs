use std::f32::consts::PI;

use glam::{Mat3, Mat4, Vec3};
use mako_physics::{cos, sin, sqrt_float};

pub const HAND_FOV_DEGREES: f32 = 70.0;
pub const HAND_NEAR: f32 = 0.05;
pub const HAND_FAR: f32 = 100.0;
const SWAY_SCALE: f32 = 0.1;
const MAP_SCALE: f32 = 0.38;
const BOW_FULL_TICKS: f32 = 20.0;
const EAT_FADE_START: f32 = 0.8;
const EAT_EXPONENT: f64 = 27.0;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum HandUse {
    #[default]
    None,
    Block,
    Eat {
        remaining: f32,
        total: f32,
    },
    Bow {
        drawn: f32,
    },
    /// A crossbow being loaded; `charge` is the ticks a full load takes.
    Crossbow {
        drawn: f32,
        charge: f32,
    },
    /// A loaded crossbow at rest in the main hand, held ready to aim.
    Loaded,
    /// A trident aimed for a throw.
    Trident {
        drawn: f32,
    },
    /// A brush at work; `remaining` counts down the ticks of the use.
    Brush {
        remaining: f32,
    },
    /// A goat horn at the mouth: the hand stays, only the model changes.
    Horn,
    /// The spin of a riptide launch.
    Spin,
}

/// Ticks a trident takes to reach its aimed pose.
const TRIDENT_AIM_TICKS: f32 = 10.0;
/// Ticks of one stroke of a brush.
pub const BRUSH_STROKE_TICKS: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HandStyle {
    pub block_swing: bool,
    pub old_block: bool,
    pub old_bow: bool,
    pub old_rod: bool,
    pub old_eat: bool,
    pub use_swing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HandPose {
    /// The left hand (the 1.9+ off hand): the pose mirrored.
    pub left: bool,
    pub style: HandStyle,
    pub lowered: f32,
    pub swing: f32,
    pub bobbing: Bobbing,
    pub using: HandUse,
    pub sway: [f32; 2],
    pub pitch: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapArms {
    pub right: Mat4,
    pub left: Mat4,
}

pub fn hand_projection(aspect: f32) -> Mat4 {
    hand_projection_fov(aspect, HAND_FOV_DEGREES)
}

pub fn hand_projection_fov(aspect: f32, fov_degrees: f32) -> Mat4 {
    Mat4::perspective_rh(
        fov_degrees.to_radians(),
        aspect.max(0.01),
        HAND_NEAR,
        HAND_FAR,
    )
}

fn rot_x(degrees: f32) -> Mat4 {
    Mat4::from_rotation_x(degrees.to_radians())
}

fn rot_y(degrees: f32) -> Mat4 {
    Mat4::from_rotation_y(degrees.to_radians())
}

fn rot_z(degrees: f32) -> Mat4 {
    Mat4::from_rotation_z(degrees.to_radians())
}

fn shift(x: f32, y: f32, z: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, y, z))
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Bobbing {
    pub walked: f32,
    pub amount: f32,
    pub tilt: f32,
}

pub fn bob_matrix(bobbing: Bobbing) -> Mat4 {
    let Bobbing {
        walked,
        amount: bob,
        tilt,
    } = bobbing;
    let phase = -walked * PI;
    let side = sin(phase) * bob;
    shift(side * 0.5, -(cos(phase) * bob).abs(), 0.0)
        * rot_z(side * 3.0)
        * rot_x((cos(phase - 0.2) * bob).abs() * 5.0)
        * rot_x(tilt)
}

pub fn view_roll(degrees: f32) -> Mat4 {
    if degrees == 0.0 {
        Mat4::IDENTITY
    } else {
        rot_z(degrees)
    }
}

const WARP_PORTAL_SPIN: f32 = 20.0;
const WARP_NAUSEA_SPIN: f32 = 7.0;
const WARP_BASE: f32 = 5.0;
const WARP_SHRINK: f32 = 0.04;

pub fn warp_squash(strength: f32) -> f32 {
    let squash = WARP_BASE / (strength * strength + WARP_BASE) - strength * WARP_SHRINK;
    squash * squash
}

pub fn nausea_warp(strength: f32, ticks: f32, nausea: bool) -> Mat4 {
    if strength <= 0.0 {
        return Mat4::IDENTITY;
    }
    let spin = if nausea {
        WARP_NAUSEA_SPIN
    } else {
        WARP_PORTAL_SPIN
    };
    let axis = Vec3::new(0.0, 1.0, 1.0).normalize();
    let angle = (ticks * spin).to_radians();
    Mat4::from_axis_angle(axis, angle)
        * Mat4::from_scale(Vec3::new(1.0 / warp_squash(strength), 1.0, 1.0))
        * Mat4::from_axis_angle(axis, -angle)
}

pub fn camera_bob(enabled: bool, bobbing: Bobbing) -> Mat4 {
    if enabled {
        bob_matrix(bobbing)
    } else {
        Mat4::IDENTITY
    }
}

// The hand mesh already bakes bob_matrix in, so with bobbing off the hand view
// is pre-multiplied by its inverse to keep the hand still.
pub fn hand_bob_correction(enabled: bool, bobbing: Bobbing) -> Mat4 {
    if enabled {
        Mat4::IDENTITY
    } else {
        bob_matrix(bobbing).inverse()
    }
}

fn swing_terms(swing: f32) -> (f32, f32, f32) {
    let root = sqrt_float(swing.max(0.0));
    (
        sin(swing * swing * PI),
        sin(root * PI),
        sin(root * PI * 2.0),
    )
}

fn item_base(lowered: f32, swing: f32) -> Mat4 {
    let (curve, arc, _) = swing_terms(swing);
    shift(0.56, -0.52, -0.72)
        * shift(0.0, lowered * -0.6, 0.0)
        * rot_y(45.0)
        * rot_y(curve * -20.0)
        * rot_z(arc * -20.0)
        * rot_x(arc * -80.0)
        * Mat4::from_scale(Vec3::splat(0.4))
}

/// How far a meal or drink bounces in the hand: `|cos(remaining / 4 pi)| * 0.1` once less than
/// `EAT_FADE_START` of the time is left.
fn eat_bounce(remaining: f32, total: f32) -> f32 {
    if remaining / total.max(1.0) >= EAT_FADE_START {
        0.0
    } else {
        cos(remaining / 4.0 * PI).abs() * 0.1
    }
}

fn eat_shake(remaining: f32, total: f32) -> Mat4 {
    let fraction = remaining / total.max(1.0);
    let bounce = eat_bounce(remaining, total);
    let tuck = 1.0 - f64::from(fraction).powf(EAT_EXPONENT) as f32;
    shift(0.0, bounce, 0.0)
        * shift(tuck * 0.6, tuck * -0.5, 0.0)
        * rot_y(tuck * 90.0)
        * rot_x(tuck * 10.0)
        * rot_z(tuck * 30.0)
}

/// The eating pose of the 1.9+ hand: the same bounce and tuck as 1.8, mirrored for the left.
fn eat_shake_side(remaining: f32, total: f32, side: f32) -> Mat4 {
    let fraction = remaining / total.max(1.0);
    let bounce = eat_bounce(remaining, total);
    let tuck = 1.0 - f64::from(fraction).powf(EAT_EXPONENT) as f32;
    shift(0.0, bounce, 0.0)
        * shift(side * tuck * 0.6, tuck * -0.5, 0.0)
        * rot_y(side * tuck * 90.0)
        * rot_x(tuck * 10.0)
        * rot_z(side * tuck * 30.0)
}

fn old_eat_tilt() -> Mat4 {
    rot_z(-10.0)
}

fn block_pose(old: bool) -> Mat4 {
    if old {
        shift(-0.2, -0.05, 0.0) * rot_y(20.0) * rot_x(-70.0) * rot_y(50.0)
    } else {
        shift(-0.5, 0.2, 0.0) * rot_y(30.0) * rot_x(-80.0) * rot_y(60.0)
    }
}

fn rod_pose() -> Mat4 {
    shift(0.12, 0.04, 0.0) * rot_y(10.0) * rot_z(-8.0)
}

pub fn bow_pull(drawn: f32) -> f32 {
    let f = drawn / BOW_FULL_TICKS;
    ((f * f + f * 2.0) / 3.0).min(1.0)
}

/// A weapon being charged, as a move of the hand on from its resting place, `side` being 1 for
/// the right hand and -1 for the left: an offset, three turns, a tremble once a tenth charged and
/// a stretch along the aim that also pulls it back by `back`. The numbers are the real client's
/// own item matrices, read frame by frame (`1.21.11-hand-pose`, `1.21.11-hand-use`); `ticks`
/// counts the ticks of use plus the part of the tick, less one.
fn charged(side: f32, ticks: f32, pull: f32, offset: Vec3, turns: Vec3, back: f32) -> Mat4 {
    let tremble = if pull > 0.1 {
        sin((ticks - 0.1) * 1.3) * (pull - 0.1) * 0.004
    } else {
        0.0
    };
    shift(side * offset.x, offset.y, offset.z)
        * rot_x(turns.x)
        * rot_y(side * turns.y)
        * rot_z(side * turns.z)
        * shift(0.0, tremble, pull * back)
        * Mat4::from_scale(Vec3::new(1.0, 1.0, 1.0 + pull * 0.2))
        * rot_y(side * -45.0)
}

fn bow_modern(drawn: f32, side: f32) -> Mat4 {
    let ticks = drawn - 1.0;
    charged(
        side,
        ticks,
        bow_pull(ticks),
        Vec3::new(-0.278_57, 0.183_44, 0.157_32),
        Vec3::new(-13.935, 35.3, -9.785),
        0.04,
    )
}

fn crossbow_modern(drawn: f32, charge: f32, side: f32) -> Mat4 {
    let ticks = drawn - 1.0;
    charged(
        side,
        ticks,
        (ticks / charge.max(1.0)).clamp(0.0, 1.0),
        Vec3::new(-0.478_57, -0.094_39, 0.057_31),
        Vec3::new(-11.935, 65.3, -9.785),
        0.04,
    )
}

fn trident_modern(drawn: f32, side: f32) -> Mat4 {
    let ticks = drawn - 1.0;
    charged(
        side,
        ticks,
        (ticks / TRIDENT_AIM_TICKS).clamp(0.0, 1.0),
        Vec3::new(-0.5, 0.7, 0.1),
        Vec3::new(-55.0, 35.3, -9.785),
        0.2,
    )
}

/// The brush's strokes: a swing about its own axis once every ten ticks. The left hand holds
/// it at a place that moves with the stroke.
fn brush_modern(remaining: f32, side: f32) -> Mat4 {
    let stroke = remaining.rem_euclid(BRUSH_STROKE_TICKS) / BRUSH_STROKE_TICKS;
    let angle = -105.0 + 75.0 * cos(stroke * 2.0 * PI);
    let turn = rot_x(10.0) * rot_z(side * -90.0) * rot_x(angle);
    if side > 0.0 {
        shift(-0.25, 0.22, 0.35) * turn
    } else {
        shift(0.1, 0.534_56, 0.297_9) * turn * shift(0.0, 0.22, 0.35)
    }
}

fn bow_pose(drawn: f32, old: bool) -> Mat4 {
    let drawn = drawn - 1.0;
    let pull = bow_pull(drawn);
    let mut m = if old {
        rot_z(-10.0) * rot_y(-8.0) * shift(-0.55, 0.0, 0.0)
    } else {
        rot_z(-18.0) * rot_y(-12.0) * rot_x(-8.0) * shift(-0.9, 0.2, 0.0)
    };
    if pull > 0.1 {
        m *= shift(0.0, sin((drawn - 0.1) * 1.3) * (pull - 0.1) * 0.01, 0.0);
    }
    m *= shift(0.0, 0.0, pull * 0.1);
    let stretch = Mat4::from_scale(Vec3::new(1.0, 1.0, 1.0 + pull * 0.2));
    if !old {
        return m * stretch;
    }
    m * rot_z(-335.0)
        * rot_y(-50.0)
        * shift(0.0, 0.5, 0.0)
        * stretch
        * shift(0.0, -0.5, 0.0)
        * rot_y(50.0)
        * rot_z(335.0)
}

fn map_tilt(pitch: f32) -> f32 {
    let t = (1.0 - pitch / 45.0 + 0.1).clamp(0.0, 1.0);
    -cos(t * PI) * 0.5 + 0.5
}

impl HandPose {
    pub fn light(&self, yaw: f32) -> Mat3 {
        Mat3::from_mat4(bob_matrix(self.bobbing) * rot_x(self.pitch) * rot_y(yaw)).transpose()
    }

    fn bob(&self) -> Mat4 {
        bob_matrix(self.bobbing)
            * rot_x(self.sway[0] * SWAY_SCALE)
            * rot_y(self.sway[1] * SWAY_SCALE)
    }

    fn side(&self) -> f32 {
        if self.left { -1.0 } else { 1.0 }
    }

    pub fn arm(&self) -> Mat4 {
        let (curve, arc, wave) = swing_terms(self.swing);
        let s = self.side();
        self.bob()
            * shift(s * -0.3 * arc, 0.4 * wave, -0.4 * sin(self.swing * PI))
            * shift(s * 0.64, -0.6, -0.72)
            * shift(0.0, self.lowered * -0.6, 0.0)
            * rot_y(s * 45.0)
            * rot_y(s * arc * 70.0)
            * rot_z(s * curve * -20.0)
            * shift(-s, 3.6, 3.5)
            * rot_z(s * 120.0)
            * rot_x(200.0)
            * rot_y(s * -135.0)
            * shift(s * 5.6, 0.0, 0.0)
    }

    /// The held item's matrix in the 1.9 and later style: the arm's swing
    /// offset and turns without the 1.8 scale of 0.4, because the item's own
    /// display transform carries the scale. The left hand is the right one mirrored. An item in
    /// use (eating, drinking, a raised shield) takes no swing.
    pub fn item_modern(&self) -> Mat4 {
        let (curve, arc, wave) = swing_terms(self.swing);
        let s = self.side();
        let rest = shift(s * 0.56, -0.52, -0.72);
        let arm = rest * shift(0.0, self.lowered * -0.6, 0.0);
        match self.using {
            HandUse::Eat { remaining, total } => {
                self.bob() * eat_shake_side(remaining, total, s) * arm
            }
            HandUse::Block => self.bob() * arm,
            HandUse::Bow { drawn } => self.bob() * arm * bow_modern(drawn, s),
            HandUse::Crossbow { drawn, charge } => {
                self.bob() * arm * crossbow_modern(drawn, charge, s)
            }
            HandUse::Trident { drawn } => self.bob() * arm * trident_modern(drawn, s),
            // The brush does not dip as a use starts.
            HandUse::Brush { remaining } => self.bob() * rest * brush_modern(remaining, s),
            HandUse::Loaded if self.swing <= 0.0 => {
                self.bob() * arm * shift(s * -0.641_86, 0.0, 0.0) * rot_y(s * 10.0)
            }
            HandUse::Spin => {
                self.bob() * arm * shift(s * -0.4, 0.8, 0.3) * rot_y(s * 65.0) * rot_z(s * -85.0)
            }
            _ => {
                self.bob()
                    * shift(s * -arc * 0.4, wave * 0.2, -sin(self.swing * PI) * 0.2)
                    * arm
                    * rot_y(s * (45.0 + curve * -20.0))
                    * rot_z(s * arc * -20.0)
                    * rot_x(arc * -80.0)
                    * rot_y(s * -45.0)
            }
        }
    }

    fn map_hold(&self) -> Mat4 {
        let (_, arc, wave) = swing_terms(self.swing);
        let tilt = map_tilt(self.pitch);
        self.bob()
            * shift(-arc * 0.4, wave * 0.2, -sin(self.swing * PI) * 0.2)
            * shift(0.0, 0.04, -0.72)
            * shift(0.0, self.lowered * -1.2, 0.0)
            * shift(0.0, tilt * -0.5, 0.0)
    }

    fn map_frame(&self) -> Mat4 {
        self.map_hold() * rot_x(map_tilt(self.pitch) * -85.0)
    }

    pub fn map(&self) -> Mat4 {
        let (curve, arc, _) = swing_terms(self.swing);
        self.map_frame()
            * rot_y(curve * -20.0)
            * rot_x(arc * -20.0)
            * rot_z(arc * 80.0)
            * Mat4::from_scale(Vec3::splat(MAP_SCALE / 64.0))
            * shift(-64.0, -64.0, 0.0)
    }

    /// A map held in one hand (the other hand has an item): flat to the view at the lower
    /// right, a little under half the size of the two-handed map. Position and size fitted to
    /// the real 1.21.11 frame `map_held_offhand` (`1.21.11-map-shots`): the paper spans x 620 to
    /// 812 and y 238 to 425 of 854 x 480 at 70 degrees, which at the 0.72 depth of the other map
    /// poses is the offset (0.609, -0.196) and the scale 0.00284 per map pixel.
    pub fn map_one_handed(&self) -> Mat4 {
        let (_, arc, wave) = swing_terms(self.swing);
        let s = self.side();
        self.bob()
            * shift(s * -arc * 0.4, wave * 0.2, -sin(self.swing * PI) * 0.2)
            * shift(s * 0.609, -0.196 + self.lowered * -0.6, -0.72)
            * Mat4::from_scale(Vec3::splat(0.00284))
            * shift(-64.0, -64.0, 0.0)
    }

    pub fn map_arms(&self) -> MapArms {
        let frame = self.map_frame() * rot_y(90.0);
        MapArms {
            right: frame * rot_y(54.0) * rot_x(64.0) * rot_z(-62.0) * shift(0.25, -0.85, 0.75),
            left: frame * rot_y(92.0) * rot_x(45.0) * rot_z(41.0) * shift(-0.3, -1.1, 0.45),
        }
    }

    fn used_base(&self, swinging: bool, swing_offset: Mat4) -> Mat4 {
        if swinging {
            swing_offset * item_base(self.lowered, self.swing)
        } else {
            item_base(self.lowered, 0.0)
        }
    }

    pub fn item(&self) -> Mat4 {
        let (_, arc, wave) = swing_terms(self.swing);
        let swing_offset = shift(-arc * 0.4, wave * 0.2, -sin(self.swing * PI) * 0.2);
        let style = self.style;
        let held = match self.using {
            HandUse::None => {
                let held = swing_offset * item_base(self.lowered, self.swing);
                if style.old_rod {
                    held * rod_pose()
                } else {
                    held
                }
            }
            HandUse::Block if style.block_swing || style.use_swing => {
                swing_offset * item_base(self.lowered, self.swing) * block_pose(style.old_block)
            }
            HandUse::Block => item_base(self.lowered, 0.0) * block_pose(style.old_block),
            HandUse::Eat { remaining, total } if style.old_eat => {
                eat_shake(remaining, total)
                    * self.used_base(style.use_swing, swing_offset)
                    * old_eat_tilt()
            }
            HandUse::Eat { remaining, total } => {
                eat_shake(remaining, total) * self.used_base(style.use_swing, swing_offset)
            }
            HandUse::Bow { drawn } => {
                self.used_base(style.use_swing, swing_offset) * bow_pose(drawn, style.old_bow)
            }
            _ => swing_offset * item_base(self.lowered, self.swing),
        };
        self.bob() * held
    }
}

#[cfg(test)]
mod tests {

    /// The steak in the real client's hand, one frame per tick of the meal (`1.21.11-shots-use`
    /// `eat1`, Oracle run 50547519847, 854x480): its top edge sat at row 301 to 308 until the 7th
    /// tick of use, then rose to 250 on the 9th, fell to 296 on the 11th and rose again to 262 on
    /// the 12th. With the use counter u and `remaining = 32 - u + 1` the bounce is flat up to
    /// u = 7, peaks at 9 and 13, is zero at 11 and 15, and halfway on the even ticks.
    #[test]
    fn eat_bounce_follows_the_real_frames_tick_for_tick() {
        let at = |u: u32| eat_bounce(32.0 - u as f32 + 1.0, 32.0);
        for u in 0..=7 {
            assert_eq!(at(u), 0.0, "u {u}");
        }
        for (u, bounce) in [
            (9, 0.1),
            (10, 0.0707),
            (11, 0.0),
            (12, 0.0707),
            (13, 0.1),
            (15, 0.0),
        ] {
            assert!((at(u) - bounce).abs() < 1e-3, "u {u}: {}", at(u));
        }
        // The rise between the 11th and the 9th frame, in rows, over 0.1 block: 46 rows, so the
        // 10th and 12th (0.0707) sit about 13 rows under the peak.
        let rows = |u: u32| 296.0 - 460.0 * f64::from(at(u));
        for (u, real) in [(9, 250.0), (10, 264.0), (11, 296.0), (12, 262.0)] {
            assert!((rows(u) - real).abs() < 3.0, "u {u}: {} vs {real}", rows(u));
        }
    }
    use super::*;

    #[test]
    fn modern_item_rests_at_the_hand_anchor_and_swings_toward_the_center() {
        let rest = HandPose::default().item_modern();
        let anchor = Vec3::new(0.56, -0.52, -0.72);
        assert!((rest.transform_point3(Vec3::ZERO) - anchor).length() < 1e-5);
        assert!((rest.transform_vector3(Vec3::X) - Vec3::X).length() < 1e-5);
        let swung = HandPose {
            swing: 0.5,
            ..HandPose::default()
        }
        .item_modern();
        assert!(swung.transform_point3(Vec3::ZERO).x < anchor.x - 0.1);
    }

    #[test]
    fn hand_light_tracks_the_camera_turn_and_walk() {
        let light = Vec3::new(0.2, 1.0, -0.7).normalize();
        let turned = HandPose {
            pitch: 30.0,
            ..HandPose::default()
        };
        let walking = HandPose {
            bobbing: bobbing(0.31, 0.08),
            ..HandPose::default()
        };
        assert!(
            (turned.light(45.0).transpose() * light - Vec3::new(-0.285831, 0.9573879, -0.04134032))
                .length()
                < 2.0e-6
        );
        assert!(
            (walking.light(0.0).transpose() * light
                - Vec3::new(0.16449556, 0.80941105, -0.56373304))
            .length()
                < 2.0e-6
        );
    }

    fn bobbing(walked: f32, amount: f32) -> Bobbing {
        Bobbing {
            walked,
            amount,
            tilt: 0.0,
        }
    }

    #[test]
    fn the_fall_tilt_pitches_the_view_down_without_moving_it() {
        let tilt = Bobbing {
            tilt: 10.0,
            ..Bobbing::default()
        };
        let m = camera_bob(true, tilt);
        assert!(m.transform_point3(Vec3::ZERO).length() < 1e-6);
        let ahead = m.transform_vector3(Vec3::NEG_Z);
        assert!((ahead.y.asin().to_degrees() - 10.0).abs() < 1e-3, "{ahead}");
        assert_eq!(camera_bob(false, tilt), Mat4::IDENTITY);
    }

    fn at(m: Mat4, p: Vec3) -> Vec3 {
        m.transform_point3(p)
    }

    #[test]
    fn sway_turns_the_item_with_the_lag_of_the_view() {
        let still = at(HandPose::default().item(), Vec3::ZERO);
        let swayed = at(
            HandPose {
                sway: [0.0, 30.0],
                ..HandPose::default()
            }
            .item(),
            Vec3::ZERO,
        );
        assert!((swayed - still).length() > 0.01);
        let none = at(
            HandPose {
                sway: [0.0, 0.0],
                ..HandPose::default()
            }
            .item(),
            Vec3::ZERO,
        );
        assert_eq!(none, still);
    }

    #[test]
    fn the_hand_sits_in_the_lower_right_and_in_front_of_the_camera() {
        let origin = at(HandPose::default().item(), Vec3::ZERO);
        assert!(
            origin.x > 0.3 && origin.y < -0.3 && origin.z < -0.5,
            "{origin}"
        );
        let arm = at(HandPose::default().arm(), Vec3::ZERO);
        assert!(arm.x > 0.2 && arm.y < 0.0 && arm.z < 0.0, "{arm}");
    }

    #[test]
    fn the_held_map_lies_flat_when_looking_ahead_and_faces_you_when_looking_down() {
        let ahead = HandPose::default().map();
        let down = HandPose {
            pitch: 60.0,
            ..HandPose::default()
        }
        .map();
        let up = Vec3::new(0.0, 1.0, 0.0);
        assert!((map_tilt(0.0) - 1.0).abs() < 1e-6);
        assert!(map_tilt(60.0).abs() < 1e-6);
        let flat = ahead.transform_vector3(up).normalize();
        let facing = down.transform_vector3(up).normalize();
        assert!(flat.y < 0.2 && flat.z < -0.9, "{flat}");
        assert!(facing.y > 0.99, "{facing}");
        let centre_ahead = at(ahead, Vec3::new(64.0, 64.0, 0.0));
        let centre_down = at(down, Vec3::new(64.0, 64.0, 0.0));
        assert!((centre_ahead.y - centre_down.y + 0.5).abs() < 1e-4);
    }

    #[test]
    fn the_map_is_held_with_both_arms_in_front_of_the_camera() {
        let looking_down = HandPose {
            pitch: 60.0,
            ..HandPose::default()
        };
        let arms = looking_down.map_arms();
        let right = at(arms.right, Vec3::ZERO);
        let left = at(arms.left, Vec3::ZERO);
        assert!(right.z < 0.0 && left.z < 0.0, "{right} {left}");
        assert!((right - left).length() > 0.1, "{right} {left}");
    }

    #[test]
    fn the_card_tips_with_the_swing_and_ends_at_rest() {
        let rest = HandPose::default();
        let card = |pose: HandPose| at(pose.map(), Vec3::new(64.0, 64.0, 0.0));
        let swung = HandPose { swing: 0.5, ..rest };
        assert!((card(swung) - card(rest)).length() > 0.01);
        let done = HandPose { swing: 1.0, ..rest };
        assert!((card(done) - card(rest)).length() < 1e-4);
    }

    #[test]
    fn lowering_moves_the_hand_down_until_it_is_off_screen() {
        let up = at(HandPose::default().item(), Vec3::ZERO);
        let down = at(
            HandPose {
                lowered: 1.0,
                ..HandPose::default()
            }
            .item(),
            Vec3::ZERO,
        );
        assert!((up.y - down.y - 0.6).abs() < 1e-4, "{up} {down}");
    }

    #[test]
    fn a_swing_moves_the_item_across_the_view_and_ends_at_rest() {
        let rest = at(HandPose::default().item(), Vec3::ZERO);
        let mid = at(
            HandPose {
                swing: 0.5,
                ..HandPose::default()
            }
            .item(),
            Vec3::ZERO,
        );
        let end = at(
            HandPose {
                swing: 1.0,
                ..HandPose::default()
            }
            .item(),
            Vec3::ZERO,
        );
        assert!((mid - rest).length() > 0.2, "{mid} {rest}");
        assert!((end - rest).length() < 1e-3, "{end} {rest}");
    }

    fn blocking(style: HandStyle, swing: f32) -> HandPose {
        HandPose {
            style,
            swing,
            using: HandUse::Block,
            ..HandPose::default()
        }
    }

    #[test]
    fn the_default_style_keeps_the_vanilla_poses() {
        let plain = HandStyle::default();
        let tip = Vec3::new(0.0, 1.0, 0.0);
        let held = |using| HandPose {
            using,
            swing: 0.5,
            ..HandPose::default()
        };
        let styled = |using| HandPose {
            style: plain,
            ..held(using)
        };
        for using in [
            HandUse::None,
            HandUse::Block,
            HandUse::Bow { drawn: 10.0 },
            HandUse::Eat {
                remaining: 10.0,
                total: 32.0,
            },
        ] {
            assert_eq!(at(held(using).item(), tip), at(styled(using).item(), tip));
        }
    }

    #[test]
    fn blocking_ignores_the_swing_unless_block_hit_is_on() {
        let tip = Vec3::new(0.0, 1.0, 0.0);
        let off = HandStyle::default();
        let on = HandStyle {
            block_swing: true,
            ..off
        };
        let rest = at(blocking(on, 0.0).item(), tip);
        assert_eq!(at(blocking(off, 0.0).item(), tip), rest);
        let carried_only = at(blocking(off, 0.5).item(), tip);
        assert!((at(blocking(on, 0.5).item(), tip) - carried_only).length() > 0.1);
        assert!((at(blocking(on, 0.5).item(), tip) - rest).length() > 0.1);
        assert!((at(blocking(on, 1.0).item(), tip) - rest).length() < 1e-3);
    }

    #[test]
    fn use_swing_moves_the_eating_and_bow_hand_only_when_on() {
        let tip = Vec3::new(0.0, 1.0, 0.0);
        let off = HandStyle::default();
        let on = HandStyle {
            use_swing: true,
            ..off
        };
        for using in [
            HandUse::Eat {
                remaining: 10.0,
                total: 32.0,
            },
            HandUse::Bow { drawn: 10.0 },
        ] {
            let pose = |style, swing| {
                at(
                    HandPose {
                        style,
                        swing,
                        using,
                        ..HandPose::default()
                    }
                    .item(),
                    tip,
                )
            };
            assert_eq!(pose(off, 0.5), pose(off, 0.0));
            assert!((pose(on, 0.5) - pose(on, 0.0)).length() > 0.1);
            assert!((pose(on, 0.0) - pose(off, 0.0)).length() < 1e-4);
        }
    }

    #[test]
    fn the_old_block_pose_sits_lower_and_further_right() {
        let new = at(blocking(HandStyle::default(), 0.0).item(), Vec3::ZERO);
        let old = at(
            blocking(
                HandStyle {
                    old_block: true,
                    ..HandStyle::default()
                },
                0.0,
            )
            .item(),
            Vec3::ZERO,
        );
        assert!(old.y < new.y && old.x > new.x, "{old} {new}");
    }

    #[test]
    fn old_bow_eating_and_rod_poses_differ_only_with_their_own_flag() {
        let tip = Vec3::new(0.0, 1.0, 0.0);
        let pose = |style, using| HandPose {
            style,
            using,
            ..HandPose::default()
        };
        let bow = HandUse::Bow { drawn: 12.0 };
        let eat = HandUse::Eat {
            remaining: 8.0,
            total: 32.0,
        };
        let vanilla = HandStyle::default();
        let old_bow = HandStyle {
            old_bow: true,
            ..vanilla
        };
        let old_eat = HandStyle {
            old_eat: true,
            ..vanilla
        };
        let old_rod = HandStyle {
            old_rod: true,
            ..vanilla
        };
        let moved = |a: HandPose, b: HandPose| (at(a.item(), tip) - at(b.item(), tip)).length();
        assert!(moved(pose(old_bow, bow), pose(vanilla, bow)) > 0.05);
        assert_eq!(moved(pose(old_bow, eat), pose(vanilla, eat)), 0.0);
        assert!(moved(pose(old_eat, eat), pose(vanilla, eat)) > 0.05);
        assert_eq!(moved(pose(old_eat, bow), pose(vanilla, bow)), 0.0);
        assert!(moved(pose(old_rod, HandUse::None), pose(vanilla, HandUse::None)) > 0.02);
        assert_eq!(moved(pose(old_rod, bow), pose(vanilla, bow)), 0.0);
    }

    #[test]
    fn old_eating_moves_toward_the_centre_like_1_8() {
        let held = |style, using| {
            at(
                HandPose {
                    style,
                    using,
                    ..HandPose::default()
                }
                .item(),
                Vec3::ZERO,
            )
        };
        let eat = |remaining| HandUse::Eat {
            remaining,
            total: 32.0,
        };
        let vanilla = HandStyle::default();
        let old = HandStyle {
            old_eat: true,
            ..vanilla
        };
        let rest = held(vanilla, HandUse::None);
        assert!((held(old, eat(32.0)) - rest).length() < 1e-4);
        for remaining in [20.0, 12.0, 6.0, 2.0] {
            let old_at = held(old, eat(remaining));
            let vanilla_at = held(vanilla, eat(remaining));
            assert!((old_at - vanilla_at).length() < 1e-3, "{remaining}");
            assert!(
                old_at.x < rest.x && old_at.z > -1.0,
                "{remaining}: {old_at}"
            );
        }
    }

    #[test]
    fn the_old_bow_pose_draws_back_smoothly_and_leaves_blocking_alone() {
        let style = HandStyle {
            old_bow: true,
            ..HandStyle::default()
        };
        let pose = |using| {
            HandPose {
                style,
                using,
                ..HandPose::default()
            }
            .item()
        };
        let mut last = at(pose(HandUse::Bow { drawn: 0.0 }), Vec3::ZERO);
        for step in 1..=40 {
            let now = at(
                pose(HandUse::Bow {
                    drawn: step as f32 * 0.5,
                }),
                Vec3::ZERO,
            );
            assert!(now.is_finite());
            assert!((now - last).length() < 0.05);
            last = now;
        }
        let full = at(pose(HandUse::Bow { drawn: 20.0 }), Vec3::ZERO);
        let rest = at(pose(HandUse::Bow { drawn: 0.0 }), Vec3::ZERO);
        assert!(full.z > rest.z);
        let vanilla = HandPose {
            using: HandUse::Block,
            ..HandPose::default()
        };
        assert_eq!(pose(HandUse::Block), vanilla.item());
    }

    #[test]
    fn a_swing_also_moves_the_empty_arm() {
        let rest = at(HandPose::default().arm(), Vec3::ZERO);
        let mid = at(
            HandPose {
                swing: 0.5,
                ..HandPose::default()
            }
            .arm(),
            Vec3::ZERO,
        );
        assert!((mid - rest).length() > 0.2);
    }

    #[test]
    fn the_left_hand_is_the_right_one_mirrored() {
        let pose = |left| HandPose {
            left,
            swing: 0.3,
            lowered: 0.2,
            ..HandPose::default()
        };
        let mirror = |v: Vec3| Vec3::new(-v.x, v.y, v.z);
        let point = Vec3::new(0.1, 0.2, 0.3);
        for (right, left) in [
            (pose(false).arm(), pose(true).arm()),
            (pose(false).item_modern(), pose(true).item_modern()),
        ] {
            assert!((mirror(at(right, point)) - at(left, mirror(point))).length() < 1e-4);
        }
        let bow = |left| HandPose {
            using: HandUse::Bow { drawn: 20.0 },
            ..pose(left)
        };
        assert!(
            (mirror(at(bow(false).item_modern(), point))
                - at(bow(true).item_modern(), mirror(point)))
            .length()
                < 1e-4
        );
    }

    #[test]
    fn walking_bobs_the_hand() {
        let still = at(HandPose::default().item(), Vec3::ZERO);
        let walking = at(
            HandPose {
                bobbing: bobbing(0.25, 0.1),
                ..HandPose::default()
            }
            .item(),
            Vec3::ZERO,
        );
        assert!((still - walking).length() > 0.01);
        assert_eq!(bob_matrix(bobbing(1.0, 0.0)), Mat4::IDENTITY);
    }

    #[test]
    fn view_roll_is_identity_at_zero_and_rolls_around_the_view_axis() {
        assert_eq!(view_roll(0.0), Mat4::IDENTITY);
        let turned = view_roll(90.0).transform_point3(Vec3::X);
        assert!((turned - Vec3::Y).length() < 1e-5, "{turned}");
        assert!((view_roll(30.0).transform_point3(Vec3::Z) - Vec3::Z).length() < 1e-6);
    }

    #[test]
    fn the_warp_is_off_at_zero_and_stretches_the_view_sideways_as_it_grows() {
        assert_eq!(nausea_warp(0.0, 12.0, true), Mat4::IDENTITY);
        assert!((warp_squash(0.0) - 1.0).abs() < 1e-6);
        let full = warp_squash(1.0);
        assert!((full - (5.0f32 / 6.0 - 0.04).powi(2)).abs() < 1e-6);
        assert!(warp_squash(0.5) > full);
        let along = nausea_warp(1.0, 0.0, false).transform_vector3(Vec3::X);
        assert!((along.x - 1.0 / full).abs() < 1e-5, "{along}");
        let spun = nausea_warp(1.0, 3.0, false);
        assert!((spun.determinant() - 1.0 / full).abs() < 1e-4);
        assert!(spun.transform_vector3(Vec3::new(0.0, 1.0, -1.0)).length() > 0.0);
    }

    #[test]
    fn nausea_spins_slower_than_the_portal() {
        let portal = nausea_warp(0.5, 10.0, false);
        let nausea = nausea_warp(0.5, 10.0, true);
        assert_ne!(portal, nausea);
        let slowed = nausea_warp(0.5, 10.0 * 7.0 / 20.0, false);
        assert!((slowed - nausea).abs_diff_eq(Mat4::ZERO, 1e-4));
    }

    #[test]
    fn view_bobbing_off_is_identity_and_on_moves_the_view() {
        assert_eq!(camera_bob(false, bobbing(0.25, 0.1)), Mat4::IDENTITY);
        assert_eq!(camera_bob(true, bobbing(0.25, 0.0)), Mat4::IDENTITY);
        let moved = camera_bob(true, bobbing(0.25, 0.1)).transform_point3(Vec3::ZERO);
        assert!(moved.length() > 0.01, "{moved}");
    }

    #[test]
    fn the_hand_correction_cancels_the_baked_bob_when_off() {
        let bob = Bobbing {
            tilt: 4.0,
            ..bobbing(0.25, 0.1)
        };
        let cancelled = bob_matrix(bob) * hand_bob_correction(false, bob);
        for (a, b) in cancelled
            .to_cols_array()
            .iter()
            .zip(Mat4::IDENTITY.to_cols_array())
        {
            assert!((a - b).abs() < 1e-5, "{cancelled}");
        }
        assert_eq!(hand_bob_correction(true, bob), Mat4::IDENTITY);
    }

    #[test]
    fn eating_shakes_until_the_last_fifth_and_then_tucks_the_item_in() {
        let early = at(
            HandPose {
                using: HandUse::Eat {
                    remaining: 32.0,
                    total: 32.0,
                },
                ..HandPose::default()
            }
            .item(),
            Vec3::ZERO,
        );
        let rest = at(HandPose::default().item(), Vec3::ZERO);
        assert!((early - rest).length() < 0.05, "{early} {rest}");
        let shaking = |remaining: f32| {
            at(
                HandPose {
                    using: HandUse::Eat {
                        remaining,
                        total: 32.0,
                    },
                    ..HandPose::default()
                }
                .item(),
                Vec3::ZERO,
            )
        };
        assert!((shaking(16.0).y - shaking(18.0).y).abs() > 0.01);
        assert!((shaking(2.0) - rest).length() > 0.1);
    }

    #[test]
    fn blocking_turns_the_sword_across_the_body() {
        let rest = HandPose::default().item();
        let blocking = HandPose {
            using: HandUse::Block,
            ..HandPose::default()
        }
        .item();
        let tip = Vec3::new(0.0, 1.0, 0.0);
        assert!((at(rest, tip) - at(blocking, tip)).length() > 0.1);
    }

    #[test]
    fn drawing_a_bow_pulls_it_back() {
        let pose = |drawn: f32| {
            HandPose {
                using: HandUse::Bow { drawn },
                ..HandPose::default()
            }
            .item()
        };
        assert!(at(pose(20.0), Vec3::ZERO).z > at(pose(0.0), Vec3::ZERO).z);
        assert_eq!(bow_pull(20.0), 1.0);
        assert_eq!(bow_pull(100.0), 1.0);
        assert_eq!(bow_pull(0.0), 0.0);
        assert!(bow_pull(10.0) > 0.4 && bow_pull(10.0) < 0.5);
    }

    fn arm_on_screen(pose: &HandPose, aspect: f32, pixel: Vec3) -> Vec3 {
        use crate::player_model::{PIXEL, PartKind, PlayerPose};
        use mako_world::SkinModel;
        let joint = PlayerPose::default()
            .skeleton(SkinModel::Classic)
            .joint(PartKind::RightArm)
            .matrix();
        hand_projection(aspect).project_point3(at(pose.arm() * joint, pixel * PIXEL))
    }

    #[test]
    fn the_empty_arm_rises_from_the_bottom_right_toward_the_centre() {
        for aspect in [16.0 / 9.0, 4.0 / 3.0, 21.0 / 9.0] {
            let pose = HandPose::default();
            let shoulder = arm_on_screen(&pose, aspect, Vec3::new(-1.0, -2.0, 0.0));
            let hand = arm_on_screen(&pose, aspect, Vec3::new(-1.0, 10.0, 0.0));
            assert!(shoulder.y < -1.0, "{aspect}: {shoulder}");
            assert!(shoulder.x > 0.3 && shoulder.x < 1.0, "{aspect}: {shoulder}");
            assert!(hand.y > -0.8 && hand.y < -0.35, "{aspect}: {hand}");
            assert!(hand.x > 0.25 && hand.x < 0.8, "{aspect}: {hand}");
            assert!(hand.x < shoulder.x, "{aspect}: {hand} {shoulder}");
            assert!(hand.z > 0.0 && hand.z < 1.0, "{aspect}: {hand}");
        }
    }

    #[test]
    fn the_arm_is_as_wide_on_screen_as_in_vanilla() {
        let pose = HandPose::default();
        let aspect = 16.0 / 9.0;
        let a = arm_on_screen(&pose, aspect, Vec3::new(-3.0, 10.0, -2.0));
        let b = arm_on_screen(&pose, aspect, Vec3::new(1.0, 10.0, -2.0));
        let width = (a.truncate() - b.truncate()).length() * 0.5;
        assert!(width > 0.08 && width < 0.2, "{width}");
    }

    #[test]
    fn the_held_item_sits_in_the_bottom_right_of_the_hand_view() {
        let centre =
            hand_projection(16.0 / 9.0).project_point3(at(HandPose::default().item(), Vec3::ZERO));
        assert!(centre.x > 0.5 && centre.x < 0.95, "{centre}");
        assert!(centre.y < -0.7 && centre.y > -1.2, "{centre}");
    }

    #[test]
    fn view_bob_stays_small() {
        let mut most = (0.0f32, 0.0f32, 0.0f32);
        for step in 0..200 {
            let walked = step as f32 * 0.01;
            let m = bob_matrix(bobbing(walked, 0.1));
            let moved = m.transform_point3(Vec3::ZERO);
            most.0 = most.0.max(moved.x.abs());
            most.1 = most.1.max(moved.y.abs());
            let up = m.transform_vector3(Vec3::Y);
            most.2 = most.2.max(up.x.abs().asin().to_degrees());
        }
        assert!(most.0 <= 0.05 + 1e-6, "{most:?}");
        assert!(most.1 <= 0.1 + 1e-6, "{most:?}");
        assert!(most.2 <= 0.3 + 1e-3, "{most:?}");
    }

    #[test]
    fn view_bob_follows_negative_walked_distance() {
        let moved = bob_matrix(bobbing(0.5, 0.1)).transform_point3(Vec3::ZERO);
        assert!((moved.x + 0.05).abs() < 1e-6, "{moved}");
        assert!(moved.y.abs() < 1e-6, "{moved}");
    }

    #[test]
    fn view_bob_is_applied_in_view_space_so_far_terrain_barely_moves() {
        let camera = crate::Camera::new(Vec3::new(0.0, 70.0, 0.0), 0.3, -0.2);
        let aspect = 16.0 / 9.0;
        let bob = camera_bob(true, bobbing(0.37, 0.1));
        let plain = camera.view_proj(aspect);
        let bobbed = camera.view_proj_with(aspect, bob);
        let far = camera.position + camera.forward() * 200.0;
        let shift = bobbed.project_point3(far) - plain.project_point3(far);
        assert!(shift.truncate().length() < 0.02, "{shift}");
        let near = camera.position + camera.forward() * 0.5 + Vec3::Y * -0.2;
        let a = plain.project_point3(near);
        let b = bobbed.project_point3(near);
        assert!((a.truncate() - b.truncate()).length() < 0.2, "{a} {b}");
        assert!(b.z > 0.0 && b.z < 1.0, "{b}");
    }

    #[test]
    fn the_hand_projection_uses_a_fixed_field_of_view() {
        let p = hand_projection(2.0);
        let near = p.project_point3(Vec3::new(0.0, 0.0, -1.0));
        assert!(near.z > 0.0 && near.z < 1.0);
        let top = p.project_point3(Vec3::new(0.0, 0.7, -1.0));
        assert!((top.y - 0.7 / 35f32.to_radians().tan()).abs() < 1e-3);
        let underwater = hand_projection_fov(2.0, 60.0);
        assert!((underwater.y_axis.y - 1.0 / 30f32.to_radians().tan()).abs() < 1e-4);
    }

    #[test]
    fn map_arms_tilt_with_pitch_alongside_the_card() {
        let level = HandPose {
            pitch: 0.0,
            ..HandPose::default()
        };
        let down = HandPose {
            pitch: 60.0,
            ..HandPose::default()
        };
        let delta = level.map_arms().right * down.map_arms().right.inverse();
        let expected_tilt = rot_x(-85.0);
        let up = delta.transform_vector3(Vec3::Y);
        let expected_up = expected_tilt.transform_vector3(Vec3::Y);
        assert!((up - expected_up).length() < 1e-4, "{up} vs {expected_up}");
    }

    #[test]
    fn map_swing_rolls_the_card_without_turning_it_edge_on() {
        let swung = HandPose {
            pitch: 60.0,
            swing: 1.0 / 3.0,
            ..HandPose::default()
        };
        let normal = swung.map().transform_vector3(Vec3::Z).normalize();
        assert!(normal.z > 0.9, "{normal}");
        let up = swung.map().transform_vector3(Vec3::Y).normalize();
        assert!(up.x < -0.9, "{up}");
    }
}
