//! One input handler for the menu in both games.

use mako_inventory::text_edit::{Clipboard, EditKey};
use winit::keyboard::KeyCode;

use super::{ModMenu, Outcome, Viewport};
use crate::hud_mods::HudFrame;
use crate::mods::Mods;
use crate::text_field;
use crate::v774_mod_menu::MenuInput;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handled {
    /// Nothing else to do.
    Done,
    /// Options may have changed.
    Changed,
    Outcome(Outcome),
}

pub struct Held {
    pub shift: bool,
    pub ctrl: bool,
}

impl ModMenu {
    pub fn handle(
        &mut self,
        input: MenuInput<'_>,
        view: Viewport,
        mods: &mut Mods,
        frame: &HudFrame,
        held: Held,
        clipboard: &mut dyn Clipboard,
    ) -> Handled {
        match input {
            MenuInput::Button { button, pressed } if self.capturing() => {
                let code = crate::keybinds::input_code(None, Some(button));
                Handled::Outcome(self.capture(code, pressed, mods))
            }
            MenuInput::Key {
                code,
                pressed,
                repeat,
                ..
            } if self.capturing() => {
                if repeat {
                    return Handled::Done;
                }
                let code = crate::keybinds::input_code(Some(code), None);
                Handled::Outcome(self.capture(code, pressed, mods))
            }
            MenuInput::Cursor { x, y } => {
                self.cursor(x, y, view, mods, frame);
                Handled::Changed
            }
            MenuInput::Button {
                button,
                pressed: true,
            } => Handled::Outcome(self.press(button, view, mods, frame)),
            MenuInput::Button {
                button,
                pressed: false,
            } => {
                self.release(button, mods);
                Handled::Changed
            }
            MenuInput::Wheel(delta) => {
                self.scroll(delta, held.shift, view, mods, frame);
                Handled::Done
            }
            MenuInput::Key {
                code,
                text,
                pressed,
                repeat,
            } => {
                if !pressed || (repeat && code == KeyCode::ShiftRight) {
                    return Handled::Done;
                }
                if held.ctrl && code == KeyCode::KeyZ && self.undo(mods) {
                    return Handled::Done;
                }
                let edit = match code {
                    KeyCode::Backspace => Some(EditKey::Backspace),
                    _ => text_field::edit_key(code, held.ctrl),
                };
                if let Some(edit) = edit
                    && self.edit_search(edit, held.ctrl, held.shift, clipboard)
                {
                    return Handled::Done;
                }
                Handled::Outcome(self.key(code, text, held.shift, mods))
            }
        }
    }
}
