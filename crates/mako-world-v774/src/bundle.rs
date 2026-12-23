//! Bundles: what they hold, how heavy it is, which item is selected and what
//! the two mouse buttons do with them.
//!
//! How much each thing weighs is from the Minecraft Wiki (Bundle), its
//! stacks, nesting and totem also read off the real client's bar (oracle run
//! 51049433130). Scrolling, picks and click results are what recorded 1.21.11
//! sessions show (`1.21.11-bundle-tooltip`).

use mako_protocol::v774::slot::{DataComponent, Slot};

use crate::inventory::{InventoryState, max_stack_size, same_kind};
use crate::registry::ItemRegistry;

/// A bundle's room, in units that 64, 16, 1 and the largest stack size of 99
/// all divide.
pub const UNITS: u64 = 6336;
/// Data component id of `bundle_contents`.
const CONTENTS_ID: i32 = 48;
const MAX_NESTING: u8 = 8;
const GRID_CELLS: usize = 12;

pub fn is_bundle(items: &ItemRegistry, stack: &Slot) -> bool {
    !stack.is_empty()
        && !stack.removed.contains(&CONTENTS_ID)
        && u16::try_from(stack.item_id)
            .ok()
            .and_then(|id| items.name(id))
            .is_some_and(|name| name.ends_with("bundle"))
}

pub fn contents(stack: &Slot) -> &[Slot] {
    stack
        .added
        .iter()
        .find_map(|c| match c {
            DataComponent::BundleContents(held) => Some(held.as_slice()),
            _ => None,
        })
        .unwrap_or_default()
}

/// An empty bundle is the item's default, so it carries no component.
fn set_contents(stack: &mut Slot, held: Vec<Slot>) {
    stack
        .added
        .retain(|c| !matches!(c, DataComponent::BundleContents(_)));
    if !held.is_empty() {
        stack.added.push(DataComponent::BundleContents(held));
    }
}

/// The weight of one item of `stack`.
fn unit_weight(items: &ItemRegistry, stack: &Slot, depth: u8) -> u64 {
    // An empty bundle carries no contents component, so it is known by its name.
    if is_bundle(items, stack) && depth < MAX_NESTING {
        return UNITS / 16 + weight_at(items, contents(stack), depth + 1);
    }
    let mut max = max_stack_size(items, stack.item_id);
    for component in &stack.added {
        match component {
            DataComponent::MaxStackSize(value) => max = *value,
            DataComponent::Bees(bees) if !bees.is_empty() => return UNITS,
            _ => {}
        }
    }
    UNITS / u64::try_from(max).unwrap_or(1).max(1)
}

fn weight_at(items: &ItemRegistry, held: &[Slot], depth: u8) -> u64 {
    held.iter()
        .filter(|stack| !stack.is_empty())
        .map(|stack| {
            unit_weight(items, stack, depth).saturating_mul(u64::try_from(stack.count).unwrap_or(0))
        })
        .fold(0, u64::saturating_add)
}

pub fn weight(items: &ItemRegistry, held: &[Slot]) -> u64 {
    weight_at(items, held, 0)
}

/// How many of `len` stacks the tooltip shows, and so the wheel steps through.
/// Up to twelve all of them; above that a full row of four, a row of three
/// beside the count of the rest, and on top what `len` leaves over after whole
/// rows (four when nothing). Fitted to 4 to 20 stacks on the real client (oracle
/// run 51049433130).
pub fn shown(len: usize) -> usize {
    if len <= GRID_CELLS {
        len
    } else {
        3 + 4 + (len - 1) % 4 + 1
    }
}

/// The selection after the wheel moved: down (negative) goes on, up goes back.
pub fn scrolled(selected: Option<usize>, notches: i32, shown: usize) -> Option<usize> {
    if shown == 0 || notches == 0 {
        return selected;
    }
    let next = selected.map_or(-1, |index| index as i64) - i64::from(notches.signum());
    Some(if next < 0 {
        shown - 1
    } else if next >= shown as i64 {
        0
    } else {
        next as usize
    })
}

fn may_hold(items: &ItemRegistry, stack: &Slot) -> bool {
    !u16::try_from(stack.item_id)
        .ok()
        .and_then(|id| items.name(id))
        .is_some_and(|name| name.ends_with("shulker_box"))
}

/// Moves as much of `from` as fits into `bundle`, newest first.
pub fn insert(items: &ItemRegistry, bundle: &mut Slot, from: &mut Slot) {
    if from.is_empty() || !may_hold(items, from) {
        return;
    }
    let mut held = contents(bundle).to_vec();
    let room = UNITS.saturating_sub(weight(items, &held)) / unit_weight(items, from, 0).max(1);
    let moved = i32::try_from(room).unwrap_or(i32::MAX).min(from.count);
    if moved <= 0 {
        return;
    }
    let mut stack = from.clone();
    stack.count = moved;
    if max_stack_size(items, from.item_id) > 1
        && let Some(at) = held.iter().position(|other| same_kind(other, from))
    {
        stack.count += held.remove(at).count;
    }
    held.insert(0, stack);
    set_contents(bundle, held);
    from.count -= moved;
    if from.count <= 0 {
        *from = Slot::empty();
    }
}

/// Takes the selected stack out of `bundle`, the first without a selection.
pub fn remove(bundle: &mut Slot, selected: Option<usize>) -> Option<Slot> {
    let mut held = contents(bundle).to_vec();
    if held.is_empty() {
        return None;
    }
    let at = selected.filter(|&index| index < held.len()).unwrap_or(0);
    let taken = held.remove(at);
    set_contents(bundle, held);
    Some(taken)
}

/// The stack in `menu` of the open screen, if it is a bundle.
pub fn bundle_at<'a>(
    inventory: &'a InventoryState,
    items: &ItemRegistry,
    menu: i16,
) -> Option<&'a Slot> {
    let menu = usize::try_from(menu).ok()?;
    inventory
        .menu_slot(menu)
        .or_else(|| inventory.player_slots.get(menu))
        .filter(|slot| is_bundle(items, slot))
}

/// The index picked in the bundle in `menu`.
pub fn selected(inventory: &InventoryState, menu: i16) -> Option<usize> {
    inventory
        .bundle_selected
        .filter(|&(slot, _)| slot == menu)
        .map(|(_, index)| index)
}

/// A selection the server has to hear of: the menu slot and the index, -1 for
/// none.
pub type Selection = (i16, i32);

/// The wheel with the pointer on `hovered`. The first value is true when a
/// filled bundle took the wheel.
pub fn wheel(
    inventory: &mut InventoryState,
    items: &ItemRegistry,
    hovered: Option<i16>,
    notches: i32,
) -> (bool, Option<Selection>) {
    let Some(menu) = hovered else {
        return (false, None);
    };
    let held = bundle_at(inventory, items, menu).map_or(0, |slot| contents(slot).len());
    if held == 0 {
        return (false, None);
    }
    let before = selected(inventory, menu);
    match scrolled(before, notches, shown(held)) {
        Some(index) if before != Some(index) => {
            inventory.bundle_selected = Some((menu, index));
            (true, Some((menu, index as i32)))
        }
        _ => (true, None),
    }
}

/// Leaves the bundle in `menu`: any pick on it is gone, and the server hears
/// so whether or not there was one.
fn leave(inventory: &mut InventoryState, items: &ItemRegistry, menu: i16) -> Option<Selection> {
    if selected(inventory, menu).is_some() {
        inventory.bundle_selected = None;
    }
    bundle_at(inventory, items, menu).map(|_| (menu, -1))
}

/// The pointer is now on `hovered`: the bundle it was on before is left. A
/// slot that no longer holds a bundle has nothing to tell the server about.
pub fn follow_pointer(
    inventory: &mut InventoryState,
    items: &ItemRegistry,
    hovered: Option<i16>,
) -> Option<Selection> {
    let now = hovered.filter(|&menu| bundle_at(inventory, items, menu).is_some());
    let before = std::mem::replace(&mut inventory.bundle_hover, now);
    let before = before.filter(|&menu| now != Some(menu))?;
    leave(inventory, items, before)
}

/// The screen closes.
pub fn close(inventory: &mut InventoryState, items: &ItemRegistry) -> Option<Selection> {
    let hovered = inventory.bundle_hover.take();
    let selection = hovered.and_then(|menu| leave(inventory, items, menu));
    inventory.bundle_selected = None;
    selection
}

/// Before a click or key that moves the whole stack in `menu`.
pub fn before_move(
    inventory: &mut InventoryState,
    items: &ItemRegistry,
    menu: i16,
) -> Option<Selection> {
    // The click may already have moved the bundle away from the slot.
    let hovered = inventory.bundle_hover == Some(menu);
    leave(inventory, items, menu).or_else(|| hovered.then_some((menu, -1)))
}

/// After a click that takes from or places on the stack under the pointer,
/// which ends the pick without a packet.
pub fn after_click(inventory: &mut InventoryState, hovered: Option<i16>) {
    if hovered.is_some_and(|menu| selected(inventory, menu).is_some()) {
        inventory.bundle_selected = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tooltip_keeps_whole_rows_and_a_cell_for_the_rest() {
        assert_eq!(
            [0, 1, 4, 5, 8, 9, 11, 12, 13, 14, 15, 16, 17, 20].map(shown),
            [0, 1, 4, 5, 8, 9, 11, 12, 8, 9, 10, 11, 8, 11]
        );
    }

    #[test]
    fn the_wheel_goes_round_the_shown_stacks() {
        assert_eq!(scrolled(None, -1, 3), Some(0));
        assert_eq!(scrolled(None, 1, 3), Some(2));
        assert_eq!(scrolled(Some(2), -1, 3), Some(0));
        assert_eq!(scrolled(Some(0), 1, 3), Some(2));
    }

    #[test]
    fn an_empty_bundle_inside_takes_a_sixteenth() {
        let items = ItemRegistry::from_items_report(
            br#"{"minecraft:bundle":{"components":{"minecraft:max_stack_size":1}}}"#,
        )
        .expect("items");
        let inner = Slot {
            count: 1,
            item_id: i32::from(items.index("minecraft:bundle").expect("known")),
            added: Vec::new(),
            removed: Vec::new(),
        };
        assert_eq!(weight(&items, &[inner]), UNITS / 16);
    }
}
