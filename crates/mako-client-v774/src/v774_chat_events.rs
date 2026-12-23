//! Click and hover events of 1.21.11 chat components.
//!
//! Field names follow the Minecraft Wiki "Text component format": `click_event`
//! and `hover_event` with an `action` and per-action fields. The pre-1.21.5
//! `clickEvent` / `hoverEvent` spellings with `value` or `contents` still parse.

use std::collections::HashMap;
use std::sync::Arc;

use mako_protocol::v774::nbt::Nbt;

use crate::v774_chat::{FlatSpan, flatten, walk_hover};

const GRAY: u32 = 0xaaaaaa;
const DARK_PURPLE: u32 = 0xaa00aa;
const MAX_LORE_LINES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClickEvent {
    OpenUrl(String),
    RunCommand(String),
    SuggestCommand(String),
    CopyToClipboard(String),
    /// The client's own messages only (a saved screenshot); never read from a server.
    OpenFile(std::path::PathBuf),
    /// Written books only: jump to this page (1 is the first).
    ChangePage(i32),
}

/// A tooltip, already translated and split into lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverEvent {
    pub lines: Vec<Vec<FlatSpan>>,
    /// An item: its tooltip is built from this when drawn, `lines` standing in for an
    /// item the client does not know.
    pub item: Option<HoverItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HoverItem {
    pub id: String,
    pub count: i32,
    pub components: Option<Nbt>,
}

impl Eq for HoverItem {}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SpanEvents {
    pub click: Option<ClickEvent>,
    pub hover: Option<HoverEvent>,
    /// What a click with Shift puts into the chat box.
    pub insertion: Option<String>,
}

pub fn same_events(a: &Option<Arc<SpanEvents>>, b: &Option<Arc<SpanEvents>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

fn field<'a>(tag: &'a Nbt, names: &[&str]) -> Option<&'a Nbt> {
    names.iter().find_map(|name| tag.get(name))
}

fn string_field(tag: &Nbt, names: &[&str]) -> Option<String> {
    field(tag, names)?.as_str().map(str::to_owned)
}

fn click_event(tag: &Nbt) -> Option<ClickEvent> {
    let event = field(tag, &["click_event", "clickEvent"])?;
    let action = event.get("action")?.as_str()?;
    match action {
        "open_url" => string_field(event, &["url", "value"]).map(ClickEvent::OpenUrl),
        "run_command" => string_field(event, &["command", "value"]).map(ClickEvent::RunCommand),
        "suggest_command" => {
            string_field(event, &["command", "value"]).map(ClickEvent::SuggestCommand)
        }
        "copy_to_clipboard" => string_field(event, &["value"]).map(ClickEvent::CopyToClipboard),
        "change_page" => match field(event, &["page", "value"])? {
            Nbt::Int(page) => Some(*page),
            Nbt::Short(page) => Some(i32::from(*page)),
            Nbt::Byte(page) => Some(i32::from(*page)),
            Nbt::String(page) => page.parse().ok(),
            _ => None,
        }
        .map(ClickEvent::ChangePage),
        _ => None,
    }
}

fn split_lines(spans: Vec<FlatSpan>) -> Vec<Vec<FlatSpan>> {
    let mut lines: Vec<Vec<FlatSpan>> = vec![Vec::new()];
    for span in spans {
        let mut parts = span.text.split('\n');
        if let Some(first) = parts.next()
            && !first.is_empty()
            && let Some(line) = lines.last_mut()
        {
            line.push(FlatSpan {
                text: first.to_owned(),
                ..span.clone()
            });
        }
        for part in parts {
            lines.push(Vec::new());
            if !part.is_empty()
                && let Some(line) = lines.last_mut()
            {
                line.push(FlatSpan {
                    text: part.to_owned(),
                    ..span.clone()
                });
            }
        }
    }
    lines
}

fn text_hover(event: &Nbt, lang: &HashMap<String, String>, depth: usize) -> Option<HoverEvent> {
    let value = field(event, &["value", "contents"])?;
    let mut spans = Vec::new();
    walk_hover(value, lang, depth, &mut spans);
    let lines = split_lines(spans);
    lines
        .iter()
        .any(|line| !line.is_empty())
        .then_some(HoverEvent { lines, item: None })
}

fn translated(lang: &HashMap<String, String>, kinds: &[&str], id: &str) -> Option<String> {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    kinds
        .iter()
        .find_map(|kind| lang.get(&format!("{kind}.{namespace}.{path}")))
        .cloned()
}

fn item_hover(event: &Nbt, lang: &HashMap<String, String>) -> Option<HoverEvent> {
    let item = match field(event, &["contents", "value"]) {
        Some(inner @ Nbt::Compound(_)) => inner,
        Some(Nbt::String(id)) => {
            let name = translated(lang, &["item", "block"], id).unwrap_or_else(|| id.clone());
            return Some(HoverEvent {
                lines: vec![vec![plain(name, 0xffffff)]],
                item: Some(HoverItem {
                    id: id.clone(),
                    count: 1,
                    components: None,
                }),
            });
        }
        _ => event,
    };
    let id = item.get("id")?.as_str()?;
    let components = item.get("components").or_else(|| item.get("tag"));
    let component = |names: &[&str]| components.and_then(|map| field(map, names));
    let mut lines = Vec::new();
    let named = component(&["minecraft:custom_name", "custom_name"])
        .or_else(|| component(&["minecraft:item_name", "item_name"]))
        .map(|name| flatten(name, lang))
        .filter(|spans| !spans.is_empty());
    lines.push(named.unwrap_or_else(|| {
        let name = translated(lang, &["item", "block"], id).unwrap_or_else(|| id.to_owned());
        vec![plain(name, 0xffffff)]
    }));
    if let Some(Nbt::List(lore)) = component(&["minecraft:lore", "lore"]) {
        for line in lore.iter().take(MAX_LORE_LINES) {
            let mut spans = crate::v774_chat::flatten_in(line, lang, DARK_PURPLE);
            if spans.is_empty() {
                spans.push(plain(String::new(), DARK_PURPLE));
            }
            lines.push(spans);
        }
    }
    let count = match item.get("count") {
        Some(Nbt::Int(count)) => *count,
        Some(Nbt::Byte(count)) => i32::from(*count),
        _ => 1,
    };
    Some(HoverEvent {
        lines,
        item: Some(HoverItem {
            id: id.to_owned(),
            count,
            components: item.get("components").cloned(),
        }),
    })
}

fn plain(text: String, color: u32) -> FlatSpan {
    FlatSpan {
        text,
        color,
        bold: false,
        marks: 0,
        events: None,
    }
}

pub fn format_uuid(tag: &Nbt) -> Option<String> {
    match tag {
        Nbt::String(text) => Some(text.clone()),
        Nbt::IntArray(ints) if ints.len() == 4 => {
            let hex: String = ints
                .iter()
                .map(|part| format!("{:08x}", *part as u32))
                .collect();
            Some(format!(
                "{}-{}-{}-{}-{}",
                &hex[0..8],
                &hex[8..12],
                &hex[12..16],
                &hex[16..20],
                &hex[20..32]
            ))
        }
        _ => None,
    }
}

fn entity_hover(event: &Nbt, lang: &HashMap<String, String>) -> Option<HoverEvent> {
    let entity = match field(event, &["contents", "value"]) {
        Some(inner @ Nbt::Compound(_)) => inner,
        _ => event,
    };
    let legacy = entity.get("type").is_some();
    let kind = string_field(entity, &["type"]).or_else(|| string_field(entity, &["id"]))?;
    let uuid = entity
        .get("uuid")
        .or_else(|| legacy.then(|| entity.get("id")).flatten())
        .and_then(format_uuid)?;
    let mut lines = Vec::new();
    if let Some(name) = entity.get("name") {
        let spans = flatten(name, lang);
        if !spans.is_empty() {
            lines.push(spans);
        }
    }
    let type_name = translated(lang, &["entity"], &kind).unwrap_or_else(|| kind.clone());
    let pattern = lang
        .get("gui.entity_tooltip.type")
        .map_or("Type: %s", String::as_str);
    lines.push(vec![plain(pattern.replacen("%s", &type_name, 1), 0xffffff)]);
    lines.push(vec![plain(uuid, GRAY)]);
    Some(HoverEvent { lines, item: None })
}

fn hover_event(tag: &Nbt, lang: &HashMap<String, String>, depth: usize) -> Option<HoverEvent> {
    let event = field(tag, &["hover_event", "hoverEvent"])?;
    match event.get("action")?.as_str()? {
        "show_text" => text_hover(event, lang, depth),
        "show_item" => item_hover(event, lang),
        "show_entity" => entity_hover(event, lang),
        _ => None,
    }
}

/// The events `tag` sets, merged over `inherited`; `None` when it sets none.
pub fn parse_events(
    tag: &Nbt,
    inherited: &Option<Arc<SpanEvents>>,
    lang: &HashMap<String, String>,
    depth: usize,
) -> Option<Arc<SpanEvents>> {
    let click = click_event(tag);
    let hover = hover_event(tag, lang, depth);
    let insertion = string_field(tag, &["insertion"]);
    if click.is_none() && hover.is_none() && insertion.is_none() {
        return None;
    }
    let base = inherited.as_deref();
    Some(Arc::new(SpanEvents {
        click: click.or_else(|| base.and_then(|events| events.click.clone())),
        hover: hover.or_else(|| base.and_then(|events| events.hover.clone())),
        insertion: insertion.or_else(|| base.and_then(|events| events.insertion.clone())),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v774_chat::flatten;

    fn text(s: &str) -> Nbt {
        Nbt::String(s.into())
    }

    fn compound(entries: Vec<(&str, Nbt)>) -> Nbt {
        Nbt::Compound(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }

    fn lang() -> HashMap<String, String> {
        [
            ("block.minecraft.stone", "Stone"),
            ("entity.minecraft.pig", "Pig"),
            ("gui.entity_tooltip.type", "Type: %s"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
    }

    fn events_of(component: &Nbt) -> Arc<SpanEvents> {
        flatten(component, &lang())[0].events.clone().unwrap()
    }

    fn lines_plain(hover: &HoverEvent) -> Vec<String> {
        hover
            .lines
            .iter()
            .map(|line| line.iter().map(|span| span.text.as_str()).collect())
            .collect()
    }

    #[test]
    fn click_actions_read_their_own_fields() {
        let cases = [
            ("open_url", "url", ClickEvent::OpenUrl("https://a.b".into())),
            (
                "run_command",
                "command",
                ClickEvent::RunCommand("home".into()),
            ),
            (
                "suggest_command",
                "command",
                ClickEvent::SuggestCommand("/msg ".into()),
            ),
            (
                "copy_to_clipboard",
                "value",
                ClickEvent::CopyToClipboard("abc".into()),
            ),
        ];
        for (action, key, expected) in cases {
            let value = match &expected {
                ClickEvent::OpenUrl(v)
                | ClickEvent::RunCommand(v)
                | ClickEvent::SuggestCommand(v)
                | ClickEvent::CopyToClipboard(v) => v.as_str(),
                ClickEvent::ChangePage(_) | ClickEvent::OpenFile(_) => unreachable!(),
            };
            let component = compound(vec![
                ("text", text("x")),
                (
                    "click_event",
                    compound(vec![("action", text(action)), (key, text(value))]),
                ),
            ]);
            assert_eq!(events_of(&component).click, Some(expected), "{action}");
        }
    }

    #[test]
    fn unsupported_click_actions_and_missing_fields_are_dropped() {
        for action in ["show_dialog", "custom", "bogus"] {
            let component = compound(vec![
                ("text", text("x")),
                (
                    "click_event",
                    compound(vec![("action", text(action)), ("value", text("1"))]),
                ),
            ]);
            assert!(flatten(&component, &lang())[0].events.is_none(), "{action}");
        }
        let missing = compound(vec![
            ("text", text("x")),
            ("click_event", compound(vec![("action", text("open_url"))])),
        ]);
        assert!(flatten(&missing, &lang())[0].events.is_none());
    }

    #[test]
    fn the_older_camel_case_forms_still_parse() {
        let component = compound(vec![
            ("text", text("x")),
            (
                "clickEvent",
                compound(vec![
                    ("action", text("run_command")),
                    ("value", text("/spawn")),
                ]),
            ),
            (
                "hoverEvent",
                compound(vec![
                    ("action", text("show_text")),
                    ("contents", text("tip")),
                ]),
            ),
        ]);
        let events = events_of(&component);
        assert_eq!(events.click, Some(ClickEvent::RunCommand("/spawn".into())));
        assert_eq!(lines_plain(events.hover.as_ref().unwrap()), vec!["tip"]);
    }

    #[test]
    fn show_text_keeps_colour_and_line_breaks() {
        let component = compound(vec![
            ("text", text("x")),
            (
                "hover_event",
                compound(vec![
                    ("action", text("show_text")),
                    (
                        "value",
                        Nbt::List(vec![
                            compound(vec![("text", text("one\n")), ("color", text("red"))]),
                            text("two"),
                        ]),
                    ),
                ]),
            ),
        ]);
        let events = events_of(&component);
        let hover = events.hover.as_ref().unwrap();
        assert_eq!(lines_plain(hover), vec!["one", "two"]);
        assert_eq!(hover.lines[0][0].color, 0xff5555);
        assert!(hover.lines[0][0].events.is_none());
    }

    #[test]
    fn show_item_uses_the_custom_name_then_the_language_file() {
        let item = |components: Vec<(&str, Nbt)>| {
            compound(vec![
                ("text", text("[i]")),
                (
                    "hover_event",
                    compound(vec![
                        ("action", text("show_item")),
                        ("id", text("minecraft:stone")),
                        ("count", Nbt::Int(1)),
                        ("components", compound(components)),
                    ]),
                ),
            ])
        };
        let plain_item = events_of(&item(Vec::new()));
        assert_eq!(
            lines_plain(plain_item.hover.as_ref().unwrap()),
            vec!["Stone"]
        );
        let named = events_of(&item(vec![
            ("minecraft:custom_name", text("Rock")),
            (
                "minecraft:lore",
                Nbt::List(vec![text("first"), text("second")]),
            ),
        ]));
        let hover = named.hover.as_ref().unwrap();
        assert_eq!(lines_plain(hover), vec!["Rock", "first", "second"]);
        assert_eq!(hover.lines[1][0].color, DARK_PURPLE);
    }

    #[test]
    fn show_entity_lists_name_type_and_uuid() {
        let component = compound(vec![
            ("text", text("pig")),
            (
                "hover_event",
                compound(vec![
                    ("action", text("show_entity")),
                    ("id", text("minecraft:pig")),
                    (
                        "uuid",
                        Nbt::IntArray(vec![0x0123_4567, 0x89ab_cdefu32 as i32, 1, 2]),
                    ),
                    ("name", text("Piggy")),
                ]),
            ),
        ]);
        let events = events_of(&component);
        assert_eq!(
            lines_plain(events.hover.as_ref().unwrap()),
            vec!["Piggy", "Type: Pig", "01234567-89ab-cdef-0000-000100000002"]
        );
    }

    #[test]
    fn events_are_inherited_and_merged_by_children() {
        let component = compound(vec![
            ("text", text("a")),
            (
                "click_event",
                compound(vec![
                    ("action", text("run_command")),
                    ("command", text("go")),
                ]),
            ),
            (
                "extra",
                Nbt::List(vec![
                    text("b"),
                    compound(vec![
                        ("text", text("c")),
                        (
                            "hover_event",
                            compound(vec![("action", text("show_text")), ("value", text("t"))]),
                        ),
                    ]),
                ]),
            ),
        ]);
        let spans = flatten(&component, &lang());
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].text, "ab");
        assert!(spans[0].events.as_ref().unwrap().hover.is_none());
        assert_eq!(spans[0].events.as_ref().unwrap().insertion, None);
        let merged = spans[1].events.as_ref().unwrap();
        assert_eq!(merged.click, Some(ClickEvent::RunCommand("go".into())));
        assert!(merged.hover.is_some());
    }

    #[test]
    fn an_insertion_reaches_children_that_set_none() {
        let own = compound(vec![("text", text("own")), ("insertion", text("mine"))]);
        let component = compound(vec![
            ("text", text("a")),
            ("insertion", text("parent")),
            ("extra", Nbt::List(vec![text("b"), own])),
        ]);
        let spans = flatten(&component, &lang());
        let insertions: Vec<_> = spans
            .iter()
            .map(|span| (span.text.as_str(), span.events.as_ref().unwrap()))
            .map(|(text, events)| (text, events.insertion.as_deref()))
            .collect();
        assert_eq!(insertions, [("ab", Some("parent")), ("own", Some("mine"))]);
    }

    #[test]
    fn nested_hover_events_stay_bounded() {
        let mut inner = text("end");
        for _ in 0..200 {
            inner = compound(vec![
                ("text", text("x")),
                (
                    "hover_event",
                    compound(vec![("action", text("show_text")), ("value", inner)]),
                ),
            ]);
        }
        let spans = flatten(&inner, &lang());
        assert!(spans.len() <= 256);
    }
}
