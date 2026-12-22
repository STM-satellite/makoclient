//! What a right click on an entity does on the client before the server answers: the real
//! client's own answer for every entity type, state, held item and sneak key, written by
//! `tools/gen-entity-use-table.py` from the oracle's probe.

use std::sync::OnceLock;

use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::slot::Slot;
use mako_world_v774::Entity;
use rustc_hash::FxHashMap;

use crate::combat::baby_metadata;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityUse {
    /// Nothing: the click goes on to the held item and the other hand.
    Pass,
    /// An armor stand takes the Interact At and nothing else is sent.
    ConsumeAt,
    /// The entity takes the Interact and the arm swings.
    ConsumeSwing,
    /// The entity takes the Interact without an arm swing.
    ConsumeNoSwing,
}

/// The player who clicks, as far as the answer depends on them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Viewer {
    pub entity_id: i32,
    pub uuid: u128,
    pub sneaking: bool,
    pub creative: bool,
    /// A spectator's click reaches no entity: both packets go out and nothing else happens.
    pub spectator: bool,
}

/// Target and player state the client can see when it decides what an entity click does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntityUseState {
    pub sneaking: bool,
    pub creative: bool,
    pub spectator: bool,
    pub baby: bool,
    pub tamed: bool,
    /// The target's owner is the player.
    pub owned: bool,
    pub saddled: bool,
    /// The body equipment slot holds something (harness, armor, carpet).
    pub equipped: bool,
    /// Health below the maximum.
    pub hurt: bool,
    pub riders: u8,
    pub sheared: bool,
    /// A brown mooshroom.
    pub brown: bool,
    /// The main hand of the target holds an item.
    pub holding: bool,
    /// A panda on its back.
    pub lying: bool,
    pub no_pumpkin: bool,
    pub sleeping: bool,
    /// An item frame already holds an item.
    pub frame_filled: bool,
    /// The player holds the target's lead.
    pub leashed: bool,
    /// Somebody or something else holds it.
    pub led_by_other: bool,
}

impl EntityUseState {
    /// The table's flag bits, in the order of `FLAGS` in the generator.
    fn bits(&self) -> u32 {
        [
            self.baby,
            self.tamed,
            self.owned,
            self.saddled,
            self.equipped,
            self.hurt,
            self.riders > 0,
            self.riders > 1,
            self.sheared,
            self.brown,
            self.holding,
            self.lying,
            self.no_pumpkin,
            self.sleeping,
            false,
            self.creative,
            self.sneaking,
            false,
            self.led_by_other,
            self.leashed,
        ]
        .iter()
        .enumerate()
        .fold(0, |bits, (at, &set)| bits | (u32::from(set) << at))
    }

    /// Read from the entity data, equipment, passengers and lead the client received.
    /// `max_health` is the target's attribute when the server has sent it.
    pub fn from_entity(
        name: &str,
        entity: &Entity,
        max_health: Option<f32>,
        viewer: Viewer,
    ) -> Self {
        let short = name.strip_prefix("minecraft:").unwrap_or(name);
        let byte = |index: u8| match entity.metadata.get(&index) {
            Some(EntityDataValue::Byte(value)) => Some(*value),
            _ => None,
        };
        let flag = |index: u8| {
            matches!(
                entity.metadata.get(&index),
                Some(EntityDataValue::Boolean(true))
            )
        };
        let equipped = |slot: u8| entity.equipment.get(&slot).is_some_and(|s| !s.is_empty());
        // Wolves, cats, parrots and nautiluses keep "tame" in bit 0x04 of index 17, the
        // horse family in 0x02.
        let tame_bit = match short {
            "wolf" | "cat" | "parrot" | "nautilus" | "zombie_nautilus" => 0x04,
            _ => 0x02,
        };
        let max = max_health.or_else(|| table().get(short).and_then(|kind| kind.max_health));
        let hurt = matches!(
            (entity.metadata.get(&9), max),
            (Some(EntityDataValue::Float(health)), Some(max)) if *health < max
        );
        Self {
            sneaking: viewer.sneaking,
            creative: viewer.creative,
            spectator: viewer.spectator,
            baby: baby_metadata(name, entity),
            tamed: byte(17).is_some_and(|flags| flags & tame_bit != 0),
            owned: matches!(
                entity.metadata.get(&18),
                Some(EntityDataValue::OptionalUuid(Some(owner))) if *owner == viewer.uuid
            ),
            saddled: equipped(7),
            equipped: equipped(6),
            hurt,
            riders: u8::try_from(entity.passengers.len()).unwrap_or(u8::MAX),
            sheared: match short {
                "sheep" => byte(17).is_some_and(|flags| flags & 0x10 != 0),
                "bogged" => flag(16),
                _ => false,
            },
            brown: short == "mooshroom"
                && matches!(entity.metadata.get(&17), Some(EntityDataValue::Int(1))),
            holding: equipped(0),
            lying: short == "panda" && byte(22).is_some_and(|flags| flags & 0x10 != 0),
            no_pumpkin: short == "snow_golem" && byte(16).is_some_and(|flags| flags & 0x10 == 0),
            sleeping: matches!(
                entity.metadata.get(&14),
                Some(EntityDataValue::OptionalBlockPos(Some(_)))
            ),
            frame_filled: matches!(short, "item_frame" | "glow_item_frame")
                && matches!(
                    entity.metadata.get(&9),
                    Some(EntityDataValue::ItemStack(stack)) if !stack.is_empty()
                ),
            leashed: entity.leash_holder == Some(viewer.entity_id),
            led_by_other: entity
                .leash_holder
                .is_some_and(|holder| holder != viewer.entity_id),
        }
    }
}

/// The table's name for what a hand holds. `name` is the item's name, `None` for an empty hand.
pub fn held_item_key<'a>(name: Option<&'a str>, stack: &Slot, offhand: bool) -> &'a str {
    let Some(name) = name else {
        return if offhand { "empty_off" } else { "empty" };
    };
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    if short.ends_with("_spawn_egg") {
        "spawn_egg"
    } else if short == "name_tag" && stack.custom_name().is_some() {
        "name_tag+name"
    } else {
        short
    }
}

/// The answers that change when all of `mask`'s state flags are set.
struct Overlay {
    mask: u32,
    /// The answer for every item not listed; without one they keep the earlier answer.
    rest: Option<EntityUse>,
    items: FxHashMap<&'static str, EntityUse>,
}

#[derive(Default)]
struct Kind {
    max_health: Option<f32>,
    /// Fewest flags first.
    overlays: Vec<Overlay>,
}

fn answer(code: &str) -> Option<EntityUse> {
    match code {
        "P" => Some(EntityUse::Pass),
        "A" => Some(EntityUse::ConsumeAt),
        "C" => Some(EntityUse::ConsumeSwing),
        "N" => Some(EntityUse::ConsumeNoSwing),
        _ => None,
    }
}

fn parse(text: &'static str) -> FxHashMap<&'static str, Kind> {
    let mut kinds: FxHashMap<&str, Kind> = FxHashMap::default();
    for line in text.lines() {
        let mut fields = line.split('|');
        let (Some(name), Some(mask), Some(rest)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let kind = kinds.entry(name).or_default();
        if mask == "max" {
            kind.max_health = rest.parse().ok();
            continue;
        }
        let Ok(mask) = u32::from_str_radix(mask, 16) else {
            continue;
        };
        let mut items = FxHashMap::default();
        for group in fields {
            let mut words = group.split(' ');
            if let Some(result) = words.next().and_then(answer) {
                items.extend(words.map(|item| (item, result)));
            }
        }
        kind.overlays.push(Overlay {
            mask,
            rest: answer(rest),
            items,
        });
    }
    kinds
}

fn table() -> &'static FxHashMap<&'static str, Kind> {
    static TABLE: OnceLock<FxHashMap<&'static str, Kind>> = OnceLock::new();
    TABLE.get_or_init(|| parse(include_str!("../data/entity_use.txt")))
}

impl EntityUse {
    /// What a click with `item` (see [`held_item_key`]) does on an entity of type `name`.
    pub fn of_state(name: &str, state: &EntityUseState, item: &str) -> Self {
        let short = name.strip_prefix("minecraft:").unwrap_or(name);
        if state.spectator {
            return Self::Pass;
        }
        // A filled frame turns its item whatever the hand holds; the probe's frames are empty.
        if state.frame_filled {
            return Self::ConsumeSwing;
        }
        let bits = state.bits();
        let mut result = Self::Pass;
        for overlay in table().get(short).into_iter().flat_map(|k| &k.overlays) {
            if overlay.mask & bits == overlay.mask
                && let Some(found) = overlay.items.get(item).copied().or(overlay.rest)
            {
                result = found;
            }
        }
        result
    }
}
