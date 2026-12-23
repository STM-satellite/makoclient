//! What F3+B and F3+G draw into the world. Colours and widths are measured from a real
//! 1.21.11 frame.

use glam::{DVec3, IVec3, Vec3};
use mako_render::{
    boxes::{Boxes, LineView},
    rgba,
};
use mako_world_v774::World;
use mako_world_v774::sizes::{entity_size, eye_fraction, is_living};

use crate::v774_server_hud::entity_height;

const YELLOW: u32 = 0xffff00;
const CYAN: u32 = 0x009b9b;
const BLUE: u32 = 0x4040ff;
const RED: u32 = 0xff0000;
const WHITE: u32 = 0xffffff;
const LOOK_BLUE: u32 = 0x0000ff;
const THIN: f32 = 1.0;
const HITBOX: f32 = 2.5;
const NEIGHBOUR: f32 = 4.0;
/// How far the line along an entity's look reaches, and the strokes of its head.
const LOOK_REACH: f32 = 2.0;
const HEAD: f32 = 0.2;
const CHUNK: i32 = 16;
/// How far above and below the player the level lines go.
const LEVELS: i32 = 32;

/// The line along a wall of the chunk, `at` blocks from its corner.
fn wall_colour(at: i32) -> u32 {
    if at % CHUNK == 0 {
        BLUE
    } else if at % 4 == 0 {
        CYAN
    } else {
        YELLOW
    }
}

fn level_colour(y: i32) -> u32 {
    if y.rem_euclid(CHUNK) == 0 {
        BLUE
    } else if y.rem_euclid(8) == 0 {
        CYAN
    } else {
        YELLOW
    }
}

/// `feet` is the player's position; `floor` and `ceiling` bound the dimension.
pub fn chunk_borders(boxes: &mut Boxes, view: &LineView, feet: [f64; 3], floor: i32, ceiling: i32) {
    if !feet.iter().all(|v| v.is_finite()) || floor >= ceiling {
        return;
    }
    let block = |v: f64| v.floor().clamp(-3.0e7, 3.0e7) as i32;
    let corner = IVec3::new(
        block(feet[0]).div_euclid(CHUNK) * CHUNK,
        0,
        block(feet[2]).div_euclid(CHUNK) * CHUNK,
    );
    let shift = boxes.origin();
    let at = |x: i32, y: i32, z: i32| (corner + IVec3::new(x, y, z) - shift).as_vec3();
    let y = block(feet[1]).clamp(floor, ceiling);
    let (low, high) = (
        (y - LEVELS).max(floor) & !1,
        y.saturating_add(LEVELS).min(ceiling),
    );
    for along in (0..CHUNK).step_by(2) {
        let back = CHUNK - along;
        for (x, z) in [(along, 0), (CHUNK, along), (back, CHUNK), (0, back)] {
            let color = rgba(wall_colour(along), 1.0);
            boxes.stroke(at(x, floor, z), at(x, ceiling, z), view, THIN, color);
        }
    }
    for level in (low..=high).step_by(2) {
        let ring = [(0, 0), (CHUNK, 0), (CHUNK, CHUNK), (0, CHUNK), (0, 0)];
        for pair in ring.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let color = rgba(level_colour(level), 1.0);
            boxes.stroke(at(a.0, level, a.1), at(b.0, level, b.1), view, THIN, color);
        }
    }
    // The corners of this chunk and of the ones around it.
    for x in -1..=2 {
        for z in -1..=2 {
            let (x, z) = (x * CHUNK, z * CHUNK);
            let color = rgba(RED, 0.5);
            boxes.stroke(at(x, floor, z), at(x, ceiling, z), view, NEIGHBOUR, color);
        }
    }
}

/// A white box around every entity but `own`, a red one at the eyes of the living ones, and
/// a blue arrow along the look.
pub fn hitboxes(boxes: &mut Boxes, view: &LineView, world: &World, own: i32) {
    let origin = boxes.origin().as_dvec3();
    for entity in world.entities.iter().filter(|entity| entity.id != own) {
        let Some(kind) = world.entity_name(entity.id) else {
            continue;
        };
        let width = entity_size(kind).map_or(0.6, |size| f64::from(size.width));
        let height = entity_height(kind, entity);
        let feet = DVec3::from_array(entity.position) - origin;
        let half = DVec3::new(width / 2.0, 0.0, width / 2.0);
        let (min, max) = (
            (feet - half).as_vec3(),
            (feet + half + DVec3::Y * height).as_vec3(),
        );
        let eye = (feet + DVec3::Y * eyes(kind, height)).as_vec3();
        for level in [min.y, max.y] {
            square(boxes, view, min, max, level, WHITE);
        }
        for (x, z) in [
            (min.x, min.z),
            (max.x, min.z),
            (max.x, max.z),
            (min.x, max.z),
        ] {
            let (a, b) = (Vec3::new(x, min.y, z), Vec3::new(x, max.y, z));
            boxes.stroke(a, b, view, HITBOX, rgba(WHITE, 1.0));
        }
        if is_living(kind) {
            square(boxes, view, min, max, eye.y, RED);
        }
        let (yaw, pitch) = (entity.head_yaw.to_radians(), entity.pitch.to_radians());
        let look = Vec3::new(
            -yaw.sin() * pitch.cos(),
            -pitch.sin(),
            yaw.cos() * pitch.cos(),
        );
        arrow(boxes, view, eye, look);
    }
}

/// How high over the feet the eyes are. A player's depend on the pose its height shows
/// (standing 1.62, sneaking 1.27, lying flat 0.4).
fn eyes(kind: &str, height: f64) -> f64 {
    let player = kind.trim_start_matches("minecraft:") == "player";
    match height {
        h if player && (h - 1.5).abs() < 0.01 => 1.27,
        h if player && (h - 0.6).abs() < 0.01 => 0.4,
        _ => height * f64::from(eye_fraction(kind)),
    }
}

fn square(boxes: &mut Boxes, view: &LineView, min: Vec3, max: Vec3, y: f32, color: u32) {
    let ring = [
        Vec3::new(min.x, y, min.z),
        Vec3::new(max.x, y, min.z),
        Vec3::new(max.x, y, max.z),
        Vec3::new(min.x, y, max.z),
    ];
    for i in 0..ring.len() {
        let next = ring[(i + 1) % ring.len()];
        boxes.stroke(ring[i], next, view, HITBOX, rgba(color, 1.0));
    }
}

fn arrow(boxes: &mut Boxes, view: &LineView, from: Vec3, look: Vec3) {
    let tip = from + look * LOOK_REACH;
    let color = rgba(LOOK_BLUE, 1.0);
    boxes.stroke(from, tip, view, HITBOX, color);
    let side = look.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X);
    let up = side.cross(look);
    for out in [side, -side, up, -up] {
        boxes.stroke(tip, tip + (out - look) * HEAD, view, HITBOX, color);
    }
}

/// The origin the lines are built from, in whole blocks.
pub fn begin(boxes: &mut Boxes, origin: IVec3) {
    boxes.clear();
    boxes.set_origin(origin);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_border_colours_follow_the_blocks() {
        assert_eq!([0, 2, 4, 14].map(wall_colour), [BLUE, YELLOW, CYAN, YELLOW]);
        assert_eq!(
            [-16, -8, 4, 8, 16].map(level_colour),
            [BLUE, CYAN, YELLOW, CYAN, BLUE]
        );
    }
}
