// Singleplayer world screen for 1.21.11: pick a saved world, create one
// (name, game mode, world type) or delete one. The game loop starts the
// integrated server for the chosen folder.
//
// The list and the delete confirmation follow real 1.21.11 frames (oracle run
// 50950549213, scenarios `1.21.11-worlds`).

use std::time::{Duration, Instant};

use mako_assets::Image;
use mako_assets::MinecraftDir;
use mako_integrated_server::GameMode;
use mako_integrated_server::v774::{SavesV774, WorldEntryV774, WorldTypeV774};
use mako_render::{Ui, Weight, rgb, rgba};
use winit::keyboard::KeyCode;

use crate::v774_chat::{FlatSpan, MARK_ITALIC};
use crate::v774_containers::{ContainerTextures, Sprite};
use crate::v774_options::Lang;
use crate::v774_options::{draw_button, shadowed};
use crate::v774_server_hud::draw_span;
use crate::widgets::Rect;

const TEXT_SIZE: f32 = 8.0;
const GAME_VERSION: &str = "1.21.11";
/// The list lies between this height and 60 above the bottom of the screen.
const LIST_TOP: f32 = 49.0;
const LIST_FOOT: f32 = 60.0;
const ENTRY_W: f32 = 270.0;
const ENTRY_H: f32 = 36.0;
const ICON: f32 = 32.0;
const TEXT_X: f32 = 37.0;
const NARROW_SPACE: f32 = 5.0;
const BUTTON_H: f32 = 20.0;
const HALF_W: f32 = 150.0;
const SMALL_W: f32 = 71.0;
const FULL_W: f32 = 200.0;
const MAX_NAME: usize = 32;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

const WHITE: u32 = 0xffffff;
const GREY: u32 = 0x808080;
const HINT: u32 = 0xa8a8a8;
const TEXT: u32 = 0xe0e0e0;
const DISABLED: u32 = 0xa0a0a0;
const ERROR: u32 = 0xff5555;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorldAction {
    None,
    Play(String),
    Quit,
}

#[derive(Debug, Clone, PartialEq)]
enum Page {
    List,
    Create {
        name: String,
        mode: GameMode,
        world_type: WorldTypeV774,
    },
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Button {
    Play,
    Create,
    Edit,
    Delete,
    Recreate,
    Quit,
    Mode,
    Type,
    Confirm,
    Cancel,
}

pub struct WorldScreen {
    saves: SavesV774,
    worlds: Vec<WorldEntryV774>,
    /// Each world's date as the list shows it.
    dates: Vec<String>,
    /// The world picked in the list, as an index into `worlds`.
    selected: Option<usize>,
    scroll: f32,
    search: String,
    /// The search box takes the typing until a world is clicked.
    searching: bool,
    /// The picture of a world without one of its own, and its slot in the icon sheet.
    icon: Option<Image>,
    icon_slot: Option<u16>,
    page: Page,
    message: Option<String>,
    last_click: Option<(usize, Instant)>,
    opened: Instant,
}

impl WorldScreen {
    pub fn new(saves: SavesV774) -> Self {
        let mut screen = Self {
            saves,
            worlds: Vec::new(),
            dates: Vec::new(),
            selected: None,
            scroll: 0.0,
            search: String::new(),
            searching: true,
            icon: MinecraftDir::locate().ok().and_then(|dir| {
                let bytes = dir
                    .version(GAME_VERSION)
                    .ok()?
                    .read("assets/minecraft/textures/misc/unknown_server.png")
                    .ok()?;
                mako_assets::decode_png(&bytes).ok()
            }),
            icon_slot: None,
            page: Page::List,
            message: None,
            last_click: None,
            opened: Instant::now(),
        };
        screen.refresh();
        if screen.worlds.is_empty() {
            screen.page = Self::create_page();
        }
        screen
    }

    fn create_page() -> Page {
        Page::Create {
            name: "New World".into(),
            mode: GameMode::Survival,
            world_type: WorldTypeV774::Generated,
        }
    }

    pub fn show_error(&mut self, message: String) {
        self.refresh();
        self.page = Page::List;
        self.message = Some(message);
    }

    fn refresh(&mut self) {
        self.worlds = self.saves.list();
        self.dates = self
            .worlds
            .iter()
            .map(|entry| {
                entry
                    .meta
                    .as_ref()
                    .map_or_else(|_| String::new(), |meta| date(meta.last_played))
            })
            .collect();
        self.selected = None;
        self.scroll = 0.0;
        self.searching = true;
        self.search.clear();
    }

    /// Gives the default world picture its slot in the icon sheet, once.
    pub fn resolve_icons(&mut self, resolve: &mut dyn FnMut(&str, &Image) -> Option<u16>) {
        self.icon_slot = self
            .icon
            .as_ref()
            .and_then(|image| resolve("world:default", image));
    }

    fn selected_folder(&self) -> Option<String> {
        let entry = self.worlds.get(self.selected?)?;
        entry.meta.is_ok().then(|| entry.folder.clone())
    }

    /// The worlds the search box leaves, by name or folder.
    fn shown(&self) -> impl Iterator<Item = (usize, &WorldEntryV774)> + '_ {
        let query = self.search.to_lowercase();
        self.worlds.iter().enumerate().filter(move |(_, entry)| {
            query.is_empty()
                || display_name(entry).to_lowercase().contains(&query)
                || entry.folder.to_lowercase().contains(&query)
        })
    }

    fn entry_rect(&self, width: f32, row: usize) -> Rect {
        Rect::new(
            (width / 2.0).floor() - ENTRY_W / 2.0,
            LIST_TOP + 2.0 + row as f32 * ENTRY_H - self.scroll,
            ENTRY_W,
            ENTRY_H,
        )
    }

    fn max_scroll(&self, height: f32) -> f32 {
        let content = self.shown().count() as f32 * ENTRY_H + 4.0;
        (content - (height - LIST_FOOT - LIST_TOP)).max(0.0)
    }

    fn buttons(&self, (w, h): (f32, f32)) -> Vec<(Button, Rect)> {
        let centre = (w / 2.0).floor();
        let at = |x: f32, y: f32, w: f32| Rect::new(centre + x, y, w, BUTTON_H);
        let full = |y: f32| at(-FULL_W / 2.0, y, FULL_W);
        match &self.page {
            Page::List => vec![
                (Button::Play, at(-154.0, h - 52.0, HALF_W)),
                (Button::Create, at(4.0, h - 52.0, HALF_W)),
                (Button::Edit, at(-154.0, h - 28.0, SMALL_W)),
                (Button::Delete, at(-75.0, h - 28.0, SMALL_W)),
                (Button::Recreate, at(4.0, h - 28.0, SMALL_W)),
                (Button::Quit, at(83.0, h - 28.0, SMALL_W)),
            ],
            Page::Create { .. } => vec![
                (Button::Mode, full(100.0)),
                (Button::Type, full(124.0)),
                (Button::Confirm, at(-154.0, h - 28.0, HALF_W)),
                (Button::Cancel, at(4.0, h - 28.0, HALF_W)),
            ],
            Page::Delete => {
                let y = confirm_top(h) + 50.0;
                vec![
                    (Button::Confirm, at(-152.0, y, HALF_W)),
                    (Button::Cancel, at(2.0, y, HALF_W)),
                ]
            }
        }
    }

    fn enabled(&self, button: Button) -> bool {
        match (&self.page, button) {
            (Page::List, Button::Play) => self.selected_folder().is_some(),
            (Page::List, Button::Delete) => self.selected.is_some(),
            // Not built yet.
            (Page::List, Button::Edit | Button::Recreate) => false,
            (Page::Create { name, .. }, Button::Confirm) => !name.trim().is_empty(),
            _ => true,
        }
    }

    pub fn press(&mut self, cursor: (f32, f32), size: (f32, f32)) -> WorldAction {
        if let Some((button, _)) = self
            .buttons(size)
            .into_iter()
            .find(|(_, rect)| rect.contains(cursor))
        {
            if !self.enabled(button) {
                return WorldAction::None;
            }
            return self.click(button);
        }
        if self.page != Page::List {
            return WorldAction::None;
        }
        let search = search_rect(size.0);
        if search.contains(cursor) {
            self.searching = true;
            return WorldAction::None;
        }
        if cursor.1 < LIST_TOP || cursor.1 >= size.1 - LIST_FOOT {
            return WorldAction::None;
        }
        let hit = self.shown().enumerate().find_map(|(row, (index, _))| {
            let rect = self.entry_rect(size.0, row);
            rect.contains(cursor).then_some((index, rect))
        });
        let Some((index, rect)) = hit else {
            return WorldAction::None;
        };
        let now = Instant::now();
        let double = self
            .last_click
            .is_some_and(|(last, at)| last == index && now.duration_since(at) <= DOUBLE_CLICK);
        self.selected = Some(index);
        self.searching = false;
        self.last_click = Some((index, now));
        // The arrow drawn over the picture plays at once.
        if (double || icon_rect(rect).contains(cursor))
            && let Some(folder) = self.selected_folder()
        {
            return WorldAction::Play(folder);
        }
        WorldAction::None
    }

    fn click(&mut self, button: Button) -> WorldAction {
        self.message = None;
        match (&mut self.page, button) {
            (Page::List, Button::Play) => self
                .selected_folder()
                .map_or(WorldAction::None, WorldAction::Play),
            (Page::List, Button::Create) => {
                self.page = Self::create_page();
                WorldAction::None
            }
            (Page::List, Button::Delete) => {
                self.page = Page::Delete;
                WorldAction::None
            }
            (Page::List, Button::Quit) => WorldAction::Quit,
            (Page::Create { mode, .. }, Button::Mode) => {
                *mode = match mode {
                    GameMode::Survival => GameMode::Creative,
                    GameMode::Creative => GameMode::Survival,
                };
                WorldAction::None
            }
            (Page::Create { world_type, .. }, Button::Type) => {
                *world_type = match world_type {
                    WorldTypeV774::Generated => WorldTypeV774::Flat,
                    WorldTypeV774::Flat => WorldTypeV774::Generated,
                };
                WorldAction::None
            }
            (Page::Create { .. }, Button::Confirm) => self.create(),
            (Page::Create { .. }, Button::Cancel) | (Page::Delete, Button::Cancel) => {
                self.refresh();
                self.page = Page::List;
                WorldAction::None
            }
            (Page::Delete, Button::Confirm) => {
                if let Some(entry) = self.selected.and_then(|i| self.worlds.get(i))
                    && let Err(error) = self.saves.delete(&entry.folder)
                {
                    self.message = Some(format!("Cannot delete the world: {error}"));
                }
                self.refresh();
                self.page = Page::List;
                WorldAction::None
            }
            _ => WorldAction::None,
        }
    }

    fn create(&mut self) -> WorldAction {
        let Page::Create {
            name,
            mode,
            world_type,
        } = &self.page
        else {
            return WorldAction::None;
        };
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as i64);
        match self.saves.create(
            name.trim(),
            seed,
            *mode,
            *world_type,
            mako_integrated_server::now_ms(),
        ) {
            Ok((folder, _)) => WorldAction::Play(folder),
            Err(error) => {
                self.message = Some(format!("Cannot create the world: {error}"));
                WorldAction::None
            }
        }
    }

    /// Keyboard on the world screen; `text` is what the key typed.
    pub fn key(&mut self, code: KeyCode, text: Option<&str>, height: f32) -> WorldAction {
        match &mut self.page {
            Page::Create { name, .. } => match code {
                KeyCode::Backspace => {
                    name.pop();
                }
                KeyCode::Enter | KeyCode::NumpadEnter if !name.trim().is_empty() => {
                    return self.create();
                }
                KeyCode::Escape => return self.click(Button::Cancel),
                _ => type_into(name, text),
            },
            Page::Delete if code == KeyCode::Escape => return self.click(Button::Cancel),
            Page::List => match code {
                KeyCode::Escape => return WorldAction::Quit,
                KeyCode::ArrowUp => self.step(-1, height),
                KeyCode::ArrowDown => self.step(1, height),
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    if let Some(folder) = self.selected_folder() {
                        return WorldAction::Play(folder);
                    }
                }
                KeyCode::Backspace if self.searching => {
                    self.search.pop();
                    self.searched();
                }
                _ if self.searching && text.is_some() => {
                    type_into(&mut self.search, text);
                    self.searched();
                }
                _ => {}
            },
            Page::Delete => {}
        }
        WorldAction::None
    }

    fn searched(&mut self) {
        self.scroll = 0.0;
        if self
            .selected
            .is_some_and(|selected| self.shown().all(|(index, _)| index != selected))
        {
            self.selected = None;
        }
    }

    /// The arrow keys move through the worlds the search leaves.
    fn step(&mut self, by: isize, height: f32) {
        let shown: Vec<usize> = self.shown().map(|(index, _)| index).collect();
        let Some(last) = shown.len().checked_sub(1) else {
            return;
        };
        let at = self
            .selected
            .and_then(|selected| shown.iter().position(|index| *index == selected));
        let next = at.map_or(0, |at| at.saturating_add_signed(by).min(last));
        self.selected = Some(shown[next]);
        self.searching = false;
        // The whole entry stays in the list, going up and going down.
        let top = next as f32 * ENTRY_H;
        let view = height - LIST_FOOT - LIST_TOP;
        self.scroll = self
            .scroll
            .clamp((top + ENTRY_H + 4.0 - view).min(top), top);
    }

    /// Half an entry a notch.
    pub fn scroll(&mut self, notches: i32, height: f32) {
        let next = self.scroll - notches as f32 * ENTRY_H / 2.0;
        self.scroll = next.clamp(0.0, self.max_scroll(height));
    }

    pub fn draw(&self, ui: &mut Ui, cursor: (f32, f32), lang: &Lang, textures: &ContainerTextures) {
        let (w, h) = ui.size();
        ui.gradient_rect(
            (0.0, 0.0, w, h),
            (rgba(0x1a2433, 1.0), rgba(0x0b0f16, 1.0)),
            0.0,
        );
        match &self.page {
            Page::List => {
                centred(
                    ui,
                    w,
                    8.0,
                    tr(lang, "selectWorld.title", "Select World"),
                    WHITE,
                );
                self.draw_list(ui, cursor, lang, textures);
            }
            Page::Create { name, .. } => {
                let title = tr(lang, "selectWorld.create", "Create New World");
                centred(ui, w, 14.0, title, WHITE);
                let field = Rect::new((w / 2.0).floor() - FULL_W / 2.0, 60.0, FULL_W, BUTTON_H);
                let label = tr(lang, "selectWorld.enterName", "World Name");
                shadowed(ui, field.x, field.y - 12.0, label, DISABLED);
                draw_field(ui, field, name, self.caret(), true);
            }
            Page::Delete => {
                let top = confirm_top(h);
                let question = tr(
                    lang,
                    "selectWorld.deleteQuestion",
                    "Are you sure you want to delete this world?",
                );
                centred(ui, w, top, question, WHITE);
                let name = self
                    .selected
                    .and_then(|i| self.worlds.get(i))
                    .map_or_else(String::new, display_name);
                let warning = tr(
                    lang,
                    "selectWorld.deleteWarning",
                    "'%s' will be lost forever! (A long time!)",
                )
                .replacen("%s", &name, 1);
                centred(ui, w, top + 17.0, &warning, WHITE);
            }
        }
        for (button, rect) in self.buttons((w, h)) {
            let enabled = self.enabled(button);
            let hover = enabled && rect.contains(cursor);
            draw_button(ui, rect, &self.label(button, lang), enabled, hover, TEXT);
        }
        if let Some(message) = &self.message {
            centred(ui, w, h - 66.0, message, ERROR);
        }
    }

    fn caret(&self) -> &'static str {
        if (self.opened.elapsed().as_millis() / 300).is_multiple_of(2) {
            "_"
        } else {
            ""
        }
    }

    fn draw_list(
        &self,
        ui: &mut Ui,
        cursor: (f32, f32),
        lang: &Lang,
        textures: &ContainerTextures,
    ) {
        let (w, h) = ui.size();
        let foot = h - LIST_FOOT;
        let caret = if self.searching { self.caret() } else { "" };
        draw_field(ui, search_rect(w), &self.search, caret, self.searching);
        if self.search.is_empty() && !self.searching {
            let hint = tr(lang, "gui.selectWorld.search", "Search...");
            draw_hint(ui, search_rect(w), hint);
        }
        ui.rect(
            0.0,
            LIST_TOP,
            w,
            foot - LIST_TOP,
            rgba(0, 112.0 / 255.0),
            0.0,
        );
        for (y, color, alpha) in [
            (LIST_TOP - 2.0, WHITE, 0.2),
            (LIST_TOP - 1.0, 0, 0.75),
            (foot, 0, 0.75),
            (foot + 1.0, WHITE, 0.2),
        ] {
            ui.rect(0.0, y, w, 1.0, rgba(color, alpha), 0.0);
        }
        ui.set_clip(Some((0.0, LIST_TOP, w, foot - LIST_TOP)));
        let in_list = cursor.1 >= LIST_TOP && cursor.1 < foot;
        for (row, (index, entry)) in self.shown().enumerate() {
            let rect = self.entry_rect(w, row);
            if rect.y + rect.h < LIST_TOP || rect.y > foot {
                continue;
            }
            if self.selected == Some(index) {
                let edge = if self.searching { GREY } else { WHITE };
                ui.rect(rect.x, rect.y, rect.w, rect.h, rgb(edge), 0.0);
                ui.rect(
                    rect.x + 1.0,
                    rect.y + 1.0,
                    rect.w - 2.0,
                    rect.h - 2.0,
                    rgb(0),
                    0.0,
                );
            }
            let icon = icon_rect(rect);
            match self.icon_slot {
                Some(slot) => ui.icon(icon.x, icon.y, icon.w, icon.h, slot, rgb(WHITE)),
                None => ui.rect(icon.x, icon.y, icon.w, icon.h, rgb(0x202020), 0.0),
            }
            if in_list && rect.contains(cursor) {
                ui.rect(
                    icon.x,
                    icon.y,
                    icon.w,
                    icon.h,
                    rgba(0x909090, 160.0 / 255.0),
                    0.0,
                );
                let sprite = if icon.contains(cursor) {
                    Sprite::WorldJoinHighlighted
                } else {
                    Sprite::WorldJoin
                };
                if let Some(src) = textures.sprite(sprite) {
                    ui.sprite(icon.x, icon.y, icon.w, icon.h, src, rgb(WHITE));
                }
            }
            self.draw_entry(ui, lang, index, entry, rect);
        }
        ui.set_clip(None);
        let max = self.max_scroll(h);
        if max > 0.0 {
            let track = foot - LIST_TOP;
            let thumb = (track * track / (track + max))
                .floor()
                .clamp(32.0, track - 8.0);
            let y = LIST_TOP + ((track - thumb) * self.scroll / max).floor();
            let x = (w / 2.0).floor() + ENTRY_W / 2.0 + 8.0;
            ui.rect(x, LIST_TOP, 6.0, track, rgb(0), 0.0);
            ui.rect(x, y, 6.0, thumb, rgb(0x808080), 0.0);
            ui.rect(x, y, 5.0, thumb - 1.0, rgb(0xc0c0c0), 0.0);
        }
    }

    fn draw_entry(
        &self,
        ui: &mut Ui,
        lang: &Lang,
        index: usize,
        entry: &WorldEntryV774,
        rect: Rect,
    ) {
        let x = rect.x + TEXT_X;
        let room = ENTRY_W - TEXT_X - 2.0;
        let name = fit(ui, &display_name(entry), room);
        shadowed(ui, x, rect.y + 3.0, &name, WHITE);
        match &entry.meta {
            Ok(meta) => {
                let played = format!("{} ({})", entry.folder, self.dates[index]);
                let played = fit(ui, &played, room);
                draw_dated(ui, x, rect.y + 14.0, &played);
                let mode = match meta.game_mode {
                    GameMode::Survival => tr(lang, "gameMode.survival", "Survival Mode"),
                    GameMode::Creative => tr(lang, "gameMode.creative", "Creative Mode"),
                };
                let line = format!(
                    "{mode}, {} {}",
                    tr(lang, "selectWorld.version", "Version:"),
                    GAME_VERSION,
                );
                let line = fit(ui, &line, room);
                shadowed(ui, x, rect.y + 23.0, &line, GREY);
            }
            Err(error) => {
                shadowed(ui, x, rect.y + 14.0, &entry.folder, GREY);
                let line = fit(ui, error, room);
                shadowed(ui, x, rect.y + 23.0, &line, ERROR);
            }
        }
    }

    fn label(&self, button: Button, lang: &Lang) -> String {
        let (key, fallback) = match (&self.page, button) {
            (_, Button::Play) => ("selectWorld.select", "Play Selected World"),
            (_, Button::Create) => ("selectWorld.create", "Create New World"),
            (_, Button::Edit) => ("selectWorld.edit", "Edit"),
            (_, Button::Delete) => ("selectWorld.delete", "Delete"),
            (_, Button::Recreate) => ("selectWorld.recreate", "Re-Create"),
            (_, Button::Quit) => ("gui.back", "Back"),
            (Page::Create { mode, .. }, Button::Mode) => {
                let mode = match mode {
                    GameMode::Survival => tr(lang, "selectWorld.gameMode.survival", "Survival"),
                    GameMode::Creative => tr(lang, "selectWorld.gameMode.creative", "Creative"),
                };
                return format!("{}: {mode}", tr(lang, "selectWorld.gameMode", "Game Mode"));
            }
            (Page::Create { world_type, .. }, Button::Type) => {
                let kind = match world_type {
                    WorldTypeV774::Generated => tr(lang, "generator.minecraft.normal", "Default"),
                    WorldTypeV774::Flat => tr(lang, "generator.minecraft.flat", "Superflat"),
                };
                return format!("{}: {kind}", tr(lang, "selectWorld.mapType", "World Type"));
            }
            (Page::Delete, Button::Confirm) => ("selectWorld.deleteButton", "Delete"),
            (_, Button::Confirm) => ("selectWorld.create", "Create New World"),
            (_, Button::Cancel) => ("gui.cancel", "Cancel"),
            _ => ("", ""),
        };
        tr(lang, key, fallback).to_owned()
    }
}

fn tr<'a>(lang: &'a Lang, key: &str, fallback: &'a str) -> &'a str {
    lang.get(key).map_or(fallback, String::as_str)
}

fn display_name(entry: &WorldEntryV774) -> String {
    entry
        .meta
        .as_ref()
        .map_or_else(|_| entry.folder.clone(), |meta| meta.name.clone())
}

/// A date as the real list writes it in US English: `12/17/25, 7:33 PM` with a narrow space
/// before `PM`, local time.
fn date(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms).map_or_else(
        |_| String::new(),
        |at| {
            at.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%-m/%-d/%y, %-I:%M\u{202f}%p")
                .to_string()
        },
    )
}

/// The game's font has no narrow no-break space: the real list draws it 5 pixels wide (real
/// frame `w1_list`).
fn draw_dated(ui: &mut Ui, x: f32, y: f32, line: &str) {
    let Some((time, rest)) = line.split_once('\u{202f}') else {
        shadowed(ui, x, y, line, GREY);
        return;
    };
    shadowed(ui, x, y, time, GREY);
    let width = ui.text_width(time, TEXT_SIZE, Weight::Regular);
    shadowed(ui, x + width + NARROW_SPACE, y, rest, GREY);
}

/// The grey italic word in an empty search box that does not have the keyboard.
fn draw_hint(ui: &mut Ui, rect: Rect, text: &str) {
    let hint = FlatSpan {
        events: None,
        text: text.to_owned(),
        color: HINT,
        bold: false,
        marks: MARK_ITALIC,
    };
    let (x, y) = (rect.x + 4.0, rect.y + 6.0);
    let dark = rgb((HINT >> 2) & 0x3f3f3f);
    draw_span(ui, x + 1.0, y + 1.0, &hint, Weight::Regular, dark);
    draw_span(ui, x, y, &hint, Weight::Regular, rgb(HINT));
}

fn type_into(into: &mut String, text: Option<&str>) {
    for c in text.unwrap_or("").chars() {
        if !c.is_control() && into.chars().count() < MAX_NAME {
            into.push(c);
        }
    }
}

fn search_rect(width: f32) -> Rect {
    Rect::new((width / 2.0).floor() - 100.0, 21.0, FULL_W, BUTTON_H)
}

fn icon_rect(entry: Rect) -> Rect {
    Rect::new(entry.x + 2.0, entry.y + 2.0, ICON, ICON)
}

/// The confirmation's column is centred: question, 8 px, warning, 24 px, buttons.
fn confirm_top(height: f32) -> f32 {
    ((height - 70.0) / 2.0).floor().max(0.0)
}

fn draw_field(ui: &mut Ui, rect: Rect, text: &str, caret: &str, focused: bool) {
    let edge = if focused { WHITE } else { DISABLED };
    ui.rect(rect.x, rect.y, rect.w, rect.h, rgb(edge), 0.0);
    ui.rect(
        rect.x + 1.0,
        rect.y + 1.0,
        rect.w - 2.0,
        rect.h - 2.0,
        rgb(0),
        0.0,
    );
    let text = format!("{text}{caret}");
    shadowed(ui, rect.x + 4.0, rect.y + 6.0, &text, TEXT);
}

/// The text cut to `width` with three dots.
fn fit(ui: &mut Ui, text: &str, width: f32) -> String {
    let measure = |ui: &mut Ui, text: &str| ui.text_width(text, TEXT_SIZE, Weight::Regular);
    if measure(ui, text) <= width {
        return text.to_owned();
    }
    let mut cut = text.to_owned();
    while cut.pop().is_some() {
        let dotted = format!("{cut}...");
        if measure(ui, &dotted) <= width {
            return dotted;
        }
    }
    String::new()
}

fn centred(ui: &mut Ui, width: f32, y: f32, text: &str, color: u32) {
    let w = ui.text_width(text, TEXT_SIZE, Weight::Regular);
    shadowed(
        ui,
        (width / 2.0).floor() - (w / 2.0).floor(),
        y,
        text,
        color,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f32, f32) = (427.0, 240.0);

    fn screen(dir: &std::path::Path) -> WorldScreen {
        WorldScreen::new(SavesV774::new(Some(dir.join("saves-1.21.11"))))
    }

    fn centre_of(screen: &WorldScreen, button: Button) -> (f32, f32) {
        let (_, rect) = screen
            .buttons(SIZE)
            .into_iter()
            .find(|(b, _)| *b == button)
            .unwrap();
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    #[test]
    fn no_worlds_opens_create_and_creating_plays_a_survival_default_world() {
        let dir = tempfile::tempdir().unwrap();
        let mut screen = screen(dir.path());
        assert!(matches!(screen.page, Page::Create { .. }));
        let action = screen.press(centre_of(&screen, Button::Confirm), SIZE);
        let WorldAction::Play(folder) = action else {
            panic!("expected Play, got {action:?}");
        };
        let saves = SavesV774::new(Some(dir.path().join("saves-1.21.11")));
        let worlds = saves.list();
        assert_eq!(worlds.len(), 1);
        assert_eq!(worlds[0].folder, folder);
        let meta = worlds[0].meta.as_ref().unwrap();
        assert_eq!(meta.name, "New World");
        assert_eq!(meta.game_mode, GameMode::Survival);
        assert_eq!(meta.world_type, WorldTypeV774::Generated);
    }

    #[test]
    fn typing_names_the_world_and_toggles_change_mode_and_type() {
        let dir = tempfile::tempdir().unwrap();
        let mut screen = screen(dir.path());
        for _ in 0.."New World".len() {
            screen.key(KeyCode::Backspace, None, SIZE.1);
        }
        screen.key(KeyCode::KeyA, Some("Base"), SIZE.1);
        screen.press(centre_of(&screen, Button::Mode), SIZE);
        screen.press(centre_of(&screen, Button::Type), SIZE);
        let action = screen.key(KeyCode::Enter, None, SIZE.1);
        assert!(matches!(action, WorldAction::Play(_)));
        let worlds = SavesV774::new(Some(dir.path().join("saves-1.21.11"))).list();
        let meta = worlds[0].meta.as_ref().unwrap();
        assert_eq!(meta.name, "Base");
        assert_eq!(meta.game_mode, GameMode::Creative);
        assert_eq!(meta.world_type, WorldTypeV774::Flat);
    }

    #[test]
    fn the_list_plays_and_deletes_the_selected_world() {
        let dir = tempfile::tempdir().unwrap();
        let saves = SavesV774::new(Some(dir.path().join("saves-1.21.11")));
        let (folder, _) = saves
            .create("Old", 1, GameMode::Creative, WorldTypeV774::Flat, 1)
            .unwrap();
        let mut screen = screen(dir.path());
        assert_eq!(screen.page, Page::List);
        // Nothing is picked until a world is.
        assert!(!screen.enabled(Button::Play) && !screen.enabled(Button::Delete));
        screen.key(KeyCode::ArrowDown, None, SIZE.1);
        assert_eq!(
            screen.press(centre_of(&screen, Button::Play), SIZE),
            WorldAction::Play(folder)
        );
        screen.press(centre_of(&screen, Button::Delete), SIZE);
        assert_eq!(screen.page, Page::Delete);
        screen.press(centre_of(&screen, Button::Confirm), SIZE);
        assert!(saves.list().is_empty());
        assert_eq!(screen.page, Page::List);
        assert_eq!(
            screen.press(centre_of(&screen, Button::Quit), SIZE),
            WorldAction::Quit
        );
    }

    #[test]
    fn an_empty_name_cannot_be_created() {
        let dir = tempfile::tempdir().unwrap();
        let mut screen = screen(dir.path());
        for _ in 0..20 {
            screen.key(KeyCode::Backspace, None, SIZE.1);
        }
        assert_eq!(
            screen.press(centre_of(&screen, Button::Confirm), SIZE),
            WorldAction::None
        );
        assert_eq!(screen.key(KeyCode::Enter, None, SIZE.1), WorldAction::None);
    }

    #[test]
    fn typing_searches_until_a_world_is_clicked() {
        let dir = tempfile::tempdir().unwrap();
        let saves = SavesV774::new(Some(dir.path().join("saves-1.21.11")));
        for name in ["Alpha", "Beta"] {
            saves
                .create(name, 1, GameMode::Creative, WorldTypeV774::Flat, 1)
                .unwrap();
        }
        let mut screen = screen(dir.path());
        screen.key(KeyCode::KeyB, Some("bet"), SIZE.1);
        assert_eq!(screen.shown().count(), 1);
        let row = screen.entry_rect(SIZE.0, 0);
        screen.press((row.x + 100.0, row.y + 5.0), SIZE);
        screen.key(KeyCode::KeyZ, Some("z"), SIZE.1);
        assert_eq!(screen.shown().count(), 1);
        let picture = icon_rect(screen.entry_rect(SIZE.0, 0));
        assert!(matches!(
            screen.press((picture.x + 5.0, picture.y + 5.0), SIZE),
            WorldAction::Play(_)
        ));
    }

    #[test]
    fn the_arrows_keep_the_selected_world_in_view() {
        let dir = tempfile::tempdir().unwrap();
        let saves = SavesV774::new(Some(dir.path().join("saves-1.21.11")));
        for name in ["A", "B", "C", "D", "E", "F"] {
            saves
                .create(name, 1, GameMode::Creative, WorldTypeV774::Flat, 1)
                .unwrap();
        }
        let mut screen = screen(dir.path());
        let in_view = |screen: &WorldScreen| {
            let rect = screen.entry_rect(SIZE.0, screen.selected.unwrap());
            rect.y >= LIST_TOP && rect.y + rect.h <= SIZE.1 - LIST_FOOT
        };
        for _ in 0..6 {
            screen.key(KeyCode::ArrowDown, None, SIZE.1);
            assert!(in_view(&screen), "scroll {}", screen.scroll);
        }
        assert!(screen.scroll > 0.0);
        for _ in 0..6 {
            screen.key(KeyCode::ArrowUp, None, SIZE.1);
            assert!(in_view(&screen), "scroll {}", screen.scroll);
        }
        assert_eq!(screen.scroll, 0.0);
    }
}
