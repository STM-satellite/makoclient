//! The 1.21.11 title and subtitle: big centred text that fades in, stays and fades out.
//! Timing comes from the Set Titles Animation packet (defaults 10, 70 and 20 ticks); Clear
//! Titles removes both texts and, with its reset flag, puts the default times back.

use mako_protocol::v774::hud::clientbound::{ClearTitles, SetTitlesAnimation};
use mako_render::{TextStyle, Ui, Weight, rgba};

use crate::titles::title_alpha;
use crate::v774_chat::{FlatSpan, MARK_ITALIC, MARK_OBFUSCATED, MARK_STRIKE, MARK_UNDERLINE};

const TICKS_PER_SECOND: f32 = 20.0;
const DEFAULT_FADE_IN: i32 = 10;
const DEFAULT_STAY: i32 = 70;
const DEFAULT_FADE_OUT: i32 = 20;
const TEXT_SIZE: f32 = 8.0;
const TITLE_SCALE: f32 = 4.0;
const SUBTITLE_SCALE: f32 = 2.0;
/// Under this alpha the text is not drawn at all.
const MIN_VISIBLE_ALPHA: i32 = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct Titles {
    title: Vec<FlatSpan>,
    subtitle: Vec<FlatSpan>,
    /// Ticks left; the title shows while it is above zero.
    timer: f32,
    fade_in: i32,
    stay: i32,
    fade_out: i32,
}

impl Default for Titles {
    fn default() -> Self {
        Self {
            title: Vec::new(),
            subtitle: Vec::new(),
            timer: 0.0,
            fade_in: DEFAULT_FADE_IN,
            stay: DEFAULT_STAY,
            fade_out: DEFAULT_FADE_OUT,
        }
    }
}

impl Titles {
    fn total(&self) -> f32 {
        (i64::from(self.fade_in) + i64::from(self.stay) + i64::from(self.fade_out)) as f32
    }

    /// A new title restarts the clock; a subtitle alone does not.
    pub fn set_title(&mut self, spans: Vec<FlatSpan>) {
        self.title = spans;
        self.timer = self.total();
    }

    pub fn set_subtitle(&mut self, spans: Vec<FlatSpan>) {
        self.subtitle = spans;
    }

    pub fn set_times(&mut self, times: &SetTitlesAnimation) {
        self.fade_in = times.fade_in.max(0);
        self.stay = times.stay.max(0);
        self.fade_out = times.fade_out.max(0);
        if self.timer > 0.0 {
            self.timer = self.total();
        }
    }

    pub fn clear(&mut self, packet: &ClearTitles) {
        self.title.clear();
        self.subtitle.clear();
        self.timer = 0.0;
        if packet.reset_times {
            self.fade_in = DEFAULT_FADE_IN;
            self.stay = DEFAULT_STAY;
            self.fade_out = DEFAULT_FADE_OUT;
        }
    }

    pub fn advance(&mut self, dt: f32) {
        if self.timer > 0.0 {
            self.timer -= dt * TICKS_PER_SECOND;
            if self.timer <= 0.0 {
                self.title.clear();
                self.subtitle.clear();
                self.timer = 0.0;
            }
        }
    }

    /// `backdrop` is the opacity of the box behind each line when Background For Chat Only is off.
    pub fn draw(&self, ui: &mut Ui, backdrop: Option<f32>) {
        if self.timer <= 0.0 || self.title.is_empty() {
            return;
        }
        let alpha = title_alpha(self.timer, self.fade_in, self.stay, self.fade_out);
        if alpha <= MIN_VISIBLE_ALPHA {
            return;
        }
        let alpha = alpha as f32 / 255.0;
        let (width, height) = ui.size();
        let (cx, cy) = ((width / 2.0).floor(), (height / 2.0).floor());
        Self::line(
            ui,
            cx,
            cy - 10.0 * TITLE_SCALE,
            &self.title,
            TITLE_SCALE,
            alpha,
            backdrop,
        );
        Self::line(
            ui,
            cx,
            cy + 5.0 * SUBTITLE_SCALE,
            &self.subtitle,
            SUBTITLE_SCALE,
            alpha,
            backdrop,
        );
    }

    fn line(
        ui: &mut Ui,
        cx: f32,
        y: f32,
        spans: &[FlatSpan],
        scale: f32,
        alpha: f32,
        backdrop: Option<f32>,
    ) {
        let size = TEXT_SIZE * scale;
        if ui.has_mc_font() {
            // The game's own bitmap font, with its drop shadow and marks.
            let style = |span: &FlatSpan| TextStyle {
                bold: span.bold,
                italic: span.marks & MARK_ITALIC != 0,
                underline: span.marks & MARK_UNDERLINE != 0,
                strike: span.marks & MARK_STRIKE != 0,
                obfuscated: span.marks & MARK_OBFUSCATED != 0,
                shadow: true,
            };
            let total: f32 = spans
                .iter()
                .map(|s| ui.mc_text_width(&s.text, size, style(s)))
                .sum();
            let mut pen = cx - centred(total, scale);
            text_backdrop(ui, (pen, y), total, scale, backdrop.map(|a| a * alpha));
            for span in spans {
                pen += ui.mc_text(
                    pen,
                    y,
                    &span.text,
                    size,
                    rgba(span.color, alpha),
                    style(span),
                );
            }
            return;
        }
        let weight = |bold: bool| {
            if bold {
                Weight::SemiBold
            } else {
                Weight::Regular
            }
        };
        let total: f32 = spans
            .iter()
            .map(|s| ui.text_width(&s.text, size, weight(s.bold)))
            .sum();
        let mut pen = cx - centred(total, scale);
        text_backdrop(ui, (pen, y), total, scale, backdrop.map(|a| a * alpha));
        for span in spans {
            // The shadow: a quarter of the colour, one text pixel (the scale) down and right.
            let shadow = rgba((span.color & 0x00fc_fcfc) >> 2, alpha);
            ui.text(
                pen + scale,
                y + scale,
                &span.text,
                size,
                weight(span.bold),
                shadow,
            );
            let color = rgba(span.color, alpha);
            pen += ui.text(pen, y, &span.text, size, weight(span.bold), color);
        }
    }
}

/// Half of a line `total` wide, rounded down to whole text pixels of `scale`, as the real client
/// centres a scaled line.
fn centred(total: f32, scale: f32) -> f32 {
    (total / scale / 2.0).floor() * scale
}

/// The black box behind a line of text `width` wide whose top left corner is at `at`: two text
/// pixels wider on each side and above and below (measured, `1.21.11-shots-settings`).
pub(crate) fn text_backdrop(
    ui: &mut Ui,
    (x, y): (f32, f32),
    width: f32,
    scale: f32,
    alpha: Option<f32>,
) {
    let Some(alpha) = alpha.filter(|a| *a > 0.0 && width > 0.0) else {
        return;
    };
    ui.rect(
        x - 2.0 * scale,
        y - 2.0 * scale,
        width + 4.0 * scale,
        13.0 * scale,
        rgba(0x000000, alpha.min(1.0)),
        0.0,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(text: &str) -> Vec<FlatSpan> {
        vec![FlatSpan {
            text: text.to_string(),
            color: 0xffffff,
            bold: false,
            marks: 0,
            events: None,
        }]
    }

    #[test]
    fn a_title_runs_for_fade_in_stay_and_fade_out_then_goes() {
        let mut titles = Titles::default();
        titles.set_title(span("hi"));
        assert_eq!(titles.timer, 100.0);
        titles.advance(99.0 / 20.0);
        assert!(!titles.title.is_empty());
        titles.advance(2.0 / 20.0);
        assert!(titles.title.is_empty());
        assert_eq!(titles.timer, 0.0);
    }

    #[test]
    fn times_apply_to_the_next_title_and_restart_a_showing_one() {
        let mut titles = Titles::default();
        titles.set_times(&SetTitlesAnimation {
            fade_in: 0,
            stay: 1000,
            fade_out: 0,
        });
        assert_eq!(titles.timer, 0.0);
        titles.set_title(span("hi"));
        assert_eq!(titles.timer, 1000.0);
        titles.set_times(&SetTitlesAnimation {
            fade_in: 1,
            stay: 2,
            fade_out: 3,
        });
        assert_eq!(titles.timer, 6.0);
    }

    #[test]
    fn a_subtitle_alone_does_not_start_the_clock() {
        let mut titles = Titles::default();
        titles.set_subtitle(span("sub"));
        assert_eq!(titles.timer, 0.0);
    }

    #[test]
    fn clear_empties_and_reset_restores_the_default_times() {
        let mut titles = Titles::default();
        titles.set_times(&SetTitlesAnimation {
            fade_in: 1,
            stay: 2,
            fade_out: 3,
        });
        titles.set_title(span("hi"));
        titles.set_subtitle(span("sub"));
        titles.clear(&ClearTitles { reset_times: false });
        assert!(titles.title.is_empty() && titles.subtitle.is_empty());
        assert_eq!(titles.stay, 2);
        titles.clear(&ClearTitles { reset_times: true });
        assert_eq!((titles.fade_in, titles.stay, titles.fade_out), (10, 70, 20));
    }
}
