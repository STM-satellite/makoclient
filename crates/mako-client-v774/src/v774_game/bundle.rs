//! The bundle the pointer is on: hands the wheel, clicks and pointer moves to
//! the bundle rules and sends their `Select Bundle Item` packets.

use mako_protocol::v774::entities::serverbound::ContainerClick;
use mako_protocol::v774::slot::serverbound::SelectBundleItem;
use mako_world_v774::bundle::{self, Selection};
use mako_world_v774::menu_click::{MODE_QUICK_MOVE, MODE_SWAP};

use super::*;

impl Game {
    /// The menu slot under the pointer, whatever screen is showing it.
    pub(super) fn bundle_hovered(&mut self) -> Option<i16> {
        if !self.inventory_open {
            return None;
        }
        let (size, cursor) = self.gui_geometry();
        if let Some(creative) = &self.creative {
            return creative
                .survival_menu_at(cursor, size)
                .map(|menu| menu as i16);
        }
        if self.containers.is_open(&self.world.inventory) {
            return self.containers.hovered();
        }
        let layout = self.recipe_book.layout(size.0);
        let table = table_open(&self.world.inventory);
        let slot = Self::menu_slot_under(cursor, size, layout, table);
        (slot >= 0).then_some(slot)
    }

    /// The creative screen's slots all answer to the number 0, as recorded.
    fn send_selection(&mut self, selection: Option<Selection>) {
        let Some((menu, index)) = selection else {
            return;
        };
        let slot_id = if self.creative.is_some() {
            0
        } else {
            i32::from(menu)
        };
        self.send(
            &SelectBundleItem {
                slot_id,
                selected_item_index: index,
            },
            "a bundle selection",
        );
    }

    /// The wheel over a bundle steps through what it holds; true when it did.
    pub(super) fn bundle_wheel(&mut self, notches: i32) -> bool {
        let hovered = self.bundle_hovered();
        let (taken, selection) = bundle::wheel(
            &mut self.world.inventory,
            &self.assets.items,
            hovered,
            notches,
        );
        self.send_selection(selection);
        taken
    }

    pub(super) fn bundle_close(&mut self) {
        let selection = bundle::close(&mut self.world.inventory, &self.assets.items);
        self.send_selection(selection);
    }

    /// A click that moves the whole stack unselects first.
    pub(super) fn bundle_before_click(&mut self, click: &ContainerClick) {
        if matches!(click.mode, MODE_QUICK_MOVE | MODE_SWAP) {
            self.bundle_before_move_in(click.slot);
        }
    }

    fn bundle_before_move_in(&mut self, menu: i16) {
        let selection = bundle::before_move(&mut self.world.inventory, &self.assets.items, menu);
        self.send_selection(selection);
    }

    pub(super) fn bundle_follow_pointer(&mut self) {
        let hovered = self.bundle_hovered();
        let selection =
            bundle::follow_pointer(&mut self.world.inventory, &self.assets.items, hovered);
        self.send_selection(selection);
    }

    /// The creative screen's shift click and swap keys, on the slot under the
    /// pointer.
    pub(super) fn bundle_before_move(&mut self) {
        if let Some(menu) = self.bundle_hovered() {
            self.bundle_before_move_in(menu);
        }
    }

    /// A click takes from or places on the stack under the pointer.
    pub(super) fn bundle_after_click(&mut self) {
        let hovered = self.bundle_hovered();
        bundle::after_click(&mut self.world.inventory, hovered);
        self.bundle_follow_pointer();
    }
}
