use mako_world_v774::{BlockRegistry, BlockState};

use crate::collision::classify_block;
use crate::outline::{Support, supports};
use crate::raycast::Direction;

const HORIZONTAL: [Direction; 4] = [
    Direction::North,
    Direction::South,
    Direction::West,
    Direction::East,
];

fn holds(registry: &BlockRegistry, state: BlockState, face: Direction, support: Support) -> bool {
    supports(registry, state, face, support)
        .unwrap_or_else(|| classify_block(registry, state).is_solid_support())
}

/// The sides a redstone wire in this cell reaches to, from its neighbours
/// (minecraft.wiki/w/Redstone_Dust#Placement): wire beside it, one step up or down, and redstone
/// parts. A wire with no connection across one axis runs straight through on the other.
pub fn wire_state<F>(
    registry: &BlockRegistry,
    mut block_at: F,
    [x, y, z]: [i32; 3],
    power: &str,
) -> Option<BlockState>
where
    F: FnMut(i32, i32, i32) -> Option<BlockState>,
{
    let is_wire = |state: Option<BlockState>| {
        state.is_some_and(|s| registry.short_name(s) == Some("redstone_wire"))
    };
    let roofed = block_at(x, y + 1, z)
        .is_some_and(|above| holds(registry, above, Direction::Down, Support::Full));
    // North, east, south, west.
    let mut sides = [(0, -1), (1, 0), (0, 1), (-1, 0)].map(|(dx, dz)| {
        let beside = block_at(x + dx, y, z + dz);
        if !roofed && is_wire(block_at(x + dx, y + 1, z + dz)) {
            return "up";
        }
        let to = match (dx, dz) {
            (0, -1) => "north",
            (1, 0) => "east",
            (0, 1) => "south",
            _ => "west",
        };
        let joins = beside.is_some_and(|s| wire_joins(registry, s, to));
        let solid = beside.is_some_and(|s| holds(registry, s, Direction::Up, Support::Full));
        if joins || (!solid && is_wire(block_at(x + dx, y - 1, z + dz))) {
            "side"
        } else {
            "none"
        }
    });
    let straight = [0, 1].map(|axis| sides[axis] == "none" && sides[axis + 2] == "none");
    for (index, side) in sides.iter_mut().enumerate() {
        // North and south extend when east and west are empty, and the other way round.
        if *side == "none" && straight[(index + 1) % 2] {
            *side = "side";
        }
    }
    let [north, east, south, west] = sides;
    registry.state_by_name(&format!(
        "minecraft:redstone_wire[east={east},north={north},power={power},south={south},west={west}]"
    ))
}

/// Whether a wire reaches to the block in direction `to` of it (minecraft.wiki/w/Redstone_Dust,
/// not measured: only wire and solid neighbours are in the recordings).
fn wire_joins(registry: &BlockRegistry, state: BlockState, to: &str) -> bool {
    let Some(name) = registry.short_name(state) else {
        return false;
    };
    let facing = registry.property(state, "facing");
    match name {
        "redstone_wire"
        | "redstone_torch"
        | "redstone_wall_torch"
        | "redstone_block"
        | "lever"
        | "comparator"
        | "daylight_detector"
        | "target"
        | "detector_rail"
        | "trapped_chest"
        | "tripwire_hook"
        | "lectern"
        | "sculk_sensor"
        | "calibrated_sculk_sensor"
        | "jukebox" => true,
        "repeater" => {
            facing.is_some_and(|f| matches!(f, "east" | "west") == matches!(to, "east" | "west"))
        }
        // Only the back of an observer puts out a signal, opposite the way it looks.
        "observer" => facing == Some(to),
        _ => {
            name.ends_with("lightning_rod")
                || name.ends_with("_button")
                || name.ends_with("_pressure_plate")
        }
    }
}

/// Snow-on-snow clicks do not always use the generic replaceable-cell rule. Return
/// `Some(true)` when the click stacks into the clicked cell, `Some(false)` when it
/// uses the ordinary face neighbor, and `None` when this is not snow on snow.
/// `stack_snow_layer` pins the top-face stack and `stack_snow_layer_side` pins the
/// side-click neighbor target.
pub fn snow_layer_target_override(
    registry: &BlockRegistry,
    face: Direction,
    clicked: Option<BlockState>,
    placed: BlockState,
) -> Option<bool> {
    let clicked = clicked?;
    if registry.short_name(placed) != Some("snow") || registry.short_name(clicked) != Some("snow") {
        return None;
    }
    let layers = registry
        .property(clicked, "layers")
        .and_then(|layers| layers.parse::<u8>().ok());
    Some(face == Direction::Up && layers.is_some_and(|layers| (1..=7).contains(&layers)))
}

/// Whether a slab click merges into a same-type slab already occupying the
/// target cell. `audit_slab_separated_merge` pins the reachable upward click
/// into a top slab; the downward/bottom pair follows the same missing-half
/// geometry.
pub fn slab_merge_target(
    registry: &BlockRegistry,
    face: Direction,
    placed: BlockState,
    target: Option<BlockState>,
) -> bool {
    let Some(target) = target else {
        return false;
    };
    let Some(short) = registry.short_name(placed) else {
        return false;
    };
    if !short.ends_with("_slab") || registry.block_name(placed) != registry.block_name(target) {
        return false;
    }
    matches!(
        (face, registry.property(target, "type")),
        (Direction::Up, Some("top")) | (Direction::Down, Some("bottom"))
    )
}

// minecraft.wiki/w/Snow: never on ice, packed ice or a barrier; always on honey, soul sand,
// mud and a full stack of snow.
fn snow_support(registry: &BlockRegistry, below: BlockState) -> bool {
    match registry.short_name(below) {
        Some("ice" | "packed_ice" | "barrier") => false,
        Some("honey_block" | "soul_sand" | "mud") => true,
        Some("snow") => registry.property(below, "layers") == Some("8"),
        _ => holds(registry, below, Direction::Up, Support::Full),
    }
}

fn small_flower_support(flower: &str, support: Option<&str>) -> bool {
    // `flower_grass_valid` pins grass. The other soil blocks are the plantable blocks
    // documented for small flowers on minecraft.wiki/w/Flower.
    let common = matches!(
        support,
        Some(
            "grass_block"
                | "dirt"
                | "coarse_dirt"
                | "rooted_dirt"
                | "farmland"
                | "podzol"
                | "mycelium"
                | "mud"
                | "muddy_mangrove_roots"
                | "moss_block"
                | "pale_moss_block"
        )
    );
    common
        || (flower == "wither_rose"
            && matches!(support, Some("netherrack" | "soul_sand" | "soul_soil")))
}

/// Whether the placed block can stay in its target cell, which the real client predicts: it
/// sends a refused click without a swing. A block that takes its direction from the player
/// (a torch, a lantern) is refused only when no direction holds it.
pub fn placement_supported<F>(
    registry: &BlockRegistry,
    mut block_at: F,
    state: BlockState,
    x: i32,
    y: i32,
    z: i32,
) -> bool
where
    F: FnMut(i32, i32, i32) -> Option<BlockState>,
{
    let Some(short) = registry.short_name(state) else {
        return true;
    };
    let below = block_at(x, y - 1, z);
    let below_holds =
        |support| below.is_some_and(|below| holds(registry, below, Direction::Up, support));
    let below_name = below.and_then(|below| registry.short_name(below));
    match short {
        // minecraft.wiki/w/Nether_Wart: soul sand only, not soul soil.
        "nether_wart" => below_name == Some("soul_sand"),
        "wheat" | "carrots" | "potatoes" | "beetroots" | "melon_stem" | "pumpkin_stem"
        | "torchflower_crop" | "pitcher_crop" => below_name == Some("farmland"),
        "torch" | "soul_torch" | "redstone_torch" | "copper_torch" => {
            below_holds(Support::Center)
                || HORIZONTAL.iter().any(|&facing| {
                    let (dx, _, dz) = facing.offset();
                    block_at(x - dx, y, z - dz)
                        .is_some_and(|wall| holds(registry, wall, facing, Support::Full))
                })
        }
        "redstone_wire" => below_holds(Support::Full) || below_name == Some("hopper"),
        "ladder" => HORIZONTAL.iter().any(|&facing| {
            let (dx, _, dz) = facing.offset();
            block_at(x - dx, y, z - dz)
                .is_some_and(|wall| holds(registry, wall, facing, Support::Full))
        }),
        "repeater" | "comparator" => below_holds(Support::Rigid),
        "rail" | "powered_rail" | "detector_rail" | "activator_rail" => below_holds(Support::Rigid),
        "cake" => below.is_some_and(|below| classify_block(registry, below).is_solid_support()),
        "snow" => below.is_some_and(|below| snow_support(registry, below)),
        "poppy" | "dandelion" | "allium" | "azure_bluet" | "blue_orchid" | "cornflower"
        | "lily_of_the_valley" | "oxeye_daisy" | "torchflower" | "wither_rose" | "orange_tulip"
        | "pink_tulip" | "red_tulip" | "white_tulip" | "closed_eyeblossom" | "open_eyeblossom"
        | "golden_dandelion" | "short_grass" | "fern" => small_flower_support(short, below_name),
        _ if short.ends_with("_sapling") && !short.starts_with("potted_") => {
            small_flower_support(short, below_name)
        }
        // Not `jack_o_lantern` or `sea_lantern`, which are full blocks.
        _ if matches!(short, "lantern" | "soul_lantern") || short.ends_with("copper_lantern") => {
            below_holds(Support::Center)
                || block_at(x, y + 1, z)
                    .is_some_and(|above| holds(registry, above, Direction::Down, Support::Center))
        }
        _ if short.ends_with("_pressure_plate") => {
            below_holds(Support::Rigid) || below_holds(Support::Center)
        }
        _ if short.ends_with("_carpet") => below.is_some_and(|below| !registry.is_air(below)),
        _ if short == "candle" || short.ends_with("_candle") => below_holds(Support::Center),
        _ => true,
    }
}

#[cfg(test)]
mod support_tests {
    use super::*;

    /// Every block over a lone stone block: only the ones that grow on soil or hang on a wall
    /// may be refused, so a name pattern that catches another block shows up here.
    #[test]
    fn only_plants_and_wall_blocks_are_refused_over_stone() {
        let names = crate::outline::block_names();
        assert!(names.len() > 1000, "{}", names.len());
        let mut report = serde_json::Map::new();
        for (id, name) in names.iter().enumerate() {
            report.insert(
                format!("minecraft:{name}"),
                serde_json::json!({"states": [{"id": id, "default": true}]}),
            );
        }
        let registry = BlockRegistry::from_blocks_report(
            serde_json::Value::Object(report).to_string().as_bytes(),
        )
        .unwrap_or_else(|error| panic!("{error}"));
        let state = |name: &str| registry.default_state(&format!("minecraft:{name}"));
        let stone = state("stone");
        let mut refused: Vec<&str> = names
            .iter()
            .copied()
            .filter(|name| {
                state(name).is_some_and(|placed| {
                    !placement_supported(
                        &registry,
                        |_, y, _| if y < 0 { stone } else { state("air") },
                        placed,
                        0,
                        0,
                        0,
                    )
                })
            })
            .collect();
        refused.sort_unstable();
        // Plants and crops want their soil, a ladder wants a wall.
        assert_eq!(
            refused,
            [
                "acacia_sapling",
                "allium",
                "azure_bluet",
                "bamboo_sapling",
                "beetroots",
                "birch_sapling",
                "blue_orchid",
                "carrots",
                "cherry_sapling",
                "closed_eyeblossom",
                "cornflower",
                "dandelion",
                "dark_oak_sapling",
                "fern",
                "jungle_sapling",
                "ladder",
                "lily_of_the_valley",
                "melon_stem",
                "nether_wart",
                "oak_sapling",
                "open_eyeblossom",
                "orange_tulip",
                "oxeye_daisy",
                "pale_oak_sapling",
                "pink_tulip",
                "pitcher_crop",
                "poppy",
                "potatoes",
                "pumpkin_stem",
                "red_tulip",
                "short_grass",
                "spruce_sapling",
                "torchflower",
                "torchflower_crop",
                "wheat",
                "white_tulip",
                "wither_rose",
            ]
        );
    }
}
