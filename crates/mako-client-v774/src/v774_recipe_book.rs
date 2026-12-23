//! The recipe book of the 1.21.11 crafting screens, laid out like the real
//! client: the book panel left of the screen, category tabs on its left edge,
//! a search box, the craftable filter, a 5 x 4 page of recipes and the page
//! arrows. The panel texture and every sprite come from the player's jar. The
//! book sits left of the inventory or crafting table screen; opening it moves
//! that screen to the right.

use std::collections::HashMap;

use mako_protocol::v774::containers::SlotDisplay;
use mako_protocol::v774::play::serverbound::PlaceRecipe;
use mako_protocol::v774::recipe_book::FLAG_HIGHLIGHT;
use mako_protocol::v774::recipe_book::clientbound::{
    PlaceGhostRecipe, RecipeBookAdd, RecipeBookSettings,
};
use mako_protocol::v774::recipe_book::serverbound::{ChangeRecipeBookSettings, SeenRecipe};
use mako_protocol::v774::recipe_book::{
    BOOK_BLAST_FURNACE, BOOK_CRAFTING, BOOK_FURNACE, BOOK_SMOKER, CATEGORY_BLAST_FURNACE_BLOCKS,
    CATEGORY_BLAST_FURNACE_MISC, CATEGORY_CRAFTING_BUILDING, CATEGORY_CRAFTING_EQUIPMENT,
    CATEGORY_CRAFTING_MISC, CATEGORY_CRAFTING_REDSTONE, CATEGORY_FURNACE_BLOCKS,
    CATEGORY_FURNACE_FOOD, CATEGORY_FURNACE_MISC, CATEGORY_SMOKER_FOOD, RecipeDisplay,
};
use mako_protocol::v774::slot::HolderSet;
use mako_render::{Ui, Weight, rgb, rgba};
use mako_world_v774::inventory::CRAFTING_TABLE_CRAFT_SLOTS;
use mako_world_v774::{InventoryState, ItemRegistry, PLAYER_MENU_SLOTS, RegistryLookups};
use winit::keyboard::KeyCode;

use crate::v774_containers::{Background, ContainerTextures, Sprite, draw_item, item_label};
use crate::v774_crafting::table_slot_rect;
use crate::v774_edit::{Field, Mods};
use crate::v774_hud::{
    IconResolver, SlotIcon, inventory_origin, inventory_slot_rect, item_icon, layout_width,
};

const BOOK_WIDTH: f32 = 147.0;
const BOOK_HEIGHT: f32 = 166.0;
const BOOK_OFFSET: i32 = 86;
const NARROW_WIDTH: i32 = 379;
const PANEL_HEIGHT: i32 = 166;
/// The most tabs a screen's book has (the crafting books have five).
const MAX_TABS: usize = 5;
const TAB_X: f32 = -30.0;
const TAB_Y: f32 = 3.0;
const TAB_WIDTH: f32 = 35.0;
const TAB_HEIGHT: f32 = 27.0;
const TAB_SELECTED_SHIFT: f32 = 2.0;
const SEARCH_X: f32 = 25.0;
const SEARCH_Y: f32 = 13.0;
const SEARCH_WIDTH: f32 = 81.0;
const SEARCH_HEIGHT: f32 = 14.0;
const FILTER_X: f32 = 110.0;
const FILTER_Y: f32 = 12.0;
const FILTER_WIDTH: f32 = 26.0;
const FILTER_HEIGHT: f32 = 16.0;
const GRID_X: f32 = 11.0;
const GRID_Y: f32 = 31.0;
const CELL: f32 = 25.0;
const COLUMNS: usize = 5;
const ROWS: usize = 4;
const PAGE_SIZE: usize = COLUMNS * ROWS;
const PAGE_BUTTON_Y: f32 = 137.0;
const FORWARD_X: f32 = 93.0;
const BACKWARD_X: f32 = 38.0;
const PAGE_BUTTON_WIDTH: f32 = 12.0;
const PAGE_BUTTON_HEIGHT: f32 = 17.0;
const PAGE_LABEL_CENTER: f32 = 73.0;
const PAGE_LABEL_Y: f32 = 145.0;
const BUTTON_WIDTH: f32 = 20.0;
const BUTTON_HEIGHT: f32 = 18.0;
const INVENTORY_BUTTON: (f32, f32) = (104.0, 61.0);
const TABLE_BUTTON: (f32, f32) = (5.0, 34.0);
const FURNACE_BUTTON: (f32, f32) = (20.0, 34.0);
const ICON: f32 = 16.0;
const TEXT_SIZE: f32 = 10.0;
const WHITE: u32 = 0xffffff;
pub(crate) const HINT: u32 = 0xa8a8a8;
pub(crate) const HINT_SHADOW: u32 = 0x2a2a2a;
const SEARCH_BORDER: u32 = 0xa0a0a0;
const MAX_SEARCH_CHARS: usize = 50;
const GRID_PLAYER: usize = 2;
const GRID_TABLE: usize = 3;
const FIRST_STORAGE: usize = 9;
const PLAYER_GRID: std::ops::Range<usize> = 1..5;
const BOOK_SHEET_ORIGIN: f32 = 1.0;
/// One tab of a book: its icon items and the categories it lists, in the order it lists them.
/// The search tab lists every category of the screen one after the other (real client: the
/// first page of the inventory book starts with the bundles and harnesses, which are
/// equipment; run 50476090248).
struct TabSpec {
    first: &'static str,
    second: Option<&'static str>,
    categories: &'static [i32],
}

const fn tab(
    first: &'static str,
    second: Option<&'static str>,
    categories: &'static [i32],
) -> TabSpec {
    TabSpec {
        first,
        second,
        categories,
    }
}

const CRAFTING_TABS: [TabSpec; 5] = [
    tab(
        "minecraft:compass",
        None,
        &[
            CATEGORY_CRAFTING_EQUIPMENT,
            CATEGORY_CRAFTING_BUILDING,
            CATEGORY_CRAFTING_MISC,
            CATEGORY_CRAFTING_REDSTONE,
        ],
    ),
    tab(
        "minecraft:iron_axe",
        Some("minecraft:golden_sword"),
        &[CATEGORY_CRAFTING_EQUIPMENT],
    ),
    tab("minecraft:bricks", None, &[CATEGORY_CRAFTING_BUILDING]),
    tab(
        "minecraft:lava_bucket",
        Some("minecraft:apple"),
        &[CATEGORY_CRAFTING_MISC],
    ),
    tab("minecraft:redstone", None, &[CATEGORY_CRAFTING_REDSTONE]),
];
/// The smelting categories on the wire after the crafting ones (`RecipeBookAdd`); the icons
/// are what the real furnace, blast furnace and smoker books show (runs 50509935832).
const FURNACE_TABS: [TabSpec; 4] = [
    tab(
        "minecraft:compass",
        None,
        &[
            CATEGORY_FURNACE_FOOD,
            CATEGORY_FURNACE_BLOCKS,
            CATEGORY_FURNACE_MISC,
        ],
    ),
    tab("minecraft:porkchop", None, &[CATEGORY_FURNACE_FOOD]),
    tab("minecraft:stone", None, &[CATEGORY_FURNACE_BLOCKS]),
    tab(
        "minecraft:lava_bucket",
        Some("minecraft:emerald"),
        &[CATEGORY_FURNACE_MISC],
    ),
];
const BLAST_TABS: [TabSpec; 3] = [
    tab(
        "minecraft:compass",
        None,
        &[CATEGORY_BLAST_FURNACE_BLOCKS, CATEGORY_BLAST_FURNACE_MISC],
    ),
    tab(
        "minecraft:redstone_ore",
        None,
        &[CATEGORY_BLAST_FURNACE_BLOCKS],
    ),
    tab(
        "minecraft:iron_shovel",
        Some("minecraft:golden_leggings"),
        &[CATEGORY_BLAST_FURNACE_MISC],
    ),
];
const SMOKER_TABS: [TabSpec; 2] = [
    tab("minecraft:compass", None, &[CATEGORY_SMOKER_FOOD]),
    tab("minecraft:porkchop", None, &[CATEGORY_SMOKER_FOOD]),
];
/// The recipes of a collection that is shown with several recipes change their
/// icon every 30 ticks.
const CYCLE_TICKS: f32 = 30.0;
const CATEGORIES: usize = 10;

/// Which crafting screen the book is attached to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Inventory,
    Table,
    Furnace,
    BlastFurnace,
    Smoker,
}

impl Screen {
    fn button(self) -> (f32, f32) {
        match self {
            Self::Inventory => INVENTORY_BUTTON,
            Self::Table => TABLE_BUTTON,
            Self::Furnace | Self::BlastFurnace | Self::Smoker => FURNACE_BUTTON,
        }
    }

    fn grid_width(self) -> usize {
        match self {
            Self::Inventory => GRID_PLAYER,
            Self::Table => GRID_TABLE,
            Self::Furnace | Self::BlastFurnace | Self::Smoker => 1,
        }
    }

    /// The book of the settings packets this screen uses.
    fn book(self) -> usize {
        match self {
            Self::Inventory | Self::Table => BOOK_CRAFTING as usize,
            Self::Furnace => BOOK_FURNACE as usize,
            Self::BlastFurnace => BOOK_BLAST_FURNACE as usize,
            Self::Smoker => BOOK_SMOKER as usize,
        }
    }

    fn smelting(self) -> bool {
        self.book() != BOOK_CRAFTING as usize
    }

    fn tabs(self) -> &'static [TabSpec] {
        match self {
            Self::Inventory | Self::Table => &CRAFTING_TABS,
            Self::Furnace => &FURNACE_TABS,
            Self::BlastFurnace => &BLAST_TABS,
            Self::Smoker => &SMOKER_TABS,
        }
    }
}

/// What a click on the book wants done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// Not on the book: the screen handles the click.
    Ignored,
    /// The book took the click; what it sends waits in [`RecipeBookUi::drain`].
    Handled,
}

/// What the book sends to the server, in the order it wants it sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookPacket {
    Settings(ChangeRecipeBookSettings),
    Place(PlaceRecipe),
    Seen(SeenRecipe),
}

/// What the book needs to know about the player to tell craftable recipes.
pub struct Ctx<'a> {
    pub inventory: &'a InventoryState,
    pub lookups: &'a RegistryLookups,
    pub items: &'a ItemRegistry,
    pub language: &'a HashMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    Toggle,
    Tab(usize),
    Recipe(usize),
    Backward,
    Forward,
    Filter,
    Search,
    Panel,
}

/// The grid a recipe needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    Shaped(usize, usize),
    Shapeless(usize),
    /// One ingredient in a furnace's input slot.
    Smelting,
}

impl Fit {
    fn fits(self, grid: usize) -> bool {
        match self {
            Self::Shaped(width, height) => width <= grid && height <= grid,
            Self::Shapeless(count) => count <= grid * grid,
            Self::Smelting => true,
        }
    }
}

#[derive(Debug)]
struct Entry {
    display_id: i32,
    category: i32,
    group: Option<i32>,
    result: (i32, i32),
    /// The item sets the recipe needs, the smallest set first.
    needs: Vec<Box<[i32]>>,
    fit: Fit,
    /// What the overlay draws: the ingredient shown in each of the 3 x 3 cells (a furnace
    /// recipe has its one ingredient first).
    shown: [Option<i32>; 9],
    /// The server flagged it as new; cleared once the book told the server it was seen.
    highlight: bool,
}

/// Recipes of one category that share a group (or one recipe without a group): one
/// cell of the book. `recipes` are indices into `entries`, in display id order.
#[derive(Debug)]
struct Collection {
    recipes: Vec<u32>,
}

/// The grouped-recipe popup: every selected recipe of one collection, with the clicked
/// cell's corner it hangs from.
#[derive(Debug)]
struct Overlay {
    /// The clicked cell's top left corner on screen.
    corner: (f32, f32),
    /// Entry indices, in the collection's order.
    recipes: Vec<u32>,
    /// The 3 x 3 pictures, filled by `prepare`.
    icons: Vec<[SlotIcon; 9]>,
}

#[derive(Debug)]
struct Ghost {
    /// A furnace ghost: the ingredient, a fuel and the result, each in its own slot.
    furnace: bool,
    width: usize,
    shapeless: bool,
    items: Vec<Option<i32>>,
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    icon: SlotIcon,
    craftable: bool,
    many: bool,
}

const EMPTY_CELL: Cell = Cell {
    icon: SlotIcon::EMPTY,
    craftable: false,
    many: false,
};

#[derive(Debug)]
pub struct RecipeBookUi {
    entries: Vec<Entry>,
    craftable: Vec<bool>,
    collections: Vec<Collection>,
    by_category: [Vec<u32>; CATEGORIES],
    /// The grid the open screen has: 2 for the player inventory, 3 for the table.
    grid: usize,
    /// Collections shown for the tab, search and filter, in order.
    view: Vec<u32>,
    time: f32,
    outbox: Vec<BookPacket>,
    open: bool,
    filtering: bool,
    tab: usize,
    page: usize,
    search: Field,
    focused: bool,
    names: Vec<String>,
    dirty: bool,
    counts: Vec<(i32, i32)>,
    used: Vec<i32>,
    cells: [Cell; PAGE_SIZE],
    tab_icons: [[SlotIcon; 2]; MAX_TABS],
    /// The screen the book is on and the open / filtering settings of each book.
    screen: Screen,
    books: [(bool, bool); 4],
    page_label: String,
    ghost: Option<Ghost>,
    ghost_icons: [SlotIcon; GRID_TABLE * GRID_TABLE],
    /// The open recipe overlay of a collection with several recipes.
    overlay: Option<Overlay>,
    /// The book button was the last thing clicked: it stays highlighted until another click.
    button_focused: bool,
}

impl Default for RecipeBookUi {
    fn default() -> Self {
        Self::new()
    }
}

const OVERLAY_RIGHT: f32 = 144.0;
const OVERLAY_BOTTOM: f32 = 139.0;

/// The top left corner of overlay cell `index` on a plate at (`x`, `y`).
fn overlay_cell(x: f32, y: f32, columns: usize, index: usize) -> (f32, f32) {
    (
        x + 4.0 + (index % columns) as f32 * 25.0,
        y + 5.0 + (index / columns) as f32 * 25.0,
    )
}

/// Draws a nine-slice sprite: corners and edges `border` pixels wide, the middle stretched.
fn nine_slice(ui: &mut Ui, src: [f32; 4], (x, y, w, h): (f32, f32, f32, f32), border: f32) {
    let [u, v, sw, sh] = src;
    let b = border;
    let (mw, mh) = (w - 2.0 * b, h - 2.0 * b);
    let (smw, smh) = (sw - 2.0 * b, sh - 2.0 * b);
    let parts = [
        (x, y, b, b, u, v, b, b),
        (x + b, y, mw, b, u + b, v, smw, b),
        (x + w - b, y, b, b, u + sw - b, v, b, b),
        (x, y + b, b, mh, u, v + b, b, smh),
        (x + b, y + b, mw, mh, u + b, v + b, smw, smh),
        (x + w - b, y + b, b, mh, u + sw - b, v + b, b, smh),
        (x, y + h - b, b, b, u, v + sh - b, b, b),
        (x + b, y + h - b, mw, b, u + b, v + sh - b, smw, b),
        (x + w - b, y + h - b, b, b, u + sw - b, v + sh - b, b, b),
    ];
    for (dx, dy, dw, dh, su, sv, sw2, sh2) in parts {
        ui.sprite(dx, dy, dw, dh, [su, sv, sw2, sh2], rgb(WHITE));
    }
}

/// The ingredient each cell of the overlay's 3 x 3 picture shows, top left first.
fn overlay_cells(display: &RecipeDisplay, lookups: &RegistryLookups) -> [Option<i32>; 9] {
    let mut cells = [None; 9];
    match display {
        RecipeDisplay::Shaped {
            width,
            height,
            ingredients,
            ..
        } => {
            let (width, height) = (
                usize::try_from(*width).unwrap_or(0),
                usize::try_from(*height).unwrap_or(0),
            );
            if width <= 3 && height <= 3 {
                for (index, ingredient) in ingredients.iter().enumerate().take(width * height) {
                    cells[(index / width) * 3 + index % width] = shown_item(ingredient, lookups);
                }
            }
        }
        RecipeDisplay::Shapeless { ingredients, .. } => {
            for (cell, ingredient) in cells.iter_mut().zip(ingredients) {
                *cell = shown_item(ingredient, lookups);
            }
        }
        RecipeDisplay::Furnace { ingredient, .. } => cells[0] = shown_item(ingredient, lookups),
        _ => {}
    }
    cells
}

/// The ghost's stand-in for "any fuel".
const FUEL_GHOST: i32 = -1;

/// A furnace's input, fuel and result slot items, from the panel's corner.
const FURNACE_GHOST_SLOTS: [(f32, f32); 3] = [(56.0, 17.0), (56.0, 53.0), (116.0, 35.0)];

/// The corner of the slot (its border included) that shows ingredient `index` of a
/// crafting ghost.
fn ghost_slot(
    ghost: &Ghost,
    index: usize,
    screen: Screen,
    panel: (f32, f32),
) -> Option<(f32, f32)> {
    let cell = if ghost.shapeless {
        index
    } else {
        (index / ghost.width) * screen.grid_width() + index % ghost.width
    };
    let slot = 1 + cell;
    match screen {
        Screen::Table => table_slot_rect(panel, slot),
        Screen::Inventory => inventory_slot_rect(panel, slot),
        Screen::Furnace | Screen::BlastFurnace | Screen::Smoker => {
            Some((panel.0 + 55.0, panel.1 + 16.0))
        }
    }
}

fn shown_item(display: &SlotDisplay, lookups: &RegistryLookups) -> Option<i32> {
    match display {
        SlotDisplay::Item(id) => Some(*id),
        SlotDisplay::ItemStack(slot) if !slot.is_empty() => Some(slot.item_id),
        SlotDisplay::Tag(tag) => lookups.item_tag(tag).and_then(|ids| ids.first().copied()),
        SlotDisplay::WithRemainder { input, .. } => shown_item(input, lookups),
        SlotDisplay::Composite(all) => all.iter().find_map(|d| shown_item(d, lookups)),
        _ => None,
    }
}

fn inside(point: (f32, f32), x: f32, y: f32, w: f32, h: f32) -> bool {
    (x..x + w).contains(&point.0) && (y..y + h).contains(&point.1)
}

/// The book's top-left corner for a screen of `size` (vanilla integer maths).
fn book_origin(size: (f32, f32)) -> (f32, f32) {
    let (width, height) = (size.0.ceil() as i32, size.1.ceil() as i32);
    let offset = if width < NARROW_WIDTH { 0 } else { BOOK_OFFSET };
    (
        ((width - BOOK_WIDTH as i32) / 2 - offset) as f32,
        ((height - PANEL_HEIGHT) / 2) as f32,
    )
}

fn sprite_or_fill(
    ui: &mut Ui,
    textures: &ContainerTextures,
    sprite: Sprite,
    (x, y): (f32, f32),
    (w, h): (f32, f32),
    fallback: u32,
) {
    match textures.sprite(sprite) {
        Some(src) => ui.sprite(x, y, w, h, src, rgb(WHITE)),
        None => ui.rect(x, y, w, h, rgb(fallback), 0.0),
    }
}

impl RecipeBookUi {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            craftable: Vec::new(),
            collections: Vec::new(),
            by_category: Default::default(),
            grid: GRID_PLAYER,
            view: Vec::new(),
            time: 0.0,
            outbox: Vec::new(),
            open: false,
            filtering: false,
            tab: 0,
            page: 0,
            search: Field::new(MAX_SEARCH_CHARS),
            focused: false,
            names: Vec::new(),
            dirty: true,
            counts: Vec::new(),
            used: Vec::new(),
            cells: [EMPTY_CELL; PAGE_SIZE],
            tab_icons: [[SlotIcon::EMPTY; 2]; MAX_TABS],
            screen: Screen::Inventory,
            books: [(false, false); 4],
            page_label: String::new(),
            ghost: None,
            ghost_icons: [SlotIcon::EMPTY; GRID_TABLE * GRID_TABLE],
            overlay: None,
            button_focused: false,
        }
    }

    /// Whether the book panel of the current screen is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether key presses go to the search box.
    pub fn typing(&self) -> bool {
        self.open && self.focused
    }

    /// A crafting screen opened: an open book starts with the search box
    /// ready for typing, like the real client.
    pub fn screen_opened(&mut self, screen: Screen) {
        self.select(screen);
        self.focused = self.open;
        self.ghost = None;
        self.button_focused = false;
    }

    /// Moves to the book of `screen`: each book keeps its own open and filter settings.
    fn select(&mut self, screen: Screen) {
        if self.screen == screen {
            return;
        }
        let old = self.screen.book();
        self.books[old] = (self.open, self.filtering);
        self.screen = screen;
        let (open, filtering) = self.books[screen.book()];
        self.open = open;
        self.filtering = filtering;
        self.dirty = true;
        if screen.book() != old {
            self.tab = 0;
            self.page = 0;
            self.ghost = None;
        }
    }

    /// The width the screen lays itself out in: wider while the book is open.
    pub fn layout(&self, width: f32) -> f32 {
        layout_width(width, self.open)
    }

    pub fn add(&mut self, packet: &RecipeBookAdd, lookups: &RegistryLookups) {
        if packet.replace {
            self.entries.clear();
        }
        for entry in &packet.entries {
            // Crafting displays sit in the crafting categories, smelting ones in the smelting
            // categories; anything else is not a book recipe.
            let fits_category = match entry.display {
                RecipeDisplay::Shaped { .. } | RecipeDisplay::Shapeless { .. } => {
                    (CATEGORY_CRAFTING_BUILDING..=CATEGORY_CRAFTING_MISC).contains(&entry.category)
                }
                RecipeDisplay::Furnace { .. } => {
                    (CATEGORY_FURNACE_FOOD..=CATEGORY_SMOKER_FOOD).contains(&entry.category)
                }
                _ => false,
            };
            if !fits_category {
                continue;
            }
            let Some(result) = entry.display.result().shown_item() else {
                continue;
            };
            let fit = match &entry.display {
                RecipeDisplay::Shaped { width, height, .. } => Fit::Shaped(
                    usize::try_from(*width).unwrap_or(usize::MAX),
                    usize::try_from(*height).unwrap_or(usize::MAX),
                ),
                RecipeDisplay::Shapeless { ingredients, .. } => Fit::Shapeless(ingredients.len()),
                RecipeDisplay::Furnace { .. } => Fit::Smelting,
                _ => continue,
            };
            let mut needs: Vec<Box<[i32]>> = entry
                .requirements
                .iter()
                .flatten()
                .map(|set| match set {
                    HolderSet::Ids(ids) => {
                        let mut ids = ids.clone();
                        ids.sort_unstable();
                        ids.into()
                    }
                    HolderSet::Tag(tag) => {
                        let mut ids = lookups.item_tag(tag).unwrap_or_default().to_vec();
                        ids.sort_unstable();
                        ids.into()
                    }
                })
                .collect();
            needs.sort_by_key(|set| set.len());
            let kept = Entry {
                display_id: entry.display_id,
                category: entry.category,
                group: entry.group,
                result,
                needs,
                fit,
                shown: overlay_cells(&entry.display, lookups),
                highlight: entry.flags & FLAG_HIGHLIGHT != 0,
            };
            match self
                .entries
                .iter()
                .position(|known| known.display_id == entry.display_id)
            {
                Some(at) => self.entries[at] = kept,
                None => self.entries.push(kept),
            }
        }
        self.entries_changed();
    }

    pub fn remove(&mut self, display_ids: &[i32]) {
        self.entries
            .retain(|entry| !display_ids.contains(&entry.display_id));
        self.entries_changed();
    }

    /// The entries are kept in display id order (the real client walks its
    /// recipes in that order); collections are built from them.
    fn entries_changed(&mut self) {
        self.entries.sort_by_key(|entry| entry.display_id);
        self.craftable.clear();
        self.craftable.resize(self.entries.len(), false);
        self.names.clear();
        self.collections.clear();
        for list in &mut self.by_category {
            list.clear();
        }
        let mut groups: HashMap<(i32, i32), u32> = HashMap::new();
        for (at, entry) in self.entries.iter().enumerate() {
            let Some(list) = usize::try_from(entry.category)
                .ok()
                .and_then(|category| self.by_category.get_mut(category))
            else {
                continue;
            };
            let existing = entry
                .group
                .and_then(|group| groups.get(&(entry.category, group)).copied());
            match existing {
                Some(index) => self.collections[index as usize].recipes.push(at as u32),
                None => {
                    let index = self.collections.len() as u32;
                    self.collections.push(Collection {
                        recipes: vec![at as u32],
                    });
                    list.push(index);
                    if let Some(group) = entry.group {
                        groups.insert((entry.category, group), index);
                    }
                }
            }
        }
        self.dirty = true;
    }

    pub fn settings(&mut self, packet: &RecipeBookSettings) {
        for (kept, book) in self.books.iter_mut().zip(packet.books) {
            *kept = (book.open, book.filtering);
        }
        let (open, filtering) = self.books[self.screen.book()];
        self.open = open;
        self.filtering = filtering;
        self.dirty = true;
    }

    pub fn set_ghost(&mut self, packet: &PlaceGhostRecipe, lookups: &RegistryLookups) {
        let (width, shapeless, ingredients) = match &packet.display {
            RecipeDisplay::Shaped {
                width, ingredients, ..
            } => (
                usize::try_from(*width).unwrap_or(1).max(1),
                false,
                ingredients,
            ),
            RecipeDisplay::Shapeless { ingredients, .. } => (1, true, ingredients),
            RecipeDisplay::Furnace {
                ingredient, result, ..
            } => {
                self.ghost = Some(Ghost {
                    furnace: true,
                    width: 1,
                    shapeless: true,
                    // Any fuel shows as a coal block (the real book cycles the fuels; the frame
                    // caught a dark hexagon).
                    items: vec![
                        shown_item(ingredient, lookups),
                        Some(FUEL_GHOST),
                        shown_item(result, lookups),
                    ],
                });
                return;
            }
            _ => return,
        };
        self.ghost = Some(Ghost {
            furnace: false,
            width,
            shapeless,
            items: ingredients
                .iter()
                .map(|display| shown_item(display, lookups))
                .collect(),
        });
    }

    /// The screen with the book closed.
    pub fn screen_closed(&mut self) {
        self.ghost = None;
        self.button_focused = false;
    }

    fn pages(&self) -> usize {
        self.view.len().div_ceil(PAGE_SIZE).max(1)
    }

    fn count_items(&mut self, inventory: &InventoryState) {
        self.counts.clear();
        let table = inventory
            .open_container
            .as_ref()
            .filter(|open| open.slots.len() >= CRAFTING_TABLE_CRAFT_SLOTS);
        let grid: &[mako_protocol::v774::slot::Slot] = if self.screen.smelting() {
            // The furnace's input slot counts with the inventory.
            inventory
                .open_container
                .as_ref()
                .map_or(&[], |open| &open.slots[..open.slots.len().min(1)])
        } else {
            match table {
                Some(open) => &open.slots[1..CRAFTING_TABLE_CRAFT_SLOTS],
                None => &inventory.player_slots[PLAYER_GRID],
            }
        };
        let storage = &inventory.player_slots[FIRST_STORAGE..PLAYER_MENU_SLOTS];
        for stack in grid.iter().chain(storage) {
            if stack.is_empty() {
                continue;
            }
            match self.counts.iter_mut().find(|(id, _)| *id == stack.item_id) {
                Some((_, count)) => *count += stack.count,
                None => self.counts.push((stack.item_id, stack.count)),
            }
        }
    }

    fn can_craft(entry: &Entry, counts: &[(i32, i32)], used: &mut [i32]) -> bool {
        used.fill(0);
        entry.needs.iter().all(|set| {
            let found = counts
                .iter()
                .zip(used.iter_mut())
                .find(|((id, count), used)| set.binary_search(id).is_ok() && **used < *count);
            match found {
                Some((_, used)) => {
                    *used += 1;
                    true
                }
                None => false,
            }
        })
    }

    /// Whether a recipe is listed for the open screen's grid.
    fn suitable(&self, at: u32) -> bool {
        self.entries[at as usize].fit.fits(self.grid)
    }

    /// The recipes of a collection a cell offers: those that fit the grid, and
    /// only the craftable ones while the filter is on.
    fn selected(&self, collection: u32) -> impl Iterator<Item = u32> + '_ {
        self.collections[collection as usize]
            .recipes
            .iter()
            .copied()
            .filter(move |&at| {
                self.suitable(at) && (!self.filtering || self.craftable[at as usize])
            })
    }

    /// The recipe a cell offers right now: the book cycles through the
    /// selected ones every 30 ticks.
    fn current(&self, collection: u32) -> Option<u32> {
        let count = self.selected(collection).count();
        if count == 0 {
            return None;
        }
        let turn = (self.time / CYCLE_TICKS).floor() as usize % count;
        self.selected(collection).nth(turn)
    }

    fn rebuild_view(
        &mut self,
        lookups: &RegistryLookups,
        items: &ItemRegistry,
        language: &HashMap<String, String>,
    ) {
        let query = self.search.text().trim().to_lowercase();
        if !query.is_empty() && self.names.len() != self.entries.len() {
            self.names = self
                .entries
                .iter()
                .map(|entry| item_label(entry.result.0, lookups, items, language).to_lowercase())
                .collect();
        }
        let mut view = std::mem::take(&mut self.view);
        view.clear();
        let tabs = self.screen.tabs();
        for &category in tabs[self.tab.min(tabs.len() - 1)].categories {
            let Some(list) = usize::try_from(category)
                .ok()
                .and_then(|category| self.by_category.get(category))
            else {
                continue;
            };
            for &collection in list {
                let shown = self
                    .selected(collection)
                    .any(|at| query.is_empty() || self.names[at as usize].contains(&query));
                if shown {
                    view.push(collection);
                }
            }
        }
        self.view = view;
        self.page = self.page.min(self.pages() - 1);
        self.page_label.clear();
        let label = format!("{}/{}", self.page + 1, self.pages());
        self.page_label.push_str(&label);
        self.dirty = false;
        self.mark_seen();
    }

    /// Tells the server about every new recipe the page now shows, like the
    /// real client does whenever it lays out a page.
    fn mark_seen(&mut self) {
        let first = self.page * PAGE_SIZE;
        for index in first..(first + PAGE_SIZE).min(self.view.len()) {
            let collection = self.view[index];
            for position in 0..self.collections[collection as usize].recipes.len() {
                let at = self.collections[collection as usize].recipes[position];
                let entry = &self.entries[at as usize];
                let shown =
                    entry.fit.fits(self.grid) && (!self.filtering || self.craftable[at as usize]);
                if shown && entry.highlight {
                    self.outbox.push(BookPacket::Seen(SeenRecipe {
                        display_id: entry.display_id,
                    }));
                    self.entries[at as usize].highlight = false;
                }
            }
        }
    }

    /// Counts what the player can craft and rebuilds the list when something changed.
    fn refresh(&mut self, screen: Screen, ctx: &Ctx) {
        self.select(screen);
        if self.grid != screen.grid_width() {
            self.grid = screen.grid_width();
            self.dirty = true;
        }
        self.count_items(ctx.inventory);
        self.used.clear();
        self.used.resize(self.counts.len(), 0);
        for at in 0..self.entries.len() {
            let now = Self::can_craft(&self.entries[at], &self.counts, &mut self.used);
            if self.craftable[at] != now {
                self.craftable[at] = now;
                self.dirty = true;
            }
        }
        if self.dirty {
            self.rebuild_view(ctx.lookups, ctx.items, ctx.language);
        }
    }

    /// Time passes while the book is on screen (`ticks` of 1/20 s).
    pub fn advance(&mut self, ticks: f32) {
        if self.open {
            self.time += ticks;
        }
    }

    /// What the book wants sent, oldest first.
    pub fn drain(&mut self) -> std::vec::Drain<'_, BookPacket> {
        self.outbox.drain(..)
    }

    /// Updates what the next draw shows: which recipes the player can craft
    /// right now, the page, and the icons.
    pub fn prepare(&mut self, screen: Screen, ctx: &Ctx, resolve: IconResolver) {
        self.select(screen);
        if !self.open {
            return;
        }
        self.refresh(screen, ctx);
        let (lookups, items) = (ctx.lookups, ctx.items);
        for (icons, spec) in self.tab_icons.iter_mut().zip(screen.tabs()) {
            icons[0] = icon_named(spec.first, lookups, items, &mut *resolve);
            icons[1] = spec.second.map_or(SlotIcon::EMPTY, |name| {
                icon_named(name, lookups, items, &mut *resolve)
            });
        }
        let first = self.page * PAGE_SIZE;
        for index in 0..PAGE_SIZE {
            let cell = match self.view.get(first + index).copied() {
                Some(collection) => match self.current(collection) {
                    Some(at) => {
                        let entry = &self.entries[at as usize];
                        let craftable = self.collections[collection as usize]
                            .recipes
                            .iter()
                            .any(|&other| self.suitable(other) && self.craftable[other as usize]);
                        Cell {
                            // The real book draws the result icon without its count (real
                            // frames b01, b02: arrows, planks and sticks show none).
                            icon: item_icon(entry.result.0, 1, lookups, items, &mut *resolve),
                            craftable,
                            many: self.selected(collection).nth(1).is_some(),
                        }
                    }
                    None => EMPTY_CELL,
                },
                None => EMPTY_CELL,
            };
            self.cells[index] = cell;
        }
        if let Some(overlay) = &mut self.overlay {
            overlay.icons.clear();
            for &at in &overlay.recipes {
                let mut row = [SlotIcon::EMPTY; 9];
                for (icon, item) in row.iter_mut().zip(self.entries[at as usize].shown) {
                    if let Some(id) = item {
                        *icon = item_icon(id, 1, lookups, items, &mut *resolve);
                    }
                }
                overlay.icons.push(row);
            }
        }
        for (index, icon) in self.ghost_icons.iter_mut().enumerate() {
            *icon = match &self.ghost {
                Some(ghost) => {
                    ghost
                        .items
                        .get(index)
                        .copied()
                        .flatten()
                        .map_or(SlotIcon::EMPTY, |id| {
                            if id == FUEL_GHOST {
                                icon_named("minecraft:coal_block", lookups, items, &mut *resolve)
                            } else {
                                item_icon(id, 1, lookups, items, &mut *resolve)
                            }
                        })
                }
                None => SlotIcon::EMPTY,
            };
        }
    }

    fn panel(&self, size: (f32, f32)) -> (f32, f32) {
        inventory_origin(self.layout(size.0), size.1)
    }

    fn tab_rect(&self, book: (f32, f32), tab: usize) -> (f32, f32) {
        let shift = if tab == self.tab {
            TAB_SELECTED_SHIFT
        } else {
            0.0
        };
        (
            book.0 + TAB_X - shift,
            book.1 + TAB_Y + tab as f32 * TAB_HEIGHT,
        )
    }

    fn hit(&self, point: (f32, f32), size: (f32, f32), screen: Screen) -> Option<Hit> {
        let panel = self.panel(size);
        let (bx, by) = screen.button();
        if inside(
            point,
            panel.0 + bx,
            panel.1 + by,
            BUTTON_WIDTH,
            BUTTON_HEIGHT,
        ) {
            return Some(Hit::Toggle);
        }
        if !self.open {
            return None;
        }
        let book = book_origin(size);
        for tab in 0..screen.tabs().len() {
            let (x, y) = self.tab_rect(book, tab);
            if inside(point, x, y, TAB_WIDTH, TAB_HEIGHT) {
                return Some(Hit::Tab(tab));
            }
        }
        if !inside(point, book.0, book.1, BOOK_WIDTH, BOOK_HEIGHT) {
            return None;
        }
        let local = (point.0 - book.0, point.1 - book.1);
        if inside(local, SEARCH_X, SEARCH_Y, SEARCH_WIDTH, SEARCH_HEIGHT) {
            return Some(Hit::Search);
        }
        if inside(local, FILTER_X, FILTER_Y, FILTER_WIDTH, FILTER_HEIGHT) {
            return Some(Hit::Filter);
        }
        for index in 0..PAGE_SIZE {
            let x = GRID_X + (index % COLUMNS) as f32 * CELL;
            let y = GRID_Y + (index / COLUMNS) as f32 * CELL;
            if inside(local, x, y, CELL, CELL) {
                return Some(Hit::Recipe(index));
            }
        }
        if self.page > 0
            && inside(
                local,
                BACKWARD_X,
                PAGE_BUTTON_Y,
                PAGE_BUTTON_WIDTH,
                PAGE_BUTTON_HEIGHT,
            )
        {
            return Some(Hit::Backward);
        }
        if self.page + 1 < self.pages()
            && inside(
                local,
                FORWARD_X,
                PAGE_BUTTON_Y,
                PAGE_BUTTON_WIDTH,
                PAGE_BUTTON_HEIGHT,
            )
        {
            return Some(Hit::Forward);
        }
        Some(Hit::Panel)
    }

    fn send_settings(&mut self) {
        self.outbox
            .push(BookPacket::Settings(ChangeRecipeBookSettings {
                book: self.screen.book() as i32,
                open: self.open,
                filtering: self.filtering,
            }));
    }

    /// A left click at `point` on a screen of `size`. The packets it causes
    /// wait in [`Self::drain`].
    pub fn press(
        &mut self,
        point: (f32, f32),
        size: (f32, f32),
        screen: Screen,
        container_id: i32,
        make_all: bool,
        ctx: &Ctx,
    ) -> Press {
        self.ghost = None;
        if let Some(overlay) = self.overlay.take() {
            // A click on one of its cells places that recipe; any click closes it.
            if let Some(index) = self.overlay_cell_at(&overlay, point, size)
                && let Some(&at) = overlay.recipes.get(index)
            {
                self.outbox.push(BookPacket::Place(PlaceRecipe {
                    container_id,
                    recipe: self.entries[at as usize].display_id,
                    make_all,
                }));
            }
            return Press::Handled;
        }
        let hit = self.hit(point, size, screen);
        self.focused = self.open && hit == Some(Hit::Search);
        self.button_focused = hit == Some(Hit::Toggle);
        let Some(hit) = hit else {
            return Press::Ignored;
        };
        match hit {
            Hit::Toggle => {
                self.open = !self.open;
                self.focused = false;
                self.dirty = true;
                // The page is laid out first (and tells the server which
                // recipes it showed), then the setting goes out.
                if self.open {
                    self.refresh(screen, ctx);
                }
                self.send_settings();
            }
            Hit::Tab(tab) => {
                self.tab = tab;
                self.page = 0;
                self.dirty = true;
                self.refresh(screen, ctx);
            }
            Hit::Filter => {
                self.filtering = !self.filtering;
                self.page = 0;
                self.dirty = true;
                self.send_settings();
                self.refresh(screen, ctx);
            }
            Hit::Backward => {
                self.page = self.page.saturating_sub(1);
                self.dirty = true;
                self.refresh(screen, ctx);
            }
            Hit::Forward => {
                self.page = (self.page + 1).min(self.pages() - 1);
                self.dirty = true;
                self.refresh(screen, ctx);
            }
            Hit::Recipe(index) => {
                let at = self
                    .view
                    .get(self.page * PAGE_SIZE + index)
                    .and_then(|&collection| self.current(collection));
                if let Some(at) = at {
                    self.outbox.push(BookPacket::Place(PlaceRecipe {
                        container_id,
                        recipe: self.entries[at as usize].display_id,
                        make_all,
                    }));
                }
            }
            Hit::Search | Hit::Panel => {}
        }
        Press::Handled
    }

    /// A right click: on a cell holding several recipes it opens their overlay.
    pub fn press_right(&mut self, point: (f32, f32), size: (f32, f32), screen: Screen) -> Press {
        self.ghost = None;
        if self.overlay.take().is_some() {
            return Press::Handled;
        }

        let Some(Hit::Recipe(index)) = self.hit(point, size, screen) else {
            return Press::Ignored;
        };
        let Some(&collection) = self.view.get(self.page * PAGE_SIZE + index) else {
            return Press::Ignored;
        };
        let mut recipes: Vec<u32> = self.selected(collection).collect();
        // The real overlay lists the craftable recipes first (real frames ov14 and ov22).
        recipes.sort_by_key(|&at| !self.craftable[at as usize]);

        if recipes.len() < 2 {
            return Press::Ignored;
        }
        let book = book_origin(size);
        self.overlay = Some(Overlay {
            corner: (
                book.0 + GRID_X + (index % COLUMNS) as f32 * CELL,
                book.1 + GRID_Y + (index / COLUMNS) as f32 * CELL,
            ),
            icons: Vec::with_capacity(recipes.len()),
            recipes,
        });
        self.dirty = true;
        Press::Handled
    }

    /// The overlay's plate (x, y, width, height) and its column count. Measured on the real
    /// frames of run 50542287596: 4 columns up to 16 recipes, 5 above; 25 pixels a cell plus an
    /// 8 pixel frame; the plate hangs from the clicked cell and is pushed back inside the book
    /// (right limit 144 and bottom limit 139 from the book's corner).
    fn overlay_plate(overlay: &Overlay, size: (f32, f32)) -> ((f32, f32, f32, f32), usize) {
        let columns = if overlay.recipes.len() <= 16 { 4 } else { 5 };
        let rows = overlay.recipes.len().div_ceil(columns);
        let (w, h) = (8.0 + 25.0 * columns as f32, 8.0 + 25.0 * rows as f32);
        let book = book_origin(size);
        let x = overlay.corner.0.min(book.0 + OVERLAY_RIGHT - w);
        let y = overlay.corner.1.min(book.1 + OVERLAY_BOTTOM - h);
        ((x, y, w, h), columns)
    }

    fn overlay_cell_at(
        &self,
        overlay: &Overlay,
        point: (f32, f32),
        size: (f32, f32),
    ) -> Option<usize> {
        let ((x, y, _, _), columns) = Self::overlay_plate(overlay, size);
        (0..overlay.recipes.len()).find(|&index| {
            let (cx, cy) = overlay_cell(x, y, columns, index);
            inside(point, cx, cy, 24.0, 24.0)
        })
    }

    /// The overlay over the book, after everything else.
    pub fn draw_overlay(
        &self,
        ui: &mut Ui,
        textures: &ContainerTextures,
        screen: Screen,
        mouse: (f32, f32),
    ) {
        let Some(overlay) = &self.overlay else {
            return;
        };
        let size = ui.size();
        let ((x, y, w, h), columns) = Self::overlay_plate(overlay, size);
        match textures.sprite(Sprite::OverlayPlate) {
            Some(src) => nine_slice(ui, src, (x, y, w, h), 4.0),
            None => ui.rect(x, y, w, h, rgb(0xc6c6c6), 0.0),
        }
        let furnace = !matches!(screen, Screen::Inventory | Screen::Table);
        for (index, &at) in overlay.recipes.iter().enumerate() {
            let (cx, cy) = overlay_cell(x, y, columns, index);
            let craftable = self.craftable[at as usize];
            let hovered = inside(mouse, cx, cy, 24.0, 24.0);
            let sprite = match (furnace, craftable, hovered) {
                (false, true, false) => Sprite::CraftingOverlay,
                (false, false, false) => Sprite::CraftingOverlayDisabled,
                (false, true, true) => Sprite::CraftingOverlayHighlighted,
                (false, false, true) => Sprite::CraftingOverlayDisabledHighlighted,
                (true, true, false) => Sprite::FurnaceOverlay,
                (true, false, false) => Sprite::FurnaceOverlayDisabled,
                (true, true, true) => Sprite::FurnaceOverlayHighlighted,
                (true, false, true) => Sprite::FurnaceOverlayDisabledHighlighted,
            };
            sprite_or_fill(ui, textures, sprite, (cx, cy), (24.0, 24.0), 0x8b8b8b);
            let Some(icons) = overlay.icons.get(index) else {
                continue;
            };
            for (cell, icon) in icons.iter().enumerate() {
                if icon.is_empty() {
                    continue;
                }
                // The crafting picture is a 3 x 3 grid of 6 pixel icons, 7 pixels apart; a
                // furnace recipe shows its one ingredient at full size.
                let (ix, iy, size) = if furnace {
                    (cx + 4.0, cy + 4.0, ICON)
                } else {
                    (
                        cx + 2.0 + 7.0 * (cell % 3) as f32,
                        cy + 2.0 + 7.0 * (cell / 3) as f32,
                        6.0,
                    )
                };
                match icon.slot {
                    Some(slot) => ui.icon(ix, iy, size, size, slot, rgb(WHITE)),
                    None => ui.rect(ix, iy, size, size, rgb(icon.rgb), 0.0),
                }
            }
        }
    }

    /// A key press while the search box has the focus. True when the box took it.
    pub fn key(&mut self, code: KeyCode, text: Option<&str>, mods: Mods) -> bool {
        if !self.typing() {
            return false;
        }
        match code {
            KeyCode::Enter | KeyCode::NumpadEnter => self.focused = false,
            KeyCode::Escape => return false,
            _ => {
                if self.search.key(code, text, mods) {
                    self.page = 0;
                    self.dirty = true;
                }
            }
        }
        true
    }

    /// The book button, over the crafting screen.
    pub fn draw_button(
        &self,
        ui: &mut Ui,
        textures: &ContainerTextures,
        screen: Screen,
        mouse: (f32, f32),
    ) {
        let size = ui.size();
        let panel = self.panel(size);
        let (bx, by) = screen.button();
        let button = if self.button_focused || self.hit(mouse, size, screen) == Some(Hit::Toggle) {
            Sprite::BookButtonHighlighted
        } else {
            Sprite::BookButton
        };
        sprite_or_fill(
            ui,
            textures,
            button,
            (panel.0 + bx, panel.1 + by),
            (BUTTON_WIDTH, BUTTON_HEIGHT),
            0x4a4a4a,
        );
    }

    /// The panel with everything on it, when the book is open.
    pub fn draw(
        &self,
        ui: &mut Ui,
        textures: &ContainerTextures,
        screen: Screen,
        mouse: (f32, f32),
    ) {
        if !self.open {
            return;
        }
        let size = ui.size();
        let hover = self.hit(mouse, size, screen);
        let book = book_origin(size);
        match textures.sheet(Background::RecipeBook) {
            Some([u, v, _, _]) => ui.sprite(
                book.0,
                book.1,
                BOOK_WIDTH,
                BOOK_HEIGHT,
                [
                    u + BOOK_SHEET_ORIGIN,
                    v + BOOK_SHEET_ORIGIN,
                    BOOK_WIDTH,
                    BOOK_HEIGHT,
                ],
                rgb(WHITE),
            ),
            None => ui.rect(book.0, book.1, BOOK_WIDTH, BOOK_HEIGHT, rgb(0x373737), 0.0),
        }
        for tab in 0..screen.tabs().len() {
            let (x, y) = self.tab_rect(book, tab);
            let sprite = if tab == self.tab {
                Sprite::BookTabSelected
            } else {
                Sprite::BookTab
            };
            sprite_or_fill(
                ui,
                textures,
                sprite,
                (x, y),
                (TAB_WIDTH, TAB_HEIGHT),
                0x6b6b6b,
            );
            let [first, second] = self.tab_icons[tab];
            let shift = if tab == self.tab {
                -TAB_SELECTED_SHIFT
            } else {
                0.0
            };
            let base = book.0 + TAB_X + shift;
            if second.is_empty() {
                draw_item(ui, base + 9.0, y + 5.0, first);
            } else {
                draw_item(ui, base + 3.0, y + 5.0, first);
                draw_item(ui, base + 14.0, y + 5.0, second);
            }
        }
        self.draw_search(ui, book);
        let filter = match (
            screen.smelting(),
            self.filtering,
            hover == Some(Hit::Filter),
        ) {
            (false, true, false) => Sprite::BookFilterOn,
            (false, true, true) => Sprite::BookFilterOnHighlighted,
            (false, false, false) => Sprite::BookFilterOff,
            (false, false, true) => Sprite::BookFilterOffHighlighted,
            (true, true, false) => Sprite::FurnaceFilterOn,
            (true, true, true) => Sprite::FurnaceFilterOnHighlighted,
            (true, false, false) => Sprite::FurnaceFilterOff,
            (true, false, true) => Sprite::FurnaceFilterOffHighlighted,
        };
        sprite_or_fill(
            ui,
            textures,
            filter,
            (book.0 + FILTER_X, book.1 + FILTER_Y),
            (FILTER_WIDTH, FILTER_HEIGHT),
            0x4a4a4a,
        );
        for (index, cell) in self.cells.iter().enumerate() {
            if cell.icon.is_empty() {
                continue;
            }
            let x = book.0 + GRID_X + (index % COLUMNS) as f32 * CELL;
            let y = book.1 + GRID_Y + (index / COLUMNS) as f32 * CELL;
            let sprite = match (cell.craftable, cell.many) {
                (true, false) => Sprite::BookSlotCraftable,
                (false, false) => Sprite::BookSlotUncraftable,
                (true, true) => Sprite::BookSlotManyCraftable,
                (false, true) => Sprite::BookSlotManyUncraftable,
            };
            sprite_or_fill(ui, textures, sprite, (x, y), (CELL, CELL), 0x8b8b8b);
            draw_item(ui, x + 4.0, y + 4.0, cell.icon);
        }
        for (shown, x, normal, lit, target) in [
            (
                self.page > 0,
                BACKWARD_X,
                Sprite::BookBackward,
                Sprite::BookBackwardHighlighted,
                Hit::Backward,
            ),
            (
                self.page + 1 < self.pages(),
                FORWARD_X,
                Sprite::BookForward,
                Sprite::BookForwardHighlighted,
                Hit::Forward,
            ),
        ] {
            if shown {
                let sprite = if hover == Some(target) { lit } else { normal };
                sprite_or_fill(
                    ui,
                    textures,
                    sprite,
                    (book.0 + x, book.1 + PAGE_BUTTON_Y),
                    (PAGE_BUTTON_WIDTH, PAGE_BUTTON_HEIGHT),
                    0xa0a0a0,
                );
            }
        }
        if self.pages() > 1 {
            let width = ui.text_width(&self.page_label, TEXT_SIZE, Weight::Regular);
            let top = book.1 + PAGE_LABEL_Y - ui.cap_middle(0.0, TEXT_SIZE, Weight::Regular);
            let left = book.0 + PAGE_LABEL_CENTER - width / 2.0;
            ui.text(
                left + 1.0,
                top + 1.0,
                &self.page_label,
                TEXT_SIZE,
                Weight::Regular,
                rgb(0x3f3f3f),
            );
            ui.text(
                left,
                top,
                &self.page_label,
                TEXT_SIZE,
                Weight::Regular,
                rgb(WHITE),
            );
        }
    }

    fn draw_search(&self, ui: &mut Ui, book: (f32, f32)) {
        let (x, y) = (book.0 + SEARCH_X, book.1 + SEARCH_Y);
        let border = if self.typing() { WHITE } else { SEARCH_BORDER };
        ui.rect(x, y, SEARCH_WIDTH, SEARCH_HEIGHT, rgb(border), 0.0);
        ui.rect(
            x + 1.0,
            y + 1.0,
            SEARCH_WIDTH - 2.0,
            SEARCH_HEIGHT - 2.0,
            rgb(0x000000),
            0.0,
        );
        if self.search.text().is_empty() {
            let top = y + 3.0;
            for (offset, color) in [(1.0, HINT_SHADOW), (0.0, HINT)] {
                ui.text_slanted(
                    x + 4.0 + offset,
                    top + offset,
                    "Search...",
                    TEXT_SIZE,
                    Weight::Regular,
                    rgb(color),
                    true,
                );
            }
            if self.typing() {
                ui.rect(x + 4.0, y + 3.0, 5.0, 1.0, rgb(0xe0e0e0), 0.0);
                ui.rect(
                    x + 4.0,
                    y + SEARCH_HEIGHT - 4.0,
                    5.0,
                    1.0,
                    rgb(0xe0e0e0),
                    0.0,
                );
            }
            return;
        }
        let at = (x + 4.0, y + 3.0, SEARCH_WIDTH - 8.0, 11.0);
        self.search.draw(ui, at, 0xffffff, 0x000000, self.typing());
    }

    /// The faint items of the recipe the server could not place, over the
    /// empty grid.
    /// The item the mouse reads a tooltip from: a cell's shown result (`true` when the cell
    /// offers more than one recipe) or a ghost slot's item. A cell has none while the
    /// variant popup is open.
    pub fn hovered_item(
        &self,
        mouse: (f32, f32),
        size: (f32, f32),
        screen: Screen,
    ) -> Option<((i32, i32), bool)> {
        if let Some(Hit::Recipe(index)) = self.hit(mouse, size, screen) {
            if self.overlay.is_some() {
                return None;
            }
            let collection = *self.view.get(self.page * PAGE_SIZE + index)?;
            let entry = self.entries.get(self.current(collection)? as usize)?;
            return Some((entry.result, self.selected(collection).nth(1).is_some()));
        }
        let ghost = self.ghost.as_ref()?;
        let panel = self.panel(size);
        ghost.items.iter().enumerate().find_map(|(index, item)| {
            let item = (*item)?;
            let (x, y) = if ghost.furnace {
                let (x, y) = *FURNACE_GHOST_SLOTS.get(index)?;
                (panel.0 + x, panel.1 + y)
            } else {
                let (x, y) = ghost_slot(ghost, index, screen, panel)?;
                (x + 1.0, y + 1.0)
            };
            (item != FUEL_GHOST && inside(mouse, x, y, ICON, ICON)).then_some(((item, 1), false))
        })
    }

    pub fn draw_ghost(&self, ui: &mut Ui, screen: Screen) {
        let Some(ghost) = &self.ghost else {
            return;
        };
        let panel = self.panel(ui.size());
        if ghost.furnace {
            self.draw_furnace_ghost(ui, panel);
            return;
        }
        for (index, icon) in self.ghost_icons.iter().enumerate().take(ghost.items.len()) {
            if icon.is_empty() {
                continue;
            }
            let Some((x, y)) = ghost_slot(ghost, index, screen, panel) else {
                continue;
            };
            match icon.slot {
                Some(slot) => ui.icon(x + 1.0, y + 1.0, ICON, ICON, slot, rgba(WHITE, 0.5)),
                None => ui.rect(x + 1.0, y + 1.0, ICON, ICON, rgba(icon.rgb, 0.5), 0.0),
            }
        }
    }
}

impl RecipeBookUi {
    /// The furnace's ghost: the ingredient, fuel and result slots tinted red, each with its
    /// item at half strength (colours measured on the real fb14 frame: a grey slot (139) goes
    /// to 179,140,140, the result slot's shaded part (113) to 161,113,113).
    fn draw_furnace_ghost(&self, ui: &mut Ui, panel: (f32, f32)) {
        let light = rgba(0xff8b8b, 0.345);
        let dark = rgba(0xff7171, 0.338);
        ui.rect(panel.0 + 112.0, panel.1 + 31.0, 24.0, 4.0, dark, 0.0);
        ui.rect(panel.0 + 112.0, panel.1 + 51.0, 24.0, 4.0, dark, 0.0);
        ui.rect(panel.0 + 112.0, panel.1 + 35.0, 4.0, 16.0, dark, 0.0);
        ui.rect(panel.0 + 132.0, panel.1 + 35.0, 4.0, 16.0, dark, 0.0);
        for ((x, y), icon) in FURNACE_GHOST_SLOTS.into_iter().zip(&self.ghost_icons) {
            let (x, y) = (panel.0 + x, panel.1 + y);
            ui.rect(x, y, ICON, ICON, light, 0.0);
            if icon.is_empty() {
                continue;
            }
            match icon.slot {
                Some(slot) => ui.icon(x, y, ICON, ICON, slot, rgba(WHITE, 0.6)),
                None => ui.rect(x, y, ICON, ICON, rgba(icon.rgb, 0.6), 0.0),
            }
        }
    }
}

fn icon_named(
    name: &str,
    lookups: &RegistryLookups,
    items: &ItemRegistry,
    resolve: IconResolver,
) -> SlotIcon {
    match items.index(name) {
        Some(id) => item_icon(i32::from(id), 1, lookups, items, resolve),
        None => SlotIcon::EMPTY,
    }
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::recipe_book::{BookSetting, RecipeBookEntry};
    use mako_protocol::v774::slot::Slot;

    use super::*;

    const SIZE: (f32, f32) = (640.0, 360.0);
    const BOOK: (f32, f32) = (160.0, 97.0);
    const CLOSED_PANEL: (f32, f32) = (232.0, 97.0);

    fn stack(item_id: i32, count: i32) -> Slot {
        Slot {
            count,
            item_id,
            ..Slot::empty()
        }
    }

    /// A 1x1 shaped recipe that is not new.
    fn entry(display_id: i32, category: i32, result: i32, needs: &[&[i32]]) -> RecipeBookEntry {
        RecipeBookEntry {
            display_id,
            display: RecipeDisplay::Shaped {
                width: 1,
                height: 1,
                ingredients: Vec::new(),
                result: SlotDisplay::ItemStack(stack(result, 1)),
                station: SlotDisplay::Empty,
            },
            group: None,
            category,
            requirements: Some(
                needs
                    .iter()
                    .map(|set| HolderSet::Ids(set.to_vec()))
                    .collect(),
            ),
            flags: 0,
        }
    }

    fn grouped(group: i32, entry: RecipeBookEntry) -> RecipeBookEntry {
        RecipeBookEntry {
            group: Some(group),
            ..entry
        }
    }

    fn sized(width: i32, height: i32, entry: RecipeBookEntry) -> RecipeBookEntry {
        let RecipeDisplay::Shaped {
            result, station, ..
        } = entry.display.clone()
        else {
            return entry;
        };
        RecipeBookEntry {
            display: RecipeDisplay::Shaped {
                width,
                height,
                ingredients: Vec::new(),
                result,
                station,
            },
            ..entry
        }
    }

    fn new_recipe(entry: RecipeBookEntry) -> RecipeBookEntry {
        RecipeBookEntry {
            flags: FLAG_HIGHLIGHT,
            ..entry
        }
    }

    fn book_with(entries: Vec<RecipeBookEntry>) -> RecipeBookUi {
        let mut book = RecipeBookUi::new();
        book.add(
            &RecipeBookAdd {
                entries,
                replace: true,
            },
            &RegistryLookups::empty(),
        );
        book.settings(&RecipeBookSettings {
            books: [
                BookSetting {
                    open: true,
                    filtering: false,
                },
                BookSetting::default(),
                BookSetting::default(),
                BookSetting::default(),
            ],
        });
        book
    }

    fn with_ctx<R>(
        inventory: &InventoryState,
        items: &ItemRegistry,
        language: &HashMap<String, String>,
        run: impl FnOnce(&Ctx) -> R,
    ) -> R {
        let lookups = RegistryLookups::empty();
        run(&Ctx {
            inventory,
            lookups: &lookups,
            items,
            language,
        })
    }

    fn prepare_on(book: &mut RecipeBookUi, screen: Screen, inventory: &InventoryState) {
        let items = ItemRegistry::empty();
        with_ctx(inventory, &items, &HashMap::new(), |ctx| {
            book.prepare(screen, ctx, &mut |_: &str| None);
        });
    }

    fn prepare(book: &mut RecipeBookUi, inventory: &InventoryState) {
        prepare_on(book, Screen::Table, inventory);
    }

    fn press_at(
        book: &mut RecipeBookUi,
        point: (f32, f32),
        screen: Screen,
        container_id: i32,
        make_all: bool,
        inventory: &InventoryState,
    ) -> (Press, Vec<BookPacket>) {
        let items = ItemRegistry::empty();
        let pressed = with_ctx(inventory, &items, &HashMap::new(), |ctx| {
            book.press(point, SIZE, screen, container_id, make_all, ctx)
        });
        (pressed, book.drain().collect())
    }

    fn with_items(stacks: &[(usize, Slot)]) -> InventoryState {
        let mut inventory = InventoryState::default();
        for (slot, item) in stacks {
            inventory.player_slots[*slot] = item.clone();
        }
        inventory
    }

    /// The display id of the first recipe of every collection shown, in order.
    fn visible(book: &RecipeBookUi) -> Vec<i32> {
        book.view
            .iter()
            .map(|&c| book.entries[book.collections[c as usize].recipes[0] as usize].display_id)
            .collect()
    }

    #[test]
    fn only_crafting_recipes_with_a_shown_result_are_kept_and_adds_merge() {
        let furnace = RecipeBookEntry {
            display: RecipeDisplay::Stonecutter {
                ingredient: SlotDisplay::Empty,
                result: SlotDisplay::Item(1),
                station: SlotDisplay::Empty,
            },
            ..entry(7, CATEGORY_CRAFTING_MISC, 1, &[])
        };
        let mut book = book_with(vec![
            entry(1, CATEGORY_CRAFTING_MISC, 10, &[]),
            furnace,
            entry(2, 6, 11, &[]),
            RecipeBookEntry {
                display: RecipeDisplay::Shapeless {
                    ingredients: Vec::new(),
                    result: SlotDisplay::Empty,
                    station: SlotDisplay::Empty,
                },
                ..entry(3, CATEGORY_CRAFTING_MISC, 1, &[])
            },
        ]);
        assert_eq!(book.entries.len(), 1);
        book.add(
            &RecipeBookAdd {
                entries: vec![
                    entry(1, CATEGORY_CRAFTING_MISC, 12, &[]),
                    entry(4, CATEGORY_CRAFTING_BUILDING, 13, &[]),
                ],
                replace: false,
            },
            &RegistryLookups::empty(),
        );
        assert_eq!(book.entries.len(), 2);
        assert_eq!(book.entries[0].result, (12, 1), "the same id is replaced");
        book.remove(&[1]);
        assert_eq!(book.entries.len(), 1);
        assert_eq!(book.entries[0].display_id, 4);
    }

    #[test]
    fn recipes_of_one_group_share_a_cell_and_cells_follow_the_display_ids() {
        let mut book = book_with(vec![
            grouped(7, entry(30, CATEGORY_CRAFTING_BUILDING, 10, &[])),
            entry(5, CATEGORY_CRAFTING_BUILDING, 11, &[]),
            grouped(7, entry(10, CATEGORY_CRAFTING_BUILDING, 12, &[])),
            grouped(7, entry(20, CATEGORY_CRAFTING_REDSTONE, 13, &[])),
        ]);
        prepare(&mut book, &InventoryState::default());
        assert_eq!(visible(&book), vec![5, 10, 20], "a group is per category");
        assert_eq!(book.collections[1].recipes.len(), 2);
        assert_eq!(
            book.entries[book.collections[1].recipes[1] as usize].display_id,
            30
        );
    }

    #[test]
    fn the_search_tab_lists_equipment_then_building_then_misc_then_redstone() {
        let mut book = book_with(vec![
            entry(1, CATEGORY_CRAFTING_REDSTONE, 10, &[]),
            entry(2, CATEGORY_CRAFTING_MISC, 11, &[]),
            entry(3, CATEGORY_CRAFTING_BUILDING, 12, &[]),
            entry(4, CATEGORY_CRAFTING_EQUIPMENT, 13, &[]),
            entry(5, CATEGORY_CRAFTING_EQUIPMENT, 14, &[]),
        ]);
        prepare(&mut book, &InventoryState::default());
        assert_eq!(visible(&book), vec![4, 5, 3, 2, 1]);
    }

    #[test]
    fn the_player_screen_lists_only_recipes_that_fit_two_by_two() {
        let shapeless = RecipeBookEntry {
            display: RecipeDisplay::Shapeless {
                ingredients: vec![SlotDisplay::Empty; 5],
                result: SlotDisplay::ItemStack(stack(15, 1)),
                station: SlotDisplay::Empty,
            },
            ..entry(4, CATEGORY_CRAFTING_MISC, 15, &[])
        };
        let mut book = book_with(vec![
            entry(1, CATEGORY_CRAFTING_MISC, 10, &[]),
            sized(2, 2, entry(2, CATEGORY_CRAFTING_MISC, 11, &[])),
            sized(1, 3, entry(3, CATEGORY_CRAFTING_MISC, 12, &[])),
            shapeless,
        ]);
        let inventory = InventoryState::default();
        prepare_on(&mut book, Screen::Inventory, &inventory);
        assert_eq!(visible(&book), vec![1, 2]);
        prepare_on(&mut book, Screen::Table, &inventory);
        assert_eq!(visible(&book), vec![1, 2, 3, 4]);
    }

    #[test]
    fn craftable_recipes_count_the_grid_and_storage() {
        let mut book = book_with(vec![
            entry(1, CATEGORY_CRAFTING_MISC, 10, &[&[5], &[5]]),
            entry(2, CATEGORY_CRAFTING_MISC, 11, &[&[6]]),
        ]);
        let inventory = with_items(&[(36, stack(6, 1)), (1, stack(5, 1)), (10, stack(5, 1))]);
        prepare(&mut book, &inventory);
        assert_eq!(visible(&book), vec![1, 2]);
        let poor = with_items(&[(36, stack(6, 1)), (10, stack(5, 1))]);
        prepare(&mut book, &poor);
        assert_eq!(visible(&book), vec![1, 2], "the server's order is kept");
        assert!(!book.cells[0].craftable && book.cells[1].craftable);
        let armor_only = with_items(&[(6, stack(5, 5))]);
        prepare(&mut book, &armor_only);
        assert!(
            book.craftable.iter().all(|&c| !c),
            "armor slots do not count"
        );
    }

    #[test]
    fn a_broad_ingredient_does_not_steal_what_a_narrow_one_needs() {
        let mut book = book_with(vec![entry(1, CATEGORY_CRAFTING_MISC, 10, &[&[5, 6], &[6]])]);
        prepare(
            &mut book,
            &with_items(&[(36, stack(5, 1)), (37, stack(6, 1))]),
        );
        assert!(book.craftable[0]);
        prepare(&mut book, &with_items(&[(36, stack(6, 1))]));
        assert!(!book.craftable[0]);
    }

    #[test]
    fn the_table_counts_its_own_grid() {
        let mut book = book_with(vec![entry(1, CATEGORY_CRAFTING_MISC, 10, &[&[5]])]);
        let mut inventory = InventoryState::default();
        let mut slots = vec![Slot::empty(); 46];
        slots[4] = stack(5, 1);
        inventory.open_container = Some(mako_world_v774::inventory::OpenContainer {
            id: 3,
            kind: mako_world_v774::inventory::MENU_CRAFTING,
            title: mako_protocol::v774::nbt::Nbt::String("Crafting".into()),
            state_id: 0,
            slots,
            properties: Default::default(),
        });
        prepare(&mut book, &inventory);
        assert!(book.craftable[0]);
    }

    #[test]
    fn tabs_and_the_craftable_filter_narrow_the_list() {
        let mut book = book_with(vec![
            entry(1, CATEGORY_CRAFTING_BUILDING, 10, &[&[5]]),
            entry(2, CATEGORY_CRAFTING_REDSTONE, 11, &[&[5]]),
            entry(3, CATEGORY_CRAFTING_BUILDING, 12, &[&[9]]),
        ]);
        let inventory = with_items(&[(36, stack(5, 1))]);
        prepare(&mut book, &inventory);
        assert_eq!(visible(&book), vec![1, 3, 2]);
        book.tab = 2;
        book.dirty = true;
        prepare(&mut book, &inventory);
        assert_eq!(visible(&book), vec![1, 3]);
        book.filtering = true;
        book.dirty = true;
        prepare(&mut book, &inventory);
        assert_eq!(visible(&book), vec![1]);
        book.tab = 3;
        book.dirty = true;
        prepare(&mut book, &inventory);
        assert!(visible(&book).is_empty());
    }

    #[test]
    fn pages_hold_twenty_collections() {
        let entries = (0..45)
            .map(|id| entry(id, CATEGORY_CRAFTING_MISC, 10 + id, &[]))
            .collect();
        let mut book = book_with(entries);
        let inventory = InventoryState::default();
        prepare(&mut book, &inventory);
        assert_eq!(book.pages(), 3);
        assert_eq!(book.page_label, "1/3");
        let next = book_point(FORWARD_X + 2.0, PAGE_BUTTON_Y + 2.0);
        for _ in 0..5 {
            press_at(&mut book, next, Screen::Inventory, 0, false, &inventory);
            prepare(&mut book, &inventory);
        }
        assert_eq!(book.page, 2);
        assert_eq!(book.page_label, "3/3");
        assert_eq!(book.cells.iter().filter(|c| !c.icon.is_empty()).count(), 5);
    }

    fn book_point(x: f32, y: f32) -> (f32, f32) {
        (BOOK.0 + x, BOOK.1 + y)
    }

    #[test]
    fn clicking_a_recipe_sends_the_place_packet_with_the_container_and_shift() {
        let mut book = book_with(vec![
            entry(40, CATEGORY_CRAFTING_MISC, 10, &[]),
            entry(41, CATEGORY_CRAFTING_MISC, 11, &[]),
        ]);
        let inventory = InventoryState::default();
        prepare(&mut book, &inventory);
        let second = book_point(GRID_X + CELL + 3.0, GRID_Y + 3.0);
        let (pressed, packets) = press_at(&mut book, second, Screen::Table, 5, true, &inventory);
        assert_eq!(pressed, Press::Handled);
        assert_eq!(
            packets,
            vec![BookPacket::Place(PlaceRecipe {
                container_id: 5,
                recipe: 41,
                make_all: true
            })]
        );
        let empty = book_point(GRID_X + 4.0 * CELL + 3.0, GRID_Y + 3.0 * CELL + 3.0);
        let (pressed, packets) = press_at(&mut book, empty, Screen::Table, 5, false, &inventory);
        assert_eq!((pressed, packets.len()), (Press::Handled, 0));
    }

    #[test]
    fn a_cell_with_several_recipes_cycles_through_them_and_places_the_shown_one() {
        let mut book = book_with(vec![
            grouped(1, entry(40, CATEGORY_CRAFTING_MISC, 10, &[&[5]])),
            grouped(1, entry(41, CATEGORY_CRAFTING_MISC, 11, &[&[6]])),
            grouped(1, entry(42, CATEGORY_CRAFTING_MISC, 12, &[&[6]])),
        ]);
        let inventory = InventoryState::default();
        prepare(&mut book, &inventory);
        assert!(book.cells[0].many && !book.cells[0].craftable);
        let first = book_point(GRID_X + 3.0, GRID_Y + 3.0);
        let place = |book: &mut RecipeBookUi| match press_at(
            book,
            first,
            Screen::Table,
            1,
            false,
            &inventory,
        )
        .1[..]
        {
            [BookPacket::Place(place)] => place.recipe,
            _ => panic!("no place packet"),
        };
        assert_eq!(place(&mut book), 40);
        book.advance(31.0);
        assert_eq!(place(&mut book), 41);
        book.advance(30.0);
        assert_eq!(place(&mut book), 42);
        book.advance(30.0);
        assert_eq!(place(&mut book), 40, "it wraps around");
        book.filtering = true;
        book.dirty = true;
        prepare(&mut book, &inventory);
        assert_eq!(visible(&book), Vec::<i32>::new(), "nothing is craftable");
    }

    #[test]
    fn the_book_tells_the_server_which_new_recipes_it_showed() {
        let mut book = book_with(vec![
            new_recipe(entry(1, CATEGORY_CRAFTING_MISC, 10, &[])),
            entry(2, CATEGORY_CRAFTING_MISC, 11, &[]),
            grouped(3, new_recipe(entry(3, CATEGORY_CRAFTING_MISC, 12, &[]))),
            grouped(3, new_recipe(entry(4, CATEGORY_CRAFTING_MISC, 13, &[&[9]]))),
        ]);
        let inventory = InventoryState::default();
        prepare(&mut book, &inventory);
        let seen: Vec<i32> = book
            .drain()
            .map(|packet| match packet {
                BookPacket::Seen(seen) => seen.display_id,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(seen, vec![1, 3, 4], "in cell order, each recipe once");
        prepare(&mut book, &inventory);
        assert_eq!(book.drain().count(), 0, "seen recipes are not sent again");
    }

    #[test]
    fn opening_sends_the_seen_recipes_before_the_setting_and_the_filter_the_setting_first() {
        let mut book = RecipeBookUi::new();
        book.add(
            &RecipeBookAdd {
                entries: vec![
                    new_recipe(entry(1, CATEGORY_CRAFTING_MISC, 10, &[&[5]])),
                    new_recipe(entry(2, CATEGORY_CRAFTING_MISC, 11, &[&[6]])),
                ],
                replace: true,
            },
            &RegistryLookups::empty(),
        );
        let (bx, by) = Screen::Inventory.button();
        let inventory = with_items(&[(36, stack(5, 1))]);
        let toggle = (CLOSED_PANEL.0 + bx + 2.0, CLOSED_PANEL.1 + by + 2.0);
        assert_eq!(book.layout(SIZE.0), 640.0);
        let (pressed, packets) =
            press_at(&mut book, toggle, Screen::Inventory, 0, false, &inventory);
        assert_eq!(pressed, Press::Handled);
        assert_eq!(
            packets,
            vec![
                BookPacket::Seen(SeenRecipe { display_id: 1 }),
                BookPacket::Seen(SeenRecipe { display_id: 2 }),
                BookPacket::Settings(ChangeRecipeBookSettings {
                    book: BOOK_CRAFTING,
                    open: true,
                    filtering: false
                }),
            ]
        );
        assert_eq!(book.layout(SIZE.0), 2.0 * 309.0 + 176.0);
        let filter = book_point(FILTER_X + 2.0, FILTER_Y + 2.0);
        let (_, packets) = press_at(&mut book, filter, Screen::Inventory, 0, false, &inventory);
        assert_eq!(
            packets,
            vec![BookPacket::Settings(ChangeRecipeBookSettings {
                book: BOOK_CRAFTING,
                open: true,
                filtering: true
            })]
        );
        let toggle = (309.0 + bx + 2.0, 97.0 + by + 2.0);
        let (_, packets) = press_at(&mut book, toggle, Screen::Inventory, 0, false, &inventory);
        assert!(matches!(packets[..], [BookPacket::Settings(s)] if !s.open));
        assert_eq!(book.layout(SIZE.0), 640.0);
    }

    #[test]
    fn clicks_outside_the_book_are_left_to_the_screen() {
        let mut book = book_with(vec![entry(1, CATEGORY_CRAFTING_MISC, 10, &[])]);
        let inventory = InventoryState::default();
        let outside = (309.0 + 20.0, 97.0 + 100.0);
        assert_eq!(
            press_at(&mut book, outside, Screen::Inventory, 0, false, &inventory).0,
            Press::Ignored
        );
        let mut closed = RecipeBookUi::new();
        assert_eq!(
            press_at(
                &mut closed,
                book_point(GRID_X + 3.0, GRID_Y + 3.0),
                Screen::Inventory,
                0,
                false,
                &inventory
            )
            .0,
            Press::Ignored,
            "a closed book has no panel to click"
        );
    }

    #[test]
    fn a_ghost_slot_and_a_recipe_cell_offer_their_item_to_the_tooltip() {
        let mut book = book_with(Vec::new());
        book.ghost = Some(Ghost {
            furnace: true,
            width: 1,
            shapeless: true,
            items: vec![Some(7), Some(FUEL_GHOST), Some(9)],
        });
        let panel = book.panel(SIZE);
        let over =
            |x: f32, y: f32| book.hovered_item((panel.0 + x, panel.1 + y), SIZE, Screen::Furnace);
        assert_eq!(over(64.0, 25.0), Some(((7, 1), false)));
        assert_eq!(over(64.0, 61.0), None);
        assert_eq!(over(124.0, 43.0), Some(((9, 1), false)));
        assert_eq!(over(5.0, 5.0), None);
    }

    #[test]
    fn a_ghost_recipe_keeps_the_first_item_of_each_ingredient_and_any_click_clears_it() {
        let mut book = book_with(Vec::new());
        book.set_ghost(
            &PlaceGhostRecipe {
                container_id: 0,
                display: RecipeDisplay::Shaped {
                    width: 2,
                    height: 1,
                    ingredients: vec![
                        SlotDisplay::Composite(vec![SlotDisplay::Empty, SlotDisplay::Item(8)]),
                        SlotDisplay::Item(9),
                    ],
                    result: SlotDisplay::Item(1),
                    station: SlotDisplay::Empty,
                },
            },
            &RegistryLookups::empty(),
        );
        let ghost = book.ghost.as_ref().unwrap();
        assert_eq!(
            (ghost.width, ghost.items.clone()),
            (2, vec![Some(8), Some(9)])
        );
        press_at(
            &mut book,
            (0.0, 0.0),
            Screen::Inventory,
            0,
            false,
            &InventoryState::default(),
        );
        assert!(book.ghost.is_none());
    }

    #[test]
    fn typing_in_the_search_box_filters_by_the_item_name() {
        let items = ItemRegistry::from_items_report(
            br#"{"minecraft:air": {}, "minecraft:stick": {}, "minecraft:torch": {}}"#,
        )
        .unwrap();
        let stick = i32::from(items.index("minecraft:stick").unwrap());
        let torch = i32::from(items.index("minecraft:torch").unwrap());
        let mut book = book_with(vec![
            entry(1, CATEGORY_CRAFTING_MISC, stick, &[]),
            entry(2, CATEGORY_CRAFTING_MISC, torch, &[]),
        ]);
        let language = HashMap::from([
            ("item.minecraft.stick".to_string(), "Stick".to_string()),
            ("item.minecraft.torch".to_string(), "Torch".to_string()),
        ]);
        let inventory = InventoryState::default();
        let run = |book: &mut RecipeBookUi| {
            with_ctx(&inventory, &items, &language, |ctx| {
                book.prepare(Screen::Table, ctx, &mut |_: &str| None);
            });
        };
        assert!(
            !book.key(KeyCode::KeyS, Some("s"), Mods::default()),
            "an unfocused box ignores keys"
        );
        book.screen_opened(Screen::Inventory);
        assert!(book.typing());
        for (code, text) in [(KeyCode::KeyT, "T"), (KeyCode::KeyO, "o")] {
            assert!(book.key(code, Some(text), Mods::default()));
        }
        run(&mut book);
        assert_eq!(visible(&book), vec![2]);
        assert!(book.key(KeyCode::Backspace, None, Mods::default()));
        assert!(book.key(KeyCode::Backspace, None, Mods::default()));
        run(&mut book);
        assert_eq!(visible(&book), vec![1, 2]);
        assert!(
            !book.key(KeyCode::Escape, None, Mods::default()),
            "escape closes the screen"
        );
        press_at(
            &mut book,
            book_point(FILTER_X - 5.0, FILTER_Y - 6.0),
            Screen::Inventory,
            0,
            false,
            &inventory,
        );
        assert!(!book.typing(), "a click elsewhere drops the focus");
        let search = book_point(SEARCH_X + 3.0, SEARCH_Y + 3.0);
        assert_eq!(
            press_at(&mut book, search, Screen::Inventory, 0, false, &inventory).0,
            Press::Handled
        );
        assert!(book.typing());
    }

    /// The real smelting recipes (the oracle's packet): each book lists its own categories.
    #[test]
    fn each_smelting_screen_lists_its_own_recipes() {
        let hex = include_str!("../../mako-difftest/fixtures/recipe-book-furnaces-1211.hex").trim();
        let bytes: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
            .collect();
        let add =
            <RecipeBookAdd as mako_protocol::Packet>::decode_body(&mut bytes.as_slice()).unwrap();
        assert!(
            add.entries
                .iter()
                .all(|e| e.category >= CATEGORY_FURNACE_FOOD)
        );
        let mut book = RecipeBookUi::new();
        book.add(&add, &RegistryLookups::empty());
        let books = [(true, false); 4];
        let _ = books;
        let inventory = InventoryState::default();
        let items = ItemRegistry::empty();
        let language = HashMap::new();
        let lookups = RegistryLookups::empty();
        let ctx = Ctx {
            inventory: &inventory,
            lookups: &lookups,
            items: &items,
            language: &language,
        };
        let mut listed = |screen: Screen, tab: usize| {
            book.screen_opened(screen);
            book.open = true;
            book.tab = tab;
            book.dirty = true;
            book.prepare(screen, &ctx, &mut |_: &str| None);
            book.view.len()
        };
        let smoker = listed(Screen::Smoker, 0);
        let furnace = listed(Screen::Furnace, 0);
        let blast = listed(Screen::BlastFurnace, 0);
        let furnace_food = listed(Screen::Furnace, 1);
        assert_eq!(smoker, 9, "the real smoker book lists nine recipes");
        assert!(furnace > blast && blast > 0 && furnace_food >= smoker);
    }
}
