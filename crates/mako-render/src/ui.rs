use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::deferred::Deferred;
use crate::frame_arena::{ArenaSlice, FrameArena};
use crate::frame_uniforms::{FrameUniforms, Slot, slot_binding};
use crate::quad_indices::{QUAD_WINDING, QuadIndices};
use crate::queue_gate::GatedQueue;

const ATLAS_SIZE: u32 = 1024;
const GUI_WIDTH: u32 = mako_assets::GUI_ATLAS_SIZE;
const GUI_HEIGHT: u32 = mako_assets::GUI_ATLAS_HEIGHT;
/// Rows `set_gui` copies, as (first row, count). The glyph and skull rows between them are
/// filled while the game runs.
const GUI_UPLOADS: [(u32, u32); 2] = [
    (0, mako_assets::GUI_GLYPH_TOP),
    (
        mako_assets::GUI_ICONS_EXTRA_TOP,
        mako_assets::GUI_ICONS_EXTRA_HEIGHT,
    ),
];
/// The size of the pictures callers hand in (server favicons); they are stored at twice that, see `ICON_CELL`.
pub const ICON_SIZE: u32 = 64;
/// One slot of the icon texture. 128 keeps a 128x128 picture (the unknown server and pack icons) sharp, as the real
/// client draws its texture at full resolution; a 64x64 picture is doubled, which samples the same texels.
const ICON_CELL: u32 = 128;
const ICON_COLS: u32 = 8;
const ICON_ROWS: u32 = 14;
pub const ICON_SLOTS: u16 = (ICON_COLS * ICON_ROWS) as u16;
const CAPE_FACE: (u32, u32) = crate::entities::HD_CAPE_FRONT;
const CAPE_SLOTS: u32 = crate::entities::HD_CAPES as u32;
const GLINT_SIZE: u32 = mako_assets::GLINT_SIZE;
const ICON_SHEET: (u32, u32) = (ICON_COLS * ICON_CELL, ICON_ROWS * ICON_CELL);
const GLYPH_PADDING: u32 = 1;
const GLYPH_COLUMNS: u32 = GUI_WIDTH / mako_assets::GLYPH_CELL;
const GLYPH_SLOTS: u32 = GLYPH_COLUMNS * mako_assets::GUI_GLYPH_ROWS;
const MAX_TEXT_PX: f32 = 256.0;
const INITIAL_UI_QUADS: u32 = 4096;
const REGULAR_TTF: &[u8] = include_bytes!("../assets/fonts/Poppins-Regular.ttf");
const SEMIBOLD_TTF: &[u8] = include_bytes!("../assets/fonts/Poppins-SemiBold.ttf");
const BRAND_TTF: &[u8] = include_bytes!("../assets/fonts/Tektur-SemiBold.ttf");

mod mc_text;
pub use mc_text::{TextStyle, mc_factor};

pub type Color = [f32; 4];

const VANILLA_GLINT_TINT: Color = [0.5, 0.25, 0.8, 1.0];
/// The whole theme image as a `[u0, v0, u1, v1]` region.
pub const FULL_REGION: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const NO_CLIP: [f32; 4] = [f32::MIN, f32::MIN, f32::MAX, f32::MAX];

pub const fn rgb(hex: u32) -> Color {
    rgba(hex, 1.0)
}

pub const fn rgba(hex: u32, alpha: f32) -> Color {
    [
        ((hex >> 16) & 0xff) as f32 / 255.0,
        ((hex >> 8) & 0xff) as f32 / 255.0,
        (hex & 0xff) as f32 / 255.0,
        alpha,
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    SemiBold,
    Brand,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct UiVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: Color,
    local: [f32; 2],
    half: [f32; 2],
    shape: [f32; 2],
    clip: [f32; 4],
}

#[derive(Debug, Clone, Copy)]
struct Glyph {
    uv: [f32; 4],
    width: f32,
    height: f32,
    xmin: f32,
    ymin: f32,
    advance: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    weight: Weight,
    px: u16,
    ch: char,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Dirty {
    min_y: u32,
    max_y: u32,
}

pub const LINE_HEIGHT: f32 = 1.5;
const CAP_HEIGHT: f32 = 0.7;

pub struct Ui {
    regular: fontdue::Font,
    semibold: fontdue::Font,
    brand: fontdue::Font,
    glyphs: HashMap<GlyphKey, Option<Glyph>>,
    atlas: Vec<u8>,
    shelf_x: u32,
    shelf_y: u32,
    shelf_h: u32,
    dirty: Option<Dirty>,
    vertices: Vec<UiVertex>,
    model_split: Option<u32>,
    blur_split: Option<u32>,
    invert: std::ops::Range<u32>,
    scale: f32,
    width: f32,
    height: f32,
    clip: [f32; 4],
    icon_nudge: f32,
    glint_time: f32,
    glint_tint: Color,
    /// The 1.21.11 item glint's clock and Glint Strength.
    item_glint: (crate::v774::GlintClock, f32),
    cells: HashMap<u64, u32>,
    cells_full: bool,
    cell_uploads: Vec<(u32, Box<[u8; mako_assets::GLYPH_CELL_BYTES]>)>,
    blurs: bool,
    mc: Option<mc_text::McState>,
    /// The game font while it is set aside, see `swap_mc_font`.
    parked_mc: Option<mc_text::McState>,
    /// Where each baked particle shape sits in the glyph atlas, small and large; baked on first use.
    particles: [[Option<[f32; 4]>; 2]; PARTICLE_SHAPES],
    /// Glyph atlas rectangles of `mask_icon` pictures, by picture address and pixel size.
    masks: HashMap<(usize, u32), [f32; 4]>,
}

impl Ui {
    pub fn new() -> Self {
        let settings = fontdue::FontSettings::default();
        let load = |bytes| match fontdue::Font::from_bytes(bytes, settings) {
            Ok(font) => font,
            Err(error) => panic!("bundled UI font is invalid: {error}"),
        };
        Self {
            regular: load(REGULAR_TTF),
            semibold: load(SEMIBOLD_TTF),
            brand: load(BRAND_TTF),
            glyphs: HashMap::new(),
            atlas: vec![0; (ATLAS_SIZE * ATLAS_SIZE) as usize],
            shelf_x: GLYPH_PADDING,
            shelf_y: GLYPH_PADDING,
            shelf_h: 0,
            dirty: None,
            vertices: Vec::new(),
            model_split: None,
            blur_split: None,
            invert: 0..0,
            scale: 1.0,
            width: 1.0,
            height: 1.0,
            clip: NO_CLIP,
            icon_nudge: 0.0,
            glint_time: 0.0,
            glint_tint: VANILLA_GLINT_TINT,
            item_glint: (crate::v774::GlintClock::new(0.0, 0.5), 0.75),
            cells: HashMap::new(),
            cells_full: false,
            cell_uploads: Vec::new(),
            blurs: false,
            mc: None,
            parked_mc: None,
            particles: [[None; 2]; PARTICLE_SHAPES],
            masks: HashMap::new(),
        }
    }

    pub fn set_glint_tint(&mut self, tint: [f32; 3]) {
        self.glint_tint = if tint.iter().all(|c| c.is_finite()) {
            [tint[0], tint[1], tint[2], 1.0]
        } else {
            VANILLA_GLINT_TINT
        };
    }

    /// The moment and the Glint Strength of the 1.21.11 item glint ([`Self::glint_icon`]).
    pub fn set_item_glint(&mut self, clock: crate::v774::GlintClock, strength: f32) {
        self.item_glint = (clock, strength);
    }

    pub fn set_glint_time(&mut self, seconds: f32) {
        self.glint_time = if seconds.is_finite() { seconds } else { 0.0 };
    }

    pub fn begin(&mut self, width_px: u32, height_px: u32, scale: f32) {
        self.vertices.clear();
        self.blurs = false;
        self.model_split = None;
        self.blur_split = None;
        self.invert = 0..0;
        self.clip = NO_CLIP;
        self.icon_nudge = 0.0;
        if self.cells_full {
            self.cells_full = false;
            self.cells.clear();
        }
        self.scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        self.width = width_px.max(1) as f32;
        self.height = height_px.max(1) as f32;
    }

    pub fn has_blur(&self) -> bool {
        self.blurs
    }

    pub fn size(&self) -> (f32, f32) {
        (self.width / self.scale, self.height / self.scale)
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn set_scale(&mut self, scale: f32) {
        if scale.is_finite() && scale > 0.0 {
            self.scale = scale;
        }
    }

    /// Moves where `icon` samples by this many texels until the next `begin`. A 64 texel icon
    /// drawn 32 pixels wide puts every pixel centre between two texels, and each column of slots
    /// would round its own way.
    pub fn set_icon_nudge(&mut self, texels: f32) {
        self.icon_nudge = texels;
    }

    pub fn set_clip(&mut self, rect: Option<(f32, f32, f32, f32)>) {
        let s = self.scale;
        self.clip = match rect {
            Some((x, y, w, h)) => [x * s, y * s, (x + w) * s, (y + h) * s],
            None => NO_CLIP,
        };
    }

    /// Clips to `rect` inside the clip already set, and gives that one back for `restore_clip`.
    pub fn narrow_clip(&mut self, (x, y, w, h): (f32, f32, f32, f32)) -> [f32; 4] {
        let old = self.clip;
        let s = self.scale;
        self.clip = [
            old[0].max(x * s),
            old[1].max(y * s),
            old[2].min((x + w) * s),
            old[3].min((y + h) * s),
        ];
        old
    }

    pub fn restore_clip(&mut self, clip: [f32; 4]) {
        self.clip = clip;
    }

    pub fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: Color) {
        let s = self.scale;
        let (ax, ay, bx, by) = (from.0 * s, from.1 * s, to.0 * s, to.1 * s);
        let (dx, dy) = (bx - ax, by - ay);
        let length = (dx * dx + dy * dy).sqrt();
        if width <= 0.0 || color[3] <= 0.0 || !length.is_finite() {
            return;
        }
        let (ux, uy) = if length > 0.0 {
            (dx / length, dy / length)
        } else {
            (1.0, 0.0)
        };
        let radius = width * s / 2.0;
        let half = [length / 2.0 + radius, radius];
        let pad = 1.0;
        let center = ((ax + bx) / 2.0, (ay + by) / 2.0);
        for (lx, ly) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let local = [lx * (half[0] + pad), ly * (half[1] + pad)];
            self.vertices.push(UiVertex {
                pos: [
                    center.0 + local[0] * ux - local[1] * uy,
                    center.1 + local[0] * uy + local[1] * ux,
                ],
                uv: [0.0, 0.0],
                color,
                local,
                half,
                shape: [radius, 0.0],
                clip: self.clip,
            });
        }
    }

    /// A straight line with flat ends, from `from` to `to` exactly (no round caps), `width` wide.
    pub fn flat_line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: Color) {
        let s = self.scale;
        let (ax, ay, bx, by) = (from.0 * s, from.1 * s, to.0 * s, to.1 * s);
        let (dx, dy) = (bx - ax, by - ay);
        let length = (dx * dx + dy * dy).sqrt();
        if width <= 0.0 || color[3] <= 0.0 || !length.is_finite() || length <= 0.0 {
            return;
        }
        let (ux, uy) = (dx / length, dy / length);
        let half = [length / 2.0, width * s / 2.0];
        let pad = 1.0;
        let center = ((ax + bx) / 2.0, (ay + by) / 2.0);
        for (lx, ly) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let local = [lx * (half[0] + pad), ly * (half[1] + pad)];
            self.vertices.push(UiVertex {
                pos: [
                    center.0 + local[0] * ux - local[1] * uy,
                    center.1 + local[0] * uy + local[1] * ux,
                ],
                uv: [0.0, 0.0],
                color,
                local,
                half,
                shape: [0.0, 0.0],
                clip: self.clip,
            });
        }
    }

    pub fn quad_count(&self) -> usize {
        self.vertices.len() / 4
    }

    pub fn index_count(&self) -> u32 {
        (self.quad_count() * 6) as u32
    }

    /// Drops everything drawn so far this frame, for a screen that replaces what is under it.
    pub fn discard(&mut self) {
        self.vertices.clear();
        self.blurs = false;
        self.model_split = None;
        self.blur_split = None;
        self.invert = 0..0;
    }

    pub fn begin_invert(&mut self) {
        let at = self.index_count();
        self.invert = at..at;
    }

    pub fn end_invert(&mut self) {
        self.invert.end = self.index_count();
    }

    /// The indices blended with what is behind them.
    pub fn inverted(&self) -> std::ops::Range<u32> {
        self.invert.clone()
    }

    pub fn split_for_models(&mut self) {
        self.model_split = Some(self.index_count());
    }

    /// Everything drawn before this call is part of the scene the full screen background blur
    /// blurs (the HUD under a menu); everything after it is drawn sharp on top of the blur.
    pub fn split_for_blur(&mut self) {
        self.blur_split = Some(self.index_count());
    }

    /// Whether something already marked where the part under the blur ends.
    pub fn has_blur_split(&self) -> bool {
        self.blur_split.is_some()
    }

    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    /// The box (x, y, width, height in GUI units) around the vertices from `start` on, for tests
    /// and layout checks.
    pub fn extent_since(&self, start: usize) -> Option<[f32; 4]> {
        let mut it = self.vertices.iter().skip(start);
        let first = it.next()?;
        let (mut x0, mut y0, mut x1, mut y1) =
            (first.pos[0], first.pos[1], first.pos[0], first.pos[1]);
        for v in it {
            x0 = x0.min(v.pos[0]);
            y0 = y0.min(v.pos[1]);
            x1 = x1.max(v.pos[0]);
            y1 = y1.max(v.pos[1]);
        }
        let s = self.scale;
        Some([x0 / s, y0 / s, (x1 - x0) / s, (y1 - y0) / s])
    }

    /// The texture coordinates of one vertex, for tests.
    pub fn vertex_uv(&self, index: usize) -> Option<[f32; 2]> {
        self.vertices.get(index).map(|v| v.uv)
    }

    /// The colour of one vertex.
    pub fn vertex_color(&self, index: usize) -> Option<Color> {
        self.vertices.get(index).map(|v| v.color)
    }

    pub fn scale_since(&mut self, start: usize, center: (f32, f32), factor: (f32, f32)) {
        let s = self.scale;
        let (cx, cy) = (center.0 * s, center.1 * s);
        for vertex in self.vertices.iter_mut().skip(start) {
            vertex.pos[0] = cx + (vertex.pos[0] - cx) * factor.0;
            vertex.pos[1] = cy + (vertex.pos[1] - cy) * factor.1;
        }
    }

    pub fn fade_since(&mut self, start: usize, opacity: f32) {
        let opacity = opacity.clamp(0.0, 1.0);
        for vertex in self.vertices.iter_mut().skip(start) {
            vertex.color[3] *= opacity;
        }
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color, radius: f32) {
        self.rounded(x, y, w, h, color, radius, 0.0);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stroke(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
        radius: f32,
        width: f32,
    ) {
        if width > 0.0 {
            self.rounded(x, y, w, h, color, radius, width);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rounded(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color, radius: f32, stroke: f32) {
        self.rounded_shape(x, y, w, h, [color; 4], radius, stroke);
    }

    pub fn gradient_rect(
        &mut self,
        (x, y, w, h): (f32, f32, f32, f32),
        (from, to): (Color, Color),
        radius: f32,
    ) {
        self.rounded_shape(x, y, w, h, [from, from, to, to], radius, 0.0);
    }

    #[allow(clippy::too_many_arguments)]
    fn rounded_shape(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        colors: [Color; 4],
        radius: f32,
        stroke: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || colors.iter().all(|color| color[3] <= 0.0) {
            return;
        }
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let half = [w / 2.0, h / 2.0];
        let radius = (radius * s).clamp(0.0, half[0].min(half[1]));
        let pad = 1.0;
        let corners = [
            (x - pad, y - pad),
            (x + w + pad, y - pad),
            (x + w + pad, y + h + pad),
            (x - pad, y + h + pad),
        ];
        let center = (x + half[0], y + half[1]);
        for ((px, py), color) in corners.into_iter().zip(colors) {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [0.0, 0.0],
                color,
                local: [px - center.0, py - center.1],
                half,
                shape: [radius, -stroke * s],
                clip: self.clip,
            });
        }
    }

    /// A rounded rectangle whose edge fades out over `feather` past its bounds: a soft shadow or glow.
    #[allow(clippy::too_many_arguments)]
    pub fn soft_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
        radius: f32,
        feather: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || color[3] <= 0.0 || !feather.is_finite() || feather < 0.0 {
            return;
        }
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let half = [w / 2.0, h / 2.0];
        let radius = (radius * s).clamp(0.0, half[0].min(half[1]));
        let feather = (feather * s).max(1.0);
        let center = (x + half[0], y + half[1]);
        for (lx, ly) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let local = [lx * (half[0] + feather), ly * (half[1] + feather)];
            self.vertices.push(UiVertex {
                pos: [center.0 + local[0], center.1 + local[1]],
                // The feather rides in `uv`, which a plain shape does not use.
                uv: [feather, 0.0],
                color,
                local,
                half,
                shape: [radius, 8.0],
                clip: self.clip,
            });
        }
    }

    pub fn blur_rect(&mut self, x: f32, y: f32, w: f32, h: f32, tint: Color, radius: f32) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        self.blurs = true;
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let half = [w / 2.0, h / 2.0];
        let radius = (radius * s).clamp(0.0, half[0].min(half[1]));
        let pad = 1.0;
        let center = (x + half[0], y + half[1]);
        for (px, py) in [
            (x - pad, y - pad),
            (x + w + pad, y - pad),
            (x + w + pad, y + h + pad),
            (x - pad, y + h + pad),
        ] {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [0.0, 0.0],
                color: tint,
                local: [px - center.0, py - center.1],
                half,
                shape: [radius, 3.0],
                clip: self.clip,
            });
        }
    }

    pub fn image(&mut self, x: f32, y: f32, w: f32, h: f32, aspect: f32, tint: Color) {
        self.rounded_image(x, y, w, h, aspect, tint, 0.0);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn rounded_image(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        aspect: f32,
        tint: Color,
        radius: f32,
    ) {
        self.rounded_image_region(x, y, w, h, aspect, FULL_REGION, tint, radius);
    }

    /// Part of the theme image: `region` is `[u0, v0, u1, v1]` of the texture, `aspect` that part's width over
    /// height. The part covers the rectangle (cropped in the middle, never stretched).
    #[allow(clippy::too_many_arguments)]
    pub fn rounded_image_region(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        aspect: f32,
        region: [f32; 4],
        tint: Color,
        radius: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.0 {
            return;
        }
        let (u_half, v_half) = cover(w / h, aspect);
        let [ru0, rv0, ru1, rv1] = region;
        let along = |from: f32, to: f32, t: f32| from + (to - from) * t;
        let (u0, u1, v0, v1) = (
            along(ru0, ru1, 0.5 - u_half),
            along(ru0, ru1, 0.5 + u_half),
            along(rv0, rv1, 0.5 - v_half),
            along(rv0, rv1, 0.5 + v_half),
        );
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let half = [w / 2.0, h / 2.0];
        let radius = (radius * s).clamp(0.0, half[0].min(half[1]));
        let center = (x + half[0], y + half[1]);
        for (px, py, u, v) in [
            (x, y, u0, v0),
            (x + w, y, u1, v0),
            (x + w, y + h, u1, v1),
            (x, y + h, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [u, v],
                color: tint,
                local: [px - center.0, py - center.1],
                half: [half[0] + 0.5, half[1] + 0.5],
                shape: [radius, 4.0],
                clip: self.clip,
            });
        }
    }

    pub fn sprite(&mut self, x: f32, y: f32, w: f32, h: f32, src: [f32; 4], tint: Color) {
        self.rounded_sprite(x, y, w, h, src, tint, 0.0);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn rounded_sprite(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        src: [f32; 4],
        tint: Color,
        radius: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.0 {
            return;
        }
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let half = [w / 2.0, h / 2.0];
        let radius = (radius * s).clamp(0.0, half[0].min(half[1]));
        let center = (x + half[0], y + half[1]);
        let gw = GUI_WIDTH as f32;
        let gh = GUI_HEIGHT as f32;
        let (u0, v0, u1, v1) = (
            src[0] / gw,
            src[1] / gh,
            (src[0] + src[2]) / gw,
            (src[1] + src[3]) / gh,
        );
        for (px, py, u, v) in [
            (x, y, u0, v0),
            (x + w, y, u1, v0),
            (x + w, y + h, u1, v1),
            (x, y + h, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [u, v],
                color: tint,
                local: [px - center.0, py - center.1],
                half: if radius > 0.0 { half } else { [0.0, 0.0] },
                shape: [radius, 2.0],
                clip: self.clip,
            });
        }
    }

    pub fn glyph_cell(
        &mut self,
        key: u64,
        pixels: impl FnOnce() -> Option<[u8; mako_assets::GLYPH_CELL_BYTES]>,
    ) -> Option<[f32; 2]> {
        let slot = match self.cells.get(&key) {
            Some(&slot) => slot,
            None => {
                let slot = self.cells.len() as u32;
                if slot >= GLYPH_SLOTS {
                    self.cells_full = true;
                    return None;
                }
                let pixels = pixels()?;
                self.cells.insert(key, slot);
                self.cell_uploads.push((slot, Box::new(pixels)));
                slot
            }
        };
        let cell = mako_assets::GLYPH_CELL;
        Some([
            ((slot % GLYPH_COLUMNS) * cell) as f32,
            (mako_assets::GUI_GLYPH_TOP + (slot / GLYPH_COLUMNS) * cell) as f32,
        ])
    }

    pub fn icon(&mut self, x: f32, y: f32, w: f32, h: f32, slot: u16, tint: Color) {
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.0 || slot >= ICON_SLOTS {
            return;
        }
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let slot = u32::from(slot);
        let (sw, sh) = (ICON_SHEET.0 as f32, ICON_SHEET.1 as f32);
        let (u0, v0) = (
            ((slot % ICON_COLS * ICON_CELL) as f32 + self.icon_nudge) / sw,
            ((slot / ICON_COLS * ICON_CELL) as f32 + self.icon_nudge) / sh,
        );
        let (u1, v1) = (u0 + ICON_CELL as f32 / sw, v0 + ICON_CELL as f32 / sh);
        for (px, py, u, v) in [
            (x, y, u0, v0),
            (x + w, y, u1, v0),
            (x + w, y + h, u1, v1),
            (x, y + h, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [u, v],
                color: tint,
                local: [0.0, 0.0],
                half: [0.0, 0.0],
                shape: [0.0, 5.0],
                clip: self.clip,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn rounded_icon(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        slot: u16,
        tint: Color,
        radius: f32,
    ) {
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.0 || slot >= ICON_SLOTS {
            return;
        }
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let half = [w / 2.0, h / 2.0];
        let radius = (radius * s).clamp(0.0, half[0].min(half[1]));
        let center = (x + half[0], y + half[1]);
        let slot = u32::from(slot);
        let (sw, sh) = (ICON_SHEET.0 as f32, ICON_SHEET.1 as f32);
        let (u0, v0) = (
            (slot % ICON_COLS * ICON_CELL) as f32 / sw,
            (slot / ICON_COLS * ICON_CELL) as f32 / sh,
        );
        let (u1, v1) = (u0 + ICON_CELL as f32 / sw, v0 + ICON_CELL as f32 / sh);
        for (px, py, u, v) in [
            (x, y, u0, v0),
            (x + w, y, u1, v0),
            (x + w, y + h, u1, v1),
            (x, y + h, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [u, v],
                color: tint,
                local: [px - center.0, py - center.1],
                half: [half[0] + 0.5, half[1] + 0.5],
                shape: [radius, 5.0],
                clip: self.clip,
            });
        }
    }

    pub fn cape_face(&mut self, x: f32, y: f32, w: f32, h: f32, slot: u16, tint: Color) {
        if w <= 0.0 || h <= 0.0 || tint[3] <= 0.0 || u32::from(slot) >= CAPE_SLOTS {
            return;
        }
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let (face_w, face_h) = (CAPE_FACE.0 as f32, CAPE_FACE.1 as f32);
        let sheet_h = face_h * CAPE_SLOTS as f32;
        let (u0, u1) = (0.5 / face_w, 1.0 - 0.5 / face_w);
        let top = f32::from(slot) * face_h;
        let (v0, v1) = ((top + 0.5) / sheet_h, (top + face_h - 0.5) / sheet_h);
        for (px, py, u, v) in [
            (x, y, u0, v0),
            (x + w, y, u1, v0),
            (x + w, y + h, u1, v1),
            (x, y + h, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [u, v],
                color: tint,
                local: [0.0, 0.0],
                half: [0.0, 0.0],
                shape: [0.0, 7.0],
                clip: self.clip,
            });
        }
    }

    pub fn quad(&mut self, x: f32, y: f32, pos: &[[f32; 2]; 4], uv: &[[f32; 2]; 4], tint: Color) {
        if tint[3] <= 0.0 {
            return;
        }
        let s = self.scale;
        let gw = GUI_WIDTH as f32;
        let gh = GUI_HEIGHT as f32;
        for (p, t) in pos.iter().zip(uv) {
            self.vertices.push(UiVertex {
                pos: [(x + p[0]) * s, (y + p[1]) * s],
                uv: [t[0] / gw, t[1] / gh],
                color: tint,
                local: [0.0, 0.0],
                half: [0.0, 0.0],
                shape: [0.0, 2.0],
                clip: self.clip,
            });
        }
    }

    pub fn glint_sprite(&mut self, x: f32, y: f32, w: f32, h: f32, src: [f32; 4]) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let s = self.scale;
        let gw = GUI_WIDTH as f32;
        let gh = GUI_HEIGHT as f32;
        let (u0, v0, u1, v1) = (
            src[0] / gw,
            src[1] / gh,
            (src[0] + src[2]) / gw,
            (src[1] + src[3]) / gh,
        );
        for (lx, ly, u, v) in [
            (0.0, 0.0, u0, v0),
            (w, 0.0, u1, v0),
            (w, h, u1, v1),
            (0.0, h, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [(x + lx) * s, (y + ly) * s],
                uv: [u, v],
                color: self.glint_tint,
                local: [lx, ly],
                half: [0.0, 0.0],
                shape: [0.0, 6.0],
                clip: self.clip,
            });
        }
    }

    /// The glint over a 1.21.11 icon-sheet item: the icon's alpha masks it, and `strength` (the
    /// Glint Strength option scales the glint picture ([`Self::set_item_glint`]).
    pub fn glint_icon(&mut self, x: f32, y: f32, w: f32, h: f32, slot: u16) {
        let (clock, strength) = self.item_glint;
        if w <= 0.0 || h <= 0.0 || slot >= ICON_SLOTS || strength.is_nan() || strength <= 0.0 {
            return;
        }
        let s = self.scale;
        let slot = u32::from(slot);
        let (sw, sh) = (ICON_SHEET.0 as f32, ICON_SHEET.1 as f32);
        let (u0, v0) = (
            (slot % ICON_COLS * ICON_CELL) as f32 / sw,
            (slot / ICON_COLS * ICON_CELL) as f32 / sh,
        );
        let (u1, v1) = (u0 + ICON_CELL as f32 / sw, v0 + ICON_CELL as f32 / sh);
        let tint = [strength, strength, strength, 1.0];
        for (lx, ly, u, v) in [
            (0.0, 0.0, u0, v0),
            (w, 0.0, u1, v0),
            (w, h, u1, v1),
            (0.0, h, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [(x + lx) * s, (y + ly) * s],
                uv: [u, v],
                color: tint,
                // The icon is 16 texels of its item, whatever size it is drawn at.
                local: clock.item_uv([lx / w * 16.0, ly / h * 16.0]),
                half: [0.0, 0.0],
                shape: [0.0, 6.3],
                clip: self.clip,
            });
        }
    }

    pub fn glint_quad(&mut self, x: f32, y: f32, pos: &[[f32; 2]; 4], uv: &[[f32; 2]; 4]) {
        let s = self.scale;
        let gw = GUI_WIDTH as f32;
        let gh = GUI_HEIGHT as f32;
        for (p, t) in pos.iter().zip(uv) {
            self.vertices.push(UiVertex {
                pos: [(x + p[0]) * s, (y + p[1]) * s],
                uv: [t[0] / gw, t[1] / gh],
                color: self.glint_tint,
                local: *p,
                half: [0.0, 0.0],
                shape: [0.0, 6.0],
                clip: self.clip,
            });
        }
    }

    /// One soft particle (`Particle`) centred on `center`, `size` wide and tall before it turns by `angle`
    /// radians. The shapes are baked once into the glyph atlas, so a whole pool is one batch.
    pub fn particle(
        &mut self,
        shape: Particle,
        center: (f32, f32),
        size: (f32, f32),
        angle: f32,
        color: Color,
    ) {
        let s = self.scale;
        let (w, h) = (size.0 * s, size.1 * s);
        if color[3] <= 0.0 || !(w > 0.0 && h > 0.0) || !angle.is_finite() {
            return;
        }
        let large = usize::from(w.max(h) > PARTICLE_SMALL as f32 * 1.25);
        let Some([u0, v0, u1, v1]) = self.particle_uv(shape, large) else {
            return;
        };
        let (sin, cos) = angle.sin_cos();
        let (cx, cy) = (center.0 * s, center.1 * s);
        let (hw, hh) = (w / 2.0, h / 2.0);
        for (lx, ly, u, v) in [
            (-hw, -hh, u0, v0),
            (hw, -hh, u1, v0),
            (hw, hh, u1, v1),
            (-hw, hh, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [cx + lx * cos - ly * sin, cy + lx * sin + ly * cos],
                uv: [u, v],
                color,
                local: [0.0, 0.0],
                half: [0.0, 0.0],
                // Coverage from the glyph atlas, sampled smoothly (x = 1) because the quad turns and scales.
                shape: [1.0, 1.0],
                clip: self.clip,
            });
        }
    }

    fn particle_uv(&mut self, shape: Particle, large: usize) -> Option<[f32; 4]> {
        if let Some(uv) = self.particles[shape as usize][large] {
            return Some(uv);
        }
        let side = if large == 1 {
            PARTICLE_LARGE
        } else {
            PARTICLE_SMALL
        };
        let mut bitmap = [0u8; (PARTICLE_LARGE * PARTICLE_LARGE) as usize];
        let bitmap = &mut bitmap[..(side * side) as usize];
        bake_particle(shape, side, bitmap);
        let uv = match self.pack_alpha(side, side, bitmap) {
            Some(uv) => uv,
            None => {
                self.reset_atlas();
                self.pack_alpha(side, side, bitmap)?
            }
        };
        // Half a texel in, so the smooth sampler never reads the neighbours.
        let inset = 0.5 / ATLAS_SIZE as f32;
        let uv = [uv[0] + inset, uv[1] + inset, uv[2] - inset, uv[3] - inset];
        self.particles[shape as usize][large] = Some(uv);
        Some(uv)
    }

    /// Draws the alpha of a square pixel-art PNG in `color`, centred on `center`. The picture is
    /// resampled once to a whole multiple of its 16 art units and drawn one texel per pixel.
    pub fn mask_icon(
        &mut self,
        png: &'static [u8],
        center: (f32, f32),
        size: f32,
        color: Color,
    ) -> bool {
        let s = self.scale;
        let wanted = size * s;
        if color[3] <= 0.0 || !(wanted > 0.0 && wanted.is_finite()) {
            return false;
        }
        let side = mask_side(wanted);
        let Some([u0, v0, u1, v1]) = self.mask_uv(png, side) else {
            return false;
        };
        let side = side as f32;
        let x = (center.0 * s - side / 2.0).round();
        let y = (center.1 * s - side / 2.0).round();
        for (px, py, u, v) in [
            (x, y, u0, v0),
            (x + side, y, u1, v0),
            (x + side, y + side, u1, v1),
            (x, y + side, u0, v1),
        ] {
            self.vertices.push(UiVertex {
                pos: [px, py],
                uv: [u, v],
                color,
                local: [0.0, 0.0],
                half: [0.0, 0.0],
                shape: [0.0, 1.0],
                clip: self.clip,
            });
        }
        true
    }

    fn mask_uv(&mut self, png: &'static [u8], side: u32) -> Option<[f32; 4]> {
        let key = (png.as_ptr() as usize, side);
        if let Some(uv) = self.masks.get(&key) {
            return Some(*uv);
        }
        let image = mako_assets::decode_png(png).ok()?;
        if image.width != image.height || image.width == 0 {
            return None;
        }
        let bitmap = resample_alpha(&image.rgba, image.width, side);
        let uv = match self.pack_alpha(side, side, &bitmap) {
            Some(uv) => uv,
            None => {
                self.reset_atlas();
                self.pack_alpha(side, side, &bitmap)?
            }
        };
        self.masks.insert(key, uv);
        Some(uv)
    }

    pub fn line_height(&self, size: f32) -> f32 {
        if self.mc.is_some() {
            return 8.0 * mc_factor(size);
        }
        size * LINE_HEIGHT
    }

    pub fn text_width(&mut self, text: &str, size: f32, weight: Weight) -> f32 {
        if self.mc.is_some() && weight != Weight::Brand {
            let style = TextStyle {
                bold: weight == Weight::SemiBold,
                ..TextStyle::default()
            };
            return self.mc_text_width(text, size, style);
        }
        let px = self.pixel_size(size);
        let mut width = 0.0;
        for ch in text.chars() {
            if let Some(glyph) = self.glyph(weight, px, ch) {
                width += glyph.advance;
            }
        }
        width / self.scale
    }

    fn baseline(&self, y: f32, size: f32) -> f32 {
        let cap = f32::from(self.pixel_size(size)) * CAP_HEIGHT;
        let line = self.line_height(size) * self.scale;
        (y * self.scale + (line + cap) / 2.0).round()
    }

    pub fn cap_middle(&mut self, y: f32, size: f32, weight: Weight) -> f32 {
        if self.mc.is_some() && weight != Weight::Brand {
            return y + 3.5 * mc_factor(size);
        }
        let px = self.pixel_size(size);
        let baseline = self.baseline(y, size);
        match self.glyph(weight, px, 'H') {
            Some(cap) => (baseline - cap.ymin - cap.height / 2.0) / self.scale,
            None => y + self.line_height(size) / 2.0,
        }
    }

    pub fn text(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        size: f32,
        weight: Weight,
        color: Color,
    ) -> f32 {
        self.text_slanted(x, y, text, size, weight, color, false)
    }

    /// Like `text`; `italic` leans each glyph by one GUI pixel at the top.
    #[allow(clippy::too_many_arguments)]
    pub fn text_slanted(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        size: f32,
        weight: Weight,
        color: Color,
        italic: bool,
    ) -> f32 {
        if self.mc.is_some() && weight != Weight::Brand {
            let style = TextStyle {
                bold: weight == Weight::SemiBold,
                italic,
                ..TextStyle::default()
            };
            return self.mc_text(x, y, text, size, color, style);
        }
        let lean = if italic { self.scale } else { 0.0 };
        let px = self.pixel_size(size);
        let baseline = self.baseline(y, size);
        let mut pen = (x * self.scale).round();
        for ch in text.chars() {
            let Some(glyph) = self.glyph(weight, px, ch) else {
                continue;
            };
            if glyph.width > 0.0 {
                let left = pen + glyph.xmin;
                let top = baseline - glyph.height - glyph.ymin;
                let [u0, v0, u1, v1] = glyph.uv;
                for (px, py, u, v) in [
                    (left + lean, top, u0, v0),
                    (left + glyph.width + lean, top, u1, v0),
                    (left + glyph.width, top + glyph.height, u1, v1),
                    (left, top + glyph.height, u0, v1),
                ] {
                    self.vertices.push(UiVertex {
                        pos: [px, py],
                        uv: [u, v],
                        color,
                        local: [0.0, 0.0],
                        half: [0.0, 0.0],
                        shape: [0.0, 1.0],
                        clip: self.clip,
                    });
                }
            }
            pen += glyph.advance;
        }
        pen / self.scale - x
    }

    fn pixel_size(&self, size: f32) -> u16 {
        (size * self.scale).round().clamp(1.0, MAX_TEXT_PX) as u16
    }

    fn glyph(&mut self, weight: Weight, px: u16, ch: char) -> Option<Glyph> {
        let ch = if ch.is_control() { ' ' } else { ch };
        let key = GlyphKey { weight, px, ch };
        if let Some(glyph) = self.glyphs.get(&key) {
            return *glyph;
        }
        let font = match weight {
            Weight::Regular => &self.regular,
            Weight::SemiBold => &self.semibold,
            Weight::Brand => &self.brand,
        };
        if font.lookup_glyph_index(ch) == 0 && ch != ' ' {
            let fallback = self.glyph(weight, px, '?');
            self.glyphs.insert(key, fallback);
            return fallback;
        }
        let (metrics, bitmap) = font.rasterize(ch, f32::from(px));
        let glyph = self.pack(&metrics, &bitmap);
        if glyph.is_none() && metrics.width > 0 {
            self.reset_atlas();
            return self.glyph(weight, px, ch);
        }
        self.glyphs.insert(key, glyph);
        glyph
    }

    fn pack(&mut self, metrics: &fontdue::Metrics, bitmap: &[u8]) -> Option<Glyph> {
        let (w, h) = (metrics.width as u32, metrics.height as u32);
        let uv = if w > 0 && h > 0 {
            self.pack_alpha(w, h, bitmap)?
        } else {
            [0.0; 4]
        };
        Some(Glyph {
            uv,
            width: w as f32,
            height: h as f32,
            xmin: metrics.xmin as f32,
            ymin: metrics.ymin as f32,
            advance: metrics.advance_width,
        })
    }

    /// Copies a `w` by `h` coverage bitmap into the glyph atlas and returns its
    /// texture rectangle, or `None` when it does not fit.
    fn pack_alpha(&mut self, w: u32, h: u32, bitmap: &[u8]) -> Option<[f32; 4]> {
        if w + 2 * GLYPH_PADDING > ATLAS_SIZE || h + 2 * GLYPH_PADDING > ATLAS_SIZE {
            return None;
        }
        if self.shelf_x + w + GLYPH_PADDING > ATLAS_SIZE {
            self.shelf_x = GLYPH_PADDING;
            self.shelf_y += self.shelf_h + GLYPH_PADDING;
            self.shelf_h = 0;
        }
        if self.shelf_y + h + GLYPH_PADDING > ATLAS_SIZE {
            return None;
        }
        let (x0, y0) = (self.shelf_x, self.shelf_y);
        for row in 0..h {
            let src = (row * w) as usize;
            let dst = ((y0 + row) * ATLAS_SIZE + x0) as usize;
            self.atlas[dst..dst + w as usize].copy_from_slice(&bitmap[src..src + w as usize]);
        }
        self.mark_dirty(y0, y0 + h);
        self.shelf_x += w + GLYPH_PADDING;
        self.shelf_h = self.shelf_h.max(h);
        let size = ATLAS_SIZE as f32;
        Some([
            x0 as f32 / size,
            y0 as f32 / size,
            (x0 + w) as f32 / size,
            (y0 + h) as f32 / size,
        ])
    }

    fn reset_atlas(&mut self) {
        self.glyphs.clear();
        self.particles = [[None; 2]; PARTICLE_SHAPES];
        self.masks.clear();
        for mc in [&mut self.mc, &mut self.parked_mc].into_iter().flatten() {
            mc.forget_glyphs();
        }
        self.atlas.fill(0);
        self.shelf_x = GLYPH_PADDING;
        self.shelf_y = GLYPH_PADDING;
        self.shelf_h = 0;
        self.vertices
            .retain(|v| v.shape[1] < 0.5 || v.shape[1] > 1.5);
        self.mark_dirty(0, ATLAS_SIZE);
    }

    fn mark_dirty(&mut self, min_y: u32, max_y: u32) {
        self.dirty = Some(match self.dirty {
            Some(d) => Dirty {
                min_y: d.min_y.min(min_y),
                max_y: d.max_y.max(max_y),
            },
            None => Dirty { min_y, max_y },
        });
    }
}

const MASK_UNITS: u32 = 16;
const MASK_MAX_STEPS: f32 = 16.0;

fn mask_side(wanted: f32) -> u32 {
    let steps = (wanted / MASK_UNITS as f32)
        .round()
        .clamp(1.0, MASK_MAX_STEPS);
    steps as u32 * MASK_UNITS
}

/// Area average of the alpha of a `from` x `from` RGBA picture into `to` x `to` coverage.
fn resample_alpha(rgba: &[u8], from: u32, to: u32) -> Vec<u8> {
    let (from, to) = (u64::from(from), u64::from(to));
    let span = |at: u64| {
        let (start, end) = (at * from, (at + 1) * from);
        (start / to..end.div_ceil(to))
            .map(move |source| (source, end.min((source + 1) * to) - start.max(source * to)))
    };
    let area = from * from;
    let mut out = Vec::with_capacity((to * to) as usize);
    for y in 0..to {
        for x in 0..to {
            let mut sum = 0;
            for (row, high) in span(y) {
                for (column, wide) in span(x) {
                    let alpha = rgba[((row * from + column) * 4 + 3) as usize];
                    sum += u64::from(alpha) * high * wide;
                }
            }
            out.push(((sum + area / 2) / area) as u8);
        }
    }
    out
}

/// The soft shapes `Ui::particle` draws: our own simple generated shapes, no art from anywhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Particle {
    /// A cherry blossom petal: an egg with a small notch in its wide end (at the top).
    Petal,
    /// A soft round dot (snow).
    Dot,
    /// A four-pointed twinkle with a little glow.
    Sparkle,
    /// Three petals of a lily, joined at the bottom.
    Lily,
    /// A thin ring with a faint fill and a highlight.
    Bubble,
}

const PARTICLE_SHAPES: usize = 5;
const PARTICLE_SMALL: u32 = 16;
const PARTICLE_LARGE: u32 = 48;
const PARTICLE_SUBSAMPLES: u32 = 4;

/// Bakes `shape` as a `side` x `side` coverage bitmap, 4 x 4 samples per pixel. Runs once per shape and size.
fn bake_particle(shape: Particle, side: u32, out: &mut [u8]) {
    let n = PARTICLE_SUBSAMPLES;
    for py in 0..side {
        for px in 0..side {
            let mut sum = 0.0;
            for sy in 0..n {
                for sx in 0..n {
                    // -1 to 1 across the cell, a small margin left for the smooth sampler.
                    let x = ((px * n + sx) as f32 + 0.5) / (side * n) as f32 * 2.0 - 1.0;
                    let y = ((py * n + sy) as f32 + 0.5) / (side * n) as f32 * 2.0 - 1.0;
                    sum += particle_coverage(shape, x * 1.06, y * 1.06);
                }
            }
            out[(py * side + px) as usize] = (sum / (n * n) as f32 * 255.0).round() as u8;
        }
    }
}

/// How much of `shape` covers the point (`x`, `y`), both -1 to 1, y down.
fn particle_coverage(shape: Particle, x: f32, y: f32) -> f32 {
    let r = (x * x + y * y).sqrt();
    let inside = |hit: bool| if hit { 1.0 } else { 0.0 };
    match shape {
        Particle::Petal => {
            // Wide and round at the top, narrowing to the base; a small V cut into the top.
            let half = 0.62 * (1.0 - 0.38 * y);
            let egg = (x / half).powi(2) + y * y <= 1.0;
            let notch = y < -0.74 - 1.6 * x.abs();
            // A little lighter towards the base, like a real petal.
            inside(egg && !notch) * (0.78 + 0.22 * (1.0 - y) / 2.0)
        }
        Particle::Dot => smooth(1.0, 0.35, r),
        Particle::Sparkle => {
            let star = x.abs().sqrt() + y.abs().sqrt() <= 1.0;
            inside(star).max(0.35 * smooth(0.55, 0.0, r))
        }
        Particle::Lily => {
            let ellipse = |cx: f32, cy: f32, angle: f32, rx: f32, ry: f32| {
                let (sin, cos) = angle.sin_cos();
                let (dx, dy) = (x - cx, y - cy);
                let (u, v) = (dx * cos + dy * sin, -dx * sin + dy * cos);
                (u / rx).powi(2) + (v / ry).powi(2) <= 1.0
            };
            let middle = ellipse(0.0, 0.05, 0.0, 0.3, 0.9);
            let left = ellipse(-0.42, 0.25, -0.6, 0.24, 0.66);
            let right = ellipse(0.42, 0.25, 0.6, 0.24, 0.66);
            if middle {
                1.0
            } else {
                0.8 * inside(left || right)
            }
        }
        Particle::Bubble => {
            let ring = smooth(1.0, 0.92, r) * smooth(0.7, 0.86, r);
            let fill = 0.16 * inside(r < 0.9);
            let shine = 0.85 * smooth(0.22, 0.08, ((x + 0.38).powi(2) + (y + 0.38).powi(2)).sqrt());
            ring.max(fill).max(shine)
        }
    }
}

/// 0 at `edge0`, 1 at `edge1`, smooth between (either order).
fn smooth(edge0: f32, edge1: f32, v: f32) -> f32 {
    let t = ((v - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Default for Ui {
    fn default() -> Self {
        Self::new()
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct ScreenUniform {
    size: [f32; 2],
    pad: [f32; 2],
}

struct Pipelines {
    normal: wgpu::RenderPipeline,
    normal_in_depth_pass: wgpu::RenderPipeline,
    invert: wgpu::RenderPipeline,
    invert_in_depth_pass: wgpu::RenderPipeline,
}

pub struct UiRenderer {
    pipelines: Deferred<Pipelines>,
    layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    screen: wgpu::Buffer,
    atlas: wgpu::Texture,
    atlas_view: wgpu::TextureView,
    gui: wgpu::Texture,
    vertices: Option<ArenaSlice>,
    quad_indices: QuadIndices,
    gui_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    linear: wgpu::Sampler,
    backdrop: wgpu::TextureView,
    theme: wgpu::TextureView,
    icons: wgpu::Texture,
    icons_view: wgpu::TextureView,
    capes: wgpu::Texture,
    capes_view: wgpu::TextureView,
    glint: wgpu::Texture,
    glint_view: wgpu::TextureView,
    repeat: wgpu::Sampler,
    index_count: u32,
    split: u32,
    blur_split: Option<u32>,
    invert: std::ops::Range<u32>,
}

fn cover(target: f32, image: f32) -> (f32, f32) {
    if !(target.is_finite() && image.is_finite()) || target <= 0.0 || image <= 0.0 {
        return (0.5, 0.5);
    }
    if target > image {
        (0.5, 0.5 * image / target)
    } else {
        (0.5 * target / image, 0.5)
    }
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

impl UiRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        uniforms: &FrameUniforms,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let atlas = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui glyphs"),
            size: wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = atlas.create_view(&Default::default());
        let gui = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui gui sheets"),
            size: wgpu::Extent3d {
                width: GUI_WIDTH,
                height: GUI_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let gui_view = gui.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ui glyphs"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ui linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let backdrop = Self::pixel_texture(device, queue, [0, 0, 0, 255]);
        let theme = Self::pixel_texture(device, queue, [0, 0, 0, 0]);
        let icons = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("ui server icons"),
                size: wgpu::Extent3d {
                    width: ICON_SHEET.0,
                    height: ICON_SHEET.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &vec![0; (ICON_SHEET.0 * ICON_SHEET.1 * 4) as usize],
        );
        let icons_view = icons.create_view(&Default::default());
        let capes = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("ui cape faces"),
                size: wgpu::Extent3d {
                    width: CAPE_FACE.0,
                    height: CAPE_FACE.1 * CAPE_SLOTS,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &vec![0; (CAPE_FACE.0 * CAPE_FACE.1 * CAPE_SLOTS * 4) as usize],
        );
        let capes_view = capes.create_view(&Default::default());
        let glint = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("ui glint"),
                size: wgpu::Extent3d {
                    width: GLINT_SIZE,
                    height: GLINT_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &vec![0; (GLINT_SIZE * GLINT_SIZE * 4) as usize],
        );
        let glint_view = glint.create_view(&Default::default());
        let repeat = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ui repeat"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let screen = uniforms.buffer().clone();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ui"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(3),
                texture_entry(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(6),
                texture_entry(7),
                texture_entry(8),
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(10),
            ],
        });
        let bind_group = Self::make_bind_group(
            device,
            &layout,
            &screen,
            &view,
            &sampler,
            &gui_view,
            &backdrop,
            &linear,
            &theme,
            &icons_view,
            &glint_view,
            &repeat,
            &capes_view,
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ui"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = {
            let device = device.clone();
            Deferred::now(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("ui.wgsl"));
                let make_pipeline = |depth_stencil: Option<wgpu::DepthStencilState>,
                                     blend: wgpu::BlendState| {
                    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some("ui"),
                        layout: Some(&pipeline_layout),
                        vertex: wgpu::VertexState {
                            module: &shader,
                            entry_point: Some("vs_main"),
                            compilation_options: Default::default(),
                            buffers: &[Some(wgpu::VertexBufferLayout {
                                array_stride: std::mem::size_of::<UiVertex>() as u64,
                                step_mode: wgpu::VertexStepMode::Vertex,
                                attributes: &wgpu::vertex_attr_array![
                                    0 => Float32x2, 1 => Float32x2, 2 => Float32x4,
                                    3 => Float32x2, 4 => Float32x2, 5 => Float32x2,
                                    6 => Float32x4
                                ],
                            })],
                        },
                        primitive: Default::default(),
                        depth_stencil,
                        multisample: Default::default(),
                        fragment: Some(wgpu::FragmentState {
                            module: &shader,
                            entry_point: Some("fs_main"),
                            compilation_options: Default::default(),
                            targets: &[Some(wgpu::ColorTargetState {
                                format: color_format,
                                blend: Some(blend),
                                write_mask: wgpu::ColorWrites::ALL,
                            })],
                        }),
                        multiview_mask: None,
                        cache: None,
                    })
                };
                let premultiplied = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
                let invert = wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::OneMinusDst,
                        dst_factor: wgpu::BlendFactor::OneMinusSrc,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                };
                let depth_state = || wgpu::DepthStencilState {
                    format: depth_format,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                };
                Pipelines {
                    normal: make_pipeline(None, premultiplied),
                    normal_in_depth_pass: make_pipeline(Some(depth_state()), premultiplied),
                    invert: make_pipeline(None, invert),
                    invert_in_depth_pass: make_pipeline(Some(depth_state()), invert),
                }
            })
        };
        let quad_indices =
            QuadIndices::new(device, "ui quad indices", INITIAL_UI_QUADS, QUAD_WINDING);
        Self {
            pipelines,
            layout,
            bind_group,
            screen,
            atlas,
            atlas_view: view,
            gui,
            vertices: None,
            quad_indices,
            gui_view,
            sampler,
            linear,
            backdrop,
            theme,
            icons,
            icons_view,
            capes,
            capes_view,
            glint,
            glint_view,
            repeat,
            index_count: 0,
            split: 0,
            blur_split: None,
            invert: 0..0,
        }
    }

    pub fn set_gui_region(
        &self,
        queue: &GatedQueue,
        x: u32,
        y: u32,
        image: &mako_assets::Image,
    ) -> bool {
        self.write_gui_region(queue, [x, y, image.width, image.height], &image.rgba)
    }

    pub(crate) fn write_gui_region(
        &self,
        queue: &GatedQueue,
        [x, y, width, height]: [u32; 4],
        rgba: &[u8],
    ) -> bool {
        if width == 0
            || height == 0
            || width > GUI_WIDTH.saturating_sub(x)
            || height > GUI_HEIGHT.saturating_sub(y)
            || rgba.len() != (width * height * 4) as usize
        {
            return false;
        }
        let mut destination = self.gui.as_image_copy();
        destination.origin = wgpu::Origin3d { x, y, z: 0 };
        queue.write_texture(
            destination,
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn make_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        screen: &wgpu::Buffer,
        atlas: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        gui: &wgpu::TextureView,
        backdrop: &wgpu::TextureView,
        linear: &wgpu::Sampler,
        theme: &wgpu::TextureView,
        icons: &wgpu::TextureView,
        glint: &wgpu::TextureView,
        repeat: &wgpu::Sampler,
        capes: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: slot_binding(
                        screen,
                        Slot::Screen,
                        std::mem::size_of::<ScreenUniform>() as u64,
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(atlas),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(gui),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(backdrop),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(linear),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(theme),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(icons),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(glint),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::Sampler(repeat),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::TextureView(capes),
                },
            ],
        })
    }

    fn rebuild_bind_group(&mut self, device: &wgpu::Device) {
        self.bind_group = Self::make_bind_group(
            device,
            &self.layout,
            &self.screen,
            &self.atlas_view,
            &self.sampler,
            &self.gui_view,
            &self.backdrop,
            &self.linear,
            &self.theme,
            &self.icons_view,
            &self.glint_view,
            &self.repeat,
            &self.capes_view,
        );
    }

    fn rgba_texture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        (width, height): (u32, u32),
        format: wgpu::TextureFormat,
        rgba: &[u8],
    ) -> wgpu::TextureView {
        device
            .create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                rgba,
            )
            .create_view(&Default::default())
    }

    fn pixel_texture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rgba: [u8; 4],
    ) -> wgpu::TextureView {
        Self::rgba_texture(
            device,
            queue,
            "ui pixel",
            (1, 1),
            wgpu::TextureFormat::Rgba8Unorm,
            &rgba,
        )
    }

    pub fn set_backdrop(&mut self, device: &wgpu::Device, view: &wgpu::TextureView) {
        self.backdrop = view.clone();
        self.rebuild_bind_group(device);
    }

    pub fn set_theme_image(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        rgba: &[u8],
    ) -> bool {
        if size.0 == 0 || size.1 == 0 || rgba.len() != (size.0 * size.1 * 4) as usize {
            return false;
        }
        self.theme = Self::rgba_texture(
            device,
            queue,
            "ui theme image",
            size,
            wgpu::TextureFormat::Rgba8Unorm,
            rgba,
        );
        self.rebuild_bind_group(device);
        true
    }

    pub fn set_gui(&self, queue: &GatedQueue, rgba: &[u8]) -> bool {
        if rgba.len() != (GUI_WIDTH * GUI_HEIGHT * 4) as usize {
            return false;
        }
        for (top, rows) in GUI_UPLOADS {
            let mut destination = self.gui.as_image_copy();
            destination.origin.y = top;
            queue.write_texture(
                destination,
                &rgba[(GUI_WIDTH * top * 4) as usize..(GUI_WIDTH * (top + rows) * 4) as usize],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(GUI_WIDTH * 4),
                    rows_per_image: Some(rows),
                },
                wgpu::Extent3d {
                    width: GUI_WIDTH,
                    height: rows,
                    depth_or_array_layers: 1,
                },
            );
        }
        true
    }

    pub fn set_glint(&self, queue: &GatedQueue, rgba: &[u8]) -> bool {
        if rgba.len() != (GLINT_SIZE * GLINT_SIZE * 4) as usize {
            return false;
        }
        let mut destination = self.glint.as_image_copy();
        destination.origin = wgpu::Origin3d::ZERO;
        queue.write_texture(
            destination,
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(GLINT_SIZE * 4),
                rows_per_image: Some(GLINT_SIZE),
            },
            wgpu::Extent3d {
                width: GLINT_SIZE,
                height: GLINT_SIZE,
                depth_or_array_layers: 1,
            },
        );
        true
    }

    pub fn set_cape_face(&self, queue: &GatedQueue, slot: u16, rgba: &[u8]) -> bool {
        if u32::from(slot) >= CAPE_SLOTS || rgba.len() != (CAPE_FACE.0 * CAPE_FACE.1 * 4) as usize {
            return false;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.capes,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: u32::from(slot) * CAPE_FACE.1,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(CAPE_FACE.0 * 4),
                rows_per_image: Some(CAPE_FACE.1),
            },
            wgpu::Extent3d {
                width: CAPE_FACE.0,
                height: CAPE_FACE.1,
                depth_or_array_layers: 1,
            },
        );
        true
    }

    pub fn set_icon(&self, queue: &GatedQueue, slot: u16, rgba: &[u8]) -> bool {
        let doubled;
        let rgba = if rgba.len() == (ICON_SIZE * ICON_SIZE * 4) as usize {
            doubled = double_icon(rgba);
            &doubled[..]
        } else {
            rgba
        };
        if slot >= ICON_SLOTS || rgba.len() != (ICON_CELL * ICON_CELL * 4) as usize {
            return false;
        }
        let slot = u32::from(slot);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.icons,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: slot % ICON_COLS * ICON_CELL,
                    y: slot / ICON_COLS * ICON_CELL,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ICON_CELL * 4),
                rows_per_image: Some(ICON_CELL),
            },
            wgpu::Extent3d {
                width: ICON_CELL,
                height: ICON_CELL,
                depth_or_array_layers: 1,
            },
        );
        true
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        ui: &mut Ui,
    ) {
        uniforms.set(
            Slot::Screen,
            bytemuck::bytes_of(&ScreenUniform {
                size: [ui.width, ui.height],
                pad: [ui.glint_time, 0.0],
            }),
        );
        if let Some(dirty) = ui.dirty.take() {
            let start = (dirty.min_y * ATLAS_SIZE) as usize;
            let end = (dirty.max_y.min(ATLAS_SIZE) * ATLAS_SIZE) as usize;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.atlas,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: dirty.min_y,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &ui.atlas[start..end],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(ATLAS_SIZE),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: ATLAS_SIZE,
                    height: dirty.max_y.min(ATLAS_SIZE) - dirty.min_y,
                    depth_or_array_layers: 1,
                },
            );
        }
        for (slot, pixels) in ui.cell_uploads.drain(..) {
            let cell = mako_assets::GLYPH_CELL;
            let mut destination = self.gui.as_image_copy();
            destination.origin = wgpu::Origin3d {
                x: (slot % GLYPH_COLUMNS) * cell,
                y: mako_assets::GUI_GLYPH_TOP + (slot / GLYPH_COLUMNS) * cell,
                z: 0,
            };
            queue.write_texture(
                destination,
                pixels.as_slice(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(cell * 4),
                    rows_per_image: Some(cell),
                },
                wgpu::Extent3d {
                    width: cell,
                    height: cell,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.vertices = None;
        if !ui.vertices.is_empty() {
            self.vertices = arena.upload(bytemuck::cast_slice(&ui.vertices));
            if self.vertices.is_some() {
                self.quad_indices.ensure(device, ui.quad_count() as u32);
            }
        }
        self.index_count = if self.vertices.is_some() {
            ui.index_count()
        } else {
            0
        };
        self.split = ui
            .model_split
            .map_or(self.index_count, |s| s.min(self.index_count));
        self.blur_split = ui.blur_split.map(|s| s.min(self.index_count));
        let end = ui.invert.end.min(self.index_count);
        self.invert = ui.invert.start.min(end)..end;
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(false, pass, 0..self.index_count);
    }

    pub fn draw_in_depth_pass(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(true, pass, 0..self.index_count);
    }

    /// Whether the interface has a part that belongs under the background blur.
    pub fn has_blur_split(&self) -> bool {
        self.blur_split.is_some()
    }

    /// The part drawn into the scene before the background blur.
    pub fn draw_under_blur(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(false, pass, 0..self.blur_split.unwrap_or(0));
    }

    /// The part drawn sharp over the blurred scene.
    pub fn draw_over_blur(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(false, pass, self.blur_split.unwrap_or(0)..self.index_count);
    }

    pub fn draw_before_models(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(false, pass, 0..self.split);
    }

    pub fn draw_after_models(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(false, pass, self.split..self.index_count);
    }

    pub fn draw_before_models_in_depth_pass(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(true, pass, 0..self.split);
    }

    pub fn draw_after_models_in_depth_pass(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(true, pass, self.split..self.index_count);
    }

    fn draw_range(
        &self,
        in_depth_pass: bool,
        pass: &mut wgpu::RenderPass<'_>,
        range: std::ops::Range<u32>,
    ) {
        let (normal, invert) = if in_depth_pass {
            (
                &self.pipelines.normal_in_depth_pass,
                &self.pipelines.invert_in_depth_pass,
            )
        } else {
            (&self.pipelines.normal, &self.pipelines.invert)
        };
        let start = self.invert.start.clamp(range.start, range.end);
        let end = self.invert.end.clamp(start, range.end);
        if start == end {
            self.draw_indices(normal, pass, range);
            return;
        }
        self.draw_indices(normal, pass, range.start..start);
        self.draw_indices(invert, pass, start..end);
        self.draw_indices(normal, pass, end..range.end);
    }

    fn draw_indices(
        &self,
        pipeline: &wgpu::RenderPipeline,
        pass: &mut wgpu::RenderPass<'_>,
        range: std::ops::Range<u32>,
    ) {
        if range.is_empty() {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        let Some(vertices) = &self.vertices else {
            return;
        };
        pass.set_vertex_buffer(0, vertices.slice());
        pass.set_index_buffer(
            self.quad_indices.buffer().slice(..),
            wgpu::IndexFormat::Uint32,
        );
        pass.draw_indexed(range, 0, 0..1);
    }
}

/// A 64x64 picture as 128x128, every texel four times.
fn double_icon(rgba: &[u8]) -> Vec<u8> {
    let side = ICON_SIZE as usize;
    let mut out = Vec::with_capacity(rgba.len() * 4);
    for y in 0..side * 2 {
        for x in 0..side * 2 {
            let from = ((y / 2) * side + x / 2) * 4;
            out.extend_from_slice(&rgba[from..from + 4]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nudged_icon_samples_clear_of_texel_edges_in_every_column() {
        for scale in [1.0, 2.0, 3.0, 4.0] {
            let texels: Vec<Vec<u32>> = (0..9u16)
                .map(|column| {
                    let mut ui = Ui::new();
                    ui.begin(1708, 960, scale);
                    ui.set_icon_nudge(0.125);
                    let x = 48.0 + 18.0 * f32::from(column);
                    ui.icon(x, 100.0, 16.0, 16.0, column, [1.0; 4]);
                    let (left, right) = (&ui.vertices[0], &ui.vertices[1]);
                    let cell = (u32::from(column) % ICON_COLS * ICON_CELL) as f32;
                    let width = right.pos[0] - left.pos[0];
                    (0..width as u32)
                        .map(|pixel| {
                            let along = (pixel as f32 + 0.5) / width;
                            let u = left.uv[0] + along * (right.uv[0] - left.uv[0]);
                            let at = u * ICON_SHEET.0 as f32 - cell;
                            assert!(
                                (0.1..=0.9).contains(&at.fract()),
                                "scale {scale} column {column} pixel {pixel}: {at}"
                            );
                            at as u32
                        })
                        .collect()
                })
                .collect();
            assert!(texels.iter().all(|column| *column == texels[0]), "{scale}");
        }
    }

    #[test]
    fn mask_icons_take_whole_art_steps() {
        for (wanted, side) in [
            (3.0, 16),
            (37.3, 32),
            (74.7, 80),
            (149.3, 144),
            (900.0, 256),
        ] {
            assert_eq!(mask_side(wanted), side, "{wanted}");
        }
    }

    #[test]
    fn resampled_masks_keep_hard_edges_on_whole_steps() {
        let mut rgba = vec![0; 4 * 4 * 4];
        for row in 0..4 {
            for column in 0..2 {
                rgba[(row * 4 + column) * 4 + 3] = 255;
            }
        }
        assert_eq!(resample_alpha(&rgba, 4, 2), [255, 0, 255, 0]);
        let grown = resample_alpha(&rgba, 4, 8);
        assert_eq!(&grown[..8], [255, 255, 255, 255, 0, 0, 0, 0]);
        assert_eq!(resample_alpha(&rgba, 4, 1), [128]);
    }

    #[test]
    fn high_resolution_item_icons_are_uploaded() {
        let first = mako_assets::GUI_ICONS_EXTRA_TOP;
        let last = first + mako_assets::GUI_ICONS_EXTRA_HEIGHT - 1;
        for row in [first, last] {
            assert!(
                GUI_UPLOADS
                    .iter()
                    .any(|(top, rows)| (*top..top + rows).contains(&row))
            );
        }
    }

    #[test]
    fn theme_pictures_fill_the_screen_without_stretching() {
        assert_eq!(cover(16.0 / 9.0, 16.0 / 9.0), (0.5, 0.5));
        let (u, v) = cover(2.0, 1.0);
        assert_eq!(u, 0.5);
        assert!((v - 0.25).abs() < 1e-6);
        let (u, v) = cover(1.0, 2.0);
        assert!((u - 0.25).abs() < 1e-6);
        assert_eq!(v, 0.5);
        assert_eq!(cover(0.0, 1.0), (0.5, 0.5));
    }

    #[test]
    fn glint_quads_carry_the_item_local_position_and_the_glint_shape() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 2.0);
        ui.glint_sprite(3.0, 4.0, 16.0, 16.0, [0.0, 0.0, 16.0, 16.0]);
        assert_eq!(ui.index_count(), 6);
        assert!(ui.vertices.iter().all(|v| v.shape == [0.0, 6.0]));
        assert_eq!(ui.vertices[2].local, [16.0, 16.0]);
        assert_eq!(ui.vertices[2].pos, [38.0, 40.0]);
    }

    #[test]
    fn an_icon_glint_is_one_quad_masked_by_the_icon_and_scaled_by_the_strength() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 2.0);
        ui.glint_icon(3.0, 4.0, 16.0, 16.0, 5);
        assert_eq!(ui.vertices.len(), 4);
        let clock = crate::v774::GlintClock::new(0.0, 0.5);
        assert_eq!(ui.vertices[2].local, clock.item_uv([16.0, 16.0]));
        assert_eq!(ui.vertices[2].pos, [38.0, 40.0]);
        assert!(
            ui.vertices
                .iter()
                .all(|v| v.color == [0.75, 0.75, 0.75, 1.0])
        );
        ui.begin(100, 100, 2.0);
        ui.glint_icon(0.0, 0.0, 16.0, 16.0, u16::MAX);
        ui.set_item_glint(clock, 0.0);
        ui.glint_icon(0.0, 0.0, 16.0, 16.0, 5);
        ui.set_item_glint(clock, f32::NAN);
        ui.glint_icon(0.0, 0.0, 16.0, 16.0, 5);
        assert!(ui.vertices.is_empty());
    }

    #[test]
    fn glint_tint_colours_glint_quads_and_rejects_bad_values() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        ui.glint_sprite(0.0, 0.0, 4.0, 4.0, [0.0; 4]);
        assert!(ui.vertices.iter().all(|v| v.color == [0.5, 0.25, 0.8, 1.0]));
        ui.begin(100, 100, 1.0);
        ui.set_glint_tint([0.1, 0.9, 0.3]);
        ui.glint_sprite(0.0, 0.0, 4.0, 4.0, [0.0; 4]);
        assert!(ui.vertices.iter().all(|v| v.color == [0.1, 0.9, 0.3, 1.0]));
        ui.set_glint_tint([f32::INFINITY, 0.0, 0.0]);
        assert_eq!(ui.glint_tint, [0.5, 0.25, 0.8, 1.0]);
    }

    #[test]
    fn scaling_moves_vertices_around_the_centre_only_after_the_mark() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        ui.glint_sprite(0.0, 0.0, 10.0, 10.0, [0.0; 4]);
        let mark = ui.vertex_count();
        ui.glint_sprite(0.0, 0.0, 10.0, 10.0, [0.0; 4]);
        ui.scale_since(mark, (5.0, 5.0), (0.5, 2.0));
        assert_eq!(ui.vertices[2].pos, [10.0, 10.0]);
        assert_eq!(ui.vertices[4].pos, [2.5, -5.0]);
        assert_eq!(ui.vertices[6].pos, [7.5, 15.0]);
    }

    #[test]
    fn fading_changes_only_what_was_drawn_after_the_mark() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        ui.rect(0.0, 0.0, 10.0, 10.0, [1.0, 1.0, 1.0, 0.8], 0.0);
        let start = ui.vertex_count();
        ui.rect(20.0, 0.0, 10.0, 10.0, [1.0, 1.0, 1.0, 0.8], 0.0);
        ui.fade_since(start, 0.5);
        assert!(ui.vertices[..start].iter().all(|v| v.color[3] == 0.8));
        assert!(
            ui.vertices[start..]
                .iter()
                .all(|v| (v.color[3] - 0.4).abs() < 1e-6)
        );
    }

    #[test]
    fn clip_rects_are_scaled_and_reset_every_frame() {
        let mut ui = Ui::new();
        ui.begin(200, 200, 2.0);
        ui.rect(0.0, 0.0, 10.0, 10.0, rgb(0), 0.0);
        ui.set_clip(Some((5.0, 10.0, 20.0, 30.0)));
        ui.rect(0.0, 0.0, 10.0, 10.0, rgb(0), 0.0);
        ui.set_clip(None);
        ui.rect(0.0, 0.0, 10.0, 10.0, rgb(0), 0.0);
        assert!(ui.vertices[..4].iter().all(|v| v.clip == NO_CLIP));
        assert!(
            ui.vertices[4..8]
                .iter()
                .all(|v| v.clip == [10.0, 20.0, 50.0, 80.0])
        );
        assert!(ui.vertices[8..].iter().all(|v| v.clip == NO_CLIP));
        ui.set_clip(Some((0.0, 0.0, 1.0, 1.0)));
        ui.begin(200, 200, 2.0);
        ui.rect(0.0, 0.0, 10.0, 10.0, rgb(0), 0.0);
        assert!(ui.vertices.iter().all(|v| v.clip == NO_CLIP));
    }

    #[test]
    fn colors_from_hex() {
        assert_eq!(rgb(0xff0000), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(rgba(0x0772fe, 0.5)[3], 0.5);
    }

    #[test]
    fn text_is_measured_and_scaled() {
        let mut ui = Ui::new();
        ui.begin(1280, 720, 1.0);
        let one = ui.text_width("Resume", 16.0, Weight::SemiBold);
        assert!(one > 30.0 && one < 90.0, "{one}");
        ui.begin(2560, 1440, 2.0);
        let two = ui.text_width("Resume", 16.0, Weight::SemiBold);
        assert!((one - two).abs() < 2.0, "{one} {two}");
        assert_eq!(ui.size(), (1280.0, 720.0));
        let drawn = ui.text(10.0, 10.0, "Resume", 16.0, Weight::SemiBold, rgb(0xffffff));
        assert!((drawn - two).abs() < 1.0);
        assert_eq!(ui.index_count(), 6 * 6);
    }

    #[test]
    fn unknown_glyphs_fall_back_and_rects_skip_empty() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        assert!(ui.text_width("\u{10FFFF}", 14.0, Weight::Regular) > 0.0);
        ui.rect(0.0, 0.0, 0.0, 10.0, rgb(0), 4.0);
        ui.rect(0.0, 0.0, 10.0, 10.0, rgba(0, 0.0), 4.0);
        assert!(ui.vertices.is_empty());
        ui.rect(0.0, 0.0, 10.0, 10.0, rgb(0), 40.0);
        assert_eq!(ui.vertices[0].shape[0], 5.0);
        ui.stroke(0.0, 0.0, 10.0, 10.0, rgb(0), 2.0, 0.0);
        assert_eq!(ui.vertices.len(), 4);
        ui.stroke(0.0, 0.0, 10.0, 10.0, rgb(0), 2.0, 1.5);
        assert_eq!(ui.vertices[4].shape, [2.0, -1.5]);
    }

    #[test]
    fn only_drawn_blur_rects_need_the_blurred_backdrop() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        ui.rect(0.0, 0.0, 10.0, 10.0, rgb(0), 2.0);
        ui.blur_rect(0.0, 0.0, 0.0, 10.0, rgb(0), 2.0);
        assert!(!ui.has_blur());
        ui.blur_rect(0.0, 0.0, 10.0, 10.0, rgb(0), 2.0);
        assert!(ui.has_blur());
        ui.begin(100, 100, 1.0);
        assert!(!ui.has_blur());
    }

    #[test]
    fn atlas_overflow_resets_instead_of_failing() {
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        for px in 0..60 {
            let size = 40.0 + px as f32;
            ui.text_width("ABCDEFGHIJKLMNOPQRSTUVWXYZ", size, Weight::SemiBold);
        }
        assert!(ui.text_width("A", 200.0, Weight::Regular) > 0.0);
    }

    #[test]
    fn particle_shapes_are_solid_in_the_middle_and_empty_in_the_corners() {
        for shape in [
            Particle::Petal,
            Particle::Dot,
            Particle::Sparkle,
            Particle::Lily,
        ] {
            let mut bitmap = [0u8; (PARTICLE_LARGE * PARTICLE_LARGE) as usize];
            bake_particle(shape, PARTICLE_LARGE, &mut bitmap);
            let at = |x: u32, y: u32| bitmap[(y * PARTICLE_LARGE + x) as usize];
            let mid = PARTICLE_LARGE / 2;
            assert!(at(mid, mid) > 150, "{shape:?} is solid in the middle");
            for (x, y) in [(0, 0), (PARTICLE_LARGE - 1, 0), (0, PARTICLE_LARGE - 1)] {
                assert_eq!(at(x, y), 0, "{shape:?} is empty in the corner");
            }
        }
        let mut ring = [0u8; (PARTICLE_LARGE * PARTICLE_LARGE) as usize];
        bake_particle(Particle::Bubble, PARTICLE_LARGE, &mut ring);
        let mid = PARTICLE_LARGE / 2;
        let edge = ring[(mid * PARTICLE_LARGE + 3) as usize];
        assert!(edge > ring[(mid * PARTICLE_LARGE + mid) as usize]);
    }

    #[test]
    fn a_particle_is_one_turned_quad_and_is_baked_once() {
        let mut ui = Ui::new();
        ui.begin(200, 200, 1.0);
        let turn = std::f32::consts::FRAC_PI_2;
        ui.particle(Particle::Petal, (50.0, 50.0), (10.0, 20.0), turn, [1.0; 4]);
        assert_eq!(ui.quad_count(), 1);
        let first = ui.vertices[0].pos;
        assert!((first[0] - 60.0).abs() < 1e-3 && (first[1] - 45.0).abs() < 1e-3);
        let uv = ui.particles[Particle::Petal as usize][0];
        assert!(uv.is_some());
        ui.particle(Particle::Petal, (80.0, 80.0), (12.0, 12.0), 0.0, [1.0; 4]);
        assert_eq!(ui.particles[Particle::Petal as usize][0], uv);
        ui.particle(
            Particle::Dot,
            (80.0, 80.0),
            (12.0, 12.0),
            0.0,
            [1.0, 1.0, 1.0, 0.0],
        );
        assert_eq!(ui.quad_count(), 2);
    }
}
