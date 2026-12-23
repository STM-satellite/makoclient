// Singleplayer world screen for 1.21.11: pick a saved world, create one
// (name, game mode, world type) or delete one. The game loop starts the
// integrated server for the chosen folder.
//
// The list and the delete confirmation follow real 1.21.11 frames (oracle run
// 50950549213, scenarios `1.21.11-worlds`).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use mako_assets::Image;
use mako_assets::MinecraftDir;
use mako_integrated_server::GameMode;
use mako_integrated_server::v774::{SavesV774, WorldEntryV774, WorldMetaV774, WorldTypeV774};
use mako_render::{Ui, Weight, rgb, rgba};
use winit::keyboard::KeyCode;

use crate::v774_chat::{FlatSpan, MARK_ITALIC, wrap_spans};
use crate::v774_containers::{Background, ContainerTextures, Sprite};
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
/// Save and Cancel on the edit screen.
const EDIT_W: f32 = 97.0;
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
    /// Show a world's folder in the system's file manager.
    OpenFolder(PathBuf),
    Quit,
}

/// The create screen's three tabs (real frames of oracle run 50960239749).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Game,
    World,
    More,
}

const TABS: [(Tab, &str, &str); 3] = [
    (Tab::Game, "createWorld.tab.game.title", "Game"),
    (Tab::World, "createWorld.tab.world.title", "World"),
    (Tab::More, "createWorld.tab.more.title", "More"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Survival,
    Hardcore,
    Creative,
}

/// The real list of world types; only the first two can be made here.
const WORLD_TYPES: [(&str, &str, Option<WorldTypeV774>); 5] = [
    (
        "generator.minecraft.normal",
        "Default",
        Some(WorldTypeV774::Generated),
    ),
    (
        "generator.minecraft.flat",
        "Superflat",
        Some(WorldTypeV774::Flat),
    ),
    ("generator.minecraft.large_biomes", "Large Biomes", None),
    ("generator.minecraft.amplified", "AMPLIFIED", None),
    (
        "generator.minecraft.single_biome_surface",
        "Single Biome",
        None,
    ),
];

const DIFFICULTIES: [&str; 4] = ["peaceful", "easy", "normal", "hard"];
const UNSUPPORTED: &str = "Not supported by this client yet";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Draft {
    tab: Tab,
    name: String,
    seed: String,
    /// The text goes to the seed field or the name field.
    typing: bool,
    mode: Mode,
    difficulty: u8,
    world_type: usize,
}

#[derive(Debug, Clone, PartialEq)]
enum Page {
    List,
    Create(Draft),
    /// The text in the name field.
    Edit(String),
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
    Difficulty,
    Commands,
    Type,
    Customize,
    Structures,
    BonusChest,
    GameRules,
    Experiments,
    DataPacks,
    ResetIcon,
    Folder,
    Backup,
    BackupsFolder,
    Optimize,
    Save,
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
        Page::Create(Draft {
            tab: Tab::Game,
            name: "New World".into(),
            seed: String::new(),
            typing: true,
            mode: Mode::Survival,
            difficulty: 2,
            world_type: 0,
        })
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
        match &self.page {
            Page::List => vec![
                (Button::Play, at(-154.0, h - 52.0, HALF_W)),
                (Button::Create, at(4.0, h - 52.0, HALF_W)),
                (Button::Edit, at(-154.0, h - 28.0, SMALL_W)),
                (Button::Delete, at(-75.0, h - 28.0, SMALL_W)),
                (Button::Recreate, at(4.0, h - 28.0, SMALL_W)),
                (Button::Quit, at(83.0, h - 28.0, SMALL_W)),
            ],
            Page::Create(draft) => {
                let moved = |x: f32, y: f32, w: f32| at(x, y + create_shift(h), w);
                let row = |b, y| (b, moved(-105.0, y, 210.0));
                let mut buttons = match draft.tab {
                    Tab::Game => vec![
                        row(Button::Mode, 76.0),
                        row(Button::Difficulty, 104.0),
                        row(Button::Commands, 132.0),
                    ],
                    Tab::World => vec![
                        (Button::Type, moved(-155.0, 35.0, HALF_W)),
                        (Button::Customize, moved(5.0, 35.0, HALF_W)),
                        (Button::Structures, moved(111.0, 108.0, 44.0)),
                        (Button::BonusChest, moved(111.0, 132.0, 44.0)),
                    ],
                    Tab::More => vec![
                        row(Button::GameRules, 41.0),
                        row(Button::Experiments, 69.0),
                        row(Button::DataPacks, 97.0),
                    ],
                };
                buttons.push((Button::Confirm, at(-154.0, h - 26.0, HALF_W)));
                buttons.push((Button::Cancel, at(4.0, h - 26.0, HALF_W)));
                buttons
            }
            Page::Edit(_) => {
                let shift = edit_shift(h);
                let row = |b, y| (b, at(-100.0, y + shift, FULL_W));
                vec![
                    row(Button::ResetIcon, 67.0),
                    row(Button::Folder, 92.0),
                    row(Button::Backup, 117.0),
                    row(Button::BackupsFolder, 142.0),
                    row(Button::Optimize, 167.0),
                    (Button::Save, at(-100.0, 217.0 + shift, EDIT_W)),
                    (Button::Cancel, at(2.0, 217.0 + shift, EDIT_W)),
                ]
            }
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
            (Page::List, Button::Edit | Button::Recreate) => self.selected_folder().is_some(),
            (Page::Edit(name), Button::Save) => !name.trim().is_empty(),
            (
                Page::Edit(_),
                Button::ResetIcon | Button::Backup | Button::BackupsFolder | Button::Optimize,
            ) => false,
            (Page::Create(draft), Button::Confirm) => draft.playable(),
            (Page::Create(draft), Button::Difficulty) => draft.mode != Mode::Hardcore,
            (
                Page::Create(_),
                Button::Commands
                | Button::Customize
                | Button::Structures
                | Button::BonusChest
                | Button::GameRules
                | Button::Experiments
                | Button::DataPacks,
            ) => false,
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
            // A clicked button takes the keyboard from the text field.
            if let Page::Create(draft) = &mut self.page {
                draft.typing = false;
            }
            return self.click(button);
        }
        if let Page::Create(draft) = &mut self.page {
            draft.press(cursor, size);
            return WorldAction::None;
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
            (Page::List, Button::Edit) => {
                if let Some(meta) = self.selected_meta() {
                    self.page = Page::Edit(meta.name.clone());
                }
                WorldAction::None
            }
            (Page::List, Button::Recreate) => {
                if let Some(meta) = self.selected_meta() {
                    self.page = Page::Create(Draft::of(meta));
                }
                WorldAction::None
            }
            (Page::Edit(_), Button::Folder) => self
                .selected_folder()
                .and_then(|folder| self.saves.dir(&folder).ok())
                .map_or(WorldAction::None, WorldAction::OpenFolder),
            (Page::Edit(_), Button::Save) => {
                self.rename();
                WorldAction::None
            }
            (Page::List, Button::Quit) => WorldAction::Quit,
            (Page::Create(draft), Button::Mode) => {
                draft.mode = match draft.mode {
                    Mode::Survival => Mode::Hardcore,
                    Mode::Hardcore => Mode::Creative,
                    Mode::Creative => Mode::Survival,
                };
                WorldAction::None
            }
            (Page::Create(draft), Button::Difficulty) => {
                draft.difficulty = (draft.difficulty + 1) % DIFFICULTIES.len() as u8;
                WorldAction::None
            }
            (Page::Create(draft), Button::Type) => {
                draft.world_type = (draft.world_type + 1) % WORLD_TYPES.len();
                WorldAction::None
            }
            (Page::Create(_), Button::Confirm) => self.create(),
            (_, Button::Cancel) => {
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

    fn selected_meta(&self) -> Option<&WorldMetaV774> {
        self.worlds.get(self.selected?)?.meta.as_ref().ok()
    }

    fn rename(&mut self) {
        let Page::Edit(name) = &self.page else {
            return;
        };
        if name.trim().is_empty() {
            return;
        }
        let renamed = self
            .selected_folder()
            .map(|folder| self.saves.rename(&folder, name));
        self.refresh();
        self.page = Page::List;
        if let Some(Err(error)) = renamed {
            self.message = Some(format!("Cannot rename the world: {error}"));
        }
    }

    fn create(&mut self) -> WorldAction {
        let Page::Create(draft) = &self.page else {
            return WorldAction::None;
        };
        let Some(world_type) = WORLD_TYPES[draft.world_type].2.filter(|_| draft.playable()) else {
            return WorldAction::None;
        };
        let mode = if draft.mode == Mode::Creative {
            GameMode::Creative
        } else {
            GameMode::Survival
        };
        let difficulty = draft.difficulty;
        let created = self.saves.create(
            draft.name.trim(),
            seed_of(&draft.seed),
            mode,
            world_type,
            mako_integrated_server::now_ms(),
        );
        match created.and_then(|(folder, _)| {
            self.saves.set_difficulty(&folder, difficulty)?;
            Ok(folder)
        }) {
            Ok(folder) => WorldAction::Play(folder),
            Err(error) => {
                self.message = Some(format!("Cannot create the world: {error}"));
                WorldAction::None
            }
        }
    }

    /// Keyboard on the world screen; `text` is what the key typed.
    pub fn key(&mut self, code: KeyCode, text: Option<&str>, height: f32) -> WorldAction {
        match &mut self.page {
            Page::Create(draft) => match code {
                KeyCode::Backspace => {
                    if let Some(field) = draft.field() {
                        field.pop();
                    }
                }
                KeyCode::Enter | KeyCode::NumpadEnter => return self.create(),
                KeyCode::Escape => return self.click(Button::Cancel),
                _ => {
                    if let Some(field) = draft.field() {
                        type_into(field, text);
                    }
                }
            },
            Page::Edit(name) => match code {
                KeyCode::Backspace => {
                    name.pop();
                }
                KeyCode::Enter | KeyCode::NumpadEnter => self.rename(),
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

    /// Half an entry a notch (measured with 5, 7 and 40 worlds, run 51050914126; the same frames
    /// give the scroll bar thumb: view squared over content, cut to whole pixels, at least 32).
    pub fn scroll(&mut self, notches: i32, height: f32) {
        let next = self.scroll - notches as f32 * ENTRY_H / 2.0;
        self.scroll = next.clamp(0.0, self.max_scroll(height));
    }

    /// How long the screen has been up, which turns the panorama behind it.
    pub fn seconds(&self) -> f64 {
        self.opened.elapsed().as_secs_f64()
    }

    /// `backdrop` says the renderer draws the panorama or the blurred world underneath.
    pub fn draw(
        &self,
        ui: &mut Ui,
        cursor: (f32, f32),
        lang: &Lang,
        textures: &ContainerTextures,
        backdrop: bool,
    ) {
        let (w, h) = ui.size();
        match textures
            .sheet(Background::MenuBackground)
            .filter(|_| backdrop)
        {
            Some(src) => ui.sprite(0.0, 0.0, w, h, src, rgb(WHITE)),
            None => ui.gradient_rect(
                (0.0, 0.0, w, h),
                (rgba(0x1a2433, 1.0), rgba(0x0b0f16, 1.0)),
                0.0,
            ),
        }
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
            Page::Create(draft) => self.draw_create(ui, draft, lang, textures),
            Page::Edit(name) => {
                centred(
                    ui,
                    w,
                    15.0,
                    tr(lang, "selectWorld.edit.title", "Edit World"),
                    WHITE,
                );
                let label = tr(lang, "selectWorld.enterName", "World Name");
                let y = 28.0 + edit_shift(h);
                shadowed(ui, (w / 2.0).floor() - 100.0, y, label, DISABLED);
                draw_field(ui, edit_field((w, h)), name, self.caret(), true);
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
        self.draw_tooltip(ui, cursor, lang);
    }

    fn draw_create(&self, ui: &mut Ui, draft: &Draft, lang: &Lang, textures: &ContainerTextures) {
        let (w, h) = ui.size();
        let centre = (w / 2.0).floor();
        let shift = create_shift(h);
        crate::v774_options::draw_separators(ui, w, 24.0, h - 35.0);
        for (index, (tab, key, fallback)) in TABS.into_iter().enumerate() {
            let rect = tab_rect(w, index);
            let selected = tab == draft.tab;
            let sprite = if selected {
                Sprite::WidgetTabSelected
            } else {
                Sprite::WidgetTab
            };
            if let Some(src) = textures.sprite(sprite) {
                draw_sliced(ui, src, rect);
            }
            let label = tr(lang, key, fallback);
            let width = ui.text_width(label, TEXT_SIZE, Weight::Regular);
            let x = rect.x + (rect.w / 2.0).floor() - (width / 2.0).floor();
            let y = if selected { 8.0 } else { 10.0 };
            shadowed(ui, x, y, label, WHITE);
            if selected {
                ui.rect(x, 22.0, width, 1.0, rgb(WHITE), 0.0);
            }
        }
        match draft.tab {
            Tab::Game => {
                let label = tr(lang, "selectWorld.enterName", "World Name");
                shadowed(ui, centre - 104.0, 35.0 + shift, label, WHITE);
                let field = name_field((w, h));
                let caret = if draft.typing { self.caret() } else { "" };
                draw_field(ui, field, &draft.name, caret, draft.typing);
            }
            Tab::World => {
                let label = tr(
                    lang,
                    "selectWorld.enterSeed",
                    "Seed for the world generator",
                );
                shadowed(ui, centre - 155.0, 63.0 + shift, label, WHITE);
                let field = seed_field((w, h));
                let caret = if draft.typing { self.caret() } else { "" };
                draw_field(ui, field, &draft.seed, caret, draft.typing);
                if draft.seed.is_empty() && !draft.typing {
                    let hint = tr(
                        lang,
                        "selectWorld.seedInfo",
                        "Leave blank for a random seed",
                    );
                    shadowed(ui, field.x + 4.0, field.y + 6.0, hint, 0x555555);
                }
                let structures = tr(lang, "selectWorld.mapFeatures", "Generate Structures");
                shadowed(ui, centre - 155.0, 114.0 + shift, structures, WHITE);
                let chest = tr(lang, "selectWorld.bonusItems", "Bonus Chest");
                shadowed(ui, centre - 155.0, 138.0 + shift, chest, WHITE);
            }
            Tab::More => {}
        }
    }

    /// The hovered button's explanation below it, as the real widgets show it.
    fn draw_tooltip(&self, ui: &mut Ui, cursor: (f32, f32), lang: &Lang) {
        let size = ui.size();
        let Some((button, rect)) = self
            .buttons(size)
            .into_iter()
            .find(|(_, rect)| rect.contains(cursor))
        else {
            return;
        };
        let Page::Create(draft) = &self.page else {
            if matches!(self.page, Page::Edit(_)) && !self.enabled(button) && button != Button::Save
            {
                draw_hover_text(ui, cursor, rect, UNSUPPORTED);
            }
            return;
        };
        let key = match button {
            Button::Difficulty => format!(
                "options.difficulty.{}.info",
                DIFFICULTIES[usize::from(draft.shown_difficulty())]
            ),
            Button::Mode => format!("selectWorld.gameMode.{}.info", draft.mode.key()),
            _ => String::new(),
        };
        let unavailable = !self.enabled(button) && button != Button::Difficulty;
        let text = match lang.get(&key) {
            _ if unavailable => UNSUPPORTED,
            _ if button == Button::Mode && draft.mode == Mode::Hardcore => UNSUPPORTED,
            Some(text) => text,
            None => return,
        };
        draw_hover_text(ui, cursor, rect, text);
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
            (Page::Create(draft), Button::Mode) => {
                let mode = match draft.mode {
                    Mode::Survival => tr(lang, "selectWorld.gameMode.survival", "Survival"),
                    Mode::Hardcore => tr(lang, "selectWorld.gameMode.hardcore", "Hardcore"),
                    Mode::Creative => tr(lang, "selectWorld.gameMode.creative", "Creative"),
                };
                return format!("{}: {mode}", tr(lang, "selectWorld.gameMode", "Game Mode"));
            }
            (Page::Create(draft), Button::Difficulty) => {
                let level = usize::from(draft.shown_difficulty());
                let key = format!("options.difficulty.{}", DIFFICULTIES[level]);
                let fallback = ["Peaceful", "Easy", "Normal", "Hard"][level];
                return format!(
                    "{}: {}",
                    tr(lang, "options.difficulty", "Difficulty"),
                    tr(lang, &key, fallback)
                );
            }
            (Page::Create(_), Button::Commands) => {
                return format!(
                    "{}: {}",
                    tr(lang, "selectWorld.allowCommands.new", "Allow Commands"),
                    tr(lang, "options.off", "OFF")
                );
            }
            (Page::Create(draft), Button::Type) => {
                let (key, fallback, _) = WORLD_TYPES[draft.world_type];
                return format!(
                    "{}: {}",
                    tr(lang, "selectWorld.mapType", "World Type"),
                    tr(lang, key, fallback)
                );
            }
            (_, Button::Customize) => ("selectWorld.customizeType", "Customize"),
            (_, Button::Structures | Button::BonusChest) => ("options.off", "OFF"),
            (_, Button::GameRules) => ("selectWorld.gameRules", "Game Rules"),
            (_, Button::Experiments) => ("selectWorld.experiments", "Experiments"),
            (_, Button::DataPacks) => ("selectWorld.dataPacks", "Data Packs"),
            (_, Button::ResetIcon) => ("selectWorld.edit.resetIcon", "Reset Icon"),
            (_, Button::Folder) => ("selectWorld.edit.openFolder", "Open World Folder"),
            (_, Button::Backup) => ("selectWorld.edit.backup", "Make Backup"),
            (_, Button::BackupsFolder) => ("selectWorld.edit.backupFolder", "Open Backups Folder"),
            (_, Button::Optimize) => ("selectWorld.edit.optimize", "Optimize World"),
            (_, Button::Save) => ("selectWorld.edit.save", "Save"),
            (Page::Delete, Button::Confirm) => ("selectWorld.deleteButton", "Delete"),
            (_, Button::Confirm) => ("selectWorld.create", "Create New World"),
            (_, Button::Cancel) => ("gui.cancel", "Cancel"),
            _ => ("", ""),
        };
        tr(lang, key, fallback).to_owned()
    }
}

impl Mode {
    fn key(self) -> &'static str {
        match self {
            Self::Survival => "survival",
            Self::Hardcore => "hardcore",
            Self::Creative => "creative",
        }
    }
}

impl Draft {
    /// The create screen filled with a world's own settings (real frames of Re-Create, oracle
    /// run 50995912492: same name, mode, type and seed).
    fn of(meta: &WorldMetaV774) -> Self {
        let mode = match meta.game_mode {
            GameMode::Survival => Mode::Survival,
            GameMode::Creative => Mode::Creative,
        };
        let world_type = WORLD_TYPES
            .iter()
            .position(|(_, _, kind)| *kind == Some(meta.world_type))
            .unwrap_or(0);
        Self {
            tab: Tab::Game,
            name: meta.name.clone(),
            seed: meta.seed.to_string(),
            typing: true,
            mode,
            difficulty: meta.difficulty.min(3),
            world_type,
        }
    }

    /// Hardcore is always hard.
    fn shown_difficulty(&self) -> u8 {
        if self.mode == Mode::Hardcore {
            3
        } else {
            self.difficulty
        }
    }

    fn playable(&self) -> bool {
        !self.name.trim().is_empty()
            && self.mode != Mode::Hardcore
            && WORLD_TYPES[self.world_type].2.is_some()
    }

    /// The text field of the tab being shown, while it has the keyboard.
    fn field(&mut self) -> Option<&mut String> {
        match self.tab {
            _ if !self.typing => None,
            Tab::Game => Some(&mut self.name),
            Tab::World => Some(&mut self.seed),
            Tab::More => None,
        }
    }

    fn press(&mut self, cursor: (f32, f32), size: (f32, f32)) {
        if let Some(index) = (0..TABS.len()).find(|&i| tab_rect(size.0, i).contains(cursor)) {
            self.tab = TABS[index].0;
            self.typing = self.tab == Tab::Game;
            return;
        }
        self.typing = match self.tab {
            Tab::Game => name_field(size).contains(cursor),
            Tab::World => seed_field(size).contains(cursor),
            Tab::More => false,
        };
    }
}

/// An empty seed is random, a number is itself and any other text is turned into a number with
/// Java's `String.hashCode` (Minecraft Wiki, "World seed"; it also says spaces around a seed are
/// trimmed), so a seed typed here makes the same world number as in the real game.
fn seed_of(text: &str) -> i64 {
    let text = text.trim();
    if text.is_empty() {
        return std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as i64);
    }
    text.parse().unwrap_or_else(|_| {
        i64::from(text.encode_utf16().fold(0i32, |hash, unit| {
            hash.wrapping_mul(31).wrapping_add(i32::from(unit))
        }))
    })
}

fn draw_hover_text(ui: &mut Ui, cursor: (f32, f32), widget: Rect, text: &str) {
    let span = FlatSpan {
        events: None,
        text: text.to_owned(),
        color: WHITE,
        bold: false,
        marks: 0,
    };
    // Real tooltips (runs 50960239749, 50995912492) keep a 170 wide line and never one of 178.
    let lines = wrap_spans(ui, &[span], 170.0);
    let at = (cursor.0, widget.y + widget.h + 16.0);
    crate::v774_chat::draw_tooltip(ui, &lines, at);
}

/// The edit screen's column stays in the middle of a taller window; the title does not move
/// (frames 240 and 480 high, runs 50950549213 and 51051886082).
fn edit_shift(height: f32) -> f32 {
    ((height - 240.0) / 2.0).floor().max(0.0)
}

fn edit_field((width, height): (f32, f32)) -> Rect {
    let y = 42.0 + edit_shift(height);
    Rect::new((width / 2.0).floor() - 100.0, y, FULL_W, BUTTON_H)
}

fn tab_rect(width: f32, index: usize) -> Rect {
    // Three 124 wide tabs, centred (measured at 427 and 854 wide); narrower windows share
    // the width, which the real client's window cannot show here.
    let tab = (width / 3.0).floor().min(124.0);
    let left = ((width - 3.0 * tab) / 2.0).ceil();
    Rect::new(left + index as f32 * tab, 0.0, tab, 24.0)
}

/// How far a taller window moves the create screen's tab contents down: a sixth of the extra
/// height (frames 240 and 480 high, runs 50960239749 and 51050963934).
fn create_shift(height: f32) -> f32 {
    ((height - 240.0) / 6.0).floor().max(0.0)
}

fn name_field((width, height): (f32, f32)) -> Rect {
    let y = 48.0 + create_shift(height);
    Rect::new((width / 2.0).floor() - 104.0, y, 208.0, BUTTON_H)
}

fn seed_field((width, height): (f32, f32)) -> Rect {
    let y = 76.0 + create_shift(height);
    Rect::new((width / 2.0).floor() - 155.0, y, 308.0, BUTTON_H)
}

/// The tab sprites are 130 wide with a 2 px border: the middle stretches.
fn draw_sliced(ui: &mut Ui, src: [f32; 4], rect: Rect) {
    const BORDER: f32 = 2.0;
    let [u, v, w, h] = src;
    for (dx, dw, su, sw) in [
        (0.0, BORDER, 0.0, BORDER),
        (BORDER, rect.w - 2.0 * BORDER, BORDER, w - 2.0 * BORDER),
        (rect.w - BORDER, BORDER, w - BORDER, BORDER),
    ] {
        ui.sprite(
            rect.x + dx,
            rect.y,
            dw,
            rect.h,
            [u + su, v, sw, h],
            rgb(WHITE),
        );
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
        assert!(matches!(screen.page, Page::Create(_)));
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
        screen.press(centre_of(&screen, Button::Mode), SIZE);
        screen.press(tab_centre(1), SIZE);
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
    fn edit_renames_and_re_create_keeps_the_worlds_settings() {
        let dir = tempfile::tempdir().unwrap();
        let saves = SavesV774::new(Some(dir.path().join("saves-1.21.11")));
        let (folder, _) = saves
            .create("Old", 7, GameMode::Creative, WorldTypeV774::Flat, 1)
            .unwrap();
        let mut screen = screen(dir.path());
        assert!(!screen.enabled(Button::Edit) && !screen.enabled(Button::Recreate));
        screen.key(KeyCode::ArrowDown, None, SIZE.1);
        screen.press(centre_of(&screen, Button::Edit), SIZE);
        assert_eq!(screen.page, Page::Edit("Old".into()));
        screen.key(KeyCode::KeyA, Some(" two"), SIZE.1);
        screen.press(centre_of(&screen, Button::Save), SIZE);
        assert_eq!(screen.page, Page::List);
        let worlds = saves.list();
        assert_eq!(worlds[0].folder, folder);
        assert_eq!(worlds[0].meta.as_ref().unwrap().name, "Old two");

        screen.key(KeyCode::ArrowDown, None, SIZE.1);
        screen.press(centre_of(&screen, Button::Recreate), SIZE);
        let Page::Create(draft) = &screen.page else {
            panic!("expected the create screen, got {:?}", screen.page);
        };
        assert_eq!(
            (draft.name.as_str(), draft.seed.as_str(), draft.mode),
            ("Old two", "7", Mode::Creative)
        );
        assert_eq!(WORLD_TYPES[draft.world_type].2, Some(WorldTypeV774::Flat));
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

    fn tab_centre(index: usize) -> (f32, f32) {
        let rect = tab_rect(SIZE.0, index);
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    #[test]
    fn a_typed_seed_and_difficulty_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let mut screen = screen(dir.path());
        screen.press(centre_of(&screen, Button::Difficulty), SIZE);
        screen.press(tab_centre(1), SIZE);
        let field = seed_field(SIZE);
        screen.press((field.x + 5.0, field.y + 5.0), SIZE);
        screen.key(KeyCode::KeyG, Some("glacier"), SIZE.1);
        assert!(matches!(
            screen.key(KeyCode::Enter, None, SIZE.1),
            WorldAction::Play(_)
        ));
        let worlds = SavesV774::new(Some(dir.path().join("saves-1.21.11"))).list();
        let meta = worlds[0].meta.as_ref().unwrap();
        assert_eq!(meta.difficulty, 3);
        assert_eq!(meta.seed, seed_of("glacier"));
        assert_eq!(seed_of("hello"), 99_162_322);
        assert_eq!(seed_of("-42"), -42);
    }

    #[test]
    fn what_this_server_cannot_make_cannot_be_created() {
        let dir = tempfile::tempdir().unwrap();
        let mut screen = screen(dir.path());
        screen.press(centre_of(&screen, Button::Mode), SIZE);
        assert!(!screen.enabled(Button::Confirm) && !screen.enabled(Button::Difficulty));
        assert_eq!(screen.key(KeyCode::Enter, None, SIZE.1), WorldAction::None);
        screen.press(centre_of(&screen, Button::Mode), SIZE);
        screen.press(tab_centre(1), SIZE);
        screen.press(centre_of(&screen, Button::Type), SIZE);
        screen.press(centre_of(&screen, Button::Type), SIZE);
        assert!(!screen.enabled(Button::Confirm));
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
