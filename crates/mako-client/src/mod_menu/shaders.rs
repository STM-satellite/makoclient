use std::path::PathBuf;
use std::time::{Duration, Instant};

use mako_mods::shader_options::{Language, PackOptions};
use mako_mods::shader_pack::{self, PackEntry, SHADER_PACKS_DIR};
use mako_render::{Ui, Weight, rgb};

use super::{DANGER, Hit, ModMenu, fit, wrap};
use crate::mods::Mods;
use crate::widgets::Rect;

const RESCAN: Duration = Duration::from_secs(1);
const SMALL: f32 = 4.8;
const STATUS_LINES: usize = 3;
const NO_PACK: &str = "None";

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
}

/// `<config_dir>/shaderpacks`, next to the `mods` folder the settings are saved in.
pub(crate) fn shader_packs_dir(mods: &Mods) -> Option<PathBuf> {
    Some(mods.path()?.parent()?.parent()?.join(SHADER_PACKS_DIR))
}

impl ShaderPanel {
    fn forget_options(&mut self) {
        self.read = None;
        self.options = None;
        self.trail = None;
        self.save_error = None;
        self.language = Language::default();
        self.language_code.clear();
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

    pub(super) fn cycle_shader_pack(&mut self, step: i8, mods: &mut Mods) {
        let packs = &self.shaders.packs;
        let current = mods
            .config
            .shader_pack()
            .and_then(|name| packs.iter().position(|pack| pack.file == name))
            .map_or(0, |index| index + 1);
        let choices = packs.len() as isize + 1;
        let next = (current as isize + isize::from(step)).rem_euclid(choices) as usize;
        let pack = next.checked_sub(1).and_then(|index| packs.get(index));
        mods.config
            .set_shader_pack(pack.map(|pack| pack.file.as_str()));
        mods.changed();
    }

    pub(super) fn shader_pack_row(&mut self, ui: &mut Ui, row: Rect, mods: &Mods) {
        self.setting_row(ui, row, "Shader pack", None);
        let reload = Self::right_control(row, 38.0, 14.0);
        self.button(ui, reload, Hit::ShaderReload, "Reload", false);
        let control = Rect::new(reload.x - 100.0, reload.y, 96.0, reload.h);
        let label = match mods.config.shader_pack() {
            Some(name) => self
                .shaders
                .packs
                .iter()
                .find(|pack| pack.file == name)
                .map_or_else(|| name.to_string(), |pack| pack.label.clone()),
            None => NO_PACK.to_string(),
        };
        let hits = (Hit::ShaderPack(-1), Hit::ShaderPack(1));
        self.choice_control(ui, control, hits, &label);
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
    fn the_selector_goes_through_the_packs_and_none() {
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
        for step in [1, 1, 1, -1] {
            menu.cycle_shader_pack(step, &mut mods);
            seen.push(mods.config.shader_pack().map(str::to_owned));
        }
        assert_eq!(
            seen,
            [Some("a".into()), Some("b".into()), None, Some("b".into())]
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
