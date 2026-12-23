//! Dev harness for the 1.21.11 game: replays what an oracle scenario
//! (`crates/mako-difftest/scenarios/1.21.11-shots`) makes a vanilla server send, then saves our
//! frame at every `screenshot` step so `tools/oracle-compare.py` can diff it against the real
//! client's frame from the "Oracle traces" workflow.
//!
//! Run it with a hosted world, so the join, the chunks and the tab list entry come from our own
//! integrated server:
//!
//! ```text
//! MAKO_SHOT_SCENARIO=crates/mako-difftest/scenarios/1.21.11-shots/01_hud_basics.json \
//! MAKO_SHOT_DIR=oracle-compare/ours MAKO_SHOT_STATE=oracle-compare/real/screenshots \
//!   mako-client --game-version 1.21.11 --host
//! ```
//!
//! The scenario's `events[].commands` are the vanilla commands the oracle runs. A small subset
//! (effect, damage, tellraw, title, bossbar, scoreboard, team) turns into the clientbound packets
//! a vanilla server sends for them. Numbers that depend on ticking (health under poison, air,
//! effect time left) come from the `<scenario>-<name>.state.json` the oracle writes next to each
//! frame when `MAKO_SHOT_STATE` points at that folder; without it they stay at the command's
//! first value.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::v774_server_hud::uuid_string;
use anyhow::{Context, Result, bail};
use mako_protocol::v774::PlayEvent;
use mako_protocol::v774::entities::clientbound as entity_cb;
use mako_protocol::v774::hud::clientbound as hud_cb;
use mako_protocol::v774::hud::{
    ChatDecoration, ChatTypeBound, ChatTypeHolder, DirectChatType, NumberFormat,
};
use mako_protocol::v774::hud::{CustomSound, SoundHolder};
use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue, clientbound as meta_cb};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::recipe_book::clientbound as recipe_cb;
use mako_protocol::v774::slot::clientbound as slot_cb;
use mako_protocol::v774::slot::clientbound::{ItemCost, MerchantOffers, TradeOffer};
use mako_protocol::v774::slot::{
    ArmorTrim, DataComponent, FilterableNbt, FilterableString, PotionContents, RegistryHolder,
    Slot, TrimMaterialData, TrimPatternData, WrittenBookContent,
};
use mako_world_v774::{BlockRegistry, Dimension, ItemRegistry, ReportNames, World};
use serde_json::Value;

use crate::v774_edit::Mods;

/// The window the oracle uses too (its Gradle run passes `--width 854 --height 480`).
pub const WINDOW: (u32, u32) = (854, 480);

/// Vanilla GUI scale 2 and FOV 70 on both sides.
pub const GUI_SCALE: u8 = 2;
pub const FOV: f32 = 70.0;

/// The components of a scenario stack's `damage`, `ench`, `unbreakable` and
/// `bundle`; enchantment ids are in the oracle's registry order.
fn worn_components(items: &ItemRegistry, stack: &Value) -> Vec<DataComponent> {
    let names: Vec<String> = serde_json::from_slice(include_bytes!(
        "../../mako-difftest/traces/1.21.11-inventory/enchantments.json"
    ))
    .unwrap_or_default();
    let enchantments: Vec<(i32, i32)> = stack["ench"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let id = entry["id"].as_str()?;
            let id = names.iter().position(|known| known == id)?;
            Some((id as i32, entry["level"].as_i64()? as i32))
        })
        .collect();
    let mut out = Vec::new();
    if let Some(damage) = stack["damage"].as_i64().filter(|damage| *damage > 0) {
        out.push(DataComponent::Damage(damage as i32));
    }
    if stack["unbreakable"].as_bool() == Some(true) {
        out.push(DataComponent::Unbreakable);
    }
    if let Some(id) = stack["potion_id"].as_i64() {
        out.push(DataComponent::PotionContents(Box::new(PotionContents {
            potion_id: i32::try_from(id).ok(),
            custom_color: None,
            custom_effects: Vec::new(),
            custom_name: None,
        })));
    }
    if !enchantments.is_empty() {
        out.push(DataComponent::Enchantments(enchantments));
    }
    if let Some(name) = stack["custom_name"].as_str() {
        out.push(DataComponent::CustomName(Nbt::String(name.to_string())));
    }
    if let Some(bundle) = stack["bundle"].as_array() {
        let contents = bundle
            .iter()
            .filter_map(|inner| {
                Some(Slot {
                    count: inner["count"].as_i64().unwrap_or(1) as i32,
                    item_id: i32::from(items.index(inner["item"].as_str()?)?),
                    added: worn_components(items, inner),
                    removed: Vec::new(),
                })
            })
            .collect();
        out.push(DataComponent::BundleContents(contents));
    }
    out
}

/// Whether a scenario stack needs `worn_components`.
fn is_worn(stack: &Value) -> bool {
    stack["ench"].as_array().is_some_and(|e| !e.is_empty())
        || stack["damage"].as_i64().is_some_and(|damage| damage != 0)
        || stack["unbreakable"].as_bool() == Some(true)
        || stack["potion_id"].is_i64()
        || stack["bundle"].is_array()
        || stack["custom_name"].is_string()
}

/// The trim component of a vanilla pattern and material.
fn trim_component(pattern: &str, material: &str) -> DataComponent {
    DataComponent::Trim(Box::new(ArmorTrim {
        material: RegistryHolder::Direct(Box::new(TrimMaterialData {
            asset_base: material.to_string(),
            override_armor_assets: Vec::new(),
            description: text(""),
        })),
        pattern: RegistryHolder::Direct(Box::new(TrimPatternData {
            asset_id: format!("minecraft:{pattern}"),
            description: text(""),
            decal: false,
        })),
    }))
}

/// Splits the item name of a scenario stack from the JSON of its worn components.
const WORN_MARK: &str = "\u{1}worn";
/// Marks a stack that holds a lodestone tracker: `<item>\u{2}<dimension>|x|y|z`.
const LODESTONE_MARK: &str = "\u{2}";

const TICK: Duration = Duration::from_millis(50);
/// Wait this long after joining so the first frames are not drawn with a half loaded world.
const SETTLE: Duration = Duration::from_secs(3);
const FLAG_AMBIENT: u8 = 0x01;
const FLAG_PARTICLES: u8 = 0x02;
const FLAG_BLEND: u8 = 0x08;
const FLAG_ICON: u8 = 0x04;
const METADATA_AIR: u8 = 1;
const METADATA_SLEEPING_POS: u8 = 14;
const METADATA_FROZEN_TICKS: u8 = 7;
const METADATA_ABSORPTION: u8 = 17;
const METADATA_LIVING_HEALTH: u8 = 9;
/// The saddle's slot in Set Equipment (Minecraft Wiki, Java Edition protocol: Set Equipment).
const EQUIPMENT_SADDLE: u8 = 7;
/// The menu slots of the player inventory: armour head to feet, then the hotbar.
const MENU_ARMOUR: [i16; 4] = [8, 7, 6, 5];
const MENU_HOTBAR: i16 = 36;
const OFFHAND_MENU: i16 = 45;
const COLOUR_RESET: i32 = 21;
/// The entity data index of a player's displayed skin parts.
const PLAYER_SKIN_PARTS: u8 = 16;

/// Noon, the time the oracle's world is fixed at.
const NOON: i64 = 6000;
/// Our void world spawns the player at y -60; the oracle's platform top is at y 4.
const Y_SHIFT: i32 = -64;

/// The cloud layer in the harness world, which sits lower than the real client's.
pub fn harness_cloud_layer() -> mako_render::clouds::CloudLayer {
    let layer = mako_render::clouds::MODERN_LAYER;
    mako_render::clouds::CloudLayer {
        height: layer.height + f64::from(Y_SHIFT),
        ..layer
    }
}
const TELEPORT_ID: i32 = 9000;
/// Sync Position flags that add to the place and the motion (x, y, z and their deltas).
const KEEP_PLACE_AND_MOTION: u32 = 0x01 | 0x02 | 0x04 | 0x20 | 0x40 | 0x80;
/// The hosted world's lowest block and its section count.
const MIN_Y: i32 = -64;
const SECTIONS: usize = 24;
const BIOME_CELLS: usize = 64;

/// The picture of the oracle's `palette` map: every colour code from 0 to 247 in 8 x 8 pixel
/// cells, left to right and top to bottom (`createMap` in the oracle's `Oracle.java`).
pub fn palette_colours() -> Vec<u8> {
    (0..128 * 128)
        .map(|i| {
            let (x, y) = (i % 128, i / 128);
            (((y / 8) * 16 + x / 8) % 248) as u8
        })
        .collect()
}

/// A map the oracle created: where it is centred, whether it tracks the player, and its markers.
struct HarnessMap {
    id: i32,
    scale: i8,
    centre: [f64; 2],
    tracking: bool,
    /// Not locked: the tooltip shows the scale line.
    unlocked: bool,
    /// (type id, world x, world z, turn in degrees)
    markers: Vec<(i32, f64, f64, f64)>,
}

/// The id of a map marker type by the oracle's name for it (`MapDecorationTypes` constants,
/// lower case), as in the Map Data packet.
fn marker_type(name: &str) -> Option<i32> {
    const COLOURS: [&str; 16] = [
        "white",
        "orange",
        "magenta",
        "light_blue",
        "yellow",
        "lime",
        "pink",
        "gray",
        "light_gray",
        "cyan",
        "purple",
        "blue",
        "brown",
        "green",
        "red",
        "black",
    ];
    if let Some(colour) = name.strip_prefix("banner_") {
        return COLOURS
            .iter()
            .position(|c| *c == colour)
            .map(|i| 10 + i as i32);
    }
    Some(match name {
        "player" => 0,
        "frame" => 1,
        "red_marker" => 2,
        "blue_marker" => 3,
        "target_x" => 4,
        "target_point" => 5,
        "player_off_map" => 6,
        "player_off_limits" => 7,
        "woodland_mansion" => 8,
        "ocean_monument" => 9,
        "red_x" => 26,
        _ => return None,
    })
}

/// A marker's packet form: the half-pixel offset from the map centre and the sixteenth turn
/// (the server's own rounding).
fn map_icon(kind: i32, x: f64, z: f64, rotation: f64, map: &HarnessMap) -> play_cb::MapIcon {
    let unit = f64::from(1u32 << map.scale.clamp(0, 4));
    let half = |d: f64| ((d - 0.0) / unit * 2.0 + 0.5) as i8;
    let turn = (rotation + if rotation < 0.0 { -8.0 } else { 8.0 }) * 16.0 / 360.0;
    play_cb::MapIcon {
        kind,
        x: half(x - map.centre[0]),
        z: half(z - map.centre[1]),
        direction: (turn as i8 & 15) as u8,
        name: None,
    }
}

fn palette_map(map: &HarnessMap, player: [f64; 3], yaw: f64) -> play_cb::MapItemData {
    let mut icons: Vec<play_cb::MapIcon> = map
        .markers
        .iter()
        .map(|&(kind, x, z, rotation)| map_icon(kind, x, z, rotation, map))
        .collect();
    if map.tracking {
        // The carrier's own marker comes last, so it is drawn on top.
        icons.push(map_icon(0, player[0], player[2], yaw, map));
    }
    let (id, scale) = (map.id, map.scale);
    play_cb::MapItemData {
        map_id: id,
        scale,
        locked: !map.unlocked,
        icons: Some(icons),
        patch: Some(play_cb::MapPatch {
            columns: 128,
            rows: 128,
            x: 0,
            y: 0,
            colors: palette_colours(),
        }),
    }
}

/// What the game hands the harness each frame.
pub struct FrameContext<'a> {
    pub entity_id: i32,
    pub items: &'a ItemRegistry,
    pub blocks: &'a BlockRegistry,
    /// The world as loaded so far.
    pub world: &'a World,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GameInput {
    /// A number key, 0 for the 1 key.
    Hotbar(u8),
    /// Wheel notches, positive away from the user; fractions add up.
    Wheel(f64),
    /// The middle mouse button went down.
    Middle,
}

fn game_inputs(ui: &Value) -> Vec<GameInput> {
    let codes = |key: &str| {
        ui[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
    };
    let mut inputs: Vec<GameInput> = codes("press")
        .filter_map(|code| u8::try_from(code - 49).ok().filter(|slot| *slot < 9))
        .map(GameInput::Hotbar)
        .collect();
    inputs.extend(ui["wheel"].as_f64().map(GameInput::Wheel));
    if codes("buttons_press").any(|button| button == 2) {
        inputs.push(GameInput::Middle);
    }
    inputs
}

/// What the game has to do this frame.
#[derive(Default)]
pub struct Frame {
    pub events: Vec<PlayEvent>,
    pub tab: bool,
    /// Hold the chat input open.
    pub chat: bool,
    /// The scenario sends whole chat packets: use the vanilla chat types in registry order.
    pub vanilla_chat_types: bool,
    /// The hosted world is not hardcore; the oracle's hardcore run needs the hardcore hearts.
    pub hardcore: bool,
    /// Save the frame under this name once it is drawn.
    pub shot: Option<String>,
    pub done: bool,
    /// Press E, as the oracle's `ui.open = "inventory"` does.
    pub open_inventory: bool,
    /// Press F3.
    pub toggle_debug: bool,
    /// Press F1.
    pub toggle_hud: bool,
    /// Left clicks at these GUI positions (the oracle's raw `ui.x`/`ui.y`, made absolute).
    pub clicks: Vec<(f32, f32)>,
    /// A held mouse on a screen without a panel: moved to a spot, or (`None`) let go.
    pub drags: Vec<Option<(f32, f32)>>,
    /// Left clicks on the inventory or crafting screen at positions relative to its panel's
    /// top left corner (the oracle's `ui.x` and `ui.y` there), for scenarios with `harness_recipes`.
    pub panel_clicks: Vec<(f32, f32)>,
    /// The button and shift key of this frame's `clicks` and `panel_clicks`.
    pub click_right: bool,
    pub click_shift: bool,
    /// The oracle's `ui.close` on the inventory screen.
    pub close_inventory: bool,
    /// Where the mouse rests from the panel's corner, on the screens of `harness_recipes`:
    /// the panel moves when the book opens.
    pub panel_hover: Option<(f32, f32)>,
    /// Clicks on an open container window, in GUI pixels of the whole screen.
    pub container_clicks: Vec<(f32, f32, bool)>,
    /// Keys and typed text for the open server screen (the oracle's `ui.key` and `ui.text`).
    pub keys: Vec<(winit::keyboard::KeyCode, Option<String>, Mods)>,
    /// Wheel notches for the open server screen (the oracle's `ui.scroll`, positive is up).
    pub scrolls: Vec<i32>,
    /// Game input with no screen open (the oracle's `ui.press` of the number keys, `ui.wheel`
    /// and `ui.buttons_press`).
    pub inputs: Vec<GameInput>,
    /// Where the mouse is (GUI pixels) for the frame: the oracle's mouse sits where the screen
    /// opened it, which a scenario states with `harness_cursor`.
    pub cursor: Option<(f32, f32)>,
    /// Open the pause menu or one of its options pages (the oracle's `ui.open` of `pause`,
    /// `options`, `chat_options`, `language`, `controls` or `keybinds`).
    pub menu: Option<String>,
    /// `ui.worlds`: the saved worlds the `worlds` screen lists.
    pub worlds: Vec<WorldFixture>,
    /// `ui.scroll`: wheel notches on the open pause menu screen, up positive.
    pub wheel: Option<i32>,
    /// Files dropped on the window (`ui.drop`, paths from the scenarios folder).
    pub dropped: Vec<PathBuf>,
    /// `harness_screenshot`: the file name of a screenshot saved now, for its chat line.
    pub screenshot_message: Option<String>,
    /// The real client's jump bar fill while riding (the harness presses no keys).
    pub jump_scale: Option<f32>,
    /// The real client's walk phase and bob amount before and at the last tick (`walkDistO`,
    /// `walkDist`, `bobO`, `bob`), for the shots that keep View Bobbing on.
    pub bob: Option<[f32; 4]>,
    /// The camel's dash rest the real client reported for this frame (0 when it is not resting).
    pub jump_cooldown: i64,
    /// The real client's game time at this frame, moved to our world's height (banners wave by
    /// block position), so the cloth is where the real one was.
    pub game_time: Option<f64>,
    /// The world time of the real shot, as the state file has it.
    pub real_time: Option<f64>,
    /// The real client's clock in milliseconds at the shot, which the item glint scrolls with.
    pub glint_millis: Option<f64>,
    /// The harness tick of this frame (20 a second from the first frame).
    pub tick: u32,
    /// Every swinging lid drawn at this openness (`mako_lid` in the shot's state file, which
    /// the real client does not write: a comparison puts it there).
    pub lid_openness: Option<f32>,
    /// The partial tick the real client drew the step's frame with, and where its camera was.
    pub partial_tick: Option<f32>,
    pub camera_pos: Option<[f64; 3]>,
    /// The attack key is held (the oracle's `L` in a step's `keys`).
    pub attack: bool,
    /// The use key is held (`U`).
    pub use_key: bool,
    pub sneak: bool,
    /// Jump (`J`), which also starts gliding.
    pub jump: bool,
    pub forward: bool,
    /// Sprint (`R`).
    pub sprint: bool,
    /// Back, left and right (`S`, `A`, `D`).
    pub strafe: [bool; 3],
    /// F5 presses at the start of this step.
    pub f5: u32,
    /// F1 at the start of this step.
    pub f1: bool,
    /// The resource packs are loaded again (the step's `reload`), as after a pack change.
    pub reload: bool,
    /// The download toast says this from now on (the step's `download`: a percentage of one
    /// pack, or -1 for a failed one).
    pub download: Option<i64>,
}

/// A saved world of a `worlds` scenario.
pub struct WorldFixture {
    pub folder: String,
    pub name: String,
    pub played: i64,
    pub creative: bool,
}

/// Copies the zips a pack screen scenario lists into the game's `resourcepacks` folder.
fn install_packs(from: &Path) -> Result<()> {
    let folder = mako_assets::MinecraftDir::locate()?.resource_pack_dir();
    std::fs::create_dir_all(&folder)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        std::fs::copy(entry.path(), folder.join(entry.file_name()))?;
    }
    Ok(())
}

fn world_fixtures(value: &Value) -> Vec<WorldFixture> {
    let text = |world: &Value, key: &str| world[key].as_str().unwrap_or_default().to_string();
    value
        .as_array()
        .into_iter()
        .flatten()
        .map(|world| WorldFixture {
            folder: text(world, "folder"),
            name: text(world, "name"),
            played: world["played"].as_i64().unwrap_or(0),
            creative: world["mode"].as_i64() == Some(1),
        })
        .collect()
}

struct Step {
    ticks: u32,
    attack: bool,
    use_key: bool,
    sneak: bool,
    jump: bool,
    forward: bool,
    sprint: bool,
    strafe: [bool; 3],
    f5: u32,
    f1: bool,
    reload: bool,
    download: Option<i64>,
    tab: bool,
    chat: bool,
    shot: Option<String>,
    /// The step turns the player to this yaw and pitch (either may stay as it was).
    look: Option<(Option<f32>, Option<f32>)>,
}

/// A screen the oracle opens: the player inventory, or a server side window.
enum Screen {
    Inventory,
    /// F3, as the oracle's `ui.open = "debug"` presses it.
    Debug,
    /// F1 (`ui.open = "hide_gui"`).
    HideGui,
    Window {
        kind: i32,
        title: String,
        items: Vec<(usize, String, i32)>,
        /// The first slot holds the scenario's book (`harness_book`).
        book: bool,
        /// Container data the server sends right after the contents (furnace progress,
        /// brewing time, enchantment costs, anvil cost), by property index.
        data: Vec<i16>,
    },
    Trade,
}

struct Timed {
    tick: u32,
    screen: Option<Screen>,
    menu: Option<String>,
    worlds: Vec<WorldFixture>,
    wheel: Option<i32>,
    dropped: Vec<PathBuf>,
    screenshot_message: Option<String>,
    click: Option<(f32, f32)>,
    /// `ui.mouse` `drag` (to a spot) or `release` (`None`).
    drag: Option<Option<(f32, f32)>>,
    /// The click above is a right click.
    click_right: bool,
    click_shift: bool,
    close: bool,
    /// `ui.centered`: the mouse events' x counts from the middle of the window and y from its top, in GUI
    /// pixels (screens without a panel: advancements, books).
    centered: bool,
    /// `ui.mouse` `move`: the mouse goes to this spot of the open 176x166 panel (the oracle moves the
    /// real pointer there so the frame shows the hover and tooltip).
    hover: Option<(f32, f32)>,
    /// `ui.key` (a GLFW key code) or `ui.text`.
    key: Option<(winit::keyboard::KeyCode, Option<String>, Mods)>,
    /// `ui.press`: keys pressed one after the other.
    presses: Vec<(winit::keyboard::KeyCode, Option<String>, Mods)>,
    /// `ui.scroll`: wheel notches for the open server screen.
    scroll: Option<i32>,
    inputs: Vec<GameInput>,
    commands: Vec<String>,
    /// Blocks the server sets at this tick (`server_block` events).
    blocks: Vec<([i32; 3], String)>,
    /// Block events the server sends at this tick (`server_block_event`: position, event, parameter).
    block_events: Vec<([i32; 3], String, u8, u8)>,
    /// Server screens the oracle's real server opens: `harness_dialog`, `harness_sign`,
    /// `harness_advancement` and `harness_open_book` events.
    screens: Vec<ScreenEvent>,
}

enum ScreenEvent {
    Dialog(Nbt),
    Sign {
        pos: [i32; 3],
        front: bool,
    },
    OpenBook,
    Advancement(Value),
    /// `harness_select_tab`: the tab the real server's last Select Advancements Tab named.
    SelectTab(String),
    /// `harness_slots`: `[{"slot": menu slot, "wire": hex of the real server's Set Slot packet
    /// body}]`, the stacks the oracle's `give` commands made, byte for byte.
    Slots(Vec<(String, String)>),
    /// `harness_server_links`: `[{"known": id | "label": text, "url": text}]`.
    ServerLinks(Value),
    /// `harness_player_chat`: the hex of the real server's Player Chat packet body (the echo of a line
    /// the real client sent), decoded and shown like any other chat packet.
    PlayerChat(String),
    /// `harness_chat_packets`: `[{"id": n, "wire": hex}]`, whole Play packets (system chat, player
    /// chat, disguised chat, delete chat) the real server sent, shown in order.
    ChatPackets(Vec<(i32, String)>),
    /// `harness_commands`: the command tree the real server sent, as
    /// `v774_command_line::nodes_from_json` reads it.
    Commands(Vec<mako_protocol::v774::play::CommandNode>),
    /// `harness_pack_offer`: `{forced, prompt}`, a resource pack push the consent screen asks about.
    PackOffer {
        forced: bool,
        prompt: Option<String>,
    },
    /// `harness_statistics`: the Award Statistics answer of a fresh player (no entries).
    Statistics,
    /// `harness_statistics` as a list of `[kind, name, value]` with kind one of mined, broken, crafted,
    /// used, picked_up, dropped, killed, killed_by: the packet's entries in that order.
    StatisticsOf(Value),
}

struct Start {
    position: [f64; 3],
    yaw: f32,
    pitch: f32,
}

struct BossBar {
    uuid: u128,
    title: Nbt,
    colour: i32,
    dividers: i32,
    value: f32,
    max: f32,
    shown: bool,
    /// Boss event flags: 1 darken the sky, 2 play boss music, 4 create world fog.
    flags: u8,
}

#[derive(Default)]
struct Names {
    entity_types: HashMap<String, i32>,
    effects: HashMap<String, i32>,
    attributes: HashMap<String, i32>,
}

pub struct Shots {
    /// A dimension change was replayed: the loading screen stays open.
    hold_loading: bool,
    /// `harness_hold_player`: the player does not move before the first step (the real run
    /// started the player only with the first step, after the world was in).
    hold_player: bool,
    /// `fall`: the player is in the air, so a step's `yaw` and `pitch` only turn it, as the
    /// oracle does, instead of putting it back at the start.
    falls: bool,
    scenario: String,
    dir: PathBuf,
    state_dir: Option<PathBuf>,
    steps: Vec<Step>,
    events: Vec<Timed>,
    boxes: Vec<([i32; 3], [i32; 3], String)>,
    start: Start,
    placed: bool,
    begin_pending: bool,
    /// Entities our `summon` commands made, so `kill` can remove them.
    spawned: Vec<i32>,
    /// The server's weather: what `weather` asked for and where the levels are on their way.
    weather: WeatherRamp,
    /// The time of day `time set` chose: sent again every frame, because our integrated server
    /// keeps its own clock and sends it once a second.
    time_pin: Option<i64>,
    next_entity_id: i32,
    setup: Vec<(String, u32, i32)>,
    armour: Vec<(usize, String)>,
    hotbar: Vec<(usize, String, i32)>,
    /// The scenario's off hand item.
    offhand: Option<String>,
    offhand_count: i32,
    /// The scenario's window, [`WINDOW`] without one.
    pub window: (u32, u32),
    /// Hotbar slots whose item a `custom_name` renames.
    hotbar_names: Vec<(usize, String)>,
    inventory: Vec<(usize, String, i32)>,
    /// `maps`: the maps the oracle created (id, scale), each with the palette picture.
    maps: Vec<HarnessMap>,
    /// Hotbar slots that hold a filled map, with the map id (`map_id` of a hotbar entry).
    hotbar_maps: Vec<(usize, i32)>,
    creative: bool,
    /// `harness_generated`: `{"seed": n, "radius": chunks}`, our own generator's land around
    /// the start instead of the empty world (no real frame matches it; it shows ours).
    generated: Option<(i64, i32)>,
    /// `harness_hardcore`: the oracle ran this scenario in a hardcore world.
    hardcore: bool,
    /// `harness_cursor`: where the oracle's mouse is (GUI pixels).
    cursor: Option<(f32, f32)>,
    panel_hover: Option<(f32, f32)>,
    /// `harness_recipes`: the oracle's `recipe give` unlocks the jar's recipes and its clicks are
    /// relative to the crafting screen's panel.
    recipes: bool,
    /// `harness_furnace_recipes`: `recipe give` unlocks the real furnace, blast furnace and
    /// smoker recipes (the oracle's own packet, `recipe-book-furnaces-1211.hex`).
    furnace_recipes: bool,
    /// `harness_furnace_book_open`: the furnace book starts open, as the oracle's saved world
    /// keeps it after an earlier scenario opened it.
    furnace_book_open: bool,
    /// `harness_unverified_toast`: the join shows the unverified chat toast (the harness's own
    /// world is singleplayer).
    unverified_toast: bool,
    book_click_shift: bool,
    clicks_made: usize,
    /// The furnace recipes of the harness's fake server, to answer a place click with the real
    /// server's ghost.
    furnace_displays: Vec<(i32, mako_protocol::v774::recipe_book::RecipeDisplay)>,
    /// A container window was opened by the scenario; its clicks count from the window's corner.
    window_opened: bool,
    /// The jar's crafting recipes, read the first time `recipe give` runs.
    recipe_book: Option<mako_integrated_server::v774::RecipeBook>,
    /// `options.txt` lines for the scenario's `options` and `language` (the oracle sets them
    /// through its options object).
    options_text: String,
    now_playing: Option<String>,
    /// Effects the last step's state put on the player, to remove the ones that ran out.
    effects_shown: Vec<i32>,
    /// Trades for the villager screen (`harness_offers`; the oracle gets them in its summon command).
    offers: Vec<Value>,
    /// Pages of the lectern's book (`harness_book`).
    book: Vec<String>,
    level: i32,
    xp: i32,
    window_id: i32,
    selected: i32,
    food: i32,
    names: Names,
    joined_at: Option<Instant>,
    started: bool,
    started_at: Option<Instant>,
    next_event: usize,
    step: usize,
    step_end: u32,
    /// Frames run since the scenario started (`harness_tick_clock`: one frame is one tick).
    frames_run: u32,
    waiting_for_shot: bool,
    /// When the scenario clock stopped for a screenshot, and the time it stood still so far: saving a
    /// frame can take seconds on a slow renderer, and the scenario's ticks must not run meanwhile.
    paused_since: Option<Instant>,
    paused: std::time::Duration,
    health: f32,
    bars: HashMap<String, BossBar>,
    objectives: HashMap<String, (String, i32)>,
    /// Display name and number format of each objective, resent with every update.
    objective_look: HashMap<String, (Nbt, Option<NumberFormat>)>,
    /// Score, display name and number format of each (owner, objective) entry.
    scores: HashMap<(String, String), ScoreLook>,
    team_colour: HashMap<String, i32>,
    team_visibility: HashMap<String, i32>,
    team_text: HashMap<String, (Nbt, Nbt)>,
    /// Entities our `summon` commands made: id, UUID, type and `Tags`, for `@e[...]` selectors.
    summoned: Vec<(i32, u128, String, Vec<String>)>,
    /// Where each summoned entity stood when it was made, for `ride`.
    summoned_at: HashMap<i32, [f64; 3]>,
    /// Summoned entities with a `UUID` of their own, which `tp @e[tag=..]` moves.
    with_uuid: Vec<i32>,
    /// The game mode id of the last `gamemode`, which a respawn keeps.
    game_mode: i8,
    /// The scenario's `mount`: the mob the player rides (type, feet, saddled) and, once it is
    /// spawned, its entity id.
    mount: Option<(String, [f64; 3], bool)>,
    mount_id: Option<i32>,
    /// Summon commands for the scenario's `entities`, which the oracle puts into its own
    /// world.
    listed_entities: Vec<String>,
    /// The level the last `xp set ... levels` gave, for the points that follow it.
    experience_level: i32,
    jump_scale: Option<f32>,
    bob: Option<[f32; 4]>,
    asleep: bool,
    jump_cooldown: i64,
    game_time: Option<f64>,
    real_time: Option<f64>,
    glint_millis: Option<f64>,
    lid_openness: Option<f32>,
    partial_tick: Option<f32>,
    camera_pos: Option<[f64; 3]>,
    /// `harness_normal_world`: the real run's world is not flat, and its scene stands far out in
    /// empty air. Our hosted world sends its chunks there only once the player is there, so the
    /// player goes ahead (`sent_ahead`) and the scene's blocks follow after them.
    normal_world: bool,
    sent_ahead: bool,
    /// `harness_view_distance`: the real run's render distance in chunks.
    view_distance: Option<i32>,
    player_name: String,
    /// `harness_death`: the death message and score the real server would send.
    death_message: Option<Nbt>,
    death_score: i32,
    /// Players the scenario's `server_fake_player` events added.
    fakes: Vec<Fake>,
    /// The team each named member joined, for `team leave`.
    team_of: HashMap<String, String>,
    /// The biome of every 4x4x4 cell of the chunks `fillbiome` changed (24 sections of 64
    /// cells, ids of the hosted server's biome registry); chunks not here are all plains.
    biome_cells: HashMap<(i32, i32), Vec<[i32; BIOME_CELLS]>>,
}

/// The yellow system line a vanilla server broadcasts when a player joins or leaves.
fn presence_line(name: &str, joined: bool) -> PlayEvent {
    let text = format!("{name} {} the game", if joined { "joined" } else { "left" });
    let json = serde_json::json!({"text": text, "color": "yellow"});
    PlayEvent::Chat {
        text,
        content: component(&json),
        action_bar: false,
    }
}

/// A second player on the oracle's server: what the real client gets from `server_fake_player`.
struct Fake {
    name: String,
    uuid: u128,
    /// The entity id once a teleport placed the player in the world.
    entity: Option<i32>,
    tags: Vec<String>,
    skin: Option<String>,
    slim: bool,
    hat: bool,
    /// The skin parts the real server's player has from the start (all shown with `hat`): the
    /// cape layer decides whether Dinnerbone and Grumm are drawn upside down.
    parts: i8,
    listed: bool,
    latency: i32,
    list_order: i32,
    list_name: Option<Nbt>,
}

/// The id a server in offline mode gives a player: the version 3 UUID of `OfflinePlayer:<name>`.
/// The `UUID:[I;a,b,c,d]` of a summon command.
fn summon_uuid(line: &str) -> Option<u128> {
    let list = line.split("UUID:[I;").nth(1)?.split(']').next()?;
    let mut parts = list.split(',').map(|part| part.trim().parse::<i32>().ok());
    let mut uuid = 0u128;
    for _ in 0..4 {
        uuid = uuid << 32 | u128::from(parts.next()?? as u32);
    }
    Some(uuid)
}

/// The uuid whose default skin (slim ari, index 1) is the oracle player's.
pub(crate) const ORACLE_OWN_UUID: u128 = 19;

pub(crate) fn offline_uuid(name: &str) -> u128 {
    let mut digest = md5(format!("OfflinePlayer:{name}").as_bytes());
    digest[6] = digest[6] & 0x0f | 0x30;
    digest[8] = digest[8] & 0x3f | 0x80;
    u128::from_be_bytes(digest)
}

/// Whether a `tp` or `kill` target (a name, or `@a[tag=x]` / `@e[tag=x]`) names this fake player.
fn fake_selected(fake: &Fake, target: &str) -> bool {
    if target.starts_with('@') {
        return target
            .split("tag=")
            .nth(1)
            .and_then(|t| t.split([',', ']']).next())
            .is_some_and(|tag| fake.tags.iter().any(|t| t == tag));
    }
    fake.name == target
}

/// MD5 (RFC 1321), only for `offline_uuid`.
fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4_294_967_296.0) as u32)
        .collect();
    let mut state: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let mut data = input.to_vec();
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&((input.len() as u64) * 8).to_le_bytes());
    for block in data.chunks(64) {
        let m: Vec<u32> = block
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let [mut a, mut b, mut c, mut d] = state;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let rotated = a
                .wrapping_add(f)
                .wrapping_add(k[i])
                .wrapping_add(m[g])
                .rotate_left(S[i]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(rotated);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (i, word) in state.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    out
}

/// What a score entry shows besides its owner: the score, a replacement name and a number format.
#[derive(Default, Clone)]
struct ScoreLook {
    score: i32,
    display: Option<Nbt>,
    format: Option<NumberFormat>,
}

/// `blank`, `fixed <json>` or `styled <json>` as the vanilla command spells them.
fn number_format(kind: &str, line: &str, from: usize) -> Result<Option<NumberFormat>> {
    Ok(match kind {
        "blank" => Some(NumberFormat::Blank),
        "fixed" => Some(NumberFormat::Fixed(component(
            &serde_json::from_str(rest(line, from)).context("number format JSON")?,
        ))),
        "styled" => Some(NumberFormat::Styled(component(
            &serde_json::from_str(rest(line, from)).context("number format JSON")?,
        ))),
        other => bail!("number format {other} is not supported"),
    })
}

/// The `equippable` component of `item[minecraft:equippable={...,camera_overlay:"id"}]`, for
/// the head slot.
fn camera_overlay_component(components: &str) -> Option<DataComponent> {
    let (_, rest) = components.split_once("camera_overlay:\"")?;
    let (id, _) = rest.split_once('"')?;
    let no_sound = || mako_protocol::v774::hud::SoundHolder::Registry(0);
    Some(DataComponent::Equippable(Box::new(
        mako_protocol::v774::slot::Equippable {
            slot: 4,
            sound: no_sound(),
            model: None,
            camera_overlay: Some(id.to_string()),
            allowed_entities: None,
            dispensable: true,
            swappable: true,
            damageable: true,
            equip_on_interact: false,
            shearable: false,
            shearing_sound: no_sound(),
        },
    )))
}

impl Shots {
    pub fn unverified_toast(&self) -> bool {
        self.unverified_toast
    }

    /// `MAKO_SHOT_SCENARIO` (a scenario file) and `MAKO_SHOT_DIR` (where the frames go) turn it on.
    /// The ghost the real server answers a place click with: the recipe's display, in the
    /// open window.
    pub fn ghost_for(
        &self,
        display_id: i32,
        container_id: i32,
    ) -> Option<recipe_cb::PlaceGhostRecipe> {
        let (_, display) = self
            .furnace_displays
            .iter()
            .find(|(id, _)| *id == display_id)?;
        Some(recipe_cb::PlaceGhostRecipe {
            container_id,
            display: display.clone(),
        })
    }

    pub fn from_env() -> Result<Option<Self>> {
        let Some(file) = std::env::var_os("MAKO_SHOT_SCENARIO") else {
            return Ok(None);
        };
        let dir = std::env::var_os("MAKO_SHOT_DIR").context("MAKO_SHOT_DIR is not set")?;
        let state_dir = std::env::var_os("MAKO_SHOT_STATE").map(PathBuf::from);
        let text = std::fs::read_to_string(&file)
            .with_context(|| format!("cannot read {}", Path::new(&file).display()))?;
        let scenarios = Path::new(&file).parent().and_then(Path::parent);
        let scenarios = scenarios.unwrap_or(Path::new(".")).to_path_buf();
        let json: Value = serde_json::from_str(&text).unwrap_or_default();
        if let Some(packs) = json["harness_packs"].as_str()
            && let Err(error) = install_packs(&scenarios.join(packs))
        {
            log::warn!("the scenario's resource packs are not installed: {error}");
        }
        Self::parse(&text, PathBuf::from(dir), state_dir, &scenarios).map(Some)
    }

    pub fn parse(
        text: &str,
        dir: PathBuf,
        state_dir: Option<PathBuf>,
        scenarios: &Path,
    ) -> Result<Self> {
        let json: Value = serde_json::from_str(text).context("the scenario is not JSON")?;
        let scenario = json["name"]
            .as_str()
            .context("the scenario has no name")?
            .to_string();
        let mut steps = Vec::new();
        for step in json["steps"]
            .as_array()
            .context("the scenario has no steps")?
        {
            steps.push(Step {
                ticks: step["ticks"].as_u64().context("a step needs ticks")? as u32,
                // `C` is one click of the attack key in the oracle's scenarios.
                attack: step["keys"]
                    .as_str()
                    .is_some_and(|k| k.contains(['L', 'C'])),
                use_key: step["keys"].as_str().is_some_and(|k| k.contains('U')),
                sneak: step["keys"].as_str().is_some_and(|k| k.contains('N')),
                jump: step["keys"].as_str().is_some_and(|k| k.contains('J')),
                reload: step["reload"].as_bool() == Some(true),
                download: step["download"].as_i64(),
                forward: step["keys"].as_str().is_some_and(|k| k.contains('W')),
                sprint: step["keys"].as_str().is_some_and(|k| k.contains('R')),
                strafe: ['S', 'A', 'D']
                    .map(|c| step["keys"].as_str().is_some_and(|k| k.contains(c))),
                f5: step["f5"].as_u64().unwrap_or(0) as u32,
                f1: step["f1"].as_bool().unwrap_or(false),
                tab: step["tab"].as_bool().unwrap_or(false),
                chat: step["chat"].as_bool().unwrap_or(false),
                shot: step["screenshot"].as_str().map(str::to_string),
                look: (step["yaw"].is_number() || step["pitch"].is_number()).then(|| {
                    (
                        step["yaw"].as_f64().map(|v| v as f32),
                        step["pitch"].as_f64().map(|v| v as f32),
                    )
                }),
            });
        }
        let mut events = Vec::new();
        // The oracle starts a `spectator` scenario in spectator mode.
        let spectate = (json["spectator"].as_bool() == Some(true))
            .then(|| serde_json::json!({"tick": 0, "commands": ["gamemode spectator @p", "harness_start"]}));
        for event in spectate
            .iter()
            .chain(json["events"].as_array().into_iter().flatten())
        {
            let mut commands: Vec<String> = event["commands"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str().map(str::to_string))
                .collect();
            commands.extend(event["command"].as_str().map(str::to_string));
            for (key, internal) in [
                ("client_waypoint", "waypoint_hex"),
                ("client_experience", "experience_hex"),
            ] {
                for hex in event[key].as_array().into_iter().flatten() {
                    if let Some(hex) = hex.as_str() {
                        commands.push(format!("{internal} {hex}"));
                    }
                }
            }
            // `server_swing` makes the tagged entities swing: an internal `swing <tag> <hand>`.
            if let Some(swing) = event["server_swing"].as_object() {
                commands.push(format!(
                    "swing {} {}",
                    swing.get("tag").and_then(Value::as_str).unwrap_or(""),
                    swing.get("hand").and_then(Value::as_str).unwrap_or("main"),
                ));
            }
            if event["server_fake_player"].is_object() {
                commands.push(format!("fake {}", event["server_fake_player"]));
            }
            if event["server_tab_list"].is_object() {
                commands.push(format!("tablist {}", event["server_tab_list"]));
            }
            let mut blocks: Vec<([i32; 3], String)> = event["server_block"]
                .as_object()
                .and_then(|b| {
                    let pos = b["pos"].as_array()?;
                    let at = |i: usize| pos.get(i).and_then(Value::as_i64).map(|v| v as i32);
                    Some(vec![(
                        [at(0)?, at(1)?, at(2)?],
                        b["state"].as_str().unwrap_or("minecraft:air").to_string(),
                    )])
                })
                .unwrap_or_default();
            let block_events: Vec<([i32; 3], String, u8, u8)> = event["server_block_event"]
                .as_object()
                .and_then(|b| {
                    let pos = b["pos"].as_array()?;
                    let at = |i: usize| pos.get(i).and_then(Value::as_i64).map(|v| v as i32);
                    Some(vec![(
                        [at(0)?, at(1)?, at(2)?],
                        b["block"].as_str()?.to_string(),
                        b["type"].as_u64().unwrap_or(1) as u8,
                        b["param"].as_u64().unwrap_or(1) as u8,
                    )])
                })
                .unwrap_or_default();
            let screen = if event["ui"]["open"].as_str() == Some("inventory") {
                Some(Screen::Inventory)
            } else if event["ui"]["open"].as_str() == Some("debug") {
                Some(Screen::Debug)
            } else if event["ui"]["open"].as_str() == Some("hide_gui") {
                Some(Screen::HideGui)
            } else if event["trade"].as_bool() == Some(true) {
                Some(Screen::Trade)
            } else if let Some(window) = event["open"].as_object() {
                let kind = match window
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("chest")
                {
                    "furnace" => 14,
                    "blast_furnace" => 10,
                    "smoker" => 22,
                    "dispenser" => 6,
                    "anvil" => 8,
                    "brewing" => 11,
                    "enchanting" => 13,
                    "hopper" => 16,
                    "smithing" => 21,
                    "loom" => 18,
                    "cartography" => 23,
                    "crafting" => 12,
                    "lectern" => 17,
                    _ => window.get("rows").and_then(Value::as_i64).unwrap_or(3) as i32 - 1,
                };
                let items = window
                    .get("items")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|s| {
                        // A damaged tool is written `item#damage`, split again in `open_window`.
                        if s["bundle"].is_array() || s["unbreakable"] == true {
                            return Some((
                                s["slot"].as_u64()? as usize,
                                format!("{}{WORN_MARK}{s}", s["item"].as_str()?),
                                s["count"].as_i64().unwrap_or(1) as i32,
                            ));
                        }
                        let item = match (s["damage"].as_i64(), s["map_id"].as_i64()) {
                            (Some(damage), _) => format!("{}#{damage}", s["item"].as_str()?),
                            // A filled map is written `item@id`, split again in `open_window`.
                            (None, Some(map)) => format!("{}@{map}", s["item"].as_str()?),
                            _ => s["item"].as_str()?.to_string(),
                        };
                        // A trim is written `item%pattern/material`, dyed leather `item^colour`.
                        let item = match (
                            s["trim_pattern"].as_str(),
                            s["trim_material"].as_str(),
                            s["dyed_color"].as_i64(),
                        ) {
                            (Some(pattern), Some(material), _) => {
                                format!("{item}%{pattern}/{material}")
                            }
                            (_, _, Some(colour)) => format!("{item}^{colour}"),
                            _ => item,
                        };
                        Some((
                            s["slot"].as_u64()? as usize,
                            item,
                            s["count"].as_i64().unwrap_or(1) as i32,
                        ))
                    })
                    .collect();
                Some(Screen::Window {
                    kind,
                    title: window
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("Container")
                        .to_string(),
                    items,
                    book: window.get("held_item").and_then(Value::as_bool) == Some(true),
                    data: window
                        .get("data")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|v| v.as_i64().unwrap_or(0) as i16)
                        .collect(),
                })
            } else {
                None
            };
            if let Some(item) = event["cooldown"]["item"].as_str() {
                let ticks = event["cooldown"]["ticks"].as_i64().unwrap_or(0);
                commands.push(format!("cooldown {item} {ticks}"));
            }
            if event["server_close"].as_bool() == Some(true) {
                commands.push("server_close".into());
            }
            if event["respawn"].as_bool() == Some(true) {
                commands.push("respawn".into());
            }
            // The oracle changes the game mode through the server, not by a command.
            if let Some(mode) = event["gamemode"].as_str() {
                commands.push(format!("gamemode {mode}"));
            }
            if let Some(slot) = event["held_slot"].as_i64() {
                commands.push(format!("held_slot {slot}"));
            }
            let menu = event["ui"]["open"]
                .as_str()
                .filter(|name| {
                    name.starts_with("credits_roll_")
                        || name.starts_with("mod_menu:")
                        || matches!(
                            *name,
                            // F3+B and F3+G, which the real client's recording cannot press.
                            "f3_advanced"
                                | "f3_hitboxes"
                                | "f3_chunk_borders"
                                | "f3_switcher"
                                | "pause"
                                | "pause_online"
                                | "options"
                                | "options_online"
                                | "chat_options"
                                | "language"
                                | "controls"
                                | "keybinds"
                                | "credits"
                                | "packs"
                                | "packs_prog"
                                | "worlds"
                                | "advancements"
                        )
                })
                .map(str::to_string)
                .or_else(|| {
                    (event["harness_quill"].as_bool() == Some(true)).then(|| "quill".to_string())
                });
            let worlds = world_fixtures(&event["ui"]["worlds"]);
            let wheel = event["ui"]["scroll"].as_i64().map(|v| v as i32);
            let screenshot_message = event["harness_screenshot"].as_str().map(String::from);
            let click = (event["ui"]["mouse"].as_str() == Some("press"))
                .then(|| Some((event["ui"]["x"].as_f64()?, event["ui"]["y"].as_f64()?)))
                .flatten()
                .map(|(x, y)| (x as f32, y as f32));
            let drag = match event["ui"]["mouse"].as_str() {
                Some("drag") => event["ui"]["x"]
                    .as_f64()
                    .zip(event["ui"]["y"].as_f64())
                    .map(|(x, y)| Some((x as f32, y as f32))),
                Some("release") => Some(None),
                _ => None,
            };
            let click_right = event["ui"]["button"].as_i64() == Some(1);
            let click_shift = event["ui"]["shift"].as_bool() == Some(true);
            let close = event["ui"]["close"].as_str() == Some("escape");
            let hover = (event["ui"]["mouse"].as_str() == Some("move"))
                .then(|| Some((event["ui"]["x"].as_f64()?, event["ui"]["y"].as_f64()?)))
                .flatten()
                .map(|(x, y)| (x as f32, y as f32));
            let mods = Mods {
                ctrl: event["ui"]["ctrl"].as_bool() == Some(true),
                shift: event["ui"]["shift"].as_bool() == Some(true),
            };
            let key = if let Some(text) = event["ui"]["text"].as_str() {
                Some((winit::keyboard::KeyCode::KeyA, Some(text.to_string()), mods))
            } else {
                event["ui"]["key"]
                    .as_i64()
                    .and_then(glfw_key)
                    .map(|k| (k, None, mods))
            };
            let scroll = event["ui"]["scroll"].as_f64().map(|v| v.round() as i32);
            let inputs = game_inputs(&event["ui"]);
            let presses: Vec<_> = event["ui"]["press"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_i64().and_then(glfw_key))
                .map(|k| (k, None, mods))
                .collect();
            let mut screens = Vec::new();
            if let Some(dialog) = event.get("harness_dialog").filter(|d| d.is_object()) {
                screens.push(ScreenEvent::Dialog(json_nbt(dialog)));
            }
            if let Some(sign) = event["harness_sign"].as_object() {
                let at = |i: usize| {
                    sign.get("pos")
                        .and_then(|p| p.get(i))
                        .and_then(Value::as_i64)
                        .unwrap_or(0) as i32
                };
                // `state`: the sign block under the editor (the real client placed it by use), which picks the
                // wood and the standing or hanging layout.
                if let Some(state) = sign.get("state").and_then(Value::as_str) {
                    blocks.push(([at(0), at(1), at(2)], state.to_string()));
                }
                screens.push(ScreenEvent::Sign {
                    pos: [at(0), at(1), at(2)],
                    front: sign.get("front").and_then(Value::as_bool).unwrap_or(true),
                });
            }
            if event["harness_open_book"].as_bool() == Some(true) {
                screens.push(ScreenEvent::OpenBook);
            }
            if event["harness_server_links"].is_array() {
                screens.push(ScreenEvent::ServerLinks(
                    event["harness_server_links"].clone(),
                ));
            }
            if event["harness_statistics"].as_bool() == Some(true) {
                screens.push(ScreenEvent::Statistics);
            }
            if event["harness_statistics"].is_array() {
                screens.push(ScreenEvent::StatisticsOf(
                    event["harness_statistics"].clone(),
                ));
            }
            if let Some(offer) = event["harness_pack_offer"].as_object() {
                screens.push(ScreenEvent::PackOffer {
                    forced: offer
                        .get("forced")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    prompt: offer
                        .get("prompt")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                });
            }
            if let Some(list) = event["harness_chat_packets"].as_array() {
                screens.push(ScreenEvent::ChatPackets(
                    list.iter()
                        .filter_map(|p| {
                            Some((
                                i32::try_from(p["id"].as_i64()?).ok()?,
                                p["wire"].as_str()?.to_string(),
                            ))
                        })
                        .collect(),
                ));
            }
            if event["harness_commands"].is_array() {
                screens.push(ScreenEvent::Commands(
                    crate::v774_command_line::nodes_from_json(&event["harness_commands"]),
                ));
            }
            if let Some(wire) = event["harness_player_chat"].as_str() {
                screens.push(ScreenEvent::PlayerChat(wire.to_string()));
            }
            if event["harness_advancement"].is_object() {
                screens.push(ScreenEvent::Advancement(
                    event["harness_advancement"].clone(),
                ));
            }
            if let Some(list) = event["harness_slots"].as_array() {
                screens.push(ScreenEvent::Slots(
                    list.iter()
                        .filter_map(|entry| {
                            Some((
                                entry["wire"].as_str()?.to_string(),
                                entry["slot"].to_string(),
                            ))
                        })
                        .collect(),
                ));
            }
            if let Some(tab) = event["harness_select_tab"].as_str() {
                screens.push(ScreenEvent::SelectTab(tab.to_string()));
            }
            if !commands.is_empty()
                || !blocks.is_empty()
                || !block_events.is_empty()
                || !screens.is_empty()
                || screen.is_some()
                || menu.is_some()
                || wheel.is_some()
                || screenshot_message.is_some()
                || event["ui"]["drop"].is_array()
                || click.is_some()
                || drag.is_some()
                || hover.is_some()
                || key.is_some()
                || !presses.is_empty()
                || !inputs.is_empty()
                || scroll.is_some()
                || close
            {
                events.push(Timed {
                    tick: event["tick"].as_u64().unwrap_or(0) as u32,
                    screen,
                    menu,
                    worlds,
                    wheel,
                    dropped: event["ui"]["drop"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(|name| scenarios.join(name))
                        .collect(),
                    screenshot_message,
                    centered: event["ui"]["centered"].as_bool() == Some(true),
                    click,
                    drag,
                    click_right,
                    click_shift,
                    close,
                    hover,
                    key,
                    presses,
                    scroll,
                    inputs,
                    commands,
                    blocks,
                    block_events,
                    screens,
                });
            }
        }
        events.sort_by_key(|e| e.tick);
        let int3 = |v: &Value| -> Option<[i32; 3]> {
            let a = v.as_array()?;
            Some([
                a.first()?.as_i64()? as i32,
                a.get(1)?.as_i64()? as i32,
                a.get(2)?.as_i64()? as i32,
            ])
        };
        let boxes = json["blocks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| {
                Some((
                    int3(&b["from"])?,
                    int3(&b["to"])?,
                    b["state"].as_str()?.to_string(),
                ))
            })
            .collect();
        let start = Start {
            position: ["x", "y", "z"].map(|k| json["start"][k].as_f64().unwrap_or(0.0)),
            yaw: json["start"]["yaw"].as_f64().unwrap_or(0.0) as f32,
            pitch: json["start"]["pitch"].as_f64().unwrap_or(0.0) as f32,
        };
        let items = |key: &str| -> Vec<(usize, String, i32)> {
            json[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| {
                    // `"components": {"lodestone_tracker": {"dimension": .., "pos": [x, y, z]}}`
                    let tracker = &s["components"]["lodestone_tracker"];
                    let lodestone = tracker["pos"].as_array().and_then(|pos| {
                        Some(format!(
                            "{LODESTONE_MARK}{}|{}|{}|{}",
                            tracker["dimension"]
                                .as_str()
                                .unwrap_or("minecraft:overworld"),
                            pos.first()?.as_i64()?,
                            pos.get(1)?.as_i64()?,
                            pos.get(2)?.as_i64()?
                        ))
                    });
                    Some((
                        s["slot"].as_u64()? as usize,
                        if is_worn(s) {
                            format!("{}{WORN_MARK}{s}", s["item"].as_str()?)
                        } else if let Some(mark) = lodestone {
                            format!("{}{mark}", s["item"].as_str()?)
                        } else {
                            s["item"].as_str()?.to_string()
                        },
                        s["count"].as_i64().unwrap_or(1) as i32,
                    ))
                })
                .collect()
        };
        let armour = items("armor")
            .into_iter()
            .map(|(slot, item, _)| (slot, item))
            .collect();
        let setup = json["effects"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| {
                Some((
                    e["effect"].as_str()?.to_string(),
                    e["amplifier"].as_u64().unwrap_or(0) as u32,
                    e["duration"].as_i64().unwrap_or(1_000_000) as i32,
                ))
            })
            .collect();
        let normal_world = json["harness_normal_world"].as_bool().unwrap_or(false);
        let view_distance = json["harness_view_distance"].as_i64().map(|n| n as i32);
        // Models are picked by position: pick them as at the oracle's height.
        mako_render::v774::models::PICK_Y_OFFSET
            .store(-Y_SHIFT, std::sync::atomic::Ordering::Relaxed);
        Ok(Self {
            hold_loading: false,
            hold_player: json["harness_hold_player"].as_bool().unwrap_or(false),
            falls: json["fall"].as_bool().unwrap_or(false),
            scenario,
            dir,
            state_dir,
            steps,
            events,
            boxes,
            start,
            normal_world,
            sent_ahead: false,
            view_distance,
            placed: false,
            begin_pending: false,
            spawned: Vec::new(),
            next_entity_id: 1000,
            setup,
            armour,
            hotbar: items("hotbar"),
            offhand: json["offhand"]["item"].as_str().map(|item| {
                if is_worn(&json["offhand"]) {
                    format!("{item}{WORN_MARK}{}", json["offhand"])
                } else {
                    item.to_string()
                }
            }),
            offhand_count: json["offhand"]["count"].as_i64().unwrap_or(1) as i32,
            window: match (json["window"][0].as_u64(), json["window"][1].as_u64()) {
                (Some(width), Some(height)) => (width as u32, height as u32),
                _ => WINDOW,
            },
            hotbar_names: json["hotbar"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter_map(|e| {
                    let slot = usize::try_from(e["slot"].as_u64()?).ok()?;
                    Some((slot, e["custom_name"].as_str()?.to_string()))
                })
                .collect(),
            inventory: items("inventory"),
            maps: json["maps"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    Some(HarnessMap {
                        id: i32::try_from(m["id"].as_i64()?).ok()?,
                        scale: m["scale"].as_i64().unwrap_or(0) as i8,
                        centre: [
                            m["x"].as_f64().unwrap_or(0.0),
                            m["z"].as_f64().unwrap_or(0.0),
                        ],
                        tracking: m["tracking"].as_bool().unwrap_or(false),
                        unlocked: m["unlocked"].as_bool().unwrap_or(false),
                        markers: m["decorations"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|d| {
                                Some((
                                    marker_type(d["type"].as_str()?)?,
                                    d["x"].as_f64()?,
                                    d["z"].as_f64()?,
                                    d["rotation"].as_f64().unwrap_or(0.0),
                                ))
                            })
                            .collect(),
                    })
                })
                .collect(),
            hotbar_maps: json["hotbar"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| {
                    Some((
                        usize::try_from(e["slot"].as_u64()?).ok()?,
                        i32::try_from(e["map_id"].as_i64()?).ok()?,
                    ))
                })
                .collect(),
            creative: json["creative"].as_bool().unwrap_or(false),
            generated: json["harness_generated"]["seed"].as_i64().map(|seed| {
                let radius = json["harness_generated"]["radius"].as_i64().unwrap_or(4);
                (seed, radius.clamp(0, 12) as i32)
            }),
            hardcore: json["harness_hardcore"].as_bool().unwrap_or(false),
            recipes: json["harness_recipes"].as_bool().unwrap_or(false),
            furnace_recipes: json["harness_furnace_recipes"].as_bool().unwrap_or(false),
            furnace_displays: Vec::new(),
            book_click_shift: json["harness_book_click_shift"].as_bool().unwrap_or(false),
            clicks_made: 0,
            furnace_book_open: json["harness_furnace_book_open"].as_bool().unwrap_or(false),
            unverified_toast: json["harness_unverified_toast"].as_bool().unwrap_or(false),
            window_opened: false,
            recipe_book: None,
            panel_hover: None,
            cursor: json["harness_cursor"]
                .as_array()
                .and_then(|c| Some((c.first()?.as_f64()? as f32, c.get(1)?.as_f64()? as f32))),
            now_playing: json["harness_now_playing"].as_str().map(String::from),
            options_text: {
                let mut text = String::new();
                for part in json["hide_parts"].as_array().into_iter().flatten() {
                    if let Some(part) = part.as_str() {
                        text.push_str(&format!("modelPart_{part}:false\n"));
                    }
                }
                for (key, value) in json["options"].as_object().into_iter().flatten() {
                    if let Some(on) = value.as_bool() {
                        text.push_str(&format!("{key}:{on}\n"));
                    } else if let Some(number) = value.as_f64() {
                        match key.as_str() {
                            "mainHand" if number == 0.0 => text.push_str("mainHand:left\n"),
                            "cloudStatus" => {
                                let saved = match number as u8 {
                                    0 => "false",
                                    1 => "fast",
                                    _ => "true",
                                };
                                text.push_str(&format!("renderClouds:{saved}\n"));
                            }
                            _ => text.push_str(&format!("{key}:{number}\n")),
                        }
                    }
                }
                if let Some(yaw) = json["harness_vex_wing_yaw"].as_f64() {
                    mako_render::v774::mob_models::VEX_WING_YAW_PIN
                        .store((yaw as f32).to_bits(), std::sync::atomic::Ordering::Relaxed);
                }
                if let Some(angle) = json["harness_vex_wing"].as_f64() {
                    mako_render::v774::mob_models::VEX_WING_PIN.store(
                        (angle as f32).to_bits(),
                        std::sync::atomic::Ordering::Relaxed,
                    );
                }
                // Fitting only: the smithing stand's arm angles in degrees, right then left (x, y, z).
                if let Some(angles) = json["harness_stand_arms"].as_array() {
                    let mut set = [0.0_f32; 6];
                    for (slot, value) in set.iter_mut().zip(angles) {
                        *slot = value.as_f64().unwrap_or(0.0) as f32;
                    }
                    if let Ok(mut arms) = crate::v774_gui_stand::ARMS.lock() {
                        *arms = Some(set);
                    }
                }
                // Entity animation follows harness ticks, not the wall clock (slow frames do not
                // push an animation phase ahead).
                if json["harness_tick_clock"].as_bool().unwrap_or(false) {
                    crate::v774_game::entities::SHOT_TICK_CLOCK
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
                if normal_world {
                    crate::v774_game::entities::SHOT_SKY_LIFT
                        .store(-Y_SHIFT, std::sync::atomic::Ordering::Relaxed);
                }
                if let Some(chunks) = view_distance {
                    text.push_str(&format!("renderDistance:{chunks}\n"));
                }
                // Only for layer pairing shots: pin one warden spots layer.
                if let Some(force) = json["harness_spot_force"].as_u64() {
                    crate::v774_game::entities::SPOT_FORCE
                        .store(force as u8, std::sync::atomic::Ordering::Relaxed);
                }
                // The real client's default brightness is 0.5; ours starts at 0 (Moody) like 1.8.9.
                if let Some(gamma) = json["harness_gamma"].as_f64() {
                    text.push_str(&format!("gamma:{gamma}\n"));
                }
                if let Some(code) = json["language"].as_str() {
                    text.push_str(&format!("lang:{code}\n"));
                }
                text
            },
            effects_shown: Vec::new(),
            offers: json["harness_offers"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
            book: json["harness_book"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p.as_str().map(str::to_string))
                .collect(),
            level: json["harness_level"].as_i64().unwrap_or(5) as i32,
            xp: json["harness_xp"].as_i64().unwrap_or(0) as i32,
            window_id: 0,
            selected: json["selected"].as_i64().unwrap_or(0) as i32,
            food: json["food"].as_i64().unwrap_or(20) as i32,
            names: Names::default(),
            joined_at: None,
            started: false,
            started_at: None,
            next_event: 0,
            step: 0,
            step_end: 0,
            frames_run: 0,
            waiting_for_shot: false,
            paused_since: None,
            paused: std::time::Duration::ZERO,
            health: 20.0,
            bars: HashMap::new(),
            objectives: HashMap::new(),
            objective_look: HashMap::new(),
            scores: HashMap::new(),
            team_colour: HashMap::new(),
            team_visibility: HashMap::new(),
            team_text: HashMap::new(),
            summoned: Vec::new(),
            summoned_at: HashMap::new(),
            with_uuid: Vec::new(),
            game_mode: 0,
            weather: WeatherRamp::default(),
            time_pin: None,
            listed_entities: listed_entities(&json),
            experience_level: 0,
            mount: json["mount"]["name"].as_str().map(|name| {
                let at = |key: &str| json["mount"][key].as_f64().unwrap_or(0.0);
                (
                    name.to_string(),
                    [at("x"), at("y"), at("z")],
                    json["mount"]["saddled"].as_bool().unwrap_or(false),
                )
            }),
            mount_id: None,
            jump_scale: None,
            bob: None,
            asleep: false,
            jump_cooldown: 0,
            game_time: None,
            real_time: None,
            glint_millis: None,
            lid_openness: None,
            partial_tick: None,
            camera_pos: None,
            player_name: String::new(),
            death_message: json["harness_death"].get("message").map(json_nbt),
            death_score: json["harness_death"]["score"].as_i64().unwrap_or(0) as i32,
            fakes: Vec::new(),
            team_of: HashMap::new(),
            biome_cells: HashMap::new(),
        })
    }

    /// `options.txt` lines the scenario sets before the game starts.
    pub fn options_text(&self) -> &str {
        &self.options_text
    }

    /// The track title of the toast a scenario holds on screen.
    pub fn now_playing(&self) -> Option<&str> {
        self.now_playing.as_deref()
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn file_for(&self, shot: &str) -> PathBuf {
        self.dir.join(format!("{}-{shot}.png", self.scenario))
    }

    /// Whether the loading screen must stay open (a replayed dimension change).
    pub fn holds_loading(&self) -> bool {
        self.hold_loading
    }

    /// Whether the player stays where it is until the first step starts.
    pub fn holds_player(&self) -> bool {
        self.hold_player && !self.started
    }

    /// The join happened: the countdown to the first tick starts.
    pub fn joined(&mut self, name: &str) {
        self.joined_at.get_or_insert_with(Instant::now);
        self.player_name = name.to_string();
    }

    /// The frame was saved (or could not be): the next step may start.
    pub fn shot_saved(&mut self) {
        self.waiting_for_shot = false;
    }

    /// Looks up registry ids by name from the client's own registries report.
    pub fn load_names(&mut self, report: &Path) -> Result<()> {
        let mut lists = ReportNames::from_file(
            report,
            &[
                "minecraft:entity_type",
                "minecraft:attribute",
                "minecraft:mob_effect",
            ],
        )
        .context("cannot read the registries report")?;
        let effects = lists.pop().unwrap_or_default();
        let attributes = lists.pop().unwrap_or_default();
        let invert = |names: &ReportNames| -> HashMap<String, i32> {
            (0..names.len() as i32)
                .filter_map(|id| Some((names.name(id)?.to_string(), id)))
                .collect()
        };
        let entity_types = lists.pop().unwrap_or_default();
        self.names = Names {
            entity_types: invert(&entity_types),
            effects: invert(&effects),
            attributes: invert(&attributes),
        };
        Ok(())
    }

    /// The entity type names of the client's own report, in id order.
    pub fn entity_type_names(&self) -> Vec<String> {
        let mut names: Vec<(&i32, &String)> = self
            .names
            .entity_types
            .iter()
            .map(|(n, i)| (i, n))
            .collect();
        names.sort();
        names.into_iter().map(|(_, n)| n.clone()).collect()
    }

    /// What the debug screen adds to the player's height to show the oracle's coordinates (the
    /// harness world sits `Y_SHIFT` blocks below the oracle's).
    pub fn debug_y_offset(&self) -> f64 {
        -f64::from(Y_SHIFT)
    }

    fn pinned_time(&self) -> Option<PlayEvent> {
        self.time_pin.map(|time_of_day| {
            PlayEvent::Time(play_cb::UpdateTime {
                world_age: 0,
                time_of_day,
                tick_day_time: false,
            })
        })
    }

    /// One frame: the events whose tick came, whether Tab is held, and a screenshot request.
    pub fn frame(&mut self, now: Instant, ctx: &FrameContext) -> Frame {
        let (entity_id, items) = (ctx.entity_id, ctx.items);
        let mut frame = Frame {
            cursor: self.cursor,
            panel_hover: self.panel_hover,
            hardcore: self.hardcore,
            ..Frame::default()
        };
        let Some(joined) = self.joined_at else {
            return frame;
        };
        if !self.placed {
            if ctx.world.is_empty() {
                return frame;
            }
            if self.normal_world && !self.scene_loaded(ctx.world) {
                if !self.sent_ahead {
                    self.sent_ahead = true;
                    frame.events.push(self.start_position());
                }
                return frame;
            }
            self.placed = true;
            self.place_world(ctx, &mut frame.events);
            return frame;
        }
        if self.waiting_for_shot {
            self.paused_since.get_or_insert(now);
        } else if let Some(since) = self.paused_since.take() {
            self.paused += now.saturating_duration_since(since);
        }
        if now < joined + SETTLE || self.waiting_for_shot {
            frame.events.extend(self.pinned_time());
            frame.tab = self.step < self.steps.len() && self.steps[self.step].tab;
            frame.chat = self.step < self.steps.len() && self.steps[self.step].chat;
            return frame;
        }
        if !self.started {
            self.started = true;
            self.started_at = Some(now);
            self.step_end = self.steps.first().map_or(0, |s| s.ticks);
            self.setup_events(entity_id, (items, ctx.blocks), &mut frame.events);
            self.begin_pending = true;
        }
        let tick = (now - self.started_at.unwrap_or(now))
            .saturating_sub(self.paused)
            .as_millis() as u32
            / TICK.as_millis() as u32;
        // A slow renderer can take longer than a step for one frame: the events of the next step must
        // not fire before the screenshot of this one is taken, and a step ends on its own tick.
        // With the harness tick clock every frame is exactly one tick: no tick is skipped by a
        // slow frame, so every recorded position update lands on its own tick.
        let tick = if crate::v774_game::entities::SHOT_TICK_CLOCK
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            let own = self.frames_run;
            self.frames_run += 1;
            own
        } else {
            tick
        };
        let tick = tick.min(self.step_end.saturating_sub(1));
        frame.tick = tick;
        while self.next_event < self.events.len() && self.events[self.next_event].tick <= tick {
            let commands = self.events[self.next_event].commands.clone();
            for (at, state) in self.events[self.next_event].blocks.clone() {
                frame
                    .events
                    .extend(Self::block_event(ctx.blocks, at, &state));
            }
            for (at, block, kind, param) in self.events[self.next_event].block_events.clone() {
                frame
                    .events
                    .extend(Self::block_action(ctx.blocks, at, &block, kind, param));
            }
            self.next_event += 1;
            let screen = self.events[self.next_event - 1].screen.take();
            if let Some(menu) = self.events[self.next_event - 1].menu.take() {
                frame.menu = Some(menu);
                frame.worlds = std::mem::take(&mut self.events[self.next_event - 1].worlds);
            }
            frame.wheel = self.events[self.next_event - 1].wheel.or(frame.wheel);
            frame
                .dropped
                .append(&mut self.events[self.next_event - 1].dropped);
            frame.screenshot_message = self.events[self.next_event - 1].screenshot_message.take();
            let centered = self.events[self.next_event - 1].centered;
            let middle = WINDOW.0 as f32 / f32::from(GUI_SCALE) / 2.0;
            frame.close_inventory |= self.events[self.next_event - 1].close;
            // An open book pushes a 176x166 window 77 to the right.
            // `harness_book_click_shift`: the first click opens the book, the later ones
            // count from the window the open book pushed to the right.
            let shift = if self.furnace_book_open || self.clicks_made > 0 && self.book_click_shift {
                77.0
            } else {
                0.0
            };
            if let Some(click) = self.events[self.next_event - 1].click {
                frame.click_right = self.events[self.next_event - 1].click_right;
                frame.click_shift = self.events[self.next_event - 1].click_shift;
                if self.window_opened {
                    // A 176x166 window, centred in the 427x240 GUI with integer halves.
                    self.clicks_made += 1;
                    frame.container_clicks.push((
                        125.0 + shift + click.0,
                        37.0 + click.1,
                        self.events[self.next_event - 1].click_right,
                    ));
                } else if centered {
                    frame.clicks.push((middle + click.0, click.1));
                } else if self.recipes || !self.creative {
                    // The oracle's x and y are relative to the panel's corner; only the creative
                    // panel (195x136 in the 427x240 GUI) is clicked this way.
                    frame.panel_clicks.push(click);
                } else {
                    frame.clicks.push((click.0 + 116.0, click.1 + 52.0));
                }
            }
            if centered && let Some(drag) = self.events[self.next_event - 1].drag {
                frame.drags.push(drag.map(|(x, y)| (middle + x, y)));
            }
            if let Some((x, y)) = self.events[self.next_event - 1].hover {
                // The 176x166 panel is centred in the 427x240 GUI with integer halves, the
                // creative panel is 195x136.
                let at = if centered {
                    (middle + x, y)
                } else if self.creative && !self.window_opened {
                    (116.0 + x, 52.0 + y)
                } else if self.window_opened {
                    (125.0 + shift + x, 37.0 + y)
                } else {
                    (125.0 + x, 37.0 + y)
                };
                self.cursor = Some(at);
                frame.cursor = Some(at);
                self.panel_hover =
                    (self.recipes && !centered && !self.window_opened).then_some((x, y));
            }
            if let Some(key) = self.events[self.next_event - 1].key.take() {
                frame.keys.push(key);
            }
            frame
                .keys
                .append(&mut self.events[self.next_event - 1].presses);
            if let Some(notches) = self.events[self.next_event - 1].scroll.take() {
                frame.scrolls.push(notches);
            }
            frame
                .inputs
                .append(&mut self.events[self.next_event - 1].inputs);
            let screens = std::mem::take(&mut self.events[self.next_event - 1].screens);
            for event in screens {
                frame.vanilla_chat_types |= matches!(event, ScreenEvent::ChatPackets(_));
                frame.events.extend(self.screen_event(event, items));
            }
            match screen {
                Some(Screen::Inventory) => frame.open_inventory = true,
                Some(Screen::Debug) => frame.toggle_debug = true,
                Some(Screen::HideGui) => frame.toggle_hud = true,
                Some(screen) => {
                    self.window_opened = true;
                    self.open_window(screen, items, &mut frame.events);
                }
                None => {}
            }
            for command in commands {
                match self.command(&command, entity_id, (items, ctx.blocks)) {
                    Ok(mut events) => frame.events.append(&mut events),
                    Err(error) => log::warn!("shot scenario command {command:?}: {error:#}"),
                }
            }
        }
        frame.events.extend(self.weather.advance(tick));
        frame.events.extend(self.pinned_time());
        // The oracle's numbers for a step go in after the commands, so a command that replays
        // an effect cannot undo them, and never in the frame that takes the previous step's shot.
        if self.begin_pending {
            self.begin_pending = false;
            frame.f5 = self.steps.get(self.step).map_or(0, |step| step.f5);
            frame.f1 = self.steps.get(self.step).is_some_and(|step| step.f1);
            frame.reload = self.steps.get(self.step).is_some_and(|step| step.reload);
            frame.download = self.steps.get(self.step).and_then(|step| step.download);
            self.begin_step(entity_id, &mut frame.events);
        }
        frame.jump_scale = self.jump_scale;
        frame.bob = self.bob;
        frame.jump_cooldown = self.jump_cooldown;
        frame.game_time = self.game_time;
        frame.real_time = self.real_time;
        frame.glint_millis = self.glint_millis;
        frame.lid_openness = self.lid_openness;
        frame.partial_tick = self.partial_tick;
        frame.camera_pos = self.camera_pos;
        let Some(step) = self.steps.get(self.step) else {
            frame.done = true;
            return frame;
        };
        frame.tab = step.tab;
        frame.chat = step.chat;
        frame.attack = step.attack;
        frame.use_key = step.use_key;
        frame.sneak = step.sneak;
        frame.jump = step.jump;
        frame.forward = step.forward;
        frame.sprint = step.sprint;
        frame.strafe = step.strafe;
        if tick + 1 >= self.step_end {
            if let Some(shot) = step.shot.clone() {
                frame.shot = Some(shot);
                self.waiting_for_shot = true;
            }
            self.step += 1;
            self.step_end += self.steps.get(self.step).map_or(0, |s| s.ticks);
            self.begin_pending = true;
        }
        frame
    }
}

/// The levels a vanilla server ramps by 0.01 a tick towards what `weather` set, and the Game
/// Event packets it sends when they move (begin and end raining when the state flips).
#[derive(Debug, Default)]
struct WeatherRamp {
    raining: bool,
    thundering: bool,
    rain: f32,
    thunder: f32,
    /// The last scenario tick the levels moved on.
    tick: Option<u32>,
}

impl WeatherRamp {
    const STEP: f32 = 0.01;

    fn set(&mut self, kind: &str) -> Vec<PlayEvent> {
        let was = self.raining;
        self.raining = kind != "clear";
        self.thundering = kind == "thunder";
        let mut out = Vec::new();
        if was != self.raining {
            out.push(Self::event(if self.raining { 1 } else { 2 }, 0.0));
            out.push(Self::event(7, self.rain));
            out.push(Self::event(8, self.thunder));
        }
        out
    }

    fn event(reason: u8, value: f32) -> PlayEvent {
        PlayEvent::GameEvent(play_cb::GameEvent { reason, value })
    }

    /// Moves the levels once for every scenario tick that passed since the last call.
    fn advance(&mut self, tick: u32) -> Vec<PlayEvent> {
        let mut out = Vec::new();
        let from = self.tick.replace(tick).unwrap_or(tick);
        for _ in from..tick {
            let rain = Self::towards(self.rain, self.raining);
            let thunder = Self::towards(self.thunder, self.thundering);
            if rain != self.rain {
                self.rain = rain;
                out.push(Self::event(7, rain));
            }
            if thunder != self.thunder {
                self.thunder = thunder;
                out.push(Self::event(8, thunder));
            }
        }
        out
    }

    fn towards(level: f32, up: bool) -> f32 {
        if up {
            (level + Self::STEP).min(1.0)
        } else {
            (level - Self::STEP).max(0.0)
        }
    }
}

/// The GLFW key codes the oracle's `ui.key` uses for editing screens.
fn glfw_key(code: i64) -> Option<winit::keyboard::KeyCode> {
    use winit::keyboard::KeyCode;
    Some(match code {
        65 => KeyCode::KeyA,
        256 => KeyCode::Escape,
        258 => KeyCode::Tab,
        257 => KeyCode::Enter,
        259 => KeyCode::Backspace,
        261 => KeyCode::Delete,
        49 => KeyCode::Digit1,
        50 => KeyCode::Digit2,
        51 => KeyCode::Digit3,
        52 => KeyCode::Digit4,
        53 => KeyCode::Digit5,
        54 => KeyCode::Digit6,
        55 => KeyCode::Digit7,
        56 => KeyCode::Digit8,
        57 => KeyCode::Digit9,
        70 => KeyCode::KeyF,
        81 => KeyCode::KeyQ,
        262 => KeyCode::ArrowRight,
        263 => KeyCode::ArrowLeft,
        264 => KeyCode::ArrowDown,
        265 => KeyCode::ArrowUp,
        268 => KeyCode::Home,
        269 => KeyCode::End,
        _ => return None,
    })
}

/// A scenario JSON value as NBT: whole numbers are ints, other numbers floats, flags bytes.
fn json_nbt(json: &Value) -> Nbt {
    match json {
        Value::String(s) => Nbt::String(s.clone()),
        Value::Bool(b) => Nbt::Byte(i8::from(*b)),
        Value::Number(n) => match n.as_i64() {
            Some(i) => Nbt::Int(i as i32),
            None => Nbt::Float(n.as_f64().unwrap_or(0.0) as f32),
        },
        Value::Array(items) => Nbt::List(items.iter().map(json_nbt).collect()),
        Value::Object(map) => Nbt::Compound(
            map.iter()
                .map(|(key, value)| (key.clone(), json_nbt(value)))
                .collect(),
        ),
        Value::Null => Nbt::Byte(0),
    }
}

fn text(value: &str) -> Nbt {
    Nbt::String(value.to_string())
}

/// A JSON text component as the network NBT form: objects become compounds, flags become
/// bytes, and an array becomes an empty text with the parts as `extra`.
fn component(json: &Value) -> Nbt {
    match json {
        Value::String(s) => Nbt::String(s.clone()),
        Value::Number(n) => Nbt::String(n.to_string()),
        Value::Bool(b) => Nbt::String(b.to_string()),
        Value::Array(parts) => {
            let (first, rest) = match parts.split_first() {
                Some((Value::String(s), rest)) if s.is_empty() => (None, rest),
                Some((first, rest)) => (Some(first), rest),
                None => (None, parts.as_slice()),
            };
            let mut extra: Vec<Nbt> = first.into_iter().map(component).collect();
            extra.extend(rest.iter().map(component));
            Nbt::Compound(vec![
                ("text".to_string(), text("")),
                (
                    "extra".to_string(),
                    Nbt::List(extra.into_iter().map(wrap).collect()),
                ),
            ])
        }
        Value::Object(fields) => Nbt::Compound(
            fields
                .iter()
                .map(|(key, value)| {
                    let nbt = match (key.as_str(), value) {
                        (_, Value::Bool(b)) => Nbt::Byte(i8::from(*b)),
                        ("extra", Value::Array(parts)) => {
                            Nbt::List(parts.iter().map(|p| wrap(component(p))).collect())
                        }
                        (_, Value::String(s)) => Nbt::String(s.clone()),
                        // Item components are data, not text: numbers and lists stay so.
                        ("components", other) => json_nbt(other),
                        (_, other) => component(other),
                    };
                    (key.clone(), nbt)
                })
                .collect(),
        ),
        Value::Null => Nbt::String(String::new()),
    }
}

/// NBT lists hold one tag type: a bare string among compounds becomes `{text: ...}`.
fn wrap(nbt: Nbt) -> Nbt {
    match nbt {
        Nbt::String(s) => Nbt::Compound(vec![("text".to_string(), Nbt::String(s))]),
        other => other,
    }
}

/// The size in blocks of a painting variant, from the player's own jar; a
/// single block when the jar or the variant is missing.
fn painting_size(name: &str) -> (i32, i32) {
    let read = || {
        let dir = mako_assets::MinecraftDir::locate().ok()?;
        let mut jar = dir.version(crate::v774_game::VERSION_ID).ok()?;
        let bytes = jar
            .read(&format!("data/minecraft/painting_variant/{name}.json"))
            .ok()?;
        let value: Value = serde_json::from_slice(&bytes).ok()?;
        let number = |key: &str| value.get(key)?.as_i64().and_then(|n| i32::try_from(n).ok());
        Some((number("width")?, number("height")?))
    };
    read().unwrap_or((1, 1))
}

/// What a server sends for its console's `say`.
fn say(message: &str) -> hud_cb::DisguisedChat {
    let decoration = ChatDecoration {
        translation_key: "chat.type.announcement".to_string(),
        parameters: vec![0, 2],
        style: Nbt::Compound(Vec::new()),
    };
    hud_cb::DisguisedChat {
        message: Nbt::String(message.to_string()),
        chat_type: ChatTypeBound {
            chat_type: ChatTypeHolder::Direct(Box::new(DirectChatType {
                chat: decoration.clone(),
                narration: decoration,
            })),
            name: Nbt::String("Server".to_string()),
            target_name: None,
        },
    }
}

fn plain(json: &Value) -> String {
    match json {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().map(plain).collect(),
        Value::Object(fields) => {
            let mut out = fields.get("text").map(plain).unwrap_or_default();
            if let Some(Value::Array(extra)) = fields.get("extra") {
                out.extend(extra.iter().map(plain));
            }
            out
        }
        _ => String::new(),
    }
}

/// The part of a command line after `n` space separated words, kept whole (JSON has spaces).
fn rest(line: &str, n: usize) -> &str {
    let mut left = line;
    for _ in 0..n {
        left = left.trim_start();
        left = left.split_once(' ').map_or("", |(_, r)| r);
    }
    left.trim_start()
}

fn colour_id(name: &str) -> i32 {
    const NAMES: [&str; 16] = [
        "black",
        "dark_blue",
        "dark_green",
        "dark_aqua",
        "dark_red",
        "dark_purple",
        "gold",
        "gray",
        "dark_gray",
        "blue",
        "green",
        "aqua",
        "red",
        "light_purple",
        "yellow",
        "white",
    ];
    NAMES
        .iter()
        .position(|n| *n == name)
        .map_or(COLOUR_RESET, |i| i as i32)
}

fn bar_colour(name: &str) -> i32 {
    ["pink", "blue", "red", "green", "yellow", "purple", "white"]
        .iter()
        .position(|n| *n == name)
        .map_or(6, |i| i as i32)
}

fn bar_style(name: &str) -> i32 {
    [
        "progress",
        "notched_6",
        "notched_10",
        "notched_12",
        "notched_20",
    ]
    .iter()
    .position(|n| *n == name)
    .map_or(0, |i| i as i32)
}

fn hex_bytes(hex: &str) -> Vec<u8> {
    (0..hex.len() / 2)
        .filter_map(|i| u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok())
        .collect()
}

/// A stable fake UUID for a boss bar id.
fn bar_uuid(id: &str) -> u128 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u128;
    for b in id.bytes() {
        hash = (hash ^ u128::from(b)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
    }
    hash
}

/// The `entities` of an oracle scenario, other than other players, as summon commands.
fn listed_entities(json: &serde_json::Value) -> Vec<String> {
    let entities = json["entities"].as_array();
    entities
        .into_iter()
        .flatten()
        .filter(|e| matches!(e["type"].as_str(), Some("mob" | "object")))
        .filter_map(|e| {
            // With a decimal point, so that summon does not move it to a block's middle.
            let at = |key: &str| e[key].as_f64().map(|v| format!("{v:?}"));
            let name = e["name"].as_str()?;
            let mut nbt = String::from("NoAI:1b");
            // The oracle sets an end crystal's plate and beam on the entity itself; without
            // `show_bottom` its crystal has no plate.
            if name == "minecraft:end_crystal" {
                let plate = u8::from(e["show_bottom"].as_bool().unwrap_or(false));
                nbt.push_str(&format!(",ShowBottom:{plate}b"));
                if let Some([x, y, z]) = block_of(&e["beam_target"]) {
                    nbt.push_str(&format!(",beam_target:[{x},{y},{z}]"));
                }
            }
            Some(format!(
                "summon {name} {} {} {} {{{nbt}}}",
                at("x")?,
                at("y")?,
                at("z")?
            ))
        })
        .collect()
}

/// A block written as `[x, y, z]`.
fn block_of(value: &serde_json::Value) -> Option<[i32; 3]> {
    let at = |i: usize| value.get(i)?.as_i64().map(|v| v as i32);
    Some([at(0)?, at(1)?, at(2)?])
}

/// The entity data of a summoned end crystal, from its NBT in the command.
fn crystal_data(line: &str) -> Vec<EntityDataEntry> {
    let mut entries = Vec::new();
    if line.contains("ShowBottom:0b") {
        entries.push(EntityDataEntry {
            index: 9,
            value: EntityDataValue::Boolean(false),
        });
    }
    let target = line.split("beam_target:[").nth(1).and_then(|rest| {
        let mut parts = rest
            .split(']')
            .next()?
            .split(',')
            .map(|v| v.trim().parse::<i32>().ok());
        Some(BlockPos {
            x: parts.next()??,
            y: parts.next()?? + Y_SHIFT,
            z: parts.next()??,
        })
    });
    if let Some(target) = target {
        entries.push(EntityDataEntry {
            index: 8,
            value: EntityDataValue::OptionalBlockPos(Some(target)),
        });
    }
    entries
}

/// The Sound packet of `playsound <sound> <source> <target> <x> <y> <z> <volume> <pitch>`.
fn play_sound(line: &str) -> Result<mako_protocol::v774::hud::clientbound::Sound> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let [_, name, source, _, x, y, z, rest @ ..] = words.as_slice() else {
        bail!("playsound needs a sound, a source, a target and a place");
    };
    let sources = [
        "master", "music", "record", "weather", "block", "hostile", "neutral", "player", "ambient",
        "voice", "ui",
    ];
    let number = |raw: &str| -> Result<f64> { raw.parse().context("playsound number") };
    let fixed = |v: f64| (v * 8.0) as i32;
    Ok(mako_protocol::v774::hud::clientbound::Sound {
        sound: SoundHolder::Direct(CustomSound {
            name: (*name).to_string(),
            fixed_range: None,
        }),
        source: sources
            .iter()
            .position(|s| s == source)
            .context("playsound source")? as i32,
        x: fixed(number(x)?),
        y: fixed(number(y)? + f64::from(Y_SHIFT)),
        z: fixed(number(z)?),
        volume: rest.first().map_or(Ok(1.0), |v| number(v))? as f32,
        pitch: rest.get(1).map_or(Ok(1.0), |v| number(v))? as f32,
        seed: 0,
    })
}

/// Experience points from `level` to the next one (Minecraft Wiki, Experience).
fn points_for_level(level: i32) -> i32 {
    match level {
        ..=15 => 2 * level + 7,
        16..=30 => 5 * level - 38,
        _ => 9 * level - 158,
    }
}

/// The defence points of the armour items the scenarios use.
fn armour_points(item: &str) -> f64 {
    let name = item.strip_prefix("minecraft:").unwrap_or(item);
    let Some((material, piece)) = name.split_once('_') else {
        return 0.0;
    };
    let table: [f64; 4] = match material {
        "leather" => [1.0, 2.0, 3.0, 1.0],
        "golden" => [2.0, 3.0, 5.0, 2.0],
        "chainmail" => [2.0, 4.0, 5.0, 1.0],
        "iron" => [2.0, 5.0, 6.0, 2.0],
        "diamond" => [3.0, 6.0, 8.0, 3.0],
        "netherite" => [3.0, 6.0, 8.0, 3.0],
        "turtle" => [2.0, 0.0, 0.0, 0.0],
        _ => return 0.0,
    };
    match piece {
        "helmet" => table[0],
        "leggings" => table[1],
        "chestplate" => table[2],
        "boots" => table[3],
        _ => 0.0,
    }
}

impl Shots {
    fn team_params(&self, name: &str) -> hud_cb::TeamParameters {
        hud_cb::TeamParameters {
            display_name: text(name),
            flags: 0,
            name_tag_visibility: self.team_visibility.get(name).copied().unwrap_or(0),
            collision_rule: 0,
            color: self.team_colour.get(name).copied().unwrap_or(COLOUR_RESET),
            prefix: self
                .team_text
                .get(name)
                .map_or_else(|| text(""), |(prefix, _)| prefix.clone()),
            suffix: self
                .team_text
                .get(name)
                .map_or_else(|| text(""), |(_, suffix)| suffix.clone()),
        }
    }

    fn slot_event(slot: i16, item: Slot) -> PlayEvent {
        PlayEvent::ContainerSetSlot(Box::new(slot_cb::ContainerSetSlot {
            container_id: 0,
            state_id: 0,
            slot,
            item,
        }))
    }

    /// Adds the glint override of a summon command's item components.
    fn glint_override(slot: &mut Slot, text: &str) {
        if text.contains("enchantment_glint_override\":true") {
            slot.added
                .push(DataComponent::EnchantmentGlintOverride(true));
        }
    }

    fn item_slot(items: &ItemRegistry, name: &str, count: i32) -> Option<Slot> {
        let (name, worn) = match name.split_once(WORN_MARK) {
            Some((name, worn)) => (name, Some(worn)),
            None => (name, None),
        };
        let (name, tracker) = match name.split_once(LODESTONE_MARK) {
            Some((name, rest)) => {
                let mut parts = rest.split('|');
                let dimension = parts.next()?.to_string();
                let mut at = [0i64; 3];
                for value in &mut at {
                    *value = parts.next()?.parse().ok()?;
                }
                let position =
                    ((at[0] & 0x3FF_FFFF) << 38) | ((at[2] & 0x3FF_FFFF) << 12) | (at[1] & 0xFFF);
                (
                    name,
                    Some(DataComponent::LodestoneTracker(Box::new(
                        mako_protocol::v774::slot::LodestoneTracker {
                            target: Some(mako_protocol::v774::play::GlobalPos {
                                dimension,
                                position,
                            }),
                            tracked: true,
                        },
                    ))),
                )
            }
            None => (name, None),
        };
        let id = items.index(name)?;
        Some(Slot {
            count,
            item_id: i32::from(id),
            added: match worn {
                Some(worn) => worn_components(items, &serde_json::from_str(worn).ok()?),
                None => tracker.into_iter().collect(),
            },
            removed: Vec::new(),
        })
    }

    /// The inventory, armour, food and the effects listed in the scenario itself.
    fn setup_events(
        &mut self,
        entity_id: i32,
        (items, blocks): (&ItemRegistry, &BlockRegistry),
        out: &mut Vec<PlayEvent>,
    ) {
        // The oracle's player is in survival; our hosted world starts creative.
        out.push(PlayEvent::GameEvent(play_cb::GameEvent {
            reason: 3,
            value: if self.creative { 1.0 } else { 0.0 },
        }));
        self.seat_on_mount(entity_id, (items, blocks), out);
        for line in self.listed_entities.clone() {
            match self.command(&line, entity_id, (items, blocks)) {
                Ok(events) => out.extend(events),
                Err(error) => log::warn!("shot entity {line}: {error:#}"),
            }
        }
        // Digging needs the survival abilities too: the hosted creative player breaks at once.
        if !self.creative && self.steps.iter().any(|step| step.attack) {
            out.push(PlayEvent::Abilities(play_cb::PlayerAbilities {
                flags: 0,
                flying_speed: 0.05,
                walking_speed: 0.1,
            }));
        }
        // Our hosted server hands out a kit; the oracle's player starts with nothing.
        for menu in 5..=45 {
            out.push(PlayEvent::ContainerSetSlot(Box::new(
                slot_cb::ContainerSetSlot {
                    container_id: 0,
                    state_id: 0,
                    slot: menu,
                    item: Slot::empty(),
                },
            )));
        }
        let mut armour = 0.0;
        for (slot, item) in &self.armour {
            armour += armour_points(item);
            if let (Some(menu), Some(stack)) = (
                MENU_ARMOUR.get((*slot).min(3)),
                Self::item_slot(items, item, 1),
            ) {
                out.push(PlayEvent::ContainerSetSlot(Box::new(
                    slot_cb::ContainerSetSlot {
                        container_id: 0,
                        state_id: 0,
                        slot: *menu,
                        item: stack,
                    },
                )));
            }
        }
        // The maps the oracle created before the scenario, with the palette picture. The server
        // redraws an unlocked map and sends it only to a player who carries it.
        let carried = |map: &&HarnessMap| self.hotbar_maps.iter().any(|(_, id)| *id == map.id);
        for map in self.maps.iter().filter(|map| !map.unlocked || carried(map)) {
            let player = self.start.position;
            out.push(PlayEvent::MapItemData(Box::new(palette_map(
                map,
                player,
                f64::from(self.start.yaw),
            ))));
        }
        for (slot, item, count) in &self.hotbar {
            if let Some(mut stack) = Self::item_slot(items, item, *count) {
                if let Some((_, id)) = self.hotbar_maps.iter().find(|(s, _)| s == slot) {
                    stack.added.push(DataComponent::MapId(*id));
                }
                if let Some((_, name)) = self.hotbar_names.iter().find(|(s, _)| s == slot) {
                    let text = mako_protocol::v774::nbt::Nbt::String(name.clone());
                    stack.added.push(DataComponent::CustomName(text));
                }
                out.push(PlayEvent::ContainerSetSlot(Box::new(
                    slot_cb::ContainerSetSlot {
                        container_id: 0,
                        state_id: 0,
                        slot: MENU_HOTBAR + *slot as i16,
                        item: stack,
                    },
                )));
            }
        }
        for (slot, item, count) in &self.inventory {
            // The oracle's inventory slots 0..27 are the main rows, menu slots 9..36.
            let menu = 9 + *slot as i16;
            if let Some(stack) = Self::item_slot(items, item, *count) {
                out.push(PlayEvent::ContainerSetSlot(Box::new(
                    slot_cb::ContainerSetSlot {
                        container_id: 0,
                        state_id: 0,
                        slot: menu,
                        item: stack,
                    },
                )));
            }
        }
        if let Some(stack) = self
            .offhand
            .as_deref()
            .and_then(|item| Self::item_slot(items, item, self.offhand_count))
        {
            out.push(Self::slot_event(OFFHAND_MENU, stack));
        }
        out.push(PlayEvent::HeldSlot(self.selected));
        if let Some(&id) = self.names.attributes.get("minecraft:armor") {
            out.push(PlayEvent::Attributes(entity_cb::UpdateAttributes {
                entity_id,
                attributes: vec![entity_cb::EntityAttribute {
                    id,
                    base: armour,
                    modifiers: Vec::new(),
                }],
            }));
        }
        out.push(PlayEvent::Health(play_cb::SetHealth {
            health: self.health,
            food: self.food,
            saturation: 5.0,
        }));
        let effects = self.setup.clone();
        for (name, amplifier, duration) in effects {
            if let Some(event) = self.effect_event(entity_id, &name, amplifier as i32, duration, 0)
            {
                out.push(event);
            }
        }
    }

    fn effect_event(
        &self,
        entity_id: i32,
        name: &str,
        amplifier: i32,
        duration: i32,
        flags: u8,
    ) -> Option<PlayEvent> {
        let key = if name.contains(':') {
            name.to_string()
        } else {
            format!("minecraft:{name}")
        };
        let effect_id = *self.names.effects.get(&key)?;
        Some(PlayEvent::MobEffect(entity_cb::UpdateMobEffect {
            entity_id,
            effect_id,
            amplifier,
            duration,
            flags,
        }))
    }

    /// The mob of the scenario's `mount`: spawned where the oracle puts it, saddled, with the
    /// player as its passenger, as a real server's packets would leave it.
    fn seat_on_mount(
        &mut self,
        entity_id: i32,
        registries: (&ItemRegistry, &BlockRegistry),
        out: &mut Vec<PlayEvent>,
    ) {
        let Some((name, at, saddled)) = self.mount.clone() else {
            return;
        };
        let command = format!(
            "summon {name} {} {} {} {{NoAI:1b,Silent:1b,Rotation:[0f,0f]}}",
            at[0], at[1], at[2]
        );
        match self.command(&command, entity_id, registries) {
            Ok(mut events) => out.append(&mut events),
            Err(error) => {
                log::warn!("shot scenario mount {name}: {error:#}");
                return;
            }
        }
        let Some(&(id, ..)) = self.summoned.last() else {
            return;
        };
        self.mount_id = Some(id);
        if saddled && let Some(saddle) = Self::item_slot(registries.0, "minecraft:saddle", 1) {
            out.push(PlayEvent::SetEquipment(slot_cb::SetEquipment {
                entity_id: id,
                slots: vec![(EQUIPMENT_SADDLE, saddle)],
            }));
        }
        out.push(PlayEvent::Passengers(entity_cb::SetPassengers {
            entity_id: id,
            passengers: vec![entity_id],
        }));
    }

    /// The oracle's own numbers for the frame of this step, when its state file is at hand.
    fn begin_step(&mut self, entity_id: i32, out: &mut Vec<PlayEvent>) {
        if let Some((yaw, pitch)) = self.steps.get(self.step).and_then(|s| s.look) {
            self.start.yaw = yaw.unwrap_or(self.start.yaw);
            self.start.pitch = pitch.unwrap_or(self.start.pitch);
            let (position, relative) = if self.falls {
                ([0.0; 3], KEEP_PLACE_AND_MOTION)
            } else {
                let [x, y, z] = self.start.position;
                ([x, y + f64::from(Y_SHIFT), z], 0)
            };
            out.push(PlayEvent::Position(play_cb::SyncPosition {
                teleport_id: TELEPORT_ID + 1 + self.step as i32,
                position,
                motion: [0.0; 3],
                yaw: self.start.yaw,
                pitch: self.start.pitch,
                relative,
            }));
        }
        let Some(shot) = self.steps.get(self.step).and_then(|s| s.shot.clone()) else {
            return;
        };
        let Some(dir) = &self.state_dir else {
            return;
        };
        let path = dir.join(format!("{}-{shot}.state.json", self.scenario));
        let Ok(bytes) = std::fs::read(&path) else {
            log::warn!("no oracle state at {}", path.display());
            return;
        };
        let Ok(state) = serde_json::from_slice::<Value>(&bytes) else {
            return;
        };
        let number = |key: &str| state[key].as_f64().unwrap_or(0.0);
        // Only a horse or a camel has a jump bar; the real client reports 0 for every other ride.
        let jumps = self
            .mount
            .as_ref()
            .and_then(|(name, ..)| mako_physics_v774::MountKind::of(name))
            .is_some_and(mako_physics_v774::MountKind::jumps);
        let crystal = state["crystal_time"]
            .as_f64()
            .map_or(f32::NAN, |t| t as f32);
        mako_render::v774::CRYSTAL_AGE_PIN
            .store(crystal.to_bits(), std::sync::atomic::Ordering::Relaxed);
        // The real player lay down in a bed: ours does too, and gets up with it.
        let bed = state["sleeping_at"].as_array();
        if bed.is_some() != self.asleep {
            self.asleep = bed.is_some();
            let bed = bed.map(|at| {
                let block = |i: usize| at[i].as_f64().unwrap_or(0.0).floor() as i32;
                BlockPos {
                    x: block(0),
                    y: block(1) + Y_SHIFT,
                    z: block(2),
                }
            });
            out.push(PlayEvent::SetEntityData(meta_cb::SetEntityData {
                entity_id,
                entries: vec![EntityDataEntry {
                    index: METADATA_SLEEPING_POS,
                    value: EntityDataValue::OptionalBlockPos(bed),
                }],
            }));
        }
        // Banners wave by block height, and ours sit 64 lower than the oracle's.
        self.real_time = state["game_time"].as_f64();
        self.glint_millis = state["nano_millis"].as_f64();
        self.game_time = state["game_time"]
            .as_f64()
            .map(|time| time - 9.0 * f64::from(Y_SHIFT));
        self.lid_openness = state["mako_lid"].as_f64().map(|v| v as f32);
        self.partial_tick = state["partial_tick"].as_f64().map(|v| v as f32);
        self.camera_pos = state["camera_pos"].as_array().and_then(|at| {
            let axis = |i: usize| at.get(i).and_then(Value::as_f64);
            Some([axis(0)?, axis(1)? + f64::from(Y_SHIFT), axis(2)?])
        });
        self.bob = match (
            state["walk_dist_o"].as_f64(),
            state["walk_dist"].as_f64(),
            state["bob_o"].as_f64(),
            state["bob"].as_f64(),
        ) {
            (Some(a), Some(b), Some(c), Some(d)) => Some([a as f32, b as f32, c as f32, d as f32]),
            _ => None,
        };
        self.jump_scale = state["jump_scale"]
            .as_f64()
            .filter(|_| jumps)
            .map(|scale| scale as f32);
        self.jump_cooldown = state["jump_cooldown"].as_i64().unwrap_or(0);
        if let (Some(id), Some(health), Some(max)) = (
            self.mount_id,
            state["vehicle_health"].as_f64(),
            state["vehicle_max_health"].as_f64(),
        ) {
            out.push(PlayEvent::SetEntityData(meta_cb::SetEntityData {
                entity_id: id,
                entries: vec![EntityDataEntry {
                    index: METADATA_LIVING_HEALTH,
                    value: EntityDataValue::Float(health as f32),
                }],
            }));
            if let Some(&attribute) = self.names.attributes.get("minecraft:max_health") {
                out.push(PlayEvent::Attributes(entity_cb::UpdateAttributes {
                    entity_id: id,
                    attributes: vec![entity_cb::EntityAttribute {
                        id: attribute,
                        base: max,
                        modifiers: Vec::new(),
                    }],
                }));
            }
        }
        self.health = number("health") as f32;
        out.push(PlayEvent::Health(play_cb::SetHealth {
            health: self.health,
            food: number("food") as i32,
            saturation: number("saturation") as f32,
        }));
        // The server updates a health objective's score when the health changes, not before.
        if (self.health - 20.0).abs() > f32::EPSILON {
            for (name, (criteria, _)) in &self.objectives {
                if criteria == "health" {
                    out.push(PlayEvent::Score(Box::new(hud_cb::SetScore {
                        owner: self.player_name.clone(),
                        objective: name.clone(),
                        score: self.health.ceil() as i32,
                        display: None,
                        number_format: None,
                    })));
                }
            }
        }
        out.push(PlayEvent::SetEntityData(meta_cb::SetEntityData {
            entity_id,
            entries: vec![
                EntityDataEntry {
                    index: METADATA_AIR,
                    value: EntityDataValue::Int(number("air") as i32),
                },
                EntityDataEntry {
                    index: METADATA_ABSORPTION,
                    value: EntityDataValue::Float(number("absorption") as f32),
                },
                EntityDataEntry {
                    index: METADATA_FROZEN_TICKS,
                    value: EntityDataValue::Int(number("frozen") as i32),
                },
            ],
        }));
        if let Some(&id) = self.names.attributes.get("minecraft:armor") {
            out.push(PlayEvent::Attributes(entity_cb::UpdateAttributes {
                entity_id,
                attributes: vec![entity_cb::EntityAttribute {
                    id,
                    base: number("armor"),
                    modifiers: Vec::new(),
                }],
            }));
        }
        let mut shown = Vec::new();
        for effect in state["effects"].as_array().into_iter().flatten() {
            if let Some(&id) = effect["id"]
                .as_str()
                .and_then(|n| self.names.effects.get(n))
            {
                shown.push(id);
            }
            let (Some(name), Some(amplifier), Some(duration)) = (
                effect["id"].as_str(),
                effect["amplifier"].as_i64(),
                effect["duration"].as_i64(),
            ) else {
                continue;
            };
            out.extend(self.effect_event(
                entity_id,
                name,
                amplifier as i32,
                duration as i32,
                // The oracle gives its own effects with the particles hidden and records
                // `particles` (visible) per effect; older state files have none, so hidden.
                // Blend, or re-sending a running nausea would jump to full strength.
                FLAG_BLEND
                    | if effect["particles"].as_bool().unwrap_or(false) {
                        FLAG_PARTICLES
                    } else {
                        0
                    }
                    | if effect["icon"].as_bool().unwrap_or(true) {
                        FLAG_ICON
                    } else {
                        0
                    }
                    | if effect["ambient"].as_bool().unwrap_or(false) {
                        FLAG_AMBIENT
                    } else {
                        0
                    },
            ));
        }
        for effect_id in std::mem::replace(&mut self.effects_shown, shown) {
            if !self.effects_shown.contains(&effect_id) {
                out.push(PlayEvent::RemoveMobEffect(entity_cb::RemoveMobEffect {
                    entity_id,
                    effect_id,
                }));
            }
        }
        out.push(PlayEvent::HeldSlot(number("selected") as i32));
    }

    /// The packets a vanilla server sends for one command; unknown commands are an error.
    /// The packets a vanilla server sends to open a window: the screen, then every slot.
    /// The packets a real server sends for the screen it opened.
    fn screen_event(&mut self, event: ScreenEvent, items: &ItemRegistry) -> Vec<PlayEvent> {
        use mako_protocol::v774::screens::DialogRef;
        use mako_protocol::v774::screens::clientbound as screens_cb;
        match event {
            ScreenEvent::Slots(list) => list
                .into_iter()
                .filter_map(|(wire, _)| {
                    let bytes: Vec<u8> = (0..wire.len())
                        .step_by(2)
                        .filter_map(|i| u8::from_str_radix(wire.get(i..i + 2)?, 16).ok())
                        .collect();
                    let packet = <slot_cb::ContainerSetSlot as mako_protocol::Packet>::decode_body(
                        &mut bytes.as_slice(),
                    )
                    .ok()?;
                    Some(PlayEvent::ContainerSetSlot(Box::new(packet)))
                })
                .collect(),
            ScreenEvent::Commands(nodes) => {
                vec![PlayEvent::Commands(Box::new(play_cb::Commands {
                    nodes,
                    root: 0,
                }))]
            }
            ScreenEvent::Dialog(dialog) => {
                vec![PlayEvent::ShowDialog(Box::new(screens_cb::ShowDialog {
                    dialog: DialogRef::Inline(dialog),
                }))]
            }
            ScreenEvent::Sign { pos, front } => {
                vec![PlayEvent::OpenSignEditor(screens_cb::OpenSignEditor {
                    pos: BlockPos {
                        x: pos[0],
                        y: pos[1] + Y_SHIFT,
                        z: pos[2],
                    },
                    front,
                })]
            }
            ScreenEvent::OpenBook => {
                let mut out = Vec::new();
                if let Some(mut book) = Self::item_slot(items, "minecraft:written_book", 1) {
                    book.added.push(DataComponent::WrittenBookContent(Box::new(
                        WrittenBookContent {
                            title: FilterableString {
                                raw: "Title".into(),
                                filtered: None,
                            },
                            author: "Author".into(),
                            generation: 0,
                            pages: self
                                .book
                                .iter()
                                .map(|page| FilterableNbt {
                                    raw: text(page),
                                    filtered: None,
                                })
                                .collect(),
                            resolved: true,
                        },
                    )));
                    out.push(PlayEvent::SetPlayerInventory(Box::new(
                        slot_cb::SetPlayerInventory {
                            slot: 0,
                            item: book,
                        },
                    )));
                }
                out.push(PlayEvent::OpenBook(screens_cb::OpenBook { hand: 0 }));
                out
            }
            ScreenEvent::ServerLinks(links) => {
                let links = links
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|link| screens_cb::ServerLink {
                        label: match link["known"].as_i64() {
                            Some(id) => screens_cb::ServerLinkLabel::Known(id as i32),
                            None => screens_cb::ServerLinkLabel::Custom(text(
                                link["label"].as_str().unwrap_or(""),
                            )),
                        },
                        url: link["url"].as_str().unwrap_or("").to_string(),
                    })
                    .collect();
                vec![PlayEvent::ServerLinks(Box::new(screens_cb::ServerLinks {
                    links,
                }))]
            }
            ScreenEvent::StatisticsOf(spec) => vec![PlayEvent::Statistics(
                mako_protocol::v774::hud::clientbound::Statistics {
                    entries: harness_statistic_entries(&spec),
                },
            )],
            ScreenEvent::Statistics => vec![PlayEvent::Statistics(
                mako_protocol::v774::hud::clientbound::Statistics {
                    entries: Vec::new(),
                },
            )],
            ScreenEvent::PackOffer { forced, prompt } => {
                let prompt = prompt.map(mako_protocol::v774::nbt::Nbt::String);
                vec![PlayEvent::ResourcePackPush(Box::new(
                    mako_protocol::v774::play::clientbound::ResourcePackPush(
                        mako_protocol::v774::configuration::clientbound::AddResourcePack {
                            uuid: 1,
                            url: "http://127.0.0.1:9/pack.zip".into(),
                            hash: String::new(),
                            forced,
                            prompt,
                        },
                    ),
                ))]
            }
            ScreenEvent::ChatPackets(list) => list
                .into_iter()
                .filter_map(|(id, wire)| {
                    let mut payload = Vec::new();
                    mako_protocol::codec::write_var_int(&mut payload, id);
                    for i in (0..wire.len()).step_by(2) {
                        payload.push(u8::from_str_radix(wire.get(i..i + 2)?, 16).ok()?);
                    }
                    match mako_protocol::v774::play::clientbound::decode(&payload).ok()? {
                        mako_protocol::v774::play::clientbound::PlayPacket::SystemChat(chat) => {
                            Some(PlayEvent::Chat {
                                text: chat.content.plain_text(),
                                content: chat.content,
                                action_bar: chat.action_bar,
                            })
                        }
                        mako_protocol::v774::play::clientbound::PlayPacket::PlayerChat(chat) => {
                            Some(PlayEvent::PlayerChat(chat))
                        }
                        mako_protocol::v774::play::clientbound::PlayPacket::DisguisedChat(chat) => {
                            Some(PlayEvent::DisguisedChat(chat))
                        }
                        mako_protocol::v774::play::clientbound::PlayPacket::DeleteChat(chat) => {
                            Some(PlayEvent::DeleteChat(chat))
                        }
                        mako_protocol::v774::play::clientbound::PlayPacket::UpdateAdvancements(
                            packet,
                        ) => Some(PlayEvent::UpdateAdvancements(packet)),
                        mako_protocol::v774::play::clientbound::PlayPacket::SelectAdvancementsTab(
                            packet,
                        ) => Some(PlayEvent::SelectAdvancementsTab(packet)),
                        mako_protocol::v774::play::clientbound::PlayPacket::RecipeBookAdd(add) => {
                            Some(PlayEvent::RecipeBookAdd(add))
                        }
                        mako_protocol::v774::play::clientbound::PlayPacket::Commands(commands) => {
                            Some(PlayEvent::Commands(commands))
                        }
                        _ => None,
                    }
                })
                .collect(),
            ScreenEvent::PlayerChat(wire) => {
                let bytes: Vec<u8> = (0..wire.len())
                    .step_by(2)
                    .filter_map(|i| u8::from_str_radix(wire.get(i..i + 2)?, 16).ok())
                    .collect();
                <mako_protocol::v774::hud::clientbound::PlayerChat as mako_protocol::Packet>::decode_body(
                    &mut bytes.as_slice(),
                )
                .ok()
                .map(|packet| PlayEvent::PlayerChat(Box::new(packet)))
                .into_iter()
                .collect()
            }
            ScreenEvent::SelectTab(id) => vec![PlayEvent::SelectAdvancementsTab(
                screens_cb::SelectAdvancementsTab { id: Some(id) },
            )],
            ScreenEvent::Advancement(a) => {
                let id = a["id"]
                    .as_str()
                    .unwrap_or("minecraft:story/root")
                    .to_string();
                let item = a["item"].as_str().unwrap_or("minecraft:stone");
                let icon = Self::item_slot(items, item, 1).unwrap_or_else(Slot::empty);
                let flags = if a["toast"].as_bool().unwrap_or(true) {
                    2
                } else {
                    0
                } | i32::from(a["background"].is_string());
                let frame = match a["frame"].as_str() {
                    Some("challenge") => 1,
                    Some("goal") => 2,
                    _ => 0,
                };
                let display = screens_cb::AdvancementDisplay {
                    title: component(&a["title"]),
                    description: component(&a["description"]),
                    icon,
                    frame,
                    flags,
                    background: a["background"]
                        .as_str()
                        .map(|name| format!("minecraft:gui/advancements/backgrounds/{name}")),
                    x: a["x"].as_f64().unwrap_or(0.0) as f32,
                    y: a["y"].as_f64().unwrap_or(0.0) as f32,
                };
                let done = a["done"].as_bool().unwrap_or(false);
                vec![PlayEvent::UpdateAdvancements(Box::new(
                    screens_cb::UpdateAdvancements {
                        reset: false,
                        added: if a["update_only"].as_bool().unwrap_or(false) {
                            vec![]
                        } else {
                            vec![screens_cb::Advancement {
                                id: id.clone(),
                                parent: a["parent"].as_str().map(str::to_string),
                                display: Some(display),
                                requirements: (0..a["criteria"].as_u64().unwrap_or(1).max(1))
                                    .map(|i| vec![format!("c{i}")])
                                    .collect(),
                                sends_telemetry: false,
                            }]
                        },
                        removed: vec![],
                        progress: if done {
                            vec![screens_cb::AdvancementProgress {
                                id,
                                criteria: (0..a["criteria"].as_u64().unwrap_or(1).max(1))
                                    .map(|i| screens_cb::CriterionProgress {
                                        criterion: format!("c{i}"),
                                        obtained: Some(1),
                                    })
                                    .collect(),
                            }]
                        } else {
                            vec![]
                        },
                        show: a["show"].as_bool().unwrap_or(false),
                    },
                ))]
            }
        }
    }

    fn open_window(&mut self, screen: Screen, items: &ItemRegistry, out: &mut Vec<PlayEvent>) {
        self.window_id += 1;
        let id = self.window_id;
        let (kind, title, slots, book, data) = match screen {
            Screen::Window {
                kind,
                title,
                items,
                book,
                data,
            } => (kind, title, items, book, data),
            Screen::Trade => (19, "Farmer".to_string(), Vec::new(), false, Vec::new()),
            Screen::Inventory | Screen::Debug | Screen::HideGui => return,
        };
        let count = match kind {
            0..=5 => (kind as usize + 1) * 9,
            6 => 9,
            8 | 10 | 14 | 19 | 22 => 3,
            11 | 16 => 5,
            12 => 10,
            13 => 2,
            21 | 18 => 4,
            23 => 3,
            _ => 1,
        };
        let mut content = vec![Slot::empty(); count];
        for (slot, item, n) in &slots {
            let (item, trim) = match item.split_once('%') {
                Some((name, trim)) => (name, trim.split_once('/')),
                None => (item.as_str(), None),
            };
            let (item, dyed) = match item.split_once('^') {
                Some((name, colour)) => (name, colour.parse::<i32>().ok()),
                None => (item, None),
            };
            let (item, map) = match item.split_once('@') {
                Some((name, map)) => (name, map.parse::<i32>().ok()),
                None => (item, None),
            };
            let (name, damage) = match item.split_once('#') {
                Some((name, damage)) => (name, damage.parse::<i32>().ok()),
                None => (item, None),
            };
            if let (Some(cell), Some(mut stack)) =
                (content.get_mut(*slot), Self::item_slot(items, name, *n))
            {
                if let Some(damage) = damage {
                    stack.added.push(DataComponent::Damage(damage));
                }
                if let Some(map) = map {
                    stack.added.push(DataComponent::MapId(map));
                }
                if let Some(colour) = dyed {
                    stack.added.push(DataComponent::DyedColor(colour));
                }
                if let Some((pattern, material)) = trim {
                    stack.added.push(trim_component(pattern, material));
                }
                *cell = stack;
            }
        }
        if let (true, Some(cell), Some(mut stack)) = (
            book,
            content.first_mut(),
            Self::item_slot(items, "minecraft:written_book", 1),
        ) {
            stack.added.push(DataComponent::WrittenBookContent(Box::new(
                WrittenBookContent {
                    title: FilterableString {
                        raw: "Title".into(),
                        filtered: None,
                    },
                    author: "Author".into(),
                    generation: 0,
                    pages: self
                        .book
                        .iter()
                        .map(|page| FilterableNbt {
                            raw: text(page),
                            filtered: None,
                        })
                        .collect(),
                    resolved: true,
                },
            )));
            *cell = stack;
        }
        // The player's own slots follow: main rows (menu 9..36) then the hotbar.
        let mut player = vec![Slot::empty(); 36];
        for (slot, item, n) in &self.inventory {
            let at = *slot;
            if let (Some(cell), Some(stack)) =
                (player.get_mut(at), Self::item_slot(items, item, *n))
            {
                *cell = stack;
            }
        }
        for (slot, item, n) in &self.hotbar {
            if let (Some(cell), Some(mut stack)) =
                (player.get_mut(27 + *slot), Self::item_slot(items, item, *n))
            {
                if let Some((_, id)) = self.hotbar_maps.iter().find(|(s, _)| s == slot) {
                    stack.added.push(DataComponent::MapId(*id));
                }
                *cell = stack;
            }
        }
        content.extend(player);
        out.push(PlayEvent::OpenScreen(entity_cb::OpenScreen {
            container_id: id,
            kind,
            title: text(&title),
        }));
        out.push(PlayEvent::ContainerSetContent(Box::new(
            slot_cb::ContainerSetContent {
                container_id: id,
                state_id: 1,
                items: content,
                carried_item: Slot::empty(),
            },
        )));
        for (property, value) in data.iter().enumerate() {
            out.push(PlayEvent::ContainerSetData(slot_cb::ContainerSetData {
                container_id: id,
                property: property as i16,
                value: *value,
            }));
        }
        if kind == 19 {
            let cost = |value: &Value| -> Option<ItemCost> {
                Some(ItemCost {
                    item_id: i32::from(items.index(value["id"].as_str()?)?),
                    count: value["count"].as_i64().unwrap_or(1) as i32,
                    components: Vec::new(),
                })
            };
            let offers = self
                .offers
                .iter()
                .filter_map(|offer| {
                    let sell = &offer["sell"];
                    let uses = offer["uses"].as_i64().unwrap_or(0) as i32;
                    let max_uses = offer["maxUses"].as_i64().unwrap_or(12) as i32;
                    Some(TradeOffer {
                        cost_a: cost(&offer["buy"])?,
                        result: Self::item_slot(
                            items,
                            sell["id"].as_str()?,
                            sell["count"].as_i64().unwrap_or(1) as i32,
                        )?,
                        cost_b: cost(&offer["buyB"]),
                        out_of_stock: uses >= max_uses,
                        uses,
                        max_uses,
                        xp: offer["xp"].as_i64().unwrap_or(0) as i32,
                        special_price: offer["specialPrice"].as_i64().unwrap_or(0) as i32,
                        price_multiplier: offer["priceMultiplier"].as_f64().unwrap_or(0.05) as f32,
                        demand: 0,
                    })
                })
                .collect();
            out.push(PlayEvent::MerchantOffers(Box::new(MerchantOffers {
                container_id: id,
                offers,
                villager_level: self.level,
                villager_xp: self.xp,
                show_progress: true,
                can_restock: true,
            })));
        }
    }

    fn command(
        &mut self,
        line: &str,
        entity_id: i32,
        (items, blocks): (&ItemRegistry, &BlockRegistry),
    ) -> Result<Vec<PlayEvent>> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let word = |i: usize| words.get(i).copied().unwrap_or("");
        let mut out = Vec::new();
        let player_id = entity_id;
        match (word(0), word(1)) {
            // The oracle unlocks every recipe: the jar's crafting recipes, all new.
            ("recipe", "give") if self.recipes => {
                let book = self
                    .recipe_book
                    .get_or_insert_with(|| crate::v774_host::read_recipes(items));
                out.push(PlayEvent::RecipeBookAdd(Box::new(
                    recipe_cb::RecipeBookAdd {
                        entries: book.entries(0),
                        replace: true,
                    },
                )));
            }
            ("recipe", "give") if self.furnace_recipes => {
                let hex =
                    include_str!("../../mako-difftest/fixtures/recipe-book-furnaces-1211.hex");
                let bytes: Vec<u8> = (0..hex.trim().len() / 2)
                    .filter_map(|i| u8::from_str_radix(&hex.trim()[i * 2..i * 2 + 2], 16).ok())
                    .collect();
                match <recipe_cb::RecipeBookAdd as mako_protocol::Packet>::decode_body(
                    &mut bytes.as_slice(),
                ) {
                    // Replace what the harness's own server sent at join (its crafting and,
                    // since the server loads smelting recipes, smelting entries): the oracle's
                    // book holds the real packet only.
                    Ok(mut add) => {
                        add.replace = true;
                        self.furnace_displays = add
                            .entries
                            .iter()
                            .map(|e| (e.display_id, e.display.clone()))
                            .collect();
                        out.push(PlayEvent::RecipeBookAdd(Box::new(add)));
                    }
                    Err(error) => log::warn!("the furnace recipes do not decode: {error}"),
                }
                if self.furnace_book_open {
                    let mut books = [mako_protocol::v774::recipe_book::BookSetting::default(); 4];
                    books[1].open = true;
                    out.push(PlayEvent::RecipeBookSettings(
                        recipe_cb::RecipeBookSettings { books },
                    ));
                }
            }
            ("effect", "give") => {
                let seconds: i32 = words.get(4).and_then(|s| s.parse().ok()).unwrap_or(30);
                let amplifier: i32 = words.get(5).and_then(|s| s.parse().ok()).unwrap_or(0);
                let hide = word(6) == "true";
                // The server sends /effect with the blend flag: the recorded nausea eases in.
                let flags = FLAG_ICON | FLAG_BLEND | if hide { 0 } else { FLAG_PARTICLES };
                if word(3) == "minecraft:absorption" {
                    out.push(PlayEvent::SetEntityData(meta_cb::SetEntityData {
                        entity_id,
                        entries: vec![EntityDataEntry {
                            index: METADATA_ABSORPTION,
                            value: EntityDataValue::Float(4.0 * (amplifier + 1) as f32),
                        }],
                    }));
                }
                out.extend(self.effect_event(entity_id, word(3), amplifier, seconds * 20, flags));
            }
            // `xp set @p <n> levels` empties the bar, `... points` fills it.
            ("xp", "set") => {
                let number: i32 = word(3).parse().unwrap_or(0);
                let progress = if word(4) == "points" {
                    number as f32 / points_for_level(self.experience_level) as f32
                } else {
                    self.experience_level = number;
                    0.0
                };
                out.push(PlayEvent::Experience(play_cb::SetExperience {
                    progress,
                    level: self.experience_level,
                    total: self.experience_level,
                }));
            }
            ("effect", "clear") => {
                let ids: Vec<i32> = self.names.effects.values().copied().collect();
                out.extend(ids.into_iter().map(|effect_id| {
                    PlayEvent::RemoveMobEffect(entity_cb::RemoveMobEffect {
                        entity_id,
                        effect_id,
                    })
                }));
            }
            // With the oracle's numbers loaded, health comes from them; the command would take
            // the damage a second time.
            // `damage @e[tag=x,...] <amount>`: the server tells the client the entity was hurt.
            ("damage", target) if target.starts_with("@e[") => {
                let tag = target
                    .split("tag=")
                    .nth(1)
                    .and_then(|t| t.split([',', ']']).next())
                    .unwrap_or("");
                for (id, .., tags) in &self.summoned {
                    if tags.iter().any(|t| t == tag) {
                        out.push(PlayEvent::DamageEvent(Box::new(hud_cb::DamageEvent {
                            entity_id: *id,
                            source_type_id: 0,
                            source_cause_id: None,
                            source_direct_id: None,
                            source_position: None,
                        })));
                    }
                }
            }
            // `move <n> x y z yaw pitch`: the n-th summoned entity goes where the real server had
            // it (a trace of the oracle's entity, replayed tick by tick).
            ("move", n) => {
                let number = |i: usize| word(i).parse::<f64>().unwrap_or(0.0);
                if let Some(&(id, ..)) = n.parse::<usize>().ok().and_then(|n| self.summoned.get(n))
                {
                    out.push(PlayEvent::TeleportEntity(entity_cb::TeleportEntity {
                        entity_id: id,
                        position: [number(2), number(3) + f64::from(Y_SHIFT), number(4)],
                        motion: [0.0; 3],
                        yaw: number(5) as f32,
                        pitch: number(6) as f32,
                        relative: 0,
                        on_ground: true,
                    }));
                }
            }
            // `rawmove <n> dx dy dz [yaw pitch]`: a relative-move packet exactly as the server sent it
            // (dx/dy/dz in 1/4096 blocks, yaw/pitch as 1/256 turns), so our own smoothing runs once
            // like the real client's. Read from the oracle trace's `recv_move_entity` wire bytes.
            ("rawmove", n) => {
                let int = |i: usize| word(i).parse::<i32>().unwrap_or(0);
                if let Some(&(id, ..)) = n.parse::<usize>().ok().and_then(|n| self.summoned.get(n))
                {
                    let (dx, dy, dz) = (int(2) as i16, int(3) as i16, int(4) as i16);
                    if words.len() > 6 {
                        out.push(PlayEvent::MoveEntityPosRot(entity_cb::MoveEntityPosRot {
                            entity_id: id,
                            dx,
                            dy,
                            dz,
                            yaw: int(5) as i8,
                            pitch: int(6) as i8,
                            on_ground: false,
                        }));
                    } else {
                        out.push(PlayEvent::MoveEntityPos(entity_cb::MoveEntityPos {
                            entity_id: id,
                            dx,
                            dy,
                            dz,
                            on_ground: false,
                        }));
                    }
                }
            }
            ("swing", tag) => {
                let animation = if word(2) == "off" { 3 } else { 0 };
                for (id, .., tags) in &self.summoned {
                    if tags.iter().any(|t| t == tag) {
                        out.push(PlayEvent::Animate(hud_cb::Animate {
                            entity_id: *id,
                            animation,
                        }));
                    }
                }
                // The scenario's second players swing too (`server_fake_player` with a tag).
                for fake in &self.fakes {
                    if let Some(entity_id) = fake.entity
                        && fake.tags.iter().any(|t| t == tag)
                    {
                        out.push(PlayEvent::Animate(hud_cb::Animate {
                            entity_id,
                            animation,
                        }));
                    }
                }
            }
            // `damage @p`: a real server also tells the client the player was hurt (camera tilt,
            // the model's red flash and the grunt).
            ("damage", _) => {
                if self.state_dir.is_none() {
                    let amount: f32 = word(2).parse().context("damage needs an amount")?;
                    self.health = (self.health - amount).max(0.0);
                    out.push(PlayEvent::Health(play_cb::SetHealth {
                        health: self.health,
                        food: self.food,
                        saturation: 5.0,
                    }));
                }
                out.push(PlayEvent::DamageEvent(Box::new(hud_cb::DamageEvent {
                    entity_id,
                    source_type_id: 0,
                    source_cause_id: None,
                    source_direct_id: None,
                    source_position: None,
                })));
                if word(1) == "@p" && self.death_message.is_some() {
                    self.die(entity_id, &mut out);
                }
            }
            ("fillbiome", _) => out.extend(self.fill_biome(&words)?),
            // `fill x y z x y z block`: a Section Blocks Update per chunk section, as a real
            // server sends it.
            ("fill", _) => {
                let number = |i: usize| {
                    word(i)
                        .parse::<i32>()
                        .context("fill needs six block coordinates")
                };
                let (from, to) = (
                    [number(1)?, number(2)? + Y_SHIFT, number(3)?],
                    [number(4)?, number(5)? + Y_SHIFT, number(6)?],
                );
                let state = Self::state_id(blocks, word(7)).context("fill needs a known block")?;
                let mut sections = std::collections::BTreeMap::<[i32; 3], Vec<_>>::new();
                for x in from[0].min(to[0])..=from[0].max(to[0]) {
                    for y in from[1].min(to[1])..=from[1].max(to[1]) {
                        for z in from[2].min(to[2])..=from[2].max(to[2]) {
                            sections.entry([x >> 4, y >> 4, z >> 4]).or_default().push(
                                mako_protocol::v774::play::SectionBlockChange {
                                    x: (x & 15) as u8,
                                    y: (y & 15) as u8,
                                    z: (z & 15) as u8,
                                    state,
                                },
                            );
                        }
                    }
                }
                out.extend(sections.into_iter().map(|([x, y, z], records)| {
                    PlayEvent::SectionBlocksUpdate(play_cb::SectionBlocksUpdate {
                        section: mako_protocol::v774::play::SectionPos { x, y, z },
                        records,
                    })
                }));
            }
            // `tp @p x y z [yaw pitch]`: moves the camera player.
            ("tp", "@p") if word(2).parse::<f64>().is_ok() => {
                let number = |i: usize| word(i).parse::<f64>().unwrap_or(0.0);
                out.push(PlayEvent::Position(play_cb::SyncPosition {
                    teleport_id: TELEPORT_ID + 200,
                    position: [number(2), number(3) + f64::from(Y_SHIFT), number(4)],
                    motion: [0.0; 3],
                    yaw: number(5) as f32,
                    pitch: number(6) as f32,
                    relative: 0,
                }));
            }
            // `time set <ticks|day|noon|night|midnight>`: the clock a vanilla server sends.
            ("time", "set") => {
                let time_of_day = match word(2) {
                    "day" => 1000,
                    "noon" => 6000,
                    "night" => 13000,
                    "midnight" => 18000,
                    number => number.parse().context("time set needs a number")?,
                };
                self.time_pin = Some(time_of_day);
            }
            ("weather", kind) => out.extend(self.weather.set(kind)),
            ("say", _) => out.push(PlayEvent::DisguisedChat(Box::new(say(rest(line, 1))))),
            ("playsound", _) => out.push(PlayEvent::Sound(Box::new(play_sound(line)?))),
            ("tellraw", _) => {
                let json: Value = serde_json::from_str(rest(line, 2)).context("tellraw JSON")?;
                out.push(PlayEvent::Chat {
                    text: plain(&json),
                    content: component(&json),
                    action_bar: false,
                });
            }
            ("title", _) => {
                let json = |n: usize| -> Result<Nbt> {
                    Ok(component(
                        &serde_json::from_str(rest(line, n)).context("title JSON")?,
                    ))
                };
                match word(2) {
                    "title" => out.push(PlayEvent::Title(hud_cb::SetTitleText { text: json(3)? })),
                    "subtitle" => {
                        out.push(PlayEvent::Subtitle(hud_cb::SetSubtitleText {
                            text: json(3)?,
                        }));
                    }
                    "actionbar" => {
                        out.push(PlayEvent::ActionBar(hud_cb::SetActionBarText {
                            text: json(3)?,
                        }));
                    }
                    "times" => out.push(PlayEvent::TitleTimes(hud_cb::SetTitlesAnimation {
                        fade_in: word(3).parse()?,
                        stay: word(4).parse()?,
                        fade_out: word(5).parse()?,
                    })),
                    "clear" | "reset" => out.push(PlayEvent::ClearTitles(hud_cb::ClearTitles {
                        reset_times: word(2) == "reset",
                    })),
                    other => bail!("title {other} is not supported"),
                }
            }
            // Our world is always at noon, the time the oracle's scenarios set.
            ("time", _) => {}
            ("fake", _) => self.fake(rest(line, 1), &mut out)?,
            ("tablist", _) => {
                let json: Value = serde_json::from_str(rest(line, 1)).context("tab list JSON")?;
                let line = |key: &str| json[key].as_str().unwrap_or("").to_string();
                out.push(PlayEvent::TabList(Box::new(hud_cb::TabList {
                    header: Nbt::String(line("header")),
                    footer: Nbt::String(line("footer")),
                })));
            }
            ("gamemode", _) if self.fakes.iter().any(|f| f.name == word(2)) => {
                let mode = ["survival", "creative", "adventure", "spectator"]
                    .iter()
                    .position(|m| *m == word(1))
                    .context("game mode")? as i32;
                let uuid = self
                    .fakes
                    .iter()
                    .find(|f| f.name == word(2))
                    .map(|f| f.uuid);
                out.push(PlayEvent::PlayerInfoUpdate(entity_cb::PlayerInfoUpdate {
                    actions: entity_cb::ACTION_UPDATE_GAME_MODE,
                    entries: vec![entity_cb::PlayerInfoEntry {
                        uuid: uuid.unwrap_or(0),
                        game_mode: Some(mode),
                        ..Default::default()
                    }],
                }));
            }
            ("tp", target) if self.fakes.iter().any(|f| fake_selected(f, target)) => {
                let number = |i: usize| -> Result<f64> {
                    word(i)
                        .parse()
                        .with_context(|| format!("tp needs a number at {i}"))
                };
                // A whole number for x or z names the block, so the command puts the entity at its centre.
                let centred = |i: usize| -> Result<f64> {
                    Ok(number(i)? + if word(i).contains('.') { 0.0 } else { 0.5 })
                };
                let position = [centred(2)?, number(3)? + f64::from(Y_SHIFT), centred(4)?];
                let (yaw, pitch) = (
                    word(5).parse().unwrap_or(0.0f32),
                    word(6).parse().unwrap_or(0.0f32),
                );
                let angle = |degrees: f32| (degrees / 360.0 * 256.0).round() as i32 as i8;
                let kind = self
                    .names
                    .entity_types
                    .get("minecraft:player")
                    .copied()
                    .context("no player entity type")?;
                let mut next = self.next_entity_id;
                // A real server stops tracking a player that leaves its view distance (10 chunks by
                // default): the client then removes the entity while the tab list keeps the entry.
                let out_of_range = position[0].hypot(position[2]) > 160.0;
                for fake in self.fakes.iter_mut().filter(|f| fake_selected(f, target)) {
                    if out_of_range {
                        if let Some(entity_id) = fake.entity.take() {
                            out.push(PlayEvent::RemoveEntities(entity_cb::RemoveEntities {
                                entity_ids: vec![entity_id],
                            }));
                        }
                        continue;
                    }
                    match fake.entity {
                        Some(entity_id) => {
                            out.push(PlayEvent::TeleportEntity(entity_cb::TeleportEntity {
                                entity_id,
                                position,
                                motion: [0.0; 3],
                                yaw,
                                pitch,
                                relative: 0,
                                on_ground: true,
                            }));
                            out.push(PlayEvent::RotateHead(entity_cb::RotateHead {
                                entity_id,
                                head_yaw: angle(yaw),
                            }));
                        }
                        None => {
                            let entity_id = next;
                            next += 1;
                            fake.entity = Some(entity_id);
                            out.push(PlayEvent::SpawnEntity(Box::new(entity_cb::SpawnEntity {
                                entity_id,
                                uuid: fake.uuid,
                                kind,
                                position,
                                velocity: mako_protocol::v774::entities::LpVec3([0.0; 3]),
                                pitch: 0,
                                yaw: 0,
                                head_yaw: 0,
                                data: 0,
                            })));
                            // The real server adds a player facing 0 and turns it with the teleport, so the
                            // body trails the head the way it does for a player that was already there.
                            if yaw != 0.0 || pitch != 0.0 {
                                out.push(PlayEvent::TeleportEntity(entity_cb::TeleportEntity {
                                    entity_id,
                                    position,
                                    motion: [0.0; 3],
                                    yaw,
                                    pitch,
                                    relative: 0,
                                    on_ground: true,
                                }));
                                out.push(PlayEvent::RotateHead(entity_cb::RotateHead {
                                    entity_id,
                                    head_yaw: angle(yaw),
                                }));
                            }
                            if fake.parts != 0 {
                                out.push(PlayEvent::SetEntityData(meta_cb::SetEntityData {
                                    entity_id,
                                    entries: vec![EntityDataEntry {
                                        index: PLAYER_SKIN_PARTS,
                                        value: EntityDataValue::Byte(fake.parts),
                                    }],
                                }));
                            }
                        }
                    }
                }
                self.next_entity_id = next;
            }
            // `ride <player> mount @e[tag=x,limit=1]`: the fake player sits on the summoned entity. The
            // client puts a rider in the seat itself; the server only lists it as a passenger.
            ("ride", target)
                if word(2) == "mount" && self.fakes.iter().any(|f| fake_selected(f, target)) =>
            {
                let tag = word(3)
                    .split("tag=")
                    .nth(1)
                    .and_then(|t| t.split([',', ']']).next())
                    .unwrap_or("");
                let vehicle = self
                    .summoned
                    .iter()
                    .find(|(.., tags)| tags.iter().any(|t| t == tag))
                    .map(|(id, ..)| *id)
                    .context("ride: no summoned entity with that tag")?;
                let at = self.summoned_at.get(&vehicle).copied().unwrap_or_default();
                let at_y = at[1] - f64::from(Y_SHIFT);
                let spawn = format!("tp {target} {} {at_y} {} 180 0", at[0], at[2]);
                out.extend(self.command(&spawn, entity_id, (items, blocks))?);
                let rider = self
                    .fakes
                    .iter()
                    .find(|f| fake_selected(f, target))
                    .and_then(|f| f.entity)
                    .context("ride: the player has no entity")?;
                out.push(PlayEvent::Passengers(entity_cb::SetPassengers {
                    entity_id: vehicle,
                    passengers: vec![rider],
                }));
            }
            // Back to the start: the player fell while the world loaded, before it could hover.
            ("harness_start", _) => {
                let [x, y, z] = self.start.position;
                out.push(PlayEvent::Position(play_cb::SyncPosition {
                    teleport_id: TELEPORT_ID,
                    position: [x, y + f64::from(Y_SHIFT), z],
                    motion: [0.0; 3],
                    yaw: self.start.yaw,
                    pitch: self.start.pitch,
                    relative: 0,
                }));
            }
            ("held_slot", _) => {
                out.push(PlayEvent::HeldSlot(word(1).parse().context("a slot")?));
            }
            ("gamemode", _) => {
                let mode = match word(1) {
                    "survival" => 0,
                    "creative" => 1,
                    "adventure" => 2,
                    "spectator" => 3,
                    other => bail!("game mode {other} is not supported"),
                };
                self.game_mode = mode as i8;
                // The game event is what changes the player; the info update is the tab list.
                out.push(PlayEvent::GameEvent(play_cb::GameEvent {
                    reason: 3,
                    value: mode as f32,
                }));
                // A real server sets the spectator flying, which widens the view.
                if mode == 3 {
                    out.push(PlayEvent::Abilities(play_cb::PlayerAbilities {
                        flags: 0x07,
                        flying_speed: 0.05,
                        walking_speed: 0.1,
                    }));
                }
                out.push(PlayEvent::PlayerInfoUpdate(entity_cb::PlayerInfoUpdate {
                    actions: entity_cb::ACTION_UPDATE_GAME_MODE,
                    entries: vec![entity_cb::PlayerInfoEntry {
                        uuid: ORACLE_OWN_UUID,
                        game_mode: Some(mode),
                        ..Default::default()
                    }],
                }));
            }
            // `op` and `deop`: the server tells the player its permission level (4 or 0).
            ("op" | "deop", _) => {
                out.push(PlayEvent::EntityEvent(entity_cb::EntityEvent {
                    entity_id: player_id,
                    status: if word(0) == "op" { 28 } else { 24 },
                }));
            }
            ("cooldown", group) => {
                out.push(PlayEvent::Cooldown(slot_cb::Cooldown {
                    cooldown_group: group.to_string(),
                    cooldown_ticks: word(2).parse().context("cooldown ticks")?,
                }));
            }
            // `item replace entity @p weapon.offhand with <item>`: the server sends the slot.
            ("item", "replace") => {
                let slot = match word(4) {
                    "weapon.offhand" => OFFHAND_MENU,
                    "weapon.mainhand" => MENU_HOTBAR + self.selected as i16,
                    "armor.head" => MENU_ARMOUR[3],
                    "armor.chest" => MENU_ARMOUR[2],
                    "armor.legs" => MENU_ARMOUR[1],
                    "armor.feet" => MENU_ARMOUR[0],
                    other => match other
                        .strip_prefix("hotbar.")
                        .and_then(|n| n.parse::<i16>().ok())
                        .filter(|n| (0..9).contains(n))
                    {
                        Some(n) => MENU_HOTBAR + n,
                        None => bail!("item replace slot {other} is not replayed"),
                    },
                };
                let (item, components) = word(6)
                    .split_once('[')
                    .map_or((word(6), ""), |(item, rest)| (item, rest));
                let mut stack = if item == "minecraft:air" {
                    Slot::empty()
                } else {
                    Self::item_slot(items, item, 1).context("unknown item")?
                };
                stack.added.extend(camera_overlay_component(components));
                out.push(Self::slot_event(slot, stack));
            }
            ("setblock", _) => {
                let mut parts = line.splitn(5, ' ');
                let _ = parts.next();
                let mut at = [0i32; 3];
                for slot in &mut at {
                    *slot = parts
                        .next()
                        .and_then(|p| p.parse().ok())
                        .context("setblock needs three block coordinates")?;
                }
                let rest = parts.next().context("setblock needs a block")?.trim();
                let (state, data) = match rest.find('{') {
                    Some(at) => (&rest[..at], Some(&rest[at..])),
                    None => (rest, None),
                };
                let location = BlockPos {
                    x: at[0],
                    y: at[1] + Y_SHIFT,
                    z: at[2],
                };
                // Fire at the player's feet sets the player alight: the server sends the burning flag.
                if (state.contains("fire") || state.contains("lava")) && at == [0, 4, 0] {
                    out.push(PlayEvent::SetEntityData(meta_cb::SetEntityData {
                        entity_id,
                        entries: vec![EntityDataEntry {
                            index: 0,
                            value: EntityDataValue::Byte(1),
                        }],
                    }));
                }
                if let Some(id) = Self::state_id(blocks, state) {
                    out.push(PlayEvent::BlockUpdate(play_cb::BlockUpdate {
                        location,
                        block_state: id as i32,
                    }));
                }
                // A skull without a profile and a banner without patterns still get a (nearly
                // empty) block entity from the real server, and they are drawn from it.
                let empty_skull = data.is_none()
                    && (state.ends_with("_head")
                        || state.contains("_head[")
                        || state.contains("_skull")
                        || state.contains("_banner"));
                if let Some(data) = data {
                    out.push(PlayEvent::BlockEntity(Box::new(play_cb::BlockEntityData {
                        location,
                        kind: 0,
                        data: Some(crate::v774_shots_snbt::parse(data)?),
                    })));
                } else if empty_skull {
                    out.push(PlayEvent::BlockEntity(Box::new(play_cb::BlockEntityData {
                        location,
                        kind: 0,
                        data: Some(mako_protocol::v774::nbt::Nbt::Compound(Vec::new())),
                    })));
                }
            }
            // `execute as @a in <dimension> run tp ...`: the server sends a Respawn for the new
            // dimension. The real client's loading screen never closed in the oracle's empty
            // worlds, so the harness keeps ours open too.
            // `execute in <dimension> run fill ...`: the oracle builds terrain in the End; ours
            // draws the scenario's `blocks` instead.
            ("execute", _) if line.contains(" run fill ") => {}
            ("execute", _) if line.contains(" run tp ") => {
                let dimension = line
                    .split(" in ")
                    .nth(1)
                    .and_then(|rest| rest.split_whitespace().next())
                    .context("execute needs a dimension after in")?;
                // An End has terrain under the player in the real client, so its loading screen
                // closes; the other dimensions stay empty in the oracle and stay held.
                self.hold_loading = dimension != "minecraft:the_end";
                // The End's dragon shows its bar with the music and fog flags (the oracle's run).
                // (only near the main island, as in the real End; far out there is no fight).
                let near_island = line
                    .split(" run tp ")
                    .nth(1)
                    .map(|rest| {
                        let n: Vec<f64> = rest
                            .split_whitespace()
                            .skip(1)
                            .filter_map(|w| w.parse().ok())
                            .collect();
                        n.first().is_none_or(|x| x.abs() < 300.0)
                            && n.get(2).is_none_or(|z| z.abs() < 300.0)
                    })
                    .unwrap_or(true);
                if dimension == "minecraft:the_end" && near_island {
                    out.push(PlayEvent::BossEvent(Box::new(hud_cb::BossEvent {
                        uuid: 0x64_72_61_67_6f_6e,
                        action: hud_cb::BossBarAction::Add {
                            title: Nbt::String("Ender Dragon".into()),
                            health: 1.0,
                            color: bar_colour("pink"),
                            dividers: 0,
                            flags: 6,
                        },
                    })));
                }
                out.push(PlayEvent::Respawn(Box::new(play_cb::Respawn {
                    spawn: mako_protocol::v774::play::SpawnInfo {
                        dimension_type: 0,
                        dimension: dimension.to_string(),
                        hashed_seed: 0,
                        game_mode: self.game_mode,
                        previous_game_mode: 255,
                        debug: false,
                        flat: true,
                        death: None,
                        portal_cooldown: 0,
                        sea_level: 63,
                    },
                    copy_metadata: 0x03,
                })));
                // "Start waiting for level chunks": the loading screen's closing rule begins.
                out.push(PlayEvent::GameEvent(play_cb::GameEvent {
                    reason: 13,
                    value: 0.0,
                }));
                // The End has chunks under the player in the real client; ours has the start
                // column only, so the player is placed there with the command's height and look.
                if dimension == "minecraft:the_end" {
                    // The scenario's player flies in creative; the Respawn above reset it.
                    out.push(PlayEvent::GameEvent(play_cb::GameEvent {
                        reason: 3,
                        value: 1.0,
                    }));
                    out.push(PlayEvent::Abilities(play_cb::PlayerAbilities {
                        flags: 0x0f,
                        flying_speed: 0.05,
                        walking_speed: 0.1,
                    }));
                    let tail: Vec<f64> = line
                        .split(" run tp ")
                        .nth(1)
                        .map(|rest| {
                            rest.split_whitespace()
                                .skip(1)
                                .filter_map(|w| w.parse().ok())
                                .collect()
                        })
                        .unwrap_or_default();
                    // Ours has no End terrain to stand on (creative flying is not replayed), so
                    // the player keeps the start height above the flat floor.
                    let [x, y, z] = self.start.position;
                    out.push(PlayEvent::Position(play_cb::SyncPosition {
                        teleport_id: TELEPORT_ID + 100,
                        position: [x, y + f64::from(Y_SHIFT), z],
                        motion: [0.0; 3],
                        yaw: tail.get(3).copied().unwrap_or(0.0) as f32,
                        pitch: tail.get(4).copied().unwrap_or(0.0) as f32,
                        relative: 0,
                    }));
                }
            }
            ("waypoint_hex", hex) => {
                let mut packet = <play_cb::TrackedWaypoint as mako_protocol::Packet>::decode_body(
                    &mut hex_bytes(hex).as_slice(),
                )?;
                // The harness world sits `Y_SHIFT` blocks below the oracle's.
                if let play_cb::WaypointData::Block { y, .. } = &mut packet.waypoint.data {
                    *y = y.saturating_add(Y_SHIFT);
                }
                out.push(PlayEvent::TrackedWaypoint(Box::new(packet)));
            }
            ("experience_hex", hex) => out.push(PlayEvent::Experience(
                <play_cb::SetExperience as mako_protocol::Packet>::decode_body(
                    &mut hex_bytes(hex).as_slice(),
                )?,
            )),
            ("server_close", _) => out.push(PlayEvent::CloseContainer(entity_cb::CloseContainer {
                container_id: 0,
            })),
            // The player is back at the start with full health, as after an immediate respawn.
            ("respawn", _) => {
                out.push(PlayEvent::Respawn(Box::new(play_cb::Respawn {
                    spawn: mako_protocol::v774::play::SpawnInfo {
                        dimension_type: 0,
                        dimension: "minecraft:overworld".to_string(),
                        hashed_seed: 0,
                        game_mode: self.game_mode,
                        previous_game_mode: 255,
                        debug: false,
                        flat: true,
                        death: None,
                        portal_cooldown: 0,
                        sea_level: 63,
                    },
                    copy_metadata: 0,
                })));
                out.push(PlayEvent::GameEvent(play_cb::GameEvent {
                    reason: 13,
                    value: 0.0,
                }));
                let [x, y, z] = self.start.position;
                out.push(PlayEvent::Position(play_cb::SyncPosition {
                    teleport_id: TELEPORT_ID + 101,
                    position: [x, y + f64::from(Y_SHIFT), z],
                    motion: [0.0; 3],
                    yaw: 0.0,
                    pitch: 0.0,
                    relative: 0,
                }));
                self.health = 20.0;
                out.push(PlayEvent::Health(play_cb::SetHealth {
                    health: self.health,
                    food: self.food,
                    saturation: 5.0,
                }));
            }
            // The death screen never shows with an immediate respawn.
            ("gamerule", "minecraft:immediate_respawn") => {}
            ("bossbar", _) => self.bossbar(line, &words, &mut out)?,
            ("scoreboard", _) => self.scoreboard(line, &words, entity_id, &mut out)?,
            ("team", _) => self.team(line, &words, &mut out)?,
            ("summon", _) => {
                let raw_type = word(1);
                // A wither shows its boss bar with the `darken` flag (the oracle's `30_boss_wither`).
                if raw_type == "minecraft:wither" {
                    out.push(PlayEvent::BossEvent(Box::new(hud_cb::BossEvent {
                        uuid: 0x77_69_74_68_65_72,
                        action: hud_cb::BossBarAction::Add {
                            title: Nbt::String("Wither".into()),
                            health: 1.0,
                            color: bar_colour("purple"),
                            dividers: 0,
                            flags: 1,
                        },
                    })));
                }
                let mannequin = raw_type == "minecraft:mannequin";
                let kind = self
                    .names
                    .entity_types
                    .get(raw_type)
                    .copied()
                    .or_else(|| {
                        mannequin
                            .then(|| self.names.entity_types.get("minecraft:player").copied())
                            .flatten()
                    })
                    .with_context(|| format!("no entity type {raw_type}"))?;
                let coord = |i: usize, center_int: bool| -> Result<f64> {
                    let raw = word(i);
                    let val: f64 = raw
                        .parse()
                        .with_context(|| format!("summon needs a number at {i}"))?;
                    Ok(if center_int && !raw.contains('.') {
                        val + 0.5
                    } else {
                        val
                    })
                };
                let mut position = [
                    coord(2, true)?,
                    coord(3, false)? + f64::from(Y_SHIFT),
                    coord(4, true)?,
                ];
                // Item frames and paintings: `Facing` is a direction id, the position
                // the real server sends is the centre of the thin box, one 32nd in
                // front of the wall (the summon coordinates name the block).
                let hanging = matches!(
                    raw_type,
                    "minecraft:item_frame" | "minecraft:glow_item_frame" | "minecraft:painting"
                );
                let direction: i32 = ["Facing:", "facing:"]
                    .iter()
                    .find_map(|key| line.find(key).map(|at| &line[at + key.len()..]))
                    .and_then(|rest| {
                        rest.chars()
                            .take_while(char::is_ascii_digit)
                            .collect::<String>()
                            .parse()
                            .ok()
                    })
                    .unwrap_or(3);
                let painting_variant = line.find("variant:\"").map(|at| {
                    line[at + 9..]
                        .split('"')
                        .next()
                        .unwrap_or("")
                        .trim_start_matches("minecraft:")
                        .to_string()
                });
                let painting_size = painting_variant
                    .as_deref()
                    .filter(|_| raw_type == "minecraft:painting")
                    .map_or((1, 1), painting_size);
                if hanging {
                    let (fx, fz) = match direction {
                        2 => (0.0, -1.0),
                        4 => (-1.0, 0.0),
                        5 => (1.0, 0.0),
                        0 | 1 => (0.0, 0.0),
                        _ => (0.0, 1.0),
                    };
                    let block = position.map(f64::floor);
                    // A painting with an even width or height is centred on the
                    // block's far corner.
                    let sideways = if painting_size.0 % 2 == 0 { 0.5 } else { 0.0 };
                    let lift = if painting_size.1 % 2 == 0 { 0.5 } else { 0.0 };
                    position = [
                        block[0] + 0.5 - fx * 0.46875 + fz * sideways,
                        // Facing up the frame lies on the floor of its cell, facing down it hangs
                        // from the ceiling of it.
                        block[1]
                            + 0.5
                            + lift
                            + [0.46875, -0.46875, 0.0, 0.0, 0.0, 0.0][direction as usize % 6],
                        block[2] + 0.5 - fz * 0.46875 - fx * sideways,
                    ];
                }
                // Rotation:[yaw,pitch] in the NBT after the position.
                let (mut yaw, mut pitch) = (0.0f32, 0.0f32);
                if let Some(at) = line.find("Rotation:[") {
                    let inner = line[at + 10..].split(']').next().unwrap_or("");
                    let mut angles = inner
                        .split(',')
                        .filter_map(|a| a.trim().trim_end_matches('f').parse::<f32>().ok());
                    yaw = angles.next().unwrap_or(0.0);
                    pitch = angles.next().unwrap_or(0.0);
                }
                let motion: [f64; 3] = line.find("Motion:[").map_or([0.0; 3], |at| {
                    let mut v = line[at + 8..]
                        .split(']')
                        .next()
                        .unwrap_or("")
                        .split(',')
                        .filter_map(|a| a.trim().parse::<f64>().ok());
                    [
                        v.next().unwrap_or(0.0),
                        v.next().unwrap_or(0.0),
                        v.next().unwrap_or(0.0),
                    ]
                });
                let angle = |degrees: f32| (degrees / 360.0 * 256.0).round() as i32 as i8;
                let entity_id = self.next_entity_id;
                self.next_entity_id += 1;
                self.spawned.push(entity_id);
                let tags = line.find("Tags:[").map_or_else(Vec::new, |at| {
                    line[at + 6..]
                        .split(']')
                        .next()
                        .unwrap_or("")
                        .split(',')
                        .map(|t| t.trim().trim_matches('"').to_string())
                        .collect()
                });
                let mut uuid = if mannequin {
                    1
                } else {
                    0x5a17_0000_0000_0000_0000_0000_0000_0000 + entity_id as u128
                };
                // `Tags:["phase=<radians>"]` fixes the start angle of a dropped item: the real
                // client's is random per item, so a comparison fits one from the first frames.
                if let Some(phase) = tags
                    .iter()
                    .find_map(|t| t.strip_prefix("phase=")?.parse::<f32>().ok())
                {
                    let units = ((phase / std::f32::consts::TAU).rem_euclid(1.0) * 65536.0) as u128;
                    uuid |= (0xFADE << 96) | (units << 80);
                }
                self.summoned
                    .push((entity_id, uuid, raw_type.to_string(), tags));
                self.summoned_at.insert(entity_id, position);
                if let Some(explicit) = summon_uuid(line) {
                    uuid = explicit;
                    self.with_uuid.push(entity_id);
                    if let Some(last) = self.summoned.last_mut() {
                        last.1 = explicit;
                    }
                }
                out.push(PlayEvent::SpawnEntity(Box::new(entity_cb::SpawnEntity {
                    entity_id,
                    // An odd default-skin hash gives the slim Alex skin, which the real mannequin wears.
                    uuid,
                    kind,
                    position,
                    // A shot arrow flies along its Motion: the client turns it from this.
                    velocity: mako_protocol::v774::entities::LpVec3(
                        if matches!(
                            raw_type,
                            "minecraft:arrow" | "minecraft:spectral_arrow" | "minecraft:trident"
                        ) {
                            motion
                        } else {
                            [0.0; 3]
                        },
                    ),
                    pitch: angle(pitch),
                    yaw: angle(yaw),
                    head_yaw: angle(yaw),
                    data: if hanging {
                        direction
                    } else if raw_type == "minecraft:falling_block" {
                        // The block it is, by state id (sand when the command names none).
                        Self::state_in(blocks, line, "BlockState:{Name:\"")
                            .or_else(|| Self::state_id(blocks, "minecraft:sand"))
                            .map_or(0, |state| state as i32)
                    } else {
                        0
                    },
                })));
                if raw_type == "minecraft:end_crystal" {
                    let entries = crystal_data(line);
                    if !entries.is_empty() {
                        out.push(PlayEvent::SetEntityData(meta_cb::SetEntityData {
                            entity_id,
                            entries,
                        }));
                    }
                }
                // attributes:[{id:"minecraft:scale",base:3.0d}] in the NBT.
                if let Some(scale) = line
                    .split("minecraft:scale\",base:")
                    .nth(1)
                    .and_then(|rest| {
                        rest.chars()
                            .take_while(|c| c.is_ascii_digit() || *c == '.')
                            .collect::<String>()
                            .parse::<f64>()
                            .ok()
                    })
                    && let Some(&id) = self.names.attributes.get("minecraft:scale")
                {
                    out.push(PlayEvent::Attributes(entity_cb::UpdateAttributes {
                        entity_id,
                        attributes: vec![entity_cb::EntityAttribute {
                            id,
                            base: scale,
                            modifiers: Vec::new(),
                        }],
                    }));
                }
                // equipment:{head:{id:"minecraft:iron_helmet"},mainhand:{...}} in the NBT.
                let mut slots = Vec::new();
                for (key, slot_id) in [
                    ("mainhand", 0u8),
                    ("offhand", 1),
                    ("feet", 2),
                    ("legs", 3),
                    ("chest", 4),
                    ("head", 5),
                    ("body", 6),
                    ("saddle", 7),
                ] {
                    let Some(at) = line.find(&format!("{key}:{{id:\"")) else {
                        continue;
                    };
                    let from = at + key.len() + 6;
                    let name = line[from..].split('"').next().unwrap_or("");
                    if let Some(mut slot) = Self::item_slot(items, name, 1) {
                        // components:{"minecraft:dyed_color":N} of this item
                        let item_text = line[from..].split("}}").next().unwrap_or("");
                        Self::glint_override(&mut slot, item_text);
                        // "minecraft:charged_projectiles":[{id:"minecraft:arrow",...}]
                        if let Some(shot) = item_text
                            .split("charged_projectiles\":[{id:\"")
                            .nth(1)
                            .and_then(|rest| rest.split('"').next())
                            .and_then(|name| Self::item_slot(items, name, 1))
                        {
                            slot.added
                                .push(DataComponent::ChargedProjectiles(vec![shot]));
                        }
                        if let Some(dye) = item_text.split("dyed_color\":").nth(1)
                            && let Ok(rgb) = dye
                                .chars()
                                .take_while(char::is_ascii_digit)
                                .collect::<String>()
                                .parse::<i32>()
                        {
                            slot.added.push(DataComponent::DyedColor(rgb));
                        }
                        // "minecraft:trim":{pattern:"minecraft:wild",material:"minecraft:gold"}
                        if let Some(trim) = item_text.split("minecraft:trim\":{").nth(1) {
                            let field = |key: &str| {
                                trim.split(&format!("{key}:\"minecraft:"))
                                    .nth(1)
                                    .and_then(|rest| rest.split('"').next())
                            };
                            if let (Some(pattern), Some(material)) =
                                (field("pattern"), field("material"))
                            {
                                slot.added.push(trim_component(pattern, material));
                            }
                        }
                        // "minecraft:profile":{texture:"minecraft:entity/player/wide/kai"} names a
                        // default skin; {hash:"<hex>"} (this harness only) names a skin of the
                        // cache folder, `skins/<hex>.png`, which is read without any network.
                        if let Some(profile) = item_text.split("minecraft:profile\":{").nth(1) {
                            let field = |key: &str| {
                                profile
                                    .split(&format!("{key}:\""))
                                    .nth(1)
                                    .and_then(|rest| rest.split('"').next())
                                    .map(str::to_string)
                            };
                            use base64::Engine as _;
                            let properties = field("hash")
                                .map(|hash| {
                                    let json = format!(
                                        r#"{{"textures":{{"SKIN":{{"url":"http://textures.minecraft.net/texture/{hash}"}}}}}}"#
                                    );
                                    vec![mako_protocol::v774::login::ProfileProperty {
                                        name: "textures".to_string(),
                                        value: base64::engine::general_purpose::STANDARD.encode(json),
                                        signature: None,
                                    }]
                                })
                                .unwrap_or_default();
                            slot.added.push(DataComponent::Profile(Box::new(
                                mako_protocol::v774::slot::ResolvableProfile {
                                    profile: mako_protocol::v774::slot::ProfileKind::Partial {
                                        name: None,
                                        uuid: None,
                                        properties,
                                    },
                                    skin_patch: mako_protocol::v774::slot::PlayerSkinPatch {
                                        body: field("texture"),
                                        ..Default::default()
                                    },
                                },
                            )));
                        }
                        slots.push((slot_id, slot));
                    }
                }
                if !slots.is_empty() {
                    out.push(PlayEvent::SetEquipment(slot_cb::SetEquipment {
                        entity_id,
                        slots,
                    }));
                }
                let mut meta = Vec::new();
                if let Some(at) = line.find("CustomName:") {
                    let value = &line[at + 11..];
                    let parsed = if let Some(string) = value.strip_prefix('"') {
                        Some(Value::String(string.split('"').next().unwrap_or("").into()))
                    } else if value.starts_with('{') {
                        let body = value.split('}').next().unwrap_or("");
                        let mut object = serde_json::Map::new();
                        for pair in body.trim_start_matches('{').split(',') {
                            if let Some((key, val)) = pair.split_once(':') {
                                let val = val.trim().trim_matches('"');
                                object.insert(
                                    key.trim().into(),
                                    match val {
                                        "true" => Value::Bool(true),
                                        "false" => Value::Bool(false),
                                        other => Value::String(other.into()),
                                    },
                                );
                            }
                        }
                        Some(Value::Object(object))
                    } else {
                        None
                    };
                    if let Some(parsed) = parsed {
                        meta.push(EntityDataEntry {
                            index: 2,
                            value: EntityDataValue::OptionalComponent(Some(Box::new(component(
                                &parsed,
                            )))),
                        });
                    }
                }
                // profile:{texture:"..",model:"slim",cape:"..",elytra:".."} of a mannequin.
                if mannequin && let Some(at) = line.find("profile:{") {
                    let body = line[at + 9..].split('}').next().unwrap_or("");
                    let field = |key: &str| {
                        body.find(&format!("{key}:\""))
                            .map(|k| body[k + key.len() + 2..].split('"').next().unwrap_or(""))
                            .map(str::to_string)
                    };
                    let patch = mako_protocol::v774::slot::PlayerSkinPatch {
                        body: field("texture"),
                        cape: field("cape"),
                        elytra: field("elytra"),
                        model: field("model").map(|m| i32::from(m == "slim")),
                    };
                    meta.push(EntityDataEntry {
                        index: 17,
                        value: EntityDataValue::ResolvableProfile(Box::new(
                            mako_protocol::v774::slot::ResolvableProfile {
                                profile: mako_protocol::v774::slot::ProfileKind::Partial {
                                    name: None,
                                    uuid: None,
                                    properties: Vec::new(),
                                },
                                skin_patch: patch,
                            },
                        )),
                    });
                }
                if raw_type == "minecraft:item"
                    && let Some(at) = line.find("Item:{id:\"")
                {
                    let from = at + 10;
                    let name = line[from..].split('"').next().unwrap_or("");
                    let count = line[from..]
                        .split("count:")
                        .nth(1)
                        .and_then(|c| {
                            c.chars()
                                .take_while(char::is_ascii_digit)
                                .collect::<String>()
                                .parse()
                                .ok()
                        })
                        .unwrap_or(1);
                    if let Some(mut slot) = Self::item_slot(items, name, count) {
                        Self::glint_override(&mut slot, line);
                        meta.push(EntityDataEntry {
                            index: 8,
                            value: EntityDataValue::ItemStack(Box::new(slot)),
                        });
                    }
                }
                if raw_type.ends_with("item_frame")
                    && let Some(at) = line.find("Item:{id:\"")
                {
                    let from = at + 10;
                    let name = line[from..].split('"').next().unwrap_or("");
                    if let Some(mut slot) = Self::item_slot(items, name, 1) {
                        Self::glint_override(&mut slot, line);
                        if let Some(at) = line.find("\"minecraft:map_id\":") {
                            let id: i32 = line[at + 19..]
                                .chars()
                                .take_while(char::is_ascii_digit)
                                .collect::<String>()
                                .parse()
                                .unwrap_or(0);
                            slot.added.push(DataComponent::MapId(id));
                        }
                        meta.push(EntityDataEntry {
                            index: 9,
                            value: EntityDataValue::ItemStack(Box::new(slot)),
                        });
                    }
                }
                if raw_type.ends_with("item_frame") && line.contains("ItemRotation:") {
                    let at = line.find("ItemRotation:").unwrap_or(0) + 13;
                    let rotation: i32 = line[at..]
                        .chars()
                        .take_while(char::is_ascii_digit)
                        .collect::<String>()
                        .parse()
                        .unwrap_or(0);
                    meta.push(EntityDataEntry {
                        index: 10,
                        value: EntityDataValue::Int(rotation),
                    });
                }
                if raw_type == "minecraft:experience_orb"
                    && let Some(at) = line.find("Value:")
                {
                    let value: i32 = line[at + 6..]
                        .chars()
                        .take_while(char::is_ascii_digit)
                        .collect::<String>()
                        .parse()
                        .unwrap_or(0);
                    meta.push(EntityDataEntry {
                        index: 8,
                        value: EntityDataValue::Int(value),
                    });
                }
                if let Some(name) = &painting_variant
                    && raw_type == "minecraft:painting"
                {
                    meta.push(EntityDataEntry {
                        index: 8,
                        value: EntityDataValue::PaintingVariant(Box::new(
                            mako_protocol::v774::slot::RegistryHolder::Direct(Box::new(
                                mako_protocol::v774::slot::PaintingVariantData {
                                    width: painting_size.0,
                                    height: painting_size.1,
                                    asset_id: format!("minecraft:{name}"),
                                    title: None,
                                    author: None,
                                },
                            )),
                        )),
                    });
                }
                if line.contains("NoGravity:1b") {
                    meta.push(EntityDataEntry {
                        index: 5,
                        value: EntityDataValue::Boolean(true),
                    });
                }
                // A trident with enchantments in its item is synced with the glint (12) set.
                if raw_type == "minecraft:trident" && line.contains("inGround:1b") {
                    meta.push(EntityDataEntry {
                        index: 10,
                        value: EntityDataValue::Boolean(true),
                    });
                }
                if raw_type == "minecraft:trident" && line.contains("minecraft:enchantments") {
                    meta.push(EntityDataEntry {
                        index: 12,
                        value: EntityDataValue::Boolean(true),
                    });
                }
                if line.contains("CustomNameVisible:1b") {
                    meta.push(EntityDataEntry {
                        index: 3,
                        value: EntityDataValue::Boolean(true),
                    });
                }
                // Fire:<ticks>, Invisible:1b or an invisibility effect, and pose:"crouching" are
                // bits of the shared flags byte (index 0); one entry so none overwrites another.
                let mut flags = 0u8;
                // What a rider carries in `Passengers` is the rider's, not the vehicle's.
                let own_line = line.split("Passengers:[").next().unwrap_or(line);
                if own_line.contains("Fire:") {
                    flags |= 0x01;
                }
                if line.contains("pose:\"crouching\"") {
                    flags |= 0x02;
                }
                if line.contains("Invisible:1b") || line.contains("minecraft:invisibility") {
                    flags |= 0x20;
                }
                if flags != 0 {
                    meta.push(EntityDataEntry {
                        index: 0,
                        value: EntityDataValue::Byte(flags as i8),
                    });
                }
                if line.contains("pose:\"crouching\"") {
                    meta.push(EntityDataEntry {
                        index: 6,
                        value: EntityDataValue::Pose(5),
                    });
                }
                for (name, id) in [("swimming", 3), ("fall_flying", 1)] {
                    if line.contains(&format!("pose:\"{name}\"")) {
                        meta.push(EntityDataEntry {
                            index: 6,
                            value: EntityDataValue::Pose(id),
                        });
                    }
                }
                if (line.contains("IsBaby:1b") || line.contains("Age:-"))
                    && let Some(idx) = mako_world_v774::sizes::baby_metadata_index(raw_type)
                {
                    meta.push(EntityDataEntry {
                        index: idx,
                        value: EntityDataValue::Boolean(true),
                    });
                }
                if let Some(at) = line.find("Size:") {
                    let rest_nbt = &line[at + 5..];
                    let digits: String = rest_nbt
                        .chars()
                        .take_while(|c| c.is_ascii_digit() || *c == '-')
                        .collect();
                    if let Ok(nbt_size) = digits.parse::<i32>() {
                        meta.push(EntityDataEntry {
                            index: 16,
                            value: EntityDataValue::Int((nbt_size + 1).max(1)),
                        });
                    }
                }
                if line.contains("LeftHanded:1b") {
                    meta.push(EntityDataEntry {
                        index: 15,
                        value: EntityDataValue::Byte(0x02),
                    });
                }
                if raw_type == "minecraft:armor_stand" {
                    let mut flags = 0i8;
                    if line.contains("Small:1b") {
                        flags |= 0x01;
                    }
                    if line.contains("ShowArms:1b") {
                        flags |= 0x04;
                    }
                    if line.contains("NoBasePlate:1b") {
                        flags |= 0x08;
                    }
                    if flags != 0 {
                        meta.push(EntityDataEntry {
                            index: 15,
                            value: EntityDataValue::Byte(flags),
                        });
                    }
                }
                if let Some(at) = line.find("VillagerData:{") {
                    let block = line[at + 14..].split('}').next().unwrap_or("");
                    let str_field = |key: &str| {
                        let pat = format!("{key}:\"");
                        block
                            .find(&pat)
                            .and_then(|i| block[i + pat.len()..].split('"').next())
                    };
                    let kind = match str_field("type").unwrap_or("minecraft:plains") {
                        "minecraft:desert" => 0,
                        "minecraft:jungle" => 1,
                        "minecraft:plains" => 2,
                        "minecraft:savanna" => 3,
                        "minecraft:snow" => 4,
                        "minecraft:swamp" => 5,
                        "minecraft:taiga" => 6,
                        _ => 2,
                    };
                    let profession = match str_field("profession").unwrap_or("minecraft:none") {
                        "minecraft:none" => 0,
                        "minecraft:armorer" => 1,
                        "minecraft:butcher" => 2,
                        "minecraft:cartographer" => 3,
                        "minecraft:cleric" => 4,
                        "minecraft:farmer" => 5,
                        "minecraft:fisherman" => 6,
                        "minecraft:fletcher" => 7,
                        "minecraft:leatherworker" => 8,
                        "minecraft:librarian" => 9,
                        "minecraft:mason" => 10,
                        "minecraft:nitwit" => 11,
                        "minecraft:shepherd" => 12,
                        "minecraft:toolsmith" => 13,
                        "minecraft:weaponsmith" => 14,
                        _ => 0,
                    };
                    let level = block
                        .find("level:")
                        .and_then(|i| {
                            let s: String = block[i + 6..]
                                .chars()
                                .take_while(|c| c.is_ascii_digit())
                                .collect();
                            s.parse::<i32>().ok()
                        })
                        .unwrap_or(1);
                    meta.push(EntityDataEntry {
                        index: 18,
                        value: EntityDataValue::VillagerData {
                            kind,
                            profession,
                            level,
                        },
                    });
                }
                if raw_type.ends_with("boat") || raw_type.ends_with("raft") {
                    // The paddle flags the oracle's boats carry in entity data 11 and 12.
                    for (key, index) in
                        [("LeftPaddleTurning:1b", 11), ("RightPaddleTurning:1b", 12)]
                    {
                        if line.contains(key) {
                            meta.push(EntityDataEntry {
                                index,
                                value: EntityDataValue::Boolean(true),
                            });
                        }
                    }
                }
                if raw_type.ends_with("minecart") {
                    // DisplayState:{Name:"minecraft:pumpkin"} and DisplayOffset:2.
                    if let Some(at) = line.find("DisplayState:{Name:\"") {
                        let name = line[at + 20..].split('"').next().unwrap_or("");
                        if let Some(state) = Self::state_id(blocks, name) {
                            meta.push(EntityDataEntry {
                                index: 11,
                                value: EntityDataValue::BlockState(state as i32),
                            });
                        }
                    }
                    if let Some(offset) = nbt_number(line, "DisplayOffset:") {
                        meta.push(EntityDataEntry {
                            index: 12,
                            value: EntityDataValue::Int(offset),
                        });
                    }
                }
                meta.extend(passive_meta(raw_type, line));
                meta.extend(display_meta(raw_type, line));
                if raw_type.ends_with("block_display")
                    && let Some(state) = Self::state_in(blocks, line, "block_state:{Name:\"")
                {
                    meta.push(EntityDataEntry {
                        index: mako_world_v774::display::META_BLOCK_STATE,
                        value: EntityDataValue::BlockState(state as i32),
                    });
                }
                if raw_type == "minecraft:tnt" {
                    // Entity data as the real server sent it (oracle run 51201288844): 8 the fuse,
                    // 9 the block.
                    if let Some(fuse) = nbt_number(line, "fuse:") {
                        meta.push(EntityDataEntry {
                            index: 8,
                            value: EntityDataValue::Int(fuse),
                        });
                    }
                    if let Some(state) = Self::state_in(blocks, line, "block_state:{Name:\"") {
                        meta.push(EntityDataEntry {
                            index: 9,
                            value: EntityDataValue::BlockState(state as i32),
                        });
                    }
                }
                if raw_type.ends_with("item_display") {
                    if let Some(at) = line.find("item:{id:\"") {
                        let name = line[at + 10..].split('"').next().unwrap_or("");
                        if let Some(mut slot) = Self::item_slot(items, name, 1) {
                            Self::glint_override(&mut slot, line);
                            meta.push(EntityDataEntry {
                                index: mako_world_v774::display::META_ITEM,
                                value: EntityDataValue::ItemStack(Box::new(slot)),
                            });
                        }
                    }
                    let context = match nbt_text(line, "item_display:") {
                        Some("thirdperson_lefthand") => 1,
                        Some("thirdperson_righthand") => 2,
                        Some("firstperson_lefthand") => 3,
                        Some("firstperson_righthand") => 4,
                        Some("head") => 5,
                        Some("gui") => 6,
                        Some("ground") => 7,
                        Some("fixed") => 8,
                        _ => 0,
                    };
                    if context != 0 {
                        meta.push(EntityDataEntry {
                            index: mako_world_v774::display::META_ITEM_CONTEXT,
                            value: EntityDataValue::Byte(context),
                        });
                    }
                }
                if !meta.is_empty() {
                    out.push(PlayEvent::SetEntityData(meta_cb::SetEntityData {
                        entity_id,
                        entries: meta,
                    }));
                }
                // Passengers:[{id:"minecraft:villager",...},...]: each rider summoned at the same
                // spot and all linked like the server's Set Passengers.
                if let Some(at) = line.find("Passengers:[") {
                    let list = line[at..].split("}]").next().unwrap_or("");
                    let riders: Vec<(String, bool)> = list
                        .split("id:\"")
                        .skip(1)
                        .map(|r| {
                            (
                                r.split('"').next().unwrap_or("").to_string(),
                                r.contains("Fire:"),
                            )
                        })
                        .collect();
                    let mut ids = Vec::new();
                    for (rider, burning) in riders {
                        let fire = if burning { "Fire:32000s," } else { "" };
                        let rider_line = format!(
                            "summon {rider} {} {} {} {{{fire}NoAI:1b,Silent:1b,Invulnerable:1b,Rotation:[0f,0f]}}",
                            word(2),
                            word(3),
                            word(4)
                        );
                        let mut events = self.command(&rider_line, player_id, (items, blocks))?;
                        out.append(&mut events);
                        if let Some(&(rider_id, ..)) = self.summoned.last() {
                            ids.push(rider_id);
                        }
                    }
                    if !ids.is_empty() {
                        out.push(PlayEvent::Passengers(entity_cb::SetPassengers {
                            entity_id,
                            passengers: ids,
                        }));
                    }
                }
            }
            // `tp @e[type=minecraft:goat,x=..,distance=..2] x y z yaw pitch`: the oracle turns a mob that
            // ignored the spawn rotation. Ours is already spawned at that yaw, so nothing to do.
            ("tp", target) if target.contains("distance=") => {}
            ("kill", "@p") => self.die(entity_id, &mut out),
            // `tp @e[tag=w,limit=1] x y z`: moves a summoned entity that has its own UUID.
            ("tp", target) if !self.with_uuid.is_empty() && target.starts_with("@e[tag=") => {
                let tag = target["@e[tag=".len()..]
                    .split([',', ']'])
                    .next()
                    .unwrap_or("");
                let number = |i: usize| word(i).parse::<f64>().unwrap_or(0.0);
                let moved = self.summoned.iter().find(|(id, _, _, tags)| {
                    self.with_uuid.contains(id) && tags.iter().any(|t| t == tag)
                });
                if let Some(&(entity_id, ..)) = moved {
                    out.push(PlayEvent::TeleportEntity(entity_cb::TeleportEntity {
                        entity_id,
                        position: [number(2), number(3) + f64::from(Y_SHIFT), number(4)],
                        motion: [0.0; 3],
                        yaw: 0.0,
                        pitch: 0.0,
                        relative: 0,
                        on_ground: false,
                    }));
                }
            }
            // `tp @a x y z yaw pitch`: the server moves the player.
            ("tp", "@a" | "@p") => {
                let number = |i: usize| -> Result<f64> {
                    word(i)
                        .parse()
                        .with_context(|| format!("tp needs a number at {i}"))
                };
                out.push(PlayEvent::Position(play_cb::SyncPosition {
                    teleport_id: TELEPORT_ID + 101,
                    position: [number(2)?, number(3)? + f64::from(Y_SHIFT), number(4)?],
                    motion: [0.0; 3],
                    yaw: word(5).parse().unwrap_or(0.0),
                    pitch: word(6).parse().unwrap_or(0.0),
                    relative: 0,
                }));
            }
            // `tp @e[type=!player] ...` and `kill`: take away what `summon` made.
            ("kill", _) | ("tp", _) => {
                // The dragon's bar goes with the dragon.
                if line.contains("ender_dragon") {
                    out.push(PlayEvent::BossEvent(Box::new(hud_cb::BossEvent {
                        uuid: 0x64_72_61_67_6f_6e,
                        action: hud_cb::BossBarAction::Remove,
                    })));
                }
                self.summoned.clear();
                self.with_uuid.clear();
                if !self.spawned.is_empty() {
                    out.push(PlayEvent::RemoveEntities(entity_cb::RemoveEntities {
                        entity_ids: std::mem::take(&mut self.spawned),
                    }));
                }
            }
            _ => bail!("not supported by the shot harness"),
        }
        Ok(out)
    }

    /// What the real server sends a player who dies: the message for the screen and the chat,
    /// the score and no health. The message is `harness_death.message`, else `/kill`'s.
    fn die(&mut self, entity_id: i32, out: &mut Vec<PlayEvent>) {
        let message = self.death_message.clone().unwrap_or_else(|| {
            let name = Nbt::Compound(vec![("text".into(), Nbt::String(self.player_name.clone()))]);
            Nbt::Compound(vec![
                (
                    "translate".into(),
                    Nbt::String("death.attack.genericKill".into()),
                ),
                ("with".into(), Nbt::List(vec![name])),
            ])
        });
        out.push(PlayEvent::DamageEvent(Box::new(hud_cb::DamageEvent {
            entity_id,
            source_type_id: 0,
            source_cause_id: None,
            source_direct_id: None,
            source_position: None,
        })));
        out.push(PlayEvent::PlayerCombatKill(hud_cb::PlayerCombatKill {
            player_id: entity_id,
            message: message.clone(),
        }));
        out.push(PlayEvent::Chat {
            text: message.plain_text(),
            content: message,
            action_bar: false,
        });
        out.push(PlayEvent::SetEntityData(meta_cb::SetEntityData {
            entity_id,
            entries: vec![EntityDataEntry {
                index: 18,
                value: EntityDataValue::Int(self.death_score),
            }],
        }));
        self.health = 0.0;
        out.push(PlayEvent::Health(play_cb::SetHealth {
            health: 0.0,
            food: self.food,
            saturation: 5.0,
        }));
    }

    /// `server_fake_player`: add, change or remove second players the way the oracle's server does.
    fn fake(&mut self, spec: &str, out: &mut Vec<PlayEvent>) -> Result<()> {
        use base64::Engine as _;
        let json: Value = serde_json::from_str(spec).context("fake player JSON")?;
        let name = json["name"].as_str().unwrap_or("Bot").to_string();
        let flag = |key: &str| json[key].as_bool();
        let list_name = |value: &str| {
            (value != "none")
                .then(|| serde_json::from_str::<Value>(value).map(|v| component(&v)))
                .transpose()
        };
        if flag("all") == Some(true) {
            for fake in &self.fakes {
                out.push(presence_line(&fake.name, false));
            }
            let players: Vec<u128> = self.fakes.iter().map(|f| f.uuid).collect();
            let entities: Vec<i32> = self.fakes.iter().filter_map(|f| f.entity).collect();
            self.fakes.clear();
            out.push(PlayEvent::PlayerInfoRemove(entity_cb::PlayerInfoRemove {
                players,
            }));
            if !entities.is_empty() {
                out.push(PlayEvent::RemoveEntities(entity_cb::RemoveEntities {
                    entity_ids: entities,
                }));
            }
        } else if flag("remove") == Some(true) {
            if let Some(at) = self.fakes.iter().position(|f| f.name == name) {
                let fake = self.fakes.remove(at);
                out.push(presence_line(&fake.name, false));
                out.push(PlayEvent::PlayerInfoRemove(entity_cb::PlayerInfoRemove {
                    players: vec![fake.uuid],
                }));
                if let Some(entity_id) = fake.entity {
                    out.push(PlayEvent::RemoveEntities(entity_cb::RemoveEntities {
                        entity_ids: vec![entity_id],
                    }));
                }
            }
        } else if flag("update") == Some(true) {
            let Some(fake) = self.fakes.iter_mut().find(|f| f.name == name) else {
                bail!("no fake player {name}");
            };
            let mut actions = 0u8;
            let mut entry = entity_cb::PlayerInfoEntry {
                uuid: fake.uuid,
                ..Default::default()
            };
            if let Some(latency) = json["latency"].as_i64() {
                fake.latency = latency as i32;
                actions |= entity_cb::ACTION_UPDATE_LATENCY;
                entry.latency = Some(fake.latency);
            }
            if let Some(listed) = flag("listed") {
                fake.listed = listed;
                actions |= entity_cb::ACTION_UPDATE_LISTED;
                entry.listed = Some(listed);
            }
            if let Some(hat) = flag("hat") {
                fake.hat = hat;
                actions |= entity_cb::ACTION_UPDATE_HAT;
                entry.show_hat = Some(hat);
            }
            if let Some(order) = json["list_order"].as_i64() {
                fake.list_order = order as i32;
                actions |= entity_cb::ACTION_UPDATE_LIST_ORDER;
                entry.list_order = Some(fake.list_order);
            }
            if let Some(value) = json["list_name"].as_str() {
                fake.list_name = list_name(value)?;
                actions |= entity_cb::ACTION_UPDATE_DISPLAY_NAME;
                entry.display_name = Some(fake.list_name.clone());
            }
            if actions != 0 {
                out.push(PlayEvent::PlayerInfoUpdate(entity_cb::PlayerInfoUpdate {
                    actions,
                    entries: vec![entry],
                }));
            }
            if let (Some(sneak), Some(entity_id)) = (flag("sneak"), fake.entity) {
                out.push(PlayEvent::SetEntityData(meta_cb::SetEntityData {
                    entity_id,
                    entries: vec![
                        EntityDataEntry {
                            index: 0,
                            value: EntityDataValue::Byte(if sneak { 0x02 } else { 0 }),
                        },
                        EntityDataEntry {
                            index: 6,
                            value: EntityDataValue::Pose(if sneak { 5 } else { 0 }),
                        },
                    ],
                }));
            }
        } else {
            let names: Vec<String> = match json["count"].as_u64().filter(|c| *c > 0) {
                Some(count) => (1..=count).map(|i| format!("{name}{i:02}")).collect(),
                None => vec![name],
            };
            for name in names {
                let skin = json["skin"].as_str().map(str::to_string);
                let slim = flag("slim") == Some(true);
                let mut fake = Fake {
                    uuid: offline_uuid(&name),
                    name,
                    entity: None,
                    tags: json["tag"]
                        .as_str()
                        .map(str::to_string)
                        .into_iter()
                        .collect(),
                    skin,
                    slim,
                    hat: flag("hat") == Some(true),
                    parts: match json["parts"].as_i64() {
                        Some(bits) => bits as i8,
                        None if flag("hat") == Some(true) => 0x7f,
                        None => 0,
                    },
                    listed: flag("listed") != Some(false),
                    latency: json["latency"].as_i64().unwrap_or(0) as i32,
                    list_order: json["list_order"].as_i64().unwrap_or(0) as i32,
                    list_name: match json["list_name"].as_str() {
                        Some(value) => list_name(value)?,
                        None => None,
                    },
                };
                let properties = fake.skin.iter().map(|hash| {
                    let metadata = if fake.slim {
                        r#","metadata":{"model":"slim"}"#
                    } else {
                        ""
                    };
                    let textures = format!(
                        r#"{{"textures":{{"SKIN":{{"url":"http://textures.minecraft.net/texture/{hash}"{metadata}}}}}}}"#
                    );
                    mako_protocol::v774::login::ProfileProperty {
                        name: "textures".to_string(),
                        value: base64::engine::general_purpose::STANDARD.encode(textures),
                        signature: None,
                    }
                });
                out.push(PlayEvent::PlayerInfoUpdate(entity_cb::PlayerInfoUpdate {
                    actions: entity_cb::ACTION_ADD_PLAYER
                        | entity_cb::ACTION_UPDATE_GAME_MODE
                        | entity_cb::ACTION_UPDATE_LISTED
                        | entity_cb::ACTION_UPDATE_LATENCY
                        | entity_cb::ACTION_UPDATE_DISPLAY_NAME
                        | entity_cb::ACTION_UPDATE_LIST_ORDER
                        | entity_cb::ACTION_UPDATE_HAT,
                    entries: vec![entity_cb::PlayerInfoEntry {
                        uuid: fake.uuid,
                        name: Some(fake.name.clone()),
                        properties: properties.collect(),
                        game_mode: Some(0),
                        listed: Some(fake.listed),
                        latency: Some(fake.latency),
                        display_name: Some(fake.list_name.clone()),
                        list_order: Some(fake.list_order),
                        show_hat: Some(fake.hat),
                        ..Default::default()
                    }],
                }));
                out.push(presence_line(&fake.name, true));
                // The real server adds the player where the world spawns it, facing 0, and a later
                // `tp` turns it: its body then trails the head instead of starting turned.
                if let Some(kind) = self.names.entity_types.get("minecraft:player").copied() {
                    let entity_id = self.next_entity_id;
                    self.next_entity_id += 1;
                    fake.entity = Some(entity_id);
                    out.push(PlayEvent::SpawnEntity(Box::new(entity_cb::SpawnEntity {
                        entity_id,
                        uuid: fake.uuid,
                        kind,
                        // The oracle's server spawns its players at the world origin.
                        position: [0.0, f64::from(Y_SHIFT), 0.0],
                        velocity: mako_protocol::v774::entities::LpVec3([0.0; 3]),
                        pitch: 0,
                        // Facing 1.4 degrees, as the oracle's players spawn.
                        yaw: 1,
                        head_yaw: 1,
                        data: 0,
                    })));
                    if fake.parts != 0 {
                        out.push(PlayEvent::SetEntityData(meta_cb::SetEntityData {
                            entity_id,
                            entries: vec![EntityDataEntry {
                                index: PLAYER_SKIN_PARTS,
                                value: EntityDataValue::Byte(fake.parts),
                            }],
                        }));
                    }
                }
                self.fakes.push(fake);
            }
        }
        Ok(())
    }

    fn bar_events(bar: &BossBar) -> PlayEvent {
        PlayEvent::BossEvent(Box::new(hud_cb::BossEvent {
            uuid: bar.uuid,
            action: hud_cb::BossBarAction::Add {
                title: bar.title.clone(),
                health: (bar.value / bar.max.max(1.0)).clamp(0.0, 1.0),
                color: bar.colour,
                dividers: bar.dividers,
                flags: bar.flags,
            },
        }))
    }

    fn bossbar(&mut self, line: &str, words: &[&str], out: &mut Vec<PlayEvent>) -> Result<()> {
        let word = |i: usize| words.get(i).copied().unwrap_or("");
        let id = word(2).to_string();
        match word(1) {
            "add" => {
                let json: Value = serde_json::from_str(rest(line, 3)).context("bossbar name")?;
                self.bars.insert(
                    id.clone(),
                    BossBar {
                        uuid: bar_uuid(&id),
                        title: component(&json),
                        colour: 6,
                        dividers: 0,
                        value: 0.0,
                        max: 100.0,
                        shown: false,
                        flags: 0,
                    },
                );
            }
            "remove" => {
                if let Some(bar) = self.bars.remove(&id)
                    && bar.shown
                {
                    out.push(PlayEvent::BossEvent(Box::new(hud_cb::BossEvent {
                        uuid: bar.uuid,
                        action: hud_cb::BossBarAction::Remove,
                    })));
                }
            }
            "set" => {
                let bar = self.bars.get_mut(&id).context("no such boss bar")?;
                match word(3) {
                    "color" => bar.colour = bar_colour(word(4)),
                    "style" => bar.dividers = bar_style(word(4)),
                    flag @ ("darken_screen" | "play_boss_music" | "create_world_fog") => {
                        let bit = match flag {
                            "darken_screen" => 1,
                            "play_boss_music" => 2,
                            _ => 4,
                        };
                        if word(4) == "true" {
                            bar.flags |= bit;
                        } else {
                            bar.flags &= !bit;
                        }
                    }
                    "max" => bar.max = word(4).parse()?,
                    "value" => bar.value = word(4).parse()?,
                    "name" => {
                        bar.title = component(&serde_json::from_str(rest(line, 4))?);
                    }
                    "players" => {
                        bar.shown = true;
                        out.push(Self::bar_events(bar));
                        return Ok(());
                    }
                    other => bail!("bossbar set {other} is not supported"),
                }
                if bar.shown {
                    out.push(Self::bar_events(bar));
                }
            }
            other => bail!("bossbar {other} is not supported"),
        }
        Ok(())
    }

    fn scoreboard(
        &mut self,
        line: &str,
        words: &[&str],
        entity_id: i32,
        out: &mut Vec<PlayEvent>,
    ) -> Result<()> {
        let word = |i: usize| words.get(i).copied().unwrap_or("");
        match (word(1), word(2)) {
            ("objectives", "add") => {
                let name = word(3).to_string();
                let display = if words.len() > 5 {
                    component(&serde_json::from_str(rest(line, 5)).context("objective name")?)
                } else {
                    text(&name)
                };
                let render = i32::from(word(4) == "health");
                self.objectives
                    .insert(name.clone(), (word(4).to_string(), render));
                self.objective_look
                    .insert(name.clone(), (display.clone(), None));
                out.push(PlayEvent::Objective(Box::new(hud_cb::SetObjective {
                    name,
                    action: hud_cb::ObjectiveAction::Create {
                        display_name: display,
                        render_type: render,
                        number_format: None,
                    },
                })));
            }
            ("objectives", "modify") => {
                let name = word(3).to_string();
                let entry = self
                    .objectives
                    .get_mut(&name)
                    .context("no such objective")?;
                let look = self
                    .objective_look
                    .entry(name.clone())
                    .or_insert_with(|| (text(&name), None));
                match word(4) {
                    "rendertype" => entry.1 = i32::from(word(5) == "hearts"),
                    "displayname" => {
                        look.0 = component(&serde_json::from_str(rest(line, 5))?);
                    }
                    "numberformat" => {
                        look.1 = if word(5) == "blank" || word(5) == "fixed" || word(5) == "styled"
                        {
                            number_format(word(5), line, 6)?
                        } else {
                            None
                        };
                    }
                    other => bail!("objectives modify {other} is not supported"),
                }
                out.push(PlayEvent::Objective(Box::new(hud_cb::SetObjective {
                    name: name.clone(),
                    action: hud_cb::ObjectiveAction::Update {
                        display_name: look.0.clone(),
                        render_type: entry.1,
                        number_format: look.1.clone(),
                    },
                })));
            }
            ("objectives", "remove") => {
                let name = word(3).to_string();
                self.objectives.remove(&name);
                out.push(PlayEvent::Objective(Box::new(hud_cb::SetObjective {
                    name,
                    action: hud_cb::ObjectiveAction::Remove,
                })));
            }
            ("objectives", "setdisplay") => {
                let slot = match word(3) {
                    "list" => 0,
                    "sidebar" => 1,
                    "below_name" => 2,
                    other => bail!("display slot {other} is not supported"),
                };
                let objective = word(4).to_string();
                out.push(PlayEvent::DisplayObjective(hud_cb::SetDisplayObjective {
                    slot,
                    objective: objective.clone(),
                }));
            }
            ("players", "set") => {
                let owner = if word(3).starts_with('@') {
                    self.player_name.clone()
                } else {
                    word(3).to_string()
                };
                let look = self
                    .scores
                    .entry((owner.clone(), word(4).to_string()))
                    .or_default();
                look.score = word(5).parse().context("score")?;
                out.push(Self::score_event(&owner, word(4), look));
            }
            ("players", "display") => {
                let look = self
                    .scores
                    .entry((word(4).to_string(), word(5).to_string()))
                    .or_default();
                match word(3) {
                    "name" => {
                        look.display = Some(component(&serde_json::from_str(rest(line, 6))?));
                    }
                    "numberformat" => look.format = number_format(word(6), line, 7)?,
                    other => bail!("players display {other} is not supported"),
                }
                out.push(Self::score_event(word(4), word(5), look));
            }
            _ => bail!("scoreboard {} {} is not supported", word(1), word(2)),
        }
        let _ = entity_id;
        Ok(())
    }

    fn score_event(owner: &str, objective: &str, look: &ScoreLook) -> PlayEvent {
        PlayEvent::Score(Box::new(hud_cb::SetScore {
            owner: owner.to_string(),
            objective: objective.to_string(),
            score: look.score,
            display: look.display.clone(),
            number_format: look.format.clone(),
        }))
    }

    fn team(&mut self, line: &str, words: &[&str], out: &mut Vec<PlayEvent>) -> Result<()> {
        let word = |i: usize| words.get(i).copied().unwrap_or("");
        let name = word(2).to_string();
        match word(1) {
            "add" => out.push(PlayEvent::Team(Box::new(hud_cb::SetPlayerTeam {
                name: name.clone(),
                action: hud_cb::TeamAction::Create {
                    parameters: Box::new(self.team_params(&name)),
                    players: Vec::new(),
                },
            }))),
            "modify" => {
                let mut params = self.team_params(&name);
                match word(3) {
                    "color" => {
                        let colour = colour_id(word(4));
                        self.team_colour.insert(name.clone(), colour);
                        params.color = colour;
                    }
                    "prefix" => {
                        params.prefix = component(&serde_json::from_str(rest(line, 4))?);
                        self.team_text
                            .entry(name.clone())
                            .or_insert_with(|| (text(""), text("")))
                            .0 = params.prefix.clone();
                    }
                    "suffix" => {
                        params.suffix = component(&serde_json::from_str(rest(line, 4))?);
                        self.team_text
                            .entry(name.clone())
                            .or_insert_with(|| (text(""), text("")))
                            .1 = params.suffix.clone();
                    }
                    "nametagVisibility" => {
                        let rule = match word(4) {
                            "never" => 1,
                            "hideForOtherTeams" => 2,
                            "hideForOwnTeam" => 3,
                            _ => 0,
                        };
                        self.team_visibility.insert(name.clone(), rule);
                        params.name_tag_visibility = rule;
                    }
                    other => bail!("team modify {other} is not supported"),
                }
                out.push(PlayEvent::Team(Box::new(hud_cb::SetPlayerTeam {
                    name,
                    action: hud_cb::TeamAction::Update(Box::new(params)),
                })));
            }
            "join" => {
                let members = if word(3).starts_with("@e[") {
                    let filter = word(3).trim_start_matches("@e[").trim_end_matches(']');
                    self.summoned
                        .iter()
                        .filter(|(_, _, kind, tags)| {
                            filter.split(',').all(|part| match part.split_once('=') {
                                Some(("tag", tag)) => tags.iter().any(|t| t == tag),
                                Some(("type", wanted)) => kind == wanted,
                                _ => false,
                            })
                        })
                        .map(|(_, uuid, _, _)| uuid_string(*uuid))
                        .collect()
                } else if word(3).starts_with("@a[") {
                    // The fake players that carry the tag, by name (a player's team member is its name).
                    let tag = word(3)
                        .trim_start_matches("@a[tag=")
                        .trim_end_matches(']')
                        .to_string();
                    self.fakes
                        .iter()
                        .filter(|fake| fake.tags.contains(&tag))
                        .map(|fake| fake.name.clone())
                        .collect()
                } else if word(3).is_empty() || word(3) == "@p" {
                    vec![self.player_name.clone()]
                } else {
                    words[3..].iter().map(|w| (*w).to_string()).collect()
                };
                for member in &members {
                    self.team_of.insert(member.clone(), name.clone());
                }
                out.push(PlayEvent::Team(Box::new(hud_cb::SetPlayerTeam {
                    name,
                    action: hud_cb::TeamAction::AddPlayers(members),
                })));
            }
            // `team leave <member>`: one Remove Players packet for the team the member is in.
            "leave" => {
                let members: Vec<String> = if word(2).is_empty() || word(2) == "@p" {
                    vec![self.player_name.clone()]
                } else {
                    words[2..].iter().map(|w| (*w).to_string()).collect()
                };
                for member in members {
                    if let Some(team) = self.team_of.remove(&member) {
                        out.push(PlayEvent::Team(Box::new(hud_cb::SetPlayerTeam {
                            name: team,
                            action: hud_cb::TeamAction::RemovePlayers(vec![member]),
                        })));
                    }
                }
            }
            "remove" => out.push(PlayEvent::Team(Box::new(hud_cb::SetPlayerTeam {
                name,
                action: hud_cb::TeamAction::Remove,
            }))),
            other => bail!("team {other} is not supported"),
        }
        Ok(())
    }
}

/// A biome section as the Chunk Biomes packet carries it: 8 bits per cell, no palette.
fn biome_container(
    ids: &[i32; BIOME_CELLS],
) -> Result<mako_protocol::v774::chunk::PalettedContainer> {
    let mut bytes = vec![8u8];
    for long in ids.chunks(8) {
        let mut value = 0u64;
        for (i, id) in long.iter().enumerate() {
            value |= (*id as u64 & 0xFF) << (i * 8);
        }
        bytes.extend_from_slice(&value.to_be_bytes());
    }
    mako_protocol::v774::chunk::PalettedContainer::read(&mut bytes.as_slice(), BIOME_CELLS, 4)
        .map_err(|error| anyhow::anyhow!("biome container: {error}"))
}

impl Shots {
    /// `fillbiome x1 y1 z1 x2 y2 z2 <biome>`: the cells from the corner's cell to the other
    /// corner's cell get the biome, and the changed chunks go out as a Chunk Biomes packet, as a
    /// vanilla server does.
    fn fill_biome(&mut self, words: &[&str]) -> Result<Option<PlayEvent>> {
        let number = |i: usize| -> Result<i32> {
            words
                .get(i)
                .and_then(|w| w.parse().ok())
                .with_context(|| format!("fillbiome coordinate {i}"))
        };
        let name = words.get(7).context("fillbiome needs a biome")?;
        let id = mako_integrated_server::v774::BIOME_NAMES
            .iter()
            .position(|known| known == name)
            .with_context(|| format!("unknown biome {name}"))? as i32;
        let (x1, x2) = (number(1)?.min(number(4)?), number(1)?.max(number(4)?));
        let (y1, y2) = (number(2)? + Y_SHIFT, number(5)? + Y_SHIFT);
        let (y1, y2) = (y1.min(y2), y1.max(y2));
        let (z1, z2) = (number(3)?.min(number(6)?), number(3)?.max(number(6)?));
        let mut touched = Vec::new();
        for qx in (x1 >> 2)..=(x2 >> 2) {
            for qz in (z1 >> 2)..=(z2 >> 2) {
                let chunk = (qx >> 2, qz >> 2);
                let sections = self
                    .biome_cells
                    .entry(chunk)
                    .or_insert_with(|| vec![[0; BIOME_CELLS]; SECTIONS]);
                for qy in ((y1 - MIN_Y) >> 2)..=((y2 - MIN_Y) >> 2) {
                    let Some(section) = usize::try_from(qy >> 2)
                        .ok()
                        .and_then(|index| sections.get_mut(index))
                    else {
                        continue;
                    };
                    let index = (((qy & 3) << 4) | ((qz & 3) << 2) | (qx & 3)) as usize;
                    section[index] = id;
                }
                if !touched.contains(&chunk) {
                    touched.push(chunk);
                }
            }
        }
        let mut chunks = Vec::new();
        for (x, z) in touched {
            let biomes = self.biome_cells[&(x, z)]
                .iter()
                .map(biome_container)
                .collect::<Result<Vec<_>>>()?;
            chunks.push(mako_protocol::v774::chunk::ChunkBiomeData { x, z, biomes });
        }
        Ok(Some(PlayEvent::ChunkBiomes(Box::new(
            mako_protocol::v774::chunk::ChunkBiomes { chunks },
        ))))
    }

    /// The block state of a summon command's NBT, whose name follows `key`, with its
    /// `Properties:{facing:"east",half:"top"}`.
    fn state_in(blocks: &BlockRegistry, line: &str, key: &str) -> Option<u32> {
        let at = line.find(key)? + key.len();
        let mut name = line[at..].split('"').next().unwrap_or("").to_string();
        if let Some(at) = line.find("Properties:{") {
            let list = line[at + 12..].split('}').next().unwrap_or("");
            let list: String = list
                .chars()
                .filter(|&c| c != '"')
                .map(|c| if c == ':' { '=' } else { c })
                .collect();
            name = format!("{name}[{list}]");
        }
        Self::state_id(blocks, &name)
    }

    /// The id of a state written like the scenarios do, `minecraft:oak_sign[rotation=8]`: the
    /// properties may come in any order and the ones left out keep the block's defaults.
    fn state_id(blocks: &BlockRegistry, state: &str) -> Option<u32> {
        let name = state.split('[').next().unwrap_or(state);
        let default = blocks.default_state(name)?;
        let Some((_, rest)) = state.split_once('[') else {
            return Some(default);
        };
        let given: Vec<(&str, &str)> = rest
            .trim_end_matches(']')
            .split(',')
            .filter_map(|p| p.split_once('='))
            .collect();
        let info = blocks.state(default)?;
        let key: Vec<String> = info
            .properties
            .iter()
            .map(|(k, v)| {
                let value = given
                    .iter()
                    .find(|(gk, _)| *gk == k.as_ref())
                    .map_or(v.as_ref(), |(_, gv)| *gv);
                format!("{k}={value}")
            })
            .collect();
        let full = format!("{}[{}]", blocks.block_name(default)?, key.join(","));
        Some(blocks.state_by_name(&full).unwrap_or(default))
    }

    /// A Block Event packet for `block` at `at` (shifted like the blocks are).
    fn block_action(
        blocks: &BlockRegistry,
        at: [i32; 3],
        block: &str,
        kind: u8,
        param: u8,
    ) -> Option<PlayEvent> {
        let state = blocks.default_state(block)?;
        Some(PlayEvent::BlockEvent(hud_cb::BlockEvent {
            location: BlockPos {
                x: at[0],
                y: at[1] + Y_SHIFT,
                z: at[2],
            },
            b0: kind,
            b1: param,
            block_id: blocks.block_protocol_id(state)?,
        }))
    }

    fn block_event(blocks: &BlockRegistry, at: [i32; 3], state: &str) -> Option<PlayEvent> {
        let id = Self::state_id(blocks, state)?;
        Some(PlayEvent::BlockUpdate(play_cb::BlockUpdate {
            location: BlockPos {
                x: at[0],
                y: at[1] + Y_SHIFT,
                z: at[2],
            },
            block_state: id as i32,
        }))
    }

    /// The oracle's stone platform, noon, and the player put where the scenario starts. Our hosted
    /// world is empty air in this mode, like the oracle's void world.
    /// The real client's sky and block light of the scene (`<scenario>.light.json` next to the
    /// oracle's frames: hex digits for the oracle's y 0 to 31 of every chunk column, index
    /// `(y * 16 + z) * 16 + x`) as the light updates a vanilla server sends. Our integrated
    /// server only lights straight down and has no block light, so without this the frames would
    /// compare the light engines, not the drawing. The oracle's y 0 is our section -4.
    fn light_events(&self) -> Vec<PlayEvent> {
        use mako_protocol::v774::chunk::LightData;
        let Some(dir) = &self.state_dir else {
            return Vec::new();
        };
        let path = dir.join(format!("{}.light.json", self.scenario));
        let Some(json) = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        else {
            return Vec::new();
        };
        let nibbles = |text: &str| -> Vec<Vec<u8>> {
            let digits: Vec<u8> = text
                .bytes()
                .map(|b| (b as char).to_digit(16).unwrap_or(0) as u8)
                .collect();
            let (sections, _) = digits.as_chunks::<4096>();
            sections
                .iter()
                .map(|section| {
                    let (pairs, _) = section.as_chunks::<2>();
                    pairs.iter().map(|pair| pair[0] | pair[1] << 4).collect()
                })
                .collect()
        };
        let mut out = Vec::new();
        for chunk in json["chunks"].as_array().into_iter().flatten() {
            let (Some(x), Some(z)) = (chunk["x"].as_i64(), chunk["z"].as_i64()) else {
                continue;
            };
            let sky = nibbles(chunk["sky"].as_str().unwrap_or(""));
            let block = nibbles(chunk["block"].as_str().unwrap_or(""));
            if sky.len() != 2 || block.len() != 2 {
                continue;
            }
            // Light section bit 0 is section -5, so sections -4 and -3 are bits 1 and 2.
            out.push(PlayEvent::LightUpdate(Box::new(play_cb::UpdateLight {
                chunk_x: x as i32,
                chunk_z: z as i32,
                light: LightData {
                    sky_mask: vec![0b110],
                    block_mask: vec![0b110],
                    empty_sky_mask: vec![0],
                    empty_block_mask: vec![0],
                    sky,
                    block,
                },
            })));
        }
        out
    }

    fn generated_chunks(&self, ctx: &FrameContext, out: &mut Vec<PlayEvent>) {
        use mako_integrated_server::v774::{TerrainWorld, light_opacity};
        let Some((seed, radius)) = self.generated else {
            return;
        };
        let mut world = TerrainWorld::current(Dimension::OVERWORLD, ctx.blocks, seed);
        world.set_light_opacity(light_opacity(ctx.blocks));
        let centre = [0, 2].map(|axis| (self.start.position[axis].floor() as i32) >> 4);
        out.push(PlayEvent::ChunkCenter {
            x: centre[0],
            z: centre[1],
        });
        for x in centre[0] - radius..=centre[0] + radius {
            for z in centre[1] - radius..=centre[1] + radius {
                out.push(PlayEvent::Chunk(Box::new(world.chunk_packet(x, z))));
            }
        }
    }

    /// Whether the columns under the start and the scene's blocks are there.
    fn scene_loaded(&self, world: &World) -> bool {
        let [x, _, z] = self.start.position.map(|v| v.floor() as i32);
        let start = ([x, 0, z], [x, 0, z]);
        self.boxes
            .iter()
            .map(|(from, to, _)| (*from, *to))
            .chain([start])
            .all(|(from, to)| {
                let columns =
                    |axis: usize| from[axis].min(to[axis]) >> 4..=from[axis].max(to[axis]) >> 4;
                columns(0).all(|x| columns(2).all(|z| world.column(x, z).is_some()))
            })
    }

    fn start_position(&self) -> PlayEvent {
        let [x, y, z] = self.start.position;
        PlayEvent::Position(play_cb::SyncPosition {
            teleport_id: TELEPORT_ID,
            position: [x, y + f64::from(Y_SHIFT), z],
            motion: [0.0; 3],
            yaw: self.start.yaw,
            pitch: self.start.pitch,
            relative: 0,
        })
    }

    fn place_world(&self, ctx: &FrameContext, out: &mut Vec<PlayEvent>) {
        self.generated_chunks(ctx, out);
        out.extend(self.view_distance.map(PlayEvent::ViewDistance));
        for (from, to, state) in &self.boxes {
            for x in from[0].min(to[0])..=from[0].max(to[0]) {
                for y in from[1].min(to[1])..=from[1].max(to[1]) {
                    for z in from[2].min(to[2])..=from[2].max(to[2]) {
                        out.extend(Self::block_event(ctx.blocks, [x, y, z], state));
                    }
                }
            }
        }
        out.extend(self.light_events());
        // A vanilla server lists the joining player with game mode, ping and the listed flag; our
        // integrated server does not, and the tab list is empty without it.
        out.push(PlayEvent::PlayerInfoUpdate(entity_cb::PlayerInfoUpdate {
            actions: entity_cb::ACTION_ADD_PLAYER
                | entity_cb::ACTION_UPDATE_GAME_MODE
                | entity_cb::ACTION_UPDATE_LISTED
                | entity_cb::ACTION_UPDATE_LATENCY,
            entries: vec![entity_cb::PlayerInfoEntry {
                // The oracle's player is an offline one: its id, and so its default skin, come from the name.
                uuid: ORACLE_OWN_UUID,
                name: Some(self.player_name.clone()),
                game_mode: Some(0),
                listed: Some(true),
                latency: Some(0),
                ..Default::default()
            }],
        }));
        out.push(PlayEvent::Time(play_cb::UpdateTime {
            world_age: 0,
            time_of_day: NOON,
            tick_day_time: false,
        }));
        out.push(self.start_position());
    }
}

/// The integer after `key` in a summon line (`Variant:257`, `PuffState:2b`), if there is one.
fn nbt_number(line: &str, key: &str) -> Option<i32> {
    let at = line.find(key)? + key.len();
    let digits: String = line[at..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    digits.parse().ok()
}

/// The text between the quotes after `key` (`Type:"snow"`, `variant:"minecraft:cold"`), if any.
fn nbt_text<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let at = line.find(key)? + key.len();
    let rest = line[at..].strip_prefix('"')?;
    let name = rest.split('"').next()?;
    Some(name.strip_prefix("minecraft:").unwrap_or(name))
}

/// The id of `name` in a variant registry the harness names in alphabetical order (the real
/// server's order, measured with the oracle's entity data).
fn variant_id(names: &[&str], name: &str) -> Option<i32> {
    names.iter().position(|n| *n == name).map(|i| i as i32)
}

pub const CAT_VARIANTS: [&str; 11] = [
    "all_black",
    "black",
    "british_shorthair",
    "calico",
    "jellie",
    "persian",
    "ragdoll",
    "red",
    "siamese",
    "tabby",
    "white",
];
pub const WOLF_VARIANTS: [&str; 9] = [
    "ashen", "black", "chestnut", "pale", "rusty", "snowy", "spotted", "striped", "woods",
];
pub const FROG_VARIANTS: [&str; 3] = ["cold", "temperate", "warm"];

/// The entity data the real server sends for the variant, state and colour NBT of the passive
/// mobs (indices of the 1.21.11 entity data, read from the real client's synced data).
/// The synched data a summoned display entity carries (`text:'{...}'`, `billboard:"center"`,
/// `transformation:{translation:[..],scale:[..],left_rotation:[..],right_rotation:[..]}`,
/// `background`, `alignment`, `line_width`, `text_opacity`, `shadow:1b`, `see_through:1b`,
/// `default_background:1b`, `brightness:{block:..,sky:..}`, `view_range`), by the wiki's indices.
fn display_meta(raw_type: &str, line: &str) -> Vec<EntityDataEntry> {
    use mako_world_v774::display as d;
    let Some(kind) = d::kind_of(raw_type) else {
        return Vec::new();
    };
    let entry = |index: u8, value: EntityDataValue| EntityDataEntry { index, value };
    let list = |key: &str| -> Option<Vec<f32>> {
        let at = line.find(key)? + key.len();
        let inner = line[at..].strip_prefix('[')?.split(']').next()?;
        inner
            .split(',')
            .map(|v| v.trim().trim_end_matches(['f', 'd']).parse().ok())
            .collect()
    };
    let mut out = Vec::new();
    // text:"plain" or text:{text:"plain",color:"red"} (SNBT, as 1.21.11 commands take it).
    if kind == d::Kind::Text
        && let Some(at) = line.find("text:")
    {
        let rest = &line[at + 5..];
        let quoted = |s: &str| -> Option<String> {
            let inner = s.strip_prefix('"')?;
            let end = inner.find('"')?;
            Some(inner[..end].replace("\\n", "\n"))
        };
        let value = if let Some(body) = rest.strip_prefix('{') {
            let plain = body.strip_prefix("text:").and_then(quoted);
            let color = body.find("color:").and_then(|c| quoted(&body[c + 6..]));
            plain.map(|plain| {
                let mut parts = vec![("text".to_string(), Nbt::String(plain))];
                if let Some(color) = color {
                    parts.push(("color".to_string(), Nbt::String(color)));
                }
                Nbt::Compound(parts)
            })
        } else {
            quoted(rest).map(Nbt::String)
        };
        if let Some(value) = value {
            out.push(entry(
                d::META_TEXT,
                EntityDataValue::Component(Box::new(value)),
            ));
        }
    }
    if let Some(v) = list("translation:")
        && v.len() == 3
    {
        out.push(entry(
            d::META_TRANSLATION,
            EntityDataValue::Vector3([v[0], v[1], v[2]]),
        ));
    }
    if let Some(v) = list("scale:")
        && v.len() == 3
    {
        out.push(entry(
            d::META_SCALE,
            EntityDataValue::Vector3([v[0], v[1], v[2]]),
        ));
    }
    for (key, index) in [
        ("left_rotation:", d::META_LEFT_ROTATION),
        ("right_rotation:", d::META_RIGHT_ROTATION),
    ] {
        if let Some(v) = list(key)
            && v.len() == 4
        {
            out.push(entry(
                index,
                EntityDataValue::Quaternion([v[0], v[1], v[2], v[3]]),
            ));
        }
    }
    let billboard = match nbt_text(line, "billboard:") {
        Some("vertical") => 1,
        Some("horizontal") => 2,
        Some("center") => 3,
        _ => 0,
    };
    if billboard != 0 {
        out.push(entry(d::META_BILLBOARD, EntityDataValue::Byte(billboard)));
    }
    if let (Some(block), Some(sky)) = (nbt_number(line, "block:"), nbt_number(line, "sky:")) {
        out.push(entry(
            d::META_BRIGHTNESS,
            EntityDataValue::Int(block << 4 | sky << 20),
        ));
    }
    for (key, index) in [
        ("shadow_radius:", d::META_SHADOW_RADIUS),
        ("shadow_strength:", d::META_SHADOW_STRENGTH),
        ("width:", d::META_WIDTH),
        ("height:", d::META_HEIGHT),
    ] {
        // "line_width:" ends in "width:".
        let value = line
            .match_indices(key)
            .find(|(at, _)| line[..*at].ends_with([',', '{']))
            .and_then(|(at, _)| {
                line[at + key.len()..]
                    .split(['f', 'd', ',', '}'])
                    .next()?
                    .parse()
                    .ok()
            });
        if let Some(value) = value {
            out.push(entry(index, EntityDataValue::Float(value)));
        }
    }
    if let Some(ticks) = nbt_number(line, "teleport_duration:") {
        out.push(entry(
            d::META_POSITION_DURATION,
            EntityDataValue::Int(ticks),
        ));
    }
    if kind != d::Kind::Text {
        return out;
    }
    if let Some(v) = nbt_number(line, "line_width:") {
        out.push(entry(d::META_LINE_WIDTH, EntityDataValue::Int(v)));
    }
    // "default_background:1b" ends in the same key.
    if let Some(v) = nbt_number(line, ",background:").or_else(|| nbt_number(line, "{background:")) {
        out.push(entry(d::META_BACKGROUND, EntityDataValue::Int(v)));
    }
    if let Some(v) = nbt_number(line, "text_opacity:") {
        out.push(entry(d::META_TEXT_OPACITY, EntityDataValue::Byte(v as i8)));
    }
    let mut flags = 0i8;
    if line.contains("shadow:1b") {
        flags |= d::TEXT_SHADOW;
    }
    if line.contains("see_through:1b") {
        flags |= d::TEXT_SEE_THROUGH;
    }
    if line.contains("default_background:1b") {
        flags |= d::TEXT_DEFAULT_BACKGROUND;
    }
    match nbt_text(line, "alignment:") {
        Some("left") => flags |= d::TEXT_ALIGN_LEFT,
        Some("right") => flags |= d::TEXT_ALIGN_RIGHT,
        _ => {}
    }
    if flags != 0 {
        out.push(entry(d::META_TEXT_FLAGS, EntityDataValue::Byte(flags)));
    }
    out
}

fn passive_meta(raw_type: &str, line: &str) -> Vec<EntityDataEntry> {
    let entry = |index: u8, value: EntityDataValue| EntityDataEntry { index, value };
    let mut out = Vec::new();
    let tamed = line.contains("Owner:");
    let mut tame_flags = 0i8;
    if tamed {
        tame_flags |= 0x04;
    }
    if line.contains("Sitting:1b") {
        tame_flags |= 0x01;
    }
    let collar = nbt_number(line, "CollarColor:");
    match raw_type {
        "minecraft:horse" => {
            if let Some(v) = nbt_number(line, "Variant:") {
                out.push(entry(18, EntityDataValue::Int(v)));
            }
        }
        "minecraft:llama" | "minecraft:trader_llama" => {
            if let Some(v) = nbt_number(line, "Variant:") {
                out.push(entry(20, EntityDataValue::Int(v)));
            }
        }
        "minecraft:cat" => {
            if let Some(id) = nbt_text(line, "variant:").and_then(|n| variant_id(&CAT_VARIANTS, n))
            {
                out.push(entry(19, EntityDataValue::CatVariant(id)));
            }
            if tame_flags != 0 {
                out.push(entry(17, EntityDataValue::Byte(tame_flags)));
                out.push(entry(22, EntityDataValue::Int(collar.unwrap_or(14))));
            }
            if line.contains("Lying:1b") {
                out.push(entry(20, EntityDataValue::Boolean(true)));
            }
        }
        "minecraft:wolf" => {
            if let Some(id) = nbt_text(line, "variant:").and_then(|n| variant_id(&WOLF_VARIANTS, n))
            {
                out.push(entry(22, EntityDataValue::WolfVariant(id)));
            }
            if tame_flags != 0 {
                out.push(entry(17, EntityDataValue::Byte(tame_flags)));
                out.push(entry(20, EntityDataValue::Int(collar.unwrap_or(14))));
            }
            if line.contains("AngerTime:") {
                out.push(entry(21, EntityDataValue::Long(600)));
            }
        }
        "minecraft:fox" => {
            let snow = nbt_text(line, "Type:") == Some("snow");
            out.push(entry(17, EntityDataValue::Int(i32::from(snow))));
            if line.contains("Sleeping:1b") {
                out.push(entry(18, EntityDataValue::Byte(0x20)));
            } else if line.contains("Sitting:1b") {
                out.push(entry(18, EntityDataValue::Byte(0x01)));
            }
        }
        "minecraft:rabbit" => {
            if let Some(v) = nbt_number(line, "RabbitType:") {
                out.push(entry(17, EntityDataValue::Int(v)));
            }
        }
        "minecraft:parrot" => {
            if let Some(v) = nbt_number(line, "Variant:") {
                out.push(entry(19, EntityDataValue::Int(v)));
            }
            if line.contains("Sitting:1b") {
                out.push(entry(17, EntityDataValue::Byte(1)));
            }
        }
        "minecraft:bee" => {
            let mut flags = 0i8;
            if line.contains("HasNectar:1b") {
                flags |= 0x08;
            }
            if line.contains("AngerTime:") {
                flags |= 0x02;
            }
            if flags != 0 {
                out.push(entry(17, EntityDataValue::Byte(flags)));
            }
        }
        "minecraft:frog" => {
            if let Some(id) = nbt_text(line, "variant:").and_then(|n| variant_id(&FROG_VARIANTS, n))
            {
                out.push(entry(17, EntityDataValue::FrogVariant(id)));
            }
        }
        "minecraft:axolotl" | "minecraft:tropical_fish" => {
            if let Some(v) = nbt_number(line, "Variant:") {
                out.push(entry(17, EntityDataValue::Int(v)));
            }
        }
        "minecraft:pufferfish" => {
            if let Some(v) = nbt_number(line, "PuffState:") {
                out.push(entry(17, EntityDataValue::Int(v)));
            }
        }
        "minecraft:panda" => {
            const GENES: [&str; 7] = [
                "normal",
                "lazy",
                "worried",
                "playful",
                "brown",
                "weak",
                "aggressive",
            ];
            let gene = |key: &str| {
                nbt_text(line, key)
                    .and_then(|n| GENES.iter().position(|g| *g == n))
                    .unwrap_or(0) as i8
            };
            out.push(entry(20, EntityDataValue::Byte(gene("MainGene:"))));
            out.push(entry(21, EntityDataValue::Byte(gene("HiddenGene:"))));
        }
        "minecraft:mooshroom" => {
            let brown = nbt_text(line, "Type:") == Some("brown");
            out.push(entry(17, EntityDataValue::Int(i32::from(brown))));
        }
        "minecraft:donkey" | "minecraft:mule" => {
            if line.contains("ChestedHorse:1b") {
                out.push(entry(18, EntityDataValue::Boolean(true)));
            }
        }
        "minecraft:camel" | "minecraft:camel_husk" => {
            if let Some(v) = nbt_number(line, "LastPoseTick:") {
                out.push(entry(19, EntityDataValue::Long(i64::from(v))));
            }
        }
        "minecraft:snow_golem" => {
            if line.contains("Pumpkin:0b") {
                out.push(entry(16, EntityDataValue::Byte(0)));
            }
        }
        "minecraft:copper_golem" => {
            let state = match nbt_text(line, "weather_state:") {
                Some("exposed") => 1,
                Some("weathered") => 2,
                Some("oxidized") => 3,
                _ => 0,
            };
            if state != 0 {
                out.push(entry(
                    16,
                    EntityDataValue::WeatheringCopperGolemState(state),
                ));
            }
        }
        "minecraft:goat" if line.contains("IsScreamingGoat:1b") => {
            out.push(entry(17, EntityDataValue::Boolean(true)));
        }
        "minecraft:goat" if line.contains("HasLeftHorn:0b") || line.contains("HasRightHorn:0b") => {
            out.push(entry(
                18,
                EntityDataValue::Boolean(!line.contains("HasLeftHorn:0b")),
            ));
            out.push(entry(
                19,
                EntityDataValue::Boolean(!line.contains("HasRightHorn:0b")),
            ));
        }
        "minecraft:armadillo" if line.contains("state:") => {
            let state = match nbt_text(line, "state:") {
                Some("rolling") => 1,
                Some("scared") => 2,
                Some("unrolling") => 3,
                _ => 0,
            };
            out.push(entry(17, EntityDataValue::ArmadilloState(state)));
        }
        "minecraft:turtle" if line.contains("HasEgg:1b") => {
            out.push(entry(17, EntityDataValue::Boolean(true)));
        }
        "minecraft:bat" if line.contains("BatFlags:1b") => {
            out.push(entry(16, EntityDataValue::Byte(1)));
        }
        _ => {}
    }
    out
}

/// The packet entries of a `harness_statistics` object, named through the registries report.
fn harness_statistic_entries(
    spec: &Value,
) -> Vec<mako_protocol::v774::hud::clientbound::StatisticEntry> {
    const REGISTRIES: [&str; 4] = [
        "minecraft:stat_type",
        "minecraft:block",
        "minecraft:item",
        "minecraft:entity_type",
    ];
    let Some(path) = mako_assets::MinecraftDir::locate()
        .ok()
        .and_then(|dir| dir.registries_report_path(crate::v774_game::VERSION_ID))
    else {
        return Vec::new();
    };
    let Ok(names) = mako_world_v774::ReportNames::from_file(&path, &REGISTRIES) else {
        return Vec::new();
    };
    let [types, blocks, items, entities] = names.as_slice() else {
        return Vec::new();
    };
    let find = |table: &mako_world_v774::ReportNames, wanted: &str| {
        (0..4096).find(|id| table.name(*id) == Some(wanted))
    };
    let mut out = Vec::new();
    for triple in spec.as_array().into_iter().flatten() {
        let (Some(kind), Some(name), Some(value)) =
            (triple[0].as_str(), triple[1].as_str(), triple[2].as_i64())
        else {
            continue;
        };
        let Some(category_id) = find(types, &format!("minecraft:{kind}")) else {
            continue;
        };
        let table = match kind {
            "mined" => blocks,
            "killed" | "killed_by" => entities,
            _ => items,
        };
        if let Some(statistic_id) = find(table, name) {
            out.push(mako_protocol::v774::hud::clientbound::StatisticEntry {
                category_id,
                statistic_id,
                value: value as i32,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_entities_become_summons_and_levels_have_their_points() {
        let json = serde_json::json!({"entities": [
            {"type": "mob", "name": "minecraft:cow", "x": 0.5, "y": 4, "z": -2.0},
            {"type": "player", "x": 0.0, "y": 4.0, "z": 0.0}
        ]});
        assert_eq!(
            listed_entities(&json),
            ["summon minecraft:cow 0.5 4.0 -2.0 {NoAI:1b}"]
        );
        let crystal = serde_json::json!({"entities": [
            {"type": "object", "name": "minecraft:end_crystal", "x": 0.5, "y": 4.0, "z": 3.5,
             "beam_target": [-4, 8, 9]}
        ]});
        let line = &listed_entities(&crystal)[0];
        assert_eq!(
            line,
            "summon minecraft:end_crystal 0.5 4.0 3.5 {NoAI:1b,ShowBottom:0b,beam_target:[-4,8,9]}"
        );
        let data = crystal_data(line);
        assert_eq!(data[0].value, EntityDataValue::Boolean(false));
        assert_eq!(
            data[1].value,
            EntityDataValue::OptionalBlockPos(Some(BlockPos {
                x: -4,
                y: 8 + Y_SHIFT,
                z: 9
            }))
        );
        assert_eq!([0, 16, 30, 31].map(points_for_level), [7, 42, 112, 121]);
    }
}
