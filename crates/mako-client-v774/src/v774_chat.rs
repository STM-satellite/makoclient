use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mako_inventory::text_edit::{Clipboard, TextEdit};
use mako_protocol::Error;
use mako_protocol::v774::PlaySender;
use mako_protocol::v774::configuration::Registry;
use mako_protocol::v774::hud::ChatTypeBound;
use mako_protocol::v774::hud::clientbound::{
    CHAT_SUGGESTION_ADD, CHAT_SUGGESTION_REMOVE, CHAT_SUGGESTION_SET, ChatSuggestions,
    CommandCompletions, DeleteChat, DisguisedChat, PlayerChat,
};
use mako_protocol::v774::hud::serverbound as hud_sb;
use mako_protocol::v774::hud::{
    ChatTypeHolder, FilterMask, MAX_CHAT_MESSAGE_CHARS, PackedSignature, SIGNATURE_LEN,
};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::CommandNode;
use mako_render::{Color, Ui, Weight, rgb, rgba};
use mako_world_v774::RegistryLookups;
use winit::keyboard::KeyCode;

use crate::chat::Span;
use crate::chat_history::ChatHistory;
use crate::clipboard::SystemClipboard;
use crate::font::Format;
use crate::game_options::{ChatVisibility, GameOptions};
use crate::text_field;
use crate::titles::ActionLine;
use crate::v774_chat_events::{ClickEvent, SpanEvents, parse_events, same_events};
use crate::v774_command_line::{CommandLine, Hint, KnownNames};
use crate::v774_suggest::{CommandTree, Next, SuggestList};

const MAX_DEPTH: usize = 32;
const MAX_CHAT_FORMATS: usize = 256;
const SENDER: i32 = 0;
const TARGET: i32 = 1;
const CONTENT: i32 = 2;
const GRAY: u32 = 0xaaaaaa;
const DELETED_KEY: &str = "chat.deleted_marker";
const DELETED_TEXT: &str = "This chat message has been deleted by the server.";
const MAX_SPANS: usize = 256;
const MAX_LINES: usize = 100;
const SCROLL_ROWS: i32 = 7;
const SCROLLBAR_LEFT: f32 = 8.0;
const SCROLLBAR_ALPHA: f32 = 96.0 / 255.0;
const MAX_MESSAGES: usize = 256;
const MAX_VISIBLE_CLOSED: usize = 10;
const MAX_VISIBLE_OPEN: usize = 20;
/// The suggestion list: rows of 12 px ending 15 px above the bottom, black at 0xd0 alpha.
const ROW: f32 = 12.0;
const LIST_BOTTOM: f32 = 15.0;
const LIST_ALPHA: f32 = 208.0 / 255.0;
const SELECTED: u32 = 0xffff00;
const UNSELECTED: u32 = 0xaaaaaa;
const GHOST: u32 = 0x808080;
/// A command line's colours in the real frames of run 51077339595: words are grey, arguments take
/// these five in turn, and what the command tree does not take is red.
const COMMAND_WORD: u32 = 0xa8a8a8;
const COMMAND_ARGUMENTS: [u32; 5] = [0x54fcfc, 0xfcfc54, 0x54fc54, 0xfc54fc, 0xfca800];
const COMMAND_WRONG: u32 = 0xfc5454;
const COMMAND_ERROR: u32 = 0xfcfcfc;
const MAX_SERVER_SUGGESTIONS: usize = 4096;

const CHAT_SHOW: Duration = Duration::from_secs(10);
const ACTION_BAR_SHOW: Duration = Duration::from_secs(3);
const LINE: f32 = 9.0;
/// The typed text's colour: 221 on every channel in the real 1.21.11 frames (`chat_input-typed`).
const INPUT_TEXT: u32 = 0xdddddd;
/// The grey bar left of a server message.
const TAG_BAR_WIDTH: f32 = 2.0;
/// Chat Text Size 0 would divide by zero; nothing is drawn below this anyway.
const MIN_SCALE: f32 = 0.01;
const BACKGROUND_EXTRA: f32 = 12.0;
/// Real frame `chat_queue-t2`: the pending row's background spans 2 to 328 at the default width,
/// its white text is half as opaque as a message's.
const QUEUE_LEFT: f32 = 2.0;
const QUEUE_ALPHA: f32 = 128.0 / 255.0;
/// Real frames at text sizes 1, 0.75, 0.5 and 0.25: the text starts 4 times the size from the left.
const TEXT_ORIGIN: f32 = 4.0;
pub(crate) const TEXT_SIZE: f32 = 8.0;
const INPUT_LEFT: f32 = 4.0;
/// Free space right of the line in the input strip: the real box is the window wide less 4 px and
/// starts at 4, so its text may run to the right edge of the window (real 1.21.11 frame `chat_input-long`).
const INPUT_RIGHT: f32 = 0.0;
const WRAP_WIDTH: f32 = 316.0;
/// Measured from real 1.21.11 frames: the lowest chat line ends 40 GUI px above the bottom, with
/// 1, 5, 10 and 18 lines and with the chat open or closed.
const BOTTOM_MARGIN: f32 = 40.0;
const INPUT_STRIP_HEIGHT: f32 = 14.0;
const ACTION_BAR_BOTTOM: f32 = 72.0;
/// The action bar fades out over its last second, like the real client's last 20 ticks.
const ACTION_BAR_FADE: Duration = Duration::from_secs(1);
const WHITE: u32 = 0xffffff;
const HOVER_MIN_WIDTH: f32 = 200.0;
const TOOLTIP_PAD: f32 = 4.0;
const TOOLTIP_PITCH: f32 = 10.0;
const TOOLTIP_TITLE_GAP: f32 = 2.0;
const PROMPT_MARGIN: f32 = 10.0;
const PROMPT_BUTTON_WIDTH: f32 = 100.0;
const PROMPT_BUTTON_GAP: f32 = 6.0;
const PROMPT_BUTTON_HEIGHT: f32 = 20.0;

const NAMED: [(&str, char, u32); 16] = [
    ("black", '0', 0x000000),
    ("dark_blue", '1', 0x0000aa),
    ("dark_green", '2', 0x00aa00),
    ("dark_aqua", '3', 0x00aaaa),
    ("dark_red", '4', 0xaa0000),
    ("dark_purple", '5', 0xaa00aa),
    ("gold", '6', 0xffaa00),
    ("gray", '7', 0xaaaaaa),
    ("dark_gray", '8', 0x555555),
    ("blue", '9', 0x5555ff),
    ("green", 'a', 0x55ff55),
    ("aqua", 'b', 0x55ffff),
    ("red", 'c', 0xff5555),
    ("light_purple", 'd', 0xff55ff),
    ("yellow", 'e', 0xffff55),
    ("white", 'f', 0xffffff),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatSpan {
    pub text: String,
    pub color: u32,
    pub bold: bool,
    /// `MARK_*` bits: italic, underline, strikethrough, obfuscated.
    pub marks: u8,
    pub events: Option<Arc<SpanEvents>>,
}

pub const MARK_ITALIC: u8 = 1;
pub const MARK_UNDERLINE: u8 = 2;
pub const MARK_STRIKE: u8 = 4;
pub const MARK_OBFUSCATED: u8 = 8;

#[derive(Debug, Clone, PartialEq)]
struct Style {
    color: u32,
    bold: bool,
    marks: u8,
    events: Option<Arc<SpanEvents>>,
}

const BASE: Style = Style {
    color: WHITE,
    bold: false,
    marks: 0,
    events: None,
};

fn style_of_span(span: &FlatSpan) -> Style {
    Style {
        color: span.color,
        bold: span.bold,
        marks: span.marks,
        events: span.events.clone(),
    }
}

pub fn named(name: &str) -> Option<u32> {
    if let Some(hex) = name.strip_prefix('#') {
        return u32::from_str_radix(hex, 16).ok().filter(|v| *v <= WHITE);
    }
    NAMED
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, _, c)| *c)
}

fn apply_code(code: char, state: &Style, base: &Style) -> Style {
    let code = code.to_ascii_lowercase();
    if let Some((_, _, hex)) = NAMED.iter().find(|(_, k, _)| *k == code) {
        return Style {
            color: *hex,
            bold: false,
            marks: 0,
            events: state.events.clone(),
        };
    }
    match code {
        'l' => Style {
            bold: true,
            ..state.clone()
        },
        'o' => Style {
            marks: state.marks | MARK_ITALIC,
            ..state.clone()
        },
        'n' => Style {
            marks: state.marks | MARK_UNDERLINE,
            ..state.clone()
        },
        'm' => Style {
            marks: state.marks | MARK_STRIKE,
            ..state.clone()
        },
        'k' => Style {
            marks: state.marks | MARK_OBFUSCATED,
            ..state.clone()
        },
        'r' => base.clone(),
        _ => state.clone(),
    }
}

fn same_style(a: &Style, b: &Style) -> bool {
    a.color == b.color
        && a.bold == b.bold
        && a.marks == b.marks
        && same_events(&a.events, &b.events)
}

fn push_piece(text: &str, style: &Style, out: &mut Vec<FlatSpan>) {
    if text.is_empty() || out.len() >= MAX_SPANS {
        return;
    }
    match out.last_mut() {
        Some(last)
            if last.color == style.color
                && last.bold == style.bold
                && last.marks == style.marks
                && same_events(&last.events, &style.events) =>
        {
            last.text.push_str(text);
        }
        _ => out.push(FlatSpan {
            text: text.to_string(),
            color: style.color,
            bold: style.bold,
            marks: style.marks,
            events: style.events.clone(),
        }),
    }
}

fn push_legacy(text: &str, base: &Style, out: &mut Vec<FlatSpan>) {
    let mut state = base.clone();
    let mut current = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{a7}' {
            current.push(c);
            continue;
        }
        let Some(code) = chars.next() else { break };
        let next = apply_code(code, &state, base);
        if !same_style(&next, &state) {
            push_piece(&current, &state, out);
            current.clear();
            state = next;
        }
    }
    push_piece(&current, &state, out);
}

fn style_of(tag: &Nbt, inherited: &Style) -> Style {
    let mut style = inherited.clone();
    if let Some(name) = tag.get("color").and_then(Nbt::as_str)
        && let Some(color) = named(name)
    {
        style.color = color;
    }
    style.bold = match tag.get("bold") {
        Some(Nbt::Byte(b)) => *b != 0,
        Some(Nbt::Int(i)) => *i != 0,
        Some(Nbt::String(s)) => s == "true",
        _ => inherited.bold,
    };
    for (key, mark) in [
        ("italic", MARK_ITALIC),
        ("underlined", MARK_UNDERLINE),
        ("strikethrough", MARK_STRIKE),
        ("obfuscated", MARK_OBFUSCATED),
    ] {
        let on = match tag.get(key) {
            Some(Nbt::Byte(b)) => *b != 0,
            Some(Nbt::Int(i)) => *i != 0,
            Some(Nbt::String(s)) => s == "true",
            _ => inherited.marks & mark != 0,
        };
        style.marks = (style.marks & !mark) | if on { mark } else { 0 };
    }
    style
}

fn format_translation(
    pattern: &str,
    args: &[Vec<FlatSpan>],
    style: &Style,
    out: &mut Vec<FlatSpan>,
) {
    let mut text = String::new();
    let mut next = 0usize;
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            text.push(c);
            continue;
        }
        let mut digits = String::new();
        while let Some(d) = chars.peek().filter(|d| d.is_ascii_digit()) {
            digits.push(*d);
            chars.next();
        }
        if !digits.is_empty() && chars.peek() == Some(&'$') {
            chars.next();
        }
        match chars.next() {
            Some('s') | Some('d') => {
                let index = digits
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| i.checked_sub(1))
                    .unwrap_or_else(|| {
                        next += 1;
                        next - 1
                    });
                if let Some(arg) = args.get(index) {
                    push_legacy(&text, style, out);
                    text.clear();
                    for span in arg {
                        push_piece(&span.text, &style_of_span(span), out);
                    }
                }
            }
            Some('%') => text.push('%'),
            Some(other) => {
                text.push('%');
                text.push(other);
            }
            None => text.push('%'),
        }
    }
    push_legacy(&text, style, out);
}

/// How many arguments the `%s` and `%n$s` places of a translation take.
fn arguments_needed(pattern: &str) -> usize {
    let (mut plain, mut numbered) = (0, 0);
    let mut rest = pattern;
    while let Some(at) = rest.find('%') {
        rest = &rest[at + 1..];
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if let Some(after) = rest.strip_prefix('%') {
            rest = after;
        } else if digits == 0 && rest.starts_with('s') {
            plain += 1;
        } else if rest[digits..].starts_with("$s") {
            numbered = numbered.max(rest[..digits].parse().unwrap_or(0));
        }
    }
    plain.max(numbered)
}

fn walk(
    tag: &Nbt,
    inherited: &Style,
    lang: &HashMap<String, String>,
    depth: usize,
    out: &mut Vec<FlatSpan>,
) {
    if depth > MAX_DEPTH || out.len() >= MAX_SPANS {
        return;
    }
    match tag {
        Nbt::String(text) => push_legacy(text, inherited, out),
        Nbt::List(items) => {
            for item in items {
                walk(item, inherited, lang, depth + 1, out);
            }
        }
        Nbt::Compound(_) => {
            let mut style = style_of(tag, inherited);
            if let Some(events) = parse_events(tag, &inherited.events, lang, depth) {
                style.events = Some(events);
            }
            let style = &style;
            if let Some(text) = tag.get("text").and_then(Nbt::as_str) {
                push_legacy(text, style, out);
            } else if let Some(key) = tag.get("translate").and_then(Nbt::as_str) {
                let args: Vec<Vec<FlatSpan>> = match tag.get("with") {
                    Some(Nbt::List(items)) => items
                        .iter()
                        .map(|arg| {
                            let mut inner = Vec::new();
                            walk(arg, style, lang, depth + 1, &mut inner);
                            inner
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                match lang.get(key) {
                    // Too few arguments: the real client shows the pattern as it is.
                    Some(pattern) if arguments_needed(pattern) > args.len() => {
                        push_legacy(pattern, style, out);
                    }
                    Some(pattern) => format_translation(pattern, &args, style, out),
                    None => {
                        push_legacy(key, style, out);
                        for arg in &args {
                            push_piece(" ", style, out);
                            for span in arg {
                                push_piece(&span.text, &style_of_span(span), out);
                            }
                        }
                    }
                }
            }
            if let Some(extra) = tag.get("extra") {
                walk(extra, style, lang, depth + 1, out);
            }
        }
        _ => {}
    }
}

/// Hover text: no events of its own, white unless the component says otherwise.
pub fn walk_hover(
    tag: &Nbt,
    lang: &HashMap<String, String>,
    depth: usize,
    out: &mut Vec<FlatSpan>,
) {
    walk(tag, &BASE, lang, depth + 1, out);
    for span in out.iter_mut() {
        span.events = None;
    }
}

pub fn flatten(tag: &Nbt, lang: &HashMap<String, String>) -> Vec<FlatSpan> {
    flatten_in(tag, lang, WHITE)
}

/// Like `flatten`, with parts that set no colour taking `color`, as a
/// component nested in a coloured parent does.
pub fn flatten_in(tag: &Nbt, lang: &HashMap<String, String>, color: u32) -> Vec<FlatSpan> {
    flatten_marked(tag, lang, color, 0)
}

/// Like `flatten_in`, with parts that set no mark of their own also taking
/// `marks`.
pub fn flatten_marked(
    tag: &Nbt,
    lang: &HashMap<String, String>,
    color: u32,
    marks: u8,
) -> Vec<FlatSpan> {
    let mut out = Vec::new();
    let base = Style {
        color,
        bold: false,
        marks,
        events: None,
    };
    walk(tag, &base, lang, 0, &mut out);
    out.retain(|span| !span.text.is_empty());
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChatFormat {
    key: String,
    parameters: Vec<i32>,
    style: Style,
}

impl ChatFormat {
    fn new(key: &str, parameters: &[i32], color: Option<u32>) -> Self {
        Self {
            key: key.into(),
            parameters: parameters.to_vec(),
            style: Style {
                color: color.unwrap_or(BASE.color),
                bold: false,
                marks: 0,
                events: None,
            },
        }
    }

    /// The built-in chat types in the order of the real server's `minecraft:chat_type` registry
    /// (the shot harness has no registry).
    pub fn vanilla_list() -> Vec<Self> {
        [
            "minecraft:chat",
            "minecraft:emote_command",
            "minecraft:msg_command_incoming",
            "minecraft:msg_command_outgoing",
            "minecraft:say_command",
            "minecraft:team_msg_command_incoming",
            "minecraft:team_msg_command_outgoing",
        ]
        .iter()
        .filter_map(|name| Self::vanilla(name))
        .collect()
    }

    fn vanilla(name: &str) -> Option<Self> {
        Some(match name {
            "minecraft:chat" => Self::new("chat.type.text", &[SENDER, CONTENT], None),
            "minecraft:say_command" => {
                Self::new("chat.type.announcement", &[SENDER, CONTENT], None)
            }
            "minecraft:msg_command_incoming" => Self::new(
                "commands.message.display.incoming",
                &[SENDER, CONTENT],
                Some(GRAY),
            ),
            "minecraft:msg_command_outgoing" => Self::new(
                "commands.message.display.outgoing",
                &[TARGET, CONTENT],
                Some(GRAY),
            ),
            "minecraft:team_msg_command_incoming" => {
                Self::new("chat.type.team.text", &[TARGET, SENDER, CONTENT], None)
            }
            "minecraft:team_msg_command_outgoing" => {
                Self::new("chat.type.team.sent", &[TARGET, SENDER, CONTENT], None)
            }
            "minecraft:emote_command" => Self::new("chat.type.emote", &[SENDER, CONTENT], None),
            _ => return None,
        })
    }

    fn from_data(data: &Nbt) -> Option<Self> {
        let chat = data.get("chat")?;
        let key = chat.get("translation_key")?.as_str()?;
        let parameters = match chat.get("parameters") {
            Some(Nbt::List(names)) => names
                .iter()
                .filter_map(|name| match name.as_str()? {
                    "sender" => Some(SENDER),
                    "target" => Some(TARGET),
                    "content" => Some(CONTENT),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let style = chat
            .get("style")
            .map_or(BASE, |style| style_of(style, &BASE));
        Some(Self {
            key: key.into(),
            parameters,
            style,
        })
    }
}

pub fn chat_formats(registry: &Registry) -> Vec<ChatFormat> {
    registry
        .entries
        .iter()
        .take(MAX_CHAT_FORMATS)
        .map(|entry| {
            entry
                .data
                .as_ref()
                .and_then(ChatFormat::from_data)
                .or_else(|| ChatFormat::vanilla(&entry.id))
                .unwrap_or_else(|| ChatFormat::new("chat.type.text", &[SENDER, CONTENT], None))
        })
        .collect()
}

fn decorate(
    bound: &ChatTypeBound,
    content: Vec<FlatSpan>,
    lang: &HashMap<String, String>,
    formats: &[ChatFormat],
) -> Vec<FlatSpan> {
    let sender = flatten(&bound.name, lang);
    let target = bound.target_name.as_ref().map(|name| flatten(name, lang));
    let (key, parameters, base) = match &bound.chat_type {
        ChatTypeHolder::Direct(direct) => (
            direct.chat.translation_key.as_str(),
            direct.chat.parameters.clone(),
            style_of(&direct.chat.style, &BASE),
        ),
        ChatTypeHolder::Registry(id) => {
            match usize::try_from(*id).ok().and_then(|id| formats.get(id)) {
                Some(format) => (
                    format.key.as_str(),
                    format.parameters.clone(),
                    format.style.clone(),
                ),
                None => ("chat.type.text", vec![SENDER, CONTENT], BASE),
            }
        }
    };
    let positional = |index: i32| -> Vec<FlatSpan> {
        match index {
            0 => sender.clone(),
            1 => target.clone().unwrap_or_default(),
            _ => content.clone(),
        }
    };
    let args: Vec<Vec<FlatSpan>> = parameters.iter().map(|&p| positional(p)).collect();
    let mut out = Vec::new();
    match lang.get(key) {
        Some(pattern) => format_translation(pattern, &args, &base, &mut out),
        None => {
            push_piece("<", &base, &mut out);
            for span in &sender {
                push_piece(&span.text, &style_of_span(span), &mut out);
            }
            push_piece("> ", &base, &mut out);
            for span in &content {
                push_piece(&span.text, &style_of_span(span), &mut out);
            }
        }
    }
    out.retain(|span| !span.text.is_empty());
    out
}

/// The message index each sender has reached. The real client disconnects with
/// [`ORDER_ERROR`] when a player's message arrives with an index other than the next one
/// (oracle run 50614914693: the first message of a player with index 5).
#[derive(Debug, Default)]
pub struct ChatOrder {
    next: HashMap<u128, i32>,
}

pub const ORDER_ERROR: &str = "Detected a missed or reordered chat message from the server";

impl ChatOrder {
    /// False when `index` is not the one expected from `sender`.
    pub fn accept(&mut self, sender: u128, index: i32) -> bool {
        let expected = self.next.entry(sender).or_insert(0);
        if *expected != index {
            return false;
        }
        *expected = index.wrapping_add(1);
        true
    }

    /// The player's chain starts again (new chat session, or the player left).
    pub fn reset(&mut self, sender: u128) {
        self.next.remove(&sender);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Send {
    Message(String),
    Command(String),
    TabComplete { id: i32, text: String },
}

impl Send {
    pub fn deliver(&self, sender: &PlaySender) -> Result<(), Error> {
        match self {
            Self::Message(message) => sender.send_chat(message),
            Self::Command(command) => sender.send_command(command),
            Self::TabComplete { id, text } => sender.send(&hud_sb::TabComplete {
                transaction_id: *id,
                text: text.clone(),
            }),
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct KeyOutcome {
    pub closed: bool,
    pub send: Option<Send>,
}

/// The open-link prompt: the URL and the three button rectangles of the last
/// frame (x, y, width, height).
struct LinkPrompt {
    url: String,
    buttons: [[f32; 4]; 3],
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ClickOutcome {
    pub send: Option<Send>,
    pub open_url: Option<String>,
    pub open_file: Option<PathBuf>,
}

struct HoverLayout {
    events: Arc<SpanEvents>,
    width: f32,
    lines: Vec<Vec<FlatSpan>>,
}

struct Message {
    spans: Vec<FlatSpan>,
    signature: Option<Box<[u8; SIGNATURE_LEN]>>,
    at: Instant,
    /// A server message (System Chat, Disguised Chat): its lines carry the grey tag bar.
    server: bool,
}

struct Line {
    pieces: Vec<FlatSpan>,
    signature: Option<Box<[u8; SIGNATURE_LEN]>>,
    at: Instant,
    server: bool,
}

struct ActionBar {
    spans: Vec<FlatSpan>,
    /// The same line as the Action bar mod's widget draws it.
    widget: Vec<Span>,
    at: Instant,
}

impl ActionBar {
    fn new(spans: Vec<FlatSpan>, at: Instant) -> Self {
        let widget = spans
            .iter()
            .map(|span| Span {
                text: span.text.clone(),
                color: rgb(span.color),
                format: Format {
                    bold: span.bold,
                    ..Format::default()
                },
            })
            .collect();
        Self { spans, widget, at }
    }

    fn alpha(&self, now: Instant) -> Option<f32> {
        let left = ACTION_BAR_SHOW.saturating_sub(now.saturating_duration_since(self.at));
        let alpha = (left.as_secs_f32() / ACTION_BAR_FADE.as_secs_f32()).min(1.0);
        // Below 8/255 the real client skips the text.
        (alpha * 255.0 > 8.0).then_some(alpha)
    }
}

fn units_of(text: &str) -> usize {
    text.encode_utf16().count()
}

fn char_index_at_units(text: &str, units: usize) -> Option<usize> {
    let mut acc = 0usize;
    for (index, c) in text.chars().enumerate() {
        if acc == units {
            return Some(index);
        }
        acc += c.len_utf16();
    }
    if acc == units {
        Some(text.chars().count())
    } else {
        None
    }
}

fn replace_units(text: &str, start: usize, length: usize, insert: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let Some(from) = char_index_at_units(text, start) else {
        return text.to_string();
    };
    let Some(to) = char_index_at_units(text, start + length) else {
        return text.to_string();
    };
    if from > to {
        return text.to_string();
    }
    let mut out: String = chars[..from].iter().collect();
    out.push_str(insert);
    out.extend(chars[to..].iter());
    out
}

struct InputState {
    edit: TextEdit,
    opened_at: Instant,
    list: Option<SuggestList>,
    /// The suggestions for a line out of the history. Only the first one's rest is shown.
    recalled: Option<SuggestList>,
    pending: Option<(i32, String)>,
    /// What the command was last read for, with the cursor in characters and `offered`.
    command: Option<(String, usize, bool, CommandLine)>,
    /// There were suggestions for the line, also when Escape closed their list.
    offered: bool,
    /// The first character shown when the line is wider than the box.
    scroll: usize,
}

impl InputState {
    /// Reads the line again when it or the cursor changed.
    fn read_command(
        &mut self,
        tree: &CommandTree,
        known: &KnownNames,
        lang: &HashMap<String, String>,
    ) {
        let (line, cursor) = (self.edit.text(), self.edit.cursor());
        let offered = self.offered;
        let same = |(text, at, was, _): &(String, usize, bool, CommandLine)| {
            (text, *at, *was) == (&line, cursor, offered)
        };
        if !self.command.as_ref().is_some_and(same) {
            let at = byte_at(&line, cursor);
            let command = CommandLine::read(tree, known, &line, at, offered, lang);
            self.command = Some((line, cursor, offered, command));
        }
    }
}

/// The byte offset of the character `at`, the end of the text for one past it.
fn byte_at(text: &str, at: usize) -> usize {
    text.char_indices()
        .nth(at)
        .map_or(text.len(), |(byte, _)| byte)
}

/// The parts of a command line of `length` bytes, in order, with their colours.
fn command_colours(command: &CommandLine, length: usize) -> Vec<(Range<usize>, u32)> {
    let mut parts = Vec::with_capacity(2 * command.arguments.len() + 2);
    let mut at = 0;
    for (range, number) in &command.arguments {
        parts.push((at..range.start, COMMAND_WORD));
        let color = COMMAND_ARGUMENTS[number % COMMAND_ARGUMENTS.len()];
        parts.push((range.clone(), color));
        at = range.end;
    }
    let wrong = command.wrong_from.unwrap_or(length);
    parts.push((at..wrong, COMMAND_WORD));
    parts.push((wrong..length, COMMAND_WRONG));
    parts
}

/// The list of the words that fit at the end of `before`, the line's text up to the cursor.
fn word_choices(before: &str, text: String, next: Next) -> Option<SuggestList> {
    if next.literals.is_empty() {
        return None;
    }
    let start = units_of(&before[..next.start]);
    let length = units_of(&before[next.start..]);
    Some(SuggestList::new(text, start, length, next.literals)).filter(SuggestList::offers)
}

fn submit_line(history: &mut ChatHistory, input: &InputState) -> Option<Send> {
    let text = input.edit.text().trim().to_string();
    if text.is_empty() {
        return None;
    }
    history.push(&text);
    match text.strip_prefix('/') {
        Some(command) if !command.is_empty() => Some(Send::Command(command.to_string())),
        Some(_) => None,
        None => Some(Send::Message(text)),
    }
}

/// Online names and the server's additions that start with the word before the cursor.
fn word_list(players: &[String], custom: &[String], input: &InputState) -> Option<SuggestList> {
    let before = input.edit.before_cursor();
    let word_start = before.rfind(' ').map_or(0, |at| at + 1);
    let word = &before[word_start..];
    let lower = word.to_lowercase();
    let mut matches: Vec<String> = players
        .iter()
        .chain(custom)
        .filter(|entry| entry.to_lowercase().starts_with(&lower))
        .cloned()
        .collect();
    matches.sort_by_key(|entry| entry.to_lowercase());
    matches.dedup();
    (!matches.is_empty())
        .then(|| {
            let start = units_of(&before[..word_start]);
            SuggestList::new(input.edit.text(), start, units_of(word), matches)
        })
        .filter(SuggestList::offers)
}

/// Writes the selected entry into the line.
fn apply_suggestion(list: &mut SuggestList, edit: &mut TextEdit) {
    let item = &list.items[list.selected];
    let text = replace_units(&list.original, list.start, list.length, item);
    let end = list.start + units_of(item);
    edit.set(&text);
    let cursor = char_index_at_units(&text, end).unwrap_or(edit.len());
    edit.place_cursor(cursor, false);
    list.applied = true;
}

/// The Chat Settings that change how the overlay looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChatLook {
    pub visibility: ChatVisibility,
    /// Multiplies the text alpha (vanilla: opacity * 0.9 + 0.1).
    pub text_alpha: f32,
    pub background_alpha: f32,
    /// The opacity of the box behind the action bar, when Background For Chat Only is off.
    pub backdrop: Option<f32>,
    pub line_height: f32,
    pub width: f32,
    pub lines_open: usize,
    pub lines_closed: usize,
    /// Chat Text Size (0 to 1): the whole chat is drawn at this scale.
    pub scale: f32,
    /// Chat Delay: how long a new message waits before it shows.
    pub delay: Duration,
    /// Command Suggestions: the list opens by itself while a command is typed.
    pub suggest: bool,
}

impl Default for ChatLook {
    fn default() -> Self {
        Self {
            visibility: ChatVisibility::Shown,
            suggest: true,
            text_alpha: 1.0,
            background_alpha: 0.5,
            backdrop: None,
            line_height: LINE,
            width: WRAP_WIDTH + 4.0,
            lines_open: MAX_VISIBLE_OPEN,
            lines_closed: MAX_VISIBLE_CLOSED,
            scale: 1.0,
            delay: Duration::ZERO,
        }
    }
}

impl ChatLook {
    pub fn from_options(options: &GameOptions) -> Self {
        use crate::v774_settings::Setting;
        // A whole number of GUI pixels: at spacing 50 % the real rows are 13 apart, not 13.5
        // (oracle `47_chat_look`, rows 26 px apart at GUI scale 2).
        let line_height = (LINE * (1.0 + options.modern.get(Setting::ChatLineSpacing))).floor();
        let lines =
            |fraction: f32| ((fraction * 160.0 + 20.0) / line_height).floor().max(1.0) as usize;
        Self {
            visibility: options.chat_visibility,
            suggest: options.modern.on(Setting::AutoSuggestions),
            text_alpha: options.chat_opacity * 0.9 + 0.1,
            background_alpha: options.modern.get(Setting::TextBackgroundOpacity),
            backdrop: (!options.modern.on(Setting::BackgroundForChatOnly))
                .then(|| options.modern.get(Setting::TextBackgroundOpacity)),
            line_height,
            width: (options.chat_width * 280.0 + 40.0).floor(),
            lines_open: lines(options.chat_height_focused).min(MAX_LINES),
            lines_closed: lines(options.chat_height_unfocused).min(MAX_LINES),
            scale: if options.chat_scale.is_finite() {
                options.chat_scale.clamp(0.0, 1.0)
            } else {
                1.0
            },
            delay: Duration::from_secs_f32(
                Some(options.modern.get(Setting::ChatDelay))
                    .filter(|v| v.is_finite())
                    .map_or(0.0, |v| v.clamp(0.0, 6.0)),
            ),
        }
    }
}

/// The scrollbar's height and its gap above the chat's bottom, in chat pixels, for `shown` of
/// `total` rows of `pitch` pixels scrolled `up` rows.
fn scrollbar(total: usize, shown: usize, up: usize, pitch: usize) -> (f32, f32) {
    let visible = shown * pitch;
    let height = visible * visible / (total * pitch).max(1);
    let lift = up * visible / total.max(1);
    (height as f32, lift as f32)
}

/// A rectangle of the scaled chat, with its edges on whole screen pixels.
fn scaled_rect(ui: &mut Ui, scale: f32, (x, y, w, h): (f32, f32, f32, f32), color: Color) {
    let pixels = ui.scale();
    let snap = |v: f32| (v * scale * pixels + 0.5).floor() / pixels;
    let (left, top) = (snap(x), snap(y));
    ui.rect(left, top, snap(x + w) - left, snap(y + h) - top, color, 0.0);
}

fn push_bounded(queue: &mut VecDeque<Message>, message: Message) {
    queue.push_back(message);
    while queue.len() > MAX_MESSAGES {
        queue.pop_front();
    }
}

pub struct ChatOverlay {
    look: ChatLook,
    lang: HashMap<String, String>,
    formats: Vec<ChatFormat>,
    /// The server's enforces-secure-chat flag (Login packet): an unsigned player message then
    /// shows the validation error instead of its text, as the real client does.
    enforce_secure_chat: bool,
    /// Players with a chat session (a profile key): only their signatures can be verified, so
    /// only their messages can be deleted by signature.
    sessions: std::collections::HashSet<u128>,
    messages: VecDeque<Message>,
    /// Player and disguised messages waiting for Chat Delay.
    delayed: VecDeque<Message>,
    last_delayed_shown: Option<Instant>,
    queue_label: Option<(usize, FlatSpan)>,
    /// Where the pending row was drawn on the open chat, in screen units.
    queue_rect: Option<[f32; 4]>,
    lines: VecDeque<Line>,
    /// How many rows the open chat is scrolled up from the newest, and whether rows arrived
    /// while it was (the scrollbar then turns red).
    scrolled: usize,
    unseen: bool,
    action_bar: Option<ActionBar>,
    input: Option<InputState>,
    history: ChatHistory,
    clipboard: SystemClipboard,
    next_completion_id: i32,
    tree: Option<CommandTree>,
    known: KnownNames,
    players: Vec<String>,
    request: Option<Send>,
    /// The suggestion list's rows on screen, and where the cursor was last drawn.
    list_rect: Option<[f32; 4]>,
    cursor: (f32, f32),
    suggestions: Vec<String>,
    hover: Option<Arc<SpanEvents>>,
    hover_layout: Option<HoverLayout>,
    prompt: Option<LinkPrompt>,
    /// The line left in the box when the chat was closed with Escape.
    draft: String,
    /// The Action bar mod draws the line, at the player's place.
    action_bar_moved: bool,
}

impl ChatOverlay {
    pub fn new(lang: HashMap<String, String>) -> Self {
        Self {
            look: ChatLook::default(),
            lang,
            formats: Vec::new(),
            enforce_secure_chat: false,
            sessions: std::collections::HashSet::new(),
            messages: VecDeque::new(),
            delayed: VecDeque::new(),
            last_delayed_shown: None,
            queue_label: None,
            queue_rect: None,
            lines: VecDeque::new(),
            scrolled: 0,
            unseen: false,
            action_bar: None,
            input: None,
            history: ChatHistory::default(),
            clipboard: SystemClipboard::new(),
            next_completion_id: 0,
            tree: None,
            known: KnownNames::default(),
            players: Vec::new(),
            request: None,
            list_rect: None,
            cursor: (0.0, 0.0),
            suggestions: Vec::new(),
            hover: None,
            hover_layout: None,
            prompt: None,
            draft: String::new(),
            action_bar_moved: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.input.is_some()
    }

    /// The language table chat components are translated with.
    pub fn lang(&self) -> &HashMap<String, String> {
        &self.lang
    }

    pub fn set_look(&mut self, look: ChatLook) {
        self.look = look;
    }

    pub fn set_language(&mut self, lang: HashMap<String, String>) {
        self.lang = lang;
    }

    pub fn set_enforce_secure_chat(&mut self, enforce: bool) {
        self.enforce_secure_chat = enforce;
    }

    /// A Player Info Update gave (or took) this player's chat session.
    pub fn set_chat_session(&mut self, player: u128, has_session: bool) {
        if has_session {
            self.sessions.insert(player);
        } else {
            self.sessions.remove(&player);
        }
    }

    pub fn set_chat_formats(&mut self, formats: Vec<ChatFormat>) {
        self.formats = formats;
    }

    /// A system message or a line from the client itself: Chat Delay never holds these.
    fn push_now(&mut self, spans: Vec<FlatSpan>, server: bool, now: Instant) {
        push_bounded(
            &mut self.messages,
            Message {
                spans,
                signature: None,
                at: now,
                server,
            },
        );
    }

    /// Player and disguised messages show at most one per Chat Delay; the rest wait in order and
    /// the fade of each starts when it shows (real frames, scenarios `1.21.11-shots-chat-delay`).
    fn push_delayed(
        &mut self,
        spans: Vec<FlatSpan>,
        signature: Option<Box<[u8; SIGNATURE_LEN]>>,
        server: bool,
        now: Instant,
    ) {
        if spans.is_empty() {
            return;
        }
        push_bounded(
            &mut self.delayed,
            Message {
                spans,
                signature,
                at: now,
                server,
            },
        );
        self.release_delayed(now);
    }

    fn release_delayed(&mut self, now: Instant) {
        while !self.delayed.is_empty() {
            let waiting = !self.look.delay.is_zero()
                && self
                    .last_delayed_shown
                    .is_some_and(|last| now < last + self.look.delay);
            if waiting {
                break;
            }
            self.show_next_delayed(now);
        }
    }

    fn show_next_delayed(&mut self, now: Instant) {
        let Some(mut message) = self.delayed.pop_front() else {
            return;
        };
        message.at = now;
        self.last_delayed_shown = Some(now);
        push_bounded(&mut self.messages, message);
    }

    pub fn system(&mut self, content: &Nbt, action_bar: bool, now: Instant) {
        let spans = flatten(content, &self.lang);
        if spans.is_empty() {
            return;
        }
        if action_bar {
            self.action_bar = Some(ActionBar::new(spans, now));
        } else {
            self.push_now(spans, true, now);
        }
    }

    /// A line from the client itself (screenshot saved and the like), in white.
    pub fn local_message(&mut self, text: &str, now: Instant) {
        self.push_now(
            vec![FlatSpan {
                events: None,
                text: text.to_string(),
                color: 0xffffff,
                bold: false,
                marks: 0,
            }],
            false,
            now,
        );
    }

    /// The line that says a screenshot was saved: the file name underlined, a click
    /// opens the file.
    pub fn screenshot_saved(&mut self, path: &Path, now: Instant) {
        let name = path.file_name().unwrap_or(path.as_os_str());
        let name = name.to_string_lossy();
        let template = self.lang.get("screenshot.success");
        let template = template.map_or("Saved screenshot as %s", String::as_str);
        let (before, after) = template.split_once("%s").unwrap_or((template, ""));
        let events = Arc::new(SpanEvents {
            click: Some(ClickEvent::OpenFile(path.to_path_buf())),
            hover: None,
            insertion: None,
        });
        let plain = |text: &str| FlatSpan {
            text: text.to_string(),
            color: WHITE,
            bold: false,
            marks: 0,
            events: None,
        };
        let mut link = plain(&name);
        link.marks = MARK_UNDERLINE;
        link.events = Some(events);
        let mut spans = vec![plain(before), link, plain(after)];
        spans.retain(|span| !span.text.is_empty());
        self.push_now(spans, false, now);
    }

    /// The "[Debug]:" line of an F3 combination; `key` is its text in the language file.
    pub fn debug_feedback(&mut self, key: &str, warning: bool, now: Instant) {
        let span = |text: String, color: u32, bold: bool| FlatSpan {
            events: None,
            text,
            color,
            bold,
            marks: 0,
        };
        let translated = |key: &str| self.lang.get(key).map_or(key, String::as_str).to_string();
        let prefix = if warning { 0xff5555 } else { 0xffff55 };
        let spans = vec![
            span(translated("debug.prefix"), prefix, true),
            span(format!(" {}", translated(key)), 0xffffff, false),
        ];
        self.push_now(spans, false, now);
    }

    /// F3+D: forgets the messages, not what was typed.
    pub fn clear_messages(&mut self) {
        self.messages.clear();
        self.lines.clear();
        self.delayed.clear();
    }

    pub fn copy(&mut self, text: &str) {
        self.clipboard.set(text);
    }

    pub fn player_chat(&mut self, chat: &PlayerChat, now: Instant) {
        if chat.filter_mask == FilterMask::FullyFiltered
            || self.look.visibility != ChatVisibility::Shown
        {
            return;
        }
        let content = if self.enforce_secure_chat && chat.signature.is_none() {
            vec![FlatSpan {
                events: None,
                text: self
                    .lang
                    .get("chat.validation_error")
                    .map_or("Chat validation error", String::as_str)
                    .into(),
                color: 0xff5555,
                bold: false,
                marks: MARK_ITALIC,
            }]
        } else {
            match &chat.unsigned_content {
                Some(component) => flatten(component, &self.lang),
                None => flatten(&Nbt::String(chat.plain_message.clone()), &self.lang),
            }
        };
        let spans = decorate(&chat.chat_type, content, &self.lang, &self.formats);
        let signature = if self.sessions.contains(&chat.sender) {
            chat.signature.clone()
        } else {
            None
        };
        self.push_delayed(spans, signature, false, now);
    }

    pub fn delete(&mut self, packet: &DeleteChat) {
        let PackedSignature::Full(signature) = &packet.signature else {
            return;
        };
        let marker = self.deleted_marker();
        let matches =
            |stored: &Option<Box<[u8; SIGNATURE_LEN]>>| stored.as_ref() == Some(signature);
        for message in self.messages.iter_mut().chain(&mut self.delayed) {
            if matches(&message.signature) {
                message.spans.clone_from(&marker);
            }
        }
        let mut replaced = false;
        self.lines.retain_mut(|line| {
            if !matches(&line.signature) {
                return true;
            }
            if replaced {
                return false;
            }
            replaced = true;
            line.pieces.clone_from(&marker);
            true
        });
    }

    fn deleted_marker(&self) -> Vec<FlatSpan> {
        let text = self
            .lang
            .get(DELETED_KEY)
            .map_or(DELETED_TEXT, String::as_str);
        vec![FlatSpan {
            events: None,
            text: text.into(),
            color: GRAY,
            bold: false,
            marks: 0,
        }]
    }

    pub fn disguised(&mut self, chat: &DisguisedChat, now: Instant) {
        if self.look.visibility != ChatVisibility::Shown {
            return;
        }
        let content = flatten(&chat.message, &self.lang);
        let spans = decorate(&chat.chat_type, content, &self.lang, &self.formats);
        self.push_delayed(spans, None, true, now);
    }

    pub fn set_action_bar_moved(&mut self, moved: bool) {
        self.action_bar_moved = moved;
    }

    /// The action bar line still showing, for the Action bar mod's widget.
    pub fn action_line(&self, now: Instant) -> Option<ActionLine<'_>> {
        let bar = self.action_bar.as_ref()?;
        Some(ActionLine {
            spans: &bar.widget,
            alpha: bar.alpha(now)?,
        })
    }

    pub fn set_action_bar(&mut self, text: &Nbt, now: Instant) {
        let spans = flatten(text, &self.lang);
        if !spans.is_empty() {
            self.action_bar = Some(ActionBar::new(spans, now));
        }
    }

    pub fn chat_suggestions(&mut self, packet: &ChatSuggestions) {
        match packet.action {
            CHAT_SUGGESTION_SET => {
                self.suggestions = packet.entries.clone();
            }
            CHAT_SUGGESTION_ADD => {
                for entry in &packet.entries {
                    if !self.suggestions.contains(entry) {
                        self.suggestions.push(entry.clone());
                    }
                }
            }
            CHAT_SUGGESTION_REMOVE => {
                self.suggestions
                    .retain(|entry| !packet.entries.contains(entry));
            }
            _ => {}
        }
        self.suggestions.truncate(MAX_SERVER_SUGGESTIONS);
    }

    pub fn completions(&mut self, packet: &CommandCompletions) {
        let Some(input) = &mut self.input else {
            return;
        };
        let Some((id, original)) = input.pending.take() else {
            return;
        };
        if id != packet.transaction_id || input.edit.before_cursor() != original {
            return;
        }
        if packet.start < 0 || packet.length < 0 {
            return;
        }
        let (start, length) = (packet.start as usize, packet.length as usize);
        let total = units_of(&original);
        if start > total || length > total - start {
            return;
        }
        if char_index_at_units(&original, start).is_none()
            || char_index_at_units(&original, start + length).is_none()
        {
            return;
        }
        let matches: Vec<String> = packet.matches.iter().map(|m| m.text.clone()).collect();
        if !matches.is_empty() {
            input.list = Some(SuggestList::new(input.edit.text(), start, length, matches))
                .filter(SuggestList::offers);
            input.offered = input.list.is_some();
        }
    }

    pub fn set_commands(&mut self, nodes: Vec<CommandNode>, root: i32, lookups: &RegistryLookups) {
        self.known = KnownNames::new(&nodes, lookups);
        if let Some(input) = &mut self.input {
            input.command = None;
        }
        self.tree = Some(CommandTree::new(nodes, root));
    }

    pub fn set_players(&mut self, names: Vec<String>) {
        self.players = names;
    }

    /// The suggestion request the last edit asks for.
    pub fn take_request(&mut self) -> Option<Send> {
        self.request.take()
    }

    /// The shot harness's server does not answer the request, so nothing waits for it.
    #[cfg(feature = "dev")]
    pub fn drop_request(&mut self) {
        self.request = None;
        if let Some(input) = &mut self.input {
            input.pending = None;
        }
    }

    /// Builds the suggestions for what stands before the cursor. `tab` asks for them even when
    /// they do not open by themselves.
    fn suggest(&mut self, tab: bool) {
        let Some(input) = &mut self.input else {
            return;
        };
        input.list = None;
        input.recalled = None;
        input.pending = None;
        input.offered = false;
        let before = input.edit.before_cursor();
        if !before.starts_with('/') {
            if tab && !before.is_empty() {
                input.list = word_list(&self.players, &self.suggestions, input);
            }
            return;
        }
        if !(tab || self.look.suggest) {
            return;
        }
        let next = self.tree.as_ref().map(|tree| tree.next(&before));
        match next {
            Some(next) if !next.ask => {
                input.list = word_choices(&before, input.edit.text(), next);
                input.offered = input.list.is_some();
            }
            None if !tab => {}
            _ => {
                let id = self.next_completion_id;
                self.next_completion_id = id.wrapping_add(1);
                input.pending = Some((id, before.clone()));
                self.request = Some(Send::TabComplete { id, text: before });
            }
        }
    }

    /// A line out of the history opens no list, but the rest of its first suggestion stands after
    /// it (`1.21.11-shots-suggest`, oracle run 51062826608, frame `history_partial`). Only words
    /// the client knows itself: whether the real one asks the server here was not recorded.
    fn recall(&mut self) {
        let Some(input) = &mut self.input else {
            return;
        };
        input.pending = None;
        let before = input.edit.before_cursor();
        let next = match &self.tree {
            Some(tree) if self.look.suggest && before.starts_with('/') => tree.next(&before),
            _ => Next::default(),
        };
        input.recalled = if next.ask {
            None
        } else {
            word_choices(&before, input.edit.text(), next)
        };
        input.offered = input.recalled.is_some();
    }

    /// Opens or closes the input from the dev shot harness; does nothing when it already is so.
    #[cfg(feature = "dev")]
    pub fn hold_open(&mut self, open: bool, now: Instant) {
        if open && self.input.is_none() {
            self.open("", now);
        } else if !open && self.input.is_some() {
            self.draft = self
                .input
                .as_ref()
                .map(|input| input.edit.text())
                .unwrap_or_default();
            self.input = None;
            self.hover = None;
        }
    }

    pub fn open(&mut self, prefix: &str, now: Instant) {
        let mut edit = TextEdit::new(MAX_CHAT_MESSAGE_CHARS);
        if !prefix.is_empty() {
            edit.insert(prefix);
        } else if !self.draft.is_empty() {
            edit.insert(&self.draft);
        }
        self.history.reset();
        self.input = Some(InputState {
            edit,
            opened_at: now,
            list: None,
            recalled: None,
            pending: None,
            command: None,
            offered: false,
            scroll: 0,
        });
        self.suggest(false);
    }

    /// Wheel notches on the open chat, up positive: seven rows a notch, one with Shift.
    pub fn wheel(&mut self, notches: i32, shift: bool) {
        if let Some(rect) = self.list_rect
            && contains(rect, self.cursor)
            && let Some(list) = self.input.as_mut().and_then(|input| input.list.as_mut())
        {
            list.scroll(-notches.signum() as isize);
            return;
        }
        let step = if shift { 1 } else { SCROLL_ROWS };
        self.scroll_rows(notches.signum() * step);
    }

    fn scroll_rows(&mut self, rows: i32) {
        if self.input.is_none() {
            return;
        }
        let most = self.lines.len().saturating_sub(self.look.lines_open);
        self.scrolled = self.scrolled.saturating_add_signed(rows as isize).min(most);
        if self.scrolled == 0 {
            self.unseen = false;
        }
    }

    pub fn key(
        &mut self,
        code: KeyCode,
        text: Option<&str>,
        ctrl: bool,
        shift: bool,
        repeat: bool,
    ) -> KeyOutcome {
        let Some(input) = &mut self.input else {
            return KeyOutcome::default();
        };
        if self.prompt.is_some() {
            if code == KeyCode::Escape && !repeat {
                self.prompt = None;
            }
            return KeyOutcome::default();
        }
        let mut outcome = KeyOutcome::default();
        let mut close = false;
        let before = (input.edit.text(), input.edit.cursor());
        let mut recompute = true;
        let mut reopen = false;
        let mut recalled = false;
        let mut paged = 0;
        match code {
            KeyCode::Escape if !repeat && input.list.is_some() => {
                input.list = None;
                recompute = false;
            }
            KeyCode::Escape if !repeat => {
                outcome.closed = true;
                close = true;
            }
            KeyCode::Enter | KeyCode::NumpadEnter if !repeat => {
                outcome.send = submit_line(&mut self.history, input);
                outcome.closed = true;
                close = true;
            }
            KeyCode::Tab if !repeat => {
                recompute = false;
                if let Some(list) = &mut input.list {
                    if list.applied {
                        list.select(if shift { -1 } else { 1 });
                    }
                    apply_suggestion(list, &mut input.edit);
                } else {
                    reopen = true;
                }
            }
            KeyCode::PageUp | KeyCode::PageDown => {
                let page = self.look.lines_open.saturating_sub(1) as i32;
                paged = if code == KeyCode::PageUp { page } else { -page };
            }
            KeyCode::ArrowUp | KeyCode::ArrowDown if input.list.is_some() => {
                recompute = false;
                if let Some(list) = &mut input.list {
                    list.select(if code == KeyCode::ArrowUp { -1 } else { 1 });
                    list.applied = false;
                }
            }
            KeyCode::ArrowUp if !repeat => {
                recompute = false;
                let current = input.edit.text();
                if let Some(older) = self.history.older(&current) {
                    let older = older.to_string();
                    input.edit.set(&older);
                    input.edit.end(false);
                    recalled = true;
                }
            }
            KeyCode::ArrowDown if !repeat => {
                recompute = false;
                if let Some(newer) = self.history.newer() {
                    let newer = newer.to_string();
                    input.edit.set(&newer);
                    input.edit.end(false);
                    recalled = true;
                }
            }
            _ => {
                if let Some(edit_key) = text_field::edit_key(code, ctrl) {
                    input.edit.apply(edit_key, ctrl, shift, &mut self.clipboard);
                } else if code == KeyCode::Backspace {
                    input.edit.backspace(ctrl);
                } else if let Some(typed) = text {
                    input.edit.insert(typed);
                }
            }
        }
        if close {
            // Closing with Escape keeps the line as a draft for the next time the chat opens
            // (real 1.21.11 frames: a line left in the box came back); sending clears it.
            self.draft = if code == KeyCode::Escape {
                input.edit.text()
            } else {
                String::new()
            };
            self.input = None;
            self.hover = None;
            self.scrolled = 0;
            self.unseen = false;
            self.request = None;
            self.list_rect = None;
        } else if recompute
            && let Some(input) = &mut self.input
            && (input.edit.text(), input.edit.cursor()) != before
        {
            self.suggest(false);
        }
        if reopen {
            self.suggest(true);
        }
        if recalled {
            self.recall();
        }
        self.scroll_rows(paged);
        outcome
    }

    /// A left click at `cursor` (screen units) on the open chat: a button of
    /// the link prompt, or the click event of the text under the cursor as of
    /// the last drawn frame. With `shift` held that text's insertion goes into the box instead,
    /// and its click event does not run even without one (real run 51207127476).
    pub fn press(&mut self, cursor: (f32, f32), shift: bool) -> ClickOutcome {
        let mut outcome = ClickOutcome::default();
        if self.input.is_none() {
            return outcome;
        }
        if let Some(prompt) = self.prompt.take() {
            let hit = prompt
                .buttons
                .iter()
                .position(|&rect| contains(rect, cursor));
            match hit {
                Some(0) => outcome.open_url = Some(prompt.url),
                Some(1) => self.clipboard.set(&prompt.url),
                Some(_) => {}
                None => self.prompt = Some(prompt),
            }
            return outcome;
        }
        if self.queue_rect.is_some_and(|rect| contains(rect, cursor)) {
            self.show_next_delayed(Instant::now());
            return outcome;
        }
        if let Some(rect) = self.list_rect
            && contains(rect, cursor)
            && let Some(input) = &mut self.input
            && let Some(list) = &mut input.list
        {
            list.selected =
                (list.offset + ((cursor.1 - rect[1]) / ROW) as usize).min(list.items.len() - 1);
            apply_suggestion(list, &mut input.edit);
            return outcome;
        }
        let Some(events) = self.hover.clone() else {
            return outcome;
        };
        if shift {
            if let Some(text) = events.insertion.as_deref().filter(|text| !text.is_empty())
                && let Some(input) = &mut self.input
            {
                input.edit.insert(text);
                self.suggest(false);
            }
            return outcome;
        }
        match events.click.as_ref() {
            Some(ClickEvent::OpenUrl(url)) if crate::links::is_allowed(url) => {
                self.prompt = Some(LinkPrompt {
                    url: url.clone(),
                    buttons: [[0.0; 4]; 3],
                });
            }
            Some(ClickEvent::RunCommand(command)) => {
                let command = command.trim_start_matches('/');
                if !command.is_empty() {
                    outcome.send = Some(Send::Command(command.to_owned()));
                }
            }
            Some(ClickEvent::SuggestCommand(text)) => {
                if let Some(input) = &mut self.input {
                    input.edit.set(text);
                    input.edit.end(false);
                    self.suggest(false);
                }
            }
            Some(ClickEvent::CopyToClipboard(text)) => self.clipboard.set(text),
            Some(ClickEvent::OpenUrl(url)) => {
                log::warn!("refusing to open {}", mako_auth::redact(url));
            }
            Some(ClickEvent::OpenFile(path)) => outcome.open_file = Some(path.clone()),
            Some(ClickEvent::ChangePage(_)) | None => {}
        }
        outcome
    }

    fn wrap(&mut self, ui: &mut Ui, now: Instant) {
        let scale = self.look.scale.max(MIN_SCALE);
        self.release_delayed(now);
        while let Some(message) = self.messages.pop_front() {
            for pieces in wrap_chat_spans(ui, &message.spans, (self.look.width / scale).floor()) {
                self.lines.push_back(Line {
                    pieces,
                    signature: message.signature.clone(),
                    at: message.at,
                    server: message.server,
                });
                // A scrolled view stays on the same text.
                if self.scrolled > 0 {
                    self.scrolled += 1;
                    self.unseen = true;
                }
            }
        }
        while self.lines.len() > MAX_LINES {
            self.lines.pop_front();
        }
        self.scrolled = self
            .scrolled
            .min(self.lines.len().saturating_sub(self.look.lines_open));
    }

    fn fade_alpha(at: Instant, open: bool, now: Instant) -> Option<f32> {
        if open {
            return Some(1.0);
        }
        let age = now.saturating_duration_since(at);
        if age >= CHAT_SHOW {
            return None;
        }
        let t = (CHAT_SHOW - age).as_secs_f32().clamp(0.0, 1.0);
        let alpha = t * t;
        if alpha * 255.0 <= 3.0 {
            None
        } else {
            Some(alpha)
        }
    }

    fn draw_piece(ui: &mut Ui, pen: f32, y: f32, piece: &FlatSpan, alpha: f32) -> f32 {
        let weight = if piece.bold {
            Weight::SemiBold
        } else {
            Weight::Regular
        };
        let color = with_alpha(rgb(piece.color), alpha);
        if ui.has_mc_font() {
            let dark = [color[0] * 0.25, color[1] * 0.25, color[2] * 0.25, color[3]];
            crate::v774_server_hud::draw_span(ui, pen + 1.0, y + 1.0, piece, weight, dark);
        }
        crate::v774_server_hud::draw_span(ui, pen, y, piece, weight, color)
    }

    /// The "[+2 pending line(s)]" row under the chat, in chat space.
    fn draw_queue(&mut self, ui: &mut Ui, bottom: f32) {
        let count = self.delayed.len();
        if self.queue_label.as_ref().is_none_or(|(n, _)| *n != count) {
            let pattern = self
                .lang
                .get("chat.queue")
                .map_or("[+%s pending line(s)]", String::as_str);
            let text = pattern.replacen("%s", &count.to_string(), 1);
            let span = FlatSpan {
                events: None,
                text,
                color: WHITE,
                bold: false,
                marks: 0,
            };
            self.queue_label = Some((count, span));
        }
        let Some((_, label)) = &self.queue_label else {
            return;
        };
        let alpha = QUEUE_ALPHA * self.look.text_alpha;
        Self::draw_piece(ui, TEXT_ORIGIN, bottom + 1.0, label, alpha);
    }

    pub fn draw(&mut self, ui: &mut Ui, now: Instant, cursor: (f32, f32)) {
        self.wrap(ui, now);
        let mut hovered: Option<Arc<SpanEvents>> = None;
        let (width, height) = ui.size();
        let open = self.input.is_some();
        let look = self.look;
        let limit = match (look.visibility, open) {
            (ChatVisibility::Hidden, _) => 0,
            _ if look.scale < MIN_SCALE => 0,
            (_, true) => look.lines_open,
            (_, false) => look.lines_closed,
        };
        // The lines are laid out at full size and then scaled; the cursor goes the other way.
        let scale = look.scale.max(MIN_SCALE);
        let line_cursor = (cursor.0 / scale, cursor.1 / scale);
        // The real client keeps the lines at the same height with the chat open or closed, and
        // rounds it down to a whole chat pixel (real frame at text size 0.75).
        let bottom = ((height - BOTTOM_MARGIN) / scale).floor();
        // Real frames (oracle `chat_default`, `chat_scale`, `chat_size`): the row backgrounds end
        // 12 chat pixels past the chat width, whatever the text size.
        let chat_width = (look.width / scale).floor() + BACKGROUND_EXTRA;
        let skip = if open { self.scrolled } else { 0 };
        // The backgrounds are placed on whole screen pixels before the text is scaled: a scaled soft
        // edge would leave seams between the rows.
        for (row, line) in self.lines.iter().rev().skip(skip).take(limit).enumerate() {
            let Some(fade) = Self::fade_alpha(line.at, open, now) else {
                continue;
            };
            let y = bottom - (row + 1) as f32 * look.line_height;
            let color = rgba(0x000000, look.background_alpha * fade);
            scaled_rect(ui, scale, (0.0, y, chat_width, look.line_height), color);
            if line.server {
                // Real frames (oracle `chat_fade`): a 2 px bar of 0xd0d0d0 at the left edge, as high as the
                // row, fading with the line.
                let bar = (0.0, y, TAG_BAR_WIDTH, look.line_height);
                scaled_rect(ui, scale, bar, rgba(0xd0d0d0, fade));
            }
        }
        let show_queue = !self.delayed.is_empty() && limit > 0;
        if show_queue {
            let area = (QUEUE_LEFT, bottom, (look.width / scale).floor() + 6.0, LINE);
            scaled_rect(ui, scale, area, rgba(0x000000, look.background_alpha));
        }
        if open && limit > 0 && self.lines.len() > limit {
            let (total, shown) = (self.lines.len(), limit);
            let (height, lift) = scrollbar(total, shown, self.scrolled, look.line_height as usize);
            let x = (look.width / scale).ceil() + SCROLLBAR_LEFT;
            let y = bottom - lift - height;
            let colour = if self.unseen { 0xcc3333 } else { 0x3333aa };
            scaled_rect(
                ui,
                scale,
                (x, y, 1.0, height),
                rgba(colour, SCROLLBAR_ALPHA),
            );
            let right = (x + 1.0, y, 1.0, height);
            scaled_rect(ui, scale, right, rgba(0xcccccc, SCROLLBAR_ALPHA));
        }
        let first_vertex = ui.vertex_count();
        for (row, line) in self.lines.iter().rev().skip(skip).take(limit).enumerate() {
            let Some(fade) = Self::fade_alpha(line.at, open, now) else {
                continue;
            };
            let y = bottom - (row + 1) as f32 * look.line_height;
            let alpha = fade * look.text_alpha;
            // Real frames (oracle `chat_default`, `chat_look`): the glyphs sit 1 GUI pixel below the row
            // top at 9 px rows and 3 at 13 px rows, which is `5/9 * row height - 4` rounded down.
            let y = y + (look.line_height * 5.0 / 9.0 - 4.0).floor();
            let row_top = bottom - (row + 1) as f32 * look.line_height;
            let on_row = open
                && self.prompt.is_none()
                && line_cursor.1 >= row_top
                && line_cursor.1 < row_top + look.line_height;
            let mut pen = TEXT_ORIGIN;
            for piece in &line.pieces {
                let start = pen;
                pen += Self::draw_piece(ui, pen, y, piece, alpha);
                if on_row && hovered.is_none() && line_cursor.0 >= start && line_cursor.0 < pen {
                    hovered.clone_from(&piece.events);
                }
            }
        }
        self.queue_rect = None;
        if show_queue {
            self.draw_queue(ui, bottom);
            if open && self.prompt.is_none() {
                self.queue_rect = Some(
                    [QUEUE_LEFT, bottom, chat_width - 2.0 * QUEUE_LEFT, LINE].map(|v| v * scale),
                );
            }
        }
        if scale != 1.0 {
            // Glyph edges that fall on a pixel centre round down on screen, as in the real client.
            let centre = 1.0 / 64.0 / ui.scale() / (1.0 - scale);
            ui.scale_since(first_vertex, (-centre, centre), (scale, scale));
        }
        self.hover = hovered;
        if let Some(bar) = &self.action_bar
            && !self.action_bar_moved
            && let Some(bar_alpha) = bar.alpha(now)
        {
            let total = spans_width(ui, &bar.spans);
            let mut pen = ((width - total) / 2.0).max(0.0);
            let y = height - ACTION_BAR_BOTTOM;
            let backdrop = self.look.backdrop.map(|a| a * bar_alpha);
            crate::v774_titles::text_backdrop(ui, (pen, y), total, 1.0, backdrop);
            for piece in &bar.spans {
                pen += Self::draw_piece(ui, pen, y, piece, bar_alpha);
            }
        }
        let Some(input) = &mut self.input else {
            return;
        };
        if let Some(tree) = &self.tree {
            input.read_command(tree, &self.known, &self.lang);
        }
        let strip_top = height - INPUT_STRIP_HEIGHT;
        ui.rect(2.0, strip_top, width - 4.0, 12.0, rgba(0x000000, 0.5), 0.0);
        let y = strip_top + 2.0;
        // A line wider than the box scrolls so the caret stays inside it.
        let room = width - INPUT_LEFT - INPUT_RIGHT;
        let count = input.edit.len();
        let cursor_at = input.edit.cursor().min(count);
        let mut first = input.scroll.min(cursor_at);
        let mut last = count;
        if ui.text_width(&input.edit.text(), TEXT_SIZE, Weight::Regular) <= room {
            first = 0;
        } else {
            while first < cursor_at
                && ui.text_width(
                    &input.edit.slice(first, cursor_at),
                    TEXT_SIZE,
                    Weight::Regular,
                ) > room
            {
                first += 1;
            }
            last = first;
            while last < count
                && ui.text_width(
                    &input.edit.slice(first, last + 1),
                    TEXT_SIZE,
                    Weight::Regular,
                ) <= room
            {
                last += 1;
            }
        }
        input.scroll = first;
        let shown = input.edit.slice(first, last);
        match &input.command {
            Some((line, _, _, command)) if line.starts_with('/') => {
                let from = byte_at(line, first);
                let mut pen = INPUT_LEFT;
                for (part, color) in command_colours(command, line.len()) {
                    let part = part.start.max(from)..part.end.min(from + shown.len());
                    if part.start < part.end {
                        shadowed_text(ui, pen, y, &line[part.clone()], color);
                        pen += ui.text_width(&line[part], TEXT_SIZE, Weight::Regular);
                    }
                }
            }
            _ => shadowed_text(ui, INPUT_LEFT, y, &shown, INPUT_TEXT),
        }
        if text_field::blink(input.opened_at.elapsed().as_millis()) {
            let cursor_x = INPUT_LEFT
                + ui.text_width(
                    &input.edit.slice(first, cursor_at),
                    TEXT_SIZE,
                    Weight::Regular,
                );
            if cursor_at < count {
                ui.rect(cursor_x, y - 1.0, 1.0, LINE + 1.0, rgb(INPUT_TEXT), 0.0);
            } else {
                shadowed_text(ui, cursor_x, y, "_", INPUT_TEXT);
            }
        }
        let moved = std::mem::replace(&mut self.cursor, cursor) != cursor;
        self.list_rect = None;
        if cursor_at == count
            && let Some(list) = input.list.as_ref().or(input.recalled.as_ref())
        {
            let applied = replace_units(
                &list.original,
                list.start,
                list.length,
                &list.items[list.selected],
            );
            if let Some(rest) = applied.strip_prefix(input.edit.text().as_str()) {
                let pen = INPUT_LEFT
                    + ui.text_width(&input.edit.slice(first, count), TEXT_SIZE, Weight::Regular);
                shadowed_text(ui, pen, y, rest, GHOST);
            }
        }
        if let Some(list) = &mut input.list {
            let widest = *list.width.get_or_insert_with(|| {
                list.items
                    .iter()
                    .map(|item| ui.text_width(item, TEXT_SIZE, Weight::Regular))
                    .fold(0.0, f32::max)
            });
            let typed = char_index_at_units(&list.original, list.start).unwrap_or(0);
            let word_x = INPUT_LEFT
                + ui.text_width(
                    &input.edit.slice(first, typed.clamp(first, count)),
                    TEXT_SIZE,
                    Weight::Regular,
                );
            let w = widest.ceil() + 1.0;
            let x = (word_x - 1.0).min(INPUT_LEFT + room - w).max(0.0);
            let shown = list.shown();
            let top = height - LIST_BOTTOM - shown as f32 * ROW;
            let rect = [x, top, w, shown as f32 * ROW];
            self.list_rect = Some(rect);
            if moved && contains(rect, cursor) {
                let row = list.offset + ((cursor.1 - top) / ROW) as usize;
                if row < list.items.len() && row != list.selected {
                    list.selected = row;
                    list.applied = false;
                }
            }
            let fill = rgba(0x000000, LIST_ALPHA);
            for row in 0..shown {
                let at = top + row as f32 * ROW;
                ui.rect(x, at, w, ROW, fill, 0.0);
                let index = list.offset + row;
                let colour = if index == list.selected {
                    SELECTED
                } else {
                    UNSELECTED
                };
                shadowed_text(ui, x + 1.0, at + 2.0, &list.items[index], colour);
            }
            if list.items.len() > shown {
                let below = list.items.len() - list.offset - shown;
                for (at, hidden) in [(top - 1.0, list.offset), (height - LIST_BOTTOM, below)] {
                    ui.rect(x, at, w, 1.0, fill, 0.0);
                    if hidden > 0 {
                        for dot in (0..w as u32).step_by(2) {
                            ui.rect(x + dot as f32, at, 1.0, 1.0, rgb(0xffffff), 0.0);
                        }
                    }
                }
            }
        } else if input.pending.is_none()
            && let Some((line, _, _, command)) = &input.command
            && let Some(hint) = &command.hint
        {
            let fill = rgba(0x000000, LIST_ALPHA);
            match hint {
                Hint::Errors(lines) => {
                    for (row, text) in lines.iter().enumerate() {
                        let top = height - LIST_BOTTOM - (row + 1) as f32 * ROW;
                        ui.rect(0.0, top, width, ROW, fill, 0.0);
                        shadowed_text(ui, 0.0, top + 2.0, text, COMMAND_ERROR);
                    }
                }
                Hint::Usage { at, lines } => {
                    let widest = lines
                        .iter()
                        .map(|text| ui.text_width(text, TEXT_SIZE, Weight::Regular))
                        .fold(0.0, f32::max);
                    let before = &line[byte_at(line, first).min(*at)..*at];
                    let word_x = INPUT_LEFT + ui.text_width(before, TEXT_SIZE, Weight::Regular);
                    let w = widest.ceil() + 2.0;
                    let x = (word_x.min(width - widest.ceil()) - 1.0).max(0.0);
                    for (row, text) in lines.iter().enumerate() {
                        let top = height - LIST_BOTTOM - (row + 1) as f32 * ROW;
                        ui.rect(x, top, w, ROW, fill, 0.0);
                        shadowed_text(ui, x + 1.0, top + 2.0, text, COMMAND_WORD);
                    }
                }
            }
        }
        self.draw_overlays(ui, cursor);
    }

    /// The item under the mouse in the chat: the caller draws its tooltip, which needs the
    /// registries and the item list.
    pub fn hovered_item(&self) -> Option<Arc<SpanEvents>> {
        self.hover.clone().filter(|events| {
            events
                .hover
                .as_ref()
                .is_some_and(|hover| hover.item.is_some())
        })
    }

    fn draw_overlays(&mut self, ui: &mut Ui, cursor: (f32, f32)) {
        let (width, height) = ui.size();
        if let Some(events) = self.hover.clone()
            && let Some(hover) = &events.hover
            && hover.item.is_none()
        {
            let max = (width / 2.0).max(HOVER_MIN_WIDTH);
            let stale = !matches!(
                &self.hover_layout,
                Some(layout) if Arc::ptr_eq(&layout.events, &events) && layout.width == max
            );
            if stale {
                let lines = hover
                    .lines
                    .iter()
                    .flat_map(|line| wrap_spans(ui, line, max))
                    .collect();
                self.hover_layout = Some(HoverLayout {
                    events: events.clone(),
                    width: max,
                    lines,
                });
            }
            if let Some(layout) = &self.hover_layout {
                draw_tooltip(ui, &layout.lines, cursor);
            }
        }
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        ui.rect(0.0, 0.0, width, height, rgba(0x000000, 0.7), 0.0);
        let lang = &self.lang;
        let label =
            |key: &str, fallback: &'static str| lang.get(key).map_or(fallback, String::as_str);
        let top = height / 2.0 - 40.0;
        let lines = [
            (
                label(
                    "chat.link.confirm",
                    "Are you sure you want to open the following website?",
                ),
                top,
                WHITE,
            ),
            (prompt.url.as_str(), top + 14.0, GRAY),
            (
                label(
                    "chat.link.warning",
                    "Never open links from people you don't trust!",
                ),
                top + 28.0,
                0xff5555,
            ),
        ];
        for (text, y, color) in lines {
            let text_width = ui.text_width(text, TEXT_SIZE, Weight::Regular);
            let x = ((width - text_width) / 2.0).max(PROMPT_MARGIN);
            ui.set_clip(Some((PROMPT_MARGIN, y, width - 2.0 * PROMPT_MARGIN, LINE)));
            ui.text(x, y, text, TEXT_SIZE, Weight::Regular, rgb(color));
            ui.set_clip(None);
        }
        let labels = [
            label("gui.yes", "Yes"),
            label("chat.copy", "Copy to Clipboard"),
            label("gui.no", "No"),
        ];
        let total = 3.0 * PROMPT_BUTTON_WIDTH + 2.0 * PROMPT_BUTTON_GAP;
        let left = (width - total) / 2.0;
        for (index, label) in labels.into_iter().enumerate() {
            let x = left + index as f32 * (PROMPT_BUTTON_WIDTH + PROMPT_BUTTON_GAP);
            let rect = [x, top + 48.0, PROMPT_BUTTON_WIDTH, PROMPT_BUTTON_HEIGHT];
            prompt.buttons[index] = rect;
            let shade = if contains(rect, cursor) {
                0x6f6f6f
            } else {
                0x3f3f3f
            };
            ui.rect(rect[0], rect[1], rect[2], rect[3], rgb(shade), 0.0);
            let label_width = ui.text_width(label, TEXT_SIZE, Weight::Regular);
            ui.text(
                x + (PROMPT_BUTTON_WIDTH - label_width) / 2.0,
                rect[1] + (PROMPT_BUTTON_HEIGHT - LINE) / 2.0,
                label,
                TEXT_SIZE,
                Weight::Regular,
                rgb(WHITE),
            );
        }
    }
}

/// Text with the game font's drop shadow (a quarter of the colour, one pixel down and right).
pub(crate) fn shadowed_text(ui: &mut Ui, x: f32, y: f32, text: &str, color: u32) {
    if ui.has_mc_font() {
        let shadow = (color & 0xfcfcfc) >> 2;
        ui.text(
            x + 1.0,
            y + 1.0,
            text,
            TEXT_SIZE,
            Weight::Regular,
            rgb(shadow),
        );
    }
    ui.text(x, y, text, TEXT_SIZE, Weight::Regular, rgb(color));
}

fn contains(rect: [f32; 4], point: (f32, f32)) -> bool {
    point.0 >= rect[0]
        && point.0 < rect[0] + rect[2]
        && point.1 >= rect[1]
        && point.1 < rect[1] + rect[3]
}

/// The tooltip box and its text, the same for every tooltip of the game: lines 10 apart with
/// 2 more under the first, at the cursor plus (12, -12), on a box 4 wider than the text on
/// every side (measured on the real client's item, offer, tab and map tooltips, runs
/// 50515828661, 50489123115 and 50498370824).
pub fn draw_tooltip(ui: &mut Ui, lines: &[Vec<FlatSpan>], cursor: (f32, f32)) {
    draw_tooltip_around(ui, lines, cursor, (0.0, 0.0));
}

/// [`draw_tooltip`] with room for a drawing of size `part` under the first line
/// (a bundle's contents). Returns where the drawing's top left corner goes.
pub fn draw_tooltip_around(
    ui: &mut Ui,
    lines: &[Vec<FlatSpan>],
    cursor: (f32, f32),
    part: (f32, f32),
) -> (f32, f32) {
    if lines.is_empty() {
        return (0.0, 0.0);
    }
    let widest = lines
        .iter()
        .map(|line| spans_width(ui, line))
        .fold(part.0, f32::max);
    let (x, y, w, h) = tooltip_rect(widest, lines.len(), part.1, cursor, ui.size());
    draw_tooltip_box(ui, x, y, w, h);
    for (row, line) in lines.iter().enumerate() {
        let mut pen = x + TOOLTIP_PAD;
        let below = if row > 0 {
            TOOLTIP_TITLE_GAP + part.1
        } else {
            0.0
        };
        let line_y = y + TOOLTIP_PAD + row as f32 * TOOLTIP_PITCH + below;
        for piece in line {
            pen += ChatOverlay::draw_piece(ui, pen, line_y, piece, 1.0);
        }
    }
    (
        x + TOOLTIP_PAD + ((widest - part.0) / 2.0).floor(),
        y + TOOLTIP_PAD + TOOLTIP_PITCH + TOOLTIP_TITLE_GAP,
    )
}

/// Where the box goes: left of the cursor when the text would leave the screen on the right,
/// but not left of 4, and its text no lower than 3 above the bottom edge, even if the top then
/// leaves the screen (short, tall and over-wide tooltips of run 51054841142).
fn tooltip_rect(
    text_width: f32,
    lines: usize,
    part_height: f32,
    cursor: (f32, f32),
    screen: (f32, f32),
) -> (f32, f32, f32, f32) {
    // One line takes its glyph height alone; more take the pitch each, the gap included.
    let text_height = if lines == 1 && part_height == 0.0 {
        TOOLTIP_PITCH - TOOLTIP_TITLE_GAP
    } else {
        lines as f32 * TOOLTIP_PITCH + part_height
    };
    // The real client's mouse position is a whole GUI pixel.
    let cursor = (cursor.0.floor(), cursor.1.floor());
    let mut x = cursor.0 + 12.0;
    if x + text_width > screen.0 {
        x = (x - 24.0 - text_width).max(4.0);
    }
    let y = (cursor.1 - 12.0).min(screen.1 - text_height - 3.0);
    (
        x - TOOLTIP_PAD,
        y - TOOLTIP_PAD,
        text_width + 2.0 * TOOLTIP_PAD,
        text_height + 2.0 * TOOLTIP_PAD,
    )
}

/// The dark box with its corner pixels cut away and, one pixel inside it, the purple outline
/// fading from 80,0,255 to 40,0,127 (31 % opaque).
fn draw_tooltip_box(ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
    let back = rgba(0x100010, 0.94);
    ui.rect(x + 1.0, y, w - 2.0, 1.0, back, 0.0);
    ui.rect(x, y + 1.0, w, h - 2.0, back, 0.0);
    ui.rect(x + 1.0, y + h - 1.0, w - 2.0, 1.0, back, 0.0);
    let (from, to) = (rgba(0x5000ff, 0.31), rgba(0x28007f, 0.31));
    ui.rect(x + 1.0, y + 1.0, w - 2.0, 1.0, from, 0.0);
    ui.rect(x + 1.0, y + h - 2.0, w - 2.0, 1.0, to, 0.0);
    ui.gradient_rect((x + 1.0, y + 2.0, 1.0, h - 4.0), (from, to), 0.0);
    ui.gradient_rect((x + w - 2.0, y + 2.0, 1.0, h - 4.0), (from, to), 0.0);
}

fn with_alpha(color: Color, alpha: f32) -> Color {
    [color[0], color[1], color[2], color[3] * alpha]
}

fn weight_of(bold: bool) -> Weight {
    if bold {
        Weight::SemiBold
    } else {
        Weight::Regular
    }
}

pub fn spans_width(ui: &mut Ui, spans: &[FlatSpan]) -> f32 {
    spans
        .iter()
        .map(|piece| ui.text_width(&piece.text, TEXT_SIZE, weight_of(piece.bold)))
        .sum()
}

fn push_wrapped(piece: &mut String, span: &FlatSpan, lines: &mut [Vec<FlatSpan>]) {
    if piece.is_empty() {
        return;
    }
    if let Some(last) = lines.last_mut() {
        push_piece(piece, &style_of_span(span), last);
    }
    piece.clear();
}

/// Splits `spans` at newlines and wraps them at word boundaries.
pub fn wrap_spans(ui: &mut Ui, spans: &[FlatSpan], wrap_width: f32) -> Vec<Vec<FlatSpan>> {
    wrap_spans_with(ui, spans, wrap_width, false)
}

/// Like `wrap_spans` with the chat's quirk: a line that breaks at a space gives the space to the
/// start of the next line (real 1.21.11 chat frames, oracle `chat_default`).
pub fn wrap_chat_spans(ui: &mut Ui, spans: &[FlatSpan], wrap_width: f32) -> Vec<Vec<FlatSpan>> {
    wrap_spans_with(ui, spans, wrap_width, true)
}

fn wrap_spans_with(
    ui: &mut Ui,
    spans: &[FlatSpan],
    wrap_width: f32,
    keep_space: bool,
) -> Vec<Vec<FlatSpan>> {
    let mut lines: Vec<Vec<FlatSpan>> = vec![Vec::new()];
    let mut width = 0.0f32;
    let mut at_line_start = true;
    for span in spans {
        let weight = weight_of(span.bold);
        let mut piece = String::new();
        let mut word = String::new();
        let mut word_width = 0.0f32;
        let flush_word = |word: &mut String,
                          word_width: &mut f32,
                          piece: &mut String,
                          width: &mut f32,
                          at_line_start: &mut bool,
                          lines: &mut Vec<Vec<FlatSpan>>| {
            if word.is_empty() {
                return;
            }
            if *width + *word_width > wrap_width && !*at_line_start {
                if keep_space {
                    if piece.ends_with(' ') {
                        piece.pop();
                    } else if let Some(last) = lines.last_mut().and_then(|line| line.last_mut())
                        && last.text.ends_with(' ')
                    {
                        last.text.pop();
                    }
                }
                push_wrapped(piece, span, lines);
                lines.push(Vec::new());
                *width = 0.0;
                *at_line_start = true;
                if keep_space {
                    // The indent does not count against the chat width (real frame `chat_size`).
                    piece.push(' ');
                    *at_line_start = false;
                }
            }
            piece.push_str(word);
            *width += *word_width;
            *at_line_start = false;
            word.clear();
            *word_width = 0.0;
        };
        for c in span.text.chars() {
            if c == '\n' {
                flush_word(
                    &mut word,
                    &mut word_width,
                    &mut piece,
                    &mut width,
                    &mut at_line_start,
                    &mut lines,
                );
                push_wrapped(&mut piece, span, &mut lines);
                lines.push(Vec::new());
                width = 0.0;
                at_line_start = true;
                continue;
            }
            let advance = ui.text_width(c.to_string().as_str(), TEXT_SIZE, weight);
            if c == ' ' {
                flush_word(
                    &mut word,
                    &mut word_width,
                    &mut piece,
                    &mut width,
                    &mut at_line_start,
                    &mut lines,
                );
                if !at_line_start {
                    piece.push(' ');
                    width += advance;
                }
                continue;
            }
            word.push(c);
            word_width += advance;
            if word_width > wrap_width {
                for wc in word.drain(..) {
                    let advance = ui.text_width(wc.to_string().as_str(), TEXT_SIZE, weight);
                    if width + advance > wrap_width && !at_line_start {
                        push_wrapped(&mut piece, span, &mut lines);
                        lines.push(Vec::new());
                        width = 0.0;
                    }
                    piece.push(wc);
                    width += advance;
                    at_line_start = false;
                }
                word_width = 0.0;
            }
        }
        flush_word(
            &mut word,
            &mut word_width,
            &mut piece,
            &mut width,
            &mut at_line_start,
            &mut lines,
        );
        push_wrapped(&mut piece, span, &mut lines);
    }
    lines
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::hud::clientbound::CompletionMatch;

    use super::*;

    fn spans_plain(spans: &[FlatSpan]) -> String {
        spans.iter().map(|span| span.text.as_str()).collect()
    }

    fn lang() -> HashMap<String, String> {
        [
            ("chat.type.text".to_string(), "<%s> %s".to_string()),
            ("chat.type.emote".to_string(), "* %s %s".to_string()),
            (
                "multiplayer.player.joined".to_string(),
                "%s joined the game".to_string(),
            ),
            ("swap".to_string(), "%2$s then %1$s".to_string()),
        ]
        .into_iter()
        .collect()
    }

    fn compound(entries: Vec<(&str, Nbt)>) -> Nbt {
        Nbt::Compound(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        )
    }

    fn text(s: &str) -> Nbt {
        Nbt::String(s.into())
    }

    #[test]
    fn a_saved_screenshot_is_an_underlined_link_to_the_file() {
        let mut overlay = ChatOverlay::new(lang());
        let path = Path::new("/tmp/shots/2026-01-01_10.00.00.png");
        overlay.screenshot_saved(path, Instant::now());
        let spans = &overlay.messages.back().unwrap().spans;
        assert_eq!(spans[0].text, "Saved screenshot as ");
        assert_eq!(spans[1].text, "2026-01-01_10.00.00.png");
        assert_eq!(spans[1].marks, MARK_UNDERLINE);
        let click = spans[1].events.as_ref().unwrap().click.clone();
        assert_eq!(click, Some(ClickEvent::OpenFile(path.to_path_buf())));
    }

    #[test]
    fn a_translation_short_of_arguments_shows_its_pattern() {
        assert_eq!(arguments_needed("%s: %s"), 2);
        assert_eq!(arguments_needed("%2$s and %1$s, 100%%"), 2);
        assert_eq!(arguments_needed("100%% sure"), 0);
    }

    #[test]
    fn italic_underline_and_strikethrough_come_from_json_and_legacy_codes() {
        let component = compound(vec![
            ("text", text("a ")),
            ("italic", Nbt::Byte(1)),
            (
                "extra",
                Nbt::List(vec![
                    compound(vec![("text", text("b")), ("underlined", Nbt::Byte(1))]),
                    compound(vec![("text", text("c")), ("italic", Nbt::Byte(0))]),
                ]),
            ),
        ]);
        let marks: Vec<u8> = flatten(&component, &lang())
            .iter()
            .map(|s| s.marks)
            .collect();
        assert_eq!(marks, [MARK_ITALIC, MARK_ITALIC | MARK_UNDERLINE, 0]);
        let obf = flatten(&text("\u{a7}kx\u{a7}cy"), &lang());
        assert_eq!(obf[0].marks, MARK_OBFUSCATED);
        assert_eq!(obf[1].marks, 0);
        let legacy = flatten(&text("\u{a7}ox\u{a7}my\u{a7}cz"), &lang());
        let marks: Vec<u8> = legacy.iter().map(|s| s.marks).collect();
        // A colour code clears every format, as in vanilla.
        assert_eq!(marks, [MARK_ITALIC, MARK_ITALIC | MARK_STRIKE, 0]);
    }

    #[test]
    fn flatten_reads_text_extra_colors_and_bold() {
        let component = compound(vec![
            ("text", text("Hello ")),
            (
                "extra",
                Nbt::List(vec![
                    compound(vec![("text", text("world")), ("color", text("red"))]),
                    compound(vec![
                        ("text", text("!")),
                        ("color", text("#12ab34")),
                        ("bold", Nbt::Byte(1)),
                    ]),
                ]),
            ),
        ]);
        let spans = flatten(&component, &lang());
        assert_eq!(
            spans,
            vec![
                FlatSpan {
                    events: None,
                    text: "Hello ".into(),
                    color: WHITE,
                    bold: false,
                    marks: 0,
                },
                FlatSpan {
                    events: None,
                    text: "world".into(),
                    color: 0xff5555,
                    bold: false,
                    marks: 0,
                },
                FlatSpan {
                    events: None,
                    text: "!".into(),
                    color: 0x12ab34,
                    bold: true,
                    marks: 0,
                },
            ]
        );
    }

    #[test]
    fn flatten_resolves_translations_with_positional_arguments() {
        let component = compound(vec![
            ("translate", text("multiplayer.player.joined")),
            ("color", text("yellow")),
            (
                "with",
                Nbt::List(vec![compound(vec![
                    ("text", text("Steve")),
                    ("color", text("green")),
                ])]),
            ),
        ]);
        let spans = flatten(&component, &lang());
        assert_eq!(
            spans,
            vec![
                FlatSpan {
                    events: None,
                    text: "Steve".into(),
                    color: 0x55ff55,
                    bold: false,
                    marks: 0,
                },
                FlatSpan {
                    events: None,
                    text: " joined the game".into(),
                    color: 0xffff55,
                    bold: false,
                    marks: 0,
                },
            ]
        );
        let swap = compound(vec![
            ("translate", text("swap")),
            ("with", Nbt::List(vec![text("a"), text("b")])),
        ]);
        assert_eq!(spans_plain(&flatten(&swap, &lang())), "b then a");
    }

    #[test]
    fn flatten_splits_legacy_section_sign_codes() {
        let spans = flatten(&text("\u{a7}cWarn\u{a7}l!\u{a7}r ok"), &lang());
        assert_eq!(
            spans,
            vec![
                FlatSpan {
                    events: None,
                    text: "Warn".into(),
                    color: 0xff5555,
                    bold: false,
                    marks: 0,
                },
                FlatSpan {
                    events: None,
                    text: "!".into(),
                    color: 0xff5555,
                    bold: true,
                    marks: 0,
                },
                FlatSpan {
                    events: None,
                    text: " ok".into(),
                    color: WHITE,
                    bold: false,
                    marks: 0,
                },
            ]
        );
    }

    #[test]
    fn flatten_caps_hostile_depth_and_span_count() {
        let mut deep = text("leaf");
        for _ in 0..MAX_DEPTH + 4 {
            deep = compound(vec![("extra", Nbt::List(vec![deep]))]);
        }
        assert!(flatten(&deep, &lang()).is_empty());
        let wide = compound(vec![(
            "extra",
            Nbt::List((0..600).map(|_| text("x")).collect()),
        )]);
        assert!(flatten(&wide, &lang()).len() <= MAX_SPANS);
    }

    #[test]
    fn unknown_translation_keys_print_the_key_and_arguments() {
        let component = compound(vec![
            ("translate", text("some.missing.key")),
            ("with", Nbt::List(vec![text("one"), text("two")])),
        ]);
        assert_eq!(
            spans_plain(&flatten(&component, &lang())),
            "some.missing.key one two"
        );
    }

    fn open_overlay() -> ChatOverlay {
        let mut overlay = ChatOverlay::new(lang());
        overlay.open("", Instant::now());
        overlay
    }

    fn type_text(overlay: &mut ChatOverlay, text: &str) {
        overlay.key(KeyCode::KeyA, Some(text), false, false, false);
    }

    fn press(overlay: &mut ChatOverlay, code: KeyCode) -> KeyOutcome {
        overlay.key(code, None, false, false, false)
    }

    #[test]
    fn enter_sends_a_message_and_closes() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "hello there");
        let outcome = press(&mut overlay, KeyCode::Enter);
        assert!(outcome.closed);
        assert!(!overlay.is_open());
        assert_eq!(outcome.send, Some(Send::Message("hello there".into())));
    }

    #[test]
    fn a_slash_line_sends_a_command_without_the_slash() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "/kill all");
        let outcome = press(&mut overlay, KeyCode::Enter);
        assert_eq!(outcome.send, Some(Send::Command("kill all".into())));
        let mut bare = open_overlay();
        type_text(&mut bare, "/");
        assert_eq!(press(&mut bare, KeyCode::Enter).send, None);
    }

    #[test]
    fn escape_cancels_without_sending() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "draft");
        let outcome = press(&mut overlay, KeyCode::Escape);
        assert!(outcome.closed);
        assert_eq!(outcome.send, None);
        assert!(!overlay.is_open());
    }

    #[test]
    fn empty_and_blank_input_send_nothing() {
        let mut overlay = open_overlay();
        assert_eq!(press(&mut overlay, KeyCode::Enter).send, None);
        let mut blank = open_overlay();
        type_text(&mut blank, "   ");
        assert_eq!(press(&mut blank, KeyCode::Enter).send, None);
    }

    #[test]
    fn typing_is_capped_at_the_vanilla_length_limit() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, &"a".repeat(300));
        let outcome = press(&mut overlay, KeyCode::Enter);
        match outcome.send {
            Some(Send::Message(text)) => assert_eq!(text.encode_utf16().count(), 256),
            other => panic!("expected a capped message, got {other:?}"),
        }
    }

    #[test]
    fn arrows_walk_the_history_and_restore_the_draft() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "first");
        press(&mut overlay, KeyCode::Enter);
        overlay.open("", Instant::now());
        type_text(&mut overlay, "second");
        press(&mut overlay, KeyCode::Enter);
        overlay.open("", Instant::now());
        type_text(&mut overlay, "draft");
        press(&mut overlay, KeyCode::ArrowUp);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "second");
        press(&mut overlay, KeyCode::ArrowUp);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "first");
        press(&mut overlay, KeyCode::ArrowDown);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "second");
        press(&mut overlay, KeyCode::ArrowDown);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "draft");
    }

    /// As in oracle run 51062826608, frames `history`, `history_partial` and
    /// `history_partial_tab`.
    #[test]
    fn a_recalled_command_shows_its_first_suggestion_without_a_list() {
        let mut overlay = open_overlay();
        let nodes = crate::v774_command_line::nodes_from_json(&serde_json::json!([
            {"name": "", "children": [1]},
            {"name": "gamemode", "children": [2]},
            {"name": "gamemode", "parser": 42, "run": true}
        ]));
        overlay.set_commands(nodes, 0, &RegistryLookups::empty());
        for line in ["/gamemode c", "/gamemode creative"] {
            type_text(&mut overlay, line);
            press(&mut overlay, KeyCode::Enter);
            overlay.open("", Instant::now());
        }
        let mut ui = Ui::new();
        press(&mut overlay, KeyCode::ArrowUp);
        assert!(overlay.input.as_ref().unwrap().recalled.is_none());
        press(&mut overlay, KeyCode::ArrowUp);
        draw(&mut overlay, &mut ui, Instant::now());
        let input = overlay.input.as_ref().unwrap();
        assert_eq!(input.edit.text(), "/gamemode c");
        assert!(input.list.is_none());
        let first = input.recalled.as_ref().unwrap();
        assert_eq!(first.items[first.selected], "creative");
        let (_, _, _, command) = input.command.as_ref().unwrap();
        assert!(matches!(command.hint, Some(Hint::Usage { at: 10, .. })));
        press(&mut overlay, KeyCode::Tab);
        let input = overlay.input.as_ref().unwrap();
        assert!(input.recalled.is_none() && input.list.is_some());
        press(&mut overlay, KeyCode::Escape);
        assert!(overlay.input.as_ref().unwrap().recalled.is_none());
        assert!(overlay.take_request().is_none());
    }

    fn completion_match(text: &str) -> CompletionMatch {
        CompletionMatch {
            text: text.into(),
            tooltip: None,
        }
    }

    #[test]
    fn a_command_completion_applies_and_cycles() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "/he");
        assert_eq!(overlay.take_request(), None);
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(
            overlay.take_request(),
            Some(Send::TabComplete {
                id: 0,
                text: "/he".into()
            })
        );
        overlay.completions(&CommandCompletions {
            transaction_id: 0,
            start: 1,
            length: 2,
            matches: vec![completion_match("help"), completion_match("hero")],
        });
        let line = |overlay: &ChatOverlay| overlay.input.as_ref().unwrap().edit.text();
        assert_eq!(line(&overlay), "/he");
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(line(&overlay), "/help");
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(line(&overlay), "/hero");
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(line(&overlay), "/help");
        overlay.key(KeyCode::Tab, None, false, true, false);
        assert_eq!(line(&overlay), "/hero");
        press(&mut overlay, KeyCode::ArrowUp);
        assert_eq!(line(&overlay), "/hero");
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(line(&overlay), "/help");
        assert!(!press(&mut overlay, KeyCode::Escape).closed);
        assert!(press(&mut overlay, KeyCode::Escape).closed);
    }

    #[test]
    fn a_command_tree_opens_the_list_while_typing() {
        let mut overlay = open_overlay();
        let word = |name: &str, children: Vec<i32>| CommandNode {
            kind: u8::from(!name.is_empty()),
            executable: true,
            restricted: false,
            children,
            redirect: None,
            name: (!name.is_empty()).then(|| name.to_string()),
            parser: None,
            properties: mako_protocol::v774::play::CommandProperties::None,
            suggestion: None,
        };
        let nodes = vec![
            word("", vec![1, 2]),
            word("say", vec![]),
            word("seed", vec![]),
        ];
        overlay.set_commands(nodes, 0, &RegistryLookups::empty());
        type_text(&mut overlay, "/s");
        let items = |overlay: &ChatOverlay| {
            let list = overlay.input.as_ref().unwrap().list.as_ref();
            list.map(|list| list.items.clone())
        };
        assert_eq!(items(&overlay), Some(vec!["say".into(), "seed".into()]));
        press(&mut overlay, KeyCode::ArrowDown);
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "/seed");
        press(&mut overlay, KeyCode::Backspace);
        assert_eq!(items(&overlay), Some(vec!["seed".into()]));
        type_text(&mut overlay, "x");
        assert_eq!(items(&overlay), None);
        assert_eq!(overlay.take_request(), None);
    }

    /// Real frames (oracle run 51201583581, `gam` and `give`): the lines above the box wait for the
    /// list to close.
    #[test]
    fn a_closed_list_makes_room_for_the_usage() {
        let mut overlay = open_overlay();
        let nodes = crate::v774_command_line::nodes_from_json(&serde_json::json!([
            {"name": "", "children": [1, 3]},
            {"name": "gamemode", "children": [2]},
            {"name": "gamemode", "parser": 42, "run": true},
            {"name": "gamerule"}
        ]));
        overlay.set_commands(nodes, 0, &RegistryLookups::empty());
        type_text(&mut overlay, "/gamemode ");
        let mut ui = Ui::new();
        let now = Instant::now();
        draw(&mut overlay, &mut ui, now);
        assert!(overlay.input.as_ref().unwrap().list.is_some());
        press(&mut overlay, KeyCode::Escape);
        draw(&mut overlay, &mut ui, now);
        let input = overlay.input.as_ref().unwrap();
        let (_, _, offered, command) = input.command.as_ref().unwrap();
        assert!(input.list.is_none() && *offered);
        let usage = Hint::Usage {
            at: 10,
            lines: vec!["<gamemode>".into()],
        };
        assert_eq!(command.hint, Some(usage));
    }

    #[test]
    fn an_edit_invalidates_the_cycle_and_restarts_completion() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "/he");
        press(&mut overlay, KeyCode::Tab);
        overlay.completions(&CommandCompletions {
            transaction_id: 0,
            start: 1,
            length: 2,
            matches: vec![completion_match("help")],
        });
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "/help");
        press(&mut overlay, KeyCode::Backspace);
        overlay.take_request();
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(
            overlay.take_request(),
            Some(Send::TabComplete {
                id: 1,
                text: "/hel".into()
            })
        );
    }

    #[test]
    fn stale_and_hostile_completions_are_dropped() {
        let mut overlay = open_overlay();
        type_text(&mut overlay, "/he");
        press(&mut overlay, KeyCode::Tab);
        for (id, start, length) in [(9, 1, 2), (0, -1, 2), (0, 2, 99), (0, 1, 3)] {
            overlay.completions(&CommandCompletions {
                transaction_id: id,
                start,
                length,
                matches: vec![completion_match("help")],
            });
            assert!(overlay.input.as_ref().unwrap().list.is_none());
        }
    }

    #[test]
    fn server_suggestions_complete_plain_chat_words() {
        let mut overlay = open_overlay();
        overlay.chat_suggestions(&ChatSuggestions {
            action: CHAT_SUGGESTION_SET,
            entries: vec!["Alex".into(), "Steve".into(), "Steven".into()],
        });
        type_text(&mut overlay, "hi st");
        press(&mut overlay, KeyCode::Tab);
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "hi Steve");
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "hi Steven");
        overlay.chat_suggestions(&ChatSuggestions {
            action: CHAT_SUGGESTION_REMOVE,
            entries: vec!["Steve".into(), "Steven".into()],
        });
        press(&mut overlay, KeyCode::Backspace);
        type_text(&mut overlay, "a");
        press(&mut overlay, KeyCode::Tab);
        press(&mut overlay, KeyCode::Tab);
        assert_eq!(overlay.input.as_ref().unwrap().edit.text(), "hi Stevea");
    }

    #[test]
    fn tab_on_an_empty_line_does_nothing() {
        let mut overlay = open_overlay();
        let outcome = press(&mut overlay, KeyCode::Tab);
        assert_eq!(outcome.send, None);
        assert!(!outcome.closed);
    }

    #[test]
    fn the_action_bar_mod_takes_the_line_from_the_chat() {
        let now = Instant::now();
        let mut overlay = open_overlay();
        overlay.system(
            &compound(vec![("text", text("hi")), ("color", text("red"))]),
            true,
            now,
        );
        let line = overlay.action_line(now).unwrap();
        assert_eq!((line.spans[0].text.as_str(), line.alpha), ("hi", 1.0));
        assert!(overlay.action_line(now + ACTION_BAR_SHOW).is_none());
    }

    #[test]
    fn messages_fade_after_ten_seconds_unless_open() {
        let now = Instant::now();
        assert_eq!(ChatOverlay::fade_alpha(now, false, now), Some(1.0));
        assert_eq!(
            ChatOverlay::fade_alpha(now, false, now + Duration::from_millis(9000)),
            Some(1.0)
        );
        assert_eq!(
            ChatOverlay::fade_alpha(now, false, now + Duration::from_millis(9500)),
            Some(0.25)
        );
        assert_eq!(
            ChatOverlay::fade_alpha(now, false, now + Duration::from_millis(9950)),
            None
        );
        assert_eq!(ChatOverlay::fade_alpha(now, false, now + CHAT_SHOW), None);
        assert_eq!(
            ChatOverlay::fade_alpha(now, true, now + CHAT_SHOW * 2),
            Some(1.0)
        );
    }

    fn line_texts(overlay: &ChatOverlay) -> Vec<String> {
        overlay
            .lines
            .iter()
            .map(|line| spans_plain(&line.pieces))
            .collect()
    }

    fn draw(overlay: &mut ChatOverlay, ui: &mut Ui, now: Instant) {
        ui.begin(1280, 720, 3.0);
        overlay.draw(ui, now, (-1.0, -1.0));
    }

    #[test]
    fn a_scrolled_chat_keeps_its_place_when_a_line_arrives() {
        let mut overlay = ChatOverlay::new(lang());
        let now = Instant::now();
        for i in 0..50 {
            overlay.system(&text(&format!("m{i}")), false, now);
        }
        let mut ui = Ui::new();
        overlay.open("", now);
        draw(&mut overlay, &mut ui, now);
        overlay.wheel(1, false);
        overlay.wheel(3, true);
        assert_eq!((overlay.scrolled, overlay.unseen), (8, false));
        overlay.system(&text("new"), false, now);
        draw(&mut overlay, &mut ui, now);
        assert_eq!((overlay.scrolled, overlay.unseen), (9, true));
        overlay.wheel(-1, false);
        overlay.wheel(-1, false);
        assert_eq!((overlay.scrolled, overlay.unseen), (0, false));
        // 51 rows, 20 shown.
        for _ in 0..9 {
            overlay.wheel(1, false);
        }
        assert_eq!(overlay.scrolled, 31);
        assert_eq!(scrollbar(100, 20, 0, 9), (36.0, 0.0));
        assert_eq!(scrollbar(100, 20, 80, 9), (36.0, 144.0));
    }

    #[test]
    fn system_chat_routes_between_the_list_and_the_action_bar() {
        let mut overlay = ChatOverlay::new(lang());
        let now = Instant::now();
        overlay.system(&text("plain note"), false, now);
        overlay.system(&text("bar note"), true, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(line_texts(&overlay), vec!["plain note".to_string()]);
        assert!(overlay.action_bar.is_some());
        overlay.system(
            &compound(vec![("text", text("colored")), ("color", text("red"))]),
            false,
            now,
        );
        draw(&mut overlay, &mut ui, now);
        assert_eq!(
            line_texts(&overlay),
            vec!["plain note".to_string(), "colored".to_string()]
        );
        let last = overlay.lines.back().unwrap();
        assert_eq!(last.pieces[0].color, 0xff5555);
    }

    #[test]
    fn the_line_history_is_capped() {
        let mut overlay = ChatOverlay::new(lang());
        let now = Instant::now();
        for i in 0..(MAX_LINES + 30) {
            overlay.system(&text(&format!("m{i}")), false, now);
        }
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(overlay.lines.len(), MAX_LINES);
        assert_eq!(
            line_texts(&overlay).last().unwrap(),
            &format!("m{}", MAX_LINES + 29)
        );
    }

    #[test]
    fn long_messages_wrap_to_the_chat_width() {
        let mut overlay = ChatOverlay::new(lang());
        let now = Instant::now();
        overlay.system(&text(&"word ".repeat(80)), false, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert!(overlay.lines.len() > 1);
        for line in &overlay.lines {
            assert!(spans_width(&mut ui, &line.pieces) <= WRAP_WIDTH + TEXT_SIZE);
        }
    }

    #[test]
    fn drawing_emits_backgrounds_text_and_the_input_strip() {
        let mut overlay = ChatOverlay::new(lang());
        let now = Instant::now();
        overlay.system(&text("hello"), false, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        let closed_quads = ui.vertex_count() / 4;
        assert!(closed_quads >= 2);
        overlay.open("", now);
        draw(&mut overlay, &mut ui, now);
        assert!(ui.vertex_count() / 4 > closed_quads);
    }

    fn player_chat(message: &str) -> PlayerChat {
        PlayerChat {
            global_index: 0,
            sender: 0,
            index: 0,
            signature: None,
            plain_message: message.into(),
            timestamp: 0,
            salt: 0,
            previous_messages: Vec::new(),
            unsigned_content: None,
            filter_mask: FilterMask::PassThrough,
            chat_type: ChatTypeBound {
                chat_type: ChatTypeHolder::Registry(0),
                name: compound(vec![("text", text("Steve")), ("color", text("green"))]),
                target_name: None,
            },
        }
    }

    #[test]
    fn player_chat_is_decorated_with_the_sender_name() {
        let mut overlay = ChatOverlay::new(lang());
        let now = Instant::now();
        overlay.player_chat(&player_chat("hi all"), now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(line_texts(&overlay), vec!["<Steve> hi all".to_string()]);
        let pieces = &overlay.lines.back().unwrap().pieces;
        assert!(pieces.iter().any(|piece| piece.color == 0x55ff55));
        let mut filtered = player_chat("hidden");
        filtered.filter_mask = FilterMask::FullyFiltered;
        let count = overlay.lines.len();
        overlay.player_chat(&filtered, now);
        draw(&mut overlay, &mut ui, now);
        assert_eq!(overlay.lines.len(), count);
    }

    #[test]
    fn unsigned_content_replaces_the_message_body() {
        let mut overlay = ChatOverlay::new(lang());
        let now = Instant::now();
        let mut chat = player_chat("raw");
        chat.unsigned_content = Some(compound(vec![
            ("text", text("styled body")),
            ("color", text("aqua")),
        ]));
        overlay.player_chat(&chat, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(
            line_texts(&overlay),
            vec!["<Steve> styled body".to_string()]
        );
        assert!(
            overlay
                .lines
                .back()
                .unwrap()
                .pieces
                .iter()
                .any(|p| p.color == 0x55ffff)
        );
    }

    fn registry_overlay() -> ChatOverlay {
        use mako_protocol::v774::configuration::RegistryEntry;

        let mut lang = lang();
        lang.insert(
            "commands.message.display.incoming".into(),
            "%s whispers to you: %s".into(),
        );
        lang.insert("custom.key".into(), "%s|%s|%s".into());
        let strings = |names: &[&str]| Nbt::List(names.iter().map(|name| text(name)).collect());
        let registry = Registry {
            id: "minecraft:chat_type".into(),
            entries: vec![
                RegistryEntry {
                    id: "minecraft:chat".into(),
                    data: Some(compound(vec![(
                        "chat",
                        compound(vec![
                            ("translation_key", text("chat.type.text")),
                            ("parameters", strings(&["sender", "content"])),
                        ]),
                    )])),
                },
                RegistryEntry {
                    id: "minecraft:msg_command_incoming".into(),
                    data: None,
                },
                RegistryEntry {
                    id: "example:custom".into(),
                    data: Some(compound(vec![(
                        "chat",
                        compound(vec![
                            ("translation_key", text("custom.key")),
                            ("parameters", strings(&["target", "content", "sender"])),
                            ("style", compound(vec![("color", text("gold"))])),
                        ]),
                    )])),
                },
                RegistryEntry {
                    id: "example:unknown".into(),
                    data: None,
                },
            ],
        };
        let mut overlay = ChatOverlay::new(lang);
        overlay.set_chat_formats(chat_formats(&registry));
        overlay
    }

    fn typed_chat(id: i32) -> PlayerChat {
        let mut chat = player_chat("hello");
        chat.chat_type.chat_type = ChatTypeHolder::Registry(id);
        chat.chat_type.target_name = Some(text("Alex"));
        chat
    }

    #[test]
    fn registry_chat_types_pick_their_translation_and_parameters() {
        let mut overlay = registry_overlay();
        let now = Instant::now();
        for id in [0, 1, 2, 3, 99, -1] {
            overlay.player_chat(&typed_chat(id), now);
        }
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(
            line_texts(&overlay),
            vec![
                "<Steve> hello".to_string(),
                "Steve whispers to you: hello".to_string(),
                "Alex|hello|Steve".to_string(),
                "<Steve> hello".to_string(),
                "<Steve> hello".to_string(),
                "<Steve> hello".to_string(),
            ]
        );
        let lines: Vec<_> = overlay.lines.iter().collect();
        assert!(lines[1].pieces.iter().any(|piece| piece.color == GRAY));
        assert!(lines[2].pieces.iter().any(|piece| piece.color == 0xffaa00));
    }

    fn signed_chat(message: &str, seed: u8) -> PlayerChat {
        let mut chat = player_chat(message);
        chat.signature = Some(Box::new([seed; SIGNATURE_LEN]));
        chat
    }

    fn delete_packet(seed: u8) -> DeleteChat {
        DeleteChat {
            signature: PackedSignature::Full(Box::new([seed; SIGNATURE_LEN])),
        }
    }

    #[test]
    fn delete_chat_replaces_a_drawn_message_with_the_marker() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        overlay.player_chat(&signed_chat("keep", 1), now);
        overlay.player_chat(&signed_chat("remove", 2), now);
        overlay.player_chat(&player_chat("unsigned"), now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        overlay.delete(&delete_packet(2));
        assert_eq!(
            line_texts(&overlay),
            vec![
                "<Steve> keep".to_string(),
                DELETED_TEXT.to_string(),
                "<Steve> unsigned".to_string(),
            ]
        );
        assert_eq!(overlay.lines[1].pieces[0].color, GRAY);
    }

    #[test]
    fn delete_chat_reaches_messages_that_are_not_wrapped_yet() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        overlay.player_chat(&signed_chat("gone soon", 4), now);
        overlay.delete(&delete_packet(4));
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(line_texts(&overlay), vec![DELETED_TEXT.to_string()]);
    }

    #[test]
    fn delete_chat_collapses_wrapped_lines_and_ignores_unknown_signatures() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        overlay.player_chat(&signed_chat(&"word ".repeat(80), 5), now);
        overlay.player_chat(&signed_chat("after", 6), now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert!(overlay.lines.len() > 2);
        overlay.delete(&delete_packet(9));
        overlay.delete(&DeleteChat {
            signature: PackedSignature::Id(0),
        });
        assert!(overlay.lines.len() > 2);
        overlay.delete(&delete_packet(5));
        assert_eq!(
            line_texts(&overlay),
            vec![DELETED_TEXT.to_string(), "<Steve> after".to_string()]
        );
    }

    #[test]
    fn the_deleted_marker_uses_the_language_file_when_it_has_one() {
        let mut lang = lang();
        lang.insert(DELETED_KEY.into(), "Removed.".into());
        let mut overlay = ChatOverlay::new(lang);
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        overlay.player_chat(&signed_chat("x", 3), now);
        overlay.delete(&delete_packet(3));
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(line_texts(&overlay), vec!["Removed.".to_string()]);
    }

    #[test]
    fn default_chat_settings_keep_the_vanilla_look() {
        assert_eq!(
            ChatLook::from_options(&GameOptions::default()),
            ChatLook::default()
        );
    }

    #[test]
    fn text_backgrounds_leave_the_chat_only_when_asked() {
        use crate::v774_settings::Setting;
        let mut options = GameOptions::default();
        assert_eq!(ChatLook::from_options(&options).backdrop, None);
        options.modern.set(Setting::BackgroundForChatOnly, 0.0);
        options.modern.set(Setting::TextBackgroundOpacity, 0.9);
        assert_eq!(ChatLook::from_options(&options).backdrop, Some(0.9));
    }

    /// The colour of the first row background of a one line chat drawn with these options.
    fn first_background(options: &GameOptions) -> [f32; 4] {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        overlay.set_look(ChatLook::from_options(options));
        let now = Instant::now();
        overlay.system(&text("hello"), false, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        ui.vertex_color(0).unwrap()
    }

    #[test]
    fn background_opacity_sets_the_row_background_alpha() {
        use crate::v774_settings::Setting;
        let mut options = GameOptions::default();
        let default = first_background(&options);
        assert!((default[3] - 0.5).abs() < 1e-4);
        options.modern.set(Setting::TextBackgroundOpacity, 0.25);
        let quarter = first_background(&options);
        assert!((quarter[3] - 0.25).abs() < 1e-4);
        options.modern.set(Setting::TextBackgroundOpacity, 0.0);
        assert_eq!(ChatLook::from_options(&options).background_alpha, 0.0);
        // Chat Opacity is the text alpha: 0.1 + 0.9 * opacity.
        options.chat_opacity = 0.0;
        assert!((ChatLook::from_options(&options).text_alpha - 0.1).abs() < 1e-6);
        options.chat_opacity = 1.0;
        assert!((ChatLook::from_options(&options).text_alpha - 1.0).abs() < 1e-6);
    }

    #[test]
    fn text_size_scales_the_chat_around_its_bottom_left() {
        let mut options = GameOptions::default();
        let look = ChatLook::from_options(&options);
        assert_eq!(look.scale, 1.0);
        let draw_text = |options: &GameOptions, line: &str| {
            let mut overlay = ChatOverlay::new(lang());
            overlay.set_chat_session(0, true);
            overlay.set_look(ChatLook::from_options(options));
            let now = Instant::now();
            overlay.system(&text(line), false, now);
            let mut ui = Ui::new();
            ui.begin(1280, 720, 3.0);
            overlay.draw(&mut ui, now, (-1.0, -1.0));
            ui.extent_since(0).unwrap()
        };
        let draw_rows = |options: &GameOptions| draw_text(options, "hello");
        let full = draw_rows(&options);
        options.chat_scale = 0.5;
        let half = draw_rows(&options);
        // The row background is the widest and tallest thing drawn: width 320 and 9 high.
        assert!((full[2] - 332.0).abs() < 1.5, "{full:?}");
        // 320 / 0.5 + 12 chat pixels at half size: 326 on screen.
        assert!((half[2] - 326.0).abs() < 1.5, "{half:?}");
        assert!((half[3] - full[3] / 2.0).abs() < 1.0, "{half:?} {full:?}");
        // Bottom left stays put.
        assert!((half[1] + half[3] - (full[1] + full[3])).abs() < 1.0);
        assert!((half[0] - full[0]).abs() < 1.0);
        // 200 GUI px above the bottom is 266.67 chat pixels: the rows end at 266, so 199.5.
        options.chat_scale = 0.75;
        let three_quarters = draw_text(&options, " ");
        assert!(
            // 266 chat pixels are screen pixel 598.5, snapped to 599, plus the soft edge.
            (three_quarters[1] + three_quarters[3] - 200.0).abs() < 0.1,
            "{three_quarters:?}"
        );
        options.chat_scale = 0.0;
        assert_eq!(ChatLook::from_options(&options).scale, 0.0);
        options.chat_scale = f32::NAN;
        assert_eq!(ChatLook::from_options(&options).scale, 1.0);
    }

    #[test]
    fn a_wrap_at_half_size_fits_twice_the_width() {
        let mut options = GameOptions::default();
        options.chat_scale = 0.5;
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        overlay.set_look(ChatLook::from_options(&options));
        let now = Instant::now();
        overlay.system(&text(&"word ".repeat(80)), false, now);
        let mut full = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        full.system(&text(&"word ".repeat(80)), false, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        draw(&mut full, &mut ui, now);
        assert!(overlay.lines.len() < full.lines.len());
    }

    #[test]
    fn chat_delay_lets_one_player_message_through_at_a_time() {
        use crate::v774_settings::Setting;
        let mut options = GameOptions::default();
        options.modern.set(Setting::ChatDelay, 2.0);
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        overlay.set_look(ChatLook::from_options(&options));
        assert_eq!(overlay.look.delay, Duration::from_secs(2));
        let now = Instant::now();
        overlay.player_chat(&player_chat("one"), now);
        overlay.player_chat(&player_chat("two"), now);
        overlay.player_chat(&player_chat("three"), now);
        overlay.system(&text("system"), false, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now + Duration::from_millis(1900));
        assert_eq!(overlay.lines.len(), 2);
        assert_eq!(overlay.delayed.len(), 2);
        assert_eq!(
            overlay.queue_label.as_ref().unwrap().1.text,
            "[+2 pending line(s)]"
        );
        let later = now + Duration::from_secs(2);
        draw(&mut overlay, &mut ui, later);
        assert_eq!(overlay.delayed.len(), 1);
        // The fade starts when it shows, not when it arrived.
        assert_eq!(overlay.lines.back().unwrap().at, later);
    }

    #[test]
    fn a_click_on_the_pending_row_shows_the_next_message() {
        use crate::v774_settings::Setting;
        let mut options = GameOptions::default();
        options.modern.set(Setting::ChatDelay, 6.0);
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        overlay.set_look(ChatLook::from_options(&options));
        let now = Instant::now();
        overlay.player_chat(&player_chat("one"), now);
        overlay.player_chat(&player_chat("two"), now);
        overlay.open("", now);
        let mut ui = Ui::new();
        ui.begin(854, 480, 2.0);
        overlay.draw(&mut ui, now, (20.0, 204.0));
        overlay.press((20.0, 204.0), false);
        assert!(overlay.delayed.is_empty());
    }

    #[test]
    fn commands_only_drops_player_chat_and_hidden_draws_nothing() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let mut options = GameOptions::default();
        options.chat_visibility = ChatVisibility::CommandsOnly;
        overlay.set_look(ChatLook::from_options(&options));
        let now = Instant::now();
        overlay.player_chat(&player_chat("hi all"), now);
        overlay.system(&text("server note"), false, now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(line_texts(&overlay), vec!["server note".to_string()]);
    }

    fn event_component(text_value: &str, action: &str, key: &str, value: &str) -> Nbt {
        compound(vec![
            ("text", text(text_value)),
            (
                "click_event",
                compound(vec![("action", text(action)), (key, text(value))]),
            ),
        ])
    }

    fn draw_at(overlay: &mut ChatOverlay, ui: &mut Ui, now: Instant, cursor: (f32, f32)) {
        ui.begin(1280, 720, 3.0);
        overlay.draw(ui, now, cursor);
    }

    const ROW_BOTTOM: f32 = 240.0 - BOTTOM_MARGIN;

    fn row_y(row: usize) -> f32 {
        ROW_BOTTOM - (row as f32 + 0.5) * LINE
    }

    #[test]
    fn the_cursor_picks_the_text_run_it_is_over() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        let message = compound(vec![
            ("text", text("ab")),
            (
                "extra",
                Nbt::List(vec![event_component("cd", "run_command", "command", "/go")]),
            ),
        ]);
        overlay.system(&message, false, now);
        overlay.open("", now);
        let mut ui = Ui::new();
        draw_at(&mut overlay, &mut ui, now, (0.0, 0.0));
        let ab = ui.text_width("ab", TEXT_SIZE, Weight::Regular);
        let cd = ui.text_width("cd", TEXT_SIZE, Weight::Regular);
        let y = row_y(0);
        draw_at(&mut overlay, &mut ui, now, (TEXT_ORIGIN + ab - 0.5, y));
        assert!(overlay.hover.is_none());
        draw_at(&mut overlay, &mut ui, now, (TEXT_ORIGIN + ab + 0.5, y));
        assert!(overlay.hover.is_some());
        draw_at(&mut overlay, &mut ui, now, (TEXT_ORIGIN + ab + cd + 0.5, y));
        assert!(overlay.hover.is_none());
        draw_at(
            &mut overlay,
            &mut ui,
            now,
            (TEXT_ORIGIN + ab + 0.5, y - LINE),
        );
        assert!(overlay.hover.is_none());
        draw_at(&mut overlay, &mut ui, now, (TEXT_ORIGIN + ab + 0.5, y));
        let outcome = overlay.press((TEXT_ORIGIN + ab + 0.5, y), false);
        assert_eq!(outcome.send, Some(Send::Command("go".into())));
    }

    #[test]
    fn wrapped_lines_keep_the_event_on_every_row() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        let long = "word ".repeat(80);
        overlay.system(
            &event_component(&long, "copy_to_clipboard", "value", "x"),
            false,
            now,
        );
        overlay.open("", now);
        let mut ui = Ui::new();
        draw_at(&mut overlay, &mut ui, now, (0.0, 0.0));
        assert!(overlay.lines.len() > 2);
        for row in 0..3 {
            draw_at(&mut overlay, &mut ui, now, (TEXT_ORIGIN + 1.0, row_y(row)));
            assert!(overlay.hover.is_some(), "row {row}");
        }
        draw_at(&mut overlay, &mut ui, now, (TEXT_ORIGIN + 1.0, row_y(0)));
        assert!(overlay.hover.is_some());
    }

    #[test]
    fn a_closed_chat_has_nothing_to_hover() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        overlay.system(
            &event_component("hi", "run_command", "command", "go"),
            false,
            now,
        );
        let mut ui = Ui::new();
        draw_at(
            &mut overlay,
            &mut ui,
            now,
            (TEXT_ORIGIN + 1.0, 240.0 - BOTTOM_MARGIN - 4.0),
        );
        assert!(overlay.hover.is_none());
        assert_eq!(overlay.press((3.0, 3.0), false), ClickOutcome::default());
    }

    #[test]
    fn suggest_command_fills_the_input() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        overlay.system(
            &event_component("hi", "suggest_command", "command", "/msg Bob "),
            false,
            now,
        );
        overlay.open("", now);
        let mut ui = Ui::new();
        draw_at(&mut overlay, &mut ui, now, (TEXT_ORIGIN + 1.0, row_y(0)));
        assert_eq!(
            overlay.press((TEXT_ORIGIN + 1.0, row_y(0)), false),
            ClickOutcome::default()
        );
        let sent = overlay.key(KeyCode::Enter, None, false, false, false);
        assert_eq!(sent.send, Some(Send::Command("msg Bob".into())));
    }

    /// The cases and results of the real run 51207127476 (scene `1.21.11-shots-insertion`).
    #[test]
    fn a_shift_click_inserts_the_insertion_and_skips_the_click_event() {
        let insertion = |value: &str| ("insertion", text(value));
        let click = |value: &str| {
            let suggest = vec![
                ("action", text("suggest_command")),
                ("command", text(value)),
            ];
            ("click_event", compound(suggest))
        };
        let long: String = (0..80).map(|n| format!("{n:03} ")).collect();
        let cases = [
            (vec![insertion("Hello")], "abcHellof"),
            (vec![insertion("both"), click("SUGGESTED")], "abcbothf"),
            (vec![click("CLICKED")], "abcdef"),
            (vec![insertion(""), click("EMPTY")], "abcdef"),
            (
                vec![insertion("a\nb\u{a7}cc\td\u{1f600}e")],
                "abcabccd\u{1f600}ef",
            ),
            (vec![insertion(&long)], &format!("abc{}f", &long[..252])),
        ];
        for (fields, expected) in cases {
            let mut overlay = open_overlay();
            let mut ui = Ui::new();
            ui.begin(500, 300, 1.0);
            let now = Instant::now();
            let component = compound([vec![("text", text("[Row]"))], fields].concat());
            overlay.system(&component, false, now);
            type_text(&mut overlay, "abcdef");
            overlay.key(KeyCode::ArrowLeft, None, false, false, false);
            overlay.key(KeyCode::ArrowLeft, None, false, true, false);
            overlay.key(KeyCode::ArrowLeft, None, false, true, false);
            let cursor = (10.0, row_y(0));
            draw_at(&mut overlay, &mut ui, now, cursor);
            assert_eq!(overlay.press(cursor, true), ClickOutcome::default());
            assert_eq!(overlay.input.as_ref().unwrap().edit.text(), expected);
        }
    }

    fn open_prompt(url: &str) -> (ChatOverlay, Ui, Instant) {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        overlay.system(&event_component("link", "open_url", "url", url), false, now);
        overlay.open("", now);
        let mut ui = Ui::new();
        let at = (TEXT_ORIGIN + 1.0, row_y(0));
        draw_at(&mut overlay, &mut ui, now, at);
        overlay.press(at, false);
        draw_at(&mut overlay, &mut ui, now, (0.0, 0.0));
        (overlay, ui, now)
    }

    fn button_center(overlay: &ChatOverlay, index: usize) -> (f32, f32) {
        let rect = overlay.prompt.as_ref().unwrap().buttons[index];
        (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
    }

    #[test]
    fn open_url_asks_before_anything_opens() {
        let (mut overlay, _ui, _now) = open_prompt("https://example.com/a");
        assert!(overlay.prompt.is_some());
        let yes = button_center(&overlay, 0);
        assert_eq!(
            overlay.press(yes, false).open_url.as_deref(),
            Some("https://example.com/a")
        );
        assert!(overlay.prompt.is_none());
    }

    #[test]
    fn the_prompt_can_be_declined_or_escaped() {
        let (mut overlay, _ui, _now) = open_prompt("https://example.com/a");
        let no = button_center(&overlay, 2);
        assert_eq!(overlay.press(no, false), ClickOutcome::default());
        assert!(overlay.prompt.is_none());
        let (mut overlay, _ui, _now) = open_prompt("https://example.com/a");
        assert_eq!(overlay.press((1.0, 1.0), false), ClickOutcome::default());
        assert!(overlay.prompt.is_some());
        let outcome = overlay.key(KeyCode::Escape, None, false, false, false);
        assert!(!outcome.closed);
        assert!(overlay.prompt.is_none());
        assert!(overlay.is_open());
    }

    #[test]
    fn copy_closes_the_prompt_without_opening() {
        let (mut overlay, _ui, _now) = open_prompt("https://example.com/a");
        let copy = button_center(&overlay, 1);
        assert_eq!(overlay.press(copy, false), ClickOutcome::default());
        assert!(overlay.prompt.is_none());
    }

    #[test]
    fn links_that_are_not_web_addresses_never_prompt() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        overlay.system(
            &event_component("x", "open_url", "url", "file:///etc/passwd"),
            false,
            now,
        );
        overlay.open("", now);
        let mut ui = Ui::new();
        let at = (TEXT_ORIGIN + 1.0, row_y(0));
        draw_at(&mut overlay, &mut ui, now, at);
        assert_eq!(overlay.press(at, false), ClickOutcome::default());
        assert!(overlay.prompt.is_none());
    }

    #[test]
    fn hover_tooltips_draw_once_and_reuse_their_layout() {
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_chat_session(0, true);
        let now = Instant::now();
        let message = compound(vec![
            ("text", text("tip")),
            (
                "hover_event",
                compound(vec![
                    ("action", text("show_text")),
                    ("value", text("hello")),
                ]),
            ),
        ]);
        overlay.system(&message, false, now);
        overlay.open("", now);
        let mut ui = Ui::new();
        let at = (TEXT_ORIGIN + 1.0, row_y(0));
        draw_at(&mut overlay, &mut ui, now, (0.0, 0.0));
        let quiet = ui.vertex_count();
        draw_at(&mut overlay, &mut ui, now, at);
        assert!(ui.vertex_count() > quiet);
        let first = Arc::as_ptr(&overlay.hover_layout.as_ref().unwrap().events);
        draw_at(&mut overlay, &mut ui, now, at);
        assert_eq!(
            first,
            Arc::as_ptr(&overlay.hover_layout.as_ref().unwrap().events)
        );
    }

    #[test]
    fn enforced_secure_chat_replaces_unsigned_text_with_the_validation_error() {
        let now = Instant::now();
        let mut overlay = ChatOverlay::new(lang());
        overlay.set_enforce_secure_chat(true);
        overlay.player_chat(&player_chat("hello"), now);
        overlay.player_chat(&signed_chat("signed", 1), now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        assert_eq!(
            line_texts(&overlay),
            vec![
                "<Steve> Chat validation error".to_string(),
                "<Steve> signed".to_string()
            ]
        );
    }

    #[test]
    fn delete_chat_ignores_players_without_a_chat_session() {
        let now = Instant::now();
        let mut overlay = ChatOverlay::new(lang());
        overlay.player_chat(&signed_chat("stays", 3), now);
        let mut ui = Ui::new();
        draw(&mut overlay, &mut ui, now);
        overlay.delete(&delete_packet(3));
        assert_eq!(line_texts(&overlay), vec!["<Steve> stays".to_string()]);
    }

    #[test]
    fn a_senders_messages_must_arrive_without_a_gap() {
        let mut order = ChatOrder::default();
        assert!(order.accept(1, 0));
        assert!(order.accept(1, 1));
        assert!(order.accept(2, 0), "another sender has its own count");
        assert!(!order.accept(1, 3));
        order.reset(1);
        assert!(order.accept(1, 0));
        assert!(!ChatOrder::default().accept(9, 5));
    }

    #[test]
    fn tooltip_boxes_match_the_real_client() {
        let screen = (427.0, 240.0);
        let cursor = (213.0, 120.0);
        // One line, as over an item: 16 high around text at the cursor plus (12, -12).
        assert_eq!(
            tooltip_rect(52.0, 1, 0.0, cursor, screen),
            (221.0, 104.0, 60.0, 16.0)
        );
        // Three and four lines: the enchanting offers' 38 and 48.
        assert_eq!(tooltip_rect(52.0, 3, 0.0, cursor, screen).3, 38.0);
        assert_eq!(tooltip_rect(52.0, 4, 0.0, cursor, screen).3, 48.0);
        // No room on the right: left of the cursor.
        assert_eq!(tooltip_rect(100.0, 1, 0.0, (400.0, 120.0), screen).0, 284.0);
        // Never below 3 from the bottom.
        assert_eq!(tooltip_rect(52.0, 4, 0.0, (100.0, 235.0), screen).1, 193.0);
    }
}
