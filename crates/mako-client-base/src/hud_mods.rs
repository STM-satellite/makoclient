use std::cell::Cell;
use std::io::Write;
use std::time::{Duration, Instant};

fn cached_hms() -> (u8, u8, u8) {
    type HmsCache = Cell<Option<(Instant, (u8, u8, u8))>>;
    thread_local! {
        static CACHE: HmsCache = const { Cell::new(None) };
    }
    CACHE.with(|cell| {
        let now = Instant::now();
        if let Some((at, hms)) = cell.get()
            && now.duration_since(at) < Duration::from_millis(250)
        {
            return hms;
        }
        let time = jiff::Zoned::now().time();
        let hms = (time.hour() as u8, time.minute() as u8, time.second() as u8);
        cell.set(Some((now, hms)));
        hms
    })
}

use mako_assets::GUI_INVENTORY;
use mako_mods::{
    BUILTIN, COUNTER_ITEMS, ITEM_COUNTER, ModConfig, PLAYTIME, Placement, SettingValue,
};
use mako_render::{Color, Ui, rgb, rgba};
use mako_world::inventory::{ARMOR_SLOTS, ARMOR_START, MAIN_START};
use mako_world::item_data::max_damage;
use mako_world::{Inventory, ItemStack};

use crate::boss::BossBar;
use crate::chat::{Span, Translations};
use crate::debug_screen::MEGABYTE;
use crate::font::{BitmapFont, Format};
use crate::items::{ItemIcons, draw_durability_bar};
use crate::scoreboard_ui::Sidebar;
use crate::server_ui::ServerUi;
use crate::text::{draw_spans, spans_width};
use crate::titles::ActionLine;
use crate::ui_style::{BoardStyle, BossStyle, UiStyle};
use crate::widgets::Rect;

pub const MARGIN: f32 = 2.0;
const PAD: f32 = 3.0;
const TEXT_H: f32 = 8.0;
const WHITE: u32 = 0xffffff;
const DIM: u32 = 0xa9b4c2;
const HARVEST_OK: u32 = 0x55ff55;
const HARVEST_NO: u32 = 0xff5555;
const PANEL: u32 = 0x0f1217;
const KEY: f32 = 20.0;
const GAP: f32 = 2.0;
pub const DOLL_SIZE: (f32, f32) = (40.0, 66.0);
pub const DOLL_FEET: (f32, f32) = (20.0, 62.0);
const DOLL_TURN: f32 = 30.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DollSpot {
    pub rect: Rect,
    pub scale: f32,
}

impl DollSpot {
    pub fn feet(self) -> (f32, f32) {
        let side = self.rect.w - DOLL_SIZE.0 * self.scale;
        (
            self.rect.x + side / 2.0 + DOLL_FEET.0 * self.scale,
            self.rect.y + side / 2.0 + DOLL_FEET.1 * self.scale,
        )
    }
}

pub fn doll_turn(config: &ModConfig) -> f32 {
    if config.choice(mako_mods::PAPER_DOLL, "side") == 1 {
        DOLL_TURN
    } else {
        -DOLL_TURN
    }
}

const DURATION_MAX: i32 = 32767;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Keys {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    pub jump: bool,
    pub attack: bool,
    pub use_item: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SprintState {
    #[default]
    Idle,
    Toggled,
    Sprinting,
    Sneaking,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PotionLine {
    pub id: u8,
    pub amplifier: i8,
    pub ticks: i32,
    /// An 18x18 icon in the UI atlas that replaces the 1.8.9 one (1.21.11).
    pub sprite: Option<[f32; 4]>,
    /// An effect newer than 1.8.9 (`id` 0): its language key and its English name.
    pub name: Option<(&'static str, &'static str)>,
}

#[derive(Clone, Copy)]
pub struct HudFrame<'a> {
    pub font: &'a BitmapFont,
    pub items: &'a ItemIcons,
    pub inventory: &'a Inventory,
    pub lang: &'a Translations,
    pub server_ui: Option<&'a ServerUi>,
    pub fps: u32,
    pub ping: Option<i32>,
    pub item_count: Option<u16>,
    pub playtime: u64,
    pub day: Option<u64>,
    pub stopwatch: Duration,
    pub combo: u32,
    pub ender_pearl: Option<u32>,
    pub golden_apple: Option<u32>,
    pub server: Option<&'a str>,
    pub server_icon: Option<u16>,
    pub memory: Option<u64>,
    pub cps: (usize, usize),
    pub keys: Keys,
    pub position: Option<(f64, f64, f64)>,
    pub yaw: f32,
    pub sprint: SprintState,
    pub sneak_toggled: bool,
    pub potions: &'a [PotionLine],
    pub block: Option<LookedAt<'a>>,
    pub packs: &'a [String],
    pub server_pack: Option<&'a str>,
    pub speed: Option<(f32, f32)>,
    pub saturation: Option<f32>,
    pub action_bar: Option<ActionLine<'a>>,
    pub doll: bool,
    /// 1.21.11 items for the widgets that show stacks; `None` reads `inventory` (1.8.9).
    pub modern: Option<&'a ModernItems>,
    pub sample: bool,
}

impl<'a> HudFrame<'a> {
    /// The 1.21.11 stacks to draw: the player's own, or in a preview that game's sample set.
    fn stacks(&self) -> Option<&'a ModernItems> {
        let live = self.modern?;
        if self.sample {
            live.sample.as_deref()
        } else {
            Some(live)
        }
    }
}

/// One 1.21.11 stack as the item widgets show it: the icon in the UI atlas (or a colour
/// square when it has none), the count and the durability.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModernStack {
    pub icon: Option<u16>,
    pub rgb: u32,
    pub count: i32,
    pub damage: i32,
    pub max_damage: i32,
}

impl ModernStack {
    pub const EMPTY: Self = Self {
        icon: None,
        rgb: 0,
        count: 0,
        damage: 0,
        max_damage: 0,
    };

    pub fn is_empty(&self) -> bool {
        self.count <= 0
    }

    /// Whether it wears out (shows a bar and a durability line).
    pub fn durable(&self) -> bool {
        self.max_damage > 0
    }
}

/// The block under the crosshair, in 1.21.11 terms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModernBlock {
    pub stack: ModernStack,
    /// Index into `ModernItems::block_name` text, kept by the caller.
    pub present: bool,
}

/// Everything the 1.21.11 item widgets read, copied into fixed arrays so a frame allocates
/// nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct ModernItems {
    /// Head, chest, legs, feet.
    pub armor: [ModernStack; 4],
    pub held: ModernStack,
    /// The 27 inventory rows above the hotbar, left to right, top to bottom.
    pub main: [ModernStack; 27],
    /// What the item counter counts: its icon stack and how many the player carries.
    pub counter: ModernStack,
    pub counted: i32,
    pub block: ModernBlock,
    /// The cooldown widget's icons.
    pub pearl: ModernStack,
    pub apple: ModernStack,
    pub block_name: String,
    /// Effects the potion widget shows in the menu's previews; only in a sample set.
    pub potions: Vec<PotionLine>,
    /// What the menu's previews draw instead of the player's own; `None` uses the 1.8.9 samples.
    pub sample: Option<Box<ModernItems>>,
    /// The tool the looked-at block wants, as an item name (`minecraft:stone_pickaxe`); empty
    /// when no tool class mines it faster.
    pub tool_item: String,
    /// The language key of `tool_item`.
    pub tool_key: String,
    /// The block needs a tool of that tier to drop anything.
    pub tool_required: bool,
    /// The held item is that class of tool and of enough tier.
    pub tool_works: bool,
}

impl Default for ModernItems {
    fn default() -> Self {
        Self {
            armor: [ModernStack::EMPTY; 4],
            held: ModernStack::EMPTY,
            main: [ModernStack::EMPTY; 27],
            counter: ModernStack::EMPTY,
            counted: 0,
            block: ModernBlock::default(),
            pearl: ModernStack::EMPTY,
            apple: ModernStack::EMPTY,
            potions: Vec::new(),
            sample: None,
            block_name: String::new(),
            tool_item: String::new(),
            tool_key: String::new(),
            tool_required: false,
            tool_works: false,
        }
    }
}

/// The 1.21.11 item names the item counter can count, in the order of `COUNTER_ITEMS`
/// (arrows, golden apples, ender pearls, splash potions, snowballs).
pub const MODERN_COUNTER_ITEMS: [&str; 5] = [
    "minecraft:arrow",
    "minecraft:golden_apple",
    "minecraft:ender_pearl",
    "minecraft:splash_potion",
    "minecraft:snowball",
];

/// The 1.21.11 item the counter widget is set to count.
pub fn modern_counter_item(config: &ModConfig) -> &'static str {
    MODERN_COUNTER_ITEMS[config
        .choice(ITEM_COUNTER, "item")
        .min(MODERN_COUNTER_ITEMS.len() - 1)]
}

#[derive(Debug, Clone, Copy)]
pub struct LookedAt<'a> {
    pub stack: &'a ItemStack,
    pub name: &'a str,
    pub tool: Option<ToolLine<'a>>,
}

#[derive(Debug, Clone, Copy)]
pub struct ToolLine<'a> {
    pub name: &'a str,
    pub required: bool,
    pub held_works: bool,
}

pub struct PotionKind {
    pub id: u8,
    pub key: &'static str,
    name: &'static str,
    icon: Option<u8>,
}

const fn potion(id: u8, key: &'static str, name: &'static str, icon: Option<u8>) -> PotionKind {
    PotionKind {
        id,
        key,
        name,
        icon,
    }
}

pub const POTIONS: [PotionKind; 23] = [
    potion(1, "potion.moveSpeed", "Speed", Some(0)),
    potion(2, "potion.moveSlowdown", "Slowness", Some(1)),
    potion(3, "potion.digSpeed", "Haste", Some(2)),
    potion(4, "potion.digSlowDown", "Mining Fatigue", Some(3)),
    potion(5, "potion.damageBoost", "Strength", Some(4)),
    potion(6, "potion.heal", "Instant Health", None),
    potion(7, "potion.harm", "Instant Damage", None),
    potion(8, "potion.jump", "Jump Boost", Some(10)),
    potion(9, "potion.confusion", "Nausea", Some(11)),
    potion(10, "potion.regeneration", "Regeneration", Some(7)),
    potion(11, "potion.resistance", "Resistance", Some(14)),
    potion(12, "potion.fireResistance", "Fire Resistance", Some(15)),
    potion(13, "potion.waterBreathing", "Water Breathing", Some(16)),
    potion(14, "potion.invisibility", "Invisibility", Some(8)),
    potion(15, "potion.blindness", "Blindness", Some(13)),
    potion(16, "potion.nightVision", "Night Vision", Some(12)),
    potion(17, "potion.hunger", "Hunger", Some(9)),
    potion(18, "potion.weakness", "Weakness", Some(5)),
    potion(19, "potion.poison", "Poison", Some(6)),
    potion(20, "potion.wither", "Wither", Some(17)),
    potion(21, "potion.healthBoost", "Health Boost", Some(23)),
    potion(22, "potion.absorption", "Absorption", Some(18)),
    potion(23, "potion.saturation", "Saturation", None),
];

pub const POTION_IDS: std::ops::RangeInclusive<u8> = 1..=23;

const SAMPLE_POTIONS: [PotionLine; 2] = [
    PotionLine {
        id: 1,
        amplifier: 1,
        ticks: 1800,
        sprite: None,
        name: None,
    },
    PotionLine {
        id: 12,
        amplifier: 0,
        ticks: 3600,
        sprite: None,
        name: None,
    },
];

struct Painter<'u, 'f> {
    ui: Option<&'u mut Ui>,
    font: &'f BitmapFont,
    items: &'f ItemIcons,
    origin: (f32, f32),
    extent: (f32, f32),
    glass: bool,
    ink: u32,
    label: u32,
    edge: Option<Color>,
}

impl Painter<'_, '_> {
    fn grow(&mut self, x: f32, y: f32) {
        self.extent.0 = self.extent.0.max(x);
        self.extent.1 = self.extent.1.max(y);
    }

    fn text(&mut self, x: f32, y: f32, text: &str, color: u32) -> f32 {
        let width = self.font.width(text);
        self.grow(x + width, y + TEXT_H);
        if let Some(ui) = self.ui.as_deref_mut() {
            self.font
                .draw(ui, self.origin.0 + x, self.origin.1 + y, text, rgb(color));
        }
        width
    }

    fn centered(&mut self, rect: Rect, text: &str, color: u32, shadow: bool) {
        let width = self.font.width(text) - 1.0;
        let x = (rect.x + (rect.w - width) / 2.0).round();
        let y = (rect.y + (rect.h - TEXT_H) / 2.0).round();
        if shadow {
            self.text(x, y, text, color);
            return;
        }
        self.grow(x + width + 1.0, y + TEXT_H);
        if let Some(ui) = self.ui.as_deref_mut() {
            self.font
                .draw_flat(ui, self.origin.0 + x, self.origin.1 + y, text, rgb(color));
        }
    }

    fn panel(&mut self, rect: Rect, color: Color, radius: f32) {
        if !self.glass || color[3] <= 0.0 {
            self.rect(rect, color, radius);
            return;
        }
        self.grow(rect.x + rect.w, rect.y + rect.h);
        if let Some(ui) = self.ui.as_deref_mut() {
            ui.blur_rect(
                self.origin.0 + rect.x,
                self.origin.1 + rect.y,
                rect.w,
                rect.h,
                [color[0], color[1], color[2], color[3] * 0.6],
                radius,
            );
        }
    }

    fn rect(&mut self, rect: Rect, color: Color, radius: f32) {
        self.grow(rect.x + rect.w, rect.y + rect.h);
        if let Some(ui) = self.ui.as_deref_mut() {
            ui.rect(
                self.origin.0 + rect.x,
                self.origin.1 + rect.y,
                rect.w,
                rect.h,
                color,
                radius,
            );
        }
    }

    fn edge(&mut self, rect: Rect, radius: f32) {
        let Some(color) = self.edge else {
            return;
        };
        if let Some(ui) = self.ui.as_deref_mut() {
            ui.stroke(
                self.origin.0 + rect.x,
                self.origin.1 + rect.y,
                rect.w,
                rect.h,
                color,
                radius,
                1.0,
            );
        }
    }

    fn item(&mut self, x: f32, y: f32, stack: &ItemStack) {
        self.grow(x + 16.0, y + 16.0);
        if let Some(ui) = self.ui.as_deref_mut() {
            self.items
                .draw(ui, self.origin.0 + x, self.origin.1 + y, stack);
        }
    }

    fn modern_item(&mut self, x: f32, y: f32, stack: &ModernStack) {
        self.grow(x + 16.0, y + 16.0);
        if let Some(ui) = self.ui.as_deref_mut() {
            let (x, y) = (self.origin.0 + x, self.origin.1 + y);
            match stack.icon {
                Some(slot) => ui.icon(x, y, 16.0, 16.0, slot, rgb(WHITE)),
                None => ui.rect(x, y, 16.0, 16.0, rgb(stack.rgb), 0.0),
            }
        }
    }

    /// A stack as the inventory draws it: icon, count and the durability bar of a worn item.
    fn modern_stack(&mut self, x: f32, y: f32, stack: &ModernStack) {
        self.modern_item(x, y, stack);
        if let Some(ui) = self.ui.as_deref_mut() {
            let (x, y) = (self.origin.0 + x, self.origin.1 + y);
            if stack.count > 1 {
                let mut buf = itoa::Buffer::new();
                let text = buf.format(stack.count);
                self.font.draw(
                    ui,
                    x + 17.0 - self.font.width(text),
                    y + 9.0,
                    text,
                    rgb(WHITE),
                );
            }
            if stack.durable() && stack.damage > 0 {
                draw_durability_bar(
                    ui,
                    x,
                    y,
                    f64::from(stack.damage) / f64::from(stack.max_damage),
                );
            }
        }
    }

    fn durability_bar(&mut self, x: f32, y: f32, worn: f64) {
        self.grow(x + 15.0, y + 15.0);
        if let Some(ui) = self.ui.as_deref_mut() {
            draw_durability_bar(ui, self.origin.0 + x, self.origin.1 + y, worn);
        }
    }

    fn stack(&mut self, x: f32, y: f32, stack: &ItemStack) {
        self.item(x, y, stack);
        if let Some(ui) = self.ui.as_deref_mut() {
            let (x, y) = (self.origin.0 + x, self.origin.1 + y);
            self.items.draw_overlay(ui, self.font, x, y, stack);
        }
    }

    fn faded(&mut self, x: f32, y: f32, text: &str, color: u32, alpha: f32) {
        if let Some(ui) = self.ui.as_deref_mut() {
            self.font.draw(
                ui,
                self.origin.0 + x,
                self.origin.1 + y,
                text,
                rgba(color, alpha),
            );
        }
    }

    fn spans(&mut self, spans: &[Span], alpha: f32, shadow: bool) {
        self.grow(spans_width(self.font, spans), TEXT_H);
        if let Some(ui) = self.ui.as_deref_mut() {
            draw_spans(self.font, ui, self.origin, spans, alpha, shadow);
        }
    }

    fn sprite(&mut self, x: f32, y: f32, size: f32, src: [f32; 4]) {
        self.grow(x + size, y + size);
        if let Some(ui) = self.ui.as_deref_mut() {
            ui.sprite(
                self.origin.0 + x,
                self.origin.1 + y,
                size,
                size,
                src,
                rgb(WHITE),
            );
        }
    }

    fn server_icon(&mut self, x: f32, y: f32, size: f32, slot: u16) -> f32 {
        self.grow(x + size, y + size);
        if let Some(ui) = self.ui.as_deref_mut() {
            ui.icon(
                self.origin.0 + x,
                self.origin.1 + y,
                size,
                size,
                slot,
                rgb(WHITE),
            );
        }
        size
    }
}

fn rgba_color(rgba: u32) -> Color {
    mako_render::rgba(rgba >> 8, (rgba & 0xff) as f32 / 255.0)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub ink: u32,
    pub label: u32,
    pub background: Option<Color>,
    pub border: Option<Color>,
}

pub fn style(id: &str, config: &ModConfig) -> Style {
    let theme = config.hud_theme;
    // The theme only replaces a colour the player left at its default.
    let ink = match theme.widget_text {
        Some(color) if config.is_default(id, "text_color") => color,
        _ => config.color(id, "text_color") >> 8,
    };
    let themed = config.flag(id, "match_theme");
    let accent = config.accent & 0xff_ffff;
    let border = config.flag(id, "border").then(|| {
        let mut color = rgba_color(config.color(id, "border_color"));
        if themed {
            let [r, g, b, _] = rgb(accent);
            color = [r, g, b, color[3].max(0.6)];
        }
        color
    });
    Style {
        ink,
        label: if themed { accent } else { ink },
        background: config.flag(id, "background").then(|| {
            let own = config.color(id, "background_color");
            match theme.widget_background {
                Some(color) if config.is_default(id, "background_color") => {
                    rgba_color(color << 8 | (own & 0xff))
                }
                _ => rgba_color(own),
            }
        }),
        border,
    }
}

fn padded(id: &str, config: &ModConfig) -> bool {
    id != mako_mods::KEYSTROKES
        && BUILTIN.iter().any(|m| m.id == id && m.hud.is_some())
        && config.flag(id, "background")
}

fn counter_item(config: &ModConfig) -> (u16, i16) {
    const ITEMS: [(u16, i16); COUNTER_ITEMS.len()] =
        [(262, 0), (322, 0), (368, 0), (373, 8229), (332, 0)];
    ITEMS[config.choice(ITEM_COUNTER, "item")]
}

pub fn item_count(config: &ModConfig, inventory: &Inventory) -> u16 {
    inventory.count_item(counter_item(config).0)
}

fn playtime_text(buffer: &mut [u8; 24], seconds: u64) -> Option<&str> {
    let mut remaining = buffer.as_mut_slice();
    write!(
        remaining,
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
    .ok()?;
    let len = 24 - remaining.len();
    std::str::from_utf8(&buffer[..len]).ok()
}

fn stopwatch_text(buffer: &mut [u8; 24], elapsed: Duration) -> Option<&str> {
    let mut remaining = buffer.as_mut_slice();
    let seconds = elapsed.as_secs();
    let hundredths = elapsed.subsec_millis() / 10;
    if seconds >= 3600 {
        write!(
            remaining,
            "{}:{:02}:{:02}.{hundredths:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        write!(
            remaining,
            "{:02}:{:02}.{hundredths:02}",
            seconds / 60,
            seconds % 60
        )
    }
    .ok()?;
    let len = 24 - remaining.len();
    std::str::from_utf8(&buffer[..len]).ok()
}

fn clock_text(
    buffer: &mut [u8; 16],
    time: (u8, u8, u8),
    twelve: bool,
    seconds: bool,
) -> Option<&str> {
    let (hour, minute, second) = time;
    let (hour, width, suffix) = if twelve {
        let hour = match hour % 12 {
            0 => 12,
            hour => hour,
        };
        (hour, 1, if time.0 < 12 { " AM" } else { " PM" })
    } else {
        (hour, 2, "")
    };
    let mut remaining = buffer.as_mut_slice();
    write!(remaining, "{hour:0width$}:{minute:02}").ok()?;
    if seconds {
        write!(remaining, ":{second:02}").ok()?;
    }
    write!(remaining, "{suffix}").ok()?;
    let len = 16 - remaining.len();
    std::str::from_utf8(&buffer[..len]).ok()
}

fn facing(yaw: f32) -> &'static str {
    match ((yaw.rem_euclid(360.0) + 45.0) / 90.0) as i32 % 4 {
        0 => "South (+Z)",
        1 => "West (-X)",
        2 => "North (-Z)",
        _ => "East (+X)",
    }
}

fn compass_point(yaw: f32) -> &'static str {
    const POINTS: [&str; 8] = ["S", "SW", "W", "NW", "N", "NE", "E", "SE"];
    let sector = (yaw.rem_euclid(360.0) / 45.0).round() as usize;
    POINTS[sector % POINTS.len()]
}

fn compass_degrees(yaw: f32) -> u16 {
    (yaw.rem_euclid(360.0).round() as u16 + 180) % 360
}

fn latency_color(ping: Option<i32>) -> u32 {
    match ping {
        Some(0..=99) => 0x80ef9d,
        Some(100..=199) => 0xffd36a,
        Some(_) => 0xff8585,
        None => DIM,
    }
}

fn level(lang: &Translations, amplifier: i8) -> String {
    let level = i32::from(amplifier) + 1;
    if level <= 1 {
        return String::new();
    }
    let key = format!("enchantment.level.{level}");
    let roman = match level {
        2 => "II",
        3 => "III",
        4 => "IV",
        5 => "V",
        _ => "",
    };
    let text = lang.get(&key).unwrap_or(roman);
    if text.is_empty() {
        format!(" {level}")
    } else {
        format!(" {text}")
    }
}

pub fn duration_text(ticks: i32) -> String {
    if ticks >= DURATION_MAX {
        return "**:**".to_string();
    }
    let seconds = ticks.max(0) / 20;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn durability_color(fraction: f64) -> u32 {
    if fraction > 0.6 {
        0x55ff55
    } else if fraction > 0.3 {
        0xffff55
    } else {
        0xff5555
    }
}

fn sample_armor() -> [Option<ItemStack>; 5] {
    [
        Some(ItemStack::new(310, 1, 40)),
        Some(ItemStack::new(311, 1, 12)),
        Some(ItemStack::new(312, 1, 130)),
        Some(ItemStack::new(313, 1, 0)),
        Some(ItemStack::new(276, 1, 300)),
    ]
}

fn content(id: &str, config: &ModConfig, frame: &HudFrame, p: &mut Painter) -> Option<()> {
    match id {
        mako_mods::FPS => {
            let fps = if frame.sample && frame.fps == 0 {
                144
            } else {
                frame.fps
            };
            let x = p.text(0.0, 0.0, &fps.to_string(), p.ink);
            p.text(x + 3.0, 0.0, "FPS", p.label);
        }
        mako_mods::PING => {
            let ping = frame.ping.filter(|ping| *ping >= 0);
            let ping = ping.or(frame.sample.then_some(42));
            if ping.is_none() && config.flag(id, "hide_unavailable") {
                return None;
            }
            let mut buffer = itoa::Buffer::new();
            let text = match ping {
                Some(ping) => buffer.format(ping),
                None => "--",
            };
            let left = if config.flag(id, "label") {
                p.text(0.0, 0.0, "Ping", p.label) + 4.0
            } else {
                0.0
            };
            let color = if config.flag(id, "latency_colors") {
                latency_color(ping)
            } else {
                p.ink
            };
            let x = left + p.text(left, 0.0, text, color);
            p.text(x + 3.0, 0.0, "ms", p.label);
        }
        mako_mods::DIRECTION => {
            if frame.position.is_none() && !frame.sample {
                return None;
            }
            match config.choice(id, "format") {
                1 => {
                    p.text(0.0, 0.0, compass_point(frame.yaw), p.ink);
                }
                2 => {
                    let mut buffer = itoa::Buffer::new();
                    let x = p.text(0.0, 0.0, buffer.format(compass_degrees(frame.yaw)), p.ink);
                    p.text(x, 0.0, "°", p.ink);
                }
                _ => {
                    p.text(0.0, 0.0, facing(frame.yaw), p.ink);
                }
            }
        }
        ITEM_COUNTER if frame.stacks().is_some() => {
            let items = frame.stacks()?;
            p.modern_item(0.0, 0.0, &items.counter);
            p.text(19.0, 4.0, itoa::Buffer::new().format(items.counted), p.ink);
        }
        ITEM_COUNTER => {
            let count = frame.item_count.or(frame.sample.then_some(16))?;
            let (item, damage) = counter_item(config);
            p.item(0.0, 0.0, &ItemStack::new(item, 1, damage));
            p.text(19.0, 4.0, itoa::Buffer::new().format(count), p.ink);
        }
        PLAYTIME => {
            let seconds = if frame.sample && frame.playtime == 0 {
                754
            } else {
                frame.playtime
            };
            let mut buffer = [0; 24];
            let time = playtime_text(&mut buffer, seconds)?;
            p.text(0.0, 0.0, time, p.ink);
        }
        mako_mods::STOPWATCH => {
            let elapsed = if frame.sample && frame.stopwatch.is_zero() {
                Duration::from_millis(83_450)
            } else {
                frame.stopwatch
            };
            let mut buffer = [0; 24];
            let time = stopwatch_text(&mut buffer, elapsed)?;
            p.text(0.0, 0.0, time, p.ink);
        }
        mako_mods::DAY_COUNTER => {
            let day = frame.day.or(frame.sample.then_some(12))?;
            let x = p.text(0.0, 0.0, "Day", p.label);
            p.text(x + 4.0, 0.0, itoa::Buffer::new().format(day), p.ink);
        }
        mako_mods::COMBO => {
            let count = if frame.sample && frame.combo == 0 {
                7
            } else {
                frame.combo
            };
            if count == 0 && config.flag(id, "hide_zero") {
                return None;
            }
            let x = p.text(0.0, 0.0, itoa::Buffer::new().format(count), p.ink);
            p.text(x + 3.0, 0.0, "Combo", p.label);
        }
        mako_mods::COOLDOWNS => {
            let apple_on = mako_mods::cooldown_length(config, mako_mods::Cooldown::GoldenApple)
                > Duration::ZERO;
            let rows = [
                (
                    mako_mods::ENDER_PEARL,
                    frame.ender_pearl.or(frame.sample.then_some(12)),
                ),
                (
                    mako_mods::GOLDEN_APPLE,
                    frame
                        .golden_apple
                        .or(frame.sample.then_some(4))
                        .filter(|_| apple_on),
                ),
            ];
            let mut y = 0.0;
            for (item, seconds) in rows {
                let Some(seconds) = seconds else {
                    continue;
                };
                match frame.stacks() {
                    Some(items) => {
                        let icon = if item == mako_mods::ENDER_PEARL {
                            &items.pearl
                        } else {
                            &items.apple
                        };
                        p.modern_item(0.0, y, icon);
                    }
                    None => p.item(0.0, y, &ItemStack::new(item, 1, 0)),
                }
                let mut buffer = itoa::Buffer::new();
                let x = p.text(19.0, y + 4.0, buffer.format(seconds), p.ink);
                p.text(19.0 + x + 1.0, y + 4.0, "s", p.label);
                y += 17.0;
            }
            if y == 0.0 {
                return None;
            }
        }
        mako_mods::CLOCK => {
            let mut buffer = [0; 16];
            let time = clock_text(
                &mut buffer,
                cached_hms(),
                config.choice(id, "format") == 1,
                config.flag(id, "seconds"),
            )?;
            p.text(0.0, 0.0, time, p.ink);
        }
        mako_mods::BLOCK_INFO if frame.stacks().is_some() => {
            let items = frame.stacks()?;
            if !items.block.present {
                return None;
            }
            let icon = config.flag(id, "icon");
            if icon {
                p.modern_item(0.0, 0.0, &items.block.stack);
            }
            let x = if icon { 19.0 } else { 0.0 };
            if config.flag(id, "tool") && !items.tool_item.is_empty() {
                let tool_y = if icon { 9.0 } else { 10.0 };
                p.text(x, 0.0, &items.block_name, p.ink);
                let color = match (items.tool_required, items.tool_works) {
                    (true, true) => HARVEST_OK,
                    (true, false) => HARVEST_NO,
                    (false, _) => p.ink,
                };
                let name = frame.lang.get(&items.tool_key).unwrap_or(&items.tool_item);
                let left = p.text(x, tool_y, "Tool:", p.label);
                p.text(x + left + 4.0, tool_y, name, color);
            } else {
                p.text(x, if icon { 4.0 } else { 0.0 }, &items.block_name, p.ink);
            }
        }
        mako_mods::BLOCK_INFO => {
            let sample_stack = ItemStack::new(1, 1, 0);
            let sample = LookedAt {
                stack: &sample_stack,
                name: "Stone",
                tool: Some(ToolLine {
                    name: "Wooden Pickaxe",
                    required: true,
                    held_works: true,
                }),
            };
            let info = match frame.block {
                Some(block) => block,
                None if frame.sample => sample,
                None => return None,
            };
            let icon = config.flag(id, "icon");
            let x = if icon { 19.0 } else { 0.0 };
            if icon {
                p.item(0.0, 0.0, info.stack);
            }
            match info.tool.filter(|_| config.flag(id, "tool")) {
                Some(tool) => {
                    let tool_y = if icon { 9.0 } else { 10.0 };
                    p.text(x, 0.0, info.name, p.ink);
                    let color = match (tool.required, tool.held_works) {
                        (true, true) => HARVEST_OK,
                        (true, false) => HARVEST_NO,
                        (false, _) => p.ink,
                    };
                    let left = p.text(x, tool_y, "Tool:", p.label);
                    p.text(x + left + 4.0, tool_y, tool.name, color);
                }
                None => {
                    p.text(x, if icon { 4.0 } else { 0.0 }, info.name, p.ink);
                }
            }
        }
        mako_mods::PACK_DISPLAY => {
            let rows = match config.value(id, "rows") {
                Some(SettingValue::Number(rows)) => rows.clamp(1.0, 10.0) as usize,
                _ => 5,
            };
            let server = frame.server_pack.filter(|_| config.flag(id, "server_pack"));
            let sample;
            let packs = if frame.sample && frame.packs.is_empty() {
                sample = [String::from("My PvP pack")];
                &sample[..]
            } else {
                frame.packs
            };
            for (row, name) in pack_lines(packs, server, rows).enumerate() {
                p.text(
                    0.0,
                    row as f32 * 10.0,
                    name,
                    if row == 0 { p.ink } else { p.label },
                );
            }
        }
        mako_mods::SERVER_ADDRESS => {
            let server = match frame.server {
                Some(server) => server,
                None if config.flag(id, "singleplayer") => "Singleplayer",
                None if frame.sample => "example.com:25565",
                None => return None,
            };
            let text = if config.flag(id, "hide_port") {
                server_without_port(server)
            } else {
                server
            };
            let x = if config.flag(id, "show_logo") {
                if let Some(slot) = frame.server_icon {
                    p.server_icon(0.0, 0.0, 12.0, slot) + 3.0
                } else if frame.sample {
                    p.rect(Rect::new(0.0, 0.0, 12.0, 12.0), rgba(0x243447, 1.0), 1.5);
                    p.rect(Rect::new(3.0, 3.0, 6.0, 6.0), rgb(0x55aaff), 0.0);
                    15.0
                } else {
                    0.0
                }
            } else {
                0.0
            };
            let y = if x > 0.0 { (12.0 - TEXT_H) / 2.0 } else { 0.0 };
            p.text(x, y, text, p.ink);
        }
        mako_mods::MEMORY => {
            let mut buffer = itoa::Buffer::new();
            match frame.memory {
                Some(bytes) => {
                    let x = p.text(0.0, 0.0, buffer.format(bytes / MEGABYTE), p.ink);
                    p.text(x + 3.0, 0.0, "MB", p.label);
                }
                None => {
                    p.text(0.0, 0.0, "--", p.ink);
                }
            }
        }
        mako_mods::CPS => {
            let (left, right) = if frame.sample { (12, 4) } else { frame.cps };
            let mut x = p.text(0.0, 0.0, &left.to_string(), p.ink);
            if config.flag(id, "right") {
                x += p.text(x + 3.0, 0.0, "|", DIM) + 3.0;
                x += p.text(x + 3.0, 0.0, &right.to_string(), p.ink) + 3.0;
            }
            p.text(x + 3.0, 0.0, "CPS", p.label);
        }
        mako_mods::COORDINATES => {
            let (x, y, z) = match frame.position {
                Some(pos) => pos,
                None if frame.sample => (128.0, 64.0, -256.0),
                None => return None,
            };
            let rows = [
                ("X", format!("{}", x.floor() as i64)),
                ("Y", format!("{}", y.floor() as i64)),
                ("Z", format!("{}", z.floor() as i64)),
            ];
            let mut row = 0.0;
            for (label, value) in &rows {
                let w = p.text(0.0, row, label, p.label);
                p.text(w + 3.0, row, value, p.ink);
                row += 10.0;
            }
            if config.flag(id, "facing") {
                let w = p.text(0.0, row, "F", p.label);
                p.text(w + 3.0, row, facing(frame.yaw), p.ink);
            }
        }
        mako_mods::SPEEDOMETER => {
            let (flat, height) = frame.speed.or(frame.sample.then_some((5.6, 0.0)))?;
            let per_second = if config.flag(id, "vertical") {
                flat.hypot(height)
            } else {
                flat
            };
            let (speed, unit) = if config.choice(id, "unit") == 1 {
                (per_second * 3.6, "km/h")
            } else {
                (per_second, "b/s")
            };
            let x = p.text(0.0, 0.0, &format!("{speed:.2}"), p.ink);
            p.text(x + 3.0, 0.0, unit, p.label);
        }
        mako_mods::SATURATION => {
            let saturation = frame.saturation.or(frame.sample.then_some(5.0))?;
            let x = p.text(0.0, 0.0, "Saturation", p.label);
            p.text(x + 4.0, 0.0, &format!("{saturation:.1}"), p.ink);
        }
        mako_mods::PAPER_DOLL => {
            if !frame.sample && !frame.doll {
                return None;
            }
            p.grow(DOLL_SIZE.0, DOLL_SIZE.1);
        }
        mako_mods::ACTION_BAR => {
            let sample;
            let (spans, alpha) = match frame.action_bar {
                Some(line) => (line.spans, line.alpha),
                None if frame.sample => {
                    sample = [Span {
                        text: "Action bar".to_string(),
                        color: [1.0; 4],
                        format: Format::default(),
                    }];
                    (&sample[..], 1.0)
                }
                None => return None,
            };
            if spans.is_empty() {
                return None;
            }
            p.spans(spans, alpha, config.flag(id, "shadow"));
        }
        mako_mods::COMPASS => compass(config, frame, p)?,
        mako_mods::INVENTORY_HUD => inventory_grid(config, frame, p)?,
        mako_mods::KEYSTROKES => keystrokes(config, frame, p),
        mako_mods::ARMOR_STATUS => armor(config, frame, p)?,
        mako_mods::POTION_STATUS => potions(config, frame, p)?,
        mako_mods::TOGGLE_SPRINT => {
            if !config.flag(id, "status") {
                return None;
            }
            let state = if frame.sample {
                SprintState::Toggled
            } else {
                frame.sprint
            };
            let text = match state {
                SprintState::Idle => return None,
                SprintState::Toggled => "[Sprinting (Toggled)]",
                SprintState::Sprinting => "[Sprinting (Vanilla)]",
                SprintState::Sneaking => "[Sneaking]",
            };
            p.text(0.0, 0.0, text, p.ink);
        }
        mako_mods::TOGGLE_SNEAK => {
            if !config.flag(id, "status") || !(frame.sneak_toggled || frame.sample) {
                return None;
            }
            p.text(0.0, 0.0, "[Sneaking (Toggled)]", p.ink);
        }
        _ => return None,
    }
    Some(())
}

fn compass_marks(yaw: f32, span: f32) -> impl Iterator<Item = (f32, Option<&'static str>, bool)> {
    const NAMES: [&str; 8] = ["S", "SW", "W", "NW", "N", "NE", "E", "SE"];
    (0..24).filter_map(move |step| {
        let angle = step as f32 * 15.0;
        let away = (angle - yaw + 180.0).rem_euclid(360.0) - 180.0;
        let name = (step % 3 == 0).then(|| NAMES[step / 3]);
        (away.abs() <= span / 2.0).then_some((away / span, name, step % 6 == 0))
    })
}

fn compass(config: &ModConfig, frame: &HudFrame, p: &mut Painter) -> Option<()> {
    let id = mako_mods::COMPASS;
    if frame.position.is_none() && !frame.sample {
        return None;
    }
    let width = match config.value(id, "width") {
        Some(SettingValue::Number(width)) => width.clamp(80.0, 240.0),
        _ => 120.0,
    };
    let yaw = frame.yaw.rem_euclid(360.0);
    let corners = config.flag(id, "corners");
    let degrees = config.flag(id, "degrees");
    p.grow(width, if degrees { 25.0 } else { 14.0 });
    for (offset, name, cardinal) in compass_marks(yaw, width) {
        let x = (width / 2.0 + offset * width).round();
        let alpha = (1.0 - (offset.abs() * 2.0).powi(3)).clamp(0.0, 1.0);
        if alpha < 0.05 {
            continue;
        }
        match name.filter(|_| cardinal || corners) {
            Some(name) => {
                let half = (p.font.width(name) / 2.0).floor();
                let color = if cardinal { p.ink } else { p.label };
                p.faded(x - half, 3.0, name, color, alpha);
            }
            None => p.rect(Rect::new(x, 5.0, 1.0, 4.0), rgba(p.label, 0.7 * alpha), 0.0),
        }
    }
    let middle = (width / 2.0).round();
    p.rect(Rect::new(middle, 0.0, 1.0, 2.0), rgb(p.ink), 0.0);
    p.rect(Rect::new(middle, 12.0, 1.0, 2.0), rgb(p.ink), 0.0);
    if degrees {
        let mut buffer = itoa::Buffer::new();
        let text = buffer.format(compass_degrees(yaw));
        let half = (p.font.width(text) / 2.0).floor();
        p.text(middle - half, 17.0, text, p.ink);
    }
    Some(())
}

fn inventory_grid(config: &ModConfig, frame: &HudFrame, p: &mut Painter) -> Option<()> {
    const STEP: f32 = 18.0;
    let id = mako_mods::INVENTORY_HUD;
    if let Some(items) = frame.stacks() {
        if config.flag(id, "hide_empty") && items.main.iter().all(ModernStack::is_empty) {
            return None;
        }
        let boxes = config.flag(id, "slots");
        p.grow(9.0 * STEP - 2.0, 3.0 * STEP - 2.0);
        for (slot, stack) in items.main.iter().enumerate() {
            let (x, y) = ((slot % 9) as f32 * STEP, (slot / 9) as f32 * STEP);
            if boxes {
                p.rect(Rect::new(x, y, 16.0, 16.0), rgba(p.ink, 0.1), 1.0);
            }
            if !stack.is_empty() {
                p.modern_stack(x, y, stack);
            }
        }
        return Some(());
    }
    let sample = [
        (2usize, ItemStack::new(373, 1, 8229)),
        (3, ItemStack::new(373, 1, 8229)),
        (11, ItemStack::new(322, 8, 0)),
        (17, ItemStack::new(368, 16, 0)),
    ];
    let stack_at = |slot: usize| {
        if frame.sample {
            let found = sample.iter().find(|(at, _)| *at == slot);
            return found.map(|(_, stack)| stack);
        }
        frame.inventory.slot(MAIN_START + slot)
    };
    if config.flag(id, "hide_empty") && (0..27).all(|slot| stack_at(slot).is_none()) {
        return None;
    }
    let boxes = config.flag(id, "slots");
    p.grow(9.0 * STEP - 2.0, 3.0 * STEP - 2.0);
    for slot in 0..27 {
        let (x, y) = ((slot % 9) as f32 * STEP, (slot / 9) as f32 * STEP);
        if boxes {
            p.rect(Rect::new(x, y, 16.0, 16.0), rgba(p.ink, 0.1), 1.0);
        }
        if let Some(stack) = stack_at(slot) {
            p.stack(x, y, stack);
        }
    }
    Some(())
}

fn key_box(p: &mut Painter, rect: Rect, label: &str, sub: Option<&str>, down: bool, idle: Color) {
    let fill = if down { rgba(p.ink, 0.85) } else { idle };
    p.panel(rect, fill, 2.0);
    p.edge(rect, 2.0);
    let color = if down { PANEL } else { p.ink };
    match sub {
        None => p.centered(rect, label, color, !down),
        Some(sub) => {
            let top = Rect::new(rect.x, rect.y + 1.0, rect.w, 10.0);
            p.centered(top, label, color, !down);
            let dim = if down { PANEL } else { DIM };
            let bottom = Rect::new(rect.x, rect.y + 10.0, rect.w, 10.0);
            p.centered(bottom, sub, dim, !down);
        }
    }
}

fn keystrokes(config: &ModConfig, frame: &HudFrame, p: &mut Painter) {
    let keys = if frame.sample {
        Keys {
            forward: true,
            attack: true,
            ..Keys::default()
        }
    } else {
        frame.keys
    };
    let idle = style(mako_mods::KEYSTROKES, config)
        .background
        .unwrap_or(rgba(PANEL, 0.0));
    let step = KEY + GAP;
    key_box(
        p,
        Rect::new(step, 0.0, KEY, KEY),
        "W",
        None,
        keys.forward,
        idle,
    );
    key_box(
        p,
        Rect::new(0.0, step, KEY, KEY),
        "A",
        None,
        keys.left,
        idle,
    );
    key_box(
        p,
        Rect::new(step, step, KEY, KEY),
        "S",
        None,
        keys.back,
        idle,
    );
    key_box(
        p,
        Rect::new(step * 2.0, step, KEY, KEY),
        "D",
        None,
        keys.right,
        idle,
    );
    let mut y = step * 2.0;
    let width = step * 3.0 - GAP;
    if config.flag(mako_mods::KEYSTROKES, "mouse") {
        let half = (width - GAP) / 2.0;
        let with_cps = config.flag(mako_mods::KEYSTROKES, "mouse_cps");
        let h = if with_cps { KEY } else { 14.0 };
        let (left, right) = if frame.sample { (12, 4) } else { frame.cps };
        let buttons = [("LMB", keys.attack, left), ("RMB", keys.use_item, right)];
        for (i, (label, down, cps)) in buttons.into_iter().enumerate() {
            let rect = Rect::new(i as f32 * (half + GAP), y, half, h);
            let count = with_cps.then(|| cps.to_string());
            key_box(p, rect, label, count.as_deref(), down, idle);
        }
        y += h + GAP;
    }
    if config.flag(mako_mods::KEYSTROKES, "space") {
        let rect = Rect::new(0.0, y, width, 10.0);
        let fill = if keys.jump { rgba(p.ink, 0.85) } else { idle };
        p.panel(rect, fill, 2.0);
        p.edge(rect, 2.0);
        let bar = if keys.jump { rgb(PANEL) } else { rgb(p.ink) };
        p.rect(Rect::new(width / 2.0 - 10.0, y + 4.0, 20.0, 2.0), bar, 1.0);
    }
}
fn held_shows(config: &ModConfig, stack: &ItemStack) -> bool {
    !config.flag(mako_mods::ARMOR_STATUS, "held_tools_only") || max_damage(stack.item) > 0
}

/// The armour widget on 1.21.11 stacks: the worn pieces from head to feet, then the held
/// item when the setting asks for it, each with its durability line.
fn modern_armor(config: &ModConfig, items: &ModernItems, p: &mut Painter) -> Option<()> {
    let held_on = config.flag(mako_mods::ARMOR_STATUS, "held")
        && (!config.flag(mako_mods::ARMOR_STATUS, "held_tools_only") || items.held.durable());
    let mut row = 0.0f32;
    let worn = items.armor.iter().chain(held_on.then_some(&items.held));
    for stack in worn.filter(|stack| !stack.is_empty()) {
        let y = row * 17.0;
        row += 1.0;
        p.modern_item(0.0, y, stack);
        let max = stack.max_damage;
        let durability = config.choice(mako_mods::ARMOR_STATUS, "durability");
        if max > 0 && durability != 4 {
            let left = (max - stack.damage).max(0);
            let fraction = (f64::from(left) / f64::from(max)).clamp(0.0, 1.0);
            if durability == 3 {
                if stack.damage > 0 {
                    p.durability_bar(0.0, y, f64::from(stack.damage) / f64::from(max));
                }
                continue;
            }
            let mut left_buf = itoa::Buffer::new();
            let mut max_buf = itoa::Buffer::new();
            let mut percent_buf = itoa::Buffer::new();
            let mut bytes = [0u8; 24];
            let mut put = |parts: &[&str]| {
                let mut len = 0;
                for part in parts {
                    bytes[len..len + part.len()].copy_from_slice(part.as_bytes());
                    len += part.len();
                }
                len
            };
            let len = match durability {
                1 => put(&[left_buf.format(left), "/", max_buf.format(max)]),
                2 => {
                    let percent = if left > 0 {
                        (left * 100 + max - 1) / max
                    } else {
                        0
                    };
                    put(&[percent_buf.format(percent), "%"])
                }
                _ => put(&[left_buf.format(left)]),
            };
            let text = std::str::from_utf8(&bytes[..len]).unwrap_or("");
            let color = if config.flag(mako_mods::ARMOR_STATUS, "durability_color") {
                durability_color(fraction)
            } else {
                p.ink
            };
            p.text(19.0, y + 4.0, text, color);
        } else if stack.count > 1 {
            p.text(
                19.0,
                y + 4.0,
                itoa::Buffer::new().format(stack.count),
                p.ink,
            );
        }
    }
    (row > 0.0).then_some(())
}

fn armor(config: &ModConfig, frame: &HudFrame, p: &mut Painter) -> Option<()> {
    if let Some(items) = frame.stacks() {
        return modern_armor(config, items, p);
    }
    let sample = sample_armor();
    let mut stacks: Vec<&ItemStack> = Vec::with_capacity(5);
    if frame.sample {
        stacks.extend(sample.iter().flatten());
    } else {
        stacks.extend((0..ARMOR_SLOTS).filter_map(|i| frame.inventory.slot(ARMOR_START + i)));
        if config.flag(mako_mods::ARMOR_STATUS, "held") {
            stacks.extend(
                frame
                    .inventory
                    .held()
                    .filter(|stack| held_shows(config, stack)),
            );
        }
    }
    if stacks.is_empty() {
        return None;
    }
    let durability = config.choice(mako_mods::ARMOR_STATUS, "durability");
    let colored_durability = config.flag(mako_mods::ARMOR_STATUS, "durability_color");
    for (row, stack) in stacks.into_iter().enumerate() {
        let y = row as f32 * 17.0;
        p.item(0.0, y, stack);
        let max = max_damage(stack.item);
        if max > 0 && durability != 4 {
            let left = i32::from(max) - i32::from(stack.damage);
            let fraction = (f64::from(left.max(0)) / f64::from(max)).clamp(0.0, 1.0);
            let left = left.max(0);
            if durability == 3 {
                if stack.damage > 0 {
                    p.durability_bar(0.0, y, f64::from(stack.damage) / f64::from(max));
                }
            } else {
                let mut bytes = [0u8; 24];
                let len = if durability == 1 {
                    let mut left_buf = itoa::Buffer::new();
                    let left_text = left_buf.format(left);
                    bytes[..left_text.len()].copy_from_slice(left_text.as_bytes());
                    let mut len = left_text.len();
                    bytes[len] = b'/';
                    len += 1;
                    let mut max_buf = itoa::Buffer::new();
                    let max_text = max_buf.format(max);
                    bytes[len..len + max_text.len()].copy_from_slice(max_text.as_bytes());
                    len += max_text.len();
                    len
                } else if durability == 2 {
                    let percent = if left > 0 {
                        (left * 100 + i32::from(max) - 1) / i32::from(max)
                    } else {
                        0
                    };
                    let mut percent_buf = itoa::Buffer::new();
                    let percent_text = percent_buf.format(percent);
                    bytes[..percent_text.len()].copy_from_slice(percent_text.as_bytes());
                    let len = percent_text.len();
                    bytes[len] = b'%';
                    len + 1
                } else {
                    let mut left_buf = itoa::Buffer::new();
                    let left_text = left_buf.format(left);
                    bytes[..left_text.len()].copy_from_slice(left_text.as_bytes());
                    left_text.len()
                };
                let text = std::str::from_utf8(&bytes[..len]).unwrap_or("");
                let color = if colored_durability {
                    durability_color(fraction)
                } else {
                    p.ink
                };
                p.text(19.0, y + 4.0, text, color);
            }
        } else if stack.count > 1 {
            p.text(
                19.0,
                y + 4.0,
                itoa::Buffer::new().format(i32::from(stack.count)),
                p.ink,
            );
        }
    }
    Some(())
}

fn potions(config: &ModConfig, frame: &HudFrame, p: &mut Painter) -> Option<()> {
    let list = if frame.sample {
        frame
            .stacks()
            .map(|items| &items.potions[..])
            .filter(|potions| !potions.is_empty())
            .unwrap_or(&SAMPLE_POTIONS)
    } else {
        frame.potions
    };
    if list.is_empty() {
        return None;
    }
    let icons = config.flag(mako_mods::POTION_STATUS, "icons");
    let mut y = 0.0;
    for line in list {
        let kind = usize::from(line.id)
            .checked_sub(1)
            .and_then(|idx| POTIONS.get(idx))
            .filter(|k| k.id == line.id);
        if kind.is_none() && line.name.is_none() {
            continue;
        }
        let x = if icons { 21.0 } else { 0.0 };
        if icons && let Some(src) = line.sprite {
            p.sprite(0.0, y, 18.0, src);
        } else if icons && let Some(icon) = kind.and_then(|k| k.icon) {
            let src = [
                (GUI_INVENTORY.x + u32::from(icon % 8) * 18) as f32,
                (GUI_INVENTORY.y + 198 + u32::from(icon / 8) * 18) as f32,
                18.0,
                18.0,
            ];
            p.sprite(0.0, y, 18.0, src);
        }
        let name = match (kind, line.name) {
            (Some(kind), _) => frame.lang.get(kind.key).unwrap_or(kind.name),
            (None, Some((key, english))) => frame.lang.get(key).unwrap_or(english),
            (None, None) => continue,
        };
        let title = format!("{name}{}", level(frame.lang, line.amplifier));
        p.text(x, y, &title, p.ink);
        p.text(x, y + 10.0, &duration_text(line.ticks), DIM);
        y += 22.0;
    }
    Some(())
}

pub fn pack_lines<'a>(
    packs: &'a [String],
    server: Option<&'a str>,
    rows: usize,
) -> impl Iterator<Item = &'a str> {
    server
        .into_iter()
        .chain(packs.iter().map(String::as_str))
        .chain(std::iter::once("Default"))
        .take(rows.max(1))
}

pub fn server_without_port(address: &str) -> &str {
    let Some((host, port)) = address.rsplit_once(':') else {
        return address;
    };
    if !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()) {
        host
    } else {
        address
    }
}

pub fn hud_ids() -> impl Iterator<Item = &'static str> {
    BUILTIN.iter().filter(|m| m.movable_hud()).map(|m| m.id)
}

pub fn is_server_widget(id: &str) -> bool {
    matches!(id, mako_mods::BOSS_BAR | mako_mods::SCOREBOARD)
}

enum ServerWidget<'a> {
    Boss(&'a BossBar, BossStyle),
    Board(&'a Sidebar, BoardStyle),
}

impl<'a> ServerWidget<'a> {
    fn new(id: &str, config: &ModConfig, frame: &HudFrame<'a>) -> Option<Self> {
        if !is_server_widget(id) {
            return None;
        }
        let mut style = UiStyle::from_config(config, |candidate| id == candidate);
        match id {
            mako_mods::BOSS_BAR => {
                style.boss.hidden &= !frame.sample;
                let boss = frame
                    .server_ui
                    .map(|server| &server.boss)
                    .filter(|boss| boss.is_showing())
                    .or_else(|| frame.sample.then(BossBar::preview))?;
                Some(Self::Boss(boss, style.boss))
            }
            mako_mods::SCOREBOARD => {
                style.board.hidden &= !frame.sample;
                let board = frame
                    .server_ui
                    .map(|server| &server.sidebar)
                    .filter(|board| !board.is_empty())
                    .or_else(|| frame.sample.then(|| Sidebar::preview(frame.font)))?;
                Some(Self::Board(board, style.board))
            }
            _ => None,
        }
    }

    fn size(&self, font: &BitmapFont) -> Option<(f32, f32)> {
        match *self {
            Self::Boss(boss, style) => boss.size(font, style),
            Self::Board(board, style) => board.size(style),
        }
    }

    fn layout(
        &self,
        font: &BitmapFont,
        screen: (f32, f32),
        placement: Option<Placement>,
    ) -> Option<(Rect, f32)> {
        match *self {
            Self::Boss(boss, style) => boss.layout(font, screen, style, placement),
            Self::Board(board, style) => board.layout(screen, style, placement),
        }
    }

    fn paint(&self, ui: &mut Ui, font: &BitmapFont, rect: Rect) {
        match *self {
            Self::Boss(boss, style) => boss.draw_positioned(ui, font, style, rect, 1.0),
            Self::Board(board, style) => board.draw_positioned(ui, font, style, rect, 1.0),
        }
    }
}

pub fn element_size(id: &str, config: &ModConfig, frame: &HudFrame) -> Option<(f32, f32)> {
    if is_server_widget(id) {
        return ServerWidget::new(id, config, frame)?.size(frame.font);
    }
    let mut painter = Painter {
        ui: None,
        font: frame.font,
        items: frame.items,
        origin: (0.0, 0.0),
        extent: (0.0, 0.0),
        glass: false,
        ink: WHITE,
        label: WHITE,
        edge: None,
    };
    content(id, config, frame, &mut painter)?;
    let pad = if padded(id, config) { PAD * 2.0 } else { 0.0 };
    let (w, h) = painter.extent;
    Some(((w + pad).ceil(), (h + pad).ceil()))
}

pub fn paint(
    ui: &mut Ui,
    id: &str,
    config: &ModConfig,
    frame: &HudFrame,
    (x, y): (f32, f32),
    size: (f32, f32),
) {
    if let Some(widget) = ServerWidget::new(id, config, frame) {
        widget.paint(
            ui,
            frame.font,
            Rect {
                x,
                y,
                w: size.0,
                h: size.1,
            },
        );
        return;
    }
    let look = style(id, config);
    let keystrokes = id == mako_mods::KEYSTROKES;
    let pad = match look.background {
        Some(fill) if padded(id, config) => {
            if config.flag(id, "blur") {
                let tint = [fill[0], fill[1], fill[2], fill[3] * 0.75];
                ui.blur_rect(x, y, size.0, size.1, tint, 2.0);
            } else {
                ui.rect(x, y, size.0, size.1, fill, 1.0);
            }
            PAD
        }
        _ => 0.0,
    };
    if let Some(edge) = look.border.filter(|_| !keystrokes) {
        ui.stroke(x, y, size.0, size.1, edge, 1.0, 1.0);
    }
    let mut painter = Painter {
        ui: Some(ui),
        font: frame.font,
        items: frame.items,
        origin: (x + pad, y + pad),
        extent: (0.0, 0.0),
        glass: config.flag(id, "blur"),
        ink: look.ink,
        label: look.label,
        edge: look.border.filter(|_| keystrokes),
    };
    content(id, config, frame, &mut painter);
}

pub fn element_rect(placement: Placement, size: (f32, f32), screen: (f32, f32)) -> Rect {
    let (w, h) = (size.0 * placement.scale, size.1 * placement.scale);
    let room_x = (screen.0 - w - 2.0 * MARGIN).max(0.0);
    let room_y = (screen.1 - h - 2.0 * MARGIN).max(0.0);
    let position = |anchor: f32, room: f32| {
        let offset = MARGIN + anchor * room;
        if anchor == 0.5 {
            offset
        } else {
            offset.round()
        }
    };
    Rect {
        x: position(placement.x, room_x),
        y: position(placement.y, room_y),
        w,
        h,
    }
}

pub fn placement_at(top_left: (f32, f32), rect: Rect, screen: (f32, f32), scale: f32) -> Placement {
    let room_x = (screen.0 - rect.w - 2.0 * MARGIN).max(0.0);
    let room_y = (screen.1 - rect.h - 2.0 * MARGIN).max(0.0);
    let fraction = |v: f32, room: f32| {
        if room > 0.0 {
            ((v - MARGIN) / room).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    Placement {
        x: fraction(top_left.0, room_x),
        y: fraction(top_left.1, room_y),
        scale,
    }
}

pub fn draw_scaled(
    ui: &mut Ui,
    id: &str,
    config: &ModConfig,
    frame: &HudFrame,
    rect: Rect,
    scale: f32,
) {
    let Some(size) = element_size(id, config, frame) else {
        return;
    };
    draw_scaled_sized(ui, id, config, frame, rect, scale, size);
}

fn draw_scaled_sized(
    ui: &mut Ui,
    id: &str,
    config: &ModConfig,
    frame: &HudFrame,
    rect: Rect,
    scale: f32,
    size: (f32, f32),
) {
    let base = ui.scale();
    ui.set_scale(base * scale);
    paint(
        ui,
        id,
        config,
        frame,
        (rect.x / scale, rect.y / scale),
        size,
    );
    ui.set_scale(base);
}

pub fn snapped_scale(scale: f32, _base: f32) -> f32 {
    (scale * 100.0).round() / 100.0
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

fn nearest_clear_rect(
    rect: Rect,
    screen: (f32, f32),
    others: impl Iterator<Item = Rect> + Clone,
) -> Option<Rect> {
    let max_x = screen.0 - rect.w - MARGIN;
    let max_y = screen.1 - rect.h - MARGIN;
    let xs = [rect.x, MARGIN, max_x].into_iter().chain(
        others
            .clone()
            .flat_map(|edge| [edge.x - rect.w, (edge.x + edge.w).ceil()]),
    );
    let ys = [rect.y, MARGIN, max_y].into_iter().chain(
        others
            .clone()
            .flat_map(|edge| [edge.y - rect.h, (edge.y + edge.h).ceil()]),
    );
    let mut closest = None;
    let mut best = f32::INFINITY;
    for x in xs.map(f32::floor).filter(|&x| x >= MARGIN && x <= max_x) {
        let dx = (x - rect.x).powi(2);
        if dx >= best {
            continue;
        }
        for y in ys
            .clone()
            .map(f32::floor)
            .filter(|&y| y >= MARGIN && y <= max_y)
        {
            let distance = dx + (y - rect.y).powi(2);
            let candidate = Rect { x, y, ..rect };
            if distance < best && others.clone().all(|other| !overlaps(candidate, other)) {
                closest = Some(candidate);
                best = distance;
            }
        }
    }
    closest
}

fn make_room_at_edge(
    config: &ModConfig,
    screen: (f32, f32),
    entries: &[(&str, Rect, f32)],
    pending: &[bool],
    index: usize,
    reserved: [Option<Rect>; 2],
) -> Option<(Rect, usize, Rect)> {
    let rect = entries[index].1;
    let mut nearest: Option<(f32, Rect, usize, Rect)> = None;
    for block in reserved
        .into_iter()
        .flatten()
        .filter(|&block| overlaps(rect, block))
    {
        for (x, y) in [
            ((block.x - rect.w).floor(), rect.y),
            ((block.x + block.w).ceil(), rect.y),
            (rect.x, (block.y - rect.h).floor()),
            (rect.x, (block.y + block.h).ceil()),
        ] {
            let candidate = Rect { x, y, ..rect };
            if x < MARGIN
                || y < MARGIN
                || x + rect.w > screen.0 - MARGIN
                || y + rect.h > screen.1 - MARGIN
            {
                continue;
            }
            let occupants = entries
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index && !pending[*other]);
            let mut colliding = occupants
                .clone()
                .filter(|(_, entry)| overlaps(candidate, entry.1));
            let Some((neighbor, &(id, neighbor_rect, _))) = colliding.next() else {
                continue;
            };
            if is_server_widget(id)
                || config.saved_placement(id).is_some()
                || colliding.next().is_some()
            {
                continue;
            }
            let obstacles = occupants
                .filter(|(other, _)| *other != neighbor)
                .map(|(_, entry)| entry.1)
                .chain(std::iter::once(candidate));
            if let Some(moved) = nearest_clear_rect(neighbor_rect, screen, obstacles) {
                let distance = (x - rect.x).abs()
                    + (y - rect.y).abs()
                    + (moved.x - neighbor_rect.x).abs()
                    + (moved.y - neighbor_rect.y).abs();
                if nearest.is_none_or(|(best, ..)| distance < best) {
                    nearest = Some((distance, candidate, neighbor, moved));
                }
            }
        }
    }
    nearest.map(|(_, candidate, neighbor, moved)| (candidate, neighbor, moved))
}

fn shift_conflicting_defaults(
    config: &ModConfig,
    screen: (f32, f32),
    entries: &mut [(&str, Rect, f32)],
) {
    let reserved = [mako_mods::BOSS_BAR, mako_mods::SCOREBOARD].map(|id| {
        entries
            .iter()
            .find(|(entry, ..)| *entry == id)
            .map(|entry| entry.1)
    });
    if reserved.iter().all(Option::is_none) {
        return;
    }
    let mut pending = [false; BUILTIN.len()];
    for (index, &(id, rect, _)) in entries.iter().enumerate() {
        pending[index] = !is_server_widget(id)
            && reserved
                .iter()
                .flatten()
                .any(|&blocked| overlaps(rect, blocked))
            && config.saved_placement(id).is_none();
    }
    let area = |rect: Rect| rect.w * rect.h;
    while let Some((index, &(_, rect, _))) = entries
        .iter()
        .enumerate()
        .filter(|(index, _)| pending[*index])
        .max_by(|(_, a), (_, b)| area(a.1).total_cmp(&area(b.1)))
    {
        pending[index] = false;
        let others = entries
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index && !pending[*other])
            .map(|(_, &(_, rect, _))| rect);
        if let Some(candidate) = nearest_clear_rect(rect, screen, others) {
            entries[index].1 = candidate;
        } else if let Some((candidate, neighbor, moved)) =
            make_room_at_edge(config, screen, entries, &pending, index, reserved)
        {
            entries[index].1 = candidate;
            entries[neighbor].1 = moved;
        }
    }
}

pub fn layout(
    config: &ModConfig,
    active: impl Fn(&str) -> bool,
    frame: &HudFrame,
    (screen, base): ((f32, f32), f32),
    out: &mut Vec<(&'static str, Rect, f32)>,
) {
    out.clear();
    collect(config, active, frame, (screen, base), out);
    shift_conflicting_defaults(config, screen, out);
}

fn collect(
    config: &ModConfig,
    active: impl Fn(&str) -> bool,
    frame: &HudFrame,
    (screen, base): ((f32, f32), f32),
    out: &mut Vec<(&'static str, Rect, f32)>,
) {
    for id in hud_ids() {
        if !active(id) {
            continue;
        }
        if is_server_widget(id) {
            if let Some(widget) = ServerWidget::new(id, config, frame)
                && let Some((rect, scale)) =
                    widget.layout(frame.font, screen, config.saved_placement(id))
            {
                out.push((id, rect, scale));
            }
            continue;
        }
        let (Some(size), Some(placement)) = (element_size(id, config, frame), config.placement(id))
        else {
            continue;
        };
        let scale = snapped_scale(placement.scale, base);
        let placement = Placement { scale, ..placement };
        out.push((id, element_rect(placement, size, screen), scale));
    }
}

pub fn draw_one(ui: &mut Ui, id: &str, config: &ModConfig, frame: &HudFrame) {
    let (Some(size), Some(placement)) = (element_size(id, config, frame), config.placement(id))
    else {
        return;
    };
    let scale = snapped_scale(placement.scale, ui.scale());
    let rect = element_rect(Placement { scale, ..placement }, size, ui.size());
    draw_scaled(ui, id, config, frame, rect, scale);
}

pub fn draw_all(
    ui: &mut Ui,
    config: &ModConfig,
    active: impl Fn(&str) -> bool,
    frame: &HudFrame,
    scratch: &mut Vec<(&'static str, Rect, f32)>,
) {
    draw_all_around(ui, config, active, frame, &[], scratch);
}

/// `draw_all` for a client that draws the boss bars and the sidebar itself: `server` is where
/// they are, so widgets left at their default place move out of the way.
pub fn draw_all_around(
    ui: &mut Ui,
    config: &ModConfig,
    active: impl Fn(&str) -> bool,
    frame: &HudFrame,
    server: &[(&'static str, Rect, f32)],
    scratch: &mut Vec<(&'static str, Rect, f32)>,
) {
    let screen = (ui.size(), ui.scale());
    scratch.clear();
    collect(config, active, frame, screen, scratch);
    for entry in server {
        if !scratch.iter().any(|(id, ..)| *id == entry.0) {
            scratch.push(*entry);
        }
    }
    shift_conflicting_defaults(config, screen.0, scratch);
    for &(id, rect, scale) in scratch.iter() {
        if !is_server_widget(id) && scale > 0.0 {
            let size = ((rect.w / scale).round(), (rect.h / scale).round());
            draw_scaled_sized(ui, id, config, frame, rect, scale, size);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame<'a>(
        font: &'a BitmapFont,
        items: &'a ItemIcons,
        inventory: &'a Inventory,
        lang: &'a Translations,
        sample: bool,
    ) -> HudFrame<'a> {
        HudFrame {
            font,
            items,
            inventory,
            lang,
            server_ui: None,
            fps: 0,
            ping: None,
            item_count: None,
            playtime: 0,
            day: None,
            stopwatch: Duration::ZERO,
            combo: 0,
            ender_pearl: None,
            golden_apple: None,
            server: None,
            server_icon: None,
            memory: None,
            cps: (3, 1),
            keys: Keys::default(),
            position: None,
            yaw: 0.0,
            sprint: SprintState::Idle,
            sneak_toggled: false,
            potions: &[],
            block: None,
            packs: &[],
            server_pack: None,
            speed: None,
            saturation: None,
            action_bar: None,
            doll: false,
            modern: None,
            sample,
        }
    }

    #[test]
    fn selected_item_counts_all_variants_in_carried_slots() {
        use mako_world::inventory::{HOTBAR_START, MAIN_START};

        let mut inventory = Inventory::default();
        inventory.set_slot(0, Some(ItemStack::new(322, 64, 0)));
        inventory.set_slot(MAIN_START - 1, Some(ItemStack::new(322, 64, 0)));
        inventory.set_slot(MAIN_START, Some(ItemStack::new(322, 12, 0)));
        inventory.set_slot(HOTBAR_START, Some(ItemStack::new(322, 5, 1)));
        inventory.set_slot(HOTBAR_START + 8, Some(ItemStack::new(262, 64, 0)));
        let mut config = ModConfig::default();
        assert_eq!(item_count(&config, &inventory), 64);
        assert!(config.set_value(ITEM_COUNTER, "item", mako_mods::SettingValue::Choice(1)));
        assert_eq!(item_count(&config, &inventory), 17);
        if let Some(stack) = inventory.held_mut() {
            stack.count -= 1;
        }
        assert_eq!(item_count(&config, &inventory), 16);
    }

    #[test]
    fn pack_lines_list_the_highest_priority_pack_first() {
        let packs = ["Faithful".to_string(), "Low fire".to_string()];
        assert_eq!(
            pack_lines(&packs, Some("server"), 10).collect::<Vec<_>>(),
            ["server", "Faithful", "Low fire", "Default"]
        );
        assert_eq!(
            pack_lines(&packs, None, 2).collect::<Vec<_>>(),
            ["Faithful", "Low fire"]
        );
        assert_eq!(pack_lines(&[], None, 0).collect::<Vec<_>>(), ["Default"]);
    }

    #[test]
    fn modern_item_widgets_size_from_the_1_21_11_stacks() {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let config = ModConfig::default();
        let stack = |count, damage, max_damage| ModernStack {
            icon: Some(1),
            rgb: 0xffffff,
            count,
            damage,
            max_damage,
        };
        let mut modern = ModernItems::default();
        let mut live = frame(&font, &items, &inventory, &lang, false);
        // Nothing carried: the widgets that hide when empty draw nothing.
        let empty = ModernItems::default();
        live.modern = Some(&empty);
        assert!(element_size(mako_mods::ARMOR_STATUS, &config, &live).is_none());
        assert!(element_size(mako_mods::BLOCK_INFO, &config, &live).is_none());
        modern.armor[0] = stack(1, 10, 363);
        modern.armor[2] = stack(1, 0, 225);
        modern.held = stack(1, 5, 1561);
        modern.main[4] = stack(16, 0, 0);
        modern.counter = stack(1, 0, 0);
        modern.counted = 42;
        modern.block.present = true;
        modern.block.stack = stack(1, 0, 0);
        modern.block_name = "Stone".into();
        live.modern = Some(&modern);
        let held = element_size(mako_mods::ARMOR_STATUS, &config, &live).unwrap();
        let armour = {
            let mut no_held = config.clone();
            assert!(no_held.set_value(
                mako_mods::ARMOR_STATUS,
                "held",
                mako_mods::SettingValue::Bool(false)
            ));
            element_size(mako_mods::ARMOR_STATUS, &no_held, &live).unwrap()
        };
        assert!(held.1 > armour.1, "the held item adds a row");
        assert!(armour.1 >= 17.0 + 16.0, "two worn pieces make two rows");
        let grid = element_size(mako_mods::INVENTORY_HUD, &config, &live).unwrap();
        assert!(grid.0 >= 9.0 * 18.0 - 2.0 && grid.1 >= 3.0 * 18.0 - 2.0);
        assert!(element_size(ITEM_COUNTER, &config, &live).unwrap().0 > 19.0);
        assert!(
            element_size(mako_mods::BLOCK_INFO, &config, &live)
                .unwrap()
                .0
                > 19.0
        );
    }

    #[test]
    fn pack_display_draws_only_when_on() {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let config = ModConfig::default();
        let live = frame(&font, &items, &inventory, &lang, false);
        let id = mako_mods::PACK_DISPLAY;
        assert!(hud_ids().any(|hud| hud == id));
        assert!(element_size(id, &config, &live).is_some());
        assert!(!config.enabled(id));
    }

    #[test]
    fn held_tools_only_hides_items_without_durability() {
        let mut config = ModConfig::default();
        let sword = ItemStack::new(276, 1, 0);
        let stone = ItemStack::new(1, 64, 0);
        let potion = ItemStack::new(373, 1, 0);
        assert!(!config.flag(mako_mods::ARMOR_STATUS, "held_tools_only"));
        assert!(held_shows(&config, &stone));
        assert!(held_shows(&config, &potion));
        assert!(config.set_value(
            mako_mods::ARMOR_STATUS,
            "held_tools_only",
            mako_mods::SettingValue::Bool(true)
        ));
        assert!(held_shows(&config, &sword));
        assert!(!held_shows(&config, &stone));
        assert!(!held_shows(&config, &potion));
    }

    #[test]
    fn default_places_do_not_overlap() {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let mut config = ModConfig::default();
        for id in hud_ids() {
            config.set_enabled(id, true);
        }
        let sample = frame(&font, &items, &inventory, &lang, true);
        for screen in [(320.0, 240.0), (427.0, 240.0), (640.0, 360.0)] {
            config.gui_height = mako_mods::GuiHeight(screen.1);
            let mut rects = Vec::new();
            layout(&config, |_| true, &sample, (screen, 2.0), &mut rects);
            assert_eq!(rects.len(), hud_ids().count());
            let bar = rects.iter().find(|(id, ..)| *id == mako_mods::ACTION_BAR);
            assert_eq!(bar.map(|(_, rect, _)| rect.y), Some(screen.1 - 72.0));
            for (i, (a_id, a, _)) in rects.iter().enumerate() {
                for (b_id, b, _) in &rects[i + 1..] {
                    let apart = a.x + a.w <= b.x
                        || b.x + b.w <= a.x
                        || a.y + a.h <= b.y
                        || b.y + b.h <= a.y;
                    assert!(apart, "{a_id} {a:?} overlaps {b_id} {b:?} at {screen:?}");
                }
            }
        }
    }

    #[test]
    fn server_hud_defaults_use_vanilla_edges_at_each_gui_scale() {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let config = ModConfig::default();
        let sample = frame(&font, &items, &inventory, &lang, true);
        for scale in [1.0, 2.0, 3.0, 4.0] {
            let screen = (1281.0_f32 / scale, 721.0_f32 / scale);
            let mut rects = Vec::new();
            layout(
                &config,
                is_server_widget,
                &sample,
                (screen, scale),
                &mut rects,
            );
            let boss = rects
                .iter()
                .find(|(id, ..)| *id == mako_mods::BOSS_BAR)
                .unwrap()
                .1;
            let board = rects
                .iter()
                .find(|(id, ..)| *id == mako_mods::SCOREBOARD)
                .unwrap()
                .1;
            assert_eq!(
                boss,
                Rect::new((screen.0.ceil() / 2.0).floor() - 91.0, 2.0, 182.0, 15.0)
            );
            assert_eq!(board.x + board.w, screen.0.ceil() - 1.0);
            assert_eq!(board.y + board.h, (screen.1.ceil() / 2.0).floor() + 9.0);
        }
    }

    #[test]
    fn server_hud_shifts_default_compass_but_respects_a_saved_position() {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let mut config = ModConfig::default();
        let id = mako_mods::COMPASS;
        let sample = frame(&font, &items, &inventory, &lang, true);
        let viewport = ((427.0, 240.0), 3.0);
        let mut rects = Vec::new();
        layout(&config, |key| key == id, &sample, viewport, &mut rects);
        let original = rects[0].1;
        let active = |key: &str| key == id || key == mako_mods::BOSS_BAR;
        layout(&config, active, &sample, viewport, &mut rects);
        assert_ne!(rects[0].1, original);
        assert!(config.saved_placement(id).is_none());
        assert!(!overlaps(rects[0].1, rects[1].1));
        config.set_placement(id, config.placement(id));
        layout(&config, active, &sample, viewport, &mut rects);
        assert_eq!(rects[0].1, original);
    }

    #[test]
    fn style_follows_colors_border_and_match_theme() {
        use mako_mods::SettingValue;
        let mut config = ModConfig::default();
        let id = mako_mods::FPS;
        let plain = style(id, &config);
        assert_eq!((plain.ink, plain.label), (WHITE, WHITE));
        assert!(plain.background.is_some() && plain.border.is_none());
        config.set_value(id, "text_color", SettingValue::Color(0x112233ff));
        config.set_value(id, "border", SettingValue::Bool(true));
        config.set_value(id, "background", SettingValue::Bool(false));
        let custom = style(id, &config);
        assert_eq!((custom.ink, custom.label), (0x112233, 0x112233));
        assert!(custom.background.is_none() && custom.border.is_some());
        config.set_value(id, "match_theme", SettingValue::Bool(true));
        config.accent = 0x3b82f6;
        let themed = style(id, &config);
        assert_eq!((themed.ink, themed.label), (0x112233, 0x3b82f6));
        assert_eq!(themed.border.map(|c| c[2]), Some(rgb(0x3b82f6)[2]));
        assert!(!padded(mako_mods::ARMOR_STATUS, &ModConfig::default()));
        assert!(!padded(mako_mods::KEYSTROKES, &ModConfig::default()));
        assert!(padded(mako_mods::PLAYTIME, &ModConfig::default()));
    }

    #[test]
    fn a_theme_colours_widgets_the_player_left_at_default() {
        use mako_mods::SettingValue;
        let id = mako_mods::FPS;
        let mut config = ModConfig::default();
        let vanilla = style(id, &config);
        config.hud_theme = mako_mods::HudColors {
            widget_text: Some(0x102030),
            widget_background: Some(0x405060),
            ..Default::default()
        };
        let themed = style(id, &config);
        assert_eq!((themed.ink, themed.label), (0x102030, 0x102030));
        let [r, g, b, a] = themed.background.unwrap();
        assert_eq!(
            [r, g, b],
            [rgb(0x405060)[0], rgb(0x405060)[1], rgb(0x405060)[2]]
        );
        // The player's own opacity stays.
        assert_eq!(a, vanilla.background.unwrap()[3]);
        // A colour the player chose wins over the theme.
        config.set_value(id, "text_color", SettingValue::Color(0x112233ff));
        config.set_value(id, "background_color", SettingValue::Color(0x778899aa));
        let own = style(id, &config);
        assert_eq!(own.ink, 0x112233);
        assert_eq!(own.background, Some(rgba_color(0x778899aa)));
        // No theme: exactly as before.
        config.hud_theme = mako_mods::HudColors::default();
        config.set_value(id, "text_color", SettingValue::Color(0xffffffff));
        assert_eq!(style(id, &config).ink, WHITE);
    }

    #[test]
    fn clock_follows_the_24_and_12_hour_formats() {
        let mut buffer = [0; 16];
        let mut text = |time, twelve, seconds| {
            clock_text(&mut buffer, time, twelve, seconds)
                .unwrap()
                .to_string()
        };
        assert_eq!(text((0, 5, 9), false, false), "00:05");
        assert_eq!(text((9, 5, 9), false, true), "09:05:09");
        assert_eq!(text((23, 59, 59), false, true), "23:59:59");
        assert_eq!(text((0, 5, 9), true, false), "12:05 AM");
        assert_eq!(text((12, 0, 0), true, false), "12:00 PM");
        assert_eq!(text((13, 30, 1), true, true), "1:30:01 PM");
        assert_eq!(text((23, 9, 0), true, false), "11:09 PM");
    }

    #[test]
    fn combo_hides_at_zero_only_when_asked() {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let mut config = ModConfig::default();
        let mut live = frame(&font, &items, &inventory, &lang, false);
        assert!(element_size(mako_mods::COMBO, &config, &live).is_some());
        assert!(config.set_value(
            mako_mods::COMBO,
            "hide_zero",
            mako_mods::SettingValue::Bool(true)
        ));
        assert_eq!(element_size(mako_mods::COMBO, &config, &live), None);
        live.combo = 4;
        assert!(element_size(mako_mods::COMBO, &config, &live).is_some());
    }

    #[test]
    fn cooldowns_show_only_running_timers_and_apples_when_enabled() {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let mut config = ModConfig::default();
        let mut live = frame(&font, &items, &inventory, &lang, false);
        assert_eq!(element_size(mako_mods::COOLDOWNS, &config, &live), None);
        live.ender_pearl = Some(7);
        let one_row = element_size(mako_mods::COOLDOWNS, &config, &live).unwrap();
        assert!(config.set_value(
            mako_mods::COOLDOWNS,
            "apple_seconds",
            mako_mods::SettingValue::Number(5.0),
        ));
        live.golden_apple = Some(3);
        let two_rows = element_size(mako_mods::COOLDOWNS, &config, &live).unwrap();
        assert!(two_rows.1 > one_row.1);
        live.ender_pearl = None;
        live.golden_apple = None;
        assert_eq!(element_size(mako_mods::COOLDOWNS, &config, &live), None);
    }

    #[test]
    fn block_info_shows_only_while_a_block_is_targeted() {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let mut config = ModConfig::default();
        let mut live = frame(&font, &items, &inventory, &lang, false);
        assert_eq!(element_size(mako_mods::BLOCK_INFO, &config, &live), None);
        let stone = ItemStack::new(1, 1, 0);
        live.block = Some(LookedAt {
            stack: &stone,
            name: "Stone",
            tool: None,
        });
        let with_icon = element_size(mako_mods::BLOCK_INFO, &config, &live).unwrap();
        assert!(config.set_value(
            mako_mods::BLOCK_INFO,
            "icon",
            mako_mods::SettingValue::Bool(false),
        ));
        let text_only = element_size(mako_mods::BLOCK_INFO, &config, &live).unwrap();
        assert!(with_icon.0 > text_only.0);
        live.block = Some(LookedAt {
            stack: &stone,
            name: "Stone",
            tool: Some(ToolLine {
                name: "Wooden Pickaxe",
                required: true,
                held_works: false,
            }),
        });
        let with_tool = element_size(mako_mods::BLOCK_INFO, &config, &live).unwrap();
        assert!(with_tool.1 > text_only.1);
        assert!(config.set_value(
            mako_mods::BLOCK_INFO,
            "tool",
            mako_mods::SettingValue::Bool(false),
        ));
        assert_eq!(
            element_size(mako_mods::BLOCK_INFO, &config, &live),
            Some(text_only)
        );
        let sample = frame(&font, &items, &inventory, &lang, true);
        assert!(element_size(mako_mods::BLOCK_INFO, &config, &sample).is_some());
    }

    #[test]
    fn server_address_hides_in_singleplayer_unless_asked() {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let mut config = ModConfig::default();
        let mut live = frame(&font, &items, &inventory, &lang, false);
        assert_eq!(
            element_size(mako_mods::SERVER_ADDRESS, &config, &live),
            None
        );
        live.server = Some("play.example.net:25565");
        assert!(element_size(mako_mods::SERVER_ADDRESS, &config, &live).is_some());
        live.server = None;
        assert!(config.set_value(
            mako_mods::SERVER_ADDRESS,
            "singleplayer",
            mako_mods::SettingValue::Bool(true),
        ));
        assert!(element_size(mako_mods::SERVER_ADDRESS, &config, &live).is_some());
    }

    #[test]
    fn stopwatch_shows_hundredths_and_hours_when_needed() {
        let mut buffer = [0; 24];
        let text = |buffer: &mut [u8; 24], ms| {
            stopwatch_text(buffer, Duration::from_millis(ms)).map(str::to_owned)
        };
        assert_eq!(text(&mut buffer, 0).as_deref(), Some("00:00.00"));
        assert_eq!(text(&mut buffer, 83_456).as_deref(), Some("01:23.45"));
        assert_eq!(text(&mut buffer, 3_723_990).as_deref(), Some("1:02:03.99"));
    }

    #[test]
    fn day_counter_needs_a_world_outside_the_editor() {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let config = ModConfig::default();
        let mut live = frame(&font, &items, &inventory, &lang, false);
        assert_eq!(element_size(mako_mods::DAY_COUNTER, &config, &live), None);
        live.day = Some(0);
        assert!(element_size(mako_mods::DAY_COUNTER, &config, &live).is_some());
        let sample = frame(&font, &items, &inventory, &lang, true);
        assert!(element_size(mako_mods::DAY_COUNTER, &config, &sample).is_some());
    }

    #[test]
    fn memory_shows_a_placeholder_when_unknown() {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let config = ModConfig::default();
        let mut live = frame(&font, &items, &inventory, &lang, false);
        let unknown = element_size(mako_mods::MEMORY, &config, &live).unwrap();
        live.memory = Some(412 << 20);
        let known = element_size(mako_mods::MEMORY, &config, &live).unwrap();
        assert!(known.0 > unknown.0);
        assert_eq!(unknown.1, known.1);
    }

    #[test]
    fn playtime_keeps_counting_past_one_day() {
        let mut buffer = [0; 24];
        assert_eq!(playtime_text(&mut buffer, 0), Some("00:00:00"));
        assert_eq!(playtime_text(&mut buffer, 3599), Some("00:59:59"));
        assert_eq!(playtime_text(&mut buffer, 90061), Some("25:01:01"));
    }

    #[test]
    fn empty_elements_hide_and_samples_show() {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let config = ModConfig::default();
        let live = frame(&font, &items, &inventory, &lang, false);
        for id in [
            mako_mods::COORDINATES,
            mako_mods::DIRECTION,
            mako_mods::ARMOR_STATUS,
            mako_mods::POTION_STATUS,
            mako_mods::TOGGLE_SPRINT,
            mako_mods::TOGGLE_SNEAK,
        ] {
            assert_eq!(element_size(id, &config, &live), None, "{id}");
        }
        assert!(element_size(mako_mods::FPS, &config, &live).is_some());
        assert!(element_size(mako_mods::PING, &config, &live).is_some());
        let sample = frame(&font, &items, &inventory, &lang, true);
        for id in hud_ids() {
            let (w, h) = element_size(id, &config, &sample).unwrap_or_default();
            assert!(w > 0.0 && h > 0.0, "{id}");
        }
        assert_eq!(element_size(mako_mods::FREELOOK, &config, &sample), None);
    }

    #[test]
    fn action_bar_shows_only_with_server_text_or_in_the_editor() {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let config = ModConfig::default();
        let id = mako_mods::ACTION_BAR;
        let text = [Span {
            text: "+5 coins".to_string(),
            color: [1.0; 4],
            format: Format::default(),
        }];
        let mut live = frame(&font, &items, &inventory, &lang, false);
        assert!(hud_ids().any(|hud| hud == id));
        assert_eq!(element_size(id, &config, &live), None);
        live.action_bar = Some(ActionLine {
            spans: &text,
            alpha: 1.0,
        });
        assert!(element_size(id, &config, &live).is_some());
        live.action_bar = Some(ActionLine {
            spans: &[],
            alpha: 1.0,
        });
        assert_eq!(element_size(id, &config, &live), None);
        live.action_bar = None;
        live.sample = true;
        assert!(element_size(id, &config, &live).is_some());
    }

    #[test]
    fn hidden_ping_is_still_editable_and_invalid_latency_is_unavailable() {
        let font = BitmapFont::from_atlas(&[]);
        let items = ItemIcons::default();
        let inventory = Inventory::default();
        let lang = Translations::default();
        let mut config = ModConfig::default();
        let id = mako_mods::PING;
        assert!(config.set_value(id, "hide_unavailable", mako_mods::SettingValue::Bool(true)));
        let mut live = frame(&font, &items, &inventory, &lang, false);
        live.ping = Some(-1);
        assert_eq!(element_size(id, &config, &live), None);
        let sample = HudFrame {
            sample: true,
            ..live
        };
        assert!(element_size(id, &config, &sample).is_some());
        live.ping = Some(0);
        assert!(element_size(id, &config, &live).is_some());
        assert_eq!(latency_color(Some(99)), 0x80ef9d);
        assert_eq!(latency_color(Some(100)), 0xffd36a);
        assert_eq!(latency_color(Some(200)), 0xff8585);
        assert_eq!(latency_color(None), DIM);
    }

    #[test]
    fn compass_formats_use_north_at_zero_degrees() {
        for (yaw, point, degrees) in [
            (0.0, "S", 180),
            (45.0, "SW", 225),
            (-90.0, "E", 90),
            (180.0, "N", 0),
            (540.0, "N", 0),
            (179.8, "N", 0),
            (-45.0, "SE", 135),
        ] {
            assert_eq!(compass_point(yaw), point);
            assert_eq!(compass_degrees(yaw), degrees);
        }
    }

    #[test]
    fn placement_round_trips_through_the_screen() {
        let screen = (427.0, 240.0);
        let placement = Placement {
            x: 0.25,
            y: 0.75,
            scale: 1.5,
        };
        let rect = element_rect(placement, (40.0, 20.0), screen);
        assert_eq!((rect.w, rect.h), (60.0, 30.0));
        let back = placement_at((rect.x, rect.y), rect, screen, 1.5);
        assert!((back.x - 0.25).abs() < 0.01 && (back.y - 0.75).abs() < 0.01);
        let corner = element_rect(
            Placement {
                x: 1.0,
                y: 1.0,
                scale: 1.0,
            },
            (40.0, 20.0),
            screen,
        );
        assert_eq!(corner.x + corner.w, screen.0 - MARGIN);
        assert_eq!(corner.y + corner.h, screen.1 - MARGIN);
    }

    #[test]
    fn durations_read_like_vanilla() {
        assert_eq!(duration_text(0), "0:00");
        assert_eq!(duration_text(1800), "1:30");
        assert_eq!(duration_text(20 * 600), "10:00");
        assert_eq!(duration_text(DURATION_MAX), "**:**");
        assert_eq!(facing(0.0), "South (+Z)");
        assert_eq!(facing(-90.0), "East (+X)");
        assert_eq!(facing(180.0), "North (-Z)");
        assert_eq!(facing(90.0), "West (-X)");
        assert_eq!(facing(44.9), "South (+Z)");
        assert_eq!(facing(45.0), "West (-X)");
        assert_eq!(facing(-45.0), "South (+Z)");
        assert_eq!(facing(-45.1), "East (+X)");
    }
}
