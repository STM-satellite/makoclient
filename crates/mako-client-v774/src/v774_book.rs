//! The book screens: reading a written book (Open Book) and writing in a book
//! and quill (Edit Book).
//!
//! The page is the jar's book sheet (192 by 192, two pixels below the top of the
//! window), the page buttons its page sprites. The page text origin (36, 30),
//! the page counter at the right (44 from the right edge, y 16), the page
//! buttons (43 and 116, y 157) and the Done button (200 wide at y 196) are the
//! numbers the lectern screen uses; they were checked against real frames of
//! the written book and the book and quill (`1.21.11-shots-books`).
//!
//! Editing keeps a cursor in the page: characters, Backspace, Delete, Enter go
//! in at the cursor, Left and Right move it by a character, Up and Down by a
//! wrapped row (to the closest pixel column), Home and End to the row ends.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::screens::MAX_BOOK_PAGES;
use mako_protocol::v774::screens::serverbound::EditBook;
use mako_render::{Ui, Weight, rgb};
use winit::keyboard::KeyCode;

use crate::text_field::blink;
use crate::v774_chat::{FlatSpan, flatten_in, wrap_spans};
use crate::v774_chat_events::{ClickEvent, SpanEvents};
use crate::v774_containers::{Background, ContainerTextures, Sprite, draw_dim};
use crate::v774_options::draw_button;
use crate::v774_server_hud::draw_spans;
use crate::widgets::Rect;

type Lang = HashMap<String, String>;

pub const PAGE_CHARS: usize = 1024;
pub const TITLE_CHARS: usize = 15;
const SHEET_W: f32 = 192.0;
const TOP: f32 = 2.0;
const TEXT_X: f32 = 36.0;
/// The edit screen's text starts one pixel further left than the read-only book's (measured).
const EDIT_TEXT_X: f32 = 35.0;
const TEXT_Y: f32 = 30.0;
const WRAP: f32 = 114.0;
const MAX_LINES: usize = 14;
const LINE: f32 = 9.0;
const TEXT_SIZE: f32 = 8.0;
const BLACK: u32 = 0x000000;
const PAGE_ARROW_W: f32 = 23.0;
const PAGE_ARROW_H: f32 = 13.0;
const BUTTON_H: f32 = 20.0;
/// Pages a written book can show; more is a lie from the server.
const MAX_SHOWN_PAGES: usize = 200;

/// What a click or key on the book asks the game to do.
#[derive(Debug, PartialEq)]
pub enum BookAction {
    None,
    Close,
    /// Close and send this.
    Edit(EditBook),
    Click(ClickEvent),
}

pub struct BookScreen {
    written: Vec<Vec<FlatSpan>>,
    pages: Vec<String>,
    editing: bool,
    dirty: bool,
    slot: i32,
    titling: bool,
    title: String,
    /// The signing player's name, for the "by" line of the title screen.
    author: String,
    /// The pages the book had when the screen opened: Escape on the title screen goes back to them (the real
    /// client builds a fresh edit screen from the item, so the unsent typing is gone).
    original: Vec<String>,
    page: usize,
    wrapped: Vec<Vec<FlatSpan>>,
    wrapped_for: Option<(usize, usize)>,
    /// The caret as a character index into the edited page.
    caret: usize,
    /// Per wrapped row of the edited page: the index of its first character and, for every
    /// character boundary in the row, the pixel offset from the row's left edge.
    rows: Vec<(usize, Vec<f32>)>,
    hits: Vec<(Rect, Arc<SpanEvents>)>,
    opened: Instant,
}

impl BookScreen {
    pub fn written(pages: &[Nbt], lang: &Lang, now: Instant) -> Self {
        Self {
            written: pages
                .iter()
                .take(MAX_SHOWN_PAGES)
                .map(|p| flatten_in(p, lang, BLACK))
                .collect(),
            ..Self::blank(false, 0, Vec::new(), now)
        }
    }

    pub fn editable(pages: Vec<String>, slot: i32, now: Instant) -> Self {
        Self::blank(true, slot, pages, now)
    }

    fn blank(editing: bool, slot: i32, mut pages: Vec<String>, now: Instant) -> Self {
        pages.truncate(MAX_BOOK_PAGES);
        if editing && pages.is_empty() {
            pages.push(String::new());
        }
        Self {
            written: Vec::new(),
            original: pages.clone(),
            pages,
            editing,
            dirty: false,
            slot,
            titling: false,
            title: String::new(),
            author: String::new(),
            page: 0,
            wrapped: Vec::new(),
            wrapped_for: None,
            caret: 0,
            rows: Vec::new(),
            hits: Vec::new(),
            opened: now,
        }
    }

    pub fn set_author(&mut self, name: &str) {
        self.author = name.to_owned();
    }

    pub fn is_editing(&self) -> bool {
        self.editing
    }

    fn count(&self) -> usize {
        if self.editing {
            self.pages.len()
        } else {
            self.written.len()
        }
    }

    fn left(size: (f32, f32)) -> f32 {
        ((size.0 - SHEET_W) / 2.0).floor()
    }

    fn arrow(size: (f32, f32), forward: bool) -> Rect {
        Rect::new(
            Self::left(size) + if forward { 116.0 } else { 43.0 },
            TOP + 157.0,
            PAGE_ARROW_W,
            PAGE_ARROW_H,
        )
    }

    fn text_x(&self) -> f32 {
        if self.editing { EDIT_TEXT_X } else { TEXT_X }
    }

    fn buttons(&self, size: (f32, f32)) -> [Rect; 2] {
        let cx = (size.0 / 2.0).floor();
        if self.editing {
            [
                Rect::new(cx + 2.0, 196.0, 98.0, BUTTON_H),
                Rect::new(cx - 100.0, 196.0, 98.0, BUTTON_H),
            ]
        } else {
            [
                Rect::new(cx - 100.0, 196.0, 200.0, BUTTON_H),
                Rect::new(0.0, 0.0, 0.0, 0.0),
            ]
        }
    }

    fn go(&mut self, page: usize) {
        self.page = page.min(self.count().saturating_sub(1));
        self.wrapped_for = None;
        self.caret = self.pages.get(self.page).map_or(0, |p| p.chars().count());
    }

    /// Byte index of character `at` of the edited page.
    fn byte_at(&self, at: usize) -> usize {
        let page = &self.pages[self.page];
        page.char_indices().nth(at).map_or(page.len(), |(i, _)| i)
    }

    fn insert(&mut self, text: &str, newlines: bool) {
        for c in text.chars() {
            let allowed = if newlines {
                c == '\n' || !c.is_control()
            } else {
                !c.is_control()
            };
            if !allowed || c == '\u{a7}' || self.pages[self.page].chars().count() >= PAGE_CHARS {
                continue;
            }
            let at = self.byte_at(self.caret);
            self.pages[self.page].insert(at, c);
            self.caret += 1;
            self.dirty = true;
        }
        self.wrapped_for = None;
    }

    /// The wrapped row the caret is on.
    fn caret_row(&self) -> usize {
        self.rows
            .iter()
            .rposition(|(start, _)| *start <= self.caret)
            .unwrap_or(0)
    }

    /// Moves the caret `by` rows, keeping its pixel column.
    fn move_rows(&mut self, by: isize) {
        let row = self.caret_row();
        let Some((start, edges)) = self.rows.get(row) else {
            return;
        };
        let x = edges
            .get(self.caret.saturating_sub(*start))
            .copied()
            .unwrap_or(0.0);
        let Some(target) = row.checked_add_signed(by).filter(|t| *t < self.rows.len()) else {
            return;
        };
        let (tstart, tedges) = &self.rows[target];
        let col = (0..tedges.len())
            .min_by(|a, b| (tedges[*a] - x).abs().total_cmp(&(tedges[*b] - x).abs()))
            .unwrap_or(0);
        self.caret = tstart + col;
    }

    /// The edit pages as the packet carries them.
    fn edit_packet(&self, title: Option<String>) -> EditBook {
        // Trailing empty pages are not sent (the real client's Done on an empty book sent no pages).
        let mut pages = self.pages.clone();
        while pages.last().is_some_and(String::is_empty) {
            pages.pop();
        }
        EditBook {
            slot: self.slot,
            pages,
            title,
        }
    }

    fn finish(&self) -> BookAction {
        if self.editing && self.dirty {
            BookAction::Edit(self.edit_packet(None))
        } else {
            BookAction::Close
        }
    }

    pub fn key(&mut self, code: KeyCode, text: Option<&str>, ctrl: bool) -> BookAction {
        if self.titling {
            match code {
                KeyCode::Escape => {
                    // Measured (`72_book_sign_esc`): the edit screen comes back empty and its Done still sends.
                    self.titling = false;
                    self.pages = self.original.clone();
                    if self.pages.is_empty() {
                        self.pages.push(String::new());
                    }
                    self.page = 0;
                    self.caret = self.pages[0].chars().count();
                    self.wrapped_for = None;
                    self.dirty = true;
                }
                KeyCode::Enter | KeyCode::NumpadEnter if !self.title.is_empty() => {
                    return BookAction::Edit(self.edit_packet(Some(self.title.clone())));
                }
                KeyCode::Backspace => {
                    self.title.pop();
                }
                _ if !ctrl => {
                    for c in text.unwrap_or("").chars().filter(|c| !c.is_control()) {
                        if self.title.chars().count() < TITLE_CHARS {
                            self.title.push(c);
                        }
                    }
                }
                _ => {}
            }
            return BookAction::None;
        }
        match code {
            KeyCode::Escape => return self.finish(),
            KeyCode::PageUp => self.go(self.page.saturating_sub(1)),
            KeyCode::PageDown => self.next_page(),
            KeyCode::ArrowLeft if !self.editing => self.go(self.page.saturating_sub(1)),
            KeyCode::ArrowRight if !self.editing => self.next_page(),
            _ if self.editing => {
                let len = self.pages[self.page].chars().count();
                match code {
                    KeyCode::ArrowLeft => self.caret = self.caret.saturating_sub(1),
                    KeyCode::ArrowRight => self.caret = (self.caret + 1).min(len),
                    KeyCode::ArrowUp => self.move_rows(-1),
                    KeyCode::ArrowDown => self.move_rows(1),
                    KeyCode::Home => {
                        let row = self.caret_row();
                        self.caret = self.rows.get(row).map_or(0, |r| r.0);
                    }
                    KeyCode::End => {
                        let row = self.caret_row();
                        self.caret = self
                            .rows
                            .get(row)
                            .map_or(len, |(start, edges)| start + edges.len().saturating_sub(1));
                    }
                    KeyCode::Backspace if self.caret > 0 => {
                        let from = self.byte_at(self.caret - 1);
                        let to = self.byte_at(self.caret);
                        self.pages[self.page].replace_range(from..to, "");
                        self.caret -= 1;
                        self.dirty = true;
                        self.wrapped_for = None;
                    }
                    KeyCode::Delete if self.caret < len => {
                        let from = self.byte_at(self.caret);
                        let to = self.byte_at(self.caret + 1);
                        self.pages[self.page].replace_range(from..to, "");
                        self.dirty = true;
                        self.wrapped_for = None;
                    }
                    KeyCode::Enter | KeyCode::NumpadEnter => self.insert("\n", true),
                    KeyCode::Backspace | KeyCode::Delete => {}
                    _ if !ctrl => self.insert(text.unwrap_or(""), false),
                    _ => {}
                }
            }
            _ => {}
        }
        BookAction::None
    }

    fn next_page(&mut self) {
        if self.editing && self.page + 1 == self.pages.len() && self.pages.len() < MAX_BOOK_PAGES {
            // Going forward from the last page opens a new one.
            self.pages.push(String::new());
            self.dirty = true;
        }
        self.go(self.page + 1);
    }

    pub fn paste(&mut self, text: &str) {
        if self.titling {
            for c in text.chars().filter(|c| !c.is_control()) {
                if self.title.chars().count() < TITLE_CHARS {
                    self.title.push(c);
                }
            }
        } else if self.editing {
            self.insert(text, true);
        }
    }

    pub fn press(&mut self, cursor: (f32, f32), size: (f32, f32)) -> BookAction {
        let [first, second] = self.buttons(size);
        if self.titling {
            // "Sign and Close" is the left button, Cancel the right one.
            let (first, second) = (second, first);
            if first.contains(cursor) && !self.title.is_empty() {
                return BookAction::Edit(self.edit_packet(Some(self.title.clone())));
            }
            if second.contains(cursor) {
                self.titling = false;
            }
            return BookAction::None;
        }
        if first.contains(cursor) {
            return self.finish();
        }
        if self.editing && second.contains(cursor) {
            self.titling = true;
            return BookAction::None;
        }
        if self.page > 0 && Self::arrow(size, false).contains(cursor) {
            self.go(self.page - 1);
        } else if (self.page + 1 < self.count() || self.editing)
            && Self::arrow(size, true).contains(cursor)
        {
            self.next_page();
        } else if let Some((_, events)) = self.hits.iter().find(|(r, _)| r.contains(cursor))
            && let Some(click) = &events.click
        {
            if let ClickEvent::ChangePage(p) = click {
                let target = usize::try_from(p.saturating_sub(1)).unwrap_or(0);
                self.go(target);
                return BookAction::None;
            }
            return BookAction::Click(click.clone());
        }
        BookAction::None
    }

    fn wrap_current(&mut self, ui: &mut Ui) {
        let key = (self.page, self.pages.get(self.page).map_or(0, String::len));
        if self.wrapped_for == Some(key) {
            return;
        }
        let spans = if self.editing {
            vec![FlatSpan {
                text: self.pages[self.page].clone(),
                color: BLACK,
                bold: false,
                marks: 0,
                events: None,
            }]
        } else {
            self.written.get(self.page).cloned().unwrap_or_default()
        };
        self.wrapped = wrap_spans(ui, &spans, WRAP);
        self.wrapped.truncate(MAX_LINES);
        self.wrapped_for = Some(key);
        if self.editing {
            self.rows.clear();
            let page = &self.pages[self.page];
            let total = page.chars().count();
            let mut chars = page.chars().peekable();
            let mut at = 0;
            for line in &self.wrapped {
                let mut edges = vec![0.0];
                let mut text = String::new();
                for span in line {
                    for c in span.text.chars() {
                        text.push(c);
                        edges.push(ui.text_width(&text, TEXT_SIZE, Weight::Regular));
                        chars.next();
                    }
                }
                // The wrap drops the space it breaks at; the caret can still stand after it.
                if chars.peek() == Some(&' ') {
                    chars.next();
                    text.push(' ');
                    edges.push(ui.text_width(&text, TEXT_SIZE, Weight::Regular));
                }
                let len = edges.len() - 1;
                self.rows.push((at, edges));
                at += len;
                // A newline ends the row it follows.
                if chars.peek() == Some(&'\n') {
                    chars.next();
                    at += 1;
                }
            }
            self.caret = self.caret.min(total);
        }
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
        draw_dim(ui);
        let left = Self::left(size);
        match textures.sheet(Background::BookPage) {
            Some([u, v, _, _]) => ui.sprite(
                left,
                TOP,
                SHEET_W,
                SHEET_W,
                [u, v, SHEET_W, SHEET_W],
                rgb(0xffffff),
            ),
            None => ui.rect(left + 20.0, TOP, 146.0, 180.0, rgb(0xe8d8b0), 0.0),
        }
        let tr = |key: &str, fallback: &'static str| -> String {
            lang.get(key)
                .cloned()
                .unwrap_or_else(|| fallback.to_owned())
        };
        let [first, second] = self.buttons(size);
        if self.titling {
            // Measured on the real BookSignScreen: every line is centred on the text column; the note wraps to it.
            let mid = left + TEXT_X + WRAP / 2.0;
            let centred = |ui: &mut Ui, y: f32, text: &str, color: u32| {
                let width = ui.text_width(text, TEXT_SIZE, Weight::Regular);
                ui.text(
                    (mid - width / 2.0).floor(),
                    y,
                    text,
                    TEXT_SIZE,
                    Weight::Regular,
                    rgb(color),
                );
            };
            centred(ui, 34.0, &tr("book.editTitle", "Enter Book Title:"), BLACK);
            let shown = self.title.clone();
            let width = ui.text_width(&shown, TEXT_SIZE, Weight::Regular);
            let x = (mid - width / 2.0).floor();
            ui.text(x, 50.0, &shown, TEXT_SIZE, Weight::Regular, rgb(BLACK));
            if blink(now.saturating_duration_since(self.opened).as_millis()) {
                ui.text(x + width, 50.0, "_", TEXT_SIZE, Weight::Regular, rgb(BLACK));
            }
            let by = tr("book.byAuthor", "by %1$s").replace("%1$s", &self.author);
            centred(ui, 60.0, &by, 0x404040);
            let note = tr(
                "book.finalizeWarning",
                "Note! When you sign the book, it will no longer be editable.",
            );
            let mut line = String::new();
            let mut y = 82.0;
            for word in note.split(' ') {
                let tried = if line.is_empty() {
                    word.to_owned()
                } else {
                    format!("{line} {word}")
                };
                if !line.is_empty() && ui.text_width(&tried, TEXT_SIZE, Weight::Regular) > WRAP {
                    ui.text(
                        left + TEXT_X,
                        y,
                        &line,
                        TEXT_SIZE,
                        Weight::Regular,
                        rgb(BLACK),
                    );
                    y += LINE;
                    line = word.to_owned();
                } else {
                    line = tried;
                }
            }
            ui.text(
                left + TEXT_X,
                y,
                &line,
                TEXT_SIZE,
                Weight::Regular,
                rgb(BLACK),
            );
            let (finalize, cancel) = (second, first);
            draw_button(
                ui,
                finalize,
                &tr("book.finalizeButton", "Sign and Close"),
                !self.title.is_empty(),
                finalize.contains(cursor),
                0xffffff,
            );
            draw_button(
                ui,
                cancel,
                &tr("gui.cancel", "Cancel"),
                true,
                cancel.contains(cursor),
                0xffffff,
            );
            return;
        }
        let count = self.count();
        if count > 0 {
            self.wrap_current(ui);
        }
        self.hits.clear();
        for (row, line) in self.wrapped.iter().enumerate() {
            let x = left + self.text_x();
            let y = TOP + TEXT_Y + row as f32 * LINE;
            draw_spans(ui, (x, y), line, 1.0, false);
            let mut pen = x;
            for span in line {
                let width = ui.text_width(&span.text, TEXT_SIZE, Weight::Regular);
                if let Some(events) = &span.events
                    && events.click.is_some()
                {
                    self.hits
                        .push((Rect::new(pen, y, width, LINE), events.clone()));
                }
                pen += width;
            }
        }
        if self.editing && blink(now.saturating_duration_since(self.opened).as_millis()) {
            let row = self.caret_row();
            if let Some((start, edges)) = self.rows.get(row) {
                let x = left
                    + self.text_x()
                    + edges
                        .get(self.caret.saturating_sub(*start))
                        .copied()
                        .unwrap_or(0.0);
                let y = TOP + TEXT_Y + row as f32 * LINE;
                if self.caret >= self.pages[self.page].chars().count() {
                    ui.text(x, y, "_", TEXT_SIZE, Weight::Regular, rgb(BLACK));
                } else {
                    ui.rect(x, y - 1.0, 1.0, LINE, rgb(BLACK), 0.0);
                }
            } else {
                ui.text(
                    left + self.text_x(),
                    TOP + TEXT_Y,
                    "_",
                    TEXT_SIZE,
                    Weight::Regular,
                    rgb(BLACK),
                );
            }
        }
        if count > 0 {
            let template = tr("book.pageIndicator", "Page %1$s of %2$s");
            let label = template
                .replacen("%1$s", &(self.page + 1).to_string(), 1)
                .replacen("%2$s", &count.to_string(), 1);
            let width = ui.text_width(&label, TEXT_SIZE, Weight::Regular);
            ui.text(
                left + SHEET_W - 44.0 - width,
                TOP + 16.0,
                &label,
                TEXT_SIZE,
                Weight::Regular,
                rgb(BLACK),
            );
        }
        for (forward, show) in [
            (false, self.page > 0),
            (true, self.page + 1 < count || self.editing),
        ] {
            if show {
                let rect = Self::arrow(size, forward);
                let (plain, lit) = if forward {
                    (Sprite::PageForward, Sprite::PageForwardHighlighted)
                } else {
                    (Sprite::PageBackward, Sprite::PageBackwardHighlighted)
                };
                let sprite = if rect.contains(cursor) { lit } else { plain };
                if let Some(src) = textures.sprite(sprite) {
                    ui.sprite(rect.x, rect.y, rect.w, rect.h, src, rgb(0xffffff));
                }
            }
        }
        draw_button(
            ui,
            first,
            &tr("gui.done", "Done"),
            true,
            first.contains(cursor),
            0xffffff,
        );
        if self.editing {
            draw_button(
                ui,
                second,
                &tr("book.signButton", "Sign"),
                true,
                second.contains(cursor),
                0xffffff,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_protocol::Packet;

    const SIZE: (f32, f32) = (427.0, 240.0);

    fn now() -> Instant {
        Instant::now()
    }

    fn written(pages: &[&str]) -> BookScreen {
        let tags: Vec<Nbt> = pages.iter().map(|p| Nbt::String((*p).into())).collect();
        BookScreen::written(&tags, &Lang::new(), now())
    }

    fn draw(book: &mut BookScreen) {
        let mut ui = Ui::new();
        ui.begin(854, 480, 2.0);
        book.draw(
            &mut ui,
            (0.0, 0.0),
            &Lang::new(),
            now(),
            &ContainerTextures::empty(),
        );
    }

    #[test]
    fn page_buttons_turn_pages_within_the_book() {
        let mut book = written(&["a", "b", "c"]);
        draw(&mut book);
        let forward = BookScreen::arrow(SIZE, true);
        let at = (forward.x + 1.0, forward.y + 1.0);
        book.press(at, SIZE);
        book.press(at, SIZE);
        assert_eq!(book.page, 2);
        book.press(at, SIZE);
        assert_eq!(book.page, 2, "no page past the last in a written book");
        let back = BookScreen::arrow(SIZE, false);
        book.press((back.x + 1.0, back.y + 1.0), SIZE);
        assert_eq!(book.page, 1);
    }

    #[test]
    fn done_closes_without_sending_anything_for_a_written_book() {
        let mut book = written(&["a"]);
        let [done, _] = book.buttons(SIZE);
        assert_eq!(
            book.press((done.x + 1.0, done.y + 1.0), SIZE),
            BookAction::Close
        );
        assert_eq!(book.key(KeyCode::Escape, None, false), BookAction::Close);
    }

    #[test]
    fn a_change_page_click_jumps_and_other_clicks_are_handed_up() {
        let event = |click: ClickEvent| {
            Nbt::Compound(vec![
                ("text".into(), Nbt::String("go".into())),
                (
                    "click_event".into(),
                    Nbt::Compound(match click {
                        ClickEvent::ChangePage(p) => vec![
                            ("action".into(), Nbt::String("change_page".into())),
                            ("page".into(), Nbt::Int(p)),
                        ],
                        ClickEvent::RunCommand(c) => vec![
                            ("action".into(), Nbt::String("run_command".into())),
                            ("command".into(), Nbt::String(c)),
                        ],
                        _ => unreachable!(),
                    }),
                ),
            ])
        };
        let pages = [
            event(ClickEvent::ChangePage(3)),
            Nbt::String("two".into()),
            Nbt::String("three".into()),
        ];
        let mut book = BookScreen::written(&pages, &Lang::new(), now());
        draw(&mut book);
        let (rect, _) = book.hits[0].clone();
        book.press((rect.x + 1.0, rect.y + 1.0), SIZE);
        assert_eq!(book.page, 2);

        let pages = [event(ClickEvent::RunCommand("home".into()))];
        let mut book = BookScreen::written(&pages, &Lang::new(), now());
        draw(&mut book);
        let (rect, _) = book.hits[0].clone();
        assert_eq!(
            book.press((rect.x + 1.0, rect.y + 1.0), SIZE),
            BookAction::Click(ClickEvent::RunCommand("home".into()))
        );
    }

    #[test]
    fn writing_then_done_sends_the_pages_once_changed() {
        let mut book = BookScreen::editable(vec![], 3, now());
        assert_eq!(book.key(KeyCode::Escape, None, false), BookAction::Close);
        book.key(KeyCode::KeyA, Some("hi"), false);
        book.key(KeyCode::Enter, None, false);
        book.key(KeyCode::KeyA, Some("yo"), false);
        draw(&mut book);
        let action = book.key(KeyCode::Escape, None, false);
        assert_eq!(
            action,
            BookAction::Edit(EditBook {
                slot: 3,
                pages: vec!["hi\nyo".into()],
                title: None
            })
        );
    }

    #[test]
    fn forward_on_the_last_page_adds_one_up_to_the_limit() {
        let mut book = BookScreen::editable(vec![String::new()], 0, now());
        for _ in 0..200 {
            book.key(KeyCode::PageDown, None, false);
        }
        assert_eq!(book.pages.len(), MAX_BOOK_PAGES);
    }

    #[test]
    fn signing_sends_the_title() {
        let mut book = BookScreen::editable(vec!["x".into()], 40, now());
        draw(&mut book);
        let [_, sign] = book.buttons(SIZE);
        book.press((sign.x + 1.0, sign.y + 1.0), SIZE);
        assert!(book.titling);
        book.key(KeyCode::KeyA, Some(&"t".repeat(40)), false);
        assert_eq!(book.title.chars().count(), TITLE_CHARS);
        draw(&mut book);
        let action = book.key(KeyCode::Enter, None, false);
        let BookAction::Edit(p) = action else {
            panic!("{action:?}")
        };
        assert_eq!(p.slot, 40);
        assert_eq!(p.title.as_deref().map(str::len), Some(TITLE_CHARS));
    }

    #[test]
    fn a_page_stops_at_the_vanilla_length() {
        let mut book = BookScreen::editable(vec![], 0, now());
        book.paste(&"x".repeat(5000));
        assert_eq!(book.pages[0].chars().count(), PAGE_CHARS);
    }

    /// The real 1.21.11 client's Edit Book for the same typing (oracle scenario
    /// `35_book_quill`, wire from `book_quill_done.json`): the text, three Left, X, Up, Y.
    const REAL_EDIT_BOOK: &str = "00014854686520717569636b2062726f776e20666f78206a756d7073206f76657220746865206c617a7920646f6720616e64206b65657073592072756e6e696e672066617220615877617900";

    /// The Up key needs the font's widths, which a unit test does not have; the frame of
    /// `book_quill-quill` (the Y lands after "keeps") covers it. Here: the packet is the bytes
    /// the real client sent for the page the real run ended with.
    #[test]
    fn edit_book_matches_the_real_clients_bytes() {
        let packet = EditBook {
            slot: 0,
            pages: vec![
                "The quick brown fox jumps over the lazy dog and keepsY running far aXway".into(),
            ],
            title: None,
        };
        let hex: String = packet.encode().unwrap()[1..]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hex, REAL_EDIT_BOOK);
    }

    /// The real client's Edit Book when the same page is signed as "My Book" (oracle scenario
    /// `70_book_sign`, wire from `book_sign.json`): the page, then a present title.
    #[test]
    fn signing_matches_the_real_clients_bytes() {
        let packet = EditBook {
            slot: 0,
            pages: vec![
                "The quick brown fox jumps over the lazy dog and keepsY running far aXway".into(),
            ],
            title: Some("My Book".into()),
        };
        let hex: String = packet.encode().unwrap()[1..]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(
            hex,
            "00014854686520717569636b2062726f776e20666f78206a756d7073206f76657220746865206c617a7920646f6720616e64206b65657073592072756e6e696e672066617220615877617901074d7920426f6f6b"
        );
    }

    /// Escape on the title screen (`72_book_sign_esc`) brings back an edit screen built from the item, so the
    /// typing is gone, and Done sends no pages (wire `000000`); Cancel (`71_book_sign_cancel`) keeps the text.
    #[test]
    fn escape_on_the_title_screen_drops_the_typing_and_cancel_keeps_it() {
        let mut book = BookScreen::editable(vec![], 0, now());
        book.key(KeyCode::KeyA, Some("typed"), false);
        book.titling = true;
        book.titling = false; // Cancel
        assert_eq!(book.pages[0], "typed");
        book.titling = true;
        book.key(KeyCode::Escape, None, false);
        assert!(!book.titling);
        assert_eq!(book.pages, vec![String::new()]);
        let BookAction::Edit(p) = book.key(KeyCode::Escape, None, false) else {
            panic!("Done must send")
        };
        assert!(p.pages.is_empty());
        assert_eq!(p.encode().unwrap()[1..], [0, 0, 0]);
    }

    #[test]
    fn the_cursor_moves_within_a_page() {
        let mut book = BookScreen::editable(vec!["abc".into()], 0, now());
        draw(&mut book);
        book.key(KeyCode::Home, None, false);
        book.key(KeyCode::KeyZ, Some("Z"), false);
        draw(&mut book);
        book.key(KeyCode::End, None, false);
        book.key(KeyCode::KeyE, Some("E"), false);
        book.key(KeyCode::ArrowLeft, None, false);
        book.key(KeyCode::Delete, None, false);
        book.key(KeyCode::Backspace, None, false);
        assert_eq!(book.pages[0], "Zab");
    }
}
