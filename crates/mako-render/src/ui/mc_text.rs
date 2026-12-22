//! Text in the 1.21.x font: glyphs come from an [`McFont`] read out of the
//! player's game files. Each glyph is packed into the shared glyph atlas the
//! first time it is used (the bitmap providers all at install), so drawing
//! a line is one lookup and four vertices per glyph.

use std::collections::HashMap;
use std::sync::Arc;

use super::{Color, Ui, UiVertex};
use crate::mc_font::{GlyphInfo, McFont};

const UNDERLINE_Y: f32 = 8.0;
const STRIKE_Y: f32 = 3.0;
const SHADOW_SHADE: f32 = 0.25;
const SCRAMBLE_SEED: u32 = 0x2545_f491;

/// What a span of text looks like besides its colour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub obfuscated: bool,
    /// Draw a dark copy one pixel down and to the right first.
    pub shadow: bool,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct McInk {
    uv: [f32; 4],
    w: f32,
    h: f32,
    top: f32,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct McGlyph {
    advance: f32,
    ink: Option<McInk>,
}

pub(super) struct McState {
    font: Arc<McFont>,
    glyphs: HashMap<char, McGlyph>,
    rng: u32,
}

impl McState {
    pub(super) fn forget_glyphs(&mut self) {
        self.glyphs.clear();
    }
}

/// How many times the font's 8 pixel line a text `size` is drawn at. Whole
/// numbers only, so glyph pixels stay square at a whole GUI scale.
pub fn mc_factor(size: f32) -> f32 {
    if size.is_finite() {
        (size / 8.0).round().max(1.0)
    } else {
        1.0
    }
}

impl Ui {
    /// Makes every `text` call draw in the game font (bold for the semi-bold
    /// weight) until it is called with `None`. The bitmap glyphs are packed
    /// into the atlas now, so the first frame does not stall on them.
    pub fn set_mc_font(&mut self, font: Option<Arc<McFont>>) {
        self.mc = font.map(|font| McState {
            font,
            glyphs: HashMap::new(),
            rng: SCRAMBLE_SEED,
        });
        let Some(chars) = self.mc.as_ref().map(|m| m.font.chars().to_vec()) else {
            return;
        };
        for c in chars {
            self.mc_glyph(c);
        }
        self.mc_glyph('\u{fffd}');
    }

    /// Sets the game font aside, or takes it back: text in between draws in the interface
    /// font. Does nothing when no game font was set.
    pub fn swap_mc_font(&mut self) {
        std::mem::swap(&mut self.mc, &mut self.parked_mc);
    }

    pub fn has_mc_font(&self) -> bool {
        self.mc.is_some()
    }

    fn mc_glyph(&mut self, c: char) -> McGlyph {
        let c = if c.is_control() { ' ' } else { c };
        if let Some(glyph) = self.mc.as_ref().and_then(|m| m.glyphs.get(&c)) {
            return *glyph;
        }
        let Some(font) = self.mc.as_ref().map(|m| Arc::clone(&m.font)) else {
            return McGlyph {
                advance: 0.0,
                ink: None,
            };
        };
        let info = font.glyph(c).unwrap_or_else(McFont::missing);
        let glyph = self.mc_pack(&info);
        if let Some(mc) = &mut self.mc {
            mc.glyphs.insert(c, glyph);
        }
        glyph
    }

    fn mc_pack(&mut self, info: &GlyphInfo) -> McGlyph {
        let ink = info.ink.as_ref().and_then(|ink| {
            let bitmap = &ink.bitmap;
            let uv = match self.pack_alpha(bitmap.w, bitmap.h, &bitmap.alpha) {
                Some(uv) => uv,
                None => {
                    self.reset_atlas();
                    self.pack_alpha(bitmap.w, bitmap.h, &bitmap.alpha)?
                }
            };
            Some(McInk {
                uv,
                w: ink.width,
                h: ink.height,
                top: ink.top,
            })
        });
        McGlyph {
            advance: info.advance,
            ink,
        }
    }

    fn mc_scramble(&mut self, c: char, advance: f32) -> char {
        let Some(mc) = self.mc.as_mut() else { return c };
        let list = mc.font.same_width(advance);
        if list.is_empty() {
            return c;
        }
        let mut x = mc.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        mc.rng = x;
        list[x as usize % list.len()]
    }

    /// Width of `text` in GUI pixels, as `mc_text` would draw it.
    pub fn mc_text_width(&mut self, text: &str, size: f32, style: TextStyle) -> f32 {
        let f = mc_factor(size);
        let extra = if style.bold { 1.0 } else { 0.0 };
        let mut width = 0.0;
        for c in text.chars() {
            width += (self.mc_glyph(c).advance + extra) * f;
        }
        width
    }

    /// Draws `text` with its line top at `y`; returns the width in GUI pixels.
    pub fn mc_text(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        size: f32,
        color: Color,
        style: TextStyle,
    ) -> f32 {
        let f = mc_factor(size);
        if style.shadow {
            let rng = self.mc.as_ref().map_or(0, |m| m.rng);
            let dark = [
                color[0] * SHADOW_SHADE,
                color[1] * SHADOW_SHADE,
                color[2] * SHADOW_SHADE,
                color[3],
            ];
            self.mc_pass(x + f, y + f, text, f, dark, style);
            if let Some(mc) = &mut self.mc {
                mc.rng = rng;
            }
        }
        self.mc_pass(x, y, text, f, color, style)
    }

    fn mc_pass(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        f: f32,
        color: Color,
        style: TextStyle,
    ) -> f32 {
        let extra = if style.bold { 1.0 } else { 0.0 };
        let mut pen = x;
        for c in text.chars() {
            let mut glyph = self.mc_glyph(c);
            if style.obfuscated && c != ' ' && glyph.advance > 0.0 {
                let other = self.mc_scramble(c, glyph.advance);
                glyph = self.mc_glyph(other);
            }
            if let Some(ink) = glyph.ink {
                self.mc_quad(pen, y, &ink, f, style.italic, color);
                if style.bold {
                    self.mc_quad(pen + f, y, &ink, f, style.italic, color);
                }
            }
            pen += (glyph.advance + extra) * f;
        }
        if style.strike {
            self.rect(x, y + STRIKE_Y * f, pen - x, f, color, 0.0);
        }
        if style.underline {
            self.rect(x - f, y + UNDERLINE_Y * f, pen - x + f, f, color, 0.0);
        }
        pen - x
    }

    fn mc_quad(&mut self, x: f32, y: f32, ink: &McInk, f: f32, italic: bool, color: Color) {
        let (w, h) = (ink.w * f, ink.h * f);
        let top = y + ink.top * f;
        let slant = if italic { f } else { 0.0 };
        let s = self.scale;
        let [u0, v0, u1, v1] = ink.uv;
        for ([px, py], u, v) in [
            ([x + slant, top], u0, v0),
            ([x + w + slant, top], u1, v0),
            ([x + w - slant, top + h], u1, v1),
            ([x - slant, top + h], u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [px * s, py * s],
                uv: [u, v],
                color,
                local: [0.0, 0.0],
                half: [0.0, 0.0],
                shape: [0.0, 1.0],
                clip: self.clip,
            });
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::Weight;
    use crate::mc_font::FilterOptions;
    use mako_assets::{Image, encode_png};

    /// Cells of 4x4 pixels: 'a' and 'b' are 2 wide, 'c' is 4 wide.
    fn font() -> Arc<McFont> {
        let (w, h) = (12u32, 4u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for (cell, fill) in [2u32, 2, 4].into_iter().enumerate() {
            for y in 0..4 {
                for x in 0..fill {
                    let at = ((y * w + cell as u32 * 4 + x) * 4) as usize;
                    rgba[at..at + 4].copy_from_slice(&[255; 4]);
                }
            }
        }
        let png = encode_png(&Image {
            width: w,
            height: h,
            rgba,
        })
        .unwrap();
        let json = br#"{"providers":[
            {"type":"space","advances":{" ":4}},
            {"type":"bitmap","file":"t:f.png","ascent":7,"height":4,"chars":["abc"]}]}"#;
        let mut read = move |path: &str| match path {
            "assets/t/font/default.json" => Some(json.to_vec()),
            "assets/t/textures/f.png" => Some(png.clone()),
            _ => None,
        };
        Arc::new(McFont::load_font("t:default", &mut read, FilterOptions::default()).unwrap())
    }

    fn ui() -> Ui {
        let mut ui = Ui::new();
        ui.begin(320, 180, 2.0);
        ui.set_mc_font(Some(font()));
        ui
    }

    const WHITE: Color = [1.0; 4];

    #[test]
    fn plain_text_is_one_quad_per_inked_glyph() {
        let mut ui = ui();
        let width = ui.mc_text(0.0, 0.0, "a c", 8.0, WHITE, TextStyle::default());
        assert_eq!(ui.quad_count(), 2, "the space draws nothing");
        // a: 2 + 1, space 4, c: 4 + 1
        assert_eq!(width, 12.0);
        assert_eq!(ui.mc_text_width("a c", 8.0, TextStyle::default()), 12.0);
    }

    #[test]
    fn bold_redraws_one_pixel_right_and_widens_each_glyph() {
        let mut ui = ui();
        let style = TextStyle {
            bold: true,
            ..TextStyle::default()
        };
        let width = ui.mc_text(0.0, 0.0, "ab", 8.0, WHITE, style);
        assert_eq!(ui.quad_count(), 4);
        assert_eq!(width, 8.0);
        let first = ui.vertices[0].pos[0];
        let redraw = ui.vertices[4].pos[0];
        assert_eq!(
            redraw - first,
            2.0,
            "one GUI pixel is two screen pixels at scale 2"
        );
    }

    #[test]
    fn italic_slants_top_right_and_bottom_left() {
        let mut ui = ui();
        let style = TextStyle {
            italic: true,
            ..TextStyle::default()
        };
        ui.mc_text(10.0, 0.0, "a", 8.0, WHITE, style);
        let v = &ui.vertices;
        assert_eq!(v[0].pos[0], 22.0, "top left moves right by one pixel");
        assert_eq!(v[3].pos[0], 18.0, "bottom left moves left by one pixel");
    }

    #[test]
    fn underline_and_strike_add_one_bar_each() {
        let mut ui = ui();
        let style = TextStyle {
            underline: true,
            strike: true,
            ..TextStyle::default()
        };
        ui.mc_text(0.0, 0.0, "a", 8.0, WHITE, style);
        assert_eq!(ui.quad_count(), 3);
    }

    #[test]
    fn shadow_is_a_dark_copy_offset_by_one() {
        let mut ui = ui();
        let style = TextStyle {
            shadow: true,
            ..TextStyle::default()
        };
        let color = [1.0, 0.5, 0.0, 1.0];
        let width = ui.mc_text(0.0, 0.0, "a", 8.0, color, style);
        assert_eq!(width, 3.0, "the shadow does not widen the text");
        assert_eq!(ui.quad_count(), 2);
        assert_eq!(ui.vertices[0].color, [0.25, 0.125, 0.0, 1.0]);
        assert_eq!(ui.vertices[4].color, color);
        assert_eq!(ui.vertices[0].pos[0] - ui.vertices[4].pos[0], 2.0);
    }

    #[test]
    fn obfuscated_text_keeps_its_width() {
        let mut ui = ui();
        let style = TextStyle {
            obfuscated: true,
            ..TextStyle::default()
        };
        for _ in 0..20 {
            let width = ui.mc_text(0.0, 0.0, "a b", 8.0, WHITE, style);
            assert_eq!(width, 3.0 + 4.0 + 3.0);
        }
    }

    #[test]
    fn missing_characters_draw_the_box() {
        let mut ui = ui();
        let width = ui.mc_text(0.0, 0.0, "z", 8.0, WHITE, TextStyle::default());
        assert_eq!(width, 6.0);
        assert_eq!(ui.quad_count(), 1);
    }

    #[test]
    fn size_picks_a_whole_multiple_of_the_font() {
        assert_eq!(mc_factor(8.0), 1.0);
        assert_eq!(mc_factor(10.0), 1.0);
        assert_eq!(mc_factor(16.0), 2.0);
        assert_eq!(mc_factor(0.0), 1.0);
        assert_eq!(mc_factor(f32::NAN), 1.0);
    }

    #[test]
    fn text_goes_through_the_game_font_once_installed() {
        let mut ui = ui();
        assert_eq!(ui.text_width("ab", 8.0, Weight::Regular), 6.0);
        assert_eq!(ui.text_width("ab", 8.0, Weight::SemiBold), 8.0);
        assert_eq!(ui.line_height(8.0), 8.0);
        assert_eq!(ui.cap_middle(10.0, 8.0, Weight::Regular), 13.5);
        ui.text(0.0, 0.0, "ab", 8.0, Weight::Regular, WHITE);
        assert_eq!(ui.quad_count(), 2);
        ui.set_mc_font(None);
        assert!(!ui.has_mc_font());
    }

    #[test]
    fn glyphs_are_packed_once() {
        let mut ui = ui();
        let before = ui.shelf_x;
        ui.mc_text(0.0, 0.0, "abcabc", 8.0, WHITE, TextStyle::default());
        assert_eq!(ui.shelf_x, before, "installing packed every glyph already");
    }

    /// `cargo test --release -p mako-render --lib text_frame_cost -- --ignored --nocapture`
    #[test]
    #[ignore = "timing only"]
    fn text_frame_cost() {
        let line = "Chunk: 12 4 -3 in 0 0 0 [Client Light: 15 (15 sky, 0 block)] abcabc";
        let frame = |ui: &mut Ui| {
            ui.begin(1920, 1080, 3.0);
            // F3 open: 40 lines measured and drawn; full chat: 100 lines.
            for row in 0..140 {
                let y = row as f32 * 9.0 % 300.0;
                let w = ui.text_width(line, 8.0, Weight::Regular);
                ui.rect(1.0, y, w, 9.0, WHITE, 0.0);
                ui.text(2.0, y, line, 8.0, Weight::Regular, WHITE);
            }
        };
        for (label, mc) in [("ttf stand-in", false), ("game font", true)] {
            let mut ui = Ui::new();
            if mc {
                ui.set_mc_font(Some(font()));
            }
            ui.begin(1920, 1080, 3.0);
            for _ in 0..50 {
                frame(&mut ui);
            }
            let start = std::time::Instant::now();
            let runs = 2000;
            for _ in 0..runs {
                frame(&mut ui);
            }
            let us = start.elapsed().as_secs_f64() * 1e6 / f64::from(runs);
            println!("{label}: {us:.1} us per frame, {} quads", ui.quad_count());
        }
    }
}
