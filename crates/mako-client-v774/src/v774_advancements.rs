//! Advancements on the 1.21.11 client: the state from Update Advancements and the
//! advancements screen. The toasts are in `v774_toasts`.
//!
//! The packet layout and the toast and frame names follow the Minecraft Wiki
//! (Advancement, Java Edition protocol). The window, tabs, frames, hover boxes and tiled
//! backgrounds are the jar's sprites; places and sizes were checked against real frames
//! (`1.21.11-shots-books`, `-ui3`, `-ui13`). Everything a server sends is capped in the
//! packet decoder; here the tab count is capped once more.

use std::collections::HashMap;

use mako_protocol::v774::screens::clientbound::{
    Advancement, FLAG_HIDDEN, FLAG_TOAST, FRAME_CHALLENGE, FRAME_GOAL, SelectAdvancementsTab,
    UpdateAdvancements,
};
use mako_protocol::v774::screens::serverbound::AdvancementTab;
use mako_protocol::v774::slot::Slot;
use mako_render::{Ui, Weight, rgb, rgba};
use winit::event::MouseButton;
use winit::keyboard::KeyCode;
use winit::window::CursorIcon;

use crate::keybinds::Bind;
use crate::v774_chat::{FlatSpan, draw_tooltip, flatten, wrap_spans};
use crate::v774_containers::{Background, ContainerTextures, Sprite, draw_item};
use crate::v774_hud::SlotIcon;
use crate::v774_options::{draw_button, draw_title, shadowed};
use crate::v774_server_screens::{Outcome, ScreenSend};
use crate::v774_toasts::Toasts;
use crate::widgets::Rect;

type Lang = HashMap<String, String>;

const WINDOW_W: f32 = 252.0;
const WINDOW_H: f32 = 140.0;
const NODE: f32 = 26.0;
const GRID_X: f32 = 28.0;
const GRID_Y: f32 = 27.0;
/// The tree area inside the window.
const AREA: (f32, f32, f32, f32) = (9.0, 18.0, 234.0, 113.0);
/// A frame sits this far right of its node's origin.
const FRAME_X: f32 = 3.0;
/// The darkening of the tree under a hover box, and its step per rendered frame.
const FADE_ALPHA: f32 = 0.3;
const FADE_IN: f32 = 0.02;
const FADE_OUT: f32 = 0.04;
const WHEEL_STEP: f32 = 16.0;
const DONE_W: f32 = 200.0;
const LINE_H: f32 = 9.0;
const TITLE_WRAP: f32 = 163.0;
const TITLE_MIN: f32 = 80.0;
const TITLE_PAD: f32 = 29.0;
const DESC_TRIES: [f32; 5] = [0.0, -10.0, 10.0, -25.0, 25.0];
const TEXT_SIZE: f32 = 8.0;
/// Tabs along the top, the bottom, the left and the right, filled in this order.
const TAB_CAPACITY: [usize; 4] = [8, 8, 5, 5];
const MAX_TABS: usize = 26;

enum Backdrop {
    Sheet(Background),
    /// Another texture of the jar, drawn from the icon atlas.
    Texture {
        key: String,
        slot: Option<u16>,
        asked: bool,
    },
    Missing,
}

fn backdrop(name: Option<&str>) -> Backdrop {
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return Backdrop::Missing;
    };
    let path = name.strip_prefix("minecraft:").unwrap_or(name);
    Backdrop::Sheet(match path {
        "gui/advancements/backgrounds/adventure" => Background::AdvancementsTileAdventure,
        "gui/advancements/backgrounds/nether" => Background::AdvancementsTileNether,
        "gui/advancements/backgrounds/end" => Background::AdvancementsTileEnd,
        "gui/advancements/backgrounds/husbandry" => Background::AdvancementsTileHusbandry,
        "gui/advancements/backgrounds/stone" => Background::AdvancementsTileStone,
        _ => {
            return Backdrop::Texture {
                key: format!("tile|{name}"),
                slot: None,
                asked: false,
            };
        }
    })
}

struct Display {
    title: Vec<FlatSpan>,
    description: Vec<FlatSpan>,
    item: Slot,
    icon: Option<SlotIcon>,
    frame: i32,
    toast: bool,
    hidden: bool,
    background: Backdrop,
    x: f32,
    y: f32,
}

struct Node {
    id: String,
    parent: Option<String>,
    display: Option<Display>,
    requirements: Vec<Vec<String>>,
    obtained: Vec<String>,
}

impl Node {
    fn done(&self) -> bool {
        !self.requirements.is_empty()
            && self
                .requirements
                .iter()
                .all(|group| group.iter().any(|c| self.obtained.contains(c)))
    }

    /// Groups done and groups in all, for the progress line.
    fn counts(&self) -> (usize, usize) {
        let done = self
            .requirements
            .iter()
            .filter(|group| group.iter().any(|c| self.obtained.contains(c)))
            .count();
        (done, self.requirements.len())
    }
}

struct Hover {
    node: usize,
    title: Vec<Vec<FlatSpan>>,
    desc: Vec<Vec<FlatSpan>>,
    progress: Option<String>,
    /// The box's width.
    width: f32,
}

#[derive(Default)]
pub struct Advancements {
    nodes: Vec<Node>,
    index: HashMap<String, usize>,
    selected: Option<String>,
    pub toasts: Toasts,
    open: bool,
    /// The screen came from the pause menu, where Escape and Done go back to.
    from_pause: bool,
    reopen_pause: bool,
    /// Each tab's scroll, by root node, while the screen stays open.
    scroll: HashMap<usize, (f32, f32)>,
    /// The left button is down, and where the drag was last.
    held: bool,
    drag: Option<(f32, f32)>,
    hover: Option<Hover>,
    tab_rects: Vec<(Rect, usize)>,
    /// The Done button of the last frame drawn.
    done_rect: Option<Rect>,
    /// The node under the mouse in the last frame drawn.
    hover_node: Option<usize>,
    /// The tree's darkening, 0 to `FADE_ALPHA`.
    fade: f32,
    /// Roots by node index, in the order the server listed them.
    tabs: Vec<usize>,
}

fn flat_line(tag: &mako_protocol::v774::nbt::Nbt, lang: &Lang) -> Vec<FlatSpan> {
    flatten(tag, lang)
}

fn tr<'a>(lang: &'a Lang, key: &str, fallback: &'a str) -> &'a str {
    lang.get(key).map_or(fallback, String::as_str)
}

impl Advancements {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Update Advancements.
    pub fn update(&mut self, packet: &UpdateAdvancements, lang: &Lang) {
        if packet.reset {
            self.nodes.clear();
            self.index.clear();
            self.tabs.clear();
            self.scroll.clear();
        }
        self.hover = None;
        for id in &packet.removed {
            if let Some(at) = self.index.remove(id) {
                self.nodes[at].id.clear();
                self.nodes[at].display = None;
                self.nodes[at].requirements.clear();
            }
        }
        for added in &packet.added {
            self.add(added, lang);
        }
        for progress in &packet.progress {
            let Some(&at) = self.index.get(&progress.id) else {
                continue;
            };
            let was = self.nodes[at].done();
            let node = &mut self.nodes[at];
            for c in &progress.criteria {
                let have = node.obtained.iter().position(|o| *o == c.criterion);
                match (c.obtained.is_some(), have) {
                    (true, None) => node.obtained.push(c.criterion.clone()),
                    (false, Some(i)) => {
                        node.obtained.swap_remove(i);
                    }
                    _ => {}
                }
            }
            if packet.show && !packet.reset && !was && node.done() {
                self.toast(at, lang);
            }
        }
        self.rebuild_tabs();
    }

    fn add(&mut self, a: &Advancement, lang: &Lang) {
        let display = a.display.as_ref().map(|d| Display {
            title: flat_line(&d.title, lang),
            description: flat_line(&d.description, lang),
            item: d.icon.clone(),
            icon: None,
            frame: d.frame,
            toast: d.flags & FLAG_TOAST != 0,
            hidden: d.flags & FLAG_HIDDEN != 0,
            background: backdrop(d.background.as_deref()),
            x: d.x,
            y: d.y,
        });
        let node = Node {
            id: a.id.clone(),
            parent: a.parent.clone(),
            display,
            requirements: a.requirements.clone(),
            obtained: Vec::new(),
        };
        match self.index.get(&a.id) {
            Some(&at) => self.nodes[at] = node,
            None => {
                // Removed nodes keep their slot (empty id); reuse nothing, keep it simple.
                self.index.insert(a.id.clone(), self.nodes.len());
                self.nodes.push(node);
            }
        }
    }

    fn rebuild_tabs(&mut self) {
        self.tabs = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| !n.id.is_empty() && n.parent.is_none() && n.display.is_some())
            .map(|(i, _)| i)
            .take(MAX_TABS)
            .collect();
        let valid = self
            .selected
            .as_ref()
            .is_some_and(|id| self.index.contains_key(id));
        if !valid {
            self.selected = self.tabs.first().map(|&i| self.nodes[i].id.clone());
        }
    }

    fn toast(&mut self, at: usize, lang: &Lang) {
        let Some(d) = &self.nodes[at].display else {
            return;
        };
        if !d.toast {
            return;
        }
        let heading = match d.frame {
            FRAME_CHALLENGE => tr(lang, "advancements.toast.challenge", "Challenge Complete!"),
            FRAME_GOAL => tr(lang, "advancements.toast.goal", "Goal Reached!"),
            _ => tr(lang, "advancements.toast.task", "Advancement Made!"),
        };
        self.toasts
            .advancement(heading.to_owned(), d.frame, d.title.clone(), d.item.clone());
    }

    /// The server joined does not enforce secure chat.
    pub fn unverified_chat(&mut self, lang: &Lang) {
        let title = tr(
            lang,
            "multiplayer.unsecureserver.toast.title",
            "Chat messages can't be verified",
        );
        let message = tr(
            lang,
            "multiplayer.unsecureserver.toast",
            "Messages sent on this server may be modified and might not reflect the original message",
        );
        self.toasts.notice(title.to_owned(), message.to_owned());
    }

    /// Select Advancements Tab from the server.
    pub fn select(&mut self, packet: &SelectAdvancementsTab) {
        match &packet.id {
            Some(id) if self.index.contains_key(id) => self.selected = Some(id.clone()),
            Some(_) => {}
            None => self.selected = self.tabs.first().map(|&i| self.nodes[i].id.clone()),
        }
    }

    /// The icons the screen and toasts need that are not resolved yet. `resolve` turns a stack
    /// into an atlas icon; the game calls this each frame from where it owns the renderer.
    pub fn resolve_icons(&mut self, resolve: &mut dyn FnMut(&Slot) -> SlotIcon) {
        self.toasts.resolve_icons(resolve);
        if self.open {
            for node in &mut self.nodes {
                if let Some(d) = &mut node.display
                    && d.icon.is_none()
                {
                    d.icon = Some(resolve(&d.item));
                }
            }
        }
    }

    /// The atlas cells of backgrounds that are not one of the five advancement tiles.
    pub fn resolve_backgrounds(&mut self, resolve: &mut dyn FnMut(&str) -> Option<u16>) {
        if !self.open {
            return;
        }
        for node in &mut self.nodes {
            if let Some(d) = &mut node.display
                && let Backdrop::Texture { key, slot, asked } = &mut d.background
                && !std::mem::replace(asked, true)
            {
                *slot = resolve(key);
            }
        }
    }

    pub fn needs_icons(&self) -> bool {
        self.open || !self.toasts.is_empty()
    }

    pub fn open(&mut self, from_pause: bool) -> Outcome {
        self.open = true;
        self.from_pause = from_pause;
        self.fade = 0.0;
        self.scroll.clear();
        self.held = false;
        self.drag = None;
        for node in &mut self.nodes {
            if let Some(Display {
                background: Backdrop::Texture { asked, .. },
                ..
            }) = &mut node.display
            {
                *asked = false;
            }
        }
        self.tell_tab()
    }

    pub fn close(&mut self) -> Outcome {
        if !self.open {
            return Outcome::default();
        }
        self.open = false;
        self.held = false;
        self.drag = None;
        Outcome {
            send: vec![ScreenSend::Tab(AdvancementTab::Close)],
            closed: true,
            suggest: None,
        }
    }

    /// Escape and Done: back to where the screen was opened from.
    fn back(&mut self) -> Outcome {
        let mut out = self.close();
        if self.from_pause {
            self.reopen_pause = true;
            out.closed = false;
        }
        out
    }

    pub fn take_reopen_pause(&mut self) -> bool {
        std::mem::take(&mut self.reopen_pause)
    }

    fn tell_tab(&self) -> Outcome {
        Outcome {
            send: self
                .selected
                .clone()
                .map(|id| ScreenSend::Tab(AdvancementTab::Open(id)))
                .into_iter()
                .collect(),
            ..Outcome::default()
        }
    }

    /// `bound` is the advancements key, which also leaves the screen.
    pub fn key(&mut self, code: KeyCode, bound: Bind) -> Outcome {
        match code {
            KeyCode::Escape => self.back(),
            _ if bound == Bind::Key(code) => self.close(),
            _ => Outcome::default(),
        }
    }

    fn tab_at(&self, cursor: (f32, f32)) -> Option<usize> {
        let inside = |r: &Rect| {
            cursor.0 > r.x && cursor.0 < r.x + r.w && cursor.1 > r.y && cursor.1 < r.y + r.h
        };
        self.tab_rects
            .iter()
            .find(|(r, _)| inside(r))
            .map(|&(_, node)| node)
    }

    pub fn press(&mut self, button: MouseButton, cursor: (f32, f32)) -> Outcome {
        if button != MouseButton::Left {
            return Outcome::default();
        }
        if self.done_rect.is_some_and(|r| r.contains(cursor)) {
            return self.back();
        }
        if let Some(node) = self.tab_at(cursor) {
            self.selected = Some(self.nodes[node].id.clone());
            return self.tell_tab();
        }
        self.held = true;
        self.drag = None;
        Outcome::default()
    }

    /// The mouse moved: with the button down the first move only starts the drag.
    pub fn drag(&mut self, cursor: (f32, f32)) {
        if !self.held {
            return;
        }
        if let Some(last) = self.drag.replace(cursor) {
            self.move_tree((cursor.0 - last.0, cursor.1 - last.1));
        }
    }

    pub fn release(&mut self) {
        self.held = false;
        self.drag = None;
    }

    pub fn wheel(&mut self, notches: i32) {
        self.move_tree((0.0, notches as f32 * WHEEL_STEP));
    }

    fn selected_root(&self) -> Option<usize> {
        self.selected
            .as_ref()
            .and_then(|id| self.index.get(id))
            .copied()
    }

    /// The smallest and largest node corners of a tab, in tree space.
    fn bounds(&self, root: usize) -> ((i32, i32), (i32, i32)) {
        let (mut min, mut max) = ((i32::MAX, i32::MAX), (i32::MIN, i32::MIN));
        for node in &self.nodes {
            let Some(d) = &node.display else { continue };
            if !self.in_tab(node, root) {
                continue;
            }
            let (x, y) = origin_of(d);
            min = (min.0.min(x), min.1.min(y));
            max = (
                max.0.max(x.saturating_add(GRID_X as i32)),
                max.1.max(y.saturating_add(GRID_Y as i32)),
            );
        }
        if min.0 > max.0 {
            ((0, 0), (0, 0))
        } else {
            (min, max)
        }
    }

    /// Where the tree's origin sits in the area: centred until the player moves it.
    fn scroll_of(&mut self, root: usize) -> (f32, f32) {
        if let Some(&at) = self.scroll.get(&root) {
            return at;
        }
        let (min, max) = self.bounds(root);
        let at = (
            (117 - min.0.saturating_add(max.0) / 2) as f32,
            (56 - min.1.saturating_add(max.1) / 2) as f32,
        );
        self.scroll.insert(root, at);
        at
    }

    /// An axis moves only when the tree is wider or taller than the area.
    fn move_tree(&mut self, by: (f32, f32)) {
        let Some(root) = self.selected_root() else {
            return;
        };
        let mut at = self.scroll_of(root);
        let (min, max) = self.bounds(root);
        let (w, h) = (max.0.saturating_sub(min.0), max.1.saturating_sub(min.1));
        if w as f32 > AREA.2 {
            at.0 = (at.0 + by.0).clamp(-(w as f32 - AREA.2), 0.0);
        }
        if h as f32 > AREA.3 {
            at.1 = (at.1 + by.1).clamp(-(h as f32 - AREA.3), 0.0);
        }
        self.scroll.insert(root, at);
    }

    /// The pointer's shape: a hand over another tab, arrows while dragging a tree that moves.
    pub fn cursor_icon(&mut self, cursor: (f32, f32)) -> CursorIcon {
        if !self.open {
            return CursorIcon::Default;
        }
        if self.drag.is_some()
            && let Some(root) = self.selected_root()
        {
            let (min, max) = self.bounds(root);
            let wide = max.0.saturating_sub(min.0) as f32 > AREA.2;
            let tall = max.1.saturating_sub(min.1) as f32 > AREA.3;
            return match (wide, tall) {
                (true, true) => CursorIcon::Move,
                (true, false) => CursorIcon::EwResize,
                (false, true) => CursorIcon::NsResize,
                (false, false) => CursorIcon::Default,
            };
        }
        match self.tab_at(cursor) {
            Some(node) if self.selected.as_deref() != Some(self.nodes[node].id.as_str()) => {
                CursorIcon::Pointer
            }
            _ => CursorIcon::Default,
        }
    }

    // ---- drawing ----

    /// The text colour the frame gives a description.
    fn frame_color(frame: i32) -> u32 {
        match frame {
            FRAME_CHALLENGE => 0xaa00aa,
            _ => 0x55ff55,
        }
    }

    /// The blurred world behind the screen.
    pub fn wants_blur(&self) -> bool {
        self.open
    }

    /// The window's top left corner.
    fn window(size: (f32, f32)) -> (f32, f32) {
        (
            ((size.0 - WINDOW_W) / 2.0).floor(),
            ((size.1 - WINDOW_H) / 2.0).floor(),
        )
    }

    fn done_button(size: (f32, f32)) -> Rect {
        Rect::new(
            (size.0 / 2.0).floor() - DONE_W / 2.0,
            size.1 - 26.0,
            DONE_W,
            20.0,
        )
    }

    fn frame_sprite(frame: i32, obtained: bool) -> Sprite {
        match (frame, obtained) {
            (FRAME_CHALLENGE, true) => Sprite::AdvChallengeFrameObtained,
            (FRAME_CHALLENGE, false) => Sprite::AdvChallengeFrameUnobtained,
            (FRAME_GOAL, true) => Sprite::AdvGoalFrameObtained,
            (FRAME_GOAL, false) => Sprite::AdvGoalFrameUnobtained,
            (_, true) => Sprite::AdvTaskFrameObtained,
            (_, false) => Sprite::AdvTaskFrameUnobtained,
        }
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        cursor: (f32, f32),
        lang: &Lang,
        textures: &ContainerTextures,
    ) {
        if !self.open {
            return;
        }
        let size = ui.size();
        crate::v774_pause::Pause::draw_shade(ui);
        draw_title(ui, tr(lang, "gui.advancements", "Advancements"));
        let (left, top) = Self::window(size);
        let area = Rect::new(left + AREA.0, top + AREA.1, AREA.2, AREA.3);
        let root = self.selected_root();
        let scroll = root.map(|r| self.scroll_of(r));
        // The tree is clipped to the area; the window frame is drawn after it.
        self.hover_node = None;
        if let (Some(root), Some(scroll)) = (root, scroll) {
            let base = (area.x + scroll.0.floor(), area.y + scroll.1.floor());
            self.draw_tiles(ui, textures, area, root, scroll);
            self.draw_tree(ui, textures, area, base, root, cursor);
            self.step_fade();
            if self.fade > 0.0 {
                ui.rect(
                    area.x,
                    area.y,
                    area.w,
                    area.h,
                    rgba(0x000000, self.fade),
                    0.0,
                );
            }
        } else {
            ui.rect(area.x, area.y, area.w, area.h, rgb(0), 0.0);
            let cx = area.x + area.w / 2.0;
            for (line, y) in [
                (
                    tr(
                        lang,
                        "advancements.empty",
                        "There doesn't seem to be anything here...",
                    ),
                    52.0,
                ),
                (tr(lang, "advancements.sad_label", ":("), 104.0),
            ] {
                let width = ui.text_width(line, TEXT_SIZE, Weight::Regular);
                shadowed(ui, (cx - width / 2.0).floor(), area.y + y, line, 0xffffff);
            }
        }
        match textures.sheet(Background::AdvancementsWindow) {
            Some([u, v, _, _]) => ui.sprite(
                left,
                top,
                WINDOW_W,
                WINDOW_H,
                [u, v, WINDOW_W, WINDOW_H],
                rgb(0xffffff),
            ),
            None => ui.stroke(left, top, WINDOW_W, WINDOW_H, rgb(0x707070), 0.0, 1.0),
        }
        let title = root
            .and_then(|r| self.nodes[r].display.as_ref())
            .map(|d| &d.title);
        if let Some(title) = title {
            draw_spans_plain(ui, (left + 8.0, top + 6.0), title, 0x404040);
        } else {
            ui.text(
                left + 8.0,
                top + 6.0,
                tr(lang, "gui.advancements", "Advancements"),
                TEXT_SIZE,
                Weight::Regular,
                rgb(0x404040),
            );
        }
        self.draw_tabs(ui, textures, (left, top));
        let done = Self::done_button(size);
        self.done_rect = Some(done);
        draw_button(
            ui,
            done,
            tr(lang, "gui.done", "Done"),
            true,
            done.contains(cursor),
            0xffffff,
        );
        if let (Some(i), Some(scroll)) = (self.hover_node, scroll) {
            if self.hover.as_ref().map(|h| h.node) != Some(i) {
                self.hover = Some(self.tooltip(ui, i, lang));
            }
            let base = (area.x + scroll.0.floor(), area.y + scroll.1.floor());
            self.draw_hover(ui, textures, i, area, (left, scroll.0.floor()), base);
        } else {
            self.hover = None;
            // A tab under the mouse shows its title in a tooltip (measured on `81_adv_tabs_click-tabhover`).
            let title = self
                .tab_at(cursor)
                .and_then(|node| self.nodes[node].display.as_ref())
                .map(|d| &d.title);
            if let Some(title) = title {
                draw_tooltip(ui, std::slice::from_ref(title), cursor);
            }
        }
    }

    /// One frame's step of the darkening: the real client counts frames, not time.
    fn step_fade(&mut self) {
        self.fade = if self.hover_node.is_some() {
            (self.fade + FADE_IN).min(FADE_ALPHA)
        } else {
            (self.fade - FADE_OUT).max(0.0)
        };
    }

    fn draw_tiles(
        &self,
        ui: &mut Ui,
        textures: &ContainerTextures,
        area: Rect,
        root: usize,
        scroll: (f32, f32),
    ) {
        let Some(d) = &self.nodes[root].display else {
            return;
        };
        let sheet = match d.background {
            Backdrop::Sheet(sheet) => textures.sheet(sheet),
            _ => None,
        };
        let cell = match d.background {
            Backdrop::Texture { slot, .. } => slot,
            _ => None,
        };
        let px = scroll.0.floor().rem_euclid(16.0);
        let py = scroll.1.floor().rem_euclid(16.0);
        ui.set_clip(Some((area.x, area.y, area.w, area.h)));
        let mut y = area.y + py - 16.0;
        while y < area.y + area.h {
            let mut x = area.x + px - 16.0;
            while x < area.x + area.w {
                if let Some([u, v, _, _]) = sheet {
                    ui.sprite(x, y, 16.0, 16.0, [u, v, 16.0, 16.0], rgb(0xffffff));
                } else if let Some(slot) = cell {
                    ui.icon(x, y, 16.0, 16.0, slot, rgb(0xffffff));
                } else {
                    // The missing texture: black and magenta quarters.
                    ui.rect(x, y, 16.0, 16.0, rgb(0x000000), 0.0);
                    ui.rect(x + 8.0, y, 8.0, 8.0, rgb(0xf800f8), 0.0);
                    ui.rect(x, y + 8.0, 8.0, 8.0, rgb(0xf800f8), 0.0);
                }
                x += 16.0;
            }
            y += 16.0;
        }
        ui.set_clip(None);
    }

    /// The nearest ancestor that has something to show.
    fn shown_parent<'a>(&'a self, node: &'a Node) -> Option<&'a Display> {
        let mut at = node;
        for _ in 0..64 {
            at = &self.nodes[*self.index.get(at.parent.as_ref()?)?];
            if at.display.is_some() {
                return at.display.as_ref();
            }
        }
        None
    }

    fn draw_tree(
        &mut self,
        ui: &mut Ui,
        textures: &ContainerTextures,
        area: Rect,
        base: (f32, f32),
        root: usize,
        cursor: (f32, f32),
    ) {
        let at = |d: &Display| {
            let (x, y) = origin_of(d);
            (base.0 + x as f32, base.1 + y as f32)
        };
        ui.set_clip(Some((area.x, area.y, area.w, area.h)));
        // Every black part first, then every white one, then the frames on top.
        for black in [true, false] {
            for node in &self.nodes {
                let Some(d) = &node.display else { continue };
                if !self.in_tab(node, root) {
                    continue;
                }
                if let Some(parent) = self.shown_parent(node) {
                    draw_link(ui, at(parent), at(d), black);
                }
            }
        }
        for (i, node) in self.nodes.iter().enumerate() {
            let Some(d) = &node.display else { continue };
            if !self.in_tab(node, root) || (d.hidden && !node.done()) {
                continue;
            }
            let (x, y) = at(d);
            if let Some(src) = textures.sprite(Self::frame_sprite(d.frame, node.done())) {
                ui.sprite(x + FRAME_X, y, NODE, NODE, src, rgb(0xffffff));
            }
            if let Some(icon) = d.icon {
                draw_item(ui, x + 8.0, y + 5.0, icon);
            }
            // The pointer target is 26 square from the node's origin, edges included.
            let over =
                cursor.0 >= x && cursor.0 <= x + NODE && cursor.1 >= y && cursor.1 <= y + NODE;
            let inside = cursor.0 > area.x
                && cursor.0 < area.x + area.w
                && cursor.1 > area.y
                && cursor.1 < area.y + area.h;
            if self.hover_node.is_none() && over && inside {
                self.hover_node = Some(i);
            }
        }
        ui.set_clip(None);
    }

    fn draw_tabs(&mut self, ui: &mut Ui, textures: &ContainerTextures, (left, top): (f32, f32)) {
        self.tab_rects.clear();
        if self.tabs.len() < 2 {
            return;
        }
        for (k, &node) in self.tabs.iter().enumerate() {
            let on = self.selected.as_deref() == Some(self.nodes[node].id.as_str());
            let Some((side, i)) = tab_place(k) else {
                break;
            };
            let along = i as f32;
            let (rect, icon) = match side {
                0 => (
                    Rect::new(left + along * 32.0, top - 28.0, 28.0, 32.0),
                    (6.0, 9.0),
                ),
                1 => (
                    Rect::new(left + along * 32.0, top + 136.0, 28.0, 32.0),
                    (6.0, 6.0),
                ),
                2 => (
                    Rect::new(left - 28.0, top + along * 28.0, 32.0, 28.0),
                    (10.0, 5.0),
                ),
                _ => (
                    Rect::new(left + 248.0, top + along * 28.0, 32.0, 28.0),
                    (6.0, 5.0),
                ),
            };
            let part = if i == 0 {
                0
            } else if i + 1 == TAB_CAPACITY[side] {
                2
            } else {
                1
            };
            if let Some(src) = textures.sprite(TAB_SPRITES[side][part][usize::from(on)]) {
                ui.sprite(rect.x, rect.y, rect.w, rect.h, src, rgb(0xffffff));
            }
            if let Some(Some(item)) = self.nodes[node].display.as_ref().map(|d| d.icon) {
                draw_item(ui, rect.x + icon.0, rect.y + icon.1, item);
            }
            self.tab_rects.push((rect, node));
        }
    }

    /// The hover box of a node: a title bar on the node's row, the description under or over it.
    fn draw_hover(
        &self,
        ui: &mut Ui,
        textures: &ContainerTextures,
        node: usize,
        area: Rect,
        (window_left, scroll_x): (f32, f32),
        base: (f32, f32),
    ) {
        let Some(hover) = self.hover.as_ref() else {
            return;
        };
        let n = &self.nodes[node];
        let Some(d) = &n.display else { return };
        let (tree_x, tree_y) = origin_of(d);
        let (nx, ny) = (base.0 + tree_x as f32, base.1 + tree_y as f32);
        let width = hover.width;
        let lines = hover.title.len().max(1) as f32;
        let bar = LINE_H * lines + 17.0;
        let top = ny + ((26.0 - bar) / 2.0).trunc();
        let flip = window_left + scroll_x + tree_x as f32 + width + 26.0 >= ui.size().0;
        let x = if flip { nx - width + 32.0 } else { nx };
        let panel = bar + LINE_H * hover.desc.len() as f32 + 6.0;
        let up = top - area.y + panel >= AREA.3;
        if !hover.desc.is_empty()
            && let Some(src) = textures.sprite(Sprite::AdvTitleBox)
        {
            let y = if up { top + bar - panel } else { top };
            nine_slice(ui, src, (x, y, width, panel));
        }
        let (done, all) = n.counts();
        let fraction = if all == 0 {
            0.0
        } else {
            done as f32 / all as f32
        };
        let mut split = (fraction * width).floor();
        if n.done() {
            split = width;
        } else if split < 2.0 {
            split = 0.0;
        } else if split > width - 2.0 {
            split = width;
        }
        draw_bar(
            ui,
            textures.sprite(Sprite::AdvBoxObtained),
            textures.sprite(Sprite::AdvBoxUnobtained),
            (x, top, width, bar),
            split,
        );
        if let Some(src) = textures.sprite(Self::frame_sprite(d.frame, n.done())) {
            ui.sprite(nx + FRAME_X, ny, NODE, NODE, src, rgb(0xffffff));
        }
        let text_x = if flip { x + 5.0 } else { nx + 32.0 };
        for (row, line) in hover.title.iter().enumerate() {
            let mut tx = text_x;
            for span in line {
                tx += shadow_span(ui, tx, top + 9.0 + row as f32 * LINE_H, span, span.color);
            }
        }
        if let Some(text) = &hover.progress {
            let w = ui.text_width(text, TEXT_SIZE, Weight::Regular);
            let tx = if flip { nx - w } else { x + width - 5.0 - w };
            shadowed(ui, tx, top + 9.0, text, 0xffffff);
        }
        let first = if up {
            top - LINE_H * hover.desc.len() as f32 + 1.0
        } else {
            top + bar
        };
        for (row, line) in hover.desc.iter().enumerate() {
            let mut tx = x + 5.0;
            for span in line {
                let color = if span.color == 0xffffff {
                    Self::frame_color(d.frame)
                } else {
                    span.color
                };
                tx += shadow_span(ui, tx, first + row as f32 * LINE_H, span, color);
            }
        }
        if let Some(icon) = d.icon {
            draw_item(ui, nx + 8.0, ny + 5.0, icon);
        }
    }

    fn in_tab(&self, node: &Node, root: usize) -> bool {
        let mut at = node;
        for _ in 0..64 {
            match at.parent.as_ref().and_then(|p| self.index.get(p)) {
                Some(&p) => at = &self.nodes[p],
                None => return self.index.get(&at.id) == Some(&root),
            }
        }
        false
    }

    fn tooltip(&self, ui: &mut Ui, i: usize, lang: &Lang) -> Hover {
        let node = &self.nodes[i];
        let empty = |spans: &[FlatSpan]| spans.iter().all(|s| s.text.is_empty());
        let title = match &node.display {
            Some(d) => wrap_spans(ui, &d.title, TITLE_WRAP),
            None => Vec::new(),
        };
        let (done, all) = node.counts();
        let text = |ui: &mut Ui, done: usize| {
            let pattern = tr(lang, "advancements.progress", "%s/%s");
            let text =
                pattern
                    .replacen("%s", &done.to_string(), 1)
                    .replacen("%s", &all.to_string(), 1);
            let width = ui.text_width(&text, TEXT_SIZE, Weight::Regular);
            (text, width)
        };
        let progress = (all > 1).then(|| text(ui, done).0);
        // The box leaves room for the widest the progress can read.
        let room = if all > 1 { text(ui, all).1 + 8.0 } else { 0.0 };
        // The space a line broke at does not widen the box.
        let widest = |ui: &mut Ui, lines: &[Vec<FlatSpan>]| {
            lines
                .iter()
                .map(|line| {
                    let trailing = line.last().map_or(0.0, |last| {
                        let kept = last.text.trim_end().len();
                        ui.text_width(&last.text[kept..], TEXT_SIZE, Weight::Regular)
                    });
                    spans_width(ui, line) - trailing
                })
                .fold(0.0f32, f32::max)
        };
        let wanted = TITLE_PAD + widest(ui, &title).max(TITLE_MIN) + room;
        // The description wraps to whichever width near the title's comes closest to it.
        let mut desc = Vec::new();
        let mut desc_w = 0.0;
        if let Some(d) = node.display.as_ref().filter(|d| !empty(&d.description)) {
            let mut best = f32::MAX;
            for offset in DESC_TRIES {
                let lines = wrap_spans(ui, &d.description, wanted + offset);
                let width = widest(ui, &lines);
                let off = (width - wanted).abs();
                if off < best {
                    (desc, desc_w, best) = (lines, width, off);
                }
                if off <= 10.0 {
                    break;
                }
            }
        }
        Hover {
            node: i,
            title,
            desc,
            progress,
            width: (wanted.max(desc_w) + 8.0).ceil(),
        }
    }
}

fn origin_of(d: &Display) -> (i32, i32) {
    ((d.x * GRID_X).floor() as i32, (d.y * GRID_Y).floor() as i32)
}

/// The side (top, bottom, left, right) and place on it of the `k`th tab.
fn tab_place(k: usize) -> Option<(usize, usize)> {
    let mut left = k;
    for (side, &room) in TAB_CAPACITY.iter().enumerate() {
        if left < room {
            return Some((side, left));
        }
        left -= room;
    }
    None
}

macro_rules! tab_side {
    ($($part:ident $on:ident),*) => {
        [$([Sprite::$part, Sprite::$on]),*]
    };
}

const TAB_SPRITES: [[[Sprite; 2]; 3]; 4] = [
    tab_side!(
        AdvTabAboveLeft AdvTabAboveLeftSelected,
        AdvTabAboveMiddle AdvTabAboveMiddleSelected,
        AdvTabAboveRight AdvTabAboveRightSelected
    ),
    tab_side!(
        AdvTabBelowLeft AdvTabBelowLeftSelected,
        AdvTabBelowMiddle AdvTabBelowMiddleSelected,
        AdvTabBelowRight AdvTabBelowRightSelected
    ),
    tab_side!(
        AdvTabLeftTop AdvTabLeftTopSelected,
        AdvTabLeftMiddle AdvTabLeftMiddleSelected,
        AdvTabLeftBottom AdvTabLeftBottomSelected
    ),
    tab_side!(
        AdvTabRightTop AdvTabRightTopSelected,
        AdvTabRightMiddle AdvTabRightMiddleSelected,
        AdvTabRightBottom AdvTabRightBottomSelected
    ),
];

/// The line from a parent's origin to a child's: three pixels of black with one of white on it.
fn draw_link(ui: &mut Ui, parent: (f32, f32), child: (f32, f32), black: bool) {
    let (px, py) = parent;
    let (cx, cy) = child;
    let color = rgb(if black { 0x000000 } else { 0xffffff });
    let mut fill = |x0: f32, x1: f32, y0: f32, y1: f32| {
        let (x0, x1) = (x0.min(x1), x0.max(x1));
        let (y0, y1) = (y0.min(y1), y0.max(y1));
        ui.rect(x0, y0, x1 - x0 + 1.0, y1 - y0 + 1.0, color, 0.0);
    };
    let mid = px + 30.0;
    if black {
        fill(px + 13.0, mid, py + 12.0, py + 14.0);
        fill(mid + 1.0, mid + 1.0, py + 13.0, py + 13.0);
        fill(mid - 1.0, cx + 13.0, cy + 12.0, cy + 14.0);
    } else {
        fill(px + 13.0, mid, py + 13.0, py + 13.0);
        fill(mid, cx + 13.0, cy + 13.0, cy + 13.0);
    }
    let (from, to) = (py + 13.0, cy + 13.0);
    let (from, to) = (from.min(to) + 1.0, from.max(to) - 1.0);
    if from <= to {
        if black {
            fill(mid - 1.0, mid - 1.0, from, to);
            fill(mid + 1.0, mid + 1.0, from, to);
        } else {
            fill(mid, mid, from, to);
        }
    }
}

/// The title bar: the part up to `split` in the obtained colour, the rest in the other. The part
/// after it is the right end of a 200 pixel bar.
fn draw_bar(
    ui: &mut Ui,
    obtained: Option<[f32; 4]>,
    unobtained: Option<[f32; 4]>,
    (x, y, w, h): (f32, f32, f32, f32),
    split: f32,
) {
    if split >= w || split <= 0.0 {
        let src = if split >= w { obtained } else { unobtained };
        if let Some(src) = src {
            nine_slice(ui, src, (x, y, w, h));
        }
        return;
    }
    let image = w.max(200.0);
    if let Some(src) = obtained {
        ui.set_clip(Some((x, y, split, h)));
        nine_slice(ui, src, (x, y, image, h));
    }
    if let Some(src) = unobtained {
        ui.set_clip(Some((x + split, y, w - split, h)));
        nine_slice(ui, src, (x + w - image, y, image, h));
    }
    ui.set_clip(None);
}

/// A 200 by 26 sprite with a 10 pixel border stretched to `w` by `h`.
fn nine_slice(ui: &mut Ui, src: [f32; 4], (x, y, w, h): (f32, f32, f32, f32)) {
    const B: f32 = 10.0;
    let [u, v, sw, sh] = src;
    let white = rgb(0xffffff);
    let (mw, mh) = (w - 2.0 * B, h - 2.0 * B);
    let (smw, smh) = (sw - 2.0 * B, sh - 2.0 * B);
    for (dx, dw, su, ssw) in [(0.0, B, 0.0, B), (B, mw, B, smw), (B + mw, B, sw - B, B)] {
        for (dy, dh, sv, ssh) in [(0.0, B, 0.0, B), (B, mh, B, smh), (B + mh, B, sh - B, B)] {
            if dw > 0.0 && dh > 0.0 {
                ui.sprite(x + dx, y + dy, dw, dh, [u + su, v + sv, ssw, ssh], white);
            }
        }
    }
}

fn spans_width(ui: &mut Ui, spans: &[FlatSpan]) -> f32 {
    spans
        .iter()
        .map(|s| ui.text_width(&s.text, TEXT_SIZE, Weight::Regular))
        .sum()
}

/// One span with the menu text shadow; the advance.
fn shadow_span(ui: &mut Ui, x: f32, y: f32, span: &FlatSpan, color: u32) -> f32 {
    shadowed(ui, x, y, &span.text, color);
    ui.text_width(&span.text, TEXT_SIZE, Weight::Regular)
}

/// Spans without a shadow in one colour.
fn draw_spans_plain(ui: &mut Ui, (x, y): (f32, f32), spans: &[FlatSpan], color: u32) {
    let mut pen = x;
    for span in spans {
        ui.text(pen, y, &span.text, TEXT_SIZE, Weight::Regular, rgb(color));
        pen += ui.text_width(&span.text, TEXT_SIZE, Weight::Regular);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_protocol::Packet;
    use mako_protocol::v774::nbt::Nbt;
    use mako_protocol::v774::screens::clientbound::{
        AdvancementDisplay, AdvancementProgress, CriterionProgress, FLAG_BACKGROUND,
    };

    fn adv(id: &str, parent: Option<&str>, reqs: &[&[&str]], toast: bool) -> Advancement {
        Advancement {
            id: id.into(),
            parent: parent.map(String::from),
            display: Some(AdvancementDisplay {
                title: Nbt::String(id.into()),
                description: Nbt::String("d".into()),
                icon: Slot::empty(),
                frame: 0,
                flags: if toast { FLAG_TOAST } else { 0 } | FLAG_BACKGROUND,
                background: Some("x".into()),
                x: 0.0,
                y: 0.0,
            }),
            requirements: reqs
                .iter()
                .map(|g| g.iter().map(|s| s.to_string()).collect())
                .collect(),
            sends_telemetry: false,
        }
    }

    fn pkt(
        added: Vec<Advancement>,
        progress: Vec<AdvancementProgress>,
        show: bool,
    ) -> UpdateAdvancements {
        UpdateAdvancements {
            reset: false,
            added,
            removed: vec![],
            progress,
            show,
        }
    }

    fn done(id: &str, c: &str) -> AdvancementProgress {
        AdvancementProgress {
            id: id.into(),
            criteria: vec![CriterionProgress {
                criterion: c.into(),
                obtained: Some(1),
            }],
        }
    }

    #[test]
    fn completing_an_advancement_toasts_once() {
        let mut a = Advancements::default();
        let lang = Lang::new();
        a.update(
            &pkt(vec![adv("r", None, &[&["c"]], true)], vec![], false),
            &lang,
        );
        assert!(a.toasts.is_empty());
        a.update(&pkt(vec![], vec![done("r", "c")], true), &lang);
        assert!(!a.toasts.is_empty());
        a.toasts.clear();
        a.update(&pkt(vec![], vec![done("r", "c")], true), &lang);
        assert!(a.toasts.is_empty(), "the second packet changes nothing");
    }

    #[test]
    fn the_first_load_shows_no_toast() {
        let mut a = Advancements::default();
        let p = pkt(
            vec![adv("r", None, &[&["c"]], true)],
            vec![done("r", "c")],
            false,
        );
        a.update(&p, &Lang::new());
        assert!(a.toasts.is_empty());
    }

    #[test]
    fn an_or_group_needs_one_criterion_and_and_groups_need_all() {
        let mut a = Advancements::default();
        a.update(
            &pkt(
                vec![adv("r", None, &[&["x", "y"], &["z"]], true)],
                vec![done("r", "x")],
                true,
            ),
            &Lang::new(),
        );
        assert!(a.toasts.is_empty());
        a.update(&pkt(vec![], vec![done("r", "z")], true), &Lang::new());
        assert!(!a.toasts.is_empty());
    }

    #[test]
    fn tabs_are_the_roots_and_the_screen_tells_the_server() {
        let mut a = Advancements::default();
        a.update(
            &pkt(
                vec![
                    adv("a:root", None, &[], false),
                    adv("a:child", Some("a:root"), &[&["c"]], false),
                    adv("b:root", None, &[], false),
                ],
                vec![],
                false,
            ),
            &Lang::new(),
        );
        assert_eq!(a.tabs.len(), 2);
        let out = a.open(false);
        assert_eq!(
            out.send,
            vec![ScreenSend::Tab(AdvancementTab::Open("a:root".into()))]
        );
        a.select(&SelectAdvancementsTab {
            id: Some("b:root".into()),
        });
        assert_eq!(a.selected.as_deref(), Some("b:root"));
        let out = a.key(KeyCode::Escape, Bind::Key(KeyCode::KeyL));
        assert!(out.closed);
        assert_eq!(out.send, vec![ScreenSend::Tab(AdvancementTab::Close)]);
    }

    #[test]
    fn escape_goes_back_to_the_pause_menu_and_the_key_does_not() {
        let mut a = Advancements::default();
        a.open(true);
        assert!(!a.key(KeyCode::Escape, Bind::Key(KeyCode::KeyL)).closed);
        assert!(a.take_reopen_pause());
        a.open(true);
        let bound = Bind::Key(KeyCode::KeyJ);
        assert!(!a.key(KeyCode::KeyL, bound).closed);
        assert!(a.key(KeyCode::KeyJ, bound).closed);
        assert!(!a.take_reopen_pause());
    }

    #[test]
    fn tabs_fill_the_top_bottom_left_and_right() {
        assert_eq!(tab_place(0), Some((0, 0)));
        assert_eq!(tab_place(8), Some((1, 0)));
        assert_eq!(tab_place(16), Some((2, 0)));
        assert_eq!(tab_place(25), Some((3, 4)));
        assert_eq!(tab_place(MAX_TABS), None);
    }

    #[test]
    fn a_wide_tree_scrolls_to_its_edges_and_no_further() {
        let mut a = Advancements::default();
        let mut far = adv("b", Some("r"), &[&["c"]], false);
        far.display.as_mut().expect("display").x = 11.0;
        a.update(
            &pkt(vec![adv("r", None, &[&["c"]], false), far], vec![], false),
            &Lang::new(),
        );
        a.open(false);
        assert_eq!(a.scroll_of(0), (-51.0, 43.0));
        a.press(MouseButton::Left, (200.0, 100.0));
        a.drag((200.0, 100.0));
        a.drag((900.0, 300.0));
        assert_eq!(a.scroll_of(0), (0.0, 43.0));
        a.drag((0.0, 0.0));
        assert_eq!(a.scroll_of(0), (-102.0, 43.0));
        a.release();
        a.wheel(3);
        assert_eq!(a.scroll_of(0), (-102.0, 43.0));
    }

    #[test]
    fn nodes_far_outside_any_tree_open_draw_and_scroll() {
        let mut a = Advancements::default();
        let mut added = vec![adv("r", None, &[&["c"]], false)];
        for (i, at) in [1e30, -1e30, f32::NAN].into_iter().enumerate() {
            let mut node = adv(&format!("n{i}"), Some("r"), &[&["c"]], false);
            let display = node.display.as_mut().expect("display");
            (display.x, display.y) = (at, at);
            added.push(node);
        }
        a.update(&pkt(added, vec![], false), &Lang::new());
        a.open(false);
        let mut ui = Ui::new();
        let textures = ContainerTextures::empty();
        for cursor in [(214.0, 124.0), (0.0, 0.0)] {
            ui.begin(854, 480, 2.0);
            a.draw(&mut ui, cursor, &Lang::new(), &textures);
        }
        a.press(MouseButton::Left, (200.0, 100.0));
        a.drag((200.0, 100.0));
        a.drag((900.0, 900.0));
        a.cursor_icon((900.0, 900.0));
        a.drag((-900.0, -900.0));
        a.release();
        a.wheel(3);
        a.wheel(-3);
        ui.begin(854, 480, 2.0);
        a.draw(&mut ui, (214.0, 124.0), &Lang::new(), &textures);
        let (x, y) = a.scroll_of(0);
        assert!(x.is_finite() && y.is_finite());
    }

    #[test]
    fn drawing_the_screen_works_and_the_tree_darkens_by_frames() {
        let mut a = Advancements::default();
        a.update(
            &pkt(
                vec![
                    adv("r", None, &[&["c"]], true),
                    adv("k", Some("r"), &[&["c"], &["d"]], true),
                ],
                vec![done("r", "c")],
                true,
            ),
            &Lang::new(),
        );
        a.open(false);
        let mut ui = Ui::new();
        for _ in 0..20 {
            ui.begin(854, 480, 2.0);
            a.draw(
                &mut ui,
                (214.0, 124.0),
                &Lang::new(),
                &ContainerTextures::empty(),
            );
        }
        assert!(a.hover_node.is_some());
        assert_eq!(a.fade, FADE_ALPHA);
        for _ in 0..8 {
            a.draw(
                &mut ui,
                (0.0, 0.0),
                &Lang::new(),
                &ContainerTextures::empty(),
            );
        }
        assert_eq!(a.fade, 0.0);
    }

    /// The real client's Seen Advancements for the tab clicks of `81_adv_tabs_click`: open the first tab
    /// when the screen opens, open the second when it is clicked, close.
    #[test]
    fn tab_packets_match_the_real_clients_bytes() {
        let hex = |p: AdvancementTab| -> String {
            p.encode().unwrap()[1..]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        assert_eq!(
            hex(AdvancementTab::Open("minecraft:story/root".into())),
            "00146d696e6563726166743a73746f72792f726f6f74"
        );
        assert_eq!(
            hex(AdvancementTab::Open("minecraft:nether/root".into())),
            "00156d696e6563726166743a6e65746865722f726f6f74"
        );
        assert_eq!(hex(AdvancementTab::Close), "01");
    }

    #[test]
    fn a_reset_drops_everything() {
        let mut a = Advancements::default();
        a.update(
            &pkt(vec![adv("r", None, &[], false)], vec![], false),
            &Lang::new(),
        );
        let mut p = pkt(vec![], vec![], false);
        p.reset = true;
        a.update(&p, &Lang::new());
        assert!(a.tabs.is_empty());
        assert!(a.selected.is_none());
    }
}
