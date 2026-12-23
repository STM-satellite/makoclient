use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use mako_assets::{
    GUI_ATLAS_HEIGHT, GUI_ATLAS_SIZE, GUI_FONT, GUI_GALACTIC, GuiSheet, SPACE_WIDTH, bold_offset,
    glyph_advance, glyph_for, glyph_widths,
};
pub use mako_assets::{Glyph, sheet_code};
use mako_render::{Color, Ui, Weight};

use mako_assets::UnicodeFont;

const CELL: u32 = 8;
const PAGE_CELL: f32 = 16.0;
const PAGE_INSET: f32 = 0.02;
const PAGE_HEIGHT: f32 = 7.99;
/// Texels kept off every edge of a sheet cell, so a quad edge that lands on a pixel centre never
/// samples the neighbouring cell (an `o` under the `_` cell showed a bar above it).
const CELL_INSET: f32 = 0.02;
const NO_SHEET_GLYPH: u8 = 255;
pub const LINE: f32 = 9.0;
const CAPS_MIDDLE: f32 = 3.5;
const FALLBACK_SIZE: f32 = 7.5;

fn galactic_code(c: char) -> u8 {
    if c.is_ascii() { c as u8 } else { b'?' }
}

static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub struct BitmapFont {
    widths: [u8; 256],
    galactic: [u8; 256],
    loaded: bool,
    unicode: Option<Arc<UnicodeFont>>,
    generation: u64,
}

fn shear(italic: bool, scale: f32) -> f32 {
    if italic { scale } else { 0.0 }
}

fn draw_cell(
    ui: &mut Ui,
    (x, y): (f32, f32),
    (w, h): (f32, f32),
    src: [f32; 4],
    color: Color,
    shear: f32,
) {
    if shear == 0.0 {
        ui.sprite(x, y, w, h, src, color);
        return;
    }
    let pos = [[shear, 0.0], [w + shear, 0.0], [w - shear, h], [-shear, h]];
    let uv = [
        [src[0], src[1]],
        [src[0] + src[2], src[1]],
        [src[0] + src[2], src[1] + src[3]],
        [src[0], src[1] + src[3]],
    ];
    ui.quad(x, y, &pos, &uv, color);
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Format {
    pub italic: bool,
    pub bold: bool,
    pub underline: bool,
    pub strike: bool,
    pub obfuscated: bool,
}

static SCRAMBLE: AtomicU32 = AtomicU32::new(0x2545_f491);
const SCRAMBLE_TRIES: usize = 64;
const SCRAMBLE_FIRST: u8 = b' ';
const SCRAMBLE_LAST: u8 = b'~';

fn next_random() -> u32 {
    let mut x = SCRAMBLE.load(Ordering::Relaxed);
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    SCRAMBLE.store(x, Ordering::Relaxed);
    x
}

fn shadow(color: Color) -> Color {
    [color[0] * 0.25, color[1] * 0.25, color[2] * 0.25, color[3]]
}

impl BitmapFont {
    fn sheet_widths(rgba: &[u8], sheet: GuiSheet) -> [u8; 256] {
        glyph_widths(|px, py| {
            rgba[(((sheet.y + py) * GUI_ATLAS_SIZE + sheet.x + px) * 4 + 3) as usize]
        })
    }

    pub fn from_atlas(rgba: &[u8]) -> Self {
        let mut widths = [4; 256];
        widths[b' ' as usize] = SPACE_WIDTH;
        let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
        if rgba.len() != (GUI_ATLAS_SIZE * GUI_ATLAS_HEIGHT * 4) as usize {
            return Self {
                widths,
                galactic: widths,
                loaded: false,
                unicode: None,
                generation,
            };
        }
        Self {
            widths: Self::sheet_widths(rgba, GUI_FONT),
            galactic: Self::sheet_widths(rgba, GUI_GALACTIC),
            loaded: true,
            unicode: None,
            generation,
        }
    }

    /// Glyph widths from a lone 128x128 `font/ascii.png`, as newer game
    /// versions ship it outside the 1.8.9 GUI atlas.
    pub fn from_sheet(sheet: &mako_assets::Image) -> Self {
        let size = CELL * 16;
        let mut font = Self::from_atlas(&[]);
        if sheet.width != size
            || sheet.height != size
            || sheet.rgba.len() != (size * size * 4) as usize
        {
            return font;
        }
        font.widths = glyph_widths(|px, py| sheet.rgba[((py * size + px) * 4 + 3) as usize]);
        font.loaded = true;
        font
    }

    pub fn galactic_width(&self, text: &str) -> f32 {
        text.chars()
            .map(|c| f32::from(self.galactic[usize::from(galactic_code(c))]) + 1.0)
            .sum()
    }

    pub fn draw_galactic(&self, ui: &mut Ui, x: f32, y: f32, text: &str, color: Color) {
        if !self.loaded {
            return;
        }
        let mut pen = x;
        for c in text.chars() {
            let code = galactic_code(c);
            if code != b' ' {
                let src = [
                    (GUI_GALACTIC.x + u32::from(code % 16) * CELL) as f32,
                    (GUI_GALACTIC.y + u32::from(code / 16) * CELL) as f32,
                    CELL as f32,
                    CELL as f32,
                ];
                ui.sprite(pen, y, CELL as f32, CELL as f32, src, color);
            }
            pen += f32::from(self.galactic[usize::from(code)]) + 1.0;
        }
    }
    pub fn with_unicode(mut self, unicode: Option<UnicodeFont>) -> Self {
        self.unicode = unicode.map(Arc::new);
        self.generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
        self
    }

    pub fn generation(&self) -> u64 {
        let forced = self.unicode.as_ref().is_some_and(|u| u.forced());
        (self.generation << 1) | u64::from(forced)
    }

    pub fn set_unicode_forced(&self, forced: bool) {
        if let Some(unicode) = &self.unicode {
            unicode.set_forced(forced);
        }
    }

    pub fn has_atlas(&self) -> bool {
        self.loaded
    }

    pub fn glyph(&self, c: char) -> Glyph {
        glyph_for(c, self.unicode.as_deref())
    }

    pub fn unicode(&self) -> Option<&Arc<UnicodeFont>> {
        self.unicode.as_ref()
    }

    fn styled_advance(&self, glyph: Glyph, bold: bool) -> f32 {
        glyph_advance(glyph, &self.widths, self.unicode.as_deref(), bold)
    }

    fn scrambled(&self, code: u8) -> u8 {
        let width = self.widths[usize::from(code)];
        for _ in 0..SCRAMBLE_TRIES {
            let span = u32::from(SCRAMBLE_LAST - SCRAMBLE_FIRST) + 1;
            let pick = SCRAMBLE_FIRST + (next_random() % span) as u8;
            if self.widths[usize::from(pick)] == width {
                return pick;
            }
        }
        code
    }

    pub fn width(&self, text: &str) -> f32 {
        text.chars().map(|c| self.char_advance(c)).sum()
    }

    pub fn width_styled(&self, text: &str, bold: bool) -> f32 {
        text.chars()
            .map(|c| self.char_advance_styled(c, bold))
            .sum()
    }

    pub fn glyph_positions<'a>(
        &'a self,
        text: &'a str,
    ) -> impl Iterator<Item = (u8, f32)> + Clone + 'a {
        self.glyph_positions_styled(text, Format::default())
    }

    pub fn label_char(&self, c: char, format: Format) -> (u8, f32, Option<f32>) {
        let glyph = self.glyph(c);
        let advance = self.styled_advance(glyph, format.bold);
        let code = match glyph {
            Glyph::Space => b' ',
            Glyph::Sheet(code) if format.obfuscated => self.scrambled(code),
            Glyph::Sheet(code) => code,
            Glyph::Page(_) | Glyph::Empty => NO_SHEET_GLYPH,
        };
        let echo = (format.bold && code != b' ').then(|| bold_offset(glyph));
        (code, advance, echo)
    }

    pub fn glyph_positions_styled<'a>(
        &'a self,
        text: &'a str,
        format: Format,
    ) -> impl Iterator<Item = (u8, f32)> + Clone + 'a {
        text.chars()
            .scan(0.0f32, move |pen, c| {
                let x = *pen;
                let (code, advance, echo) = self.label_char(c, format);
                *pen += advance;
                let echo = echo.map(|dx| (code, x + dx));
                Some([Some((code, x)), echo])
            })
            .flatten()
            .flatten()
    }

    pub fn char_advance(&self, c: char) -> f32 {
        self.styled_advance(self.glyph(c), false)
    }

    pub fn char_advance_styled(&self, c: char, bold: bool) -> f32 {
        self.styled_advance(self.glyph(c), bold)
    }

    fn draw_page_glyph(
        &self,
        ui: &mut Ui,
        (x, y): (f32, f32),
        point: u16,
        color: Color,
        scale: f32,
        italic: bool,
    ) {
        let Some(unicode) = &self.unicode else {
            return;
        };
        let key = (u64::from(unicode.id()) << 32) | u64::from(point);
        let Some(origin) = ui.glyph_cell(key, || unicode.cell(point)) else {
            return;
        };
        let sizes = unicode.sizes();
        let ink = sizes.ink_width(point) as f32 - PAGE_INSET;
        let src = [
            origin[0] + sizes.start(point) as f32,
            origin[1],
            ink,
            PAGE_CELL - 0.02,
        ];
        // A glyph pixel is 1.5 screen pixels at GUI scale 3, so every second edge sits on a pixel centre; the tiny
        // offset gives those centres to the earlier glyph pixel, as the real client does for most glyphs.
        draw_cell(
            ui,
            (x, y + 0.002),
            (ink / 2.0 * scale, PAGE_HEIGHT * scale),
            src,
            color,
            shear(italic, scale),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn glyphs(
        &self,
        ui: &mut Ui,
        (x, y): (f32, f32),
        text: &str,
        color: Color,
        scale: f32,
        format: Format,
        shadow_pass: bool,
    ) -> f32 {
        if !self.loaded {
            let size = FALLBACK_SIZE * scale;
            let top = y + CAPS_MIDDLE * scale - ui.cap_middle(0.0, size, Weight::Regular);
            return ui.text(x, top, text, size, Weight::Regular, color);
        }
        let mut pen = x;
        for c in text.chars() {
            let glyph = match self.glyph(c) {
                Glyph::Sheet(code) if format.obfuscated => Glyph::Sheet(self.scrambled(code)),
                glyph => glyph,
            };
            let passes = if format.bold { 2 } else { 1 };
            for pass in 0..passes {
                let at = pen + pass as f32 * bold_offset(glyph) * scale;
                match glyph {
                    Glyph::Sheet(code) => {
                        let src = [
                            (GUI_FONT.x + u32::from(code % 16) * CELL) as f32 + CELL_INSET,
                            (GUI_FONT.y + u32::from(code / 16) * CELL) as f32 + CELL_INSET,
                            CELL as f32 - 2.0 * CELL_INSET,
                            CELL as f32 - 2.0 * CELL_INSET,
                        ];
                        let size = (CELL as f32 * scale, CELL as f32 * scale);
                        draw_cell(ui, (at, y), size, src, color, shear(format.italic, scale));
                    }
                    // The real client draws no shadow behind glyphs from the unicode pages.
                    Glyph::Page(_) if shadow_pass => {}
                    Glyph::Page(point) => {
                        self.draw_page_glyph(ui, (at, y), point, color, scale, format.italic)
                    }
                    Glyph::Space | Glyph::Empty => {}
                }
            }
            pen += self.styled_advance(glyph, format.bold) * scale;
        }
        if format.strike {
            ui.rect(x, y + 3.0 * scale, pen - x, scale, color, 0.0);
        }
        if format.underline {
            ui.rect(
                x - scale,
                y + 8.0 * scale,
                pen - x + scale,
                scale,
                color,
                0.0,
            );
        }
        pen - x
    }

    pub fn draw(&self, ui: &mut Ui, x: f32, y: f32, text: &str, color: Color) -> f32 {
        self.draw_scaled(ui, (x, y), text, color, 1.0, true)
    }

    pub fn rendered_width(&self, ui: &mut Ui, text: &str) -> f32 {
        if self.loaded {
            self.width(text)
        } else {
            ui.text_width(text, FALLBACK_SIZE, Weight::Regular)
        }
    }

    pub fn draw_scaled(
        &self,
        ui: &mut Ui,
        origin: (f32, f32),
        text: &str,
        color: Color,
        scale: f32,
        with_shadow: bool,
    ) -> f32 {
        self.draw_styled(
            ui,
            origin,
            text,
            color,
            scale,
            with_shadow,
            Format::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_styled(
        &self,
        ui: &mut Ui,
        (x, y): (f32, f32),
        text: &str,
        color: Color,
        scale: f32,
        with_shadow: bool,
        format: Format,
    ) -> f32 {
        if with_shadow {
            self.glyphs(
                ui,
                (x + scale, y + scale),
                text,
                shadow(color),
                scale,
                format,
                true,
            );
        }
        self.glyphs(ui, (x, y), text, color, scale, format, false)
    }

    pub fn draw_flat(&self, ui: &mut Ui, x: f32, y: f32, text: &str, color: Color) -> f32 {
        self.glyphs(ui, (x, y), text, color, 1.0, Format::default(), false)
    }

    pub fn draw_centered(&self, ui: &mut Ui, cx: f32, y: f32, text: &str, color: Color) {
        let w = self.rendered_width(ui, text);
        self.draw(ui, (cx - w / 2.0).round(), y, text, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_assets::{GLYPH_COUNT, GlyphSizes, Image};
    use mako_assets::{SHEET_HIGH, SHEET_LEAD};

    fn atlas_with_glyph(code: u8, columns: u32) -> Vec<u8> {
        let mut rgba = vec![0u8; (GUI_ATLAS_SIZE * GUI_ATLAS_HEIGHT * 4) as usize];
        let (cx, cy) = (u32::from(code % 16), u32::from(code / 16));
        for x in 0..columns {
            let px = GUI_FONT.x + cx * CELL + x;
            let py = GUI_FONT.y + cy * CELL + 3;
            rgba[((py * GUI_ATLAS_SIZE + px) * 4 + 3) as usize] = 255;
        }
        rgba
    }

    fn unicode_font(entries: &[(u16, u8)]) -> UnicodeFont {
        let mut bytes = vec![0u8; GLYPH_COUNT];
        for &(point, value) in entries {
            bytes[usize::from(point)] = value;
        }
        UnicodeFont::new(GlyphSizes::parse(&bytes).unwrap(), |_| {
            Some(Image {
                width: 256,
                height: 256,
                rgba: vec![255; 256 * 256 * 4],
            })
        })
    }

    #[test]
    fn sheet_glyph_uvs_stay_inside_their_cell() {
        let font = BitmapFont::from_atlas(&atlas_with_glyph(b'o', 5));
        let mut ui = Ui::new();
        font.draw_flat(&mut ui, 3.5, 7.25, "o", [1.0; 4]);
        let (gw, gh) = (GUI_ATLAS_SIZE as f32, GUI_ATLAS_HEIGHT as f32);
        let top = (GUI_FONT.y + u32::from(b'o' / 16) * CELL) as f32 / gh;
        let left = (GUI_FONT.x + u32::from(b'o' % 16) * CELL) as f32 / gw;
        let a = ui.vertex_uv(0).unwrap();
        let c = ui.vertex_uv(2).unwrap();
        assert!(a[1] > top && c[1] < top + CELL as f32 / gh);
        assert!(a[0] > left && c[0] < left + CELL as f32 / gw);
    }

    #[test]
    fn widths_come_from_glyph_pixels() {
        let font = BitmapFont::from_atlas(&atlas_with_glyph(b'i', 1));
        assert_eq!(font.width("i"), 2.0);
        assert_eq!(font.width(" "), 4.0);
        assert_eq!(font.width("ii i"), 2.0 + 2.0 + 4.0 + 2.0);
        assert_eq!(font.width("中"), font.width("?"));
    }

    #[test]
    fn glyph_positions_follow_advances() {
        let font = BitmapFont::from_atlas(&atlas_with_glyph(b'i', 1));
        let placed: Vec<_> = font.glyph_positions("i 中").collect();
        assert_eq!(placed, vec![(b'i', 0.0), (b' ', 2.0), (b'?', 6.0)]);
    }

    #[test]
    fn bad_atlas_falls_back_to_narrow_cells() {
        let font = BitmapFont::from_atlas(&[]);
        assert_eq!(font.width("ab"), 10.0);
    }

    #[test]
    fn degree_sign_uses_the_font_sheet_glyph() {
        let font = BitmapFont::from_atlas(&atlas_with_glyph(248, 3));
        assert_eq!(font.char_advance('°'), 4.0);
        assert_eq!(font.glyph_positions("°").next(), Some((248, 0.0)));
    }

    #[test]
    fn latin_letters_use_their_sheet_cells() {
        assert_eq!(sheet_code('A'), Some(b'A'));
        assert_eq!(sheet_code('é'), Some(130));
        assert_eq!(sheet_code('ß'), Some(11));
        assert_eq!(sheet_code('À'), Some(0));
        assert_eq!(sheet_code('°'), Some(248));
        assert_eq!(sheet_code('Ж'), None);
        assert_eq!(sheet_code('♥'), None);
        assert_eq!(sheet_code('\0'), None);
    }

    #[test]
    fn sheet_cells_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for c in SHEET_LEAD.iter().chain(&SHEET_HIGH).filter(|c| **c != '\0') {
            assert!(seen.insert(*c), "{c}");
        }
    }

    #[test]
    fn unicode_glyphs_use_the_glyph_size_table() {
        let font = BitmapFont::from_atlas(&atlas_with_glyph(b'i', 1))
            .with_unicode(Some(unicode_font(&[(0x0416, 0x0f), (0x4e2d, 0x1f)])));
        assert_eq!(font.glyph('Ж'), Glyph::Page(0x0416));
        assert_eq!(font.char_advance('Ж'), 9.0);
        assert_eq!(font.char_advance('中'), 8.5);
        assert_eq!(font.char_advance('i'), 2.0);
        assert_eq!(font.width("iЖ中"), 2.0 + 9.0 + 8.5);
    }

    #[test]
    fn blank_unicode_entries_take_no_room() {
        let font = BitmapFont::from_atlas(&atlas_with_glyph(b'i', 1))
            .with_unicode(Some(unicode_font(&[])));
        assert_eq!(font.glyph('Ж'), Glyph::Empty);
        assert_eq!(font.width("iЖi"), 4.0);
    }

    #[test]
    fn mixed_strings_add_sheet_and_page_advances() {
        let font = BitmapFont::from_atlas(&atlas_with_glyph(b'i', 1))
            .with_unicode(Some(unicode_font(&[(0x0416, 0x07), (0x2665, 0x07)])));
        assert_eq!(
            font.width("i Ж ♥ é"),
            2.0 + 4.0 + 5.0 + 4.0 + 5.0 + 4.0 + 1.0
        );
    }

    #[test]
    fn forcing_unicode_moves_ascii_to_the_pages() {
        let font = BitmapFont::from_atlas(&atlas_with_glyph(b'i', 1))
            .with_unicode(Some(unicode_font(&[(0x0069, 0x03), (0x0020, 0x0f)])));
        assert_eq!(font.glyph('i'), Glyph::Sheet(b'i'));
        font.set_unicode_forced(true);
        assert_eq!(font.glyph('i'), Glyph::Page(0x0069));
        assert_eq!(font.char_advance('i'), 3.0);
        assert_eq!(font.glyph(' '), Glyph::Space);
        assert_eq!(font.char_advance(' '), 4.0);
        font.set_unicode_forced(false);
        assert_eq!(font.glyph('i'), Glyph::Sheet(b'i'));
    }

    #[test]
    fn clones_share_the_forced_flag() {
        let font = BitmapFont::from_atlas(&atlas_with_glyph(b'i', 1))
            .with_unicode(Some(unicode_font(&[(0x0069, 0x03)])));
        let copy = font.clone();
        font.set_unicode_forced(true);
        assert_eq!(copy.glyph('i'), Glyph::Page(0x0069));
    }

    #[test]
    fn without_pages_unknown_characters_stay_question_marks() {
        let font = BitmapFont::from_atlas(&atlas_with_glyph(b'i', 1));
        font.set_unicode_forced(true);
        assert_eq!(font.glyph('Ж'), Glyph::Sheet(b'?'));
        assert_eq!(font.glyph('😀'), Glyph::Sheet(b'?'));
    }

    #[test]
    fn characters_outside_the_basic_plane_draw_nothing() {
        let font = BitmapFont::from_atlas(&atlas_with_glyph(b'i', 1))
            .with_unicode(Some(unicode_font(&[(0x0041, 0x0f)])));
        assert_eq!(font.glyph('😀'), Glyph::Empty);
        assert_eq!(font.width("i😀i"), font.width("ii"));
    }

    #[test]
    fn fallback_capitals_sit_where_the_minecraft_capitals_do() {
        let font = BitmapFont::from_atlas(&[]);
        for gui_scale in [1.0, 2.0, 3.0, 4.0] {
            for text_scale in [1.0, 2.0] {
                let mut ui = Ui::new();
                ui.begin(640, 480, gui_scale);
                font.draw_scaled(&mut ui, (10.0, 20.0), "H", [1.0; 4], text_scale, false);
                let [_, y, _, h] = ui.extent_since(0).unwrap();
                let off = (y + h / 2.0 - (20.0 + CAPS_MIDDLE * text_scale)) * gui_scale;
                assert!(off.abs() <= 1.0, "{off} px at {gui_scale}x{text_scale}");
            }
        }
    }

    #[test]
    fn italic_shears_one_pixel_per_scale_step() {
        assert_eq!(shear(false, 2.0), 0.0);
        assert_eq!(shear(true, 1.0), 1.0);
        assert_eq!(shear(true, 3.0), 3.0);
    }

    #[test]
    fn bold_advances_one_pixel_more_per_glyph() {
        let font = BitmapFont::from_atlas(&atlas_with_glyph(b'i', 1));
        assert_eq!(font.width("ii"), 4.0);
        assert_eq!(font.width_styled("ii", true), 6.0);
        assert_eq!(font.width_styled(" ", true), font.width(" ") + 1.0);
        let bold = Format {
            bold: true,
            ..Format::default()
        };
        let positions: Vec<(u8, f32)> = font.glyph_positions_styled("i", bold).collect();
        assert_eq!(positions, [(b'i', 0.0), (b'i', 1.0)]);
    }

    #[test]
    fn obfuscated_glyphs_keep_their_width() {
        let font = BitmapFont::from_atlas(&atlas_with_glyph(b'i', 1));
        let format = Format {
            obfuscated: true,
            ..Format::default()
        };
        for _ in 0..50 {
            let code = font.glyph_positions_styled("i", format).next().unwrap().0;
            assert_eq!(
                font.widths[usize::from(code)],
                font.widths[usize::from(b'i')]
            );
        }
    }
}
