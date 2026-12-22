use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use mako_render::{Color, Ui, Weight, rgb, rgba};

use super::{
    DANGER, Glyph, Hit, ModMenu, STORE_BUTTON_H, TEXT, alpha, cosmetics_icon, fit, lock_icon,
    outline, poly, ring,
};
use crate::cosmetics::{self, CapeChoice};
use crate::mod_preview::{FloatHat, LockerPreview};
use crate::mods::Mods;
use crate::store::{CAPE_H, CAPE_W, Offer};
use crate::widgets::Rect;

pub(super) const TABS: [(&str, Glyph); 2] = [("Capes", Glyph::Locker), ("Hats", Glyph::Locker)];
const TAB_ICONS: [usize; 2] = [0, 2];
pub(super) const START_YAW: f32 = 155.0;

/// Capes are shown from behind, hats from the front.
pub(super) fn start_yaw(hat: bool) -> f32 {
    START_YAW - if hat { 180.0 } else { 0.0 }
}

pub(super) const SPIN_DEGREES: f32 = 14.0;
pub(super) const DRAG_DEGREES: f32 = 0.8;

const SOON_TOP: [(&str, usize); 3] = [("Wings", 1), ("Emotes", 8), ("Badges", 4)];
const SOON_BOTTOM: &str = "Outfits";
const CATEGORY_W: f32 = 88.0;
const CATEGORY_H: f32 = 17.0;
const LIST_MIN_W: f32 = 184.0;
const LIST_MAX_W: f32 = 380.0;
const LIST_SHARE: f32 = 0.5;
const COLUMN_GAP: f32 = 14.0;
pub(super) const TILE_H: f32 = 88.0;
pub(super) const TILE_W: f32 = 72.0;
pub(super) const TILE_RADIUS: f32 = 10.0;
pub(super) const ROW_GAP: f32 = 6.0;
pub(super) const COIN: u32 = 0xf5c542;
pub(super) const COIN_RIM: u32 = 0xc98f12;
const ENTER_CODE_W: f32 = 70.0;
const BOB: f32 = 0.035;
const SWAY_DEGREES: f32 = 55.0;
const SERVER_NOTE: &str = "This server turns cosmetics off. Others will not see yours here.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CapeAction {
    Equip,
    Store,
    Nothing,
}

pub(super) fn cape_action(choice: CapeChoice, owned: Option<&cosmetics::Owned>) -> CapeAction {
    if cosmetics::unlocked_in(choice, owned) {
        CapeAction::Equip
    } else if choice.offer().is_some() {
        CapeAction::Store
    } else {
        CapeAction::Nothing
    }
}

pub(super) fn hat_unlocked(item: &str) -> bool {
    cosmetics::owned().is_none_or(|owned| owned.has(item))
}

pub(super) fn tile(hot: bool) -> Color {
    rgba(0xffffff, if hot { 0.11 } else { 0.05 })
}

pub(super) fn glass(hot: bool) -> Color {
    rgba(0x0b1426, if hot { 0.6 } else { 0.45 })
}

pub(super) fn count(tab: usize) -> usize {
    match tab {
        0 => items(0).len(),
        _ => crate::model_cosmetics::items().len() + 1,
    }
}

/// How many items of a kind the player can wear.
fn owned_count(tab: usize) -> usize {
    if tab == 0 {
        let owned =
            |choice: &&CapeChoice| **choice != CapeChoice::NONE && cosmetics::unlocked(**choice);
        items(0).iter().filter(owned).count()
    } else {
        let hats = crate::model_cosmetics::items();
        hats.iter().filter(|hat| hat_unlocked(&hat.item)).count()
    }
}

fn items(tab: usize) -> Arc<[CapeChoice]> {
    match tab {
        0 => CapeChoice::visible(),
        _ => Arc::from([]),
    }
}

pub(super) fn category_icon(ui: &mut Ui, kind: usize, (cx, cy): (f32, f32), r: f32, color: Color) {
    let w = (r * 0.22).max(0.9);
    let at = |x: f32, y: f32| (cx + x * r, cy + y * r);
    match kind {
        0 => {
            let cape = [
                at(-0.45, -0.9),
                at(0.45, -0.9),
                at(0.85, 0.9),
                at(-0.85, 0.9),
            ];
            poly(ui, &cape, w, color);
            ui.line(at(-0.45, -0.55), at(0.45, -0.55), w, color);
        }
        1 => {
            for side in [-1.0_f32, 1.0] {
                let wing = [
                    at(side * 0.12, 0.5),
                    at(side * 0.5, -0.25),
                    at(side * 0.95, -0.85),
                    at(side * 0.8, 0.05),
                    at(side * 0.55, 0.7),
                ];
                for pair in wing.windows(2) {
                    ui.line(pair[0], pair[1], w, color);
                }
            }
        }
        2 => {
            let crown = [
                at(-0.55, 0.45),
                at(-0.55, -0.35),
                at(0.0, -0.8),
                at(0.55, -0.35),
                at(0.55, 0.45),
            ];
            for pair in crown.windows(2) {
                ui.line(pair[0], pair[1], w, color);
            }
            ui.line(at(-0.95, 0.45), at(0.95, 0.45), w, color);
        }
        3 => {
            ring(ui, (cx, cy), r * 0.9, w, 0.0, TAU, color);
            for x in [-0.33, 0.33] {
                let (ex, ey) = at(x, -0.2);
                ui.rect(ex - w / 2.0, ey - w / 2.0, w, w, color, w / 2.0);
            }
            ring(
                ui,
                (cx, cy + r * 0.05),
                r * 0.5,
                w,
                0.15 * PI,
                0.85 * PI,
                color,
            );
        }
        4 => {
            let shield = [
                at(-0.7, -0.8),
                at(0.7, -0.8),
                at(0.7, 0.1),
                at(0.0, 0.95),
                at(-0.7, 0.1),
            ];
            poly(ui, &shield, w, color);
        }
        6 => {
            ring(ui, (cx, cy + r * 0.35), r * 0.5, w, 0.0, TAU, color);
            for (x, y) in [(-0.75, -0.25), (-0.3, -0.75), (0.3, -0.75), (0.75, -0.25)] {
                let (px, py) = at(x, y);
                ui.rect(px - w, py - w, w * 2.0, w * 2.0, color, w);
            }
        }
        7 => {
            for (x, y, s) in [(-0.3, 0.1, 0.65), (0.55, -0.55, 0.35), (0.5, 0.6, 0.3)] {
                let c = at(x, y);
                let k = r * s;
                ui.line((c.0, c.1 - k), (c.0, c.1 + k), w, color);
                ui.line((c.0 - k, c.1), (c.0 + k, c.1), w, color);
            }
        }
        8 => {
            ring(ui, at(0.0, -0.7), r * 0.28, w, 0.0, TAU, color);
            ui.line(at(0.0, -0.4), at(0.0, 0.3), w, color);
            ui.line(at(-0.75, -0.55), at(0.0, -0.2), w, color);
            ui.line(at(0.0, -0.2), at(0.7, 0.05), w, color);
            ui.line(at(0.0, 0.3), at(-0.5, 0.95), w, color);
            ui.line(at(0.0, 0.3), at(0.55, 0.8), w, color);
        }
        _ => cosmetics_icon(ui, (cx, cy), r, color),
    }
}

pub(super) fn cape_art(
    ui: &mut Ui,
    choice: CapeChoice,
    center: (f32, f32),
    height: f32,
    opacity: f32,
) {
    let scale = ui.scale().max(1.0);
    let snap = |v: f32| (v * scale).round() / scale;
    if let Some(slot) = cosmetics::hd_face(choice) {
        let face_h = (height * scale).floor() / scale;
        let face_w = face_h * CAPE_W as f32 / CAPE_H as f32;
        ui.cape_face(
            snap(center.0 - face_w / 2.0),
            snap(center.1 - face_h / 2.0),
            face_w,
            face_h,
            slot,
            rgba(0xffffff, opacity),
        );
        return;
    }
    let unit = height / CAPE_H as f32;
    let left = center.0 - unit * CAPE_W as f32 / 2.0;
    let top = center.1 - height / 2.0;
    for &(px, py, span, color) in choice.thumbnail().iter() {
        let x = snap(left + f32::from(px) * unit);
        let y = snap(top + f32::from(py) * unit);
        ui.rect(
            x,
            y,
            snap(left + f32::from(px + span) * unit) - x,
            snap(top + f32::from(py + span) * unit) - y,
            rgba(color, opacity),
            0.0,
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PillIcon {
    Lock,
    Coin,
    Check,
    None,
}

fn icon_space(icon: PillIcon) -> f32 {
    if icon == PillIcon::None { 0.0 } else { 6.5 }
}

pub(super) fn pill_width(ui: &mut Ui, pill: &Pill<'_>) -> f32 {
    ui.text_width(pill.text, 4.6, Weight::SemiBold) + icon_space(pill.icon) + 11.0
}

pub(super) struct Pill<'a> {
    pub text: &'a str,
    pub color: Color,
    pub icon: PillIcon,
}

pub(super) struct CapeRow<'a> {
    pub hit: Hit,
    pub choice: CapeChoice,
    pub name: &'a str,
    pub status: &'a str,
    pub status_color: Color,
    pub pill: Option<Pill<'a>>,
    pub hat: Option<Arc<str>>,
    pub selected: bool,
    pub equipped: bool,
    pub open: bool,
    pub phase: f32,
}

impl ModMenu {
    pub(super) fn step_menu_clock(&mut self, dt: f32) {
        self.cape_clock = (self.cape_clock + dt) % 3600.0;
    }

    pub(super) fn cape_thumb(&self, ui: &mut Ui, choice: CapeChoice, rect: Rect) {
        let center = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
        if choice.thumbnail().is_empty() && choice.hd().is_none() {
            cosmetics_icon(ui, center, (rect.h * 0.16).max(3.0), self.palette.muted);
        } else {
            cape_art(ui, choice, center, rect.h * 0.92, 1.0);
        }
    }

    pub(super) fn hat_thumb(
        &mut self,
        ui: &mut Ui,
        hat: &Arc<str>,
        rect: Rect,
        view: Rect,
        (phase, hot): (f32, bool),
        gui_scale: f32,
    ) {
        let center = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
        if rect.y >= view.y && rect.y + rect.h <= view.y + view.h {
            let clock = self.cape_clock;
            let bob = (clock * 1.3 + phase).sin() * rect.h * BOB;
            let sway = (clock * 0.55 + phase).sin() * SWAY_DEGREES;
            let yaw = if hot { 0.0 } else { sway };
            self.float_hats.push(FloatHat::new(
                ui,
                (center.0, center.1 + bob),
                rect.h * 0.45,
                yaw,
                hat.clone(),
                gui_scale,
            ));
        } else {
            cosmetics_icon(ui, center, (rect.h * 0.16).max(3.0), self.palette.muted);
        }
    }

    fn draw_hat_row(
        &mut self,
        ui: &mut Ui,
        row: Rect,
        view: Rect,
        n: usize,
        hats: &[Arc<crate::model_cosmetics::ModelItem>],
        gui_scale: f32,
    ) {
        let muted = self.palette.muted;
        let worn = crate::model_cosmetics::effective_hat();
        let item = n.checked_sub(1).and_then(|at| hats.get(at));
        let (label, key) = match item {
            Some(item) => (item.label.clone(), Some(item.item.clone())),
            None => (Arc::<str>::from("No hat"), None),
        };
        let open = key.as_deref().is_none_or(hat_unlocked);
        let equipped = key.as_deref() == worn.as_deref();
        let (status, color) = if equipped {
            (Arc::<str>::from("Equipped"), self.palette.accent_text)
        } else if !open {
            let locked = item.map_or_else(|| Arc::<str>::from(""), |item| item.locked.clone());
            (locked, alpha(muted, 0.8))
        } else if item.is_some() {
            (Arc::<str>::from("Owned"), alpha(muted, 0.8))
        } else {
            (Arc::<str>::from("Wear no hat"), alpha(muted, 0.8))
        };
        let spec = CapeRow {
            hit: Hit::Hat(n),
            choice: CapeChoice::NONE,
            name: &label,
            status: &status,
            status_color: color,
            pill: None,
            hat: key,
            selected: self.locker_hat.as_deref() == item.map(|item| &*item.item),
            equipped,
            open,
            phase: n as f32 * 1.7 + 0.8,
        };
        self.draw_cape_row(ui, row, view, &spec, gui_scale);
    }

    pub(super) fn draw_pill(&self, ui: &mut Ui, right: f32, cy: f32, pill: &Pill<'_>) -> f32 {
        let size = 4.6;
        let height = 11.0;
        let icon_w = icon_space(pill.icon);
        let width = pill_width(ui, pill);
        let x = right - width;
        ui.rect(
            x,
            cy - height / 2.0,
            width,
            height,
            alpha(pill.color, 0.16),
            height / 2.0,
        );
        let icon = (x + 6.0, cy);
        match pill.icon {
            PillIcon::Lock => lock_icon(ui, (icon.0, icon.1 + 0.4), 1.9, pill.color),
            PillIcon::Coin => {
                let d = 5.0;
                ui.rect(icon.0 - d / 2.0, cy - d / 2.0, d, d, rgb(COIN), d / 2.0);
                let inner = d * 0.5;
                ui.rect(
                    icon.0 - inner / 2.0,
                    cy - inner / 2.0,
                    inner,
                    inner,
                    rgb(COIN_RIM),
                    inner / 2.0,
                );
            }
            PillIcon::None => {}
            PillIcon::Check => {
                ui.line(
                    (icon.0 - 1.8, cy),
                    (icon.0 - 0.5, cy + 1.4),
                    0.9,
                    pill.color,
                );
                ui.line(
                    (icon.0 - 0.5, cy + 1.4),
                    (icon.0 + 2.0, cy - 1.6),
                    0.9,
                    pill.color,
                );
            }
        }
        let ty = cy - ui.line_height(size) / 2.0;
        ui.text(
            x + 5.5 + icon_w,
            ty,
            pill.text,
            size,
            Weight::SemiBold,
            pill.color,
        );
        width
    }

    pub(super) fn draw_cape_row(
        &mut self,
        ui: &mut Ui,
        row: Rect,
        view: Rect,
        spec: &CapeRow<'_>,
        gui_scale: f32,
    ) {
        let accent = self.palette.accent;
        let hot = self.is_hovered(spec.hit);
        ui.rect(
            row.x,
            row.y,
            row.w,
            row.h,
            tile(hot || spec.selected || spec.equipped),
            TILE_RADIUS,
        );
        let well = Rect::new(row.x, row.y, row.w, row.h * 0.66);
        if self.is_focused(spec.hit) {
            outline(ui, row, accent, TILE_RADIUS);
        }
        let thumb = Rect::new(well.x + 2.0, well.y + 2.0, well.w - 4.0, well.h - 4.0);
        if let Some(hat) = &spec.hat {
            self.hat_thumb(ui, hat, thumb, view, (spec.phase, hot), gui_scale);
        } else {
            self.cape_thumb(ui, spec.choice, thumb);
        }
        if !spec.open && spec.pill.is_none() {
            lock_icon(
                ui,
                (well.x + well.w - 8.0, well.y + 8.0),
                2.4,
                rgba(0xffffff, 0.7),
            );
        }

        let (name_size, state_size) = (5.8, 4.6);
        let text_x = row.x + 6.0;
        let text_w = (row.w - 12.0).max(0.0);
        let mut y = well.y + well.h + 3.0;
        let name = fit(ui, spec.name, name_size, Weight::SemiBold, text_w);
        let bright = spec.open || spec.pill.is_some();
        let name_color = if bright { rgb(TEXT) } else { rgb(0xc7d2e4) };
        ui.text(text_x, y, &name, name_size, Weight::SemiBold, name_color);
        y += ui.line_height(name_size) + 3.0;
        let mut right = row.x + row.w - 6.0;
        if let Some(pill) = &spec.pill {
            right -= self.draw_pill(ui, right, y + 5.0, pill) + 4.0;
        }
        let status = fit(
            ui,
            spec.status,
            state_size,
            Weight::Regular,
            (right - text_x).max(0.0),
        );
        let sy = y + (10.0 - ui.line_height(state_size)) / 2.0;
        ui.text(
            text_x,
            sy,
            &status,
            state_size,
            Weight::Regular,
            spec.status_color,
        );
        self.push(row, spec.hit);
    }

    pub(super) fn draw_locker(&mut self, ui: &mut Ui, body: Rect, mods: &Mods, gui_scale: f32) {
        let list_w = (body.w * LIST_SHARE)
            .clamp(LIST_MIN_W, LIST_MAX_W)
            .min(body.w)
            .floor();
        let categories = Rect::new(body.x, body.y, CATEGORY_W.min(body.w / 3.0), body.h);
        let list = Rect::new(body.x + body.w - list_w, body.y, list_w, body.h);
        let stage_x = categories.x + categories.w + COLUMN_GAP;
        let stage = Rect::new(
            stage_x,
            body.y,
            (list.x - COLUMN_GAP - stage_x).max(0.0),
            body.h,
        );
        self.draw_locker_categories(ui, categories);
        self.draw_locker_list(ui, list, gui_scale);
        self.draw_locker_stage(ui, stage, gui_scale, mods.cosmetics_allowed());
        ui.split_for_models();
    }

    fn draw_locker_categories(&mut self, ui: &mut Ui, col: Rect) {
        let muted = self.palette.muted;
        let mut y = col.y;
        for (i, (label, _)) in TABS.iter().enumerate() {
            let hit = Hit::LockerTab(i);
            let row = Rect::new(col.x, y, col.w, CATEGORY_H);
            let active = self.locker_tab == i;
            if active {
                ui.rect(row.x, row.y, row.w, row.h, self.palette.control, 5.0);
            } else if self.is_hovered(hit) {
                ui.rect(row.x, row.y, row.w, row.h, self.palette.card_hover, 5.0);
            }
            if self.is_focused(hit) {
                outline(ui, row, self.palette.accent, 5.0);
            }
            let color = if active || self.is_hovered(hit) {
                rgb(TEXT)
            } else {
                muted
            };
            let kind = TAB_ICONS[i.min(TAB_ICONS.len() - 1)];
            category_icon(ui, kind, (row.x + 9.0, row.y + row.h / 2.0), 4.6, color);
            let ty = row.y + (row.h - ui.line_height(5.8)) / 2.0;
            ui.text(row.x + 18.0, ty, label, 5.8, Weight::SemiBold, color);
            let number = owned_count(i).to_string();
            let w = ui.text_width(&number, 4.8, Weight::Regular);
            let ny = row.y + (row.h - ui.line_height(4.8)) / 2.0;
            ui.text(
                row.x + row.w - w - 6.0,
                ny,
                &number,
                4.8,
                Weight::Regular,
                muted,
            );
            self.push(row, hit);
            y += CATEGORY_H + 2.0;
        }
        for (label, kind) in SOON_TOP {
            let row = Rect::new(col.x, y, col.w, CATEGORY_H);
            self.draw_soon_row(ui, row, label, kind);
            y += CATEGORY_H + 2.0;
        }
        let bottom = col.y + col.h - CATEGORY_H;
        self.draw_soon_row(
            ui,
            Rect::new(col.x, bottom.max(y), col.w, CATEGORY_H),
            SOON_BOTTOM,
            5,
        );
    }

    fn draw_soon_row(&self, ui: &mut Ui, row: Rect, label: &str, kind: usize) {
        let dim = alpha(self.palette.muted, 0.5);
        category_icon(ui, kind, (row.x + 9.0, row.y + row.h / 2.0), 4.6, dim);
        let ty = row.y + (row.h - ui.line_height(5.8)) / 2.0;
        ui.text(row.x + 18.0, ty, label, 5.8, Weight::SemiBold, dim);
        let w = ui.text_width("soon", 4.2, Weight::Regular);
        let sy = row.y + (row.h - ui.line_height(4.2)) / 2.0;
        ui.text(
            row.x + row.w - w - 6.0,
            sy,
            "soon",
            4.2,
            Weight::Regular,
            alpha(self.palette.muted, 0.4),
        );
    }

    fn draw_locker_list(&mut self, ui: &mut Ui, col: Rect, gui_scale: f32) {
        let muted = self.palette.muted;
        let footer_h = 16.0;
        let list = Rect::new(col.x, col.y, col.w, (col.h - footer_h - 4.0).max(0.0));
        let tab = self.locker_tab.min(TABS.len() - 1);
        let choices = items(tab);
        let hats = crate::model_cosmetics::items();
        let total = if tab == 0 {
            choices.len()
        } else {
            hats.len() + 1
        };
        let columns = (((list.w - 4.0 + ROW_GAP) / (TILE_W + ROW_GAP)).floor() as usize).max(1);
        let row_w = (list.w - 4.0 - (columns - 1) as f32 * ROW_GAP) / columns as f32;
        let lines = total.div_ceil(columns);
        let content = (lines as f32 * (TILE_H + ROW_GAP) - ROW_GAP).max(0.0);
        self.list_scroll.set_max(content - list.h);
        let offset = self.list_scroll.offset();
        let equipped = cosmetics::effective();
        self.set_clip(ui, Some(list));
        for n in 0..total {
            let row = Rect::new(
                list.x + (n % columns) as f32 * (row_w + ROW_GAP),
                list.y + (n / columns) as f32 * (TILE_H + ROW_GAP) - offset,
                row_w,
                TILE_H,
            );
            if row.y + row.h < list.y || row.y > list.y + list.h {
                continue;
            }
            if tab != 0 {
                self.draw_hat_row(ui, row, list, n, &hats, gui_scale);
                continue;
            }
            let Some(&choice) = choices.get(n) else {
                continue;
            };
            let open = cosmetics::unlocked(choice);
            let is_equipped = choice == equipped;
            let (status, color) = if is_equipped {
                (Arc::<str>::from("Equipped"), self.palette.accent_text)
            } else if open {
                (
                    if choice == CapeChoice::NONE {
                        Arc::<str>::from("Wear no cape")
                    } else {
                        Arc::<str>::from("Owned")
                    },
                    alpha(muted, 0.8),
                )
            } else {
                (choice.locked_hint(), alpha(muted, 0.8))
            };
            let label = choice.label();
            let spec = CapeRow {
                hit: Hit::Cape(choice),
                choice,
                name: &label,
                status: &status,
                status_color: color,
                pill: None,
                hat: None,
                selected: choice == self.locker_pick,
                equipped: is_equipped,
                open,
                phase: n as f32 * 1.7,
            };
            self.draw_cape_row(ui, row, list, &spec, gui_scale);
        }
        self.set_clip(ui, None);
        self.scrollbar(
            ui,
            Rect::new(list.x + list.w - 2.5, list.y, 2.5, list.h),
            self.list_scroll,
            content,
        );

        let footer = Rect::new(col.x, col.y + col.h - footer_h, col.w, footer_h);
        let hit = Hit::Redeem;
        let hovered = self.is_hovered(hit);
        let size = 5.2;
        let ty = footer.y + (footer.h - ui.line_height(size)) / 2.0;
        ui.text(
            footer.x + 6.0,
            ty,
            "Have a code?",
            size,
            Weight::Regular,
            muted,
        );
        let lead = ui.text_width("Have a code? ", size, Weight::Regular);
        let color = if hovered {
            rgb(TEXT)
        } else {
            self.palette.accent_text
        };
        ui.text(
            footer.x + 6.0 + lead,
            ty,
            "Redeem",
            size,
            Weight::SemiBold,
            color,
        );
        if self.is_focused(hit) {
            outline(ui, footer, self.palette.accent, 4.0);
        }
        self.push(footer, hit);
    }

    fn draw_locker_stage(&mut self, ui: &mut Ui, stage: Rect, gui_scale: f32, allowed: bool) {
        let muted = self.palette.muted;
        let hats_tab = self.locker_tab == 1;
        let shown = match self.hovered {
            Some(Hit::Cape(choice)) if !hats_tab => choice,
            _ if hats_tab => cosmetics::effective(),
            _ => self.locker_pick,
        };
        let shown_hat = if !hats_tab {
            crate::model_cosmetics::effective_hat()
        } else if let Some(Hit::Hat(n)) = self.hovered {
            n.checked_sub(1).and_then(|at| {
                crate::model_cosmetics::items()
                    .get(at)
                    .map(|m| m.item.clone())
            })
        } else {
            self.locker_hat.clone()
        };
        let hat_item = shown_hat
            .as_deref()
            .filter(|_| hats_tab)
            .and_then(crate::model_cosmetics::get);
        let open = if hats_tab {
            shown_hat.as_deref().is_none_or(hat_unlocked)
        } else {
            cosmetics::unlocked(shown)
        };
        self.preview_hat = shown_hat;
        let picked = self.locker_pick;
        let code = !hats_tab && !cosmetics::unlocked(picked) && picked.offer() == Some(Offer::Code);
        let name_size = 7.4;
        let hint_size = 5.0;
        let info_h = ui.line_height(name_size)
            + 2.0
            + ui.line_height(hint_size)
            + if code { 8.0 + STORE_BUTTON_H } else { 0.0 }
            + if allowed {
                0.0
            } else {
                4.0 + ui.line_height(4.8)
            };
        let model = Rect::new(
            stage.x,
            stage.y,
            stage.w,
            (stage.h - info_h - 10.0).max(0.0),
        );
        let center_x = model.x + model.w / 2.0;
        let room = if self.preview_hat.is_some() {
            0.68
        } else {
            0.9
        };
        let model_h = (model.h * room).min(model.w * 1.6);
        self.push(model, Hit::LockerStage);
        self.locker_preview = Some(LockerPreview::new(
            ui,
            (center_x, model.y + model.h * 0.96),
            model_h,
            self.locker_yaw,
            shown,
            gui_scale,
        ));

        let mut y = model.y + model.h + 10.0;
        let line = |ui: &mut Ui, y: f32, text: &str, size: f32, weight: Weight, color: Color| {
            let text = fit(ui, text, size, weight, stage.w);
            let w = ui.text_width(&text, size, weight);
            ui.text(center_x - w / 2.0, y, &text, size, weight, color);
        };
        let (title, hint) = match (&hat_item, hats_tab) {
            (Some(item), _) => (
                item.label.clone(),
                if open {
                    item.hint.clone()
                } else {
                    item.locked.clone()
                },
            ),
            (None, true) => (Arc::<str>::from("No hat"), Arc::<str>::from("Wear no hat")),
            (None, false) => (
                shown.label(),
                if open {
                    shown.hint()
                } else {
                    shown.locked_hint()
                },
            ),
        };
        line(ui, y, &title, name_size, Weight::SemiBold, rgb(TEXT));
        y += ui.line_height(name_size) + 2.0;
        line(ui, y, &hint, hint_size, Weight::Regular, muted);
        y += ui.line_height(hint_size);
        if code {
            let button = Rect::new(
                center_x - ENTER_CODE_W / 2.0,
                y + 8.0,
                ENTER_CODE_W,
                STORE_BUTTON_H,
            );
            self.button(ui, button, Hit::CapeButton(picked), "Enter code", true);
            y = button.y + button.h;
        }
        if !allowed {
            line(ui, y + 4.0, SERVER_NOTE, 4.8, Weight::Regular, rgb(DANGER));
        }
    }
}
