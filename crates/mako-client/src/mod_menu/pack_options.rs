//! The settings of the picked shader pack, on the screens the pack describes. Changes are shown at once; the pack is
//! only built again when the player applies them.

use mako_mods::shader_options::{OptionKind, PackOptions, ScreenEntry};
use mako_render::{Ui, Weight, rgb};

use super::shaders::{ShaderPanel, shader_packs_dir};
use super::{
    GAP, Help, Hit, ModMenu, ROW_GAP, ROW_H, SLIDER_H, SWITCH_H, SWITCH_W, SliderTarget, TEXT,
    chevron_right, fit, outline,
};
use crate::mods::Mods;
use crate::widgets::Rect;

const BAR_H: f32 = 18.0;
const CELL_H: f32 = 32.0;
/// Below this a pack gets fewer columns than it asks for.
const CELL_MIN_W: f32 = 84.0;
const CELL_PAD: f32 = 8.0;
const LABEL: f32 = 5.6;
const VALUE: f32 = 5.0;
const CUSTOM: &str = "Custom";
const PROFILE: &str = "Profile";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PackHit {
    Open,
    Back,
    Apply,
    Reset,
    Profile(i8),
    /// The place of the button on the open screen.
    Screen(usize),
    /// The place of the option in the pack's list, and which way to go.
    Option(usize, i8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PackHelp {
    Profile,
    Screen(usize),
    Option(usize),
}

impl PackHit {
    pub(super) fn help(self) -> Option<PackHelp> {
        match self {
            Self::Profile(_) => Some(PackHelp::Profile),
            Self::Screen(place) => Some(PackHelp::Screen(place)),
            Self::Option(option, _) => Some(PackHelp::Option(option)),
            Self::Open | Self::Back | Self::Apply | Self::Reset => None,
        }
    }
}

/// Language files can have formatting codes, which the menu's font does not know.
fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '§' {
            chars.next();
        } else if !c.is_control() {
            plain.push(c);
        }
    }
    plain
}

impl ShaderPanel {
    pub(super) fn has_options(&self) -> bool {
        self.options.is_some()
    }

    pub(super) fn options_open(&self) -> bool {
        self.trail.is_some() && self.has_options()
    }

    pub(super) fn leave_options(&mut self) {
        self.trail = None;
    }

    /// The open screen; `None` is the main one.
    fn screen(&self) -> Option<&str> {
        let (name, _) = self.trail.as_ref()?.last()?;
        Some(name)
    }

    fn entries(&self) -> Vec<ScreenEntry> {
        let entries = |options: &PackOptions| options.entries(self.screen());
        self.options.as_ref().map(entries).unwrap_or_default()
    }

    fn option_at(&self, option: usize) -> Option<String> {
        self.options.as_ref()?.defs().keys().nth(option).cloned()
    }

    pub(super) fn option_fraction(&self, option: usize) -> f32 {
        let fraction = || {
            let options = self.options.as_ref()?;
            let (name, def) = options.defs().iter().nth(option)?;
            let last = def.values.len().checked_sub(1).filter(|&last| last > 0)?;
            Some(options.value_index(name)? as f32 / last as f32)
        };
        fraction().unwrap_or(0.0)
    }

    pub(super) fn set_option_fraction(&mut self, option: usize, fraction: f32) {
        let Some(name) = self.option_at(option) else {
            return;
        };
        if let Some(options) = &mut self.options {
            let count = options.defs().get(&name).map_or(0, |def| def.values.len());
            let last = count.saturating_sub(1) as f32;
            options.set_index(&name, (fraction.clamp(0.0, 1.0) * last).round() as usize);
        }
    }

    fn option_label(&self, option: &str) -> String {
        plain(self.language.option_name(option).unwrap_or(option))
    }

    fn screen_label(&self, screen: &str) -> String {
        plain(self.language.screen_name(screen).unwrap_or(screen))
    }

    fn profile_label(&self) -> String {
        match self.options.as_ref().and_then(PackOptions::profile) {
            Some(name) => plain(self.language.profile_name(name).unwrap_or(name)),
            None => CUSTOM.to_owned(),
        }
    }

    /// The title and the text of the panel next to a hovered entry.
    pub(super) fn help(&self, help: PackHelp) -> Option<(String, String)> {
        let language = &self.language;
        let (title, comment) = match help {
            PackHelp::Profile => (PROFILE.to_owned(), language.profile_comment()),
            PackHelp::Screen(place) => match self.entries().get(place)? {
                ScreenEntry::Screen(name) => {
                    (self.screen_label(name), language.screen_comment(name))
                }
                _ => return None,
            },
            PackHelp::Option(option) => {
                let name = self.option_at(option)?;
                let title = self.option_label(&name);
                let Some(comment) = language.option_comment(&name) else {
                    // Its real name still tells what to look for in the pack's own notes.
                    return (title != name).then_some((title, name));
                };
                return Some((title, plain(comment)));
            }
        };
        Some((title, plain(comment?)))
    }
}

impl ModMenu {
    /// Goes to the screen before, or out of the options. `false` if they are not open.
    pub(super) fn pack_options_back(&mut self) -> bool {
        if !self.shaders.options_open() {
            return false;
        }
        self.focus = None;
        let before = self.shaders.trail.as_mut().and_then(Vec::pop);
        match before {
            Some((_, scroll)) => self.list_scroll.jump(scroll),
            None => {
                self.shaders.leave_options();
                self.list_scroll.reset();
            }
        }
        true
    }

    pub(super) fn pack_options_hit(&mut self, hit: PackHit, delta: i8, mods: &Mods) {
        match hit {
            PackHit::Open => {
                self.shaders.trail = Some(Vec::new());
                self.list_scroll.reset();
                self.focus = None;
            }
            PackHit::Back => {
                self.pack_options_back();
            }
            PackHit::Apply => self.apply_pack_options(mods),
            PackHit::Reset => {
                if let Some(options) = &mut self.shaders.options {
                    options.reset();
                }
                self.apply_pack_options(mods);
            }
            PackHit::Profile(step) => {
                if let Some(options) = &mut self.shaders.options {
                    options.step_profile(step * delta);
                }
            }
            PackHit::Screen(place) => {
                let entries = self.shaders.entries();
                let Some(ScreenEntry::Screen(name)) = entries.get(place) else {
                    return;
                };
                if let Some(trail) = &mut self.shaders.trail {
                    trail.push((name.clone(), self.list_scroll.offset()));
                    self.list_scroll.reset();
                    self.focus = None;
                }
            }
            PackHit::Option(option, step) => {
                let name = self.shaders.option_at(option);
                if let (Some(name), Some(options)) = (name, &mut self.shaders.options) {
                    options.step(&name, step * delta);
                }
            }
        }
    }

    /// Saves the options and has the pack built with them. If they cannot be saved the pack stays as it is.
    fn apply_pack_options(&mut self, mods: &Mods) {
        let Some(options) = &mut self.shaders.options else {
            return;
        };
        let Some(dir) = shader_packs_dir(mods) else {
            return;
        };
        match options.save(&dir) {
            Ok(()) => {
                self.shaders.save_error = None;
                self.rebuild_shaders();
            }
            Err(error) => {
                log::error!("cannot save the options of {}: {error}", options.name());
                self.shaders.save_error = Some(format!("Cannot save the pack options: {error}"));
            }
        }
    }

    pub(super) fn pack_options_row(&mut self, ui: &mut Ui, row: Rect) {
        let Some(options) = &self.shaders.options else {
            return;
        };
        let mut hint = if options.profiles().is_empty() {
            format!("{} settings", options.defs().len())
        } else {
            format!("{PROFILE}: {}", self.shaders.profile_label())
        };
        if options.unsaved() {
            hint.push_str(" (not applied)");
        }
        self.setting_row(ui, row, "Pack options", Some(&hint));
        let open = Self::right_control(row, 52.0, 15.0);
        self.button(ui, open, Hit::Pack(PackHit::Open), "Open", false);
    }

    pub(super) fn draw_pack_options(&mut self, ui: &mut Ui, body: Rect, mods: &Mods) {
        // Drawing needs the whole menu, so the pack steps out of it for that long.
        let Some(options) = self.shaders.options.take() else {
            return;
        };
        self.pack_options_bar(ui, Rect::new(body.x, body.y, body.w, BAR_H), &options);
        let status = Rect::new(body.x, body.y + body.h - ROW_H, body.w, ROW_H);
        let top = body.y + BAR_H + GAP;
        let list = Rect::new(body.x, top, body.w, (status.y - ROW_GAP - top).max(0.0));
        self.pack_options_grid(ui, list, &options);
        self.shaders.options = Some(options);
        self.shader_status_row(ui, status, mods);
    }

    fn pack_options_bar(&mut self, ui: &mut Ui, bar: Rect, options: &PackOptions) {
        let back = Rect::new(bar.x, bar.y, 46.0, bar.h);
        self.button(ui, back, Hit::Pack(PackHit::Back), "Back", false);
        let apply = Rect::new(bar.x + bar.w - 56.0, bar.y, 56.0, bar.h);
        let changed = options.unsaved();
        self.button(ui, apply, Hit::Pack(PackHit::Apply), "Apply", changed);
        let reset = Rect::new(apply.x - 52.0, bar.y, 46.0, bar.h);
        self.button(ui, reset, Hit::Pack(PackHit::Reset), "Reset", false);
        let title = match self.shaders.screen() {
            Some(screen) => self.shaders.screen_label(screen),
            None => "Pack options".to_owned(),
        };
        let x = back.x + back.w + 8.0;
        let title = fit(ui, &title, 6.4, Weight::SemiBold, reset.x - 8.0 - x);
        let y = bar.y + (bar.h - ui.line_height(6.4)) / 2.0;
        ui.text(x, y, &title, 6.4, Weight::SemiBold, rgb(TEXT));
    }

    fn pack_options_grid(&mut self, ui: &mut Ui, list: Rect, options: &PackOptions) {
        let screen = self.shaders.screen().map(str::to_owned);
        let entries = options.entries(screen.as_deref());
        let width = list.w - 8.0;
        let most = ((width + ROW_GAP) / (CELL_MIN_W + ROW_GAP)).max(1.0) as usize;
        let columns = options.columns(screen.as_deref()).min(most);
        let cell_w = (width - (columns - 1) as f32 * ROW_GAP) / columns as f32;
        let step = CELL_H + ROW_GAP;
        let content = entries.len().div_ceil(columns) as f32 * step - ROW_GAP;
        self.list_scroll.set_max(content - list.h);
        let top = list.y - self.list_scroll.offset();
        self.set_clip(ui, Some(list));
        for (place, entry) in entries.iter().enumerate() {
            let y = top + (place / columns) as f32 * step;
            if y + CELL_H < list.y || y > list.y + list.h {
                continue;
            }
            let x = list.x + (place % columns) as f32 * (cell_w + ROW_GAP);
            let cell = Rect::new(x, y, cell_w, CELL_H);
            match entry {
                ScreenEntry::Profile => self.profile_cell(ui, cell, options),
                ScreenEntry::Screen(name) => self.screen_cell(ui, cell, place, name),
                ScreenEntry::Option(name) => self.option_cell(ui, cell, name, options),
                ScreenEntry::Empty | ScreenEntry::Rest => {}
            }
        }
        self.set_clip(ui, None);
        self.scrollbar(
            ui,
            Rect::new(list.x + list.w - 2.5, list.y, 2.5, list.h),
            self.list_scroll,
            content,
        );
    }

    /// The card of a cell with its label, over which `right` stays free for a value.
    fn cell_label(&mut self, ui: &mut Ui, cell: Rect, label: &str, help: PackHelp, right: f32) {
        ui.rect(cell.x, cell.y, cell.w, cell.h, self.palette.card, 5.0);
        self.push(cell, Hit::Help(Help::Pack(help)));
        let room = cell.w - 2.0 * CELL_PAD - right;
        let label = fit(ui, label, LABEL, Weight::Regular, room);
        let at = (cell.x + CELL_PAD, cell.y + 4.0);
        ui.text(at.0, at.1, &label, LABEL, Weight::Regular, rgb(TEXT));
    }

    /// The place for a control below the label.
    fn cell_control(cell: Rect, height: f32) -> Rect {
        Rect::new(
            cell.x + CELL_PAD,
            cell.y + cell.h - height - 4.0,
            cell.w - 2.0 * CELL_PAD,
            height,
        )
    }

    fn profile_cell(&mut self, ui: &mut Ui, cell: Rect, options: &PackOptions) {
        self.cell_label(ui, cell, PROFILE, PackHelp::Profile, 0.0);
        let label = match options.profile() {
            Some(name) => plain(self.shaders.language.profile_name(name).unwrap_or(name)),
            None => CUSTOM.to_owned(),
        };
        let hits = [-1, 1].map(|step| Hit::Pack(PackHit::Profile(step)));
        let control = Self::cell_control(cell, 13.0);
        self.choice_control(ui, control, (hits[0], hits[1]), &label);
    }

    fn screen_cell(&mut self, ui: &mut Ui, cell: Rect, place: usize, name: &str) {
        let hit = Hit::Pack(PackHit::Screen(place));
        let fill = if self.is_hovered(hit) {
            self.palette.control_hover
        } else {
            self.palette.control
        };
        ui.rect(cell.x, cell.y, cell.w, cell.h, fill, 5.0);
        if self.is_focused(hit) {
            outline(ui, cell, self.palette.accent, 5.0);
        }
        let label = self.shaders.screen_label(name);
        let label = fit(ui, &label, LABEL, Weight::SemiBold, cell.w - 28.0);
        let y = cell.y + (cell.h - ui.line_height(LABEL)) / 2.0;
        let x = cell.x + CELL_PAD;
        ui.text(x, y, &label, LABEL, Weight::SemiBold, rgb(TEXT));
        let arrow = (cell.x + cell.w - 11.0, cell.y + cell.h / 2.0);
        chevron_right(ui, arrow, 2.6, self.palette.muted);
        self.push(cell, Hit::Help(Help::Pack(PackHelp::Screen(place))));
        self.push(cell, hit);
    }

    fn option_cell(&mut self, ui: &mut Ui, cell: Rect, name: &str, options: &PackOptions) {
        let found = options.defs().iter().enumerate();
        let Some((option, (_, def))) = found.into_iter().find(|(_, (known, _))| *known == name)
        else {
            return;
        };
        let help = PackHelp::Option(option);
        let label = self.shaders.option_label(name);
        let value = options.value(name).unwrap_or(&def.default);
        let next = Hit::Pack(PackHit::Option(option, 1));
        if def.kind == OptionKind::Toggle {
            let switch = Self::right_control(cell, SWITCH_W, SWITCH_H);
            self.cell_label(ui, cell, &label, help, SWITCH_W + 6.0);
            let language = &self.shaders.language;
            let text = match (language.value_name(name, value), value == "true") {
                (Some(text), _) => plain(text),
                (None, true) => "On".to_owned(),
                (None, false) => "Off".to_owned(),
            };
            let room = switch.x - cell.x - CELL_PAD - 6.0;
            let text = fit(ui, &text, VALUE, Weight::Regular, room);
            let y = cell.y + cell.h - ui.line_height(VALUE) - 5.0;
            let muted = self.palette.muted;
            ui.text(cell.x + CELL_PAD, y, &text, VALUE, Weight::Regular, muted);
            self.toggle(ui, switch, next, value == "true");
            return;
        }
        let text = plain(&self.shaders.language.value_text(name, value));
        if options.is_slider(name) && def.values.len() > 1 {
            let text = fit(ui, &text, VALUE, Weight::SemiBold, cell.w * 0.4);
            let width = ui.text_width(&text, VALUE, Weight::SemiBold);
            self.cell_label(ui, cell, &label, help, width + 6.0);
            let x = cell.x + cell.w - CELL_PAD - width;
            let muted = self.palette.muted;
            ui.text(x, cell.y + 4.5, &text, VALUE, Weight::SemiBold, muted);
            let last = (def.values.len() - 1) as f32;
            let at = options.value_index(name).unwrap_or(0) as f32 / last;
            let track = Self::cell_control(cell, SLIDER_H);
            self.slider(ui, track, SliderTarget::PackOption(option), at, "");
            return;
        }
        self.cell_label(ui, cell, &label, help, 0.0);
        let previous = Hit::Pack(PackHit::Option(option, -1));
        let control = Self::cell_control(cell, 13.0);
        self.choice_control(ui, control, (previous, next), &text);
    }
}
