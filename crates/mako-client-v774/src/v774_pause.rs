// Pause menu for the windowed 1.21.11 client: Esc opens it, with Back to Game,
// Options and Save and Quit. Options... opens the vanilla 1.21.11 options
// screens (`v774_options`); the caller applies an option as soon as it
// changes and saves options.txt when a page closes.
//
// Layout follows the vanilla game menu: 200 x 20 buttons in a centred column.

use mako_render::{Ui, Weight, rgb, rgba};
use winit::event::MouseButton;
use winit::keyboard::KeyCode;

use crate::game_options::GameOptions;
use crate::v774_options::{Lang, OptionsScreen, Outcome, Page as OptionsPage, draw_button};
use crate::widgets::Rect;
use mako_protocol::v774::hud::clientbound::StatisticEntry;
use mako_world_v774::ReportNames;
use rustc_hash::{FxHashMap, FxHashSet};

const TITLE_SIZE: f32 = 8.0;
/// A full row is 204 wide: two 98 wide buttons and an 8 wide gap (measured on the real frame).
const BUTTON_W: f32 = 204.0;
const BUTTON_H: f32 = 20.0;
const HALF_W: f32 = 98.0;
const COLUMN_GAP: f32 = 8.0;
const ROW_STEP: f32 = 24.0;
/// The title's top, measured on the real 1.21.11 Game Menu (oracle `screen_pause`).
const TITLE_Y: f32 = 40.0;
/// Black laid over the blurred world on every menu page. Measured on the real frames of the
/// Game Menu and the four option pages: the centre of the screen keeps 78 % of the blurred world
/// (fitted alpha 0.196 to 0.238, mean 0.22). The edges of those frames are darker by a vignette
/// of 0.09 to 0.28 times the squared distance from the centre that differs per frame (the
/// join-time vignette of the real HUD, still fading when the oracle opens the menu) and is not
/// drawn here.
const SHADE: f32 = 0.22;

const WHITE: u32 = 0xffffff;
const TEXT: u32 = 0xe0e0e0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    #[default]
    Closed,
    Main,
    Options,
    Statistics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Widget {
    Resume,
    Advancements,
    Statistics,
    Feedback,
    Bugs,
    Options,
    OpenToLan,
    ServerLinks,
    PlayerReporting,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseAction {
    None,
    Resume,
    Quit,
    /// The Advancements button.
    Advancements,
    /// The Statistics button: send the request for the numbers.
    Statistics,
    /// Give Feedback or Report Bugs: open this page in the browser.
    OpenUrl(&'static str),
    /// Attribution or Licenses on the Credits and Attribution page: the same prompt, but its end
    /// leads back to that page.
    OpenCreditsUrl(&'static str),
    /// The Server Links button (only shown when the server sent links).
    ServerLinks,
    /// An option changed; apply it now. `save` is set when a page closed.
    Options {
        save: bool,
    },
    /// Resource Packs... was pressed in Options.
    Packs,
    /// The Difficulty button in a world: ask the server for this difficulty.
    Difficulty(u8),
}

impl From<Outcome> for PauseAction {
    fn from(outcome: Outcome) -> Self {
        match outcome {
            Outcome::None => Self::None,
            Outcome::Changed => Self::Options { save: false },
            Outcome::Saved | Outcome::Exit => Self::Options { save: true },
            Outcome::Packs => Self::Packs,
            Outcome::Difficulty(level) => Self::Difficulty(level),
            Outcome::OpenUrl(url) => Self::OpenCreditsUrl(url),
        }
    }
}

#[derive(Debug, Default)]
pub struct Pause {
    page: Page,
    singleplayer: bool,
    /// The server sent links: the menu shows a Server Links button.
    has_links: bool,
    options: OptionsScreen,
    /// The statistics of the last Award Statistics: `None` while they are still on the way.
    stats: Option<Vec<(String, String)>>,
    stats_scroll: f32,
    /// The Statistics tab shown: 0 General, 1 Items, 2 Mobs.
    stats_tab: usize,
    /// Items with any statistic, in registry order; the Items tab is on when there are some.
    stat_items: Vec<ItemView>,
    /// Mobs killed or killed by, in registry order; the Mobs tab is on when there are some.
    stat_mobs: Vec<MobView>,
}

/// An item row of the Items tab as drawn.
#[derive(Debug)]
struct ItemView {
    /// `minecraft:stone`, to find its icon.
    full_name: String,
    /// Mined, broken, crafted, used, picked up, dropped: "-" for a mined count of a non-block.
    cells: [String; 6],
    slot: Option<u16>,
    resolved: bool,
}

/// A mob entry of the Mobs tab as drawn: the name and the two sentences.
#[derive(Debug)]
struct MobView {
    title: String,
    killed: String,
    killed_by: String,
}

/// One item's statistics from an Award Statistics packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemStat {
    /// The item or block name without `minecraft:`.
    pub name: String,
    /// The item is a block (its mined count shows a number, not "-").
    pub is_block: bool,
    /// Mined, broken, crafted, used, picked up, dropped.
    pub values: [i32; 6],
}

/// One entity type's statistics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MobStat {
    pub name: String,
    pub killed: i32,
    pub killed_by: i32,
}

/// Everything an Award Statistics packet fills the three tabs with.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StatsData {
    pub general: Vec<StatRow>,
    pub items: Vec<ItemStat>,
    pub mobs: Vec<MobStat>,
}

/// One line of the General statistics: the `minecraft:custom_stat` name and its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatRow {
    pub name: String,
    pub value: i32,
}

/// The registries an Award Statistics packet is named from.
pub struct StatNames<'a> {
    pub types: &'a ReportNames,
    pub custom: &'a ReportNames,
    pub blocks: &'a ReportNames,
    pub items: &'a ReportNames,
    pub entities: &'a ReportNames,
}

/// The three tabs of the Statistics screen from the entries of an Award Statistics packet: the
/// `minecraft:custom` entries for General, the item and block types for Items and the entity
/// types for Mobs. Anything the registries cannot name is left out. Item and mob rows come in the
/// order the entries first name them (the real client lists them in the order of an identity hash
/// set, which differs from run to run). The work per entry is constant.
pub fn stats_from_entries(entries: &[StatisticEntry], names: &StatNames) -> StatsData {
    const ITEM_IDS: usize = 4096;
    let strip = |name: &str| name.strip_prefix("minecraft:").unwrap_or(name).to_string();
    let mut general = Vec::new();
    let mut id = 0;
    while let Some(name) = names.custom.name(id) {
        general.push(StatRow {
            name: strip(name),
            value: 0,
        });
        id += 1;
    }
    let mut item_ids: FxHashMap<&str, i32> = FxHashMap::default();
    let mut block_names: FxHashSet<&str> = FxHashSet::default();
    for id in 0..ITEM_IDS as i32 {
        if let Some(name) = names.items.name(id) {
            item_ids.entry(name).or_insert(id);
        }
        if let Some(name) = names.blocks.name(id) {
            block_names.insert(name);
        }
    }
    let mut item_rows: Vec<ItemStat> = Vec::new();
    let mut item_at: FxHashMap<i32, usize> = FxHashMap::default();
    let mut mob_rows: Vec<MobStat> = Vec::new();
    let mut mob_at: FxHashMap<i32, usize> = FxHashMap::default();
    for entry in entries {
        let Some(kind) = names.types.name(entry.category_id) else {
            continue;
        };
        let column = match kind {
            "minecraft:custom" => {
                if let Some(row) = usize::try_from(entry.statistic_id)
                    .ok()
                    .and_then(|index| general.get_mut(index))
                {
                    row.value = entry.value;
                }
                continue;
            }
            "minecraft:mined" => 0,
            "minecraft:broken" => 1,
            "minecraft:crafted" => 2,
            "minecraft:used" => 3,
            "minecraft:picked_up" => 4,
            "minecraft:dropped" => 5,
            "minecraft:killed" | "minecraft:killed_by" => {
                if let Some(name) = names.entities.name(entry.statistic_id) {
                    let at = *mob_at.entry(entry.statistic_id).or_insert_with(|| {
                        mob_rows.push(MobStat {
                            name: strip(name),
                            killed: 0,
                            killed_by: 0,
                        });
                        mob_rows.len() - 1
                    });
                    let row = &mut mob_rows[at];
                    if kind == "minecraft:killed" {
                        row.killed = entry.value;
                    } else {
                        row.killed_by = entry.value;
                    }
                }
                continue;
            }
            _ => continue,
        };
        let name = if column == 0 {
            names.blocks.name(entry.statistic_id)
        } else {
            names.items.name(entry.statistic_id)
        };
        let Some(name) = name else {
            continue;
        };
        let Some(&item_id) = item_ids.get(name) else {
            continue;
        };
        let at = *item_at.entry(item_id).or_insert_with(|| {
            item_rows.push(ItemStat {
                name: strip(name),
                is_block: block_names.contains(name),
                values: [0; 6],
            });
            item_rows.len() - 1
        });
        item_rows[at].values[column] = entry.value;
    }
    StatsData {
        general,
        items: item_rows,
        mobs: mob_rows,
    }
}

/// Where Give Feedback and Report Bugs lead (the real client's links).
const FEEDBACK_URL: &str = "https://aka.ms/javafeedback?ref=game";
const BUGS_URL: &str = "https://aka.ms/snapshotbugs?ref=game";

impl Pause {
    pub fn new(singleplayer: bool) -> Self {
        let mut pause = Self {
            singleplayer,
            ..Self::default()
        };
        pause.options.set_singleplayer(singleplayer);
        pause
    }

    /// The server's difficulty (0 peaceful to 3 hard) for the Options page's button.
    pub fn set_difficulty(&mut self, difficulty: u8) {
        self.options.set_difficulty(difficulty);
    }

    pub fn set_singleplayer(&mut self, singleplayer: bool) {
        self.singleplayer = singleplayer;
        self.options.set_singleplayer(singleplayer);
    }

    /// The 1.21.11 translations the menus show.
    pub fn set_language(&mut self, lang: Lang) {
        self.options.set_language(lang);
    }

    /// The renderer should blur the world behind this screen (Menu Background Blurriness).
    pub fn wants_blur(&self) -> bool {
        self.is_open()
    }

    /// Whether the key binds page waits for the key to bind.
    pub fn capturing(&self) -> bool {
        self.options.capturing()
    }

    pub fn is_open(&self) -> bool {
        self.page != Page::Closed
    }

    /// The numbers of an Award Statistics packet for the Statistics screen.
    pub fn set_statistics(&mut self, data: &StatsData) {
        let mut lines: Vec<(String, String)> = data
            .general
            .iter()
            .map(|row| {
                let key = format!("stat.minecraft.{}", row.name);
                let fallback = row.name.replace('_', " ");
                let label = self.options.tr(&key, &fallback).to_string();
                (label, format_stat(&row.name, row.value))
            })
            .collect();
        lines.sort();
        self.stats = Some(lines);
        self.stats_scroll = 0.0;
        self.stat_items = data
            .items
            .iter()
            .map(|item| ItemView {
                full_name: format!("minecraft:{}", item.name),
                cells: std::array::from_fn(|column| {
                    if column == 0 && !item.is_block {
                        "-".to_string()
                    } else {
                        format_stat("", item.values[column])
                    }
                }),
                slot: None,
                resolved: false,
            })
            .collect();
        self.stat_mobs = data
            .mobs
            .iter()
            .map(|mob| {
                let key = format!("entity.minecraft.{}", mob.name);
                let fallback = mob.name.replace('_', " ");
                let title = self.options.tr(&key, &fallback).to_string();
                MobView {
                    killed: self.mob_line("killed", mob.killed, &title),
                    killed_by: self.mob_line("killed_by", mob.killed_by, &title),
                    title,
                }
            })
            .collect();
        if !self.stats_tab_enabled(self.stats_tab) {
            self.stats_tab = 0;
        }
    }

    /// "You killed 6 Pig" or the none variant: `stat_type.minecraft.killed` takes the count and the
    /// name, `killed_by` the name and the count.
    fn mob_line(&self, kind: &str, count: i32, title: &str) -> String {
        let (key, fallback) = match (kind, count > 0) {
            ("killed", true) => ("stat_type.minecraft.killed", "You killed %s %s"),
            ("killed", false) => (
                "stat_type.minecraft.killed.none",
                "You have never killed %s",
            ),
            (_, true) => ("stat_type.minecraft.killed_by", "%s killed you %s time(s)"),
            (_, false) => (
                "stat_type.minecraft.killed_by.none",
                "You have never been killed by %s",
            ),
        };
        let pattern = self.options.tr(key, fallback);
        let number = count.to_string();
        let mut out = String::new();
        let args: &[&str] = match (kind == "killed", count > 0) {
            (true, true) => &[&number, title],
            (false, true) => &[title, &number],
            (_, false) => &[title],
        };
        crate::v774_options::compose(&mut out, pattern, args);
        out
    }

    /// Items and Mobs are on only while the player has statistics of that kind (real client).
    fn stats_tab_enabled(&self, tab: usize) -> bool {
        match tab {
            1 => !self.stat_items.is_empty(),
            2 => !self.stat_mobs.is_empty(),
            _ => true,
        }
    }

    /// The Items tab's icons get their atlas slots (once a frame while the tab is shown).
    pub fn resolve_stat_icons(&mut self, resolve: &mut dyn FnMut(&str) -> Option<u16>) {
        if self.page != Page::Statistics || self.stats_tab != 1 {
            return;
        }
        for item in self.stat_items.iter_mut().filter(|item| !item.resolved) {
            item.slot = resolve(&item.full_name);
            item.resolved = true;
        }
    }

    pub fn set_links(&mut self, has_links: bool) {
        self.has_links = has_links;
    }

    pub fn open(&mut self) {
        self.page = Page::Main;
        self.options.release();
    }

    /// Back on the Credits and Attribution page (a link prompt from it ended).
    pub fn open_credits(&mut self, options: &GameOptions) {
        self.page = Page::Options;
        self.options.open(OptionsPage::Credits, options);
    }

    /// The screenshot harness: shows an options page (`options`, `chat_options`, `language`,
    /// `controls`, `keybinds`) straight from the pause menu; `pause` stays on the main page.
    #[cfg(feature = "dev")]
    pub fn open_page_for_shot(&mut self, name: &str, options: &GameOptions) {
        if let Some(scroll) = name.strip_prefix("credits_roll_") {
            // The credits roll rolled `scroll` GUI pixels (the real frames are taken at known ticks).
            self.page = Page::Options;
            self.options.open(OptionsPage::Roll, options);
            self.options
                .set_roll_scroll(scroll.parse::<f32>().unwrap_or(0.0));
            return;
        }
        let page = match name {
            "options" => OptionsPage::Options,
            "chat_options" => OptionsPage::Chat,
            "language" => OptionsPage::Language,
            "controls" => OptionsPage::Controls,
            "keybinds" => OptionsPage::KeyBinds,
            "credits" => OptionsPage::Credits,
            _ => return,
        };
        self.page = Page::Options;
        self.options.open(page, options);
    }

    /// The credits roll's logo pieces get their icon slots (once a frame while it is open).
    pub fn resolve_roll_icons(
        &mut self,
        resolve: &mut dyn FnMut(&str, &mako_assets::Image) -> Option<u16>,
    ) {
        if self.options.rolling() {
            self.options.resolve_roll_icons(resolve);
        }
    }

    pub fn close(&mut self) {
        self.page = Page::Closed;
        self.options.release();
    }

    /// A key press while the menu is open: Esc goes back one page (the main
    /// page resumes); on the Key Binds page a waiting bind takes the key.
    pub fn key(&mut self, code: KeyCode, options: &mut GameOptions) -> PauseAction {
        match self.page {
            Page::Closed => PauseAction::None,
            Page::Main if code == KeyCode::Escape => {
                self.close();
                PauseAction::Resume
            }
            Page::Main => PauseAction::None,
            Page::Statistics if code == KeyCode::Escape => {
                self.page = Page::Main;
                PauseAction::None
            }
            Page::Statistics => PauseAction::None,
            Page::Options => self.options_outcome(|screen| screen.key(code, options)),
        }
    }

    /// Esc on an open menu.
    pub fn escape(&mut self, options: &mut GameOptions) -> PauseAction {
        self.key(KeyCode::Escape, options)
    }

    fn options_outcome(&mut self, run: impl FnOnce(&mut OptionsScreen) -> Outcome) -> PauseAction {
        let outcome = run(&mut self.options);
        if outcome == Outcome::Exit {
            self.page = Page::Main;
        }
        outcome.into()
    }

    /// The buttons as the real 1.21.11 Game Menu lays them out: a full width Back to Game, then
    /// rows of two 98 wide buttons 8 apart, then a full width Save and Quit.
    fn widgets(&self, (w, h): (f32, f32)) -> Vec<(Widget, Rect)> {
        let centre = (w / 2.0).floor();
        let top = (h / 4.0).floor() + 8.0;
        let full = |row: f32| {
            Rect::new(
                centre - BUTTON_W / 2.0,
                top + row * ROW_STEP,
                BUTTON_W,
                BUTTON_H,
            )
        };
        let half = |row: f32, column: f32| {
            Rect::new(
                centre - BUTTON_W / 2.0 + column * (HALF_W + COLUMN_GAP),
                top + row * ROW_STEP,
                HALF_W,
                BUTTON_H,
            )
        };
        // Rows measured on the real frames (oracle pack server mode, scenarios `links_play` and
        // `links_none`): with server links the second row is Feedback... and Server Links...;
        // a server menu always ends with Options and Player Reporting.
        let mut out = vec![
            (Widget::Resume, full(0.0)),
            (Widget::Advancements, half(1.0, 0.0)),
            (Widget::Statistics, half(1.0, 1.0)),
            (Widget::Feedback, half(2.0, 0.0)),
            (
                if self.has_links {
                    Widget::ServerLinks
                } else {
                    Widget::Bugs
                },
                half(2.0, 1.0),
            ),
            (Widget::Options, half(3.0, 0.0)),
        ];
        if self.singleplayer {
            out.push((Widget::OpenToLan, half(3.0, 1.0)));
        } else {
            out.push((Widget::PlayerReporting, half(3.0, 1.0)));
        }
        out.push((Widget::Quit, full(4.0)));
        out
    }

    /// Mouse button press at `cursor` (GUI units) on a window of `size` (GUI units).
    pub fn press(
        &mut self,
        button: MouseButton,
        cursor: (f32, f32),
        size: (f32, f32),
        options: &mut GameOptions,
    ) -> PauseAction {
        match self.page {
            Page::Closed => PauseAction::None,
            Page::Options => {
                self.options_outcome(|screen| screen.press(button, cursor, size, options))
            }
            Page::Statistics => {
                if button == MouseButton::Left && done_button(size).contains(cursor) {
                    self.page = Page::Main;
                } else if button == MouseButton::Left
                    && self.stats.is_some()
                    && let Some(tab) = stats_tab_at(cursor, size)
                    && self.stats_tab_enabled(tab)
                {
                    self.stats_tab = tab;
                    self.stats_scroll = 0.0;
                }
                PauseAction::None
            }
            Page::Main => {
                if button != MouseButton::Left {
                    return PauseAction::None;
                }
                let Some((widget, _)) = self
                    .widgets(size)
                    .into_iter()
                    .find(|(_, rect)| rect.contains(cursor))
                else {
                    return PauseAction::None;
                };
                match widget {
                    Widget::Resume => {
                        self.close();
                        PauseAction::Resume
                    }
                    Widget::Options => {
                        self.page = Page::Options;
                        self.options.open(OptionsPage::Options, options);
                        PauseAction::None
                    }
                    Widget::Advancements => {
                        self.close();
                        PauseAction::Advancements
                    }
                    Widget::ServerLinks => {
                        self.close();
                        PauseAction::ServerLinks
                    }
                    Widget::Quit => PauseAction::Quit,
                    Widget::Statistics => {
                        self.page = Page::Statistics;
                        self.stats = None;
                        self.stats_tab = 0;
                        self.stat_items.clear();
                        self.stat_mobs.clear();
                        PauseAction::Statistics
                    }
                    Widget::Feedback => PauseAction::OpenUrl(FEEDBACK_URL),
                    Widget::Bugs => PauseAction::OpenUrl(BUGS_URL),
                    // Both are drawn greyed out: there is no LAN publishing or reporting yet.
                    Widget::OpenToLan | Widget::PlayerReporting => PauseAction::None,
                }
            }
        }
    }

    pub fn drag(
        &mut self,
        cursor: (f32, f32),
        size: (f32, f32),
        options: &mut GameOptions,
    ) -> PauseAction {
        if self.page != Page::Options {
            return PauseAction::None;
        }
        self.options.drag(cursor, size, options).into()
    }

    pub fn release(&mut self) {
        self.options.release();
    }

    pub fn scroll(&mut self, notches: i32, size: (f32, f32)) {
        match self.page {
            Page::Options => self.options.scroll(notches, size),
            Page::Statistics => {
                let (top, bottom) = stats_bounds(size.1);
                let content = match self.stats_tab {
                    1 => ITEM_FIRST_ROW - top + self.stat_items.len() as f32 * ITEM_ROW,
                    2 => 5.0 + self.stat_mobs.len() as f32 * MOB_ROW,
                    _ => self.stats.as_ref().map_or(0, Vec::len) as f32 * STAT_ROW,
                };
                let max = (content - (bottom - top)).max(0.0);
                self.stats_scroll = (self.stats_scroll - notches as f32 * STAT_ROW).clamp(0.0, max);
            }
            _ => {}
        }
    }

    /// The darkening laid over the blurred world, shared with the other menu screens.
    pub fn draw_shade(ui: &mut Ui) {
        // The HUD drawn so far goes under the blur, as under the pause menu.
        if !ui.has_blur_split() {
            ui.split_for_blur();
        }
        let (w, h) = ui.size();
        ui.rect(0.0, 0.0, w, h, rgba(0, SHADE), 0.0);
    }

    pub fn draw(&mut self, ui: &mut Ui, cursor: (f32, f32), options: &GameOptions) {
        if !self.is_open() {
            return;
        }
        let (w, h) = ui.size();
        // The HUD drawn so far goes under the blur, like the real client's.
        ui.split_for_blur();
        // The world behind is blurred by the renderer (`wants_blur`).
        ui.rect(0.0, 0.0, w, h, rgba(0, SHADE), 0.0);
        if self.page == Page::Options {
            self.options.draw(ui, cursor, options);
            return;
        }
        if self.page == Page::Statistics {
            self.draw_statistics(ui, cursor);
            return;
        }
        let title = self.options.tr("menu.game", "Game Menu");
        let title_w = ui.text_width(title, TITLE_SIZE, Weight::Regular);
        let title_x = (w / 2.0).floor() - (title_w / 2.0).floor();
        crate::v774_options::shadowed(ui, title_x, TITLE_Y, title, WHITE);
        for (widget, rect) in self.widgets((w, h)) {
            let hover = rect.contains(cursor);
            let label = match widget {
                Widget::Resume => self.options.tr("menu.returnToGame", "Back to Game"),
                Widget::Advancements => self.options.tr("gui.advancements", "Advancements"),
                Widget::Statistics => self.options.tr("gui.stats", "Statistics"),
                Widget::Feedback if self.has_links => {
                    self.options.tr("menu.feedback", "Feedback...")
                }
                Widget::Feedback => self.options.tr("menu.sendFeedback", "Give Feedback"),
                Widget::Bugs => self.options.tr("menu.reportBugs", "Report Bugs"),
                Widget::OpenToLan => self.options.tr("menu.shareToLan", "Open to LAN"),
                Widget::Options => self.options.tr("menu.options", "Options..."),
                Widget::ServerLinks => self.options.tr("menu.server_links", "Server Links..."),
                Widget::PlayerReporting => {
                    self.options.tr("menu.playerReporting", "Player Reporting")
                }
                Widget::Quit if self.singleplayer => self
                    .options
                    .tr("menu.returnToMenu", "Save and Quit to Title"),
                Widget::Quit => self.options.tr("menu.disconnect", "Disconnect"),
            };
            let works = !matches!(widget, Widget::OpenToLan | Widget::PlayerReporting);
            draw_button(ui, rect, label, works, works && hover, TEXT);
        }
    }
}

impl Pause {
    /// The Statistics screen as the real client draws it (oracle run 50525856597, frames `pause_stats-*`): a
    /// 22 high tab bar (General, Items, Mobs; General selected with a white underline under its
    /// label), every statistic of the General tab in a 14 high row, name at centre-137 and value
    /// right-aligned at centre+133, odd rows in 0xb8b8b8, a black scroll track at centre+148 and a
    /// darker footer holding Done.
    fn draw_statistics(&mut self, ui: &mut Ui, cursor: (f32, f32)) {
        let (w, h) = ui.size();
        let x = (w / 2.0).floor();
        let (top, bottom) = stats_bounds(h);
        let tabs = [
            self.options.tr("stat.generalButton", "General").to_string(),
            self.options.tr("stat.itemsButton", "Items").to_string(),
            self.options.tr("stat.mobsButton", "Mobs").to_string(),
        ];
        crate::v774_options::draw_list_shade(ui, top, h);
        let enabled = [0, 1, 2].map(|tab| self.stats_tab_enabled(tab));
        draw_stats_tabs(ui, x, &tabs, self.stats_tab, enabled);
        match &self.stats {
            None => {
                let text = self
                    .options
                    .tr("multiplayer.downloadingStats", "Downloading statistics...");
                let width = ui.text_width(text, TITLE_SIZE, Weight::Regular);
                crate::v774_options::shadowed(
                    ui,
                    (w / 2.0 - width / 2.0).floor(),
                    top + 16.0,
                    text,
                    WHITE,
                );
            }
            Some(_) if self.stats_tab == 1 => self.draw_stat_items(ui, (w, h)),
            Some(_) if self.stats_tab == 2 => self.draw_stat_mobs(ui, (w, h)),
            Some(rows) => {
                ui.set_clip(Some((0.0, top, w, bottom - top)));
                for (index, (label, value)) in rows.iter().enumerate() {
                    let y = top + 5.0 + index as f32 * STAT_ROW - self.stats_scroll;
                    if y + STAT_ROW < top || y > bottom {
                        continue;
                    }
                    let color = if index % 2 == 0 { WHITE } else { 0xb8b8b8 };
                    crate::v774_options::shadowed(ui, x - 136.0, y, label, color);
                    let width = ui.text_width(value, TITLE_SIZE, Weight::Regular);
                    crate::v774_options::shadowed(ui, x + 134.0 - width, y, value, color);
                }
                ui.set_clip(None);
                let content = rows.len() as f32 * STAT_ROW;
                let track = bottom - top;
                ui.rect(x + 148.0, top, 6.0, track, rgba(0x000000, 1.0), 0.0);
                if content > track {
                    let thumb = (track * track / content).clamp(32.0, track);
                    let max = content - track;
                    let at = top + (track - thumb) * (self.stats_scroll / max).clamp(0.0, 1.0);
                    ui.rect(x + 148.0, at, 6.0, thumb, rgba(0x808080, 1.0), 0.0);
                    ui.rect(x + 148.0, at, 5.0, thumb - 1.0, rgba(0xc0c0c0, 1.0), 0.0);
                }
            }
        }
        ui.rect(0.0, bottom, w, 1.0, rgba(0x000000, 191.0 / 255.0), 0.0);
        ui.rect(0.0, bottom + 1.0, w, 1.0, rgba(0xffffff, 51.0 / 255.0), 0.0);
        let done = done_button((w, h));
        let label = self.options.tr("gui.done", "Done");
        draw_button(ui, done, label, true, done.contains(cursor), TEXT);
        // Items and Mobs are disabled while the player has no such statistics (oracle run
        // 50570953493, scenario `83_stats_a`: hovering Items shows this tooltip and a click does
        // nothing). Ours never lists item or mob rows, so the tabs are always in that state.
        if self.stats.is_some() && (2.0..23.0).contains(&cursor.1) {
            let over_items = (x - 61.0..x + 63.0).contains(&cursor.0) && !self.stats_tab_enabled(1);
            let over_mobs = (x + 63.0..x + 187.0).contains(&cursor.0) && !self.stats_tab_enabled(2);
            if over_items || over_mobs {
                let span = crate::v774_chat::FlatSpan {
                    text: "No statistics found.".to_owned(),
                    color: WHITE,
                    bold: false,
                    marks: 0,
                    events: None,
                };
                // The real tooltip sits under the tab bar, not beside the cursor (frame `83_stats_a`).
                crate::v774_chat::draw_tooltip(ui, &[vec![span]], (cursor.0, 40.0));
            }
        }
    }
}

/// The list area of the Statistics screen: under the tab bar, above the footer.
fn stats_bounds(height: f32) -> (f32, f32) {
    (24.0, height - 33.0)
}

/// Which tab of the bar is under the cursor (122 wide, 29 left of centre, 2 apart).
fn stats_tab_at(cursor: (f32, f32), (w, _): (f32, f32)) -> Option<usize> {
    let x = (w / 2.0).floor();
    if !(0.0..23.0).contains(&cursor.1) {
        return None;
    }
    [x - 185.0, x - 61.0, x + 63.0]
        .iter()
        .position(|left| (*left..*left + TAB_W).contains(&cursor.0))
}

/// The tab bar as the real client draws it (oracle run 50609183577, GUI scale 2): three tabs 124
/// wide from centre-185, each a dark line with a light line inside. The chosen one reaches the top
/// and is open to the list; the others start at y 4. A tab without statistics has a grey name.
fn draw_stats_tabs(ui: &mut Ui, x: f32, labels: &[String; 3], chosen: usize, enabled: [bool; 3]) {
    let w = ui.size().0;
    let dark = rgba(0x000000, 191.0 / 255.0);
    let light = rgba(0xffffff, 51.0 / 255.0);
    let left_of = |index: usize| x - 185.0 + index as f32 * TAB_W;
    let open = left_of(chosen);
    for (from, to) in [(0.0, open + 2.0), (open + TAB_W - 2.0, w)] {
        ui.rect(from, 22.0, to - from, 1.0, light, 0.0);
    }
    for (from, to) in [(0.0, open + 1.0), (open + TAB_W - 1.0, w)] {
        ui.rect(from, 23.0, to - from, 1.0, dark, 0.0);
    }
    for (index, label) in labels.iter().enumerate() {
        let left = left_of(index);
        let selected = index == chosen;
        let top = if selected { 0.0 } else { 4.0 };
        let bottom = if selected { 23.0 } else { 22.0 };
        if !selected {
            ui.rect(
                left + 2.0,
                6.0,
                TAB_W - 4.0,
                16.0,
                rgba(0x000000, 0.85),
                0.0,
            );
        }
        ui.rect(left, top, TAB_W, 1.0, dark, 0.0);
        ui.rect(left + 1.0, top + 1.0, TAB_W - 2.0, 1.0, light, 0.0);
        for (side, inner) in [(left, left + 1.0), (left + TAB_W - 1.0, left + TAB_W - 2.0)] {
            ui.rect(side, top + 1.0, 1.0, bottom - top - 1.0, dark, 0.0);
            ui.rect(inner, top + 2.0, 1.0, 22.0 - top - 2.0, light, 0.0);
        }
        let color = if selected || enabled[index] {
            WHITE
        } else {
            0xa0a0a0
        };
        let text_width = ui.text_width(label, TITLE_SIZE, Weight::Regular);
        let at = (left + (TAB_W - text_width) / 2.0).ceil();
        let y = if selected { 8.0 } else { 10.0 };
        crate::v774_options::shadowed(ui, at, y, label, color);
        if selected {
            ui.rect(at, 22.0, text_width, 1.0, rgba(0xffffff, 1.0), 0.0);
        }
    }
}

const TAB_W: f32 = 124.0;
const STAT_ROW: f32 = 14.0;
/// The Items tab (real frame `91_stats_items_content`, oracle run 50609183577, GUI scale 2): column
/// headers 18 square at y 29, 40 apart from centre-81; rows 22 apart from y 50, the item in an
/// 18 square frame at centre-138 and the numbers right-aligned at the header's right edge.
const ITEM_HEADER_Y: f32 = 29.0;
const ITEM_FIRST_ROW: f32 = 50.0;
const ITEM_ROW: f32 = 22.0;
const ITEM_COLUMN: f32 = 40.0;
/// The Mobs tab: a name at centre-137, y 29, then two sentences 11 right, 9 apart, 36 per mob.
const MOB_ROW: f32 = 36.0;

impl Pause {
    fn draw_stat_items(&self, ui: &mut Ui, (w, h): (f32, f32)) {
        let x = (w / 2.0).floor();
        let (top, bottom) = stats_bounds(h);
        let sprites = crate::v774_options::stat_sprites();
        for column in 0..6 {
            let left = x - 81.0 + column as f32 * ITEM_COLUMN;
            if let Some(sprites) = sprites {
                for sprite in [sprites[0], sprites[1 + column]] {
                    ui.sprite(left, ITEM_HEADER_Y, 18.0, 18.0, sprite, rgb(WHITE));
                }
            }
        }
        ui.set_clip(Some((0.0, top + 24.0, w, bottom - top - 24.0)));
        for (index, item) in self.stat_items.iter().enumerate() {
            let y = ITEM_FIRST_ROW + index as f32 * ITEM_ROW - self.stats_scroll;
            if y + 18.0 < top || y > bottom {
                continue;
            }
            if let Some(sprites) = sprites {
                ui.sprite(x - 138.0, y, 18.0, 18.0, sprites[7], rgb(WHITE));
            }
            if let Some(slot) = item.slot {
                ui.icon(x - 137.0, y + 1.0, 16.0, 16.0, slot, rgb(WHITE));
            }
            for (column, cell) in item.cells.iter().enumerate() {
                let right = x - 81.0 + column as f32 * ITEM_COLUMN + 18.0;
                let width = ui.text_width(cell, TITLE_SIZE, Weight::Regular);
                let color = WHITE;
                crate::v774_options::shadowed(ui, right - width, y + 5.0, cell, color);
            }
        }
        ui.set_clip(None);
    }

    fn draw_stat_mobs(&self, ui: &mut Ui, (w, h): (f32, f32)) {
        let x = (w / 2.0).floor();
        let (top, bottom) = stats_bounds(h);
        ui.set_clip(Some((0.0, top, w, bottom - top)));
        for (index, mob) in self.stat_mobs.iter().enumerate() {
            let y = top + 5.0 + index as f32 * MOB_ROW - self.stats_scroll;
            if y + MOB_ROW < top || y > bottom {
                continue;
            }
            crate::v774_options::shadowed(ui, x - 136.0, y, &mob.title, WHITE);
            crate::v774_options::shadowed(ui, x - 126.0, y + 9.0, &mob.killed, 0xa0a0a0);
            crate::v774_options::shadowed(ui, x - 126.0, y + 18.0, &mob.killed_by, 0xa0a0a0);
        }
        ui.set_clip(None);
    }
}

/// The Done button below a list page.
fn done_button((w, h): (f32, f32)) -> Rect {
    let x = (w / 2.0).floor();
    Rect::new(x - 100.0, h - 26.0, 200.0, BUTTON_H)
}

/// A statistic's value as the General list shows it: distances in cm, m or km, times in ticks,
/// seconds, minutes, hours or days, everything else a plain number with thousands separators.
fn format_stat(name: &str, value: i32) -> String {
    let value = f64::from(value);
    if name.starts_with("damage_") {
        return format!("{:.2}", value / 10.0);
    }
    if name.ends_with("_one_cm") {
        return if value < 100.0 {
            format!("{value} cm")
        } else if value < 100_000.0 {
            format!("{:.2} m", value / 100.0)
        } else {
            format!("{:.2} km", value / 100_000.0)
        };
    }
    if matches!(
        name,
        "play_time" | "total_world_time" | "time_since_death" | "time_since_rest" | "sneak_time"
    ) {
        let seconds = value / 20.0;
        return if seconds >= 86_400.0 {
            format!("{:.2} d", seconds / 86_400.0)
        } else if seconds >= 3_600.0 {
            format!("{:.2} h", seconds / 3_600.0)
        } else if seconds >= 60.0 {
            format!("{:.2} m", seconds / 60.0)
        } else {
            format!("{seconds:.2} s")
        };
    }
    let digits = (value as i64).to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, c) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) && c != '-' && !out.ends_with('-')
        {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn statistics_rows_follow_the_packet_order() {
        use super::{ItemStat, MobStat, StatNames, stats_from_entries};
        use mako_protocol::v774::hud::clientbound::StatisticEntry as E;
        use mako_world_v774::ReportNames;
        let types = ReportNames::from_names([
            "minecraft:mined",
            "minecraft:broken",
            "minecraft:crafted",
            "minecraft:used",
            "minecraft:picked_up",
            "minecraft:dropped",
            "minecraft:killed",
            "minecraft:killed_by",
            "minecraft:custom",
            "minecraft:other",
        ]);
        let custom = ReportNames::from_names(["minecraft:jump", "minecraft:walk_one_cm"]);
        let blocks = ReportNames::from_names(["minecraft:air", "minecraft:stone"]);
        let items =
            ReportNames::from_names(["minecraft:air", "minecraft:stone", "minecraft:stick"]);
        let entities = ReportNames::from_names(["minecraft:zombie", "minecraft:cow"]);
        let names = StatNames {
            types: &types,
            custom: &custom,
            blocks: &blocks,
            items: &items,
            entities: &entities,
        };
        let e = |category_id, statistic_id, value| E {
            category_id,
            statistic_id,
            value,
        };
        let data = stats_from_entries(
            &[
                e(3, 2, 5),
                e(0, 1, 7),
                e(2, 1, 9),
                e(7, 1, 2),
                e(6, 0, 3),
                e(6, 1, 4),
                e(8, 1, 11),
                e(8, 9, 1),
                e(8, -1, 1),
                e(0, 5, 1),
                e(3, 7, 1),
                e(9, 0, 1),
                e(99, 0, 1),
                e(6, 5, 1),
                e(7, 1, 6),
            ],
            &names,
        );
        assert_eq!(data.general[0].value, 0);
        assert_eq!(data.general[1].name, "walk_one_cm");
        assert_eq!(data.general[1].value, 11);
        assert_eq!(
            data.items,
            vec![
                ItemStat {
                    name: "stick".into(),
                    is_block: false,
                    values: [0, 0, 0, 5, 0, 0],
                },
                ItemStat {
                    name: "stone".into(),
                    is_block: true,
                    values: [7, 0, 9, 0, 0, 0],
                },
            ]
        );
        assert_eq!(
            data.mobs,
            vec![
                MobStat {
                    name: "cow".into(),
                    killed: 4,
                    killed_by: 6,
                },
                MobStat {
                    name: "zombie".into(),
                    killed: 3,
                    killed_by: 0,
                },
            ]
        );
    }

    #[test]
    fn a_large_repeated_statistics_list_stays_cheap() {
        use super::{StatNames, stats_from_entries};
        use mako_protocol::v774::hud::clientbound::StatisticEntry as E;
        use mako_world_v774::ReportNames;
        let names_list: Vec<String> = (0..4096).map(|i| format!("minecraft:item_{i}")).collect();
        let items = ReportNames::from_names(names_list.iter().map(String::as_str));
        let blocks = ReportNames::from_names(names_list.iter().take(100).map(String::as_str));
        let types = ReportNames::from_names(["minecraft:mined", "minecraft:used"]);
        let empty = ReportNames::default();
        let names = StatNames {
            types: &types,
            custom: &empty,
            blocks: &blocks,
            items: &items,
            entities: &empty,
        };
        let entries: Vec<E> = (0..2_000_000)
            .map(|i| E {
                category_id: i % 2,
                statistic_id: (i / 2 * 7) % 4096,
                value: i,
            })
            .collect();
        let data = stats_from_entries(&entries, &names);
        assert_eq!(data.items.len(), 4096);
        assert_eq!(data.items[0].name, "item_0");
        assert!(data.items[0].is_block);
        assert!(!data.items[200].is_block);
        let last = entries
            .iter()
            .rev()
            .find(|e| e.category_id == 1 && e.statistic_id == 0);
        assert_eq!(data.items[0].values[3], last.map_or(0, |e| e.value));
    }

    #[test]
    fn statistics_values_are_formatted_like_the_list() {
        use super::format_stat;
        assert_eq!(format_stat("walk_one_cm", 80), "80 cm");
        assert_eq!(format_stat("walk_one_cm", 1234), "12.34 m");
        assert_eq!(format_stat("walk_one_cm", 250_000), "2.50 km");
        assert_eq!(format_stat("play_time", 20 * 90), "1.50 m");
        assert_eq!(format_stat("jump", 1234567), "1,234,567");
        assert_eq!(format_stat("jump", -1234), "-1,234");
        assert_eq!(format_stat("jump", 12), "12");
    }

    use super::*;

    const SIZE: (f32, f32) = (427.0, 240.0);

    fn centre(pause: &Pause, widget: Widget) -> (f32, f32) {
        let (_, rect) = pause
            .widgets(SIZE)
            .into_iter()
            .find(|(w, _)| *w == widget)
            .unwrap();
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    /// (widget, x, y, w) of the real 1.21.11 Game Menu on a server, 427 x 240 GUI (oracle pack
    /// server mode: `links_none` has no server links, `links_play` has some).
    #[test]
    fn server_menu_rows_are_the_real_ones() {
        let mut pause = Pause::new(false);
        let rows = |pause: &Pause| -> Vec<(Widget, f32, f32, f32)> {
            pause
                .widgets(SIZE)
                .into_iter()
                .map(|(widget, r)| (widget, r.x, r.y, r.w))
                .collect()
        };
        assert_eq!(
            rows(&pause),
            [
                (Widget::Resume, 111.0, 68.0, 204.0),
                (Widget::Advancements, 111.0, 92.0, 98.0),
                (Widget::Statistics, 217.0, 92.0, 98.0),
                (Widget::Feedback, 111.0, 116.0, 98.0),
                (Widget::Bugs, 217.0, 116.0, 98.0),
                (Widget::Options, 111.0, 140.0, 98.0),
                (Widget::PlayerReporting, 217.0, 140.0, 98.0),
                (Widget::Quit, 111.0, 164.0, 204.0),
            ]
        );
        pause.set_links(true);
        let linked = rows(&pause);
        assert_eq!(linked[4], (Widget::ServerLinks, 217.0, 116.0, 98.0));
        assert_eq!(linked.len(), 8);
    }

    #[test]
    fn escape_opens_nothing_when_closed_and_resumes_from_the_main_page() {
        let mut options = GameOptions::default();
        let mut pause = Pause::default();
        assert_eq!(pause.escape(&mut options), PauseAction::None);
        pause.open();
        assert!(pause.is_open());
        assert_eq!(pause.escape(&mut options), PauseAction::Resume);
        assert!(!pause.is_open());
    }

    #[test]
    fn buttons_resume_open_options_and_quit() {
        let mut options = GameOptions::default();
        let mut pause = Pause::default();
        pause.open();
        let left = MouseButton::Left;
        let at = centre(&pause, Widget::Options);
        assert_eq!(pause.press(left, at, SIZE, &mut options), PauseAction::None);
        assert_eq!(pause.page, Page::Options);
        assert_eq!(
            pause.escape(&mut options),
            PauseAction::Options { save: true }
        );
        assert_eq!(pause.page, Page::Main);
        let at = centre(&pause, Widget::Quit);
        assert_eq!(pause.press(left, at, SIZE, &mut options), PauseAction::Quit);
        let at = centre(&pause, Widget::Resume);
        assert_eq!(
            pause.press(left, at, SIZE, &mut options),
            PauseAction::Resume
        );
        assert!(!pause.is_open());
    }

    #[test]
    fn drawing_the_menu_and_the_options_page_works() {
        let options = GameOptions::default();
        let mut pause = Pause::new(true);
        pause.open();
        let mut ui = Ui::new();
        ui.begin(1280, 720, 3.0);
        pause.draw(&mut ui, (0.0, 0.0), &options);
        pause.page = Page::Options;
        pause.draw(&mut ui, (0.0, 0.0), &options);
    }
}
