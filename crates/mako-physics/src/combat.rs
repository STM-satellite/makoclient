use mako_protocol::nbt::{Nbt, read_root};
use mako_world::blocks::block_id;
use mako_world::entities::{META_ALWAYS_NAME, META_CUSTOM_NAME};
use mako_world::inventory::{HOTBAR_SIZE, HOTBAR_START, MAIN_START};
use mako_world::item_data::max_damage;
use mako_world::{
    BlockState, Entity, EntityKind, ItemStack, Medium, MetaValue, OBJECT_ARMOR_STAND,
    OBJECT_ITEM_FRAME, World,
};

use crate::activate::{Activator, activate};
use crate::placing::{Placement, View, flint_durability, place, place_on_support};
use crate::using::{
    CONTINUOUS_USE, ENCHANTMENT_INFINITY, ENCHANTMENT_UNBREAKING, FINITE_USE, FOOD_FULL,
    ITEM_ARROW, UseKind, bow_releases_arrow, use_kind,
};

use crate::aabb::Aabb;
use crate::dig::{
    crack_stage, damage_per_tick, hardness, is_sword, same_held_item, tool_wear, unbroken_wear,
};
use crate::math::{cos, floor_double, sin};
use crate::shapes::{blocks_movement, collision_boxes, is_lava, is_water, selection_boxes};

pub type Point = [f64; 3];

const DEGREES_TO_RADIANS: f32 = 0.017453292;
const SURVIVAL_BLOCK_REACH: f64 = 4.5;
const CREATIVE_BLOCK_REACH: f64 = 5.0;
const CREATIVE_ENTITY_REACH: f64 = 6.0;
const SURVIVAL_ENTITY_REACH: f64 = 3.0;
const MISS_COOLDOWN: i32 = 10;
const USE_DELAY: i32 = 4;
const HIT_DELAY: i32 = 5;
const FACES: [[u8; 2]; 3] = [[4, 5], [0, 1], [2, 3]];
const MAX_CELL_STEPS: usize = 201;
const FIRE: u16 = 51;
const SNOW_LAYER: u16 = 78;
const ITEM_BUCKET: u16 = 325;
const ITEM_WATER_BUCKET: u16 = 326;
const ITEM_LAVA_BUCKET: u16 = 327;
const ITEM_FLINT_AND_STEEL: u16 = 259;
const ITEM_BOWL: u16 = 281;
const ITEM_MUSHROOM_STEW: u16 = 282;
const ITEM_MILK_BUCKET: u16 = 335;
const ITEM_GLASS_BOTTLE: u16 = 374;
const ITEM_SPAWN_EGG: u16 = 383;
const ITEM_WHEAT: u16 = 296;
const ITEM_WHEAT_SEEDS: u16 = 295;
const ITEM_PUMPKIN_SEEDS: u16 = 361;
const ITEM_MELON_SEEDS: u16 = 362;
const ITEM_CARROT: u16 = 391;
const ITEM_GOLDEN_CARROT: u16 = 396;
const ITEM_DANDELION: u16 = 37;
const ITEM_DYE: u16 = 351;
const ITEM_BONE: u16 = 352;
const ITEM_SADDLE: u16 = 329;
const ITEM_SHEARS: u16 = 359;
const ITEM_LEAD: u16 = 420;
const SHEARS_DURABILITY: i16 = 237;
const SHEARS_WEAR_BLOCKS: &[u16] = &[18, 30, 31, 35, 106, 132, 161];

const ITEM_FILLED_MAP: u16 = 358;
const ITEM_RABBIT_STEW: u16 = 413;
const ITEM_POTION: u16 = 373;
const BOW_DURABILITY: i16 = 384;
const MAX_STACK: u8 = 64;
const LILY_PAD: u16 = 111;
const MOB_COW: u8 = 92;
const MOB_MOOSHROOM: u8 = 96;
const MOB_VILLAGER: u8 = 120;
const MOB_PIG: u8 = 90;
const MOB_SHEEP: u8 = 91;
const MOB_CHICKEN: u8 = 93;
const MOB_WOLF: u8 = 95;
const MOB_OCELOT: u8 = 98;
const MOB_HORSE: u8 = 100;
const MOB_RABBIT: u8 = 101;
const MOB_CREEPER: u8 = 50;
const AGEABLE_MOBS: &[u8] = &[
    MOB_PIG,
    MOB_SHEEP,
    MOB_COW,
    MOB_MOOSHROOM,
    MOB_CHICKEN,
    MOB_WOLF,
    MOB_OCELOT,
    MOB_HORSE,
    MOB_RABBIT,
    MOB_VILLAGER,
];
const MINECART_FURNACE: i32 = 2;
const ITEM_COAL: u16 = 263;
const ITEM_RAW_FISH: u16 = 349;
const WOLF_FOODS: &[u16] = &[319, 320, 363, 364, 365, 366, 367, 411, 412, 423, 424];
const LEASHABLE_MOBS: &[u8] = &[
    MOB_PIG,
    MOB_SHEEP,
    MOB_COW,
    MOB_MOOSHROOM,
    MOB_CHICKEN,
    MOB_WOLF,
    MOB_OCELOT,
    MOB_HORSE,
    MOB_RABBIT,
    MOB_VILLAGER,
];
const AGE_META: usize = 12;
const LOVE_TICKS: i32 = 600;
const PIG_META: usize = 16;
const PIG_SADDLED: i32 = 0x01;
const SHEEP_META: usize = 16;
const SHEEP_COLOR_MASK: i32 = 0x0f;
const SHEEP_SHEARED: i32 = 0x10;
const WOLF_META: usize = 16;
const WOLF_ANGRY: i32 = 0x02;
const WOLF_TAMED: i32 = 0x04;
const WOLF_COLLAR_META: usize = 20;
const ITEM_NAME_TAG: u16 = 421;
const ITEM_SUGAR: u16 = 353;
const ITEM_APPLE: u16 = 260;
const ITEM_GOLDEN_APPLE: u16 = 322;
const ITEM_HAY_BLOCK: u16 = 170;
const ITEM_CHEST: u16 = 54;
const HORSE_ARMOURS: &[u16] = &[417, 418, 419];
const HORSE_FLAGS_META: usize = 16;
const HORSE_TYPE_META: usize = 19;
const HORSE_TAMED: i32 = 0x02;
const HORSE_SADDLED: i32 = 0x04;
const HORSE_CHESTED: i32 = 0x08;
const HORSE_PLAIN: i32 = 0;
const HORSE_DONKEY: i32 = 1;
const HORSE_MULE: i32 = 2;
const HORSE_ZOMBIE: i32 = 3;
const HORSE_SKELETON: i32 = 4;
const MINECART_EMPTY: i32 = 0;
const OBJECT_BOAT: u8 = 1;
const OBJECT_MINECART: u8 = 10;

const MINECARTS_WITHOUT_USE: &[i32] = &[3, 4];
const ARMOR_STAND_FLAGS_META: usize = 10;
const ARMOR_STAND_MARKER: i32 = 16;
const BOAT_REACH: f64 = 5.0;
const ITEM_RAY_REACH: f64 = 5.0;
const BOAT_WIDTH: f32 = 1.5;
const BOAT_HEIGHT: f32 = 0.6;
const FACE_STEPS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    pub id: i32,
    pub origin: Point,
    pub bb: Aabb,
    pub border: f32,
    pub player: bool,
    pub vehicle: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pick {
    None,
    Miss {
        pos: Point,
    },
    Block {
        pos: Point,
        block: [i32; 3],
        face: u8,
    },
    Entity {
        id: i32,
        pos: Point,
        origin: Point,
        player: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DigStatus {
    Start,
    Abort,
    Finish,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ClickAction {
    Swing,
    Attack {
        id: i32,
        player: bool,
    },
    Dig {
        status: DigStatus,
        block: [i32; 3],
        face: u8,
    },
    Changed {
        block: [i32; 3],
    },
    InteractAt {
        id: i32,
        hit: [f32; 3],
    },
    Interact {
        id: i32,
    },
    UseOnBlock {
        block: [i32; 3],
        face: u8,
        cursor: [u8; 3],
        stack: Option<ItemStack>,
    },
    UseItem {
        stack: Option<ItemStack>,
    },
    ReleaseUse,
    Turn {
        yaw: f32,
        pitch: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickParticle {
    Hit { block: [i32; 3], face: u8 },
    Broke { block: [i32; 3], state: BlockState },
    ItemCrack { item: u16, damage: i16, count: u8 },
}

const USE_CRACKS: u8 = 5;
const FINISH_CRACKS: u8 = 16;
const BREAK_CRACKS: u8 = 5;

fn crack_damage(item: u16, damage: i16) -> i16 {
    if matches!(item, 322 | 349 | 350) {
        damage
    } else {
        0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickSound {
    DigHit { block: [i32; 3], id: u16 },
    Broke { block: [i32; 3], id: u16 },
    Placed { block: [i32; 3], id: u16 },
    ToolBroke,
    Eat,
    Drink,
}

const HIT_SOUND_INTERVAL: u32 = 4;
const USE_SOUND_COUNT: i32 = 25;
const USE_SOUND_INTERVAL: i32 = 4;

#[derive(Debug, Clone, Copy, Default)]
pub struct ClickInput {
    pub clicks: u32,
    pub held: bool,
    pub use_clicks: u32,
    pub use_held: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct ClickEnv<'a> {
    pub creative: bool,
    pub on_ground: bool,
    pub eye: Point,
    pub food: i32,
    pub player_box: Aabb,
    pub blockers: &'a [Aabb],
    pub sneaking: bool,
    pub yaw: f32,
    pub pitch: f32,
    pub adventure: bool,
    /// A 1.8.9 spectator's left click on a block only swings (no dig packets) and a right click on one
    /// sends the use packet and swings without changing anything (gate_spectator_clicks trace).
    pub spectator: bool,
    pub local: bool,
    pub own_id: Option<i32>,
    pub own_uuid: Option<u128>,
}

#[derive(Debug, Clone)]
pub struct Clicker {
    cooldown: i32,
    delay: i32,
    current: [i32; 3],
    hitting: bool,
    hit_item: Option<ItemStack>,
    progress: f32,
    synced_slot: u8,
    right_delay: i32,
    using: Option<Using>,
    use_slot: Option<usize>,
    hit_sound_ticks: u32,
    sounds: Vec<ClickSound>,
    particles: Vec<ClickParticle>,
    destroyed: Vec<([i32; 3], BlockState, Option<ItemStack>)>,
    next_map_id: i16,
    love: Vec<(i32, i32)>,
    turn: Option<[f32; 2]>,
    can_destroy: Option<(u64, Box<[u16]>)>,
    can_place_on: Option<(u64, Box<[u16]>)>,
    rng: u64,
}

#[derive(Debug, Clone, Copy)]
struct Using {
    slot: usize,
    stamp: u64,
    count: i32,
    max: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UseTicks {
    pub remaining: i32,
    pub max: i32,
}

impl Default for Clicker {
    fn default() -> Self {
        Self {
            cooldown: 0,
            delay: 0,
            current: [-1, -1, -1],
            hitting: false,
            hit_item: None,
            progress: 0.0,
            synced_slot: 0,
            right_delay: 0,
            using: None,
            use_slot: None,
            hit_sound_ticks: 0,
            sounds: Vec::new(),
            particles: Vec::new(),
            destroyed: Vec::new(),
            next_map_id: 0,
            love: Vec::new(),
            turn: None,
            can_destroy: None,
            can_place_on: None,
            rng: clock_seed(),
        }
    }
}

impl Clicker {
    pub fn sync_slot(&mut self, selected: u8) -> Option<u8> {
        (self.synced_slot != selected).then(|| {
            self.synced_slot = selected;
            selected
        })
    }

    pub fn drain_sounds(&mut self) -> std::vec::Drain<'_, ClickSound> {
        self.sounds.drain(..)
    }

    pub fn drain_particles(&mut self) -> std::vec::Drain<'_, ClickParticle> {
        self.particles.drain(..)
    }

    pub fn drain_destroyed(
        &mut self,
    ) -> std::vec::Drain<'_, ([i32; 3], BlockState, Option<ItemStack>)> {
        self.destroyed.drain(..)
    }

    pub fn crack(&self) -> Option<([i32; 3], u8)> {
        if !self.hitting {
            return None;
        }
        crack_stage(self.progress).map(|stage| (self.current, stage))
    }

    pub fn is_using(&self) -> bool {
        self.using.is_some()
    }

    pub fn is_use_held(&self) -> bool {
        self.using.is_some() || self.use_slot.is_some()
    }

    pub fn use_ticks(&self) -> Option<UseTicks> {
        self.using.map(|using| UseTicks {
            remaining: using.count,
            max: using.max,
        })
    }

    pub fn finish_use(&mut self) {
        self.using = None;
    }

    pub fn tick(
        &mut self,
        world: &mut World,
        pick: &Pick,
        input: ClickInput,
        env: &ClickEnv,
        out: &mut Vec<ClickAction>,
    ) {
        if self.cooldown > 0 {
            self.cooldown -= 1;
        }
        if self.right_delay > 0 {
            self.right_delay -= 1;
        }
        self.love.retain_mut(|(_, ticks)| {
            *ticks -= 1;
            *ticks > 0
        });
        if self.use_slot.is_some_and(|slot| {
            !input.use_held || world.inventory.held_identity().map(|(held, _)| held) != Some(slot)
        }) {
            self.use_slot = None;
        }
        if self.is_using() {
            if !input.use_held {
                out.push(ClickAction::ReleaseUse);
                self.stop_using(world, env.creative);
            }
        } else {
            self.left_clicks(world, pick, input.clicks, env, out);
            for _ in 0..input.use_clicks {
                self.right_click(world, pick, env, out);
            }
        }
        if input.use_held && self.right_delay == 0 && !self.is_using() {
            self.right_click(world, pick, env, out);
        }
        self.left_hold(world, pick, input.held, env, out);
        self.update_use(world);
    }

    fn left_clicks(
        &mut self,
        world: &mut World,
        pick: &Pick,
        clicks: u32,
        env: &ClickEnv,
        out: &mut Vec<ClickAction>,
    ) {
        for _ in 0..clicks {
            if self.cooldown > 0 {
                continue;
            }
            out.push(ClickAction::Swing);
            match *pick {
                Pick::Entity { id, player, .. } => out.push(ClickAction::Attack { id, player }),
                Pick::Block { .. } if env.spectator => {}
                Pick::Block { block, face, .. } => {
                    let id = world.block(block[0], block[1], block[2]).id();
                    if id != 0 {
                        self.click_block(world, block, face, id, env, out);
                    }
                }
                Pick::Miss { .. } | Pick::None => {
                    if !env.creative {
                        self.cooldown = MISS_COOLDOWN;
                    }
                }
            }
        }
    }

    fn left_hold(
        &mut self,
        world: &mut World,
        pick: &Pick,
        held: bool,
        env: &ClickEnv,
        out: &mut Vec<ClickAction>,
    ) {
        if !held {
            self.cooldown = 0;
        }
        if self.cooldown > 0 || self.is_using() {
            return;
        }
        match *pick {
            Pick::Block { block, face, .. } if held && !env.spectator => {
                let id = world.block(block[0], block[1], block[2]).id();
                if id != 0 && self.damage_block(world, block, face, id, env, out) {
                    if world.block(block[0], block[1], block[2]).id() != 0 {
                        self.particles.push(ClickParticle::Hit { block, face });
                    }
                    out.push(ClickAction::Swing);
                }
            }
            _ => self.reset(out),
        }
    }

    fn right_click(
        &mut self,
        world: &mut World,
        pick: &Pick,
        env: &ClickEnv,
        out: &mut Vec<ClickAction>,
    ) {
        if self.hitting {
            return;
        }
        self.right_delay = USE_DELAY;
        let mut use_item = true;
        match *pick {
            Pick::Entity {
                id, pos, origin, ..
            } => {
                let hit = [
                    (pos[0] - origin[0]) as f32,
                    (pos[1] - origin[1]) as f32,
                    (pos[2] - origin[2]) as f32,
                ];
                out.push(ClickAction::InteractAt { id, hit });
                let entity = world.entities.get(id);
                if entity.is_some_and(is_posable_armor_stand) {
                    return;
                }
                out.push(ClickAction::Interact { id });
                if entity.is_some_and(|entity| {
                    entity.kind == EntityKind::Mob { kind: MOB_CREEPER }
                        && world
                            .inventory
                            .held()
                            .is_some_and(|s| s.item == ITEM_FLINT_AND_STEEL)
                }) {
                    out.push(ClickAction::Swing);
                }
                if entity
                    .cloned()
                    .is_some_and(|entity| self.interact(world, id, &entity, env))
                {
                    use_item = false;
                }
                if let Some([yaw, pitch]) = self.turn.take() {
                    out.push(ClickAction::Turn { yaw, pitch });
                }
            }
            Pick::Block { pos, block, face } => {
                let state = world.block(block[0], block[1], block[2]);
                if state.id() != 0 {
                    let offsets = [0, 1, 2].map(|axis| (pos[axis] - f64::from(block[axis])) as f32);
                    let cursor = offsets.map(|offset| (offset * 16.0f32) as i32 as u8);
                    let stack = world.inventory.held().cloned();
                    if env.spectator {
                        // A spectator changes nothing here: the real 1.8.9 client sends the use packet and
                        // swings, even with an empty hand on stone (gate_spectator_clicks tick 11).
                        out.push(ClickAction::UseOnBlock {
                            block,
                            face,
                            cursor,
                            stack,
                        });
                        out.push(ClickAction::Swing);
                        return;
                    }
                    if !(env.sneaking && stack.is_some()) {
                        let activator = Activator {
                            yaw: env.yaw,
                            held: stack.as_ref(),
                            creative: env.creative,
                            food: env.food,
                        };
                        let activation = activate(state, &activator);
                        let [x, y, z] = block;
                        let change =
                            if state.meta() & 8 != 0 && matches!(state.id(), 64 | 193..=197) {
                                let lower = world.block(x, y - 1, z);
                                (lower.id() == state.id())
                                    .then(|| activate(lower, &activator).change)
                                    .flatten()
                                    .map(|changed| ([x, y - 1, z], changed))
                            } else {
                                activation.change.map(|changed| (block, changed))
                            };
                        if let Some(([x, y, z], changed)) = change {
                            world.set_block(x, y, z, changed);
                            out.push(ClickAction::Changed { block: [x, y, z] });
                        }
                        if activation.ignited && !env.creative {
                            if stack
                                .as_ref()
                                .is_some_and(|s| s.item == ITEM_FLINT_AND_STEEL)
                            {
                                self.wear_held(world, flint_durability());
                            } else {
                                self.take_one(world);
                            }
                        }
                        if activation.swing {
                            out.push(ClickAction::UseOnBlock {
                                block,
                                face,
                                cursor,
                                stack: world.inventory.held().cloned(),
                            });
                            out.push(ClickAction::Swing);
                            return;
                        }
                    }
                    let support = stack
                        .as_ref()
                        .map_or(block, |s| place_on_support(world, s, block, face));
                    let view = View {
                        eye: env.eye,
                        yaw: env.yaw,
                        cursor: offsets,
                        adventure: env.adventure && !self.may_place_on(world, support),
                    };
                    let placement = stack.as_ref().map(|s| {
                        place(world, s, block, face, &view, &env.player_box, env.blockers)
                    });
                    if placement != Some(Placement::Refused) {
                        out.push(ClickAction::UseOnBlock {
                            block,
                            face,
                            cursor,
                            stack,
                        });
                    }
                    if let Some(placement) = placement
                        && self.apply_placement(world, placement, env, out)
                    {
                        out.push(ClickAction::Swing);
                        use_item = false;
                    }
                }
            }
            Pick::Miss { .. } | Pick::None => {}
        }
        if use_item {
            self.use_held(world, env, out);
        }
    }

    fn apply_placement(
        &mut self,
        world: &mut World,
        placement: Placement,
        env: &ClickEnv,
        out: &mut Vec<ClickAction>,
    ) -> bool {
        match placement {
            Placement::Refused | Placement::Declined => return false,
            Placement::Swing => return true,
            Placement::Assumed if env.local => return false,
            Placement::Assumed | Placement::Spent => {}
            Placement::Placed { first, second } => {
                for ([x, y, z], state) in std::iter::once(first).chain(second) {
                    world.set_block(x, y, z, state);
                    out.push(ClickAction::Changed { block: [x, y, z] });
                }
                self.sounds.push(ClickSound::Placed {
                    block: first.0,
                    id: first.1.id(),
                });
            }
            Placement::Ignite { at } => {
                if world.block(at[0], at[1], at[2]).id() == 0 {
                    world.set_block(at[0], at[1], at[2], BlockState::new(FIRE, 0));
                    out.push(ClickAction::Changed { block: at });
                }
                if !env.creative {
                    self.wear_held(world, flint_durability());
                }
                return true;
            }
        }
        if !env.creative {
            self.take_one(world);
        }
        true
    }

    fn use_held(&mut self, world: &mut World, env: &ClickEnv, out: &mut Vec<ClickAction>) {
        let Some(stack) = world.inventory.held() else {
            return;
        };
        let kind = use_kind(stack.item, stack.damage);
        let infinite = stack.enchantment_level(ENCHANTMENT_INFINITY) > 0;
        out.push(ClickAction::UseItem {
            stack: Some(stack.clone()),
        });
        match kind {
            UseKind::Sword => self.start_use(world, CONTINUOUS_USE),
            UseKind::Food { always } => {
                if (always || env.food < FOOD_FULL) && !env.creative {
                    self.start_use(world, FINITE_USE);
                }
            }
            UseKind::Drink => self.start_use(world, FINITE_USE),
            UseKind::Bow => {
                if env.creative || infinite || world.inventory.has_item(ITEM_ARROW) {
                    self.start_use(world, CONTINUOUS_USE);
                }
            }
            UseKind::Throw => {
                if !env.creative {
                    self.take_one(world);
                }
            }
            UseKind::Rod => out.push(ClickAction::Swing),
            UseKind::Bucket { holds } => self.use_bucket(world, env, holds, out),
            UseKind::Boat => self.use_boat(world, env),
            UseKind::GlassBottle => self.fill_bottle(world, env),
            UseKind::EmptyMap => self.use_empty_map(world),
            UseKind::LilyPad => self.use_lily_pad(world, env, out),
            UseKind::Nothing => {}
        }
    }

    fn use_empty_map(&mut self, world: &mut World) {
        let map = ItemStack::new(ITEM_FILLED_MAP, 1, self.next_map_id);
        self.next_map_id = self.next_map_id.wrapping_add(1);
        let last = world.inventory.held_mut().is_none_or(|stack| {
            stack.count = stack.count.saturating_sub(1);
            stack.count == 0
        });
        if last {
            let slot = HOTBAR_START + usize::from(world.inventory.selected());
            world.inventory.set_slot(slot, Some(map));
        } else {
            add_to_inventory(world, map, MAX_STACK);
        }
    }

    fn use_lily_pad(&mut self, world: &mut World, env: &ClickEnv, out: &mut Vec<ClickAction>) {
        let Some((cell, _)) = use_trace(world, env, BOAT_REACH, TraceMode::Liquids) else {
            return;
        };
        let state = world.block(cell[0], cell[1], cell[2]);
        let above = [cell[0], cell[1] + 1, cell[2]];
        if (env.adventure && !self.may_place_on(world, cell))
            || !is_water(state.id())
            || state.meta() != 0
            || world.block(above[0], above[1], above[2]).id() != 0
        {
            return;
        }
        world.set_block(above[0], above[1], above[2], BlockState::new(LILY_PAD, 0));
        out.push(ClickAction::Changed { block: above });
        if !env.creative {
            self.take_one(world);
        }
    }

    fn interact(&mut self, world: &mut World, id: i32, entity: &Entity, env: &ClickEnv) -> bool {
        let held = world.inventory.held().map(|stack| stack.item);
        match entity.kind {
            EntityKind::Object {
                kind: OBJECT_BOAT | OBJECT_ITEM_FRAME,
                ..
            } => true,
            EntityKind::Object {
                kind: OBJECT_MINECART,
                data,
            } => {
                if data == MINECART_FURNACE && held == Some(ITEM_COAL) && !env.creative {
                    self.take_one(world);
                }
                if MINECARTS_WITHOUT_USE.contains(&data) {
                    return false;
                }
                data != MINECART_EMPTY
                    || world
                        .entities
                        .rider_of(id)
                        .is_none_or(|(_, rider)| matches!(rider.kind, EntityKind::Player { .. }))
            }
            EntityKind::Mob { kind }
                if held == Some(ITEM_SPAWN_EGG) && AGEABLE_MOBS.contains(&kind) =>
            {
                true
            }
            EntityKind::Mob { kind } => {
                let absorbed = match kind {
                    MOB_VILLAGER => !entity.is_baby() && !env.sneaking,
                    MOB_HORSE
                        if held == Some(ITEM_LEAD) && self.leash(world, id, entity, kind, env) =>
                    {
                        true
                    }
                    MOB_HORSE => self.interact_horse(world, id, entity, held, env),
                    _ => self.interact_mob(world, id, entity, kind, held, env),
                };
                absorbed || self.name_tag(world, id, env)
            }
            _ => false,
        }
    }

    fn name_tag(&mut self, world: &mut World, id: i32, env: &ClickEnv) -> bool {
        let Some(name) = world
            .inventory
            .held()
            .filter(|stack| stack.item == ITEM_NAME_TAG)
            .and_then(display_name)
        else {
            return false;
        };
        world
            .entities
            .apply_meta(id, META_CUSTOM_NAME as u8, MetaValue::Text(name));
        world
            .entities
            .apply_meta(id, META_ALWAYS_NAME as u8, MetaValue::Int(1));
        if !env.creative {
            self.take_one(world);
        }
        true
    }

    fn interact_horse(
        &mut self,
        world: &mut World,
        id: i32,
        entity: &Entity,
        held: Option<u16>,
        env: &ClickEnv,
    ) -> bool {
        let flags = entity.meta_int(HORSE_FLAGS_META);
        let variant = entity.meta_int(HORSE_TYPE_META);
        let tame = flags & HORSE_TAMED != 0;
        let undead = matches!(variant, HORSE_ZOMBIE | HORSE_SKELETON);
        let adult = !entity.is_baby();
        if !tame && undead {
            return false;
        }
        if tame && adult && env.sneaking {
            return true;
        }
        if adult && world.entities.rider_of(id).is_some() {
            return false;
        }
        if let Some(item) = held {
            if variant == HORSE_PLAIN && HORSE_ARMOURS.contains(&item) {
                return true;
            }
            let mut consumed = false;
            if !undead {
                let (heal, growth, temper) = horse_food(item);
                if tame
                    && entity.meta_int(AGE_META) == 0
                    && matches!(item, ITEM_GOLDEN_CARROT | ITEM_GOLDEN_APPLE)
                {
                    consumed = true;
                    if !self.in_love(id) {
                        self.love.push((id, LOVE_TICKS));
                    }
                }
                if heal > 0.0 && entity.max_health.is_some_and(|max| entity.health() < max) {
                    consumed = true;
                }
                if !adult && growth > 0 {
                    consumed = true;
                }
                if temper > 0 && (consumed || !tame) {
                    consumed = true;
                }
            }
            if !tame && !consumed {
                self.name_tag(world, id, env);
                return true;
            }
            if !consumed
                && matches!(variant, HORSE_DONKEY | HORSE_MULE)
                && flags & HORSE_CHESTED == 0
                && item == ITEM_CHEST
            {
                consumed = true;
            }
            if !consumed && adult && flags & HORSE_SADDLED == 0 && item == ITEM_SADDLE {
                return true;
            }
            if consumed {
                if !env.creative {
                    self.take_one(world);
                }
                return true;
            }
        }
        if !adult {
            return false;
        }
        if !self.name_tag(world, id, env) {
            self.turn = Some([entity.smooth.yaw, entity.smooth.pitch]);
        }
        true
    }

    fn interact_mob(
        &mut self,
        world: &mut World,
        id: i32,
        entity: &Entity,
        kind: u8,
        held: Option<u16>,
        env: &ClickEnv,
    ) -> bool {
        if matches!(kind, MOB_COW | MOB_MOOSHROOM) && !entity.is_baby() {
            if kind == MOB_MOOSHROOM && held == Some(ITEM_BOWL) && self.fill_bowl(world, env) {
                return true;
            }
            if held == Some(ITEM_BUCKET) && !env.creative {
                self.fill_bucket(world, ITEM_MILK_BUCKET);
                return true;
            }
        }
        match held {
            Some(ITEM_LEAD) => self.leash(world, id, entity, kind, env),
            Some(ITEM_DYE) if kind == MOB_SHEEP => self.dye_sheep(world, id, entity, env),
            Some(ITEM_SHEARS) if kind == MOB_SHEEP => self.shear_sheep(world, entity, env),
            Some(ITEM_SADDLE) if kind == MOB_PIG => self.saddle_pig(world, id, entity, env),
            Some(ITEM_SHEARS) if kind == MOB_MOOSHROOM && entity.meta_int(AGE_META) >= 0 => {
                world.entities.remove(id);
                true
            }
            Some(item) if kind == MOB_WOLF && entity.meta_int(WOLF_META) & WOLF_TAMED != 0 => {
                self.tamed_wolf(world, id, entity, item, env)
            }
            Some(ITEM_BONE) if kind == MOB_WOLF => self.tame_wolf(world, entity, env),
            _ => self.breed(world, id, entity, kind, held, env),
        }
    }

    fn breed(
        &mut self,
        world: &mut World,
        id: i32,
        entity: &Entity,
        kind: u8,
        held: Option<u16>,
        env: &ClickEnv,
    ) -> bool {
        let Some(item) = held else {
            return false;
        };
        if !breeding_food(kind).contains(&item) {
            return false;
        }
        if entity.is_baby() {
            if !env.creative {
                self.take_one(world);
            }
            return true;
        }
        if entity.meta_int(AGE_META) != 0 || self.in_love(id) {
            return false;
        }
        self.love.push((id, LOVE_TICKS));
        if !env.creative {
            self.take_one(world);
        }
        true
    }

    fn in_love(&self, id: i32) -> bool {
        self.love.iter().any(|&(other, _)| other == id)
    }

    fn leash(
        &mut self,
        world: &mut World,
        id: i32,
        entity: &Entity,
        kind: u8,
        env: &ClickEnv,
    ) -> bool {
        let Some(own) = env.own_id else {
            return false;
        };
        if entity.leash == Some(own) {
            world.entities.attach(id, -1, false);
            return true;
        }
        if entity.leash.is_some() || !LEASHABLE_MOBS.contains(&kind) {
            return false;
        }
        let flags = entity.meta_int(WOLF_META);
        if kind == MOB_WOLF && flags & WOLF_ANGRY != 0 {
            return false;
        }
        if matches!(kind, MOB_WOLF | MOB_OCELOT)
            && flags & WOLF_TAMED != 0
            && (entity.owner.is_none() || entity.owner != env.own_uuid)
        {
            return false;
        }
        world.entities.attach(id, own, true);
        if !env.creative {
            self.take_one(world);
        }
        true
    }

    fn dye_sheep(&mut self, world: &mut World, id: i32, entity: &Entity, env: &ClickEnv) -> bool {
        let Some(dye) = world
            .inventory
            .held()
            .map(|stack| stack.damage.clamp(0, 15))
        else {
            return false;
        };
        let color = i32::from(15 - dye);
        let flags = entity.meta_int(SHEEP_META);
        if flags & SHEEP_SHEARED == 0 && flags & SHEEP_COLOR_MASK != color {
            let value = (flags & !SHEEP_COLOR_MASK) | color;
            world
                .entities
                .apply_meta(id, SHEEP_META as u8, MetaValue::Int(value));
            if !env.creative {
                self.take_one(world);
            }
        }
        true
    }

    fn shear_sheep(&mut self, world: &mut World, entity: &Entity, env: &ClickEnv) -> bool {
        let flags = entity.meta_int(SHEEP_META);
        if !entity.is_baby() && flags & SHEEP_SHEARED == 0 && !env.creative {
            self.wear_held(world, SHEARS_DURABILITY);
        }
        false
    }

    fn saddle_pig(&mut self, world: &mut World, id: i32, entity: &Entity, env: &ClickEnv) -> bool {
        let flags = entity.meta_int(PIG_META);
        if !entity.is_baby() && flags & PIG_SADDLED == 0 {
            world
                .entities
                .apply_meta(id, PIG_META as u8, MetaValue::Int(flags | PIG_SADDLED));
            if !env.creative {
                self.take_one(world);
            }
        }
        true
    }

    fn tame_wolf(&mut self, world: &mut World, entity: &Entity, env: &ClickEnv) -> bool {
        if entity.meta_int(WOLF_META) & (WOLF_TAMED | WOLF_ANGRY) != 0 {
            return false;
        }
        if !env.creative {
            self.take_one(world);
        }
        true
    }

    fn tamed_wolf(
        &mut self,
        world: &mut World,
        id: i32,
        entity: &Entity,
        item: u16,
        env: &ClickEnv,
    ) -> bool {
        if WOLF_FOODS.contains(&item) {
            if !env.creative {
                self.take_one(world);
            }
            return true;
        }
        if item != ITEM_DYE {
            return false;
        }
        let dye = world
            .inventory
            .held()
            .map_or(0, |stack| i32::from(stack.damage));
        let dye = if (0..=15).contains(&dye) { dye } else { 0 };
        let current = entity.meta_int(WOLF_COLLAR_META) & 15;
        if dye == current {
            return false;
        }
        world
            .entities
            .apply_meta(id, WOLF_COLLAR_META as u8, MetaValue::Int(dye));
        if !env.creative {
            self.take_one(world);
        }
        true
    }

    fn fill_bowl(&mut self, world: &mut World, env: &ClickEnv) -> bool {
        let stew = ItemStack::new(ITEM_MUSHROOM_STEW, 1, 0);
        if world.inventory.held().is_some_and(|stack| stack.count == 1) {
            let slot = HOTBAR_START + usize::from(world.inventory.selected());
            world.inventory.set_slot(slot, Some(stew));
            return true;
        }
        if !add_to_inventory(world, stew, 1) || env.creative {
            return false;
        }
        self.take_one(world);
        true
    }

    pub fn complete_use(&mut self, world: &mut World, creative: bool) {
        if self.using.take().is_none() {
            return;
        }
        let Some(stack) = world.inventory.held() else {
            return;
        };
        let (item, kind) = (stack.item, use_kind(stack.item, stack.damage));
        let damage = stack.damage;
        let slot = HOTBAR_START + usize::from(world.inventory.selected());
        match kind {
            UseKind::Food { .. } => {
                self.particles.push(ClickParticle::ItemCrack {
                    item,
                    damage: crack_damage(item, damage),
                    count: FINISH_CRACKS,
                });
                self.take_one(world);
                if matches!(item, ITEM_MUSHROOM_STEW | ITEM_RABBIT_STEW) {
                    world
                        .inventory
                        .set_slot(slot, Some(ItemStack::new(ITEM_BOWL, 1, 0)));
                }
            }
            UseKind::Drink if !creative => {
                self.take_one(world);
                let empty = if item == ITEM_POTION {
                    ITEM_GLASS_BOTTLE
                } else {
                    ITEM_BUCKET
                };
                if world.inventory.held().is_none() {
                    world
                        .inventory
                        .set_slot(slot, Some(ItemStack::new(empty, 1, 0)));
                } else if item == ITEM_POTION {
                    add_to_inventory(world, ItemStack::new(empty, 1, 0), MAX_STACK);
                }
            }
            _ => {}
        }
    }

    fn use_bucket(
        &mut self,
        world: &mut World,
        env: &ClickEnv,
        holds: u16,
        out: &mut Vec<ClickAction>,
    ) {
        let mode = if holds == 0 {
            TraceMode::Liquids
        } else {
            TraceMode::Solid
        };
        let Some((cell, face)) = use_trace(world, env, ITEM_RAY_REACH, mode) else {
            return;
        };
        if env.adventure && !self.may_place_on(world, cell) {
            return;
        }
        if holds == 0 {
            let state = world.block(cell[0], cell[1], cell[2]);
            let filled = match state.id() {
                8 | 9 if state.meta() == 0 => ITEM_WATER_BUCKET,
                10 | 11 if state.meta() == 0 => ITEM_LAVA_BUCKET,
                _ => return,
            };
            world.set_block(cell[0], cell[1], cell[2], BlockState::AIR);
            out.push(ClickAction::Changed { block: cell });
            if !env.creative {
                self.fill_bucket(world, filled);
            }
            return;
        }
        let offset = FACE_STEPS[usize::from(face.min(5))];
        let at = [
            cell[0] + offset[0],
            cell[1] + offset[1],
            cell[2] + offset[2],
        ];
        let id = world.block(at[0], at[1], at[2]).id();
        if id != 0 && blocks_movement(id) {
            return;
        }
        world.set_block(at[0], at[1], at[2], BlockState::new(holds, 0));
        out.push(ClickAction::Changed { block: at });
        if !env.creative {
            let slot = HOTBAR_START + usize::from(world.inventory.selected());
            world
                .inventory
                .set_slot(slot, Some(ItemStack::new(ITEM_BUCKET, 1, 0)));
        }
    }

    fn fill_bucket(&mut self, world: &mut World, item: u16) {
        let filled = ItemStack::new(item, 1, 0);
        let slot = HOTBAR_START + usize::from(world.inventory.selected());
        let last = world.inventory.held_mut().is_none_or(|stack| {
            stack.count = stack.count.saturating_sub(1);
            stack.count == 0
        });
        if last {
            world.inventory.set_slot(slot, Some(filled));
            return;
        }
        add_to_inventory(world, filled, 1);
    }

    fn fill_bottle(&mut self, world: &mut World, env: &ClickEnv) {
        let Some((cell, _)) = use_trace(world, env, ITEM_RAY_REACH, TraceMode::Liquids) else {
            return;
        };
        if (env.adventure && !self.may_place_on(world, cell))
            || !is_water(world.block(cell[0], cell[1], cell[2]).id())
        {
            return;
        }
        self.fill_bucket(world, ITEM_POTION);
    }

    fn use_boat(&mut self, world: &mut World, env: &ClickEnv) {
        let Some((cell, _)) = use_trace(world, env, BOAT_REACH, TraceMode::Liquids) else {
            return;
        };
        let base = if world.block(cell[0], cell[1], cell[2]).id() == SNOW_LAYER {
            cell[1] - 1
        } else {
            cell[1]
        };
        let hull = entity_box(
            f64::from(cell[0]) + 0.5,
            f64::from(base) + 1.0,
            f64::from(cell[2]) + 0.5,
            BOAT_WIDTH,
            BOAT_HEIGHT,
        )
        .contract(0.1, 0.1, 0.1);
        if world_collides(world, &hull) {
            return;
        }
        if !env.creative {
            self.take_one(world);
        }
    }

    fn wear_for_block(&mut self, world: &mut World, block: u16) {
        let Some(item) = world.inventory.held().map(|stack| stack.item) else {
            return;
        };
        let wear = if item == ITEM_SHEARS {
            u16::from(SHEARS_WEAR_BLOCKS.contains(&block))
        } else if hardness(block).is_some_and(|hardness| hardness != 0.0) {
            tool_wear(item)
        } else {
            0
        };
        if wear > 0 {
            self.wear_held_by(world, max_damage(item) as i16, wear as i16);
        }
    }

    fn wear_held(&mut self, world: &mut World, durability: i16) {
        self.wear_held_by(world, durability, 1);
    }

    fn wear_held_by(&mut self, world: &mut World, durability: i16, amount: i16) {
        let mut cracked = None;
        let rng = &mut self.rng;
        let broke = world.inventory.held_mut().is_some_and(|stack| {
            let level = stack.enchantment_level(ENCHANTMENT_UNBREAKING);
            let amount = unbroken_wear(amount, level, |bound| next_below(rng, bound));
            if amount == 0 {
                return false;
            }
            stack.damage = stack.damage.saturating_add(amount);
            if stack.damage <= durability {
                return false;
            }
            cracked = Some(stack.item);
            stack.count = stack.count.saturating_sub(1);
            stack.damage = 0;
            stack.count == 0
        });
        if let Some(item) = cracked {
            self.sounds.push(ClickSound::ToolBroke);
            self.particles.push(ClickParticle::ItemCrack {
                item,
                damage: 0,
                count: BREAK_CRACKS,
            });
        }
        if broke {
            world.inventory.clear_held();
        }
    }

    fn take_one(&mut self, world: &mut World) {
        let empty = world.inventory.held_mut().is_some_and(|stack| {
            stack.count = stack.count.saturating_sub(1);
            stack.count == 0
        });
        if empty {
            world.inventory.clear_held();
        }
    }

    fn start_use(&mut self, world: &World, count: i32) {
        self.using = world.inventory.held_identity().map(|(slot, stamp)| Using {
            slot,
            stamp,
            count,
            max: count,
        });
        self.use_slot = self.using.map(|using| using.slot);
    }

    fn stop_using(&mut self, world: &mut World, creative: bool) {
        let Some(using) = self.using.take() else {
            return;
        };
        let Some(stack) = world.inventory.held() else {
            return;
        };
        if use_kind(stack.item, stack.damage) != UseKind::Bow
            || !bow_releases_arrow(CONTINUOUS_USE - using.count)
        {
            return;
        }
        let infinite = creative || stack.enchantment_level(ENCHANTMENT_INFINITY) > 0;
        if !infinite && !world.inventory.has_item(ITEM_ARROW) {
            return;
        }
        if !creative {
            self.wear_held(world, BOW_DURABILITY);
        }
        if !infinite {
            world.inventory.consume_item(ITEM_ARROW);
        }
    }

    fn update_use(&mut self, world: &World) {
        let Some(using) = &mut self.using else {
            return;
        };
        if world.inventory.held_identity() == Some((using.slot, using.stamp)) {
            if (0..=USE_SOUND_COUNT).contains(&using.count) && using.count % USE_SOUND_INTERVAL == 0
            {
                match world
                    .inventory
                    .held()
                    .map(|stack| (stack.item, stack.damage, use_kind(stack.item, stack.damage)))
                {
                    Some((item, damage, UseKind::Food { .. })) => {
                        self.sounds.push(ClickSound::Eat);
                        self.particles.push(ClickParticle::ItemCrack {
                            item,
                            damage: crack_damage(item, damage),
                            count: USE_CRACKS,
                        });
                    }
                    Some((_, _, UseKind::Drink)) => self.sounds.push(ClickSound::Drink),
                    _ => {}
                }
            }
            using.count -= 1;
        } else {
            self.using = None;
        }
    }

    fn may_destroy(&mut self, world: &World, id: u16) -> bool {
        listed(&mut self.can_destroy, world, "CanDestroy", id)
    }

    fn may_place_on(&mut self, world: &World, block: [i32; 3]) -> bool {
        let id = world.block(block[0], block[1], block[2]).id();
        listed(&mut self.can_place_on, world, "CanPlaceOn", id)
    }

    fn hitting_position(&self, world: &World, block: [i32; 3]) -> bool {
        self.current == block && same_held_item(self.hit_item.as_ref(), world.inventory.held())
    }

    fn reset(&mut self, out: &mut Vec<ClickAction>) {
        if self.hitting {
            out.push(ClickAction::Dig {
                status: DigStatus::Abort,
                block: self.current,
                face: 0,
            });
            self.hitting = false;
            self.progress = 0.0;
        }
    }

    fn destroy(
        &mut self,
        world: &mut World,
        block: [i32; 3],
        creative: bool,
        out: &mut Vec<ClickAction>,
    ) {
        self.sounds.push(ClickSound::Broke {
            block,
            id: world.block(block[0], block[1], block[2]).id(),
        });
        let old = world.block(block[0], block[1], block[2]);
        let tool = world.inventory.held().cloned();
        if !creative {
            self.wear_for_block(world, old.id());
        }
        self.particles
            .push(ClickParticle::Broke { block, state: old });
        self.destroyed.push((block, old, tool));
        world.set_block(block[0], block[1], block[2], BlockState::AIR);
        out.push(ClickAction::Changed { block });
        self.current[1] = -1;
    }

    fn click_block(
        &mut self,
        world: &mut World,
        block: [i32; 3],
        face: u8,
        id: u16,
        env: &ClickEnv,
        out: &mut Vec<ClickAction>,
    ) -> bool {
        if env.adventure && !self.may_destroy(world, id) {
            return false;
        }
        if env.creative {
            out.push(ClickAction::Dig {
                status: DigStatus::Start,
                block,
                face,
            });
            if !holds_sword(world) {
                self.destroy(world, block, true, out);
            }
            self.delay = HIT_DELAY;
            return true;
        }
        if self.hitting && self.hitting_position(world, block) {
            return true;
        }
        let Some(damage) = damage_per_tick(world, id, env.on_ground, env.eye) else {
            return false;
        };
        if self.hitting {
            out.push(ClickAction::Dig {
                status: DigStatus::Abort,
                block: self.current,
                face,
            });
        }
        out.push(ClickAction::Dig {
            status: DigStatus::Start,
            block,
            face,
        });
        if damage >= 1.0 {
            self.destroy(world, block, env.creative, out);
        } else {
            self.hitting = true;
            self.current = block;
            self.hit_item = world.inventory.held().cloned();
            self.progress = 0.0;
            self.hit_sound_ticks = 0;
        }
        true
    }

    fn damage_block(
        &mut self,
        world: &mut World,
        block: [i32; 3],
        face: u8,
        id: u16,
        env: &ClickEnv,
        out: &mut Vec<ClickAction>,
    ) -> bool {
        if self.delay > 0 {
            self.delay -= 1;
            return true;
        }
        if env.creative {
            self.delay = HIT_DELAY;
            out.push(ClickAction::Dig {
                status: DigStatus::Start,
                block,
                face,
            });
            if !holds_sword(world) {
                self.destroy(world, block, true, out);
            }
            return true;
        }
        if !self.hitting_position(world, block) {
            return self.click_block(world, block, face, id, env, out);
        }
        if env.adventure && !self.may_destroy(world, id) {
            return false;
        }
        let Some(damage) = damage_per_tick(world, id, env.on_ground, env.eye) else {
            return false;
        };
        self.progress += damage;
        if self.hit_sound_ticks.is_multiple_of(HIT_SOUND_INTERVAL) {
            self.sounds.push(ClickSound::DigHit { block, id });
        }
        self.hit_sound_ticks = self.hit_sound_ticks.wrapping_add(1);
        if self.progress >= 1.0 {
            self.hitting = false;
            out.push(ClickAction::Dig {
                status: DigStatus::Finish,
                block,
                face,
            });
            self.destroy(world, block, env.creative, out);
            self.progress = 0.0;
            self.delay = HIT_DELAY;
        }
        true
    }
}

pub fn entity_box(x: f64, y: f64, z: f64, width: f32, height: f32) -> Aabb {
    let half = f64::from(width / 2.0);
    Aabb {
        min_x: x - half,
        min_y: y,
        min_z: z - half,
        max_x: x + half,
        max_y: y + f64::from(height),
        max_z: z + half,
    }
}

pub fn look_vector(yaw: f32, pitch: f32) -> Point {
    let turn = -yaw * DEGREES_TO_RADIANS - std::f32::consts::PI;
    let tilt = -pitch * DEGREES_TO_RADIANS;
    let turn_cos = cos(turn);
    let turn_sin = sin(turn);
    let flat = -cos(tilt);
    let rise = sin(tilt);
    [
        f64::from(turn_sin * flat),
        f64::from(rise),
        f64::from(turn_cos * flat),
    ]
}

pub fn distance(from: Point, to: Point) -> f64 {
    let dx = to[0] - from[0];
    let dy = to[1] - from[1];
    let dz = to[2] - from[2];
    f64::from((dx * dx + dy * dy + dz * dz).sqrt() as f32)
}

fn along(from: Point, direction: Point, length: f64) -> Point {
    [
        from[0] + direction[0] * length,
        from[1] + direction[1] * length,
        from[2] + direction[2] * length,
    ]
}

fn crossing(from: Point, to: Point, axis: usize, plane: f64) -> Option<Point> {
    let dx = to[0] - from[0];
    let dy = to[1] - from[1];
    let dz = to[2] - from[2];
    let delta = [dx, dy, dz][axis];
    if delta * delta < 1.0000000116860974e-7 {
        return None;
    }
    let t = (plane - from[axis]) / delta;
    (0.0..=1.0)
        .contains(&t)
        .then(|| [from[0] + dx * t, from[1] + dy * t, from[2] + dz * t])
}

pub fn intercept(bb: &Aabb, from: Point, to: Point) -> Option<Point> {
    intercept_face(bb, from, to).map(|(p, _)| p)
}

pub fn intercept_face(bb: &Aabb, from: Point, to: Point) -> Option<(Point, u8)> {
    let min = [bb.min_x, bb.min_y, bb.min_z];
    let max = [bb.max_x, bb.max_y, bb.max_z];
    let mut best: Option<(Point, u8, f64)> = None;
    for axis in 0..3 {
        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
        for (high, plane) in [min[axis], max[axis]].into_iter().enumerate() {
            let Some(p) = crossing(from, to, axis, plane) else {
                continue;
            };
            if p[a] < min[a] || p[a] > max[a] || p[b] < min[b] || p[b] > max[b] {
                continue;
            }
            let dx = p[0] - from[0];
            let dy = p[1] - from[1];
            let dz = p[2] - from[2];
            let d = dx * dx + dy * dy + dz * dz;
            if best.is_none_or(|(_, _, nearest)| d < nearest) {
                let face = FACES[axis][high];
                best = Some((p, face, d));
            }
        }
    }
    best.map(|(p, face, _)| (p, face))
}

fn gap_squared(bb: &Aabb, p: Point) -> f64 {
    let dx = (bb.min_x - p[0]).max(p[0] - bb.max_x).max(0.0);
    let dy = (bb.min_y - p[1]).max(p[1] - bb.max_y).max(0.0);
    let dz = (bb.min_z - p[2]).max(p[2] - bb.max_z).max(0.0);
    dx * dx + dy * dy + dz * dz
}

fn contains(bb: &Aabb, p: Point) -> bool {
    p[0] > bb.min_x
        && p[0] < bb.max_x
        && p[1] > bb.min_y
        && p[1] < bb.max_y
        && p[2] > bb.min_z
        && p[2] < bb.max_z
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TraceMode {
    Blocks,
    Liquids,
    Solid,
}

fn horse_food(item: u16) -> (f32, i32, i32) {
    match item {
        ITEM_WHEAT => (2.0, 20, 3),
        ITEM_SUGAR => (1.0, 30, 3),
        ITEM_HAY_BLOCK => (20.0, 180, 0),
        ITEM_APPLE => (3.0, 60, 3),
        ITEM_GOLDEN_CARROT => (4.0, 60, 5),
        ITEM_GOLDEN_APPLE => (10.0, 240, 10),
        _ => (0.0, 0, 0),
    }
}

fn listed(cache: &mut Option<(u64, Box<[u16]>)>, world: &World, field: &str, id: u16) -> bool {
    let Some(stack) = world.inventory.held() else {
        return false;
    };
    if stack.tag_hash == 0 {
        return false;
    }
    let ids = match cache {
        Some((hash, ids)) if *hash == stack.tag_hash => ids,
        _ => &cache.insert((stack.tag_hash, block_list(stack, field))).1,
    };
    ids.contains(&id)
}

pub fn adventure_outline(stack: &ItemStack, id: u16) -> bool {
    stack.tag_hash != 0
        && (block_list(stack, "CanDestroy").contains(&id)
            || block_list(stack, "CanPlaceOn").contains(&id))
}

fn block_list(stack: &ItemStack, field: &str) -> Box<[u16]> {
    let mut raw = stack.raw_tag.as_deref().unwrap_or_default();
    let Some(tag) = read_root(&mut raw).ok().flatten() else {
        return Box::default();
    };
    tag.get(field)
        .and_then(Nbt::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(Nbt::as_str)
        .filter_map(block_id)
        .collect()
}

fn clock_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0x9E37_79B9_7F4A_7C15, |d| d.as_nanos() as u64)
        | 1
}

fn next_below(state: &mut u64, bound: u32) -> u32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    ((x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32) % bound.max(1)
}

fn display_name(stack: &ItemStack) -> Option<String> {
    let mut raw = stack.raw_tag.as_deref()?;
    let tag = read_root(&mut raw).ok().flatten()?;
    tag.get("display")?.str("Name").map(str::to_owned)
}

fn breeding_food(kind: u8) -> &'static [u16] {
    match kind {
        MOB_COW | MOB_MOOSHROOM | MOB_SHEEP => &[ITEM_WHEAT],
        MOB_PIG => &[ITEM_CARROT],
        MOB_CHICKEN => &[ITEM_WHEAT_SEEDS, ITEM_PUMPKIN_SEEDS, ITEM_MELON_SEEDS],
        MOB_RABBIT => &[ITEM_CARROT, ITEM_GOLDEN_CARROT, ITEM_DANDELION],
        MOB_WOLF => WOLF_FOODS,
        MOB_OCELOT => &[ITEM_RAW_FISH],
        _ => &[],
    }
}

fn add_to_inventory(world: &mut World, stack: ItemStack, max: u8) -> bool {
    let order =
        || (HOTBAR_START..HOTBAR_START + usize::from(HOTBAR_SIZE)).chain(MAIN_START..HOTBAR_START);
    let merge = order().find(|&index| {
        world.inventory.slot(index).is_some_and(|other| {
            other.item == stack.item
                && other.damage == stack.damage
                && other.raw_tag.is_none()
                && other.count < max
        })
    });
    if let Some(slot) = merge.and_then(|index| world.inventory.slot_mut(index)) {
        slot.count += 1;
        return true;
    }
    match order().find(|&index| world.inventory.slot(index).is_none()) {
        Some(index) => world.inventory.set_slot(index, Some(stack)),
        None => false,
    }
}

fn holds_sword(world: &World) -> bool {
    world
        .inventory
        .held()
        .is_some_and(|stack| is_sword(stack.item))
}

fn is_posable_armor_stand(entity: &Entity) -> bool {
    matches!(
        entity.kind,
        EntityKind::Object {
            kind: OBJECT_ARMOR_STAND,
            ..
        }
    ) && entity.meta_int(ARMOR_STAND_FLAGS_META) & ARMOR_STAND_MARKER == 0
}

fn world_collides(world: &World, hull: &Aabb) -> bool {
    let mut boxes = Vec::new();
    for x in floor_double(hull.min_x)..=floor_double(hull.max_x) {
        for y in floor_double(hull.min_y)..=floor_double(hull.max_y) {
            for z in floor_double(hull.min_z)..=floor_double(hull.max_z) {
                let state = world.block(x, y, z);
                if state.id() != 0 {
                    collision_boxes(world, x, y, z, state, hull, &mut boxes);
                }
            }
        }
    }
    !boxes.is_empty()
}

fn has_collision(world: &World, cell: [i32; 3], state: BlockState) -> bool {
    let [x, y, z] = cell.map(f64::from);
    let mask = Aabb::new(x, y, z, x + 1.0, y + 1.0, z + 1.0);
    let mut boxes = Vec::new();
    collision_boxes(world, cell[0], cell[1], cell[2], state, &mask, &mut boxes);
    !boxes.is_empty()
}

fn use_trace(world: &World, env: &ClickEnv, reach: f64, mode: TraceMode) -> Option<([i32; 3], u8)> {
    let look = look_vector(env.yaw, env.pitch);
    let mut scratch = Vec::new();
    let trace = trace_blocks(
        world,
        env.eye,
        along(env.eye, look, reach),
        mode,
        &mut scratch,
    );
    trace.hit.map(|(_, block, face)| (block, face))
}

struct BlockTrace {
    hit: Option<(Point, [i32; 3], u8)>,
    passed: Option<Point>,
}

fn target_boxes(
    world: &World,
    cell: [i32; 3],
    state: BlockState,
    for_ray: bool,
    boxes: &mut Vec<Aabb>,
) {
    boxes.clear();
    if !selection_boxes(world, cell[0], cell[1], cell[2], state, for_ray, boxes) {
        let [x, y, z] = cell.map(f64::from);
        let mask = Aabb::new(x - 1.0, y - 1.0, z - 1.0, x + 2.0, y + 2.0, z + 2.0);
        collision_boxes(world, cell[0], cell[1], cell[2], state, &mask, boxes);
    }
}

pub fn outline_box(world: &World, block: [i32; 3], scratch: &mut Vec<Aabb>) -> Option<Aabb> {
    let state = world.block(block[0], block[1], block[2]);
    if state.id() == 0 {
        return None;
    }
    target_boxes(world, block, state, false, scratch);
    scratch.iter().copied().reduce(|a, b| Aabb {
        min_x: a.min_x.min(b.min_x),
        min_y: a.min_y.min(b.min_y),
        min_z: a.min_z.min(b.min_z),
        max_x: a.max_x.max(b.max_x),
        max_y: a.max_y.max(b.max_y),
        max_z: a.max_z.max(b.max_z),
    })
}

pub fn eye_medium(world: &World, eye: Point) -> Medium {
    let [x, y, z] = eye.map(floor_double);
    let state = world.block(x, y, z);
    let id = state.id();
    let medium = if is_water(id) {
        Medium::Water
    } else if is_lava(id) {
        Medium::Lava
    } else {
        return Medium::Air;
    };
    let level = if state.meta() >= 8 { 0 } else { state.meta() };
    let height = f32::from(level + 1) / 9.0f32 - 0.11111111f32;
    if eye[1] < f64::from((y + 1) as f32 - height) {
        medium
    } else {
        Medium::Air
    }
}

fn hit_block(
    world: &World,
    cell: [i32; 3],
    from: Point,
    to: Point,
    mode: TraceMode,
    boxes: &mut Vec<Aabb>,
) -> Result<Option<(Point, u8)>, ()> {
    let state = world.block(cell[0], cell[1], cell[2]);
    let id = state.id();
    if id == 0 || id == FIRE {
        return Err(());
    }
    let origin = [f64::from(cell[0]), f64::from(cell[1]), f64::from(cell[2])];
    if is_water(id) || is_lava(id) {
        if mode != TraceMode::Liquids || state.meta() != 0 {
            return Err(());
        }
        boxes.clear();
        boxes.push(Aabb::new(
            origin[0],
            origin[1],
            origin[2],
            origin[0] + 1.0,
            origin[1] + 1.0,
            origin[2] + 1.0,
        ));
    } else {
        target_boxes(world, cell, state, true, boxes);
        if mode == TraceMode::Solid && !has_collision(world, cell, state) {
            return Err(());
        }
    }
    let local = |p: Point| [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
    let (a, b) = (local(from), local(to));
    let mut best: Option<(Point, u8, f64)> = None;
    for bb in boxes.iter() {
        let Some((p, face)) = intercept_face(&bb.offset(-origin[0], -origin[1], -origin[2]), a, b)
        else {
            continue;
        };
        let d = (p[0] - a[0]) * (p[0] - a[0])
            + (p[1] - a[1]) * (p[1] - a[1])
            + (p[2] - a[2]) * (p[2] - a[2]);
        if best.is_none_or(|(_, _, nearest)| d < nearest) {
            best = Some((p, face, d));
        }
    }
    Ok(best.map(|(p, face, _)| ([p[0] + origin[0], p[1] + origin[1], p[2] + origin[2]], face)))
}

fn trace_blocks(
    world: &World,
    from: Point,
    to: Point,
    mode: TraceMode,
    boxes: &mut Vec<Aabb>,
) -> BlockTrace {
    let mut trace = BlockTrace {
        hit: None,
        passed: None,
    };
    if from.iter().chain(&to).any(|v| v.is_nan()) {
        return trace;
    }
    let goal = to.map(floor_double);
    let mut cell = from.map(floor_double);
    let mut at = from;
    if let Ok(Some((pos, face))) = hit_block(world, cell, at, to, mode, boxes) {
        trace.hit = Some((pos, cell, face));
        return trace;
    }
    for _ in 0..MAX_CELL_STEPS {
        if at.iter().any(|v| v.is_nan()) {
            trace.passed = None;
            return trace;
        }
        if cell == goal {
            return trace;
        }
        let delta = [to[0] - at[0], to[1] - at[1], to[2] - at[2]];
        let mut plane = [0.0f64; 3];
        let mut t = [999.0f64; 3];
        for axis in 0..3 {
            if goal[axis] == cell[axis] {
                continue;
            }
            let step = if goal[axis] > cell[axis] { 1.0 } else { 0.0 };
            plane[axis] = f64::from(cell[axis]) + step;
            t[axis] = (plane[axis] - at[axis]) / delta[axis];
            if t[axis] == 0.0 {
                t[axis] = -1.0e-4;
            }
        }
        let axis = if t[0] < t[1] && t[0] < t[2] {
            0
        } else if t[1] < t[2] {
            1
        } else {
            2
        };
        let scale = t[axis];
        at = [
            at[0] + delta[0] * scale,
            at[1] + delta[1] * scale,
            at[2] + delta[2] * scale,
        ];
        at[axis] = plane[axis];
        let backwards = goal[axis] < cell[axis];
        cell = at.map(floor_double);
        if backwards {
            cell[axis] -= 1;
        }
        match hit_block(world, cell, at, to, mode, boxes) {
            Ok(Some((pos, face))) => {
                trace.hit = Some((pos, cell, face));
                return trace;
            }
            Ok(None) => {}
            Err(()) => trace.passed = Some(at),
        }
    }
    trace
}

pub(crate) fn trace_any_block_hit(
    world: &World,
    from: Point,
    to: Point,
    scratch: &mut Vec<Aabb>,
) -> bool {
    trace_any_block_point(world, from, to, scratch).is_some()
}

pub fn trace_any_block_point(
    world: &World,
    from: Point,
    to: Point,
    scratch: &mut Vec<Aabb>,
) -> Option<Point> {
    trace_blocks(world, from, to, TraceMode::Blocks, scratch)
        .hit
        .map(|(pos, _, _)| pos)
}

pub(crate) fn trace_block_hit(
    world: &World,
    from: Point,
    to: Point,
    scratch: &mut Vec<Aabb>,
) -> Option<(Point, [i32; 3])> {
    trace_blocks(world, from, to, TraceMode::Solid, scratch)
        .hit
        .map(|(pos, block, _)| (pos, block))
}

pub fn pick(
    world: &World,
    eye: Point,
    yaw: f32,
    pitch: f32,
    creative: bool,
    targets: impl IntoIterator<Item = Target>,
    scratch: &mut Vec<Aabb>,
) -> Pick {
    let look = look_vector(yaw, pitch);
    let block_reach = if creative {
        CREATIVE_BLOCK_REACH
    } else {
        SURVIVAL_BLOCK_REACH
    };
    let trace = trace_blocks(
        world,
        eye,
        along(eye, look, block_reach),
        TraceMode::Blocks,
        scratch,
    );
    let behind = match (trace.hit, trace.passed) {
        (Some((pos, block, face)), _) => Pick::Block { pos, block, face },
        (None, Some(pos)) => Pick::Miss { pos },
        (None, None) => Pick::None,
    };
    let reach = if creative {
        CREATIVE_ENTITY_REACH
    } else {
        block_reach
    };
    let limit = match behind {
        Pick::Block { pos, .. } | Pick::Miss { pos } => distance(eye, pos),
        _ => reach,
    };
    let end = along(eye, look, reach);
    let far = (reach + 1.0) * (reach + 1.0);
    let mut nearest = limit;
    let mut best: Option<(Target, Point)> = None;
    for target in targets {
        let border = f64::from(target.border);
        let bb = target.bb.expand(border, border, border);
        if gap_squared(&bb, eye) > far {
            continue;
        }
        let hit = intercept(&bb, eye, end);
        if contains(&bb, eye) {
            if nearest >= 0.0 {
                best = Some((target, hit.unwrap_or(eye)));
                nearest = 0.0;
            }
        } else if let Some(pos) = hit {
            let d = distance(eye, pos);
            if target.vehicle {
                if nearest == 0.0 {
                    best = Some((target, pos));
                }
            } else if d < nearest || nearest == 0.0 {
                best = Some((target, pos));
                nearest = d;
            }
        }
    }
    let Some((target, pos)) = best else {
        return behind;
    };
    if !creative && distance(eye, pos) > SURVIVAL_ENTITY_REACH {
        return Pick::Miss { pos };
    }
    if nearest < limit || behind == Pick::None {
        Pick::Entity {
            id: target.id,
            pos,
            origin: target.origin,
            player: target.player,
        }
    } else {
        behind
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod sound_tests {
    use mako_world::{Column, ColumnPos, Section};

    use super::*;

    const DIRT: u16 = 3;
    const BLOCK: [i32; 3] = [1, 60, 1];

    fn world_with(id: u16) -> World {
        let mut world = World::new();
        let mut column = Column::empty();
        column.sections[3]
            .get_or_insert_with(Section::empty)
            .set(1, 12, 1, BlockState::new(id, 0));
        world.insert_column(ColumnPos { x: 0, z: 0 }, column);
        world
    }

    fn aim() -> Pick {
        Pick::Block {
            pos: [1.5, 60.5, 1.0],
            block: BLOCK,
            face: 1,
        }
    }

    fn env(creative: bool) -> ClickEnv<'static> {
        ClickEnv {
            creative,
            on_ground: true,
            eye: [0.0, 62.0, 0.0],
            food: 20,
            player_box: Aabb::new(10.0, 70.0, 10.0, 11.0, 72.0, 11.0),
            blockers: &[],
            sneaking: false,
            yaw: 0.0,
            pitch: 0.0,
            adventure: false,
            spectator: false,
            local: false,
            own_id: None,
            own_uuid: None,
        }
    }

    fn hold_ticks(
        clicker: &mut Clicker,
        world: &mut World,
        creative: bool,
        ticks: usize,
    ) -> Vec<(usize, ClickSound)> {
        let mut out = Vec::new();
        let mut heard = Vec::new();
        for n in 0..ticks {
            let input = ClickInput {
                clicks: u32::from(n == 0),
                held: true,
                ..ClickInput::default()
            };
            clicker.tick(world, &aim(), input, &env(creative), &mut out);
            out.clear();
            heard.extend(clicker.drain_sounds().map(|sound| (n, sound)));
        }
        heard
    }

    fn hold_can_destroy(world: &mut World, blocks: &[&str]) {
        hold_listed(world, ItemStack::new(280, 1, 0), "CanDestroy", blocks);
    }

    fn hold_listed(world: &mut World, mut stack: ItemStack, field: &str, blocks: &[&str]) {
        let list = blocks
            .iter()
            .map(|b| Nbt::String((*b).to_owned()))
            .collect();
        let mut raw = Vec::new();
        mako_protocol::nbt::write_root(
            &mut raw,
            Some(&Nbt::Compound(vec![(field.to_owned(), Nbt::List(list))])),
        );
        stack.raw_tag = Some(raw.into_boxed_slice());
        stack.tag_hash = 7;
        world.inventory.set_slot(HOTBAR_START, Some(stack));
    }

    fn adventure_dig(world: &mut World, ticks: usize) -> usize {
        let mut clicker = Clicker::default();
        let mut out = Vec::new();
        let env = ClickEnv {
            adventure: true,
            ..env(false)
        };
        let mut digs = 0;
        for n in 0..ticks {
            let input = ClickInput {
                clicks: u32::from(n == 0),
                held: true,
                ..ClickInput::default()
            };
            clicker.tick(world, &aim(), input, &env, &mut out);
            digs += out
                .drain(..)
                .filter(|action| matches!(action, ClickAction::Dig { .. }))
                .count();
        }
        digs
    }

    #[test]
    fn a_spectator_left_click_on_a_block_only_swings() {
        let mut world = world_with(DIRT);
        let mut clicker = Clicker::default();
        let env = ClickEnv {
            spectator: true,
            ..env(false)
        };
        let mut out = Vec::new();
        for n in 0..10 {
            let input = ClickInput {
                clicks: u32::from(n == 0),
                held: n < 5,
                ..ClickInput::default()
            };
            clicker.tick(&mut world, &aim(), input, &env, &mut out);
        }
        assert_eq!(out, vec![ClickAction::Swing]);
        assert_eq!(world.block(1, 60, 1).id(), DIRT);
    }

    #[test]
    fn a_tool_breaking_on_a_block_plays_the_tool_break_sound() {
        let mut world = world_with(35);
        assert!(world.inventory.set_slot(
            HOTBAR_START,
            Some(ItemStack::new(359, 1, max_damage(359) as i16))
        ));
        let mut clicker = Clicker::default();
        let heard = hold_ticks(&mut clicker, &mut world, false, 30);
        let broke = heard
            .iter()
            .position(|(_, sound)| matches!(sound, ClickSound::Broke { .. }))
            .expect("wool never broke");
        assert_eq!(heard[broke + 1].0, heard[broke].0);
        assert_eq!(heard[broke + 1].1, ClickSound::ToolBroke);
        assert!(world.inventory.held().is_none());
    }

    #[test]
    fn adventure_mode_digs_only_blocks_the_held_item_can_destroy() {
        let mut world = world_with(DIRT);
        assert_eq!(adventure_dig(&mut world, 24), 0);
        assert_eq!(world.block(1, 60, 1).id(), DIRT);

        hold_can_destroy(&mut world, &["minecraft:stone"]);
        assert_eq!(adventure_dig(&mut world, 24), 0);
        assert_eq!(world.block(1, 60, 1).id(), DIRT);

        hold_can_destroy(&mut world, &["minecraft:sand", "dirt"]);
        assert_eq!(adventure_dig(&mut world, 24), 2);
        assert_eq!(world.block(1, 60, 1).id(), 0);
    }

    #[test]
    fn switching_to_adventure_mid_dig_stops_the_dig() {
        let mut world = world_with(DIRT);
        let mut clicker = Clicker::default();
        let mut out = Vec::new();
        for n in 0..5 {
            let input = ClickInput {
                clicks: u32::from(n == 0),
                held: true,
                ..ClickInput::default()
            };
            clicker.tick(&mut world, &aim(), input, &env(false), &mut out);
        }
        out.clear();
        let adventure = ClickEnv {
            adventure: true,
            ..env(false)
        };
        let input = ClickInput {
            held: true,
            ..ClickInput::default()
        };
        for _ in 0..30 {
            clicker.tick(&mut world, &aim(), input, &adventure, &mut out);
        }
        assert!(
            !out.iter().any(|action| matches!(
                action,
                ClickAction::Changed { .. }
                    | ClickAction::Dig {
                        status: DigStatus::Finish,
                        ..
                    }
            )),
            "{out:?}"
        );
        assert_eq!(world.block(1, 60, 1).id(), DIRT);
    }

    #[test]
    fn digging_plays_a_hit_every_four_ticks_then_the_break() {
        let mut world = world_with(DIRT);
        let mut clicker = Clicker::default();
        let heard = hold_ticks(&mut clicker, &mut world, false, 24);
        let hits: Vec<usize> = heard
            .iter()
            .filter(|(_, s)| matches!(s, ClickSound::DigHit { id: DIRT, .. }))
            .map(|(tick, _)| *tick)
            .collect();
        assert_eq!(hits.len(), 4);
        assert!(hits.windows(2).all(|w| w[1] - w[0] == 4), "{hits:?}");
        let (tick, last) = heard.last().unwrap();
        assert_eq!(
            *last,
            ClickSound::Broke {
                block: BLOCK,
                id: DIRT
            }
        );
        assert!(*tick > hits[3]);
        assert_eq!(world.block(1, 60, 1).id(), 0);
    }

    #[test]
    fn the_crack_grows_while_digging_and_ends_with_the_dig() {
        let mut world = world_with(DIRT);
        let mut clicker = Clicker::default();
        assert_eq!(clicker.crack(), None);
        let mut out = Vec::new();
        let mut stages = Vec::new();
        for n in 0..24 {
            let input = ClickInput {
                clicks: u32::from(n == 0),
                held: true,
                ..ClickInput::default()
            };
            clicker.tick(&mut world, &aim(), input, &env(false), &mut out);
            out.clear();
            if let Some((block, stage)) = clicker.crack() {
                assert_eq!(block, BLOCK);
                stages.push(stage);
            }
        }
        assert!(stages.len() > 3);
        assert!(stages.windows(2).all(|w| w[0] <= w[1]), "{stages:?}");
        assert!(stages.iter().all(|stage| *stage <= 9));
        assert_eq!(world.block(1, 60, 1).id(), 0);
        assert_eq!(clicker.crack(), None);
    }

    #[test]
    fn the_crack_is_removed_when_the_dig_is_aborted() {
        let mut world = world_with(DIRT);
        let mut clicker = Clicker::default();
        let mut out = Vec::new();
        for n in 0..8 {
            let input = ClickInput {
                clicks: u32::from(n == 0),
                held: true,
                ..ClickInput::default()
            };
            clicker.tick(&mut world, &aim(), input, &env(false), &mut out);
        }
        assert!(clicker.crack().is_some());
        clicker.tick(
            &mut world,
            &aim(),
            ClickInput::default(),
            &env(false),
            &mut out,
        );
        assert_eq!(clicker.crack(), None);
    }

    #[test]
    fn creative_break_plays_only_the_break_sound() {
        let mut world = world_with(DIRT);
        let mut clicker = Clicker::default();
        let heard = hold_ticks(&mut clicker, &mut world, true, 1);
        assert_eq!(
            heard,
            [(
                0,
                ClickSound::Broke {
                    block: BLOCK,
                    id: DIRT
                }
            )]
        );
    }

    #[test]
    fn a_finished_dig_reports_the_block_that_was_there() {
        let mut world = world_with(DIRT);
        let mut clicker = Clicker::default();
        hold_ticks(&mut clicker, &mut world, true, 1);
        let destroyed: Vec<_> = clicker.drain_destroyed().collect();
        assert_eq!(destroyed, [(BLOCK, BlockState::new(DIRT, 0), None)]);
        assert!(world.block(BLOCK[0], BLOCK[1], BLOCK[2]).is_air());
        assert_eq!(clicker.drain_destroyed().count(), 0);
    }

    fn stack(item: u16) -> ItemStack {
        ItemStack {
            item,
            count: 5,
            damage: 0,
            enchantments: Vec::new(),
            tag_hash: 0,
            raw_tag: None,
            dye: None,
            skull_owner: None,
        }
    }

    #[test]
    fn placing_a_block_plays_its_place_sound() {
        let mut world = world_with(DIRT);
        assert!(world.inventory.set_slot(36, Some(stack(1))));
        let mut clicker = Clicker::default();
        let mut out = Vec::new();
        let input = ClickInput {
            use_clicks: 1,
            ..ClickInput::default()
        };
        clicker.tick(&mut world, &aim(), input, &env(false), &mut out);
        let heard: Vec<ClickSound> = clicker.drain_sounds().collect();
        assert_eq!(
            heard,
            [ClickSound::Placed {
                block: [1, 61, 1],
                id: 1
            }]
        );
    }

    fn place_with(held: ItemStack, local: bool) -> (World, Vec<ClickAction>) {
        let mut world = world_with(DIRT);
        assert!(world.inventory.set_slot(36, Some(held)));
        let mut clicker = Clicker::default();
        let mut out = Vec::new();
        let input = ClickInput {
            use_clicks: 1,
            ..ClickInput::default()
        };
        let env = ClickEnv {
            local,
            ..env(false)
        };
        clicker.tick(&mut world, &aim(), input, &env, &mut out);
        (world, out)
    }

    #[test]
    fn placing_in_survival_takes_one_item_from_the_stack() {
        let mut held = stack(1);
        held.count = 3;
        let (world, out) = place_with(held, true);
        assert_eq!(world.block(1, 61, 1).id(), 1);
        assert_eq!(world.inventory.held().map(|s| s.count), Some(2));
        assert!(out.contains(&ClickAction::Changed { block: [1, 61, 1] }));
    }

    #[test]
    fn the_last_item_of_a_stack_empties_the_slot() {
        let mut held = stack(1);
        held.count = 1;
        let (world, _) = place_with(held, true);
        assert_eq!(world.block(1, 61, 1).id(), 1);
        assert!(world.inventory.held().is_none());
    }

    #[test]
    fn a_block_the_client_cannot_shape_is_kept_when_there_is_no_server_to_decide() {
        let mut sapling = stack(43);
        sapling.count = 1;
        let (world, _) = place_with(sapling.clone(), true);
        assert_eq!(world.block(1, 61, 1).id(), 0);
        assert_eq!(world.inventory.held().map(|s| s.count), Some(1));
        let (online, _) = place_with(sapling, false);
        assert!(online.inventory.held().is_none());
    }

    #[test]
    fn eating_and_drinking_tick_every_four_ticks_near_the_end() {
        for (item, expected) in [(260, ClickSound::Eat), (335, ClickSound::Drink)] {
            let mut world = world_with(DIRT);
            assert!(world.inventory.set_slot(36, Some(stack(item))));
            let mut clicker = Clicker::default();
            let mut out = Vec::new();
            let mut env = env(false);
            env.food = 10;
            let mut heard = Vec::new();
            for n in 0..40 {
                let input = ClickInput {
                    use_held: true,
                    use_clicks: u32::from(n == 0),
                    ..ClickInput::default()
                };
                clicker.tick(&mut world, &Pick::None, input, &env, &mut out);
                out.clear();
                heard.extend(clicker.drain_sounds().map(|sound| (n, sound)));
            }
            assert!(heard.iter().all(|(_, sound)| *sound == expected));
            assert_eq!(heard.len(), 7, "{heard:?}");
            assert!(heard.windows(2).all(|w| w[1].0 - w[0].0 == 4));
            let cracks: Vec<_> = clicker.drain_particles().collect();
            if item == 260 {
                assert_eq!(cracks.len(), 7);
                assert!(cracks.iter().all(|c| *c
                    == ClickParticle::ItemCrack {
                        item: 260,
                        damage: 0,
                        count: 5
                    }));
            } else {
                assert!(cracks.is_empty());
            }
        }
    }

    #[test]
    fn a_finished_meal_throws_sixteen_crumbs() {
        let mut world = world_with(DIRT);
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(322, 1, 1)))
        );
        let mut clicker = Clicker::default();
        let mut env = env(false);
        env.food = 10;
        let input = ClickInput {
            use_held: true,
            use_clicks: 1,
            ..ClickInput::default()
        };
        clicker.tick(&mut world, &Pick::None, input, &env, &mut Vec::new());
        clicker.drain_particles().for_each(drop);
        clicker.complete_use(&mut world, false);
        assert_eq!(
            clicker.drain_particles().collect::<Vec<_>>(),
            [ClickParticle::ItemCrack {
                item: 322,
                damage: 1,
                count: 16
            }]
        );
    }

    fn held_stack(world: &World) -> Option<(u16, u8, i16)> {
        world.inventory.held().map(|s| (s.item, s.count, s.damage))
    }

    fn right_click(world: &mut World, pick: &Pick, env: &ClickEnv) -> Vec<ClickAction> {
        let mut env = *env;
        env.eye = [0.5, 62.0, 0.5];
        let env = &env;
        let mut clicker = Clicker::default();
        let mut out = Vec::new();
        let input = ClickInput {
            use_clicks: 1,
            ..ClickInput::default()
        };
        clicker.tick(world, pick, input, env, &mut out);
        out
    }

    #[test]
    fn flint_and_steel_lights_fire_and_wears_out() {
        let mut world = world_with(DIRT);
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(259, 1, 10)))
        );
        let out = right_click(&mut world, &aim(), &env(false));
        assert_eq!(world.block(1, 61, 1), BlockState::new(51, 0));
        assert_eq!(held_stack(&world), Some((259, 1, 11)));
        assert!(matches!(out[0], ClickAction::UseOnBlock { .. }));
        assert!(out.contains(&ClickAction::Swing));
        assert!(!out.iter().any(|a| matches!(a, ClickAction::UseItem { .. })));

        let mut world = world_with(DIRT);
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(259, 1, 64)))
        );
        right_click(&mut world, &aim(), &env(false));
        assert_eq!(held_stack(&world), None);

        let mut world = world_with(DIRT);
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(259, 1, 10)))
        );
        right_click(&mut world, &aim(), &env(true));
        assert_eq!(held_stack(&world), Some((259, 1, 10)));
    }

    #[test]
    fn adventure_mode_places_nothing_but_still_sends_the_packets() {
        let mut world = world_with(DIRT);
        assert!(world.inventory.set_slot(36, Some(stack(1))));
        let mut env = env(false);
        env.adventure = true;
        let out = right_click(&mut world, &aim(), &env);
        assert_eq!(world.block(1, 61, 1), BlockState::AIR);
        assert_eq!(held_stack(&world), Some((1, 5, 0)));
        assert!(matches!(out[0], ClickAction::UseOnBlock { .. }));
        assert!(!out.contains(&ClickAction::Swing));
        assert!(matches!(out[1], ClickAction::UseItem { .. }));
    }

    #[test]
    fn adventure_mode_places_on_blocks_the_held_item_can_place_on() {
        let mut env = env(false);
        env.adventure = true;
        let mut world = world_with(DIRT);
        hold_listed(&mut world, stack(1), "CanPlaceOn", &["stone", "sand"]);
        let out = right_click(&mut world, &aim(), &env);
        assert_eq!(world.block(1, 61, 1), BlockState::AIR);
        assert!(!out.contains(&ClickAction::Swing));

        hold_listed(&mut world, stack(1), "CanPlaceOn", &["minecraft:dirt"]);
        let out = right_click(&mut world, &aim(), &env);
        assert_eq!(world.block(1, 61, 1).id(), 1);
        assert!(out.contains(&ClickAction::Swing));
    }

    #[test]
    fn adventure_can_place_on_checks_the_block_under_replaced_tall_grass() {
        let mut env = env(false);
        env.adventure = true;
        let grass = Pick::Block {
            pos: [1.5, 61.2, 1.5],
            block: [1, 61, 1],
            face: 1,
        };
        let mut world = world_with(DIRT);
        world.set_block(1, 61, 1, BlockState::new(31, 1));
        hold_listed(&mut world, stack(1), "CanPlaceOn", &["minecraft:tallgrass"]);
        let out = right_click(&mut world, &grass, &env);
        assert_eq!(world.block(1, 61, 1), BlockState::new(31, 1));
        assert!(!out.contains(&ClickAction::Swing));

        hold_listed(&mut world, stack(1), "CanPlaceOn", &["minecraft:dirt"]);
        let out = right_click(&mut world, &grass, &env);
        assert_eq!(world.block(1, 61, 1).id(), 1);
        assert!(out.contains(&ClickAction::Swing));
    }

    #[test]
    fn a_refused_placement_sends_no_block_packet() {
        let mut world = world_with(DIRT);
        assert!(world.inventory.set_slot(36, Some(stack(65))));
        let out = right_click(&mut world, &aim(), &env(false));
        assert!(
            out.iter()
                .all(|a| !matches!(a, ClickAction::UseOnBlock { .. }))
        );
        assert!(matches!(out[0], ClickAction::UseItem { .. }));
        assert_eq!(held_stack(&world), Some((65, 5, 0)));
    }

    #[test]
    fn a_door_changes_two_cells() {
        let mut world = world_with(DIRT);
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(324, 2, 0)))
        );
        let out = right_click(&mut world, &aim(), &env(false));
        assert_eq!(world.block(1, 61, 1).id(), 64);
        assert_eq!(world.block(1, 62, 1).id(), 64);
        assert_eq!(world.block(1, 62, 1).meta() & 8, 8);
        assert_eq!(held_stack(&world), Some((324, 1, 0)));
        let changed = out
            .iter()
            .filter(|a| matches!(a, ClickAction::Changed { .. }))
            .count();
        assert_eq!(changed, 2);
    }

    #[test]
    fn an_empty_bucket_takes_a_source_block() {
        let mut world = world_with(DIRT);
        world.set_block(0, 62, 2, BlockState::new(9, 0));
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(325, 1, 0)))
        );
        let out = right_click(&mut world, &Pick::None, &env(false));
        assert_eq!(world.block(0, 62, 2), BlockState::AIR);
        assert_eq!(held_stack(&world), Some((326, 1, 0)));
        assert!(out.contains(&ClickAction::Changed { block: [0, 62, 2] }));

        let mut world = world_with(DIRT);
        world.set_block(0, 62, 2, BlockState::new(9, 3));
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(325, 1, 0)))
        );
        right_click(&mut world, &Pick::None, &env(false));
        assert_eq!(world.block(0, 62, 2), BlockState::new(9, 3));
        assert_eq!(held_stack(&world), Some((325, 1, 0)));

        let mut world = world_with(DIRT);
        world.set_block(0, 62, 2, BlockState::new(11, 0));
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(325, 1, 0)))
        );
        right_click(&mut world, &Pick::None, &env(true));
        assert_eq!(world.block(0, 62, 2), BlockState::AIR);
        assert_eq!(held_stack(&world), Some((325, 1, 0)));
    }

    #[test]
    fn the_bucket_ray_reaches_five_blocks_in_survival() {
        let click_from = |eye_z: f64| {
            let mut world = world_with(DIRT);
            world.set_block(0, 62, 4, BlockState::new(9, 0));
            assert!(
                world
                    .inventory
                    .set_slot(36, Some(ItemStack::new(325, 1, 0)))
            );
            let env = ClickEnv {
                eye: [0.5, 62.5, eye_z],
                ..env(false)
            };
            let mut clicker = Clicker::default();
            let mut out = Vec::new();
            let input = ClickInput {
                use_clicks: 1,
                ..ClickInput::default()
            };
            clicker.tick(&mut world, &Pick::None, input, &env, &mut out);
            world
        };
        let near = click_from(-0.7);
        assert_eq!(near.block(0, 62, 4), BlockState::AIR);
        assert_eq!(held_stack(&near), Some((326, 1, 0)));
        let far = click_from(-1.3);
        assert_eq!(far.block(0, 62, 4), BlockState::new(9, 0));
        assert_eq!(held_stack(&far), Some((325, 1, 0)));
    }

    #[test]
    fn a_stack_of_buckets_puts_the_full_one_in_the_next_free_slot() {
        let mut world = world_with(DIRT);
        world.set_block(0, 62, 2, BlockState::new(9, 0));
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(325, 3, 0)))
        );
        assert!(world.inventory.set_slot(37, Some(ItemStack::new(1, 1, 0))));
        right_click(&mut world, &Pick::None, &env(false));
        assert_eq!(held_stack(&world), Some((325, 2, 0)));
        assert_eq!(
            world.inventory.slot(38).map(|s| (s.item, s.count)),
            Some((326, 1))
        );
    }

    #[test]
    fn a_full_bucket_empties_next_to_the_hit_face_and_ignores_liquids() {
        let mut world = world_with(DIRT);
        world.set_block(0, 62, 2, BlockState::new(1, 0));
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(326, 1, 0)))
        );
        let out = right_click(&mut world, &Pick::None, &env(false));
        assert_eq!(world.block(0, 62, 1), BlockState::new(8, 0));
        assert_eq!(held_stack(&world), Some((325, 1, 0)));
        assert!(out.contains(&ClickAction::Changed { block: [0, 62, 1] }));

        let mut world = world_with(DIRT);
        world.set_block(0, 62, 1, BlockState::new(9, 0));
        world.set_block(0, 62, 2, BlockState::new(1, 0));
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(327, 1, 0)))
        );
        right_click(&mut world, &Pick::None, &env(false));
        assert_eq!(world.block(0, 62, 1), BlockState::new(10, 0));

        let mut world = world_with(DIRT);
        world.set_block(0, 62, 1, BlockState::new(1, 0));
        world.set_block(0, 62, 2, BlockState::new(1, 0));
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(326, 1, 0)))
        );
        right_click(&mut world, &Pick::None, &env(false));
        assert_eq!(held_stack(&world), Some((325, 1, 0)));
        assert_eq!(world.block(0, 62, 0), BlockState::new(8, 0));
    }

    #[test]
    fn a_boat_needs_water_in_reach_and_room_above_it() {
        let mut world = world_with(DIRT);
        world.set_block(0, 62, 2, BlockState::new(9, 0));
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(333, 5, 0)))
        );
        right_click(&mut world, &Pick::None, &env(false));
        assert_eq!(held_stack(&world), Some((333, 4, 0)));

        let mut world = world_with(DIRT);
        world.set_block(0, 62, 2, BlockState::new(9, 0));
        world.set_block(0, 63, 2, BlockState::new(1, 0));
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(333, 5, 0)))
        );
        right_click(&mut world, &Pick::None, &env(false));
        assert_eq!(held_stack(&world), Some((333, 5, 0)));

        let mut world = world_with(DIRT);
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(333, 5, 0)))
        );
        right_click(&mut world, &Pick::None, &env(false));
        assert_eq!(held_stack(&world), Some((333, 5, 0)));

        let mut world = world_with(DIRT);
        world.set_block(0, 62, 2, BlockState::new(9, 0));
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(333, 5, 0)))
        );
        right_click(&mut world, &Pick::None, &env(true));
        assert_eq!(held_stack(&world), Some((333, 5, 0)));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod outline_tests {
    use mako_world::{Column, ColumnPos};

    use super::*;

    fn world() -> World {
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        world
    }

    #[test]
    fn outline_is_the_union_of_the_target_boxes() {
        let mut world = world();
        let mut scratch = Vec::new();
        assert!(outline_box(&world, [1, 60, 1], &mut scratch).is_none());
        world.set_block(1, 60, 1, BlockState::new(44, 8));
        let slab = outline_box(&world, [1, 60, 1], &mut scratch).unwrap();
        assert_eq!(slab, Aabb::new(1.0, 60.5, 1.0, 2.0, 61.0, 2.0));
        world.set_block(1, 60, 1, BlockState::new(53, 0));
        let stairs = outline_box(&world, [1, 60, 1], &mut scratch).unwrap();
        assert_eq!(stairs, Aabb::new(1.0, 60.0, 1.0, 2.0, 61.0, 2.0));
        world.set_block(1, 60, 1, BlockState::new(50, 5));
        let torch = outline_box(&world, [1, 60, 1], &mut scratch).unwrap();
        assert!(torch.max_y < 61.0 && torch.min_x > 1.0);
    }

    #[test]
    fn tripwire_hook_outline_sits_against_its_wall() {
        let mut world = world();
        let mut scratch = Vec::new();
        world.set_block(1, 60, 1, BlockState::new(131, 2));
        let hook = outline_box(&world, [1, 60, 1], &mut scratch).unwrap();
        assert_eq!(
            hook,
            Aabb::new(
                1.3125,
                60.0 + f64::from(0.2f32),
                1.625,
                1.6875,
                60.0 + f64::from(0.8f32),
                2.0
            )
        );
        world.set_block(1, 60, 1, BlockState::new(131, 3 | 4));
        let hook = outline_box(&world, [1, 60, 1], &mut scratch).unwrap();
        assert_eq!((hook.min_x, hook.max_x), (1.0, 1.375));
    }

    #[test]
    fn plants_and_flat_blocks_without_collision_are_targets() {
        let mut world = world();
        let mut scratch = Vec::new();
        for id in [
            6u16, 31, 32, 37, 38, 39, 40, 51, 55, 59, 70, 72, 83, 111, 132, 175,
        ] {
            world.set_block(1, 60, 1, BlockState::new(id, 0));
            assert!(
                outline_box(&world, [1, 60, 1], &mut scratch).is_some(),
                "block {id}"
            );
        }
    }

    #[test]
    fn portals_hooks_banners_and_unlit_redstone_torches_have_their_own_outlines() {
        let mut world = world();
        let mut scratch = Vec::new();
        let mut outline = |id: u16, meta: u8| {
            world.set_block(0, 60, 0, BlockState::new(id, meta));
            let b = outline_box(&world, [0, 60, 0], &mut scratch).unwrap();
            [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z]
        };
        assert_eq!(outline(90, 1), [0.0, 60.0, 0.375, 1.0, 61.0, 0.625]);
        assert_eq!(outline(90, 2), [0.375, 60.0, 0.0, 0.625, 61.0, 1.0]);
        let (low, high) = (f64::from(0.2f32), f64::from(0.8f32));
        assert_eq!(
            outline(131, 3),
            [0.0, 60.0 + low, 0.3125, 0.375, 60.0 + high, 0.6875]
        );
        assert_eq!(
            outline(131, 2),
            [0.3125, 60.0 + low, 0.625, 0.6875, 60.0 + high, 1.0]
        );
        assert_eq!(outline(176, 0), [0.25, 60.0, 0.25, 0.75, 61.0, 0.75]);
        assert_eq!(outline(177, 2), [0.0, 60.0, 0.875, 1.0, 60.78125, 1.0]);
        assert_eq!(outline(177, 5), [0.0, 60.0, 0.0, 0.125, 60.78125, 1.0]);
        assert_eq!(outline(75, 5), outline(76, 5));
        assert_eq!(outline(75, 1), outline(50, 1));
        assert_eq!(outline(119, 0), [0.0, 60.0, 0.0, 1.0, 60.0625, 1.0]);
    }

    #[test]
    fn the_ridden_vehicle_is_skipped_unless_the_eye_is_inside_it() {
        let mut world = world();
        let mut scratch = Vec::new();
        world.set_block(1, 59, 1, BlockState::new(1, 0));
        let boat = |vehicle| Target {
            id: 3,
            origin: [1.5, 60.0, 1.5],
            bb: entity_box(1.5, 60.0, 1.5, 1.5, 0.6),
            border: 0.1,
            player: false,
            vehicle,
        };
        let look_down = |world: &World, eye, vehicle, scratch: &mut Vec<Aabb>| {
            pick(world, eye, 0.0, 90.0, false, [boat(vehicle)], scratch)
        };
        let eye = [1.5, 61.6, 1.5];
        assert!(matches!(
            look_down(&world, eye, false, &mut scratch),
            Pick::Entity { id: 3, .. }
        ));
        assert!(matches!(
            look_down(&world, eye, true, &mut scratch),
            Pick::Block {
                block: [1, 59, 1],
                ..
            }
        ));
        assert!(matches!(
            look_down(&world, [1.5, 60.3, 1.5], true, &mut scratch),
            Pick::Entity { id: 3, .. }
        ));
    }

    #[test]
    fn the_pick_ray_hits_tall_grass_and_mushrooms() {
        let mut world = world();
        let mut scratch = Vec::new();
        for id in [31u16, 39, 175, 55] {
            world.set_block(1, 60, 1, BlockState::new(id, 1));
            let picked = pick(
                &world,
                [1.5, 61.6, 1.5],
                0.0,
                90.0,
                false,
                std::iter::empty(),
                &mut scratch,
            );
            assert!(
                matches!(
                    picked,
                    Pick::Block {
                        block: [1, 60, 1],
                        ..
                    }
                ),
                "block {id}: {picked:?}"
            );
        }
    }

    #[test]
    fn eye_medium_follows_the_liquid_surface() {
        let mut world = world();
        assert_eq!(eye_medium(&world, [1.5, 60.5, 1.5]), Medium::Air);
        world.set_block(1, 60, 1, BlockState::new(9, 0));
        assert_eq!(eye_medium(&world, [1.5, 60.5, 1.5]), Medium::Water);
        world.set_block(1, 60, 1, BlockState::new(9, 7));
        assert_eq!(eye_medium(&world, [1.5, 60.1, 1.5]), Medium::Water);
        assert_eq!(eye_medium(&world, [1.5, 60.5, 1.5]), Medium::Air);
        world.set_block(1, 60, 1, BlockState::new(11, 0));
        assert_eq!(eye_medium(&world, [1.5, 60.5, 1.5]), Medium::Lava);
    }
}

#[cfg(test)]
mod interaction_tests {
    use mako_world::{Column, ColumnPos, FixedPos};

    use super::*;

    const BLOCK: [i32; 3] = [1, 60, 1];

    fn world_with(id: u16, held: ItemStack) -> World {
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        world.set_block(BLOCK[0], BLOCK[1], BLOCK[2], BlockState::new(id, 0));
        assert!(world.inventory.set_slot(36, Some(held)));
        world
    }

    fn env() -> ClickEnv<'static> {
        ClickEnv {
            creative: false,
            on_ground: true,
            eye: [1.5, 62.0, 1.5],
            food: 20,
            player_box: Aabb::new(10.0, 70.0, 10.0, 11.0, 72.0, 11.0),
            blockers: &[],
            sneaking: false,
            yaw: 0.0,
            pitch: 90.0,
            adventure: false,
            spectator: false,
            local: false,
            own_id: Some(9),
            own_uuid: None,
        }
    }

    fn block_pick() -> Pick {
        Pick::Block {
            pos: [1.5, 61.0, 1.5],
            block: BLOCK,
            face: 1,
        }
    }

    fn entity_pick() -> Pick {
        Pick::Entity {
            id: 7,
            pos: [5.5, 61.0, 5.5],
            origin: [5.5, 60.0, 5.5],
            player: false,
        }
    }

    fn click(
        world: &mut World,
        clicker: &mut Clicker,
        pick: &Pick,
        env: &ClickEnv,
    ) -> Vec<ClickAction> {
        let mut out = Vec::new();
        let input = ClickInput {
            use_clicks: 1,
            use_held: true,
            ..ClickInput::default()
        };
        clicker.tick(world, pick, input, env, &mut out);
        out
    }

    fn spawn(world: &mut World, kind: EntityKind) {
        let pos = FixedPos {
            x: 5 * 32 + 16,
            y: 60 * 32,
            z: 5 * 32 + 16,
        };
        assert!(world.entities.spawn(7, Entity::new(kind, pos, 0, 0)));
    }

    fn sent_use(out: &[ClickAction]) -> bool {
        out.iter()
            .any(|action| matches!(action, ClickAction::UseItem { .. }))
    }

    #[test]
    fn flint_and_steel_lights_tnt_and_the_packet_carries_the_worn_stack() {
        let mut world = world_with(46, ItemStack::new(259, 1, 0));
        let out = click(&mut world, &mut Clicker::default(), &block_pick(), &env());
        assert!(world.block(1, 60, 1).is_air());
        assert_eq!(world.inventory.held().map(|s| s.damage), Some(1));
        assert!(out.contains(&ClickAction::UseOnBlock {
            block: BLOCK,
            face: 1,
            cursor: [8, 16, 8],
            stack: Some(ItemStack::new(259, 1, 1)),
        }));
        assert!(!sent_use(&out));
        let mut world = world_with(46, ItemStack::new(385, 2, 0));
        click(&mut world, &mut Clicker::default(), &block_pick(), &env());
        assert_eq!(world.inventory.held().map(|s| s.count), Some(1));
    }

    #[test]
    fn cake_is_eaten_when_hungry() {
        let mut world = world_with(92, ItemStack::new(1, 3, 0));
        let hungry = ClickEnv { food: 12, ..env() };
        click(&mut world, &mut Clicker::default(), &block_pick(), &hungry);
        assert_eq!(world.block(1, 60, 1), BlockState::new(92, 1));
        assert_eq!(world.inventory.held().map(|s| s.count), Some(3));
    }

    #[test]
    fn vehicles_and_adult_villagers_take_the_click_but_pigs_do_not() {
        for (kind, takes) in [
            (EntityKind::Object { kind: 1, data: 0 }, true),
            (EntityKind::Object { kind: 10, data: 1 }, true),
            (EntityKind::Object { kind: 10, data: 3 }, false),
            (EntityKind::Mob { kind: 120 }, true),
            (EntityKind::Mob { kind: 90 }, false),
        ] {
            let mut world = world_with(1, ItemStack::new(280, 1, 0));
            spawn(&mut world, kind);
            let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
            assert!(out.contains(&ClickAction::Interact { id: 7 }));
            assert_eq!(sent_use(&out), !takes, "{kind:?}");
        }
    }

    #[test]
    fn posable_armor_stands_only_get_interact_at() {
        let mut world = world_with(1, ItemStack::new(280, 1, 0));
        spawn(&mut world, EntityKind::Object { kind: 78, data: 0 });
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert_eq!(
            out,
            [ClickAction::InteractAt {
                id: 7,
                hit: [0.0, 1.0, 0.0]
            }]
        );
    }

    #[test]
    fn cows_fill_buckets_and_mooshrooms_fill_bowls() {
        let mut world = world_with(1, ItemStack::new(325, 2, 0));
        spawn(&mut world, EntityKind::Mob { kind: 92 });
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(world.inventory.held().map(|s| s.count), Some(1));
        assert_eq!(world.inventory.slot(37).map(|s| s.item), Some(335));
        let mut world = world_with(1, ItemStack::new(281, 1, 0));
        spawn(&mut world, EntityKind::Mob { kind: 96 });
        click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert_eq!(world.inventory.held().map(|s| s.item), Some(282));
        let mut world = world_with(1, ItemStack::new(325, 1, 0));
        spawn(&mut world, EntityKind::Mob { kind: 92 });
        let creative = ClickEnv {
            creative: true,
            ..env()
        };
        let out = click(
            &mut world,
            &mut Clicker::default(),
            &entity_pick(),
            &creative,
        );
        assert!(sent_use(&out));
        assert_eq!(world.inventory.held().map(|s| s.item), Some(325));
    }

    fn held_count(world: &World) -> Option<u8> {
        world.inventory.held().map(|stack| stack.count)
    }

    fn settle(world: &mut World, clicker: &mut Clicker, env: &ClickEnv) {
        for _ in 0..USE_DELAY {
            clicker.tick(
                world,
                &entity_pick(),
                ClickInput::default(),
                env,
                &mut Vec::new(),
            );
        }
    }

    #[test]
    fn breeding_food_is_used_once_until_the_animal_is_in_love() {
        let mut world = world_with(1, ItemStack::new(296, 3, 0));
        spawn(&mut world, EntityKind::Mob { kind: 92 });
        let mut clicker = Clicker::default();
        let out = click(&mut world, &mut clicker, &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(held_count(&world), Some(2));
        settle(&mut world, &mut clicker, &env());
        let out = click(&mut world, &mut clicker, &entity_pick(), &env());
        assert!(sent_use(&out));
        assert_eq!(held_count(&world), Some(2));
    }

    #[test]
    fn breeding_food_is_kept_for_creative_and_wrong_food_and_eaten_by_babies() {
        let mut world = world_with(1, ItemStack::new(296, 3, 0));
        spawn(&mut world, EntityKind::Mob { kind: 92 });
        let creative = ClickEnv {
            creative: true,
            ..env()
        };
        click(
            &mut world,
            &mut Clicker::default(),
            &entity_pick(),
            &creative,
        );
        assert_eq!(held_count(&world), Some(3));
        let mut world = world_with(1, ItemStack::new(296, 3, 0));
        spawn(&mut world, EntityKind::Mob { kind: 92 });
        world.entities.apply_meta(7, 12, MetaValue::Int(-24000));
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(held_count(&world), Some(2));
        let mut world = world_with(1, ItemStack::new(391, 2, 0));
        spawn(&mut world, EntityKind::Mob { kind: 92 });
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(sent_use(&out));
        assert_eq!(held_count(&world), Some(2));
    }

    #[test]
    fn carrots_breed_pigs_and_chickens_take_seeds() {
        let mut world = world_with(1, ItemStack::new(391, 2, 0));
        spawn(&mut world, EntityKind::Mob { kind: 90 });
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(held_count(&world), Some(1));
        let mut world = world_with(1, ItemStack::new(362, 2, 0));
        spawn(&mut world, EntityKind::Mob { kind: 93 });
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(held_count(&world), Some(1));
    }

    #[test]
    fn leads_attach_to_passive_mobs_and_come_off_for_the_holder() {
        let mut world = world_with(1, ItemStack::new(420, 2, 0));
        spawn(&mut world, EntityKind::Mob { kind: 92 });
        let mut clicker = Clicker::default();
        let out = click(&mut world, &mut clicker, &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(world.entities.get(7).and_then(|e| e.leash), Some(9));
        assert_eq!(held_count(&world), Some(1));
        settle(&mut world, &mut clicker, &env());
        let out = click(&mut world, &mut clicker, &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(world.entities.get(7).and_then(|e| e.leash), None);
        assert_eq!(held_count(&world), Some(1));
    }

    #[test]
    fn leads_fall_through_for_hostile_mobs_and_for_mobs_led_by_others() {
        let mut world = world_with(1, ItemStack::new(420, 2, 0));
        spawn(&mut world, EntityKind::Mob { kind: 54 });
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(sent_use(&out));
        assert_eq!(held_count(&world), Some(2));
        let mut world = world_with(1, ItemStack::new(420, 2, 0));
        spawn(&mut world, EntityKind::Mob { kind: 92 });
        world.entities.attach(7, 4, true);
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(sent_use(&out));
        assert_eq!(world.entities.get(7).and_then(|e| e.leash), Some(4));
    }

    #[test]
    fn tamed_wolves_and_ocelots_take_a_lead_only_from_their_owner() {
        let uuid = 0x069a79f444e94726a5befca90e38aaf5u128;
        let owned = ClickEnv {
            own_uuid: Some(uuid),
            ..env()
        };
        for kind in [95, 98] {
            let mut world = world_with(1, ItemStack::new(420, 2, 0));
            spawn(&mut world, EntityKind::Mob { kind });
            world.entities.apply_meta(7, 16, MetaValue::Int(4));
            world.entities.apply_meta(
                7,
                17,
                MetaValue::Text("069a79f4-44e9-4726-a5be-fca90e38aaf5".into()),
            );
            let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
            assert!(sent_use(&out));
            assert_eq!(world.entities.get(7).and_then(|e| e.leash), None);
            let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &owned);
            assert!(!sent_use(&out));
            assert_eq!(world.entities.get(7).and_then(|e| e.leash), Some(9));
        }
    }

    #[test]
    fn angry_wolves_refuse_a_lead() {
        let mut world = world_with(1, ItemStack::new(420, 2, 0));
        spawn(&mut world, EntityKind::Mob { kind: 95 });
        world.entities.apply_meta(7, 16, MetaValue::Int(2));
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(sent_use(&out));
        assert_eq!(world.entities.get(7).and_then(|e| e.leash), None);
    }

    #[test]
    fn dye_recolours_unsheared_sheep_and_is_used_up() {
        let mut world = world_with(1, ItemStack::new(351, 2, 1));
        spawn(&mut world, EntityKind::Mob { kind: 91 });
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(
            world.entities.get(7).map(|e| e.meta_int(16) & 0x0f),
            Some(14)
        );
        assert_eq!(held_count(&world), Some(1));
    }

    #[test]
    fn shears_wear_on_an_unsheared_adult_sheep_and_still_send_the_use_packet() {
        let mut world = world_with(1, ItemStack::new(359, 1, 0));
        spawn(&mut world, EntityKind::Mob { kind: 91 });
        let mut clicker = Clicker::default();
        let out = click(&mut world, &mut clicker, &entity_pick(), &env());
        assert!(sent_use(&out));
        assert_eq!(
            world.entities.get(7).map(|e| e.meta_int(16) & 0x10),
            Some(0)
        );
        assert_eq!(world.inventory.held().map(|s| s.damage), Some(1));
        world.entities.apply_meta(7, 16, MetaValue::Int(0x10));
        settle(&mut world, &mut clicker, &env());
        let out = click(&mut world, &mut clicker, &entity_pick(), &env());
        assert!(sent_use(&out));
        assert_eq!(world.inventory.held().map(|s| s.damage), Some(1));
        let mut world = world_with(1, ItemStack::new(359, 1, 0));
        spawn(&mut world, EntityKind::Mob { kind: 91 });
        let creative = ClickEnv {
            creative: true,
            ..env()
        };
        click(
            &mut world,
            &mut Clicker::default(),
            &entity_pick(),
            &creative,
        );
        assert_eq!(world.inventory.held().map(|s| s.damage), Some(0));
    }

    #[test]
    fn saddles_go_on_adult_pigs_once() {
        let mut world = world_with(1, ItemStack::new(329, 2, 0));
        spawn(&mut world, EntityKind::Mob { kind: 90 });
        let mut clicker = Clicker::default();
        let out = click(&mut world, &mut clicker, &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(world.entities.get(7).map(|e| e.meta_int(16) & 1), Some(1));
        assert_eq!(held_count(&world), Some(1));
        settle(&mut world, &mut clicker, &env());
        click(&mut world, &mut clicker, &entity_pick(), &env());
        assert_eq!(held_count(&world), Some(1));
    }

    #[test]
    fn bones_tame_untamed_wolves_and_fall_through_otherwise() {
        let mut world = world_with(1, ItemStack::new(352, 2, 0));
        spawn(&mut world, EntityKind::Mob { kind: 95 });
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(held_count(&world), Some(1));
        let mut world = world_with(1, ItemStack::new(352, 2, 0));
        spawn(&mut world, EntityKind::Mob { kind: 95 });
        world.entities.apply_meta(7, 16, MetaValue::Int(0x04));
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(sent_use(&out));
        assert_eq!(held_count(&world), Some(2));
    }

    fn finish(item: u16, damage: i16, creative: bool) -> World {
        let mut world = world_with(1, ItemStack::new(item, 1, damage));
        let mut clicker = Clicker::default();
        let hungry = ClickEnv {
            food: 10,
            creative,
            ..env()
        };
        click(&mut world, &mut clicker, &Pick::None, &hungry);
        assert!(clicker.is_using());
        clicker.complete_use(&mut world, creative);
        assert!(!clicker.is_using());
        world
    }

    #[test]
    fn finishing_a_use_leaves_the_container_item() {
        let held = |world: &World| world.inventory.held().map(|s| (s.item, s.count));
        assert_eq!(held(&finish(373, 8193, false)), Some((374, 1)));
        assert_eq!(held(&finish(335, 0, false)), Some((325, 1)));
        assert_eq!(held(&finish(335, 0, true)), Some((335, 1)));
        assert_eq!(held(&finish(282, 0, false)), Some((281, 1)));
        assert_eq!(held(&finish(260, 0, false)), None);
        let mut world = world_with(1, ItemStack::new(373, 2, 8193));
        assert!(
            world
                .inventory
                .set_slot(40, Some(ItemStack::new(374, 3, 0)))
        );
        let mut clicker = Clicker::default();
        click(&mut world, &mut clicker, &Pick::None, &env());
        clicker.complete_use(&mut world, false);
        assert_eq!(held(&world), Some((373, 1)));
        assert_eq!(world.inventory.slot(40).map(|s| s.count), Some(4));
    }

    #[test]
    fn empty_maps_turn_into_numbered_maps() {
        let mut world = world_with(1, ItemStack::new(395, 2, 0));
        let mut clicker = Clicker::default();
        click(&mut world, &mut clicker, &Pick::None, &env());
        assert_eq!(world.inventory.held().map(|s| s.count), Some(1));
        assert_eq!(world.inventory.slot(37), Some(&ItemStack::new(358, 1, 0)));
        let mut out = Vec::new();
        for _ in 0..5 {
            out = click(&mut world, &mut clicker, &Pick::None, &env());
            if sent_use(&out) {
                break;
            }
        }
        assert!(sent_use(&out));
        assert_eq!(world.inventory.held(), Some(&ItemStack::new(358, 1, 1)));
    }

    #[test]
    fn lily_pads_go_on_still_water_from_the_air() {
        let mut world = world_with(9, ItemStack::new(111, 2, 0));
        click(&mut world, &mut Clicker::default(), &Pick::None, &env());
        assert_eq!(world.block(1, 61, 1), BlockState::new(111, 0));
        assert_eq!(world.inventory.held().map(|s| s.count), Some(1));
        let mut world = world_with(9, ItemStack::new(111, 2, 0));
        world.set_block(1, 60, 1, BlockState::new(9, 3));
        click(&mut world, &mut Clicker::default(), &Pick::None, &env());
        assert!(world.block(1, 61, 1).is_air());
    }

    #[test]
    fn a_bow_breaks_after_its_last_point_of_durability() {
        let mut world = world_with(1, ItemStack::new(261, 1, BOW_DURABILITY));
        assert!(
            world
                .inventory
                .set_slot(37, Some(ItemStack::new(262, 2, 0)))
        );
        let mut clicker = Clicker::default();
        click(&mut world, &mut clicker, &Pick::None, &env());
        let held = ClickInput {
            use_held: true,
            ..ClickInput::default()
        };
        for _ in 0..20 {
            clicker.tick(&mut world, &Pick::None, held, &env(), &mut Vec::new());
        }
        let release = ClickInput::default();
        clicker.tick(&mut world, &Pick::None, release, &env(), &mut Vec::new());
        assert!(world.inventory.held().is_none());
        assert_eq!(world.inventory.slot(37).map(|s| s.count), Some(1));
        assert!(clicker.drain_particles().any(|p| p
            == ClickParticle::ItemCrack {
                item: 261,
                damage: 0,
                count: 5
            }));
    }

    #[test]
    fn the_use_key_stays_held_when_the_server_resends_the_slot() {
        let mut world = world_with(1, ItemStack::new(322, 3, 0));
        let mut clicker = Clicker::default();
        let held = ClickInput {
            use_held: true,
            ..ClickInput::default()
        };
        let tick = |world: &mut World, clicker: &mut Clicker, input| {
            clicker.tick(world, &Pick::None, input, &env(), &mut Vec::new());
        };
        assert!(!clicker.is_use_held());
        tick(&mut world, &mut clicker, held);
        assert!(clicker.is_using() && clicker.is_use_held());
        assert!(
            world
                .inventory
                .set_slot(36, Some(ItemStack::new(322, 3, 0)))
        );
        tick(&mut world, &mut clicker, held);
        tick(&mut world, &mut clicker, held);
        assert!(!clicker.is_using());
        assert!(clicker.is_use_held());
        tick(&mut world, &mut clicker, ClickInput::default());
        assert!(!clicker.is_use_held());
    }

    #[test]
    fn the_use_key_is_dropped_when_the_held_slot_changes() {
        let mut world = world_with(1, ItemStack::new(267, 1, 0));
        let mut clicker = Clicker::default();
        let held = ClickInput {
            use_held: true,
            ..ClickInput::default()
        };
        clicker.tick(&mut world, &Pick::None, held, &env(), &mut Vec::new());
        assert!(clicker.is_use_held());
        world.inventory.select(1);
        clicker.tick(&mut world, &Pick::None, held, &env(), &mut Vec::new());
        assert!(!clicker.is_use_held());
    }

    fn named_tag(name: &str) -> ItemStack {
        let mut stack = ItemStack::new(421, 2, 0);
        let nbt = mako_protocol::nbt::Nbt::Compound(vec![(
            "display".into(),
            mako_protocol::nbt::Nbt::Compound(vec![(
                "Name".into(),
                mako_protocol::nbt::Nbt::String(name.into()),
            )]),
        )]);
        let mut raw = Vec::new();
        mako_protocol::nbt::write_root(&mut raw, Some(&nbt));
        stack.raw_tag = Some(raw.into_boxed_slice());
        stack
    }

    #[test]
    fn a_named_name_tag_names_the_mob_and_is_used_up() {
        let mut world = world_with(1, named_tag("Bob"));
        spawn(&mut world, EntityKind::Mob { kind: 92 });
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(held_count(&world), Some(1));
        assert_eq!(world.entities.custom_name(7), Some("Bob"));
        assert_eq!(world.entities.get(7).map(|e| e.meta_int(3)), Some(1));
        let mut world = world_with(1, named_tag("Bob"));
        spawn(&mut world, EntityKind::Mob { kind: 54 });
        let creative = ClickEnv {
            creative: true,
            ..env()
        };
        click(
            &mut world,
            &mut Clicker::default(),
            &entity_pick(),
            &creative,
        );
        assert_eq!(held_count(&world), Some(2));
        assert_eq!(world.entities.custom_name(7), Some("Bob"));
    }

    #[test]
    fn a_blank_name_tag_and_armour_stands_ignore_the_name() {
        let mut world = world_with(1, ItemStack::new(421, 2, 0));
        spawn(&mut world, EntityKind::Mob { kind: 54 });
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(sent_use(&out));
        assert_eq!(world.entities.custom_name(7), None);
        let mut world = world_with(1, named_tag("Bob"));
        spawn(
            &mut world,
            EntityKind::Object {
                kind: OBJECT_ARMOR_STAND,
                data: 0,
            },
        );
        click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert_eq!(world.entities.custom_name(7), None);
        assert_eq!(held_count(&world), Some(2));
    }

    #[test]
    fn tamed_wolves_eat_meat_and_take_collar_dye() {
        let mut world = world_with(1, ItemStack::new(319, 2, 0));
        spawn(&mut world, EntityKind::Mob { kind: 95 });
        world.entities.apply_meta(7, 16, MetaValue::Int(0x04));
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(held_count(&world), Some(1));
        let mut world = world_with(1, ItemStack::new(351, 2, 4));
        spawn(&mut world, EntityKind::Mob { kind: 95 });
        world.entities.apply_meta(7, 16, MetaValue::Int(0x04));
        world.entities.apply_meta(7, 20, MetaValue::Int(1));
        let mut clicker = Clicker::default();
        let out = click(&mut world, &mut clicker, &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(held_count(&world), Some(1));
        assert_eq!(world.entities.get(7).map(|e| e.meta_int(20)), Some(4));
        settle(&mut world, &mut clicker, &env());
        let out = click(&mut world, &mut clicker, &entity_pick(), &env());
        assert!(sent_use(&out));
        assert_eq!(held_count(&world), Some(1));
    }

    #[test]
    fn shears_on_an_adult_mooshroom_take_the_click_and_remove_it() {
        let mut world = world_with(1, ItemStack::new(359, 1, 0));
        spawn(&mut world, EntityKind::Mob { kind: 96 });
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(world.inventory.held().map(|s| s.damage), Some(0));
        assert!(world.entities.get(7).is_none());
        let mut world = world_with(1, ItemStack::new(359, 1, 0));
        spawn(&mut world, EntityKind::Mob { kind: 96 });
        world.entities.apply_meta(7, 12, MetaValue::Int(-24000));
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(sent_use(&out));
        assert!(world.entities.get(7).is_some());
    }

    fn horse(world: &mut World, flags: i32, variant: i32) {
        spawn(world, EntityKind::Mob { kind: 100 });
        world.entities.apply_meta(7, 16, MetaValue::Int(flags));
        world.entities.apply_meta(7, 19, MetaValue::Int(variant));
    }

    #[test]
    fn an_empty_hand_mounts_a_horse_and_turns_the_player_to_it() {
        let mut world = world_with(1, ItemStack::new(280, 1, 0));
        world.inventory.clear_held();
        horse(&mut world, 0, 0);
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(out.contains(&ClickAction::Turn {
            yaw: 0.0,
            pitch: 0.0
        }));
        assert!(!sent_use(&out));
    }

    #[test]
    fn untamed_horses_rear_up_on_anything_and_only_food_is_eaten() {
        let mut world = world_with(1, ItemStack::new(280, 2, 0));
        horse(&mut world, 0, 0);
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert!(!out.iter().any(|a| matches!(a, ClickAction::Turn { .. })));
        assert_eq!(held_count(&world), Some(2));
        let mut world = world_with(1, ItemStack::new(296, 2, 0));
        horse(&mut world, 0, 0);
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(!sent_use(&out));
        assert_eq!(held_count(&world), Some(1));
        let mut world = world_with(1, ItemStack::new(280, 2, 0));
        horse(&mut world, 0, 3);
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(sent_use(&out));
    }

    #[test]
    fn tamed_horses_open_the_inventory_for_saddles_and_armour_and_eat_when_hurt() {
        for item in [329, 417] {
            let mut world = world_with(1, ItemStack::new(item, 1, 0));
            horse(&mut world, 0x02, 0);
            let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
            assert!(!sent_use(&out));
            assert_eq!(held_count(&world), Some(1));
        }
        let mut world = world_with(1, ItemStack::new(296, 2, 0));
        horse(&mut world, 0x02, 0);
        world.entities.set_max_health(7, 30.0);
        world.entities.apply_meta(7, 6, MetaValue::Float(10.0));
        click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert_eq!(held_count(&world), Some(1));
        let mut world = world_with(1, ItemStack::new(296, 2, 0));
        horse(&mut world, 0x02, 0);
        world.entities.set_max_health(7, 20.0);
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert_eq!(held_count(&world), Some(2));
        assert!(out.iter().any(|a| matches!(a, ClickAction::Turn { .. })));
    }

    #[test]
    fn minecarts_with_a_mob_rider_do_not_take_the_click() {
        let mut world = world_with(1, ItemStack::new(280, 1, 0));
        spawn(
            &mut world,
            EntityKind::Object {
                kind: OBJECT_MINECART,
                data: 0,
            },
        );
        let pos = FixedPos { x: 0, y: 0, z: 0 };
        assert!(
            world
                .entities
                .spawn(8, Entity::new(EntityKind::Mob { kind: 54 }, pos, 0, 0))
        );
        world.entities.set_vehicle(8, 7);
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(sent_use(&out));
        world.entities.remove(8);
        let rider = EntityKind::Player { uuid: 1 };
        assert!(world.entities.spawn(8, Entity::new(rider, pos, 0, 0)));
        world.entities.set_vehicle(8, 7);
        let out = click(&mut world, &mut Clicker::default(), &entity_pick(), &env());
        assert!(!sent_use(&out));
    }
}
