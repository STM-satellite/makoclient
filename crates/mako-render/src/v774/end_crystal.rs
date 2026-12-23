//! The end crystal: two glass cubes around a core, a base plate and the beam to a target.
//! The numbers come from frames of the real 1.21.11 client
//! (`mako-difftest/scenarios/1.21.11-shots-crystal*` and `1.21.11-shots-refit`).

use std::sync::atomic::{AtomicU32, Ordering};

use glam::{Mat4, Quat, Vec3};

use crate::mob_parts::c;

use super::mob_models::{MobQuad, push_cube};

/// The crystal's texture in the game's jar, and its size.
pub const CRYSTAL_TEXTURE: &str = "assets/minecraft/textures/entity/end_crystal/end_crystal.png";
pub const CRYSTAL_TEX_SIZE: [u32; 2] = [128, 64];
/// The beam's texture, 16 wide and 256 long.
pub const BEAM_TEXTURE: &str = "assets/minecraft/textures/entity/end_crystal/end_crystal_beam.png";
pub const BEAM_TEX_SIZE: [u32; 2] = [16, 256];
/// The beam texture as it lies in the sheet: its two 128 row halves side by side.
pub const BEAM_CELL_SIZE: [u32; 2] = [32, 128];

/// Shot harness: pins every crystal's age in ticks; NaN (the default) leaves them running.
pub static CRYSTAL_AGE_PIN: AtomicU32 = AtomicU32::new(0x7fc0_0000);

/// The age a crystal is drawn at.
pub fn crystal_age(age: f32) -> f32 {
    let pin = f32::from_bits(CRYSTAL_AGE_PIN.load(Ordering::Relaxed));
    if pin.is_nan() { age } else { pin }
}

/// Degrees a tick the crystal turns about the vertical axis. The orientations below were found
/// from random starts in the 60 ages of `-refit/10_spin`: the outer cube turns about the
/// vertical on top of one fixed tip (59.9 degrees about the axis (0.707, 0, 0.707)), the inner
/// one is that cube tipped and turned once more (0.6 degrees median error) and the core once
/// more again (2.1 degrees).
const SPIN: f32 = 3.0;
/// Degrees each cube is tipped about the horizontal diagonal.
const TILT: f32 = 60.0;
/// The size of a cube inside another, of that other. A free size scan on the same frames put the
/// outer cube at 1 block, the inner at 0.88 and the core at 0.66.
const NEST: f32 = 0.875;
/// The beam's end above its target block's lowest corner.
///
/// This and the constants below were fitted to three frames of `-refit/21_long` together: the
/// silhouette is closest with eight sides (overlap 0.79; 6, 10, 12 and 16 give 0.63 to 0.73),
/// the radii came out 0.751 and 0.142, the end 2.497 up, the texture 32.05 blocks long with
/// its seam half way round, and it runs 2.6 of its 256 rows a tick.
const BEAM_END: Vec3 = Vec3::new(0.5, 2.5, 0.5);
/// The beam's radius at the crystal and at the far end.
const BEAM_RADII: [f32; 2] = [0.75, 0.15];
const BEAM_SIDES: usize = 8;
/// Blocks of beam that one length of its texture covers.
const BEAM_TILE: f32 = 32.0;
/// Texture lengths the beam runs toward the crystal in a tick.
const BEAM_SCROLL: f64 = 0.01;

/// How high the middle of the crystal floats above the entity's position: a Fourier series
/// fitted to the heights in `-refit/10_spin` (period 31.4 ticks, 5 mm root mean square; the
/// third term is below that).
pub fn centre_height(age: f32) -> f32 {
    let turn = age * 0.2;
    0.95 + 0.4 * turn.sin() - 0.05 * (2.0 * turn).cos()
}

/// The crystal's quads in the order to draw them: the core, then the glass from the far side to
/// the near one, so that what is behind a pane shows through it.
pub fn crystal_quads(feet: Vec3, eye: Vec3, age: f32, show_bottom: bool, out: &mut Vec<MobQuad>) {
    out.clear();
    let uv = [
        1.0 / CRYSTAL_TEX_SIZE[0] as f32,
        1.0 / CRYSTAL_TEX_SIZE[1] as f32,
    ];
    if show_bottom {
        // The crystal's model has y up, unlike a mob's: the plate's lighter square is on top.
        let plate = Mat4::from_translation(feet - Vec3::Y * 0.75);
        let cube = c([0.0, 32.0], [-12.0, -4.0, -12.0], [24.0, 8.0, 24.0]);
        push_cube(out, plate, &cube, uv, "base", false, false);
    }
    let centre = feet + Vec3::Y * centre_height(age);
    let spin = Quat::from_rotation_y((age * SPIN).rem_euclid(360.0).to_radians());
    let tilt = Quat::from_axis_angle(Vec3::new(1.0, 0.0, 1.0).normalize(), TILT.to_radians());
    let outer = spin * tilt;
    let inner = outer * tilt * spin;
    let core = inner * tilt * spin;
    let at = |turn: Quat, scale: f32| {
        Mat4::from_scale_rotation_translation(Vec3::splat(scale), turn, centre)
    };
    let glass = c([0.0, 0.0], [-8.0; 3], [16.0; 3]);
    push_cube(
        out,
        at(core, NEST * NEST * NEST),
        &c([64.0, 0.0], [-8.0; 3], [16.0; 3]),
        uv,
        "core",
        false,
        false,
    );
    let start = out.len();
    push_cube(out, at(outer, 1.0), &glass, uv, "outer", false, false);
    push_cube(out, at(inner, NEST), &glass, uv, "inner", false, false);
    out[start..].sort_by_key(|quad| {
        let middle = quad.corners.iter().sum::<Vec3>() / 4.0;
        let front = quad.normal.dot(eye - middle) > 0.0;
        let outer = quad.part == "outer";
        match (front, outer) {
            (false, true) => 0,
            (false, false) => 1,
            (true, false) => 2,
            (true, true) => 3,
        }
    });
    // A pane seen from behind is lit as if it faced the viewer: the far panes at the top are dark
    // and the far ones at the bottom bright.
    for quad in &mut out[start..] {
        let middle = quad.corners.iter().sum::<Vec3>() / 4.0;
        if quad.normal.dot(eye - middle) <= 0.0 {
            quad.normal = -quad.normal;
        }
    }
}

/// One corner of a beam triangle: where it is, where it reads [`BEAM_CELL_SIZE`] and how bright
/// it is.
#[derive(Debug, Clone, Copy)]
pub struct BeamVertex {
    pub pos: Vec3,
    pub uv: [f32; 2],
    pub shade: f32,
}

/// Where the beam ends for the target block whose lowest corner is at `block`.
pub fn beam_end(block: Vec3) -> Vec3 {
    block + BEAM_END
}

/// The beam's triangles from the crystal's middle `from` to `to`: an eight sided tube, white at
/// the crystal and black at the far end, its texture running toward the crystal.
pub fn beam_triangles(from: Vec3, to: Vec3, age: f32, out: &mut Vec<[BeamVertex; 3]>) {
    out.clear();
    let length = from.distance(to);
    if !length.is_finite() || length < 1e-3 {
        return;
    }
    let axis = (to - from) / length;
    let up = (Vec3::Y - axis * axis.y).normalize_or(Vec3::X);
    let side = axis.cross(up);
    // The texture coordinate along the beam, in lengths of the texture.
    let far = (-f64::from(age) * BEAM_SCROLL).rem_euclid(1.0) as f32;
    let near = far + length / BEAM_TILE;
    for face in 0..BEAM_SIDES {
        let corner = |vertex: usize, end: usize| {
            let angle = vertex as f32 * std::f32::consts::TAU / BEAM_SIDES as f32;
            let out_of_axis = up * angle.cos() + side * angle.sin();
            let base = if end == 0 { from } else { to };
            // Around the tube: the texture's seam lies on the top edge's opposite side.
            let around = vertex as f32 / BEAM_SIDES as f32 + 0.5;
            let around = if face >= BEAM_SIDES / 2 {
                around - 1.0
            } else {
                around
            };
            BeamVertex {
                pos: base + out_of_axis * BEAM_RADII[end],
                uv: [around, if end == 0 { near } else { far }],
                shade: if end == 0 { 1.0 } else { 0.0 },
            }
        };
        let quad = [
            corner(face, 0),
            corner(face, 1),
            corner(face + 1, 1),
            corner(face + 1, 0),
        ];
        for triangle in [[0, 1, 3], [1, 2, 3]] {
            split_in_halves(triangle.map(|i| quad[i]), out);
        }
    }
}

/// Cuts `triangle` where its texture passes from one half of the texture to the other and moves
/// each piece into the sheet cell's column for that half.
fn split_in_halves(triangle: [BeamVertex; 3], out: &mut Vec<[BeamVertex; 3]>) {
    let halves = triangle.map(|v| v.uv[1] * 2.0);
    let low = halves.iter().copied().fold(f32::INFINITY, f32::min).floor() as i32;
    let high = halves
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil() as i32;
    for half in low..high.min(low + 64) {
        let mut piece = triangle.to_vec();
        piece = clip(&piece, |v| v.uv[1] * 2.0 - half as f32);
        piece = clip(&piece, |v| (half + 1) as f32 - v.uv[1] * 2.0);
        if piece.len() < 3 {
            continue;
        }
        let column = half.rem_euclid(2) as f32;
        for v in &mut piece {
            v.uv = [(v.uv[0] + column) / 2.0, v.uv[1] * 2.0 - half as f32];
        }
        for next in 2..piece.len() {
            out.push([piece[0], piece[next - 1], piece[next]]);
        }
    }
}

/// The part of the polygon where `inside` is not negative.
fn clip(polygon: &[BeamVertex], inside: impl Fn(&BeamVertex) -> f32) -> Vec<BeamVertex> {
    let mut kept = Vec::with_capacity(polygon.len() + 1);
    for (i, a) in polygon.iter().enumerate() {
        let b = &polygon[(i + 1) % polygon.len()];
        let (da, db) = (inside(a), inside(b));
        if da >= 0.0 {
            kept.push(*a);
        }
        if (da >= 0.0) != (db >= 0.0) {
            let t = da / (da - db);
            kept.push(BeamVertex {
                pos: a.pos.lerp(b.pos, t),
                uv: [
                    a.uv[0] + (b.uv[0] - a.uv[0]) * t,
                    a.uv[1] + (b.uv[1] - a.uv[1]) * t,
                ],
                shade: a.shade + (b.shade - a.shade) * t,
            });
        }
    }
    kept
}

/// The beam texture's two halves side by side, as the sheet holds it; `None` unless `rgba` is
/// [`BEAM_TEX_SIZE`] texels.
pub fn beam_cell(rgba: &[u8]) -> Option<Vec<u8>> {
    let [width, height] = BEAM_TEX_SIZE.map(|v| v as usize);
    if rgba.len() != width * height * 4 {
        return None;
    }
    let row = width * 4;
    let half = height / 2;
    Some(
        (0..half)
            .flat_map(|y| {
                let first = &rgba[y * row..(y + 1) * row];
                let second = &rgba[(y + half) * row..(y + half + 1) * row];
                first.iter().chain(second).copied()
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crystal_bobs_between_its_measured_heights() {
        // Heights of `1.21.11-shots-refit/10_spin` at ages 0, 40 and 44 of the fitted series.
        assert!((centre_height(0.0) - 0.9).abs() < 1e-6);
        assert!((centre_height(40.0) - 1.394).abs() < 1e-3);
        assert!((centre_height(44.0) - 1.172).abs() < 1e-2);
    }

    #[test]
    fn a_crystal_is_a_core_in_two_glass_cubes_on_a_plate() {
        let mut quads = Vec::new();
        let eye = Vec3::new(0.0, 2.0, -5.0);
        crystal_quads(Vec3::ZERO, eye, 12.0, true, &mut quads);
        assert_eq!(quads.len(), 24);
        assert!(quads[..6].iter().all(|q| q.part == "base"));
        let plate: Vec<Vec3> = quads[..6].iter().flat_map(|q| q.corners).collect();
        assert!(plate.iter().all(|p| (-1.0..=-0.5).contains(&p.y)));
        assert!(plate.iter().any(|p| (p.x - 0.75).abs() < 1e-6));
        assert!(quads[6..12].iter().all(|q| q.part == "core"));
        assert_eq!(quads[12].part, "outer");
        assert_eq!(quads[23].part, "outer");
        // Every pane is lit on the side the viewer sees.
        for quad in &quads[12..] {
            let middle = quad.corners.iter().sum::<Vec3>() / 4.0;
            assert!(quad.normal.dot(eye - middle) >= 0.0);
        }
        crystal_quads(Vec3::ZERO, eye, 12.0, false, &mut quads);
        assert_eq!(quads.len(), 18);
    }

    #[test]
    fn the_beam_narrows_to_its_target_and_stays_inside_its_cell() {
        let mut triangles = Vec::new();
        let from = Vec3::new(0.0, 1.0, 0.0);
        let to = beam_end(Vec3::new(20.0, 3.0, -4.0));
        assert_eq!(to, Vec3::new(20.5, 5.5, -3.5));
        beam_triangles(from, to, 40.0, &mut triangles);
        assert!(triangles.len() >= 16);
        for v in triangles.iter().flatten() {
            assert!((-1e-4..=1.0001).contains(&v.uv[0]), "{}", v.uv[0]);
            assert!((-1e-4..=1.0001).contains(&v.uv[1]), "{}", v.uv[1]);
            let axis = (to - from).normalize();
            let along = (v.pos - from).dot(axis);
            let radius = (v.pos - from - axis * along).length();
            let expected = 0.75 - 0.6 * along / from.distance(to);
            assert!(radius <= expected + 1e-3);
            assert!((v.shade - (1.0 - along / from.distance(to))).abs() < 0.05);
        }
        beam_triangles(from, from, 40.0, &mut triangles);
        assert!(triangles.is_empty());
    }

    #[test]
    fn the_beam_cell_holds_both_halves() {
        let mut rgba = vec![0; 16 * 256 * 4];
        rgba[128 * 16 * 4] = 7;
        let cell = beam_cell(&rgba).unwrap();
        assert_eq!(cell.len(), 32 * 128 * 4);
        assert_eq!(cell[16 * 4], 7);
        assert!(beam_cell(&rgba[4..]).is_none());
    }
}
