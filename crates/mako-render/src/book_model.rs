use glam::{FloatExt, Mat3, Mat4, Vec2, Vec3};
use mako_assets::MobTexture;

use crate::entities::EntityMesh;
use crate::mob_model::texture_origin;
use crate::player_model::{PIXEL, PartKind, SkinBox, box_faces, inventory_light};

const BOOK_DEPTH: f32 = 50.0;
const SPREAD_BASE: f32 = 1.25;
const SPREAD_WOBBLE: f32 = 0.1;
const SPREAD_RATE: f32 = 0.02;
const SHEET_THICKNESS: f32 = 0.02;
const OPEN_SHIFT: Vec3 = Vec3::new(0.2, 0.1, 0.25);
const OPEN_TURN: f32 = 90.0;
/// The 1.21.11 screen's pose was fitted, every value free, to the real client's frames of the open
/// and the closed book (runs 50991543547 and 51067965562): a quarter turn, one tilt for both, the
/// closed book 8 GUI pixels to the left. It shuts in five ticks.
const SCREEN_CLOSED_SHIFT: f32 = -0.2;
const SCREEN_LOOK_DOWN: f32 = 26.0;
/// Our own light form, solved from the fitted frames' faces: the edges under the pages keep 0.4
/// of the texture's colour, the sides 0.66, faces towards the viewer all of it.
const SCREEN_AMBIENT: f32 = 0.4;
const SCREEN_DIFFUSE: f32 = 0.87;
const SCREEN_LIGHT: Vec3 = Vec3::new(0.0, -0.5, 0.866);
const TEXEL_INSET: f32 = 0.005;
const SCREEN_STRIPS: usize = 5;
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

/// One face of the GUI book for a renderer that only draws flat quads.
#[derive(Debug, Clone, Copy)]
pub struct ScreenBookFace {
    /// Corners in GUI pixels.
    pub pos: [[f32; 2]; 4],
    /// The same corners in pixels of `enchanting_table_book.png`.
    pub texels: [[f32; 2]; 4],
    /// How bright the face is lit.
    pub shade: f32,
    depth: f32,
}

/// Replaces `out` with the faces of the GUI book that look at the viewer, back to front.
///
/// `center` is where the open book's spine stands; the closed book sits a little to its left.
pub fn gui_book_faces(
    center: (f32, f32),
    scale: f32,
    pose: &BookPose,
    out: &mut Vec<ScreenBookFace>,
) {
    out.clear();
    let open = pose.open.clamp(0.0, 1.0);
    let base = Mat4::from_translation(Vec3::new(center.0, center.1, BOOK_DEPTH))
        * Mat4::from_scale(Vec3::new(scale, -scale, scale))
        * Mat4::from_translation(Vec3::new(SCREEN_CLOSED_SHIFT * (1.0 - open), 0.0, 0.0))
        * Mat4::from_rotation_x(-SCREEN_LOOK_DOWN.to_radians())
        * Mat4::from_rotation_y((-OPEN_TURN * open).to_radians())
        * Mat4::from_rotation_x(std::f32::consts::PI);
    for (b, m) in book_parts(base, pose, &SCREEN_JOINT) {
        for face in box_faces(&b) {
            let normal = m.transform_vector3(face.normal).normalize_or_zero();
            if normal.z <= 0.0 {
                continue;
            }
            let corners = face.corners.map(|c| m.transform_point3(c * PIXEL));
            // A hair inside the face's rectangle, so its edge pixels never sample a neighbour.
            let [u0, v0, u1, v1] = face.uv;
            let (du, dv) = (
                (u1 - u0).signum() * TEXEL_INSET,
                (v1 - v0).signum() * TEXEL_INSET,
            );
            let [u0, v0, u1, v1] = [u0 + du, v0 + dv, u1 - du, v1 - dv];
            let lit = normal.dot(SCREEN_LIGHT).max(0.0);
            let shade = (SCREEN_AMBIENT + SCREEN_DIFFUSE * lit).min(1.0);
            // In strips: a loose page passes through its page block, and whole faces cannot be
            // put in one order.
            let texels = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(Vec2::from);
            let points = corners.map(|c| c.truncate());
            for strip in 0..SCREEN_STRIPS {
                let from = strip as f32 / SCREEN_STRIPS as f32;
                let to = (strip + 1) as f32 / SCREEN_STRIPS as f32;
                let cut = |c: &[Vec2; 4]| {
                    [
                        c[0].lerp(c[1], from),
                        c[0].lerp(c[1], to),
                        c[3].lerp(c[2], to),
                        c[3].lerp(c[2], from),
                    ]
                };
                let middle = (from + to) / 2.0;
                out.push(ScreenBookFace {
                    pos: cut(&points).map(|p| p.to_array()),
                    texels: cut(&texels).map(|p| p.to_array()),
                    shade,
                    depth: (corners[0].z.lerp(corners[1].z, middle)
                        + corners[3].z.lerp(corners[2].z, middle))
                        / 2.0,
                });
            }
        }
    }
    out.sort_unstable_by(|a, b| a.depth.total_cmp(&b.depth));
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
        for (b, m) in &book_parts(base, pose, &ENTITY_JOINT) {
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
    book_parts(base, pose, &WORLD_JOINT)
        .into_iter()
        .flat_map(|(b, m)| {
            box_faces(&b).into_iter().map(move |face| BookQuad {
                corners: face.corners.map(|c| m.transform_point3(c / UNIT)),
                uv: face.uv,
            })
        })
}

/// How the boxes hang together: how far each cover stands from the middle (model pixels),
/// the spine's turn and the side the left page block shifts to.
struct Joint {
    cover_gap: f32,
    spine_turn: f32,
    left_pages: f32,
}

const ENTITY_JOINT: Joint = Joint {
    cover_gap: 0.0,
    spine_turn: 0.0,
    left_pages: -1.0,
};

/// The 1.21.11 world's books: both page blocks lie on their covers, as the real frames show
/// them.
const WORLD_JOINT: Joint = Joint {
    left_pages: 1.0,
    ..ENTITY_JOINT
};

/// Measured on the 1.21.11 enchanting screen: a closed book is as thick as its pages, with
/// the spine across its back.
const SCREEN_JOINT: Joint = Joint {
    cover_gap: 1.0,
    spine_turn: std::f32::consts::FRAC_PI_2,
    left_pages: 1.0,
};

/// The seven boxes of the book (two covers, the spine, two page blocks and two loose
/// pages), each with the transform `pose` puts it in.
fn book_parts(base: Mat4, pose: &BookPose, joint: &Joint) -> [(SkinBox, Mat4); 7] {
    // A lectern's book lies open wider than a table's ever does.
    let open = pose.open.clamp(0.0, 1.2);
    let spread = ((pose.time * SPREAD_RATE).sin() * SPREAD_WOBBLE + SPREAD_BASE) * open;
    let pivot = |sign: f32, angle: f32| {
        base * Mat4::from_translation(Vec3::new(sign * spread.sin(), 0.0, 0.0) / UNIT)
            * Mat4::from_rotation_y(angle)
    };
    let lid = |sign: f32, angle: f32| {
        base * Mat4::from_translation(Vec3::new(0.0, 0.0, sign * joint.cover_gap) / UNIT)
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
            lid(-1.0, pi + spread),
        ),
        (
            book_box([16.0, 0.0], [0.0, -5.0, 0.0], [6.0, 10.0, t]),
            lid(1.0, -spread),
        ),
        (
            book_box([12.0, 0.0], [-1.0, -5.0, 0.0], [2.0, 10.0, t]),
            base * Mat4::from_rotation_y(joint.spine_turn),
        ),
        (
            book_box([0.0, 10.0], [0.0, -4.0, -0.99], [5.0, 8.0, 1.0]),
            pivot(1.0, spread),
        ),
        (
            book_box([12.0, 10.0], [0.0, -4.0, -0.01], [5.0, 8.0, 1.0]),
            pivot(joint.left_pages, -spread),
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
    fn the_screen_book_covers_what_the_real_frames_show() {
        let bounds = |open: f32| {
            let mut quads = Vec::new();
            gui_book_faces((33.0, 31.0), 40.0, &pose(open), &mut quads);
            let points: Vec<[f32; 2]> = quads.iter().flat_map(|quad| quad.pos).collect();
            let edge = |axis: usize, pick: fn(f32, f32) -> f32| {
                points.iter().map(|p| p[axis]).reduce(pick).unwrap()
            };
            [
                edge(0, f32::min),
                edge(0, f32::max),
                edge(1, f32::min),
                edge(1, f32::max),
            ]
        };
        for (open, real) in [
            (0.0, [25.0, 40.0, 18.0, 43.0]),
            (1.0, [16.5, 49.5, 17.5, 42.5]),
        ] {
            let ours = bounds(open);
            for (a, b) in ours.into_iter().zip(real) {
                assert!(
                    (a - b).abs() < 1.6,
                    "open {open}: {ours:?} against {real:?}"
                );
            }
        }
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
