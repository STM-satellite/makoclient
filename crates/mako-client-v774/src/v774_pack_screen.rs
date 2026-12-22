//! The two resource pack screens of the 1.21.11 client: the consent question for a pack a
//! server pushes, and the list where the player picks which packs from the `resourcepacks`
//! folder are on, and in which order.

use std::sync::Arc;

use mako_assets::{Image, MinecraftDir, ResourcePack};
use mako_client_base::server_packs::Offer;
use mako_render::{Ui, Weight, rgb, rgba};

use crate::v774_options::draw_button;
use crate::v774_packs;
use crate::widgets::Rect;
use mako_client_base::game_options::GameOptions;

const SIZE: f32 = 8.0;
const BUTTON_W: f32 = 150.0;
const BUTTON_H: f32 = 20.0;
const WHITE: u32 = 0xffffff;
const GRAY: u32 = 0xa0a0a0;
const TEXT: u32 = 0xe0e0e0;
const HOVER: u32 = 0xffffa0;

fn dim(ui: &mut Ui) {
    let (w, h) = ui.size();
    ui.rect(0.0, 0.0, w, h, rgba(0x000000, 0.7), 0.0);
}

fn centered(ui: &mut Ui, y: f32, text: &str, color: u32) {
    centered_weight(ui, y, text, color, Weight::Regular);
}

fn centered_weight(ui: &mut Ui, y: f32, text: &str, color: u32, weight: Weight) {
    let (w, _) = ui.size();
    let width = ui.text_width(text, SIZE, weight);
    ui.text(
        (w / 2.0 - width / 2.0).floor(),
        y,
        text,
        SIZE,
        weight,
        rgb(color),
    );
}

/// The text that fits in `width`, with `...` when it was cut.
fn fitted(ui: &mut Ui, text: &str, width: f32) -> String {
    if ui.text_width(text, SIZE, Weight::Regular) <= width {
        return text.to_string();
    }
    let mut cut: String = text.chars().collect();
    while !cut.is_empty() && ui.text_width(&format!("{cut}..."), SIZE, Weight::Regular) > width {
        cut.pop();
    }
    format!("{cut}...")
}

/// Lines of the message, each paragraph (split at `\n`) wrapped at `width` on word breaks.
fn wrap(ui: &mut Ui, text: &str, width: f32, bold_first: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for (index, paragraph) in text.split('\n').enumerate() {
        let weight = if bold_first && index == 0 {
            Weight::SemiBold
        } else {
            Weight::Regular
        };
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let joined = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty() && ui.text_width(&joined, SIZE, weight) > width {
                lines.push(std::mem::take(&mut line));
                line = word.to_string();
            } else {
                line = joined;
            }
        }
        lines.push(line);
    }
    lines
}

/// "Do you want this server's pack?" Yes / No, or Proceed / Disconnect for a required pack.
///
/// Texts and layout are from the real 1.21.11 screen (oracle pack server mode, scenarios
/// `play_accept`, `play_decline`, `play_forced_accept`, `play_forced_decline`): the title, the
/// wrapped message and the buttons form one column, centred as a whole (9 + 8 + 9 per message
/// line + 24 + 20 GUI units); the server's prompt follows "Message from server:".
pub struct Consent {
    offer: Offer,
    /// Message lines of the last draw, for the button row (one line until drawn).
    lines: std::cell::Cell<usize>,
}

const LINE_H: f32 = 9.0;
const TITLE_GAP: f32 = 8.0;
const BUTTON_GAP: f32 = 24.0;
const BUTTON_SPACING: f32 = 4.0;

impl Consent {
    pub fn new(offer: Offer) -> Self {
        Self {
            offer,
            lines: std::cell::Cell::new(1),
        }
    }

    pub fn offer(&self) -> &Offer {
        &self.offer
    }

    fn texts(&self) -> (&'static str, String) {
        let (title, message) = if self.offer.forced {
            (
                "This server requires the use of a custom resource pack.",
                "Rejecting this custom resource pack will disconnect you from this server.",
            )
        } else {
            (
                "This server recommends the use of a custom resource pack.",
                "Would you like to download and install it automagically?",
            )
        };
        let message = match &self.offer.prompt {
            Some(prompt) => format!("{message}\n\nMessage from server:\n{prompt}"),
            None => message.to_string(),
        };
        (title, message)
    }

    /// The column's top: title, message and buttons are centred as one block.
    fn top(size: (f32, f32), lines: usize) -> f32 {
        let total = LINE_H + TITLE_GAP + LINE_H * lines as f32 + BUTTON_GAP + BUTTON_H;
        ((size.1 - total) / 2.0).floor()
    }

    fn buttons(&self, size: (f32, f32)) -> [Rect; 2] {
        let y = Self::top(size, self.lines.get())
            + LINE_H
            + TITLE_GAP
            + LINE_H * self.lines.get() as f32
            + BUTTON_GAP;
        let left = ((size.0 - 2.0 * BUTTON_W - BUTTON_SPACING) / 2.0).floor();
        [
            Rect::new(left, y, BUTTON_W, BUTTON_H),
            Rect::new(left + BUTTON_W + BUTTON_SPACING, y, BUTTON_W, BUTTON_H),
        ]
    }

    /// `Some(true)` for the first button, `Some(false)` for the second.
    pub fn press(&self, cursor: (f32, f32), size: (f32, f32)) -> Option<bool> {
        let [yes, no] = self.buttons(size);
        if yes.contains(cursor) {
            Some(true)
        } else if no.contains(cursor) {
            Some(false)
        } else {
            None
        }
    }

    pub fn draw(&self, ui: &mut Ui, cursor: (f32, f32)) {
        dim(ui);
        let (w, h) = ui.size();
        let (title, message) = self.texts();
        let forced = self.offer.forced;
        let lines = wrap(ui, &message, (w - 50.0).max(100.0), forced);
        // Required packs: the warning paragraph is bold yellow (frame `pack_consent_forced`).
        let warning = if forced {
            message
                .split('\n')
                .next()
                .map_or(0, |p| wrap(ui, p, (w - 50.0).max(100.0), true).len())
        } else {
            0
        };
        self.lines.set(lines.len());
        let top = Self::top((w, h), lines.len());
        centered(ui, top, title, WHITE);
        for (i, line) in lines.iter().enumerate() {
            let y = top + LINE_H + TITLE_GAP + LINE_H * i as f32;
            if i < warning {
                centered_weight(ui, y, line, 0xffff55, Weight::SemiBold);
            } else {
                centered(ui, y, line, WHITE);
            }
        }
        let labels = if self.offer.forced {
            ["Proceed", "Disconnect"]
        } else {
            ["Yes", "No"]
        };
        for (rect, label) in self.buttons((w, h)).into_iter().zip(labels) {
            draw_button(ui, rect, label, true, rect.contains(cursor), TEXT);
        }
    }
}

#[derive(Debug, Clone)]
struct Entry {
    name: String,
    description: String,
    /// The `options.txt` id of a pack the game carries (`programmer_art`); `None` for a folder pack.
    builtin: Option<&'static str>,
    icon: Option<Arc<Image>>,
    /// The icon cache key and the slot it got on the last frame.
    key: String,
    slot: Option<u16>,
}

impl Entry {
    fn folder(pack: &ResourcePack) -> Self {
        Self {
            name: pack.name.clone(),
            description: pack.description.clone(),
            builtin: None,
            icon: pack.full_icon().map(sheet_icon),
            key: format!("pack:{}", pack.name),
            slot: None,
        }
    }

    /// What `options.txt` names this pack by.
    fn option_id(&self) -> &str {
        self.builtin.unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackAction {
    None,
    /// The screen closed; the caller saves the selection with [`PackScreen::entries`].
    Done,
    OpenFolder,
}

/// Available packs on the left, enabled packs on the right (the last one wins).
pub struct PackScreen {
    available: Vec<Entry>,
    selected: Vec<Entry>,
    /// GUI pixels each list is scrolled by.
    scroll: [f32; 2],
    started_with: Vec<String>,
    /// What the search box holds: only packs whose name or description contains it are listed.
    query: String,
    default_icon: Option<Arc<Image>>,
    default_slot: Option<u16>,
    /// The jar's picture for a pack without a `pack.png`.
    unknown_icon: Option<Arc<Image>>,
}

/// Entry height, list top and panel width, measured on the real frames (oracle runs 50579217365
/// `packs_screen` and 50610935430 `packs_filter`, GUI scale 2): entries 36 apart from y 65, icon 32
/// square, text at 36, panels at x 0 (198 wide) and 228, headers at y 53, search box 200 x 15 at
/// y 30, list bottom at y 207.
const ROW: f32 = 36.0;
const COLUMN_W: f32 = 198.0;
const LIST_TOP: f32 = 65.0;
/// The list's clip starts here; its header and entries scroll together under it.
const AREA_TOP: f32 = 49.0;
/// Room the header takes above the first entry, counted from the clip's top (from the real
/// scroll bar: seven entries in the 158 px list make a 92 px thumb).
const HEADER_H: f32 = 17.0;
const LIST_BOTTOM: f32 = 207.0;
const TEXT_X: f32 = 36.0;
const DESC_GREY: u32 = 0xaaaaaa;

/// The Default row, always selected and last: the game's own files.
const DEFAULT_NAME: &str = "Default";
const DEFAULT_DESCRIPTION: &str = "The default look and feel of Minecraft (built-in)";
const DEFAULT_ICON: u32 = 0x5d672e;

/// Optional packs the game carries as zips in its asset index: `options.txt` id, name, description.
const BUILTIN_PACKS: [(&str, &str, &str); 2] = [
    (
        "high_contrast",
        "High Contrast",
        "Enhances the UI contrast of Minecraft (built-in)",
    ),
    (
        "programmer_art",
        "Programmer Art",
        "The classic look of Minecraft (built-in)",
    ),
];
const GAME_VERSION: &str = "1.21.11";
const USER_ICON: u32 = 0x808080;

/// The icon sheet takes 128 pixel squares only; a `pack.png` may be any size.
const SHEET_ICON: u32 = 128;

fn sheet_icon(image: Image) -> Arc<Image> {
    if image.width == SHEET_ICON && image.height == SHEET_ICON {
        return Arc::new(image);
    }
    let mut rgba = Vec::with_capacity((SHEET_ICON * SHEET_ICON * 4) as usize);
    for y in 0..SHEET_ICON {
        for x in 0..SHEET_ICON {
            let at = (y * image.height / SHEET_ICON) * image.width + x * image.width / SHEET_ICON;
            let at = at as usize * 4;
            rgba.extend_from_slice(image.rgba.get(at..at + 4).unwrap_or(&[0; 4]));
        }
    }
    Arc::new(Image {
        width: SHEET_ICON,
        height: SHEET_ICON,
        rgba,
    })
}

/// One row of a list as drawn: a pack, or the Default row.
struct Shown<'a> {
    name: &'a str,
    description: &'a str,
    icon: u32,
    slot: Option<u16>,
    /// Index into `available` or `selected`; `None` for the Default row.
    index: Option<usize>,
}

impl<'a> Shown<'a> {
    fn entry(entry: &'a Entry, index: usize) -> Self {
        Self {
            name: &entry.name,
            description: &entry.description,
            icon: USER_ICON,
            slot: entry.slot,
            index: Some(index),
        }
    }
}

/// `text` cut at the last space that fits `width`, and the rest (cut with `...` when it does not
/// fit a second line).
fn two_lines<'a>(ui: &mut Ui, text: &'a str, width: f32) -> (&'a str, &'a str) {
    if ui.text_width(text, SIZE, Weight::Regular) <= width {
        return (text, "");
    }
    let mut cut = 0;
    for (at, _) in text.match_indices(' ') {
        if ui.text_width(&text[..at], SIZE, Weight::Regular) > width {
            break;
        }
        cut = at;
    }
    if cut == 0 {
        return (text, "");
    }
    (&text[..cut], text[cut..].trim_start())
}

impl PackScreen {
    pub fn open(dir: &MinecraftDir, options: &GameOptions) -> Self {
        let mut available: Vec<Entry> = Vec::new();
        let store = dir
            .asset_index_for_version(GAME_VERSION)
            .ok()
            .and_then(|index| dir.asset_store(&index).ok());
        for (id, name, description) in BUILTIN_PACKS {
            let icon = store
                .as_ref()
                .and_then(|store| v774_packs::builtin_pack(store, id))
                .and_then(|pack| pack.full_icon())
                .map(sheet_icon);
            available.push(Entry {
                name: name.to_string(),
                description: description.to_string(),
                builtin: Some(id),
                icon,
                key: format!("pack:{id}"),
                slot: None,
            });
        }
        if let Ok(packs) = dir.resource_packs() {
            available.extend(packs.iter().map(Entry::folder));
        }
        let mut selected = Vec::new();
        for entry in &options.resource_packs {
            if let Some(name) = v774_packs::entry_name(entry)
                && let Some(i) = available.iter().position(|pack| pack.option_id() == name)
            {
                selected.push(available.remove(i));
            }
        }
        let started_with = selected
            .iter()
            .map(|entry| entry.option_id().to_string())
            .collect();
        let read = |name: &str| {
            dir.version(GAME_VERSION)
                .ok()
                .and_then(|mut jar| jar.read(name).ok())
                .and_then(|bytes| mako_assets::decode_png(&bytes).ok())
                .map(sheet_icon)
        };
        Self {
            available,
            selected,
            scroll: [0.0, 0.0],
            started_with,
            query: String::new(),
            default_icon: read("pack.png"),
            default_slot: None,
            unknown_icon: read("assets/minecraft/textures/misc/unknown_pack.png"),
        }
    }

    /// The `resourcePacks` value for options.txt.
    pub fn entries(&self) -> Vec<String> {
        self.selected
            .iter()
            .map(|entry| v774_packs::option_entry(entry.option_id()))
            .collect()
    }

    /// True when the enabled packs differ from when the screen opened.
    pub fn changed(&self) -> bool {
        self.selected
            .iter()
            .map(Entry::option_id)
            .ne(self.started_with.iter().map(String::as_str))
    }

    /// Gives every pack's picture a slot in the icon sheet (`resolve` uploads it on first use and
    /// answers the slot, `None` when the picture does not fit). Called once a frame before drawing.
    pub fn resolve_icons(&mut self, resolve: &mut dyn FnMut(&str, &Image) -> Option<u16>) {
        let unknown = self.unknown_icon.clone();
        for entry in self.available.iter_mut().chain(self.selected.iter_mut()) {
            entry.slot = entry
                .icon
                .as_ref()
                .or(unknown.as_ref())
                .and_then(|image| resolve(&entry.key, image));
        }
        self.default_slot = self
            .default_icon
            .as_ref()
            .and_then(|image| resolve("pack:vanilla", image));
    }

    /// Typing into the search box: text is added, Backspace removes the last character.
    pub fn key(&mut self, code: winit::keyboard::KeyCode, text: Option<&str>) {
        if code == winit::keyboard::KeyCode::Backspace {
            self.query.pop();
        } else if let Some(text) = text {
            for c in text.chars().filter(|c| !c.is_control()) {
                if self.query.chars().count() < 32 {
                    self.query.push(c);
                }
            }
        } else {
            return;
        }
        self.scroll = [0.0, 0.0];
    }

    fn matches(&self, name: &str, description: &str) -> bool {
        if self.query.is_empty() {
            return true;
        }
        let query = self.query.to_lowercase();
        name.to_lowercase().contains(&query) || description.to_lowercase().contains(&query)
    }

    fn column_x(size: (f32, f32), column: usize) -> f32 {
        if column == 0 {
            0.0
        } else {
            size.0 - COLUMN_W - 1.0
        }
    }

    /// How far a list scrolls: zero while it fits.
    fn most(&self, column: usize) -> f32 {
        let content = HEADER_H + self.display_len(column) as f32 * ROW;
        (content - (LIST_BOTTOM - AREA_TOP)).max(0.0)
    }

    /// The right list's rows and header sit 2 px into its panel.
    fn row_x(size: (f32, f32), column: usize) -> f32 {
        Self::column_x(size, column) + 2.0 * column as f32
    }

    fn row_rect(&self, size: (f32, f32), column: usize, row: usize) -> Rect {
        Rect::new(
            Self::row_x(size, column),
            LIST_TOP + row as f32 * ROW - self.scroll[column].floor(),
            COLUMN_W,
            ROW,
        )
    }

    fn arrow_rects(rect: Rect) -> [Rect; 2] {
        [
            Rect::new(rect.x + rect.w - 24.0, rect.y + 2.0, 10.0, 10.0),
            Rect::new(rect.x + rect.w - 12.0, rect.y + 2.0, 10.0, 10.0),
        ]
    }

    fn footer(size: (f32, f32)) -> [Rect; 2] {
        let y = size.1 - 26.0;
        let left = (size.0 / 2.0).floor() - 154.0;
        [
            Rect::new(left, y, BUTTON_W, BUTTON_H),
            Rect::new(
                left + BUTTON_W + BUTTON_SPACING + 154.0 - 150.0,
                y,
                BUTTON_W,
                BUTTON_H,
            ),
        ]
    }

    /// The pack lists as drawn, filtered by the search box: Selected ends with the Default row.
    fn list(&self, column: usize) -> &[Entry] {
        if column == 0 {
            &self.available
        } else {
            &self.selected
        }
    }

    fn display_len(&self, column: usize) -> usize {
        let packs = self
            .list(column)
            .iter()
            .filter(|entry| self.matches(&entry.name, &entry.description))
            .count();
        packs + usize::from(column == 1 && self.matches(DEFAULT_NAME, DEFAULT_DESCRIPTION))
    }

    fn shown(&self, column: usize, row: usize) -> Shown<'_> {
        let found = self
            .list(column)
            .iter()
            .enumerate()
            .filter(|(_, entry)| self.matches(&entry.name, &entry.description))
            .nth(row);
        match found {
            Some((index, entry)) => Shown::entry(entry, index),
            None => Shown {
                name: DEFAULT_NAME,
                description: DEFAULT_DESCRIPTION,
                icon: DEFAULT_ICON,
                slot: self.default_slot,
                index: None,
            },
        }
    }

    pub fn scroll(&mut self, cursor: (f32, f32), size: (f32, f32), notches: i32) {
        let column = usize::from(cursor.0 >= (size.0 / 2.0).floor());
        let now = self.scroll[column] - notches as f32 * ROW / 2.0;
        self.scroll[column] = now.clamp(0.0, self.most(column));
    }

    pub fn press(&mut self, cursor: (f32, f32), size: (f32, f32)) -> PackAction {
        let [folder, done] = Self::footer(size);
        if done.contains(cursor) {
            return PackAction::Done;
        }
        if folder.contains(cursor) {
            return PackAction::OpenFolder;
        }
        if !(AREA_TOP..LIST_BOTTOM).contains(&cursor.1) {
            return PackAction::None;
        }
        for column in 0..2 {
            for row in 0..self.display_len(column) {
                let rect = self.row_rect(size, column, row);
                if !rect.contains(cursor) {
                    continue;
                }
                let Some(index) = self.shown(column, row).index else {
                    return PackAction::None;
                };
                if column == 0 {
                    let entry = self.available.remove(index);
                    self.selected.push(entry);
                } else {
                    let [up, down] = Self::arrow_rects(rect);
                    if up.contains(cursor) {
                        self.move_selected(index, -1);
                    } else if down.contains(cursor) {
                        self.move_selected(index, 1);
                    } else {
                        let entry = self.selected.remove(index);
                        self.available.push(entry);
                    }
                }
                for column in 0..2 {
                    self.scroll[column] = self.scroll[column].min(self.most(column));
                }
                return PackAction::None;
            }
        }
        PackAction::None
    }

    fn move_selected(&mut self, index: usize, by: i32) {
        let target = index as i32 + by;
        if target >= 0 && (target as usize) < self.selected.len() {
            self.selected.swap(index, target as usize);
        }
    }

    /// The pack list as the real client draws it (oracle run 50579217365, frame `packs_screen`):
    /// title, grey hint, a 200 wide search box (typing filters both lists), two
    /// half-dark panels with underlined headers, 36 high entries (32 px icon, name, two lines of
    /// grey description) and the footer buttons.
    pub fn draw(&self, ui: &mut Ui, cursor: (f32, f32)) {
        let (w, h) = ui.size();
        let size = (w, h);
        // The HUD goes under the blur with the world, as under every menu.
        crate::v774_pause::Pause::draw_shade(ui);
        crate::v774_options::draw_text_at(ui, 4.0, "Select Resource Packs", WHITE);
        crate::v774_options::draw_text_at(
            ui,
            17.0,
            "Drag and drop files into this window to add packs",
            GRAY,
        );
        let box_x = (w / 2.0 - 100.0).floor();
        ui.rect(box_x, 30.0, 200.0, 15.0, rgba(0xffffff, 1.0), 0.0);
        ui.rect(box_x + 1.0, 31.0, 198.0, 13.0, rgba(0x000000, 1.0), 0.0);
        let typed = format!("{}_", self.query);
        ui.text(
            box_x + 4.0,
            34.0,
            &typed,
            SIZE,
            Weight::Regular,
            rgb(0xe0e0e0),
        );
        for (column, title) in ["Available", "Selected"].into_iter().enumerate() {
            let x = Self::column_x(size, column);
            let panel_w = COLUMN_W + column as f32;
            ui.rect(
                x,
                49.0,
                panel_w,
                LIST_BOTTOM - 49.0,
                rgba(0x000000, 0.5),
                0.0,
            );
            for (y, color, alpha) in [
                (47.0, WHITE, 0.2),
                (48.0, 0x000000, 0.75),
                (LIST_BOTTOM, 0x000000, 0.75),
                (LIST_BOTTOM + 1.0, WHITE, 0.2),
            ] {
                ui.rect(x, y, panel_w, 1.0, rgba(color, alpha), 0.0);
            }
            let up = self.scroll[column].floor();
            ui.set_clip(Some((x, AREA_TOP, COLUMN_W, LIST_BOTTOM - AREA_TOP)));
            let width = ui.text_width(title, SIZE, Weight::SemiBold);
            let at = (Self::row_x(size, column) + COLUMN_W / 2.0 - 1.0 - width / 2.0).floor() + 1.0;
            ui.rect(at, 62.0 - up, width + 1.0, 1.0, rgb(0x3f3f3f), 0.0);
            ui.text(
                at + 1.0,
                54.0 - up,
                title,
                SIZE,
                Weight::SemiBold,
                rgb(0x3f3f3f),
            );
            ui.text(at, 53.0 - up, title, SIZE, Weight::SemiBold, rgb(WHITE));
            ui.rect(
                at - 1.0,
                61.0 - up,
                width + 1.0,
                1.0,
                rgba(0xffffff, 1.0),
                0.0,
            );
            for row in 0..self.display_len(column) {
                let item = self.shown(column, row);
                let rect = self.row_rect(size, column, row);
                if rect.y + rect.h < AREA_TOP || rect.y > LIST_BOTTOM {
                    continue;
                }
                let hover = item.index.is_some() && rect.contains(cursor);
                if hover {
                    ui.rect(
                        rect.x,
                        rect.y - 1.0,
                        rect.w,
                        rect.h,
                        rgba(0xffffff, 0.25),
                        0.0,
                    );
                }
                match item.slot {
                    Some(slot) => ui.icon(
                        rect.x + 2.0,
                        rect.y + 1.0,
                        32.0,
                        32.0,
                        slot,
                        rgba(WHITE, 1.0),
                    ),
                    None => ui.rect(
                        rect.x + 2.0,
                        rect.y + 1.0,
                        32.0,
                        32.0,
                        rgba(item.icon, 1.0),
                        0.0,
                    ),
                }
                let name = fitted(ui, item.name, COLUMN_W - TEXT_X - 6.0);
                crate::v774_options::shadowed(ui, rect.x + TEXT_X, rect.y + 2.0, &name, WHITE);
                let (first, rest) = two_lines(ui, item.description, COLUMN_W - TEXT_X - 6.0);
                crate::v774_options::shadowed(ui, rect.x + TEXT_X, rect.y + 13.0, first, DESC_GREY);
                if !rest.is_empty() {
                    let rest = fitted(ui, rest, COLUMN_W - TEXT_X - 6.0);
                    crate::v774_options::shadowed(
                        ui,
                        rect.x + TEXT_X,
                        rect.y + 22.0,
                        &rest,
                        DESC_GREY,
                    );
                }
                if column == 1 && hover {
                    for (arrow, label) in Self::arrow_rects(rect).into_iter().zip(["^", "v"]) {
                        let over = arrow.contains(cursor);
                        ui.text(
                            arrow.x + 2.0,
                            arrow.y + 1.0,
                            label,
                            SIZE,
                            Weight::Regular,
                            rgb(if over { HOVER } else { TEXT }),
                        );
                    }
                }
            }
            ui.set_clip(None);
            let most = self.most(column);
            if most > 0.0 {
                let track = LIST_BOTTOM - AREA_TOP;
                let thumb = (track * track / (track + most))
                    .floor()
                    .clamp(32.0, track - 8.0);
                let thumb_y = AREA_TOP + ((track - thumb) * self.scroll[column] / most).floor();
                let bar_x = x + panel_w - 5.0;
                ui.rect(bar_x, AREA_TOP, 6.0, track, rgba(0x000000, 1.0), 0.0);
                ui.rect(bar_x, thumb_y, 6.0, thumb, rgba(0x808080, 1.0), 0.0);
                ui.rect(bar_x, thumb_y, 5.0, thumb - 1.0, rgba(0xc0c0c0, 1.0), 0.0);
            }
        }
        for (rect, label) in Self::footer(size)
            .into_iter()
            .zip(["Open Pack Folder", "Done"])
        {
            draw_button(ui, rect, label, true, rect.contains(cursor), TEXT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(available: &[&str], selected: &[&str]) -> PackScreen {
        let entry = |name: &&str| Entry {
            name: (*name).into(),
            description: String::new(),
            builtin: None,
            icon: None,
            key: format!("pack:{name}"),
            slot: None,
        };
        let builtin = |(id, name, description): &(&'static str, &str, &str)| Entry {
            name: (*name).into(),
            description: (*description).into(),
            builtin: Some(*id),
            icon: None,
            key: format!("pack:{id}"),
            slot: None,
        };
        PackScreen {
            available: BUILTIN_PACKS
                .iter()
                .map(builtin)
                .chain(available.iter().map(entry))
                .collect(),
            selected: selected.iter().map(entry).collect(),
            scroll: [0.0, 0.0],
            started_with: selected.iter().map(|name| (*name).to_string()).collect(),
            query: String::new(),
            default_icon: None,
            default_slot: None,
            unknown_icon: None,
        }
    }

    const SIZE: (f32, f32) = (427.0, 240.0);

    #[test]
    fn clicking_moves_a_pack_between_the_columns_and_orders_them() {
        let mut screen = screen(&["a.zip", "b"], &[]);
        assert!(!screen.changed());
        let left = screen.row_rect(SIZE, 0, 2);
        screen.press((left.x + 5.0, left.y + 5.0), SIZE);
        assert_eq!(screen.entries(), ["a.zip"]);
        let left = screen.row_rect(SIZE, 0, 2);
        screen.press((left.x + 5.0, left.y + 5.0), SIZE);
        assert_eq!(screen.entries(), ["a.zip", "b"]);
        assert!(screen.changed());
        // The arrow of the first selected row moves it down.
        let row = screen.row_rect(SIZE, 1, 0);
        let [_, down] = PackScreen::arrow_rects(row);
        screen.press((down.x + 1.0, down.y + 1.0), SIZE);
        assert_eq!(screen.entries(), ["b", "a.zip"]);
        // Clicking the row itself takes the pack out again.
        let row = screen.row_rect(SIZE, 1, 0);
        screen.press((row.x + 5.0, row.y + 20.0), SIZE);
        assert_eq!(screen.entries(), ["a.zip"]);
    }

    #[test]
    fn built_in_packs_switch_and_default_stays_put() {
        let mut screen = screen(&["a.zip"], &[]);
        assert_eq!(
            screen.display_len(0),
            3,
            "High Contrast, Programmer Art, a.zip"
        );
        assert_eq!(screen.display_len(1), 1, "the Default pack");
        assert_eq!(screen.shown(0, 1).name, "Programmer Art");
        assert_eq!(screen.shown(1, 0).name, "Default");
        let row = screen.row_rect(SIZE, 0, 1);
        screen.press((row.x + 5.0, row.y + 5.0), SIZE);
        assert_eq!(screen.entries(), ["programmer_art"]);
        assert!(screen.changed());
        // The Default row is below the enabled packs and does not move.
        assert_eq!(screen.shown(1, 1).name, "Default");
        let row = screen.row_rect(SIZE, 1, 1);
        screen.press((row.x + 5.0, row.y + 5.0), SIZE);
        assert_eq!(screen.entries(), ["programmer_art"]);
    }

    #[test]
    fn typing_filters_both_lists() {
        use winit::keyboard::KeyCode;
        let mut screen = screen(&["Alpha.zip", "beta"], &[]);
        for c in "PROG".chars() {
            screen.key(KeyCode::KeyA, Some(&c.to_string()));
        }
        assert_eq!(screen.display_len(0), 1);
        assert_eq!(screen.shown(0, 0).name, "Programmer Art");
        assert_eq!(screen.display_len(1), 0, "Default does not match");
        for _ in 0..4 {
            screen.key(KeyCode::Backspace, None);
        }
        assert_eq!(screen.display_len(0), 4);
        screen.key(KeyCode::KeyA, Some("def"));
        assert_eq!(screen.display_len(1), 1, "Default matches by name");
    }

    #[test]
    fn a_long_list_scrolls_by_half_an_entry_and_keeps_clicks_inside_it() {
        let names = ["a", "b", "c", "d", "e", "f"];
        let mut screen = screen(&[], &names);
        // Header 17 plus seven entries of 36 in a 158 px list.
        assert_eq!(screen.most(1), 111.0);
        assert_eq!(screen.most(0), 0.0);
        screen.scroll((300.0, 100.0), SIZE, -1);
        assert_eq!(screen.row_rect(SIZE, 1, 0).y, LIST_TOP - 18.0);
        screen.scroll((300.0, 100.0), SIZE, -20);
        assert_eq!(screen.row_rect(SIZE, 1, 0).y, LIST_TOP - 111.0);
        // The first entry is above the list now and cannot be clicked.
        let row = screen.row_rect(SIZE, 1, 0);
        screen.press((row.x + 5.0, row.y + 5.0), SIZE);
        assert_eq!(screen.entries().len(), 6);
    }

    #[test]
    fn a_pack_icon_of_any_size_fits_the_sheet() {
        for side in [1, 32, 64, 128, 256] {
            let icon = sheet_icon(Image {
                width: side,
                height: side,
                rgba: vec![7; (side * side * 4) as usize],
            });
            assert_eq!((icon.width, icon.height), (SHEET_ICON, SHEET_ICON));
            assert_eq!(icon.rgba.len(), (SHEET_ICON * SHEET_ICON * 4) as usize);
        }
    }

    #[test]
    fn footer_buttons_close_and_open_the_folder() {
        let mut screen = screen(&[], &[]);
        let [folder, done] = PackScreen::footer(SIZE);
        assert_eq!(
            screen.press((done.x + 2.0, done.y + 2.0), SIZE),
            PackAction::Done
        );
        assert_eq!(
            screen.press((folder.x + 2.0, folder.y + 2.0), SIZE),
            PackAction::OpenFolder
        );
    }

    #[test]
    fn consent_buttons_answer_first_or_second() {
        let consent = Consent::new(Offer {
            uuid: 1,
            url: String::new(),
            hash: String::new(),
            forced: false,
            prompt: None,
        });
        let [yes, no] = consent.buttons(SIZE);
        assert_eq!(consent.press((yes.x + 1.0, yes.y + 1.0), SIZE), Some(true));
        assert_eq!(consent.press((no.x + 1.0, no.y + 1.0), SIZE), Some(false));
        assert_eq!(consent.press((0.0, 0.0), SIZE), None);
    }

    #[test]
    fn consent_layout_is_the_real_screens() {
        // Real 1.21.11 frame, 427 x 240 GUI: Yes at (61, 135) and No at (215, 135), 150 x 20,
        // with a one line message; four message lines move the row to y 148.
        let consent = Consent::new(Offer {
            uuid: 1,
            url: String::new(),
            hash: String::new(),
            forced: false,
            prompt: None,
        });
        let [yes, no] = consent.buttons((427.0, 240.0));
        assert_eq!((yes.x, yes.y, yes.w), (61.0, 135.0, 150.0));
        assert_eq!((no.x, no.y), (215.0, 135.0));
        consent.lines.set(4);
        assert_eq!(consent.buttons((427.0, 240.0))[0].y, 148.0);
        consent.lines.set(5);
        assert_eq!(consent.buttons((427.0, 240.0))[0].y, 153.0);
    }

    #[test]
    fn consent_texts_are_the_real_ones() {
        let mut offer = Offer {
            uuid: 1,
            url: String::new(),
            hash: String::new(),
            forced: true,
            prompt: Some("Required".into()),
        };
        let (title, message) = Consent::new(offer.clone()).texts();
        assert_eq!(
            title,
            "This server requires the use of a custom resource pack."
        );
        assert_eq!(
            message,
            "Rejecting this custom resource pack will disconnect you from this server.\n\nMessage from server:\nRequired"
        );
        offer.forced = false;
        offer.prompt = None;
        let (title, message) = Consent::new(offer).texts();
        assert_eq!(
            title,
            "This server recommends the use of a custom resource pack."
        );
        assert_eq!(
            message,
            "Would you like to download and install it automagically?"
        );
    }
}
