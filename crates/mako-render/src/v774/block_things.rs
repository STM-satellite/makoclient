//! The parts of blocks the game draws as block entities and the chunk mesh has nothing for: the
//! decorated pot, the bell of a bell and the conduit. The boxes are the public model layouts
//! (the Minecraft Wiki and the sizes of the jar's textures), checked against real frames.
//!
//! Positions are in sixteenths of a block, texture coordinates in texture pixels of the texture
//! each function names.

use super::block_entities::{
    DOWN, EAST, NORTH, SOUTH, ShapeQuad, UP, WEST, entity_box, face, map, model_box, turn, turns_of,
};

/// The side of the pot's side textures (`decorated_pot_side` and every pottery pattern).
pub const POT_TILE: f32 = 16.0;

/// A pot's four walls in the order its `sherds` list names them: the side the block faces,
/// the sides to its left and right, and the opposite one.
pub const POT_FACING: usize = 0;
pub const POT_LEFT: usize = 1;
pub const POT_RIGHT: usize = 2;
pub const POT_OPPOSITE: usize = 3;

/// A box of a block entity model standing upright: its texture's first square is the underside
/// and its sides run from the bottom up (the bell's darker rows are at its foot on real frames).
fn upright_box(min: [f32; 3], u: f32, v: f32, w: f32, h: f32, d: f32) -> Vec<ShapeQuad> {
    let mut quads = entity_box(min, u, v, w, h, d);
    for quad in quads
        .iter_mut()
        .filter(|q| !matches!(q.direction, UP | DOWN))
    {
        let rows = quad.uvs.map(|uv| uv[1]);
        let low = rows.into_iter().fold(f32::MAX, f32::min);
        let high = rows.into_iter().fold(f32::MIN, f32::max);
        for uv in &mut quad.uvs {
            uv[1] = low + high - uv[1];
        }
    }
    quads
}

/// Grows the box of `quads` (its `middle` and `half` sizes) by `by` on every side, keeping
/// its texture.
fn inflate(quads: &mut [ShapeQuad], middle: [f32; 3], half: [f32; 3], by: f32) {
    for corner in quads.iter_mut().flat_map(|q| &mut q.corners) {
        for axis in 0..3 {
            corner[axis] =
                middle[axis] + (corner[axis] - middle[axis]) * (half[axis] + by) / half[axis];
        }
    }
}

/// The pot's neck, lip, top and bottom, in `decorated_pot_base` (32 by 32) texels.
pub fn pot_base_quads() -> Vec<ShapeQuad> {
    // On real frames the neck is a little narrower than its texture's 8 texels and the lip
    // below it a little wider than its 6.
    let mut quads = model_box([4.0, 17.0, 4.0], 0.0, 0.0, 8.0, 3.0, 8.0);
    inflate(&mut quads, [8.0, 18.5, 8.0], [4.0, 1.5, 4.0], -0.1);
    let mut lip = model_box([5.0, 16.0, 5.0], 0.0, 5.0, 6.0, 1.0, 6.0);
    inflate(&mut lip, [8.0, 16.5, 8.0], [3.0, 0.5, 3.0], 0.2);
    quads.extend(lip);
    let (min, max) = ([1.0, 0.0, 1.0], [15.0, 16.0, 15.0]);
    quads.push(face(
        min,
        max,
        UP,
        map([0.0, 13.0, 14.0, 27.0], 0, false, 2, false),
    ));
    quads.push(face(
        min,
        max,
        DOWN,
        map([14.0, 13.0, 28.0, 27.0], 0, false, 2, true),
    ));
    quads
}

/// One wall of the pot (`POT_FACING` to `POT_OPPOSITE`) for a pot facing `facing`, in the texels of
/// its own 16 by 16 texture, whose outer columns are not used.
pub fn pot_wall_quad(wall: usize, facing: &str) -> ShapeQuad {
    let (min, max) = ([1.0, 0.0, 1.0], [15.0, 16.0, 15.0]);
    let rect = [1.0, 0.0, 15.0, POT_TILE];
    // Built for a pot that faces south.
    let quad = match wall {
        POT_FACING => face(min, max, SOUTH, map(rect, 0, false, 1, true)),
        POT_LEFT => face(min, max, EAST, map(rect, 2, true, 1, true)),
        POT_RIGHT => face(min, max, WEST, map(rect, 2, false, 1, true)),
        _ => face(min, max, NORTH, map(rect, 0, true, 1, true)),
    };
    turn(quad, turns_of(facing))
}

/// The bell itself, in `bell_body` (32 by 32) texels, hanging from its pivot.
pub fn bell_quads() -> Vec<ShapeQuad> {
    let mut quads = upright_box([5.0, 6.0, 5.0], 0.0, 0.0, 6.0, 7.0, 6.0);
    quads.extend(upright_box([4.0, 4.0, 4.0], 0.0, 13.0, 8.0, 2.0, 8.0));
    quads
}

/// The point the bell swings about.
pub const BELL_PIVOT: [f32; 3] = [8.0, 12.0, 8.0];

/// The shell of a conduit that is not active, in `conduit/base` (32 by 16) texels.
pub fn conduit_shell_quads() -> Vec<ShapeQuad> {
    upright_box([5.0, 5.0, 5.0], 0.0, 0.0, 6.0, 6.0, 6.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pots_walls_turn_with_the_block() {
        let direction = |wall, facing| pot_wall_quad(wall, facing).direction;
        assert_eq!(direction(POT_FACING, "north"), NORTH);
        assert_eq!(direction(POT_OPPOSITE, "north"), SOUTH);
        assert_eq!(direction(POT_LEFT, "north"), WEST);
        assert_eq!(direction(POT_LEFT, "east"), NORTH);
        assert_eq!(direction(POT_OPPOSITE, "east"), WEST);
    }

    #[test]
    fn every_uv_stays_inside_its_texture() {
        let inside = |quads: &[ShapeQuad], size: [f32; 2]| {
            quads
                .iter()
                .flat_map(|q| q.uvs)
                .all(|[u, v]| (0.0..=size[0]).contains(&u) && (0.0..=size[1]).contains(&v))
        };
        assert!(inside(&pot_base_quads(), [32.0, 32.0]));
        assert!(inside(&bell_quads(), [32.0, 32.0]));
        assert!(inside(&conduit_shell_quads(), [32.0, 16.0]));
        for wall in POT_FACING..=POT_OPPOSITE {
            assert!(inside(&[pot_wall_quad(wall, "west")], [16.0, 16.0]));
        }
    }
}
