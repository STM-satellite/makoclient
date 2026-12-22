//! The name an item stack shows (held item name above the hotbar, later the
//! first tooltip line) and its rarity colour.
//!
//! Rules from the Minecraft Wiki (Rarity; Data component format: `custom_name`,
//! `item_name`, `rarity`, `enchantments`, `potion_contents`): a custom name wins
//! over the item name, the name takes the rarity colour where it sets none of
//! its own, and enchantments raise common and uncommon to rare and rare to
//! epic. Components the server leaves out come from the item defaults in the
//! jar's `items.json` report.

use std::collections::HashMap;

use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_world_v774::{ItemRegistry, RegistryLookups};
use serde_json::Value;

use crate::v774_chat::{FlatSpan, MARK_ITALIC, flatten_in, flatten_marked};

type Lang = HashMap<String, String>;

const RARITY_ID: i32 = 12;
const ENCHANTMENTS_ID: i32 = 13;
const POTION_REGISTRY: &str = "minecraft:potion";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rarity {
    Common,
    Uncommon,
    Rare,
    Epic,
}

impl Rarity {
    fn from_id(id: i32) -> Self {
        match id {
            1 => Self::Uncommon,
            2 => Self::Rare,
            3 => Self::Epic,
            _ => Self::Common,
        }
    }

    fn from_name(name: &str) -> Self {
        match name.trim_start_matches("minecraft:") {
            "uncommon" => Self::Uncommon,
            "rare" => Self::Rare,
            "epic" => Self::Epic,
            _ => Self::Common,
        }
    }

    fn enchanted(self) -> Self {
        match self {
            Self::Common | Self::Uncommon => Self::Rare,
            Self::Rare | Self::Epic => Self::Epic,
        }
    }

    pub fn color(self) -> u32 {
        match self {
            Self::Common => 0xffffff,
            Self::Uncommon => 0xffff55,
            Self::Rare => 0x55ffff,
            Self::Epic => 0xff55ff,
        }
    }
}

fn added(slot: &Slot, id: i32) -> Option<&DataComponent> {
    slot.added.iter().find(|component| component.id() == id)
}

fn removed(slot: &Slot, id: i32) -> bool {
    slot.removed.contains(&id)
}

pub(crate) fn defaults<'a>(
    slot: &Slot,
    lookups: &RegistryLookups,
    items: &'a ItemRegistry,
) -> Option<&'a serde_json::Map<String, Value>> {
    let name = registry_name(slot, lookups, items)?;
    items.by_name(name).map(|entry| &entry.components)
}

pub(crate) fn registry_name<'a>(
    slot: &Slot,
    lookups: &'a RegistryLookups,
    items: &'a ItemRegistry,
) -> Option<&'a str> {
    lookups.item_name(slot.item_id).or_else(|| {
        u16::try_from(slot.item_id)
            .ok()
            .and_then(|id| items.name(id))
    })
}

pub fn rarity(slot: &Slot, lookups: &RegistryLookups, items: &ItemRegistry) -> Rarity {
    let base = match added(slot, RARITY_ID) {
        Some(DataComponent::Rarity(id)) => Rarity::from_id(*id),
        _ if removed(slot, RARITY_ID) => Rarity::Common,
        _ => defaults(slot, lookups, items)
            .and_then(|map| map.get("minecraft:rarity"))
            .and_then(Value::as_str)
            .map_or(Rarity::Common, Rarity::from_name),
    };
    let enchanted = match added(slot, ENCHANTMENTS_ID) {
        Some(DataComponent::Enchantments(list)) => !list.is_empty(),
        _ if removed(slot, ENCHANTMENTS_ID) => false,
        _ => defaults(slot, lookups, items)
            .and_then(|map| map.get("minecraft:enchantments"))
            .is_some_and(has_enchantments),
    };
    if enchanted { base.enchanted() } else { base }
}

fn has_enchantments(value: &Value) -> bool {
    match value {
        Value::Object(map) => match map.get("levels") {
            Some(Value::Object(levels)) => !levels.is_empty(),
            Some(_) => false,
            None => !map.is_empty(),
        },
        Value::Array(list) => !list.is_empty(),
        _ => false,
    }
}

fn translated(lang: &Lang, key: &str) -> Option<String> {
    lang.get(key).cloned()
}

/// The `item_name` text of the jar's defaults: a translation key or plain text.
fn default_name(value: &Value, lang: &Lang) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Object(map) => {
            if let Some(key) = map.get("translate").and_then(Value::as_str) {
                let fallback = map.get("fallback").and_then(Value::as_str);
                return translated(lang, key).or_else(|| fallback.map(str::to_string));
            }
            map.get("text").and_then(Value::as_str).map(str::to_string)
        }
        _ => None,
    }
}

/// Potions, splash and lingering potions and tipped arrows are named after
/// their base potion: `item.minecraft.<item>.effect.<potion>`.
fn potion_name(slot: &Slot, item: &str, lookups: &RegistryLookups, lang: &Lang) -> Option<String> {
    if !matches!(
        item,
        "potion" | "splash_potion" | "lingering_potion" | "tipped_arrow"
    ) {
        return None;
    }
    let contents = slot.added.iter().find_map(|component| match component {
        DataComponent::PotionContents(contents) => Some(contents),
        _ => None,
    });
    let base = match contents {
        Some(contents) => match &contents.custom_name {
            Some(name) => name.clone(),
            None => {
                // No base potion, only custom effects: "Uncraftable Potion" (real 1.21.11 client).
                match contents.potion_id {
                    Some(id) => {
                        let name = lookups.name(POTION_REGISTRY, id)?;
                        base_potion(name.trim_start_matches("minecraft:")).to_string()
                    }
                    None => "empty".to_string(),
                }
            }
        },
        None => "empty".to_string(),
    };
    let key = format!("item.minecraft.{item}.effect.{base}");
    // A key the language file lacks shows as the key, as in the real client.
    match translated(lang, &key) {
        Some(text) => Some(text),
        None if contents.is_some_and(|c| c.custom_name.is_some()) => Some(key),
        None => None,
    }
}

/// `long_swiftness` and `strong_swiftness` share the name of `swiftness`.
fn base_potion(name: &str) -> &str {
    name.strip_prefix("long_")
        .or_else(|| name.strip_prefix("strong_"))
        .unwrap_or(name)
}

/// The stack's name as coloured spans; empty for an empty slot.
pub fn display_name(
    slot: &Slot,
    lookups: &RegistryLookups,
    items: &ItemRegistry,
    lang: &Lang,
) -> Vec<FlatSpan> {
    if slot.is_empty() {
        return Vec::new();
    }
    let color = rarity(slot, lookups, items).color();
    for component in &slot.added {
        if let DataComponent::CustomName(name) = component {
            // A name given by a player or server slants, unlike an item_name.
            let spans = flatten_marked(name, lang, color, MARK_ITALIC);
            if !spans.is_empty() {
                return spans;
            }
        }
    }
    for component in &slot.added {
        if let DataComponent::ItemName(name) = component {
            let spans = flatten_in(name, lang, color);
            if !spans.is_empty() {
                return spans;
            }
        }
    }
    let item = registry_name(slot, lookups, items).unwrap_or("");
    let path = item.trim_start_matches("minecraft:");
    let text = potion_name(slot, path, lookups, lang)
        .or_else(|| {
            defaults(slot, lookups, items)
                .and_then(|map| map.get("minecraft:item_name"))
                .and_then(|value| default_name(value, lang))
        })
        .or_else(|| {
            ["item", "block"]
                .iter()
                .find_map(|kind| translated(lang, &format!("{kind}.minecraft.{path}")))
        })
        .unwrap_or_else(|| path.to_string());
    vec![FlatSpan {
        events: None,
        text,
        color,
        bold: false,
        marks: 0,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_protocol::v774::nbt::Nbt;
    use mako_protocol::v774::slot::PotionContents;

    fn registry() -> ItemRegistry {
        ItemRegistry::from_items_report(
            br#"{
                "minecraft:stone": {"components": {"minecraft:item_name": {"translate": "block.minecraft.stone"}, "minecraft:rarity": "common", "minecraft:enchantments": {}}},
                "minecraft:diamond_sword": {"components": {"minecraft:item_name": {"translate": "item.minecraft.diamond_sword"}, "minecraft:rarity": "common", "minecraft:enchantments": {}}},
                "minecraft:golden_apple": {"components": {"minecraft:item_name": {"translate": "item.minecraft.golden_apple"}, "minecraft:rarity": "rare"}},
                "minecraft:potion": {"components": {"minecraft:item_name": {"translate": "item.minecraft.potion"}}}
            }"#,
        )
        .unwrap()
    }

    fn lang() -> Lang {
        [
            ("block.minecraft.stone", "Stone"),
            ("item.minecraft.diamond_sword", "Diamond Sword"),
            ("item.minecraft.golden_apple", "Golden Apple"),
            (
                "item.minecraft.potion.effect.swiftness",
                "Potion of Swiftness",
            ),
            ("item.minecraft.potion.effect.empty", "Uncraftable Potion"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    fn stack(items: &ItemRegistry, name: &str) -> Slot {
        Slot {
            count: 1,
            item_id: i32::from(items.index(name).unwrap()),
            added: Vec::new(),
            removed: Vec::new(),
        }
    }

    fn text(spans: &[FlatSpan]) -> String {
        spans.iter().map(|span| span.text.as_str()).collect()
    }

    #[test]
    fn a_custom_name_is_italic_and_keeps_the_rarity_colour() {
        let items = registry();
        let name = |italic: Option<i8>| {
            let mut fields = vec![("text".to_string(), Nbt::String("Fork".into()))];
            fields.extend(italic.map(|on| ("italic".to_string(), Nbt::Byte(on))));
            let mut slot = stack(&items, "minecraft:golden_apple");
            slot.added = vec![DataComponent::CustomName(Nbt::Compound(fields))];
            display_name(&slot, &RegistryLookups::empty(), &items, &lang())
        };
        assert_eq!(name(None)[0].marks, MARK_ITALIC);
        assert_eq!(name(None)[0].color, 0x55ffff);
        assert_eq!(name(Some(0))[0].marks, 0);
    }

    #[test]
    fn plain_items_use_the_report_name_in_white() {
        let items = registry();
        let spans = display_name(
            &stack(&items, "minecraft:stone"),
            &RegistryLookups::empty(),
            &items,
            &lang(),
        );
        assert_eq!(text(&spans), "Stone");
        assert_eq!(spans[0].color, 0xffffff);
    }

    #[test]
    fn rarity_comes_from_the_defaults_and_enchantments_raise_it() {
        let items = registry();
        let lookups = RegistryLookups::empty();
        let apple = stack(&items, "minecraft:golden_apple");
        assert_eq!(rarity(&apple, &lookups, &items), Rarity::Rare);
        let mut sword = stack(&items, "minecraft:diamond_sword");
        assert_eq!(rarity(&sword, &lookups, &items), Rarity::Common);
        sword.added.push(DataComponent::Enchantments(vec![(0, 1)]));
        assert_eq!(rarity(&sword, &lookups, &items), Rarity::Rare);
        let mut apple = apple;
        apple.added.push(DataComponent::Enchantments(vec![(0, 1)]));
        assert_eq!(rarity(&apple, &lookups, &items), Rarity::Epic);
        let spans = display_name(&sword, &lookups, &items, &lang());
        assert_eq!(spans[0].color, 0x55ffff);
    }

    #[test]
    fn a_sent_rarity_or_a_removed_one_wins_over_the_defaults() {
        let items = registry();
        let lookups = RegistryLookups::empty();
        let mut stone = stack(&items, "minecraft:stone");
        stone.added.push(DataComponent::Rarity(3));
        assert_eq!(rarity(&stone, &lookups, &items), Rarity::Epic);
        let mut apple = stack(&items, "minecraft:golden_apple");
        apple.removed.push(RARITY_ID);
        assert_eq!(rarity(&apple, &lookups, &items), Rarity::Common);
    }

    #[test]
    fn a_custom_name_wins_and_keeps_its_own_colour() {
        let items = registry();
        let mut sword = stack(&items, "minecraft:diamond_sword");
        sword
            .added
            .push(DataComponent::CustomName(Nbt::Compound(vec![
                ("text".to_string(), Nbt::String("Bonk".to_string())),
                ("color".to_string(), Nbt::String("red".to_string())),
            ])));
        let spans = display_name(&sword, &RegistryLookups::empty(), &items, &lang());
        assert_eq!(text(&spans), "Bonk");
        assert_eq!(spans[0].color, 0xff5555);
        let mut plain = stack(&items, "minecraft:diamond_sword");
        plain
            .added
            .push(DataComponent::CustomName(Nbt::String("Stick".to_string())));
        let spans = display_name(&plain, &RegistryLookups::empty(), &items, &lang());
        assert_eq!(text(&spans), "Stick");
        assert_eq!(spans[0].color, 0xffffff);
    }

    #[test]
    fn potions_are_named_after_their_base_potion() {
        let items = registry();
        let mut potion = stack(&items, "minecraft:potion");
        potion
            .added
            .push(DataComponent::PotionContents(Box::new(PotionContents {
                potion_id: None,
                custom_color: None,
                custom_effects: Vec::new(),
                custom_name: Some("swiftness".to_string()),
            })));
        let spans = display_name(&potion, &RegistryLookups::empty(), &items, &lang());
        assert_eq!(text(&spans), "Potion of Swiftness");
        let bare = stack(&items, "minecraft:potion");
        let spans = display_name(&bare, &RegistryLookups::empty(), &items, &lang());
        assert_eq!(text(&spans), "Uncraftable Potion");
        assert_eq!(base_potion("strong_swiftness"), "swiftness");
    }

    #[test]
    fn empty_slots_have_no_name() {
        let items = registry();
        assert!(
            display_name(&Slot::empty(), &RegistryLookups::empty(), &items, &lang()).is_empty()
        );
    }
}
