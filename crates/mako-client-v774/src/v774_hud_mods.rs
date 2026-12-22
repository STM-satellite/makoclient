//! Mako's HUD mods (keystrokes, CPS, FPS, coordinates and the other text
//! widgets) in the 1.21.11 client.
//!
//! The widgets, their settings and their saved positions are the ones the
//! 1.8.9 client uses (`hud_mods`, `mods.json`), so a layout made in one version
//! shows the same in the other. 1.21.11 draws its own boss bars and sidebar, so
//! the server HUD draws those two at their saved places (`v774_server_hud`). The
//! armour, item counter, inventory and block info widgets read the 1.21.11
//! inventory slots, the jar's item registry (`max_damage`) and the stack's
//! `damage` and `max_damage` components.

use std::time::Instant;

use mako_assets::{GuiAtlas, Image, ItemModels};
use mako_physics_v774::InteractionPacket;
use mako_protocol::play::ClientPacket;
use mako_protocol::v774::play::serverbound::PluginMessage;
use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_render::Ui;
use mako_world::Inventory;
use mako_world_v774::{InventoryState, ItemRegistry, RegistryLookups};

use crate::chat::Translations;
use crate::font::BitmapFont;
use crate::hud_mods::{
    self, HudFrame, Keys, ModernItems, ModernStack, PotionLine, SprintState, modern_counter_item,
};
use crate::items::ItemIcons;
use crate::mods::Mods;
use crate::titles::ActionLine;
use crate::v774_hud::{IconResolver, SlotIcon, effect_icon, effect_src};
use crate::v774_player::ActiveEffect;
use crate::widgets::Rect;

/// The widgets that work from 1.21.11 data.
pub const SUPPORTED: [&str; 29] = [
    mako_mods::KEYSTROKES,
    mako_mods::CPS,
    mako_mods::FPS,
    mako_mods::PING,
    mako_mods::DIRECTION,
    mako_mods::COORDINATES,
    mako_mods::COMPASS,
    mako_mods::TOGGLE_SPRINT,
    mako_mods::TOGGLE_SNEAK,
    mako_mods::PLAYTIME,
    mako_mods::CLOCK,
    mako_mods::SERVER_ADDRESS,
    mako_mods::MEMORY,
    mako_mods::SPEEDOMETER,
    mako_mods::POTION_STATUS,
    mako_mods::ARMOR_STATUS,
    mako_mods::ITEM_COUNTER,
    mako_mods::INVENTORY_HUD,
    mako_mods::BLOCK_INFO,
    mako_mods::PAPER_DOLL,
    mako_mods::DAY_COUNTER,
    mako_mods::STOPWATCH,
    mako_mods::COMBO,
    mako_mods::COOLDOWNS,
    mako_mods::PACK_DISPLAY,
    mako_mods::SATURATION,
    mako_mods::ACTION_BAR,
    mako_mods::BOSS_BAR,
    mako_mods::SCOREBOARD,
];

/// The effects the potion widget can name, in 1.8.9 id order (Minecraft
/// Wiki, Status effect: Java Edition IDs). Newer ones are in `MODERN_EFFECTS`.
const LEGACY_EFFECTS: [&str; 23] = [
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
];
/// The effects added after 1.8.9 that the widget names from the language file (`effect.minecraft.*`),
/// with an English name for a missing key.
const MODERN_EFFECTS: [(&str, &str, &str); 16] = [
    ("levitation", "effect.minecraft.levitation", "Levitation"),
    ("glowing", "effect.minecraft.glowing", "Glowing"),
    ("luck", "effect.minecraft.luck", "Luck"),
    ("unluck", "effect.minecraft.unluck", "Bad Luck"),
    (
        "slow_falling",
        "effect.minecraft.slow_falling",
        "Slow Falling",
    ),
    (
        "conduit_power",
        "effect.minecraft.conduit_power",
        "Conduit Power",
    ),
    (
        "dolphins_grace",
        "effect.minecraft.dolphins_grace",
        "Dolphin's Grace",
    ),
    ("bad_omen", "effect.minecraft.bad_omen", "Bad Omen"),
    (
        "hero_of_the_village",
        "effect.minecraft.hero_of_the_village",
        "Hero of the Village",
    ),
    ("darkness", "effect.minecraft.darkness", "Darkness"),
    ("trial_omen", "effect.minecraft.trial_omen", "Trial Omen"),
    ("raid_omen", "effect.minecraft.raid_omen", "Raid Omen"),
    (
        "wind_charged",
        "effect.minecraft.wind_charged",
        "Wind Charged",
    ),
    ("weaving", "effect.minecraft.weaving", "Weaving"),
    ("oozing", "effect.minecraft.oozing", "Oozing"),
    ("infested", "effect.minecraft.infested", "Infested"),
];
const ENDLESS_TICKS: i32 = 32767;

/// The potion widget's lines from the player's effects, with the 1.21.11
/// effect icons.
pub fn potion_lines<'a>(
    effects: impl Iterator<Item = (&'a str, ActiveEffect)>,
    out: &mut Vec<PotionLine>,
) {
    out.clear();
    for (name, effect) in effects {
        let short = name.strip_prefix("minecraft:").unwrap_or(name);
        let sprite = effect_icon(short).map(|(icon, _)| effect_src(icon));
        let (id, modern) = match LEGACY_EFFECTS.iter().position(|known| *known == short) {
            Some(index) => (index as u8 + 1, None),
            None => match MODERN_EFFECTS.iter().find(|(known, _, _)| *known == short) {
                Some((_, key, english)) => (0, Some((*key, *english))),
                None => continue,
            },
        };
        out.push(PotionLine {
            id,
            name: modern,
            amplifier: effect.amplifier.clamp(0, i32::from(i8::MAX)) as i8,
            ticks: if effect.duration < 0 {
                ENDLESS_TICKS
            } else {
                effect.duration.min(ENDLESS_TICKS)
            },
            sprite,
        });
    }
}

const MODERN_REGISTER: &str = "minecraft:register";

pub fn supported(id: &str) -> bool {
    SUPPORTED.contains(&id)
}

/// What the game knows this frame, in the widgets' terms.
/// The paper doll turns this far (as mouse pixels) towards its side.
const DOLL_TURN: f32 = 30.0;

/// Where the paper doll's model stands this frame (from the last drawn layout).
#[derive(Debug, Clone, Copy)]
pub struct DollView {
    /// The feet, in logical GUI pixels.
    pub at: (f32, f32),
    /// The mouse offset that turns the model.
    pub look: (f32, f32),
    /// Pixels per model block.
    pub scale: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct ModInput<'a> {
    pub fps: u32,
    pub ping: Option<i32>,
    pub server: Option<&'a str>,
    pub keys: Keys,
    pub position: Option<(f64, f64, f64)>,
    pub yaw: f32,
    pub sprint: SprintState,
    pub sneak_toggled: bool,
    /// The player is flying (the paper doll's "when active" setting).
    pub flying: bool,
    /// Blocks per second: horizontal, vertical.
    pub speed: Option<(f32, f32)>,
    pub saturation: Option<f32>,
    /// The day of the world's clock.
    pub day: Option<u64>,
    /// The server's resource pack is on.
    pub server_pack: bool,
    pub action_bar: Option<ActionLine<'a>>,
}

pub struct ModHud {
    pub mods: Mods,
    /// The last drawn frame's values and server name, for the HUD editor's input handling.
    seen: Option<(ModInput<'static>, Option<String>)>,
    font: BitmapFont,
    items: ItemIcons,
    inventory: Inventory,
    lang: Translations,
    layout: Vec<(&'static str, Rect, f32)>,
    started: Instant,
    attack_held: bool,
    use_held: bool,
    potions: Vec<PotionLine>,
    modern: ModernItems,
    doll: bool,
    packs: Vec<String>,
}

fn empty_items() -> ItemIcons {
    let atlas = GuiAtlas {
        image: Image {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        },
        icons: Default::default(),
        grass: 0,
        foliage: 0,
    };
    ItemIcons::new(ItemModels::default(), &atlas)
}

impl ModHud {
    pub fn new(mods: Mods, now: Instant) -> Self {
        Self {
            mods,
            seen: None,
            // Unloaded: text falls back to the UI font the 1.21.11 HUD uses.
            font: BitmapFont::from_atlas(&[]),
            items: empty_items(),
            inventory: Inventory::default(),
            lang: Translations::default(),
            layout: Vec::with_capacity(SUPPORTED.len()),
            doll: false,
            started: now,
            attack_held: false,
            use_held: false,
            potions: Vec::new(),
            modern: ModernItems::default(),
            packs: Vec::new(),
        }
    }

    /// The enabled local resource packs, lowest priority first (the options' order).
    pub fn set_packs<'a>(&mut self, entries: impl DoubleEndedIterator<Item = &'a str>) {
        self.packs.clear();
        self.packs.extend(
            entries
                .rev()
                .filter_map(crate::v774_packs::entry_name)
                .map(str::to_string),
        );
    }

    /// What the combo and cooldown widgets learn from a packet about to be sent. `held` names
    /// the item in the hand that a Use Item packet uses, `is_player` tells whether the
    /// attacked entity is a player.
    pub fn sent<'a>(
        &mut self,
        packet: &InteractionPacket,
        held: impl FnOnce(i32) -> Option<&'a str>,
        is_player: impl FnOnce(i32) -> bool,
        now: Instant,
    ) {
        match packet {
            InteractionPacket::Attack(attack) if is_player(attack.target) => {
                self.mods.combo.attack(attack.target, now);
            }
            InteractionPacket::UseItem(used) => {
                if let Some(item) = held(used.hand).and_then(cooldown_item) {
                    self.mods.cooldowns.use_item(item, now);
                }
            }
            _ => {}
        }
    }

    /// The server says an entity was hurt: a hit of ours counts, one of the player's own
    /// ends the combo.
    pub fn hurt(&mut self, entity: i32, own: i32, now: Instant) {
        self.mods.combo.hurt(entity, Some(own), now);
    }

    pub fn respawned(&mut self) {
        self.mods.cooldowns.reset();
    }

    /// The stopwatch key (start, stop, reset). Whether `code` was its key.
    pub fn stopwatch_key(
        &mut self,
        code: Option<i32>,
        held: impl Fn(i32) -> bool,
        now: Instant,
    ) -> bool {
        let hit = self.mods.active(mako_mods::STOPWATCH)
            && code.is_some_and(|code| {
                self.mods
                    .config
                    .key(mako_mods::STOPWATCH, "key")
                    .pressed(code, held)
            });
        if hit {
            self.mods.stopwatch.press(now);
        }
        hit
    }

    pub fn attack(&mut self, pressed: bool, now: Instant) {
        if pressed && !self.attack_held {
            self.mods.left_clicks.click(now);
        }
        self.attack_held = pressed;
    }

    pub fn use_item(&mut self, pressed: bool, now: Instant) {
        if pressed && !self.use_held {
            self.mods.right_clicks.click(now);
        }
        self.use_held = pressed;
    }

    /// The names of the tools the block info line can ask for, from the game's language.
    pub fn name_tools<'a>(&mut self, name: impl Fn(&str) -> Option<&'a str>) {
        for item in TOOL_ITEMS.iter().flatten() {
            let key = format!("item.{}", item.replacen(':', ".", 1));
            if let Some(name) = name(&key) {
                self.lang.extend(&format!("{key}={name}"));
            }
        }
    }

    /// Focus lost or a screen opened: keys stop showing as held.
    pub fn release(&mut self) {
        self.attack_held = false;
        self.use_held = false;
    }

    pub fn held(&self) -> (bool, bool) {
        (self.attack_held, self.use_held)
    }

    /// A plugin message from the server. Mako's control channel
    /// (`mako:control`) can turn mods off on this server; the answers to send
    /// back come out. 1.13+ names Bukkit's `REGISTER` `minecraft:register`.
    pub fn plugin_message(&mut self, channel: &str, data: &[u8]) -> Vec<PluginMessage> {
        let channel = if channel == MODERN_REGISTER {
            mako_mods::control::REGISTER
        } else {
            channel
        };
        if channel != mako_mods::control::REGISTER && channel != mako_mods::control::CHANNEL {
            return Vec::new();
        }
        self.mods
            .receive(channel, data)
            .into_iter()
            .filter_map(|packet| match packet {
                ClientPacket::PluginMessage(message) => Some(PluginMessage {
                    channel: if message.channel == mako_mods::control::REGISTER {
                        MODERN_REGISTER.to_string()
                    } else {
                        message.channel
                    },
                    data: message.data,
                }),
                _ => None,
            })
            .collect()
    }

    /// A new server behind a proxy, or the connection closed: its rules end.
    pub fn leave_server(&mut self) {
        self.mods.leave_server();
        self.release();
    }

    /// Refreshes the potion widget's lines when it is on.
    pub fn update_potions<'a>(&mut self, effects: impl Iterator<Item = (&'a str, ActiveEffect)>) {
        if self.mods.active(mako_mods::POTION_STATUS) {
            potion_lines(effects, &mut self.potions);
        } else {
            self.potions.clear();
        }
    }

    /// Refreshes what the item widgets show from the player's inventory, when one of them is
    /// on. `icons` are the menu icons of this frame, `target` the block under the crosshair
    /// (its registry name and translated name).
    #[allow(clippy::too_many_arguments)]
    pub fn update_items(
        &mut self,
        inventory: &InventoryState,
        selected: i16,
        lookups: &RegistryLookups,
        registry: &ItemRegistry,
        icons: &[SlotIcon],
        resolve: IconResolver,
        target: Option<(&str, &str)>,
        preview: bool,
    ) {
        let counted = modern_counter_item(&self.mods.config);
        if preview {
            let sample = self
                .modern
                .sample
                .get_or_insert_with(|| Box::new(sample_items(&mut *resolve)));
            sample.counter.icon = resolve.icon(counted);
        }
        let wanted = [
            mako_mods::ARMOR_STATUS,
            mako_mods::ITEM_COUNTER,
            mako_mods::INVENTORY_HUD,
            mako_mods::BLOCK_INFO,
        ]
        .into_iter()
        .any(|id| self.mods.active(id))
            || self.mods.active(mako_mods::COOLDOWNS);
        if !wanted {
            return;
        }
        fill_items(
            &mut self.modern,
            inventory,
            selected,
            lookups,
            registry,
            icons,
            counted,
            resolve,
            target,
        );
    }

    pub fn wants_ping(&self) -> bool {
        self.mods.active(mako_mods::PING)
    }

    /// Where the paper doll's model stands this frame (from the last drawn layout): the feet in
    /// logical GUI pixels, the mouse offset that turns it, and its pixels per block. `None` when
    /// the doll is off or hidden.
    pub fn doll_view(&self, pitch_degrees: f32) -> Option<DollView> {
        if !self.mods.active(mako_mods::PAPER_DOLL) || !self.doll {
            return None;
        }
        let (_, rect, scale) = self
            .layout
            .iter()
            .find(|(id, ..)| *id == mako_mods::PAPER_DOLL)?;
        let (x, y) = hud_mods::DOLL_FEET;
        let left = self.mods.config.choice(mako_mods::PAPER_DOLL, "side") == 1;
        let pitch = pitch_degrees.clamp(-75.0, 75.0).to_radians();
        let side = rect.w - hud_mods::DOLL_SIZE.0 * scale;
        Some(DollView {
            at: (
                rect.x + side / 2.0 + x * scale,
                rect.y + side / 2.0 + y * scale,
            ),
            look: (
                if left { DOLL_TURN } else { -DOLL_TURN },
                (-pitch.tan() * 40.0).round(),
            ),
            scale: mako_render::player_model::INVENTORY_MODEL_SCALE * scale,
        })
    }

    /// Keeps what the menu's input handling needs from the frame being drawn.
    pub fn remember(&mut self, input: &ModInput<'_>) {
        let server = input.server.map(str::to_string);
        let kept = ModInput {
            server: None,
            action_bar: None,
            ..*input
        };
        self.seen = Some((kept, server));
    }

    /// `server` is where the boss bars and the sidebar are drawn; `sample` fills the widgets
    /// with sample values, as the menu's preview does.
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        input: &ModInput<'_>,
        server: &[(&'static str, Rect, f32)],
        sample: bool,
        now: Instant,
    ) {
        let doll = self.mods.active(mako_mods::PAPER_DOLL)
            && (self.mods.config.choice(mako_mods::PAPER_DOLL, "show") == 0
                || input.sprint != SprintState::Idle
                || input.flying);
        self.doll = doll;
        let mut layout = std::mem::take(&mut self.layout);
        self.with_frame(input, now, |mods, frame| {
            let frame = HudFrame { sample, ..*frame };
            hud_mods::draw_all_around(
                ui,
                &mods.config,
                |id| supported(id) && mods.active(id),
                &frame,
                server,
                &mut layout,
            );
        });
        self.layout = layout;
    }

    /// Runs `f` with the mods and the frame of the last `remember`; nothing before the first.
    pub fn with_seen<R>(
        &mut self,
        now: Instant,
        f: impl FnOnce(&mut Mods, &HudFrame<'_>) -> R,
    ) -> Option<R> {
        let (input, server) = self.seen.take()?;
        let result = self.with_frame(
            &ModInput {
                server: server.as_deref(),
                ..input
            },
            now,
            f,
        );
        self.seen = Some((input, server));
        Some(result)
    }

    pub fn with_frame<R>(
        &mut self,
        input: &ModInput<'_>,
        now: Instant,
        f: impl FnOnce(&mut Mods, &HudFrame<'_>) -> R,
    ) -> R {
        let doll = self.doll;
        let memory = if self.mods.active(mako_mods::MEMORY) {
            self.mods.memory.bytes(now)
        } else {
            None
        };
        let cps = (
            self.mods.left_clicks.rate(now),
            self.mods.right_clicks.rate(now),
        );
        let combo = self.mods.combo.value(now);
        let ender_pearl = self
            .mods
            .cooldown_seconds(mako_mods::Cooldown::EnderPearl, now);
        let golden_apple = self
            .mods
            .cooldown_seconds(mako_mods::Cooldown::GoldenApple, now);
        let frame = HudFrame {
            font: &self.font,
            items: &self.items,
            inventory: &self.inventory,
            lang: &self.lang,
            server_ui: None,
            fps: input.fps,
            ping: input.ping,
            item_count: None,
            playtime: now.saturating_duration_since(self.started).as_secs(),
            day: input.day,
            stopwatch: self.mods.stopwatch.elapsed(now),
            combo,
            ender_pearl,
            golden_apple,
            server: input.server,
            server_icon: None,
            memory,
            cps,
            keys: input.keys,
            position: input.position,
            yaw: input.yaw,
            sprint: input.sprint,
            sneak_toggled: input.sneak_toggled,
            potions: &self.potions,
            block: None,
            packs: &self.packs,
            server_pack: input.server_pack.then_some("Server pack"),
            speed: input.speed,
            saturation: input.saturation,
            action_bar: input.action_bar,
            doll,
            modern: Some(&self.modern),
            sample: false,
        };
        f(&mut self.mods, &frame)
    }
}

/// The cooldown widget's item for a 1.21.11 item name, as the 1.8.9 id `Cooldowns` takes.
fn cooldown_item(name: &str) -> Option<u16> {
    match name {
        "minecraft:ender_pearl" => Some(mako_mods::ENDER_PEARL),
        "minecraft:golden_apple" | "minecraft:enchanted_golden_apple" => {
            Some(mako_mods::GOLDEN_APPLE)
        }
        _ => None,
    }
}

/// First menu slot of the armour pieces (head, chest, legs, feet), of the main inventory and
/// of the hotbar in the player menu, and the slot after the hotbar (the off hand).
const MENU_ARMOUR: usize = 5;
const MENU_MAIN: usize = 9;
const MENU_HOTBAR: usize = 36;
const MENU_OFFHAND: usize = 45;

/// The stack's damage and its max damage (the `max_damage` component of the stack, else the
/// item's own from the registry).
pub fn durability(slot: &Slot, registry: &ItemRegistry) -> (i32, i32) {
    let mut max = u16::try_from(slot.item_id)
        .ok()
        .and_then(|id| registry.item(id))
        .map_or(0, |entry| entry.max_damage);
    let mut damage = 0;
    for component in &slot.added {
        match component {
            DataComponent::MaxDamage(value) => max = *value,
            DataComponent::Damage(value) => damage = *value,
            _ => {}
        }
    }
    (damage, max)
}

/// A slot as a widget stack: the menu icon plus the stack's damage and its max damage (the
/// `max_damage` component of the stack, else the item's own from the registry).
pub fn modern_stack(slot: &Slot, icon: SlotIcon, registry: &ItemRegistry) -> ModernStack {
    if slot.is_empty() || icon.is_empty() {
        return ModernStack::EMPTY;
    }
    let (damage, max) = durability(slot, registry);
    ModernStack {
        icon: icon.slot,
        rgb: icon.rgb,
        count: icon.count,
        damage: damage.clamp(0, max.max(0)),
        max_damage: max.max(0),
    }
}

/// What the menu's previews show: the 1.8.9 samples as 1.21.11 items.
fn sample_items(resolve: IconResolver) -> ModernItems {
    let mut stack = |name: &str, count: i32, damage: i32, max_damage: i32| ModernStack {
        icon: resolve.icon(name),
        rgb: 0x808080,
        count,
        damage,
        max_damage,
    };
    let mut items = ModernItems {
        armor: [
            stack("minecraft:diamond_helmet", 1, 40, 363),
            stack("minecraft:diamond_chestplate", 1, 12, 528),
            stack("minecraft:diamond_leggings", 1, 130, 495),
            stack("minecraft:diamond_boots", 1, 0, 429),
        ],
        held: stack("minecraft:diamond_sword", 1, 300, 1561),
        pearl: stack("minecraft:ender_pearl", 1, 0, 0),
        apple: stack("minecraft:golden_apple", 1, 0, 0),
        counter: stack("minecraft:arrow", 1, 0, 0),
        counted: 16,
        block_name: "Stone".into(),
        tool_item: "Wooden Pickaxe".into(),
        tool_required: true,
        tool_works: true,
        ..ModernItems::default()
    };
    for slot in [2, 3] {
        items.main[slot] = stack("minecraft:potion", 1, 0, 0);
    }
    items.main[11] = stack("minecraft:golden_apple", 8, 0, 0);
    items.main[17] = stack("minecraft:ender_pearl", 16, 0, 0);
    items.block.present = true;
    items.block.stack = stack("minecraft:stone", 1, 0, 0);
    potion_lines(
        [("minecraft:speed", 1, 1800), ("minecraft:strength", 0, 900)]
            .into_iter()
            .map(|(name, amplifier, duration)| {
                let effect = ActiveEffect {
                    amplifier,
                    duration,
                    ambient: false,
                    show_icon: true,
                    show_particles: true,
                };
                (name, effect)
            }),
        &mut items.potions,
    );
    items
}

/// Copies the widgets' view of the inventory into `out` without allocating.
#[allow(clippy::too_many_arguments)]
pub fn fill_items(
    out: &mut ModernItems,
    inventory: &InventoryState,
    selected: i16,
    lookups: &RegistryLookups,
    registry: &ItemRegistry,
    icons: &[SlotIcon],
    counted: &str,
    resolve: IconResolver,
    target: Option<(&str, &str)>,
) {
    let slots = &inventory.player_slots;
    let stack_at = |menu: usize| match (slots.get(menu), icons.get(menu)) {
        (Some(slot), Some(icon)) => modern_stack(slot, *icon, registry),
        _ => ModernStack::EMPTY,
    };
    for (i, stack) in out.armor.iter_mut().enumerate() {
        *stack = stack_at(MENU_ARMOUR + i);
    }
    for (i, stack) in out.main.iter_mut().enumerate() {
        *stack = stack_at(MENU_MAIN + i);
    }
    let held_menu = MENU_HOTBAR + selected.clamp(0, 8) as usize;
    out.held = stack_at(held_menu);
    let mut total = 0;
    for menu in (MENU_MAIN..=MENU_OFFHAND).chain(std::iter::once(MENU_ARMOUR)) {
        if let Some(slot) = slots.get(menu).filter(|slot| !slot.is_empty())
            && lookups.item_name(slot.item_id) == Some(counted)
        {
            total += slot.count;
        }
    }
    out.counted = total;
    let mut plain = |name: &str| ModernStack {
        icon: resolve.icon(name),
        rgb: 0x808080,
        count: 1,
        damage: 0,
        max_damage: 0,
    };
    out.pearl = plain("minecraft:ender_pearl");
    out.apple = plain("minecraft:golden_apple");
    let slot = resolve.icon(counted);
    out.counter = ModernStack {
        icon: slot,
        rgb: 0x808080,
        count: 1,
        damage: 0,
        max_damage: 0,
    };
    match target {
        Some((name, text)) => {
            out.block.present = true;
            out.block.stack = ModernStack {
                icon: resolve.icon(name),
                rgb: 0x808080,
                count: 1,
                damage: 0,
                max_damage: 0,
            };
            if out.block_name != text {
                out.block_name.clear();
                out.block_name.push_str(text);
            }
        }
        None => out.block.present = false,
    }
    let held_id = inventory
        .player_slots
        .get(held_menu)
        .map(|slot| slot.item_id);
    let held_name = held_id.and_then(|id| lookups.item_name(id));
    set_tool(out, lookups, target.map(|(name, _)| name), held_name);
}

const TIER_NAMES: [&str; 7] = [
    "wooden",
    "golden",
    "stone",
    "copper",
    "iron",
    "diamond",
    "netherite",
];
/// The tier a tool of each name counts as: wood and gold 0, stone and copper 1, iron 2, diamond
/// and netherite 3.
const TIER_LEVEL: [u8; 7] = [0, 0, 1, 1, 2, 3, 3];
const TOOL_CLASSES: [&str; 4] = ["pickaxe", "axe", "shovel", "hoe"];
const MINEABLE: [&str; 4] = [
    "minecraft:mineable/pickaxe",
    "minecraft:mineable/axe",
    "minecraft:mineable/shovel",
    "minecraft:mineable/hoe",
];
/// The cheapest tool of each tier (wooden, stone, iron, diamond) and class: its item name.
const TOOL_ITEMS: [[&str; 4]; 4] = [
    [
        "minecraft:wooden_pickaxe",
        "minecraft:wooden_axe",
        "minecraft:wooden_shovel",
        "minecraft:wooden_hoe",
    ],
    [
        "minecraft:stone_pickaxe",
        "minecraft:stone_axe",
        "minecraft:stone_shovel",
        "minecraft:stone_hoe",
    ],
    [
        "minecraft:iron_pickaxe",
        "minecraft:iron_axe",
        "minecraft:iron_shovel",
        "minecraft:iron_hoe",
    ],
    [
        "minecraft:diamond_pickaxe",
        "minecraft:diamond_axe",
        "minecraft:diamond_shovel",
        "minecraft:diamond_hoe",
    ],
];

/// Which tool the block wants (from the server's block tags: `mineable/<class>` and
/// `needs_stone_tool`, `needs_iron_tool`, `needs_diamond_tool`) and whether the held item is
/// one that works.
fn set_tool(
    out: &mut ModernItems,
    lookups: &RegistryLookups,
    block: Option<&str>,
    held: Option<&str>,
) {
    out.tool_required = false;
    out.tool_works = false;
    let class_of = |block_id: i32| {
        MINEABLE
            .iter()
            .position(|tag| lookups.block_in_tag(tag, block_id))
    };
    let Some(id) = block.and_then(|name| lookups.block_id(name)) else {
        out.tool_item.clear();
        return;
    };
    let id = id as i32;
    let Some(class) = class_of(id) else {
        out.tool_item.clear();
        return;
    };
    let needed = if lookups.block_in_tag("minecraft:needs_diamond_tool", id) {
        3
    } else if lookups.block_in_tag("minecraft:needs_iron_tool", id) {
        2
    } else if lookups.block_in_tag("minecraft:needs_stone_tool", id) {
        1
    } else {
        0
    };
    out.tool_required = needed > 0 || class == 0;
    let best = TOOL_ITEMS[needed as usize][class];
    if out.tool_item != best {
        out.tool_item.clear();
        out.tool_item.push_str(best);
        out.tool_key.clear();
        out.tool_key.push_str("item.");
        out.tool_key.push_str(&best.replacen(':', ".", 1));
    }
    if let Some(held) = held.and_then(|name| name.strip_prefix("minecraft:"))
        && let Some((tier, tool)) = held.split_once('_')
        && tool == TOOL_CLASSES[class]
        && let Some(index) = TIER_NAMES.iter().position(|name| *name == tier)
    {
        out.tool_works = TIER_LEVEL[index] >= needed;
    }
}

/// The sprint line of the Toggle Sprint widget.
pub fn sprint_state(toggled: bool, sprinting: bool, sneaking: bool) -> SprintState {
    if toggled {
        SprintState::Toggled
    } else if sprinting {
        SprintState::Sprinting
    } else if sneaking {
        SprintState::Sneaking
    } else {
        SprintState::Idle
    }
}

/// Whether the Zoom mod's key (or mouse button) `code` was pressed or released, with `held`
/// telling which other codes are down for key combinations. Same rule as the 1.8.9 client.
pub fn zoom_key_hit(
    mods: &Mods,
    code: Option<i32>,
    pressed: bool,
    held: impl Fn(i32) -> bool,
) -> bool {
    let bind = mods.config.key(mako_mods::ZOOM, "key");
    match code {
        Some(code) if pressed => bind.pressed(code, held),
        Some(code) => !bind.is_empty() && code == bind.trigger(),
        None => false,
    }
}

/// Zoom with the "Hide hand" setting on hides the first-person hand while the key is held.
pub fn zoom_hides_hand(mods: &Mods) -> bool {
    mods.zoom.is_held() && mods.config.flag(mako_mods::ZOOM, "hide_hand")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAYER_MENU_SLOTS_TEST: usize = 46;

    #[test]
    fn every_hud_widget_of_1_8_9_is_on_1_21_11() {
        for id in hud_mods::hud_ids() {
            assert!(supported(id), "{id}");
        }
    }

    const REPORT: &[u8] = br#"{
        "minecraft:diamond_pickaxe": {"components": {"minecraft:max_damage": 1561}},
        "minecraft:iron_chestplate": {"components": {"minecraft:max_damage": 240}},
        "minecraft:arrow": {"components": {"minecraft:max_stack_size": 64}}
    }"#;

    fn slot(item_id: i32, count: i32, added: Vec<DataComponent>) -> Slot {
        Slot {
            count,
            item_id,
            added,
            removed: Vec::new(),
        }
    }

    fn icon(count: i32) -> SlotIcon {
        SlotIcon {
            rgb: 0x123456,
            count,
            slot: Some(3),
            glint: false,
            bar: None,
            cooldown: 0,
        }
    }

    #[test]
    fn a_stack_takes_its_max_damage_from_the_item_or_its_own_component() {
        let registry = ItemRegistry::from_items_report(REPORT).unwrap();
        let worn = slot(1, 1, vec![DataComponent::Damage(400)]);
        let stack = modern_stack(&worn, icon(1), &registry);
        assert_eq!((stack.damage, stack.max_damage), (400, 1561));
        let custom = slot(
            1,
            1,
            vec![DataComponent::MaxDamage(100), DataComponent::Damage(500)],
        );
        let stack = modern_stack(&custom, icon(1), &registry);
        assert_eq!((stack.damage, stack.max_damage), (100, 100));
        let plain = modern_stack(&slot(0, 5, vec![]), icon(5), &registry);
        assert_eq!(
            (plain.count, plain.max_damage, plain.durable()),
            (5, 0, false)
        );
        assert!(modern_stack(&Slot::empty(), SlotIcon::EMPTY, &registry).is_empty());
    }

    #[test]
    fn the_widgets_read_armour_inventory_counter_and_the_block() {
        let registry = ItemRegistry::from_items_report(REPORT).unwrap();
        let mut lookups = RegistryLookups::empty();
        lookups.set_names(
            "minecraft:item",
            &[
                "minecraft:arrow".into(),
                "minecraft:diamond_pickaxe".into(),
                "minecraft:iron_chestplate".into(),
            ],
        );
        let mut inventory = InventoryState::default();
        inventory
            .player_slots
            .resize(PLAYER_MENU_SLOTS_TEST, Slot::empty());
        let mut icons = vec![SlotIcon::EMPTY; PLAYER_MENU_SLOTS_TEST];
        inventory.player_slots[6] = slot(2, 1, vec![DataComponent::Damage(40)]);
        icons[6] = icon(1);
        inventory.player_slots[10] = slot(0, 20, vec![]);
        icons[10] = icon(20);
        inventory.player_slots[38] = slot(1, 1, vec![]);
        icons[38] = icon(1);
        let mut out = ModernItems::default();
        fill_items(
            &mut out,
            &inventory,
            2,
            &lookups,
            &registry,
            &icons,
            "minecraft:arrow",
            &mut |name: &str| (name == "minecraft:arrow").then_some(9),
            Some(("minecraft:stone", "Stone")),
        );
        assert_eq!(out.armor[1].max_damage, 240);
        assert_eq!(out.armor[1].damage, 40);
        assert!(out.armor[0].is_empty());
        assert_eq!(out.main[1].count, 20);
        assert_eq!(out.held.max_damage, 1561);
        assert_eq!(out.counter.icon, Some(9));
        assert_eq!(out.counted, 20);
        assert!(out.block.present);
        assert_eq!(out.block_name, "Stone");
        fill_items(
            &mut out,
            &inventory,
            2,
            &lookups,
            &registry,
            &icons,
            "minecraft:arrow",
            &mut |_: &str| None,
            None,
        );
        assert!(!out.block.present);
    }

    #[test]
    fn every_supported_widget_is_a_movable_hud_mod() {
        let ids: Vec<&str> = hud_mods::hud_ids().collect();
        for id in SUPPORTED {
            assert!(ids.contains(&id), "{id}");
        }
    }

    #[test]
    fn attacks_and_used_items_feed_the_combo_and_cooldown_widgets() {
        use mako_protocol::v774::entities::serverbound::{Interact, InteractKind, UseItem};
        let now = Instant::now();
        let mut hud = ModHud::new(Mods::paused(), now);
        let attack = |target| {
            InteractionPacket::Attack(Interact {
                target,
                kind: InteractKind::Attack,
                sneaking: false,
            })
        };
        hud.sent(&attack(7), |_| None, |id| id == 7, now);
        hud.hurt(7, 1, now);
        hud.sent(&attack(8), |_| None, |id| id == 7, now);
        hud.hurt(8, 1, now);
        assert_eq!(hud.mods.combo.value(now), 1, "only players count");
        hud.hurt(1, 1, now);
        assert_eq!(hud.mods.combo.value(now), 0, "a hit of our own ends it");

        let used = InteractionPacket::UseItem(UseItem {
            hand: 0,
            sequence: 1,
            yaw: 0.0,
            pitch: 0.0,
        });
        hud.sent(&used, |_| Some("minecraft:ender_pearl"), |_| false, now);
        hud.sent(&used, |_| Some("minecraft:stick"), |_| false, now);
        let pearl = mako_mods::Cooldown::EnderPearl;
        assert!(hud.mods.cooldown_seconds(pearl, now).is_some());
        hud.respawned();
        assert!(hud.mods.cooldown_seconds(pearl, now).is_none());
    }

    #[test]
    fn the_stopwatch_key_works_only_when_the_mod_is_on() {
        let now = Instant::now();
        let mut hud = ModHud::new(Mods::paused(), now);
        let code = mako_mods::keys::KEY_C;
        hud.mods.config.set_value(
            mako_mods::STOPWATCH,
            "key",
            mako_mods::SettingValue::Key(mako_mods::KeyBind::single(code)),
        );
        assert!(!hud.stopwatch_key(Some(code), |_| true, now));
        hud.mods.toggle(mako_mods::STOPWATCH);
        assert!(hud.stopwatch_key(Some(code), |_| true, now));
        assert!(hud.mods.stopwatch.is_running());
        assert!(!hud.stopwatch_key(None, |_| true, now));
    }

    #[test]
    fn packs_are_listed_highest_priority_first() {
        let mut hud = ModHud::new(Mods::paused(), Instant::now());
        hud.set_packs(["vanilla", "file/low.zip", "file/high.zip"].into_iter());
        assert_eq!(hud.packs, ["high.zip", "low.zip"]);
    }

    #[test]
    fn clicks_count_once_per_press() {
        let mut hud = ModHud::new(Mods::paused(), Instant::now());
        let now = Instant::now();
        hud.attack(true, now);
        hud.attack(true, now);
        hud.attack(false, now);
        hud.attack(true, now);
        hud.use_item(true, now);
        assert_eq!(hud.mods.left_clicks.rate(now), 2);
        assert_eq!(hud.mods.right_clicks.rate(now), 1);
        assert_eq!(hud.held(), (true, true));
        hud.release();
        assert_eq!(hud.held(), (false, false));
    }

    #[test]
    fn the_control_channel_works_with_modern_channel_names() {
        let mut hud = ModHud::new(Mods::paused(), Instant::now());
        assert!(hud.plugin_message("minecraft:brand", b"paper").is_empty());
        let replies = hud.plugin_message("minecraft:register", b"WECUI\0mako:control");
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[0].channel, "minecraft:register");
        assert_eq!(replies[1].channel, "mako:control");
        hud.plugin_message(
            "mako:control",
            br#"{"v":1,"type":"disable","mods":["cps"]}"#,
        );
        assert!(!hud.mods.active(mako_mods::CPS));
        assert!(hud.mods.reason(mako_mods::CPS).is_some());
        hud.leave_server();
        assert!(hud.mods.reason(mako_mods::CPS).is_none());
    }

    #[test]
    fn effects_become_widget_lines_with_their_1_21_11_icons() {
        let effect = |amplifier, duration| ActiveEffect {
            amplifier,
            duration,
            ambient: false,
            show_icon: true,
            show_particles: true,
        };
        let mut lines = Vec::new();
        potion_lines(
            [
                ("minecraft:speed", effect(1, 600)),
                ("minecraft:slow_falling", effect(0, 600)),
                ("minecraft:fire_resistance", effect(0, -1)),
            ]
            .into_iter(),
            &mut lines,
        );
        assert_eq!(lines.len(), 3);
        assert_eq!(
            (lines[0].id, lines[0].amplifier, lines[0].ticks),
            (1, 1, 600)
        );
        assert_eq!(lines[1].id, 0);
        assert_eq!(
            lines[1].name,
            Some(("effect.minecraft.slow_falling", "Slow Falling"))
        );
        assert_eq!(lines[2].id, 12);
        assert_eq!(lines[2].ticks, ENDLESS_TICKS);
        assert!(lines.iter().all(|line| line.sprite.is_some()));
    }

    #[test]
    fn block_info_names_the_tool_from_the_block_tags() {
        let mut lookups = RegistryLookups::empty();
        lookups.set_names(
            "minecraft:block",
            &["minecraft:dirt".into(), "minecraft:iron_ore".into()],
        );
        lookups.set_names(
            "minecraft:item",
            &[
                "minecraft:stone_pickaxe".into(),
                "minecraft:iron_pickaxe".into(),
                "minecraft:wooden_shovel".into(),
            ],
        );
        lookups.set_tag("minecraft:block", "minecraft:mineable/shovel", &[0]);
        lookups.set_tag("minecraft:block", "minecraft:mineable/pickaxe", &[1]);
        lookups.set_tag("minecraft:block", "minecraft:needs_stone_tool", &[1]);
        let mut out = ModernItems::default();
        set_tool(
            &mut out,
            &lookups,
            Some("minecraft:iron_ore"),
            Some("minecraft:stone_pickaxe"),
        );
        assert_eq!(out.tool_item, "minecraft:stone_pickaxe");
        assert_eq!(out.tool_key, "item.minecraft.stone_pickaxe");
        assert!(out.tool_required && out.tool_works);
        set_tool(
            &mut out,
            &lookups,
            Some("minecraft:iron_ore"),
            Some("minecraft:wooden_shovel"),
        );
        assert!(out.tool_required && !out.tool_works);
        set_tool(
            &mut out,
            &lookups,
            Some("minecraft:dirt"),
            Some("minecraft:wooden_shovel"),
        );
        assert_eq!(out.tool_item, "minecraft:wooden_shovel");
        assert!(!out.tool_required && out.tool_works);
        set_tool(&mut out, &lookups, None, None);
        assert!(out.tool_item.is_empty());
    }

    #[test]
    fn toggled_sprint_shows_before_vanilla_sprint() {
        assert_eq!(sprint_state(true, true, false), SprintState::Toggled);
        assert_eq!(sprint_state(false, true, false), SprintState::Sprinting);
        assert_eq!(sprint_state(false, false, true), SprintState::Sneaking);
        assert_eq!(sprint_state(false, false, false), SprintState::Idle);
    }

    fn zoom_mods() -> Mods {
        let mut mods = Mods::new(mako_mods::ModConfig::default(), None);
        mods.toggle(mako_mods::ZOOM);
        mods
    }

    #[test]
    fn zoom_hand_follows_the_hide_hand_setting_while_held() {
        let mut mods = zoom_mods();
        assert!(mods.active(mako_mods::ZOOM));
        mods.zoom.set_held(true);
        assert!(!zoom_hides_hand(&mods), "off by default");
        mods.config.set_value(
            mako_mods::ZOOM,
            "hide_hand",
            mako_mods::SettingValue::Bool(true),
        );
        assert!(zoom_hides_hand(&mods));
        mods.zoom.set_held(false);
        assert!(!zoom_hides_hand(&mods), "the hand comes back on release");
    }

    #[test]
    fn zoom_key_is_c_by_default_and_matches_press_and_release() {
        let mods = zoom_mods();
        let c = mako_mods::keys::KEY_C;
        assert!(zoom_key_hit(&mods, Some(c), true, |held| held == c));
        assert!(zoom_key_hit(&mods, Some(c), false, |_| false));
        assert!(!zoom_key_hit(&mods, Some(c + 1), true, |_| true));
        assert!(!zoom_key_hit(&mods, None, true, |_| true));
    }

    #[test]
    fn zoom_fov_eases_in_scrolls_and_back_out() {
        let mut mods = zoom_mods();
        mods.zoom.configure(&mods.config);
        let fov = 70f32.to_radians();
        assert_eq!(mods.zoom.apply_fov(fov, 0.1), fov);
        mods.zoom.set_held(true);
        let first = mods.zoom.apply_fov(fov, 0.02);
        assert!(first < fov && first > fov * 0.35);
        let settled = mods.zoom.apply_fov(fov, 1.0);
        assert!((settled - fov * 0.35).abs() < 1e-5);
        assert!(mods.zoom.scroll(1.0), "scrolling adjusts while held");
        assert!(mods.zoom.apply_fov(fov, 1.0) < settled);
        mods.zoom.set_held(false);
        assert!(!mods.zoom.scroll(1.0), "the wheel goes back to the hotbar");
        assert_eq!(mods.zoom.apply_fov(fov, 1.0), fov);
    }
}
