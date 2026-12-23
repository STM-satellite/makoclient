//! The game mode switcher of F3+F4. Sizes and places are measured from a real 1.21.11 frame.

use std::collections::HashMap;

use mako_render::ui::{Ui, Weight};
use mako_render::{rgb, rgba};

use crate::v774_chat::shadowed_text;
use crate::v774_containers::{Background, ContainerTextures, Sprite, draw_item};
use crate::v774_hud::SlotIcon;

/// The modes in the order of the slots: game mode, language key and item.
pub const MODES: [(i8, &str, &str); 4] = [
    (1, "gameMode.creative", "minecraft:grass_block"),
    (0, "gameMode.survival", "minecraft:iron_sword"),
    (2, "gameMode.adventure", "minecraft:map"),
    (3, "gameMode.spectator", "minecraft:ender_eye"),
];
const PANEL: (f32, f32) = (125.0, 75.0);
const SLOT: f32 = 26.0;
const SLOT_STEP: f32 = 31.0;
const TEXT_SIZE: f32 = 8.0;
const AQUA: u32 = 0x55ffff;
const WHITE: u32 = 0xffffff;

#[derive(Debug, Default)]
pub struct Switcher {
    selected: Option<usize>,
}

impl Switcher {
    pub fn is_open(&self) -> bool {
        self.selected.is_some()
    }

    /// F4 with the debug key held: opens on the mode played before (else creative, or survival
    /// from creative), and steps to the next one once open.
    pub fn press(&mut self, current: i8, previous: Option<i8>) {
        self.selected = Some(match self.selected {
            Some(at) => (at + 1) % MODES.len(),
            None => {
                let mode = previous.unwrap_or(if current == 1 { 0 } else { 1 });
                MODES.iter().position(|m| m.0 == mode).unwrap_or(0)
            }
        });
    }

    /// Closes the switcher and gives the mode it stood on.
    pub fn close(&mut self) -> Option<i8> {
        self.selected.take().map(|at| MODES[at].0)
    }

    pub fn draw(
        &self,
        ui: &mut Ui,
        textures: &ContainerTextures,
        icons: [SlotIcon; 4],
        lang: &HashMap<String, String>,
        key: &str,
    ) {
        let Some(selected) = self.selected else {
            return;
        };
        let (width, height) = ui.size();
        let (middle_x, middle_y) = ((width / 2.0).floor(), (height / 2.0).floor());
        let text = |key: &str| lang.get(key).map_or(key, String::as_str).to_string();
        if let Some([x, y, ..]) = textures.sheet(Background::GameModeSwitcher) {
            ui.sprite(
                middle_x - 62.0,
                middle_y - 58.0,
                PANEL.0,
                PANEL.1,
                [x, y, PANEL.0, PANEL.1],
                rgb(WHITE),
            );
        }
        let title = text(MODES[selected].1);
        let title_width = ui.text_width(&title, TEXT_SIZE, Weight::Regular);
        let title_x = middle_x - (title_width / 2.0).floor();
        shadowed_text(ui, title_x, middle_y - 51.0, &title, WHITE);
        let next = text("debug.gamemodes.select_next").replacen("%s", "", 1);
        let key_width = ui.text_width(key, TEXT_SIZE, Weight::Regular);
        let next_width = ui.text_width(&next, TEXT_SIZE, Weight::Regular);
        let next_x = middle_x - ((key_width + next_width) / 2.0).floor();
        shadowed_text(ui, next_x, middle_y + 5.0, key, AQUA);
        shadowed_text(ui, next_x + key_width, middle_y + 5.0, &next, WHITE);
        for (at, icon) in icons.into_iter().enumerate() {
            let x = middle_x - 59.0 + SLOT_STEP * at as f32;
            let y = middle_y - 31.0;
            if let Some(src) = textures.sprite(Sprite::GameModeSlot) {
                ui.sprite(x, y, SLOT, SLOT, src, rgb(WHITE));
            }
            if at == selected
                && let Some(src) = textures.sprite(Sprite::GameModeSelection)
            {
                ui.sprite(x, y, SLOT, SLOT, src, rgba(WHITE, 1.0));
            }
            draw_item(ui, x + 5.0, y + 5.0, icon);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_opens_on_the_mode_before_and_steps_round() {
        let mut switcher = Switcher::default();
        switcher.press(0, Some(3));
        assert_eq!(switcher.selected, Some(3));
        switcher.press(0, Some(3));
        assert_eq!(switcher.close(), Some(1));
        assert!(!switcher.is_open());
        switcher.press(1, None);
        assert_eq!(switcher.close(), Some(0));
        switcher.press(0, None);
        assert_eq!(switcher.close(), Some(1));
    }
}
