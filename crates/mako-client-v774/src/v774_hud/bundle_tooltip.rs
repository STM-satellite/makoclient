//! A bundle's tooltip: its stacks in a grid four wide over a fullness bar, or
//! what a bundle is for while it is empty, and the picked stack's name above.
//! The geometry is measured on the real client (`1.21.11-bundle-tooltip`).

use std::collections::HashMap;

use mako_protocol::v774::slot::Slot;
use mako_render::{Ui, Weight, rgb};
use mako_world_v774::{ItemRegistry, bundle};

use super::SlotIcon;
use crate::v774_chat::{FlatSpan, draw_tooltip, draw_tooltip_around, spans_width, wrap_spans};
use crate::v774_containers::{ContainerTextures, Sprite, TEXT_SIZE, draw_item, shadowed};

const COLUMNS: usize = 4;
const CELLS: usize = 12;
const CELL: f32 = 24.0;
const WIDTH: f32 = 96.0;
const BAR_GAP: f32 = 4.0;
const BAR_HEIGHT: f32 = 13.0;
const BOTTOM: f32 = 4.0;
const DESCRIPTION_PITCH: f32 = 9.0;
/// The picked stack's name stands this far above the bundle's, centred over the
/// contents (seven names of different widths, oracle run 51049433130).
const NAME_RISE: f32 = 15.0;
/// From the bundle's name to the contents below it.
const NAME_TO_CONTENTS: f32 = 12.0;
/// Where [`draw_tooltip`] puts its text, from the pointer it is given.
const TEXT_FROM_POINTER: (f32, f32) = (12.0, -12.0);
const GRAY: u32 = 0xaaaaaa;
const GRAY_SHADOW: u32 = 0x2a2a2a;
const WHITE: u32 = 0xffffff;
const WHITE_SHADOW: u32 = 0x3f3f3f;

/// What the tooltip shows of one bundle.
pub struct BundleView {
    pub icons: [SlotIcon; CELLS],
    pub shown: usize,
    /// Items in the stacks that have no cell.
    pub hidden: i32,
    pub weight: u64,
    pub selected: Option<usize>,
    /// The picked stack's name, for the box above.
    pub selected_name: Vec<FlatSpan>,
}

impl BundleView {
    pub fn new(
        stack: &Slot,
        selected: Option<usize>,
        items: &ItemRegistry,
        icon: &mut dyn FnMut(&Slot) -> SlotIcon,
    ) -> Self {
        let held = bundle::contents(stack);
        let shown = bundle::shown(held.len()).min(CELLS);
        let mut icons = [SlotIcon::EMPTY; CELLS];
        for (to, from) in icons.iter_mut().zip(held).take(shown) {
            *to = icon(from);
        }
        Self {
            icons,
            shown,
            hidden: held
                .iter()
                .skip(shown)
                .fold(0, |sum, stack| sum.saturating_add(stack.count.max(0))),
            weight: bundle::weight(items, held),
            selected: selected.filter(|&index| index < shown),
            selected_name: Vec::new(),
        }
    }

    fn rows(&self) -> usize {
        let cells = self.shown + usize::from(self.hidden > 0);
        cells.div_ceil(COLUMNS)
    }
}

fn word<'a>(lang: &'a HashMap<String, String>, key: &str, fallback: &'a str) -> &'a str {
    lang.get(key).map_or(fallback, String::as_str)
}

/// Draws the whole tooltip: `lines` as for any item, the first above the contents.
pub fn draw(
    ui: &mut Ui,
    textures: &ContainerTextures,
    view: &BundleView,
    lines: &[Vec<FlatSpan>],
    lang: &HashMap<String, String>,
    cursor: (f32, f32),
) {
    let description = if view.weight == 0 {
        let text = FlatSpan {
            text: word(
                lang,
                "item.minecraft.bundle.empty.description",
                "Can hold a mixed stack of items",
            )
            .to_string(),
            color: GRAY,
            bold: false,
            marks: 0,
            events: None,
        };
        wrap_spans(ui, std::slice::from_ref(&text), WIDTH)
    } else {
        Vec::new()
    };
    let above = if view.weight == 0 {
        description.len() as f32 * DESCRIPTION_PITCH
    } else {
        view.rows() as f32 * CELL
    };
    let part = (WIDTH, above + BAR_GAP + BAR_HEIGHT + BOTTOM);
    let (x, y) = draw_tooltip_around(ui, lines, cursor, part);
    for (row, line) in description.iter().enumerate() {
        let top = y + row as f32 * DESCRIPTION_PITCH;
        let mut pen = x;
        for piece in line {
            shadowed(ui, pen, top, &piece.text, GRAY, GRAY_SHADOW);
            pen += spans_width(ui, std::slice::from_ref(piece));
        }
    }
    if view.weight > 0 {
        draw_cells(ui, textures, view, (x, y));
    }
    draw_bar(ui, textures, view.weight, lang, (x, y + above + BAR_GAP));
    if view.selected.is_some() && !view.selected_name.is_empty() {
        let width = spans_width(ui, &view.selected_name);
        let left = x + WIDTH / 2.0 - (width / 2.0).floor();
        let top = y - NAME_TO_CONTENTS - NAME_RISE;
        draw_tooltip(
            ui,
            std::slice::from_ref(&view.selected_name),
            (left - TEXT_FROM_POINTER.0, top - TEXT_FROM_POINTER.1),
        );
    }
}

fn draw_cells(ui: &mut Ui, textures: &ContainerTextures, view: &BundleView, (x, y): (f32, f32)) {
    let blank = view.rows() * COLUMNS - view.shown - usize::from(view.hidden > 0);
    let at = |cell: usize| {
        (
            x + (cell % COLUMNS) as f32 * CELL,
            y + (cell / COLUMNS) as f32 * CELL,
        )
    };
    let cell_sprite = |ui: &mut Ui, sprite, (x, y): (f32, f32)| {
        if let Some(src) = textures.sprite(sprite) {
            ui.sprite(x, y, CELL, CELL, src, rgb(WHITE));
        }
    };
    for (index, icon) in view.icons.iter().take(view.shown).enumerate() {
        let (left, top) = at(blank + index);
        let picked = view.selected == Some(index);
        let back = if picked {
            Sprite::BundleHighlightBack
        } else {
            Sprite::BundleSlot
        };
        cell_sprite(ui, back, (left, top));
        draw_item(ui, left + 4.0, top + 4.0, *icon);
        if picked {
            cell_sprite(ui, Sprite::BundleHighlightFront, (left, top));
        }
    }
    if view.hidden > 0 {
        let (left, top) = at(blank + view.shown);
        let text = format!("+{}", view.hidden);
        let width = ui.text_width(&text, TEXT_SIZE, Weight::Regular);
        let middle = left + CELL / 2.0 - (width / 2.0).floor();
        shadowed(ui, middle, top + 10.0, &text, WHITE, WHITE_SHADOW);
    }
}

fn draw_bar(
    ui: &mut Ui,
    textures: &ContainerTextures,
    weight: u64,
    lang: &HashMap<String, String>,
    (x, y): (f32, f32),
) {
    let full = weight >= bundle::UNITS;
    // The fill stays inside the bar's frame and grows by whole pixels (ten
    // weights on the real client, oracle run 51049433130).
    let filled = (weight.min(bundle::UNITS) * (WIDTH as u64 - 2) / bundle::UNITS) as f32;
    let fill = if full {
        Sprite::BundleBarFull
    } else {
        Sprite::BundleBarFill
    };
    if filled > 0.0 {
        nine_slice(ui, textures.sprite(fill), (x + 1.0, y, filled, BAR_HEIGHT));
    }
    nine_slice(
        ui,
        textures.sprite(Sprite::BundleBarBorder),
        (x, y, WIDTH, BAR_HEIGHT),
    );
    let label = if full {
        word(lang, "item.minecraft.bundle.full", "Full")
    } else if weight == 0 {
        word(lang, "item.minecraft.bundle.empty", "Empty")
    } else {
        return;
    };
    let width = ui.text_width(label, TEXT_SIZE, Weight::Regular);
    let left = x + WIDTH / 2.0 - (width / 2.0).floor();
    shadowed(ui, left, y + 3.0, label, WHITE, WHITE_SHADOW);
}

/// A sprite with a border of 2 that keeps its size while the middle stretches.
fn nine_slice(ui: &mut Ui, source: Option<[f32; 4]>, (x, y, w, h): (f32, f32, f32, f32)) {
    const EDGE: f32 = 2.0;
    let Some([u, v, sw, sh]) = source else {
        return;
    };
    let edge_x = EDGE.min((w / 2.0).floor());
    let columns = [
        (0.0, edge_x, 0.0, edge_x),
        (edge_x, w - 2.0 * edge_x, EDGE, sw - 2.0 * EDGE),
        (w - edge_x, edge_x, sw - edge_x, edge_x),
    ];
    let rows = [
        (0.0, EDGE, 0.0, EDGE),
        (EDGE, h - 2.0 * EDGE, EDGE, sh - 2.0 * EDGE),
        (h - EDGE, EDGE, sh - EDGE, EDGE),
    ];
    for (top, high, from_v, deep) in rows {
        for (left, wide, from_u, across) in columns {
            if wide > 0.0 && high > 0.0 {
                ui.sprite(
                    x + left,
                    y + top,
                    wide,
                    high,
                    [u + from_u, v + from_v, across, deep],
                    rgb(WHITE),
                );
            }
        }
    }
}
