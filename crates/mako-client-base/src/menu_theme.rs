use mako_render::{Color, Ui, rgb, rgba};

use crate::widgets::Rect;

#[derive(Clone, Copy)]
pub struct Palette {
    pub panel: Color,
    pub scrim: Color,
    pub lobby: Color,
    pub lobby_hover: Color,
    pub border: Color,
    pub card: Color,
    pub card_hover: Color,
    pub card_edge: Color,
    pub well: Color,
    pub control: Color,
    pub control_hover: Color,
    pub selected: Color,
    pub accent: Color,
    pub accent_soft: Color,
    /// The fill of the one main button on a page.
    pub action: Color,
    pub action_hover: Color,
    pub divider: Color,
    pub muted: Color,
    pub accent_text: Color,
    pub highlight: Color,
    pub hover_text: Color,
    pub brand: crate::brand::Colors,
}

fn blend(a: Color, b: Color, amount: f32) -> Color {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * amount)
}

impl Palette {
    pub fn new(accent: u32) -> Self {
        let accent = rgb(accent & 0xff_ffff);
        let white = rgb(0xffffff);
        Self {
            panel: rgba(0x111317, 0.72),
            scrim: rgba(0x08090c, 0.55),
            lobby: rgb(0x08090a),
            lobby_hover: rgb(0x23262b),
            border: rgba(0xffffff, 0.24),
            card: rgba(0xffffff, 0.055),
            card_hover: rgba(0xffffff, 0.12),
            card_edge: rgba(0xffffff, 0.12),
            well: rgba(0x000000, 0.28),
            control: rgba(0xffffff, 0.13),
            control_hover: rgba(0xffffff, 0.22),
            selected: rgba(0x2a2e35, 1.0),
            accent,
            accent_soft: [accent[0], accent[1], accent[2], 0.16],
            action: accent,
            action_hover: blend(accent, white, 0.2),
            divider: rgba(0xffffff, 0.1),
            muted: rgba(0xffffff, 0.78),
            accent_text: blend(accent, white, 0.25),
            highlight: white,
            hover_text: rgb(0xffffa0),
            brand: crate::brand::Colors::default(),
        }
    }

    /// The Locker and the Store: plain surfaces, no coloured lines. Only the main button keeps the accent.
    pub fn plain(self) -> Self {
        Self {
            accent: rgba(0xffffff, 0.55),
            accent_soft: rgba(0xffffff, 0.2),
            accent_text: rgb(0xffffff),
            well: rgba(0xffffff, 0.07),
            divider: rgba(0xffffff, 0.0),
            muted: rgba(0xffffff, 0.66),
            ..self
        }
    }

    pub fn panel(self, ui: &mut Ui, rect: Rect, radius: f32) {
        ui.rect(rect.x, rect.y, rect.w, rect.h, self.panel, radius);
        ui.stroke(rect.x, rect.y, rect.w, rect.h, self.border, radius, 0.7);
    }

    pub fn backdrop(self, ui: &mut Ui) {
        let (w, h) = ui.size();
        let [r, g, b, _] = self.panel;
        ui.rect(0.0, 0.0, w, h, [r, g, b, 1.0], 0.0);
    }
}
