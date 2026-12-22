//! First-person hand geometry for the v774 entity pass: the right arm of the
//! player skin and the held item, both in view space.

use glam::{Mat3, Mat4, Vec3};
use mako_assets::{HeldModel, ItemDisplay};
use mako_world::SkinModel;

use super::mob_models::MobQuad;
use crate::player_model::{ArmPose, PIXEL, PartKind, PlayerPose, box_faces, skin_boxes};

const SKIN_SIZE: f32 = 64.0;

/// The right arm of a 64 x 64 skin under `matrix`, with its sleeve layer
/// when `sleeve` is set. `light` turns normals into the space the shading
/// reads them in.
pub fn arm_quads(
    matrix: Mat4,
    model: SkinModel,
    sleeve: bool,
    light: Mat3,
    out: &mut Vec<MobQuad>,
) {
    arm_part_quads(
        matrix,
        model,
        PartKind::RightArm,
        ArmPose::Empty,
        sleeve,
        light,
        out,
    );
}

/// One arm (`PartKind::RightArm` or `LeftArm`) of a 64 x 64 skin in the given arm pose.
pub fn arm_part_quads(
    matrix: Mat4,
    model: SkinModel,
    part: PartKind,
    pose: ArmPose,
    sleeve: bool,
    light: Mat3,
    out: &mut Vec<MobQuad>,
) {
    let joint = PlayerPose {
        arm: pose,
        ..PlayerPose::default()
    }
    .skeleton(model)
    .joint(part)
    .matrix();
    // The slim arm hangs from the same shoulder as the wide one (real frames put a bare slim
    // arm exactly there); the skeleton's slim pivot half a pixel lower is the 1.8 one.
    let shoulder = match model {
        SkinModel::Slim => Mat4::from_translation(Vec3::new(0.0, -0.5 * PIXEL, 0.0)),
        SkinModel::Classic => Mat4::IDENTITY,
    };
    let m = matrix * shoulder * joint;
    let name = if part == PartKind::LeftArm {
        "left_arm"
    } else {
        "right_arm"
    };
    for skin_box in skin_boxes(model) {
        if skin_box.part != part || (skin_box.outer && !sleeve) {
            continue;
        }
        for face in box_faces(&skin_box) {
            let [u0, v0, u1, v1] = face.uv.map(|texel| texel / SKIN_SIZE);
            out.push(MobQuad {
                corners: face
                    .corners
                    .map(|corner| m.transform_point3(corner * PIXEL)),
                uvs: [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                normal: (light * m.transform_vector3(face.normal)).normalize_or_zero(),
                part: name,
                overlay: false,
                translucent: false,
            });
        }
    }
}

/// The 1.9+ item display transform: translation, then rotation about X, Y and
/// Z (Z applied first), then scale, with the model centered on its block.
pub fn display_matrix(display: &ItemDisplay) -> Mat4 {
    let [rx, ry, rz] = display.rotation;
    Mat4::from_translation(Vec3::from(display.translation))
        * Mat4::from_rotation_x(rx.to_radians())
        * Mat4::from_rotation_y(ry.to_radians())
        * Mat4::from_rotation_z(rz.to_radians())
        * Mat4::from_scale(Vec3::from(display.scale))
        * Mat4::from_translation(Vec3::splat(-0.5))
}

/// The quads of a held item under `matrix`, sampling a square texture of
/// `atlas_size` pixels.
pub fn held_quads(
    matrix: Mat4,
    held: &HeldModel,
    atlas_size: f32,
    light: Mat3,
    out: &mut Vec<MobQuad>,
) {
    let normals = light * Mat3::from_mat4(matrix).inverse().transpose();
    for quad in &held.quads {
        out.push(MobQuad {
            corners: quad
                .corners
                .map(|corner| matrix.transform_point3(Vec3::from(corner))),
            uvs: quad.uv.map(|[u, v]| [u / atlas_size, v / atlas_size]),
            normal: (normals * Vec3::from(quad.normal)).normalize_or_zero(),
            part: "held_item",
            overlay: false,
            translucent: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use mako_assets::HeldQuad;

    use super::*;

    #[test]
    fn the_arm_has_a_base_box_and_a_sleeve_box_of_six_faces() {
        let mut plain = Vec::new();
        arm_quads(
            Mat4::IDENTITY,
            SkinModel::Classic,
            false,
            Mat3::IDENTITY,
            &mut plain,
        );
        assert_eq!(plain.len(), 6);
        let mut sleeved = Vec::new();
        arm_quads(
            Mat4::IDENTITY,
            SkinModel::Classic,
            true,
            Mat3::IDENTITY,
            &mut sleeved,
        );
        assert_eq!(sleeved.len(), 12);
        for quad in &sleeved {
            assert!(!quad.overlay);
            for [u, v] in quad.uvs {
                assert!((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v));
            }
            assert!((quad.normal.length() - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn the_slim_arm_is_a_pixel_narrower() {
        let width = |model| {
            let mut quads = Vec::new();
            arm_quads(Mat4::IDENTITY, model, false, Mat3::IDENTITY, &mut quads);
            let xs: Vec<f32> = quads
                .iter()
                .flat_map(|q| q.corners.iter().map(|c| c.x))
                .collect();
            let max = xs.iter().copied().fold(f32::MIN, f32::max);
            let min = xs.iter().copied().fold(f32::MAX, f32::min);
            max - min
        };
        let narrower = width(SkinModel::Classic) - width(SkinModel::Slim);
        assert!((narrower - PIXEL).abs() < 0.005, "{narrower}");
    }

    #[test]
    fn the_arm_follows_its_matrix() {
        let mut here = Vec::new();
        let mut moved = Vec::new();
        arm_quads(
            Mat4::IDENTITY,
            SkinModel::Classic,
            false,
            Mat3::IDENTITY,
            &mut here,
        );
        let shift = Vec3::new(1.0, 2.0, 3.0);
        arm_quads(
            Mat4::from_translation(shift),
            SkinModel::Classic,
            false,
            Mat3::IDENTITY,
            &mut moved,
        );
        for (a, b) in here.iter().zip(&moved) {
            for (ca, cb) in a.corners.iter().zip(&b.corners) {
                assert!((*ca + shift - *cb).length() < 1e-5);
            }
        }
    }

    #[test]
    fn display_scales_about_the_block_center() {
        let display = ItemDisplay {
            rotation: [0.0; 3],
            translation: [0.0; 3],
            scale: [0.5; 3],
        };
        let matrix = display_matrix(&display);
        assert!((matrix.transform_point3(Vec3::splat(0.5))).length() < 1e-6);
        let corner = matrix.transform_point3(Vec3::ONE);
        assert!((corner - Vec3::splat(0.25)).length() < 1e-6);
    }

    #[test]
    fn display_rotates_z_first_and_then_translates() {
        let display = ItemDisplay {
            rotation: [0.0, 0.0, 90.0],
            translation: [0.0, 1.0, 0.0],
            scale: [1.0; 3],
        };
        let point = display_matrix(&display).transform_point3(Vec3::new(1.5, 0.5, 0.5));
        assert!(
            (point - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-5,
            "{point:?}"
        );
    }

    #[test]
    fn held_quads_normalize_uvs_to_the_atlas() {
        let held = HeldModel {
            quads: vec![HeldQuad {
                corners: [
                    [0.0, 1.0, 0.5],
                    [1.0, 1.0, 0.5],
                    [1.0, 0.0, 0.5],
                    [0.0, 0.0, 0.5],
                ],
                uv: [[0.0, 0.0], [54.0, 0.0], [54.0, 108.0], [0.0, 108.0]],
                normal: [0.0, 0.0, 1.0],
                tint: 255,
            }],
            block: false,
            frame_turned: false,
            third_person: ItemDisplay::default(),
            first_person: ItemDisplay::default(),
            head: ItemDisplay::default(),
        };
        let mut out = Vec::new();
        held_quads(Mat4::IDENTITY, &held, 108.0, Mat3::IDENTITY, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].uvs, [[0.0, 0.0], [0.5, 0.0], [0.5, 1.0], [0.0, 1.0]]);
        assert_eq!(out[0].normal, Vec3::Z);
    }
}
