//! Show Subtitles: the words of the sounds heard, at the bottom right. Recorded on the real
//! 1.21.11 client by `mako-difftest/scenarios/1.21.11-shots-subtitles*`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use glam::{DVec3, Vec3};
use mako_render::Ui;
use mako_render::{TextStyle, rgba};

use crate::v774_chat::TEXT_SIZE;
use crate::v774_sounds::Heard;

/// How long a line stays at a Notification Time of 1.
const LIFE: Duration = Duration::from_secs(3);
/// The grey of a new line and how much of it is lost by the end of its life: a straight fall
/// to 75, the same at Notification Times 0.5, 1 and 2 (`-refit` 30 to 32).
const NEW_GREY: f32 = 255.0;
const FADE: f32 = 180.0;
/// How far above the bottom of the screen the lowest line's middle is, and between lines.
const BOTTOM: f32 = 35.0;
const PITCH: f32 = 10.0;
/// The opacity of the box behind a line while Background For Chat Only is on.
pub const BOX_ALPHA: f32 = 0.8;
/// A sound within this cosine of the middle of the view, pitch counted, has no arrow:
/// `-refit` 40 to 44 put the edge between 59.8 and 60.3 degrees.
const AHEAD: f32 = 0.5;
const ON_THE_MIDDLE: f32 = 1e-3;

#[derive(Debug)]
struct Spot {
    at: DVec3,
    born: Instant,
}

#[derive(Debug)]
struct Line {
    key: String,
    /// How close the player has to be, from the first time the words were heard.
    range: f32,
    /// Empty once the words have run out; the line keeps its place for the next time.
    spots: Vec<Spot>,
}

/// Which arrow a sound gets, seen from `eye` looking along `forward`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arrow {
    Left,
    Right,
}

fn arrow(eye: DVec3, forward: Vec3, at: DVec3) -> Option<Arrow> {
    let towards = (at - eye).as_vec3().normalize_or_zero();
    if towards == Vec3::ZERO || forward.dot(towards) > AHEAD {
        return None;
    }
    let side = forward.cross(Vec3::Y).normalize_or_zero().dot(towards);
    // Straight behind or overhead there is no side to point to.
    if side.abs() < ON_THE_MIDDLE {
        return None;
    }
    Some(if side < 0.0 {
        Arrow::Left
    } else {
        Arrow::Right
    })
}

/// One line ready to be drawn.
#[derive(Debug)]
struct Row {
    words: String,
    arrow: Option<Arrow>,
    grey: u32,
}

/// The lines of one frame, laid out before it is known where among the screens they go.
#[derive(Debug)]
pub struct Overlay {
    rows: Vec<Row>,
    box_alpha: f32,
}

thread_local! {
    static UNDER_WINDOW: RefCell<Option<Overlay>> = const { RefCell::new(None) };
}

/// Holds the lines back for a screen with a window (containers, books, signs): they lie over
/// its darkened world and under the window itself (`-lines` 71 and 77).
pub fn set_under_window(overlay: Option<Overlay>) {
    UNDER_WINDOW.with(|held| *held.borrow_mut() = overlay);
}

/// Draws the lines held by [`set_under_window`], right after the world has been darkened.
pub fn draw_under_window(ui: &mut Ui) {
    if let Some(overlay) = UNDER_WINDOW.with(|held| held.borrow_mut().take()) {
        overlay.draw(ui);
    }
}

/// The lines heard, in the order their words first appeared.
#[derive(Debug, Default)]
pub struct Captions {
    lines: Vec<Line>,
}

impl Captions {
    pub fn clear(&mut self) {
        self.lines.clear();
    }

    /// Adds the sounds heard and drops what is older than `time` (the Notification Time
    /// option) allows.
    pub fn update(&mut self, heard: Vec<Heard>, now: Instant, time: f32) {
        for sound in heard {
            let spot = Spot {
                at: DVec3::from_array(sound.at),
                born: now,
            };
            match self.lines.iter_mut().find(|line| line.key == sound.key) {
                Some(line) => {
                    line.spots.retain(|old| old.at != spot.at);
                    line.spots.push(spot);
                }
                None => self.lines.push(Line {
                    key: sound.key,
                    range: sound.range,
                    spots: vec![spot],
                }),
            }
        }
        let life = LIFE.mul_f32(time.clamp(0.5, 10.0));
        for line in &mut self.lines {
            line.spots
                .retain(|spot| now.saturating_duration_since(spot.born) <= life);
        }
    }

    /// Each line with the nearest place its sound still comes from, if that place is in range.
    fn shown(&self, eye: DVec3) -> impl Iterator<Item = (&Line, &Spot)> {
        self.lines.iter().filter_map(move |line| {
            let spot = line.spots.iter().min_by(|a, b| {
                a.at.distance_squared(eye)
                    .total_cmp(&b.at.distance_squared(eye))
            })?;
            (spot.at.distance(eye) < f64::from(line.range)).then_some((line, spot))
        })
    }

    pub fn lay_out(
        &self,
        language: &HashMap<String, String>,
        (eye, forward): (DVec3, Vec3),
        now: Instant,
        time: f32,
        box_alpha: f32,
    ) -> Overlay {
        let life = LIFE.mul_f32(time.clamp(0.5, 10.0)).as_secs_f32();
        let rows = self
            .shown(eye)
            .map(|(line, spot)| {
                let age = now.saturating_duration_since(spot.born).as_secs_f32();
                Row {
                    words: language.get(&line.key).unwrap_or(&line.key).clone(),
                    arrow: arrow(eye, forward, spot.at),
                    grey: (NEW_GREY - FADE * (age / life).clamp(0.0, 1.0)).floor() as u32,
                }
            })
            .collect();
        Overlay { rows, box_alpha }
    }
}

impl Overlay {
    pub fn draw(&self, ui: &mut Ui) {
        if self.rows.is_empty() {
            return;
        }
        let style = TextStyle {
            shadow: true,
            ..TextStyle::default()
        };
        let width = |ui: &mut Ui, text: &str| ui.mc_text_width(text, TEXT_SIZE, style);
        let mut longest = 0.0f32;
        for row in &self.rows {
            longest = longest.max(width(ui, &row.words));
        }
        let around: f32 = ["<", " ", ">", " "]
            .iter()
            .map(|mark| width(ui, mark))
            .sum();
        let half = ((longest + around) / 2.0).floor();
        let (screen_w, screen_h) = ui.size();
        let centre = screen_w - half - 2.0;
        for (index, row) in self.rows.iter().enumerate() {
            let middle = screen_h - BOTTOM - index as f32 * PITCH;
            ui.rect(
                centre - half - 1.0,
                middle - 5.0,
                half * 2.0 + 2.0,
                PITCH,
                rgba(0x000000, self.box_alpha),
                0.0,
            );
            let color = rgba(row.grey * 0x0001_0101, 1.0);
            let top = middle - 4.0;
            let text = width(ui, &row.words);
            ui.mc_text(
                centre - (text / 2.0).floor(),
                top,
                &row.words,
                TEXT_SIZE,
                color,
                style,
            );
            match row.arrow {
                Some(Arrow::Left) => {
                    ui.mc_text(centre - half, top, "<", TEXT_SIZE, color, style);
                }
                Some(Arrow::Right) => {
                    let mark = width(ui, ">");
                    ui.mc_text(centre + half - mark, top, ">", TEXT_SIZE, color, style);
                }
                None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(key: &str, x: f64, z: f64) -> Heard {
        Heard {
            key: key.to_string(),
            at: [x, 0.0, z],
            range: 16.0,
        }
    }

    #[test]
    fn arrows_point_to_what_is_not_ahead() {
        let ahead = Vec3::Z;
        let from = |x: f64, z: f64| arrow(DVec3::ZERO, ahead, DVec3::new(x, 0.0, z));
        assert_eq!(from(0.0, 5.0), None);
        // Looking along +z, +x is on the left.
        assert_eq!(from(5.0, 0.0), Some(Arrow::Left));
        assert_eq!(from(-5.0, 0.0), Some(Arrow::Right));
        assert_eq!(from(0.0, -5.0), None);
        assert_eq!(from(1.0, -5.0), Some(Arrow::Left));
        assert_eq!(from(2.0, 5.0), None);
    }

    #[test]
    fn a_line_keeps_its_place_after_it_ran_out() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut captions = Captions::default();
        captions.update(vec![heard("a", 1.0, 1.0), heard("b", 1.0, 1.0)], start, 1.0);
        captions.update(vec![heard("b", 1.0, 1.0)], at(2), 1.0);
        let keys = |captions: &Captions| -> Vec<String> {
            captions
                .shown(DVec3::ZERO)
                .map(|(line, _)| line.key.clone())
                .collect()
        };
        assert_eq!(keys(&captions), ["a", "b"]);
        captions.update(Vec::new(), at(4), 1.0);
        assert_eq!(keys(&captions), ["b"]);
        captions.update(vec![heard("a", 1.0, 1.0)], at(4), 1.0);
        assert_eq!(keys(&captions), ["a", "b"]);
    }

    #[test]
    fn a_line_out_of_the_first_range_is_hidden_not_dropped() {
        let now = Instant::now();
        let mut captions = Captions::default();
        captions.update(vec![heard("a", 0.0, 10.0)], now, 1.0);
        let louder = Heard {
            range: 48.0,
            ..heard("a", 0.0, 30.0)
        };
        captions.update(vec![louder], now, 1.0);
        let count = |z: f64| captions.shown(DVec3::new(0.0, 0.0, z)).count();
        assert_eq!(count(0.0), 1);
        // Exactly the range is already too far.
        assert_eq!(count(-6.0), 0);
        assert_eq!(count(0.0), 1);
    }
}
