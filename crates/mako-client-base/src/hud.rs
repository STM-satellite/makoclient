use std::sync::Arc;
use std::time::{Duration, Instant};

use mako_assets::{GUI_ICONS, GUI_WIDGETS};
use mako_inventory::text_edit::Clipboard;
use mako_render::{Ui, rgb, rgba};
use mako_world::Inventory;
use mako_world::inventory::{HOTBAR_START, POP_TICKS};
use winit::keyboard::KeyCode;

use crate::achievements::Map;
use crate::book::{Book, BookAction};
use crate::border_view;
use crate::chat::{Click, Span, Styled, Translations};
use crate::chat_view::{ChatSettings, ChatView};
use crate::crosshair::{Crosshair, CrosshairContext};
use crate::debug_screen::{self, DebugInfo};
use crate::font::{BitmapFont, LINE};
use crate::held_name::{self, HeldName};
use crate::items::ItemIcons;
use crate::profile_chip::{self, Profile};
use crate::server_ui::ServerUi;
use crate::sign_editor::SignEdit;
use crate::statistics::{self, Stats};
use crate::vitals::{Tick as VitalsTick, Vitals};
use crate::widgets::{self, BUTTON_H, Field, Rect};
use mako_protocol::play::ClientPacket;

const WHITE: u32 = 0xffffff;
const XP_GREEN: u32 = 0x80ff20;

pub const MAX_CHAT_CHARS: usize = 100;

const BUTTON_W: f32 = 200.0;
const LINK_BUTTON_W: f32 = 98.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    Playing,
    Paused,
    Achievements,
    Statistics,
    Chat(Field),
    ConfirmLink(String),
    Dead { buttons_at: Instant },
    ConfirmDeathQuit,
    ConfirmAccountSwitch,
    Sign(SignEdit),
    Book(Book),
}

impl Screen {
    pub fn chat(text: &str) -> Self {
        Self::Chat(Field::new(text, MAX_CHAT_CHARS))
    }

    pub fn chat_at(before: &str, after: &str) -> Self {
        let room = MAX_CHAT_CHARS.saturating_sub(after.encode_utf16().count());
        let mut used = 0;
        let before: String = before
            .chars()
            .take_while(|c| {
                used += c.len_utf16();
                used <= room
            })
            .collect();
        let mut line = Field::new(&format!("{before}{after}"), MAX_CHAT_CHARS);
        line.place_cursor(before.chars().count());
        Self::Chat(line)
    }

    pub fn dead(now: Instant) -> Self {
        Self::Dead {
            buttons_at: now + DEATH_BUTTON_DELAY,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    Resume,
    Options,
    Achievements,
    Statistics,
    Pause,
    StatTab(statistics::Tab),
    StatSort(usize),
    Quit,
    OpenLink,
    CancelLink,
    Respawn,
    ConfirmDeathQuit,
    QuitToTitle,
    ConfirmAccountSwitch,
    SwitchAccount,
    SignDone,
    Book(BookAction),
}

const PROFILE_TOP: f32 = 6.0;
const DEATH_BUTTON_DELAY: Duration = Duration::from_secs(1);
const DEATH_TOP: u32 = 0x60500000;
const DEATH_BOTTOM: u32 = 0xa0803030;
const SCORE_YELLOW: u32 = 0xffff55;
const YES_NO_W: f32 = 150.0;

struct Button {
    label: &'static str,
    action: Option<MenuAction>,
    x: f32,
    y: f32,
    width: f32,
}

const BUTTONS: [Button; 6] = [
    Button {
        label: "Back to Game",
        action: Some(MenuAction::Resume),
        x: -100.0,
        y: 8.0,
        width: 200.0,
    },
    Button {
        label: "Options...",
        action: Some(MenuAction::Options),
        x: -100.0,
        y: 80.0,
        width: 98.0,
    },
    Button {
        label: "Open to LAN",
        action: None,
        x: 2.0,
        y: 80.0,
        width: 98.0,
    },
    Button {
        label: "Disconnect",
        action: Some(MenuAction::Quit),
        x: -100.0,
        y: 104.0,
        width: 200.0,
    },
    Button {
        label: "Achievements",
        action: Some(MenuAction::Achievements),
        x: -100.0,
        y: 32.0,
        width: 98.0,
    },
    Button {
        label: "Statistics",
        action: Some(MenuAction::Statistics),
        x: 2.0,
        y: 32.0,
        width: 98.0,
    },
];

struct DeathButton {
    key: &'static str,
    fallback: &'static str,
    action: MenuAction,
    row: f32,
}

const DEATH_BUTTONS: [DeathButton; 2] = [
    DeathButton {
        key: "deathScreen.respawn",
        fallback: "Respawn",
        action: MenuAction::Respawn,
        row: 72.0,
    },
    DeathButton {
        key: "deathScreen.titleScreen",
        fallback: "Title screen",
        action: MenuAction::ConfirmDeathQuit,
        row: 96.0,
    },
];

const HARDCORE_DEATH_BUTTONS: [DeathButton; 1] = [DeathButton {
    key: "deathScreen.leaveServer",
    fallback: "Leave server",
    action: MenuAction::QuitToTitle,
    row: 96.0,
}];

const DEATH_QUIT_BUTTONS: [DeathButton; 2] = [
    DeathButton {
        key: "deathScreen.titleScreen",
        fallback: "Title screen",
        action: MenuAction::QuitToTitle,
        row: 0.0,
    },
    DeathButton {
        key: "deathScreen.respawn",
        fallback: "Respawn",
        action: MenuAction::Respawn,
        row: 0.0,
    },
];

#[derive(Debug, Clone, Default)]
pub struct HudInfo {
    pub fps: u32,
    pub fps_shown: u32,
    pub position: Option<(f64, f64, f64)>,
    pub reduced_debug: bool,
    pub yaw: f32,
    pub pitch: f32,
    pub chunks: usize,
    pub entities: usize,
    pub health: Option<f32>,
    pub max_health: Option<f32>,
    pub food: Option<i32>,
    pub mount: Option<(f32, f32)>,
    pub experience: Option<(f32, i32)>,
    pub horse_jump: Option<f32>,
    pub survival: bool,
    pub server: Option<String>,
    pub flying: bool,
    pub score: i32,
    pub saturation: f32,
    pub absorption: f32,
    pub armor: u8,
    pub air: Option<i16>,
    pub poison: bool,
    pub wither: bool,
    pub regeneration: bool,
    pub hunger: bool,
    pub debug: DebugInfo,
}

pub struct Hud {
    pub screen: Screen,
    pub debug: bool,
    /// Frame-time graph under the debug screen (Alt+F3).
    pub lagometer: bool,
    pub frames: crate::frame_graph::FrameGraph,
    pub hidden: bool,
    pub covered: bool,
    pub crosshair_context: CrosshairContext,
    /// The theme's in-game colours (crosshair, hotbar), set when a theme loads; empty draws vanilla.
    pub hud_theme: mako_mods::HudColors,
    pub editing_layout: bool,
    pub hardcore: bool,
    pub border_warning: f32,
    pub low_health: f32,
    pub local: bool,
    pub account_switch: bool,
    pub profile: Profile,
    pub stats: Stats,
    pub achievements: Map,
    pub server_ui: ServerUi,
    font: BitmapFont,
    chat: ChatView,
    lang: Arc<Translations>,
    cursor: (f32, f32),
    pub items: Arc<ItemIcons>,
    pub tick_alpha: f32,
    held_name: HeldName,
    held_title: Vec<Span>,
    held_seen: Option<(usize, u64)>,
    vitals: Vitals,
}

pub fn icon(u: f32, v: f32, w: f32, h: f32) -> [f32; 4] {
    [GUI_ICONS.x as f32 + u, GUI_ICONS.y as f32 + v, w, h]
}

fn widget(u: f32, v: f32, w: f32, h: f32) -> [f32; 4] {
    [GUI_WIDGETS.x as f32 + u, GUI_WIDGETS.y as f32 + v, w, h]
}

const DEFAULT_MAX_HEALTH: f32 = 20.0;
const HEARTS_PER_ROW: u32 = 10;
const MAX_HEARTS: u32 = 40;
const MOUNT_MAX_HEARTS: u32 = 30;

fn horse_jump_fill(power: f32) -> i32 {
    (power * 183.0) as i32
}

fn health_points(health: f32) -> i32 {
    health.max(0.0).ceil() as i32
}

fn mount_hearts_count(max_health: f32) -> u32 {
    ((max_health.max(0.0) / 2.0).ceil() as u32).min(MOUNT_MAX_HEARTS)
}

fn absorption_points(absorption: f32) -> i32 {
    absorption.max(0.0).ceil().min(60.0) as i32
}

fn heart_layout(info: &HudInfo) -> (u32, u32) {
    let max_health = info.max_health.unwrap_or(DEFAULT_MAX_HEALTH).max(0.0);
    let absorption = absorption_points(info.absorption);
    let hearts = (((max_health + absorption as f32) / 2.0).ceil() as u32).min(MAX_HEARTS);
    let health_hearts = hearts - (absorption as u32).div_ceil(2).min(hearts);
    (hearts, health_hearts)
}

const AUTO_SCALE_LIMIT: u32 = 4;

pub fn gui_scale(width: u32, height: u32) -> f32 {
    scale_for(width, height, 0)
}

pub fn scale_for(width: u32, height: u32, setting: u8) -> f32 {
    let limit = match setting {
        0 => AUTO_SCALE_LIMIT,
        n => u32::from(n),
    };
    let mut scale = 1;
    while scale < limit && width / (scale + 1) >= 320 && height / (scale + 1) >= 240 {
        scale += 1;
    }
    scale as f32
}

impl Hud {
    pub fn new(font: BitmapFont) -> Self {
        Self {
            screen: Screen::Playing,
            debug: false,
            lagometer: false,
            frames: crate::frame_graph::FrameGraph::default(),
            hidden: false,
            covered: false,
            crosshair_context: CrosshairContext::default(),
            hud_theme: mako_mods::HudColors::default(),
            editing_layout: false,
            hardcore: false,
            border_warning: 0.0,
            low_health: 0.0,
            local: false,
            account_switch: false,
            profile: Profile::default(),
            stats: Stats::default(),
            achievements: Map::default(),
            server_ui: ServerUi::default(),
            font,
            chat: ChatView::default(),
            lang: Arc::new(Translations::default()),
            cursor: (-1.0, -1.0),
            items: Arc::default(),
            tick_alpha: 0.0,
            held_name: HeldName::default(),
            held_title: Vec::new(),
            held_seen: None,
            vitals: Vitals::default(),
        }
    }

    pub fn advance(&mut self, dt: f32, info: &HudInfo) {
        self.held_name.advance(dt);
        if info.survival {
            self.vitals.advance(
                dt,
                VitalsTick {
                    health: info.health.map(health_points),
                    food: info.food,
                    saturation: info.saturation,
                },
            );
        }
    }

    pub fn track_held(&mut self, inventory: &Inventory) {
        let seen = inventory.held_identity();
        if seen == self.held_seen {
            return;
        }
        self.held_seen = seen;
        let held = inventory
            .held()
            .map(|stack| (stack.item, crate::tooltip::held_name(stack, &self.lang)));
        match held {
            Some((item, spans)) if !spans.is_empty() => {
                let text = crate::chat::plain(&spans);
                self.held_title = spans;
                self.held_name.change(Some((item, text)));
            }
            _ => {
                self.held_title.clear();
                self.held_name.change(None);
            }
        }
    }

    pub fn set_font(&mut self, font: BitmapFont) {
        self.font = font;
    }

    pub fn set_lang(&mut self, lang: Arc<Translations>) {
        self.lang = lang;
    }

    pub fn scroll_chat(&mut self, notches: i32, shift: bool) {
        self.chat.wheel(notches, shift);
    }

    pub fn page_chat(&mut self, up: bool) {
        self.chat.page(up);
    }

    pub fn reset_chat_scroll(&mut self) {
        self.chat.reset_scroll();
    }

    pub fn set_chat_settings(&mut self, settings: ChatSettings) {
        self.chat.set_settings(&self.font, settings);
    }

    pub fn chat_links_prompt(&self) -> bool {
        self.chat.links_prompt()
    }

    pub fn chat_message_texts(&self) -> Vec<String> {
        self.chat.message_texts()
    }

    pub fn can_send_chat(&self, text: &str) -> bool {
        self.chat.can_send(text)
    }

    pub fn chat_click(&self, height: f32) -> Option<Arc<Click>> {
        self.chat.click_at(&self.font, self.cursor, height)
    }

    pub fn set_cursor(&mut self, x: f32, y: f32) {
        self.cursor = (x, y);
        if self.screen == Screen::Achievements {
            self.achievements.moved(self.cursor);
        }
    }

    pub fn push_chat(&mut self, spans: Vec<Span>, position: i8, now: Instant) {
        let pieces: Vec<Styled> = spans
            .into_iter()
            .map(|span| Styled {
                span,
                click: None,
                hover: None,
            })
            .collect();
        self.push_chat_styled(&pieces, position, now);
    }

    pub fn replace_screenshot_line(&mut self, path: &std::path::Path, spans: Vec<Span>) {
        let pieces: Vec<Styled> = spans
            .into_iter()
            .map(|span| Styled {
                span,
                click: None,
                hover: None,
            })
            .collect();
        self.chat.replace_where(
            &self.font,
            |click| matches!(click, Click::Screenshot(_, target) if target == path),
            &pieces,
        );
    }

    pub fn push_chat_styled(&mut self, pieces: &[Styled], position: i8, now: Instant) {
        self.chat.push(&self.font, pieces, position, now);
    }

    pub fn type_text(&mut self, text: &str) {
        match &mut self.screen {
            Screen::Chat(line) => line.type_text(text),
            Screen::Sign(edit) => edit.type_text(&self.font, text),
            Screen::Book(book) => book.type_text(&self.font, text),
            _ => {}
        }
    }

    pub fn edit_chat(
        &mut self,
        code: KeyCode,
        ctrl: bool,
        shift: bool,
        clipboard: &mut dyn Clipboard,
    ) -> bool {
        match &mut self.screen {
            Screen::Chat(line) => line.press(code, ctrl, shift, clipboard),
            _ => false,
        }
    }

    pub fn backspace(&mut self) {
        match &mut self.screen {
            Screen::Chat(line) => line.backspace(),
            Screen::Sign(edit) => edit.backspace(),
            Screen::Book(book) => book.backspace(),
            _ => {}
        }
    }

    pub fn book_act(&mut self, action: BookAction) -> Option<Option<ClientPacket>> {
        match &mut self.screen {
            Screen::Book(book) => book.act(action),
            _ => None,
        }
    }

    pub fn book_enter(&mut self) -> Option<Option<ClientPacket>> {
        match &mut self.screen {
            Screen::Book(book) => book.enter(&self.font),
            _ => None,
        }
    }

    pub fn sign_line_up(&mut self) {
        if let Screen::Sign(edit) = &mut self.screen {
            edit.up();
        }
    }

    pub fn sign_line_down(&mut self) {
        if let Screen::Sign(edit) = &mut self.screen {
            edit.down();
        }
    }

    fn button_rect((w, h): (f32, f32), button: &Button) -> Rect {
        Rect::new(
            (w / 2.0).floor() + button.x,
            (h / 4.0).floor() + button.y,
            button.width,
            BUTTON_H,
        )
    }

    pub fn press_achievement_map(&mut self, size: (f32, f32)) {
        self.achievements.press(size, self.cursor);
    }

    pub fn button_hovered(&self, size: (f32, f32)) -> bool {
        self.click(size).is_some()
    }

    fn link_buttons(size: (f32, f32)) -> [(Rect, MenuAction); 2] {
        let y = size.1 / 2.0 + 24.0;
        let left = size.0 / 2.0 - LINK_BUTTON_W - 4.0;
        [
            (
                Rect::new(left, y, LINK_BUTTON_W, BUTTON_H),
                MenuAction::OpenLink,
            ),
            (
                Rect::new(size.0 / 2.0 + 4.0, y, LINK_BUTTON_W, BUTTON_H),
                MenuAction::CancelLink,
            ),
        ]
    }

    pub fn click(&self, size: (f32, f32)) -> Option<MenuAction> {
        self.click_at(size, Instant::now())
    }

    fn click_at(&self, size: (f32, f32), now: Instant) -> Option<MenuAction> {
        match &self.screen {
            Screen::ConfirmLink(_) => Self::link_buttons(size)
                .into_iter()
                .find(|(rect, _)| rect.contains(self.cursor))
                .map(|(_, action)| action),
            Screen::Paused
                if self
                    .profile_rect(size)
                    .is_some_and(|rect| rect.contains(self.cursor)) =>
            {
                Some(MenuAction::ConfirmAccountSwitch)
            }
            Screen::Paused => self
                .pause_buttons()
                .find(|button| Self::button_rect(size, button).contains(self.cursor))
                .and_then(|button| button.action)
                .map(|action| match action {
                    MenuAction::Quit if self.local => MenuAction::QuitToTitle,
                    action => action,
                }),
            Screen::Achievements
                if !self.stats.pending() && Map::done(size).contains(self.cursor) =>
            {
                Some(MenuAction::Pause)
            }
            Screen::Statistics => self
                .stats
                .click(size, self.cursor)
                .map(|click| match click {
                    statistics::Click::Done => MenuAction::Pause,
                    statistics::Click::Tab(tab) => MenuAction::StatTab(tab),
                    statistics::Click::Sort(column) => MenuAction::StatSort(column),
                }),
            Screen::Dead { buttons_at } if now >= *buttons_at => self
                .death_buttons()
                .iter()
                .find(|b| Self::death_rect(size, b).contains(self.cursor))
                .map(|b| b.action),
            Screen::ConfirmDeathQuit => Self::death_quit_buttons(size)
                .into_iter()
                .find(|(rect, _)| rect.contains(self.cursor))
                .map(|(_, button)| button.action),
            Screen::ConfirmAccountSwitch => Self::account_switch_buttons(size)
                .into_iter()
                .find(|(rect, _, _)| rect.contains(self.cursor))
                .map(|(_, _, action)| action),
            Screen::Book(book) => book.click(size, self.cursor).map(MenuAction::Book),
            Screen::Sign(_) => SignEdit::done_button(size)
                .contains(self.cursor)
                .then_some(MenuAction::SignDone),
            _ => None,
        }
    }

    fn profile_rect(&self, size: (f32, f32)) -> Option<Rect> {
        (self.account_switch && !self.profile.name.is_empty())
            .then(|| profile_chip::rect(size.0, PROFILE_TOP, &self.profile.name))
    }

    fn pause_buttons(&self) -> impl Iterator<Item = &'static Button> {
        BUTTONS.iter()
    }

    fn account_switch_buttons((w, h): (f32, f32)) -> [(Rect, &'static str, MenuAction); 2] {
        let x = (w / 2.0).floor() - 155.0;
        let y = (h / 6.0).floor() + 96.0;
        [
            (
                Rect::new(x, y, YES_NO_W, BUTTON_H),
                "Disconnect and switch",
                MenuAction::SwitchAccount,
            ),
            (
                Rect::new(x + 160.0, y, YES_NO_W, BUTTON_H),
                "Cancel",
                MenuAction::Pause,
            ),
        ]
    }

    fn confirm_account_switch(&self, ui: &mut Ui, size: (f32, f32)) {
        widgets::dim(ui);
        let cx = (size.0 / 2.0).floor();
        let warning = if self.local {
            "This saves the world and leaves it."
        } else {
            "This disconnects you from the server."
        };
        self.font
            .draw_centered(ui, cx, 70.0, "Switch to another account?", rgb(WHITE));
        self.font.draw_centered(ui, cx, 90.0, warning, rgb(WHITE));
        for (rect, label, _) in Self::account_switch_buttons(size) {
            widgets::button(ui, &self.font, rect, label, true, self.cursor);
        }
    }

    fn death_buttons(&self) -> &'static [DeathButton] {
        if self.hardcore {
            &HARDCORE_DEATH_BUTTONS
        } else {
            &DEATH_BUTTONS
        }
    }

    fn death_rect((w, h): (f32, f32), button: &DeathButton) -> Rect {
        Rect::new(
            (w / 2.0).floor() - BUTTON_W / 2.0,
            (h / 4.0).floor() + button.row,
            BUTTON_W,
            BUTTON_H,
        )
    }

    fn death_quit_buttons((w, h): (f32, f32)) -> [(Rect, &'static DeathButton); 2] {
        let x = (w / 2.0).floor() - 155.0;
        let y = (h / 6.0).floor() + 96.0;
        [
            (Rect::new(x, y, YES_NO_W, BUTTON_H), &DEATH_QUIT_BUTTONS[0]),
            (
                Rect::new(x + 160.0, y, YES_NO_W, BUTTON_H),
                &DEATH_QUIT_BUTTONS[1],
            ),
        ]
    }

    fn text(&self, key: &str, fallback: &'static str) -> String {
        self.lang.get(key).unwrap_or(fallback).to_string()
    }

    fn death_screen(&self, ui: &mut Ui, (w, h): (f32, f32), score: i32, enabled: bool) {
        widgets::gradient(ui, DEATH_TOP, DEATH_BOTTOM);
        let title = if self.hardcore {
            self.text("deathScreen.title.hardcore", "Game over!")
        } else {
            self.text("deathScreen.title", "You died!")
        };
        let title_x = 2.0 * ((w / 4.0).floor() - (self.font.width(&title) / 2.0).floor());
        self.font
            .draw_scaled(ui, (title_x, 60.0), &title, rgb(WHITE), 2.0, true);
        let label = format!("{}: ", self.text("deathScreen.score", "Score"));
        let value = score.to_string();
        let total = self.font.width(&label) + self.font.width(&value);
        let x = (w / 2.0).floor() - (total / 2.0).floor();
        let lw = self.font.draw(ui, x, 100.0, &label, rgb(WHITE));
        self.font.draw(ui, x + lw, 100.0, &value, rgb(SCORE_YELLOW));
        for button in self.death_buttons() {
            let label = self.text(button.key, button.fallback);
            let rect = Self::death_rect((w, h), button);
            widgets::button(ui, &self.font, rect, &label, enabled, self.cursor);
        }
    }

    fn border_vignette(&self, ui: &mut Ui, size: (f32, f32)) {
        if self.border_warning <= 0.0 || !matches!(self.screen, Screen::Playing | Screen::Chat(_)) {
            return;
        }
        for (x, y, w, h, color, alpha) in border_view::vignette_rects(size, self.border_warning) {
            ui.rect(x, y, w, h, rgba(color, alpha), 0.0);
        }
    }

    fn low_health_vignette(&self, ui: &mut Ui, size: (f32, f32)) {
        if self.low_health <= 0.0 || self.editing_layout {
            return;
        }
        for (x, y, w, h, color, alpha) in border_view::vignette_rects(size, self.low_health) {
            ui.rect(x, y, w, h, rgba(color, alpha), 0.0);
        }
    }

    fn sign_screen(&self, ui: &mut Ui, size: (f32, f32), edit: &SignEdit, now: Instant) {
        widgets::dim(ui);
        let title = self.text("sign.edit", "Edit sign message:");
        self.font
            .draw_centered(ui, (size.0 / 2.0).floor(), 40.0, &title, rgb(WHITE));
        edit.draw(ui, &self.font, size, now);
        let done = self.text("gui.done", "Done");
        widgets::button(
            ui,
            &self.font,
            SignEdit::done_button(size),
            &done,
            true,
            self.cursor,
        );
    }

    fn death_quit(&self, ui: &mut Ui, size: (f32, f32)) {
        widgets::dim(ui);
        let message = self.text("deathScreen.quit.confirm", "Are you sure you want to quit?");
        self.font
            .draw_centered(ui, (size.0 / 2.0).floor(), 70.0, &message, rgb(WHITE));
        for (rect, button) in Self::death_quit_buttons(size) {
            let label = self.text(button.key, button.fallback);
            widgets::button(ui, &self.font, rect, &label, true, self.cursor);
        }
    }

    pub fn draw(
        &self,
        ui: &mut Ui,
        info: &HudInfo,
        inventory: &Inventory,
        now: Instant,
        crosshair: Option<Crosshair>,
        server_layout: Option<(&mako_mods::ModConfig, bool)>,
    ) {
        let size = ui.size();
        if self.hidden && self.screen == Screen::Playing {
            return;
        }
        if matches!(self.screen, Screen::Playing | Screen::Chat(_))
            && !self.debug
            && !self.editing_layout
        {
            if let Some(crosshair) = crosshair {
                if crosshair.visible(
                    self.crosshair_context,
                    matches!(self.screen, Screen::Chat(_)),
                ) {
                    crosshair.draw(
                        ui,
                        (size.0 / 2.0, size.1 / 2.0),
                        self.crosshair_context.targeting,
                    );
                }
            } else {
                self.crosshair(ui, size);
            }
        }
        self.border_vignette(ui, size);
        self.low_health_vignette(ui, size);
        self.hotbar(ui, size, inventory);
        self.held_item_name(ui, size, info.survival);
        if let Some(power) = info.horse_jump {
            Self::horse_jump_bar(ui, size, power);
        }
        if info.survival {
            self.vitals(ui, size, info);
        }
        if self.debug {
            self.debug_screen(ui, size, info);
            if self.lagometer {
                self.frame_graph(ui, size);
            }
        }
        if !matches!(self.screen, Screen::Chat(_)) {
            self.draw_chat(ui, size, now);
        }
        self.server_ui
            .draw(ui, &self.font, self.covered, server_layout);
        if self.screen == Screen::Paused && !self.covered {
            self.pause_menu(ui, size);
        }
        match &self.screen {
            Screen::Achievements => self.achievements.draw(
                ui,
                &self.font,
                &self.lang,
                &self.items,
                &self.stats,
                self.cursor,
            ),
            Screen::Statistics => {
                self.stats
                    .draw(ui, &self.font, &self.lang, &self.items, self.cursor)
            }
            Screen::ConfirmLink(url) => self.confirm_link(ui, size, url),
            Screen::Dead { buttons_at } if !self.covered => {
                self.death_screen(ui, size, info.score, now >= *buttons_at);
            }
            Screen::ConfirmDeathQuit if !self.covered => self.death_quit(ui, size),
            Screen::ConfirmAccountSwitch => self.confirm_account_switch(ui, size),
            Screen::Sign(edit) => self.sign_screen(ui, size, edit, now),
            Screen::Book(book) => book.draw(ui, &self.font, &self.lang, size, self.cursor, now),
            _ => {}
        }
        self.stats
            .draw_toast(ui, &self.font, &self.lang, &self.items, now);
    }

    fn held_item_name(&self, ui: &mut Ui, (w, h): (f32, f32), bars_drawn: bool) {
        let Some(alpha) = self.held_name.alpha() else {
            return;
        };
        let width = crate::text::spans_width(&self.font, &self.held_title);
        let x = ((w - width) / 2.0).floor();
        let y = held_name::name_top(h, bars_drawn);
        crate::text::draw_spans(&self.font, ui, (x, y), &self.held_title, alpha, true);
    }

    fn crosshair(&self, ui: &mut Ui, (w, h): (f32, f32)) {
        let x = (w / 2.0 - 7.0).floor();
        let y = (h / 2.0 - 7.0).floor();
        let theme = self.hud_theme;
        if let Some(outline) = theme.crosshair_outline {
            for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                ui.sprite(
                    x + dx,
                    y + dy,
                    16.0,
                    16.0,
                    icon(0.0, 0.0, 16.0, 16.0),
                    rgb(outline),
                );
            }
        }
        let tint = theme.crosshair.unwrap_or(WHITE);
        // Vanilla blends the crosshair with (1 - destination, 1 - source): dark on light, light on dark.
        ui.begin_invert();
        ui.sprite(x, y, 16.0, 16.0, icon(0.0, 0.0, 16.0, 16.0), rgb(tint));
        ui.end_invert();
    }

    fn hotbar(&self, ui: &mut Ui, (w, h): (f32, f32), inventory: &Inventory) {
        let slot = inventory.selected();
        let x = (w / 2.0 - 91.0).floor();
        ui.sprite(
            x,
            h - 22.0,
            182.0,
            22.0,
            widget(0.0, 0.0, 182.0, 22.0),
            rgb(self.hud_theme.hotbar_tint.unwrap_or(WHITE)),
        );
        let sx = x - 1.0 + f32::from(slot.min(8)) * 20.0;
        ui.sprite(
            sx,
            h - 23.0,
            24.0,
            24.0,
            widget(0.0, 22.0, 24.0, 24.0),
            rgb(self.hud_theme.hotbar_selection.unwrap_or(WHITE)),
        );
        let top = h - 19.0;
        for i in 0..9 {
            if let Some(stack) = inventory.slot(HOTBAR_START + i) {
                let ix = x + 3.0 + i as f32 * 20.0;
                let start = ui.vertex_count();
                self.items.draw(ui, ix, top, stack);
                let pop = f32::from(inventory.pop(i)) - self.tick_alpha;
                if pop > 0.0 {
                    let grow = 1.0 + pop / f32::from(POP_TICKS);
                    ui.scale_since(
                        start,
                        (ix + 8.0, top + 12.0),
                        (1.0 / grow, (grow + 1.0) / 2.0),
                    );
                }
            }
        }
        for i in 0..9 {
            if let Some(stack) = inventory.slot(HOTBAR_START + i) {
                let ix = x + 3.0 + i as f32 * 20.0;
                self.items.draw_overlay(ui, &self.font, ix, top, stack);
            }
        }
    }

    fn hearts(
        &self,
        ui: &mut Ui,
        (left, top, row_height): (f32, f32, f32),
        info: &HudInfo,
        health: i32,
        (hearts, health_hearts): (u32, u32),
    ) {
        let vitals = &self.vitals;
        let blink = vitals.blinking();
        let old = vitals.old_health();
        let v = if self.hardcore { 45.0 } else { 0.0 };
        let tint = if info.poison {
            36.0
        } else if info.wither {
            72.0
        } else {
            0.0
        };
        let background = if blink { 25.0 } else { 16.0 };
        let absorption = absorption_points(info.absorption);
        for i in (0..hearts).rev() {
            let x = left + (i % HEARTS_PER_ROW) as f32 * 8.0;
            let mut y = top - (i / HEARTS_PER_ROW) as f32 * row_height;
            y += vitals.heart_offset(i);
            if info.regeneration && i == vitals.regeneration_index() {
                y -= 2.0;
            }
            let heart = |ui: &mut Ui, u: f32| {
                ui.sprite(x, y, 9.0, 9.0, icon(u, v, 9.0, 9.0), rgb(WHITE));
            };
            heart(ui, background);
            let slot = i as i32;
            if slot >= health_hearts as i32 {
                let points = (slot - health_hearts as i32) * 2 + 1;
                match points.cmp(&absorption) {
                    std::cmp::Ordering::Less => heart(ui, 160.0),
                    std::cmp::Ordering::Equal => heart(ui, 169.0),
                    std::cmp::Ordering::Greater => {}
                }
                continue;
            }
            let points = slot * 2 + 1;
            if blink {
                match points.cmp(&old) {
                    std::cmp::Ordering::Less => heart(ui, 70.0 + tint),
                    std::cmp::Ordering::Equal => heart(ui, 79.0 + tint),
                    std::cmp::Ordering::Greater => {}
                }
            }
            match points.cmp(&health) {
                std::cmp::Ordering::Less => heart(ui, 52.0 + tint),
                std::cmp::Ordering::Equal => heart(ui, 61.0 + tint),
                std::cmp::Ordering::Greater => {}
            }
        }
    }

    fn mount_hearts(&self, ui: &mut Ui, (right, top): (f32, f32), health: f32, max_health: f32) {
        let v = if self.hardcore { 45.0 } else { 0.0 };
        let points = health_points(health);
        for i in 0..mount_hearts_count(max_health) {
            let x = right - (i % HEARTS_PER_ROW) as f32 * 8.0 - 9.0;
            let y = top - (i / HEARTS_PER_ROW) as f32 * 10.0;
            ui.sprite(x, y, 9.0, 9.0, icon(16.0, v, 9.0, 9.0), rgb(WHITE));
            let slot = i as i32 * 2 + 1;
            match slot.cmp(&points) {
                std::cmp::Ordering::Less => {
                    ui.sprite(x, y, 9.0, 9.0, icon(52.0, v, 9.0, 9.0), rgb(WHITE))
                }
                std::cmp::Ordering::Equal => {
                    ui.sprite(x, y, 9.0, 9.0, icon(61.0, v, 9.0, 9.0), rgb(WHITE))
                }
                std::cmp::Ordering::Greater => {}
            }
        }
    }

    fn horse_jump_bar(ui: &mut Ui, (w, h): (f32, f32), power: f32) {
        let left = (w / 2.0 - 91.0).floor();
        let y = h - 29.0;
        ui.sprite(left, y, 182.0, 5.0, icon(0.0, 84.0, 182.0, 5.0), rgb(WHITE));
        let filled = horse_jump_fill(power);
        if filled > 0 {
            let filled = filled as f32;
            ui.sprite(
                left,
                y,
                filled,
                5.0,
                icon(0.0, 89.0, filled, 5.0),
                rgb(WHITE),
            );
        }
    }

    fn vitals(&self, ui: &mut Ui, (w, h): (f32, f32), info: &HudInfo) {
        let left = (w / 2.0 - 91.0).floor();
        let right = (w / 2.0 + 91.0).floor();
        let top = h - 39.0;
        let (hearts, health_hearts) = heart_layout(info);
        let rows = hearts.div_ceil(HEARTS_PER_ROW) as i32;
        let row_height = (10 - (rows - 2)).max(3) as f32;
        if let Some(health) = info.health {
            self.hearts(
                ui,
                (left, top, row_height),
                info,
                health_points(health),
                (hearts, health_hearts),
            );
        }
        if info.armor > 0 {
            let y = top - (rows - 1) as f32 * row_height - 10.0;
            let points = i32::from(info.armor);
            for i in 0..10 {
                let u = match (i * 2 + 1).cmp(&points) {
                    std::cmp::Ordering::Less => 34.0,
                    std::cmp::Ordering::Equal => 25.0,
                    std::cmp::Ordering::Greater => 16.0,
                };
                let x = left + i as f32 * 8.0;
                ui.sprite(x, y, 9.0, 9.0, icon(u, 9.0, 9.0, 9.0), rgb(WHITE));
            }
        }
        if let Some((mount_health, mount_max)) = info.mount {
            self.mount_hearts(ui, (right, top), mount_health, mount_max);
        } else if let Some(food) = info.food {
            let (background, filled) = if info.hunger {
                (133.0, 36.0)
            } else {
                (16.0, 0.0)
            };
            for i in 0..10 {
                let x = right - i as f32 * 8.0 - 9.0;
                let y = top + self.vitals.food_offset(i as u32);
                ui.sprite(x, y, 9.0, 9.0, icon(background, 27.0, 9.0, 9.0), rgb(WHITE));
                if i * 2 + 1 < food {
                    ui.sprite(
                        x,
                        y,
                        9.0,
                        9.0,
                        icon(52.0 + filled, 27.0, 9.0, 9.0),
                        rgb(WHITE),
                    );
                } else if i * 2 + 1 == food {
                    ui.sprite(
                        x,
                        y,
                        9.0,
                        9.0,
                        icon(61.0 + filled, 27.0, 9.0, 9.0),
                        rgb(WHITE),
                    );
                }
            }
        }
        if let Some(air) = info.air {
            let air = i32::from(air);
            let full = ((air - 2) * 10 + 299).div_euclid(300).clamp(0, 10);
            let total = (air * 10 + 299).div_euclid(300).clamp(0, 10);
            for i in 0..total {
                let x = right - i as f32 * 8.0 - 9.0;
                let u = if i < full { 16.0 } else { 25.0 };
                ui.sprite(x, top - 10.0, 9.0, 9.0, icon(u, 18.0, 9.0, 9.0), rgb(WHITE));
            }
        }
        if info.horse_jump.is_some() {
            return;
        }
        if let Some((bar, level)) = info.experience {
            let y = h - 29.0;
            ui.sprite(left, y, 182.0, 5.0, icon(0.0, 64.0, 182.0, 5.0), rgb(WHITE));
            let filled = (bar.clamp(0.0, 1.0) * 183.0).floor().min(182.0);
            ui.sprite(
                left,
                y,
                filled,
                5.0,
                icon(0.0, 69.0, filled, 5.0),
                rgb(WHITE),
            );
            if level > 0 {
                let text = level.to_string();
                let tx = (w / 2.0 - self.font.width(&text) / 2.0).floor();
                let ty = h - 35.0;
                for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                    self.font.draw_flat(ui, tx + dx, ty + dy, &text, rgb(0));
                }
                self.font.draw_flat(ui, tx, ty, &text, rgb(XP_GREEN));
            }
        }
    }

    fn debug_screen(&self, ui: &mut Ui, (w, _): (f32, f32), info: &HudInfo) {
        let background = rgba(0x505050, 0.56);
        let left = debug_screen::left(info);
        let left_width = left
            .iter()
            .map(|line| self.font.width(line))
            .fold(0.0, f32::max);
        let room = (w - left_width - 16.0).max(0.0);
        for (i, line) in left.iter().enumerate() {
            if line.is_empty() {
                continue;
            }
            let y = 2.0 + i as f32 * LINE;
            ui.rect(
                1.0,
                y - 1.0,
                self.font.width(line) + 1.0,
                LINE,
                background,
                0.0,
            );
            self.font.draw_flat(ui, 2.0, y, line, rgb(0xe0e0e0));
        }
        for (i, line) in debug_screen::right(info).iter().enumerate() {
            if line.is_empty() {
                continue;
            }
            let y = 2.0 + i as f32 * LINE;
            let base = rgb(0xe0e0e0);
            let mut spans = crate::chat::legacy(line, base);
            let plain = crate::chat::plain(&spans);
            if self.font.width(&plain) > room {
                spans = crate::chat::legacy(&self.fit_debug_line(&plain, room), base);
            }
            let lw = crate::text::spans_width(&self.font, &spans);
            ui.rect(w - lw - 3.0, y - 1.0, lw + 1.0, LINE, background, 0.0);
            crate::text::draw_spans(&self.font, ui, (w - lw - 2.0, y), &spans, 1.0, false);
        }
    }

    fn frame_graph(&self, ui: &mut Ui, (w, h): (f32, f32)) {
        // Keep left of the hotbar (182 wide, centred) so the graph never covers it.
        let (x, bottom) = (2.0, h - 2.0);
        let room = (w - 182.0) / 2.0 - x - 2.0;
        let width = self.frames.draw(ui, x, bottom, room);
        if width <= 0.0 {
            return;
        }
        for (offset, label) in crate::frame_graph::guide_lines() {
            let y = bottom - offset - LINE + 1.0;
            self.font
                .draw_flat(ui, x + 2.0, y, label, rgba(0xe0e0e0, 0.8));
        }
        if let Some(line) = self.frames.summary_line() {
            let y = bottom - crate::frame_graph::MAX_HEIGHT_PX - LINE;
            ui.rect(
                x - 1.0,
                y - 1.0,
                self.font.width(&line) + 2.0,
                LINE,
                rgba(0x505050, 0.56),
                0.0,
            );
            self.font.draw_flat(ui, x, y, &line, rgb(0xe0e0e0));
        }
    }

    fn fit_debug_line(&self, line: &str, room: f32) -> String {
        if self.font.width(line) <= room {
            return line.to_string();
        }
        let dots = "...";
        let head = self.fit_head(line, room - self.font.width(dots));
        format!("{head}{dots}")
    }

    fn draw_chat(&self, ui: &mut Ui, (w, h): (f32, f32), now: Instant) {
        let open = matches!(self.screen, Screen::Chat(_));
        self.chat.draw(ui, &self.font, open, now);
        if let Screen::Chat(line) = &self.screen {
            ui.rect(2.0, h - 14.0, w - 4.0, 12.0, rgba(0, 0.5), 0.0);
            let blink = (now.elapsed().as_millis() / 300).is_multiple_of(2);
            line.draw_line(ui, &self.font, (4.0, h - 12.0, w - 12.0), 0xe0e0e0, blink);
        }
    }

    pub fn draw_chat_overlay(&self, ui: &mut Ui, now: Instant) {
        if matches!(self.screen, Screen::Chat(_)) {
            let size = ui.size();
            self.draw_chat(ui, size, now);
            self.chat
                .draw_hover(ui, &self.font, &self.lang, self.cursor, true);
        }
    }

    fn confirm_link(&self, ui: &mut Ui, size: (f32, f32), url: &str) {
        widgets::dim(ui);
        let text = |key: &str, fallback: &str| self.lang.get(key).unwrap_or(fallback).to_string();
        let y = size.1 / 2.0 - 40.0;
        let lines = [
            (
                text(
                    "chat.link.confirm",
                    "Are you sure you want to open the following website?",
                ),
                y,
                WHITE,
            ),
            (url.to_string(), y + 16.0, 0xaaaaaa),
            (
                text(
                    "chat.link.warning",
                    "Never open links from people you don't trust!",
                ),
                y + 32.0,
                0xff5555,
            ),
        ];
        for (line, ly, color) in lines {
            let shown = self.fit_head(&line, size.0 - 20.0);
            self.font
                .draw_centered(ui, size.0 / 2.0, ly, shown, rgb(color));
        }
        let labels = [text("gui.yes", "Yes"), text("gui.no", "No")];
        for ((rect, _), label) in Self::link_buttons(size).into_iter().zip(&labels) {
            widgets::button(ui, &self.font, rect, label, true, self.cursor);
        }
    }

    fn fit_head<'a>(&self, text: &'a str, max: f32) -> &'a str {
        let mut end = text.len();
        while end > 0 && self.font.width(&text[..end]) > max {
            end -= 1;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
        }
        &text[..end]
    }

    fn pause_menu(&self, ui: &mut Ui, size: (f32, f32)) {
        widgets::dim(ui);
        self.font
            .draw_centered(ui, size.0 / 2.0, 40.0, "Game menu", rgb(WHITE));
        for button in self.pause_buttons() {
            let label = if self.local && button.action == Some(MenuAction::Quit) {
                "Save and Quit to Title"
            } else {
                button.label
            };
            widgets::button(
                ui,
                &self.font,
                Self::button_rect(size, button),
                label,
                button.action.is_some(),
                self.cursor,
            );
        }
        if let Some(rect) = self.profile_rect(size) {
            profile_chip::draw(ui, &self.font, rect, &self.profile, self.cursor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::Format;

    fn hud() -> Hud {
        Hud::new(BitmapFont::from_atlas(&[]))
    }

    #[test]
    fn heart_count_follows_max_health_and_absorption() {
        let layout = |max_health: Option<f32>, absorption: f32| {
            heart_layout(&HudInfo {
                max_health,
                absorption,
                ..HudInfo::default()
            })
        };
        assert_eq!(layout(None, 0.0), (10, 10));
        assert_eq!(layout(Some(20.0), 4.0), (12, 10));
        assert_eq!(layout(Some(40.0), 0.0), (20, 20));
        assert_eq!(layout(Some(21.0), 0.0), (11, 11));
        assert_eq!(layout(Some(6.0), 3.0), (5, 3));
        assert_eq!(layout(Some(1024.0), 0.0), (MAX_HEARTS, MAX_HEARTS));
        assert_eq!(layout(Some(f32::NAN), 0.0), (0, 0));
    }

    #[test]
    fn the_horse_jump_bar_fills_one_eighty_three_pixels_per_full_charge() {
        assert_eq!(horse_jump_fill(0.0), 0);
        assert_eq!(horse_jump_fill(0.4), 73);
        assert_eq!(horse_jump_fill(1.0), 183);
        assert_eq!(horse_jump_fill(-0.1), -18);
    }

    #[test]
    fn mount_hearts_follow_the_mount_maximum_up_to_three_rows() {
        assert_eq!(mount_hearts_count(20.0), 10);
        assert_eq!(mount_hearts_count(21.0), 11);
        assert_eq!(mount_hearts_count(0.0), 0);
        assert_eq!(mount_hearts_count(-4.0), 0);
        assert_eq!(mount_hearts_count(f32::NAN), 0);
        assert_eq!(mount_hearts_count(60.0), MOUNT_MAX_HEARTS);
        assert_eq!(mount_hearts_count(1024.0), MOUNT_MAX_HEARTS);
    }

    #[test]
    fn auto_gui_scale_matches_window_size() {
        assert_eq!(gui_scale(854, 480), 2.0);
        assert_eq!(gui_scale(1280, 720), 3.0);
        assert_eq!(gui_scale(1920, 1080), 4.0);
        assert_eq!(gui_scale(400, 300), 1.0);
        assert_eq!(gui_scale(3840, 2160), 4.0);
    }

    #[test]
    fn gui_scale_setting_caps_the_auto_scale() {
        assert_eq!(scale_for(1920, 1080, 1), 1.0);
        assert_eq!(scale_for(1920, 1080, 2), 2.0);
        assert_eq!(scale_for(1920, 1080, 3), 3.0);
        assert_eq!(scale_for(1920, 1080, 0), 4.0);
        assert_eq!(scale_for(854, 480, 3), 2.0);
        assert_eq!(scale_for(400, 300, 2), 1.0);
    }

    #[test]
    fn only_enabled_buttons_click_and_only_when_paused() {
        let mut hud = hud();
        let size = (427.0, 240.0);
        let resume = Hud::button_rect(size, &BUTTONS[0]);
        hud.set_cursor(resume.x + 5.0, resume.y + 5.0);
        assert_eq!(hud.click(size), None);
        hud.screen = Screen::Paused;
        assert_eq!(hud.click(size), Some(MenuAction::Resume));
        let options = Hud::button_rect(size, &BUTTONS[1]);
        hud.set_cursor(options.x + 5.0, options.y + 5.0);
        assert_eq!(hud.click(size), Some(MenuAction::Options));
        assert!(hud.button_hovered(size));
        hud.set_cursor(0.0, 0.0);
        assert!(!hud.button_hovered(size));
        hud.screen = Screen::Playing;
        hud.set_cursor(options.x + 5.0, options.y + 5.0);
        assert!(!hud.button_hovered(size));
        hud.screen = Screen::Paused;
        let lan = Hud::button_rect(size, &BUTTONS[2]);
        hud.set_cursor(lan.x + 1.0, lan.y + 1.0);
        assert_eq!(hud.click(size), None);
        let quit = Hud::button_rect(size, &BUTTONS[3]);
        hud.set_cursor(quit.x + 1.0, quit.y + 1.0);
        assert_eq!(hud.click(size), Some(MenuAction::Quit));
        hud.local = true;
        assert_eq!(hud.click(size), Some(MenuAction::QuitToTitle));
    }

    #[test]
    fn pause_buttons_sit_in_the_vanilla_places() {
        let size = (427.0, 240.0);
        let rects: Vec<_> = BUTTONS
            .iter()
            .map(|button| {
                let r = Hud::button_rect(size, button);
                (button.label, r.x, r.y, r.w)
            })
            .collect();
        assert_eq!(
            rects,
            [
                ("Back to Game", 113.0, 68.0, 200.0),
                ("Options...", 113.0, 140.0, 98.0),
                ("Open to LAN", 215.0, 140.0, 98.0),
                ("Disconnect", 113.0, 164.0, 200.0),
                ("Achievements", 113.0, 92.0, 98.0),
                ("Statistics", 215.0, 92.0, 98.0),
            ]
        );
    }

    #[test]
    fn pause_progress_buttons_work() {
        let mut hud = hud();
        let size = (427.0, 240.0);
        hud.screen = Screen::Paused;
        for button in &BUTTONS[4..6] {
            let rect = Hud::button_rect(size, button);
            hud.set_cursor(rect.x + 1.0, rect.y + 1.0);
            assert_eq!(hud.click(size), button.action);
        }
    }

    #[test]
    fn death_buttons_wait_one_second_then_respawn_or_ask_to_quit() {
        let mut hud = hud();
        let size = (427.0, 240.0);
        let now = Instant::now();
        hud.screen = Screen::dead(now);
        let respawn = Hud::death_rect(size, &DEATH_BUTTONS[0]);
        assert_eq!((respawn.x, respawn.y), (113.0, 132.0));
        hud.set_cursor(respawn.x + 5.0, respawn.y + 5.0);
        assert_eq!(hud.click_at(size, now), None);
        let later = now + DEATH_BUTTON_DELAY;
        assert_eq!(hud.click_at(size, later), Some(MenuAction::Respawn));
        let title = Hud::death_rect(size, &DEATH_BUTTONS[1]);
        assert_eq!(title.y, 156.0);
        hud.set_cursor(title.x + 5.0, title.y + 5.0);
        assert_eq!(
            hud.click_at(size, later),
            Some(MenuAction::ConfirmDeathQuit)
        );
        hud.hardcore = true;
        assert_eq!(hud.click_at(size, later), Some(MenuAction::QuitToTitle));
        hud.set_cursor(respawn.x + 5.0, respawn.y + 5.0);
        assert_eq!(hud.click_at(size, later), None);
    }

    #[test]
    fn switching_accounts_from_the_pause_menu_asks_first() {
        let mut hud = hud();
        let size = (427.0, 240.0);
        hud.screen = Screen::Paused;
        hud.profile
            .set("Mako", None, mako_world::SkinModel::Classic);
        let chip = profile_chip::rect(size.0, PROFILE_TOP, "Mako");
        hud.set_cursor(chip.x + 1.0, chip.y + 1.0);
        assert_eq!(hud.click(size), None);
        hud.account_switch = true;
        assert_eq!(hud.click(size), Some(MenuAction::ConfirmAccountSwitch));
        hud.screen = Screen::ConfirmAccountSwitch;
        let [(yes, yes_label, _), (no, _, _)] = Hud::account_switch_buttons(size);
        assert_eq!(yes_label, "Disconnect and switch");
        hud.set_cursor(yes.x + 1.0, yes.y + 1.0);
        assert_eq!(hud.click(size), Some(MenuAction::SwitchAccount));
        hud.set_cursor(no.x + 1.0, no.y + 1.0);
        assert_eq!(hud.click(size), Some(MenuAction::Pause));
    }

    #[test]
    fn death_quit_confirm_goes_to_title_or_respawns() {
        let mut hud = hud();
        let size = (427.0, 240.0);
        hud.screen = Screen::ConfirmDeathQuit;
        let [(yes, _), (no, _)] = Hud::death_quit_buttons(size);
        assert_eq!((yes.x, yes.y, yes.w), (58.0, 136.0, 150.0));
        assert_eq!(no.x, 218.0);
        hud.set_cursor(yes.x + 1.0, yes.y + 1.0);
        assert_eq!(hud.click(size), Some(MenuAction::QuitToTitle));
        hud.set_cursor(no.x + 1.0, no.y + 1.0);
        assert_eq!(hud.click(size), Some(MenuAction::Respawn));
    }

    #[test]
    fn a_completion_keeps_the_text_after_the_cursor() {
        let after = format!(" {}", "k".repeat(91));
        let Screen::Chat(line) = Screen::chat_at("/gamerule", &after) else {
            panic!()
        };
        assert_eq!(line.text().chars().count(), MAX_CHAT_CHARS);
        assert_eq!(line.after_cursor(), after);
        assert_eq!(line.before_cursor(), "/gamerul");
    }

    #[test]
    fn chat_typing_is_limited_and_filtered() {
        let mut hud = hud();
        hud.type_text("ignored");
        hud.screen = Screen::chat("");
        hud.type_text("hi\u{7}\n");
        hud.backspace();
        assert_eq!(hud.screen, Screen::chat("h"));
        hud.type_text(&"x".repeat(500));
        let Screen::Chat(text) = &hud.screen else {
            panic!()
        };
        assert_eq!(text.text().chars().count(), MAX_CHAT_CHARS);
    }

    #[test]
    fn chat_history_is_capped() {
        let mut hud = hud();
        let now = Instant::now();
        for i in 0..250 {
            hud.push_chat(
                vec![Span {
                    text: i.to_string(),
                    color: rgb(WHITE),
                    format: Format::default(),
                }],
                0,
                now,
            );
        }
        hud.push_chat(Vec::new(), 0, now);
        assert_eq!(hud.chat.len(), crate::ui_style::VANILLA_CHAT_KEEP);
    }

    #[test]
    fn chat_settings_pass_through_to_the_view() {
        let mut hud = hud();
        assert!(hud.chat_links_prompt());
        assert!(hud.can_send_chat("hello"));
        hud.set_chat_settings(ChatSettings {
            visibility: crate::game_options::ChatVisibility::Hidden,
            links_prompt: false,
            ..ChatSettings::default()
        });
        assert!(!hud.chat_links_prompt());
        assert!(!hud.can_send_chat("hello"));
        assert!(!hud.can_send_chat("/help"));
    }

    #[test]
    fn a_new_chat_line_shows_while_the_chat_is_closed() {
        let mut ui = Ui::new();
        let mut hud = hud();
        let info = HudInfo::default();
        let inventory = Inventory::default();
        let now = Instant::now();
        let mut vertices = |hud: &Hud| {
            ui.begin(1280, 720, gui_scale(1280, 720));
            hud.draw(&mut ui, &info, &inventory, now, None, None);
            ui.vertex_count()
        };
        let before = vertices(&hud);
        hud.push_chat(
            vec![Span {
                text: "hello".into(),
                color: rgb(WHITE),
                format: Format::default(),
            }],
            0,
            now,
        );
        assert!(vertices(&hud) > before);
    }

    #[test]
    fn draws_every_screen_without_panicking() {
        let mut ui = Ui::new();
        let mut hud = hud();
        let info = HudInfo {
            fps: 144,
            position: Some((1.0, 64.0, -2.0)),
            health: Some(13.5),
            food: Some(17),
            experience: Some((0.4, 12)),
            survival: true,
            server: Some("127.0.0.1:25570".into()),
            ..HudInfo::default()
        };
        let mut inventory = Inventory::default();
        inventory.select(3);
        inventory.set_slot(HOTBAR_START, Some(mako_world::ItemStack::new(1, 64, 0)));
        inventory.set_slot(
            HOTBAR_START + 1,
            Some(mako_world::ItemStack::new(276, 1, 700)),
        );
        let now = Instant::now();
        hud.push_chat(
            vec![Span {
                text: "hello".into(),
                color: rgb(WHITE),
                format: Format::default(),
            }],
            0,
            now,
        );
        for debug in [false, true] {
            hud.debug = debug;
            hud.account_switch = debug;
            for screen in [
                Screen::Playing,
                Screen::Paused,
                Screen::chat("/help"),
                Screen::ConfirmLink("https://example.com".into()),
                Screen::dead(now),
                Screen::Dead { buttons_at: now },
                Screen::ConfirmDeathQuit,
                Screen::ConfirmAccountSwitch,
            ] {
                hud.screen = screen;
                ui.begin(1280, 720, gui_scale(1280, 720));
                hud.draw(&mut ui, &info, &inventory, now, None, None);
            }
        }
    }
}
