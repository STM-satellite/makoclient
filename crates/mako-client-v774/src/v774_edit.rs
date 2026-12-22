//! The one-line text box of the menus (the creative and recipe book searches,
//! the anvil name), measured from frames of the real 1.21.11 client.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use mako_inventory::text_edit::{Clipboard, EditKey, TextEdit};
use mako_render::{Ui, rgb};
use winit::keyboard::KeyCode;

use crate::clipboard::SystemClipboard;
use crate::text_field::{blink, edit_key};
use crate::v774_containers::{TEXT_SIZE, label};

/// The modifiers held with a key.
#[derive(Debug, Clone, Copy, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
}

thread_local! {
    /// Opened at the first cut, copy or paste and kept, so what was copied stays.
    static CLIPBOARD: RefCell<Option<SystemClipboard>> = const { RefCell::new(None) };
}

#[derive(Debug)]
pub struct Field {
    edit: TextEdit,
    text: String,
    max: usize,
    /// The first character shown, moved only when the followed end leaves the box.
    scroll: Cell<usize>,
    opened: Instant,
}

impl Field {
    pub fn new(max: usize) -> Self {
        Self {
            edit: TextEdit::new(max),
            text: String::new(),
            max,
            scroll: Cell::new(0),
            opened: Instant::now(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set(&mut self, text: &str) {
        self.edit.set(text);
        self.text = self.edit.text();
        self.scroll.set(0);
    }

    pub fn clear(&mut self) {
        self.set("");
    }

    /// One key press with the box focused. True when the text changed.
    pub fn key(&mut self, code: KeyCode, typed: Option<&str>, mods: Mods) -> bool {
        if matches!(
            edit_key(code, mods.ctrl),
            Some(EditKey::Copy | EditKey::Cut | EditKey::Paste)
        ) {
            CLIPBOARD.with_borrow_mut(|clipboard| {
                let clipboard = clipboard.get_or_insert_with(SystemClipboard::new);
                self.key_with(code, typed, mods, clipboard)
            })
        } else {
            self.key_with(code, typed, mods, &mut Board::default())
        }
    }

    fn key_with(
        &mut self,
        code: KeyCode,
        typed: Option<&str>,
        Mods { ctrl, shift }: Mods,
        clipboard: &mut dyn Clipboard,
    ) -> bool {
        let command = match code {
            KeyCode::Backspace => Some(EditKey::Backspace),
            _ => edit_key(code, ctrl),
        };
        match command {
            Some(command) => {
                self.edit.apply(command, ctrl, shift, clipboard);
            }
            None => {
                self.edit.insert(typed.unwrap_or_default());
            }
        }
        let text = self.edit.text();
        let changed = text != self.text;
        self.text = text;
        changed
    }

    fn part(&self, from: usize, to: usize) -> &str {
        let byte = |at| {
            self.text
                .char_indices()
                .nth(at)
                .map_or(self.text.len(), |(byte, _)| byte)
        };
        &self.text[byte(from)..byte(to.max(from))]
    }

    /// Draws the text with its glyph tops at `y`; `ground` is the colour of
    /// the box behind it, which the selection turns blue. `rows` is how far the
    /// cursor and selection reach, from the row above the glyphs.
    pub fn draw(
        &self,
        ui: &mut Ui,
        (x, y, width, rows): (f32, f32, f32, f32),
        color: u32,
        ground: u32,
        focused: bool,
    ) {
        let count = self.edit.len();
        let cursor = self.edit.cursor().min(count);
        let anchor = self.edit.selection().map_or(
            cursor,
            |(from, to)| {
                if from == cursor { to } else { from }
            },
        );
        let measure = |ui: &mut Ui, from, to| {
            ui.text_width(self.part(from, to), TEXT_SIZE, mako_render::Weight::Regular)
        };
        // Like the real box, the view follows the fixed end of a selection.
        let mut start = self.scroll.get().min(anchor);
        while start < anchor && measure(ui, start, anchor) > width {
            start += 1;
        }
        self.scroll.set(start);
        let mut end = start;
        while end < count && measure(ui, start, end + 1) <= width {
            end += 1;
        }
        label(ui, x, y, self.part(start, end), color, true);
        let place = |ui: &mut Ui, at: usize| {
            if at < start {
                x
            } else if at > end {
                x + width
            } else {
                x + measure(ui, start, at)
            }
        };
        if anchor != cursor {
            let (a, b) = (place(ui, cursor), place(ui, anchor) - 1.0);
            let (left, right) = (a.min(b), a.max(b));
            ui.rect(left, y - 1.0, right - left, rows, rgb(ground | 0xff), 0.0);
            let (from, to) = (
                cursor.min(anchor).clamp(start, end),
                cursor.max(anchor).clamp(start, end),
            );
            let at = place(ui, from);
            let shadow = ((color & 0xfcfcfc) >> 2) | 0xff;
            crate::v774_containers::shadowed(ui, at, y, self.part(from, to), color, shadow);
        }
        if !focused || !blink(self.opened.elapsed().as_millis()) || !(start..=end).contains(&cursor)
        {
            return;
        }
        let at = place(ui, cursor);
        if cursor < count || count >= self.max {
            ui.rect(at, y - 1.0, 1.0, rows, rgb(color), 0.0);
        } else {
            label(ui, at, y, "_", color, true);
        }
    }
}

/// A clipboard for the keys that never reach the system's.
#[derive(Default)]
struct Board(String);

impl Clipboard for Board {
    fn get(&mut self) -> Option<String> {
        Some(self.0.clone())
    }

    fn set(&mut self, text: &str) {
        self.0 = text.to_owned();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_keys_work_in_the_middle_of_the_text() {
        let mut field = Field::new(10);
        let press = |field: &mut Field, code, typed, ctrl, shift| {
            field.key(code, typed, Mods { ctrl, shift })
        };
        assert!(press(
            &mut field,
            KeyCode::KeyA,
            Some("stairs"),
            false,
            false
        ));
        assert!(!press(&mut field, KeyCode::ArrowLeft, None, false, false));
        assert!(press(&mut field, KeyCode::Backspace, None, false, false));
        assert_eq!(field.text(), "stais");
        assert!(!press(&mut field, KeyCode::KeyA, None, true, false));
        assert!(press(&mut field, KeyCode::KeyX, Some("x"), false, false));
        assert_eq!(field.text(), "x");
        assert!(press(
            &mut field,
            KeyCode::KeyA,
            Some("abcdefghijkl"),
            false,
            false
        ));
        assert_eq!(field.text(), "xabcdefghi");
    }
}
