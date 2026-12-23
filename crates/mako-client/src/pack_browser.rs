use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use mako_assets::{GUI_BACKGROUND, Image};
use mako_inventory::text_edit::Clipboard;
use mako_render::{Ui, rgb, rgba};
use winit::keyboard::KeyCode;

use crate::catalog_icons;
use crate::font::{BitmapFont, LINE};
use crate::modrinth::{self, Failure, Hit, PAGE_SIZE, Page, Progress, Sort};
use crate::pack_menu::{PACK_ICON_HEIGHT, PACK_ICON_WIDTH, PACK_ICON_X, PACK_ICON_Y, fitted};
use crate::text_field;
use crate::widgets::{self, BUTTON_H, FIELD_H, Field, List, Rect};

const ICON: f32 = 32.0;
const ROW: f32 = 36.0;
const TOP: f32 = 52.0;
const FOOT: f32 = 40.0;
const MARGIN: f32 = 8.0;
const SEARCH_W: f32 = 52.0;
const SORT_W: f32 = 96.0;
const PAGE_BUTTON_W: f32 = 56.0;
const BACK_W: f32 = 70.0;
const QUERY_MAX: usize = 64;
const WHITE: u32 = 0xffffff;
const LIGHT: u32 = 0xa0a0a0;
const GRAY: u32 = 0x808080;
const RED: u32 = 0xff5555;
const GREEN: u32 = 0x55ff55;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserAction {
    None,
    Click,
    Close,
}

enum Event {
    Page(u64, Result<Page, Failure>),
    Icon(u64, usize, Option<Image>),
    Installed(Result<String, Failure>),
}

struct Install {
    id: String,
    progress: Arc<Progress>,
    shown: u64,
}

pub struct PackBrowser {
    game_version: String,
    dir: Option<PathBuf>,
    field: Field,
    sort: Sort,
    offset: usize,
    total: usize,
    hits: Vec<Hit>,
    icons: Vec<Option<Image>>,
    icons_dirty: bool,
    selected: Option<usize>,
    installed: Vec<String>,
    searching: bool,
    error: Option<String>,
    notice: Option<String>,
    page_text: String,
    progress_text: String,
    install: Option<Install>,
    scroll: f32,
    drag: Option<(f32, f32)>,
    cursor: (f32, f32),
    generation: u64,
    search_cancel: Arc<AtomicBool>,
    opened: Instant,
    tx: Sender<Event>,
    rx: Receiver<Event>,
}

impl Drop for PackBrowser {
    fn drop(&mut self) {
        self.search_cancel.store(true, Ordering::Relaxed);
        if let Some(install) = &self.install {
            install.progress.cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl PackBrowser {
    pub fn new(game_version: &str, dir: Option<PathBuf>) -> Self {
        let mut browser = Self::build(game_version, dir);
        browser.search();
        browser
    }

    fn build(game_version: &str, dir: Option<PathBuf>) -> Self {
        let (tx, rx) = channel();
        Self {
            game_version: game_version.to_string(),
            dir,
            field: Field::new("", QUERY_MAX),
            sort: Sort::default(),
            offset: 0,
            total: 0,
            hits: Vec::new(),
            icons: Vec::new(),
            icons_dirty: true,
            selected: None,
            installed: Vec::new(),
            searching: false,
            error: None,
            notice: None,
            page_text: String::new(),
            progress_text: String::new(),
            install: None,
            scroll: 0.0,
            drag: None,
            cursor: (-1.0, -1.0),
            generation: 0,
            search_cancel: Arc::new(AtomicBool::new(false)),
            opened: Instant::now(),
            tx,
            rx,
        }
    }

    fn search(&mut self) {
        self.search_cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.search_cancel = cancel.clone();
        self.generation += 1;
        self.searching = true;
        self.error = None;
        self.notice = None;
        let generation = self.generation;
        let query = self.field.text();
        let version = self.game_version.clone();
        let (sort, offset) = (self.sort, self.offset);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = modrinth::search(&query, &version, sort, offset);
            let urls: Vec<_> = result
                .as_ref()
                .map(|page| page.hits.iter().map(|hit| hit.icon_url.clone()).collect())
                .unwrap_or_default();
            if tx.send(Event::Page(generation, result)).is_err() {
                return;
            }
            for (index, url) in urls.into_iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let image = url
                    .and_then(|url| modrinth::fetch_icon(&url))
                    .and_then(|bytes| catalog_icons::decode(&bytes));
                if tx.send(Event::Icon(generation, index, image)).is_err() {
                    return;
                }
            }
        });
    }

    fn start_install(&mut self, project_id: String) {
        let Some(dir) = self.dir.clone() else {
            self.error = Some("Cannot find the Minecraft folder.".into());
            return;
        };
        let progress = Arc::new(Progress::new());
        self.install = Some(Install {
            id: project_id.clone(),
            progress: progress.clone(),
            shown: u64::MAX,
        });
        self.error = None;
        self.notice = None;
        self.progress_text.clear();
        let version = self.game_version.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = modrinth::install(&dir, &project_id, &version, &progress);
            let _ = tx.send(Event::Installed(result));
        });
    }

    pub fn poll(&mut self) -> Option<String> {
        let mut installed = None;
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Page(generation, result) if generation == self.generation => {
                    self.searching = false;
                    match result {
                        Ok(page) => self.show_page(page),
                        Err(failure) => self.error = Some(failure.to_string()),
                    }
                }
                Event::Icon(generation, index, image) if generation == self.generation => {
                    if let Some(slot) = self.icons.get_mut(index) {
                        *slot = image;
                        self.icons_dirty = true;
                    }
                }
                Event::Installed(result) => {
                    let id = self.install.take().map(|install| install.id);
                    match result {
                        Ok(name) => {
                            self.notice = Some(format!("Installed {name}."));
                            self.installed.extend(id);
                            installed = Some(name);
                        }
                        Err(failure) => self.error = Some(failure.to_string()),
                    }
                }
                _ => {}
            }
        }
        if let Some(install) = &mut self.install {
            let done = install.progress.done.load(Ordering::Relaxed);
            if done != install.shown {
                install.shown = done;
                let total = install.progress.total.load(Ordering::Relaxed);
                self.progress_text.clear();
                if let Some(percent) = (done * 100).checked_div(total) {
                    let _ = write!(
                        self.progress_text,
                        "{percent}% of {:.1} MB",
                        total as f64 / (1024.0 * 1024.0)
                    );
                } else {
                    self.progress_text.push_str("Looking up the file...");
                }
            }
        }
        installed
    }

    fn show_page(&mut self, page: Page) {
        self.hits = page.hits;
        self.icons = vec![None; self.hits.len()];
        self.icons_dirty = true;
        self.total = page.total;
        self.selected = None;
        self.scroll = 0.0;
        self.page_text.clear();
        let _ = write!(
            self.page_text,
            "Page {} of {}",
            self.offset / PAGE_SIZE + 1,
            self.total.div_ceil(PAGE_SIZE).max(1)
        );
    }

    pub fn mark_icons_dirty(&mut self) {
        self.icons_dirty = true;
    }

    pub fn take_icons_dirty(&mut self) -> bool {
        std::mem::take(&mut self.icons_dirty)
    }

    pub fn icon_sheet(&self) -> Image {
        let mut rgba = vec![0; (PACK_ICON_WIDTH * PACK_ICON_HEIGHT * 4) as usize];
        let cell = ICON as u32;
        let across = PACK_ICON_WIDTH / cell;
        for (i, icon) in self.icons.iter().enumerate() {
            let Some(image) = icon else { continue };
            let (tx, ty) = (i as u32 % across * cell, i as u32 / across * cell);
            if ty + cell > PACK_ICON_HEIGHT || image.width == 0 || image.height == 0 {
                break;
            }
            for y in 0..cell {
                for x in 0..cell {
                    let from = (((y * image.height / cell) * image.width + x * image.width / cell)
                        * 4) as usize;
                    let to = (((ty + y) * PACK_ICON_WIDTH + tx + x) * 4) as usize;
                    if let Some(pixel) = image.rgba.get(from..from + 4) {
                        rgba[to..to + 4].copy_from_slice(pixel);
                    }
                }
            }
        }
        Image {
            width: PACK_ICON_WIDTH,
            height: PACK_ICON_HEIGHT,
            rgba,
        }
    }

    fn columns(size: (f32, f32)) -> [f32; 4] {
        let width = size.0.floor();
        let list = ((width - 3.0 * MARGIN) * 0.58).floor().max(0.0);
        [
            MARGIN,
            list,
            2.0 * MARGIN + list,
            (width - 3.0 * MARGIN - list).max(0.0),
        ]
    }

    fn list(&self, size: (f32, f32)) -> List {
        let [x, width, ..] = Self::columns(size);
        List {
            top: TOP,
            bottom: (size.1.floor() - FOOT).max(TOP),
            slot: ROW,
            rows: self.hits.len(),
            bar_x: x + width - 6.0,
            lead: 0.0,
        }
    }

    fn field_rect((w, _): (f32, f32)) -> Rect {
        Rect::new(
            MARGIN,
            24.0,
            (w.floor() - 2.0 * MARGIN - SEARCH_W - SORT_W - 8.0).max(40.0),
            FIELD_H,
        )
    }

    fn search_rect(size: (f32, f32)) -> Rect {
        let field = Self::field_rect(size);
        Rect::new(field.x + field.w + 4.0, 24.0, SEARCH_W, BUTTON_H)
    }

    fn sort_rect(size: (f32, f32)) -> Rect {
        let search = Self::search_rect(size);
        Rect::new(search.x + search.w + 4.0, 24.0, SORT_W, BUTTON_H)
    }

    fn foot_y(size: (f32, f32)) -> f32 {
        size.1.floor() - 24.0
    }

    fn prev_rect(size: (f32, f32)) -> Rect {
        Rect::new(MARGIN, Self::foot_y(size), PAGE_BUTTON_W, BUTTON_H)
    }

    fn next_rect(size: (f32, f32)) -> Rect {
        Rect::new(
            MARGIN + PAGE_BUTTON_W + 4.0,
            Self::foot_y(size),
            PAGE_BUTTON_W,
            BUTTON_H,
        )
    }

    fn back_rect(size: (f32, f32)) -> Rect {
        Rect::new(
            size.0.floor() - MARGIN - BACK_W,
            Self::foot_y(size),
            BACK_W,
            BUTTON_H,
        )
    }

    fn install_rect(&self, size: (f32, f32)) -> Rect {
        let [_, _, x, width] = Self::columns(size);
        Rect::new(
            x + 4.0,
            self.list(size).bottom - 24.0,
            (width - 8.0).max(0.0),
            BUTTON_H,
        )
    }

    fn row_rect(&self, size: (f32, f32), row: usize) -> Rect {
        let [x, width, ..] = Self::columns(size);
        let list = self.list(size);
        Rect::new(
            x + 2.0,
            list.row_y(row, list.clamp(self.scroll)),
            (width - 8.0).max(0.0),
            ICON,
        )
    }

    pub fn page_offset(offset: usize, total: usize, forward: bool) -> Option<usize> {
        if forward {
            (offset + PAGE_SIZE < total).then_some(offset + PAGE_SIZE)
        } else {
            offset.checked_sub(PAGE_SIZE)
        }
    }

    fn turn_page(&mut self, forward: bool) -> bool {
        let Some(offset) = Self::page_offset(self.offset, self.total, forward) else {
            return false;
        };
        self.offset = offset;
        self.search();
        true
    }

    pub fn set_cursor(&mut self, cursor: (f32, f32), size: (f32, f32)) {
        self.cursor = cursor;
        let Some((mouse_y, scroll)) = self.drag else {
            return;
        };
        let list = self.list(size);
        let Some(thumb) = list.scrollbar_thumb() else {
            return;
        };
        let track = list.bottom - list.top - thumb;
        self.scroll = list.clamp(scroll + (cursor.1 - mouse_y) * list.max_scroll() / track);
    }

    pub fn release(&mut self) {
        self.drag = None;
    }

    pub fn wheel(&mut self, notches: i32, size: (f32, f32)) {
        let list = self.list(size);
        if Rect::new(
            MARGIN,
            list.top,
            Self::columns(size)[1],
            list.bottom - list.top,
        )
        .contains(self.cursor)
        {
            self.scroll = list.wheel(self.scroll, notches);
        }
    }

    pub fn press(&mut self, size: (f32, f32)) -> BrowserAction {
        let cursor = self.cursor;
        if Self::back_rect(size).contains(cursor) {
            return BrowserAction::Close;
        }
        if Self::search_rect(size).contains(cursor) {
            self.offset = 0;
            self.search();
            return BrowserAction::Click;
        }
        if Self::sort_rect(size).contains(cursor) {
            self.sort = self.sort.next();
            self.offset = 0;
            self.search();
            return BrowserAction::Click;
        }
        if Self::prev_rect(size).contains(cursor) {
            return Self::click_if(self.turn_page(false));
        }
        if Self::next_rect(size).contains(cursor) {
            return Self::click_if(self.turn_page(true));
        }
        if self.install_rect(size).contains(cursor) && self.selected.is_some() {
            return self.press_install();
        }
        let list = self.list(size);
        if !list.holds(cursor.1) {
            return BrowserAction::None;
        }
        if cursor.0 >= list.bar_x && cursor.0 < list.bar_x + 6.0 && list.scrollbar_thumb().is_some()
        {
            self.drag = Some((cursor.1, list.clamp(self.scroll)));
            return BrowserAction::Click;
        }
        match (0..self.hits.len()).find(|&row| self.row_rect(size, row).contains(cursor)) {
            Some(row) => {
                self.selected = Some(row);
                BrowserAction::Click
            }
            None => BrowserAction::None,
        }
    }

    fn click_if(yes: bool) -> BrowserAction {
        if yes {
            BrowserAction::Click
        } else {
            BrowserAction::None
        }
    }

    fn press_install(&mut self) -> BrowserAction {
        if let Some(install) = &self.install {
            install.progress.cancel.store(true, Ordering::Relaxed);
            return BrowserAction::Click;
        }
        let Some(hit) = self.selected.and_then(|row| self.hits.get(row)) else {
            return BrowserAction::None;
        };
        if self.installed.contains(&hit.id) {
            return BrowserAction::None;
        }
        let id = hit.id.clone();
        self.start_install(id);
        BrowserAction::Click
    }

    pub fn edit(
        &mut self,
        code: KeyCode,
        text: Option<&str>,
        ctrl: bool,
        shift: bool,
        clipboard: &mut dyn Clipboard,
    ) {
        if matches!(code, KeyCode::Enter | KeyCode::NumpadEnter) {
            self.offset = 0;
            self.search();
        } else if !self.field.press(code, ctrl, shift, clipboard)
            && !ctrl
            && let Some(text) = text
        {
            self.field.type_text(text);
        }
    }

    pub fn draw(&self, ui: &mut Ui, font: &BitmapFont) {
        let size = ui.size();
        let [list_x, list_w, det_x, det_w] = Self::columns(size);
        let list = self.list(size);
        let scroll = list.clamp(self.scroll);
        widgets::background(ui);
        for (x, w) in [(list_x, list_w), (det_x, det_w)] {
            ui.rect(x, TOP, w, list.bottom - TOP, rgba(0x000000, 0.5), 0.0);
        }
        for row in 0..self.hits.len() {
            let rect = self.row_rect(size, row);
            if rect.y + ICON < list.top || rect.y > list.bottom {
                continue;
            }
            self.draw_row(ui, font, size, row, rect);
        }
        widgets::background_band(ui, 0.0, TOP);
        widgets::background_band(ui, list.bottom, size.1);
        ui.rect(list_x, list.bottom - 2.0, list_w, 2.0, rgba(0, 0.65), 0.0);
        ui.rect(det_x, list.bottom - 2.0, det_w, 2.0, rgba(0, 0.65), 0.0);
        list.draw_scrollbar(ui, scroll);
        let cx = (size.0 / 2.0).floor();
        font.draw_centered(ui, cx, 8.0, "Download Resource Packs", rgb(WHITE));
        let field = Self::field_rect(size);
        let blink = text_field::blink(self.opened.elapsed().as_millis());
        self.field.draw(ui, font, field, true, blink);
        let cursor = self.cursor;
        let busy = self.searching;
        for (rect, label, enabled) in [
            (Self::search_rect(size), "Search", true),
            (Self::sort_rect(size), self.sort.label(), true),
            (
                Self::prev_rect(size),
                "Prev",
                Self::page_offset(self.offset, self.total, false).is_some(),
            ),
            (
                Self::next_rect(size),
                "Next",
                Self::page_offset(self.offset, self.total, true).is_some(),
            ),
            (Self::back_rect(size), "Back", true),
        ] {
            widgets::button(
                ui,
                font,
                rect,
                fitted(font, label, rect.w - 4.0),
                enabled,
                cursor,
            );
        }
        if !self.page_text.is_empty() {
            let left = Self::next_rect(size).x + PAGE_BUTTON_W;
            let right = Self::back_rect(size).x;
            font.draw_centered(
                ui,
                ((left + right) / 2.0).floor(),
                Self::foot_y(size) + 6.0,
                fitted(font, &self.page_text, right - left),
                rgb(LIGHT),
            );
        }
        let status = if let Some(error) = &self.error {
            Some((error.as_str(), RED))
        } else if busy {
            Some(("Searching...", LIGHT))
        } else if let Some(notice) = &self.notice {
            Some((notice.as_str(), GREEN))
        } else if self.hits.is_empty() {
            Some(("No packs found for this game version.", LIGHT))
        } else {
            None
        };
        if let Some((text, color)) = status {
            font.draw_centered(
                ui,
                cx,
                list.bottom + 6.0,
                fitted(font, text, size.0 - 2.0 * MARGIN),
                rgb(color),
            );
        }
        self.draw_details(ui, font, size);
    }

    fn draw_row(&self, ui: &mut Ui, font: &BitmapFont, size: (f32, f32), row: usize, rect: Rect) {
        let hit = &self.hits[row];
        let list = self.list(size);
        let hover = list.holds(self.cursor.1) && rect.contains(self.cursor);
        if self.selected == Some(row) {
            ui.rect(rect.x, rect.y, rect.w, rect.h, rgba(0xffffff, 0.16), 0.0);
        } else if hover {
            ui.rect(rect.x, rect.y, rect.w, rect.h, rgba(0xffffff, 0.08), 0.0);
        }
        self.draw_icon(ui, row, rect.x, rect.y);
        let x = rect.x + ICON + 4.0;
        let max = (rect.w - ICON - 4.0).max(1.0);
        font.draw(
            ui,
            x,
            rect.y + 1.0,
            fitted(font, &hit.title, max),
            rgb(WHITE),
        );
        font.draw(
            ui,
            x,
            rect.y + 12.0,
            fitted(font, &hit.author, max),
            rgb(LIGHT),
        );
        font.draw(
            ui,
            x,
            rect.y + 23.0,
            fitted(font, &hit.description, max),
            rgb(GRAY),
        );
    }

    fn draw_icon(&self, ui: &mut Ui, row: usize, x: f32, y: f32) {
        let tex = if self.icons.get(row).is_some_and(Option::is_some) {
            let across = PACK_ICON_WIDTH / ICON as u32;
            [
                (PACK_ICON_X + row as u32 % across * ICON as u32) as f32,
                (PACK_ICON_Y + row as u32 / across * ICON as u32) as f32,
                ICON,
                ICON,
            ]
        } else {
            [
                GUI_BACKGROUND.x as f32,
                GUI_BACKGROUND.y as f32,
                GUI_BACKGROUND.size as f32,
                GUI_BACKGROUND.size as f32,
            ]
        };
        ui.sprite(x, y, ICON, ICON, tex, rgb(WHITE));
    }

    fn draw_details(&self, ui: &mut Ui, font: &BitmapFont, size: (f32, f32)) {
        let [_, _, x, width] = Self::columns(size);
        let bottom = self.list(size).bottom;
        let Some(hit) = self.selected.and_then(|row| self.hits.get(row)) else {
            font.draw_centered(
                ui,
                (x + width / 2.0).floor(),
                TOP + 8.0,
                fitted(font, "Select a pack", width - 8.0),
                rgb(GRAY),
            );
            return;
        };
        let row = self.selected.unwrap_or_default();
        let inner = (width - 8.0).max(1.0);
        self.draw_icon(ui, row, x + 4.0, TOP + 4.0);
        let text_x = x + 4.0 + ICON + 4.0;
        let text_w = (inner - ICON - 4.0).max(1.0);
        font.draw(
            ui,
            text_x,
            TOP + 5.0,
            fitted(font, &hit.title, text_w),
            rgb(WHITE),
        );
        font.draw(
            ui,
            text_x,
            TOP + 16.0,
            fitted(font, &hit.author, text_w),
            rgb(LIGHT),
        );
        let mut line = TOP + 27.0;
        let mut count = hit.downloads.clone();
        count.push_str(" downloads");
        font.draw(ui, text_x, line, fitted(font, &count, text_w), rgb(LIGHT));
        line = TOP + 4.0 + ICON + 4.0;
        if let Some(license) = &hit.license {
            let mut label = String::from("License: ");
            label.push_str(license);
            font.draw(ui, x + 4.0, line, fitted(font, &label, inner), rgb(LIGHT));
            line += LINE + 3.0;
        }
        let mut rest = hit.description.as_str();
        while !rest.is_empty() && line + LINE <= bottom - 52.0 {
            let (current, next) = next_line(font, rest, inner);
            font.draw(ui, x + 4.0, line, current, rgb(GRAY));
            rest = next;
            line += LINE;
        }
        let progress = self.install.as_ref();
        let note_y = bottom - 46.0;
        if progress.is_some() {
            font.draw(
                ui,
                x + 4.0,
                note_y,
                fitted(font, &self.progress_text, inner),
                rgb(LIGHT),
            );
            let total = progress.map_or(0, |i| i.progress.total.load(Ordering::Relaxed));
            let done = progress.map_or(0, |i| i.progress.done.load(Ordering::Relaxed));
            ui.rect(x + 4.0, bottom - 34.0, inner, 6.0, rgb(0), 0.0);
            let fill = if total == 0 {
                0.0
            } else {
                (inner - 2.0) * (done as f32 / total as f32).clamp(0.0, 1.0)
            };
            ui.rect(x + 5.0, bottom - 33.0, fill, 4.0, rgb(0x55ff55), 0.0);
        } else {
            font.draw(
                ui,
                x + 4.0,
                note_y,
                fitted(font, &modrinth::project_page(&hit.slug), inner),
                rgb(GRAY),
            );
        }
        let (label, enabled) = if self.install.is_some() {
            ("Cancel", true)
        } else if self.installed.contains(&hit.id) {
            ("Installed", false)
        } else {
            ("Install", self.dir.is_some())
        };
        widgets::button(
            ui,
            font,
            self.install_rect(size),
            label,
            enabled,
            self.cursor,
        );
    }
}

fn next_line<'a>(font: &BitmapFont, text: &'a str, max: f32) -> (&'a str, &'a str) {
    let mut width = 0.0;
    let mut space = None;
    for (i, c) in text.char_indices() {
        width += font.char_advance(c);
        if width > max && i > 0 {
            let at = space.unwrap_or(i);
            return (&text[..at], text[at..].trim_start());
        }
        if c == ' ' {
            space = Some(i);
        }
    }
    (text, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f32, f32) = (426.0, 240.0);

    fn hit(n: usize) -> Hit {
        Hit {
            id: format!("ID{n}"),
            slug: format!("pack-{n}"),
            title: format!("Pack {n}"),
            author: "Author".into(),
            description: "A description".into(),
            downloads: "1.2k".into(),
            license: Some("MIT".into()),
            icon_url: None,
        }
    }

    fn page(count: usize, total: usize) -> Page {
        Page {
            hits: (0..count).map(hit).collect(),
            offset: 0,
            total,
        }
    }

    fn browser() -> PackBrowser {
        PackBrowser::build("1.8.9", None)
    }

    #[test]
    fn page_event_fills_the_list_and_stale_pages_are_ignored() {
        let mut browser = browser();
        browser.generation = 2;
        browser.tx.send(Event::Page(1, Ok(page(3, 3)))).unwrap();
        assert_eq!(browser.poll(), None);
        assert!(browser.hits.is_empty());
        browser.tx.send(Event::Page(2, Ok(page(3, 25)))).unwrap();
        browser.poll();
        assert_eq!(browser.hits.len(), 3);
        assert_eq!(browser.icons.len(), 3);
        assert_eq!(browser.page_text, "Page 1 of 3");
        assert!(browser.take_icons_dirty());
        assert!(!browser.take_icons_dirty());
    }

    #[test]
    fn failed_search_shows_the_message() {
        let mut browser = browser();
        browser
            .tx
            .send(Event::Page(0, Err(Failure::RateLimited)))
            .unwrap();
        browser.poll();
        assert_eq!(
            browser.error.as_deref(),
            Some(Failure::RateLimited.to_string().as_str())
        );
    }

    #[test]
    fn icon_event_fills_a_slot_and_lands_in_the_sheet() {
        let mut browser = browser();
        browser.show_page(page(2, 2));
        let image = Image {
            width: 1,
            height: 1,
            rgba: vec![9, 8, 7, 255],
        };
        browser.tx.send(Event::Icon(0, 1, Some(image))).unwrap();
        browser.tx.send(Event::Icon(0, 5, None)).unwrap();
        browser.poll();
        let sheet = browser.icon_sheet();
        let at = (32 * 4) as usize;
        assert_eq!(&sheet.rgba[..4], &[0, 0, 0, 0]);
        assert_eq!(&sheet.rgba[at..at + 4], &[9, 8, 7, 255]);
    }

    #[test]
    fn installed_event_reports_the_file_and_locks_the_button() {
        let mut browser = browser();
        browser.show_page(page(2, 2));
        browser.selected = Some(1);
        browser.install = Some(Install {
            id: "ID1".into(),
            progress: Arc::new(Progress::new()),
            shown: u64::MAX,
        });
        browser
            .tx
            .send(Event::Installed(Ok("Good.zip".into())))
            .unwrap();
        assert_eq!(browser.poll().as_deref(), Some("Good.zip"));
        assert!(browser.install.is_none());
        assert_eq!(browser.installed, ["ID1"]);
        assert_eq!(browser.press_install(), BrowserAction::None);
    }

    #[test]
    fn failed_install_keeps_the_pack_installable() {
        let mut browser = browser();
        browser.show_page(page(1, 1));
        browser.selected = Some(0);
        browser
            .tx
            .send(Event::Installed(Err(Failure::BadHash)))
            .unwrap();
        assert_eq!(browser.poll(), None);
        assert!(browser.installed.is_empty());
        assert_eq!(
            browser.error.as_deref(),
            Some(Failure::BadHash.to_string().as_str())
        );
    }

    #[test]
    fn progress_text_follows_the_download() {
        let mut browser = browser();
        let progress = Arc::new(Progress::new());
        progress.total.store(4 * 1024 * 1024, Ordering::Relaxed);
        progress.done.store(1024 * 1024, Ordering::Relaxed);
        browser.install = Some(Install {
            id: "ID0".into(),
            progress,
            shown: u64::MAX,
        });
        browser.poll();
        assert_eq!(browser.progress_text, "25% of 4.0 MB");
    }

    #[test]
    fn pages_move_only_inside_the_results() {
        assert_eq!(PackBrowser::page_offset(0, 25, false), None);
        assert_eq!(PackBrowser::page_offset(0, 25, true), Some(10));
        assert_eq!(PackBrowser::page_offset(20, 25, true), None);
        assert_eq!(PackBrowser::page_offset(20, 25, false), Some(10));
        assert_eq!(PackBrowser::page_offset(0, 10, true), None);
    }

    #[test]
    fn clicking_a_row_selects_it_and_back_closes() {
        let mut browser = browser();
        browser.show_page(page(3, 3));
        let row = browser.row_rect(SIZE, 1);
        browser.set_cursor((row.x + 5.0, row.y + 5.0), SIZE);
        assert_eq!(browser.press(SIZE), BrowserAction::Click);
        assert_eq!(browser.selected, Some(1));
        let back = PackBrowser::back_rect(SIZE);
        browser.set_cursor((back.x + 2.0, back.y + 2.0), SIZE);
        assert_eq!(browser.press(SIZE), BrowserAction::Close);
        browser.set_cursor((300.0, 100.0), SIZE);
        assert_eq!(browser.press(SIZE), BrowserAction::None);
    }

    #[test]
    fn install_without_a_folder_shows_an_error() {
        let mut browser = browser();
        browser.show_page(page(1, 1));
        browser.selected = Some(0);
        assert_eq!(browser.press_install(), BrowserAction::Click);
        assert!(browser.install.is_none());
        assert!(browser.error.is_some());
    }

    #[test]
    fn wheel_scrolls_only_over_the_list() {
        let mut browser = browser();
        browser.show_page(page(10, 10));
        browser.set_cursor((50.0, 100.0), SIZE);
        browser.wheel(-2, SIZE);
        assert_eq!(browser.scroll, 36.0);
        browser.set_cursor((350.0, 100.0), SIZE);
        browser.wheel(-2, SIZE);
        assert_eq!(browser.scroll, 36.0);
    }

    #[test]
    fn drop_cancels_the_running_install() {
        let progress = Arc::new(Progress::new());
        let mut browser = browser();
        browser.install = Some(Install {
            id: "ID0".into(),
            progress: progress.clone(),
            shown: 0,
        });
        drop(browser);
        assert!(progress.cancel.load(Ordering::Relaxed));
    }
}
