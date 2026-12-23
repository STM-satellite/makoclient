use std::time::Instant;

use mako_assets::{
    GUI_ANVIL, GUI_BEACON, GUI_BREWING, GUI_CHEST, GUI_CRAFTING, GUI_CREATIVE_INVENTORY,
    GUI_CREATIVE_ITEMS, GUI_CREATIVE_SEARCH, GUI_CREATIVE_TABS, GUI_DISPENSER, GUI_ENCHANTING,
    GUI_FURNACE, GUI_HOPPER, GUI_INVENTORY, GUI_VILLAGER, GuiSheet,
};
use mako_inventory::creative::{self, Creative, KeyPress, Tooltips};
use mako_inventory::progress::{self, AnvilCost, RowState};
use mako_inventory::text_edit::{Clipboard, EditKey};
use mako_inventory::{Kind, Session, TABS};
use mako_protocol::play::ClientPacket;
use mako_protocol::play::serverbound::EnchantItem;
use mako_render::{BookAnim, BookPose, INVENTORY_MODEL_SCALE, Ui, rgb, rgba};
use mako_world::{Effect, Effects, Inventory, ItemStack};

use crate::anvil::AnvilField;
use crate::beacon_ui::{self, Action, Button};
use crate::chat::{self, Translations};
use crate::enchant_ui::{self, Hint, NameParts};
use crate::font::BitmapFont;
use crate::items::ItemIcons;
use crate::net::WindowUpdate;
use crate::text_field::{self, FieldView};
use crate::tooltip::{self, TooltipScroll};
use crate::trade_ui;

const TEXT: u32 = 0x404040;
const WHITE: u32 = 0xffffff;
const SHEET_BOTTOM: f32 = 126.0;
const CHEST_BOTTOM_HEIGHT: f32 = 96.0;
const PLAYER_ANCHOR: (f32, f32) = (51.0, 75.0);
const PLAYER_EYE_LIFT: f32 = 50.0;
const EFFECT_PANEL: (f32, f32) = (140.0, 32.0);
const EFFECT_PANEL_UV: (f32, f32) = (0.0, 166.0);
const EFFECT_ICON_SIZE: f32 = 18.0;
const EFFECT_ICON_UV: (f32, f32) = (0.0, 198.0);
const EFFECT_ICON_COLUMNS: u8 = 8;
const EFFECT_OFFSET: (f32, f32) = (-124.0, 0.0);
const EFFECT_TEXT_OFFSET: (f32, f32) = (28.0, 6.0);
const EFFECT_DURATION_COLOR: u32 = 0x7f7f7f;
const EFFECT_STEP: i32 = 33;
const ANVIL_FIELD: (i32, i32, i32, i32) = (62, 24, 103, 12);
const ANVIL_FIELD_SHEET_V: f32 = 166.0;
const ANVIL_DISABLED: u32 = 0x707070;
const ANVIL_NAME_UNITS: usize = 40;
const CREATIVE_MODEL_SCALE: f32 = 20.0;
const BEACON_TEXT: u32 = 0xe0e0e0;
const TRADE_TOOLTIP: usize = 100;
const KNOB_U: f32 = 232.0;
const BOOK_ANCHOR: (f32, f32) = (30.0, 18.0);

fn seed_from_clock() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as i64)
}

const ENCHANT_NAME_X: f32 = 62.0;
const ENCHANT_NAME_WIDTH: f32 = 86.0;
const ENCHANT_TEXT: u32 = 0x685e4a;
const ENCHANT_HOVER: u32 = 0xffff80;
const ENCHANT_DISABLED: u32 = 0x342f25;
const EFFECT_STACK_LIMIT: usize = 5;
const EFFECT_STACK_SPAN: i32 = 132;
const EFFECT_INFINITE_TICKS: i32 = 32767;
const TICKS_PER_SECOND: i32 = 20;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerPreview {
    pub anchor: (f32, f32),
    pub mouse: (f32, f32),
    pub scale: f32,
}

pub struct ContainerUi {
    session: Session,
    creative: Creative,
    creative_mode: bool,
    level: i32,
    title: String,
    mouse: (i32, i32),
    screen: (i32, i32),
    shift: bool,
    ctrl: bool,
    started: Instant,
    book: BookAnim<(u16, i16)>,
    book_anchor: Option<(f32, f32)>,
    dragging: bool,
    anvil: AnvilField,
    search_view: FieldView,
    tooltip_scroll: TooltipScroll,
    clicked: bool,
    center_inventory: bool,
}

fn sheet_for(kind: Kind) -> GuiSheet {
    match kind {
        Kind::Player => GUI_INVENTORY,
        Kind::Chest => GUI_CHEST,
        Kind::Hopper => GUI_HOPPER,
        Kind::Dispenser => GUI_DISPENSER,
        Kind::Furnace => GUI_FURNACE,
        Kind::Crafting => GUI_CRAFTING,
        Kind::Anvil => GUI_ANVIL,
        Kind::Enchanting => GUI_ENCHANTING,
        Kind::Brewing => GUI_BREWING,
        Kind::Merchant => GUI_VILLAGER,
        Kind::Beacon => GUI_BEACON,
    }
}

impl ContainerUi {
    pub fn new() -> Self {
        Self {
            session: Session::new(),
            creative: Creative::new(),
            creative_mode: false,
            level: 0,
            title: String::new(),
            mouse: (0, 0),
            screen: (427, 240),
            shift: false,
            ctrl: false,
            started: Instant::now(),
            book: BookAnim::new(seed_from_clock()),
            book_anchor: None,
            dragging: false,
            anvil: AnvilField::new(),
            search_view: FieldView::default(),
            tooltip_scroll: TooltipScroll::default(),
            clicked: false,
            center_inventory: false,
        }
    }

    pub fn settle_book(&mut self, ticks: u32) {
        let offers = (0..3).any(|row| self.session.property(row) != 0);
        self.book.settle(None, offers, ticks);
    }

    pub fn book(&self) -> Option<((f32, f32), BookPose)> {
        self.book_anchor.map(|anchor| (anchor, self.book.pose()))
    }

    pub fn is_open(&self) -> bool {
        self.creative.is_open() || self.session.is_open()
    }

    pub fn reset(&mut self) {
        self.session.reset();
        self.creative.reset();
        self.title.clear();
        self.dragging = false;
        self.anvil.reset();
    }

    fn sync_anvil(&mut self, inv: &Inventory, lang: &Translations) -> Vec<ClientPacket> {
        if !self.session.is_open() || self.session.window().layout.kind != Kind::Anvil {
            self.anvil.reset();
            return Vec::new();
        }
        let stack = self.session.window().stack(inv, 0).cloned();
        self.anvil.sync(stack.as_ref(), lang)
    }

    fn anvil_open(&self) -> bool {
        self.session.is_open() && self.session.window().layout.kind == Kind::Anvil
    }

    pub fn set_level(&mut self, level: i32) {
        self.level = level;
    }

    pub fn set_creative(&mut self, creative: bool, inv: &mut Inventory) -> Vec<ClientPacket> {
        self.creative_mode = creative;
        self.session.set_creative(creative);
        let inventory_shown = self.session.is_open() && self.session.window().id == 0;
        if creative && inventory_shown {
            self.session.server_close(inv);
            self.dragging = false;
            return self.creative.show(inv);
        }
        if !creative && self.creative.is_open() {
            self.creative.server_close();
            self.session.show_inventory();
        }
        Vec::new()
    }

    pub fn set_shift(&mut self, down: bool) {
        self.shift = down;
    }

    #[cfg(test)]
    pub fn shift_down(&self) -> bool {
        self.shift
    }

    pub fn set_ctrl(&mut self, down: bool) {
        self.ctrl = down;
    }

    #[cfg(test)]
    pub fn ctrl_down(&self) -> bool {
        self.ctrl
    }

    #[cfg(test)]
    pub fn hover_slot(&mut self, slot: usize) {
        let window = self.session.window();
        let spec = &window.layout.slots[slot];
        let (x, y) = (
            window.origin.0 + i32::from(spec.x) + 8,
            window.origin.1 + i32::from(spec.y) + 8,
        );
        self.mouse = (x, y);
    }

    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    pub fn apply(
        &mut self,
        inv: &mut Inventory,
        updates: Vec<WindowUpdate>,
        lang: &Translations,
    ) -> Vec<ClientPacket> {
        let mut out = Vec::new();
        for update in updates {
            match update {
                WindowUpdate::Joined => self.reset(),
                WindowUpdate::SetSlot {
                    window_id: -1,
                    item,
                    ..
                } if self.creative.is_open() => self.creative.set_cursor(item),
                WindowUpdate::SetSlot {
                    window_id,
                    slot,
                    item,
                } => self.session.server_set_slot(inv, window_id, slot, item),
                WindowUpdate::Items { window_id, items } => {
                    self.session.server_window_items(inv, window_id, items);
                }
                WindowUpdate::Open {
                    id,
                    kind,
                    title,
                    slots,
                } => {
                    self.creative.server_close();
                    if self.session.server_open(inv, id, &kind, usize::from(slots)) {
                        self.title = chat::plain(&chat::parse(&title, lang));
                    }
                }
                WindowUpdate::Close => {
                    self.creative.server_close();
                    self.session.server_close(inv);
                }
                WindowUpdate::Property {
                    window_id,
                    property,
                    value,
                } => self.session.server_property(window_id, property, value),
                WindowUpdate::Trades { window_id, trades } => {
                    self.session.server_trades(window_id, trades);
                }
                WindowUpdate::Confirm { window_id: 0, .. } => {}
                WindowUpdate::Confirm {
                    window_id,
                    action,
                    accepted,
                } => out.extend(self.session.server_confirm(window_id, action, accepted)),
            }
        }
        out.extend(self.sync_anvil(inv, lang));
        out
    }

    pub fn set_local(&mut self, local: bool) {
        self.session.set_local(local);
    }

    pub fn open_local(
        &mut self,
        inv: &mut Inventory,
        id: u8,
        kind: &str,
        title: &str,
        contents: Vec<Option<ItemStack>>,
        lang: &Translations,
    ) -> bool {
        if self.is_open() {
            return false;
        }
        self.dragging = false;
        let opened = self.session.server_open(inv, id, kind, contents.len());
        if !opened {
            return false;
        }
        self.title = chat::plain(&chat::parse(title, lang));
        if let Some(window) = self.session.container_mut() {
            for (slot, stack) in window.container.iter_mut().zip(contents) {
                *slot = stack;
            }
        }
        true
    }

    pub fn local_window(&self) -> Option<&mako_inventory::Window> {
        self.session
            .is_open()
            .then(|| self.session.window())
            .filter(|window| window.id != 0)
    }

    pub fn local_window_mut(&mut self) -> Option<&mut mako_inventory::Window> {
        self.session.container_mut()
    }

    pub fn set_window_property(&mut self, window_id: u8, property: i16, value: i16) {
        self.session.server_property(window_id, property, value);
    }

    #[cfg(test)]
    pub fn property(&self, index: usize) -> i16 {
        self.session.property(index)
    }

    pub fn take_dropped(&mut self) -> Vec<ItemStack> {
        self.session.take_dropped()
    }

    pub fn take_returned(&mut self) -> Vec<ItemStack> {
        self.session.take_returned()
    }

    pub fn take_closed(&mut self) -> Option<mako_inventory::Window> {
        self.session.take_closed()
    }

    pub fn close_local(&mut self, inv: &mut Inventory) {
        self.creative.server_close();
        self.session.server_close(inv);
    }

    pub fn open_inventory(&mut self, inv: &Inventory) -> Vec<ClientPacket> {
        if self.is_open() {
            return Vec::new();
        }
        if self.creative_mode {
            self.creative.open(inv)
        } else {
            self.session.open_inventory()
        }
    }

    pub fn mouse_moved(&mut self, x: f32, y: f32) {
        self.mouse = (x.floor() as i32, y.floor() as i32);
    }

    pub fn drag(&mut self, inv: &Inventory) {
        if !self.dragging {
            return;
        }
        if self.creative.is_open() {
            let (x, y) = self.creative_mouse();
            self.creative.mouse_drag(inv, x, y);
        } else {
            self.session.mouse_drag(inv, self.mouse.0, self.mouse.1);
        }
    }

    pub fn mouse_button(
        &mut self,
        inv: &mut Inventory,
        button: i32,
        pressed: bool,
        lang: &Translations,
    ) -> Vec<ClientPacket> {
        let mut out = self.press_button(inv, button, pressed);
        out.extend(self.sync_anvil(inv, lang));
        out
    }

    fn press_button(
        &mut self,
        inv: &mut Inventory,
        button: i32,
        pressed: bool,
    ) -> Vec<ClientPacket> {
        if pressed && button == 0 && self.anvil_open() {
            let window = self.session.window();
            let (fx, fy) = (
                window.origin.0 + ANVIL_FIELD.0,
                window.origin.1 + ANVIL_FIELD.1,
            );
            if (fx..fx + ANVIL_FIELD.2).contains(&self.mouse.0)
                && (fy..fy + ANVIL_FIELD.3).contains(&self.mouse.1)
            {
                self.anvil.click((self.mouse.0 - fx) as f32);
            }
        }
        if self.creative.is_open() {
            if button == 0 {
                self.dragging = pressed;
            }
            let (x, y) = self.creative_mouse();
            return if pressed {
                self.creative
                    .mouse_press(inv, x, y, button, self.shift, self.now_ms())
            } else {
                self.creative.mouse_release(inv, x, y, button, self.shift)
            };
        }
        let (x, y) = self.mouse;
        if pressed
            && button == 0
            && let Some(row) = self.enchant_row_at(inv)
        {
            return vec![ClientPacket::EnchantItem(EnchantItem {
                window_id: self.session.window_id(),
                enchantment: row as u8,
            })];
        }
        if pressed
            && button == 0
            && let Some(out) = self.press_window_button(inv)
        {
            return out;
        }
        if pressed {
            self.dragging = true;
            let now = self.now_ms();
            self.session.mouse_press(inv, x, y, button, self.shift, now)
        } else {
            self.dragging = false;
            self.session.mouse_release(inv, x, y, button, self.shift)
        }
    }

    pub fn take_clicked(&mut self) -> bool {
        std::mem::take(&mut self.clicked)
    }

    fn window_mouse(&self) -> (i32, i32) {
        let (ox, oy) = self.session.window().origin;
        (self.mouse.0 - ox, self.mouse.1 - oy)
    }

    fn beacon_buttons(&self, inv: &Inventory) -> Vec<Button> {
        let property = |i: usize| self.session.property(i);
        beacon_ui::buttons(
            property(beacon_ui::LEVELS),
            property(beacon_ui::PRIMARY),
            property(beacon_ui::SECONDARY),
            self.session.window().stack(inv, 0).is_some(),
        )
    }

    fn press_window_button(&mut self, inv: &mut Inventory) -> Option<Vec<ClientPacket>> {
        if !self.session.is_open() {
            return None;
        }
        let mouse = self.window_mouse();
        match self.session.window().layout.kind {
            Kind::Merchant => {
                let forward = trade_ui::button_at(mouse)?;
                let Some(index) = self.session.step_trade(inv, forward) else {
                    return Some(Vec::new());
                };
                self.clicked = true;
                Some(vec![trade_ui::select_packet(index)])
            }
            Kind::Beacon => {
                let button = beacon_ui::hovered(&self.beacon_buttons(inv), mouse)?;
                if !button.enabled || button.selected {
                    return Some(Vec::new());
                }
                self.clicked = true;
                let id = self.session.window_id();
                match button.action {
                    Action::Primary(effect) => {
                        self.session
                            .server_property(id, beacon_ui::PRIMARY as i16, effect);
                    }
                    Action::Secondary(effect) => {
                        self.session
                            .server_property(id, beacon_ui::SECONDARY as i16, effect);
                    }
                    Action::Confirm => {
                        let packet = beacon_ui::packet(
                            self.session.property(beacon_ui::PRIMARY),
                            self.session.property(beacon_ui::SECONDARY),
                        );
                        self.session.server_close(inv);
                        return Some(vec![packet]);
                    }
                    Action::Cancel => self.session.server_close(inv),
                }
                Some(Vec::new())
            }
            _ => None,
        }
    }

    fn enchant_row_at(&self, inv: &Inventory) -> Option<usize> {
        let window = self.session.window();
        if window.layout.kind != Kind::Enchanting {
            return None;
        }
        let (ox, oy) = (window.origin.0, window.origin.1);
        let (x, y) = (self.mouse.0 - ox, self.mouse.1 - oy);
        let lapis = window
            .stack(inv, 1)
            .map_or(0, |stack| i32::from(stack.count));
        (0..3usize).find(|&row| {
            let top = 14 + 19 * row as i32;
            (60..168).contains(&x)
                && (top..top + 19).contains(&y)
                && progress::enchant_row_state(
                    row,
                    self.session.property(row),
                    self.level,
                    self.creative_mode,
                    lapis,
                ) == RowState::Available
        })
    }

    pub fn key(
        &mut self,
        inv: &mut Inventory,
        press: KeyPress,
        lang: &Translations,
    ) -> Vec<ClientPacket> {
        if self.creative.is_open() {
            let (x, y) = self.creative_mouse();
            let focus = self.creative.slot_at(x, y);
            let press = KeyPress {
                ctrl: self.ctrl,
                ..press
            };
            return self
                .creative
                .key_pressed(inv, press, focus, &ClientTooltips { lang });
        }
        if self.anvil_open()
            && let Some(ch) = press.text.filter(|c| *c >= ' ' && *c != '\u{7f}')
        {
            let stack = self.session.window().stack(inv, 0).cloned();
            return self
                .anvil
                .typed(ch.encode_utf8(&mut [0; 4]), stack.as_ref(), lang);
        }
        if self.anvil_open() && press.backspace {
            return self.edit(inv, EditKey::Backspace, &mut NoClipboard, lang);
        }
        let focus = self.session.window().slot_at(self.mouse.0, self.mouse.1);
        self.session.key_pressed(inv, press.key, self.ctrl, focus)
    }

    pub fn edit(
        &mut self,
        inv: &Inventory,
        key: EditKey,
        clipboard: &mut dyn Clipboard,
        lang: &Translations,
    ) -> Vec<ClientPacket> {
        let (word, select) = (self.ctrl, self.shift);
        if self.creative.is_open() {
            self.creative
                .edit_key(key, word, select, clipboard, &ClientTooltips { lang });
            return Vec::new();
        }
        if self.anvil_open() {
            let stack = self.session.window().stack(inv, 0).cloned();
            return self
                .anvil
                .edit_key(key, word, select, clipboard, stack.as_ref(), lang);
        }
        Vec::new()
    }

    pub fn wheel(&mut self, notches: i32) {
        if !self.tooltip_scroll.wheel(notches) {
            self.creative.wheel(notches);
        }
    }

    pub fn set_tooltip_scroll(&mut self, lines_per_notch: Option<u32>) {
        self.tooltip_scroll.configure(lines_per_notch);
    }

    /// Keeps the inventory centred instead of shifting it right for the potion effects.
    pub fn set_center_inventory(&mut self, center: bool) {
        self.center_inventory = center;
    }

    pub fn wants_text(&self) -> bool {
        (self.creative.is_open() && self.creative.tab() == creative::SEARCH_TAB)
            || self.anvil_open()
    }

    pub fn set_creative_tab(&mut self, tab: usize) {
        self.creative.switch_tab(tab);
    }

    pub fn set_creative_search(&mut self, text: String, lang: &Translations) {
        self.creative.set_search(text, &ClientTooltips { lang });
    }

    fn creative_mouse(&self) -> (i32, i32) {
        let (w, h) = (self.screen.0, self.screen.1);
        let ox = (w - creative::WIDTH) / 2;
        let oy = (h - creative::HEIGHT) / 2;
        (self.mouse.0 - ox, self.mouse.1 - oy)
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        font: &BitmapFont,
        inv: &Inventory,
        icons: &ItemIcons,
        lang: &Translations,
        effects: &Effects,
    ) -> Option<PlayerPreview> {
        self.tooltip_scroll.begin_frame();
        let preview = self.draw_screen(ui, font, inv, icons, lang, effects);
        self.tooltip_scroll.end_frame();
        preview
    }

    fn draw_screen(
        &mut self,
        ui: &mut Ui,
        font: &BitmapFont,
        inv: &Inventory,
        icons: &ItemIcons,
        lang: &Translations,
        effects: &Effects,
    ) -> Option<PlayerPreview> {
        let (w, h) = ui.size();
        self.screen = (w as i32, h as i32);
        if self.creative.is_open() {
            return self.draw_creative(ui, font, inv, icons, lang);
        }
        if !self.session.is_open() {
            return None;
        }
        let mut preview = None;
        self.session
            .set_effects_shown(!effects.is_empty() && !self.center_inventory);
        self.session.set_screen_size(w as i32, h as i32);
        ui.rect(0.0, 0.0, w, h, rgba(0x101010, 0.75), 0.0);
        let window = self.session.window();
        let (ox, oy) = (window.origin.0 as f32, window.origin.1 as f32);
        let (gw, gh) = (
            f32::from(window.layout.width),
            f32::from(window.layout.height),
        );
        let sheet = sheet_for(window.layout.kind);
        let (sx, sy) = (sheet.x as f32, sheet.y as f32);
        if window.layout.kind == Kind::Chest {
            let top = gh - CHEST_BOTTOM_HEIGHT;
            ui.sprite(ox, oy, gw, top, [sx, sy, gw, top], rgb(WHITE));
            ui.sprite(
                ox,
                oy + top,
                gw,
                CHEST_BOTTOM_HEIGHT,
                [sx, sy + SHEET_BOTTOM, gw, CHEST_BOTTOM_HEIGHT],
                rgb(WHITE),
            );
        } else {
            ui.sprite(ox, oy, gw, gh, [sx, sy, gw, gh], rgb(WHITE));
        }
        match window.layout.kind {
            Kind::Player => {
                let title = tooltip::strip_codes(&translate(lang, "container.crafting"));
                font.draw_flat(ui, ox + 86.0, oy + 16.0, &title, rgb(TEXT));
                if !effects.is_empty() {
                    draw_effects(ui, font, lang, sheet, effects, ox + EFFECT_OFFSET.0, oy);
                }
                ui.split_for_models();
                let anchor = (ox + PLAYER_ANCHOR.0, oy + PLAYER_ANCHOR.1);
                preview = Some(PlayerPreview {
                    anchor,
                    mouse: (
                        anchor.0 - self.mouse.0 as f32,
                        anchor.1 - PLAYER_EYE_LIFT - self.mouse.1 as f32,
                    ),
                    scale: INVENTORY_MODEL_SCALE,
                });
            }
            Kind::Beacon => {
                for (key, center) in [
                    ("tile.beacon.primary", 62.0),
                    ("tile.beacon.secondary", 169.0),
                ] {
                    let label = translate(lang, key);
                    let x = ox + center - (font.width(&label) / 2.0).floor();
                    font.draw(ui, x, oy + 10.0, &label, rgb(BEACON_TEXT));
                }
            }
            Kind::Merchant => {
                let x = ox + (gw / 2.0).floor() - (font.width(&self.title) / 2.0).floor();
                font.draw_flat(ui, x, oy + 6.0, &self.title, rgb(TEXT));
                let label = translate(lang, "container.inventory");
                font.draw_flat(ui, ox + 8.0, oy + gh - 94.0, &label, rgb(TEXT));
            }
            _ => {
                font.draw_flat(ui, ox + 8.0, oy + 6.0, &self.title, rgb(TEXT));
                let label = translate(lang, "container.inventory");
                font.draw_flat(ui, ox + 8.0, oy + gh - 94.0, &label, rgb(TEXT));
            }
        }
        self.book_anchor = None;
        if window.layout.kind == Kind::Enchanting {
            ui.split_for_models();
            let item = window.stack(inv, 0).map(|stack| (stack.item, stack.damage));
            let offers = (0..3).any(|row| self.session.property(row) != 0);
            self.book.update(Instant::now(), item, offers);
            self.book_anchor = Some((ox + BOOK_ANCHOR.0, oy + BOOK_ANCHOR.1));
        } else {
            self.book.reset();
        }
        self.draw_progress(ui, font, inv, lang, (ox, oy), (gw, gh), (sx, sy));
        if window.layout.kind == Kind::Anvil {
            let enabled = self.anvil.enabled();
            let v = ANVIL_FIELD_SHEET_V + if enabled { 0.0 } else { 16.0 };
            ui.sprite(
                ox + 59.0,
                oy + 20.0,
                110.0,
                16.0,
                [sx, sy + v, 110.0, 16.0],
                rgb(WHITE),
            );
            let color = if enabled { WHITE } else { ANVIL_DISABLED };
            let blink = enabled && text_field::blink(self.started.elapsed().as_millis());
            let (edit, view) = self.anvil.parts();
            let rect = (
                ox + ANVIL_FIELD.0 as f32,
                oy + ANVIL_FIELD.1 as f32,
                ANVIL_FIELD.2 as f32,
            );
            text_field::draw(ui, font, edit, view, rect, color, blink, ANVIL_NAME_UNITS);
        }
        let window_mouse = self.window_mouse();
        let mut beacon_hint = None;
        match window.layout.kind {
            Kind::Merchant => {
                trade_ui::draw_buttons(ui, sheet, window, window_mouse);
                if let Some(trade) = window.merchant.current() {
                    for ((x, y), stack) in trade_ui::ITEMS.into_iter().zip(trade_ui::shown(trade)) {
                        if let Some(stack) = stack {
                            draw_stack(ui, font, icons, ox + x as f32, oy + y as f32, stack);
                        }
                    }
                }
            }
            Kind::Beacon => {
                let buttons = self.beacon_buttons(inv);
                let hovered = beacon_ui::hovered(&buttons, window_mouse);
                for button in &buttons {
                    let icon = button.effect().and_then(|id| {
                        let icon = effect_icon(u8::try_from(id).ok()?)?;
                        let column = f32::from(icon % EFFECT_ICON_COLUMNS);
                        let row = f32::from(icon / EFFECT_ICON_COLUMNS);
                        Some([
                            GUI_INVENTORY.x as f32 + EFFECT_ICON_UV.0 + column * EFFECT_ICON_SIZE,
                            GUI_INVENTORY.y as f32 + EFFECT_ICON_UV.1 + row * EFFECT_ICON_SIZE,
                            EFFECT_ICON_SIZE,
                            EFFECT_ICON_SIZE,
                        ])
                    });
                    let hover = hovered == Some(*button);
                    beacon_ui::draw_button(ui, sheet, button, hover, window.origin, icon);
                }
                for (item, x) in beacon_ui::PAYMENTS {
                    let (x, y) = (ox + x as f32, oy + beacon_ui::PAYMENT_Y as f32);
                    icons.draw(ui, x, y, &ItemStack::new(item, 1, 0));
                }
                beacon_hint = hovered.map(|button| beacon_label(&button, lang));
            }
            _ => {}
        }
        let hover = window.slot_at(self.mouse.0, self.mouse.1);
        for (i, spec) in window.layout.slots.iter().enumerate() {
            let (x, y) = (ox + f32::from(spec.x), oy + f32::from(spec.y));
            if let Some(stack) = window.stack(inv, i) {
                draw_stack(ui, font, icons, x, y, stack);
            }
            if hover == Some(i) {
                ui.rect(x, y, 16.0, 16.0, rgba(0xffffff, 0.5), 0.0);
            }
        }
        let (mx, my) = (self.mouse.0 as f32, self.mouse.1 as f32);
        if let Some(stack) = &self.session.cursor {
            draw_stack(ui, font, icons, mx - 8.0, my - 8.0, stack);
        } else if let Some((i, stack)) = hover.and_then(|i| Some((i, window.stack(inv, i)?))) {
            let target = scroll_target(i, stack);
            Self::tooltip(
                ui,
                font,
                lang,
                stack,
                (mx, my),
                (&mut self.tooltip_scroll, target),
            );
        }
        if let Some(lines) = self.enchant_hint(inv, lang) {
            tooltip::draw_lines(ui, font, &lines, mx, my);
        }
        if let Some(trade) = window
            .merchant
            .current()
            .filter(|_| window.layout.kind == Kind::Merchant)
        {
            if let Some((i, stack)) = trade_ui::hovered_item(trade, window_mouse) {
                let target = scroll_target(i + TRADE_TOOLTIP, stack);
                Self::tooltip(
                    ui,
                    font,
                    lang,
                    stack,
                    (mx, my),
                    (&mut self.tooltip_scroll, target),
                );
            } else if let Some(text) = trade_ui::locked_text(trade, window_mouse, lang) {
                tooltip::draw_lines(ui, font, &[tooltip::Line::plain(text, rgb(WHITE))], mx, my);
            }
        }
        if let Some(text) = beacon_hint {
            tooltip::draw_lines(ui, font, &[tooltip::Line::plain(text, rgb(WHITE))], mx, my);
        }
        preview
    }

    fn enchant_hint(&self, inv: &Inventory, lang: &Translations) -> Option<Vec<tooltip::Line>> {
        let window = self.session.window();
        if window.layout.kind != Kind::Enchanting {
            return None;
        }
        let x = self.mouse.0 - window.origin.0;
        let y = self.mouse.1 - window.origin.1;
        let row = (0..3usize).find(|&row| {
            let top = 14 + 19 * row as i32;
            (60..168).contains(&x) && (top..top + 17).contains(&y)
        })?;
        let cost = i32::from(self.session.property(row));
        if cost <= 0 {
            return None;
        }
        let clue_id = self.session.property(4 + row);
        let clue = (clue_id >= 0)
            .then(|| tooltip::enchantment_name(lang, clue_id, self.session.property(7 + row)));
        let lapis = window
            .stack(inv, 1)
            .map_or(0, |stack| i32::from(stack.count));
        Some(enchant_ui::hint_lines(&Hint {
            row,
            cost,
            clue,
            creative: self.creative_mode,
            player_level: self.level,
            lapis,
            lang,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_progress(
        &self,
        ui: &mut Ui,
        font: &BitmapFont,
        inv: &Inventory,
        lang: &Translations,
        origin: (f32, f32),
        size: (f32, f32),
        sheet: (f32, f32),
    ) {
        let window = self.session.window();
        let (ox, oy) = origin;
        let (sx, sy) = sheet;
        let property = |i: usize| self.session.property(i);
        match window.layout.kind {
            Kind::Furnace => {
                let flame = progress::furnace_flame(property(0), property(1));
                if flame > 0 {
                    let f = flame as f32;
                    ui.sprite(
                        ox + 56.0,
                        oy + 36.0 + 12.0 - f,
                        14.0,
                        f + 1.0,
                        [sx + 176.0, sy + 12.0 - f, 14.0, f + 1.0],
                        rgb(WHITE),
                    );
                }
                let arrow = progress::furnace_arrow(property(2), property(3));
                if arrow > 0 {
                    let a = arrow as f32;
                    ui.sprite(
                        ox + 79.0,
                        oy + 34.0,
                        a + 1.0,
                        16.0,
                        [sx + 176.0, sy + 14.0, a + 1.0, 16.0],
                        rgb(WHITE),
                    );
                }
            }
            Kind::Brewing => {
                let arrow = progress::brewing_arrow(property(0));
                if arrow > 0 {
                    let a = arrow as f32;
                    ui.sprite(
                        ox + 97.0,
                        oy + 16.0,
                        9.0,
                        a,
                        [sx + 176.0, sy, 9.0, a],
                        rgb(WHITE),
                    );
                }
                let bubbles = progress::brewing_bubbles(property(0));
                if bubbles > 0 {
                    let b = bubbles as f32;
                    ui.sprite(
                        ox + 65.0,
                        oy + 14.0 + 29.0 - b,
                        12.0,
                        b,
                        [sx + 185.0, sy + 29.0 - b, 12.0, b],
                        rgb(WHITE),
                    );
                }
            }
            Kind::Anvil => {
                let has_output = window.stack(inv, 2).is_some();
                let text = match progress::anvil_cost(
                    property(0),
                    self.level,
                    self.creative_mode,
                    has_output,
                ) {
                    AnvilCost::Hidden => None,
                    AnvilCost::TooExpensive => Some((
                        lang.get("container.repair.expensive")
                            .unwrap_or("Too Expensive!")
                            .to_string(),
                        0xff6060,
                    )),
                    AnvilCost::Affordable(cost) => Some((cost_text(lang, cost), 0x80ff20)),
                    AnvilCost::Unaffordable(cost) => Some((cost_text(lang, cost), 0xff6060)),
                };
                if let Some((text, color)) = text {
                    let width = font.width(&text);
                    let x = ox + size.0 - 8.0 - width;
                    ui.rect(
                        x - 2.0,
                        oy + 67.0,
                        width + 4.0,
                        12.0,
                        rgba(0x000000, 0.5),
                        0.0,
                    );
                    font.draw(ui, x, oy + 69.0, &text, rgb(color));
                }
            }
            Kind::Enchanting => {
                let lapis = window
                    .stack(inv, 1)
                    .map_or(0, |stack| i32::from(stack.count));
                let (mx, my) = (self.mouse.0 as f32 - ox, self.mouse.1 as f32 - oy);
                let mut names = NameParts::new(i64::from(property(3)));
                for row in 0..3usize {
                    let cost = property(row);
                    let state = progress::enchant_row_state(
                        row,
                        cost,
                        self.level,
                        self.creative_mode,
                        lapis,
                    );
                    let y = 14.0 + 19.0 * row as f32;
                    let hover = (60.0..168.0).contains(&mx) && (y..y + 19.0).contains(&my);
                    let (v, icon_v, color) = match state {
                        RowState::Empty => (185.0, 0.0, 0),
                        RowState::Disabled => (185.0, 239.0, 0x407f10),
                        RowState::Available if hover => (204.0, 223.0, 0xffff80),
                        RowState::Available => (166.0, 223.0, 0x80ff20),
                    };
                    ui.sprite(
                        ox + 60.0,
                        oy + y,
                        108.0,
                        19.0,
                        [sx, sy + v, 108.0, 19.0],
                        rgb(WHITE),
                    );
                    if state != RowState::Empty {
                        let text = cost.to_string();
                        ui.sprite(
                            ox + 61.0,
                            oy + y + 1.0,
                            16.0,
                            16.0,
                            [sx + 16.0 * row as f32, sy + icon_v, 16.0, 16.0],
                            rgb(WHITE),
                        );
                        let width = font.width(&text);
                        let glyph_color = match state {
                            RowState::Available if hover => ENCHANT_HOVER,
                            RowState::Available => ENCHANT_TEXT,
                            _ => ENCHANT_DISABLED,
                        };
                        let lines = names
                            .next_name(ENCHANT_NAME_WIDTH - width, &|s| font.galactic_width(s));
                        for (i, line) in lines.iter().enumerate() {
                            font.draw_galactic(
                                ui,
                                ox + ENCHANT_NAME_X,
                                oy + y + 2.0 + 9.0 * i as f32,
                                line,
                                rgb(glyph_color),
                            );
                        }
                        font.draw(ui, ox + 166.0 - width, oy + y + 9.0, &text, rgb(color));
                    }
                }
            }
            _ => {}
        }
    }

    fn draw_creative(
        &mut self,
        ui: &mut Ui,
        font: &BitmapFont,
        inv: &Inventory,
        icons: &ItemIcons,
        lang: &Translations,
    ) -> Option<PlayerPreview> {
        let (w, h) = ui.size();
        let (rx, ry) = self.creative_mouse();
        self.creative.pointer(rx, ry, self.dragging);
        ui.rect(0.0, 0.0, w, h, rgba(0x101010, 0.75), 0.0);
        let tab = self.creative.tab();
        let ox = ((w as i32 - creative::WIDTH) / 2) as f32;
        let oy = ((h as i32 - creative::HEIGHT) / 2) as f32;
        let gw = creative::WIDTH as f32;
        let gh = creative::HEIGHT as f32;
        let mut preview = None;
        let tab_sheet = |i: usize| match i {
            creative::SEARCH_TAB => GUI_CREATIVE_SEARCH,
            creative::INVENTORY_TAB => GUI_CREATIVE_INVENTORY,
            _ => GUI_CREATIVE_ITEMS,
        };
        let strip = GUI_CREATIVE_TABS;
        let draw_tab = |ui: &mut Ui, i: usize| {
            let def = &TABS[i];
            let (tw, th) = (creative::TAB_WIDTH, creative::TAB_HEIGHT);
            let column = i32::from(def.column);
            let tx = if column == 5 {
                creative::WIDTH - creative::TAB_WIDTH
            } else {
                column * creative::TAB_WIDTH + column
            };
            let ty = if def.top {
                -creative::TAB_HEIGHT + 4
            } else {
                creative::HEIGHT - 4
            };
            let (x, y) = (ox + tx as f32, oy + ty as f32);
            let u = column as f32 * tw as f32;
            let v = if i == tab { 32.0 } else { 0.0 } + if def.top { 0.0 } else { 64.0 };
            ui.sprite(
                x,
                y,
                tw as f32,
                th as f32,
                [strip.x as f32 + u, strip.y as f32 + v, tw as f32, th as f32],
                rgb(WHITE),
            );
            let (item, damage) = def.icon;
            let icon = ItemStack::new(item, 1, damage);
            let lift = if def.top { 9.0 } else { 7.0 };
            draw_stack(ui, font, icons, x + 6.0, y + lift, &icon);
        };
        for i in (0..TABS.len()).filter(|&i| i != tab) {
            draw_tab(ui, i);
        }
        let window = tab_sheet(tab);
        ui.sprite(
            ox,
            oy,
            gw,
            gh,
            [window.x as f32, window.y as f32, gw, gh],
            rgb(WHITE),
        );
        draw_tab(ui, tab);
        if tab == creative::INVENTORY_TAB {
            ui.split_for_models();
            let anchor = (ox + 43.0, oy + 45.0);
            preview = Some(PlayerPreview {
                anchor,
                mouse: (
                    anchor.0 - self.mouse.0 as f32,
                    anchor.1 - 30.0 - self.mouse.1 as f32,
                ),
                scale: CREATIVE_MODEL_SCALE,
            });
        }
        let slots = self.creative.slots(inv);
        let positions = TABS[tab].slots;
        let hover = self.creative.slot_at(rx, ry);
        for (i, &(sx, sy)) in positions.iter().enumerate() {
            if sx == -2000 {
                continue;
            }
            let (x, y) = (ox + f32::from(sx), oy + f32::from(sy));
            if let Some(stack) = slots.get(i).and_then(|s| s.as_ref()) {
                draw_stack(ui, font, icons, x, y, stack);
            }
            if hover == Some(i) {
                ui.rect(x, y, 16.0, 16.0, rgba(0xffffff, 0.5), 0.0);
            }
        }
        if TABS[tab].scrollbar {
            let (bx, by, bw, _, kh) = creative::SCROLLBAR;
            let (x, y) = (ox + bx as f32, oy + by as f32);
            let ky = y + self.creative.knob_offset() as f32;
            let u = if self.creative.needs_scrollbar() {
                KNOB_U
            } else {
                KNOB_U + bw as f32
            };
            ui.sprite(
                x,
                ky,
                bw as f32,
                kh as f32,
                [strip.x as f32 + u, strip.y as f32, bw as f32, kh as f32],
                rgb(WHITE),
            );
        }
        if tab != creative::INVENTORY_TAB {
            let title = translate(lang, TABS[tab].key);
            font.draw_flat(ui, ox + 8.0, oy + 6.0, &title, rgb(TEXT));
        }
        if tab == creative::SEARCH_TAB {
            let (fx, fy, fw) = creative::SEARCH_FIELD;
            let (x, y) = (ox + fx as f32, oy + fy as f32);
            let blink = text_field::blink(self.started.elapsed().as_millis());
            text_field::draw(
                ui,
                font,
                self.creative.search_edit(),
                &mut self.search_view,
                (x, y, fw as f32),
                WHITE,
                blink,
                creative::MAX_SEARCH_CHARS,
            );
        }
        let (mx, my) = (self.mouse.0 as f32, self.mouse.1 as f32);
        if let Some(stack) = self.creative.cursor() {
            draw_stack(ui, font, icons, mx - 8.0, my - 8.0, stack);
        } else if let Some((i, stack)) = hover.and_then(|i| Some((i, slots.get(i)?.as_ref()?))) {
            let target = scroll_target(i, stack) | 1 << 63;
            Self::tooltip(
                ui,
                font,
                lang,
                stack,
                (mx, my),
                (&mut self.tooltip_scroll, target),
            );
        } else if let Some(i) = self.creative.tab_at(rx, ry)
            && TABS[i].tooltip
        {
            let name = translate(lang, TABS[i].key);
            let line = tooltip::Line::plain(name, rgb(WHITE));
            tooltip::draw_lines(ui, font, &[line], mx, my);
        }
        preview
    }

    fn tooltip(
        ui: &mut Ui,
        font: &BitmapFont,
        lang: &Translations,
        stack: &ItemStack,
        at: (f32, f32),
        (scroll, target): (&mut TooltipScroll, u64),
    ) {
        let lines = tooltip::lines(stack, lang);
        tooltip::draw_lines_scrolled(ui, font, &lines, at, Some((scroll, target)));
    }
}

fn scroll_target(slot: usize, stack: &ItemStack) -> u64 {
    (slot as u64 & 0xffff) << 48
        | u64::from(stack.item) << 32
        | u64::from(stack.damage as u16) << 16
        | stack.tag_hash & 0xffff
}

fn beacon_label(button: &Button, lang: &Translations) -> String {
    match button.action {
        Action::Confirm => translate(lang, "gui.done"),
        Action::Cancel => translate(lang, "gui.cancel"),
        Action::Primary(id) | Action::Secondary(id) => {
            let name = translate(lang, effect_name_key(id as u8));
            if button.upgrade {
                format!("{name} II")
            } else {
                name
            }
        }
    }
}

fn cost_text(lang: &Translations, cost: i32) -> String {
    lang.get("container.repair.cost")
        .unwrap_or("Enchantment Cost: %d")
        .replace("%1$d", &cost.to_string())
        .replace("%d", &cost.to_string())
}

fn translate(lang: &Translations, key: &str) -> String {
    let json = serde_json::json!({ "translate": key }).to_string();
    chat::plain(&chat::parse(&json, lang))
}

struct ClientTooltips<'a> {
    lang: &'a Translations,
}

impl Tooltips for ClientTooltips<'_> {
    fn lines(&self, stack: &ItemStack) -> Vec<String> {
        tooltip::lines(stack, self.lang)
            .into_iter()
            .map(|line| line.text)
            .collect()
    }
}

fn draw_stack(
    ui: &mut Ui,
    font: &BitmapFont,
    icons: &ItemIcons,
    x: f32,
    y: f32,
    stack: &ItemStack,
) {
    icons.draw(ui, x, y, stack);
    icons.draw_overlay(ui, font, x, y, stack);
}

fn draw_effects(
    ui: &mut Ui,
    font: &BitmapFont,
    lang: &Translations,
    sheet: GuiSheet,
    effects: &Effects,
    x: f32,
    y: f32,
) {
    let (sx, sy) = (sheet.x as f32, sheet.y as f32);
    let step = effect_step(effects.iter().count());
    for (i, effect) in effects.iter().enumerate() {
        let top = y + (i as i32 * step) as f32;
        let (panel_u, panel_v) = EFFECT_PANEL_UV;
        let (panel_w, panel_h) = EFFECT_PANEL;
        ui.sprite(
            x,
            top,
            panel_w,
            panel_h,
            [sx + panel_u, sy + panel_v, panel_w, panel_h],
            rgb(WHITE),
        );
        if let Some(icon) = effect_icon(effect.id) {
            let (icon_u, icon_v) = EFFECT_ICON_UV;
            let u = icon_u + f32::from(icon % EFFECT_ICON_COLUMNS) * EFFECT_ICON_SIZE;
            let v = icon_v + f32::from(icon / EFFECT_ICON_COLUMNS) * EFFECT_ICON_SIZE;
            ui.sprite(
                x + 6.0,
                top + 7.0,
                EFFECT_ICON_SIZE,
                EFFECT_ICON_SIZE,
                [sx + u, sy + v, EFFECT_ICON_SIZE, EFFECT_ICON_SIZE],
                rgb(WHITE),
            );
        }
        let (text_x, text_y) = (x + EFFECT_TEXT_OFFSET.0, top + EFFECT_TEXT_OFFSET.1);
        font.draw(ui, text_x, text_y, &effect_name(lang, effect), rgb(WHITE));
        font.draw(
            ui,
            text_x,
            text_y + 10.0,
            &duration_text(effect.duration),
            rgb(EFFECT_DURATION_COLOR),
        );
    }
}

fn effect_step(count: usize) -> i32 {
    if count > EFFECT_STACK_LIMIT {
        EFFECT_STACK_SPAN / (count as i32 - 1)
    } else {
        EFFECT_STEP
    }
}

fn effect_icon(id: u8) -> Option<u8> {
    match id {
        1 => Some(0),
        2 => Some(1),
        3 => Some(2),
        4 => Some(3),
        5 => Some(4),
        8 => Some(10),
        9 => Some(11),
        10 => Some(7),
        11 => Some(14),
        12 => Some(15),
        13 => Some(16),
        14 => Some(8),
        15 => Some(13),
        16 => Some(12),
        17 => Some(9),
        18 => Some(5),
        19 => Some(6),
        20 => Some(17),
        21 => Some(7),
        22 => Some(18),
        _ => None,
    }
}

pub(crate) fn effect_name_key(id: u8) -> &'static str {
    match id {
        1 => "potion.moveSpeed",
        2 => "potion.moveSlowdown",
        3 => "potion.digSpeed",
        4 => "potion.digSlowDown",
        5 => "potion.damageBoost",
        6 => "potion.heal",
        7 => "potion.harm",
        8 => "potion.jump",
        9 => "potion.confusion",
        10 => "potion.regeneration",
        11 => "potion.resistance",
        12 => "potion.fireResistance",
        13 => "potion.waterBreathing",
        14 => "potion.invisibility",
        15 => "potion.blindness",
        16 => "potion.nightVision",
        17 => "potion.hunger",
        18 => "potion.weakness",
        19 => "potion.poison",
        20 => "potion.wither",
        21 => "potion.healthBoost",
        22 => "potion.absorption",
        23 => "potion.saturation",
        _ => "potion.empty",
    }
}

fn effect_name(lang: &Translations, effect: &Effect) -> String {
    let mut name = translate(lang, effect_name_key(effect.id));
    if (1..=9).contains(&effect.amplifier) {
        let level = format!("enchantment.level.{}", effect.amplifier + 1);
        name.push(' ');
        name.push_str(&translate(lang, &level));
    }
    name
}

fn duration_text(ticks: i32) -> String {
    if ticks >= EFFECT_INFINITE_TICKS {
        return "**:**".to_string();
    }
    let seconds = ticks.max(0) / TICKS_PER_SECOND;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

struct NoClipboard;

impl Clipboard for NoClipboard {
    fn get(&mut self) -> Option<String> {
        None
    }

    fn set(&mut self, _text: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_rows_use_fixed_step_up_to_five() {
        assert_eq!(effect_step(1), 33);
        assert_eq!(effect_step(3), 33);
        assert_eq!(effect_step(5), 33);
    }

    #[test]
    fn effect_rows_share_the_stack_span_above_five() {
        assert_eq!(effect_step(6), 26);
        assert_eq!(effect_step(7), 22);
        assert_eq!(effect_step(12), 12);
    }

    #[test]
    fn duration_counts_minutes_and_seconds() {
        assert_eq!(duration_text(0), "0:00");
        assert_eq!(duration_text(19), "0:00");
        assert_eq!(duration_text(20), "0:01");
        assert_eq!(duration_text(20 * 45), "0:45");
        assert_eq!(duration_text(20 * 90), "1:30");
        assert_eq!(duration_text(20 * 60 * 27), "27:00");
        assert_eq!(duration_text(EFFECT_INFINITE_TICKS - 1), "27:18");
    }

    #[test]
    fn infinite_duration_shows_stars() {
        assert_eq!(duration_text(EFFECT_INFINITE_TICKS), "**:**");
        assert_eq!(duration_text(i32::MAX), "**:**");
    }

    #[test]
    fn icon_grid_matches_inventory_sheet() {
        assert_eq!(effect_icon(6), None);
        assert_eq!(effect_icon(7), None);
        assert_eq!(effect_icon(23), None);
        let grid = |icon: u8| (icon % EFFECT_ICON_COLUMNS, icon / EFFECT_ICON_COLUMNS);
        assert_eq!(grid(effect_icon(1).unwrap()), (0, 0));
        assert_eq!(grid(effect_icon(9).unwrap()), (3, 1));
        assert_eq!(grid(effect_icon(22).unwrap()), (2, 2));
    }
}
