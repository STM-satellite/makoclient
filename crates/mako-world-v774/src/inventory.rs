use mako_protocol::v774::entities::clientbound::{CloseContainer, OpenScreen};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::slot::clientbound::{
    ContainerSetContent, ContainerSetData, ContainerSetSlot, Cooldown, SetCursorItem,
    SetPlayerInventory,
};
use mako_protocol::v774::slot::{MAX_CONTAINER_SLOTS, Slot};
use rustc_hash::FxHashMap;

use crate::menus::MenuKind;
use crate::registry::{ItemRegistry, RegistryLookups};

pub const PLAYER_MENU_SLOTS: usize = 46;
/// The menu type of a crafting table in the `minecraft:menu` registry.
pub const MENU_CRAFTING: i32 = 12;
/// Slots of a crafting table menu: result, 3x3 grid, then the player's 36 storage slots.
pub const CRAFTING_TABLE_SLOTS: usize = 46;
/// Menu slots before the player's storage in a crafting table menu.
pub const CRAFTING_TABLE_CRAFT_SLOTS: usize = 10;

const HOTBAR_START: usize = 36;
const OFFHAND_SLOT: usize = 45;
const MENU_FIRST_STORAGE: i16 = 5;
const MENU_MAIN_FIRST: usize = 9;
const CLICK_OUTSIDE: i16 = -999;

pub const CLICK_LEFT: i8 = 0;
pub const CLICK_RIGHT: i8 = 1;
pub const DEFAULT_MAX_STACK: i32 = 64;

pub const fn player_inventory_slot_to_menu_index(slot: i32) -> Option<usize> {
    match slot {
        0..=8 => Some(HOTBAR_START + slot as usize),
        9..=35 => Some(slot as usize),
        36..=39 => Some(8 - (slot - 36) as usize),
        40 => Some(OFFHAND_SLOT),
        _ => None,
    }
}

pub fn menu_index_to_player_inventory_slot(menu: usize) -> Option<i32> {
    match menu {
        36..=44 => Some((menu - HOTBAR_START) as i32),
        9..=35 => Some(menu as i32),
        5..=8 => Some(36 + (8 - menu) as i32),
        OFFHAND_SLOT => Some(40),
        _ => None,
    }
}

pub fn max_stack_size(items: &ItemRegistry, item_id: i32) -> i32 {
    match u16::try_from(item_id).ok().and_then(|i| items.item(i)) {
        Some(entry) => entry.max_stack_size,
        None => DEFAULT_MAX_STACK,
    }
}

fn player_fill_order() -> impl Iterator<Item = usize> {
    (HOTBAR_START..PLAYER_MENU_SLOTS - 1).chain(9..HOTBAR_START)
}

static EMPTY_SLOT: Slot = Slot::empty();

fn is_shulker_box(stack: &Slot, items: &ItemRegistry) -> bool {
    !stack.is_empty()
        && u16::try_from(stack.item_id)
            .ok()
            .and_then(|id| items.name(id))
            .is_some_and(|name| name.ends_with("shulker_box"))
}

pub fn same_kind(a: &Slot, b: &Slot) -> bool {
    a.item_id == b.item_id && a.added == b.added && a.removed == b.removed
}

fn empty_when_zero(slot: &mut Slot) {
    if slot.count <= 0 {
        *slot = Slot::empty();
    }
}

pub fn click_left(mut slot: Slot, mut cursor: Slot, items: &ItemRegistry) -> (Slot, Slot) {
    if cursor.is_empty() {
        return (Slot::empty(), slot);
    }
    if slot.is_empty() {
        return (cursor, Slot::empty());
    }
    if same_kind(&slot, &cursor) {
        let max = max_stack_size(items, slot.item_id);
        if slot.count < max {
            let moved = cursor.count.min(max - slot.count);
            slot.count += moved;
            cursor.count -= moved;
            empty_when_zero(&mut cursor);
        }
        return (slot, cursor);
    }
    (cursor, slot)
}

pub fn click_right(mut slot: Slot, mut cursor: Slot, items: &ItemRegistry) -> (Slot, Slot) {
    if cursor.is_empty() {
        if slot.is_empty() {
            return (slot, cursor);
        }
        let taken = (slot.count + 1) / 2;
        cursor = slot.clone();
        cursor.count = taken;
        slot.count -= taken;
        empty_when_zero(&mut slot);
        return (slot, cursor);
    }
    if slot.is_empty() {
        slot = cursor.clone();
        slot.count = 1;
        cursor.count -= 1;
        empty_when_zero(&mut cursor);
        return (slot, cursor);
    }
    if same_kind(&slot, &cursor) && slot.count < max_stack_size(items, slot.item_id) {
        slot.count += 1;
        cursor.count -= 1;
        empty_when_zero(&mut cursor);
    } else if !same_kind(&slot, &cursor) {
        // A different item under the cursor swaps with the slot, like a left click
        // (real client, oracle scenario c01_axe_and_mirror).
        std::mem::swap(&mut slot, &mut cursor);
    }
    (slot, cursor)
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpenContainer {
    pub id: i32,
    pub kind: i32,
    pub title: Nbt,
    pub state_id: i32,
    pub slots: Vec<Slot>,
    pub properties: FxHashMap<i16, i16>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InventoryState {
    pub player_slots: Vec<Slot>,
    pub player_state_id: i32,
    pub cursor: Slot,
    /// The integrated server's. The client's selected slot is its player's, and this stays 0 there.
    pub held_slot: u8,
    pub open_container: Option<OpenContainer>,
    pub cooldowns: FxHashMap<String, i32>,
    /// Item ids the furnace smelts (the server's `furnace_input` property set), sorted.
    pub furnace_inputs: Vec<i32>,
    /// The trades of the open villager or trader screen and the one selected.
    pub trades: Vec<mako_protocol::v774::slot::clientbound::TradeOffer>,
    pub selected_trade: Option<usize>,
    /// The menu slot and index of the bundle stack the wheel picked.
    pub bundle_selected: Option<(i16, usize)>,
    /// The menu slot of the bundle the pointer is on.
    pub bundle_hover: Option<i16>,
    /// The player menu as the creative screen last told the server.
    pub creative_sent: Vec<Slot>,
}

impl Default for InventoryState {
    fn default() -> Self {
        Self {
            player_slots: vec![Slot::empty(); PLAYER_MENU_SLOTS],
            player_state_id: 0,
            cursor: Slot::empty(),
            held_slot: 0,
            open_container: None,
            cooldowns: FxHashMap::default(),
            furnace_inputs: Vec::new(),
            trades: Vec::new(),
            selected_trade: None,
            bundle_selected: None,
            bundle_hover: None,
            creative_sent: vec![Slot::empty(); PLAYER_MENU_SLOTS],
        }
    }
}

impl InventoryState {
    /// The player menu slots that differ from what the creative screen last
    /// told the server, in slot order; after this they count as told.
    pub fn creative_changes(&mut self) -> Vec<(i16, Slot)> {
        let mut out = Vec::new();
        for (menu, (now, sent)) in self
            .player_slots
            .iter()
            .zip(self.creative_sent.iter_mut())
            .enumerate()
        {
            if now != sent {
                sent.clone_from(now);
                out.push((menu as i16, now.clone()));
            }
        }
        out
    }

    /// A new player entity (join, respawn): nothing on the cursor, nothing told.
    pub fn new_player(&mut self) {
        self.cursor = Slot::empty();
        self.creative_sent.fill(Slot::empty());
    }

    /// Keeps the item sets the menus' shift-click rules use from a recipe update.
    pub fn set_property_sets(&mut self, sets: &[mako_protocol::v774::containers::PropertySet]) {
        if let Some(set) = sets
            .iter()
            .find(|set| set.name == "minecraft:furnace_input")
        {
            self.furnace_inputs = set.items.clone();
            self.furnace_inputs.sort_unstable();
        }
    }

    pub fn open_screen(&mut self, p: &OpenScreen) {
        self.trades.clear();
        self.selected_trade = None;
        self.open_container = Some(OpenContainer {
            id: p.container_id,
            kind: p.kind,
            title: p.title.clone(),
            state_id: 0,
            slots: Vec::new(),
            properties: FxHashMap::default(),
        });
    }

    /// The trade list the server sent for the open screen.
    pub fn set_trades(&mut self, p: &mako_protocol::v774::slot::clientbound::MerchantOffers) {
        if self
            .open_container
            .as_ref()
            .is_some_and(|open| open.id == p.container_id)
        {
            self.trades.clone_from(&p.offers);
            self.selected_trade = None;
        }
    }

    pub fn close_container(&mut self, p: &CloseContainer) -> bool {
        if let Some(open) = &self.open_container
            && (p.container_id == 0 || open.id == p.container_id)
        {
            self.open_container = None;
            self.trades.clear();
            self.selected_trade = None;
            return true;
        }
        false
    }

    pub fn apply_content(&mut self, p: &ContainerSetContent) -> bool {
        self.bundle_selected = None;
        if p.container_id == 0 {
            self.player_state_id = p.state_id;
            for (dst, src) in self.player_slots.iter_mut().zip(p.items.iter()) {
                *dst = src.clone();
            }
            for dst in self.player_slots.iter_mut().skip(p.items.len()) {
                *dst = Slot::empty();
            }
            self.cursor = p.carried_item.clone();
            return true;
        }
        if let Some(open) = &mut self.open_container
            && open.id == p.container_id
        {
            open.state_id = p.state_id;
            open.slots = p.items.clone();
            self.cursor = p.carried_item.clone();
            if let Some(storage) = self.open_storage() {
                for index in storage {
                    self.mirror_player_slot(index);
                }
            }
            return true;
        }
        false
    }

    pub fn apply_slot(&mut self, p: &ContainerSetSlot) -> bool {
        if p.container_id >= 0 {
            self.unpick(p.slot);
        }
        if p.container_id == -1 {
            self.cursor = p.item.clone();
            return true;
        }
        if p.container_id == -2 {
            let Some(idx) = player_inventory_slot_to_menu_index(i32::from(p.slot)) else {
                return false;
            };
            self.player_slots[idx] = p.item.clone();
            return true;
        }
        if p.container_id == 0 {
            let Some(idx) = usize::try_from(p.slot)
                .ok()
                .filter(|&i| i < self.player_slots.len())
            else {
                return false;
            };
            self.player_state_id = p.state_id;
            self.player_slots[idx] = p.item.clone();
            return true;
        }
        if let Some(open) = &mut self.open_container
            && open.id == p.container_id
        {
            let Some(idx) = usize::try_from(p.slot)
                .ok()
                .filter(|&i| i < MAX_CONTAINER_SLOTS)
            else {
                return false;
            };
            if idx >= open.slots.len() {
                open.slots.resize(idx + 1, Slot::empty());
            }
            open.state_id = p.state_id;
            open.slots[idx] = p.item.clone();
            self.mirror_player_slot(idx);
            return true;
        }
        false
    }

    /// The menu slots of the open container that show the player's storage.
    fn open_storage(&self) -> Option<std::ops::Range<usize>> {
        let open = self.open_container.as_ref()?;
        MenuKind::from_id(open.kind)?.player_storage()
    }

    /// Every container menu shares the player's storage slots: menu slot
    /// `start + i` is player menu slot `9 + i`.
    fn mirror_player_slot(&mut self, index: usize) {
        let Some(storage) = self.open_storage().filter(|range| range.contains(&index)) else {
            return;
        };
        if let Some(slot) = self
            .open_container
            .as_ref()
            .and_then(|open| open.slots.get(index))
        {
            self.player_slots[MENU_MAIN_FIRST + index - storage.start] = slot.clone();
        }
    }

    /// A stack the server sends anew has nothing picked in it.
    fn unpick(&mut self, menu: i16) {
        if self.bundle_selected.is_some_and(|(at, _)| at == menu) {
            self.bundle_selected = None;
        }
    }

    pub fn apply_data(&mut self, p: &ContainerSetData) -> bool {
        if let Some(open) = &mut self.open_container
            && open.id == p.container_id
        {
            open.properties.insert(p.property, p.value);
            return true;
        }
        false
    }

    pub fn apply_cursor(&mut self, p: &SetCursorItem) {
        self.cursor = p.item.clone();
    }

    pub fn apply_player_inventory(&mut self, p: &SetPlayerInventory) -> bool {
        let Some(idx) = player_inventory_slot_to_menu_index(p.slot) else {
            return false;
        };
        if let Ok(menu) = i16::try_from(idx) {
            self.unpick(menu);
        }
        self.player_slots[idx] = p.item.clone();
        true
    }

    pub fn set_held_slot(&mut self, slot: i32) -> bool {
        if (0..=8).contains(&slot) {
            self.held_slot = slot as u8;
            return true;
        }
        false
    }

    pub fn held_item(&self) -> &Slot {
        self.hotbar_item(i16::from(self.held_slot))
    }

    pub fn hotbar_item(&self, slot: i16) -> &Slot {
        &self.player_slots[HOTBAR_START + slot.clamp(0, 8) as usize]
    }

    pub fn held_item_name<'a>(&self, lookups: &'a RegistryLookups) -> Option<&'a str> {
        let held = self.held_item();
        if held.is_empty() {
            return None;
        }
        lookups.item_name(held.item_id)
    }

    pub fn item_name<'a>(
        &self,
        lookups: &'a RegistryLookups,
        menu_index: usize,
    ) -> Option<&'a str> {
        let slot = self.player_slots.get(menu_index)?;
        if slot.is_empty() {
            return None;
        }
        lookups.item_name(slot.item_id)
    }

    pub fn offhand_item(&self) -> &Slot {
        &self.player_slots[OFFHAND_SLOT]
    }

    pub fn bump_state_id(&mut self) {
        self.player_state_id = self.player_state_id.wrapping_add(1);
    }

    pub fn click(&mut self, menu_slot: i16, button: i8, items: &ItemRegistry) -> bool {
        if !(MENU_FIRST_STORAGE..PLAYER_MENU_SLOTS as i16).contains(&menu_slot) {
            return false;
        }
        let index = usize::from(menu_slot as u16);
        if self.player_slots[index].is_empty() && self.cursor.is_empty() {
            return false;
        }
        let (slot, cursor) = match button {
            CLICK_LEFT => click_left(self.player_slots[index].clone(), self.cursor.clone(), items),
            CLICK_RIGHT => {
                click_right(self.player_slots[index].clone(), self.cursor.clone(), items)
            }
            _ => return false,
        };
        let changed = slot != self.player_slots[index] || cursor != self.cursor;
        self.player_slots[index] = slot;
        self.cursor = cursor;
        changed
    }

    pub fn fill(&mut self, item_id: i32, mut count: i32, items: &ItemRegistry) -> Vec<usize> {
        let mut changed = Vec::new();
        if count <= 0 {
            return changed;
        }
        let max = max_stack_size(items, item_id);
        for idx in player_fill_order() {
            if count == 0 {
                break;
            }
            let slot = &mut self.player_slots[idx];
            if slot.is_empty()
                || slot.item_id != item_id
                || !slot.added.is_empty()
                || !slot.removed.is_empty()
                || slot.count >= max
            {
                continue;
            }
            let taken = (max - slot.count).min(count);
            slot.count += taken;
            count -= taken;
            changed.push(idx);
        }
        for idx in player_fill_order() {
            if count == 0 {
                break;
            }
            let slot = &mut self.player_slots[idx];
            if !slot.is_empty() {
                continue;
            }
            let taken = max.min(count);
            *slot = Slot {
                count: taken,
                item_id,
                added: Vec::new(),
                removed: Vec::new(),
            };
            count -= taken;
            changed.push(idx);
        }
        changed
    }

    /// Puts `stack` into the player's inventory like a pickup: onto matching
    /// stacks first, then into empty slots, hotbar before main inventory.
    /// Returns the changed menu slots and what did not fit.
    pub fn insert_stack(&mut self, mut stack: Slot, items: &ItemRegistry) -> (Vec<usize>, Slot) {
        let mut changed = Vec::new();
        if stack.is_empty() {
            return (changed, Slot::empty());
        }
        let max = max_stack_size(items, stack.item_id);
        for idx in player_fill_order() {
            if stack.is_empty() {
                break;
            }
            let slot = &mut self.player_slots[idx];
            if slot.is_empty() || !same_kind(slot, &stack) || slot.count >= max {
                continue;
            }
            let taken = (max - slot.count).min(stack.count);
            slot.count += taken;
            stack.count -= taken;
            changed.push(idx);
        }
        for idx in player_fill_order() {
            if stack.is_empty() {
                break;
            }
            let slot = &mut self.player_slots[idx];
            if !slot.is_empty() {
                continue;
            }
            let taken = max.min(stack.count);
            *slot = Slot {
                count: taken,
                ..stack.clone()
            };
            stack.count -= taken;
            changed.push(idx);
        }
        if stack.is_empty() {
            stack = Slot::empty();
        }
        (changed, stack)
    }

    /// The kind of the open container menu, if the registry id is known.
    pub fn open_kind(&self) -> Option<MenuKind> {
        MenuKind::from_id(self.open_container.as_ref()?.kind)
    }

    /// The stack in `menu` slot of the open container. The player's storage
    /// is read from the inventory, so it is current before the menu content arrives.
    pub fn menu_slot(&self, menu: usize) -> Option<&Slot> {
        let open = self.open_container.as_ref()?;
        let kind = MenuKind::from_id(open.kind)?;
        if menu >= kind.total_slots() {
            return None;
        }
        if let Some(storage) = kind.player_storage().filter(|range| range.contains(&menu)) {
            return self
                .player_slots
                .get(MENU_MAIN_FIRST + menu - storage.start);
        }
        Some(open.slots.get(menu).unwrap_or(&EMPTY_SLOT))
    }

    pub(crate) fn set_menu_slot(&mut self, menu: usize, stack: Slot) {
        let Some(open) = self.open_container.as_mut() else {
            return;
        };
        let Some(kind) = MenuKind::from_id(open.kind) else {
            return;
        };
        if open.slots.len() < kind.total_slots() {
            open.slots.resize(kind.total_slots(), Slot::empty());
        }
        if let Some(storage) = kind.player_storage().filter(|range| range.contains(&menu)) {
            self.player_slots[MENU_MAIN_FIRST + menu - storage.start] = stack.clone();
        }
        open.slots[menu] = stack;
    }

    /// Whether a click on `menu` can be applied before the server answers:
    /// the player's storage always, block slots only in plain storage menus.
    fn predictable(&self, kind: MenuKind, menu: usize, items: &ItemRegistry) -> bool {
        if kind
            .player_storage()
            .is_some_and(|range| range.contains(&menu))
        {
            return true;
        }
        if !kind.is_storage() || menu >= kind.container_slots() {
            return false;
        }
        kind != MenuKind::ShulkerBox
            || ![&self.cursor, self.menu_slot(menu).unwrap_or(&EMPTY_SLOT)]
                .into_iter()
                .any(|stack| is_shulker_box(stack, items))
    }

    /// A left or right click on `menu` of the open container, applied at
    /// once when the outcome is certain. Returns the changed menu slots, or
    /// `None` when the click waits for the server.
    pub fn container_click(
        &mut self,
        menu: i16,
        button: i8,
        items: &ItemRegistry,
    ) -> Option<Vec<i16>> {
        if menu == CLICK_OUTSIDE {
            match button {
                CLICK_LEFT => self.cursor = Slot::empty(),
                CLICK_RIGHT => {
                    self.cursor.count -= 1;
                    empty_when_zero(&mut self.cursor);
                }
                _ => return None,
            }
            return Some(Vec::new());
        }
        let kind = self.open_kind()?;
        let index = usize::try_from(menu).ok()?;
        if !self.predictable(kind, index, items) {
            return None;
        }
        let slot = self.menu_slot(index)?.clone();
        let (slot_after, cursor) = match button {
            CLICK_LEFT => click_left(slot.clone(), self.cursor.clone(), items),
            CLICK_RIGHT => click_right(slot.clone(), self.cursor.clone(), items),
            _ => return None,
        };
        self.cursor = cursor;
        if slot_after == slot {
            return Some(Vec::new());
        }
        self.set_menu_slot(index, slot_after);
        Some(vec![menu])
    }

    /// A shift click in a plain storage menu: the stack moves between the
    /// block and the player's storage, onto matching stacks first, then into
    /// one empty slot. Block stacks fill the inventory from its last slot.
    pub fn container_quick_move(&mut self, menu: i16, items: &ItemRegistry) -> Option<Vec<i16>> {
        let kind = self.open_kind()?;
        let index = usize::try_from(menu).ok()?;
        let storage = kind.player_storage()?;
        if !kind.is_storage() || index >= storage.end {
            return None;
        }
        let stack = self.menu_slot(index)?.clone();
        if stack.is_empty() {
            return Some(Vec::new());
        }
        if kind == MenuKind::ShulkerBox && is_shulker_box(&stack, items) {
            return None;
        }
        let (targets, reverse) = if index < storage.start {
            (storage, true)
        } else {
            (0..kind.container_slots(), false)
        };
        let mut changed = Vec::new();
        let rest = self.move_into(stack, targets, reverse, items, &mut changed);
        if !changed.is_empty() {
            self.set_menu_slot(index, rest);
            changed.push(menu);
        }
        Some(changed)
    }

    fn move_into(
        &mut self,
        mut stack: Slot,
        targets: std::ops::Range<usize>,
        reverse: bool,
        items: &ItemRegistry,
        changed: &mut Vec<i16>,
    ) -> Slot {
        let max = max_stack_size(items, stack.item_id);
        let order = |range: std::ops::Range<usize>| -> Box<dyn Iterator<Item = usize>> {
            if reverse {
                Box::new(range.rev())
            } else {
                Box::new(range)
            }
        };
        if max > 1 {
            for target in order(targets.clone()) {
                if stack.is_empty() {
                    break;
                }
                let Some(held) = self.menu_slot(target).cloned() else {
                    continue;
                };
                if held.is_empty() || !same_kind(&held, &stack) || held.count >= max {
                    continue;
                }
                let moved = (max - held.count).min(stack.count);
                stack.count -= moved;
                self.set_menu_slot(
                    target,
                    Slot {
                        count: held.count + moved,
                        ..held
                    },
                );
                changed.push(target as i16);
            }
        }
        if !stack.is_empty() {
            for target in order(targets) {
                if !self.menu_slot(target).is_some_and(Slot::is_empty) {
                    continue;
                }
                let moved = stack.count.min(max);
                self.set_menu_slot(
                    target,
                    Slot {
                        count: moved,
                        ..stack.clone()
                    },
                );
                stack.count -= moved;
                changed.push(target as i16);
                break;
            }
        }
        empty_when_zero(&mut stack);
        stack
    }

    pub fn apply_cooldown(&mut self, p: &Cooldown) {
        if p.cooldown_ticks <= 0 {
            self.cooldowns.remove(&p.cooldown_group);
        } else {
            self.cooldowns
                .insert(p.cooldown_group.clone(), p.cooldown_ticks);
        }
    }

    pub fn tick_cooldowns(&mut self) {
        self.cooldowns.retain(|_, ticks| {
            *ticks -= 1;
            *ticks > 0
        });
    }

    pub fn cooldown(&self, group: &str) -> i32 {
        self.cooldowns.get(group).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Dimension, World};

    fn item(id: i32, count: i32) -> Slot {
        Slot {
            count,
            item_id: id,
            added: Vec::new(),
            removed: Vec::new(),
        }
    }

    const MENU_MAIN_FIRST: i16 = 9;
    const MENU_HOTBAR_FIRST: i16 = 36;

    fn items() -> ItemRegistry {
        ItemRegistry::from_items_report(
            br#"{
                "minecraft:end_crystal": {"components": {"minecraft:max_stack_size": 1}},
                "minecraft:stone": {},
                "minecraft:snowball": {"components": {"minecraft:max_stack_size": 16}}
            }"#,
        )
        .unwrap()
    }

    #[test]
    fn menu_index_mapping_is_the_inverse() {
        for player_slot in 0..=40 {
            let menu = player_inventory_slot_to_menu_index(player_slot).unwrap();
            assert_eq!(menu_index_to_player_inventory_slot(menu), Some(player_slot));
        }
        assert_eq!(menu_index_to_player_inventory_slot(0), None);
        assert_eq!(menu_index_to_player_inventory_slot(4), None);
        assert_eq!(menu_index_to_player_inventory_slot(46), None);
    }

    #[test]
    fn left_click_picks_up_places_and_swaps_whole_stacks() {
        let registry = items();
        let stone = registry.index("minecraft:stone").unwrap() as i32;
        let dirt = stone + 1;
        let mut inv = InventoryState::default();

        inv.player_slots[MENU_HOTBAR_FIRST as usize] = item(stone, 32);
        assert!(
            !inv.click(4, CLICK_LEFT, &registry),
            "crafting grid is off limits"
        );
        assert!(!inv.click(46, CLICK_LEFT, &registry));
        assert!(!inv.click(-1, CLICK_LEFT, &registry));
        assert!(
            !inv.click(MENU_HOTBAR_FIRST, 2, &registry),
            "mode buttons only"
        );
        assert!(!inv.click(20, CLICK_LEFT, &registry), "both stacks empty");

        assert!(inv.click(MENU_HOTBAR_FIRST, CLICK_LEFT, &registry));
        assert!(inv.player_slots[MENU_HOTBAR_FIRST as usize].is_empty());
        assert_eq!(inv.cursor, item(stone, 32));

        assert!(inv.click(MENU_HOTBAR_FIRST, CLICK_LEFT, &registry));
        assert_eq!(
            inv.player_slots[MENU_HOTBAR_FIRST as usize],
            item(stone, 32)
        );
        assert!(inv.cursor.is_empty());

        inv.player_slots[MENU_MAIN_FIRST as usize] = item(dirt, 7);
        assert!(inv.click(MENU_HOTBAR_FIRST, CLICK_LEFT, &registry));
        assert!(inv.click(MENU_MAIN_FIRST, CLICK_LEFT, &registry));
        assert_eq!(
            inv.player_slots[MENU_MAIN_FIRST as usize],
            item(stone, 32),
            "different kinds swap"
        );
        assert_eq!(inv.cursor, item(dirt, 7));
    }

    #[test]
    fn left_click_merges_same_kind_up_to_the_stack_cap() {
        let registry = items();
        let snowball = registry.index("minecraft:snowball").unwrap() as i32;
        let mut inv = InventoryState::default();
        inv.player_slots[MENU_MAIN_FIRST as usize] = item(snowball, 14);
        inv.cursor = item(snowball, 8);

        assert!(inv.click(MENU_MAIN_FIRST, CLICK_LEFT, &registry));
        assert_eq!(
            inv.player_slots[MENU_MAIN_FIRST as usize],
            item(snowball, 16)
        );
        assert_eq!(inv.cursor, item(snowball, 6), "only the missing two moved");

        inv.player_slots[MENU_MAIN_FIRST as usize] = item(snowball, 16);
        assert!(
            !inv.click(MENU_MAIN_FIRST, CLICK_LEFT, &registry),
            "a full slot of the same kind is an identity swap"
        );
    }

    #[test]
    fn right_click_splits_and_places_single_items() {
        let registry = items();
        let stone = registry.index("minecraft:stone").unwrap() as i32;
        let mut inv = InventoryState::default();
        inv.player_slots[MENU_HOTBAR_FIRST as usize] = item(stone, 5);

        assert!(inv.click(MENU_HOTBAR_FIRST, CLICK_RIGHT, &registry));
        assert_eq!(
            inv.player_slots[MENU_HOTBAR_FIRST as usize],
            item(stone, 2),
            "the floor half stays"
        );
        assert_eq!(inv.cursor, item(stone, 3), "the ceil half is carried");

        assert!(inv.click(20, CLICK_RIGHT, &registry), "place exactly one");
        assert_eq!(inv.player_slots[20], item(stone, 1));
        assert_eq!(inv.cursor, item(stone, 2));

        assert!(inv.click(20, CLICK_RIGHT, &registry), "same kind adds one");
        assert_eq!(inv.player_slots[20], item(stone, 2));
        assert_eq!(inv.cursor, item(stone, 1));

        inv.player_slots[21] = item(stone + 1, 9);
        assert!(
            inv.click(21, CLICK_RIGHT, &registry),
            "different kinds swap, as the real client does"
        );
        assert_eq!(inv.player_slots[21], item(stone, 1));
        assert_eq!(inv.cursor, item(stone + 1, 9));
        assert!(inv.click(21, CLICK_RIGHT, &registry));
        assert_eq!(inv.player_slots[21], item(stone + 1, 9));
        assert_eq!(inv.cursor, item(stone, 1));

        inv.player_slots[MENU_HOTBAR_FIRST as usize] = item(stone, 1);
        assert!(inv.click(MENU_HOTBAR_FIRST, CLICK_RIGHT, &registry));
        assert_eq!(
            inv.player_slots[MENU_HOTBAR_FIRST as usize],
            item(stone, 2),
            "the carried single adds to the same kind"
        );
        assert!(inv.cursor.is_empty());

        inv.player_slots[MENU_HOTBAR_FIRST as usize] = item(stone, 1);
        assert!(inv.click(MENU_HOTBAR_FIRST, CLICK_RIGHT, &registry));
        assert!(
            inv.player_slots[MENU_HOTBAR_FIRST as usize].is_empty(),
            "a single item is picked up whole"
        );
        assert_eq!(inv.cursor, item(stone, 1));
    }

    #[test]
    fn unstackable_items_never_merge() {
        let registry = items();
        let crystal = registry.index("minecraft:end_crystal").unwrap() as i32;
        let mut inv = InventoryState::default();
        inv.player_slots[MENU_MAIN_FIRST as usize] = item(crystal, 1);
        inv.cursor = item(crystal, 1);
        assert!(
            !inv.click(MENU_MAIN_FIRST, CLICK_LEFT, &registry),
            "full singles of one kind never move"
        );
        assert!(!inv.click(MENU_MAIN_FIRST, CLICK_RIGHT, &registry));
        assert_eq!(inv.player_slots[MENU_MAIN_FIRST as usize], item(crystal, 1));
        assert_eq!(inv.cursor, item(crystal, 1));
    }

    #[test]
    fn fill_tops_up_hotbar_first_then_uses_empty_slots() {
        let registry = items();
        let stone = registry.index("minecraft:stone").unwrap() as i32;
        let mut inv = InventoryState::default();
        inv.player_slots[MENU_MAIN_FIRST as usize] = item(stone, 60);
        inv.player_slots[MENU_HOTBAR_FIRST as usize] = item(stone, 62);

        let changed = inv.fill(stone, 3, &registry);
        assert_eq!(
            changed,
            vec![MENU_HOTBAR_FIRST as usize, MENU_MAIN_FIRST as usize],
            "hotbar partial stacks fill before main rows"
        );
        assert_eq!(inv.player_slots[MENU_HOTBAR_FIRST as usize].count, 64);
        assert_eq!(inv.player_slots[MENU_MAIN_FIRST as usize].count, 61);

        let changed = inv.fill(stone, 65, &registry);
        assert_eq!(changed.len(), 2);
        assert_eq!(
            inv.player_slots[MENU_MAIN_FIRST as usize].count, 64,
            "existing stacks top up first"
        );
        let placed = changed[1];
        assert_eq!(
            inv.player_slots[placed],
            item(stone, 62),
            "the overflow opens the first empty slot in fill order"
        );
        assert_eq!(placed, MENU_HOTBAR_FIRST as usize + 1);

        assert!(inv.fill(stone, 0, &registry).is_empty());
        assert!(inv.fill(stone, -2, &registry).is_empty());
    }

    #[test]
    fn insert_stack_merges_then_fills_and_returns_what_does_not_fit() {
        let registry = items();
        let stone = registry.index("minecraft:stone").unwrap() as i32;
        let mut inv = InventoryState::default();
        inv.player_slots[MENU_HOTBAR_FIRST as usize] = item(stone, 62);
        let (changed, rest) = inv.insert_stack(item(stone, 5), &registry);
        assert!(rest.is_empty());
        assert_eq!(
            changed,
            vec![MENU_HOTBAR_FIRST as usize, MENU_HOTBAR_FIRST as usize + 1]
        );
        assert_eq!(inv.player_slots[MENU_HOTBAR_FIRST as usize].count, 64);
        assert_eq!(inv.player_slots[MENU_HOTBAR_FIRST as usize + 1].count, 3);

        let mut patched = item(stone, 1);
        patched.removed = vec![3];
        let (changed, _) = inv.insert_stack(patched.clone(), &registry);
        assert_eq!(changed, vec![MENU_HOTBAR_FIRST as usize + 2]);
        assert_eq!(inv.player_slots[MENU_HOTBAR_FIRST as usize + 2], patched);

        let mut full = InventoryState::default();
        for slot in full.player_slots.iter_mut().take(PLAYER_MENU_SLOTS - 1) {
            *slot = item(stone, 64);
        }
        let (changed, rest) = full.insert_stack(item(stone, 7), &registry);
        assert!(changed.is_empty());
        assert_eq!(rest, item(stone, 7));
        assert_eq!(full.insert_stack(Slot::empty(), &registry).1, Slot::empty());
    }

    #[test]
    fn player_inventory_mapping_and_slot_updates_match_vanilla() {
        assert_eq!(player_inventory_slot_to_menu_index(0), Some(36));
        assert_eq!(player_inventory_slot_to_menu_index(8), Some(44));
        assert_eq!(player_inventory_slot_to_menu_index(9), Some(9));
        assert_eq!(player_inventory_slot_to_menu_index(35), Some(35));
        assert_eq!(player_inventory_slot_to_menu_index(36), Some(8));
        assert_eq!(player_inventory_slot_to_menu_index(37), Some(7));
        assert_eq!(player_inventory_slot_to_menu_index(38), Some(6));
        assert_eq!(player_inventory_slot_to_menu_index(39), Some(5));
        assert_eq!(player_inventory_slot_to_menu_index(40), Some(45));
        assert_eq!(player_inventory_slot_to_menu_index(41), None);
        assert_eq!(player_inventory_slot_to_menu_index(-1), None);

        let mut inv = InventoryState::default();
        assert!(inv.set_held_slot(2));
        assert!(!inv.set_held_slot(9));

        assert!(inv.apply_player_inventory(&SetPlayerInventory {
            slot: 2,
            item: item(100, 1),
        }));
        assert!(inv.apply_player_inventory(&SetPlayerInventory {
            slot: 40,
            item: item(200, 1),
        }));
        assert!(inv.apply_player_inventory(&SetPlayerInventory {
            slot: 39,
            item: item(300, 1),
        }));
        assert!(!inv.apply_player_inventory(&SetPlayerInventory {
            slot: 99,
            item: item(1, 1),
        }));
        assert_eq!(inv.held_item().item_id, 100);
        assert_eq!(inv.offhand_item().item_id, 200);
        assert_eq!(inv.player_slots[5].item_id, 300);

        assert!(inv.apply_slot(&ContainerSetSlot {
            container_id: -1,
            state_id: 99,
            slot: -1,
            item: item(400, 16),
        }));
        assert_eq!(inv.cursor.item_id, 400);
        assert_eq!(inv.player_state_id, 0);

        assert!(inv.apply_slot(&ContainerSetSlot {
            container_id: -2,
            state_id: 77,
            slot: 36,
            item: item(500, 1),
        }));
        assert_eq!(inv.player_slots[8].item_id, 500);
        assert_eq!(inv.player_state_id, 0);

        assert!(inv.apply_slot(&ContainerSetSlot {
            container_id: 0,
            state_id: 4,
            slot: 10,
            item: item(600, 32),
        }));
        assert_eq!(inv.player_slots[10].item_id, 600);
        assert_eq!(inv.player_state_id, 4);

        inv.apply_cursor(&SetCursorItem {
            item: Slot::empty(),
        });
        assert!(inv.cursor.is_empty());

        let mut items = vec![Slot::empty(); PLAYER_MENU_SLOTS];
        items[38] = item(700, 5);
        assert!(inv.apply_content(&ContainerSetContent {
            container_id: 0,
            state_id: 8,
            items,
            carried_item: item(800, 2),
        }));
        assert_eq!(inv.player_state_id, 8);
        assert_eq!(inv.held_item().item_id, 700);
        assert_eq!(inv.cursor.item_id, 800);
    }

    #[test]
    fn open_container_cooldowns_and_world_reset_work() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.inventory.open_screen(&OpenScreen {
            container_id: 3,
            kind: 2,
            title: Nbt::String("Chest".into()),
        });
        assert!(world.inventory.apply_content(&ContainerSetContent {
            container_id: 3,
            state_id: 1,
            items: vec![item(10, 64), item(11, 12)],
            carried_item: Slot::empty(),
        }));
        assert!(world.inventory.apply_slot(&ContainerSetSlot {
            container_id: 3,
            state_id: 2,
            slot: 5,
            item: item(12, 1),
        }));
        assert!(world.inventory.apply_data(&ContainerSetData {
            container_id: 3,
            property: 0,
            value: 150,
        }));
        let open = world.inventory.open_container.as_ref().unwrap();
        assert_eq!(open.slots.len(), 6);
        assert_eq!(open.slots[5].item_id, 12);
        assert_eq!(open.properties.get(&0), Some(&150));

        assert!(
            !world
                .inventory
                .close_container(&CloseContainer { container_id: 9 })
        );
        world.reset(Dimension::NETHER);
        assert!(world.inventory.open_container.is_none());

        world.inventory.open_screen(&OpenScreen {
            container_id: 4,
            kind: 0,
            title: Nbt::String("Hopper".into()),
        });
        assert!(
            world
                .inventory
                .close_container(&CloseContainer { container_id: 4 })
        );

        world.inventory.apply_cooldown(&Cooldown {
            cooldown_group: "minecraft:ender_pearl".into(),
            cooldown_ticks: 2,
        });
        assert_eq!(world.inventory.cooldown("minecraft:ender_pearl"), 2);
        world.inventory.tick_cooldowns();
        assert_eq!(world.inventory.cooldown("minecraft:ender_pearl"), 1);
        world.inventory.tick_cooldowns();
        assert_eq!(world.inventory.cooldown("minecraft:ender_pearl"), 0);
    }

    #[test]
    fn a_crafting_table_menu_shares_the_players_storage_slots() {
        let mut inventory = InventoryState::default();
        inventory.open_screen(&OpenScreen {
            container_id: 5,
            kind: MENU_CRAFTING,
            title: Nbt::String("Crafting".into()),
        });
        let mut items = vec![Slot::empty(); CRAFTING_TABLE_SLOTS];
        items[0] = item(4, 2);
        items[10] = item(7, 3);
        items[45] = item(8, 64);
        assert!(inventory.apply_content(&ContainerSetContent {
            container_id: 5,
            state_id: 6,
            items,
            carried_item: item(9, 1),
        }));
        assert_eq!(inventory.player_slots[9], item(7, 3));
        assert_eq!(inventory.player_slots[44], item(8, 64));
        assert_eq!(
            inventory.player_slots[0],
            Slot::empty(),
            "the result is not the player's"
        );
        assert_eq!(inventory.cursor, item(9, 1));

        assert!(inventory.apply_slot(&ContainerSetSlot {
            container_id: 5,
            state_id: 7,
            slot: 37,
            item: item(2, 5),
        }));
        assert_eq!(inventory.player_slots[36], item(2, 5));
        assert!(inventory.apply_slot(&ContainerSetSlot {
            container_id: 5,
            state_id: 8,
            slot: 3,
            item: item(1, 1),
        }));
        assert_eq!(
            inventory.player_slots[2],
            Slot::empty(),
            "grid slots stay in the menu"
        );
        assert_eq!(
            inventory.open_container.as_ref().unwrap().slots[3],
            item(1, 1)
        );
    }

    fn open(kind: i32, id: i32) -> InventoryState {
        let mut inventory = InventoryState::default();
        inventory.open_screen(&OpenScreen {
            container_id: id,
            kind,
            title: Nbt::String("Chest".into()),
        });
        inventory
    }

    #[test]
    fn a_chest_menu_mirrors_the_players_storage_after_its_rows() {
        let mut inventory = open(2, 4);
        let mut items = vec![Slot::empty(); 63];
        items[0] = item(1, 1);
        items[27] = item(7, 3);
        items[62] = item(8, 64);
        assert!(inventory.apply_content(&ContainerSetContent {
            container_id: 4,
            state_id: 1,
            items,
            carried_item: Slot::empty(),
        }));
        assert_eq!(inventory.player_slots[9], item(7, 3));
        assert_eq!(inventory.player_slots[44], item(8, 64));
        assert!(inventory.player_slots[0].is_empty());
        assert!(inventory.apply_slot(&ContainerSetSlot {
            container_id: 4,
            state_id: 2,
            slot: 54,
            item: item(2, 5),
        }));
        assert_eq!(inventory.player_slots[36], item(2, 5));
        assert_eq!(inventory.menu_slot(54), Some(&item(2, 5)));
        assert_eq!(inventory.menu_slot(0), Some(&item(1, 1)));
        assert_eq!(inventory.menu_slot(63), None);
    }

    #[test]
    fn chest_clicks_are_predicted_on_both_sides() {
        let registry = items();
        let stone = registry.index("minecraft:stone").unwrap() as i32;
        let mut inventory = open(2, 4);
        inventory.player_slots[36] = item(stone, 20);
        assert_eq!(
            inventory.container_click(54, CLICK_LEFT, &registry),
            Some(vec![54])
        );
        assert!(inventory.player_slots[36].is_empty());
        assert_eq!(inventory.cursor, item(stone, 20));
        assert_eq!(
            inventory.container_click(5, CLICK_RIGHT, &registry),
            Some(vec![5])
        );
        assert_eq!(inventory.menu_slot(5), Some(&item(stone, 1)));
        assert_eq!(inventory.cursor, item(stone, 19));
        assert_eq!(
            inventory.container_click(-999, CLICK_RIGHT, &registry),
            Some(vec![])
        );
        assert_eq!(inventory.cursor, item(stone, 18));
        assert_eq!(
            inventory.container_click(-999, CLICK_LEFT, &registry),
            Some(vec![])
        );
        assert!(inventory.cursor.is_empty());
        assert_eq!(inventory.container_click(63, CLICK_LEFT, &registry), None);
    }

    #[test]
    fn special_slots_wait_for_the_server() {
        let registry = items();
        let stone = registry.index("minecraft:stone").unwrap() as i32;
        let mut furnace = open(14, 3);
        furnace.cursor = item(stone, 4);
        assert_eq!(furnace.container_click(0, CLICK_LEFT, &registry), None);
        assert_eq!(furnace.cursor, item(stone, 4), "nothing moved");
        assert_eq!(
            furnace.container_click(3, CLICK_LEFT, &registry),
            Some(vec![3]),
            "the player's storage starts at slot 3"
        );
        assert_eq!(furnace.player_slots[9], item(stone, 4));
        assert_eq!(furnace.container_quick_move(3, &registry), None);
    }

    #[test]
    fn shift_clicks_in_a_chest_merge_first_then_take_one_empty_slot() {
        let registry = items();
        let stone = registry.index("minecraft:stone").unwrap() as i32;
        let mut inventory = open(0, 4);
        inventory.set_menu_slot(0, item(stone, 40));
        inventory.player_slots[44] = item(stone, 50);
        let changed = inventory
            .container_quick_move(0, &registry)
            .expect("predicted");
        assert_eq!(changed, vec![44, 43, 0]);
        assert_eq!(inventory.player_slots[44], item(stone, 64));
        assert_eq!(
            inventory.player_slots[43],
            item(stone, 26),
            "the rest goes to the last empty slot"
        );
        assert!(inventory.menu_slot(0).unwrap().is_empty());

        let back = inventory.container_quick_move(43, &registry).unwrap();
        assert_eq!(back, vec![0, 43]);
        assert_eq!(inventory.menu_slot(0), Some(&item(stone, 26)));
        assert!(inventory.player_slots[43].is_empty());
        assert_eq!(inventory.container_quick_move(2, &registry), Some(vec![]));
    }

    #[test]
    fn shulker_boxes_do_not_go_into_shulker_boxes() {
        let registry = ItemRegistry::from_items_report(
            br#"{"minecraft:stone": {}, "minecraft:red_shulker_box": {"components": {"minecraft:max_stack_size": 1}}}"#,
        )
        .unwrap();
        let shulker = registry.index("minecraft:red_shulker_box").unwrap() as i32;
        let stone = registry.index("minecraft:stone").unwrap() as i32;
        let mut inventory = open(20, 6);
        inventory.cursor = item(shulker, 1);
        assert_eq!(inventory.container_click(0, CLICK_LEFT, &registry), None);
        inventory.cursor = item(stone, 1);
        assert_eq!(
            inventory.container_click(0, CLICK_LEFT, &registry),
            Some(vec![0])
        );
        inventory.player_slots[9] = item(shulker, 1);
        assert_eq!(inventory.container_quick_move(27, &registry), None);
    }
}
