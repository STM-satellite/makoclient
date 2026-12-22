//! Shearing, sheep colours and wool, feeding, breeding and baby animals. Packets as recorded
//! (`1.21.11-mobs-husbandry`); times, chances, distances, speeds and foods are from our
//! behaviour notes and the Minecraft Wiki, not measured.

use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::clientbound::EntityEvent;
use mako_protocol::v774::hud::SoundHolder;
use mako_protocol::v774::hud::clientbound::{LevelEvent, SoundEntity};
use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};
use mako_protocol::v774::play::BlockPos;

use super::{Goal, Intent, Mob, MobKind, MobOutput, Mobs, PLAYER_EYE, PlayerRef, World};
use crate::v774::mob_sounds as snd;

const BABY_INDEX: u8 = 16;
const SHEEP_INDEX: u8 = 17;
const SHEARED_BIT: u8 = 0x10;
const EVENT_EAT_GRASS: i8 = 10;
const EVENT_HEARTS: i8 = 18;
const SOUND_CATEGORY_PLAYERS: i32 = 7;
const GROW_TICKS: i32 = 24_000;
const LOVE_TICKS: u32 = 600;
const BREED_COOLDOWN: u32 = 6_000;
/// Two animals in love breed after this long beside each other (recorded: 59 ticks after the
/// second was fed).
const COURTING_TICKS: u32 = 60;
const COURTING_REACH: f64 = 3.0;
const PARTNER_SEARCH: f64 = 8.0;
const EATING_TICKS: u32 = 40;
/// The plant goes 36 ticks into the 40 tick animation.
const EATING_BITE: u32 = 4;
const EATING_GROWTH: i32 = 1_200;
const BLOCK_BREAK_EVENT: i32 = 2001;
const TEMPT_RANGE: f64 = 10.0;
const TEMPT_STOP: f64 = 2.5;
const TEMPT_PAUSE: u32 = 100;
const PARENT_NEAR: f64 = 3.0;
const PARENT_FAR: f64 = 16.0;
const EGG_MIN: u32 = 6_000;
const EGG_SPREAD: u32 = 6_000;
/// Chance that a member of a natural group after the first is a baby.
const BABY_CHANCE: f64 = 0.05;
/// Baby zombies run faster, see from lower down and never grow up (behaviour notes and the
/// Wiki, not measured).
const BABY_ZOMBIE_SPEED: f64 = 1.5;
const BABY_ZOMBIE_EYE: f64 = 0.93;

/// Which two dyes make a third (the crafting grid's mixes), as colour ids.
const MIXES: [(u8, u8, u8); 9] = [
    (14, 4, 1),
    (10, 6, 2),
    (11, 0, 3),
    (13, 0, 5),
    (14, 0, 6),
    (15, 0, 7),
    (7, 0, 8),
    (11, 13, 9),
    (14, 11, 10),
];

const WOOL: [&str; 16] = [
    "minecraft:white_wool",
    "minecraft:orange_wool",
    "minecraft:magenta_wool",
    "minecraft:light_blue_wool",
    "minecraft:yellow_wool",
    "minecraft:lime_wool",
    "minecraft:pink_wool",
    "minecraft:gray_wool",
    "minecraft:light_gray_wool",
    "minecraft:cyan_wool",
    "minecraft:purple_wool",
    "minecraft:blue_wool",
    "minecraft:brown_wool",
    "minecraft:green_wool",
    "minecraft:red_wool",
    "minecraft:black_wool",
];

/// The parts of a farm animal that shearing, food and age change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Husbandry {
    /// Dye colour id of a sheep.
    pub colour: u8,
    pub sheared: bool,
    /// Ticks until a baby is grown, 0 for an adult.
    pub growth: i32,
    love: u32,
    cooldown: u32,
    courting: u32,
    eating: u32,
    tempted: bool,
    tempt_pause: u32,
    parent: Option<i32>,
    /// Ticks until a hen lays, 0 before the first roll.
    egg: u32,
}

impl Husbandry {
    /// A wild sheep's colour (the Wiki's Sheep page: white 81.836 %, black, gray and light
    /// gray 5 % each, brown 3 %, pink 0.164 %).
    pub fn wild_colour(roll: f64) -> u8 {
        match roll * 100.0 {
            r if r < 5.0 => 15,
            r if r < 10.0 => 7,
            r if r < 15.0 => 8,
            r if r < 18.0 => 12,
            r if r < 18.164 => 6,
            _ => 0,
        }
    }

    /// A lamb's colour: the parents' dyes mixed when they make a third, else one of the two.
    pub fn lamb_colour(a: u8, b: u8, first: bool) -> u8 {
        MIXES
            .iter()
            .find(|(x, y, _)| (*x == a && *y == b) || (*x == b && *y == a))
            .map_or(if first { a } else { b }, |mix| mix.2)
    }

    /// A member of a natural group: the first is always grown.
    pub fn wild(colour: u8, baby: bool) -> Self {
        Self {
            colour,
            growth: if baby { GROW_TICKS } else { 0 },
            ..Self::default()
        }
    }

    pub fn wild_baby(roll: f64) -> bool {
        roll < BABY_CHANCE
    }

    pub fn breed_wait(self) -> u32 {
        self.cooldown
    }

    pub fn set_breed_wait(&mut self, ticks: u32) {
        self.cooldown = ticks.min(BREED_COOLDOWN);
    }

    pub(super) fn end_love(&mut self) {
        self.love = 0;
    }

    pub fn is_baby(self) -> bool {
        self.growth > 0
    }

    pub fn wool(self) -> &'static str {
        WOOL[usize::from(self.colour & 15)]
    }

    fn sheep_byte(self) -> i8 {
        ((self.colour & 15) | if self.sheared { SHEARED_BIT } else { 0 }) as i8
    }
}

/// What a use click with an item on an animal did to the item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemUse {
    Nothing,
    Eaten,
    Wore,
    /// The empty bucket became a bucket of milk.
    Milked,
}

fn food_of(kind: MobKind, item: &str) -> bool {
    let foods: &[&str] = match kind {
        MobKind::Cow | MobKind::Sheep => &["minecraft:wheat"],
        MobKind::Pig => &["minecraft:carrot", "minecraft:potato", "minecraft:beetroot"],
        MobKind::Chicken => &[
            "minecraft:wheat_seeds",
            "minecraft:melon_seeds",
            "minecraft:pumpkin_seeds",
            "minecraft:beetroot_seeds",
            "minecraft:torchflower_seeds",
            "minecraft:pitcher_pod",
        ],
        _ => &[],
    };
    foods.contains(&item)
}

impl Mob {
    pub fn speed(&self) -> f64 {
        if self.kind.hostile() && self.farm.is_baby() {
            self.kind.speed() * BABY_ZOMBIE_SPEED
        } else {
            self.kind.speed()
        }
    }

    pub fn eye_height(&self) -> f64 {
        if self.kind.hostile() && self.farm.is_baby() {
            BABY_ZOMBIE_EYE
        } else {
            self.kind.eye_height()
        }
    }

    /// Width and height, halved for a baby.
    pub fn size(&self) -> (f64, f64) {
        let (width, height) = self.kind.size();
        if self.farm.is_baby() {
            (width * 0.5, height * 0.5)
        } else {
            (width, height)
        }
    }

    /// The data entries that differ from a plain adult white animal.
    pub(super) fn farm_entries(&self, entries: &mut Vec<EntityDataEntry>) {
        if self.farm.is_baby() {
            entries.push(EntityDataEntry {
                index: BABY_INDEX,
                value: EntityDataValue::Boolean(true),
            });
        }
        if self.kind == MobKind::Sheep && self.farm.sheep_byte() != 0 {
            entries.push(self.sheep_entry());
        }
    }

    fn sheep_entry(&self) -> EntityDataEntry {
        EntityDataEntry {
            index: SHEEP_INDEX,
            value: EntityDataValue::Byte(self.farm.sheep_byte()),
        }
    }

    fn event(&self, status: i8, out: &mut MobOutput) {
        out.broadcast.extend(
            (EntityEvent {
                entity_id: self.id,
                status,
            })
            .encode()
            .ok(),
        );
    }

    fn grown(&self, out: &mut MobOutput) {
        out.broadcast
            .extend(self.data_payload(vec![EntityDataEntry {
                index: BABY_INDEX,
                value: EntityDataValue::Boolean(false),
            }]));
    }

    /// One tick of growing, love, egg laying and grass eating. Returns what the mob drops.
    pub(super) fn farm_tick(
        &mut self,
        ctx: &mut World,
        out: &mut MobOutput,
    ) -> Option<&'static str> {
        if self.farm.growth > 0 && !self.kind.hostile() {
            self.farm.growth -= 1;
            if self.farm.growth == 0 {
                self.grown(out);
            }
        }
        self.farm.love = self.farm.love.saturating_sub(1);
        self.farm.cooldown = self.farm.cooldown.saturating_sub(1);
        self.farm.tempt_pause = self.farm.tempt_pause.saturating_sub(1);
        match self.kind {
            MobKind::Chicken if !self.farm.is_baby() => self.lay(out),
            MobKind::Sheep => {
                self.graze(ctx, out);
                None
            }
            _ => None,
        }
    }

    fn lay(&mut self, out: &mut MobOutput) -> Option<&'static str> {
        if self.farm.egg == 0 {
            self.farm.egg = EGG_MIN + (self.rng.unit() * f64::from(EGG_SPREAD)) as u32;
            return None;
        }
        self.farm.egg -= 1;
        if self.farm.egg > 0 {
            return None;
        }
        self.farm.egg = EGG_MIN + (self.rng.unit() * f64::from(EGG_SPREAD)) as u32;
        let pitch = 1.0 + (self.rng.unit() - self.rng.unit()) as f32 * 0.2;
        let seed = (self.rng.unit() * 9.0e15) as i64;
        out.broadcast.extend(super::sound_payload(
            snd::CHICKEN_EGG,
            super::SOURCE_NEUTRAL,
            self.position,
            1.0,
            pitch,
            seed,
        ));
        Some("minecraft:egg")
    }

    /// Sheep eat short grass, or the grass block under them, and grow their wool back.
    fn graze(&mut self, ctx: &mut World, out: &mut MobOutput) {
        let [x, y, z] = self.position.map(|v| v.floor() as i32);
        let edible = |ctx: &mut World| -> Option<(i32, u32, bool)> {
            let named = |ctx: &mut World, y: i32, name: &str| {
                ctx.world
                    .block(x, y, z)
                    .filter(|&state| ctx.blocks.short_name(state) == Some(name))
            };
            if let Some(state) = named(ctx, y, "short_grass") {
                return Some((y, state, false));
            }
            named(ctx, y - 1, "grass_block").map(|state| (y - 1, state, true))
        };
        if self.farm.eating == 0 {
            let chance = if self.farm.is_baby() { 50.0 } else { 1000.0 };
            if self.on_ground && self.rng.unit() < 1.0 / chance && edible(ctx).is_some() {
                self.farm.eating = EATING_TICKS;
                self.event(EVENT_EAT_GRASS, out);
            }
            return;
        }
        self.farm.eating -= 1;
        if self.farm.eating != EATING_BITE {
            return;
        }
        let Some((at, state, block)) = edible(ctx) else {
            return;
        };
        let left = if block {
            ctx.blocks.default_state("minecraft:dirt")
        } else {
            Some(mako_world_v774::AIR)
        };
        let Some(left) = left else { return };
        out.blocks.push(([x, at, z], left));
        out.broadcast.extend(
            (LevelEvent {
                event: BLOCK_BREAK_EVENT,
                location: BlockPos { x, y: at, z },
                data: state as i32,
                global: false,
            })
            .encode()
            .ok(),
        );
        if self.farm.sheared {
            self.farm.sheared = false;
            out.broadcast
                .extend(self.data_payload(vec![self.sheep_entry()]));
        }
        if self.farm.is_baby() {
            self.farm.growth = (self.farm.growth - EATING_GROWTH).max(0);
            if self.farm.growth == 0 {
                self.grown(out);
            }
        }
    }

    pub(super) fn is_eating(&self) -> bool {
        self.farm.eating > 0
    }

    pub(super) fn is_panicking(&self) -> bool {
        matches!(self.goal, Goal::Wander { speed, .. } if speed > 1.0)
    }
}

/// How fast a tempted animal and one following its parent walk, as fractions of its speed.
fn tempt_speed(kind: MobKind) -> (f64, f64) {
    match kind {
        MobKind::Pig => (1.2, 1.1),
        MobKind::Cow => (1.25, 1.25),
        MobKind::Sheep => (1.1, 1.1),
        _ => (1.0, 1.1),
    }
}

fn tempts(kind: MobKind, item: &str) -> bool {
    food_of(kind, item) || (kind == MobKind::Pig && item == "minecraft:carrot_on_a_stick")
}

impl Mobs {
    /// A player's use click on the mob `id` with `item` in hand.
    pub fn use_item(&mut self, id: i32, item: &str, out: &mut MobOutput) -> ItemUse {
        let seed = (self.ticks as i64).wrapping_mul(0x5851_F42D_4C95_7F2D) ^ i64::from(id);
        let Some(index) = self.list.iter().position(|mob| mob.id == id) else {
            return ItemUse::Nothing;
        };
        let mob = &mut self.list[index];
        if mob.is_dead() || mob.kind.hostile() {
            return ItemUse::Nothing;
        }
        if item == "minecraft:bucket" {
            if mob.kind != MobKind::Cow || mob.farm.is_baby() {
                return ItemUse::Nothing;
            }
            out.broadcast.extend(
                (SoundEntity {
                    sound: SoundHolder::Registry(snd::COW_MILK),
                    source: SOUND_CATEGORY_PLAYERS,
                    entity_id: mob.id,
                    volume: 1.0,
                    pitch: 1.0,
                    seed,
                })
                .encode()
                .ok(),
            );
            return ItemUse::Milked;
        }
        if let Some(dye) = item.strip_suffix("_dye").and_then(|colour| {
            WOOL.iter()
                .position(|wool| wool.strip_suffix("_wool") == Some(colour))
        }) {
            if mob.kind != MobKind::Sheep || mob.farm.sheared || mob.farm.colour == dye as u8 {
                return ItemUse::Nothing;
            }
            mob.farm.colour = dye as u8;
            out.broadcast
                .extend(mob.data_payload(vec![mob.sheep_entry()]));
            out.broadcast.extend(
                (SoundEntity {
                    sound: SoundHolder::Registry(snd::DYE_USE),
                    source: SOUND_CATEGORY_PLAYERS,
                    entity_id: mob.id,
                    volume: 1.0,
                    pitch: 1.0,
                    seed,
                })
                .encode()
                .ok(),
            );
            return ItemUse::Eaten;
        }
        if item == "minecraft:shears" {
            if mob.kind != MobKind::Sheep || mob.farm.sheared || mob.farm.is_baby() {
                return ItemUse::Nothing;
            }
            mob.farm.sheared = true;
            out.broadcast.extend(
                (SoundEntity {
                    sound: SoundHolder::Registry(snd::SHEEP_SHEAR),
                    source: SOUND_CATEGORY_PLAYERS,
                    entity_id: mob.id,
                    volume: 1.0,
                    pitch: 1.0,
                    seed,
                })
                .encode()
                .ok(),
            );
            out.broadcast
                .extend(mob.data_payload(vec![mob.sheep_entry()]));
            let [x, y, z] = mob.position;
            let wool = mob.farm.wool();
            let count = 1 + (mob.rng.unit() * 3.0) as usize;
            for _ in 0..count.min(3) {
                self.pending_loot.push(super::PendingLoot {
                    name: wool.to_string(),
                    count: 1,
                    position: [x, y + 1.0, z],
                });
            }
            return ItemUse::Wore;
        }
        if !food_of(mob.kind, item) {
            return ItemUse::Nothing;
        }
        if mob.farm.is_baby() {
            // Food takes a tenth off the time left.
            mob.farm.growth -= (mob.farm.growth / 10).max(1);
            if mob.farm.growth == 0 {
                mob.grown(out);
            }
            return ItemUse::Eaten;
        }
        if mob.farm.love > 0 || mob.farm.cooldown > 0 {
            return ItemUse::Nothing;
        }
        mob.farm.love = LOVE_TICKS;
        mob.persistent = true;
        mob.event(EVENT_HEARTS, out);
        ItemUse::Eaten
    }

    /// What farm life makes an animal do, over its wandering: graze, court, follow food or
    /// follow a parent.
    pub(super) fn farm_intent(
        &self,
        mob: &mut Mob,
        ctx: &mut World,
        players: &[PlayerRef],
        intent: &mut Intent,
    ) {
        if mob.kind.hostile() || mob.is_panicking() {
            return;
        }
        if let Some(partner) = self.partner_of(mob) {
            intent.walk_to = Some((partner, 1.0));
            intent.look_at = Some([
                partner[0],
                mob.position[1] + mob.kind.eye_height(),
                partner[1],
            ]);
            return;
        }
        let (tempted_speed, parent_speed) = tempt_speed(mob.kind);
        let distance = |p: &[f64; 3]| {
            (0..3)
                .map(|a| (p[a] - mob.position[a]).powi(2))
                .sum::<f64>()
                .sqrt()
        };
        let kind = mob.kind;
        let holds_food = |player: &&PlayerRef| {
            player.held.iter().any(|&item| {
                u16::try_from(item)
                    .ok()
                    .filter(|_| item > 0)
                    .and_then(|item| ctx.items.name(item))
                    .is_some_and(|name| tempts(kind, name))
            })
        };
        let tempter = players
            .iter()
            .filter(holds_food)
            .map(|player| (player, distance(&player.position)))
            .filter(|(_, d)| *d <= TEMPT_RANGE)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((player, d)) = tempter
            && mob.farm.tempt_pause == 0
        {
            mob.farm.tempted = true;
            mob.goal = Goal::Idle { ticks: 0 };
            let [x, y, z] = player.position;
            intent.look_at = Some([x, y + PLAYER_EYE, z]);
            intent.turn = 30.0;
            if d > TEMPT_STOP {
                intent.walk_to = Some(([x, z], tempted_speed));
            } else {
                intent.walk_to = None;
                intent.hold = true;
            }
            return;
        }
        if mob.farm.tempted {
            mob.farm.tempted = false;
            mob.farm.tempt_pause = TEMPT_PAUSE;
        }
        if !mob.farm.is_baby() {
            return;
        }
        if mob.age.is_multiple_of(10) {
            let flat = |other: &&Mob| {
                (other.position[0] - mob.position[0]).hypot(other.position[2] - mob.position[2])
            };
            let adult = |other: &&Mob| {
                other.id != 0
                    && other.kind == mob.kind
                    && !other.farm.is_baby()
                    && !other.is_dead()
                    && flat(other) <= PARENT_FAR
                    && (other.position[1] - mob.position[1]).abs() <= 4.0
            };
            mob.farm.parent = mob.farm.parent.filter(|id| {
                self.list
                    .iter()
                    .filter(|other| other.id == *id)
                    .any(|other| adult(&other) && flat(&other) >= PARENT_NEAR)
            });
            if mob.farm.parent.is_none() {
                mob.farm.parent = self
                    .list
                    .iter()
                    .filter(adult)
                    .filter(|other| flat(other) <= 8.0)
                    .min_by(|a, b| flat(a).total_cmp(&flat(b)))
                    .filter(|other| flat(other) >= PARENT_NEAR)
                    .map(|other| other.id);
            }
        }
        if let Some(parent) = mob.farm.parent
            && let Some(other) = self.list.iter().find(|other| other.id == parent)
        {
            intent.walk_to = Some(([other.position[0], other.position[2]], parent_speed));
        }
    }

    /// Where an animal in love walks: to the nearest other one of its kind.
    pub(super) fn partner_of(&self, mob: &Mob) -> Option<[f64; 2]> {
        if mob.farm.love == 0 {
            return None;
        }
        let far = |other: &Mob| {
            (other.position[0] - mob.position[0]).hypot(other.position[2] - mob.position[2])
        };
        self.list
            .iter()
            .filter(|other| {
                other.id != mob.id
                    && other.kind == mob.kind
                    && other.farm.love > 0
                    && !other.is_dead()
                    && far(other) <= PARTNER_SEARCH
            })
            .min_by(|a, b| far(a).total_cmp(&far(b)))
            .map(|other| [other.position[0], other.position[2]])
    }

    /// Animals in love that stayed together long enough get a baby.
    pub(super) fn breed(&mut self, out: &mut MobOutput) {
        for first in 0..self.list.len() {
            let a = &self.list[first];
            if a.farm.love == 0 || a.is_dead() {
                continue;
            }
            let near = |b: &Mob| {
                b.id != a.id
                    && b.kind == a.kind
                    && b.farm.love > 0
                    && !b.is_dead()
                    && (b.position[0] - a.position[0]).hypot(b.position[2] - a.position[2])
                        <= COURTING_REACH
                    && (b.position[1] - a.position[1]).abs() <= 1.0
            };
            let Some(second) = self.list.iter().position(near) else {
                self.list[first].farm.courting = 0;
                continue;
            };
            self.list[first].farm.courting += 1;
            if self.list[first].farm.courting < COURTING_TICKS {
                continue;
            }
            for parent in [first, second] {
                let farm = &mut self.list[parent].farm;
                farm.love = 0;
                farm.courting = 0;
                farm.cooldown = BREED_COOLDOWN;
            }
            self.birth(first, second, out);
            return;
        }
    }

    fn birth(&mut self, first: usize, second: usize, out: &mut MobOutput) {
        let (kind, position, yaw) = {
            let parent = &self.list[first];
            (parent.kind, parent.position, parent.yaw)
        };
        let first_colour = self.rng().unit() < 0.5;
        let colour = Husbandry::lamb_colour(
            self.list[first].farm.colour,
            self.list[second].farm.colour,
            first_colour,
        );
        let farm = Husbandry {
            colour,
            growth: GROW_TICKS,
            ..Husbandry::default()
        };
        out.broadcast
            .extend(self.spawn_with(kind, position, yaw, farm, true));
        let value = 1 + (self.rng().unit() * 7.0) as i32;
        out.broadcast
            .extend(self.spawn_orb([position[0], position[1] + 0.5, position[2]], value));
    }
}
