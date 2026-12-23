//! Mobs of the singleplayer world: natural spawning, physics, a little AI,
//! fighting and drops, plus the packets that show them to clients.
//!
//! Numbers come from the Minecraft Wiki (Mob, Spawn, Damage, Knockback,
//! Experience pages) and from the real 1.21.11 server's packet stream
//! (`traces/1.21.11-entity-state`: spawn, hurt, death and removal packets).
//! Mobs steer in a straight line toward their goal (no pathfinding yet) and
//! see solid full blocks only.

use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound::{
    EntityEvent, MoveEntityPos, MoveEntityPosRot, MoveEntityRot, RemoveEntities, RotateHead,
    SetEntityMotion, SpawnEntity, TeleportEntity,
};
use mako_protocol::v774::hud::SoundHolder;
use mako_protocol::v774::hud::clientbound::Sound;
use mako_protocol::v774::hud::clientbound::{Animate, DamageEvent, TakeItemEntity};
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};
use mako_protocol::v774::slot::{Slot, clientbound::SetEquipment};
use mako_world_v774::{AIR, BlockRegistry, BlockRenderClass, ItemRegistry};

mod husbandry;

pub use husbandry::{Husbandry, ItemUse};

use super::items::{ItemDrop, Rng};
use super::mob_path::{self as path, Shapes};
use super::mob_sounds as snd;
use super::registries::{ARROW_KIND, EXPERIENCE_ORB_KIND, MOB_KIND_BASE};
use super::save::{SavedMobV774, SavedMobsV774};
use super::server::{MAX_QUANTIZED_DELTA, angle_byte, quantized};
use super::world::ServerWorld;
use mako_physics_v774::collision::push_block_boxes;
use mako_physics_v774::{Aabb, BlockPhysicsTable};

const GRAVITY: f64 = 0.08;
const AIR_DRAG: f64 = 0.98;
const GROUND_FRICTION: f64 = 0.6;
const FRICTION_AIR: f64 = 0.91;
const JUMP_POWER: f64 = 0.42;
const STEP_HEIGHT: f64 = 0.6;
const WATER_DRAG: f64 = 0.8;
const WATER_GRAVITY: f64 = 0.02;
const WATER_SWIM_UP: f64 = 0.04;
const EPSILON: f64 = 1.0e-7;
const MAX_STEP: f64 = 8.0;
const ID_BASE: i32 = 0x2000_0000;
const UUID_PREFIX: u128 = 0x6d61_6b6f_6d6f_6200 << 64;

/// The server's sync interval for living entities.
const SYNC_INTERVAL: u64 = 3;
/// Invulnerability after a hit, in ticks; a second hit inside the second half only counts above
/// the first.
const HURT_INVULNERABLE: u32 = 20;
/// Ticks a dead mob lies on its side before it is removed.
const DEATH_TICKS: u32 = 20;
const HEALTH_INDEX: u8 = 9;
const POSE_INDEX: u8 = 6;
const FLAGS_INDEX: u8 = 0;
const POSE_DYING: i32 = 7;
const CREEPER_SWELL_INDEX: u8 = 16;
const ORB_VALUE_INDEX: u8 = 8;
const FLAG_ON_FIRE: i8 = 1;
const LIVING_FLAGS_INDEX: u8 = 8;
const LIVING_USING_ITEM: i8 = 1;
const MOB_FLAGS_INDEX: u8 = 15;
const SPIDER_FLAGS_INDEX: u8 = 16;
const SPIDER_CLIMBING: i8 = 1;
const MOB_AGGRESSIVE: i8 = 4;
/// Entity event 3: the entity died. 60: the poof of its removal.
const EVENT_DEATH: i8 = 3;
const EVENT_POOF: i8 = 60;
/// `damage_type` ids in the registry order of 1.21.11 (alphabetical; `explosion` 9, `generic`
/// 18 and `trident` 45 were read from real packets, the others sit between them).
pub const DAMAGE_EXPLOSION: i32 = 9;
pub const DAMAGE_GENERIC: i32 = 18;
pub const DAMAGE_MOB_ATTACK: i32 = 28;
pub const DAMAGE_MOB_PROJECTILE: i32 = 30;
pub const DAMAGE_ON_FIRE: i32 = 31;
pub const DAMAGE_PLAYER_ATTACK: i32 = 34;
pub const DAMAGE_FALL: i32 = 10;
pub const DAMAGE_GENERIC_KILL: i32 = 19;

/// Ticks a day has; night for monsters runs from 13000 to 23000.
const DAY_LENGTH: i64 = 24_000;
const SPAWN_MIN_DISTANCE: f64 = 24.0;
const SPAWN_MAX_DISTANCE: f64 = 56.0;
const DESPAWN_FAR: f64 = 128.0;
const DESPAWN_NEAR: f64 = 32.0;
const DESPAWN_CHANCE: f64 = 1.0 / 800.0;
const BABY_ZOMBIE_EXPERIENCE: i32 = 12;
const NIGHT_DARKENING: i32 = 11;
const ANIMAL_LIGHT: i32 = 9;
const HOSTILE_CAP: usize = 70;
const PASSIVE_CAP: usize = 10;
const IDLE_BEFORE_DESPAWN: u32 = 600;
/// A kill counts as the player's this long after their last hit.
const PLAYER_KILL_TICKS: u32 = 100;
const RARE_DROP_CHANCE: f64 = 0.025;
const SPAWN_EVERY: u64 = 20;
const PACK_ATTEMPTS: usize = 4;
const CHUNK_POPULATE_CHANCE: f64 = 0.1;
const CHUNKS_PER_TICK: usize = 2;
const MAX_MOBS: usize = 400;
const MAX_ORBS: usize = 256;
/// Ticks after spawning before a hunter picks a target.
const TARGET_DELAY: u32 = 22;
/// A skeleton with a bow draws on its second tick (traces/1.21.11-mobs-ai2).
const BOW_TARGET_DELAY: u32 = 2;
/// Ticks a zombie or creeper walks at its target before it raises its arms.
const ARMS_DELAY: u32 = 4;
const BOW_DRAW: u32 = 20;
/// Ticks a hunter keeps after a target it cannot see, and longer after one that hit it.
const MEMORY: u32 = 60;
const GRUDGE_MEMORY: u32 = 300;
/// How far up or down a hit zombie's call for help carries.
const CALL_HEIGHT: f64 = 10.0;
/// How far past its own box a mob's swing reaches, to each side.
const MELEE_REACH: f64 = 0.828;
/// Block light a spider takes for daylight, and how often it looks.
const SPIDER_BRIGHT: i32 = 12;
const SPIDER_LOOK_EVERY: u32 = 10;
const SPIDER_GIVE_UP: f64 = 1.0 / 200.0;
const LEAP_NEAR: f64 = 2.0;
const LEAP_FAR: f64 = 4.0;
const LEAP_CHANCE: f64 = 1.0 / 6.0;
const BOW_WAIT: i32 = 40;
const BOW_WAIT_HARD: i32 = 20;
const BOW_MEMORY: i32 = 60;
const STRAFE_INPUT: f64 = 0.5;
const STRAFE_SPEED: f64 = 0.25;
/// Ticks a mob pushes against something before it asks for a path.
const STUCK_TICKS: u32 = 6;
/// Climbing a ladder: the player's clamp (0.15) and the upward push when walking into a wall
/// (0.2), both proven for the player by the climb traces.
const CLIMB_SPEED: f64 = 0.15;
const CLIMB_UP: f64 = 0.2;
/// Ticks a zombie takes to break a door: "approximately 10 seconds", whatever the door's type
/// (Minecraft Wiki, Zombie, "Breaking doors"). Only on Hard, only wooden and copper doors, and
/// only for up to 10 % of zombies (every tenth id here).
const DOOR_BREAK_TICKS: u32 = 200;
const PATH_COOLDOWN: u32 = 40;
const PATH_GOAL_DRIFT: f64 = 3.0;
const WAYPOINT_REACHED: f64 = 0.45;
const PANIC_TICKS: u32 = 42;
const PANIC_SPEED: f64 = 1.55;
const PANIC_DISTANCE: f64 = 5.0;
const MAX_ARROWS: usize = 128;
const VOID_DEPTH: f64 = 64.0;

/// A player as the mobs see them.
#[derive(Debug, Clone, Copy)]
pub struct PlayerRef {
    pub peer: u64,
    pub entity_id: i32,
    pub position: [f64; 3],
    /// Survival and not dead: the only players mobs attack.
    pub targetable: bool,
    /// Item ids in the main and off hand, 0 for an empty one.
    pub held: [i32; 2],
    /// The loaded area around the player, in chunks.
    pub radius: i32,
}

const PLAYER_WIDTH: f64 = 0.6;
const PLAYER_HEIGHT: f64 = 1.8;
const PLAYER_EYE: f64 = 1.62;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MobKind {
    Pig,
    Cow,
    Sheep,
    Chicken,
    Zombie,
    Skeleton,
    Creeper,
    Spider,
}

impl MobKind {
    pub const ALL: [MobKind; 8] = [
        MobKind::Pig,
        MobKind::Cow,
        MobKind::Sheep,
        MobKind::Chicken,
        MobKind::Zombie,
        MobKind::Skeleton,
        MobKind::Creeper,
        MobKind::Spider,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Pig => "minecraft:pig",
            Self::Cow => "minecraft:cow",
            Self::Sheep => "minecraft:sheep",
            Self::Chicken => "minecraft:chicken",
            Self::Zombie => "minecraft:zombie",
            Self::Skeleton => "minecraft:skeleton",
            Self::Creeper => "minecraft:creeper",
            Self::Spider => "minecraft:spider",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// The id this kind has in the entity type registry the server sends.
    pub fn kind_id(self) -> i32 {
        MOB_KIND_BASE + Self::ALL.iter().position(|kind| *kind == self).unwrap_or(0) as i32
    }

    pub fn hostile(self) -> bool {
        matches!(
            self,
            Self::Zombie | Self::Skeleton | Self::Creeper | Self::Spider
        )
    }

    pub fn max_health(self) -> f32 {
        match self {
            Self::Pig | Self::Cow => 10.0,
            Self::Sheep => 8.0,
            Self::Chicken => 4.0,
            Self::Zombie | Self::Skeleton | Self::Creeper => 20.0,
            Self::Spider => 16.0,
        }
    }

    /// Box width and height.
    pub fn size(self) -> (f64, f64) {
        match self {
            Self::Pig => (0.9, 0.9),
            Self::Cow => (0.9, 1.4),
            Self::Sheep => (0.9, 1.3),
            Self::Chicken => (0.4, 0.7),
            Self::Zombie => (0.6, 1.95),
            Self::Skeleton => (0.6, 1.99),
            Self::Creeper => (0.6, 1.7),
            Self::Spider => (1.4, 0.9),
        }
    }

    pub fn eye_height(self) -> f64 {
        match self {
            Self::Pig => 0.765,
            Self::Cow => 1.3,
            Self::Sheep => 1.235,
            Self::Chicken => 0.644,
            Self::Zombie => 1.74,
            Self::Skeleton => 1.74,
            Self::Creeper => 1.445,
            Self::Spider => 0.65,
        }
    }

    /// The movement speed attribute.
    pub fn speed(self) -> f64 {
        match self {
            Self::Pig => 0.25,
            Self::Cow => 0.2,
            Self::Sheep => 0.23,
            Self::Chicken => 0.25,
            Self::Zombie => 0.23,
            Self::Skeleton => 0.25,
            Self::Creeper => 0.25,
            Self::Spider => 0.3,
        }
    }

    /// Experience a kill gives: monsters 5, animals 1 to 3.
    fn experience(self, rng: &mut Rng) -> i32 {
        if self.hostile() {
            5
        } else {
            1 + (rng.unit() * 3.0) as i32
        }
    }

    /// How far it notices a player.
    fn follow_range(self) -> f64 {
        match self {
            Self::Zombie => 35.0,
            _ => 16.0,
        }
    }

    /// Wiki loot tables: (item, minimum, maximum).
    fn loot(self) -> &'static [(&'static str, i32, i32)] {
        match self {
            Self::Pig => &[("minecraft:porkchop", 1, 3)],
            Self::Cow => &[("minecraft:leather", 0, 2), ("minecraft:beef", 1, 3)],
            Self::Sheep => &[("minecraft:mutton", 1, 2), ("minecraft:white_wool", 1, 1)],
            Self::Chicken => &[("minecraft:feather", 0, 2), ("minecraft:chicken", 1, 1)],
            Self::Zombie => &[("minecraft:rotten_flesh", 0, 2)],
            Self::Skeleton => &[("minecraft:bone", 0, 2), ("minecraft:arrow", 0, 2)],
            Self::Creeper => &[("minecraft:gunpowder", 0, 2)],
            Self::Spider => &[("minecraft:string", 0, 2)],
        }
    }

    /// Whether sunlight sets it on fire.
    fn burns(self) -> bool {
        matches!(self, Self::Zombie | Self::Skeleton)
    }

    /// The sound event of this kind for `event`, when it has one.
    fn sound(self, event: SoundEvent) -> Option<i32> {
        use SoundEvent::{Ambient, Death, Hurt, Step};
        Some(match (self, event) {
            (Self::Pig, Ambient) => snd::PIG_AMBIENT,
            (Self::Pig, Hurt) => snd::PIG_HURT,
            (Self::Pig, Death) => snd::PIG_DEATH,
            (Self::Pig, Step) => snd::PIG_STEP,
            (Self::Cow, Ambient) => snd::COW_AMBIENT,
            (Self::Cow, Hurt) => snd::COW_HURT,
            (Self::Cow, Death) => snd::COW_DEATH,
            (Self::Cow, Step) => snd::COW_STEP,
            (Self::Sheep, Ambient) => snd::SHEEP_AMBIENT,
            (Self::Sheep, Hurt) => snd::SHEEP_HURT,
            (Self::Sheep, Death) => snd::SHEEP_DEATH,
            (Self::Sheep, Step) => snd::SHEEP_STEP,
            (Self::Chicken, Ambient) => snd::CHICKEN_AMBIENT,
            (Self::Chicken, Hurt) => snd::CHICKEN_HURT,
            (Self::Chicken, Death) => snd::CHICKEN_DEATH,
            (Self::Chicken, Step) => snd::CHICKEN_STEP,
            (Self::Zombie, Ambient) => snd::ZOMBIE_AMBIENT,
            (Self::Zombie, Hurt) => snd::ZOMBIE_HURT,
            (Self::Zombie, Death) => snd::ZOMBIE_DEATH,
            (Self::Zombie, Step) => snd::ZOMBIE_STEP,
            (Self::Skeleton, Ambient) => snd::SKELETON_AMBIENT,
            (Self::Skeleton, Hurt) => snd::SKELETON_HURT,
            (Self::Skeleton, Death) => snd::SKELETON_DEATH,
            (Self::Skeleton, Step) => snd::SKELETON_STEP,
            (Self::Creeper, Hurt) => snd::CREEPER_HURT,
            (Self::Creeper, Death) => snd::CREEPER_DEATH,
            (Self::Spider, Ambient) => snd::SPIDER_AMBIENT,
            (Self::Spider, Hurt) => snd::SPIDER_HURT,
            (Self::Spider, Death) => snd::SPIDER_DEATH,
            (Self::Spider, Step) => snd::SPIDER_STEP,
            (Self::Creeper, Ambient | Step) => return None,
        })
    }

    /// Melee damage on Normal difficulty.
    fn melee_damage(self) -> f32 {
        match self {
            Self::Zombie => 3.0,
            Self::Spider => 2.0,
            _ => 0.0,
        }
    }
}

/// The game difficulty; it scales what mobs do to a player and switches monsters off in peaceful.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Difficulty {
    Peaceful,
    Easy,
    #[default]
    Normal,
    Hard,
}

impl Difficulty {
    pub fn name(self) -> &'static str {
        match self {
            Self::Peaceful => "peaceful",
            Self::Easy => "easy",
            Self::Normal => "normal",
            Self::Hard => "hard",
        }
    }

    /// The protocol number: 0 peaceful, 1 easy, 2 normal, 3 hard.
    pub fn index(self) -> u8 {
        match self {
            Self::Peaceful => 0,
            Self::Easy => 1,
            Self::Normal => 2,
            Self::Hard => 3,
        }
    }

    pub fn from_index(index: i32) -> Option<Self> {
        match index {
            0 => Some(Self::Peaceful),
            1 => Some(Self::Easy),
            2 => Some(Self::Normal),
            3 => Some(Self::Hard),
            _ => None,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Peaceful, Self::Easy, Self::Normal, Self::Hard]
            .into_iter()
            .find(|d| d.name() == name)
    }

    /// Damage a mob does at this difficulty, from its Normal damage (Wiki: Difficulty).
    pub fn scale(self, normal: f32) -> f32 {
        match self {
            Self::Peaceful => 0.0,
            Self::Easy => (normal / 2.0 + 1.0).min(normal),
            Self::Normal => normal,
            Self::Hard => normal * 1.5,
        }
    }
}

/// Damage left after armour (Wiki: Armor): `armour` points and `toughness`, 25 % per 5 points at
/// most 80 %.
pub fn armour_reduction(damage: f32, armour: f32, toughness: f32) -> f32 {
    let reduced = (armour / 5.0).max(armour - damage / (2.0 + toughness / 4.0));
    damage * (1.0 - reduced.clamp(0.0, 20.0) / 25.0)
}

/// Armour points and toughness of a worn piece (Wiki: Armor).
pub fn armour_piece(name: &str) -> (f32, f32) {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    if name == "turtle_helmet" {
        return (2.0, 0.0);
    }
    let Some((tier, piece)) = name.split_once('_') else {
        return (0.0, 0.0);
    };
    let points = match (tier, piece) {
        ("leather", "helmet") => 1.0,
        ("leather", "chestplate") => 3.0,
        ("leather", "leggings") => 2.0,
        ("leather", "boots") => 1.0,
        ("golden", "helmet") => 2.0,
        ("golden", "chestplate") => 5.0,
        ("golden", "leggings") => 3.0,
        ("golden", "boots") => 1.0,
        ("chainmail", "helmet") => 2.0,
        ("chainmail", "chestplate") => 5.0,
        ("chainmail", "leggings") => 4.0,
        ("chainmail", "boots") => 1.0,
        ("iron", "helmet") => 2.0,
        ("iron", "chestplate") => 6.0,
        ("iron", "leggings") => 5.0,
        ("iron", "boots") => 2.0,
        ("diamond" | "netherite", "helmet") => 3.0,
        ("diamond" | "netherite", "chestplate") => 8.0,
        ("diamond" | "netherite", "leggings") => 6.0,
        ("diamond" | "netherite", "boots") => 3.0,
        _ => return (0.0, 0.0),
    };
    let toughness = match tier {
        "diamond" => 2.0,
        "netherite" => 3.0,
        _ => 0.0,
    };
    (points, toughness)
}

/// Whether armour softens this kind of damage: mob blows, arrows and explosions do; falls and
/// fire do not.
pub fn armour_applies(damage_type: i32) -> bool {
    matches!(
        damage_type,
        DAMAGE_MOB_ATTACK | DAMAGE_MOB_PROJECTILE | DAMAGE_EXPLOSION
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SoundEvent {
    Ambient,
    Hurt,
    Death,
    Step,
}

/// Sound sources of the sound packet.
const SOURCE_HOSTILE: i32 = 5;
const SOURCE_NEUTRAL: i32 = 6;
/// Blocks a mob walks between two footsteps (the real zombie and cow: 1.65).
const STRIDE: f64 = 1.65;
const STEP_VOLUME: f32 = 0.15;
/// Ticks of quiet an ambient sound leaves (the real mobs sounded about every 120 ticks).
const AMBIENT_QUIET: i32 = -80;

/// A sound packet at `at`.
pub(super) fn sound_payload(
    id: i32,
    source: i32,
    at: [f64; 3],
    volume: f32,
    pitch: f32,
    seed: i64,
) -> Option<Vec<u8>> {
    (Sound {
        sound: SoundHolder::Registry(id),
        source,
        x: (at[0] * 8.0) as i32,
        y: (at[1] * 8.0) as i32,
        z: (at[2] * 8.0) as i32,
        volume,
        pitch,
        seed,
    })
    .encode()
    .ok()
}

/// The motion packet a melee hit sends the player (recorded: `traces/1.21.11-mobs-ai3`, a zombie
/// beside a standing player sends (0, 0.27516, -0.2184) for strength 0.4): the old motion halved
/// plus the push, then the tick's friction (0.6 * 0.91 on the ground, 0.91 in the air) and
/// gravity, because the real server sends the player's motion after its tick. The player is taken
/// as standing still: sideways 0, falling at one tick of gravity on the ground.
pub fn hit_knockback(direction: [f64; 2], strength: f64, on_ground: bool) -> [f64; 3] {
    let rest_y = if on_ground { -0.0784 } else { 0.0 };
    let push_y = (rest_y / 2.0 + strength).min(0.4);
    let friction = if on_ground { 0.546 } else { 0.91 };
    [
        direction[0] * strength * friction,
        (push_y - 0.08) * 0.98,
        direction[1] * strength * friction,
    ]
}

/// Knockback of a blast on a player: from the blast to the eyes, scaled by the impact.
pub fn blast_knockback(eye: [f64; 3], center: [f64; 3], impact: f64) -> [f64; 3] {
    let d = [eye[0] - center[0], eye[1] - center[1], eye[2] - center[2]];
    let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1.0e-4);
    [
        d[0] / length * impact,
        d[1] / length * impact,
        d[2] / length * impact,
    ]
}

/// Sun position: true between sunset and sunrise, when monsters spawn in the open.
pub fn is_night(time_of_day: i64) -> bool {
    let t = time_of_day.rem_euclid(DAY_LENGTH);
    (13_000..23_000).contains(&t)
}

fn is_solid(blocks: &BlockRegistry, state: u32) -> bool {
    matches!(
        blocks.render_class(state),
        BlockRenderClass::Opaque | BlockRenderClass::Translucent
    )
}

fn solid_at(world: &mut ServerWorld, blocks: &BlockRegistry, x: i32, y: i32, z: i32) -> bool {
    world
        .block(x, y, z)
        .is_some_and(|state| is_solid(blocks, state))
}

fn is_water(blocks: &BlockRegistry, state: u32) -> bool {
    state != AIR && blocks.short_name(state) == Some("water")
}

fn water_at(world: &mut ServerWorld, blocks: &BlockRegistry, x: i32, y: i32, z: i32) -> bool {
    world
        .block(x, y, z)
        .is_some_and(|state| is_water(blocks, state))
}

fn slipperiness(blocks: &BlockRegistry, state: u32) -> f64 {
    match blocks.short_name(state) {
        Some("ice" | "packed_ice") => 0.98,
        Some("blue_ice") => 0.989,
        Some("slime_block") => 0.8,
        _ => GROUND_FRICTION,
    }
}

thread_local! {
    /// Boxes of one block while a move is clipped; kept so the move allocates nothing.
    static BOXES: std::cell::RefCell<Vec<Aabb>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn box_range(b: &Aabb, axis: usize) -> (f64, f64) {
    match axis {
        0 => (b.min_x, b.max_x),
        1 => (b.min_y, b.max_y),
        _ => (b.min_z, b.max_z),
    }
}

/// How far the box at `position` (bottom centre, `width` by `height`) may move along `axis` by
/// `delta` before a block shape (slab, stair, fence, wall, full block) stops it.
fn clip(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    table: &BlockPhysicsTable,
    position: [f64; 3],
    size: (f64, f64),
    axis: usize,
    delta: f64,
) -> f64 {
    let half = size.0 / 2.0;
    let low = [position[0] - half, position[1], position[2] - half];
    let high = [position[0] + half, position[1] + size.1, position[2] + half];
    let mut first = [0; 3];
    let mut last = [0; 3];
    for a in 0..3 {
        let (from, to) = if a == axis {
            (low[a].min(low[a] + delta), high[a].max(high[a] + delta))
        } else {
            (low[a] + EPSILON, high[a] - EPSILON)
        };
        first[a] = from.floor() as i32;
        last[a] = to.floor() as i32;
    }
    // A fence or wall reaches half a block above its cell.
    first[1] -= 1;
    let other = match axis {
        0 => [1, 2],
        1 => [0, 2],
        _ => [0, 1],
    };
    let mut allowed = delta;
    BOXES.with_borrow_mut(|boxes| {
        for x in first[0]..=last[0] {
            for y in first[1]..=last[1] {
                for z in first[2]..=last[2] {
                    let Some(state) = world.block(x, y, z) else {
                        continue;
                    };
                    if state == AIR {
                        continue;
                    }
                    boxes.clear();
                    push_block_boxes(table.get(blocks, state), x, y, z, boxes);
                    for b in boxes.iter() {
                        let overlaps = other.iter().all(|&o| {
                            let (lo, hi) = box_range(b, o);
                            lo < high[o] - EPSILON && hi > low[o] + EPSILON
                        });
                        if !overlaps {
                            continue;
                        }
                        let (near, far) = box_range(b, axis);
                        if delta > 0.0 && near >= high[axis] - EPSILON {
                            allowed = allowed.min(near - high[axis]);
                        } else if delta < 0.0 && far <= low[axis] + EPSILON {
                            allowed = allowed.max(far - low[axis]);
                        }
                    }
                }
            }
        }
    });
    allowed
}

/// Whether the segment from `from` to `to` passes every block shape.
fn clear_line(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    table: &BlockPhysicsTable,
    from: [f64; 3],
    to: [f64; 3],
) -> bool {
    let delta: [f64; 3] = std::array::from_fn(|a| to[a] - from[a]);
    let length = delta.iter().map(|d| d * d).sum::<f64>().sqrt();
    if length.is_nan() || length > 128.0 {
        return false;
    }
    let hits = |b: &Aabb| {
        let (mut enter, mut leave) = (0.0_f64, 1.0_f64);
        for axis in 0..3 {
            let (low, high) = box_range(b, axis);
            if delta[axis].abs() < EPSILON {
                if from[axis] <= low || from[axis] >= high {
                    return false;
                }
                continue;
            }
            let a = (low - from[axis]) / delta[axis];
            let z = (high - from[axis]) / delta[axis];
            enter = enter.max(a.min(z));
            leave = leave.min(a.max(z));
        }
        enter < leave
    };
    let steps = (length * 4.0).ceil().max(1.0) as i32;
    let mut last = None;
    BOXES.with_borrow_mut(|boxes| {
        for step in 0..=steps {
            let t = f64::from(step) / f64::from(steps);
            let cell: [i32; 3] = std::array::from_fn(|a| (from[a] + delta[a] * t).floor() as i32);
            if last == Some(cell) {
                continue;
            }
            last = Some(cell);
            for y in [cell[1] - 1, cell[1]] {
                let Some(state) = world.block(cell[0], y, cell[2]) else {
                    continue;
                };
                if state == AIR {
                    continue;
                }
                boxes.clear();
                push_block_boxes(table.get(blocks, state), cell[0], y, cell[2], boxes);
                if boxes.iter().any(hits) {
                    return false;
                }
            }
        }
        true
    })
}

/// What a move did: where the box ended and which axes it hit a block on.
struct Moved {
    position: [f64; 3],
    hit: [bool; 3],
}

/// Moves the box by `delta`, Y first, then the longer of X and Z.
fn slide(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    table: &BlockPhysicsTable,
    mut position: [f64; 3],
    size: (f64, f64),
    delta: [f64; 3],
) -> Moved {
    let mut hit = [false; 3];
    let order = if delta[0].abs() >= delta[2].abs() {
        [1, 0, 2]
    } else {
        [1, 2, 0]
    };
    for axis in order {
        let wanted = delta[axis].clamp(-MAX_STEP, MAX_STEP);
        if wanted == 0.0 {
            continue;
        }
        let allowed = clip(world, blocks, table, position, size, axis, wanted);
        hit[axis] = (allowed - wanted).abs() > EPSILON;
        position[axis] += allowed;
    }
    Moved { position, hit }
}

/// A move that climbs onto a ledge of up to `STEP_HEIGHT` when walking into one.
fn walk(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    table: &BlockPhysicsTable,
    position: [f64; 3],
    size: (f64, f64),
    delta: [f64; 3],
    can_step: bool,
) -> Moved {
    let plain = slide(world, blocks, table, position, size, delta);
    if !can_step || !(plain.hit[0] || plain.hit[2]) {
        return plain;
    }
    // Try again from one step higher, then settle back down.
    let up = clip(world, blocks, table, position, size, 1, STEP_HEIGHT);
    if up <= EPSILON {
        return plain;
    }
    let raised = [position[0], position[1] + up, position[2]];
    let forward = slide(
        world,
        blocks,
        table,
        raised,
        size,
        [delta[0], 0.0, delta[2]],
    );
    let walked = |p: [f64; 3]| (p[0] - position[0]).powi(2) + (p[2] - position[2]).powi(2);
    if walked(forward.position) <= walked(plain.position) + EPSILON {
        return plain;
    }
    let down = clip(world, blocks, table, forward.position, size, 1, -up);
    let mut end = forward.position;
    end[1] += down;
    Moved {
        position: end,
        hit: [forward.hit[0], delta[1] < 0.0, forward.hit[2]],
    }
}

fn yaw_to(dx: f64, dz: f64) -> f32 {
    (-dx).atan2(dz).to_degrees() as f32
}

fn wrap_degrees(angle: f32) -> f32 {
    let wrapped = angle.rem_euclid(360.0);
    if wrapped > 180.0 {
        wrapped - 360.0
    } else {
        wrapped
    }
}

/// Turns `from` toward `to` by at most `max` degrees.
fn approach(from: f32, to: f32, max: f32) -> f32 {
    from + wrap_degrees(to - from).clamp(-max, max)
}

/// What a mob wants to do this tick.
#[derive(Debug, Clone, Copy, Default)]
struct Intent {
    /// Walk toward this point (x, z) at this fraction of the speed.
    walk_to: Option<([f64; 2], f64)>,
    look_at: Option<[f64; 3]>,
    /// Keep still and face this way (a creeper swelling).
    hold: bool,
    /// Forward and leftward input while circling a target.
    strafe: Option<[f64; 2]>,
    /// Degrees the head may turn this tick; 0 means the idle 10.
    turn: f32,
}

#[derive(Debug, Clone, Copy)]
enum Goal {
    Idle {
        ticks: u32,
    },
    Wander {
        target: [f64; 2],
        ticks: u32,
        speed: f64,
    },
}

#[derive(Debug, Clone)]
pub struct Mob {
    pub id: i32,
    pub kind: MobKind,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub head_yaw: f32,
    pub health: f32,
    pub on_ground: bool,
    pub age: u32,
    /// Ticks of invulnerability left after a hit.
    pub hurt_time: u32,
    last_damage: f32,
    /// The age at which a player last hit it.
    player_hit: Option<u32>,
    /// Ticks a monster has had nothing to do with anyone near, for despawning.
    idle: u32,
    /// Zero while alive; counts up to `DEATH_TICKS` once dead.
    pub death_time: u32,
    pub burning: u32,
    goal: Goal,
    look_ticks: u32,
    look_target: Option<[f64; 3]>,
    attack_cooldown: u32,
    /// Creeper fuse in ticks, 0 while idle.
    pub fuse: i32,
    pub swelling: bool,
    pub farm: Husbandry,
    target: Option<i32>,
    provoked: bool,
    persistent: bool,
    fall_distance: f64,
    sent_position: [f64; 3],
    sent_velocity: [f64; 3],
    sent_yaw: i8,
    sent_pitch: i8,
    sent_head: i8,
    sent_flags: i8,
    /// Set when the mob vanishes without dying (a creeper that blew up).
    discard: bool,
    /// Fall distance of the last landing that is worth damage.
    landed_fall: f64,
    panic_speed: f64,
    /// The last move ran into a block sideways.
    blocked: bool,
    /// Waypoints (cell middles) still to walk, nearest first.
    path: Vec<[f64; 2]>,
    path_goal: [f64; 2],
    stuck: u32,
    path_cooldown: u32,
    /// Ticks a zombie has pushed on the same wooden door (Hard only).
    door_ticks: u32,
    ambient_time: i32,
    bow: Bow,
    aggressive: bool,
    /// Ticks spent walking at the target since it last stood still or hit.
    chase_ticks: u32,
    sent_living_flags: i8,
    sent_mob_flags: i8,
    sent_climbing: i8,
    /// A spider's last look at the light around it.
    bright: bool,
    /// The target hit this mob, or a zombie nearby.
    grudge: bool,
    /// Ticks the target has been out of sight.
    unseen: u32,
    step_distance: f64,
    rng: Rng,
}

/// What a skeleton's bow goal remembers.
#[derive(Debug, Clone, Copy, Default)]
struct Bow {
    /// The item id of the bow it was shown holding, 0 before the first tick.
    item: i32,
    drawing: Option<u32>,
    wait: i32,
    /// Ticks the target has been in sight (positive) or out of it (negative).
    seen: i32,
    strafing: i32,
    left: bool,
    back: bool,
}

/// Fuse length and swell trigger distance of a creeper, from the Wiki.
const CREEPER_FUSE: i32 = 30;
const CREEPER_TRIGGER: f64 = 3.0;
const CREEPER_CANCEL: f64 = 7.0;
const CREEPER_POWER: f64 = 3.0;
const MELEE_COOLDOWN: u32 = 20;
const MELEE_STOP_DISTANCE: f64 = 1.3;
const SKELETON_RANGE: f64 = 15.0;

impl Mob {
    fn new(id: i32, kind: MobKind, position: [f64; 3], yaw: f32, rng_seed: u64) -> Self {
        let mut rng = Rng::new(rng_seed);
        let wait = 20 + (rng.unit() * 100.0) as u32;
        Self {
            id,
            kind,
            position,
            velocity: [0.0; 3],
            yaw,
            pitch: 0.0,
            head_yaw: yaw,
            health: kind.max_health(),
            on_ground: false,
            age: 0,
            hurt_time: 0,
            last_damage: 0.0,
            death_time: 0,
            burning: 0,
            goal: Goal::Idle { ticks: wait },
            look_ticks: 0,
            look_target: None,
            attack_cooldown: 0,
            fuse: 0,
            swelling: false,
            farm: Husbandry::default(),
            target: None,
            provoked: false,
            persistent: false,
            idle: 0,
            player_hit: None,
            fall_distance: 0.0,
            sent_position: position,
            sent_velocity: [0.0; 3],
            sent_yaw: angle_byte(yaw),
            sent_pitch: 0,
            sent_head: angle_byte(yaw),
            sent_flags: 0,
            discard: false,
            landed_fall: 0.0,
            panic_speed: 1.0,
            blocked: false,
            path: Vec::new(),
            path_goal: [0.0; 2],
            stuck: 0,
            path_cooldown: 0,
            door_ticks: 0,
            ambient_time: 0,
            bow: Bow::default(),
            aggressive: false,
            chase_ticks: 0,
            sent_living_flags: 0,
            sent_mob_flags: 0,
            sent_climbing: 0,
            bright: false,
            grudge: false,
            unseen: 0,
            step_distance: 0.0,
            rng,
        }
    }

    /// Plays one of this mob's sounds where it stands.
    fn play(&mut self, event: SoundEvent, out: &mut MobOutput) {
        let Some(id) = self.kind.sound(event) else {
            return;
        };
        let (source, base) = match (event, self.kind) {
            (SoundEvent::Step, _) => (SOURCE_HOSTILE, STEP_VOLUME),
            (_, MobKind::Cow) => (SOURCE_NEUTRAL, 0.4),
            _ => (SOURCE_NEUTRAL, 1.0),
        };
        let source = if event == SoundEvent::Step && !self.kind.hostile() {
            SOURCE_NEUTRAL
        } else if self.kind.hostile() {
            SOURCE_HOSTILE
        } else {
            source
        };
        let pitch = if event == SoundEvent::Step {
            1.0
        } else {
            let base = if self.farm.is_baby() { 1.5 } else { 1.0 };
            base + (self.rng.unit() - self.rng.unit()) as f32 * 0.2
        };
        let seed = (self.rng.unit() * 9.0e15) as i64;
        out.broadcast
            .extend(sound_payload(id, source, self.position, base, pitch, seed));
    }

    pub fn is_dead(&self) -> bool {
        self.death_time > 0
    }

    fn uuid(&self) -> u128 {
        UUID_PREFIX | self.id as u128
    }

    fn flags(&self) -> i8 {
        if self.burning > 0 { FLAG_ON_FIRE } else { 0 }
    }

    fn living_flags(&self) -> i8 {
        if self.bow.drawing.is_some() {
            LIVING_USING_ITEM
        } else {
            0
        }
    }

    fn mob_flags(&self) -> i8 {
        if self.aggressive { MOB_AGGRESSIVE } else { 0 }
    }

    fn equipment_payload(&self) -> Option<Vec<u8>> {
        if self.bow.item == 0 {
            return None;
        }
        (SetEquipment {
            entity_id: self.id,
            slots: vec![(
                0,
                Slot {
                    count: 1,
                    item_id: self.bow.item,
                    added: Vec::new(),
                    removed: Vec::new(),
                },
            )],
        })
        .encode()
        .ok()
    }

    /// A spider pushing into a wall goes up it.
    fn climbing(&self) -> i8 {
        if self.kind == MobKind::Spider && self.blocked && !self.is_dead() {
            SPIDER_CLIMBING
        } else {
            0
        }
    }

    /// Data entries for the flags that changed since they were last sent.
    fn changed_entries(&mut self) -> Vec<EntityDataEntry> {
        let mut entries = Vec::new();
        let mut note = |index, value: i8, sent: &mut i8| {
            if value != *sent {
                *sent = value;
                entries.push(EntityDataEntry {
                    index,
                    value: EntityDataValue::Byte(value),
                });
            }
        };
        let (fire, living, mob) = (self.flags(), self.living_flags(), self.mob_flags());
        note(FLAGS_INDEX, fire, &mut self.sent_flags);
        note(LIVING_FLAGS_INDEX, living, &mut self.sent_living_flags);
        note(MOB_FLAGS_INDEX, mob, &mut self.sent_mob_flags);
        let climbing = self.climbing();
        note(SPIDER_FLAGS_INDEX, climbing, &mut self.sent_climbing);
        entries
    }

    fn forget(&mut self) {
        self.target = None;
        self.grudge = false;
        self.unseen = 0;
    }

    fn hunt(&mut self, player: i32) {
        self.target = Some(player);
        self.grudge = true;
        self.unseen = 0;
    }

    fn health_entry(&self) -> EntityDataEntry {
        EntityDataEntry {
            index: HEALTH_INDEX,
            value: EntityDataValue::Float(self.health),
        }
    }

    /// The entries that differ from the defaults: what a real server sends at spawn.
    fn spawn_entries(&self) -> Vec<EntityDataEntry> {
        let mut entries = Vec::new();
        if self.flags() != 0 {
            entries.push(EntityDataEntry {
                index: FLAGS_INDEX,
                value: EntityDataValue::Byte(self.flags()),
            });
        }
        if self.living_flags() != 0 {
            entries.push(EntityDataEntry {
                index: LIVING_FLAGS_INDEX,
                value: EntityDataValue::Byte(self.living_flags()),
            });
        }
        entries.push(self.health_entry());
        self.farm_entries(&mut entries);
        if self.mob_flags() != 0 {
            entries.push(EntityDataEntry {
                index: MOB_FLAGS_INDEX,
                value: EntityDataValue::Byte(self.mob_flags()),
            });
        }
        if self.climbing() != 0 {
            entries.push(EntityDataEntry {
                index: SPIDER_FLAGS_INDEX,
                value: EntityDataValue::Byte(self.climbing()),
            });
        }
        if self.kind == MobKind::Creeper && self.swelling {
            entries.push(EntityDataEntry {
                index: CREEPER_SWELL_INDEX,
                value: EntityDataValue::Int(1),
            });
        }
        entries
    }

    fn data_payload(&self, entries: Vec<EntityDataEntry>) -> Option<Vec<u8>> {
        (SetEntityData {
            entity_id: self.id,
            entries,
        })
        .encode()
        .ok()
    }

    /// The packets that show this mob to a client that has not seen it.
    pub fn spawn_payloads(&self) -> Vec<Vec<u8>> {
        let spawn = (SpawnEntity {
            entity_id: self.id,
            uuid: self.uuid(),
            kind: self.kind.kind_id(),
            position: self.position,
            velocity: LpVec3([0.0; 3]),
            pitch: angle_byte(self.pitch),
            yaw: angle_byte(self.yaw),
            head_yaw: angle_byte(self.head_yaw),
            data: 0,
        })
        .encode()
        .ok();
        spawn
            .into_iter()
            .chain(self.data_payload(self.spawn_entries()))
            .chain(self.equipment_payload())
            .collect()
    }

    /// Position, rotation and head packets for what changed since the last sync.
    fn sync_payloads(&mut self) -> Vec<Vec<u8>> {
        let before = quantized(self.sent_position);
        let after = quantized(self.position);
        let yaw = angle_byte(self.yaw);
        let pitch = angle_byte(self.pitch);
        let head = angle_byte(self.head_yaw);
        let moved = before != after;
        let rotated = yaw != self.sent_yaw || pitch != self.sent_pitch;
        let mut payloads = Vec::new();
        // The real server sends the velocity first whenever it changed since the last one it sent
        // (traces/1.21.11-mobs-ai: on about two thirds of the move ticks of a walking mob).
        let change: f64 = self
            .velocity
            .iter()
            .zip(self.sent_velocity)
            .map(|(a, b)| (a - b) * (a - b))
            .sum();
        if change > 1.0e-7 {
            self.sent_velocity = self.velocity;
            payloads.extend(self.motion_payload());
        }
        let overflow = moved
            && after
                .iter()
                .zip(before)
                .any(|(a, b)| (a - b).abs() > MAX_QUANTIZED_DELTA);
        if overflow {
            payloads.extend(
                (TeleportEntity {
                    entity_id: self.id,
                    position: self.position,
                    motion: self.velocity,
                    yaw: self.yaw,
                    pitch: self.pitch,
                    relative: 0,
                    on_ground: self.on_ground,
                })
                .encode()
                .ok(),
            );
        } else {
            let delta: Vec<i16> = after
                .iter()
                .zip(before)
                .map(|(a, b)| (a - b) as i16)
                .collect();
            let packet = match (moved, rotated) {
                (true, true) => (MoveEntityPosRot {
                    entity_id: self.id,
                    dx: delta[0],
                    dy: delta[1],
                    dz: delta[2],
                    yaw,
                    pitch,
                    on_ground: self.on_ground,
                })
                .encode()
                .ok(),
                (true, false) => (MoveEntityPos {
                    entity_id: self.id,
                    dx: delta[0],
                    dy: delta[1],
                    dz: delta[2],
                    on_ground: self.on_ground,
                })
                .encode()
                .ok(),
                (false, true) => (MoveEntityRot {
                    entity_id: self.id,
                    yaw,
                    pitch,
                    on_ground: self.on_ground,
                })
                .encode()
                .ok(),
                (false, false) => None,
            };
            payloads.extend(packet);
        }
        if head != self.sent_head {
            payloads.extend(
                (RotateHead {
                    entity_id: self.id,
                    head_yaw: head,
                })
                .encode()
                .ok(),
            );
        }
        if moved {
            self.sent_position = self.position;
        }
        self.sent_yaw = yaw;
        self.sent_pitch = pitch;
        self.sent_head = head;
        payloads
    }

    fn motion_payload(&self) -> Option<Vec<u8>> {
        (SetEntityMotion {
            entity_id: self.id,
            velocity: LpVec3(self.velocity),
        })
        .encode()
        .ok()
    }

    fn centre(&self) -> [f64; 3] {
        let (_, height) = self.size();
        [
            self.position[0],
            self.position[1] + height / 2.0,
            self.position[2],
        ]
    }
}

/// An experience orb on the ground that flies to a nearby player.
#[derive(Debug, Clone)]
struct Orb {
    id: i32,
    position: [f64; 3],
    velocity: [f64; 3],
    value: i32,
    age: u32,
    sent: [f64; 3],
}

const ORB_SIZE: (f64, f64) = (0.5, 0.5);
const ORB_LIFETIME: u32 = 6000;
const ORB_PULL_RANGE: f64 = 8.0;
const ORB_PICKUP_RANGE: f64 = 1.0;

impl Orb {
    fn uuid(&self) -> u128 {
        UUID_PREFIX | (1u128 << 40) | self.id as u128
    }

    fn spawn_payloads(&self) -> Vec<Vec<u8>> {
        let spawn = (SpawnEntity {
            entity_id: self.id,
            uuid: self.uuid(),
            kind: EXPERIENCE_ORB_KIND,
            position: self.position,
            velocity: LpVec3(self.velocity),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        })
        .encode()
        .ok();
        let data = (SetEntityData {
            entity_id: self.id,
            entries: vec![EntityDataEntry {
                index: ORB_VALUE_INDEX,
                value: EntityDataValue::Int(self.value),
            }],
        })
        .encode()
        .ok();
        spawn.into_iter().chain(data).collect()
    }
}

/// An arrow in flight.
#[derive(Debug, Clone)]
struct Arrow {
    id: i32,
    owner: i32,
    position: [f64; 3],
    velocity: [f64; 3],
    /// Damage per block of speed.
    power: f64,
    age: u32,
    sent: [f64; 3],
}

const ARROW_NOISE: f64 = 0.017_227_5;
const ARROW_GRAVITY: f64 = 0.05;
const ARROW_DRAG: f64 = 0.99;
const ARROW_LIFETIME: u32 = 200;
const ARROW_SPEED: f64 = 1.6;

impl Arrow {
    fn uuid(&self) -> u128 {
        UUID_PREFIX | (2u128 << 40) | self.id as u128
    }

    fn spawn_payloads(&self) -> Vec<Vec<u8>> {
        (SpawnEntity {
            entity_id: self.id,
            uuid: self.uuid(),
            kind: ARROW_KIND,
            position: self.position,
            velocity: LpVec3(self.velocity),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: self.owner,
        })
        .encode()
        .ok()
        .into_iter()
        .collect()
    }
}

/// A hit on a player, for the server to apply.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerHit {
    pub entity_id: i32,
    pub amount: f32,
    /// The attacker's position, for the knockback direction.
    pub from: [f64; 3],
    pub attacker: Option<i32>,
    pub damage_type: i32,
    /// Knockback strength (0 for none).
    pub knockback: f64,
}

/// What a tick of the mobs asks the rest of the server to do.
#[derive(Debug, Default)]
pub struct MobOutput {
    pub broadcast: Vec<Vec<u8>>,
    pub hits: Vec<PlayerHit>,
    pub drops: Vec<ItemDrop>,
    pub blocks: Vec<([i32; 3], u32)>,
    /// (peer, experience points) taken by a player.
    pub experience: Vec<(u64, i32)>,
    /// Creeper blasts; the server sends each player the blast packet with their own knockback.
    pub blasts: Vec<Blast>,
}

/// One explosion, for the Explosion packet.
#[derive(Debug, Clone, Copy)]
pub struct Blast {
    pub center: [f64; 3],
    pub radius: f32,
    pub block_count: i32,
}

/// The attacking player, as far as the damage depends on them.
#[derive(Debug, Clone, Copy)]
pub struct Attacker {
    pub entity_id: i32,
    pub position: [f64; 3],
    pub yaw: f32,
    pub sprinting: bool,
    pub falling: bool,
    /// Ticks since the player's last attack.
    pub since_last_attack: u64,
}

/// Damage and attack speed of a held item, from the Wiki's Damage page; copper tools count as
/// stone ones.
pub fn weapon(item: Option<&str>) -> (f32, f32) {
    let Some(name) = item.map(|n| n.strip_prefix("minecraft:").unwrap_or(n)) else {
        return (1.0, 4.0);
    };
    let Some((tier, tool)) = name.rsplit_once('_') else {
        return (1.0, 4.0);
    };
    let tier = match tier {
        "wooden" => 0,
        "golden" => 1,
        "stone" | "copper" => 2,
        "iron" => 3,
        "diamond" => 4,
        "netherite" => 5,
        _ => return (1.0, 4.0),
    };
    match tool {
        "sword" => ([4.0, 4.0, 5.0, 6.0, 7.0, 8.0][tier], 1.6),
        "axe" => (
            [7.0, 7.0, 9.0, 9.0, 9.0, 10.0][tier],
            [0.8, 1.0, 0.8, 0.9, 1.0, 1.0][tier],
        ),
        "pickaxe" => ([2.0, 2.0, 3.0, 4.0, 5.0, 6.0][tier], 1.2),
        "shovel" => ([2.5, 2.5, 3.5, 4.5, 5.5, 6.5][tier], 1.0),
        "hoe" => (1.0, [1.0, 4.0, 2.0, 3.0, 4.0, 4.0][tier]),
        _ => (1.0, 4.0),
    }
}

/// The damage of one attack: base damage scaled by the charge of the cooldown, and a critical
/// hit (a falling, non-sprinting attack at a charge above 0.9) ×1.5.
pub fn attack_damage(
    base: f32,
    speed: f32,
    since_last_attack: u64,
    falling: bool,
    sprinting: bool,
) -> f32 {
    let period = 20.0 / speed;
    let charge = ((since_last_attack as f32 + 0.5) / period).clamp(0.0, 1.0);
    let mut damage = base * (0.2 + charge * charge * 0.8);
    if charge > 0.9 && falling && !sprinting {
        damage *= 1.5;
    }
    damage
}

pub struct World<'a> {
    pub world: &'a mut ServerWorld,
    pub blocks: &'a BlockRegistry,
    pub items: &'a ItemRegistry,
    pub physics: &'a BlockPhysicsTable,
}

#[derive(Debug, Default)]
pub struct Mobs {
    list: Vec<Mob>,
    orbs: Vec<Orb>,
    arrows: Vec<Arrow>,
    next_id: i32,
    ticks: u64,
    rng: Option<Rng>,
    populated: std::collections::HashSet<(i32, i32)>,
    pending_loot: Vec<PendingLoot>,
    spawn_time: i64,
    /// The `doMobSpawning` rule turned off.
    no_spawning: bool,
    difficulty: Difficulty,
}

#[derive(Debug, Clone)]
struct PendingLoot {
    name: String,
    count: i32,
    position: [f64; 3],
}

impl Mobs {
    pub fn new(seed: u64) -> Self {
        Self {
            rng: Some(Rng::new(seed)),
            ..Self::default()
        }
    }

    fn rng(&mut self) -> &mut Rng {
        self.rng.get_or_insert_with(|| Rng::new(1))
    }

    /// Turns natural spawning off or on (the `doMobSpawning` game rule).
    pub fn set_spawning(&mut self, on: bool) {
        self.no_spawning = !on;
    }

    pub fn difficulty(&self) -> Difficulty {
        self.difficulty
    }

    pub fn set_difficulty(&mut self, difficulty: Difficulty) {
        self.difficulty = difficulty;
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Mob> {
        self.list.iter()
    }

    pub fn get(&self, id: i32) -> Option<&Mob> {
        self.list.iter().find(|mob| mob.id == id)
    }

    pub fn orb_count(&self) -> usize {
        self.orbs.len()
    }

    pub fn arrow_count(&self) -> usize {
        self.arrows.len()
    }

    /// Marks chunks as already populated with their animals (they exist in the save).
    pub fn mark_populated(&mut self, chunks: impl IntoIterator<Item = (i32, i32)>) {
        self.populated.extend(chunks);
    }

    fn allocate(&mut self) -> i32 {
        let id = ID_BASE + self.next_id;
        self.next_id = (self.next_id + 1) & 0x0fff_ffff;
        id
    }

    /// Adds a mob and returns the packets that show it.
    pub fn spawn(&mut self, kind: MobKind, position: [f64; 3], yaw: f32) -> (i32, Vec<Vec<u8>>) {
        let payloads = self.spawn_with(kind, position, yaw, Husbandry::default(), false);
        (self.list.last().map_or(0, |mob| mob.id), payloads)
    }

    fn spawn_with(
        &mut self,
        kind: MobKind,
        position: [f64; 3],
        yaw: f32,
        farm: Husbandry,
        persistent: bool,
    ) -> Vec<Vec<u8>> {
        let id = self.allocate();
        let seed = (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ self.ticks;
        let mut mob = Mob::new(id, kind, position, yaw, seed);
        mob.farm = farm;
        mob.persistent = persistent;
        let payloads = mob.spawn_payloads();
        self.list.push(mob);
        payloads
    }

    /// Drops experience as one orb (a dead player's points) and returns its packets.
    pub fn spawn_orb(&mut self, position: [f64; 3], value: i32) -> Vec<Vec<u8>> {
        if value <= 0 || self.orbs.len() >= MAX_ORBS {
            return Vec::new();
        }
        let orb = Orb {
            id: self.allocate(),
            position,
            velocity: [0.0, 0.1, 0.0],
            value,
            age: 0,
            sent: position,
        };
        let payloads = orb.spawn_payloads();
        self.orbs.push(orb);
        payloads
    }

    /// The mobs that stay with the world (the ones dying or about to vanish are left out).
    pub fn to_saved(&self) -> SavedMobsV774 {
        let mut populated: Vec<[i32; 2]> = self.populated.iter().map(|&(x, z)| [x, z]).collect();
        populated.sort_unstable();
        SavedMobsV774 {
            mobs: self
                .list
                .iter()
                .filter(|mob| {
                    !mob.is_dead()
                        && !mob.discard
                        && mob.health.is_finite()
                        && mob.position.iter().all(|v| v.is_finite())
                })
                .map(|mob| SavedMobV774 {
                    kind: mob.kind.name().to_string(),
                    position: mob.position,
                    yaw: mob.yaw,
                    health: mob.health,
                    age: mob.age,
                    persistent: mob.persistent,
                    colour: mob.farm.colour,
                    sheared: mob.farm.sheared,
                    growth: mob.farm.growth,
                    breed_wait: mob.farm.breed_wait(),
                })
                .collect(),
            populated,
        }
    }

    /// Puts saved mobs back; unknown kinds are skipped.
    pub fn restore(&mut self, saved: &SavedMobsV774) {
        self.populated
            .extend(saved.populated.iter().map(|c| (c[0], c[1])));
        for entry in &saved.mobs {
            let Some(kind) = MobKind::from_name(&entry.kind) else {
                continue;
            };
            let (id, _) = self.spawn(kind, entry.position, entry.yaw);
            if let Some(mob) = self.list.iter_mut().find(|mob| mob.id == id) {
                mob.health = entry.health.clamp(0.5, kind.max_health());
                mob.age = entry.age;
                mob.persistent = entry.persistent;
                mob.farm.colour = entry.colour.min(15);
                mob.farm.sheared = entry.sheared;
                mob.farm.growth = entry.growth.clamp(0, 24_000);
                mob.farm.set_breed_wait(entry.breed_wait);
            }
        }
    }

    /// The packets that show everything to a player who just joined.
    pub fn announce(&self) -> Vec<Vec<u8>> {
        let mut payloads: Vec<Vec<u8>> = self.list.iter().flat_map(Mob::spawn_payloads).collect();
        payloads.extend(self.orbs.iter().flat_map(Orb::spawn_payloads));
        payloads.extend(self.arrows.iter().flat_map(Arrow::spawn_payloads));
        payloads
    }

    fn nearest_player(players: &[PlayerRef], position: [f64; 3]) -> Option<(&PlayerRef, f64)> {
        players
            .iter()
            .map(|player| {
                let dx = player.position[0] - position[0];
                let dz = player.position[2] - position[2];
                (player, (dx * dx + dz * dz).sqrt())
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Runs one tick.
    pub fn tick(
        &mut self,
        ctx: &mut World,
        players: &[PlayerRef],
        time_of_day: i64,
        out: &mut MobOutput,
    ) {
        self.ticks += 1;
        if players.is_empty() {
            return;
        }
        let first_hit = out.hits.len();
        let peaceful = self.difficulty == Difficulty::Peaceful;
        let reach = players
            .iter()
            .map(|p| f64::from(p.radius.max(2) + 1) * 16.0)
            .fold(0.0, f64::max);
        if !self.no_spawning {
            self.populate_chunks(ctx, players, out);
        }
        if !self.no_spawning && self.ticks.is_multiple_of(SPAWN_EVERY) {
            self.spawn_cycle(ctx, players, time_of_day, out);
        }
        let day_tick = time_of_day.rem_euclid(DAY_LENGTH);
        let sunny = !(12_542..23_460).contains(&day_tick);
        let mut dead_ids = Vec::new();
        let mut index = 0;
        while index < self.list.len() {
            let mut mob = std::mem::replace(
                &mut self.list[index],
                Mob::new(0, MobKind::Pig, [0.0; 3], 0.0, 1),
            );
            let near = Self::nearest_player(players, mob.position);
            // Animals never leave by distance; their chunks are not populated a second time.
            let far = mob.kind.hostile()
                && !mob.persistent
                && near.is_none_or(|(_, distance)| distance > DESPAWN_FAR);
            let near_distance = near.map_or(f64::MAX, |(_, d)| d);
            let mut remove = false;
            if (far || (peaceful && mob.kind.hostile())) && !mob.is_dead() {
                remove = true;
            } else if near_distance <= reach || mob.is_dead() {
                remove = self.step_mob(&mut mob, ctx, players, sunny, out);
            }
            if !remove && mob.kind.hostile() && !mob.persistent {
                if near_distance <= DESPAWN_NEAR {
                    mob.idle = 0;
                } else {
                    mob.idle = mob.idle.saturating_add(1);
                    // In bright light the counter runs three times as fast, checked once a second.
                    if (self.ticks + mob.id as u64).is_multiple_of(SPAWN_EVERY)
                        && Self::brightly_lit(ctx, mob.position, sunny)
                    {
                        mob.idle = mob.idle.saturating_add(2 * SPAWN_EVERY as u32);
                    }
                    remove = mob.idle > IDLE_BEFORE_DESPAWN && self.rng().unit() < DESPAWN_CHANCE;
                }
            }
            if remove {
                dead_ids.push(mob.id);
                self.list.swap_remove(index);
                // `swap_remove` moved the last element into `index`; it is visited next.
                continue;
            }
            if (self.ticks + mob.id as u64).is_multiple_of(SYNC_INTERVAL) {
                out.broadcast.extend(mob.sync_payloads());
            }
            self.list[index] = mob;
            index += 1;
        }
        if !dead_ids.is_empty()
            && let Ok(payload) = (RemoveEntities {
                entity_ids: dead_ids,
            })
            .encode()
        {
            out.broadcast.push(payload);
        }
        self.breed(out);
        self.tick_arrows(ctx, players, out);
        self.tick_orbs(ctx, players, out);
        self.flush_loot(ctx.items, out);
        for hit in &mut out.hits[first_hit..] {
            hit.amount = self.difficulty.scale(hit.amount);
        }
    }

    /// One tick of one mob. Returns true when the mob is gone.
    fn step_mob(
        &mut self,
        mob: &mut Mob,
        ctx: &mut World,
        players: &[PlayerRef],
        sunny: bool,
        out: &mut MobOutput,
    ) -> bool {
        mob.age += 1;
        mob.hurt_time = mob.hurt_time.saturating_sub(1);
        if mob.is_dead() {
            mob.death_time += 1;
            Self::physics(mob, ctx, Intent::default());
            if mob.death_time >= DEATH_TICKS {
                if let Ok(payload) = (EntityEvent {
                    entity_id: mob.id,
                    status: EVENT_POOF,
                })
                .encode()
                {
                    out.broadcast.push(payload);
                }
                return true;
            }
            return false;
        }
        // Falling out of the world.
        if mob.position[1] < f64::from(ctx.world.dimension().min_y) - VOID_DEPTH {
            return true;
        }
        // Burning in the sun.
        let (_, height) = mob.size();
        let x = mob.position[0].floor() as i32;
        let z = mob.position[2].floor() as i32;
        let head_y = (mob.position[1] + height).floor() as i32;
        let in_water = water_at(ctx.world, ctx.blocks, x, mob.position[1].floor() as i32, z);
        if mob.kind.burns() && sunny && !in_water && Self::sky_exposed(ctx, x, head_y, z) {
            mob.burning = mob.burning.max(160);
        }
        if in_water {
            mob.burning = 0;
        }
        if mob.burning > 0 {
            mob.burning -= 1;
            if mob.age.is_multiple_of(20) {
                self.damage_mob(mob, 1.0, DAMAGE_ON_FIRE, None, None, out);
                if mob.is_dead() {
                    return false;
                }
            }
        }
        if mob.kind == MobKind::Skeleton && mob.bow.item == 0 {
            mob.bow.item = ctx.items.index("minecraft:bow").map_or(0, i32::from);
            out.broadcast.extend(mob.equipment_payload());
        }
        let mut intent = self.think(mob, ctx, players, sunny, out);
        if let Some(name) = mob.farm_tick(ctx, out) {
            self.pending_loot.push(PendingLoot {
                name: name.to_string(),
                count: 1,
                position: mob.position,
            });
        }
        if mob.is_eating() && !mob.is_panicking() {
            intent.walk_to = None;
            intent.hold = true;
        } else {
            self.farm_intent(mob, ctx, players, &mut intent);
        }
        Self::steer(mob, ctx, &mut intent);
        let changed = mob.changed_entries();
        if !changed.is_empty() {
            out.broadcast.extend(mob.data_payload(changed));
        }
        if mob.is_dead() {
            return false;
        }
        let before = mob.position;
        let pushing = intent.walk_to.is_some();
        Self::physics(mob, ctx, intent);
        if mob.kind == MobKind::Zombie
            && self.difficulty == Difficulty::Hard
            && mob.id.rem_euclid(10) == 0
        {
            Self::break_door(mob, ctx, pushing, out);
        } else {
            mob.door_ticks = 0;
        }
        if mob.on_ground {
            mob.step_distance += (mob.position[0] - before[0]).hypot(mob.position[2] - before[2]);
            if mob.step_distance >= STRIDE {
                mob.step_distance -= STRIDE;
                mob.play(SoundEvent::Step, out);
            }
        } else {
            mob.step_distance = 0.0;
        }
        if (mob.rng.unit() * 1000.0) as i32 <= mob.ambient_time {
            mob.ambient_time = AMBIENT_QUIET;
            mob.play(SoundEvent::Ambient, out);
        }
        mob.ambient_time += 1;
        if mob.landed_fall > 0.0 {
            let amount = (mob.landed_fall - 3.0).ceil() as f32;
            mob.landed_fall = 0.0;
            self.damage_mob(mob, amount, DAMAGE_FALL, None, None, out);
            if mob.is_dead() {
                return false;
            }
        }
        self.tick_creeper(mob, ctx, players, out);
        mob.discard
    }

    fn sky_exposed(ctx: &mut World, x: i32, y: i32, z: i32) -> bool {
        let top = ctx.world.dimension().min_y + ctx.world.dimension().height as i32;
        let mut cell = y + 1;
        while cell < top {
            match ctx.world.block(x, cell, z) {
                Some(state)
                    if state != AIR
                        && ctx.blocks.render_class(state) != BlockRenderClass::Cutout
                        && !is_water(ctx.blocks, state)
                        && is_solid(ctx.blocks, state) =>
                {
                    return false;
                }
                _ => {}
            }
            cell += 1;
        }
        true
    }

    /// A zombie on Hard that keeps walking into a wooden door breaks it after a while (iron doors
    /// hold; the Wiki lists wooden and copper doors). Both halves go. The Wiki names no drop for
    /// a door a zombie breaks, so nothing drops (Minecraft Wiki, Zombie, "Breaking doors").
    fn break_door(mob: &mut Mob, ctx: &mut World, pushing: bool, out: &mut MobOutput) {
        if !pushing || !mob.blocked {
            mob.door_ticks = 0;
            return;
        }
        let radians = f64::from(mob.yaw).to_radians();
        let x = (mob.position[0] - radians.sin() * 0.6).floor() as i32;
        let z = (mob.position[2] + radians.cos() * 0.6).floor() as i32;
        let y = mob.position[1].floor() as i32;
        let is_wooden_door = |ctx: &mut World, y: i32| {
            ctx.world.block(x, y, z).is_some_and(|state| {
                state != AIR
                    && ctx
                        .blocks
                        .short_name(state)
                        .is_some_and(|name| name.ends_with("_door") && name != "iron_door")
            })
        };
        let Some(base) = [y, y + 1].into_iter().find(|&at| is_wooden_door(ctx, at)) else {
            mob.door_ticks = 0;
            return;
        };
        mob.door_ticks += 1;
        if mob.door_ticks < DOOR_BREAK_TICKS {
            return;
        }
        mob.door_ticks = 0;
        for at in [base - 1, base, base + 1] {
            if is_wooden_door(ctx, at) {
                out.blocks.push(([x, at, z], AIR));
            }
        }
    }

    /// Replaces a straight walk by the waypoints of a path once the mob is stuck against something.
    fn steer(mob: &mut Mob, ctx: &mut World, intent: &mut Intent) {
        mob.path_cooldown = mob.path_cooldown.saturating_sub(1);
        let Some((target, fraction)) = intent.walk_to else {
            mob.path.clear();
            mob.stuck = 0;
            return;
        };
        mob.stuck = if mob.blocked { mob.stuck + 1 } else { 0 };
        let moved_goal = (target[0] - mob.path_goal[0]).hypot(target[1] - mob.path_goal[1]);
        if moved_goal > PATH_GOAL_DRIFT {
            mob.path.clear();
        }
        if mob.kind != MobKind::Spider
            && mob.path.is_empty()
            && mob.stuck >= STUCK_TICKS
            && mob.path_cooldown == 0
        {
            let mut shapes = Shapes {
                world: ctx.world,
                blocks: ctx.blocks,
                table: ctx.physics,
            };
            mob.path = path::find(&mut shapes, mob.position, target);
            mob.path_goal = target;
            mob.path_cooldown = PATH_COOLDOWN;
        }
        while let Some(next) = mob.path.first() {
            let close = (next[0] - mob.position[0]).hypot(next[1] - mob.position[2]);
            if close < WAYPOINT_REACHED {
                mob.path.remove(0);
            } else {
                intent.walk_to = Some((*next, fraction));
                break;
            }
        }
    }

    /// Moves the mob one tick in the order the real game uses: the jump and the walking push
    /// first, then the move, then gravity and friction on the speed it keeps.
    fn physics(mob: &mut Mob, ctx: &mut World, intent: Intent) {
        let size = mob.size();
        let [x, y, z] = mob.position;
        let (fx, fz) = (x.floor() as i32, z.floor() as i32);
        let in_water = water_at(ctx.world, ctx.blocks, fx, y.floor() as i32, fz)
            || water_at(ctx.world, ctx.blocks, fx, (y + 0.4).floor() as i32, fz);
        let below = ctx
            .world
            .block(fx, (y - 0.001).floor() as i32, fz)
            .unwrap_or(AIR);
        let slip = slipperiness(ctx.blocks, below);
        let friction = if mob.on_ground {
            slip * FRICTION_AIR
        } else {
            FRICTION_AIR
        };
        let dead = mob.is_dead();
        let walking = intent.walk_to.is_some() && !dead;
        if let Some((target, fraction)) = intent.walk_to
            && !dead
        {
            let dx = target[0] - x;
            let dz = target[1] - z;
            if (dx * dx + dz * dz).sqrt() > 1.0e-3 {
                mob.yaw = approach(mob.yaw, yaw_to(dx, dz), 90.0);
                // A mob's speed is both its movement input and the speed that scales it, and the
                // input is cut by 0.98: an acceleration of 0.98 * speed^2 on plain ground
                // (the 0.216 / slip^3 factor is 1 there), which makes a zombie walk about 2.3
                // blocks a second and a cow 1.7.
                let input = mob.speed() * fraction * 0.98;
                let accel = if in_water || !mob.on_ground {
                    0.02 * input
                } else {
                    input * input / 0.98 * (0.216_000_02 / (slip * slip * slip))
                };
                let radians = f64::from(mob.yaw).to_radians();
                mob.velocity[0] += -radians.sin() * accel;
                mob.velocity[2] += radians.cos() * accel;
            }
        } else if let Some([forward, left]) = intent.strafe
            && !dead
        {
            let speed = mob.speed() * STRAFE_SPEED * 0.98;
            let accel = if in_water || !mob.on_ground {
                0.02 * 0.98
            } else {
                speed * (0.216_000_02 / (slip * slip * slip))
            };
            let radians = f64::from(mob.yaw).to_radians();
            let (sin, cos) = radians.sin_cos();
            mob.velocity[0] += (-sin * forward + cos * left) * accel;
            mob.velocity[2] += (cos * forward + sin * left) * accel;
        } else if intent.hold {
            mob.velocity[0] *= 0.5;
            mob.velocity[2] *= 0.5;
        }
        // The jump: onto a ledge the mob walked into, and up out of water.
        if walking && mob.on_ground && mob.blocked && mob.kind != MobKind::Spider {
            mob.velocity[1] = JUMP_POWER;
            mob.on_ground = false;
        }
        // Ladders and vines: the same rules as the player's (clamped sideways and falling speed,
        // pushing into the wall climbs), so a mob walking at a ladder goes up it.
        let on_climbable = !in_water
            && (mob.climbing() != 0
                || ctx
                    .world
                    .block(fx, y.floor() as i32, fz)
                    .is_some_and(|state| {
                        state != AIR && ctx.physics.get(ctx.blocks, state).kind.is_climbable()
                    }));
        if on_climbable {
            mob.fall_distance = 0.0;
            mob.velocity[0] = mob.velocity[0].clamp(-CLIMB_SPEED, CLIMB_SPEED);
            mob.velocity[2] = mob.velocity[2].clamp(-CLIMB_SPEED, CLIMB_SPEED);
            mob.velocity[1] = mob.velocity[1].max(-CLIMB_SPEED);
            if mob.blocked && walking {
                mob.velocity[1] = CLIMB_UP;
            }
        }
        if in_water && mob.rng.unit() < 0.8 {
            mob.velocity[1] += WATER_SWIM_UP;
        }
        let before_y = mob.position[1];
        let delta = mob.velocity;
        let moved = walk(
            ctx.world,
            ctx.blocks,
            ctx.physics,
            mob.position,
            size,
            delta,
            mob.on_ground,
        );
        mob.position = moved.position;
        let landed = moved.hit[1] && delta[1] < 0.0;
        mob.on_ground = landed;
        mob.blocked = moved.hit[0] || moved.hit[2];
        if moved.hit[1] {
            if landed {
                Self::land(mob);
            }
            mob.velocity[1] = 0.0;
        }
        if mob.position[1] < before_y {
            mob.fall_distance += before_y - mob.position[1];
        }
        if in_water {
            mob.fall_distance = 0.0;
        }
        if moved.hit[0] {
            mob.velocity[0] = 0.0;
        }
        if moved.hit[2] {
            mob.velocity[2] = 0.0;
        }
        // Gravity and friction on what is left.
        if in_water {
            mob.velocity[0] *= WATER_DRAG;
            mob.velocity[2] *= WATER_DRAG;
            mob.velocity[1] = mob.velocity[1] * WATER_DRAG - WATER_GRAVITY;
        } else {
            mob.velocity[0] *= friction;
            mob.velocity[2] *= friction;
            mob.velocity[1] = (mob.velocity[1] - GRAVITY) * AIR_DRAG;
            if mob.kind == MobKind::Chicken && mob.velocity[1] < 0.0 && !mob.on_ground {
                mob.velocity[1] *= 0.6;
            }
        }
        Self::look(mob, intent);
    }

    fn land(mob: &mut Mob) {
        if mob.fall_distance > 3.0 && mob.kind != MobKind::Chicken {
            mob.landed_fall = mob.fall_distance;
        }
        mob.fall_distance = 0.0;
    }

    /// Turns the head toward what the mob looks at; the body follows when walking.
    fn look(mob: &mut Mob, intent: Intent) {
        if let Some(target) = intent.look_at {
            let eye = [
                mob.position[0],
                mob.position[1] + mob.eye_height(),
                mob.position[2],
            ];
            let dx = target[0] - eye[0];
            let dy = target[1] - eye[1];
            let dz = target[2] - eye[2];
            let flat = (dx * dx + dz * dz).sqrt();
            if flat > 1.0e-3 || dy.abs() > 1.0e-3 {
                let want = yaw_to(dx, dz);
                let turn = if intent.turn > 0.0 { intent.turn } else { 10.0 };
                mob.head_yaw = approach(mob.head_yaw, want, turn);
                let pitch = -(dy.atan2(flat).to_degrees()) as f32;
                mob.pitch = approach(mob.pitch, pitch, 40.0).clamp(-90.0, 90.0);
            }
        } else {
            mob.head_yaw = approach(mob.head_yaw, mob.yaw, 10.0);
            mob.pitch = approach(mob.pitch, 0.0, 10.0);
        }
        // The head may not turn more than 75 degrees from the body.
        let off = wrap_degrees(mob.head_yaw - mob.yaw);
        if off.abs() > 75.0 {
            mob.yaw = mob.head_yaw - off.signum() * 75.0;
        }
    }

    /// Decides what the mob does: hostile mobs hunt, the others wander and glance at players.
    fn think(
        &mut self,
        mob: &mut Mob,
        ctx: &mut World,
        players: &[PlayerRef],
        sunny: bool,
        out: &mut MobOutput,
    ) -> Intent {
        let mut intent = Intent::default();
        mob.attack_cooldown = mob.attack_cooldown.saturating_sub(1);
        let aggressive = match mob.kind {
            MobKind::Zombie | MobKind::Skeleton | MobKind::Creeper => true,
            // Spiders hunt in the dark and fight back when hit.
            MobKind::Spider => self.spider_hunts(mob, ctx, sunny),
            _ => false,
        };
        let prey = players
            .iter()
            .filter(|player| player.targetable)
            .map(|player| {
                let dx = player.position[0] - mob.position[0];
                let dy = player.position[1] - mob.position[1];
                let dz = player.position[2] - mob.position[2];
                (player, (dx * dx + dz * dz).sqrt(), dy)
            })
            .filter(|(_, distance, dy)| *distance <= mob.kind.follow_range() && dy.abs() <= 16.0)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        // A fresh zombie or creeper takes about 20 ticks to notice anyone: they set off 22 to 24
        // ticks after their spawn packet (traces/1.21.11-mobs-ai).
        if let Some((player, ..)) = prey
            && mob.target.is_some()
            && mob.age.is_multiple_of(2)
        {
            mob.unseen = if Self::sees(mob, ctx, player.position) {
                0
            } else {
                mob.unseen + 2
            };
            let memory = if mob.grudge { GRUDGE_MEMORY } else { MEMORY };
            if mob.unseen > memory {
                mob.forget();
            }
        }
        let delay = if mob.kind == MobKind::Skeleton {
            BOW_TARGET_DELAY
        } else {
            TARGET_DELAY
        };
        let prey = prey.filter(|(player, ..)| {
            mob.target.is_some() || mob.age >= delay && Self::sees(mob, ctx, player.position)
        });
        if aggressive && let Some((player, _, dy)) = prey {
            mob.target = Some(player.entity_id);
            let aim = [
                player.position[0],
                player.position[1] + 1.62,
                player.position[2],
            ];
            intent.look_at = Some(aim);
            match mob.kind {
                MobKind::Skeleton => {
                    self.bow_goal(mob, ctx, player, &mut intent, out);
                }
                MobKind::Creeper => {
                    if mob.swelling {
                        intent.hold = true;
                        mob.chase_ticks = 0;
                        mob.aggressive = false;
                    } else {
                        intent.walk_to = Some(([player.position[0], player.position[2]], 1.0));
                        mob.chase_ticks += 1;
                        mob.aggressive = mob.chase_ticks > ARMS_DELAY;
                    }
                }
                _ => {
                    intent.walk_to = Some(([player.position[0], player.position[2]], 1.0));
                    let (width, height) = mob.kind.size();
                    let reach = width / 2.0 + MELEE_REACH + PLAYER_WIDTH / 2.0;
                    // The real zombie stops about 1.3 blocks from the player (recording
                    // `1.21.11-mobs-ai3`: 1.26 and 1.31 at the stops) and its walk dies down.
                    let flat = (player.position[0] - mob.position[0])
                        .hypot(player.position[2] - mob.position[2]);
                    if flat <= MELEE_STOP_DISTANCE {
                        intent.walk_to = None;
                        intent.hold = true;
                        mob.chase_ticks = 0;
                    } else {
                        mob.chase_ticks += 1;
                        if mob.chase_ticks > ARMS_DELAY && mob.kind == MobKind::Zombie {
                            mob.aggressive = true;
                        }
                    }
                    if mob.kind == MobKind::Spider
                        && mob.on_ground
                        && (LEAP_NEAR..=LEAP_FAR).contains(&flat)
                        && mob.rng.unit() < LEAP_CHANCE
                    {
                        let toward = [
                            (player.position[0] - mob.position[0]) / flat,
                            (player.position[2] - mob.position[2]) / flat,
                        ];
                        mob.velocity[0] = toward[0] * 0.4 + mob.velocity[0] * 0.2;
                        mob.velocity[1] = 0.4;
                        mob.velocity[2] = toward[1] * 0.4 + mob.velocity[2] * 0.2;
                        mob.on_ground = false;
                        out.broadcast.extend(mob.motion_payload());
                    }
                    if (player.position[0] - mob.position[0]).abs() < reach
                        && (player.position[2] - mob.position[2]).abs() < reach
                        && dy < height
                        && dy > -PLAYER_HEIGHT
                        && mob.attack_cooldown == 0
                        && Self::sees(mob, ctx, player.position)
                    {
                        mob.attack_cooldown = MELEE_COOLDOWN;
                        mob.chase_ticks = 0;
                        mob.aggressive = false;
                        out.broadcast.extend(
                            (Animate {
                                entity_id: mob.id,
                                animation: 0,
                            })
                            .encode()
                            .ok(),
                        );
                        out.hits.push(PlayerHit {
                            entity_id: player.entity_id,
                            amount: mob.kind.melee_damage(),
                            from: mob.position,
                            attacker: Some(mob.id),
                            damage_type: DAMAGE_MOB_ATTACK,
                            knockback: 0.4,
                        });
                    }
                }
            }
            mob.goal = Goal::Idle { ticks: 20 };
            return intent;
        }
        mob.forget();
        mob.aggressive = false;
        mob.chase_ticks = 0;
        mob.bow.drawing = None;
        mob.bow.seen = 0;
        mob.bow.strafing = -1;
        // Glance at a nearby player now and then.
        if mob.look_ticks > 0 {
            mob.look_ticks -= 1;
            intent.look_at = mob.look_target;
        } else if !mob.kind.hostile()
            && mob.rng.unit() < 0.02
            && let Some((player, distance)) = Self::nearest_player(players, mob.position)
            && distance < 6.0
        {
            mob.look_ticks = 40 + (mob.rng.unit() * 40.0) as u32;
            mob.look_target = Some([
                player.position[0],
                player.position[1] + 1.62,
                player.position[2],
            ]);
        } else if mob.rng.unit() < 0.02 {
            let angle = mob.rng.unit() * std::f64::consts::TAU;
            mob.look_ticks = 20 + (mob.rng.unit() * 20.0) as u32;
            mob.look_target = Some([
                mob.position[0] + angle.cos() * 5.0,
                mob.position[1] + mob.eye_height(),
                mob.position[2] + angle.sin() * 5.0,
            ]);
        }
        // Wander.
        match mob.goal {
            Goal::Idle { ticks } => {
                if ticks > 0 {
                    mob.goal = Goal::Idle { ticks: ticks - 1 };
                } else if mob.rng.unit() < 1.0 / 120.0 {
                    let angle = mob.rng.unit() * std::f64::consts::TAU;
                    let radius = 3.0 + mob.rng.unit() * 7.0;
                    let target = [
                        mob.position[0] + angle.cos() * radius,
                        mob.position[2] + angle.sin() * radius,
                    ];
                    if self.safe_ground(mob, ctx, target) {
                        mob.goal = Goal::Wander {
                            target,
                            ticks: 200,
                            speed: 1.0,
                        };
                    }
                }
            }
            Goal::Wander {
                target,
                ticks,
                speed,
            } => {
                let dx = target[0] - mob.position[0];
                let dz = target[1] - mob.position[2];
                if ticks == 0 || dx * dx + dz * dz < 1.0 {
                    mob.goal = Goal::Idle { ticks: 0 };
                } else {
                    mob.goal = Goal::Wander {
                        target,
                        ticks: ticks - 1,
                        speed,
                    };
                    intent.walk_to = Some((target, speed));
                }
            }
        }
        intent
    }

    /// A spider starts on a player only in the dark, and in the light may lose interest; one
    /// that was hit fights on anywhere.
    fn spider_hunts(&mut self, mob: &mut Mob, ctx: &mut World, sunny: bool) -> bool {
        if mob.age % SPIDER_LOOK_EVERY == 1 {
            let [x, y, z] = mob.position.map(|v| v.floor() as i32);
            mob.bright =
                sunny && Self::sky_exposed(ctx, x, y, z) || Self::lit(ctx, x, y, z, SPIDER_BRIGHT);
        }
        if mob.provoked || !mob.bright {
            return true;
        }
        mob.target.is_some() && mob.rng.unit() >= SPIDER_GIVE_UP
    }

    /// Whether a straight line from the mob's eyes to a player's eyes clears every block shape.
    fn sees(mob: &Mob, ctx: &mut World, player: [f64; 3]) -> bool {
        let from = [
            mob.position[0],
            mob.position[1] + mob.eye_height(),
            mob.position[2],
        ];
        let to = [player[0], player[1] + PLAYER_EYE, player[2]];
        clear_line(ctx.world, ctx.blocks, ctx.physics, from, to)
    }

    /// The bow goal: walk up, circle while it can see, draw for a second, shoot, wait.
    fn bow_goal(
        &mut self,
        mob: &mut Mob,
        ctx: &mut World,
        player: &PlayerRef,
        intent: &mut Intent,
        out: &mut MobOutput,
    ) {
        let visible = Self::sees(mob, ctx, player.position);
        if visible != (mob.bow.seen > 0) {
            mob.bow.seen = 0;
        }
        mob.bow.seen += if visible { 1 } else { -1 };
        mob.aggressive = true;
        intent.turn = 30.0;
        let dx = player.position[0] - mob.position[0];
        let dy = player.position[1] - mob.position[1];
        let dz = player.position[2] - mob.position[2];
        let squared = dx * dx + dy * dy + dz * dz;
        let range = SKELETON_RANGE * SKELETON_RANGE;
        if squared > range || mob.bow.seen < BOW_DRAW as i32 {
            intent.walk_to = Some(([player.position[0], player.position[2]], 1.0));
            mob.bow.strafing = -1;
        } else {
            mob.bow.strafing += 1;
            if mob.bow.strafing >= 20 {
                if mob.rng.unit() < 0.3 {
                    mob.bow.left = !mob.bow.left;
                }
                if mob.rng.unit() < 0.3 {
                    mob.bow.back = !mob.bow.back;
                }
                mob.bow.strafing = 0;
            }
            if squared > range * 0.75 {
                mob.bow.back = false;
            } else if squared < range * 0.25 {
                mob.bow.back = true;
            }
            let mut forward = if mob.bow.back { -1.0 } else { 1.0 } * STRAFE_INPUT;
            let mut left = if mob.bow.left { 1.0 } else { -1.0 } * STRAFE_INPUT;
            mob.yaw = approach(mob.yaw, yaw_to(dx, dz), 30.0);
            let (sin, cos) = f64::from(mob.yaw).to_radians().sin_cos();
            let ahead = [
                mob.position[0] + (-sin * forward + cos * left) * 2.0,
                mob.position[2] + (cos * forward + sin * left) * 2.0,
            ];
            if !self.safe_ground(mob, ctx, ahead) {
                (forward, left) = (STRAFE_INPUT, 0.0);
            }
            intent.strafe = Some([forward, left]);
        }
        if let Some(drawn) = mob.bow.drawing {
            if !visible && mob.bow.seen < -BOW_MEMORY {
                mob.bow.drawing = None;
            } else if visible && drawn + 1 >= BOW_DRAW {
                mob.bow.drawing = None;
                mob.bow.wait = if self.difficulty == Difficulty::Hard {
                    BOW_WAIT_HARD
                } else {
                    BOW_WAIT
                };
                // Arrows go at a third of the player's height.
                let chest = [
                    player.position[0],
                    player.position[1] + PLAYER_HEIGHT / 3.0,
                    player.position[2],
                ];
                self.shoot(mob, chest, out);
            } else {
                mob.bow.drawing = Some(drawn + 1);
            }
        } else {
            mob.bow.wait -= 1;
            if mob.bow.wait <= 0 && mob.bow.seen >= -BOW_MEMORY {
                mob.bow.drawing = Some(0);
            }
        }
    }

    /// Whether the mob may walk toward `target`: no water or lava-like drop at the end.
    fn safe_ground(&mut self, mob: &Mob, ctx: &mut World, target: [f64; 2]) -> bool {
        let x = target[0].floor() as i32;
        let z = target[1].floor() as i32;
        let mut y = mob.position[1].floor() as i32;
        for _ in 0..8 {
            if solid_at(ctx.world, ctx.blocks, x, y - 1, z) {
                return !water_at(ctx.world, ctx.blocks, x, y, z);
            }
            y -= 1;
        }
        false
    }

    fn shoot(&mut self, mob: &Mob, aim: [f64; 3], out: &mut MobOutput) {
        if self.arrows.len() >= MAX_ARROWS {
            return;
        }
        let from = [
            mob.position[0],
            mob.position[1] + mob.eye_height() - 0.1,
            mob.position[2],
        ];
        let mut direction = [aim[0] - from[0], aim[1] - from[1], aim[2] - from[2]];
        let flat = (direction[0].powi(2) + direction[2].powi(2)).sqrt();
        // Aim a little above the target to make up for the drop.
        direction[1] += flat * 0.2;
        let length = (direction[0].powi(2) + direction[1].powi(2) + direction[2].powi(2)).sqrt();
        if length < 1.0e-6 {
            return;
        }
        let level = f64::from(self.difficulty.index());
        let noise = ARROW_NOISE * (14.0 - 4.0 * level);
        let rng = self.rng();
        let jitter = [
            rng.triangle(noise),
            rng.triangle(noise),
            rng.triangle(noise),
        ];
        let velocity =
            std::array::from_fn(|axis| (direction[axis] / length + jitter[axis]) * ARROW_SPEED);
        let power = 2.0 + 0.11 * level + rng.triangle(0.574);
        let id = self.allocate();
        let arrow = Arrow {
            id,
            owner: mob.id,
            position: from,
            velocity,
            power,
            age: 0,
            sent: from,
        };
        out.broadcast.extend(arrow.spawn_payloads());
        let pitch = 1.0 / (self.rng().unit() as f32 * 0.4 + 0.8);
        let seed = (self.rng().unit() * 9.0e15) as i64;
        out.broadcast.extend(sound_payload(
            snd::SKELETON_SHOOT,
            SOURCE_HOSTILE,
            mob.position,
            1.0,
            pitch,
            seed,
        ));
        self.arrows.push(arrow);
    }

    fn tick_arrows(&mut self, ctx: &mut World, players: &[PlayerRef], out: &mut MobOutput) {
        let mut gone = Vec::new();
        for arrow in &mut self.arrows {
            arrow.age += 1;
            let next = [
                arrow.position[0] + arrow.velocity[0],
                arrow.position[1] + arrow.velocity[1],
                arrow.position[2] + arrow.velocity[2],
            ];
            let mut hit = false;
            let mut hit_block = false;
            // Look along the flight in short steps so a fast arrow cannot skip a thin target.
            'flight: for step in 1..=4 {
                let t = f64::from(step) / 4.0;
                let at = [
                    arrow.position[0] + arrow.velocity[0] * t,
                    arrow.position[1] + arrow.velocity[1] * t,
                    arrow.position[2] + arrow.velocity[2] * t,
                ];
                if solid_at(
                    ctx.world,
                    ctx.blocks,
                    at[0].floor() as i32,
                    at[1].floor() as i32,
                    at[2].floor() as i32,
                ) {
                    hit = true;
                    hit_block = true;
                    break 'flight;
                }
                for player in players.iter().filter(|p| p.targetable) {
                    let half = PLAYER_WIDTH / 2.0 + 0.1;
                    if (at[0] - player.position[0]).abs() <= half
                        && (at[2] - player.position[2]).abs() <= half
                        && at[1] >= player.position[1] - 0.1
                        && at[1] <= player.position[1] + PLAYER_HEIGHT + 0.1
                    {
                        let speed = (arrow.velocity[0].powi(2)
                            + arrow.velocity[1].powi(2)
                            + arrow.velocity[2].powi(2))
                        .sqrt();
                        out.hits.push(PlayerHit {
                            entity_id: player.entity_id,
                            amount: (speed * arrow.power).ceil() as f32,
                            from: arrow.position,
                            attacker: Some(arrow.owner),
                            damage_type: DAMAGE_MOB_PROJECTILE,
                            knockback: 0.0,
                        });
                        hit = true;
                        break 'flight;
                    }
                }
            }
            if hit || arrow.age >= ARROW_LIFETIME {
                if hit_block {
                    out.broadcast.extend(sound_payload(
                        snd::ARROW_HIT,
                        SOURCE_NEUTRAL,
                        arrow.position,
                        1.0,
                        1.2,
                        i64::from(arrow.id),
                    ));
                }
                gone.push(arrow.id);
                continue;
            }
            arrow.position = next;
            arrow.velocity = [
                arrow.velocity[0] * ARROW_DRAG,
                arrow.velocity[1] * ARROW_DRAG - ARROW_GRAVITY,
                arrow.velocity[2] * ARROW_DRAG,
            ];
            if arrow.age.is_multiple_of(SYNC_INTERVAL as u32) {
                let before = quantized(arrow.sent);
                let after = quantized(arrow.position);
                let overflow = after
                    .iter()
                    .zip(before)
                    .any(|(a, b)| (a - b).abs() > MAX_QUANTIZED_DELTA);
                let payload = if overflow {
                    (TeleportEntity {
                        entity_id: arrow.id,
                        position: arrow.position,
                        motion: arrow.velocity,
                        yaw: 0.0,
                        pitch: 0.0,
                        relative: 0,
                        on_ground: false,
                    })
                    .encode()
                    .ok()
                } else {
                    (MoveEntityPos {
                        entity_id: arrow.id,
                        dx: (after[0] - before[0]) as i16,
                        dy: (after[1] - before[1]) as i16,
                        dz: (after[2] - before[2]) as i16,
                        on_ground: false,
                    })
                    .encode()
                    .ok()
                };
                arrow.sent = arrow.position;
                out.broadcast.extend(payload);
            }
        }
        if !gone.is_empty() {
            self.arrows.retain(|arrow| !gone.contains(&arrow.id));
            out.broadcast
                .extend((RemoveEntities { entity_ids: gone }).encode().ok());
        }
    }

    /// The creeper's fuse: it swells while a player is within 3 blocks and explodes after 30
    /// ticks; it stops when the player gets beyond 7 blocks.
    fn tick_creeper(
        &mut self,
        mob: &mut Mob,
        ctx: &mut World,
        players: &[PlayerRef],
        out: &mut MobOutput,
    ) {
        if mob.kind != MobKind::Creeper || mob.is_dead() {
            return;
        }
        let nearest = players
            .iter()
            .filter(|player| player.targetable)
            .map(|player| {
                let dx = player.position[0] - mob.position[0];
                let dy = player.position[1] - mob.position[1];
                let dz = player.position[2] - mob.position[2];
                (player, (dx * dx + dy * dy + dz * dz).sqrt())
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let want = match nearest {
            Some((player, distance)) if mob.swelling => {
                distance <= CREEPER_CANCEL && Self::sees(mob, ctx, player.position)
            }
            Some((_, distance)) => distance <= CREEPER_TRIGGER && mob.target.is_some(),
            None => false,
        };
        if want != mob.swelling {
            mob.swelling = want;
            if want {
                out.broadcast.extend(sound_payload(
                    snd::CREEPER_PRIMED,
                    SOURCE_HOSTILE,
                    mob.position,
                    1.0,
                    0.5,
                    mob.id.into(),
                ));
            }
            out.broadcast.extend(mob.data_payload(vec![EntityDataEntry {
                index: CREEPER_SWELL_INDEX,
                value: EntityDataValue::Int(if want { 1 } else { -1 }),
            }]));
        }
        if mob.swelling {
            mob.fuse += 1;
            if mob.fuse > CREEPER_FUSE {
                self.explode(mob, ctx, players, out);
                mob.health = 0.0;
                mob.discard = true;
            }
        } else if mob.fuse > 0 {
            mob.fuse -= 1;
        }
    }

    /// A creeper's blast: rays through the blocks that wear off with their resistance, damage to
    /// players by distance (the Wiki's explosion damage with full exposure).
    fn explode(&mut self, mob: &Mob, ctx: &mut World, players: &[PlayerRef], out: &mut MobOutput) {
        let centre = mob.centre();
        let power = CREEPER_POWER;
        let mut destroyed: Vec<[i32; 3]> = Vec::new();
        let steps = 16;
        for i in 0..steps {
            for j in 0..steps {
                for k in 0..steps {
                    if i != 0
                        && i != steps - 1
                        && j != 0
                        && j != steps - 1
                        && k != 0
                        && k != steps - 1
                    {
                        continue;
                    }
                    let mut direction = [
                        f64::from(i) / f64::from(steps - 1) * 2.0 - 1.0,
                        f64::from(j) / f64::from(steps - 1) * 2.0 - 1.0,
                        f64::from(k) / f64::from(steps - 1) * 2.0 - 1.0,
                    ];
                    let length = direction.iter().map(|v| v * v).sum::<f64>().sqrt();
                    for v in &mut direction {
                        *v /= length;
                    }
                    let mut strength = power as f32 * (0.7 + self.rng().unit() as f32 * 0.6);
                    let mut at = centre;
                    while strength > 0.0 {
                        let cell = [
                            at[0].floor() as i32,
                            at[1].floor() as i32,
                            at[2].floor() as i32,
                        ];
                        if let Some(state) = ctx.world.block(cell[0], cell[1], cell[2])
                            && state != AIR
                        {
                            let resistance = blast_resistance(ctx.blocks.short_name(state));
                            strength -= (resistance + 0.3) * 0.3;
                            if strength > 0.0 && !destroyed.contains(&cell) {
                                destroyed.push(cell);
                            }
                        }
                        strength -= 0.225;
                        for axis in 0..3 {
                            at[axis] += direction[axis] * 0.3;
                        }
                    }
                }
            }
        }
        let block_count = destroyed.len() as i32;
        for cell in destroyed {
            let Some(state) = ctx.world.block(cell[0], cell[1], cell[2]) else {
                continue;
            };
            let short = ctx.blocks.short_name(state).unwrap_or("");
            if short == "tnt" || short == "bedrock" {
                continue;
            }
            // Blocks drop with a chance of one in the blast radius.
            if self.rng().unit() < 1.0 / power
                && let Some((name, count)) = super::drops::harvest_drop(short)
                && let Some(item) = ctx.items.index(&name)
            {
                let velocity = [self.rng().spread(0.1), 0.2, self.rng().spread(0.1)];
                out.drops.push(ItemDrop {
                    stack: Slot {
                        count,
                        item_id: i32::from(item),
                        added: Vec::new(),
                        removed: Vec::new(),
                    },
                    position: [
                        f64::from(cell[0]) + 0.5,
                        f64::from(cell[1]) + 0.25,
                        f64::from(cell[2]) + 0.5,
                    ],
                    velocity,
                    pickup_delay: super::items::BLOCK_PICKUP_DELAY,
                });
            }
            out.blocks.push((cell, AIR));
        }
        out.blasts.push(Blast {
            center: mob.position,
            radius: power as f32,
            block_count,
        });
        let radius = power * 2.0;
        for player in players.iter().filter(|p| p.targetable) {
            let body = [
                player.position[0],
                player.position[1] + PLAYER_HEIGHT / 2.0,
                player.position[2],
            ];
            let distance = ((body[0] - centre[0]).powi(2)
                + (body[1] - centre[1]).powi(2)
                + (body[2] - centre[2]).powi(2))
            .sqrt();
            if distance >= radius {
                continue;
            }
            let impact = 1.0 - distance / radius;
            let amount = ((impact * impact + impact) / 2.0 * 7.0 * radius + 1.0).floor() as f32;
            out.hits.push(PlayerHit {
                entity_id: player.entity_id,
                amount,
                from: centre,
                attacker: Some(mob.id),
                damage_type: DAMAGE_EXPLOSION,
                knockback: impact,
            });
        }
        // Other mobs in the blast take damage too.
        let mut blasted = Vec::new();
        for other in &self.list {
            if other.id == mob.id || other.is_dead() {
                continue;
            }
            let c = other.centre();
            let distance = ((c[0] - centre[0]).powi(2)
                + (c[1] - centre[1]).powi(2)
                + (c[2] - centre[2]).powi(2))
            .sqrt();
            if distance < radius {
                let impact = 1.0 - distance / radius;
                blasted.push((
                    other.id,
                    ((impact * impact + impact) / 2.0 * 7.0 * radius + 1.0).floor() as f32,
                ));
            }
        }
        for (id, amount) in blasted {
            if let Some(index) = self.list.iter().position(|m| m.id == id) {
                let mut target = std::mem::replace(
                    &mut self.list[index],
                    Mob::new(0, MobKind::Pig, [0.0; 3], 0.0, 1),
                );
                self.damage_mob(
                    &mut target,
                    amount,
                    DAMAGE_EXPLOSION,
                    Some(mob.id),
                    None,
                    out,
                );
                self.list[index] = target;
            }
        }
    }

    /// Applies damage to a mob. Returns (damage applied, died).
    fn damage_mob(
        &mut self,
        mob: &mut Mob,
        amount: f32,
        damage_type: i32,
        cause: Option<i32>,
        source_position: Option<[f64; 3]>,
        out: &mut MobOutput,
    ) -> (bool, bool) {
        if mob.is_dead() || amount <= 0.0 {
            return (false, false);
        }
        let mut dealt = amount;
        if mob.hurt_time > HURT_INVULNERABLE / 2 {
            if amount <= mob.last_damage {
                return (false, false);
            }
            dealt = amount - mob.last_damage;
            mob.last_damage = amount;
        } else {
            mob.last_damage = amount;
            mob.hurt_time = HURT_INVULNERABLE;
        }
        mob.health = (mob.health - dealt).max(0.0);
        if !mob.kind.hostile() && damage_type != DAMAGE_FALL {
            // Hurt animals run somewhere near, whatever hurt them.
            // Its own draw, so a hit does not shift what the mob does later.
            let mut rng = Rng::new(mob.id as u64 ^ u64::from(mob.age) << 32);
            let angle = rng.unit() * std::f64::consts::TAU;
            mob.goal = Goal::Wander {
                target: [
                    mob.position[0] + angle.cos() * PANIC_DISTANCE,
                    mob.position[2] + angle.sin() * PANIC_DISTANCE,
                ],
                ticks: PANIC_TICKS,
                speed: PANIC_SPEED,
            };
        }
        mob.idle = 0;
        mob.farm.end_love();
        let died = mob.health <= 0.0;
        out.broadcast.extend(
            (DamageEvent {
                entity_id: mob.id,
                source_type_id: if died && damage_type == DAMAGE_GENERIC {
                    DAMAGE_GENERIC_KILL
                } else {
                    damage_type
                },
                source_cause_id: cause,
                source_direct_id: cause,
                source_position,
            })
            .encode()
            .ok(),
        );
        mob.play(
            if died {
                SoundEvent::Death
            } else {
                SoundEvent::Hurt
            },
            out,
        );
        if died {
            mob.death_time = 1;
            out.broadcast.extend(
                (EntityEvent {
                    entity_id: mob.id,
                    status: EVENT_DEATH,
                })
                .encode()
                .ok(),
            );
            out.broadcast.extend(mob.data_payload(vec![
                EntityDataEntry {
                    index: POSE_INDEX,
                    value: EntityDataValue::Pose(POSE_DYING),
                },
                mob.health_entry(),
            ]));
            self.drop_loot(mob, out);
        } else {
            out.broadcast
                .extend(mob.data_payload(vec![mob.health_entry()]));
        }
        (true, died)
    }

    fn drop_loot(&mut self, mob: &Mob, out: &mut MobOutput) {
        if mob.farm.is_baby() && !mob.kind.hostile() {
            return;
        }
        let mut rng = Rng::new(mob.id as u64 ^ self.ticks.rotate_left(17));
        let by_player = mob
            .player_hit
            .is_some_and(|hit| mob.age.saturating_sub(hit) <= PLAYER_KILL_TICKS);
        let at = [mob.position[0], mob.position[1] + 0.3, mob.position[2]];
        let rare = match mob.kind {
            MobKind::Zombie if by_player && rng.unit() < RARE_DROP_CHANCE => {
                let pick = ((rng.unit() * 3.0) as usize).min(2);
                Some(
                    [
                        "minecraft:iron_ingot",
                        "minecraft:carrot",
                        "minecraft:potato",
                    ][pick],
                )
            }
            MobKind::Spider if by_player && rng.unit() < 1.0 / 3.0 => Some("minecraft:spider_eye"),
            _ => None,
        };
        if let Some(name) = rare {
            self.pending_loot.push(PendingLoot {
                name: name.to_string(),
                count: 1,
                position: at,
            });
        }
        for (name, low, high) in mob.kind.loot() {
            let name = match *name {
                "minecraft:white_wool" if mob.farm.sheared => continue,
                "minecraft:white_wool" => mob.farm.wool(),
                "minecraft:porkchop" if mob.burning > 0 => "minecraft:cooked_porkchop",
                "minecraft:beef" if mob.burning > 0 => "minecraft:cooked_beef",
                "minecraft:mutton" if mob.burning > 0 => "minecraft:cooked_mutton",
                "minecraft:chicken" if mob.burning > 0 => "minecraft:cooked_chicken",
                other => other,
            };
            let count = low + (rng.unit() * f64::from(high - low + 1)) as i32;
            let count = count.min(*high);
            if count <= 0 {
                continue;
            }
            self.pending_loot.push(PendingLoot {
                name: name.to_string(),
                count,
                position: at,
            });
        }
        if !by_player {
            return;
        }
        let value = if mob.kind.hostile() && mob.farm.is_baby() {
            BABY_ZOMBIE_EXPERIENCE
        } else {
            mob.kind.experience(&mut rng)
        };
        let orb = Orb {
            id: self.allocate(),
            position: [mob.position[0], mob.position[1] + 0.25, mob.position[2]],
            velocity: [rng.spread(0.05), 0.1, rng.spread(0.05)],
            value,
            age: 0,
            sent: [mob.position[0], mob.position[1] + 0.25, mob.position[2]],
        };
        if self.orbs.len() < MAX_ORBS {
            out.broadcast.extend(orb.spawn_payloads());
            self.orbs.push(orb);
        }
    }

    fn tick_orbs(&mut self, ctx: &mut World, players: &[PlayerRef], out: &mut MobOutput) {
        let mut gone = Vec::new();
        let mut collected: Vec<(i32, u64, i32, i32)> = Vec::new();
        for orb in &mut self.orbs {
            orb.age += 1;
            let near = players
                .iter()
                .map(|player| {
                    let dx = player.position[0] - orb.position[0];
                    let dy = player.position[1] + PLAYER_HEIGHT / 2.0 - orb.position[1];
                    let dz = player.position[2] - orb.position[2];
                    (player, (dx * dx + dy * dy + dz * dz).sqrt(), [dx, dy, dz])
                })
                .filter(|(player, ..)| player.targetable)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((player, distance, delta)) = near {
                if distance < ORB_PICKUP_RANGE {
                    collected.push((orb.id, player.peer, player.entity_id, orb.value));
                    gone.push(orb.id);
                    continue;
                }
                if distance < ORB_PULL_RANGE {
                    let pull = (1.0 - distance / ORB_PULL_RANGE).powi(2) * 0.1;
                    for (v, d) in orb.velocity.iter_mut().zip(delta) {
                        *v += d / distance * pull;
                    }
                }
            }
            orb.velocity[1] -= 0.03;
            let moved = slide(
                ctx.world,
                ctx.blocks,
                ctx.physics,
                orb.position,
                ORB_SIZE,
                orb.velocity,
            );
            orb.position = moved.position;
            for axis in 0..3 {
                if moved.hit[axis] {
                    orb.velocity[axis] = 0.0;
                }
            }
            let friction = if moved.hit[1] { 0.6 * 0.98 } else { 0.98 };
            orb.velocity[0] *= friction;
            orb.velocity[2] *= friction;
            orb.velocity[1] *= 0.98;
            if orb.age >= ORB_LIFETIME
                || orb.position[1] < f64::from(ctx.world.dimension().min_y) - VOID_DEPTH
            {
                gone.push(orb.id);
                continue;
            }
            let before = quantized(orb.sent);
            let after = quantized(orb.position);
            if before != after && orb.age.is_multiple_of(SYNC_INTERVAL as u32) {
                let overflow = after
                    .iter()
                    .zip(before)
                    .any(|(a, b)| (a - b).abs() > MAX_QUANTIZED_DELTA);
                let payload = if overflow {
                    (TeleportEntity {
                        entity_id: orb.id,
                        position: orb.position,
                        motion: orb.velocity,
                        yaw: 0.0,
                        pitch: 0.0,
                        relative: 0,
                        on_ground: false,
                    })
                    .encode()
                    .ok()
                } else {
                    (MoveEntityPos {
                        entity_id: orb.id,
                        dx: (after[0] - before[0]) as i16,
                        dy: (after[1] - before[1]) as i16,
                        dz: (after[2] - before[2]) as i16,
                        on_ground: moved.hit[1],
                    })
                    .encode()
                    .ok()
                };
                orb.sent = orb.position;
                out.broadcast.extend(payload);
            }
        }
        for (id, peer, collector, value) in collected {
            out.broadcast.extend(
                (TakeItemEntity {
                    item_entity_id: id,
                    collector_id: collector,
                    amount: 1,
                })
                .encode()
                .ok(),
            );
            out.experience.push((peer, value));
        }
        if !gone.is_empty() {
            self.orbs.retain(|orb| !gone.contains(&orb.id));
            out.broadcast
                .extend((RemoveEntities { entity_ids: gone }).encode().ok());
        }
    }
}

impl Mobs {
    fn flush_loot(&mut self, items: &ItemRegistry, out: &mut MobOutput) {
        let pending = std::mem::take(&mut self.pending_loot);
        for loot in pending {
            let Some(item) = items.index(&loot.name) else {
                continue;
            };
            let velocity = [self.rng().spread(0.1), 0.2, self.rng().spread(0.1)];
            out.drops.push(ItemDrop {
                stack: Slot {
                    count: loot.count,
                    item_id: i32::from(item),
                    added: Vec::new(),
                    removed: Vec::new(),
                },
                position: loot.position,
                velocity,
                pickup_delay: super::items::BLOCK_PICKUP_DELAY,
            });
        }
    }

    /// A player hits the mob `id`. `base` and `speed` come from [`weapon`].
    pub fn player_attack(
        &mut self,
        id: i32,
        attacker: Attacker,
        base: f32,
        speed: f32,
        items: &ItemRegistry,
    ) -> (bool, MobOutput) {
        let mut out = MobOutput::default();
        let Some(index) = self.list.iter().position(|mob| mob.id == id) else {
            return (false, out);
        };
        let mut mob = std::mem::replace(
            &mut self.list[index],
            Mob::new(0, MobKind::Pig, [0.0; 3], 0.0, 1),
        );
        let centre = mob.centre();
        let reach = ((centre[0] - attacker.position[0]).powi(2)
            + (centre[2] - attacker.position[2]).powi(2))
        .sqrt()
            - mob.kind.size().0 / 2.0;
        if mob.is_dead() || reach > 6.0 || (centre[1] - attacker.position[1]).abs() > 8.0 {
            self.list[index] = mob;
            return (false, out);
        }
        let damage = attack_damage(
            base,
            speed,
            attacker.since_last_attack,
            attacker.falling,
            attacker.sprinting,
        );
        mob.player_hit = Some(mob.age);
        let (applied, _) = self.damage_mob(
            &mut mob,
            damage,
            DAMAGE_PLAYER_ATTACK,
            Some(attacker.entity_id),
            None,
            &mut out,
        );
        if applied {
            mob.provoked = true;
            if mob.kind.hostile() {
                mob.hunt(attacker.entity_id);
            }
            if mob.kind == MobKind::Zombie {
                self.call_zombies(mob.position, attacker.entity_id);
            }
            let dx = attacker.position[0] - mob.position[0];
            let dz = attacker.position[2] - mob.position[2];
            Self::knock(&mut mob, 0.4, dx, dz);
            let charged = attacker.since_last_attack as f32 + 0.5 >= 0.9 * 20.0 / speed;
            if attacker.sprinting && charged {
                let yaw = f64::from(attacker.yaw).to_radians();
                mob.velocity[0] += -yaw.sin() * 0.5;
                mob.velocity[1] += 0.1;
                mob.velocity[2] += yaw.cos() * 0.5;
            }
            out.broadcast.extend(mob.motion_payload());
            if !mob.kind.hostile() && !mob.is_dead() {
                // Passive mobs run from what hit them.
                let away = [
                    mob.position[0] - dx.signum() * 12.0,
                    mob.position[2] - dz.signum() * 12.0,
                ];
                // The real cow ran at 2.4 times its walking pace (input and scale both grow with the speed: 1.55 squared) for about 45 ticks after the last hit.
                mob.goal = Goal::Wander {
                    target: away,
                    ticks: PANIC_TICKS,
                    speed: mob.panic_speed.max(PANIC_SPEED),
                };
            }
        }
        self.list[index] = mob;
        self.flush_loot(items, &mut out);
        (applied, out)
    }

    /// Zombies with nothing to do join against whoever hit one of them.
    fn call_zombies(&mut self, from: [f64; 3], player: i32) {
        let range = MobKind::Zombie.follow_range();
        for other in &mut self.list {
            // Id 0 stands in for the mob that was hit.
            if other.id != 0
                && other.kind == MobKind::Zombie
                && other.target.is_none()
                && !other.is_dead()
                && (other.position[0] - from[0]).hypot(other.position[2] - from[2]) <= range
                && (other.position[1] - from[1]).abs() <= CALL_HEIGHT
            {
                other.hunt(player);
            }
        }
    }

    /// Standard knockback: halves the old motion and pushes away from `(dx, dz)`.
    fn knock(mob: &mut Mob, strength: f64, dx: f64, dz: f64) {
        let mut length = (dx * dx + dz * dz).sqrt();
        let (mut dx, mut dz) = (dx, dz);
        if length < 1.0e-4 {
            let angle = mob.rng.unit() * std::f64::consts::TAU;
            dx = angle.cos();
            dz = angle.sin();
            length = 1.0;
        }
        mob.velocity[0] = mob.velocity[0] / 2.0 - dx / length * strength;
        mob.velocity[2] = mob.velocity[2] / 2.0 - dz / length * strength;
        if mob.on_ground {
            mob.velocity[1] = (mob.velocity[1] / 2.0 + strength).min(0.4);
            mob.on_ground = false;
        }
    }

    /// Animals that appear with a newly loaded chunk: one in ten chunks gets a herd.
    fn populate_chunks(&mut self, ctx: &mut World, players: &[PlayerRef], out: &mut MobOutput) {
        let mut budget = CHUNKS_PER_TICK;
        for player in players {
            let (pcx, pcz) = (
                (player.position[0].floor() as i32) >> 4,
                (player.position[2].floor() as i32) >> 4,
            );
            let radius = player.radius.clamp(2, 8);
            for ring in 0..=radius {
                for dx in -ring..=ring {
                    for dz in -ring..=ring {
                        if dx.abs().max(dz.abs()) != ring {
                            continue;
                        }
                        let chunk = (pcx + dx, pcz + dz);
                        if self.populated.contains(&chunk) {
                            continue;
                        }
                        if budget == 0 {
                            return;
                        }
                        budget -= 1;
                        self.populated.insert(chunk);
                        if self.rng().unit() < CHUNK_POPULATE_CHANCE {
                            self.populate(ctx, chunk, players, out);
                        }
                    }
                }
            }
        }
    }

    fn populate(
        &mut self,
        ctx: &mut World,
        chunk: (i32, i32),
        players: &[PlayerRef],
        out: &mut MobOutput,
    ) {
        let kind = self.pick_kind(&PLAINS_PASSIVE);
        let x = f64::from(chunk.0 * 16) + 2.0 + self.rng().unit() * 12.0;
        let z = f64::from(chunk.1 * 16) + 2.0 + self.rng().unit() * 12.0;
        let Some(y) = self.surface(ctx, x, z, ctx.world.surface_y() + 64, 128) else {
            return;
        };
        self.spawn_pack(ctx, kind, [x, f64::from(y), z], players, false, out);
    }

    fn pick_kind(&mut self, table: &[(MobKind, u32)]) -> MobKind {
        let total: u32 = table.iter().map(|(_, weight)| *weight).sum();
        let mut roll = (self.rng().unit() * f64::from(total)) as u32;
        for (kind, weight) in table {
            if roll < *weight {
                return *kind;
            }
            roll -= weight;
        }
        table[0].0
    }

    /// The lowest standable cell above the ground when scanning down from `from_y`: the block
    /// below is solid, the two cells above it are free of blocks and water.
    fn surface(&mut self, ctx: &mut World, x: f64, z: f64, from_y: i32, depth: i32) -> Option<i32> {
        let (bx, bz) = (x.floor() as i32, z.floor() as i32);
        let min_y = ctx.world.dimension().min_y;
        let mut y = from_y;
        for _ in 0..depth {
            if y <= min_y + 1 {
                return None;
            }
            if solid_at(ctx.world, ctx.blocks, bx, y - 1, bz)
                && !solid_at(ctx.world, ctx.blocks, bx, y, bz)
                && !solid_at(ctx.world, ctx.blocks, bx, y + 1, bz)
                && !water_at(ctx.world, ctx.blocks, bx, y, bz)
            {
                return Some(y);
            }
            y -= 1;
        }
        None
    }

    /// Light from blocks near a cell, as far as torches and the like reach (level 14 or 15 light
    /// is over 7 within 7 or 8 blocks).
    fn lit(ctx: &mut World, x: i32, y: i32, z: i32, least: i32) -> bool {
        let reach = (15 - least).max(0);
        for dx in -reach..=reach {
            let across = reach - dx.abs();
            for dy in -across..=across {
                let along = across - dy.abs();
                for dz in -along..=along {
                    let distance = dx.abs() + dy.abs() + dz.abs();
                    let Some(state) = ctx.world.block(x + dx, y + dy, z + dz) else {
                        continue;
                    };
                    if state == AIR {
                        continue;
                    }
                    let level = match ctx.blocks.short_name(state) {
                        Some("torch" | "wall_torch" | "lantern" | "campfire" | "fire") => 14,
                        Some(
                            "glowstone"
                            | "sea_lantern"
                            | "lava"
                            | "jack_o_lantern"
                            | "shroomlight"
                            | "redstone_lamp"
                            | "ochre_froglight"
                            | "verdant_froglight"
                            | "pearlescent_froglight",
                        ) => 15,
                        Some("soul_torch" | "soul_wall_torch" | "soul_lantern") => 10,
                        _ => 0,
                    };
                    if level - distance >= least {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Sky light in a cell, 0 to 15. Open sky needs no light run.
    fn sky_light(ctx: &mut World, x: i32, y: i32, z: i32) -> i32 {
        if Self::sky_exposed(ctx, x, y - 1, z) {
            return 15;
        }
        i32::from(ctx.world.sky_light(x, y, z))
    }

    /// Light above 12 where a monster stands: open sky by day, or a strong lamp.
    fn brightly_lit(ctx: &mut World, position: [f64; 3], sunny: bool) -> bool {
        let [x, y, z] = position.map(|v| v.floor() as i32);
        sunny && Self::sky_exposed(ctx, x, y - 1, z) || Self::lit(ctx, x, y, z, 13)
    }

    /// Whether `kind` may spawn at the feet position `at`.
    fn can_spawn(
        &mut self,
        ctx: &mut World,
        kind: MobKind,
        at: [f64; 3],
        time_of_day: Option<i64>,
    ) -> bool {
        let (x, y, z) = (
            at[0].floor() as i32,
            at[1].floor() as i32,
            at[2].floor() as i32,
        );
        let Some(below) = ctx.world.block(x, y - 1, z) else {
            return false;
        };
        let (width, height) = kind.size();
        if clip(
            ctx.world,
            ctx.blocks,
            ctx.physics,
            at,
            (width, height),
            1,
            0.01,
        ) < 0.01 - EPSILON
        {
            return false;
        }
        if kind.hostile() {
            let Some(time) = time_of_day else {
                return false;
            };
            if is_water(ctx.blocks, below) {
                return false;
            }
            // Two random thresholds (behaviour notes): the raw sky light, then the sky light
            // as the hour dims it. Any block light at all forbids a monster.
            let sky = Self::sky_light(ctx, x, y, z);
            if sky > (self.rng().unit() * 32.0) as i32 || Self::lit(ctx, x, y, z, 1) {
                return false;
            }
            let dimmed = sky - if is_night(time) { NIGHT_DARKENING } else { 0 };
            dimmed <= (self.rng().unit() * 8.0) as i32
        } else {
            ctx.blocks.short_name(below) == Some("grass_block")
                && (Self::sky_light(ctx, x, y, z) >= ANIMAL_LIGHT
                    || Self::lit(ctx, x, y, z, ANIMAL_LIGHT))
        }
    }

    fn spawn_pack(
        &mut self,
        ctx: &mut World,
        kind: MobKind,
        origin: [f64; 3],
        players: &[PlayerRef],
        hostile_rules: bool,
        out: &mut MobOutput,
    ) -> usize {
        let (low, high) = if kind.hostile() || kind == MobKind::Chicken {
            (4, 4)
        } else {
            (2, 4)
        };
        let want = low + (self.rng().unit() * (high - low + 1) as f64) as usize;
        let want = want.min(high);
        let mut spawned = 0;
        for attempt in 0..want * 3 {
            // Animals are kept for good, so they leave room for monsters.
            let room = if kind.hostile() {
                MAX_MOBS
            } else {
                MAX_MOBS - HOSTILE_CAP
            };
            if spawned >= want || self.list.len() >= room {
                break;
            }
            let spread = if attempt == 0 { 0.0 } else { 5.0 };
            let x = origin[0] + self.rng().spread(spread);
            let z = origin[2] + self.rng().spread(spread);
            let Some(y) = self.surface(ctx, x, z, origin[1] as i32 + 4, 12) else {
                continue;
            };
            let at = [x, f64::from(y), z];
            if players.iter().any(|player| {
                let dx = player.position[0] - at[0];
                let dz = player.position[2] - at[2];
                (dx * dx + dz * dz).sqrt() < SPAWN_MIN_DISTANCE && hostile_rules
            }) {
                continue;
            }
            let time = hostile_rules.then_some(self.spawn_time);
            if !self.can_spawn(ctx, kind, at, time) {
                continue;
            }
            let yaw = self.rng().unit() as f32 * 360.0;
            let colour = if kind == MobKind::Sheep {
                Husbandry::wild_colour(self.rng().unit())
            } else {
                0
            };
            let baby = match kind {
                MobKind::Zombie => Husbandry::wild_baby(self.rng().unit()),
                _ => !kind.hostile() && spawned > 0 && Husbandry::wild_baby(self.rng().unit()),
            };
            let farm = Husbandry::wild(colour, baby);
            out.broadcast
                .extend(self.spawn_with(kind, at, yaw, farm, false));
            spawned += 1;
        }
        spawned
    }

    /// The periodic spawn cycle: monsters in the dark and animals on grass, within a ring around
    /// each player and under the mob caps.
    fn spawn_cycle(
        &mut self,
        ctx: &mut World,
        players: &[PlayerRef],
        time_of_day: i64,
        out: &mut MobOutput,
    ) {
        self.spawn_time = time_of_day;
        for player in players {
            let near = |mob: &Mob| {
                let dx = mob.position[0] - player.position[0];
                let dz = mob.position[2] - player.position[2];
                (dx * dx + dz * dz).sqrt() <= DESPAWN_FAR
            };
            let hostile = self
                .list
                .iter()
                .filter(|m| m.kind.hostile() && near(m))
                .count();
            let passive = self
                .list
                .iter()
                .filter(|m| !m.kind.hostile() && near(m))
                .count();
            if hostile < HOSTILE_CAP
                && self.list.len() < MAX_MOBS
                && self.difficulty != Difficulty::Peaceful
            {
                for _ in 0..PACK_ATTEMPTS {
                    let angle = self.rng().unit() * std::f64::consts::TAU;
                    let distance = SPAWN_MIN_DISTANCE
                        + self.rng().unit() * (SPAWN_MAX_DISTANCE - SPAWN_MIN_DISTANCE);
                    let x = player.position[0] + angle.cos() * distance;
                    let z = player.position[2] + angle.sin() * distance;
                    let top = if self.rng().unit() < 0.3 {
                        player.position[1] as i32 + (self.rng().spread(10.0)) as i32
                    } else {
                        player.position[1] as i32 + 24
                    };
                    let Some(y) = self.surface(ctx, x, z, top, 48) else {
                        continue;
                    };
                    let kind = self.pick_kind(&HOSTILE_TABLE);
                    if self.spawn_pack(ctx, kind, [x, f64::from(y), z], players, true, out) > 0 {
                        break;
                    }
                }
            }
            if self.ticks.is_multiple_of(SPAWN_EVERY * 20)
                && passive < PASSIVE_CAP
                && self.list.len() < MAX_MOBS
            {
                let angle = self.rng().unit() * std::f64::consts::TAU;
                let distance = 16.0 + self.rng().unit() * 32.0;
                let x = player.position[0] + angle.cos() * distance;
                let z = player.position[2] + angle.sin() * distance;
                if let Some(y) = self.surface(ctx, x, z, player.position[1] as i32 + 24, 48) {
                    let kind = self.pick_kind(&PLAINS_PASSIVE);
                    self.spawn_pack(ctx, kind, [x, f64::from(y), z], players, false, out);
                }
            }
        }
    }
}

/// Plains spawn weights of animals (Wiki: Plains).
const PLAINS_PASSIVE: [(MobKind, u32); 4] = [
    (MobKind::Sheep, 12),
    (MobKind::Pig, 10),
    (MobKind::Chicken, 10),
    (MobKind::Cow, 8),
];

/// Overworld monster spawn weights.
const HOSTILE_TABLE: [(MobKind, u32); 4] = [
    (MobKind::Spider, 100),
    (MobKind::Zombie, 95),
    (MobKind::Skeleton, 100),
    (MobKind::Creeper, 100),
];

/// Blast resistance of the common blocks, from the Wiki's Explosion page; anything else counts
/// as stone-like softness.
fn blast_resistance(name: Option<&str>) -> f32 {
    let Some(name) = name else { return 1.5 };
    match name {
        "water" | "lava" => 100.0,
        "bedrock" | "barrier" => 3_600_000.0,
        "obsidian" | "crying_obsidian" | "ender_chest" | "respawn_anchor" => 1200.0,
        "stone" | "cobblestone" | "deepslate" | "stone_bricks" | "andesite" | "diorite"
        | "granite" | "furnace" | "iron_ore" | "coal_ore" | "gold_ore" | "diamond_ore" => 6.0,
        "dirt" | "grass_block" | "sand" | "gravel" | "clay" | "podzol" | "mycelium"
        | "coarse_dirt" | "farmland" | "dirt_path" | "soul_sand" | "red_sand" => 0.5,
        "short_grass" | "tall_grass" | "fern" | "torch" | "wall_torch" | "poppy" | "dandelion"
        | "fire" => 0.0,
        n if n.ends_with("_leaves") => 0.2,
        n if n.ends_with("_log") || n.ends_with("_planks") || n.ends_with("_wood") => 3.0,
        n if n.ends_with("glass") || n.ends_with("glass_pane") => 0.3,
        n if n.ends_with("_wool") => 0.8,
        _ => 1.5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v774::world::{FlatBlocks, ServerWorld};
    use mako_world_v774::Dimension;

    const BLOCKS: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:grass_block": {"states": [{"id": 9, "default": true}]},
        "minecraft:dirt": {"states": [{"id": 10, "default": true}]},
        "minecraft:torch": {"states": [{"id": 11, "default": true}]},
        "minecraft:bedrock": {"states": [{"id": 85, "default": true}]},
        "minecraft:stone_slab": {"definition": {"type": "minecraft:slab", "properties": {}},
            "properties": {"type": ["top", "bottom", "double"], "waterlogged": ["true", "false"]},
            "states": [{"id": 20, "default": true, "properties": {"type": "bottom", "waterlogged": "false"}}]},
        "minecraft:oak_fence": {"definition": {"type": "minecraft:fence", "properties": {}},
            "properties": {"east": ["true", "false"], "north": ["true", "false"], "south": ["true", "false"], "waterlogged": ["true", "false"], "west": ["true", "false"]},
            "states": [{"id": 30, "default": true, "properties": {"east": "true", "north": "false", "south": "false", "waterlogged": "false", "west": "true"}}]},
        "minecraft:ladder": {"properties": {"facing": ["north", "south", "west", "east"], "waterlogged": ["true", "false"]},
            "states": [{"id": 50, "default": true, "properties": {"facing": "north", "waterlogged": "false"}}]},
        "minecraft:oak_door": {"states": [{"id": 40, "default": true}]},
        "minecraft:iron_door": {"states": [{"id": 41, "default": true}]}
    }"#;
    const ITEMS: &[u8] = br#"{
        "minecraft:porkchop": {}, "minecraft:rotten_flesh": {}, "minecraft:bone": {},
        "minecraft:bow": {},
        "minecraft:arrow": {}, "minecraft:gunpowder": {}, "minecraft:string": {},
        "minecraft:beef": {}, "minecraft:leather": {}, "minecraft:feather": {},
        "minecraft:chicken": {}, "minecraft:mutton": {}, "minecraft:white_wool": {},
        "minecraft:dirt": {}, "minecraft:wheat": {}, "minecraft:bucket": {}, "minecraft:egg": {}
    }"#;

    struct Fixture {
        world: ServerWorld,
        blocks: BlockRegistry,
        items: ItemRegistry,
        physics: BlockPhysicsTable,
    }

    impl Fixture {
        fn new() -> Self {
            let blocks = BlockRegistry::from_blocks_report(BLOCKS).unwrap();
            let flat = FlatBlocks::from_registry(&blocks);
            Self {
                world: ServerWorld::flat(Dimension::OVERWORLD, flat),
                physics: BlockPhysicsTable::new(&blocks),
                blocks,
                items: ItemRegistry::from_items_report(ITEMS).unwrap(),
            }
        }

        fn surface(&mut self) -> f64 {
            f64::from(self.world.surface_y())
        }

        fn tick(&mut self, mobs: &mut Mobs, players: &[PlayerRef], time: i64, out: &mut MobOutput) {
            let mut ctx = World {
                world: &mut self.world,
                blocks: &self.blocks,
                items: &self.items,
                physics: &self.physics,
            };
            mobs.tick(&mut ctx, players, time, out);
        }
    }

    fn player(at: [f64; 3]) -> PlayerRef {
        PlayerRef {
            peer: 1,
            entity_id: 1,
            position: at,
            targetable: true,
            held: [0; 2],
            radius: 8,
        }
    }

    fn ids(payloads: &[Vec<u8>]) -> Vec<i32> {
        payloads
            .iter()
            .filter_map(|p| mako_protocol::packet::packet_id(p).ok())
            .collect()
    }

    /// A mobs set with the spawn cycle and chunk population kept quiet.
    /// Mobs that already know the player: these tests hide it behind blocks, and a mob only
    /// starts hunting what it sees.
    fn alert(mobs: &mut Mobs) {
        for mob in &mut mobs.list {
            mob.hunt(1);
        }
    }

    fn quiet() -> Mobs {
        let mut mobs = Mobs::new(7);
        mobs.set_spawning(false);
        mobs.mark_populated((-40..40).flat_map(|x| (-40..40).map(move |z| (x, z))));
        mobs
    }

    #[test]
    fn kind_ids_follow_the_registry_order() {
        assert_eq!(MobKind::Pig.kind_id(), MOB_KIND_BASE);
        assert_eq!(MobKind::Spider.kind_id(), MOB_KIND_BASE + 7);
        for kind in MobKind::ALL {
            assert_eq!(MobKind::from_name(kind.name()), Some(kind));
        }
    }

    #[test]
    fn a_spawned_mob_sends_its_entity_and_only_its_health() {
        let mut mobs = quiet();
        let (id, payloads) = mobs.spawn(MobKind::Pig, [0.5, 70.0, 0.5], 90.0);
        assert_eq!(
            ids(&payloads),
            vec![SpawnEntity::ID, SetEntityData::ID],
            "an entity and its non-default data, as in the real traces"
        );
        // The real server's data packet for a mob with AI: its health only (here 10.0), the
        // float serializer id 3 at index 9.
        let mut want = Vec::new();
        mako_protocol::codec::write_var_int(&mut want, SetEntityData::ID);
        mako_protocol::codec::write_var_int(&mut want, id);
        want.extend([0x09, 0x03, 0x41, 0x20, 0x00, 0x00, 0xff]);
        assert_eq!(payloads[1], want);
        let spawn = SpawnEntity::decode(&payloads[0]).unwrap();
        assert_eq!(spawn.kind, MobKind::Pig.kind_id());
        assert_eq!(spawn.position, [0.5, 70.0, 0.5]);
        assert_eq!(spawn.yaw, angle_byte(90.0));
        assert_eq!(spawn.head_yaw, angle_byte(90.0));
    }

    #[test]
    fn a_mob_falls_and_stands_on_the_ground() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground + 6.0, 0.5], 0.0);
        let players = [player([0.5, ground, 30.0])];
        let mut out = MobOutput::default();
        for _ in 0..60 {
            fx.tick(&mut mobs, &players, 18_000, &mut out);
        }
        let mob = mobs.get(id).unwrap();
        assert!(mob.on_ground, "landed");
        assert!(
            (mob.position[1] - ground).abs() < 1.0e-6,
            "{:?}",
            mob.position
        );
        // Falling 6 blocks costs 3 hp (the distance beyond 3).
        assert_eq!(mob.health, 17.0);
    }

    #[test]
    fn mobs_are_stopped_by_walls_and_jump_one_block_ledges() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let stone = 1;
        let y = ground as i32;
        // A one block step at x = 3 and a two block wall at x = 6.
        for z in -3..=3 {
            fx.world.set_block(3, y, z, stone);
            fx.world.set_block(6, y, z, stone);
            fx.world.set_block(6, y + 1, z, stone);
        }
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], -90.0);
        alert(&mut mobs);
        // A player beyond the wall draws the zombie east.
        let players = [player([12.5, ground, 0.5])];
        let mut out = MobOutput::default();
        for _ in 0..200 {
            fx.tick(&mut mobs, &players, 6000, &mut out);
        }
        let mob = mobs.get(id).unwrap();
        assert!(
            mob.position[0] > 3.5,
            "climbed the step: {:?}",
            mob.position
        );
        assert!(
            mob.position[0] < 6.0,
            "stopped by the wall: {:?}",
            mob.position
        );
    }

    #[test]
    fn a_zombie_chases_a_player_and_hits_every_second() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
        let players = [player([8.5, ground, 0.5])];
        let mut out = MobOutput::default();
        for _ in 0..140 {
            fx.tick(&mut mobs, &players, 6000, &mut out);
        }
        let mob = mobs.get(id).unwrap();
        let reach = (players[0].position[0] - mob.position[0]).abs();
        assert!(reach < 1.6, "zombie closed in: {reach}");
        assert!(out.hits.len() >= 2, "hits: {}", out.hits.len());
        for hit in &out.hits {
            assert_eq!(hit.amount, 3.0);
            assert_eq!(hit.damage_type, DAMAGE_MOB_ATTACK);
        }
        assert!(
            ids(&out.broadcast).contains(&Animate::ID),
            "the zombie swings its arm"
        );
    }

    #[test]
    fn creative_players_are_left_alone() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
        let mut calm = player([2.5, ground, 0.5]);
        calm.targetable = false;
        let mut out = MobOutput::default();
        for _ in 0..100 {
            fx.tick(&mut mobs, &[calm], 6000, &mut out);
        }
        assert!(out.hits.is_empty());
        assert!(mobs.get(id).is_some());
    }

    #[test]
    fn passive_mobs_wander_and_stay_in_the_world() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Cow, [0.5, ground, 0.5], 0.0);
        let players = [player([0.5, ground, 40.0])];
        let mut out = MobOutput::default();
        let mut moved = false;
        for _ in 0..1200 {
            fx.tick(&mut mobs, &players, 6000, &mut out);
            let mob = mobs.get(id).unwrap();
            moved |= (mob.position[0] - 0.5).abs() > 1.0 || (mob.position[2] - 0.5).abs() > 1.0;
        }
        assert!(moved, "a cow wanders within a minute");
        assert!(out.hits.is_empty());
        assert!(
            ids(&out.broadcast).contains(&MoveEntityPosRot::ID)
                || ids(&out.broadcast).contains(&MoveEntityPos::ID)
        );
    }

    #[test]
    fn weapons_and_charge_scale_the_damage() {
        assert_eq!(weapon(None), (1.0, 4.0));
        assert_eq!(weapon(Some("minecraft:diamond_sword")), (7.0, 1.6));
        assert_eq!(weapon(Some("minecraft:stone_axe")), (9.0, 0.8));
        assert_eq!(weapon(Some("minecraft:iron_pickaxe")), (4.0, 1.2));
        assert_eq!(weapon(Some("minecraft:dirt")), (1.0, 4.0));
        // Fully charged after the weapon period, a critical hit 1.5 times.
        assert_eq!(attack_damage(7.0, 1.6, 40, false, false), 7.0);
        assert_eq!(attack_damage(7.0, 1.6, 40, true, false), 10.5);
        assert_eq!(
            attack_damage(7.0, 1.6, 40, true, true),
            7.0,
            "no crit while sprinting"
        );
        // A swing right after the last one does a fifth of the damage.
        let weak = attack_damage(7.0, 1.6, 0, false, false);
        assert!((weak - 7.0 * (0.2 + 0.8 * (0.5f32 / 12.5).powi(2))).abs() < 1.0e-5);
    }

    fn attacker(since: u64) -> Attacker {
        Attacker {
            entity_id: 1,
            position: [0.5, 70.0, -1.5],
            yaw: 0.0,
            sprinting: false,
            falling: false,
            since_last_attack: since,
        }
    }

    #[test]
    fn a_hit_sends_a_damage_event_new_health_and_knockback() {
        let fx = Fixture::new();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, 70.0, 0.5], 0.0);
        mobs.list[0].on_ground = true;
        let (applied, out) = mobs.player_attack(id, attacker(100), 4.0, 1.6, &fx.items);
        assert!(applied);
        assert_eq!(
            ids(&out.broadcast),
            vec![
                DamageEvent::ID,
                Sound::ID,
                SetEntityData::ID,
                SetEntityMotion::ID
            ]
        );
        let event = DamageEvent::decode(&out.broadcast[0]).unwrap();
        assert_eq!(event.entity_id, id);
        assert_eq!(event.source_type_id, DAMAGE_PLAYER_ATTACK);
        assert_eq!(event.source_cause_id, Some(1));
        let mob = mobs.get(id).unwrap();
        assert_eq!(mob.health, 16.0);
        // Pushed away from the attacker (who stands at -z): +z, up 0.4.
        assert!((mob.velocity[2] - 0.4).abs() < 1.0e-9, "{:?}", mob.velocity);
        assert!((mob.velocity[1] - 0.4).abs() < 1.0e-9);
        // A second hit inside the invulnerability window does nothing.
        let (second, _) = mobs.player_attack(id, attacker(100), 4.0, 1.6, &fx.items);
        assert!(!second);
        assert_eq!(mobs.get(id).unwrap().health, 16.0);
    }

    #[test]
    fn a_baby_zombie_is_small_fast_stays_small_and_gives_twelve_experience() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
        mobs.list[0].farm = Husbandry::wild(0, true);
        let baby = &mobs.list[0];
        assert_eq!(baby.size(), (0.3, 0.975));
        assert_eq!(baby.eye_height(), 0.93);
        assert!((baby.speed() - 0.345).abs() < 1e-9);
        let grown = baby.farm.growth;
        let players = [player([0.5, ground, 30.0])];
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 18000, &mut out);
        assert_eq!(mobs.list[0].farm.growth, grown, "never grows up");
        let mut swing = attacker(100);
        swing.position[1] = ground;
        let (applied, _) = mobs.player_attack(id, swing, 30.0, 1.6, &fx.items);
        assert!(applied);
        assert_eq!(mobs.orbs[0].value, 12);
    }

    #[test]
    fn a_kill_follows_the_real_servers_packet_order_and_drops_loot_and_experience() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
        let mut swing = attacker(100);
        swing.position[1] = ground;
        let (applied, out) = mobs.player_attack(id, swing, 30.0, 1.6, &fx.items);
        assert!(applied);
        // Real server (`1.21.11-entity-state`, hurt; sound from `mobs-ai2`): damage event, the
        // death sound, entity event 3, then the pose and health data.
        assert_eq!(
            ids(&out.broadcast)[..4],
            [
                DamageEvent::ID,
                Sound::ID,
                EntityEvent::ID,
                SetEntityData::ID
            ]
        );
        let event = EntityEvent::decode(&out.broadcast[2]).unwrap();
        assert_eq!((event.entity_id, event.status), (id, 3));
        // The real data packet for the dying zombie: index 6 pose serializer 0x14 value 7,
        // index 9 float 0.
        let mut want = Vec::new();
        mako_protocol::codec::write_var_int(&mut want, SetEntityData::ID);
        mako_protocol::codec::write_var_int(&mut want, id);
        want.extend([6, 0x14, 7, 9, 3, 0, 0, 0, 0, 0xff]);
        assert_eq!(out.broadcast[3], want);
        assert!(mobs.get(id).unwrap().is_dead());
        assert!(
            out.drops.iter().all(|drop| drop.stack.count > 0),
            "loot is real stacks"
        );
        assert_eq!(mobs.orb_count(), 1, "one orb of experience");
        // Twenty ticks later: the poof event, then removal.
        let players = [player([0.5, ground, 20.0])];
        let mut later = MobOutput::default();
        for _ in 0..25 {
            fx.tick(&mut mobs, &players, 6000, &mut later);
        }
        let seen = ids(&later.broadcast);
        let poof = seen.iter().position(|id| *id == EntityEvent::ID).unwrap();
        let removal = seen
            .iter()
            .position(|id| *id == RemoveEntities::ID)
            .unwrap();
        assert!(poof < removal);
        assert!(mobs.get(id).is_none());
    }

    #[test]
    fn loot_comes_from_the_wiki_tables() {
        let fx = Fixture::new();
        let mut mobs = quiet();
        let mut got = std::collections::HashMap::<i32, i32>::new();
        for n in 0..40 {
            let (id, _) = mobs.spawn(MobKind::Pig, [f64::from(n), 70.0, 0.5], 0.0);
            let (_, out) = mobs.player_attack(id, attacker(100), 30.0, 1.6, &fx.items);
            for drop in out.drops {
                *got.entry(drop.stack.item_id).or_default() += drop.stack.count;
                assert!((1..=3).contains(&drop.stack.count), "pork 1 to 3");
            }
        }
        let pork = i32::from(fx.items.index("minecraft:porkchop").unwrap());
        assert_eq!(got.keys().copied().collect::<Vec<_>>(), vec![pork]);
    }

    #[test]
    fn experience_needs_a_players_hit_and_burning_cooks_the_meat() {
        let fx = Fixture::new();
        let mut mobs = quiet();
        mobs.spawn(MobKind::Pig, [0.5, 70.0, 0.5], 0.0);
        mobs.spawn(MobKind::Cow, [3.5, 70.0, 0.5], 0.0);
        let mut pig = mobs.list[0].clone();
        pig.burning = 20;
        mobs.drop_loot(&pig, &mut MobOutput::default());
        assert_eq!(mobs.orb_count(), 0, "no player touched it");
        assert_eq!(mobs.pending_loot[0].name, "minecraft:cooked_porkchop");
        let id = mobs.list[1].id;
        mobs.player_attack(id, attacker(100), 30.0, 1.6, &fx.items);
        assert_eq!(mobs.orb_count(), 1);
    }

    #[test]
    fn a_sprinting_hit_knocks_back_further() {
        let fx = Fixture::new();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Cow, [0.5, 70.0, 0.5], 0.0);
        let mut sprint = attacker(100);
        sprint.sprinting = true;
        mobs.player_attack(id, sprint, 4.0, 1.6, &fx.items);
        let mob = mobs.get(id).unwrap();
        assert!((mob.velocity[2] - 0.9).abs() < 1.0e-9, "{:?}", mob.velocity);
    }

    #[test]
    fn a_creeper_swells_near_a_player_then_blows_up() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Creeper, [0.5, ground, 0.5], 0.0);
        mobs.list.iter_mut().find(|m| m.id == id).unwrap().age = TARGET_DELAY;
        // The player stands 2 blocks away, inside the 3 block trigger.
        let players = [player([2.5, ground, 0.5])];
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 6000, &mut out);
        fx.tick(&mut mobs, &players, 6000, &mut out);
        let swell = out
            .broadcast
            .iter()
            .filter(|p| mako_protocol::packet::packet_id(p).ok() == Some(SetEntityData::ID))
            .filter_map(|p| SetEntityData::decode(p).ok())
            .find(|d| d.entries.iter().any(|e| e.index == CREEPER_SWELL_INDEX))
            .expect("the swell flag is sent");
        assert_eq!(swell.entries[0].value, EntityDataValue::Int(1));
        let mut blast = MobOutput::default();
        for _ in 0..40 {
            fx.tick(&mut mobs, &players, 6000, &mut blast);
        }
        assert!(mobs.get(id).is_none(), "gone after the blast");
        let hit = blast
            .hits
            .iter()
            .find(|h| h.damage_type == DAMAGE_EXPLOSION)
            .expect("the player is hurt");
        // Distance to the centre of the player's box (0.9 up) from the creeper's middle (0.85
        // up) is 2.0 blocks; impact 1 - 2/6, damage (i^2 + i)/2 * 7 * 6 + 1, floored.
        let impact: f32 = 1.0 - 2.0 / 6.0;
        let want = ((impact * impact + impact) / 2.0 * 42.0 + 1.0).floor();
        assert!((hit.amount - want).abs() <= 1.0, "{} vs {want}", hit.amount);
        assert!(
            blast
                .blocks
                .iter()
                .any(|(cell, state)| cell[1] == ground as i32 - 1 && *state == AIR),
            "it dug a crater in the ground"
        );
        assert!(ids(&blast.broadcast).contains(&RemoveEntities::ID));
    }

    #[test]
    fn a_creeper_that_loses_the_player_cools_down() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Creeper, [0.5, ground, 0.5], 0.0);
        mobs.list.iter_mut().find(|m| m.id == id).unwrap().age = TARGET_DELAY;
        let near = [player([2.5, ground, 0.5])];
        let mut out = MobOutput::default();
        for _ in 0..10 {
            fx.tick(&mut mobs, &near, 6000, &mut out);
        }
        assert!(mobs.get(id).unwrap().swelling);
        let far = [player([14.5, ground, 0.5])];
        for _ in 0..40 {
            fx.tick(&mut mobs, &far, 6000, &mut out);
        }
        let mob = mobs.get(id).unwrap();
        assert!(!mob.swelling);
        assert_eq!(mob.fuse, 0);
    }

    #[test]
    fn zombies_burn_in_daylight_and_not_at_night() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
        let players = [player([0.5, ground, 60.0])];
        let mut out = MobOutput::default();
        for _ in 0..45 {
            fx.tick(&mut mobs, &players, 6000, &mut out);
        }
        let mob = mobs.get(id).unwrap();
        assert!(mob.burning > 0);
        assert!(mob.health < 20.0, "fire hurts every second");
        let flags = out
            .broadcast
            .iter()
            .filter_map(|p| SetEntityData::decode(p).ok())
            .find(|d| d.entries.iter().any(|e| e.index == FLAGS_INDEX))
            .expect("the on fire flag is sent");
        assert_eq!(flags.entries[0].value, EntityDataValue::Byte(FLAG_ON_FIRE));
        let (night, _) = mobs.spawn(MobKind::Zombie, [4.5, ground, 0.5], 0.0);
        for _ in 0..45 {
            fx.tick(&mut mobs, &players, 18_000, &mut out);
        }
        assert_eq!(mobs.get(night).unwrap().burning, 0);
    }

    #[test]
    fn monsters_spawn_in_the_dark_and_animals_on_grass_by_day() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let players = [player([0.5, ground, 0.5])];
        let mut mobs = Mobs::new(7);
        let mut out = MobOutput::default();
        for _ in 0..2400 {
            fx.tick(&mut mobs, &players, 6000, &mut out);
        }
        assert!(
            mobs.iter().all(|m| !m.kind.hostile()),
            "no monsters in daylight"
        );
        assert!(!mobs.is_empty(), "animals appear on grass");
        // With every chunk already populated only the 400 tick cycle adds animals, up to the
        // cap of ten near the player (a herd of up to four may overshoot it).
        let mut cycle = Mobs::new(8);
        cycle.mark_populated((-40..40).flat_map(|x| (-40..40).map(move |z| (x, z))));
        for _ in 0..4800 {
            fx.tick(&mut cycle, &players, 6000, &mut out);
        }
        assert!(
            !cycle.is_empty() && cycle.len() <= PASSIVE_CAP + 3,
            "{}",
            cycle.len()
        );
        let mut night = Mobs::new(9);
        night.mark_populated((-40..40).flat_map(|x| (-40..40).map(move |z| (x, z))));
        let mut out = MobOutput::default();
        for _ in 0..1200 {
            fx.tick(&mut night, &players, 18_000, &mut out);
        }
        assert!(night.iter().any(|m| m.kind.hostile()), "monsters at night");
        // Every monster appeared at least 24 blocks from the player.
        for payload in &out.broadcast {
            if mako_protocol::packet::packet_id(payload).ok() != Some(SpawnEntity::ID) {
                continue;
            }
            let spawn = SpawnEntity::decode(payload).unwrap();
            let hostile = MobKind::ALL
                .iter()
                .any(|kind| kind.hostile() && kind.kind_id() == spawn.kind);
            if hostile {
                let dx = spawn.position[0] - 0.5;
                let dz = spawn.position[2] - 0.5;
                assert!((dx * dx + dz * dz).sqrt() >= SPAWN_MIN_DISTANCE - 1.0e-9);
            }
        }
    }

    #[test]
    fn a_small_roof_in_daylight_is_too_bright_for_monsters_and_a_closed_room_is_dark() {
        let mut fx = Fixture::new();
        let ground = fx.surface() as i32;
        let mut mobs = quiet();
        let mut ctx = World {
            world: &mut fx.world,
            blocks: &fx.blocks,
            items: &fx.items,
            physics: &fx.physics,
        };
        ctx.world.set_block(8, ground + 3, 8, 1);
        assert!(Mobs::sky_light(&mut ctx, 8, ground, 8) >= 13);
        let at = [8.5, f64::from(ground), 8.5];
        for _ in 0..200 {
            assert!(!mobs.can_spawn(&mut ctx, MobKind::Zombie, at, Some(6000)));
        }
        for dx in -2..=2 {
            for dz in -2..=2 {
                for dy in 0..=3 {
                    let wall = dx == -2 || dx == 2 || dz == -2 || dz == 2 || dy == 3;
                    if wall {
                        ctx.world.set_block(8 + dx, ground + dy, 8 + dz, 1);
                    }
                }
            }
        }
        assert_eq!(Mobs::sky_light(&mut ctx, 8, ground, 8), 0);
        assert!(mobs.can_spawn(&mut ctx, MobKind::Zombie, at, Some(6000)));
    }

    #[test]
    fn a_torch_keeps_monsters_away() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let y = ground as i32;
        for x in (-78..78).step_by(6) {
            for z in (-78..78).step_by(6) {
                fx.world.set_block(x, y, z, 11);
            }
        }
        let players = [player([0.5, ground, 0.5])];
        let mut mobs = Mobs::new(11);
        mobs.mark_populated((-40..40).flat_map(|x| (-40..40).map(move |z| (x, z))));
        let mut out = MobOutput::default();
        for _ in 0..600 {
            fx.tick(&mut mobs, &players, 18_000, &mut out);
        }
        assert!(
            mobs.iter().all(|m| !m.kind.hostile()),
            "light level above 7 everywhere"
        );
    }

    #[test]
    fn mobs_survive_a_save_and_do_not_repopulate_their_chunks() {
        let mut mobs = quiet();
        mobs.mark_populated([(1, 2), (-3, 4)]);
        let (id, _) = mobs.spawn(MobKind::Cow, [3.5, 64.0, 9.5], 90.0);
        mobs.list.iter_mut().find(|m| m.id == id).unwrap().health = 4.0;
        mobs.spawn(MobKind::Zombie, [5.5, 64.0, 9.5], 0.0);
        let saved = mobs.to_saved();
        assert_eq!(saved.mobs.len(), 2);
        assert!(saved.populated.contains(&[-3, 4]) && saved.populated.contains(&[1, 2]));
        let mut back = quiet();
        back.restore(&saved);
        assert_eq!(back.len(), 2);
        let cow = back.iter().find(|m| m.kind == MobKind::Cow).unwrap();
        assert_eq!(cow.position, [3.5, 64.0, 9.5]);
        assert!((cow.health - 4.0).abs() < 1e-6);
        assert_eq!(back.to_saved(), saved);
    }

    #[test]
    fn a_death_orb_carries_the_points() {
        let mut mobs = quiet();
        let packets = mobs.spawn_orb([0.5, 64.0, 0.5], 42);
        assert_eq!(packets.len(), 2, "spawn and value data");
        assert_eq!(mobs.orb_count(), 1);
        assert!(mobs.spawn_orb([0.5, 64.0, 0.5], 0).is_empty());
    }

    // ---- fits against the real 1.21.11 server (`traces/1.21.11-mobs-ai`) ----

    fn trace(name: &str) -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../mako-difftest/traces/1.21.11-mobs-ai")
            .join(name);
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    /// (tick, x, z) of the first entity of `kind` in each tick of a trace, as the real client held it.
    fn real_track(trace: &serde_json::Value, kind: &str) -> Vec<(i64, f64, f64)> {
        trace["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tick| {
                let e = tick["entity_state"]
                    .as_array()?
                    .iter()
                    .find(|e| e["type"] == kind)?;
                Some((
                    tick["tick"].as_i64()?,
                    e["pos"][0].as_f64()?,
                    e["pos"][2].as_f64()?,
                ))
            })
            .collect()
    }

    /// Ticks in which the real server sent a position move for mob entities.
    fn real_move_ticks(trace: &serde_json::Value) -> Vec<i64> {
        let mut out = Vec::new();
        for tick in trace["ticks"].as_array().unwrap() {
            let moved = tick["packets"].as_array().is_some_and(|packets| {
                packets.iter().any(|p| {
                    p["type"] == "recv_move_entity"
                        && (p["class"] == "Pos" || p["class"] == "PosRot")
                })
            });
            if moved {
                out.push(tick["tick"].as_i64().unwrap());
            }
        }
        out
    }

    /// The best distance covered in any window of `window` ticks, per tick.
    fn best_speed(track: &[(i64, f64, f64)], window: usize) -> f64 {
        track
            .windows(window + 1)
            .map(|w| {
                let (a, b) = (w[0], w[window]);
                (b.1 - a.1).hypot(b.2 - a.2) / (b.0 - a.0) as f64
            })
            .fold(0.0, f64::max)
    }

    fn sim_track(
        kind: MobKind,
        at: [f64; 3],
        player_at: [f64; 3],
        ticks: usize,
    ) -> (Vec<(i64, f64, f64)>, Vec<i64>, usize) {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(kind, [at[0], ground, at[2]], 180.0);
        let players = [player([player_at[0], ground, player_at[2]])];
        let mut track = Vec::new();
        let mut moves = Vec::new();
        let mut motions = 0;
        for tick in 0..ticks {
            let mut out = MobOutput::default();
            fx.tick(&mut mobs, &players, 18_000, &mut out);
            let moved = out.broadcast.iter().any(|p| {
                matches!(
                    mako_protocol::packet::packet_id(p),
                    Ok(MoveEntityPos::ID | MoveEntityPosRot::ID)
                )
            });
            if moved {
                moves.push(tick as i64);
                if out
                    .broadcast
                    .iter()
                    .any(|p| mako_protocol::packet::packet_id(p).ok() == Some(SetEntityMotion::ID))
                {
                    motions += 1;
                }
            }
            if let Some(mob) = mobs.get(id) {
                track.push((tick as i64, mob.position[0], mob.position[2]));
            }
        }
        (track, moves, motions)
    }

    /// A zombie beside a player who stands until hit, then flies and slides as the recording
    /// shows (air friction 0.91 for the first 7 ticks, ground friction 0.546 after). Returns the
    /// ticks of the hits, the number of move ticks with a motion packet and the number of move
    /// ticks.
    fn sim_knocked_player(ticks: usize) -> (Vec<i64>, usize, usize, Vec<f64>) {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        mobs.set_difficulty(Difficulty::Normal);
        let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 3.5], 180.0);
        let mut player_z = 0.5;
        let mut velocity = 0.0;
        let mut air = 0u32;
        let (mut hits, mut motions, mut moves, mut zombie) = (Vec::new(), 0, 0, Vec::new());
        for tick in 0..ticks {
            let players = [player([0.5, ground, player_z])];
            let mut out = MobOutput::default();
            fx.tick(&mut mobs, &players, 18_000, &mut out);
            for hit in &out.hits {
                hits.push(tick as i64);
                let dz = player_z - hit.from[2];
                let kb = hit_knockback([0.0, dz.signum()], hit.knockback, air == 0);
                velocity = kb[2];
                air = 7;
            }
            player_z += velocity;
            velocity *= if air > 0 { 0.91 } else { 0.546 };
            air = air.saturating_sub(1);
            if velocity.abs() < 0.003 {
                velocity = 0.0;
            }
            let moved = out.broadcast.iter().any(|p| {
                matches!(
                    mako_protocol::packet::packet_id(p),
                    Ok(MoveEntityPos::ID | MoveEntityPosRot::ID)
                )
            });
            if moved {
                moves += 1;
                if out
                    .broadcast
                    .iter()
                    .any(|p| mako_protocol::packet::packet_id(p).ok() == Some(SetEntityMotion::ID))
                {
                    motions += 1;
                }
            }
            zombie.push(mobs.get(id).map_or(0.0, |m| m.position[2]));
        }
        (hits, motions, moves, zombie)
    }

    #[test]
    fn a_zombie_beside_a_knocked_back_player_cycles_like_the_recording() {
        let real = trace3("01_zombie_beside_still_player.json");
        let mut real_hits = Vec::new();
        let (mut real_moves, mut real_motions) = (0, 0);
        for tick in real["ticks"].as_array().unwrap() {
            let packets = tick["packets"].as_array().cloned().unwrap_or_default();
            let t = tick["tick"].as_i64().unwrap();
            if packets.iter().any(|p| p["type"] == "recv_damage_event") {
                real_hits.push(t);
            }
            if packets.iter().any(|p| p["type"] == "recv_move_entity") && t > 20 {
                real_moves += 1;
                if packets.iter().any(|p| {
                    p["type"] == "recv_set_entity_motion"
                        && !p["wire"].as_str().unwrap().starts_with("01")
                }) {
                    real_motions += 1;
                }
            }
        }
        let (hits, motions, moves, _) = sim_knocked_player(200);
        eprintln!("hits: real {real_hits:?}\n      ours {hits:?}");
        eprintln!(
            "motion packets per move: real {:.2}, ours {:.2}",
            f64::from(real_motions) / f64::from(real_moves),
            motions as f64 / moves as f64
        );
        // The hits come every 20 to 25 ticks in both.
        let gap = |h: &[i64]| (h[3] - h[0]) as f64 / 3.0;
        assert!(
            (gap(&real_hits) - gap(&hits)).abs() < 5.0,
            "{real_hits:?} {hits:?}"
        );
        let real_share = f64::from(real_motions) / f64::from(real_moves);
        assert!((real_share - motions as f64 / moves as f64).abs() < 0.15);
    }

    fn trace3(name: &str) -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../mako-difftest/traces/1.21.11-mobs-ai3")
            .join(name);
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    fn mean_gap(ticks: &[i64]) -> f64 {
        let gaps: Vec<i64> = ticks
            .windows(2)
            .map(|w| w[1] - w[0])
            .filter(|gap| *gap <= 6)
            .collect();
        gaps.iter().sum::<i64>() as f64 / gaps.len() as f64
    }

    #[test]
    fn a_hunting_zombie_walks_and_syncs_like_the_real_one() {
        let real = trace("01_zombie_hunt.json");
        let track = real_track(&real, "minecraft:zombie");
        // Steady approach: from 10 blocks out to 3 blocks out.
        let at = |z: f64| track.iter().find(|t| t.2 <= z).unwrap().0;
        let real_speed = (10.0 - 3.0) / (at(3.0) - at(10.0)) as f64;
        let (sim, moves, motions) =
            sim_track(MobKind::Zombie, [0.5, 0.0, 12.5], [0.5, 0.0, 0.5], 200);
        let sim_at = |z: f64| sim.iter().find(|t| t.2 <= z).unwrap().0;
        let sim_speed = (10.0 - 3.0) / (sim_at(3.0) - sim_at(10.0)) as f64;
        eprintln!("zombie: real {real_speed:.4} b/tick, ours {sim_speed:.4}");
        assert!(
            (sim_speed / real_speed - 1.0).abs() < 0.05,
            "real {real_speed}, ours {sim_speed}"
        );
        let real_gap = mean_gap(&real_move_ticks(&real));
        let sim_gap = mean_gap(&moves);
        eprintln!("zombie sync gap: real {real_gap:.2}, ours {sim_gap:.2}");
        assert!((real_gap - sim_gap).abs() < 0.4, "{real_gap} vs {sim_gap}");
        // Velocity packets ride along with the moves on about 60 % of the real move ticks.
        let real_motion = real["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| {
                t["packets"].as_array().is_some_and(|p| {
                    p.iter().any(|p| p["type"] == "recv_set_entity_motion")
                        && p.iter().any(|p| p["type"] == "recv_move_entity")
                })
            })
            .count() as f64
            / real_move_ticks(&real).len() as f64;
        let sim_motion = motions as f64 / moves.len() as f64;
        eprintln!(
            "zombie velocity packets per move tick: real {real_motion:.2}, ours {sim_motion:.2}"
        );
        // Against a player who never moves our zombie stops at the player and stops sending;
        // the share is fitted with a knocked-back player in
        // `a_zombie_beside_a_knocked_back_player_cycles_like_the_recording`.
        assert!(real_motion > sim_motion);
        // The real zombie visibly stepped 24 ticks after its spawn packet (the client smooths moves).
        let first = sim.iter().find(|t| (t.2 - 12.5).abs() > 0.05).unwrap().0;
        eprintln!("zombie first step: real 24 ticks, ours {first}");
        assert!(
            (21..=28).contains(&first),
            "ours started after {first} ticks"
        );
    }

    #[test]
    fn wandering_animals_walk_at_the_speed_of_the_real_ones() {
        let real = trace("02_animals_wander.json");
        for (kind, name) in [
            (MobKind::Cow, "minecraft:cow"),
            (MobKind::Pig, "minecraft:pig"),
            (MobKind::Sheep, "minecraft:sheep"),
            (MobKind::Chicken, "minecraft:chicken"),
        ] {
            let real_best = best_speed(&real_track(&real, name), 20);
            let (sim, _, _) = sim_track(kind, [0.5, 0.0, 6.0], [0.5, 0.0, 60.0], 1200);
            let sim_best = best_speed(&sim, 20);
            eprintln!("{name}: real best {real_best:.4}, ours {sim_best:.4}");
            assert!(
                (sim_best / real_best - 1.0).abs() < 0.12,
                "{name}: real {real_best}, ours {sim_best}"
            );
        }
    }

    #[test]
    fn a_creeper_swells_and_blows_on_the_real_servers_schedule() {
        // Real run: spawned 5 blocks away on tick 1, swelling from tick 38, gone in tick 68.
        let real = trace("05_creeper_blast.json");
        let mut swell_at = None;
        let mut gone_at = None;
        for tick in real["ticks"].as_array().unwrap() {
            let n = tick["tick"].as_i64().unwrap();
            for p in tick["packets"].as_array().into_iter().flatten() {
                if p["type"] == "recv_set_entity_data"
                    && p["wire"].as_str().unwrap().contains("100101")
                {
                    swell_at.get_or_insert(n);
                }
                if p["type"] == "recv_remove_entities" {
                    gone_at.get_or_insert(n);
                }
            }
        }
        let (real_swell, real_gone) = (swell_at.unwrap(), gone_at.unwrap());
        assert_eq!(real_gone - real_swell, 30, "the fuse of the real server");

        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Creeper, [0.5, ground, 5.5], 180.0);
        let players = [player([0.5, ground, 0.5])];
        let (mut swell, mut gone) = (None, None);
        for tick in 0..120 {
            let mut out = MobOutput::default();
            fx.tick(&mut mobs, &players, 18_000, &mut out);
            for p in &out.broadcast {
                let Ok(id_) = mako_protocol::packet::packet_id(p) else {
                    continue;
                };
                if id_ == SetEntityData::ID
                    && SetEntityData::decode(p).is_ok_and(|d| {
                        d.entries.iter().any(|e| {
                            e.index == CREEPER_SWELL_INDEX && e.value == EntityDataValue::Int(1)
                        })
                    })
                {
                    swell.get_or_insert(tick);
                }
            }
            if gone.is_none() && mobs.get(id).is_none() {
                gone = Some(tick);
            }
        }
        let (swell, gone) = (swell.unwrap(), gone.unwrap());
        eprintln!("creeper: real swell {real_swell} gone {real_gone}; ours {swell} gone {gone}");
        assert_eq!(gone - swell, 30);
        assert!(
            (swell - real_swell).abs() <= 6,
            "swell: real {real_swell}, ours {swell}"
        );
    }

    #[test]
    fn a_hit_cow_runs_at_the_real_panic_pace_and_stops_after_the_last_hit() {
        let real = trace("04_hit_and_panic.json");
        let track = real_track(&real, "minecraft:cow");
        let leg = |track: &[(i64, f64, f64)], from: i64, to: i64| {
            let a = track.iter().find(|t| t.0 >= from).unwrap();
            let b = track.iter().find(|t| t.0 >= to).unwrap();
            (b.1 - a.1).hypot(b.2 - a.2) / (b.0 - a.0) as f64
        };
        // Hit on ticks 21 and 61: ran 30-60, ran again 65-105, still by tick 115.
        let (real_a, real_b, real_rest) = (
            leg(&track, 35, 60),
            leg(&track, 65, 105),
            leg(&track, 111, 121),
        );

        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Cow, [0.5, ground, 4.5], 0.0);
        mobs.list[0].goal = Goal::Idle { ticks: 10_000 };
        let players = [player([0.5, ground, 0.5])];
        let mut sim = Vec::new();
        for tick in 0..130 {
            if tick == 20 || tick == 60 {
                // The real run used a damage command with no reach; stand just behind the cow.
                let behind = mobs.get(id).unwrap().position;
                let swing = Attacker {
                    entity_id: 1,
                    position: [behind[0], ground, behind[2] - 1.0],
                    yaw: 0.0,
                    sprinting: false,
                    falling: false,
                    since_last_attack: 100,
                };
                mobs.player_attack(id, swing, 3.0, 4.0, &fx.items);
            }
            let mut out = MobOutput::default();
            fx.tick(&mut mobs, &players, 6000, &mut out);
            let mob = mobs.get(id).unwrap();
            sim.push((tick, mob.position[0], mob.position[2]));
        }
        let (sim_a, sim_b, sim_rest) = (leg(&sim, 34, 59), leg(&sim, 64, 104), leg(&sim, 110, 120));
        eprintln!(
            "cow panic: real {real_a:.3} {real_b:.3} {real_rest:.3}; ours {sim_a:.3} {sim_b:.3} {sim_rest:.3}"
        );
        assert!((sim_a / real_a - 1.0).abs() < 0.2, "first run");
        assert!((sim_b / real_b - 1.0).abs() < 0.2, "second run");
        assert!(sim_rest < 0.03 && real_rest < 0.03, "still afterwards");
    }

    #[test]
    fn armour_follows_the_wiki_formula() {
        // Full iron (15 points) against 10 damage: 40 % off.
        let iron: f32 = [
            "iron_helmet",
            "iron_chestplate",
            "iron_leggings",
            "iron_boots",
        ]
        .iter()
        .map(|n| armour_piece(n).0)
        .sum();
        assert_eq!(iron, 15.0);
        assert!((armour_reduction(10.0, iron, 0.0) - 6.0).abs() < 1e-5);
        // Full diamond (20 points, toughness 8) against 4 damage: 19/25 off.
        let diamond: (f32, f32) = ["helmet", "chestplate", "leggings", "boots"]
            .iter()
            .map(|p| armour_piece(&format!("minecraft:diamond_{p}")))
            .fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
        assert_eq!(diamond, (20.0, 8.0));
        assert!((armour_reduction(4.0, diamond.0, diamond.1) - 0.96).abs() < 1e-5);
        assert_eq!(armour_reduction(5.0, 0.0, 0.0), 5.0);
        assert!(armour_applies(DAMAGE_MOB_ATTACK) && !armour_applies(DAMAGE_FALL));
    }

    #[test]
    fn difficulty_scales_damage_and_peaceful_clears_monsters() {
        assert_eq!(Difficulty::Easy.scale(3.0), 2.5);
        assert_eq!(Difficulty::Easy.scale(1.0), 1.0);
        assert_eq!(Difficulty::Normal.scale(3.0), 3.0);
        assert_eq!(Difficulty::Hard.scale(3.0), 4.5);
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        mobs.set_difficulty(Difficulty::Peaceful);
        mobs.spawn(MobKind::Zombie, [4.5, ground, 0.5], 0.0);
        let (cow, _) = mobs.spawn(MobKind::Cow, [-4.5, ground, 0.5], 0.0);
        let players = [player([0.5, ground, 0.5])];
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 18_000, &mut out);
        assert_eq!(mobs.len(), 1, "the zombie is gone");
        assert!(mobs.get(cow).is_some(), "animals stay");
    }

    #[test]
    fn a_mob_walks_up_a_slab_and_a_fence_stops_it() {
        let mut fx = Fixture::new();
        let ground = fx.surface() as i32;
        // A slab strip across the way at z = 3, a fence line at z = 8.
        for x in -10..=10 {
            fx.world.set_block(x, ground, 3, 20);
            fx.world.set_block(x, ground, 8, 30);
        }
        let mut mobs = quiet();
        let (zombie, _) = mobs.spawn(MobKind::Zombie, [0.5, f64::from(ground), 0.5], 0.0);
        mobs.list[0].age = TARGET_DELAY;
        let players = [player([0.5, f64::from(ground), 7.0])];
        let mut out = MobOutput::default();
        let mut top = f64::MIN;
        for _ in 0..100 {
            fx.tick(&mut mobs, &players, 18_000, &mut out);
            top = top.max(mobs.get(zombie).unwrap().position[1]);
        }
        let z = mobs.get(zombie).unwrap();
        assert!(
            z.position[2] > 5.5,
            "it crossed the slab strip: z {}",
            z.position[2]
        );
        assert!(
            top < f64::from(ground) + 0.55,
            "it stepped, it did not jump: {top}"
        );
        // The fence is 1.5 high for collisions: a zombie after a player behind it stays in front.
        let players = [player([0.5, f64::from(ground), 12.5])];
        for _ in 0..300 {
            fx.tick(&mut mobs, &players, 18_000, &mut out);
        }
        assert!(
            mobs.get(zombie).unwrap().position[2] < 8.1,
            "the fence held: {:?}",
            mobs.get(zombie).unwrap().position
        );
    }

    #[test]
    fn a_zombie_walks_around_a_wall_to_reach_the_player() {
        let mut fx = Fixture::new();
        let ground = fx.surface() as i32;
        // A 3 high wall across the way, 13 wide.
        for x in -6..=6 {
            for y in 0..3 {
                fx.world.set_block(x, ground + y, 4, 1);
            }
        }
        let mut mobs = quiet();
        let (zombie, _) = mobs.spawn(MobKind::Zombie, [0.5, f64::from(ground), 0.5], 0.0);
        alert(&mut mobs);
        let players = [player([0.5, f64::from(ground), 8.5])];
        let mut out = MobOutput::default();
        let mut crossed = None;
        for tick in 0..500 {
            fx.tick(&mut mobs, &players, 18_000, &mut out);
            if crossed.is_none() && mobs.get(zombie).unwrap().position[2] > 5.0 {
                crossed = Some(tick);
            }
        }
        let tick = crossed.expect("it found the way around the wall");
        eprintln!("zombie got past the wall after {tick} ticks");
        assert!(tick < 400);
    }

    /// A zombie shut in a stone ring with one door, the player outside it. Returns the tick the
    /// door cell was cleared, if it was.
    fn door_run(difficulty: Difficulty, door: u32) -> Option<usize> {
        let mut fx = Fixture::new();
        let ground = fx.surface() as i32;
        for x in -3i32..=3 {
            for z in -3i32..=3 {
                if x.abs() == 3 || z.abs() == 3 {
                    for y in 0..3 {
                        fx.world.set_block(x, ground + y, z, 1);
                    }
                }
            }
        }
        fx.world.set_block(0, ground, 3, door);
        fx.world.set_block(0, ground + 1, 3, door);
        let mut mobs = quiet();
        mobs.set_difficulty(difficulty);
        // Ten zombies: one in ten can break doors.
        for _ in 0..10 {
            mobs.spawn(MobKind::Zombie, [0.5, f64::from(ground), 0.5], 0.0);
        }
        alert(&mut mobs);
        let players = [player([0.5, f64::from(ground), 8.5])];
        for tick in 0..700 {
            let mut out = MobOutput::default();
            fx.tick(&mut mobs, &players, 18_000, &mut out);
            for (cell, state) in out.blocks {
                fx.world.set_block(cell[0], cell[1], cell[2], state);
            }
            if fx.world.block(0, ground, 3) == Some(0) {
                return Some(tick);
            }
        }
        None
    }

    #[test]
    fn a_zombie_breaks_a_wooden_door_only_on_hard() {
        let tick = door_run(Difficulty::Hard, 40).expect("a Hard zombie breaks the door");
        assert!(tick >= 200, "it takes a while: {tick}");
        assert!(door_run(Difficulty::Normal, 40).is_none());
        assert!(door_run(Difficulty::Hard, 41).is_none(), "iron holds");
    }

    #[test]
    fn a_zombie_walks_up_a_ladder_to_a_player_on_a_ledge() {
        let mut fx = Fixture::new();
        let ground = fx.surface() as i32;
        for x in -2..=2 {
            for z in 3..=5 {
                for y in 0..6 {
                    fx.world.set_block(x, ground + y, z, 1);
                }
            }
        }
        for y in 0..6 {
            fx.world.set_block(0, ground + y, 2, 50);
        }
        let mut mobs = quiet();
        let (zombie, _) = mobs.spawn(MobKind::Zombie, [0.5, f64::from(ground), 0.5], 0.0);
        alert(&mut mobs);
        let players = [player([0.5, f64::from(ground + 6), 4.5])];
        let mut top = None;
        for tick in 0..300 {
            let mut out = MobOutput::default();
            fx.tick(&mut mobs, &players, 18_000, &mut out);
            if top.is_none() && mobs.get(zombie).unwrap().position[1] >= f64::from(ground + 6) - 0.1
            {
                top = Some(tick);
            }
        }
        let tick = top.expect("it climbed the ladder");
        eprintln!("zombie reached the ledge after {tick} ticks");
        assert!(tick < 200);
    }

    fn trace2(name: &str) -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../mako-difftest/traces/1.21.11-mobs-ai2")
            .join(name);
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    /// Ticks of the real run in which the sound `id` was sent.
    fn real_sound_ticks(trace: &serde_json::Value, id: i32) -> Vec<i64> {
        let mut out = Vec::new();
        for tick in trace["ticks"].as_array().unwrap() {
            for p in tick["packets"].as_array().into_iter().flatten() {
                if p["type"] != "recv_sound" {
                    continue;
                }
                let wire = p["wire"].as_str().unwrap();
                let bytes: Vec<u8> = (0..wire.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&wire[i..i + 2], 16).unwrap())
                    .collect();
                let mut payload = vec![Sound::ID as u8];
                payload.extend(bytes);
                if let Ok(sound) = Sound::decode(&payload)
                    && sound.sound == SoundHolder::Registry(id)
                {
                    out.push(tick["tick"].as_i64().unwrap());
                }
            }
        }
        out
    }

    /// Ticks of a simulated run in which the sound `id` was sent.
    fn sim_sound_ticks(
        kind: MobKind,
        at: [f64; 3],
        player_at: [f64; 3],
        id: i32,
        ticks: usize,
    ) -> Vec<i64> {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        mobs.spawn(kind, [at[0], ground, at[2]], 180.0);
        let players = [player([player_at[0], ground, player_at[2]])];
        let mut found = Vec::new();
        for tick in 0..ticks {
            let mut out = MobOutput::default();
            fx.tick(&mut mobs, &players, 18_000, &mut out);
            for p in &out.broadcast {
                if mako_protocol::packet::packet_id(p).ok() == Some(Sound::ID)
                    && Sound::decode(p).is_ok_and(|s| s.sound == SoundHolder::Registry(id))
                {
                    found.push(tick as i64);
                }
            }
        }
        found
    }

    #[test]
    fn footsteps_and_arrows_follow_the_real_servers_sound_timing() {
        // Zombie footsteps while it walks up to the player (real: 36 to 122, 14.4 ticks apart).
        let real = real_sound_ticks(&trace2("02_sounds_zombie.json"), snd::ZOMBIE_STEP);
        let real_walk: Vec<i64> = real.iter().copied().filter(|t| *t < 130).collect();
        let sim = sim_sound_ticks(
            MobKind::Zombie,
            [0.5, 0.0, 12.5],
            [0.5, 0.0, 0.5],
            snd::ZOMBIE_STEP,
            130,
        );
        let gap = |t: &[i64]| (t[t.len() - 1] - t[0]) as f64 / (t.len() - 1) as f64;
        eprintln!(
            "zombie step gap: real {:.1}, ours {:.1}",
            gap(&real_walk),
            gap(&sim)
        );
        assert!((gap(&sim) / gap(&real_walk) - 1.0).abs() < 0.1);
        // A skeleton with a bow shoots every 60 ticks, the first at 23.
        let real = real_sound_ticks(&trace2("04_sounds_skeleton.json"), snd::SKELETON_SHOOT);
        let sim = sim_sound_ticks(
            MobKind::Skeleton,
            [0.5, 0.0, 12.5],
            [0.5, 0.0, 0.5],
            snd::SKELETON_SHOOT,
            300,
        );
        eprintln!("skeleton shots: real {real:?}, ours {sim:?}");
        assert!(sim.windows(2).all(|w| (58..=62).contains(&(w[1] - w[0]))));
        assert!((sim[0] - real[0]).abs() <= 3);
        assert_eq!(sim.len(), real.len());
    }

    #[test]
    fn a_melee_hit_pushes_the_player_as_the_zombie_recording_shows() {
        // Recorded: zombie at z 2.09, player at 0.5 on the ground, strength 0.4.
        let kb = hit_knockback([0.0, -1.0], 0.4, true);
        assert!(kb[0].abs() < 1e-9);
        assert!((kb[1] - 0.275_16).abs() < 2e-4, "{kb:?}");
        assert!((kb[2] + 0.2184).abs() < 1e-4, "{kb:?}");
    }

    #[test]
    fn blast_knockback_matches_the_recorded_explosion_packet() {
        // Real run: creeper at z 3.3017, player at z 0.5 (eyes 1.62 up); the packet said
        // (0, 0.26682, -0.46146) for the impact 1 - 2.8017 / 6.
        let impact = 1.0 - 2.8017 / 6.0;
        let kb = blast_knockback([0.5, 5.62, 0.5], [0.5, 4.0, 3.3017], impact);
        assert!(kb[0].abs() < 1e-9);
        assert!((kb[1] - 0.266_819).abs() < 2e-3, "{kb:?}");
        assert!((kb[2] + 0.461_456).abs() < 2e-3, "{kb:?}");
    }

    #[test]
    fn far_mobs_vanish_and_a_hit_mob_stays() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (a, _) = mobs.spawn(MobKind::Zombie, [200.5, ground, 0.5], 0.0);
        let players = [player([0.5, ground, 0.5])];
        let mut out = MobOutput::default();
        fx.tick(&mut mobs, &players, 6000, &mut out);
        assert!(mobs.get(a).is_none());
        assert!(ids(&out.broadcast).contains(&RemoveEntities::ID));
    }

    #[test]
    fn far_animals_stay_and_an_idle_monster_leaves_in_time() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (pig, _) = mobs.spawn(MobKind::Pig, [200.5, ground, 0.5], 0.0);
        let (zombie, _) = mobs.spawn(MobKind::Zombie, [60.5, ground, 0.5], 0.0);
        let players = [player([0.5, ground, 0.5])];
        let mut out = MobOutput::default();
        for _ in 0..500 {
            fx.tick(&mut mobs, &players, 18_000, &mut out);
        }
        assert!(mobs.get(zombie).is_some(), "not idle long enough");
        for _ in 0..8000 {
            fx.tick(&mut mobs, &players, 18_000, &mut out);
        }
        assert!(mobs.get(zombie).is_none());
        assert!(mobs.get(pig).is_some());
    }

    #[test]
    fn a_skeleton_shoots_arrows_that_hurt() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        mobs.spawn(MobKind::Skeleton, [0.5, ground, 0.5], 0.0);
        let players = [player([0.5, ground, 7.5])];
        let mut out = MobOutput::default();
        for _ in 0..200 {
            fx.tick(&mut mobs, &players, 18_000, &mut out);
        }
        let arrows: Vec<_> = out
            .broadcast
            .iter()
            .filter(|p| mako_protocol::packet::packet_id(p).ok() == Some(SpawnEntity::ID))
            .filter_map(|p| SpawnEntity::decode(p).ok())
            .filter(|s| s.kind == ARROW_KIND)
            .collect();
        assert!(!arrows.is_empty(), "arrows were shot");
        assert!(
            out.hits
                .iter()
                .any(|h| h.damage_type == DAMAGE_MOB_PROJECTILE && h.amount >= 3.0),
            "at least one arrow hit: {:?}",
            out.hits
        );
    }

    #[test]
    fn orbs_fly_to_the_player_and_give_experience() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
        let mut swing = attacker(100);
        swing.position[1] = ground;
        mobs.player_attack(id, swing, 30.0, 1.6, &fx.items);
        assert_eq!(mobs.orb_count(), 1);
        let players = [player([4.5, ground, 0.5])];
        let mut out = MobOutput::default();
        for _ in 0..80 {
            fx.tick(&mut mobs, &players, 6000, &mut out);
        }
        assert_eq!(out.experience, vec![(1, 5)], "a zombie is worth 5 points");
        assert_eq!(mobs.orb_count(), 0);
        assert!(ids(&out.broadcast).contains(&TakeItemEntity::ID));
    }

    #[test]
    fn the_blast_resistance_table_spares_bedrock_and_water() {
        assert!(blast_resistance(Some("bedrock")) > 1.0e6);
        assert_eq!(blast_resistance(Some("dirt")), 0.5);
        assert_eq!(blast_resistance(Some("stone")), 6.0);
    }

    #[test]
    fn night_runs_from_13000_to_23000() {
        assert!(!is_night(12_999));
        assert!(is_night(13_000));
        assert!(is_night(22_999));
        assert!(!is_night(23_000));
        assert!(is_night(24_000 * 3 + 15_000));
    }

    fn trace_ticks(dir: &str, name: &str) -> Vec<serde_json::Value> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../mako-difftest/traces")
            .join(dir)
            .join(name);
        let trace: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        trace["ticks"].as_array().unwrap().clone()
    }

    /// (tick, value) of every data entry with `index` (a byte entry) the server sent.
    fn real_bytes(ticks: &[serde_json::Value], index: u8) -> Vec<(i64, u8)> {
        let mut out = Vec::new();
        for tick in ticks {
            for p in tick["packets"].as_array().into_iter().flatten() {
                let wire = p["wire"].as_str().unwrap_or_default();
                if p["type"] != "recv_set_entity_data" {
                    continue;
                }
                let bytes: Vec<u8> = (0..wire.len() / 2)
                    .map(|i| u8::from_str_radix(&wire[i * 2..i * 2 + 2], 16).unwrap())
                    .collect();
                // Entity id, then (index, serializer 0 = byte, value) until 0xff.
                let mut at = 1;
                while at + 2 < bytes.len() && bytes[at + 1] == 0 {
                    if bytes[at] == index {
                        out.push((tick["tick"].as_i64().unwrap(), bytes[at + 2]));
                    }
                    at += 3;
                }
            }
        }
        out
    }

    /// (tick, value) of every byte entry with `index` in `payloads` of the given tick.
    fn sent_bytes(payloads: &[Vec<u8>], index: u8, tick: i64, out: &mut Vec<(i64, u8)>) {
        for payload in payloads {
            if mako_protocol::packet::packet_id(payload).ok() != Some(SetEntityData::ID) {
                continue;
            }
            for entry in SetEntityData::decode(payload).unwrap().entries {
                if entry.index == index
                    && let EntityDataValue::Byte(value) = entry.value
                {
                    out.push((tick, value as u8));
                }
            }
        }
    }

    #[test]
    fn a_skeleton_holds_draws_and_circles_like_the_real_one() {
        let real = trace_ticks("1.21.11-mobs-ai2", "01_skeleton_bow.json");
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Skeleton, [0.5, ground, 12.5], 180.0);
        let players = [player([0.5, ground, 0.5])];
        let (mut using, mut aggressive, mut arrows) = (Vec::new(), Vec::new(), Vec::new());
        let mut equipment = None;
        let mut track = Vec::new();
        for tick in 1..=200 {
            let mut out = MobOutput::default();
            fx.tick(&mut mobs, &players, 18_000, &mut out);
            sent_bytes(&out.broadcast, LIVING_FLAGS_INDEX, tick, &mut using);
            sent_bytes(&out.broadcast, MOB_FLAGS_INDEX, tick, &mut aggressive);
            for payload in &out.broadcast {
                match mako_protocol::packet::packet_id(payload) {
                    Ok(SetEquipment::ID) => equipment = Some(payload.clone()),
                    Ok(SpawnEntity::ID) => arrows.push(tick),
                    _ => {}
                }
            }
            let mob = mobs.get(id).unwrap();
            track.push((tick, mob.position[0], mob.position[2]));
        }
        // The recorded packet after its entity id: main hand, one bow (item 894 there, the test
        // registry's own id here), no components.
        let payload = equipment.expect("the bow is shown");
        let bow = u8::try_from(fx.items.index("minecraft:bow").unwrap()).unwrap();
        assert!(bow < 0x80);
        assert_eq!(payload[payload.len() - 5..], [0, 1, bow, 0, 0]);
        let recorded = real
            .iter()
            .flat_map(|t| t["packets"].as_array().cloned().unwrap_or_default())
            .find(|p| p["type"] == "recv_set_equipment")
            .unwrap();
        assert!(recorded["wire"].as_str().unwrap().ends_with("0001fe060000"));
        let real_using: Vec<(i64, u8)> = real_bytes(&real, LIVING_FLAGS_INDEX)
            .into_iter()
            .filter(|(t, _)| *t <= 200)
            .collect();
        eprintln!("using: real {real_using:?}\n       ours {using:?}\narrows {arrows:?}");
        assert_eq!(using.len(), real_using.len());
        for (ours, theirs) in using.iter().zip(&real_using) {
            assert_eq!(ours.1, theirs.1);
            assert!((ours.0 - theirs.0).abs() <= 2, "{ours:?} {theirs:?}");
        }
        assert_eq!(aggressive.first().map(|a| a.1), Some(MOB_AGGRESSIVE as u8));
        assert_eq!(aggressive.len(), 1);
        assert_eq!(arrows.len(), 3);
        assert!((arrows[0] - 21).abs() <= 2 && (arrows[1] - arrows[0]) == 60);
        // It walks for a second, then circles at the recorded pace (0.097 blocks a tick).
        let speed = best_speed(&track[29..60], 5);
        assert!((speed / 0.097 - 1.0).abs() < 0.15, "{speed}");
    }

    #[test]
    fn a_zombie_raises_its_arms_on_the_way_and_drops_them_at_the_first_hit() {
        let real = real_bytes(
            &trace_ticks("1.21.11-mobs-ai", "01_zombie_hunt.json"),
            MOB_FLAGS_INDEX,
        );
        let raised = real.iter().find(|r| r.1 == 4).unwrap().0;
        let dropped = real.iter().find(|r| r.1 == 0 && r.0 > raised).unwrap().0;
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        mobs.spawn(MobKind::Zombie, [0.5, ground, 12.5], 180.0);
        let players = [player([0.5, ground, 0.5])];
        let mut ours = Vec::new();
        let mut first_hit = 0;
        for tick in 1..=300 {
            let mut out = MobOutput::default();
            fx.tick(&mut mobs, &players, 18_000, &mut out);
            sent_bytes(&out.broadcast, MOB_FLAGS_INDEX, tick, &mut ours);
            if first_hit == 0 && !out.hits.is_empty() {
                first_hit = tick;
            }
        }
        eprintln!("arms: real up {raised} down {dropped}; ours {ours:?}, hit {first_hit}");
        assert_eq!(ours.len(), 2, "{ours:?}");
        assert!(ours[0].1 == 4 && (ours[0].0 - raised).abs() <= 5);
        assert_eq!(ours[1], (first_hit, 0));
    }

    fn husbandry_wire(name: &str, packet: &str) -> Vec<(i64, String)> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../mako-difftest/traces/1.21.11-mobs-husbandry")
            .join(name);
        let trace: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        trace["traffic"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["name"] == packet)
            .map(|t| {
                (
                    t["tick"].as_i64().unwrap(),
                    t["wire"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn holding(at: [f64; 3], item: &str, items: &ItemRegistry) -> PlayerRef {
        PlayerRef {
            held: [i32::from(items.index(item).unwrap()), 0],
            ..player(at)
        }
    }

    #[test]
    fn shearing_a_sheep_sends_what_the_real_server_sends() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Sheep, [0.5, ground, 2.5], 0.0);
        mobs.list[0].farm.colour = 14;
        let mut out = MobOutput::default();
        assert_eq!(
            mobs.use_item(id, "minecraft:shears", &mut out),
            ItemUse::Wore
        );
        let data = out
            .broadcast
            .iter()
            .find(|p| mako_protocol::packet::packet_id(p).ok() == Some(SetEntityData::ID))
            .unwrap();
        // Index 17, a byte: sheared and red, as recorded.
        let recorded = husbandry_wire("01_shear.json", "minecraft:set_entity_data");
        let tail = hex(&data[data.len() - 4..]);
        assert_eq!(tail, "11001eff");
        assert!(recorded.iter().any(|(_, wire)| wire.ends_with(&tail)));
        assert!((1..=3).contains(&mobs.pending_loot.len()));
        assert!(
            mobs.pending_loot
                .iter()
                .all(|loot| loot.name == "minecraft:red_wool" && loot.count == 1)
        );
        let mut again = MobOutput::default();
        assert_eq!(
            mobs.use_item(id, "minecraft:shears", &mut again),
            ItemUse::Nothing
        );
        assert!(again.broadcast.is_empty());
    }

    #[test]
    fn two_fed_cows_court_and_have_a_calf_like_the_real_ones() {
        let hearts = husbandry_wire("03_breed.json", "minecraft:entity_event");
        let fed: Vec<i64> = hearts
            .iter()
            .filter(|(_, wire)| wire.ends_with("12"))
            .map(|(tick, _)| *tick)
            .collect();
        let real = fed[2] - fed[1];
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (a, _) = mobs.spawn(MobKind::Cow, [-0.3, ground, 2.3], 0.0);
        let (b, _) = mobs.spawn(MobKind::Cow, [1.3, ground, 2.3], 0.0);
        let players = [player([0.5, ground, 0.5])];
        let mut out = MobOutput::default();
        assert_eq!(
            mobs.use_item(a, "minecraft:wheat", &mut out),
            ItemUse::Eaten
        );
        assert_eq!(
            mobs.use_item(a, "minecraft:wheat", &mut out),
            ItemUse::Nothing
        );
        assert_eq!(
            mobs.use_item(b, "minecraft:wheat", &mut out),
            ItemUse::Eaten
        );
        let born = (1..200)
            .find(|_| {
                fx.tick(&mut mobs, &players, 6000, &mut out);
                mobs.len() == 3
            })
            .expect("a calf");
        assert!((born - real).abs() <= 3, "{born} vs {real}");
        let calf = mobs.iter().find(|m| m.id != a && m.id != b).unwrap();
        assert_eq!(calf.size(), (0.45, 0.7));
        assert_eq!(mobs.orb_count(), 1);
        assert_eq!(
            mobs.use_item(a, "minecraft:wheat", &mut MobOutput::default()),
            ItemUse::Nothing,
            "parents wait five minutes"
        );
    }

    #[test]
    fn a_cow_follows_wheat_and_stops_short_of_the_player() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Cow, [0.5, ground, 8.5], 0.0);
        let players = [holding([0.5, ground, 0.5], "minecraft:wheat", &fx.items)];
        let mut out = MobOutput::default();
        for _ in 0..300 {
            fx.tick(&mut mobs, &players, 6000, &mut out);
        }
        let z = mobs.get(id).unwrap().position[2];
        assert!((1.5..=3.2).contains(&z), "{z}");
    }

    #[test]
    fn a_calf_walks_after_a_grown_cow() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        mobs.spawn(MobKind::Cow, [0.5, ground, 0.5], 0.0);
        let (calf, _) = mobs.spawn(MobKind::Cow, [0.5, ground, 7.5], 0.0);
        mobs.list[1].farm = Husbandry::wild(0, true);
        let players = [player([20.5, ground, 0.5])];
        let mut out = MobOutput::default();
        let mut closest = f64::MAX;
        for _ in 0..100 {
            fx.tick(&mut mobs, &players, 6000, &mut out);
            let adult = mobs.iter().find(|m| m.id != calf).unwrap().position;
            let young = mobs.get(calf).unwrap().position;
            closest = closest.min((adult[0] - young[0]).hypot(adult[2] - young[2]));
        }
        assert!(closest < 3.5, "{closest}");
    }

    #[test]
    fn hens_lay_and_cows_give_milk() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (hen, _) = mobs.spawn(MobKind::Chicken, [0.5, ground, 0.5], 0.0);
        let (cow, _) = mobs.spawn(MobKind::Cow, [4.5, ground, 0.5], 0.0);
        let players = [player([0.5, ground, 3.5])];
        let egg = i32::from(fx.items.index("minecraft:egg").unwrap());
        let mut out = MobOutput::default();
        for _ in 0..12_001 {
            fx.tick(&mut mobs, &players, 6000, &mut out);
        }
        assert!(out.drops.iter().any(|drop| drop.stack.item_id == egg));
        let mut milk = MobOutput::default();
        assert_eq!(
            mobs.use_item(cow, "minecraft:bucket", &mut milk),
            ItemUse::Milked
        );
        assert_eq!(
            mobs.use_item(hen, "minecraft:bucket", &mut milk),
            ItemUse::Nothing
        );
    }

    #[test]
    fn dyes_colour_sheep_and_mix_in_lambs() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Sheep, [0.5, ground, 0.5], 0.0);
        let mut out = MobOutput::default();
        assert_eq!(
            mobs.use_item(id, "minecraft:blue_dye", &mut out),
            ItemUse::Eaten
        );
        assert_eq!(mobs.list[0].farm.colour, 11);
        assert_eq!(
            mobs.use_item(id, "minecraft:blue_dye", &mut out),
            ItemUse::Nothing
        );
        mobs.list[0].farm.sheared = true;
        assert_eq!(
            mobs.use_item(id, "minecraft:red_dye", &mut out),
            ItemUse::Nothing,
            "a sheared sheep takes no dye"
        );
        assert_eq!(mobs.list[0].farm.colour, 11);
        assert_eq!(Husbandry::lamb_colour(11, 14, true), 10);
        assert_eq!(Husbandry::lamb_colour(14, 0, false), 6);
        assert_eq!(Husbandry::lamb_colour(12, 5, false), 5);
    }

    #[test]
    fn a_spider_climbs_a_wall_to_get_to_the_player() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        for x in -6..=6 {
            for y in 0..4 {
                fx.world.set_block(x, ground as i32 + y, 4, 1);
            }
        }
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Spider, [0.5, ground, 0.5], 0.0);
        alert(&mut mobs);
        let players = [player([0.5, ground, 9.5])];
        let (mut highest, mut flags) = (ground, Vec::new());
        for tick in 0..200 {
            let mut out = MobOutput::default();
            fx.tick(&mut mobs, &players, 18_000, &mut out);
            sent_bytes(&out.broadcast, SPIDER_FLAGS_INDEX, tick, &mut flags);
            highest = highest.max(mobs.get(id).unwrap().position[1]);
        }
        assert!(highest >= ground + 4.0, "{highest}");
        assert!(mobs.get(id).unwrap().position[2] > 5.0, "over the wall");
        assert_eq!(flags.first().map(|f| f.1), Some(1));
        assert_eq!(flags.last().map(|f| f.1), Some(0));
    }

    #[test]
    fn a_spider_leaps_from_a_few_blocks_and_bites_only_up_close() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Spider, [0.5, ground, 0.5], 0.0);
        let players = [player([0.5, ground, 8.5])];
        let mut highest = ground;
        for _ in 0..200 {
            let mut out = MobOutput::default();
            fx.tick(&mut mobs, &players, 18_000, &mut out);
            let mob = mobs.get(id).unwrap();
            highest = highest.max(mob.position[1]);
            if !out.hits.is_empty() {
                assert!((players[0].position[2] - mob.position[2]).abs() < 1.83);
            }
        }
        assert!(highest > ground + 0.5, "it leapt: {highest}");
    }

    #[test]
    fn a_spider_leaves_you_alone_in_the_light_until_hit() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (id, _) = mobs.spawn(MobKind::Spider, [0.5, ground, 0.5], 0.0);
        let players = [player([0.5, ground, 8.5])];
        let mut out = MobOutput::default();
        for _ in 0..100 {
            fx.tick(&mut mobs, &players, 6_000, &mut out);
        }
        assert_eq!(mobs.list[0].target, None, "daylight");
        let mut close = attacker(100);
        close.position = mobs.get(id).unwrap().position;
        let (hit, _) = mobs.player_attack(id, close, 1.0, 4.0, &fx.items);
        assert!(hit);
        for _ in 0..40 {
            fx.tick(&mut mobs, &players, 6_000, &mut out);
        }
        assert_eq!(mobs.list[0].target, Some(1));
    }

    #[test]
    fn a_zombie_forgets_a_player_it_cannot_see_after_three_seconds() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
        let players = [player([0.5, ground, 20.5])];
        let mut out = MobOutput::default();
        for _ in 0..40 {
            fx.tick(&mut mobs, &players, 18_000, &mut out);
        }
        assert_eq!(mobs.list[0].target, Some(1));
        let [x, _, z] = mobs.list[0].position.map(|v| v.floor() as i32);
        // A closed box round the zombie.
        for dx in -2i32..=2 {
            for dz in -2i32..=2 {
                if dx.abs() == 2 || dz.abs() == 2 {
                    for y in 0..3 {
                        fx.world.set_block(x + dx, ground as i32 + y, z + dz, 1);
                    }
                }
            }
        }
        for _ in 0..40 {
            fx.tick(&mut mobs, &players, 18_000, &mut out);
        }
        assert_eq!(mobs.list[0].target, Some(1), "still after it");
        for _ in 0..40 {
            fx.tick(&mut mobs, &players, 18_000, &mut out);
        }
        assert_eq!(mobs.list[0].target, None);
    }

    #[test]
    fn hitting_one_zombie_brings_the_others() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        let (hit, _) = mobs.spawn(MobKind::Zombie, [0.5, ground, 0.5], 0.0);
        mobs.spawn(MobKind::Zombie, [20.5, ground, 0.5], 0.0);
        mobs.spawn(MobKind::Skeleton, [8.5, ground, 0.5], 0.0);
        mobs.spawn(MobKind::Zombie, [50.5, ground, 0.5], 0.0);
        let mut close = attacker(100);
        close.position = [0.5, ground, 2.5];
        assert!(mobs.player_attack(hit, close, 1.0, 4.0, &fx.items).0);
        let targets: Vec<bool> = mobs.iter().map(|m| m.target.is_some()).collect();
        assert_eq!(targets, [true, true, false, false]);
    }

    #[test]
    fn a_blast_sends_animals_running() {
        let mut fx = Fixture::new();
        let ground = fx.surface();
        let mut mobs = quiet();
        mobs.spawn(MobKind::Cow, [0.5, ground, 0.5], 0.0);
        let mut cow = std::mem::replace(
            &mut mobs.list[0],
            Mob::new(0, MobKind::Pig, [0.0; 3], 0.0, 1),
        );
        let mut out = MobOutput::default();
        mobs.damage_mob(&mut cow, 2.0, DAMAGE_EXPLOSION, Some(7), None, &mut out);
        assert!(cow.is_panicking());
        assert_eq!(cow.target, None);
    }
}
