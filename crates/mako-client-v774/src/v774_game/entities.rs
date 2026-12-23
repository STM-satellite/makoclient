//! v774 entity presentation: turns the tracked entity store into mesh vertices
//! for the shared entity pass, with vanilla-style motion smoothing, texture
//! cell management and skin loading the way the 1.8.9 path loads skins.

mod armour;
mod dropped;
mod end_crystal;
pub(crate) mod falling;
mod hanging;
mod passive;
pub(crate) mod projectiles;
mod trims;
pub(super) mod vehicles;
mod worn_head;

use crate::v774_displays::Placement;
use crate::v774_hand::{hand_model, is_spear};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use glam::{DVec3, Mat4, Vec3};
use mako_assets::{HeldSprite, Image, MAX_TEXTURE_BYTES, player_cape, player_skin};
use mako_auth::{Auth, Endpoints, texture_hash};
use mako_protocol::play::players::parse_textures;
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound::SpawnEntity;
use mako_protocol::v774::login::ProfileProperty;
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::slot::DataComponent;
use mako_protocol::v774::slot::ProfileKind;
use mako_protocol::v774::slot::Slot;
use mako_render::v774::{
    ARMOUR_TEX_SIZE, ArmourPiece, DEFAULT_STAND_POSES, EntityMeshV774, FLAME_TEX_SIZE, GlowKind,
    MAX_PARTS, MOB_MODELS, MobModel, MobPose, PartAnim, PiglinArms, SHEET_SLOTS, SOLID_ALPHA,
    VILLAGER_TEX_SIZE, fire_immune, flame_quads, glide, mob_model, villager_layer_quads,
};
use mako_render::{Camera, Frustum};
use mako_world::SkinModel;
use mako_world_v774::display;
use mako_world_v774::sizes::entity_size;
use mako_world_v774::{EntityStore, MotionEvent, MotionRules, Motions, World, motion_rules};
use rustc_hash::FxHashMap;

use crate::skins::cache_dir;

pub use armour::armour_textures;
use dropped::{DroppedItems, ITEM_ENTITY, ItemLook, MAIN_HAND, OFF_HAND, stack_of};
use hanging::{Hanging, Kind};

pub use end_crystal::{beam_slot, beam_texture, crystal_texture};
use mako_physics_v774::{CollisionWorld, baby_metadata};
use projectiles::{PROJECTILE_TEXTURES, Projectiles, thrown_item, thrown_matrix};

pub const SKIN_RING_SLOTS: usize = 32;
const EXTRA_SKIN_CELLS_LOW: usize = 12;
const EXTRA_SKIN_CELLS_HIGH: usize = 14;
const SKIN_CELLS: usize = SKIN_RING_SLOTS + EXTRA_SKIN_CELLS_LOW + EXTRA_SKIN_CELLS_HIGH;
/// A cell looked up in this many of the last drawn frames is still on screen.
const SKIN_KEEP_FRAMES: u64 = 3;
const MAX_KNOWN_FACES: usize = 1024;
const CULL_HALF: f32 = 1.5;
const CULL_BELOW: f32 = 1.0;
const CULL_ABOVE: f32 = 3.0;
const DISTANCE_MARGIN: f32 = 16.0;
const MAX_LOADED_SKINS: usize = 256;
const MAX_PARSED_SKINS: usize = 1024;
/// How far the leather overlay and the trim stand off their armour, in model pixels. A piece's
/// boxes overlap in one plane (the leggings' waist and legs), where rounding decides between them;
/// without this a leg's plain armour covers the trim of the waist (real frames, run 51050061287).
/// The glint is laid on each layer, since it covers only the depth it is drawn at.
const ARMOUR_OVERLAY_GROW: f32 = 0.01;
const ARMOUR_TRIM_GROW: f32 = 0.02;

/// Half the size of the box that culls a projectile: a trident's pole reaches
/// 1.7 blocks behind its position.
const PROJECTILE_CULL: f32 = 2.0;
/// Half the size of the box that culls a painting, frame or orb: a 4 x 4
/// painting reaches 2 blocks from its centre.
const HANGING_CULL: f32 = 2.5;
const END_CRYSTAL: &str = "minecraft:end_crystal";
/// Margin of the box that culls a crystal, its plate and the top of its beam.
const CRYSTAL_CULL: f32 = 3.0;

pub const ALEX_TEXTURE: &str = "assets/minecraft/textures/entity/player/slim/alex.png";

fn overlay_count() -> u16 {
    MOB_MODELS
        .iter()
        .filter(|m| m.overlay_texture.is_some())
        .count() as u16
}

/// The biome type, profession and level of a villager or zombie villager, plains and no
/// profession when the server sent none.
fn villager_data(entity: &mako_world_v774::Entity) -> (i32, i32, i32) {
    entity
        .metadata
        .values()
        .find_map(|value| match value {
            EntityDataValue::VillagerData {
                kind,
                profession,
                level,
            } => Some((*kind, *profession, *level)),
            _ => None,
        })
        .unwrap_or((VILLAGER_PLAINS_INDEX as i32, 0, 1))
}

/// The warden's spot layers swap between light and dark with this angle per tick (a 63 tick
/// cycle, read off the real client's frames in `warden_pulse`) and layer 0 peaks at this age.
const SPOT_RATE: f32 = 0.1;
const SPOT_PEAK_AGE: f32 = 44.5;
const SPOT_FLOOR: f32 = 0.01;
const SPOT_SWING: f32 = 0.05;
const SPOT_IDLE: f32 = 0.02;
/// The heart flashes at this age and every `HEART_PERIOD` ticks after, fading out linearly over
/// `HEART_FADE` ticks (measured on the real client).
const HEART_BEAT_AGE: f32 = 4.15;
/// How far a rider's body may turn from its mount, in degrees: swept 45 to 135 in steps of 15
/// against the real rider frames (mean region diff 7.82, 7.83, 7.84, 7.66, 7.53, 7.60, 7.73).
const RIDER_YAW_LIMIT: f32 = 105.0;

const HEART_PERIOD: f32 = 40.0;
const HEART_FADE: f32 = 10.0;

/// The opacity of a pulsing glow layer `age` ticks into the entity's life.
/// Shot harness (scenario key `harness_tick_clock`): entity animation advances by the harness
/// ticks given in `SHOT_TICK_SECONDS`, not by the wall clock.
pub static SHOT_TICK_CLOCK: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
/// Seconds of harness ticks since the last entity pass, as `f32` bits.
pub static SHOT_TICK_SECONDS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Shot harness only: how far the harness world lies below a real world that is not flat, 0 for the
/// flat ones. The sky counts its horizon from the real height.
pub static SHOT_SKY_LIFT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// Shot harness switch (scenario key `harness_spot_force`): 0 or 1 draws only that pulsating
/// spots layer at full strength, 255 leaves the timed pulse alone.
pub static SPOT_FORCE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(255);

fn glow_alpha(kind: GlowKind, age: f32) -> f32 {
    match kind {
        GlowKind::Steady => 1.0,
        GlowKind::Spots(which) => {
            let force = SPOT_FORCE.load(std::sync::atomic::Ordering::Relaxed);
            if force != 255 {
                return if force == which { 1.0 } else { 0.0 };
            }
            // Measured on 40 real frames (`warden_long`, spots layers pinned in ours): only the
            // second layer's dots pulse, peaking at age 44.5 + 63n at 6 % of full strength over
            // a 1 % floor; the first stays at its 2 % floor.
            if which == 1 {
                SPOT_FLOOR + SPOT_SWING * (((age - SPOT_PEAK_AGE) * SPOT_RATE).cos() * 0.5 + 0.5)
            } else {
                SPOT_IDLE
            }
        }
        GlowKind::Heart => {
            let since = (age - HEART_BEAT_AGE).rem_euclid(HEART_PERIOD);
            (1.0 - since / HEART_FADE).max(0.0)
        }
    }
}

fn glow_count() -> u16 {
    MOB_MODELS.iter().map(|m| m.glow.len() as u16).sum()
}

fn model_count() -> u16 {
    MOB_MODELS.len() as u16
}

pub fn mob_base_slot(index: usize) -> u16 {
    index as u16
}

pub fn mob_overlay_slot(index: usize) -> Option<u16> {
    let mut next = model_count();
    for (i, model) in MOB_MODELS.iter().enumerate() {
        if model.overlay_texture.is_some() {
            if i == index {
                return Some(next);
            }
            next += 1;
        }
    }
    None
}

fn eyes_count() -> u16 {
    MOB_MODELS
        .iter()
        .filter(|m| m.eyes_texture.is_some())
        .count() as u16
}

/// The texture cell of the glowing eyes of model `index`, after the overlay cells.
pub fn mob_eyes_slot(index: usize) -> Option<u16> {
    let mut next = model_count() + overlay_count();
    for (i, model) in MOB_MODELS.iter().enumerate() {
        if model.eyes_texture.is_some() {
            if i == index {
                return Some(next);
            }
            next += 1;
        }
    }
    None
}

/// The texture cell of glowing layer `layer` of model `index`, after the eyes cells.
pub fn mob_glow_slot(index: usize, layer: usize) -> Option<u16> {
    let mut next = model_count() + overlay_count() + eyes_count();
    for (i, model) in MOB_MODELS.iter().enumerate() {
        if i == index {
            return (layer < model.glow.len()).then(|| next + layer as u16);
        }
        next += model.glow.len() as u16;
    }
    None
}

pub fn alex_slot() -> u16 {
    model_count() + overlay_count() + eyes_count() + glow_count()
}

const VILLAGER_TYPES: [&str; 7] = [
    "assets/minecraft/textures/entity/villager/type/desert.png",
    "assets/minecraft/textures/entity/villager/type/jungle.png",
    "assets/minecraft/textures/entity/villager/type/plains.png",
    "assets/minecraft/textures/entity/villager/type/savanna.png",
    "assets/minecraft/textures/entity/villager/type/snow.png",
    "assets/minecraft/textures/entity/villager/type/swamp.png",
    "assets/minecraft/textures/entity/villager/type/taiga.png",
];
const VILLAGER_PLAINS_INDEX: usize = 2;

const VILLAGER_PROFESSIONS: [&str; 14] = [
    "assets/minecraft/textures/entity/villager/profession/armorer.png",
    "assets/minecraft/textures/entity/villager/profession/butcher.png",
    "assets/minecraft/textures/entity/villager/profession/cartographer.png",
    "assets/minecraft/textures/entity/villager/profession/cleric.png",
    "assets/minecraft/textures/entity/villager/profession/farmer.png",
    "assets/minecraft/textures/entity/villager/profession/fisherman.png",
    "assets/minecraft/textures/entity/villager/profession/fletcher.png",
    "assets/minecraft/textures/entity/villager/profession/leatherworker.png",
    "assets/minecraft/textures/entity/villager/profession/librarian.png",
    "assets/minecraft/textures/entity/villager/profession/mason.png",
    "assets/minecraft/textures/entity/villager/profession/nitwit.png",
    "assets/minecraft/textures/entity/villager/profession/shepherd.png",
    "assets/minecraft/textures/entity/villager/profession/toolsmith.png",
    "assets/minecraft/textures/entity/villager/profession/weaponsmith.png",
];

const VILLAGER_LEVELS: [&str; 5] = [
    "assets/minecraft/textures/entity/villager/profession_level/stone.png",
    "assets/minecraft/textures/entity/villager/profession_level/iron.png",
    "assets/minecraft/textures/entity/villager/profession_level/gold.png",
    "assets/minecraft/textures/entity/villager/profession_level/emerald.png",
    "assets/minecraft/textures/entity/villager/profession_level/diamond.png",
];

const ZOMBIE_VILLAGER_TYPES: [&str; 7] = [
    "assets/minecraft/textures/entity/zombie_villager/type/desert.png",
    "assets/minecraft/textures/entity/zombie_villager/type/jungle.png",
    "assets/minecraft/textures/entity/zombie_villager/type/plains.png",
    "assets/minecraft/textures/entity/zombie_villager/type/savanna.png",
    "assets/minecraft/textures/entity/zombie_villager/type/snow.png",
    "assets/minecraft/textures/entity/zombie_villager/type/swamp.png",
    "assets/minecraft/textures/entity/zombie_villager/type/taiga.png",
];

const ZOMBIE_VILLAGER_PROFESSIONS: [&str; 14] = [
    "assets/minecraft/textures/entity/zombie_villager/profession/armorer.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/butcher.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/cartographer.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/cleric.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/farmer.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/fisherman.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/fletcher.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/leatherworker.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/librarian.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/mason.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/nitwit.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/shepherd.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/toolsmith.png",
    "assets/minecraft/textures/entity/zombie_villager/profession/weaponsmith.png",
];

const ZOMBIE_VILLAGER_LEVELS: [&str; 5] = [
    "assets/minecraft/textures/entity/zombie_villager/profession_level/stone.png",
    "assets/minecraft/textures/entity/zombie_villager/profession_level/iron.png",
    "assets/minecraft/textures/entity/zombie_villager/profession_level/gold.png",
    "assets/minecraft/textures/entity/zombie_villager/profession_level/emerald.png",
    "assets/minecraft/textures/entity/zombie_villager/profession_level/diamond.png",
];

pub fn villager_type_slot(kind: i32) -> u16 {
    let start = alex_slot() + 1;
    let index = usize::try_from(kind)
        .ok()
        .filter(|&i| i < VILLAGER_TYPES.len())
        .unwrap_or(VILLAGER_PLAINS_INDEX);
    start + index as u16
}

pub fn villager_profession_slot(profession: i32) -> Option<u16> {
    let start = alex_slot() + 1 + VILLAGER_TYPES.len() as u16;
    let index = match profession {
        1..=14 => profession as usize - 1,
        _ => return None,
    };
    Some(start + index as u16)
}

pub fn villager_level_slot(profession: i32, level: i32) -> Option<u16> {
    if profession <= 0 || profession == 11 {
        return None;
    }
    let start = alex_slot() + 1 + VILLAGER_TYPES.len() as u16 + VILLAGER_PROFESSIONS.len() as u16;
    let index = usize::try_from(level - 1)
        .ok()
        .filter(|&i| i < VILLAGER_LEVELS.len())?;
    Some(start + index as u16)
}

/// The first texture cell of the zombie villager's biome types, professions and level badges
/// (the same order as the villager's), after the villager's.
fn zombie_villager_start() -> u16 {
    alex_slot()
        + 1
        + VILLAGER_TYPES.len() as u16
        + VILLAGER_PROFESSIONS.len() as u16
        + VILLAGER_LEVELS.len() as u16
}

pub fn zombie_villager_type_slot(kind: i32) -> u16 {
    let index = usize::try_from(kind)
        .ok()
        .filter(|&i| i < ZOMBIE_VILLAGER_TYPES.len())
        .unwrap_or(VILLAGER_PLAINS_INDEX);
    zombie_villager_start() + index as u16
}

pub fn zombie_villager_profession_slot(profession: i32) -> Option<u16> {
    let index = match profession {
        1..=14 => profession as usize - 1,
        _ => return None,
    };
    Some(zombie_villager_start() + ZOMBIE_VILLAGER_TYPES.len() as u16 + index as u16)
}

pub fn zombie_villager_level_slot(profession: i32, level: i32) -> Option<u16> {
    if profession <= 0 || profession == 11 {
        return None;
    }
    let index = usize::try_from(level - 1)
        .ok()
        .filter(|&i| i < ZOMBIE_VILLAGER_LEVELS.len())?;
    Some(
        zombie_villager_start()
            + (ZOMBIE_VILLAGER_TYPES.len() + ZOMBIE_VILLAGER_PROFESSIONS.len()) as u16
            + index as u16,
    )
}

/// Texture cells of the sixteen default skins that have none of their own: the slim Alex and the
/// wide Steve (indices 0 and 15) use the Alex and player cells, the rest follow the villager
/// layers.
pub const EXTRA_DEFAULT_SKINS: usize = 16;

fn extra_default_start() -> u16 {
    zombie_villager_start()
        + (ZOMBIE_VILLAGER_TYPES.len()
            + ZOMBIE_VILLAGER_PROFESSIONS.len()
            + ZOMBIE_VILLAGER_LEVELS.len()) as u16
}

/// The body texture cell of default skin `index` (0 to 17, see [`default_skin_index`]).
pub fn default_skin_slot(index: usize) -> u16 {
    match index {
        0 => alex_slot(),
        15 => steve_slot(),
        1..=14 => extra_default_start() + index as u16 - 1,
        _ => extra_default_start() + index.min(17) as u16 - 2,
    }
}

pub fn skin_ring_start() -> u16 {
    extra_default_start() + EXTRA_DEFAULT_SKINS as u16
}

pub fn texture_plan() -> Vec<(u16, &'static str, [u32; 2])> {
    let mut plan = Vec::new();
    for (i, model) in MOB_MODELS.iter().enumerate() {
        plan.push((mob_base_slot(i), model.texture, model.tex_size));
        if let (Some(slot), Some(path)) = (mob_overlay_slot(i), model.overlay_texture) {
            // The breeze's wind is a 128 x 128 texture on a 32 x 32 model: its quads address it
            // in its own texels.
            let size = if model.name == "minecraft:breeze" {
                [128, 128]
            } else {
                model.tex_size
            };
            plan.push((slot, path, size));
        }
        if let (Some(slot), Some(path)) = (mob_eyes_slot(i), model.eyes_texture) {
            plan.push((slot, path, model.tex_size));
        }
        for (layer, glow) in model.glow.iter().enumerate() {
            if let Some(slot) = mob_glow_slot(i, layer) {
                plan.push((slot, glow.texture, model.tex_size));
            }
        }
    }
    plan.push((alex_slot(), ALEX_TEXTURE, [64, 64]));
    for (next, path) in (alex_slot() + 1..).zip(
        VILLAGER_TYPES
            .iter()
            .chain(VILLAGER_PROFESSIONS.iter())
            .chain(VILLAGER_LEVELS.iter()),
    ) {
        plan.push((next, *path, VILLAGER_TEX_SIZE));
    }
    for (next, path) in (zombie_villager_start()..).zip(
        ZOMBIE_VILLAGER_TYPES
            .iter()
            .chain(ZOMBIE_VILLAGER_PROFESSIONS.iter())
            .chain(ZOMBIE_VILLAGER_LEVELS.iter()),
    ) {
        plan.push((next, *path, VILLAGER_TEX_SIZE));
    }
    for index in (1..=14).chain(16..=17) {
        plan.push((
            default_skin_slot(index),
            default_skin_path_static(index),
            [64, 64],
        ));
    }
    debug_assert!(usize::from(fire_slot(1)) < usize::from(SHEET_SLOTS));
    plan
}

/// The first texture cell of the arrow and trident textures, right after
/// the armour.
pub fn projectile_start() -> u16 {
    armour::armour_start() + armour::ARMOUR_CELLS
}

/// The first texture cell after the passive mobs' region.
pub fn passive_end() -> u16 {
    passive::region_end()
}

/// The first texture cell after the projectiles, glint, shadow and fire frames.
pub fn projectile_end() -> u16 {
    fire_slot(1) + 1
}

/// The first texture cell after the paintings, frames and orb.
pub fn hanging_end() -> u16 {
    hanging::hanging_start() + hanging::CELLS
}

/// The jar paths of the arrow and trident textures and their cells.
pub fn projectile_textures() -> impl Iterator<Item = (u16, &'static str)> {
    let start = projectile_start();
    debug_assert!(usize::from(start) + PROJECTILE_TEXTURES.len() <= usize::from(SHEET_SLOTS));
    PROJECTILE_TEXTURES
        .iter()
        .enumerate()
        .map(move |(i, path)| (start + i as u16, *path))
}

/// The texture cell of the held item's private atlas.
pub fn held_item_slot() -> u16 {
    skin_ring_start() + SKIN_RING_SLOTS as u16
}

/// The texture cell of the off hand's held item atlas, after the banners.
pub fn offhand_item_slot() -> u16 {
    super::banners::banner_start() + super::banners::RING_SLOTS as u16
}

/// The two animated fire strips, whose current frames the entity sheet and the screen
/// overlay show.
pub struct FireAnimation {
    strips: [(Image, u64); 2],
    shown: [Option<u64>; 2],
}

impl FireAnimation {
    /// `None` unless both strips are stacks of square frames that fit a sheet cell.
    pub fn new(strips: [(Image, u64); 2]) -> Option<Self> {
        let fits = |(image, _): &(Image, u64)| {
            image.width > 0
                && image.width <= mako_render::v774::CELL_SIZE
                && image.height >= image.width
                && image.height.is_multiple_of(image.width)
                && image.rgba.len() == image.width as usize * image.height as usize * 4
        };
        strips.iter().all(fits).then_some(Self {
            strips,
            shown: [None; 2],
        })
    }

    pub fn overlay_strip(&self) -> &Image {
        &self.strips[1].0
    }

    fn frame(&self, index: usize, clock: f32) -> u64 {
        let (image, ticks) = &self.strips[index];
        let frames = u64::from(image.height / image.width);
        clock as u64 / ticks.max(&1) % frames
    }

    /// The frame number the overlay shows at `clock` game ticks.
    pub fn overlay_frame(&self, clock: f32) -> u64 {
        self.frame(1, clock)
    }

    /// Forgets what the sheet holds, after the sheet was recreated.
    pub fn reset(&mut self) {
        self.shown = [None; 2];
    }

    /// Hands `write` the frames the sheet does not show yet, as (cell, size, texels).
    pub fn update(&mut self, clock: f32, mut write: impl FnMut(u16, [u32; 2], &[u8]) -> bool) {
        for index in 0..2 {
            let frame = self.frame(index, clock);
            if self.shown[index] == Some(frame) {
                continue;
            }
            let image = &self.strips[index].0;
            let side = image.width as usize;
            let bytes = side * side * 4;
            let start = frame as usize * bytes;
            let texels = &image.rgba[start..start + bytes];
            if write(fire_slot(index), [image.width; 2], texels) {
                self.shown[index] = Some(frame);
            }
        }
    }
}

/// The texture cell of one of the two fire frames (`0` or `1`), after the shadow. (They used to
/// sit right after the item ring, on top of the first two armour cells, and a burning entity
/// overwrote the leather and chainmail armour textures.)
pub fn fire_slot(index: usize) -> u16 {
    shadow_slot() + 1 + index as u16
}

/// The texture cell of the enchantment glint (64 x 64), after the projectile textures.
pub fn glint_slot() -> u16 {
    projectile_start() + PROJECTILE_TEXTURES.len() as u16
}

/// The texture cell of the round ground shadow, after the glint.
pub fn shadow_slot() -> u16 {
    glint_slot() + 1
}

/// The top left cell of the dragon head's 256 by 256 texture: a block of 2 by 2 cells in the last
/// two rows of the sheet (cells 366, 367, 382 and 383), clear of everything else (test
/// `the_dragon_cells_are_free`).
pub fn dragon_slot() -> u16 {
    SHEET_SLOTS - 2 * 16 + 14
}

/// The ground shadow cell, the size of the jar's `textures/misc/shadow.png`.
pub const SHADOW_CELL: u32 = 64;

/// The ground shadow texture when the jar's cannot be read: the same hard-edged disk.
pub fn shadow_texture() -> Vec<u8> {
    let mut rgba = vec![0; (SHADOW_CELL * SHADOW_CELL * 4) as usize];
    let half = SHADOW_CELL as f32 / 2.0;
    for (index, pixel) in rgba.chunks_mut(4).enumerate() {
        let index = index as u32;
        let dx = (index % SHADOW_CELL) as f32 + 0.5 - half;
        let dy = (index / SHADOW_CELL) as f32 + 0.5 - half;
        pixel[3] = ((half - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) * 255.0) as u8;
    }
    rgba
}

/// The longest radius a display's shadow is drawn with (Minecraft Wiki, "Display").
const MAX_SHADOW_RADIUS: f32 = 32.0;
const MAX_SHADOW_DEPTH: i32 = 16;

/// What casts a round shadow: a disk of `radius` blocks around the feet at `feet`, `strength`
/// 1 for every entity but a display.
struct Shadow {
    feet: DVec3,
    radius: f32,
    strength: f32,
}

/// The strength left of a shadow of strength `strength` seen from `distance_squared` away
/// (gone at 16 blocks).
fn shadow_weight(strength: f32, distance_squared: f32) -> f32 {
    strength * (1.0 - distance_squared / 256.0)
}

/// How opaque the part of a shadow is that lies `height` blocks under the feet. Fitted on real
/// frames (`1.21.11-shots-displays2/shadows`: 0.28, 0.30, 0.03 and 1.0 for strengths 1, 1, 0.4
/// and 5 at 0.6 blocks; mobs one block up: 0.22).
fn shadow_alpha(weight: f32, height: f32) -> f32 {
    ((weight - height / 2.0) * 0.5).clamp(0.0, 1.0)
}

/// Whether the block is a whole cube, the only kind a shadow lies on.
fn full_block(
    blocks: &mako_physics_v774::WorldCollider<'_>,
    [x, y, z]: [i32; 3],
    boxes: &mut Vec<mako_physics_v774::Aabb>,
) -> bool {
    use mako_physics_v774::CollisionWorld;
    boxes.clear();
    blocks.block_boxes(x, y, z, boxes);
    matches!(boxes[..], [b]
        if b.max_x - b.min_x > 0.999 && b.max_y - b.min_y > 0.999 && b.max_z - b.min_z > 0.999)
}

/// Draws `shadow` block by block: in every column under its disk, the part of the disk over the
/// top of the first full block at or under the feet. With no blocks to look at, the ground is
/// flat at the feet.
fn push_shadow(
    shadow: Shadow,
    camera: &Camera,
    blocks: Option<&mako_physics_v774::WorldCollider<'_>>,
    boxes: &mut Vec<mako_physics_v774::Aabb>,
    mesh: &mut EntityMeshV774,
) {
    let Shadow {
        feet,
        radius,
        strength,
    } = shadow;
    let weight = shadow_weight(strength, (feet - camera.eye()).length_squared() as f32);
    if radius <= 0.0 || weight <= 0.0 {
        return;
    }
    let radius = f64::from(radius.min(MAX_SHADOW_RADIUS));
    let origin = camera.render_origin().as_dvec3();
    let [x0, z0] = [feet.x - radius, feet.z - radius];
    let [x1, z1] = [feet.x + radius, feet.z + radius];
    let mut part = |[xa, xb]: [f64; 2], [za, zb]: [f64; 2], surface: f64| {
        let alpha = shadow_alpha(weight, (feet.y - surface).max(0.0) as f32);
        if alpha <= 0.0 {
            return;
        }
        let corner = |x: f64, z: f64| (DVec3::new(x, surface + 0.01, z) - origin).as_vec3();
        let uv = |x: f64, z: f64| {
            [
                ((x - x0) / (2.0 * radius)) as f32,
                ((z - z0) / (2.0 * radius)) as f32,
            ]
        };
        let quad = mako_render::v774::MobQuad {
            corners: [
                corner(xb, zb),
                corner(xa, zb),
                corner(xa, za),
                corner(xb, za),
            ],
            uvs: [uv(xb, zb), uv(xa, zb), uv(xa, za), uv(xb, za)],
            normal: Vec3::Y,
            part: "shadow",
            overlay: false,
            translucent: false,
        };
        mesh.push_shadow(&[quad], shadow_slot(), [SHADOW_CELL; 2], alpha);
    };
    let Some(blocks) = blocks else {
        part([x0, x1], [z0, z1], feet.y);
        return;
    };
    let depth = ((2.0 * weight).ceil() as i32).min(MAX_SHADOW_DEPTH);
    let top = (feet.y + 1e-3).floor() as i32 - 1;
    for bx in x0.floor() as i32..x1.ceil() as i32 {
        for bz in z0.floor() as i32..z1.ceil() as i32 {
            if let Some(under) = (top - depth..=top)
                .rev()
                .find(|&by| full_block(blocks, [bx, by, bz], boxes))
            {
                part(
                    [x0.max(f64::from(bx)), x1.min(f64::from(bx + 1))],
                    [z0.max(f64::from(bz)), z1.min(f64::from(bz + 1))],
                    f64::from(under + 1),
                );
            }
        }
    }
}

/// How far a shadow reaches from the feet, in blocks.
fn shadow_radius(name: &str, baby: bool, slime_size: i32) -> f32 {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    let base = match short {
        "pig" | "cow" | "sheep" | "iron_golem" | "goat" | "mooshroom" | "wolf" => 0.7,
        "chicken" | "silverfish" | "endermite" | "bat" | "rabbit" => 0.3,
        "spider" | "cave_spider" => 1.0,
        "slime" | "magma_cube" => 0.25 * slime_size.max(1) as f32,
        "armor_stand" | "item" | "item_frame" => 0.0,
        _ => 0.5,
    };
    if baby { base * 0.5 } else { base }
}

pub fn steve_slot() -> u16 {
    MOB_MODELS
        .iter()
        .position(|m| m.name == "minecraft:player")
        .unwrap_or(0) as u16
}

/// Which of the eighteen default skins a player without a downloaded one wears: the slim ones
/// first, then the wide ones, both in the order of `DEFAULT_SKIN_NAMES`, picked by the UUID's
/// Java hash modulo 18 (measured on the real 1.21.11 client, 67 ids).
pub fn default_skin_index(uuid: u128) -> usize {
    let bits = (uuid >> 64) as u64 ^ uuid as u64;
    let hash = (bits >> 32) as i32 ^ bits as i32;
    hash.rem_euclid(18) as usize
}

/// The jar path of default skin `index` (0 to 17).
pub fn default_skin_path(index: usize) -> String {
    default_skin_path_static(index).to_string()
}

/// The cape's extra swing back and to the side (radians) while its wearer is `lag` blocks ahead
/// of the point it trails toward: 30 degrees a block forward and 8 a block downward (fitted on
/// real frames, `1.21.11-shots-cape`).
fn cape_swing(lag: [f32; 3], body_yaw: f32) -> [f32; 2] {
    let (sin, cos) = body_yaw.to_radians().sin_cos();
    let forward = -sin * lag[0] + cos * lag[2];
    let right = -cos * lag[0] - sin * lag[2];
    let lift = (forward * 30.0).clamp(0.0, 90.0) + (-lag[1] * 8.0).clamp(-6.0, 32.0);
    let side = (right * 16.0).clamp(-20.0, 20.0);
    [lift.to_radians(), side.to_radians()]
}

/// Size of a cape or elytra texture.
const CAPE_TEX_SIZE: [u32; 2] = [64, 32];

/// Whether the displayed skin parts of `entity` include the cape (a mannequin shows it always).
fn model_shows_cape(model: &str, entity: &mako_world_v774::Entity) -> bool {
    model == "minecraft:mannequin"
        || !matches!(
            entity.metadata.get(&META_PLAYER_SKIN_PARTS),
            Some(EntityDataValue::Byte(parts)) if parts & SKIN_PART_CAPE == 0
        )
}

/// The entity-sheet cell of a texture named by a resource location (`entity/equipment/wings/
/// elytra`, the namespace and the `.png` left off), with its size.
fn sheet_texture(location: &str) -> Option<(u16, [u32; 2])> {
    let path = location.strip_prefix("minecraft:").unwrap_or(location);
    MOB_MODELS.iter().enumerate().find_map(|(index, model)| {
        let name = model
            .texture
            .strip_prefix("assets/minecraft/textures/")?
            .strip_suffix(".png")?;
        (name == path).then_some((mob_base_slot(index), CAPE_TEX_SIZE))
    })
}

/// The default skin whose jar texture a resource location (`minecraft:entity/player/wide/kai`,
/// the namespace and the `.png` left off) names.
pub(crate) fn default_skin_index_of(location: &str) -> Option<usize> {
    let path = location.strip_prefix("minecraft:").unwrap_or(location);
    (0..18).find(|&index| {
        default_skin_path_static(index)
            .strip_prefix("assets/minecraft/textures/")
            .and_then(|p| p.strip_suffix(".png"))
            == Some(path)
    })
}

fn default_skin_path_static(index: usize) -> &'static str {
    const PATHS: [&str; 18] = [
        "assets/minecraft/textures/entity/player/slim/alex.png",
        "assets/minecraft/textures/entity/player/slim/ari.png",
        "assets/minecraft/textures/entity/player/slim/efe.png",
        "assets/minecraft/textures/entity/player/slim/kai.png",
        "assets/minecraft/textures/entity/player/slim/makena.png",
        "assets/minecraft/textures/entity/player/slim/noor.png",
        "assets/minecraft/textures/entity/player/slim/steve.png",
        "assets/minecraft/textures/entity/player/slim/sunny.png",
        "assets/minecraft/textures/entity/player/slim/zuri.png",
        "assets/minecraft/textures/entity/player/wide/alex.png",
        "assets/minecraft/textures/entity/player/wide/ari.png",
        "assets/minecraft/textures/entity/player/wide/efe.png",
        "assets/minecraft/textures/entity/player/wide/kai.png",
        "assets/minecraft/textures/entity/player/wide/makena.png",
        "assets/minecraft/textures/entity/player/wide/noor.png",
        "assets/minecraft/textures/entity/player/wide/steve.png",
        "assets/minecraft/textures/entity/player/wide/sunny.png",
        "assets/minecraft/textures/entity/player/wide/zuri.png",
    ];
    PATHS[index.min(17)]
}

fn default_slot(uuid: u128) -> u16 {
    default_skin_slot(default_skin_index(uuid))
}

/// The default skin a player without a downloaded one wears, the way the
/// entity renderer picks it.
pub fn default_skin_model(uuid: u128) -> SkinModel {
    if default_skin_index(uuid) < 9 {
        SkinModel::Slim
    } else {
        SkinModel::Classic
    }
}

/// Entities named Dinnerbone or Grumm are drawn upside down (Minecraft Wiki, "Easter eggs").
fn is_upside_down_name(name: &str) -> bool {
    matches!(name, "Dinnerbone" | "Grumm")
}

/// Whether the real client turns `entity` upside down: a player named Dinnerbone or Grumm whose
/// skin shows the cape layer (measured: oracle run of `1.21.11-shots-players` 21 and 25), or a
/// living entity whose custom name is plain text of one of the two names.
pub fn upside_down(world: &World, entity: &mako_world_v774::Entity, kind: &str) -> bool {
    if kind == "minecraft:player" {
        return world
            .players
            .get(entity.uuid)
            .is_some_and(|info| is_upside_down_name(&info.name))
            && matches!(
                entity.metadata.get(&META_PLAYER_SKIN_PARTS),
                Some(EntityDataValue::Byte(parts)) if parts & SKIN_PART_CAPE != 0
            );
    }
    let Some(EntityDataValue::OptionalComponent(Some(name))) =
        entity.metadata.get(&META_CUSTOM_NAME)
    else {
        return false;
    };
    match name.as_ref() {
        Nbt::String(text) => is_upside_down_name(text),
        Nbt::Compound(_) => {
            matches!(name.get("text"), Some(Nbt::String(text)) if is_upside_down_name(text))
                && name.get("extra").is_none()
        }
        _ => false,
    }
}

/// The player's displayed skin parts (entity data index 17) and the cape bit.
const META_PLAYER_SKIN_PARTS: u8 = 16;
const SKIN_PART_CAPE: i8 = 0x01;
const META_CUSTOM_NAME: u8 = 2;
/// Mixed into a wearer's uuid to cache the profile of the player head it wears apart from its
/// own skin.
const HEAD_PROFILE_KEY: u128 = 1 << 100;

enum SkinState {
    /// `body` is set when the skin takes a cell once it is loaded; a face alone takes none.
    Loading {
        body: bool,
    },
    Ready(usize),
    /// The download failed at this time; it is tried again after [`RETRY_AFTER`].
    Missing(Instant),
}

/// How long a texture that failed to load (offline for a moment, a server error) stays on the
/// default skin before it is requested again.
const RETRY_AFTER: Duration = Duration::from_secs(30);

struct Done {
    hash: String,
    image: Option<Image>,
    cape: bool,
}

struct Job {
    hash: String,
    url: String,
    /// A cape (64 x 32, kept in the top half of its cell) instead of a skin.
    cape: bool,
}

/// A 64 x 32 cape in a 64 x 64 skin cell, the rest clear.
fn cape_cell(cape: &Image) -> Image {
    let mut cell = Image {
        width: 64,
        height: 64,
        rgba: vec![0; 64 * 64 * 4],
    };
    let used = cape.rgba.len().min(64 * 32 * 4);
    cell.rgba[..used].copy_from_slice(&cape.rgba[..used]);
    // A cape is drawn solid: clear texels show black (measured on a mannequin cape from the elytra
    // sheet in the real client).
    for texel in cell.rgba[..used].as_chunks_mut::<4>().0 {
        texel[3] = 255;
    }
    cell
}

fn decode_job(bytes: &[u8], cape: bool) -> Option<Image> {
    if cape {
        player_cape(bytes).ok().map(|image| cape_cell(&image))
    } else {
        player_skin(bytes).ok()
    }
}

fn read_cached(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_TEXTURE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_TEXTURE_BYTES).then_some(bytes)
}

fn write_cached(path: &Path, bytes: &[u8]) {
    let Some(dir) = path.parent() else { return };
    let temp = path.with_extension("part");
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&temp, bytes))
        .and_then(|()| std::fs::rename(&temp, path));
    if let Err(error) = written {
        log::debug!("cannot cache a skin: {error}");
        let _ = std::fs::remove_file(&temp);
    }
}

fn load_skin(auth: Option<&Auth>, cache: Option<&Path>, job: &Job) -> Option<Image> {
    let path = cache.map(|dir| dir.join("skins").join(format!("{}.png", job.hash)));
    if let Some(path) = &path
        && let Some(bytes) = read_cached(path)
    {
        if let Some(image) = decode_job(&bytes, job.cape) {
            return Some(image);
        }
        let _ = std::fs::remove_file(path);
    }
    let bytes = match auth?.fetch_skin(&job.url) {
        Ok(bytes) => bytes,
        Err(error) => {
            log::debug!("cannot download a v774 skin: {error}");
            return None;
        }
    };
    let image = decode_job(&bytes, job.cape)?;
    if let Some(path) = &path {
        write_cached(path, &bytes);
    }
    Some(image)
}

fn spawn_worker(cache: Option<PathBuf>, done: &Sender<Done>) -> Option<Sender<Job>> {
    let (jobs, rx) = channel::<Job>();
    let done = done.clone();
    let spawned = std::thread::Builder::new()
        .name("mako-v774-skins".into())
        .spawn(move || {
            let auth = Auth::new(Endpoints::default()).ok();
            while let Ok(job) = rx.recv() {
                let image = load_skin(auth.as_ref(), cache.as_deref(), &job);
                if done
                    .send(Done {
                        hash: job.hash,
                        image,
                        cape: job.cape,
                    })
                    .is_err()
                {
                    return;
                }
            }
        });
    spawned.is_ok().then_some(jobs)
}

pub struct EntityTextures {
    states: FxHashMap<String, SkinState>,
    jobs: Option<Sender<Job>>,
    done_tx: Sender<Done>,
    done: Receiver<Done>,
    ring: [Option<SkinCell>; SKIN_CELLS],
    own: Option<String>,
    frame: u64,
    cache: Option<PathBuf>,
    uploads: Vec<(u16, Image)>,
    faces: Vec<(String, Image, Image)>,
    /// The faces of the skins already loaded, `None` for a picture without one.
    known_faces: FxHashMap<String, Option<(Image, Image)>>,
}

struct SkinCell {
    hash: String,
    used: u64,
}

impl Default for EntityTextures {
    fn default() -> Self {
        let (done_tx, rx) = channel();
        Self {
            states: FxHashMap::default(),
            jobs: None,
            done_tx,
            done: rx,
            ring: [const { None }; SKIN_CELLS],
            own: None,
            frame: 0,
            cache: cache_dir(),
            uploads: Vec::new(),
            faces: Vec::new(),
            known_faces: FxHashMap::default(),
        }
    }
}

impl EntityTextures {
    fn ring_slot(index: usize) -> u16 {
        let high = SKIN_RING_SLOTS + EXTRA_SKIN_CELLS_LOW;
        if index < SKIN_RING_SLOTS {
            skin_ring_start() + index as u16
        } else if index < high {
            end_crystal::beam_slot() + 1 + (index - SKIN_RING_SLOTS) as u16
        } else {
            dragon_slot() + 2 + (index - high) as u16
        }
    }

    pub fn skin_slot(&mut self, url: &str) -> Option<u16> {
        self.texture_slot(url, false)
    }

    /// The cell of the local player's skin, which always gets one.
    pub fn own_skin_slot(&mut self, url: &str) -> Option<u16> {
        let hash = texture_hash(url)?;
        if self.own.as_deref() != Some(hash) {
            self.own = Some(hash.to_string());
        }
        self.texture_slot(url, false)
    }

    /// The cell of a cape, loaded like a skin.
    pub fn cape_slot(&mut self, url: &str) -> Option<u16> {
        self.texture_slot(url, true)
    }

    /// Delivers the face of a skin that is only shown as a face; it takes no cell.
    pub fn request_face(&mut self, url: &str) {
        let Some(hash) = texture_hash(url) else {
            return;
        };
        if let Some(known) = self.known_faces.get(hash) {
            if let Some((face, hat)) = known {
                self.faces
                    .push((hash.to_string(), face.clone(), hat.clone()));
            }
            return;
        }
        match self.states.get(hash) {
            Some(SkinState::Loading { .. } | SkinState::Ready(_)) => {}
            Some(SkinState::Missing(at)) if at.elapsed() < RETRY_AFTER => {}
            Some(SkinState::Missing(_)) | None => self.load(hash, url, false, false),
        }
    }

    fn texture_slot(&mut self, url: &str, cape: bool) -> Option<u16> {
        let hash = texture_hash(url)?;
        let own = self.own.as_deref() == Some(hash);
        match self.states.get(hash) {
            Some(SkinState::Ready(index)) => {
                let index = *index;
                if let Some(cell) = &mut self.ring[index] {
                    cell.used = self.frame;
                }
                return Some(Self::ring_slot(index));
            }
            Some(SkinState::Loading { body: true }) => return None,
            Some(SkinState::Loading { body: false }) => {
                if (own || self.has_room())
                    && let Some(SkinState::Loading { body }) = self.states.get_mut(hash)
                {
                    *body = true;
                }
                return None;
            }
            Some(SkinState::Missing(at)) if at.elapsed() < RETRY_AFTER => return None,
            Some(SkinState::Missing(_)) | None => {}
        }
        if own || self.has_room() {
            self.load(hash, url, cape, true);
        }
        None
    }

    fn load(&mut self, hash: &str, url: &str, cape: bool, body: bool) {
        if self.states.len() >= MAX_LOADED_SKINS && !self.states.contains_key(hash) {
            self.states.retain(
                |_, state| !matches!(state, SkinState::Missing(at) if at.elapsed() >= RETRY_AFTER),
            );
            if self.states.len() >= MAX_LOADED_SKINS && self.own.as_deref() != Some(hash) {
                return;
            }
        }
        if self.jobs.is_none() {
            self.jobs = spawn_worker(self.cache.clone(), &self.done_tx);
        }
        let job = Job {
            hash: hash.to_string(),
            url: url.to_string(),
            cape,
        };
        let sent = self.jobs.as_ref().is_some_and(|j| j.send(job).is_ok());
        let state = if sent {
            SkinState::Loading { body }
        } else {
            SkinState::Missing(Instant::now())
        };
        self.states.insert(hash.to_string(), state);
    }

    fn evictable(&self, index: usize) -> bool {
        self.ring[index].as_ref().is_none_or(|cell| {
            self.frame - cell.used > SKIN_KEEP_FRAMES
                && self.own.as_deref() != Some(cell.hash.as_str())
        })
    }

    /// Whether one more skin would find a cell, counting those still loading.
    fn has_room(&self) -> bool {
        let loading = self
            .states
            .values()
            .filter(|state| matches!(state, SkinState::Loading { body: true }))
            .count();
        (0..SKIN_CELLS)
            .filter(|&index| self.evictable(index))
            .count()
            > loading
    }

    fn claim(&self, own: bool) -> Option<usize> {
        if let Some(free) = self.ring.iter().position(Option::is_none) {
            return Some(free);
        }
        let used = |index: &usize| self.ring[*index].as_ref().map_or(0, |cell| cell.used);
        (0..SKIN_CELLS)
            .filter(|&index| self.evictable(index))
            .min_by_key(used)
            .or_else(|| own.then(|| (0..SKIN_CELLS).min_by_key(used)).flatten())
    }

    fn remember_face(&mut self, hash: &str, image: &Image) {
        let face = crate::heads::face_layers(image);
        if let Some((face, hat)) = &face {
            self.faces
                .push((hash.to_string(), face.clone(), hat.clone()));
        }
        if self.known_faces.len() >= MAX_KNOWN_FACES {
            let states = &self.states;
            self.known_faces.retain(|hash, _| states.contains_key(hash));
        }
        self.known_faces.insert(hash.to_string(), face);
    }

    /// Called once per drawn frame, before the frame looks its skins up.
    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.frame += 1;
        while let Ok(done) = self.done.try_recv() {
            let Some(image) = done.image else {
                self.states
                    .insert(done.hash, SkinState::Missing(Instant::now()));
                continue;
            };
            if !done.cape {
                self.remember_face(&done.hash, &image);
            }
            let body = matches!(
                self.states.get(&done.hash),
                Some(SkinState::Loading { body: true })
            );
            let own = self.own.as_deref() == Some(done.hash.as_str());
            let Some(index) = body.then(|| self.claim(own)).flatten() else {
                self.states.remove(&done.hash);
                continue;
            };
            if let Some(old) = self.ring[index].take() {
                self.states.remove(&old.hash);
            }
            self.ring[index] = Some(SkinCell {
                hash: done.hash.clone(),
                used: self.frame,
            });
            self.states.insert(done.hash, SkinState::Ready(index));
            self.uploads.push((Self::ring_slot(index), image));
        }
        self.uploads.drain(..)
    }
}

/// A player's `textures` property, decoded once.
struct ParsedSkin {
    /// The property value this was decoded from.
    value: String,
    url: Option<String>,
    cape_url: Option<String>,
    model: SkinModel,
}

/// The decoded `textures` property of each player, so the base64 JSON is
/// only parsed again when a Player Info update brings a different value.
#[derive(Default)]
struct SkinProperties {
    parsed: FxHashMap<u128, ParsedSkin>,
}

impl SkinProperties {
    fn get(&mut self, uuid: u128, properties: &[ProfileProperty]) -> Option<&ParsedSkin> {
        let value = &properties.iter().find(|p| p.name == "textures")?.value;
        let fresh = self
            .parsed
            .get(&uuid)
            .is_some_and(|parsed| parsed.value == *value);
        if !fresh {
            if self.parsed.len() >= MAX_PARSED_SKINS {
                self.parsed.clear();
            }
            let textures = parse_textures(value);
            self.parsed.insert(
                uuid,
                ParsedSkin {
                    value: value.clone(),
                    model: textures.as_ref().map_or(SkinModel::Classic, |t| t.model),
                    cape_url: textures.as_ref().and_then(|t| t.cape_url.clone()),
                    url: textures.and_then(|t| t.skin_url),
                },
            );
        }
        self.parsed.get(&uuid)
    }
}

impl SkinProperties {
    /// The skin last decoded for `uuid`, kept after the player left the tab list: servers add
    /// an NPC to the list, spawn it and remove the entry again, and the real client keeps the
    /// skin it looked up for the entity.
    fn last(&self, uuid: u128) -> Option<&ParsedSkin> {
        self.parsed.get(&uuid)
    }
}

/// The local player's skin from the Mojang profile of the signed-in account, for when the
/// server's Player Info does not carry one (offline-mode servers, singleplayer, proxies).
#[derive(Default)]
struct OwnProfile {
    uuid: Option<u128>,
    parsed: Option<ParsedSkin>,
    pending: Option<Receiver<Option<ParsedSkin>>>,
}

fn fetch_own_profile(uuid: u128) -> Option<ParsedSkin> {
    // Mojang accounts have random (version 4) ids; offline and dev ids are version 3, and the
    // profile server knows nothing about them.
    if (uuid >> 76) & 0xf != 4 {
        return None;
    }
    let id = format!("{uuid:032x}");
    let value = Auth::new(Endpoints::default())
        .and_then(|auth| auth.profile_textures(&id))
        .map_err(|error| log::debug!("cannot read the own profile: {error}"))
        .ok()
        .flatten()?;
    let textures = parse_textures(&value)?;
    Some(ParsedSkin {
        value,
        model: textures.model,
        cape_url: textures.cape_url,
        url: textures.skin_url,
    })
}

impl OwnProfile {
    /// Names the local player; the profile is fetched once, in the background.
    fn set(&mut self, uuid: u128, fetch: impl FnOnce(u128) -> Option<ParsedSkin> + Send + 'static) {
        if self.uuid == Some(uuid) {
            return;
        }
        *self = Self {
            uuid: Some(uuid),
            ..Self::default()
        };
        let (sender, receiver) = channel();
        let spawned = std::thread::Builder::new()
            .name("mako-v774-profile".into())
            .spawn(move || {
                let _ = sender.send(fetch(uuid));
            });
        if spawned.is_ok() {
            self.pending = Some(receiver);
        }
    }

    fn get(&mut self, uuid: u128) -> Option<&ParsedSkin> {
        if self.uuid != Some(uuid) {
            return None;
        }
        if let Some(receiver) = &self.pending {
            match receiver.try_recv() {
                Ok(parsed) => {
                    self.parsed = parsed;
                    self.pending = None;
                }
                Err(TryRecvError::Disconnected) => self.pending = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        self.parsed.as_ref()
    }
}

/// The decoded skin of a player: from the tab list entry's `textures` property, else the one
/// seen last, else (for the local player) the account's profile.
fn player_skin_of<'a>(
    skins: &'a mut SkinProperties,
    own: &'a mut OwnProfile,
    world: &World,
    uuid: u128,
) -> Option<&'a ParsedSkin> {
    let listed = world
        .players
        .get(uuid)
        .map(|info| info.properties.as_slice())
        .filter(|props| props.iter().any(|p| p.name == "textures"));
    if let Some(props) = listed {
        return skins.get(uuid, props);
    }
    if skins.parsed.contains_key(&uuid) {
        return skins.last(uuid);
    }
    own.get(uuid)
}

/// A map in an item frame, drawn after the entities by the map module.
pub struct FrameMap {
    pub matrix: Mat4,
    pub id: i32,
    pub brightness: f32,
}

/// What the local player's model is drawn from in third person: where the player stands this
/// frame and what the player wears and holds.
pub struct OwnView<'a> {
    pub id: i32,
    pub uuid: u128,
    /// The feet this frame (interpolated between ticks).
    pub feet: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub pose: mako_physics_v774::Pose,
    pub burning: bool,
    pub invisible: bool,
    pub left_handed: bool,
    /// The displayed skin parts of the options, as the client information packet sends them.
    pub skin_parts: u8,
    /// The hand an item is in use in (`true`: the off hand).
    pub using: Option<bool>,
    /// The stacks by Set Equipment slot: main hand, off hand, feet, legs, chest, head.
    pub equipment: [&'a Slot; 6],
}

/// What the player in the inventory picture holds.
#[derive(Clone, Copy)]
pub struct PreviewHands {
    /// The selected hotbar slot.
    pub selected: i16,
    pub left_handed: bool,
    /// The skin is not drawn (invisible or spectator); armour and held items are.
    pub hidden: bool,
}

/// The local player as the entity pass sees it: one entity of its own, so it moves, turns,
/// swings and flashes with the code that draws the other players.
#[derive(Default)]
struct OwnPlayer {
    store: EntityStore,
    motions: Motions,
    id: i32,
    active: bool,
    /// The yaw of the boat the player sits in: the body turns with it, the head with the look.
    ride_yaw: Option<f32>,
}

#[derive(Default)]
pub struct EntitiesV774Client {
    own: OwnPlayer,
    passive: passive::Passive,
    pub motions: Motions,
    textures: EntityTextures,
    skins: SkinProperties,
    worn_heads: worn_head::WornHeads,
    scale_attribute: Option<i32>,
    own_profile: OwnProfile,
    dropped: DroppedItems,
    projectiles: Projectiles,
    falling: falling::FallingBlocks,
    hanging: Hanging,
    crystals: end_crystal::Crystals,
    trims: trims::Trims,
    frame_maps: Vec<FrameMap>,
    /// The maps whose data has arrived: a frame holds a map's picture only for these (without
    /// data the real client draws the item in a plain frame).
    known_maps: std::collections::HashSet<i32>,
    quads: Vec<mako_render::v774::MobQuad>,
    armour_quads: Vec<mako_render::v774::MobQuad>,
    /// Cape and elytra quads of the entity being drawn, split off its body quads.
    accessory_quads: Vec<mako_render::v774::MobQuad>,
    part_mats: PartMats,
    flame_quads: [Vec<mako_render::v774::MobQuad>; 2],
    flames: bool,
    lighting: LightingState,
    display_motion: crate::v774_displays::Interpolator,
    /// The boxes of the block a shadow is looking at, kept to not allocate each frame.
    shadow_boxes: Vec<mako_physics_v774::Aabb>,
    frame_dt: f32,
}

struct LightingState(mako_render::Lighting);

impl Default for LightingState {
    fn default() -> Self {
        Self(mako_render::Lighting::FULL)
    }
}

/// The entity data index of a player's or mannequin's main arm (0 left, 1 right).
const AVATAR_MAIN_HAND: u8 = 15;
/// Bit 1: an item is in use; bit 2: in the off hand.
const LIVING_FLAGS: u8 = 8;
/// How far an eye is from the middle of the head: two of its pixels.
const EYE_ASIDE: f32 = 2.0 / 16.0;

/// The part matrices of the last model drawn, to hang held items on its arms.
struct PartMats([Mat4; MAX_PARTS]);

impl Default for PartMats {
    fn default() -> Self {
        Self([Mat4::IDENTITY; MAX_PARTS])
    }
}

pub struct EntityScene<'a> {
    pub world: &'a World,
    pub camera: &'a Camera,
    pub aspect: f32,
    pub dt: f32,
    pub local_id: i32,
    pub render_distance: u32,
    /// Where the blocks are: for the water at a swimming player and the ground under a shadow.
    pub water: Option<mako_physics_v774::WorldCollider<'a>>,
}

impl EntityScene<'_> {
    /// What the camera sees, and how far entities are drawn.
    fn view(&self) -> (Frustum, f32) {
        let max_distance = self.render_distance as f32 * 16.0 + DISTANCE_MARGIN;
        let view_proj =
            self.camera
                .relative_view_proj_reaching(self.aspect, Mat4::IDENTITY, max_distance);
        (Frustum::from_view_proj(&view_proj), max_distance)
    }
}

/// Whether a primed TNT or a falling block with its feet at `at` can be seen.
fn falling_in_view(at: [f64; 3], camera: &Camera, frustum: &Frustum, max_distance: f32) -> bool {
    let position = (DVec3::from_array(at) - camera.render_origin().as_dvec3()).as_vec3();
    position.distance_squared(camera.eye_offset()) <= max_distance * max_distance
        && frustum.intersects_aabb(position - Vec3::ONE, position + Vec3::splat(2.0))
}

/// Whether water reaches the entity's feet: the block its feet are in holds water up to that
/// height (a swimming player in the sea leans along the look direction, one crawling on land
/// leans flat).
fn entity_in_water(blocks: &mako_physics_v774::WorldCollider<'_>, feet: [f64; 3]) -> bool {
    let (x, y, z) = (
        feet[0].floor() as i32,
        feet[1].floor() as i32,
        feet[2].floor() as i32,
    );
    blocks.fluid_state(x, y, z).amount > 0
}

impl EntitiesV774Client {
    fn draw_crystal(
        &mut self,
        scene: &EntityScene<'_>,
        entity: &mako_world_v774::entities::Entity,
        frustum: &Frustum,
        max_distance: f32,
        mesh: &mut EntityMeshV774,
    ) {
        let Some(pose) = self.motions.sample(entity.id) else {
            return;
        };
        if entity.is_invisible() {
            return;
        }
        let camera = scene.camera;
        let origin = camera.render_origin().as_dvec3();
        let absolute = DVec3::from_array(pose.position);
        let position = (absolute - origin).as_vec3();
        // The beam reaches far past the crystal: what is culled is the box around both.
        let far =
            end_crystal::beam_target(entity).map_or(position, |block| (block - origin).as_vec3());
        let reach = Vec3::splat(CRYSTAL_CULL);
        if position.distance_squared(camera.eye_offset()) > max_distance * max_distance
            || !frustum.intersects_aabb(position.min(far) - reach, position.max(far) + reach)
        {
            return;
        }
        let brightness = self.brightness(scene.world, absolute.as_vec3());
        let age = mako_render::v774::crystal_age(pose.age);
        self.crystals.draw(
            entity,
            position,
            origin,
            camera.eye_offset(),
            age,
            brightness,
            mesh,
        );
        // A crystal with a beam casts no ground shadow (`1.21.11-shots-crystal-shadow`, near
        // and far; `-shots-crystal` 13 and 14 show the same with the plate).
        if end_crystal::beam_target(entity).is_none() {
            let shadow = Shadow {
                feet: absolute,
                radius: shadow_radius(END_CRYSTAL, false, 0),
                strength: 1.0,
            };
            push_shadow(
                shadow,
                camera,
                scene.water.as_ref(),
                &mut self.shadow_boxes,
                mesh,
            );
        }
    }

    /// Whether the fire frames are in the sheet, so burning entities can show flames.
    pub fn set_flames(&mut self, available: bool) {
        self.flames = available;
    }

    pub fn clear(&mut self) {
        self.motions.clear();
        self.projectiles.clear();
        self.falling.clear();
        self.hanging.clear();
        self.known_maps.clear();
    }

    /// Flies the projectiles on the client between server updates, `dt`
    /// seconds on. `local` is the local player's entity id and eye.
    pub fn advance_projectiles(
        &mut self,
        dt: f32,
        world: &World,
        blocks: &impl CollisionWorld,
        local: (i32, [f64; 3]),
    ) {
        self.projectiles.advance(dt, world, blocks, local);
    }

    /// Lets primed TNT and falling blocks fall, `dt` seconds on.
    pub fn advance_falling(
        &mut self,
        dt: f32,
        world: &World,
        blocks: &impl CollisionWorld,
        looks: falling::BlockLooks<'_>,
    ) {
        self.falling.advance(dt, world, blocks, looks);
    }

    /// Finds the light on the falling blocks this scene shows. Call it before [`Self::fill`].
    pub fn light_falling(&mut self, scene: &EntityScene<'_>, looks: falling::BlockLooks<'_>) {
        if self.falling.is_empty() {
            return;
        }
        let (frustum, max_distance) = scene.view();
        self.falling.light_in_view(scene.world, looks, |at| {
            falling_in_view(at, scene.camera, &frustum, max_distance)
        });
    }

    /// An entity event packet, for what it changes in the way the entity is drawn.
    pub fn status(&mut self, world: &World, id: i32, status: i8) {
        self.falling.event(world, id, status);
    }

    /// The places loyalty tridents started back since the last call, to play
    /// the return sound.
    /// The particles arrows left since the last call.
    pub fn drain_arrow_trails(&mut self) -> std::vec::Drain<'_, projectiles::Trail> {
        self.projectiles.drain_trails()
    }

    pub fn drain_return_sounds(&mut self) -> std::vec::Drain<'_, [f64; 3]> {
        self.projectiles.drain_return_sounds()
    }

    pub fn event(&mut self, id: i32, event: MotionEvent) {
        self.motions.event(id, event);
    }

    /// A swing or a hit of the local player, for its model in third person.
    pub fn own_event(&mut self, event: MotionEvent) {
        let id = self.own.id;
        self.own.motions.event(id, event);
    }

    /// Puts the local player's model in the scene for this frame, or takes it out (`None`:
    /// first person).
    /// The boat yaw the own model's body follows while it rows (`None` otherwise).
    pub fn set_own_ride_yaw(&mut self, yaw: Option<f32>) {
        self.own.ride_yaw = yaw;
    }

    pub fn set_own(&mut self, view: Option<OwnView<'_>>) {
        let Some(view) = view else {
            self.own.active = false;
            return;
        };
        self.own_profile.set(view.uuid, fetch_own_profile);
        if !self.own.active || self.own.id != view.id {
            self.own.store.clear();
            self.own.motions.clear();
            self.own.store.spawn(&SpawnEntity {
                entity_id: view.id,
                uuid: view.uuid,
                kind: 0,
                position: view.feet,
                velocity: LpVec3([0.0; 3]),
                pitch: 0,
                yaw: 0,
                head_yaw: 0,
                data: 0,
            });
            self.own.id = view.id;
            self.own.active = true;
        }
        let Some(entity) = self.own.store.get_mut(view.id) else {
            return;
        };
        entity.uuid = view.uuid;
        entity.position = view.feet;
        entity.yaw = view.yaw;
        entity.pitch = view.pitch;
        entity.head_yaw = view.yaw;
        let flags = u8::from(view.burning)
            | (u8::from(view.invisible) << 5)
            | (u8::from(view.pose == mako_physics_v774::Pose::FallFlying) << 7);
        entity
            .metadata
            .insert(0, EntityDataValue::Byte(flags as i8));
        entity
            .metadata
            .insert(6, EntityDataValue::Pose(view.pose.id()));
        entity.metadata.insert(
            META_PLAYER_SKIN_PARTS,
            EntityDataValue::Byte(view.skin_parts as i8),
        );
        let using = view.using.map_or(0, |offhand| 1 | (u8::from(offhand) << 1));
        entity
            .metadata
            .insert(LIVING_FLAGS, EntityDataValue::Byte(using as i8));
        entity.metadata.insert(
            AVATAR_MAIN_HAND,
            EntityDataValue::HumanoidArm(i32::from(!view.left_handed)),
        );
        for (index, stack) in view.equipment.iter().enumerate() {
            let slot = index as u8;
            if entity.equipment.get(&slot) != Some(*stack) {
                entity.equipment.insert(slot, (*stack).clone());
            }
        }
    }

    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.textures.drain_uploads()
    }

    /// The face and hat of every skin that finished loading since the last
    /// call, keyed by texture hash, for the tab list heads.
    pub fn drain_faces(&mut self) -> std::vec::Drain<'_, (String, Image, Image)> {
        self.textures.faces.drain(..)
    }

    /// The texture cell of a skin that a player head block wears, once it has loaded; it is
    /// requested the first time. `url` must be a `textures.minecraft.net` skin URL.
    pub fn head_skin_slot(&mut self, url: &str) -> Option<u16> {
        self.textures.skin_slot(url)
    }

    /// Starts loading a skin that is only shown as a face (the tab list).
    pub fn request_skin(&mut self, uuid: u128, properties: &[ProfileProperty]) {
        if let Some(url) = self
            .skins
            .get(uuid, properties)
            .and_then(|parsed| parsed.url.as_deref())
        {
            self.textures.request_face(url);
        }
    }

    /// Gives the dropped items near `center` a texture cell; `bake` loads an
    /// item the first time it is seen.
    pub fn prepare_items(
        &mut self,
        world: &World,
        center: [f64; 3],
        range: f64,
        bake: &mut dyn FnMut(&str) -> Option<HeldSprite>,
    ) {
        self.dropped.prepare(world, center, range, bake);
        // So may the inventory picture's: the hotbar (menu slots 36 to 44) and the off hand (45).
        for stack in world.inventory.player_slots.iter().skip(36).take(10) {
            if !stack.is_empty()
                && let Some(name) = world.item_name(stack.item_id)
            {
                self.dropped.ensure(hand_model(name), bake);
            }
        }
        // The own model's held items (third person) need cells too.
        if self.own.active
            && let Some(entity) = self.own.store.iter().next()
        {
            for hand in [dropped::MAIN_HAND, dropped::OFF_HAND] {
                if let Some(name) = entity
                    .equipment
                    .get(&hand)
                    .filter(|stack| !stack.is_empty())
                    .and_then(|stack| world.item_name(stack.item_id))
                {
                    self.dropped.ensure(hand_model(name), bake);
                }
            }
        }
    }

    /// Gives `name` a texture cell now and returns where its icon starts on the sheet.
    pub fn item_icon_origin(
        &mut self,
        name: &str,
        bake: &mut dyn FnMut(&str) -> Option<HeldSprite>,
    ) -> Option<(u32, u32)> {
        self.dropped.ensure(name, bake);
        self.dropped.icon_origin(name)
    }

    /// Bakes the trims of the armour worn near `center`, by the player and in the own
    /// inventory; `read` returns a file of the player's jar.
    pub fn prepare_trims(
        &mut self,
        world: &World,
        center: [f64; 3],
        range: f64,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        self.trims.next_frame();
        let near = world.entities.iter().filter(|entity| {
            let square = |axis: usize| (entity.position[axis] - center[axis]).powi(2);
            square(0) + square(1) + square(2) <= range * range
        });
        let worn = near.flat_map(|entity| {
            ArmourPiece::ALL.into_iter().filter_map(move |piece| {
                let stack = entity.equipment.get(&armour::equipment_slot(piece))?;
                Some((piece, stack))
            })
        });
        // Menu slots 5 to 8 are the player's helmet down to the boots.
        let own = ArmourPiece::ALL
            .into_iter()
            .rev()
            .zip(world.inventory.player_slots.iter().skip(5));
        let trimmed = |stack: &Slot| {
            stack
                .added
                .iter()
                .any(|component| matches!(component, DataComponent::Trim(_)))
        };
        for (piece, stack) in worn.chain(own).filter(|(_, stack)| trimmed(stack)) {
            if let Some(worn) = world
                .item_name(stack.item_id)
                .filter(|_| !stack.is_empty())
                .and_then(|item| armour::worn(item, stack, piece))
                && let Some(look) =
                    trims::trim_of(stack, &world.registries, worn.asset, piece.leggings_layer())
            {
                self.trims.ensure(look, read);
            }
        }
    }

    pub fn drain_trim_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.trims.drain_uploads()
    }

    pub fn drain_item_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.dropped.drain_uploads()
    }

    /// Loads what the paintings, item frames and orbs near `center` need;
    /// `read` returns a file of the player's jar.
    pub fn prepare_hanging(
        &mut self,
        world: &World,
        center: [f64; 3],
        range: f64,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        self.hanging.prepare(world, center, range, read);
    }

    pub fn drain_hanging_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.hanging.drain_uploads()
    }

    /// Rebuilds `mesh` as the player the inventory shows: the own skin and the armour in menu
    /// slots 5 to 8, posed by `look` and placed by `matrix` (the GUI transform without its
    /// translation). The mesh is kept between frames, so call this only when something changed.
    pub fn fill_inventory_player(
        &mut self,
        world: &World,
        uuid: u128,
        hands: PreviewHands,
        look: mako_render::player_model::InventoryLook,
        matrix: Mat4,
        mesh: &mut EntityMeshV774,
    ) {
        mesh.clear();
        let (slot, skin_model) = self.own_skin(world, uuid);
        let name = if skin_model == SkinModel::Slim {
            "minecraft:player_slim"
        } else {
            "minecraft:player"
        };
        let Some(model) = mob_model(name) else {
            return;
        };
        let held = |menu: usize| {
            world
                .inventory
                .player_slots
                .get(menu)
                .filter(|stack| !stack.is_empty())
                .and_then(|stack| {
                    let glints = crate::v774_hud::glints(stack, &world.registries);
                    Some((hand_model(world.item_name(stack.item_id)?), glints))
                })
        };
        // The right arm's item, then the left's.
        let mut items = [held(36 + hands.selected.clamp(0, 8) as usize), held(45)];
        if hands.left_handed {
            items.swap(0, 1);
        }
        let pose = MobPose {
            body_yaw: look.body_yaw,
            head_yaw: look.head_yaw,
            head_pitch: look.head_pitch,
            holding: items.map(|item| item.is_some()),
            spear: items.map(|item| item.is_some_and(|(name, _)| is_spear(name))),
            ..MobPose::default()
        };
        model.quads_and_parts(&pose, &mut self.quads, &mut self.part_mats.0);
        let place = |quads: &mut Vec<mako_render::v774::MobQuad>| {
            for quad in quads {
                for corner in &mut quad.corners {
                    *corner = matrix.transform_point3(*corner);
                }
            }
        };
        if !hands.hidden {
            place(&mut self.quads);
            mesh.push(&self.quads, false, slot, [64, 64], 1.0, false);
        }
        for piece in ArmourPiece::ALL {
            let menu = match piece {
                ArmourPiece::Head => 5,
                ArmourPiece::Chest => 6,
                ArmourPiece::Legs => 7,
                ArmourPiece::Feet => 8,
            };
            let Some(stack) = world
                .inventory
                .player_slots
                .get(menu)
                .filter(|stack| !stack.is_empty())
            else {
                continue;
            };
            let Some(worn) = world
                .item_name(stack.item_id)
                .and_then(|item| armour::worn(item, stack, piece))
            else {
                continue;
            };
            let mats = &self.part_mats.0;
            if !model.armour_quads(mats, piece, 0.0, &mut self.armour_quads) {
                break;
            }
            place(&mut self.armour_quads);
            mesh.push_tinted(
                &self.armour_quads,
                false,
                worn.cell,
                ARMOUR_TEX_SIZE,
                1.0,
                false,
                worn.tint,
            );
            if crate::v774_hud::glints(stack, &world.registries) {
                mesh.push_armour_glint(&self.armour_quads, glint_slot());
            }
            let trim = trims::trim_of(stack, &world.registries, worn.asset, piece.leggings_layer());
            let layers = [
                (worn.overlay, ARMOUR_OVERLAY_GROW),
                (
                    trim.and_then(|look| self.trims.cell(look)),
                    ARMOUR_TRIM_GROW,
                ),
            ];
            for (cell, grow) in layers {
                let Some(cell) = cell else {
                    continue;
                };
                model.armour_quads(mats, piece, grow, &mut self.armour_quads);
                place(&mut self.armour_quads);
                mesh.push(&self.armour_quads, false, cell, ARMOUR_TEX_SIZE, 1.0, false);
                if crate::v774_hud::glints(stack, &world.registries) {
                    mesh.push_armour_glint(&self.armour_quads, glint_slot());
                }
            }
        }
        for (item, (part, left)) in items
            .into_iter()
            .zip([("right_arm", false), ("left_arm", true)])
        {
            if let (Some((item, glint)), Some(part)) = (item, model.part_index(part)) {
                let arm = matrix * self.part_mats.0[part];
                self.dropped.draw_held(item, arm, left, 1.0, glint, mesh);
            }
        }
    }

    /// The texture cell and arm model of the local player's skin: the
    /// downloaded skin once it is ready, the default Steve or Alex until then.
    pub fn own_skin(&mut self, world: &World, uuid: u128) -> (u16, SkinModel) {
        self.own_profile.set(uuid, fetch_own_profile);
        let parsed = player_skin_of(&mut self.skins, &mut self.own_profile, world, uuid);
        let model = parsed.map_or(SkinModel::Classic, |p| p.model);
        let url = parsed.and_then(|p| p.url.as_deref());
        match url.and_then(|url| self.textures.own_skin_slot(url)) {
            Some(slot) => (slot, model),
            None => (default_slot(uuid), default_skin_model(uuid)),
        }
    }

    /// Draws what the entity wears in its head slot that is not armour: a skull (a player head
    /// with the skin of its profile) or an item with its `head` display.
    #[allow(clippy::too_many_arguments)]
    fn draw_worn_head(
        &mut self,
        world: &World,
        entity: &mako_world_v774::Entity,
        part: usize,
        brightness: f32,
        mesh: &mut EntityMeshV774,
    ) {
        let Some(stack) = entity
            .equipment
            .get(&worn_head::HEAD)
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        let Some(item) = world.item_name(stack.item_id) else {
            return;
        };
        if armour::worn(item, stack, ArmourPiece::Head).is_some() {
            return;
        }
        let matrix = self.part_mats.0[part];
        let Some(kind) = worn_head::HeadKind::of_item(item) else {
            if worn_head::is_item_head(item) {
                self.dropped.draw_worn(item, matrix, 0.0, brightness, mesh);
            }
            return;
        };
        let Some((slot, tex)) = self.skull_cell(kind, entity.uuid, Some(stack)) else {
            return;
        };
        self.worn_heads
            .draw(kind, matrix, slot, tex, brightness, false, mesh);
    }

    /// The texture cell and its size for the skull `kind`; a player head takes the skin of the
    /// profile in `stack` (cached under `owner`).
    fn skull_cell(
        &mut self,
        kind: worn_head::HeadKind,
        owner: u128,
        stack: Option<&Slot>,
    ) -> Option<(u16, [u32; 2])> {
        Some(match kind {
            worn_head::HeadKind::Dragon => (dragon_slot(), [256, 256]),
            worn_head::HeadKind::Player => match stack {
                Some(stack) => (self.profile_skin_slot(owner, stack), [64, 64]),
                None => (steve_slot(), [64, 64]),
            },
            other => {
                let model = other.mob().and_then(mob_model)?;
                (mob_base_slot(Self::model_index(model)), model.tex_size)
            }
        })
    }

    /// Draws a skull item (`kind`) placed by `matrix`, with the skin of `stack`'s profile.
    #[allow(clippy::too_many_arguments)]
    fn draw_skull_item(
        &mut self,
        kind: worn_head::HeadKind,
        matrix: Mat4,
        owner: u128,
        stack: Option<&Slot>,
        brightness: f32,
        framed: bool,
        mesh: &mut EntityMeshV774,
    ) {
        if let Some((slot, tex)) = self.skull_cell(kind, owner, stack) {
            self.worn_heads
                .draw_item(kind, matrix, slot, tex, brightness, framed, mesh);
        }
    }

    /// The texture cell of a player head's profile: its skin once loaded, a default skin named
    /// by the profile's texture patch, else Steve.
    fn profile_skin_slot(&mut self, wearer: u128, stack: &Slot) -> u16 {
        let profile = stack.added.iter().find_map(|component| match component {
            DataComponent::Profile(profile) => Some(profile),
            _ => None,
        });
        let Some(profile) = profile else {
            return steve_slot();
        };
        let props = match &profile.profile {
            ProfileKind::Partial { properties, .. } | ProfileKind::Complete { properties, .. } => {
                properties.as_slice()
            }
        };
        // Cached under an id of its own: the wearer's own skin has the id `wearer`.
        let parsed = self.skins.get(wearer ^ HEAD_PROFILE_KEY, props);
        if let Some(slot) = parsed
            .and_then(|parsed| parsed.url.as_deref())
            .and_then(|url| self.textures.skin_slot(url))
        {
            return slot;
        }
        profile
            .skin_patch
            .body
            .as_deref()
            .and_then(default_skin_index_of)
            .map_or_else(steve_slot, default_skin_slot)
    }

    /// The light an entity is drawn with: the lightmap at the entity's cell (the same curve,
    /// gamma and sun factor as the terrain's), relative to full daylight (noon, no rain), so an
    /// entity in full sun keeps its texture colours and one at night is dim. The colour of the
    /// light (warm for block light) is returned too, as the tint over the brightness.
    pub(super) fn light_at(&self, world: &World, pos: Vec3, eye: f32) -> (f32, [f32; 3]) {
        let x = pos.x.floor() as i32;
        let y = (pos.y + eye).floor() as i32;
        let z = pos.z.floor() as i32;
        let sky = world.sky_light(x, y, z).unwrap_or(15);
        let block = world.block_light(x, y, z).unwrap_or(0);
        self.light_levels(sky, block)
    }

    /// Brightness and tint for the given sky and block light levels (see [`Self::light_at`]).
    fn light_levels(&self, sky: u8, block: u8) -> (f32, [f32; 3]) {
        let lighting = self.lighting.0;
        let mut day = lighting;
        day.sun = 1.0;
        day.flicker = 0.0;
        day.night_vision = 0.0;
        if day.sky_rg > 0.0 {
            day.sky_rg = 1.0;
            day.sky_b = 1.0;
        }
        let full = day.light(15, 0)[1].max(f32::EPSILON);
        let rgb = lighting
            .light(sky, block)
            .map(|c| (c / full).clamp(0.0, 1.0));
        let peak = rgb[0].max(rgb[1]).max(rgb[2]);
        if peak <= f32::EPSILON {
            return (0.0, [1.0; 3]);
        }
        (peak, rgb.map(|c| c / peak))
    }

    fn brightness(&self, world: &World, pos: Vec3) -> f32 {
        self.light_at(world, pos, 1.0).0
    }

    /// Names the network id of the `minecraft:scale` attribute (see `LocalPlayer::scale_attribute_id`).
    pub fn set_scale_attribute(&mut self, id: Option<i32>) {
        self.scale_attribute = id;
    }

    /// The value of the entity's `minecraft:scale` attribute, 1 when it has none; kept inside
    /// the attribute's range of 0.0625 to 16.
    fn attribute_scale(&self, entity: &mako_world_v774::Entity) -> f32 {
        let value = self
            .scale_attribute
            .and_then(|id| entity.attributes.get(&id))
            .map_or(1.0, |attribute| attribute.value());
        if value.is_finite() {
            value.clamp(0.0625, 16.0) as f32
        } else {
            1.0
        }
    }

    /// The renderer's lighting (sun, gamma, ambient light) for the next [`Self::fill`].
    pub fn set_lighting(&mut self, lighting: mako_render::Lighting) {
        self.lighting = LightingState(lighting);
    }

    fn model_index(model: &MobModel) -> usize {
        MOB_MODELS
            .iter()
            .position(|m| m.name == model.name)
            .unwrap_or(0)
    }

    /// The flame layers of a burning entity, from its hitbox: a baby has its own, smaller one.
    fn push_flames(
        &mut self,
        name: &str,
        entity: &mako_world_v774::Entity,
        position: Vec3,
        camera: &Camera,
        mesh: &mut EntityMeshV774,
    ) {
        let Some(size) = entity_size(name) else {
            return;
        };
        let factor = if baby_metadata(name, entity) {
            mako_world_v774::sizes::baby_hitbox_scale(name)
        } else {
            1.0
        };
        let forward = Vec3::new(-camera.yaw.sin(), 0.0, -camera.yaw.cos());
        flame_quads(
            position,
            size.width * factor,
            size.height * factor,
            Vec3::new(-forward.z, 0.0, forward.x),
            -forward,
            &mut self.flame_quads,
        );
        for (index, quads) in self.flame_quads.iter().enumerate() {
            mesh.push(quads, false, fire_slot(index), FLAME_TEX_SIZE, 1.0, false);
        }
    }

    /// The maps in item frames the last `fill` met.
    /// Notes that the data of map `id` has arrived.
    pub fn note_map(&mut self, id: i32) {
        self.known_maps.insert(id);
    }

    pub fn drain_frame_maps(&mut self) -> std::vec::Drain<'_, FrameMap> {
        self.frame_maps.drain(..)
    }

    pub fn fill(&mut self, scene: &EntityScene<'_>, mesh: &mut EntityMeshV774) {
        let world = scene.world;
        let camera = scene.camera;
        mesh.clear();
        self.frame_maps.clear();
        // Positions below are relative to the render origin (f64 maths).
        mesh.set_origin(camera.render_origin());
        self.motions.track_rules(&world.entities, |entity| {
            mako_world_v774::motion_rules_for(
                world.registries.entity_type_name(entity.kind).unwrap_or(""),
                entity,
            )
        });
        let dt = if SHOT_TICK_CLOCK.load(std::sync::atomic::Ordering::Relaxed) {
            f32::from_bits(SHOT_TICK_SECONDS.swap(0, std::sync::atomic::Ordering::Relaxed))
        } else {
            scene.dt
        };
        self.display_motion.advance(dt);
        self.frame_dt = dt;
        // At most eight ticks at a time: the motions drop what is beyond ten.
        let mut left = dt;
        while left > 0.4 {
            self.motions.advance(0.4, &world.entities);
            left -= 0.4;
        }
        self.motions.advance(left, &world.entities);
        self.passive.collect_riders(world);
        if self.own.active {
            self.draw_own(scene, mesh);
        }
        if world.entities.is_empty() {
            return;
        }
        let local_spectator = world
            .entities
            .get(scene.local_id)
            .and_then(|e| world.players.get(e.uuid))
            .is_some_and(|i| i.game_mode == 3);
        let (frustum, max_distance) = scene.view();
        let origin = camera.render_origin().as_dvec3();
        let eye = camera.eye_offset();
        let margin = Vec3::new(CULL_HALF, 0.0, CULL_HALF);
        for entity in world.entities.iter() {
            if entity.id == scene.local_id {
                continue;
            }
            let Some(name) = world.entity_name(entity.id) else {
                continue;
            };
            if let Some((kind, pose)) = self.projectiles.sample(entity.id) {
                if entity.is_invisible() {
                    continue;
                }
                let absolute = DVec3::from_array(pose.position);
                let position = (absolute - origin).as_vec3();
                if position.distance_squared(eye) > max_distance * max_distance
                    || !frustum.intersects_aabb(
                        position - Vec3::splat(PROJECTILE_CULL),
                        position + Vec3::splat(PROJECTILE_CULL),
                    )
                {
                    continue;
                }
                let brightness = self.brightness(world, absolute.as_vec3());
                if kind.is_item() {
                    if let Some(item) = thrown_item(world, entity, name) {
                        let matrix = thrown_matrix(position, eye);
                        self.dropped.draw_sprite(item, matrix, brightness, mesh);
                    }
                } else {
                    self.projectiles.draw_model(
                        kind,
                        name,
                        entity,
                        &pose,
                        position,
                        projectile_start(),
                        brightness,
                        mesh,
                    );
                }
                continue;
            }
            if let Some((at, look)) = self.falling.sample(entity) {
                if !entity.is_invisible() {
                    self.draw_falling(
                        scene,
                        entity.id,
                        name,
                        at,
                        look,
                        &frustum,
                        max_distance,
                        mesh,
                    );
                }
                continue;
            }
            if let Some(kind) = display::kind_of(name) {
                // Text displays are drawn with the labels (`v774_displays`).
                if kind != display::Kind::Text {
                    self.draw_display(scene, entity, kind, &frustum, max_distance, mesh);
                }
                continue;
            }
            if name == END_CRYSTAL {
                self.draw_crystal(scene, entity, &frustum, max_distance, mesh);
                continue;
            }
            if let Some(kind) = hanging::kind_of(name) {
                let (absolute, age) = if kind == Kind::Orb {
                    match self.motions.sample(entity.id) {
                        Some(pose) => (DVec3::from_array(pose.position), pose.age),
                        None => continue,
                    }
                } else {
                    (DVec3::from_array(entity.position), 0.0)
                };
                let position = (absolute - origin).as_vec3();
                let reach = HANGING_CULL;
                if position.distance_squared(eye) > max_distance * max_distance
                    || !frustum.intersects_aabb(
                        position - Vec3::splat(reach),
                        position + Vec3::splat(reach),
                    )
                {
                    continue;
                }
                // A frame or painting is lit by the cell it hangs in (`light_at` looks one cell up,
                // which is the ceiling for a frame on one).
                let brightness =
                    self.brightness(world, absolute.as_vec3() - Vec3::new(0.0, 1.0, 0.0));
                match kind {
                    Kind::Painting => self
                        .hanging
                        .draw_painting(world, entity, position, brightness, mesh),
                    Kind::ItemFrame | Kind::GlowItemFrame => {
                        let stack = hanging::frame_stack(entity);
                        let map_id = stack
                            .filter(|stack| {
                                world.item_name(stack.item_id) == Some("minecraft:filled_map")
                            })
                            .and_then(hanging::map_id_of)
                            .filter(|id| self.known_maps.contains(id));
                        let matrix = self.hanging.draw_frame(
                            entity,
                            kind == Kind::GlowItemFrame,
                            position,
                            brightness,
                            map_id.is_some(),
                            mesh,
                        );
                        if let Some(id) = map_id {
                            self.frame_maps.push(FrameMap {
                                matrix: hanging::map_matrix(entity, position),
                                id,
                                brightness,
                            });
                        } else if let Some(item) =
                            stack.and_then(|stack| world.item_name(stack.item_id))
                        {
                            if let Some((skull, _)) = self.dropped.skull(item) {
                                if let Some(placed) = self.dropped.skull_framed(item, matrix) {
                                    self.draw_skull_item(
                                        skull,
                                        placed,
                                        entity.uuid,
                                        stack,
                                        brightness,
                                        true,
                                        mesh,
                                    );
                                }
                            } else {
                                self.dropped.draw_sprite(item, matrix, brightness, mesh);
                                if stack
                                    .is_some_and(|s| crate::v774_hud::glints(s, &world.registries))
                                {
                                    self.dropped.draw_glint(mesh);
                                }
                            }
                        }
                    }
                    Kind::Orb => {
                        let axes = hanging::camera_axes(camera.forward());
                        self.hanging.draw_orb(entity, position, age, axes, mesh);
                    }
                }
                continue;
            }
            let is_item = name == ITEM_ENTITY;
            let passive = if is_item {
                None
            } else {
                passive::model_of(name)
            };
            let model = if passive.is_some() {
                None
            } else {
                mob_model(name)
            };
            if model.is_none() && passive.is_none() && !is_item {
                continue;
            }
            let Some(mut pose) = self.motions.sample(entity.id) else {
                continue;
            };
            // A rider of a horse, camel, llama, pig or strider sits at the drawn seat.
            if let Some(mount) = self.passive.mount_of(entity.id)
                && let Some(mount_pose) = self.motions.sample(mount)
                && let Some((height, forward)) = world.entity_name(mount).and_then(passive::seat)
            {
                let yaw = f64::from(mount_pose.body_yaw).to_radians();
                pose.position = [
                    mount_pose.position[0] - yaw.sin() * forward,
                    mount_pose.position[1] + height - passive::rider_drop(name),
                    mount_pose.position[2] + yaw.cos() * forward,
                ];
                // A rider keeps its own body yaw but cannot turn further than `RIDER_YAW_LIMIT` from
                // its mount: real 1.21.11 frames show a NoAI villager (yaw 0) on a mount facing the
                // camera (yaw 180) seen from the side, and on a mount at 90 degrees still at yaw 0.
                let mut turn =
                    (pose.body_yaw - mount_pose.body_yaw + 180.0).rem_euclid(360.0) - 180.0;
                turn = turn.clamp(-RIDER_YAW_LIMIT, RIDER_YAW_LIMIT);
                pose.body_yaw = mount_pose.body_yaw + turn;
            }
            let absolute = DVec3::new(pose.position[0], pose.position[1], pose.position[2]);
            let position = (absolute - origin).as_vec3();
            if position.distance_squared(eye) > max_distance * max_distance {
                continue;
            }
            if !frustum.intersects_aabb(
                position - margin - Vec3::Y * CULL_BELOW,
                position + margin + Vec3::Y * CULL_ABOVE,
            ) {
                continue;
            }
            // A spectator is not drawn for players of other game modes (spectators do not burn).
            let hidden_spectator = name == "minecraft:player"
                && world
                    .players
                    .get(entity.uuid)
                    .is_some_and(|i| i.game_mode == 3)
                && !local_spectator;
            if hidden_spectator {
                continue;
            }
            self.draw_living(
                scene, entity, name, model, passive, is_item, &pose, absolute, position, mesh,
            );
            mesh.set_light_tint(None);
        }
    }

    /// Draws a primed TNT or a falling block with its feet at `at`.
    #[allow(clippy::too_many_arguments)]
    fn draw_falling(
        &mut self,
        scene: &EntityScene<'_>,
        id: i32,
        name: &str,
        at: [f64; 3],
        look: falling::Look,
        frustum: &Frustum,
        max_distance: f32,
        mesh: &mut EntityMeshV774,
    ) {
        if matches!(look, falling::Look::Hidden) {
            return;
        }
        let camera = scene.camera;
        let absolute = DVec3::from_array(at);
        let position = (absolute - camera.render_origin().as_dvec3()).as_vec3();
        if !falling_in_view(at, camera, frustum, max_distance) {
            return;
        }
        match look {
            falling::Look::Primed { left, block } => {
                let (level, tint) =
                    self.light_at(scene.world, absolute.as_vec3(), falling::TNT_EYE);
                self.dropped.draw_primed(
                    block,
                    falling::primed_matrix(position, left),
                    tint.map(|c| c * level),
                    mako_render::v774::primed::flashes(left),
                    mesh,
                );
            }
            falling::Look::Block { state } => {
                if let Some((light, shift)) = self.falling.light(id) {
                    self.dropped.draw_falling(
                        state,
                        position - Vec3::new(0.5, 0.0, 0.5) + Vec3::from(shift),
                        camera.eye_offset(),
                        light,
                        &self.lighting.0,
                        mesh,
                    );
                }
            }
            falling::Look::Hidden => {}
        }
        let shadow = Shadow {
            feet: absolute,
            radius: shadow_radius(name, false, 0),
            strength: 1.0,
        };
        push_shadow(
            shadow,
            camera,
            scene.water.as_ref(),
            &mut self.shadow_boxes,
            mesh,
        );
    }

    /// Draws a block or item display: its model under the entity's position, billboard,
    /// interpolated transformation and (items) display context.
    fn draw_display(
        &mut self,
        scene: &EntityScene<'_>,
        entity: &mako_world_v774::Entity,
        kind: display::Kind,
        frustum: &Frustum,
        max_distance: f32,
        mesh: &mut EntityMeshV774,
    ) {
        let world = scene.world;
        let camera = scene.camera;
        let base = display::base(entity);
        let at = self.display_motion.place(
            entity.id,
            Placement {
                position: DVec3::from_array(entity.position),
                yaw: entity.yaw,
                pitch: entity.pitch,
            },
            base.position_duration,
        );
        let absolute = at.position;
        let position = (absolute - camera.render_origin().as_dvec3()).as_vec3();
        let reach = (64.0 * base.view_range.clamp(0.0, 64.0)).min(max_distance);
        if position.distance_squared(camera.eye_offset()) > reach * reach
            || !crate::v774_displays::in_view(&base, position, frustum)
        {
            return;
        }
        let shadow = Shadow {
            feet: absolute,
            radius: base.shadow_radius,
            strength: base.shadow_strength,
        };
        push_shadow(
            shadow,
            camera,
            scene.water.as_ref(),
            &mut self.shadow_boxes,
            mesh,
        );
        let current = self.display_motion.current(entity.id, &base);
        let brightness = match base.brightness {
            Some((block, sky)) => self.light_levels(sky, block).0,
            // A display is lit by the cell it is in, not the one above its feet.
            None => self.light_at(world, absolute.as_vec3(), 0.0).0,
        };
        let pose = Mat4::from_translation(position)
            * crate::v774_displays::billboard_rotation(
                base.billboard,
                at.yaw,
                at.pitch,
                camera.forward(),
            )
            * crate::v774_displays::transform_matrix(&current);
        match kind {
            display::Kind::Block => {
                if let Some(state) = display::block_state(entity) {
                    self.dropped.draw_state(state, pose, brightness, mesh);
                }
            }
            display::Kind::Item => {
                if let Some((stack, context)) = display::item(entity)
                    && let Some(name) = world.item_name(stack.item_id)
                {
                    // In the four hand contexts, the model the hand shows.
                    let name = if (1..=4).contains(&context) {
                        hand_model(name)
                    } else {
                        name
                    };
                    // An item model's front is its -Z side, which a display turns to its +Z
                    // (measured: swords and apples came out mirrored without this turn).
                    let pose = pose * Mat4::from_rotation_y(std::f32::consts::PI);
                    if let Some((skull, _)) = self.dropped.skull(name) {
                        if let Some(matrix) = self.dropped.skull_displayed(name, context, pose) {
                            self.draw_skull_item(
                                skull,
                                matrix,
                                entity.uuid,
                                Some(stack),
                                brightness,
                                context == 8,
                                mesh,
                            );
                        }
                    } else {
                        self.dropped
                            .draw_display_item(name, context, pose, brightness, mesh);
                        if crate::v774_hud::glints(stack, &world.registries) {
                            self.dropped.draw_glint(mesh);
                        }
                    }
                }
            }
            display::Kind::Text => {}
        }
    }

    /// The local player's model, where the camera's player stands, in third person.
    fn draw_own(&mut self, scene: &EntityScene<'_>, mesh: &mut EntityMeshV774) {
        let mut own = std::mem::take(&mut self.own);
        own.motions.track_rules(&own.store, |_| MotionRules {
            exact: true,
            ..motion_rules("minecraft:player")
        });
        let own_dt = if SHOT_TICK_CLOCK.load(std::sync::atomic::Ordering::Relaxed) {
            self.frame_dt
        } else {
            scene.dt
        };
        own.motions.advance(own_dt, &own.store);
        if let (Some(entity), Some(mut pose)) = (own.store.get(own.id), own.motions.sample(own.id))
        {
            if let Some(yaw) = own.ride_yaw {
                // The head keeps looking where the player looks, the body turns with the boat.
                let look = pose.body_yaw + pose.head_yaw;
                pose.body_yaw = yaw;
                pose.head_yaw = (look - yaw + 180.0).rem_euclid(360.0) - 180.0;
            }
            let absolute = DVec3::from_array(entity.position);
            let origin = scene.camera.render_origin().as_dvec3();
            let position = (absolute - origin).as_vec3();
            self.draw_living(
                scene,
                entity,
                "minecraft:player",
                mob_model("minecraft:player"),
                None,
                false,
                &pose,
                absolute,
                position,
                mesh,
            );
            mesh.set_light_tint(None);
        }
        self.own = own;
    }

    /// Draws one entity that has a pose: a dropped item or a model with its armour, held items,
    /// shadow and flames. `position` is `absolute` relative to the render origin.
    #[allow(clippy::too_many_arguments)]
    fn draw_living(
        &mut self,
        scene: &EntityScene<'_>,
        entity: &mako_world_v774::Entity,
        name: &str,
        model: Option<&'static MobModel>,
        passive: Option<&'static mako_render::v774::passive_models::PModel>,
        is_item: bool,
        pose: &mako_world_v774::EntityPose,
        absolute: DVec3,
        position: Vec3,
        mesh: &mut EntityMeshV774,
    ) {
        let world = scene.world;
        let camera = scene.camera;
        let burning = self.flames
            && !is_item
            && matches!(entity.metadata.get(&0), Some(EntityDataValue::Byte(flags)) if flags & 1 != 0)
            && !fire_immune(name);
        let (brightness, tint) = if burning {
            (1.0, None)
        } else {
            // The real client reads the light at the eye: a pig (eye 0.6) and a zombie (1.74)
            // standing at the same spot read different cells (`probe_pig`, `probe_zombie`).
            let eye = 0.85 * crate::v774_server_hud::entity_height(name, entity) as f32;
            let (brightness, tint) = self.light_at(world, absolute.as_vec3(), eye);
            (brightness, Some(tint))
        };
        mesh.set_light_tint(tint);
        if entity.is_invisible() {
            // Fire is not part of the model: an invisible burning entity still shows it.
            if burning {
                self.push_flames(name, entity, position, camera, mesh);
            }
            return;
        }
        if is_item {
            if let Some(stack) = stack_of(entity)
                && let Some(item) = world.item_name(stack.item_id)
            {
                let look = ItemLook {
                    count: stack.count,
                    uuid: entity.uuid,
                    position,
                    age: pose.age,
                    brightness,
                };
                if let Some((kind, _)) = self.dropped.skull(item) {
                    for copy in 0..5 {
                        let Some(matrix) = self.dropped.skull_ground(item, &look, copy) else {
                            break;
                        };
                        self.draw_skull_item(
                            kind,
                            matrix,
                            entity.uuid,
                            Some(stack),
                            brightness,
                            false,
                            mesh,
                        );
                    }
                } else {
                    self.dropped.draw(item, &look, mesh);
                    if crate::v774_hud::glints(stack, &world.registries) {
                        self.dropped.draw_glint(mesh);
                    }
                }
                let shadow = Shadow {
                    feet: absolute,
                    radius: dropped::shadow_radius(stack.count),
                    strength: 1.0,
                };
                push_shadow(
                    shadow,
                    camera,
                    scene.water.as_ref(),
                    &mut self.shadow_boxes,
                    mesh,
                );
            }
            return;
        }
        if let Some(passive) = passive {
            self.draw_passive(
                scene, entity, name, passive, pose, position, brightness, mesh,
            );
            if burning {
                self.push_flames(name, entity, position, camera, mesh);
            }
            return;
        }
        let Some(model) = model else {
            return;
        };
        let index = Self::model_index(model);
        let mut slim = false;
        // The cape and elytra textures a player or mannequin carries: a cape URL to download or
        // the name of a texture already in the entity sheet.
        let mut cape_url: Option<String> = None;
        let mut cape_resource: Option<String> = None;
        let mut elytra_resource: Option<String> = None;
        let (slot, tex_size) = if model.name == "minecraft:player" {
            let parsed = player_skin_of(&mut self.skins, &mut self.own_profile, world, entity.uuid);
            let own = self.own_profile.uuid == Some(entity.uuid);
            let downloaded = parsed
                .as_ref()
                .and_then(|parsed| parsed.url.as_deref())
                .and_then(|url| {
                    if own {
                        self.textures.own_skin_slot(url)
                    } else {
                        self.textures.skin_slot(url)
                    }
                });
            cape_url = parsed.as_ref().and_then(|parsed| parsed.cape_url.clone());
            slim = match (&downloaded, &parsed) {
                (Some(_), Some(parsed)) => parsed.model == SkinModel::Slim,
                _ => default_skin_model(entity.uuid) == SkinModel::Slim,
            };
            (
                downloaded.unwrap_or_else(|| default_slot(entity.uuid)),
                [64, 64],
            )
        } else if model.name == "minecraft:mannequin" {
            let mut slot = None;
            // Mannequins default to the slim Alex.
            slim = true;
            if let Some(EntityDataValue::ResolvableProfile(resolvable)) = entity.metadata.get(&17) {
                let props = match &resolvable.profile {
                    ProfileKind::Partial { properties, .. }
                    | ProfileKind::Complete { properties, .. } => properties.as_slice(),
                };
                let parsed = self.skins.get(entity.uuid, props);
                cape_url = parsed.as_ref().and_then(|parsed| parsed.cape_url.clone());
                slot = parsed
                    .as_ref()
                    .and_then(|parsed| parsed.url.as_deref())
                    .and_then(|url| self.textures.skin_slot(url));
                if slot.is_some() {
                    slim = parsed.is_some_and(|parsed| parsed.model == SkinModel::Slim);
                }
                // A texture and model given in the profile itself (`/summon mannequin` with
                // `profile: {texture, model}`) name one of the jar's default skins.
                let patch = &resolvable.skin_patch;
                cape_resource = patch.cape.clone();
                elytra_resource = patch.elytra.clone();
                if let Some(index) = patch.body.as_deref().and_then(default_skin_index_of) {
                    slot = Some(default_skin_slot(index));
                    slim = index < 9;
                }
                if let Some(model) = patch.model {
                    slim = model == 1;
                }
            }
            (slot.unwrap_or_else(alex_slot), [64, 64])
        } else {
            (mob_base_slot(index), model.tex_size)
        };
        let held = |hand| {
            entity
                .equipment
                .get(&hand)
                .filter(|stack| !stack.is_empty())
                .and_then(|stack| world.item_name(stack.item_id))
                .map(hand_model)
        };
        let hands = [held(MAIN_HAND), held(OFF_HAND)];
        let humanoid = matches!(model.name, "minecraft:player" | "minecraft:mannequin");
        let model = match mob_model("minecraft:player_slim") {
            Some(slim_model) if slim && humanoid => slim_model,
            _ => model,
        };
        // A remote player's pose comes from entity data index 6 alone, not from the flags byte.
        let remote_pose = if humanoid {
            mako_physics_v774::pose::remote_pose(entity)
        } else {
            mako_physics_v774::Pose::Standing
        };
        let sneaking = remote_pose == mako_physics_v774::Pose::Crouching;
        let gliding = pose.gliding.is_some();
        // The gliding pose without the flag swims (a mannequin posed by a command).
        let swimming = remote_pose == mako_physics_v774::Pose::Swimming
            || (remote_pose == mako_physics_v774::Pose::FallFlying && !gliding);
        let swim_in_water = pose.swim > 0.0
            && scene
                .water
                .as_ref()
                .is_some_and(|blocks| entity_in_water(blocks, pose.position));
        let baby = mako_world_v774::sizes::baby_metadata_index(name).is_some_and(|idx| {
            matches!(
                entity.metadata.get(&idx),
                Some(EntityDataValue::Boolean(true))
            )
        });
        let slime_size = if matches!(model.name, "minecraft:slime" | "minecraft:magma_cube") {
            match entity.metadata.get(&16) {
                Some(EntityDataValue::Int(size)) => (*size).max(1),
                _ => 1,
            }
        } else {
            1
        };
        let (stand_scale, show_arms, show_base_plate, stand_poses) =
            if model.name == "minecraft:armor_stand" {
                let flags = match entity.metadata.get(&15) {
                    Some(EntityDataValue::Byte(b)) => *b,
                    _ => 0,
                };
                let mut poses = DEFAULT_STAND_POSES;
                for (slot, entry) in poses.iter_mut().enumerate() {
                    if let Some(EntityDataValue::Rotations(rot)) =
                        entity.metadata.get(&(16 + slot as u8))
                    {
                        *entry = *rot;
                    }
                }
                (
                    if flags & 0x01 != 0 { 0.5 } else { 1.0 },
                    flags & 0x04 != 0,
                    flags & 0x08 == 0,
                    Some(poses),
                )
            } else {
                (1.0, false, true, None)
            };
        let scale = if matches!(model.name, "minecraft:slime" | "minecraft:magma_cube") {
            slime_size as f32
        } else {
            stand_scale
        };
        // The `minecraft:scale` attribute grows or shrinks every living entity (the server's
        // `/attribute ... minecraft:scale`), a plain model scale about its feet.
        let scale = scale * self.attribute_scale(entity);
        let upside_down = upside_down(world, entity, name);
        let flip = if upside_down {
            crate::v774_server_hud::entity_height(name, entity) as f32 + 0.1
        } else {
            0.0
        };
        // Bits of a mob's flags: 2 it is left-handed, 4 it is attacking. The byte 15 of a player
        // or an armour stand means something else.
        let mob_flags = match entity.metadata.get(&15) {
            Some(EntityDataValue::Byte(flags))
                if !matches!(name, "minecraft:player" | "minecraft:armor_stand") =>
            {
                *flags
            }
            _ => 0,
        };
        let left_handed = mob_flags & 0x02 != 0;
        let left_main = left_handed
            || humanoid
                && matches!(
                    entity.metadata.get(&AVATAR_MAIN_HAND),
                    Some(EntityDataValue::HumanoidArm(0))
                );
        let [main_item, off_item] = hands.map(|item| item.is_some());
        // The arms that hold a spyglass to the eye, in model order: right, left.
        let spyglass = match entity.metadata.get(&LIVING_FLAGS) {
            Some(EntityDataValue::Byte(flags)) if humanoid && flags & 1 != 0 => {
                let offhand = flags & 2 != 0;
                let held =
                    hands[usize::from(offhand)].is_some_and(|name| name.ends_with("spyglass"));
                let left = offhand != left_main;
                [held && !left, held && left]
            }
            _ => [false; 2],
        };
        let crossbow_piglin =
            name == "minecraft:piglin" && hands[0].is_some_and(|item| item == "minecraft:crossbow");
        let aggressive = !crossbow_piglin && mob_flags & 0x04 != 0;
        let piglin_arms = if name != "minecraft:piglin" {
            PiglinArms::Free
        } else if crossbow_piglin {
            entity
                .equipment
                .get(&MAIN_HAND)
                .map_or(PiglinArms::Free, |stack| {
                    if let Some(using) = pose.using {
                        let ticks = crate::v774_item_use::crossbow_charge_ticks(stack, |id| {
                            world.registries.name("minecraft:enchantment", id)
                        });
                        PiglinArms::Charging((using / ticks.max(1) as f32).min(1.0))
                    } else if crate::v774_item_use::loaded_crossbow_model(
                        "minecraft:crossbow",
                        stack,
                        |id| world.item_name(id),
                    )
                    .is_some()
                    {
                        PiglinArms::Holding
                    } else {
                        PiglinArms::Free
                    }
                })
        } else if off_item {
            PiglinArms::Admiring
        } else {
            PiglinArms::Free
        };
        let lying = matches!(
            entity.metadata.get(&6),
            Some(EntityDataValue::Pose(id)) if *id == mako_physics_v774::Pose::Sleeping.id()
        )
        .then(|| scene.water.as_ref())
        .flatten()
        .and_then(|blocks| crate::v774_view::bed_facing_yaw(blocks, absolute.to_array()));
        let mob_pose = MobPose {
            lying,
            spyglass,
            aggressive,
            bow: hands[0].is_some_and(|item| item == "minecraft:bow"),
            left_handed,
            piglin_arms,
            // The arms in model order: right, left.
            holding: if left_main {
                [off_item, main_item]
            } else {
                [main_item, off_item]
            },
            spear: {
                let [main, off] = hands.map(|item| item.is_some_and(is_spear));
                if left_main { [off, main] } else { [main, off] }
            },
            // A crouching player is drawn an eighth of a block lower.
            position: if sneaking {
                position - Vec3::Y * 0.125
            } else {
                position
            },
            body_yaw: pose.body_yaw,
            // The head turns the other way on an upside-down body.
            head_yaw: if upside_down {
                -pose.head_yaw
            } else {
                pose.head_yaw
            },
            head_pitch: if upside_down { -pose.pitch } else { pose.pitch },
            limb_swing: pose.limb_swing,
            // A fast glider's arms and legs all but stop swinging.
            limb_amount: if gliding {
                pose.limb_amount / glide::limb_damp(pose.velocity)
            } else {
                pose.limb_amount
            },
            age: pose.age,
            swing: pose.swing,
            swing_off_hand: pose.swing_off_hand != left_main,
            on_ground: entity.on_ground,
            sneaking,
            riding: self.passive.mount_of(entity.id).is_some(),
            swim: if humanoid { pose.swim } else { 0.0 },
            swimming,
            swim_in_water,
            baby,
            scale,
            show_arms,
            show_base_plate,
            stand_poses,
            upside_down: flip,
            accessories: 0,
            cape: cape_swing(pose.cape_lag, pose.body_yaw),
            gliding,
            glide_lean: pose
                .gliding
                .map_or(0.0, |ticks| (ticks * ticks / 100.0).clamp(0.0, 1.0)),
            glide_roll: if gliding {
                glide::roll(pose.body_yaw + pose.head_yaw, pose.velocity)
            } else {
                0.0
            },
            wing_spread: pose.wing_spread,
        };
        let mut accessories = 0u8;
        let mut cape_cell: Option<(u16, [u32; 2])> = None;
        let mut wing_cell: Option<(u16, [u32; 2])> = None;
        if humanoid && !entity.is_invisible() {
            let elytra_worn = entity
                .equipment
                .get(&4)
                .filter(|stack| !stack.is_empty())
                .and_then(|stack| world.item_name(stack.item_id))
                == Some("minecraft:elytra");
            let shows_cape = model_shows_cape(model.name, entity);
            let cape = if let Some(url) = cape_url.as_deref().filter(|_| shows_cape) {
                self.textures.cape_slot(url).map(|slot| (slot, [64, 64]))
            } else {
                cape_resource.as_deref().and_then(sheet_texture)
            };
            if elytra_worn {
                accessories |= 2;
                wing_cell = elytra_resource
                    .as_deref()
                    .and_then(sheet_texture)
                    .or(cape)
                    .or_else(|| sheet_texture("entity/equipment/wings/elytra"));
            } else if cape.is_some() {
                accessories |= 1;
                cape_cell = cape;
            }
        }
        let mob_pose = MobPose {
            accessories,
            ..mob_pose
        };
        model.quads_and_parts(&mob_pose, &mut self.quads, &mut self.part_mats.0);
        self.accessory_quads.clear();
        if accessories != 0 {
            let accessory = &mut self.accessory_quads;
            self.quads.retain(|quad| {
                if matches!(quad.part, "cloak" | "left_wing" | "right_wing") {
                    accessory.push(*quad);
                    false
                } else {
                    true
                }
            });
            if let Some((cell, size)) = cape_cell.or(wing_cell) {
                // The player model's texels are normalised by 64 x 64; a 64 x 32 sheet texture
                // (the elytra) needs its v stretched back.
                if size[1] == 32 {
                    for quad in &mut self.accessory_quads {
                        for uv in &mut quad.uvs {
                            uv[1] *= 2.0;
                        }
                    }
                }
                // A wing is painted on one face only. Seen from its other side the real client
                // shades that face as if it looked at the camera (dark under a crouching wing,
                // `1.21.11-shots-shadows/rest_side`).
                if accessories & 2 != 0 {
                    let eye =
                        (scene.camera.eye() - scene.camera.render_origin().as_dvec3()).as_vec3();
                    for quad in &mut self.accessory_quads {
                        if quad.normal.dot(eye - quad.corners[0]) < 0.0 {
                            quad.normal = -quad.normal;
                        }
                    }
                }
                // A cape is solid whatever its texture holds; wings cut their clear texels.
                let alpha = if accessories & 1 != 0 {
                    SOLID_ALPHA
                } else {
                    1.0
                };
                mesh.push_alpha(
                    &self.accessory_quads,
                    false,
                    cell,
                    size,
                    brightness,
                    // Neither a cape nor wings take the hurt flash (`1.21.11-shots-flash4`, a
                    // black cape stays black).
                    false,
                    [1.0; 3],
                    alpha,
                );
            }
        }
        mesh.push(&self.quads, false, slot, tex_size, brightness, pose.hurt);
        if let Some(overlay) = mob_overlay_slot(index) {
            if model.name == "minecraft:zombie_villager" {
                let (kind, profession, level) = villager_data(entity);
                let layers = [
                    Some(zombie_villager_type_slot(kind)),
                    zombie_villager_profession_slot(profession),
                    zombie_villager_level_slot(profession, level),
                ];
                for slot in layers.into_iter().flatten() {
                    mesh.push(&self.quads, true, slot, tex_size, brightness, pose.hurt);
                }
            } else {
                mesh.push(&self.quads, true, overlay, tex_size, brightness, pose.hurt);
            }
        }
        if let Some(eyes) = mob_eyes_slot(index) {
            mesh.push_emissive(&self.quads, eyes, tex_size);
        }
        for (layer, glow) in model.glow.iter().enumerate() {
            let Some(slot) = mob_glow_slot(index, layer) else {
                continue;
            };
            match glow.kind {
                GlowKind::Steady => mesh.push_emissive(&self.quads, slot, tex_size),
                kind => mesh.push_glow(&self.quads, slot, tex_size, glow_alpha(kind, pose.age)),
            }
        }
        if model.name == "minecraft:villager" {
            let (kind, profession, level) = match entity.metadata.get(&18) {
                Some(EntityDataValue::VillagerData {
                    kind,
                    profession,
                    level,
                }) => (*kind, *profession, *level),
                _ => (VILLAGER_PLAINS_INDEX as i32, 0, 1),
            };
            villager_layer_quads(&self.part_mats.0, 0.02, &mut self.armour_quads);
            mesh.push(
                &self.armour_quads,
                false,
                villager_type_slot(kind),
                VILLAGER_TEX_SIZE,
                brightness,
                pose.hurt,
            );
            if let Some(prof_slot) = villager_profession_slot(profession) {
                villager_layer_quads(&self.part_mats.0, 0.04, &mut self.armour_quads);
                mesh.push(
                    &self.armour_quads,
                    false,
                    prof_slot,
                    VILLAGER_TEX_SIZE,
                    brightness,
                    pose.hurt,
                );
            }
            if let Some(level_slot) = villager_level_slot(profession, level) {
                villager_layer_quads(&self.part_mats.0, 0.06, &mut self.armour_quads);
                mesh.push(
                    &self.armour_quads,
                    false,
                    level_slot,
                    VILLAGER_TEX_SIZE,
                    brightness,
                    pose.hurt,
                );
            }
        }
        // Armour and worn heads never take the red hurt flash (measured,
        // `1.21.11-shots-flash3` and `flash4`).
        for piece in ArmourPiece::ALL {
            let Some(stack) = entity
                .equipment
                .get(&armour::equipment_slot(piece))
                .filter(|stack| !stack.is_empty())
            else {
                continue;
            };
            let Some(worn) = world
                .item_name(stack.item_id)
                .and_then(|item| armour::worn(item, stack, piece))
            else {
                continue;
            };
            let mats = &self.part_mats.0;
            if !model.armour_quads(mats, piece, 0.0, &mut self.armour_quads) {
                break;
            }
            let quads = &self.armour_quads;
            mesh.push_tinted(
                quads,
                false,
                worn.cell,
                ARMOUR_TEX_SIZE,
                brightness,
                false,
                worn.tint,
            );
            if crate::v774_hud::glints(stack, &world.registries) {
                mesh.push_armour_glint(&self.armour_quads, glint_slot());
            }
            let trim = trims::trim_of(stack, &world.registries, worn.asset, piece.leggings_layer());
            let layers = [
                (worn.overlay, ARMOUR_OVERLAY_GROW),
                (
                    trim.and_then(|look| self.trims.cell(look)),
                    ARMOUR_TRIM_GROW,
                ),
            ];
            for (cell, grow) in layers {
                let Some(cell) = cell else {
                    continue;
                };
                model.armour_quads(&self.part_mats.0, piece, grow, &mut self.armour_quads);
                mesh.push(
                    &self.armour_quads,
                    false,
                    cell,
                    ARMOUR_TEX_SIZE,
                    brightness,
                    false,
                );
                if crate::v774_hud::glints(stack, &world.registries) {
                    mesh.push_armour_glint(&self.armour_quads, glint_slot());
                }
            }
        }
        if let Some(part) = model.part_index("head") {
            self.draw_worn_head(world, entity, part, brightness, mesh);
        }
        let shadow = Shadow {
            feet: absolute,
            radius: shadow_radius(name, baby, slime_size),
            strength: 1.0,
        };
        push_shadow(
            shadow,
            camera,
            scene.water.as_ref(),
            &mut self.shadow_boxes,
            mesh,
        );
        if burning {
            self.push_flames(name, entity, position, camera, mesh);
        }
        for (item, hand, left) in [
            (hands[0], MAIN_HAND, left_main),
            (hands[1], OFF_HAND, !left_main),
        ] {
            // A spyglass in use leaves the fist and sits at the eye on that side.
            if spyglass[usize::from(left)]
                && let (Some(item), Some(head)) = (item, model.part_index("head"))
            {
                let aside = if left { EYE_ASIDE } else { -EYE_ASIDE };
                let matrix = self.part_mats.0[head];
                self.dropped
                    .draw_worn(item, matrix, aside, brightness, mesh);
                continue;
            }
            let arm = if left { "left_arm" } else { "right_arm" };
            if let (Some(item), Some(part)) = (item, model.part_index(arm)) {
                let mut matrix = self.part_mats.0[part];
                // A skeleton's thin arm has the item in its middle, a model pixel further in than
                // the fist of a wider arm (`1.21.11-model-pose-piglin`, `arms_left`).
                if matches!(model.parts[part].anim, PartAnim::SkeletonArm { .. }) {
                    let inward = if left { -1.0 } else { 1.0 };
                    matrix *= Mat4::from_translation(Vec3::X * (inward / 16.0));
                }
                if let Some((kind, _)) = self.dropped.skull(item) {
                    if let Some(placed) = self.dropped.skull_held(item, matrix, left) {
                        let stack = entity.equipment.get(&hand);
                        self.draw_skull_item(
                            kind,
                            placed,
                            entity.uuid,
                            stack,
                            brightness,
                            false,
                            mesh,
                        );
                    }
                } else {
                    let glint = entity
                        .equipment
                        .get(&hand)
                        .is_some_and(|stack| crate::v774_hud::glints(stack, &world.registries));
                    self.dropped
                        .draw_held(item, matrix, left, brightness, glint, mesh);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::entities::LpVec3;
    use mako_protocol::v774::entities::clientbound::SpawnEntity;

    use mako_protocol::v774::slot::Slot;

    use super::*;

    fn spawn(id: i32, uuid: u128, kind: i32, x: f64, y: f64, z: f64) -> SpawnEntity {
        SpawnEntity {
            entity_id: id,
            uuid,
            kind,
            position: [x, y, z],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        }
    }

    #[test]
    fn a_cape_swings_back_when_walking_and_stays_down_when_rising() {
        let degrees = |lag, yaw| cape_swing(lag, yaw).map(f32::to_degrees);
        // South is yaw 0: ahead of the point along +Z swings it back.
        assert!((degrees([0.0, 0.0, 1.0], 0.0)[0] - 30.0).abs() < 1e-3);
        assert!((degrees([-1.0, 0.0, 0.0], 90.0)[0] - 30.0).abs() < 1e-3);
        assert_eq!(degrees([0.0, 0.0, -1.0], 0.0)[0], 0.0);
        assert!((degrees([0.0, 3.0, 0.0], 0.0)[0] + 6.0).abs() < 1e-3);
        assert!(degrees([0.0, -1.0, 0.0], 0.0)[0] > 7.0);
    }

    #[test]
    fn a_shadow_darkens_with_strength_and_fades_with_height_and_distance() {
        let alpha = |strength, height| shadow_alpha(shadow_weight(strength, 40.0), height);
        assert!((alpha(1.0, 0.6) - 0.27).abs() < 0.02);
        assert!(alpha(0.4, 0.6) < 0.03);
        assert_eq!(alpha(5.0, 0.6), 1.0);
        assert_eq!(alpha(1.0, 2.0), 0.0);
        assert!(shadow_weight(1.0, 256.0) <= 0.0);
    }

    /// Not a test: prints how long the shadows of 200 mobs take.
    #[test]
    #[ignore = "a measurement, run with --release --ignored --nocapture"]
    fn time_the_shadows_of_200_mobs() {
        let report = br#"{"minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]}}"#;
        let registry = mako_world_v774::BlockRegistry::from_blocks_report(report).unwrap();
        let table = mako_physics_v774::BlockPhysicsTable::new(&registry);
        let mut world = mako_world_v774::World::new(mako_world_v774::Dimension::OVERWORLD);
        for x in 0..48 {
            for z in 0..48 {
                world.set_block(x, 3, z, 1);
            }
        }
        let blocks = mako_physics_v774::WorldCollider::new(&world, &registry).with_table(&table);
        let camera = Camera::new(Vec3::new(8.0, 6.0, 8.0), 0.0, 0.0);
        let mut boxes = Vec::new();
        let mut mesh = EntityMeshV774::default();
        let start = std::time::Instant::now();
        for _ in 0..1000 {
            mesh.clear();
            for mob in 0..200 {
                let feet = DVec3::new(2.3 + f64::from(mob % 14), 4.0, 2.6 + f64::from(mob / 14));
                let shadow = Shadow {
                    feet,
                    radius: 0.5,
                    strength: 1.0,
                };
                push_shadow(shadow, &camera, Some(&blocks), &mut boxes, &mut mesh);
            }
        }
        println!("200 shadows: {:?} a frame", start.elapsed() / 1000);
    }

    #[test]
    fn the_own_body_carries_its_pose_and_displayed_skin_parts() {
        let empty = Slot::default();
        let mut client = EntitiesV774Client::default();
        client.set_own(Some(OwnView {
            id: 7,
            uuid: 0,
            feet: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            pose: mako_physics_v774::Pose::FallFlying,
            burning: false,
            invisible: false,
            left_handed: false,
            using: None,
            skin_parts: 0x7e,
            equipment: [&empty; 6],
        }));
        let entity = client.own.store.get(7).unwrap();
        assert_eq!(
            mako_physics_v774::pose::remote_pose(entity),
            mako_physics_v774::Pose::FallFlying
        );
        assert!(!model_shows_cape("minecraft:player", entity));
    }

    /// Two blocks on the same cells overwrite each other's texture: an item frame in view once
    /// replaced the armour textures.
    #[test]
    fn fixed_cell_blocks_do_not_overlap() {
        let blocks = [
            (dropped::item_ring_start(), dropped::ITEM_RING_SLOTS as u16),
            (armour::armour_start(), armour::ARMOUR_CELLS),
            (projectile_start(), PROJECTILE_TEXTURES.len() as u16),
            (glint_slot(), 1),
            (shadow_slot(), 1),
            (fire_slot(0), 2),
            (hanging::hanging_start(), hanging::CELLS),
            (
                super::super::banners::banner_start(),
                super::super::banners::RING_SLOTS as u16,
            ),
            (offhand_item_slot(), 1),
            (trims::trim_start(), trims::TRIM_SLOTS as u16),
            (end_crystal::crystal_slot(), 2),
        ];
        for (i, &(start, len)) in blocks.iter().enumerate() {
            for &(other, other_len) in &blocks[i + 1..] {
                assert!(
                    start + len <= other || other + other_len <= start,
                    "cells {start}+{len} and {other}+{other_len} overlap"
                );
            }
        }
        assert!(passive::region_fits());
    }

    #[test]
    fn texture_plan_covers_models_overlays_alex_and_the_ring() {
        let plan = texture_plan();
        let mut slots: Vec<u16> = plan.iter().map(|(slot, _, _)| *slot).collect();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(slots.len(), plan.len(), "slots must be unique");
        let count = model_count()
            + overlay_count()
            + eyes_count()
            + glow_count()
            + 1
            + VILLAGER_TYPES.len() as u16
            + VILLAGER_PROFESSIONS.len() as u16
            + VILLAGER_LEVELS.len() as u16
            + ZOMBIE_VILLAGER_TYPES.len() as u16
            + ZOMBIE_VILLAGER_PROFESSIONS.len() as u16
            + ZOMBIE_VILLAGER_LEVELS.len() as u16
            + EXTRA_DEFAULT_SKINS as u16;
        assert_eq!(slots.len(), usize::from(count));
        assert!(skin_ring_start() as usize + SKIN_RING_SLOTS <= usize::from(SHEET_SLOTS));
        assert!(skin_ring_start() > alex_slot());
        assert!(held_item_slot() >= skin_ring_start() + SKIN_RING_SLOTS as u16);
        assert!(usize::from(offhand_item_slot()) < usize::from(SHEET_SLOTS));
        assert!(plan.iter().any(|(_, path, _)| *path == ALEX_TEXTURE));
    }

    #[test]
    fn default_skins_follow_the_uuid_hash_the_way_the_real_client_does() {
        // Ids and the skins the real 1.21.11 client gave them (oracle run 50471418579).
        let measured = [
            ("03ba29a1-d6bd-32ba-90b2-375e4d65abc9", "slim/efe"),
            ("faa5dca3-c3d4-354b-ae1b-dde9e5a14b3b", "slim/makena"),
            ("15e4f325-c748-36a3-8c9a-e454e9162eca", "wide/ari"),
            ("40f5db53-a47a-33ee-b1f6-db0e20deded4", "wide/steve"),
            ("4b94bf2e-50a0-3844-9e30-ef8ab8d7544b", "slim/noor"),
        ];
        for (id, skin) in measured {
            let uuid = u128::from_str_radix(&id.replace('-', ""), 16).unwrap();
            let path = default_skin_path(default_skin_index(uuid));
            assert!(path.ends_with(&format!("{skin}.png")), "{id}: {path}");
            let slim = skin.starts_with("slim");
            assert_eq!(default_skin_model(uuid) == SkinModel::Slim, slim, "{id}");
            assert_eq!(
                default_slot(uuid),
                default_skin_slot(default_skin_index(uuid)),
                "{id}"
            );
        }
    }

    fn world_with_entities() -> World {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let registries = vec![Registry {
            id: "minecraft:entity_type".into(),
            entries: MOB_MODELS
                .iter()
                .map(|m| RegistryEntry {
                    id: m.name.into(),
                    data: None,
                })
                .collect(),
        }];
        world.registries = mako_world_v774::RegistryLookups::from_registries(&registries, &[])
            .expect("valid registry");
        let zombie = MOB_MODELS
            .iter()
            .position(|m| m.name == "minecraft:zombie")
            .unwrap() as i32;
        let player = MOB_MODELS
            .iter()
            .position(|m| m.name == "minecraft:player")
            .unwrap() as i32;
        world.entities.spawn(&spawn(1, 10, zombie, 2.0, 64.0, 0.0));
        world.entities.spawn(&spawn(2, 11, player, 4.0, 64.0, 0.0));
        world
            .entities
            .spawn(&spawn(3, 12, zombie + 1000, 6.0, 64.0, 0.0));
        world
            .entities
            .spawn(&spawn(4, 13, zombie, 500.0, 64.0, 0.0));
        world
    }

    #[test]
    fn fill_skips_unknown_kinds_the_local_player_and_out_of_range_entities() {
        let world = world_with_entities();
        let zombie_quads = mob_model("minecraft:zombie").unwrap().quad_count();
        let player_quads = mob_model("minecraft:player").unwrap().quad_count();

        let mut client = EntitiesV774Client::default();
        let facing_entities =
            Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        assert!(facing_entities.forward().x > 0.9);
        let mut mesh = EntityMeshV774::default();
        client.fill(
            &EntityScene {
                world: &world,
                camera: &facing_entities,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                render_distance: 8,
                water: None,
            },
            &mut mesh,
        );
        // Each entity also gets its single-quad ground shadow.
        assert_eq!(mesh.quad_count(), zombie_quads + player_quads + 2);

        client.fill(
            &EntityScene {
                world: &world,
                camera: &facing_entities,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 1,
                render_distance: 8,
                water: None,
            },
            &mut mesh,
        );
        assert_eq!(mesh.quad_count(), player_quads + 1);

        let facing_away = Camera::new(Vec3::new(0.0, 64.0, 0.0), std::f32::consts::FRAC_PI_2, 0.0);
        assert!(facing_away.forward().x < -0.9);
        client.fill(
            &EntityScene {
                world: &world,
                camera: &facing_away,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                render_distance: 8,
                water: None,
            },
            &mut mesh,
        );
        assert!(mesh.is_empty());
    }

    #[test]
    fn the_eighteen_default_skins_have_cells_of_their_own() {
        assert_eq!(default_skin_slot(0), alex_slot());
        assert_eq!(default_skin_slot(15), steve_slot());
        let mut slots: Vec<u16> = (0..18).map(default_skin_slot).collect();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(slots.len(), 18);
        let planned: Vec<u16> = texture_plan().iter().map(|(slot, _, _)| *slot).collect();
        for index in 0..18 {
            let slot = default_skin_slot(index);
            if index != 15 {
                // Steve's cell is the player model's own texture, planned with the models.
                assert!(planned.contains(&slot), "default skin {index}");
            }
            assert!(slot < skin_ring_start());
        }
    }

    #[test]
    fn dinnerbone_and_grumm_mobs_turn_upside_down_by_their_plain_name() {
        use mako_protocol::v774::metadata::EntityDataEntry;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;
        let mut world = world_with_entities();
        let named = |world: &mut World, name: Nbt| {
            world.entities.apply_metadata(&SetEntityData {
                entity_id: 1,
                entries: vec![EntityDataEntry {
                    index: META_CUSTOM_NAME,
                    value: EntityDataValue::OptionalComponent(Some(Box::new(name))),
                }],
            });
        };
        let zombie = |world: &World| {
            let entity = world.entities.iter().find(|e| e.id == 1).unwrap();
            upside_down(world, entity, "minecraft:zombie")
        };
        assert!(!zombie(&world));
        named(&mut world, Nbt::String("Dinnerbone".into()));
        assert!(zombie(&world));
        named(&mut world, Nbt::String("Grumm".into()));
        assert!(zombie(&world));
        named(
            &mut world,
            Nbt::Compound(vec![("text".into(), Nbt::String("Grumm".into()))]),
        );
        assert!(zombie(&world));
        named(&mut world, Nbt::String("dinnerbone".into()));
        assert!(!zombie(&world));
    }

    #[test]
    fn a_burning_entity_gets_flames_when_the_fire_frames_are_there() {
        use mako_protocol::v774::metadata::EntityDataEntry;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;
        let mut world = world_with_entities();
        let zombie_quads = mob_model("minecraft:zombie").unwrap().quad_count();
        let size = entity_size("minecraft:zombie").unwrap();
        let layers = mako_render::v774::layer_count(size.width, size.height);
        assert_eq!(layers, 6);
        world.entities.apply_metadata(&SetEntityData {
            entity_id: 1,
            entries: vec![EntityDataEntry {
                index: 0,
                value: EntityDataValue::Byte(0x01),
            }],
        });
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let scene = EntityScene {
            world: &world,
            camera: &camera,
            aspect: 16.0 / 9.0,
            dt: 0.05,
            local_id: 2,
            render_distance: 8,
            water: None,
        };
        let mut client = EntitiesV774Client::default();
        let mut mesh = EntityMeshV774::default();
        client.fill(&scene, &mut mesh);
        assert_eq!(mesh.quad_count(), zombie_quads + 1);
        client.set_flames(true);
        client.fill(&scene, &mut mesh);
        assert_eq!(mesh.quad_count(), zombie_quads + 1 + layers);
    }

    fn burning_zombie_quads(entries: Vec<(u8, EntityDataValue)>) -> (usize, usize) {
        use mako_protocol::v774::metadata::EntityDataEntry;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;
        let mut world = world_with_entities();
        world.entities.apply_metadata(&SetEntityData {
            entity_id: 1,
            entries: entries
                .into_iter()
                .map(|(index, value)| EntityDataEntry { index, value })
                .collect(),
        });
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let scene = EntityScene {
            world: &world,
            camera: &camera,
            aspect: 16.0 / 9.0,
            dt: 0.05,
            local_id: 2,
            render_distance: 8,
            water: None,
        };
        let mut client = EntitiesV774Client::default();
        client.set_flames(true);
        let mut mesh = EntityMeshV774::default();
        client.fill(&scene, &mut mesh);
        (
            mesh.quad_count(),
            mob_model("minecraft:zombie").unwrap().quad_count(),
        )
    }

    #[test]
    fn an_invisible_burning_entity_shows_only_its_flames() {
        let (quads, _) = burning_zombie_quads(vec![(0, EntityDataValue::Byte(0x21))]);
        let size = entity_size("minecraft:zombie").unwrap();
        assert_eq!(
            quads,
            mako_render::v774::layer_count(size.width, size.height)
        );
        let (quads, _) = burning_zombie_quads(vec![(0, EntityDataValue::Byte(0x20))]);
        assert_eq!(quads, 0);
    }

    #[test]
    fn a_baby_burns_with_the_flames_of_its_own_hitbox() {
        let (adult, _) = burning_zombie_quads(vec![(0, EntityDataValue::Byte(0x01))]);
        let (adult_unlit, _) = burning_zombie_quads(Vec::new());
        let (baby, _) = burning_zombie_quads(vec![
            (0, EntityDataValue::Byte(0x01)),
            (16, EntityDataValue::Boolean(true)),
        ]);
        // Each against itself unlit: the flames are the only difference.
        let (baby_unlit, _) = burning_zombie_quads(vec![(16, EntityDataValue::Boolean(true))]);
        let size = entity_size("minecraft:zombie").unwrap();
        let half = mako_world_v774::sizes::baby_hitbox_scale("minecraft:zombie");
        assert_eq!(
            adult - adult_unlit,
            mako_render::v774::layer_count(size.width, size.height)
        );
        assert_eq!(
            baby - baby_unlit,
            mako_render::v774::layer_count(size.width * half, size.height * half)
        );
    }

    fn strip(frames: u32, fill: u8) -> Image {
        Image {
            width: 16,
            height: 16 * frames,
            rgba: vec![fill; (16 * 16 * 4 * frames) as usize],
        }
    }

    #[test]
    fn the_fire_animation_writes_a_frame_only_when_it_changes() {
        assert!(FireAnimation::new([(strip(4, 1), 1), (strip(3, 2), 1)]).is_some());
        let mut lopsided = strip(4, 1);
        lopsided.height += 1;
        assert!(FireAnimation::new([(lopsided, 1), (strip(3, 2), 1)]).is_none());
        let mut fire = FireAnimation::new([(strip(4, 1), 2), (strip(3, 2), 1)]).unwrap();
        let log = std::cell::RefCell::new(Vec::new());
        let record = |slot, size: [u32; 2], rgba: &[u8]| {
            log.borrow_mut().push((slot, size, rgba.len()));
            true
        };
        fire.update(0.0, &record);
        fire.update(0.9, &record);
        assert_eq!(log.borrow().len(), 2);
        fire.update(1.0, &record);
        let writes = log.borrow();
        assert_eq!(writes.len(), 3);
        assert_eq!(writes[2].0, fire_slot(1));
        assert_eq!(writes[0], (fire_slot(0), [16, 16], 16 * 16 * 4));
        assert_eq!(fire.overlay_frame(4.0), 1);
        assert_eq!(fire.overlay_frame(5.0), 2);
        assert_eq!(fire.overlay_frame(6.0), 0);
    }

    #[test]
    fn fill_culls_beyond_render_distance_and_tracks_spawns_and_removes() {
        let mut world = world_with_entities();
        let zombie_quads = mob_model("minecraft:zombie").unwrap().quad_count();
        let player_quads = mob_model("minecraft:player").unwrap().quad_count();
        let mut client = EntitiesV774Client::default();
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let mut mesh = EntityMeshV774::default();
        client.fill(
            &EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                render_distance: 1,
                water: None,
            },
            &mut mesh,
        );
        assert_eq!(
            mesh.quad_count(),
            zombie_quads + player_quads + 2,
            "render distance 1 keeps the close zombie and player but culls the one 500 blocks away"
        );

        let zombie = MOB_MODELS
            .iter()
            .position(|m| m.name == "minecraft:zombie")
            .unwrap() as i32;
        world.entities.spawn(&spawn(5, 14, zombie, 8.0, 64.0, 0.0));
        client.fill(
            &EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                render_distance: 8,
                water: None,
            },
            &mut mesh,
        );
        assert_eq!(mesh.quad_count(), zombie_quads * 2 + player_quads + 3);
        world.entities.remove(
            &mako_protocol::v774::entities::clientbound::RemoveEntities {
                entity_ids: vec![5],
            },
        );
        client.fill(
            &EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                render_distance: 8,
                water: None,
            },
            &mut mesh,
        );
        assert_eq!(mesh.quad_count(), zombie_quads + player_quads + 2);
    }

    #[test]
    fn dropped_items_fill_the_mesh_once_prepared() {
        use mako_assets::{HELD_ATLAS, HeldModel, HeldQuad, ItemDisplay};
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        use mako_protocol::v774::metadata::EntityDataEntry;
        use mako_protocol::v774::metadata::EntityDataValue;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;

        let entry = |id: &str| RegistryEntry {
            id: id.into(),
            data: None,
        };
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.registries = mako_world_v774::RegistryLookups::from_registries(
            &[
                Registry {
                    id: "minecraft:entity_type".into(),
                    entries: vec![entry("minecraft:player"), entry("minecraft:item")],
                },
                Registry {
                    id: "minecraft:item".into(),
                    entries: vec![entry("minecraft:air"), entry("minecraft:stone")],
                },
            ],
            &[],
        )
        .expect("valid registry");
        world.entities.spawn(&spawn(7, 70, 1, 2.0, 64.0, 0.0));
        let mut sprite_for = |_: &str| {
            Some(HeldSprite {
                model: HeldModel {
                    quads: vec![HeldQuad {
                        corners: [
                            [0.0, 1.0, 0.5],
                            [1.0, 1.0, 0.5],
                            [1.0, 0.0, 0.5],
                            [0.0, 0.0, 0.5],
                        ],
                        uv: [[1.0, 1.0], [17.0, 1.0], [17.0, 17.0], [1.0, 17.0]],
                        normal: [0.0, 0.0, 1.0],
                        tint: 255,
                    }],
                    block: false,
                    frame_turned: false,
                    third_person: ItemDisplay::default(),
                    first_person: ItemDisplay::default(),
                    head: ItemDisplay::default(),
                },
                special: None,
                first_person_left: None,
                contexts: Box::default(),
                atlas: Image {
                    width: HELD_ATLAS,
                    height: HELD_ATLAS,
                    rgba: vec![255; (HELD_ATLAS * HELD_ATLAS * 4) as usize],
                },
            })
        };
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        fn scene<'a>(world: &'a World, camera: &'a Camera) -> EntityScene<'a> {
            EntityScene {
                world,
                camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                render_distance: 8,
                water: None,
            }
        }
        let mut client = EntitiesV774Client::default();
        let mut mesh = EntityMeshV774::default();
        client.prepare_items(&world, [0.0, 64.0, 0.0], 64.0, &mut sprite_for);
        client.fill(&scene(&world, &camera), &mut mesh);
        assert!(mesh.is_empty(), "no stack yet");

        world.entities.apply_metadata(&SetEntityData {
            entity_id: 7,
            entries: vec![EntityDataEntry {
                index: 8,
                value: EntityDataValue::ItemStack(Box::new(Slot {
                    count: 20,
                    item_id: 1,
                    ..Default::default()
                })),
            }],
        });
        client.prepare_items(&world, [0.0, 64.0, 0.0], 64.0, &mut sprite_for);
        assert_eq!(client.drain_item_uploads().count(), 1);
        client.fill(&scene(&world, &camera), &mut mesh);
        assert_eq!(
            mesh.quad_count(),
            4,
            "twenty items are drawn as three copies and a shadow"
        );
        client.prepare_items(&world, [0.0, 64.0, 0.0], 64.0, &mut sprite_for);
        assert_eq!(client.drain_item_uploads().count(), 0, "baked only once");
    }

    struct OpenAir;

    impl CollisionWorld for OpenAir {
        fn block_physics(&self, _: i32, _: i32, _: i32) -> mako_physics_v774::BlockPhysics {
            mako_physics_v774::BlockPhysics::AIR
        }

        fn block_boxes(&self, _: i32, _: i32, _: i32, _: &mut Vec<mako_physics_v774::Aabb>) {}

        fn is_loaded(&self, _: i32, _: i32) -> bool {
            true
        }
    }

    #[test]
    fn projectiles_fly_between_updates_and_draw_their_models() {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        use mako_protocol::v774::entities::LpVec3;

        let entry = |id: &str| RegistryEntry {
            id: id.into(),
            data: None,
        };
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.registries = mako_world_v774::RegistryLookups::from_registries(
            &[Registry {
                id: "minecraft:entity_type".into(),
                entries: vec![entry("minecraft:arrow"), entry("minecraft:trident")],
            }],
            &[],
        )
        .expect("valid registry");
        let mut arrow = spawn(1, 10, 0, 4.0, 64.0, 0.0);
        arrow.velocity = LpVec3([1.0, 0.0, 0.0]);
        world.entities.spawn(&arrow);
        world.entities.spawn(&spawn(2, 11, 1, 6.0, 64.0, 2.0));
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let mut client = EntitiesV774Client::default();
        let mut mesh = EntityMeshV774::default();
        let local = (99, [0.0, 65.62, 0.0]);
        client.advance_projectiles(0.0, &world, &OpenAir, local);
        for _ in 0..4 {
            client.advance_projectiles(0.05, &world, &OpenAir, local);
        }
        let (kind, pose) = client.projectiles.sample(1).expect("the arrow is tracked");
        assert_eq!(kind, mako_physics_v774::ProjectileKind::Arrow);
        assert!(pose.position[0] > 6.9, "it flew on: {:?}", pose.position);
        assert!(pose.position[1] < 64.0, "and fell");
        client.fill(
            &EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                render_distance: 8,
                water: None,
            },
            &mut mesh,
        );
        assert_eq!(mesh.quad_count(), 6 + 5 * 6, "an arrow and a trident");
        world.entities.remove(
            &mako_protocol::v774::entities::clientbound::RemoveEntities {
                entity_ids: vec![1],
            },
        );
        client.advance_projectiles(0.05, &world, &OpenAir, local);
        assert!(client.projectiles.sample(1).is_none());
    }

    #[test]
    fn arrows_leave_the_trails_the_real_client_showed() {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        use mako_protocol::v774::metadata::EntityDataValue;

        // `1.21.11-arrow-particles`: a tipped arrow sheds two effect particles a tick in the air
        // and one on every fifth tick it sits stuck, from the first; a
        // critical arrow throws four crit particles a tick.
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.registries = mako_world_v774::RegistryLookups::from_registries(
            &[Registry {
                id: "minecraft:entity_type".into(),
                entries: vec![RegistryEntry {
                    id: "minecraft:arrow".into(),
                    data: None,
                }],
            }],
            &[],
        )
        .expect("valid registry");
        world.entities.spawn(&spawn(1, 10, 0, 4.0, 64.0, 0.0));
        let arrow = world.entities.get_mut(1).expect("spawned");
        arrow.metadata.insert(11, EntityDataValue::Int(-13_374_465));
        arrow.metadata.insert(8, EntityDataValue::Byte(1));
        let mut client = EntitiesV774Client::default();
        let local = (99, [0.0, 65.62, 0.0]);
        client.advance_projectiles(0.0, &world, &OpenAir, local);
        for _ in 0..3 {
            client.advance_projectiles(0.05, &world, &OpenAir, local);
        }
        let trails: Vec<_> = client.drain_arrow_trails().collect();
        let crits = trails
            .iter()
            .filter(|t| matches!(t, projectiles::Trail::Crit { .. }))
            .count();
        let tipped: Vec<u8> = trails
            .iter()
            .filter_map(|t| match t {
                projectiles::Trail::Tipped { count, colour, .. } => {
                    assert_eq!(*colour, -13_374_465);
                    Some(*count)
                }
                _ => None,
            })
            .collect();
        assert_eq!(crits, 3);
        assert_eq!(tipped, vec![2, 2, 2]);
        // Stuck: one particle on the first tick and the fifth after.
        world
            .entities
            .get_mut(1)
            .expect("spawned")
            .metadata
            .insert(10, EntityDataValue::Boolean(true));
        let mut stuck = Vec::new();
        for age in 4..=13 {
            client.advance_projectiles(0.05, &world, &OpenAir, local);
            let counts: Vec<u8> = client
                .drain_arrow_trails()
                .filter_map(|t| match t {
                    projectiles::Trail::Tipped { count, .. } => Some(count),
                    _ => None,
                })
                .collect();
            if !counts.is_empty() {
                stuck.push((age, counts));
            }
        }
        assert_eq!(stuck, vec![(4, vec![1]), (9, vec![1])]);
    }

    #[test]
    fn projectile_textures_sit_after_the_armour_inside_the_sheet() {
        let cells: Vec<u16> = projectile_textures().map(|(cell, _)| cell).collect();
        assert_eq!(cells.len(), 4);
        assert_eq!(cells[0], armour::armour_start() + armour::ARMOUR_CELLS);
        assert!(usize::from(*cells.last().unwrap()) < usize::from(SHEET_SLOTS));
    }

    #[test]
    fn the_glint_cell_follows_the_projectile_textures_and_the_shadow_follows_it() {
        assert_eq!(
            glint_slot(),
            projectile_start() + projectiles::GLINT_CELL,
            "draw_model finds the glint from the projectile start"
        );
        assert_eq!(shadow_slot(), glint_slot() + 1);
        assert!(usize::from(fire_slot(1)) < usize::from(SHEET_SLOTS));
    }

    #[test]
    fn night_dims_entities_against_full_daylight() {
        let world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let mut client = EntitiesV774Client::default();
        let mut lighting = mako_render::Lighting::FULL;
        lighting.sky_rg = 1.0;
        lighting.sky_b = 1.0;
        client.set_lighting(lighting);
        let day = client.brightness(&world, Vec3::new(0.0, 64.0, 0.0));
        lighting.sun = 0.2;
        client.set_lighting(lighting);
        let night = client.brightness(&world, Vec3::new(0.0, 64.0, 0.0));
        assert_eq!(day, 1.0);
        assert!(night < 0.5, "{night}");
    }

    #[test]
    fn block_light_tints_an_entity_warm_until_it_is_bright() {
        let client = EntitiesV774Client::default();
        let mut lighting = mako_render::Lighting::FULL;
        lighting.sky_rg = 1.0;
        lighting.sky_b = 1.0;
        lighting.sun = 0.0;
        let low = lighting.light(0, 6);
        let high = lighting.light(0, 13);
        assert!(low[2] / low[0] < 0.7, "{low:?}");
        assert!(high[2] / high[0] > low[2] / low[0], "{high:?}");
        let _ = client;
    }

    #[test]
    fn warden_heart_beats_every_forty_ticks_and_fades_in_ten() {
        let beat = HEART_BEAT_AGE;
        assert!((glow_alpha(GlowKind::Heart, beat) - 1.0).abs() < 1e-5);
        assert!((glow_alpha(GlowKind::Heart, beat + 5.0) - 0.5).abs() < 1e-5);
        assert_eq!(glow_alpha(GlowKind::Heart, beat + 20.0), 0.0);
        assert!((glow_alpha(GlowKind::Heart, beat + 40.0) - 1.0).abs() < 1e-4);
        let peak = glow_alpha(GlowKind::Spots(1), 44.5);
        let trough = glow_alpha(GlowKind::Spots(1), 44.5 + 31.4159);
        assert!((peak - 0.06).abs() < 1e-4 && (trough - 0.01).abs() < 1e-3);
        assert_eq!(glow_alpha(GlowKind::Spots(0), 12.0), 0.02);
    }

    #[test]
    fn glow_and_zombie_villager_cells_do_not_overlap_the_rest() {
        let plan = texture_plan();
        let mut slots: Vec<u16> = plan.iter().map(|(slot, _, _)| *slot).collect();
        let total = slots.len();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(slots.len(), total, "every texture has its own cell");
        assert!(zombie_villager_start() > alex_slot());
        assert!(skin_ring_start() > zombie_villager_level_slot(1, 1).unwrap());
        assert!(mob_glow_slot(model_index_of("minecraft:warden"), 3).is_some());
    }

    fn model_index_of(name: &str) -> usize {
        MOB_MODELS.iter().position(|m| m.name == name).unwrap()
    }

    #[test]
    fn brightness_uses_the_better_of_sky_and_block_light() {
        let world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let client = EntitiesV774Client::default();
        let bright = client.brightness(&world, Vec3::new(0.0, 64.0, 0.0));
        assert_eq!(bright, 1.0);
    }

    fn textures_property(json: &str) -> Vec<ProfileProperty> {
        use base64::Engine;
        vec![ProfileProperty {
            name: "textures".into(),
            value: base64::engine::general_purpose::STANDARD.encode(json),
            signature: None,
        }]
    }

    const SKIN_URL: &str = "http://textures.minecraft.net/texture/aa11";

    fn world_with_player(uuid: u128, properties: Vec<ProfileProperty>) -> World {
        use mako_protocol::v774::entities::clientbound::{
            ACTION_ADD_PLAYER, PlayerInfoEntry, PlayerInfoUpdate,
        };
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        world.players.apply_update(&PlayerInfoUpdate {
            actions: ACTION_ADD_PLAYER,
            entries: vec![PlayerInfoEntry {
                uuid,
                name: Some("Npc".into()),
                properties,
                ..Default::default()
            }],
        });
        world
    }

    #[test]
    fn an_npc_keeps_its_skin_after_the_server_removes_it_from_the_list() {
        use mako_protocol::v774::entities::clientbound::PlayerInfoRemove;
        let uuid = 77;
        let mut world = world_with_player(
            uuid,
            textures_property(&format!(
                r#"{{"textures":{{"SKIN":{{"url":"{SKIN_URL}","metadata":{{"model":"slim"}}}}}}}}"#
            )),
        );
        let (mut skins, mut own) = (SkinProperties::default(), OwnProfile::default());
        let listed = player_skin_of(&mut skins, &mut own, &world, uuid).expect("listed");
        assert_eq!(listed.url.as_deref(), Some(SKIN_URL));
        world.players.apply_remove(&PlayerInfoRemove {
            players: vec![uuid],
        });
        let kept = player_skin_of(&mut skins, &mut own, &world, uuid).expect("kept");
        assert_eq!(kept.url.as_deref(), Some(SKIN_URL));
        assert_eq!(kept.model, SkinModel::Slim);
        assert!(player_skin_of(&mut skins, &mut own, &world, 78).is_none());
    }

    #[test]
    fn the_own_skin_comes_from_the_account_profile_when_the_server_gives_none() {
        let uuid = 0x1234_5678_9abc_4def_8123_4567_89ab_cdefu128;
        let world = world_with_player(uuid, Vec::new());
        let (mut skins, mut own) = (SkinProperties::default(), OwnProfile::default());
        own.set(uuid, |_| {
            Some(ParsedSkin {
                value: String::new(),
                url: Some(SKIN_URL.into()),
                cape_url: None,
                model: SkinModel::Slim,
            })
        });
        let mut found = None;
        for _ in 0..200 {
            found = player_skin_of(&mut skins, &mut own, &world, uuid).map(|p| p.model);
            if found.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(found, Some(SkinModel::Slim));
        // Other players never take the own profile.
        assert!(player_skin_of(&mut skins, &mut own, &world, uuid + 1).is_none());
    }

    #[test]
    fn offline_and_dev_ids_are_not_looked_up_at_mojang() {
        assert!(fetch_own_profile(0xe6fe4328f87735aa9a4415294b77b1e6).is_none());
    }

    #[test]
    fn a_failed_texture_is_requested_again_after_a_while() {
        let mut textures = EntityTextures::default();
        let hash = "aa11";
        textures
            .states
            .insert(hash.into(), SkinState::Missing(Instant::now()));
        assert!(textures.skin_slot(SKIN_URL).is_none());
        assert!(matches!(
            textures.states.get(hash),
            Some(SkinState::Missing(_))
        ));
        let Some(old) = Instant::now().checked_sub(RETRY_AFTER * 2) else {
            return;
        };
        textures.states.insert(hash.into(), SkinState::Missing(old));
        // Cache off so the test stays off the network: the worker has no cache and the download
        // fails by itself, but the state must have left "Missing(old)" for a new request.
        textures.cache = None;
        let _ = textures.skin_slot(SKIN_URL);
        assert!(!matches!(
            textures.states.get(hash),
            Some(SkinState::Missing(at)) if *at == old
        ));
    }

    fn url(index: usize) -> String {
        format!("http://textures.minecraft.net/texture/{index:04x}")
    }

    fn offline_textures() -> (EntityTextures, Receiver<Job>) {
        let mut textures = EntityTextures::default();
        let (jobs, rx) = channel();
        textures.jobs = Some(jobs);
        (textures, rx)
    }

    fn answer(textures: &EntityTextures, jobs: &Receiver<Job>) -> usize {
        let mut answered = 0;
        while let Ok(job) = jobs.try_recv() {
            let done = Done {
                hash: job.hash,
                image: Some(Image {
                    width: 64,
                    height: 64,
                    rgba: vec![255; 64 * 64 * 4],
                }),
                cape: job.cape,
            };
            assert!(textures.done_tx.send(done).is_ok());
            answered += 1;
        }
        answered
    }

    fn fill_cells(textures: &mut EntityTextures, jobs: &Receiver<Job>) {
        for index in 0..SKIN_CELLS {
            assert!(textures.skin_slot(&url(index)).is_none());
        }
        assert_eq!(answer(textures, jobs), SKIN_CELLS);
        assert_eq!(textures.drain_uploads().count(), SKIN_CELLS);
    }

    #[test]
    fn the_skin_cells_are_apart_from_every_other_cell() {
        let cells: std::collections::HashSet<u16> =
            (0..SKIN_CELLS).map(EntityTextures::ring_slot).collect();
        assert_eq!(cells.len(), SKIN_CELLS);
        let dragon = [0, 1, 16, 17].map(|offset| dragon_slot() + offset);
        for cell in cells {
            assert!(cell < SHEET_SLOTS);
            assert!(!dragon.contains(&cell));
            assert!(cell != end_crystal::crystal_slot() && cell != end_crystal::beam_slot());
            assert!(cell < trims::trim_start() || cell > end_crystal::beam_slot());
            assert!(cell != held_item_slot() && cell != offhand_item_slot());
        }
    }

    #[test]
    fn more_skins_than_cells_settle() {
        let (mut textures, jobs) = offline_textures();
        let wanted = SKIN_CELLS + 20;
        let mut sent = 0;
        for _ in 0..50 {
            textures.drain_uploads();
            let ready = (0..wanted)
                .filter(|&index| textures.skin_slot(&url(index)).is_some())
                .count();
            assert!(sent == 0 || ready == SKIN_CELLS);
            sent += answer(&textures, &jobs);
        }
        assert_eq!(sent, SKIN_CELLS);
    }

    #[test]
    fn a_waiting_skin_gets_the_cell_used_longest_ago() {
        let (mut textures, jobs) = offline_textures();
        fill_cells(&mut textures, &jobs);
        for frame in 0..10 {
            textures.drain_uploads();
            for index in 0..SKIN_CELLS {
                if index != 7 && (index != 3 || frame < 3) {
                    assert!(textures.skin_slot(&url(index)).is_some());
                }
            }
        }
        assert!(textures.skin_slot(&url(SKIN_CELLS)).is_none());
        assert_eq!(answer(&textures, &jobs), 1);
        let slots: Vec<u16> = textures.drain_uploads().map(|(slot, _)| slot).collect();
        assert_eq!(slots, vec![EntityTextures::ring_slot(7)]);
    }

    #[test]
    fn a_face_takes_no_cell_and_loads_once() {
        let (mut textures, jobs) = offline_textures();
        textures.request_face(&url(1));
        textures.request_face(&url(1));
        assert_eq!(answer(&textures, &jobs), 1);
        assert_eq!(textures.drain_uploads().count(), 0);
        assert!(textures.ring.iter().all(Option::is_none));
        assert_eq!(textures.faces.drain(..).count(), 1);
        textures.request_face(&url(1));
        assert_eq!(textures.faces.drain(..).count(), 1);
        assert_eq!(answer(&textures, &jobs), 0);
        assert!(textures.skin_slot(&url(1)).is_none());
        assert_eq!(answer(&textures, &jobs), 1);
        assert_eq!(textures.drain_uploads().count(), 1);
        assert!(textures.skin_slot(&url(1)).is_some());
    }

    #[test]
    fn a_body_takes_over_a_face_still_loading() {
        let (mut textures, jobs) = offline_textures();
        textures.request_face(&url(1));
        assert!(textures.skin_slot(&url(1)).is_none());
        assert_eq!(answer(&textures, &jobs), 1);
        assert_eq!(textures.drain_uploads().count(), 1);
        assert_eq!(textures.faces.len(), 1);
    }

    #[test]
    fn the_own_skin_gets_a_cell_when_all_are_in_use() {
        let (mut textures, jobs) = offline_textures();
        fill_cells(&mut textures, &jobs);
        let own = url(SKIN_CELLS);
        assert!(textures.own_skin_slot(&own).is_none());
        assert_eq!(answer(&textures, &jobs), 1);
        assert_eq!(textures.drain_uploads().count(), 1);
        for _ in 0..10 {
            textures.drain_uploads();
        }
        for index in SKIN_CELLS + 1..3 * SKIN_CELLS {
            let _ = textures.skin_slot(&url(index));
        }
        answer(&textures, &jobs);
        textures.drain_uploads();
        assert!(textures.own_skin_slot(&own).is_some());
    }

    #[test]
    fn the_scale_attribute_scales_the_model_within_its_range() {
        let mut store = mako_world_v774::EntityStore::new();
        store.spawn(&spawn(1, 1, 0, 0.0, 0.0, 0.0));
        let mut client = EntitiesV774Client::default();
        let scale = |client: &EntitiesV774Client, store: &mako_world_v774::EntityStore| {
            client.attribute_scale(store.get(1).unwrap())
        };
        assert_eq!(scale(&client, &store), 1.0, "no attribute known");
        client.set_scale_attribute(Some(25));
        assert_eq!(scale(&client, &store), 1.0, "none set on the entity");
        for (base, wanted) in [(3.0, 3.0), (0.0, 0.0625), (100.0, 16.0), (f64::NAN, 1.0)] {
            store.get_mut(1).unwrap().attributes.insert(
                25,
                mako_world_v774::AttributeInstance {
                    base,
                    modifiers: Default::default(),
                },
            );
            assert_eq!(scale(&client, &store), wanted, "{base}");
        }
    }

    #[test]
    fn skin_properties_are_decoded_once_and_again_when_they_change() {
        let mut skins = SkinProperties::default();
        let classic = textures_property(
            r#"{"textures":{"SKIN":{"url":"http://textures.minecraft.net/texture/aa11"}}}"#,
        );
        let parsed = skins.get(5, &classic).expect("decoded");
        assert_eq!(
            parsed.url.as_deref(),
            Some("http://textures.minecraft.net/texture/aa11")
        );
        assert_eq!(parsed.model, SkinModel::Classic);
        // A stale entry would keep the old url: the cache must follow the value.
        let slim = textures_property(
            r#"{"textures":{"SKIN":{"url":"http://textures.minecraft.net/texture/bb22","metadata":{"model":"slim"}}}}"#,
        );
        let parsed = skins.get(5, &slim).expect("decoded");
        assert_eq!(
            parsed.url.as_deref(),
            Some("http://textures.minecraft.net/texture/bb22")
        );
        assert_eq!(parsed.model, SkinModel::Slim);
        assert_eq!(skins.parsed.len(), 1);
        let again = skins.get(5, &slim).expect("cached");
        assert_eq!(again.model, SkinModel::Slim);
        assert!(skins.get(6, &[]).is_none(), "no textures property");
        let broken = vec![ProfileProperty {
            name: "textures".into(),
            value: "not base64".into(),
            signature: None,
        }];
        let parsed = skins
            .get(7, &broken)
            .expect("kept so it is not parsed again");
        assert_eq!(parsed.url, None);
    }

    #[test]
    fn slime_armor_stand_mannequin_and_villager_metadata_wire_to_mesh() {
        use mako_protocol::v774::metadata::EntityDataEntry;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;

        let mut world = world_with_entities();
        let kind_of =
            |name: &str| MOB_MODELS.iter().position(|m| m.name == name).expect(name) as i32;
        let slime_id = 10;
        let stand_id = 11;
        let mannequin_id = 12;
        let villager_id = 13;
        world.entities.spawn(&spawn(
            slime_id,
            100,
            kind_of("minecraft:slime"),
            4.0,
            64.0,
            0.0,
        ));
        world.entities.apply_metadata(&SetEntityData {
            entity_id: slime_id,
            entries: vec![EntityDataEntry {
                index: 16,
                value: EntityDataValue::Int(2),
            }],
        });
        world.entities.spawn(&spawn(
            stand_id,
            101,
            kind_of("minecraft:armor_stand"),
            4.0,
            64.0,
            2.0,
        ));
        world.entities.spawn(&spawn(
            mannequin_id,
            102,
            kind_of("minecraft:mannequin"),
            4.0,
            64.0,
            -2.0,
        ));
        world.entities.apply_metadata(&SetEntityData {
            entity_id: mannequin_id,
            entries: vec![EntityDataEntry {
                index: 6,
                value: EntityDataValue::Pose(5),
            }],
        });
        world.entities.spawn(&spawn(
            villager_id,
            103,
            kind_of("minecraft:villager"),
            6.0,
            64.0,
            0.0,
        ));
        world.entities.apply_metadata(&SetEntityData {
            entity_id: villager_id,
            entries: vec![EntityDataEntry {
                index: 18,
                value: EntityDataValue::VillagerData {
                    kind: 2,
                    profession: 5,
                    level: 2,
                },
            }],
        });

        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), -std::f32::consts::FRAC_PI_2, 0.0);
        let mut client = EntitiesV774Client::default();
        let mut mesh = EntityMeshV774::default();
        client.fill(
            &EntityScene {
                world: &world,
                camera: &camera,
                aspect: 16.0 / 9.0,
                dt: 0.05,
                local_id: 99,
                render_distance: 8,
                water: None,
            },
            &mut mesh,
        );
        // Existing zombie(36+1) + player(72+1) + slime(30+1) + stand(48+0) + mannequin(72+1) + villager(54 + 3*60 + 1)
        assert_eq!(
            mesh.quad_count(),
            (36 + 1) + (72 + 1) + (30 + 1) + 48 + (72 + 1) + (54 + 180 + 1)
        );
        assert_eq!(shadow_radius("minecraft:slime", false, 2), 0.5);
        assert_eq!(shadow_radius("minecraft:husk", true, 1), 0.25);
    }
}
