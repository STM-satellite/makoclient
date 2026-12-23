use std::collections::HashMap;
use std::time::{Duration, Instant};

use mako_assets::Image;
use mako_integrated_server::{
    CLASSIC_FLAT, Difficulty, FLAT_PRESETS, FlatTerrain, GameMode, MAX_NAME_CHARS, SaveError,
    Saves, WorldEntry, WorldSettings, WorldType, now_ms, random_seed, seed_from_text,
};
use mako_render::{Ui, rgb};
use winit::keyboard::KeyCode;

use crate::font::BitmapFont;
use crate::widgets::{self, BUTTON_H, FIELD_H, Field, List, Rect};
use mako_inventory::text_edit::Clipboard;

const ROW_H: f32 = 36.0;
const LIST_W: f32 = 305.0;
const GRAY: u32 = 0xa0a0a0;
const DARK_GRAY: u32 = 0x808080;
const RED: u32 = 0xff5555;
const WHITE: u32 = 0xffffff;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const ICON: f32 = 32.0;
const TEXT_X: f32 = 35.0;
const MAX_PRESET_CHARS: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Close,
    Play(String),
    Copy(String),
}

enum Mode {
    List,
    Create {
        name: Field,
        seed: Field,
        settings: WorldSettings,
        cheats_set: bool,
        more: bool,
        flat: Option<Field>,
    },
    Edit {
        folder: String,
        name: Field,
        seed: i64,
        settings: WorldSettings,
        copied: bool,
    },
    Delete {
        folder: String,
        name: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Play,
    CreateNew,
    Recreate,
    Edit,
    Delete,
    Cancel,
    ToggleMode,
    ToggleCheats,
    ToggleDifficulty,
    CopySeed,
    ToggleMore,
    ToggleStructures,
    ToggleType,
    ToggleBonus,
    Customize,
    NextPreset,
    Confirm,
}

struct Item {
    rect: Rect,
    label: String,
    enabled: bool,
    action: Action,
}

pub struct WorldScreen {
    saves: Saves,
    entries: Vec<WorldEntry>,
    selected: Option<usize>,
    scroll: f32,
    mode: Mode,
    cursor: (f32, f32),
    last_click: Option<(usize, Instant)>,
    message: Option<String>,
    started_at: Instant,
    icons: HashMap<String, u16>,
    uploads: Vec<(u16, Image)>,
}

impl WorldScreen {
    pub fn new(saves: Saves) -> Self {
        let mut screen = Self {
            saves,
            entries: Vec::new(),
            selected: None,
            scroll: 0.0,
            mode: Mode::List,
            cursor: (0.0, 0.0),
            last_click: None,
            message: None,
            started_at: Instant::now(),
            icons: HashMap::new(),
            uploads: Vec::new(),
        };
        screen.reload();
        screen
    }

    fn reload(&mut self) {
        self.entries = self.saves.list();
        self.icons.clear();
        self.uploads.clear();
        let mut next = 0u16;
        for entry in self.entries.iter().filter(|e| e.meta.is_ok()) {
            if next >= crate::importer::PEAKSTONE_ICON_BASE {
                break;
            }
            let Some(icon) = self
                .saves
                .dir(&entry.folder)
                .ok()
                .and_then(|dir| crate::world_icon::load(&dir))
            else {
                continue;
            };
            self.icons.insert(entry.folder.clone(), next);
            self.uploads.push((next, icon));
            next += 1;
        }
    }

    pub fn take_icon_uploads(&mut self) -> Vec<(u16, Image)> {
        std::mem::take(&mut self.uploads)
    }

    pub fn set_cursor(&mut self, x: f32, y: f32) {
        self.cursor = (x, y);
    }

    pub fn show_error(&mut self, message: String) {
        self.refresh();
        self.mode = Mode::List;
        self.message = Some(message);
    }

    #[cfg(test)]
    pub fn button_rect(&self, size: (f32, f32), label: &str) -> Rect {
        self.items(size)
            .into_iter()
            .find(|item| item.label == label)
            .map_or(Rect::new(0.0, 0.0, 0.0, 0.0), |item| item.rect)
    }

    pub fn button_hovered(&self, size: (f32, f32)) -> bool {
        self.items(size)
            .iter()
            .any(|item| item.enabled && item.rect.contains(self.cursor))
    }

    pub fn editing(&self) -> bool {
        matches!(self.mode, Mode::Edit { .. } | Mode::Delete { .. })
    }

    pub fn refresh(&mut self) {
        let keep = self.selected_folder().map(str::to_string);
        self.reload();
        self.selected =
            keep.and_then(|folder| self.entries.iter().position(|e| e.folder == folder));
    }

    fn selected_folder(&self) -> Option<&str> {
        self.entries.get(self.selected?).map(|e| e.folder.as_str())
    }

    fn selected_entry(&self) -> Option<&WorldEntry> {
        self.entries.get(self.selected?)
    }

    fn playable(&self) -> bool {
        self.selected_entry().is_some_and(|e| e.meta.is_ok())
    }

    fn list(&self, (w, h): (f32, f32)) -> List {
        List {
            top: 32.0,
            bottom: (h - 64.0).max(33.0),
            slot: ROW_H,
            rows: self.entries.len(),
            bar_x: w / 2.0 + LIST_W / 2.0 + 4.0,
            lead: 0.0,
        }
    }

    fn row_rect(&self, size: (f32, f32), row: usize) -> Rect {
        let list = self.list(size);
        Rect::new(
            size.0 / 2.0 - LIST_W / 2.0,
            list.row_y(row, list.clamp(self.scroll)),
            LIST_W,
            ROW_H - 4.0,
        )
    }

    fn row_at(&self, size: (f32, f32)) -> Option<usize> {
        let list = self.list(size);
        if !list.holds(self.cursor.1) {
            return None;
        }
        (0..self.entries.len()).find(|&row| self.row_rect(size, row).contains(self.cursor))
    }

    fn fields((w, _): (f32, f32), mode: &Mode) -> Vec<Rect> {
        match mode {
            Mode::Create { flat: Some(_), .. } => {
                vec![Rect::new(w / 2.0 - 155.0, 40.0, 310.0, FIELD_H)]
            }
            Mode::Create { .. } => vec![Rect::new(w / 2.0 - 100.0, 60.0, 200.0, FIELD_H)],
            Mode::Edit { .. } => vec![Rect::new(w / 2.0 - 100.0, 60.0, 200.0, FIELD_H)],
            _ => Vec::new(),
        }
    }

    fn items(&self, (w, h): (f32, f32)) -> Vec<Item> {
        let cx = w / 2.0;
        let item = |x: f32, y: f32, width: f32, label: String, enabled, action| Item {
            rect: Rect::new(x, y, width, BUTTON_H),
            label,
            enabled,
            action,
        };
        match &self.mode {
            Mode::List => {
                let selected = self.selected_entry().is_some();
                vec![
                    item(
                        cx - 154.0,
                        h - 52.0,
                        150.0,
                        "Play Selected World".into(),
                        self.playable(),
                        Action::Play,
                    ),
                    item(
                        cx + 4.0,
                        h - 52.0,
                        150.0,
                        "Create New World".into(),
                        true,
                        Action::CreateNew,
                    ),
                    item(
                        cx - 154.0,
                        h - 28.0,
                        72.0,
                        "Edit".into(),
                        self.playable(),
                        Action::Edit,
                    ),
                    item(
                        cx - 76.0,
                        h - 28.0,
                        72.0,
                        "Delete".into(),
                        selected,
                        Action::Delete,
                    ),
                    item(
                        cx + 4.0,
                        h - 28.0,
                        72.0,
                        "Re-Create".into(),
                        self.playable(),
                        Action::Recreate,
                    ),
                    item(
                        cx + 82.0,
                        h - 28.0,
                        72.0,
                        "Cancel".into(),
                        true,
                        Action::Cancel,
                    ),
                ]
            }
            Mode::Create {
                flat: Some(code), ..
            } => vec![
                item(
                    cx - 155.0,
                    h - 52.0,
                    150.0,
                    format!("Preset: {}", preset_name(&code.text())),
                    true,
                    Action::NextPreset,
                ),
                item(
                    cx - 155.0,
                    h - 28.0,
                    150.0,
                    "Done".into(),
                    true,
                    Action::Confirm,
                ),
                item(
                    cx + 5.0,
                    h - 28.0,
                    150.0,
                    "Cancel".into(),
                    true,
                    Action::Cancel,
                ),
            ],
            Mode::Create {
                name,
                settings,
                more,
                ..
            } => {
                let mut items = if *more {
                    let mut page = vec![
                        item(
                            cx - 155.0,
                            100.0,
                            150.0,
                            format!("Generate Structures: {}", on_off(settings.structures)),
                            true,
                            Action::ToggleStructures,
                        ),
                        item(
                            cx + 5.0,
                            100.0,
                            150.0,
                            format!("World Type: {}", type_label(settings.world_type)),
                            true,
                            Action::ToggleType,
                        ),
                        item(
                            cx - 155.0,
                            151.0,
                            150.0,
                            format!("Allow Cheats: {}", on_off(settings.cheats)),
                            true,
                            Action::ToggleCheats,
                        ),
                        item(
                            cx + 5.0,
                            151.0,
                            150.0,
                            format!("Bonus Chest: {}", on_off(settings.bonus_chest)),
                            true,
                            Action::ToggleBonus,
                        ),
                        item(
                            cx - 75.0,
                            187.0,
                            150.0,
                            "Done".into(),
                            true,
                            Action::ToggleMore,
                        ),
                    ];
                    if settings.world_type == WorldType::Flat {
                        page.insert(
                            2,
                            item(
                                cx + 5.0,
                                120.0,
                                150.0,
                                "Customize".into(),
                                true,
                                Action::Customize,
                            ),
                        );
                    }
                    page
                } else {
                    vec![
                        item(
                            cx - 75.0,
                            115.0,
                            150.0,
                            format!("Game Mode: {}", mode_label(settings.game_mode)),
                            true,
                            Action::ToggleMode,
                        ),
                        item(
                            cx - 75.0,
                            187.0,
                            150.0,
                            "More World Options...".into(),
                            true,
                            Action::ToggleMore,
                        ),
                    ]
                };
                items.push(item(
                    cx - 155.0,
                    h - 28.0,
                    150.0,
                    "Create New World".into(),
                    !name.text().trim().is_empty(),
                    Action::Confirm,
                ));
                items.push(item(
                    cx + 5.0,
                    h - 28.0,
                    150.0,
                    "Cancel".into(),
                    true,
                    Action::Cancel,
                ));
                items
            }
            Mode::Edit { name, settings, .. } => vec![
                item(
                    cx - 155.0,
                    100.0,
                    150.0,
                    format!("Game Mode: {}", mode_label(settings.game_mode)),
                    true,
                    Action::ToggleMode,
                ),
                item(
                    cx + 5.0,
                    100.0,
                    150.0,
                    format!("Difficulty: {}", difficulty_label(settings.difficulty)),
                    true,
                    Action::ToggleDifficulty,
                ),
                item(
                    cx - 155.0,
                    124.0,
                    150.0,
                    format!("Allow Cheats: {}", on_off(settings.cheats)),
                    true,
                    Action::ToggleCheats,
                ),
                item(
                    cx + 5.0,
                    124.0,
                    150.0,
                    "Copy Seed".into(),
                    true,
                    Action::CopySeed,
                ),
                item(
                    cx - 100.0,
                    h - 52.0,
                    200.0,
                    "Save".into(),
                    !name.text().trim().is_empty(),
                    Action::Confirm,
                ),
                item(
                    cx - 100.0,
                    h - 28.0,
                    200.0,
                    "Cancel".into(),
                    true,
                    Action::Cancel,
                ),
            ],
            Mode::Delete { .. } => vec![
                item(
                    cx - 155.0,
                    h / 6.0 + 96.0,
                    150.0,
                    "Delete".into(),
                    true,
                    Action::Confirm,
                ),
                item(
                    cx + 5.0,
                    h / 6.0 + 96.0,
                    150.0,
                    "Cancel".into(),
                    true,
                    Action::Cancel,
                ),
            ],
        }
    }

    pub fn click(&mut self, size: (f32, f32)) -> Option<Outcome> {
        let cursor = self.cursor;
        if let Some(item) = self
            .items(size)
            .into_iter()
            .find(|i| i.enabled && i.rect.contains(cursor))
        {
            return self.act(item.action);
        }
        if !matches!(self.mode, Mode::List) {
            return None;
        }
        let row = self.row_at(size)?;
        let now = Instant::now();
        let double = matches!(self.last_click, Some((r, t)) if r == row && now.duration_since(t) < DOUBLE_CLICK);
        self.selected = Some(row);
        self.last_click = Some((row, now));
        self.message = None;
        if double {
            return self.act(Action::Play);
        }
        None
    }

    pub fn wheel(&mut self, notches: i32, size: (f32, f32)) {
        if matches!(self.mode, Mode::List) {
            self.scroll = self.list(size).wheel(self.scroll, notches);
        }
    }

    pub fn key(&mut self, code: KeyCode, text: Option<&str>, size: (f32, f32)) -> Option<Outcome> {
        match code {
            KeyCode::Escape => return self.act(Action::Cancel),
            KeyCode::Enter | KeyCode::NumpadEnter => {
                return match self.mode {
                    Mode::List => self.act(Action::Play),
                    _ => self.act(Action::Confirm),
                };
            }
            KeyCode::ArrowUp | KeyCode::ArrowDown if matches!(self.mode, Mode::List) => {
                let last = self.entries.len().checked_sub(1)?;
                let next = match (self.selected, code == KeyCode::ArrowUp) {
                    (None, true) => last,
                    (None, false) => 0,
                    (Some(i), true) => i.saturating_sub(1),
                    (Some(i), false) => (i + 1).min(last),
                };
                self.selected = Some(next);
                self.message = None;
                let list = self.list(size);
                let top = next as f32 * ROW_H;
                let view = list.bottom - list.top - 4.0;
                if top < self.scroll {
                    self.scroll = list.clamp(top);
                } else if top + ROW_H > self.scroll + view {
                    self.scroll = list.clamp(top + ROW_H - view);
                }
            }
            KeyCode::Delete if matches!(self.mode, Mode::List) => {
                return self.act(Action::Delete);
            }
            KeyCode::Backspace => {
                if let Some(field) = self.focused_field() {
                    field.backspace();
                }
            }
            _ => {
                if let (Some(text), Some(field)) = (text, self.focused_field()) {
                    field.type_text(text);
                }
            }
        }
        None
    }

    pub fn edit(
        &mut self,
        code: KeyCode,
        ctrl: bool,
        shift: bool,
        clipboard: &mut dyn Clipboard,
    ) -> bool {
        self.focused_field()
            .is_some_and(|field| field.press(code, ctrl, shift, clipboard))
    }

    fn focused_field(&mut self) -> Option<&mut Field> {
        match &mut self.mode {
            Mode::Create {
                flat: Some(code), ..
            } => Some(code),
            Mode::Create {
                name, seed, more, ..
            } => Some(if *more { seed } else { name }),
            Mode::Edit { name, .. } => Some(name),
            _ => None,
        }
    }

    fn act(&mut self, action: Action) -> Option<Outcome> {
        let playable = self.playable();
        match (action, &mut self.mode) {
            (Action::Cancel, Mode::List) => return Some(Outcome::Close),
            (Action::Cancel, Mode::Create { flat, .. }) if flat.is_some() => *flat = None,
            (
                Action::Confirm,
                Mode::Create {
                    flat: Some(code),
                    settings,
                    ..
                },
            ) => {
                settings.generator_options = FlatTerrain::normalized(&code.text());
                if let Mode::Create { flat, .. } = &mut self.mode {
                    *flat = None;
                }
            }
            (
                Action::NextPreset,
                Mode::Create {
                    flat: Some(code), ..
                },
            ) => {
                let next = FLAT_PRESETS
                    .iter()
                    .position(|(_, preset)| *preset == code.text().trim())
                    .map_or(0, |at| (at + 1) % FLAT_PRESETS.len());
                *code = Field::new(FLAT_PRESETS[next].1, MAX_PRESET_CHARS);
            }
            (Action::Customize, Mode::Create { settings, flat, .. }) => {
                *flat = Some(Field::new(
                    &FlatTerrain::normalized(&settings.generator_options),
                    MAX_PRESET_CHARS,
                ));
            }
            (Action::ToggleStructures, Mode::Create { settings, .. }) => {
                settings.structures = !settings.structures;
            }
            (Action::ToggleBonus, Mode::Create { settings, .. }) => {
                settings.bonus_chest = !settings.bonus_chest;
            }
            (Action::ToggleType, Mode::Create { settings, .. }) => {
                settings.world_type = match settings.world_type {
                    WorldType::Default => WorldType::Flat,
                    WorldType::Flat => WorldType::Default,
                };
                if settings.world_type == WorldType::Flat && settings.generator_options.is_empty() {
                    settings.generator_options = CLASSIC_FLAT.into();
                }
            }
            (Action::Cancel, _) => {
                self.mode = Mode::List;
                self.message = None;
            }
            (Action::Play, Mode::List) if playable => {
                return self.selected_folder().map(|f| Outcome::Play(f.to_string()));
            }
            (Action::CreateNew, Mode::List) => {
                self.message = None;
                self.mode = Mode::Create {
                    name: Field::new("New World", MAX_NAME_CHARS),
                    seed: Field::new("", 20),
                    settings: WorldSettings::default(),
                    cheats_set: false,
                    more: false,
                    flat: None,
                };
            }
            (Action::Recreate, Mode::List) if playable => {
                if let Some(entry) = self.selected_entry()
                    && let Ok(meta) = &entry.meta
                {
                    self.mode = Mode::Create {
                        name: Field::new(&format!("Copy of {}", meta.name), MAX_NAME_CHARS),
                        seed: Field::new(&meta.seed.to_string(), 20),
                        settings: WorldSettings {
                            bonus_chest: false,
                            ..meta.settings()
                        },
                        cheats_set: true,
                        more: false,
                        flat: None,
                    };
                    self.message = None;
                }
            }
            (Action::Edit, Mode::List) if playable => {
                if let Some(entry) = self.selected_entry()
                    && let Ok(meta) = &entry.meta
                {
                    self.mode = Mode::Edit {
                        folder: entry.folder.clone(),
                        name: Field::new(&meta.name, MAX_NAME_CHARS),
                        seed: meta.seed,
                        settings: meta.settings(),
                        copied: false,
                    };
                    self.message = None;
                }
            }
            (Action::Delete, Mode::List) => {
                if let Some(entry) = self.selected_entry() {
                    let name = entry
                        .meta
                        .as_ref()
                        .map_or_else(|_| entry.folder.clone(), |meta| meta.name.clone());
                    self.mode = Mode::Delete {
                        folder: entry.folder.clone(),
                        name,
                    };
                }
            }
            (
                Action::ToggleMode,
                Mode::Create {
                    settings,
                    cheats_set,
                    ..
                },
            ) => {
                settings.game_mode = settings.game_mode.toggled();
                if !*cheats_set {
                    settings.cheats = settings.game_mode == GameMode::Creative;
                }
            }
            (Action::ToggleMode, Mode::Edit { settings, .. }) => {
                settings.game_mode = settings.game_mode.toggled();
            }
            (Action::ToggleDifficulty, Mode::Edit { settings, .. }) => {
                settings.difficulty = settings.difficulty.next();
            }
            (Action::ToggleCheats, Mode::Edit { settings, .. }) => {
                settings.cheats = !settings.cheats;
            }
            (Action::CopySeed, Mode::Edit { seed, copied, .. }) => {
                *copied = true;
                return Some(Outcome::Copy(seed.to_string()));
            }
            (
                Action::ToggleCheats,
                Mode::Create {
                    settings,
                    cheats_set,
                    ..
                },
            ) => {
                settings.cheats = !settings.cheats;
                *cheats_set = true;
            }
            (Action::ToggleMore, Mode::Create { more, .. }) => {
                *more = !*more;
            }
            (
                Action::Confirm,
                Mode::Create {
                    name,
                    seed,
                    settings,
                    ..
                },
            ) if !name.text().trim().is_empty() => {
                let seed = seed_from_text(&seed.text()).unwrap_or_else(random_seed);
                let created = self
                    .saves
                    .create(&name.text(), seed, settings.clone(), now_ms());
                match created {
                    Ok((folder, _)) => {
                        self.mode = Mode::List;
                        self.selected = None;
                        self.refresh_to(&folder);
                        return Some(Outcome::Play(folder));
                    }
                    Err(error) => self.fail(&error),
                }
            }
            (
                Action::Confirm,
                Mode::Edit {
                    folder,
                    name,
                    settings,
                    ..
                },
            ) if !name.text().trim().is_empty() => {
                let result = self.saves.edit(folder, &name.text(), settings.clone());
                let folder = folder.clone();
                self.mode = Mode::List;
                match result {
                    Ok(()) => self.refresh_to(&folder),
                    Err(error) => self.fail(&error),
                }
            }
            (Action::Confirm, Mode::Delete { folder, .. }) => {
                let result = self.saves.delete(folder);
                self.mode = Mode::List;
                self.selected = None;
                self.refresh();
                if let Err(error) = result {
                    self.fail(&error);
                }
            }
            _ => {}
        }
        None
    }

    fn refresh_to(&mut self, folder: &str) {
        self.reload();
        self.selected = self.entries.iter().position(|e| e.folder == folder);
    }

    fn fail(&mut self, error: &SaveError) {
        self.message = Some(error.to_string());
    }

    pub fn draw(&mut self, ui: &mut Ui, font: &BitmapFont, now: Instant) {
        let size = ui.size();
        let (w, h) = size;
        let blink =
            (now.saturating_duration_since(self.started_at).as_millis() / 300).is_multiple_of(2);
        match &self.mode {
            Mode::List => {
                let list = self.list(size);
                self.scroll = list.clamp(self.scroll);
                widgets::background(ui);
                list.draw_back(ui, self.scroll);
                for (row, entry) in self.entries.iter().enumerate() {
                    let rect = self.row_rect(size, row);
                    if rect.y + rect.h < list.top || rect.y > list.bottom {
                        continue;
                    }
                    if self.selected == Some(row) {
                        ui.rect(
                            rect.x - 2.0,
                            rect.y - 2.0,
                            rect.w + 4.0,
                            rect.h + 4.0,
                            rgb(DARK_GRAY),
                            0.0,
                        );
                        ui.rect(
                            rect.x - 1.0,
                            rect.y - 1.0,
                            rect.w + 2.0,
                            rect.h + 2.0,
                            rgb(0),
                            0.0,
                        );
                    }
                    let icon = self.icons.get(&entry.folder).copied();
                    draw_entry(ui, font, entry, icon, rect);
                }
                if self.entries.is_empty() {
                    font.draw_centered(
                        ui,
                        w / 2.0,
                        list.top + 24.0,
                        "No worlds yet. Create one to start playing.",
                        rgb(GRAY),
                    );
                }
                list.draw_front(ui, self.scroll);
                font.draw_centered(ui, w / 2.0, 20.0, "Select World", rgb(WHITE));
                if let Some(message) = &self.message {
                    let shown = fit(ui, font, &capital(message), w - 20.0);
                    font.draw_centered(ui, w / 2.0, 22.0, &shown, rgb(RED));
                }
            }
            Mode::Create {
                flat: Some(code), ..
            } => {
                widgets::background(ui);
                font.draw_centered(ui, w / 2.0, 12.0, "Superflat Customization", rgb(WHITE));
                let field = Self::fields(size, &self.mode)[0];
                font.draw(ui, field.x, 28.0, "Preset code", rgb(GRAY));
                code.draw(ui, font, field, true, blink);
                draw_layers(ui, font, &code.text(), field, h - 60.0);
            }
            Mode::Create {
                name,
                seed,
                settings,
                more,
                ..
            } => {
                widgets::background(ui);
                font.draw_centered(ui, w / 2.0, 20.0, "Create New World", rgb(WHITE));
                let field = Self::fields(size, &self.mode)[0];
                let (x, cx) = (field.x, w / 2.0);
                if *more {
                    font.draw(ui, x, 47.0, "Seed for the World Generator", rgb(GRAY));
                    seed.draw(ui, font, field, true, blink);
                    font.draw(ui, x, 85.0, "Leave blank for a random seed", rgb(GRAY));
                    font.draw(ui, cx - 150.0, 122.0, "Villages, dungeons etc", rgb(GRAY));
                    font.draw(
                        ui,
                        cx - 150.0,
                        172.0,
                        "Commands like /gamemode, /xp",
                        rgb(GRAY),
                    );
                } else {
                    font.draw(ui, x, 47.0, "World Name", rgb(GRAY));
                    name.draw(ui, font, field, true, blink);
                    let folder = self.saves.folder_for(&name.text());
                    let saved = fit(ui, font, &format!("Will be saved in: {folder}"), 200.0);
                    font.draw(ui, x, 85.0, &saved, rgb(GRAY));
                    let [first, second] = mode_note(settings.game_mode);
                    font.draw(ui, x, 137.0, first, rgb(GRAY));
                    font.draw(ui, x, 149.0, second, rgb(GRAY));
                }
                if let Some(message) = &self.message {
                    let shown = fit(ui, font, &capital(message), w - 20.0);
                    font.draw_centered(ui, w / 2.0, h - 42.0, &shown, rgb(RED));
                }
            }
            Mode::Edit {
                name, seed, copied, ..
            } => {
                widgets::background(ui);
                font.draw_centered(ui, w / 2.0, 20.0, "Edit World", rgb(WHITE));
                let fields = Self::fields(size, &self.mode);
                font.draw(ui, fields[0].x, fields[0].y - 12.0, "World Name", rgb(GRAY));
                name.draw(ui, font, fields[0], true, blink);
                let line = if *copied {
                    format!("Seed: {seed} (copied)")
                } else {
                    format!("Seed: {seed}")
                };
                font.draw_centered(ui, w / 2.0, 152.0, &line, rgb(GRAY));
                font.draw_centered(
                    ui,
                    w / 2.0,
                    164.0,
                    "Use Re-Create to start again from a new seed",
                    rgb(DARK_GRAY),
                );
                if let Some(message) = &self.message {
                    let shown = fit(ui, font, &capital(message), w - 20.0);
                    font.draw_centered(ui, w / 2.0, 176.0, &shown, rgb(RED));
                }
            }
            Mode::Delete { name, .. } => {
                widgets::background(ui);
                font.draw_centered(
                    ui,
                    w / 2.0,
                    h / 6.0 + 20.0,
                    "Are you sure you want to delete this world?",
                    rgb(WHITE),
                );
                let shown = fit(
                    ui,
                    font,
                    &format!("'{name}' will be lost forever! (A long time!)"),
                    w - 20.0,
                );
                font.draw_centered(ui, w / 2.0, h / 6.0 + 40.0, &shown, rgb(GRAY));
            }
        }
        for item in self.items(size) {
            widgets::button(ui, font, item.rect, &item.label, item.enabled, self.cursor);
        }
    }
}

fn draw_layers(ui: &mut Ui, font: &BitmapFont, code: &str, field: Rect, bottom: f32) {
    let (left, right) = (field.x, field.x + field.w);
    let Some(flat) = FlatTerrain::parse(code) else {
        font.draw(
            ui,
            left,
            field.y + 30.0,
            "Invalid code: Classic Flat will be used",
            rgb(RED),
        );
        return;
    };
    let biome = format!("Biome: {}", flat.biome());
    font.draw(ui, left, field.y + 30.0, &biome, rgb(GRAY));
    font.draw(ui, left, field.y + 44.0, "Layer Material", rgb(WHITE));
    let label = "Height";
    let label_w = font.rendered_width(ui, label);
    font.draw(ui, right - label_w, field.y + 44.0, label, rgb(WHITE));
    let mut y = field.y + 58.0;
    for (id, meta, count) in flat.layers().into_iter().rev() {
        if y + 9.0 > bottom {
            font.draw(ui, left, y, "...", rgb(GRAY));
            break;
        }
        let name = mako_world::blocks::block_def(id).name;
        let line = if meta == 0 {
            name.to_string()
        } else {
            format!("{name}:{meta}")
        };
        font.draw(ui, left, y, &line, rgb(GRAY));
        let count = count.to_string();
        let count_w = font.rendered_width(ui, &count);
        font.draw(ui, right - count_w, y, &count, rgb(GRAY));
        y += 11.0;
    }
}

fn preset_name(code: &str) -> &'static str {
    FLAT_PRESETS
        .iter()
        .find(|(_, preset)| *preset == code.trim())
        .map_or("Custom", |(name, _)| name)
}

fn draw_entry(ui: &mut Ui, font: &BitmapFont, entry: &WorldEntry, icon: Option<u16>, rect: Rect) {
    match icon {
        Some(slot) => ui.icon(rect.x, rect.y, ICON, ICON, slot, rgb(WHITE)),
        None => ui.rect(rect.x, rect.y, ICON, ICON, rgb(0x202020), 0.0),
    }
    let x = rect.x + TEXT_X;
    let max = rect.w - TEXT_X - 4.0;
    match &entry.meta {
        Ok(meta) => {
            let title = fit(ui, font, &meta.name, max);
            font.draw(ui, x, rect.y + 1.0, &title, rgb(WHITE));
            let line = format!("{} ({})", entry.folder, played(meta.last_played));
            let line = fit(ui, font, &line, max);
            font.draw(ui, x, rect.y + 12.0, &line, rgb(GRAY));
            let line = format!("{} Mode", mode_label(meta.game_mode));
            font.draw(ui, x, rect.y + 23.0, &line, rgb(GRAY));
        }
        Err(message) => {
            let title = fit(ui, font, &entry.folder, max);
            font.draw(ui, x, rect.y + 1.0, &title, rgb(WHITE));
            font.draw(ui, x, rect.y + 12.0, "Cannot be opened", rgb(RED));
            let line = fit(ui, font, &capital(message), max);
            font.draw(ui, x, rect.y + 23.0, &line, rgb(GRAY));
        }
    }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}

fn mode_label(mode: GameMode) -> &'static str {
    match mode {
        GameMode::Survival => "Survival",
        GameMode::Creative => "Creative",
    }
}

fn difficulty_label(difficulty: Difficulty) -> &'static str {
    match difficulty {
        Difficulty::Peaceful => "Peaceful",
        Difficulty::Easy => "Easy",
        Difficulty::Normal => "Normal",
        Difficulty::Hard => "Hard",
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "ON" } else { "OFF" }
}

fn type_label(world_type: WorldType) -> &'static str {
    match world_type {
        WorldType::Default => "Default",
        WorldType::Flat => "Superflat",
    }
}

fn mode_note(mode: GameMode) -> [&'static str; 2] {
    match mode {
        GameMode::Survival => [
            "Search for resources, crafting, gain",
            "levels, health and hunger",
        ],
        GameMode::Creative => [
            "Unlimited resources, free flying and",
            "destroy blocks instantly",
        ],
    }
}

fn played(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .map(|stamp| {
            stamp
                .to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| "unknown date".into())
}

fn fit(ui: &mut Ui, font: &BitmapFont, text: &str, max: f32) -> String {
    if font.rendered_width(ui, text) <= max {
        return text.to_string();
    }
    let mut kept: Vec<char> = text.chars().collect();
    while !kept.is_empty() {
        kept.pop();
        let candidate: String = kept.iter().collect::<String>() + "...";
        if font.rendered_width(ui, &candidate) <= max {
            return candidate;
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f32, f32) = (427.0, 240.0);

    fn screen() -> (tempfile::TempDir, WorldScreen) {
        let dir = tempfile::tempdir().expect("temp dir");
        let saves = Saves::new(Some(dir.path().join("singleplayer")));
        (dir, WorldScreen::new(saves))
    }

    fn press(screen: &mut WorldScreen, label: &str) -> Option<Outcome> {
        let item = screen
            .items(SIZE)
            .into_iter()
            .find(|i| i.label == label)
            .expect(label);
        screen.set_cursor(item.rect.x + 2.0, item.rect.y + 2.0);
        screen.click(SIZE)
    }

    fn type_name(screen: &mut WorldScreen, text: &str) {
        for _ in 0..40 {
            screen.key(KeyCode::Backspace, None, SIZE);
        }
        screen.key(KeyCode::KeyA, Some(text), SIZE);
    }

    #[test]
    fn recreate_opens_create_with_the_copy_name_seed_and_mode() {
        let (_guard, mut screen) = screen();
        screen
            .saves
            .create("Hills", 12345, GameMode::Creative, 0)
            .expect("create");
        screen.refresh();
        screen.selected = Some(0);
        press(&mut screen, "Re-Create");
        let Mode::Create {
            name,
            seed,
            settings,
            ..
        } = &screen.mode
        else {
            panic!("expected the create screen");
        };
        assert_eq!(name.text(), "Copy of Hills");
        assert_eq!(seed.text(), "12345");
        assert_eq!(settings.game_mode, GameMode::Creative);
        assert!(!settings.cheats);
        press(&mut screen, "Game Mode: Creative");
        press(&mut screen, "Game Mode: Survival");
        let Mode::Create { settings, .. } = &screen.mode else {
            panic!("expected the create screen");
        };
        assert!(!settings.cheats, "a copied cheats setting is kept");
    }

    #[test]
    fn create_pages_place_their_buttons_like_vanilla() {
        let (_guard, mut screen) = screen();
        press(&mut screen, "Create New World");
        let cx = (SIZE.0 / 2.0).floor();
        let rects = |screen: &WorldScreen| -> Vec<(String, f32, f32, bool)> {
            screen
                .items(SIZE)
                .into_iter()
                .map(|i| (i.label, i.rect.x, i.rect.y, i.enabled))
                .collect()
        };
        assert_eq!(
            rects(&screen),
            [
                ("Game Mode: Survival".to_string(), cx - 75.0, 115.0, true),
                ("More World Options...".to_string(), cx - 75.0, 187.0, true),
                ("Create New World".to_string(), cx - 155.0, 212.0, true),
                ("Cancel".to_string(), cx + 5.0, 212.0, true),
            ]
        );
        press(&mut screen, "More World Options...");
        assert_eq!(
            rects(&screen),
            [
                (
                    "Generate Structures: ON".to_string(),
                    cx - 155.0,
                    100.0,
                    true
                ),
                ("World Type: Default".to_string(), cx + 5.0, 100.0, true),
                ("Allow Cheats: OFF".to_string(), cx - 155.0, 151.0, true),
                ("Bonus Chest: OFF".to_string(), cx + 5.0, 151.0, true),
                ("Done".to_string(), cx - 75.0, 187.0, true),
                ("Create New World".to_string(), cx - 155.0, 212.0, true),
                ("Cancel".to_string(), cx + 5.0, 212.0, true),
            ]
        );
        press(&mut screen, "World Type: Default");
        let customize = rects(&screen)
            .into_iter()
            .find(|r| r.0 == "Customize")
            .expect("customize");
        assert_eq!((customize.1, customize.2), (cx + 5.0, 120.0));
    }

    fn created(screen: &WorldScreen) -> &WorldSettings {
        match &screen.mode {
            Mode::Create { settings, .. } => settings,
            _ => panic!("expected the create screen"),
        }
    }

    #[test]
    fn more_options_choose_structures_bonus_chest_and_a_superflat_preset() {
        let (_guard, mut screen) = screen();
        press(&mut screen, "Create New World");
        type_name(&mut screen, "Flat");
        press(&mut screen, "More World Options...");
        press(&mut screen, "Generate Structures: ON");
        press(&mut screen, "Bonus Chest: OFF");
        press(&mut screen, "World Type: Default");
        assert_eq!(created(&screen).generator_options, CLASSIC_FLAT);
        press(&mut screen, "Customize");
        assert!(matches!(screen.mode, Mode::Create { flat: Some(_), .. }));
        press(&mut screen, "Preset: Classic Flat");
        press(&mut screen, "Preset: Tunnelers' Dream");
        press(&mut screen, "Cancel");
        assert_eq!(created(&screen).generator_options, CLASSIC_FLAT);
        press(&mut screen, "Customize");
        press(&mut screen, "Preset: Classic Flat");
        press(&mut screen, "Preset: Tunnelers' Dream");
        press(&mut screen, "Done");
        assert_eq!(created(&screen).generator_options, FLAT_PRESETS[2].1);
        press(&mut screen, "Customize");
        for _ in 0..200 {
            screen.key(KeyCode::Backspace, None, SIZE);
        }
        screen.key(
            KeyCode::KeyA,
            Some("3;minecraft:bedrock,minecraft:glass;4"),
            SIZE,
        );
        assert!(press(&mut screen, "Preset: Custom").is_none());
        assert!(matches!(screen.mode, Mode::Create { flat: Some(_), .. }));
        for _ in 0..200 {
            screen.key(KeyCode::Backspace, None, SIZE);
        }
        screen.key(
            KeyCode::KeyA,
            Some("3;minecraft:bedrock,minecraft:glass;4"),
            SIZE,
        );
        assert_eq!(screen.key(KeyCode::Enter, None, SIZE), None);
        assert!(matches!(screen.mode, Mode::Create { flat: None, .. }));
        assert_eq!(
            created(&screen).generator_options,
            "3;minecraft:bedrock,minecraft:glass;4"
        );
        let outcome = press(&mut screen, "Create New World");
        assert_eq!(outcome, Some(Outcome::Play("Flat".into())));
        let meta = screen.entries[0].meta.as_ref().expect("meta");
        assert_eq!(meta.world_type, WorldType::Flat);
        assert_eq!(
            meta.generator_options,
            "3;minecraft:bedrock,minecraft:glass;4"
        );
        assert!(!meta.structures);
        assert!(meta.bonus_chest);
    }

    #[test]
    fn recreate_copies_the_world_type_preset_and_structures_but_not_the_bonus_chest() {
        let (_guard, mut screen) = screen();
        let settings = WorldSettings {
            world_type: WorldType::Flat,
            generator_options: FLAT_PRESETS[6].1.into(),
            structures: false,
            bonus_chest: true,
            ..WorldSettings::default()
        };
        screen
            .saves
            .create("Dunes", -5, settings, 0)
            .expect("create");
        screen.refresh();
        screen.selected = Some(0);
        press(&mut screen, "Re-Create");
        let copy = created(&screen).clone();
        assert_eq!(copy.world_type, WorldType::Flat);
        assert_eq!(copy.generator_options, FLAT_PRESETS[6].1);
        assert!(!copy.structures);
        assert!(!copy.bonus_chest);
        let outcome = press(&mut screen, "Create New World");
        assert_eq!(outcome, Some(Outcome::Play("Copy of Dunes".into())));
        let meta = screen
            .entries
            .iter()
            .find(|e| e.folder == "Copy of Dunes")
            .and_then(|e| e.meta.as_ref().ok())
            .expect("copy");
        assert_eq!(meta.seed, -5);
        assert_eq!(meta.generator_options, FLAT_PRESETS[6].1);
    }

    #[test]
    fn saved_world_icons_get_a_slot_and_are_uploaded_once() {
        let (_guard, mut screen) = screen();
        let (with_icon, _) = screen
            .saves
            .create("Pictured", 1, GameMode::Survival, 5)
            .expect("create");
        screen
            .saves
            .create("Plain", 2, GameMode::Survival, 1)
            .expect("create");
        let dir = screen.saves.dir(&with_icon).expect("dir");
        let shot = mako_render::Screenshot {
            width: 80,
            height: 60,
            rgba: vec![200; 80 * 60 * 4],
        };
        crate::world_icon::save(&dir, &shot).expect("icon");
        screen.refresh();
        assert_eq!(screen.icons.len(), 1);
        assert_eq!(screen.icons.get(&with_icon), Some(&0));
        let uploads = screen.take_icon_uploads();
        assert_eq!(uploads.len(), 1);
        assert_eq!((uploads[0].1.width, uploads[0].1.height), (64, 64));
        assert!(screen.take_icon_uploads().is_empty());
        let mut ui = Ui::new();
        let font = BitmapFont::from_atlas(&[]);
        ui.begin(854, 480, 2.0);
        screen.draw(&mut ui, &font, Instant::now());
        screen.refresh();
        assert_eq!(screen.take_icon_uploads().len(), 1);
    }

    #[test]
    fn list_buttons_sit_in_the_vanilla_places() {
        let (_guard, screen) = screen();
        let rects: Vec<_> = screen
            .items(SIZE)
            .into_iter()
            .map(|i| (i.label, i.rect.x, i.rect.y, i.rect.w))
            .collect();
        let cx = (SIZE.0 / 2.0).floor();
        assert_eq!(
            rects,
            [
                ("Play Selected World".to_string(), cx - 154.0, 188.0, 150.0),
                ("Create New World".to_string(), cx + 4.0, 188.0, 150.0),
                ("Edit".to_string(), cx - 154.0, 212.0, 72.0),
                ("Delete".to_string(), cx - 76.0, 212.0, 72.0),
                ("Re-Create".to_string(), cx + 4.0, 212.0, 72.0),
                ("Cancel".to_string(), cx + 82.0, 212.0, 72.0),
            ]
        );
    }

    #[test]
    fn creating_a_world_plays_it_and_lists_it() {
        let (_guard, mut screen) = screen();
        assert!(screen.entries.is_empty());
        assert!(!screen.playable());
        press(&mut screen, "Create New World");
        assert!(matches!(screen.mode, Mode::Create { .. }));
        type_name(&mut screen, "My Island");
        press(&mut screen, "More World Options...");
        screen.key(KeyCode::KeyA, Some("hello"), SIZE);
        press(&mut screen, "Done");
        press(&mut screen, "Game Mode: Survival");
        let outcome = press(&mut screen, "Create New World");
        assert_eq!(outcome, Some(Outcome::Play("My Island".into())));
        let meta = screen.entries[0].meta.as_ref().expect("meta");
        assert_eq!(meta.name, "My Island");
        assert_eq!(meta.seed, 99_162_322);
        assert_eq!(meta.game_mode, GameMode::Creative);
        assert_eq!(screen.selected, Some(0));
    }

    #[test]
    fn creative_turns_cheats_on_until_the_player_picks_them() {
        let (_guard, mut screen) = screen();
        press(&mut screen, "Create New World");
        let cheats = |screen: &WorldScreen| match &screen.mode {
            Mode::Create { settings, .. } => settings.cheats,
            _ => panic!("expected the create screen"),
        };
        assert!(!cheats(&screen));
        press(&mut screen, "Game Mode: Survival");
        assert!(cheats(&screen));
        press(&mut screen, "Game Mode: Creative");
        assert!(!cheats(&screen));
        press(&mut screen, "More World Options...");
        press(&mut screen, "Allow Cheats: OFF");
        assert!(cheats(&screen));
        press(&mut screen, "Done");
        press(&mut screen, "Game Mode: Survival");
        press(&mut screen, "Game Mode: Creative");
        assert!(cheats(&screen));
        let outcome = press(&mut screen, "Create New World");
        assert!(matches!(outcome, Some(Outcome::Play(_))));
        let meta = screen.entries[0].meta.as_ref().expect("meta");
        assert!(meta.cheats);
        assert_eq!(meta.game_mode, GameMode::Survival);
    }

    #[test]
    fn a_blank_seed_is_random_and_a_blank_name_cannot_be_created() {
        let (_guard, mut screen) = screen();
        for _ in 0..2 {
            press(&mut screen, "Create New World");
            assert!(screen.key(KeyCode::Enter, None, SIZE).is_some());
        }
        let seeds: Vec<_> = screen
            .entries
            .iter()
            .filter_map(|e| e.meta.as_ref().ok().map(|m| m.seed))
            .collect();
        assert_eq!(seeds.len(), 2);
        assert_ne!(seeds[0], seeds[1]);
        press(&mut screen, "Create New World");
        type_name(&mut screen, "   ");
        assert_eq!(screen.key(KeyCode::Enter, None, SIZE), None);
        assert!(matches!(screen.mode, Mode::Create { .. }));
        assert_eq!(press(&mut screen, "Cancel"), None);
        assert!(matches!(screen.mode, Mode::List));
        assert_eq!(press(&mut screen, "Cancel"), Some(Outcome::Close));
    }

    #[test]
    fn edit_and_delete_with_confirmation() {
        let (_guard, mut screen) = screen();
        screen
            .saves
            .create("Old", -77, GameMode::Survival, 10)
            .expect("create");
        screen.refresh();
        screen.key(KeyCode::ArrowDown, None, SIZE);
        press(&mut screen, "Edit");
        type_name(&mut screen, "Fresh");
        press(&mut screen, "Game Mode: Survival");
        press(&mut screen, "Difficulty: Normal");
        press(&mut screen, "Allow Cheats: OFF");
        assert_eq!(
            press(&mut screen, "Copy Seed"),
            Some(Outcome::Copy("-77".into()))
        );
        assert!(matches!(screen.mode, Mode::Edit { copied: true, .. }));
        press(&mut screen, "Save");
        let meta = screen.entries[0].meta.as_ref().expect("meta");
        assert_eq!(meta.name, "Fresh");
        assert_eq!(meta.seed, -77);
        assert_eq!(meta.game_mode, GameMode::Creative);
        assert_eq!(meta.difficulty, Difficulty::Hard);
        assert!(meta.cheats);
        assert_eq!(screen.selected, Some(0));
        press(&mut screen, "Edit");
        press(&mut screen, "Allow Cheats: ON");
        press(&mut screen, "Cancel");
        assert!(screen.entries[0].meta.as_ref().expect("meta").cheats);
        press(&mut screen, "Delete");
        assert!(matches!(screen.mode, Mode::Delete { .. }));
        press(&mut screen, "Cancel");
        assert_eq!(screen.entries.len(), 1);
        press(&mut screen, "Delete");
        press(&mut screen, "Delete");
        assert!(screen.entries.is_empty());
        assert_eq!(screen.selected, None);
    }

    #[test]
    fn a_damaged_world_is_listed_with_a_message_and_cannot_be_played() {
        let (_guard, mut screen) = screen();
        let (folder, _) = screen
            .saves
            .create("Broken", 1, GameMode::Survival, 10)
            .expect("create");
        let dir = screen.saves.dir(&folder).expect("dir");
        std::fs::write(dir.join("world.json"), "{ nope").expect("write");
        screen.refresh();
        assert_eq!(screen.entries.len(), 1);
        screen.key(KeyCode::ArrowDown, None, SIZE);
        assert!(!screen.playable());
        assert_eq!(screen.key(KeyCode::Enter, None, SIZE), None);
        press(&mut screen, "Delete");
        press(&mut screen, "Delete");
        assert!(screen.entries.is_empty());
    }

    #[test]
    fn a_failed_open_shows_the_message_in_the_list() {
        let (_guard, mut screen) = screen();
        screen.show_error("The chunk file is damaged".into());
        assert!(matches!(screen.mode, Mode::List));
        assert!(screen.message.is_some());
    }

    #[test]
    fn every_mode_draws() {
        let (_guard, mut screen) = screen();
        screen
            .saves
            .create("Draw", 1, GameMode::Creative, 10)
            .expect("create");
        screen.refresh();
        let mut ui = Ui::new();
        let font = BitmapFont::from_atlas(&[]);
        let modes = [
            Mode::List,
            Mode::Create {
                name: Field::new("x", 32),
                seed: Field::new("", 20),
                settings: WorldSettings::default(),
                cheats_set: false,
                more: false,
                flat: None,
            },
            Mode::Create {
                name: Field::new("x", 32),
                seed: Field::new("", 20),
                settings: WorldSettings::default(),
                cheats_set: false,
                more: true,
                flat: None,
            },
            Mode::Create {
                name: Field::new("x", 32),
                seed: Field::new("", 20),
                settings: WorldSettings::default(),
                cheats_set: false,
                more: true,
                flat: Some(Field::new(FLAT_PRESETS[1].1, MAX_PRESET_CHARS)),
            },
            Mode::Create {
                name: Field::new("x", 32),
                seed: Field::new("", 20),
                settings: WorldSettings::default(),
                cheats_set: false,
                more: true,
                flat: Some(Field::new("broken", MAX_PRESET_CHARS)),
            },
            Mode::Edit {
                folder: "Draw".into(),
                name: Field::new("x", 32),
                seed: -42,
                settings: WorldSettings::default(),
                copied: true,
            },
            Mode::Delete {
                folder: "Draw".into(),
                name: "Draw".into(),
            },
        ];
        for mode in modes {
            screen.mode = mode;
            ui.begin(854, 480, 2.0);
            screen.draw(&mut ui, &font, Instant::now());
        }
    }
}
