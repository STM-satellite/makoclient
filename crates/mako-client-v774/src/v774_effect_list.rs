//! The status effects listed right of the inventory and creative panels (measured on the real
//! client: layout in run 50949184456; order, spacing, levels and widths in runs 51052808673,
//! 51054841142 and 51057420874).

use std::collections::HashMap;

use mako_render::ui::{Ui, Weight, rgb};

use crate::v774_chat::{FlatSpan, TEXT_SIZE, draw_tooltip};
use crate::v774_containers::{ContainerTextures, Sprite, label};
use crate::v774_effect_colors::effect_color;
use crate::v774_hud::{effect_icon, effect_src};
use crate::v774_player::ActiveEffect;

/// Panel edge to list.
const GAP: f32 = 2.0;
const BOX: f32 = 32.0;
/// Less room than this and the boxes carry the icon alone (a window 419 wide shows names beside
/// the inventory, 417 does not).
const WIDE_ROOM: f32 = 120.0;
/// The box of a named effect is this much wider than its text.
const TEXT_EXTRA: f32 = 39.0;
const RIGHT_MARGIN: f32 = 7.0;
const STEP: f32 = 33.0;
/// More than five effects share this height between their top edges.
const SQUEEZED: i32 = 132;
/// Ticks above which two effects are ordered by colour, not time: the real client still went by
/// time with the shorter one at 32141 ticks and by colour at 32161. The middle is taken.
const LONG: i32 = 32_150;
const NAME_COLOR: u32 = 0xffffff;
const TIME_COLOR: u32 = 0x7f7f7f;

struct Row {
    id: String,
    amplifier: i32,
    duration: i32,
    ambient: bool,
    color: u32,
    icon: u16,
    name: String,
    time: String,
}

#[derive(Default)]
pub struct EffectList {
    rows: Vec<Row>,
}

impl EffectList {
    /// Whether the list has a place right of a panel ending at `panel_right`.
    pub fn fits(panel_right: f32, screen_width: f32) -> bool {
        screen_width - panel_right - GAP >= BOX
    }

    /// Takes the player's effects, in the order they are listed. Those whose HUD icon is
    /// switched off (`show_icon` false) are listed too, as on the real client.
    pub fn update<'a>(
        &mut self,
        effects: impl Iterator<Item = (&'a str, ActiveEffect)>,
        lang: &HashMap<String, String>,
    ) {
        let mut count = 0;
        for (id, effect) in effects {
            let Some((icon, _)) = effect_icon(id) else {
                continue;
            };
            let seconds = |ticks: i32| if ticks < 0 { -1 } else { ticks / 20 };
            let same = self.rows.get(count).is_some_and(|row| {
                row.id == id
                    && row.amplifier == effect.amplifier
                    && seconds(row.duration) == seconds(effect.duration)
            });
            if same {
                self.rows[count].duration = effect.duration;
                self.rows[count].ambient = effect.ambient;
            } else {
                let row = Row {
                    id: id.to_string(),
                    amplifier: effect.amplifier,
                    duration: effect.duration,
                    ambient: effect.ambient,
                    color: effect_color(id),
                    icon,
                    name: name(lang, id, effect.amplifier),
                    time: time(lang, effect.duration),
                };
                match self.rows.get_mut(count) {
                    Some(slot) => *slot = row,
                    None => self.rows.push(row),
                }
            }
            count += 1;
        }
        self.rows.truncate(count);
        // Insertion sort: the rule is no total order, which the library sort may reject.
        for at in 1..self.rows.len() {
            let mut back = at;
            while back > 0 && before(&self.rows[back], &self.rows[back - 1]) {
                self.rows.swap(back, back - 1);
                back -= 1;
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Draws the list right of a panel whose right edge and top are given. Returns the row
    /// under the mouse when its text is not all on screen.
    pub fn draw(
        &self,
        ui: &mut Ui,
        textures: &ContainerTextures,
        (panel_right, top): (f32, f32),
        mouse: (f32, f32),
    ) -> Option<usize> {
        let x = panel_right + GAP;
        let room = ui.size().0 - x;
        if room < BOX {
            return None;
        }
        let wide = room >= WIDE_ROOM;
        let step = step(self.rows.len());
        let mut hovered = None;
        for (at, row) in self.rows.iter().enumerate() {
            let y = top + at as f32 * step;
            let limit = room - RIGHT_MARGIN - TEXT_EXTRA;
            let (mut width, mut short) = (BOX, None);
            if wide {
                let name = text_width(ui, &row.name);
                let text = name.max(text_width(ui, &row.time)).min(limit);
                width = text + TEXT_EXTRA;
                if name > limit {
                    short = Some(shorten(ui, &row.name, limit));
                }
            }
            let background = if row.ambient {
                Sprite::EffectBoxAmbient
            } else {
                Sprite::EffectBox
            };
            if let Some(src) = textures.sprite(background) {
                nine_slice(ui, (x, y, width), src);
            }
            ui.sprite(
                x + 7.0,
                y + 7.0,
                18.0,
                18.0,
                effect_src(row.icon),
                rgb(NAME_COLOR),
            );
            if wide {
                let shown = short.as_deref().unwrap_or(&row.name);
                label(ui, x + 32.0, y + 7.0, shown, NAME_COLOR, true);
                label(ui, x + 32.0, y + 16.0, &row.time, TIME_COLOR, true);
            }
            let over = mouse.0 >= x && mouse.0 < x + width && mouse.1 >= y && mouse.1 < y + step;
            if over && (!wide || short.is_some()) {
                hovered = Some(at);
            }
        }
        hovered
    }

    pub fn tooltip(&self, ui: &mut Ui, row: usize, mouse: (f32, f32)) {
        let Some(row) = self.rows.get(row) else {
            return;
        };
        let line = |text: &str| {
            vec![FlatSpan {
                text: text.to_string(),
                color: NAME_COLOR,
                bold: false,
                marks: 0,
                events: None,
            }]
        };
        draw_tooltip(ui, &[line(&row.name), line(&row.time)], mouse);
    }
}

fn step(count: usize) -> f32 {
    if count > 5 {
        (SQUEEZED / (count as i32 - 1)) as f32
    } else {
        STEP
    }
}

/// Ambient effects last, endless ones after timed ones, then the shortest first and the lower
/// colour on a tie. Two long ones, or two ambient ones, go by colour alone.
fn before(a: &Row, b: &Row) -> bool {
    if (a.duration > LONG && b.duration > LONG) || (a.ambient && b.ambient) {
        return a.color < b.color;
    }
    let key = |row: &Row| (row.ambient, row.duration < 0, row.duration, row.color);
    key(a) < key(b)
}

/// The effect's name, with a Roman level from II to X.
fn name(lang: &HashMap<String, String>, id: &str, amplifier: i32) -> String {
    let short = id.strip_prefix("minecraft:").unwrap_or(id);
    let key = format!("effect.minecraft.{short}");
    let mut name = lang.get(&key).cloned().unwrap_or(key);
    if (1..=9).contains(&amplifier)
        && let Some(level) = lang.get(&format!("enchantment.level.{}", amplifier + 1))
    {
        name.push(' ');
        name.push_str(level);
    }
    name
}

fn time(lang: &HashMap<String, String>, ticks: i32) -> String {
    if ticks < 0 {
        return lang
            .get("effect.duration.infinite")
            .cloned()
            .unwrap_or_else(|| "\u{221e}".into());
    }
    let seconds = ticks / 20;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn text_width(ui: &mut Ui, text: &str) -> f32 {
    ui.text_width(text, TEXT_SIZE, Weight::Regular)
}

/// As many characters as fit in `limit` with three dots after them.
fn shorten(ui: &mut Ui, text: &str, limit: f32) -> String {
    let room = limit - text_width(ui, "...");
    let mut end = 0;
    for (at, c) in text.char_indices() {
        let next = at + c.len_utf8();
        if text_width(ui, &text[..next]) > room {
            break;
        }
        end = next;
    }
    format!("{}...", &text[..end])
}

/// The 32 by 32 box stretched to `width`, its 4 pixel sides kept.
fn nine_slice(ui: &mut Ui, (x, y, width): (f32, f32, f32), [u, v, ..]: [f32; 4]) {
    let white = rgb(0xffffff);
    ui.sprite(x, y, 4.0, BOX, [u, v, 4.0, BOX], white);
    ui.sprite(x + 4.0, y, width - 8.0, BOX, [u + 4.0, v, 24.0, BOX], white);
    ui.sprite(x + width - 4.0, y, 4.0, BOX, [u + 28.0, v, 4.0, BOX], white);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(duration: i32, amplifier: i32, ambient: bool) -> ActiveEffect {
        ActiveEffect {
            amplifier,
            duration,
            ambient,
            show_icon: true,
            show_particles: true,
        }
    }

    #[test]
    fn effects_are_listed_as_the_real_client_lists_them() {
        let mut list = EffectList::default();
        let given = [
            ("minecraft:fire_resistance", effect(-1, 0, false)),
            ("minecraft:haste", effect(200, 1, true)),
            ("minecraft:night_vision", effect(71_980, 2, false)),
            ("minecraft:slowness", effect(144_000, 4, false)),
            ("minecraft:speed", effect(2400, 1, false)),
            ("minecraft:strength", effect(900, 9, false)),
        ];
        list.update(given.into_iter(), &HashMap::new());
        let order: Vec<&str> = list.rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(
            order,
            [
                "minecraft:strength",
                "minecraft:speed",
                "minecraft:slowness",
                "minecraft:night_vision",
                "minecraft:fire_resistance",
                "minecraft:haste",
            ]
        );
    }

    #[test]
    fn times_and_steps_match_the_real_frames() {
        let lang = HashMap::new();
        assert_eq!(time(&lang, 200), "00:10");
        assert_eq!(time(&lang, 71_940), "59:57");
        assert_eq!(time(&lang, 143_960), "01:59:58");
        assert_eq!(time(&lang, -1), "\u{221e}");
        assert_eq!([step(1), step(5), step(10)], [33.0, 33.0, 14.0]);
    }
}
