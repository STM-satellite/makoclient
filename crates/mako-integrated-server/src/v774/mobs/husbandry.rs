//! Shearing, sheep colours and wool, feeding, breeding and baby animals. Packets as recorded
//! (`1.21.11-mobs-husbandry`); times, chances and foods are the Minecraft Wiki's.

use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::clientbound::EntityEvent;
use mako_protocol::v774::hud::clientbound::SoundEntity;
use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};
use mako_protocol::v774::slot::SoundHolder;

use super::{Mob, MobKind, MobOutput, Mobs, World};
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

    /// One tick of growing, love and, for a shorn sheep, eating grass.
    pub(super) fn farm_tick(&mut self, ctx: &mut World, out: &mut MobOutput) {
        if self.farm.growth > 0 {
            self.farm.growth -= 1;
            if self.farm.growth == 0 {
                self.grown(out);
            }
        }
        self.farm.love = self.farm.love.saturating_sub(1);
        self.farm.cooldown = self.farm.cooldown.saturating_sub(1);
        if self.kind != MobKind::Sheep {
            return;
        }
        let [x, y, z] = self.position.map(|v| v.floor() as i32);
        let grass = |ctx: &mut World| {
            ctx.world
                .block(x, y - 1, z)
                .is_some_and(|state| ctx.blocks.short_name(state) == Some("grass_block"))
        };
        if self.farm.eating > 0 {
            self.farm.eating -= 1;
            if self.farm.eating == 0 && grass(ctx) {
                if let Some(dirt) = ctx.blocks.default_state("minecraft:dirt") {
                    out.blocks.push(([x, y - 1, z], dirt));
                }
                self.farm.sheared = false;
                out.broadcast
                    .extend(self.data_payload(vec![self.sheep_entry()]));
            }
            return;
        }
        let chance = if self.farm.is_baby() { 50.0 } else { 1000.0 };
        if self.on_ground && self.rng.unit() < 1.0 / chance && grass(ctx) {
            self.farm.eating = EATING_TICKS;
            self.event(EVENT_EAT_GRASS, out);
        }
    }

    pub(super) fn is_eating(&self) -> bool {
        self.farm.eating > 0
    }
}

impl Mobs {
    /// A player's use click on the mob `id` with `item` in hand.
    pub fn use_item(&mut self, id: i32, item: &str, out: &mut MobOutput) -> ItemUse {
        let seed = (self.ticks as i64).wrapping_mul(0x5851_F42D_4C95_7F2D) ^ i64::from(id);
        let Some(index) = self.list.iter().position(|mob| mob.id == id) else {
            return ItemUse::Nothing;
        };
        let mob = &mut self.list[index];
        if mob.is_dead() {
            return ItemUse::Nothing;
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
        let colour = if self.rng().unit() < 0.5 {
            self.list[first].farm.colour
        } else {
            self.list[second].farm.colour
        };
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
