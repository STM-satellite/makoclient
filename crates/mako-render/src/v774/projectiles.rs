//! Arrow and trident models for the v774 entity pass.
//!
//! The shapes come from the box-UV layout of the textures in the player's
//! jar (`textures/entity/projectiles/arrow.png` and
//! `textures/entity/trident.png`, both 32 x 32), read as data:
//! - Arrow (turned 45 degrees about its shaft): the shaft strip is 32 x 5 at (0, 0), a 16 x 5 plane whose back
//!   side is the mirrored right half; the end strip at (0, 5) holds two
//!   5 x 5 squares, both sides of the fletching cap. The 1.8.9 arrow (same
//!   shaft and cap sizes) is drawn 0.05625 blocks per texel, checked side by
//!   side with the real client; that scale is kept.
//! - Trident: five boxes unfold from the texture: a 1 x 25 x 1 pole at
//!   (0, 6), a 3 x 2 x 1 crossbar at (4, 0), a 1 x 4 x 1 middle prong at
//!   (0, 0) and two 1 x 4 x 1 side prongs sharing (4, 3).

use glam::{Mat3, Mat4, Vec3};

use super::mob_models::{MobQuad, push_cube};
use crate::mob_parts::{Cube, c};

/// Size of `arrow.png`, `spectral_arrow.png`, `tipped_arrow.png` and `trident.png`.
pub const PROJECTILE_TEX_SIZE: [u32; 2] = [32, 32];

/// Blocks per arrow texel (see the module notes).
const ARROW_SCALE: f32 = 0.05625;
/// The shaft reaches this many texels in front of the arrow's position and
/// the rest behind it, so a stuck arrow (0.05 blocks back from the hit point)
/// shows about three quarters of its shaft.
const ARROW_FRONT: f32 = 4.0;
const ARROW_LENGTH: f32 = 16.0;
/// Half the width of the planes, a little narrower than the 5 texel strips they show: the
/// fletching of the real 1.21.11 client is about 0.8 of five texels (`1.21.11-shots-objects`).
const ARROW_HALF_WIDTH: f32 = 2.0;

/// Trident boxes in model space (y down, prongs at negative y).
static TRIDENT_CUBES: [Cube; 5] = [
    c([0.0, 6.0], [-0.5, 2.0, -0.5], [1.0, 25.0, 1.0]),
    c([4.0, 0.0], [-1.5, 0.0, -0.5], [3.0, 2.0, 1.0]),
    c([4.0, 3.0], [-2.5, -3.0, -0.5], [1.0, 4.0, 1.0]),
    c([0.0, 0.0], [-0.5, -4.0, -0.5], [1.0, 4.0, 1.0]),
    c([4.0, 3.0], [1.5, -3.0, -0.5], [1.0, 4.0, 1.0]).flip(),
];

/// The rotation that turns local +Z to the flight direction of `yaw` and
/// `pitch` (degrees; yaw 0 flies to +Z, 90 to +X, positive pitch flies up).
pub fn flight_rotation(yaw: f32, pitch: f32) -> Mat4 {
    Mat4::from_rotation_y(yaw.to_radians()) * Mat4::from_rotation_x(-pitch.to_radians())
}

/// The quiver of a freshly stuck arrow or trident: a tilt in degrees.
pub fn shake_tilt(shake: f32) -> f32 {
    if shake <= 0.0 {
        0.0
    } else {
        -(shake * 3.0).sin() * shake
    }
}

/// One textured plane seen from both sides. `corners` run around the plane
/// with `front` texels (u0, v0, u1, v1 on a 32 x 32 texture) on its front;
/// the back side uses `back` mirrored so the texture reads the same way.
fn plane(out: &mut Vec<MobQuad>, m: Mat4, corners: [Vec3; 4], front: [f32; 4], back: [f32; 4]) {
    let size = PROJECTILE_TEX_SIZE[0] as f32;
    let uv = |r: [f32; 4]| {
        let [u0, v0, u1, v1] = r.map(|t| t / size);
        [[u0, v0], [u1, v0], [u1, v1], [u0, v1]]
    };
    let world = corners.map(|p| m.transform_point3(p));
    let normal = (world[3] - world[0])
        .cross(world[2] - world[0])
        .normalize_or_zero();
    out.push(MobQuad {
        corners: world,
        uvs: uv(front),
        normal,
        part: "arrow",
        overlay: false,
        translucent: false,
    });
    let [b0, b1, b2, b3] = uv(back);
    out.push(MobQuad {
        corners: [world[1], world[0], world[3], world[2]],
        uvs: [b1, b0, b3, b2],
        normal: -normal,
        part: "arrow",
        overlay: false,
        translucent: false,
    });
}

/// Pushes an arrow at `position` (relative to the render origin) flying
/// along `rotation` ([`flight_rotation`]). Clears `out` first.
pub fn arrow_quads(position: Vec3, rotation: Mat4, out: &mut Vec<MobQuad>) {
    out.clear();
    // The fletching planes are turned 45 degrees about the shaft, so a
    // level arrow seen end-on shows an X, not a + (real client, scenario 15).
    let m = Mat4::from_translation(position)
        * rotation
        * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_4)
        * Mat4::from_scale(Vec3::splat(ARROW_SCALE));
    let (front, back) = (ARROW_FRONT, ARROW_FRONT - ARROW_LENGTH);
    let w = ARROW_HALF_WIDTH;
    // u runs from the fletching (0) to the head (16); the back side's
    // mirrored half meets it at the head.
    let shaft_front = [0.0, 0.0, ARROW_LENGTH, 5.0];
    let shaft_back = [2.0 * ARROW_LENGTH, 0.0, ARROW_LENGTH, 5.0];
    let p = Vec3::new;
    // Corner order: back-top, front-top, front-bottom, back-bottom of each plane.
    plane(
        out,
        m,
        [
            p(0.0, w, back),
            p(0.0, w, front),
            p(0.0, -w, front),
            p(0.0, -w, back),
        ],
        shaft_front,
        shaft_back,
    );
    plane(
        out,
        m,
        [
            p(-w, 0.0, back),
            p(-w, 0.0, front),
            p(w, 0.0, front),
            p(w, 0.0, back),
        ],
        shaft_front,
        shaft_back,
    );
    plane(
        out,
        m,
        [
            p(-w, w, back),
            p(w, w, back),
            p(w, -w, back),
            p(-w, -w, back),
        ],
        [0.0, 5.0, 5.0, 10.0],
        [10.0, 5.0, 5.0, 10.0],
    );
}

/// The prongs' flat side stands upright in the flight direction in the real client: a trident
/// thrown straight away from the player shows a vertical bar of prongs (the `trident_glint` frames
/// of `1.21.11-projectile-shots`); without this roll ours lay on its side.
const TRIDENT_ROLL: f32 = std::f32::consts::FRAC_PI_2;

/// Pushes a thrown trident at `position` with its prongs along `rotation`
/// ([`flight_rotation`]); the prongs start at the position. Clears `out`.
pub fn trident_quads(position: Vec3, rotation: Mat4, out: &mut Vec<MobQuad>) {
    out.clear();
    // Model space has y down with the prongs at negative y: flip it upright,
    // then turn up (+Y) into the flight direction (+Z).
    let m = Mat4::from_translation(position)
        * rotation
        * Mat4::from_rotation_z(TRIDENT_ROLL)
        * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2)
        * Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0));
    let inv = [
        1.0 / PROJECTILE_TEX_SIZE[0] as f32,
        1.0 / PROJECTILE_TEX_SIZE[1] as f32,
    ];
    for cube in &TRIDENT_CUBES {
        push_cube(out, m, cube, inv, "trident", false, false);
    }
}

/// Appends the trident held in a hand: the thrown trident's model under the item's own display
/// matrix, turned over as its definition draws it (model y down), sampling its texture at the
/// corner of a square sheet `atlas_size` pixels wide.
pub fn held_trident_quads(matrix: Mat4, light: Mat3, atlas_size: f32, out: &mut Vec<MobQuad>) {
    let m = matrix * Mat4::from_scale(Vec3::new(1.0, -1.0, -1.0));
    let first = out.len();
    for cube in &TRIDENT_CUBES {
        push_cube(out, m, cube, [1.0 / atlas_size; 2], "trident", false, false);
    }
    for quad in &mut out[first..] {
        quad.normal = (light * quad.normal).normalize_or_zero();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn centre(quads: &[MobQuad]) -> Vec3 {
        let sum: Vec3 = quads.iter().flat_map(|q| q.corners).sum();
        sum / (quads.len() * 4) as f32
    }

    fn extent_along(quads: &[MobQuad], axis: Vec3) -> (f32, f32) {
        let dots = quads.iter().flat_map(|q| q.corners).map(|c| c.dot(axis));
        dots.fold((f32::MAX, f32::MIN), |(lo, hi), d| (lo.min(d), hi.max(d)))
    }

    #[test]
    fn the_flight_rotation_points_local_forward_along_yaw_and_pitch() {
        let ahead = flight_rotation(0.0, 0.0).transform_vector3(Vec3::Z);
        assert!((ahead - Vec3::Z).length() < 1e-5);
        let east = flight_rotation(90.0, 0.0).transform_vector3(Vec3::Z);
        assert!((east - Vec3::X).length() < 1e-5, "{east}");
        let up = flight_rotation(0.0, 90.0).transform_vector3(Vec3::Z);
        assert!((up - Vec3::Y).length() < 1e-5, "{up}");
    }

    #[test]
    fn an_arrow_is_three_double_sided_planes_mostly_behind_its_position() {
        let mut quads = Vec::new();
        arrow_quads(Vec3::ZERO, flight_rotation(90.0, 0.0), &mut quads);
        assert_eq!(quads.len(), 6);
        let (lo, hi) = extent_along(&quads, Vec3::X);
        assert!((hi - 4.0 * ARROW_SCALE).abs() < 1e-5, "{hi}");
        assert!((lo + 12.0 * ARROW_SCALE).abs() < 1e-5, "{lo}");
        for pair in quads.chunks(2) {
            assert!((pair[0].normal + pair[1].normal).length() < 1e-5);
            assert!(pair[0].normal.length() > 0.99);
        }
    }

    #[test]
    fn the_fletching_planes_are_turned_a_diagonal_about_the_shaft() {
        let mut quads = Vec::new();
        arrow_quads(Vec3::ZERO, Mat4::IDENTITY, &mut quads);
        // Seen end-on, a level arrow draws an X: no plane lies along X or Y.
        for quad in &quads[..4] {
            let h = std::f32::consts::FRAC_1_SQRT_2;
            assert!((quad.normal.x.abs() - h).abs() < 1e-5, "{quad:?}");
            assert!((quad.normal.y.abs() - h).abs() < 1e-5, "{quad:?}");
        }
    }

    #[test]
    fn both_sides_of_the_shaft_put_the_head_texels_at_the_front() {
        let mut quads = Vec::new();
        arrow_quads(Vec3::ZERO, Mat4::IDENTITY, &mut quads);
        let head_u = ARROW_LENGTH / 32.0;
        for quad in &quads[..4] {
            for (corner, uv) in quad.corners.iter().zip(quad.uvs) {
                let at_front = corner.z > 0.0;
                assert_eq!((uv[0] - head_u).abs() < 1e-6, at_front, "{quad:?}");
            }
        }
    }

    #[test]
    fn each_quad_winds_towards_its_normal() {
        let mut quads = Vec::new();
        arrow_quads(Vec3::ZERO, flight_rotation(30.0, 20.0), &mut quads);
        let mut trident = Vec::new();
        trident_quads(Vec3::ZERO, flight_rotation(30.0, 20.0), &mut trident);
        for q in quads.iter().chain(&trident) {
            let c = q.corners;
            let n = (c[3] - c[0]).cross(c[2] - c[0]);
            if n.length() > 1e-9 {
                assert!(n.dot(q.normal) > 0.0, "{q:?}");
            }
        }
    }

    #[test]
    fn a_trident_points_its_prongs_forward_and_its_pole_back() {
        let mut quads = Vec::new();
        trident_quads(Vec3::ZERO, flight_rotation(0.0, 0.0), &mut quads);
        assert_eq!(quads.len(), 5 * 6);
        let (lo, hi) = extent_along(&quads, Vec3::Z);
        assert!(
            (hi - 4.0 / 16.0).abs() < 1e-5,
            "prongs reach 4 texels: {hi}"
        );
        assert!((lo + 27.0 / 16.0).abs() < 1e-5, "pole reaches back: {lo}");
        // The prongs spread up and down (the real client's frames), not sideways.
        let (y_lo, y_hi) = extent_along(&quads, Vec3::Y);
        assert!((y_hi - 2.5 / 16.0).abs() < 1e-5 && (y_lo + 2.5 / 16.0).abs() < 1e-5);
        assert!(centre(&quads).z < 0.0);
    }

    #[test]
    fn shaking_starts_wide_and_settles() {
        assert_eq!(shake_tilt(0.0), 0.0);
        assert!(shake_tilt(7.0).abs() > 1.0);
        assert!(shake_tilt(0.5).abs() < 1.0);
    }
}
