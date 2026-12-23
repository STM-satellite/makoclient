//! What the client does to a menu when the player clicks: pick up, place,
//! shift-click, number keys, drop, drag and double click.
//!
//! The client plays every click out on its own copy of the menu before it
//! sends the click packet, and the packet lists the slots that changed and the
//! carried item. This module is that copy of the rules, written from the
//! behaviour of recorded 1.21.11 client traces (`mako-difftest`,
//! `1.21.11-inventory`) and the public protocol documentation. It covers the
//! player inventory screen, the crafting table, chests and other plain
//! storage menus, the anvil, furnace, enchanting table, brewing stand and
//! smithing table. The loom predicts its result banner from the selected
//! pattern, which is not modelled, so [`Layout::of`] returns `None` for it and
//! the other menus, and their clicks wait for the server.

use mako_protocol::v774::slot::Slot;

use crate::bundle;
use crate::inventory::{InventoryState, max_stack_size, same_kind};
use crate::machine_rules::{Machine, MachineRules};
use crate::menus::MenuKind;
use crate::registry::ItemRegistry;

pub const MODE_PICKUP: i32 = 0;
pub const MODE_QUICK_MOVE: i32 = 1;
pub const MODE_SWAP: i32 = 2;
pub const MODE_CLONE: i32 = 3;
pub const MODE_THROW: i32 = 4;
pub const MODE_QUICK_CRAFT: i32 = 5;
pub const MODE_PICKUP_ALL: i32 = 6;

/// Slot id of a click outside the window.
pub const OUTSIDE: i16 = -999;
/// Button of a swap click with the off hand.
pub const OFFHAND_BUTTON: i8 = 40;

const PLAYER_RESULT: usize = 0;
const PLAYER_GRID: std::ops::Range<usize> = 1..5;
const PLAYER_ARMOR: std::ops::Range<usize> = 5..9;
const PLAYER_MAIN: std::ops::Range<usize> = 9..36;
const PLAYER_HOTBAR: std::ops::Range<usize> = 36..45;
const PLAYER_OFFHAND: usize = 45;
const PLAYER_SLOTS: usize = 46;
const TABLE_GRID_END: usize = 10;
const STORAGE: usize = 36;

/// The menus whose click rules are known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// The player's own inventory screen (container 0).
    Player,
    /// The crafting table: result, 3x3 grid, then the player's storage.
    Table,
    /// Chests, barrels, hoppers, dispensers and shulker boxes: `container`
    /// block slots, then the player's storage.
    Storage { container: usize, shulker: bool },
    /// The anvil: two inputs, the result, then the player's storage.
    Anvil,
    /// The furnace, enchanting table, brewing stand, smithing table and loom:
    /// the machine's own slots, then the player's storage.
    Machine(Machine),
    /// The villager and wandering trader screen: two payment slots, the
    /// result, then the player's storage.
    Merchant,
}

impl Layout {
    /// The layout of the menu the player has open, if its rules are known.
    pub fn of(inventory: &InventoryState) -> Option<Self> {
        let Some(open) = &inventory.open_container else {
            return Some(Self::Player);
        };
        Some(match MenuKind::from_id(open.kind)? {
            MenuKind::Crafting => Self::Table,
            MenuKind::Anvil => Self::Anvil,
            kind @ (MenuKind::Generic { .. } | MenuKind::Generic3x3 | MenuKind::Hopper) => {
                Self::Storage {
                    container: kind.container_slots(),
                    shulker: false,
                }
            }
            MenuKind::ShulkerBox => Self::Storage {
                container: 27,
                shulker: true,
            },
            MenuKind::Furnace => Self::Machine(Machine::Furnace),
            MenuKind::Enchantment => Self::Machine(Machine::Enchanting),
            MenuKind::BrewingStand => Self::Machine(Machine::Brewing),
            MenuKind::Smithing => Self::Machine(Machine::Smithing),
            MenuKind::Merchant => Self::Merchant,
            _ => return None,
        })
    }

    pub fn slot_count(self) -> usize {
        match self {
            Self::Player => PLAYER_SLOTS,
            Self::Table => 10 + STORAGE,
            Self::Storage { container, .. } => container + STORAGE,
            Self::Anvil => 3 + STORAGE,
            Self::Machine(machine) => machine.slots() + STORAGE,
            Self::Merchant => 3 + STORAGE,
        }
    }

    /// Where the player's 36 storage slots start in this menu.
    fn storage_start(self) -> usize {
        match self {
            Self::Player => 9,
            Self::Table => 10,
            Self::Storage { container, .. } => container,
            Self::Anvil => 3,
            Self::Machine(machine) => machine.slots(),
            Self::Merchant => 3,
        }
    }

    fn result(self) -> Option<usize> {
        match self {
            Self::Player => Some(PLAYER_RESULT),
            Self::Table => Some(0),
            Self::Anvil => Some(2),
            Self::Machine(Machine::Furnace) | Self::Merchant => Some(2),
            Self::Machine(Machine::Smithing | Machine::Loom) => Some(3),
            Self::Machine(_) | Self::Storage { .. } => None,
        }
    }

    /// The stack in `menu`, read straight from the inventory state.
    pub fn slot(self, inventory: &InventoryState, menu: usize) -> Option<&Slot> {
        match self {
            Self::Player => inventory.player_slots.get(menu),
            _ => inventory.menu_slot(menu),
        }
    }

    /// The most a slot takes of `stack`.
    pub fn slot_limit(self, items: &ItemRegistry, menu: usize, stack: &Slot) -> i32 {
        let max = max_stack_size(items, stack.item_id);
        if let Self::Machine(machine) = self
            && let Some(rule) = MachineRules::vanilla().rule(machine, menu)
        {
            return max.min(rule.limit);
        }
        if self == Self::Player && PLAYER_ARMOR.contains(&menu) {
            return max.min(1);
        }
        max
    }

    pub fn may_place(self, items: &ItemRegistry, menu: usize, stack: &Slot) -> bool {
        if self.result() == Some(menu) {
            return false;
        }
        match self {
            Self::Player if PLAYER_ARMOR.contains(&menu) => {
                armor_slot(items, stack.item_id) == Some(menu)
            }
            Self::Storage {
                container,
                shulker: true,
            } if menu < container => !is_shulker_box(items, stack),
            Self::Machine(machine) if menu < machine.slots() => {
                let name = u16::try_from(stack.item_id)
                    .ok()
                    .and_then(|id| items.name(id));
                match (MachineRules::vanilla().rule(machine, menu), name) {
                    (Some(rule), Some(name)) => rule.accepts(name),
                    _ => false,
                }
            }
            _ => true,
        }
    }

    /// Whether a drag with `cursor` may add `menu`, with `already` slots in it.
    pub fn can_drag_to(
        self,
        inventory: &InventoryState,
        items: &ItemRegistry,
        menu: usize,
        already: usize,
    ) -> bool {
        let cursor = &inventory.cursor;
        let Some(held) = self.slot(inventory, menu) else {
            return false;
        };
        !cursor.is_empty()
            && cursor.count > already as i32
            && (held.is_empty()
                || same_kind(held, cursor) && held.count <= max_stack_size(items, cursor.item_id))
            && self.may_place(items, menu, cursor)
    }

    /// A double click does not collect from the crafting result.
    pub fn can_pick_up_all_from(self, menu: usize) -> bool {
        self.result() != Some(menu)
    }

    /// Which container a slot belongs to: slots of one container share a
    /// number. The player's storage, armor and off hand are one container.
    fn container_of(self, menu: usize) -> u8 {
        match self {
            Self::Player => match menu {
                PLAYER_RESULT => 0,
                1..=4 => 1,
                _ => 2,
            },
            Self::Table => match menu {
                0 => 0,
                1..=9 => 1,
                _ => 2,
            },
            Self::Storage { container, .. } => u8::from(menu >= container) * 2,
            Self::Anvil => match menu {
                0 | 1 => 1,
                2 => 0,
                _ => 2,
            },
            Self::Merchant => match menu {
                0 | 1 => 1,
                2 => 0,
                _ => 2,
            },
            Self::Machine(Machine::Smithing | Machine::Loom) => match menu {
                0..=2 => 1,
                3 => 0,
                _ => 2,
            },
            Self::Machine(machine) => {
                u8::from(menu < machine.slots()) + u8::from(menu >= machine.slots()) * 2
            }
        }
    }

    pub fn same_inventory(self, a: usize, b: usize) -> bool {
        self.container_of(a) == self.container_of(b)
    }

    /// The crafting grid slots, which a taken result uses up.
    fn grid(self) -> std::ops::Range<usize> {
        match self {
            Self::Player => PLAYER_GRID,
            Self::Table => 1..TABLE_GRID_END,
            Self::Machine(Machine::Smithing) => 0..3,
            _ => 0..0,
        }
    }
}

/// Which armor slot an item goes in, from its `equippable` component.
fn armor_slot(items: &ItemRegistry, item_id: i32) -> Option<usize> {
    let entry = u16::try_from(item_id).ok().and_then(|id| items.item(id))?;
    let slot = entry
        .components
        .get("minecraft:equippable")
        .and_then(|value| value.get("slot"))
        .and_then(serde_json::Value::as_str);
    match slot {
        Some("head") => Some(5),
        Some("chest") => Some(6),
        Some("legs") => Some(7),
        Some("feet") => Some(8),
        _ => None,
    }
}

fn goes_in_offhand(items: &ItemRegistry, item_id: i32) -> bool {
    let Some(entry) = u16::try_from(item_id).ok().and_then(|id| items.item(id)) else {
        return false;
    };
    entry.name == "minecraft:shield"
        || entry
            .components
            .get("minecraft:equippable")
            .and_then(|value| value.get("slot"))
            .and_then(serde_json::Value::as_str)
            == Some("offhand")
}

fn is_shulker_box(items: &ItemRegistry, stack: &Slot) -> bool {
    !stack.is_empty()
        && u16::try_from(stack.item_id)
            .ok()
            .and_then(|id| items.name(id))
            .is_some_and(|name| name.ends_with("shulker_box"))
}

/// Why a stack of `count` was split into `moved` and the rest.
fn with_count(stack: &Slot, count: i32) -> Slot {
    if count <= 0 {
        return Slot::empty();
    }
    Slot {
        count,
        ..stack.clone()
    }
}

fn empty_when_zero(slot: &mut Slot) {
    if slot.count <= 0 {
        *slot = Slot::empty();
    }
}

/// What the trade asks for after demand and special price: (item id, count) per payment slot.
fn trade_costs(
    offer: &mako_protocol::v774::slot::clientbound::TradeOffer,
) -> [Option<(i32, i32)>; 2] {
    let count = offer.cost_a.count;
    let demand =
        ((count as f32 * offer.demand as f32 * offer.price_multiplier).floor() as i32).max(0);
    // Capped at the stack limit of the item, which no trade in practice exceeds.
    let cost_a = (count + offer.special_price + demand).clamp(1, 64);
    [
        Some((offer.cost_a.item_id, cost_a)),
        offer.cost_b.as_ref().map(|cost| (cost.item_id, cost.count)),
    ]
}

/// A trade as the payment and result slots see it.
struct Trade {
    costs: [Option<(i32, i32)>; 2],
    result: Slot,
    out_of_stock: bool,
}

fn offer_result(offer: &mako_protocol::v774::slot::clientbound::TradeOffer) -> Slot {
    offer.result.clone()
}

/// A copy of the open menu that a click is played out on.
pub struct MenuCopy<'a> {
    pub layout: Layout,
    pub slots: Vec<Slot>,
    pub cursor: Slot,
    items: &'a ItemRegistry,
    smeltable: Vec<i32>,
    /// What the selected trade costs: (item id, count) for each payment slot.
    trades: Vec<Trade>,
    hint: Option<usize>,
    bundle_selected: Option<(i16, usize)>,
}

impl<'a> MenuCopy<'a> {
    /// Copies the open menu out of the inventory state.
    pub fn of(inventory: &InventoryState, layout: Layout, items: &'a ItemRegistry) -> Self {
        let slots = (0..layout.slot_count())
            .map(|menu| match layout {
                Layout::Player => inventory.player_slots[menu].clone(),
                _ => inventory.menu_slot(menu).cloned().unwrap_or_default(),
            })
            .collect();
        Self {
            layout,
            slots,
            cursor: inventory.cursor.clone(),
            items,
            smeltable: inventory.furnace_inputs.clone(),
            trades: if layout == Layout::Merchant {
                inventory
                    .trades
                    .iter()
                    .map(|offer| Trade {
                        costs: trade_costs(offer),
                        result: offer_result(offer),
                        out_of_stock: offer.out_of_stock || offer.uses >= offer.max_uses,
                    })
                    .collect()
            } else {
                Vec::new()
            },
            hint: inventory.selected_trade,
            bundle_selected: inventory.bundle_selected,
        }
    }

    /// Writes the slots that differ from `before`, and the cursor, back into
    /// the inventory state. Returns the changed slot indices in ascending order.
    pub fn commit(&mut self, inventory: &mut InventoryState, before: &[Slot]) -> Vec<i16> {
        if self.layout == Layout::Merchant
            && (self.slots[0] != before[0] || self.slots[1] != before[1])
        {
            self.update_sell_item();
        }
        let mut changed = Vec::new();
        for (menu, slot) in self.slots.iter().enumerate() {
            if *slot == before[menu] {
                continue;
            }
            match self.layout {
                Layout::Player => inventory.player_slots[menu] = slot.clone(),
                _ => inventory.set_menu_slot(menu, slot.clone()),
            }
            changed.push(menu as i16);
        }
        inventory.cursor = self.cursor.clone();
        changed
    }

    fn max_stack(&self, stack: &Slot) -> i32 {
        max_stack_size(self.items, stack.item_id)
    }

    fn slot_limit(&self, menu: usize, stack: &Slot) -> i32 {
        self.layout.slot_limit(self.items, menu, stack)
    }

    fn may_place(&self, menu: usize, stack: &Slot) -> bool {
        self.layout.may_place(self.items, menu, stack)
    }

    fn can_pickup_all_from(&self, menu: usize) -> bool {
        self.layout.result() != Some(menu)
    }

    /// Taking the result uses up one of each crafting ingredient.
    fn took_result(&mut self) {
        if self.layout == Layout::Merchant {
            self.took_trade();
            return;
        }
        for menu in self.layout.grid() {
            if !self.slots[menu].is_empty() {
                self.slots[menu].count -= 1;
                empty_when_zero(&mut self.slots[menu]);
            }
        }
    }

    /// The trade the payment slots pay for, trying the selected one first.
    fn active_trade(&self) -> Option<(usize, bool)> {
        let (mut a, mut b) = (&self.slots[0], &self.slots[1]);
        if a.is_empty() {
            (a, b) = (b, a);
        }
        if a.is_empty() {
            return None;
        }
        let pays = |slot: &Slot, cost: Option<(i32, i32)>| match cost {
            None => true,
            Some((item, count)) => !slot.is_empty() && slot.item_id == item && slot.count >= count,
        };
        for swapped in [false, true] {
            let (first, second) = if swapped { (b, a) } else { (a, b) };
            let hinted = self.hint.filter(|&index| index < self.trades.len());
            let order = hinted.into_iter().chain(0..self.trades.len());
            for index in order {
                let trade = &self.trades[index];
                if pays(first, trade.costs[0]) && pays(second, trade.costs[1]) {
                    if trade.out_of_stock {
                        // The first match that is sold out ends this pass.
                        break;
                    }
                    return Some((index, swapped));
                }
            }
        }
        None
    }

    /// The result slot follows the payment slots, as the game's own trading
    /// container does after every change.
    fn update_sell_item(&mut self) {
        if self.layout != Layout::Merchant {
            return;
        }
        self.slots[2] = match self.active_trade() {
            Some((index, _)) => self.trades[index].result.clone(),
            None => Slot::empty(),
        };
    }

    /// Taking a trade's result takes its price out of the payment slots.
    fn took_trade(&mut self) {
        let Some((index, swapped)) = self.active_trade() else {
            return;
        };
        let [a, b] = self.trades[index].costs;
        let (first, second) = if swapped { (1, 0) } else { (0, 1) };
        for (menu, cost) in [(first, a), (second, b)] {
            if let Some((_, count)) = cost {
                self.slots[menu].count -= count;
                empty_when_zero(&mut self.slots[menu]);
            }
        }
        self.update_sell_item();
    }

    /// Adds `amount` of `stack` to `menu`, as far as the slot takes it; returns what is left.
    fn insert(&mut self, menu: usize, stack: Slot, amount: i32) -> Slot {
        if stack.is_empty() || !self.may_place(menu, &stack) {
            return stack;
        }
        let limit = self.slot_limit(menu, &stack);
        let held = self.slots[menu].clone();
        let room = if held.is_empty() {
            limit
        } else if same_kind(&held, &stack) {
            limit - held.count
        } else {
            0
        };
        let moved = amount.min(stack.count).min(room.max(0));
        if moved <= 0 {
            return stack;
        }
        if held.is_empty() {
            self.slots[menu] = with_count(&stack, moved);
        } else {
            self.slots[menu].count += moved;
        }
        with_count(&stack, stack.count - moved)
    }

    /// One click. `slot` is a menu index or [`OUTSIDE`].
    pub fn click(&mut self, slot: i16, button: i8, mode: i32) {
        match mode {
            MODE_PICKUP if button == 0 || button == 1 => self.pickup(slot, button == 0),
            MODE_QUICK_MOVE if button == 0 || button == 1 => {
                if let Ok(menu) = usize::try_from(slot) {
                    self.quick_move_repeated(menu);
                }
            }
            MODE_SWAP => {
                if let Ok(menu) = usize::try_from(slot) {
                    self.swap(menu, button);
                }
            }
            MODE_THROW if self.cursor.is_empty() => {
                if let Ok(menu) = usize::try_from(slot) {
                    self.throw(menu, button == 1);
                }
            }
            MODE_PICKUP_ALL => {
                if let Ok(menu) = usize::try_from(slot) {
                    self.pickup_all(menu, button == 0);
                }
            }
            _ => {}
        }
    }

    fn pickup(&mut self, slot: i16, primary: bool) {
        if slot == OUTSIDE {
            if self.cursor.is_empty() {
                return;
            }
            if primary {
                self.cursor = Slot::empty();
            } else {
                self.cursor.count -= 1;
                empty_when_zero(&mut self.cursor);
            }
            return;
        }
        let Ok(menu) = usize::try_from(slot) else {
            return;
        };
        if menu >= self.slots.len() {
            return;
        }
        let is_result = self.layout.result() == Some(menu);
        if !is_result && self.bundle_click(menu, primary) {
            return;
        }
        let held = self.slots[menu].clone();
        if held.is_empty() {
            if !self.cursor.is_empty() {
                let amount = if primary { self.cursor.count } else { 1 };
                let cursor = self.cursor.clone();
                self.cursor = self.insert(menu, cursor, amount);
            }
            return;
        }
        if self.cursor.is_empty() {
            let amount = if primary || is_result {
                held.count
            } else {
                (held.count + 1) / 2
            };
            self.cursor = with_count(&held, amount);
            self.slots[menu] = with_count(&held, held.count - amount);
            if is_result {
                self.took_result();
            }
            return;
        }
        let cursor = self.cursor.clone();
        if self.may_place(menu, &cursor) {
            if same_kind(&held, &cursor) {
                let amount = if primary { cursor.count } else { 1 };
                self.cursor = self.insert(menu, cursor, amount);
            } else if cursor.count <= self.slot_limit(menu, &cursor) {
                self.cursor = held;
                self.slots[menu] = cursor;
            }
        } else if same_kind(&held, &cursor) {
            let room = self.max_stack(&cursor) - cursor.count;
            if held.count <= room {
                self.cursor.count += held.count;
                self.slots[menu] = Slot::empty();
                if is_result {
                    self.took_result();
                }
            }
        }
    }

    /// A click that moves items into or out of a bundle, in the slot or on
    /// the cursor. False when the click is an ordinary one.
    fn bundle_click(&mut self, menu: usize, primary: bool) -> bool {
        let items = self.items;
        let held_empty = self.slots[menu].is_empty();
        if bundle::is_bundle(items, &self.cursor) {
            if primary && !held_empty {
                bundle::insert(items, &mut self.cursor, &mut self.slots[menu]);
                return true;
            }
            if !primary && held_empty {
                let mut cursor = self.cursor.clone();
                if let Some(mut taken) = bundle::remove(&mut cursor, None) {
                    let count = taken.count;
                    taken = self.insert(menu, taken, count);
                    bundle::insert(items, &mut cursor, &mut taken);
                }
                self.cursor = cursor;
                return true;
            }
        }
        if bundle::is_bundle(items, &self.slots[menu]) {
            if primary && !self.cursor.is_empty() {
                bundle::insert(items, &mut self.slots[menu], &mut self.cursor);
                return true;
            }
            if !primary && self.cursor.is_empty() {
                let selected = self
                    .bundle_selected
                    .filter(|&(slot, _)| usize::try_from(slot) == Ok(menu))
                    .map(|(_, index)| index);
                if let Some(taken) = bundle::remove(&mut self.slots[menu], selected) {
                    self.cursor = taken;
                }
                return true;
            }
        }
        false
    }

    fn quick_move_repeated(&mut self, menu: usize) {
        if menu >= self.slots.len() {
            return;
        }
        let mut moved = self.quick_move(menu);
        while !moved.is_empty()
            && same_kind(&self.slots[menu], &moved)
            && !self.slots[menu].is_empty()
        {
            moved = self.quick_move(menu);
        }
    }

    /// Moves a stack into `range` of slots: onto matching stacks first, then
    /// into the first empty slot. Returns whether anything moved.
    fn move_to(&mut self, stack: &mut Slot, range: std::ops::Range<usize>, reverse: bool) -> bool {
        let order: Vec<usize> = if reverse {
            range.rev().collect()
        } else {
            range.collect()
        };
        let mut moved = false;
        if self.max_stack(stack) > 1 {
            for &menu in &order {
                if stack.is_empty() {
                    break;
                }
                let held = self.slots[menu].clone();
                if held.is_empty() || !same_kind(&held, stack) {
                    continue;
                }
                let limit = self.slot_limit(menu, stack);
                if held.count < limit {
                    let amount = (limit - held.count).min(stack.count);
                    self.slots[menu].count += amount;
                    stack.count -= amount;
                    moved = true;
                }
            }
        }
        if !stack.is_empty() {
            for &menu in &order {
                if self.slots[menu].is_empty() && self.may_place(menu, stack) {
                    let amount = stack.count.min(self.slot_limit(menu, stack));
                    self.slots[menu] = with_count(stack, amount);
                    stack.count -= amount;
                    moved = true;
                    break;
                }
            }
        }
        empty_when_zero(stack);
        moved
    }

    /// Whether `machine`'s slot `slot` takes `stack`.
    fn takes(&self, machine: Machine, slot: usize, stack: &Slot) -> bool {
        self.layout.may_place(self.items, slot, stack)
            && matches!(self.layout, Layout::Machine(m) if m == machine)
    }

    /// Shift-click in the furnace, enchanting table, brewing stand, smithing
    /// table or loom. `Some(moved)` is the normal outcome; `None` means the
    /// game stops after moving the stack.
    fn quick_move_machine(
        &mut self,
        machine: Machine,
        menu: usize,
        stack: &mut Slot,
    ) -> Option<bool> {
        let own = machine.slots();
        let end = own + STORAGE;
        let hotbar = own + 27;
        if menu < own {
            let reverse = !matches!(
                machine,
                Machine::Furnace | Machine::Smithing | Machine::Loom
            ) || self.layout.result() == Some(menu);
            return Some(self.move_to(stack, own..end, reverse));
        }
        Some(match machine {
            Machine::Furnace => {
                if self.smeltable.binary_search(&stack.item_id).is_ok() {
                    self.move_to(stack, 0..1, false)
                } else if self.takes(machine, 1, stack) {
                    self.move_to(stack, 1..2, false)
                } else if menu < hotbar {
                    self.move_to(stack, hotbar..end, false)
                } else {
                    self.move_to(stack, own..hotbar, false)
                }
            }
            Machine::Enchanting => {
                if self.takes(machine, 1, stack) {
                    self.move_to(stack, 1..2, false)
                } else {
                    if !self.slots[0].is_empty() || !self.takes(machine, 0, stack) {
                        return Some(false);
                    }
                    self.slots[0] = with_count(stack, 1);
                    stack.count -= 1;
                    empty_when_zero(stack);
                    true
                }
            }
            Machine::Brewing => {
                if self.takes(machine, 4, stack) {
                    let moved = self.move_to(stack, 4..5, false);
                    if moved || (self.takes(machine, 3, stack) && !self.move_to(stack, 3..4, false))
                    {
                        return None;
                    }
                    true
                } else if self.takes(machine, 3, stack) {
                    self.move_to(stack, 3..4, false)
                } else if self.takes(machine, 0, stack) {
                    self.move_to(stack, 0..3, false)
                } else if menu < hotbar {
                    self.move_to(stack, hotbar..end, false)
                } else {
                    self.move_to(stack, own..hotbar, false)
                }
            }
            Machine::Smithing => {
                let first = (0..3)
                    .find(|&slot| self.slots[slot].is_empty() && self.takes(machine, slot, stack))
                    .unwrap_or(0);
                if self.move_to(stack, first..3, false) {
                    true
                } else if menu < hotbar {
                    self.move_to(stack, hotbar..end, false)
                } else {
                    self.move_to(stack, own..hotbar, false)
                }
            }
            Machine::Loom => {
                if self.takes(machine, 0, stack) {
                    self.move_to(stack, 0..1, false)
                } else if self.takes(machine, 1, stack) {
                    self.move_to(stack, 1..2, false)
                } else if self.takes(machine, 2, stack) {
                    self.move_to(stack, 2..3, false)
                } else if menu < hotbar {
                    self.move_to(stack, hotbar..end, false)
                } else {
                    self.move_to(stack, own..hotbar, false)
                }
            }
        })
    }

    /// One shift-click move of `menu`; returns the stack that moved (empty if nothing did).
    fn quick_move(&mut self, menu: usize) -> Slot {
        let original = self.slots[menu].clone();
        if original.is_empty() {
            return Slot::empty();
        }
        let mut stack = original.clone();
        let start = self.layout.storage_start();
        let end = start + STORAGE;
        let items = self.items;
        let ok = match self.layout {
            Layout::Player => {
                if menu == PLAYER_RESULT {
                    self.move_to(&mut stack, 9..45, true)
                } else if PLAYER_GRID.contains(&menu) || PLAYER_ARMOR.contains(&menu) {
                    self.move_to(&mut stack, 9..45, false)
                } else if let Some(armor) =
                    armor_slot(items, stack.item_id).filter(|&armor| self.slots[armor].is_empty())
                {
                    self.move_to(&mut stack, armor..armor + 1, false)
                } else if goes_in_offhand(items, stack.item_id)
                    && self.slots[PLAYER_OFFHAND].is_empty()
                {
                    self.move_to(&mut stack, PLAYER_OFFHAND..PLAYER_OFFHAND + 1, false)
                } else if PLAYER_MAIN.contains(&menu) {
                    self.move_to(&mut stack, PLAYER_HOTBAR, false)
                } else if PLAYER_HOTBAR.contains(&menu) {
                    self.move_to(&mut stack, PLAYER_MAIN, false)
                } else {
                    self.move_to(&mut stack, 9..45, false)
                }
            }
            Layout::Table => {
                if menu == 0 {
                    self.move_to(&mut stack, 10..46, true)
                } else if menu < 10 {
                    self.move_to(&mut stack, 10..46, false)
                } else if menu < 37 {
                    self.move_to(&mut stack, 37..46, false)
                } else {
                    self.move_to(&mut stack, 10..37, false)
                }
            }
            Layout::Storage { container, .. } => {
                if menu < container {
                    self.move_to(&mut stack, container..end, true)
                } else {
                    self.move_to(&mut stack, 0..container, false)
                }
            }
            Layout::Anvil => {
                if menu == 2 {
                    self.move_to(&mut stack, 3..39, true)
                } else if menu < 2 {
                    self.move_to(&mut stack, 3..39, false)
                } else {
                    // Anything may go in an anvil input, so the player's own slots are never tried.
                    self.move_to(&mut stack, 0..2, false)
                }
            }
            Layout::Merchant => {
                if menu == 2 {
                    self.move_to(&mut stack, 3..39, true)
                } else if menu < 2 {
                    self.move_to(&mut stack, 3..39, false)
                } else if menu < 30 {
                    self.move_to(&mut stack, 30..39, false)
                } else {
                    self.move_to(&mut stack, 3..30, false)
                }
            }
            Layout::Machine(machine) => match self.quick_move_machine(machine, menu, &mut stack) {
                Some(moved) => moved,
                None => {
                    // The game applied the move but stops repeating it.
                    self.slots[menu] = stack;
                    return Slot::empty();
                }
            },
        };
        if !ok {
            return Slot::empty();
        }
        self.slots[menu] = stack.clone();
        if self.layout.result() == Some(menu) {
            self.took_result();
        }
        if stack.count == original.count {
            return Slot::empty();
        }
        original
    }

    fn swap(&mut self, menu: usize, button: i8) {
        if menu >= self.slots.len() {
            return;
        }
        let target = match button {
            0..=8 => self.hotbar_menu(button as usize),
            OFFHAND_BUTTON => self.offhand_menu(),
            _ => return,
        };
        let Some(target) = target else {
            return;
        };
        let source = self.slots[menu].clone();
        let other = self.slots[target].clone();
        if source.is_empty() && other.is_empty() {
            return;
        }
        let result = self.layout.result() == Some(menu);
        if other.is_empty() {
            self.slots[target] = source;
            self.slots[menu] = Slot::empty();
            if result {
                self.took_result();
            }
        } else if source.is_empty() {
            if self.may_place(menu, &other) {
                let limit = self.slot_limit(menu, &other);
                if other.count > limit {
                    self.slots[menu] = with_count(&other, limit);
                    self.slots[target] = with_count(&other, other.count - limit);
                } else {
                    self.slots[menu] = other;
                    self.slots[target] = Slot::empty();
                }
            }
        } else if self.may_place(menu, &other) {
            let limit = self.slot_limit(menu, &other);
            if other.count > limit {
                self.slots[menu] = with_count(&other, limit);
                self.slots[target] = with_count(&other, other.count - limit);
                // The displaced stack goes to the first free inventory slot.
                let mut rest = source;
                if !self.add_to_inventory(&mut rest) {
                    // Dropped into the world.
                }
            } else {
                self.slots[menu] = other;
                self.slots[target] = source;
            }
        }
    }

    /// Menu slot that holds hotbar slot `index`, if this menu shows the hotbar.
    fn hotbar_menu(&self, index: usize) -> Option<usize> {
        Some(self.layout.storage_start() + 27 + index)
    }

    fn offhand_menu(&self) -> Option<usize> {
        (self.layout == Layout::Player).then_some(PLAYER_OFFHAND)
    }

    /// `Inventory.add`: onto matching stacks, then the first empty slot, hotbar first.
    fn add_to_inventory(&mut self, stack: &mut Slot) -> bool {
        let start = self.layout.storage_start();
        let order: Vec<usize> = (start + 27..start + 36).chain(start..start + 27).collect();
        let max = self.max_stack(stack);
        for &menu in &order {
            if stack.is_empty() {
                break;
            }
            let held = self.slots[menu].clone();
            if !held.is_empty() && same_kind(&held, stack) && held.count < max {
                let amount = (max - held.count).min(stack.count);
                self.slots[menu].count += amount;
                stack.count -= amount;
            }
        }
        for &menu in &order {
            if stack.is_empty() {
                break;
            }
            if self.slots[menu].is_empty() {
                let amount = stack.count.min(max);
                self.slots[menu] = with_count(stack, amount);
                stack.count -= amount;
            }
        }
        empty_when_zero(stack);
        stack.is_empty()
    }

    fn throw(&mut self, menu: usize, whole_stack: bool) {
        if menu >= self.slots.len() {
            return;
        }
        let held = self.slots[menu].clone();
        if held.is_empty() {
            return;
        }
        let result = self.layout.result() == Some(menu);
        let amount = if whole_stack { held.count } else { 1 };
        self.slots[menu] = with_count(&held, held.count - amount);
        if result {
            self.took_result();
        }
        if whole_stack {
            // Control-drop keeps taking while the slot still holds the same item.
            let mut dropped = held;
            while !dropped.is_empty()
                && !self.slots[menu].is_empty()
                && same_kind(&self.slots[menu], &dropped)
            {
                let next = self.slots[menu].clone();
                self.slots[menu] = Slot::empty();
                dropped = next;
            }
        }
    }

    /// Whether `stack` may go on `menu` for a drag or double click: the slot
    /// is empty or holds the same item with room.
    fn can_quick_replace(&self, menu: usize, stack: &Slot) -> bool {
        let held = &self.slots[menu];
        if held.is_empty() {
            return true;
        }
        same_kind(held, stack) && held.count <= self.max_stack(stack)
    }

    fn pickup_all(&mut self, menu: usize, forward: bool) {
        if menu >= self.slots.len() || self.cursor.is_empty() {
            return;
        }
        if !self.slots[menu].is_empty() {
            return;
        }
        let max = self.max_stack(&self.cursor);
        let count = self.slots.len();
        for pass in 0..2 {
            let order: Vec<usize> = if forward {
                (0..count).collect()
            } else {
                (0..count).rev().collect()
            };
            for index in order {
                if self.cursor.count >= max {
                    break;
                }
                let held = self.slots[index].clone();
                if held.is_empty()
                    || !same_kind(&held, &self.cursor)
                    || !self.can_pickup_all_from(index)
                    || !self.can_quick_replace(index, &self.cursor)
                {
                    continue;
                }
                if pass == 0 && held.count == self.max_stack(&held) {
                    continue;
                }
                let taken = held.count.min(max - self.cursor.count);
                self.cursor.count += taken;
                self.slots[index] = with_count(&held, held.count - taken);
            }
        }
    }

    /// The end of a creative mode middle button drag: every slot gets a full
    /// stack of the cursor's item, and the cursor loses what they took.
    pub fn finish_creative_drag(&mut self, slots: &[usize]) {
        if slots.len() < 2 || self.cursor.is_empty() {
            return;
        }
        let cursor = self.cursor.clone();
        let mut remaining = cursor.count;
        for &menu in slots {
            if !(self.can_quick_replace(menu, &cursor) && self.may_place(menu, &cursor)) {
                continue;
            }
            let held = self.slots[menu].count.max(0);
            let placed = self.max_stack(&cursor).min(self.slot_limit(menu, &cursor));
            remaining -= placed - held;
            self.slots[menu] = with_count(&cursor, placed);
        }
        self.cursor = with_count(&cursor, remaining);
    }

    /// The end of a drag over `slots`: left button (`one_each` false) shares
    /// the cursor evenly, right button puts one on each. One slot is a plain click.
    pub fn finish_drag(&mut self, slots: &[usize], one_each: bool) {
        if slots.is_empty() {
            return;
        }
        if slots.len() == 1 {
            self.pickup(slots[0] as i16, !one_each);
            return;
        }
        let cursor = self.cursor.clone();
        if cursor.is_empty() {
            return;
        }
        let mut remaining = cursor.count;
        let each = if one_each {
            1
        } else {
            cursor.count / slots.len() as i32
        };
        for &menu in slots {
            let now = self.cursor.clone();
            let enough = one_each || now.count >= slots.len() as i32;
            if !(self.can_quick_replace(menu, &now) && self.may_place(menu, &now) && enough) {
                continue;
            }
            let held = self.slots[menu].count.max(0);
            let limit = self.max_stack(&cursor).min(self.slot_limit(menu, &cursor));
            let placed = (each + held).min(limit);
            remaining -= placed - held;
            self.slots[menu] = with_count(&cursor, placed);
        }
        self.cursor = with_count(&cursor, remaining);
    }
}

/// Where fastutil's `Int2ObjectOpenHashMap` iterates the keys the client
/// collects changed slots in: key 0 first, then table positions from the
/// highest down. The packet lists the changed slots in this order.
pub fn changed_slot_order(changed: &[i16]) -> Vec<i16> {
    const GOLDEN: u32 = 0x9E37_79B9;
    let mix = |key: i32| {
        let h = (key as u32).wrapping_mul(GOLDEN);
        h ^ (h >> 16)
    };
    // The map starts with 16 expected entries (32 buckets, load factor 0.75).
    let mut size = 32usize;
    let mut table: Vec<Option<i16>> = vec![None; size];
    let mut zero = false;
    let mut count = 0usize;
    let insert = |table: &mut Vec<Option<i16>>, key: i16| {
        let mask = table.len() - 1;
        let mut pos = mix(i32::from(key)) as usize & mask;
        while table[pos].is_some() {
            pos = (pos + 1) & mask;
        }
        table[pos] = Some(key);
    };
    for &key in changed {
        if key == 0 {
            zero = true;
            count += 1;
            continue;
        }
        // The table grows when an insert finds it already at three quarters full.
        let max_fill = (size * 3).div_ceil(4).min(size - 1);
        let grow = count >= max_fill;
        insert(&mut table, key);
        count += 1;
        if grow {
            let old = std::mem::replace(&mut table, vec![None; size * 2]);
            size *= 2;
            for key in old.into_iter().rev().flatten() {
                insert(&mut table, key);
            }
        }
    }
    let mut out = Vec::with_capacity(changed.len());
    if zero {
        out.push(0);
    }
    out.extend(table.into_iter().rev().flatten());
    out
}
