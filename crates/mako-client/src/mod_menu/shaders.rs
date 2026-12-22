use std::path::PathBuf;
use std::time::{Duration, Instant};

use mako_mods::shader_options::{Language, PackOptions};
use mako_mods::shader_pack::{self, PackEntry, SHADER_PACKS_DIR};
use mako_render::{Ui, Weight, rgb};

use super::pack_options::OptionSearch;
use super::{DANGER, Hit, ModMenu, ROW_H, SmoothScroll, TEXT, fit, outline, wrap};
use crate::mods::Mods;
use crate::widgets::Rect;

const RESCAN: Duration = Duration::from_secs(1);
const SMALL: f32 = 4.8;
const STATUS_LINES: usize = 3;
const NO_PACK: &str = "None";
const PACK_ROW_H: f32 = 15.0;
const PACK_TEXT: f32 = 5.4;
/// Half a row more than fits shows that there are others.
const PACKS_H: f32 = 4.5 * PACK_ROW_H;
pub(super) const PACK_CARD_H: f32 = ROW_H + PACKS_H + 6.0;

#[derive(Default)]
pub(super) struct ShaderPanel {
    packs: Vec<PackEntry>,
    scanned: Option<Instant>,
    error: Option<String>,
    reload: bool,
    /// The pack `options` was read for.
    read: Option<String>,
    pub(super) options: Option<PackOptions>,
    pub(super) language: Language,
    pub(super) language_code: String,
    /// The screens the player went through and how far each was scrolled, if the options are open. The main one is
    /// not in here.
    pub(super) trail: Option<Vec<(String, f32)>>,
    pub(super) save_error: Option<String>,
    pub(super) search: OptionSearch,
    pub(super) pack_scroll: SmoothScroll,
    /// Whether the list still has to scroll to the picked pack.
    pub(super) reveal_pack: bool,
}

/// `<config_dir>/shaderpacks`, next to the `mods` folder the settings are saved in.
pub(crate) fn shader_packs_dir(mods: &Mods) -> Option<PathBuf> {
    Some(mods.path()?.parent()?.parent()?.join(SHADER_PACKS_DIR))
}

impl ShaderPanel {
    fn forget_options(&mut self) {
        self.read = None;
        self.options = None;
        self.leave_options();
        self.save_error = None;
        self.language = Language::default();
        self.language_code.clear();
    }

    pub(super) fn reveal_row(&mut self, row: usize) {
        let top = row as f32 * PACK_ROW_H;
        self.pack_scroll.reveal(top, top + PACK_ROW_H, PACKS_H);
    }

    /// Reads the options of the picked pack, once until another is picked or it is reloaded.
    fn read_options(&mut self, mods: &Mods) {
        let picked = mods.config.shader_pack();
        if self.read.as_deref() == picked {
            return;
        }
        self.forget_options();
        self.read = picked.map(str::to_owned);
        let Some((name, dir)) = picked.zip(shader_packs_dir(mods)) else {
            return;
        };
        self.options = match PackOptions::open(&dir, name) {
            Ok(options) => options.filter(|options| !options.is_empty()),
            Err(error) => {
                log::warn!("no options for shader pack {name}: {error}");
                None
            }
        };
    }

    fn read_language(&mut self, code: &str) {
        if let Some(options) = &self.options
            && self.language_code != code
        {
            self.language = options.language(code);
            code.clone_into(&mut self.language_code);
        }
    }
}

impl ModMenu {
    pub fn take_shader_reload(&mut self) -> bool {
        std::mem::take(&mut self.shaders.reload)
    }

    pub fn set_shader_error(&mut self, error: Option<&str>) {
        if self.shaders.error.as_deref() != error {
            self.shaders.error = error.map(|text| {
                let words: Vec<&str> = text.split_whitespace().collect();
                words.join(" ")
            });
        }
    }

    pub(super) fn reload_shaders(&mut self) {
        self.shaders.reload = true;
        self.shaders.scanned = None;
        self.shaders.forget_options();
    }

    /// Builds the pack again with the options just saved. What the menu knows about the pack stays.
    pub(super) fn rebuild_shaders(&mut self) {
        self.shaders.reload = true;
    }

    pub(super) fn shader_sync(&mut self, mods: &Mods) {
        self.shaders.read_options(mods);
        self.shaders.read_language(&self.game.lang);
        let fresh = |at: Instant| at.elapsed() < RESCAN;
        if self.shaders.scanned.is_some_and(fresh) {
            return;
        }
        self.shaders.scanned = Some(Instant::now());
        self.shaders.packs = shader_packs_dir(mods)
            .map(|dir| shader_pack::discover(&dir))
            .unwrap_or_default();
    }

    /// Picks the pack in a row of the list. The first row is for none.
    pub(super) fn pick_shader_pack(&mut self, row: usize, mods: &mut Mods) {
        let file = match row.checked_sub(1) {
            Some(index) => match self.shaders.packs.get(index) {
                Some(pack) => Some(pack.file.as_str()),
                None => return,
            },
            None => None,
        };
        if mods.config.shader_pack() != file {
            mods.config.set_shader_pack(file);
            mods.changed();
        }
    }

    pub(super) fn shader_pack_list(&mut self, ui: &mut Ui, card: Rect, mods: &Mods) {
        let picked = mods.config.shader_pack();
        let packs = &self.shaders.packs;
        let rows = packs.len() + 1;
        // A pack that is gone from the folder has no row, only its name at the top.
        let (active, current) = match picked {
            Some(name) => match packs.iter().position(|pack| pack.file == name) {
                Some(index) => (Some(index + 1), packs[index].label.clone()),
                None => (None, name.to_owned()),
            },
            None => (Some(0), NO_PACK.to_owned()),
        };

        ui.rect(card.x, card.y, card.w, card.h, self.palette.card, 5.0);
        let header = Rect::new(card.x, card.y, card.w, ROW_H);
        let reload = Self::right_control(header, 38.0, 14.0);
        self.button(ui, reload, Hit::ShaderReload, "Reload", false);
        let y = header.y + (header.h - ui.line_height(6.0)) / 2.0;
        let x = header.x + 10.0;
        let end = x + ui.text(x, y, "Shader pack", 6.0, Weight::Regular, rgb(TEXT)) + 8.0;
        let current = fit(ui, &current, 5.0, Weight::Regular, reload.x - 8.0 - end);
        let y = header.y + (header.h - ui.line_height(5.0)) / 2.0;
        ui.text(end, y, &current, 5.0, Weight::Regular, self.palette.muted);

        let well = Rect::new(card.x + 6.0, card.y + ROW_H, card.w - 12.0, PACKS_H);
        ui.rect(well.x, well.y, well.w, well.h, self.palette.well, 4.0);
        let content = rows as f32 * PACK_ROW_H;
        self.shaders.pack_scroll.set_max(content - well.h);
        if std::mem::take(&mut self.shaders.reveal_pack)
            && let Some(row) = active
        {
            self.shaders.reveal_row(row);
            self.shaders.pack_scroll.finish();
        }

        // The page around the list scrolls too.
        let outer = self.clip;
        let top = outer.map_or(well.y, |clip| well.y.max(clip.y));
        let bottom = well.y + well.h;
        let bottom = outer.map_or(bottom, |clip| bottom.min(clip.y + clip.h));
        let inner = Rect::new(well.x, top, well.w, (bottom - top).max(0.0));
        self.set_clip(ui, Some(inner));
        self.push(well, Hit::ShaderList);
        for row in 0..rows {
            let hit = Hit::ShaderPack(row);
            let y = well.y + row as f32 * PACK_ROW_H - self.shaders.pack_scroll.offset();
            if y + PACK_ROW_H <= top || y >= bottom {
                // Nothing to click, but the keyboard gets there.
                self.hits.push((Rect::new(well.x, well.y, 0.0, 0.0), hit));
                continue;
            }
            let rect = Rect::new(well.x + 2.0, y + 1.0, well.w - 9.0, PACK_ROW_H - 2.0);
            let picked = active == Some(row);
            if picked {
                let fill = self.palette.accent_soft;
                ui.rect(rect.x, rect.y, rect.w, rect.h, fill, 3.0);
            } else if self.is_hovered(hit) {
                let fill = self.palette.control_hover;
                ui.rect(rect.x, rect.y, rect.w, rect.h, fill, 3.0);
            }
            if self.is_focused(hit) {
                outline(ui, rect, self.palette.accent, 3.0);
            }
            let (weight, color) = if picked {
                (Weight::SemiBold, self.palette.accent_text)
            } else {
                (Weight::Regular, rgb(TEXT))
            };
            let pack = row.checked_sub(1).and_then(|n| self.shaders.packs.get(n));
            let label = pack.map_or(NO_PACK, |pack| pack.label.as_str());
            let label = fit(ui, label, PACK_TEXT, weight, rect.w - 12.0);
            let y = rect.y + (rect.h - ui.line_height(PACK_TEXT)) / 2.0;
            ui.text(rect.x + 6.0, y, &label, PACK_TEXT, weight, color);
            // The whole height, so that there are no gaps between the rows.
            self.push(Rect::new(rect.x, rect.y - 1.0, rect.w, PACK_ROW_H), hit);
        }
        let track = Rect::new(well.x + well.w - 4.5, well.y + 2.0, 2.5, well.h - 4.0);
        self.scrollbar(ui, track, self.shaders.pack_scroll, content);
        self.set_clip(ui, outer);
    }

    pub(super) fn shader_status_row(&mut self, ui: &mut Ui, row: Rect, mods: &Mods) {
        ui.rect(row.x, row.y, row.w, row.h, self.palette.card, 5.0);
        let error = self
            .shaders
            .save_error
            .as_ref()
            .or(self.shaders.error.as_ref());
        let (text, color) = match error {
            Some(error) => (error.clone(), rgb(DANGER)),
            None => (self.shader_hint(mods), self.palette.muted),
        };
        let width = row.w - 20.0;
        let line = ui.line_height(SMALL);
        let mut lines = wrap(ui, &text, SMALL, width);
        lines.truncate(STATUS_LINES);
        let mut y = row.y + (row.h - lines.len() as f32 * line) / 2.0;
        for text in &lines {
            let text = fit(ui, text, SMALL, Weight::Regular, width);
            ui.text(row.x + 10.0, y, &text, SMALL, Weight::Regular, color);
            y += line;
        }
    }

    fn shader_hint(&self, mods: &Mods) -> String {
        if mods.config.shader_pack().is_some() {
            return "No errors. The pack runs in a world while this mod is on.".into();
        }
        if !self.shaders.packs.is_empty() {
            return "Pick a pack.".into();
        }
        match shader_packs_dir(mods) {
            Some(dir) => format!("No packs found. Put them in {}", dir.display()),
            None => "Mako cannot find a folder for your shader packs.".into(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use mako_mods::ModConfig;

    use super::*;

    #[test]
    fn rows_pick_the_packs_and_none() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["b", "a"] {
            std::fs::create_dir_all(dir.path().join("shaderpacks").join(name).join("shaders"))
                .unwrap();
        }
        let path = dir.path().join("mods").join("player.json");
        let mut mods = Mods::new(ModConfig::default(), Some(path));
        let mut menu = ModMenu::new();
        menu.shader_sync(&mods);
        let mut seen = Vec::new();
        for row in [1, 2, 7, 0] {
            menu.pick_shader_pack(row, &mut mods);
            seen.push(mods.config.shader_pack().map(str::to_owned));
        }
        assert_eq!(
            seen,
            [Some("a".into()), Some("b".into()), Some("b".into()), None],
            "there is no row 7"
        );
    }

    #[test]
    fn reload_is_asked_for_once_and_errors_become_one_line() {
        let mut menu = ModMenu::new();
        assert!(!menu.take_shader_reload());
        menu.reload_shaders();
        assert!(menu.take_shader_reload());
        assert!(!menu.take_shader_reload());
        menu.set_shader_error(Some("final: bad\n\n  line"));
        assert_eq!(menu.shaders.error.as_deref(), Some("final: bad line"));
        menu.set_shader_error(None);
        assert_eq!(menu.shaders.error, None);
    }
}
