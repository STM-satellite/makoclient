//! What the mouse and keys do on a container screen, and the click packets
//! they produce: the screen side of [`crate::menu_click`].
//!
//! A click with an empty cursor is sent at once; with an item on the cursor a
//! press starts a drag, and the click (or the drag's start, one packet per
//! slot, and end) goes out when the button is released. A double click sends a
//! pick-up-all on release. Number keys, the off hand key and the drop key act
//! on the slot under the mouse.

use mako_protocol::v774::entities::serverbound::{ContainerClick, HashedSlot};
use mako_protocol::v774::slot::Slot;

use crate::inventory::InventoryState;
use crate::menu_click::{
    Layout, MODE_PICKUP, MODE_PICKUP_ALL, MODE_QUICK_CRAFT, MODE_QUICK_MOVE, MODE_SWAP, MODE_THROW,
    MenuCopy, OFFHAND_BUTTON, OUTSIDE, changed_slot_order,
};
use crate::registry::ItemRegistry;

/// The pointer is over no slot and not outside the window.
pub const NO_SLOT: i16 = -1;

/// One click the screen sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClickOp {
    pub slot: i16,
    pub button: i8,
    pub mode: i32,
    /// For the last packet of a drag: the slots it covered.
    pub drag: Option<Vec<usize>>,
}

impl ClickOp {
    fn plain(slot: i16, button: i8, mode: i32) -> Self {
        Self {
            slot,
            button,
            mode,
            drag: None,
        }
    }
}

/// The header (0 start, 1 add slot, 2 end) and type (0 even split, 1 one each)
/// of a drag packet button.
fn quick_craft_button(header: i8, one_each: bool) -> i8 {
    (header & 3) | (i8::from(one_each) << 2)
}

#[derive(Debug, Default)]
pub struct MenuPointer {
    dragging: bool,
    drag_button: i8,
    drag_slots: Vec<usize>,
    skip_release: bool,
    double: bool,
    last_quick_moved: Slot,
}

impl MenuPointer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets a drag in progress, for when the screen closes.
    pub fn reset(&mut self) {
        self.dragging = false;
        self.drag_slots.clear();
        self.skip_release = false;
        self.double = false;
    }

    pub fn dragging(&self) -> bool {
        self.dragging
    }

    /// A mouse press on `slot` (a menu index, [`OUTSIDE`] or [`NO_SLOT`]).
    pub fn press(
        &mut self,
        inventory: &InventoryState,
        layout: Layout,
        slot: i16,
        button: i8,
        shift: bool,
        double: bool,
    ) -> Vec<ClickOp> {
        self.double = double;
        self.skip_release = false;
        if (button != 0 && button != 1) || slot == NO_SLOT {
            return Vec::new();
        }
        if self.dragging {
            return Vec::new();
        }
        if inventory.cursor.is_empty() {
            let quick = slot != OUTSIDE && shift;
            let mode = if quick {
                MODE_QUICK_MOVE
            } else if slot == OUTSIDE {
                MODE_THROW
            } else {
                MODE_PICKUP
            };
            if quick {
                self.remember_quick_moved(inventory, layout, slot);
            }
            self.skip_release = true;
            return vec![ClickOp::plain(slot, button, mode)];
        }
        self.dragging = true;
        self.drag_button = button;
        self.drag_slots.clear();
        Vec::new()
    }

    fn remember_quick_moved(&mut self, inventory: &InventoryState, layout: Layout, slot: i16) {
        self.last_quick_moved = usize::try_from(slot)
            .ok()
            .and_then(|menu| layout.slot(inventory, menu))
            .cloned()
            .unwrap_or_default();
    }

    /// The mouse moved over `slot` with a button held.
    pub fn drag(
        &mut self,
        inventory: &InventoryState,
        items: &ItemRegistry,
        layout: Layout,
        slot: i16,
    ) {
        if !self.dragging {
            return;
        }
        let Ok(menu) = usize::try_from(slot) else {
            return;
        };
        if self.drag_slots.contains(&menu) {
            return;
        }
        if layout.can_drag_to(inventory, items, menu, self.drag_slots.len()) {
            self.drag_slots.push(menu);
        }
    }

    /// Takes the second release of a shift double click over `slot`, if this
    /// is one: the stack whose likes are then moved, slot by slot.
    pub fn take_double_shift(
        &mut self,
        layout: Layout,
        slot: i16,
        button: i8,
        shift: bool,
    ) -> Option<Slot> {
        let menu = usize::try_from(slot).ok()?;
        if !(self.double && shift && button == 0 && layout.can_pick_up_all_from(menu)) {
            return None;
        }
        self.double = false;
        Some(self.last_quick_moved.clone())
    }

    /// A mouse release over `slot`.
    pub fn release(
        &mut self,
        inventory: &InventoryState,
        layout: Layout,
        slot: i16,
        button: i8,
        shift: bool,
    ) -> Vec<ClickOp> {
        let on_slot = slot >= 0;
        if self.double && on_slot && button == 0 && layout.can_pick_up_all_from(slot as usize) {
            self.double = false;
            let mut out = Vec::new();
            if shift {
                if !self.last_quick_moved.is_empty() {
                    for menu in 0..layout.slot_count() {
                        let Some(held) = layout.slot(inventory, menu) else {
                            continue;
                        };
                        if !held.is_empty()
                            && crate::inventory::same_kind(held, &self.last_quick_moved)
                            && layout.same_inventory(menu, slot as usize)
                        {
                            out.push(ClickOp::plain(menu as i16, button, MODE_QUICK_MOVE));
                        }
                    }
                }
            } else {
                out.push(ClickOp::plain(slot, button, MODE_PICKUP_ALL));
            }
            return out;
        }
        if self.dragging && self.drag_button != button {
            self.reset();
            self.skip_release = true;
            return Vec::new();
        }
        if self.skip_release {
            self.skip_release = false;
            return Vec::new();
        }
        let mut out = Vec::new();
        if self.dragging && !self.drag_slots.is_empty() {
            let one_each = self.drag_button == 1;
            out.push(ClickOp::plain(
                OUTSIDE,
                quick_craft_button(0, one_each),
                MODE_QUICK_CRAFT,
            ));
            for &menu in &self.drag_slots {
                out.push(ClickOp::plain(
                    menu as i16,
                    quick_craft_button(1, one_each),
                    MODE_QUICK_CRAFT,
                ));
            }
            out.push(ClickOp {
                slot: OUTSIDE,
                button: quick_craft_button(2, one_each),
                mode: MODE_QUICK_CRAFT,
                drag: Some(self.drag_slots.clone()),
            });
        } else if !inventory.cursor.is_empty() && slot != NO_SLOT {
            let quick = slot != OUTSIDE && shift;
            if quick {
                self.remember_quick_moved(inventory, layout, slot);
            }
            let mode = if quick { MODE_QUICK_MOVE } else { MODE_PICKUP };
            out.push(ClickOp::plain(slot, button, mode));
        }
        self.dragging = false;
        self.drag_slots.clear();
        out
    }

    /// A number key (`hotbar` 0 to 8) or the off hand key ([`OFFHAND_BUTTON`])
    /// pressed over `hover`.
    pub fn key_swap(&self, inventory: &InventoryState, hover: i16, hotbar: i8) -> Option<ClickOp> {
        if !inventory.cursor.is_empty() || hover < 0 {
            return None;
        }
        debug_assert!((0..9).contains(&hotbar) || hotbar == OFFHAND_BUTTON);
        Some(ClickOp::plain(hover, hotbar, MODE_SWAP))
    }

    /// The drop key over `hover`; control drops the whole stack.
    pub fn key_drop(
        &self,
        inventory: &InventoryState,
        layout: Layout,
        hover: i16,
        control: bool,
    ) -> Option<ClickOp> {
        let held = layout.slot(inventory, usize::try_from(hover).ok()?)?;
        if held.is_empty() || !inventory.cursor.is_empty() {
            return None;
        }
        Some(ClickOp::plain(hover, i8::from(control), MODE_THROW))
    }
}

pub fn hashed_slot(slot: &Slot, lookups: &crate::registry::RegistryLookups) -> Option<HashedSlot> {
    if slot.is_empty() {
        return None;
    }
    Some(HashedSlot {
        item_id: slot.item_id,
        item_count: slot.count,
        components: crate::component_hash::slot_components(slot, lookups),
        remove_components: Vec::new(),
    })
}

/// Plays `op` out on the open menu and returns the click packet for it,
/// with the changed slots in the order the game lists them. Menus whose rules
/// are not known (`layout` is `None`) send the click as it is and wait for the
/// server.
pub fn build_click(
    inventory: &mut InventoryState,
    items: &ItemRegistry,
    layout: Option<Layout>,
    op: &ClickOp,
    hash: &dyn Fn(&Slot) -> Option<HashedSlot>,
) -> ContainerClick {
    let (container_id, state_id) = inventory
        .open_container
        .as_ref()
        .map_or((0, inventory.player_state_id), |open| {
            (open.id, open.state_id)
        });
    let mut changed: Vec<i16> = Vec::new();
    let mut after: Vec<Slot> = Vec::new();
    if let Some(layout) = layout {
        let mut menu = MenuCopy::of(inventory, layout, items);
        let before = menu.slots.clone();
        match (&op.drag, op.mode) {
            (Some(slots), _) => menu.finish_drag(slots, op.button & 4 != 0),
            (None, MODE_QUICK_CRAFT) => {}
            (None, _) => menu.click(op.slot, op.button, op.mode),
        }
        changed = menu.commit(inventory, &before);
        after = menu.slots;
    }
    let changed_slots = changed_slot_order(&changed)
        .into_iter()
        .map(|index| (index, hash(&after[index as usize])))
        .collect();
    ContainerClick {
        container_id,
        state_id,
        slot: op.slot,
        button: op.button,
        mode: op.mode,
        changed_slots,
        cursor: hash(&inventory.cursor),
    }
}
