use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::v774_motion_sounds::{self, Motion, MotionKind, MotionSound, StepTracker};
use glam::DVec3;
use mako_physics_v774::Direction as Dir;
use mako_physics_v774::collision::push_block_boxes;
use mako_physics_v774::dig::{self, DigBlock, DigState};
use mako_physics_v774::{
    Aabb, BlockHit, BlockKind, Boat, Click, CollisionWorld, EntityHit, EntityUse, EntityUseState,
    Glide, Input, InteractionPacket, Interactor, ItemCooldowns, ItemUser, JumpCharge, MAIN_HAND,
    MountKind, MountStats, MovePacket, OFF_HAND, PLAYER_RIDING_OFFSET, PickTarget, Player, Posture,
    Pusher, Rear, SpinTarget, UseAction, UseContext, UseKey, Viewer, WithEntityBoxes,
    WorldCollider, attack_knocks_back, boat_seat, clamp_to_boat, classify_block, click,
    entity_hit_point, held_item_key, mob_seat, movement_flags, passenger_attachment, pick_entity,
    placement_supported, raycast_pick_block_in, rider_keys, seat_offset, slab_merge_target,
    snow_layer_target_override, turn_with_boat, vehicle, view_vector, wire_state,
};
use mako_protocol::v774::PlaySender;
use mako_protocol::v774::entities::clientbound::{
    EntityAttribute, RemoveMobEffect, UpdateAttributes, UpdateMobEffect, VehicleMove,
};
use mako_protocol::v774::entities::serverbound::PlayerCommand;
use mako_protocol::v774::entities::serverbound::{Interact, InteractKind};
use mako_protocol::v774::hud::clientbound::PlayerRotation;
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound::{SetExperience, SetHealth, SyncPosition};
use mako_protocol::v774::play::serverbound::{
    ClientCommand, ClientTickEnd, ConfirmTeleport, MovePlayerPosRot, MoveVehicle, PlayerAbilities,
    PlayerInput, PlayerLoaded, Pong, SetHeldSlot, SteerBoat,
};
use mako_protocol::v774::session::PlayEvent;
use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_render::first_person::{Bobbing, HandUse};
use mako_world_v774::{
    AttributeInstance, ItemRegistry, RegistryLookups, ReportNames, Team, Tool, World,
    placed_block_name, player_inventory_slot_to_menu_index, sizes,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::Value;

use crate::ride_ready::{WALK_STEPS, Waiting, camel_pose, horse_standing};
use crate::v774_bob::{BobTick, ViewBob};
use crate::v774_hand_motion::{HandFrame, HandMotion, HandTick};
use crate::v774_item_use::{self, HeldTool, HeldUse};
use crate::v774_particles;

const TICK_US: u32 = 50_000;
#[cfg(test)]
const TICK_SECONDS: f32 = 0.05;
const MAX_TICKS_PER_FRAME: u32 = 10;
const MAX_PITCH_DEGREES: f32 = 90.0;
const ABILITY_INVULNERABLE: i8 = 1 << 0;
const ABILITY_FLYING: i8 = 1 << 1;
const ABILITY_MAY_FLY: i8 = 1 << 2;
const ABILITY_INSTABUILD: i8 = 1 << 3;
// Player Command actions since 1.21.6 (sneaking moved into Player Input).
const COMMAND_START_SPRINTING: i32 = 1;
const COMMAND_STOP_SPRINTING: i32 = 2;
const COMMAND_START_FALL_FLYING: i32 = 6;
/// The saddle's slot in Set Equipment (Minecraft Wiki, Java Edition protocol: Set Equipment).
const EQUIPMENT_SADDLE: u8 = 7;
/// Ticks a brush stays in use.
const BRUSH_USE_TICKS: f32 = 200.0;
/// The Entity Animation numbers of the two arm swings (Minecraft Wiki, Java Edition protocol).
const ANIMATE_MAIN_HAND: u8 = 0;
const ANIMATE_OFF_HAND: u8 = 3;
// Entity data indices of the player's own entity (Entity, then Player).
const COMMAND_LEAVE_BED: i32 = 0;
const METADATA_SHARED_FLAGS: u8 = 0;
const METADATA_AIR_SUPPLY: u8 = 1;
const METADATA_FROZEN_TICKS: u8 = 7;
const METADATA_SLEEPING_POS: u8 = 14;
const METADATA_SCORE: u8 = 18;
const METADATA_ADDITIONAL_HEARTS: u8 = 17;
/// Living entity flags; bit 0 is "hand active" (an item in use).
const METADATA_LIVING_FLAGS: u8 = 8;
const ATTACK_READY_MIN_PERIOD: f32 = 5.0;
/// Id of the movement speed modifier vanilla adds while sprinting.
const SPRINTING_MODIFIER: &str = "minecraft:sprinting";
const LIVING_FLAG_HAND_ACTIVE: u8 = 0x01;
const LIVING_FLAG_SPIN_ATTACK: u8 = 0x04;
/// Shared entity flags bit 7: gliding with an elytra.
const SHARED_FLAG_ON_FIRE: u8 = 0x01;
const SHARED_FLAG_GLIDING: u8 = 0x80;
/// Entity data index of the entity a firework rocket is attached to.
const ROCKET_ATTACHED_TO: u8 = 9;
const REGISTRY_ENCHANTMENT: &str = "minecraft:enchantment";
const ROCKET: &str = "minecraft:firework_rocket";
/// Menu slot of the chest armour in the player inventory.
const HEAD_MENU_SLOT: usize = 5;
const CHEST_MENU_SLOT: usize = 6;
const LEGS_MENU_SLOT: usize = 7;
const FEET_MENU_SLOT: usize = 8;

pub const MAX_AIR_SUPPLY: i32 = 300;
const DEFAULT_MAX_HEALTH: f32 = 20.0;
const EFFECT_FLAG_AMBIENT: u8 = 0x01;
const GAME_EVENT_CHANGE_GAME_MODE: u8 = 3;
const EFFECT_FLAG_ICON: u8 = 0x04;
const EFFECT_FLAG_PARTICLES: u8 = 0x02;
/// The effect's screen distortion eases in (protocol documentation, Update Mob Effect).
const EFFECT_FLAG_BLEND: u8 = 0x08;
const EFFECT_INFINITE: i32 = -1;

/// A mob effect on the local player as the Update Mob Effect packet describes it.
/// A bite of food the local player takes: the pieces it throws are made by the game, which knows
/// the item's colours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EatCrumbs {
    pub eye: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub count: usize,
    pub item_id: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveEffect {
    pub amplifier: i32,
    /// Ticks left, counted down by the client; -1 never runs out.
    pub duration: i32,
    pub ambient: bool,
    pub show_icon: bool,
    /// Flag 2: the effect swirls around the player.
    pub show_particles: bool,
}

/// The ticks each frame owes, as measured on the real client (`1.21.11-stall` traces): at most
/// ten run, the whole ticks above that are dropped and the fraction carries over.
#[derive(Debug, Clone, Copy, Default)]
pub struct TickClock {
    micros: u32,
}

impl TickClock {
    pub fn advance(&mut self, dt: f32) -> u32 {
        self.micros = self
            .micros
            .saturating_add((f64::from(dt.max(0.0)) * 1.0e6).round() as u32);
        let ticks = self.micros / TICK_US;
        self.micros %= TICK_US;
        ticks.min(MAX_TICKS_PER_FRAME)
    }

    pub fn partial(self) -> f32 {
        (self.micros as f32 / TICK_US as f32).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Outgoing {
    Input(PlayerInput),
    Move(MovePacket),
    Abilities(PlayerAbilities),
    TickEnd(ClientTickEnd),
    Interact(InteractionPacket),
    Command(ClientCommand),
    PlayerCommand(PlayerCommand),
    SteerBoat(SteerBoat),
    MoveVehicle(MoveVehicle),
    ConfirmTeleport(ConfirmTeleport),
    Pong(Pong),
    PlayerLoaded(PlayerLoaded),
    Difficulty(mako_protocol::v774::hud::serverbound::ChangeDifficulty),
}

impl Outgoing {
    pub fn send(&self, sender: &PlaySender) -> Result<(), mako_protocol::Error> {
        match self {
            Self::Input(packet) => sender.send(packet),
            Self::Move(MovePacket::Pos(packet)) => sender.send(packet),
            Self::Move(MovePacket::PosRot(packet)) => sender.send(packet),
            Self::Move(MovePacket::Rot(packet)) => sender.send(packet),
            Self::Move(MovePacket::StatusOnly(packet)) => sender.send(packet),
            Self::Abilities(packet) => sender.send(packet),
            Self::TickEnd(packet) => sender.send(packet),
            Self::Interact(InteractionPacket::Attack(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::Swing(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::Action(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::UseItemOn(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::UseItem(packet)) => sender.send(packet),
            Self::Interact(InteractionPacket::HeldSlot(packet)) => sender.send(packet),
            Self::Command(packet) => sender.send(packet),
            Self::PlayerCommand(packet) => sender.send(packet),
            Self::SteerBoat(packet) => sender.send(packet),
            Self::MoveVehicle(packet) => sender.send(packet),
            Self::ConfirmTeleport(packet) => sender.send(packet),
            Self::Pong(packet) => sender.send(packet),
            Self::PlayerLoaded(packet) => sender.send(packet),
            Self::Difficulty(packet) => sender.send(packet),
        }
    }
}

/// Item tools and the names of the attribute and effect registries, which
/// vanilla servers never send, read once from the player's own reports.
#[derive(Debug, Default)]
struct DigData {
    item_names: Vec<Box<str>>,
    tools: FxHashMap<Box<str>, Tool>,
    /// Items with a held use (food, bows, shields) or non-default `use_effects`.
    uses: FxHashMap<Box<str>, HeldUse>,
    /// Items whose report name translation is a block. This keeps wheat, whose item and
    /// crop share the `minecraft:wheat` registry name, from counting as a placeable block.
    block_items: FxHashSet<Box<str>>,
    attributes: ReportNames,
    /// Network id of `minecraft:scale`, resolved once when the report names load.
    scale_attribute: Option<i32>,
    /// Network id of `minecraft:max_health`.
    max_health_attribute: Option<i32>,
    /// Network ids of `minecraft:movement_speed`, `jump_strength` and `step_height`, which the
    /// mounts the player steers move with.
    mount_attributes: [Option<i32>; 4],
    effects: ReportNames,
    /// Items worn in the chest slot that glide (`glider` and a chest `equippable`).
    gliders: FxHashSet<Box<str>>,
    /// Armour that draws a picture over the view by default: its slot and the texture id.
    camera_overlays: FxHashMap<Box<str>, (&'static str, Box<str>)>,
    /// The `max_damage` of durable items.
    max_damage: FxHashMap<Box<str>, i32>,
}

impl DigData {
    #[cfg(not(test))]
    fn shared() -> Arc<Self> {
        static SHARED: std::sync::OnceLock<Arc<DigData>> = std::sync::OnceLock::new();
        SHARED.get_or_init(|| Arc::new(Self::load())).clone()
    }

    #[cfg(test)]
    fn shared() -> Arc<Self> {
        Arc::new(Self::default())
    }

    #[cfg(not(test))]
    fn load() -> Self {
        use crate::v774_game::VERSION_ID;
        let dir = match mako_assets::MinecraftDir::locate() {
            Ok(dir) => dir,
            Err(error) => {
                log::warn!("dig speeds use bare hands: {error:#}");
                return Self::default();
            }
        };
        let items = match dir
            .items_report_path(VERSION_ID)
            .map(|path| ItemRegistry::from_file(&path))
        {
            Some(Ok(items)) => items,
            Some(Err(error)) => {
                log::warn!("dig speeds use bare hands: {error}");
                ItemRegistry::empty()
            }
            None => {
                log::warn!("dig speeds use bare hands: no items report for {VERSION_ID}");
                ItemRegistry::empty()
            }
        };
        let names = dir.registries_report_path(VERSION_ID).map(|path| {
            ReportNames::from_file(&path, &["minecraft:attribute", "minecraft:mob_effect"])
        });
        let (attributes, effects) = match names {
            Some(Ok(mut names)) if names.len() == 2 => {
                let effects = names.pop().unwrap_or_default();
                (names.pop().unwrap_or_default(), effects)
            }
            Some(Err(error)) => {
                log::warn!("dig attributes and effects are off: {error}");
                Default::default()
            }
            _ => Default::default(),
        };
        Self::new(&items, attributes, effects)
    }

    fn new(items: &ItemRegistry, attributes: ReportNames, effects: ReportNames) -> Self {
        let mut item_names = Vec::with_capacity(items.item_count());
        let mut tools = FxHashMap::default();
        let mut uses = FxHashMap::default();
        let mut gliders = FxHashSet::default();
        let mut camera_overlays = FxHashMap::default();
        let mut max_damage = FxHashMap::default();
        let mut block_items = FxHashSet::default();
        for index in 0..items.item_count() {
            let Some(item) = u16::try_from(index)
                .ok()
                .and_then(|index| items.item(index))
            else {
                break;
            };
            item_names.push(item.name.as_str().into());
            if item.is_block_item() {
                block_items.insert(item.name.as_str().into());
            }
            if let Some(tool) = &item.tool {
                tools.insert(item.name.as_str().into(), tool.clone());
            }
            if item.components.contains_key("minecraft:glider")
                && item
                    .components
                    .get("minecraft:equippable")
                    .and_then(|value| value.get("slot"))
                    .and_then(Value::as_str)
                    == Some("chest")
            {
                gliders.insert(item.name.as_str().into());
            }
            if let Some(equippable) = item.components.get("minecraft:equippable")
                && let Some(texture) = equippable.get("camera_overlay").and_then(Value::as_str)
                && let Some(slot) = equippable
                    .get("slot")
                    .and_then(Value::as_str)
                    .and_then(|slot| ARMOUR_SLOT_NAMES.iter().find(|name| **name == slot))
            {
                camera_overlays.insert(item.name.as_str().into(), (*slot, texture.into()));
            }
            if let Some(max) = item
                .components
                .get("minecraft:max_damage")
                .and_then(Value::as_i64)
                .and_then(|max| i32::try_from(max).ok())
            {
                max_damage.insert(item.name.as_str().into(), max);
            }
            let held_use = v774_item_use::default_use(&item.name, &item.components);
            if held_use != HeldUse::default() {
                uses.insert(item.name.as_str().into(), held_use);
            }
        }
        let scale_attribute = (0..attributes.len()).find_map(|id| {
            let id = i32::try_from(id).ok()?;
            (attributes.name(id)? == "minecraft:scale").then_some(id)
        });
        let max_health_attribute = (0..attributes.len()).find_map(|id| {
            let id = i32::try_from(id).ok()?;
            (attributes.name(id)? == "minecraft:max_health").then_some(id)
        });
        let find = |wanted: &str| {
            (0..attributes.len()).find_map(|id| {
                let id = i32::try_from(id).ok()?;
                (attributes.name(id)? == wanted).then_some(id)
            })
        };
        let mount_attributes = [
            find("minecraft:movement_speed"),
            find("minecraft:jump_strength"),
            find("minecraft:step_height"),
            find("minecraft:max_health"),
        ];
        Self {
            item_names,
            tools,
            uses,
            block_items,
            attributes,
            scale_attribute,
            max_health_attribute,
            mount_attributes,
            effects,
            gliders,
            camera_overlays,
            max_damage,
        }
    }

    fn item_name<'a>(&'a self, item_id: i32, lookups: &'a RegistryLookups) -> Option<&'a str> {
        lookups.item_name(item_id).or_else(|| {
            let index = usize::try_from(item_id).ok()?;
            self.item_names.get(index).map(|name| name.as_ref())
        })
    }

    fn tool(&self, item_id: i32, lookups: &RegistryLookups) -> Option<&Tool> {
        self.tools.get(self.item_name(item_id, lookups)?)
    }

    fn is_block_item(&self, item_id: i32, lookups: &RegistryLookups) -> bool {
        self.item_name(item_id, lookups)
            .is_some_and(|name| self.block_items.contains(name))
    }

    /// What holding the use key does with `slot`.
    fn held_use(&self, slot: &Slot, lookups: &RegistryLookups) -> HeldUse {
        if slot.is_empty() {
            return HeldUse::default();
        }
        let base = self
            .item_name(slot.item_id, lookups)
            .and_then(|name| self.uses.get(name))
            .copied()
            .unwrap_or_default();
        let mut held = v774_item_use::patched(base, slot);
        held.charge_ticks =
            v774_item_use::crossbow_charge_ticks(slot, |id| lookups.name(REGISTRY_ENCHANTMENT, id));
        if let UseAction::Trident {
            riptide,
            last_point,
        } = &mut held.action
        {
            *riptide =
                v774_item_use::riptide_level(slot, |id| lookups.name(REGISTRY_ENCHANTMENT, id));
            *last_point = self.on_last_point(slot, lookups);
        }
        held
    }

    fn on_last_point(&self, slot: &Slot, lookups: &RegistryLookups) -> bool {
        let max = self
            .item_name(slot.item_id, lookups)
            .and_then(|name| self.max_damage.get(name))
            .copied();
        v774_item_use::on_last_point(slot, max)
    }

    /// The chest slot holds a glider that is not on its last durability point.
    fn gliding_gear(&self, chest: &Slot, lookups: &RegistryLookups) -> bool {
        !chest.is_empty()
            && self
                .item_name(chest.item_id, lookups)
                .is_some_and(|name| self.gliders.contains(name))
            && !self.on_last_point(chest, lookups)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct DigEffects {
    haste: u8,
    conduit_power: u8,
    mining_fatigue: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VitalSigns {
    pub health: f32,
    pub food: i32,
    pub saturation: f32,
}

/// The wire placed at `at` and the wires around it, which turn their arms to it at once.
fn plan_wire(
    view: &WorldCollider<'_>,
    at: [i32; 3],
    plan: &mut Vec<(mako_world_v774::BlockState, [i32; 3])>,
) {
    let registry = view.registry;
    let block = |x, y, z| view.world.block(x, y, z);
    let Some(placed) = wire_state(registry, block, at, "0") else {
        return;
    };
    plan.push((placed, at));
    let with_placed = |x, y, z| {
        if [x, y, z] == at {
            Some(placed)
        } else {
            view.world.block(x, y, z)
        }
    };
    let [x, y, z] = at;
    for (dx, dz) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
        for dy in [-1, 0, 1] {
            let beside = [x + dx, y + dy, z + dz];
            let Some(state) = view.world.block(beside[0], beside[1], beside[2]) else {
                continue;
            };
            if registry.short_name(state) != Some("redstone_wire") {
                continue;
            }
            let power = registry.property(state, "power").unwrap_or("0");
            if let Some(joined) = wire_state(registry, with_placed, beside, power)
                && joined != state
            {
                plan.push((joined, beside));
            }
        }
    }
}

fn without_minecraft_prefix(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitUseResult {
    /// The block click did not finish this hand; its item use or the next hand follows.
    Pass,
    /// This hand consumed the click and swings in the same tick.
    Swing,
    /// This hand consumed the click without a swing (failed placement or a powered button).
    Fail,
    /// This hand consumed the click without a swing; food or a brush starts its use.
    Consume,
}

/// A dead player's body stays for 20 ticks.
const BODY_TICKS: u8 = 20;

/// Respawn data-kept mask bits (protocol wiki, Respawn).
const KEEP_ATTRIBUTES: u8 = 0x01;
const KEEP_METADATA: u8 = 0x02;

/// The armour slots in the order of the menu's slots 5 to 8.
const ARMOUR_SLOT_NAMES: [&str; 4] = ["head", "chest", "legs", "feet"];
/// How fast the distortions build and the portal's fades, per tick.
const PORTAL_GAIN: f32 = 1.0 / 80.0;
const PORTAL_FADE: f32 = 1.0 / 20.0;
const NAUSEA_GAIN: f32 = 1.0 / 150.0;
const NAUSEA_FADE: f32 = 1.0 / 20.0;
/// Nausea fades once this many ticks or fewer are left.
const NAUSEA_LAST_TICKS: i32 = 60;
/// How far the view distortion turns per tick, degrees.
const PORTAL_TURN: f32 = 20.0;
const NAUSEA_TURN: f32 = 7.0;
/// The wire id of the `equippable` component.
const EQUIPPABLE_COMPONENT: i32 = 32;

/// A block changed by the tool in the own hand: the level event whose particles show it,
/// its sound and the block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolUse {
    pub event: Option<i32>,
    pub sound: &'static str,
    pub at: [i32; 3],
}

/// What `item` does to the block called `block` when the click swings.
fn tool_use(item: &str, block: &str) -> Option<(Option<i32>, &'static str)> {
    let item = item.strip_prefix("minecraft:").unwrap_or(item);
    if item == "honeycomb" {
        return Some((Some(3003), "item.honeycomb.wax_on"));
    }
    if !item.ends_with("_axe") {
        return None;
    }
    let oxidized = ["exposed_", "weathered_", "oxidized_"]
        .iter()
        .any(|stage| block.starts_with(stage));
    Some(if block.starts_with("waxed_") {
        (Some(3004), "item.axe.wax_off")
    } else if oxidized {
        (Some(3005), "item.axe.scrape")
    } else {
        (None, "item.axe.strip")
    })
}

pub struct LocalPlayer {
    /// The portal and nausea distortion, `[last tick, this tick]` of each, 0 to 1.
    portal: [f32; 2],
    nausea: [f32; 2],
    /// The angle of the distortion's turning axis, degrees, `[last tick, this tick]`.
    turn: [f32; 2],
    /// Ticks since joining, which turns the distortion.
    screen_ticks: u32,
    /// The first-person camera is in use, as the game last said (the spyglass zooms only then).
    first_person: bool,
    entity_id: i32,
    /// The player's own uuid, which tamed animals name as their owner.
    uuid: u128,
    player: Player,
    previous: [f64; 3],
    positioned: bool,
    chunk_ack: ChunkAck,
    /// Time since the last tick in whole microseconds: a float clock rounds 0.05 s steps so
    /// that some calls run no tick and the next two.
    clock: TickClock,
    interactor: Interactor,
    interaction_scratch: Vec<InteractionPacket>,
    /// Scratch for crosshair raycasts; `crosshair_hit` only has `&self` in frame paths.
    raycast_scratch: RefCell<Vec<Aabb>>,
    attack_held: bool,
    suppress_dig_continue: bool,
    item_user: ItemUser,
    use_down: bool,
    /// What the use key does with the main-hand stack.
    held_use: HeldUse,
    /// The hotbar slot the server last heard about, and the one the next tick tells it: the real
    /// client sends a change one tick after the key (`1.21.11-held-key`).
    sent_slot: i16,
    due_slot: i16,
    /// The main-hand stack at the end of the last tick. A change restarts the attack charge.
    held: Slot,
    offhand: Slot,
    offhand_use: HeldUse,
    /// The off hand holds the item in use.
    using_offhand: bool,
    cooldowns: ItemCooldowns,
    vitals: VitalSigns,
    xp_progress: f32,
    xp_level: i32,
    dead: bool,
    game_mode: i8,
    hardcore: bool,
    sent_sprinting: bool,
    dig_data: Arc<DigData>,
    dig_state: DigState,
    dig_effects: DigEffects,
    armor: f32,
    max_health: f32,
    /// The attribute base values the server set, by attribute id: a Respawn keeps them even when
    /// it drops the modifiers.
    attribute_bases: BTreeMap<i32, f64>,
    absorption: f32,
    air: i32,
    eyes_in_water: bool,
    status: BTreeMap<i32, ActiveEffect>,
    /// Entities close enough to push the player, gathered once a frame.
    pushers: Vec<Pusher>,
    /// Entities a running spin attack can touch, gathered with the pushers.
    spin_targets: Vec<SpinTarget>,
    /// Firework rockets attached to the player, which push it while it glides.
    rockets: u32,
    /// The player stands in the rain (set by the game from the weather and the biome).
    in_rain: bool,
    /// Boats near the player, solid to it like blocks (it stands on one after getting off).
    vehicle_boxes: Vec<Aabb>,
    riding: Option<Riding>,
    /// Entity type names for the vehicle lookup when the world's registries have none.
    entity_names: Vec<String>,
    /// Vehicles near the player as the real client has them before anyone sits on them.
    waiting: Vec<Waiting>,
    on_fire: bool,
    /// The bed the player lies in.
    bed: Option<[i32; 3]>,
    /// Ticks in bed up to 100; after waking it runs on to 110 while the darkness fades.
    sleep_ticks: u8,
    /// Ticks since the player died; its body is gone after `BODY_TICKS`.
    dead_ticks: u8,
    score: i32,
    view_bob: ViewBob,
    /// The field of view modifier before and after the last tick.
    fov: [f32; 2],
    fov_effects: f32,
    #[cfg(feature = "dev")]
    shot_partial: Option<f32>,
    hand_motion: HandMotion,
    /// Paddling a boat this tick: both hands lowered.
    hands_busy: bool,
    steps: StepTracker,
    motion_scratch: Vec<MotionKind>,
    motion_sounds: Vec<MotionSound>,
    eat_crumbs: Vec<EatCrumbs>,
    tick_count: u64,
    /// The loading terrain screen is up: ticks send only Client Tick End (see `begin_loading`).
    loading: bool,
    /// The block the last placement check expects to set, for its sound.
    placed: Cell<Option<(mako_world_v774::BlockState, [i32; 3])>>,
    /// What the own hand did to a block with a tool, until the game plays it.
    tool_use: Option<ToolUse>,
    /// The cells the last placement check works out for a block whose state depends on the
    /// click (stairs, slabs, logs, doors, beds, trapdoors, buttons, rails), as the real client
    /// shows them at once.
    placed_plan: RefCell<Vec<(mako_world_v774::BlockState, [i32; 3])>>,
    /// Blocks this client placed itself and shows at once, before the server answers.
    predicted_placements: Vec<(mako_world_v774::BlockState, [i32; 3], i32)>,
    block_predictions: BlockPredictions,
    /// The cells of `predicted_placements`, shared with the view a tick moves in.
    predicted_cells: std::sync::Arc<std::sync::Mutex<Vec<[i32; 3]>>>,
}

/// The equipment slot of a happy ghast's harness.
const EQUIPMENT_BODY: u8 = 6;
/// Entity data index: a happy ghast told to stay.
const GHAST_STAYS_STILL: u8 = 18;
/// A teleported vehicle walks to its new place in this many ticks.
const TELEPORT_STEPS: u32 = 3;

/// Whether getting on turns the rider the way the mount's head faces.
fn is_horse_family(name: &str) -> bool {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    matches!(
        MountKind::of(short),
        Some(MountKind::Horse | MountKind::Camel)
    ) || matches!(short, "llama" | "trader_llama")
}

/// Where the rider of a vehicle the server moves sits: over, ahead of and beside its feet.
fn passive_seat(mount: &Mount<'_>) -> (f64, f64, f64) {
    if vehicle::is_boat(mount.name) {
        let (up, forward) = boat_seat(mount.name, mount.index, mount.count);
        return (f64::from(up), forward, 0.0);
    }
    if let Some(seat) = mob_seat(mount.name, mount.index, mount.count) {
        return seat;
    }
    // Boats and minecarts are pinned by traces; anything else sits the rider near the top.
    let up = passenger_attachment(mount.name).unwrap_or_else(|| {
        sizes::entity_size(mount.name).map_or(0.0, |size| f64::from(size.height) * 0.75)
    });
    (up, 0.0, 0.0)
}

/// Further than this a teleported vehicle is put there at once (`boat_tp_far`, `horse_tp`).
fn too_far(from: [f64; 3], to: [f64; 3]) -> bool {
    let apart: f64 = (0..3).map(|axis| (to[axis] - from[axis]).powi(2)).sum();
    apart > 4096.0
}

/// The vehicle the server seated the local player on.
#[derive(Debug, Clone, PartialEq)]
struct Riding {
    vehicle_id: i32,
    kind: RideKind,
    /// How many times the server had set the vehicle's motion when this was last looked at.
    motions: u32,
    teleports: u32,
    seatings: u32,
    /// A teleport too far to walk to: say where the vehicle is now.
    answer_teleport: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum RideKind {
    /// The rider steers the boat here and reports where it went.
    Boat(Box<Boat>),
    /// The rider steers a saddled horse, camel, pig or strider here and reports where it went.
    Mount(Box<MountRide>),
    /// The server moves the vehicle; the rider sits on it.
    Passive(Box<PassiveRide>),
}

/// A vehicle the server moves: the client walks it to each new place like any other entity and
/// seats the rider on that (`1.21.11-ride-finish` `horse_bare`, `camel_bare`, `llama_bare`).
#[derive(Debug, Clone, PartialEq)]
struct PassiveRide {
    at: [f64; 3],
    yaw: f32,
    glide: Glide,
    /// The place, yaw and packet count the walk was started for.
    seen: ([f64; 3], f32, u32),
    /// The rider's feet over, ahead of and beside the vehicle's.
    seat: (f64, f64, f64),
    /// Set on a camel, whose seat goes down and up with it.
    camel: Option<Posture>,
    last_pose: Option<i64>,
    rear: Rear,
    last_standing: bool,
    boat: bool,
}

impl PassiveRide {
    fn new(mount: &Mount<'_>, waiting: Option<&Waiting>) -> Self {
        let camel = (MountKind::of(mount.name) == Some(MountKind::Camel)).then(|| {
            waiting.map_or_else(
                || Posture::settled(mount.pose.is_some_and(|at| at < 0)),
                Waiting::posture,
            )
        });
        // A move that came after the seat in the same batch is walked to as well.
        let glide = waiting.map_or(Glide::NONE, |waiting| {
            if waiting.places() == mount.places {
                waiting.glide()
            } else {
                Glide::new(mount.position, WALK_STEPS).turning(mount.yaw)
            }
        });
        Self {
            at: waiting.map_or(mount.position, Waiting::position),
            yaw: waiting.map_or(mount.yaw, Waiting::yaw),
            glide,
            seen: (mount.position, mount.yaw, mount.places),
            seat: passive_seat(mount),
            camel,
            last_pose: mount.pose,
            rear: waiting.map_or_else(Rear::default, Waiting::rear),
            last_standing: mount.standing,
            boat: vehicle::is_boat(mount.name),
        }
    }

    /// Takes the server's latest numbers for the vehicle.
    fn follow(&mut self, mount: &Mount<'_>) {
        let seen = (mount.position, mount.yaw, mount.places);
        if seen != self.seen {
            self.seen = seen;
            self.glide = Glide::new(mount.position, WALK_STEPS).turning(mount.yaw);
        }
        self.seat = passive_seat(mount);
        if mount.standing != self.last_standing {
            self.last_standing = mount.standing;
            self.rear.set(mount.standing);
        }
        if mount.pose != self.last_pose {
            self.last_pose = mount.pose;
            let sitting = mount.pose.is_some_and(|at| at < 0);
            if let Some(posture) = &mut self.camel
                && posture.sitting != sitting
            {
                *posture = Posture { sitting, age: 0 };
            }
        }
    }

    /// One game tick: the rider's feet afterwards.
    fn tick(&mut self) -> [f64; 3] {
        self.glide.step(&mut self.at, &mut self.yaw);
        let (mut up, mut forward, side) = self.seat;
        self.rear.tick();
        let (lift, back) = self.rear.seat();
        up += lift;
        forward += back;
        if let Some(posture) = &mut self.camel {
            posture.age = posture.age.saturating_add(1);
            up = posture.seat_up();
        }
        let (dx, dz) = seat_offset(self.yaw, forward, side);
        let [x, y, z] = self.at;
        [x + dx, y + up - PLAYER_RIDING_OFFSET, z + dz]
    }

    fn boat_yaw(&self) -> Option<f32> {
        self.boat.then_some(self.yaw)
    }
}

/// A mob the local player steers: the mob's physics, the rider's jump charge and what the
/// mob's entity data said last, so a change is applied once.
#[derive(Debug, Clone, PartialEq)]
struct MountRide {
    mount: mako_physics_v774::Mount,
    charge: JumpCharge,
    /// Where the rider's feet sit above the mob's feet and how far forward.
    seat: (f64, f64),
    last_boost: Option<i32>,
    last_cold: Option<bool>,
    last_pose: Option<i64>,
    last_standing: bool,
    /// The rider sprints (camels only).
    sprint: bool,
}

impl MountRide {
    /// The server's mob at its place, with the motion the server last gave it.
    fn new(at: &Mount<'_>, drive: &Drive, waiting: Option<&Waiting>) -> Self {
        let mut mount = mako_physics_v774::Mount::new(
            drive.kind,
            at.position,
            drive.velocity,
            at.yaw,
            at.pitch,
            drive.size,
            drive.stats,
        );
        mount.on_ground = drive.on_ground;
        mount.set_cold(drive.cold.unwrap_or(false));
        if let Some(waiting) = waiting {
            waiting.carry_into(&mut mount);
        }
        if drive.kind == MountKind::Camel {
            mount.posture = Some(waiting.map_or_else(
                || Posture::settled(drive.pose.is_some_and(|at| at < 0)),
                Waiting::posture,
            ));
        }
        Self {
            mount,
            charge: JumpCharge::default(),
            seat: drive.seat,
            last_boost: drive.boost,
            last_cold: drive.cold,
            last_pose: drive.pose,
            last_standing: drive.standing,
            sprint: false,
        }
    }

    /// The rider's feet on this mob.
    fn rider_position(&self) -> [f64; 3] {
        let [x, y, z] = self.mount.position;
        let up = self.mount.posture.map_or(self.seat.0, Posture::seat_up);
        let (lift, back) = self.mount.rear.seat();
        let (dx, dz) = seat_offset(self.mount.yaw, self.seat.1 + back, 0.0);
        [x + dx, y + up + lift - PLAYER_RIDING_OFFSET, z + dz]
    }

    /// Takes the server's latest numbers for this mob; a changed boost or cold flag applies once.
    fn follow(&mut self, drive: &Drive) {
        self.mount.stats = drive.stats;
        if drive.standing != self.last_standing {
            self.last_standing = drive.standing;
            self.mount.rear.set(drive.standing);
        }
        if drive.boost != self.last_boost {
            if let Some(total) = drive.boost {
                self.mount.boost(total);
            }
            self.last_boost = drive.boost;
        }
        if drive.cold != self.last_cold {
            self.mount.set_cold(drive.cold.unwrap_or(false));
            self.last_cold = drive.cold;
        }
        if drive.pose != self.last_pose {
            let sitting = drive.pose.is_some_and(|at| at < 0);
            if self.mount.posture.is_some_and(|p| p.sitting != sitting) {
                self.mount.posture = Some(Posture { sitting, age: 0 });
            }
            self.last_pose = drive.pose;
        }
    }
}

/// What the entity store says about a mob the player could steer: set when the mob follows the
/// rider (saddled, and the item held for a pig or a strider).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Drive {
    kind: MountKind,
    stats: MountStats,
    size: (f32, f32),
    seat: (f64, f64),
    velocity: [f64; 3],
    on_ground: bool,
    /// The server's standing flag on a horse.
    standing: bool,
    boost: Option<i32>,
    cold: Option<bool>,
    /// A camel's last change of posture: negative while it sits.
    pose: Option<i64>,
}

/// A vehicle the local player sits on, as the entity store has it this frame.
struct Mount<'a> {
    id: i32,
    name: &'a str,
    position: [f64; 3],
    yaw: f32,
    steers: bool,
    /// Set when the player steers a mob with its own physics.
    drive: Option<Drive>,
    /// The motion the server last gave the vehicle and how many times it has.
    velocity: [f64; 3],
    motions: u32,
    pitch: f32,
    head_yaw: f32,
    /// A camel's last change of posture: negative while it sits.
    pose: Option<i64>,
    /// The server's standing flag on a horse.
    standing: bool,
    places: u32,
    teleports: u32,
    seatings: u32,
    /// The player's place in the passenger list and its length.
    index: usize,
    count: usize,
}

/// Entities further than this on x or z cannot reach the player's box.
const PUSH_REACH: f64 = 4.0;
/// Boats and mobs this near on x or z are followed until the player sits on one.
const WATCH_REACH: f64 = 16.0;
const GAME_MODE_SPECTATOR: i8 = 3;
const PLAYER_SPECTATOR: i32 = 3;
const LIVING_HEALTH: u8 = 9;
// Team collision rules in protocol order (Minecraft Wiki, Scoreboard: collisionRule).
const COLLISION_NEVER: i32 = 1;
const PUSH_OTHER_TEAMS: i32 = 2;
const PUSH_OWN_TEAM: i32 = 3;

/// Whether two players on `mine` and `theirs` push each other: either team's
/// rule can forbid it.
pub fn teams_collide(mine: Option<&Team>, theirs: Option<&Team>) -> bool {
    let same = matches!((mine, theirs), (Some(a), Some(b)) if a.name == b.name);
    [mine, theirs].into_iter().flatten().all(|team| {
        !matches!(
            (team.collision_rule, same),
            (COLLISION_NEVER, _) | (PUSH_OTHER_TEAMS, true) | (PUSH_OWN_TEAM, false)
        )
    })
}

impl Default for LocalPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalPlayer {
    /// Keeps what the real client does to a boat or a rideable mob near the player before the
    /// player sits on it, so the first ridden tick starts from the same state.
    fn watch_vehicles(&mut self, world: &World, names: &[String]) {
        if self.riding.is_some() {
            self.waiting.clear();
            return;
        }
        let [px, _, pz] = self.player.position;
        for waiting in &mut self.waiting {
            waiting.seen = false;
        }
        for entity in world.entities.iter() {
            let [x, _, z] = entity.position;
            if entity.id == self.entity_id
                || (x - px).abs() > WATCH_REACH
                || (z - pz).abs() > WATCH_REACH
            {
                continue;
            }
            let Some(name) = world.registries.entity_type_name(entity.kind).or_else(|| {
                names
                    .get(usize::try_from(entity.kind).ok()?)
                    .map(String::as_str)
            }) else {
                continue;
            };
            let boat = vehicle::is_boat(name);
            let ridden_along = name.ends_with("nautilus") || name.ends_with("llama");
            if !boat && !ridden_along && MountKind::of(name).is_none() {
                continue;
            }
            match self
                .waiting
                .iter_mut()
                .find(|waiting| waiting.id == entity.id)
            {
                Some(waiting) => {
                    waiting.observe(entity, entity.passengers.contains(&self.entity_id));
                }
                None => self.waiting.push(Waiting::new(entity, boat)),
            }
        }
        self.waiting.retain(|waiting| waiting.seen);
    }

    /// Collects the entities that push the player this frame: living mobs,
    /// players outside spectator mode whose teams collide, boats and
    /// minecarts, near the player. Nothing pushes a spectator or a rider.
    /// Reads this frame's entities: the vehicle the player sits on (from Set Passengers, at
    /// any distance), the boats it can stand on and the entities that push it.
    pub fn gather_pushers(&mut self, world: &World, local_name: &str) {
        self.pushers.clear();
        self.spin_targets.clear();
        self.vehicle_boxes.clear();
        self.rockets = 0;
        let names = std::mem::take(&mut self.entity_names);
        self.watch_vehicles(world, &names);
        let mount = world
            .entities
            .iter()
            .filter(|entity| entity.passengers.contains(&self.entity_id))
            .find_map(|entity| {
                let name = world.registries.entity_type_name(entity.kind).or_else(|| {
                    names
                        .get(usize::try_from(entity.kind).ok()?)
                        .map(String::as_str)
                })?;
                Some(Mount {
                    id: entity.id,
                    name,
                    position: entity.position,
                    yaw: entity.yaw,
                    steers: entity.passengers.first() == Some(&self.entity_id),
                    drive: self.drive_of(world, entity, name),
                    velocity: entity.velocity,
                    motions: entity.motions,
                    pitch: entity.pitch,
                    head_yaw: entity.head_yaw,
                    pose: camel_pose(entity),
                    standing: horse_standing(entity),
                    places: entity.places,
                    teleports: entity.teleports,
                    seatings: entity.seatings,
                    index: entity
                        .passengers
                        .iter()
                        .position(|id| *id == self.entity_id)
                        .unwrap_or(0),
                    count: entity.passengers.len(),
                })
            });
        self.update_mount(mount);
        self.entity_names = names;
        if self.riding.is_some() {
            self.gather_obstacles(world);
            return;
        }
        if self.game_mode == GAME_MODE_SPECTATOR || !self.positioned {
            return;
        }
        let [px, _, pz] = self.player.position;
        let board = &world.ui.scoreboard;
        let mut mine = None;
        for entity in world.entities.iter() {
            let [x, y, z] = entity.position;
            if entity.id == self.entity_id
                || (x - px).abs() > PUSH_REACH
                || (z - pz).abs() > PUSH_REACH
            {
                continue;
            }
            let Some(name) = world.registries.entity_type_name(entity.kind) else {
                continue;
            };
            if name == ROCKET {
                if entity.metadata.get(&ROCKET_ATTACHED_TO)
                    == Some(&EntityDataValue::OptionalUnsignedInt(Some(self.entity_id)))
                {
                    self.rockets += 1;
                }
                continue;
            }
            if self.player.spin_ticks > 0 {
                self.add_spin_target(world, entity, name);
            }
            if vehicle::is_boat(name) {
                self.vehicle_boxes.push(Aabb::from_feet(
                    x,
                    y,
                    z,
                    vehicle::BOAT_WIDTH,
                    vehicle::BOAT_HEIGHT,
                ));
            }
            if !sizes::pushes_player(name) {
                continue;
            }
            let Some(size) = sizes::entity_size(name) else {
                continue;
            };
            if matches!(entity.metadata.get(&LIVING_HEALTH), Some(EntityDataValue::Float(h)) if *h <= 0.0)
            {
                continue;
            }
            if name == "minecraft:player"
                && let Some(info) = world.players.get(entity.uuid)
            {
                if info.game_mode == PLAYER_SPECTATOR {
                    continue;
                }
                let mine = *mine.get_or_insert_with(|| board.team_of(local_name));
                if !teams_collide(mine, board.team_of(&info.name)) {
                    continue;
                }
            }
            let (width, height) = self.box_size(name, entity, size);
            self.pushers.push(Pusher {
                x,
                z,
                bounds: Aabb::from_feet(x, y, z, width, height),
            });
        }
    }

    /// What a steered vehicle bumps into besides blocks: boats and shulkers, and for a boat
    /// every living entity too (`1.21.11-ride-finish` `boat_into_pig`, `horse_into_pig`).
    fn gather_obstacles(&mut self, world: &World) {
        let Some(Riding {
            vehicle_id, kind, ..
        }) = &self.riding
        else {
            return;
        };
        let (at, boat) = match kind {
            RideKind::Boat(boat) => (boat.position, true),
            RideKind::Mount(ride) => (ride.mount.position, false),
            RideKind::Passive(_) => return,
        };
        let vehicle_id = *vehicle_id;
        let riders = world.entities.get(vehicle_id).map(|e| &e.passengers);
        for entity in world.entities.iter() {
            let [x, y, z] = entity.position;
            if entity.id == vehicle_id
                || entity.id == self.entity_id
                || riders.is_some_and(|riders| riders.contains(&entity.id))
                || (x - at[0]).abs() > PUSH_REACH
                || (z - at[2]).abs() > PUSH_REACH
            {
                continue;
            }
            let Some(name) = world.registries.entity_type_name(entity.kind).or_else(|| {
                self.entity_names
                    .get(usize::try_from(entity.kind).ok()?)
                    .map(String::as_str)
            }) else {
                continue;
            };
            let solid = vehicle::is_boat(name)
                || name.ends_with("shulker")
                || boat && sizes::is_living(name);
            let Some(size) = sizes::entity_size(name).filter(|_| solid) else {
                continue;
            };
            if matches!(entity.metadata.get(&LIVING_HEALTH), Some(EntityDataValue::Float(h)) if *h <= 0.0)
            {
                continue;
            }
            let (width, height) = self.box_size(name, entity, size);
            self.vehicle_boxes
                .push(Aabb::from_feet(x, y, z, width, height));
        }
    }

    /// The width and height of an entity's box: a player's follows its pose (entity data index 6)
    /// and scale attribute, the rest use the size table.
    fn box_size(
        &self,
        name: &str,
        entity: &mako_world_v774::Entity,
        size: sizes::EntitySize,
    ) -> (f32, f32) {
        if mako_physics_v774::pose::is_posed_player(name) {
            let scale = self
                .dig_data
                .scale_attribute
                .and_then(|id| entity.attributes.get(&id))
                .map_or(1.0, |attribute| attribute.value() as f32);
            let dims = mako_physics_v774::pose::remote_dimensions(entity, scale);
            (dims.width, dims.height)
        } else {
            (size.width, size.height)
        }
    }

    /// A non-spectator entity the spin attack can touch, with its box.
    fn add_spin_target(&mut self, world: &World, entity: &mako_world_v774::Entity, name: &str) {
        let Some(size) = sizes::entity_size(name) else {
            return;
        };
        if name == "minecraft:player"
            && world
                .players
                .get(entity.uuid)
                .is_some_and(|info| info.game_mode == PLAYER_SPECTATOR)
        {
            return;
        }
        let [x, y, z] = entity.position;
        let (width, height) = self.box_size(name, entity, size);
        self.spin_targets.push(SpinTarget {
            bounds: Aabb::from_feet(x, y, z, width, height),
            living: sizes::is_living(name),
        });
    }

    /// Whether the mob follows its rider, and the numbers it moves with. A mob that is not
    /// saddled, not known (an attribute the server never sent) or a pig or strider without its
    /// stick in hand stays with the server.
    fn drive_of(
        &self,
        world: &World,
        entity: &mako_world_v774::Entity,
        name: &str,
    ) -> Option<Drive> {
        let kind = MountKind::of(name)?;
        let gear = if kind == MountKind::HappyGhast {
            EQUIPMENT_BODY
        } else {
            EQUIPMENT_SADDLE
        };
        if entity.equipment.get(&gear)?.is_empty() {
            return None;
        }
        if kind == MountKind::HappyGhast
            && entity.metadata.get(&GHAST_STAYS_STILL) == Some(&EntityDataValue::Boolean(true))
        {
            return None;
        }
        if let Some(item) = kind.steering_item() {
            let held = self
                .dig_data
                .item_name(self.held.item_id, &world.registries);
            if self.held.is_empty() || held != Some(item) {
                return None;
            }
        }
        let [speed_id, jump_id, step_id, _] = self.dig_data.mount_attributes;
        let attribute = |id: Option<i32>| {
            id.and_then(|id| entity.attributes.get(&id))
                .map(AttributeInstance::value)
        };
        let (defaults, _) = mako_physics_v774::default_stats(name)?;
        let stats = MountStats {
            speed: attribute(speed_id).unwrap_or(defaults.speed),
            jump_strength: attribute(jump_id).unwrap_or(defaults.jump_strength),
            step_height: attribute(step_id).unwrap_or(defaults.step_height),
        };
        let size = sizes::entity_size(name)?;
        let int_data = |index: u8| match entity.metadata.get(&index) {
            Some(EntityDataValue::Int(value)) => Some(*value),
            _ => None,
        };
        let boosted = matches!(kind, MountKind::Pig | MountKind::Strider);
        Some(Drive {
            kind,
            stats,
            size: (size.width, size.height),
            seat: kind.seat(name),
            velocity: [0.0; 3],
            on_ground: entity.on_ground,
            standing: kind == MountKind::Horse && horse_standing(entity),
            boost: if boosted {
                int_data(mako_physics_v774::mount::BOOST_DATA_INDEX)
            } else {
                None
            },
            cold: match entity
                .metadata
                .get(&mako_physics_v774::mount::STRIDER_COLD_INDEX)
            {
                Some(EntityDataValue::Boolean(cold)) if kind == MountKind::Strider => Some(*cold),
                _ => None,
            },
            pose: camel_pose(entity).filter(|_| kind == MountKind::Camel),
        })
    }

    /// Gets on, follows or gets off the vehicle the server says the player sits on. The
    /// client never gets off by itself: sneaking only tells the server.
    fn update_mount(&mut self, mount: Option<Mount<'_>>) {
        let Some(mount) = mount else {
            self.riding = None;
            return;
        };
        let boat = vehicle::is_boat(mount.name);
        let steered = mount.steers && boat;
        let drive = mount.drive.filter(|_| mount.steers);
        let (boarding, seated_again) = match &self.riding {
            Some(riding) if riding.vehicle_id == mount.id => {
                (false, riding.seatings != mount.seatings)
            }
            _ => (true, false),
        };
        let kept = match &mut self.riding {
            Some(riding) if riding.vehicle_id == mount.id => {
                riding.seatings = mount.seatings;
                let moved = riding.teleports != mount.teleports;
                riding.teleports = mount.teleports;
                let motion = riding.motions != mount.motions;
                riding.motions = mount.motions;
                match &mut riding.kind {
                    RideKind::Boat(boat) => {
                        if motion {
                            boat.velocity = mount.velocity;
                        }
                        if moved && too_far(boat.position, mount.position) {
                            boat.glide = Glide::NONE;
                            boat.position = mount.position;
                            boat.yaw = mount.yaw;
                            riding.answer_teleport = true;
                        } else if moved {
                            boat.glide =
                                Glide::new(mount.position, TELEPORT_STEPS).turning(mount.yaw);
                        }
                        boat.set_seat(boat_seat(mount.name, mount.index, mount.count));
                        steered
                    }
                    RideKind::Mount(ride) => match drive {
                        Some(drive) if drive.kind == ride.mount.kind => {
                            if motion {
                                ride.mount.velocity = mount.velocity;
                            }
                            if moved && too_far(ride.mount.position, mount.position) {
                                ride.mount.glide = Glide::NONE;
                                ride.mount.position = mount.position;
                                ride.mount.yaw = mount.yaw;
                                riding.answer_teleport = true;
                            } else if moved {
                                ride.mount.glide =
                                    Glide::new(mount.position, TELEPORT_STEPS).turning(mount.yaw);
                            }
                            ride.follow(&drive);
                            true
                        }
                        _ => false,
                    },
                    RideKind::Passive(ride) => {
                        ride.follow(&mount);
                        !steered && drive.is_none()
                    }
                }
            }
            _ => false,
        };
        if !kept {
            let waiting = self
                .waiting
                .iter()
                .position(|waiting| waiting.id == mount.id)
                .map(|at| self.waiting.swap_remove(at));
            let kind = if steered {
                let mut ride = match &waiting {
                    Some(waiting) => waiting.boat(),
                    None => Boat::new(mount.position, mount.yaw),
                };
                ride.set_seat(boat_seat(mount.name, mount.index, mount.count));
                RideKind::Boat(Box::new(ride))
            } else if let Some(drive) = drive {
                RideKind::Mount(Box::new(MountRide::new(&mount, &drive, waiting.as_ref())))
            } else {
                RideKind::Passive(Box::new(PassiveRide::new(&mount, waiting.as_ref())))
            };
            self.riding = Some(Riding {
                vehicle_id: mount.id,
                kind,
                motions: mount.motions,
                teleports: mount.teleports,
                seatings: mount.seatings,
                answer_teleport: false,
            });
        }
        // Getting on turns the rider the way a boat or a horse faces.
        if boat && boarding {
            self.player.yaw = mount.yaw;
        } else if (boarding || seated_again) && is_horse_family(mount.name) {
            self.player.yaw = mount.head_yaw;
            self.player.pitch = mount.pitch;
        }
    }

    /// Set Passengers: the server took the player off the vehicle. Handled at once, as a
    /// position often follows in the same frame.
    pub fn passengers_changed(&mut self, vehicle: i32, passengers: &[i32]) {
        if self.vehicle_id() == Some(vehicle) && !passengers.contains(&self.entity_id) {
            self.riding = None;
        }
    }

    /// Remove Entities: a removed vehicle drops its rider.
    pub fn entities_removed(&mut self, ids: &[i32]) {
        if self.vehicle_id().is_some_and(|id| ids.contains(&id)) {
            self.riding = None;
        }
    }

    /// The boat the player steers: entity id, feet and yaw, for the entity store.
    pub fn controlled_vehicle(&self) -> Option<(i32, [f64; 3], f32)> {
        match &self.riding {
            Some(Riding {
                vehicle_id,
                kind: RideKind::Boat(boat),
                ..
            }) => Some((*vehicle_id, boat.position, boat.yaw)),
            Some(Riding {
                vehicle_id,
                kind: RideKind::Mount(ride),
                ..
            }) => Some((*vehicle_id, ride.mount.position, ride.mount.yaw)),
            _ => None,
        }
    }

    /// Why the mob the player sits on is not steered, for logs: its saddle, attribute ids and
    /// the attribute ids this client resolved.
    pub fn mount_report(&self, world: &World) -> Option<String> {
        let entity = world.entities.get(self.vehicle_id()?)?;
        let mut equipment: Vec<_> = entity
            .equipment
            .iter()
            .map(|(slot, item)| (*slot, item.is_empty()))
            .collect();
        equipment.sort_unstable();
        let mut attributes: Vec<_> = entity.attributes.keys().copied().collect();
        attributes.sort_unstable();
        Some(format!(
            "equipment (slot, empty) {equipment:?}, attributes {attributes:?}, resolved ids {:?}, held {}",
            self.dig_data.mount_attributes, self.held.item_id
        ))
    }

    /// Names for entity types (id order) used to recognise the vehicle when the world has none.
    pub fn set_entity_names(&mut self, names: Vec<String>) {
        self.entity_names = names;
    }

    /// The state of the boat or mob the player steers, for the logs of a ride.
    pub fn ride_report(&self) -> Option<String> {
        match &self.riding.as_ref()?.kind {
            RideKind::Boat(boat) => Some(boat.report()),
            RideKind::Mount(ride) => Some(ride.mount.report()),
            RideKind::Passive(_) => None,
        }
    }

    /// The entity id of the vehicle the player sits on, if any.
    pub fn vehicle_id(&self) -> Option<i32> {
        self.riding.as_ref().map(|riding| riding.vehicle_id)
    }

    /// The fill (0 to 1) of the jump bar and whether the mount is resting from a dash, while
    /// the player steers a horse or a camel (the bar replaces the experience bar); `None` for
    /// any other ride.
    pub fn jump_bar(&self) -> Option<(f32, bool)> {
        match &self.riding {
            Some(Riding {
                kind: RideKind::Mount(ride),
                ..
            }) if ride.mount.kind.jumps() => {
                Some((ride.charge.scale(), ride.mount.dash_cooldown > 0))
            }
            _ => None,
        }
    }

    /// The health and the most health of the living vehicle the player sits on, which the HUD
    /// draws as hearts in place of the food bar. `None` when the server sent no health.
    pub fn mount_health(&self, world: &World) -> Option<(f32, f32)> {
        let entity = world.entities.get(self.vehicle_id()?)?;
        let Some(EntityDataValue::Float(health)) = entity.metadata.get(&LIVING_HEALTH) else {
            return None;
        };
        let sent = self.dig_data.mount_attributes[3]
            .and_then(|id| entity.attributes.get(&id))
            .map(|attribute| attribute.value() as f32);
        let max = sent.or_else(|| {
            let name = world.registries.entity_type_name(entity.kind)?;
            mako_physics_v774::default_stats(name).map(|(_, health)| health)
        })?;
        Some((*health, max))
    }

    #[cfg(test)]
    fn is_riding(&self) -> bool {
        self.riding.is_some()
    }

    /// Move Vehicle from the server: it puts the steered vehicle where it says (unless it is
    /// there already) and the client answers with what it has, either way.
    pub fn vehicle_moved(&mut self, packet: &VehicleMove, out: &mut Vec<Outgoing>) {
        let far = |at: [f64; 3]| {
            let square: f64 = at
                .iter()
                .zip(packet.position)
                .map(|(old, new)| (old - new) * (old - new))
                .sum();
            square.sqrt() > 1e-5
        };
        let (yaw, pitch) = (packet.yaw % 360.0, packet.pitch.clamp(-90.0, 90.0));
        match self.riding.as_mut().map(|riding| &mut riding.kind) {
            Some(RideKind::Mount(ride)) => {
                let mount = &mut ride.mount;
                if far(mount.glide.reported(mount.position)) {
                    mount.glide = Glide::NONE;
                    mount.position = packet.position;
                    mount.yaw = yaw;
                    mount.pitch = pitch;
                }
                out.push(Outgoing::MoveVehicle(mount.move_packet()));
            }
            Some(RideKind::Boat(boat)) => {
                if far(boat.glide.reported(boat.position)) {
                    boat.glide = Glide::NONE;
                    boat.position = packet.position;
                    boat.yaw = yaw;
                    boat.pitch = pitch;
                }
                out.push(Outgoing::MoveVehicle(boat.move_packet()));
            }
            _ => {}
        }
    }

    pub fn new() -> Self {
        Self {
            portal: [0.0; 2],
            nausea: [0.0; 2],
            turn: [0.0; 2],
            screen_ticks: 0,
            first_person: true,
            entity_id: -1,
            uuid: 0,
            player: Player::new(0.0, 0.0, 0.0, 0.0, 0.0),
            previous: [0.0; 3],
            positioned: false,
            chunk_ack: ChunkAck::Idle,
            clock: TickClock::default(),
            interactor: Interactor::new(),
            interaction_scratch: Vec::new(),
            raycast_scratch: RefCell::new(Vec::new()),
            attack_held: false,
            suppress_dig_continue: false,
            item_user: ItemUser::new(),
            use_down: false,
            held_use: HeldUse::default(),
            sent_slot: 0,
            due_slot: 0,
            held: Slot::empty(),
            offhand: Slot::empty(),
            offhand_use: HeldUse::default(),
            using_offhand: false,
            cooldowns: ItemCooldowns::new(),
            vitals: VitalSigns::default(),
            xp_progress: 0.0,
            xp_level: 0,
            dead: false,
            game_mode: 0,
            hardcore: false,
            sent_sprinting: false,
            dig_data: DigData::shared(),
            dig_state: DigState::default(),
            dig_effects: DigEffects::default(),
            armor: 0.0,
            max_health: DEFAULT_MAX_HEALTH,
            absorption: 0.0,
            air: MAX_AIR_SUPPLY,
            eyes_in_water: false,
            status: BTreeMap::new(),
            attribute_bases: BTreeMap::new(),
            pushers: Vec::new(),
            spin_targets: Vec::new(),
            rockets: 0,
            in_rain: false,
            vehicle_boxes: Vec::new(),
            riding: None,
            entity_names: Vec::new(),
            waiting: Vec::new(),
            on_fire: false,
            bed: None,
            sleep_ticks: 0,
            dead_ticks: 0,
            score: 0,
            view_bob: ViewBob::default(),
            fov: [1.0; 2],
            fov_effects: 1.0,
            #[cfg(feature = "dev")]
            shot_partial: None,
            hand_motion: HandMotion::default(),
            hands_busy: false,
            steps: StepTracker::new(),
            motion_scratch: Vec::new(),
            motion_sounds: Vec::new(),
            eat_crumbs: Vec::new(),
            tick_count: 0,
            loading: false,
            placed: Cell::new(None),
            tool_use: None,
            placed_plan: RefCell::new(Vec::new()),
            predicted_placements: Vec::new(),
            block_predictions: BlockPredictions::default(),
            predicted_cells: Default::default(),
        }
    }

    pub fn join(&mut self, entity_id: i32, game_mode: i8, hardcore: bool) {
        let dig_data = self.dig_data.clone();
        let entity_names = std::mem::take(&mut self.entity_names);
        *self = Self::new();
        self.dig_data = dig_data;
        self.entity_names = entity_names;
        self.entity_id = entity_id;
        self.game_mode = game_mode;
        self.hardcore = hardcore;
    }

    /// The dimension type's `ultrawarm` flag (Join Game, Respawn): flowing lava pushes harder.
    pub fn set_ultrawarm(&mut self, ultrawarm: bool) {
        self.player.ultrawarm = ultrawarm;
    }

    /// The loading terrain screen opens (Join Game, Respawn). The real 1.21.11 client sends only
    /// Client Tick End each tick until the screen closes (`1.21.11-dimension` traces `to_end`,
    /// `to_nether`, `death`): no input, no movement, no position reminder.
    pub fn begin_loading(&mut self) {
        self.loading = true;
    }

    /// The loading screen closed: Player Loaded goes out, ahead of the tick's other packets.
    pub fn finish_loading(&mut self, out: &mut Vec<Outgoing>) {
        if self.loading {
            self.loading = false;
            out.push(Outgoing::PlayerLoaded(PlayerLoaded));
        }
    }

    /// The player's velocity, for traces.
    pub fn velocity(&self) -> [f64; 3] {
        self.player.velocity
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    /// A Respawn packet: a new player in the new dimension. `kept` is the packet's data-kept mask
    /// (protocol wiki, Respawn): bit 0 keeps the attributes, bit 1 keeps the entity data. What a
    /// bit does not keep starts over, as `join` does, except that attribute base values always
    /// survive (recorded: `respawn_keep` in `traces/1.21.11-server-play/loading.json`). Bits above
    /// those two mean nothing.
    pub fn respawn(&mut self, entity_id: i32, game_mode: i8, hardcore: bool, kept: u8) {
        let attributes = (kept & KEEP_ATTRIBUTES != 0).then_some({
            (
                self.player.attributes,
                self.armor,
                self.max_health,
                self.dig_state.block_break_speed,
                self.dig_state.mining_efficiency,
                self.dig_state.submerged_mining_speed,
            )
        });
        let data = (kept & KEEP_METADATA != 0).then_some({
            (
                self.vitals.health,
                self.absorption,
                self.air,
                self.player.ticks_frozen,
                self.on_fire,
                self.player.fall_flying,
            )
        });
        let bases = std::mem::take(&mut self.attribute_bases);
        self.join(entity_id, game_mode, hardcore);
        self.apply_attributes(&UpdateAttributes {
            entity_id,
            attributes: bases
                .into_iter()
                .map(|(id, base)| EntityAttribute {
                    id,
                    base,
                    modifiers: Vec::new(),
                })
                .collect(),
        });
        if let Some((attributes, armor, max_health, break_speed, efficiency, submerged)) =
            attributes
        {
            self.player.attributes = attributes;
            self.armor = armor;
            self.max_health = max_health;
            self.dig_state.block_break_speed = break_speed;
            self.dig_state.mining_efficiency = efficiency;
            self.dig_state.submerged_mining_speed = submerged;
        }
        if let Some((health, absorption, air, frozen_ticks, on_fire, fall_flying)) = data {
            self.vitals.health = health;
            self.absorption = absorption;
            self.air = air;
            self.player.ticks_frozen = frozen_ticks;
            self.on_fire = on_fire;
            self.player.fall_flying = fall_flying;
        }
    }

    /// The shot harness's hosted world is never hardcore; its hardcore scenarios turn it on.
    #[cfg(feature = "dev")]
    pub fn set_hardcore(&mut self, hardcore: bool) {
        self.hardcore = hardcore;
    }

    pub fn entity_id(&self) -> i32 {
        self.entity_id
    }

    pub fn is_positioned(&self) -> bool {
        self.positioned
    }

    /// Replaces the interaction state, for tests that continue a recorded sequence counter.
    #[doc(hidden)]
    pub fn replace_interactor(&mut self, interactor: Interactor) {
        self.interactor = interactor;
    }

    /// Whether the client is holding an item use such as eating or blocking.
    #[doc(hidden)]
    pub fn using_item(&self) -> bool {
        self.item_user.is_using()
    }

    #[cfg(test)]
    fn player(&self) -> &Player {
        &self.player
    }

    #[doc(hidden)]
    pub fn physics(&self) -> &Player {
        &self.player
    }

    #[doc(hidden)]
    pub fn replace_physics(&mut self, player: Player) {
        self.previous = player.position;
        self.player = player;
        self.positioned = true;
    }

    #[doc(hidden)]
    pub fn set_report_data(
        &mut self,
        items: &ItemRegistry,
        attributes: ReportNames,
        effects: ReportNames,
    ) {
        self.dig_data = Arc::new(DigData::new(items, attributes, effects));
    }

    #[doc(hidden)]
    pub fn immediate_break_target(&self, world: &impl CollisionWorld) -> Option<BlockPos> {
        let hit = self.crosshair_hit(world)?;
        let speed = self.dig_speed(world, Some(&hit));
        let breaks = if self.player.abilities.instabuild {
            self.creative_can_break(world)
        } else {
            speed >= 1.0
        };
        breaks.then_some(BlockPos {
            x: hit.pos[0],
            y: hit.pos[1],
            z: hit.pos[2],
        })
    }

    #[doc(hidden)]
    pub fn dig_destroy_delay(&self) -> u8 {
        self.interactor.destroy_delay()
    }

    pub fn yaw(&self) -> f32 {
        self.player.yaw
    }

    pub fn pitch(&self) -> f32 {
        self.player.pitch
    }

    #[cfg(test)]
    fn ticks_and_clock(&self) -> (u64, u32) {
        (self.tick_count, self.clock.micros)
    }

    /// How far into the next tick the clock is, from 0 to 1.
    fn tick_fraction(&self) -> f32 {
        #[cfg(feature = "dev")]
        if let Some(partial) = self.shot_partial {
            return partial;
        }
        self.clock.partial()
    }

    pub fn position(&self) -> [f64; 3] {
        self.player.position
    }

    /// The height of the player's box in the current pose.
    pub fn height(&self) -> f32 {
        self.player
            .pose
            .scaled_dimensions(self.player.attributes.scale as f32)
            .height
    }

    /// The server's item cooldowns and how far the frame is into the next tick.
    pub fn item_cooldowns(&self) -> (&ItemCooldowns, f32) {
        (&self.cooldowns, self.tick_fraction())
    }

    /// The feet this frame, between the last two ticks.
    pub fn feet(&self) -> [f64; 3] {
        let alpha = f64::from(self.tick_fraction());
        let lerp = |from: f64, to: f64| from + (to - from) * alpha;
        [
            lerp(self.previous[0], self.player.position[0]),
            lerp(self.previous[1], self.player.position[1]),
            lerp(self.previous[2], self.player.position[2]),
        ]
    }

    pub fn eye(&self) -> DVec3 {
        let alpha = f64::from(self.tick_fraction());
        let lerp = |from: f64, to: f64| from + (to - from) * alpha;
        DVec3::new(
            lerp(self.previous[0], self.player.position[0]),
            lerp(self.previous[1], self.player.position[1]) + f64::from(self.player.eye_height()),
            lerp(self.previous[2], self.player.position[2]),
        )
    }

    /// Where the camera sits: the eye with the eased camera height (see
    /// `Player::ease_camera_eye`), so it does not jump when the pose changes.
    pub fn camera_eye(&self) -> DVec3 {
        let alpha = self.tick_fraction();
        let eye = self.eye();
        let eased = self.player.camera_eye_height_at(alpha);
        DVec3::new(
            eye.x,
            eye.y - f64::from(self.player.eye_height()) + f64::from(eased),
            eye.z,
        )
    }

    /// Turns by whole degrees; the caller applies mouse sensitivity.
    pub fn turn(&mut self, yaw: f32, pitch: f32) {
        self.player.yaw += yaw;
        self.player.pitch =
            (self.player.pitch + pitch).clamp(-MAX_PITCH_DEGREES, MAX_PITCH_DEGREES);
        self.limit_look_on_boat();
    }

    /// A boat rider looks at most 105 degrees to either side, as soon as the mouse moves.
    fn limit_look_on_boat(&mut self) {
        if let Some(Riding { kind, .. }) = &self.riding {
            let boat_yaw = match kind {
                RideKind::Boat(boat) => Some(boat.yaw),
                RideKind::Passive(ride) => ride.boat_yaw(),
                RideKind::Mount(_) => None,
            };
            if let Some(yaw) = boat_yaw {
                self.player.yaw = clamp_to_boat(self.player.yaw, yaw);
            }
        }
    }

    pub fn sprinting(&self) -> bool {
        self.player.sprinting
    }

    pub fn crouching(&self) -> bool {
        self.player.crouching
    }

    /// Blocks moved over the last tick: horizontal, vertical.
    pub fn tick_motion(&self) -> (f64, f64) {
        let [x, y, z] = self.player.position;
        let [px, py, pz] = self.previous;
        ((x - px).hypot(z - pz), y - py)
    }

    pub fn flying(&self) -> bool {
        self.player.abilities.flying
    }

    pub fn sleeping(&self) -> bool {
        self.bed.is_some()
    }

    /// The alpha, out of 255, of the dark sheet over a sleeper's picture (up to 220).
    pub fn sleep_darkness(&self) -> u8 {
        let ticks = u16::from(self.sleep_ticks);
        let share = if ticks <= 100 {
            ticks
        } else {
            110u16.saturating_sub(ticks) * 10
        };
        (share * 220 / 100).min(220) as u8
    }

    fn sleep_tick(&mut self) {
        if self.bed.is_some() {
            self.sleep_ticks = (self.sleep_ticks + 1).min(100);
        } else if self.sleep_ticks > 0 {
            self.sleep_ticks = self.sleep_ticks.max(100) + 1;
            if self.sleep_ticks >= 110 {
                self.sleep_ticks = 0;
            }
        }
    }

    pub fn score(&self) -> i32 {
        self.score
    }

    /// The command that gets a sleeping player up.
    pub fn leave_bed(&self) -> Option<Outgoing> {
        self.bed.map(|_| {
            Outgoing::PlayerCommand(PlayerCommand {
                entity_id: self.entity_id,
                action: COMMAND_LEAVE_BED,
                jump_boost: 0,
            })
        })
    }

    fn lie_down(&mut self, bed: Option<[i32; 3]>) {
        self.bed = bed;
        match bed {
            Some(bed) => self.player.lie_down(bed),
            None => self.player.get_up(),
        }
    }

    pub fn apply_position(&mut self, sync: &SyncPosition, out: &mut Vec<Outgoing>) {
        // The confirmation goes first, then the echo of the new place (the session leaves
        // both to us, see `PlaySession::reply_from_caller`).
        out.push(Outgoing::ConfirmTeleport(ConfirmTeleport {
            teleport_id: sync.teleport_id,
        }));
        // A rider stays on the seat and only says where that is.
        if self.riding.is_none() {
            self.player.apply_sync_position(sync);
            self.previous = self.player.position;
        }
        self.positioned = true;
        let [x, y, z] = self.player.position;
        out.push(Outgoing::Move(MovePacket::PosRot(MovePlayerPosRot {
            x,
            y,
            z,
            yaw: self.player.yaw,
            pitch: self.player.pitch,
            flags: movement_flags(false, false),
        })));
    }

    pub fn apply_rotation(&mut self, rotation: &PlayerRotation) {
        self.player.yaw = if rotation.relative_yaw {
            self.player.yaw + rotation.yaw
        } else {
            rotation.yaw
        };
        self.player.pitch = if rotation.relative_pitch {
            self.player.pitch + rotation.pitch
        } else {
            rotation.pitch
        };
    }

    pub fn apply_abilities(&mut self, flags: i8, flying_speed: f32, walking_speed: f32) {
        let abilities = &mut self.player.abilities;
        abilities.invulnerable = flags & ABILITY_INVULNERABLE != 0;
        abilities.may_fly = flags & ABILITY_MAY_FLY != 0;
        abilities.instabuild = flags & ABILITY_INSTABUILD != 0;
        abilities.flying = abilities.may_fly && flags & ABILITY_FLYING != 0;
        abilities.flying_speed = flying_speed;
        abilities.walking_speed = walking_speed;
    }

    /// The wheel in spectator mode, positive away from the user. Nothing is sent; the next
    /// abilities packet of the server replaces the speed.
    pub fn scroll_flying_speed(&mut self, notches: i32) {
        let speed = &mut self.player.abilities.flying_speed;
        *speed = scrolled_flying_speed(*speed, notches);
    }

    pub fn apply_velocity(&mut self, entity_id: i32, velocity: [f64; 3]) {
        if entity_id == self.entity_id {
            self.player.velocity = velocity;
        }
    }

    /// An explosion near the player: its knockback is added to the player's motion
    /// (`1.21.11-explode`, the Explode packet's player knockback).
    pub fn apply_explosion(&mut self, knockback: Option<[f64; 3]>) {
        if let Some(push) = knockback {
            for (velocity, add) in self.player.velocity.iter_mut().zip(push) {
                *velocity += add;
            }
        }
    }

    pub fn apply_health(&mut self, packet: &SetHealth) {
        self.player.food_level = packet.food;
        self.vitals = VitalSigns {
            health: packet.health,
            food: packet.food,
            saturation: packet.saturation,
        };
        let dead = packet.health <= 0.0;
        if dead && !self.dead {
            // Death interrupts digging silently.
            self.attack_held = false;
            self.suppress_dig_continue = false;
            self.interactor.clear_digging();
            self.use_down = false;
            self.item_user.stop();
        }
        self.dead = dead;
    }

    pub fn is_dead(&self) -> bool {
        self.dead
    }

    pub fn vitals(&self) -> VitalSigns {
        self.vitals
    }

    pub fn apply_experience(&mut self, packet: &SetExperience) {
        self.xp_progress = packet.progress.clamp(0.0, 1.0);
        self.xp_level = packet.level.max(0);
    }

    /// The armor points shown in the HUD: the minecraft:armor attribute, rounded down.
    pub fn armor_points(&self) -> i32 {
        self.armor.floor().max(0.0) as i32
    }

    /// The absorption hearts from entity data, in points, rounded up.
    pub fn absorption_points(&self) -> i32 {
        self.absorption.ceil().max(0.0) as i32
    }

    pub fn air_supply(&self) -> i32 {
        self.air
    }

    /// The view bob for this frame, before the View Bobbing option applies.
    pub fn bobbing(&self) -> Bobbing {
        self.view_bob.sample(self.tick_fraction())
    }

    /// The screenshot harness draws a frame with the real client's partial tick.
    #[cfg(feature = "dev")]
    pub fn set_shot_partial(&mut self, partial: Option<f32>) {
        self.shot_partial = partial;
    }

    /// Puts the walk phase and bob amount of a real recording in (the shot harness presses no keys).
    pub fn set_view_bob(&mut self, walked_o: f32, walked: f32, amount_o: f32, amount: f32) {
        self.view_bob = ViewBob::from_ticks(walked_o, walked, amount_o, amount);
    }

    /// The first-person hand for this frame: equip height, sway and the item that is drawn.
    pub fn hand_frame(&self) -> HandFrame<'_> {
        self.hand_motion
            .main_frame(self.tick_fraction(), self.player.yaw, self.player.pitch)
    }

    /// The off hand for this frame.
    pub fn off_hand_frame(&self) -> HandFrame<'_> {
        self.hand_motion.off_frame(self.tick_fraction())
    }

    /// How far a drawn bow narrows the field of view: 1 at no draw, 0.85 at a full draw (20
    /// ticks), with the square of the draw time in between. Measured on the real client's
    /// frames (`1.21.11-shots-use` `bowd`): the picture scales by 1.024, 1.040, 1.087, 1.156 and
    /// 1.216 at 7, 9, 13, 17 and 21 ticks of draw.
    fn bow_fov_scale(&self) -> f32 {
        if !self.item_user.is_using() || !matches!(self.active_use().action, UseAction::Bow) {
            return 1.0;
        }
        let progress = (self.item_user.use_ticks() as f32 / 20.0).min(1.0);
        1.0 - 0.15 * progress * progress
    }

    /// The field of view moves half the way to its target each tick, from what the tick
    /// started with, and stays between 0.1 and 1.5. The target is the mean of 1 and the
    /// ground speed over the walking speed, a tenth more while flying, narrowed by a drawn
    /// bow, and scaled towards 1 by the FOV Effects option (real client, `1.21.11-fov`).
    fn tick_fov(&mut self) {
        let walking = f64::from(self.player.abilities.walking_speed);
        let mut target = 1.0;
        if walking > 0.0 {
            let sprint = if self.sprinting() {
                1.0 + mako_physics_v774::SPRINT_SPEED_MODIFIER
            } else {
                1.0
            };
            let speed = self.player.attributes.movement_speed * sprint;
            target = ((speed / walking + 1.0) / 2.0) as f32;
        }
        if self.flying() {
            target *= 1.1;
        }
        target *= self.bow_fov_scale();
        target = 1.0 + (target - 1.0) * self.fov_effects;
        // A spyglass shows a tenth of the field of view, whatever else changes it.
        if self.first_person && self.scoping() {
            target = 0.1;
        }
        self.fov[0] = self.fov[1];
        self.fov[1] = (self.fov[1] + (target - self.fov[1]) * 0.5).clamp(0.1, 1.5);
    }

    /// What the view narrows to with the camera under water: 6/7 (FOV 70 draws as 60), blended
    /// by FOV Effects (real frames at 0.5 and 1, `1.21.11-shots-underfov`).
    pub fn water_fov_scale(&self) -> f32 {
        1.0 - self.fov_effects / 7.0
    }

    /// The FOV Effects option, from 0 to 1.
    pub fn set_fov_effects(&mut self, scale: f32) {
        self.fov_effects = scale;
    }

    /// The texture ids of the pictures the worn armour draws over the view (a carved pumpkin's
    /// blur, or any `equippable` camera overlay), bottom one first: feet up to head.
    pub fn camera_overlays<'a>(&'a self, world: &'a World) -> [Option<&'a str>; 4] {
        std::array::from_fn(|from_feet| {
            let index = ARMOUR_SLOT_NAMES.len() - 1 - from_feet;
            // Menu slots 5 to 8 are head, chest, legs, feet.
            let stack = world.inventory.player_slots.get(5 + index)?;
            if stack.is_empty() {
                return None;
            }
            let patched = stack.added.iter().find_map(|component| match component {
                DataComponent::Equippable(equippable) => Some(equippable),
                _ => None,
            });
            if let Some(equippable) = patched {
                // Equipment slot ids: feet 1, legs 2, chest 3, head 4 (the `equippable` component
                // in the protocol documentation, minecraft.wiki Java_Edition_protocol/Slot_data).
                let worn = equippable.slot == 4 - index as i32;
                return equippable.camera_overlay.as_deref().filter(|_| worn);
            }
            if stack.removed.contains(&EQUIPPABLE_COMPONENT) {
                return None;
            }
            let name = self.dig_data.item_name(stack.item_id, &world.registries)?;
            let (slot, texture) = self.dig_data.camera_overlays.get(name)?;
            (*slot == ARMOUR_SLOT_NAMES[index]).then_some(&**texture)
        })
    }

    pub fn set_first_person(&mut self, first_person: bool) {
        self.first_person = first_person;
    }

    /// Looking through a spyglass.
    pub fn scoping(&self) -> bool {
        self.item_user.is_using() && self.active_use().spyglass
    }

    /// The hand an item is in use in (`true`: the off hand), for the player's own model.
    pub fn use_hand(&self) -> Option<bool> {
        self.item_user.is_using().then_some(self.using_offhand)
    }

    /// The portal and nausea strengths and the turning of the distortion (Minecraft Wiki,
    /// Nausea and Nether portal; real client, `1.21.11-shots-overlay-measure`).
    fn tick_distortion(&mut self, world: &impl CollisionWorld) {
        self.screen_ticks = self.screen_ticks.wrapping_add(1);
        let step = if self.in_nether_portal(world) {
            PORTAL_GAIN
        } else {
            -PORTAL_FADE
        };
        self.portal = [self.portal[1], (self.portal[1] + step).clamp(0.0, 1.0)];
        let left = self
            .status_effects()
            .find_map(|(name, effect)| (name == "minecraft:nausea").then_some(effect.duration));
        self.nausea = match left {
            None => [0.0; 2],
            Some(left) => {
                let step = if left == EFFECT_INFINITE || left > NAUSEA_LAST_TICKS {
                    NAUSEA_GAIN
                } else {
                    -NAUSEA_FADE
                };
                [self.nausea[1], (self.nausea[1] + step).clamp(0.0, 1.0)]
            }
        };
        // Each distortion turns at its own speed, both together by the mean of the two
        // weighted by strength. The angle is kept when they end.
        let (portal, nausea) = (self.portal[1], self.nausea[1]);
        let both = portal + nausea;
        let speed = if both > 0.0 {
            (PORTAL_TURN * portal + NAUSEA_TURN * nausea) / both
        } else {
            0.0
        };
        let before = self.turn[1] % 360.0;
        self.turn = [before, before + speed];
    }

    /// Whether the player's box reaches into a nether portal's pane.
    fn in_nether_portal(&self, world: &impl CollisionWorld) -> bool {
        let Some(view) = world.dig_world() else {
            return false;
        };
        let feet = self.feet();
        let [x, y, z] = feet;
        let (lo, hi) = ([x - 0.3, y, z - 0.3], [x + 0.3, y + 1.8, z + 0.3]);
        let cells = |axis: usize| lo[axis].floor() as i32..=hi[axis].floor() as i32;
        cells(0).any(|bx| {
            cells(1).any(|by| {
                cells(2).any(|bz| {
                    view.world.block(bx, by, bz).is_some_and(|state| {
                        view.registry.block_name(state) == Some("minecraft:nether_portal")
                            // The pane is a quarter block thick, across the other axis.
                            && {
                                let across = if view.registry.property(state, "axis") == Some("z") {
                                    (0, bx)
                                } else {
                                    (2, bz)
                                };
                                let start = f64::from(across.1);
                                lo[across.0] < start + 0.625 && hi[across.0] > start + 0.375
                            }
                    })
                })
            })
        })
    }

    /// The portal distortion this frame, 0 to 1.
    pub fn portal_intensity(&self) -> f32 {
        let [before, after] = self.portal;
        before + (after - before) * self.tick_fraction()
    }

    /// The nausea distortion this frame, 0 to 1.
    pub fn nausea_intensity(&self) -> f32 {
        let [before, after] = self.nausea;
        before + (after - before) * self.tick_fraction()
    }

    /// The angle of the distortion's turning axis this frame, degrees.
    pub fn distortion_angle(&self) -> f32 {
        let [before, after] = self.turn;
        before + (after - before) * self.tick_fraction()
    }

    /// The player's ticks with the part of this one, for what the screen moves by frame.
    pub fn screen_time(&self) -> f32 {
        self.screen_ticks as f32 + self.tick_fraction()
    }

    /// Ticks since the player appeared, which the portal texture animates by.
    pub fn screen_ticks(&self) -> u32 {
        self.screen_ticks
    }

    /// The field of view this frame as a multiple of the option.
    pub fn fov_scale(&self) -> f32 {
        let [before, after] = self.fov;
        before + (after - before) * self.tick_fraction()
    }

    /// The hand an item is in use in (`true`: the off hand) and what the use looks like in
    /// first person: a meal or a drink shakes and tucks in, a raised shield sits still. Other
    /// uses (a bow, a spyglass) have no pose of their own yet.
    pub fn hand_use(&self) -> Option<(bool, HandUse)> {
        // A riptide launch spins whatever both hands hold.
        if self.player.spin_attack {
            return Some((false, HandUse::Spin));
        }
        if !self.item_user.is_using() {
            return None;
        }
        let held = self.active_use();
        let drawn = self.item_user.use_ticks() as f32 + self.tick_fraction();
        let kind = match held.action {
            UseAction::Consume { .. } if held.consume_ticks > 0 => {
                let total = held.consume_ticks as f32;
                HandUse::Eat {
                    remaining: total - drawn + 1.0,
                    total,
                }
            }
            UseAction::Hold if held.block_delay.is_some() => HandUse::Block,
            UseAction::Hold => match held.tool {
                Some(HeldTool::Brush) => HandUse::Brush {
                    remaining: BRUSH_USE_TICKS - drawn + 1.0,
                },
                Some(HeldTool::Horn) => HandUse::Horn,
                None => return None,
            },
            UseAction::Bow => HandUse::Bow { drawn },
            UseAction::Crossbow { .. } => HandUse::Crossbow {
                drawn,
                charge: held.charge_ticks as f32,
            },
            UseAction::Trident { .. } => HandUse::Trident { drawn },
            _ => return None,
        };
        Some((self.using_offhand, kind))
    }

    /// Whether the fire overlay covers the view: the server says the player burns and the
    /// player is no spectator. Fire resistance does not hide it.
    pub fn fire_overlay(&self) -> bool {
        self.on_fire && self.game_mode != GAME_MODE_SPECTATOR
    }

    pub fn frozen_ticks(&self) -> i32 {
        self.player.ticks_frozen
    }

    pub fn eyes_in_water(&self) -> bool {
        self.eyes_in_water
    }

    pub fn max_health(&self) -> f32 {
        self.max_health
    }

    /// Active mob effects by registry name, in id order.
    pub fn status_effects(&self) -> impl Iterator<Item = (&str, ActiveEffect)> + '_ {
        self.status
            .iter()
            .filter_map(|(id, effect)| Some((self.dig_data.effects.name(*id)?, *effect)))
    }

    pub fn has_effect(&self, name: &str) -> bool {
        self.status_effects().any(|(effect, _)| effect == name)
    }

    pub fn xp_progress(&self) -> f32 {
        self.xp_progress
    }

    pub fn xp_level(&self) -> i32 {
        self.xp_level
    }

    /// Whether the first-person hand is drawn: a spectator has none.
    pub fn has_hand(&self) -> bool {
        self.game_mode != GAME_MODE_SPECTATOR
    }

    pub fn game_mode(&self) -> i8 {
        self.game_mode
    }

    pub fn hardcore(&self) -> bool {
        self.hardcore
    }

    pub fn selected_slot(&self) -> i16 {
        self.interactor.selected_slot()
    }

    pub fn apply_held_slot(&mut self, slot: i32) {
        self.interactor.server_slot(slot);
        self.due_slot = self.interactor.selected_slot();
    }

    pub fn apply_event(&mut self, event: &PlayEvent, out: &mut Vec<Outgoing>) -> bool {
        match event {
            PlayEvent::Position(sync) => self.apply_position(sync, out),
            PlayEvent::Ping(id) => {
                if matches!(self.chunk_ack, ChunkAck::WaitingForPing(_)) {
                    self.chunk_ack = ChunkAck::Idle;
                }
                out.push(Outgoing::Pong(Pong { id: *id }));
            }
            PlayEvent::PlayerRotation(rotation) => self.apply_rotation(rotation),
            PlayEvent::Abilities(abilities) => self.apply_abilities(
                abilities.flags,
                abilities.flying_speed,
                abilities.walking_speed,
            ),
            PlayEvent::EntityMotion(motion) => {
                self.apply_velocity(motion.entity_id, motion.velocity.0)
            }
            PlayEvent::Health(health) => self.apply_health(health),
            PlayEvent::Experience(experience) => self.apply_experience(experience),
            PlayEvent::HeldSlot(slot) => self.apply_held_slot(*slot),
            PlayEvent::Attributes(packet) if packet.entity_id == self.entity_id => {
                self.apply_attributes(packet)
            }
            PlayEvent::MobEffect(packet) if packet.entity_id == self.entity_id => {
                self.apply_effect(packet)
            }
            PlayEvent::RemoveMobEffect(packet) if packet.entity_id == self.entity_id => {
                self.remove_effect(packet)
            }
            PlayEvent::SetEntityData(packet) if packet.entity_id == self.entity_id => {
                self.apply_metadata(packet)
            }
            PlayEvent::GameEvent(event) if event.reason == GAME_EVENT_CHANGE_GAME_MODE => {
                self.game_mode = event.value as i8;
            }
            PlayEvent::Cooldown(cooldown) => self
                .cooldowns
                .set(&cooldown.cooldown_group, cooldown.cooldown_ticks),
            // A swing the server gives our own arm (a bed, a sign): the real client swings it
            // and reports the swing like one of its own (`1.21.11-own-animate`).
            PlayEvent::Animate(packet)
                if packet.entity_id == self.entity_id
                    && matches!(packet.animation, ANIMATE_MAIN_HAND | ANIMATE_OFF_HAND) =>
            {
                let hand = if packet.animation == ANIMATE_OFF_HAND {
                    OFF_HAND
                } else {
                    MAIN_HAND
                };
                out.push(Outgoing::Interact(self.interactor.swing_in(hand)));
            }
            _ => return false,
        }
        true
    }

    fn apply_attributes(&mut self, packet: &UpdateAttributes) {
        for attribute in &packet.attributes {
            let Some(name) = self.dig_data.attributes.name(attribute.id) else {
                continue;
            };
            self.attribute_bases.insert(attribute.id, attribute.base);
            let instance = AttributeInstance {
                base: attribute.base,
                modifiers: attribute
                    .modifiers
                    .iter()
                    // The physics adds the sprint bonus itself from its own
                    // sprint state; the server's copy may lag behind it.
                    .filter(|m| m.id != SPRINTING_MODIFIER)
                    .map(|m| (m.id.clone(), (m.amount, m.operation)))
                    .collect(),
            };
            let exact = instance.value();
            let value = exact as f32;
            let attributes = &mut self.player.attributes;
            match name {
                "minecraft:movement_speed" => attributes.movement_speed = exact,
                "minecraft:gravity" => attributes.gravity = exact,
                "minecraft:jump_strength" => attributes.jump_strength = exact,
                "minecraft:step_height" => attributes.step_height = exact,
                "minecraft:sneaking_speed" => attributes.sneaking_speed = exact,
                "minecraft:water_movement_efficiency" => {
                    attributes.water_movement_efficiency = exact;
                }
                "minecraft:movement_efficiency" => attributes.movement_efficiency = exact,
                "minecraft:attack_damage" => attributes.attack_damage = exact,
                "minecraft:attack_speed" => attributes.attack_speed = exact,
                "minecraft:attack_knockback" => attributes.attack_knockback = exact,
                "minecraft:sweeping_damage_ratio" => attributes.sweeping_damage_ratio = exact,
                "minecraft:entity_interaction_range" => {
                    attributes.entity_interaction_range = exact;
                }
                "minecraft:block_interaction_range" => {
                    attributes.block_interaction_range = exact;
                }
                "minecraft:safe_fall_distance" => attributes.safe_fall_distance = exact,
                "minecraft:fall_damage_multiplier" => attributes.fall_damage_multiplier = exact,
                "minecraft:scale" => attributes.scale = exact,
                "minecraft:armor" => self.armor = value,
                "minecraft:max_health" => self.max_health = value,
                "minecraft:block_break_speed" => self.dig_state.block_break_speed = value,
                "minecraft:mining_efficiency" => self.dig_state.mining_efficiency = value,
                "minecraft:submerged_mining_speed" => {
                    self.dig_state.submerged_mining_speed = value;
                }
                _ => {}
            }
        }
    }

    fn apply_metadata(&mut self, packet: &SetEntityData) {
        for entry in &packet.entries {
            match (entry.index, &entry.value) {
                (METADATA_SHARED_FLAGS, EntityDataValue::Byte(flags)) => {
                    self.player.fall_flying = (*flags as u8) & SHARED_FLAG_GLIDING != 0;
                    self.on_fire = (*flags as u8) & SHARED_FLAG_ON_FIRE != 0;
                }
                (METADATA_AIR_SUPPLY, EntityDataValue::Int(air)) => self.air = *air,
                (METADATA_SCORE, EntityDataValue::Int(score)) => self.score = *score,
                (METADATA_SLEEPING_POS, EntityDataValue::OptionalBlockPos(bed)) => {
                    self.lie_down(bed.map(|bed| [bed.x, bed.y, bed.z]));
                }
                (METADATA_FROZEN_TICKS, EntityDataValue::Int(ticks)) => {
                    self.player.set_ticks_frozen(*ticks)
                }
                (METADATA_ADDITIONAL_HEARTS, EntityDataValue::Float(hearts)) => {
                    self.absorption = *hearts;
                }
                (METADATA_LIVING_FLAGS, EntityDataValue::Byte(flags)) => {
                    // The server ends a meal or drink by clearing the flag.
                    let active = (*flags as u8) & LIVING_FLAG_HAND_ACTIVE != 0;
                    let effects = self.active_use().effects;
                    self.item_user.server_flag(active, effects);
                    self.player.use_effects = effects;
                    self.player.spin_attack = (*flags as u8) & LIVING_FLAG_SPIN_ATTACK != 0;
                }
                _ => {}
            }
        }
    }

    fn effect_slot(&mut self, effect_id: i32) -> Option<&mut u8> {
        match self.dig_data.effects.name(effect_id)? {
            "minecraft:haste" => Some(&mut self.dig_effects.haste),
            "minecraft:conduit_power" => Some(&mut self.dig_effects.conduit_power),
            "minecraft:mining_fatigue" => Some(&mut self.dig_effects.mining_fatigue),
            // Speed and slowness need no slot: they reach movement as
            // `movement_speed` modifiers in Update Attributes.
            "minecraft:jump_boost" => Some(&mut self.player.effects.jump_boost),
            "minecraft:levitation" => Some(&mut self.player.effects.levitation),
            "minecraft:slow_falling" => Some(&mut self.player.effects.slow_falling),
            "minecraft:dolphins_grace" => Some(&mut self.player.effects.dolphins_grace),
            "minecraft:blindness" => Some(&mut self.player.effects.blindness),
            "minecraft:darkness" => Some(&mut self.player.effects.darkness),
            _ => None,
        }
    }

    fn apply_effect(&mut self, packet: &UpdateMobEffect) {
        let level = packet
            .amplifier
            .saturating_add(1)
            .clamp(0, i32::from(u8::MAX)) as u8;
        self.status.insert(
            packet.effect_id,
            ActiveEffect {
                amplifier: packet.amplifier,
                duration: packet.duration,
                ambient: packet.flags & EFFECT_FLAG_AMBIENT != 0,
                show_icon: packet.flags & EFFECT_FLAG_ICON != 0,
                show_particles: packet.flags & EFFECT_FLAG_PARTICLES != 0,
            },
        );
        if packet.flags & EFFECT_FLAG_BLEND == 0
            && self.dig_data.effects.name(packet.effect_id) == Some("minecraft:nausea")
        {
            self.nausea = [1.0; 2];
        }
        if let Some(slot) = self.effect_slot(packet.effect_id) {
            *slot = level;
        }
    }

    fn remove_effect(&mut self, packet: &RemoveMobEffect) {
        self.drop_effect(packet.effect_id);
    }

    fn drop_effect(&mut self, effect_id: i32) {
        self.status.remove(&effect_id);
        if let Some(slot) = self.effect_slot(effect_id) {
            *slot = 0;
        }
    }

    fn expire_effects(&mut self) {
        let mut expired = Vec::new();
        for (id, effect) in &mut self.status {
            if effect.duration == EFFECT_INFINITE {
                continue;
            }
            effect.duration -= 1;
            if effect.duration <= 0 {
                expired.push(*id);
            }
        }
        for id in expired {
            self.drop_effect(id);
        }
    }

    /// The block being dug in survival and its break progress (0 to 1).
    pub fn dig_progress(&self) -> Option<(BlockPos, f32)> {
        self.interactor.dig_progress()
    }

    /// Whether a dig was started and is still going, as the real client's `isDestroying`.
    pub fn is_destroying(&self) -> bool {
        self.interactor.is_destroying()
    }

    fn eye_in_water(&self, world: &impl CollisionWorld) -> bool {
        let [x, y, z] = self.player.position;
        let eye = y + f64::from(self.player.eye_height());
        let kind = world
            .block_physics(x.floor() as i32, eye.floor() as i32, z.floor() as i32)
            .kind;
        matches!(
            kind,
            BlockKind::Water | BlockKind::BubbleColumnUp | BlockKind::BubbleColumnDown
        )
    }

    /// Restarts the attack charge when the main-hand stack changed since the last tick, as
    /// vanilla does after its charge counter goes up. Clones only on a change.
    fn track_held_item(&mut self, world: &impl CollisionWorld) {
        let Some(view) = world.dig_world() else {
            return;
        };
        let current = player_inventory_slot_to_menu_index(i32::from(self.selected_slot()))
            .and_then(|menu| view.world.inventory.player_slots.get(menu));
        let empty = Slot::empty();
        let current = current.unwrap_or(&empty);
        if *current != self.held {
            // Vanilla stops a use silently when the item itself changes; a
            // smaller stack (a bite) or new components keep it going.
            if current.item_id != self.held.item_id {
                self.item_user.stop();
            }
            self.held = current.clone();
            self.held_use = self.dig_data.held_use(current, &view.world.registries);
            self.interactor.reset_attack();
        }
        let chest = view
            .world
            .inventory
            .player_slots
            .get(CHEST_MENU_SLOT)
            .unwrap_or(&empty);
        self.player.has_glider = self.dig_data.gliding_gear(chest, &view.world.registries);
        let leather = |slot: usize, piece: &str| {
            view.world
                .inventory
                .player_slots
                .get(slot)
                .filter(|item| !item.is_empty())
                .and_then(|item| {
                    self.dig_data
                        .item_name(item.item_id, &view.world.registries)
                })
                .is_some_and(|name| {
                    without_minecraft_prefix(name)
                        .strip_prefix("leather_")
                        .is_some_and(|rest| rest == piece)
                })
        };
        self.player.wears_leather_boots = leather(FEET_MENU_SLOT, "boots");
        self.player.wears_leather_armour = self.player.wears_leather_boots
            || leather(HEAD_MENU_SLOT, "helmet")
            || leather(CHEST_MENU_SLOT, "chestplate")
            || leather(LEGS_MENU_SLOT, "leggings");
        let offhand = view.world.inventory.offhand_item();
        if *offhand != self.offhand {
            if self.using_offhand && offhand.item_id != self.offhand.item_id {
                self.item_user.stop();
            }
            self.offhand = offhand.clone();
            self.offhand_use = self.dig_data.held_use(offhand, &view.world.registries);
        }
    }

    fn active_use(&self) -> HeldUse {
        if self.using_offhand {
            self.offhand_use
        } else {
            self.held_use
        }
    }

    /// The stack's cooldown group (its `use_cooldown` group, else the item id) is cooling down.
    fn cooling_down(&self, slot: &Slot, world: &impl CollisionWorld) -> bool {
        if slot.is_empty() {
            return false;
        }
        let named = slot.added.iter().find_map(|component| match component {
            DataComponent::UseCooldown(cooldown) => cooldown.cooldown_group.as_deref(),
            _ => None,
        });
        if let Some(group) = named {
            return self.cooldowns.is_cooling(group);
        }
        let Some(view) = world.dig_world() else {
            return false;
        };
        self.dig_data
            .item_name(slot.item_id, &view.world.registries)
            .is_some_and(|group| self.cooldowns.is_cooling(group))
    }

    fn held_item_name<'a>(&'a self, view: &WorldCollider<'a>) -> Option<&'a str> {
        let menu = player_inventory_slot_to_menu_index(i32::from(self.selected_slot()))?;
        let held = view.world.inventory.player_slots.get(menu)?;
        if held.is_empty() {
            return None;
        }
        self.dig_data
            .item_name(held.item_id, &view.world.registries)
    }

    fn held_tool<'a>(&'a self, view: &WorldCollider<'a>) -> Option<&'a Tool> {
        let menu = player_inventory_slot_to_menu_index(i32::from(self.selected_slot()))?;
        let held = view.world.inventory.player_slots.get(menu)?;
        if held.is_empty() {
            return None;
        }
        self.dig_data.tool(held.item_id, &view.world.registries)
    }

    /// Creative mode cannot break blocks with swords, spears, tridents, maces or debug
    /// sticks (Minecraft Wiki, Breaking; `creative_sword` oracle trace).
    fn creative_can_break(&self, world: &impl CollisionWorld) -> bool {
        let Some(view) = world.dig_world() else {
            return true;
        };
        let Some(item) = self.held_item_name(&view) else {
            return true;
        };
        let short = item.strip_prefix("minecraft:").unwrap_or(item);
        !short.ends_with("_sword")
            && !short.ends_with("_spear")
            && !matches!(short, "trident" | "mace" | "debug_stick")
    }

    fn dig_speed(&self, world: &impl CollisionWorld, hit: Option<&BlockHit>) -> f32 {
        let Some(hit) = hit else {
            return 0.0;
        };
        let effects = self.dig_effects;
        let state = DigState {
            haste: effects.haste.max(effects.conduit_power),
            mining_fatigue: effects.mining_fatigue,
            eye_in_water: self.eye_in_water(world),
            on_ground: self.player.on_ground,
            ..self.dig_state
        };
        let unknown = DigBlock {
            name: "",
            protocol_id: None,
            hardness: dig::UNKNOWN,
        };
        let Some(view) = world.dig_world() else {
            return dig::destroy_progress(None, &unknown, None, &state);
        };
        let [x, y, z] = hit.pos;
        let block = view
            .world
            .block(x, y, z)
            .and_then(|block| view.dig_block(block))
            .unwrap_or(unknown);
        let tool = self.held_tool(&view);
        dig::destroy_progress(tool, &block, Some(&view.world.registries), &state)
    }

    pub fn crosshair_hit(&self, world: &impl CollisionWorld) -> Option<BlockHit> {
        if !self.positioned {
            return None;
        }
        let eye = [
            self.player.position[0],
            self.player.position[1] + f64::from(self.player.eye_height()),
            self.player.position[2],
        ];
        let direction = view_vector(self.player.yaw, self.player.pitch);
        raycast_pick_block_in(
            world,
            eye,
            direction,
            self.player.attributes.block_interaction_range,
            &mut self.raycast_scratch.borrow_mut(),
        )
    }

    fn interact(&mut self, packets: Vec<InteractionPacket>, out: &mut Vec<Outgoing>) {
        out.extend(packets.into_iter().map(Outgoing::Interact));
    }

    /// A click of the attack key. `targets` are the entities the crosshair may pick.
    pub fn press_attack(
        &mut self,
        world: &impl CollisionWorld,
        targets: impl IntoIterator<Item = PickTarget>,
        out: &mut Vec<Outgoing>,
    ) {
        // Attack clicks are swallowed while an item is in use, like vanilla.
        if self.dead || self.item_user.is_using() {
            return;
        }
        // A spectator attacks an entity (the server then puts the camera in it) without a
        // swing, and nothing else: no dig, no swing at a block or at air (measured).
        if self.game_mode == GAME_MODE_SPECTATOR {
            if self.positioned {
                let hit = self.crosshair_hit(world);
                if let Some(entity) = self.crosshair_entity(hit.as_ref(), targets) {
                    out.push(Outgoing::Interact(InteractionPacket::Attack(Interact {
                        target: entity.id,
                        kind: InteractKind::Attack,
                        sneaking: self.player.crouching,
                    })));
                }
            }
            return;
        }
        self.attack_held = true;
        if !self.positioned {
            return;
        }
        let hit = self.crosshair_hit(world);
        let entity = self.crosshair_entity(hit.as_ref(), targets);
        let speed = if entity.is_some() {
            0.0
        } else {
            self.dig_speed(world, hit.as_ref())
        };
        let strength = self.interactor.attack_strength(0.5);
        self.suppress_dig_continue = entity.is_none()
            && hit.is_some()
            && if self.player.abilities.instabuild {
                self.creative_can_break(world)
            } else {
                speed >= 1.0
            };
        self.interactor.press_attack(
            entity,
            hit.as_ref(),
            self.player.crouching,
            self.player.abilities.instabuild,
            speed,
            &mut self.interaction_scratch,
        );
        if entity.is_some()
            && attack_knocks_back(
                self.player.attributes.attack_knockback,
                self.player.sprinting,
                strength,
            )
        {
            self.player.slow_after_hit();
        }
        let at = out.len();
        out.extend(self.interaction_scratch.drain(..).map(Outgoing::Interact));
        // A block dig starts before the new slot is told, an attack on an entity after.
        if entity.is_some() {
            self.send_selected_before(at, out);
        } else if let Some(packet) = self.owed_slot() {
            out.insert(at, Outgoing::Interact(InteractionPacket::HeldSlot(packet)));
        }
    }

    /// The attack charge the attack indicator shows.
    pub fn attack_strength(&self) -> f32 {
        self.interactor.attack_strength(0.0)
    }

    /// The fully charged indicator: the charge is full, it takes more than 5 ticks, and the
    /// crosshair is on an entity that `is_living` accepts.
    pub fn attack_ready<T, I>(
        &self,
        world: &impl CollisionWorld,
        targets: T,
        is_living: impl Fn(i32) -> bool,
    ) -> bool
    where
        T: FnOnce() -> I,
        I: IntoIterator<Item = PickTarget>,
    {
        if !self.positioned
            || self.attack_strength() < 1.0
            || self.interactor.attack_period() <= ATTACK_READY_MIN_PERIOD
        {
            return false;
        }
        let hit = self.crosshair_hit(world);
        self.crosshair_entity(hit.as_ref(), targets())
            .is_some_and(|entity| is_living(entity.id))
    }

    fn eye_array(&self) -> [f64; 3] {
        [
            self.player.position[0],
            self.player.position[1] + f64::from(self.player.eye_height()),
            self.player.position[2],
        ]
    }

    /// Whether there is a crosshair to draw. A spectator only has one over something whose
    /// screen it can open.
    pub fn crosshair_shown(
        &self,
        world: &mako_world_v774::World,
        registry: &mako_world_v774::BlockRegistry,
        collider: &impl CollisionWorld,
    ) -> bool {
        if self.game_mode != GAME_MODE_SPECTATOR {
            return true;
        }
        let block = self.crosshair_hit(collider);
        let targets = pick_targets(world, self.scale_attribute_id());
        match self.crosshair_entity(block.as_ref(), targets) {
            Some(entity) => world
                .entities
                .get(entity.id)
                .and_then(|entity| world.registries.entity_type_name(entity.kind))
                .is_some_and(spectator_opens_entity),
            None => block
                .and_then(|hit| world.block(hit.pos[0], hit.pos[1], hit.pos[2]))
                .is_some_and(|state| {
                    registry.block_name(state).is_some_and(|name| {
                        spectator_opens_block(name, registry.property(state, "has_book"))
                    })
                }),
        }
    }

    /// The entity under the crosshair: nearer than the block under it and within the
    /// entity interaction range. The own player is never a target.
    fn crosshair_entity(
        &self,
        block: Option<&BlockHit>,
        targets: impl IntoIterator<Item = PickTarget>,
    ) -> Option<EntityHit> {
        let eye = self.eye_array();
        let block_distance = block.map(|hit| {
            let dx = hit.hit[0] - eye[0];
            let dy = hit.hit[1] - eye[1];
            let dz = hit.hit[2] - eye[2];
            (dx * dx + dy * dy + dz * dz).sqrt()
        });
        let own = self.entity_id;
        pick_entity(
            eye,
            view_vector(self.player.yaw, self.player.pitch),
            self.player.attributes.entity_interaction_range,
            block_distance,
            targets.into_iter().filter(|target| target.id != own),
        )
    }

    /// Network id of the `minecraft:scale` attribute in the built-in attribute table.
    /// Vanilla does not send that registry during configuration, so the report id is
    /// the connection-independent network id.
    pub fn scale_attribute_id(&self) -> Option<i32> {
        self.dig_data.scale_attribute
    }

    pub fn set_uuid(&mut self, uuid: u128) {
        self.uuid = uuid;
    }

    pub fn release_attack(&mut self, out: &mut Vec<Outgoing>) {
        if self.dead {
            return;
        }
        self.attack_held = false;
        self.suppress_dig_continue = false;
        let packets = self.interactor.release_attack();
        self.interact(packets, out);
    }

    /// A press of the use key. The click is handled now; holding the key
    /// retries every 4 ticks and releasing it ends a use ([`Self::release_use`]).
    pub fn press_use(&mut self, world: &impl CollisionWorld, out: &mut Vec<Outgoing>) {
        if self.dead {
            return;
        }
        self.use_down = true;
        if self.positioned && self.item_user.click() == UseKey::Use {
            let at = out.len();
            self.use_item(world, out);
            if out.len() > at {
                self.send_selected_before(at, out);
            }
        }
    }

    pub fn release_use(&mut self) {
        self.use_down = false;
    }

    /// What right-clicking `hit` does for one hand, before that hand's item use.
    ///
    /// The placement traces pin the client-side outcomes this models: action blocks and
    /// successful placements consume the click and swing; failed placement consumes it
    /// silently; other blocks fall through to Use Item or the next hand.
    fn hit_use_result(
        &self,
        world: &impl CollisionWorld,
        hit: &BlockHit,
        slot: &Slot,
        bypass_actions: bool,
    ) -> HitUseResult {
        let Some(view) = world.dig_world() else {
            return HitUseResult::Pass;
        };
        let [x, y, z] = hit.pos;
        let block_state = view.world.block(x, y, z);
        let Some(state) = block_state else {
            return HitUseResult::Pass;
        };
        let item_name = if slot.is_empty() {
            None
        } else {
            let Some(name) = self
                .dig_data
                .item_name(slot.item_id, &view.world.registries)
            else {
                return HitUseResult::Pass;
            };
            Some(name)
        };
        // A block that takes a stick reacts to whatever is held; sneaking skips that, and the
        // item then does what it would do on plain stone.
        let reacts = click(view.registry, state, Some("stick")).is_some()
            && faces_front(view.registry, state, hit.face);
        let clicked = if bypass_actions && reacts {
            view.registry
                .default_state("minecraft:stone")
                .and_then(|stone| click(view.registry, stone, item_name))
        } else if reacts || !front_only(view.registry, state) {
            click(view.registry, state, item_name)
        } else {
            None
        };
        let takes = match clicked {
            Some(Click::Swing) => Some(HitUseResult::Swing),
            // The arm swings when the server says so (`apply_event`).
            Some(Click::ServerSwing) => Some(HitUseResult::Fail),
            Some(Click::Consume) => Some(HitUseResult::Consume),
            None => None,
        };
        let block_item = !slot.is_empty()
            && self
                .dig_data
                .is_block_item(slot.item_id, &view.world.registries);
        // Food that is also a block (carrots) is eaten only where it cannot be planted.
        if let Some(takes) = takes
            && !(block_item && !reacts && takes == HitUseResult::Consume)
        {
            return takes;
        }
        let Some(item_name) = item_name.filter(|_| block_item) else {
            return HitUseResult::Pass;
        };
        let Some(placed) = view.registry.default_state(placed_block_name(item_name)) else {
            return HitUseResult::Pass;
        };
        if self.placement_succeeds(&view, hit, placed) {
            HitUseResult::Swing
        } else {
            takes.unwrap_or(HitUseResult::Fail)
        }
    }

    /// Works out the state a block gets from this click with the server's own
    /// rules (`mako_integrated_server::v774::resolve_placement`) and keeps the cells the real
    /// client shows at once. The real client's world holds, on the tick of the click, the placed
    /// block with the state its own placement code chose: for a rail the default shape (the
    /// server turns it a tick later) and for a bed only the foot (the head follows with the
    /// server's update); a door shows both halves.
    fn plan_placement(
        &self,
        view: &WorldCollider<'_>,
        hit: &BlockHit,
        state: mako_world_v774::BlockState,
        target: [i32; 3],
    ) {
        let mut plan = self.placed_plan.borrow_mut();
        plan.clear();
        let Some(name) = view.registry.short_name(state) else {
            return;
        };
        if name == "redstone_wire" {
            plan_wire(view, target, &mut plan);
            return;
        }
        let click = mako_integrated_server::v774::PlacementClick {
            clicked: BlockPos {
                x: hit.pos[0],
                y: hit.pos[1],
                z: hit.pos[2],
            },
            target: BlockPos {
                x: target[0],
                y: target[1],
                z: target[2],
            },
            face: hit.face.id(),
            cursor: [
                hit.hit[0] - f64::from(hit.pos[0]),
                hit.hit[1] - f64::from(hit.pos[1]),
                hit.hit[2] - f64::from(hit.pos[2]),
            ],
            yaw: self.player.yaw,
        };
        let is_rail = matches!(
            name,
            "rail" | "powered_rail" | "detector_rail" | "activator_rail"
        );
        // A rail shows the way the player faces on that tick; joining the rails around it is
        // the server's work (the next update turns it).
        let placement = if is_rail {
            mako_integrated_server::v774::resolve_placement(
                view.registry,
                &mut EmptyPlacementWorld,
                state,
                click,
            )
        } else {
            mako_integrated_server::v774::resolve_placement(
                view.registry,
                &mut ClientPlacementWorld(view.world),
                state,
                click,
            )
        };
        let Some(placement) = placement else {
            return;
        };
        for (at, cell) in placement.cells {
            let at = [at.x, at.y, at.z];
            // A bed's head follows with the server's update; stairs that change shape next to a
            // new one change at once.
            if at != target && (name.ends_with("_bed") || is_rail) {
                continue;
            }
            plan.push((cell, at));
        }
    }

    /// Whether the client predicts that placing `state` against `hit` succeeds. This is
    /// intentionally limited to facts the client itself can know: a replaceable target
    /// cell and the inside-player collision check. Directional block properties are
    /// chosen by the server and are not inferred here.
    fn placement_succeeds(
        &self,
        view: &WorldCollider<'_>,
        hit: &BlockHit,
        state: mako_world_v774::BlockState,
    ) -> bool {
        let (dx, dy, dz) = hit.face.offset();
        let clicked = view.world.block(hit.pos[0], hit.pos[1], hit.pos[2]);
        let snow_target = snow_layer_target_override(view.registry, hit.face, clicked, state);
        let use_clicked = snow_target.unwrap_or_else(|| {
            clicked.is_some_and(|current| view.registry.is_replaceable(current))
        });
        let (x, y, z) = if use_clicked {
            (hit.pos[0], hit.pos[1], hit.pos[2])
        } else {
            (hit.pos[0] + dx, hit.pos[1] + dy, hit.pos[2] + dz)
        };
        // Missing/out-of-height cells are not evidence of air, so they fail closed here.
        // The oracle-pinned snow-stacking target is already occupied by the layer it
        // increments (`stack_snow_layer_two` and `stack_snow_layer_seven`); that does
        // not make layers two through eight replaceable for other items. A same-type
        // slab target is also occupied when the click fills its missing half
        // (`audit_slab_separated_merge`).
        let target_state = view.world.block(x, y, z);
        let slab_merge = slab_merge_target(view.registry, hit.face, state, target_state);
        let replaceable = snow_target == Some(true)
            || slab_merge
            || target_state.is_some_and(|current| view.registry.is_replaceable(current));
        if !replaceable
            || !placement_supported(
                view.registry,
                |x, y, z| view.world.block(x, y, z),
                state,
                x,
                y,
                z,
            )
        {
            return false;
        }
        let physics = classify_block(view.registry, state);
        let mut boxes = self.raycast_scratch.borrow_mut();
        boxes.clear();
        push_block_boxes(physics, x, y, z, &mut boxes);
        let player = self.player.aabb();
        // `place_inside_remote_player` sends Use Item On without a swing when another
        // player's box overlaps the full-block target cell.
        let fits = boxes.is_empty()
            || (!boxes.iter().any(|block| player.intersects(block))
                && !boxes.iter().any(|block| {
                    pick_targets(view.world, self.scale_attribute_id()).any(|target| {
                        target.id != self.entity_id && target.bounds.intersects(block)
                    })
                }));
        if fits {
            self.placed.set(Some((state, [x, y, z])));
            self.plan_placement(view, hit, state, [x, y, z]);
        }
        fits
    }

    /// What waxing, unwaxing, scraping or stripping the block under the crosshair looks and
    /// sounds like: the server tells everyone but the player who did it (Minecraft Wiki,
    /// Honeycomb and Axe).
    fn tool_use_on(
        &self,
        world: &impl CollisionWorld,
        hit: &BlockHit,
        offhand: bool,
        bypass_actions: bool,
    ) -> Option<ToolUse> {
        let view = world.dig_world()?;
        let [x, y, z] = hit.pos;
        let state = view.world.block(x, y, z)?;
        // A door or chest that opens at any click took this one.
        if !bypass_actions && click(view.registry, state, Some("stick")).is_some() {
            return None;
        }
        let stack = if offhand { &self.offhand } else { &self.held };
        let item = self
            .dig_data
            .item_name(stack.item_id, &view.world.registries)?;
        tool_use(item, view.registry.short_name(state)?).map(|(event, sound)| ToolUse {
            event,
            sound,
            at: hit.pos,
        })
    }

    pub fn take_tool_use(&mut self) -> Option<ToolUse> {
        self.tool_use.take()
    }

    /// One use attempt. Each hand first sends Use Item On for a block under the
    /// crosshair, including an empty hand (`empty_plain`). A block action or placement
    /// consumes the click; otherwise a non-empty hand sends Use Item, and only then may
    /// the next hand try. A miss skips empty hands entirely (`miss_empty` /
    /// `offhand_miss_stone`).
    fn use_item(&mut self, world: &impl CollisionWorld, out: &mut Vec<Outgoing>) {
        self.hand_motion.allow_shrink();
        let hit = self.crosshair_hit(world);
        let (yaw, pitch) = (self.player.yaw, self.player.pitch);
        if let Some(target) = self.entity_to_use(world, hit.as_ref()) {
            self.use_on_entity(world, target, out);
            return;
        }
        // A spectator's click on a block is one Use Item On, and one on air is nothing
        // (measured).
        if self.game_mode == GAME_MODE_SPECTATOR {
            if let Some(hit) = &hit {
                out.push(Outgoing::Interact(
                    self.interactor.use_item_on_in(MAIN_HAND, hit),
                ));
            }
            return;
        }
        let context = UseContext {
            food_level: self.player.food_level,
            instabuild: self.player.abilities.instabuild || self.player.abilities.invulnerable,
            has_ammo: self.has_arrows(world),
            wet: self.is_wet(),
        };
        // Sneaking bypasses a block action only while either hand holds an item:
        // `sneak_door_empty` still opens the door, while `sneak_door_offhand_stone`
        // passes the empty main hand and places the offhand stone instead.
        let bypass_actions =
            self.player.crouching && (!self.held.is_empty() || !self.offhand.is_empty());
        for (hand, offhand) in [(MAIN_HAND, false), (OFF_HAND, true)] {
            let (stack, held) = if offhand {
                (&self.offhand, self.offhand_use)
            } else {
                (&self.held, self.held_use)
            };
            if let Some(hit) = &hit {
                let packet = self.interactor.use_item_on_in(hand, hit);
                let sequence = match &packet {
                    InteractionPacket::UseItemOn(packet) => packet.sequence,
                    _ => 0,
                };
                out.push(Outgoing::Interact(packet));
                match self.hit_use_result(world, hit, stack, bypass_actions) {
                    HitUseResult::Pass => {}
                    HitUseResult::Swing => {
                        out.push(Outgoing::Interact(self.interactor.swing_in(hand)));
                        if let Some(used) = self.tool_use_on(world, hit, offhand, bypass_actions) {
                            self.tool_use = Some(used);
                        }
                        if let Some((state, at)) = self.placed.take() {
                            self.hand_motion.used(offhand);
                            // The real client puts the block in its world right away, so
                            // a sneaking bridger stands on it the same tick. Only plain full
                            // cubes are predicted: a block whose shape depends on the placement
                            // (stairs, slabs, fences, doors, logs) waits for the server's state,
                            // since a wrong guess would change collision for a tick. The
                            // server's block update, which it also sends to reject a
                            // placement, replaces the predicted state in the world.
                            let plain = world.dig_world().is_some_and(|view| {
                                view.registry
                                    .state(state)
                                    .is_some_and(|info| info.properties.is_empty())
                                    && classify_block(view.registry, state).kind
                                        == mako_physics_v774::BlockKind::Solid
                            });
                            let plan = std::mem::take(&mut *self.placed_plan.borrow_mut());
                            if plain {
                                self.predicted_placements.push((state, at, sequence));
                                if let Ok(mut cells) = self.predicted_cells.lock() {
                                    cells.push(at);
                                }
                            } else {
                                for (cell, at) in plan {
                                    self.predicted_placements.push((cell, at, sequence));
                                    if let Ok(mut cells) = self.predicted_cells.lock() {
                                        cells.push(at);
                                    }
                                }
                            }
                            self.motion_sounds.push(MotionSound {
                                kind: MotionKind::Place { state },
                                at: at.map(|v| f64::from(v) + 0.5),
                                probe: at.map(|v| f64::from(v) + 0.5),
                                tick: self.tick_count,
                            });
                        }
                        return;
                    }
                    HitUseResult::Fail => return,
                    HitUseResult::Consume => {
                        if held.action.starts(context) && !self.cooling_down(stack, world) {
                            self.start_use(offhand);
                        }
                        return;
                    }
                }
            }
            if stack.is_empty() {
                continue;
            }
            out.push(Outgoing::Interact(
                self.interactor.use_item_in(hand, yaw, pitch),
            ));
            if world.dig_world().is_some_and(|view| {
                self.dig_data
                    .item_name(stack.item_id, &view.world.registries)
                    .is_some_and(v774_item_use::is_thrown)
            }) {
                self.hand_motion.used(offhand);
            }
            // The real client swings in the same tick right after Use Item when a throw
            // succeeds (`1.21.11-projectiles` traces: `use`, `swing` for a snowball, egg, ender
            // pearl, splash and lingering potion and bottle o' enchanting; a bow or trident
            // sends no swing).
            if world.dig_world().is_some_and(|view| {
                self.dig_data
                    .item_name(stack.item_id, &view.world.registries)
                    .is_some_and(v774_item_use::swings_when_thrown)
            }) {
                out.push(Outgoing::Interact(self.interactor.swing_in(hand)));
            }
            // A full bucket pours at the block under the crosshair: swing and done.
            if hit.is_some()
                && world.dig_world().is_some_and(|view| {
                    self.dig_data
                        .item_name(stack.item_id, &view.world.registries)
                        .is_some_and(v774_item_use::pours_fluid)
                })
            {
                out.push(Outgoing::Interact(self.interactor.swing_in(hand)));
                self.hand_motion.used(offhand);
                return;
            }
            if held.action == UseAction::Rocket && self.player.fall_flying {
                self.hand_motion.used(offhand);
                out.push(Outgoing::Interact(self.interactor.swing_in(hand)));
            }
            if held.action.starts(context) && !self.cooling_down(stack, world) {
                self.start_use(offhand);
                return;
            }
        }
    }

    /// The entity under the crosshair for a right click: its id and hit point relative to
    /// the entity position the server sends (feet for ordinary entities, the box center for
    /// item frames).
    fn entity_to_use(
        &self,
        world: &impl CollisionWorld,
        block: Option<&BlockHit>,
    ) -> Option<(i32, [f32; 3])> {
        let view = world.dig_world()?;
        let hit =
            self.crosshair_entity(block, pick_targets(view.world, self.scale_attribute_id()))?;
        let entity = view.world.entities.get(hit.id)?;
        let [x, y, z] = entity.position;
        let eye = self.eye_array();
        let length = match block {
            Some(block) => {
                let d = [
                    block.hit[0] - eye[0],
                    block.hit[1] - eye[1],
                    block.hit[2] - eye[2],
                ];
                (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
            }
            None => self
                .player
                .attributes
                .block_interaction_range
                .max(self.player.attributes.entity_interaction_range),
        };
        let look = view_vector(self.player.yaw, self.player.pitch);
        let point = entity_hit_point(eye, look, length, &hit.bounds);
        let location = [
            (point[0] - x) as f32,
            (point[1] - y) as f32,
            (point[2] - z) as f32,
        ];
        Some((hit.id, location))
    }

    /// Vanilla `startUseItem` on an entity: each hand in turn interacts with it, then uses
    /// its item, until one of them is consumed or starts a use.
    fn use_on_entity(
        &mut self,
        world: &impl CollisionWorld,
        (target, location): (i32, [f32; 3]),
        out: &mut Vec<Outgoing>,
    ) {
        let (yaw, pitch) = (self.player.yaw, self.player.pitch);
        let context = UseContext {
            food_level: self.player.food_level,
            instabuild: self.player.abilities.instabuild || self.player.abilities.invulnerable,
            has_ammo: self.has_arrows(world),
            wet: self.is_wet(),
        };
        let viewer = Viewer {
            entity_id: self.entity_id,
            uuid: self.uuid,
            sneaking: self.player.crouching,
            creative: self.player.abilities.instabuild,
            spectator: self.game_mode == GAME_MODE_SPECTATOR,
        };
        let target_state = world.dig_world().and_then(|view| {
            let entity = view.world.entities.get(target)?;
            let name = view.world.registries.entity_type_name(entity.kind)?;
            let max_health = self
                .dig_data
                .max_health_attribute
                .and_then(|id| entity.attributes.get(&id))
                .map(|attribute| attribute.value() as f32);
            Some((
                name,
                EntityUseState::from_entity(name, entity, max_health, viewer),
            ))
        });
        for (hand, offhand) in [(MAIN_HAND, false), (OFF_HAND, true)] {
            let (stack_empty, starts) = if offhand {
                (
                    self.offhand.is_empty(),
                    self.offhand_use.action.starts(context)
                        && !self.cooling_down(&self.offhand, world),
                )
            } else {
                (
                    self.held.is_empty(),
                    self.held_use.action.starts(context) && !self.cooling_down(&self.held, world),
                )
            };
            let held_slot = if offhand { &self.offhand } else { &self.held };
            let held_name = (!stack_empty)
                .then(|| {
                    world
                        .dig_world()
                        .and_then(|view| view.world.registries.item_name(held_slot.item_id))
                })
                .flatten();
            let item = held_item_key(held_name, held_slot, offhand);
            let kind = target_state
                .as_ref()
                .map(|(name, state)| EntityUse::of_state(name, state, item))
                .unwrap_or(EntityUse::Pass);
            let (packets, consumed) =
                self.interactor
                    .use_on_entity(hand, target, location, self.player.crouching, kind);
            self.interact(packets, out);
            if consumed {
                return;
            }
            if stack_empty || viewer.spectator {
                continue;
            }
            out.push(Outgoing::Interact(
                self.interactor.use_item_in(hand, yaw, pitch),
            ));
            if starts {
                self.start_use(offhand);
                return;
            }
        }
    }

    fn start_use(&mut self, offhand: bool) {
        self.hand_motion.used(offhand);
        self.using_offhand = offhand;
        let held = self.active_use();
        self.item_user
            .start_blocking(held.effects, held.block_delay);
        self.player.use_effects = held.effects;
    }

    fn has_arrows(&self, world: &impl CollisionWorld) -> bool {
        let Some(view) = world.dig_world() else {
            return false;
        };
        view.world.inventory.player_slots.iter().any(|slot| {
            !slot.is_empty()
                && self
                    .dig_data
                    .item_name(slot.item_id, &view.world.registries)
                    .is_some_and(v774_item_use::is_arrow)
        })
    }

    pub fn select_slot(&mut self, slot: i16) {
        // A spectator's number keys and wheel do not move the hotbar selection.
        if self.dead || self.game_mode() == GAME_MODE_SPECTATOR {
            return;
        }
        let _ = self.interactor.select_slot(slot);
    }

    /// The wheel's change of slot. The wheel turns between ticks, so the next tick already tells
    /// the server (`1.21.11-wheel`), one tick before a number key pressed then would be told.
    pub fn scroll_slot(&mut self, slot: i16) {
        self.select_slot(slot);
        self.due_slot = self.selected_slot();
    }

    /// The held-slot packet a change between ticks still owes, to go before an action.
    pub fn owed_slot(&mut self) -> Option<SetHeldSlot> {
        let slot = self.due_slot;
        (std::mem::replace(&mut self.sent_slot, slot) != slot).then_some(SetHeldSlot { slot })
    }

    /// For replays that start with a slot the server already knows.
    pub fn settle_slot(&mut self, slot: i16) {
        self.select_slot(slot);
        self.due_slot = self.selected_slot();
        self.sent_slot = self.due_slot;
    }

    /// Puts the held-slot packet at `at` in `out` when the server does not know the selection:
    /// the real client tells it before it uses an item or touches an entity.
    fn send_selected_before(&mut self, at: usize, out: &mut Vec<Outgoing>) {
        let slot = self.selected_slot();
        self.due_slot = slot;
        if std::mem::replace(&mut self.sent_slot, slot) != slot {
            let packet = InteractionPacket::HeldSlot(SetHeldSlot { slot });
            out.insert(at, Outgoing::Interact(packet));
        }
    }

    pub fn advance(
        &mut self,
        dt: f32,
        input: Input,
        world: &impl CollisionWorld,
        out: &mut Vec<Outgoing>,
    ) {
        if !self.positioned {
            return;
        }
        self.eyes_in_water = self.eye_in_water(world);
        // While dead the keyboard belongs to the death screen: movement input
        // reads as zero and the body stays where it died. The physics tick
        // and its packets keep their usual cadence; the server ignores them.
        let input = if self.dead || self.loading {
            Input::default()
        } else {
            input
        };
        let ticks = self.clock.advance(dt);
        let boxes = std::mem::take(&mut self.vehicle_boxes);
        // Blocks placed by a use before the move are in the player's world for that move, as in
        // the real client; the owner of the world commits them after this call.
        let cells = std::sync::Arc::clone(&self.predicted_cells);
        for _ in 0..ticks {
            let [px, _, pz] = self.player.position;
            let here = world.is_loaded((px.floor() as i32) >> 4, (pz.floor() as i32) >> 4);
            self.chunk_ack = match (self.chunk_ack, here) {
                (_, false) => ChunkAck::Unloaded,
                (ChunkAck::Unloaded, true) => ChunkAck::WaitingForPing(0),
                // A server without an anticheat sends no ping: stop waiting anyway.
                (ChunkAck::WaitingForPing(n), true) if n + 1 >= CHUNK_PING_WAIT_TICKS => {
                    ChunkAck::Idle
                }
                (ChunkAck::WaitingForPing(n), true) => ChunkAck::WaitingForPing(n + 1),
                (state, true) => state,
            };
            let shown = PredictedCells {
                world,
                cells: &cells,
                hold_chunk: matches!(self.chunk_ack, ChunkAck::WaitingForPing(_)),
            };
            let moving = WithEntityBoxes {
                world: &shown,
                boxes: &boxes,
            };
            self.tick(input, &shown, &moving, out);
        }
        self.vehicle_boxes = boxes;
        self.predict_breaks(world, out);
    }

    /// The real client breaks a block in its own world the moment it sends the packet that
    /// breaks it (Stop Destroy Block, or Start Destroy Block for a creative or instant break)
    /// and keeps that guess until the server acknowledges the sequence number; a refusal
    /// puts the server's block back. The blocks that broke with the packets in `out` join the
    /// predictions the owner of the world commits.
    fn predict_breaks(&mut self, world: &impl CollisionWorld, out: &[Outgoing]) {
        if !out.iter().any(|packet| {
            matches!(packet, Outgoing::Interact(InteractionPacket::Action(action))
                if action.status == 0 || action.status == 2)
        }) {
            return;
        }
        let digging = self.dig_progress().is_some();
        for (at, sequence) in v774_particles::broken_blocks_sequenced(out, digging) {
            let replacement = world
                .dig_world()
                .and_then(|view| {
                    let state = view.world.block(at[0], at[1], at[2])?;
                    let info = view.registry.state(state)?;
                    // A waterlogged block leaves its water behind.
                    info.properties
                        .iter()
                        .any(|(name, value)| {
                            name.as_ref() == "waterlogged" && value.as_ref() == "true"
                        })
                        .then(|| view.registry.default_state("water"))
                        .flatten()
                })
                .unwrap_or(mako_world_v774::AIR);
            self.predicted_placements.push((replacement, at, sequence));
        }
    }

    fn tick(
        &mut self,
        input: Input,
        world: &impl CollisionWorld,
        moving: &impl CollisionWorld,
        out: &mut Vec<Outgoing>,
    ) {
        self.tick_fov();
        self.tick_distortion(world);
        self.dead_ticks = if self.dead {
            self.dead_ticks.saturating_add(1)
        } else {
            0
        };
        if self.dead_ticks > BODY_TICKS {
            // The real client stops moving a dead player once its body is taken away: no more
            // position packets until the respawn (`1.21.11-death-screen` traces).
            out.push(Outgoing::TickEnd(ClientTickEnd));
            return;
        }
        if self.loading {
            // The real client does not move the player while the screen is up: its motion and
            // ground flag stay as the Respawn left them (`1.21.11-dimension` traces, motion 0.0
            // and off the ground until the tick the screen closes).
            out.push(Outgoing::TickEnd(ClientTickEnd));
            return;
        }
        self.play_tick(input, world, moving, out);
    }

    fn play_tick(
        &mut self,
        input: Input,
        world: &impl CollisionWorld,
        moving: &impl CollisionWorld,
        out: &mut Vec<Outgoing>,
    ) {
        self.sleep_tick();
        // A change made by a key or by the server goes out here, at the start of the tick
        // (`1.21.11-held-key`, `1.21.11-held-slot`).
        if std::mem::replace(&mut self.sent_slot, self.due_slot) != self.due_slot {
            let slot = self.due_slot;
            out.push(Outgoing::Interact(InteractionPacket::HeldSlot(
                SetHeldSlot { slot },
            )));
        }
        self.due_slot = self.selected_slot();
        // The use key before the player moves, like vanilla `handleKeybinds`.
        let held_ticks = self.item_user.use_ticks();
        let action = self.active_use().action;
        match self.item_user.key(self.use_down && !self.dead, false) {
            UseKey::Nothing => {}
            UseKey::Use => {
                let at = out.len();
                self.use_item(world, out);
                if out.len() > at {
                    self.send_selected_before(at, out);
                }
            }
            UseKey::Release(packet) => {
                out.push(Outgoing::Interact(InteractionPacket::Action(packet)));
                let wet = UseContext {
                    wet: self.is_wet(),
                    ..UseContext::default()
                };
                if let Some(level) = action.riptide_launch(held_ticks, wet) {
                    self.player.start_riptide(level, moving);
                }
            }
        }
        if self.item_user.is_using() {
            self.hand_motion.allow_shrink();
            let held = self.active_use();
            if matches!(held.action, UseAction::Consume { .. })
                && v774_motion_sounds::consume_due(held.consume_ticks, held_ticks)
            {
                if !held.drink {
                    let eye = self.eye();
                    let slot = if self.using_offhand {
                        &self.offhand
                    } else {
                        &self.held
                    };
                    self.eat_crumbs.push(EatCrumbs {
                        eye: [eye.x, eye.y, eye.z],
                        yaw: self.player.yaw,
                        pitch: self.player.pitch,
                        // The tick the meal ends throws 16 pieces, every other bite 5.
                        count: if held_ticks >= held.consume_ticks {
                            16
                        } else {
                            5
                        },
                        item_id: slot.item_id,
                    });
                }
                self.motion_sounds.push(MotionSound {
                    kind: MotionKind::Consume { drink: held.drink },
                    at: self.player.position,
                    probe: self.player.position,
                    tick: self.tick_count,
                });
            }
        }
        let input = Input {
            using_item: self.item_user.is_using(),
            ..input
        };
        self.expire_effects();
        self.previous = self.player.position;
        // Digging uses the pre-movement position and on-ground state, and its packets go
        // before input and movement packets (1.21.11 `airborne_hand_stone` oracle trace).
        if self.attack_held {
            if self.suppress_dig_continue {
                // A click that breaks its target does not continue through the now-broken
                // block on the same tick (`creative_stone_chain` and
                // `held_instant_slime_chain` oracle traces).
                self.suppress_dig_continue = false;
            } else {
                let hit = self.crosshair_hit(world);
                let speed = self.dig_speed(world, hit.as_ref());
                self.interactor.continue_attack(
                    hit.as_ref(),
                    self.player.abilities.instabuild,
                    speed,
                    &mut self.interaction_scratch,
                );
                out.extend(self.interaction_scratch.drain(..).map(Outgoing::Interact));
            }
        }
        // The bob reads the motion, the ground flag and the pose the tick started with, not the
        // ones it ends with (`view_bob_1211`: the real client's amount lags the walk by one tick).
        self.player.start_motion = self.player.velocity;
        let (start_ground, start_swimming) = (self.player.on_ground, self.player.swimming);
        if self.riding.is_some() {
            self.ride_tick(input, world, moving, out);
        } else {
            self.hands_busy = false;
            for waiting in &mut self.waiting {
                waiting.tick(world);
            }
            self.walk_tick(input, world, moving, out);
        }
        let [x, _, z] = self.player.position;
        let [from_x, _, from_z] = self.previous;
        let [start_vx, _, start_vz] = self.player.start_motion;
        self.view_bob.tick(BobTick {
            moved: (x - from_x).hypot(z - from_z),
            speed: start_vx.hypot(start_vz),
            on_ground: start_ground,
            swimming: start_swimming,
            dead: self.dead,
            riding: self.riding.is_some(),
        });
    }

    /// A tick on a vehicle. A steered boat moves first and sends its paddles; the rider sends
    /// its keys and look and turns with the boat; then the boat's new place goes out. No
    /// sprint commands go out while riding a passive seat; a steered boat reports a sprint change right after its place.
    fn ride_tick(
        &mut self,
        input: Input,
        world: &impl CollisionWorld,
        moving: &impl CollisionWorld,
        out: &mut Vec<Outgoing>,
    ) {
        let Some(riding) = &mut self.riding else {
            return;
        };
        self.hands_busy = false;
        if std::mem::take(&mut riding.answer_teleport) {
            let answer = match &riding.kind {
                RideKind::Boat(boat) => Some(boat.move_packet()),
                RideKind::Mount(ride) => Some(ride.mount.move_packet()),
                RideKind::Passive(_) => None,
            };
            out.extend(answer.map(Outgoing::MoveVehicle));
        }
        let (tick, vehicle_move) = match &mut riding.kind {
            RideKind::Boat(boat) => {
                self.hands_busy = input.forward || input.backward || input.left || input.right;
                out.push(Outgoing::SteerBoat(boat.tick(moving)));
                let seat = boat.rider_position();
                let tick = self
                    .player
                    .ride(input, seat, boat.keeps_rider_dry(), moving);
                self.player.yaw = turn_with_boat(self.player.yaw, boat);
                boat.set_keys(input);
                (tick, Some(boat.move_packet()))
            }
            RideKind::Mount(ride) => {
                ride.mount.tick(moving, self.player.yaw, self.player.pitch);
                let power = ride.charge.tick(input.jump, ride.mount.can_jump());
                let seat = ride.rider_position();
                let tick = self.player.ride(input, seat, false, moving);
                // A charged jump is let go: the percentage goes to the server before the
                // keys. A camel that is still resting from its dash sends nothing.
                if let Some(power) = power
                    && ride.mount.kind.jumps()
                {
                    let sends = if ride.mount.can_jump() {
                        ride.mount.rider_jumped(power);
                        true
                    } else {
                        ride.mount.kind == MountKind::Horse
                    };
                    if sends {
                        out.push(Outgoing::PlayerCommand(PlayerCommand {
                            entity_id: self.entity_id,
                            action: mako_physics_v774::mount::COMMAND_START_RIDING_JUMP,
                            jump_boost: power,
                        }));
                    }
                }
                let packet = ride.mount.move_packet();
                ride.mount.set_keys(rider_keys(input));
                ride.sprint = ride.mount.kind == MountKind::Camel
                    && input.forward
                    && !input.backward
                    && (ride.sprint || input.sprint);
                ride.mount.sprinting = ride.sprint;
                self.player.sprinting = ride.sprint;
                (tick, Some(packet))
            }
            RideKind::Passive(ride) => {
                let seat = ride.tick();
                let tick = self.player.ride(input, seat, false, moving);
                if let Some(yaw) = ride.boat_yaw() {
                    self.player.yaw = clamp_to_boat(self.player.yaw, yaw);
                }
                (tick, None)
            }
        };
        self.after_move(world);
        if let Some(packet) = tick.input_packet {
            out.push(Outgoing::Input(packet));
        }
        out.push(Outgoing::Move(MovePacket::Rot(tick.look)));
        if let Some(packet) = vehicle_move {
            out.push(Outgoing::MoveVehicle(packet));
            self.send_sprint_change(out);
        }
        out.push(Outgoing::TickEnd(tick.client_tick_end));
    }

    fn after_move(&mut self, world: &impl CollisionWorld) {
        self.item_user.tick();
        self.cooldowns.tick();
        self.interactor.tick_attack();
        self.track_held_item(world);
        self.interactor
            .set_attack_speed(self.player.attributes.attack_speed);
        self.hand_motion.tick(HandTick {
            yaw: self.player.yaw,
            pitch: self.player.pitch,
            main: &self.held,
            off: &self.offhand,
            attack_speed: self.player.attributes.attack_speed as f32,
            hands_busy: self.hands_busy,
            attacks: self.interactor.attacks(),
            selected: self.selected_slot(),
        });
    }

    fn walk_tick(
        &mut self,
        input: Input,
        world: &impl CollisionWorld,
        moving: &impl CollisionWorld,
        out: &mut Vec<Outgoing>,
    ) {
        // In bed the physics go on, without the keys.
        let input = if self.bed.is_some() {
            Input::default()
        } else {
            input
        };
        self.player.spectator = self.game_mode == GAME_MODE_SPECTATOR;
        let tick = self
            .player
            .tick_pushed(input, moving, &self.pushers, &self.spin_targets);
        self.report_flight(out);
        self.track_motion_sounds(world, tick.fall_damage);
        for _ in 0..self.rockets {
            self.player.apply_rocket_boost();
        }
        self.after_move(world);
        // Vanilla sends the glide start from inside the update, before the input packet.
        if tick.start_gliding {
            out.push(Outgoing::PlayerCommand(PlayerCommand {
                entity_id: self.entity_id,
                action: COMMAND_START_FALL_FLYING,
                jump_boost: 0,
            }));
        }
        if let Some(packet) = tick.input_packet {
            out.push(Outgoing::Input(packet));
        }
        // Vanilla reports a sprint change with a Player Command right before
        // the movement packet of the same tick.
        self.send_sprint_change(out);
        if let Some(packet) = tick.move_packet {
            out.push(Outgoing::Move(packet));
        }
        out.push(Outgoing::TickEnd(tick.client_tick_end));
    }

    fn track_motion_sounds(&mut self, world: &impl CollisionWorld, fall_damage: f32) {
        self.tick_count += 1;
        let player = &self.player;
        let position = player.position;
        let [x, y, z] = [position[0], position[1], position[2]];
        let (bx, bz) = (x.floor() as i32, z.floor() as i32);
        let support_air =
            world.block_physics(bx, (y - 1e-5).floor() as i32, bz).kind == BlockKind::Air;
        let motion = Motion {
            moved: [0, 1, 2].map(|axis| position[axis] - self.previous[axis]),
            velocity: player.move_velocity,
            on_ground: player.on_ground,
            climbing: player.on_climbable,
            sneaking: player.crouching,
            swimming: player.swimming,
            in_water: player.in_water,
            flying: player.abilities.flying,
            spectator: self.game_mode == GAME_MODE_SPECTATOR,
            may_fly: player.abilities.may_fly,
            support_air,
            on_rails: world.dig_world().is_some_and(|view| {
                view.world
                    .block(bx, y.floor() as i32, bz)
                    .and_then(|state| view.registry.short_name(state))
                    .is_some_and(|name| name.ends_with("rail"))
            }),
            fall_damage,
        };
        self.steps.tick(&motion, &mut self.motion_scratch);
        let probe = if self.motion_scratch.is_empty() {
            position
        } else {
            v774_motion_sounds::feet_probe(world, position, self.previous)
        };
        for kind in self.motion_scratch.drain(..) {
            self.motion_sounds.push(MotionSound {
                kind,
                at: position,
                probe,
                tick: self.tick_count,
            });
        }
    }

    /// The movement sounds the ticks since the last call made.
    /// Puts the blocks placed since the last call into `world` now, as the real client does
    /// while it waits for the server, and returns the cells that changed.
    pub fn commit_predicted_placements(&mut self, world: &mut World) -> Vec<[i32; 3]> {
        if let Ok(mut cells) = self.predicted_cells.lock() {
            cells.clear();
        }
        let mut changed = Vec::new();
        for (state, at, sequence) in self.predicted_placements.drain(..) {
            self.block_predictions.predict(world, at, state, sequence);
            changed.push(at);
        }
        changed
    }

    /// Drops the placements waiting to be shown and returns how many there were, for replays
    /// that keep their own world.
    pub fn take_predicted_placement_count(&mut self) -> usize {
        let count = self.predicted_placements.len();
        self.predicted_placements.clear();
        if let Ok(mut cells) = self.predicted_cells.lock() {
            cells.clear();
        }
        count
    }

    /// Whether a server block update is held back because that cell has a prediction waiting
    /// for its acknowledgement; the update is applied when the acknowledgement arrives.
    pub fn hold_block_update(&mut self, at: [i32; 3], state: mako_world_v774::BlockState) -> bool {
        self.block_predictions.hold(at, state)
    }

    /// The server acknowledged block changes up to `sequence`: predicted cells take the
    /// server's last known state. Returns the cells that changed.
    pub fn acknowledge_block_changes(&mut self, world: &mut World, sequence: i32) -> Vec<[i32; 3]> {
        self.block_predictions.acknowledge(world, sequence)
    }

    pub fn drain_eat_crumbs(&mut self) -> std::vec::Drain<'_, EatCrumbs> {
        self.eat_crumbs.drain(..)
    }

    pub fn drain_motion_sounds(&mut self) -> std::vec::Drain<'_, MotionSound> {
        self.motion_sounds.drain(..)
    }

    fn send_sprint_change(&mut self, out: &mut Vec<Outgoing>) {
        if let Some(start) =
            mako_physics_v774::sprint_change(&mut self.sent_sprinting, self.player.sprinting)
        {
            out.push(Outgoing::PlayerCommand(PlayerCommand {
                entity_id: self.entity_id,
                action: if start {
                    COMMAND_START_SPRINTING
                } else {
                    COMMAND_STOP_SPRINTING
                },
                jump_boost: 0,
            }));
        }
    }

    /// In water or in the rain, which a Riptide trident needs.
    fn is_wet(&self) -> bool {
        self.player.in_water || self.in_rain
    }

    /// Whether rain falls on the player now, worked out by the game from the weather, the
    /// biome and the sky above.
    pub fn set_in_rain(&mut self, raining: bool) {
        self.in_rain = raining;
    }

    /// The held trident has Riptide, so the game needs to check for rain.
    pub fn holds_riptide(&self) -> bool {
        matches!(self.held_use.action, UseAction::Trident { riptide, .. } if riptide > 0)
    }

    /// The server hears about a flight the double jump toggled or the landing ended (the
    /// recorded 1.21.11 client clears the flag on the tick of the landing).
    fn report_flight(&mut self, out: &mut Vec<Outgoing>) {
        let player = &self.player;
        if player.flight_toggled {
            let flying = player.abilities.flying || player.flight_landed;
            out.push(Outgoing::Abilities(PlayerAbilities {
                flags: if flying { ABILITY_FLYING } else { 0 },
            }));
        }
        if player.flight_landed {
            out.push(Outgoing::Abilities(PlayerAbilities { flags: 0 }));
        }
    }
}

/// The flying speed after `notches` of the wheel: 0.005 a notch, from 0 to 0.2 (measured).
pub fn scrolled_flying_speed(speed: f32, notches: i32) -> f32 {
    (speed + notches as f32 * 0.005).clamp(0.0, 0.2)
}

/// Blocks with a screen of their own, as the real client's spectator crosshair shows them.
fn spectator_opens_block(name: &str, has_book: Option<&str>) -> bool {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    (name == "lectern" && has_book == Some("true"))
        || name.ends_with("shulker_box")
        || name.ends_with("copper_chest")
        || name.ends_with("anvil")
        || matches!(
            name,
            "chest"
                | "trapped_chest"
                | "barrel"
                | "furnace"
                | "blast_furnace"
                | "smoker"
                | "dispenser"
                | "dropper"
                | "hopper"
                | "brewing_stand"
                | "beacon"
                | "crafter"
                | "crafting_table"
                | "stonecutter"
                | "loom"
                | "grindstone"
                | "cartography_table"
                | "smithing_table"
                | "enchanting_table"
        )
}

/// Entities that are containers.
fn spectator_opens_entity(name: &str) -> bool {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    matches!(name, "chest_minecart" | "hopper_minecart")
        || name.ends_with("_chest_boat")
        || name.ends_with("_chest_raft")
}

/// Entities the crosshair may target, with metadata/attribute-adjusted boxes. The iterator
/// is lazy: no entity is inspected unless a click or the charged-attack indicator consumes it.
pub fn pick_targets(
    world: &mako_world_v774::World,
    scale_attribute: Option<i32>,
) -> impl Iterator<Item = PickTarget> + '_ {
    world.entities.iter().filter_map(move |entity| {
        let name = world.registries.entity_type_name(entity.kind)?;
        PickTarget::from_entity(name, entity, scale_attribute)
    })
}

/// `world` with plain full cubes at `cells`: placements the player made that the owner of the
/// world has not committed yet.
struct PredictedCells<'a, W> {
    world: &'a W,
    cells: &'a std::sync::Mutex<Vec<[i32; 3]>>,
    /// The chunk under the player arrived but the server's next ping is still unanswered.
    hold_chunk: bool,
}

/// Most ticks the player waits for that ping.
const CHUNK_PING_WAIT_TICKS: u8 = 2;

/// Where the player stands in loading the chunk under it. An anticheat counts the chunk as
/// loaded only once the client has answered the ping that follows it, so the player waits for
/// the first ping after the chunk shows up instead of falling into it a tick earlier.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ChunkAck {
    Idle,
    Unloaded,
    /// Ticks already spent waiting.
    WaitingForPing(u8),
}

impl<W> PredictedCells<'_, W> {
    fn has_cell(&self, x: i32, y: i32, z: i32) -> bool {
        self.cells
            .lock()
            .is_ok_and(|cells| cells.contains(&[x, y, z]))
    }
}

impl<W: CollisionWorld> CollisionWorld for PredictedCells<'_, W> {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> mako_physics_v774::BlockPhysics {
        if self.has_cell(x, y, z) {
            mako_physics_v774::BlockPhysics::SOLID
        } else {
            self.world.block_physics(x, y, z)
        }
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        if self.has_cell(x, y, z) {
            push_block_boxes(mako_physics_v774::BlockPhysics::SOLID, x, y, z, out);
        } else {
            self.world.block_boxes(x, y, z, out);
        }
    }

    fn pick_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        if self.has_cell(x, y, z) {
            push_block_boxes(mako_physics_v774::BlockPhysics::SOLID, x, y, z, out);
        } else {
            self.world.pick_boxes(x, y, z, out);
        }
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        !self.hold_chunk && self.world.is_loaded(chunk_x, chunk_z)
    }

    fn fluid_state(&self, x: i32, y: i32, z: i32) -> mako_physics_v774::collision::FluidState {
        if self.has_cell(x, y, z) {
            mako_physics_v774::collision::FluidState::NONE
        } else {
            self.world.fluid_state(x, y, z)
        }
    }

    fn lava_state(&self, x: i32, y: i32, z: i32) -> mako_physics_v774::collision::FluidState {
        if self.has_cell(x, y, z) {
            mako_physics_v774::collision::FluidState::NONE
        } else {
            self.world.lava_state(x, y, z)
        }
    }

    fn dig_world(&self) -> Option<WorldCollider<'_>> {
        self.world.dig_world()
    }
}

/// Blocks the client placed and shows before the server answers. Each stays until the
/// server acknowledges its sequence number; block updates for the cell that arrive meanwhile
/// are remembered and applied then, so a rejection with or without a block update leaves the
/// server's last known state.
#[derive(Debug, Default)]
struct BlockPredictions {
    pending: Vec<PendingBlock>,
}

#[derive(Debug)]
struct PendingBlock {
    at: [i32; 3],
    sequence: i32,
    /// What the cell held before the prediction.
    before: mako_world_v774::BlockState,
    /// The server's last state for the cell since the prediction, if it sent one.
    server: Option<mako_world_v774::BlockState>,
}

impl BlockPredictions {
    fn predict(
        &mut self,
        world: &mut World,
        at: [i32; 3],
        state: mako_world_v774::BlockState,
        sequence: i32,
    ) {
        let before = world
            .block(at[0], at[1], at[2])
            .unwrap_or(mako_world_v774::AIR);
        self.pending.push(PendingBlock {
            at,
            sequence,
            before,
            server: None,
        });
        world.set_block(at[0], at[1], at[2], state);
    }

    fn hold(&mut self, at: [i32; 3], state: mako_world_v774::BlockState) -> bool {
        let mut held = false;
        for entry in self.pending.iter_mut().filter(|entry| entry.at == at) {
            entry.server = Some(state);
            held = true;
        }
        held
    }

    fn acknowledge(&mut self, world: &mut World, sequence: i32) -> Vec<[i32; 3]> {
        let mut changed = Vec::new();
        let mut index = 0;
        while index < self.pending.len() {
            if self.pending[index].sequence > sequence {
                index += 1;
                continue;
            }
            let entry = self.pending.remove(index);
            // A later prediction for the same cell is still waiting and keeps the cell.
            if self.pending.iter().any(|other| other.at == entry.at) {
                if let Some(other) = self.pending.iter_mut().find(|other| other.at == entry.at) {
                    other.before = entry.server.unwrap_or(other.before);
                }
                continue;
            }
            let state = entry.server.unwrap_or(entry.before);
            world.set_block(entry.at[0], entry.at[1], entry.at[2], state);
            changed.push(entry.at);
        }
        changed
    }
}

/// The world the client has drawn, seen by the placement rules.
struct ClientPlacementWorld<'a>(&'a World);

impl mako_integrated_server::v774::PlacementWorld for ClientPlacementWorld<'_> {
    fn block(&mut self, x: i32, y: i32, z: i32) -> Option<mako_world_v774::BlockState> {
        self.0.block(x, y, z)
    }
}

/// A world of air, for the rules that only look at the click.
struct EmptyPlacementWorld;

impl mako_integrated_server::v774::PlacementWorld for EmptyPlacementWorld {
    fn block(&mut self, _x: i32, _y: i32, _z: i32) -> Option<mako_world_v774::BlockState> {
        Some(mako_world_v774::AIR)
    }
}

/// Shelves and the chiseled bookshelf react on their front face only, a bell on its sides.
fn front_only(
    registry: &mako_world_v774::BlockRegistry,
    state: mako_world_v774::BlockState,
) -> bool {
    registry
        .short_name(state)
        .is_some_and(|name| name.ends_with("_shelf") || name == "chiseled_bookshelf")
}

fn faces_front(
    registry: &mako_world_v774::BlockRegistry,
    state: mako_world_v774::BlockState,
    face: Dir,
) -> bool {
    if registry.short_name(state) == Some("bell") {
        return !matches!(face, Dir::Up | Dir::Down);
    }
    if !front_only(registry, state) {
        return true;
    }
    let face = match face {
        Dir::North => "north",
        Dir::South => "south",
        Dir::West => "west",
        Dir::East => "east",
        Dir::Up => "up",
        Dir::Down => "down",
    };
    registry.property(state, "facing") == Some(face)
}

#[cfg(test)]
mod tests {
    use mako_physics_v774::dig::DESTROY_DELAY_TICKS;
    use mako_physics_v774::{Aabb, BlockPhysics, Direction};
    use mako_protocol::v774::play::BlockPos;

    fn team(name: &str, rule: i32) -> Team {
        Team {
            name: name.to_string(),
            display_name: mako_protocol::v774::nbt::Nbt::String(String::new()),
            flags: 0,
            name_tag_visibility: 0,
            collision_rule: rule,
            color: 0,
            prefix: mako_protocol::v774::nbt::Nbt::String(String::new()),
            suffix: mako_protocol::v774::nbt::Nbt::String(String::new()),
            members: Vec::new(),
        }
    }

    #[test]
    fn honeycomb_and_axe_clicks_name_what_they_did() {
        assert_eq!(
            tool_use("minecraft:honeycomb", "copper_block"),
            Some((Some(3003), "item.honeycomb.wax_on"))
        );
        assert_eq!(
            tool_use("minecraft:iron_axe", "waxed_oxidized_copper"),
            Some((Some(3004), "item.axe.wax_off"))
        );
        assert_eq!(
            tool_use("minecraft:iron_axe", "oxidized_copper"),
            Some((Some(3005), "item.axe.scrape"))
        );
        assert_eq!(
            tool_use("minecraft:iron_axe", "oak_log"),
            Some((None, "item.axe.strip"))
        );
        assert_eq!(tool_use("minecraft:iron_pickaxe", "oxidized_copper"), None);
    }

    #[test]
    fn the_sleepers_darkness_grows_for_100_ticks_and_fades_in_10() {
        let mut player = LocalPlayer::new();
        player.bed = Some([0, 4, 1]);
        for _ in 0..10 {
            player.sleep_tick();
        }
        assert_eq!(player.sleep_darkness(), 22);
        for _ in 0..200 {
            player.sleep_tick();
        }
        assert_eq!(player.sleep_darkness(), 220);
        player.bed = None;
        player.sleep_tick();
        assert_eq!(player.sleep_darkness(), 198);
        for _ in 0..9 {
            player.sleep_tick();
        }
        assert_eq!(player.sleep_darkness(), 0);
    }

    #[test]
    fn a_spectator_crosshair_needs_something_to_open() {
        // What the real 1.21.11 client showed and hid (scenarios `1.21.11-shots-spectator`);
        // the stonecutter there was below the view ray.
        let opens = |block: &str| spectator_opens_block(&format!("minecraft:{block}"), None);
        for block in [
            "anvil",
            "barrel",
            "beacon",
            "blast_furnace",
            "brewing_stand",
            "cartography_table",
            "chest",
            "crafter",
            "crafting_table",
            "dispenser",
            "dropper",
            "enchanting_table",
            "furnace",
            "grindstone",
            "hopper",
            "loom",
            "shulker_box",
            "smithing_table",
            "smoker",
            "trapped_chest",
        ] {
            assert!(opens(block), "{block}");
        }
        for block in [
            "stone",
            "jukebox",
            "note_block",
            "ender_chest",
            "lectern",
            "oak_sign",
            "spawner",
            "bell",
            "cauldron",
            "composter",
            "chiseled_bookshelf",
            "decorated_pot",
        ] {
            assert!(!opens(block), "{block}");
        }
        assert!(spectator_opens_block("minecraft:lectern", Some("true")));
        for entity in ["chest_minecart", "hopper_minecart", "oak_chest_boat"] {
            assert!(
                spectator_opens_entity(&format!("minecraft:{entity}")),
                "{entity}"
            );
        }
        for entity in [
            "cow",
            "villager",
            "armor_stand",
            "end_crystal",
            "oak_boat",
            "minecart",
            "tnt_minecart",
        ] {
            assert!(
                !spectator_opens_entity(&format!("minecraft:{entity}")),
                "{entity}"
            );
        }
    }

    #[test]
    fn team_collision_rules_decide_who_pushes() {
        let always = team("a", 0);
        let never = team("n", COLLISION_NEVER);
        let others = team("o", PUSH_OTHER_TEAMS);
        let own = team("w", PUSH_OWN_TEAM);
        assert!(teams_collide(None, None));
        assert!(teams_collide(Some(&always), None));
        assert!(!teams_collide(Some(&never), None));
        assert!(!teams_collide(None, Some(&never)));
        assert!(!teams_collide(Some(&others), Some(&others)));
        assert!(teams_collide(Some(&others), Some(&always)));
        assert!(teams_collide(Some(&own), Some(&own)));
        assert!(!teams_collide(Some(&own), None));
        assert!(!teams_collide(Some(&always), Some(&own)));
    }

    use super::*;

    struct Flat {
        top: i32,
        loaded: bool,
    }

    impl CollisionWorld for Flat {
        fn block_physics(&self, _x: i32, y: i32, _z: i32) -> BlockPhysics {
            if y < self.top {
                BlockPhysics::SOLID
            } else {
                BlockPhysics::AIR
            }
        }

        fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
            if y < self.top {
                let (x, y, z) = (f64::from(x), f64::from(y), f64::from(z));
                out.push(Aabb::new(x, y, z, x + 1.0, y + 1.0, z + 1.0));
            }
        }

        fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
            self.loaded
        }
    }

    fn world() -> Flat {
        Flat {
            top: 64,
            loaded: true,
        }
    }

    fn sync(position: [f64; 3]) -> SyncPosition {
        SyncPosition {
            teleport_id: 7,
            position,
            motion: [0.0; 3],
            yaw: 90.0,
            pitch: 10.0,
            relative: 0,
        }
    }

    fn joined() -> (LocalPlayer, Vec<Outgoing>) {
        let mut local = LocalPlayer::new();
        local.join(5, 0, false);
        let mut out = Vec::new();
        local.apply_position(&sync([0.5, 64.0, 0.5]), &mut out);
        (local, out)
    }

    fn move_packets(out: &[Outgoing]) -> usize {
        out.iter()
            .filter(|packet| matches!(packet, Outgoing::Move(_)))
            .count()
    }

    #[test]
    fn calls_of_one_tick_run_exactly_one_tick_each_even_after_a_teleport() {
        let (mut local, mut out) = joined();
        let flat = world();
        for round in 0..3 {
            let before = local.ticks_and_clock().0;
            for _ in 0..1000 {
                local.advance(0.05, Input::default(), &flat, &mut out);
            }
            assert_eq!(local.ticks_and_clock().0 - before, 1000, "round {round}");
            out.clear();
            // A teleport in between does not leave the clock off by a hair.
            local.apply_position(&sync([0.5, 64.0, 0.5]), &mut out);
        }
        // Shorter and longer frames add up as well: 3 x 16.667 ms is one tick.
        let before = local.ticks_and_clock().0;
        for _ in 0..3000 {
            local.advance(0.016_667, Input::default(), &flat, &mut out);
        }
        let ran = local.ticks_and_clock().0 - before;
        assert!((ran as i64 - 1000).abs() <= 1, "ran {ran}");
    }

    #[test]
    fn a_ping_after_a_teleport_is_answered_after_the_echo() {
        let (mut local, mut out) = joined();
        local.apply_event(&PlayEvent::Ping(31), &mut out);
        assert!(matches!(out[0], Outgoing::ConfirmTeleport(_)));
        assert!(matches!(out[1], Outgoing::Move(MovePacket::PosRot(_))));
        assert_eq!(out[2], Outgoing::Pong(Pong { id: 31 }));
    }

    #[test]
    fn teleport_answers_with_a_confirmation_and_a_position_packet() {
        let (local, out) = joined();
        assert!(local.is_positioned());
        assert_eq!(
            out,
            [
                Outgoing::ConfirmTeleport(ConfirmTeleport { teleport_id: 7 }),
                Outgoing::Move(MovePacket::PosRot(MovePlayerPosRot {
                    x: 0.5,
                    y: 64.0,
                    z: 0.5,
                    yaw: 90.0,
                    pitch: 10.0,
                    flags: 0,
                }))
            ]
        );
    }

    #[test]
    fn a_steered_boat_sends_paddles_look_and_its_place_in_vanilla_order() {
        let (mut local, _) = joined();
        local.update_mount(Some(Mount {
            id: 9,
            name: "minecraft:oak_boat",
            position: [0.5, 64.0, 0.5],
            yaw: 0.0,
            steers: true,
            drive: None,
            velocity: [0.0; 3],
            motions: 0,
            pitch: 0.0,
            head_yaw: 0.0,
            pose: None,
            standing: false,
            places: 0,
            teleports: 0,
            seatings: 0,
            index: 0,
            count: 1,
        }));
        assert!(local.is_riding());
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        let mut out = Vec::new();
        local.advance(TICK_SECONDS, forward, &world(), &mut out);
        let kinds: Vec<&str> = out
            .iter()
            .map(|packet| match packet {
                Outgoing::SteerBoat(_) => "paddle",
                Outgoing::Input(_) => "input",
                Outgoing::Move(MovePacket::Rot(_)) => "look",
                Outgoing::MoveVehicle(_) => "steer",
                Outgoing::TickEnd(_) => "end",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["paddle", "input", "look", "steer", "end"]);
        // The paddles use last tick's keys; the rider sits 0.4125 below the boat's feet.
        assert!(matches!(
            out[0],
            Outgoing::SteerBoat(SteerBoat {
                left_paddle: false,
                right_paddle: false
            })
        ));
        let (id, boat, _) = local.controlled_vehicle().expect("steered boat");
        assert_eq!(id, 9);
        assert!((local.position()[1] - (boat[1] - 0.4125)).abs() < 1e-9);
        local.update_mount(None);
        assert!(!local.is_riding());
    }

    fn boat_mount(steers: bool) -> Mount<'static> {
        Mount {
            id: 9,
            name: "minecraft:oak_boat",
            position: [0.5, 64.0, 0.5],
            yaw: 0.0,
            steers,
            drive: None,
            velocity: [0.0; 3],
            motions: 0,
            pitch: 0.0,
            head_yaw: 0.0,
            pose: None,
            standing: false,
            places: 0,
            teleports: 0,
            seatings: 0,
            index: 0,
            count: 1,
        }
    }

    #[test]
    fn a_second_passenger_rides_without_steering() {
        let (mut local, _) = joined();
        local.update_mount(Some(boat_mount(false)));
        assert!(local.is_riding());
        assert!(local.controlled_vehicle().is_none());
        let mut out = Vec::new();
        local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
        assert!(
            out.iter()
                .all(|p| !matches!(p, Outgoing::SteerBoat(_) | Outgoing::MoveVehicle(_)))
        );
        local.update_mount(Some(boat_mount(true)));
        assert!(local.controlled_vehicle().is_some());
        local.update_mount(Some(boat_mount(false)));
        assert!(local.controlled_vehicle().is_none());
    }

    #[test]
    fn a_server_vehicle_move_is_echoed_when_it_changes_the_place() {
        let (mut local, _) = joined();
        local.update_mount(Some(boat_mount(true)));
        let mut out = Vec::new();
        let same = VehicleMove {
            position: [0.5, 64.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
        };
        local.vehicle_moved(&same, &mut out);
        assert_eq!(out.len(), 1);
        out.clear();
        let moved = VehicleMove {
            position: [3.5, 64.0, 0.5],
            ..same
        };
        local.vehicle_moved(&moved, &mut out);
        assert_eq!(out.len(), 1);
        assert!(matches!(
            &out[0],
            Outgoing::MoveVehicle(packet) if packet.position == [3.5, 64.0, 0.5]
        ));
    }

    fn horse_mount(steers: bool) -> Mount<'static> {
        let (up, forward) = MountKind::Horse.seat("minecraft:horse");
        Mount {
            id: 9,
            name: "minecraft:horse",
            position: [0.5, 64.0, 0.5],
            yaw: 0.0,
            steers,
            drive: Some(Drive {
                kind: MountKind::Horse,
                stats: MountStats {
                    speed: 0.225,
                    jump_strength: 0.7,
                    step_height: 1.0,
                },
                size: (1.3964844, 1.6),
                seat: (up, forward),
                velocity: [0.0; 3],
                on_ground: true,
                boost: None,
                cold: None,
                pose: None,
                standing: false,
            }),
            velocity: [0.0; 3],
            motions: 0,
            pitch: 0.0,
            head_yaw: 0.0,
            pose: None,
            standing: false,
            places: 0,
            teleports: 0,
            seatings: 0,
            index: 0,
            count: 1,
        }
    }

    fn kinds(out: &[Outgoing]) -> Vec<&'static str> {
        out.iter()
            .map(|packet| match packet {
                Outgoing::PlayerCommand(_) => "command",
                Outgoing::Input(_) => "input",
                Outgoing::Move(MovePacket::Rot(_)) => "look",
                Outgoing::MoveVehicle(_) => "steer",
                Outgoing::TickEnd(_) => "end",
                _ => "other",
            })
            .collect()
    }

    #[test]
    fn a_saddled_horse_follows_the_keys_and_reports_its_place() {
        let (mut local, _) = joined();
        local.update_mount(Some(horse_mount(true)));
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        let mut out = Vec::new();
        local.advance(TICK_SECONDS, forward, &world(), &mut out);
        assert_eq!(kinds(&out), ["input", "look", "steer", "end"]);
        // The horse reads the keys of the tick before, so it starts one tick later.
        for _ in 0..10 {
            out.clear();
            local.advance(TICK_SECONDS, forward, &world(), &mut out);
        }
        let (id, horse, _) = local.controlled_vehicle().expect("steered horse");
        assert_eq!(id, 9);
        assert!(
            (horse[0] - 0.5).hypot(horse[2] - 0.5) > 0.5,
            "walked: {horse:?}"
        );
        // A server that sees the horse elsewhere puts it back and gets the place echoed.
        out.clear();
        local.vehicle_moved(
            &VehicleMove {
                position: [3.5, 64.0, 0.5],
                yaw: 0.0,
                pitch: 0.0,
            },
            &mut out,
        );
        assert_eq!(kinds(&out), ["steer"]);
        assert_eq!(local.controlled_vehicle().map(|v| v.1[0]), Some(3.5));
    }

    #[test]
    fn a_strider_mounted_while_cold_moves_at_cold_speed_from_its_first_tick() {
        let strider = |cold: bool| {
            let (up, forward) = MountKind::Strider.seat("minecraft:strider");
            Mount {
                id: 12,
                name: "minecraft:strider",
                position: [0.5, 64.0, 0.5],
                yaw: 0.0,
                steers: true,
                drive: Some(Drive {
                    kind: MountKind::Strider,
                    stats: MountStats {
                        speed: 0.175,
                        jump_strength: 0.0,
                        step_height: 1.0,
                    },
                    size: (0.9, 1.7),
                    seat: (up, forward),
                    velocity: [0.0; 3],
                    on_ground: true,
                    boost: Some(0),
                    cold: Some(cold),
                    pose: None,
                    standing: false,
                }),
                velocity: [0.0; 3],
                motions: 0,
                pitch: 0.0,
                head_yaw: 0.0,
                pose: None,
                standing: false,
                places: 0,
                teleports: 0,
                seatings: 0,
                index: 0,
                count: 1,
            }
        };
        let (mut cold_local, _) = joined();
        let (mut warm_local, _) = joined();
        cold_local.update_mount(Some(strider(true)));
        warm_local.update_mount(Some(strider(false)));
        let moved = |local: &LocalPlayer| {
            let pos = local.controlled_vehicle().expect("strider").1;
            (pos[0] - 0.5).hypot(pos[2] - 0.5)
        };
        let mut prev_cold = moved(&cold_local);
        let mut last_cold_step = 0.0;
        let mut out = Vec::new();
        for _ in 0..10 {
            out.clear();
            cold_local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
            let now = moved(&cold_local);
            last_cold_step = now - prev_cold;
            prev_cold = now;
            out.clear();
            warm_local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
        }
        let cold_dist = moved(&cold_local);
        let warm_dist = moved(&warm_local);
        assert!(cold_dist.is_finite() && warm_dist.is_finite());
        assert!(
            cold_dist > 0.0 && warm_dist > cold_dist,
            "cold={cold_dist} warm={warm_dist}"
        );
        // Once the server reports the strider is warm, following it switches off cold speed.
        cold_local.update_mount(Some(strider(false)));
        let RideKind::Mount(ride) = &cold_local.riding.as_ref().expect("riding").kind else {
            panic!("expected mount ride");
        };
        assert_eq!(ride.last_cold, Some(false));
        let before = moved(&cold_local);
        out.clear();
        cold_local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
        let warm_step = moved(&cold_local) - before;
        assert!(
            warm_step.is_finite() && warm_step > last_cold_step,
            "cold_step={last_cold_step} warm_step={warm_step}"
        );
    }

    #[test]
    fn a_grounded_camels_dash_starts_the_fifty_four_tick_rest() {
        let (mut local, _) = joined();
        let mut camel = horse_mount(true);
        camel.name = "minecraft:camel";
        if let Some(drive) = &mut camel.drive {
            drive.kind = MountKind::Camel;
            drive.seat = MountKind::Camel.seat("minecraft:camel");
        }
        local.update_mount(Some(camel));
        let mut out = Vec::new();
        let held = Input {
            jump: true,
            ..Input::default()
        };
        for _ in 0..10 {
            local.advance(TICK_SECONDS, held, &world(), &mut out);
        }
        assert_eq!(local.jump_bar().map(|(_, rest)| rest), Some(false));
        // Let go: the charge goes out, the camel dashes on its next tick and rests.
        for _ in 0..3 {
            local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
        }
        assert_eq!(local.jump_bar().map(|(_, rest)| rest), Some(true));
        for _ in 0..60 {
            local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
        }
        assert_eq!(local.jump_bar().map(|(_, rest)| rest), Some(false));
    }

    #[test]
    fn letting_go_of_the_jump_key_sends_the_charge_before_the_keys() {
        let (mut local, _) = joined();
        local.update_mount(Some(horse_mount(true)));
        let mut out = Vec::new();
        let held = Input {
            jump: true,
            ..Input::default()
        };
        for _ in 0..3 {
            local.advance(TICK_SECONDS, held, &world(), &mut out);
        }
        assert!(local.jump_bar().is_some_and(|(bar, _)| bar > 0.0));
        out.clear();
        local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
        let kinds = kinds(&out);
        assert_eq!(kinds[0], "command");
        assert!(matches!(
            &out[0],
            Outgoing::PlayerCommand(PlayerCommand {
                entity_id: 5,
                action: 3,
                jump_boost: 20,
            })
        ));
    }

    #[test]
    fn an_unsteered_or_unsaddled_horse_stays_with_the_server() {
        let (mut local, _) = joined();
        local.update_mount(Some(horse_mount(false)));
        assert!(local.controlled_vehicle().is_none());
        let mut unsaddled = horse_mount(true);
        unsaddled.drive = None;
        local.update_mount(Some(unsaddled));
        assert!(local.controlled_vehicle().is_none());
        assert!(local.jump_bar().is_none());
        local.update_mount(Some(horse_mount(true)));
        assert!(local.controlled_vehicle().is_some());
    }

    #[test]
    fn boarding_while_sprinting_sends_stop_after_the_vehicle_move() {
        let (mut local, _) = joined();
        local.sent_sprinting = true;
        local.update_mount(Some(boat_mount(true)));
        let mut out = Vec::new();
        local.advance(TICK_SECONDS, Input::default(), &world(), &mut out);
        let steer = out
            .iter()
            .position(|p| matches!(p, Outgoing::MoveVehicle(_)))
            .expect("vehicle move");
        assert!(matches!(
            &out[steer + 1],
            Outgoing::PlayerCommand(PlayerCommand {
                action: COMMAND_STOP_SPRINTING,
                ..
            })
        ));
        assert!(!local.sent_sprinting);
    }

    #[test]
    fn boats_are_not_block_hits_for_digging() {
        let (mut local, _) = joined();
        local.player.pitch = 0.0;
        local.player.yaw = 0.0;
        local
            .vehicle_boxes
            .push(Aabb::new(0.0, 64.0, 2.0, 1.0, 67.0, 3.0));
        local.attack_held = true;
        let mut out = Vec::new();
        local.advance(
            TICK_SECONDS,
            Input::default(),
            &Flat {
                top: 60,
                loaded: true,
            },
            &mut out,
        );
        assert!(out.iter().all(|p| !matches!(p, Outgoing::Interact(_))));
        let boxed = WithEntityBoxes {
            world: &Flat {
                top: 60,
                loaded: true,
            },
            boxes: &local.vehicle_boxes,
        };
        assert!(local.crosshair_hit(&boxed).is_none());
    }

    #[test]
    fn nothing_ticks_before_the_first_position() {
        let mut local = LocalPlayer::new();
        let mut out = Vec::new();
        local.advance(1.0, Input::default(), &world(), &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn one_tick_end_per_fixed_step() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        local.advance(0.04, Input::default(), &world(), &mut out);
        assert!(out.is_empty());
        local.advance(0.04, Input::default(), &world(), &mut out);
        let ends = out
            .iter()
            .filter(|packet| matches!(packet, Outgoing::TickEnd(_)))
            .count();
        assert_eq!(ends, 1);
        local.advance(0.1, Input::default(), &world(), &mut out);
        let ends = out
            .iter()
            .filter(|packet| matches!(packet, Outgoing::TickEnd(_)))
            .count();
        assert_eq!(ends, 3);
    }

    fn tick_ends(out: &[Outgoing]) -> usize {
        out.iter()
            .filter(|packet| matches!(packet, Outgoing::TickEnd(_)))
            .count()
    }

    #[test]
    fn slow_frames_run_the_ticks_they_took() {
        for (dt, ticks) in [(0.2, 4), (0.5, 10), (3.0, 10)] {
            let (mut local, _) = joined();
            let mut out = Vec::new();
            local.advance(dt, Input::default(), &world(), &mut out);
            assert_eq!(tick_ends(&out), ticks, "{dt} s");
        }
    }

    #[test]
    fn the_fraction_of_a_tick_carries_over() {
        let mut clock = TickClock::default();
        assert_eq!(clock.advance(0.12), 2);
        assert!((clock.partial() - 0.4).abs() < 1.0e-4);
        assert_eq!(clock.advance(0.03), 1);
        assert_eq!(clock.advance(3.02), MAX_TICKS_PER_FRAME);
        assert!((clock.partial() - 0.4).abs() < 1.0e-4);
        assert_eq!(clock.advance(0.03), 1);
    }

    #[test]
    fn slow_frames_keep_real_time() {
        let mut clock = TickClock::default();
        let ticks: u32 = (0..100).map(|_| clock.advance(0.137)).sum();
        assert_eq!(ticks, 274);
    }

    #[test]
    fn a_caught_up_frame_sends_what_single_tick_frames_send() {
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        let (mut one, _) = joined();
        let mut together = Vec::new();
        one.advance(0.5, forward, &world(), &mut together);
        let (mut each, _) = joined();
        let mut apart = Vec::new();
        for _ in 0..10 {
            each.advance(TICK_SECONDS, forward, &world(), &mut apart);
        }
        assert_eq!(together, apart);
        let ticks: Vec<&[Outgoing]> = together
            .split_inclusive(|packet| matches!(packet, Outgoing::TickEnd(_)))
            .collect();
        assert_eq!(ticks.len(), 10);
        for tick in ticks {
            assert!(matches!(tick.last(), Some(Outgoing::TickEnd(_))));
            let moves = tick
                .iter()
                .filter(|packet| matches!(packet, Outgoing::Move(_)))
                .count();
            assert_eq!(moves, 1);
        }
    }

    #[test]
    fn long_frames_are_capped() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        local.advance(5.0, Input::default(), &world(), &mut out);
        let ends = out
            .iter()
            .filter(|packet| matches!(packet, Outgoing::TickEnd(_)))
            .count();
        assert_eq!(ends, MAX_TICKS_PER_FRAME as usize);
    }

    #[test]
    fn input_packet_is_sent_only_when_the_keys_change() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        local.advance(0.05, forward, &world(), &mut out);
        local.advance(0.05, forward, &world(), &mut out);
        let inputs: Vec<_> = out
            .iter()
            .filter(|packet| matches!(packet, Outgoing::Input(_)))
            .collect();
        assert_eq!(inputs.len(), 1);
    }

    #[test]
    fn input_comes_before_movement_and_tick_end_comes_last() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        local.advance(0.05, forward, &world(), &mut out);
        assert!(matches!(out.first(), Some(Outgoing::Input(_))));
        assert!(matches!(out.last(), Some(Outgoing::TickEnd(_))));
        assert!(move_packets(&out) >= 1);
    }

    #[test]
    fn walking_moves_the_player_and_the_eye_follows() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        for _ in 0..10 {
            local.advance(0.05, forward, &world(), &mut out);
        }
        assert!(local.player().position[0] < 0.0);
        assert!(local.eye().y > local.player().position[1]);
    }

    #[test]
    fn unloaded_chunk_freezes_the_player() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        let frozen = Flat {
            top: 64,
            loaded: false,
        };
        local.advance(0.05, Input::default(), &frozen, &mut out);
        assert_eq!(move_packets(&out), 0);
        assert_eq!(local.player().velocity, [0.0; 3]);
    }

    #[test]
    fn a_new_chunk_holds_the_player_until_the_next_ping_is_answered() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        let unloaded = Flat {
            top: 64,
            loaded: false,
        };
        let loaded = Flat {
            top: 64,
            loaded: true,
        };
        local.advance(0.05, Input::default(), &unloaded, &mut out);
        // The chunk shows up, but its ping has not come yet: the player stays put.
        local.advance(0.05, Input::default(), &loaded, &mut out);
        assert_eq!(move_packets(&out), 0);
        assert_eq!(local.player().velocity, [0.0; 3]);
        local.apply_event(&PlayEvent::Ping(5), &mut out);
        local.advance(0.05, Input::default(), &loaded, &mut out);
        assert_ne!(local.player().velocity, [0.0; 3]);
    }

    #[test]
    fn the_wait_for_a_ping_ends_when_no_ping_ever_comes() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        let unloaded = Flat {
            top: 64,
            loaded: false,
        };
        let loaded = Flat {
            top: 64,
            loaded: true,
        };
        local.advance(0.05, Input::default(), &unloaded, &mut out);
        for _ in 0..CHUNK_PING_WAIT_TICKS {
            local.advance(0.05, Input::default(), &loaded, &mut out);
        }
        assert_eq!(local.player().velocity, [0.0; 3]);
        local.advance(0.05, Input::default(), &loaded, &mut out);
        assert_ne!(local.player().velocity, [0.0; 3]);
    }

    #[test]
    fn velocity_packet_only_applies_to_the_local_entity() {
        let (mut local, _) = joined();
        local.apply_velocity(6, [1.0, 2.0, 3.0]);
        assert_eq!(local.player().velocity, [0.0; 3]);
        local.apply_velocity(5, [1.0, 2.0, 3.0]);
        assert_eq!(local.player().velocity, [1.0, 2.0, 3.0]);
    }

    #[test]
    fn abilities_flags_are_decoded() {
        let (mut local, _) = joined();
        local.apply_abilities(
            ABILITY_MAY_FLY | ABILITY_FLYING | ABILITY_INSTABUILD,
            0.1,
            0.2,
        );
        let abilities = local.player().abilities;
        assert!(abilities.may_fly && abilities.flying && abilities.instabuild);
        assert!(!abilities.invulnerable);
        assert_eq!(abilities.flying_speed, 0.1);
        assert_eq!(abilities.walking_speed, 0.2);
        local.apply_abilities(ABILITY_FLYING, 0.05, 0.1);
        assert!(!local.player().abilities.flying);
    }

    #[test]
    fn double_tap_jump_toggles_flight_and_tells_the_server() {
        let (mut local, _) = joined();
        local.apply_abilities(ABILITY_MAY_FLY, 0.05, 0.1);
        let mut out = Vec::new();
        let jump = Input {
            jump: true,
            ..Input::default()
        };
        let idle = Input::default();
        local.advance(0.05, jump, &world(), &mut out);
        local.advance(0.05, idle, &world(), &mut out);
        out.clear();
        local.advance(0.05, jump, &world(), &mut out);
        assert!(local.player().abilities.flying);
        assert!(out.contains(&Outgoing::Abilities(PlayerAbilities {
            flags: ABILITY_FLYING
        })));
    }

    #[test]
    fn relative_rotation_adds_and_absolute_replaces() {
        let (mut local, _) = joined();
        local.apply_rotation(&PlayerRotation {
            yaw: 10.0,
            relative_yaw: true,
            pitch: -5.0,
            relative_pitch: false,
        });
        assert_eq!(local.yaw(), 100.0);
        assert_eq!(local.pitch(), -5.0);
    }

    #[test]
    fn pitch_is_clamped_when_turning() {
        let (mut local, _) = joined();
        local.turn(0.0, 10_000.0);
        assert_eq!(local.pitch(), MAX_PITCH_DEGREES);
        local.turn(0.0, -100_000.0);
        assert_eq!(local.pitch(), -MAX_PITCH_DEGREES);
    }

    #[test]
    fn the_field_of_view_follows_speed_bow_and_the_effects_option() {
        let settled = |movement: f64, walking: f32, effects: f32, flying: bool| {
            let (mut local, _) = joined();
            local.player.abilities.flying = flying;
            local.player.attributes.movement_speed = movement;
            local.player.abilities.walking_speed = walking;
            local.set_fov_effects(effects);
            for _ in 0..30 {
                local.tick_fov();
            }
            local.fov[1]
        };
        for (movement, walking, effects, flying, real) in [
            (0.14, 0.1, 1.0, false, 1.2),
            (0.04, 0.1, 1.0, false, 0.7),
            (0.2, 0.1, 1.0, false, 1.5),
            (1.0, 0.1, 1.0, false, 1.5),
            (0.0, 0.1, 1.0, false, 0.5),
            (0.1, 0.2, 1.0, false, 0.75),
            (0.1, 0.05, 1.0, false, 1.5),
            (0.1, 0.0, 1.0, false, 1.0),
            (0.14, 0.1, 0.5, false, 1.1),
            (0.14, 0.1, 0.0, false, 1.0),
            (0.1, 0.1, 1.0, true, 1.1),
            (0.14, 0.1, 1.0, true, 1.32),
        ] {
            let ours = settled(movement, walking, effects, flying);
            assert!(
                (ours - real).abs() < 1e-4,
                "{movement} {walking}: {ours} not {real}"
            );
        }
    }

    #[test]
    fn the_field_of_view_widens_tick_by_tick_like_the_real_client() {
        let (mut local, _) = joined();
        local.player.sprinting = true;
        for real in [1.075, 1.1125, 1.13125, 1.140625] {
            local.tick_fov();
            assert!((local.fov[1] - real).abs() < 1e-6, "{}", local.fov[1]);
        }
    }

    fn looking_down() -> LocalPlayer {
        let (mut local, _) = joined();
        local.apply_rotation(&PlayerRotation {
            yaw: 0.0,
            relative_yaw: false,
            pitch: 90.0,
            relative_pitch: false,
        });
        local
    }

    fn interactions(out: &[Outgoing]) -> Vec<&InteractionPacket> {
        out.iter()
            .filter_map(|packet| match packet {
                Outgoing::Interact(interaction) => Some(interaction),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_crosshair_targets_the_block_in_the_look_direction() {
        let mut unpositioned = LocalPlayer::new();
        unpositioned.join(5, 0, false);
        assert!(unpositioned.crosshair_hit(&world()).is_none());
        let local = looking_down();
        let hit = local.crosshair_hit(&world()).unwrap();
        assert_eq!(hit.pos, [0, 63, 0]);
        assert_eq!(hit.face, Direction::Up);
        assert_eq!(hit.cursor(), [0.5, 1.0, 0.5]);
    }

    #[test]
    fn creative_attacks_insta_break_in_vanilla_order() {
        let mut local = looking_down();
        local.apply_abilities(ABILITY_INSTABUILD, 0.05, 0.1);
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        let packets = interactions(&out);
        assert_eq!(packets.len(), 2);
        let InteractionPacket::Action(start) = packets[0] else {
            panic!("expected a start action");
        };
        assert_eq!(start.status, 0);
        assert_eq!(start.location, BlockPos { x: 0, y: 63, z: 0 });
        assert_eq!(start.face, 1);
        assert!(matches!(packets[1], InteractionPacket::Swing(_)));
    }

    #[test]
    fn a_creative_click_that_breaks_does_not_continue_on_the_same_tick() {
        let mut local = looking_down();
        local.apply_abilities(ABILITY_INSTABUILD, 0.05, 0.1);
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        assert_eq!(interactions(&out).len(), 2);
        out.clear();
        local.advance(0.05, Input::default(), &world(), &mut out);
        assert!(
            interactions(&out).is_empty(),
            "the broken block is not continued on the click tick"
        );
        assert_eq!(local.interactor.destroy_delay(), DESTROY_DELAY_TICKS);
    }

    #[test]
    fn survival_digs_while_held_and_cancels_on_release() {
        let mut local = looking_down();
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        let packets = interactions(&out);
        assert_eq!(packets.len(), 2);
        assert!(matches!(packets[0], InteractionPacket::Action(_)));
        assert!(matches!(packets[1], InteractionPacket::Swing(_)));
        out.clear();
        local.advance(0.05, Input::default(), &world(), &mut out);
        let packets = interactions(&out);
        assert!(matches!(packets[..], [InteractionPacket::Swing(_)]));
        out.clear();
        local.release_attack(&mut out);
        let packets = interactions(&out);
        let [InteractionPacket::Action(cancel)] = packets[..] else {
            panic!("expected exactly one cancel action");
        };
        assert_eq!(cancel.status, 1);
        assert_eq!(cancel.location, BlockPos { x: 0, y: 63, z: 0 });
    }

    fn ticks_for(per_tick: f32) -> u32 {
        let mut total = 0.0f32;
        let mut ticks = 0;
        while total < 1.0 {
            total += per_tick;
            ticks += 1;
        }
        ticks
    }

    fn settled() -> LocalPlayer {
        let mut local = looking_down();
        for _ in 0..2 {
            local.tick(Input::default(), &world(), &world(), &mut Vec::new());
        }
        assert!(local.player().on_ground);
        local
    }

    fn dig_until_stop(local: &mut LocalPlayer) -> u32 {
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        for tick in 1..1000 {
            out.clear();
            local.tick(Input::default(), &world(), &world(), &mut out);
            let stopped = interactions(&out).iter().any(
                |packet| matches!(packet, InteractionPacket::Action(action) if action.status == 2),
            );
            if stopped {
                return tick;
            }
        }
        panic!("the block never broke");
    }

    #[test]
    fn survival_digging_finishes_with_stop_and_reports_progress() {
        let mut local = settled();
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        assert_eq!(
            local.dig_progress(),
            Some((BlockPos { x: 0, y: 63, z: 0 }, 0.0))
        );
        for _ in 0..10 {
            local.tick(Input::default(), &world(), &world(), &mut out);
        }
        let (pos, progress) = local.dig_progress().unwrap();
        assert_eq!(pos, BlockPos { x: 0, y: 63, z: 0 });
        assert!((progress - 10.0 / 60.0).abs() < 1e-4, "{progress}");

        let mut local = settled();
        assert_eq!(dig_until_stop(&mut local), ticks_for(1.0 / 2.0 / 30.0));
        assert_eq!(local.dig_progress(), None);
    }

    fn dig_data() -> Arc<DigData> {
        let items = ItemRegistry::from_items_report(
            br##"{
                "minecraft:air": {},
                "minecraft:wooden_pickaxe": {"components": {"minecraft:tool": {"rules": [
                    {"blocks": "#minecraft:mineable/pickaxe", "correct_for_drops": true, "speed": 2.0}
                ]}}}
            }"##,
        )
        .unwrap();
        let mut attribute_names = vec!["minecraft:unused_attribute"; 26];
        attribute_names[0] = "minecraft:block_break_speed";
        attribute_names[1] = "minecraft:armor";
        attribute_names[2] = "minecraft:max_health";
        attribute_names[3] = "minecraft:movement_speed";
        attribute_names[4] = "minecraft:attack_speed";
        // The vanilla 1.21.11 network id measured in an Update Attributes body.
        attribute_names[25] = "minecraft:scale";
        let attributes = ReportNames::from_names(attribute_names);
        let effects = ReportNames::from_names([
            "minecraft:speed",
            "minecraft:haste",
            "minecraft:mining_fatigue",
            "minecraft:poison",
            "minecraft:wither",
            "minecraft:hunger",
            "minecraft:levitation",
        ]);
        Arc::new(DigData::new(&items, attributes, effects))
    }

    #[test]
    fn held_items_resolve_their_tool_by_network_id() {
        let data = dig_data();
        let lookups = RegistryLookups::empty();
        assert!(data.tool(0, &lookups).is_none());
        let tool = data.tool(1, &lookups).unwrap();
        assert_eq!(tool.rules[0].speed, Some(2.0));
        assert!(data.tool(2, &lookups).is_none());
        assert!(data.tool(-1, &lookups).is_none());
    }

    #[test]
    fn scale_attribute_network_id_is_resolved_with_the_report_names() {
        assert_eq!(dig_data().scale_attribute, Some(25));
    }

    #[test]
    fn own_haste_and_break_speed_attribute_change_the_dig_time() {
        use mako_protocol::v774::entities::clientbound::{AttributeModifier, EntityAttribute};
        let mut local = settled();
        local.dig_data = dig_data();
        let mut out = Vec::new();
        let haste = UpdateMobEffect {
            entity_id: 5,
            effect_id: 1,
            amplifier: 4,
            duration: 600,
            flags: 0,
        };
        assert!(local.apply_event(&PlayEvent::MobEffect(haste), &mut out));
        assert_eq!(dig_until_stop(&mut local), ticks_for(2.0 / 2.0 / 30.0));
        assert!(local.apply_event(
            &PlayEvent::RemoveMobEffect(RemoveMobEffect {
                entity_id: 5,
                effect_id: 1,
            }),
            &mut out
        ));
        let other = UpdateMobEffect {
            entity_id: 6,
            ..haste
        };
        assert!(!local.apply_event(&PlayEvent::MobEffect(other), &mut out));

        let mut local = settled();
        local.dig_data = dig_data();
        let slow = UpdateAttributes {
            entity_id: 5,
            attributes: vec![EntityAttribute {
                id: 0,
                base: 1.0,
                modifiers: vec![AttributeModifier {
                    id: "test:half".into(),
                    amount: -0.5,
                    operation: 1,
                }],
            }],
        };
        assert!(local.apply_event(&PlayEvent::Attributes(slow), &mut out));
        assert_eq!(dig_until_stop(&mut local), ticks_for(0.5 / 2.0 / 30.0));
    }

    fn effect_packet(effect_id: i32, duration: i32, flags: u8) -> UpdateMobEffect {
        UpdateMobEffect {
            entity_id: 5,
            effect_id,
            amplifier: 1,
            duration,
            flags,
        }
    }

    fn hud_state() -> LocalPlayer {
        let mut local = settled();
        local.dig_data = dig_data();
        local
    }

    #[test]
    fn movement_attributes_and_effects_reach_the_physics() {
        use mako_protocol::v774::entities::clientbound::{AttributeModifier, EntityAttribute};
        let mut local = hud_state();
        let mut out = Vec::new();
        let modifier = |id: &str, amount: f64, operation| AttributeModifier {
            id: id.into(),
            amount,
            operation,
        };
        let packet = UpdateAttributes {
            entity_id: 5,
            attributes: vec![
                EntityAttribute {
                    id: 3,
                    base: f64::from(0.1f32),
                    modifiers: vec![
                        modifier("minecraft:effect.speed", f64::from(0.4f32), 2),
                        // The physics applies sprinting itself.
                        modifier("minecraft:sprinting", f64::from(0.3f32), 2),
                    ],
                },
                EntityAttribute {
                    id: 4,
                    base: 4.0,
                    modifiers: vec![modifier("minecraft:base_attack_speed", -2.4, 0)],
                },
            ],
        };
        assert!(local.apply_event(&PlayEvent::Attributes(packet), &mut out));
        let attributes = local.player().attributes;
        assert_eq!(
            attributes.movement_speed,
            f64::from(0.1f32) * (1.0 + f64::from(0.4f32))
        );
        assert_eq!(attributes.attack_speed, 4.0 - 2.4);

        let levitation = UpdateMobEffect {
            effect_id: 6,
            amplifier: 2,
            ..effect_packet(6, 200, 0)
        };
        assert!(local.apply_event(&PlayEvent::MobEffect(levitation), &mut out));
        assert_eq!(local.player().effects.levitation, 3);
        let removed = RemoveMobEffect {
            entity_id: 5,
            effect_id: 6,
        };
        assert!(local.apply_event(&PlayEvent::RemoveMobEffect(removed), &mut out));
        assert_eq!(local.player().effects.levitation, 0);
    }

    #[test]
    fn armor_and_max_health_come_from_the_attributes_packet() {
        use mako_protocol::v774::entities::clientbound::EntityAttribute;
        let mut local = hud_state();
        assert_eq!(local.armor_points(), 0);
        assert_eq!(local.max_health(), 20.0);
        let mut out = Vec::new();
        let packet = UpdateAttributes {
            entity_id: 5,
            attributes: vec![
                EntityAttribute {
                    id: 1,
                    base: 11.6,
                    modifiers: Vec::new(),
                },
                EntityAttribute {
                    id: 2,
                    base: 30.0,
                    modifiers: Vec::new(),
                },
            ],
        };
        assert!(local.apply_event(&PlayEvent::Attributes(packet.clone()), &mut out));
        assert_eq!(local.armor_points(), 11);
        assert_eq!(local.max_health(), 30.0);
        let other = UpdateAttributes {
            entity_id: 9,
            ..packet
        };
        assert!(!local.apply_event(&PlayEvent::Attributes(other), &mut out));
    }

    #[test]
    fn air_frozen_ticks_and_absorption_come_from_entity_data() {
        use mako_protocol::v774::metadata::EntityDataEntry;
        let mut local = hud_state();
        assert_eq!(local.air_supply(), MAX_AIR_SUPPLY);
        assert_eq!(local.absorption_points(), 0);
        let entry = |index, value| EntityDataEntry { index, value };
        let mut out = Vec::new();
        let packet = SetEntityData {
            entity_id: 5,
            entries: vec![
                entry(1, EntityDataValue::Int(140)),
                entry(7, EntityDataValue::Int(90)),
                entry(METADATA_ADDITIONAL_HEARTS, EntityDataValue::Float(3.5)),
                entry(2, EntityDataValue::Int(77)),
            ],
        };
        assert!(local.apply_event(&PlayEvent::SetEntityData(packet), &mut out));
        assert_eq!(local.air_supply(), 140);
        assert_eq!(local.frozen_ticks(), 90);
        assert_eq!(local.absorption_points(), 4);
        let foreign = SetEntityData {
            entity_id: 6,
            entries: vec![entry(1, EntityDataValue::Int(5))],
        };
        assert!(!local.apply_event(&PlayEvent::SetEntityData(foreign), &mut out));
        assert_eq!(local.air_supply(), 140);
    }

    #[test]
    fn the_fire_overlay_follows_the_burning_flag_even_with_fire_resistance() {
        use mako_protocol::v774::metadata::EntityDataEntry;
        let mut local = hud_state();
        let mut out = Vec::new();
        let flags = |bits: i8| SetEntityData {
            entity_id: 5,
            entries: vec![EntityDataEntry {
                index: METADATA_SHARED_FLAGS,
                value: EntityDataValue::Byte(bits),
            }],
        };
        assert!(!local.fire_overlay());
        local.apply_event(
            &PlayEvent::MobEffect(effect_packet(11, 600, 0x04)),
            &mut out,
        );
        local.apply_event(&PlayEvent::SetEntityData(flags(0x01)), &mut out);
        assert!(local.fire_overlay());
        local.apply_event(&PlayEvent::SetEntityData(flags(0x02)), &mut out);
        assert!(!local.fire_overlay());
        local.apply_event(&PlayEvent::SetEntityData(flags(0x01)), &mut out);
        local.game_mode = GAME_MODE_SPECTATOR;
        assert!(!local.fire_overlay());
    }

    #[test]
    fn status_effects_follow_update_and_remove_packets() {
        let mut local = hud_state();
        let mut out = Vec::new();
        assert!(local.status_effects().next().is_none());
        assert!(local.apply_event(&PlayEvent::MobEffect(effect_packet(3, 600, 0x05)), &mut out));
        assert!(local.apply_event(&PlayEvent::MobEffect(effect_packet(0, -1, 0x02)), &mut out));
        let effects: Vec<_> = local.status_effects().collect();
        assert_eq!(effects.len(), 2);
        assert_eq!(effects[0].0, "minecraft:speed");
        assert!(!effects[0].1.show_icon && !effects[0].1.ambient);
        assert_eq!(effects[1].0, "minecraft:poison");
        assert_eq!(effects[1].1.duration, 600);
        assert!(effects[1].1.ambient && effects[1].1.show_icon);
        // Flag 2 is the swirl: only the first effect (flags 2) has it.
        assert!(effects[0].1.show_particles && !effects[1].1.show_particles);
        assert!(local.has_effect("minecraft:poison"));
        assert!(local.apply_event(&PlayEvent::MobEffect(effect_packet(3, 40, 0x04)), &mut out));
        assert_eq!(local.status_effects().nth(1).unwrap().1.duration, 40);
        let remove = RemoveMobEffect {
            entity_id: 5,
            effect_id: 3,
        };
        assert!(local.apply_event(&PlayEvent::RemoveMobEffect(remove), &mut out));
        assert!(!local.has_effect("minecraft:poison"));
        assert_eq!(local.status_effects().count(), 1);
    }

    #[test]
    fn effects_count_down_and_expire_but_infinite_ones_stay() {
        let mut local = hud_state();
        let mut out = Vec::new();
        local.apply_event(&PlayEvent::MobEffect(effect_packet(1, 3, 0x04)), &mut out);
        local.apply_event(&PlayEvent::MobEffect(effect_packet(4, -1, 0x04)), &mut out);
        for left in [2, 1] {
            local.tick(Input::default(), &world(), &world(), &mut Vec::new());
            assert_eq!(local.status_effects().next().unwrap().1.duration, left);
        }
        assert_eq!(local.dig_effects.haste, 2);
        local.tick(Input::default(), &world(), &world(), &mut Vec::new());
        assert!(!local.has_effect("minecraft:haste"));
        assert_eq!(local.dig_effects.haste, 0);
        for _ in 0..100 {
            local.tick(Input::default(), &world(), &world(), &mut Vec::new());
        }
        assert!(local.has_effect("minecraft:wither"));
    }

    #[test]
    fn the_hud_input_reads_effects_air_absorption_and_armor() {
        use crate::v774_hud::HudInput;
        use mako_protocol::v774::metadata::EntityDataEntry;
        let mut local = hud_state();
        let mut out = Vec::new();
        local.apply_event(&PlayEvent::MobEffect(effect_packet(3, 300, 0x04)), &mut out);
        local.apply_event(&PlayEvent::MobEffect(effect_packet(5, 300, 0x00)), &mut out);
        local.apply_event(&PlayEvent::MobEffect(effect_packet(0, 90, 0x05)), &mut out);
        let data = SetEntityData {
            entity_id: 5,
            entries: vec![
                EntityDataEntry {
                    index: 7,
                    value: EntityDataValue::Int(140),
                },
                EntityDataEntry {
                    index: METADATA_ADDITIONAL_HEARTS,
                    value: EntityDataValue::Float(2.0),
                },
            ],
        };
        local.apply_event(&PlayEvent::SetEntityData(data), &mut out);
        let input = HudInput::from_player(&local, true, false);
        assert!(input.poisoned && input.hunger && input.frozen);
        assert!(!input.withered);
        assert_eq!(input.absorption, 2);
        assert_eq!(input.air, MAX_AIR_SUPPLY);
        let icons: Vec<_> = input
            .effects
            .iter()
            .map(|e| (e.harmful, e.ambient, e.duration))
            .collect();
        // Longest time left first, as the real client lists them.
        assert_eq!(icons, [(true, false, 300), (false, true, 90)]);
    }

    #[test]
    fn using_targets_the_block_under_the_crosshair() {
        let mut local = looking_down();
        let mut out = Vec::new();
        local.press_use(&world(), &mut out);
        let packets = interactions(&out);
        // Oracle `empty_plain`: empty hands still try the block in both hands.
        let [
            InteractionPacket::UseItemOn(main),
            InteractionPacket::UseItemOn(offhand),
        ] = packets[..]
        else {
            panic!("expected main-hand and offhand use-on packets");
        };
        for (packet, hand, sequence) in [(&main, MAIN_HAND, 1), (&offhand, OFF_HAND, 2)] {
            assert_eq!(packet.hand, hand);
            assert_eq!(packet.location, BlockPos { x: 0, y: 63, z: 0 });
            assert_eq!(packet.direction, 1);
            assert_eq!(packet.cursor, [0.5, 1.0, 0.5]);
            assert_eq!(packet.sequence, sequence);
        }
    }

    #[test]
    fn using_without_a_target_sends_use_item() {
        let (mut local, _) = joined();
        local.apply_rotation(&PlayerRotation {
            yaw: 0.0,
            relative_yaw: false,
            pitch: -90.0,
            relative_pitch: false,
        });
        let mut out = Vec::new();
        local.press_use(&world(), &mut out);
        assert!(interactions(&out).is_empty(), "empty hands send nothing");
        local.release_use();
        local.held = Slot {
            count: 1,
            item_id: 1,
            added: Vec::new(),
            removed: Vec::new(),
        };
        let mut out = Vec::new();
        local.press_use(&world(), &mut out);
        let packets = interactions(&out);
        let [InteractionPacket::UseItem(use_item)] = packets[..] else {
            panic!("expected exactly one use-item packet");
        };
        assert_eq!(use_item.pitch, -90.0);
    }

    #[test]
    fn explosion_knockback_is_added_to_the_motion() {
        let (mut local, _) = joined();
        local.player.velocity = [0.1, -0.0784, 0.0];
        local.apply_explosion(None);
        assert_eq!(local.player.velocity, [0.1, -0.0784, 0.0]);
        local.apply_explosion(Some([0.25, 0.5, -0.5]));
        assert_eq!(local.player.velocity, [0.1 + 0.25, -0.0784 + 0.5, -0.5]);
    }

    #[test]
    fn hotbar_slots_are_selected_once_and_the_server_can_override() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        local.select_slot(3);
        local.select_slot(3);
        assert!(interactions(&out).is_empty());
        for _ in 0..3 {
            local.advance(0.05, Input::default(), &world(), &mut out);
        }
        let packets = interactions(&out);
        let [InteractionPacket::HeldSlot(held)] = packets[..] else {
            panic!("expected exactly one held-slot packet");
        };
        assert_eq!(held.slot, 3);
        assert_eq!(local.selected_slot(), 3);
        local.apply_held_slot(5);
        assert_eq!(local.selected_slot(), 5);
        local.select_slot(5);
        out.clear();
        for _ in 0..3 {
            local.advance(0.05, Input::default(), &world(), &mut out);
        }
        // The server's own change is answered with the same slot.
        assert_eq!(interactions(&out).len(), 1);
    }

    /// `1.21.11-held-slot`: the real client's held-slot packets while the server and the player
    /// change the slot in turn.
    #[test]
    fn held_slot_packets_match_the_real_client() {
        let scenario: serde_json::Value = serde_json::from_str(include_str!(
            "../../mako-difftest/scenarios/1.21.11-held-slot/01_server_slot.json"
        ))
        .unwrap();
        let trace: serde_json::Value = serde_json::from_str(include_str!(
            "../../mako-difftest/traces/1.21.11-held-slot/server_slot.json"
        ))
        .unwrap();
        let ticks = trace
            .as_array()
            .or_else(|| trace["ticks"].as_array())
            .unwrap();
        let real: Vec<i64> = ticks
            .iter()
            .flat_map(|tick| tick["packets"].as_array().into_iter().flatten())
            .filter(|packet| packet["type"] == "held_item")
            .map(|packet| packet["slot"].as_i64().unwrap())
            .collect();

        let mut server = BTreeMap::new();
        for event in scenario["events"].as_array().unwrap() {
            server.insert(event["tick"].as_u64().unwrap(), event["held_slot"].clone());
        }
        let mut keys = BTreeMap::new();
        let mut start = 0;
        for step in scenario["steps"].as_array().unwrap() {
            if let Some(slot) = step["slot"].as_i64() {
                keys.insert(start, slot);
            }
            start += step["ticks"].as_u64().unwrap();
        }
        let (mut local, _) = joined();
        let flat = world();
        let mut out = Vec::new();
        for tick in 0..start {
            if let Some(slot) = server.get(&tick).and_then(serde_json::Value::as_i64) {
                local.apply_held_slot(slot as i32);
            }
            if let Some(&slot) = keys.get(&tick) {
                local.select_slot(slot as i16);
            }
            local.advance(0.05, Input::default(), &flat, &mut out);
        }
        let ours: Vec<i64> = interactions(&out)
            .into_iter()
            .filter_map(|packet| match packet {
                InteractionPacket::HeldSlot(held) => Some(i64::from(held.slot)),
                _ => None,
            })
            .collect();
        assert_eq!(ours, real);
        assert_eq!(ours, [5, 7, 2]);
    }

    /// `1.21.11-held-key`: the tick each held-slot packet of the real client goes out on, with
    /// the hotbar keys pressed the way the scenario pressed them.
    #[test]
    fn held_slot_keys_are_sent_on_the_real_clients_ticks() {
        let scenario: serde_json::Value = serde_json::from_str(include_str!(
            "../../mako-difftest/scenarios/1.21.11-held-key/01_key_slot.json"
        ))
        .unwrap();
        let trace: serde_json::Value = serde_json::from_str(include_str!(
            "../../mako-difftest/traces/1.21.11-held-key/key_slot.json"
        ))
        .unwrap();
        let real: Vec<(i64, i64)> = trace["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|tick| {
                let at = tick["tick"].as_i64().unwrap();
                tick["packets"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|packet| packet["type"] == "held_item")
                    .map(move |packet| (at, packet["slot"].as_i64().unwrap()))
            })
            .collect();

        let mut presses = BTreeMap::new();
        let mut start = 0;
        for step in scenario["steps"].as_array().unwrap() {
            let ticks = step["ticks"].as_u64().unwrap();
            presses.insert(start, step);
            start += ticks;
        }
        let (mut local, _) = joined();
        let flat = world();
        let (mut out, mut ours) = (Vec::new(), Vec::new());
        for tick in 0..start {
            if let Some(step) = presses.get(&tick) {
                for key in step["hotbar_keys"].as_array().into_iter().flatten() {
                    local.select_slot(key.as_i64().unwrap() as i16 - 1);
                }
                // The use key goes down on the same tick: it takes the new slot with it.
                if step["keys"] == "V" {
                    local.player.pitch = 90.0;
                    local.press_use(&flat, &mut out);
                    local.release_use();
                }
            }
            local.advance(0.05, Input::default(), &flat, &mut out);
            for packet in interactions(&out) {
                if let InteractionPacket::HeldSlot(held) = packet {
                    ours.push((tick as i64, i64::from(held.slot)));
                }
            }
            out.clear();
        }
        assert_eq!(ours, real);
    }

    /// `1.21.11-wheel`: a wheel turn is told on the next tick, and before a dig or a drop sent
    /// in between.
    #[test]
    fn a_wheel_change_is_told_on_the_next_tick() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        local.scroll_slot(2);
        local.advance(0.05, Input::default(), &world(), &mut out);
        assert!(matches!(
            interactions(&out)[..],
            [InteractionPacket::HeldSlot(held)] if held.slot == 2
        ));
        local.scroll_slot(4);
        assert_eq!(local.owed_slot().map(|held| held.slot), Some(4));
        assert_eq!(local.owed_slot(), None);
        local.select_slot(5);
        assert_eq!(local.owed_slot(), None);
    }

    #[test]
    fn an_attack_on_an_entity_tells_the_server_the_slot_first() {
        let (mut local, _) = joined();
        local.player.yaw = 0.0;
        local.player.pitch = 0.0;
        let [x, y, z] = local.player.position;
        let target = PickTarget {
            id: 9,
            bounds: Aabb::from_feet(x, y, z + 2.0, 0.6, 2.0),
        };
        let mut out = Vec::new();
        local.select_slot(4);
        local.press_attack(&world(), [target], &mut out);
        let packets = interactions(&out);
        assert!(
            matches!(packets[0], InteractionPacket::HeldSlot(held) if held.slot == 4),
            "{}",
            packets.len()
        );
        assert!(packets.len() > 1);
    }

    #[test]
    fn set_health_tracks_vitals_and_the_sprint_food_level() {
        let (mut local, _) = joined();
        assert_eq!(local.vitals(), VitalSigns::default());
        local.apply_health(&SetHealth {
            health: 14.5,
            food: 17,
            saturation: 2.5,
        });
        assert_eq!(
            local.vitals(),
            VitalSigns {
                health: 14.5,
                food: 17,
                saturation: 2.5,
            }
        );
        assert_eq!(local.player().food_level, 17);
        local.apply_health(&SetHealth {
            health: 20.0,
            food: 20,
            saturation: 5.0,
        });
        assert_eq!(local.vitals().health, 20.0);
    }

    #[test]
    fn applying_experience_clamps_progress_and_level() {
        let (mut local, _) = joined();
        local.apply_experience(&SetExperience {
            progress: 0.4,
            level: 12,
            total: 200,
        });
        assert_eq!(local.xp_progress(), 0.4);
        assert_eq!(local.xp_level(), 12);
        local.apply_experience(&SetExperience {
            progress: 1.7,
            level: -2,
            total: 0,
        });
        assert_eq!(local.xp_progress(), 1.0);
        assert_eq!(local.xp_level(), 0);
    }

    #[test]
    fn joining_stores_the_game_mode_and_hardcore_flag_and_resets_vitals() {
        let mut local = LocalPlayer::new();
        local.join(5, 1, true);
        assert_eq!(local.game_mode(), 1);
        assert!(local.hardcore());
        local.apply_health(&SetHealth {
            health: 12.0,
            food: 9,
            saturation: 1.0,
        });
        local.join(6, 0, false);
        assert_eq!(local.entity_id(), 6);
        assert_eq!(local.game_mode(), 0);
        assert!(!local.hardcore());
        assert_eq!(local.vitals(), VitalSigns::default());
        assert!(!local.is_positioned());
    }

    /// A player with a speed attribute, armour, health, air and the gliding flag set.
    fn worn_player() -> LocalPlayer {
        use mako_protocol::v774::entities::clientbound::{AttributeModifier, EntityAttribute};
        let mut local = hud_state();
        local.join(5, 0, false);
        let mut out = Vec::new();
        local.apply_position(&sync([0.5, 64.0, 0.5]), &mut out);
        let packet = UpdateAttributes {
            entity_id: 5,
            attributes: vec![
                EntityAttribute {
                    id: 3,
                    base: 0.1,
                    modifiers: vec![AttributeModifier {
                        id: "test:speed".into(),
                        amount: 0.5,
                        operation: 1,
                    }],
                },
                EntityAttribute {
                    id: 1,
                    base: 8.0,
                    modifiers: Vec::new(),
                },
                EntityAttribute {
                    id: 2,
                    base: 30.0,
                    modifiers: Vec::new(),
                },
            ],
        };
        assert!(local.apply_event(&PlayEvent::Attributes(packet), &mut out));
        local.apply_health(&SetHealth {
            health: 7.5,
            food: 12,
            saturation: 1.0,
        });
        local.air = 100;
        local.player.ticks_frozen = 40;
        local.absorption = 4.0;
        local.on_fire = true;
        local.player.fall_flying = true;
        local
    }

    #[test]
    fn respawn_keeps_what_the_data_kept_mask_says_and_resets_the_rest() {
        let speed = worn_player().player.attributes.movement_speed;
        assert!((speed - 0.15).abs() < 1e-9, "{speed}");

        // 0x00 (a death): everything starts over, but the attributes keep their base values.
        let mut local = worn_player();
        local.respawn(5, 0, false, 0x00);
        // The server's base 0.1 is the double, not the physics default widened from a float.
        assert!((local.player.attributes.movement_speed - 0.1).abs() < 1e-8);
        assert_eq!((local.armor, local.max_health), (8.0, 30.0));
        assert_eq!(local.vitals(), VitalSigns::default());
        assert_eq!((local.air, local.player.ticks_frozen), (MAX_AIR_SUPPLY, 0));
        assert!(!local.on_fire && !local.player.fall_flying && local.absorption == 0.0);
        assert!(!local.is_positioned());

        // 0x01: attributes only.
        let mut local = worn_player();
        local.respawn(5, 0, false, 0x01);
        assert!((local.player.attributes.movement_speed - speed).abs() < 1e-12);
        assert_eq!((local.armor, local.max_health), (8.0, 30.0));
        assert_eq!(local.vitals(), VitalSigns::default());
        assert_eq!((local.air, local.player.ticks_frozen), (MAX_AIR_SUPPLY, 0));
        assert!(!local.on_fire && !local.player.fall_flying);

        // 0x02: entity data only.
        let mut local = worn_player();
        local.respawn(5, 0, false, 0x02);
        // The server's base 0.1 is the double, not the physics default widened from a float.
        assert!((local.player.attributes.movement_speed - 0.1).abs() < 1e-8);
        assert_eq!((local.armor, local.max_health), (8.0, 30.0));
        assert_eq!(local.vitals().health, 7.5);
        assert_eq!(local.vitals().food, VitalSigns::default().food);
        assert_eq!(
            (local.air, local.player.ticks_frozen, local.absorption),
            (100, 40, 4.0)
        );
        assert!(local.on_fire && local.player.fall_flying);

        // 0x03 (a dimension change) keeps both; the position is the server's to send again.
        let mut local = worn_player();
        local.respawn(9, 1, true, 0x03);
        assert!((local.player.attributes.movement_speed - speed).abs() < 1e-12);
        assert_eq!(local.vitals().health, 7.5);
        assert_eq!(
            (local.entity_id(), local.game_mode(), local.hardcore()),
            (9, 1, true)
        );
        assert!(!local.is_positioned());

        // Bits the protocol does not define change nothing.
        let mut local = worn_player();
        local.respawn(5, 0, false, 0xfc);
        assert!((local.player.attributes.movement_speed - 0.1).abs() < 1e-8);
        assert_eq!(local.vitals(), VitalSigns::default());
    }

    #[test]
    fn a_game_mode_change_event_switches_the_game_mode() {
        let mut local = LocalPlayer::new();
        local.join(5, 1, false);
        let event = mako_protocol::v774::play::clientbound::GameEvent {
            reason: GAME_EVENT_CHANGE_GAME_MODE,
            value: 0.0,
        };
        assert!(local.apply_event(&PlayEvent::GameEvent(event), &mut Vec::new()));
        assert_eq!(local.game_mode(), 0);
        let rain = mako_protocol::v774::play::clientbound::GameEvent {
            reason: 1,
            value: 0.0,
        };
        assert!(!local.apply_event(&PlayEvent::GameEvent(rain), &mut Vec::new()));
    }

    fn suspended_dig() -> LocalPlayer {
        let mut local = looking_down();
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        local.apply_rotation(&PlayerRotation {
            yaw: 0.0,
            relative_yaw: false,
            pitch: 0.0,
            relative_pitch: false,
        });
        local.advance(0.05, Input::default(), &world(), &mut out);
        assert!(local.dig_progress().is_some());
        local
    }

    #[test]
    fn a_game_mode_change_keeps_a_suspended_dig() {
        let mut local = suspended_dig();
        let mut out = Vec::new();
        let event = mako_protocol::v774::play::clientbound::GameEvent {
            reason: GAME_EVENT_CHANGE_GAME_MODE,
            value: 1.0,
        };
        assert!(local.apply_event(&PlayEvent::GameEvent(event), &mut out));
        assert!(
            local.dig_progress().is_some(),
            "the 1.21.11 oracle keeps the dig across a game-mode change"
        );
        local.release_attack(&mut out);
        assert!(
            interactions(&out)
                .iter()
                .any(|packet| matches!(packet, InteractionPacket::Action(_))),
            "releasing still aborts the preserved dig"
        );
    }

    #[test]
    fn a_server_side_block_update_keeps_a_suspended_dig() {
        let mut local = suspended_dig();
        let mut out = Vec::new();
        for state in [0, 1] {
            let update = mako_protocol::v774::play::clientbound::BlockUpdate {
                location: BlockPos { x: 0, y: 63, z: 0 },
                block_state: state,
            };
            assert!(!local.apply_event(&PlayEvent::BlockUpdate(update), &mut out));
            assert!(
                local.dig_progress().is_some(),
                "server air and replacement updates do not clear the dig"
            );
        }
    }

    #[test]
    fn play_events_drive_the_tracked_vitals_and_selection() {
        let (mut local, _) = joined();
        let mut out = Vec::new();
        assert!(local.apply_event(
            &PlayEvent::Health(SetHealth {
                health: 14.5,
                food: 17,
                saturation: 2.5,
            }),
            &mut out,
        ));
        assert_eq!(
            local.vitals(),
            VitalSigns {
                health: 14.5,
                food: 17,
                saturation: 2.5,
            }
        );
        assert_eq!(local.player().food_level, 17);
        assert!(local.apply_event(
            &PlayEvent::Health(SetHealth {
                health: 20.0,
                food: 20,
                saturation: 5.0,
            }),
            &mut out,
        ));
        assert_eq!(local.vitals().health, 20.0);
        assert!(local.apply_event(&PlayEvent::HeldSlot(4), &mut out));
        assert_eq!(local.selected_slot(), 4);
        assert!(!local.apply_event(&PlayEvent::ViewDistance(12), &mut out));
    }

    fn dead(local: &mut LocalPlayer) {
        local.apply_health(&SetHealth {
            health: 0.0,
            food: 20,
            saturation: 5.0,
        });
    }

    #[test]
    fn death_interrupts_digging_without_a_cancel_packet() {
        let mut local = looking_down();
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        assert_eq!(interactions(&out).len(), 2);
        out.clear();
        assert!(!local.is_dead());
        dead(&mut local);
        assert!(local.is_dead());
        assert!(
            interactions(&out).is_empty(),
            "death drops the dig silently"
        );
        local.release_attack(&mut out);
        assert!(interactions(&out).is_empty());
    }

    #[test]
    fn death_freezes_interaction_and_movement_input() {
        let mut local = looking_down();
        dead(&mut local);
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        local.press_use(&world(), &mut out);
        local.select_slot(3);
        assert!(out.is_empty());
        let start = local.player().position;
        let forward = Input {
            forward: true,
            ..Input::default()
        };
        for _ in 0..10 {
            local.advance(0.05, forward, &world(), &mut out);
        }
        for packet in &out {
            if let Outgoing::Input(input) = packet {
                assert_eq!(input.inputs & 1, 0, "no forward bit while dead");
            }
            assert!(
                !matches!(packet, Outgoing::Interact(_)),
                "no interaction packets while dead"
            );
        }
        assert_eq!(local.player().position[0], start[0]);
        assert_eq!(local.player().position[2], start[2]);
    }

    /// The movement packets of the recorded death (`1.21.11-death-screen`, `death_short`), as
    /// ticks after the death reached the client: the reminder of a standing player keeps coming
    /// while the body is there and no longer once it is gone, until the respawn.
    #[test]
    fn a_dead_player_sends_the_recorded_movement_packets() {
        let trace: serde_json::Value = serde_json::from_str(include_str!(
            "../../mako-difftest/traces/1.21.11-death-screen/death_short.json"
        ))
        .unwrap();
        let ticks = trace["ticks"].as_array().unwrap();
        let sent = |tick: &serde_json::Value, name: &str| {
            let packets = tick["packets"].as_array();
            packets.is_some_and(|all| all.iter().any(|packet| packet["type"] == name))
        };
        let at = |name: &str| {
            let tick = ticks.iter().find(|tick| sent(tick, name)).unwrap();
            tick["tick"].as_i64().unwrap()
        };
        let death = at("recv_damage_event");
        let respawn = at("client_status");
        let recorded: Vec<i64> = ticks
            .iter()
            .filter(|tick| sent(tick, "position"))
            .map(|tick| tick["tick"].as_i64().unwrap())
            .filter(|tick| (death..respawn).contains(tick))
            .map(|tick| tick - death)
            .collect();
        assert_eq!(recorded, [8]);

        let (mut local, mut out) = joined();
        let flat = world();
        let mut tick = |local: &mut LocalPlayer| {
            out.clear();
            local.advance(0.05, Input::default(), &flat, &mut out);
            out.iter()
                .filter(|packet| matches!(packet, Outgoing::Move(_)))
                .count()
        };
        for _ in 0..40 {
            tick(&mut local);
        }
        // Standing still, one reminder every 20 ticks; die 8 ticks before one is due.
        while tick(&mut local) == 0 {}
        // The tick the damage arrives on is already a dead one.
        for _ in 0..20 - 8 - 1 {
            assert_eq!(tick(&mut local), 0);
        }
        dead(&mut local);
        let ours: Vec<i64> = (0..respawn - death)
            .filter(|_| tick(&mut local) > 0)
            .collect();
        assert_eq!(ours, recorded);

        local.apply_health(&SetHealth {
            health: 20.0,
            food: 20,
            saturation: 5.0,
        });
        let after: usize = (0..20).map(|_| tick(&mut local)).sum();
        assert_eq!(after, 1, "the reminders are back after the respawn");
    }

    #[test]
    fn healing_releases_the_freeze() {
        let mut local = looking_down();
        dead(&mut local);
        local.apply_health(&SetHealth {
            health: 20.0,
            food: 20,
            saturation: 5.0,
        });
        assert!(!local.is_dead());
        let mut out = Vec::new();
        local.press_attack(&world(), std::iter::empty(), &mut out);
        assert_eq!(interactions(&out).len(), 2);
    }

    fn empty_world() -> World {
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
        world
    }

    const STONE: mako_world_v774::BlockState = 1;
    const AT: [i32; 3] = [3, 64, 3];

    fn state_at(world: &World) -> Option<mako_world_v774::BlockState> {
        world.block(AT[0], AT[1], AT[2])
    }

    #[test]
    fn a_predicted_block_is_there_until_the_server_answers() {
        let mut world = empty_world();
        let mut predictions = BlockPredictions::default();
        predictions.predict(&mut world, AT, STONE, 4);
        assert_eq!(state_at(&world), Some(STONE));
        // An acknowledgement of an earlier sequence changes nothing.
        assert!(predictions.acknowledge(&mut world, 3).is_empty());
        assert_eq!(state_at(&world), Some(STONE));
    }

    #[test]
    fn a_rejection_with_a_block_update_to_air_removes_the_block_at_the_ack() {
        let mut world = empty_world();
        let mut predictions = BlockPredictions::default();
        predictions.predict(&mut world, AT, STONE, 4);
        // The update is held, so the block stays until the acknowledgement.
        assert!(predictions.hold(AT, 0));
        assert_eq!(state_at(&world), Some(STONE));
        assert_eq!(predictions.acknowledge(&mut world, 4), vec![AT]);
        assert_eq!(state_at(&world), Some(0));
        assert!(predictions.pending.is_empty());
    }

    #[test]
    fn a_rejection_without_a_block_update_restores_the_old_state_at_the_ack() {
        let mut world = empty_world();
        world.set_block(AT[0], AT[1], AT[2], 7);
        let mut predictions = BlockPredictions::default();
        predictions.predict(&mut world, AT, STONE, 9);
        assert_eq!(state_at(&world), Some(STONE));
        predictions.acknowledge(&mut world, 9);
        assert_eq!(state_at(&world), Some(7));
    }

    #[test]
    fn an_accepted_placement_keeps_the_servers_state() {
        let mut world = empty_world();
        let mut predictions = BlockPredictions::default();
        predictions.predict(&mut world, AT, STONE, 2);
        assert!(predictions.hold(AT, STONE));
        predictions.acknowledge(&mut world, 2);
        assert_eq!(state_at(&world), Some(STONE));
    }

    #[test]
    fn updates_for_other_cells_are_not_held() {
        let mut predictions = BlockPredictions::default();
        let mut world = empty_world();
        predictions.predict(&mut world, AT, STONE, 1);
        assert!(!predictions.hold([4, 64, 3], 5));
        assert!(!BlockPredictions::default().hold(AT, 5));
    }

    #[test]
    fn a_later_prediction_for_the_cell_survives_an_earlier_ack() {
        let mut world = empty_world();
        let mut predictions = BlockPredictions::default();
        predictions.predict(&mut world, AT, STONE, 1);
        predictions.predict(&mut world, AT, STONE, 2);
        predictions.hold(AT, 0);
        assert!(predictions.acknowledge(&mut world, 1).is_empty());
        assert_eq!(state_at(&world), Some(STONE));
        predictions.acknowledge(&mut world, 2);
        assert_eq!(state_at(&world), Some(0));
    }

    #[test]
    fn a_spectator_has_no_hand() {
        let mut local = LocalPlayer::new();
        assert!(local.has_hand());
        local.game_mode = GAME_MODE_SPECTATOR;
        assert!(!local.has_hand());
    }

    #[test]
    fn a_spectator_keeps_its_hotbar_slot() {
        let mut local = LocalPlayer::new();
        local.game_mode = GAME_MODE_SPECTATOR;
        local.select_slot(3);
        assert_eq!(local.selected_slot(), 0);
    }
}
