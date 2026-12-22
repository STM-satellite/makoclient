//! What a use click on an animal does to the item in either hand.

use mako_protocol::v774::slot::{DataComponent, Slot};

use super::{HOTBAR_MENU_FIRST, MAIN_HAND, Output, Session, SessionError};
use crate::save::GameMode;

const OFFHAND_MENU_SLOT: usize = 45;

impl Session {
    fn hand_menu_slot(&self, hand: i32) -> usize {
        if hand == MAIN_HAND {
            HOTBAR_MENU_FIRST + usize::from(self.inventory.held_slot.min(8))
        } else {
            OFFHAND_MENU_SLOT
        }
    }

    fn hand_slot(&self, hand: i32) -> &Slot {
        &self.inventory.player_slots[self.hand_menu_slot(hand)]
    }

    /// Item ids in the main and off hand, 0 for an empty one.
    pub(crate) fn held_ids(&self) -> [i32; 2] {
        [0, 1].map(|hand| {
            let slot = self.hand_slot(hand);
            if slot.is_empty() { 0 } else { slot.item_id }
        })
    }

    /// The name of the item in `hand`.
    pub(crate) fn hand_item_name(&self, hand: i32) -> Option<String> {
        let slot = self.hand_slot(hand);
        if slot.is_empty() {
            return None;
        }
        let index = u16::try_from(slot.item_id).ok()?;
        self.config.items.name(index).map(str::to_owned)
    }

    /// Uses up one item from `hand` in survival.
    pub(crate) fn spend_held(&mut self, hand: i32, out: &mut Output) -> Result<(), SessionError> {
        if self.config.game_mode != GameMode::Survival {
            return Ok(());
        }
        let menu = self.hand_menu_slot(hand);
        let slot = &mut self.inventory.player_slots[menu];
        if slot.is_empty() {
            return Ok(());
        }
        slot.count -= 1;
        if slot.count <= 0 {
            *slot = Slot::empty();
        }
        self.send_slot_updates(&[menu], out)
    }

    /// One point of wear on the tool in `hand`, which breaks at `durability`.
    pub(crate) fn wear_held(
        &mut self,
        hand: i32,
        durability: i32,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if self.config.game_mode != GameMode::Survival {
            return Ok(());
        }
        let menu = self.hand_menu_slot(hand);
        let slot = &mut self.inventory.player_slots[menu];
        if slot.is_empty() {
            return Ok(());
        }
        let worn = slot
            .added
            .iter()
            .find_map(|component| match component {
                DataComponent::Damage(damage) => Some(*damage),
                _ => None,
            })
            .unwrap_or(0)
            .saturating_add(1);
        slot.added
            .retain(|component| !matches!(component, DataComponent::Damage(_)));
        if worn >= durability {
            *slot = Slot::empty();
        } else {
            slot.added.push(DataComponent::Damage(worn));
        }
        self.send_slot_updates(&[menu], out)
    }

    /// Uses up one of the container in `hand` and hands over the filled one. What does not fit
    /// in the inventory is returned to be dropped.
    pub(crate) fn fill_held(
        &mut self,
        hand: i32,
        filled: &str,
        out: &mut Output,
    ) -> Result<Option<Slot>, SessionError> {
        let Some(item_id) = self.config.items.index(filled).map(i32::from) else {
            return Ok(None);
        };
        let stack = Slot {
            count: 1,
            item_id,
            added: Vec::new(),
            removed: Vec::new(),
        };
        let menu = self.hand_menu_slot(hand);
        let creative = self.config.game_mode == GameMode::Creative;
        if creative
            && self
                .inventory
                .player_slots
                .iter()
                .any(|slot| !slot.is_empty() && slot.item_id == item_id)
        {
            return Ok(None);
        }
        if !creative {
            if self.inventory.player_slots[menu].count <= 1 {
                self.inventory.player_slots[menu] = stack;
                self.send_slot_updates(&[menu], out)?;
                return Ok(None);
            }
            self.spend_held(hand, out)?;
        }
        let (changed, rest) = self.inventory.insert_stack(stack, &self.config.items);
        self.send_slot_updates(&changed, out)?;
        Ok((!rest.is_empty() && !creative).then_some(rest))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mako_world_v774::ItemRegistry;

    use super::*;
    use crate::v774::session::ServerConfig;

    const ITEMS: &[u8] = br#"{"minecraft:air": {}, "minecraft:bucket": {},
        "minecraft:milk_bucket": {}, "minecraft:shears": {}}"#;

    fn session(item: &str, count: i32) -> Session {
        let items = ItemRegistry::from_items_report(ITEMS).unwrap();
        let item_id = i32::from(items.index(item).unwrap());
        let mut session = Session::new(ServerConfig {
            game_mode: GameMode::Survival,
            items: Arc::new(items),
            ..Default::default()
        });
        session.inventory.player_slots[HOTBAR_MENU_FIRST] = Slot {
            count,
            item_id,
            added: Vec::new(),
            removed: Vec::new(),
        };
        session
    }

    #[test]
    fn a_milked_bucket_becomes_milk_and_a_stack_keeps_the_rest() {
        let mut out = Output::default();
        let mut one = session("minecraft:bucket", 1);
        assert_eq!(
            one.fill_held(0, "minecraft:milk_bucket", &mut out).unwrap(),
            None
        );
        assert_eq!(
            one.hand_item_name(0).as_deref(),
            Some("minecraft:milk_bucket")
        );
        let mut two = session("minecraft:bucket", 2);
        two.fill_held(0, "minecraft:milk_bucket", &mut out).unwrap();
        assert_eq!(two.hand_item_name(0).as_deref(), Some("minecraft:bucket"));
        assert_eq!(two.hand_slot(0).count, 1);
        let milk = two.config.items.index("minecraft:milk_bucket").unwrap();
        assert!(
            two.inventory
                .player_slots
                .iter()
                .any(|slot| slot.item_id == i32::from(milk) && !slot.is_empty())
        );
    }

    #[test]
    fn shears_wear_out() {
        let mut out = Output::default();
        let mut session = session("minecraft:shears", 1);
        session.wear_held(0, 2, &mut out).unwrap();
        assert_eq!(session.hand_slot(0).added, vec![DataComponent::Damage(1)]);
        session.wear_held(0, 2, &mut out).unwrap();
        assert!(session.hand_slot(0).is_empty());
    }
}
