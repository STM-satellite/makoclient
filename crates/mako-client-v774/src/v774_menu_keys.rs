//! What a key or an extra mouse button does over a slot of an open menu, by
//! the player's bindings.

use winit::keyboard::KeyCode;

use crate::keybinds::{Action, Bind, KeyBinds};
use crate::v774_creative::SlotKey;
use crate::v774_settings::{ModernBind, ModernOptions};

/// Every menu use of one input. An input can have several; the screen takes
/// the first that applies: the swap (off hand, then hotbar) with an empty
/// cursor, then pick block and drop over a filled slot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BoundInput {
    pub swap: Option<SlotKey>,
    pub pick: bool,
    pub drop: bool,
}

impl BoundInput {
    pub fn of(bind: Bind, keys: &KeyBinds, modern: &ModernOptions) -> Self {
        if bind == Bind::None {
            return Self::default();
        }
        let hotbar = (0..9u8)
            .find(|&slot| keys.get(Action::Hotbar(slot)) == bind)
            .map(SlotKey::Hotbar);
        let offhand = (modern.bind(ModernBind::SwapOffhand) == bind).then_some(SlotKey::Offhand);
        Self {
            swap: offhand.or(hotbar),
            pick: keys.get(Action::PickBlock) == bind,
            drop: keys.get(Action::Drop) == bind,
        }
    }

    pub fn key(code: KeyCode, keys: &KeyBinds, modern: &ModernOptions) -> Self {
        Self::of(Bind::Key(code), keys, modern)
    }

    pub fn is_none(self) -> bool {
        self == Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rebound_key_and_a_mouse_bound_slot_are_followed() {
        let mut keys = KeyBinds::default();
        let modern = ModernOptions::default();
        keys.set(Action::Hotbar(0), Bind::Key(KeyCode::KeyR))
            .expect("bind");
        keys.set(Action::Hotbar(1), Bind::Mouse(3)).expect("bind");
        let rebound = BoundInput::key(KeyCode::KeyR, &keys, &modern);
        assert_eq!(rebound.swap, Some(SlotKey::Hotbar(0)));
        assert!(BoundInput::key(KeyCode::Digit1, &keys, &modern).is_none());
        let mouse = BoundInput::of(Bind::Mouse(3), &keys, &modern);
        assert_eq!(mouse.swap, Some(SlotKey::Hotbar(1)));
        assert!(BoundInput::of(Bind::Mouse(2), &keys, &modern).pick);
    }
}
