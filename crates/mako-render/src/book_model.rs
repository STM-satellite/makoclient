use glam::{Mat3, Mat4, Vec3};
use mako_assets::MobTexture;

use crate::entities::EntityMesh;
use crate::mob_model::texture_origin;
use crate::player_model::{PartKind, SkinBox, box_faces, inventory_light};

const BOOK_DEPTH: f32 = 50.0;
const SPREAD_BASE: f32 = 1.25;
const SPREAD_WOBBLE: f32 = 0.1;
const SPREAD_RATE: f32 = 0.02;
const SHEET_THICKNESS: f32 = 0.02;
const OPEN_SHIFT: Vec3 = Vec3::new(0.2, 0.1, 0.25);
const OPEN_TURN: f32 = 90.0;
const LOOK_DOWN: f32 = 25.0;
const UNIT: f32 = 16.0;
const TABLE_TOP: f32 = 0.75;
const TABLE_BOB_LIFT: f32 = 0.1;
const TABLE_BOB_RATE: f32 = 0.1;
const TABLE_BOB_REACH: f32 = 0.01;
const TABLE_TILT: f32 = 80.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BookPose {
    pub open: f32,
    pub flip_left: f32,
    pub flip_right: f32,
    pub time: f32,
}

fn book_box(uv: [f32; 2], origin: [f32; 3], size: [f32; 3]) -> SkinBox {
    SkinBox {
        part: PartKind::Body,
        uv,
        origin: Vec3::from(origin),
        size: Vec3::from(size),
        inflate: 0.0,
        outer: false,
        mirror: false,
    }
}

impl EntityMesh {
    pub fn gui_book(&mut self, (x, y): (f32, f32), scale: f32, pose: &BookPose) {
        let closed = 1.0 - pose.open.clamp(0.0, 1.0);
        let gui = Mat4::from_translation(Vec3::new(x, y, BOOK_DEPTH))
            * Mat4::from_scale(Vec3::new(scale, -scale, scale))
            * Mat4::from_translation(OPEN_SHIFT * closed)
            * Mat4::from_rotation_x(LOOK_DOWN.to_radians())
            * Mat4::from_rotation_y((-closed * OPEN_TURN - OPEN_TURN).to_radians())
            * Mat4::from_rotation_x(std::f32::consts::PI);
        self.book_boxes(gui, pose, inventory_light());
    }

    pub fn table_book(&mut self, table: Vec3, yaw: f32, pose: &BookPose) {
        let base = table_book_base(table, yaw, pose.time);
        self.book_boxes(base, pose, Mat3::IDENTITY);
    }

    fn book_boxes(&mut self, base: Mat4, pose: &BookPose, light: Mat3) {
        let origin = texture_origin(MobTexture::EnchantBook);
        for (b, m) in &book_parts(base, pose, -1.0) {
            self.skin_box(b, *m, light, origin, [1.0; 4], [1.0, 0.0]);
        }
    }
}

/// Where the open book over an enchanting table is, turned by `yaw` radians to its reader.
pub fn table_book_base(table: Vec3, yaw: f32, time: f32) -> Mat4 {
    let bob = TABLE_BOB_LIFT + (time * TABLE_BOB_RATE).sin() * TABLE_BOB_REACH;
    Mat4::from_translation(table + Vec3::new(0.5, TABLE_TOP + bob, 0.5))
        * Mat4::from_rotation_y(-yaw)
        * Mat4::from_rotation_z(TABLE_TILT.to_radians())
}

/// One face of the book: corners in blocks (top left, top right, bottom right, bottom left of
/// its texture rectangle) and that rectangle `[u0, v0, u1, v1]` in texture pixels.
#[derive(Debug, Clone, Copy)]
pub struct BookQuad {
    pub corners: [Vec3; 4],
    pub uv: [f32; 4],
}

/// The faces of the book placed by `base`, for a renderer with its own vertex format.
pub fn book_quads(base: Mat4, pose: &BookPose) -> impl Iterator<Item = BookQuad> {
    // Both page blocks lie on their covers, as the real 1.21.11 frames show them.
    book_parts(base, pose, 1.0).into_iter().flat_map(|(b, m)| {
        box_faces(&b).into_iter().map(move |face| BookQuad {
            corners: face.corners.map(|c| m.transform_point3(c / UNIT)),
            uv: face.uv,
        })
    })
}

/// `left` is the side of the spine the left page block's hinge is moved to: 1 lays it on its
/// cover; the 1.8.9 pass keeps its -1.
fn book_parts(base: Mat4, pose: &BookPose, left: f32) -> [(SkinBox, Mat4); 7] {
    // A lectern's book lies open wider than a table's ever does.
    let open = pose.open.clamp(0.0, 1.2);
    let spread = ((pose.time * SPREAD_RATE).sin() * SPREAD_WOBBLE + SPREAD_BASE) * open;
    let pivot = |sign: f32, angle: f32| {
        base * Mat4::from_translation(Vec3::new(sign * spread.sin(), 0.0, 0.0) / UNIT)
            * Mat4::from_rotation_y(angle)
    };
    let sweep = |angle: f32| {
        base * Mat4::from_translation(Vec3::new(angle.sin(), 0.0, 0.0) / UNIT)
            * Mat4::from_rotation_y(angle)
    };
    let t = SHEET_THICKNESS;
    let pi = std::f32::consts::PI;
    [
        (
            book_box([0.0, 0.0], [-6.0, -5.0, 0.0], [6.0, 10.0, t]),
            pivot(0.0, pi + spread),
        ),
        (
            book_box([16.0, 0.0], [0.0, -5.0, 0.0], [6.0, 10.0, t]),
            pivot(0.0, -spread),
        ),
        (
            book_box([12.0, 0.0], [-1.0, -5.0, 0.0], [2.0, 10.0, t]),
            base,
        ),
        (
            book_box([0.0, 10.0], [0.0, -4.0, -0.99], [5.0, 8.0, 1.0]),
            pivot(1.0, spread),
        ),
        (
            book_box([12.0, 10.0], [0.0, -4.0, -0.01], [5.0, 8.0, 1.0]),
            pivot(left, -spread),
        ),
        (
            book_box([24.0, 10.0], [0.0, -4.0, 0.0], [5.0, 8.0, t]),
            sweep(spread - spread * 2.0 * pose.flip_right.clamp(0.0, 1.0)),
        ),
        (
            book_box([24.0, 10.0], [0.0, -4.0, 0.0], [5.0, 8.0, t]),
            sweep(spread - spread * 2.0 * pose.flip_left.clamp(0.0, 1.0)),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::Layer;

    fn pose(open: f32) -> BookPose {
        BookPose {
            open,
            flip_left: 0.3,
            flip_right: 0.6,
            time: 12.0,
        }
    }

    #[test]
    fn the_book_is_seven_boxes_of_six_quads() {
        let mut mesh = EntityMesh::default();
        mesh.gui_book((100.0, 100.0), 40.0, &pose(1.0));
        let batch = &mesh.batches[Layer::Model as usize];
        assert_eq!(batch.index_count(), 7 * 6 * 6);
        assert_eq!(batch.vertices.len(), 7 * 6 * 4);
    }

    #[test]
    fn opening_the_book_moves_the_covers() {
        let mut open = EntityMesh::default();
        let mut shut = EntityMesh::default();
        open.gui_book((0.0, 0.0), 40.0, &pose(1.0));
        shut.gui_book((0.0, 0.0), 40.0, &pose(0.0));
        let positions = |mesh: &EntityMesh| -> Vec<[f32; 3]> {
            mesh.batches[Layer::Model as usize]
                .vertices
                .iter()
                .map(|v| v.pos)
                .collect()
        };
        assert_ne!(positions(&open), positions(&shut));
        assert!(positions(&open).iter().flatten().all(|c| c.is_finite()));
    }

    #[test]
    fn flipping_pages_follow_their_flip_value() {
        let mut a = EntityMesh::default();
        let mut b = EntityMesh::default();
        a.gui_book((0.0, 0.0), 40.0, &pose(1.0));
        b.gui_book(
            (0.0, 0.0),
            40.0,
            &BookPose {
                flip_right: 0.1,
                ..pose(1.0)
            },
        );
        let last = |mesh: &EntityMesh| {
            mesh.batches[Layer::Model as usize]
                .vertices
                .iter()
                .map(|v| v.pos)
                .collect::<Vec<_>>()
        };
        assert_ne!(last(&a), last(&b));
    }

    #[test]
    fn the_table_book_floats_above_the_table_and_turns_with_its_yaw() {
        let mut a = EntityMesh::default();
        let mut b = EntityMesh::default();
        let table = Vec3::new(10.0, 64.0, -3.0);
        a.table_book(table, 0.0, &pose(1.0));
        b.table_book(table, 1.0, &pose(1.0));
        let positions = |mesh: &EntityMesh| -> Vec<[f32; 3]> {
            mesh.batches[Layer::Model as usize]
                .vertices
                .iter()
                .map(|v| v.pos)
                .collect()
        };
        assert_eq!(positions(&a).len(), 7 * 6 * 4);
        assert_ne!(positions(&a), positions(&b));
        for [x, y, z] in positions(&a) {
            assert!((x - 10.5).abs() < 0.6 && (z + 2.5).abs() < 0.6);
            assert!(y > 64.3 && y < 65.3, "{y}");
        }
    }
}
