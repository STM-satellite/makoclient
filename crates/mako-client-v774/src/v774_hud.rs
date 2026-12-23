use std::cmp::Ordering;
use std::collections::HashMap;

use crate::v774_locator::{Locator, LocatorView};
use mako_assets::{Image, VersionJar, decode_png};
use mako_protocol::v774::slot::{BannerPatternLayer, DataComponent, RegistryHolder, Slot};
use mako_render::{Renderer, Ui, Weight, rgb, rgba};
use mako_world_v774::{InventoryState, ItemRegistry, PLAYER_MENU_SLOTS, RegistryLookups};

use crate::held_name::{self, HeldName};

pub mod bundle_tooltip;
pub mod item_bars;
pub use item_bars::ItemBar;

use crate::v774_chat::{FlatSpan, spans_width};
use crate::v774_containers::{ContainerTextures, Sprite as ContainerSprite};
use crate::v774_player::{LocalPlayer, MAX_AIR_SUPPLY};
use crate::v774_server_hud::{draw_spans, team_rgb};
use crate::v774_spectator_menu::{Entry, Member, Menu, SLOTS};
use crate::vitals::{Tick as VitalsTick, Vitals};

const WHITE: u32 = 0xffffff;
const GAME_MODE_SURVIVAL: i8 = 0;
const GAME_MODE_ADVENTURE: i8 = 2;
const GAME_MODE_SPECTATOR: i8 = 3;

const HOTBAR_WIDTH: f32 = 182.0;
const HOTBAR_HEIGHT: f32 = 22.0;
const HOTBAR_HALF: f32 = HOTBAR_WIDTH / 2.0;
const SELECTION_WIDTH: f32 = 24.0;
const SELECTION_HEIGHT: f32 = 23.0;
const SLOT_STEP: f32 = 20.0;
const BAR_TOP_FROM_BOTTOM: f32 = 39.0;
const ARMOR_ROW_GAP: f32 = 10.0;
const ICON_SIZE: f32 = 9.0;
const ICON_STEP: f32 = 8.0;
const BAR_SLOTS: u32 = 10;
const CROSSHAIR_SIZE: f32 = 15.0;
const XP_WIDTH: f32 = 182.0;
const XP_HEIGHT: f32 = 5.0;
const XP_TOP_FROM_BOTTOM: f32 = 29.0;
const XP_LEVEL_TOP_FROM_BOTTOM: f32 = 35.0;

fn level_number(ui: &mut Ui, width: f32, height: f32, level: i32) {
    if level <= 0 {
        return;
    }
    let text = level.to_string();
    let advance = ui.text_width(&text, COUNT_SIZE, Weight::Regular);
    let [tx, ty] = level_origin(width, height, advance);
    // A black outline one pixel to each side, no drop shadow.
    for [dx, dy] in [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]] {
        ui.text(tx + dx, ty + dy, &text, COUNT_SIZE, Weight::Regular, rgb(0));
    }
    ui.text(
        tx,
        ty,
        &text,
        COUNT_SIZE,
        Weight::Regular,
        rgb(XP_LEVEL_GREEN),
    );
}

/// Top left of the level number's glyphs, on a whole GUI pixel.
fn level_origin(width: f32, height: f32, advance: f32) -> [f32; 2] {
    [
        ((width - advance) / 2.0).floor(),
        height - XP_LEVEL_TOP_FROM_BOTTOM,
    ]
}
const XP_LEVEL_GREEN: u32 = 0x80ff20;
const HEART_ROW_STEP: f32 = 10.0;
const MIN_HEART_ROW_STEP: f32 = 3.0;
const MAX_HEART_SLOTS: u32 = 100;
/// A heart in the regeneration wave sits two pixels higher.
const REGENERATION_LIFT: f32 = 2.0;
const FROZEN_TICKS_FOR_HEARTS: i32 = 140;
const AIR_ROW_GAP: f32 = 10.0;
const AIR_BUBBLE_TICKS: i32 = 30;
const AIR_BURST_TICKS: i32 = 2;
const AIR_SLOTS: u32 = 10;
const EFFECT_BACKGROUND_SIZE: f32 = 24.0;
const EFFECT_ICON_SIZE: f32 = 18.0;
const EFFECT_ICON_INSET: f32 = 3.0;
const EFFECT_STEP: f32 = 25.0;
const EFFECT_ROW_STEP: f32 = 26.0;
const EFFECT_TOP: f32 = 1.0;
const EFFECT_BLINK_TICKS: i32 = 200;
const EFFECT_FADE_TICKS: f32 = 50.0;

pub const MENU_RESULT: usize = 0;
pub const MENU_GRID_FIRST: usize = 1;
pub const MENU_GRID_END: usize = 5;
pub const MENU_MAIN_FIRST: usize = 9;
pub const MENU_HOTBAR_FIRST: usize = 36;
pub const MENU_HOTBAR_END: usize = 45;
const BOOK_MIN_WIDTH: i32 = 379;
const BOOK_PANEL_LEFT: i32 = 177;
const BOOK_SPACE: i32 = 200;
pub const INV_PANEL_WIDTH: f32 = 176.0;
pub const INV_PANEL_HEIGHT: f32 = 166.0;
const INV_CELL: f32 = 18.0;
const MENU_ARMOUR_FIRST: usize = 5;
const MENU_GRID_ARMOUR_END: usize = 9;
const MENU_OFFHAND: usize = 45;
const INV_ARMOUR_X: f32 = 7.0;
const INV_ARMOUR_Y: f32 = 7.0;
const INV_OFFHAND_X: f32 = 76.0;
const INV_OFFHAND_Y: f32 = 61.0;
const INV_ICON: f32 = 16.0;
const INV_CELLS_X: f32 = 7.0;
const INV_GRID_X: f32 = 97.0;
const INV_GRID_Y: f32 = 17.0;
const INV_RESULT_X: f32 = 153.0;
const INV_RESULT_Y: f32 = 27.0;
const INV_ARROW_X: f32 = 135.0;
const INV_ARROW_Y: f32 = 28.0;
const INV_MAIN_Y: f32 = 83.0;
const INV_HOTBAR_Y: f32 = 141.0;
const COUNT_SIZE: f32 = 10.0;
const COUNT_RIGHT: f32 = 17.0;
const COUNT_CENTER_Y: f32 = 12.5;
const COUNT_SHADOW: u32 = 0x3f3f3f;
/// Where the inventory's player stands (its feet) and where it looks, in panel pixels.
pub const INV_PREVIEW_FEET: (f32, f32) = (50.5, 71.0);
pub const INV_PREVIEW_LOOK: (f32, f32) = (51.0, 25.0);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotIcon {
    pub rgb: u32,
    pub count: i32,
    pub slot: Option<u16>,
    /// The item shows the enchantment glint.
    pub glint: bool,
    /// The durability or bundle fullness bar.
    pub bar: Option<ItemBar>,
    /// Rows of the icon, from the bottom, that the item's cooldown covers.
    pub cooldown: u8,
}

/// Looks up what an item's icon needs from the client.
pub trait IconSource {
    /// The icon atlas slot of an item by its full name.
    fn icon(&mut self, name: &str) -> Option<u16>;

    /// How much of a cooldown group's cooldown is left, from 1 to 0.
    fn cooldown(&self, _group: &str) -> f32 {
        0.0
    }
}

impl<F: FnMut(&str) -> Option<u16>> IconSource for F {
    fn icon(&mut self, name: &str) -> Option<u16> {
        self(name)
    }
}

pub type IconResolver<'a> = &'a mut dyn IconSource;

impl SlotIcon {
    pub const EMPTY: Self = Self {
        rgb: 0,
        count: 0,
        slot: None,
        glint: false,
        bar: None,
        cooldown: 0,
    };

    pub fn is_empty(&self) -> bool {
        self.count <= 0
    }
}

fn color_of(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in bytes {
        hash = (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193);
    }
    let channel = |shift: u32| 0x40 + ((hash >> shift) & 0x7f);
    (channel(0) << 16) | (channel(8) << 8) | channel(16)
}

pub fn item_icon(
    item_id: i32,
    count: i32,
    lookups: &RegistryLookups,
    items: &ItemRegistry,
    resolve: IconResolver,
) -> SlotIcon {
    let name = lookups
        .item_name(item_id)
        .or_else(|| u16::try_from(item_id).ok().and_then(|id| items.name(id)));
    let (rgb, slot) = match name {
        Some(name) => (color_of(name.as_bytes()), resolve.icon(name)),
        None => (color_of(&item_id.to_le_bytes()), None),
    };
    SlotIcon {
        rgb,
        count,
        slot,
        glint: false,
        bar: None,
        cooldown: 0,
    }
}

pub fn slot_icon(
    slot: &Slot,
    lookups: &RegistryLookups,
    items: &ItemRegistry,
    resolve: IconResolver,
) -> SlotIcon {
    if slot.is_empty() {
        return SlotIcon::EMPTY;
    }
    let mut icon = banner_slot_icon(slot, lookups, resolve)
        .or_else(|| lodestone_slot_icon(slot, lookups, resolve))
        .or_else(|| potion_slot_icon(slot, lookups, resolve))
        .unwrap_or_else(|| item_icon(slot.item_id, slot.count, lookups, items, resolve));
    icon.glint = glints(slot, lookups);
    icon.bar = item_bars::bar(slot, items);
    icon.cooldown = item_bars::cooldown_group(slot, lookups, items)
        .map_or(0, |group| item_bars::cooldown_rows(resolve.cooldown(group)));
    icon
}

/// Whether the stack shows the enchantment glint: it is enchanted (or holds stored enchantments),
/// its glint override is on, or it is an item that always glints.
pub fn glints(slot: &Slot, lookups: &RegistryLookups) -> bool {
    let mut glint = None;
    for component in &slot.added {
        match component {
            DataComponent::EnchantmentGlintOverride(on) => return *on,
            DataComponent::Enchantments(list) | DataComponent::StoredEnchantments(list) => {
                glint = Some(glint.unwrap_or(false) || !list.is_empty());
            }
            _ => {}
        }
    }
    glint.unwrap_or_else(|| {
        matches!(
            lookups.item_name(slot.item_id),
            Some(
                "minecraft:enchanted_golden_apple"
                    | "minecraft:experience_bottle"
                    | "minecraft:enchanted_book"
                    | "minecraft:nether_star"
            )
        )
    })
}

/// A potion or tipped arrow is asked for as `minecraft:potion|tint:RRGGBB`, so its liquid shows
/// the colour of its effects.
fn potion_slot_icon(
    slot: &Slot,
    lookups: &RegistryLookups,
    resolve: IconResolver,
) -> Option<SlotIcon> {
    use std::fmt::Write;
    let name = lookups.item_name(slot.item_id)?;
    if !matches!(
        name,
        "minecraft:potion"
            | "minecraft:splash_potion"
            | "minecraft:lingering_potion"
            | "minecraft:tipped_arrow"
    ) {
        return None;
    }
    let contents = slot.added.iter().find_map(|c| match c {
        DataComponent::PotionContents(contents) => Some(contents),
        _ => None,
    })?;
    let color = crate::v774_tooltip::potion_color(contents, lookups);
    let found = BANNER_KEY.with(|key| {
        let mut key = key.borrow_mut();
        key.clear();
        key.push_str(name);
        let _ = write!(key, "|tint:{color:06x}");
        resolve.icon(&key)
    });
    Some(SlotIcon {
        rgb: color_of(name.as_bytes()),
        count: slot.count,
        slot: found,
        glint: false,
        bar: None,
        cooldown: 0,
    })
}

thread_local! {
    static BANNER_KEY: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// A banner is asked for as `minecraft:red_banner|pattern:dye,...` (the
/// layers' names and dye ids), so the icon shows its flag. The key is built in a reused buffer.
fn banner_slot_icon(
    slot: &Slot,
    lookups: &RegistryLookups,
    resolve: IconResolver,
) -> Option<SlotIcon> {
    use std::fmt::Write;
    let layers: &[BannerPatternLayer] = slot
        .added
        .iter()
        .find_map(|c| match c {
            DataComponent::BannerPatterns(layers) => Some(layers.as_slice()),
            _ => None,
        })
        .unwrap_or(&[]);
    let name = lookups.item_name(slot.item_id)?;
    if !name.ends_with("_banner") {
        return None;
    }
    let found = BANNER_KEY.with(|key| {
        let mut key = key.borrow_mut();
        key.clear();
        key.push_str(name);
        key.push('|');
        for (index, layer) in layers.iter().enumerate() {
            let pattern = match &layer.pattern {
                RegistryHolder::Registry(id) => lookups.name("minecraft:banner_pattern", *id),
                RegistryHolder::Direct(data) => Some(data.asset_id.as_str()),
            }?;
            if index > 0 {
                key.push(',');
            }
            let pattern = pattern.strip_prefix("minecraft:").unwrap_or(pattern);
            let _ = write!(key, "{pattern}:{}", layer.color);
        }
        Some(resolve.icon(&key))
    })?;
    Some(SlotIcon {
        rgb: color_of(name.as_bytes()),
        count: slot.count,
        slot: found,
        glint: false,
        bar: None,
        cooldown: 0,
    })
}

/// A compass bound to a lodestone is asked for as `minecraft:compass|lode:<dimension>:<x>:<z>`
/// so the icon can point at that block (the game picks the frame).
fn lodestone_slot_icon(
    slot: &Slot,
    lookups: &RegistryLookups,
    resolve: IconResolver,
) -> Option<SlotIcon> {
    use std::fmt::Write;
    let name = lookups.item_name(slot.item_id)?;
    if name != "minecraft:compass" {
        return None;
    }
    let target = slot.added.iter().find_map(|c| match c {
        DataComponent::LodestoneTracker(tracker) => tracker.target.as_ref(),
        _ => None,
    })?;
    let at = target.block_pos();
    let found = BANNER_KEY.with(|key| {
        let mut key = key.borrow_mut();
        key.clear();
        key.push_str(name);
        let _ = write!(key, "|lode:{}:{}:{}", target.dimension, at.x, at.z);
        resolve.icon(&key)
    })?;
    Some(SlotIcon {
        rgb: color_of(name.as_bytes()),
        count: slot.count,
        slot: Some(found),
        glint: true,
        bar: None,
        cooldown: 0,
    })
}

pub fn menu_icons(
    inventory: &InventoryState,
    lookups: &RegistryLookups,
    items: &ItemRegistry,
    resolve: IconResolver,
) -> [SlotIcon; PLAYER_MENU_SLOTS] {
    let mut icons = [SlotIcon::EMPTY; PLAYER_MENU_SLOTS];
    for (icon, slot) in icons.iter_mut().zip(&inventory.player_slots) {
        *icon = slot_icon(slot, lookups, items, resolve);
    }
    icons
}

pub fn inventory_origin(width: f32, height: f32) -> (f32, f32) {
    (
        ((width - INV_PANEL_WIDTH) / 2.0).floor(),
        ((height - INV_PANEL_HEIGHT) / 2.0).floor(),
    )
}

pub fn inventory_slot_rect(origin: (f32, f32), menu: usize) -> Option<(f32, f32)> {
    match menu {
        MENU_RESULT => Some((origin.0 + INV_RESULT_X, origin.1 + INV_RESULT_Y)),
        MENU_GRID_FIRST..MENU_GRID_END => {
            let cell = menu - MENU_GRID_FIRST;
            Some((
                origin.0 + INV_GRID_X + (cell % 2) as f32 * INV_CELL,
                origin.1 + INV_GRID_Y + (cell / 2) as f32 * INV_CELL,
            ))
        }
        MENU_MAIN_FIRST..MENU_HOTBAR_FIRST => {
            let cell = menu - MENU_MAIN_FIRST;
            Some((
                origin.0 + INV_CELLS_X + (cell % 9) as f32 * INV_CELL,
                origin.1 + INV_MAIN_Y + (cell / 9) as f32 * INV_CELL,
            ))
        }
        MENU_ARMOUR_FIRST..MENU_GRID_ARMOUR_END => Some((
            origin.0 + INV_ARMOUR_X,
            origin.1 + INV_ARMOUR_Y + (menu - MENU_ARMOUR_FIRST) as f32 * INV_CELL,
        )),
        MENU_OFFHAND => Some((origin.0 + INV_OFFHAND_X, origin.1 + INV_OFFHAND_Y)),
        MENU_HOTBAR_FIRST..MENU_HOTBAR_END => Some((
            origin.0 + INV_CELLS_X + (menu - MENU_HOTBAR_FIRST) as f32 * INV_CELL,
            origin.1 + INV_HOTBAR_Y,
        )),
        _ => None,
    }
}

pub fn inventory_slot_at(point: (f32, f32), width: f32, height: f32) -> Option<i16> {
    let origin = inventory_origin(width, height);
    (MENU_RESULT..MENU_GRID_END)
        .chain(MENU_ARMOUR_FIRST..MENU_GRID_ARMOUR_END)
        .chain(std::iter::once(MENU_OFFHAND))
        .find(|&menu| {
            inventory_slot_rect(origin, menu).is_some_and(|(x, y)| cell_contains(x, y, point))
        })
        .map(|menu| menu as i16)
        .or_else(|| storage_slot_at(point, width, height))
}

pub fn cell_contains(x: f32, y: f32, point: (f32, f32)) -> bool {
    (x..x + INV_CELL).contains(&point.0) && (y..y + INV_CELL).contains(&point.1)
}

/// The main grid and hotbar slot under `point`, as a player menu index.
pub fn storage_slot_at(point: (f32, f32), width: f32, height: f32) -> Option<i16> {
    let origin = inventory_origin(width, height);
    let lx = point.0 - origin.0 - INV_CELLS_X;
    let ly = point.1 - origin.1;
    if lx < 0.0 || lx >= INV_CELL * 9.0 {
        return None;
    }
    let col = (lx / INV_CELL) as usize;
    if (INV_MAIN_Y..INV_MAIN_Y + 3.0 * INV_CELL).contains(&ly) {
        let row = ((ly - INV_MAIN_Y) / INV_CELL) as usize;
        return Some((MENU_MAIN_FIRST + row * 9 + col) as i16);
    }
    if (INV_HOTBAR_Y..INV_HOTBAR_Y + INV_CELL).contains(&ly) {
        return Some((MENU_HOTBAR_FIRST + col) as i16);
    }
    None
}

pub fn draw_stack(ui: &mut Ui, x: f32, y: f32, icon: SlotIcon) {
    if icon.is_empty() {
        return;
    }
    match icon.slot {
        Some(slot) => {
            ui.icon(x, y, INV_ICON, INV_ICON, slot, rgb(WHITE));
            if icon.glint {
                ui.glint_icon(x, y, INV_ICON, INV_ICON, slot);
            }
        }
        None => ui.rect(x, y, INV_ICON, INV_ICON, rgb(icon.rgb), 0.0),
    }
    item_bars::draw(ui, x, y, &icon);
    if icon.count > 1 {
        draw_count(ui, x, y, &icon.count.to_string(), 1.0);
    }
}

/// The number at the bottom right of the slot icon at `x`, `y`.
fn draw_count(ui: &mut Ui, x: f32, y: f32, text: &str, alpha: f32) {
    let advance = ui.text_width(text, COUNT_SIZE, Weight::Regular);
    let top = y + COUNT_CENTER_Y - ui.cap_middle(0.0, COUNT_SIZE, Weight::Regular);
    let left = x + COUNT_RIGHT - advance;
    for (offset, color) in [(1.0, COUNT_SHADOW), (0.0, WHITE)] {
        ui.text(
            left + offset,
            top + offset,
            text,
            COUNT_SIZE,
            Weight::Regular,
            rgba(color, alpha),
        );
    }
}

pub fn draw_panel(ui: &mut Ui, origin: (f32, f32)) {
    ui.rect(
        origin.0,
        origin.1,
        INV_PANEL_WIDTH,
        INV_PANEL_HEIGHT,
        rgba(0x0c0c0c, 0.86),
        2.0,
    );
    ui.stroke(
        origin.0,
        origin.1,
        INV_PANEL_WIDTH,
        INV_PANEL_HEIGHT,
        rgba(0xffffff, 0.14),
        2.0,
        1.0,
    );
}

pub fn draw_cell(ui: &mut Ui, x: f32, y: f32, icon: SlotIcon, hovered: bool) {
    ui.rect(x, y, INV_CELL, INV_CELL, rgba(0x1e1e1e, 0.92), 0.0);
    ui.stroke(x, y, INV_CELL, INV_CELL, rgba(0x3a3a3a, 0.9), 0.0, 1.0);
    draw_stack(ui, x + 1.0, y + 1.0, icon);
    if hovered {
        ui.rect(x, y, INV_CELL, INV_CELL, rgba(0xffffff, 0.35), 0.0);
    }
}

/// The crafting arrow: a bar with a stepped head, 16 wide and 15 high.
pub fn draw_arrow(ui: &mut Ui, x: f32, y: f32) {
    let color = rgba(0x8b8b8b, 0.9);
    ui.rect(x, y + 5.0, 10.0, 5.0, color, 0.0);
    ui.rect(x + 10.0, y + 1.0, 2.0, 13.0, color, 0.0);
    ui.rect(x + 12.0, y + 3.0, 2.0, 9.0, color, 0.0);
    ui.rect(x + 14.0, y + 5.0, 2.0, 5.0, color, 0.0);
}

pub fn draw_carried(ui: &mut Ui, mouse: (f32, f32), cursor: SlotIcon) {
    if !cursor.is_empty() {
        draw_stack(
            ui,
            mouse.0 - INV_ICON / 2.0,
            mouse.1 - INV_ICON / 2.0,
            cursor,
        );
    }
}

/// What the crafting screens are drawn on: the layout width (the screen
/// moves right while the recipe book is open) and, when the jar has them,
/// the vanilla backgrounds. Without them the screens fall back to flat panels.
#[derive(Clone, Copy)]
pub struct Backdrop<'a> {
    pub layout: f32,
    pub textures: Option<&'a ContainerTextures>,
    pub language: Option<&'a HashMap<String, String>>,
    /// The title the server gave the open crafting table.
    pub title: Option<&'a str>,
}

impl Backdrop<'_> {
    pub fn plain(layout: f32) -> Backdrop<'static> {
        Backdrop {
            layout,
            textures: None,
            language: None,
            title: None,
        }
    }

    /// Draws the background; true when the vanilla sheet was used.
    pub fn draw(&self, ui: &mut Ui, table: bool, origin: (f32, f32)) -> bool {
        let Some(textures) = self.textures else {
            return false;
        };
        if !textures.draw_crafting_sheet(ui, table, origin) {
            return false;
        }
        let empty = HashMap::new();
        ContainerTextures::draw_crafting_labels(
            ui,
            table,
            origin,
            self.language.unwrap_or(&empty),
            self.title,
        );
        true
    }

    /// One slot of the screen; `(x, y)` is the slot cell's corner.
    pub fn slot(&self, ui: &mut Ui, sheet: bool, (x, y): (f32, f32), icon: SlotIcon, hover: bool) {
        match self.textures {
            Some(textures) if sheet => textures.draw_slot(ui, x + 1.0, y + 1.0, icon, hover),
            _ => draw_cell(ui, x, y, icon, hover),
        }
    }
}

/// The screen width the layout uses so that the panel sits where vanilla
/// puts it: centred, or moved right to make room for the recipe book.
pub fn layout_width(width: f32, book_open: bool) -> f32 {
    let scaled = width.ceil() as i32;
    let left = if book_open && scaled >= BOOK_MIN_WIDTH {
        BOOK_PANEL_LEFT + (scaled - INV_PANEL_WIDTH as i32 - BOOK_SPACE) / 2
    } else {
        (scaled - INV_PANEL_WIDTH as i32) / 2
    };
    (2 * left) as f32 + INV_PANEL_WIDTH
}

pub fn draw_inventory(
    ui: &mut Ui,
    icons: &[SlotIcon; PLAYER_MENU_SLOTS],
    cursor: SlotIcon,
    mouse: (f32, f32),
    backdrop: Backdrop,
) {
    let height = ui.size().1;
    let width = backdrop.layout;
    let origin = inventory_origin(width, height);
    let sheet = backdrop.draw(ui, false, origin);
    if !sheet {
        draw_panel(ui, origin);
        draw_arrow(ui, origin.0 + INV_ARROW_X, origin.1 + INV_ARROW_Y);
    }
    // The player model is drawn by the GPU between the panel and the slots.
    ui.split_for_models();
    let hovered = inventory_slot_at(mouse, width, height);
    for (menu, icon) in icons.iter().enumerate() {
        let Some((x, y)) = inventory_slot_rect(origin, menu) else {
            continue;
        };
        if sheet && icon.is_empty() {
            let empty = match menu {
                5 => Some(ContainerSprite::EmptyHelmet),
                6 => Some(ContainerSprite::EmptyChestplate),
                7 => Some(ContainerSprite::EmptyLeggings),
                8 => Some(ContainerSprite::EmptyBoots),
                MENU_OFFHAND => Some(ContainerSprite::EmptyShield),
                _ => None,
            };
            if let Some(src) = empty.and_then(|s| backdrop.textures.and_then(|t| t.sprite(s))) {
                ui.sprite(x + 1.0, y + 1.0, 16.0, 16.0, src, rgb(0xffffff));
            }
        }
        backdrop.slot(ui, sheet, (x, y), *icon, hovered == Some(menu as i16));
    }
    draw_carried(ui, mouse, cursor);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sprite {
    path: &'static str,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Sprite {
    const fn new(path: &'static str, x: u32, y: u32, w: u32, h: u32) -> Self {
        Self { path, x, y, w, h }
    }

    fn src(&self) -> [f32; 4] {
        [self.x as f32, self.y as f32, self.w as f32, self.h as f32]
    }
}

const HOTBAR: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/hotbar.png",
    0,
    0,
    182,
    22,
);
const HOTBAR_OFFHAND_LEFT: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/hotbar_offhand_left.png",
    310,
    0,
    29,
    24,
);
const HOTBAR_OFFHAND_RIGHT: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/hotbar_offhand_right.png",
    340,
    0,
    29,
    24,
);
const HOTBAR_SELECTION: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/hotbar_selection.png",
    184,
    0,
    24,
    23,
);
const CROSSHAIR: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/crosshair.png",
    210,
    0,
    15,
    15,
);
const CROSSHAIR_ATTACK_FULL: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/crosshair_attack_indicator_full.png",
    230,
    0,
    16,
    16,
);
const CROSSHAIR_ATTACK_BACKGROUND: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/crosshair_attack_indicator_background.png",
    248,
    0,
    16,
    4,
);
const CROSSHAIR_ATTACK_PROGRESS: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/crosshair_attack_indicator_progress.png",
    248,
    6,
    16,
    4,
);
const HOTBAR_ATTACK_BACKGROUND: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/hotbar_attack_indicator_background.png",
    266,
    0,
    18,
    18,
);
const HOTBAR_ATTACK_PROGRESS: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/hotbar_attack_indicator_progress.png",
    286,
    0,
    18,
    18,
);

const HEART_ROW: u32 = 26;
const HEART_CONTAINER: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/container.png",
    0,
    HEART_ROW,
    9,
    9,
);
const HEART_CONTAINER_BLINKING: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/container_blinking.png",
    10,
    HEART_ROW,
    9,
    9,
);
const HEART_CONTAINER_HARDCORE: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/container_hardcore.png",
    20,
    HEART_ROW,
    9,
    9,
);
const HEART_CONTAINER_HARDCORE_BLINKING: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/container_hardcore_blinking.png",
    30,
    HEART_ROW,
    9,
    9,
);
const HEART_FULL: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/full.png",
    40,
    HEART_ROW,
    9,
    9,
);
const HEART_HALF: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/half.png",
    50,
    HEART_ROW,
    9,
    9,
);
const HEART_FULL_BLINKING: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/full_blinking.png",
    60,
    HEART_ROW,
    9,
    9,
);
const HEART_HALF_BLINKING: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/half_blinking.png",
    70,
    HEART_ROW,
    9,
    9,
);
const HEART_HARDCORE_FULL: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/hardcore_full.png",
    80,
    HEART_ROW,
    9,
    9,
);
const HEART_HARDCORE_HALF: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/hardcore_half.png",
    90,
    HEART_ROW,
    9,
    9,
);
const HEART_HARDCORE_FULL_BLINKING: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/hardcore_full_blinking.png",
    100,
    HEART_ROW,
    9,
    9,
);
const HEART_HARDCORE_HALF_BLINKING: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/hardcore_half_blinking.png",
    110,
    HEART_ROW,
    9,
    9,
);

const FOOD_ROW: u32 = 38;
const FOOD_EMPTY: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/food_empty.png",
    0,
    FOOD_ROW,
    9,
    9,
);
const FOOD_FULL: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/food_full.png",
    10,
    FOOD_ROW,
    9,
    9,
);
const FOOD_HALF: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/food_half.png",
    20,
    FOOD_ROW,
    9,
    9,
);

const MISC_ROW: u32 = 92;
const FOOD_EMPTY_HUNGER: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/food_empty_hunger.png",
    0,
    MISC_ROW,
    9,
    9,
);
const FOOD_FULL_HUNGER: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/food_full_hunger.png",
    10,
    MISC_ROW,
    9,
    9,
);
const FOOD_HALF_HUNGER: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/food_half_hunger.png",
    20,
    MISC_ROW,
    9,
    9,
);
const AIR: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/air.png",
    30,
    MISC_ROW,
    9,
    9,
);
const AIR_EMPTY: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/air_empty.png",
    50,
    MISC_ROW,
    9,
    9,
);
const AIR_BURSTING: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/air_bursting.png",
    40,
    MISC_ROW,
    9,
    9,
);

const EFFECT_ROW: u32 = 104;
const EFFECT_BACKGROUND: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/effect_background.png",
    0,
    EFFECT_ROW,
    24,
    24,
);
const EFFECT_BACKGROUND_AMBIENT: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/effect_background_ambient.png",
    24,
    EFFECT_ROW,
    24,
    24,
);

const ARMOR_ROW: u32 = 50;
const ARMOR_EMPTY: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/armor_empty.png",
    0,
    ARMOR_ROW,
    9,
    9,
);
const ARMOR_HALF: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/armor_half.png",
    10,
    ARMOR_ROW,
    9,
    9,
);
const ARMOR_FULL: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/armor_full.png",
    20,
    ARMOR_ROW,
    9,
    9,
);

const XP_BACKGROUND: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/experience_bar_background.png",
    0,
    64,
    182,
    5,
);
const XP_PROGRESS: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/experience_bar_progress.png",
    0,
    70,
    182,
    5,
);

// The hearts of the mob the player rides (they replace the food bar) and its jump bar (it
// replaces the experience bar), in the free cells of the misc and experience rows.
const VEHICLE_HEART_CONTAINER: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/vehicle_container.png",
    80,
    MISC_ROW,
    9,
    9,
);
const VEHICLE_HEART_FULL: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/vehicle_full.png",
    90,
    MISC_ROW,
    9,
    9,
);
const VEHICLE_HEART_HALF: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/heart/vehicle_half.png",
    100,
    MISC_ROW,
    9,
    9,
);
const JUMP_BAR_BACKGROUND: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/jump_bar_background.png",
    190,
    64,
    182,
    5,
);
const JUMP_BAR_PROGRESS: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/jump_bar_progress.png",
    190,
    70,
    182,
    5,
);
const JUMP_BAR_COOLDOWN: Sprite = Sprite::new(
    "assets/minecraft/textures/gui/sprites/hud/jump_bar_cooldown.png",
    380,
    64,
    182,
    5,
);

const fn spectator_sprite(path: &'static str, cell: u32) -> Sprite {
    Sprite::new(path, 400 + cell * 18, 0, 16, 16)
}

const SPECTATOR_TELEPORT: Sprite = spectator_sprite(
    "assets/minecraft/textures/gui/sprites/spectator/teleport_to_player.png",
    0,
);
const SPECTATOR_TEAM_TELEPORT: Sprite = spectator_sprite(
    "assets/minecraft/textures/gui/sprites/spectator/teleport_to_team.png",
    1,
);
const SPECTATOR_CLOSE: Sprite = spectator_sprite(
    "assets/minecraft/textures/gui/sprites/spectator/close.png",
    2,
);
const SPECTATOR_PREVIOUS: Sprite = spectator_sprite(
    "assets/minecraft/textures/gui/sprites/spectator/scroll_left.png",
    3,
);
const SPECTATOR_NEXT: Sprite = spectator_sprite(
    "assets/minecraft/textures/gui/sprites/spectator/scroll_right.png",
    4,
);

const SPRITES: &[Sprite] = &[
    SPECTATOR_TELEPORT,
    SPECTATOR_TEAM_TELEPORT,
    SPECTATOR_CLOSE,
    SPECTATOR_PREVIOUS,
    SPECTATOR_NEXT,
    HOTBAR,
    HOTBAR_SELECTION,
    HOTBAR_OFFHAND_LEFT,
    HOTBAR_OFFHAND_RIGHT,
    CROSSHAIR,
    CROSSHAIR_ATTACK_FULL,
    CROSSHAIR_ATTACK_BACKGROUND,
    CROSSHAIR_ATTACK_PROGRESS,
    HOTBAR_ATTACK_BACKGROUND,
    HOTBAR_ATTACK_PROGRESS,
    HEART_CONTAINER,
    HEART_CONTAINER_BLINKING,
    HEART_CONTAINER_HARDCORE,
    HEART_CONTAINER_HARDCORE_BLINKING,
    HEART_FULL,
    HEART_HALF,
    HEART_FULL_BLINKING,
    HEART_HALF_BLINKING,
    HEART_HARDCORE_FULL,
    HEART_HARDCORE_HALF,
    HEART_HARDCORE_FULL_BLINKING,
    HEART_HARDCORE_HALF_BLINKING,
    FOOD_EMPTY,
    FOOD_FULL,
    FOOD_HALF,
    ARMOR_EMPTY,
    ARMOR_HALF,
    ARMOR_FULL,
    FOOD_EMPTY_HUNGER,
    FOOD_FULL_HUNGER,
    FOOD_HALF_HUNGER,
    AIR,
    AIR_BURSTING,
    AIR_EMPTY,
    EFFECT_BACKGROUND,
    EFFECT_BACKGROUND_AMBIENT,
    XP_BACKGROUND,
    XP_PROGRESS,
    VEHICLE_HEART_CONTAINER,
    VEHICLE_HEART_FULL,
    VEHICLE_HEART_HALF,
    JUMP_BAR_BACKGROUND,
    JUMP_BAR_PROGRESS,
    JUMP_BAR_COOLDOWN,
];

const VARIANT_ROW: u32 = 80;
const EFFECT_ICON_ROW: u32 = 130;
const SPECTATOR_TITLE_LIFT: f32 = 35.0;
/// A quarter of the sprite's brightness, as measured on the real client's frames.
const SPECTATOR_DISABLED: u32 = 0x404040;
const DIGITS: [&str; SLOTS] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
const HUD_SPRITES: &str = "assets/minecraft/textures/gui/sprites/hud/";
const EFFECT_TEXTURES: &str = "assets/minecraft/textures/mob_effect/";

/// Every effect the HUD can show, with whether its icon sits in the harmful row.
/// The position in this list is the icon's slot in the atlas.
/// The flag is "shown in the lower row": harmful and neutral effects.
const EFFECTS: [(&str, bool); 40] = [
    ("absorption", false),
    ("bad_omen", true),
    ("blindness", true),
    ("breath_of_the_nautilus", false),
    ("conduit_power", false),
    ("darkness", true),
    ("dolphins_grace", false),
    ("fire_resistance", false),
    ("glowing", true),
    ("haste", false),
    ("health_boost", false),
    ("hero_of_the_village", false),
    ("hunger", true),
    ("infested", true),
    ("instant_damage", true),
    ("instant_health", false),
    ("invisibility", false),
    ("jump_boost", false),
    ("levitation", true),
    ("luck", false),
    ("mining_fatigue", true),
    ("nausea", true),
    ("night_vision", false),
    ("oozing", true),
    ("poison", true),
    ("raid_omen", true),
    ("regeneration", false),
    ("resistance", false),
    ("saturation", false),
    ("slow_falling", false),
    ("slowness", true),
    ("speed", false),
    ("strength", false),
    ("trial_omen", true),
    ("unluck", true),
    ("water_breathing", false),
    ("weakness", true),
    ("weaving", true),
    ("wind_charged", true),
    ("wither", true),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeartKind {
    Normal,
    Poisoned,
    Withered,
    Frozen,
    Absorbing,
}

const HEART_VARIANTS: [(HeartKind, &str); 4] = [
    (HeartKind::Poisoned, "poisoned"),
    (HeartKind::Withered, "withered"),
    (HeartKind::Frozen, "frozen"),
    (HeartKind::Absorbing, "absorbing"),
];

fn variant_heart_at(variant: usize, hardcore: bool, half: bool, blinking: bool) -> (u32, u32) {
    let index =
        ((variant * 2 + usize::from(hardcore)) * 2 + usize::from(half)) * 2 + usize::from(blinking);
    (index as u32 * 10, VARIANT_ROW)
}

fn heart_src(kind: HeartKind, hardcore: bool, filled: Fill, blinking: bool) -> Option<[f32; 4]> {
    let half = match filled {
        Fill::Empty => return None,
        Fill::Half => true,
        Fill::Full => false,
    };
    let Some(variant) = HEART_VARIANTS.iter().position(|(k, _)| *k == kind) else {
        let sprites = if hardcore {
            &HARDCORE_HEARTS
        } else {
            &NORMAL_HEARTS
        };
        let sprite = match (half, blinking) {
            (false, false) => sprites.full,
            (true, false) => sprites.half,
            (false, true) => sprites.full_blinking,
            (true, true) => sprites.half_blinking,
        };
        return Some(sprite.src());
    };
    let (x, y) = variant_heart_at(variant, hardcore, half, blinking);
    Some([x as f32, y as f32, ICON_SIZE, ICON_SIZE])
}

/// The heart container, full and half heart sprites, for the tab list's
/// hearts objective.
pub fn heart_sprites() -> [[f32; 4]; 3] {
    [HEART_CONTAINER.src(), HEART_FULL.src(), HEART_HALF.src()]
}

/// The gold (absorbing) heart, full and half, for scores above 20 in the tab list.
pub fn absorbing_heart_sprites() -> [[f32; 4]; 2] {
    [
        heart_src(HeartKind::Absorbing, false, Fill::Full, false).unwrap_or_default(),
        heart_src(HeartKind::Absorbing, false, Fill::Half, false).unwrap_or_default(),
    ]
}

pub fn effect_src(icon: u16) -> [f32; 4] {
    [
        (u32::from(icon) * EFFECT_ICON_SIZE as u32) as f32,
        EFFECT_ICON_ROW as f32,
        EFFECT_ICON_SIZE,
        EFFECT_ICON_SIZE,
    ]
}

/// The atlas slot of an effect icon and whether it belongs in the harmful row.
pub fn effect_icon(name: &str) -> Option<(u16, bool)> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    EFFECTS
        .iter()
        .position(|(effect, _)| *effect == name)
        .map(|slot| (slot as u16, EFFECTS[slot].1))
}

struct Placement {
    path: String,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

fn placements() -> Vec<Placement> {
    let mut all: Vec<Placement> = SPRITES
        .iter()
        .map(|sprite| Placement {
            path: sprite.path.to_string(),
            x: sprite.x,
            y: sprite.y,
            w: sprite.w,
            h: sprite.h,
        })
        .collect();
    for (variant, (_, name)) in HEART_VARIANTS.iter().enumerate() {
        for hardcore in [false, true] {
            for half in [false, true] {
                for blinking in [false, true] {
                    let (x, y) = variant_heart_at(variant, hardcore, half, blinking);
                    all.push(Placement {
                        path: format!(
                            "{HUD_SPRITES}heart/{name}_{}{}{}.png",
                            if hardcore { "hardcore_" } else { "" },
                            if half { "half" } else { "full" },
                            if blinking { "_blinking" } else { "" },
                        ),
                        x,
                        y,
                        w: ICON_SIZE as u32,
                        h: ICON_SIZE as u32,
                    });
                }
            }
        }
    }
    for (path, x, y, w, h) in crate::v774_server_hud::atlas_sprites() {
        all.push(Placement { path, x, y, w, h });
    }
    for (slot, (name, _)) in EFFECTS.iter().enumerate() {
        all.push(Placement {
            path: format!("{EFFECT_TEXTURES}{name}.png"),
            x: slot as u32 * EFFECT_ICON_SIZE as u32,
            y: EFFECT_ICON_ROW,
            w: EFFECT_ICON_SIZE as u32,
            h: EFFECT_ICON_SIZE as u32,
        });
    }
    all
}

pub struct SpriteSheet {
    images: Vec<(u32, u32, Option<Image>)>,
}

impl SpriteSheet {
    pub fn load(jar: &mut VersionJar) -> Self {
        let images = placements()
            .into_iter()
            .map(|sprite| {
                let image = match jar.read(&sprite.path).and_then(|bytes| decode_png(&bytes)) {
                    Ok(image) if image.width == sprite.w && image.height == sprite.h => Some(image),
                    Ok(image) => {
                        log::warn!(
                            "HUD sprite {} is {}x{}, expected {}x{}; skipping",
                            sprite.path,
                            image.width,
                            image.height,
                            sprite.w,
                            sprite.h
                        );
                        None
                    }
                    Err(error) => {
                        log::warn!("cannot read the HUD sprite {}: {error}", sprite.path);
                        None
                    }
                };
                (sprite.x, sprite.y, image)
            })
            .collect();
        Self { images }
    }

    pub fn upload(&self, renderer: &Renderer) {
        for (x, y, image) in &self.images {
            let Some(image) = image else {
                continue;
            };
            if !renderer.set_gui_region(*x, *y, image) {
                log::warn!("cannot upload a HUD sprite at {x},{y}");
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    Empty,
    Half,
    Full,
}

pub fn fill(points: i32, slot: u32) -> Fill {
    match (slot as i32 * 2 + 1).cmp(&points) {
        Ordering::Less => Fill::Full,
        Ordering::Equal => Fill::Half,
        Ordering::Greater => Fill::Empty,
    }
}

pub fn regeneration_lift(wave: Option<u32>, index: u32) -> f32 {
    if wave == Some(index) {
        REGENERATION_LIFT
    } else {
        0.0
    }
}

pub fn health_points(health: f32) -> i32 {
    health.max(0.0).ceil() as i32
}

/// Below the crosshair: the full sprite when ready, else the charge as a 16 by 4 bar.
fn crosshair_attack_indicator(ui: &mut Ui, width: f32, height: f32, input: &HudInput) {
    let x = (width / 2.0).floor() - 8.0;
    let y = (height / 2.0).floor() - 7.0 + 16.0;
    if input.attack_ready {
        ui.sprite(x, y, 16.0, 16.0, CROSSHAIR_ATTACK_FULL.src(), rgb(WHITE));
        return;
    }
    if input.attack_strength >= 1.0 {
        return;
    }
    ui.sprite(
        x,
        y,
        16.0,
        4.0,
        CROSSHAIR_ATTACK_BACKGROUND.src(),
        rgb(WHITE),
    );
    let fill = (input.attack_strength * 17.0).floor();
    if fill > 0.0 {
        let mut src = CROSSHAIR_ATTACK_PROGRESS.src();
        src[2] = fill;
        ui.sprite(x, y, fill, 4.0, src, rgb(WHITE));
    }
}

/// Next to the hotbar on the main hand side: the charge fills an 18 by 18 icon from below.
fn hotbar_attack_indicator(ui: &mut Ui, width: f32, height: f32, input: &HudInput) {
    if input.attack_strength >= 1.0 {
        return;
    }
    let center = (width / 2.0).floor();
    let x = if input.left_handed {
        center - 91.0 - 22.0
    } else {
        center + 91.0 + 6.0
    };
    let y = height - 20.0;
    ui.sprite(x, y, 18.0, 18.0, HOTBAR_ATTACK_BACKGROUND.src(), rgb(WHITE));
    let fill = (input.attack_strength * 19.0).floor();
    if fill > 0.0 {
        let mut src = HOTBAR_ATTACK_PROGRESS.src();
        src[1] += 18.0 - fill;
        src[3] = fill;
        ui.sprite(x, y + 18.0 - fill, 18.0, fill, src, rgb(WHITE));
    }
}

pub fn bars_visible(game_mode: i8) -> bool {
    matches!(game_mode, GAME_MODE_SURVIVAL | GAME_MODE_ADVENTURE)
}

pub fn hotbar_visible(game_mode: i8) -> bool {
    game_mode != GAME_MODE_SPECTATOR
}

pub fn hotbar_left(width: f32) -> f32 {
    (width / 2.0 - HOTBAR_HALF).floor()
}

pub fn hotbar_top(height: f32) -> f32 {
    height - HOTBAR_HEIGHT
}

pub fn selection_rect(width: f32, height: f32, slot: i16) -> (f32, f32) {
    let slot = slot.clamp(0, 8) as f32;
    (
        hotbar_left(width) - 1.0 + slot * SLOT_STEP,
        hotbar_top(height) - 1.0,
    )
}

pub fn crosshair_pos(width: f32, height: f32) -> (f32, f32) {
    (
        ((width - CROSSHAIR_SIZE) / 2.0).floor(),
        ((height - CROSSHAIR_SIZE) / 2.0).floor(),
    )
}

pub fn health_hearts(max_health: f32) -> u32 {
    ((max_health / 2.0).ceil().max(1.0) as u32).min(MAX_HEART_SLOTS)
}

pub fn absorption_hearts(absorption: i32) -> u32 {
    (absorption.max(0) as u32).div_ceil(2)
}

pub fn heart_rows(hearts: u32) -> u32 {
    hearts.div_ceil(BAR_SLOTS).max(1)
}

pub fn heart_row_step(rows: u32) -> f32 {
    (HEART_ROW_STEP - rows.saturating_sub(2) as f32).max(MIN_HEART_ROW_STEP)
}

pub fn heart_pos(width: f32, height: f32, index: u32, rows: u32) -> (f32, f32) {
    let row = (index / BAR_SLOTS).min(rows.saturating_sub(1));
    (
        hotbar_left(width) + (index % BAR_SLOTS) as f32 * ICON_STEP,
        height - BAR_TOP_FROM_BOTTOM - row as f32 * heart_row_step(rows),
    )
}

pub fn armor_pos(width: f32, height: f32, slot: u32, rows: u32) -> (f32, f32) {
    let top = height - BAR_TOP_FROM_BOTTOM - (rows.saturating_sub(1)) as f32 * heart_row_step(rows);
    (
        hotbar_left(width) + slot as f32 * ICON_STEP,
        top - ARMOR_ROW_GAP,
    )
}

pub fn food_pos(width: f32, height: f32, slot: u32) -> (f32, f32) {
    (
        (width / 2.0 + HOTBAR_HALF).floor() - slot as f32 * ICON_STEP - ICON_SIZE,
        height - BAR_TOP_FROM_BOTTOM,
    )
}

/// The hearts a living vehicle shows: half its most health, rounded to the nearest, at most 30.
pub fn mount_heart_count(max_health: f32) -> u32 {
    (((max_health + 0.5) as i32) / 2).clamp(0, 30) as u32
}

pub fn mount_heart_rows(max_health: f32) -> u32 {
    mount_heart_count(max_health).div_ceil(BAR_SLOTS)
}

pub fn air_pos(width: f32, height: f32, slot: u32) -> (f32, f32) {
    let (x, y) = food_pos(width, height, slot);
    (x, y - AIR_ROW_GAP)
}

fn ceil_div(value: i32, divisor: i32) -> i32 {
    if value <= 0 {
        0
    } else {
        (value + divisor - 1) / divisor
    }
}

/// Whole bubbles and the bubble that is bursting, counted from the right.
pub fn air_bubbles(air: i32) -> (u32, u32) {
    let full = ceil_div(air - AIR_BURST_TICKS, AIR_BUBBLE_TICKS);
    let total = ceil_div(air, AIR_BUBBLE_TICKS);
    (full as u32, (total - full).max(0) as u32)
}

pub fn air_visible(air: i32, eyes_in_water: bool) -> bool {
    eyes_in_water || air < MAX_AIR_SUPPLY
}

/// Top-right position of the effect icons: the beneficial row first, the
/// harmful row below, each newest-first from the right edge.
pub fn effect_positions(width: f32, effects: &[EffectIcon]) -> Vec<(f32, f32)> {
    let (mut good, mut bad) = (0u32, 0u32);
    effects
        .iter()
        .map(|effect| {
            let count = if effect.harmful { &mut bad } else { &mut good };
            *count += 1;
            (
                width - EFFECT_STEP * *count as f32,
                EFFECT_TOP + if effect.harmful { EFFECT_ROW_STEP } else { 0.0 },
            )
        })
        .collect()
}

/// Icons fade during the last ten seconds with a ten tick cosine whose swing grows toward the
/// end; ambient effects never blink. Fitted to 199 real frames, one per tick (oracle scenario
/// `19_effect_blink`, residual 0.024 of full strength): the mean is 0.5 and the swing
/// 0.25 * (10 - ticks left / 20) / 10, up to 0.25 at the start of the last ten seconds.
pub fn effect_alpha(duration: i32, ambient: bool) -> f32 {
    if ambient || !(0..=EFFECT_BLINK_TICKS).contains(&duration) {
        return 1.0;
    }
    let left = duration as f32;
    let base = (left / EFFECT_FADE_TICKS).clamp(0.0, 0.5);
    let swing = ((10.0 - left / 20.0) / 10.0 * 0.25).clamp(0.0, 0.25);
    (base + (left * std::f32::consts::PI / 5.0).cos() * swing).clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectIcon {
    pub icon: u16,
    pub harmful: bool,
    pub ambient: bool,
    pub duration: i32,
    /// The effect's colour: the tie-break when two effects have the same time left.
    pub color: u32,
}

/// The order the real client lists effects, measured with the oracle: longest time left
/// first (an infinite effect counts as longest), the higher colour first on a tie. The first
/// icon is drawn at the right edge.
pub fn order_effects(effects: &mut [EffectIcon]) {
    let key = |effect: &EffectIcon| {
        let time = if effect.duration < 0 {
            i32::MAX
        } else {
            effect.duration
        };
        (time, effect.color)
    };
    effects.sort_by_key(|effect| std::cmp::Reverse(key(effect)));
}

#[derive(Debug, Clone, PartialEq)]
pub struct HudInput {
    pub health: f32,
    pub max_health: f32,
    pub absorption: i32,
    pub poisoned: bool,
    pub withered: bool,
    pub frozen: bool,
    pub hunger: bool,
    pub regeneration: bool,
    pub food: i32,
    pub saturation: f32,
    pub armor: i32,
    pub air: i32,
    pub eyes_in_water: bool,
    pub effects: Vec<EffectIcon>,
    pub xp_progress: f32,
    pub xp_level: i32,
    pub game_mode: i8,
    pub hardcore: bool,
    pub selected_slot: i16,
    pub grabbed: bool,
    pub crosshair: bool,
    pub freecam: bool,
    pub hotbar: [SlotIcon; 9],
    /// The off hand's stack: it gets a slot beside the hotbar, on the side away from the main hand.
    pub off_hand: SlotIcon,
    pub attack_strength: f32,
    /// The charge is full and the crosshair is on a living entity.
    pub attack_ready: bool,
    pub attack_indicator: AttackIndicator,
    /// The main hand is the left one: the hotbar indicator moves to the left side.
    pub left_handed: bool,
    /// The health and the most health of the living vehicle: its hearts replace the food bar.
    pub mount_health: Option<(f32, f32)>,
    /// The jump bar fill and whether it rests: it replaces the experience bar.
    pub jump_bar: Option<(f32, bool)>,
    /// Where the locator bar's angles are taken from.
    pub view: LocatorView,
}

/// The `attackIndicator` option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AttackIndicator {
    Off,
    #[default]
    Crosshair,
    Hotbar,
}

impl AttackIndicator {
    pub fn from_option(value: i32) -> Self {
        match value {
            0 => Self::Off,
            2 => Self::Hotbar,
            _ => Self::Crosshair,
        }
    }
}

impl HudInput {
    pub fn from_player(player: &LocalPlayer, grabbed: bool, freecam: bool) -> Self {
        let vitals = player.vitals();
        Self {
            health: vitals.health,
            max_health: player.max_health(),
            absorption: player.absorption_points(),
            poisoned: player.has_effect("minecraft:poison"),
            withered: player.has_effect("minecraft:wither"),
            frozen: player.frozen_ticks() >= FROZEN_TICKS_FOR_HEARTS,
            hunger: player.has_effect("minecraft:hunger"),
            regeneration: player.has_effect("minecraft:regeneration"),
            food: vitals.food,
            saturation: vitals.saturation,
            armor: player.armor_points(),
            air: player.air_supply(),
            eyes_in_water: player.eyes_in_water(),
            effects: {
                let mut effects: Vec<EffectIcon> = player
                    .status_effects()
                    .filter(|(_, effect)| effect.show_icon)
                    .filter_map(|(name, effect)| {
                        let (icon, harmful) = effect_icon(name)?;
                        Some(EffectIcon {
                            icon,
                            harmful,
                            ambient: effect.ambient,
                            duration: effect.duration,
                            color: crate::v774_effect_colors::effect_color(name),
                        })
                    })
                    .collect();
                order_effects(&mut effects);
                effects
            },
            xp_progress: player.xp_progress(),
            xp_level: player.xp_level(),
            game_mode: player.game_mode(),
            hardcore: player.hardcore(),
            selected_slot: player.selected_slot(),
            grabbed,
            crosshair: true,
            freecam,
            hotbar: [SlotIcon::EMPTY; 9],
            off_hand: SlotIcon::EMPTY,
            attack_strength: player.attack_strength(),
            attack_ready: false,
            attack_indicator: AttackIndicator::default(),
            left_handed: false,
            mount_health: None,
            jump_bar: player.jump_bar(),
            view: LocatorView::default(),
        }
    }

    /// The sprite set of the absorption hearts: poison and wither re-texture
    /// them too, freezing does not.
    pub fn absorption_kind(&self) -> HeartKind {
        match self.heart_kind() {
            kind @ (HeartKind::Poisoned | HeartKind::Withered) => kind,
            _ => HeartKind::Absorbing,
        }
    }

    pub fn heart_kind(&self) -> HeartKind {
        if self.poisoned {
            HeartKind::Poisoned
        } else if self.withered {
            HeartKind::Withered
        } else if self.frozen {
            HeartKind::Frozen
        } else {
            HeartKind::Normal
        }
    }
}

struct HeartSprites {
    container: Sprite,
    container_blinking: Sprite,
    full: Sprite,
    half: Sprite,
    full_blinking: Sprite,
    half_blinking: Sprite,
}

const NORMAL_HEARTS: HeartSprites = HeartSprites {
    container: HEART_CONTAINER,
    container_blinking: HEART_CONTAINER_BLINKING,
    full: HEART_FULL,
    half: HEART_HALF,
    full_blinking: HEART_FULL_BLINKING,
    half_blinking: HEART_HALF_BLINKING,
};

const HARDCORE_HEARTS: HeartSprites = HeartSprites {
    container: HEART_CONTAINER_HARDCORE,
    container_blinking: HEART_CONTAINER_HARDCORE_BLINKING,
    full: HEART_HARDCORE_FULL,
    half: HEART_HARDCORE_HALF,
    full_blinking: HEART_HARDCORE_FULL_BLINKING,
    half_blinking: HEART_HARDCORE_HALF_BLINKING,
};

/// Draws a member's face at a point of the GUI with an alpha.
type HeadDraw<'a> = dyn FnMut(&mut Ui, &Member, (f32, f32), f32) + 'a;

/// The spectator menu in the hotbar's place: it sinks by its own height as it fades.
pub fn draw_spectator_menu(
    ui: &mut Ui,
    menu: &Menu,
    alpha: f32,
    title: &[FlatSpan],
    colors: &mako_mods::HudColors,
    head: &mut HeadDraw,
) {
    let (width, height) = ui.size();
    let x = hotbar_left(width);
    let y = hotbar_top(height) + (HOTBAR_HEIGHT * (1.0 - alpha)).floor();
    let tint = rgba(colors.hotbar_tint.unwrap_or(WHITE), alpha);
    ui.sprite(x, y, HOTBAR_WIDTH, HOTBAR_HEIGHT, HOTBAR.src(), tint);
    if let Some(slot) = menu.selected() {
        ui.sprite(
            x - 1.0 + slot as f32 * SLOT_STEP,
            y - 1.0,
            SELECTION_WIDTH,
            SELECTION_HEIGHT,
            HOTBAR_SELECTION.src(),
            rgba(colors.hotbar_selection.unwrap_or(WHITE), alpha),
        );
    }
    for (slot, digit) in DIGITS.iter().enumerate() {
        let (ix, iy) = (x + 3.0 + slot as f32 * SLOT_STEP, y + 3.0);
        let entry = menu.entry(slot);
        let shade = if entry.enabled() {
            WHITE
        } else {
            SPECTATOR_DISABLED
        };
        let sprite = match entry {
            Entry::Empty => continue,
            Entry::Teleport { .. } => Some(SPECTATOR_TELEPORT),
            Entry::TeamTeleport { .. } => Some(SPECTATOR_TEAM_TELEPORT),
            Entry::Previous => Some(SPECTATOR_PREVIOUS),
            Entry::Next { .. } => Some(SPECTATOR_NEXT),
            Entry::Close => Some(SPECTATOR_CLOSE),
            Entry::Player(member) => {
                head(ui, member, (ix + 2.0, iy + 2.0), alpha);
                None
            }
            Entry::Team(team) => {
                if let Some(color) = team.color.and_then(team_rgb) {
                    ui.rect(ix + 1.0, iy + 1.0, 14.0, 14.0, rgba(color, alpha), 0.0);
                }
                if let Some(member) = team.members.get(team.face) {
                    head(ui, member, (ix + 2.0, iy + 2.0), alpha);
                }
                None
            }
        };
        if let Some(sprite) = sprite {
            ui.sprite(ix, iy, 16.0, 16.0, sprite.src(), rgba(shade, alpha));
        }
        if entry.enabled() {
            draw_count(ui, ix, iy, digit, alpha);
        }
    }
    let left = ((width - spans_width(ui, title)) / 2.0).floor();
    draw_spans(
        ui,
        (left, height - SPECTATOR_TITLE_LIFT),
        title,
        alpha,
        true,
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bar {
    Experience,
    Locator,
    Jump,
}

#[derive(Default)]
pub struct Hud {
    vitals: Vitals,
    held: HeldName,
    held_title: Vec<FlatSpan>,
    held_seen: Slot,
    /// The theme's crosshair and hotbar colours; empty draws the vanilla sprites untinted.
    colors: mako_mods::HudColors,
    pub locator: Locator,
}

impl Hud {
    pub fn colors(&self) -> mako_mods::HudColors {
        self.colors
    }

    pub fn set_colors(&mut self, colors: mako_mods::HudColors) {
        self.colors = colors;
    }

    /// Called every frame with the main hand stack; `name` runs only when the
    /// stack changed, so a frame with the same item allocates nothing.
    pub fn set_held(&mut self, slot: &Slot, name: impl FnOnce() -> Vec<FlatSpan>) {
        if *slot == self.held_seen {
            return;
        }
        self.held_seen.clone_from(slot);
        let spans = if slot.is_empty() { Vec::new() } else { name() };
        if spans.is_empty() {
            self.held_title.clear();
            self.held.change(None);
            return;
        }
        let text: String = spans.iter().map(|span| span.text.as_str()).collect();
        let key = u16::try_from(slot.item_id).unwrap_or(u16::MAX);
        self.held.change(Some((key, text)));
        self.held_title = spans;
    }

    pub fn advance(&mut self, dt: f32, input: &HudInput) {
        self.held.advance(dt);
        self.locator.advance(dt);
        if !bars_visible(input.game_mode) {
            return;
        }
        self.vitals.advance(
            dt,
            VitalsTick {
                health: Some(health_points(input.health)),
                food: Some(input.food),
                saturation: input.saturation,
            },
        );
    }

    pub fn draw(&self, ui: &mut Ui, input: &HudInput) {
        if input.freecam {
            return;
        }
        let (width, height) = ui.size();
        // The real client draws it whether or not the mouse is held, under open screens too.
        if input.crosshair {
            let (x, y) = crosshair_pos(width, height);
            // The real crosshair and the indicator under it invert what is behind them; a
            // theme's own crosshair colour is drawn as it is.
            let themed = self.colors.crosshair;
            if themed.is_none() {
                ui.begin_invert();
            }
            ui.sprite(
                x,
                y,
                CROSSHAIR_SIZE,
                CROSSHAIR_SIZE,
                CROSSHAIR.src(),
                rgb(themed.unwrap_or(WHITE)),
            );
            if themed.is_some() {
                ui.begin_invert();
            }
            if input.attack_indicator == AttackIndicator::Crosshair {
                crosshair_attack_indicator(ui, width, height, input);
            }
            ui.end_invert();
        }
        if !hotbar_visible(input.game_mode) {
            // A spectator has no hotbar but still sees the others.
            if self.locator.is_tracking() {
                self.locator.draw(ui, width, height, &input.view);
            }
            return;
        }
        self.hotbar(ui, width, height, input);
        match self.contextual_bar(input) {
            Some(Bar::Jump) => self.jump_bar(ui, width, height, input),
            Some(Bar::Experience) => self.experience(ui, width, height, input),
            Some(Bar::Locator) => self.locator.draw(ui, width, height, &input.view),
            None => {}
        }
        if bars_visible(input.game_mode) {
            level_number(ui, width, height, input.xp_level);
            let hearts = health_hearts(input.max_health) + absorption_hearts(input.absorption);
            let rows = heart_rows(hearts);
            self.hearts(ui, width, height, input, rows);
            self.armor(ui, width, height, input.armor, rows);
            let mount_rows = match input.mount_health {
                Some((_, max)) => {
                    self.mount_hearts(ui, width, height, input);
                    mount_heart_rows(max)
                }
                None => {
                    self.food(ui, width, height, input);
                    0
                }
            };
            self.air(ui, width, height, input, mount_rows);
        }
        self.held_name(ui, width, height, input);
        self.effects(ui, width, input);
    }

    /// The one bar above the hotbar. A jump being charged or rested comes first. While
    /// waypoints are tracked it is the locator bar, or experience that just changed; otherwise
    /// the mount's jump bar or the experience bar.
    fn contextual_bar(&self, input: &HudInput) -> Option<Bar> {
        let bars = bars_visible(input.game_mode);
        if let Some((scale, resting)) = input.jump_bar.filter(|_| bars)
            && (resting || scale > 0.0)
        {
            return Some(Bar::Jump);
        }
        if self.locator.is_tracking() {
            Some(if bars && self.locator.shows_experience() {
                Bar::Experience
            } else {
                Bar::Locator
            })
        } else if !bars {
            None
        } else if input.jump_bar.is_some() {
            Some(Bar::Jump)
        } else {
            Some(Bar::Experience)
        }
    }

    fn held_name(&self, ui: &mut Ui, width: f32, height: f32, input: &HudInput) {
        let Some(alpha) = self.held.alpha() else {
            return;
        };
        let text_width = spans_width(ui, &self.held_title);
        let x = ((width - text_width) / 2.0).floor();
        let y = held_name::name_top(height, bars_visible(input.game_mode));
        draw_spans(ui, (x, y), &self.held_title, alpha, true);
    }

    fn experience(&self, ui: &mut Ui, width: f32, height: f32, input: &HudInput) {
        // The empty bar is always drawn (real 1.21.11 frame, `mount_pig-idle`).
        let x = hotbar_left(width);
        let y = height - XP_TOP_FROM_BOTTOM;
        ui.sprite(x, y, XP_WIDTH, XP_HEIGHT, XP_BACKGROUND.src(), rgb(WHITE));
        let fill = (input.xp_progress.clamp(0.0, 1.0) * XP_WIDTH).ceil();
        if fill > 0.0 {
            let mut src = XP_PROGRESS.src();
            src[2] = fill;
            ui.sprite(x, y, fill, XP_HEIGHT, src, rgb(WHITE));
        }
    }

    fn hotbar(&self, ui: &mut Ui, width: f32, height: f32, input: &HudInput) {
        let x = hotbar_left(width);
        let y = hotbar_top(height);
        let tint = rgb(self.colors.hotbar_tint.unwrap_or(WHITE));
        ui.sprite(x, y, HOTBAR_WIDTH, HOTBAR_HEIGHT, HOTBAR.src(), tint);
        for (index, icon) in input.hotbar.iter().enumerate() {
            draw_stack(ui, x + 3.0 + index as f32 * SLOT_STEP, y + 3.0, *icon);
        }
        if !input.off_hand.is_empty() {
            let (sprite, box_x, item_x) = if input.left_handed {
                (HOTBAR_OFFHAND_RIGHT, HOTBAR_WIDTH, HOTBAR_WIDTH + 10.0)
            } else {
                (HOTBAR_OFFHAND_LEFT, -29.0, -26.0)
            };
            ui.sprite(x + box_x, y - 1.0, 29.0, 24.0, sprite.src(), tint);
            draw_stack(ui, x + item_x, y + 3.0, input.off_hand);
        }
        if input.attack_indicator == AttackIndicator::Hotbar {
            hotbar_attack_indicator(ui, width, height, input);
        }
        let (sx, sy) = selection_rect(width, height, input.selected_slot);
        ui.sprite(
            sx,
            sy,
            SELECTION_WIDTH,
            SELECTION_HEIGHT,
            HOTBAR_SELECTION.src(),
            rgb(self.colors.hotbar_selection.unwrap_or(WHITE)),
        );
    }

    fn hearts(&self, ui: &mut Ui, width: f32, height: f32, input: &HudInput, rows: u32) {
        let sprites = if input.hardcore {
            &HARDCORE_HEARTS
        } else {
            &NORMAL_HEARTS
        };
        let kind = input.heart_kind();
        let blink = self.vitals.blinking();
        let old = self.vitals.old_health();
        let points = health_points(input.health);
        let health_slots = health_hearts(input.max_health);
        let total = health_slots + absorption_hearts(input.absorption);
        let wave = input
            .regeneration
            .then(|| self.vitals.regeneration_wave(input.max_health));
        for index in (0..total).rev() {
            let (x, y) = heart_pos(width, height, index, rows);
            let lift = regeneration_lift(wave, index);
            let y = y + self.vitals.heart_offset(index % BAR_SLOTS) - lift;
            let draw = |ui: &mut Ui, src: [f32; 4]| {
                ui.sprite(x, y, ICON_SIZE, ICON_SIZE, src, rgb(WHITE));
            };
            if index >= health_slots {
                draw(ui, sprites.container.src());
                let filled = fill(input.absorption, index - health_slots);
                if let Some(src) = heart_src(input.absorption_kind(), input.hardcore, filled, false)
                {
                    draw(ui, src);
                }
                continue;
            }
            let container = if blink {
                sprites.container_blinking
            } else {
                sprites.container
            };
            draw(ui, container.src());
            if blink && let Some(src) = heart_src(kind, input.hardcore, fill(old, index), true) {
                draw(ui, src);
            }
            if let Some(src) = heart_src(kind, input.hardcore, fill(points, index), false) {
                draw(ui, src);
            }
        }
    }

    fn armor(&self, ui: &mut Ui, width: f32, height: f32, points: i32, rows: u32) {
        if points <= 0 {
            return;
        }
        for slot in 0..BAR_SLOTS {
            let (x, y) = armor_pos(width, height, slot, rows);
            let sprite = match fill(points, slot) {
                Fill::Full => ARMOR_FULL,
                Fill::Half => ARMOR_HALF,
                Fill::Empty => ARMOR_EMPTY,
            };
            ui.sprite(x, y, ICON_SIZE, ICON_SIZE, sprite.src(), rgb(WHITE));
        }
    }

    fn food(&self, ui: &mut Ui, width: f32, height: f32, input: &HudInput) {
        let (empty, full, half) = if input.hunger {
            (FOOD_EMPTY_HUNGER, FOOD_FULL_HUNGER, FOOD_HALF_HUNGER)
        } else {
            (FOOD_EMPTY, FOOD_FULL, FOOD_HALF)
        };
        for slot in 0..BAR_SLOTS {
            let (x, y) = food_pos(width, height, slot);
            let y = y + self.vitals.food_offset(slot);
            ui.sprite(x, y, ICON_SIZE, ICON_SIZE, empty.src(), rgb(WHITE));
            match fill(input.food, slot) {
                Fill::Full => ui.sprite(x, y, ICON_SIZE, ICON_SIZE, full.src(), rgb(WHITE)),
                Fill::Half => ui.sprite(x, y, ICON_SIZE, ICON_SIZE, half.src(), rgb(WHITE)),
                Fill::Empty => {}
            }
        }
    }

    /// The jump bar: the charge fills it, a resting camel shows the cooldown sprite.
    fn jump_bar(&self, ui: &mut Ui, width: f32, height: f32, input: &HudInput) {
        let Some((scale, cooldown)) = input.jump_bar else {
            return;
        };
        let x = hotbar_left(width);
        let y = height - XP_TOP_FROM_BOTTOM;
        let background = if cooldown {
            JUMP_BAR_COOLDOWN
        } else {
            JUMP_BAR_BACKGROUND
        };
        ui.sprite(x, y, XP_WIDTH, XP_HEIGHT, background.src(), rgb(WHITE));
        let fill = ((scale.clamp(0.0, 1.0) * 183.0).floor()).min(XP_WIDTH);
        if !cooldown && fill > 0.0 {
            let mut src = JUMP_BAR_PROGRESS.src();
            src[2] = fill;
            ui.sprite(x, y, fill, XP_HEIGHT, src, rgb(WHITE));
        }
    }

    /// The vehicle's hearts, ten to a row from the right edge, rows going up.
    fn mount_hearts(&self, ui: &mut Ui, width: f32, height: f32, input: &HudInput) {
        let Some((health, max_health)) = input.mount_health else {
            return;
        };
        let points = health.max(0.0).ceil() as i32;
        let mut left = mount_heart_count(max_health);
        let mut row = 0;
        while left > 0 {
            let in_row = left.min(BAR_SLOTS);
            left -= in_row;
            for slot in 0..in_row {
                let (x, y) = food_pos(width, height, slot);
                let y = y - row as f32 * HEART_ROW_STEP;
                ui.sprite(
                    x,
                    y,
                    ICON_SIZE,
                    ICON_SIZE,
                    VEHICLE_HEART_CONTAINER.src(),
                    rgb(WHITE),
                );
                match fill(points - row * 2 * BAR_SLOTS as i32, slot) {
                    Fill::Full => ui.sprite(
                        x,
                        y,
                        ICON_SIZE,
                        ICON_SIZE,
                        VEHICLE_HEART_FULL.src(),
                        rgb(WHITE),
                    ),
                    Fill::Half => ui.sprite(
                        x,
                        y,
                        ICON_SIZE,
                        ICON_SIZE,
                        VEHICLE_HEART_HALF.src(),
                        rgb(WHITE),
                    ),
                    Fill::Empty => {}
                }
            }
            row += 1;
        }
    }

    fn air(&self, ui: &mut Ui, width: f32, height: f32, input: &HudInput, mount_rows: u32) {
        if !air_visible(input.air, input.eyes_in_water) {
            return;
        }
        let (full, bursting) = air_bubbles(input.air);
        // Measured on the real client: the slots past the last bubble show the empty sprite, up to ten.
        for slot in 0..(full + bursting).max(AIR_SLOTS) {
            let (x, mut y) = air_pos(width, height, slot);
            y -= mount_rows.saturating_sub(1) as f32 * HEART_ROW_STEP;
            if input.air <= 0 {
                y += self.vitals.air_offset(slot);
            }
            let sprite = if slot < full {
                AIR
            } else if slot < full + bursting {
                AIR_BURSTING
            } else {
                AIR_EMPTY
            };
            ui.sprite(x, y, ICON_SIZE, ICON_SIZE, sprite.src(), rgb(WHITE));
        }
    }

    fn effects(&self, ui: &mut Ui, width: f32, input: &HudInput) {
        for (effect, (x, y)) in input
            .effects
            .iter()
            .zip(effect_positions(width, &input.effects))
        {
            let background = if effect.ambient {
                EFFECT_BACKGROUND_AMBIENT
            } else {
                EFFECT_BACKGROUND
            };
            ui.sprite(
                x,
                y,
                EFFECT_BACKGROUND_SIZE,
                EFFECT_BACKGROUND_SIZE,
                background.src(),
                rgb(WHITE),
            );
            ui.sprite(
                x + EFFECT_ICON_INSET,
                y + EFFECT_ICON_INSET,
                EFFECT_ICON_SIZE,
                EFFECT_ICON_SIZE,
                effect_src(effect.icon),
                rgba(WHITE, effect_alpha(effect.duration, effect.ambient)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::play::clientbound::SetHealth;

    use super::*;

    const WIDTH: f32 = 427.0;
    const HEIGHT: f32 = 240.0;

    fn stack(item_id: i32, count: i32) -> Slot {
        Slot {
            count,
            item_id,
            added: Vec::new(),
            removed: Vec::new(),
        }
    }

    fn span(text: &str) -> Vec<FlatSpan> {
        vec![FlatSpan {
            text: text.to_string(),
            color: 0xffffff,
            bold: false,
            marks: 0,
            events: None,
        }]
    }

    #[test]
    fn the_level_number_sits_where_the_real_client_draws_it() {
        // Real 1.21.11 at 854x480, scale 2: "30" starts at GUI (207, 205).
        assert_eq!(level_origin(427.0, 240.0, 12.0), [207.0, 205.0]);
    }

    #[test]
    fn the_held_name_is_built_only_when_the_stack_changes() {
        let mut hud = Hud::default();
        let mut builds = 0;
        let frames = [
            stack(1, 1),
            stack(1, 1),
            stack(1, 1),
            stack(2, 1),
            stack(2, 1),
        ];
        for slot in &frames {
            hud.set_held(slot, || {
                builds += 1;
                span("Item")
            });
        }
        assert_eq!(builds, 2);
        // A count change is a new stack too (the name may carry it).
        hud.set_held(&stack(2, 3), || {
            builds += 1;
            span("Item")
        });
        assert_eq!(builds, 3);
        // Emptying the hand never asks for a name.
        hud.set_held(&Slot::empty(), || panic!("empty hand has no name"));
        hud.set_held(&Slot::empty(), || panic!("still empty"));
    }

    fn input() -> HudInput {
        HudInput {
            health: 20.0,
            max_health: 20.0,
            absorption: 0,
            poisoned: false,
            withered: false,
            frozen: false,
            hunger: false,
            regeneration: false,
            food: 20,
            saturation: 5.0,
            armor: 0,
            air: MAX_AIR_SUPPLY,
            eyes_in_water: false,
            effects: Vec::new(),
            xp_progress: 0.0,
            xp_level: 0,
            game_mode: GAME_MODE_SURVIVAL,
            hardcore: false,
            selected_slot: 0,
            grabbed: true,
            crosshair: true,
            freecam: false,
            hotbar: [SlotIcon::EMPTY; 9],
            off_hand: SlotIcon::EMPTY,
            attack_strength: 1.0,
            attack_ready: false,
            attack_indicator: AttackIndicator::Crosshair,
            left_handed: false,
            mount_health: None,
            jump_bar: None,
            view: LocatorView::default(),
        }
    }

    fn quads(input: &HudInput, width: u32, height: u32, scale: f32) -> usize {
        let mut hud = Hud::default();
        hud.advance(0.1, input);
        let mut ui = Ui::new();
        ui.begin(width, height, scale);
        hud.draw(&mut ui, input);
        ui.vertex_count() / 4
    }

    #[test]
    fn a_ridden_mob_shows_its_hearts_instead_of_the_food_bar() {
        let walking = quads(&input(), 427, 240, 1.0);
        // 20 food points: ten containers and ten full icons; a horse with 30 health shows
        // fifteen hearts over two rows, 23 points full and a half.
        let riding = HudInput {
            mount_health: Some((23.0, 30.0)),
            ..input()
        };
        let food = 2 * BAR_SLOTS as usize;
        let hearts = 15 + 12;
        assert_eq!(quads(&riding, 427, 240, 1.0), walking - food + hearts);
        assert_eq!(mount_heart_count(30.0), 15);
        assert_eq!(mount_heart_count(15.0), 7);
        assert_eq!(mount_heart_count(100.0), 30);
        assert_eq!(mount_heart_rows(30.0), 2);
    }

    #[test]
    fn the_jump_bar_replaces_the_experience_bar() {
        let with_xp = HudInput {
            xp_progress: 0.5,
            xp_level: 3,
            ..input()
        };
        let jumping = HudInput {
            jump_bar: Some((0.5, false)),
            ..with_xp.clone()
        };
        let plain = quads(&input(), 427, 240, 1.0);
        // The jump bar takes the experience bar's place and the level number stays.
        assert_eq!(
            quads(&jumping, 427, 240, 1.0),
            quads(&with_xp, 427, 240, 1.0)
        );
        let empty = HudInput {
            jump_bar: Some((0.0, false)),
            ..with_xp.clone()
        };
        assert_eq!(
            quads(&empty, 427, 240, 1.0),
            quads(&with_xp, 427, 240, 1.0) - 1
        );
        let resting = HudInput {
            jump_bar: Some((0.9, true)),
            ..input()
        };
        assert_eq!(quads(&resting, 427, 240, 1.0), plain);
    }

    #[test]
    fn the_attack_indicator_follows_the_option_and_the_charge() {
        let full = quads(&input(), 427, 240, 1.0);
        let charging = HudInput {
            attack_strength: 0.5,
            ..input()
        };
        assert_eq!(quads(&charging, 427, 240, 1.0), full + 2);
        let empty = HudInput {
            attack_strength: 0.0,
            ..input()
        };
        assert_eq!(quads(&empty, 427, 240, 1.0), full + 1);
        let ready = HudInput {
            attack_ready: true,
            ..input()
        };
        assert_eq!(quads(&ready, 427, 240, 1.0), full + 1);
        let hotbar = HudInput {
            attack_indicator: AttackIndicator::Hotbar,
            ..charging.clone()
        };
        assert_eq!(quads(&hotbar, 427, 240, 1.0), full + 2);
        let off = HudInput {
            attack_indicator: AttackIndicator::Off,
            ..charging
        };
        assert_eq!(quads(&off, 427, 240, 1.0), full);
        assert_eq!(AttackIndicator::from_option(2), AttackIndicator::Hotbar);
        assert_eq!(AttackIndicator::from_option(0), AttackIndicator::Off);
    }

    #[test]
    fn an_off_hand_stack_adds_its_slot_and_icon() {
        let mut held = HudInput {
            off_hand: SlotIcon {
                slot: Some(0),
                count: 1,
                ..SlotIcon::EMPTY
            },
            ..input()
        };
        let empty = quads(&input(), 427, 240, 1.0);
        assert_eq!(quads(&held, 427, 240, 1.0), empty + 2);
        held.left_handed = true;
        assert_eq!(quads(&held, 427, 240, 1.0), empty + 2);
    }

    #[test]
    fn the_hotbar_sits_bottom_center_in_gui_pixels() {
        assert_eq!(hotbar_left(WIDTH), 122.0);
        assert_eq!(hotbar_top(HEIGHT), 218.0);
        assert_eq!(hotbar_left(320.0), 69.0);
        assert_eq!(hotbar_top(480.0), 458.0);
        assert_eq!(selection_rect(WIDTH, HEIGHT, 0), (121.0, 217.0));
        assert_eq!(selection_rect(WIDTH, HEIGHT, 4), (201.0, 217.0));
        assert_eq!(selection_rect(WIDTH, HEIGHT, 8), (281.0, 217.0));
        assert_eq!(selection_rect(WIDTH, HEIGHT, -1), (121.0, 217.0));
        assert_eq!(selection_rect(WIDTH, HEIGHT, 9), (281.0, 217.0));
    }

    #[test]
    fn bars_line_up_with_the_hotbar_edges() {
        let left = hotbar_left(WIDTH);
        let right = (WIDTH / 2.0 + HOTBAR_HALF).floor();
        assert_eq!(right, 304.0);
        assert_eq!(heart_pos(WIDTH, HEIGHT, 0, 1), (122.0, 201.0));
        assert_eq!(heart_pos(WIDTH, HEIGHT, 9, 1), (194.0, 201.0));
        assert_eq!(armor_pos(WIDTH, HEIGHT, 0, 1), (122.0, 191.0));
        assert_eq!(food_pos(WIDTH, HEIGHT, 0), (295.0, 201.0));
        assert_eq!(food_pos(WIDTH, HEIGHT, 9), (223.0, 201.0));
        assert_eq!(food_pos(WIDTH, HEIGHT, 0).0 + ICON_SIZE, right);
        assert_eq!(heart_pos(WIDTH, HEIGHT, 0, 1).0, left);
    }

    #[test]
    fn the_experience_bar_is_always_there_and_fills_with_experience() {
        let without = input();
        let base = quads(&without, WIDTH as u32, HEIGHT as u32, 1.0);
        let mut with = input();
        with.xp_progress = 0.5;
        with.xp_level = 3;
        let gained = quads(&with, WIDTH as u32, HEIGHT as u32, 1.0);
        assert_eq!(
            gained - base,
            6,
            "progress fill, and the level digit with its four outline copies"
        );
        let mut empty_level = input();
        empty_level.xp_level = 7;
        assert_eq!(
            quads(&empty_level, WIDTH as u32, HEIGHT as u32, 1.0) - base,
            5,
            "the green level digit and its four outline copies"
        );
        with.game_mode = 1;
        let mut creative_without = input();
        creative_without.game_mode = 1;
        assert_eq!(
            quads(&with, WIDTH as u32, HEIGHT as u32, 1.0)
                - quads(&creative_without, WIDTH as u32, HEIGHT as u32, 1.0),
            0,
            "creative hides the bar"
        );
    }

    #[test]
    fn the_crosshair_is_centered() {
        assert_eq!(crosshair_pos(WIDTH, HEIGHT), (206.0, 112.0));
        assert_eq!(crosshair_pos(320.0, 240.0), (152.0, 112.0));
        assert_eq!(crosshair_pos(854.0, 480.0), (419.0, 232.0));
    }

    #[test]
    fn fill_maps_points_to_full_half_and_empty_icons() {
        assert_eq!(fill(20, 0), Fill::Full);
        assert_eq!(fill(20, 9), Fill::Full);
        assert_eq!(fill(19, 9), Fill::Half);
        assert_eq!(fill(19, 8), Fill::Full);
        assert_eq!(fill(1, 0), Fill::Half);
        assert_eq!(fill(1, 1), Fill::Empty);
        assert_eq!(fill(0, 0), Fill::Empty);
        assert_eq!(fill(-3, 0), Fill::Empty);
        for slot in 0..BAR_SLOTS {
            assert_eq!(fill(20, slot), Fill::Full);
            assert_eq!(fill(0, slot), Fill::Empty);
        }
        let hearts = |points: i32| (0..BAR_SLOTS).map(move |slot| fill(points, slot));
        assert_eq!(
            hearts(14).filter(|&f| f == Fill::Full).count(),
            7,
            "14 health is seven full hearts"
        );
        assert_eq!(hearts(14).filter(|&f| f == Fill::Half).count(), 0);
        assert_eq!(hearts(15).filter(|&f| f == Fill::Half).count(), 1);
    }

    #[test]
    fn creative_and_spectator_hide_the_vital_bars() {
        assert!(bars_visible(GAME_MODE_SURVIVAL));
        assert!(bars_visible(GAME_MODE_ADVENTURE));
        assert!(!bars_visible(1));
        assert!(!bars_visible(GAME_MODE_SPECTATOR));
        assert!(hotbar_visible(1));
        assert!(!hotbar_visible(GAME_MODE_SPECTATOR));
    }

    #[test]
    fn survival_draws_the_crosshair_hotbar_and_both_bars() {
        let count = quads(&input(), 1280, 720, 3.0);
        assert_eq!(
            count,
            1 + 2 + 1 + 2 * BAR_SLOTS as usize + 2 * BAR_SLOTS as usize
        );
        let mut ungrabbed = input();
        ungrabbed.grabbed = false;
        assert_eq!(quads(&ungrabbed, 1280, 720, 3.0), count);
        let mut third_person = input();
        third_person.crosshair = false;
        assert_eq!(quads(&third_person, 1280, 720, 3.0), count - 1);
    }

    #[test]
    fn the_vanilla_crosshair_is_inverted_and_a_themed_one_is_not() {
        let inverted = |colour: Option<u32>| {
            let mut hud = Hud::default();
            hud.set_colors(mako_mods::HudColors {
                crosshair: colour,
                ..Default::default()
            });
            let mut ui = Ui::new();
            ui.begin(1280, 720, 3.0);
            hud.draw(&mut ui, &input());
            ui.inverted()
        };
        assert_eq!(inverted(None), 0..6);
        assert!(inverted(Some(0xff0000)).is_empty());
    }

    #[test]
    fn creative_draws_only_the_crosshair_and_hotbar() {
        let mut creative = input();
        creative.game_mode = 1;
        assert_eq!(quads(&creative, 1280, 720, 3.0), 3);
    }

    #[test]
    fn spectator_and_freecam_hide_the_hud() {
        let mut spectator = input();
        spectator.game_mode = GAME_MODE_SPECTATOR;
        assert_eq!(quads(&spectator, 1280, 720, 3.0), 1);
        let mut freecam = input();
        freecam.freecam = true;
        assert_eq!(quads(&freecam, 1280, 720, 3.0), 0);
    }

    #[test]
    fn half_empty_bars_draw_only_the_filled_icons() {
        let mut hurt = input();
        hurt.health = 14.0;
        hurt.food = 7;
        let count = quads(&hurt, 1280, 720, 3.0);
        let heart_fills = 7;
        let food_fills = 3 + 1;
        let hearts = BAR_SLOTS as usize + heart_fills;
        let food = BAR_SLOTS as usize + food_fills;
        assert_eq!(count, 1 + 2 + 1 + hearts + food);
        let mut armored = input();
        armored.armor = 11;
        assert_eq!(quads(&armored, 1280, 720, 3.0) - count_of_baseline(), 10);
    }

    fn count_of_baseline() -> usize {
        quads(&input(), 1280, 720, 3.0)
    }

    #[test]
    fn damage_makes_hearts_blink_with_the_old_health() {
        let mut hud = Hud::default();
        let mut hurt = input();
        hud.advance(0.05, &hurt);
        hurt.health = 14.0;
        hud.advance(0.05, &hurt);
        assert_eq!(hud.vitals.old_health(), 20);
        assert!(!hud.vitals.blinking());
        for _ in 0..3 {
            hud.advance(0.05, &hurt);
        }
        assert!(hud.vitals.blinking());
        let mut ui = Ui::new();
        ui.begin(1280, 720, 3.0);
        hud.draw(&mut ui, &hurt);
        let quads = ui.vertex_count() / 4;
        let heart_quads = BAR_SLOTS as usize + 10 + 7;
        let food_quads = 2 * BAR_SLOTS as usize;
        assert_eq!(quads, 1 + 2 + 1 + heart_quads + food_quads);
        for _ in 0..20 {
            hud.advance(0.05, &hurt);
        }
        assert!(!hud.vitals.blinking());
    }

    #[test]
    fn an_empty_stomach_shakes_the_food_icons() {
        let mut hud = Hud::default();
        let mut hungry = input();
        hungry.food = 2;
        hungry.saturation = 0.0;
        let mut shakes = Vec::new();
        for _ in 0..12 {
            hud.advance(0.05, &hungry);
            shakes.push((0..10).any(|slot| hud.vitals.food_offset(slot) != 0.0));
        }
        assert!(shakes.iter().any(|&shaking| shaking));
        let mut fed = input();
        fed.saturation = 1.0;
        let mut calm = Hud::default();
        for _ in 0..12 {
            calm.advance(0.05, &fed);
            assert!((0..10).all(|slot| calm.vitals.food_offset(slot) == 0.0));
        }
    }

    #[test]
    fn creative_freezes_the_vitals_clock() {
        let mut hud = Hud::default();
        let mut creative = input();
        creative.game_mode = 1;
        hud.advance(0.05, &creative);
        hud.advance(0.05, &creative);
        creative.health = 10.0;
        hud.advance(0.05, &creative);
        assert!(!hud.vitals.blinking());
    }

    #[test]
    fn hud_input_reads_the_tracked_player_state() {
        let mut player = LocalPlayer::new();
        player.join(5, 0, false);
        player.apply_health(&SetHealth {
            health: 16.5,
            food: 13,
            saturation: 3.0,
        });
        player.select_slot(4);
        let input = HudInput::from_player(&player, true, false);
        assert_eq!(input.health, 16.5);
        assert_eq!(input.food, 13);
        assert_eq!(input.saturation, 3.0);
        assert_eq!(input.game_mode, GAME_MODE_SURVIVAL);
        assert_eq!(input.selected_slot, 4);
        assert!(input.grabbed);
        assert!(!input.freecam);
        player.apply_held_slot(7);
        assert_eq!(
            HudInput::from_player(&player, false, false).selected_slot,
            7
        );
        player.join(5, 1, true);
        let creative = HudInput::from_player(&player, true, false);
        assert_eq!(creative.game_mode, 1);
        assert!(creative.hardcore);
        assert_eq!(creative.health, 0.0);
    }

    #[test]
    fn extra_heart_rows_stack_upwards_and_lift_the_armor() {
        assert_eq!(health_hearts(20.0), 10);
        assert_eq!(health_hearts(30.0), 15);
        assert_eq!(health_hearts(1.0), 1);
        assert_eq!(absorption_hearts(0), 0);
        assert_eq!(absorption_hearts(1), 1);
        assert_eq!(absorption_hearts(4), 2);
        assert_eq!(heart_rows(10), 1);
        assert_eq!(heart_rows(11), 2);
        assert_eq!(heart_rows(30), 3);
        assert_eq!(heart_row_step(2), 10.0);
        assert_eq!(heart_row_step(3), 9.0);
        assert_eq!(heart_row_step(40), 3.0);
        assert_eq!(heart_pos(WIDTH, HEIGHT, 10, 2), (122.0, 191.0));
        assert_eq!(heart_pos(WIDTH, HEIGHT, 11, 2), (130.0, 191.0));
        assert_eq!(heart_pos(WIDTH, HEIGHT, 20, 3), (122.0, 183.0));
        assert_eq!(armor_pos(WIDTH, HEIGHT, 0, 1), (122.0, 191.0));
        assert_eq!(armor_pos(WIDTH, HEIGHT, 0, 2), (122.0, 181.0));
        assert_eq!(armor_pos(WIDTH, HEIGHT, 3, 3), (146.0, 173.0));
    }

    #[test]
    fn absorption_adds_golden_hearts_with_their_containers() {
        let base = quads(&input(), 1280, 720, 3.0);
        let mut padded = input();
        padded.absorption = 5;
        assert_eq!(quads(&padded, 1280, 720, 3.0) - base, 3 + 3);
        let mut tall = input();
        tall.max_health = 40.0;
        tall.health = 40.0;
        assert_eq!(quads(&tall, 1280, 720, 3.0) - base, 2 * 10);
    }

    #[test]
    fn heart_variants_follow_the_effects_with_poison_first() {
        let mut state = input();
        assert_eq!(state.heart_kind(), HeartKind::Normal);
        state.frozen = true;
        assert_eq!(state.heart_kind(), HeartKind::Frozen);
        state.poisoned = true;
        assert_eq!(state.heart_kind(), HeartKind::Poisoned);
        state.withered = true;
        assert_eq!(state.heart_kind(), HeartKind::Poisoned);
        state.poisoned = false;
        assert_eq!(state.heart_kind(), HeartKind::Withered);
        assert_eq!(state.absorption_kind(), HeartKind::Withered);
        state.withered = false;
        assert_eq!(state.absorption_kind(), HeartKind::Absorbing);
        state.poisoned = true;
        state.withered = true;
        let base = quads(&input(), 1280, 720, 3.0);
        assert_eq!(quads(&state, 1280, 720, 3.0), base);
    }

    #[test]
    fn regeneration_lifts_one_heart_by_two_pixels() {
        assert_eq!(regeneration_lift(Some(3), 3), 2.0);
        assert_eq!(regeneration_lift(Some(3), 4), 0.0);
        assert_eq!(regeneration_lift(None, 3), 0.0);
        let mut state = input();
        state.regeneration = true;
        let base = quads(&input(), 1280, 720, 3.0);
        assert_eq!(quads(&state, 1280, 720, 3.0), base);
    }

    #[test]
    fn every_heart_variant_has_its_own_atlas_cell() {
        let normal = heart_src(HeartKind::Normal, false, Fill::Full, false).unwrap();
        assert_eq!(normal, HEART_FULL.src());
        assert_eq!(
            heart_src(HeartKind::Normal, true, Fill::Half, true).unwrap(),
            HEART_HARDCORE_HALF_BLINKING.src()
        );
        assert!(heart_src(HeartKind::Poisoned, false, Fill::Empty, false).is_none());
        let mut cells = Vec::new();
        for kind in [
            HeartKind::Poisoned,
            HeartKind::Withered,
            HeartKind::Frozen,
            HeartKind::Absorbing,
        ] {
            for hardcore in [false, true] {
                for filled in [Fill::Full, Fill::Half] {
                    for blinking in [false, true] {
                        cells.push(heart_src(kind, hardcore, filled, blinking).unwrap());
                    }
                }
            }
        }
        assert_eq!(cells.len(), 32);
        for (i, a) in cells.iter().enumerate() {
            assert_eq!(a[1], VARIANT_ROW as f32);
            assert!(cells[i + 1..].iter().all(|b| a[0] != b[0]));
        }
    }

    #[test]
    fn the_atlas_cells_never_overlap() {
        let all = placements();
        assert_eq!(
            all.len(),
            SPRITES.len() + 32 + EFFECTS.len() + crate::v774_server_hud::atlas_sprites().count()
        );
        for (i, a) in all.iter().enumerate() {
            assert!(a.x + a.w <= mako_assets::GUI_ATLAS_SIZE);
            assert!(a.y + a.h <= mako_assets::GUI_ICONS_TOP);
            for b in &all[i + 1..] {
                let apart =
                    a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart, "{} overlaps {}", a.path, b.path);
            }
        }
        assert!(all.iter().any(|p| {
            p.path
                .ends_with("heart/withered_hardcore_half_blinking.png")
        }));
        assert!(
            all.iter()
                .any(|p| p.path.ends_with("mob_effect/wither.png"))
        );
    }

    #[test]
    fn air_bubbles_pop_for_two_ticks_before_a_bubble_is_lost() {
        assert_eq!(air_bubbles(300), (10, 0));
        assert_eq!(air_bubbles(299), (10, 0));
        assert_eq!(air_bubbles(270), (9, 0));
        assert_eq!(air_bubbles(32), (1, 1));
        assert_eq!(air_bubbles(31), (1, 1));
        assert_eq!(air_bubbles(30), (1, 0));
        assert_eq!(air_bubbles(1), (0, 1));
        assert_eq!(air_bubbles(0), (0, 0));
        assert_eq!(air_bubbles(-15), (0, 0));
        assert_eq!(air_pos(WIDTH, HEIGHT, 0), (295.0, 191.0));
        assert_eq!(air_pos(WIDTH, HEIGHT, 9), (223.0, 191.0));
    }

    #[test]
    fn the_air_row_shows_underwater_or_while_air_is_missing() {
        let base = quads(&input(), 1280, 720, 3.0);
        assert!(!air_visible(MAX_AIR_SUPPLY, false));
        assert!(air_visible(MAX_AIR_SUPPLY, true));
        assert!(air_visible(299, false));
        let mut diving = input();
        diving.eyes_in_water = true;
        assert_eq!(quads(&diving, 1280, 720, 3.0) - base, 10);
        // The slots past the last bubble draw the empty sprite, so the row stays ten wide.
        diving.air = 150;
        assert_eq!(quads(&diving, 1280, 720, 3.0) - base, 10);
        diving.air = 31;
        assert_eq!(quads(&diving, 1280, 720, 3.0) - base, 10);
        diving.air = 0;
        assert_eq!(quads(&diving, 1280, 720, 3.0) - base, 10);
        assert_eq!(air_bubbles(150), (5, 0));
        diving.game_mode = 1;
        let mut creative = input();
        creative.game_mode = 1;
        assert_eq!(
            quads(&diving, 1280, 720, 3.0),
            quads(&creative, 1280, 720, 3.0)
        );
    }

    #[test]
    fn the_hunger_effect_swaps_the_food_sprites_without_changing_the_count() {
        let mut hungry = input();
        hungry.hunger = true;
        assert_eq!(
            quads(&hungry, 1280, 720, 3.0),
            quads(&input(), 1280, 720, 3.0)
        );
        assert_ne!(FOOD_FULL_HUNGER.src(), FOOD_FULL.src());
        assert_ne!(FOOD_HALF_HUNGER.src(), FOOD_HALF.src());
        assert_ne!(FOOD_EMPTY_HUNGER.src(), FOOD_EMPTY.src());
    }

    fn effect(name: &str, ambient: bool, duration: i32) -> EffectIcon {
        let (icon, harmful) = effect_icon(name).unwrap();
        EffectIcon {
            icon,
            harmful,
            ambient,
            duration,
            color: crate::v774_effect_colors::effect_color(&format!("minecraft:{name}")),
        }
    }

    #[test]
    fn effects_are_ordered_like_the_real_client() {
        let mut effects = vec![
            effect("night_vision", false, 961),
            effect("strength", false, 5961),
            effect("absorption", false, 1961),
            effect("speed", false, 3961),
            effect("fire_resistance", false, 999_940),
            effect("regeneration", false, 19_961),
            effect("haste", false, 19_961),
            effect("poison", false, -1),
        ];
        order_effects(&mut effects);
        let times: Vec<i32> = effects.iter().map(|e| e.duration).collect();
        assert_eq!(times, [-1, 999_940, 19_961, 19_961, 5961, 3961, 1961, 961]);
        // Same time left: the higher colour first (haste d9c043 over regeneration cd5cab).
        assert!(effects[2].color > effects[3].color);
    }

    #[test]
    fn effect_names_map_to_icons_and_rows() {
        assert_eq!(effect_icon("minecraft:absorption"), Some((0, false)));
        assert_eq!(effect_icon("wither"), Some((39, true)));
        assert_eq!(effect_icon("minecraft:speed").map(|e| e.1), Some(false));
        assert_eq!(effect_icon("minecraft:poison").map(|e| e.1), Some(true));
        assert_eq!(effect_icon("minecraft:glowing").map(|e| e.1), Some(true));
        assert_eq!(effect_icon("minecraft:made_up"), None);
        let mut slots: Vec<_> = EFFECTS.iter().map(|(name, _)| *name).collect();
        let sorted = {
            let mut copy = slots.clone();
            copy.sort_unstable();
            copy
        };
        assert_eq!(slots, sorted);
        slots.dedup();
        assert_eq!(slots.len(), EFFECTS.len());
    }

    #[test]
    fn effects_line_up_from_the_top_right_in_two_rows() {
        let effects = [
            effect("speed", false, 1000),
            effect("poison", false, 1000),
            effect("regeneration", true, 1000),
            effect("hunger", false, 1000),
        ];
        assert_eq!(
            effect_positions(WIDTH, &effects),
            [(402.0, 1.0), (402.0, 27.0), (377.0, 1.0), (377.0, 27.0)]
        );
        assert!(effect_positions(WIDTH, &[]).is_empty());
    }

    #[test]
    fn effect_icons_draw_a_background_and_an_icon_each() {
        let base = quads(&input(), 1280, 720, 3.0);
        let mut state = input();
        state.effects = vec![
            effect("speed", false, -1),
            effect("night_vision", true, 50),
            effect("wither", false, 400),
        ];
        assert_eq!(quads(&state, 1280, 720, 3.0) - base, 6);
        state.game_mode = 1;
        let mut creative = input();
        creative.game_mode = 1;
        assert_eq!(
            quads(&state, 1280, 720, 3.0) - quads(&creative, 1280, 720, 3.0),
            6
        );
    }

    #[test]
    fn ending_effects_follow_the_measured_cosine() {
        assert_eq!(effect_alpha(-1, false), 1.0);
        assert_eq!(effect_alpha(201, false), 1.0);
        assert_eq!(effect_alpha(96, true), 1.0);
        // Real frames: 0.57 at 150 and 140 ticks left, 0.42 at 144, about 0.5 at 199.
        assert!((effect_alpha(150, false) - 0.5625).abs() < 1e-3);
        assert!((effect_alpha(144, false) - 0.4434).abs() < 1e-3);
        assert!((effect_alpha(199, false) - 0.501).abs() < 2e-3);
        // The last half second fades out through zero.
        assert!(effect_alpha(5, false) <= 0.1);
        assert!((0..=200).all(|d| (0.0..=1.0).contains(&effect_alpha(d, false))));
    }

    #[test]
    fn item_colors_are_stable_distinct_and_visible() {
        assert_eq!(color_of(b"minecraft:stone"), color_of(b"minecraft:stone"));
        assert_ne!(color_of(b"minecraft:stone"), color_of(b"minecraft:dirt"));
        assert_ne!(
            color_of(b"minecraft:stone"),
            color_of(b"minecraft:snowball")
        );
        for name in [
            b"minecraft:stone".as_slice(),
            b"minecraft:dirt",
            b"minecraft:grass_block",
            b"minecraft:snowball",
        ] {
            let color = color_of(name);
            for shift in [0_u32, 8, 16] {
                let channel = (color >> shift) & 0xff;
                assert!(
                    (0x40..=0xbf).contains(&channel),
                    "channel {channel:#x} of {color:#x} stays mid-range"
                );
            }
        }
    }

    #[test]
    fn icons_resolve_names_from_the_network_then_the_items_report() {
        let report = br#"{"minecraft:stone": {}, "minecraft:dirt": {}, "minecraft:snowball": {}}"#;
        let items = ItemRegistry::from_items_report(report.as_slice()).unwrap();
        let mut inventory = InventoryState::default();
        inventory.player_slots[MENU_HOTBAR_FIRST] = Slot {
            count: 5,
            item_id: 1,
            added: Vec::new(),
            removed: Vec::new(),
        };
        inventory.player_slots[MENU_HOTBAR_FIRST + 1] = Slot {
            count: 2,
            item_id: 99,
            added: Vec::new(),
            removed: Vec::new(),
        };
        let empty = RegistryLookups::empty();
        let icons = menu_icons(&inventory, &empty, &items, &mut |_: &str| None);
        assert_eq!(
            icons[MENU_HOTBAR_FIRST].rgb,
            color_of(b"minecraft:snowball"),
            "ids index the alphabetically ordered items report"
        );
        assert_eq!(icons[MENU_HOTBAR_FIRST].count, 5);
        assert_eq!(
            icons[MENU_HOTBAR_FIRST + 1].rgb,
            color_of(&99_i32.to_le_bytes()),
            "unknown ids fall back to a numeric hash"
        );
        assert!(icons[MENU_MAIN_FIRST].is_empty());
        let slot = slot_icon(
            &inventory.player_slots[MENU_HOTBAR_FIRST],
            &empty,
            &items,
            &mut |_: &str| None,
        );
        assert_eq!(slot, icons[MENU_HOTBAR_FIRST]);
        assert_eq!(
            slot_icon(&Slot::empty(), &empty, &items, &mut |_: &str| None),
            SlotIcon::EMPTY
        );
    }

    #[test]
    fn resolved_icons_carry_their_atlas_slot_and_unknown_ids_stay_squares() {
        let report = br#"{"minecraft:stone": {}, "minecraft:dirt": {}}"#;
        let items = ItemRegistry::from_items_report(report.as_slice()).unwrap();
        let empty = RegistryLookups::empty();
        let mut asked = Vec::new();
        let mut resolve = |name: &str| {
            asked.push(name.to_string());
            Some(7)
        };
        let known = item_icon(0, 3, &empty, &items, &mut resolve);
        assert_eq!(known.slot, Some(7));
        assert_eq!(known.count, 3);
        let unknown = item_icon(50, 1, &empty, &items, &mut resolve);
        assert_eq!(unknown.slot, None);
        assert_eq!(unknown.rgb, color_of(&50_i32.to_le_bytes()));
        assert_eq!(asked, vec!["minecraft:dirt".to_string()]);
    }

    #[test]
    fn a_patterned_banner_asks_for_its_own_icon_key() {
        let mut lookups = RegistryLookups::empty();
        lookups.set_names(
            "minecraft:item",
            &["minecraft:air".into(), "minecraft:red_banner".into()],
        );
        lookups.set_names(
            "minecraft:banner_pattern",
            &["minecraft:base".into(), "minecraft:stripe_top".into()],
        );
        let items = ItemRegistry::empty();
        let mut banner = Slot {
            item_id: 1,
            count: 1,
            added: vec![DataComponent::BannerPatterns(vec![BannerPatternLayer {
                pattern: RegistryHolder::Registry(1),
                color: 11,
            }])],
            ..Slot::default()
        };
        let asked = std::cell::RefCell::new(Vec::new());
        let mut resolve = |name: &str| {
            asked.borrow_mut().push(name.to_string());
            Some(3)
        };
        let icon = slot_icon(&banner, &lookups, &items, &mut resolve);
        assert_eq!(icon.slot, Some(3));
        // A plain banner asks for its bare flag.
        banner.added.clear();
        let _ = slot_icon(&banner, &lookups, &items, &mut resolve);
        assert_eq!(
            *asked.borrow(),
            [
                "minecraft:red_banner|stripe_top:11",
                "minecraft:red_banner|"
            ]
        );
    }

    #[test]
    fn filled_hotbar_slots_draw_icons_and_counts() {
        let base = quads(&input(), 1280, 720, 3.0);
        let mut filled = input();
        filled.hotbar[0] = SlotIcon {
            rgb: 0x808080,
            count: 1,
            slot: None,
            glint: false,
            bar: None,
            cooldown: 0,
        };
        assert_eq!(
            quads(&filled, 1280, 720, 3.0) - base,
            1,
            "a single-item stack draws only the icon"
        );
        filled.hotbar[1] = SlotIcon {
            rgb: 0x804020,
            count: 37,
            slot: None,
            glint: false,
            bar: None,
            cooldown: 0,
        };
        let delta = quads(&filled, 1280, 720, 3.0) - base;
        assert!(
            delta >= 3,
            "a 37-count stack adds the icon and two shadowed digit glyphs, got {delta}"
        );
    }

    #[test]
    fn inventory_slot_rectangles_match_the_vanilla_layout() {
        let origin = inventory_origin(427.0, 240.0);
        assert_eq!(origin, (125.0, 37.0));
        assert_eq!(inventory_slot_rect(origin, 9), Some((132.0, 120.0)));
        assert_eq!(inventory_slot_rect(origin, 17), Some((276.0, 120.0)));
        assert_eq!(inventory_slot_rect(origin, 35), Some((276.0, 156.0)));
        assert_eq!(inventory_slot_rect(origin, 36), Some((132.0, 178.0)));
        assert_eq!(inventory_slot_rect(origin, 44), Some((276.0, 178.0)));
        assert_eq!(inventory_slot_rect(origin, 0), Some((278.0, 64.0)));
        assert_eq!(inventory_slot_rect(origin, 1), Some((222.0, 54.0)));
        assert_eq!(inventory_slot_rect(origin, 2), Some((240.0, 54.0)));
        assert_eq!(inventory_slot_rect(origin, 3), Some((222.0, 72.0)));
        assert_eq!(inventory_slot_rect(origin, 4), Some((240.0, 72.0)));
        assert_eq!(inventory_slot_rect(origin, 5), Some((132.0, 44.0)));
        assert_eq!(inventory_slot_rect(origin, 8), Some((132.0, 98.0)));
        assert_eq!(inventory_slot_rect(origin, 45), Some((201.0, 98.0)));
    }

    #[test]
    fn the_crafting_grid_and_result_are_hit_in_the_player_inventory() {
        let origin = inventory_origin(WIDTH, HEIGHT);
        for menu in MENU_RESULT..MENU_GRID_END {
            let Some((x, y)) = inventory_slot_rect(origin, menu) else {
                panic!("menu {menu} has no rectangle");
            };
            assert_eq!(
                inventory_slot_at((x + 1.0, y + 1.0), WIDTH, HEIGHT),
                Some(menu as i16)
            );
            assert_eq!(
                inventory_slot_at((x + INV_CELL - 1.0, y + INV_CELL - 1.0), WIDTH, HEIGHT),
                Some(menu as i16)
            );
        }
        let arrow = (origin.0 + INV_ARROW_X + 6.0, origin.1 + INV_ARROW_Y + 7.0);
        assert_eq!(inventory_slot_at(arrow, WIDTH, HEIGHT), None);
    }

    #[test]
    fn inventory_hit_testing_inverts_the_layout() {
        let origin = inventory_origin(WIDTH, HEIGHT);
        for menu in MENU_MAIN_FIRST..MENU_HOTBAR_END {
            let Some((x, y)) = inventory_slot_rect(origin, menu) else {
                panic!("menu {menu} has no rectangle");
            };
            assert_eq!(
                inventory_slot_at((x + 1.0, y + 1.0), WIDTH, HEIGHT),
                Some(menu as i16)
            );
            assert_eq!(
                inventory_slot_at((x + INV_CELL - 1.0, y + INV_CELL - 1.0), WIDTH, HEIGHT),
                Some(menu as i16)
            );
        }
        assert_eq!(
            inventory_slot_at((origin.0 + INV_CELLS_X, origin.1 + 139.0), WIDTH, HEIGHT),
            None,
            "the gap between the main grid and the hotbar hits nothing"
        );
        assert_eq!(
            inventory_slot_at(
                (origin.0 + INV_CELLS_X, origin.1 + INV_MAIN_Y - 1.0),
                WIDTH,
                HEIGHT
            ),
            None
        );
        assert_eq!(
            inventory_slot_at((origin.0 - 1.0, origin.1 + INV_MAIN_Y), WIDTH, HEIGHT),
            None
        );
        assert_eq!(
            inventory_slot_at(
                (
                    origin.0 + INV_CELLS_X + INV_CELL * 9.0,
                    origin.1 + INV_MAIN_Y
                ),
                WIDTH,
                HEIGHT
            ),
            None
        );
    }

    #[test]
    fn the_inventory_overlay_draws_cells_items_counts_and_the_cursor_stack() {
        let mut icons = [SlotIcon::EMPTY; PLAYER_MENU_SLOTS];
        icons[MENU_HOTBAR_FIRST] = SlotIcon {
            rgb: 0x808080,
            count: 64,
            slot: None,
            glint: false,
            bar: None,
            cooldown: 0,
        };
        icons[MENU_MAIN_FIRST + 11] = SlotIcon {
            rgb: 0x4080c0,
            count: 1,
            slot: None,
            glint: false,
            bar: None,
            cooldown: 0,
        };
        let cursor = SlotIcon {
            rgb: 0x909090,
            count: 3,
            slot: None,
            glint: false,
            bar: None,
            cooldown: 0,
        };
        let mut ui = Ui::new();
        ui.begin(1280, 720, 3.0);
        let (width, height) = ui.size();
        let origin = inventory_origin(width, height);
        let Some((hx, hy)) = inventory_slot_rect(origin, MENU_MAIN_FIRST) else {
            panic!("menu slot 9 has no rectangle");
        };
        draw_inventory(
            &mut ui,
            &icons,
            cursor,
            (hx + 4.0, hy + 4.0),
            Backdrop::plain(WIDTH),
        );
        let quads = ui.vertex_count() / 4;
        let cells = (MENU_GRID_END + MENU_HOTBAR_END - MENU_MAIN_FIRST + 5) * 2;
        let arrow = 4;
        let panel = 2;
        let hover = 1;
        let counted = 1 + 4;
        let single = 1;
        let carried = 1 + 2;
        assert_eq!(
            quads,
            panel + cells + arrow + hover + counted + single + carried
        );
        let mut empty_cursor = Ui::new();
        empty_cursor.begin(1280, 720, 3.0);
        draw_inventory(
            &mut empty_cursor,
            &icons,
            SlotIcon::EMPTY,
            (0.0, 0.0),
            Backdrop::plain(WIDTH),
        );
        assert_eq!(
            empty_cursor.vertex_count() / 4,
            panel + cells + arrow + counted + single,
            "an empty cursor and a miss hover draw nothing extra"
        );
    }
}
