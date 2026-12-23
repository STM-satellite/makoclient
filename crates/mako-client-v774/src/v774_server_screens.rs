//! The screens a server can open on the 1.21.11 client: the sign editor,
//! dialogs, the server links list and the open-link prompt. Books and
//! advancements live in their own modules and plug in the same way.
//!
//! The server only ever gets a say through packets that carry data: nothing a
//! server sends runs on its own. A button, a click or a key from the player is
//! always the trigger, `open_url` always goes through the confirm prompt and
//! only http and https links pass.
//!
//! Layout numbers: the sign board (the standing sign sheet of the jar at 62.5
//! GUI pixels per block), text origin, line spacing and the 90 pixel line limit
//! were measured on real 1.21.11 frames (`1.21.11-shots-books`, scenarios
//! `32_screen_sign` and `34_sign_typed`). The line limit is checked against the
//! font the screen draws with, not a width table.

use std::collections::HashMap;
use std::time::Instant;

use mako_inventory::text_edit::{Clipboard, TextEdit};
use mako_protocol::Error;
use mako_protocol::v774::PlaySender;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::screens::clientbound::{ServerLinkLabel, ServerLinks};
use mako_protocol::v774::screens::serverbound::{CustomClickAction, UpdateSign};
use mako_render::{Ui, Weight, rgb};
use winit::event::MouseButton;
use winit::keyboard::KeyCode;

use crate::clipboard::SystemClipboard;
use crate::text_field::{blink, edit_key};
use crate::v774_book::{BookAction, BookScreen};
use crate::v774_chat::{FlatSpan, draw_tooltip, flatten, wrap_spans};
use crate::v774_chat_events::ClickEvent;
use crate::v774_containers::{ContainerTextures, draw_dim};
use crate::v774_dialog::{
    self as dialog, Action, AfterAction, Body, Button, Dialog, Input, Kind, Value,
};
use crate::v774_options::{draw_button, shadowed};
use crate::v774_server_hud::draw_spans;
use crate::widgets::Rect;

type Lang = HashMap<String, String>;

const TEXT_SIZE: f32 = 8.0;
const LINE: f32 = 9.0;
const WHITE: u32 = 0xffffff;
const GAP: f32 = 4.0;
const BUTTON_H: f32 = 20.0;
/// What a dialog may stack: a button that opens a dialog that opens a dialog...
const MAX_STACK: usize = dialog::MAX_NESTING;

pub const MAX_SIGN_LINE_WIDTH: f32 = 90.0;
/// The line limit of a hanging sign (measured: 10 W of 6 pixels fit, 11 do not).
pub const MAX_HANGING_LINE_WIDTH: f32 = 60.0;
const SIGN_LINES: usize = 4;
const BOARD_W: f32 = 93.75;
const BOARD_H: f32 = 46.875;
const BOARD_TOP: f32 = 66.55;
/// The stick under the board: 2 by 14 model pixels at the board's scale.
const STICK_W: f32 = 7.812_5;
const STICK_H: f32 = 54.687_5;
/// The lighting the real client puts on the sign model, measured (0.988 of the sheet's colour).
const SIGN_LIGHT: u32 = 0xfcfcfc;
const TEXT_ORIGIN: f32 = 90.1;
const TEXT_SCALE: f32 = 0.976_562_5;
const LINE_SPACING: f32 = 10.0;
/// The hanging sign picture: drawn 72 by 72 (16 texels of 4.5), its top at 76 (measured on real frames).
const HANG_SIZE: f32 = 72.0;
const HANG_TOP: f32 = 76.0;
const HANG_TEXT_TOP: f32 = 107.0;
const HANG_LINE_SPACING: f32 = 9.0;

/// Something to put on the wire.
#[derive(Debug, Clone, PartialEq)]
pub enum ScreenSend {
    UpdateSign(UpdateSign),
    Custom(CustomClickAction),
    Command(String),
    Tab(mako_protocol::v774::screens::serverbound::AdvancementTab),
    EditBook(mako_protocol::v774::screens::serverbound::EditBook),
}

impl ScreenSend {
    pub fn deliver(&self, sender: &PlaySender) -> Result<(), Error> {
        match self {
            Self::UpdateSign(p) => sender.send(p),
            Self::Custom(p) => sender.send(p),
            Self::Command(c) => sender.send_command(c),
            Self::Tab(p) => sender.send(p),
            Self::EditBook(p) => sender.send(p),
        }
    }
}

/// What the game does after the screen handled an input.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub send: Vec<ScreenSend>,
    /// The screen closed: the game takes the mouse back.
    pub closed: bool,
    /// Open the chat with this text typed in.
    pub suggest: Option<String>,
}

/// The advance of one character of the default font in GUI pixels, from the
/// glyph widths on the Minecraft Wiki's "Font" page (width plus one pixel of
/// spacing). Good enough to stop a sign line at the vanilla limit.
pub fn approx_char_width(c: char) -> f32 {
    match c {
        'i' | '!' | '.' | ',' | ':' | ';' | '|' | '\'' => 2.0,
        'l' | '`' => 3.0,
        ' ' | 'I' | 't' | '[' | ']' => 4.0,
        'f' | 'k' | '<' | '>' | '(' | ')' | '{' | '}' | '*' => 5.0,
        '@' | '~' => 7.0,
        c if c.is_ascii() => 6.0,
        _ => 8.0,
    }
}

pub fn approx_width(text: &str) -> f32 {
    text.chars().map(approx_char_width).sum()
}

struct SignEditor {
    pos: BlockPos,
    front: bool,
    /// The wood of the sign block, which picks its sheet.
    wood: String,
    /// A hanging sign has its own picture, line spacing and line limit.
    hanging: bool,
    lines: [TextEdit; SIGN_LINES],
    shown: [String; SIGN_LINES],
    row: usize,
    opened: Instant,
    /// Advance of every character the font was asked about (GUI pixels), filled when the screen is
    /// drawn; characters it has not seen yet use the wiki's table until then.
    widths: HashMap<char, f32>,
}

impl SignEditor {
    fn new(
        pos: BlockPos,
        front: bool,
        wood: String,
        hanging: bool,
        text: [String; SIGN_LINES],
        now: Instant,
    ) -> Self {
        let mut lines: [TextEdit; SIGN_LINES] = std::array::from_fn(|_| TextEdit::new(384));
        for (edit, line) in lines.iter_mut().zip(&text) {
            edit.set(line);
        }
        Self {
            pos,
            front,
            wood,
            hanging,
            shown: text,
            lines,
            row: 0,
            opened: now,
            widths: HashMap::new(),
        }
    }

    fn sync(&mut self) {
        self.shown[self.row] = self.lines[self.row].text();
    }

    fn limit(&self) -> f32 {
        if self.hanging {
            MAX_HANGING_LINE_WIDTH
        } else {
            MAX_SIGN_LINE_WIDTH
        }
    }

    fn width_of(&self, text: &str) -> f32 {
        text.chars()
            .map(|c| {
                self.widths
                    .get(&c)
                    .copied()
                    .unwrap_or_else(|| approx_char_width(c))
            })
            .sum()
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let before = self.lines[self.row].text();
            if !self.lines[self.row].insert(c.encode_utf8(&mut [0; 4])) {
                continue;
            }
            if self.width_of(&self.lines[self.row].text()) > self.limit() {
                let edit = &mut self.lines[self.row];
                let cursor = edit.cursor();
                edit.set(&before);
                edit.place_cursor(cursor.saturating_sub(1), false);
            }
        }
        self.sync();
    }

    /// Learns the font's advances for the characters on the sign (and the printable ASCII range the
    /// first time) and cuts a line that is wider than the limit with them.
    fn measure(&mut self, ui: &mut Ui) {
        if self.widths.is_empty() {
            for c in ' '..='~' {
                let width = ui.text_width(c.encode_utf8(&mut [0; 4]), TEXT_SIZE, Weight::Regular);
                self.widths.insert(c, width);
            }
        }
        for row in 0..SIGN_LINES {
            for c in self.shown[row].chars() {
                if let std::collections::hash_map::Entry::Vacant(slot) = self.widths.entry(c) {
                    slot.insert(ui.text_width(
                        c.encode_utf8(&mut [0; 4]),
                        TEXT_SIZE,
                        Weight::Regular,
                    ));
                }
            }
            if self.width_of(&self.shown[row]) > self.limit() {
                let mut text = self.lines[row].text();
                while self.width_of(&text) > self.limit() && text.pop().is_some() {}
                self.lines[row].set(&text);
                self.shown[row] = text;
            }
        }
    }

    fn packet(&self) -> UpdateSign {
        UpdateSign {
            pos: self.pos,
            front: self.front,
            lines: std::array::from_fn(|i| self.lines[i].text()),
        }
    }
}

struct ButtonView {
    label: String,
    tooltip: Vec<Vec<FlatSpan>>,
    width: f32,
    action: Option<Action>,
    rect: Rect,
}

enum InputState {
    Text {
        edit: TextEdit,
        rect: Rect,
        label: Vec<Vec<FlatSpan>>,
    },
    Bool {
        value: bool,
        rect: Rect,
        label: String,
    },
    Choice {
        index: usize,
        rect: Rect,
        label: String,
        shown: Vec<String>,
    },
    Range {
        value: f64,
        rect: Rect,
        label: String,
    },
}

struct DialogScreen {
    dialog: Dialog,
    title: Vec<Vec<FlatSpan>>,
    body: Vec<(Vec<Vec<FlatSpan>>, f32)>,
    inputs: Vec<InputState>,
    buttons: Vec<ButtonView>,
    exit: Option<ButtonView>,
    /// Laid out for this window size.
    laid_out: Option<(f32, f32)>,
    title_y: f32,
    body_y: Vec<f32>,
    focus: Option<usize>,
    dragging: Option<usize>,
    waiting: bool,
    opened: Instant,
    /// Server Links list: pixels scrolled, the warning button beside the title and the title's x.
    scroll: f32,
    icon: Rect,
    title_x: f32,
    scrolls: bool,
    content_h: f32,
    footer_h: f32,
    applied: f32,
    bar_x: f32,
    start: f32,
    bar_drag: Option<(f32, f32)>,
}

struct UrlPrompt {
    url: String,
    /// Close the dialog under it once the link opened.
    then_close: bool,
    /// The pause menu's own links (Give Feedback, Report Bugs): "Open in Browser" instead of Yes
    /// and no warning line, and it ends back in the pause menu.
    trusted: bool,
    /// The prompt came from the Server Links list: Copy to Clipboard ends in the pause menu (oracle
    /// run 50552004375, scenario `links_copy`: the next screen is "Game Menu").
    copy_to_pause: bool,
    buttons: [Rect; 3],
    /// The address wrapped for the screen width it was last drawn at.
    wrapped: (f32, Vec<String>),
}

struct LinkEntry {
    label: String,
    url: String,
}

enum Screen {
    Sign(Box<SignEditor>),
    Book(Box<BookScreen>),
    Dialog(Vec<DialogScreen>),
}

pub struct ServerScreens {
    screen: Option<Screen>,
    prompt: Option<UrlPrompt>,
    /// A link prompt that came from the pause menu ended: the pause menu is shown again.
    reopen_pause: bool,
    /// The "Note about custom screens" over the Server Links list (the warning button), its two
    /// buttons (Disconnect, Back), and whether Disconnect was pressed.
    info: Option<[Rect; 2]>,
    disconnect: bool,
    links: Vec<LinkEntry>,
    clipboard: Option<SystemClipboard>,
}

impl Default for ServerScreens {
    fn default() -> Self {
        Self::new()
    }
}

fn plain_text(spans: &[FlatSpan]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

fn lines_of(tag: &Nbt, lang: &Lang) -> Vec<Vec<FlatSpan>> {
    split_lines(flatten(tag, lang))
}

/// One line per `\n`, no wrapping yet (that needs a `Ui`).
fn split_lines(spans: Vec<FlatSpan>) -> Vec<Vec<FlatSpan>> {
    vec![spans]
}

fn translate<'a>(lang: &'a Lang, key: &str, fallback: &'a str) -> &'a str {
    lang.get(key).map_or(fallback, String::as_str)
}

/// The label a known server link id has in the language file.
pub fn known_link_key(id: i32) -> Option<&'static str> {
    Some(match id {
        0 => "known_server_link.bug_report",
        1 => "known_server_link.community_guidelines",
        2 => "known_server_link.support",
        3 => "known_server_link.status",
        4 => "known_server_link.feedback",
        5 => "known_server_link.community",
        6 => "known_server_link.website",
        7 => "known_server_link.forums",
        8 => "known_server_link.news",
        9 => "known_server_link.announcements",
        _ => return None,
    })
}

fn known_link_fallback(id: i32) -> &'static str {
    match id {
        0 => "Report Server Bug",
        1 => "Community Guidelines",
        2 => "Support",
        3 => "Status",
        4 => "Feedback",
        5 => "Community",
        6 => "Website",
        7 => "Forums",
        8 => "News",
        9 => "Announcements",
        _ => "Link",
    }
}

fn button_view(button: &Button, lang: &Lang) -> ButtonView {
    ButtonView {
        label: plain_text(&flatten(&button.label, lang)),
        tooltip: button
            .tooltip
            .as_ref()
            .map(|t| lines_of(t, lang))
            .unwrap_or_default(),
        width: button.width as f32,
        action: button.action.clone(),
        rect: Rect::new(0.0, 0.0, 0.0, 0.0),
    }
}

impl DialogScreen {
    fn new(dialog: Dialog, links: &[LinkEntry], lang: &Lang, now: Instant) -> Self {
        let title = lines_of(&dialog.title, lang);
        let mut buttons = Vec::new();
        let mut exit = None;
        match &dialog.kind {
            Kind::Notice { action } => buttons.push(button_view(action, lang)),
            Kind::Confirmation { yes, no } => {
                buttons.push(button_view(yes, lang));
                buttons.push(button_view(no, lang));
            }
            Kind::MultiAction {
                actions, exit: e, ..
            } => {
                buttons.extend(actions.iter().map(|b| button_view(b, lang)));
                exit = e.as_ref().map(|b| button_view(b, lang));
            }
            Kind::ServerLinks {
                button_width,
                exit: e,
                ..
            } => {
                buttons.extend(links.iter().map(|l| link_button(l, *button_width)));
                exit = e.as_ref().map(|b| button_view(b, lang));
            }
            Kind::DialogList {
                dialogs,
                button_width,
                exit: e,
                ..
            } => {
                for d in dialogs {
                    let label = dialog::parse(d)
                        .map(|p| p.external_title.unwrap_or(p.title))
                        .map(|t| plain_text(&flatten(&t, lang)))
                        .unwrap_or_default();
                    buttons.push(ButtonView {
                        label,
                        tooltip: Vec::new(),
                        width: *button_width as f32,
                        action: Some(Action::ShowDialog(d.clone())),
                        rect: Rect::new(0.0, 0.0, 0.0, 0.0),
                    });
                }
                exit = e.as_ref().map(|b| button_view(b, lang));
            }
        }
        let inputs = dialog
            .inputs
            .iter()
            .map(|input| input_state(input, lang))
            .collect();
        let body: Vec<_> = dialog
            .body
            .iter()
            .map(|b| match b {
                Body::Plain { contents, width } => (lines_of(contents, lang), *width as f32),
                Body::Item {
                    description,
                    width,
                    id,
                    ..
                } => (
                    description
                        .as_ref()
                        .map(|d| lines_of(d, lang))
                        .unwrap_or_else(|| vec![vec![plain_span(id)]]),
                    (*width as f32).max(DEFAULT_ITEM_TEXT),
                ),
            })
            .collect();
        Self {
            title,
            body_y: vec![0.0; body.len()],
            body,
            inputs,
            buttons,
            exit,
            dialog,
            laid_out: None,
            title_y: 0.0,
            focus: None,
            dragging: None,
            waiting: false,
            opened: now,
            scroll: 0.0,
            icon: Rect::new(0.0, 0.0, 0.0, 0.0),
            title_x: 0.0,
            scrolls: false,
            content_h: 0.0,
            footer_h: AREA_TOP,
            applied: 0.0,
            bar_x: 0.0,
            start: FIT_TOP,
            bar_drag: None,
        }
    }
}

const DEFAULT_ITEM_TEXT: f32 = 200.0;

fn plain_span(text: &str) -> FlatSpan {
    FlatSpan {
        text: text.to_owned(),
        color: WHITE,
        bold: false,
        marks: 0,
        events: None,
    }
}

fn link_button(link: &LinkEntry, width: i32) -> ButtonView {
    ButtonView {
        label: link.label.clone(),
        tooltip: Vec::new(),
        width: width as f32,
        action: Some(Action::OpenUrl(link.url.clone())),
        rect: Rect::new(0.0, 0.0, 0.0, 0.0),
    }
}

fn input_state(input: &Input, lang: &Lang) -> InputState {
    let zero = Rect::new(0.0, 0.0, 0.0, 0.0);
    match input {
        Input::Text {
            label,
            initial,
            max_length,
            label_visible,
            ..
        } => {
            let mut edit = TextEdit::new(*max_length);
            edit.set(initial);
            InputState::Text {
                edit,
                rect: zero,
                label: if *label_visible {
                    lines_of(label, lang)
                } else {
                    Vec::new()
                },
            }
        }
        Input::Boolean { label, initial, .. } => InputState::Bool {
            value: *initial,
            rect: zero,
            label: plain_text(&flatten(label, lang)),
        },
        Input::SingleOption {
            label,
            options,
            initial,
            ..
        } => InputState::Choice {
            index: *initial,
            rect: zero,
            label: plain_text(&flatten(label, lang)),
            shown: options
                .iter()
                .map(|o| match &o.display {
                    Some(d) => plain_text(&flatten(d, lang)),
                    None => o.id.clone(),
                })
                .collect(),
        },
        Input::NumberRange {
            label,
            initial,
            label_format,
            ..
        } => {
            let _ = label_format;
            InputState::Range {
                value: *initial,
                rect: zero,
                label: plain_text(&flatten(label, lang)),
            }
        }
    }
}

impl ServerScreens {
    pub fn new() -> Self {
        Self {
            screen: None,
            prompt: None,
            reopen_pause: false,
            info: None,
            disconnect: false,
            links: Vec::new(),
            clipboard: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.screen.is_some() || self.prompt.is_some()
    }

    /// The pause menu's Give Feedback and Report Bugs: the real client asks first whether to open the
    /// link or copy it (measured: two lines, "Open in Browser", "Copy to Clipboard", "Cancel"), and
    /// Copy and Cancel both lead back to the pause menu.
    /// The pause menu's link prompt ended (Copy, Cancel, Escape or Open): show the pause menu again.
    /// Disconnect on the custom screen note was pressed: the game leaves the server.
    pub fn take_disconnect(&mut self) -> bool {
        std::mem::take(&mut self.disconnect)
    }

    pub fn take_reopen_pause(&mut self) -> bool {
        std::mem::take(&mut self.reopen_pause)
    }

    pub fn open_link_prompt(&mut self, url: &str) -> bool {
        if !crate::links::is_allowed(url) {
            return false;
        }
        self.screen = None;
        self.prompt = Some(UrlPrompt {
            url: url.to_owned(),
            then_close: false,
            trusted: true,
            copy_to_pause: false,
            buttons: [Rect::new(0.0, 0.0, 0.0, 0.0); 3],
            wrapped: (0.0, Vec::new()),
        });
        true
    }

    pub fn has_links(&self) -> bool {
        !self.links.is_empty()
    }

    /// The labels of the links, as the pause menu's Server Links screen shows them.
    pub fn link_labels(&self) -> Vec<&str> {
        self.links.iter().map(|l| l.label.as_str()).collect()
    }

    /// A dialog or a link prompt is open: the world behind it is blurred like behind the pause menu.
    pub fn wants_blur(&self) -> bool {
        self.prompt.is_some() || matches!(self.screen, Some(Screen::Dialog(_)))
    }

    pub fn takes_wheel(&self) -> bool {
        matches!(&self.screen, Some(Screen::Dialog(_)))
    }

    /// Mouse wheel over a dialog: 10 px a notch, the Server Links list too.
    pub fn scroll(&mut self, notches: i32, size: (f32, f32)) {
        if self.prompt.is_some() || self.info.is_some() {
            return;
        }
        if let Some(Screen::Dialog(stack)) = &mut self.screen
            && let Some(top) = stack.last_mut()
        {
            if matches!(top.dialog.kind, Kind::ServerLinks { .. }) {
                top.scroll -= notches as f32 * WHEEL_STEP;
                place_links(top, size);
            } else {
                top.scroll -= notches as f32 * WHEEL_STEP;
                place_scroll(top);
            }
        }
    }

    /// Server Links: the known label ids and custom labels, translated once.
    pub fn set_links(&mut self, packet: &ServerLinks, lang: &Lang) {
        self.links = packet
            .links
            .iter()
            .map(|link| LinkEntry {
                label: match &link.label {
                    ServerLinkLabel::Known(id) => translate(
                        lang,
                        known_link_key(*id).unwrap_or(""),
                        known_link_fallback(*id),
                    )
                    .to_owned(),
                    ServerLinkLabel::Custom(tag) => plain_text(&flatten(tag, lang)),
                },
                url: link.url.clone(),
            })
            .collect();
    }

    /// Open Sign Editor. `text` is what the sign shows now (see `sign_text`).
    pub fn open_sign(
        &mut self,
        pos: BlockPos,
        front: bool,
        wood: &str,
        hanging: bool,
        text: [String; SIGN_LINES],
        now: Instant,
    ) {
        self.screen = Some(Screen::Sign(Box::new(SignEditor::new(
            pos,
            front,
            wood.to_owned(),
            hanging,
            text,
            now,
        ))));
        self.prompt = None;
    }

    /// Open Book: the pages of the written book in the player's hand.
    pub fn open_book(&mut self, pages: &[Nbt], lang: &Lang, now: Instant) {
        self.screen = Some(Screen::Book(Box::new(BookScreen::written(
            pages, lang, now,
        ))));
        self.prompt = None;
    }

    /// A book and quill used: `slot` is the hotbar slot, or 40 for the off hand.
    pub fn open_edit_book(&mut self, pages: Vec<String>, slot: i32, author: &str, now: Instant) {
        let mut book = BookScreen::editable(pages, slot, now);
        book.set_author(author);
        self.screen = Some(Screen::Book(Box::new(book)));
        self.prompt = None;
    }

    fn book_action(&mut self, action: BookAction, lang: &Lang, now: Instant, out: &mut Outcome) {
        match action {
            BookAction::None => {}
            BookAction::Close => {
                self.screen = None;
                out.closed = true;
            }
            BookAction::Edit(packet) => {
                out.send.push(ScreenSend::EditBook(packet));
                self.screen = None;
                out.closed = true;
            }
            BookAction::Click(click) => match click {
                ClickEvent::RunCommand(command) => {
                    let command = command.trim_start_matches('/').to_owned();
                    if !command.is_empty() && !command.chars().any(char::is_control) {
                        out.send.push(ScreenSend::Command(command));
                    }
                    self.screen = None;
                    out.closed = true;
                }
                ClickEvent::SuggestCommand(text) => {
                    out.suggest = Some(text);
                    self.screen = None;
                    out.closed = true;
                }
                ClickEvent::CopyToClipboard(text) => self.clipboard().set(&text),
                ClickEvent::OpenUrl(url) => {
                    self.run_action(Action::OpenUrl(url), lang, now, out, false);
                }
                ClickEvent::ChangePage(_) | ClickEvent::OpenFile(_) => {}
            },
        }
    }

    /// Show Dialog with the dialog's NBT. A dialog we cannot read is dropped.
    pub fn show_dialog(&mut self, tag: &Nbt, lang: &Lang, now: Instant) -> bool {
        let Some(parsed) = dialog::parse(tag) else {
            log::warn!("a server sent a dialog this client cannot show");
            return false;
        };
        self.screen = Some(Screen::Dialog(vec![DialogScreen::new(
            parsed,
            &self.links,
            lang,
            now,
        )]));
        self.prompt = None;
        true
    }

    /// The pause menu's Server Links button.
    pub fn open_links(&mut self, lang: &Lang, now: Instant) {
        let kind = Kind::ServerLinks {
            columns: 2,
            button_width: dialog::DEFAULT_BUTTON_WIDTH,
            exit: Some(Button {
                label: Nbt::Compound(vec![("translate".into(), Nbt::String("gui.back".into()))]),
                tooltip: None,
                width: 200,
                action: None,
            }),
        };
        let screen = Dialog {
            title: Nbt::Compound(vec![(
                "translate".into(),
                Nbt::String("menu.server_links.title".into()),
            )]),
            external_title: None,
            body: Vec::new(),
            inputs: Vec::new(),
            can_close_with_escape: true,
            after_action: AfterAction::Close,
            kind,
        };
        self.screen = Some(Screen::Dialog(vec![DialogScreen::new(
            screen,
            &self.links,
            lang,
            now,
        )]));
    }

    /// Clear Dialog, or the connection ended.
    pub fn close(&mut self) -> bool {
        self.prompt = None;
        self.screen.take().is_some()
    }

    pub fn close_dialog_only(&mut self) -> bool {
        if matches!(self.screen, Some(Screen::Dialog(_))) {
            return self.close();
        }
        false
    }

    fn clipboard(&mut self) -> &mut SystemClipboard {
        self.clipboard.get_or_insert_with(SystemClipboard::new)
    }

    // ---- input ----

    pub fn key(
        &mut self,
        code: KeyCode,
        text: Option<&str>,
        ctrl: bool,
        shift: bool,
        lang: &Lang,
        now: Instant,
    ) -> Outcome {
        let _ = now;
        if self.info.is_some() {
            if code == KeyCode::Escape {
                self.info = None;
            }
            return Outcome::default();
        }
        if let Some(prompt) = &self.prompt {
            if code == KeyCode::Escape {
                self.reopen_pause = prompt.trusted;
                self.prompt = None;
            }
            return Outcome::default();
        }
        let mut out = Outcome::default();
        match &mut self.screen {
            None => {}
            Some(Screen::Sign(sign)) => match code {
                KeyCode::Escape => {
                    out.send.push(ScreenSend::UpdateSign(sign.packet()));
                    self.screen = None;
                    out.closed = true;
                }
                KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::ArrowDown => {
                    sign.row = (sign.row + 1) % SIGN_LINES;
                }
                KeyCode::ArrowUp => sign.row = (sign.row + SIGN_LINES - 1) % SIGN_LINES,
                _ => {
                    let mut clip = self.clipboard.take().unwrap_or_else(SystemClipboard::new);
                    let Some(Screen::Sign(sign)) = &mut self.screen else {
                        return out;
                    };
                    if code == KeyCode::Backspace {
                        sign.lines[sign.row].backspace(ctrl);
                        sign.sync();
                    } else if let Some(key) = edit_key(code, ctrl) {
                        sign.lines[sign.row].apply(key, ctrl, shift, &mut clip);
                        sign.sync();
                    } else if !ctrl && let Some(t) = text {
                        sign.type_text(t);
                    }
                    self.clipboard = Some(clip);
                }
            },
            Some(Screen::Book(book)) => {
                if ctrl && code == KeyCode::KeyV && book.is_editing() {
                    let pasted = self.clipboard().get();
                    if let (Some(text), Some(Screen::Book(book))) = (pasted, &mut self.screen) {
                        book.paste(&text);
                    }
                    return out;
                }
                let action = book.key(code, text, ctrl);
                self.book_action(action, lang, now, &mut out);
            }
            Some(Screen::Dialog(stack)) => {
                let Some(top) = stack.last_mut() else {
                    return out;
                };
                if let Some(index) = top.focus
                    && code != KeyCode::Escape
                    && code != KeyCode::Tab
                    && let Some(InputState::Text { edit, .. }) = top.inputs.get_mut(index)
                {
                    let mut clip = self.clipboard.take().unwrap_or_else(SystemClipboard::new);
                    if code == KeyCode::Backspace {
                        edit.backspace(ctrl);
                    } else if let Some(key) = edit_key(code, ctrl) {
                        edit.apply(key, ctrl, shift, &mut clip);
                    } else if !ctrl && let Some(t) = text {
                        edit.insert(t);
                    }
                    self.clipboard = Some(clip);
                    return out;
                }
                if code == KeyCode::Tab && !top.inputs.is_empty() {
                    let texts: Vec<usize> = top
                        .inputs
                        .iter()
                        .enumerate()
                        .filter(|(_, i)| matches!(i, InputState::Text { .. }))
                        .map(|(n, _)| n)
                        .collect();
                    top.focus = texts
                        .iter()
                        .position(|n| Some(*n) == top.focus)
                        .map(|p| texts[(p + 1) % texts.len()])
                        .or_else(|| texts.first().copied());
                    if let Some(index) = top.focus {
                        reveal_input(top, index);
                    }
                    return out;
                }
                if code == KeyCode::Escape && top.dialog.can_close_with_escape {
                    let action = escape_action(top);
                    self.run_escape(action, lang, now, &mut out);
                }
            }
        }
        out
    }

    fn run_escape(&mut self, action: Option<Action>, lang: &Lang, now: Instant, out: &mut Outcome) {
        if let Some(action) = action {
            self.run_action(action, lang, now, out, false);
        }
        self.pop(out);
    }

    /// Drops the top dialog; the game gets `closed` when none is left.
    fn pop(&mut self, out: &mut Outcome) {
        if let Some(Screen::Dialog(stack)) = &mut self.screen {
            stack.pop();
            if stack.is_empty() {
                self.screen = None;
                out.closed = true;
            }
        }
    }

    pub fn press(
        &mut self,
        button: MouseButton,
        cursor: (f32, f32),
        size: (f32, f32),
        lang: &Lang,
        now: Instant,
    ) -> Outcome {
        let mut out = Outcome::default();
        if let Some(buttons) = self.info {
            if button == MouseButton::Left {
                if buttons[0].contains(cursor) {
                    self.disconnect = true;
                    self.info = None;
                } else if buttons[1].contains(cursor) {
                    self.info = None;
                }
            }
            return out;
        }
        if let Some(Screen::Dialog(stack)) = &self.screen
            && button == MouseButton::Left
            && self.prompt.is_none()
            && let Some(top) = stack.last()
            && matches!(top.dialog.kind, Kind::ServerLinks { .. })
            && top.icon.contains(cursor)
        {
            self.info = Some([Rect::new(0.0, 0.0, 0.0, 0.0); 2]);
            return out;
        }
        if let Some(prompt) = &self.prompt {
            if button != MouseButton::Left {
                return out;
            }
            let hit = prompt.buttons.iter().position(|r| r.contains(cursor));
            let url = prompt.url.clone();
            let then_close = prompt.then_close;
            let trusted = prompt.trusted;
            let copy_to_pause = prompt.copy_to_pause;
            match hit {
                Some(0) => {
                    if let Err(error) = crate::links::open(&url) {
                        log::warn!("cannot open {}: {error}", mako_auth::redact(&url));
                    }
                    self.prompt = None;
                    self.reopen_pause = trusted;
                    if then_close {
                        self.pop(&mut out);
                    }
                }
                Some(1) => {
                    self.clipboard().set(&url);
                    if trusted || copy_to_pause {
                        self.prompt = None;
                        self.reopen_pause = true;
                        if copy_to_pause {
                            self.screen = None;
                        }
                    }
                }
                Some(_) => {
                    self.prompt = None;
                    self.reopen_pause = trusted;
                }
                None => {}
            }
            return out;
        }
        if let Some(Screen::Book(book)) = &mut self.screen {
            if button == MouseButton::Left {
                let action = book.press(cursor, size);
                self.book_action(action, lang, now, &mut out);
            }
            return out;
        }
        let Some(Screen::Dialog(stack)) = &mut self.screen else {
            return out;
        };
        let Some(top) = stack.last_mut() else {
            return out;
        };
        if top.waiting {
            return out;
        }
        top.focus = None;
        if button == MouseButton::Left
            && let Some(track) = bar_track(top)
            && track.contains(cursor)
        {
            if let Some(thumb) = bar_thumb(top) {
                let on_thumb = thumb.contains(cursor);
                let grab = if on_thumb {
                    cursor.1
                } else {
                    thumb.y + thumb.h / 2.0
                };
                top.bar_drag = Some((grab, top.scroll));
                if !on_thumb {
                    drag_bar(top, cursor.1);
                }
            }
            return out;
        }
        let visible = content_visible(top, cursor);
        let mut action = None;
        let mut close_after = false;
        for (index, input) in top.inputs.iter_mut().enumerate() {
            if !visible {
                break;
            }
            match input {
                InputState::Text { rect, .. } if rect.contains(cursor) => {
                    top.focus = Some(index);
                }
                InputState::Bool { value, rect, .. } if rect.contains(cursor) => {
                    *value = !*value;
                }
                InputState::Choice {
                    index: chosen,
                    rect,
                    shown,
                    ..
                } if rect.contains(cursor) && !shown.is_empty() => {
                    *chosen = if button == MouseButton::Right {
                        (*chosen + shown.len() - 1) % shown.len()
                    } else {
                        (*chosen + 1) % shown.len()
                    };
                }
                InputState::Range { rect, .. } if rect.contains(cursor) => {
                    top.dragging = Some(index);
                }
                _ => {}
            }
        }
        if let Some(index) = top.dragging {
            set_range(top, index, cursor.0);
        }
        if let Some(index) = top.focus {
            reveal_input(top, index);
        }
        let in_list = if matches!(top.dialog.kind, Kind::ServerLinks { .. }) {
            links_area(size).contains(cursor)
        } else {
            visible || footer_kind(top)
        };
        if button == MouseButton::Left {
            let hit = top
                .buttons
                .iter()
                .position(|b| in_list && b.rect.contains(cursor))
                .map(|i| top.buttons[i].action.clone())
                .or_else(|| {
                    top.exit
                        .as_ref()
                        .filter(|b| b.rect.contains(cursor))
                        .map(|b| b.action.clone())
                });
            if let Some(found) = hit {
                action = found;
                close_after = true;
            }
        }
        if close_after {
            match action {
                Some(action) => self.run_action(action, lang, now, &mut out, true),
                None => self.after(&mut out, false),
            }
        }
        out
    }

    pub fn drag(&mut self, cursor: (f32, f32)) {
        if let Some(Screen::Dialog(stack)) = &mut self.screen
            && let Some(top) = stack.last_mut()
        {
            if top.bar_drag.is_some() {
                drag_bar(top, cursor.1);
            } else if let Some(index) = top.dragging {
                set_range(top, index, cursor.0);
            }
        }
    }

    pub fn release(&mut self) {
        if let Some(Screen::Dialog(stack)) = &mut self.screen
            && let Some(top) = stack.last_mut()
        {
            top.dragging = None;
            top.bar_drag = None;
        }
    }

    /// What `after_action` asks for once a button ran its action.
    fn after(&mut self, out: &mut Outcome, replaced: bool) {
        if replaced {
            return;
        }
        let Some(Screen::Dialog(stack)) = &mut self.screen else {
            return;
        };
        let Some(top) = stack.last_mut() else {
            return;
        };
        match top.dialog.after_action {
            AfterAction::Close => {
                // A dialog opened from another returns to it; the last one closes the screen.
                self.pop(out);
            }
            AfterAction::None => {}
            AfterAction::WaitForResponse => top.waiting = true,
        }
    }

    fn input_values(&self) -> Vec<(String, Value)> {
        let Some(Screen::Dialog(stack)) = &self.screen else {
            return Vec::new();
        };
        let Some(top) = stack.last() else {
            return Vec::new();
        };
        top.dialog
            .inputs
            .iter()
            .zip(&top.inputs)
            .map(|(input, state)| {
                let value = match state {
                    InputState::Text { edit, .. } => Value::Text(edit.text()),
                    InputState::Bool { value, .. } => Value::Bool(*value),
                    InputState::Choice { index, .. } => Value::Option(*index),
                    InputState::Range { value, .. } => Value::Number(*value),
                };
                (input.key().to_owned(), value)
            })
            .collect()
    }

    fn run_action(
        &mut self,
        action: Action,
        lang: &Lang,
        now: Instant,
        out: &mut Outcome,
        apply_after: bool,
    ) {
        let mut replaced = false;
        match action {
            Action::RunCommand(command) => {
                let command = command.trim_start_matches('/').to_owned();
                if !command.is_empty() && !command.chars().any(char::is_control) {
                    out.send.push(ScreenSend::Command(command));
                }
            }
            Action::SuggestCommand(text) => out.suggest = Some(text),
            Action::CopyToClipboard(text) => self.clipboard().set(&text),
            Action::OpenUrl(url) => {
                if crate::links::is_allowed(&url) {
                    let from_links = matches!(&self.screen, Some(Screen::Dialog(stack))
                        if stack.last().is_some_and(|d| matches!(d.dialog.kind, Kind::ServerLinks { .. })));
                    self.prompt = Some(UrlPrompt {
                        url,
                        trusted: false,
                        copy_to_pause: from_links,
                        then_close: apply_after,
                        buttons: [Rect::new(0.0, 0.0, 0.0, 0.0); 3],
                        wrapped: (0.0, Vec::new()),
                    });
                    return;
                }
                log::warn!("a dialog tried to open a link that is not http or https");
            }
            Action::Custom { id, payload } => {
                out.send
                    .push(ScreenSend::Custom(CustomClickAction { id, payload }));
            }
            Action::DynamicRunCommand(template) => {
                let values = self.input_values();
                let lookup = |key: &str| value_for(&self.screen_inputs(), &values, key);
                if let Some(command) = dialog::substitute(&template, &lookup) {
                    let command = command.trim_start_matches('/').to_owned();
                    if !command.is_empty() {
                        out.send.push(ScreenSend::Command(command));
                    }
                }
            }
            Action::DynamicCustom { id, additions } => {
                let values = self.input_values();
                let inputs = self.screen_inputs();
                let pairs: Vec<(String, Nbt)> = values
                    .iter()
                    .filter_map(|(key, value)| {
                        let input = inputs.iter().find(|i| i.key() == key)?;
                        Some((key.clone(), value_nbt(input, value)))
                    })
                    .collect();
                out.send.push(ScreenSend::Custom(CustomClickAction {
                    id,
                    payload: Some(dialog::custom_payload(additions.as_ref(), &pairs)),
                }));
            }
            Action::ShowDialog(tag) => {
                if let Some(parsed) = dialog::parse(&tag)
                    && let Some(Screen::Dialog(stack)) = &mut self.screen
                    && stack.len() < MAX_STACK
                {
                    stack.push(DialogScreen::new(parsed, &self.links, lang, now));
                    replaced = true;
                }
            }
            Action::ChangePage(_) => {}
        }
        if apply_after {
            self.after(out, replaced);
        }
    }

    fn screen_inputs(&self) -> Vec<Input> {
        match &self.screen {
            Some(Screen::Dialog(stack)) => stack
                .last()
                .map(|d| d.dialog.inputs.clone())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    // ---- drawing ----

    /// Whether a sign or a book is open: the screens here that darken the world under a window.
    pub fn dims_world(&self) -> bool {
        matches!(self.screen, Some(Screen::Sign(_) | Screen::Book(_)))
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        cursor: (f32, f32),
        lang: &Lang,
        now: Instant,
        textures: &ContainerTextures,
    ) {
        let size = ui.size();
        let asking = self.prompt.is_some() || self.info.is_some();
        match &mut self.screen {
            None => {}
            Some(Screen::Sign(sign)) => draw_sign(ui, sign, size, lang, now, cursor, textures),
            Some(Screen::Book(book)) => book.draw(ui, cursor, lang, now, textures),
            Some(Screen::Dialog(stack)) => {
                // The real confirm screen replaces the links list instead of covering it.
                if let Some(top) = stack.last_mut()
                    && !(asking && matches!(top.dialog.kind, Kind::ServerLinks { .. }))
                {
                    draw_dialog(ui, top, size, cursor, now);
                }
            }
        }
        if let Some(prompt) = &mut self.prompt {
            draw_prompt(ui, prompt, size, cursor, lang);
        } else if let Some(buttons) = &mut self.info {
            draw_info(ui, buttons, size, cursor, lang);
        } else if let Some(Screen::Dialog(stack)) = &self.screen
            && let Some(top) = stack.last()
            && matches!(top.dialog.kind, Kind::ServerLinks { .. })
            && top.icon.contains(cursor)
        {
            // The warning button's tooltip (measured on the real client, oracle run 50527630411).
            let text = translate(
                lang,
                "menu.custom_screen_info.tooltip",
                "This is a custom screen. Click here to learn more.",
            );
            draw_tooltip(ui, &[vec![plain_span(text)]], cursor);
        }
    }
}

fn escape_action(top: &DialogScreen) -> Option<Action> {
    match &top.dialog.kind {
        Kind::Notice { action } => action.action.clone(),
        Kind::Confirmation { no, .. } => no.action.clone(),
        Kind::MultiAction { exit, .. }
        | Kind::ServerLinks { exit, .. }
        | Kind::DialogList { exit, .. } => exit.as_ref().and_then(|b| b.action.clone()),
    }
}

fn value_for(inputs: &[Input], values: &[(String, Value)], key: &str) -> Option<String> {
    let (_, value) = values.iter().find(|(k, _)| k == key)?;
    let input = inputs.iter().find(|i| i.key() == key)?;
    Some(dialog::value_text(input, value))
}

fn value_nbt(input: &Input, value: &Value) -> Nbt {
    match (input, value) {
        (_, Value::Text(t)) => Nbt::String(t.clone()),
        (Input::Boolean { .. }, Value::Bool(b)) => Nbt::Byte(i8::from(*b)),
        (_, Value::Bool(b)) => Nbt::Byte(i8::from(*b)),
        (Input::SingleOption { options, .. }, Value::Option(i)) => {
            Nbt::String(options.get(*i).map(|o| o.id.clone()).unwrap_or_default())
        }
        (_, Value::Option(i)) => Nbt::Int(*i as i32),
        (_, Value::Number(n)) => Nbt::Float(*n as f32),
    }
}

fn set_range(top: &mut DialogScreen, index: usize, x: f32) {
    let (
        Some(Input::NumberRange {
            start, end, step, ..
        }),
        Some(InputState::Range { value, rect, .. }),
    ) = (top.dialog.inputs.get(index), top.inputs.get_mut(index))
    else {
        return;
    };
    let fraction = f64::from(((x - rect.x) / rect.w.max(1.0)).clamp(0.0, 1.0));
    *value = dialog::snap(start + (end - start) * fraction, *start, *end, *step);
}

/// The four lines a sign's block entity data holds for one side.
pub fn sign_text(data: Option<&Nbt>, front: bool) -> [String; SIGN_LINES] {
    let side = if front { "front_text" } else { "back_text" };
    let mut out: [String; SIGN_LINES] = Default::default();
    if let Some(Nbt::List(messages)) = data
        .and_then(|d| d.get(side))
        .and_then(|s| s.get("messages"))
    {
        for (slot, message) in out.iter_mut().zip(messages) {
            *slot = message_text(message);
        }
    }
    out
}

/// A sign line from a Block Entity Data message: a string or a text component.
fn message_text(tag: &Nbt) -> String {
    match tag {
        Nbt::String(s) if s.starts_with('"') || s.starts_with('{') => {
            // The block entity NBT keeps JSON text for messages written by older servers.
            serde_json_text(s)
        }
        other => other.plain_text(),
    }
}

fn serde_json_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return inner.replace("\\\"", "\"").replace("\\\\", "\\");
    }
    String::new()
}

fn draw_sign(
    ui: &mut Ui,
    sign: &mut SignEditor,
    (w, h): (f32, f32),
    lang: &Lang,
    now: Instant,
    cursor: (f32, f32),
    textures: &ContainerTextures,
) {
    sign.measure(ui);
    draw_dim(ui);
    let cx = (w / 2.0).floor();
    if sign.hanging {
        draw_hanging_sign(ui, sign, (w, h), lang, now, cursor, textures);
        return;
    }
    let title = translate(lang, "sign.edit", "Edit Sign Message");
    let tw = ui.text_width(title, TEXT_SIZE, Weight::Regular);
    shadowed(ui, (cx - tw / 2.0).floor(), 40.0, title, WHITE);
    // The standing sign of the sheet in the jar: the board's front face and the stick's.
    match textures.sign_sheet(&sign.wood) {
        Some([u, v, _, _]) => {
            ui.sprite(
                cx - BOARD_W / 2.0,
                BOARD_TOP,
                BOARD_W,
                BOARD_H,
                [u + 2.0, v + 2.0, 24.0, 12.0],
                rgb(SIGN_LIGHT),
            );
            ui.sprite(
                cx - STICK_W / 2.0,
                BOARD_TOP + BOARD_H,
                STICK_W,
                STICK_H,
                [u + 2.0, v + 16.0, 2.0, 14.0],
                rgb(SIGN_LIGHT),
            );
        }
        None => ui.rect(
            cx - BOARD_W / 2.0,
            BOARD_TOP,
            BOARD_W,
            BOARD_H,
            rgb(0xb8945f),
            0.0,
        ),
    }
    let first = TEXT_ORIGIN - LINE_SPACING * SIGN_LINES as f32 / 2.0;
    let caret = blink(now.saturating_duration_since(sign.opened).as_millis());
    let start = ui.vertex_count();
    for (row, text) in sign.shown.iter().enumerate() {
        let y = first + row as f32 * LINE_SPACING;
        let width = ui.text_width(text, TEXT_SIZE, Weight::Regular);
        let x = cx + 0.5 - (width / 2.0).floor();
        ui.text(x, y, text, TEXT_SIZE, Weight::Regular, rgb(0));
        if row == sign.row && caret {
            let at = sign.lines[row].cursor();
            if at >= text.chars().count() {
                ui.text(x + width, y, "_", TEXT_SIZE, Weight::Regular, rgb(0));
            } else {
                let before: String = text.chars().take(at).collect();
                let bx = x + ui.text_width(&before, TEXT_SIZE, Weight::Regular);
                ui.rect(bx, y - 1.0, 1.0, LINE, rgb(0), 0.0);
            }
        }
    }
    ui.scale_since(start, (cx, TEXT_ORIGIN), (TEXT_SCALE, TEXT_SCALE));
    let done = sign_done_button((w, h));
    let label = translate(lang, "gui.done", "Done");
    draw_button(ui, done, label, true, done.contains(cursor), WHITE);
}

/// The hanging sign editor: the jar's 16 by 16 picture (beam, chains, board) at 4.5 GUI pixels a texel, the
/// lines 9 pixels apart.
fn draw_hanging_sign(
    ui: &mut Ui,
    sign: &mut SignEditor,
    (w, h): (f32, f32),
    lang: &Lang,
    now: Instant,
    cursor: (f32, f32),
    textures: &ContainerTextures,
) {
    let cx = (w / 2.0).floor();
    let title = translate(lang, "hanging_sign.edit", "Edit Hanging Sign Message");
    let tw = ui.text_width(title, TEXT_SIZE, Weight::Regular);
    shadowed(ui, (cx - tw / 2.0).floor(), 40.0, title, WHITE);
    match textures.hanging_sign_sheet(&sign.wood) {
        Some([u, v, uw, vh]) => ui.sprite(
            cx - HANG_SIZE / 2.0,
            HANG_TOP,
            HANG_SIZE,
            HANG_SIZE,
            [u, v, uw, vh],
            rgb(WHITE),
        ),
        None => ui.rect(
            cx - HANG_SIZE * 7.0 / 16.0,
            HANG_TOP + HANG_SIZE * 6.0 / 16.0,
            HANG_SIZE * 14.0 / 16.0,
            HANG_SIZE * 10.0 / 16.0,
            rgb(0xb8945f),
            0.0,
        ),
    }
    let caret = blink(now.saturating_duration_since(sign.opened).as_millis());
    for (row, text) in sign.shown.iter().enumerate() {
        let y = HANG_TEXT_TOP + row as f32 * HANG_LINE_SPACING;
        let width = ui.text_width(text, TEXT_SIZE, Weight::Regular);
        let x = cx + 0.5 - (width / 2.0).floor();
        ui.text(x, y, text, TEXT_SIZE, Weight::Regular, rgb(0));
        if row == sign.row && caret {
            let at = sign.lines[row].cursor();
            if at >= text.chars().count() {
                ui.text(x + width, y, "_", TEXT_SIZE, Weight::Regular, rgb(0));
            } else {
                let before: String = text.chars().take(at).collect();
                let bx = x + ui.text_width(&before, TEXT_SIZE, Weight::Regular);
                ui.rect(bx, y - 1.0, 1.0, LINE, rgb(0), 0.0);
            }
        }
    }
    let done = sign_done_button((w, h));
    let label = translate(lang, "gui.done", "Done");
    draw_button(ui, done, label, true, done.contains(cursor), WHITE);
}

pub fn sign_done_button((w, h): (f32, f32)) -> Rect {
    Rect::new((w / 2.0).floor() - 100.0, h - 36.0, 200.0, BUTTON_H)
}

/// Lays the dialog out for a window: wraps the text, places every widget in one centred column.
fn layout(ui: &mut Ui, d: &mut DialogScreen, (w, h): (f32, f32)) {
    if matches!(d.dialog.kind, Kind::ServerLinks { .. }) {
        layout_links(ui, d, (w, h));
        return;
    }
    // Measured on the real 1.21.11 client (oracle run 50612411833, scenarios 31-38, 427 x 240
    // GUI): the title and the 20 square warning button as one row at y 13 and 7; the content
    // from y 63 (text 4 lower) when it fits, 10 apart, paragraphs 18 apart, the first widget 14
    // under the last body line; check boxes 17 high with the label 4 lower, other widgets 20
    // high, a text field's label 14 above its box; action buttons 150 wide 2 apart in rows 22
    // apart; the footer button(s) 150 wide at y 214, 8 apart.
    let cx = (w / 2.0).floor();
    let wrap = |ui: &mut Ui, lines: &[Vec<FlatSpan>], width: f32| -> Vec<Vec<FlatSpan>> {
        lines
            .iter()
            .flat_map(|l| wrap_spans(ui, l, width))
            .collect()
    };
    // The title stays one row, as the real client draws it.
    let tw = d
        .title
        .first()
        .map_or(0.0, |line| crate::v774_chat::spans_width(ui, line));
    d.title.truncate(1);
    let row = tw + 10.0 + BUTTON_H;
    d.title_x = ((w - row) / 2.0).floor();
    d.title_y = 13.0;
    d.icon = Rect::new(d.title_x + tw + 10.0, 7.0, BUTTON_H, BUTTON_H);
    let footer_y = h - 26.0;
    let in_footer = matches!(
        d.dialog.kind,
        Kind::Confirmation { .. } | Kind::Notice { .. }
    );
    let top = 63.0f32;
    let mut y = top;
    for (i, (lines, width)) in d.body.iter_mut().enumerate() {
        *lines = wrap(ui, lines, *width - 8.0);
        // The space a line breaks at takes no part in centring it.
        for span in lines.iter_mut().filter_map(|line| line.last_mut()) {
            span.text.truncate(span.text.trim_end().len());
        }
        d.body_y[i] = y + 4.0;
        y += lines.len() as f32 * LINE + 4.0 + 14.0;
    }
    for input in &mut d.inputs {
        match input {
            InputState::Text { rect, label, .. } => {
                *label = wrap(ui, label, 300.0);
                y += label.len() as f32 * LINE + 4.0;
                *rect = Rect::new(cx - 100.0, y, 200.0, BUTTON_H);
                y += BUTTON_H + 10.0;
            }
            InputState::Bool { rect, label, .. } => {
                // The box and its label are one widget, centred like the others.
                let width = 17.0 + 4.0 + ui.text_width(label, TEXT_SIZE, Weight::Regular);
                *rect = Rect::new((cx - width / 2.0).floor(), y, width, 17.0);
                y += 17.0 + 10.0;
            }
            InputState::Choice { rect, .. } | InputState::Range { rect, .. } => {
                *rect = Rect::new(cx - 100.0, y, 200.0, BUTTON_H);
                y += BUTTON_H + 10.0;
            }
        }
    }
    if in_footer {
        let count = d.buttons.len() as f32;
        let total: f32 =
            d.buttons.iter().map(|b| b.width).sum::<f32>() + 8.0 * (count - 1.0).max(0.0);
        let mut x = cx - total / 2.0;
        for b in &mut d.buttons {
            b.rect = Rect::new(x, footer_y, b.width, BUTTON_H);
            x += b.width + 8.0;
        }
    } else {
        let columns = match &d.dialog.kind {
            Kind::MultiAction { columns, .. }
            | Kind::ServerLinks { columns, .. }
            | Kind::DialogList { columns, .. } => *columns,
            _ => 1,
        };
        let count = d.buttons.len();
        let mut index = 0;
        while index < count {
            let take = columns.min(count - index);
            let widths: f32 = d.buttons[index..index + take]
                .iter()
                .map(|b| b.width)
                .sum::<f32>()
                + 2.0 * (take as f32 - 1.0);
            let mut x = cx - widths / 2.0;
            for b in &mut d.buttons[index..index + take] {
                b.rect = Rect::new(x, y, b.width, BUTTON_H);
                x += b.width + 2.0;
            }
            y += BUTTON_H + 2.0;
            index += take;
        }
    }
    if let Some(exit) = &mut d.exit {
        exit.rect = Rect::new(cx - exit.width / 2.0, footer_y, exit.width, BUTTON_H);
    }
    let mut right = d
        .body
        .iter()
        .map(|(_, width)| cx + width / 2.0)
        .fold(cx, f32::max);
    if !d.inputs.is_empty() {
        right = right.max(cx + 100.0);
    }
    if !in_footer {
        right = d
            .buttons
            .iter()
            .map(|b| b.rect.x + b.rect.w)
            .fold(right, f32::max);
    }
    d.bar_x = right + 4.0;
    // The column ends at its last item: the 10 below a widget, or the 2 below a button row.
    let grid = !in_footer && !d.buttons.is_empty();
    d.content_h = y - FIT_TOP - if grid { 2.0 } else { 10.0 };
    // A grid dialog without an exit button has a footer 5 high.
    d.footer_h = if in_footer || d.exit.is_some() {
        AREA_TOP
    } else {
        5.0
    };
    let room = h - AREA_TOP - d.footer_h;
    d.scrolls = d.content_h > room;
    d.start = (h - d.footer_h - d.content_h.min(room)).min(FIT_TOP);
    d.applied = 0.0;
    d.laid_out = Some((w, h));
    place_scroll(d);
}

/// The header and footer of a dialog are 33 high and its column starts at y 63 unless it does
/// not fit between them (real frames, oracle run 50908762194: 14 body lines start at 63, 16 at
/// 55, 18 at 37, and from 19 on it starts at 33 and scrolls).
const AREA_TOP: f32 = 33.0;
const FIT_TOP: f32 = 63.0;
const WHEEL_STEP: f32 = 10.0;
const BAR_W: f32 = 6.0;

fn dialog_area(d: &DialogScreen, (w, h): (f32, f32)) -> Rect {
    Rect::new(0.0, AREA_TOP, w, h - AREA_TOP - d.footer_h)
}

fn scroll_max(d: &DialogScreen) -> f32 {
    let Some(size) = d.laid_out else {
        return 0.0;
    };
    if d.scrolls {
        (d.content_h - dialog_area(d, size).h).max(0.0)
    } else {
        0.0
    }
}

fn footer_kind(d: &DialogScreen) -> bool {
    matches!(
        d.dialog.kind,
        Kind::Confirmation { .. } | Kind::Notice { .. }
    )
}

/// Clamps the scroll and moves the content widgets to where it leaves them.
fn place_scroll(d: &mut DialogScreen) {
    d.scroll = d.scroll.clamp(0.0, scroll_max(d));
    let target = d.start - FIT_TOP - d.scroll;
    let dy = target - d.applied;
    if dy == 0.0 {
        return;
    }
    for y in &mut d.body_y {
        *y += dy;
    }
    for input in &mut d.inputs {
        match input {
            InputState::Text { rect, .. }
            | InputState::Bool { rect, .. }
            | InputState::Choice { rect, .. }
            | InputState::Range { rect, .. } => rect.y += dy,
        }
    }
    if !footer_kind(d) {
        for b in &mut d.buttons {
            b.rect.y += dy;
        }
    }
    d.applied = target;
}

fn bar_track(d: &DialogScreen) -> Option<Rect> {
    let size = d.laid_out?;
    (d.scrolls && scroll_max(d) > 0.0).then(|| {
        let area = dialog_area(d, size);
        Rect::new(d.bar_x, area.y, BAR_W, area.h)
    })
}

fn bar_handle(d: &DialogScreen) -> f32 {
    let track = bar_track(d).map_or(0.0, |r| r.h);
    (track * track / d.content_h.max(1.0))
        .floor()
        .clamp(32.0, (track - 8.0).max(32.0))
}

fn bar_thumb(d: &DialogScreen) -> Option<Rect> {
    let track = bar_track(d)?;
    let handle = bar_handle(d);
    let y = track.y + ((track.h - handle) * d.scroll / scroll_max(d)).floor();
    Some(Rect::new(track.x, y, BAR_W, handle))
}

fn drag_bar(d: &mut DialogScreen, cursor_y: f32) {
    let Some((start_y, start_scroll)) = d.bar_drag else {
        return;
    };
    let Some(track) = bar_track(d) else {
        return;
    };
    let room = (track.h - bar_handle(d)).max(1.0);
    d.scroll = start_scroll + (cursor_y - start_y) * scroll_max(d) / room;
    place_scroll(d);
}

/// Scrolls so that the span `top..bottom` (in current coordinates) is inside the visible area.
fn reveal(d: &mut DialogScreen, top: f32, bottom: f32) {
    let Some(size) = d.laid_out.filter(|_| d.scrolls) else {
        return;
    };
    let area = dialog_area(d, size);
    if top < area.y {
        d.scroll -= area.y - top;
    } else if bottom > area.y + area.h {
        d.scroll += bottom - (area.y + area.h);
    }
    place_scroll(d);
}

fn reveal_input(d: &mut DialogScreen, index: usize) {
    let Some(InputState::Text { rect, label, .. }) = d.inputs.get(index) else {
        return;
    };
    let top = rect.y - 4.0 - label.len() as f32 * LINE;
    let bottom = rect.y + rect.h;
    reveal(d, top, bottom);
}

fn content_visible(d: &DialogScreen, cursor: (f32, f32)) -> bool {
    !d.scrolls
        || d.laid_out
            .is_some_and(|size| dialog_area(d, size).contains(cursor))
}

/// The Server Links screen as the real 1.21.11 client lays it out (oracle pack server mode,
/// scenario `links_play`, 427 x 240 GUI): header and footer 33 high, the title and a 20 square
/// warning button centred as one row at y 13 and 7, one column of 310 wide buttons 22 apart
/// from y 33 in a 330 wide scroll area with a 6 wide scroll bar at its right edge, and a 200
/// wide Back button at y 214.
const LINKS_HEADER: f32 = 33.0;
const LINKS_ROW: f32 = 22.0;
const LINKS_BUTTON_W: f32 = 310.0;
const LINKS_AREA_W: f32 = 330.0;
const LINKS_BAR_W: f32 = 6.0;

fn links_area(size: (f32, f32)) -> Rect {
    let cx = (size.0 / 2.0).floor();
    Rect::new(
        cx - LINKS_AREA_W / 2.0,
        LINKS_HEADER,
        LINKS_AREA_W,
        size.1 - 2.0 * LINKS_HEADER,
    )
}

fn links_content(d: &DialogScreen) -> f32 {
    (d.buttons.len() as f32 * LINKS_ROW - (LINKS_ROW - BUTTON_H)).max(0.0)
}

fn links_max_scroll(d: &DialogScreen, size: (f32, f32)) -> f32 {
    (links_content(d) - links_area(size).h).max(0.0)
}

/// Puts the buttons where the current scroll leaves them.
fn place_links(d: &mut DialogScreen, size: (f32, f32)) {
    let area = links_area(size);
    d.scroll = d.scroll.clamp(0.0, links_max_scroll(d, size));
    for (i, b) in d.buttons.iter_mut().enumerate() {
        b.rect = Rect::new(
            area.x + 10.0,
            area.y + i as f32 * LINKS_ROW - d.scroll,
            LINKS_BUTTON_W,
            BUTTON_H,
        );
    }
}

fn layout_links(ui: &mut Ui, d: &mut DialogScreen, size: (f32, f32)) {
    let (w, h) = size;
    let title: String = d.title.iter().flatten().map(|s| s.text.as_str()).collect();
    let tw = ui.text_width(&title, TEXT_SIZE, Weight::Regular);
    let row = tw + 10.0 + BUTTON_H;
    d.title_x = ((w - row) / 2.0).floor();
    d.title_y = 13.0;
    d.icon = Rect::new(d.title_x + tw + 10.0, 7.0, BUTTON_H, BUTTON_H);
    place_links(d, size);
    if let Some(exit) = &mut d.exit {
        exit.rect = Rect::new(
            (w / 2.0).floor() - exit.width / 2.0,
            h - 26.0,
            exit.width,
            BUTTON_H,
        );
    }
    d.laid_out = Some(size);
}

fn draw_links(ui: &mut Ui, d: &mut DialogScreen, size: (f32, f32), cursor: (f32, f32)) {
    crate::v774_pause::Pause::draw_shade(ui);
    let title: String = d.title.iter().flatten().map(|s| s.text.as_str()).collect();
    crate::v774_options::shadowed(ui, d.title_x, d.title_y, &title, WHITE);
    // The warning button is the jar's own sprite; the stacked bars only stand in when the jar has none.
    if let Some(src) = crate::v774_options::warning_button_sprite(d.icon.contains(cursor)) {
        ui.sprite(d.icon.x, d.icon.y, d.icon.w, d.icon.h, src, rgb(WHITE));
    } else {
        draw_button(ui, d.icon, "", true, d.icon.contains(cursor), WHITE);
        let (ix, iy) = (d.icon.x + 3.0, d.icon.y + 3.0);
        for row in 0..14 {
            let half = 1.0 + row as f32 * 0.45;
            ui.rect(
                ix + 7.0 - half,
                iy + row as f32,
                half * 2.0,
                1.0,
                rgb(0xf5c60a),
                0.0,
            );
        }
        ui.rect(ix + 6.5, iy + 5.0, 1.0, 5.0, rgb(0x3a2a00), 0.0);
        ui.rect(ix + 6.5, iy + 11.0, 1.0, 1.0, rgb(0x3a2a00), 0.0);
    }
    let area = links_area(size);
    ui.set_clip(Some((area.x, area.y, area.w, area.h)));
    for b in &d.buttons {
        if b.rect.y + b.rect.h > area.y && b.rect.y < area.y + area.h {
            let hover = b.rect.contains(cursor) && area.contains(cursor);
            draw_button(ui, b.rect, &b.label, !d.waiting, hover, WHITE);
        }
    }
    ui.set_clip(None);
    let max = links_max_scroll(d, size);
    if max > 0.0 {
        let bar_x = area.x + area.w - LINKS_BAR_W;
        ui.rect(bar_x, area.y, LINKS_BAR_W, area.h, rgb(0x000000), 0.0);
        let handle = (area.h * area.h / links_content(d)).clamp(32.0, area.h);
        let y = area.y + (area.h - handle) * d.scroll / max;
        ui.rect(bar_x, y, LINKS_BAR_W, handle, rgb(0x808080), 0.0);
        ui.rect(
            bar_x,
            y,
            LINKS_BAR_W - 1.0,
            handle - 1.0,
            rgb(0xc0c0c0),
            0.0,
        );
    }
    if let Some(exit) = &d.exit {
        draw_button(
            ui,
            exit.rect,
            &exit.label,
            !d.waiting,
            exit.rect.contains(cursor),
            WHITE,
        );
    }
}

fn draw_dialog(
    ui: &mut Ui,
    d: &mut DialogScreen,
    size: (f32, f32),
    cursor: (f32, f32),
    now: Instant,
) {
    if d.laid_out != Some(size) {
        layout(ui, d, size);
    }
    if matches!(d.dialog.kind, Kind::ServerLinks { .. }) {
        draw_links(ui, d, size, cursor);
        return;
    }
    let (w, _h) = size;
    crate::v774_pause::Pause::draw_shade(ui);
    let cx = (w / 2.0).floor();
    if let Some(line) = d.title.first() {
        draw_spans(ui, (d.title_x, d.title_y), line, 1.0, true);
    }
    if let Some(src) = crate::v774_options::warning_button_sprite(d.icon.contains(cursor)) {
        ui.sprite(d.icon.x, d.icon.y, d.icon.w, d.icon.h, src, rgb(WHITE));
    }
    let area = d
        .laid_out
        .filter(|_| d.scrolls)
        .map(|size| dialog_area(d, size));
    ui.set_clip(area.map(|a| (a.x, a.y, a.w, a.h)));
    for (i, (lines, _)) in d.body.iter().enumerate() {
        for (row, line) in lines.iter().enumerate() {
            let lw = crate::v774_chat::spans_width(ui, line);
            draw_spans(
                ui,
                (cx - (lw / 2.0).floor(), d.body_y[i] + row as f32 * LINE),
                line,
                1.0,
                true,
            );
        }
    }
    let caret = blink(now.saturating_duration_since(d.opened).as_millis());
    for (i, (input, state)) in d.dialog.inputs.iter().zip(&d.inputs).enumerate() {
        match (input, state) {
            (_, InputState::Text { edit, rect, label }) => {
                for (row, line) in label.iter().enumerate() {
                    draw_spans(
                        ui,
                        (rect.x, rect.y - 4.0 - (label.len() - row) as f32 * LINE),
                        line,
                        1.0,
                        true,
                    );
                }
                let focused = d.focus == Some(i);
                ui.rect(
                    rect.x - 1.0,
                    rect.y - 1.0,
                    rect.w + 2.0,
                    rect.h + 2.0,
                    rgb(if focused { 0xffffff } else { 0xa0a0a0 }),
                    0.0,
                );
                ui.rect(rect.x, rect.y, rect.w, rect.h, rgb(0x000000), 0.0);
                let text = edit.text();
                let field = Rect::new(rect.x + 2.0, rect.y, rect.w - 4.0, rect.h);
                let field = area.map_or(field, |a| {
                    let top = field.y.max(a.y);
                    let bottom = (field.y + field.h).min(a.y + a.h);
                    Rect::new(field.x, top, field.w, (bottom - top).max(0.0))
                });
                ui.set_clip(Some((field.x, field.y, field.w, field.h)));
                ui.text(
                    rect.x + 4.0,
                    rect.y + 6.0,
                    &text,
                    TEXT_SIZE,
                    Weight::Regular,
                    rgb(0xe0e0e0),
                );
                if focused && caret {
                    let cx2 = rect.x
                        + 4.0
                        + ui.text_width(&edit.before_cursor(), TEXT_SIZE, Weight::Regular);
                    ui.text(
                        cx2,
                        rect.y + 6.0,
                        "_",
                        TEXT_SIZE,
                        Weight::Regular,
                        rgb(0xe0e0e0),
                    );
                }
                ui.set_clip(area.map(|a| (a.x, a.y, a.w, a.h)));
            }
            (_, InputState::Bool { value, rect, label }) => {
                let hover = rect.contains(cursor);
                if let Some(src) = crate::v774_options::checkbox_sprite(*value, hover) {
                    ui.sprite(rect.x, rect.y, 17.0, 17.0, src, rgb(WHITE));
                } else {
                    ui.rect(
                        rect.x,
                        rect.y,
                        17.0,
                        17.0,
                        rgb(if rect.contains(cursor) {
                            0xffffff
                        } else {
                            0x000000
                        }),
                        0.0,
                    );
                    ui.rect(rect.x + 1.0, rect.y + 1.0, 15.0, 15.0, rgb(0x2b2b2b), 0.0);
                    if *value {
                        ui.text(
                            rect.x + 4.0,
                            rect.y + 4.0,
                            "\u{2713}",
                            TEXT_SIZE,
                            Weight::Regular,
                            rgb(WHITE),
                        );
                    }
                }
                ui.text(
                    rect.x + 17.0 + 4.0,
                    rect.y + 4.0,
                    label,
                    TEXT_SIZE,
                    Weight::Regular,
                    rgb(WHITE),
                );
            }
            (
                _,
                InputState::Choice {
                    index,
                    rect,
                    label,
                    shown,
                },
            ) => {
                let text = format!("{label}: {}", shown.get(*index).map_or("", String::as_str));
                draw_button(ui, *rect, &text, true, rect.contains(cursor), WHITE);
            }
            (Input::NumberRange { start, end, .. }, InputState::Range { value, rect, label }) => {
                let text = format!("{label}: {}", dialog::number_text(*value));
                let t = ((*value - start) / (end - start).max(f64::EPSILON)) as f32;
                let hover = rect.contains(cursor);
                crate::v774_options::draw_slider(ui, *rect, t, hover, &text);
            }
            _ => {}
        }
    }
    let mut tip: Option<&Vec<Vec<FlatSpan>>> = None;
    let fixed = footer_kind(d);
    let reach = area.is_none_or(|a| a.contains(cursor));
    for (b, fixed) in d
        .buttons
        .iter()
        .map(|b| (b, fixed))
        .chain(d.exit.iter().map(|b| (b, true)))
    {
        if fixed {
            ui.set_clip(None);
        }
        let hover = b.rect.contains(cursor) && (fixed || reach);
        draw_button(ui, b.rect, &b.label, !d.waiting, hover, WHITE);
        if hover && !b.tooltip.is_empty() {
            tip = Some(&b.tooltip);
        }
    }
    ui.set_clip(None);
    if let Some(track) = bar_track(d)
        && let Some(thumb) = bar_thumb(d)
    {
        ui.rect(track.x, track.y, track.w, track.h, rgb(0x000000), 0.0);
        ui.rect(thumb.x, thumb.y, thumb.w, thumb.h, rgb(0x808080), 0.0);
        ui.rect(
            thumb.x,
            thumb.y,
            thumb.w - 1.0,
            thumb.h - 1.0,
            rgb(0xc0c0c0),
            0.0,
        );
    }
    if let Some(lines) = tip {
        draw_tooltip(ui, lines, cursor);
    }
}

/// The note about custom screens (real frames, oracle runs 50527630411 and 50912725382 in five
/// languages): title, 8 px, the text wrapped 50 short of the screen, 24 px, Disconnect and Back (150
/// wide, 4 apart), the whole column centred.
fn draw_info(
    ui: &mut Ui,
    buttons: &mut [Rect; 2],
    (w, h): (f32, f32),
    cursor: (f32, f32),
    lang: &Lang,
) {
    crate::v774_pause::Pause::draw_shade(ui);
    let cx = (w / 2.0).floor();
    let contents = translate(
        lang,
        "menu.custom_screen_info.contents",
        "The contents of this screen are controlled by third-party servers and maps that are not owned, operated, or supervised by Mojang Studios or Microsoft.\n\nHandle with care! Always be careful when following links and never give away your personal information, including login details.\n\nIf this screen prevents you from playing, you can also disconnect from the current server by using the button below.",
    );
    let lines = wrap_spans(ui, &[plain_span(contents)], w - 50.0);
    let text_height = lines.len() as f32 * LINE;
    let top = column_top(h, note_height(text_height));
    let title = translate(
        lang,
        "menu.custom_screen_info.title",
        "Note about custom screens",
    );
    let tw = ui.text_width(title, TEXT_SIZE, Weight::Regular);
    crate::v774_options::shadowed(ui, (cx - tw / 2.0).floor(), top, title, WHITE);
    let mut y = top + LINE + 8.0;
    for line in &lines {
        let text: String = line.iter().map(|span| span.text.as_str()).collect();
        let text = text.trim_end();
        let lw = ui.text_width(text, TEXT_SIZE, Weight::Regular);
        // The real widget halves the line's width in whole pixels.
        crate::v774_options::shadowed(ui, cx - (lw / 2.0).floor(), y, text, WHITE);
        y += LINE;
    }
    buttons[0] = Rect::new(cx - 152.0, y + 24.0, 150.0, BUTTON_H);
    buttons[1] = Rect::new(cx + 2.0, y + 24.0, 150.0, BUTTON_H);
    let labels = [
        translate(lang, "menu.disconnect", "Disconnect"),
        translate(lang, "gui.back", "Back"),
    ];
    for (rect, label) in buttons.iter().zip(labels) {
        draw_button(ui, *rect, label, true, rect.contains(cursor), WHITE);
    }
}

/// Title, 8 px, text, 24 px, buttons.
fn note_height(text_height: f32) -> f32 {
    LINE + 8.0 + text_height + 24.0 + BUTTON_H
}

/// The note's column with the warning, which the pause menu's own links leave out, under the address.
fn confirm_height(url_height: f32, trusted: bool) -> f32 {
    note_height(url_height) + if trusted { 0.0 } else { 8.0 + LINE }
}

/// Where a vertically centred column of widgets starts on a screen `h` high.
fn column_top(h: f32, height: f32) -> f32 {
    ((h - height) / 2.0).floor().max(0.0)
}

fn draw_prompt(
    ui: &mut Ui,
    prompt: &mut UrlPrompt,
    (w, h): (f32, f32),
    cursor: (f32, f32),
    lang: &Lang,
) {
    // The real ConfirmLinkScreen (oracle runs 50455189593, 50527630411 and 50912725382): one column
    // centred on the screen, of the heading, 8 px, the address wrapped 50 short of the screen, 8 px,
    // the warning (not for the pause menu's own links), 24 px and three 100 wide buttons 4 apart.
    crate::v774_pause::Pause::draw_shade(ui);
    if prompt.wrapped.0 != w {
        let lines = wrap_spans(ui, &[plain_span(&prompt.url)], w - 50.0)
            .iter()
            .map(|line| line.iter().map(|span| span.text.as_str()).collect())
            .collect();
        prompt.wrapped = (w, lines);
    }
    let url_height = prompt.wrapped.1.len() as f32 * LINE;
    let height = confirm_height(url_height, prompt.trusted);
    let top = column_top(h, height);
    let heading = if prompt.trusted {
        translate(
            lang,
            "chat.link.confirmTrusted",
            "Do you want to open this link or copy it to your clipboard?",
        )
    } else {
        translate(
            lang,
            "chat.link.confirm",
            "Are you sure you want to open the following website?",
        )
    };
    let centred = |ui: &mut Ui, text: &str, y: f32, color: u32, nudge: f32| {
        let tw = ui.text_width(text, TEXT_SIZE, Weight::Regular);
        let x = ((w - tw) / 2.0).max(8.0).floor() - nudge;
        ui.set_clip(Some((8.0, y, w - 16.0, LINE + 1.0)));
        crate::v774_options::shadowed(ui, x, y, text, color);
        ui.set_clip(None);
    };
    // The trusted prompt's heading starts 1 px left of the centre (real widget at x 64, oracle run
    // 50610935430, frame diff 0 after the shift).
    let nudge = if prompt.trusted { 1.0 } else { 0.0 };
    centred(ui, heading, top, WHITE, nudge);
    let mut y = top + LINE + 8.0;
    for line in &prompt.wrapped.1 {
        centred(ui, line, y, WHITE, 0.0);
        y += LINE;
    }
    if !prompt.trusted {
        let warning = translate(
            lang,
            "chat.link.warning",
            "Never open links from people that you don't trust!",
        );
        centred(ui, warning, y + 8.0, 0xffcccc, 0.0);
    }
    let labels = if prompt.trusted {
        [
            translate(lang, "chat.link.open", "Open in Browser"),
            translate(lang, "chat.copy", "Copy to Clipboard"),
            translate(lang, "gui.cancel", "Cancel"),
        ]
    } else {
        [
            translate(lang, "gui.yes", "Yes"),
            translate(lang, "chat.copy", "Copy to Clipboard"),
            translate(lang, "gui.no", "No"),
        ]
    };
    let left = (w - (3.0 * 100.0 + 2.0 * GAP)) / 2.0;
    for (i, label) in labels.into_iter().enumerate() {
        let rect = Rect::new(
            left.floor() + i as f32 * (100.0 + GAP),
            top + height - BUTTON_H,
            100.0,
            BUTTON_H,
        );
        prompt.buttons[i] = rect;
        draw_button(ui, rect, label, true, rect.contains(cursor), WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> Nbt {
        Nbt::String(v.into())
    }
    fn c(entries: Vec<(&str, Nbt)>) -> Nbt {
        Nbt::Compound(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }
    fn lang() -> Lang {
        Lang::new()
    }
    fn now() -> Instant {
        Instant::now()
    }
    const SIZE: (f32, f32) = (427.0, 240.0);

    fn notice(action: Option<Nbt>) -> Nbt {
        let mut button = vec![("label", s("OK"))];
        if let Some(a) = action {
            button.push(("action", a));
        }
        c(vec![
            ("type", s("notice")),
            ("title", s("Title")),
            ("action", c(button)),
        ])
    }

    fn open(screens: &mut ServerScreens, tag: &Nbt) {
        assert!(screens.show_dialog(tag, &lang(), now()));
        let mut ui = Ui::new();
        ui.begin(854, 480, 2.0);
        screens.draw(
            &mut ui,
            (0.0, 0.0),
            &lang(),
            now(),
            &ContainerTextures::empty(),
        );
    }

    fn draw_after(screens: &mut ServerScreens) {
        let mut ui = Ui::new();
        ui.begin(854, 480, 2.0);
        screens.draw(
            &mut ui,
            (0.0, 0.0),
            &lang(),
            now(),
            &ContainerTextures::empty(),
        );
    }

    fn click_first(screens: &mut ServerScreens) -> Outcome {
        let Some(Screen::Dialog(stack)) = &screens.screen else {
            panic!("no dialog")
        };
        let r = stack.last().unwrap().buttons[0].rect;
        screens.press(
            MouseButton::Left,
            (r.x + 2.0, r.y + 2.0),
            SIZE,
            &lang(),
            now(),
        )
    }

    #[test]
    fn sign_lines_stop_at_the_vanilla_width_and_escape_sends_the_text() {
        let mut screens = ServerScreens::new();
        let pos = BlockPos { x: 1, y: 64, z: 2 };
        screens.open_sign(pos, true, "oak", false, Default::default(), now());
        screens.key(
            KeyCode::KeyA,
            Some(&"w".repeat(40)),
            false,
            false,
            &lang(),
            now(),
        );
        let out = screens.key(KeyCode::Escape, None, false, false, &lang(), now());
        assert!(out.closed);
        let [ScreenSend::UpdateSign(p)] = out.send.as_slice() else {
            panic!("{out:?}")
        };
        assert_eq!(p.pos, pos);
        assert!(p.front);
        assert!(approx_width(&p.lines[0]) <= MAX_SIGN_LINE_WIDTH);
        assert!(p.lines[0].len() >= 10);
        assert!(!screens.is_open());
    }

    /// A hanging sign line stops at 60 pixels (10 W of 6), as in the real frame of `62_sign_hanging_oak`.
    #[test]
    fn hanging_sign_lines_stop_at_sixty_pixels() {
        let mut screens = ServerScreens::new();
        let pos = BlockPos { x: 0, y: 0, z: 0 };
        screens.open_sign(pos, true, "oak", true, Default::default(), now());
        screens.key(
            KeyCode::KeyA,
            Some(&"W".repeat(24)),
            false,
            false,
            &lang(),
            now(),
        );
        let out = screens.key(KeyCode::Escape, None, false, false, &lang(), now());
        let [ScreenSend::UpdateSign(p)] = out.send.as_slice() else {
            panic!("{out:?}")
        };
        assert_eq!(p.lines[0], "W".repeat(10));
    }

    /// The caret of the real sign editor (oracle scenario `67_sign_caret`, one frame per tick from tick 16,
    /// the screen opened at tick 1): visible for 6 ticks, hidden for 6, from the moment it opens; typing
    /// and moving between lines do not restart it (`68_sign_caret_type`).
    #[test]
    fn the_sign_caret_blinks_like_the_real_client() {
        let real = "###......######......######......######......######......######......#";
        for (frame, mark) in real.chars().enumerate() {
            let ticks_since_open = frame as u128 + 15;
            let visible = crate::text_field::blink(ticks_since_open * 50);
            assert_eq!(visible, mark == '#', "frame c{frame:02}");
        }
    }

    #[test]
    fn sign_enter_moves_to_the_next_line_and_wraps() {
        let mut screens = ServerScreens::new();
        screens.open_sign(
            BlockPos { x: 0, y: 0, z: 0 },
            false,
            "oak",
            false,
            Default::default(),
            now(),
        );
        for text in ["a", "b", "c", "d"] {
            screens.key(KeyCode::KeyA, Some(text), false, false, &lang(), now());
            screens.key(KeyCode::Enter, None, false, false, &lang(), now());
        }
        let out = screens.key(KeyCode::Escape, None, false, false, &lang(), now());
        let [ScreenSend::UpdateSign(p)] = out.send.as_slice() else {
            panic!()
        };
        assert!(!p.front);
        assert_eq!(p.lines, ["a", "b", "c", "d"].map(String::from));
    }

    #[test]
    fn sign_starts_with_the_text_the_block_entity_had() {
        let mut screens = ServerScreens::new();
        let pos = BlockPos { x: 5, y: 70, z: 5 };
        let side = c(vec![(
            "messages",
            Nbt::List(vec![s("hello"), s(""), s(""), s("")]),
        )]);
        let data = c(vec![("front_text", side.clone()), ("back_text", side)]);
        screens.open_sign(pos, true, "oak", false, sign_text(Some(&data), true), now());
        let out = screens.key(KeyCode::Escape, None, false, false, &lang(), now());
        let [ScreenSend::UpdateSign(p)] = out.send.as_slice() else {
            panic!()
        };
        assert_eq!(p.lines[0], "hello");
    }

    #[test]
    fn a_notice_button_closes_the_dialog() {
        let mut screens = ServerScreens::new();
        open(&mut screens, &notice(None));
        let out = click_first(&mut screens);
        assert!(out.closed);
        assert!(!screens.is_open());
    }

    #[test]
    fn custom_click_sends_the_id_and_payload_once() {
        let mut screens = ServerScreens::new();
        let action = c(vec![
            ("type", s("custom")),
            ("id", s("a:b")),
            ("payload", c(vec![("k", Nbt::Int(3))])),
        ]);
        open(&mut screens, &notice(Some(action)));
        let out = click_first(&mut screens);
        assert_eq!(
            out.send,
            vec![ScreenSend::Custom(CustomClickAction {
                id: "a:b".into(),
                payload: Some(c(vec![("k", Nbt::Int(3))])),
            })]
        );
    }

    /// The pause menu's Give Feedback: three buttons at y 135 (Open in Browser, Copy to Clipboard,
    /// Cancel) and Copy, Cancel and Escape all lead back to the pause menu, as on the real client.
    #[test]
    fn the_pause_menus_link_prompt_leads_back_to_the_pause_menu() {
        let mut screens = ServerScreens::new();
        assert!(!screens.open_link_prompt("file:///etc/passwd"));
        assert!(!screens.is_open());
        for (index, label) in [(1usize, "copy"), (2, "cancel")] {
            assert!(screens.open_link_prompt("https://aka.ms/javafeedback?ref=game"));
            assert!(screens.is_open() && screens.wants_blur());
            let mut ui = Ui::new();
            ui.begin(854, 480, 2.0);
            screens.draw(
                &mut ui,
                (0.0, 0.0),
                &lang(),
                now(),
                &ContainerTextures::empty(),
            );
            let rects = screens.prompt.as_ref().unwrap().buttons;
            assert_eq!(
                rects.map(|r| (r.x, r.y, r.w)),
                [
                    (59.0, 135.0, 100.0),
                    (163.0, 135.0, 100.0),
                    (267.0, 135.0, 100.0)
                ]
            );
            let r = rects[index];
            let out = screens.press(
                MouseButton::Left,
                (r.x + 2.0, r.y + 2.0),
                SIZE,
                &lang(),
                now(),
            );
            let _ = out;
            assert!(screens.take_reopen_pause(), "{label}");
            assert!(!screens.is_open(), "{label}");
        }
        assert!(screens.open_link_prompt("https://aka.ms/snapshotbugs?ref=game"));
        let out = screens.key(KeyCode::Escape, None, false, false, &lang(), now());
        let _ = out;
        assert!(screens.take_reopen_pause() && !screens.is_open());
    }

    #[test]
    fn open_url_asks_first_and_only_for_http() {
        let mut screens = ServerScreens::new();
        let ok = c(vec![
            ("type", s("open_url")),
            ("url", s("https://example.com")),
        ]);
        open(&mut screens, &notice(Some(ok)));
        let out = click_first(&mut screens);
        assert!(out.send.is_empty());
        assert!(screens.prompt.is_some(), "the prompt comes first");
        assert!(screens.is_open());
        let mut ui = Ui::new();
        ui.begin(854, 480, 2.0);
        screens.draw(
            &mut ui,
            (0.0, 0.0),
            &lang(),
            now(),
            &ContainerTextures::empty(),
        );
        // No on the prompt leaves the dialog and opens nothing.
        let no = screens.prompt.as_ref().unwrap().buttons[2];
        screens.press(
            MouseButton::Left,
            (no.x + 1.0, no.y + 1.0),
            SIZE,
            &lang(),
            now(),
        );
        assert!(screens.prompt.is_none());
        assert!(screens.is_open());

        let mut screens = ServerScreens::new();
        let bad = c(vec![
            ("type", s("open_url")),
            ("url", s("file:///etc/passwd")),
        ]);
        open(&mut screens, &notice(Some(bad)));
        click_first(&mut screens);
        assert!(screens.prompt.is_none(), "file links never reach a prompt");
    }

    #[test]
    fn escape_runs_the_exit_action_unless_the_dialog_cannot_be_left() {
        let mut screens = ServerScreens::new();
        let action = c(vec![("type", s("run_command")), ("command", s("/say bye"))]);
        open(&mut screens, &notice(Some(action.clone())));
        let out = screens.key(KeyCode::Escape, None, false, false, &lang(), now());
        assert_eq!(out.send, vec![ScreenSend::Command("say bye".into())]);
        assert!(out.closed);

        let mut tag = notice(Some(action));
        if let Nbt::Compound(e) = &mut tag {
            e.push(("can_close_with_escape".into(), Nbt::Byte(0)));
        }
        let mut screens = ServerScreens::new();
        open(&mut screens, &tag);
        let out = screens.key(KeyCode::Escape, None, false, false, &lang(), now());
        assert!(out.send.is_empty() && !out.closed);
        assert!(screens.is_open());
    }

    /// The real 1.21.11 Server Links screen, 427 x 240 GUI (oracle pack server mode, scenario
    /// `links_play`: eleven links, the first at (58, 33) 310 x 20, 22 apart, Back at (113, 214)).
    #[test]
    fn server_links_list_sits_where_the_real_one_does() {
        use mako_protocol::v774::screens::clientbound::ServerLink;
        let links = (0..11)
            .map(|i| ServerLink {
                label: ServerLinkLabel::Known(i % 10),
                url: format!("https://example.com/{i}"),
            })
            .collect();
        let mut screens = ServerScreens::new();
        screens.set_links(&ServerLinks { links }, &Lang::new());
        assert_eq!(screens.link_labels()[0], "Report Server Bug");
        screens.open_links(&Lang::new(), Instant::now());
        let Some(Screen::Dialog(stack)) = &mut screens.screen else {
            panic!("no dialog");
        };
        let top = stack.last_mut().unwrap();
        let size = (427.0, 240.0);
        place_links(top, size);
        let rects: Vec<_> = top.buttons.iter().map(|b| b.rect).collect();
        assert_eq!(
            (rects[0].x, rects[0].y, rects[0].w, rects[0].h),
            (58.0, 33.0, 310.0, 20.0)
        );
        assert_eq!(rects[1].y, 55.0);
        assert_eq!(rects[7].y, 187.0);
        let area = links_area(size);
        assert_eq!((area.x, area.y, area.w, area.h), (48.0, 33.0, 330.0, 174.0));
        // 11 rows of 22 less the gap after the last one, in a 174 high area.
        assert_eq!(links_max_scroll(top, size), 66.0);
        top.scroll = 1000.0;
        place_links(top, size);
        assert_eq!(top.scroll, 66.0);
        assert_eq!(top.buttons[10].rect.y, 33.0 + 220.0 - 66.0);
    }

    #[test]
    fn dynamic_command_fills_the_text_input() {
        let tag = c(vec![
            ("type", s("multi_action")),
            ("title", s("t")),
            (
                "inputs",
                Nbt::List(vec![c(vec![
                    ("type", s("text")),
                    ("key", s("who")),
                    ("label", s("Who")),
                    ("initial", s("Steve")),
                ])]),
            ),
            (
                "actions",
                Nbt::List(vec![c(vec![
                    ("label", s("Go")),
                    (
                        "action",
                        c(vec![
                            ("type", s("dynamic/run_command")),
                            ("template", s("msg $(who) hi")),
                        ]),
                    ),
                ])]),
            ),
        ]);
        let mut screens = ServerScreens::new();
        open(&mut screens, &tag);
        let out = click_first(&mut screens);
        assert_eq!(out.send, vec![ScreenSend::Command("msg Steve hi".into())]);
    }

    #[test]
    fn after_action_none_keeps_the_dialog_open() {
        let mut tag = notice(Some(c(vec![
            ("type", s("run_command")),
            ("command", s("say x")),
        ])));
        if let Nbt::Compound(e) = &mut tag {
            e.push(("after_action".into(), s("none")));
            e.push(("pause".into(), Nbt::Byte(0)));
        }
        let mut screens = ServerScreens::new();
        open(&mut screens, &tag);
        let out = click_first(&mut screens);
        assert_eq!(out.send.len(), 1);
        assert!(!out.closed);
        assert!(screens.is_open());
    }

    #[test]
    fn server_links_become_buttons_that_ask_before_opening() {
        let mut screens = ServerScreens::new();
        screens.set_links(
            &ServerLinks {
                links: vec![mako_protocol::v774::screens::clientbound::ServerLink {
                    label: ServerLinkLabel::Known(6),
                    url: "https://example.com".into(),
                }],
            },
            &lang(),
        );
        assert!(screens.has_links());
        screens.open_links(&lang(), now());
        let mut ui = Ui::new();
        ui.begin(854, 480, 2.0);
        screens.draw(
            &mut ui,
            (0.0, 0.0),
            &lang(),
            now(),
            &ContainerTextures::empty(),
        );
        let out = click_first(&mut screens);
        assert!(out.send.is_empty());
        assert!(screens.prompt.is_some());
        // Copy to Clipboard ends in the pause menu, as on the real client.
        draw_after(&mut screens);
        let copy = screens.prompt.as_ref().unwrap().buttons[1];
        screens.press(
            MouseButton::Left,
            (copy.x + 2.0, copy.y + 2.0),
            SIZE,
            &lang(),
            now(),
        );
        assert!(screens.prompt.is_none() && !screens.is_open());
        assert!(screens.take_reopen_pause());
    }

    /// The warning button opens the note about custom screens (real frame `links_info`): Back returns
    /// to the list, Disconnect asks the game to leave, Escape closes it.
    #[test]
    fn the_warning_button_opens_the_custom_screen_note() {
        let mut screens = ServerScreens::new();
        screens.set_links(
            &ServerLinks {
                links: vec![mako_protocol::v774::screens::clientbound::ServerLink {
                    label: ServerLinkLabel::Known(6),
                    url: "https://example.com".into(),
                }],
            },
            &lang(),
        );
        screens.open_links(&lang(), now());
        let draw = |screens: &mut ServerScreens, cursor: (f32, f32)| {
            let mut ui = Ui::new();
            ui.begin(854, 480, 2.0);
            screens.draw(&mut ui, cursor, &lang(), now(), &ContainerTextures::empty());
        };
        draw(&mut screens, (0.0, 0.0));
        let icon = {
            let Some(Screen::Dialog(stack)) = &screens.screen else {
                panic!("no links screen")
            };
            stack.last().unwrap().icon
        };
        let at = (icon.x + 3.0, icon.y + 3.0);
        draw(&mut screens, at);
        screens.press(MouseButton::Left, at, SIZE, &lang(), now());
        assert!(screens.info.is_some());
        draw(&mut screens, (0.0, 0.0));
        let [disconnect, back] = screens.info.unwrap();
        // The test font wraps the text into eight lines (the game's font into nine: y 171).
        assert_eq!(
            [disconnect, back].map(|r| (r.x, r.y, r.w)),
            [(61.0, 166.0, 150.0), (215.0, 166.0, 150.0)]
        );
        screens.press(
            MouseButton::Left,
            (back.x + 2.0, back.y + 2.0),
            SIZE,
            &lang(),
            now(),
        );
        assert!(screens.info.is_none() && screens.is_open());
        assert!(!screens.take_disconnect());
        screens.press(MouseButton::Left, at, SIZE, &lang(), now());
        draw(&mut screens, (0.0, 0.0));
        screens.key(KeyCode::Escape, None, false, false, &lang(), now());
        assert!(screens.info.is_none());
        screens.press(MouseButton::Left, at, SIZE, &lang(), now());
        draw(&mut screens, (0.0, 0.0));
        screens.press(
            MouseButton::Left,
            (disconnect.x + 2.0, disconnect.y + 2.0),
            SIZE,
            &lang(),
            now(),
        );
        assert!(screens.take_disconnect());
    }

    /// The column is centred: the real widgets put the buttons of a one line address at y 143 and of
    /// the pause menu's own links at y 135, and a longer address moves them down.
    #[test]
    fn the_confirm_screen_centres_its_column() {
        let mut screens = ServerScreens::new();
        let buttons_y = |screens: &mut ServerScreens| {
            let mut ui = Ui::new();
            ui.begin(854, 480, 2.0);
            screens.draw(
                &mut ui,
                (0.0, 0.0),
                &lang(),
                now(),
                &ContainerTextures::empty(),
            );
            screens.prompt.as_ref().map(|p| p.buttons[0].y)
        };
        assert!(screens.open_link_prompt("https://example.com/"));
        assert_eq!(buttons_y(&mut screens), Some(135.0));
        let prompt = screens.prompt.as_mut().unwrap();
        prompt.trusted = false;
        assert_eq!(buttons_y(&mut screens), Some(143.0));
        let prompt = screens.prompt.as_mut().unwrap();
        prompt.url = "a".repeat(200);
        prompt.wrapped.0 = 0.0;
        assert!(buttons_y(&mut screens) > Some(143.0));
    }

    /// The widget rows the real client reported for the note in English, German and Chinese (9, 10
    /// and 6 lines) and for confirm screens with one and three address lines (oracle run
    /// 50912725382).
    #[test]
    fn the_columns_start_where_the_real_widgets_do() {
        for (lines, top) in [(9.0, 49.0), (10.0, 44.0), (6.0, 62.0)] {
            assert_eq!(column_top(240.0, note_height(lines * LINE)), top);
        }
        for (lines, trusted, top) in [(1.0, false, 76.0), (3.0, false, 67.0), (1.0, true, 85.0)] {
            assert_eq!(
                column_top(240.0, confirm_height(lines * LINE, trusted)),
                top
            );
        }
    }

    #[test]
    fn hostile_dialog_data_never_panics() {
        let mut screens = ServerScreens::new();
        assert!(!screens.show_dialog(&Nbt::Byte(1), &lang(), now()));
        assert!(!screens.show_dialog(&c(vec![("type", s("bogus"))]), &lang(), now()));
        let deep = (0..200).fold(notice(None), |inner, _| {
            c(vec![
                ("type", s("notice")),
                ("title", s("x")),
                (
                    "action",
                    c(vec![
                        ("label", s("x")),
                        (
                            "action",
                            c(vec![("type", s("show_dialog")), ("dialog", inner)]),
                        ),
                    ]),
                ),
            ])
        });
        open(&mut screens, &deep);
        for _ in 0..20 {
            click_first(&mut screens);
        }
    }

    /// The real 1.21.11 client's Update Sign for the same typing (oracle scenario `34_sign_typed`,
    /// wire from `sign_typed.json`): Hello, World wide web, 32 i, then 24 W of which the font
    /// width limit keeps 15.
    const REAL_UPDATE_SIGN: &str = "0000000000000004010548656c6c6f0e576f726c642077696465207765622069696969696969696969696969696969696969696969696969696969696969690f575757575757575757575757575757";

    /// The font width limit (15 W) needs the jar's font, which a unit test does not have; the
    /// frame `sign_typed-sign` covers it. Here: the packet is the bytes the real client sent.
    #[test]
    fn update_sign_matches_the_real_clients_bytes() {
        use mako_protocol::Packet;
        let packet = UpdateSign {
            pos: BlockPos { x: 0, y: 4, z: 0 },
            front: true,
            lines: [
                "Hello".into(),
                "World wide web".into(),
                "i".repeat(32),
                "W".repeat(15),
            ],
        };
        let hex: String = packet.encode().unwrap()[1..]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hex, REAL_UPDATE_SIGN);
    }

    fn plain(text: &str) -> Nbt {
        c(vec![("type", s("plain_message")), ("contents", s(text))])
    }

    fn custom(id: &str) -> Nbt {
        c(vec![("type", s("custom")), ("id", s(id))])
    }

    fn tall_notice() -> Nbt {
        c(vec![
            ("type", s("notice")),
            ("title", s("Tall")),
            (
                "body",
                Nbt::List((0..20).map(|i| plain(&format!("Line {i}"))).collect()),
            ),
            ("action", c(vec![("label", s("OK"))])),
        ])
    }

    fn many_actions(count: usize) -> Nbt {
        c(vec![
            ("type", s("multi_action")),
            ("title", s("Many")),
            (
                "actions",
                Nbt::List(
                    (0..count)
                        .map(|i| {
                            c(vec![
                                ("label", s(&format!("A{i}"))),
                                ("action", custom(&format!("t:{i}"))),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("columns", Nbt::Int(1)),
            ("exit_action", c(vec![("label", s("Close"))])),
        ])
    }

    fn draw_sized(screens: &mut ServerScreens, size: (f32, f32)) {
        let mut ui = Ui::new();
        ui.begin((size.0 * 2.0) as u32, (size.1 * 2.0) as u32, 2.0);
        screens.draw(
            &mut ui,
            (0.0, 0.0),
            &lang(),
            now(),
            &ContainerTextures::empty(),
        );
    }

    fn top_of(screens: &mut ServerScreens) -> &mut DialogScreen {
        let Some(Screen::Dialog(stack)) = &mut screens.screen else {
            panic!("no dialog")
        };
        stack.last_mut().unwrap()
    }

    #[test]
    fn a_dialog_that_fits_does_not_scroll() {
        let mut screens = ServerScreens::new();
        open(&mut screens, &many_actions(3));
        screens.scroll(-5, SIZE);
        let top = top_of(&mut screens);
        assert!(!top.scrolls);
        assert_eq!(top.scroll, 0.0);
        assert_eq!(top.buttons[0].rect.y, 63.0);
        assert_eq!(top.buttons[1].rect.y, 85.0);
        assert_eq!(top.exit.as_ref().unwrap().rect.y, 214.0);
        assert!(bar_track(top).is_none());
    }

    fn notice_with_bodies(count: usize) -> Nbt {
        c(vec![
            ("type", s("notice")),
            ("title", s("Bodies")),
            (
                "body",
                Nbt::List((0..count).map(|i| plain(&format!("Line {i}"))).collect()),
            ),
            ("action", c(vec![("label", s("OK"))])),
        ])
    }

    #[test]
    fn a_dialog_a_little_too_tall_starts_higher_without_scrolling() {
        let mut screens = ServerScreens::new();
        open(&mut screens, &notice_with_bodies(5));
        assert_eq!(top_of(&mut screens).body_y[0], 67.0);
        let mut screens = ServerScreens::new();
        open(&mut screens, &notice_with_bodies(6));
        let top = top_of(&mut screens);
        assert!(!top.scrolls);
        assert_eq!(top.body_y[0], 59.0);
        let mut screens = ServerScreens::new();
        open(&mut screens, &notice_with_bodies(6));
        screens.scroll(-5, SIZE);
        assert_eq!(top_of(&mut screens).body_y[0], 59.0);
        let mut screens = ServerScreens::new();
        open(&mut screens, &notice_with_bodies(7));
        let top = top_of(&mut screens);
        assert!(top.scrolls);
        assert_eq!(top.body_y[0], 37.0);
    }

    #[test]
    fn a_tall_dialog_keeps_its_footer_inside_the_window() {
        for size in [(427.0, 240.0), (320.0, 240.0)] {
            let mut screens = ServerScreens::new();
            open(&mut screens, &tall_notice());
            draw_sized(&mut screens, size);
            let top = top_of(&mut screens);
            assert!(top.scrolls);
            let ok = top.buttons[0].rect;
            assert_eq!(ok.y, size.1 - 26.0);
            assert!(ok.x >= 0.0 && ok.x + ok.w <= size.0);
            assert!(ok.y + ok.h <= size.1);
            let track = bar_track(top).unwrap();
            assert_eq!((track.y, track.h), (33.0, size.1 - 66.0));
            assert!(track.x + track.w <= size.0);
            assert_eq!(top.body_y[0], 37.0);
        }
    }

    #[test]
    fn the_wheel_stops_at_both_ends() {
        let mut screens = ServerScreens::new();
        open(&mut screens, &tall_notice());
        screens.scroll(1, SIZE);
        assert_eq!(top_of(&mut screens).scroll, 0.0);
        screens.scroll(-1, SIZE);
        assert_eq!(top_of(&mut screens).scroll, WHEEL_STEP);
        screens.scroll(-1000, SIZE);
        let top = top_of(&mut screens);
        let max = scroll_max(top);
        assert!(max > 0.0);
        assert_eq!(top.scroll, max);
        assert_eq!(top.content_h - dialog_area(top, SIZE).h, max);
        assert!(top.body_y[19] + LINE <= 207.0);
        screens.scroll(1000, SIZE);
        assert_eq!(top_of(&mut screens).scroll, 0.0);
    }

    #[test]
    fn a_hidden_button_cannot_be_clicked_and_a_scrolled_one_is() {
        let mut screens = ServerScreens::new();
        open(&mut screens, &many_actions(14));
        let top = top_of(&mut screens);
        assert!(top.scrolls);
        let x = top.buttons[0].rect.x + 5.0;
        top.scroll = 10.0;
        place_scroll(top);
        assert_eq!(top.buttons[0].rect.y, 23.0);
        let out = screens.press(MouseButton::Left, (x, 28.0), SIZE, &lang(), now());
        assert!(out.send.is_empty());
        let out = screens.press(MouseButton::Left, (x, 40.0), SIZE, &lang(), now());
        assert_eq!(
            out.send,
            vec![ScreenSend::Custom(CustomClickAction {
                id: "t:0".into(),
                payload: None,
            })]
        );
        let mut screens = ServerScreens::new();
        open(&mut screens, &many_actions(14));
        let top = top_of(&mut screens);
        top.scroll = 66.0;
        place_scroll(top);
        assert_eq!(top.buttons[3].rect.y, 33.0);
        let x = top.buttons[3].rect.x + 5.0;
        let out = screens.press(MouseButton::Left, (x, 40.0), SIZE, &lang(), now());
        assert_eq!(
            out.send,
            vec![ScreenSend::Custom(CustomClickAction {
                id: "t:3".into(),
                payload: None,
            })]
        );
    }

    #[test]
    fn the_footer_button_works_while_the_content_is_scrolled() {
        let mut screens = ServerScreens::new();
        open(&mut screens, &many_actions(14));
        screens.scroll(-1000, SIZE);
        let exit = top_of(&mut screens).exit.as_ref().unwrap().rect;
        assert_eq!(exit.y, 214.0);
        let out = screens.press(
            MouseButton::Left,
            (exit.x + 5.0, exit.y + 5.0),
            SIZE,
            &lang(),
            now(),
        );
        assert!(out.closed);
    }

    #[test]
    fn dragging_the_bar_moves_the_content_and_stops_at_the_ends() {
        let mut screens = ServerScreens::new();
        open(&mut screens, &tall_notice());
        let top = top_of(&mut screens);
        let thumb = bar_thumb(top).unwrap();
        let track = bar_track(top).unwrap();
        assert_eq!(thumb.y, track.y);
        let at = (thumb.x + 2.0, thumb.y + 5.0);
        screens.press(MouseButton::Left, at, SIZE, &lang(), now());
        screens.drag((at.0, at.1 + 1000.0));
        let top = top_of(&mut screens);
        assert_eq!(top.scroll, scroll_max(top));
        let thumb = bar_thumb(top).unwrap();
        assert_eq!(thumb.y + thumb.h, track.y + track.h);
        screens.drag((at.0, at.1 - 1000.0));
        assert_eq!(top_of(&mut screens).scroll, 0.0);
        screens.release();
        assert!(top_of(&mut screens).bar_drag.is_none());
    }

    #[test]
    fn a_resize_clamps_the_scroll() {
        let mut screens = ServerScreens::new();
        open(&mut screens, &tall_notice());
        screens.scroll(-1000, SIZE);
        let small = top_of(&mut screens).scroll;
        draw_sized(&mut screens, (427.0, 400.0));
        let top = top_of(&mut screens);
        assert!(top.scroll <= scroll_max(top));
        assert!(top.scroll < small);
        draw_sized(&mut screens, (427.0, 2000.0));
        let top = top_of(&mut screens);
        assert!(!top.scrolls);
        assert_eq!(top.scroll, 0.0);
        assert_eq!(top.body_y[0], 67.0);
    }

    #[test]
    fn a_new_dialog_starts_at_the_top() {
        let mut screens = ServerScreens::new();
        open(&mut screens, &tall_notice());
        screens.scroll(-1000, SIZE);
        assert!(top_of(&mut screens).scroll > 0.0);
        open(&mut screens, &tall_notice());
        assert_eq!(top_of(&mut screens).scroll, 0.0);
    }

    #[test]
    fn tab_scrolls_the_focused_text_field_into_view() {
        let mut inputs = Vec::new();
        for i in 0..8 {
            inputs.push(c(vec![
                ("type", s("text")),
                ("key", s(&format!("k{i}"))),
                ("label", s("Field")),
            ]));
        }
        let tag = c(vec![
            ("type", s("multi_action")),
            ("title", s("Form")),
            ("inputs", Nbt::List(inputs)),
            ("actions", Nbt::List(vec![c(vec![("label", s("Go"))])])),
        ]);
        let mut screens = ServerScreens::new();
        open(&mut screens, &tag);
        assert!(top_of(&mut screens).scrolls);
        for _ in 0..8 {
            screens.key(KeyCode::Tab, None, false, false, &lang(), now());
        }
        let top = top_of(&mut screens);
        assert_eq!(top.focus, Some(7));
        let InputState::Text { rect, .. } = &top.inputs[7] else {
            panic!("not a text input")
        };
        let area = dialog_area(top, SIZE);
        assert!(rect.y >= area.y && rect.y + rect.h <= area.y + area.h);
        assert!(top.scroll > 0.0);
        screens.key(KeyCode::Tab, None, false, false, &lang(), now());
        let top = top_of(&mut screens);
        assert_eq!(top.focus, Some(0));
        assert_eq!(top.scroll, 0.0);
    }

    #[test]
    fn a_scrolled_check_box_still_toggles() {
        let mut inputs = Vec::new();
        for i in 0..9 {
            inputs.push(c(vec![
                ("type", s("boolean")),
                ("key", s(&format!("b{i}"))),
                ("label", s("Box")),
            ]));
        }
        let tag = c(vec![
            ("type", s("notice")),
            ("title", s("Checks")),
            ("inputs", Nbt::List(inputs)),
            ("action", c(vec![("label", s("OK"))])),
        ]);
        let mut screens = ServerScreens::new();
        open(&mut screens, &tag);
        screens.scroll(-1000, SIZE);
        let top = top_of(&mut screens);
        let InputState::Bool { rect, .. } = top.inputs[8] else {
            panic!("not a check box")
        };
        assert!(rect.y + rect.h <= 207.0);
        screens.press(
            MouseButton::Left,
            (rect.x + 3.0, rect.y + 3.0),
            SIZE,
            &lang(),
            now(),
        );
        let top = top_of(&mut screens);
        assert!(matches!(
            top.inputs[8],
            InputState::Bool { value: true, .. }
        ));
        assert!(matches!(
            top.inputs[0],
            InputState::Bool { value: false, .. }
        ));
    }
}
