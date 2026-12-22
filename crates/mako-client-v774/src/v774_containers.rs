//! The 1.21.11 block container screens: chests and barrels (9xN), ender
//! chests, shulker boxes, hoppers, dispensers and droppers, the crafter, the
//! furnace family, anvil, enchanting table, brewing stand, beacon,
//! grindstone, stonecutter, loom, cartography and smithing tables.
//!
//! Layouts follow the vanilla screens slot for slot; the backgrounds and
//! sprites are read from the player's own 1.21.11 jar into a band of the GUI
//! atlas the HUD does not use. Clicks on plain storage are applied at once
//! (shared math in `InventoryState`); everything else waits for the server.

use std::collections::HashMap;
use std::time::Instant;

use mako_assets::{Image, VersionJar, decode_png};
use mako_protocol::v774::PlaySender;
use mako_protocol::v774::containers::clientbound::DeclareRecipes;
use mako_protocol::v774::containers::serverbound::SetBeaconEffect;
use mako_protocol::v774::entities::serverbound::{CloseContainer, ContainerClick};
use mako_protocol::v774::play::serverbound::{
    ContainerButtonClick, ContainerSlotStateChanged, NameItem, SelectTrade,
};
use mako_protocol::v774::slot::clientbound::MerchantOffers;
use mako_protocol::v774::slot::{DataComponent, HolderSet, Slot};
use mako_render::{Renderer, Ui, Weight, rgb, rgba};
use mako_world_v774::inventory::max_stack_size;
use mako_world_v774::lectern_ui;
use mako_world_v774::menu_click::{Layout, MODE_CLONE, MODE_THROW};
use mako_world_v774::menu_pointer::{ClickOp, MenuPointer, NO_SLOT, build_click, hashed_slot};
use mako_world_v774::merchant_ui::{BUTTON_HEIGHT, BUTTON_Y, TradeList, VISIBLE};
use mako_world_v774::{InventoryState, ItemRegistry, MenuKind, RegistryLookups, ReportNames};
use winit::keyboard::KeyCode;

use crate::v774_creative::SlotKey;
use crate::v774_edit::{Field, Mods};
use crate::v774_game::hashed;
use crate::v774_hud::{IconResolver, SlotIcon, effect_icon, effect_src, item_icon, slot_icon};
use crate::v774_menu_keys::BoundInput;

const SHEET_TOP: u32 = 256;
const SPRITE_BOTTOM: u32 = 1792;
const ATLAS_WIDTH: u32 = 1024;

const CELL: f32 = 16.0;
pub const TEXT_SIZE: f32 = 10.0;
const TEXT: u32 = 0x404040;
const WHITE: u32 = 0xffffff;
const COUNT_RIGHT: f32 = 17.0;
const COUNT_CENTER_Y: f32 = 12.5;
const COUNT_SHADOW: u32 = 0x3f3f3f;
const MODE_PICKUP: i32 = 0;
const MODE_QUICK_MOVE: i32 = 1;
const OUTSIDE: i16 = -999;
const OFFHAND_BUTTON: i8 = 40;
const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(250);
const MAX_NAME_CHARS: usize = 50;
const NAME_WIDTH: f32 = 103.0;
const ANVIL_FIELD: u32 = 0xa09172;
const MAX_ANVIL_COST: i32 = 40;
const INVENTORY_LABEL_FROM_BOTTOM: f32 = 94.0;
const STONECUTTER_COLUMNS: usize = 4;
const STONECUTTER_ROWS: usize = 3;
const STONECUTTER_VISIBLE: usize = STONECUTTER_COLUMNS * STONECUTTER_ROWS;
const STONECUTTER_TRACK: f32 = 41.0;
const LOOM_COLUMNS: usize = 4;
const LOOM_ROWS: usize = 4;
pub const LOOM_VISIBLE: usize = LOOM_COLUMNS * LOOM_ROWS;
/// The flags the loom shows at once: the visible patterns and the banner preview.
pub const LOOM_FLAG_CELLS: usize = LOOM_VISIBLE + 1;
const LOOM_TRACK: f32 = 41.0;
const BANNER_PATTERNS: &str = "minecraft:banner_pattern";
/// A banner takes at most this many pattern layers.
const MAX_BANNER_LAYERS: usize = 6;
const BUBBLES: [u32; 7] = [29, 24, 20, 16, 11, 6, 0];
const BEACON_PAYMENT: [(&str, f32); 5] = [
    ("minecraft:netherite_ingot", 20.0),
    ("minecraft:emerald", 41.0),
    ("minecraft:diamond", 63.0),
    ("minecraft:gold_ingot", 86.0),
    ("minecraft:iron_ingot", 108.0),
];
const BEACON_EFFECTS: [&str; 6] = [
    "minecraft:speed",
    "minecraft:haste",
    "minecraft:resistance",
    "minecraft:jump_boost",
    "minecraft:strength",
    "minecraft:regeneration",
];
/// Primary beacon buttons per pyramid tier, as indexes into `BEACON_EFFECTS`.
const BEACON_TIERS: [&[usize]; 3] = [&[0, 1], &[2, 3], &[4]];
const REGENERATION: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Background {
    Generic54,
    ShulkerBox,
    Dispenser,
    Crafter,
    Hopper,
    Furnace,
    BlastFurnace,
    Smoker,
    Anvil,
    Beacon,
    BrewingStand,
    EnchantingTable,
    Grindstone,
    Loom,
    Smithing,
    CartographyTable,
    Stonecutter,
    Inventory,
    CraftingTable,
    RecipeBook,
    Villager,
    BookPage,
    CreativeItems,
    CreativeSearch,
    CreativeInventory,
    SignOak,
    SignSpruce,
    SignBirch,
    SignAcacia,
    SignJungle,
    SignDarkOak,
    SignMangrove,
    SignCherry,
    SignBamboo,
    SignCrimson,
    SignWarped,
    SignPaleOak,
    HangingSignOak,
    HangingSignSpruce,
    HangingSignBirch,
    HangingSignAcacia,
    HangingSignJungle,
    HangingSignDarkOak,
    HangingSignMangrove,
    HangingSignCherry,
    HangingSignBamboo,
    HangingSignCrimson,
    HangingSignWarped,
    HangingSignPaleOak,
    AdvancementsWindow,
    AdvancementsTileStone,
    AdvancementsTileAdventure,
    AdvancementsTileNether,
    AdvancementsTileEnd,
    AdvancementsTileHusbandry,
    EnchantBook,
    SgaFont,
    /// The picture of a map in the cartography table, rewritten when the map changes.
    MapPreview,
    /// The loom's pattern thumbnails and the banner preview: 17 flags of 20 x 40 side by side.
    LoomFlags,
    /// The armor stand the smithing table shows, drawn by `v774_gui_stand`.
    SmithingStand,
    /// The portal behind the loading screen; its first frame.
    NetherPortal,
    /// What darkens the panorama behind the loading screen.
    MenuBackground,
}

/// Background textures with the part of each that is used (they are 256x256 or 512x256 in the jar).
const BACKGROUNDS: [(&str, u32, u32); 62] = [
    ("container/generic_54", 176, 222),
    ("container/shulker_box", 176, 166),
    ("container/dispenser", 176, 166),
    ("container/crafter", 176, 166),
    ("container/hopper", 176, 133),
    ("container/furnace", 176, 166),
    ("container/blast_furnace", 176, 166),
    ("container/smoker", 176, 166),
    ("container/anvil", 176, 166),
    ("container/beacon", 230, 219),
    ("container/brewing_stand", 176, 166),
    ("container/enchanting_table", 176, 166),
    ("container/grindstone", 176, 166),
    ("container/loom", 176, 166),
    ("container/smithing", 176, 166),
    ("container/cartography_table", 176, 166),
    ("container/stonecutter", 176, 166),
    ("container/inventory", 176, 166),
    ("container/crafting_table", 176, 166),
    ("recipe_book", 256, 256),
    ("container/villager", 276, 166),
    ("book", 192, 192),
    ("container/creative_inventory/tab_items", 195, 136),
    ("container/creative_inventory/tab_item_search", 195, 136),
    ("container/creative_inventory/tab_inventory", 195, 136),
    ("entity/signs/oak", 64, 32),
    ("entity/signs/spruce", 64, 32),
    ("entity/signs/birch", 64, 32),
    ("entity/signs/acacia", 64, 32),
    ("entity/signs/jungle", 64, 32),
    ("entity/signs/dark_oak", 64, 32),
    ("entity/signs/mangrove", 64, 32),
    ("entity/signs/cherry", 64, 32),
    ("entity/signs/bamboo", 64, 32),
    ("entity/signs/crimson", 64, 32),
    ("entity/signs/warped", 64, 32),
    ("entity/signs/pale_oak", 64, 32),
    ("hanging_signs/oak", 16, 16),
    ("hanging_signs/spruce", 16, 16),
    ("hanging_signs/birch", 16, 16),
    ("hanging_signs/acacia", 16, 16),
    ("hanging_signs/jungle", 16, 16),
    ("hanging_signs/dark_oak", 16, 16),
    ("hanging_signs/mangrove", 16, 16),
    ("hanging_signs/cherry", 16, 16),
    ("hanging_signs/bamboo", 16, 16),
    ("hanging_signs/crimson", 16, 16),
    ("hanging_signs/warped", 16, 16),
    ("hanging_signs/pale_oak", 16, 16),
    ("advancements/window", 252, 140),
    ("advancements/backgrounds/stone", 16, 16),
    ("advancements/backgrounds/adventure", 16, 16),
    ("advancements/backgrounds/nether", 16, 16),
    ("advancements/backgrounds/end", 16, 16),
    ("advancements/backgrounds/husbandry", 16, 16),
    ("entity/enchanting_table_book", 64, 32),
    ("font/ascii_sga", 128, 128),
    ("dynamic/map_preview", 128, 128),
    ("dynamic/loom_flags", 340, 40),
    ("dynamic/smithing_stand", 224, 320),
    ("block/nether_portal", 16, 16),
    ("menu_background", 16, 16),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sprite {
    FurnaceLit,
    FurnaceBurn,
    BlastFurnaceLit,
    BlastFurnaceBurn,
    SmokerLit,
    SmokerBurn,
    BrewFuel,
    BrewProgress,
    BrewBubbles,
    AnvilField,
    AnvilFieldDisabled,
    AnvilError,
    GrindstoneError,
    SmithingError,
    EnchantSlot,
    EnchantSlotDisabled,
    EnchantSlotHighlighted,
    Level1,
    Level2,
    Level3,
    Level1Disabled,
    Level2Disabled,
    Level3Disabled,
    Recipe,
    RecipeSelected,
    RecipeHighlighted,
    StonecutterScroller,
    StonecutterScrollerDisabled,
    LoomScrollerDisabled,
    CrafterDisabled,
    CrafterPowered,
    CrafterUnpowered,
    BeaconButton,
    BeaconButtonSelected,
    BeaconButtonHighlighted,
    BeaconButtonDisabled,
    BeaconConfirm,
    BeaconCancel,
    HighlightBack,
    HighlightFront,
    BookTab,
    BookTabSelected,
    BookButton,
    BookButtonHighlighted,
    BookFilterOn,
    BookFilterOnHighlighted,
    BookFilterOff,
    BookFilterOffHighlighted,
    FurnaceFilterOn,
    FurnaceFilterOnHighlighted,
    FurnaceFilterOff,
    FurnaceFilterOffHighlighted,
    BookForward,
    BookForwardHighlighted,
    BookBackward,
    BookBackwardHighlighted,
    BookSlotCraftable,
    BookSlotUncraftable,
    BookSlotManyCraftable,
    BookSlotManyUncraftable,
    VillagerScroller,
    VillagerScrollerDisabled,
    EmptyHelmet,
    EmptyBanner,
    EmptyDye,
    EmptyBannerPattern,
    EmptyChestplate,
    EmptyLeggings,
    EmptyBoots,
    EmptyShield,
    TradeArrow,
    TradeArrowOutOfStock,
    PageForward,
    PageForwardHighlighted,
    PageBackward,
    PageBackwardHighlighted,
    WidgetButton,
    WidgetButtonHighlighted,
    WidgetButtonDisabled,
    OutOfStock,
    DiscountStrikethrough,
    ExperienceBackground,
    ExperienceCurrent,
    ExperienceResult,
    CreativeScroller,
    CreativeScrollerDisabled,
    TabTopUnselected1,
    TabTopUnselected2,
    TabTopUnselected3,
    TabTopUnselected4,
    TabTopUnselected5,
    TabTopUnselected6,
    TabTopUnselected7,
    TabTopSelected1,
    TabTopSelected2,
    TabTopSelected3,
    TabTopSelected4,
    TabTopSelected5,
    TabTopSelected6,
    TabTopSelected7,
    TabBottomUnselected1,
    TabBottomUnselected2,
    TabBottomUnselected3,
    TabBottomUnselected4,
    TabBottomUnselected5,
    TabBottomUnselected6,
    TabBottomUnselected7,
    TabBottomSelected1,
    TabBottomSelected2,
    TabBottomSelected3,
    TabBottomSelected4,
    TabBottomSelected5,
    TabBottomSelected6,
    TabBottomSelected7,
    WidgetSlider,
    WidgetSliderHighlighted,
    WidgetSliderHandle,
    WidgetSliderHandleHighlighted,
    WidgetUnlockedButton,
    WidgetUnlockedButtonHighlighted,
    AdvTabAboveLeft,
    AdvTabAboveLeftSelected,
    AdvTabAboveMiddle,
    AdvTabAboveMiddleSelected,
    AdvTabAboveRight,
    AdvTabAboveRightSelected,
    AdvTabBelowLeft,
    AdvTabBelowLeftSelected,
    AdvTabBelowMiddle,
    AdvTabBelowMiddleSelected,
    AdvTabBelowRight,
    AdvTabBelowRightSelected,
    AdvTabLeftTop,
    AdvTabLeftTopSelected,
    AdvTabLeftMiddle,
    AdvTabLeftMiddleSelected,
    AdvTabLeftBottom,
    AdvTabLeftBottomSelected,
    AdvTabRightTop,
    AdvTabRightTopSelected,
    AdvTabRightMiddle,
    AdvTabRightMiddleSelected,
    AdvTabRightBottom,
    AdvTabRightBottomSelected,
    AdvTaskFrameObtained,
    AdvTaskFrameUnobtained,
    AdvGoalFrameObtained,
    AdvGoalFrameUnobtained,
    AdvChallengeFrameObtained,
    AdvChallengeFrameUnobtained,
    AdvTitleBox,
    AdvBoxObtained,
    AdvBoxUnobtained,
    ToastAdvancement,
    ToastRecipe,
    ToastNowPlaying,
    MusicNotes,
    ToastSystem,
    CartographyMap,
    CartographyError,
    CartographyScaled,
    CartographyDuplicated,
    CartographyLocked,
    LoomPattern,
    LoomPatternSelected,
    LoomPatternHighlighted,
    LoomScroller,
    LoomError,
    OverlayPlate,
    CraftingOverlay,
    CraftingOverlayDisabled,
    CraftingOverlayHighlighted,
    CraftingOverlayDisabledHighlighted,
    FurnaceOverlay,
    FurnaceOverlayDisabled,
    FurnaceOverlayHighlighted,
    FurnaceOverlayDisabledHighlighted,
    DialogWarningButton,
    DialogWarningButtonHighlighted,
    WidgetCheckbox,
    WidgetCheckboxHighlighted,
    WidgetCheckboxSelected,
    WidgetCheckboxSelectedHighlighted,
    StatHeader,
    StatBlockMined,
    StatItemBroken,
    StatItemCrafted,
    StatItemUsed,
    StatItemPickedUp,
    StatItemDropped,
    ContainerSlot,
    WorldJoin,
    WorldJoinHighlighted,
    EffectBox,
    EffectBoxAmbient,
}

const SPRITES: [(&str, u32, u32); 195] = [
    ("container/furnace/lit_progress", 14, 14),
    ("container/furnace/burn_progress", 24, 16),
    ("container/blast_furnace/lit_progress", 14, 14),
    ("container/blast_furnace/burn_progress", 24, 16),
    ("container/smoker/lit_progress", 14, 14),
    ("container/smoker/burn_progress", 24, 16),
    ("container/brewing_stand/fuel_length", 18, 4),
    ("container/brewing_stand/brew_progress", 9, 28),
    ("container/brewing_stand/bubbles", 12, 29),
    ("container/anvil/text_field", 110, 16),
    ("container/anvil/text_field_disabled", 110, 16),
    ("container/anvil/error", 28, 21),
    ("container/grindstone/error", 28, 21),
    ("container/smithing/error", 28, 21),
    ("container/enchanting_table/enchantment_slot", 108, 19),
    (
        "container/enchanting_table/enchantment_slot_disabled",
        108,
        19,
    ),
    (
        "container/enchanting_table/enchantment_slot_highlighted",
        108,
        19,
    ),
    ("container/enchanting_table/level_1", 16, 16),
    ("container/enchanting_table/level_2", 16, 16),
    ("container/enchanting_table/level_3", 16, 16),
    ("container/enchanting_table/level_1_disabled", 16, 16),
    ("container/enchanting_table/level_2_disabled", 16, 16),
    ("container/enchanting_table/level_3_disabled", 16, 16),
    ("container/stonecutter/recipe", 16, 18),
    ("container/stonecutter/recipe_selected", 16, 18),
    ("container/stonecutter/recipe_highlighted", 16, 18),
    ("container/stonecutter/scroller", 12, 15),
    ("container/stonecutter/scroller_disabled", 12, 15),
    ("container/loom/scroller_disabled", 12, 15),
    ("container/crafter/disabled_slot", 18, 18),
    ("container/crafter/powered_redstone", 16, 16),
    ("container/crafter/unpowered_redstone", 16, 16),
    ("container/beacon/button", 22, 22),
    ("container/beacon/button_selected", 22, 22),
    ("container/beacon/button_highlighted", 22, 22),
    ("container/beacon/button_disabled", 22, 22),
    ("container/beacon/confirm", 18, 18),
    ("container/beacon/cancel", 18, 18),
    ("container/slot_highlight_back", 24, 24),
    ("container/slot_highlight_front", 24, 24),
    ("recipe_book/tab", 35, 27),
    ("recipe_book/tab_selected", 35, 27),
    ("recipe_book/button", 20, 18),
    ("recipe_book/button_highlighted", 20, 18),
    ("recipe_book/filter_enabled", 26, 16),
    ("recipe_book/filter_enabled_highlighted", 26, 16),
    ("recipe_book/filter_disabled", 26, 16),
    ("recipe_book/filter_disabled_highlighted", 26, 16),
    ("recipe_book/furnace_filter_enabled", 26, 16),
    ("recipe_book/furnace_filter_enabled_highlighted", 26, 16),
    ("recipe_book/furnace_filter_disabled", 26, 16),
    ("recipe_book/furnace_filter_disabled_highlighted", 26, 16),
    ("recipe_book/page_forward", 12, 17),
    ("recipe_book/page_forward_highlighted", 12, 17),
    ("recipe_book/page_backward", 12, 17),
    ("recipe_book/page_backward_highlighted", 12, 17),
    ("recipe_book/slot_craftable", 25, 25),
    ("recipe_book/slot_uncraftable", 25, 25),
    ("recipe_book/slot_many_craftable", 25, 25),
    ("recipe_book/slot_many_uncraftable", 25, 25),
    ("container/villager/scroller", 6, 27),
    ("container/villager/scroller_disabled", 6, 27),
    ("container/slot/helmet", 16, 16),
    ("container/slot/banner", 16, 16),
    ("container/slot/dye", 16, 16),
    ("container/slot/banner_pattern", 16, 16),
    ("container/slot/chestplate", 16, 16),
    ("container/slot/leggings", 16, 16),
    ("container/slot/boots", 16, 16),
    ("container/slot/shield", 16, 16),
    ("container/villager/trade_arrow", 10, 9),
    ("container/villager/trade_arrow_out_of_stock", 10, 9),
    ("widget/page_forward", 23, 13),
    ("widget/page_forward_highlighted", 23, 13),
    ("widget/page_backward", 23, 13),
    ("widget/page_backward_highlighted", 23, 13),
    ("widget/button", 200, 20),
    ("widget/button_highlighted", 200, 20),
    ("widget/button_disabled", 200, 20),
    ("container/villager/out_of_stock", 28, 21),
    ("container/villager/discount_strikethrough", 9, 2),
    ("container/villager/experience_bar_background", 102, 5),
    ("container/villager/experience_bar_current", 102, 5),
    ("container/villager/experience_bar_result", 102, 5),
    ("container/creative_inventory/scroller", 12, 15),
    ("container/creative_inventory/scroller_disabled", 12, 15),
    ("container/creative_inventory/tab_top_unselected_1", 26, 32),
    ("container/creative_inventory/tab_top_unselected_2", 26, 32),
    ("container/creative_inventory/tab_top_unselected_3", 26, 32),
    ("container/creative_inventory/tab_top_unselected_4", 26, 32),
    ("container/creative_inventory/tab_top_unselected_5", 26, 32),
    ("container/creative_inventory/tab_top_unselected_6", 26, 32),
    ("container/creative_inventory/tab_top_unselected_7", 26, 32),
    ("container/creative_inventory/tab_top_selected_1", 26, 32),
    ("container/creative_inventory/tab_top_selected_2", 26, 32),
    ("container/creative_inventory/tab_top_selected_3", 26, 32),
    ("container/creative_inventory/tab_top_selected_4", 26, 32),
    ("container/creative_inventory/tab_top_selected_5", 26, 32),
    ("container/creative_inventory/tab_top_selected_6", 26, 32),
    ("container/creative_inventory/tab_top_selected_7", 26, 32),
    (
        "container/creative_inventory/tab_bottom_unselected_1",
        26,
        32,
    ),
    (
        "container/creative_inventory/tab_bottom_unselected_2",
        26,
        32,
    ),
    (
        "container/creative_inventory/tab_bottom_unselected_3",
        26,
        32,
    ),
    (
        "container/creative_inventory/tab_bottom_unselected_4",
        26,
        32,
    ),
    (
        "container/creative_inventory/tab_bottom_unselected_5",
        26,
        32,
    ),
    (
        "container/creative_inventory/tab_bottom_unselected_6",
        26,
        32,
    ),
    (
        "container/creative_inventory/tab_bottom_unselected_7",
        26,
        32,
    ),
    ("container/creative_inventory/tab_bottom_selected_1", 26, 32),
    ("container/creative_inventory/tab_bottom_selected_2", 26, 32),
    ("container/creative_inventory/tab_bottom_selected_3", 26, 32),
    ("container/creative_inventory/tab_bottom_selected_4", 26, 32),
    ("container/creative_inventory/tab_bottom_selected_5", 26, 32),
    ("container/creative_inventory/tab_bottom_selected_6", 26, 32),
    ("container/creative_inventory/tab_bottom_selected_7", 26, 32),
    ("widget/slider", 200, 20),
    ("widget/slider_highlighted", 200, 20),
    ("widget/slider_handle", 8, 20),
    ("widget/slider_handle_highlighted", 8, 20),
    ("widget/unlocked_button", 20, 20),
    ("widget/unlocked_button_highlighted", 20, 20),
    ("advancements/tab_above_left", 28, 32),
    ("advancements/tab_above_left_selected", 28, 32),
    ("advancements/tab_above_middle", 28, 32),
    ("advancements/tab_above_middle_selected", 28, 32),
    ("advancements/tab_above_right", 28, 32),
    ("advancements/tab_above_right_selected", 28, 32),
    ("advancements/tab_below_left", 28, 32),
    ("advancements/tab_below_left_selected", 28, 32),
    ("advancements/tab_below_middle", 28, 32),
    ("advancements/tab_below_middle_selected", 28, 32),
    ("advancements/tab_below_right", 28, 32),
    ("advancements/tab_below_right_selected", 28, 32),
    ("advancements/tab_left_top", 32, 28),
    ("advancements/tab_left_top_selected", 32, 28),
    ("advancements/tab_left_middle", 32, 28),
    ("advancements/tab_left_middle_selected", 32, 28),
    ("advancements/tab_left_bottom", 32, 28),
    ("advancements/tab_left_bottom_selected", 32, 28),
    ("advancements/tab_right_top", 32, 28),
    ("advancements/tab_right_top_selected", 32, 28),
    ("advancements/tab_right_middle", 32, 28),
    ("advancements/tab_right_middle_selected", 32, 28),
    ("advancements/tab_right_bottom", 32, 28),
    ("advancements/tab_right_bottom_selected", 32, 28),
    ("advancements/task_frame_obtained", 26, 26),
    ("advancements/task_frame_unobtained", 26, 26),
    ("advancements/goal_frame_obtained", 26, 26),
    ("advancements/goal_frame_unobtained", 26, 26),
    ("advancements/challenge_frame_obtained", 26, 26),
    ("advancements/challenge_frame_unobtained", 26, 26),
    ("advancements/title_box", 200, 26),
    ("advancements/box_obtained", 200, 26),
    ("advancements/box_unobtained", 200, 26),
    ("toast/advancement", 160, 32),
    ("toast/recipe", 160, 32),
    ("toast/now_playing", 160, 32),
    ("icon/music_notes", 16, 128),
    ("toast/system", 160, 64),
    ("container/cartography_table/map", 66, 66),
    ("container/cartography_table/error", 28, 21),
    ("container/cartography_table/scaled_map", 66, 66),
    ("container/cartography_table/duplicated_map", 50, 66),
    ("container/cartography_table/locked", 10, 14),
    ("container/loom/pattern", 14, 14),
    ("container/loom/pattern_selected", 14, 14),
    ("container/loom/pattern_highlighted", 14, 14),
    ("container/loom/scroller", 12, 15),
    ("container/loom/error", 26, 26),
    ("recipe_book/overlay_recipe", 32, 32),
    ("recipe_book/crafting_overlay", 24, 24),
    ("recipe_book/crafting_overlay_disabled", 24, 24),
    ("recipe_book/crafting_overlay_highlighted", 24, 24),
    ("recipe_book/crafting_overlay_disabled_highlighted", 24, 24),
    ("recipe_book/furnace_overlay", 24, 24),
    ("recipe_book/furnace_overlay_disabled", 24, 24),
    ("recipe_book/furnace_overlay_highlighted", 24, 24),
    ("recipe_book/furnace_overlay_disabled_highlighted", 24, 24),
    ("dialog/warning_button", 20, 20),
    ("dialog/warning_button_highlighted", 20, 20),
    ("widget/checkbox", 20, 20),
    ("widget/checkbox_highlighted", 20, 20),
    ("widget/checkbox_selected", 20, 20),
    ("widget/checkbox_selected_highlighted", 20, 20),
    ("statistics/header", 18, 18),
    ("statistics/block_mined", 18, 18),
    ("statistics/item_broken", 18, 18),
    ("statistics/item_crafted", 18, 18),
    ("statistics/item_used", 18, 18),
    ("statistics/item_picked_up", 18, 18),
    ("statistics/item_dropped", 18, 18),
    ("container/slot", 18, 18),
    ("world_list/join", 32, 32),
    ("world_list/join_highlighted", 32, 32),
    ("container/inventory/effect_background", 32, 32),
    ("container/inventory/effect_background_ambient", 32, 32),
];

const TEXTURES: &str = "assets/minecraft/textures/";
const GUI_TEXTURES: &str = "assets/minecraft/textures/gui/";
const ENTITY_TEXTURES: &str = "assets/minecraft/textures/entity/";
const FONT_TEXTURES: &str = "assets/minecraft/textures/font/";
const GUI_SPRITES: &str = "assets/minecraft/textures/gui/sprites/";

/// Shelf-packs every background and sprite into the atlas rows from `SHEET_TOP`
/// down, tallest first. Returns each one's top left corner, `None` when it does not fit.
#[allow(clippy::type_complexity)]
fn atlas_origins() -> (
    [Option<(u32, u32)>; BACKGROUNDS.len()],
    [Option<(u32, u32)>; SPRITES.len()],
) {
    let mut sheets = [None; BACKGROUNDS.len()];
    let mut sprites = [None; SPRITES.len()];
    let mut order: Vec<(bool, usize, u32, u32)> = BACKGROUNDS
        .iter()
        .enumerate()
        .map(|(i, &(_, w, h))| (true, i, w, h))
        .chain(
            SPRITES
                .iter()
                .enumerate()
                .map(|(i, &(_, w, h))| (false, i, w, h)),
        )
        .collect();
    order.sort_by_key(|&(_, _, _, h)| std::cmp::Reverse(h));
    // Each shelf is its top and where its free space starts. Items come tallest first, so any
    // earlier shelf is tall enough for a later one.
    let mut shelves: Vec<(u32, u32)> = Vec::new();
    let mut bottom = SHEET_TOP;
    let (fx, fy, fw, fh) = mako_client_base::heads::FACES_AREA;
    for (is_sheet, index, w, h) in order {
        // Keep out of the rectangle the player faces are pasted into.
        let fit = |(x, y): (u32, u32)| {
            let x = if x < fx + fw && x + w > fx && y < fy + fh && y + h > fy {
                fx + fw + 1
            } else {
                x
            };
            (x + w <= ATLAS_WIDTH).then_some(x)
        };
        let open = shelves
            .iter_mut()
            .find_map(|shelf| fit((shelf.1, shelf.0)).map(|x| (shelf, x)));
        let (x, y) = if let Some((shelf, x)) = open {
            shelf.1 = x + w + 1;
            (x, shelf.0)
        } else {
            let y = bottom;
            let Some(x) = fit((0, y)).filter(|_| y + h <= SPRITE_BOTTOM) else {
                continue;
            };
            shelves.push((y, x + w + 1));
            bottom = y + h + 1;
            (x, y)
        };
        if is_sheet {
            sheets[index] = Some((x, y));
        } else {
            sprites[index] = Some((x, y));
        }
    }
    (sheets, sprites)
}

/// The top left `w` by `h` pixels of `image`, `None` when it is smaller.
fn crop(image: Image, w: u32, h: u32) -> Option<Image> {
    if image.width < w || image.height < h {
        log::warn!(
            "container texture is {}x{}, needs {w}x{h}",
            image.width,
            image.height
        );
        return None;
    }
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h {
        let start = (row * image.width * 4) as usize;
        rgba.extend_from_slice(&image.rgba[start..start + (w * 4) as usize]);
    }
    Some(Image {
        width: w,
        height: h,
        rgba,
    })
}

/// Container backgrounds and sprites from the player's jar, with the
/// `minecraft:mob_effect` ids the beacon sends.
pub struct ContainerTextures {
    sheets: [Option<[f32; 4]>; BACKGROUNDS.len()],
    sprites: [Option<[f32; 4]>; SPRITES.len()],
    uploads: Vec<(u32, u32, Image)>,
    beacon_effects: [Option<i32>; BEACON_EFFECTS.len()],
    /// Advance in GUI pixels of each standard galactic alphabet letter (by ASCII code).
    sga_advance: [u8; 128],
    /// The map marker sprites by decoration type, for the cartography preview.
    pub map_markers: Vec<Option<Image>>,
}

impl ContainerTextures {
    pub fn empty() -> Self {
        Self {
            sheets: [None; BACKGROUNDS.len()],
            sprites: [None; SPRITES.len()],
            uploads: Vec::new(),
            beacon_effects: [None; BEACON_EFFECTS.len()],
            sga_advance: [0; 128],
            map_markers: Vec::new(),
        }
    }

    pub fn load(jar: &mut VersionJar, effects: Option<&ReportNames>) -> Self {
        let mut textures = Self::empty();
        textures.map_markers = crate::v774_game::maps::DECORATIONS
            .iter()
            .map(|name| {
                let dir = crate::v774_game::maps::DECORATION_DIR;
                jar.read(&format!("{dir}{name}.png"))
                    .and_then(|bytes| decode_png(&bytes))
                    .ok()
                    .filter(|sprite| (sprite.width, sprite.height) == (8, 8))
            })
            .collect();
        let mut read = |path: &str, w: u32, h: u32| -> Option<Image> {
            match jar.read(path).and_then(|bytes| decode_png(&bytes)) {
                Ok(image) if (w == 0 && h == 0) || (image.width == w && image.height == h) => {
                    Some(image)
                }
                Ok(image) => {
                    log::warn!(
                        "container texture {path} is {}x{}, expected {w}x{h}",
                        image.width,
                        image.height
                    );
                    None
                }
                Err(error) => {
                    log::warn!("cannot read the container texture {path}: {error}");
                    None
                }
            }
        };
        let (sheet_origins, sprite_origins) = atlas_origins();
        for (index, &(name, w, h)) in BACKGROUNDS.iter().enumerate() {
            let Some((x, y)) = sheet_origins[index] else {
                continue;
            };
            if name.starts_with("dynamic/") {
                // Drawn by the game, not read from the jar.
                textures.sheets[index] = Some([x as f32, y as f32, w as f32, h as f32]);
                continue;
            }
            let path = match (name.strip_prefix("entity/"), name.strip_prefix("font/")) {
                _ if name.starts_with("block/") => format!("{TEXTURES}{name}.png"),
                (Some(rest), _) => format!("{ENTITY_TEXTURES}{rest}.png"),
                (_, Some(rest)) => format!("{FONT_TEXTURES}{rest}.png"),
                _ => format!("{GUI_TEXTURES}{name}.png"),
            };
            if let Some(image) = read(&path, 0, 0).and_then(|image| crop(image, w, h)) {
                if index == Background::SgaFont as usize {
                    textures.sga_advance = sga_advances(&image);
                }
                textures.sheets[index] = Some([x as f32, y as f32, w as f32, h as f32]);
                textures.uploads.push((x, y, image));
            }
        }
        for (index, origin) in sprite_origins.into_iter().enumerate() {
            let (name, w, h) = SPRITES[index];
            let Some((x, y)) = origin else {
                continue;
            };
            let path = format!("{GUI_SPRITES}{name}.png");
            if let Some(image) = read(&path, w, h) {
                textures.sprites[index] = Some([x as f32, y as f32, w as f32, h as f32]);
                textures.uploads.push((x, y, image));
            }
        }
        if let Some(effects) = effects {
            for (id, name) in textures.beacon_effects.iter_mut().zip(BEACON_EFFECTS) {
                *id = (0..effects.len() as i32).find(|&i| effects.name(i) == Some(name));
            }
        }
        textures
    }

    /// Writes a picture the game made into the atlas region of a dynamic background.
    pub fn write_dynamic(&self, renderer: &Renderer, background: Background, image: &Image) {
        if let Some([x, y, ..]) = self.sheet(background)
            && !renderer.set_gui_region(x as u32, y as u32, image)
        {
            log::warn!("cannot write the {background:?} region");
        }
    }

    pub fn upload(&self, renderer: &Renderer) {
        for (x, y, image) in &self.uploads {
            if !renderer.set_gui_region(*x, *y, image) {
                log::warn!("cannot upload a container texture at {x},{y}");
            }
        }
    }

    pub fn sheet(&self, background: Background) -> Option<[f32; 4]> {
        self.sheets.get(background as usize).copied().flatten()
    }

    /// The standing sign sheet of a wood (`oak` for any name the jar has no sign for).
    pub fn sign_sheet(&self, wood: &str) -> Option<[f32; 4]> {
        let background = match wood {
            "spruce" => Background::SignSpruce,
            "birch" => Background::SignBirch,
            "acacia" => Background::SignAcacia,
            "jungle" => Background::SignJungle,
            "dark_oak" => Background::SignDarkOak,
            "mangrove" => Background::SignMangrove,
            "cherry" => Background::SignCherry,
            "bamboo" => Background::SignBamboo,
            "crimson" => Background::SignCrimson,
            "warped" => Background::SignWarped,
            "pale_oak" => Background::SignPaleOak,
            _ => Background::SignOak,
        };
        self.sheet(background)
    }

    /// The hanging sign picture (`gui/hanging_signs/<wood>`: beam, chains and board in 16 by 16) of a
    /// wood (`oak` for any name the jar has no sign for).
    pub fn hanging_sign_sheet(&self, wood: &str) -> Option<[f32; 4]> {
        let background = match wood {
            "spruce" => Background::HangingSignSpruce,
            "birch" => Background::HangingSignBirch,
            "acacia" => Background::HangingSignAcacia,
            "jungle" => Background::HangingSignJungle,
            "dark_oak" => Background::HangingSignDarkOak,
            "mangrove" => Background::HangingSignMangrove,
            "cherry" => Background::HangingSignCherry,
            "bamboo" => Background::HangingSignBamboo,
            "crimson" => Background::HangingSignCrimson,
            "warped" => Background::HangingSignWarped,
            "pale_oak" => Background::HangingSignPaleOak,
            _ => Background::HangingSignOak,
        };
        self.sheet(background)
    }

    pub fn sprite(&self, sprite: Sprite) -> Option<[f32; 4]> {
        self.sprites[sprite as usize]
    }

    /// Draws the inventory or crafting table background at `origin`. False
    /// when the jar has no such texture.
    pub fn draw_crafting_sheet(&self, ui: &mut Ui, table: bool, origin: (f32, f32)) -> bool {
        let background = if table {
            Background::CraftingTable
        } else {
            Background::Inventory
        };
        let Some([u, v, _, _]) = self.sheet(background) else {
            return false;
        };
        ui.sprite(
            origin.0,
            origin.1,
            176.0,
            166.0,
            [u, v, 176.0, 166.0],
            rgb(WHITE),
        );
        true
    }

    /// An item in a slot of the sheet backgrounds, with the vanilla hover
    /// highlight around it. `(x, y)` is the item's corner.
    pub fn draw_slot(&self, ui: &mut Ui, x: f32, y: f32, icon: SlotIcon, hovered: bool) {
        self.highlight_back(ui, x, y, hovered);
        draw_item(ui, x, y, icon);
        self.highlight_front(ui, x, y, hovered);
    }

    /// The part of the hover highlight under the item at `(x, y)`.
    pub fn highlight_back(&self, ui: &mut Ui, x: f32, y: f32, hovered: bool) {
        if hovered && let Some(src) = self.sprite(Sprite::HighlightBack) {
            ui.sprite(x - 4.0, y - 4.0, 24.0, 24.0, src, rgb(WHITE));
        }
    }

    /// The part of the hover highlight over the item at `(x, y)`.
    pub fn highlight_front(&self, ui: &mut Ui, x: f32, y: f32, hovered: bool) {
        if !hovered {
            return;
        }
        match self.sprite(Sprite::HighlightFront) {
            Some(src) => ui.sprite(x - 4.0, y - 4.0, 24.0, 24.0, src, rgb(WHITE)),
            None => ui.rect(x, y, CELL, CELL, rgba(WHITE, 0.5), 0.0),
        }
    }

    /// The dark text of the crafting screens.
    pub fn draw_crafting_labels(
        ui: &mut Ui,
        table: bool,
        origin: (f32, f32),
        language: &HashMap<String, String>,
        title: Option<&str>,
    ) {
        let text = |key: &str, fallback: &'static str| -> String {
            language
                .get(key)
                .cloned()
                .unwrap_or_else(|| fallback.into())
        };
        let crafting = text("container.crafting", "Crafting");
        if table {
            let title = title.unwrap_or(&crafting);
            label(ui, origin.0 + 29.0, origin.1 + 6.0, title, TEXT, false);
            let inventory = text("container.inventory", "Inventory");
            label(ui, origin.0 + 8.0, origin.1 + 72.0, &inventory, TEXT, false);
        } else {
            label(ui, origin.0 + 97.0, origin.1 + 6.0, &crafting, TEXT, false);
        }
    }
}

/// What the cartography table's preview shows, by the item under the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CartographyPreview {
    Plain,
    /// Paper: the map one scale larger.
    Zoom,
    /// An empty map: a copy.
    Clone,
    /// A glass pane: the locked map.
    Lock,
    /// A locked map with paper cannot be made larger.
    Refused,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Title {
    At(f32, f32),
    Centered(f32),
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Frame {
    background: Background,
    width: f32,
    height: f32,
    title: Title,
    /// The first main inventory slot; the hotbar sits 58 lower.
    inventory: (f32, f32),
    inventory_label: bool,
    /// A fixed distance from the top of the window instead of centring (the book screens).
    top: Option<f32>,
}

const fn frame(background: Background, title: Title) -> Frame {
    Frame {
        background,
        width: 176.0,
        height: 166.0,
        title,
        inventory: (8.0, 84.0),
        inventory_label: true,
        top: None,
    }
}

/// The book screens sit two pixels below the top of the window.
const LECTERN_TOP: f32 = 2.0;
const LEFT: Title = Title::At(8.0, 6.0);
const CENTERED: Title = Title::Centered(6.0);

/// The vanilla frame of a menu; `None` for menus this screen does not draw
/// (the crafting table, lectern and merchant have their own screens).
fn frame_of(kind: MenuKind) -> Option<Frame> {
    Some(match kind {
        MenuKind::Generic { rows } => {
            let rows = f32::from(rows);
            Frame {
                height: 114.0 + rows * 18.0,
                inventory: (8.0, rows * 18.0 + 31.0),
                ..frame(Background::Generic54, LEFT)
            }
        }
        MenuKind::ShulkerBox => frame(Background::ShulkerBox, LEFT),
        MenuKind::Generic3x3 => frame(Background::Dispenser, CENTERED),
        MenuKind::Crafter => frame(Background::Crafter, CENTERED),
        MenuKind::Hopper => Frame {
            height: 133.0,
            inventory: (8.0, 51.0),
            ..frame(Background::Hopper, LEFT)
        },
        MenuKind::Furnace => frame(Background::Furnace, CENTERED),
        MenuKind::BlastFurnace => frame(Background::BlastFurnace, CENTERED),
        MenuKind::Smoker => frame(Background::Smoker, CENTERED),
        MenuKind::Anvil => frame(Background::Anvil, Title::At(60.0, 6.0)),
        MenuKind::Beacon => Frame {
            width: 230.0,
            height: 219.0,
            inventory: (36.0, 137.0),
            inventory_label: false,
            ..frame(Background::Beacon, Title::Hidden)
        },
        MenuKind::BrewingStand => frame(Background::BrewingStand, CENTERED),
        MenuKind::Enchantment => frame(Background::EnchantingTable, LEFT),
        MenuKind::Grindstone => frame(Background::Grindstone, LEFT),
        MenuKind::Loom => frame(Background::Loom, Title::At(8.0, 4.0)),
        MenuKind::Smithing => frame(Background::Smithing, Title::At(44.0, 15.0)),
        MenuKind::CartographyTable => frame(Background::CartographyTable, Title::At(8.0, 4.0)),
        MenuKind::Stonecutter => frame(Background::Stonecutter, Title::At(8.0, 5.0)),
        MenuKind::Merchant => Frame {
            width: 276.0,
            inventory: (108.0, 84.0),
            ..frame(Background::Villager, Title::Hidden)
        },
        MenuKind::Lectern => Frame {
            width: 192.0,
            height: 192.0,
            top: Some(LECTERN_TOP),
            inventory_label: false,
            ..frame(Background::BookPage, Title::Hidden)
        },
        MenuKind::Crafting => return None,
    })
}

/// The item position of `menu` slot inside the panel.
fn slot_pos(kind: MenuKind, frame: &Frame, menu: usize) -> Option<(f32, f32)> {
    if menu >= kind.total_slots() {
        return None;
    }
    if let Some(storage) = kind.player_storage()
        && storage.contains(&menu)
    {
        let i = menu - storage.start;
        let (x, y) = frame.inventory;
        return Some(if i < 27 {
            (x + (i % 9) as f32 * 18.0, y + (i / 9) as f32 * 18.0)
        } else {
            (x + (i - 27) as f32 * 18.0, y + 58.0)
        });
    }
    let grid = |x: f32, y: f32, columns: usize| {
        Some((
            x + (menu % columns) as f32 * 18.0,
            y + (menu / columns) as f32 * 18.0,
        ))
    };
    let fixed = |table: &[(f32, f32)]| table.get(menu).copied();
    match kind {
        MenuKind::Generic { .. } | MenuKind::ShulkerBox => grid(8.0, 18.0, 9),
        MenuKind::Generic3x3 => grid(62.0, 17.0, 3),
        MenuKind::Crafter if menu < 9 => grid(26.0, 17.0, 3),
        MenuKind::Crafter => (Some(menu) == kind.result_slot()).then_some((134.0, 35.0)),
        MenuKind::Hopper => grid(44.0, 20.0, 5),
        MenuKind::Furnace | MenuKind::BlastFurnace | MenuKind::Smoker => {
            fixed(&[(56.0, 17.0), (56.0, 53.0), (116.0, 35.0)])
        }
        MenuKind::Anvil => fixed(&[(27.0, 47.0), (76.0, 47.0), (134.0, 47.0)]),
        MenuKind::Beacon => fixed(&[(136.0, 110.0)]),
        MenuKind::BrewingStand => fixed(&[
            (56.0, 51.0),
            (79.0, 58.0),
            (102.0, 51.0),
            (79.0, 17.0),
            (17.0, 17.0),
        ]),
        MenuKind::Enchantment => fixed(&[(15.0, 47.0), (35.0, 47.0)]),
        MenuKind::Grindstone => fixed(&[(49.0, 19.0), (49.0, 40.0), (129.0, 34.0)]),
        MenuKind::Loom => fixed(&[(13.0, 26.0), (33.0, 26.0), (23.0, 45.0), (143.0, 57.0)]),
        MenuKind::Smithing => fixed(&[(8.0, 48.0), (26.0, 48.0), (44.0, 48.0), (98.0, 48.0)]),
        MenuKind::CartographyTable => fixed(&[(15.0, 15.0), (15.0, 52.0), (145.0, 39.0)]),
        MenuKind::Stonecutter => fixed(&[(20.0, 33.0), (143.0, 33.0)]),
        MenuKind::Merchant => fixed(&[(136.0, 37.0), (162.0, 37.0), (220.0, 37.0)]),
        MenuKind::Crafting | MenuKind::Lectern => None,
    }
}

fn origin(frame: &Frame, size: (f32, f32)) -> (f32, f32) {
    (
        ((size.0 - frame.width) / 2.0).floor(),
        frame
            .top
            .unwrap_or_else(|| ((size.1 - frame.height) / 2.0).floor()),
    )
}

fn inside(point: (f32, f32), x: f32, y: f32, w: f32, h: f32) -> bool {
    point.0 >= x && point.0 < x + w && point.1 >= y && point.1 < y + h
}

/// The slot under `point` (panel coordinates). Vanilla's hover box reaches
/// one pixel around the 16x16 item.
fn slot_at(kind: MenuKind, frame: &Frame, point: (f32, f32)) -> Option<usize> {
    (0..kind.total_slots()).find(|&menu| {
        slot_pos(kind, frame, menu)
            .is_some_and(|(x, y)| inside(point, x - 1.0, y - 1.0, 18.0, 18.0))
    })
}

/// Whether a menu click throws a stack out, which the client announces with a
/// swing before the click.
pub fn swings(click: &ContainerClick) -> bool {
    click.mode == MODE_THROW && click.slot >= 0
        || click.mode == MODE_PICKUP && click.slot == OUTSIDE && matches!(click.button, 0 | 1)
}

/// A packet a container screen wants sent; `Close` also leaves the screen.
#[derive(Debug, Clone, PartialEq)]
pub enum ContainerPacket {
    Click(ContainerClick),
    Button(ContainerButtonClick),
    Rename(NameItem),
    Beacon(SetBeaconEffect),
    SlotState(ContainerSlotStateChanged),
    Close(CloseContainer),
    SelectTrade(SelectTrade),
}

impl ContainerPacket {
    pub fn send(&self, sender: &PlaySender) -> mako_protocol::Result<()> {
        match self {
            Self::Click(p) => sender.send(p),
            Self::Button(p) => sender.send(p),
            Self::Rename(p) => sender.send(p),
            Self::Beacon(p) => sender.send(p),
            Self::SlotState(p) => sender.send(p),
            Self::Close(p) => sender.send(p),
            Self::SelectTrade(p) => sender.send(p),
        }
    }
}

/// A number written once and redrawn every frame without formatting.
#[derive(Debug, Default)]
struct NumberText {
    value: Option<i32>,
    text: String,
}

impl NumberText {
    fn get(&mut self, value: i32, pattern: &str) -> &str {
        if self.value != Some(value) {
            self.value = Some(value);
            self.text.clear();
            let number = value.to_string();
            if pattern.is_empty() {
                self.text.push_str(&number);
            } else {
                self.text
                    .push_str(&pattern.replace("%1$s", &number).replace("%s", &number));
            }
        }
        &self.text
    }
}

/// One enchanting offer under the mouse: its level cost, the clue (an enchantment id and level,
/// negative when none), and the lapis in the slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnchantOffer {
    pub row: usize,
    pub cost: i32,
    pub clue: i32,
    pub clue_level: i32,
    pub lapis: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerView {
    pub xp_level: i32,
    pub creative: bool,
}

pub struct ContainerScreen {
    open: Option<(i32, MenuKind)>,
    title: String,
    inventory_label: String,
    cost_pattern: String,
    too_expensive: String,
    primary_label: String,
    secondary_label: String,
    icons: Vec<SlotIcon>,
    recipe_icons: [SlotIcon; STONECUTTER_VISIBLE],
    payment_icons: [SlotIcon; BEACON_PAYMENT.len()],
    mouse: (f32, f32),
    size: (f32, f32),
    name: Field,
    default_name: String,
    /// The extra mouse button that went down with a stack on the cursor.
    extra_held: Option<i8>,
    name_focused: bool,
    anvil_input: Option<Slot>,
    anvil_cost: NumberText,
    enchant_costs: [NumberText; 3],
    enchant_names: GalacticNames,
    stonecutter: Vec<(HolderSet, Option<(i32, i32)>)>,
    stonecutter_input: Option<i32>,
    stonecutter_list: Vec<(i32, i32)>,
    stonecutter_row: usize,
    /// The patterns the loom offers for its banner, dye and pattern item (banner pattern
    /// registry ids), the first visible row, and what the list was made from.
    /// The recipe book of a smelting screen is open: the window sits right of the panel.
    book_open: bool,
    loom_list: Vec<i32>,
    loom_row: usize,
    loom_key: Option<(i32, usize, i32, i32)>,
    lectern_page: Option<(usize, usize)>,
    lectern_text: String,
    trades: TradeList,
    trade_count: usize,
    villager_level: i32,
    villager_xp: i32,
    /// The cartography table's map picture is up to date in the atlas: what the table would do
    /// with it, `None` while it holds no map the client has data for.
    map_shown: Option<CartographyPreview>,
    show_progress: bool,
    trade_icons: Vec<[SlotIcon; 3]>,
    /// The count the first payment costs after demand and special price, when it differs.
    trade_adjusted: Vec<Option<i32>>,
    scrolling: bool,
    beacon_seen: (i16, i16),
    beacon_primary: Option<i32>,
    beacon_secondary: Option<i32>,
    pointer: MenuPointer,
    last_press: Option<(Instant, i16, i8)>,
    lookups: RegistryLookups,
}

impl Default for ContainerScreen {
    fn default() -> Self {
        Self::new()
    }
}

fn translate(language: &HashMap<String, String>, key: &str, fallback: &str) -> String {
    language
        .get(key)
        .cloned()
        .unwrap_or_else(|| fallback.to_string())
}

pub fn item_label(
    item_id: i32,
    lookups: &RegistryLookups,
    items: &ItemRegistry,
    language: &HashMap<String, String>,
) -> String {
    let name = lookups
        .item_name(item_id)
        .or_else(|| u16::try_from(item_id).ok().and_then(|id| items.name(id)))
        .unwrap_or("");
    let path = name.trim_start_matches("minecraft:");
    ["item", "block"]
        .iter()
        .find_map(|kind| language.get(&format!("{kind}.minecraft.{path}")))
        .cloned()
        .unwrap_or_else(|| path.to_string())
}

pub fn flat_text(
    tag: &mako_protocol::v774::nbt::Nbt,
    language: &HashMap<String, String>,
) -> String {
    crate::v774_chat::flatten(tag, language)
        .into_iter()
        .map(|span| span.text)
        .collect()
}

/// The text of one page of a written book, empty when the stack is no book.
fn book_page_text(book: &Slot, page: usize, language: &HashMap<String, String>) -> String {
    book.added
        .iter()
        .find_map(|component| match component {
            DataComponent::WrittenBookContent(content) => content.pages.get(page),
            _ => None,
        })
        .map(|page| flat_text(page.filtered.as_ref().unwrap_or(&page.raw), language))
        .unwrap_or_default()
}

/// Splits `text` into lines of at most `width` characters at spaces, without allocating copies.
fn wrap_words(text: &str, width: usize) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let trimmed = rest.trim_start_matches(' ');
        if trimmed.is_empty() {
            return None;
        }
        let line = trimmed.split('\n').next().unwrap_or("");
        let mut cut = line.len();
        if line.chars().count() > width {
            let limit = line
                .char_indices()
                .nth(width)
                .map_or(line.len(), |(i, _)| i);
            cut = line[..limit].rfind(' ').filter(|&i| i > 0).unwrap_or(limit);
        }
        let (head, tail) = trimmed.split_at(cut);
        rest = tail.strip_prefix('\n').unwrap_or(tail);
        Some(head)
    })
}

fn custom_name(slot: &Slot, language: &HashMap<String, String>) -> Option<String> {
    slot.added.iter().find_map(|component| match component {
        DataComponent::CustomName(name) => Some(flat_text(name, language)),
        _ => None,
    })
}

impl ContainerScreen {
    pub fn new() -> Self {
        Self {
            open: None,
            title: String::new(),
            inventory_label: String::new(),
            cost_pattern: String::new(),
            too_expensive: String::new(),
            primary_label: String::new(),
            secondary_label: String::new(),
            icons: Vec::with_capacity(MenuKind::Generic { rows: 6 }.total_slots()),
            recipe_icons: [SlotIcon::EMPTY; STONECUTTER_VISIBLE],
            payment_icons: [SlotIcon::EMPTY; BEACON_PAYMENT.len()],
            mouse: (0.0, 0.0),
            size: (0.0, 0.0),
            name: Field::new(MAX_NAME_CHARS),
            default_name: String::new(),
            extra_held: None,
            name_focused: false,
            anvil_input: None,
            anvil_cost: NumberText::default(),
            enchant_costs: Default::default(),
            enchant_names: Default::default(),
            stonecutter: Vec::new(),
            stonecutter_input: None,
            stonecutter_list: Vec::new(),
            stonecutter_row: 0,
            book_open: false,
            loom_list: Vec::new(),
            loom_row: 0,
            loom_key: None,
            lectern_page: None,
            lectern_text: String::new(),
            trades: TradeList::default(),
            trade_count: 0,
            villager_level: 1,
            villager_xp: 0,
            map_shown: None,
            show_progress: false,
            trade_icons: Vec::new(),
            trade_adjusted: Vec::new(),
            scrolling: false,
            beacon_seen: (0, 0),
            beacon_primary: None,
            beacon_secondary: None,
            pointer: MenuPointer::new(),
            last_press: None,
            lookups: RegistryLookups::empty(),
        }
    }

    /// The registries the component hashes in click packets are made from.
    pub fn set_lookups(&mut self, lookups: &RegistryLookups) {
        self.lookups = lookups.clone();
    }

    /// Click packets for `ops`, played out on the open menu first. Menus whose
    /// slot rules are not modelled send their click as it is and wait for the server.
    fn click_packets(
        &mut self,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
        ops: Vec<ClickOp>,
    ) -> Vec<ContainerClick> {
        let layout = Layout::of(inventory);
        let lookups = &self.lookups;
        ops.iter()
            .map(|op| {
                build_click(inventory, items, layout, op, &|slot| {
                    hashed_slot(slot, lookups)
                })
            })
            .collect()
    }

    fn is_double_click(&mut self, slot: i16, button: i8) -> bool {
        let now = Instant::now();
        let double = self.last_press.is_some_and(|(at, last_slot, last_button)| {
            last_slot == slot && last_button == button && now.duration_since(at) < DOUBLE_CLICK
        });
        // A double click ends the sequence: a third press is a fresh first press.
        self.last_press = if double {
            None
        } else {
            Some((now, slot, button))
        };
        double
    }

    /// A press on `slot` of any menu (a menu index, `OUTSIDE` or `NO_SLOT`).
    /// A press with an empty cursor clicks at once; with an item on the
    /// cursor it starts a drag that the release finishes.
    pub fn menu_press(
        &mut self,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
        slot: i16,
        button: i8,
        shift: bool,
    ) -> Vec<ContainerClick> {
        let double = self.is_double_click(slot, button);
        let Some(layout) = Layout::of(inventory) else {
            if slot == NO_SLOT {
                return Vec::new();
            }
            let mode = if shift && slot != OUTSIDE {
                MODE_QUICK_MOVE
            } else {
                MODE_PICKUP
            };
            return vec![click(inventory, items, slot, button, mode)];
        };
        let ops = self
            .pointer
            .press(inventory, layout, slot, button, shift, double);
        self.click_packets(inventory, items, ops)
    }

    /// The mouse moved over `slot` with a button held.
    pub fn menu_drag(&mut self, inventory: &InventoryState, items: &ItemRegistry, slot: i16) {
        if let Some(layout) = Layout::of(inventory) {
            self.pointer.drag(inventory, items, layout, slot);
        }
    }

    pub fn menu_release(
        &mut self,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
        slot: i16,
        button: i8,
        shift: bool,
    ) -> Vec<ContainerClick> {
        let Some(layout) = Layout::of(inventory) else {
            return Vec::new();
        };
        let ops = self.pointer.release(inventory, layout, slot, button, shift);
        self.click_packets(inventory, items, ops)
    }

    /// A press of a mouse button past left and right over `hover`: pick block
    /// or a bound hotbar or off hand slot, with an empty cursor. With a stack
    /// on the cursor the click is sent when the button goes up.
    pub fn extra_press(
        &mut self,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
        hover: i16,
        input: BoundInput,
        button: i8,
        creative: bool,
    ) -> Option<ContainerClick> {
        // A press of another button ends a double click in the making.
        self.last_press = None;
        self.extra_held = (!inventory.cursor.is_empty()).then_some(button);
        // Outside creative the server ignores a mouse pick, and the real client
        // sends none.
        if self.extra_held.is_some() || input.pick && !creative {
            return None;
        }
        let input = BoundInput {
            swap: input.swap.filter(|_| !input.pick),
            drop: false,
            ..input
        };
        self.menu_key(inventory, items, hover, input, button, false, creative)
    }

    pub fn extra_release(
        &mut self,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
        hover: i16,
        input: BoundInput,
        button: i8,
    ) -> Option<ContainerClick> {
        if self.extra_held.take() != Some(button) || hover == NO_SLOT {
            return None;
        }
        let op = ClickOp {
            slot: hover,
            button,
            mode: if input.pick { MODE_CLONE } else { MODE_PICKUP },
            drag: None,
        };
        self.click_packets(inventory, items, vec![op]).pop()
    }

    /// A hotbar, off hand, pick block or drop input over `hover` (a menu
    /// index, or -1 for no slot). `button` is the mouse button, 0 for a key.
    #[allow(clippy::too_many_arguments)]
    pub fn menu_key(
        &mut self,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
        hover: i16,
        input: BoundInput,
        button: i8,
        ctrl: bool,
        creative: bool,
    ) -> Option<ContainerClick> {
        let layout = Layout::of(inventory);
        let swap = input.swap.and_then(|key| {
            let to = match key {
                SlotKey::Hotbar(column) => column as i8,
                SlotKey::Offhand => OFFHAND_BUTTON,
            };
            self.pointer.key_swap(inventory, hover, to)
        });
        let filled = usize::try_from(hover)
            .ok()
            .and_then(|menu| layout?.slot(inventory, menu))
            .filter(|slot| !slot.is_empty())
            .cloned();
        let op = match swap {
            Some(op) => op,
            None if input.pick && filled.is_some() => ClickOp {
                slot: hover,
                button,
                mode: MODE_CLONE,
                drag: None,
            },
            None if input.drop => self.pointer.key_drop(inventory, layout?, hover, ctrl)?,
            None => return None,
        };
        let cloned = op.mode == MODE_CLONE && creative && inventory.cursor.is_empty();
        let mut packet = self.click_packets(inventory, items, vec![op]).pop()?;
        if let Some(mut stack) = filled.filter(|_| cloned) {
            stack.count = max_stack_size(items, stack.item_id);
            inventory.cursor = stack;
            packet.cursor = hashed_slot(&inventory.cursor, &self.lookups);
        }
        Some(packet)
    }

    /// Takes over the screen the server just opened. Returns false for menus
    /// another screen draws.
    pub fn open(&mut self, inventory: &InventoryState, language: &HashMap<String, String>) -> bool {
        self.close();
        let Some(open) = &inventory.open_container else {
            return false;
        };
        let Some(kind) = MenuKind::from_id(open.kind).filter(|&kind| frame_of(kind).is_some())
        else {
            return false;
        };
        self.open = Some((open.id, kind));
        self.title = flat_text(&open.title, language);
        self.inventory_label = translate(language, "container.inventory", "Inventory");
        self.cost_pattern = translate(language, "container.repair.cost", "Enchantment Cost: %1$s");
        self.too_expensive = translate(language, "container.repair.expensive", "Too Expensive!");
        self.primary_label = translate(language, "block.minecraft.beacon.primary", "Primary Power");
        self.secondary_label = translate(
            language,
            "block.minecraft.beacon.secondary",
            "Secondary Power",
        );
        true
    }

    pub fn close(&mut self) {
        self.open = None;
        self.name.clear();
        self.default_name.clear();
        self.name_focused = false;
        self.anvil_input = None;
        self.stonecutter_input = None;
        self.stonecutter_list.clear();
        self.stonecutter_row = 0;
        self.loom_list.clear();
        self.loom_row = 0;
        self.loom_key = None;
        self.trades = TradeList::default();
        self.lectern_page = None;
        self.lectern_text.clear();
        self.trade_count = 0;
        self.trade_icons.clear();
        self.trade_adjusted.clear();
        self.scrolling = false;
        self.beacon_seen = (0, 0);
        self.beacon_primary = None;
        self.beacon_secondary = None;
    }

    /// Whether this screen shows the open container.
    pub fn is_open(&self, inventory: &InventoryState) -> bool {
        match (self.open, &inventory.open_container) {
            (Some((id, kind)), Some(open)) => id == open.id && kind.id() == open.kind,
            _ => false,
        }
    }

    /// Whether the anvil name field takes the keyboard.
    pub fn typing(&self) -> bool {
        self.name_focused && matches!(self.open, Some((_, MenuKind::Anvil)))
    }

    /// The trade list the server sent for the open villager screen.
    pub fn set_offers(&mut self, inventory: &mut InventoryState, offers: &MerchantOffers) {
        inventory.set_trades(offers);
        self.trades = TradeList::default();
        self.trade_count = inventory.trades.len();
        self.villager_level = offers.villager_level;
        self.villager_xp = offers.villager_xp;
        self.show_progress = offers.show_progress;
    }

    pub fn set_recipes(&mut self, recipes: &DeclareRecipes) {
        self.stonecutter = recipes
            .stonecutter
            .iter()
            .map(|recipe| (recipe.input.clone(), recipe.result.shown_item()))
            .collect();
        self.stonecutter_input = None;
    }

    /// Follows the menu after a content or slot packet: the anvil name field
    /// takes the new item's name (and tells the server), the stonecutter
    /// lists the recipes of its input.
    pub fn sync(
        &mut self,
        inventory: &InventoryState,
        lookups: &RegistryLookups,
        items: &ItemRegistry,
        language: &HashMap<String, String>,
    ) -> Option<ContainerPacket> {
        if !self.is_open(inventory) {
            return None;
        }
        let (_, kind) = self.open?;
        let first = inventory.menu_slot(0).cloned().unwrap_or_default();
        match kind {
            MenuKind::Anvil => {
                if self.anvil_input.as_ref() == Some(&first) {
                    return None;
                }
                self.anvil_input = Some(first.clone());
                if first.is_empty() {
                    self.name.clear();
                    self.default_name.clear();
                    self.name_focused = false;
                    return None;
                }
                self.default_name = item_label(first.item_id, lookups, items, language);
                let name =
                    custom_name(&first, language).unwrap_or_else(|| self.default_name.clone());
                self.name.set(&name);
                self.name_focused = true;
                Some(self.rename())
            }
            MenuKind::Lectern => {
                let page = Self::property(inventory, 0).max(0) as usize;
                let key = (page, first.count as usize);
                if self.lectern_page != Some(key) {
                    self.lectern_page = Some(key);
                    self.lectern_text = book_page_text(&first, page, language);
                }
                None
            }
            MenuKind::Stonecutter => {
                let input = (!first.is_empty()).then_some(first.item_id);
                if input != self.stonecutter_input {
                    self.stonecutter_input = input;
                    self.refresh_stonecutter(lookups);
                }
                None
            }
            MenuKind::Loom => {
                let id = |menu: usize| {
                    inventory
                        .menu_slot(menu)
                        .filter(|slot| !slot.is_empty())
                        .map_or(-1, |slot| slot.item_id)
                };
                let layers = banner_layers(&first);
                let key = (id(0), layers, id(1), id(2));
                if self.loom_key != Some(key) {
                    self.loom_key = Some(key);
                    self.refresh_loom(inventory, lookups);
                }
                None
            }
            _ => None,
        }
    }

    fn rename(&self) -> ContainerPacket {
        let renamed = self.anvil_input.as_ref().is_some_and(|slot| {
            slot.added
                .iter()
                .any(|c| matches!(c, DataComponent::CustomName(_)))
        });
        let name = if !renamed && self.name.text() == self.default_name {
            String::new()
        } else {
            self.name.text().to_owned()
        };
        ContainerPacket::Rename(NameItem { name })
    }

    fn refresh_stonecutter(&mut self, lookups: &RegistryLookups) {
        self.stonecutter_list.clear();
        self.stonecutter_row = 0;
        let Some(input) = self.stonecutter_input else {
            return;
        };
        for (set, shown) in &self.stonecutter {
            let matches = match set {
                HolderSet::Ids(ids) => ids.contains(&input),
                HolderSet::Tag(tag) => lookups.item_in_tag(tag, input),
            };
            if matches && let Some(shown) = shown {
                self.stonecutter_list.push(*shown);
            }
        }
    }

    /// The patterns a banner in the first slot takes with the dye in the second: the patterns
    /// that need no item, or the ones a pattern item in the third slot provides (the loom
    /// menu's own rule; a banner with six layers takes none).
    fn refresh_loom(&mut self, inventory: &InventoryState, lookups: &RegistryLookups) {
        self.loom_list.clear();
        self.loom_row = 0;
        let name = |menu: usize| {
            inventory
                .menu_slot(menu)
                .filter(|slot| !slot.is_empty())
                .and_then(|slot| lookups.item_name(slot.item_id).map(|name| (slot, name)))
        };
        let Some((banner, banner_name)) = name(0) else {
            return;
        };
        let Some((_, dye)) = name(1) else {
            return;
        };
        if !banner_name.ends_with("_banner")
            || !dye.ends_with("_dye")
            || banner_layers(banner) >= MAX_BANNER_LAYERS
        {
            return;
        }
        let tag = match name(2) {
            None => "minecraft:no_item_required".to_string(),
            Some((_, item)) => match item
                .strip_prefix("minecraft:")
                .unwrap_or(item)
                .strip_suffix("_banner_pattern")
            {
                Some(kind) => format!("minecraft:pattern_item/{kind}"),
                None => return,
            },
        };
        if let Some(ids) = lookups.tag(BANNER_PATTERNS, &tag) {
            self.loom_list.extend_from_slice(ids);
        }
    }

    /// The banner pattern ids of the loom's visible cells, first row first.
    pub fn loom_visible(&self) -> impl Iterator<Item = i32> + '_ {
        self.loom_list
            .iter()
            .skip(self.loom_row * LOOM_COLUMNS)
            .take(LOOM_VISIBLE)
            .copied()
    }

    /// The banner pattern id at `index` of the loom's list.
    pub fn loom_pattern(&self, index: usize) -> Option<i32> {
        self.loom_list.get(index).copied()
    }

    /// The recipe book screen of an open furnace, blast furnace or smoker.
    pub fn book_screen(&self) -> Option<crate::v774_recipe_book::Screen> {
        use crate::v774_recipe_book::Screen;
        match self.open?.1 {
            MenuKind::Furnace => Some(Screen::Furnace),
            MenuKind::BlastFurnace => Some(Screen::BlastFurnace),
            MenuKind::Smoker => Some(Screen::Smoker),
            _ => None,
        }
    }

    /// Tells the window whether the recipe book beside it is open.
    pub fn set_book_open(&mut self, open: bool) {
        self.book_open = open;
    }

    /// The screen size the window lays itself out in: narrower than the real one while the
    /// recipe book is open, which pushes the window right.
    fn layout_size(&self, size: (f32, f32)) -> (f32, f32) {
        if self.book_open && self.book_screen().is_some() {
            (crate::v774_hud::layout_width(size.0, true), size.1)
        } else {
            size
        }
    }

    /// Whether the open menu is a smithing table.
    pub fn is_smithing(&self) -> bool {
        matches!(self.open, Some((_, MenuKind::Smithing)))
    }

    /// Whether the open menu is a loom.
    pub fn is_loom(&self) -> bool {
        matches!(self.open, Some((_, MenuKind::Loom)))
    }

    fn max_loom_row(&self) -> usize {
        self.loom_list
            .len()
            .div_ceil(LOOM_COLUMNS)
            .saturating_sub(LOOM_ROWS)
    }

    /// Whether the open menu is a cartography table.
    pub fn is_cartography(&self) -> bool {
        matches!(self.open, Some((_, MenuKind::CartographyTable)))
    }

    /// Sets whether the cartography table shows the map picture (and the error mark).
    pub fn set_map_shown(&mut self, shown: Option<CartographyPreview>) {
        self.map_shown = shown;
    }

    fn frame(&self) -> Option<(MenuKind, Frame)> {
        let (_, kind) = self.open?;
        Some((kind, frame_of(kind)?))
    }

    /// Fills the icon buffers for the next draw; reuses their storage.
    pub fn prepare(
        &mut self,
        inventory: &InventoryState,
        lookups: &RegistryLookups,
        items: &ItemRegistry,
        resolve: IconResolver,
    ) {
        let Some((kind, _)) = self.frame() else {
            return;
        };
        self.icons.clear();
        for menu in 0..kind.total_slots() {
            let icon = match inventory.menu_slot(menu) {
                Some(slot) => slot_icon(slot, lookups, items, &mut *resolve),
                None => SlotIcon::EMPTY,
            };
            self.icons.push(icon);
        }
        match kind {
            MenuKind::Stonecutter => {
                let first = self.stonecutter_row * STONECUTTER_COLUMNS;
                for (index, icon) in self.recipe_icons.iter_mut().enumerate() {
                    *icon = match self.stonecutter_list.get(first + index) {
                        Some(&(item, count)) => {
                            item_icon(item, count, lookups, items, &mut *resolve)
                        }
                        None => SlotIcon::EMPTY,
                    };
                }
            }
            MenuKind::Merchant => {
                self.trade_icons.clear();
                self.trade_adjusted.clear();
                for offer in &inventory.trades {
                    let base = offer.cost_a.count;
                    let demand = ((base as f32 * offer.demand as f32 * offer.price_multiplier)
                        .floor() as i32)
                        .max(0);
                    let adjusted = (base + offer.special_price + demand).clamp(1, 64);
                    self.trade_adjusted
                        .push((adjusted != base).then_some(adjusted));
                    let cost = |cost: &mako_protocol::v774::slot::clientbound::ItemCost,
                                resolve: IconResolver| {
                        item_icon(cost.item_id, cost.count, lookups, items, resolve)
                    };
                    let a = cost(&offer.cost_a, &mut *resolve);
                    let b = match &offer.cost_b {
                        Some(second) => cost(second, &mut *resolve),
                        None => SlotIcon::EMPTY,
                    };
                    let result = slot_icon(&offer.result, lookups, items, &mut *resolve);
                    self.trade_icons.push([a, b, result]);
                }
            }
            MenuKind::Beacon => {
                for (icon, (name, _)) in self.payment_icons.iter_mut().zip(BEACON_PAYMENT) {
                    *icon = match lookups
                        .item_id(name)
                        .map(|id| id as i32)
                        .or_else(|| items.index(name).map(i32::from))
                    {
                        Some(id) => item_icon(id, 1, lookups, items, &mut *resolve),
                        None => SlotIcon::EMPTY,
                    };
                }
            }
            _ => {}
        }
    }

    fn property(inventory: &InventoryState, index: i16) -> i32 {
        inventory
            .open_container
            .as_ref()
            .and_then(|open| open.properties.get(&index))
            .map_or(0, |&value| i32::from(value))
    }

    fn sync_beacon(&mut self, inventory: &InventoryState) {
        let seen = (
            Self::property(inventory, 1) as i16,
            Self::property(inventory, 2) as i16,
        );
        if seen != self.beacon_seen {
            self.beacon_seen = seen;
            self.beacon_primary = (seen.0 > 0).then(|| i32::from(seen.0) - 1);
            self.beacon_secondary = (seen.1 > 0).then(|| i32::from(seen.1) - 1);
        }
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        inventory: &InventoryState,
        textures: &ContainerTextures,
        mouse: (f32, f32),
        carried: SlotIcon,
        player: PlayerView,
    ) {
        let Some((kind, frame)) = self.frame() else {
            return;
        };
        let size = self.layout_size(ui.size());
        self.mouse = mouse;
        self.size = size;
        let (left, top) = origin(&frame, size);
        let local = (mouse.0 - left, mouse.1 - top);
        draw_dim(ui);
        draw_background(ui, textures, kind, &frame, (left, top));
        if kind == MenuKind::Beacon {
            self.sync_beacon(inventory);
        }
        self.draw_widgets(
            ui,
            inventory,
            textures,
            kind,
            &frame,
            (left, top),
            local,
            player,
        );
        let hovered = slot_at(kind, &frame, local);
        for (menu, icon) in self.icons.iter().enumerate() {
            let Some((x, y)) = slot_pos(kind, &frame, menu) else {
                continue;
            };
            let (x, y) = (left + x, top + y);
            let hover = hovered == Some(menu);
            if hover && let Some(src) = textures.sprite(Sprite::HighlightBack) {
                ui.sprite(x - 4.0, y - 4.0, 24.0, 24.0, src, rgb(WHITE));
            }
            draw_item(ui, x, y, *icon);
            if hover {
                match textures.sprite(Sprite::HighlightFront) {
                    Some(src) => ui.sprite(x - 4.0, y - 4.0, 24.0, 24.0, src, rgb(WHITE)),
                    None => ui.rect(x, y, CELL, CELL, rgba(WHITE, 0.5), 0.0),
                }
            }
        }
        self.draw_labels(ui, kind, &frame, (left, top));
        if !carried.is_empty() {
            draw_item(ui, mouse.0 - 8.0, mouse.1 - 8.0, carried);
        }
    }

    /// The villager's experience bar above the payment slots, below the maximum level.
    fn draw_level_bar(
        &self,
        ui: &mut Ui,
        inventory: &InventoryState,
        textures: &ContainerTextures,
        (left, top): (f32, f32),
    ) {
        const FROM: [i32; 5] = [0, 10, 70, 150, 250];
        const WIDTH: f32 = 102.0;
        let level = self.villager_level;
        if !self.show_progress || !(1..5).contains(&level) {
            return;
        }
        let (x, y) = (left + 136.0, top + 16.0);
        if let Some(src) = textures.sprite(Sprite::ExperienceBackground) {
            ui.sprite(x, y, WIDTH, 5.0, src, rgb(WHITE));
        }
        let (low, high) = (FROM[level as usize - 1], FROM[level as usize]);
        if self.villager_xp < low {
            return;
        }
        let per_xp = WIDTH / (high - low) as f32;
        let filled = (per_xp * (self.villager_xp - low) as f32)
            .floor()
            .min(WIDTH);
        if let Some(src) = textures.sprite(Sprite::ExperienceCurrent) {
            ui.sprite(x, y, filled, 5.0, [src[0], src[1], filled, 5.0], rgb(WHITE));
        }
        let future = inventory
            .selected_trade
            .and_then(|index| inventory.trades.get(index))
            .map_or(0, |offer| offer.xp);
        if future > 0 {
            let more = (future as f32 * per_xp).floor().min(WIDTH - filled);
            if let Some(src) = textures.sprite(Sprite::ExperienceResult) {
                ui.sprite(
                    x + filled,
                    y,
                    more,
                    5.0,
                    [src[0] + filled, src[1], more, 5.0],
                    rgb(WHITE),
                );
            }
        }
    }

    fn draw_labels(&self, ui: &mut Ui, kind: MenuKind, frame: &Frame, (left, top): (f32, f32)) {
        match frame.title {
            Title::At(x, y) => label(ui, left + x, top + y, &self.title, TEXT, false),
            Title::Centered(y) => {
                let width = ui.text_width(&self.title, TEXT_SIZE, Weight::Regular);
                let x = ((frame.width - width) / 2.0).floor();
                label(ui, left + x, top + y, &self.title, TEXT, false);
            }
            Title::Hidden => {}
        }
        if kind == MenuKind::Merchant {
            const LEVELS: [&str; 5] = ["Novice", "Apprentice", "Journeyman", "Expert", "Master"];
            let level = LEVELS[(self.villager_level.clamp(1, 5) - 1) as usize];
            let line = format!("{} - {level}", self.title);
            let width = ui.text_width(&line, TEXT_SIZE, Weight::Regular);
            label(
                ui,
                left + 49.0 + 276.0 / 2.0 - width / 2.0,
                top + 6.0,
                &line,
                TEXT,
                false,
            );
            let trades = ui.text_width("Trades", TEXT_SIZE, Weight::Regular);
            label(
                ui,
                left + 53.0 - trades / 2.0,
                top + 6.0,
                "Trades",
                TEXT,
                false,
            );
        }
        if frame.inventory_label {
            let label_x = if kind == MenuKind::Merchant {
                107.0
            } else {
                8.0
            };
            label(
                ui,
                left + label_x,
                top + frame.height - INVENTORY_LABEL_FROM_BOTTOM,
                &self.inventory_label,
                TEXT,
                false,
            );
        }
        if kind == MenuKind::Beacon {
            for (text, x) in [(&self.primary_label, 62.0), (&self.secondary_label, 169.0)] {
                let width = ui.text_width(text, TEXT_SIZE, Weight::Regular);
                label(
                    ui,
                    left + x - (width / 2.0).floor(),
                    top + 10.0,
                    text,
                    0xe0e0e0,
                    true,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_widgets(
        &mut self,
        ui: &mut Ui,
        inventory: &InventoryState,
        textures: &ContainerTextures,
        kind: MenuKind,
        frame: &Frame,
        (left, top): (f32, f32),
        local: (f32, f32),
        player: PlayerView,
    ) {
        let has = |menu: usize| {
            inventory
                .menu_slot(menu)
                .is_some_and(|slot| !slot.is_empty())
        };
        let sprite = |ui: &mut Ui, sprite: Sprite, x: f32, y: f32| {
            if let Some(src) = textures.sprite(sprite) {
                ui.sprite(left + x, top + y, src[2], src[3], src, rgb(WHITE));
            }
        };
        match kind {
            MenuKind::Furnace | MenuKind::BlastFurnace | MenuKind::Smoker => {
                let (lit, burn) = match kind {
                    MenuKind::BlastFurnace => (Sprite::BlastFurnaceLit, Sprite::BlastFurnaceBurn),
                    MenuKind::Smoker => (Sprite::SmokerLit, Sprite::SmokerBurn),
                    _ => (Sprite::FurnaceLit, Sprite::FurnaceBurn),
                };
                // The recipe book button the real furnace screens carry; the book panel is
                // drawn by the recipe book itself.
                sprite(ui, Sprite::BookButton, 20.0, 34.0);
                let (flame, arrow) = furnace_progress(
                    Self::property(inventory, 0),
                    Self::property(inventory, 1),
                    Self::property(inventory, 2),
                    Self::property(inventory, 3),
                );
                if flame > 0
                    && let Some(src) = textures.sprite(lit)
                {
                    let h = flame as f32;
                    let cut = [src[0], src[1] + 14.0 - h, 14.0, h];
                    ui.sprite(left + 56.0, top + 36.0 + 14.0 - h, 14.0, h, cut, rgb(WHITE));
                }
                if arrow > 0
                    && let Some(src) = textures.sprite(burn)
                {
                    let w = arrow as f32;
                    let cut = [src[0], src[1], w, 16.0];
                    ui.sprite(left + 79.0, top + 34.0, w, 16.0, cut, rgb(WHITE));
                }
            }
            MenuKind::CartographyTable => {
                if let Some(preview) = self.map_shown {
                    let picture = textures.sheet(Background::MapPreview);
                    let map = |ui: &mut Ui, x: f32, y: f32, size: f32| {
                        if let Some(src) = picture {
                            ui.sprite(left + x, top + y, size, size, src, rgb(WHITE));
                        }
                    };
                    // Frames and picture sizes (0.45, 0.34 and 0.225 of 128 pixels) measured
                    // on the real client.
                    match preview {
                        CartographyPreview::Zoom => {
                            sprite(ui, Sprite::CartographyScaled, 67.0, 13.0);
                            map(ui, 85.0, 31.0, 28.8);
                        }
                        CartographyPreview::Clone => {
                            sprite(ui, Sprite::CartographyDuplicated, 83.0, 13.0);
                            map(ui, 86.0, 16.0, 43.52);
                            sprite(ui, Sprite::CartographyDuplicated, 67.0, 29.0);
                            map(ui, 70.0, 32.0, 43.52);
                        }
                        CartographyPreview::Plain
                        | CartographyPreview::Lock
                        | CartographyPreview::Refused => {
                            // The frame, then the picture inside it.
                            sprite(ui, Sprite::CartographyMap, 67.0, 13.0);
                            map(ui, 71.0, 17.0, 57.6);
                            if preview == CartographyPreview::Lock {
                                sprite(ui, Sprite::CartographyLocked, 118.0, 60.0);
                            }
                            if preview == CartographyPreview::Refused {
                                sprite(ui, Sprite::CartographyError, 35.0, 31.0);
                            }
                        }
                    }
                }
            }
            MenuKind::BrewingStand => {
                let (fuel, progress, bubbles) =
                    brewing_progress(Self::property(inventory, 0), Self::property(inventory, 1));
                if fuel > 0
                    && let Some(src) = textures.sprite(Sprite::BrewFuel)
                {
                    let w = fuel as f32;
                    ui.sprite(
                        left + 60.0,
                        top + 44.0,
                        w,
                        4.0,
                        [src[0], src[1], w, 4.0],
                        rgb(WHITE),
                    );
                }
                if progress > 0
                    && let Some(src) = textures.sprite(Sprite::BrewProgress)
                {
                    let h = progress as f32;
                    ui.sprite(
                        left + 97.0,
                        top + 16.0,
                        9.0,
                        h,
                        [src[0], src[1], 9.0, h],
                        rgb(WHITE),
                    );
                }
                if bubbles > 0
                    && let Some(src) = textures.sprite(Sprite::BrewBubbles)
                {
                    let h = bubbles as f32;
                    let cut = [src[0], src[1] + 29.0 - h, 12.0, h];
                    ui.sprite(left + 63.0, top + 14.0 + 29.0 - h, 12.0, h, cut, rgb(WHITE));
                }
            }
            MenuKind::Crafter => {
                for menu in 0..9 {
                    if Self::property(inventory, menu as i16) == 1
                        && let Some((x, y)) = slot_pos(kind, frame, menu)
                    {
                        sprite(ui, Sprite::CrafterDisabled, x - 1.0, y - 1.0);
                    }
                }
                let redstone = if Self::property(inventory, 9) == 1 {
                    Sprite::CrafterPowered
                } else {
                    Sprite::CrafterUnpowered
                };
                sprite(ui, redstone, 97.0, 35.0);
            }
            MenuKind::Anvil => {
                let editable = has(0);
                let field = if editable {
                    Sprite::AnvilField
                } else {
                    Sprite::AnvilFieldDisabled
                };
                sprite(ui, field, 59.0, 20.0);
                if editable {
                    let at = (left + 62.0, top + 24.0, NAME_WIDTH, 11.0);
                    self.name
                        .draw(ui, at, 0xffffff, ANVIL_FIELD, self.name_focused);
                }
                if (has(0) || has(1)) && !has(2) {
                    sprite(ui, Sprite::AnvilError, 99.0, 45.0);
                }
                let cost = Self::property(inventory, 0);
                if cost > 0 {
                    let too_expensive = cost >= MAX_ANVIL_COST && !player.creative;
                    let (text, color) = if too_expensive {
                        (Some(self.too_expensive.as_str()), 0xff6060)
                    } else if !has(2) {
                        (None, 0)
                    } else {
                        let afford = player.creative || player.xp_level >= cost;
                        let text = self.anvil_cost.get(cost, &self.cost_pattern);
                        (Some(text), if afford { 0x80ff20 } else { 0xff6060 })
                    };
                    if let Some(text) = text {
                        let width = ui.text_width(text, TEXT_SIZE, Weight::Regular).ceil();
                        let x = 176.0 - 8.0 - width - 2.0;
                        ui.rect(
                            left + x - 2.0,
                            top + 67.0,
                            176.0 - 8.0 - (x - 2.0),
                            12.0,
                            rgba(0, 0.31),
                            0.0,
                        );
                        label(ui, left + x, top + 69.0, text, color, true);
                    }
                }
            }
            MenuKind::Grindstone => {
                if (has(0) || has(1)) && !has(2) {
                    sprite(ui, Sprite::GrindstoneError, 92.0, 31.0);
                }
            }
            MenuKind::Smithing => {
                if has(0) && has(1) && has(2) && !has(3) {
                    sprite(ui, Sprite::SmithingError, 65.0, 46.0);
                }
                // The stand wearing the result, as `v774_gui_stand` draws it.
                if let Some(src) = textures.sheet(Background::SmithingStand) {
                    ui.sprite(
                        left + 112.0,
                        top + 8.0,
                        crate::v774_gui_stand::WIDTH as f32,
                        crate::v774_gui_stand::HEIGHT as f32,
                        src,
                        rgb(WHITE),
                    );
                }
            }
            MenuKind::Loom => {
                // The empty slots show what goes in them.
                for (menu, ghost, x, y) in [
                    (0, Sprite::EmptyBanner, 13.0, 26.0),
                    (1, Sprite::EmptyDye, 33.0, 26.0),
                    (2, Sprite::EmptyBannerPattern, 23.0, 45.0),
                ] {
                    if !has(menu) {
                        sprite(ui, ghost, x, y);
                    }
                }
                // No pattern is chosen until the server says so (it sends -1 at the start).
                let selected = inventory
                    .open_container
                    .as_ref()
                    .and_then(|open| open.properties.get(&0))
                    .map_or(-1, |&value| i32::from(value));
                let flags = textures.sheet(Background::LoomFlags);
                let first = self.loom_row * LOOM_COLUMNS;
                for index in 0..LOOM_VISIBLE {
                    let pattern = first + index;
                    if pattern >= self.loom_list.len() {
                        break;
                    }
                    let (x, y) = loom_cell(index);
                    let cell = if selected == pattern as i32 {
                        Sprite::LoomPatternSelected
                    } else if inside(local, x, y, 14.0, 14.0) {
                        Sprite::LoomPatternHighlighted
                    } else {
                        Sprite::LoomPattern
                    };
                    sprite(ui, cell, x, y);
                    // The pattern on a gray banner, the 20 x 40 flag at a quarter size.
                    if let Some([u, v, ..]) = flags {
                        let src = [u + index as f32 * 20.0, v, 20.0, 40.0];
                        ui.sprite(left + x + 4.0, top + y + 2.0, 5.0, 10.0, src, rgb(WHITE));
                    }
                }
                let scrollable = self.loom_list.len() > LOOM_VISIBLE;
                let offset = if self.max_loom_row() == 0 {
                    0.0
                } else {
                    (LOOM_TRACK * self.loom_row as f32 / self.max_loom_row() as f32).floor()
                };
                let scroller = if scrollable {
                    Sprite::LoomScroller
                } else {
                    Sprite::LoomScrollerDisabled
                };
                sprite(ui, scroller, 119.0, 13.0 + offset);
                // The banner the result slot holds, front on.
                if inventory.menu_slot(3).is_some_and(|slot| !slot.is_empty())
                    && let Some([u, v, ..]) = flags
                {
                    let src = [u + LOOM_VISIBLE as f32 * 20.0, v, 20.0, 40.0];
                    ui.sprite(left + 141.0, top + 8.0, 20.0, 40.0, src, rgb(0xf0f0f0));
                }
            }
            MenuKind::Enchantment => {
                let lapis = inventory.menu_slot(1).map_or(0, |slot| slot.count);
                draw_enchant_book(ui, textures, left, top);
                for row in 0..3 {
                    let cost = Self::property(inventory, row as i16);
                    let (x, y) = (60.0, 14.0 + 19.0 * row as f32);
                    if cost <= 0 {
                        sprite(ui, Sprite::EnchantSlotDisabled, x, y);
                        continue;
                    }
                    let usable = enchant_usable(cost, row, lapis, player);
                    let hovered = inside(local, x, y, 108.0, 19.0);
                    let (slot, level, color) = match (usable, hovered) {
                        (false, _) => (
                            Sprite::EnchantSlotDisabled,
                            [
                                Sprite::Level1Disabled,
                                Sprite::Level2Disabled,
                                Sprite::Level3Disabled,
                            ][row],
                            0x407f10,
                        ),
                        (true, true) => (
                            Sprite::EnchantSlotHighlighted,
                            [Sprite::Level1, Sprite::Level2, Sprite::Level3][row],
                            0x80ff20,
                        ),
                        (true, false) => (
                            Sprite::EnchantSlot,
                            [Sprite::Level1, Sprite::Level2, Sprite::Level3][row],
                            0x80ff20,
                        ),
                    };
                    sprite(ui, slot, x, y);
                    sprite(ui, level, x + 1.0, y + 1.0);
                    let seed = Self::property(inventory, 3);
                    let names = &mut self.enchant_names;
                    if names.seed != Some(seed) {
                        textures.galactic_phrases(seed, &mut names.text);
                        names.seed = Some(seed);
                    }
                    let galactic = match (usable, hovered) {
                        (false, _) => GALACTIC_DISABLED,
                        (true, false) => GALACTIC_COLOR,
                        (true, true) => GALACTIC_HOVERED,
                    };
                    textures.galactic_text(
                        ui,
                        left + x + 20.0,
                        top + y + 2.0,
                        &self.enchant_names.text[row],
                        galactic,
                    );
                    let text = self.enchant_costs[row].get(cost, "");
                    let width = ui.text_width(text, TEXT_SIZE, Weight::Regular).ceil();
                    label(
                        ui,
                        left + x + 20.0 + 86.0 - width,
                        top + y + 9.0,
                        text,
                        color,
                        true,
                    );
                }
            }
            MenuKind::Lectern => {
                let page = Self::property(inventory, 0).max(0) as usize;
                let pages = inventory.menu_slot(0).map_or(0, lectern_ui::page_count);
                let mut y = 30.0;
                for line in wrap_words(&self.lectern_text, 24) {
                    ui.text(
                        left + 36.0,
                        top + y,
                        line,
                        8.0,
                        Weight::Regular,
                        rgb(0x202020),
                    );
                    y += 9.0;
                }
                let hovered = |x: f32, y: f32, w: f32, h: f32| inside(local, x, y, w, h);
                let page_button = |ui: &mut Ui, plain: Sprite, lit: Sprite, x: f32| {
                    let y = 159.0 - LECTERN_TOP;
                    let shown = if hovered(x, y, 23.0, 13.0) {
                        lit
                    } else {
                        plain
                    };
                    sprite(ui, shown, x, y);
                };
                if page > 0 {
                    page_button(
                        ui,
                        Sprite::PageBackward,
                        Sprite::PageBackwardHighlighted,
                        43.0,
                    );
                }
                if page + 1 < pages {
                    page_button(
                        ui,
                        Sprite::PageForward,
                        Sprite::PageForwardHighlighted,
                        116.0,
                    );
                }
                for (label, x) in [("Done", -4.0), ("Take Book", 98.0)] {
                    let y = 196.0 - LECTERN_TOP;
                    let lit = hovered(x, y, 98.0, 20.0);
                    let plain = if lit {
                        Sprite::WidgetButtonHighlighted
                    } else {
                        Sprite::WidgetButton
                    };
                    if let Some(src) = textures.sprite(plain) {
                        draw_button(ui, src, left + x, top + y, 98.0);
                    }
                    let width = ui.text_width(label, TEXT_SIZE, Weight::Regular);
                    ui.text(
                        left + x + (98.0 - width) / 2.0,
                        top + y + 5.0,
                        label,
                        TEXT_SIZE,
                        Weight::Regular,
                        rgb(WHITE),
                    );
                }
                if pages > 0 {
                    let indicator = format!("Page {} of {pages}", page + 1);
                    let width = ui.text_width(&indicator, TEXT_SIZE, Weight::Regular);
                    ui.text(
                        left + 192.0 - 44.0 - width,
                        top + 16.0,
                        &indicator,
                        TEXT_SIZE,
                        Weight::Regular,
                        rgb(0x000000),
                    );
                }
            }
            MenuKind::Merchant => {
                for row in 0..VISIBLE {
                    let index = self.trades.first + row;
                    let Some(icons) = self.trade_icons.get(index) else {
                        break;
                    };
                    let row_y = BUTTON_Y + row as f32 * BUTTON_HEIGHT;
                    let y = row_y + 2.0;
                    let face = if inside(local, 5.0, row_y, 88.0, BUTTON_HEIGHT) {
                        Sprite::WidgetButtonHighlighted
                    } else {
                        Sprite::WidgetButton
                    };
                    if let Some(src) = textures.sprite(face) {
                        draw_button(ui, src, left + 5.0, top + row_y + 1.0, 88.0);
                    }
                    draw_item(ui, left + 10.0, top + y, icons[0]);
                    if let Some(Some(adjusted)) = self.trade_adjusted.get(index) {
                        // A discount or a price rise: the old count struck through, the new one
                        // beside it.
                        sprite(ui, Sprite::DiscountStrikethrough, 17.0, y + 12.0);
                        draw_count(ui, left + 24.0, top + y, *adjusted);
                    }
                    draw_item(ui, left + 40.0, top + y, icons[1]);
                    let out_of_stock = inventory
                        .trades
                        .get(index)
                        .is_some_and(|offer| offer.out_of_stock || offer.uses >= offer.max_uses);
                    let arrow = if out_of_stock {
                        Sprite::TradeArrowOutOfStock
                    } else {
                        Sprite::TradeArrow
                    };
                    sprite(ui, arrow, 60.0, y + 3.0);
                    draw_item(ui, left + 73.0, top + y, icons[2]);
                }
                let scroller = if self.trade_count > VISIBLE {
                    Sprite::VillagerScroller
                } else {
                    Sprite::VillagerScrollerDisabled
                };
                let span = TradeList::max_first(self.trade_count).max(1) as f32;
                let offset = (113.0 * self.trades.first as f32 / span).floor();
                sprite(ui, scroller, 94.0, 18.0 + offset);
                let selected_out = inventory
                    .selected_trade
                    .and_then(|index| inventory.trades.get(index))
                    .is_some_and(|offer| offer.out_of_stock || offer.uses >= offer.max_uses);
                if selected_out {
                    sprite(ui, Sprite::OutOfStock, 182.0, 35.0);
                }
                self.draw_level_bar(ui, inventory, textures, (left, top));
            }
            MenuKind::Stonecutter => {
                let selected = Self::property(inventory, 0);
                let first = self.stonecutter_row * STONECUTTER_COLUMNS;
                for (index, icon) in self.recipe_icons.iter().enumerate() {
                    let recipe = first + index;
                    if recipe >= self.stonecutter_list.len() {
                        break;
                    }
                    let (x, y) = stonecutter_cell(index);
                    let cell = if selected == recipe as i32 {
                        Sprite::RecipeSelected
                    } else if inside(local, x, y, 16.0, 18.0) {
                        Sprite::RecipeHighlighted
                    } else {
                        Sprite::Recipe
                    };
                    sprite(ui, cell, x, y);
                    draw_item(ui, left + x, top + y + 1.0, *icon);
                }
                let scrollable = self.stonecutter_list.len() > STONECUTTER_VISIBLE;
                let offset = (STONECUTTER_TRACK * self.scroll_fraction()).floor();
                let scroller = if scrollable {
                    Sprite::StonecutterScroller
                } else {
                    Sprite::StonecutterScrollerDisabled
                };
                sprite(ui, scroller, 119.0, 15.0 + offset);
            }
            MenuKind::Beacon => {
                for (icon, (_, x)) in self.payment_icons.iter().zip(BEACON_PAYMENT) {
                    draw_item(ui, left + x, top + 109.0, *icon);
                }
                let levels = Self::property(inventory, 0);
                for button in beacon_buttons() {
                    let state = self.beacon_state(button, levels, has(0), textures);
                    let (x, y) = button.pos();
                    let hovered = inside(local, x, y, 22.0, 22.0);
                    let background = if !state.active {
                        Sprite::BeaconButtonDisabled
                    } else if state.selected {
                        Sprite::BeaconButtonSelected
                    } else if hovered {
                        Sprite::BeaconButtonHighlighted
                    } else {
                        Sprite::BeaconButton
                    };
                    sprite(ui, background, x, y);
                    match button {
                        BeaconButton::Confirm => {
                            sprite(ui, Sprite::BeaconConfirm, x + 2.0, y + 2.0)
                        }
                        BeaconButton::Cancel => sprite(ui, Sprite::BeaconCancel, x + 2.0, y + 2.0),
                        _ => {
                            if let Some(icon) = state.icon {
                                ui.sprite(
                                    left + x + 2.0,
                                    top + y + 2.0,
                                    18.0,
                                    18.0,
                                    effect_src(icon),
                                    rgb(WHITE),
                                );
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn scroll_fraction(&self) -> f32 {
        let max = self.max_stonecutter_row();
        if max == 0 {
            0.0
        } else {
            self.stonecutter_row as f32 / max as f32
        }
    }

    fn max_stonecutter_row(&self) -> usize {
        self.stonecutter_list
            .len()
            .div_ceil(STONECUTTER_COLUMNS)
            .saturating_sub(STONECUTTER_ROWS)
    }

    fn effect_id(&self, textures: &ContainerTextures, effect: usize) -> Option<i32> {
        textures.beacon_effects.get(effect).copied().flatten()
    }

    fn beacon_state(
        &self,
        button: BeaconButton,
        levels: i32,
        paid: bool,
        textures: &ContainerTextures,
    ) -> ButtonState {
        let icon_of = |id: Option<i32>| {
            let id = id?;
            let effect =
                (0..BEACON_EFFECTS.len()).find(|&e| self.effect_id(textures, e) == Some(id))?;
            effect_icon(BEACON_EFFECTS[effect]).map(|(slot, _)| slot)
        };
        match button {
            BeaconButton::Primary { tier, effect } => {
                let id = self.effect_id(textures, effect);
                ButtonState {
                    active: levels > tier as i32 && id.is_some(),
                    selected: id.is_some() && self.beacon_primary == id,
                    icon: icon_of(id),
                }
            }
            BeaconButton::Regeneration => {
                let id = self.effect_id(textures, REGENERATION);
                ButtonState {
                    active: levels >= 4 && self.beacon_primary.is_some() && id.is_some(),
                    selected: id.is_some() && self.beacon_secondary == id,
                    icon: icon_of(id),
                }
            }
            BeaconButton::Upgrade => ButtonState {
                active: levels >= 4 && self.beacon_primary.is_some(),
                selected: self.beacon_primary.is_some()
                    && self.beacon_secondary == self.beacon_primary,
                icon: icon_of(self.beacon_primary),
            },
            BeaconButton::Confirm => ButtonState {
                active: paid && self.beacon_primary.is_some(),
                selected: false,
                icon: None,
            },
            BeaconButton::Cancel => ButtonState {
                active: true,
                selected: false,
                icon: None,
            },
        }
    }

    /// A mouse press. Returns the packets to send; a `Close` packet means the
    /// screen ends.
    #[allow(clippy::too_many_arguments)]
    pub fn press(
        &mut self,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
        textures: &ContainerTextures,
        point: (f32, f32),
        size: (f32, f32),
        button: i8,
        shift: bool,
        player: PlayerView,
    ) -> Vec<ContainerPacket> {
        let mut out = Vec::new();
        let Some((kind, frame)) = self.frame() else {
            return out;
        };
        self.mouse = point;
        let size = self.layout_size(size);
        self.size = size;
        let (left, top) = origin(&frame, size);
        let local = (point.0 - left, point.1 - top);
        let container_id = self.open.map_or(0, |(id, _)| id);
        if kind == MenuKind::Anvil {
            self.name_focused = inside(local, 59.0, 20.0, 110.0, 16.0)
                && inventory.menu_slot(0).is_some_and(|slot| !slot.is_empty());
        }
        if button == 0 && self.press_widget(inventory, textures, kind, local, player, &mut out) {
            return out;
        }
        let outside = !inside(local, 0.0, 0.0, frame.width, frame.height);
        let slot = match slot_at(kind, &frame, local) {
            Some(menu) => menu as i16,
            None if outside => OUTSIDE,
            None => return out,
        };
        if kind == MenuKind::Crafter
            && (0..9).contains(&slot)
            && inventory
                .menu_slot(slot as usize)
                .is_some_and(Slot::is_empty)
        {
            let disabled = Self::property(inventory, slot) == 1;
            if disabled || inventory.cursor.is_empty() {
                if let Some(open) = &mut inventory.open_container {
                    open.properties.insert(slot, i16::from(!disabled));
                }
                out.push(ContainerPacket::SlotState(ContainerSlotStateChanged {
                    slot_id: i32::from(slot),
                    container_id,
                    state: disabled,
                }));
                return out;
            }
        }
        out.extend(
            self.menu_press(inventory, items, slot, button, shift)
                .into_iter()
                .map(ContainerPacket::Click),
        );
        out
    }

    fn press_widget(
        &mut self,
        inventory: &mut InventoryState,
        textures: &ContainerTextures,
        kind: MenuKind,
        local: (f32, f32),
        player: PlayerView,
        out: &mut Vec<ContainerPacket>,
    ) -> bool {
        let container_id = self.open.map_or(0, |(id, _)| id);
        match kind {
            MenuKind::Enchantment => {
                let lapis = inventory.menu_slot(1).map_or(0, |slot| slot.count);
                for row in 0..3 {
                    let cost = Self::property(inventory, row as i16);
                    if inside(local, 60.0, 14.0 + 19.0 * row as f32, 108.0, 19.0) {
                        if cost > 0 && enchant_usable(cost, row, lapis, player) {
                            out.push(ContainerPacket::Button(ContainerButtonClick {
                                container_id,
                                button: row as i8,
                            }));
                        }
                        return true;
                    }
                }
                false
            }
            MenuKind::Lectern => {
                let point = (local.0 - 96.0, local.1 + LECTERN_TOP);
                let page = Self::property(inventory, 0).max(0) as usize;
                let pages = inventory.menu_slot(0).map_or(0, lectern_ui::page_count);
                if inside(point, -100.0, 196.0, 98.0, 20.0) {
                    out.push(ContainerPacket::Close(CloseContainer { container_id }));
                    return true;
                }
                if let Some(button) = lectern_ui::press(point, page, pages, true) {
                    out.push(ContainerPacket::Button(ContainerButtonClick {
                        container_id,
                        button: button as i8,
                    }));
                    return true;
                }
                false
            }
            MenuKind::Merchant => {
                if let Some(index) = self.trades.press(inventory, local) {
                    out.push(ContainerPacket::SelectTrade(SelectTrade {
                        slot: index as i32,
                    }));
                    return true;
                }
                false
            }
            MenuKind::Stonecutter => {
                if self.stonecutter_list.len() > STONECUTTER_VISIBLE
                    && inside(local, 119.0, 15.0, 12.0, 54.0)
                {
                    self.scrolling = true;
                    self.drag_scroller(local.1);
                    return true;
                }
                let first = self.stonecutter_row * STONECUTTER_COLUMNS;
                for index in 0..STONECUTTER_VISIBLE {
                    let (x, y) = stonecutter_cell(index);
                    let recipe = first + index;
                    if recipe < self.stonecutter_list.len() && inside(local, x, y, 16.0, 18.0) {
                        if let Some(open) = &mut inventory.open_container {
                            open.properties.insert(0, recipe as i16);
                        }
                        out.push(ContainerPacket::Button(ContainerButtonClick {
                            container_id,
                            button: recipe as i8,
                        }));
                        return true;
                    }
                }
                false
            }
            MenuKind::Loom => {
                if self.loom_list.len() > LOOM_VISIBLE && inside(local, 119.0, 13.0, 12.0, 56.0) {
                    self.scrolling = true;
                    self.drag_scroller(local.1);
                    return true;
                }
                let first = self.loom_row * LOOM_COLUMNS;
                for index in 0..LOOM_VISIBLE {
                    let (x, y) = loom_cell(index);
                    let pattern = first + index;
                    if pattern < self.loom_list.len() && inside(local, x, y, 14.0, 14.0) {
                        if let Some(open) = &mut inventory.open_container {
                            open.properties.insert(0, pattern as i16);
                        }
                        out.push(ContainerPacket::Button(ContainerButtonClick {
                            container_id,
                            button: pattern as i8,
                        }));
                        return true;
                    }
                }
                false
            }
            MenuKind::Beacon => {
                self.sync_beacon(inventory);
                let levels = Self::property(inventory, 0);
                let paid = inventory.menu_slot(0).is_some_and(|slot| !slot.is_empty());
                for button in beacon_buttons() {
                    let (x, y) = button.pos();
                    if !inside(local, x, y, 22.0, 22.0) {
                        continue;
                    }
                    if !self.beacon_state(button, levels, paid, textures).active {
                        return true;
                    }
                    match button {
                        BeaconButton::Primary { effect, .. } => {
                            self.beacon_primary = self.effect_id(textures, effect);
                        }
                        BeaconButton::Regeneration => {
                            self.beacon_secondary = self.effect_id(textures, REGENERATION);
                        }
                        BeaconButton::Upgrade => self.beacon_secondary = self.beacon_primary,
                        BeaconButton::Confirm => {
                            out.push(ContainerPacket::Beacon(SetBeaconEffect {
                                primary: self.beacon_primary,
                                secondary: self.beacon_secondary,
                            }));
                            out.push(ContainerPacket::Close(CloseContainer { container_id }));
                        }
                        BeaconButton::Cancel => {
                            out.push(ContainerPacket::Close(CloseContainer { container_id }));
                        }
                    }
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn drag_scroller(&mut self, y: f32) {
        if self.is_loom() {
            let fraction = ((y - 13.0 - 7.5) / LOOM_TRACK).clamp(0.0, 1.0);
            self.loom_row = (fraction * self.max_loom_row() as f32).round() as usize;
            return;
        }
        let fraction = ((y - 14.0 - 7.5) / (54.0 - 15.0)).clamp(0.0, 1.0);
        self.stonecutter_row = (fraction * self.max_stonecutter_row() as f32).round() as usize;
    }

    pub fn drag(&mut self, point: (f32, f32), size: (f32, f32)) {
        self.mouse = point;
        let size = self.layout_size(size);
        self.size = size;
        if !self.scrolling {
            return;
        }
        if let Some((_, frame)) = self.frame() {
            let (_, top) = origin(&frame, size);
            self.drag_scroller(point.1 - top);
        }
    }

    pub fn release(&mut self) {
        self.scrolling = false;
    }

    /// The slot under the pointer, `OUTSIDE` beside the panel, `NO_SLOT` on bare panel.
    pub fn pointer_slot(&self) -> i16 {
        let Some((kind, frame)) = self.frame() else {
            return NO_SLOT;
        };
        let (left, top) = origin(&frame, self.size);
        let local = (self.mouse.0 - left, self.mouse.1 - top);
        match slot_at(kind, &frame, local) {
            Some(menu) => menu as i16,
            None if !inside(local, 0.0, 0.0, frame.width, frame.height) => OUTSIDE,
            None => NO_SLOT,
        }
    }

    /// The pointer moved with a button held: adds the slot under it to a drag.
    pub fn drag_over(&mut self, inventory: &InventoryState, items: &ItemRegistry) {
        let slot = self.pointer_slot();
        self.menu_drag(inventory, items, slot);
    }

    /// A button was released over the screen: finishes a drag or a held click.
    pub fn release_click(
        &mut self,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
        button: i8,
        shift: bool,
    ) -> Vec<ContainerPacket> {
        self.scrolling = false;
        let slot = self.pointer_slot();
        self.menu_release(inventory, items, slot, button, shift)
            .into_iter()
            .map(ContainerPacket::Click)
            .collect()
    }

    pub fn scroll(&mut self, notches: i32) {
        if matches!(self.open, Some((_, MenuKind::Merchant))) {
            self.trades.scroll(f64::from(notches), self.trade_count);
            return;
        }
        if self.is_loom() {
            let row = self.loom_row as i32 - notches;
            self.loom_row = row.clamp(0, self.max_loom_row() as i32) as usize;
            return;
        }
        if !matches!(self.open, Some((_, MenuKind::Stonecutter))) {
            return;
        }
        let row = self.stonecutter_row as i32 - notches;
        self.stonecutter_row = row.clamp(0, self.max_stonecutter_row() as i32) as usize;
    }

    /// The offer row of an open enchanting table the mouse is on, with what its hover tooltip
    /// is made of; `None` for an empty row or anywhere else.
    pub fn enchant_offer(&self, inventory: &InventoryState) -> Option<EnchantOffer> {
        let (kind, frame) = self.frame()?;
        if kind != MenuKind::Enchantment {
            return None;
        }
        let (left, top) = origin(&frame, self.size);
        let (x, y) = (self.mouse.0 - left, self.mouse.1 - top);
        let row =
            (0..3usize).find(|&row| inside((x, y), 60.0, 14.0 + 19.0 * row as f32, 108.0, 19.0))?;
        let cost = Self::property(inventory, row as i16);
        (cost > 0).then(|| EnchantOffer {
            row,
            cost,
            clue: Self::property(inventory, 4 + row as i16),
            clue_level: Self::property(inventory, 7 + row as i16),
            lapis: inventory.menu_slot(1).map_or(0, |slot| slot.count),
        })
    }

    pub fn hovered(&self) -> Option<i16> {
        let (kind, frame) = self.frame()?;
        let (left, top) = origin(&frame, self.size);
        slot_at(kind, &frame, (self.mouse.0 - left, self.mouse.1 - top)).map(|menu| menu as i16)
    }

    /// A key press while the screen is open. Returns `None` when the key is
    /// not the screen's (the inventory key then closes it).
    #[allow(clippy::too_many_arguments)]
    pub fn key(
        &mut self,
        inventory: &mut InventoryState,
        items: &ItemRegistry,
        code: KeyCode,
        text: Option<&str>,
        input: BoundInput,
        mods: Mods,
        creative: bool,
    ) -> Option<Vec<ContainerPacket>> {
        if self.typing() {
            if matches!(code, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Tab) {
                self.name_focused = false;
                return Some(Vec::new());
            }
            if !self.name.key(code, text, mods) {
                return Some(Vec::new());
            }
            return Some(vec![self.rename()]);
        }
        let slot = self.hovered()?;
        self.menu_key(inventory, items, slot, input, 0, mods.ctrl, creative)
            .map(|click| vec![ContainerPacket::Click(click)])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BeaconButton {
    Primary { tier: usize, effect: usize },
    Regeneration,
    Upgrade,
    Confirm,
    Cancel,
}

impl BeaconButton {
    fn pos(self) -> (f32, f32) {
        match self {
            Self::Primary { tier, effect } => {
                let row = BEACON_TIERS[tier];
                let index = row.iter().position(|&e| e == effect).unwrap_or(0);
                (
                    76.0 + index as f32 * 24.0 - row.len() as f32 * 12.0,
                    22.0 + tier as f32 * 25.0,
                )
            }
            Self::Regeneration => (167.0 - 24.0, 47.0),
            Self::Upgrade => (167.0, 47.0),
            Self::Confirm => (164.0, 107.0),
            Self::Cancel => (190.0, 107.0),
        }
    }
}

struct ButtonState {
    active: bool,
    selected: bool,
    icon: Option<u16>,
}

fn beacon_buttons() -> impl Iterator<Item = BeaconButton> {
    BEACON_TIERS
        .iter()
        .enumerate()
        .flat_map(|(tier, row)| {
            row.iter()
                .map(move |&effect| BeaconButton::Primary { tier, effect })
        })
        .chain([
            BeaconButton::Regeneration,
            BeaconButton::Upgrade,
            BeaconButton::Confirm,
            BeaconButton::Cancel,
        ])
}

fn loom_cell(index: usize) -> (f32, f32) {
    (
        60.0 + (index % LOOM_COLUMNS) as f32 * 14.0,
        13.0 + (index / LOOM_COLUMNS) as f32 * 14.0,
    )
}

/// How many pattern layers a banner stack carries.
fn banner_layers(slot: &Slot) -> usize {
    slot.added
        .iter()
        .find_map(|component| match component {
            DataComponent::BannerPatterns(layers) => Some(layers.len()),
            _ => None,
        })
        .unwrap_or(0)
}

fn stonecutter_cell(index: usize) -> (f32, f32) {
    (
        52.0 + (index % STONECUTTER_COLUMNS) as f32 * 16.0,
        14.0 + (index / STONECUTTER_COLUMNS) as f32 * 18.0,
    )
}

fn enchant_usable(cost: i32, row: usize, lapis: i32, player: PlayerView) -> bool {
    player.creative || (lapis > row as i32 && player.xp_level >= cost)
}

/// The flame height (0 to 14) and arrow width (0 to 24) from the furnace
/// properties: fuel left, fuel total, cook progress, cook total.
fn furnace_progress(lit: i32, lit_total: i32, cook: i32, cook_total: i32) -> (u32, u32) {
    let flame = if lit > 0 {
        let total = if lit_total == 0 { 200 } else { lit_total };
        let fraction = (lit as f32 / total as f32).clamp(0.0, 1.0);
        (fraction * 13.0).ceil() as u32 + 1
    } else {
        0
    };
    let arrow = if cook != 0 && cook_total != 0 {
        ((cook as f32 / cook_total as f32).clamp(0.0, 1.0) * 24.0).ceil() as u32
    } else {
        0
    };
    (flame, arrow)
}

/// The fuel bar width, brew arrow height and bubble height of a brewing
/// stand from its brew time (counting down from 400) and fuel (0 to 20).
fn brewing_progress(brew_time: i32, fuel: i32) -> (u32, u32, u32) {
    let fuel = ((18 * fuel + 20 - 1) / 20).clamp(0, 18) as u32;
    if brew_time <= 0 {
        return (fuel, 0, 0);
    }
    let progress = (28.0 * (1.0 - brew_time as f32 / 400.0)) as i32;
    let bubbles = BUBBLES[(brew_time / 2 % 7) as usize];
    (fuel, progress.clamp(0, 28) as u32, bubbles)
}

fn click(
    inventory: &mut InventoryState,
    items: &ItemRegistry,
    slot: i16,
    button: i8,
    mode: i32,
) -> ContainerClick {
    let (container_id, state_id) = inventory
        .open_container
        .as_ref()
        .map_or((0, 0), |open| (open.id, open.state_id));
    let changed = match mode {
        MODE_PICKUP => inventory.container_click(slot, button, items),
        MODE_QUICK_MOVE => inventory.container_quick_move(slot, items),
        _ => None,
    }
    .unwrap_or_default();
    let changed_slots = changed
        .into_iter()
        .map(|menu| {
            let item = usize::try_from(menu)
                .ok()
                .and_then(|index| inventory.menu_slot(index))
                .and_then(hashed);
            (menu, item)
        })
        .collect();
    ContainerClick {
        container_id,
        state_id,
        slot,
        button,
        mode,
        changed_slots,
        cursor: hashed(&inventory.cursor),
    }
}

/// A button of any width from the 200 wide `widget/button` sprite: its left and right ends.
pub fn draw_button(ui: &mut Ui, src: [f32; 4], x: f32, y: f32, width: f32) {
    let half = (width / 2.0).floor();
    let rest = width - half;
    ui.sprite(x, y, half, 20.0, [src[0], src[1], half, 20.0], rgb(WHITE));
    ui.sprite(
        x + half,
        y,
        rest,
        20.0,
        [src[0] + 200.0 - rest, src[1], rest, 20.0],
        rgb(WHITE),
    );
}

/// The shade the world is dimmed with behind every container screen.
pub fn draw_dim(ui: &mut Ui) {
    let size = ui.size();
    ui.gradient_rect(
        (0.0, 0.0, size.0, size.1),
        (rgba(0x101010, 0.753), rgba(0x101010, 0.816)),
        0.0,
    );
}

fn draw_background(
    ui: &mut Ui,
    textures: &ContainerTextures,
    kind: MenuKind,
    frame: &Frame,
    (left, top): (f32, f32),
) {
    let Some([u, v, _, _]) = textures.sheet(frame.background) else {
        ui.rect(
            left,
            top,
            frame.width,
            frame.height,
            rgba(0xc6c6c6, 1.0),
            4.0,
        );
        return;
    };
    if let MenuKind::Generic { rows } = kind {
        let top_height = f32::from(rows) * 18.0 + 17.0;
        ui.sprite(
            left,
            top,
            frame.width,
            top_height,
            [u, v, frame.width, top_height],
            rgb(WHITE),
        );
        ui.sprite(
            left,
            top + top_height,
            frame.width,
            96.0,
            [u, v + 126.0, frame.width, 96.0],
            rgb(WHITE),
        );
        return;
    }
    ui.sprite(
        left,
        top,
        frame.width,
        frame.height,
        [u, v, frame.width, frame.height],
        rgb(WHITE),
    );
}

/// Writes `value` into `buf` without allocating.
fn digits(value: i32, buf: &mut [u8; 12]) -> &str {
    let mut n = value.unsigned_abs();
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if value < 0 {
        i -= 1;
        buf[i] = b'-';
    }
    std::str::from_utf8(&buf[i..]).unwrap_or("")
}

pub fn draw_item(ui: &mut Ui, x: f32, y: f32, icon: SlotIcon) {
    if icon.is_empty() {
        return;
    }
    match icon.slot {
        Some(slot) => {
            ui.icon(x, y, CELL, CELL, slot, rgb(WHITE));
            if icon.glint {
                ui.glint_icon(x, y, CELL, CELL, slot, crate::v774_hud::ITEM_GLINT_STRENGTH);
            }
        }
        None => ui.rect(x, y, CELL, CELL, rgb(icon.rgb), 0.0),
    }
    crate::v774_hud::item_bars::draw(ui, x, y, &icon);
    draw_count(ui, x, y, icon.count);
}

/// The stack size in the corner of a slot at `x`, `y`.
fn draw_count(ui: &mut Ui, x: f32, y: f32, count: i32) {
    if count > 1 {
        let mut buf = [0u8; 12];
        let text = digits(count, &mut buf);
        let advance = ui.text_width(text, TEXT_SIZE, Weight::Regular);
        let top = y + COUNT_CENTER_Y - ui.cap_middle(0.0, TEXT_SIZE, Weight::Regular);
        let left = x + COUNT_RIGHT - advance;
        for (offset, color) in [(1.0, COUNT_SHADOW), (0.0, WHITE)] {
            ui.text(
                left + offset,
                top + offset,
                text,
                TEXT_SIZE,
                Weight::Regular,
                rgb(color),
            );
        }
    }
}

/// Width in GUI pixels the galactic name of an enchantment offer wraps at.
const GALACTIC_WIDTH: u32 = 86;
const GALACTIC_SPACE: u32 = 4;
const GALACTIC_WORDS: [&str; 62] = [
    "the",
    "elder",
    "scrolls",
    "klaatu",
    "berata",
    "niktu",
    "xyzzy",
    "bless",
    "curse",
    "light",
    "darkness",
    "fire",
    "air",
    "earth",
    "water",
    "hot",
    "dry",
    "cold",
    "wet",
    "ignite",
    "snuff",
    "embiggen",
    "twist",
    "shorten",
    "stretch",
    "fiddle",
    "destroy",
    "imbue",
    "galvanize",
    "enchant",
    "free",
    "limited",
    "range",
    "of",
    "towards",
    "inside",
    "sphere",
    "cube",
    "self",
    "other",
    "ball",
    "mental",
    "physical",
    "grow",
    "shrink",
    "demon",
    "elemental",
    "spirit",
    "animal",
    "creature",
    "beast",
    "humanoid",
    "undead",
    "fresh",
    "stale",
    "phnglui",
    "mglwnafh",
    "cthulhu",
    "rlyeh",
    "wgahnagl",
    "fhtagn",
    "baguette",
];
/// Text colours of an offer's galactic name: usable and not usable (Minecraft Wiki, Enchanting
/// table; measured in the real frame as 103,93,73 and 51,46,37).
const GALACTIC_COLOR: u32 = 0x685e4a;
const GALACTIC_DISABLED: u32 = 0x342f25;
/// Under the mouse a usable row's name turns light yellow (252,252,126 in the real frame).
const GALACTIC_HOVERED: u32 = 0xffff80;

/// The galactic names of the three offers, rebuilt only when the enchantment seed changes.
#[derive(Default)]
struct GalacticNames {
    seed: Option<i32>,
    text: [String; 3],
}

/// The linear congruential generator the game's random numbers come from (public algorithm).
struct JavaRandom(u64);

impl JavaRandom {
    const MASK: u64 = (1 << 48) - 1;

    fn new(seed: i64) -> Self {
        Self((seed as u64 ^ 0x5_DEEC_E66D) & Self::MASK)
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.0 = (self.0.wrapping_mul(0x5_DEEC_E66D).wrapping_add(0xB)) & Self::MASK;
        (self.0 >> (48 - bits)) as i32
    }

    fn next_int(&mut self, bound: i32) -> i32 {
        if bound & -bound == bound {
            return ((i64::from(bound) * i64::from(self.next(31))) >> 31) as i32;
        }
        loop {
            let bits = self.next(31);
            let value = bits % bound;
            if bits.wrapping_sub(value).wrapping_add(bound - 1) >= 0 {
                return value;
            }
        }
    }
}

/// Advance of every letter of the galactic font sheet: the inked width plus one pixel.
fn sga_advances(image: &Image) -> [u8; 128] {
    let mut advance = [0u8; 128];
    for code in (b'A'..=b'Z').chain(b'a'..=b'z') {
        let (row, col) = (u32::from(code >> 4), u32::from(code & 15));
        let mut right = 0;
        for y in row * 8..row * 8 + 8 {
            for x in col * 8..col * 8 + 8 {
                let alpha = image.rgba.get(((y * image.width + x) * 4 + 3) as usize);
                if alpha.is_some_and(|&a| a > 0) {
                    right = right.max(x - col * 8 + 1);
                }
            }
        }
        advance[usize::from(code)] = if right == 0 { 4 } else { (right + 1) as u8 };
    }
    advance
}

impl ContainerTextures {
    fn galactic_width(&self, text: &str) -> u32 {
        text.bytes()
            .map(|b| match b {
                b' ' => GALACTIC_SPACE,
                b if b < 128 => u32::from(self.sga_advance[usize::from(b)]),
                _ => 0,
            })
            .sum()
    }

    /// Draws `text` in the galactic alphabet with its 8 pixel cell top at `y`.
    fn galactic_text(&self, ui: &mut Ui, x: f32, y: f32, text: &str, color: u32) {
        let Some([u, v, _, _]) = self.sheet(Background::SgaFont) else {
            return;
        };
        let mut pen = x;
        for b in text.bytes() {
            if b == b' ' {
                pen += GALACTIC_SPACE as f32;
                continue;
            }
            if b >= 128 || self.sga_advance[usize::from(b)] == 0 {
                continue;
            }
            let (row, col) = (f32::from(b >> 4), f32::from(b & 15));
            ui.sprite(
                pen,
                y,
                8.0,
                8.0,
                [u + col * 8.0, v + row * 8.0, 8.0, 8.0],
                rgb(color),
            );
            pen += f32::from(self.sga_advance[usize::from(b)]);
        }
    }

    /// The names of the three offers, drawn from the words list with one random generator
    /// seeded with the enchantment seed (the 16 bits the server sends, sign extended): for each
    /// row the count of words (3 or 4), then that many words. The slot shows the words that
    /// fit on one line. Measured: the real frames of seeds 0, 1, 22136 and 12241 (run 50487250579
    /// and the earlier 50436191965) read exactly like this.
    fn galactic_phrases(&self, seed: i32, out: &mut [String; 3]) {
        let mut random = JavaRandom::new(i64::from(seed));
        for text in out.iter_mut() {
            text.clear();
            let count = random.next_int(2) + 3;
            let mut width = 0;
            let mut full = false;
            for _ in 0..count {
                let word = GALACTIC_WORDS[random.next_int(GALACTIC_WORDS.len() as i32) as usize];
                let add =
                    self.galactic_width(word) + if text.is_empty() { 0 } else { GALACTIC_SPACE };
                if full || (!text.is_empty() && width + add > GALACTIC_WIDTH) {
                    full = true;
                    continue;
                }
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(word);
                width += add;
            }
        }
    }
}

/// The open book above the enchanting table's slots, drawn as flat textured pieces of the
/// jar's `enchanting_table_book.png` at panel offsets measured in the real frames
/// (`screen_enchanting-enchant`, GUI scale 2: the book fills x 16.5 to 49.5 and y 17.5 to 42.5
/// of the panel). Each cover shows two texture columns (its side and the first column of its
/// face, found by matching the real frame against every window of the texture), the pages are
/// five strips a side whose top and bottom edges dip towards the spine, with the page block's
/// dark lower edge, the covers' lit lower edge below it and the spine's end.
fn draw_enchant_book(ui: &mut Ui, textures: &ContainerTextures, left: f32, top: f32) {
    let Some([u, v, _, _]) = textures.sheet(Background::EnchantBook) else {
        return;
    };
    let white = rgb(WHITE);
    let column = |ui: &mut Ui, x: f32, y0: f32, y1: f32, col: f32| {
        ui.quad(
            left + x,
            top,
            &[[0.0, y0], [2.0, y0], [2.0, y1], [0.0, y1]],
            &[
                [u + col, v],
                [u + col + 1.0, v],
                [u + col + 1.0, v + 10.0],
                [u + col, v + 10.0],
            ],
            white,
        );
    };
    column(ui, 16.5, 17.5, 38.1, 0.0);
    column(ui, 18.5, 17.9, 38.1, 1.0);
    column(ui, 45.5, 17.9, 38.1, 20.0);
    column(ui, 47.5, 17.5, 38.1, 21.0);
    // Pages: five texel columns per side, edges curved towards the spine at x 33.
    const STRIPS: usize = 5;
    const PAGE_X: [(f32, f32); 2] = [(20.5, 33.0), (33.0, 45.5)];
    const PAGE_U: [f32; 2] = [1.0, 13.0];
    for (side, (x0, x1)) in PAGE_X.into_iter().enumerate() {
        let dip = |x: f32| 1.0 - (x - 33.0).abs() / 12.5;
        let width = (x1 - x0) / STRIPS as f32;
        for i in 0..STRIPS {
            let (a, b) = (x0 + width * i as f32, x0 + width * (i + 1) as f32);
            let top_at = |x: f32| 18.75 + 0.85 * dip(x);
            let bottom_at = |x: f32| 37.5 + 1.5 * dip(x);
            let (ua, ub) = (
                u + PAGE_U[side] + i as f32,
                u + PAGE_U[side] + i as f32 + 1.0,
            );
            ui.quad(
                left,
                top,
                &[
                    [a, top_at(a)],
                    [b, top_at(b)],
                    [b, bottom_at(b)],
                    [a, bottom_at(a)],
                ],
                &[
                    [ua, v + 11.0],
                    [ub, v + 11.0],
                    [ub, v + 19.0],
                    [ua, v + 19.0],
                ],
                white,
            );
            // The page block's lower edge in shadow, measured as 73,69,57 in the real frame.
            let mid = (a + b) / 2.0;
            ui.rect(
                left + a,
                top + bottom_at(mid),
                b - a,
                1.5,
                rgb(0x494539),
                0.0,
            );
            // The covers' lower edge: the first texture row of the cover, lit.
            let lower = |x: f32| 40.6 + 1.9 * dip(x);
            ui.quad(
                left,
                top,
                &[
                    [a, bottom_at(a) + 1.5],
                    [b, bottom_at(b) + 1.5],
                    [b, lower(b)],
                    [a, lower(a)],
                ],
                &[
                    [u + 2.25, v + 0.25],
                    [u + 3.75, v + 0.25],
                    [u + 3.75, v + 0.75],
                    [u + 2.25, v + 0.75],
                ],
                white,
            );
        }
    }
    // The spine's upper end behind the pages and its lower end (the cover's dark brown, 118,77,34).
    ui.rect(left + 30.5, top + 19.5, 7.0, 1.1, rgb(0x764d22), 0.0);
    ui.quad(
        left + 30.5,
        top + 39.4,
        &[[0.0, 0.0], [5.0, 0.0], [5.0, 3.1], [0.0, 3.1]],
        &[
            [u + 2.0, v + 3.0],
            [u + 4.0, v + 3.0],
            [u + 4.0, v + 6.0],
            [u + 2.0, v + 6.0],
        ],
        white,
    );
}

/// Text placed like the vanilla font: `y` is the top of a 7 pixel cap.
pub fn label(ui: &mut Ui, x: f32, y: f32, text: &str, color: u32, shadow: bool) {
    if shadow {
        shadowed(ui, x, y, text, color, (color & 0xfcfcfc) >> 2);
    } else {
        let top = y + 3.5 - ui.cap_middle(0.0, TEXT_SIZE, Weight::Regular);
        ui.text(x, top, text, TEXT_SIZE, Weight::Regular, rgb(color));
    }
}

/// `label` with a shadow of a given colour.
pub fn shadowed(ui: &mut Ui, x: f32, y: f32, text: &str, color: u32, shadow: u32) {
    let top = y + 3.5 - ui.cap_middle(0.0, TEXT_SIZE, Weight::Regular);
    ui.text(
        x + 1.0,
        top + 1.0,
        text,
        TEXT_SIZE,
        Weight::Regular,
        rgb(shadow),
    );
    ui.text(x, top, text, TEXT_SIZE, Weight::Regular, rgb(color));
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::configuration::{RegistryTags, TagSet};
    use mako_protocol::v774::containers::{SlotDisplay, StonecutterRecipe};
    use mako_protocol::v774::entities::clientbound::OpenScreen;
    use mako_protocol::v774::nbt::Nbt;
    use mako_protocol::v774::slot::clientbound::ContainerSetData;

    use super::*;
    use crate::keybinds::KeyBinds;
    use crate::v774_settings::ModernOptions;

    const SIZE: (f32, f32) = (427.0, 240.0);
    const SURVIVAL: PlayerView = PlayerView {
        xp_level: 30,
        creative: false,
    };

    fn stack(item_id: i32, count: i32) -> Slot {
        Slot {
            count,
            item_id,
            ..Slot::empty()
        }
    }

    fn opened(kind: i32) -> (ContainerScreen, InventoryState) {
        let mut inventory = InventoryState::default();
        inventory.open_screen(&OpenScreen {
            container_id: 3,
            kind,
            title: Nbt::String("Box".into()),
        });
        if let Some(open) = &mut inventory.open_container {
            open.state_id = 8;
        }
        let mut screen = ContainerScreen::new();
        assert!(screen.open(&inventory, &HashMap::new()), "kind {kind}");
        (screen, inventory)
    }

    fn set_property(inventory: &mut InventoryState, property: i16, value: i16) {
        inventory.apply_data(&ContainerSetData {
            container_id: 3,
            property,
            value,
        });
    }

    /// The screen point of `menu` slot, one pixel inside the item.
    fn point_of(kind: MenuKind, menu: usize) -> (f32, f32) {
        let frame = frame_of(kind).unwrap();
        let (left, top) = origin(&frame, SIZE);
        let (x, y) = slot_pos(kind, &frame, menu).unwrap();
        (left + x + 1.0, top + y + 1.0)
    }

    fn widget_point(kind: MenuKind, x: f32, y: f32) -> (f32, f32) {
        let frame = frame_of(kind).unwrap();
        let (left, top) = origin(&frame, SIZE);
        (left + x, top + y)
    }

    fn press(
        screen: &mut ContainerScreen,
        inventory: &mut InventoryState,
        point: (f32, f32),
        button: i8,
        shift: bool,
    ) -> Vec<ContainerPacket> {
        screen.press(
            inventory,
            &ItemRegistry::empty(),
            &ContainerTextures::empty(),
            point,
            SIZE,
            button,
            shift,
            SURVIVAL,
        )
    }

    fn handled_kinds() -> impl Iterator<Item = MenuKind> {
        (0..=24)
            .filter_map(MenuKind::from_id)
            .filter(|&kind| frame_of(kind).is_some() && kind != MenuKind::Lectern)
    }

    fn default_input(code: KeyCode) -> BoundInput {
        BoundInput::key(code, &KeyBinds::default(), &ModernOptions::default())
    }

    #[test]
    fn only_the_screens_of_other_modules_are_left_out() {
        let skipped: Vec<_> = (0..=24)
            .filter_map(MenuKind::from_id)
            .filter(|&kind| frame_of(kind).is_none())
            .collect();
        assert_eq!(skipped, vec![MenuKind::Crafting]);
    }

    #[test]
    fn every_slot_has_a_place_inside_its_panel_and_hit_testing_inverts_it() {
        for kind in handled_kinds() {
            let frame = frame_of(kind).unwrap();
            for menu in 0..kind.total_slots() {
                let (x, y) = slot_pos(kind, &frame, menu)
                    .unwrap_or_else(|| panic!("{kind:?} slot {menu} has no place"));
                assert!(
                    x >= 7.0 && y >= 7.0 && x + 17.0 <= frame.width && y + 17.0 <= frame.height,
                    "{kind:?} slot {menu} at {x},{y}"
                );
                for corner in [(-1.0, -1.0), (16.0, 16.0)] {
                    assert_eq!(
                        slot_at(kind, &frame, (x + corner.0, y + corner.1)),
                        Some(menu),
                        "{kind:?} slot {menu}"
                    );
                }
            }
            assert_eq!(slot_pos(kind, &frame, kind.total_slots()), None);
        }
    }

    #[test]
    fn chest_rows_move_the_inventory_like_vanilla() {
        let six = MenuKind::Generic { rows: 6 };
        let frame = frame_of(six).unwrap();
        assert_eq!(frame.height, 222.0);
        assert_eq!(slot_pos(six, &frame, 0), Some((8.0, 18.0)));
        assert_eq!(slot_pos(six, &frame, 53), Some((152.0, 108.0)));
        assert_eq!(slot_pos(six, &frame, 54), Some((8.0, 139.0)));
        assert_eq!(slot_pos(six, &frame, 81), Some((8.0, 197.0)));
        let three = MenuKind::Generic { rows: 3 };
        let frame = frame_of(three).unwrap();
        assert_eq!(frame.height, 168.0);
        assert_eq!(slot_pos(three, &frame, 27), Some((8.0, 85.0)));
        assert_eq!(slot_pos(three, &frame, 62), Some((152.0, 143.0)));
        let hopper = frame_of(MenuKind::Hopper).unwrap();
        assert_eq!(slot_pos(MenuKind::Hopper, &hopper, 4), Some((116.0, 20.0)));
        assert_eq!(slot_pos(MenuKind::Hopper, &hopper, 5), Some((8.0, 51.0)));
        let crafter = frame_of(MenuKind::Crafter).unwrap();
        assert_eq!(
            slot_pos(MenuKind::Crafter, &crafter, 45),
            Some((134.0, 35.0))
        );
        let beacon = frame_of(MenuKind::Beacon).unwrap();
        assert_eq!(slot_pos(MenuKind::Beacon, &beacon, 1), Some((36.0, 137.0)));
    }

    #[test]
    fn the_atlas_band_holds_every_sheet_and_sprite_without_overlap() {
        let (sheets, sprites) = atlas_origins();
        let mut rects: Vec<(u32, u32, u32, u32)> = Vec::new();
        for (origin, &(name, w, h)) in sheets.iter().zip(BACKGROUNDS.iter()) {
            let (x, y) = origin.unwrap_or_else(|| panic!("{name} fits"));
            rects.push((x, y, w, h));
        }
        for (origin, &(name, w, h)) in sprites.iter().zip(SPRITES.iter()) {
            let (x, y) = origin.unwrap_or_else(|| panic!("{name} fits"));
            rects.push((x, y, w, h));
        }
        for &(x, y, w, h) in &rects {
            assert!(x + w <= ATLAS_WIDTH && y >= SHEET_TOP && y + h <= SPRITE_BOTTOM);
        }
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                let apart =
                    a.0 + a.2 <= b.0 || b.0 + b.2 <= a.0 || a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1;
                assert!(apart, "{a:?} overlaps {b:?}");
            }
        }
        let (fx, fy, fw, fh) = mako_client_base::heads::FACES_AREA;
        for &(x, y, w, h) in &rects {
            assert!(
                x + w <= fx || fx + fw <= x || y + h <= fy || fy + fh <= y,
                "{:?} sits on the player faces",
                (x, y, w, h)
            );
        }
        // A background drawn at its panel size must lie inside what was uploaded.
        let used: usize = rects.iter().map(|r| (r.2 * r.3) as usize).sum();
        println!(
            "{used} of {} atlas pixels used",
            ATLAS_WIDTH * (SPRITE_BOTTOM - SHEET_TOP)
        );
    }

    #[test]
    fn furnace_and_brewing_progress_follow_the_properties() {
        assert_eq!(furnace_progress(0, 0, 0, 0), (0, 0));
        assert_eq!(furnace_progress(1600, 1600, 100, 200), (14, 12));
        assert_eq!(furnace_progress(1, 0, 200, 200), (2, 24));
        assert_eq!(furnace_progress(800, 1600, 1, 200), (8, 1));
        assert_eq!(brewing_progress(0, 20), (18, 0, 0));
        assert_eq!(brewing_progress(400, 1), (1, 0, 11));
        assert_eq!(brewing_progress(14, 1), (1, 27, 29));
        assert_eq!(brewing_progress(200, 0), (0, 14, 20));
        assert_eq!(brewing_progress(2, 10), (9, 27, 24));
    }

    #[test]
    fn chest_clicks_are_predicted_and_carry_the_state_id() {
        let (mut screen, mut inventory) = opened(2);
        inventory.player_slots[36] = stack(5, 10);
        let kind = MenuKind::Generic { rows: 3 };
        let packets = press(&mut screen, &mut inventory, point_of(kind, 54), 0, false);
        let [ContainerPacket::Click(click)] = &packets[..] else {
            panic!("one click: {packets:?}");
        };
        assert_eq!((click.container_id, click.state_id), (3, 8));
        assert_eq!((click.slot, click.button, click.mode), (54, 0, MODE_PICKUP));
        assert_eq!(click.changed_slots.len(), 1);
        assert_eq!(click.changed_slots[0].0, 54);
        assert!(click.changed_slots[0].1.is_none());
        assert_eq!(click.cursor.as_ref().map(|c| c.item_count), Some(10));
        assert_eq!(inventory.cursor, stack(5, 10));

        // With an item on the cursor the press starts a drag; the release is the click.
        assert!(press(&mut screen, &mut inventory, point_of(kind, 0), 1, false).is_empty());
        let packets = screen.release_click(&mut inventory, &ItemRegistry::empty(), 1, false);
        let [ContainerPacket::Click(click)] = &packets[..] else {
            panic!("one click");
        };
        assert_eq!(
            click.changed_slots[0].1.as_ref().map(|s| s.item_count),
            Some(1)
        );
        assert_eq!(inventory.menu_slot(0), Some(&stack(5, 1)));

        assert!(press(&mut screen, &mut inventory, (1.0, 1.0), 0, false).is_empty());
        let outside = screen.release_click(&mut inventory, &ItemRegistry::empty(), 0, false);
        let [ContainerPacket::Click(drop)] = &outside[..] else {
            panic!("outside click");
        };
        assert_eq!(drop.slot, OUTSIDE);
        assert!(drop.cursor.is_none());
        let frame = frame_of(kind).unwrap();
        let (left, top) = origin(&frame, SIZE);
        assert!(
            press(
                &mut screen,
                &mut inventory,
                (left + 2.0, top + 2.0),
                0,
                false
            )
            .is_empty()
        );
        assert!(
            screen
                .release_click(&mut inventory, &ItemRegistry::empty(), 0, false)
                .is_empty(),
            "a press on bare panel sends nothing"
        );
    }

    fn trade(item: i32) -> mako_protocol::v774::slot::clientbound::TradeOffer {
        use mako_protocol::v774::slot::clientbound::{ItemCost, TradeOffer};
        TradeOffer {
            cost_a: ItemCost {
                item_id: item,
                count: 2,
                components: Vec::new(),
            },
            result: stack(9, 1),
            cost_b: None,
            out_of_stock: false,
            uses: 0,
            max_uses: 8,
            xp: 1,
            special_price: 0,
            price_multiplier: 0.05,
            demand: 0,
        }
    }

    #[test]
    fn pressing_a_trade_selects_it_and_scrolling_moves_the_list() {
        let (mut screen, mut inventory) = opened(19);
        inventory.trades = (1..=9).map(trade).collect();
        screen.trade_count = 9;
        let packets = press(
            &mut screen,
            &mut inventory,
            widget_point(MenuKind::Merchant, 40.0, 47.0),
            0,
            false,
        );
        assert_eq!(
            packets,
            vec![ContainerPacket::SelectTrade(SelectTrade { slot: 1 })]
        );
        assert_eq!(inventory.selected_trade, Some(1));
        screen.scroll(-3);
        let packets = press(
            &mut screen,
            &mut inventory,
            widget_point(MenuKind::Merchant, 40.0, 27.0),
            0,
            false,
        );
        assert_eq!(
            packets,
            vec![ContainerPacket::SelectTrade(SelectTrade { slot: 2 })]
        );
    }

    #[test]
    fn loom_slots_wait_for_the_server() {
        let (mut screen, mut inventory) = opened(18);
        inventory.cursor = stack(5, 3);
        let packets = press(
            &mut screen,
            &mut inventory,
            point_of(MenuKind::Loom, 1),
            0,
            true,
        );
        let [ContainerPacket::Click(click)] = &packets[..] else {
            panic!("one click");
        };
        assert_eq!((click.slot, click.mode), (1, MODE_QUICK_MOVE));
        assert!(click.changed_slots.is_empty());
        assert_eq!(inventory.cursor, stack(5, 3));
    }

    #[test]
    fn the_random_generator_matches_the_public_sequence() {
        // The first 31 bit draw of the seed 42 (the well known first int of that seed is
        // -1170105035, whose top 31 bits are this).
        assert_eq!(JavaRandom::new(42).next(31), 1_562_431_130);
        let mut random = JavaRandom::new(42);
        for _ in 0..100 {
            assert!((0..62).contains(&random.next_int(62)));
            assert!((0..8).contains(&random.next_int(8)));
        }
    }

    #[test]
    fn galactic_names_follow_the_real_frames() {
        let mut textures = ContainerTextures::empty();
        for code in (b'a'..=b'z').chain(b'A'..=b'Z') {
            textures.sga_advance[usize::from(code)] = 5;
        }
        let mut names: [String; 3] = Default::default();
        // Seed 0 and 1 and the truncated seeds 22136 (0x5678) and 12241 (77777 as 16 bits):
        // the words read from the real client's frames, each row's first line.
        textures.galactic_phrases(1, &mut names);
        assert!(names[0].starts_with("the spirit"), "{names:?}");
        assert!(names[1].starts_with("berata wet"), "{names:?}");
        assert!(names[2].starts_with("light wgahnagl"), "{names:?}");
        textures.galactic_phrases(22136, &mut names);
        assert!(names[0].starts_with("demon stretch"), "{names:?}");
        assert!(names[1].starts_with("spirit scrolls"), "{names:?}");
        assert!(names[2].starts_with("berata berata"), "{names:?}");
        for seed in [0, 12241, -7] {
            textures.galactic_phrases(seed, &mut names);
            for text in &names {
                assert!(!text.is_empty());
                assert!(textures.galactic_width(text) <= GALACTIC_WIDTH, "{text}");
            }
        }
    }

    #[test]
    fn enchanting_rows_send_their_button_when_affordable() {
        let (mut screen, mut inventory) = opened(13);
        set_property(&mut inventory, 0, 3);
        set_property(&mut inventory, 1, 40);
        if let Some(open) = &mut inventory.open_container {
            open.slots = vec![Slot::empty(); 38];
            open.slots[1] = stack(9, 2);
        }
        let row = |n: f32| widget_point(MenuKind::Enchantment, 70.0, 20.0 + 19.0 * n);
        let packets = press(&mut screen, &mut inventory, row(0.0), 0, false);
        assert_eq!(
            packets,
            vec![ContainerPacket::Button(ContainerButtonClick {
                container_id: 3,
                button: 0
            })]
        );
        assert!(
            press(&mut screen, &mut inventory, row(1.0), 0, false).is_empty(),
            "level 40 is too expensive"
        );
        assert!(press(&mut screen, &mut inventory, row(2.0), 0, false).is_empty());
    }

    #[test]
    fn the_stonecutter_lists_matching_recipes_and_selects_by_button() {
        let (mut screen, mut inventory) = opened(24);
        screen.set_recipes(&DeclareRecipes {
            property_sets: Vec::new(),
            stonecutter: vec![
                StonecutterRecipe {
                    input: HolderSet::Ids(vec![1]),
                    result: SlotDisplay::ItemStack(stack(4, 2)),
                },
                StonecutterRecipe {
                    input: HolderSet::Ids(vec![2]),
                    result: SlotDisplay::Item(5),
                },
                StonecutterRecipe {
                    input: HolderSet::Tag("minecraft:stones".into()),
                    result: SlotDisplay::Item(6),
                },
            ],
        });
        let lookups = RegistryLookups::from_registries(
            &[],
            &[RegistryTags {
                registry: "minecraft:item".into(),
                tags: vec![TagSet {
                    name: "minecraft:stones".into(),
                    entries: vec![1],
                }],
            }],
        )
        .unwrap();
        if let Some(open) = &mut inventory.open_container {
            open.slots = vec![Slot::empty(); 38];
            open.slots[0] = stack(1, 1);
        }
        let sync = screen.sync(
            &inventory,
            &lookups,
            &ItemRegistry::empty(),
            &HashMap::new(),
        );
        assert!(sync.is_none());
        assert_eq!(screen.stonecutter_list, vec![(4, 2), (6, 1)]);

        let (x, y) = stonecutter_cell(1);
        let packets = press(
            &mut screen,
            &mut inventory,
            widget_point(MenuKind::Stonecutter, x + 2.0, y + 2.0),
            0,
            false,
        );
        assert_eq!(
            packets,
            vec![ContainerPacket::Button(ContainerButtonClick {
                container_id: 3,
                button: 1
            })]
        );
        assert_eq!(ContainerScreen::property(&inventory, 0), 1);
        let (x, y) = stonecutter_cell(2);
        assert!(
            press(
                &mut screen,
                &mut inventory,
                widget_point(MenuKind::Stonecutter, x + 2.0, y + 2.0),
                0,
                false
            )
            .is_empty(),
            "an empty cell does nothing"
        );
    }

    #[test]
    fn stonecutter_scrolling_stays_inside_the_list() {
        let (mut screen, _) = opened(24);
        screen.stonecutter_list = vec![(1, 1); 21];
        assert_eq!(screen.max_stonecutter_row(), 3);
        screen.scroll(-10);
        assert_eq!(screen.stonecutter_row, 3);
        screen.scroll(1);
        assert_eq!(screen.stonecutter_row, 2);
        screen.scroll(10);
        assert_eq!(screen.stonecutter_row, 0);
    }

    #[test]
    fn crafter_slots_toggle_when_empty() {
        let (mut screen, mut inventory) = opened(7);
        let point = point_of(MenuKind::Crafter, 4);
        let packets = press(&mut screen, &mut inventory, point, 0, false);
        assert_eq!(
            packets,
            vec![ContainerPacket::SlotState(ContainerSlotStateChanged {
                slot_id: 4,
                container_id: 3,
                state: false,
            })]
        );
        assert_eq!(ContainerScreen::property(&inventory, 4), 1);
        inventory.cursor = stack(2, 1);
        let packets = press(&mut screen, &mut inventory, point, 0, false);
        assert_eq!(
            packets,
            vec![ContainerPacket::SlotState(ContainerSlotStateChanged {
                slot_id: 4,
                container_id: 3,
                state: true,
            })]
        );
        let packets = press(&mut screen, &mut inventory, point, 0, false);
        assert!(matches!(&packets[..], [ContainerPacket::Click(_)]));
    }

    #[test]
    fn the_anvil_names_the_item_and_sends_only_real_renames() {
        let (mut screen, mut inventory) = opened(8);
        let language = HashMap::from([("item.minecraft.stick".to_string(), "Stick".to_string())]);
        let items = ItemRegistry::from_items_report(br#"{"minecraft:stick": {}}"#).unwrap();
        let stick = items.index("minecraft:stick").unwrap() as i32;
        if let Some(open) = &mut inventory.open_container {
            open.slots = vec![Slot::empty(); 39];
            open.slots[0] = stack(stick, 1);
        }
        let lookups = RegistryLookups::empty();
        let sync = screen.sync(&inventory, &lookups, &items, &language);
        assert_eq!(
            sync,
            Some(ContainerPacket::Rename(NameItem {
                name: String::new()
            }))
        );
        assert_eq!(screen.name.text(), "Stick");
        assert!(screen.typing());
        assert!(
            screen
                .sync(&inventory, &lookups, &items, &language)
                .is_none()
        );
        let typed = screen.key(
            &mut inventory,
            &items,
            KeyCode::KeyX,
            Some("x"),
            default_input(KeyCode::KeyX),
            Mods::default(),
            false,
        );
        assert_eq!(
            typed,
            Some(vec![ContainerPacket::Rename(NameItem {
                name: "Stickx".into()
            })])
        );
        let erased = screen.key(
            &mut inventory,
            &items,
            KeyCode::Backspace,
            None,
            default_input(KeyCode::Backspace),
            Mods::default(),
            false,
        );
        assert_eq!(
            erased,
            Some(vec![ContainerPacket::Rename(NameItem {
                name: String::new()
            })])
        );
        screen.name.set(&"a".repeat(MAX_NAME_CHARS));
        let full = screen.key(
            &mut inventory,
            &items,
            KeyCode::KeyY,
            Some("y"),
            default_input(KeyCode::KeyY),
            Mods::default(),
            false,
        );
        assert_eq!(full, Some(Vec::new()));
    }

    #[test]
    fn number_keys_swap_the_hovered_slot_with_the_hotbar() {
        let (mut screen, mut inventory) = opened(0);
        let kind = MenuKind::Generic { rows: 1 };
        screen.mouse = point_of(kind, 2);
        screen.size = SIZE;
        let packets = screen
            .key(
                &mut inventory,
                &ItemRegistry::empty(),
                KeyCode::Digit3,
                None,
                default_input(KeyCode::Digit3),
                Mods::default(),
                false,
            )
            .unwrap();
        let [ContainerPacket::Click(click)] = &packets[..] else {
            panic!("one click");
        };
        assert_eq!((click.slot, click.button, click.mode), (2, 2, 2));
        if let Some(open) = &mut inventory.open_container {
            open.slots = vec![Slot::empty(); 45];
            open.slots[2] = stack(5, 3);
        }
        let packets = screen
            .key(
                &mut inventory,
                &ItemRegistry::empty(),
                KeyCode::KeyQ,
                None,
                default_input(KeyCode::KeyQ),
                Mods {
                    ctrl: true,
                    shift: false,
                },
                false,
            )
            .unwrap();
        let [ContainerPacket::Click(click)] = &packets[..] else {
            panic!("one click");
        };
        assert_eq!((click.slot, click.button, click.mode), (2, 1, 4));
        assert!(
            screen
                .key(
                    &mut inventory,
                    &ItemRegistry::empty(),
                    KeyCode::KeyE,
                    None,
                    default_input(KeyCode::KeyE),
                    Mods::default(),
                    false,
                )
                .is_none()
        );
    }

    #[test]
    fn the_beacon_confirms_its_choice_and_closes() {
        let (mut screen, mut inventory) = opened(9);
        let mut textures = ContainerTextures::empty();
        textures.beacon_effects = [Some(1), Some(3), Some(11), Some(8), Some(5), Some(10)];
        set_property(&mut inventory, 0, 4);
        if let Some(open) = &mut inventory.open_container {
            open.slots = vec![Slot::empty(); 37];
            open.slots[0] = stack(7, 1);
        }
        let mut press_at = |button: BeaconButton, inventory: &mut InventoryState| {
            let (x, y) = button.pos();
            screen.press(
                inventory,
                &ItemRegistry::empty(),
                &textures,
                widget_point(MenuKind::Beacon, x + 3.0, y + 3.0),
                SIZE,
                0,
                false,
                SURVIVAL,
            )
        };
        assert!(press_at(BeaconButton::Confirm, &mut inventory).is_empty());
        assert!(press_at(BeaconButton::Primary { tier: 2, effect: 4 }, &mut inventory).is_empty());
        assert!(press_at(BeaconButton::Upgrade, &mut inventory).is_empty());
        let packets = press_at(BeaconButton::Confirm, &mut inventory);
        assert_eq!(
            packets,
            vec![
                ContainerPacket::Beacon(SetBeaconEffect {
                    primary: Some(5),
                    secondary: Some(5)
                }),
                ContainerPacket::Close(CloseContainer { container_id: 3 })
            ]
        );
        assert_eq!(
            press_at(BeaconButton::Cancel, &mut inventory),
            vec![ContainerPacket::Close(CloseContainer { container_id: 3 })]
        );
    }

    #[test]
    fn beacon_buttons_sit_inside_the_panel_without_overlap() {
        let buttons: Vec<_> = beacon_buttons().collect();
        assert_eq!(buttons.len(), 9);
        for (i, a) in buttons.iter().enumerate() {
            let (ax, ay) = a.pos();
            assert!(ax >= 0.0 && ay >= 0.0 && ax + 22.0 <= 230.0 && ay + 22.0 <= 219.0);
            for b in &buttons[i + 1..] {
                let (bx, by) = b.pos();
                assert!(
                    ax + 22.0 <= bx || bx + 22.0 <= ax || ay + 22.0 <= by || by + 22.0 <= ay,
                    "{a:?} overlaps {b:?}"
                );
            }
        }
    }

    #[test]
    fn drawing_every_screen_adds_quads_without_textures() {
        for kind in handled_kinds() {
            let (mut screen, mut inventory) = opened(kind.id());
            inventory.player_slots[9] = stack(3, 12);
            set_property(&mut inventory, 0, 10);
            screen.prepare(
                &inventory,
                &RegistryLookups::empty(),
                &ItemRegistry::empty(),
                &mut |_: &str| None,
            );
            assert_eq!(screen.icons.len(), kind.total_slots());
            let mut ui = Ui::new();
            ui.begin(1280, 720, 3.0);
            screen.draw(
                &mut ui,
                &inventory,
                &ContainerTextures::empty(),
                (0.0, 0.0),
                SlotIcon::EMPTY,
                SURVIVAL,
            );
            assert!(ui.vertex_count() / 4 >= 3, "{kind:?}");
        }
    }

    #[test]
    fn numbers_are_written_without_allocating() {
        let mut buf = [0u8; 12];
        assert_eq!(digits(0, &mut buf), "0");
        assert_eq!(digits(64, &mut buf), "64");
        assert_eq!(digits(-12, &mut buf), "-12");
        assert_eq!(digits(i32::MIN, &mut buf), "-2147483648");
        let mut cost = NumberText::default();
        assert_eq!(cost.get(5, "Enchantment Cost: %1$s"), "Enchantment Cost: 5");
        assert_eq!(cost.get(5, "ignored once cached"), "Enchantment Cost: 5");
        assert_eq!(cost.get(7, ""), "7");
    }

    #[test]
    fn titles_come_from_the_open_screen_packet() {
        let (screen, inventory) = opened(20);
        assert_eq!(screen.title, "Box");
        assert_eq!(screen.inventory_label, "Inventory");
        assert!(screen.is_open(&inventory));
        let mut other = inventory.clone();
        other.open_container.as_mut().unwrap().id = 4;
        assert!(!screen.is_open(&other));
        let mut crafting = InventoryState::default();
        crafting.open_screen(&OpenScreen {
            container_id: 1,
            kind: 12,
            title: Nbt::String("Crafting".into()),
        });
        assert!(!ContainerScreen::new().open(&crafting, &HashMap::new()));
    }
}
