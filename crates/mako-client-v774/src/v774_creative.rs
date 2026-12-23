//! The creative inventory: a scrollable, searchable grid of every item, plus
//! the player's hotbar and the survival inventory tab. Clicks and keys change
//! the player's inventory and return the `SetCreativeModeSlot` writes to send.
//! Which writes a click sends follows the real client's recordings
//! (`1.21.11-creative-clicks`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use mako_protocol::v774::slot::{
    DataComponent, EitherHolder, PotionContents, RegistryHolder, Slot, SuspiciousStewEffect,
};
use mako_render::{Ui, rgb, rgba};
use mako_world_v774::inventory::same_kind;
use mako_world_v774::menu_click::{
    Layout, MODE_CLONE, MODE_PICKUP, MODE_PICKUP_ALL, MODE_QUICK_CRAFT, MODE_QUICK_MOVE, MODE_SWAP,
    MenuCopy, OFFHAND_BUTTON, OUTSIDE,
};
use mako_world_v774::menu_pointer::{ClickOp, MenuPointer, NO_SLOT};
use mako_world_v774::{InventoryState, ItemRegistry, RegistryLookups, max_stack_size};
use winit::keyboard::KeyCode;

use crate::v774_containers::{Background, ContainerTextures, Sprite, label};
use crate::v774_edit::{Field, Mods};
use crate::v774_hud::{MENU_HOTBAR_END, MENU_HOTBAR_FIRST, SlotIcon, draw_stack};
use crate::v774_menu_keys::BoundInput;

const PANEL_WIDTH: f32 = 195.0;
const PANEL_HEIGHT: f32 = 136.0;
const CELL: f32 = 18.0;
const COLUMNS: usize = 9;
const ROWS: usize = 5;
/// Where the item of the first slot sits. A slot's frame starts one pixel before its item.
const GRID_X: f32 = 9.0;
const GRID_Y: f32 = 18.0;
const GRID_HEIGHT: f32 = ROWS as f32 * CELL;
const HOTBAR_Y: f32 = 112.0;
const TRASH: (f32, f32) = (173.0, 112.0);
const BAR_X: f32 = 175.0;
const BAR_WIDTH: f32 = 14.0;
const BAR_HEIGHT: f32 = 112.0;
const BAR_THUMB: f32 = 15.0;
const SEARCH_X: f32 = 82.0;
const SEARCH_Y: f32 = 6.0;
const SEARCH_WIDTH: f32 = 80.0;
const SEARCH_HEIGHT: f32 = 9.0;
const SEARCH_MAX_CHARS: usize = 50;
const SEARCH_FIELD: u32 = 0x8b8b8b;
const BUTTON_LEFT: i8 = 0;
const BUTTON_RIGHT: i8 = 1;
const BUTTON_MIDDLE: i8 = 2;
const HOTBAR_SLOTS: usize = 9;
const OFFHAND_MENU: usize = 45;
const DOUBLE_CLICK: Duration = Duration::from_millis(250);
/// The slot number of a `SetCreativeModeSlot` that throws the stack into the world.
pub const DROP_SLOT: i16 = -1;
/// The slots of the survival tab outside its grid: menu slot and item position.
const EQUIPMENT: [(usize, f32, f32, Sprite); 5] = [
    (5, 54.0, 6.0, Sprite::EmptyHelmet),
    (6, 54.0, 33.0, Sprite::EmptyChestplate),
    (7, 108.0, 6.0, Sprite::EmptyLeggings),
    (8, 108.0, 33.0, Sprite::EmptyBoots),
    (OFFHAND_MENU, 35.0, 20.0, Sprite::EmptyShield),
];
const MAIN_Y: f32 = 54.0;

/// The writes a click or key causes, as `(menu slot, item)` pairs.
pub type Writes = Vec<(i16, Slot)>;

/// A key that acts on the slot under the mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotKey {
    Hotbar(u8),
    Offhand,
}

/// What a click or key lands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    /// A player menu slot.
    Menu(usize),
    /// An item of the listing.
    Grid(usize),
    Trash,
    Outside,
    Gap,
}

#[derive(Debug, PartialEq, Eq)]
enum Hit {
    Grid(usize),
    Hotbar(usize),
    /// A slot of the survival tab.
    Menu(usize),
    Trash,
    Search,
    /// A tab of the strip: a category, or `None` for the search tab.
    Tab(Option<usize>),
    Bar,
    /// The saved hotbars tab (0) or the survival inventory tab (1) of the sixth column.
    Extra(usize),
    Panel,
    Outside,
}

struct Entry {
    id: i32,
    /// The kind of a variant (a potion, enchanted book, painting) the real list shows beside
    /// the plain item; drawn with the plain item's icon.
    variant: Option<String>,
    /// The plain item's name for a variant (`potion`).
    kind: Option<String>,
    /// What the variant adds to the item (potion, stored enchantment), from [`Creative::resolve_variants`].
    components: Vec<DataComponent>,
    label: String,
    /// The item's id without `minecraft:`, for queries with a `:`.
    path: String,
    search: String,
}

impl Entry {
    /// A plain query is looked for in the tooltip. In `namespace:rest` the namespace has to
    /// match and `rest` the id or the tooltip.
    fn matches(&self, query: &str) -> bool {
        match query.split_once(':') {
            Some((namespace, rest)) => {
                "minecraft".contains(namespace)
                    && (self.path.contains(rest) || self.search.contains(rest))
            }
            None => self.search.contains(query),
        }
    }
}

/// One of the real creative tabs: its name, icon item and the items it lists.
#[derive(Clone)]
struct Tab {
    name: String,
    icon: i32,
    items: Vec<usize>,
}

/// The vanilla tabs as the real 1.21.11 client lists them (`1.21.11-creative` oracle dump),
/// without the operator, saved hotbars and survival inventory tabs.
const TAB_DATA: &str = include_str!("../data/creative_tabs.json");
const TAB_WIDTH: f32 = 26.0;
/// The part of a tab that shows outside the panel.
const TAB_HEIGHT: f32 = 28.0;
const TAB_STEP: f32 = 27.0;
const EXTRA_TOP_X: f32 = 142.0;
const EXTRA_BOTTOM_X: f32 = 169.0;
const TOP_ROW_TABS: usize = 5;
const SEARCH_ICON: &str = "minecraft:compass";
#[cfg(test)]
const OPERATOR_TAB: &str = "Operator Utilities";

pub struct Creative {
    entries: Vec<Entry>,
    tabs: Vec<Tab>,
    /// The operator items tab, listed after the categories only for an operator.
    operator_tab: Option<Tab>,
    /// What the search tab lists with an empty query (the real client's own list).
    search_list: Vec<usize>,
    operator: bool,
    /// The saved hotbars tab is open: nine rows of placeholders, nothing to take.
    hotbars: bool,
    /// The survival inventory tab is open: armour, offhand, 27 slots and the hotbar.
    survival: bool,
    /// The game draws the item tooltip itself (set by `resolve_variants`).
    resolved: bool,
    hotbars_title: String,
    paper_entry: usize,
    blank_entry: usize,
    paper_icon: i32,
    search_icon: i32,
    chest_icon: i32,
    bookshelf_icon: i32,
    /// The selected category, or `None` on the search tab.
    tab: Option<usize>,
    shown: Vec<usize>,
    query: Field,
    typing: bool,
    scroll: usize,
    dragging: bool,
    pointer: MenuPointer,
    /// The slots a middle button drag went over, while one is held.
    middle_drag: Option<Vec<usize>>,
    last_press: Option<(Instant, Target, i8)>,
}

/// The translation key of a vanilla tab by its English name (Minecraft Wiki, Language: `itemGroup.*`).
fn tab_key(english: &str) -> Option<&'static str> {
    Some(match english {
        "Building Blocks" => "itemGroup.buildingBlocks",
        "Colored Blocks" => "itemGroup.coloredBlocks",
        "Natural Blocks" => "itemGroup.natural",
        "Functional Blocks" => "itemGroup.functional",
        "Redstone Blocks" => "itemGroup.redstone",
        "Tools & Utilities" => "itemGroup.tools",
        "Combat" => "itemGroup.combat",
        "Food & Drinks" => "itemGroup.foodAndDrink",
        "Ingredients" => "itemGroup.ingredients",
        "Spawn Eggs" => "itemGroup.spawnEggs",
        "Operator Utilities" => "itemGroup.op",
        _ => return None,
    })
}

fn title_case(path: &str) -> String {
    path.split('_')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        })
        .collect::<Vec<String>>()
        .join(" ")
}

const MODEL_FEET: (f32, f32) = (89.0, 47.0);
const MODEL_LOOK: (f32, f32) = (89.0, 17.0);
const MODEL_SCALE: f32 = 20.0;

/// The player model's feet, the point it looks from and its pixels per block.
pub struct PlayerModel {
    pub feet: (f32, f32),
    pub look: (f32, f32),
    pub scale: f32,
}

/// The panel's right edge and top, where the effect list starts.
pub fn panel_edge(width: f32, height: f32) -> (f32, f32) {
    let (left, top) = origin(width, height);
    (left + PANEL_WIDTH, top)
}

fn origin(width: f32, height: f32) -> (f32, f32) {
    (
        ((width - PANEL_WIDTH) / 2.0).floor(),
        ((height - PANEL_HEIGHT) / 2.0).floor(),
    )
}

fn inside(point: (f32, f32), x: f32, y: f32, w: f32, h: f32) -> bool {
    point.0 >= x && point.0 < x + w && point.1 >= y && point.1 < y + h
}

impl Creative {
    pub fn new(items: &ItemRegistry, language: &HashMap<String, String>) -> Self {
        let entries: Vec<Entry> = (1..items.item_count())
            .filter_map(|id| {
                let id = u16::try_from(id).ok()?;
                let path = items.name(id)?.trim_start_matches("minecraft:");
                let label = ["item", "block"]
                    .iter()
                    .find_map(|kind| language.get(&format!("{kind}.minecraft.{path}")))
                    .cloned()
                    .unwrap_or_else(|| title_case(path));
                Some(Entry {
                    id: i32::from(id),
                    variant: None,
                    kind: None,
                    components: Vec::new(),
                    search: label.to_lowercase(),
                    path: path.to_string(),
                    label,
                })
            })
            .collect();
        let mut entries = entries;
        let mut by_name: HashMap<String, usize> = HashMap::new();
        for (index, entry) in entries.iter().enumerate() {
            if let Some(name) = items.name(entry.id as u16) {
                by_name.insert(name.trim_start_matches("minecraft:").to_string(), index);
            }
        }
        let mut variants: HashMap<String, usize> = HashMap::new();
        // The entry of a listed item: the plain one, or a variant entry made on first use.
        let mut entry_of = |item: &str, entries: &mut Vec<Entry>| -> Option<usize> {
            let Some((name, variant)) = item.split_once('#') else {
                return by_name.get(item).copied();
            };
            let base = *by_name.get(name)?;
            Some(*variants.entry(item.to_string()).or_insert_with(|| {
                let plain = &entries[base];
                let words = variant.replace('_', " ");
                let entry = Entry {
                    id: plain.id,
                    variant: Some(variant.to_string()),
                    kind: Some(name.to_string()),
                    components: Vec::new(),
                    label: plain.label.clone(),
                    path: plain.path.clone(),
                    search: format!("{} {words}", plain.search),
                };
                entries.push(entry);
                entries.len() - 1
            }))
        };
        let parsed: Vec<serde_json::Value> = serde_json::from_str(TAB_DATA).unwrap_or_default();
        let mut tabs: Vec<Tab> = Vec::new();
        let mut operator_tab = None;
        let mut search_list = Vec::new();
        for tab in &parsed {
            let (Some(name), Some(kind), Some(listed)) = (
                tab["name"].as_str(),
                tab["kind"].as_str(),
                tab["items"].as_array(),
            ) else {
                continue;
            };
            let icon = tab["icon"]
                .as_str()
                .unwrap_or_default()
                .trim_start_matches("minecraft:");
            let listed: Vec<usize> = listed
                .iter()
                .filter_map(|item| entry_of(item.as_str()?, &mut entries))
                .collect();
            let icon = by_name.get(icon).map_or(0, |&index| entries[index].id);
            match kind {
                "search" => search_list = listed,
                "category" | "operator" if !listed.is_empty() => {
                    let made = Tab {
                        name: tab_key(name)
                            .and_then(|key| language.get(key))
                            .map_or_else(|| name.to_string(), Clone::clone),
                        icon,
                        items: listed,
                    };
                    if kind == "operator" {
                        operator_tab = Some(made);
                    } else {
                        tabs.push(made);
                    }
                }
                _ => {}
            }
        }
        let hotbars_title = language
            .get("itemGroup.hotbar")
            .cloned()
            .unwrap_or_else(|| "Saved Hotbars".to_string());
        let paper_icon = items.index("minecraft:paper").map_or(0, i32::from);
        let blank_entry = entries.len();
        entries.push(Entry {
            id: 0,
            variant: None,
            kind: None,
            components: Vec::new(),
            label: String::new(),
            path: String::new(),
            search: String::new(),
        });
        let paper_entry = entries.len();
        entries.push(Entry {
            id: paper_icon,
            variant: None,
            kind: None,
            components: Vec::new(),
            label: String::new(),
            path: String::new(),
            search: String::new(),
        });
        let search_icon = items.index(SEARCH_ICON).map_or(0, i32::from);
        let bookshelf_icon = items.index("minecraft:bookshelf").map_or(0, i32::from);
        let chest_icon = items.index("minecraft:chest").map_or(0, i32::from);
        let tab = (!tabs.is_empty()).then_some(0);
        let shown = match tab {
            Some(index) => tabs[index].items.clone(),
            None => Self::search_all(&search_list, blank_entry),
        };
        Self {
            entries,
            tabs,
            operator_tab,
            search_list,
            operator: false,
            hotbars: false,
            survival: false,
            resolved: false,
            hotbars_title,
            paper_entry,
            blank_entry,
            paper_icon,
            search_icon,
            chest_icon,
            bookshelf_icon,
            tab,
            shown,
            query: Field::new(SEARCH_MAX_CHARS),
            typing: false,
            scroll: 0,
            dragging: false,
            pointer: MenuPointer::new(),
            middle_drag: None,
            last_press: None,
        }
    }

    pub fn typing(&self) -> bool {
        self.typing
    }

    pub fn stop_typing(&mut self) -> bool {
        std::mem::take(&mut self.typing)
    }

    fn total_rows(&self) -> usize {
        self.shown.len().div_ceil(COLUMNS)
    }

    fn max_scroll(&self) -> usize {
        self.total_rows().saturating_sub(ROWS)
    }

    pub fn scroll(&mut self, notches: i32) {
        let target = self.scroll as i64 - i64::from(notches);
        self.scroll = target.clamp(0, self.max_scroll() as i64) as usize;
    }

    fn thumb_height(&self) -> f32 {
        let rows = self.total_rows().max(1) as f32;
        let _ = rows;
        BAR_THUMB
    }

    fn thumb_top(&self) -> f32 {
        let max = self.max_scroll();
        if max == 0 {
            return 0.0;
        }
        (BAR_HEIGHT - self.thumb_height()) * self.scroll as f32 / max as f32
    }

    fn scroll_to(&mut self, local_y: f32) {
        let travel = BAR_HEIGHT - self.thumb_height();
        if travel <= 0.0 {
            return;
        }
        let fraction = ((local_y - GRID_Y - self.thumb_height() / 2.0) / travel).clamp(0.0, 1.0);
        self.scroll = (fraction * self.max_scroll() as f32).round() as usize;
    }

    /// The search tab's list: the real one, or every plain item without it.
    fn search_all(list: &[usize], count: usize) -> Vec<usize> {
        if list.is_empty() {
            (0..count).collect()
        } else {
            list.to_vec()
        }
    }

    /// Tells the screen whether the player is an operator: the operator items tab shows after
    /// the other categories only then.
    pub fn set_operator(&mut self, operator: bool) {
        if operator == self.operator {
            return;
        }
        self.operator = operator;
        if operator {
            if let Some(tab) = self.operator_tab.clone() {
                self.tabs.push(tab);
            }
        } else if self.operator_tab.is_some() {
            self.tabs.pop();
            if self.tab.is_some_and(|tab| tab >= self.tabs.len()) {
                self.select_tab(Some(0));
            }
        }
    }

    /// The saved hotbars tab lists nine rows of nine; the real client's empty store shows a
    /// paper in the slot of each row's own number (run 50561435637, frame cr10).
    fn hotbar_rows(&self) -> Vec<usize> {
        (0..9 * 9)
            .map(|cell| {
                if cell % 9 == cell / 9 {
                    self.paper_entry
                } else {
                    self.blank_entry
                }
            })
            .collect()
    }

    fn refilter(&mut self) {
        if self.hotbars {
            self.shown = self.hotbar_rows();
            self.scroll = 0;
            return;
        }
        self.shown = match self.tab {
            Some(tab) => self.tabs[tab].items.clone(),
            None => {
                let query = self.query.text().trim().to_lowercase();
                Self::search_all(&self.search_list, self.blank_entry)
                    .into_iter()
                    .filter(|&index| self.entries[index].matches(&query))
                    .collect()
            }
        };
        self.scroll = 0;
    }

    /// Where a tab of the strip sits, relative to the panel: the first five categories
    /// along the top, the rest along the bottom, search at the top right.
    fn tab_pos(&self, tab: Option<usize>) -> (f32, f32) {
        match tab {
            None => (PANEL_WIDTH - TAB_STEP + 1.0, -TAB_HEIGHT),
            Some(index) if index < TOP_ROW_TABS => (index as f32 * TAB_STEP, -TAB_HEIGHT),
            Some(index) => ((index - TOP_ROW_TABS) as f32 * TAB_STEP, PANEL_HEIGHT),
        }
    }

    fn tab_at(&self, (x, y): (f32, f32)) -> Option<Option<usize>> {
        if self.tabs.is_empty() {
            return None;
        }
        std::iter::once(None)
            .chain((0..self.tabs.len()).map(Some))
            .find(|&tab| {
                let (tx, ty) = self.tab_pos(tab);
                inside((x, y), tx, ty, TAB_WIDTH, TAB_HEIGHT)
            })
    }

    /// Where the survival inventory tab's player model goes on a screen of `size` (measured on
    /// run 50561435637, cr12).
    pub fn player_model(&self, size: (f32, f32)) -> Option<PlayerModel> {
        self.survival.then(|| {
            let (ox, oy) = origin(size.0, size.1);
            PlayerModel {
                feet: (ox + MODEL_FEET.0, oy + MODEL_FEET.1),
                look: (ox + MODEL_LOOK.0, oy + MODEL_LOOK.1),
                scale: MODEL_SCALE,
            }
        })
    }

    fn select_survival(&mut self) {
        self.survival = true;
        self.hotbars = false;
        self.typing = false;
        self.shown.clear();
        self.scroll = 0;
    }

    fn select_hotbars(&mut self) {
        self.survival = false;
        self.hotbars = true;
        self.typing = false;
        self.refilter();
    }

    /// The tab the screen shows, kept between openings as the real client keeps it:
    /// the category (`None` is search) and whether the saved hotbars tab is open.
    pub fn memory(&self) -> (Option<usize>, bool) {
        (self.tab, self.hotbars)
    }

    pub fn remember(&mut self, (tab, hotbars): (Option<usize>, bool)) {
        if tab.is_some_and(|tab| tab >= self.tabs.len()) {
            return;
        }
        self.select_tab(tab);
        if hotbars {
            self.select_hotbars();
        }
    }

    fn select_tab(&mut self, tab: Option<usize>) {
        self.hotbars = false;
        self.survival = false;
        self.tab = tab;
        // The search field has the focus as soon as its tab opens.
        self.typing = tab.is_none();
        self.refilter();
    }

    /// The item ids of the tab icons: each category in order, then the search tab.
    pub fn tab_icon_ids(&self) -> Vec<i32> {
        let mut ids: Vec<i32> = self.tabs.iter().map(|tab| tab.icon).collect();
        if !self.tabs.is_empty() {
            ids.push(self.search_icon);
            // The saved hotbars and survival inventory tabs, which only draw.
            ids.push(self.bookshelf_icon);
            ids.push(self.chest_icon);
            ids.push(self.paper_icon);
        }
        ids
    }

    pub fn key(&mut self, code: KeyCode, text: Option<&str>, mods: Mods) {
        if matches!(code, KeyCode::Enter | KeyCode::NumpadEnter) {
            self.typing = false;
            return;
        }
        if self.query.key(code, text, mods) {
            self.refilter();
        }
    }

    fn hit(&self, point: (f32, f32), size: (f32, f32)) -> Hit {
        let (ox, oy) = origin(size.0, size.1);
        let (x, y) = (point.0 - ox, point.1 - oy);
        if self.tab_at((x, y)).is_none() && !self.tabs.is_empty() {
            for (extra, ex, ey) in [
                (0, EXTRA_TOP_X, -TAB_HEIGHT),
                (1, EXTRA_BOTTOM_X, PANEL_HEIGHT),
            ] {
                if inside((x, y), ex, ey, TAB_WIDTH, TAB_HEIGHT) {
                    return Hit::Extra(extra);
                }
            }
        }
        if let Some(tab) = self.tab_at((x, y)) {
            return Hit::Tab(tab);
        }
        if !inside((x, y), 0.0, 0.0, PANEL_WIDTH, PANEL_HEIGHT) {
            return Hit::Outside;
        }
        if self.survival {
            return Self::survival_hit((x, y));
        }
        if self.tab.is_none() && inside((x, y), SEARCH_X, SEARCH_Y, SEARCH_WIDTH, SEARCH_HEIGHT) {
            return Hit::Search;
        }
        if inside((x, y), BAR_X, GRID_Y, BAR_WIDTH, BAR_HEIGHT) {
            return Hit::Bar;
        }
        let (x, y) = (x + 1.0, y + 1.0);
        let column = ((x - GRID_X) / CELL).floor();
        if (0.0..COLUMNS as f32).contains(&column) {
            if inside((x, y), GRID_X, GRID_Y, COLUMNS as f32 * CELL, GRID_HEIGHT) {
                let row = ((y - GRID_Y) / CELL) as usize;
                let index = (self.scroll + row) * COLUMNS + column as usize;
                if index < self.shown.len() {
                    return Hit::Grid(index);
                }
            }
            if inside((x, y), GRID_X, HOTBAR_Y, COLUMNS as f32 * CELL, CELL) {
                return Hit::Hotbar(column as usize);
            }
        }
        Hit::Panel
    }

    fn survival_hit((x, y): (f32, f32)) -> Hit {
        let on = |sx: f32, sy: f32| inside((x, y), sx - 1.0, sy - 1.0, CELL, CELL);
        if let Some(&(menu, ..)) = EQUIPMENT.iter().find(|&&(_, sx, sy, _)| on(sx, sy)) {
            return Hit::Menu(menu);
        }
        if on(TRASH.0, TRASH.1) {
            return Hit::Trash;
        }
        for cell in 0..27 + HOTBAR_SLOTS {
            let (column, row) = (cell % COLUMNS, cell / COLUMNS);
            let sy = if row == 3 {
                HOTBAR_Y
            } else {
                MAIN_Y + row as f32 * CELL
            };
            if on(GRID_X + column as f32 * CELL, sy) {
                return Hit::Menu(9 + cell);
            }
        }
        Hit::Panel
    }

    fn target(&self, hit: &Hit) -> Option<Target> {
        Some(match *hit {
            Hit::Menu(menu) => Target::Menu(menu),
            Hit::Hotbar(column) => Target::Menu(MENU_HOTBAR_FIRST + column),
            Hit::Grid(_) if self.hotbars => return None,
            Hit::Grid(index) => Target::Grid(index),
            Hit::Trash => Target::Trash,
            Hit::Outside => Target::Outside,
            Hit::Panel => Target::Gap,
            Hit::Search | Hit::Tab(_) | Hit::Bar | Hit::Extra(_) => return None,
        })
    }

    /// Whether this press is the second of a double click.
    pub fn double_click(&mut self, point: (f32, f32), size: (f32, f32), button: i8) -> bool {
        let Some(target) = self.target(&self.hit(point, size)) else {
            self.last_press = None;
            return false;
        };
        let now = Instant::now();
        let double = self.last_press.is_some_and(|(at, last, last_button)| {
            last == target && last_button == button && now.duration_since(at) < DOUBLE_CLICK
        });
        self.last_press = (!double).then_some((now, target, button));
        double
    }

    /// Handles a mouse press; `button` is 0 left, 1 right, 2 middle.
    #[allow(clippy::too_many_arguments)]
    pub fn press(
        &mut self,
        point: (f32, f32),
        size: (f32, f32),
        button: i8,
        shift: bool,
        double: bool,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
    ) -> Writes {
        let hit = self.hit(point, size);
        self.typing = hit == Hit::Search || (self.typing && self.tab.is_none());
        match hit {
            Hit::Tab(tab) => self.select_tab(tab),
            Hit::Extra(0) => self.select_hotbars(),
            Hit::Extra(_) => self.select_survival(),
            Hit::Bar => {
                self.dragging = true;
                self.scroll_to(point.1 - origin(size.0, size.1).1);
            }
            _ => {}
        }
        let Some(target) = self.target(&hit) else {
            return Vec::new();
        };
        let held = !inventory.cursor.is_empty();
        if button == BUTTON_MIDDLE {
            if held {
                self.middle_drag = Some(Vec::new());
                return Vec::new();
            }
            self.pointer.reset();
            return match target {
                Target::Menu(menu) => self.clone_slot(menu, inventory, items),
                Target::Grid(index) => {
                    self.click_grid(index, button, shift, inventory, items);
                    Vec::new()
                }
                _ => Vec::new(),
            };
        }
        let slot = match target {
            Target::Menu(menu) => menu as i16,
            // A press with a full cursor only starts a drag, wherever it is.
            _ if held => OUTSIDE,
            _ => NO_SLOT,
        };
        let ops = self.pointer.press(
            inventory,
            Layout::Player,
            slot,
            button,
            shift,
            double && !matches!(target, Target::Grid(_)),
        );
        if held {
            return Vec::new();
        }
        match target {
            Target::Menu(_) => self.run_all(ops, inventory, items),
            _ => self.click_elsewhere(target, button, shift, inventory, items),
        }
    }

    /// The mouse moved with a button held.
    pub fn drag(
        &mut self,
        point: (f32, f32),
        size: (f32, f32),
        inventory: &InventoryState,
        items: &ItemRegistry,
    ) {
        if self.dragging {
            self.scroll_to(point.1 - origin(size.0, size.1).1);
        }
        let Some(Target::Menu(menu)) = self.target(&self.hit(point, size)) else {
            return;
        };
        match &mut self.middle_drag {
            Some(slots) => {
                if !slots.contains(&menu) && Layout::Player.can_drag_to(inventory, items, menu, 0) {
                    slots.push(menu);
                }
            }
            None => self
                .pointer
                .drag(inventory, items, Layout::Player, menu as i16),
        }
    }

    /// Handles a mouse release.
    pub fn release(
        &mut self,
        point: (f32, f32),
        size: (f32, f32),
        button: i8,
        shift: bool,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
    ) -> Writes {
        self.dragging = false;
        let target = self.target(&self.hit(point, size));
        if button == BUTTON_MIDDLE {
            let Some(slots) = self.middle_drag.take() else {
                return Vec::new();
            };
            if slots.is_empty() {
                return match target {
                    Some(Target::Menu(menu)) => self.clone_slot(menu, inventory, items),
                    Some(Target::Trash) => {
                        inventory.cursor = Slot::empty();
                        Vec::new()
                    }
                    _ => Vec::new(),
                };
            }
            // Start, one per slot and end, with the quick craft type 2 in the button.
            let op = |slot: i16, button: i8| ClickOp {
                slot,
                button,
                mode: MODE_QUICK_CRAFT,
                drag: None,
            };
            let mut ops = vec![op(OUTSIDE, 8)];
            ops.extend(slots.iter().map(|&menu| op(menu as i16, 9)));
            ops.push(ClickOp {
                drag: Some(slots),
                ..op(OUTSIDE, 10)
            });
            return self.run_all(ops, inventory, items);
        }
        let slot = match target {
            Some(Target::Menu(menu)) => menu as i16,
            _ => NO_SLOT,
        };
        if let Some(moved) = self
            .pointer
            .take_double_shift(Layout::Player, slot, button, shift)
        {
            return self.move_likes(&moved, slot as usize, inventory, items);
        }
        let held = !inventory.cursor.is_empty();
        let pressed_with_item = self.pointer.dragging();
        let ops = self
            .pointer
            .release(inventory, Layout::Player, slot, button, shift);
        if !ops.is_empty() {
            return self.run_all(ops, inventory, items);
        }
        match target {
            Some(Target::Menu(_)) | None => Vec::new(),
            Some(target) if held && pressed_with_item => {
                self.click_elsewhere(target, button, shift, inventory, items)
            }
            Some(_) => Vec::new(),
        }
    }

    /// Shift double click: every slot that holds the same stack when its turn
    /// comes is shift clicked, also one an earlier click has just filled.
    fn move_likes(
        &mut self,
        moved: &Slot,
        clicked: usize,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
    ) -> Writes {
        let mut out = Vec::new();
        if moved.is_empty() {
            return out;
        }
        for menu in 0..inventory.player_slots.len() {
            let held = &inventory.player_slots[menu];
            let shown = self.survival || (MENU_HOTBAR_FIRST..MENU_HOTBAR_END).contains(&menu);
            if shown
                && !held.is_empty()
                && same_kind(held, moved)
                && Layout::Player.same_inventory(menu, clicked)
            {
                let op = ClickOp {
                    slot: menu as i16,
                    button: BUTTON_LEFT,
                    mode: MODE_QUICK_MOVE,
                    drag: None,
                };
                out.extend(self.run(&op, inventory, items));
            }
        }
        out
    }

    /// A click on anything but a player slot.
    fn click_elsewhere(
        &mut self,
        target: Target,
        button: i8,
        shift: bool,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
    ) -> Writes {
        match target {
            Target::Grid(index) => {
                self.click_grid(index, button, shift, inventory, items);
                Vec::new()
            }
            Target::Trash if shift => {
                inventory
                    .player_slots
                    .iter_mut()
                    .for_each(|slot| *slot = Slot::empty());
                (0..inventory.player_slots.len())
                    .map(|menu| (menu as i16, Slot::empty()))
                    .collect()
            }
            Target::Trash => {
                inventory.cursor = Slot::empty();
                Vec::new()
            }
            // Either button throws the whole stack (run 50931456060).
            Target::Outside if !inventory.cursor.is_empty() => {
                vec![(DROP_SLOT, std::mem::take(&mut inventory.cursor))]
            }
            _ => Vec::new(),
        }
    }

    /// Middle click on a player slot: a full stack of its item on an empty cursor.
    fn clone_slot(
        &mut self,
        menu: usize,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
    ) -> Writes {
        if inventory.cursor.is_empty()
            && let Some(slot) = inventory.player_slots.get(menu)
            && !slot.is_empty()
        {
            let mut stack = slot.clone();
            stack.count = max_stack_size(items, stack.item_id);
            inventory.cursor = stack;
        }
        self.run_all(
            vec![ClickOp {
                slot: menu as i16,
                button: BUTTON_MIDDLE,
                mode: MODE_CLONE,
                drag: None,
            }],
            inventory,
            items,
        )
    }

    fn click_grid(
        &mut self,
        index: usize,
        button: i8,
        shift: bool,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
    ) {
        let entry = self.shown[index];
        let id = self.entries[entry].id;
        if id == 0 {
            return;
        }
        let max = max_stack_size(items, id);
        let cursor = &mut inventory.cursor;
        if button == BUTTON_MIDDLE {
            if cursor.is_empty() {
                *cursor = self.entry_slot(entry, max);
            }
            return;
        }
        let same = !cursor.is_empty()
            && cursor.item_id == id
            && cursor.added == self.entries[entry].components
            && cursor.removed.is_empty();
        if same {
            if button == BUTTON_RIGHT {
                cursor.count -= 1;
            } else if shift {
                cursor.count = max;
            } else if cursor.count < max {
                cursor.count += 1;
            }
        } else if cursor.is_empty() {
            *cursor = self.entry_slot(entry, if shift { max } else { 1 });
        } else if button == BUTTON_LEFT {
            cursor.count = 0;
        } else {
            cursor.count -= 1;
        }
        if cursor.count <= 0 {
            *cursor = Slot::empty();
        }
    }

    fn run_all(
        &mut self,
        ops: Vec<ClickOp>,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
    ) -> Writes {
        let mut out = Vec::new();
        for op in ops {
            out.extend(self.run(&op, inventory, items));
        }
        out
    }

    /// Plays one click out on the player menu. In the survival tab every click
    /// is followed by the slots that changed; in an item tab only the hotbar
    /// is in the menu, and a click whose button ends in binary 10 (middle
    /// click, the end of a drag, the keys 3 and 7) sends all nine of it.
    fn run(
        &mut self,
        op: &ClickOp,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
    ) -> Writes {
        let mut view = InventoryState::default();
        view.player_slots.clone_from(&inventory.player_slots);
        view.cursor.clone_from(&inventory.cursor);
        view.bundle_selected = inventory.bundle_selected;
        if !self.survival {
            let hidden_offhand = op.mode == MODE_PICKUP_ALL || op.mode == MODE_QUICK_MOVE;
            for (menu, slot) in view.player_slots.iter_mut().enumerate() {
                let shown = (MENU_HOTBAR_FIRST..MENU_HOTBAR_END).contains(&menu)
                    || (menu == OFFHAND_MENU && !hidden_offhand);
                if !shown {
                    *slot = Slot::empty();
                }
            }
        }
        let mut menu = MenuCopy::of(&view, Layout::Player, items);
        let before = menu.slots.clone();
        match (&op.drag, op.mode) {
            (Some(slots), _) if op.button & 8 != 0 => menu.finish_creative_drag(slots),
            (Some(slots), _) => menu.finish_drag(slots, op.button & 4 != 0),
            // A shift click in an item tab empties the hotbar slot.
            (None, MODE_QUICK_MOVE) if !self.survival => {
                if let Some(slot) = usize::try_from(op.slot)
                    .ok()
                    .and_then(|i| menu.slots.get_mut(i))
                {
                    *slot = Slot::empty();
                }
            }
            (None, MODE_PICKUP | MODE_QUICK_MOVE | MODE_SWAP | MODE_PICKUP_ALL) => {
                menu.click(op.slot, op.button, op.mode);
            }
            _ => {}
        }
        menu.commit(&mut view, &before);
        for (index, (now, old)) in menu.slots.iter().zip(&before).enumerate() {
            if now != old {
                inventory.player_slots[index].clone_from(now);
            }
        }
        inventory.cursor = view.cursor;
        if self.survival {
            return inventory.creative_changes();
        }
        if op.button & 3 == 2 {
            return (MENU_HOTBAR_FIRST..MENU_HOTBAR_END)
                .map(|menu| (menu as i16, inventory.player_slots[menu].clone()))
                .collect();
        }
        let in_hotbar = usize::try_from(op.slot)
            .is_ok_and(|menu| (MENU_HOTBAR_FIRST..MENU_HOTBAR_END).contains(&menu));
        if in_hotbar {
            inventory.creative_changes()
        } else {
            Vec::new()
        }
    }

    /// A mouse button past left and right going down or up.
    #[allow(clippy::too_many_arguments)]
    pub fn extra_button(
        &mut self,
        point: (f32, f32),
        size: (f32, f32),
        button: u8,
        input: BoundInput,
        pressed: bool,
        shift: bool,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
    ) -> Writes {
        // Unless it is pick block, any of these buttons takes one off a held
        // stack over the item grid, and beside the survival tab drops it.
        if !input.pick && !inventory.cursor.is_empty() {
            match self.target(&self.hit(point, size)) {
                Some(Target::Grid(index)) => {
                    if !pressed {
                        self.click_grid(index, BUTTON_RIGHT, shift, inventory, items);
                    }
                    return Writes::new();
                }
                Some(Target::Outside) if self.survival => {
                    if pressed {
                        return Writes::new();
                    }
                    let mut writes =
                        self.press(point, size, BUTTON_LEFT, shift, false, inventory, items);
                    writes.extend(self.release(point, size, BUTTON_LEFT, shift, inventory, items));
                    return writes;
                }
                _ => {}
            }
        }
        // With a stack on the cursor only the middle button still drags over
        // slots, whatever it is bound to; an empty cursor follows pick block.
        let clicks = if inventory.cursor.is_empty() {
            input.pick
        } else {
            button == 2
        };
        // A release belongs to the press that began it, whatever it did since.
        if clicks || (!pressed && button == 2 && self.middle_drag.is_some()) {
            return if pressed {
                let double = self.double_click(point, size, 2);
                self.press(point, size, 2, shift, double, inventory, items)
            } else {
                self.release(point, size, 2, shift, inventory, items)
            };
        }
        if !pressed || input.swap.is_none() {
            return Writes::new();
        }
        self.slot_key(point, size, input, false, inventory, items)
            .unwrap_or_default()
    }

    /// A hotbar, off hand, pick block or drop input on the slot under the
    /// mouse. `None` when the mouse is on no slot, so a key is free to be typed.
    pub fn slot_key(
        &mut self,
        point: (f32, f32),
        size: (f32, f32),
        input: BoundInput,
        control: bool,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
    ) -> Option<Writes> {
        let target = match self.target(&self.hit(point, size))? {
            Target::Outside | Target::Gap => return None,
            target => target,
        };
        // The focused search field keeps every key but a digit over a slot with an item.
        let empty = matches!(target, Target::Menu(menu) if inventory.player_slots[menu].is_empty());
        if self.typing && (empty || !matches!(input.swap, Some(SlotKey::Hotbar(_)))) {
            return None;
        }
        let swap = input.swap.filter(|_| inventory.cursor.is_empty());
        // A hotbar key does not use the key up: pick block or drop bound to it
        // too then act on what the slot holds.
        let mut writes = match swap {
            Some(key) => self.swap_key(target, key, inventory, items),
            None => Writes::new(),
        };
        let picked = input.pick && self.clone_key(target, inventory, items);
        if !picked && input.drop {
            writes.extend(self.drop_key(target, control, inventory, items));
        }
        Some(writes)
    }

    fn swap_key(
        &mut self,
        target: Target,
        key: SlotKey,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
    ) -> Writes {
        let button = match key {
            SlotKey::Hotbar(column) => column as i8,
            SlotKey::Offhand => OFFHAND_BUTTON,
        };
        match target {
            Target::Menu(menu) => self.run_all(
                vec![ClickOp {
                    slot: menu as i16,
                    button,
                    mode: MODE_SWAP,
                    drag: None,
                }],
                inventory,
                items,
            ),
            Target::Grid(index) => {
                let entry = self.shown[index];
                let max = max_stack_size(items, self.entries[entry].id);
                let to = match key {
                    SlotKey::Hotbar(column) => MENU_HOTBAR_FIRST + usize::from(column),
                    _ => OFFHAND_MENU,
                };
                inventory.player_slots[to] = self.entry_slot(entry, max);
                inventory.creative_changes()
            }
            _ => Writes::new(),
        }
    }

    /// The pick block key: a full stack of what is under the mouse goes to an
    /// empty cursor.
    fn clone_key(
        &self,
        target: Target,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
    ) -> bool {
        if !inventory.cursor.is_empty() {
            return false;
        }
        let stack = match target {
            Target::Grid(index) => {
                let entry = self.shown[index];
                self.entry_slot(entry, max_stack_size(items, self.entries[entry].id))
            }
            Target::Menu(menu) => {
                let mut stack = inventory.player_slots[menu].clone();
                if !stack.is_empty() {
                    stack.count = max_stack_size(items, stack.item_id);
                }
                stack
            }
            _ => return false,
        };
        if stack.is_empty() {
            return false;
        }
        inventory.cursor = stack;
        true
    }

    fn drop_key(
        &mut self,
        target: Target,
        control: bool,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
    ) -> Writes {
        match target {
            Target::Grid(index) => {
                let entry = self.shown[index];
                let id = self.entries[entry].id;
                let count = if control {
                    max_stack_size(items, id)
                } else {
                    1
                };
                vec![(DROP_SLOT, self.entry_slot(entry, count))]
            }
            Target::Menu(menu) => {
                let slot = &mut inventory.player_slots[menu];
                if slot.is_empty() {
                    return Vec::new();
                }
                let mut thrown = slot.clone();
                if !control {
                    thrown.count = 1;
                }
                slot.count -= thrown.count;
                if slot.count <= 0 {
                    *slot = Slot::empty();
                }
                let left = slot.clone();
                let mut out = vec![(DROP_SLOT, thrown)];
                if self.survival {
                    // Sent directly: the next click repeats it.
                    out.push((menu as i16, left));
                } else {
                    out.extend(inventory.creative_changes());
                }
                out
            }
            _ => Vec::new(),
        }
    }

    /// The icons of the grid cells currently on screen, row by row.
    pub fn grid_icons(&self, icon_for: &mut dyn FnMut(&Slot) -> SlotIcon) -> Vec<SlotIcon> {
        self.shown
            .iter()
            .skip(self.scroll * COLUMNS)
            .take(ROWS * COLUMNS)
            .map(|&index| {
                // The saved hotbars' empty slots hold nothing.
                if index == self.blank_entry {
                    SlotIcon::EMPTY
                } else {
                    icon_for(&self.entry_slot(index, 1))
                }
            })
            .collect()
    }

    /// The stack a grid entry gives: the item with its variant's components.
    fn entry_slot(&self, index: usize, count: i32) -> Slot {
        let entry = &self.entries[index];
        Slot {
            count,
            item_id: entry.id,
            added: entry.components.clone(),
            removed: Vec::new(),
        }
    }

    /// The player menu slot of the survival tab under `point`.
    pub fn survival_menu_at(&self, point: (f32, f32), size: (f32, f32)) -> Option<usize> {
        match self.hit(point, size) {
            Hit::Menu(menu) if self.survival => Some(menu),
            _ => None,
        }
    }

    /// The stack under `point`, for the item tooltip.
    pub fn hovered_slot(
        &self,
        point: (f32, f32),
        size: (f32, f32),
        player_slots: &[Slot],
    ) -> Option<Slot> {
        match self.target(&self.hit(point, size))? {
            Target::Grid(index) => Some(self.entry_slot(self.shown[index], 1)),
            Target::Menu(menu) => player_slots.get(menu).filter(|s| !s.is_empty()).cloned(),
            _ => None,
        }
    }

    /// The names of the tabs that list the stack under `point`: the search tab's tooltip shows
    /// them under the item's name (run 50577188211, frames cr15 and cr16).
    pub fn hovered_tabs(&self, point: (f32, f32), size: (f32, f32)) -> Vec<&str> {
        let Hit::Grid(index) = self.hit(point, size) else {
            return Vec::new();
        };
        if self.tab.is_some() || self.hotbars {
            return Vec::new();
        }
        // A tab lists the item when it holds any variant of it (the real tooltip of a level II
        // book names the Ingredients tab, which lists only level III).
        let id = self.entries[self.shown[index]].id;
        self.tabs
            .iter()
            .filter(|tab| tab.items.iter().any(|&entry| self.entries[entry].id == id))
            .map(|tab| tab.name.as_str())
            .collect()
    }

    /// Fills in what the variants of potions, tipped arrows and enchanted books hold, with the
    /// ids of the server's registries; after this the screen leaves the tooltip to the game.
    pub fn resolve_variants(
        &mut self,
        lookups: &RegistryLookups,
        text_of: &dyn Fn(&Slot) -> String,
    ) {
        for entry in &mut self.entries {
            let variant = entry.variant.as_deref().unwrap_or_default();
            let component = match entry.kind.as_deref().unwrap_or_default() {
                "potion" | "splash_potion" | "lingering_potion" | "tipped_arrow" => lookups
                    .id("minecraft:potion", &format!("minecraft:{variant}"))
                    .map(|id| {
                        DataComponent::PotionContents(Box::new(PotionContents {
                            potion_id: i32::try_from(id).ok(),
                            custom_color: None,
                            custom_effects: Vec::new(),
                            custom_name: None,
                        }))
                    }),
                "enchanted_book" => variant.split_once(':').and_then(|(name, level)| {
                    let id = lookups.id("minecraft:enchantment", &format!("minecraft:{name}"))?;
                    Some(DataComponent::StoredEnchantments(vec![(
                        i32::try_from(id).ok()?,
                        level.parse().ok()?,
                    )]))
                }),
                "suspicious_stew" => variant.split_once(':').and_then(|(name, ticks)| {
                    let id = lookups.id("minecraft:mob_effect", &format!("minecraft:{name}"))?;
                    Some(DataComponent::SuspiciousStewEffects(vec![
                        SuspiciousStewEffect {
                            effect_id: i32::try_from(id).ok()?,
                            duration: ticks.parse().ok()?,
                        },
                    ]))
                }),
                "ominous_bottle" => variant
                    .parse()
                    .ok()
                    .map(DataComponent::OminousBottleAmplifier),
                "goat_horn" => lookups
                    .id("minecraft:instrument", &format!("minecraft:{variant}"))
                    .and_then(|id| i32::try_from(id).ok())
                    .map(|id| {
                        DataComponent::Instrument(Box::new(EitherHolder::Holder(
                            RegistryHolder::Registry(id),
                        )))
                    }),
                "painting" => lookups
                    .id(
                        "minecraft:painting_variant",
                        &format!("minecraft:{variant}"),
                    )
                    .and_then(|id| i32::try_from(id).ok())
                    .map(|id| {
                        DataComponent::PaintingVariant(Box::new(RegistryHolder::Registry(id)))
                    }),
                _ => None,
            };
            entry.components = component.into_iter().collect();
            if entry.id == 0 || entry.label.is_empty() {
                continue;
            }
            // The real search matches the tooltip text of a stack: a song, an attribute header
            // or a potion's "No Effects" finds it, a tab's name or an id without `:` does not (runs
            // 51052808673 and 51059107614).
            let slot = Slot {
                count: 1,
                item_id: entry.id,
                added: entry.components.clone(),
                removed: Vec::new(),
            };
            let text = text_of(&slot).to_lowercase();
            entry.search = text;
        }
        self.resolved = true;
    }

    /// The tab sprite of `tab`: top or bottom row, selected or not, and its column in the row.
    fn tab_sprite(&self, tab: Option<usize>) -> Sprite {
        const TABS: [[Sprite; 7]; 4] = [
            [
                Sprite::TabTopUnselected1,
                Sprite::TabTopUnselected2,
                Sprite::TabTopUnselected3,
                Sprite::TabTopUnselected4,
                Sprite::TabTopUnselected5,
                Sprite::TabTopUnselected6,
                Sprite::TabTopUnselected7,
            ],
            [
                Sprite::TabTopSelected1,
                Sprite::TabTopSelected2,
                Sprite::TabTopSelected3,
                Sprite::TabTopSelected4,
                Sprite::TabTopSelected5,
                Sprite::TabTopSelected6,
                Sprite::TabTopSelected7,
            ],
            [
                Sprite::TabBottomUnselected1,
                Sprite::TabBottomUnselected2,
                Sprite::TabBottomUnselected3,
                Sprite::TabBottomUnselected4,
                Sprite::TabBottomUnselected5,
                Sprite::TabBottomUnselected6,
                Sprite::TabBottomUnselected7,
            ],
            [
                Sprite::TabBottomSelected1,
                Sprite::TabBottomSelected2,
                Sprite::TabBottomSelected3,
                Sprite::TabBottomSelected4,
                Sprite::TabBottomSelected5,
                Sprite::TabBottomSelected6,
                Sprite::TabBottomSelected7,
            ],
        ];
        let (row, column) = match tab {
            None => (0, 6),
            Some(index) if index < TOP_ROW_TABS => (0, index),
            Some(index) => (2, index - TOP_ROW_TABS),
        };
        TABS[row + usize::from(self.tab == tab && !self.hotbars && !self.survival)][column.min(6)]
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        ui: &mut Ui,
        mouse: (f32, f32),
        textures: &ContainerTextures,
        grid: &[SlotIcon],
        hotbar: &[SlotIcon],
        menu: &[SlotIcon],
        tab_icons: &[SlotIcon],
        cursor: SlotIcon,
    ) {
        crate::v774_containers::draw_dim(ui);
        let size = ui.size();
        let (ox, oy) = origin(size.0, size.1);
        let panel = if self.survival {
            Background::CreativeInventory
        } else if self.tab.is_none() {
            Background::CreativeSearch
        } else {
            Background::CreativeItems
        };
        let sheet = textures.sheet(panel);
        self.draw_tabs(ui, ox, oy, tab_icons, textures, false);
        match sheet {
            Some(src) => ui.sprite(ox, oy, PANEL_WIDTH, PANEL_HEIGHT, src, rgb(0xffffff)),
            None => {
                ui.rect(ox, oy, PANEL_WIDTH, PANEL_HEIGHT, rgba(0x0c0c0c, 0.86), 2.0);
                ui.stroke(
                    ox,
                    oy,
                    PANEL_WIDTH,
                    PANEL_HEIGHT,
                    rgba(0xffffff, 0.14),
                    2.0,
                    1.0,
                );
            }
        }
        self.draw_tabs(ui, ox, oy, tab_icons, textures, true);
        if self.survival {
            self.draw_survival(
                ui,
                (ox, oy),
                mouse,
                textures,
                hotbar,
                menu,
                cursor,
                sheet.is_some(),
            );
            return;
        }
        if self.tab.is_none() {
            let color = if sheet.is_some() { 0x404040 } else { 0xdddddd };
            crate::v774_containers::label(ui, ox + 8.0, oy + 6.0, "Search Items", color, false);
            self.draw_search(ui, ox, oy, sheet.is_some());
        } else if self.hotbars {
            let color = if sheet.is_some() { 0x404040 } else { 0xdddddd };
            crate::v774_containers::label(
                ui,
                ox + 8.0,
                oy + 6.0,
                &self.hotbars_title,
                color,
                false,
            );
        } else if let Some(tab) = self.tab {
            let color = if sheet.is_some() { 0x404040 } else { 0xdddddd };
            crate::v774_containers::label(
                ui,
                ox + 8.0,
                oy + 6.0,
                &self.tabs[tab].name,
                color,
                false,
            );
        }
        let hit = self.hit(mouse, size);
        for row in 0..ROWS {
            for column in 0..COLUMNS {
                let (x, y) = (
                    ox + GRID_X + column as f32 * CELL,
                    oy + GRID_Y + row as f32 * CELL,
                );
                if sheet.is_none() {
                    draw_cell(ui, x, y);
                }
                let hovered = slot_hovered(mouse, x, y);
                textures.highlight_back(ui, x, y, hovered);
                if let Some(icon) = grid.get(row * COLUMNS + column) {
                    draw_stack(ui, x, y, *icon);
                }
                textures.highlight_front(ui, x, y, hovered);
            }
        }
        for (column, icon) in hotbar.iter().take(HOTBAR_SLOTS).enumerate() {
            let (x, y) = (ox + GRID_X + column as f32 * CELL, oy + HOTBAR_Y);
            if sheet.is_none() {
                draw_cell(ui, x, y);
            }
            let hovered = slot_hovered(mouse, x, y);
            textures.highlight_back(ui, x, y, hovered);
            draw_stack(ui, x, y, *icon);
            textures.highlight_front(ui, x, y, hovered);
        }
        self.draw_bar(ui, ox, oy, textures);
        if let Hit::Grid(index) = hit
            && !self.hotbars
            && !self.resolved
        {
            let entry = &self.entries[self.shown[index]];
            // A variant shows its kind beside the item's name (the real client builds the
            // full name from the components, which the list does not carry yet).
            match &entry.variant {
                Some(kind) => {
                    let label = format!("{} ({})", entry.label, kind.replace('_', " "));
                    self.draw_tooltip(ui, mouse, &label);
                }
                None => self.draw_tooltip(ui, mouse, &entry.label),
            }
        }
        draw_stack(ui, mouse.0 - 8.0, mouse.1 - 8.0, cursor);
    }

    /// Draws the selected tab or the others: those go under the panel, the selected one over it.
    fn draw_tabs(
        &self,
        ui: &mut Ui,
        ox: f32,
        oy: f32,
        icons: &[SlotIcon],
        textures: &ContainerTextures,
        selected: bool,
    ) {
        let all = (0..self.tabs.len()).map(Some).chain(std::iter::once(None));
        for (position, tab) in all.enumerate() {
            if self.tabs.is_empty() {
                break;
            }
            if (self.tab == tab && !self.hotbars && !self.survival) != selected {
                continue;
            }
            let (x, y) = self.tab_pos(tab);
            let top_row = y < 0.0;
            match textures.sprite(self.tab_sprite(tab)) {
                // The sprite is 32 high; the rows show 28 of it, the rest is under the panel.
                Some(src) => {
                    let sprite_y = if top_row { y } else { y - 4.0 };
                    ui.sprite(ox + x, oy + sprite_y, src[2], src[3], src, rgb(0xffffff));
                }
                None => {
                    let shade = if selected { 0x2e2e2e } else { 0x161616 };
                    ui.rect(
                        ox + x,
                        oy + y,
                        TAB_WIDTH,
                        TAB_HEIGHT,
                        rgba(shade, 0.95),
                        2.0,
                    );
                }
            }
            if let Some(icon) = icons.get(position) {
                let icon_y = if top_row { y + 9.0 } else { y + 3.0 };
                draw_stack(ui, ox + x + 5.0, oy + icon_y, *icon);
            }
        }
        if self.tabs.is_empty() {
            return;
        }
        // The real client also shows the saved hotbars tab (top) and the survival inventory tab
        // (bottom) in the sixth column; they are not listings yet.
        let count = self.tabs.len() + 1;
        let top = if self.hotbars {
            Sprite::TabTopSelected6
        } else {
            Sprite::TabTopUnselected6
        };
        for (extra, open, sprite, x, y) in [
            (count, self.hotbars, top, EXTRA_TOP_X, -TAB_HEIGHT),
            (
                count + 1,
                self.survival,
                if self.survival {
                    Sprite::TabBottomSelected7
                } else {
                    Sprite::TabBottomUnselected7
                },
                EXTRA_BOTTOM_X,
                PANEL_HEIGHT,
            ),
        ] {
            if open != selected {
                continue;
            }
            if let Some(src) = textures.sprite(sprite) {
                let sprite_y = if y < 0.0 { y } else { y - 4.0 };
                ui.sprite(ox + x, oy + sprite_y, src[2], src[3], src, rgb(0xffffff));
            }
            if let Some(icon) = icons.get(extra) {
                let icon_y = if y < 0.0 { y + 9.0 } else { y + 3.0 };
                draw_stack(ui, ox + x + 5.0, oy + icon_y, *icon);
            }
        }
    }

    /// The survival inventory tab: the player's armour, offhand, 27 slots and hotbar on the
    /// `tab_inventory` sheet (positions measured on run 50561435637, frame cr12).
    #[allow(clippy::too_many_arguments)]
    fn draw_survival(
        &self,
        ui: &mut Ui,
        (ox, oy): (f32, f32),
        mouse: (f32, f32),
        textures: &ContainerTextures,
        hotbar: &[SlotIcon],
        menu: &[SlotIcon],
        cursor: SlotIcon,
        sheet: bool,
    ) {
        // The player model is drawn by the GPU between the panel and the slots.
        ui.split_for_models();
        let slot = |ui: &mut Ui, x: f32, y: f32, icon: Option<&SlotIcon>, empty: Option<Sprite>| {
            let (x, y) = (ox + x, oy + y);
            if !sheet {
                draw_cell(ui, x, y);
            }
            let hovered = slot_hovered(mouse, x, y);
            textures.highlight_back(ui, x, y, hovered);
            match icon {
                Some(icon) if !icon.is_empty() => draw_stack(ui, x, y, *icon),
                _ => {
                    if let Some(src) = empty.and_then(|s| textures.sprite(s)) {
                        ui.sprite(x, y, 16.0, 16.0, src, rgb(0xffffff));
                    }
                }
            }
            textures.highlight_front(ui, x, y, hovered);
        };
        for (menu_slot, x, y, sprite) in EQUIPMENT {
            slot(ui, x, y, menu.get(menu_slot), Some(sprite));
        }
        for cell in 0..27 {
            let (x, y) = (
                GRID_X + (cell % COLUMNS) as f32 * CELL,
                MAIN_Y + (cell / COLUMNS) as f32 * CELL,
            );
            slot(ui, x, y, menu.get(9 + cell), None);
        }
        for (column, icon) in hotbar.iter().take(HOTBAR_SLOTS).enumerate() {
            slot(
                ui,
                GRID_X + column as f32 * CELL,
                HOTBAR_Y,
                Some(icon),
                None,
            );
        }
        slot(ui, TRASH.0, TRASH.1, None, None);
        draw_stack(ui, mouse.0 - 8.0, mouse.1 - 8.0, cursor);
    }

    fn draw_search(&self, ui: &mut Ui, ox: f32, oy: f32, sprite_panel: bool) {
        let (x, y) = (ox + SEARCH_X, oy + SEARCH_Y);
        if !sprite_panel {
            ui.rect(x, y, SEARCH_WIDTH, SEARCH_HEIGHT, rgba(0x000000, 0.6), 0.0);
            let border = if self.typing { 0xffffff } else { 0x555555 };
            ui.stroke(x, y, SEARCH_WIDTH, SEARCH_HEIGHT, rgb(border), 0.0, 1.0);
        }
        if self.query.text().is_empty() && !self.typing {
            label(ui, x, y, "Search", 0x777777, false);
            return;
        }
        // The box is nine rows tall and cuts the last row off.
        let at = (x, y, SEARCH_WIDTH, 10.0);
        self.query.draw(ui, at, 0xffffff, SEARCH_FIELD, self.typing);
    }

    fn draw_bar(&self, ui: &mut Ui, ox: f32, oy: f32, textures: &ContainerTextures) {
        let (x, y) = (ox + BAR_X, oy + GRID_Y);
        let scroller = if self.max_scroll() == 0 {
            Sprite::CreativeScrollerDisabled
        } else {
            Sprite::CreativeScroller
        };
        if let Some(src) = textures.sprite(scroller) {
            ui.sprite(x, y + self.thumb_top(), src[2], src[3], src, rgb(0xffffff));
            return;
        }
        ui.rect(x, y, BAR_WIDTH, BAR_HEIGHT, rgba(0x000000, 0.5), 0.0);
        let color = if self.max_scroll() == 0 {
            0x555555
        } else {
            0xc0c0c0
        };
        ui.rect(
            x + 1.0,
            y + self.thumb_top(),
            BAR_WIDTH - 2.0,
            self.thumb_height(),
            rgb(color),
            0.0,
        );
    }

    fn draw_tooltip(&self, ui: &mut Ui, mouse: (f32, f32), label: &str) {
        let line = crate::v774_tooltip::TooltipLine {
            text: label.to_string(),
            color: 0xffffff,
            italic: false,
        };
        crate::v774_chat::draw_tooltip(ui, &crate::v774_tooltip::spans(vec![line]), mouse);
    }
}

/// Whether the mouse is on the slot whose item sits at `(x, y)`.
fn slot_hovered(mouse: (f32, f32), x: f32, y: f32) -> bool {
    inside(mouse, x - 1.0, y - 1.0, CELL, CELL)
}

/// The frame of a slot, for when the game's own panel is missing.
fn draw_cell(ui: &mut Ui, x: f32, y: f32) {
    let (x, y) = (x - 1.0, y - 1.0);
    ui.rect(x, y, CELL, CELL, rgba(0x1e1e1e, 0.92), 0.0);
    ui.stroke(x, y, CELL, CELL, rgba(0x3a3a3a, 0.9), 0.0, 1.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f32, f32) = (427.0, 240.0);

    fn registry(count: usize) -> ItemRegistry {
        let body: Vec<String> = (0..count)
            .map(|index| format!(r#""minecraft:item_{index:03}": {{}}"#))
            .collect();
        let report = format!("{{{}}}", body.join(","));
        ItemRegistry::from_items_report(report.as_bytes()).unwrap()
    }

    fn creative(count: usize) -> (Creative, ItemRegistry) {
        let items = registry(count);
        (Creative::new(&items, &HashMap::new()), items)
    }

    fn grid_cell(column: usize, row: usize) -> (f32, f32) {
        let (ox, oy) = origin(SIZE.0, SIZE.1);
        (
            ox + GRID_X + column as f32 * CELL + 4.0,
            oy + GRID_Y + row as f32 * CELL + 4.0,
        )
    }

    fn hotbar_cell(column: usize) -> (f32, f32) {
        let (ox, oy) = origin(SIZE.0, SIZE.1);
        (
            ox + GRID_X + column as f32 * CELL + 4.0,
            oy + HOTBAR_Y + 4.0,
        )
    }

    fn stack(item_id: i32, count: i32) -> Slot {
        Slot {
            count,
            item_id,
            added: Vec::new(),
            removed: Vec::new(),
        }
    }

    /// Press and release of one button, with everything both of them wrote.
    fn click(
        creative: &mut Creative,
        point: (f32, f32),
        button: i8,
        shift: bool,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
    ) -> Writes {
        let mut out = creative.press(point, SIZE, button, shift, false, inventory, items);
        out.extend(creative.release(point, SIZE, button, shift, inventory, items));
        out
    }

    #[test]
    fn clicking_an_item_adds_one_and_shift_takes_a_stack() {
        let (mut creative, items) = creative(100);
        let mut inv = InventoryState::default();
        assert!(
            click(
                &mut creative,
                grid_cell(1, 0),
                BUTTON_LEFT,
                false,
                &mut inv,
                &items
            )
            .is_empty()
        );
        assert_eq!(inv.cursor, stack(2, 1));
        click(
            &mut creative,
            grid_cell(1, 0),
            BUTTON_LEFT,
            false,
            &mut inv,
            &items,
        );
        assert_eq!(inv.cursor, stack(2, 2));
        click(
            &mut creative,
            grid_cell(1, 0),
            BUTTON_RIGHT,
            false,
            &mut inv,
            &items,
        );
        assert_eq!(inv.cursor, stack(2, 1));
        click(
            &mut creative,
            grid_cell(0, 0),
            BUTTON_LEFT,
            false,
            &mut inv,
            &items,
        );
        assert!(inv.cursor.is_empty(), "another item empties the cursor");
        click(
            &mut creative,
            grid_cell(0, 0),
            BUTTON_LEFT,
            true,
            &mut inv,
            &items,
        );
        assert_eq!(inv.cursor, stack(1, max_stack_size(&items, 1)));
    }

    #[test]
    fn scrolling_changes_which_item_a_cell_holds() {
        let (mut creative, items) = creative(100);
        let mut inv = InventoryState::default();
        creative.scroll(-1);
        click(
            &mut creative,
            grid_cell(0, 0),
            BUTTON_LEFT,
            false,
            &mut inv,
            &items,
        );
        assert_eq!(inv.cursor.item_id, 10);
    }

    #[test]
    fn a_right_click_places_one_item_with_its_components() {
        let (mut creative, items) = creative(100);
        let mut inv = InventoryState::default();
        let mut held = stack(1, 2);
        held.added = vec![DataComponent::Damage(3)];
        inv.cursor = held.clone();
        let writes = click(
            &mut creative,
            hotbar_cell(0),
            BUTTON_RIGHT,
            false,
            &mut inv,
            &items,
        );
        held.count = 1;
        assert_eq!(writes, vec![(36, held.clone())]);
        assert_eq!(inv.cursor, held);
    }

    #[test]
    fn empty_cells_past_the_last_item_do_nothing() {
        let (mut creative, items) = creative(4);
        let mut inv = InventoryState::default();
        click(
            &mut creative,
            grid_cell(5, 3),
            BUTTON_LEFT,
            false,
            &mut inv,
            &items,
        );
        assert!(inv.cursor.is_empty());
    }

    #[test]
    fn typing_in_the_search_box_filters_the_grid() {
        let (mut creative, items) = creative(100);
        let (ox, oy) = origin(SIZE.0, SIZE.1);
        let mut inv = InventoryState::default();
        click(
            &mut creative,
            (ox + 100.0, oy + 10.0),
            BUTTON_LEFT,
            false,
            &mut inv,
            &items,
        );
        assert!(creative.typing());
        creative.key(KeyCode::Digit4, Some("4"), Mods::default());
        creative.key(KeyCode::Digit2, Some("2"), Mods::default());
        assert_eq!(creative.shown, vec![41]);
        creative.key(KeyCode::Backspace, None, Mods::default());
        assert_eq!(
            creative.shown.len(),
            19,
            "items 040 to 049 plus 004, 014 ... match '4'"
        );
        creative.key(KeyCode::Enter, None, Mods::default());
        assert!(!creative.typing());
        click(
            &mut creative,
            grid_cell(0, 0),
            BUTTON_LEFT,
            false,
            &mut inv,
            &items,
        );
        assert_eq!(inv.cursor.item_id, 4);
        assert!(!creative.stop_typing());
    }

    #[test]
    fn the_scroll_bar_jumps_and_drags() {
        let (mut creative, items) = creative(100);
        let (ox, oy) = origin(SIZE.0, SIZE.1);
        let bottom = (ox + BAR_X + 4.0, oy + GRID_Y + BAR_HEIGHT - 1.0);
        let mut inv = InventoryState::default();
        creative.press(bottom, SIZE, BUTTON_LEFT, false, false, &mut inv, &items);
        assert_eq!(creative.scroll, creative.max_scroll());
        creative.drag((bottom.0, oy + GRID_Y), SIZE, &inv, &items);
        assert_eq!(creative.scroll, 0);
        creative.release(bottom, SIZE, BUTTON_LEFT, false, &mut inv, &items);
        creative.drag(bottom, SIZE, &inv, &items);
        assert_eq!(creative.scroll, 0, "a released bar ignores the mouse");
    }

    #[test]
    fn a_slot_is_hit_from_its_frame_one_pixel_around_the_item() {
        let (creative, _) = creative(100);
        let (ox, oy) = origin(SIZE.0, SIZE.1);
        let (x, y) = (ox + GRID_X, oy + GRID_Y);
        assert_eq!(creative.hit((x - 1.0, y - 1.0), SIZE), Hit::Grid(0));
        assert_eq!(creative.hit((x + 16.9, y + 16.9), SIZE), Hit::Grid(0));
        assert_eq!(creative.hit((x + 17.0, y), SIZE), Hit::Grid(1));
        assert_eq!(creative.hit((x - 1.1, y), SIZE), Hit::Panel);
        let hotbar = oy + HOTBAR_Y;
        assert_eq!(creative.hit((x - 1.0, hotbar - 1.0), SIZE), Hit::Hotbar(0));
        assert!(slot_hovered((x + 16.9, y - 1.0), x, y));
        assert!(!slot_hovered((x + 17.0, y), x, y));
    }

    #[test]
    fn the_screen_draws_the_panel_cells_and_the_held_stack() {
        let (creative, _) = creative(100);
        let icon = SlotIcon {
            rgb: 0x808080,
            count: 1,
            slot: None,
            glint: false,
            bar: None,
            cooldown: 0,
        };
        let grid = creative.grid_icons(&mut |_| icon);
        assert_eq!(grid.len(), ROWS * COLUMNS);
        let mut ui = Ui::new();
        ui.begin(1280, 720, 3.0);
        let bare = {
            creative.draw(
                &mut ui,
                (0.0, 0.0),
                &ContainerTextures::empty(),
                &[],
                &[SlotIcon::EMPTY; 9],
                &[],
                &[],
                SlotIcon::EMPTY,
            );
            ui.vertex_count()
        };
        let mut ui = Ui::new();
        ui.begin(1280, 720, 3.0);
        creative.draw(
            &mut ui,
            (0.0, 0.0),
            &ContainerTextures::empty(),
            &grid,
            &[icon; 9],
            &[],
            &[],
            icon,
        );
        assert_eq!(
            (ui.vertex_count() - bare) / 4,
            grid.len() + 9 + 1,
            "one quad per item icon, hotbar icon and the cursor stack"
        );
    }

    #[test]
    fn the_tabs_list_the_items_the_real_client_lists() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../mako-difftest/traces/1.21.11-creative");
        let list: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("items.json")).unwrap()).unwrap();
        let listing: Vec<_> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                (
                    entry["name"].as_str().unwrap().to_string(),
                    i32::try_from(entry["max"].as_i64().unwrap()).unwrap(),
                    serde_json::Map::new(),
                )
            })
            .collect();
        let items = ItemRegistry::from_listing(listing);
        let creative = Creative::new(&items, &HashMap::new());
        let dump: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("creative_tabs.json")).unwrap())
                .unwrap();
        let real: Vec<&serde_json::Value> = dump
            .as_array()
            .unwrap()
            .iter()
            .filter(|tab| tab["type"] == "CATEGORY" && tab["name"] != OPERATOR_TAB)
            .collect();
        assert_eq!(creative.tabs.len(), real.len());
        for (tab, real) in creative.tabs.iter().zip(&real) {
            assert_eq!(real["name"].as_str().unwrap(), tab.name);
            let mut wanted: Vec<&str> = Vec::new();
            for item in real["items"].as_array().unwrap() {
                let name = item.as_str().unwrap().split([' ', '*']).next().unwrap();
                wanted.push(name);
            }
            let ours: Vec<String> = tab
                .items
                .iter()
                .map(|&index| {
                    format!(
                        "minecraft:{}",
                        items
                            .name(creative.entries[index].id as u16)
                            .unwrap()
                            .trim_start_matches("minecraft:")
                    )
                })
                .collect();
            assert_eq!(ours, wanted, "{}", tab.name);
        }
    }

    #[test]
    fn pressing_a_tab_switches_the_listing_and_hides_search() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../mako-difftest/traces/1.21.11-creative");
        let list: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("items.json")).unwrap()).unwrap();
        let listing: Vec<_> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                (
                    entry["name"].as_str().unwrap().to_string(),
                    i32::try_from(entry["max"].as_i64().unwrap()).unwrap(),
                    serde_json::Map::new(),
                )
            })
            .collect();
        let items = ItemRegistry::from_listing(listing);
        let mut creative = Creative::new(&items, &HashMap::new());
        assert_eq!(creative.tab, Some(0));
        let first = creative.shown.len();
        let (ox, oy) = origin(SIZE.0, SIZE.1);
        let (x, y) = creative.tab_pos(Some(5));
        creative.press(
            (ox + x + 3.0, oy + y + 3.0),
            SIZE,
            0,
            false,
            false,
            &mut InventoryState::default(),
            &items,
        );
        assert_eq!(creative.tab, Some(5));
        assert_ne!(creative.shown.len(), first);
        let (x, y) = creative.tab_pos(None);
        creative.press(
            (ox + x + 3.0, oy + y + 3.0),
            SIZE,
            0,
            false,
            false,
            &mut InventoryState::default(),
            &items,
        );
        assert_eq!(creative.tab, None);
        assert!(creative.shown.len() > 1500);
    }
}
