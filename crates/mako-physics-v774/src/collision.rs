use mako_world_v774::{AIR, BlockRegistry, BlockRenderClass, BlockState, BlockStateInfo, World};

use crate::aabb::{Aabb, COLLISION_EPSILON};
use crate::block_shapes::{self, PixelBoxes};
use crate::math::floor_double;
use crate::outline::{self, Outline};
use mako_world_v774::position::outline_offset;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    Air,
    Solid,
    Water,
    Lava,
    BubbleColumnUp,
    BubbleColumnDown,
    Cobweb,
    Honey,
    Slime,
    Ice,
    PackedIce,
    BlueIce,
    SoulSand,
    SoulSoil,
    Farmland,
    PowderSnow,
    SweetBerryBush,
    Climbable,
    /// A ladder; the name is the way it faces. Vines stay `Climbable`.
    LadderNorth,
    LadderSouth,
    LadderEast,
    LadderWest,
    SlabBottom,
    SlabTop,
    /// A fence post with no neighbour; its arms are in `FenceArms`.
    Fence,
    /// A fence that joins its neighbours: bit 0 north, 1 east, 2 south, 3 west.
    FenceArms(u8),
    /// A wall or a shut fence gate: its outline, drawn up to 1.5 blocks.
    Tall(Outline),
    /// A block that collides with its outline (door, pane, chest, carpet). `blocks_motion` tells
    /// whether it also stops water and rain.
    Outlined {
        shape: Outline,
        blocks_motion: bool,
    },
    /// A block whose collision differs from its outline.
    Boxes {
        boxes: PixelBoxes,
        blocks_motion: bool,
    },
    /// No collision, but it stops water and rain: a sign, a banner, an open gate.
    Open,
    /// A thin post, shifted inside its cell by the position.
    Bamboo,
    /// Pointed dripstone: its outline, shifted inside its cell by the position.
    Dripstone(Outline),
    /// Climbable. What it holds up depends on the walker, so `player` adds its boxes; `floor`
    /// tells an overhanging piece, which also has a floor inside.
    Scaffolding {
        floor: bool,
    },
    /// A snow layer with this many layers (1 to 8); it is `layers - 1` eighths tall.
    SnowLayer(u8),
    Stairs(StairShape),
    /// A bed: nine pixels tall, and it bounces whoever lands on it.
    Bed,
    Passable,
}

impl BlockKind {
    /// A fence, a wall or a shut gate: 1.5 blocks tall, so it holds a player up.
    pub fn is_fence_or_wall(self) -> bool {
        matches!(self, Self::Fence | Self::FenceArms(_) | Self::Tall(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HorizontalFacing {
    North,
    South,
    East,
    West,
}

impl HorizontalFacing {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "north" => Some(Self::North),
            "south" => Some(Self::South),
            "east" => Some(Self::East),
            "west" => Some(Self::West),
            _ => None,
        }
    }
}

/// How a stair block is cut: which way it rises, whether it hangs from the top of the
/// cell, and whether it is a straight run or a corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StairShape {
    pub facing: HorizontalFacing,
    pub top: bool,
    pub corner: StairCorner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StairCorner {
    Straight,
    InnerLeft,
    InnerRight,
    OuterLeft,
    OuterRight,
}

impl StairShape {
    fn parse(info: &BlockStateInfo) -> Option<Self> {
        Self::from_properties(
            prop_value(info, "facing")?,
            prop_value(info, "half")?,
            prop_value(info, "shape")?,
        )
    }

    /// The shape for the `facing`, `half` and `shape` block state properties.
    pub fn from_properties(facing: &str, half: &str, shape: &str) -> Option<Self> {
        let corner = match shape {
            "straight" => StairCorner::Straight,
            "inner_left" => StairCorner::InnerLeft,
            "inner_right" => StairCorner::InnerRight,
            "outer_left" => StairCorner::OuterLeft,
            "outer_right" => StairCorner::OuterRight,
            _ => return None,
        };
        Some(Self {
            facing: HorizontalFacing::parse(facing)?,
            top: half == "top",
            corner,
        })
    }

    /// The quarters of the cell the step layer fills, as (x, z) signs around the centre
    /// (+1 is the east or south half). The stair rises towards `facing`; left and right
    /// are as seen looking that way.
    fn step_quarters(self, out: &mut [(i8, i8); 3]) -> usize {
        let (fx, fz): (i8, i8) = match self.facing {
            HorizontalFacing::East => (1, 0),
            HorizontalFacing::West => (-1, 0),
            HorizontalFacing::South => (0, 1),
            HorizontalFacing::North => (0, -1),
        };
        let (lx, lz) = (fz, -fx);
        let ahead_left = (fx + lx, fz + lz);
        let ahead_right = (fx - lx, fz - lz);
        match self.corner {
            StairCorner::OuterLeft => {
                out[0] = ahead_left;
                1
            }
            StairCorner::OuterRight => {
                out[0] = ahead_right;
                1
            }
            StairCorner::Straight => {
                out[0] = ahead_left;
                out[1] = ahead_right;
                2
            }
            StairCorner::InnerLeft => {
                out[0] = ahead_left;
                out[1] = ahead_right;
                out[2] = (lx - fx, lz - fz);
                3
            }
            StairCorner::InnerRight => {
                out[0] = ahead_left;
                out[1] = ahead_right;
                out[2] = (-lx - fx, -lz - fz);
                3
            }
        }
    }
}

fn push_stair_boxes(shape: StairShape, bx: f64, by: f64, bz: f64, out: &mut Vec<Aabb>) {
    let (base, step) = if shape.top { (0.5, 0.0) } else { (0.0, 0.5) };
    out.push(Aabb::new(
        bx,
        by + base,
        bz,
        bx + 1.0,
        by + base + 0.5,
        bz + 1.0,
    ));
    let mut quarters = [(0, 0); 3];
    let count = shape.step_quarters(&mut quarters);
    for &(qx, qz) in &quarters[..count] {
        let (x0, x1) = if qx > 0 { (0.5, 1.0) } else { (0.0, 0.5) };
        let (z0, z1) = if qz > 0 { (0.5, 1.0) } else { (0.0, 0.5) };
        out.push(Aabb::new(
            bx + x0,
            by + step,
            bz + z0,
            bx + x1,
            by + step + 0.5,
            bz + z1,
        ));
    }
}

/// The water in a block: `amount` runs from 0 (none) to 8 (a source or falling water); flowing
/// water of block state `level` 1 to 7 holds `8 - level`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FluidState {
    pub amount: u8,
    pub falling: bool,
}

impl FluidState {
    pub const NONE: Self = Self {
        amount: 0,
        falling: false,
    };
    pub const SOURCE: Self = Self {
        amount: 8,
        falling: false,
    };

    /// The water of a `water` block with its `level` property (0 source, 1 to 7 flowing, 8 and
    /// above falling).
    pub fn from_level(level: u8) -> Self {
        match level {
            0 => Self::SOURCE,
            1..=7 => Self {
                amount: 8 - level,
                falling: false,
            },
            _ => Self {
                amount: 8,
                falling: true,
            },
        }
    }

    pub fn is_empty(self) -> bool {
        self.amount == 0
    }

    /// The height of the water in its own block, in ninths of a block.
    pub fn own_height(self) -> f32 {
        f32::from(self.amount) / 9.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockPhysics {
    pub kind: BlockKind,
    pub friction: f32,
    pub speed_factor: f32,
    pub jump_factor: f32,
}

impl Default for BlockPhysics {
    fn default() -> Self {
        Self::AIR
    }
}

impl BlockKind {
    /// Whether standing in this block lets a player climb.
    pub fn is_climbable(self) -> bool {
        matches!(
            self,
            BlockKind::Climbable
                | BlockKind::Scaffolding { .. }
                | BlockKind::LadderNorth
                | BlockKind::LadderSouth
                | BlockKind::LadderEast
                | BlockKind::LadderWest
        )
    }
}

const BED_HEIGHT: f64 = 9.0 / 16.0;

impl BlockPhysics {
    pub const AIR: Self = Self {
        kind: BlockKind::Air,
        friction: 0.6,
        speed_factor: 1.0,
        jump_factor: 1.0,
    };

    pub const SOLID: Self = Self {
        kind: BlockKind::Solid,
        friction: 0.6,
        speed_factor: 1.0,
        jump_factor: 1.0,
    };

    pub fn is_liquid(self) -> bool {
        matches!(
            self.kind,
            BlockKind::Water
                | BlockKind::Lava
                | BlockKind::BubbleColumnUp
                | BlockKind::BubbleColumnDown
        )
    }

    pub fn is_solid_support(self) -> bool {
        !matches!(
            self.kind,
            BlockKind::Air
                | BlockKind::Water
                | BlockKind::Lava
                | BlockKind::BubbleColumnUp
                | BlockKind::BubbleColumnDown
                | BlockKind::Cobweb
                | BlockKind::PowderSnow
                | BlockKind::SweetBerryBush
                | BlockKind::Climbable
                | BlockKind::Scaffolding { .. }
                | BlockKind::LadderNorth
                | BlockKind::LadderSouth
                | BlockKind::LadderEast
                | BlockKind::LadderWest
                | BlockKind::Passable
                | BlockKind::Dripstone(_)
                | BlockKind::Outlined {
                    blocks_motion: false,
                    ..
                }
                | BlockKind::Boxes {
                    blocks_motion: false,
                    ..
                }
        )
    }
}

fn prop_value<'a>(info: &'a BlockStateInfo, key: &str) -> Option<&'a str> {
    info.properties
        .iter()
        .find(|(k, _)| k.as_ref() == key)
        .map(|(_, v)| v.as_ref())
}

fn has_solid_cutout_shape(short_name: &str) -> bool {
    matches!(
        short_name,
        "glass"
            | "glass_pane"
            | "iron_bars"
            | "cactus"
            | "spawner"
            | "trial_spawner"
            | "vault"
            | "barrier"
            | "beacon"
            | "copper_grate"
            | "bamboo"
            | "chain"
            | "iron_chain"
            | "end_rod"
            | "lantern"
            | "soul_lantern"
    ) || [
        "_leaves",
        "_door",
        "_trapdoor",
        "_bars",
        "_copper_grate",
        "_lantern",
    ]
    .iter()
    .any(|suffix| short_name.ends_with(suffix))
}

pub fn classify_block(registry: &BlockRegistry, state: BlockState) -> BlockPhysics {
    if state == AIR || registry.is_air(state) {
        return BlockPhysics::AIR;
    }
    let Some(entry) = registry.block(state) else {
        return BlockPhysics::SOLID;
    };
    let short = entry.short_name.as_str();
    let cutout = entry.render_class == BlockRenderClass::Cutout && !has_solid_cutout_shape(short);
    let shaped = block_shapes::kind_of(short, cutout, |key| registry.property(state, key));
    if let Some(kind) = shaped {
        return BlockPhysics {
            kind,
            ..BlockPhysics::SOLID
        };
    }
    match short {
        "water" => BlockPhysics {
            kind: BlockKind::Water,
            ..BlockPhysics::AIR
        },
        "lava" => BlockPhysics {
            kind: BlockKind::Lava,
            ..BlockPhysics::AIR
        },
        "bubble_column" => {
            let drag = registry
                .state(state)
                .and_then(|info| prop_value(info, "drag"))
                == Some("true");
            BlockPhysics {
                kind: if drag {
                    BlockKind::BubbleColumnDown
                } else {
                    BlockKind::BubbleColumnUp
                },
                ..BlockPhysics::AIR
            }
        }
        "cobweb" => BlockPhysics {
            kind: BlockKind::Cobweb,
            ..BlockPhysics::AIR
        },
        "honey_block" => BlockPhysics {
            kind: BlockKind::Honey,
            friction: 0.6,
            speed_factor: 0.4,
            jump_factor: 0.5,
        },
        "slime_block" => BlockPhysics {
            kind: BlockKind::Slime,
            friction: 0.8,
            speed_factor: 1.0,
            jump_factor: 1.0,
        },
        "ice" | "frosted_ice" => BlockPhysics {
            kind: BlockKind::Ice,
            friction: 0.98,
            speed_factor: 1.0,
            jump_factor: 1.0,
        },
        "packed_ice" => BlockPhysics {
            kind: BlockKind::PackedIce,
            friction: 0.98,
            speed_factor: 1.0,
            jump_factor: 1.0,
        },
        "blue_ice" => BlockPhysics {
            kind: BlockKind::BlueIce,
            friction: 0.989,
            speed_factor: 1.0,
            jump_factor: 1.0,
        },
        "soul_sand" => BlockPhysics {
            kind: BlockKind::SoulSand,
            friction: 0.6,
            speed_factor: 0.4,
            jump_factor: 1.0,
        },
        "soul_soil" => BlockPhysics {
            kind: BlockKind::SoulSoil,
            ..BlockPhysics::SOLID
        },
        // `place_wheat_seeds` hits farmland's top at y=0.9375, not the full-block top.
        "farmland" => BlockPhysics {
            kind: BlockKind::Farmland,
            ..BlockPhysics::SOLID
        },
        "powder_snow" => BlockPhysics {
            kind: BlockKind::PowderSnow,
            ..BlockPhysics::AIR
        },
        "sweet_berry_bush" => BlockPhysics {
            kind: BlockKind::SweetBerryBush,
            ..BlockPhysics::AIR
        },
        // `resin_clump_inside_player` places the clump in the player's own cell; it has no
        // collision box even though its render-class fallback would otherwise be solid.
        "resin_clump" => BlockPhysics {
            kind: BlockKind::Passable,
            ..BlockPhysics::AIR
        },
        "ladder" => {
            let facing = registry
                .state(state)
                .and_then(|info| prop_value(info, "facing"));
            BlockPhysics {
                kind: match facing {
                    Some("south") => BlockKind::LadderSouth,
                    Some("east") => BlockKind::LadderEast,
                    Some("west") => BlockKind::LadderWest,
                    _ => BlockKind::LadderNorth,
                },
                ..BlockPhysics::AIR
            }
        }
        "vine"
        | "twisting_vines"
        | "twisting_vines_plant"
        | "weeping_vines"
        | "weeping_vines_plant"
        | "cave_vines"
        | "cave_vines_plant" => BlockPhysics {
            kind: BlockKind::Climbable,
            ..BlockPhysics::AIR
        },
        _ if short.ends_with("_bed") => BlockPhysics {
            kind: BlockKind::Bed,
            ..BlockPhysics::SOLID
        },
        _ if short.ends_with("_slab") => {
            let slab_type = registry
                .state(state)
                .and_then(|info| prop_value(info, "type"));
            let kind = match slab_type {
                Some("double") => BlockKind::Solid,
                Some("top") => BlockKind::SlabTop,
                _ => BlockKind::SlabBottom,
            };
            BlockPhysics {
                kind,
                ..BlockPhysics::SOLID
            }
        }
        _ if short.ends_with("_fence") || short == "nether_brick_fence" => {
            let info = registry.state(state);
            let joined = |key: &str, bit: u8| {
                if info.and_then(|info| prop_value(info, key)) == Some("true") {
                    bit
                } else {
                    0
                }
            };
            let arms =
                joined("north", 1) | joined("east", 2) | joined("south", 4) | joined("west", 8);
            BlockPhysics {
                kind: if arms == 0 {
                    BlockKind::Fence
                } else {
                    BlockKind::FenceArms(arms)
                },
                ..BlockPhysics::SOLID
            }
        }
        "snow" => {
            let layers = registry
                .state(state)
                .and_then(|info| prop_value(info, "layers"))
                .and_then(|layers| layers.parse::<u8>().ok())
                .unwrap_or(1)
                .clamp(1, 8);
            BlockPhysics {
                kind: BlockKind::SnowLayer(layers),
                ..BlockPhysics::SOLID
            }
        }
        _ if short.ends_with("_stairs") => {
            match registry.state(state).and_then(StairShape::parse) {
                Some(shape) => BlockPhysics {
                    kind: BlockKind::Stairs(shape),
                    ..BlockPhysics::SOLID
                },
                None => BlockPhysics::SOLID,
            }
        }
        _ if cutout => BlockPhysics {
            kind: BlockKind::Passable,
            ..BlockPhysics::AIR
        },
        _ => BlockPhysics::SOLID,
    }
}

/// `classify_block` for every state of one registry, worked out once so a
/// collision probe is a table read instead of block name matching.
#[derive(Debug, Clone, Copy, Default)]
struct BlockStatePhysics {
    physics: BlockPhysics,
    outline: Option<Outline>,
    fluid: FluidState,
}

/// The water in `state`.
pub fn classify_fluid(registry: &BlockRegistry, state: BlockState) -> FluidState {
    let Some(entry) = registry.block(state) else {
        return FluidState::NONE;
    };
    match entry.short_name.as_str() {
        "water" => {
            let level = registry
                .state(state)
                .and_then(|info| prop_value(info, "level"))
                .and_then(|level| level.parse().ok())
                .unwrap_or(0);
            FluidState::from_level(level)
        }
        "bubble_column" => FluidState::SOURCE,
        _ => FluidState::NONE,
    }
}

#[derive(Debug, Clone, Default)]
pub struct BlockPhysicsTable {
    states: Vec<BlockStatePhysics>,
}

impl BlockPhysicsTable {
    pub fn new(registry: &BlockRegistry) -> Self {
        let states = (0..registry.state_count())
            .map(|state| {
                let state = state as BlockState;
                BlockStatePhysics {
                    physics: classify_block(registry, state),
                    outline: outline::of_state(registry, state),
                    fluid: classify_fluid(registry, state),
                }
            })
            .collect();
        Self { states }
    }

    /// The physics of `state`; `registry` must be the one the table was
    /// built from, and answers for states past the table.
    pub fn get(&self, registry: &BlockRegistry, state: BlockState) -> BlockPhysics {
        match self.states.get(state as usize) {
            Some(&cached) => cached.physics,
            None => classify_block(registry, state),
        }
    }

    /// The water in `state`.
    pub fn fluid(&self, registry: &BlockRegistry, state: BlockState) -> FluidState {
        match self.states.get(state as usize) {
            Some(&cached) => cached.fluid,
            None => classify_fluid(registry, state),
        }
    }

    /// The outline of `state`, looked up when the table was built rather than again for every
    /// raycast cell.
    pub fn outline(&self, registry: &BlockRegistry, state: BlockState) -> Option<Outline> {
        match self.states.get(state as usize) {
            Some(&cached) => cached.outline,
            None => outline::of_state(registry, state),
        }
    }
}

pub fn push_block_boxes(physics: BlockPhysics, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
    let bx = f64::from(x);
    let by = f64::from(y);
    let bz = f64::from(z);
    match physics.kind {
        BlockKind::Solid
        | BlockKind::Slime
        | BlockKind::Ice
        | BlockKind::PackedIce
        | BlockKind::BlueIce
        | BlockKind::SoulSoil => out.push(Aabb::new(bx, by, bz, bx + 1.0, by + 1.0, bz + 1.0)),
        BlockKind::SoulSand => out.push(Aabb::new(bx, by, bz, bx + 1.0, by + 0.875, bz + 1.0)),
        BlockKind::Farmland => out.push(Aabb::new(bx, by, bz, bx + 1.0, by + 0.9375, bz + 1.0)),
        BlockKind::Honey => out.push(Aabb::new(
            bx + 0.0625,
            by,
            bz + 0.0625,
            bx + 0.9375,
            by + 0.9375,
            bz + 0.9375,
        )),
        BlockKind::SlabBottom => out.push(Aabb::new(bx, by, bz, bx + 1.0, by + 0.5, bz + 1.0)),
        BlockKind::Bed => out.push(Aabb::new(bx, by, bz, bx + 1.0, by + BED_HEIGHT, bz + 1.0)),
        BlockKind::SlabTop => out.push(Aabb::new(bx, by + 0.5, bz, bx + 1.0, by + 1.0, bz + 1.0)),
        BlockKind::Stairs(shape) => push_stair_boxes(shape, bx, by, bz, out),
        BlockKind::Tall(shape) => out.extend(
            outline::boxes(shape)
                .iter()
                .map(|b| Aabb::new(bx + b[0], by, bz + b[2], bx + b[3], by + 1.5, bz + b[5])),
        ),
        BlockKind::Outlined { shape, .. } => outline::push(shape, [0.0; 3], [x, y, z], out),
        BlockKind::Dripstone(shape) => {
            let offset = outline_offset("pointed_dripstone", x, z);
            outline::push(shape, offset, [x, y, z], out);
        }
        BlockKind::Bamboo => {
            let [dx, _, dz] = outline_offset("bamboo", x, z);
            out.push(Aabb::new(
                bx + (0.40625 + dx),
                by,
                bz + (0.40625 + dz),
                bx + (0.59375 + dx),
                by + 1.0,
                bz + (0.59375 + dz),
            ));
        }
        BlockKind::Boxes { boxes, .. } => out.extend(boxes.iter().map(|b| {
            let [x0, y0, z0, x1, y1, z1] = b.map(|pixels| f64::from(pixels) / 16.0);
            Aabb::new(bx + x0, by + y0, bz + z0, bx + x1, by + y1, bz + z1)
        })),
        // A fence post is 4 pixels wide and 1.5 blocks tall; the arms are as wide as the post.
        BlockKind::Fence => out.push(Aabb::new(
            bx + 0.375,
            by,
            bz + 0.375,
            bx + 0.625,
            by + 1.5,
            bz + 0.625,
        )),
        BlockKind::FenceArms(arms) => {
            out.push(Aabb::new(
                bx + 0.375,
                by,
                bz + 0.375,
                bx + 0.625,
                by + 1.5,
                bz + 0.625,
            ));
            if arms & 1 != 0 {
                out.push(Aabb::new(
                    bx + 0.375,
                    by,
                    bz,
                    bx + 0.625,
                    by + 1.5,
                    bz + 0.375,
                ));
            }
            if arms & 2 != 0 {
                out.push(Aabb::new(
                    bx + 0.625,
                    by,
                    bz + 0.375,
                    bx + 1.0,
                    by + 1.5,
                    bz + 0.625,
                ));
            }
            if arms & 4 != 0 {
                out.push(Aabb::new(
                    bx + 0.375,
                    by,
                    bz + 0.625,
                    bx + 0.625,
                    by + 1.5,
                    bz + 1.0,
                ));
            }
            if arms & 8 != 0 {
                out.push(Aabb::new(
                    bx,
                    by,
                    bz + 0.375,
                    bx + 0.375,
                    by + 1.5,
                    bz + 0.625,
                ));
            }
        }
        // One layer has no collision; every further layer adds an eighth.
        BlockKind::SnowLayer(layers) => {
            if layers > 1 {
                out.push(Aabb::new(
                    bx,
                    by,
                    bz,
                    bx + 1.0,
                    by + f64::from(layers - 1) * 0.125,
                    bz + 1.0,
                ));
            }
        }
        // The ladder is a 3/16 plate on the block it hangs on.
        BlockKind::LadderNorth => {
            out.push(Aabb::new(bx, by, bz + 0.8125, bx + 1.0, by + 1.0, bz + 1.0))
        }
        BlockKind::LadderSouth => out.push(Aabb::new(bx, by, bz, bx + 1.0, by + 1.0, bz + 0.1875)),
        BlockKind::LadderEast => out.push(Aabb::new(bx, by, bz, bx + 0.1875, by + 1.0, bz + 1.0)),
        BlockKind::LadderWest => {
            out.push(Aabb::new(bx + 0.8125, by, bz, bx + 1.0, by + 1.0, bz + 1.0))
        }
        BlockKind::Air
        | BlockKind::Water
        | BlockKind::Lava
        | BlockKind::BubbleColumnUp
        | BlockKind::BubbleColumnDown
        | BlockKind::Cobweb
        | BlockKind::PowderSnow
        | BlockKind::SweetBerryBush
        | BlockKind::Climbable
        | BlockKind::Scaffolding { .. }
        | BlockKind::Open
        | BlockKind::Passable => {}
    }
}

pub trait CollisionWorld {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics;

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>);

    /// Interaction outlines used by the crosshair raycast. Most blocks use their
    /// collision boxes; shaped or non-colliding blocks override this.
    fn pick_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        self.block_boxes(x, y, z, out);
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool;

    /// The water in the block. Worlds that know the `level` of flowing water override this;
    /// by default every water or bubble column block is a source.
    fn fluid_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        match self.block_physics(x, y, z).kind {
            BlockKind::Water | BlockKind::BubbleColumnUp | BlockKind::BubbleColumnDown => {
                FluidState::SOURCE
            }
            _ => FluidState::NONE,
        }
    }

    /// The lava in the block: like the water, a `level` 1 to 7 holds `8 - level` and lower than a
    /// source (`lava_flow`). By default every lava block is a source.
    fn lava_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        match self.block_physics(x, y, z).kind {
            BlockKind::Lava => FluidState::SOURCE,
            _ => FluidState::NONE,
        }
    }

    /// The real world behind this view, for block names, tags and the held
    /// item. Test worlds have none.
    fn dig_world(&self) -> Option<WorldCollider<'_>> {
        None
    }
}

#[derive(Clone, Copy)]
pub struct WorldCollider<'a> {
    pub world: &'a World,
    pub registry: &'a BlockRegistry,
    table: Option<&'a BlockPhysicsTable>,
}

impl<'a> WorldCollider<'a> {
    pub fn new(world: &'a World, registry: &'a BlockRegistry) -> Self {
        Self {
            world,
            registry,
            table: None,
        }
    }

    /// Reads block physics from `table`, built from this collider's registry.
    pub fn with_table(self, table: &'a BlockPhysicsTable) -> Self {
        Self {
            table: Some(table),
            ..self
        }
    }
}

impl CollisionWorld for WorldCollider<'_> {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
        self.world
            .block(x, y, z)
            .map_or(BlockPhysics::AIR, |state| match self.table {
                Some(table) => table.get(self.registry, state),
                None => classify_block(self.registry, state),
            })
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        let physics = self.block_physics(x, y, z);
        push_block_boxes(physics, x, y, z, out);
    }

    fn pick_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        let Some(state) = self.world.block(x, y, z) else {
            return;
        };
        let shape = match self.table {
            Some(table) => table.outline(self.registry, state),
            None => outline::of_state(self.registry, state),
        };
        let Some(shape) = shape else {
            push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
            return;
        };
        let name = self.registry.short_name(state).unwrap_or_default();
        outline::push(shape, outline_offset(name, x, z), [x, y, z], out);
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.world.column(chunk_x, chunk_z).is_some()
    }

    fn fluid_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        self.world
            .block(x, y, z)
            .map_or(FluidState::NONE, |state| match self.table {
                Some(table) => table.fluid(self.registry, state),
                None => classify_fluid(self.registry, state),
            })
    }

    fn lava_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        self.world.block(x, y, z).map_or(FluidState::NONE, |state| {
            match self.registry.block(state) {
                Some(entry) if entry.short_name == "lava" => {
                    let level = self
                        .registry
                        .state(state)
                        .and_then(|info| prop_value(info, "level"))
                        .and_then(|level| level.parse().ok())
                        .unwrap_or(0);
                    FluidState::from_level(level)
                }
                _ => FluidState::NONE,
            }
        })
    }

    fn dig_world(&self) -> Option<WorldCollider<'_>> {
        Some(*self)
    }
}

/// A world with the boxes of entities a player stands on and bumps into (boats), on top of
/// its blocks. Each box shows up in every block cell it overlaps.
pub struct WithEntityBoxes<'a, W> {
    pub world: &'a W,
    pub boxes: &'a [Aabb],
}

impl<W: CollisionWorld> CollisionWorld for WithEntityBoxes<'_, W> {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
        self.world.block_physics(x, y, z)
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        self.world.block_boxes(x, y, z, out);
        let (bx, by, bz) = (f64::from(x), f64::from(y), f64::from(z));
        for b in self.boxes {
            if b.min_x < bx + 1.0
                && b.max_x > bx
                && b.min_y < by + 1.0
                && b.max_y > by
                && b.min_z < bz + 1.0
                && b.max_z > bz
            {
                out.push(*b);
            }
        }
    }

    fn pick_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        self.world.pick_boxes(x, y, z, out);
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.world.is_loaded(chunk_x, chunk_z)
    }

    fn fluid_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        self.world.fluid_state(x, y, z)
    }

    fn lava_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        self.world.lava_state(x, y, z)
    }

    fn dig_world(&self) -> Option<WorldCollider<'_>> {
        self.world.dig_world()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CollisionResult {
    pub dx: f64,
    pub dy: f64,
    pub dz: f64,
    pub collided_x: bool,
    pub collided_y: bool,
    pub collided_z: bool,
    pub horizontal_collision: bool,
}

fn collect_boxes(query: &Aabb, world: &impl CollisionWorld, out: &mut Vec<Aabb>) {
    out.clear();
    let min_x = floor_double(query.min_x - COLLISION_EPSILON) - 1;
    let max_x = floor_double(query.max_x + COLLISION_EPSILON) + 1;
    let min_y = floor_double(query.min_y - COLLISION_EPSILON) - 1;
    let max_y = floor_double(query.max_y + COLLISION_EPSILON) + 1;
    let min_z = floor_double(query.min_z - COLLISION_EPSILON) - 1;
    let max_z = floor_double(query.max_z + COLLISION_EPSILON) + 1;
    for y in min_y..=max_y {
        for z in min_z..=max_z {
            for x in min_x..=max_x {
                world.block_boxes(x, y, z, out);
            }
        }
    }
}

pub fn has_collision(aabb: &Aabb, world: &impl CollisionWorld) -> bool {
    let deflated = aabb.deflate(COLLISION_EPSILON, COLLISION_EPSILON, COLLISION_EPSILON);
    let mut boxes = Vec::new();
    collect_boxes(&deflated, world, &mut boxes);
    boxes.iter().any(|b| deflated.intersects(b))
}

fn collide_axes(aabb: &Aabb, dx: f64, dy: f64, dz: f64, boxes: &[Aabb]) -> (f64, f64, f64) {
    let mut moved = *aabb;
    let mut rx = dx;
    let mut ry = dy;
    let mut rz = dz;

    if ry != 0.0 {
        for b in boxes {
            ry = b.collide_y(&moved, ry);
        }
        moved = moved.offset(0.0, ry, 0.0);
    }

    let z_first = rz.abs() > rx.abs();
    if z_first && rz != 0.0 {
        for b in boxes {
            rz = b.collide_z(&moved, rz);
        }
        moved = moved.offset(0.0, 0.0, rz);
    }
    if rx != 0.0 {
        for b in boxes {
            rx = b.collide_x(&moved, rx);
        }
        moved = moved.offset(rx, 0.0, 0.0);
    }
    if !z_first && rz != 0.0 {
        for b in boxes {
            rz = b.collide_z(&moved, rz);
        }
    }

    (rx, ry, rz)
}

/// How much of `step` the box can move, one axis after the other, without stepping up.
pub(crate) fn collide_with(
    aabb: &Aabb,
    step: [f64; 3],
    world: &impl CollisionWorld,
    scratch: &mut Vec<Aabb>,
) -> [f64; 3] {
    let [dx, dy, dz] = step;
    collect_boxes(&aabb.expand_towards(dx, dy, dz), world, scratch);
    collide_axes(aabb, dx, dy, dz, scratch).into()
}

pub fn collide_swept(
    aabb: &Aabb,
    dx: f64,
    dy: f64,
    dz: f64,
    step_height: f64,
    on_ground: bool,
    world: &impl CollisionWorld,
) -> CollisionResult {
    let expanded = aabb.expand_towards(dx, dy, dz);
    let mut boxes = Vec::new();
    collect_boxes(&expanded, world, &mut boxes);

    let (mut rx, mut ry, mut rz) = collide_axes(aabb, dx, dy, dz, &boxes);
    let collided_x = (rx - dx).abs() > COLLISION_EPSILON;
    let collided_y = (ry - dy).abs() > COLLISION_EPSILON;
    let collided_z = (rz - dz).abs() > COLLISION_EPSILON;
    let mut horizontal_collision = collided_x || collided_z;

    let landed = collided_y && dy < 0.0;
    if (on_ground || landed) && horizontal_collision && step_height > 0.0 {
        // A fall that ends on the floor lands first and steps from there: a wall taller than
        // the step height beside the landing spot stays a wall (1.21 rule, how Grim predicts it).
        let base_y = if landed { ry } else { 0.0 };
        let start = aabb.offset(0.0, base_y, 0.0);
        let step_expanded = start.expand_towards(dx, step_height, dz);
        let mut step_boxes = Vec::new();
        collect_boxes(&step_expanded, world, &mut step_boxes);

        let base_dist = rx * rx + rz * rz;
        // The lowest ledge that gets the player further wins, not the highest in reach
        // (`lantern_chain`: the lantern's body before its cap).
        let mut tried = 0.0;
        let mut step = None;
        while step.is_none()
            && let Some(ledge) = step_boxes
                .iter()
                .map(|b| b.max_y - start.min_y)
                .filter(|&height| height > tried && height <= step_height)
                .min_by(f64::total_cmp)
        {
            tried = ledge;
            let (sx, sy, sz) = collide_axes(&start, dx, ledge, dz, &step_boxes);
            step = (sx * sx + sz * sz > base_dist).then_some((sx, sy, sz));
        }
        if let Some((best_x, best_y, best_z)) = step {
            let down_start = start.offset(best_x, best_y, best_z);
            let drop_y =
                collide_axes(&down_start, 0.0, -best_y + (ry - base_y), 0.0, &step_boxes).1;
            rx = best_x;
            ry = base_y + best_y + drop_y;
            rz = best_z;
            horizontal_collision =
                (rx - dx).abs() > COLLISION_EPSILON || (rz - dz).abs() > COLLISION_EPSILON;
        }
    }

    CollisionResult {
        dx: rx,
        dy: ry,
        dz: rz,
        collided_x: (rx - dx).abs() > COLLISION_EPSILON,
        collided_y: (ry - dy).abs() > COLLISION_EPSILON,
        collided_z: (rz - dz).abs() > COLLISION_EPSILON,
        horizontal_collision,
    }
}

#[cfg(test)]
mod tests {
    use rustc_hash::FxHashMap;

    use super::*;

    #[derive(Default)]
    pub(crate) struct MockWorld {
        blocks: FxHashMap<(i32, i32, i32), BlockPhysics>,
    }

    impl MockWorld {
        pub fn flat_floor(y: i32, radius: i32) -> Self {
            let mut world = Self::default();
            for x in -radius..=radius {
                for z in -radius..=radius {
                    world.set(x, y, z, BlockPhysics::SOLID);
                }
            }
            world
        }

        pub fn set(&mut self, x: i32, y: i32, z: i32, physics: BlockPhysics) {
            if physics.kind == BlockKind::Air {
                self.blocks.remove(&(x, y, z));
            } else {
                self.blocks.insert((x, y, z), physics);
            }
        }
    }

    impl CollisionWorld for MockWorld {
        fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
            self.blocks
                .get(&(x, y, z))
                .copied()
                .unwrap_or(BlockPhysics::AIR)
        }

        fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
            push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
        }

        fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
            true
        }
    }

    fn stairs(facing: HorizontalFacing, top: bool, corner: StairCorner) -> BlockPhysics {
        BlockPhysics {
            kind: BlockKind::Stairs(StairShape {
                facing,
                top,
                corner,
            }),
            ..BlockPhysics::SOLID
        }
    }

    fn stair_boxes(physics: BlockPhysics) -> Vec<Aabb> {
        let mut out = Vec::new();
        push_block_boxes(physics, 0, 0, 0, &mut out);
        out
    }

    #[test]
    fn flowing_water_holds_eight_minus_its_level() {
        assert_eq!(FluidState::from_level(0), FluidState::SOURCE);
        assert_eq!(FluidState::from_level(3).amount, 5);
        assert_eq!(FluidState::from_level(7).amount, 1);
        let falling = FluidState::from_level(8);
        assert!(falling.falling && falling.amount == 8);
        assert!(FluidState::NONE.is_empty());
        assert_eq!(FluidState::SOURCE.own_height(), 8.0 / 9.0);
    }

    fn covers(boxes: &[Aabb], x: f64, y: f64, z: f64) -> bool {
        boxes.iter().any(|b| {
            x > b.min_x && x < b.max_x && y > b.min_y && y < b.max_y && z > b.min_z && z < b.max_z
        })
    }

    #[test]
    fn stairs_fill_the_base_and_the_quarters_they_rise_towards() {
        use HorizontalFacing::*;
        let straight = stair_boxes(stairs(East, false, StairCorner::Straight));
        assert!(covers(&straight, 0.25, 0.25, 0.25));
        assert!(covers(&straight, 0.75, 0.75, 0.25));
        assert!(covers(&straight, 0.75, 0.75, 0.75));
        assert!(!covers(&straight, 0.25, 0.75, 0.25));
        assert!(!covers(&straight, 0.25, 0.75, 0.75));

        let hanging = stair_boxes(stairs(North, true, StairCorner::Straight));
        assert!(covers(&hanging, 0.5, 0.75, 0.5));
        assert!(covers(&hanging, 0.25, 0.25, 0.25));
        assert!(!covers(&hanging, 0.25, 0.25, 0.75));

        // Facing south, left is east.
        let outer_left = stair_boxes(stairs(South, false, StairCorner::OuterLeft));
        assert!(covers(&outer_left, 0.75, 0.75, 0.75));
        assert!(!covers(&outer_left, 0.25, 0.75, 0.75));
        assert!(!covers(&outer_left, 0.75, 0.75, 0.25));
        let outer_right = stair_boxes(stairs(South, false, StairCorner::OuterRight));
        assert!(covers(&outer_right, 0.25, 0.75, 0.75));
        assert!(!covers(&outer_right, 0.75, 0.75, 0.75));
        let inner_left = stair_boxes(stairs(South, false, StairCorner::InnerLeft));
        assert!(covers(&inner_left, 0.75, 0.75, 0.25));
        assert!(covers(&inner_left, 0.25, 0.75, 0.75));
        assert!(!covers(&inner_left, 0.25, 0.75, 0.25));
        let inner_right = stair_boxes(stairs(South, false, StairCorner::InnerRight));
        assert!(covers(&inner_right, 0.25, 0.75, 0.25));
        assert!(!covers(&inner_right, 0.75, 0.75, 0.25));
    }

    #[test]
    fn a_player_walks_up_a_stair_but_not_into_the_next_full_block() {
        let mut world = MockWorld::flat_floor(0, 8);
        world.set(
            3,
            1,
            0,
            stairs(HorizontalFacing::East, false, StairCorner::Straight),
        );
        let start = Aabb::from_feet(2.6, 1.0, 0.5, 0.6, 1.8);
        let res = collide_swept(&start, 0.28, -0.0784, 0.0, 0.6, true, &world);
        assert!((res.dx - 0.28).abs() < 1e-9, "stepped dx {}", res.dx);
        assert!((res.dy - 0.5).abs() < 1e-9, "stepped dy {}", res.dy);
        assert!(!res.horizontal_collision);
    }

    #[test]
    fn a_fall_lands_before_it_steps_so_a_tall_wall_stays_a_wall() {
        // Floor top at 1.0, a full block beside the landing spot (top 2.0). The player falls
        // along its face from 1.437: stepping from the landing spot (1.0) cannot clear it.
        let mut world = MockWorld::flat_floor(0, 8);
        world.set(2, 1, 0, BlockPhysics::SOLID);
        let start = Aabb::from_feet(1.7, 1.437, 0.5, 0.6, 1.8);
        let res = collide_swept(&start, 0.2, -0.85, 0.0, 0.6, false, &world);
        assert!(res.collided_x && res.collided_y);
        assert!(res.dx.abs() < 1e-9, "dx {}", res.dx);
        assert!((res.dy + 0.437).abs() < 1e-9, "dy {}", res.dy);

        // A half block beside the landing spot is still stepped onto.
        world.set(
            2,
            1,
            0,
            BlockPhysics {
                kind: BlockKind::SlabBottom,
                ..BlockPhysics::SOLID
            },
        );
        let res = collide_swept(&start, 0.2, -0.85, 0.0, 0.6, false, &world);
        assert!((res.dx - 0.2).abs() < 1e-9, "dx {}", res.dx);
        assert!((res.dy + 0.437 - 0.5).abs() < 1e-9, "dy {}", res.dy);
    }

    #[test]
    fn swept_collision_handles_floor_walls_step_up_and_ceiling() {
        let mut world = MockWorld::flat_floor(0, 8);
        let player = Aabb::from_feet(0.5, 1.0, 0.5, 0.6, 1.8);

        let fall = collide_swept(&player, 0.0, -0.5, 0.0, 0.6, false, &world);
        assert!(fall.collided_y);
        assert!(fall.dy.abs() < 1e-9);

        // 0.5-block bottom slab ahead can be stepped onto with step_height = 0.6.
        world.set(
            2,
            1,
            0,
            BlockPhysics {
                kind: BlockKind::SlabBottom,
                ..BlockPhysics::SOLID
            },
        );
        let stepped = collide_swept(&player, 1.8, 0.0, 0.0, 0.6, true, &world);
        assert!(!stepped.collided_x);
        assert!((stepped.dx - 1.8).abs() < 1e-6);
        assert!((stepped.dy - 0.5).abs() < 1e-6);

        // Full 1.0-block wall ahead cannot be stepped over when step_height = 0.6.
        world.set(2, 1, 0, BlockPhysics::SOLID);
        let blocked = collide_swept(&player, 1.8, 0.0, 0.0, 0.6, true, &world);
        assert!(blocked.collided_x);
        assert!(blocked.horizontal_collision);
        assert!(blocked.dx < 1.25);

        // Ceiling clearance test.
        world.set(0, 3, 0, BlockPhysics::SOLID);
        assert!(has_collision(
            &Aabb::from_feet(0.5, 1.0, 0.5, 0.6, 2.2),
            &world
        ));
        assert!(!has_collision(
            &Aabb::from_feet(0.5, 1.0, 0.5, 0.6, 1.8),
            &world
        ));
    }

    #[test]
    fn classify_block_identifies_1_21_11_special_blocks() {
        let report = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:honey_block": {"states": [{"id": 1, "default": true}]},
            "minecraft:blue_ice": {"states": [{"id": 2, "default": true}]},
            "minecraft:bubble_column": {"states": [
                {"id": 3, "properties": {"drag": "false"}},
                {"id": 4, "properties": {"drag": "true"}}
            ]},
            "minecraft:oak_slab": {"states": [
                {"id": 5, "properties": {"type": "bottom"}},
                {"id": 6, "properties": {"type": "double"}}
            ]},
            "minecraft:short_grass": {"states": [{"id": 7, "default": true}]},
            "minecraft:stone_button": {"states": [
                {"id": 8, "properties": {"face": "floor", "facing": "east", "powered": "true"}}
            ]},
            "minecraft:snow": {"states": [
                {"id": 9, "properties": {"layers": "1"}}
            ]}
        }"#;
        let reg = BlockRegistry::from_blocks_report(report).unwrap();
        assert_eq!(classify_block(&reg, 0).kind, BlockKind::Air);
        assert_eq!(classify_block(&reg, 1).kind, BlockKind::Honey);
        assert_eq!(classify_block(&reg, 2).kind, BlockKind::BlueIce);
        assert_eq!(classify_block(&reg, 2).friction, 0.989);
        assert_eq!(classify_block(&reg, 3).kind, BlockKind::BubbleColumnUp);
        assert_eq!(classify_block(&reg, 4).kind, BlockKind::BubbleColumnDown);
        assert_eq!(classify_block(&reg, 5).kind, BlockKind::SlabBottom);
        assert_eq!(classify_block(&reg, 6).kind, BlockKind::Solid);
        assert_eq!(classify_block(&reg, 7).kind, BlockKind::Passable);

        let table = BlockPhysicsTable::new(&reg);
        let boxes = |state| table.outline(&reg, state).map(outline::boxes);
        assert_eq!(
            boxes(8),
            Some(&[[0.375, 0.0, 0.3125, 0.625, 0.0625, 0.6875]][..])
        );
        assert_eq!(boxes(9), Some(&[[0.0, 0.0, 0.0, 1.0, 0.125, 1.0]][..]));
        for state in 0..12 {
            assert_eq!(
                table.get(&reg, state),
                classify_block(&reg, state),
                "state {state}"
            );
        }
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.set_block(0, 0, 0, 1);
        let plain = WorldCollider::new(&world, &reg);
        let tabled = plain.with_table(&table);
        for y in -1..2 {
            assert_eq!(plain.block_physics(0, y, 0), tabled.block_physics(0, y, 0));
        }
    }
}
