//! Particles the client makes by itself from the blocks around the player, without a packet.
//!
//! Every tick the block sampler picks 667 blocks within 15 and 667 within 31 of the block the
//! player stands in (each axis offset peaked at 0), and each pick runs the block's own effect,
//! then its liquid's, then the biome's. Block entities (campfires, spawners, vaults) run every
//! tick on their own. Rates and places follow the recorded real client
//! (`1.21.11-particles-blocks`, `-rare`, `1.21.11-particles-events/sampler_*`) and the
//! Minecraft Wiki's block pages.

use mako_physics_v774::collision::{BlockPhysicsTable, push_block_boxes};
use mako_protocol::v774::metadata::ParticleData;
use mako_protocol::v774::nbt::Nbt;
use mako_world_v774::World;
use mako_world_v774::registry::BlockRegistry;

use crate::v774_effects::Effects;
use crate::v774_more_particles;

use mako_world_v774::position::block_offset;

const SHORT: i32 = 16;
const LONG: i32 = 32;
const DRAWS: usize = 667;
/// Block entity particles are made this far from the player (campfire smoke shows at any
/// distance).
const ENTITY_REACH: f64 = 96.0;

const ID_PORTAL: i32 = 58;
const ID_BLOCK_MARKER: i32 = 2;
const ID_DUST: i32 = 14;
const ID_DUST_TRANSITION: i32 = 15;
const ID_DRIP_LAVA_HANG: i32 = 9;
const ID_DRIP_WATER_HANG: i32 = 12;
const ID_ENCHANT: i32 = 19;
const ID_END_ROD: i32 = 20;
const ID_FLAME: i32 = 32;
const ID_CHERRY: i32 = 34;
const ID_PALE_OAK: i32 = 35;
const ID_TINTED: i32 = 36;
const ID_SOUL_FIRE_FLAME: i32 = 40;
const ID_HAPPY_VILLAGER: i32 = 43;
const ID_LARGE_SMOKE: i32 = 53;
const ID_LAVA: i32 = 54;
const ID_MYCELIUM: i32 = 55;
const ID_SMOKE: i32 = 60;
const ID_WHITE_SMOKE: i32 = 61;
const ID_UNDERWATER: i32 = 67;
const ID_CURRENT_DOWN: i32 = 71;
const ID_BUBBLE_UP: i32 = 72;
const ID_COSY_SMOKE: i32 = 75;
const ID_SIGNAL_SMOKE: i32 = 76;
const ID_DRIP_HONEY: i32 = 77;
const ID_FALLING_SPORE: i32 = 81;
const ID_ASH: i32 = 82;
const ID_CRIMSON_SPORE: i32 = 83;
const ID_WARPED_SPORE: i32 = 84;
const ID_SPORE_AIR: i32 = 85;
const ID_DRIP_TEAR: i32 = 86;
const ID_REVERSE_PORTAL: i32 = 89;
const ID_WHITE_ASH: i32 = 90;
const ID_SMALL_FLAME: i32 = 91;
const ID_DRIPSTONE_LAVA: i32 = 93;
const ID_DRIPSTONE_WATER: i32 = 95;
const ID_ELECTRIC_SPARK: i32 = 101;
const ID_FIREFLY: i32 = 114;
const ID_COPPER_FLAME: i32 = 5;

/// The foliage colour the real client showed on falling leaves in plains.
const FOLIAGE: i32 = 0x70A64D;
const AZALEA: i32 = 0x70922D;
const REDSTONE_RED: i32 = 0xFF0000;

const BIOMES: [(&str, i32, f64); 4] = [
    ("minecraft:soul_sand_valley", ID_ASH, 0.00625),
    ("minecraft:basalt_deltas", ID_WHITE_ASH, 0.118),
    ("minecraft:crimson_forest", ID_CRIMSON_SPORE, 0.025),
    ("minecraft:warped_forest", ID_WARPED_SPORE, 0.01428),
];

/// Horizontal directions as north, south, west, east.
const SIDES: [[f64; 2]; 4] = [[0.0, -1.0], [0.0, 1.0], [-1.0, 0.0], [1.0, 0.0]];
const SIDE_NAMES: [&str; 4] = ["north", "south", "west", "east"];
const FACES: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Class {
    #[default]
    None,
    Torch(i32),
    WallTorch(i32, u8),
    RedstoneTorch(Option<u8>),
    Wire {
        power: u8,
        sides: [u8; 4],
    },
    Repeater {
        facing: u8,
        delay: u8,
    },
    Lever {
        face: u8,
        facing: u8,
    },
    RedstoneOre,
    Furnace {
        facing: u8,
        flame: bool,
        height: f64,
    },
    Smoker,
    Campfire,
    Fire,
    Candle {
        count: u8,
        cake: bool,
    },
    BrewingStand,
    EnderChest,
    EndPortal,
    EndGateway,
    NetherPortal,
    EndRod(u8),
    EnchantingTable,
    RespawnAnchor,
    SculkSensor,
    CryingObsidian,
    WetSponge,
    Mycelium,
    /// Sand, gravel and the like: the colour of their dust.
    Loose([u8; 3]),
    SporeBlossom,
    Beehive,
    WitherRose,
    DriedGhast {
        wet: bool,
    },
    FireflyBush,
    Leaves(i32, i32),
    DripstoneTip,
    BubbleColumn {
        down: bool,
    },
    LightningRod(u8),
    Barrier,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Liquid {
    #[default]
    None,
    /// A water source or falling water.
    Water,
    FlowingWater,
    Lava,
}

#[derive(Debug, Clone, Copy, Default)]
struct State {
    class: Class,
    liquid: Liquid,
    /// A collision box filling the block, its whole top.
    full: bool,
    top: bool,
    air: bool,
    burns: bool,
    /// Lets drips through from above (every full block but glass and ice).
    glass: bool,
}

/// What the sampler needs to know besides the world.
pub struct Sample<'a> {
    pub feet: [f64; 3],
    pub night: bool,
    pub game_time: i64,
    pub raining: bool,
    pub thundering: bool,
    /// The block a creative player holds, for the barrier and light markers.
    pub held: Option<&'a str>,
    pub biome_name: &'a dyn Fn([i32; 3]) -> Option<&'a str>,
}

#[derive(Default)]
pub struct Ambient {
    states: Vec<State>,
    ready: bool,
}

fn side_index(name: Option<&str>) -> u8 {
    SIDE_NAMES
        .iter()
        .position(|side| Some(*side) == name)
        .unwrap_or(0) as u8
}

fn facing_index(name: Option<&str>) -> u8 {
    match name {
        Some("down") => 0,
        Some("north") => 2,
        Some("south") => 3,
        Some("west") => 4,
        Some("east") => 5,
        _ => 1,
    }
}

fn loose(name: &str) -> Class {
    v774_more_particles::dust_colour(name).map_or(Class::None, |colour| {
        Class::Loose(colour.map(|c| (c * 255.0).round() as u8))
    })
}

fn classify_block(registry: &BlockRegistry, id: u32) -> Class {
    let Some(name) = registry.short_name(id) else {
        return Class::None;
    };
    let property = |key| registry.property(id, key);
    let lit = property("lit") == Some("true");
    let number = |key| {
        property(key)
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(0)
    };
    match name {
        "torch" => Class::Torch(ID_FLAME),
        "soul_torch" => Class::Torch(ID_SOUL_FIRE_FLAME),
        "copper_torch" => Class::Torch(ID_COPPER_FLAME),
        "wall_torch" => Class::WallTorch(ID_FLAME, side_index(property("facing"))),
        "soul_wall_torch" => Class::WallTorch(ID_SOUL_FIRE_FLAME, side_index(property("facing"))),
        "copper_wall_torch" => Class::WallTorch(ID_COPPER_FLAME, side_index(property("facing"))),
        "redstone_torch" if lit => Class::RedstoneTorch(None),
        "redstone_wall_torch" if lit => Class::RedstoneTorch(Some(side_index(property("facing")))),
        "redstone_wire" if number("power") > 0 => Class::Wire {
            power: number("power"),
            sides: SIDE_NAMES.map(|side| match property(side) {
                Some("side") => 1,
                Some("up") => 2,
                _ => 0,
            }),
        },
        "repeater" if property("powered") == Some("true") => Class::Repeater {
            facing: side_index(property("facing")),
            delay: number("delay").max(1),
        },
        "lever" if property("powered") == Some("true") => Class::Lever {
            face: match property("face") {
                Some("floor") => 0,
                Some("ceiling") => 2,
                _ => 1,
            },
            facing: side_index(property("facing")),
        },
        "redstone_ore" | "deepslate_redstone_ore" if lit => Class::RedstoneOre,
        "furnace" if lit => Class::Furnace {
            facing: side_index(property("facing")),
            flame: true,
            height: 6.0 / 16.0,
        },
        "blast_furnace" if lit => Class::Furnace {
            facing: side_index(property("facing")),
            flame: false,
            height: 9.0 / 16.0,
        },
        "smoker" if lit => Class::Smoker,
        "campfire" if lit => Class::Campfire,
        "fire" => Class::Fire,
        "brewing_stand" => Class::BrewingStand,
        "ender_chest" => Class::EnderChest,
        "end_portal" => Class::EndPortal,
        "end_gateway" => Class::EndGateway,
        "nether_portal" => Class::NetherPortal,
        "end_rod" => Class::EndRod(facing_index(property("facing"))),
        "enchanting_table" => Class::EnchantingTable,
        "respawn_anchor" if number("charges") > 0 => Class::RespawnAnchor,
        "sculk_sensor" | "calibrated_sculk_sensor"
            if property("sculk_sensor_phase") == Some("active") =>
        {
            Class::SculkSensor
        }
        "crying_obsidian" => Class::CryingObsidian,
        "wet_sponge" => Class::WetSponge,
        "mycelium" => Class::Mycelium,
        "sand" | "red_sand" | "gravel" | "suspicious_sand" | "suspicious_gravel" | "anvil"
        | "chipped_anvil" | "damaged_anvil" | "dragon_egg" => loose(name),
        _ if name.ends_with("_concrete_powder") => loose(name),
        "spore_blossom" => Class::SporeBlossom,
        "beehive" | "bee_nest" if number("honey_level") >= 5 => Class::Beehive,
        "wither_rose" => Class::WitherRose,
        "dried_ghast" => Class::DriedGhast {
            wet: property("waterlogged") == Some("true"),
        },
        "firefly_bush" => Class::FireflyBush,
        "cherry_leaves" => Class::Leaves(ID_CHERRY, 0),
        "pale_oak_leaves" => Class::Leaves(ID_PALE_OAK, 0),
        "azalea_leaves" | "flowering_azalea_leaves" => Class::Leaves(ID_TINTED, AZALEA),
        name if name.ends_with("_leaves") => Class::Leaves(ID_TINTED, FOLIAGE),
        "pointed_dripstone"
            if property("vertical_direction") == Some("down")
                && property("thickness") == Some("tip")
                && property("waterlogged") != Some("true") =>
        {
            Class::DripstoneTip
        }
        "bubble_column" => Class::BubbleColumn {
            down: property("drag") == Some("true"),
        },
        name if name.ends_with("lightning_rod") => {
            Class::LightningRod(facing_index(property("facing")))
        }
        "barrier" => Class::Barrier,
        "light" => Class::Light,
        name if lit && (name == "candle" || name.ends_with("_candle")) => Class::Candle {
            count: number("candles").max(1),
            cake: false,
        },
        name if lit && name.ends_with("candle_cake") => Class::Candle {
            count: 1,
            cake: true,
        },
        _ => Class::None,
    }
}

impl Ambient {
    fn classify(&mut self, registry: &BlockRegistry) {
        self.ready = true;
        let physics = BlockPhysicsTable::new(registry);
        let mut boxes = Vec::new();
        self.states = (0..registry.state_count())
            .map(|id| {
                let id = id as u32;
                let name = registry.short_name(id).unwrap_or_default();
                let level = registry.property(id, "level");
                let liquid = match name {
                    "lava" => Liquid::Lava,
                    "water" if matches!(level, Some("0" | "8")) => Liquid::Water,
                    "water" => Liquid::FlowingWater,
                    "bubble_column" | "seagrass" | "tall_seagrass" | "kelp" | "kelp_plant" => {
                        Liquid::Water
                    }
                    _ if registry.property(id, "waterlogged") == Some("true") => Liquid::Water,
                    _ => Liquid::None,
                };
                boxes.clear();
                push_block_boxes(physics.get(registry, id), 0, 0, 0, &mut boxes);
                let whole = |b: &mako_physics_v774::Aabb| {
                    b.min_x <= 0.0 && b.min_z <= 0.0 && b.max_x >= 1.0 && b.max_z >= 1.0
                };
                State {
                    class: classify_block(registry, id),
                    liquid,
                    full: boxes
                        .iter()
                        .any(|b| whole(b) && b.min_y <= 0.0 && b.max_y >= 1.0),
                    top: boxes.iter().any(|b| whole(b) && b.max_y >= 1.0),
                    air: registry.is_air(id),
                    burns: [
                        "planks",
                        "log",
                        "wood",
                        "leaves",
                        "wool",
                        "hay",
                        "bookshelf",
                        "tnt",
                    ]
                    .iter()
                    .any(|part| name.contains(part)),
                    glass: name.contains("glass") || name.ends_with("ice"),
                }
            })
            .collect();
    }

    fn state(&self, world: &World, at: [i32; 3]) -> Option<State> {
        let id = world.block(at[0], at[1], at[2])?;
        self.states.get(id as usize).copied()
    }

    /// One game tick of the sampler and of the block entities.
    pub fn tick(
        &mut self,
        world: &World,
        registry: &BlockRegistry,
        effects: &mut Effects,
        sample: &Sample<'_>,
    ) {
        if !self.ready {
            self.classify(registry);
        }
        let centre = sample.feet.map(|v| v.floor() as i32);
        for reach in [SHORT, LONG] {
            for _ in 0..DRAWS {
                let at = centre.map(|c| {
                    let range = f64::from(reach);
                    c + (effects.unit() * range) as i32 - (effects.unit() * range) as i32
                });
                self.pick(world, effects, sample, at);
            }
        }
        self.block_entities(world, registry, effects, sample);
    }

    fn pick(&self, world: &World, effects: &mut Effects, sample: &Sample<'_>, at: [i32; 3]) {
        let Some(state) = self.state(world, at) else {
            return;
        };
        if state.class != Class::None {
            self.block_effect(world, effects, sample, at, state.class);
        }
        match state.liquid {
            Liquid::None => {}
            Liquid::Water => {
                if effects.roll(0.1) {
                    let pos = random_in(effects, at);
                    effects.spawn_id(ID_UNDERWATER, pos, [0.0; 3]);
                }
                self.drip(world, effects, at, false);
            }
            Liquid::FlowingWater => self.drip(world, effects, at, false),
            Liquid::Lava => {
                let above = self.state(world, [at[0], at[1] + 1, at[2]]);
                if above.is_some_and(|s| s.air) && effects.roll(0.01) {
                    let [x, y, z] = at.map(f64::from);
                    let pos = [x + effects.unit(), y + 1.0, z + effects.unit()];
                    effects.spawn_id(ID_LAVA, pos, [0.0; 3]);
                }
                self.drip(world, effects, at, true);
            }
        }
        if !state.full
            && let Some(name) = (sample.biome_name)(at)
            && let Some(&(_, particle, chance)) = BIOMES.iter().find(|(biome, ..)| *biome == name)
            && effects.roll(chance)
        {
            let pos = random_in(effects, at);
            effects.spawn_id(particle, pos, [0.0; 3]);
        }
    }

    /// A liquid above a ceiling drips through it now and then.
    fn drip(&self, world: &World, effects: &mut Effects, at: [i32; 3], lava: bool) {
        if !effects.roll(0.1) {
            return;
        }
        let [x, y, z] = at;
        let Some(ceiling) = self.state(world, [x, y - 1, z]) else {
            return;
        };
        if !ceiling.full || ceiling.glass || ceiling.liquid != Liquid::None {
            return;
        }
        if !self.state(world, [x, y - 2, z]).is_some_and(|s| s.air) {
            return;
        }
        let pos = [
            f64::from(x) + effects.unit(),
            f64::from(y - 1) - 0.05,
            f64::from(z) + effects.unit(),
        ];
        let id = if lava {
            ID_DRIP_LAVA_HANG
        } else {
            ID_DRIP_WATER_HANG
        };
        effects.spawn_id(id, pos, [0.0; 3]);
    }

    fn block_effect(
        &self,
        world: &World,
        effects: &mut Effects,
        sample: &Sample<'_>,
        at: [i32; 3],
        class: Class,
    ) {
        let [x, y, z] = at.map(f64::from);
        let middle = [x + 0.5, y + 0.5, z + 0.5];
        let near = |dx: f64, dy: f64, dz: f64| [x + 0.5 + dx, y + dy, z + 0.5 + dz];
        let still = [0.0; 3];
        let below = [at[0], at[1] - 1, at[2]];
        match class {
            Class::None => {}
            Class::Torch(flame) => {
                let pos = near(0.0, 0.7, 0.0);
                effects.spawn_id(ID_SMOKE, pos, still);
                effects.spawn_id(flame, pos, still);
            }
            Class::WallTorch(flame, facing) => {
                let [dx, dz] = SIDES[usize::from(facing)];
                let pos = near(-dx * 0.27, 0.92, -dz * 0.27);
                effects.spawn_id(ID_SMOKE, pos, still);
                effects.spawn_id(flame, pos, still);
            }
            Class::RedstoneTorch(wall) => {
                let [dx, dz, lift] = match wall {
                    Some(facing) => {
                        let [dx, dz] = SIDES[usize::from(facing)];
                        [-dx * 0.27, -dz * 0.27, 0.22]
                    }
                    None => [0.0; 3],
                };
                let jitter = [0; 3].map(|_| effects.signed() * 0.1);
                let pos = near(dx + jitter[0], 0.7 + lift + jitter[1], dz + jitter[2]);
                dust(effects, pos, REDSTONE_RED, 1.0);
            }
            Class::Wire { power, sides } => {
                let f = f64::from(power) / 15.0;
                let channel = |v: f64| (v.clamp(0.0, 1.0) * 255.0) as i32;
                let colour = channel(f * 0.6 + 0.4) << 16
                    | channel(f * f * 0.7 - 0.5) << 8
                    | channel(f * f * 0.6 - 0.7);
                for (side, [dx, dz]) in sides.into_iter().zip(SIDES) {
                    let length = if side == 0 { 0.3 } else { 0.5 };
                    if effects.roll(0.2 * length) {
                        let along = effects.unit() * length;
                        let pos = near(dx * along, 0.0625, dz * along);
                        dust(effects, pos, colour, 1.0);
                    }
                    if side == 2 && effects.roll(0.2) {
                        let pos = near(dx * 0.5, effects.unit(), dz * 0.5);
                        dust(effects, pos, colour, 1.0);
                    }
                }
            }
            Class::Repeater { facing, delay } => {
                let [dx, dz] = SIDES[usize::from(facing)];
                let push = if effects.roll(0.5) {
                    -5.0 / 16.0
                } else {
                    f64::from(2 * i32::from(delay) - 1) / 16.0
                };
                let jitter = [0; 3].map(|_| effects.signed() * 0.1);
                let pos = near(
                    dx * push + jitter[0],
                    0.4 + jitter[1],
                    dz * push + jitter[2],
                );
                dust(effects, pos, REDSTONE_RED, 1.0);
            }
            Class::Lever { face, facing } => {
                if effects.roll(0.25) {
                    let [dx, dz] = SIDES[usize::from(facing)];
                    let pos = match face {
                        0 => near(0.0, 0.7, 0.0),
                        2 => near(0.0, 0.3, 0.0),
                        _ => near(-dx * 0.2, 0.5, -dz * 0.2),
                    };
                    dust(effects, pos, REDSTONE_RED, 0.5);
                }
            }
            Class::RedstoneOre => {
                for face in FACES {
                    let other = [at[0] + face[0], at[1] + face[1], at[2] + face[2]];
                    if self.state(world, other).is_some_and(|s| s.full) {
                        continue;
                    }
                    let pos = std::array::from_fn(|i| match face[i] {
                        0 => f64::from(at[i]) + effects.unit(),
                        1 => f64::from(at[i]) + 1.0625,
                        _ => f64::from(at[i]) - 0.0625,
                    });
                    dust(effects, pos, REDSTONE_RED, 1.0);
                }
            }
            Class::Furnace {
                facing,
                flame,
                height,
            } => {
                let [dx, dz] = SIDES[usize::from(facing)];
                let aside = effects.signed() * 0.3;
                let pos = near(
                    dx * 0.52 + dz.abs() * aside,
                    effects.unit() * height,
                    dz * 0.52 + dx.abs() * aside,
                );
                effects.spawn_id(ID_SMOKE, pos, still);
                if flame {
                    effects.spawn_id(ID_FLAME, pos, still);
                }
            }
            Class::Smoker => effects.spawn_id(ID_SMOKE, near(0.0, 1.1, 0.0), still),
            Class::Campfire => {
                if effects.roll(0.2) {
                    let velocity = [effects.unit() * 0.5, 0.00005, effects.unit() * 0.5];
                    effects.spawn_id(ID_LAVA, middle, velocity);
                }
            }
            Class::Fire => self.fire(world, effects, at),
            Class::Candle { count, cake } => {
                const WICKS: [&[[u8; 3]]; 4] = [
                    &[[8, 8, 8]],
                    &[[6, 7, 8], [10, 8, 7]],
                    &[[8, 5, 10], [6, 7, 8], [9, 8, 7]],
                    &[[7, 5, 9], [10, 7, 9], [6, 7, 6], [9, 8, 6]],
                ];
                let wicks: &[[u8; 3]] = if cake {
                    &[[8, 16, 8]]
                } else {
                    WICKS[usize::from(count.clamp(1, 4)) - 1]
                };
                for wick in wicks {
                    let pos = [
                        x + f64::from(wick[0]) / 16.0,
                        y + f64::from(wick[1]) / 16.0,
                        z + f64::from(wick[2]) / 16.0,
                    ];
                    if effects.roll(0.3) {
                        effects.spawn_id(ID_SMOKE, pos, still);
                    }
                    effects.spawn_id(ID_SMALL_FLAME, pos, still);
                }
            }
            Class::BrewingStand => {
                let pos = [
                    x + 0.4 + effects.unit() * 0.2,
                    y + 0.7 + effects.unit() * 0.3,
                    z + 0.4 + effects.unit() * 0.2,
                ];
                effects.spawn_id(ID_SMOKE, pos, still);
            }
            Class::EnderChest => {
                for _ in 0..3 {
                    let sx = if effects.roll(0.5) { 1.0 } else { -1.0 };
                    let sz = if effects.roll(0.5) { 1.0 } else { -1.0 };
                    let pos = near(0.25 * sx, effects.unit(), 0.25 * sz);
                    let velocity = [
                        effects.unit() * sx,
                        (effects.unit() - 0.5) * 0.125,
                        effects.unit() * sz,
                    ];
                    effects.spawn_id(ID_PORTAL, pos, velocity);
                }
            }
            Class::EndPortal => {
                let pos = [x + effects.unit(), y + 0.8, z + effects.unit()];
                effects.spawn_id(ID_SMOKE, pos, still);
            }
            Class::EndGateway => {
                for face in FACES {
                    let other = [at[0] + face[0], at[1] + face[1], at[2] + face[2]];
                    if !self.state(world, other).is_some_and(|s| s.full) {
                        let along_x = face[0] == 0;
                        portal(effects, at, along_x);
                    }
                }
            }
            Class::NetherPortal => {
                // Which way they fly goes by the neighbours, not by the block's axis: along x
                // unless more portal is to the west or east, then along z (both axes, one and
                // three wide, Oracle run 51067777147). A portal one wide throws them out of
                // its frame's sides.
                let wide_in_x = [-1, 1].iter().any(|&side| {
                    self.state(world, [at[0] + side, at[1], at[2]])
                        .is_some_and(|s| s.class == Class::NetherPortal)
                });
                for _ in 0..4 {
                    portal(effects, at, !wide_in_x);
                }
            }
            Class::EndRod(facing) => {
                if effects.roll(0.2) {
                    let axis = FACES[usize::from(facing)];
                    let distance = 0.4 - (effects.unit() + effects.unit()) * 0.4;
                    let pos = std::array::from_fn(|i| {
                        middle[i] + effects.signed() * 0.05 + f64::from(axis[i]) * distance
                    });
                    let velocity = [0; 3].map(|_| effects.gaussian() * 0.005);
                    effects.spawn_id(ID_END_ROD, pos, velocity);
                }
            }
            Class::EnchantingTable => self.enchanting(world, effects, at),
            Class::RespawnAnchor => {
                let pos = near(effects.signed() * 0.5, 1.0, effects.signed() * 0.5);
                let velocity = [0.0, effects.unit() * 0.04, 0.0];
                effects.spawn_id(ID_REVERSE_PORTAL, pos, velocity);
            }
            Class::SculkSensor => {
                let face = (effects.unit() * 6.0) as usize;
                if let Some([dx, dz]) = face.checked_sub(2).and_then(|i| SIDES.get(i)) {
                    let pos = near(dx * 0.5, 0.25, dz * 0.5);
                    let velocity = [0.0, effects.unit() * 0.04, 0.0];
                    effects.spawn_id_with(
                        ID_DUST_TRANSITION,
                        pos,
                        velocity,
                        &ParticleData::DustColorTransition {
                            from_color: 0x39D6E0,
                            to_color: REDSTONE_RED,
                            scale: 1.0,
                        },
                    );
                }
            }
            Class::CryingObsidian => {
                if effects.roll(0.2) {
                    self.face_drip(world, effects, at, ID_DRIP_TEAR);
                }
            }
            Class::WetSponge => self.face_drip(world, effects, at, ID_DRIP_WATER_HANG),
            Class::Loose(colour) => {
                let below = self.state(world, [at[0], at[1] - 1, at[2]]);
                if effects.roll(1.0 / 16.0)
                    && below.is_some_and(|s| s.air || s.liquid != Liquid::None)
                {
                    let pos = [x + effects.unit(), y - 0.05, z + effects.unit()];
                    effects.falling_dust(pos, colour.map(|c| f32::from(c) / 255.0));
                }
            }
            Class::Mycelium => {
                if effects.roll(0.1) {
                    let pos = [x + effects.unit(), y + 1.1, z + effects.unit()];
                    effects.spawn_id(ID_MYCELIUM, pos, still);
                }
            }
            Class::SporeBlossom => {
                let pos = [x + effects.unit(), y + 0.7, z + effects.unit()];
                effects.spawn_id(ID_FALLING_SPORE, pos, still);
                for _ in 0..14 {
                    let other = [
                        at[0] + (effects.unit() * 21.0) as i32 - 10,
                        at[1] - (effects.unit() * 10.0) as i32,
                        at[2] + (effects.unit() * 21.0) as i32 - 10,
                    ];
                    if self.state(world, other).is_some_and(|s| !s.full) {
                        let pos = random_in(effects, other);
                        effects.spawn_id(ID_SPORE_AIR, pos, still);
                    }
                }
            }
            Class::Beehive => {
                let under = self.state(world, below);
                let room = under.is_some_and(|s| !s.full && s.liquid == Liquid::None);
                if room {
                    let pos = [x + effects.unit(), y - 0.05, z + effects.unit()];
                    effects.spawn_id(ID_DRIP_HONEY, pos, still);
                }
            }
            Class::WitherRose => {
                for _ in 0..3 {
                    if effects.roll(0.5) {
                        let pos = near(
                            effects.unit() / 5.0,
                            0.5 - effects.unit(),
                            effects.unit() / 5.0,
                        );
                        effects.spawn_id(ID_SMOKE, [pos[0], pos[1] + 0.5, pos[2]], still);
                    }
                }
            }
            Class::DriedGhast { wet } => {
                if effects.roll(1.0 / 6.0) {
                    if wet {
                        let pos = near(effects.signed() * 0.5, 1.0, effects.signed() * 0.5);
                        effects.spawn_id(ID_HAPPY_VILLAGER, pos, still);
                    } else {
                        effects.spawn_id(ID_WHITE_SMOKE, middle, [0.0, 0.02, 0.0]);
                    }
                }
            }
            Class::FireflyBush => {
                let block_light = world.block_light(at[0], at[1] + 1, at[2]).unwrap_or(0);
                let sky = world.sky_light(at[0], at[1] + 1, at[2]).unwrap_or(15);
                if (sample.night || sky <= 13) && block_light <= 13 && effects.roll(0.7) {
                    let (a, b, c) = (effects.signed(), effects.unit(), effects.signed());
                    effects.spawn_id(ID_FIREFLY, near(a * 5.0, b * 5.0, c * 5.0), still);
                }
            }
            Class::Leaves(id, colour) => {
                let under = self.state(world, below);
                let open = under.is_some_and(|s| !s.top);
                let chance = match id {
                    ID_CHERRY => 0.1,
                    ID_PALE_OAK => 0.02,
                    _ => 0.01,
                };
                if open && effects.roll(chance) {
                    let pos = [x + effects.unit(), y - 0.05, z + effects.unit()];
                    effects.spawn_id_with(id, pos, still, &ParticleData::Color(colour));
                }
                if sample.raining
                    && open
                    && effects.roll(1.0 / 15.0)
                    && world.sky_light(at[0], at[1] + 1, at[2]) == Some(15)
                {
                    let pos = [x + effects.unit(), y - 0.05, z + effects.unit()];
                    effects.spawn_id(ID_DRIP_WATER_HANG, pos, still);
                }
            }
            Class::DripstoneTip => self.dripstone(world, effects, at),
            Class::BubbleColumn { down: false } => {
                effects.spawn_id_always(ID_BUBBLE_UP, near(0.0, 0.0, 0.0), [0.0, 0.04, 0.0]);
                let pos = random_in(effects, at);
                effects.spawn_id_always(ID_BUBBLE_UP, pos, [0.0, 0.04, 0.0]);
            }
            Class::BubbleColumn { down: true } => {
                effects.spawn_id_always(ID_CURRENT_DOWN, [x + 0.5, y + 0.8, z], still);
            }
            Class::LightningRod(facing) => {
                let chance = (sample.game_time.rem_euclid(200) + 1) as f64 / 200.0;
                if sample.thundering
                    && effects.roll(chance)
                    && world.sky_light(at[0], at[1] + 1, at[2]) == Some(15)
                {
                    let axis = FACES[usize::from(facing)];
                    let count = 1 + (effects.unit() * 2.0) as usize;
                    for _ in 0..count {
                        let along = effects.signed() * 0.5;
                        let pos = std::array::from_fn(|i| {
                            middle[i]
                                + if axis[i] == 0 {
                                    effects.signed() * 0.125
                                } else {
                                    along
                                }
                        });
                        let velocity = axis.map(|a| f64::from(a.abs()) * effects.signed());
                        effects.spawn_id(ID_ELECTRIC_SPARK, pos, velocity);
                    }
                }
            }
            Class::Barrier | Class::Light => {
                let kind = if class == Class::Barrier {
                    "barrier"
                } else {
                    "light"
                };
                if sample.held == Some(kind)
                    && let Some(state) = world.block(at[0], at[1], at[2])
                {
                    effects.spawn_id_with(
                        ID_BLOCK_MARKER,
                        middle,
                        still,
                        &ParticleData::BlockState(state as i32),
                    );
                }
            }
        }
    }

    fn fire(&self, world: &World, effects: &mut Effects, at: [i32; 3]) {
        let [x, y, z] = at.map(f64::from);
        let floor = self.state(world, [at[0], at[1] - 1, at[2]]);
        if floor.is_some_and(|s| s.burns || s.top) {
            for _ in 0..3 {
                let pos = [
                    x + effects.unit(),
                    y + 0.5 + effects.unit() * 0.5,
                    z + effects.unit(),
                ];
                effects.spawn_id(ID_LARGE_SMOKE, pos, [0.0; 3]);
            }
            return;
        }
        for face in [FACES[1], FACES[2], FACES[3], FACES[4], FACES[5]] {
            let other = [at[0] + face[0], at[1] + face[1], at[2] + face[2]];
            if !self.state(world, other).is_some_and(|s| s.burns) {
                continue;
            }
            for _ in 0..2 {
                let pos = std::array::from_fn(|i| {
                    f64::from(at[i])
                        + match face[i] {
                            0 => effects.unit(),
                            1 => 1.0 - effects.unit() * 0.1,
                            _ => effects.unit() * 0.1,
                        }
                });
                effects.spawn_id(ID_LARGE_SMOKE, pos, [0.0; 3]);
            }
        }
    }

    /// Glyphs fly from the shelves two blocks out into the book.
    fn enchanting(&self, world: &World, effects: &mut Effects, at: [i32; 3]) {
        let [x, y, z] = at.map(f64::from);
        for dx in -2..=2i32 {
            for dz in -2..=2i32 {
                if dx.abs().max(dz.abs()) != 2 {
                    continue;
                }
                for dy in 0..=1 {
                    let shelf = [at[0] + dx, at[1] + dy, at[2] + dz];
                    let between = [at[0] + dx / 2, at[1] + dy, at[2] + dz / 2];
                    let powers = self.state(world, between).is_some_and(|s| s.air)
                        && world.block(shelf[0], shelf[1], shelf[2]).is_some()
                        && self.state(world, shelf).is_some_and(|s| s.burns && s.full);
                    if powers && effects.roll(1.0 / 16.0) {
                        let velocity = [
                            f64::from(dx) + effects.unit() - 0.5,
                            f64::from(dy) - effects.unit() - 1.0,
                            f64::from(dz) + effects.unit() - 0.5,
                        ];
                        effects.spawn_id(ID_ENCHANT, [x + 0.5, y + 2.0, z + 0.5], velocity);
                    }
                }
            }
        }
    }

    /// A drop on a random side or the underside of the block, if nothing covers it.
    fn face_drip(&self, world: &World, effects: &mut Effects, at: [i32; 3], id: i32) {
        let face = FACES[[0, 2, 3, 4, 5][(effects.unit() * 5.0) as usize % 5]];
        let other = [at[0] + face[0], at[1] + face[1], at[2] + face[2]];
        if self.state(world, other).is_some_and(|s| s.full) {
            return;
        }
        let pos = std::array::from_fn(|i| {
            f64::from(at[i])
                + match face[i] {
                    0 => effects.unit(),
                    1 => 1.1,
                    _ => -0.1,
                }
        });
        effects.spawn_id(id, pos, [0.0; 3]);
    }

    fn dripstone(&self, world: &World, effects: &mut Effects, at: [i32; 3]) {
        let mut top = at[1] + 1;
        while top < at[1] + 12
            && world
                .block(at[0], top, at[2])
                .and_then(|id| self.states.get(id as usize))
                .is_some_and(|s| !s.air && !s.full && s.liquid == Liquid::None)
        {
            top += 1;
        }
        let source = self
            .state(world, [at[0], top + 1, at[2]])
            .map_or(Liquid::None, |s| s.liquid);
        let (id, chance) = match source {
            Liquid::Water => (ID_DRIPSTONE_WATER, 0.12),
            Liquid::Lava => (ID_DRIPSTONE_LAVA, 0.12),
            Liquid::None | Liquid::FlowingWater => (ID_DRIPSTONE_WATER, 0.02),
        };
        if effects.roll(chance) {
            // The drop hangs at the tip, which is shifted sideways like the block's model
            // (real client, `1.21.11-block-probe` for the shift).
            let offset = block_offset("pointed_dripstone", at[0], at[2]);
            let pos = [
                f64::from(at[0]) + 0.5 + offset[0],
                f64::from(at[1]) + 0.25,
                f64::from(at[2]) + 0.5 + offset[2],
            ];
            effects.spawn_id(id, pos, [0.0; 3]);
        }
    }

    fn block_entities(
        &self,
        world: &World,
        registry: &BlockRegistry,
        effects: &mut Effects,
        sample: &Sample<'_>,
    ) {
        let [px, py, pz] = sample.feet;
        for (at, entry) in world.block_entities_near(px, pz, ENTITY_REACH) {
            let Some(id) = world.block(at[0], at[1], at[2]) else {
                continue;
            };
            let Some(name) = registry.short_name(id) else {
                continue;
            };
            let [x, y, z] = at.map(f64::from);
            let near_player =
                (x + 0.5 - px).powi(2) + (y + 0.5 - py).powi(2) + (z + 0.5 - pz).powi(2) < 256.0;
            match name {
                "campfire" | "soul_campfire" if registry.property(id, "lit") == Some("true") => {
                    let signal = registry.property(id, "signal_fire") == Some("true");
                    if effects.roll(0.11) {
                        let puffs = 2 + (effects.unit() * 2.0) as usize;
                        for _ in 0..puffs {
                            let sx = if effects.roll(0.5) { 1.0 } else { -1.0 };
                            let sz = if effects.roll(0.5) { 1.0 } else { -1.0 };
                            let pos = [
                                x + 0.5 + effects.unit() / 3.0 * sx,
                                y + effects.unit() + effects.unit(),
                                z + 0.5 + effects.unit() / 3.0 * sz,
                            ];
                            let kind = if signal {
                                ID_SIGNAL_SMOKE
                            } else {
                                ID_COSY_SMOKE
                            };
                            effects.spawn_id(kind, pos, [0.0, 0.07, 0.0]);
                        }
                    }
                    let facing = side_index(registry.property(id, "facing"));
                    for slot in food_slots(entry.data.as_ref()) {
                        if effects.roll(0.2) {
                            let [dx, dz] = food_corner(facing, slot);
                            let pos = [x + 0.5 + dx, y + 0.5, z + 0.5 + dz];
                            for _ in 0..4 {
                                effects.spawn_id(ID_SMOKE, pos, [0.0, 0.0005, 0.0]);
                            }
                        }
                    }
                }
                "spawner" if near_player => {
                    let pos = random_in(effects, at);
                    effects.spawn_id(ID_SMOKE, pos, [0.0; 3]);
                    effects.spawn_id(ID_FLAME, pos, [0.0; 3]);
                }
                "trial_spawner" => {
                    let flame = if registry.property(id, "ominous") == Some("true") {
                        ID_SOUL_FIRE_FLAME
                    } else {
                        ID_SMALL_FLAME
                    };
                    let spread =
                        |effects: &mut Effects| [x, y, z].map(|v| v + 0.5 + effects.signed() * 0.9);
                    match registry.property(id, "trial_spawner_state") {
                        Some(
                            "waiting_for_players"
                            | "waiting_for_reward_ejection"
                            | "ejecting_reward",
                        ) => {
                            if effects.roll(0.5) {
                                let pos = spread(effects);
                                effects.spawn_id(flame, pos, [0.0; 3]);
                            }
                        }
                        Some("active") => {
                            let pos = spread(effects);
                            effects.spawn_id(ID_SMOKE, pos, [0.0; 3]);
                            effects.spawn_id(flame, pos, [0.0; 3]);
                        }
                        Some("cooldown") => {
                            if effects.roll(1.0 / 3.0) {
                                let pos = spread(effects);
                                effects.spawn_id(ID_SMOKE, pos, [0.0; 3]);
                            }
                            if sample.game_time.rem_euclid(20) == 0 {
                                for _ in 0..20 + (effects.unit() * 4.0) as usize {
                                    let pos = [x + effects.unit(), y + 1.0, z + effects.unit()];
                                    effects.spawn_id(ID_SMOKE, pos, [0.0; 3]);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                "vault" if effects.roll(0.5) => {
                    let pos = [
                        x + 0.1 + effects.unit() * 0.8,
                        y + 0.25 + effects.unit() * 0.5,
                        z + 0.1 + effects.unit() * 0.8,
                    ];
                    effects.spawn_id(ID_SMOKE, pos, [0.0; 3]);
                    if registry.property(id, "vault_state") != Some("inactive") {
                        effects.spawn_id(ID_SMALL_FLAME, pos, [0.0; 3]);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The filled food slots of a campfire's block entity data.
fn food_slots(data: Option<&Nbt>) -> impl Iterator<Item = u8> + '_ {
    let items = match data {
        Some(Nbt::Compound(fields)) => fields.iter().find(|(name, _)| name == "Items"),
        _ => None,
    };
    let list: &[Nbt] = match items {
        Some((_, Nbt::List(list))) => list,
        _ => &[],
    };
    list.iter().take(4).filter_map(|item| {
        let Nbt::Compound(fields) = item else {
            return None;
        };
        fields.iter().find_map(|(name, value)| match value {
            Nbt::Byte(slot) if name == "Slot" => u8::try_from(*slot).ok(),
            _ => None,
        })
    })
}

/// The corner of a campfire the food of `slot` lies on, from the middle.
fn food_corner(facing: u8, slot: u8) -> [f64; 2] {
    // Slots go clockwise from the corner to the left of the side the campfire faces.
    let order: [usize; 4] = [0, 3, 1, 2];
    let turn = order
        .iter()
        .position(|&side| side == usize::from(facing.min(3)))
        .unwrap_or(0);
    let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
    corners[(usize::from(slot) + turn + 2) % 4].map(|v: f64| v * 0.3125)
}

fn random_in(effects: &mut Effects, at: [i32; 3]) -> [f64; 3] {
    at.map(|v| f64::from(v) + effects.unit())
}

fn dust(effects: &mut Effects, pos: [f64; 3], color: i32, scale: f32) {
    effects.spawn_id_with(ID_DUST, pos, [0.0; 3], &ParticleData::Dust { color, scale });
}

/// One portal particle: across the thin side (`along_x`: x) it starts 0.25 from the middle and
/// flies fast, along the others it starts anywhere and drifts.
fn portal(effects: &mut Effects, at: [i32; 3], thin_is_x: bool) {
    let mut pos = random_in(effects, at);
    let mut velocity = [0; 3].map(|_| (effects.unit() - 0.5) * 0.5);
    let axis = if thin_is_x { 0 } else { 2 };
    let sign = if effects.roll(0.5) { 1.0 } else { -1.0 };
    pos[axis] = f64::from(at[axis]) + 0.5 + 0.25 * sign;
    velocity[axis] = effects.unit() * 2.0 * sign;
    effects.spawn_id(ID_PORTAL, pos, velocity);
}

/// Whether `time` of day (ticks) is night for the firefly bush.
pub fn is_night(time: f64) -> bool {
    let t = time.rem_euclid(24000.0);
    (13000.0..23000.0).contains(&t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn night_is_between_13000_and_23000() {
        assert!(!is_night(12999.0));
        assert!(is_night(13000.0));
        assert!(is_night(22999.0));
        assert!(!is_night(23000.0));
        assert!(is_night(24000.0 * 7.0 + 18000.0));
    }

    const REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:torch": {"states": [{"id": 1, "default": true}]},
        "minecraft:water": {"states": [{"id": 2, "default": true, "properties": {"level": "0"}}]},
        "minecraft:stone": {"states": [{"id": 3, "default": true}]}
    }"#;

    fn world() -> (World, BlockRegistry) {
        let registry = BlockRegistry::from_blocks_report(REPORT).unwrap();
        let dimension = mako_world_v774::Dimension::OVERWORLD;
        let mut world = World::new(dimension);
        world.insert_column(
            0,
            0,
            mako_world_v774::Column {
                sections: vec![mako_world_v774::Section::Uniform(0); dimension.sections()],
                biomes: Vec::new(),
                sky_light: Vec::new(),
                block_light: Vec::new(),
                block_entities: Default::default(),
            },
        );
        (world, registry)
    }

    /// Particles per tick the sampler makes around a player at `feet` over `ticks` ticks.
    fn rate(world: &World, registry: &BlockRegistry, feet: [f64; 3], ticks: u32) -> f64 {
        let mut ambient = Ambient::default();
        let mut effects = Effects::new(11);
        let sample = Sample {
            feet,
            night: false,
            game_time: 0,
            raining: false,
            thundering: false,
            held: None,
            biome_name: &|_| None,
        };
        for _ in 0..ticks {
            ambient.tick(world, registry, &mut effects, &sample);
        }
        effects.block_spawns() as f64 / f64::from(ticks)
    }

    /// Expected picks a tick of the block `d` blocks away.
    fn picks(d: [i32; 3]) -> f64 {
        [(16, 256.0), (32, 1024.0)]
            .iter()
            .map(|&(range, square)| {
                DRAWS as f64
                    * d.iter()
                        .map(|&v| f64::from((range - v.abs()).max(0)) / square)
                        .product::<f64>()
            })
            .sum()
    }

    #[test]
    fn a_torch_is_picked_as_often_as_its_distance_says() {
        let (mut world, registry) = world();
        world.set_block(8, 64, 8, 1);
        for offset in [[0, 0, 0], [5, 0, 3], [0, 0, 18]] {
            let feet = [
                f64::from(8 - offset[0]) + 0.5,
                64.0,
                f64::from(8 - offset[2]) + 0.5,
            ];
            let want = 2.0 * picks(offset);
            let got = rate(&world, &registry, feet, 20000);
            assert!(
                (got - want).abs() < want * 0.12 + 0.002,
                "{offset:?}: {got} against {want}"
            );
        }
    }

    #[test]
    fn water_sheds_one_underwater_speck_in_ten_picks() {
        let (mut world, registry) = world();
        world.set_block(8, 64, 8, 2);
        let got = rate(&world, &registry, [8.5, 64.0, 8.5], 40000);
        let want = 0.1 * picks([0; 3]);
        assert!((got - want).abs() < 0.004, "{got} against {want}");
    }

    #[test]
    fn a_food_lies_on_its_own_corner() {
        let corners: Vec<_> = (0..4).map(|slot| food_corner(0, slot)).collect();
        for (i, a) in corners.iter().enumerate() {
            assert!(corners.iter().skip(i + 1).all(|b| a != b));
        }
    }
}
