//! The text of an item tooltip: name, the lines of the components that show one
//! (potion effects, fireworks, books, containers, trims, banners, ...),
//! enchantments, lore, attribute changes, `Unbreakable` and the block lists, in
//! the order the real client prints them.

use std::collections::HashMap;

use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::slot::{
    AttributeModifierEntry, DataComponent, ModifierDisplay, PotionContents, Slot, TooltipDisplay,
};
use mako_world_v774::{ItemRegistry, RegistryLookups};

use crate::v774_chat::{FlatSpan, MARK_ITALIC, flatten_in};
use crate::v774_item_name::{defaults, display_name, rarity, registry_name};

type Lang = HashMap<String, String>;

/// `lines` shaped for the chat tooltip box: one span per line.
pub fn spans(lines: Vec<TooltipLine>) -> Vec<Vec<FlatSpan>> {
    lines
        .into_iter()
        .map(|line| {
            vec![FlatSpan {
                text: line.text,
                color: line.color,
                bold: false,
                marks: if line.italic { MARK_ITALIC } else { 0 },
                events: None,
            }]
        })
        .collect()
}

const GRAY: u32 = 0xaaaaaa;
const TOOLTIP_ORDER_TAG: &str = "minecraft:tooltip_order";
const ENCHANTMENT_REGISTRY: &str = "minecraft:enchantment";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TooltipLine {
    pub text: String,
    pub color: u32,
    pub italic: bool,
}

fn roman(lang: &Lang, level: i32) -> String {
    lang.get(&format!("enchantment.level.{level}"))
        .cloned()
        .unwrap_or_else(|| format!("enchantment.level.{level}"))
}

fn enchantment_lines(
    entries: &[(i32, i32)],
    lookups: &RegistryLookups,
    lang: &Lang,
    out: &mut Vec<TooltipLine>,
) {
    // Enchantments in the server's `tooltip_order` tag come first, in tag order;
    // the rest keep the order they arrived in.
    let first = lookups
        .tag(ENCHANTMENT_REGISTRY, TOOLTIP_ORDER_TAG)
        .unwrap_or(&[]);
    let ordered = first
        .iter()
        .filter_map(|id| entries.iter().find(|(entry, _)| entry == id))
        .chain(entries.iter().filter(|(entry, _)| !first.contains(entry)));
    for &(id, level) in ordered {
        let Some(name) = lookups.name(ENCHANTMENT_REGISTRY, id) else {
            continue;
        };
        let (namespace, path) = name.split_once(':').unwrap_or(("minecraft", name));
        let key = format!("enchantment.{namespace}.{path}");
        let mut text = lang.get(&key).cloned().unwrap_or(key);
        if level != 1 || lookups.enchantment_max_level(id).unwrap_or(1) != 1 {
            text.push(' ');
            text.push_str(&roman(lang, level));
        }
        out.push(TooltipLine {
            text,
            color: GRAY,
            italic: false,
        });
    }
}

/// The stack a chat `show_item` hover describes, with the components its tooltip reads.
/// `None` for an item the registry does not know. Anything unreadable is left out.
pub fn hover_stack(
    id: &str,
    count: i32,
    components: Option<&Nbt>,
    lookups: &RegistryLookups,
    items: &ItemRegistry,
) -> Option<Slot> {
    let item_id = items.index(&full_name(id)).map(i32::from)?;
    let mut added = Vec::new();
    if let Some(Nbt::Compound(entries)) = components {
        for (key, value) in entries {
            let component = match key.strip_prefix("minecraft:").unwrap_or(key) {
                "custom_name" => Some(DataComponent::CustomName(value.clone())),
                "item_name" => Some(DataComponent::ItemName(value.clone())),
                "lore" => match value {
                    Nbt::List(lines) => Some(DataComponent::Lore(
                        lines.iter().take(MAX_HOVER_LORE).cloned().collect(),
                    )),
                    _ => None,
                },
                "enchantments" => Some(DataComponent::Enchantments(levels(value, lookups))),
                "stored_enchantments" => {
                    Some(DataComponent::StoredEnchantments(levels(value, lookups)))
                }
                "damage" => whole(value).map(DataComponent::Damage),
                "max_damage" => whole(value).map(DataComponent::MaxDamage),
                "unbreakable" => Some(DataComponent::Unbreakable),
                "rarity" => value
                    .as_str()
                    .and_then(|name| {
                        ["common", "uncommon", "rare", "epic"]
                            .iter()
                            .position(|rarity| *rarity == name)
                    })
                    .map(|rarity| DataComponent::Rarity(rarity as i32)),
                "dyed_color" => {
                    whole(value.get("rgb").unwrap_or(value)).map(DataComponent::DyedColor)
                }
                "tooltip_display" => Some(DataComponent::TooltipDisplay(TooltipDisplay {
                    hide_tooltip: value.get("hide_tooltip").and_then(whole) == Some(1),
                    hidden_components: Vec::new(),
                })),
                "potion_contents" => {
                    let potion = value.get("potion").unwrap_or(value).as_str();
                    Some(DataComponent::PotionContents(Box::new(PotionContents {
                        potion_id: potion
                            .and_then(|name| registry_id(lookups, POTION_REGISTRY, name)),
                        custom_color: value.get("custom_color").and_then(whole),
                        custom_effects: Vec::new(),
                        custom_name: None,
                    })))
                }
                "attribute_modifiers" => Some(DataComponent::AttributeModifiers(modifiers(
                    value.get("modifiers").unwrap_or(value),
                    lookups,
                ))),
                _ => None,
            };
            added.extend(component);
        }
    }
    Some(Slot {
        count: count.max(1),
        item_id,
        added,
        removed: Vec::new(),
    })
}

/// A hover lists no more lore than the game lets an item carry.
const MAX_HOVER_LORE: usize = 256;
/// Past any registry a server sends; the lookup stops at the first missing id anyway.
const MAX_REGISTRY_IDS: i32 = 4096;

fn full_name(id: &str) -> String {
    if id.contains(':') {
        id.to_string()
    } else {
        format!("minecraft:{id}")
    }
}

fn registry_id(lookups: &RegistryLookups, registry: &str, name: &str) -> Option<i32> {
    let name = full_name(name);
    (0..MAX_REGISTRY_IDS)
        .map_while(|id| lookups.name(registry, id).map(|found| (id, found)))
        .find(|(_, found)| *found == name)
        .map(|(id, _)| id)
}

fn whole(value: &Nbt) -> Option<i32> {
    match value {
        Nbt::Byte(v) => Some(i32::from(*v)),
        Nbt::Short(v) => Some(i32::from(*v)),
        Nbt::Int(v) => Some(*v),
        Nbt::Long(v) => i32::try_from(*v).ok(),
        _ => None,
    }
}

fn decimal(value: &Nbt) -> Option<f64> {
    match value {
        Nbt::Float(v) => Some(f64::from(*v)),
        Nbt::Double(v) => Some(*v),
        other => whole(other).map(f64::from),
    }
}

/// `{name: level}`, or the same under `levels`.
fn levels(value: &Nbt, lookups: &RegistryLookups) -> Vec<(i32, i32)> {
    let Nbt::Compound(entries) = value.get("levels").unwrap_or(value) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|(name, level)| {
            Some((
                registry_id(lookups, ENCHANTMENT_REGISTRY, name)?,
                whole(level)?,
            ))
        })
        .collect()
}

fn modifiers(value: &Nbt, lookups: &RegistryLookups) -> Vec<AttributeModifierEntry> {
    let Nbt::List(list) = value else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|entry| {
            let text = |key: &str| entry.get(key).and_then(Nbt::as_str);
            let slot = text("slot").unwrap_or("any");
            Some(AttributeModifierEntry {
                attribute_id: registry_id(lookups, ATTRIBUTE_REGISTRY, text("type")?)?,
                id: text("id").unwrap_or_default().to_string(),
                value: entry.get("amount").and_then(decimal)?,
                operation: match text("operation") {
                    Some("add_multiplied_base") => 1,
                    Some("add_multiplied_total") => 2,
                    _ => 0,
                },
                slot: ATTRIBUTE_SLOTS.iter().position(|name| *name == slot)? as i32,
                display: ModifierDisplay::Default,
            })
        })
        .collect()
}

const RED: u32 = 0xff5555;
const WHITE: u32 = 0xffffff;

/// The tooltip over an enchanting table offer, as the real client shows it (frames of run
/// 50489123115): nothing when the offer has no clue; else the clue ("Efficiency III . . . ?",
/// the name gray and the dots and question mark white), for a player who is not in creative an
/// empty line and then either the level requirement in red when the levels fall short, or the
/// lapis and level costs, gray, the lapis red when the player has too little. Every plain line
/// is gray (168,168,168 in the real frames).
pub fn enchant_offer_lines(
    offer: &crate::v774_containers::EnchantOffer,
    xp_level: i32,
    creative: bool,
    lookups: &RegistryLookups,
    lang: &Lang,
) -> Vec<Vec<FlatSpan>> {
    let span = |text: String, color: u32| FlatSpan {
        text,
        color,
        bold: false,
        marks: 0,
        events: None,
    };
    let mut out = Vec::new();
    let Some(name) = (offer.clue >= 0)
        .then(|| lookups.name(ENCHANTMENT_REGISTRY, offer.clue))
        .flatten()
    else {
        return out;
    };
    let (namespace, path) = name.split_once(':').unwrap_or(("minecraft", name));
    let key = format!("enchantment.{namespace}.{path}");
    let mut text = lang.get(&key).cloned().unwrap_or(key);
    if offer.clue_level >= 0 {
        text.push(' ');
        text.push_str(&roman(lang, offer.clue_level));
    }
    let pattern = lang
        .get("container.enchant.clue")
        .map_or("%s . . . ?", String::as_str);
    let (before, after) = pattern.split_once("%s").unwrap_or(("", pattern));
    let mut clue = Vec::new();
    if !before.is_empty() {
        clue.push(span(before.to_string(), WHITE));
    }
    clue.push(span(text, GRAY));
    clue.push(span(after.to_string(), WHITE));
    out.push(clue);
    if creative {
        return out;
    }
    out.push(vec![span(String::new(), GRAY)]);
    let rows = offer.row as i32 + 1;
    let counted = |one: &str, many: &str, fallback: &str, fallback_many: &str| {
        if rows == 1 {
            lang.get(one).map_or(fallback, String::as_str).to_string()
        } else {
            lang.get(many)
                .map_or(fallback_many, String::as_str)
                .replace("%s", &rows.to_string())
        }
    };
    if xp_level < offer.cost {
        out.push(vec![span(
            lang.get("container.enchant.level.requirement")
                .map_or("Level Requirement: %s", String::as_str)
                .replace("%s", &offer.cost.to_string()),
            RED,
        )]);
    } else {
        out.push(vec![span(
            counted(
                "container.enchant.lapis.one",
                "container.enchant.lapis.many",
                "1 Lapis Lazuli",
                "%s Lapis Lazuli",
            ),
            if offer.lapis >= rows { GRAY } else { RED },
        )]);
        out.push(vec![span(
            counted(
                "container.enchant.level.one",
                "container.enchant.level.many",
                "1 Enchantment Level",
                "%s Enchantment Levels",
            ),
            GRAY,
        )]);
    }
    out
}

const BLUE: u32 = 0x5555ff;
const DARK_PURPLE: u32 = 0xaa00aa;

/// The colour of a trim material's name (Minecraft Wiki, Armor Trim; gold measured on the real
/// client's frame, the others not yet).
fn trim_material_color(material: &str) -> u32 {
    match material {
        "amethyst" => 0x9a5cc6,
        "copper" => 0xb4684d,
        "diamond" => 0x6eecd2,
        "emerald" => 0x11a036,
        "gold" => 0xdeb12d,
        "iron" => 0xececec,
        "lapis" => 0x416e97,
        "netherite" => 0x625859,
        "quartz" => 0xe3d4c4,
        "redstone" => 0x971607,
        "resin" => 0xfc7812,
        _ => GRAY,
    }
}
const DARK_GREEN: u32 = 0x00aa00;
const DARK_GRAY: u32 = 0x555555;

const COMPONENT_UNBREAKABLE: i32 = 4;
const COMPONENT_CAN_PLACE: i32 = 14;
const COMPONENT_CAN_BREAK: i32 = 15;
const COMPONENT_ATTRIBUTES: i32 = 16;
const COMPONENT_ENCHANTMENTS: i32 = 13;
const COMPONENT_LORE: i32 = 11;
const COMPONENT_STORED_ENCHANTMENTS: i32 = 41;

const ATTRIBUTE_REGISTRY: &str = "minecraft:attribute";
const EFFECT_REGISTRY: &str = "minecraft:mob_effect";
const POTION_REGISTRY: &str = "minecraft:potion";
const TRIM_PATTERN_REGISTRY: &str = "minecraft:trim_pattern";
const TRIM_MATERIAL_REGISTRY: &str = "minecraft:trim_material";
const BANNER_PATTERN_REGISTRY: &str = "minecraft:banner_pattern";
const INSTRUMENT_REGISTRY: &str = "minecraft:instrument";

/// `DyeColor` ids in the order the protocol numbers them.
const DYES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// The colour a dye gives a firework star (Minecraft Wiki, Dye: firework colours), `DYES` order.
const FIREWORK_COLORS: [i32; 16] = [
    0x00f0_f0f0,
    0x00ee_7e44,
    0x00c3_4aad,
    0x0066_99d3,
    0x00fa_c82a,
    0x0041_cd34,
    0x00d8_6b98,
    0x0040_4040,
    0x00ab_abab,
    0x0028_6e8f,
    0x007b_2fbe,
    0x0025_4eb1,
    0x0051_3023,
    0x003b_511a,
    0x00b3_312c,
    0x001d_1d21,
];

/// Pattern names by packed id (wire value): low byte 0 small shape / 1 large shape, the next
/// byte the pattern within the shape. Names are the real client's lines for the oracle's fish.
const TROPICAL_PATTERNS_SMALL: [&str; 6] =
    ["kob", "sunstreak", "snooper", "dasher", "brinely", "spotty"];
const TROPICAL_PATTERNS_LARGE: [&str; 6] = [
    "flopper",
    "stripey",
    "glitter",
    "blockfish",
    "betty",
    "clayfish",
];

fn tropical_pattern(id: i32) -> Option<&'static str> {
    let (shape, index) = (id & 0xff, usize::try_from(id >> 8).ok()?);
    match shape {
        0 => TROPICAL_PATTERNS_SMALL.get(index).copied(),
        1 => TROPICAL_PATTERNS_LARGE.get(index).copied(),
        _ => None,
    }
}

const TROPICAL_PREDEFINED: [(&str, &str, &str); 22] = [
    ("stripey", "orange", "gray"),
    ("flopper", "gray", "gray"),
    ("flopper", "gray", "blue"),
    ("clayfish", "white", "gray"),
    ("sunstreak", "blue", "gray"),
    ("kob", "orange", "white"),
    ("spotty", "pink", "light_blue"),
    ("blockfish", "purple", "yellow"),
    ("clayfish", "white", "red"),
    ("spotty", "white", "yellow"),
    ("glitter", "white", "gray"),
    ("clayfish", "white", "orange"),
    ("dasher", "cyan", "pink"),
    ("brinely", "lime", "light_blue"),
    ("betty", "red", "white"),
    ("snooper", "gray", "red"),
    ("blockfish", "red", "white"),
    ("flopper", "white", "yellow"),
    ("kob", "red", "white"),
    ("sunstreak", "gray", "white"),
    ("dasher", "cyan", "yellow"),
    ("flopper", "yellow", "yellow"),
];

const ATTRIBUTE_SLOTS: [&str; 11] = [
    "any", "mainhand", "offhand", "hand", "feet", "legs", "chest", "head", "armor", "body",
    "saddle",
];

/// The effects of each potion: (effect, duration in ticks, amplifier). Instant effects have a
/// duration of 1 (Minecraft Wiki, Potion).
fn potion_effects(name: &str) -> &'static [(&'static str, i32, i32)] {
    match name {
        "night_vision" => &[("night_vision", 3600, 0)],
        "long_night_vision" => &[("night_vision", 9600, 0)],
        "invisibility" => &[("invisibility", 3600, 0)],
        "long_invisibility" => &[("invisibility", 9600, 0)],
        "leaping" => &[("jump_boost", 3600, 0)],
        "long_leaping" => &[("jump_boost", 9600, 0)],
        "strong_leaping" => &[("jump_boost", 1800, 1)],
        "fire_resistance" => &[("fire_resistance", 3600, 0)],
        "long_fire_resistance" => &[("fire_resistance", 9600, 0)],
        "swiftness" => &[("speed", 3600, 0)],
        "long_swiftness" => &[("speed", 9600, 0)],
        "strong_swiftness" => &[("speed", 1800, 1)],
        "slowness" => &[("slowness", 1800, 0)],
        "long_slowness" => &[("slowness", 4800, 0)],
        "strong_slowness" => &[("slowness", 400, 3)],
        "turtle_master" => &[("slowness", 400, 3), ("resistance", 400, 2)],
        "long_turtle_master" => &[("slowness", 800, 3), ("resistance", 800, 2)],
        "strong_turtle_master" => &[("slowness", 400, 5), ("resistance", 400, 3)],
        "water_breathing" => &[("water_breathing", 3600, 0)],
        "long_water_breathing" => &[("water_breathing", 9600, 0)],
        "healing" => &[("instant_health", 1, 0)],
        "strong_healing" => &[("instant_health", 1, 1)],
        "harming" => &[("instant_damage", 1, 0)],
        "strong_harming" => &[("instant_damage", 1, 1)],
        "poison" => &[("poison", 900, 0)],
        "long_poison" => &[("poison", 1800, 0)],
        "strong_poison" => &[("poison", 432, 1)],
        "regeneration" => &[("regeneration", 900, 0)],
        "long_regeneration" => &[("regeneration", 1800, 0)],
        "strong_regeneration" => &[("regeneration", 450, 1)],
        "strength" => &[("strength", 3600, 0)],
        "long_strength" => &[("strength", 9600, 0)],
        "strong_strength" => &[("strength", 1800, 1)],
        "weakness" => &[("weakness", 1800, 0)],
        "long_weakness" => &[("weakness", 4800, 0)],
        "luck" => &[("luck", 6000, 0)],
        "slow_falling" => &[("slow_falling", 1800, 0)],
        "long_slow_falling" => &[("slow_falling", 4800, 0)],
        "wind_charged" => &[("wind_charged", 3600, 0)],
        "weaving" => &[("weaving", 3600, 0)],
        "oozing" => &[("oozing", 3600, 0)],
        "infested" => &[("infested", 3600, 0)],
        _ => &[],
    }
}

/// The colour of a potion: its custom colour, else the effects' colours averaged by amplifier + 1
/// (Minecraft Wiki, Potion; no effects is the water colour 0x385DC6).
pub fn potion_color(
    contents: &mako_protocol::v774::slot::PotionContents,
    lookups: &RegistryLookups,
) -> u32 {
    const WATER: u32 = 0x385dc6;
    if let Some(color) = contents.custom_color {
        return color as u32 & 0xff_ffff;
    }
    let (mut sum, mut weight) = ([0u32; 3], 0u32);
    let mut add = |name: &str, amplifier: i32| {
        let color = crate::v774_effect_colors::effect_color(&format!("minecraft:{name}"));
        let w = (amplifier + 1).max(1) as u32;
        sum[0] += w * ((color >> 16) & 0xff);
        sum[1] += w * ((color >> 8) & 0xff);
        sum[2] += w * (color & 0xff);
        weight += w;
    };
    if let Some(base) = contents
        .potion_id
        .and_then(|id| lookups.name(POTION_REGISTRY, id))
    {
        for (effect, _, amplifier) in potion_effects(base.trim_start_matches("minecraft:")) {
            add(effect, *amplifier);
        }
    }
    for custom in &contents.custom_effects {
        if let Some(effect) = lookups.name(EFFECT_REGISTRY, custom.id) {
            add(
                effect.trim_start_matches("minecraft:"),
                custom.details.amplifier,
            );
        }
    }
    if weight == 0 {
        return WATER;
    }
    (sum[0] / weight) << 16 | (sum[1] / weight) << 8 | (sum[2] / weight)
}

fn effect_is_instant(path: &str) -> bool {
    matches!(path, "instant_health" | "instant_damage")
}

fn effect_is_harmful(path: &str) -> bool {
    matches!(
        path,
        "slowness"
            | "mining_fatigue"
            | "instant_damage"
            | "nausea"
            | "blindness"
            | "hunger"
            | "weakness"
            | "poison"
            | "wither"
            | "levitation"
            | "unluck"
            | "darkness"
            | "infested"
            | "oozing"
            | "weaving"
            | "wind_charged"
    )
}

/// What an effect does to attributes per level: (attribute, amount, operation).
fn effect_modifier(path: &str) -> Option<(&'static str, f64, i32)> {
    Some(match path {
        "speed" => ("movement_speed", 0.2, 2),
        "slowness" => ("movement_speed", -0.15, 2),
        "haste" => ("attack_speed", 0.1, 2),
        "mining_fatigue" => ("attack_speed", -0.1, 2),
        "strength" => ("attack_damage", 3.0, 0),
        "weakness" => ("attack_damage", -4.0, 0),
        "health_boost" => ("max_health", 4.0, 0),
        "absorption" => ("max_absorption", 4.0, 0),
        "luck" => ("luck", 1.0, 0),
        "unluck" => ("luck", -1.0, 0),
        "invisibility" => ("waypoint_transmit_range", -1.0, 2),
        "jump_boost" => ("safe_fall_distance", 1.0, 0),
        _ => return None,
    })
}

fn tr(lang: &Lang, key: &str) -> String {
    lang.get(key).cloned().unwrap_or_else(|| key.to_string())
}

fn split_name(name: &str) -> (&str, &str) {
    name.split_once(':').unwrap_or(("minecraft", name))
}

/// `#.##`: up to two decimals, no trailing zeros.
fn number(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    let mut text = format!("{rounded:.2}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" { "0".into() } else { text }
}

fn plain(spans: Vec<FlatSpan>) -> String {
    spans.into_iter().map(|span| span.text).collect()
}

/// A duration the way potion lines show it: `mm:ss`, or `hh:mm:ss` from an hour on.
fn duration_text(ticks: i64) -> String {
    let seconds = ticks.max(0) / 20;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn effect_line(
    path: &str,
    ticks: i32,
    amplifier: i32,
    scale: f32,
    lang: &Lang,
    out: &mut Vec<TooltipLine>,
) {
    let (namespace, path) = split_name(path);
    let mut text = tr(lang, &format!("effect.{namespace}.{path}"));
    if amplifier > 0 {
        text.push(' ');
        text.push_str(&tr(lang, &format!("potion.potency.{amplifier}")));
    }
    if !(effect_is_instant(path) && ticks == 1) {
        let shown = if ticks < 0 {
            tr(lang, "effect.duration.infinite")
        } else {
            duration_text((f64::from(ticks) * f64::from(scale)).floor() as i64)
        };
        text = format!("{text} ({shown})");
    }
    let color = if effect_is_harmful(path) { RED } else { BLUE };
    out.push(TooltipLine {
        text,
        color,
        italic: false,
    });
}

/// One attribute change as a line: `+3 Armor`, `-4 Attack Damage`, `+40% Speed`, and the
/// base values of weapons as ` 7 Attack Damage` in dark green.
fn modifier_line(
    attribute: &str,
    amount: f64,
    operation: i32,
    base: Option<f64>,
    lang: &Lang,
) -> Option<TooltipLine> {
    let (_, path) = split_name(attribute);
    let name = tr(lang, &format!("attribute.name.{path}"));
    let (mut value, percent) = match operation {
        0 => (amount, false),
        _ => (amount * 100.0, true),
    };
    if let Some(base) = base {
        let text = format!("{} {name}", number(value + base));
        return Some(TooltipLine {
            text: format!(" {text}"),
            color: DARK_GREEN,
            italic: false,
        });
    }
    if path == "knockback_resistance" && !percent {
        value *= 10.0;
    }
    if value == 0.0 {
        return None;
    }
    let negative = value < 0.0;
    let kind = if percent { 1 } else { 0 };
    let key = format!(
        "attribute.modifier.{}.{kind}",
        if negative { "take" } else { "plus" }
    );
    let fallback = match (negative, percent) {
        (false, false) => "+%s %s",
        (true, false) => "-%s %s",
        (false, true) => "+%s%% %s",
        (true, true) => "-%s%% %s",
    };
    let text = lang
        .get(&key)
        .map_or(fallback, String::as_str)
        .replacen("%s", &number(value.abs()), 1)
        .replacen("%s", &name, 1)
        .replace("%%", "%");
    Some(TooltipLine {
        text,
        color: if negative { RED } else { BLUE },
        italic: false,
    })
}

fn component(slot: &Slot, id: i32) -> Option<&DataComponent> {
    slot.added.iter().find(|c| c.id() == id)
}

fn hidden(slot: &Slot, id: i32) -> bool {
    slot.added.iter().any(|c| {
        matches!(c, DataComponent::TooltipDisplay(display) if display.hidden_components.contains(&id))
    })
}

fn color_names(colors: &[i32], lang: &Lang) -> String {
    let named = |color: i32| {
        FIREWORK_COLORS
            .iter()
            .position(|dye| *dye == color)
            .map_or_else(
                || tr(lang, "item.minecraft.firework_star.custom_color"),
                |index| {
                    tr(
                        lang,
                        &format!("item.minecraft.firework_star.{}", DYES[index]),
                    )
                },
            )
    };
    colors
        .iter()
        .map(|color| named(*color))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The lines of one firework explosion: the shape, the colours, the fade and the effects.
fn explosion_lines(
    explosion: &mako_protocol::v774::slot::FireworkExplosion,
    indent: &str,
    lang: &Lang,
    out: &mut Vec<TooltipLine>,
) {
    let shape = ["small_ball", "large_ball", "star", "creeper", "burst"]
        .get(usize::try_from(explosion.shape).unwrap_or(usize::MAX))
        .map_or_else(
            || tr(lang, "item.minecraft.firework_star.shape"),
            |shape| tr(lang, &format!("item.minecraft.firework_star.shape.{shape}")),
        );
    let mut push = |text: String, indent: &str| {
        out.push(TooltipLine {
            text: format!("{indent}{text}"),
            color: GRAY,
            italic: false,
        });
    };
    push(shape, "");
    if !explosion.colors.is_empty() {
        push(color_names(&explosion.colors, lang), indent);
    }
    if !explosion.fade_colors.is_empty() {
        push(
            format!(
                "{} {}",
                tr(lang, "item.minecraft.firework_star.fade_to"),
                color_names(&explosion.fade_colors, lang)
            ),
            indent,
        );
    }
    if explosion.has_trail {
        push(tr(lang, "item.minecraft.firework_star.trail"), indent);
    }
    if explosion.has_twinkle {
        push(tr(lang, "item.minecraft.firework_star.flicker"), indent);
    }
}

fn holder_name(
    holder: &mako_protocol::v774::slot::RegistryHolder<impl Sized>,
    registry: &str,
    lookups: &RegistryLookups,
) -> Option<String> {
    match holder {
        mako_protocol::v774::slot::RegistryHolder::Registry(id) => {
            lookups.name(registry, *id).map(str::to_string)
        }
        mako_protocol::v774::slot::RegistryHolder::Direct(_) => None,
    }
}

fn item_text(slot: &Slot, lookups: &RegistryLookups, items: &ItemRegistry, lang: &Lang) -> String {
    plain(display_name(slot, lookups, items, lang))
}

/// The lines a filled map adds under its name: its id, then "Locked" for a locked map. The
/// real client shows no zoom line without advanced tooltips (measured with an unlocked map of
/// scale 2). `locked` is known once the map's data has arrived.
pub fn map_lines(slot: &Slot, locked: Option<bool>, lang: &Lang, out: &mut Vec<TooltipLine>) {
    let Some(id) = slot.added.iter().find_map(|c| match c {
        DataComponent::MapId(id) => Some(*id),
        _ => None,
    }) else {
        return;
    };
    let text =
        |key: &str, fallback: &str| lang.get(key).cloned().unwrap_or_else(|| fallback.into());
    let Some(locked) = locked else {
        // Without its data the map is just "Unknown Map" (real frame: an unlocked map the
        // server never sent).
        out.insert(
            1.min(out.len()),
            TooltipLine {
                text: text("filled_map.unknown", "Unknown Map"),
                color: GRAY,
                italic: false,
            },
        );
        return;
    };
    out.insert(
        1.min(out.len()),
        TooltipLine {
            text: text("filled_map.id", "Id #%s").replace("%s", &id.to_string()),
            color: GRAY,
            italic: false,
        },
    );
    if locked {
        out.insert(
            2.min(out.len()),
            TooltipLine {
                text: text("filled_map.locked", "Locked"),
                color: GRAY,
                italic: false,
            },
        );
    }
}

/// The tooltip of `slot` as plain lines with their base colour; empty for an empty slot.
/// What advanced tooltips (F3+H) add under an item's lines: its wear and its id.
pub fn advanced_lines(
    slot: &Slot,
    lookups: &RegistryLookups,
    items: &ItemRegistry,
    lang: &Lang,
    out: &mut Vec<TooltipLine>,
) {
    let mut line = |text: String, color: u32| {
        out.push(TooltipLine {
            text,
            color,
            italic: false,
        });
    };
    let (damage, max) = crate::v774_hud_mods::durability(slot, items);
    if damage > 0 && max > 0 {
        let text = tr(lang, "item.durability")
            .replacen("%s", &(max - damage).max(0).to_string(), 1)
            .replacen("%s", &max.to_string(), 1);
        line(text, WHITE);
    }
    if let Some(id) = registry_name(slot, lookups, items) {
        line(id.to_string(), DARK_GRAY);
    }
    // The count of a patched stack needs the id of every component's name, which we lack.
    if slot.added.is_empty()
        && slot.removed.is_empty()
        && let Some(defaults) = crate::v774_item_name::defaults(slot, lookups, items)
    {
        let text = tr(lang, "item.components").replacen("%s", &defaults.len().to_string(), 1);
        line(text, DARK_GRAY);
    }
}

pub fn lines(
    slot: &Slot,
    lookups: &RegistryLookups,
    items: &ItemRegistry,
    lang: &Lang,
) -> Vec<TooltipLine> {
    use mako_protocol::v774::slot::{EitherHolder, ProfileKind, RegistryHolder};

    if slot.is_empty()
        || slot
            .added
            .iter()
            .any(|c| matches!(c, DataComponent::TooltipDisplay(display) if display.hide_tooltip))
    {
        return Vec::new();
    }
    let item = registry_name(slot, lookups, items)
        .unwrap_or("")
        .trim_start_matches("minecraft:")
        .to_string();
    let mut out = Vec::new();
    let mut name = item_text(slot, lookups, items, lang);
    let mut has_custom_name = false;
    for c in &slot.added {
        match c {
            DataComponent::CustomName(_) | DataComponent::ItemName(_) => has_custom_name = true,
            DataComponent::WrittenBookContent(book) if !book.title.raw.is_empty() => {
                name = book.title.raw.clone();
            }
            DataComponent::BaseColor(color) if item == "shield" && !has_custom_name => {
                if let Some(dye) = usize::try_from(*color).ok().and_then(|i| DYES.get(i)) {
                    name = tr(lang, &format!("item.minecraft.shield.{dye}"));
                }
            }
            DataComponent::LodestoneTracker(_) if item == "compass" && !has_custom_name => {
                name = tr(lang, "item.minecraft.lodestone_compass");
            }
            DataComponent::Profile(profile) if item == "player_head" && !has_custom_name => {
                let player = match &profile.profile {
                    ProfileKind::Partial { name: Some(n), .. }
                    | ProfileKind::Complete { name: n, .. } => Some(n.clone()),
                    ProfileKind::Partial { .. } => None,
                };
                if let Some(player) = player {
                    name = tr(lang, "block.minecraft.player_head.named").replace("%s", &player);
                }
            }
            _ => {}
        }
    }
    out.push(TooltipLine {
        text: name,
        color: rarity(slot, lookups, items).color(),
        italic: slot
            .added
            .iter()
            .any(|c| matches!(c, DataComponent::CustomName(_))),
    });
    let shown = |id: i32| !hidden(slot, id);
    let gray = |text: String| TooltipLine {
        text,
        color: GRAY,
        italic: false,
    };

    // Potions: the base potion's effects, then the stack's own, then their attribute changes.
    let potion_item = matches!(
        item.as_str(),
        "potion" | "splash_potion" | "lingering_potion" | "tipped_arrow"
    );
    let scale = slot
        .added
        .iter()
        .find_map(|c| match c {
            DataComponent::PotionDurationScale(scale) => Some(*scale),
            _ => None,
        })
        .or_else(|| {
            defaults(slot, lookups, items)
                .and_then(|map| map.get("minecraft:potion_duration_scale"))
                .and_then(serde_json::Value::as_f64)
                .map(|scale| scale as f32)
        })
        .unwrap_or(1.0);
    let mut applied: Vec<(String, i32)> = Vec::new();
    if let Some(DataComponent::PotionContents(contents)) = component(slot, 49) {
        let mut any = false;
        if let Some(base) = contents
            .potion_id
            .and_then(|id| lookups.name(POTION_REGISTRY, id))
        {
            for (effect, ticks, amplifier) in potion_effects(base.trim_start_matches("minecraft:"))
            {
                effect_line(effect, *ticks, *amplifier, scale, lang, &mut out);
                applied.push(((*effect).to_string(), *amplifier));
                any = true;
            }
        }
        for custom in &contents.custom_effects {
            if let Some(effect) = lookups.name(EFFECT_REGISTRY, custom.id) {
                let path = effect.trim_start_matches("minecraft:");
                effect_line(
                    path,
                    custom.details.duration,
                    custom.details.amplifier,
                    scale,
                    lang,
                    &mut out,
                );
                applied.push((path.to_string(), custom.details.amplifier));
                any = true;
            }
        }
        if !any {
            out.push(gray(tr(lang, "effect.none")));
        }
    } else if potion_item && !removed_has(slot, 49) {
        out.push(gray(tr(lang, "effect.none")));
    }
    if let Some(DataComponent::OminousBottleAmplifier(level)) = component(slot, 61) {
        effect_line("bad_omen", 120_000, *level, 1.0, lang, &mut out);
    }
    if !applied.is_empty() {
        let mut modifiers = Vec::new();
        for (effect, amplifier) in &applied {
            if let Some((attribute, per_level, operation)) = effect_modifier(effect)
                && let Some(line) = modifier_line(
                    attribute,
                    per_level * f64::from(amplifier + 1),
                    operation,
                    None,
                    lang,
                )
            {
                modifiers.push(line);
            }
        }
        if !modifiers.is_empty() {
            out.push(gray(String::new()));
            out.push(TooltipLine {
                text: tr(lang, "potion.whenDrank"),
                color: DARK_PURPLE,
                italic: false,
            });
            out.extend(modifiers);
        }
    }

    if matches!(item.as_str(), "spawner" | "trial_spawner")
        && !slot
            .added
            .iter()
            .any(|c| matches!(c, DataComponent::BlockEntityData(..)))
    {
        out.push(gray(String::new()));
        out.push(gray(tr(lang, "block.minecraft.spawner.desc1")));
        out.push(TooltipLine {
            text: format!(" {}", tr(lang, "block.minecraft.spawner.desc2")),
            color: BLUE,
            italic: false,
        });
    }

    for c in &slot.added {
        match c {
            DataComponent::Fireworks(fireworks) => {
                out.push(gray(format!(
                    "{} {}",
                    tr(lang, "item.minecraft.firework_rocket.flight"),
                    fireworks.flight_duration
                )));
                for explosion in &fireworks.explosions {
                    explosion_lines(explosion, "  ", lang, &mut out);
                }
            }
            DataComponent::FireworkExplosion(explosion) => {
                explosion_lines(explosion, "", lang, &mut out);
            }
            DataComponent::WrittenBookContent(book) => {
                if !book.author.is_empty() {
                    out.push(gray(
                        tr(lang, "book.byAuthor").replace("%1$s", &book.author),
                    ));
                }
                let generation = book.generation.clamp(0, 3);
                out.push(gray(tr(lang, &format!("book.generation.{generation}"))));
            }
            DataComponent::Container(contents) => {
                let mut shown_count = 0;
                let mut more = 0;
                for stack in contents.iter().filter(|stack| !stack.is_empty()) {
                    if shown_count < 5 {
                        shown_count += 1;
                        out.push(TooltipLine {
                            text: tr(lang, "container.shulkerBox.itemCount")
                                .replacen("%s", &item_text(stack, lookups, items, lang), 1)
                                .replacen("%s", &stack.count.to_string(), 1),
                            color: WHITE,
                            italic: false,
                        });
                    } else {
                        more += 1;
                    }
                }
                if more > 0 {
                    out.push(TooltipLine {
                        text: tr(lang, "container.shulkerBox.more")
                            .replace("%s", &more.to_string()),
                        color: WHITE,
                        italic: true,
                    });
                }
            }
            DataComponent::DyedColor(_) if shown(42) => out.push(TooltipLine {
                text: tr(lang, "item.dyed"),
                color: GRAY,
                italic: true,
            }),
            DataComponent::Trim(trim) if shown(54) => {
                out.push(gray(tr(lang, "item.minecraft.smithing_template.upgrade")));
                // Both lines take the colour of the trim material.
                let material = holder_name(&trim.material, TRIM_MATERIAL_REGISTRY, lookups);
                let color = material
                    .as_deref()
                    .map_or(GRAY, |name| trim_material_color(split_name(name).1));
                if let Some(pattern) = holder_name(&trim.pattern, TRIM_PATTERN_REGISTRY, lookups) {
                    let (ns, path) = split_name(&pattern);
                    out.push(TooltipLine {
                        text: format!(" {}", tr(lang, &format!("trim_pattern.{ns}.{path}"))),
                        color,
                        italic: false,
                    });
                }
                if let Some(material) = material {
                    let (ns, path) = split_name(&material);
                    out.push(TooltipLine {
                        text: format!(" {}", tr(lang, &format!("trim_material.{ns}.{path}"))),
                        color,
                        italic: false,
                    });
                }
            }
            DataComponent::ChargedProjectiles(list) => {
                if let Some(stack) = list.iter().find(|stack| !stack.is_empty()) {
                    out.push(gray(format!(
                        "{} [{}]",
                        tr(lang, "item.minecraft.crossbow.projectile"),
                        item_text(stack, lookups, items, lang)
                    )));
                    // A loaded firework rocket lists its flight and stars, indented (real client).
                    for c in &stack.added {
                        if let DataComponent::Fireworks(fireworks) = c {
                            out.push(gray(format!(
                                "  {} {}",
                                tr(lang, "item.minecraft.firework_rocket.flight"),
                                fireworks.flight_duration
                            )));
                            for explosion in &fireworks.explosions {
                                explosion_lines(explosion, "    ", lang, &mut out);
                            }
                        }
                    }
                }
            }
            DataComponent::Instrument(instrument) => {
                let key = match &**instrument {
                    EitherHolder::Holder(RegistryHolder::Registry(id)) => {
                        lookups.name(INSTRUMENT_REGISTRY, *id).map(str::to_string)
                    }
                    EitherHolder::Key(key) => Some(key.clone()),
                    EitherHolder::Holder(RegistryHolder::Direct(_)) => None,
                };
                if let Some(key) = key {
                    let (ns, path) = split_name(&key);
                    out.push(gray(tr(lang, &format!("instrument.{ns}.{path}"))));
                }
            }
            DataComponent::JukeboxPlayable(song) => {
                let text = match &**song {
                    // A client that knows the server's data pack gets no entry data: the title
                    // is then the language entry named after the song.
                    EitherHolder::Holder(RegistryHolder::Registry(id)) => lookups
                        .jukebox_song(*id)
                        .map(|song| plain(flatten_in(&song.description, lang, GRAY)))
                        .filter(|text| !text.is_empty())
                        .or_else(|| {
                            let name = lookups.name("minecraft:jukebox_song", *id)?;
                            let (ns, path) = split_name(name);
                            Some(tr(lang, &format!("jukebox_song.{ns}.{path}")))
                        }),
                    EitherHolder::Holder(RegistryHolder::Direct(data)) => {
                        Some(plain(flatten_in(&data.description, lang, GRAY)))
                    }
                    EitherHolder::Key(key) => {
                        let (ns, path) = split_name(key);
                        Some(tr(lang, &format!("jukebox_song.{ns}.{path}")))
                    }
                };
                if let Some(text) = text {
                    out.push(gray(text));
                }
            }
            DataComponent::Profile(profile) if item == "player_head" => {
                if matches!(profile.profile, ProfileKind::Partial { .. }) {
                    out.push(gray(tr(lang, "component.profile.dynamic")));
                }
            }
            DataComponent::BannerPatterns(layers) => {
                for layer in layers {
                    let Some(pattern) =
                        holder_name(&layer.pattern, BANNER_PATTERN_REGISTRY, lookups)
                    else {
                        continue;
                    };
                    let (ns, path) = split_name(&pattern);
                    let Some(dye) = usize::try_from(layer.color).ok().and_then(|i| DYES.get(i))
                    else {
                        continue;
                    };
                    out.push(gray(tr(lang, &format!("block.{ns}.banner.{path}.{dye}"))));
                }
            }
            DataComponent::Bees(bees) => {
                out.push(gray(
                    tr(lang, "container.beehive.bees")
                        .replacen("%s", &bees.len().to_string(), 1)
                        .replacen("%s", "3", 1),
                ));
            }
            DataComponent::BlockState(states) => {
                if let Some((_, level)) = states.iter().find(|(key, _)| key == "honey_level") {
                    out.push(gray(
                        tr(lang, "container.beehive.honey")
                            .replacen("%s", level, 1)
                            .replacen("%s", "5", 1),
                    ));
                }
            }
            _ => {}
        }
    }
    tropical_fish_lines(slot, lang, &mut out);

    if shown(COMPONENT_ENCHANTMENTS) || shown(COMPONENT_STORED_ENCHANTMENTS) {
        for c in &slot.added {
            match c {
                DataComponent::Enchantments(entries) if shown(COMPONENT_ENCHANTMENTS) => {
                    enchantment_lines(entries, lookups, lang, &mut out);
                }
                DataComponent::StoredEnchantments(entries)
                    if shown(COMPONENT_STORED_ENCHANTMENTS) =>
                {
                    enchantment_lines(entries, lookups, lang, &mut out);
                }
                _ => {}
            }
        }
    }
    if let Some(DataComponent::Lore(list)) = component(slot, COMPONENT_LORE) {
        for line in list {
            out.push(TooltipLine {
                text: plain(flatten_in(line, lang, DARK_PURPLE)),
                color: DARK_PURPLE,
                italic: true,
            });
        }
    }
    if shown(COMPONENT_ATTRIBUTES) {
        attribute_lines(slot, lookups, items, lang, &mut out);
    }
    if shown(COMPONENT_UNBREAKABLE) && component(slot, COMPONENT_UNBREAKABLE).is_some() {
        out.push(TooltipLine {
            text: tr(lang, "item.unbreakable"),
            color: BLUE,
            italic: false,
        });
    }
    for (id, header_key) in [
        (COMPONENT_CAN_BREAK, "item.canBreak"),
        (COMPONENT_CAN_PLACE, "item.canPlace"),
    ] {
        let list = match component(slot, id) {
            Some(DataComponent::CanBreak(list) | DataComponent::CanPlaceOn(list)) if shown(id) => {
                list
            }
            _ => continue,
        };
        out.push(gray(String::new()));
        out.push(TooltipLine {
            text: tr(lang, header_key),
            color: GRAY,
            italic: false,
        });
        for predicate in list {
            match &predicate.blocks {
                Some(mako_protocol::v774::slot::HolderSet::Ids(ids)) => {
                    for id in ids {
                        if let Some(block) = lookups.block_name(*id) {
                            let (ns, path) = split_name(block);
                            out.push(TooltipLine {
                                text: tr(lang, &format!("block.{ns}.{path}")),
                                color: DARK_GRAY,
                                italic: false,
                            });
                        }
                    }
                }
                Some(mako_protocol::v774::slot::HolderSet::Tag(tag)) => {
                    out.push(TooltipLine {
                        text: format!("#{tag}"),
                        color: DARK_GRAY,
                        italic: false,
                    });
                }
                None => {}
            }
        }
    }
    out
}

fn removed_has(slot: &Slot, id: i32) -> bool {
    slot.removed.contains(&id)
}

fn tropical_fish_lines(slot: &Slot, lang: &Lang, out: &mut Vec<TooltipLine>) {
    let mut pattern = None;
    let (mut base, mut pattern_color) = (None, None);
    for c in &slot.added {
        match c {
            DataComponent::TropicalFishPattern(id) => pattern = Some(*id),
            DataComponent::TropicalFishBaseColor(id) => base = Some(*id),
            DataComponent::TropicalFishPatternColor(id) => pattern_color = Some(*id),
            _ => {}
        }
    }
    let dye = |id: i32| {
        usize::try_from(id)
            .ok()
            .and_then(|i| DYES.get(i))
            .map(|dye| tr(lang, &format!("color.minecraft.{dye}")))
    };
    let pattern_name = pattern.and_then(tropical_pattern);
    let color_name = |id: Option<i32>| {
        id.and_then(|id| usize::try_from(id).ok())
            .and_then(|i| DYES.get(i))
    };
    // The 22 fish the game names: one line with that name, nothing else (real 1.21.11 client).
    if let (Some(pattern), Some(base), Some(over)) =
        (pattern_name, color_name(base), color_name(pattern_color))
        && let Some(index) = TROPICAL_PREDEFINED
            .iter()
            .position(|known| *known == (pattern, *base, *over))
    {
        out.push(TooltipLine {
            text: tr(
                lang,
                &format!("entity.minecraft.tropical_fish.predefined.{index}"),
            ),
            color: GRAY,
            italic: true,
        });
        return;
    }
    if let Some(pattern) = pattern_name {
        out.push(TooltipLine {
            text: tr(
                lang,
                &format!("entity.minecraft.tropical_fish.type.{pattern}"),
            ),
            color: GRAY,
            italic: true,
        });
    }
    if let (Some(base), Some(over)) = (base.and_then(dye), pattern_color.and_then(dye)) {
        let text = if base == over {
            base
        } else {
            format!("{base}, {over}")
        };
        out.push(TooltipLine {
            text,
            color: GRAY,
            italic: true,
        });
    }
}

/// The attribute lines: grouped by slot in the game's order, each group under its header.
fn attribute_lines(
    slot: &Slot,
    lookups: &RegistryLookups,
    items: &ItemRegistry,
    lang: &Lang,
    out: &mut Vec<TooltipLine>,
) {
    // (attribute path, amount, operation, slot, base weapon value)
    let mut entries: Vec<(String, f64, i32, usize, bool)> = Vec::new();
    if let Some(DataComponent::AttributeModifiers(list)) = component(slot, COMPONENT_ATTRIBUTES) {
        for entry in list {
            let Some(attribute) = lookups.name(ATTRIBUTE_REGISTRY, entry.attribute_id) else {
                continue;
            };
            if matches!(
                entry.display,
                mako_protocol::v774::slot::ModifierDisplay::Hidden
            ) {
                continue;
            }
            entries.push((
                attribute.to_string(),
                entry.value,
                entry.operation,
                usize::try_from(entry.slot).unwrap_or(0),
                is_base_modifier(&entry.id),
            ));
        }
    } else if !slot.removed.contains(&COMPONENT_ATTRIBUTES) {
        let list = defaults(slot, lookups, items)
            .and_then(|map| map.get("minecraft:attribute_modifiers"))
            .and_then(serde_json::Value::as_array);
        for entry in list.into_iter().flatten() {
            let (Some(kind), Some(amount)) = (entry["type"].as_str(), entry["amount"].as_f64())
            else {
                continue;
            };
            let operation = match entry["operation"].as_str() {
                Some("add_multiplied_base") => 1,
                Some("add_multiplied_total") => 2,
                _ => 0,
            };
            let group = entry["slot"].as_str().unwrap_or("any");
            let Some(group) = ATTRIBUTE_SLOTS.iter().position(|name| *name == group) else {
                continue;
            };
            entries.push((
                kind.to_string(),
                amount,
                operation,
                group,
                entry["id"].as_str().is_some_and(is_base_modifier),
            ));
        }
    }
    for (group, group_name) in ATTRIBUTE_SLOTS.iter().enumerate() {
        let mut lines = Vec::new();
        for (attribute, amount, operation, entry_group, base) in &entries {
            if *entry_group != group {
                continue;
            }
            let base_value = base.then(|| match attribute.trim_start_matches("minecraft:") {
                "attack_damage" => 1.0,
                "attack_speed" => 4.0,
                _ => 0.0,
            });
            if let Some(line) = modifier_line(attribute, *amount, *operation, base_value, lang) {
                lines.push(line);
            }
        }
        if lines.is_empty() {
            continue;
        }
        out.push(TooltipLine {
            text: String::new(),
            color: GRAY,
            italic: false,
        });
        out.push(TooltipLine {
            text: tr(lang, &format!("item.modifiers.{group_name}")),
            color: GRAY,
            italic: false,
        });
        out.extend(lines);
    }
}

/// The two modifier ids that carry a weapon's own damage and speed; their lines add the
/// player's base value and show as a total.
fn is_base_modifier(id: &str) -> bool {
    matches!(
        id,
        "minecraft:base_attack_damage" | "minecraft:base_attack_speed"
    )
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use mako_protocol::Packet;
    use mako_protocol::v774::configuration::{Registry, RegistryEntry, RegistryTags, TagSet};
    use mako_protocol::v774::slot::clientbound::ContainerSetSlot;
    use serde_json::Value;

    use super::*;

    fn crate_file(parts: &[&str]) -> Vec<u8> {
        let mut path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../mako-difftest/traces");
        for part in parts {
            path = path.join(part);
        }
        std::fs::read(&path).unwrap()
    }

    /// The strings of the 1.21.11 language file the lines above use.
    const TOOLTIP_LANG: &[(&str, &str)] = &[
        ("item.minecraft.firework_rocket.flight", "Flight Duration:"),
        ("item.minecraft.firework_star.custom_color", "Custom"),
        ("item.minecraft.firework_star.fade_to", "Fade to"),
        ("item.minecraft.firework_star.trail", "Trail"),
        ("item.minecraft.firework_star.flicker", "Twinkle"),
        ("item.minecraft.firework_star.shape.star", "Star-shaped"),
        (
            "item.minecraft.firework_star.shape.creeper",
            "Creeper-shaped",
        ),
        ("book.byAuthor", "by %1$s"),
        ("book.generation.1", "Copy of original"),
        ("container.shulkerBox.itemCount", "%s x%s"),
        ("container.shulkerBox.more", "and %s more..."),
        ("item.modifiers.chest", "When on Chest:"),
        ("item.modifiers.mainhand", "When in Main Hand:"),
        ("attribute.modifier.plus.0", "+%s %s"),
        ("attribute.modifier.plus.1", "+%s%% %s"),
        ("attribute.modifier.take.0", "-%s %s"),
        ("attribute.name.armor", "Armor"),
        ("attribute.name.attack_damage", "Attack Damage"),
        ("attribute.name.attack_speed", "Attack Speed"),
        ("attribute.name.movement_speed", "Speed"),
        ("item.dyed", "Dyed"),
        ("item.minecraft.smithing_template.upgrade", "Upgrade: "),
        ("item.minecraft.crossbow.projectile", "Projectile:"),
        ("container.beehive.bees", "Bees: %s / %s"),
        ("container.beehive.honey", "Honey: %s / %s"),
        ("item.canBreak", "Can break:"),
        ("item.canPlace", "Can be placed on:"),
        ("potion.whenDrank", "When Applied:"),
        ("potion.withDuration", "%s (%s)"),
        ("potion.potency.1", "II"),
        ("potion.potency.2", "III"),
        ("effect.minecraft.instant_health", "Instant Health"),
        ("effect.minecraft.speed", "Speed"),
        ("effect.minecraft.bad_omen", "Bad Omen"),
        ("trim_pattern.minecraft.coast", "Coast Armor Trim"),
        ("trim_material.minecraft.gold", "Gold Material"),
        ("instrument.minecraft.ponder_goat_horn", "Ponder"),
        ("jukebox_song.minecraft.13", "C418 - 13"),
        ("block.minecraft.player_head.named", "%s's Head"),
        ("component.profile.dynamic", "Dynamic"),
        ("entity.minecraft.tropical_fish.type.kob", "Kob"),
        ("color.minecraft.red", "Red"),
        ("color.minecraft.blue", "Blue"),
        ("block.minecraft.banner.creeper.red", "Red Creeper Charge"),
        ("block.minecraft.banner.flower.blue", "Blue Flower Charge"),
        ("block.minecraft.banner.globe.white", "White Globe"),
        ("item.minecraft.shield.red", "Red Shield"),
        ("block.minecraft.stone", "Stone"),
        ("item.minecraft.writable_book", "Book and Quill"),
        ("item.minecraft.leather_chestplate", "Leather Tunic"),
        (
            "item.minecraft.tropical_fish_bucket",
            "Bucket of Tropical Fish",
        ),
        ("item.minecraft.axolotl_bucket", "Bucket of Axolotl"),
        ("item.minecraft.cod_bucket", "Bucket of Cod"),
        ("item.minecraft.music_disc_13", "Music Disc"),
        ("item.minecraft.lodestone_compass", "Lodestone Compass"),
        ("block.minecraft.dirt", "Dirt"),
        ("effect.none", "No Effects"),
        ("potion.potency.0", ""),
    ];

    /// The registries the real server sent when a client joined (the join trace).
    fn join_registries() -> Vec<Registry> {
        use mako_protocol::v774::configuration::clientbound::RegistryData;
        let trace: Value =
            serde_json::from_slice(&crate_file(&["1.21.11-sound", "join.json"])).unwrap();
        trace["traffic"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|packet| packet["name"] == "minecraft:registry_data")
            .map(|packet| {
                let wire = packet["wire"].as_str().unwrap();
                let raw: Vec<u8> = (0..wire.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&wire[i..i + 2], 16).unwrap())
                    .collect();
                RegistryData::decode_body(&mut raw.as_slice())
                    .unwrap()
                    .registry
            })
            .collect()
    }

    fn title(path: &str) -> String {
        path.split('_')
            .map(|word| {
                let mut chars = word.chars();
                chars.next().map_or(String::new(), |first| {
                    first.to_uppercase().chain(chars).collect()
                })
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Our lines for the stacks the real server gave must equal the lines the real 1.21.11
    /// client listed after the name.
    #[test]
    fn a_map_lists_its_id_and_whether_it_is_locked() {
        let slot = Slot {
            item_id: 1,
            count: 1,
            added: vec![DataComponent::MapId(100)],
            ..Slot::default()
        };
        let lang = Lang::new();
        let mut out = vec![TooltipLine {
            text: "Map".into(),
            color: 0xffffff,
            italic: false,
        }];
        map_lines(&slot, Some(true), &lang, &mut out);
        let texts: Vec<&str> = out.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["Map", "Id #100", "Locked"]);
        let mut unknown = vec![out[0].clone()];
        map_lines(&slot, None, &lang, &mut unknown);
        assert_eq!(unknown[1].text, "Unknown Map");
        let mut bare = vec![out[0].clone()];
        map_lines(&Slot::default(), None, &lang, &mut bare);
        assert_eq!(bare.len(), 1);
    }

    #[test]
    fn lines_match_the_real_clients_tooltips() {
        check_trace(&["1.21.11-components", "components_give.json"], 20, 60);
    }

    #[test]
    fn more_stacks_match_the_real_clients_tooltips() {
        check_trace(&["1.21.11-tooltips2", "tooltips_potions.json"], 30, 60);
        check_trace(&["1.21.11-tooltips2", "tooltips_misc.json"], 20, 60);
    }

    /// Checks the stacks of one trace against the lines the real client listed for them.
    fn check_trace(trace_file: &[&str], min_stacks: usize, min_extra: usize) {
        let list: Value =
            serde_json::from_slice(&crate_file(&["1.21.11-inventory", "items.json"])).unwrap();
        let mut listing = Vec::new();
        let mut lang = Lang::new();
        for entry in list.as_array().unwrap() {
            let name = entry["name"].as_str().unwrap().to_string();
            let path = name.trim_start_matches("minecraft:");
            lang.insert(format!("item.minecraft.{path}"), title(path));
            lang.insert(format!("block.minecraft.{path}"), title(path));
            // The default attribute modifiers of the stacks the trace holds, from the game's
            // own items report.
            let mut components = serde_json::Map::new();
            let defaults = match path {
                "leather_chestplate" => Some(("armor", 3.0, "chest", "armor.chestplate")),
                "iron_chestplate" => Some(("armor", 6.0, "chest", "armor.chestplate")),
                _ => None,
            };
            if let Some((attribute, amount, group, id)) = defaults {
                components.insert(
                    "minecraft:attribute_modifiers".into(),
                    serde_json::json!([
                        {"type": format!("minecraft:{attribute}"), "amount": amount,
                         "id": format!("minecraft:{id}"), "operation": "add_value", "slot": group},
                        {"type": "minecraft:armor_toughness", "amount": 0.0,
                         "id": format!("minecraft:{id}"), "operation": "add_value", "slot": group}
                    ]),
                );
            }
            if path == "diamond_sword" {
                components.insert(
                    "minecraft:attribute_modifiers".into(),
                    serde_json::json!([
                        {"type": "minecraft:attack_damage", "amount": 6.0,
                         "id": "minecraft:base_attack_damage", "operation": "add_value",
                         "slot": "mainhand"},
                        {"type": "minecraft:attack_speed", "amount": -2.4000000953674316,
                         "id": "minecraft:base_attack_speed", "operation": "add_value",
                         "slot": "mainhand"}
                    ]),
                );
            }
            listing.push((
                name,
                i32::try_from(entry["max"].as_i64().unwrap()).unwrap(),
                components,
            ));
        }
        let items = ItemRegistry::from_listing(listing);
        let names: Vec<String> =
            serde_json::from_slice(&crate_file(&["1.21.11-inventory", "enchantments.json"]))
                .unwrap();
        for name in &names {
            let path = name.trim_start_matches("minecraft:");
            lang.insert(format!("enchantment.minecraft.{path}"), title(path));
        }
        for (level, numeral) in ["I", "II", "III", "IV", "V"].iter().enumerate() {
            lang.insert(
                format!("enchantment.level.{}", level + 1),
                (*numeral).into(),
            );
        }
        lang.insert("item.unbreakable".into(), "Unbreakable".into());
        // The jar's own strings for effects, attributes, trims, fish and containers.
        let jar_lang: std::collections::HashMap<String, String> =
            serde_json::from_slice(&crate_file(&["1.21.11-tooltips", "lang.json"])).unwrap();
        for (key, text) in jar_lang {
            lang.insert(key, text);
        }
        // Names of the effects, attributes, trims and fish the new traces show.
        for effect in [
            "speed",
            "slowness",
            "haste",
            "mining_fatigue",
            "strength",
            "instant_health",
            "instant_damage",
            "jump_boost",
            "nausea",
            "regeneration",
            "resistance",
            "fire_resistance",
            "water_breathing",
            "invisibility",
            "blindness",
            "night_vision",
            "hunger",
            "weakness",
            "poison",
            "wither",
            "health_boost",
            "absorption",
            "saturation",
            "glowing",
            "levitation",
            "luck",
            "slow_falling",
            "conduit_power",
            "darkness",
            "infested",
        ] {
            lang.insert(format!("effect.minecraft.{effect}"), title(effect));
        }
        for (key, text) in [
            ("item.minecraft.potion.effect.empty", "Uncraftable Potion"),
            ("effect.minecraft.unluck", "Bad Luck"),
            ("effect.minecraft.dolphins_grace", "Dolphin's Grace"),
            (
                "effect.minecraft.hero_of_the_village",
                "Hero of the Village",
            ),
            (
                "attribute.name.waypoint_transmit_range",
                "Waypoint Transmit Range",
            ),
            ("attribute.name.safe_fall_distance", "Safe Fall Distance"),
        ] {
            lang.insert(key.into(), text.into());
        }
        for (key, text) in TOOLTIP_LANG {
            lang.insert((*key).into(), (*text).into());
        }
        // The traces do not carry the tags packet, so the tag holds the one order they show.
        let sharpness = names
            .iter()
            .position(|n| n == "minecraft:sharpness")
            .unwrap();
        let tags = RegistryTags {
            registry: ENCHANTMENT_REGISTRY.into(),
            tags: vec![TagSet {
                name: TOOLTIP_ORDER_TAG.into(),
                entries: vec![i32::try_from(sharpness).unwrap()],
            }],
        };
        let mut registries = join_registries();
        registries.retain(|registry| registry.id != ENCHANTMENT_REGISTRY);
        registries.push(Registry {
            id: ENCHANTMENT_REGISTRY.into(),
            entries: names
                .into_iter()
                .map(|id| RegistryEntry { id, data: None })
                .collect(),
        });
        let mut lookups = RegistryLookups::from_registries(&registries, &[tags]).unwrap();
        // The static registries the server never sends, at the ids of the game's registries report.
        let at = |names: &[(usize, &str)]| {
            let mut list = vec![String::new(); names.iter().map(|n| n.0).max().unwrap() + 1];
            for (id, name) in names {
                list[*id] = format!("minecraft:{name}");
            }
            list
        };
        lookups.set_names(
            "minecraft:mob_effect",
            &at(&[(0, "speed"), (5, "instant_health"), (30, "bad_omen")]),
        );
        lookups.set_names("minecraft:potion", &at(&[(25, "strong_healing")]));
        lookups.set_names(
            "minecraft:attribute",
            &at(&[(0, "armor"), (2, "attack_damage"), (4, "attack_speed")]),
        );
        lookups.set_names("minecraft:block", &at(&[(1, "stone"), (9, "dirt")]));
        let statics: std::collections::HashMap<String, Vec<String>> =
            serde_json::from_slice(&crate_file(&["1.21.11-tooltips", "static-registries.json"]))
                .unwrap();
        for (registry, names) in &statics {
            lookups.set_names(registry, names);
        }

        let trace: Value = serde_json::from_slice(&crate_file(trace_file)).unwrap();
        let ticks = trace["ticks"].as_array().unwrap();
        let mut slots = vec![Slot::default(); 46];
        for tick in ticks {
            for p in tick["packets"].as_array().into_iter().flatten() {
                if p["type"] != "recv_container_set_slot" {
                    continue;
                }
                let wire = p["wire"].as_str().unwrap();
                let mut bytes = vec![u8::try_from(ContainerSetSlot::ID).unwrap()];
                for i in (0..wire.len()).step_by(2) {
                    bytes.push(u8::from_str_radix(&wire[i..i + 2], 16).unwrap());
                }
                let packet = ContainerSetSlot::decode(&bytes).unwrap();
                if packet.container_id == 0 {
                    slots[usize::try_from(packet.slot).unwrap()] = packet.item;
                }
            }
        }
        let tooltips = ticks
            .iter()
            .rev()
            .find_map(|tick| tick["ui"]["tooltips"].as_array())
            .expect("tooltips in the trace");

        let (mut checked, mut with_extra, mut name_misses) = (0, 0, 0);
        for (index, real) in tooltips.iter().enumerate() {
            let Some(real) = real.as_array() else {
                continue;
            };
            let real: Vec<&str> = real.iter().filter_map(Value::as_str).collect();
            let slot = &slots[index];
            let ours = lines(slot, &lookups, &items, &lang);
            println!(
                "SLOT {index}\n  real {real:?}\n  ours {:?}",
                ours.iter().map(|l| l.text.clone()).collect::<Vec<_>>()
            );
            assert!(!ours.is_empty(), "slot {index} has no lines");
            // The probe's custom names carry literal quotes, one potion shows its
            // translation key and the item names come from a generated language table, so the
            // first line only has to match for plain stacks; every other line must be equal.
            let quirk = real[0].starts_with('"') || real[0].starts_with("item.");
            if !quirk && ours[0].text != real[0] {
                println!(
                    "name differs, slot {index}: {:?} vs {:?}",
                    ours[0].text, real[0]
                );
                name_misses += 1;
            }
            let ours_rest: Vec<&str> = ours.iter().skip(1).map(|l| l.text.as_str()).collect();
            assert_eq!(ours_rest, real[1..].to_vec(), "slot {index}: {}", real[0]);
            with_extra += ours_rest.len();
            checked += 1;
        }
        assert_eq!(name_misses, 0, "names differ");
        println!("{checked} stacks checked, {with_extra} extra lines matched");
        assert!(checked >= min_stacks);
        assert!(with_extra >= min_extra);
    }

    #[test]
    fn enchant_offer_lines_follow_the_real_tooltips() {
        use crate::v774_containers::EnchantOffer;
        let mut lang = Lang::new();
        lang.insert(
            "enchantment.minecraft.efficiency".into(),
            "Efficiency".into(),
        );
        lang.insert("enchantment.level.3".into(), "III".into());
        lang.insert("container.enchant.clue".into(), "%s . . . ?".into());
        let mut lookups = RegistryLookups::default();
        lookups.set_names(ENCHANTMENT_REGISTRY, &["minecraft:efficiency".to_string()]);
        let offer = |row, cost, lapis, clue| EnchantOffer {
            row,
            cost,
            clue,
            clue_level: 3,
            lapis,
        };
        let texts = |lines: Vec<Vec<FlatSpan>>| -> Vec<Vec<(String, u32)>> {
            lines
                .into_iter()
                .map(|line| line.into_iter().map(|s| (s.text, s.color)).collect())
                .collect()
        };
        // Enough levels and lapis: the clue (name gray, the rest white), an empty line, the
        // plain costs in gray.
        let shown = texts(enchant_offer_lines(
            &offer(1, 20, 5, 0),
            25,
            false,
            &lookups,
            &lang,
        ));
        assert_eq!(
            shown[0],
            vec![
                ("Efficiency III".to_string(), GRAY),
                (" . . . ?".to_string(), WHITE)
            ]
        );
        assert_eq!(shown[1], vec![(String::new(), GRAY)]);
        assert_eq!(shown[2], vec![("2 Lapis Lazuli".to_string(), GRAY)]);
        assert_eq!(shown[3], vec![("2 Enchantment Levels".to_string(), GRAY)]);
        // Too few levels: only the requirement, in red.
        let lines = enchant_offer_lines(&offer(2, 30, 5, 0), 5, false, &lookups, &lang);
        assert_eq!(lines.len(), 3);
        assert_eq!(
            texts(lines)[2],
            vec![("Level Requirement: 30".to_string(), RED)]
        );
        // One lapis for the second row: the lapis line turns red, the levels stay gray.
        let lines = enchant_offer_lines(&offer(1, 20, 1, 0), 40, false, &lookups, &lang);
        assert_eq!((lines[2][0].color, lines[3][0].color), (RED, GRAY));
        // Creative players pay nothing: the clue alone. No clue, no tooltip.
        assert_eq!(
            enchant_offer_lines(&offer(0, 10, 0, 0), 0, true, &lookups, &lang).len(),
            1
        );
        assert!(enchant_offer_lines(&offer(0, 10, 5, -1), 25, false, &lookups, &lang).is_empty());
    }

    #[test]
    fn a_chat_item_hover_gets_the_tooltip_of_that_stack() {
        let items =
            ItemRegistry::from_items_report(br#"{"minecraft:diamond_sword": {}}"#.as_slice())
                .unwrap();
        let mut lookups = RegistryLookups::empty();
        lookups.set_names(
            "minecraft:enchantment",
            &["minecraft:sharpness".to_string()],
        );
        let lang: Lang = [
            ("item.minecraft.diamond_sword", "Diamond Sword"),
            ("enchantment.minecraft.sharpness", "Sharpness"),
            ("enchantment.level.5", "V"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
        let components = Nbt::Compound(vec![
            (
                "minecraft:enchantments".into(),
                Nbt::Compound(vec![("minecraft:sharpness".into(), Nbt::Int(5))]),
            ),
            (
                "minecraft:lore".into(),
                Nbt::List(vec![Nbt::String("Lore line".into())]),
            ),
            ("minecraft:unknown".into(), Nbt::Int(1)),
        ]);
        let stack = hover_stack(
            "minecraft:diamond_sword",
            1,
            Some(&components),
            &lookups,
            &items,
        )
        .unwrap();
        let text: Vec<String> = lines(&stack, &lookups, &items, &lang)
            .into_iter()
            .map(|line| line.text)
            .collect();
        assert_eq!(text[..3], ["Diamond Sword", "Sharpness V", "Lore line"]);
        assert!(hover_stack("minecraft:made_up", 1, None, &lookups, &items).is_none());
    }
}
