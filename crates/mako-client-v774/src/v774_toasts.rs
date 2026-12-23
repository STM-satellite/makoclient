//! The 1.21.11 toasts in the top right corner: "Advancement Made!", "Chat messages can't be
//! verified" and the new recipe toast. (The music toast is not one of them: `v774_music`.)
//!
//! Five slots of 32 pixels; a toast waits until one is free, slides in over 600 ms on `p^2`,
//! stays for its display time and leaves on `q^2`. The curves and the advancement layout were
//! measured on real frames (scenarios `31_screen_toast_*`, `40_adv_toasts`).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use mako_protocol::v774::recipe_book::clientbound::RecipeBookAdd;
use mako_protocol::v774::screens::clientbound::FRAME_CHALLENGE;
use mako_protocol::v774::slot::Slot;
use mako_render::{Ui, Weight, rgb};

use crate::v774_chat::{FlatSpan, wrap_spans};
use crate::v774_containers::{ContainerTextures, Sprite, draw_item};
use crate::v774_hud::SlotIcon;
use crate::v774_server_hud::draw_spans;

const WIDTH: f32 = 160.0;
const HEIGHT: f32 = 32.0;
const SLOTS: usize = 5;
const SLIDE: Duration = Duration::from_millis(600);
const SHOWN_MS: f32 = 5000.0;
const MAX_WAITING: usize = 64;
const MAX_RECIPES: usize = 256;
/// The "Chat messages can't be verified" toast (real 1.21.11 frames, oracle run 50614914693):
/// 230 GUI pixels of `toast/system`, a nine-sliced 160x64 sprite (its mcmeta borders), the title
/// and the message wrapped at 200 pixels, 12 pixels a line (56 high: two slots), shown 10 s.
const NOTICE_W: f32 = 230.0;
const NOTICE_WRAP: f32 = 200.0;
const NOTICE_SHOWN_MS: f32 = 10_000.0;
/// A download toast is as wide as its longer line plus 30 (real frames, run 50994930648: 190 and
/// 217), and never narrower than the sprite (160 under the short Chinese title, run 51052406522).
const DOWNLOAD_PAD: f32 = 30.0;
const NOTICE_SOURCE: (f32, f32) = (160.0, 64.0);
/// Left, top, right, bottom.
const NOTICE_BORDER: [f32; 4] = [17.0, 30.0, 4.0, 4.0];
const TITLE_WRAP: f32 = 125.0;
const TEXT_SIZE: f32 = 8.0;
const RECIPE_TITLE: u32 = 0x500050;
const STATION_SCALE: f32 = 0.6;

struct Icon {
    item: Slot,
    icon: Option<SlotIcon>,
}

enum Kind {
    Advancement {
        heading: String,
        frame: i32,
        title: Vec<FlatSpan>,
        lines: Vec<Vec<FlatSpan>>,
        item: Icon,
    },
    /// The crafting station and the result of each recipe.
    Recipes {
        entries: Vec<(Icon, Icon)>,
        heading: String,
        text: String,
        added: bool,
    },
    Notice {
        title: String,
        message: String,
        /// The message's lines, wrapped on the first draw.
        lines: Vec<Vec<FlatSpan>>,
    },
    /// The server pack download; no message without progress to report, or once it failed.
    Download {
        title: String,
        message: Option<String>,
        updated: bool,
        over: bool,
    },
    /// Something the player asked for that did not happen.
    Failure { title: String, message: String },
}

impl Kind {
    fn slots(&self) -> usize {
        match self {
            // Before the first draw has wrapped it, the message counts as its usual three lines.
            Kind::Notice { lines, .. } if lines.is_empty() => 2,
            Kind::Notice { lines, .. } => {
                (notice_height(lines.len()) / HEIGHT).ceil().max(1.0) as usize
            }
            _ => 1,
        }
    }
}

fn notice_height(lines: usize) -> f32 {
    20.0 + lines.max(1) as f32 * 12.0
}

/// The nine pieces of a `w` by `h` box: each is its place in the box and in the sprite, as
/// `[x, y, width, height]`.
fn toast_slices(w: f32, h: f32) -> [([f32; 4], [f32; 4]); 9] {
    // Compared row by row with `toast/system.png`: the real 32 high download toast is the
    // sprite's rows from the top and then its last four (the bottom border), with no error
    // (run 50994930648, frames `play_140` and `play_160`).
    let [left, top, right, bottom] = NOTICE_BORDER;
    let top = top.min(h - bottom);
    let (sw, sh) = NOTICE_SOURCE;
    let columns = [
        (0.0, left, 0.0, left),
        (left, w - left - right, left, sw - left - right),
        (w - right, right, sw - right, right),
    ];
    let rows = [
        (0.0, top, 0.0, top),
        (top, h - top - bottom, top, sh - top - bottom),
        (h - bottom, bottom, sh - bottom, bottom),
    ];
    std::array::from_fn(|i| {
        let (x, width, u, source_width) = columns[i % 3];
        let (y, height, v, source_height) = rows[i / 3];
        ([x, y, width, height], [u, v, source_width, source_height])
    })
}

struct Shown {
    /// The first of the slots it takes.
    at: usize,
    kind: Kind,
    start: Instant,
    /// When the latest recipe joined, counted from the end of the slide in.
    refreshed: Duration,
    out: Option<Instant>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ToastSounds {
    pub appears: bool,
    pub leaves: bool,
    pub challenge: bool,
}

#[derive(Default)]
pub struct Toasts {
    waiting: VecDeque<Kind>,
    shown: Vec<Shown>,
}

/// How much of a toast is on screen `t` into its slide in.
fn slid_in(t: Duration) -> f32 {
    let p = (t.as_secs_f32() / SLIDE.as_secs_f32()).clamp(0.0, 1.0);
    p * p
}

/// How much is still on screen `t` into its slide out.
fn slid_out(t: Duration) -> f32 {
    1.0 - slid_in(t)
}

impl Toasts {
    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty() && self.shown.is_empty()
    }

    pub fn clear(&mut self) {
        self.waiting.clear();
        self.shown.clear();
    }

    fn queue(&mut self, kind: Kind) {
        if self.waiting.len() >= MAX_WAITING {
            self.waiting.pop_front();
        }
        self.waiting.push_back(kind);
    }

    pub fn advancement(&mut self, heading: String, frame: i32, title: Vec<FlatSpan>, item: Slot) {
        self.queue(Kind::Advancement {
            heading,
            frame,
            title,
            lines: Vec::new(),
            item: Icon { item, icon: None },
        });
    }

    /// A system toast; a new one takes the place of the last.
    pub fn notice(&mut self, title: String, message: String) {
        let old = |k: &Kind| matches!(k, Kind::Notice { .. });
        self.shown.retain(|s| !old(&s.kind));
        self.waiting.retain(|k| !old(k));
        self.queue(Kind::Notice {
            title,
            message,
            lines: Vec::new(),
        });
    }

    /// The server pack download toast: a later call changes the one on screen. It stays until
    /// the download is `over` and it has had its time.
    pub fn download(&mut self, title: String, message: Option<String>, over: bool) {
        let open = self
            .shown
            .iter_mut()
            .map(|s| &mut s.kind)
            .chain(self.waiting.iter_mut())
            .find(|k| matches!(k, Kind::Download { .. }));
        let new = Kind::Download {
            title,
            message,
            updated: true,
            over,
        };
        match open {
            Some(kind) => *kind = new,
            None => self.queue(new),
        }
    }

    /// A title and a line under it, in the download toast's looks, for something that failed.
    pub fn failure(&mut self, title: String, message: String) {
        self.queue(Kind::Failure { title, message });
    }

    /// Recipe Book Add: the recipes flagged for a notification join the one recipe toast.
    pub fn recipes(&mut self, packet: &RecipeBookAdd, heading: &str, text: &str) {
        let stack = |item_id: i32| {
            let mut item = Slot::empty();
            item.item_id = item_id;
            item.count = 1;
            Icon { item, icon: None }
        };
        for entry in &packet.entries {
            if entry.flags & 1 == 0 {
                continue;
            }
            let (Some((result, _)), Some((station, _))) = (
                entry.display.result().shown_item(),
                entry.display.station().shown_item(),
            ) else {
                continue;
            };
            let pair = (stack(station), stack(result));
            let open = self
                .shown
                .iter_mut()
                .map(|s| &mut s.kind)
                .chain(self.waiting.iter_mut())
                .find(|k| matches!(k, Kind::Recipes { .. }));
            match open {
                Some(Kind::Recipes { entries, added, .. }) => {
                    if entries.len() < MAX_RECIPES {
                        entries.push(pair);
                    }
                    *added = true;
                }
                _ => self.queue(Kind::Recipes {
                    entries: vec![pair],
                    heading: heading.to_owned(),
                    text: text.to_owned(),
                    added: false,
                }),
            }
        }
    }

    pub fn resolve_icons(&mut self, resolve: &mut dyn FnMut(&Slot) -> SlotIcon) {
        let mut one = |icon: &mut Icon| {
            if icon.icon.is_none() {
                icon.icon = Some(resolve(&icon.item));
            }
        };
        let shown = self.shown.iter_mut().map(|s| &mut s.kind);
        for kind in shown.chain(self.waiting.iter_mut()) {
            match kind {
                Kind::Advancement { item, .. } => one(item),
                Kind::Notice { .. } | Kind::Download { .. } | Kind::Failure { .. } => {}
                Kind::Recipes { entries, .. } => {
                    for (station, result) in entries {
                        one(station);
                        one(result);
                    }
                }
            }
        }
    }

    /// Moves the toasts to `now`: leaves, frees and fills the slots. `time` is the player's
    /// notification display time multiplier.
    pub fn update(&mut self, now: Instant, time: f32) -> ToastSounds {
        let mut sounds = ToastSounds::default();
        let time = time.clamp(0.5, 10.0);
        self.shown.retain_mut(|shown| {
            let age = now.saturating_duration_since(shown.start);
            let seen = age.saturating_sub(SLIDE);
            // New content starts a recipe toast's time again; a download's only brings it back.
            let is_download = matches!(shown.kind, Kind::Download { .. });
            if let Kind::Recipes { added: again, .. } | Kind::Download { updated: again, .. } =
                &mut shown.kind
                && std::mem::take(again)
            {
                if !is_download {
                    shown.refreshed = seen;
                }
                if let Some(out) = shown.out.take() {
                    // It comes back from where it is.
                    let visible = slid_out(now.saturating_duration_since(out));
                    shown.start = now - SLIDE.mul_f32(visible.sqrt());
                    shown.refreshed = Duration::ZERO;
                }
            }
            let ms = match shown.kind {
                Kind::Notice { .. } => NOTICE_SHOWN_MS,
                _ => SHOWN_MS,
            };
            let stay = Duration::from_secs_f32(ms * time / 1000.0);
            // Real frames, run 51050072890: an 8 s download keeps its toast and it leaves as
            // soon as that is done; a cached pack's stays 5 s.
            let downloading = matches!(shown.kind, Kind::Download { over: false, .. });
            match shown.out {
                None if age >= SLIDE && seen >= shown.refreshed + stay && !downloading => {
                    shown.out = Some(now);
                    sounds.leaves = true;
                }
                Some(out) if now.saturating_duration_since(out) > SLIDE => return false,
                _ => {}
            }
            true
        });
        // Each waiting toast takes the lowest run of free slots that holds it; a smaller one may
        // pass a bigger one.
        let mut i = 0;
        while i < self.waiting.len() {
            let kind = &self.waiting[i];
            let height = kind.slots();
            let free = |at: usize| {
                self.shown.iter().all(|s| {
                    let taken = s.at..s.at + s.kind.slots().max(1);
                    !(at..at + height).any(|slot| taken.contains(&slot))
                })
            };
            let Some(at) = (0..=SLOTS.saturating_sub(height)).find(|&at| free(at)) else {
                i += 1;
                continue;
            };
            let Some(kind) = self.waiting.remove(i) else {
                break;
            };
            sounds.appears = true;
            sounds.challenge |= matches!(
                kind,
                Kind::Advancement {
                    frame: FRAME_CHALLENGE,
                    ..
                }
            );
            self.shown.push(Shown {
                at,
                kind,
                start: now,
                refreshed: Duration::ZERO,
                out: None,
            });
        }
        sounds.leaves &= !sounds.appears;
        sounds
    }

    pub fn draw(&mut self, ui: &mut Ui, now: Instant, textures: &ContainerTextures) {
        let (screen_w, _) = ui.size();
        for shown in &mut self.shown {
            let age = now.saturating_duration_since(shown.start);
            let visible = match shown.out {
                Some(out) => slid_out(now.saturating_duration_since(out)),
                None => slid_in(age),
            };
            let y = shown.at as f32 * HEIGHT;
            if let Kind::Notice {
                title,
                message,
                lines,
            } = &mut shown.kind
            {
                let x = screen_w - NOTICE_W * visible;
                draw_notice(ui, (x, y), textures, (title, message), lines);
                continue;
            }
            let system = match &shown.kind {
                Kind::Download { title, message, .. } => Some((title, message.as_deref())),
                Kind::Failure { title, message } => Some((title, Some(message.as_str()))),
                _ => None,
            };
            if let Some((title, message)) = system {
                draw_download(ui, (screen_w, visible, y), textures, title, message);
                continue;
            }
            let x = screen_w - WIDTH * visible;
            let sprite = match shown.kind {
                Kind::Recipes { .. } => Sprite::ToastRecipe,
                _ => Sprite::ToastAdvancement,
            };
            match textures.sprite(sprite) {
                Some(src) => ui.sprite(x, y, WIDTH, HEIGHT, src, rgb(0xffffff)),
                None => ui.rect(x, y, WIDTH, HEIGHT, rgb(0x2b2b2b), 0.0),
            }
            let seen = age.saturating_sub(SLIDE).as_secs_f32() * 1000.0;
            match &mut shown.kind {
                Kind::Notice { .. } | Kind::Download { .. } | Kind::Failure { .. } => {}
                Kind::Advancement {
                    heading,
                    frame,
                    title,
                    lines,
                    item,
                } => {
                    if lines.is_empty() {
                        *lines = wrap_spans(ui, title, TITLE_WRAP);
                    }
                    let color = if *frame == FRAME_CHALLENGE {
                        0xff88ff
                    } else {
                        0xffff00
                    };
                    draw_advancement(ui, (x, y), (heading, color), lines, seen);
                    if let Some(icon) = item.icon {
                        draw_item(ui, x + 8.0, y + 8.0, icon);
                    }
                }
                Kind::Recipes {
                    entries,
                    heading,
                    text,
                    ..
                } => {
                    let size = TEXT_SIZE;
                    ui.text(
                        x + 30.0,
                        y + 7.0,
                        heading,
                        size,
                        Weight::Regular,
                        rgb(RECIPE_TITLE),
                    );
                    ui.text(x + 30.0, y + 18.0, text, size, Weight::Regular, rgb(0));
                    let time = SHOWN_MS / entries.len().max(1) as f32;
                    let at = (seen / time.max(1.0)) as usize % entries.len().max(1);
                    let Some((station, result)) = entries.get(at) else {
                        continue;
                    };
                    if let Some(SlotIcon {
                        slot: Some(slot), ..
                    }) = station.icon
                    {
                        let at = 3.0 * STATION_SCALE;
                        let cell = 16.0 * STATION_SCALE;
                        ui.icon(x + at, y + at, cell, cell, slot, rgb(0xffffff));
                    }
                    if let Some(icon) = result.icon {
                        draw_item(ui, x + 8.0, y + 8.0, icon);
                    }
                }
            }
        }
    }
}

fn draw_notice(
    ui: &mut Ui,
    (x, y): (f32, f32),
    textures: &ContainerTextures,
    (title, message): (&str, &str),
    lines: &mut Vec<Vec<FlatSpan>>,
) {
    if lines.is_empty() {
        let message = [FlatSpan {
            events: None,
            text: message.to_owned(),
            color: 0xffffff,
            bold: false,
            marks: 0,
        }];
        *lines = wrap_spans(ui, &message, NOTICE_WRAP);
    }
    let h = notice_height(lines.len());
    draw_system_box(ui, (x, y), (NOTICE_W, h), textures);
    ui.text(
        x + 18.0,
        y + 7.0,
        title,
        TEXT_SIZE,
        Weight::Regular,
        rgb(0xffff00),
    );
    for (row, line) in lines.iter().enumerate() {
        draw_spans(
            ui,
            (x + 18.0, y + 18.0 + row as f32 * 12.0),
            line,
            1.0,
            false,
        );
    }
}

fn draw_system_box(
    ui: &mut Ui,
    (x, y): (f32, f32),
    (w, h): (f32, f32),
    textures: &ContainerTextures,
) {
    match textures.sprite(Sprite::ToastSystem) {
        Some([u0, v0, _, _]) => {
            for ([px, py, pw, ph], [u, v, uw, vh]) in toast_slices(w, h) {
                let src = [u0 + u, v0 + v, uw, vh];
                ui.sprite(x + px, y + py, pw, ph, src, rgb(0xffffff));
            }
        }
        None => ui.rect(x, y, w, h, rgb(0x2b2b2b), 0.0),
    }
}

/// `visible` is how much of the toast has slid in.
fn draw_download(
    ui: &mut Ui,
    (screen_w, visible, y): (f32, f32, f32),
    textures: &ContainerTextures,
    title: &str,
    message: Option<&str>,
) {
    let width_of = |ui: &mut Ui, text: &str| ui.text_width(text, TEXT_SIZE, Weight::Regular);
    let mut width = width_of(ui, title);
    if let Some(message) = message {
        width = width.max(width_of(ui, message));
    }
    let width = (width.ceil() + DOWNLOAD_PAD).max(WIDTH);
    let x = screen_w - width * visible;
    draw_system_box(ui, (x, y), (width, HEIGHT), textures);
    let title_y = if message.is_some() { 7.0 } else { 12.0 };
    let line = |ui: &mut Ui, at: f32, text: &str, color: u32| {
        ui.text(
            x + 18.0,
            y + at,
            text,
            TEXT_SIZE,
            Weight::Regular,
            rgb(color),
        );
    };
    line(ui, title_y, title, 0xffff00);
    if let Some(message) = message {
        line(ui, 18.0, message, 0xffffff);
    }
}

/// One title line sits under the type. A longer title takes the toast over after 1.5 s.
fn draw_advancement(
    ui: &mut Ui,
    (x, y): (f32, f32),
    (heading, color): (&str, u32),
    lines: &[Vec<FlatSpan>],
    seen: f32,
) {
    let fade = |from: f32| ((seen - from) / 300.0).clamp(0.0, 1.0);
    let type_line = |ui: &mut Ui, at: f32, alpha: f32| {
        let mut tint = rgb(color);
        tint[3] *= alpha;
        ui.text(x + 30.0, y + at, heading, TEXT_SIZE, Weight::Regular, tint);
    };
    if lines.len() <= 1 {
        type_line(ui, 7.0, 1.0);
        if let Some(line) = lines.first() {
            draw_spans(ui, (x + 30.0, y + 18.0), line, 1.0, false);
        }
    } else if seen < 1500.0 {
        type_line(ui, 11.0, 1.0 - fade(1200.0));
    } else {
        let first = 16.0 - ((9 * lines.len()) / 2) as f32;
        let alpha = fade(1500.0) * 252.0 / 255.0;
        for (i, line) in lines.iter().enumerate() {
            let at = (x + 30.0, y + first + 9.0 * i as f32);
            draw_spans(ui, at, line, alpha, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(toasts: &mut Toasts, frame: i32) {
        toasts.advancement("Advancement Made!".into(), frame, Vec::new(), Slot::empty());
    }

    fn shown(toasts: &Toasts) -> usize {
        toasts.shown.len()
    }

    #[test]
    fn the_download_toast_keeps_the_top_of_the_sprite() {
        let slices = toast_slices(190.0, 32.0);
        assert_eq!(slices[0].0, [0.0, 0.0, 17.0, 28.0]);
        assert_eq!(slices[3].0[3], 0.0);
        assert_eq!(slices[6].0, [0.0, 28.0, 17.0, 4.0]);
    }

    #[test]
    fn the_unverified_chat_toast_is_sliced_to_230_by_56() {
        let pieces = toast_slices(NOTICE_W, 56.0);
        assert_eq!(pieces[0], ([0.0, 0.0, 17.0, 30.0], [0.0, 0.0, 17.0, 30.0]));
        assert_eq!(
            pieces[4],
            ([17.0, 30.0, 209.0, 22.0], [17.0, 30.0, 139.0, 30.0])
        );
        assert_eq!(
            pieces[8],
            ([226.0, 52.0, 4.0, 4.0], [156.0, 60.0, 4.0, 4.0])
        );
    }

    #[test]
    fn the_notice_takes_two_slots_and_shares_them_with_the_others() {
        let mut toasts = Toasts::default();
        toasts.notice("a".into(), "b".into());
        for _ in 0..4 {
            add(&mut toasts, 0);
        }
        let t0 = Instant::now();
        toasts.update(t0, 1.0);
        let slots: Vec<usize> = toasts.shown.iter().map(|s| s.at).collect();
        assert_eq!((slots, toasts.waiting.len()), (vec![0, 2, 3, 4], 1));
        // The advancements leave after 5 s, the notice after 10.
        let ms = |ms| t0 + Duration::from_millis(ms);
        toasts.update(ms(5600), 1.0);
        toasts.update(ms(6220), 1.0);
        assert_eq!(shown(&toasts), 2);
        assert!(toasts.shown.iter().any(|s| s.at == 0));
    }

    #[test]
    fn five_show_and_the_rest_wait_for_a_slot() {
        let mut toasts = Toasts::default();
        for _ in 0..7 {
            add(&mut toasts, 0);
        }
        let t0 = Instant::now();
        assert!(toasts.update(t0, 1.0).appears);
        assert_eq!((shown(&toasts), toasts.waiting.len()), (5, 2));
        let ms = |ms| t0 + Duration::from_millis(ms);
        assert!(!toasts.update(ms(5550), 1.0).leaves);
        assert!(toasts.update(ms(5600), 1.0).leaves);
        assert_eq!(shown(&toasts), 5);
        assert!(toasts.update(ms(6220), 1.0).appears);
        assert_eq!((shown(&toasts), toasts.waiting.len()), (2, 0));
    }

    #[test]
    fn the_display_time_option_stretches_the_stay() {
        let mut toasts = Toasts::default();
        add(&mut toasts, FRAME_CHALLENGE);
        let t0 = Instant::now();
        assert!(toasts.update(t0, 2.0).challenge);
        assert!(
            !toasts
                .update(t0 + Duration::from_millis(10_550), 2.0)
                .leaves
        );
        assert!(
            toasts
                .update(t0 + Duration::from_millis(10_600), 2.0)
                .leaves
        );
    }

    #[test]
    fn a_toast_slides_on_the_curve_measured_on_the_real_client() {
        // Real frames: the toast's left edge was 0.040, 0.256, 0.475 and 0.856 of its width in
        // from the end of its slide out, 110, 290, 400 and 540 ms into it (`31_screen_toast_exit`).
        for (ms, gone) in [(110, 0.04), (290, 0.256), (400, 0.475), (540, 0.856)] {
            let got = 1.0 - slid_out(Duration::from_millis(ms));
            assert!((got - gone).abs() < 0.06, "{ms} ms: {got} vs {gone}");
        }
        assert!((slid_in(SLIDE / 2) - 0.25).abs() < 0.01);
    }

    #[test]
    fn a_download_toast_waits_for_its_download_and_then_five_seconds() {
        let start = Instant::now();
        let at = |seconds: f32| start + Duration::from_secs_f32(seconds);
        let mut toasts = Toasts::default();
        toasts.download("t".into(), None, false);
        toasts.update(at(0.0), 1.0);
        assert!(!toasts.update(at(8.0), 1.0).leaves);
        toasts.download("t".into(), None, true);
        assert!(toasts.update(at(8.1), 1.0).leaves);

        let mut cached = Toasts::default();
        cached.download("t".into(), None, true);
        cached.update(at(0.0), 1.0);
        assert!(!cached.update(at(5.4), 1.0).leaves);
        assert!(cached.update(at(5.7), 1.0).leaves);
    }
}
