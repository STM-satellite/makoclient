//! The crafting menus of the integrated server: the 2x2 grid of the player
//! menu (menu slots 0 to 4, kept in the player inventory) and the 3x3 grid of
//! a crafting table. Both share one slot layout: slot 0 is the result, the
//! grid follows, then the player's storage.

use std::sync::{Arc, Mutex, PoisonError};

use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_world_v774::inventory::{
    CLICK_LEFT, CLICK_RIGHT, CRAFTING_TABLE_CRAFT_SLOTS, CRAFTING_TABLE_SLOTS, PLAYER_MENU_SLOTS,
    click_left, click_right, max_stack_size, same_kind,
};
use mako_world_v774::{InventoryState, ItemRegistry};

use mako_protocol::v774::recipe_book::RecipeDisplay;

use super::maps::MapStore;
use super::recipes::{GridFill, RecipeBook};

pub const MODE_PICKUP: i32 = 0;
pub const MODE_QUICK_MOVE: i32 = 1;

const RESULT: usize = 0;
const PLAYER_GRID_WIDTH: usize = 2;
const TABLE_GRID_WIDTH: usize = 3;
const PLAYER_STORAGE_START: usize = 9;
const STORAGE_SLOTS: usize = 36;
const MAIN_SLOTS: usize = 27;
const MAX_CONTAINER_ID: i32 = 100;

#[derive(Debug)]
struct Table {
    id: i32,
    state_id: i32,
    slots: Vec<Slot>,
}

/// What a recipe book click did: the menu slots that changed, and the recipe
/// to show as a ghost when the inventory could not fill the grid.
pub struct PlaceOutcome {
    pub changes: Vec<usize>,
    pub ghost: Option<RecipeDisplay>,
}

/// The open crafting menu, the player's own or a crafting table.
#[derive(Debug, Default)]
pub struct Crafting {
    maps: Arc<Mutex<MapStore>>,
    /// Maps made since the last `take_made_maps`.
    made_maps: Vec<i32>,
    table: Option<Table>,
    last_id: i32,
    /// Book indexes of the recipes whose result was taken since the last `take_awarded`.
    awarded: Vec<usize>,
}

struct Menu<'a> {
    inventory: &'a mut InventoryState,
    table: Option<&'a mut Vec<Slot>>,
    awarded: &'a mut Vec<usize>,
    maps: &'a Mutex<MapStore>,
    made_maps: &'a mut Vec<i32>,
}

fn note(changes: &mut Vec<usize>, slot: usize) {
    if !changes.contains(&slot) {
        changes.push(slot);
    }
}

impl Menu<'_> {
    fn grid_width(&self) -> usize {
        if self.table.is_some() {
            TABLE_GRID_WIDTH
        } else {
            PLAYER_GRID_WIDTH
        }
    }

    fn storage_start(&self) -> usize {
        if self.table.is_some() {
            CRAFTING_TABLE_CRAFT_SLOTS
        } else {
            PLAYER_STORAGE_START
        }
    }

    fn grid(&self) -> std::ops::Range<usize> {
        1..1 + self.grid_width() * self.grid_width()
    }

    fn main_slots(&self) -> std::ops::Range<usize> {
        self.storage_start()..self.storage_start() + MAIN_SLOTS
    }

    fn hotbar_slots(&self) -> std::ops::Range<usize> {
        self.storage_start() + MAIN_SLOTS..self.storage_start() + STORAGE_SLOTS
    }

    fn get(&self, slot: usize) -> &Slot {
        match &self.table {
            Some(table) if slot < CRAFTING_TABLE_CRAFT_SLOTS => &table[slot],
            Some(_) => &self.inventory.player_slots[slot - 1],
            None => &self.inventory.player_slots[slot],
        }
    }

    fn get_mut(&mut self, slot: usize) -> &mut Slot {
        match &mut self.table {
            Some(table) if slot < CRAFTING_TABLE_CRAFT_SLOTS => &mut table[slot],
            Some(_) => &mut self.inventory.player_slots[slot - 1],
            None => &mut self.inventory.player_slots[slot],
        }
    }

    /// Hotbar first, then the main grid: where vanilla puts returned items.
    fn inventory_order(&self) -> Vec<usize> {
        self.hotbar_slots().chain(self.main_slots()).collect()
    }

    fn refresh_result(&mut self, recipes: &RecipeBook, changes: &mut Vec<usize>) {
        let cells: Vec<Option<i32>> = self
            .grid()
            .map(|slot| {
                let stack = self.get(slot);
                (!stack.is_empty()).then_some(stack.item_id)
            })
            .collect();
        let grid: Vec<&Slot> = self.grid().map(|slot| self.get(slot)).collect();
        let special = recipes.find_special(&grid, self.grid_width());
        let result = match recipes.find(&cells, self.grid_width()) {
            Some(crafted) => {
                let kept = crafted
                    .components_from
                    .map(|cell| self.get(1 + cell))
                    .map(|source| (source.added.clone(), source.removed.clone()));
                let (mut added, removed) = kept.unwrap_or_default();
                added.extend(crafted.added.iter().cloned());
                Slot {
                    count: crafted.count,
                    item_id: crafted.item_id,
                    added,
                    removed,
                }
            }
            None => special
                .filter(|result| self.can_zoom(result))
                .unwrap_or_else(Slot::empty),
        };
        if *self.get(RESULT) != result {
            *self.get_mut(RESULT) = result;
            note(changes, RESULT);
        }
    }

    /// Merges into matching stacks first, then fills empty slots, both in
    /// `order`. Returns what did not fit.
    fn insert(
        &mut self,
        order: &[usize],
        mut stack: Slot,
        items: &ItemRegistry,
        changes: &mut Vec<usize>,
    ) -> Slot {
        let max = max_stack_size(items, stack.item_id);
        for &slot in order {
            if stack.is_empty() {
                break;
            }
            let held = self.get_mut(slot);
            if held.is_empty() || !same_kind(held, &stack) || held.count >= max {
                continue;
            }
            let moved = (max - held.count).min(stack.count);
            held.count += moved;
            stack.count -= moved;
            note(changes, slot);
        }
        for &slot in order {
            if stack.is_empty() {
                break;
            }
            if !self.get(slot).is_empty() {
                continue;
            }
            let moved = stack.count.min(max);
            *self.get_mut(slot) = Slot {
                count: moved,
                ..stack.clone()
            };
            stack.count -= moved;
            note(changes, slot);
        }
        if stack.is_empty() {
            Slot::empty()
        } else {
            stack
        }
    }

    /// One craft was taken: every grid slot gives up one item.
    fn consume_grid(
        &mut self,
        recipes: &RecipeBook,
        items: &ItemRegistry,
        changes: &mut Vec<usize>,
    ) {
        // A copy recipe hands the original back (banner, book, map).
        let kept = {
            let grid: Vec<&Slot> = self.grid().map(|slot| self.get(slot)).collect();
            recipes
                .special_kept(&grid, self.grid_width())
                .map(|cell| (1 + cell, grid[cell].clone()))
        };
        self.consume_cells(items, changes);
        if let Some((slot, original)) = kept {
            *self.get_mut(slot) = original;
            note(changes, slot);
        }
    }

    fn consume_cells(&mut self, items: &ItemRegistry, changes: &mut Vec<usize>) {
        for slot in self.grid() {
            let held = self.get(slot);
            if held.is_empty() {
                continue;
            }
            let remainder = remainder_of(items, held.item_id);
            let held = self.get_mut(slot);
            held.count -= 1;
            let emptied = held.is_empty();
            if emptied {
                *held = Slot::empty();
            }
            note(changes, slot);
            let Some(item_id) = remainder else {
                continue;
            };
            let leftover = Slot {
                count: 1,
                item_id,
                ..Slot::empty()
            };
            if emptied {
                *self.get_mut(slot) = leftover;
            } else {
                let order = self.inventory_order();
                self.insert(&order, leftover, items, changes);
            }
        }
    }

    fn note_crafted(&mut self, recipes: &RecipeBook) {
        let cells: Vec<Option<i32>> = self
            .grid()
            .map(|slot| {
                let stack = self.get(slot);
                (!stack.is_empty()).then_some(stack.item_id)
            })
            .collect();
        if let Some(crafted) = recipes.find(&cells, self.grid_width()) {
            self.awarded.push(crafted.recipe);
        }
    }

    /// A result as the player gets it: the scale flag of the map preview is spent on taking it,
    /// and the taken map is a new one (oracle c15).
    fn taken(&mut self, mut result: Slot) -> Slot {
        let zoom = zooms(&result);
        result
            .added
            .retain(|c| !matches!(c, DataComponent::MapPostProcessing(_)));
        if zoom {
            for component in &mut result.added {
                if let DataComponent::MapId(id) = component {
                    let mut maps = self.maps.lock().unwrap_or_else(PoisonError::into_inner);
                    *id = maps.zoom_out(*id);
                    self.made_maps.push(*id);
                }
            }
        }
        result
    }

    fn can_zoom(&self, result: &Slot) -> bool {
        !zooms(result)
            || result.added.iter().all(|c| match c {
                DataComponent::MapId(id) => self
                    .maps
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .can_zoom_out(*id),
                _ => true,
            })
    }

    fn click_result(&mut self, recipes: &RecipeBook, items: &ItemRegistry) -> Vec<usize> {
        let mut changes = Vec::new();
        let result = self.get(RESULT).clone();
        if result.is_empty() {
            return changes;
        }
        let cursor = &self.inventory.cursor;
        if cursor.is_empty() {
            self.inventory.cursor = self.taken(result);
        } else if same_kind(cursor, &result)
            && cursor.count + result.count <= max_stack_size(items, result.item_id)
        {
            self.inventory.cursor.count += result.count;
        } else {
            return changes;
        }
        note(&mut changes, RESULT);
        self.note_crafted(recipes);
        self.consume_grid(recipes, items, &mut changes);
        self.refresh_result(recipes, &mut changes);
        changes
    }

    fn shift_result(&mut self, recipes: &RecipeBook, items: &ItemRegistry) -> Vec<usize> {
        let mut changes = Vec::new();
        let order: Vec<usize> = self.main_slots().chain(self.hotbar_slots()).rev().collect();
        loop {
            let preview = self.get(RESULT).clone();
            if preview.is_empty() {
                break;
            }
            // A new map takes a slot of its own: without one there is no craft and no id.
            if zooms(&preview) && order.iter().all(|&slot| !self.get(slot).is_empty()) {
                break;
            }
            let result = self.taken(preview);
            // A craft counts when any of it fits; what does not fit is lost (real server,
            // oracle scenario c06_shift_max_limited: the last craft is cut short).
            let left = self.insert(&order, result.clone(), items, &mut changes);
            if left.count == result.count {
                break;
            }
            self.note_crafted(recipes);
            self.consume_grid(recipes, items, &mut changes);
            self.refresh_result(recipes, &mut changes);
        }
        changes
    }

    fn pickup(
        &mut self,
        slot: usize,
        button: i8,
        recipes: &RecipeBook,
        items: &ItemRegistry,
    ) -> Vec<usize> {
        if slot == RESULT {
            return self.click_result(recipes, items);
        }
        let mut changes = Vec::new();
        let held = self.get(slot).clone();
        let cursor = self.inventory.cursor.clone();
        let (held_after, cursor_after) = if button == CLICK_LEFT {
            click_left(held.clone(), cursor.clone(), items)
        } else {
            click_right(held.clone(), cursor.clone(), items)
        };
        if held_after == held && cursor_after == cursor {
            return changes;
        }
        *self.get_mut(slot) = held_after;
        self.inventory.cursor = cursor_after;
        note(&mut changes, slot);
        if self.grid().contains(&slot) {
            self.refresh_result(recipes, &mut changes);
        }
        changes
    }

    fn quick_move(
        &mut self,
        slot: usize,
        recipes: &RecipeBook,
        items: &ItemRegistry,
    ) -> Vec<usize> {
        if slot == RESULT {
            return self.shift_result(recipes, items);
        }
        let mut changes = Vec::new();
        let stack = self.get(slot).clone();
        if stack.is_empty() {
            return changes;
        }
        let order: Vec<usize> = if self.main_slots().contains(&slot) {
            self.hotbar_slots().collect()
        } else if self.hotbar_slots().contains(&slot) {
            self.main_slots().collect()
        } else {
            self.inventory_order()
        };
        let rest = self.insert(&order, stack.clone(), items, &mut changes);
        if rest.count == stack.count {
            return changes;
        }
        *self.get_mut(slot) = rest;
        note(&mut changes, slot);
        if self.grid().contains(&slot) {
            self.refresh_result(recipes, &mut changes);
        }
        changes
    }

    /// Hands the grid and the cursor stack back to the inventory and returns
    /// what did not fit.
    fn give_back(&mut self, items: &ItemRegistry) -> Vec<Slot> {
        let order = self.inventory_order();
        let mut ignored = Vec::new();
        let mut stacks: Vec<Slot> = self.grid().map(|slot| self.get(slot).clone()).collect();
        stacks.push(std::mem::replace(&mut self.inventory.cursor, Slot::empty()));
        for slot in self.grid().chain([RESULT]) {
            *self.get_mut(slot) = Slot::empty();
        }
        stacks
            .into_iter()
            .filter(|stack| !stack.is_empty())
            .map(|stack| self.insert(&order, stack, items, &mut ignored))
            .filter(|rest| !rest.is_empty())
            .collect()
    }
}

/// The items of one kind in the player's storage.
struct Kind {
    template: Slot,
    available: i32,
    used: i32,
}

impl Menu<'_> {
    /// Moves everything out of the grid back to the inventory. False when
    /// something did not fit and stays in the grid.
    fn clear_grid(&mut self, items: &ItemRegistry, changes: &mut Vec<usize>) -> bool {
        let order = self.inventory_order();
        for slot in self.grid() {
            let stack = self.get(slot).clone();
            if stack.is_empty() {
                continue;
            }
            let rest = self.insert(&order, stack, items, changes);
            *self.get_mut(slot) = rest;
            note(changes, slot);
        }
        self.grid().all(|slot| self.get(slot).is_empty())
    }

    fn kinds(&self) -> Vec<Kind> {
        let mut kinds: Vec<Kind> = Vec::new();
        for slot in self.inventory_order() {
            let stack = self.get(slot);
            if stack.is_empty() {
                continue;
            }
            match kinds.iter_mut().find(|k| same_kind(&k.template, stack)) {
                Some(kind) => kind.available += stack.count,
                None => kinds.push(Kind {
                    template: Slot {
                        count: 1,
                        ..stack.clone()
                    },
                    available: stack.count,
                    used: 0,
                }),
            }
        }
        kinds
    }

    /// Fills the grid for a recipe book click: one set of ingredients, or the
    /// most sets the inventory and the stack sizes allow. False when the
    /// inventory lacks an ingredient; the grid is then empty.
    fn place(
        &mut self,
        placement: &GridFill,
        make_all: bool,
        recipes: &RecipeBook,
        items: &ItemRegistry,
        changes: &mut Vec<usize>,
    ) -> bool {
        let width = self.grid_width();
        if !placement.fits(width) {
            return false;
        }
        let cleared = self.clear_grid(items, changes);
        let mut kinds = self.kinds();
        let mut chosen: Vec<(usize, usize)> = Vec::new();
        let mut complete = cleared;
        for (index, cell) in placement.cells.iter().enumerate() {
            let Some(accepted) = cell else {
                continue;
            };
            let found = kinds.iter().position(|kind| {
                kind.used < kind.available && accepted.binary_search(&kind.template.item_id).is_ok()
            });
            let Some(kind) = found else {
                complete = false;
                break;
            };
            kinds[kind].used += 1;
            let slot = 1 + placement.cell(index, width);
            chosen.push((slot, kind));
        }
        if !complete {
            self.refresh_result(recipes, changes);
            return false;
        }
        let sets = if make_all {
            let by_supply = kinds
                .iter()
                .filter(|kind| kind.used > 0)
                .map(|kind| kind.available / kind.used);
            let by_stack = chosen
                .iter()
                .map(|&(_, kind)| max_stack_size(items, kinds[kind].template.item_id));
            by_supply.chain(by_stack).min().unwrap_or(1).max(1)
        } else {
            1
        };
        let order = self.inventory_order();
        for kind in &kinds {
            let mut owed = kind.used * sets;
            for &slot in &order {
                if owed == 0 {
                    break;
                }
                let held = self.get_mut(slot);
                if held.is_empty() || !same_kind(held, &kind.template) {
                    continue;
                }
                let taken = held.count.min(owed);
                held.count -= taken;
                owed -= taken;
                if held.is_empty() {
                    *held = Slot::empty();
                }
                note(changes, slot);
            }
        }
        for (slot, kind) in chosen {
            *self.get_mut(slot) = Slot {
                count: sets,
                ..kinds[kind].template.clone()
            };
            note(changes, slot);
        }
        self.refresh_result(recipes, changes);
        true
    }
}

/// Whether a result is the preview of a map about to be zoomed out.
fn zooms(result: &Slot) -> bool {
    result
        .added
        .iter()
        .any(|c| matches!(c, DataComponent::MapPostProcessing(1)))
}

fn remainder_of(items: &ItemRegistry, item_id: i32) -> Option<i32> {
    let id = u16::try_from(item_id).ok()?;
    items.use_remainder(id).map(i32::from)
}

impl Crafting {
    fn menu<'a>(&'a mut self, inventory: &'a mut InventoryState) -> Menu<'a> {
        Menu {
            inventory,
            table: self.table.as_mut().map(|table| &mut table.slots),
            awarded: &mut self.awarded,
            maps: &self.maps,
            made_maps: &mut self.made_maps,
        }
    }

    /// The recipes whose results the player took (they unlock in the book, like the real
    /// server's `awardRecipes`; oracle scenarios c02 to c08).
    pub fn take_awarded(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.awarded)
    }

    pub fn new(maps: Arc<Mutex<MapStore>>) -> Self {
        Self {
            maps,
            ..Self::default()
        }
    }

    pub fn take_made_maps(&mut self) -> Vec<i32> {
        std::mem::take(&mut self.made_maps)
    }

    /// The container id clients use: 0 for the player menu.
    pub fn container_id(&self) -> i32 {
        self.table.as_ref().map_or(0, |table| table.id)
    }

    pub fn state_id(&self, inventory: &InventoryState) -> i32 {
        self.table
            .as_ref()
            .map_or(inventory.player_state_id, |table| table.state_id)
    }

    pub fn bump_state_id(&mut self, inventory: &mut InventoryState) -> i32 {
        match &mut self.table {
            Some(table) => {
                table.state_id = table.state_id.wrapping_add(1);
                table.state_id
            }
            None => {
                inventory.bump_state_id();
                inventory.player_state_id
            }
        }
    }

    pub fn slot(&self, inventory: &InventoryState, slot: usize) -> Slot {
        match &self.table {
            Some(table) if slot < CRAFTING_TABLE_CRAFT_SLOTS => table.slots[slot].clone(),
            Some(_) => inventory.player_slots[slot - 1].clone(),
            None => inventory.player_slots[slot].clone(),
        }
    }

    /// Every slot of the open menu, as a content packet carries them.
    pub fn contents(&self, inventory: &InventoryState) -> Vec<Slot> {
        match &self.table {
            Some(table) => table
                .slots
                .iter()
                .chain(&inventory.player_slots[PLAYER_STORAGE_START..PLAYER_MENU_SLOTS - 1])
                .cloned()
                .collect(),
            None => inventory.player_slots.clone(),
        }
    }

    pub fn open_table(&mut self) -> i32 {
        self.last_id = self.last_id % MAX_CONTAINER_ID + 1;
        self.table = Some(Table {
            id: self.last_id,
            state_id: 0,
            slots: vec![Slot::empty(); CRAFTING_TABLE_CRAFT_SLOTS],
        });
        self.last_id
    }

    /// Applies a click and returns the menu slots that changed. Only pick-up
    /// and shift clicks are handled.
    pub fn click(
        &mut self,
        inventory: &mut InventoryState,
        recipes: &RecipeBook,
        items: &ItemRegistry,
        slot: i16,
        button: i8,
        mode: i32,
    ) -> Vec<usize> {
        let Some(slot) = usize::try_from(slot)
            .ok()
            .filter(|&slot| slot < CRAFTING_TABLE_SLOTS)
        else {
            return Vec::new();
        };
        if button != CLICK_LEFT && button != CLICK_RIGHT {
            return Vec::new();
        }
        let mut menu = self.menu(inventory);
        match mode {
            MODE_PICKUP => menu.pickup(slot, button, recipes, items),
            MODE_QUICK_MOVE => menu.quick_move(slot, recipes, items),
            _ => Vec::new(),
        }
    }

    /// Fills the grid with the recipe the book showed under `display_id`.
    /// `None` when the recipe is unknown or does not fit this grid.
    pub fn place_recipe(
        &mut self,
        inventory: &mut InventoryState,
        recipes: &RecipeBook,
        items: &ItemRegistry,
        display_id: i32,
        make_all: bool,
    ) -> Option<PlaceOutcome> {
        let (placement, display) = recipes.placement(display_id)?;
        let mut menu = self.menu(inventory);
        if !placement.fits(menu.grid_width()) {
            return None;
        }
        let mut changes = Vec::new();
        let placed = menu.place(&placement, make_all, recipes, items, &mut changes);
        Some(PlaceOutcome {
            changes,
            ghost: (!placed).then(|| display.clone()),
        })
    }

    /// Closes the open menu: the grid and the cursor stack go back to the
    /// inventory. Returns the stacks that did not fit.
    pub fn close(&mut self, inventory: &mut InventoryState, items: &ItemRegistry) -> Vec<Slot> {
        let rest = self.menu(inventory).give_back(items);
        self.table = None;
        rest
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_protocol::v774::slot::DataComponent;

    const ITEMS: &[u8] = br#"{
        "minecraft:air": {},
        "minecraft:bucket": {"components": {"minecraft:max_stack_size": 16}},
        "minecraft:milk_bucket": {"components": {"minecraft:max_stack_size": 1, "minecraft:use_remainder": {"count": 1, "id": "minecraft:bucket"}}},
        "minecraft:sugar": {}, "minecraft:wheat": {}, "minecraft:egg": {},
        "minecraft:cake": {"components": {"minecraft:max_stack_size": 1}},
        "minecraft:oak_planks": {}, "minecraft:stick": {},
        "minecraft:white_dye": {}, "minecraft:red_dye": {},
        "minecraft:white_shulker_box": {"components": {"minecraft:max_stack_size": 1}},
        "minecraft:red_shulker_box": {"components": {"minecraft:max_stack_size": 1}}
    }"#;
    const RECIPES: [&str; 4] = [
        r###"{"type":"minecraft:crafting_shaped","key":{"A":"minecraft:milk_bucket","B":"minecraft:sugar","C":"minecraft:wheat","E":"minecraft:egg"},"pattern":["AAA","BEB","CCC"],"result":{"id":"minecraft:cake"}}"###,
        r###"{"type":"minecraft:crafting_shaped","key":{"#":"minecraft:oak_planks"},"pattern":["#","#"],"result":{"id":"minecraft:stick","count":4}}"###,
        r#"{"type":"minecraft:crafting_transmute","input":["minecraft:white_shulker_box","minecraft:red_shulker_box"],"material":"minecraft:red_dye","result":{"id":"minecraft:red_shulker_box"}}"#,
        r#"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:oak_planks"],"result":{"id":"minecraft:stick","count":2}}"#,
    ];

    struct Fixture {
        items: ItemRegistry,
        recipes: RecipeBook,
        inventory: InventoryState,
        crafting: Crafting,
    }

    impl Fixture {
        fn new() -> Self {
            let items = ItemRegistry::from_items_report(ITEMS).unwrap();
            let files: Vec<Vec<u8>> = RECIPES.iter().map(|r| r.as_bytes().to_vec()).collect();
            let recipes = RecipeBook::load(&items, &files, &mut |_| None);
            let mut crafting = Crafting::default();
            crafting.open_table();
            Self {
                items,
                recipes,
                inventory: InventoryState::default(),
                crafting,
            }
        }

        fn id(&self, name: &str) -> i32 {
            i32::from(self.items.index(name).unwrap())
        }

        fn stack(&self, name: &str, count: i32) -> Slot {
            Slot {
                count,
                item_id: self.id(name),
                ..Slot::empty()
            }
        }

        fn put_grid(&mut self, cells: &[(usize, Slot)]) {
            let Some(table) = self.crafting.table.as_mut() else {
                return;
            };
            for (slot, stack) in cells {
                table.slots[*slot] = stack.clone();
            }
            let mut menu = self.crafting.menu(&mut self.inventory);
            menu.refresh_result(&self.recipes, &mut Vec::new());
        }

        fn click(&mut self, slot: i16, button: i8, mode: i32) -> Vec<usize> {
            self.crafting.click(
                &mut self.inventory,
                &self.recipes,
                &self.items,
                slot,
                button,
                mode,
            )
        }

        fn grid(&self, slot: usize) -> Slot {
            self.crafting.slot(&self.inventory, slot)
        }

        fn total_in_storage(&self, name: &str) -> i32 {
            let id = self.id(name);
            (10..46)
                .map(|slot| self.crafting.slot(&self.inventory, slot))
                .filter(|stack| !stack.is_empty() && stack.item_id == id)
                .map(|stack| stack.count)
                .sum()
        }
    }

    fn cake_grid(f: &Fixture) -> Vec<(usize, Slot)> {
        let milk = f.stack("minecraft:milk_bucket", 1);
        vec![
            (1, milk.clone()),
            (2, milk.clone()),
            (3, milk),
            (4, f.stack("minecraft:sugar", 2)),
            (5, f.stack("minecraft:egg", 2)),
            (6, f.stack("minecraft:sugar", 2)),
            (7, f.stack("minecraft:wheat", 2)),
            (8, f.stack("minecraft:wheat", 2)),
            (9, f.stack("minecraft:wheat", 2)),
        ]
    }

    /// A table with a filled map in the middle of eight paper.
    fn map_table() -> (Fixture, Slot) {
        let items = ItemRegistry::from_items_report(
            br#"{"minecraft:air": {}, "minecraft:stick": {}, "minecraft:paper": {},
                "minecraft:map": {}, "minecraft:filled_map": {}}"#,
        )
        .unwrap();
        let files = vec![br#"{"type":"minecraft:crafting_special_mapextending"}"#.to_vec()];
        let recipes = RecipeBook::load(&items, &files, &mut |_| None);
        let mut crafting = Crafting::default();
        crafting.open_table();
        let f = Fixture {
            items,
            recipes,
            inventory: InventoryState::default(),
            crafting,
        };
        let map = Slot {
            added: vec![DataComponent::MapId(100)],
            ..f.stack("minecraft:filled_map", 1)
        };
        (f, map)
    }

    fn fill_map_grid(f: &mut Fixture, map: &Slot) {
        let paper = f.stack("minecraft:paper", 2);
        let cells: Vec<(usize, Slot)> = (1..=9)
            .map(|cell| {
                (
                    cell,
                    if cell == 5 {
                        map.clone()
                    } else {
                        paper.clone()
                    },
                )
            })
            .collect();
        f.put_grid(&cells);
    }

    #[test]
    fn shift_clicking_a_zoomed_map_into_a_full_inventory_makes_no_map() {
        let (mut f, map) = map_table();
        let stick = f.stack("minecraft:stick", 64);
        f.inventory.player_slots = vec![stick; PLAYER_MENU_SLOTS];
        fill_map_grid(&mut f, &map);
        f.click(0, CLICK_LEFT, MODE_QUICK_MOVE);
        assert!(f.crafting.take_made_maps().is_empty());
        assert_eq!(*f.crafting.maps.lock().unwrap(), MapStore::default());
        assert!(!f.grid(0).is_empty(), "the preview stays");
    }

    #[test]
    fn a_map_at_the_largest_scale_offers_no_zoom() {
        let (mut f, map) = map_table();
        let mut id = 100;
        for _ in 0..4 {
            id = f.crafting.maps.lock().unwrap().zoom_out(id);
        }
        fill_map_grid(&mut f, &map);
        assert!(!f.grid(0).is_empty());
        let largest = Slot {
            added: vec![DataComponent::MapId(id)],
            ..map
        };
        fill_map_grid(&mut f, &largest);
        assert!(f.grid(0).is_empty());
    }

    #[test]
    fn crafting_a_cake_returns_the_buckets_to_the_grid() {
        let mut f = Fixture::new();
        let grid = cake_grid(&f);
        f.put_grid(&grid);
        assert_eq!(f.grid(0), f.stack("minecraft:cake", 1));
        f.click(0, CLICK_LEFT, MODE_PICKUP);
        assert_eq!(f.inventory.cursor, f.stack("minecraft:cake", 1));
        for slot in 1..=3 {
            assert_eq!(f.grid(slot), f.stack("minecraft:bucket", 1), "slot {slot}");
        }
        assert_eq!(f.grid(4), f.stack("minecraft:sugar", 1));
        assert!(f.grid(0).is_empty(), "the buckets no longer make a cake");
    }

    #[test]
    fn a_remainder_goes_to_the_inventory_while_the_grid_slot_still_holds_items() {
        let mut f = Fixture::new();
        let milk = f.stack("minecraft:milk_bucket", 1);
        let mut grid = cake_grid(&f);
        grid[0].1 = Slot { count: 2, ..milk };
        f.put_grid(&grid);
        f.click(0, CLICK_LEFT, MODE_PICKUP);
        assert_eq!(f.grid(1), f.stack("minecraft:milk_bucket", 1));
        assert_eq!(f.total_in_storage("minecraft:bucket"), 1);
    }

    #[test]
    fn shift_clicking_the_result_crafts_the_most_that_fits() {
        let mut f = Fixture::new();
        f.put_grid(&[
            (1, f.stack("minecraft:oak_planks", 5)),
            (2, f.stack("minecraft:oak_planks", 5)),
        ]);
        assert!(
            f.grid(0).is_empty(),
            "two planks side by side match nothing"
        );
        f.put_grid(&[(2, Slot::empty())]);
        f.put_grid(&[(4, f.stack("minecraft:oak_planks", 5))]);
        assert_eq!(f.grid(0), f.stack("minecraft:stick", 4));
        let changed = f.click(0, CLICK_LEFT, MODE_QUICK_MOVE);
        assert!(changed.contains(&0));
        assert_eq!(f.total_in_storage("minecraft:stick"), 20);
        assert!(f.grid(1).is_empty() && f.grid(4).is_empty());
        assert!(f.grid(0).is_empty());
        assert!(f.inventory.cursor.is_empty());
    }

    #[test]
    fn shift_clicking_the_result_stops_when_the_inventory_is_full() {
        let mut f = Fixture::new();
        for slot in 10..46 {
            f.inventory.player_slots[slot - 1] = f.stack("minecraft:wheat", 64);
        }
        f.inventory.player_slots[9] = f.stack("minecraft:stick", 60);
        f.put_grid(&[
            (1, f.stack("minecraft:oak_planks", 9)),
            (4, f.stack("minecraft:oak_planks", 9)),
        ]);
        f.click(0, CLICK_LEFT, MODE_QUICK_MOVE);
        assert_eq!(f.inventory.player_slots[9], f.stack("minecraft:stick", 64));
        assert_eq!(f.grid(1), f.stack("minecraft:oak_planks", 8));
        assert_eq!(f.grid(0), f.stack("minecraft:stick", 4));
    }

    #[test]
    fn shift_clicking_cake_ingredients_keeps_the_buckets_in_the_grid() {
        let mut f = Fixture::new();
        let grid = cake_grid(&f);
        f.put_grid(&grid);
        f.click(0, CLICK_LEFT, MODE_QUICK_MOVE);
        assert_eq!(f.total_in_storage("minecraft:cake"), 1);
        assert_eq!(f.grid(1), f.stack("minecraft:bucket", 1));
        assert!(f.grid(0).is_empty());
    }

    #[test]
    fn a_transmute_recipe_keeps_the_components_of_the_input() {
        let mut f = Fixture::new();
        let marked = Slot {
            added: vec![DataComponent::Damage(7)],
            ..f.stack("minecraft:white_shulker_box", 1)
        };
        f.put_grid(&[(5, f.stack("minecraft:red_dye", 1)), (2, marked)]);
        let result = f.grid(0);
        assert_eq!(result.item_id, f.id("minecraft:red_shulker_box"));
        assert_eq!(result.added, vec![DataComponent::Damage(7)]);
        f.put_grid(&[(5, Slot::empty()), (8, f.stack("minecraft:red_dye", 1))]);
        assert_eq!(f.grid(0).item_id, f.id("minecraft:red_shulker_box"));
        f.put_grid(&[(2, f.stack("minecraft:red_shulker_box", 1))]);
        assert!(
            f.grid(0).is_empty(),
            "dyeing a box its own colour does nothing"
        );
    }

    fn fill(f: &mut Fixture, display_id: i32, make_all: bool) -> PlaceOutcome {
        f.crafting
            .place_recipe(&mut f.inventory, &f.recipes, &f.items, display_id, make_all)
            .unwrap()
    }

    #[test]
    fn a_book_click_fills_a_shaped_recipe_from_the_inventory() {
        let mut f = Fixture::new();
        f.inventory.player_slots[36] = f.stack("minecraft:oak_planks", 5);
        f.inventory.player_slots[10] = f.stack("minecraft:oak_planks", 3);
        let outcome = fill(&mut f, 1, false);
        assert!(outcome.ghost.is_none());
        assert_eq!(f.grid(2), f.stack("minecraft:oak_planks", 1));
        assert_eq!(f.grid(5), f.stack("minecraft:oak_planks", 1));
        assert_eq!(f.grid(0), f.stack("minecraft:stick", 4));
        assert_eq!(f.total_in_storage("minecraft:oak_planks"), 6);
        for slot in [0, 2, 5] {
            assert!(outcome.changes.contains(&slot), "slot {slot}");
        }
    }

    #[test]
    fn shift_clicking_a_recipe_fills_as_many_sets_as_there_are() {
        let mut f = Fixture::new();
        f.inventory.player_slots[36] = f.stack("minecraft:oak_planks", 5);
        f.inventory.player_slots[10] = f.stack("minecraft:oak_planks", 3);
        fill(&mut f, 1, true);
        assert_eq!(f.grid(2), f.stack("minecraft:oak_planks", 4));
        assert_eq!(f.grid(5), f.stack("minecraft:oak_planks", 4));
        assert_eq!(f.total_in_storage("minecraft:oak_planks"), 0);
    }

    #[test]
    fn a_full_set_is_capped_by_the_stack_size() {
        let mut f = Fixture::new();
        f.inventory.player_slots[36] = f.stack("minecraft:milk_bucket", 1);
        for (slot, name) in [
            (37, "minecraft:sugar"),
            (38, "minecraft:wheat"),
            (39, "minecraft:egg"),
        ] {
            f.inventory.player_slots[slot] = f.stack(name, 64);
        }
        let outcome = fill(&mut f, 0, true);
        assert!(
            outcome.ghost.is_some(),
            "one bucket is not enough for three"
        );
        f.inventory.player_slots[36] = f.stack("minecraft:milk_bucket", 1);
        f.inventory.player_slots[40] = f.stack("minecraft:milk_bucket", 1);
        f.inventory.player_slots[41] = f.stack("minecraft:milk_bucket", 1);
        f.inventory.player_slots[42] = f.stack("minecraft:milk_bucket", 1);
        let outcome = fill(&mut f, 0, true);
        assert!(outcome.ghost.is_none());
        assert_eq!(f.grid(1), f.stack("minecraft:milk_bucket", 1));
        assert_eq!(f.grid(5), f.stack("minecraft:egg", 1));
        assert_eq!(f.grid(0), f.stack("minecraft:cake", 1));
    }

    #[test]
    fn a_book_click_without_the_ingredients_clears_the_grid_and_asks_for_a_ghost() {
        let mut f = Fixture::new();
        f.put_grid(&[(5, f.stack("minecraft:oak_planks", 1))]);
        let outcome = fill(&mut f, 1, false);
        assert!(matches!(
            outcome.ghost,
            Some(RecipeDisplay::Shaped {
                width: 1,
                height: 2,
                ..
            })
        ));
        assert!(f.grid(5).is_empty() && f.grid(0).is_empty());
        assert_eq!(f.total_in_storage("minecraft:oak_planks"), 1);
    }

    #[test]
    fn a_book_click_returns_the_old_grid_before_filling() {
        let mut f = Fixture::new();
        f.inventory.player_slots[36] = f.stack("minecraft:oak_planks", 2);
        f.put_grid(&[(9, f.stack("minecraft:oak_planks", 3))]);
        fill(&mut f, 1, false);
        assert!(f.grid(9).is_empty());
        assert_eq!(f.total_in_storage("minecraft:oak_planks"), 3);
        assert_eq!(f.grid(0), f.stack("minecraft:stick", 4));
    }

    #[test]
    fn shapeless_recipes_fill_the_first_cells_and_big_ones_do_not_fit_the_player_grid() {
        let mut f = Fixture::new();
        f.inventory.player_slots[36] = f.stack("minecraft:oak_planks", 1);
        fill(&mut f, 3, false);
        assert_eq!(f.grid(1), f.stack("minecraft:oak_planks", 1));
        assert_eq!(f.grid(0), f.stack("minecraft:stick", 2));

        let mut player = Crafting::default();
        let mut inventory = InventoryState::default();
        assert!(
            player
                .place_recipe(&mut inventory, &f.recipes, &f.items, 0, false)
                .is_none(),
            "a three by three recipe needs a table"
        );
        assert!(
            player
                .place_recipe(&mut inventory, &f.recipes, &f.items, 99, false)
                .is_none(),
            "unknown recipe"
        );
    }
}
