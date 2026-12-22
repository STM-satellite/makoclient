//! The 1.21.11 side of our own generator: the columns of [`TerrainV2`] (shared with 1.8.9
//! singleplayer: climate, rivers, caves, trees, plants, snow and ice) translated into 1.21.11
//! block states and biomes. Below the generator's floor at y 0 the world is plain deepslate.

use std::sync::OnceLock;

use mako_protocol::v774::chunk::SECTION_BLOCKS;
use mako_world_v774::{AIR, BlockRegistry, BlockState, Dimension, Section};

use super::registries::BIOME_NAMES;
use crate::chunk::{ChunkColumn, SECTION_COUNT};
use crate::legacy_terrain::LegacyTerrain;
use crate::worldgen::TerrainV2;

const LEGACY_STATES: usize = 256 * 16;
const BEDROCK_ID: u16 = 7;
const BEDROCK_TOP: i32 = 5;
const SNOW_LAYER_ID: u16 = 78;
const GRASS_ID: u16 = 2;
const DOUBLE_PLANT_ID: u16 = 175;
const UPPER_HALF: u16 = 8;

/// The state of `name` with its default properties except the given ones.
fn state_with(
    registry: &BlockRegistry,
    name: &str,
    properties: &[(&str, &str)],
) -> Option<BlockState> {
    let default = registry.default_state(name)?;
    if properties.is_empty() {
        return Some(default);
    }
    let info = registry.state(default)?;
    let parts: Vec<String> = info
        .properties
        .iter()
        .map(|(key, value)| {
            let value = properties
                .iter()
                .find(|(wanted, _)| *wanted == key.as_ref())
                .map_or(value.as_ref(), |(_, wanted)| *wanted);
            format!("{key}={value}")
        })
        .collect();
    registry
        .state_by_name(&format!("minecraft:{name}[{}]", parts.join(",")))
        .or(Some(default))
}

const HORIZONTAL: [&str; 4] = ["south", "west", "north", "east"];
const FLOWERS: [&str; 9] = [
    "poppy",
    "blue_orchid",
    "allium",
    "azure_bluet",
    "red_tulip",
    "orange_tulip",
    "white_tulip",
    "pink_tulip",
    "oxeye_daisy",
];
const DOUBLE_PLANTS: [&str; 6] = [
    "sunflower",
    "lilac",
    "tall_grass",
    "large_fern",
    "rose_bush",
    "peony",
];
const WOODS: [&str; 4] = ["oak", "spruce", "birch", "jungle"];
const WOODS_2: [&str; 2] = ["acacia", "dark_oak"];

/// The 1.21.11 block for a 1.8.9 `id` and `meta`, of the blocks the generator places.
fn translate(registry: &BlockRegistry, id: u16, meta: u16) -> Option<BlockState> {
    let plain = |name: &str| registry.default_state(name);
    let with = |name: &str, properties: &[(&str, &str)]| state_with(registry, name, properties);
    let low = usize::from(meta);
    match id {
        1 => plain(match meta {
            1 => "granite",
            3 => "diorite",
            5 => "andesite",
            _ => "stone",
        }),
        2 => plain("grass_block"),
        3 => plain("dirt"),
        7 => plain("bedrock"),
        8 | 9 => plain("water"),
        10 | 11 => plain("lava"),
        12 => plain("sand"),
        13 => plain("gravel"),
        14 => plain("gold_ore"),
        15 => plain("iron_ore"),
        16 => plain("coal_ore"),
        17 | 162 => {
            let woods: &[&str] = if id == 17 { &WOODS } else { &WOODS_2 };
            let wood = woods.get(low & 3)?;
            let axis = match meta & 12 {
                4 => "x",
                8 => "z",
                _ => "y",
            };
            with(&format!("{wood}_log"), &[("axis", axis)])
        }
        18 | 161 => {
            let woods: &[&str] = if id == 18 { &WOODS } else { &WOODS_2 };
            plain(&format!("{}_leaves", woods.get(low & 3)?))
        }
        21 => plain("lapis_ore"),
        24 => plain("sandstone"),
        31 => plain(if meta == 2 { "fern" } else { "short_grass" }),
        32 => plain("dead_bush"),
        37 => plain("dandelion"),
        38 => plain(FLOWERS.get(low)?),
        39 => plain("brown_mushroom"),
        40 => plain("red_mushroom"),
        56 => plain("diamond_ore"),
        73 => plain("redstone_ore"),
        78 => plain("snow"),
        79 => plain("ice"),
        81 => plain("cactus"),
        82 => plain("clay"),
        83 => plain("sugar_cane"),
        86 => plain("pumpkin"),
        106 => {
            let faces: Vec<(&str, &str)> = HORIZONTAL
                .iter()
                .enumerate()
                .map(|(bit, face)| {
                    (
                        *face,
                        if meta & (1 << bit) != 0 {
                            "true"
                        } else {
                            "false"
                        },
                    )
                })
                .collect();
            with("vine", &faces)
        }
        110 => plain("mycelium"),
        111 => plain("lily_pad"),
        127 => {
            let age = ((meta >> 2) & 3).to_string();
            with("cocoa", &[("facing", HORIZONTAL[low & 3]), ("age", &age)])
        }
        129 => plain("emerald_ore"),
        _ => None,
    }
}

struct Palette {
    states: Vec<BlockState>,
    double_lower: [BlockState; 6],
    double_upper: [BlockState; 6],
    snowy_grass: BlockState,
    deepslate: BlockState,
    stone: BlockState,
    bedrock: BlockState,
}

impl Palette {
    fn new(registry: &BlockRegistry) -> Self {
        let stone = registry.default_state("stone").unwrap_or(1);
        let mut states = vec![AIR; LEGACY_STATES];
        for id in 1..256u16 {
            for meta in 0..16u16 {
                if let Some(state) = translate(registry, id, meta) {
                    states[usize::from((id << 4) | meta)] = state;
                }
            }
        }
        let half = |half: &str| {
            std::array::from_fn(|kind| {
                state_with(registry, DOUBLE_PLANTS[kind], &[("half", half)]).unwrap_or(AIR)
            })
        };
        Self {
            double_lower: half("lower"),
            double_upper: half("upper"),
            snowy_grass: state_with(registry, "grass_block", &[("snowy", "true")])
                .unwrap_or(states[usize::from(GRASS_ID << 4)]),
            deepslate: registry.default_state("deepslate").unwrap_or(stone),
            bedrock: registry.default_state("bedrock").unwrap_or(stone),
            stone,
            states,
        }
    }

    /// The state for the legacy cell at `y` of one column; `column` reads other cells of it.
    fn state(&self, column: &ChunkColumn, x: i32, y: i32, z: i32) -> BlockState {
        let legacy = column.get(x, y, z);
        let (id, meta) = (legacy >> 4, legacy & 15);
        match id {
            0 => AIR,
            BEDROCK_ID if y < BEDROCK_TOP => self.stone,
            GRASS_ID if column.get(x, y + 1, z) >> 4 == SNOW_LAYER_ID => self.snowy_grass,
            DOUBLE_PLANT_ID => {
                let (kinds, kind) = if meta & UPPER_HALF != 0 {
                    (&self.double_upper, column.get(x, y - 1, z) & 15)
                } else {
                    (&self.double_lower, meta)
                };
                kinds.get(usize::from(kind)).copied().unwrap_or(AIR)
            }
            _ => self.states[usize::from(legacy) % LEGACY_STATES],
        }
    }
}

/// The 1.21.11 biome for one of the generator's (1.8.9 ids).
fn biome_name(id: u8) -> &'static str {
    match id {
        0 => "minecraft:ocean",
        2 | 17 => "minecraft:desert",
        3 => "minecraft:windswept_hills",
        4 | 18 => "minecraft:forest",
        5 | 19 => "minecraft:taiga",
        6 => "minecraft:swamp",
        7 => "minecraft:river",
        10 => "minecraft:frozen_ocean",
        11 => "minecraft:frozen_river",
        12 => "minecraft:snowy_plains",
        13 => "minecraft:snowy_slopes",
        14 => "minecraft:mushroom_fields",
        16 => "minecraft:beach",
        21 | 22 => "minecraft:jungle",
        23 => "minecraft:sparse_jungle",
        24 => "minecraft:deep_ocean",
        25 => "minecraft:stony_shore",
        26 => "minecraft:snowy_beach",
        27 | 28 => "minecraft:birch_forest",
        29 => "minecraft:dark_forest",
        30 | 31 => "minecraft:snowy_taiga",
        34 => "minecraft:windswept_forest",
        35 => "minecraft:savanna",
        36 => "minecraft:savanna_plateau",
        _ => "minecraft:plains",
    }
}

pub(super) struct V2 {
    terrain: TerrainV2,
    palette: Palette,
    spawn: OnceLock<(i32, i32, i32)>,
}

impl V2 {
    pub(super) fn new(registry: &BlockRegistry, seed: i64) -> Self {
        Self {
            terrain: TerrainV2::new(LegacyTerrain::new(seed).salt()),
            palette: Palette::new(registry),
            spawn: OnceLock::new(),
        }
    }

    pub(super) fn biome_at(&self, x: i32, z: i32) -> u8 {
        let name = biome_name(self.terrain.biome_at(x, z));
        BIOME_NAMES
            .iter()
            .position(|&n| n == name)
            .map_or(0, |index| index as u8)
    }

    /// Feet position of the spawn block.
    pub(super) fn spawn_block(&self) -> (i32, i32, i32) {
        *self.spawn.get_or_init(|| {
            let [x, y, z] = self.terrain.spawn_pos();
            (x.floor() as i32, y.floor() as i32, z.floor() as i32)
        })
    }

    pub(super) fn generate(&self, dimension: Dimension, cx: i32, cz: i32) -> Vec<Section> {
        let column = self.terrain.chunk(cx, cz);
        let palette = &self.palette;
        let mut cells = Box::new([AIR; SECTION_BLOCKS]);
        (0..dimension.sections())
            .map(|section| {
                let base = dimension.min_y + section as i32 * 16;
                if base >= SECTION_COUNT as i32 * 16 {
                    return Section::Uniform(AIR);
                }
                if base < 0 {
                    cells.fill(palette.deepslate);
                    if base == dimension.min_y {
                        cells[..256].fill(palette.bedrock);
                    }
                } else {
                    for (index, cell) in cells.iter_mut().enumerate() {
                        let x = cx * 16 + (index & 15) as i32;
                        let z = cz * 16 + ((index >> 4) & 15) as i32;
                        *cell = palette.state(&column, x, base + (index >> 8) as i32, z);
                    }
                }
                Section::from_states(&cells)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashSet};

    use super::*;

    fn registry() -> BlockRegistry {
        let mut next = 0u32;
        let mut blocks = Vec::new();
        let mut add = |name: &str, properties: &[(&str, &[&str])]| {
            let mut combos = vec![Vec::<(&str, &str)>::new()];
            for (key, values) in properties {
                combos = combos
                    .iter()
                    .flat_map(|combo| {
                        values.iter().map(|value| {
                            let mut combo = combo.clone();
                            combo.push((key, value));
                            combo
                        })
                    })
                    .collect();
            }
            let states: Vec<String> = combos
                .iter()
                .enumerate()
                .map(|(index, combo)| {
                    let properties: Vec<String> = combo
                        .iter()
                        .map(|(key, value)| format!("\"{key}\": \"{value}\""))
                        .collect();
                    let id = next;
                    next += 1;
                    format!(
                        "{{\"id\": {id}, \"default\": {}, \"properties\": {{{}}}}}",
                        index == 0,
                        properties.join(",")
                    )
                })
                .collect();
            blocks.push(format!(
                "\"minecraft:{name}\": {{\"states\": [{}]}}",
                states.join(",")
            ));
        };
        add("air", &[]);
        for name in [
            "stone",
            "granite",
            "diorite",
            "andesite",
            "dirt",
            "bedrock",
            "sand",
            "gravel",
            "gold_ore",
            "iron_ore",
            "coal_ore",
            "lapis_ore",
            "diamond_ore",
            "redstone_ore",
            "emerald_ore",
            "sandstone",
            "short_grass",
            "fern",
            "dead_bush",
            "dandelion",
            "brown_mushroom",
            "red_mushroom",
            "ice",
            "cactus",
            "clay",
            "sugar_cane",
            "pumpkin",
            "mycelium",
            "lily_pad",
            "deepslate",
        ] {
            add(name, &[]);
        }
        for name in FLOWERS {
            add(name, &[]);
        }
        add("water", &[("level", &["0"])]);
        add("lava", &[("level", &["0"])]);
        add("snow", &[("layers", &["1"])]);
        add("grass_block", &[("snowy", &["false", "true"])]);
        for wood in WOODS.iter().chain(&WOODS_2) {
            add(&format!("{wood}_log"), &[("axis", &["y", "x", "z"])]);
            add(&format!("{wood}_leaves"), &[]);
        }
        for name in DOUBLE_PLANTS {
            add(name, &[("half", &["lower", "upper"])]);
        }
        let faces: &[&str] = &["false", "true"];
        add(
            "vine",
            &[
                ("east", faces),
                ("north", faces),
                ("south", faces),
                ("west", faces),
            ],
        );
        add(
            "cocoa",
            &[
                ("age", &["0", "1", "2"]),
                ("facing", &["north", "south", "west", "east"]),
            ],
        );
        let report = format!("{{{}}}", blocks.join(","));
        BlockRegistry::from_blocks_report(report.as_bytes()).expect("registry")
    }

    /// Chunks far apart, so that many climates are among them.
    fn spots() -> impl Iterator<Item = (i32, i32)> {
        (0..10).flat_map(|x| (0..10).map(move |z| (x * 61 - 300, z * 53 - 260)))
    }

    #[test]
    fn every_block_the_generator_places_has_a_modern_state() {
        let registry = registry();
        let v2 = V2::new(&registry, 774);
        let mut missing = BTreeSet::new();
        let mut names = HashSet::new();
        for (cx, cz) in spots() {
            let column = v2.terrain.chunk(cx, cz);
            for y in 0..256 {
                for z in 0..16 {
                    for x in 0..16 {
                        let (x, z) = (cx * 16 + x, cz * 16 + z);
                        let legacy = column.get(x, y, z);
                        if legacy == 0 {
                            continue;
                        }
                        let state = v2.palette.state(&column, x, y, z);
                        if state == AIR {
                            missing.insert((legacy >> 4, legacy & 15));
                        } else {
                            names.insert(registry.block_name(state).unwrap().to_string());
                        }
                    }
                }
            }
        }
        assert!(missing.is_empty(), "no modern block for {missing:?}");
        for wanted in [
            "minecraft:water",
            "minecraft:lava",
            "minecraft:ice",
            "minecraft:snow",
            "minecraft:cactus",
            "minecraft:sand",
            "minecraft:tall_grass",
            "minecraft:oak_log",
            "minecraft:spruce_leaves",
            "minecraft:diamond_ore",
        ] {
            assert!(names.contains(wanted), "{wanted} not among {names:?}");
        }
    }

    #[test]
    fn the_land_has_deserts_forests_snow_and_rivers() {
        let v2 = V2::new(&registry(), 774);
        let mut seen = HashSet::new();
        for x in (-4000..4000).step_by(32) {
            for z in (-4000..4000).step_by(32) {
                seen.insert(BIOME_NAMES[usize::from(v2.biome_at(x, z))]);
            }
        }
        for wanted in [
            "minecraft:desert",
            "minecraft:forest",
            "minecraft:snowy_plains",
            "minecraft:snowy_taiga",
            "minecraft:river",
            "minecraft:plains",
            "minecraft:ocean",
        ] {
            assert!(seen.contains(wanted), "{wanted} not among {seen:?}");
        }
    }

    #[test]
    fn columns_are_deepslate_below_zero_with_a_bedrock_floor() {
        let registry = registry();
        let v2 = V2::new(&registry, 3);
        let sections = v2.generate(Dimension::OVERWORLD, 2, -1);
        assert_eq!(sections.len(), Dimension::OVERWORLD.sections());
        assert_eq!(sections[0].get(3, 0, 9), v2.palette.bedrock);
        assert_eq!(sections[0].get(3, 1, 9), v2.palette.deepslate);
        assert_eq!(sections[3].get(15, 15, 15), v2.palette.deepslate);
        for y in 0..5 {
            assert_ne!(sections[4].get(5, y, 5), v2.palette.bedrock);
        }
        assert_eq!(sections.last(), Some(&Section::Uniform(AIR)));
    }

    #[test]
    fn a_player_spawns_on_dry_land() {
        let registry = registry();
        for seed in [1, 7, 774] {
            let v2 = V2::new(&registry, seed);
            let (x, y, z) = v2.spawn_block();
            let column = v2.terrain.chunk(x >> 4, z >> 4);
            let ground = v2.palette.state(&column, x, y - 1, z);
            let name = registry.block_name(ground).unwrap();
            assert!(
                !name.ends_with("water") && name != "minecraft:air",
                "{name}"
            );
        }
    }

    #[test]
    fn a_chunk_packet_of_the_current_generator_stays_within_budget() {
        let mut world = crate::v774::TerrainWorld::current(Dimension::OVERWORLD, &registry(), 774);
        let mut times: Vec<_> = spots()
            .take(40)
            .map(|(cx, cz)| {
                let start = std::time::Instant::now();
                let _ = world.chunk_packet(cx, cz);
                start.elapsed()
            })
            .collect();
        times.sort();
        let median = times[times.len() / 2];
        println!(
            "chunk packet: median {median:?}, max {:?}",
            times[times.len() - 1]
        );
        assert!(median < std::time::Duration::from_millis(100), "{median:?}");
    }
}
