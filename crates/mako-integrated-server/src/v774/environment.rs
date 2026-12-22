//! What a player's body is in: water, lava, fire, cactus, a wall, rain, the space under the world.

use mako_world_v774::{BlockRegistry, BlockState};

use super::vitals::Surroundings;
use super::world::ServerWorld;

const HALF_WIDTH: f64 = 0.3;
const HEIGHT: f64 = 1.8;
const EYE_HEIGHT: f64 = 1.62;
/// Half the width of the box a head can be stuck in (the Wiki's Suffocation: 80 % of the hitbox).
const HEAD_HALF_WIDTH: f64 = 0.24;
const SKIN: f64 = 1.0e-5;
/// The void hurts this far below the world's floor.
const VOID_DEPTH: i32 = 64;
/// How high the water of a source block or a flowing block stands.
const FULL_WATER: f64 = 8.0 / 9.0;

fn cells(from: [f64; 3], to: [f64; 3]) -> impl Iterator<Item = [i32; 3]> {
    let low = from.map(|v| v.floor() as i32);
    let high = to.map(|v| v.floor() as i32);
    (low[0]..=high[0]).flat_map(move |x| {
        (low[1]..=high[1]).flat_map(move |y| (low[2]..=high[2]).map(move |z| [x, y, z]))
    })
}

/// The height of the fluid `name` in the cell, if it holds it.
fn fluid_height(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    [x, y, z]: [i32; 3],
    name: &str,
) -> Option<f64> {
    let state = world.block(x, y, z)?;
    let found = blocks.short_name(state)?;
    let waterlogged = name == "water"
        && (matches!(
            found,
            "bubble_column" | "seagrass" | "tall_seagrass" | "kelp" | "kelp_plant"
        ) || blocks.property(state, "waterlogged") == Some("true"));
    if found != name && !waterlogged {
        return None;
    }
    let above = world
        .block(x, y + 1, z)
        .and_then(|state| blocks.short_name(state));
    if above == Some(name) {
        return Some(1.0);
    }
    let level: u8 = blocks
        .property(state, "level")
        .and_then(|level| level.parse().ok())
        .unwrap_or(0);
    Some(if level == 0 || level >= 8 {
        FULL_WATER
    } else {
        f64::from(8 - level) / 9.0
    })
}

fn full_cube(blocks: &BlockRegistry, state: BlockState) -> bool {
    use mako_world_v774::BlockRenderClass;
    // Only plain opaque cubes: a head in a slab or a stair is left alone.
    blocks.render_class(state) == BlockRenderClass::Opaque
        && blocks.short_name(state).is_some_and(|name| {
            ![
                "slab", "stairs", "fence", "wall", "door", "path", "farmland", "chest", "bed",
            ]
            .iter()
            .any(|part| name.contains(part))
        })
}

fn open_to_sky(world: &mut ServerWorld, [x, y, z]: [i32; 3]) -> bool {
    let top = world.dimension().min_y + world.dimension().height as i32;
    (y..top).all(|y| {
        world
            .block(x, y, z)
            .is_none_or(|state| state == mako_world_v774::AIR)
    })
}

pub fn surroundings(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    position: [f64; 3],
    raining: bool,
) -> Surroundings {
    let [x, y, z] = position;
    let mut around = Surroundings {
        below_world: y < f64::from(world.dimension().min_y - VOID_DEPTH),
        ..Surroundings::default()
    };
    let from = [x - HALF_WIDTH + SKIN, y + SKIN, z - HALF_WIDTH + SKIN];
    let to = [
        x + HALF_WIDTH - SKIN,
        y + HEIGHT - SKIN,
        z + HALF_WIDTH - SKIN,
    ];
    for cell in cells(from, to) {
        let Some(state) = world.block(cell[0], cell[1], cell[2]) else {
            continue;
        };
        match blocks.short_name(state) {
            Some("fire" | "soul_fire") => around.in_fire = true,
            Some("cactus") => around.on_cactus = true,
            _ => {}
        }
        if fluid_height(world, blocks, cell, "lava")
            .is_some_and(|height| f64::from(cell[1]) + height > y)
        {
            around.in_lava = true;
        }
        if fluid_height(world, blocks, cell, "water")
            .is_some_and(|height| f64::from(cell[1]) + height > y)
        {
            around.in_water = true;
        }
    }
    let eye = y + EYE_HEIGHT;
    let eye_cell = [x.floor() as i32, eye.floor() as i32, z.floor() as i32];
    around.eyes_in_water = fluid_height(world, blocks, eye_cell, "water")
        .is_some_and(|height| f64::from(eye_cell[1]) + height > eye);
    around.in_wall = cells(
        [x - HEAD_HALF_WIDTH, eye, z - HEAD_HALF_WIDTH],
        [x + HEAD_HALF_WIDTH, eye, z + HEAD_HALF_WIDTH],
    )
    .any(|[x, y, z]| {
        world
            .block(x, y, z)
            .is_some_and(|state| full_cube(blocks, state))
    });
    let head = [
        x.floor() as i32,
        (y + HEIGHT).floor() as i32,
        z.floor() as i32,
    ];
    around.rained_on = raining && world.rains_at(head[0], head[2]) && open_to_sky(world, head);
    around
}
