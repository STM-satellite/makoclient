use rustc_hash::FxHashMap;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use glam::{DVec3, IVec3, Mat4, Vec3};
use mako_assets::{BlockAtlas, Image, MinecraftDir, ResourcePack, VersionJar};
use mako_audio::{MusicContext, Volumes};
use mako_integrated_server::{
    ChunkStore, GameMode, GameRules, PlayerData, SavedTiles, Saves, Terrain, now_ms, random_seed,
    read_player, read_tiles,
};
use mako_inventory::{Key, creative::KeyPress, items::armor_points};
use mako_physics::{
    Aabb, ClickAction, ClickEnv, ClickInput, Clicker, Pick, adventure_outline, eye_medium,
    outline_box, pick, trace_any_block_point,
};
use mako_protocol::client::ClientSettingsConfig;
use mako_protocol::codec::Position;
use mako_protocol::play::{
    ClientPacket, clientbound::ResourcePackSend, serverbound::ResourcePackResult,
};
use mako_render::crack::Crack;
use mako_render::first_person::{Bobbing, HandUse, camera_bob, nausea_warp, view_roll};
use mako_render::mob_model::{holds_items, wears_head_items};
use mako_render::objects::{arrow_direction, tnt_flash, tnt_swell, wobble_degrees};
use mako_render::player_model::display_matrix;
use mako_render::screen_overlay::{
    FIRE_ALPHA, FireView, OverlayView, PortalView, portal_alpha, sleep_alpha,
};
use mako_render::shadows::{
    SHADOW_RADIUS, XP_ORB_SHADOW, distance_strength, mob_radius, object_shadow,
};
use mako_render::{
    ARMOUR_SLOTS, Boxes, CAPE_SEGMENTS, Camera, Cape, CapeSwing, CartTilt, CloudSettings, DayClock,
    Dimension, EarlyGpu, EntityMesh, FrameContent, HandArm, HeadItem, INVENTORY_MODEL_SCALE,
    LabelStyle, Lighting, MapCard, MapCardIcon, MeshQueue, MobBeam, MobCrowd, MobDraw, MobInstance,
    MobKind, MobLook, OriginFrustum, PlayerInstance, PlayerPose, Renderer, Shadows, SkyState,
    StandInstance, TerrainSettings, WeatherState, checker_atlas, name_tag_anchor, rgb, rgba,
};
use mako_world::blocks::{RenderKind, block_def};
use mako_world::entities::META_ALWAYS_NAME;
use mako_world::inventory::{ARMOR_SLOTS, ARMOR_START};
use mako_world::tiles::STANDING_SIGN;
use mako_world::{
    BlockState, ColumnPos, EQUIPMENT_SLOTS, Entity, EntityKind, MOB_ENDER_DRAGON, Medium,
    OBJECT_ARMOR_STAND, OBJECT_ITEM, OBJECT_ITEM_FRAME, PlayerInfo, PlayerListUpdate,
    SECTIONS_PER_COLUMN, SKIN_PART_CAPE, SLOT_HELD, SectionPos, TileData, TileKind, World, Worn,
    item_data::{ITEM_BOW, is_sword},
    mob_size, object_size,
};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{
    DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

use crate::ambient::{Ambient, AmbientSound};
use crate::animation::{Animator, Sample};
use crate::block_ticks::{self, BlockTicks};
use crate::book::{Book, BookAction};
use crate::border_view;
use crate::chat::{self, Click, Translations};
use crate::chat_badge;
use crate::chat_history::ChatHistory;
use crate::chat_view::ChatSettings;
use crate::commands::{self, Change};
pub(crate) use crate::connect_error::{friendly_connect_error, vanilla_disconnect_text};
use crate::containers::{ContainerUi, PlayerPreview};
use crate::debug_screen::{self, DebugInfo, DebugSample};
use crate::demo::{SPAWN, demo_world, section_positions};
use crate::font::BitmapFont;
use crate::fov::{self, FovEase};
use crate::framestats::{MOUSE_COUNTS_PER_EVENT, Scene, spawn_heavy, tick_heavy};
use crate::game_options::{Clouds, FullscreenMode, GameOptions};
use crate::gear;
use crate::hand::{self, Carried, HandState};
use crate::heads;
use crate::health_tag;
use crate::hud::{Hud, HudInfo, MenuAction, Screen, scale_for};
use crate::hud_mods::{self, DollSpot, HudFrame, SprintState};
use crate::importer::Importer;
use crate::input::Input;
use crate::items::ItemIcons;
use crate::keybinds::{Action, Bind};
use crate::limiter::{FrameLimiter, Pacing, WindowActivity, effective_limit, next_wake, pacing};
use crate::links;
use crate::local_windows::LocalWindows;
use crate::lod_source::WorldSurface;
use crate::map_view::{ITEM_FILLED_MAP, MapSlots};
use crate::menu::{DisconnectKind, Menu, MenuEvent, PackMode, Page, config_dir, singleplayer_dir};
use crate::mobs::{self, Mobs};
use crate::mod_menu::{Handled, Held, ModMenu, Viewport};
use crate::mods::{Mods, Potions, mods_path};
use crate::needles::{NeedleView, Needles};
use crate::net::{EntityEvent, NetSession, PlayerUpdate, Target, drop_packets, parse_uuid};
use crate::options_menu::OptionsMenu;
use crate::pack_browser::{BrowserAction, PackBrowser};
use crate::pack_menu::{PACK_ICON_X, PACK_ICON_Y, PackAction, PackEntry, PackMenu, PackPrompt};
use crate::pack_sky::{PackSky, shows_pack};
use crate::packs;
use crate::particles::{ParticleEvent, Particles};
pub(crate) use crate::picking::{
    PLAYER_HEIGHT, attack_targets, block_outline, block_outline_where, crosshair_over_entity,
};
use crate::pickup::Flights;
use crate::projectiles::{Projectiles, shaken_pitch};
use crate::sandbox::{self, Practice};
use crate::saves::{PlayerSample, SaveFlush, WorldSave};
use crate::screen_effects::{
    NAUSEA_EFFECT, PortalTimer, SleepTimer, VIGNETTE_START, inside_block, touches_portal,
    vignette_probe_y, vignette_step,
};
use crate::screenshot;
use crate::screenshot_actions::{self, ScreenshotActions};
use crate::screenshot_panel::{Outcome, ScreenshotPanel};
use crate::server_ui::{invisible_to_viewer, name_tag_visible};
use crate::settings::Settings;
use crate::sign_editor::SignEdit;
use crate::sim::{Mount, Phase, Sim, TICK_SECONDS, camera_pitch, camera_yaw};
use crate::skins::{Kind, Look, Skins, cache_dir};
use crate::smooth_scroll::wheel_lines;
use crate::sound::Sounds;
use crate::survival::{self, Damage, Survival};
use crate::tab_complete::TabCompletion;
use crate::teardown;
use crate::text::{LabelLayout, colored_glyphs, span_lines, spans_width};
use crate::text_field;
use crate::tile_view::TileView;
use crate::ui_style::ChatStyle;
use crate::v774_mod_menu::MenuInput;
use crate::view::{Perspective, SelfModel, render_camera};
use crate::view_bob::ViewBob;
use crate::view_hurt::ViewHurt;
use crate::waypoints::{MarkerStyle, WaypointAction, WaypointMenu};
use crate::weather::{RainCache, rain_radius};
pub(crate) use crate::wheel::{options_path, wheel_notches};
use crate::widgets::Field;
use crate::widgets::Rect;
use mako_import::HintState;

const TITLE: &str = "Mako Client";
const SMOKE_FRAMES: u32 = 120;
const BENCHMARK_SHOT_FRAMES: u32 = 120;
const MAX_HEALTH: f32 = 20.0;
const DAY_TICKS: u64 = 24_000;
const UNKNOWN_COMMAND: &str = "Unknown command. Try /help for a list of commands.";
const LOCAL_PLAYER_UUID: u128 = 0;
const OWN_DEATH_TICKS: f32 = 20.0;
const MAX_AIR: i16 = 300;
const MOB_HORSE: u8 = 100;
const HORSE_FLAGS_META: usize = 16;
const HORSE_SADDLED: i32 = 4;
const BURP_VOLUME: f32 = 0.5;
const BURP_PITCH: f32 = 1.0;
const COLLECT_VOLUME: f32 = 0.2;
const ORB_VOLUME: f32 = 0.1;

fn collect_pitch(first: f32, second: f32) -> f32 {
    ((first - second) * 0.7 + 1.0) * 2.0
}

fn orb_pitch(first: f32, second: f32) -> f32 {
    0.5 * ((first - second) * 0.7 + 1.8)
}
const EFFECT_WATER_BREATHING: u8 = 13;
const INVISIBILITY: u8 = 14;
const OWN_FLAG_INVISIBLE: u8 = 0x20;
const OWN_FLAG_BURNING: u8 = 0x01;
pub(crate) const PUMPKIN: u16 = 86;
const META_STUCK_ARROWS: usize = 9;
pub(crate) const POPPY: u16 = 38;
const JEB_TICKS: f32 = 25.0;
pub(crate) const RED_MUSHROOM: u16 = 40;
const EFFECT_BLINDNESS: u8 = 15;
const EFFECT_NIGHT_VISION: u8 = 16;
const ENCHANTMENT_RESPIRATION: i16 = 5;
const EFFECT_REGENERATION: u8 = 10;
const EFFECT_HUNGER: u8 = 17;
const EFFECT_POISON: u8 = 19;
const EFFECT_WITHER: u8 = 20;
const FLY_SPEED: f32 = 8.0;
const FAST_MULTIPLIER: f32 = 3.0;
const ENTITY_SMOOTHING: f32 = 18.0;
const ENTITY_SNAP_DISTANCE: f32 = 8.0;
const NAME_TAG_RANGE: f32 = 64.0;
const SNEAKING_NAME_TAG_RANGE: f32 = 32.0;
const STAND_FLAGS_META: usize = 10;
const STAND_SMALL: i32 = 1;
const STAND_MARKER: i32 = 16;
const STAND_HEIGHT: f32 = 1.975;
const OBJECT_LABEL_HEIGHT: f32 = 0.25;
const XP_ORB_HEIGHT: f32 = 0.5;
const FREELOOK_HOLD: usize = 0;
const FREELOOK_SNAP: usize = 2;
const BELOW_NAME_RANGE: f32 = 10.0;
const CHUNK_BORDER_RADIUS: i32 = 4;
const ICON_WAIT_FRAMES: u8 = 5;
pub(crate) const ENCHANT_BOOK_SCALE: f32 = 60.0;
const BELOW_NAME_LIFT: f32 = 9.0 * 1.15 * mako_render::entities::NAME_TAG_SCALE;
const DEFAULT_CAPTURE_FRAMES: u32 = 300;

#[derive(Debug, Clone)]
pub struct Capture {
    pub path: std::path::PathBuf,
    pub after_frames: u32,
    pub hold_tab: bool,
    pub open_chat: bool,
    pub perspective: Perspective,
}

impl Capture {
    pub fn new(path: std::path::PathBuf) -> Self {
        Self {
            path,
            after_frames: DEFAULT_CAPTURE_FRAMES,
            hold_tab: false,
            open_chat: false,
            perspective: Perspective::First,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Options {
    pub smoke: bool,
    pub checker: bool,
    pub vsync: bool,
    pub singleplayer: bool,
    pub connect: Option<Target>,
    pub name: String,
    pub capture: Option<Capture>,
    pub session: Option<mako_auth::GameSession>,
    pub benchmark: Option<crate::benchmark::Settings>,
    pub backends: Vec<wgpu::Backends>,
    pub record_packets: bool,
    /// Play 1.21.11 from this title screen instead of 1.8.9.
    pub modern: bool,
}

struct Gfx {
    window: Arc<Window>,
    renderer: Renderer,
}

struct FrameMap {
    entity: i32,
    slot: u16,
    icons: Vec<MapCardIcon>,
}

struct PackDownload {
    hash: String,
    receiver: Receiver<Result<ResourcePack>>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for PackDownload {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

/// `MAKO_WINDOW_SIZE=854x480` opens the window at that size, so screenshots can be compared with
/// the real client's frames pixel for pixel (see `tools/scene-shots-189.sh`).
fn window_size_override() -> Option<(u32, u32)> {
    let value = std::env::var("MAKO_WINDOW_SIZE").ok()?;
    let (w, h) = value.split_once('x')?;
    let (w, h): (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
    ((1..=8192).contains(&w) && (1..=8192).contains(&h)).then_some((w, h))
}

const MESH_BUDGET: std::time::Duration = std::time::Duration::from_millis(2);
const DRAW_IN_ABOUT_TO_WAIT: bool = cfg!(windows);
const LIMITER_SPIN: Duration = Duration::from_micros(1500);
const PLAYER_LIGHT_HEIGHT: f32 = 1.62;
const PLAYER_EYE_HEIGHT: f32 = 1.62;
const SLEEPING_EYE_HEIGHT: f32 = 0.2;
const BED_BLOCK: u16 = 26;
const RAINING_STRENGTH: f32 = 0.2;
const THUNDERING_STRENGTH: f32 = 0.9;
const SNEAKING_EYE_HEIGHT: f32 = 1.54;
const MOB_EYE_SCALE: f32 = 0.85;
const PLAYER_CULL_BELOW: Vec3 = Vec3::new(2.0, 1.0, 2.0);
const PLAYER_CULL_ABOVE: Vec3 = Vec3::new(2.0, 3.5, 2.0);
const MOB_CULL_MIN: f32 = 3.0;
const MOB_CULL_SCALE: f32 = 2.0;
const MOB_CULL_BELOW: f32 = 2.0;
const OBJECT_CULL: f32 = 2.5;
const PAINTING_CULL: f32 = 3.5;

pub struct App {
    options: Options,
    gfx: Option<Gfx>,
    world: World,
    net: Option<NetSession>,
    sandbox: Option<Practice>,
    survival: Option<Survival>,
    mobs: Mobs,
    block_ticks: Option<BlockTicks>,
    icon_leave: Option<u8>,
    world_save: Option<WorldSave>,
    saves_in_flight: Vec<SaveFlush>,
    world_pause_saved: bool,
    camera: Camera,
    sim: Sim,
    cinematic: mako_physics::CinematicCamera,
    cinematic_mouse: [f64; 2],
    cinematic_sample_pending: bool,
    free_fly: bool,
    own_burning: bool,
    chat_style: ChatStyle,
    fire_ticks: f64,
    portal: PortalTimer,
    sleep_fade: SleepTimer,
    vignette: f32,
    input: Input,
    grabbed: bool,
    clicker: Clicker,
    hand: HandState,
    fov_ease: FovEase,
    view_bob: ViewBob,
    view_hurt: ViewHurt,
    clicks: u32,
    attack_held: bool,
    use_clicks: u32,
    use_held: bool,
    drops: u32,
    blockers: Vec<Aabb>,
    click_actions: Vec<ClickAction>,
    pick_boxes: Vec<Aabb>,
    outline_boxes: Vec<Aabb>,
    camera_scratch: Vec<Aabb>,
    cracks: Vec<Crack>,
    ambient: Ambient,
    ambient_sounds: Vec<AmbientSound>,
    credits: bool,
    tile_view: TileView,
    broken: Vec<SectionPos>,
    mesh_queue: MeshQueue,
    #[cfg(feature = "frame-log")]
    frame_log: Option<crate::framelog::FrameLog>,
    #[cfg(feature = "frame-log")]
    latency_log: Option<crate::latency::LatencyLog>,
    hud: Hud,
    tab_completion: TabCompletion,
    font: BitmapFont,
    containers: ContainerUi,
    local_windows: LocalWindows,
    flights: Flights,
    local_use: Option<([i32; 3], u8, bool)>,
    clipboard: crate::clipboard::SystemClipboard,
    container_shown: bool,
    item_icons: Arc<ItemIcons>,
    menu: Menu,
    /// 1.21.11 assets and joins while the title screen shows (`--game-version 1.21.11`).
    modern: Option<crate::v774_shell::Shell>,
    /// The 1.21.11 game that has the window right now.
    hosted: Option<Box<crate::v774_game::Game>>,
    /// Where the mouse was last seen while the 1.21.11 game had the window,
    /// so the title screen does not show a stale hover when it comes back.
    hosted_cursor: Option<(f64, f64)>,
    launcher: Option<crate::launcher_link::LauncherLink>,
    in_game: bool,
    session_started_at: Instant,
    connecting: Option<Receiver<Result<NetSession>>>,
    waiting_for_spawn: Option<Instant>,
    server: Option<String>,
    lang: Arc<Translations>,
    entity_view: FxHashMap<i32, DVec3>,
    use_draw: FxHashMap<i32, f32>,
    entity_buckets: EntityBuckets,
    custom_labels: CustomLabelCache,
    label_scratch: LabelLayout,
    mob_crowd: MobCrowd,
    pack_sky: PackSky,
    own_death: f32,
    animator: Animator,
    projectiles: Projectiles,
    skins_loaded: bool,
    mobs_loaded: bool,
    glint_clock: f32,
    map_slots: MapSlots,
    needles: Needles,
    spawn_point: Option<[i32; 3]>,
    skins: Arc<Skins>,
    /// The Peakstone mod that builds 3D skin layers now, and the skins still waiting for their mesh.
    skin_mesher: Option<(String, u64)>,
    skin_mesh_queue: VecDeque<(u16, mako_assets::Image)>,
    cosmetics_sync: crate::cosmetics_sync::CosmeticsSync,
    health: Option<f32>,
    max_health: f32,
    saturation: f32,
    air: i16,
    absorption: f32,
    score: i32,
    experience: Option<(f32, i32)>,
    gamemode: u8,
    vehicle: Option<i32>,
    camera_entity: Option<i32>,
    sleeping: Option<[i32; 3]>,
    leave_bed: bool,
    shift: bool,
    ctrl: bool,
    alt: bool,
    perspective: Perspective,
    self_model: SelfModel,
    player_name: String,
    game_frames: u32,
    capture_requested: bool,
    benchmark_shot_wait: Option<u32>,
    screenshot_panel: ScreenshotPanel,
    screenshot_actions: ScreenshotActions,
    wallpaper: crate::wallpaper::Loader,
    /// The theme chosen in the launcher, on the title screen and menus (`launcher_look.rs`).
    launcher_look: crate::launcher_look::Loader,
    /// The system's colour scheme, once known (`WindowEvent::ThemeChanged` keeps it current); a launcher theme
    /// with light and dark variants follows it.
    system_dark: Option<bool>,
    /// The theme file applied in the game: its name and full path (`Config::theme_file`).
    theme_file_path: Option<(String, Option<std::path::PathBuf>)>,
    /// The theme load whose in-game colours are in `mods.config.hud_theme` (`launcher_look` generation).
    hud_theme_generation: u64,
    shader_packs: crate::shader_packs::ShaderPacks,
    /// Whether the renderer was last handed a shader pack, so that turning it off is passed on once.
    shaders_drawn: bool,
    panorama_loaded: bool,
    fps: u32,
    fps_shown: u32,
    fps_frames: u32,
    fps_presented: u64,
    chunk_updates: usize,
    hitboxes: bool,
    chunk_borders: bool,
    block_info: crate::block_info::BlockInfo,
    f3_held: bool,
    last_frame: Instant,
    last_logic: Instant,
    fps_since: Instant,
    frames: u32,
    session_stats: crate::telemetry::SessionStats,
    error: Option<anyhow::Error>,
    settings: Settings,
    sounds: Sounds,
    particles: Particles,
    options_menu: OptionsMenu,
    pack_menu: Option<PackMenu>,
    pack_browser: Option<PackBrowser>,
    waypoint_menu: Option<WaypointMenu>,
    waypoints: mako_mods::WaypointStore,
    waypoints_file: Option<std::path::PathBuf>,
    world_folder: Option<String>,
    pack_inventory: Vec<ResourcePack>,
    pack_icons_dirty: bool,
    local_packs: Vec<ResourcePack>,
    server_pack: Option<ResourcePack>,
    book_use: bool,
    pack_prompt: Option<(ResourcePackSend, PackPrompt)>,
    pack_download: Option<PackDownload>,
    pack_requests: VecDeque<ResourcePackSend>,
    game_options: GameOptions,
    limiter: FrameLimiter,
    logic_limiter: FrameLimiter,
    skip_logic: bool,
    window_activity: WindowActivity,
    background: bool,
    loose_ahead: f32,
    frame_stats: Option<crate::framestats::FrameStats>,
    perf: Option<crate::perfrec::Recorder>,
    perf_env: bool,
    perf_failed: bool,
    turn_trace: Option<crate::turn_trace::TurnTrace>,
    world_start: Option<crate::world_start::WorldStart>,
    difficulty: Option<u8>,
    server_reduced_debug: bool,
    music_context: Option<MusicContext>,
    day: DayClock,
    server_day: Option<u64>,
    cloud_ticks: f64,
    torch_flicker: mako_render::TorchFlicker,
    eye_fog: mako_render::daylight::EyeFog,
    dimension: Dimension,
    flat_world: bool,
    chat_history: ChatHistory,
    weather: WeatherState,
    rain_cache: RainCache,
    mods: Mods,
    mod_menu: ModMenu,
    import_offered: bool,
    import_offer_source: Option<usize>,
    potions: Potions,
    hud_layout: Vec<(&'static str, Rect, f32)>,
    peakstone: crate::peakstone_mods::PeakstoneMods,
    peakstone_job: Option<std::sync::mpsc::Receiver<crate::peakstone_mods::Done>>,
    held_codes: Vec<i32>,
    assets: Option<std::thread::JoinHandle<LoadedAssets>>,
    early_gpu: Option<EarlyGpu>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LookTrigger {
    Key(KeyCode),
    Mouse(MouseButton),
}

fn trigger_code(trigger: LookTrigger) -> Option<i32> {
    match trigger {
        LookTrigger::Key(key) => crate::keybinds::input_code(Some(key), None),
        LookTrigger::Mouse(button) => crate::keybinds::input_code(None, Some(button)),
    }
}

fn settings_path() -> Option<std::path::PathBuf> {
    config_dir().map(|dir| dir.join("settings.json"))
}

/// A server swing of the player's own arm, which vanilla answers with a swing packet.
fn is_own_swing(id: i32, event: EntityEvent, own: Option<i32>) -> bool {
    event == EntityEvent::Swing && own == Some(id)
}

/// The vehicle an Attach Entity packet seats us on. Only -1 means "none": entity ids are var
/// ints, so a server may hand out ids above 2^31 that arrive as negative i32s (StrafePvP's join
/// check seats the player in a boat with id 0xca7884ca).
fn attached_vehicle(id: i32) -> Option<i32> {
    (id != mako_world::NO_ENTITY).then_some(id)
}

/// How the player sits on `id`, or `None` while that entity is not (or no longer) in the world.
fn mount_of(entities: &mako_world::Entities, id: i32) -> Option<Mount> {
    let entity = entities.get(id)?;
    let (object, mob) = match entity.kind {
        mako_world::EntityKind::Object { kind, .. } => (Some(kind), None),
        mako_world::EntityKind::Mob { kind } => (None, Some(kind)),
        mako_world::EntityKind::Player { .. }
        | mako_world::EntityKind::XpOrb { .. }
        | mako_world::EntityKind::Painting { .. } => (None, None),
    };
    let horse = mob == Some(MOB_HORSE) && entity.meta_int(HORSE_FLAGS_META) & HORSE_SADDLED != 0;
    Some(Mount {
        vehicle: id,
        offset: mako_physics::mounted_offset(object, mob),
        horse,
        boat: object == Some(OBJECT_BOAT),
    })
}

/// Where a rider stands after leaving `vehicle`: its centre, on top of its box.
///
/// A dropped item is the exception: the real client leaves its rider at the seat, where the
/// client-side flight of the item put him (AstralMC's join check measures that spot).
fn vehicle_top(entities: &mako_world::Entities, vehicle: i32) -> Option<[f64; 3]> {
    let entity = entities.get(vehicle)?;
    if matches!(
        entity.kind,
        mako_world::EntityKind::Object {
            kind: OBJECT_DROPPED_ITEM,
            ..
        }
    ) {
        return None;
    }
    let (x, y, z) = entity.smoothed_position();
    let (_, height) = crate::debug_screen::hitbox_size(entity);
    Some([x, y + f64::from(height), z])
}

pub(crate) fn version(packs: Vec<ResourcePack>) -> mako_assets::Result<VersionJar> {
    Ok(MinecraftDir::locate()?.version("1.8.9")?.with_packs(packs))
}

fn translations(jar: &mut VersionJar) -> mako_assets::Result<Translations> {
    let layers = jar.read_layers("assets/minecraft/lang/en_US.lang")?;
    let mut lang = Translations::default();
    for layer in layers {
        lang.extend(&String::from_utf8_lossy(&layer));
    }
    Ok(lang)
}

fn localized(jar: &mut VersionJar, code: &str) -> mako_assets::Result<Translations> {
    let mut lang = translations(jar)?;
    if let Some(text) = crate::language::overlay(code) {
        lang.extend(&text);
    }
    Ok(lang)
}

pub fn load_sky_textures(renderer: &mut Renderer) -> bool {
    let load = || -> Result<_> { Ok(MinecraftDir::locate()?.version("1.8.9")?.sky_textures()?) };
    match load() {
        Ok((sun, moon)) => renderer.set_sky_textures(&sun, &moon),
        Err(error) => {
            log::warn!("cannot load 1.8.9 sun and moon textures, they are not drawn: {error}");
            false
        }
    }
}

pub fn load_shadow_texture(renderer: &mut Renderer) -> bool {
    let load = || -> Result<_> { Ok(MinecraftDir::locate()?.version("1.8.9")?.shadow_texture()?) };
    match load() {
        Ok(image) => renderer.set_shadow_texture(&image),
        Err(error) => {
            log::warn!("cannot load the 1.8.9 shadow texture, shadows are not drawn: {error}");
            false
        }
    }
}

pub fn load_panorama_textures(renderer: &mut Renderer) -> bool {
    match crate::wallpaper::panorama_faces() {
        Some(faces) => renderer.set_panorama_textures(&faces),
        None => {
            log::warn!("cannot load 1.8.9 panorama textures, the theme wallpaper is used");
            false
        }
    }
}

pub fn cloud_settings(options: &GameOptions) -> CloudSettings {
    CloudSettings {
        enabled: options.clouds != Clouds::Off,
        fancy: options.clouds == Clouds::Fancy,
    }
}

/// The display server the window really uses, which differs from the session's when it runs through XWayland.
fn display_server(window: &Window) -> &'static str {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Wayland(_)) => "wayland",
        Ok(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)) => "x11",
        _ => "",
    }
}

fn fullscreen_mode(window: &Window, mode: FullscreenMode) -> Fullscreen {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let wayland = window
        .window_handle()
        .is_ok_and(|handle| matches!(handle.as_raw(), RawWindowHandle::Wayland(_)));
    if wayland {
        return Fullscreen::Borderless(None);
    }
    let Some(monitor) = window.current_monitor() else {
        return Fullscreen::Borderless(None);
    };
    if mode == FullscreenMode::Borderless {
        return Fullscreen::Borderless(Some(monitor));
    }
    let desktop = monitor.size();
    let key = |mode: &winit::monitor::VideoModeHandle| {
        (
            mode.size() == desktop,
            mode.refresh_rate_millihertz(),
            mode.bit_depth(),
            u64::from(mode.size().width) * u64::from(mode.size().height),
        )
    };
    match monitor.video_modes().max_by_key(key) {
        Some(mode) => Fullscreen::Exclusive(mode),
        None => Fullscreen::Borderless(Some(monitor)),
    }
}

fn draw_quick_setup_overlay(
    ui: &mut mako_render::Ui,
    font: &BitmapFont,
    settings: &crate::benchmark::Settings,
    gui_width: f32,
) {
    if !settings.quick_setup {
        return;
    }
    let lines = [
        Some(crate::benchmark::OVERLAY_TITLE),
        settings.step.as_deref(),
    ];
    ui.rect(0.0, 0.0, gui_width, 28.0, mako_render::rgba(0, 0.55), 0.0);
    let mut y = 5.0;
    for line in lines.into_iter().flatten() {
        font.draw_centered(ui, gui_width / 2.0, y, line, mako_render::rgb(0x00FF_FFFF));
        y += 11.0;
    }
}

fn fullscreen_kind(fullscreen: Option<&Fullscreen>) -> Option<bool> {
    fullscreen.map(|f| matches!(f, Fullscreen::Exclusive(_)))
}

pub fn apply_video_options(renderer: &mut Renderer, options: &GameOptions) {
    renderer.set_terrain_settings(TerrainSettings {
        smooth_lighting: options.smooth_lighting as u8,
        fancy: options.fancy_graphics,
        mipmap_levels: options.mipmap_levels,
        alternate_blocks: options.alternate_blocks,
    });
    renderer.set_cloud_settings(cloud_settings(options));
    renderer.set_entity_shadows(options.entity_shadows);
    renderer.set_view_bobbing(options.view_bobbing);
    renderer.set_render_scale(options.render_scale);
    mako_render::mesh_queue::set_worker_limit(usize::from(options.mesh_threads));
}
pub fn load_weather_textures(renderer: &mut Renderer) -> bool {
    let load = || -> Result<_> {
        Ok(MinecraftDir::locate()?
            .version("1.8.9")?
            .weather_textures()?)
    };
    match load() {
        Ok((rain, snow)) => renderer.set_weather_textures(&rain, &snow),
        Err(error) => {
            log::warn!("cannot load 1.8.9 rain and snow textures, weather is not drawn: {error}");
            false
        }
    }
}

pub fn load_cloud_texture(renderer: &mut Renderer) -> bool {
    let load = || -> Result<_> { Ok(MinecraftDir::locate()?.version("1.8.9")?.cloud_texture()?) };
    match load() {
        Ok(image) => {
            let ok = renderer.set_cloud_texture(&image);
            if !ok {
                log::warn!("the 1.8.9 cloud texture is not 256x256, clouds are not drawn");
            }
            ok
        }
        Err(error) => {
            log::warn!("cannot load the 1.8.9 cloud texture, clouds are not drawn: {error}");
            false
        }
    }
}

pub fn load_particle_assets(renderer: &mut Renderer, atlas: &BlockAtlas) {
    let load = || -> Result<_> {
        let mut jar = MinecraftDir::locate()?.version("1.8.9")?;
        Ok((
            jar.particle_sheet()?,
            jar.block_animations(atlas),
            jar.footprint_texture().ok(),
        ))
    };
    match load() {
        Ok((sheet, animations, footprint)) => {
            if !renderer.set_particle_sheet(&sheet) {
                log::warn!("the particle sheet has an invalid size, particles are hidden");
            }
            set_footprint(renderer, footprint.as_ref());
            log::info!("{} animated block textures", animations.len());
            renderer.set_block_animations(mako_assets::Animator::new(animations));
        }
        Err(error) => {
            log::warn!("cannot load 1.8.9 particle and animation data: {error}");
        }
    }
}

fn set_footprint(renderer: &mut Renderer, footprint: Option<&Image>) {
    if let Some(footprint) = footprint
        && !renderer.set_footprint_texture(footprint)
    {
        log::warn!("the footprint texture has an invalid size, footsteps are hidden");
    }
}

pub fn load_gui_atlas() -> Option<(Vec<u8>, ItemIcons)> {
    let load = || -> Result<_> {
        let mut jar = version(Vec::new())?;
        let (mut gui, icons) = gui_assets(&mut jar, None, None, None)?;
        let skins = jar.default_skins()?;
        heads::paste(&mut gui, &skins.0, &skins.1);
        Ok((gui, icons))
    };
    match load() {
        Ok(loaded) => Some(loaded),
        Err(error) => {
            log::warn!("cannot load 1.8.9 GUI textures, HUD sprites are hidden: {error}");
            None
        }
    }
}

fn gui_assets(
    jar: &mut VersionJar,
    decoded_blocks: Option<&mako_assets::DecodedBlocks>,
    grass_map: Option<&Image>,
    foliage_map: Option<&Image>,
) -> mako_assets::Result<(Vec<u8>, ItemIcons)> {
    let mut atlas = jar.gui_atlas_with(decoded_blocks, grass_map, foliage_map)?;
    let mut models = jar.item_models(&atlas.icons, &atlas.image.rgba, atlas.image.width);
    let tile_items = jar.tile_item_models(&mut atlas.image.rgba, &mut models);
    log::info!("added {tile_items} tile entity item models");
    let icons = ItemIcons::new(models, &atlas);
    Ok((atlas.image.rgba, icons))
}

struct ClientAssets {
    atlas: BlockAtlas,
    tile_sheet: Option<mako_assets::TileSheet>,
    gui: Vec<u8>,
    icons: ItemIcons,
    skins: (Image, Image),
    sky: (Image, Image),
    armour: Vec<Option<Image>>,
    lang: Translations,
    unicode: Option<crate::unicode_font::UnicodeFont>,
    weather: Option<(Image, Image)>,
    cloud: Option<Image>,
    underwater: Option<Image>,
    overlays: [Option<Image>; 4],
    particles: Option<(Image, Vec<mako_assets::TileAnimation>)>,
    footprint: Option<Image>,
    packs: Vec<ResourcePack>,
    mobs: Vec<Option<Image>>,
    glint: Option<Image>,
    map_art: Option<[Image; 3]>,
    shadow: Option<Image>,
    panorama: Option<[Image; 6]>,
}

impl ClientAssets {
    fn load(packs: Vec<ResourcePack>, checker: bool, code: &str) -> mako_assets::Result<Self> {
        let mut jar = version(packs.clone())?;
        let unicode = crate::unicode_font::UnicodeFont::open(packs.clone());
        crate::startup::mark("assets: jar and fonts opened");
        let (decoded_blocks, atlas, colormaps) = if checker {
            (None, checker_atlas(), None)
        } else {
            mako_render::block_models::install_from_jar(&mut jar);
            let colormaps = match jar.biome_colormaps() {
                Ok((grass, foliage)) => {
                    mako_render::biome_colors::install_from_images(&grass, &foliage);
                    Some((grass, foliage))
                }
                Err(error) => {
                    log::warn!(
                        "cannot load the biome colour maps, plains colours are used: {error}"
                    );
                    None
                }
            };
            crate::startup::mark("assets: block models read");
            let decoded = jar.decode_block_textures()?;
            let atlas = jar.block_atlas_from(&decoded)?;
            (Some(decoded), atlas, colormaps)
        };
        crate::startup::mark("assets: block atlas packed");
        let (grass_map, foliage_map) = match &colormaps {
            Some((grass, foliage)) => (Some(grass), Some(foliage)),
            None => (None, None),
        };
        let (mut gui, icons) =
            gui_assets(&mut jar, decoded_blocks.as_ref(), grass_map, foliage_map)?;
        crate::startup::mark("assets: gui atlas and item models built");
        let skins = jar.default_skins()?;
        heads::paste(&mut gui, &skins.0, &skins.1);
        let sky = jar.sky_textures()?;
        let armour = jar.armour_textures();
        crate::startup::mark("assets: skins, sky and armour read");
        let lang = localized(&mut jar, code)?;
        crate::startup::mark("assets: translations read");
        let weather = jar
            .weather_textures()
            .map_err(|e| {
                log::warn!("cannot load 1.8.9 rain and snow textures, weather is not drawn: {e}")
            })
            .ok();
        let cloud = jar
            .cloud_texture()
            .map_err(|e| {
                log::warn!("cannot load the 1.8.9 cloud texture, clouds are not drawn: {e}")
            })
            .ok();
        let underwater = jar
            .underwater_texture()
            .map_err(|e| log::warn!("cannot load the 1.8.9 underwater overlay texture: {e}"))
            .ok();
        let overlays = jar.screen_overlay_textures();
        let particles = if checker {
            None
        } else {
            jar.particle_sheet()
                .map(|sheet| {
                    (
                        sheet,
                        jar.block_animations_from(&atlas, decoded_blocks.as_ref()),
                    )
                })
                .map_err(|e| log::warn!("cannot load 1.8.9 particle and animation data: {e}"))
                .ok()
        };
        let footprint = if checker {
            None
        } else {
            jar.footprint_texture()
                .map_err(|e| log::warn!("cannot load the 1.8.9 footprint texture: {e}"))
                .ok()
        };
        let mobs = jar.mob_textures();
        let glint = jar.glint_texture();
        let map_art = jar.map_art();
        let shadow = jar
            .shadow_texture()
            .map_err(|e| {
                log::warn!("cannot load the 1.8.9 shadow texture, shadows are not drawn: {e}")
            })
            .ok();
        let panorama = jar
            .panorama_textures()
            .map_err(|e| {
                log::warn!("cannot load 1.8.9 panorama textures, the theme wallpaper is used: {e}")
            })
            .ok();
        let tile_sheet = crate::tile_view::load_sheet(&atlas);
        crate::startup::mark("assets: particles, animations and extra textures read");
        Ok(Self {
            atlas,
            tile_sheet,
            gui,
            icons,
            skins,
            sky,
            armour,
            lang,
            unicode,
            weather,
            cloud,
            underwater,
            overlays,
            particles,
            footprint,
            packs,
            mobs,
            glint,
            map_art,
            shadow,
            panorama,
        })
    }

    fn apply(
        self,
        renderer: &mut Renderer,
        skin_cache: Arc<Skins>,
    ) -> (
        BitmapFont,
        Arc<ItemIcons>,
        Arc<Translations>,
        bool,
        bool,
        bool,
    ) {
        renderer.set_gui_atlas(&self.gui);
        let skins = renderer.set_player_skins(&self.skins.0, &self.skins.1);
        renderer.set_sky_textures(&self.sky.0, &self.sky.1);
        renderer.set_pack_sky(&[]);
        renderer.set_armour_textures(&self.armour);
        if let Some((rain, snow)) = &self.weather {
            renderer.set_weather_textures(rain, snow);
        }
        if let Some(underwater) = &self.underwater
            && !renderer.set_water_overlay_texture(underwater)
        {
            log::warn!("the 1.8.9 underwater overlay texture is empty, it is not drawn");
        }
        renderer.set_screen_overlay_textures(&self.overlays);
        if let Some(cloud) = &self.cloud
            && !renderer.set_cloud_texture(cloud)
        {
            log::warn!("the 1.8.9 cloud texture is not 256x256, clouds are not drawn");
        }
        if let Some((sheet, animations)) = self.particles {
            if !renderer.set_particle_sheet(&sheet) {
                log::warn!("the particle sheet has an invalid size, particles are hidden");
            }
            log::info!("{} animated block textures", animations.len());
            renderer.set_block_animations(mako_assets::Animator::new(animations));
        }
        set_footprint(renderer, self.footprint.as_ref());
        if let Some(glint) = &self.glint {
            renderer.set_glint_texture(glint);
        }
        if let Some(art) = &self.map_art {
            renderer.set_map_art(art);
        }
        renderer.set_mob_textures(&self.mobs);
        let mobs_loaded = self.mobs.iter().any(Option::is_some);
        if let Some(shadow) = &self.shadow {
            renderer.set_shadow_texture(shadow);
        }
        let panorama_loaded = self
            .panorama
            .as_ref()
            .is_some_and(|faces| renderer.set_panorama_textures(faces));
        (
            BitmapFont::from_atlas(&self.gui).with_unicode(self.unicode),
            Arc::new(self.icons.with_skins(skin_cache)),
            Arc::new(self.lang),
            skins,
            mobs_loaded,
            panorama_loaded,
        )
    }
}

fn open_selected_packs(names: &[String]) -> Vec<ResourcePack> {
    let Ok(dir) = MinecraftDir::locate() else {
        return Vec::new();
    };
    let pack_dir = dir.resource_pack_dir();
    names
        .iter()
        .rev()
        .filter(|name| {
            !name.is_empty() && *name != "." && *name != ".." && !name.contains(['/', '\\', '\0'])
        })
        .filter_map(|name| match ResourcePack::open(&pack_dir.join(name)) {
            Ok(pack) => Some(pack),
            Err(error) => {
                log::warn!("cannot open selected resource pack {name}: {error}");
                None
            }
        })
        .collect()
}

fn selected_packs(inventory: &[ResourcePack], names: &[String]) -> Vec<ResourcePack> {
    names
        .iter()
        .rev()
        .filter_map(|name| inventory.iter().find(|p| &p.name == name))
        .cloned()
        .collect()
}

fn waypoints_path() -> Option<std::path::PathBuf> {
    crate::menu::config_dir().map(|dir| dir.join("waypoints.json"))
}

fn load_waypoints_from(
    path: Option<std::path::PathBuf>,
) -> (mako_mods::WaypointStore, Option<std::path::PathBuf>) {
    let store = match path.as_deref().map(mako_mods::WaypointStore::load) {
        Some(Ok(store)) => store,
        Some(Err(error)) => {
            log::warn!("{error}; starting without waypoints");
            let kept = path.as_deref().and_then(|path| {
                let aside = path.with_extension("json.bad");
                match std::fs::rename(path, &aside) {
                    Ok(()) => Some(()),
                    Err(error) => {
                        log::warn!("cannot keep the old waypoints aside: {error}");
                        None
                    }
                }
            });
            return (mako_mods::WaypointStore::default(), kept.and(path));
        }
        None => mako_mods::WaypointStore::default(),
    };
    (store, path)
}

fn dimension_id(dimension: Dimension) -> i32 {
    match dimension {
        Dimension::Overworld => 0,
        Dimension::Nether => -1,
        Dimension::End => 1,
    }
}

fn pack_names(local: &[ResourcePack]) -> Vec<String> {
    local.iter().rev().map(|pack| pack.name.clone()).collect()
}

fn pack_stack(local: &[ResourcePack], server: Option<&ResourcePack>) -> Vec<ResourcePack> {
    local.iter().chain(server).cloned().collect()
}

pub(crate) fn pack_inventory() -> Vec<ResourcePack> {
    match MinecraftDir::locate().and_then(|dir| dir.resource_packs()) {
        Ok(packs) => packs,
        Err(error) => {
            log::warn!("cannot scan resource packs: {error}");
            Vec::new()
        }
    }
}

fn screenshots_dir() -> Result<std::path::PathBuf> {
    Ok(MinecraftDir::locate()?.root().join("screenshots"))
}

pub fn load_skins(renderer: &Renderer) -> bool {
    let load = || -> Result<_> { Ok(MinecraftDir::locate()?.version("1.8.9")?.default_skins()?) };
    match load() {
        Ok((steve, alex)) => renderer.set_player_skins(&steve, &alex),
        Err(error) => {
            log::warn!("cannot load 1.8.9 player skins, players are drawn untextured: {error}");
            false
        }
    }
}

pub fn load_armour(renderer: &Renderer) {
    let load = || -> Result<_> { Ok(MinecraftDir::locate()?.version("1.8.9")?.armour_textures()) };
    match load() {
        Ok(textures) => renderer.set_armour_textures(&textures),
        Err(error) => log::warn!("cannot load 1.8.9 armour textures, armour is hidden: {error}"),
    }
}

const OBJECT_ARROW: u8 = 60;
const OBJECT_SNOWBALL: u8 = 61;
const OBJECT_EGG: u8 = 62;
const OBJECT_FIREBALL: u8 = 63;
const OBJECT_SMALL_FIREBALL: u8 = 64;
const OBJECT_PEARL: u8 = 65;
const OBJECT_WITHER_SKULL: u8 = 66;
const OBJECT_EYE: u8 = 72;
const OBJECT_POTION: u8 = 73;
const OBJECT_XP_BOTTLE: u8 = 75;
const OBJECT_FIREWORK: u8 = 76;
const OBJECT_LEASH_KNOT: u8 = 77;
const OBJECT_BOBBER: u8 = 90;
const ITEM_SNOWBALL: u16 = 332;
const ITEM_EGG: u16 = 344;
const ITEM_PEARL: u16 = 368;
const ITEM_POTION: u16 = 373;
const ITEM_EYE: u16 = 381;
const ITEM_XP_BOTTLE: u16 = 384;
const ITEM_FIRE_CHARGE: u16 = 385;
const ITEM_FIREWORK: u16 = 401;
const META_CART_DIRECTION: usize = 18;
const META_CART_DAMAGE: usize = 19;
const META_WITHER_SKULL_BLUE: usize = 10;
const OBJECT_BOAT: u8 = 1;
const OBJECT_DROPPED_ITEM: u8 = 2;
const OBJECT_MINECART: u8 = 10;
const OBJECT_TNT: u8 = 50;
const OBJECT_FALLING_BLOCK: u8 = 70;
const MOVING_BLOCK_SIZE: f32 = 0.999;
const BLOCK_TNT: u16 = 46;
const BLOCK_SOUL_SAND: u16 = 88;
const TNT_FUSE: f32 = crate::tnt_timer::FUSE_TICKS as f32;
const META_CART_BLOCK: usize = 20;

const ROD_HAND_HEIGHT: f32 = 1.0;
const ROD_HAND_REACH: f32 = 0.5;

fn rod_hand(base: Vec3, body_yaw: f32) -> Vec3 {
    let (sin, cos) = body_yaw.to_radians().sin_cos();
    base + Vec3::new(-sin, 0.0, cos) * ROD_HAND_REACH
}

fn hit_wobble(entity: &Entity, hit: f32, partial: f32) -> f32 {
    let damage = entity.meta_float(META_CART_DAMAGE) - partial;
    wobble_degrees(hit, damage, entity.meta_int(META_CART_DIRECTION))
}

#[derive(Clone, Copy)]
struct EntityView<'a> {
    camera: &'a Camera,
    /// Culls with the camera-relative view around `origin`; give it exact
    /// (f64) world positions.
    frustum: &'a OriginFrustum,
    /// Which way and how far entities cast shadows, if a shader pack draws them.
    shadows: Option<Vec3>,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
    /// The render origin the entity mesh and the cull frustum are relative
    /// to. Lighting keeps world positions.
    origin: IVec3,
}

impl EntityView<'_> {
    fn rel(&self, at: DVec3) -> Vec3 {
        rel(at, self.origin)
    }

    /// Whether the box around `at` or its shadow may be in view.
    fn shows(&self, at: DVec3, min: Vec3, max: Vec3) -> bool {
        match self.shadows {
            Some(sweep) => self.frustum.intersects_swept(at, min, max, sweep),
            None => self.frustum.intersects_around(at, min, max),
        }
    }
}

/// Brings the animator up to date with a network batch: new and respawned
/// entities, then their events. Events of an entity that a spawn later in the
/// batch replaced are skipped, so a death status before Destroy and Spawn
/// Player does not kill the respawned player.
fn animate_batch(
    animator: &mut crate::animation::Animator,
    entities: &mako_world::entities::Entities,
    changes: &crate::net::Changes,
) {
    animator.track(entities);
    for (index, &(id, event)) in changes.entity_events.iter().enumerate() {
        if !changes.event_replaced(index, id) {
            animator.event(id, event);
        }
    }
}

/// Whether a player whose feet are at `feet` (world, f64) may be in view.
#[cfg(test)]
fn player_in_view(frustum: &OriginFrustum, feet: DVec3) -> bool {
    frustum.intersects_around(feet, -PLAYER_CULL_BELOW, PLAYER_CULL_ABOVE)
}

/// `at` relative to the render origin, subtracted in f64 so drawn geometry
/// keeps the same precision at 900,000 blocks as at 0,0.
fn rel(at: DVec3, origin: IVec3) -> Vec3 {
    (at - origin.as_dvec3()).as_vec3()
}

#[derive(Default)]
struct EntityBuckets {
    players: Vec<i32>,
    mobs: Vec<i32>,
    objects: Vec<i32>,
    leashed: Vec<i32>,
    burning: Vec<i32>,
    bobber_owners: Vec<i32>,
    frame_maps: Vec<(f32, i32, i32)>,
}

impl EntityBuckets {
    fn clear(&mut self) {
        self.players.clear();
        self.mobs.clear();
        self.objects.clear();
        self.leashed.clear();
        self.burning.clear();
        self.bobber_owners.clear();
        self.frame_maps.clear();
    }
}

#[derive(Default)]
struct CustomLabelCache {
    font_generation: u64,
    entries: FxHashMap<i32, (String, LabelLayout)>,
}

impl CustomLabelCache {
    fn clear(&mut self) {
        self.entries.clear();
    }

    fn resolve<'a>(
        &'a mut self,
        id: i32,
        raw: &str,
        font: &BitmapFont,
        scratch: &'a mut LabelLayout,
    ) -> &'a LabelLayout {
        let generation = font.generation();
        if self.font_generation != generation {
            self.font_generation = generation;
            self.entries.clear();
        }
        let needs_build = match self.entries.get(&id) {
            Some((cached, _)) => cached != raw,
            None => true,
        };
        if needs_build {
            let spans = crate::chat::legacy(raw, rgb(0xffffff));
            scratch.fill_from_spans(font, &spans);
            if scratch.obfuscated {
                self.entries.remove(&id);
                return scratch;
            }
            let entry = self
                .entries
                .entry(id)
                .or_insert_with(|| (String::new(), LabelLayout::default()));
            entry.0.clear();
            entry.0.push_str(raw);
            entry.1.width = scratch.width;
            entry.1.glyphs.clear();
            entry.1.glyphs.extend_from_slice(&scratch.glyphs);
            entry.1.lines.clear();
            entry.1.lines.extend_from_slice(&scratch.lines);
            entry.1.obfuscated = false;
        }
        if let Some((_, layout)) = self.entries.get(&id) {
            return layout;
        }
        scratch
    }

    fn prune(&mut self, world: &World) {
        if self.entries.len() > world.entities.len().saturating_mul(2).saturating_add(64) {
            self.entries
                .retain(|id, _| world.entities.get(*id).is_some());
        }
    }
}

fn draw_styled_tag(
    mesh: &mut EntityMesh,
    font: &BitmapFont,
    anchor: Vec3,
    axes: (Vec3, Vec3),
    (spans, layout): (&[crate::chat::Span], &LabelLayout),
    flags: (bool, mako_render::badge::Badge),
    style: LabelStyle,
) {
    if layout.obfuscated {
        mesh.label_styled(
            anchor,
            axes,
            spans_width(font, spans),
            (colored_glyphs(font, spans), span_lines(font, spans)),
            flags,
            style,
        );
    } else {
        mesh.label_styled(
            anchor,
            axes,
            layout.width,
            (layout.glyphs.iter().copied(), layout.lines.iter().copied()),
            flags,
            style,
        );
    }
}

fn cart_block(kind: i32) -> Option<i32> {
    match kind {
        1 => Some(54),
        2 => Some(61),
        3 => Some(46),
        4 => Some(52),
        5 => Some(154),
        6 => Some(137),
        _ => None,
    }
}

const GUARDIAN_KIND: u8 = 68;
const GUARDIAN_TARGET_INDEX: usize = 17;
const GUARDIAN_BEAM_TICKS: f32 = 80.0;

fn charging(entity: &Entity) -> bool {
    match entity.kind {
        EntityKind::Player { .. } => entity.is_using_item(),
        EntityKind::Mob {
            kind: GUARDIAN_KIND,
        } => entity.meta_int(GUARDIAN_TARGET_INDEX) != 0,
        _ => false,
    }
}

fn object_drawn(kind: EntityKind) -> bool {
    match kind {
        EntityKind::XpOrb { .. } | EntityKind::Painting { .. } => true,
        EntityKind::Object { kind, .. } => matches!(
            kind,
            OBJECT_BOAT
                | OBJECT_ITEM
                | OBJECT_MINECART
                | OBJECT_TNT
                | OBJECT_FALLING_BLOCK
                | OBJECT_ITEM_FRAME
                | OBJECT_ARMOR_STAND
                | OBJECT_ARROW
                | OBJECT_SNOWBALL
                | OBJECT_EGG
                | OBJECT_FIREBALL
                | OBJECT_SMALL_FIREBALL
                | OBJECT_PEARL
                | OBJECT_WITHER_SKULL
                | OBJECT_EYE
                | OBJECT_POTION
                | OBJECT_XP_BOTTLE
                | OBJECT_FIREWORK
                | OBJECT_LEASH_KNOT
                | OBJECT_BOBBER
        ),
        _ => false,
    }
}

pub fn load_mobs(renderer: &Renderer) -> bool {
    let load = || -> Result<_> {
        let mut jar = MinecraftDir::locate()?.version("1.8.9")?;
        let textures = jar.mob_textures();
        let glint = jar.glint_texture();
        let art = jar.map_art();
        Ok((textures, glint, art))
    };
    match load() {
        Ok((textures, glint, art)) => {
            if let Some(glint) = glint {
                renderer.set_glint_texture(&glint);
            }
            if let Some(art) = art {
                renderer.set_map_art(&art);
            }
            renderer.set_mob_textures(&textures);
            textures.iter().any(Option::is_some)
        }
        Err(error) => {
            log::warn!("cannot load 1.8.9 mob textures, mobs are drawn as boxes: {error}");
            false
        }
    }
}

pub fn load_atlas(checker: bool) -> BlockAtlas {
    if checker {
        return checker_atlas();
    }
    let loaded = version(Vec::new()).and_then(|mut jar| {
        mako_render::block_models::install_from_jar(&mut jar);
        mako_render::biome_colors::install_from_jar(&mut jar);
        jar.block_atlas()
    });
    match loaded {
        Ok(atlas) => atlas,
        Err(error) => {
            log::warn!("cannot load Minecraft 1.8.9 textures, using checker atlas: {error}");
            checker_atlas()
        }
    }
}

/// The pictures the title screen and the menus want behind them.
struct MenuPictureWants<'a> {
    look: crate::launcher_look::Want<'a>,
    /// The built-in wallpaper, for when no theme brings a picture.
    wallpaper: Option<crate::wallpaper::Wanted>,
}

impl<'a> MenuPictureWants<'a> {
    fn read(
        mods: &'a Mods,
        theme_file_path: &'a mut Option<(String, Option<std::path::PathBuf>)>,
        system_dark: &mut Option<bool>,
        window: &Window,
        size: (u32, u32),
        blurred: bool,
    ) -> Self {
        // The applied theme file's path, worked out only when its name changes (no allocation a frame).
        let name = mods.config.theme_file();
        if theme_file_path.as_ref().map(|(known, _)| known.as_str()) != name {
            *theme_file_path = name.map(|name| {
                (
                    name.to_owned(),
                    crate::mod_menu::themes_dir(mods).map(|dir| dir.join(name)),
                )
            });
        }
        let file = theme_file_path
            .as_ref()
            .and_then(|(_, path)| path.as_deref());
        let dark =
            *system_dark.get_or_insert_with(|| window.theme() != Some(winit::window::Theme::Light));
        Self {
            look: crate::launcher_look::Want {
                enabled: mods.config.launcher_theme || file.is_some(),
                file,
                size,
                blurred,
                dark,
            },
            wallpaper: mods
                .config
                .wallpaper
                .picture(mods.config.menu_theme)
                .map(|key| crate::wallpaper::Wanted { key, blurred }),
        }
    }
}

struct LoadedAssets {
    local_packs: Vec<ResourcePack>,
    assets: mako_assets::Result<ClientAssets>,
    fallback: Option<BlockAtlas>,
    hd_capes: crate::cosmetics::DecodedHd,
}

fn load_game_assets(names: &[String], checker: bool, code: &str) -> LoadedAssets {
    let mut local_packs = if names.is_empty() {
        Vec::new()
    } else {
        open_selected_packs(names)
    };
    let assets = ClientAssets::load(local_packs.clone(), checker, code).or_else(|error| {
        if local_packs.is_empty() {
            return Err(error);
        }
        log::warn!("cannot load selected resource packs: {error}");
        local_packs.clear();
        ClientAssets::load(Vec::new(), checker, code)
    });
    let fallback = assets.is_err().then(|| load_atlas(checker));
    let hd_capes = crate::cosmetics::decode_hd();
    crate::startup::mark("assets: capes decoded");
    LoadedAssets {
        local_packs,
        assets,
        fallback,
        hd_capes,
    }
}

impl App {
    pub fn new(options: Options) -> Self {
        let now = Instant::now();
        let settings = Settings::load(settings_path().as_deref());
        crate::cosmetics::set(settings.cape);
        crate::model_cosmetics::set_hat(settings.hat.as_deref());
        let publish_endpoint = crate::screenshot_upload::endpoint(settings.screenshot_publish);
        let cosmetics_sync = if options.benchmark.is_none() && !options.smoke {
            crate::cape_catalog::start();
            crate::cosmetics_sync::CosmeticsSync::start(
                mako_auth::Endpoints::default(),
                options.session.clone(),
            )
        } else {
            crate::cosmetics_sync::CosmeticsSync::disabled()
        };
        let volumes = Arc::new(Volumes::default());
        settings.apply_sound(&volumes);
        crate::startup::mark("settings loaded");
        let sounds = Sounds::new(volumes, !options.smoke, Vec::new());
        crate::startup::mark("sounds created");
        let (waypoints, waypoints_file) = load_waypoints_from(waypoints_path());
        let mut game_options = GameOptions::load(options_path().as_deref());
        if crate::safe_mode::active() {
            game_options.reset_graphics();
        }
        if let Some(benchmark) = &options.benchmark {
            benchmark.apply(&mut game_options);
        }
        crate::tooltip::set_advanced(game_options.advanced_item_tooltips);
        let frame_stats = options
            .benchmark
            .as_ref()
            .map(|b| {
                crate::framestats::FrameStats::benchmark(
                    b.warmup,
                    b.seconds,
                    Some(b.size),
                    b.fullscreen,
                )
            })
            .or_else(crate::framestats::FrameStats::from_env);
        let perf_env = crate::perfrec::env_enabled();
        mako_render::request_gpu_timing(
            frame_stats.is_some() || game_options.perf_record || perf_env,
        );
        let early_gpu = options.backends.first().copied().and_then(EarlyGpu::start);
        crate::model_cosmetics::set_hats_replace_helmets(game_options.hat_replaces_helmet);
        let assets = {
            let names = game_options.resource_packs.clone();
            let code = game_options.lang.clone();
            let checker = options.checker;
            std::thread::Builder::new()
                .name("mako-assets".into())
                .spawn(move || load_game_assets(&names, checker, &code))
                .map_err(|error| log::warn!("cannot load the assets in the background: {error}"))
                .ok()
        };
        let mut camera = Camera::new(
            Vec3::new(-6.0, 66.0, 8.0),
            -std::f32::consts::FRAC_PI_2,
            -0.25,
        );
        camera.fov_y = game_options.fov_radians();
        let uuid = options.session.as_ref().map(|s| s.uuid.as_str());
        // Benchmark and Quick setup runs measure the game alone: none of the player's mods, so every graphics
        // API and setting is compared the same way on every machine.
        let mods = if crate::safe_mode::active() || options.benchmark.is_some() {
            Mods::paused()
        } else {
            Mods::load(mods_path(uuid, &options.name))
        };
        crate::startup::mark("options, waypoints and mods loaded");
        let mut mod_menu = ModMenu::new();
        let mut importer = Importer::new(
            config_dir(),
            mako_import::Player {
                uuid: uuid.map(str::to_string),
                name: options.name.clone(),
            },
        );
        if !options.smoke && options.benchmark.is_none() {
            importer.scan();
        }
        importer.set_volumes(Arc::clone(sounds.volumes()));
        mod_menu.set_importer(importer);
        crate::startup::mark("importer started");
        Self {
            options: options.clone(),
            gfx: None,
            world: World::new(),
            net: None,
            sandbox: None,
            survival: None,
            mobs: Mobs::default(),
            block_ticks: None,
            icon_leave: None,
            world_save: None,
            saves_in_flight: Vec::new(),
            world_pause_saved: false,
            camera,
            sim: Sim::new(),
            cinematic: Default::default(),
            cinematic_mouse: [0.0; 2],
            cinematic_sample_pending: false,
            free_fly: false,
            own_burning: false,
            chat_style: ChatStyle::default(),
            fire_ticks: 0.0,
            portal: PortalTimer::default(),
            sleep_fade: SleepTimer::default(),
            vignette: VIGNETTE_START,
            input: Input::default(),
            grabbed: false,
            clicker: Clicker::default(),
            hand: HandState::default(),
            fov_ease: FovEase::default(),
            view_bob: ViewBob::default(),
            view_hurt: ViewHurt::default(),
            clicks: 0,
            attack_held: false,
            use_clicks: 0,
            use_held: false,
            drops: 0,
            blockers: Vec::new(),
            click_actions: Vec::new(),
            pick_boxes: Vec::new(),
            outline_boxes: Vec::new(),
            camera_scratch: Vec::new(),
            cracks: Vec::new(),
            ambient: Ambient::default(),
            ambient_sounds: Vec::new(),
            credits: false,
            tile_view: TileView::default(),
            broken: Vec::new(),
            mesh_queue: MeshQueue::default(),
            #[cfg(feature = "frame-log")]
            frame_log: crate::framelog::FrameLog::from_env(),
            #[cfg(feature = "frame-log")]
            latency_log: crate::latency::LatencyLog::from_env(),
            hud: Hud::new(BitmapFont::from_atlas(&[])),
            tab_completion: TabCompletion::default(),
            font: BitmapFont::from_atlas(&[]),
            containers: ContainerUi::new(),
            local_windows: LocalWindows::default(),
            flights: Flights::default(),
            local_use: None,
            container_shown: false,
            clipboard: crate::clipboard::SystemClipboard::new(),
            item_icons: Arc::default(),
            menu: {
                let mut menu = Menu::new(&options.name);
                menu.set_direct_address(saved_address(&game_options.last_server));
                if crate::safe_mode::active() {
                    menu.show_notice(&crate::safe_mode::NOTICE);
                } else if options.benchmark.is_none()
                    && let Some(notice) = crate::gpu_recovery::take_notice()
                {
                    menu.show_notice(notice);
                }
                if options.modern {
                    menu.set_version(mako_protocol::ProtocolVersion::V1_21_11);
                }
                menu
            },
            modern: options.modern.then(crate::v774_shell::Shell::start),
            hosted: None,
            hosted_cursor: None,
            in_game: false,
            session_started_at: now,
            connecting: None,
            waiting_for_spawn: None,
            server: None,
            lang: Arc::new(Translations::default()),
            entity_view: FxHashMap::default(),
            use_draw: FxHashMap::default(),
            entity_buckets: EntityBuckets::default(),
            custom_labels: CustomLabelCache::default(),
            label_scratch: LabelLayout::default(),
            mob_crowd: MobCrowd::default(),
            pack_sky: PackSky::new(Vec::new()),
            own_death: 0.0,
            animator: Animator::default(),
            projectiles: Projectiles::default(),
            skins_loaded: false,
            mobs_loaded: false,
            glint_clock: 0.0,
            map_slots: MapSlots::default(),
            needles: Needles::default(),
            spawn_point: None,
            skins: Arc::new(Skins::new(cache_dir())),
            skin_mesher: None,
            skin_mesh_queue: VecDeque::new(),
            cosmetics_sync,
            health: None,
            max_health: MAX_HEALTH,
            saturation: 5.0,
            air: MAX_AIR,
            absorption: 0.0,
            score: 0,
            experience: None,
            gamemode: 0,
            vehicle: None,
            camera_entity: None,
            sleeping: None,
            leave_bed: false,
            shift: false,
            ctrl: false,
            alt: false,
            perspective: Perspective::First,
            self_model: SelfModel::default(),
            player_name: options.name.clone(),
            launcher: options
                .session
                .is_some()
                .then(crate::launcher_link::LauncherLink::stdio),
            game_frames: 0,
            capture_requested: false,
            benchmark_shot_wait: None,
            screenshot_panel: ScreenshotPanel::system(publish_endpoint),
            screenshot_actions: ScreenshotActions::system(publish_endpoint),
            wallpaper: crate::wallpaper::Loader::default(),
            launcher_look: crate::launcher_look::Loader::default(),
            system_dark: None,
            theme_file_path: None,
            hud_theme_generation: 0,
            shader_packs: crate::shader_packs::ShaderPacks::default(),
            shaders_drawn: false,
            panorama_loaded: false,
            fps: 0,
            fps_shown: 0,
            chunk_updates: 0,
            hitboxes: false,
            chunk_borders: false,
            block_info: crate::block_info::BlockInfo::default(),
            f3_held: false,
            fps_frames: 0,
            fps_presented: 0,
            last_frame: now,
            last_logic: now,
            fps_since: now,
            frames: 0,
            session_stats: crate::telemetry::SessionStats::default(),
            error: None,
            settings,
            sounds,
            particles: Particles::new(),
            options_menu: OptionsMenu::new(),
            pack_menu: None,
            pack_browser: None,
            waypoint_menu: None,
            waypoints,
            waypoints_file,
            world_folder: None,
            pack_inventory: Vec::new(),
            pack_icons_dirty: false,
            local_packs: Vec::new(),
            server_pack: None,
            book_use: false,
            pack_prompt: None,
            pack_download: None,
            pack_requests: VecDeque::new(),
            game_options,
            limiter: FrameLimiter::default(),
            logic_limiter: FrameLimiter::default(),
            skip_logic: false,
            window_activity: WindowActivity::default(),
            background: false,
            loose_ahead: 0.0,
            turn_trace: crate::turn_trace::TurnTrace::from_env(),
            frame_stats,
            perf: None,
            perf_env,
            perf_failed: false,
            world_start: None,
            difficulty: None,
            server_reduced_debug: false,
            music_context: None,
            day: DayClock::default(),
            server_day: None,
            cloud_ticks: 0.0,
            torch_flicker: mako_render::TorchFlicker::new(0x4D41_4B4F_464C_494B),
            eye_fog: mako_render::daylight::EyeFog::default(),
            dimension: Dimension::default(),
            flat_world: false,
            chat_history: ChatHistory::default(),
            weather: WeatherState::default(),
            rain_cache: RainCache::default(),
            mods,
            mod_menu,
            import_offered: false,
            import_offer_source: None,
            potions: Potions::default(),
            hud_layout: Vec::new(),
            // No folder means no Peakstone mods, which is what a benchmark run wants.
            peakstone: crate::peakstone_mods::PeakstoneMods::new(
                mako_mods::config_dir()
                    .filter(|_| options.benchmark.is_none())
                    .map(|dir| dir.join("peakstone")),
            ),
            peakstone_job: None,
            held_codes: Vec::new(),
            assets,
            early_gpu,
        }
    }

    pub fn finish(self) -> Result<()> {
        let (width, height) = self.gfx.as_ref().map_or((0, 0), |gfx| gfx.renderer.size());
        let options = &self.game_options;
        crate::telemetry::clean_exit(
            &self.session_stats,
            crate::telemetry::SessionView {
                render_distance: options.render_distance,
                width,
                height,
                render_scale: options.render_scale,
                motion_blur: self.mods.visual.motion_blur.is_some(),
                fps_limit: options.fps_limit().unwrap_or(0),
                vsync: options.vsync,
                low_latency: options.low_latency,
                fullscreen: options.fullscreen,
                fancy_graphics: options.fancy_graphics,
                smooth_lighting: options.smooth_lighting as u8,
                present_mode: self.gfx.as_ref().map_or("", |gfx| {
                    crate::telemetry::present_mode_name(gfx.renderer.present_mode())
                }),
            },
        );
        if let Some(error) = self.error {
            return Err(error);
        }
        if self.options.smoke {
            if self.frames < SMOKE_FRAMES {
                bail!("smoke test ended after {} frames", self.frames);
            }
            println!("smoke ok: {} frames", self.frames);
        }
        Ok(())
    }

    /// Has the picture behind the title screen decoded on worker threads while the game starts, so the first
    /// frame can already show it. The frame loop takes it over with `poll`.
    fn ask_for_menu_picture(&mut self, window: &Window) {
        let size = window.inner_size();
        let wants = MenuPictureWants::read(
            &self.mods,
            &mut self.theme_file_path,
            &mut self.system_dark,
            window,
            (size.width, size.height),
            self.in_game,
        );
        let themed = wants.look.enabled
            && (wants.look.file.is_some() || crate::launcher_look::chosen_file().is_some());
        let wallpaper = wants.wallpaper.filter(|_| !themed);
        self.launcher_look.ask(wants.look);
        self.wallpaper.ask(wallpaper);
    }

    fn create_gfx(&mut self, event_loop: &ActiveEventLoop) -> Result<Gfx> {
        crate::startup::mark("graphics setup begins");
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title(TITLE)
                        .with_visible(!self.options.smoke)
                        .with_inner_size({
                            let (w, h) = self
                                .frame_stats
                                .as_ref()
                                .and_then(|s| s.window)
                                .or_else(window_size_override)
                                .unwrap_or((1280, 720));
                            PhysicalSize::new(w, h)
                        }),
                )
                .context("cannot create window")?,
        );
        crate::startup::mark("window created");
        crate::telemetry::reached(crate::telemetry::Phase::Window);
        self.ask_for_menu_picture(&window);
        let display = display_server(&window);
        if !display.is_empty() {
            crate::telemetry::set_display_server(display);
        }
        let size = window.inner_size();
        let mut failure = None;
        let mut opened = None;
        let mut early_error = None;
        if let Some(early) = self.early_gpu.take() {
            match early.attach(
                window.clone(),
                (size.width, size.height),
                self.options.vsync && self.game_options.vsync,
                refresh_millihertz(&window),
            ) {
                Ok(gpu) => opened = Some(gpu),
                Err(error) => {
                    log::warn!("the early graphics device cannot be used: {error}");
                    early_error = Some(error);
                }
            }
        }
        let candidates = if opened.is_some() {
            Vec::new()
        } else {
            self.options.backends.clone()
        };
        for (attempt, &backends) in candidates.iter().enumerate() {
            if !EarlyGpu::worth_retrying(backends, early_error.as_ref()) {
                continue;
            }
            let instance = wgpu::Instance::new(
                wgpu::InstanceDescriptor {
                    backends,
                    flags: mako_render::instance_flags(),
                    ..wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window.clone()))
                }
                .with_env(),
            );
            let surface = match instance.create_surface(window.clone()) {
                Ok(surface) => surface,
                Err(error) => {
                    log::warn!("cannot create a {backends:?} surface: {error}");
                    failure = Some(anyhow::Error::new(error));
                    continue;
                }
            };
            crate::startup::mark("graphics instance and surface created");
            match pollster::block_on(Renderer::connect(
                &instance,
                surface,
                (size.width, size.height),
                self.options.vsync && self.game_options.vsync,
                refresh_millihertz(&window),
            )) {
                Ok(gpu) => {
                    if attempt > 0 {
                        log::warn!(
                            "graphics fell back to {:?} because {:?} did not start",
                            gpu.adapter_info().backend,
                            candidates[0]
                        );
                    }
                    opened = Some(gpu);
                    break;
                }
                Err(error) => {
                    log::warn!("cannot start the {backends:?} renderer: {error}");
                    failure = Some(error.into());
                }
            }
        }
        let failure = failure.or_else(|| early_error.map(anyhow::Error::new));
        let gpu = match (opened, failure) {
            (Some(gpu), _) => gpu,
            (None, Some(error)) => return Err(error),
            (None, None) => bail!("no graphics backend is available"),
        };
        crate::startup::mark("graphics device opened");
        crate::telemetry::set_gpu(gpu.adapter_info());
        crate::telemetry::reached(crate::telemetry::Phase::Device);
        crate::gpu_recovery::using(gpu.adapter_info().backend);
        let LoadedAssets {
            local_packs,
            assets,
            fallback,
            hd_capes,
        } = self.loaded_assets();
        crate::startup::mark("client assets ready");
        crate::telemetry::reached(crate::telemetry::Phase::Assets);
        self.local_packs = local_packs;
        let atlas = match (&assets, &fallback) {
            (Ok(assets), _) => &assets.atlas,
            (Err(error), Some(fallback)) => {
                log::warn!("cannot load 1.8.9 resources: {error}");
                fallback
            }
            (Err(error), None) => bail!("cannot load 1.8.9 resources: {error}"),
        };
        self.particles
            .set_tiles(mako_render::BlockTiles::new(atlas));
        let mut renderer = Renderer::from_opened(gpu, atlas)?;
        crate::startup::mark("renderer ready");
        crate::telemetry::reached(crate::telemetry::Phase::Renderer);
        crate::cosmetics::install_hd(&mut renderer, hd_capes);
        if self.frame_stats.is_some() {
            renderer.track_presents();
            renderer.set_gpu_timing(std::env::var_os("MAKO_GPU_TIMING").is_none_or(|v| v != "0"));
            log::info!("gpu timing: {}", renderer.gpu_timing_mode().name());
        }
        #[cfg(feature = "frame-log")]
        if self.latency_log.is_some() {
            renderer.track_presents();
        }
        let info = renderer.adapter_info();
        log::info!(
            "graphics adapter: {} ({:?}, {:?}, driver {} {})",
            info.name,
            info.backend,
            info.device_type,
            info.driver,
            info.driver_info
        );
        if info.device_type == wgpu::DeviceType::Cpu {
            log::warn!(
                "no graphics card in use: {} draws on the processor",
                info.name
            );
            crate::crash::note_software_renderer();
            self.menu.show_notice(&crate::software_renderer::NOTICE);
        }
        match assets {
            Ok(mut assets) => {
                self.tile_view = TileView::new(assets.tile_sheet.take(), &renderer);
                self.apply_assets(assets, &mut renderer);
                if !self.local_packs.is_empty() {
                    self.reload_pack_audio(self.local_packs.clone());
                }
            }
            Err(_) => {
                self.tile_view = TileView::load(atlas, &renderer);
                if let Some((gui, icons)) = load_gui_atlas() {
                    renderer.set_gui_atlas(&gui);
                    self.font = BitmapFont::from_atlas(&gui)
                        .with_unicode(crate::unicode_font::UnicodeFont::open(Vec::new()));
                    self.item_icons = Arc::new(icons.with_skins(self.skins.clone()));
                    self.particles.set_items(self.item_icons.clone());
                    self.hud = self.new_hud();
                }
                self.lang = Arc::new(crate::language::load_translations(&self.game_options.lang));
                self.sync_font_mode();
                self.skins_loaded = load_skins(&renderer);
                load_sky_textures(&mut renderer);
                load_weather_textures(&mut renderer);
                load_cloud_texture(&mut renderer);
                load_armour(&renderer);
                if !self.options.checker {
                    load_particle_assets(&mut renderer, atlas);
                }
                self.mobs_loaded = load_mobs(&renderer);
                load_shadow_texture(&mut renderer);
                self.panorama_loaded = load_panorama_textures(&mut renderer);
            }
        }
        crate::startup::mark("client assets uploaded");
        if let Some(target) = self.options.connect.clone() {
            let address = format!("{}:{}", target.host, target.port);
            self.menu.set_connected_server(&address);
            self.menu.page = Page::Connecting { target: address };
            self.start_connect(target);
        }
        let mut gfx = Gfx { window, renderer };
        self.apply_options_to(&mut gfx);
        Ok(gfx)
    }

    fn loaded_assets(&mut self) -> LoadedAssets {
        match self.assets.take().map(std::thread::JoinHandle::join) {
            Some(Ok(loaded)) => loaded,
            Some(Err(_)) | None => load_game_assets(
                &self.game_options.resource_packs,
                self.options.checker,
                &self.game_options.lang,
            ),
        }
    }

    fn apply_assets(&mut self, mut assets: ClientAssets, renderer: &mut Renderer) {
        self.pack_sky = PackSky::new(std::mem::take(&mut assets.packs));
        (
            self.font,
            self.item_icons,
            self.lang,
            self.skins_loaded,
            self.mobs_loaded,
            self.panorama_loaded,
        ) = assets.apply(renderer, self.skins.clone());
        self.particles.set_items(self.item_icons.clone());
        self.hud.set_font(self.font.clone());
        self.hud.items = self.item_icons.clone();
        self.hud.set_lang(self.lang.clone());
        self.sync_font_mode();
        self.pack_icons_dirty = true;
    }

    fn reload_pack_audio(&mut self, packs: Vec<ResourcePack>) {
        self.sounds = Sounds::new(self.sounds.volumes().clone(), !self.options.smoke, packs);
        self.music_context = None;
    }

    /// Hands the window to a 1.21.11 game once its assets and join are ready.
    fn poll_modern(&mut self) {
        let Some(polled) = self
            .modern
            .as_mut()
            .and_then(crate::v774_shell::Shell::poll)
        else {
            return;
        };
        let game = match polled {
            crate::v774_shell::Polled::Failed(reason) => {
                log::info!("1.21.11 start failed: {reason}");
                self.menu.page = Page::Disconnected {
                    kind: DisconnectKind::Failed,
                    reason,
                };
                return;
            }
            crate::v774_shell::Polled::Start(game) => game,
        };
        let mut game = game;
        let Some(Gfx { window, renderer }) = self.gfx.take() else {
            self.return_assets(game);
            return;
        };
        let started = Instant::now();
        match game.attach(Arc::clone(&window), renderer) {
            Ok(()) => {
                log::info!(
                    "1.21.11 took the window in {} ms",
                    started.elapsed().as_millis()
                );
                self.menu.page = Page::Title;
                self.hosted = Some(game);
            }
            Err(failed) => {
                let (error, renderer) = *failed;
                self.gfx = Some(Gfx { window, renderer });
                self.return_assets(game);
                self.menu.page = Page::Disconnected {
                    kind: DisconnectKind::Failed,
                    reason: format!("{error:#}"),
                };
            }
        }
    }

    fn return_assets(&mut self, game: Box<crate::v774_game::Game>) {
        let (_, assets) = game.detach();
        if let Some(shell) = &mut self.modern {
            shell.give_back(assets);
        }
    }

    /// Back to the title screen when the hosted 1.21.11 game ends: its
    /// renderer gets the 1.8.9 textures again through the resource pack
    /// reload, and the options are applied as after a settings change.
    fn after_hosted(&mut self, event_loop: &ActiveEventLoop) {
        let Some(exit) = self.hosted.as_mut().and_then(|game| game.take_exit()) else {
            return;
        };
        let Some(game) = self.hosted.take() else {
            return;
        };
        let started = Instant::now();
        let (gfx, assets) = game.detach();
        if let Some(shell) = &mut self.modern {
            shell.give_back(assets);
        }
        // The world, its server and its renderer data are gone: hand the freed
        // pages back before the title screen textures load, so those reuse them.
        mako_sysmem::release_freed_memory();
        let left = started.elapsed().as_millis();
        if let Some((window, renderer)) = gfx {
            let (width, height) = renderer.size();
            let scale = self.gui_scale(width, height);
            if let Some((x, y)) = self.hosted_cursor.take() {
                self.menu.set_cursor(x as f32 / scale, y as f32 / scale);
            }
            self.gfx = Some(Gfx { window, renderer });
            if let Err(error) = self.reload_packs(self.local_packs.clone()) {
                log::warn!("cannot restore the title screen textures: {error:#}");
            }
            self.apply_options();
            self.reupload_icons();
        }
        // Drop what the texture reload left behind as well.
        mako_sysmem::release_freed_memory();
        log::info!(
            "1.21.11 left in {left} ms, title screen restored in {} ms",
            started.elapsed().as_millis()
        );
        let now = Instant::now();
        self.last_frame = now;
        self.last_logic = now;
        match exit {
            crate::v774_game::Exit::Quit => event_loop.exit(),
            crate::v774_game::Exit::Menu(None) => self.menu.page = Page::Title,
            crate::v774_game::Exit::Menu(Some(reason)) => {
                let reason = reason
                    .strip_prefix("disconnected: ")
                    .unwrap_or(&reason)
                    .to_string();
                let reason = vanilla_disconnect_text(&reason);
                let reason = chat::sign_text(&chat::parse(&reason, &self.lang), 2048);
                log::info!("disconnected: {reason}");
                self.menu.page = Page::Disconnected {
                    kind: DisconnectKind::Lost,
                    reason,
                };
            }
        }
    }

    /// The hosted game draws its item icons into the same cells as the menus' pictures.
    fn reupload_icons(&mut self) {
        self.menu.reupload_icons();
        self.mod_menu.reupload_icons();
        self.pack_icons_dirty = true;
        if let Some(browser) = &mut self.pack_browser {
            browser.mark_icons_dirty();
        }
    }

    fn reload_packs(&mut self, packs: Vec<ResourcePack>) -> Result<()> {
        let mut assets =
            ClientAssets::load(packs.clone(), self.options.checker, &self.game_options.lang)?;
        let Some(mut gfx) = self.gfx.take() else {
            bail!("graphics are unavailable");
        };
        let upload = gfx.renderer.set_block_atlas(&assets.atlas);
        if upload.is_ok() {
            self.particles
                .set_tiles(mako_render::BlockTiles::new(&assets.atlas));
            self.tile_view = TileView::new(assets.tile_sheet.take(), &gfx.renderer);
            self.apply_assets(assets, &mut gfx.renderer);
            self.reload_pack_audio(packs);
        }
        self.gfx = Some(gfx);
        upload?;
        Ok(())
    }

    fn apply_options_to(&self, gfx: &mut Gfx) {
        let options = &self.game_options;
        gfx.renderer.set_vsync(self.options.vsync && options.vsync);
        gfx.renderer.set_low_latency(options.low_latency);
        gfx.renderer
            .set_render_distance(Some(u32::from(self.view_chunks())));
        gfx.renderer.set_brightness(options.gamma);
        apply_video_options(&mut gfx.renderer, options);
        let want_fs = options.fullscreen || self.frame_stats.as_ref().is_some_and(|s| s.fullscreen);
        let wanted = want_fs.then(|| fullscreen_mode(&gfx.window, options.fullscreen_mode));
        let changed =
            fullscreen_kind(gfx.window.fullscreen().as_ref()) != fullscreen_kind(wanted.as_ref());
        if !self.options.smoke && changed {
            gfx.window.set_fullscreen(wanted);
            if want_fs && gfx.window.fullscreen().is_none() {
                gfx.window
                    .set_fullscreen(Some(Fullscreen::Borderless(None)));
            }
        }
        gfx.renderer.set_fullscreen(want_fs);
    }

    fn sync_font_mode(&self) {
        self.font.set_unicode_forced(
            self.game_options.force_unicode_font || self.lang.needs_unicode_font(),
        );
    }

    fn apply_options(&mut self) {
        self.sync_font_mode();
        crate::tooltip::set_advanced(self.game_options.advanced_item_tooltips);
        self.camera.fov_y = self.game_options.fov_radians();
        if let Some(mut gfx) = self.gfx.take() {
            self.apply_options_to(&mut gfx);
            self.gfx = Some(gfx);
        }
    }

    fn toggle_advanced_tooltips(&mut self) {
        let on = !self.game_options.advanced_item_tooltips;
        self.game_options.advanced_item_tooltips = on;
        crate::tooltip::set_advanced(on);
        let (key, fallback) = if on {
            ("debug.advanced_tooltips.on", "Advanced tooltips: shown")
        } else {
            ("debug.advanced_tooltips.off", "Advanced tooltips: hidden")
        };
        let prefix = self.lang.get("debug.prefix").unwrap_or("[Debug]:");
        let message = self.lang.get(key).unwrap_or(fallback);
        let line = format!("\u{a7}e{prefix}\u{a7}r {message}");
        self.hud.push_chat(
            chat::legacy(&line, mako_render::rgb(0xffffff)),
            1,
            Instant::now(),
        );
        self.save_options();
    }

    fn save_options(&mut self) {
        if let Err(error) = self
            .game_options
            .save(crate::safe_mode::options_save_path(options_path()).as_deref())
        {
            log::warn!("cannot save options: {error}");
        }
        self.send_client_settings();
    }

    fn send_client_settings(&mut self) {
        let settings = self.client_settings();
        if let Some(net) = &mut self.net
            && let Err(error) = net.set_client_settings(settings)
        {
            log::warn!("{error:#}");
        }
    }

    fn client_settings(&self) -> ClientSettingsConfig {
        let options = &self.game_options;
        ClientSettingsConfig {
            locale: options.locale().to_string(),
            view_distance: crate::net::protocol_view_distance(options.render_distance),
            chat_mode: options.chat_mode(),
            chat_colors: options.chat_colors,
            skin_parts: options.skin_parts_byte(),
        }
    }

    fn gui_scale(&self, width: u32, height: u32) -> f32 {
        scale_for(width, height, self.game_options.gui_scale)
    }

    fn connect_target(&self, mut target: Target) -> Target {
        target.view_distance = Some(self.game_options.render_distance);
        target.client_settings = Some(self.client_settings());
        target.record_packets = self.options.record_packets || self.game_options.record_packets;
        target.with_session(self.options.session.clone())
    }

    fn start_connect(&mut self, target: Target) {
        let target = self.connect_target(target);
        let (sender, receiver) = channel();
        self.server = Some(format!("{}:{}", target.host, target.port));
        self.player_name = target.name.clone();
        log::info!("connecting to {}:{}", target.host, target.port);
        std::thread::spawn(move || {
            let _ = sender.send(NetSession::connect(&target));
        });
        self.connecting = Some(receiver);
    }

    fn poll_connect(&mut self) {
        let Some(receiver) = &self.connecting else {
            return;
        };
        match receiver.try_recv() {
            Ok(Ok(net)) => {
                self.connecting = None;
                self.net = Some(net);
                self.waiting_for_spawn = Some(Instant::now());
                self.enter_game();
                self.menu.page = Page::LoadingTerrain {
                    target: self.server.clone().unwrap_or_default(),
                };
                let address = self.server.clone().unwrap_or_default();
                if let Some(name) = self
                    .mod_menu
                    .profile_server_joined(&address, &mut self.mods)
                {
                    self.local_chat(&format!("Mako profile {name} for this server."));
                }
                if let Some(note) = self.net.as_ref().and_then(NetSession::recording_start_note) {
                    self.recording_chat(&note);
                }
            }
            Ok(Err(error)) => {
                self.connecting = None;
                let reason = match error.downcast_ref::<mako_protocol::Error>() {
                    Some(mako_protocol::Error::LoginDisconnected(reason)) => {
                        chat::plain(&chat::parse(reason, &self.lang))
                    }
                    Some(mako_protocol::Error::EncryptionRequired) => {
                        "This server requires a Minecraft account. Sign in to Microsoft in the launcher, then start the client again.".into()
                    }
                    _ => friendly_connect_error(&error, self.server.as_deref().unwrap_or_default())
                        .unwrap_or_else(|| format!("{error:#}")),
                };
                log::info!("connection failed: {reason}");
                self.menu.page = Page::Disconnected {
                    kind: DisconnectKind::Failed,
                    reason,
                };
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.connecting = None;
                self.menu.page = Page::Disconnected {
                    kind: DisconnectKind::Failed,
                    reason: "Connection attempt failed".into(),
                };
            }
        }
    }

    fn new_hud(&self) -> Hud {
        let mut hud = Hud::new(self.font.clone());
        hud.items = self.item_icons.clone();
        hud.set_lang(self.lang.clone());
        hud.set_chat_settings(ChatSettings::new(&self.game_options, self.mods.ui.chat));
        hud.local = self.sandbox.is_some();
        hud.hud_theme = self.mods.config.hud_theme;
        hud
    }

    /// What the player is doing now, for the statistics.
    fn activity(&self) -> crate::telemetry::Activity {
        use crate::telemetry::Activity;
        if !self.in_game {
            Activity::Menu
        } else if self.net.is_some() {
            Activity::Multiplayer
        } else {
            Activity::Singleplayer
        }
    }

    fn enter_game(&mut self) {
        self.in_game = true;
        self.peakstone.reload(&self.font);
        self.peakstone.world_joined();
        self.session_started_at = Instant::now();
        self.hud = self.new_hud();
        self.hud.set_lang(self.lang.clone());
        self.hud.server_ui.set_local_name(&self.player_name);
        self.hud.server_ui.set_nick(self.mods.nick());
        if self.net.is_none() {
            self.world
                .players
                .apply(PlayerListUpdate::Add(vec![PlayerInfo {
                    uuid: LOCAL_PLAYER_UUID,
                    name: self.player_name.clone(),
                    properties: Vec::new(),
                    gamemode: 0,
                    ping: 0,
                    display_name: None,
                    textures: None,
                }]));
        }
        self.perspective = Perspective::First;
        self.game_frames = 0;
        self.capture_requested = false;
        if let Some(capture) = &self.options.capture {
            self.hud.server_ui.set_tab_down(capture.hold_tab);
            self.perspective = capture.perspective;
        }
        self.health = None;
        self.max_health = MAX_HEALTH;
        self.saturation = 5.0;
        self.air = MAX_AIR;
        self.absorption = 0.0;
        self.score = 0;
        self.experience = None;
        self.gamemode = 0;
        self.own_burning = false;
        self.particles.own_potion = Default::default();
        self.vehicle = None;
        self.camera_entity = None;
        self.map_slots.clear();
        self.sleeping = None;
        self.containers.reset();
        self.container_shown = false;
        self.open_screen(Screen::Playing);
    }

    fn enter_demo(&mut self) {
        self.reset_world();
        self.server = None;
        self.world = demo_world();
        self.sim.spawn(SPAWN.0, SPAWN.1, SPAWN.2, SPAWN.3, SPAWN.4);
        self.sim.sync_camera(&mut self.camera);
        if self
            .frame_stats
            .as_ref()
            .is_some_and(|s| s.scene == Scene::Heavy)
        {
            spawn_heavy(&mut self.world);
            self.animator.track(&self.world.entities);
        }
        self.mesh_queue.push(&section_positions(&self.world));
        self.enter_game();
        log::info!("entered the demo world");
    }

    fn enter_benchmark(&mut self, event_loop: &ActiveEventLoop) {
        match crate::benchmark::fresh_world() {
            Ok((saves, folder)) => {
                self.enter_world_in(&saves, &folder);
                if !self.in_game {
                    self.fail_benchmark(
                        event_loop,
                        anyhow::anyhow!("cannot open the benchmark world"),
                    );
                }
            }
            Err(error) => self.fail_benchmark(event_loop, error),
        }
    }

    fn fail_benchmark(&mut self, event_loop: &ActiveEventLoop, error: anyhow::Error) {
        log::error!("benchmark failed: {error:#}");
        let result = self
            .options
            .benchmark
            .as_ref()
            .and_then(|b| b.result.as_deref());
        if let Err(write) = crate::benchmark::save_error(&format!("{error:#}"), result) {
            log::warn!("{write:#}");
        }
        self.error = Some(error);
        event_loop.exit();
    }

    fn enter_world(&mut self, folder: &str) {
        self.enter_world_in(&Saves::new(singleplayer_dir()), folder);
    }

    fn enter_world_in(&mut self, saves: &Saves, folder: &str) {
        self.wait_for_saves();
        let started = Instant::now();
        let opened = saves
            .open_assigning_id(folder)
            .and_then(|(meta, store, assigned)| {
                let dir = saves.dir(folder)?;
                Ok((meta, store, dir, assigned))
            });
        let (meta, store, save_dir, assigned_id) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                log::warn!("cannot open the world {folder}: {error}");
                self.menu.show_world_error(error.to_string());
                return;
            }
        };
        let saved = read_tiles(&save_dir).and_then(|tiles| Ok((tiles, read_player(&save_dir)?)));
        let (saved_tiles, player_data) = match saved {
            Ok(saved) => saved,
            Err(error) => {
                log::warn!("cannot open the world {folder}: {error}");
                self.menu
                    .show_world_error(format!("Cannot open the world: {error}"));
                return;
            }
        };
        let save = match WorldSave::start(
            save_dir.clone(),
            meta.clone(),
            store.clone(),
            Instant::now(),
        ) {
            Ok(save) => save,
            Err(error) => {
                log::warn!("cannot start saving the world {folder}: {error}");
                self.menu
                    .show_world_error("Cannot start the save thread".into());
                return;
            }
        };
        let resume = meta.player.filter(|_| !player_data.dead);
        let terrain = meta.terrain();
        let surface = Arc::new(WorldSurface::new(terrain, &store));
        let view = self.options.benchmark.as_ref().and_then(|b| b.view);
        let start = match view {
            Some(view) => Some(benchmark_start(&terrain, view)),
            None => resume.map(|player| [player.x, player.y, player.z]),
        };
        let (session, world, spawn) = sandbox::open(terrain, store, start);
        self.reset_world();
        self.difficulty = Some(meta.difficulty.id());
        self.flat_world = meta.world_type == mako_integrated_server::WorldType::Flat;
        if let Some(benchmark) = &self.options.benchmark {
            self.mobs = Mobs::seeded(crate::survival::Rng::new(crate::benchmark::SEED as u64));
            if !benchmark.mobs {
                self.mobs.set_spawning(false);
            }
        }
        if let Some(gfx) = &mut self.gfx {
            gfx.renderer.set_lod_source(Some(surface));
        }
        self.server = None;
        self.world = world;
        let world_spawn = session.spawn();
        self.sandbox = Some(session);
        self.world_save = Some(save);
        self.world_folder = Some(folder.to_string());
        if assigned_id {
            self.move_folder_waypoints(folder, &meta.id);
        }
        self.world_pause_saved = false;
        let (yaw, pitch) = match view {
            Some(view) => (view.yaw, view.pitch),
            None => resume.map_or((0.0, 0.0), |p| (p.yaw, p.pitch)),
        };
        self.sim.spawn(spawn[0], spawn[1], spawn[2], yaw, pitch);
        self.sim.sync_camera(&mut self.camera);
        self.mesh_queue.push(&section_positions(&self.world));
        self.enter_game();
        let mode = match meta.game_mode {
            GameMode::Survival => survival::Mode::Survival,
            GameMode::Creative => survival::Mode::Creative,
        };
        let start = meta
            .player
            .is_some()
            .then(|| u64::try_from(meta.time_of_day).unwrap_or_default());
        let mut survival = Survival::new(mode, world_spawn, start);
        survival.set_keep_inventory(meta.rules.keep_inventory);
        survival.set_daylight_cycle(meta.rules.daylight_cycle);
        if !meta.rules.mob_spawning {
            self.mobs.set_spawning(false);
        }
        survival.restore(&mut self.world, &player_data);
        survival.restore_tiles(&saved_tiles);
        if meta.bonus_chest && meta.player.is_none() {
            let mut dirty = Vec::new();
            let mut rng = crate::survival::Rng::new(meta.seed as u64);
            crate::survival::place_bonus_chest(
                &mut self.world,
                survival.tiles_mut(),
                world_spawn,
                &mut rng,
                &mut dirty,
            );
            self.mesh_queue.push(&dirty);
        }
        let columns: Vec<_> = self
            .world
            .columns()
            .map(|(pos, _)| (pos.x, pos.z))
            .collect();
        for chunk in columns {
            survival.tiles().restore_signs(&mut self.world, chunk);
        }
        self.containers.set_local(true);
        self.survival = Some(survival);
        if let Some(saved) = &player_data.mobs {
            self.mobs.restore(saved);
        }
        let loaded: Vec<(i32, i32)> = self
            .world
            .columns()
            .map(|(pos, _)| (pos.x, pos.z))
            .collect();
        for chunk in loaded {
            self.mobs.populate(&self.world, chunk);
        }
        let mut ticks = BlockTicks::new(&mut self.world, meta.generator);
        for (pos, _) in self.world.columns() {
            ticks.adopt_column(&self.world, *pos);
        }
        self.block_ticks = Some(ticks);
        self.set_local_gamemode(mode);
        if view.is_some_and(|view| view.lift > 0.0) {
            self.sim.player.abilities.flying = true;
        }
        let mut timer = crate::world_start::WorldStart::new(started);
        timer.opened(Instant::now());
        self.world_start = Some(timer);
        log::info!("entered the world {folder}");
    }

    fn enter_default_world(&mut self) {
        let saves = Saves::new(singleplayer_dir());
        let folder = saves
            .list()
            .into_iter()
            .find(|entry| entry.meta.is_ok())
            .map(|entry| entry.folder)
            .or_else(|| {
                saves
                    .create("New World", random_seed(), GameMode::Survival, now_ms())
                    .ok()
                    .map(|(folder, _)| folder)
            });
        match folder {
            Some(folder) => self.enter_world(&folder),
            None => self
                .menu
                .show_world_error("Cannot create a world: no folder for saves".into()),
        }
    }

    fn save_world(&mut self, force: bool) {
        let Some(save) = &mut self.world_save else {
            return;
        };
        let player = &self.sim.player;
        let sample = PlayerSample {
            position: [player.x, player.y, player.z],
            yaw: player.yaw,
            pitch: player.pitch,
            time_of_day: self
                .survival
                .as_ref()
                .map_or(self.day.time() as i64, |survival| {
                    survival.total_ticks() as i64
                }),
        };
        let mut data = self
            .survival
            .as_ref()
            .map_or_else(PlayerData::default, |survival| {
                survival.snapshot(&self.world, sample.position)
            });
        data.mobs = Some(self.mobs.saved(sample.position));
        let tiles = self
            .survival
            .as_ref()
            .map_or_else(SavedTiles::default, |survival| survival.saved_tiles());
        let mut fallback = ChunkStore::default();
        let (evicted, mirror) = match self.sandbox.as_mut() {
            Some(session) => (session.take_evicted(), session.saved_mut()),
            None => (Vec::new(), &mut fallback),
        };
        save.capture(
            &mut self.world,
            sample,
            (data, tiles),
            now_ms(),
            Instant::now(),
            crate::saves::Carry {
                force,
                evicted,
                mirror,
            },
        );
    }

    fn close_world_save(&mut self) {
        if self.world_save.is_none() {
            return;
        }
        if let Some(survival) = self.survival.as_mut() {
            let owed = self.local_windows.close_for_save(
                &mut self.containers,
                &mut self.world,
                survival,
                &self.sim.player,
            );
            let p = &self.sim.player;
            survival.award_fraction(&mut self.world, [p.x, p.y + 0.5, p.z], owed);
        }
        self.save_world(true);
        if let Some(save) = self.world_save.take() {
            self.saves_in_flight.push(save.close());
        }
    }

    fn wait_for_saves(&mut self) {
        for flush in self.saves_in_flight.drain(..) {
            flush.wait();
        }
    }

    fn reap_saves(&mut self) {
        if !self.saves_in_flight.iter().any(SaveFlush::is_finished) {
            return;
        }
        let (done, running): (Vec<_>, Vec<_>) = std::mem::take(&mut self.saves_in_flight)
            .into_iter()
            .partition(SaveFlush::is_finished);
        self.saves_in_flight = running;
        for flush in done {
            flush.wait();
        }
        self.menu.refresh_worlds();
    }

    fn set_local_gamemode(&mut self, mode: survival::Mode) {
        let gamemode = match mode {
            survival::Mode::Survival => 0,
            survival::Mode::Creative => 1,
        };
        self.gamemode = gamemode;
        self.health = (gamemode == 0).then_some(MAX_HEALTH);
        self.containers
            .set_creative(gamemode == 1, &mut self.world.inventory);
        self.sim.set_gamemode(gamemode);
    }

    fn recording_chat(&mut self, note: &str) {
        let line = format!("\u{a7}e[Mako]\u{a7}r {note}");
        self.hud.push_chat(
            chat::legacy(&line, mako_render::rgb(0xffffff)),
            1,
            Instant::now(),
        );
    }

    fn reset_world(&mut self) {
        if let Some(note) = self.net.as_ref().and_then(NetSession::recording_stop_note) {
            self.recording_chat(&note);
        }
        if let Some(net) = self.net.take() {
            teardown::drop_later(net);
        }
        self.mod_menu.profile_server_left();
        if let Some(sandbox) = self.sandbox.take() {
            teardown::drop_later(sandbox);
        }
        self.world_start = None;
        if let Some(gfx) = &mut self.gfx {
            gfx.renderer.set_lod_source(None);
        }
        self.survival = None;
        self.local_windows.reset();
        self.flights.clear();
        self.containers.set_local(false);
        self.mobs.clear();
        self.block_ticks = None;
        self.pack_prompt = None;
        self.pack_download = None;
        self.pack_requests.clear();
        self.pack_menu = None;
        self.pack_browser = None;
        self.waypoint_menu = None;
        self.pack_inventory.clear();
        self.options_menu = OptionsMenu::new();
        if self.server_pack.take().is_some()
            && let Err(error) = self.reload_packs(self.local_packs.clone())
        {
            log::warn!("cannot restore local resource packs: {error:#}");
            if let Err(error) = self.reload_packs(Vec::new()) {
                log::warn!("cannot restore default resources: {error:#}");
            } else {
                self.local_packs.clear();
            }
        }
        self.waiting_for_spawn = None;
        self.difficulty = None;
        self.server_reduced_debug = false;
        self.tab_completion.reset();
        self.containers.reset();
        self.container_shown = false;
        teardown::drop_later(std::mem::replace(&mut self.world, World::new()));
        self.mesh_queue.clear();
        self.sim = Sim::new();
        self.cinematic = Default::default();
        self.cinematic_mouse = [0.0; 2];
        self.cinematic_sample_pending = false;
        self.clicker = Clicker::default();
        self.free_fly = false;
        self.entity_view.clear();
        self.use_draw.clear();
        self.entity_buckets.clear();
        self.custom_labels.clear();
        self.animator.clear();
        self.projectiles.clear();
        self.sounds.reset();
        self.particles.clear();
        self.self_model.clear();
        self.view_bob.reset();
        self.view_hurt.reset();
        self.portal.reset();
        self.sleep_fade.reset();
        self.vignette = VIGNETTE_START;
        self.day = DayClock::default();
        self.server_day = None;
        self.dimension = Dimension::default();
        self.flat_world = false;
        self.weather.clear();
        self.credits = false;
        self.ambient.clear();
        self.rain_cache.clear();
        self.mods.leave_server();
        self.potions.clear();
        if let Some(gfx) = &mut self.gfx {
            gfx.renderer.world_mut().clear();
            gfx.renderer.boxes_mut().clear();
            gfx.renderer.entities_mut().clear();
            gfx.renderer.shadows_mut().clear();
        }
    }

    fn quit_to_title(&mut self) {
        if self.icon_leave.is_some() {
            return;
        }
        if self.sandbox.is_some() && self.world_save.is_some() && self.gfx.is_some() {
            self.icon_leave = Some(0);
            self.request_screenshot();
        } else {
            self.leave_game(Page::Title);
        }
    }

    fn finish_icon_leave(&mut self, waited: u8) {
        let shot = self.gfx.as_mut().and_then(|g| g.renderer.take_screenshot());
        if shot.is_none() && waited < ICON_WAIT_FRAMES {
            self.icon_leave = Some(waited + 1);
            return;
        }
        if let (Some(shot), Some(save)) = (shot, &self.world_save)
            && let Err(error) = crate::world_icon::save(save.dir(), &shot)
        {
            log::warn!("{error:#}");
        }
        self.leave_game(Page::Title);
    }

    fn leave_game(&mut self, page: Page) {
        self.icon_leave = None;
        self.close_world_save();
        let was_local = self.sandbox.is_some();
        self.menu
            .set_reconnect_allowed(!was_local && self.mods.reason(mako_mods::RECONNECT).is_none());
        let was_online = self.net.is_some();
        self.mod_menu.finish_edit(&self.mods);
        self.reset_world();
        self.in_game = false;
        self.peakstone.world_left();
        self.peakstone.save();
        self.mod_menu.close();
        self.hud.screen = Screen::Playing;
        self.set_grab(false);
        self.menu.close_worlds();
        match page {
            Page::Servers { .. } if was_local => self.menu.page = Page::Title,
            Page::Servers { .. } if was_online => self.menu.open_servers(&self.lang),
            Page::Servers { .. } => self.menu.page = Page::Title,
            other => self.menu.page = other,
        }
    }

    fn menu_event(&mut self, event: MenuEvent, event_loop: &ActiveEventLoop) {
        match event {
            MenuEvent::Connect(target) => {
                let last = self.menu.direct_address().to_string();
                if self.game_options.last_server != last {
                    self.game_options.last_server = last;
                    self.save_options();
                }
                if self.modern.is_some() {
                    let target = self.connect_target(target);
                    self.menu.page = Page::Connecting {
                        target: format!("{}:{}", target.host, target.port),
                    };
                    if let Some(shell) = &mut self.modern {
                        shell.connect(target);
                    }
                } else {
                    self.start_connect(target)
                }
            }
            MenuEvent::Singleplayer => match Target::parse("127.0.0.1", &self.options.name) {
                Ok(player) => {
                    let player = self.connect_target(player);
                    if let Some(shell) = &mut self.modern {
                        shell.open_worlds(player);
                    }
                }
                Err(error) => log::warn!("cannot open the 1.21.11 worlds: {error:#}"),
            },
            MenuEvent::PlayWorld(folder) => self.enter_world(&folder),
            MenuEvent::Copy(text) => {
                mako_inventory::text_edit::Clipboard::set(&mut self.clipboard, &text);
            }
            MenuEvent::Quit => event_loop.exit(),
            MenuEvent::CancelConnect => {
                if let Some(shell) = &mut self.modern {
                    shell.cancel();
                }
                self.connecting = None;
                if self.waiting_for_spawn.is_some() {
                    self.leave_game(Page::Servers { selected: None });
                }
            }
            MenuEvent::Options => self.options_menu.open(false, None),
            MenuEvent::Store => self.mod_menu.open_store(),
            MenuEvent::Themes => self.mod_menu.open_themes(),
            MenuEvent::Mods => self.mod_menu.open(crate::mod_menu::Page::Mods),
            MenuEvent::Locker => self.mod_menu.open_locker(),
            MenuEvent::Import => {
                if let Some(source) = self.import_offer_source.take() {
                    self.mod_menu.set_options(&self.game_options);
                    self.mod_menu.quick_import(source, &self.mods);
                    self.mod_menu.open_import();
                }
            }
            MenuEvent::Accounts => self.request_accounts(),
            MenuEvent::SwitchAccount(account) => {
                let sent = match &mut self.launcher {
                    Some(link) => link.switch(&account),
                    None => Err(crate::launcher_link::CLOSED.into()),
                };
                if let Err(message) = sent {
                    self.menu.account_failed(message);
                }
            }
            MenuEvent::AddAccount { code } => {
                let sent = match &mut self.launcher {
                    Some(link) => link.add_account(code),
                    None => Err(crate::launcher_link::CLOSED.into()),
                };
                if let Err(message) = sent {
                    self.menu.account_failed(message);
                }
            }
            MenuEvent::CancelAdd => {
                let sent = match &mut self.launcher {
                    Some(link) => link.cancel_add(),
                    None => Err(crate::launcher_link::CLOSED.into()),
                };
                if let Err(message) = sent {
                    self.menu.account_failed(message);
                }
            }
            MenuEvent::RemoveAccount(account) => {
                let sent = match &mut self.launcher {
                    Some(link) => link.remove(&account),
                    None => Err(crate::launcher_link::CLOSED.into()),
                };
                if let Err(message) = sent {
                    self.menu.account_failed(message);
                }
            }
            MenuEvent::ImportLater => {
                self.import_offer_source = None;
                if let Some(importer) = self.mod_menu.importer_mut() {
                    importer.mark_hint(HintState::Dismissed);
                }
            }
        }
    }

    fn offer_import(&mut self) {
        if self.import_offered
            || self.in_game
            || self.menu.page != Page::Title
            || crate::safe_mode::active()
        {
            return;
        }
        let options = self.game_options.to_text();
        let Some(importer) = self.mod_menu.importer_mut() else {
            return;
        };
        if !importer.scanned || importer.busy() {
            return;
        }
        self.import_offered = true;
        let Some(source) = importer.offer(&options, &self.mods.config) else {
            return;
        };
        let label = importer.sources[source].label();
        importer.mark_hint(HintState::Shown);
        self.import_offer_source = Some(source);
        self.menu
            .set_import_offer(Some(crate::importer::OFFER.replace("{label}", label)));
    }

    fn update_network(&mut self) -> Result<()> {
        let Some(net) = &mut self.net else {
            return Ok(());
        };
        net.set_pose(&self.sim.player);
        let mut changes = net.poll(&mut self.world)?;
        let now = Instant::now();
        for entries in std::mem::take(&mut changes.statistics) {
            self.hud.stats.apply(entries, now);
        }
        let replies = self.containers.apply(
            &mut self.world.inventory,
            std::mem::take(&mut changes.windows),
            &self.lang,
        );
        if let Err(error) = net.send_packets(replies) {
            log::warn!("{error:#}");
        }
        for (channel, data) in std::mem::take(&mut changes.plugin) {
            let replies = self.mods.receive(&channel, &data);
            if !replies.is_empty()
                && let Err(error) = net.send_packets(replies)
            {
                log::warn!("{error:#}");
            }
        }
        self.hud.server_ui.set_nick(self.mods.nick());
        if let Some(reason) = changes.disconnected {
            return Err(anyhow::anyhow!(reason));
        }
        animate_batch(&mut self.animator, &self.world.entities, &changes);
        for event in &mut changes.particles {
            if let ParticleEvent::Firework { entity, at, .. } = event
                && let Some(flown) = self.projectiles.position(*entity)
            {
                *at = flown;
            }
        }
        self.projectiles.sync(&self.world.entities);
        let own = net.own_entity_id();
        for &(id, event) in &changes.entity_events {
            if is_own_swing(id, event, own) {
                // A server swing of our own arm is a real swing: it plays and goes back to the
                // server like a click would (StrafePvP's join check waits for it).
                self.self_model.swing();
                net.send_swing()?;
            }
            if event == EntityEvent::Hurt {
                if own == Some(id) {
                    self.view_hurt.hurt();
                }
                self.mods.combo.hurt(id, own, now);
            }
            if event == EntityEvent::Death && own != Some(id) {
                let players_only = self
                    .mods
                    .config
                    .flag(mako_mods::KILL_SOUNDS, "players_only");
                if self.mods.kills.died(id, players_only, now)
                    && let Some((sound, volume)) = self.mods.kill_sound()
                {
                    self.sounds.local(sound, volume);
                }
            }
        }
        if let Some(dimension) = changes.dimension
            && let Some(gfx) = self.gfx.as_mut()
        {
            gfx.renderer
                .set_ambient_light(if dimension == -1 { 0.1 } else { 0.0 });
        }
        if changes.credits {
            self.credits = true;
        }
        if changes.respawned {
            self.credits = false;
            self.ambient.clear();
            self.mods.zoom.cancel();
            self.mods.cooldowns.reset();
            self.sim.respawn(changes.dimension.is_none());
            self.own_burning = false;
            self.vehicle = None;
            self.camera_entity = None;
            self.sleeping = None;
            self.max_health = MAX_HEALTH;
            self.health = Some(MAX_HEALTH);
            self.air = MAX_AIR;
            self.absorption = 0.0;
            self.score = 0;
            if matches!(self.hud.screen, Screen::Dead { .. }) {
                self.open_screen(Screen::Playing);
            }
        }
        if let Some(time_of_day) = changes.time_of_day {
            self.day.set(time_of_day);
            self.server_day = Some(time_of_day.unsigned_abs() / DAY_TICKS);
        }
        if let Some(spawn) = changes.spawn {
            self.spawn_point = Some(spawn);
        }
        for (reason, value) in std::mem::take(&mut changes.weather) {
            self.weather.apply_server_game_state(reason, value);
        }
        for pos in std::mem::take(&mut changes.lightning) {
            self.weather.strike(pos);
        }
        if let Some(flat) = changes.flat {
            self.flat_world = flat;
        }
        if let Some(dimension) = changes.dimension {
            let next = Dimension::from_id(dimension);
            if change_dimension(
                &mut self.dimension,
                next,
                &mut self.weather,
                &mut self.rain_cache,
            ) {
                self.sounds.stop_records();
            }
        }
        if let Some(hardcore) = changes.hardcore {
            self.hud.hardcore = hardcore;
        }
        if let Some(score) = changes.score {
            self.score = score;
        }
        if let Some(colour) = changes.own_potion {
            self.particles.own_potion.colour = colour;
        }
        if let Some(ambient) = changes.own_potion_ambient {
            self.particles.own_potion.ambient = ambient;
        }
        if let Some(flags) = changes.own_flags {
            self.particles.own_potion.invisible = flags & OWN_FLAG_INVISIBLE != 0;
            self.own_burning = flags & OWN_FLAG_BURNING != 0;
        }
        if changes.finished_use {
            self.clicker
                .complete_use(&mut self.world, self.gamemode == 1);
        }
        if let Some(difficulty) = changes.difficulty {
            self.difficulty = Some(difficulty);
        }
        if let Some(reduced_debug) = changes.reduced_debug {
            self.server_reduced_debug = reduced_debug;
        }
        if let Some(gamemode) = changes.gamemode {
            self.gamemode = gamemode & 7;
            let packets = self
                .containers
                .set_creative(self.gamemode == 1, &mut self.world.inventory);
            self.send_window_packets(packets);
            self.sim.set_gamemode(gamemode);
        }
        if let Some((base, modifiers)) = changes.movement_speed.take() {
            self.sim.player.movement_speed.replace(base, modifiers);
        }
        if let Some(max_health) = changes.max_health {
            self.max_health = max_health;
        }
        if let Some(vehicle) = changes.vehicle {
            let next =
                attached_vehicle(vehicle).filter(|id| self.world.entities.get(*id).is_some());
            if next.is_none()
                && let Some(top) = self
                    .vehicle
                    .and_then(|old| vehicle_top(&self.world.entities, old))
            {
                // Getting off puts the rider on top of the vehicle, not at its seat; servers
                // check the fall that follows (AstralMC's join check rides you on an item).
                self.sim.player.set_position(top[0], top[1], top[2]);
            }
            if self.vehicle.is_none() && next.is_some() && !changes.respawned {
                let key = self.game_options.keys.get(Action::Sneak).name();
                let json = format!("{{\"translate\":\"mount.onboard\",\"with\":[\"{key}\"]}}");
                self.hud.server_ui.action_bar.set(&json, &self.lang);
            }
            self.vehicle = next;
        }
        if self
            .vehicle
            .is_some_and(|id| self.world.entities.get(id).is_none())
        {
            self.vehicle = None;
        }
        if let Some(bed) = changes.bed {
            self.sleeping = bed;
        }
        if let Some(id) = changes.camera {
            let own = self.net.as_ref().map(NetSession::entity_id);
            self.camera_entity = (Some(id) != own).then_some(id);
        }
        if changes.book_open
            && self
                .world
                .inventory
                .held()
                .is_some_and(|stack| stack.item == crate::book::WRITTEN_BOOK)
        {
            self.open_held_book();
        }
        if let Some(position) = changes.sign_editor {
            self.open_sign_editor(position);
        }
        if let Some(experience) = changes.experience {
            self.containers.set_level(experience.1);
            self.experience = Some(experience);
        }
        if let Some(food) = changes.food {
            self.sim.player.food_level = food;
        }
        if let Some(health) = changes.health {
            self.health = Some(health);
        }
        if let Some(saturation) = changes.saturation {
            self.saturation = saturation;
        }
        if let Some(air) = changes.air {
            self.air = air;
        }
        if let Some(absorption) = changes.absorption {
            self.absorption = absorption;
        }
        let now = Instant::now();
        for &(id, amplifier, ticks) in &changes.effects {
            self.potions.applied(id, amplifier, ticks, now);
        }
        let own = self.own_position();
        for sound in &changes.sounds {
            self.sounds.net(sound, own);
        }
        for (collector, pickup) in std::mem::take(&mut changes.pickups) {
            self.flights.add_for(collector, pickup);
        }
        self.particles.hit_style = self.mods.visual.hit_particles;
        self.particles.apply(&changes.particles, own, &self.world);
        for cue in self.particles.drain_cues() {
            self.sounds.named(cue.name, cue.at, cue.volume, cue.pitch);
        }
        for (json, position) in &changes.chat {
            let mut pieces = chat::parse_styled(json, &self.lang);
            self.hud.server_ui.mask_chat(&mut pieces);
            if *position != 2 {
                let ui = &self.hud.server_ui;
                let names = self
                    .world
                    .players
                    .iter()
                    .filter(|info| ui.has_badge(info.uuid))
                    .map(|info| info.name.as_str());
                chat_badge::insert(&mut pieces, names, self.font.char_advance(' '));
            }
            self.hud.push_chat_styled(&pieces, *position, now);
        }
        if let Some(matches) = changes.tab_complete {
            self.apply_tab_matches(matches, now);
        }
        for event in changes.ui {
            self.hud.server_ui.handle(event, &self.lang);
        }
        for update in &changes.player {
            self.sim.apply(update);
        }
        if changes
            .player
            .iter()
            .any(|u| matches!(u, PlayerUpdate::Teleport(_)))
        {
            self.sim.sync_camera(&mut self.camera);
            if self.waiting_for_spawn.take().is_some() && self.game_focused() {
                self.set_grab(true);
            }
        }
        self.mesh_queue.push(&changes.dirty);
        for request in changes.resource_packs {
            let saves = singleplayer_dir();
            match packs::source(&request.url, saves.as_deref()) {
                packs::Source::Invalid => {
                    self.send_pack_status(request.hash, ResourcePackResult::FailedDownload);
                }
                packs::Source::Level(path) => self.load_level_pack(request.hash, &path),
                packs::Source::Remote if self.pack_requests.len() < packs::MAX_PENDING => {
                    self.pack_requests.push_back(request);
                }
                packs::Source::Remote => {
                    self.send_pack_status(request.hash, ResourcePackResult::Declined);
                }
            }
        }
        self.sync_container_grab();
        self.poll_resource_packs();
        if self.hud.screen == Screen::Playing && !self.containers.is_open() && self.is_dead() {
            self.open_screen(Screen::dead(now));
        }
        Ok(())
    }

    fn is_dead(&self) -> bool {
        self.has_vitals() && self.health.is_some_and(|health| health <= 0.0)
    }

    fn has_vitals(&self) -> bool {
        self.net.is_some() || self.survival.as_ref().is_some_and(Survival::is_survival)
    }

    fn sync_local_vitals(&mut self) {
        let Some(survival) = self.survival.as_ref().filter(|s| s.is_survival()) else {
            return;
        };
        let vitals = survival.vitals();
        if self.health.is_some_and(|before| vitals.health() < before) {
            self.view_hurt.hurt();
        }
        self.health = Some(vitals.health());
        let experience = survival.experience();
        self.experience = Some(experience);
        self.containers.set_level(experience.1);
        self.saturation = vitals.saturation();
        self.absorption = vitals.absorption();
        self.air = vitals.air() as i16;
        if self.hud.screen == Screen::Playing && !self.containers.is_open() && self.is_dead() {
            self.containers.reset();
            self.open_screen(Screen::dead(Instant::now()));
        }
    }

    fn respawn_local(&mut self) {
        let Some(survival) = self.survival.as_mut() else {
            return;
        };
        let bed_surroundings = survival
            .bed()
            .map(|head| (head[0].div_euclid(16), head[2].div_euclid(16)))
            .filter(|&(cx, cz)| {
                (cz - 1..=cz + 1).any(|z| {
                    (cx - 1..=cx + 1).any(|x| self.world.column(ColumnPos { x, z }).is_none())
                })
            })
            .zip(self.sandbox.as_ref())
            .map(|((cx, cz), session)| session.columns_around(cx, cz));
        let spawn = survival.respawn(&mut self.world, bed_surroundings.as_ref());
        let bed_missing = survival.take_bed_missing();
        self.sleeping = None;
        self.sim.respawn(false);
        self.sim.spawn(spawn[0], spawn[1], spawn[2], 0.0, 0.0);
        self.sim.sync_camera(&mut self.camera);
        self.clicker = Clicker::default();
        self.containers.reset();
        self.health = Some(MAX_HEALTH);
        self.saturation = 5.0;
        self.air = MAX_AIR;
        self.open_screen(Screen::Playing);
        if bed_missing {
            self.local_notice(survival::bed::MISSING);
        }
    }

    fn local_notice(&mut self, (key, fallback): (&str, &str)) {
        let text = self.lang.get(key).unwrap_or(fallback).to_string();
        let line = commands::render(&commands::Reply::Plain(text), &self.lang);
        self.hud.push_chat(line, 1, Instant::now());
    }

    fn use_local_bed(&mut self, at: [i32; 3]) {
        let Some(survival) = self.survival.as_mut() else {
            return;
        };
        let Some(head) = survival::bed::head_of(&self.world, at) else {
            return;
        };
        let centre = head.map(|v| f64::from(v) + 0.5);
        let monsters = self.mobs.hostile_near(
            centre,
            survival::bed::MONSTER_REACH,
            survival::bed::MONSTER_HEIGHT,
        );
        match survival.try_sleep(&self.world, &self.sim.player, at, monsters) {
            Ok([x, y, z]) => {
                let (yaw, pitch) = (self.sim.player.yaw, self.sim.player.pitch);
                self.sleeping = Some(head);
                self.sim.spawn(x, y, z, yaw, pitch);
                self.sim.sync_camera(&mut self.camera);
            }
            Err(refusal) => {
                if let Some(message) = refusal.message() {
                    self.local_notice(message);
                }
            }
        }
    }

    fn settle_local_sleep(&mut self) {
        let Some(survival) = self.survival.as_mut() else {
            return;
        };
        if survival.sleeping_in().is_some() && self.leave_bed {
            survival.leave_bed(&self.world);
        }
        self.leave_bed = false;
        let Some(wake) = survival.take_wake() else {
            return;
        };
        self.sleeping = None;
        let [x, y, z] = wake.at;
        let (yaw, pitch) = (self.sim.player.yaw, self.sim.player.pitch);
        self.sim.spawn(x, y, z, yaw, pitch);
        self.sim.sync_camera(&mut self.camera);
        if wake.skipped_night {
            clear_weather(&mut self.weather);
        }
    }

    fn sync_container_grab(&mut self) {
        let open = self.containers.is_open();
        if open == self.container_shown {
            return;
        }
        self.container_shown = open;
        if open {
            self.containers.set_shift(self.shift);
            self.containers.set_ctrl(self.ctrl);
            self.set_grab(false);
        } else if self.game_focused() && self.in_game {
            self.set_grab(true);
        }
    }

    fn send_window_packets(&mut self, packets: Vec<ClientPacket>) {
        if let Some(survival) = self.survival.as_mut() {
            self.local_windows.client_packets(
                &packets,
                &mut self.containers,
                &mut self.world,
                survival,
            );
        }
        if let Some(net) = &mut self.net
            && let Err(error) = net.send_packets(packets)
        {
            log::warn!("{error:#}");
        }
        self.sync_container_grab();
    }

    fn container_event(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(gfx) = &self.gfx {
                    let (width, height) = gfx.renderer.size();
                    let scale = f64::from(self.gui_scale(width, height));
                    self.containers
                        .mouse_moved((position.x / scale) as f32, (position.y / scale) as f32);
                    self.containers.drag(&self.world.inventory);
                }
                false
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = *state == ElementState::Pressed;
                if pressed
                    && let Some(packets) = self.container_bind(Bind::mouse(*button), None, false)
                {
                    self.send_window_packets(packets);
                    return true;
                }
                let code = match button {
                    MouseButton::Left => 0,
                    MouseButton::Right => 1,
                    MouseButton::Middle => 2,
                    _ => return true,
                };
                let packets = self.containers.mouse_button(
                    &mut self.world.inventory,
                    code,
                    pressed,
                    &self.lang,
                );
                if self.containers.take_clicked() {
                    self.sounds.ui_click();
                }
                self.send_window_packets(packets);
                true
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.containers.wheel(wheel_notches(*delta));
                true
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return true;
                };
                let text = event.text.as_ref().and_then(|t| t.chars().next());
                let pressed = event.state == ElementState::Pressed;
                let packets = self.container_key(code, text, pressed, event.repeat);
                self.send_window_packets(packets);
                true
            }
            _ => false,
        }
    }

    fn container_key(
        &mut self,
        code: KeyCode,
        text: Option<char>,
        pressed: bool,
        repeat: bool,
    ) -> Vec<ClientPacket> {
        if !pressed || (repeat && !self.containers.wants_text()) {
            return Vec::new();
        }
        if self.containers.wants_text()
            && let Some(edit) = text_field::edit_key(code, self.ctrl)
        {
            return self.containers.edit(
                &self.world.inventory,
                edit,
                &mut self.clipboard,
                &self.lang,
            );
        }
        let backspace = code == KeyCode::Backspace;
        if code == KeyCode::Escape {
            return self.container_press(Key::Escape, None, false, false);
        }
        match self.container_bind(Bind::key(code), text, backspace) {
            Some(packets) => packets,
            None => self.container_press(Key::Other, text, backspace, false),
        }
    }

    fn container_bind(
        &mut self,
        bind: Option<Bind>,
        text: Option<char>,
        backspace: bool,
    ) -> Option<Vec<ClientPacket>> {
        let action = bind.and_then(|b| self.game_options.keys.action_for(b));
        let key = match action {
            Some(Action::Inventory) => Key::Inventory,
            Some(Action::Drop) => Key::Drop,
            Some(Action::Hotbar(slot)) => Key::Hotbar(slot),
            _ if matches!(bind, Some(Bind::Mouse(_))) => return None,
            _ => Key::Other,
        };
        Some(self.container_press(key, text, backspace, action == Some(Action::Chat)))
    }

    fn container_press(
        &mut self,
        key: Key,
        text: Option<char>,
        backspace: bool,
        chat: bool,
    ) -> Vec<ClientPacket> {
        let press = KeyPress {
            key,
            text,
            backspace,
            chat,
            ctrl: false,
        };
        self.containers
            .key(&mut self.world.inventory, press, &self.lang)
    }

    fn open_container(&mut self) {
        let packets = self.containers.open_inventory(&self.world.inventory);
        self.send_window_packets(packets);
    }

    fn pick_block(&mut self) {
        let creative = self.gamemode == 1;
        let eye = self.sim.player.eye_position();
        let (yaw, pitch) = (self.sim.player.head_yaw, self.sim.player.pitch);
        let mut scratch = Vec::new();
        let picked = pick(
            &self.world,
            eye,
            yaw,
            pitch,
            creative,
            attack_targets(&self.world.entities, self.vehicle),
            &mut scratch,
        );
        let Pick::Block { block, .. } = picked else {
            return;
        };
        let state = self.world.block(block[0], block[1], block[2]);
        let Some((item, damage)) = mako_inventory::items::pick_block_item(state.id(), state.meta())
        else {
            return;
        };
        let packets =
            mako_inventory::creative::pick_block(&mut self.world.inventory, creative, item, damage);
        self.send_window_packets(packets);
    }

    /// Hands the renderer the shader pack the Shaders mod picked, made on the loader's thread, and tells the menu
    /// how that goes. Without the mod on, or out of a 1.8.9 world, the renderer gets none and nothing else is done.
    fn update_shaders(&mut self, render_camera: &Camera) {
        if self.mod_menu.take_shader_reload() {
            self.shader_packs.reload();
        }
        let v774 = self.modern.is_some();
        let in_world = self.in_game && !v774;
        let shaders = self.mods.visual.shaders.as_ref();
        let picked = shaders.and_then(|shaders| shaders.pack.as_deref());
        if picked.is_none() && self.shader_packs.idle() && !self.shaders_drawn {
            // Shaders off: the renderer was told once already; the menu only learns where the player is.
            self.mod_menu
                .set_shader_state(crate::mod_menu::ShaderState {
                    unavailable: v774,
                    in_world,
                    ..Default::default()
                });
            return;
        }
        if picked.is_none() {
            // Off or None in the menu: nothing of a pack stays, also not the programs kept for the next world.
            self.shader_packs.forget();
        }
        // Out of a world (the title screen), a pack the renderer has stays with it, so that joining again in the same
        // dimension draws it at once instead of making its pipelines again; a 1.21.11 world takes it away.
        let name = crate::shader_packs::wanted(picked, in_world, self.shaders_drawn, v774);
        let programs = self
            .shader_packs
            .select(name, dimension_id(self.dimension), || {
                crate::mod_menu::shader_packs_dir(&self.mods)
            })
            .cloned();
        let frame = shaders.zip(programs).map(|(shaders, programs)| {
            let feet = if self.physics_active() && self.camera_entity.is_none() {
                DVec3::from(self.sim.player.interpolated_position(self.sim.alpha()))
            } else {
                render_camera.eye() - DVec3::Y * f64::from(PLAYER_EYE_HEIGHT)
            };
            mako_render::ShaderFrame {
                programs,
                strength: shaders.strength,
                debug_view: shaders.debug_view,
                feet,
                player: shader_player(&self.world, render_camera.eye(), self.hud.hidden),
            }
        });
        self.shaders_drawn = frame.is_some();
        let drawn = self.shaders_drawn;
        let (renderer_error, building) = match &mut self.gfx {
            Some(gfx) => {
                gfx.renderer.set_shaders(frame);
                // The renderer keeps a failure for the pack and size it was, to try again at another size; it is
                // only this pack's while this pack is handed over.
                let error = gfx.renderer.shader_error().filter(|_| drawn);
                (error.map(str::to_owned), gfx.renderer.shader_building())
            }
            None => (None, false),
        };
        let state = self.shader_packs.menu_state(
            name.is_some(),
            renderer_error.as_deref(),
            building,
            v774,
            in_world,
        );
        self.mod_menu.set_shader_state(state);
    }

    fn physics_active(&self) -> bool {
        self.sim.is_active() && !self.free_fly
    }

    fn toggle_free_fly(&mut self) {
        if self.net.is_some() || !self.sim.is_active() {
            return;
        }
        self.mods.zoom.cancel();
        self.free_fly = !self.free_fly;
        if !self.free_fly {
            let eye = self.sim.player.eye_height();
            let feet = self.camera.position - Vec3::new(0.0, eye, 0.0);
            self.sim.place_feet_at(feet);
            self.sim.sync_camera(&mut self.camera);
        }
    }

    fn peakstone_spawn(&mut self, install: Option<String>) {
        if self.peakstone_job.is_some() {
            return;
        }
        let Some(folders) = self.peakstone.folders().cloned() else {
            return;
        };
        self.peakstone_job = Some(crate::peakstone_mods::spawn(folders, install));
    }

    fn peakstone_reload(&mut self) {
        self.peakstone.reload(&self.font);
        self.peakstone_messages();
    }

    /// Runs what the player asked for on the Peakstone page and collects finished downloads.
    fn peakstone_page(&mut self) {
        use crate::mod_menu::PeakstoneAction;
        use crate::peakstone_mods::Done;
        let done = self
            .peakstone_job
            .as_ref()
            .and_then(|job| job.try_recv().ok());
        if let Some(done) = done {
            self.peakstone_job = None;
            self.mod_menu.peakstone_view().busy = None;
            match done {
                Done::Catalog(Ok(catalog)) => {
                    let folders = self.peakstone.folders().cloned();
                    let view = self.mod_menu.peakstone_view();
                    view.reach = Some(catalog.reach);
                    view.catalog = catalog.catalog;
                    if let Some(folders) = folders {
                        let ids = view.catalog.iter().filter(|m| m.has_icon);
                        view.icons.request(&folders, ids.map(|m| m.id.as_str()));
                    }
                }
                Done::Catalog(Err(_)) => {
                    self.mod_menu.peakstone_view().reach =
                        Some(mako_peakstone::mods::Reach::Unavailable);
                }
                Done::Installed(result) => {
                    let message = match result {
                        Ok(name) => format!("Installed {name}."),
                        Err(error) => error,
                    };
                    self.peakstone.note(message);
                    self.peakstone_reload();
                    self.peakstone_spawn(None);
                }
            }
        }
        if let Some(action) = self.mod_menu.take_peakstone_action() {
            match action {
                PeakstoneAction::Refresh => self.peakstone_spawn(None),
                PeakstoneAction::Reload => self.peakstone_reload(),
                PeakstoneAction::OpenFolder => {
                    if let Some(folders) = self.peakstone.folders() {
                        let _ = std::fs::create_dir_all(&folders.drop);
                        let _ = crate::packs::open_folder(&folders.drop);
                    }
                }
                PeakstoneAction::Toggle(id, on) => self.peakstone.set_enabled(&id, on),
                PeakstoneAction::Bind(id, name, button) => {
                    self.peakstone.set_bind(&id, &name, button);
                }
                PeakstoneAction::Remove(id, local) => {
                    if let Some(folders) = self.peakstone.folders() {
                        let _ = mako_peakstone::mods::remove(
                            folders,
                            &id,
                            local,
                            crate::peakstone_mods::GAME_VERSION,
                        );
                    }
                    self.peakstone_reload();
                    self.peakstone_spawn(None);
                }
                PeakstoneAction::Install(id) => {
                    let name = self
                        .mod_menu
                        .peakstone_view()
                        .catalog
                        .iter()
                        .find(|m| m.id == id)
                        .map_or_else(|| id.clone(), |m| m.name.clone());
                    self.mod_menu.peakstone_view().busy = Some(format!("Installing {name}..."));
                    self.peakstone_spawn(Some(id));
                }
            }
        }
        if self.mod_menu.peakstone_visible() {
            self.mod_menu.peakstone_view().installed = self.peakstone.statuses();
        }
    }

    fn peakstone_messages(&mut self) {
        let now = Instant::now();
        for message in self.peakstone.take_messages() {
            let line = format!(
                "\u{a7}e[Peakstone] \u{a7}f{}",
                message.replace('\u{a7}', "")
            );
            self.hud
                .push_chat(chat::legacy(&line, mako_render::rgb(0xffffff)), 0, now);
        }
    }

    fn peakstone_input(&mut self, event: &WindowEvent) {
        let Some((button, pressed)) = crate::peakstone_mods::input(event) else {
            return;
        };
        self.peakstone.frame_mut().typing = !self.game_focused();
        let policy = &self.mods.policy;
        self.peakstone
            .button(button, pressed, &|id| policy.allows(id));
    }

    fn game_focused(&self) -> bool {
        self.hud.screen == Screen::Playing
            && self.waiting_for_spawn.is_none()
            && !self.mod_menu.is_open()
            && !self.options_menu.is_open()
            && self.pack_prompt.is_none()
            && self.pack_download.is_none()
            && self.pack_menu.is_none()
            && self.pack_browser.is_none()
            && self.waypoint_menu.is_none()
            && !self.containers.is_open()
    }

    fn run_physics(&mut self, dt: f32) -> Result<()> {
        let day_time = self.gameplay_day_time();
        self.sim.player.set_fly_boost(self.mods.fly_boost());
        self.leave_bed |=
            self.survival.is_some() && self.sleeping.is_some() && self.input.physics().sneak;
        let camera_captured = self.peakstone_captures();
        if camera_captured {
            self.clicks = 0;
            self.use_clicks = 0;
            self.drops = 0;
        }
        let mut input =
            if self.sleeping.is_some() || self.camera_entity.is_some() || camera_captured {
                mako_physics::Input::default()
            } else {
                self.input.physics()
            };
        input.sprint = self.game_focused() && self.mods.sprint.key_down(input.sprint);
        input.sneak = self.sneak_input(input.sneak);
        let dead = self.has_vitals() && self.health.is_some_and(|health| health <= 0.0);
        if let Some(survival) = self.survival.as_mut() {
            let owed = self.local_windows.sync_in(&self.containers, survival);
            let p = &self.sim.player;
            survival.award_fraction(&mut self.world, [p.x, p.y + 0.5, p.z], owed);
        }
        let local_use = &mut self.local_use;
        let flights = &mut self.flights;
        let net = &mut self.net;
        let clicker = &mut self.clicker;
        let clicks = &mut self.clicks;
        let use_clicks = &mut self.use_clicks;
        let blockers = &mut self.blockers;
        let use_held = self.use_held && !camera_captured;
        let drops = &mut self.drops;
        let ctrl = self.ctrl;
        let actions = &mut self.click_actions;
        let book_use = &mut self.book_use;
        let pick_boxes = &mut self.pick_boxes;
        let self_model = &mut self.self_model;
        let broken = &mut self.broken;
        let spawn_point = self
            .survival
            .as_ref()
            .map(|survival| survival.spawn_cell())
            .or(self.spawn_point);
        let survival = &mut self.survival;
        let mobs = &mut self.mobs;
        let difficulty = self.difficulty.unwrap_or(2);
        let adventure_mode = self.gamemode == 2;
        let block_ticks = &mut self.block_ticks;
        let local = self.sandbox.is_some();
        let projectiles = &self.projectiles;
        let held = self.attack_held && !camera_captured;
        let vehicle = self.vehicle;
        self.sim.ride = self
            .vehicle
            .and_then(|id| mount_of(&self.world.entities, id));
        self.sim.ride_anchor = self
            .vehicle
            .and_then(|id| self.projectiles.dropped_position(id));
        self.world
            .entities
            .set_driven(self.sim.ride.filter(|m| m.boat).map(|m| m.vehicle));
        let creative = self.gamemode == 1;
        let spectator = self.gamemode == 3;
        let rain = self.weather.view().rain;
        let thundering = self.weather.view_combined().thunder > THUNDERING_STRENGTH;
        let fancy = self.game_options.fancy_graphics;
        let in_game = self.in_game;
        let ambient = &mut self.ambient;
        let ambient_sounds = &mut self.ambient_sounds;
        let sounds = &mut self.sounds;
        let combo = &mut self.mods.combo;
        let kills = &mut self.mods.kills;
        let cooldowns = &mut self.mods.cooldowns;
        let particles = &mut self.particles;
        let visual = &self.mods.visual;
        particles.hit_style = visual.hit_particles;
        let fov_ease = &mut self.fov_ease;
        let hand = &mut self.hand;
        let view_bob = &mut self.view_bob;
        let view_hurt = &mut self.view_hurt;
        let portal = &mut self.portal;
        let sleep_fade = &mut self.sleep_fade;
        let sleeping = self.sleeping.is_some();
        let needles = &mut self.needles;
        let overworld = self.dimension == Dimension::Overworld;
        let riding = self.sim.ride.is_some();
        let cinematic = &mut self.cinematic;
        let cinematic_sample_pending = &mut self.cinematic_sample_pending;
        let sensitivity = self.game_options.sensitivity;
        let eye_cell =
            |p: &mako_physics::Player| [p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32];
        let online = net.is_some();
        let mut peakstone_ticks = 0u32;
        self.sim
            .advance(&mut self.world, dt, &input, |phase| match phase {
                Phase::Tick => {
                    peakstone_ticks += 1;
                    if cinematic.buffers_motion() {
                        cinematic.tick(sensitivity);
                        *cinematic_sample_pending = true;
                    }
                    Ok(())
                }
                Phase::Before(player, world, tick_input) => {
                    let bow_ticks = clicker
                        .use_ticks()
                        .filter(|_| world.inventory.held().is_some_and(|s| s.item == ITEM_BOW))
                        .map(|ticks| ticks.max - ticks.remaining);
                    fov_ease.tick(fov::player_target(player, bow_ticks, visual));
                    world.effects.tick();
                    portal.tick(
                        touches_portal([player.x, player.y, player.z], |x, y, z| {
                            world.block(x, y, z).id()
                        }),
                        world
                            .effects
                            .get(NAUSEA_EFFECT)
                            .map(|effect| effect.duration),
                    );
                    sleep_fade.tick(sleeping);
                    world.inventory.tick_pop();
                    needles.tick(&NeedleView {
                        x: player.x,
                        z: player.z,
                        yaw: player.yaw,
                        spawn: spawn_point,
                        time: day_time,
                        overworld,
                    });
                    world.breaks.tick();
                    world.tick_moving(broken);
                    particles.tick(world);
                    for cue in particles.drain_cues() {
                        sounds.named(cue.name, cue.at, cue.volume, cue.pitch);
                    }
                    if local {
                        particles.own_potion = crate::particles::OwnPotion {
                            colour: crate::particles::potion_colour(&world.effects),
                            ambient: false,
                            invisible: world.effects.get(INVISIBILITY).is_some(),
                        };
                    }
                    particles.entity_effects(world, player);
                    mako_particles::ambient(&mut particles.system, world, eye_cell(player));
                    if in_game && overworld {
                        mako_particles::rain_splashes(
                            &mut particles.system,
                            world,
                            [player.x, player.y, player.z],
                            rain,
                            fancy,
                        );
                    }
                    world.tiles.tick();
                    for chest in world.tiles.drain_sounds() {
                        if !online {
                            sounds.chest(chest.at, chest.opened);
                        }
                    }
                    ambient_sounds.clear();
                    if in_game {
                        let mut roll = || sounds.roll();
                        ambient.tick(
                            world,
                            [player.x, player.y, player.z],
                            rain,
                            &mut roll,
                            ambient_sounds,
                        );
                    }
                    for sound in ambient_sounds.iter() {
                        sounds.named(sound.event, sound.at, sound.volume, sound.pitch);
                    }
                    sounds.begin_tick(player);
                    let pending = std::mem::take(clicks);
                    let pending_use = std::mem::take(use_clicks);
                    let pending_drops = std::mem::take(drops);
                    if let Some(slot) = clicker.sync_slot(world.inventory.selected())
                        && let Some(net) = net
                    {
                        net.send_held_slot(slot)?;
                    }
                    if let Some(net) = net {
                        net.send_packets(drop_packets(pending_drops, ctrl, spectator))?;
                    }
                    if local
                        && !spectator
                        && !dead
                        && let Some(survival) = survival
                    {
                        for _ in 0..pending_drops {
                            survival.toss_held(world, player, ctrl);
                        }
                    }
                    if let Some(survival) = survival {
                        let picked = survival.tick(world, player, |id| {
                            projectiles.sample(id).map(|sample| sample.position)
                        });
                        broken.extend(survival.take_dirty());
                        flights.add(survival.take_pickups());
                        let here = [player.x, player.y, player.z];
                        for _ in 0..picked {
                            let pitch = collect_pitch(sounds.roll(), sounds.roll());
                            sounds.named("random.pop", here, COLLECT_VOLUME, pitch);
                        }
                        for _ in 0..survival.take_orb_sounds() {
                            let pitch = orb_pitch(sounds.roll(), sounds.roll());
                            sounds.named("random.orb", here, ORB_VOLUME, pitch);
                            let pitch = collect_pitch(sounds.roll(), sounds.roll());
                            sounds.named("random.orb", here, COLLECT_VOLUME, pitch);
                        }
                        let mut blasted = Vec::new();
                        mobs.set_difficulty(difficulty);
                        survival.set_difficulty(difficulty);
                        survival.set_thundering(thundering);
                        mobs.tick(world, player, survival, &mut blasted);
                        world.relight_blocks(&blasted, broken);
                    }
                    if let Some(ticks) = block_ticks {
                        ticks.set_difficulty(difficulty);
                        ticks.set_raining(rain > RAINING_STRENGTH);
                        ticks.set_player_box((!spectator).then_some(player.bb));
                        ticks.tick(
                            world,
                            [player.x, player.z],
                            block_ticks::sky_dimming(day_time as f64),
                        );
                        let out = ticks.output();
                        for cue in out.sounds.drain(..) {
                            sounds.named(cue.name, cue.at, cue.volume, cue.pitch);
                        }
                        for (at, state) in out.broken.drain(..) {
                            if let Some(survival) = survival {
                                survival.world_broke(world, at, state);
                            }
                        }
                    }
                    let picked = pick(
                        world,
                        player.eye_position(),
                        player.head_yaw,
                        player.pitch,
                        creative,
                        attack_targets(&world.entities, vehicle),
                        pick_boxes,
                    );
                    blockers.clear();
                    blockers.extend(
                        attack_targets(&world.entities, vehicle)
                            .filter(|target| {
                                world
                                    .entities
                                    .get(target.id)
                                    .is_some_and(|e| e.hanging_box().is_none())
                            })
                            .map(|target| target.bb),
                    );
                    let env = ClickEnv {
                        creative,
                        on_ground: player.on_ground,
                        eye: player.eye_position(),
                        food: player.food_level,
                        player_box: player.bb,
                        blockers,
                        sneaking: player.sneaking,
                        yaw: player.yaw,
                        pitch: player.pitch,
                        adventure: self.gamemode == 2,
                        spectator,
                        local,
                        own_id: net.as_ref().and_then(|net| net.own_entity_id()),
                        own_uuid: net.as_ref().and_then(|net| net.uuid()),
                    };
                    actions.clear();
                    let click_input = ClickInput {
                        clicks: pending,
                        held,
                        use_clicks: pending_use,
                        use_held,
                    };
                    let blocks_with_sword = world
                        .inventory
                        .held()
                        .is_some_and(|stack| is_sword(stack.item));
                    if mako_mods::block_hit_swing(
                        visual.old.block_hit,
                        clicker.is_using(),
                        blocks_with_sword,
                        pending,
                    ) {
                        self_model.swing();
                    }
                    if mako_mods::use_swing_active(
                        visual.old.use_swing,
                        clicker.is_use_held(),
                        held,
                    ) {
                        self_model.swing();
                        if let Pick::Block { block, face, .. } = picked {
                            let state = world.block(block[0], block[1], block[2]);
                            particles.hit(world, block, state, face);
                        }
                    }
                    clicker.tick(world, &picked, click_input, &env, actions);
                    world.entities.tick_smoothing();
                    tick_input.using_item = clicker.is_using();
                    if let Some(survival) = survival {
                        let mut changed = Vec::new();
                        survival.after_clicks(world, clicker, &mut changed);
                        survival.finish_drink(world, player, clicker);
                        if survival.finish_meal(world, clicker) {
                            sounds.named(
                                "random.burp",
                                [player.x, player.y, player.z],
                                BURP_VOLUME,
                                BURP_PITCH,
                            );
                        }
                        world.relight_blocks(&changed, broken);
                    }
                    let own = [player.x, player.y, player.z];
                    for effect in clicker.drain_particles() {
                        match effect {
                            mako_physics::ClickParticle::Hit { block, face } => {
                                let state = world.block(block[0], block[1], block[2]);
                                particles.hit(world, block, state, face);
                            }
                            mako_physics::ClickParticle::Broke { block, state } => {
                                particles.broke(world, block, state)
                            }
                            mako_physics::ClickParticle::ItemCrack {
                                item,
                                damage,
                                count,
                            } => particles.item_crack(
                                player.eye_position(),
                                (player.yaw, player.pitch),
                                (item, damage),
                                usize::from(count),
                            ),
                        }
                    }
                    for sound in clicker.drain_sounds() {
                        sounds.clicker(sound, own, online);
                    }
                    for action in actions.drain(..) {
                        match action {
                            ClickAction::Swing => {
                                self_model.swing();
                                if let Some(net) = net {
                                    net.send_swing()?;
                                }
                            }
                            ClickAction::Attack { id, player: other } => {
                                if let Some(net) = net {
                                    net.send_attack(id)?;
                                }
                                if spectator {
                                    continue;
                                }
                                if other {
                                    combo.attack(id, Instant::now());
                                }
                                kills.attack(id, other, Instant::now());
                                particles.attack(world, player, id);
                                if local
                                    && !other
                                    && let Some(survival) = survival
                                {
                                    let held = world.inventory.held().cloned();
                                    let damage = mobs::player_damage(
                                        held.as_ref(),
                                        mobs::is_critical(player),
                                        &world.effects,
                                    );
                                    let from = [player.x, player.y, player.z];
                                    if mobs.attack(id, damage, from, player.yaw, player.sprinting) {
                                        survival.wear_held(world, mobs::attack_wear(held.as_ref()));
                                    }
                                }
                                player.attack(other, world.inventory.held());
                                if let Some(survival) = survival {
                                    survival.attacked();
                                }
                            }
                            ClickAction::Dig {
                                status,
                                block,
                                face,
                            } => {
                                if let Some(net) = net {
                                    net.send_dig(status, block, face)?;
                                }
                            }
                            ClickAction::Changed { block: [x, y, z] } => {
                                world.relight_block(x, y, z, broken);
                            }
                            ClickAction::InteractAt { id, hit } => {
                                if let Some(net) = net {
                                    net.send_interact(id, Some(hit))?;
                                }
                            }
                            ClickAction::Interact { id } => {
                                if let Some(net) = net {
                                    net.send_interact(id, None)?;
                                }
                                if local
                                    && !spectator
                                    && let Some(survival) = survival
                                {
                                    mobs::use_on_mob(mobs, survival, world, id, adventure_mode);
                                }
                            }
                            ClickAction::UseOnBlock {
                                block,
                                face,
                                cursor,
                                stack,
                            } => {
                                if let Some(stack) = &stack {
                                    cooldowns.use_item(stack.item, Instant::now());
                                }
                                if local && !spectator {
                                    *local_use =
                                        Some((block, face, player.sneaking && stack.is_some()));
                                }
                                if let Some(net) = net {
                                    net.send_use_on_block(block, face, cursor, stack)?;
                                }
                            }
                            ClickAction::UseItem { stack } => {
                                if let Some(stack) = &stack {
                                    if local && let Some(survival) = survival {
                                        survival.throw_potion(world, player, stack);
                                        if let Some(survival::fishing::RodUse::Cast { pitch }) =
                                            survival.use_rod(world, player, stack)
                                        {
                                            let at = [player.x, player.y, player.z];
                                            sounds.named("random.bow", at, 0.5, pitch);
                                        }
                                    }
                                    cooldowns.use_item(stack.item, Instant::now());
                                    if stack.item == crate::book::WRITABLE_BOOK
                                        || (local && stack.item == crate::book::WRITTEN_BOOK)
                                    {
                                        *book_use = true;
                                    }
                                }
                                if let Some(net) = net {
                                    net.send_use_item(stack)?;
                                }
                            }
                            ClickAction::ReleaseUse => {
                                if let Some(net) = net {
                                    net.send_release_use()?;
                                }
                            }
                            ClickAction::Turn { yaw, pitch } => player.set_rotation(yaw, pitch),
                        }
                    }
                    Ok(())
                }
                Phase::After(output, player, world) => {
                    if player.sprinting && player.on_ground {
                        let below = world.block(
                            player.x.floor() as i32,
                            (player.y - 0.2).floor() as i32,
                            player.z.floor() as i32,
                        );
                        particles.sprint(
                            world,
                            [player.x, player.y, player.z],
                            [player.motion_x, player.motion_y, player.motion_z],
                            below,
                        );
                    }
                    sounds.end_tick(player, world);
                    let carried = world.inventory.held().map(|stack| Carried {
                        slot: world.inventory.selected(),
                        worn: Worn::from_stack(stack),
                    });
                    hand.set_look(player.yaw, player.pitch);
                    hand.tick(carried);
                    view_bob.tick(player, riding, dead);
                    view_hurt.tick(dead);
                    match net {
                        Some(net) => net.send_tick(output),
                        None => Ok(()),
                    }
                }
            })?;
        if let Some(ticks) = &mut self.block_ticks {
            let dirty = &mut ticks.output().dirty;
            self.mesh_queue.push(dirty);
            dirty.clear();
        }
        if peakstone_ticks > 0 {
            let policy = &self.mods.policy;
            self.peakstone
                .tick(peakstone_ticks, &mut self.world, &|id| policy.allows(id));
            self.peakstone_messages();
        }
        if std::mem::take(&mut self.book_use) {
            self.open_held_book();
        }
        let mut placed_sign = None;
        let mut bed_use = None;
        if let Some(survival) = self.survival.as_mut() {
            if let Some((at, face, bypass)) = self.local_use.take() {
                let switched = !bypass
                    && self
                        .block_ticks
                        .as_mut()
                        .is_some_and(|ticks| ticks.use_block(&mut self.world, at));
                if switched && let Some(ticks) = self.block_ticks.as_mut() {
                    self.broken.append(&mut ticks.output().dirty);
                }
                let opened = switched
                    || !bypass
                        && self.local_windows.open(
                            at,
                            &mut self.containers,
                            &mut self.world,
                            survival,
                            &self.lang,
                        );
                if !opened && !bypass && survival::bed::is_bed(&self.world, at) {
                    bed_use = Some(at);
                } else if !opened {
                    placed_sign =
                        survival.place_held_sign(&mut self.world, at, face, self.sim.player.yaw);
                    if placed_sign.is_none()
                        && !survival.place_held_bed(&mut self.world, at, face, self.sim.player.yaw)
                    {
                        mobs::use_on_block(
                            &mut self.mobs,
                            survival,
                            &mut self.world,
                            at,
                            face,
                            bypass,
                            self.gamemode == 2,
                        );
                    }
                }
            }
            self.local_windows
                .sync_out(&mut self.containers, &mut self.world, survival);
            for (event, at, pitch) in self.local_windows.take_sounds() {
                self.sounds.named(event, at, 1.0, pitch);
            }
            let owed = self.local_windows.settle(
                &mut self.containers,
                &mut self.world,
                survival,
                &self.sim.player,
            );
            let p = &self.sim.player;
            survival.award_fraction(&mut self.world, [p.x, p.y + 0.5, p.z], owed);
            self.sync_container_grab();
        }
        if let Some(at) = placed_sign {
            self.open_sign_editor(at);
        }
        if let Some(at) = bed_use {
            self.use_local_bed(at);
        }
        self.settle_local_sleep();
        for [x, y, z] in self.sim.cleared.drain(..) {
            self.world.relight_block(x, y, z, &mut self.broken);
        }
        if self.survival.is_some() {
            for (id, event) in self.mobs.drain_events() {
                self.animator.event(id, event);
            }
            for sound in self.mobs.drain_sounds() {
                self.sounds
                    .named(sound.event, sound.at, sound.volume, sound.pitch);
            }
            self.animator.track(&self.world.entities);
            self.projectiles.sync(&self.world.entities);
            self.sync_local_vitals();
        }
        if !self.broken.is_empty() {
            self.broken.sort_unstable_by_key(|p| (p.x, p.z, p.y));
            self.broken.dedup();
            self.mesh_queue.supersede(&self.broken);
            if let Some(gfx) = &mut self.gfx {
                let settings = gfx.renderer.world().terrain_settings();
                for (pos, mesh) in mako_render::mesher::mesh_sections_with_block_ids(
                    &self.world,
                    &self.broken,
                    settings,
                    gfx.renderer.world().needs_block_ids(),
                ) {
                    gfx.renderer.world_mut().update_section(pos, mesh);
                }
            }
            self.broken.clear();
        }
        self.sim.sync_camera(&mut self.camera);
        Ok(())
    }

    fn view_chunks(&self) -> u8 {
        if self.sandbox.is_some() {
            self.game_options.singleplayer_view()
        } else {
            self.game_options.render_distance
        }
    }

    fn sync_far_distance(&mut self) {
        let view = self.view_chunks();
        let Some(gfx) = &mut self.gfx else {
            return;
        };
        gfx.renderer.set_render_distance(Some(u32::from(view)));
        let far = self
            .sandbox
            .as_ref()
            .zip(self.game_options.far_chunks())
            .map(|(session, chunks)| (chunks, session.lod_near_chunks()));
        match far {
            Some((chunks, near)) => gfx.renderer.set_far_distance(
                Some(chunks),
                near,
                u32::from(view),
                self.game_options.far_detail,
            ),
            None => gfx
                .renderer
                .set_far_distance(None, 0, 0, mako_render::FarDetail::High),
        }
    }

    fn practice_look(&self) -> crate::sandbox::Look {
        let aspect = self.gfx.as_ref().map_or(16.0 / 9.0, |gfx| {
            let (width, height) = gfx.renderer.size();
            width as f32 / height.max(1) as f32
        });
        let half_fov = ((self.camera.fov_y * 0.5).tan() * aspect).atan();
        crate::sandbox::Look::new(
            f64::from(self.camera.position.x),
            f64::from(self.camera.position.z),
            self.camera.yaw,
            half_fov,
        )
    }

    fn poll_practice(&mut self, paused: bool) {
        let x = self.sim.player.x;
        let z = self.sim.player.z;
        let view = self.game_options.singleplayer_view();
        let look = self.practice_look();
        let Some(session) = self.sandbox.as_mut() else {
            return;
        };
        session.set_paused(paused);
        session.set_view(view);
        session.set_look(look);
        session.set_ram_cap(self.game_options.chunk_cache_mib);
        let removed = session.grow(x, z);
        let mut dropped = Vec::new();
        for (cx, cz) in removed {
            let pos = mako_world::ColumnPos { x: cx, z: cz };
            let edited = self.world.is_edited(pos);
            if let Some(column) = self.world.remove_column(pos) {
                if edited {
                    session.keep_edited(cx, cz, crate::saves::saved_chunk(&column));
                }
                session.park(cx, cz, column);
                for y in 0..SECTIONS_PER_COLUMN as i32 {
                    dropped.push(SectionPos { x: cx, y, z: cz });
                }
            }
        }
        self.mesh_queue.push(&dropped);
        let mut relit = Vec::new();
        session.deliver(|(cx, cz, column)| {
            self.world.insert_lit_column(
                mako_world::ColumnPos { x: cx, z: cz },
                column,
                &mut relit,
            );
            if let Some(survival) = &self.survival {
                survival.tiles().restore_signs(&mut self.world, (cx, cz));
            }
            self.mesh_queue.push(&relit);
            relit.clear();
            if let Some(ticks) = &mut self.block_ticks {
                ticks.adopt_column(&self.world, mako_world::ColumnPos { x: cx, z: cz });
            }
            self.mobs.populate(&self.world, (cx, cz));
        });
    }

    fn outline_target(&mut self) -> Option<(Vec3, Vec3)> {
        if !self.in_game || !self.physics_active() || self.gamemode >= 3 || self.hud.hidden {
            return None;
        }
        let player = &self.sim.player;
        let (x, y, z) = player.interpolated_position(self.sim.alpha());
        let eye = [x, y + f64::from(player.eye_height()), z];
        let adventure = self.gamemode == 2;
        let held = self.world.inventory.held();
        block_outline_where(
            &self.world,
            eye,
            (player.yaw, player.pitch),
            self.gamemode == 1,
            self.vehicle,
            &mut self.outline_boxes,
            |id| !adventure || held.is_some_and(|stack| adventure_outline(stack, id)),
        )
    }

    fn own_position(&self) -> [f64; 3] {
        if self.sim.is_active() {
            [self.sim.player.x, self.sim.player.y, self.sim.player.z]
        } else {
            self.camera.position.to_array().map(f64::from)
        }
    }

    fn eye_fog_target(&self) -> f32 {
        use mako_render::daylight::eye_fog_target;
        if !self.in_game {
            return 1.0;
        }
        let feet = self.own_position().map(|v| v.floor() as i32);
        eye_fog_target(self.light_at(feet, false), u32::from(self.view_chunks()))
    }

    fn is_burning(&self) -> bool {
        match &self.survival {
            Some(survival) => survival.is_survival() && survival.vitals().is_burning(),
            None => self.own_burning,
        }
    }

    fn hud_speed(&self) -> Option<(f32, f32)> {
        let player = &self.sim.player;
        self.physics_active().then(|| {
            let per_second = mako_render::daylight::TICKS_PER_SECOND;
            let flat = (player.x - player.prev_x).hypot(player.z - player.prev_z) * per_second;
            let height = (player.y - player.prev_y) * per_second;
            (flat as f32, height as f32)
        })
    }

    fn hud_doll(&self) -> bool {
        if !self.mods.active(mako_mods::PAPER_DOLL) || !self.in_game || !self.sim.is_active() {
            return false;
        }
        let player = &self.sim.player;
        self.mods.config.choice(mako_mods::PAPER_DOLL, "show") == 0
            || player.sprinting
            || player.sneaking
            || player.abilities.flying
            || self.is_burning()
    }

    fn doll_preview(&self) -> Option<PlayerPreview> {
        if !self.game_focused() && !matches!(self.hud.screen, Screen::Chat(_)) {
            return None;
        }
        let (_, rect, scale) = self
            .hud_layout
            .iter()
            .find(|(id, ..)| *id == mako_mods::PAPER_DOLL)?;
        let spot = DollSpot {
            rect: *rect,
            scale: *scale,
        };
        Some(self.doll_place(spot, self.sim.player.pitch))
    }

    fn doll_place(&self, spot: DollSpot, pitch: f32) -> PlayerPreview {
        let pitch = pitch.clamp(-75.0, 75.0).to_radians();
        PlayerPreview {
            anchor: spot.feet(),
            mouse: (hud_mods::doll_turn(&self.mods.config), -pitch.tan() * 40.0),
            scale: INVENTORY_MODEL_SCALE * spot.scale,
        }
    }

    fn menu_dolls(&self, hud_sampled: bool) -> Vec<DollSpot> {
        let mut dolls = self.mod_menu.dolls().to_vec();
        if hud_sampled
            && self.mod_menu.shows_hud()
            && self.mods.active(mako_mods::PAPER_DOLL)
            && let Some(&(_, rect, scale)) = self
                .hud_layout
                .iter()
                .find(|(id, ..)| *id == mako_mods::PAPER_DOLL)
            && !self.mod_menu.covers(rect)
        {
            dolls.insert(0, DollSpot { rect, scale });
        }
        dolls
    }

    fn push_menu_dolls(&self, mesh: &mut EntityMesh, dolls: &[DollSpot]) {
        let in_world = self.in_game && self.sim.is_active();
        let pitch = if in_world { self.sim.player.pitch } else { 0.0 };
        for &spot in dolls {
            let preview = self.doll_place(spot, pitch);
            match self.self_model.sample_at(1.0).filter(|_| in_world) {
                Some(sample) => self.push_own_doll(mesh, &sample, preview),
                None => {
                    self.wear_own_hat(mesh);
                    mesh.inventory_player(
                        &self.still_own_instance(),
                        preview.anchor,
                        preview.mouse,
                        preview.scale,
                    );
                }
            }
        }
    }

    fn still_own_instance(&self) -> PlayerInstance {
        let look = self.own_look();
        let layers = self.game_options.skin_parts_byte();
        PlayerInstance {
            position: Vec3::ZERO,
            body_yaw: 0.0,
            pose: PlayerPose::default(),
            model: look.model,
            textured: self.skins_loaded,
            hurt: false,
            death: 0.0,
            skin: look.skin,
            cape: look
                .cape
                .filter(|_| layers & SKIN_PART_CAPE != 0)
                .map(|slot| Cape {
                    slot,
                    shape: [CapeSwing::REST; CAPE_SEGMENTS],
                }),
            layers,
            local: true,
            armour: [None; ARMOUR_SLOTS],
        }
    }

    fn hud_saturation(&self) -> Option<f32> {
        self.has_vitals().then_some(self.saturation)
    }

    fn overlay_view(&mut self, dt: f32) -> OverlayView {
        self.fire_ticks += f64::from(dt) * mako_render::daylight::TICKS_PER_SECOND;
        if !self.in_game || !self.sim.is_active() {
            return OverlayView::default();
        }
        let first = self.view_perspective() == Perspective::First
            && self.camera_entity.is_none()
            && !self.free_fly;
        let burning = first && self.gamemode != 3 && self.is_burning();
        let fire = burning.then_some(FireView {
            frame: self.fire_ticks as u64,
            drop: self.mods.visual.fire_drop,
            alpha: FIRE_ALPHA * self.mods.visual.fire_alpha,
        });
        let helmet = self
            .world
            .inventory
            .slot(mako_world::inventory::ARMOR_START);
        let block = (first && self.gamemode != 3)
            .then(|| {
                let eye = self.camera.position.to_array().map(f64::from);
                inside_block(
                    eye,
                    |x, y, z| self.world.block(x, y, z).id(),
                    mako_physics::is_opaque_cube,
                )
            })
            .flatten()
            .and_then(|[x, y, z]| self.particles.block_rect(self.world.block(x, y, z)));
        let gui = !self.hud.hidden;
        let vignette = if gui && self.game_options.fancy_graphics {
            let [x, y, z] = self.own_position();
            let light = self.light_at(
                [
                    x.floor() as i32,
                    vignette_probe_y(y).floor() as i32,
                    z.floor() as i32,
                ],
                false,
            );
            self.vignette = vignette_step(self.vignette, light);
            Some(self.vignette)
        } else {
            None
        };
        let nausea = self.world.effects.get(NAUSEA_EFFECT).is_some();
        let progress = self.portal.sample(self.sim.alpha() as f32);
        let portal = (gui && !nausea && progress > 0.0).then(|| PortalView {
            frame: self.fire_ticks as u64,
            alpha: portal_alpha(progress),
        });
        let sleep = Some(sleep_alpha(self.sleep_fade.sample(self.sim.alpha() as f32)))
            .filter(|alpha| gui && *alpha > 0.0);
        OverlayView {
            fire,
            pumpkin: first && gui && helmet.is_some_and(|stack| stack.item == PUMPKIN),
            block,
            vignette,
            portal,
            sleep,
            freeze: None,
            spyglass: None,
            nausea: None,
        }
    }

    fn view_warp_sample(&self) -> Mat4 {
        if !(self.in_game && self.physics_active()) {
            return Mat4::IDENTITY;
        }
        let nausea = self.world.effects.get(NAUSEA_EFFECT).is_some();
        nausea_warp(
            self.portal.sample(self.sim.alpha() as f32),
            (self.fire_ticks % 360.0) as f32,
            nausea,
        )
    }

    fn water_view(&self, sky: &SkyState) -> Option<mako_render::water_overlay::WaterView> {
        if !self.in_game
            || sky.medium != Medium::Water
            || self.gamemode == 3
            || self.view_perspective() != Perspective::First
        {
            return None;
        }
        let eye = self.camera.position.to_array().map(|v| v.floor() as i32);
        Some(mako_render::water_overlay::WaterView {
            brightness: self.brightness_at(eye),
            yaw_degrees: 180.0 - self.camera.yaw.to_degrees(),
            pitch_degrees: -self.camera.pitch.to_degrees(),
            alpha: mako_render::water_overlay::OVERLAY_ALPHA,
        })
    }

    fn brightness_at(&self, pos: [i32; 3]) -> f32 {
        self.light_at(pos, true)
    }

    /// Light brightness at a block. The eye fog and the vignette follow it without the night-time sky light reduction: the real
    /// client's fog stays at full strength under an open night sky.
    fn light_at(&self, [x, y, z]: [i32; 3], night_dimmed: bool) -> f32 {
        use mako_render::daylight::{celestial_angle, light_brightness, skylight_subtracted};
        let (sky, block) = self.world.entity_light(x, y, z);
        let (sky, ambient) = match self.dimension {
            Dimension::Overworld => {
                let look = crate::environment::Look::read(&self.mods);
                let angle = celestial_angle(look.time(self.day.time()));
                let dim = if night_dimmed {
                    skylight_subtracted(angle, look.weather(self.weather.view_combined()))
                } else {
                    0
                };
                (sky.saturating_sub(dim), 0.0)
            }
            Dimension::Nether => (0, 0.1),
            Dimension::End => (0, 0.0),
        };
        light_brightness(sky.max(block), ambient)
    }

    fn sky_state(&self) -> SkyState {
        let look = crate::environment::Look::read(&self.mods);
        let mut state = SkyState {
            time: look.time(self.day.time()),
            dimension: self.dimension,
            flat: self.flat_world,
            fog_start: look.fog_start,
            ..SkyState::default()
        };
        if !self.in_game {
            return state;
        }
        let eye = self.camera.position;
        let [x, y, z] = self.own_position().map(|v| v.floor() as i32);
        let biome = self.world.biome_at(x, z);
        state.temperature = mako_render::biome_colors::temperature_at(biome, x, y, z);
        state.eye_y = self.own_position()[1] as f32;
        state.camera_y = eye.y;
        state.fog_brightness = self.eye_fog.value();
        state.medium = eye_medium(&self.world, eye.to_array().map(f64::from));
        state.respiration = self
            .world
            .inventory
            .max_armor_enchantment_level(ENCHANTMENT_RESPIRATION)
            .clamp(0, 3) as u8;
        state.water_breathing = self.world.effects.get(EFFECT_WATER_BREATHING).is_some();
        state.blindness = self
            .world
            .effects
            .get(EFFECT_BLINDNESS)
            .map_or(0, |effect| effect.duration);
        state.night_vision = self
            .world
            .effects
            .get(EFFECT_NIGHT_VISION)
            .map_or(0.0, |effect| {
                mako_render::daylight::night_vision_strength(effect.duration, 0.0)
            });
        state
    }

    fn update_weather(&mut self, dt: f32) {
        let Some(gfx) = &mut self.gfx else {
            return;
        };
        let overworld = self.dimension == Dimension::Overworld;
        let view = crate::environment::Look::read(&self.mods).weather(self.weather.view());
        gfx.renderer.set_cloud_weather(view.rain, view.thunder);
        gfx.renderer.set_weather(view);
        if self.weather.take_bolts_dirty() {
            gfx.renderer.set_bolts(self.weather.bolts());
        }
        let eye = self.camera.position.to_array();
        let radius = rain_radius(self.game_options.fancy_graphics);
        let raining = overworld && view.rain > 0.0;
        if self
            .rain_cache
            .refresh(&self.world, eye, radius, raining, dt)
        {
            gfx.renderer
                .set_rain_columns(self.rain_cache.columns(), radius);
        }
    }

    fn update_audio(&mut self) {
        let yaw = (std::f32::consts::PI - self.camera.yaw).to_degrees();
        self.sounds.set_listener(self.camera.position, yaw);
        let context = Some(music_context(
            self.in_game,
            self.gamemode,
            self.dimension,
            self.hud.server_ui.boss.is_showing(),
            self.credits,
        ));
        if context != self.music_context {
            self.music_context = context;
            self.sounds.set_music(context);
        }
    }

    fn save_settings(&mut self) {
        self.settings.capture_sound(self.sounds.volumes());
        self.settings.cape = crate::cosmetics::current();
        self.settings.hat = crate::model_cosmetics::hat().map(|hat| hat.to_string());
        if let Err(error) = self.settings.save(settings_path().as_deref()) {
            log::warn!("cannot save settings: {error}");
        }
    }

    fn options_event(&mut self, event: &WindowEvent) -> bool {
        let Some(gfx) = &self.gfx else {
            return false;
        };
        let (width, height) = gfx.renderer.size();
        let scale = self.gui_scale(width, height);
        let size = (width as f32 / scale, height as f32 / scale);
        let before = self.game_options.clone();
        let volumes = self.sounds.volumes();
        let menu = &mut self.options_menu;
        let options = &mut self.game_options;
        let outcome = match event {
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = (position.x as f32 / scale, position.y as f32 / scale);
                self.hud.set_cursor(x, y);
                self.menu.set_cursor(x, y);
                menu.set_cursor(x, y, size, options, volumes)
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => menu.press(*button, size, options, volumes),
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => menu.release(),
            WindowEvent::MouseInput { .. } => return true,
            WindowEvent::MouseWheel { delta, .. } => {
                menu.wheel(wheel_notches(*delta), size);
                return true;
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return true;
                };
                if event.state != ElementState::Pressed || event.repeat {
                    return true;
                }
                menu.key(code, options)
            }
            _ => return false,
        };
        if outcome.click {
            self.sounds.ui_click();
        }
        if outcome.packs {
            self.open_pack_menu();
        }
        if outcome.sound {
            self.save_settings();
        }
        if self.game_options != before {
            self.apply_options();
            self.hud
                .set_chat_settings(ChatSettings::new(&self.game_options, self.mods.ui.chat));
            self.send_client_settings();
        }
        if self.options_menu.needs_languages() {
            self.options_menu.set_languages(
                crate::language::available_languages()
                    .into_iter()
                    .map(|info| {
                        let display = info.display();
                        (info.code, display)
                    })
                    .collect(),
            );
        }
        if outcome.language {
            self.reload_language();
        }
        if outcome.save {
            self.save_options();
        }
        if let Some(difficulty) = outcome
            .difficulty
            .and_then(mako_integrated_server::Difficulty::from_id)
        {
            self.apply_command(Change::Difficulty(difficulty));
            self.save_world(true);
        }
        if outcome.closed && outcome.resume && self.in_game {
            self.open_screen(Screen::Playing);
        }
        true
    }

    fn open_pack_menu(&mut self) {
        self.pack_inventory = pack_inventory();
        let mut menu = PackMenu::new(
            self.pack_inventory.iter().map(PackEntry::from).collect(),
            &self.game_options.resource_packs,
        );
        if let Ok(mut jar) = version(Vec::new()) {
            menu.load_vanilla_art(&mut jar);
        }
        self.pack_menu = Some(menu);
        self.pack_icons_dirty = true;
    }

    fn open_pack_browser(&mut self) {
        let dir = MinecraftDir::locate()
            .ok()
            .map(|dir| dir.resource_pack_dir());
        self.pack_browser = Some(PackBrowser::new(mako_assets::GAME_VERSION, dir));
    }

    fn apply_selected_packs(&mut self) {
        let local = selected_packs(&pack_inventory(), &self.game_options.resource_packs);
        match self.reload_packs(pack_stack(&local, self.server_pack.as_ref())) {
            Ok(()) => self.local_packs = local,
            Err(error) => log::warn!("cannot apply resource packs: {error:#}"),
        }
    }

    fn finish_pack_menu(&mut self) {
        let Some(menu) = &self.pack_menu else { return };
        let names = menu.selected();
        if !names.is_empty() || names != self.game_options.resource_packs {
            let local = selected_packs(&self.pack_inventory, &names);
            if let Err(error) = self.reload_packs(pack_stack(&local, self.server_pack.as_ref())) {
                log::warn!("cannot apply resource packs: {error:#}");
                if let Some(menu) = &mut self.pack_menu {
                    menu.set_error("Could not load the selected resource packs.".into());
                }
                return;
            }
            self.local_packs = local;
            self.game_options.resource_packs = names;
            if let Err(error) = self
                .game_options
                .save(crate::safe_mode::options_save_path(options_path()).as_deref())
            {
                log::warn!("cannot save resource pack selection: {error}");
            }
        }
        self.pack_menu = None;
        self.pack_inventory.clear();
    }

    fn send_pack_status(&mut self, hash: String, status: ResourcePackResult) -> bool {
        if let Some(net) = &mut self.net {
            match net.send_resource_pack_status(hash, status) {
                Ok(()) => return true,
                Err(error) => log::warn!("{error:#}"),
            }
        }
        false
    }

    fn answer_pack_prompt(&mut self, accept: bool) {
        let Some((request, _)) = self.pack_prompt.take() else {
            return;
        };
        self.menu.remember_pack_mode(if accept {
            PackMode::Enabled
        } else {
            PackMode::Disabled
        });
        self.begin_pack(request, accept);
        self.poll_resource_packs();
        if self.in_game && self.game_focused() {
            self.set_grab(true);
        }
    }

    fn load_level_pack(&mut self, hash: String, path: &std::path::Path) {
        if !path.is_file() {
            self.send_pack_status(hash, ResourcePackResult::FailedDownload);
            return;
        }
        if !self.send_pack_status(hash.clone(), ResourcePackResult::Accepted) {
            return;
        }
        let status = match packs::load_level(path).and_then(|pack| {
            self.reload_packs(pack_stack(&self.local_packs, Some(&pack)))?;
            self.server_pack = Some(pack);
            Ok(())
        }) {
            Ok(()) => ResourcePackResult::SuccessfullyLoaded,
            Err(error) => {
                log::warn!("world resource pack failed: {error:#}");
                ResourcePackResult::FailedDownload
            }
        };
        self.send_pack_status(hash, status);
    }

    fn begin_pack(&mut self, request: ResourcePackSend, accept: bool) {
        if !accept {
            self.send_pack_status(request.hash, ResourcePackResult::Declined);
        } else if self.send_pack_status(request.hash.clone(), ResourcePackResult::Accepted) {
            let hash = request.hash;
            let (sender, receiver) = channel();
            let cache = cache_dir().map(|dir| packs::cache_folder(&dir));
            let cancelled = Arc::new(AtomicBool::new(false));
            let (worker_hash, worker_cancelled) = (hash.clone(), cancelled.clone());
            match std::thread::Builder::new()
                .name("mako-resource-pack".into())
                .spawn(move || {
                    let pack = packs::download(
                        &request.url,
                        &worker_hash,
                        cache.as_deref(),
                        &worker_cancelled,
                        &|_, _| {},
                    );
                    let _ = sender.send(pack);
                }) {
                Ok(_) => {
                    self.pack_download = Some(PackDownload {
                        hash,
                        receiver,
                        cancelled,
                    })
                }
                Err(error) => {
                    log::warn!("cannot start the resource pack worker: {error}");
                    self.send_pack_status(hash, ResourcePackResult::FailedDownload);
                }
            }
        }
    }

    fn poll_resource_packs(&mut self) {
        let finished = self.pack_download.is_some();
        if let Some(download) = &self.pack_download {
            let pack = match download.receiver.try_recv() {
                Ok(pack) => pack,
                Err(TryRecvError::Empty) => return,
                Err(error) => Err(error.into()),
            };
            let hash = download.hash.clone();
            self.pack_download = None;
            let status = match pack.and_then(|pack| {
                self.reload_packs(pack_stack(&self.local_packs, Some(&pack)))?;
                self.server_pack = Some(pack);
                Ok(())
            }) {
                Ok(()) => ResourcePackResult::SuccessfullyLoaded,
                Err(error) => {
                    log::warn!("server resource pack failed: {error:#}");
                    ResourcePackResult::FailedDownload
                }
            };
            self.send_pack_status(hash, status);
        }
        let mode = self.menu.pack_mode();
        if self.pack_prompt.is_none()
            && mode != PackMode::Prompt
            && self.pack_download.is_none()
            && let Some(request) = self.pack_requests.pop_front()
        {
            self.begin_pack(request, mode == PackMode::Enabled);
        } else if self.pack_prompt.is_none()
            && mode == PackMode::Prompt
            && let Some(request) = self.pack_requests.pop_front()
        {
            self.pack_prompt = Some((request, PackPrompt::new()));
            self.set_grab(false);
        } else if finished && self.in_game && self.game_focused() {
            self.set_grab(true);
        }
    }

    fn pack_event(&mut self, event: &WindowEvent) -> bool {
        let Some(gfx) = &self.gfx else { return false };
        let (width, height) = gfx.renderer.size();
        let scale = self.gui_scale(width, height);
        let size = (width as f32 / scale, height as f32 / scale);
        let escape = matches!(event, WindowEvent::KeyboardInput { event, .. } if
            event.physical_key == PhysicalKey::Code(KeyCode::Escape)
                && event.state == ElementState::Pressed && !event.repeat);
        let left_press = matches!(
            event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            }
        );
        let input = matches!(
            event,
            WindowEvent::CursorMoved { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::MouseWheel { .. }
                | WindowEvent::KeyboardInput { .. }
        );
        if let Some((_, prompt)) = &mut self.pack_prompt {
            if let WindowEvent::CursorMoved { position, .. } = event {
                prompt.set_cursor((position.x as f32 / scale, position.y as f32 / scale));
            } else if let Some(accept) = if escape {
                Some(false)
            } else if left_press {
                prompt.press(size)
            } else {
                None
            } {
                self.sounds.ui_click();
                self.answer_pack_prompt(accept);
            }
            return input;
        }
        if self.pack_download.is_some() {
            return input;
        }
        if let Some(browser) = &mut self.pack_browser {
            let mut close = escape;
            if left_press {
                match browser.press(size) {
                    BrowserAction::None => {}
                    BrowserAction::Click => self.sounds.ui_click(),
                    BrowserAction::Close => {
                        self.sounds.ui_click();
                        close = true;
                    }
                }
            } else {
                match event {
                    WindowEvent::CursorMoved { position, .. } => {
                        browser.set_cursor(
                            (position.x as f32 / scale, position.y as f32 / scale),
                            size,
                        );
                    }
                    WindowEvent::MouseWheel { delta, .. } => {
                        browser.wheel(wheel_notches(*delta), size)
                    }
                    WindowEvent::MouseInput {
                        state: ElementState::Released,
                        button: MouseButton::Left,
                        ..
                    } => browser.release(),
                    WindowEvent::KeyboardInput { event, .. }
                        if event.state == ElementState::Pressed && !escape =>
                    {
                        if let PhysicalKey::Code(code) = event.physical_key {
                            browser.edit(
                                code,
                                event.text.as_deref(),
                                self.ctrl,
                                self.shift,
                                &mut self.clipboard,
                            );
                        }
                    }
                    _ => {}
                }
            }
            if close {
                self.pack_browser = None;
                self.pack_icons_dirty = true;
            }
            return input;
        }
        let Some(menu) = &mut self.pack_menu else {
            return false;
        };
        if escape {
            if !menu.cancel_confirmation() {
                self.pack_menu = None;
                self.pack_inventory.clear();
            }
        } else if left_press {
            let action = menu.press(size);
            if action != PackAction::None {
                self.sounds.ui_click();
            }
            match action {
                PackAction::None => {}
                PackAction::Click => self.pack_icons_dirty = true,
                PackAction::OpenFolder => {
                    if let Err(error) = MinecraftDir::locate()
                        .map_err(anyhow::Error::from)
                        .and_then(|dir| Ok(packs::open_folder(&dir.resource_pack_dir())?))
                    {
                        log::warn!("cannot open resource pack folder: {error:#}");
                        menu.set_error("Could not open the resource pack folder.".into());
                    }
                }
                PackAction::Download => self.open_pack_browser(),
                PackAction::Done => self.finish_pack_menu(),
            }
        } else {
            match event {
                WindowEvent::CursorMoved { position, .. } => {
                    self.pack_icons_dirty |= menu
                        .set_cursor((position.x as f32 / scale, position.y as f32 / scale), size);
                }
                WindowEvent::MouseWheel { delta, .. } => {
                    menu.wheel(wheel_notches(*delta), size);
                    self.pack_icons_dirty = true;
                }
                WindowEvent::MouseInput {
                    state: ElementState::Released,
                    button: MouseButton::Left,
                    ..
                } => {
                    menu.release();
                }
                _ => {}
            }
        }
        input
    }

    fn reload_language(&mut self) {
        let packs = pack_stack(&self.local_packs, self.server_pack.as_ref());
        let code = &self.game_options.lang;
        let lang = version(packs)
            .and_then(|mut jar| localized(&mut jar, code))
            .unwrap_or_else(|_| crate::language::load_translations(code));
        self.lang = Arc::new(lang);
        self.hud.set_lang(self.lang.clone());
        self.sync_font_mode();
    }

    fn global_key(&mut self, event: &WindowEvent) -> bool {
        let WindowEvent::KeyboardInput { event: key, .. } = event else {
            return false;
        };
        let PhysicalKey::Code(code) = key.physical_key else {
            return false;
        };
        if key.state != ElementState::Pressed || key.repeat || self.options_menu.waiting_for_key() {
            return false;
        }
        match Bind::key(code).and_then(|b| self.game_options.keys.action_for(b)) {
            Some(Action::Screenshot) if self.in_game => self.request_screenshot(),
            Some(Action::Fullscreen) => {
                self.game_options.fullscreen = !self.game_options.fullscreen;
                self.apply_options();
                self.save_options();
            }
            _ => return false,
        }
        true
    }

    fn bind_event(&mut self, bind: Bind, pressed: bool, repeat: bool) -> bool {
        let Some(action) = self.game_options.keys.action_for(bind) else {
            return false;
        };
        let first = pressed && !repeat;
        match action {
            Action::Attack => {
                if first {
                    self.clicks += 1;
                    self.mods.left_clicks.click(Instant::now());
                }
                self.attack_held = pressed;
            }
            Action::Use => {
                if first {
                    self.use_clicks += 1;
                    self.mods.right_clicks.click(Instant::now());
                }
                self.use_held = pressed;
            }
            Action::Sprint if self.mods.sprint.is_enabled() => {
                if first {
                    self.mods.sprint.press();
                }
                self.input.set(Action::Sprint, pressed);
            }
            Action::Sneak if self.mods.sneak.is_enabled() => {
                if first && !self.sneak_flying() {
                    self.mods.sneak.press();
                }
                self.input.set(Action::Sneak, pressed);
            }
            Action::PlayerList => self.hud.server_ui.set_tab_down(pressed),
            Action::Chat if first && self.in_game => {
                self.open_screen(Screen::chat(""));
            }
            Action::Command if first && self.in_game => {
                self.open_screen(Screen::chat("/"));
            }
            Action::Inventory if first => self.open_container(),
            Action::PickBlock if first => self.pick_block(),
            Action::TogglePerspective if first => self.perspective = self.perspective.next(),
            Action::SmoothCamera if first && self.physics_active() => self.cinematic.queue_toggle(),
            Action::Hotbar(slot) if first => self.select_slot(slot),
            Action::Drop if first => self.drops += 1,
            Action::StreamStartStop
            | Action::StreamPauseUnpause
            | Action::StreamCommercials
            | Action::StreamToggleMic => {}
            other => {
                self.input.set(other, pressed);
            }
        }
        true
    }

    fn sync_modifiers(&mut self, state: ModifiersState) {
        self.shift = state.shift_key();
        self.ctrl = state.control_key() && !state.alt_key();
        self.alt = state.alt_key();
        self.containers.set_shift(self.shift);
        self.containers.set_ctrl(self.ctrl);
    }

    fn release_held_input(&mut self) {
        self.mods.sneak.release();
        self.attack_held = false;
        self.use_held = false;
        self.input.clear();
    }

    /// Vanilla re-reads which bound keys are physically held when the game takes focus back, so
    /// held movement, sneak and sprint apply again at once. Attack, use, drop and hotbar keys are
    /// not re-fired, mouse buttons stay released, and toggled states are not flipped.
    fn resume_held_input(&mut self) {
        for code in self.held_codes.clone() {
            let Some(bind @ Bind::Key(_)) = Bind::from_code(code) else {
                continue;
            };
            let Some(action) = self.game_options.keys.action_for(bind) else {
                continue;
            };
            if matches!(
                action,
                Action::Forward
                    | Action::Back
                    | Action::Left
                    | Action::Right
                    | Action::Jump
                    | Action::Sneak
                    | Action::Sprint
            ) {
                self.input.set(action, true);
            }
        }
    }

    /// Keys pressed or released while a screen has the input still count as held afterwards.
    fn track_screen_key(&mut self, event: &WindowEvent) {
        let WindowEvent::KeyboardInput {
            event,
            is_synthetic: false,
            ..
        } = event
        else {
            return;
        };
        let PhysicalKey::Code(key) = event.physical_key else {
            return;
        };
        let Some(code) = crate::keybinds::input_code(Some(key), None) else {
            return;
        };
        self.track_code(code, event.state == ElementState::Pressed);
    }

    fn track_code(&mut self, code: i32, pressed: bool) {
        if !pressed {
            self.held_codes.retain(|&held| held != code);
        } else if !self.held_codes.contains(&code) && self.held_codes.len() < 16 {
            self.held_codes.push(code);
        }
    }

    fn focus_lost(&mut self) {
        self.sync_modifiers(ModifiersState::empty());
        self.release_held_input();
        self.held_codes.clear();
        self.mod_menu.cancel_capture();
        if let Some(menu) = &mut self.pack_menu {
            menu.release();
        }
        if self.in_game
            && self.waiting_for_spawn.is_none()
            && self.hud.screen == Screen::Playing
            && !self.containers.is_open()
            && !self.mod_menu.is_open()
            && !self.options_menu.is_open()
            && self.frame_stats.is_none()
        {
            self.open_screen(Screen::Paused);
        } else {
            self.set_grab(false);
        }
    }

    fn open_screen(&mut self, screen: Screen) {
        self.tab_completion.reset();
        let screen = if screen == Screen::Playing && self.is_dead() {
            Screen::dead(Instant::now())
        } else {
            screen
        };
        let playing = screen == Screen::Playing && self.waiting_for_spawn.is_none();
        self.hud.achievements.release();
        if !matches!(screen, Screen::Chat(_)) {
            self.chat_history.reset();
            self.hud.reset_chat_scroll();
        }
        if !playing {
            self.hud.server_ui.set_tab_down(false);
        }
        self.hud.screen = screen;
        self.set_grab(playing && self.game_focused());
    }

    fn open_held_book(&mut self) {
        let Some(stack) = self.world.inventory.held().cloned() else {
            return;
        };
        let unsigned = match stack.item {
            crate::book::WRITABLE_BOOK => true,
            crate::book::WRITTEN_BOOK => false,
            _ => return,
        };
        let book = Book::open(stack, &self.player_name, unsigned, Instant::now());
        self.open_screen(Screen::Book(book));
    }

    fn book_action(&mut self, action: BookAction) {
        if let Some(packet) = self.hud.book_act(action) {
            self.close_book(packet);
        }
    }

    fn close_book(&mut self, packet: Option<mako_protocol::play::ClientPacket>) {
        if let Some(packet) = packet {
            self.send_window_packets(vec![packet]);
        }
        self.open_screen(Screen::Playing);
    }

    fn open_sign_editor(&mut self, position: [i32; 3]) {
        let Some(tile) = self.world.tiles.get(position) else {
            return;
        };
        if tile.kind != TileKind::Sign {
            return;
        }
        let lines = match &tile.data {
            TileData::Sign { lines } => lines.clone(),
            _ => Default::default(),
        };
        let standing = tile.block.id() == STANDING_SIGN;
        let edit = SignEdit::new(position, lines, standing, Instant::now());
        self.open_screen(Screen::Sign(edit));
    }

    fn close_sign_editor(&mut self) {
        if let Screen::Sign(edit) = self.hud.screen.clone() {
            if let Some(survival) = self.survival.as_mut() {
                self.world.tiles.set_data(
                    edit.position,
                    TileData::Sign {
                        lines: edit.lines.clone(),
                    },
                );
                survival
                    .tiles_mut()
                    .set_sign(edit.position, edit.lines.clone());
            }
            self.send_window_packets(vec![edit.packet()]);
        }
        self.open_screen(Screen::Playing);
    }

    fn menu_action(&mut self, action: MenuAction, event_loop: &ActiveEventLoop) {
        match action {
            MenuAction::Resume | MenuAction::CancelLink => self.open_screen(Screen::Playing),
            MenuAction::SignDone => self.close_sign_editor(),
            MenuAction::Book(action) => self.book_action(action),
            MenuAction::Options => {
                self.options_menu.open(true, self.difficulty);
                if self.survival.is_some() && self.world_save.is_some() {
                    self.options_menu.allow_difficulty_change();
                }
            }
            MenuAction::Achievements | MenuAction::Statistics => {
                use mako_protocol::play::serverbound::ClientStatus;
                let mut requested = false;
                if let Some(net) = &mut self.net {
                    match net.send_packets(vec![ClientPacket::ClientStatus(ClientStatus {
                        action: ClientStatus::REQUEST_STATS,
                    })]) {
                        Ok(()) => requested = true,
                        Err(error) => log::warn!("{error:#}"),
                    }
                }
                self.hud.stats.open(requested, Instant::now());
                if action == MenuAction::Achievements {
                    let session_id = self.options.session.as_ref().map_or_else(
                        || self.options.name.clone(),
                        |session| session.uuid.replace('-', ""),
                    );
                    self.hud.achievements = mako_client_base::achievements::Map::new(&session_id);
                    self.open_screen(Screen::Achievements);
                } else {
                    self.open_screen(Screen::Statistics);
                }
            }
            MenuAction::Pause => self.open_screen(Screen::Paused),
            MenuAction::StatTab(tab) => self.hud.stats.select(tab),
            MenuAction::StatSort(column) => self.hud.stats.sort(column),
            MenuAction::OpenLink => {
                if let Screen::ConfirmLink(url) = self.hud.screen.clone()
                    && let Err(error) = links::open(&url)
                {
                    log::warn!("cannot open {}: {error}", mako_auth::redact(&url));
                }
                self.open_screen(Screen::Playing);
            }
            MenuAction::Quit => {
                let _ = event_loop;
                self.leave_game(Page::Servers { selected: None });
            }
            MenuAction::Respawn if self.survival.is_some() => self.respawn_local(),
            MenuAction::Respawn => {
                if let Some(net) = &mut self.net
                    && let Err(error) = net.send_respawn()
                {
                    log::warn!("{error:#}");
                }
                self.open_screen(Screen::Playing);
            }
            MenuAction::ConfirmDeathQuit => self.open_screen(Screen::ConfirmDeathQuit),
            MenuAction::QuitToTitle => self.quit_to_title(),
            MenuAction::ConfirmAccountSwitch => self.open_screen(Screen::ConfirmAccountSwitch),
            MenuAction::SwitchAccount => {
                self.leave_game(Page::Title);
                self.menu.open_accounts();
                self.request_accounts();
            }
        }
    }

    fn request_accounts(&mut self) {
        let sent = match &mut self.launcher {
            Some(link) => link.request_accounts(),
            None => Err(crate::launcher_link::CLOSED.into()),
        };
        if let Err(message) = sent {
            self.menu.account_failed(message);
        }
    }

    fn poll_launcher(&mut self) {
        let open = self
            .launcher
            .as_ref()
            .is_some_and(crate::launcher_link::LauncherLink::is_open);
        self.hud.account_switch = open;
        self.menu.set_accounts_available(open);
        let Some(link) = &mut self.launcher else {
            return;
        };
        if self
            .mod_menu
            .importer_mut()
            .is_some_and(|importer| importer.applying_changes())
        {
            return;
        }
        let Some(event) = link.poll() else {
            return;
        };
        use crate::launcher_link::LinkEvent;
        match event {
            LinkEvent::Accounts(mut accounts) => {
                let playing = self.options.session.as_ref().map(|session| &session.uuid);
                for account in &mut accounts {
                    account.active =
                        playing.is_some_and(|uuid| uuid.eq_ignore_ascii_case(&account.uuid));
                }
                self.menu.show_accounts(accounts);
            }
            LinkEvent::Session(session) if self.in_game => {
                log::warn!("ignored a new session for {} while in game", session.name);
            }
            LinkEvent::Session(session) => self.apply_session(session),
            LinkEvent::Adding(progress) => {
                if self.menu.add_progress(progress) {
                    self.request_accounts();
                }
            }
            LinkEvent::Failed(message) => self.menu.account_failed(message),
            LinkEvent::Closed => {
                self.hud.account_switch = false;
                self.menu.set_accounts_available(false);
            }
        }
    }

    fn apply_session(&mut self, session: mako_auth::GameSession) {
        self.mods.save();
        if !crate::safe_mode::active() {
            self.mods = Mods::load(mods_path(Some(&session.uuid), &session.name));
        }
        if self
            .options
            .session
            .as_ref()
            .is_none_or(|previous| !previous.uuid.eq_ignore_ascii_case(&session.uuid))
        {
            self.mod_menu.reset_hud_history();
        }
        if let Some(importer) = self.mod_menu.importer_mut() {
            importer.set_player(mako_import::Player {
                uuid: Some(session.uuid.clone()),
                name: session.name.clone(),
            });
        }
        if self.options.benchmark.is_none() && !self.options.smoke {
            self.cosmetics_sync = crate::cosmetics_sync::CosmeticsSync::start(
                mako_auth::Endpoints::default(),
                Some(session.clone()),
            );
        }
        self.options.name = session.name.clone();
        self.player_name = session.name.clone();
        self.menu.account_switched(&session.name);
        self.options.session = Some(session);
    }

    fn chat_clicked(&mut self, click: &Click) {
        match click {
            Click::OpenUrl(url) if links::is_allowed(url) => {
                if self.hud.chat_links_prompt() {
                    self.open_screen(Screen::ConfirmLink(url.clone()));
                } else if let Err(error) = links::open(url) {
                    log::warn!("cannot open {}: {error}", mako_auth::redact(url));
                }
            }
            Click::OpenUrl(url) => log::warn!("refusing to open {}", mako_auth::redact(url)),
            Click::Screenshot(action, path) => {
                let update = self.screenshot_actions.run(*action, path);
                self.apply_screenshot_update(update);
            }
            Click::RunCommand(command) => self.send_chat(command),
            Click::SuggestCommand(text) => {
                self.tab_completion.reset();
                self.hud.screen = Screen::chat(text);
            }
        }
    }

    fn fill_peakstone_world(&self) {
        if self.peakstone.is_empty() {
            return;
        }
        let mut shared = self.peakstone.frame_mut();
        shared.own_entity = self.net.as_ref().and_then(|net| net.own_entity_id());
        let feet = shared.position;
        let (under_roof, biome) = feet.map_or((false, 0), |at| {
            let (x, y, z) = (
                at.x.floor() as i32,
                at.y.floor() as i32,
                at.z.floor() as i32,
            );
            (
                crate::peakstone_world::under_roof(&self.world, x, y, z),
                self.world.biome_at(x, z),
            )
        });
        shared.world_info = peakstone_host::WorldInfo {
            dimension: dimension_id(self.dimension),
            time_of_day: self.gameplay_day_time().rem_euclid(24_000) as u32,
            under_roof,
            biome,
            biome_name: feet
                .map(|_| crate::debug_screen::biome_name(biome).to_owned())
                .unwrap_or_default(),
        };
        shared.waypoints = self
            .waypoint_scope()
            .map(|(server, world)| {
                self.waypoints
                    .list(&server, world)
                    .iter()
                    .take(256)
                    .map(|w| peakstone_host::WaypointInfo {
                        name: w.name.clone(),
                        x: w.x,
                        y: w.y,
                        z: w.z,
                        color: (w.color << 8) | 0xff,
                        enabled: w.visible,
                    })
                    .collect()
            })
            .unwrap_or_default();
    }

    fn peakstone_camera(&self) -> Option<peakstone_host::CameraOverride> {
        if !self.in_game {
            return None;
        }
        let policy = &self.mods.policy;
        self.peakstone.camera_override(&|id| policy.allows(id))
    }

    fn peakstone_captures(&self) -> bool {
        self.peakstone_camera()
            .is_some_and(|camera| camera.capture_input)
    }

    fn view_perspective(&self) -> Perspective {
        if self.peakstone_camera().is_some() {
            return Perspective::Back;
        }
        let snap = self.mods.config.choice(mako_mods::FREELOOK, "mode") == FREELOOK_SNAP;
        let third = snap || self.mods.config.flag(mako_mods::FREELOOK, "third_person");
        let first = snap || self.perspective == Perspective::First;
        if first && third && self.mods.freelook.is_active() {
            Perspective::Back
        } else {
            self.perspective
        }
    }

    fn view_fov_scale(&self) -> f32 {
        let in_water = eye_medium(&self.world, self.camera.position.to_array().map(f64::from))
            == Medium::Water;
        let death = self
            .view_hurt
            .death_ticks()
            .map(|ticks| ticks as f32 + self.sim.alpha() as f32);
        fov::view_scale(in_water, death)
    }

    fn render_camera(&mut self, dt: f32) -> Camera {
        let mut first = self.camera;
        first.fov_y = fov::base_radians(first.fov_y, self.mods.visual.custom_fov);
        if self.physics_active() {
            first.fov_y *= self.fov_ease.factor(self.sim.alpha() as f32);
        }
        first.fov_y *= self.view_fov_scale();
        first.fov_y = fov::clamp_view(self.mods.zoom.apply_fov(first.fov_y, dt));
        if let Some(detached) = self.peakstone_camera() {
            first.set_eye(glam::DVec3::new(detached.x, detached.y, detached.z));
            first.yaw = camera_yaw(detached.yaw);
            first.pitch = camera_pitch(detached.pitch.clamp(-90.0, 90.0));
            return first;
        }
        if let Some((yaw, pitch)) = self.mods.freelook.angles() {
            first.yaw = camera_yaw(yaw);
            first.pitch = camera_pitch(pitch);
        }
        if let Some((position, yaw, pitch)) = self.spectated_view() {
            first.set_eye(position.as_dvec3());
            first.yaw = camera_yaw(yaw);
            first.pitch = camera_pitch(pitch);
            return first;
        }
        if let Some((position, yaw, pitch)) = self.sleeping_view() {
            first.set_eye(position.as_dvec3());
            first.yaw = camera_yaw(yaw);
            first.pitch = camera_pitch(pitch);
            return first;
        }
        let perspective = self.view_perspective();
        let world = &self.world;
        let scratch = &mut self.camera_scratch;
        render_camera(&first, perspective, |from, to| {
            trace_any_block_point(
                world,
                from.as_dvec3().to_array(),
                to.as_dvec3().to_array(),
                scratch,
            )
            .map(|hit| DVec3::from_array(hit).as_vec3())
        })
    }

    fn spectated_view(&self) -> Option<(Vec3, f32, f32)> {
        let id = self.camera_entity?;
        let entity = self.world.entities.get(id)?;
        let sample = self.animator.get(id)?.sample(self.animator.partial());
        let eye = match entity.kind {
            EntityKind::Player { .. } if entity.is_sneaking() => SNEAKING_EYE_HEIGHT,
            EntityKind::Player { .. } => PLAYER_EYE_HEIGHT,
            EntityKind::Mob { kind } => {
                mob_size(kind).map_or(0.0, |size| size.height * MOB_EYE_SCALE)
            }
            _ => 0.0,
        };
        Some((
            sample.position + Vec3::Y * eye,
            sample.body_yaw + sample.head_yaw,
            sample.pitch,
        ))
    }

    fn open_mod_menu(&mut self) {
        self.mod_menu.open(crate::mod_menu::Page::HudEditor);
        self.mod_menu.set_options(&self.game_options);
        self.hud.server_ui.set_tab_down(false);
        self.set_grab(false);
        self.center_mod_menu_cursor();
    }

    fn pack_names(&self) -> Vec<String> {
        if self.mods.active(mako_mods::PACK_DISPLAY) {
            pack_names(&self.local_packs)
        } else {
            Vec::new()
        }
    }

    fn mod_key(&self, id: &str, code: Option<i32>, pressed: bool) -> bool {
        let bind = self.mods.config.key(id, "key");
        match code {
            Some(code) if pressed => bind.pressed(code, |held| self.held_codes.contains(&held)),
            Some(code) => !bind.is_empty() && code == bind.trigger(),
            None => false,
        }
    }

    fn sneak_flying(&self) -> bool {
        self.free_fly || self.sim.player.abilities.flying
    }

    fn sneak_input(&mut self, held: bool) -> bool {
        if !self.mods.sneak.is_enabled() {
            return held;
        }
        let flying = self.sneak_flying();
        if flying {
            self.mods.sneak.release();
        }
        self.game_focused() && self.mods.sneak.key_down(held, flying)
    }

    fn freelook_key(&mut self, code: Option<i32>, pressed: bool, repeat: bool) -> bool {
        if !self.mods.active(mako_mods::FREELOOK)
            || !self.mod_key(mako_mods::FREELOOK, code, pressed)
        {
            return false;
        }
        if repeat {
            return true;
        }
        let toggle = self.mods.config.choice(mako_mods::FREELOOK, "mode") != FREELOOK_HOLD;
        if pressed {
            if toggle && self.mods.freelook.is_active() {
                self.mods.freelook.end();
            } else if self.physics_active() && self.grabbed {
                let player = &self.sim.player;
                self.mods.freelook.begin(player.yaw, player.pitch);
            }
        } else if !toggle {
            self.mods.freelook.end();
        }
        true
    }

    fn playing_bind(
        &mut self,
        trigger: LookTrigger,
        pressed: bool,
        repeat: bool,
        synthetic: bool,
    ) -> bool {
        let code = trigger_code(trigger);
        if let Some(code) = code.filter(|_| !synthetic) {
            if !pressed {
                self.held_codes.retain(|&held| held != code);
            } else if !self.held_codes.contains(&code) && self.held_codes.len() < 16 {
                self.held_codes.push(code);
            }
        }
        let zoom_key = !synthetic
            && self.mods.active(mako_mods::ZOOM)
            && self.mod_key(mako_mods::ZOOM, code, pressed);
        if zoom_key && !pressed {
            self.mods.zoom.set_held(false);
        }
        if self.freelook_key(code, pressed, repeat) {
            return true;
        }
        if !synthetic
            && pressed
            && !repeat
            && self.mods.active(mako_mods::STOPWATCH)
            && self.mod_key(mako_mods::STOPWATCH, code, pressed)
        {
            self.mods.stopwatch.press(Instant::now());
            return true;
        }
        if !synthetic
            && pressed
            && !repeat
            && self.mod_key(mako_mods::FULLBRIGHT, code, pressed)
            && self.mods.toggle(mako_mods::FULLBRIGHT)
        {
            return true;
        }
        if !synthetic
            && pressed
            && !repeat
            && self.mods.active(mako_mods::WAYPOINTS)
            && self.mod_key(mako_mods::WAYPOINTS, code, pressed)
        {
            self.open_waypoint_menu();
            return true;
        }
        if !synthetic
            && pressed
            && !repeat
            && self.mods.active(mako_mods::PACK_DISPLAY)
            && self.mod_key(mako_mods::PACK_DISPLAY, code, pressed)
        {
            self.open_pack_organizer();
            return true;
        }
        let bind = match trigger {
            LookTrigger::Key(code) => Bind::key(code),
            LookTrigger::Mouse(button) => Bind::mouse(button),
        };
        if bind.is_some_and(|bind| self.bind_event(bind, pressed, repeat)) {
            return true;
        }
        if zoom_key && self.grabbed && self.game_focused() && self.physics_active() {
            if pressed && !repeat {
                self.mods.zoom.set_held(true);
            }
            return true;
        }
        false
    }

    fn gameplay_left_press(&mut self) {
        self.playing_bind(LookTrigger::Mouse(MouseButton::Left), true, false, false);
    }

    fn sprint_state(&self) -> SprintState {
        let player = &self.sim.player;
        if self.mods.sprint.is_latched() {
            SprintState::Toggled
        } else if player.sprinting {
            SprintState::Sprinting
        } else if player.sneaking {
            SprintState::Sneaking
        } else {
            SprintState::Idle
        }
    }

    fn mod_menu_event(&mut self, event: &WindowEvent) -> bool {
        let Some(gfx) = &self.gfx else {
            return false;
        };
        let (width, height) = gfx.renderer.size();
        let view = Viewport::new(width, height, self.gui_scale(width, height));
        self.mod_menu.set_options(&self.game_options);
        let info = self.hud_info();
        let (hud_speed, hud_saturation) = (self.hud_speed(), self.hud_saturation());
        let hud_doll = self.hud_doll();
        let ping = self.hud_ping();
        let keys = self.input.hud_keys(self.attack_held, self.use_held);
        let sprint = self.sprint_state();
        let now = Instant::now();
        let combo = self.mods.combo.value(now);
        let memory = self.hud_memory(now);
        let pack_names = self.pack_names();
        let frame = HudFrame {
            font: &self.font,
            items: &self.item_icons,
            inventory: &self.world.inventory,
            lang: &self.lang,
            server_ui: Some(&self.hud.server_ui),
            fps: info.fps,
            ping,
            item_count: self.hud_item_count(),
            playtime: self.session_started_at.elapsed().as_secs(),
            day: self.hud_day(),
            stopwatch: self.mods.stopwatch.elapsed(now),
            combo,
            ender_pearl: self
                .mods
                .cooldown_seconds(mako_mods::Cooldown::EnderPearl, now),
            golden_apple: self
                .mods
                .cooldown_seconds(mako_mods::Cooldown::GoldenApple, now),
            server: self.server.as_deref(),
            server_icon: self.menu.connected_icon_slot(),
            memory,
            cps: (0, 0),
            keys,
            position: info.position,
            yaw: info.yaw,
            sprint,
            sneak_toggled: self.mods.sneak.is_latched(),
            potions: self.potions.lines(),
            block: None,
            packs: &pack_names,
            server_pack: self.server_pack.as_ref().map(|_| "Server pack"),
            speed: hud_speed,
            saturation: hud_saturation,
            action_bar: None,
            doll: hud_doll,
            modern: None,
            sample: false,
        };
        let outcome = match event {
            WindowEvent::MouseInput { .. } | WindowEvent::KeyboardInput { .. }
                if self.mod_menu.peakstone_capturing() =>
            {
                let Some((button, pressed)) = crate::peakstone_mods::input(event) else {
                    return true;
                };
                self.mod_menu.peakstone_capture(button, pressed)
            }
            _ => {
                let Some(input) = MenuInput::of(event) else {
                    return matches!(event, WindowEvent::KeyboardInput { .. });
                };
                let held = Held {
                    shift: self.shift,
                    ctrl: self.ctrl,
                };
                match self.mod_menu.handle(
                    input,
                    view,
                    &mut self.mods,
                    &frame,
                    held,
                    &mut self.clipboard,
                ) {
                    Handled::Done => return true,
                    Handled::Changed => {
                        self.apply_mod_menu_options();
                        return true;
                    }
                    Handled::Outcome(outcome) => outcome,
                }
            }
        };
        if outcome.click {
            self.sounds.ui_click();
        }
        match self.mod_menu.take_clipboard_request() {
            Some(crate::mod_menu::ClipboardRequest::Copy(text)) => {
                mako_inventory::text_edit::Clipboard::set(&mut self.clipboard, &text);
            }
            Some(crate::mod_menu::ClipboardRequest::Paste) => {
                let text = mako_inventory::text_edit::Clipboard::get(&mut self.clipboard)
                    .unwrap_or_default();
                self.mod_menu.paste_profile_code(&text, &mut self.mods);
            }
            Some(crate::mod_menu::ClipboardRequest::PasteTheme) => {
                let text = mako_inventory::text_edit::Clipboard::get(&mut self.clipboard)
                    .unwrap_or_default();
                self.mod_menu.paste_theme_code(&text, &mut self.mods);
            }
            None => {}
        }
        self.apply_mod_menu_options();
        if outcome.save_settings {
            self.save_settings();
        }
        if outcome.closed && self.in_game && self.game_focused() {
            self.set_grab(true);
        }
        true
    }

    fn apply_mod_menu_options(&mut self) {
        if let Some(options) = self.mod_menu.take_options() {
            let record = options.record_packets;
            let toggled = record != self.game_options.record_packets;
            let packs_changed = options.resource_packs != self.game_options.resource_packs;
            self.game_options = options;
            crate::model_cosmetics::set_hats_replace_helmets(self.game_options.hat_replaces_helmet);
            if packs_changed {
                self.apply_selected_packs();
            }
            if toggled
                && let Some(note) = self.net.as_mut().and_then(|net| net.set_recording(record))
            {
                self.recording_chat(&note);
            }
            self.apply_options();
            self.hud
                .set_chat_settings(ChatSettings::new(&self.game_options, self.mods.ui.chat));
        }
        if self.mod_menu.take_save() {
            self.save_options();
            self.save_settings();
        }
    }

    fn center_mod_menu_cursor(&mut self) {
        let Some(gfx) = &self.gfx else {
            return;
        };
        let (width, height) = gfx.renderer.size();
        let view = Viewport::new(width, height, self.gui_scale(width, height));
        let Some((x, y)) = self.mod_menu.take_cursor_request(view) else {
            return;
        };
        let center = winit::dpi::PhysicalPosition::new(f64::from(x), f64::from(y));
        if let Err(error) = gfx.window.set_cursor_position(center) {
            log::debug!("cannot move the cursor to the centre: {error}");
        }
    }

    /// The entity cull frustum, built from the camera-relative view so it
    /// keeps its precision far from 0,0 (the absolute f32 view lost whole
    /// blocks at 900,000 and made players flicker out of view).
    fn view_frustum(&self, camera: &Camera) -> OriginFrustum {
        let (aspect, eye) = self.view_shape();
        camera.origin_frustum(aspect, eye)
    }

    /// Aspect ratio and the eye transform (roll, bobbing, warp) of the view.
    fn view_shape(&self) -> (f32, Mat4) {
        let aspect = self.gfx.as_ref().map_or(16.0 / 9.0, |gfx| {
            let (w, h) = gfx.renderer.size();
            w as f32 / h.max(1) as f32
        });
        let eye = view_roll(self.view_roll_sample())
            * camera_bob(self.game_options.view_bobbing, self.view_bob_sample())
            * self.view_warp_sample();
        (aspect, eye)
    }

    fn move_folder_waypoints(&mut self, folder: &str, id: &str) {
        let (Some(from), Some(to)) = (
            mako_mods::waypoint_server_key(None, Some(folder)),
            mako_mods::waypoint_server_key(None, Some(id)),
        ) else {
            return;
        };
        let previous = self.waypoints.clone();
        if !self.waypoints.move_server(&from, &to) {
            return;
        }
        if let Some(path) = &self.waypoints_file
            && let Err(error) = self.waypoints.save(path)
        {
            log::warn!("cannot save the waypoints: {error}");
            self.waypoints = previous;
        }
    }

    /// The waypoint marker view: camera-relative, so marker positions go in
    /// relative to `render_camera.render_origin()`.
    fn marker_view(&self, render_camera: &Camera) -> Mat4 {
        let (aspect, eye) = self.view_shape();
        render_camera.relative_view_proj_with(aspect, eye)
    }

    fn waypoint_scope(&self) -> Option<(String, &'static str)> {
        if !self.in_game {
            return None;
        }
        let world = self.world_save.as_ref().and_then(|save| {
            let id = save.meta().id.as_str();
            (!id.is_empty())
                .then_some(id)
                .or(self.world_folder.as_deref())
        });
        let server = mako_mods::waypoint_server_key(self.server.as_deref(), world)?;
        Some((
            server,
            mako_mods::waypoint_world_key(dimension_id(self.dimension)),
        ))
    }

    fn open_waypoint_menu(&mut self) {
        let Some((server, world)) = self.waypoint_scope() else {
            return;
        };
        let suggested = self.waypoints.next_name(&server, world);
        let color = self.waypoints.next_color(&server, world);
        self.waypoint_menu = Some(WaypointMenu::new((server, world), &suggested, color));
        self.set_grab(false);
    }

    fn close_waypoint_menu(&mut self) {
        self.waypoint_menu = None;
        if self.in_game && self.game_focused() {
            self.set_grab(true);
        }
    }

    fn open_pack_organizer(&mut self) {
        self.open_pack_menu();
        self.set_grab(false);
    }

    fn apply_waypoint_action(&mut self, action: WaypointAction) {
        let menu_scope = self.waypoint_menu.as_ref().map(WaypointMenu::scope);
        let Some((server, world)) = self
            .waypoint_scope()
            .filter(|scope| menu_scope == Some(scope))
        else {
            self.close_waypoint_menu();
            return;
        };
        let previous = self.waypoints.clone();
        let changed = match action {
            WaypointAction::None => false,
            WaypointAction::Done => {
                self.close_waypoint_menu();
                false
            }
            WaypointAction::Add { name, color } => {
                let player = &self.sim.player;
                let at = (
                    player.x.floor() as i32,
                    player.y.floor() as i32,
                    player.z.floor() as i32,
                );
                let added =
                    self.waypoints
                        .add(&server, world, mako_mods::Waypoint::new(&name, at, color));
                if added && let Some(menu) = &mut self.waypoint_menu {
                    menu.reset(
                        &self.waypoints.next_name(&server, world),
                        self.waypoints.next_color(&server, world),
                    );
                }
                added
            }
            WaypointAction::Edit {
                index,
                original,
                name,
                color,
            } => {
                let same = self.waypoints.list(&server, world).get(index) == Some(&original);
                let edited = same && self.waypoints.edit(&server, world, index, &name, color);
                if let Some(menu) = &mut self.waypoint_menu {
                    menu.reset(
                        &self.waypoints.next_name(&server, world),
                        self.waypoints.next_color(&server, world),
                    );
                }
                edited
            }
            WaypointAction::Toggle(index) => self
                .waypoints
                .list_mut(&server, world)
                .and_then(|list| list.get_mut(index))
                .map(|waypoint| waypoint.visible = !waypoint.visible)
                .is_some(),
            WaypointAction::Delete(index) => self.waypoints.remove(&server, world, index).is_some(),
        };
        if changed
            && let Some(path) = &self.waypoints_file
            && let Err(error) = self.waypoints.save(path)
        {
            log::warn!("cannot save the waypoints: {error}");
            self.waypoints = previous;
            if let Some(menu) = &mut self.waypoint_menu {
                menu.reset(
                    &self.waypoints.next_name(&server, world),
                    self.waypoints.next_color(&server, world),
                );
            }
            self.recording_chat("The waypoint change could not be saved.");
        }
    }

    fn waypoint_event(&mut self, event: &WindowEvent) -> bool {
        if self.waypoint_menu.is_none() {
            return false;
        }
        let scope = self.waypoint_scope();
        if !self.mods.active(mako_mods::WAYPOINTS) || scope.is_none() {
            self.close_waypoint_menu();
            return false;
        }
        if scope.as_ref() != self.waypoint_menu.as_ref().map(WaypointMenu::scope) {
            self.close_waypoint_menu();
            return true;
        }
        let list = scope.as_ref().map_or(&[][..], |(server, world)| {
            self.waypoints.list(server, world)
        });
        let count = list.len();
        let Some(gfx) = &self.gfx else { return false };
        let (width, height) = gfx.renderer.size();
        let scale = self.gui_scale(width, height);
        let size = (width as f32 / scale, height as f32 / scale);
        let Some(menu) = &mut self.waypoint_menu else {
            return false;
        };
        let action = match event {
            WindowEvent::CursorMoved { position, .. } => {
                menu.set_cursor((position.x as f32 / scale, position.y as f32 / scale));
                WaypointAction::None
            }
            WindowEvent::MouseWheel { delta, .. } => {
                menu.wheel(wheel_notches(*delta), count, size);
                WaypointAction::None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let action = menu.press(list, size);
                self.sounds.ui_click();
                action
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let key = match event.physical_key {
                    PhysicalKey::Code(code) => Some(code),
                    PhysicalKey::Unidentified(_) => None,
                };
                if key.is_some_and(|code| {
                    menu.edit_text(code, self.ctrl, self.shift, &mut self.clipboard)
                }) {
                    WaypointAction::None
                } else {
                    menu.key(key, event.text.as_deref(), event.repeat)
                }
            }
            WindowEvent::MouseInput { .. } | WindowEvent::KeyboardInput { .. } => {
                WaypointAction::None
            }
            _ => return false,
        };
        self.apply_waypoint_action(action);
        true
    }

    fn marker_style(&self) -> Option<MarkerStyle> {
        if !self.mods.active(mako_mods::WAYPOINTS) {
            return None;
        }
        let config = &self.mods.config;
        let max_distance = match config.value(mako_mods::WAYPOINTS, "max_distance") {
            Some(mako_mods::SettingValue::Number(value)) => f64::from(value),
            _ => 0.0,
        };
        Some(MarkerStyle {
            beacon: config.flag(mako_mods::WAYPOINTS, "beacon"),
            distance: config.flag(mako_mods::WAYPOINTS, "distance"),
            max_distance,
        })
    }

    fn view_roll_sample(&self) -> f32 {
        if self.in_game && self.physics_active() {
            self.view_hurt.roll(self.sim.alpha() as f32) * self.mods.visual.hurt_scale
        } else {
            0.0
        }
    }

    fn view_bob_sample(&self) -> Bobbing {
        if self.in_game
            && self.physics_active()
            && self.game_options.view_bobbing
            && !self.view_perspective().is_third()
        {
            self.view_bob.sample(self.sim.alpha() as f32)
        } else {
            Bobbing::default()
        }
    }

    fn boss_in_view(&self, camera: &Camera) -> impl Fn(&Entity) -> bool + use<> {
        let frustum = self.view_frustum(camera);
        let eye = camera.position;
        move |entity: &Entity| {
            let EntityKind::Mob { kind } = entity.kind else {
                return false;
            };
            if kind == MOB_ENDER_DRAGON {
                let (x, y, z) = entity.pos.to_blocks();
                let at = Vec3::new(x as f32, y as f32, z as f32);
                return entity
                    .render_range()
                    .is_none_or(|range| at.distance_squared(eye) < range * range);
            }
            let Some(size) = mob_size(kind) else {
                return true;
            };
            let (x, y, z) = entity.pos.to_blocks();
            let half = size.width / 2.0;
            frustum.intersects_around(
                DVec3::new(x, y, z),
                Vec3::new(-half, 0.0, -half),
                Vec3::new(half, size.height, half),
            )
        }
    }

    fn send_chat(&mut self, text: &str) {
        if let Some(net) = &mut self.net
            && let Err(error) = net.send_chat(text)
        {
            log::warn!("{error:#}");
        }
    }

    fn send_typed_chat(&mut self, text: &str) {
        if self.hud.can_send_chat(text) {
            if self.net.is_some() {
                self.send_chat(text);
            } else {
                self.local_chat(text);
            }
            return;
        }
        let message = self
            .lang
            .get("chat.cannotSend")
            .unwrap_or("You cannot send chat messages");
        let line = format!("\u{a7}c{message}");
        self.hud.push_chat(
            chat::legacy(&line, mako_render::rgb(0xffffff)),
            1,
            Instant::now(),
        );
    }

    fn local_chat(&mut self, text: &str) {
        let now = Instant::now();
        let white = mako_render::rgb(0xffffff);
        if text.starts_with('/') && self.local_command(text) {
            return;
        }
        if text.starts_with('/') {
            let message = self
                .lang
                .get("commands.generic.notFound")
                .unwrap_or(UNKNOWN_COMMAND);
            let line = format!("\u{a7}c{message}");
            self.hud.push_chat(chat::legacy(&line, white), 0, now);
            return;
        }
        if text.trim().is_empty() {
            return;
        }
        let line = format!("<{}> {text}", self.player_name);
        self.hud.push_chat(chat::legacy(&line, white), 0, now);
    }

    fn tab_complete_chat(&mut self, line: Field) {
        let mut text = line.before_cursor();
        let request = self.tab_completion.tab(&mut text);
        let local = request && self.net.is_none();
        if request && !local {
            self.request_tab_complete(&text);
        }
        let matches = if local {
            self.with_command_context(|context| commands::complete(&text, context))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        self.hud.screen = Screen::chat_at(&text, &line.after_cursor());
        if local {
            self.apply_tab_matches(matches, Instant::now());
        }
    }

    fn with_command_context<R>(&self, run: impl FnOnce(&commands::Context) -> R) -> Option<R> {
        let meta = self.world_save.as_ref()?.meta();
        let survival = self.survival.as_ref()?;
        let effects: Vec<u8> = self.world.effects.iter().map(|effect| effect.id).collect();
        let player = &self.sim.player;
        Some(run(&commands::Context {
            player: &self.player_name,
            position: [player.x, player.y, player.z],
            rotation: [player.yaw, player.pitch],
            seed: meta.seed,
            cheats: meta.cheats,
            ticks: survival.total_ticks(),
            rules: meta.rules,
            effects: &effects,
        }))
    }

    fn local_command(&mut self, text: &str) -> bool {
        let Some(run) = self.with_command_context(|context| commands::run(text, context)) else {
            return false;
        };
        let line = commands::render(&run.reply, &self.lang);
        let mut save = false;
        for change in run.changes {
            save |= matches!(
                change,
                Change::GameMode(_) | Change::Difficulty(_) | Change::Rules(_)
            );
            self.apply_command(change);
        }
        self.hud.push_chat(line, 1, Instant::now());
        if save {
            self.save_world(true);
        }
        true
    }

    fn apply_command(&mut self, change: Change) {
        let (Some(survival), Some(save)) = (self.survival.as_mut(), self.world_save.as_mut())
        else {
            return;
        };
        match change {
            Change::GameMode(game_mode) => {
                save.meta_mut().game_mode = game_mode;
                let mode = match game_mode {
                    GameMode::Survival => survival::Mode::Survival,
                    GameMode::Creative => survival::Mode::Creative,
                };
                survival.set_mode(mode);
                self.set_local_gamemode(mode);
            }
            Change::SetTime(ticks) => survival.set_time(ticks),
            Change::AddTime(ticks) => survival.add_time(ticks),
            Change::Teleport { position, rotation } => {
                let [x, y, z] = position;
                self.sim.spawn(x, y, z, rotation[0], rotation[1]);
                self.sim.sync_camera(&mut self.camera);
            }
            Change::Give(stack) => survival.give(&mut self.world, stack, &self.sim.player),
            Change::Weather(weather) => {
                let raining = weather != commands::Weather::Clear;
                self.weather
                    .apply_game_state(if raining { 1 } else { 2 }, 0.0);
                let thunder = weather == commands::Weather::Thunder;
                self.weather
                    .apply_game_state(8, if thunder { 1.0 } else { 0.0 });
            }
            Change::Difficulty(difficulty) => {
                save.meta_mut().difficulty = difficulty;
                self.difficulty = Some(difficulty.id());
            }
            Change::Kill => {
                survival.kill(&mut self.world, &self.sim.player);
                if !survival.is_survival() {
                    self.respawn_local();
                }
            }
            Change::Effect {
                id,
                ticks,
                amplifier,
            } => self.world.effects.apply(mako_world::Effect {
                id,
                amplifier,
                duration: ticks,
            }),
            Change::RemoveEffect(id) => self.world.effects.remove(id),
            Change::ClearEffects => self.world.effects.clear(),
            Change::Heal(amount) => survival.heal(amount),
            Change::Harm(amount) => {
                survival.hurt_player(&self.world, Damage::Magic, amount);
            }
            Change::Experience(points) => survival.add_experience(points),
            Change::Levels(levels) => survival.add_levels(levels),
            Change::Rules(rules) => {
                save.meta_mut().rules = rules;
                self.apply_rules(rules);
            }
        }
    }

    fn apply_rules(&mut self, rules: GameRules) {
        if let Some(survival) = self.survival.as_mut() {
            survival.set_keep_inventory(rules.keep_inventory);
            survival.set_daylight_cycle(rules.daylight_cycle);
        }
        self.mobs.set_spawning(rules.mob_spawning);
    }

    fn request_tab_complete(&mut self, text: &str) {
        let looked_at_block = self.looked_at_block();
        if let Some(net) = &mut self.net
            && let Err(error) = net.send_tab_complete(text, looked_at_block)
        {
            log::warn!("{error:#}");
            self.tab_completion.reset();
        }
    }

    fn update_block_info(&mut self) {
        let target = if self.mods.active(mako_mods::BLOCK_INFO) {
            self.looked_at_block().map(|block| {
                let state = self.world.block(block.x, block.y, block.z);
                (state.id(), state.meta())
            })
        } else {
            None
        };
        self.block_info.update(target, &self.lang);
    }

    fn looked_at_block(&mut self) -> Option<Position> {
        let player = &self.sim.player;
        let picked = pick(
            &self.world,
            player.eye_position(),
            player.head_yaw,
            player.pitch,
            self.gamemode == 1,
            std::iter::empty(),
            &mut self.pick_boxes,
        );
        match picked {
            Pick::Block { block, .. } => Some(Position {
                x: block[0],
                y: block[1],
                z: block[2],
            }),
            _ => None,
        }
    }

    fn apply_tab_matches(&mut self, matches: Vec<String>, now: Instant) {
        let Screen::Chat(line) = &self.hud.screen else {
            self.tab_completion.reset();
            return;
        };
        let (mut text, after) = (line.before_cursor(), line.after_cursor());
        let list = self.tab_completion.complete(&mut text, matches);
        self.hud.screen = Screen::chat_at(&text, &after);
        if list {
            let list = self.tab_completion.matches().join(", ");
            self.hud
                .push_chat(chat::legacy(&list, mako_render::rgb(0xffffff)), 1, now);
        }
    }

    fn collect_entity_buckets(
        &mut self,
        boxes: &mut Boxes,
        dt: f32,
        frustum: &OriginFrustum,
        eye: Vec3,
    ) {
        boxes.clear();
        self.entity_buckets.clear();
        self.custom_labels.prune(&self.world);
        let k = 1.0 - (-dt * ENTITY_SMOOTHING).exp();
        let entities = &self.world.entities;
        if !self.entity_view.is_empty() {
            self.entity_view.retain(|id, _| entities.get(*id).is_some());
        }
        if !self.use_draw.is_empty() {
            self.use_draw
                .retain(|id, _| entities.get(*id).is_some_and(charging));
        }
        for (id, entity) in entities.iter() {
            if charging(entity) {
                *self.use_draw.entry(*id).or_insert(0.0) += dt * 20.0;
            }
            if entity.leash.is_some() {
                self.entity_buckets.leashed.push(*id);
            }
            if entity.is_burning() {
                self.entity_buckets.burning.push(*id);
            }
            match entity.kind {
                EntityKind::Player { .. } => {
                    self.entity_buckets.players.push(*id);
                    continue;
                }
                EntityKind::Mob { .. } => self.entity_buckets.mobs.push(*id),
                EntityKind::Object { kind, data } => {
                    self.entity_buckets.objects.push(*id);
                    if kind == OBJECT_BOBBER {
                        self.entity_buckets.bobber_owners.push(data);
                    } else if self.mobs_loaded
                        && kind == OBJECT_ITEM_FRAME
                        && entity.equipment[SLOT_HELD]
                            .as_ref()
                            .is_some_and(|worn| worn.item == ITEM_FILLED_MAP)
                        && let Some(worn) = entity.equipment[SLOT_HELD].as_ref()
                    {
                        let (x, y, z) = entity.smoothed_position();
                        let at = Vec3::new(x as f32, y as f32, z as f32);
                        if frustum.intersects_around(
                            DVec3::new(x, y, z),
                            Vec3::splat(-OBJECT_CULL),
                            Vec3::splat(OBJECT_CULL),
                        ) {
                            self.entity_buckets.frame_maps.push((
                                at.distance_squared(eye),
                                *id,
                                i32::from(worn.damage),
                            ));
                        }
                    }
                }
                EntityKind::Painting { .. } | EntityKind::XpOrb { .. } => {
                    self.entity_buckets.objects.push(*id);
                }
            }
            if self.mobs_loaded
                && ((matches!(entity.kind, EntityKind::Mob { .. })
                    && MobLook::from_entity(entity).is_some())
                    || object_drawn(entity.kind))
            {
                continue;
            }
            let (x, y, z) = entity.pos.to_blocks();
            let target = DVec3::new(x, y, z);
            let view = self.entity_view.entry(*id).or_insert(target);
            if view.distance(target) > f64::from(ENTITY_SNAP_DISTANCE) {
                *view = target;
            } else {
                *view += (target - *view) * f64::from(k);
            }
            let view = rel(*view, boxes.origin());
            let (width, height, color) = match entity.kind {
                EntityKind::Player { .. } | EntityKind::Mob { .. } => {
                    (0.6, 1.8, rgba(0xe5484d, 1.0))
                }
                EntityKind::Object { .. }
                | EntityKind::Painting { .. }
                | EntityKind::XpOrb { .. } => (0.5, 0.5, rgba(0x8a97a8, 1.0)),
            };
            let half = width / 2.0;
            boxes.push(
                view - Vec3::new(half, 0.0, half),
                view + Vec3::new(half, height, half),
                color,
            );
        }
    }

    /// Builds 3D skin layers with the Peakstone mod that has `player_skin_mesh`: once per skin slot, at most two
    /// skins a frame, and all of them again when that mod changes (enabled, disabled, reloaded or turned off by
    /// the server).
    fn update_skin_meshes(&mut self) {
        const PER_FRAME: usize = 2;
        let Some(gfx) = &mut self.gfx else { return };
        let policy = &self.mods.policy;
        let allows = |id: &str| policy.allows(id);
        let mesher = self.peakstone.skin_mesher(&allows);
        let uploads = self.skins.take_uploads();
        if mesher != self.skin_mesher {
            self.skin_mesher = mesher.clone();
            gfx.renderer.entities_mut().clear_skin_meshes();
            self.skin_mesh_queue.clear();
            if mesher.is_some() {
                self.skin_mesh_queue.extend(self.skins.skin_images());
            }
        }
        for (slot, image) in uploads {
            gfx.renderer
                .entities_mut()
                .set_skin_mesh(slot, [None, None]);
            self.skin_mesh_queue.retain(|(s, _)| *s != slot);
            if let Some(image) = image
                && mesher.is_some()
            {
                self.skin_mesh_queue.push_back((slot, image));
            }
        }
        for _ in 0..PER_FRAME {
            let Some((slot, image)) = self.skin_mesh_queue.pop_front() else {
                break;
            };
            let [classic, slim] = self.peakstone.build_skin_mesh(&image.rgba, &allows);
            let mesh = |model, boxes: Vec<peakstone_host::SkinBox>| {
                let boxes: Vec<_> = boxes.iter().map(skin_mesh_box).collect();
                let mesh = mako_render::skin_mesh::SkinMesh::new(model, &boxes);
                (!mesh.is_empty()).then(|| Arc::new(mesh))
            };
            gfx.renderer.entities_mut().set_skin_mesh(
                slot,
                [
                    mesh(mako_world::SkinModel::Classic, classic),
                    mesh(mako_world::SkinModel::Slim, slim),
                ],
            );
        }
    }

    fn finish_deaths(&mut self) {
        let own = self.net.as_ref().map(NetSession::entity_id);
        for id in self.animator.take_dead() {
            if Some(id) == own {
                continue;
            }
            let Some(entity) = self.world.entities.remove(id) else {
                continue;
            };
            let (width, height) = match entity.kind {
                EntityKind::Player { .. } => (0.6, 1.8),
                EntityKind::Mob { kind } => {
                    mob_size(kind).map_or((0.6, 1.8), |size| (size.width, size.height))
                }
                EntityKind::Object { .. }
                | EntityKind::Painting { .. }
                | EntityKind::XpOrb { .. } => continue,
            };
            let (x, y, z) = entity.pos.to_blocks();
            mako_particles::death_puff(&mut self.particles.system, [x, y, z], width, height);
        }
    }
    fn entity_distance_squared(&self) -> Option<f32> {
        self.game_options
            .entity_distance_blocks()
            .map(|blocks| blocks * blocks)
    }

    #[allow(clippy::too_many_arguments)]
    fn push_mobs(
        &self,
        mesh: &mut EntityMesh,
        lighting: Lighting,
        view: EntityView<'_>,
        ids: &[i32],
        custom_labels: &mut CustomLabelCache,
        label_scratch: &mut LabelLayout,
        crowd: &mut MobCrowd,
    ) {
        if !self.mobs_loaded {
            return;
        }
        let camera = view.camera;
        let t = self.animator.partial();
        let cap = self.entity_distance_squared();
        let health = (self.mods.active(mako_mods::HEALTH_INDICATOR)
            && self.mods.config.flag(mako_mods::HEALTH_INDICATOR, "mobs"))
        .then(|| health_tag::Style::read(&self.mods.config));
        // The bodies are built after the loop, on several threads in a large crowd; labels go into
        // their own layers, so drawing them here keeps every layer in order.
        let mut draws = crowd.list();
        for &id in ids {
            let Some(entity) = self.world.entities.get(id) else {
                continue;
            };
            let Some((kind, look)) = MobLook::from_entity(entity) else {
                continue;
            };
            if Some(id) == self.camera_entity {
                continue;
            }
            let Some(motion) = self.animator.get(id) else {
                continue;
            };
            let sample = motion.sample(t);
            if cap.is_some_and(|cap| sample.position.distance_squared(camera.position) >= cap) {
                continue;
            }
            if let Some(range) = entity.render_range()
                && sample.position.distance_squared(camera.position) >= range * range
            {
                continue;
            }
            let size = mob_size(match entity.kind {
                EntityKind::Mob { kind } => kind,
                _ => 0,
            });
            let height = size.map_or(1.0, |size| size.height);
            let reach = size.map_or(0.0, |size| size.width.max(size.height) * MOB_CULL_SCALE);
            let margin =
                Vec3::new(MOB_CULL_MIN, 0.0, MOB_CULL_MIN).max(Vec3::new(reach, 0.0, reach));
            let above = Vec3::Y * MOB_CULL_MIN.max(reach);
            let always_drawn = matches!(
                entity.kind,
                EntityKind::Mob {
                    kind: MOB_ENDER_DRAGON
                }
            );
            if !always_drawn
                && !view.shows(
                    sample.exact,
                    -margin - Vec3::Y * MOB_CULL_BELOW,
                    margin + above,
                )
            {
                continue;
            }
            let light = lighting.at(&self.world, sample.position + Vec3::Y * (height * 0.66));
            let at = view.rel(sample.exact);
            let mut instance = MobInstance::new(kind, look, at);
            instance.body_yaw = sample.body_yaw;
            instance.head_yaw = sample.head_yaw;
            instance.head_pitch = sample.pitch;
            instance.limb_swing = sample.limb_swing;
            instance.limb_amount = sample.limb_amount;
            instance.age = sample.age;
            instance.swing = sample.swing;
            instance.on_ground = entity.on_ground;
            instance.hurt = sample.hurt;
            instance.death = sample.death;
            instance.swell = sample.swell;
            instance.rear = sample.rear;
            instance.flap = sample.flap;
            instance.graze = sample.graze;
            instance.slam = sample.slam;
            instance.hop = sample.hop;
            instance.rose = sample.rose;
            instance.beg = sample.beg;
            if let Some(name) = self.world.entities.custom_name(id) {
                if name == "Dinnerbone" || name == "Grumm" {
                    instance.flip = size.map_or(1.0, |size| size.height) + 0.1;
                }
                if name == "jeb_" && kind == MobKind::Sheep {
                    instance.look.color =
                        ((sample.age / JEB_TICKS) as u32 + id as u32).rem_euclid(16) as u8;
                }
            }
            instance.shake = sample.shake;
            instance.light = light;
            let mut draw = MobDraw::new(instance);
            draw.body = !entity.is_invisible();
            draw.held = entity.equipment[SLOT_HELD]
                .as_ref()
                .and_then(|worn| self.item_icons.held(worn));
            if instance.rose > 0.0 {
                draw.rose = self.item_icons.held(&Worn::plain(POPPY));
            }
            if kind == MobKind::Mooshroom {
                draw.mushrooms = self.item_icons.held(&Worn::plain(RED_MUSHROOM));
            }
            if holds_items(kind) {
                let armour = gear::armour_from(&entity.equipment);
                if armour.iter().any(Option::is_some) {
                    draw.armour = Some(armour);
                }
            }
            if wears_head_items(kind) {
                draw.crown = if kind == MobKind::Snowman {
                    self.item_icons
                        .held(&Worn::plain(PUMPKIN))
                        .map(|held| HeadItem { held, skull: false })
                } else {
                    gear::head_item(&self.item_icons, &entity.equipment)
                };
            }
            self.push_mob_label(
                mesh,
                id,
                entity,
                at + Vec3::Y * height,
                view,
                health,
                custom_labels,
                label_scratch,
            );
            if kind == MobKind::Guardian
                && let Some(&ticks) = self.use_draw.get(&id)
                && let Some((target, target_height)) = self.beam_target(entity, t)
            {
                draw.beam = Some(MobBeam {
                    from: at + Vec3::Y * (height * 0.5),
                    to: view.rel(target) + Vec3::Y * target_height,
                    progress: ticks / GUARDIAN_BEAM_TICKS,
                    time: sample.age,
                });
            }
            if kind == MobKind::Enderman && instance.look.carried != 0 {
                let mut worn = Worn::plain(instance.look.carried);
                worn.damage = i16::from(instance.look.carried_meta);
                draw.carried = self.item_icons.held(&worn);
            }
            draws.push(draw);
        }
        crowd.draw(mesh, &draws);
        crowd.recycle(draws);
    }

    #[allow(clippy::too_many_arguments)]
    fn push_mob_label(
        &self,
        mesh: &mut EntityMesh,
        id: i32,
        entity: &Entity,
        top: Vec3,
        view: EntityView<'_>,
        style: Option<health_tag::Style>,
        custom_labels: &mut CustomLabelCache,
        label_scratch: &mut LabelLayout,
    ) {
        if self.hud.hidden || entity.is_invisible() || self.world.entities.rider_of(id).is_some() {
            return;
        }
        let name = self
            .world
            .entities
            .custom_name(id)
            .filter(|_| entity.meta_int(META_ALWAYS_NAME) != 0);
        let health = style.zip(health_tag::Vitals::reported(entity).filter(|v| v.health > 0.0));
        if name.is_none() && health.is_none() {
            return;
        }
        let viewer = view.rel(self.label_viewer(view.camera));
        if top.distance_squared(viewer) >= NAME_TAG_RANGE * NAME_TAG_RANGE {
            return;
        }
        let (right, up) = (view.right, view.up);
        let mut line = top + Vec3::Y * mako_render::player_model::NAME_TAG_LIFT;
        if let Some((style, vitals)) = health {
            let rise = health_tag::HealthTag { vitals, style }.draw_world(
                mesh,
                &self.font,
                line,
                (right, up),
                false,
            );
            line += up * (BELOW_NAME_LIFT + rise);
        }
        if let Some(name) = name {
            let layout = custom_labels.resolve(id, name, &self.font, label_scratch);
            mesh.label_decorated(
                line,
                right,
                up,
                layout.width,
                (layout.glyphs.iter().copied(), layout.lines.iter().copied()),
                false,
            );
        }
    }

    fn label_viewer(&self, camera: &Camera) -> DVec3 {
        if self.sim.is_active() {
            let p = &self.sim.player;
            DVec3::new(p.x, p.y, p.z)
        } else {
            camera.eye()
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_object_label(
        &self,
        mesh: &mut EntityMesh,
        id: i32,
        entity: &Entity,
        pos: Vec3,
        view: EntityView<'_>,
        custom_labels: &mut CustomLabelCache,
        label_scratch: &mut LabelLayout,
    ) {
        if self.hud.hidden || entity.meta_int(META_ALWAYS_NAME) == 0 {
            return;
        }
        let Some(height) = object_label_height(entity) else {
            return;
        };
        let Some(name) = self.world.entities.custom_name(id) else {
            return;
        };
        let viewer = view.rel(self.label_viewer(view.camera));
        if pos.distance_squared(viewer) >= NAME_TAG_RANGE * NAME_TAG_RANGE {
            return;
        }
        let line = pos + Vec3::Y * (height + mako_render::player_model::NAME_TAG_LIFT);
        let layout = custom_labels.resolve(id, name, &self.font, label_scratch);
        mesh.label_decorated(
            line,
            view.right,
            view.up,
            layout.width,
            (layout.glyphs.iter().copied(), layout.lines.iter().copied()),
            false,
        );
    }

    fn beam_target(&self, guardian: &Entity, t: f32) -> Option<(DVec3, f32)> {
        let id = guardian.meta_int(GUARDIAN_TARGET_INDEX);
        let target = self.world.entities.get(id)?;
        let at = self.animator.get(id)?.sample(t).exact;
        let height = match target.kind {
            EntityKind::Mob { kind } => mob_size(kind).map_or(1.0, |size| size.height),
            _ => PLAYER_HEIGHT,
        };
        Some((at, height * 0.5))
    }

    #[allow(clippy::too_many_arguments)]
    fn push_objects(
        &self,
        mesh: &mut EntityMesh,
        lighting: Lighting,
        view: EntityView<'_>,
        ids: &[i32],
        frame_maps: &[FrameMap],
        custom_labels: &mut CustomLabelCache,
        label_scratch: &mut LabelLayout,
    ) {
        if !self.mobs_loaded {
            return;
        }
        let camera = view.camera;
        let t = self.animator.partial();
        let (forward, right, up) = (view.forward, view.right, view.up);
        let cap = self.entity_distance_squared();
        let tnt_countdown = self.mods.active(mako_mods::TNT_COUNTDOWN) && !self.hud.hidden;
        let item_physics = self.mods.active(mako_mods::ITEM_PHYSICS);
        let items_2d = self.mods.active(mako_mods::ITEMS_2D);
        let viewer = view.rel(self.label_viewer(camera));
        let mut tnt_text = String::new();
        for &id in ids {
            let Some(entity) = self.world.entities.get(id) else {
                continue;
            };
            let Some(motion) = self.animator.get(id) else {
                continue;
            };
            if self.projectiles.hidden(id) {
                continue;
            }
            let sample = motion.sample(t);
            let (bx, by, bz) = entity.pos.to_blocks();
            let block_exact = DVec3::new(bx, by, bz).floor();
            // World positions (`block`, `pos`) for culling and light; the
            // mesh gets them relative to the render origin (`block_at`, `at`).
            let block = block_exact.as_vec3();
            let block_at = view.rel(block_exact);
            let riding = entity
                .vehicle
                .is_some_and(|vehicle| self.world.entities.get(vehicle).is_some());
            let simulated = if riding {
                None
            } else {
                self.projectiles.sample(id)
            };
            let exact = simulated.map_or(sample.exact, |s| DVec3::from_array(s.position));
            let pos = exact.as_vec3();
            let at = view.rel(exact);
            if cap.is_some_and(|cap| pos.distance_squared(camera.position) >= cap) {
                continue;
            }
            if let Some(range) = entity.render_range()
                && pos.distance_squared(camera.position) >= range * range
            {
                continue;
            }
            let reach = match entity.kind {
                EntityKind::Object {
                    kind: OBJECT_BOBBER,
                    ..
                } => None,
                EntityKind::Painting { .. } => Some(PAINTING_CULL),
                _ => Some(OBJECT_CULL),
            };
            if let Some(reach) = reach
                && !view.shows(exact, Vec3::splat(-reach), Vec3::splat(reach))
            {
                continue;
            }
            let lamp_at = |at: Vec3| lighting.at(&self.world, at);
            let held = entity.equipment[SLOT_HELD]
                .as_ref()
                .and_then(|worn| self.item_icons.held(worn));
            let age = sample.age;
            let yaw = entity.yaw_degrees();
            let hurt = sample.hurt;
            match entity.kind {
                EntityKind::XpOrb { count } => {
                    mesh.xp_orb(at, count, age, right, up, lamp_at(pos + Vec3::Y * 0.2));
                }
                EntityKind::Painting { motive, direction } => {
                    mesh.painting(
                        block_at,
                        motive,
                        direction,
                        lamp_at(block + Vec3::splat(0.5)),
                    );
                }
                EntityKind::Object { kind, data } => match kind {
                    OBJECT_ITEM => {
                        let Some(held) = &held else { continue };
                        let hover = mako_physics::hover_start(id);
                        let bob = mako_physics::item_bob(age, hover);
                        let lamp = lamp_at(pos + Vec3::Y * 0.3);
                        if item_physics {
                            let floor = resting_floor(pos, |x, y, z| self.world.block(x, y, z));
                            let floor = at + Vec3::Y * (floor.y - pos.y);
                            mesh.item_entity_resting(floor, hover, entity.count, held, lamp);
                        } else if items_2d && !held.model.block {
                            let basis = (right, up, -forward);
                            mesh.item_entity_facing(at, bob, held, basis, lamp);
                        } else {
                            let spin = mako_physics::item_spin_degrees(age, hover).to_radians();
                            mesh.item_entity(at, spin, bob, entity.count, held, lamp);
                        }
                    }
                    OBJECT_FALLING_BLOCK => {
                        let mut worn = Worn::plain((data & 0xfff) as u16);
                        worn.damage = ((data >> 16) & 15) as i16;
                        let Some(held) = self.item_icons.held(&worn) else {
                            continue;
                        };
                        mesh.block_cube(at, &held, 0.98, lamp_at(pos + Vec3::Y * 0.5), 0.0);
                    }
                    OBJECT_TNT => {
                        let Some(held) = self.item_icons.held(&Worn::plain(BLOCK_TNT)) else {
                            continue;
                        };
                        let fuse = TNT_FUSE - age;
                        let lamp = lamp_at(pos + Vec3::Y * 0.5);
                        let size = 0.98 * tnt_swell(fuse);
                        mesh.block_cube(at, &held, size, lamp, tnt_flash(fuse));
                        let top = at + Vec3::Y * (0.98 + mako_render::player_model::NAME_TAG_LIFT);
                        if tnt_countdown
                            && top.distance_squared(viewer) < NAME_TAG_RANGE * NAME_TAG_RANGE
                        {
                            let ticks = crate::tnt_timer::fuse_left(age);
                            let color = crate::tnt_timer::label(ticks, &mut tnt_text);
                            let spans = crate::chat::legacy(&tnt_text, rgb(color));
                            label_scratch.fill_from_spans(&self.font, &spans);
                            mesh.label_decorated(
                                top,
                                right,
                                up,
                                label_scratch.width,
                                (
                                    label_scratch.glyphs.iter().copied(),
                                    label_scratch.lines.iter().copied(),
                                ),
                                false,
                            );
                        }
                    }
                    OBJECT_BOAT => {
                        let wobble = hit_wobble(entity, sample.hit, t);
                        mesh.boat(at, yaw, wobble, lamp_at(pos + Vec3::Y * 0.3), hurt);
                    }
                    OBJECT_ARROW => {
                        let (yaw, pitch) = simulated
                            .map_or((yaw, entity.pitch_degrees()), |s| (s.yaw, shaken_pitch(&s)));
                        let direction = arrow_direction(yaw, pitch);
                        mesh.arrow(at + Vec3::Y * 0.1, direction, lamp_at(pos));
                    }
                    OBJECT_SNOWBALL
                    | OBJECT_EGG
                    | OBJECT_PEARL
                    | OBJECT_EYE
                    | OBJECT_XP_BOTTLE
                    | OBJECT_POTION
                    | OBJECT_FIREWORK
                    | OBJECT_FIREBALL
                    | OBJECT_SMALL_FIREBALL => {
                        let (item, damage, size) = match kind {
                            OBJECT_SNOWBALL => (ITEM_SNOWBALL, 0, 0.5),
                            OBJECT_EGG => (ITEM_EGG, 0, 0.5),
                            OBJECT_PEARL => (ITEM_PEARL, 0, 0.5),
                            OBJECT_EYE => (ITEM_EYE, 0, 0.5),
                            OBJECT_XP_BOTTLE => (ITEM_XP_BOTTLE, 0, 0.5),
                            OBJECT_POTION => (ITEM_POTION, (data & 0x7fff) as i16, 0.5),
                            OBJECT_FIREWORK => (ITEM_FIREWORK, 0, 0.5),
                            OBJECT_FIREBALL => (ITEM_FIRE_CHARGE, 0, 1.5),
                            _ => (ITEM_FIRE_CHARGE, 0, 0.5),
                        };
                        let mut worn = Worn::plain(item);
                        worn.damage = damage;
                        let Some(sprite) = self.item_icons.held(&worn) else {
                            continue;
                        };
                        let basis = (right, up, -forward);
                        let center = Vec3::Y * 0.1;
                        mesh.sprite(at + center, &sprite, size, basis, lamp_at(pos + center));
                    }
                    OBJECT_WITHER_SKULL => {
                        let blue = entity.meta_int(META_WITHER_SKULL_BLUE) != 0;
                        let center = Vec3::Y * 0.15;
                        mesh.wither_skull(
                            at + center,
                            yaw,
                            entity.pitch_degrees(),
                            blue,
                            lamp_at(pos + center),
                        );
                    }
                    OBJECT_LEASH_KNOT => {
                        mesh.leash_knot(block_at + Vec3::new(0.5, 0.25, 0.5), lamp_at(block));
                    }
                    OBJECT_BOBBER => {
                        mesh.bobber(at + Vec3::Y * 0.1, right, up, lamp_at(pos));
                        if let Some(hand) = self.owner_hand(data) {
                            mesh.fishing_line(view.rel(hand), at + Vec3::Y * 0.1, -forward);
                        }
                    }
                    OBJECT_MINECART => {
                        let shown = match entity.meta_int(META_CART_BLOCK) {
                            0 => cart_block(data),
                            packed => Some(packed),
                        };
                        let content = shown.and_then(|packed| {
                            let mut worn = Worn::plain((packed & 0xfff) as u16);
                            worn.damage = ((packed >> 16) & 15) as i16;
                            self.item_icons.held(&worn)
                        });
                        let lamp = lamp_at(pos + Vec3::Y * 0.4);
                        let tilt = CartTilt {
                            yaw,
                            pitch: entity.pitch_degrees(),
                            wobble: hit_wobble(entity, sample.hit, t),
                        };
                        mesh.minecart(at, tilt, content.as_ref(), lamp, hurt);
                    }
                    OBJECT_ITEM_FRAME => {
                        let rotation = (entity.meta_int(9) & 7) as u8;
                        let lamp = lamp_at(block + Vec3::splat(0.5));
                        let card =
                            frame_maps
                                .iter()
                                .find(|map| map.entity == id)
                                .map(|map| MapCard {
                                    slot: map.slot,
                                    icons: &map.icons,
                                });
                        let framed_map = entity.equipment[SLOT_HELD]
                            .as_ref()
                            .is_some_and(|worn| worn.item == ITEM_FILLED_MAP);
                        let content = if framed_map {
                            FrameContent::Map(card.as_ref())
                        } else {
                            held.as_ref()
                                .map_or(FrameContent::Empty, FrameContent::Item)
                        };
                        mesh.item_frame(block_at, (data & 3) as u8, content, rotation, lamp);
                    }
                    OBJECT_ARMOR_STAND => {
                        let flags = entity.meta_int(10);
                        let stand = StandInstance {
                            position: at,
                            yaw,
                            pose: entity.pose,
                            small: flags & 1 != 0,
                            arms: flags & 4 != 0,
                            base: flags & 8 == 0,
                            visible: !entity.is_invisible(),
                            armour: gear::armour_from(&entity.equipment),
                            hurt,
                        };
                        let crown = gear::head_item(&self.item_icons, &entity.equipment);
                        mesh.armor_stand(
                            &stand,
                            held.as_ref(),
                            crown.as_ref(),
                            lamp_at(pos + Vec3::Y),
                        );
                    }
                    _ => {}
                },
                _ => {}
            }
            self.push_object_label(mesh, id, entity, at, view, custom_labels, label_scratch);
        }
        if self.flights.is_empty() || !self.sim.is_active() {
            return;
        }
        let player = &self.sim.player;
        let own_id = self.net.as_ref().and_then(|net| net.own_entity_id());
        let at_collector = |id: i32| {
            if own_id == Some(id) {
                return Some([player.x, player.y, player.z]);
            }
            Some(self.animator.get(id)?.sample(t).exact.to_array())
        };
        for frame in self
            .flights
            .frames([player.x, player.y, player.z], at_collector)
        {
            let exact = DVec3::from_array(frame.at);
            let (pos, at) = (exact.as_vec3(), view.rel(exact));
            if let Some(value) = frame.orb {
                let lamp = lighting.at(&self.world, pos + Vec3::Y * 0.2);
                mesh.xp_orb(at, value, frame.age, right, up, lamp);
            } else if let Some((worn, count)) = frame.item
                && let Some(held) = self.item_icons.held(&worn)
            {
                let lamp = lighting.at(&self.world, pos + Vec3::Y * 0.3);
                mesh.item_entity(at, frame.age / 20.0, 0.0, count, &held, lamp);
            }
        }
        for moving in self.world.moving.iter() {
            let [x, y, z] = moving.position(t);
            let pos = Vec3::new(x + 0.5, y, z + 0.5);
            let at = view.rel(pos.as_dvec3());
            let lamp = lighting.at(&self.world, pos + Vec3::splat(0.5));
            if let Some(held) = self.item_icons.block_model(moving.state) {
                mesh.block_cube(at, &held, 1.0, lamp, 0.0);
                continue;
            }
            let mut worn = Worn::plain(moving.state.id());
            worn.damage = i16::from(moving.state.meta());
            let Some(held) = self.item_icons.held(&worn) else {
                continue;
            };
            mesh.block_cube(at, &held, MOVING_BLOCK_SIZE, lamp, 0.0);
        }
    }

    fn own_id(&self) -> Option<i32> {
        self.net
            .as_ref()
            .and_then(NetSession::own_entity_id)
            .or_else(|| {
                self.survival
                    .is_some()
                    .then_some(survival::fishing::LOCAL_PLAYER_ID)
            })
    }

    fn casting(&self, angler: Option<i32>, worn: &Worn, bobber_owners: &[i32]) -> bool {
        worn.item == survival::fishing::ITEM_FISHING_ROD
            && angler.is_some_and(|angler| bobber_owners.contains(&angler))
    }

    /// Where the owner's rod line starts, in world space (f64).
    fn owner_hand(&self, owner: i32) -> Option<DVec3> {
        if self.world.entities.get(owner).is_some() {
            let sample = self.animator.get(owner)?.sample(self.animator.partial());
            let reach = rod_hand(Vec3::Y * ROD_HAND_HEIGHT, sample.body_yaw);
            return Some(sample.exact + reach.as_dvec3());
        }
        let own = self.own_id()?;
        if own != owner || !self.sim.is_active() {
            return None;
        }
        let yaw = if self.view_perspective().is_third() {
            self.self_model
                .sample()
                .map_or(self.sim.player.yaw, |sample| sample.body_yaw)
        } else {
            self.sim.player.yaw
        };
        Some(self.sim.precise_eye() + rod_hand(-Vec3::Y * 0.3, yaw).as_dvec3())
    }

    /// Where a leash ends on `id`, in world space (f64).
    fn leash_anchor(&self, id: i32, partial: f32) -> Option<DVec3> {
        let Some(entity) = self.world.entities.get(id) else {
            let own = self.net.as_ref().and_then(NetSession::own_entity_id)?;
            return (own == id && self.sim.is_active())
                .then(|| self.sim.precise_eye() - DVec3::Y * 0.5);
        };
        let (x, y, z) = entity.pos.to_blocks();
        let at = DVec3::new(x, y, z);
        Some(match entity.kind {
            EntityKind::Object {
                kind: OBJECT_LEASH_KNOT,
                ..
            } => at.floor() + DVec3::splat(0.5),
            EntityKind::Mob { kind } => {
                let motion = self.animator.get(id)?;
                let height = mob_size(kind).map_or(1.0, |s| s.height);
                motion.sample(partial).exact + DVec3::Y * f64::from(height * 0.5)
            }
            _ => {
                self.animator
                    .get(id)
                    .map_or(at, |m| m.sample(partial).exact)
                    + DVec3::Y
            }
        })
    }

    fn animate_table_books(&mut self) {
        let own = self.sim.is_active().then(|| {
            let p = &self.sim.player;
            [p.x as f32, p.y as f32, p.z as f32]
        });
        let entities = &self.world.entities;
        let players = &self.entity_buckets.players;
        self.tile_view.animate_books(Instant::now(), |centre| {
            let others = players.iter().filter_map(|id| {
                let entity = entities.get(*id)?;
                let (x, y, z) = entity.pos.to_blocks();
                Some([x as f32, y as f32, z as f32])
            });
            crate::tile_view::nearest_reader(centre, own.into_iter().chain(others))
        });
    }

    fn push_tile_models(&self, mesh: &mut EntityMesh, lighting: Lighting, camera: &Camera) {
        let skins = &self.skins;
        self.tile_view.push_models(
            mesh,
            &self.world,
            camera.position.to_array(),
            self.mobs_loaded,
            |owner| skins.skull(owner),
            |at| lighting.at(&self.world, at),
        );
    }

    fn push_leashes(&self, mesh: &mut EntityMesh, lighting: Lighting, toward: Vec3, ids: &[i32]) {
        if !self.mobs_loaded {
            return;
        }
        let t = self.animator.partial();
        for &id in ids {
            let Some(entity) = self.world.entities.get(id) else {
                continue;
            };
            let Some(holder) = entity.leash else {
                continue;
            };
            let (Some(from), Some(to)) = (self.leash_anchor(id, t), self.leash_anchor(holder, t))
            else {
                continue;
            };
            let mid = ((from + to) * 0.5).as_vec3();
            let origin = mesh.origin();
            mesh.leash(
                rel(from, origin),
                rel(to, origin),
                toward,
                lighting.at(&self.world, mid),
            );
        }
    }

    fn push_fire(&self, mesh: &mut EntityMesh, view: EntityView<'_>, ids: &[i32]) {
        if !self.mobs_loaded {
            return;
        }
        let t = self.animator.partial();
        let tick = self.fire_ticks as u64;
        for &id in ids {
            let Some(entity) = self.world.entities.get(id) else {
                continue;
            };
            if !entity.is_burning() {
                continue;
            }
            let Some(motion) = self.animator.get(id) else {
                continue;
            };
            let (width, height) = match entity.kind {
                EntityKind::Player { .. } => (0.6, 1.8),
                EntityKind::Mob { kind } => {
                    mob_size(kind).map_or((0.6, 1.8), |s| (s.width, s.height))
                }
                EntityKind::Object { kind, .. } => {
                    object_size(kind).map_or((0.5, 0.5), |s| (s.width, s.height))
                }
                _ => continue,
            };
            let sample = motion.sample(t);
            mesh.fire(
                view.rel(sample.exact),
                width,
                height,
                view.right,
                -view.forward,
                tick,
            );
        }
        if self.is_burning() && self.view_perspective().is_third() && self.sim.is_active() {
            let feet = self.own_feet();
            mesh.fire(view.rel(feet), 0.6, 1.8, view.right, -view.forward, tick);
        }
    }

    fn push_players(
        &self,
        mesh: &mut EntityMesh,
        view: EntityView<'_>,
        lighting: Lighting,
        buckets: &EntityBuckets,
    ) {
        mesh.clear_for_pack(
            self.gfx
                .as_ref()
                .is_some_and(|gfx| gfx.renderer.needs_entity_attributes()),
        );
        let camera = view.camera;
        let t = self.animator.partial();
        let viewer = if self.sim.is_active() {
            let p = &self.sim.player;
            Vec3::new(p.x as f32, p.y as f32, p.z as f32)
        } else {
            camera.position
        };
        let (right, up) = (view.right, view.up);
        let board = &self.world.scoreboard;
        let local = self.hud.server_ui.local_name();
        let tags = &self.hud.server_ui.tags;
        let health_on = self.mods.active(mako_mods::HEALTH_INDICATOR)
            && self
                .mods
                .config
                .flag(mako_mods::HEALTH_INDICATOR, "players");
        let health_style = health_tag::Style::read(&self.mods.config);
        let style = self.name_tag_style();
        for &id in &buckets.players {
            let Some(entity) = self.world.entities.get(id) else {
                continue;
            };
            let EntityKind::Player { uuid } = entity.kind else {
                continue;
            };
            if Some(id) == self.camera_entity {
                continue;
            }
            let info = self.world.players.get(uuid);
            let hidden_model = match info {
                Some(info) => invisible_to_viewer(board, local, &info.name, entity.is_invisible()),
                None => entity.is_invisible(),
            };
            let Some(motion) = self.animator.get(id) else {
                continue;
            };
            let sample = motion.sample(t);
            if entity.render_range().is_some_and(|range| {
                sample.position.distance_squared(camera.position) >= range * range
            }) {
                continue;
            }
            if !view.shows(sample.exact, -PLAYER_CULL_BELOW, PLAYER_CULL_ABOVE) {
                continue;
            }
            let sneaking = entity.is_sneaking();
            if !hidden_model {
                let hide_skin =
                    self.mods.nick_hides_skin() && info.is_some_and(|i| i.name == local);
                let textures = info
                    .and_then(|i| i.textures.as_ref())
                    .filter(|_| !hide_skin);
                let mut look = self.skins.look(uuid, textures);
                if !hide_skin
                    && self.mods.cosmetics_allowed()
                    && let Some(choice) = self.cosmetics_sync.cape(uuid)
                    && let Some(slot) = self.cosmetic_cape(choice)
                {
                    look.cape = Some(slot);
                }
                let cape = look
                    .cape
                    .filter(|_| info.is_some() && entity.skin_parts & SKIN_PART_CAPE != 0)
                    .map(|slot| Cape {
                        slot,
                        shape: sample.cape,
                    });
                let held_item = entity.equipment[SLOT_HELD].as_ref();
                let held = held_item.and_then(|worn| match self.use_draw.get(&id) {
                    Some(&drawn) if worn.item == ITEM_BOW => {
                        self.item_icons.held_named(hand::bow_model(drawn), worn)
                    }
                    _ if self.casting(Some(id), worn, &buckets.bobber_owners) => {
                        self.item_icons.held_named(hand::ROD_CAST_MODEL, worn)
                    }
                    _ => self.item_icons.held(worn),
                });
                let crown = gear::head_item(&self.item_icons, &entity.equipment);
                mesh.set_lamp(
                    lighting.at(&self.world, sample.position + Vec3::Y * PLAYER_LIGHT_HEIGHT),
                );
                let instance = PlayerInstance {
                    position: view.rel(sample.exact),
                    body_yaw: sample.body_yaw,
                    pose: PlayerPose {
                        head_yaw: sample.head_yaw,
                        head_pitch: sample.pitch,
                        limb_swing: sample.limb_swing,
                        limb_amount: sample.limb_amount,
                        age: sample.age,
                        swing: sample.swing,
                        sneaking,
                        sitting: entity.vehicle.is_some(),
                        arm: gear::arm_pose(held_item, entity.is_using_item()),
                    },
                    model: look.model,
                    textured: self.skins_loaded,
                    hurt: sample.hurt,
                    death: sample.death,
                    skin: look.skin,
                    cape,
                    layers: entity.skin_parts,
                    local: false,
                    armour: gear::armour_from(&entity.equipment),
                };
                if !hide_skin && self.mods.cosmetics_allowed() {
                    crate::model_cosmetics::wear(
                        mesh,
                        crate::model_cosmetics::hat_of(uuid).as_deref(),
                        uuid,
                    );
                }
                mesh.set_ghost(entity.is_invisible());
                match entity.bed {
                    Some(bed) => mesh.player_sleeping_dressed(
                        &instance,
                        held.as_ref(),
                        crown.as_ref(),
                        self.bed_head(bed),
                    ),
                    None => mesh.player_dressed(&instance, held.as_ref(), crown.as_ref()),
                }
                if let Ok(arrows) = u8::try_from(entity.meta_int(META_STUCK_ARROWS)) {
                    mesh.stuck_arrows(&instance, arrows, id);
                }
                mesh.set_ghost(false);
                mesh.set_lamp([1.0; 3]);
            }
            let Some(info) = info else {
                continue;
            };
            if self.hud.hidden || !name_tag_visible(board, local, &info.name, hidden_model) {
                continue;
            }
            let range = if sneaking {
                SNEAKING_NAME_TAG_RANGE
            } else {
                NAME_TAG_RANGE
            };
            let distance = sample.position.distance_squared(viewer);
            let Some(tag) = tags.get(uuid) else {
                continue;
            };
            if distance >= range * range {
                continue;
            }
            let anchor = name_tag_anchor(view.rel(sample.exact), sneaking);
            let below = tag
                .below
                .as_ref()
                .zip(tag.below_layout.as_ref())
                .filter(|_| !sneaking && distance < BELOW_NAME_RANGE * BELOW_NAME_RANGE);
            let mut line = anchor;
            if health_on
                && !entity.is_invisible()
                && let Some(vitals) = health_tag::Vitals::reported(entity)
            {
                let rise = health_tag::HealthTag {
                    vitals,
                    style: health_style,
                }
                .draw_world(mesh, &self.font, line, (right, up), sneaking);
                line += up * (BELOW_NAME_LIFT + rise);
            }
            if let Some((below, layout)) = below {
                if layout.obfuscated {
                    mesh.label_decorated(
                        line,
                        right,
                        up,
                        spans_width(&self.font, below),
                        (
                            colored_glyphs(&self.font, below),
                            span_lines(&self.font, below),
                        ),
                        false,
                    );
                } else {
                    mesh.label_decorated(
                        line,
                        right,
                        up,
                        layout.width,
                        (layout.glyphs.iter().copied(), layout.lines.iter().copied()),
                        false,
                    );
                }
                line += up * BELOW_NAME_LIFT;
            }
            draw_styled_tag(
                mesh,
                &self.font,
                line,
                (right, up),
                (&tag.name, &tag.name_layout),
                (sneaking, self.hud.server_ui.badge_of(uuid)),
                style,
            );
        }
        self.push_own_name_tag(mesh, (right, up));
        let origin = view.origin;
        if (self.view_perspective().is_third()
            || self.camera_entity.is_some()
            || self.sleeping.is_some())
            && self.sim.is_active()
            && let Some(sample) = self.self_model.sample()
        {
            let equipment = gear::own_equipment(&self.world.inventory);
            let held = equipment[SLOT_HELD].as_ref().and_then(|worn| {
                if self.casting(self.own_id(), worn, &buckets.bobber_owners) {
                    self.item_icons.held_named(hand::ROD_CAST_MODEL, worn)
                } else {
                    self.item_icons.held(worn)
                }
            });
            mesh.set_lamp(lighting.at(&self.world, self.sim.eye_position()));
            let instance = self.own_instance(&sample, &equipment, origin);
            let crown = gear::head_item(&self.item_icons, &equipment);
            self.wear_own_hat(mesh);
            match self.sleeping {
                Some(bed) => mesh.player_sleeping_dressed(
                    &instance,
                    held.as_ref(),
                    crown.as_ref(),
                    self.bed_head(bed),
                ),
                None => mesh.player_dressed(&instance, held.as_ref(), crown.as_ref()),
            }
            mesh.set_lamp([1.0; 3]);
        }
    }

    /// The own player's interpolated feet in world space (f64).
    fn own_feet(&self) -> DVec3 {
        let (x, y, z) = self.sim.player.interpolated_position(self.sim.alpha());
        DVec3::new(x, y, z)
    }

    fn wear_own_hat(&self, mesh: &mut EntityMesh) {
        if !self.mods.nick_hides_skin() && self.mods.cosmetics_allowed() {
            crate::model_cosmetics::wear(
                mesh,
                crate::model_cosmetics::effective_hat().as_deref(),
                0,
            );
        }
    }

    fn shows_own_name_tag(&self) -> bool {
        self.game_options.own_name_tag && self.mods.cosmetics_allowed()
    }

    fn name_tag_style(&self) -> LabelStyle {
        self.mods.nametag.map(|tag| tag.style).unwrap_or_default()
    }

    fn push_own_name_tag(&self, mesh: &mut EntityMesh, axes: (Vec3, Vec3)) {
        if !self.shows_own_name_tag()
            || self.hud.hidden
            || !self.view_perspective().is_third()
            || self.camera_entity.is_some()
            || self.sleeping.is_some()
            || !self.sim.is_active()
        {
            return;
        }
        let ui = &self.hud.server_ui;
        let local = ui.local_name();
        // The own tag is a Mako setting, so team name-tag rules (Hypixel hides tags with "never")
        // do not apply, and it does not wait for the player list entry.
        let Some(tag) = ui.tags.own() else {
            return;
        };
        let uuid = self
            .world
            .players
            .iter()
            .find(|info| info.name == local)
            .map(|info| info.uuid)
            .or_else(|| self.net.as_ref().and_then(NetSession::uuid));
        let sneaking = self.sim.player.sneaking;
        let feet = rel(self.own_feet(), mesh.origin());
        draw_styled_tag(
            mesh,
            &self.font,
            name_tag_anchor(feet, sneaking),
            axes,
            (&tag.name, &tag.name_layout),
            (
                sneaking,
                uuid.map_or(Default::default(), |uuid| ui.badge_of(uuid)),
            ),
            self.name_tag_style(),
        );
    }

    fn bed_head(&self, bed: [i32; 3]) -> [f32; 2] {
        let state = self.world.block(bed[0], bed[1], bed[2]);
        if state.id() != BED_BLOCK {
            return [0.0, 1.0];
        }
        match state.meta() & 3 {
            0 => [0.0, 1.0],
            1 => [-1.0, 0.0],
            2 => [0.0, -1.0],
            _ => [1.0, 0.0],
        }
    }

    fn sleeping_view(&self) -> Option<(Vec3, f32, f32)> {
        let bed = self.sleeping?;
        let head = self.bed_head(bed);
        let (x, y, z) = self.sim.player.interpolated_position(self.sim.alpha());
        let yaw = head[0].atan2(-head[1]).to_degrees();
        Some((
            Vec3::new(x as f32, y as f32 + SLEEPING_EYE_HEIGHT, z as f32),
            yaw,
            0.0,
        ))
    }

    /// The real client darkens shadows by the stored light alone: at night and in a storm they are
    /// as dark as at noon.
    fn shadow_light(&self) -> ShadowLight {
        match self.dimension {
            Dimension::Overworld => ShadowLight {
                sky: true,
                ambient: 0.0,
            },
            Dimension::Nether => ShadowLight {
                sky: false,
                ambient: 0.1,
            },
            Dimension::End => ShadowLight {
                sky: false,
                ambient: 0.0,
            },
        }
    }

    fn push_shadows(&self, shadows: &mut Shadows, viewer: Vec3) {
        shadows.clear();
        let options = &self.game_options;
        if !self.in_game || !options.entity_shadows {
            return;
        }
        let light = self.shadow_light();
        let t = self.animator.partial();
        let own_id = self.net.as_ref().map(NetSession::entity_id);
        let board = &self.world.scoreboard;
        let local = self.hud.server_ui.local_name();
        for &id in self
            .entity_buckets
            .players
            .iter()
            .chain(&self.entity_buckets.mobs)
            .chain(&self.entity_buckets.objects)
        {
            let Some(entity) = self.world.entities.get(id) else {
                continue;
            };
            if Some(id) == own_id {
                continue;
            }
            let (hidden, radius, strength) = match entity.kind {
                EntityKind::Player { uuid } => (
                    match self.world.players.get(uuid) {
                        Some(info) => {
                            invisible_to_viewer(board, local, &info.name, entity.is_invisible())
                        }
                        None => entity.is_invisible(),
                    },
                    SHADOW_RADIUS,
                    1.0,
                ),
                EntityKind::Mob { kind } => (
                    entity.is_invisible(),
                    mob_radius(kind, entity.is_baby(), entity.meta_int(SLIME_SIZE_META)),
                    1.0,
                ),
                EntityKind::Object { kind, .. } => match object_shadow(kind) {
                    Some((radius, strength)) => (false, radius, strength),
                    None => continue,
                },
                EntityKind::XpOrb { .. } => (false, XP_ORB_SHADOW.0, XP_ORB_SHADOW.1),
                EntityKind::Painting { .. } => continue,
            };
            if hidden {
                continue;
            }
            let exact = self
                .animator
                .get(id)
                .map(|motion| motion.sample(t).exact)
                .unwrap_or_else(|| {
                    let (x, y, z) = entity.pos.to_blocks();
                    DVec3::new(x, y, z)
                });
            let position = exact.as_vec3();
            if entity
                .render_range()
                .is_some_and(|range| position.distance_squared(viewer) >= range * range)
            {
                continue;
            }
            let fade = distance_strength(position.distance_squared(viewer));
            push_shadow(shadows, &self.world, light, exact, radius, strength * fade);
        }
        if self.view_perspective().is_third() && self.sim.is_active() {
            let (x, y, z) = self.sim.player.interpolated_position(self.sim.alpha());
            let at = DVec3::new(x, y, z);
            // The real client does not fade the player's own shadow with the camera's distance.
            push_shadow(shadows, &self.world, light, at, SHADOW_RADIUS, 1.0);
        }
    }

    fn own_look(&self) -> Look {
        let mut look = self.own_skin_look();
        if !self.mods.nick_hides_skin()
            && self.mods.cosmetics_allowed()
            && let Some(slot) = self.cosmetic_cape(crate::cosmetics::effective())
        {
            look.cape = Some(slot);
        }
        look
    }

    fn cosmetic_cape(&self, choice: crate::cosmetics::CapeChoice) -> Option<u16> {
        if let Some(slot) = crate::cosmetics::hd_slot(choice) {
            return Some(slot);
        }
        let (key, png) = choice.texture()?;
        self.skins.embedded_cape(&key, &png)
    }

    fn own_skin_look(&self) -> Look {
        let session = self.options.session.as_ref();
        let own = self.net.as_ref().and_then(NetSession::uuid);
        if self.mods.nick_hides_skin() {
            return self.skins.look(own.unwrap_or(0), None);
        }
        let Some(uuid) = own.or_else(|| session.and_then(|s| parse_uuid(&s.uuid))) else {
            return self.skins.look(0, None);
        };
        let listed = self
            .world
            .players
            .get(uuid)
            .and_then(|info| info.textures.as_ref())
            .filter(|t| t.skin_url.is_some() || t.cape_url.is_some());
        if listed.is_some() {
            return self.skins.look(uuid, listed);
        }
        let profile = session
            .filter(|s| parse_uuid(&s.uuid) == Some(uuid))
            .and_then(|s| self.skins.own_profile(&s.uuid));
        self.skins.look(uuid, profile.as_ref())
    }

    /// The own player model, placed relative to `origin`.
    fn own_instance(
        &self,
        sample: &Sample,
        equipment: &[Option<Worn>; EQUIPMENT_SLOTS],
        origin: IVec3,
    ) -> PlayerInstance {
        let player = &self.sim.player;
        let look = self.own_look();
        PlayerInstance {
            position: rel(self.own_feet(), origin),
            body_yaw: sample.body_yaw,
            pose: PlayerPose {
                head_yaw: sample.head_yaw,
                head_pitch: player.pitch,
                limb_swing: sample.limb_swing,
                limb_amount: sample.limb_amount,
                age: sample.age,
                swing: sample.swing,
                sneaking: player.sneaking,
                sitting: self.sim.ride.is_some(),
                arm: gear::arm_pose(equipment[SLOT_HELD].as_ref(), self.clicker.is_using()),
            },
            model: look.model,
            textured: self.skins_loaded,
            hurt: self.own_death > 0.0,
            death: self.own_death,
            skin: look.skin,
            cape: look
                .cape
                .filter(|_| self.game_options.skin_parts_byte() & SKIN_PART_CAPE != 0)
                .map(|slot| Cape {
                    slot,
                    shape: sample.cape,
                }),
            layers: self.game_options.skin_parts_byte(),
            local: true,
            armour: gear::armour_from(equipment),
        }
    }

    fn push_hand(&mut self, mesh: &mut EntityMesh, lighting: Lighting) {
        mesh.clear_for_pack(
            self.gfx
                .as_ref()
                .is_some_and(|gfx| gfx.renderer.needs_entity_attributes()),
        );
        if !self.in_game || !self.sim.is_active() {
            self.hand.reset();
            return;
        }
        self.hand
            .set_look(self.sim.player.yaw, self.sim.player.pitch);
        if self.view_perspective().is_third()
            || self.mods.freelook.is_active()
            || (self.mods.zoom.is_held() && self.mods.config.flag(mako_mods::ZOOM, "hide_hand"))
            || self.hud.hidden
            || self.free_fly
            || self.camera_entity.is_some()
            || self.sleeping.is_some()
        {
            return;
        }
        let Some(sample) = self.self_model.sample() else {
            return;
        };
        mesh.set_lamp(lighting.at(&self.world, self.sim.eye_position()));
        let ticks = self.clicker.use_ticks();
        self.hand.set_swap(self.mods.visual.swap);
        let pose = hand::pose(
            &self.hand,
            sample.swing,
            self.view_bob_sample(),
            ticks,
            self.mods.visual.old,
            self.sim.alpha() as f32,
        );
        let light = pose.light(self.sim.player.yaw);
        let invisible = self.particles.own_potion.invisible;
        let Some(worn) = self.hand.shown() else {
            if !invisible {
                let look = self.own_look();
                mesh.hand_arm(
                    pose.arm(),
                    &HandArm {
                        model: look.model,
                        skin: look.skin,
                        textured: self.skins_loaded,
                        sleeve: true,
                        light,
                    },
                );
            }
            return;
        };
        if worn.item == ITEM_FILLED_MAP {
            if !invisible {
                let look = self.own_look();
                let arm = HandArm {
                    model: look.model,
                    skin: look.skin,
                    textured: self.skins_loaded,
                    sleeve: true,
                    light,
                };
                mesh.hand_map_arms(pose.map_arms(), &arm);
            }
            self.push_map_card(mesh, i32::from(worn.damage), pose.map());
            return;
        }
        let held = match pose.using {
            HandUse::Bow { drawn } if worn.item == ITEM_BOW => {
                self.item_icons.held_named(hand::bow_model(drawn), worn)
            }
            _ if self.casting(self.own_id(), worn, &self.entity_buckets.bobber_owners) => {
                self.item_icons.held_named(hand::ROD_CAST_MODEL, worn)
            }
            _ => self.item_icons.held(worn),
        };
        if let Some(held) = held {
            let matrix = pose.item() * display_matrix(&held.model.first_person);
            mesh.hand_item(matrix, &held, light);
        }
    }

    fn push_border(&self, mesh: &mut EntityMesh, camera: &Camera) {
        if !self.in_game {
            return;
        }
        let now = Instant::now();
        let reach = f64::from(self.view_chunks()) * 16.0;
        let eye = [f64::from(camera.position.x), f64::from(camera.position.z)];
        let scroll = border_view::scroll(now, self.session_started_at);
        let walls = border_view::walls(&self.world.border, eye, reach, now, scroll);
        let shift = mesh.origin().as_vec3();
        for wall in walls.into_iter().flatten() {
            let corners = wall.corners.map(|c| Vec3::from(c) - shift);
            mesh.border_wall(corners, wall.tile, wall.color);
        }
    }

    fn low_health(&self, now: Instant) -> f32 {
        let Some(warning) = self.mods.visual.low_health.filter(|_| self.has_vitals()) else {
            return 0.0;
        };
        let survival = self.gamemode == 0 || self.gamemode == 2;
        let seconds = now
            .saturating_duration_since(self.session_started_at)
            .as_secs_f32();
        match self.health.filter(|_| survival) {
            Some(health) => warning.amount(health, seconds),
            None => 0.0,
        }
    }

    fn border_warning(&self, now: Instant) -> f32 {
        if !self.in_game || !self.sim.is_active() {
            return 0.0;
        }
        let player = &self.sim.player;
        self.world.border.warning_strength(player.x, player.z, now)
    }

    fn frame_maps(&mut self, framed: &mut [(f32, i32, i32)]) -> Vec<FrameMap> {
        if !self.mobs_loaded || framed.is_empty() {
            return Vec::new();
        }
        framed.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut maps = Vec::new();
        for &(_, entity, map_id) in framed.iter() {
            let Some(map) = self.world.maps.get(map_id) else {
                continue;
            };
            let Some((slot, upload)) = self.map_slots.acquire(map_id, map.revision, 1) else {
                continue;
            };
            if upload && let Some(gfx) = &self.gfx {
                gfx.renderer.set_map_texture(slot, self.map_slots.rgba(map));
            }
            maps.push(FrameMap {
                entity,
                slot,
                icons: self.map_slots.take_icons(map),
            });
        }
        maps
    }

    fn push_map_card(&mut self, mesh: &mut EntityMesh, id: i32, matrix: Mat4) {
        let Some(map) = self.world.maps.get(id) else {
            return;
        };
        let Some((slot, upload)) = self.map_slots.acquire(id, map.revision, 0) else {
            return;
        };
        if upload && let Some(gfx) = &self.gfx {
            gfx.renderer.set_map_texture(slot, self.map_slots.rgba(map));
        }
        let lamp = mesh.lamp();
        let icons = self.map_slots.take_icons(map);
        mesh.map_card(
            matrix,
            &MapCard {
                slot,
                icons: &icons,
            },
            lamp,
        );
        self.map_slots.return_icons(icons);
    }

    fn push_inventory_player(&self, mesh: &mut EntityMesh, preview: Option<PlayerPreview>) {
        mesh.clear();
        let Some(preview) = preview else { return };
        if !self.sim.is_active() {
            return;
        }
        if let Some(sample) = self.self_model.sample_at(1.0) {
            self.push_own_doll(mesh, &sample, preview);
        }
    }

    fn push_own_doll(&self, mesh: &mut EntityMesh, sample: &Sample, preview: PlayerPreview) {
        let equipment = gear::own_equipment(&self.world.inventory);
        let held = equipment[SLOT_HELD]
            .as_ref()
            .and_then(|worn| self.item_icons.held(worn));
        let crown = gear::head_item(&self.item_icons, &equipment);
        self.wear_own_hat(mesh);
        mesh.inventory_player_items(
            &self.own_instance(sample, &equipment, IVec3::ZERO),
            preview.anchor,
            preview.mouse,
            preview.scale,
            held.as_ref(),
            crown.as_ref(),
        );
    }

    fn select_slot(&mut self, slot: u8) {
        self.world.inventory.select(slot);
    }

    fn hud_ping(&self) -> Option<i32> {
        if !self.mods.active(mako_mods::PING) {
            return None;
        }
        let uuid = self.net.as_ref()?.uuid()?;
        self.world.players.get(uuid).map(|player| player.ping)
    }

    fn hud_item_count(&self) -> Option<u16> {
        self.mods
            .active(mako_mods::ITEM_COUNTER)
            .then(|| hud_mods::item_count(&self.mods.config, &self.world.inventory))
    }

    fn hud_memory(&mut self, now: Instant) -> Option<u64> {
        if !self.mods.active(mako_mods::MEMORY) {
            return None;
        }
        self.mods.memory.bytes(now)
    }

    fn scroll_playing(&mut self, delta: MouseScrollDelta) {
        if self.peakstone_captures() {
            self.peakstone.add_scroll(wheel_notches(delta) as f32);
            return;
        }
        if self.mods.zoom.scroll(wheel_lines(delta)) {
            return;
        }
        let step = -wheel_notches(delta);
        if step != 0 {
            let slot = (i32::from(self.world.inventory.selected()) + step).rem_euclid(9) as u8;
            self.select_slot(slot);
        }
    }

    fn reduced_debug(&self) -> bool {
        self.game_options.reduced_debug_info || self.server_reduced_debug
    }

    fn debug_info(&self) -> DebugInfo {
        let Some(gfx) = &self.gfx else {
            return DebugInfo::default();
        };
        let player = &self.sim.player;
        let frustum = self.view_frustum(&self.camera);
        let adapter = gfx.renderer.adapter_info();
        DebugInfo::sample(DebugSample {
            world: &self.world,
            feet: [player.x, player.y, player.z],
            eye: player.eye_position(),
            look: (player.yaw, player.pitch),
            frustum: &frustum,
            stats: gfx.renderer.world().stats(),
            particles: self.particles.system.len(),
            chunk_updates: self.chunk_updates,
            target_fps: self.game_options.fps_limit(),
            display: gfx.renderer.size(),
            gpu: Some((adapter.name.clone(), format!("{:?}", adapter.backend))),
            local_difficulty: self.local_difficulty(),
        })
    }

    fn local_difficulty(&self) -> Option<(f32, u64)> {
        self.sandbox.as_ref()?;
        let survival = self.survival.as_ref()?;
        let player = &self.sim.player;
        let chunk = ColumnPos {
            x: (player.x.floor() as i32).div_euclid(16),
            z: (player.z.floor() as i32).div_euclid(16),
        };
        self.world.column(chunk)?;
        let total = survival.total_ticks();
        let moon = mako_render::daylight::moon_phase(total as f64);
        Some((
            debug_screen::local_difficulty(
                self.difficulty.unwrap_or(2),
                total,
                survival.inhabited_ticks(chunk),
                moon,
            ),
            total / DAY_TICKS,
        ))
    }

    fn hud_day(&self) -> Option<u64> {
        if !self.in_game {
            return None;
        }
        match &self.survival {
            Some(survival) => Some(survival.total_ticks() / DAY_TICKS),
            None => self.server_day,
        }
    }

    fn push_debug_boxes(&self, boxes: &mut Boxes) {
        let origin = boxes.origin();
        // Whole blocks, so this f32 subtraction is exact.
        let shift = origin.as_vec3();
        if let Some(borders) = &self.mods.chunk_borders {
            let player = &self.sim.player;
            borders.lines([player.x, player.y, player.z], |a, b, color| {
                let color = rgba(color >> 8, (color & 0xff) as f32 / 255.0);
                boxes.line(a - shift, b - shift, color);
            });
        }
        if self.chunk_borders {
            let player = &self.sim.player;
            let (cx, cz) = (
                (player.x.floor() as i32).div_euclid(16),
                (player.z.floor() as i32).div_euclid(16),
            );
            for (pos, _) in self.world.columns() {
                if (pos.x - cx).abs().max((pos.z - cz).abs()) <= CHUNK_BORDER_RADIUS {
                    let min = (IVec3::new(pos.x * 16, 0, pos.z * 16) - origin).as_vec3();
                    boxes.wire(min, min + Vec3::new(16.0, 256.0, 16.0), rgba(0x55ff55, 1.0));
                }
            }
        }
        if self.hitboxes {
            let colors = self.mods.hitbox.unwrap_or_default();
            for (_, entity) in self.world.entities.iter() {
                let (min, max) = debug_screen::hitbox_bounds(entity, origin);
                let color = colors.color(&entity.kind);
                boxes.wire(min, max, rgba(color >> 8, (color & 0xff) as f32 / 255.0));
            }
        }
    }

    fn mount_vitals(&self) -> Option<(f32, f32)> {
        if !self.has_vitals() {
            return None;
        }
        let mount = self.world.entities.get(self.vehicle?)?;
        matches!(mount.kind, EntityKind::Mob { .. })
            .then(|| (mount.health(), mount.max_health.unwrap_or(MAX_HEALTH)))
    }

    fn hud_info(&self) -> HudInfo {
        let player = &self.sim.player;
        let active = self.sim.is_active();
        HudInfo {
            fps: self.fps,
            fps_shown: self.fps_shown,
            position: active.then_some((player.x, player.y, player.z)),
            reduced_debug: self.reduced_debug(),
            yaw: player.yaw,
            pitch: player.pitch,
            chunks: self.world.columns().count(),
            entities: self.world.entities.len(),
            health: self.has_vitals().then_some(self.health).flatten(),
            max_health: Some(self.max_health),
            experience: self.has_vitals().then_some(self.experience).flatten(),
            survival: self.has_vitals() && (self.gamemode == 0 || self.gamemode == 2),
            food: self.has_vitals().then_some(player.food_level),
            mount: self.mount_vitals(),
            horse_jump: self
                .sim
                .ride
                .filter(|mount| mount.horse)
                .map(|_| player.horse_jump.power()),
            server: self.net.as_ref().and(self.server.clone()),
            flying: player.abilities.flying,
            score: self.score,
            saturation: self.saturation,
            absorption: self.absorption,
            armor: (ARMOR_START..ARMOR_START + ARMOR_SLOTS)
                .filter_map(|slot| self.world.inventory.slot(slot))
                .map(|stack| armor_points(stack.item))
                .sum(),
            air: (self.has_vitals()
                && active
                && eye_medium(&self.world, player.eye_position()) == Medium::Water)
                .then_some(self.air),
            poison: self.world.effects.get(EFFECT_POISON).is_some(),
            wither: self.world.effects.get(EFFECT_WITHER).is_some(),
            regeneration: self.world.effects.get(EFFECT_REGENERATION).is_some(),
            hunger: self.world.effects.get(EFFECT_HUNGER).is_some(),
            debug: if self.hud.debug {
                self.debug_info()
            } else {
                DebugInfo::default()
            },
        }
    }

    fn quick_setup(&self) -> bool {
        self.options
            .benchmark
            .as_ref()
            .is_some_and(|b| b.quick_setup)
    }

    fn set_grab(&mut self, grab: bool) {
        if grab {
            self.resume_held_input();
        }
        if !grab {
            self.cinematic_mouse = [0.0; 2];
            self.mods.zoom.cancel();
            self.release_held_input();
        }
        let Some(gfx) = &self.gfx else { return };
        if self.quick_setup() {
            gfx.window.set_cursor_visible(false);
            self.grabbed = grab;
            return;
        }
        if grab {
            let result = gfx
                .window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| gfx.window.set_cursor_grab(CursorGrabMode::Confined));
            match result {
                Ok(()) => {
                    gfx.window.set_cursor_visible(false);
                    self.grabbed = true;
                }
                Err(error) => log::warn!("cannot grab cursor: {error}"),
            }
        } else {
            if let Err(error) = gfx.window.set_cursor_grab(CursorGrabMode::None) {
                log::warn!("cannot release cursor: {error}");
            }
            gfx.window.set_cursor_visible(true);
            if self.grabbed {
                let (width, height) = gfx.renderer.size();
                let center =
                    winit::dpi::PhysicalPosition::new(f64::from(width / 2), f64::from(height / 2));
                if let Err(error) = gfx.window.set_cursor_position(center) {
                    log::debug!("cannot move the cursor to the centre: {error}");
                }
            }
            self.grabbed = false;
            self.mods.freelook.end();
            self.clicks = 0;
            self.use_clicks = 0;
            self.drops = 0;
        }
    }

    fn request_screenshot(&mut self) {
        if let Some(gfx) = &mut self.gfx {
            gfx.renderer.request_screenshot();
        }
    }

    fn finish_screenshot(&mut self, event_loop: &ActiveEventLoop) {
        if self.benchmark_shot_wait.is_some() {
            return;
        }
        if let Some(waited) = self.icon_leave {
            self.finish_icon_leave(waited);
            return;
        }
        if self.in_game {
            self.game_frames += 1;
            if let Some(capture) = &self.options.capture {
                if capture.open_chat && self.game_frames == 2 {
                    self.mods.zoom.cancel();
                    self.hud.screen = Screen::chat("");
                }
                if !self.capture_requested && self.game_frames >= capture.after_frames {
                    self.capture_requested = true;
                    self.request_screenshot();
                    return;
                }
            }
        }
        let Some(shot) = self.gfx.as_mut().and_then(|g| g.renderer.take_screenshot()) else {
            return;
        };
        if let Some(capture) = self
            .options
            .capture
            .clone()
            .filter(|_| self.capture_requested)
        {
            if let Err(error) = screenshot::write_png(&capture.path, &shot) {
                self.error = Some(error);
            } else {
                println!("captured {}", capture.path.display());
            }
            event_loop.exit();
            return;
        }
        let taken = std::time::SystemTime::now();
        self.screenshot_panel.begin(
            shot,
            move |shot| screenshots_dir().and_then(|dir| screenshot::save(&dir, shot, taken)),
            Instant::now(),
        );
    }

    fn update_screenshot_panel(&mut self, now: Instant) {
        if self.screenshot_panel.is_idle() {
            return;
        }
        let size = self
            .gfx
            .as_mut()
            .filter(|_| !self.grabbed)
            .map(|gfx| gfx.renderer.ui_mut().size());
        match self.screenshot_panel.update(now, size) {
            Some(Outcome::Saved(path)) => {
                let pattern = self
                    .lang
                    .get("screenshot.success")
                    .unwrap_or("Saved screenshot as %s");
                let upload = self.screenshot_actions.upload_enabled();
                let pieces = screenshot_actions::line(pattern, &path, upload);
                self.hud.push_chat_styled(&pieces, 1, now);
                log::info!("saved screenshot {}", path.display());
            }
            Some(Outcome::Failed(error)) => {
                let text = format!("\u{a7}cFailed to save screenshot: {error}");
                self.hud
                    .push_chat(chat::legacy(&text, mako_render::rgb(0xffffff)), 1, now);
            }
            Some(Outcome::Published(link)) => {
                mako_inventory::text_edit::Clipboard::set(&mut self.clipboard, &link);
                let text = format!("Screenshot link copied: {link}");
                self.hud
                    .push_chat(chat::legacy(&text, mako_render::rgb(0xffffff)), 1, now);
            }
            None => {}
        }
    }

    fn update_screenshot_actions(&mut self) {
        while let Some(update) = self.screenshot_actions.poll() {
            self.apply_screenshot_update(Some(update));
        }
    }

    fn apply_screenshot_update(&mut self, update: Option<screenshot_actions::Update>) {
        let now = Instant::now();
        match update {
            Some(screenshot_actions::Update::Notice(text)) => {
                let spans = chat::legacy(&text, mako_render::rgb(0xffffff));
                self.hud.push_chat(spans, 1, now);
            }
            Some(screenshot_actions::Update::Link(link)) => {
                mako_inventory::text_edit::Clipboard::set(&mut self.clipboard, &link);
                let text = format!("Screenshot link copied: {link}");
                let spans = chat::legacy(&text, mako_render::rgb(0xffffff));
                self.hud.push_chat(spans, 1, now);
            }
            Some(screenshot_actions::Update::Deleted(path)) => {
                let spans = chat::legacy("Screenshot deleted", mako_render::rgb(0xffffff));
                self.hud.replace_screenshot_line(&path, spans);
            }
            None => {}
        }
    }

    fn screenshot_panel_click(&mut self, event: &WindowEvent) -> bool {
        if !matches!(
            event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            }
        ) || !self.screenshot_panel.is_shown()
        {
            return false;
        }
        let Some(gfx) = &mut self.gfx else {
            return false;
        };
        let size = gfx.renderer.ui_mut().size();
        let consumed = self.screenshot_panel.click(size, Instant::now());
        if consumed {
            self.sounds.ui_click();
        }
        consumed
    }

    fn mark_input(&mut self, at: Instant) {
        if let Some(gfx) = &mut self.gfx {
            gfx.renderer.mark_input(at);
        }
    }

    fn mark_input_now(&mut self) {
        if let Some(gfx) = &mut self.gfx {
            gfx.renderer.mark_input_now();
        }
    }

    fn mouse_motion(&mut self, delta: (f64, f64)) {
        if self.game_focused() && self.peakstone_captures() {
            let (dx, dy) = self.game_options.mouse_delta(delta);
            let f = self.game_options.sensitivity * 0.6 + 0.2;
            let scale = f * f * f * 8.0 * 0.15;
            self.peakstone
                .add_look(dx as f32 * scale, -(dy as f32) * scale);
            return;
        }
        if self.camera_entity.is_some() && self.physics_active() {
            return;
        }
        if self.physics_active() {
            if !self.mods.freelook.is_active() {
                self.cinematic_sample_pending = true;
                self.cinematic_mouse[0] += delta.0;
                self.cinematic_mouse[1] -= delta.1;
                return;
            }
            let (dx, dy) = self.game_options.mouse_delta(delta);
            self.sim.player.sensitivity = self.game_options.sensitivity;
            self.mods
                .freelook
                .turn(dx, dy, self.game_options.sensitivity);
        } else {
            self.camera.rotate(delta.0 as f32, delta.1 as f32);
        }
    }

    fn cinematic_frame(&mut self) {
        if !self.cinematic.enabled() && !self.cinematic_sample_pending {
            return;
        }

        let mouse = std::mem::take(&mut self.cinematic_mouse);
        if !self.grabbed
            || !self.game_focused()
            || self.mods.freelook.is_active()
            || !self.physics_active()
        {
            return;
        }
        self.cinematic_sample_pending = false;
        let [yaw, pitch] = self.cinematic.frame(
            mouse,
            self.game_options.sensitivity,
            self.sim.alpha() as f32,
            self.game_options.invert_mouse,
        );
        if self.cinematic.enabled() || mouse != [0.0; 2] {
            self.sim.player.turn_scaled(yaw, pitch);
            self.sim.sync_angles(&mut self.camera);
        }
    }

    fn drive_stats_scene(&mut self, now: Instant) {
        if !self.in_game {
            return;
        }
        while let Some(at) = self
            .frame_stats
            .as_mut()
            .and_then(|s| s.next_mouse_event(now))
        {
            self.mark_input(at);
            self.mouse_motion((MOUSE_COUNTS_PER_EVENT, 0.0));
        }
        while let Some(tick) = self
            .frame_stats
            .as_mut()
            .and_then(|s| s.next_heavy_tick(now))
        {
            let mut dirty = Vec::new();
            tick_heavy(&mut self.world, tick, &mut dirty);
            self.mesh_queue.push(&dirty);
            self.animator.track(&self.world.entities);
        }
    }

    fn world_paused(&self) -> bool {
        self.sandbox.is_some()
            && matches!(
                self.hud.screen,
                Screen::Paused
                    | Screen::Achievements
                    | Screen::Statistics
                    | Screen::ConfirmAccountSwitch
            )
    }

    fn begin_hosted_frame(&mut self) {
        let now = Instant::now();
        self.sync_perf(now);
        if let Some(perf) = &mut self.perf {
            perf.begin(now);
        }
    }

    fn end_hosted_frame(&mut self) {
        let (Some(perf), Some(game)) = (self.perf.as_mut(), self.hosted.as_mut()) else {
            return;
        };
        let view = game.perf_view();
        let unfocused = self.window_activity.state().unfocused;
        let options = &self.game_options;
        let Some(renderer) = game.renderer_mut() else {
            return;
        };
        let context = crate::perfrec::Context {
            in_game: view.in_world,
            unfocused,
            gui_open: view.gui_open,
            vsync: options.vsync,
            fullscreen: match (options.fullscreen, options.fullscreen_mode) {
                (false, _) => 0,
                (true, crate::game_options::FullscreenMode::Borderless) => 1,
                (true, crate::game_options::FullscreenMode::Exclusive) => 2,
            },
            render_distance: view.render_distance,
            fps_limit: options.fps_limit().unwrap_or(0),
            entities: view.entities,
            players: 0,
            chunks_loaded: 0,
            mesh_pending: 0,
            post: renderer.post_parts(),
        };
        renderer.drain_gpu_frames(|frame| perf.gpu(frame));
        perf.set_gpu_frame(renderer.gpu_frame());
        if perf.end(Instant::now(), context, 0, None) {
            perf.set_slow(0, renderer.world().stats().draw_calls);
        }
    }

    fn sync_perf(&mut self, now: Instant) {
        let wanted = (self.game_options.perf_record || self.perf_env)
            && self.frame_stats.is_none()
            && self.options.benchmark.is_none();
        if !wanted {
            if self.perf.take().is_some()
                && let Some(gfx) = &mut self.gfx
            {
                gfx.renderer.set_gpu_timing(false);
            }
            self.perf_failed = false;
        } else if self.perf.is_none()
            && !self.perf_failed
            && let Some(renderer) = match &mut self.gfx {
                Some(gfx) => Some(&mut gfx.renderer),
                None => self.hosted.as_mut().and_then(|game| game.renderer_mut()),
            }
        {
            let gpu = crate::perfrec::GpuInfo::new(
                renderer.adapter_info(),
                renderer.present_mode(),
                renderer.gpu_timing_mode(),
                mako_render::gpu_timing_requested(),
            );
            self.perf = crate::perfrec::dir()
                .and_then(|dir| crate::perfrec::Recorder::start(dir, now, gpu));
            self.perf_failed = self.perf.is_none();
        }
        if self.perf.is_some()
            && let Some(renderer) = match &mut self.gfx {
                Some(gfx) => Some(&mut gfx.renderer),
                None => self.hosted.as_mut().and_then(|game| game.renderer_mut()),
            }
        {
            renderer.set_gpu_timing(true);
            renderer.set_gpu_sample_every(1);
        }
        let on = self.perf.is_some();
        if let Some(net) = &mut self.net {
            net.packets_mut().set_enabled(on);
        }
    }

    fn step_logic(&mut self, now: Instant) -> (bool, bool) {
        let elapsed = now.duration_since(self.last_logic).as_secs_f32();
        self.last_logic = now;
        if self.in_game {
            let net_started = self.perf.as_ref().map(|_| Instant::now());
            let net_result = self.update_network();
            if let (Some(perf), Some(started)) = (self.perf.as_mut(), net_started) {
                perf.network(started.elapsed());
            }
            if let Err(error) = net_result {
                let reason = format!("{error:#}");
                let reason = reason
                    .strip_prefix("disconnected: ")
                    .unwrap_or(&reason)
                    .to_string();
                let reason = chat::sign_text(&chat::parse(&reason, &self.lang), 2048);
                log::info!("disconnected: {reason}");
                self.leave_game(Page::Disconnected {
                    kind: DisconnectKind::Lost,
                    reason,
                });
            }
        } else {
            self.menu.poll(now);
            self.poll_connect();
            self.reap_saves();
        }
        if self.mod_menu.poll_import(&mut self.mods) {
            self.menu.reload_servers();
        }
        self.apply_mod_menu_options();
        self.poll_launcher();
        self.offer_import();

        self.hud.stats.advance(Instant::now());

        let world_paused = self.world_paused();
        if self.in_game {
            self.poll_practice(world_paused);
            self.sync_far_distance();
        }
        if self.world_save.is_some() && self.in_game {
            if world_paused != self.world_pause_saved {
                self.world_pause_saved = world_paused;
                if world_paused {
                    self.save_world(false);
                }
            }
            if self
                .world_save
                .as_ref()
                .is_some_and(|save| save.autosave_due(Instant::now()))
            {
                self.save_world(false);
            }
        }
        let ran_physics = self.in_game && self.physics_active() && !world_paused;
        if ran_physics && let Err(error) = self.run_physics(elapsed) {
            self.leave_game(Page::Disconnected {
                kind: DisconnectKind::Lost,
                reason: format!("{error:#}"),
            });
        }
        (world_paused, ran_physics)
    }

    fn background_pacing_allowed(&self) -> bool {
        #[cfg(feature = "frame-log")]
        let logging = self.frame_log.is_some();
        #[cfg(not(feature = "frame-log"))]
        let logging = false;
        !logging && self.frame_stats.is_none() && self.options.benchmark.is_none()
    }

    fn gameplay_day_time(&self) -> i64 {
        self.survival.as_ref().map_or_else(
            || self.day.time() as i64,
            |survival| survival.time_of_day() as i64,
        )
    }

    fn advance_loose(&mut self, dt: f32) {
        let pulls = matches!(self.gamemode, 0 | 2);
        let own_pull = (self.sim.is_active() && pulls).then(|| {
            let p = &self.sim.player;
            [p.x, p.y + f64::from(p.eye_height()) / 2.0, p.z]
        });
        let own_box = (self.sim.is_active() && self.gamemode != 3).then(|| {
            let p = &self.sim.player;
            crate::projectiles::own_hit_box(self.own_id(), [p.x, p.y, p.z], self.gamemode == 1)
        });
        self.projectiles.advance(dt, &self.world, own_pull, own_box);
        self.flights.advance(dt);
    }

    fn background_logic(&mut self, now: Instant) {
        let elapsed = now.duration_since(self.last_logic).as_secs_f32();
        let (world_paused, _) = self.step_logic(now);
        if self.in_game && !world_paused {
            self.advance_loose(elapsed);
            self.loose_ahead += elapsed;
        }
    }

    fn background_frame(
        &mut self,
        event_loop: &ActiveEventLoop,
        now: Instant,
        frames: Option<u32>,
        logic: u32,
    ) {
        self.background = true;
        let frame_wait = match frames {
            Some(fps) => self.limiter.wait_until(now, Some(fps)),
            None => {
                self.limiter.reset();
                Some(now + Duration::from_secs(1))
            }
        };
        let logic_wait = self.logic_limiter.wait_until(now, Some(logic));
        if frame_wait.is_none() {
            self.skip_logic = logic_wait.is_some();
            event_loop.set_control_flow(ControlFlow::Poll);
            match (DRAW_IN_ABOUT_TO_WAIT, &self.gfx) {
                (true, _) => self.redraw(event_loop),
                (false, Some(gfx)) => gfx.window.request_redraw(),
                (false, None) => {}
            }
        } else if logic_wait.is_none() {
            event_loop.set_control_flow(ControlFlow::Poll);
            self.background_logic(Instant::now());
        } else if let Some(wake) = next_wake(frame_wait, logic_wait) {
            event_loop.set_control_flow(ControlFlow::WaitUntil(wake));
        }
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        profiling::finish_frame!();
        profiling::scope!("frame");
        let now = Instant::now();
        self.peakstone_page();
        self.map_slots.begin_frame();
        let elapsed = now.duration_since(self.last_frame).as_secs_f32();
        self.session_stats.frame(elapsed, self.activity());
        self.hud.frames.push(elapsed);
        let dt = elapsed.min(0.1);
        self.last_frame = now;
        if self.options.connect.is_none()
            && !self.in_game
            && self.gfx.is_some()
            && let Some(entry) = self.frame_stats.as_mut().and_then(|s| s.entry())
        {
            match entry {
                crate::framestats::Entry::Demo => self.enter_demo(),
                crate::framestats::Entry::Benchmark => self.enter_benchmark(event_loop),
                crate::framestats::Entry::World(folder) => self.enter_world(&folder),
            }
        }
        self.sync_perf(now);
        if let Some(s) = &mut self.frame_stats {
            s.begin(now);
        }
        if let Some(p) = &mut self.perf {
            p.begin(now);
        }
        self.drive_stats_scene(now);
        let mut t_phase = now;

        let (world_paused, ran_physics) = if std::mem::take(&mut self.skip_logic) {
            (self.world_paused(), false)
        } else {
            self.step_logic(now)
        };
        if !ran_physics && self.in_game && (!self.sim.is_active() || self.free_fly) {
            let speed = if self.input.fast() {
                FLY_SPEED * FAST_MULTIPLIER
            } else {
                FLY_SPEED
            };
            self.camera.translate(self.input.movement(), dt, speed);
        }

        self.cinematic_frame();

        let view = self.view_chunks();
        if let Some(survival) = &mut self.survival {
            survival.set_paused(world_paused);
            survival.set_view_distance(view);
        }
        if let Some(ticks) = &mut self.block_ticks {
            ticks.set_radius(view);
        }
        if self.in_game && !world_paused {
            match &self.survival {
                Some(survival) => {
                    self.day.set(survival.time_of_day() as i64);
                    self.day
                        .advance(self.sim.alpha() as f32 * TICK_SECONDS as f32);
                }
                None => self.day.advance(dt),
            }
            self.weather.advance(dt);
            self.cloud_ticks += f64::from(dt) * mako_render::daylight::TICKS_PER_SECOND;
            self.torch_flicker.advance(dt);
            let target = self.eye_fog_target();
            self.eye_fog.advance(dt, target);
        }
        let sky_state = self.sky_state();
        let water_view = self.water_view(&sky_state);
        let overlay_view = self.overlay_view(dt);
        if let Some(gfx) = &mut self.gfx {
            gfx.renderer
                .advance_block_animations(f64::from(dt), self.game_options.animated_textures);
            gfx.renderer.set_sky_state(sky_state);
            gfx.renderer.set_water_view(water_view);
            gfx.renderer.set_screen_overlay(overlay_view);
            gfx.renderer.set_torch_flicker(self.torch_flicker.value());
            gfx.renderer.set_cloud_ticks(self.cloud_ticks);
            let mut clouds = cloud_settings(&self.game_options);
            clouds.enabled &= !crate::environment::Look::read(&self.mods).hide_clouds;
            gfx.renderer.set_cloud_settings(clouds);
            let sky = self.mods.visual.custom_sky;
            let preview = self.mod_menu.sky_preview().map(|preview| preview.look);
            if let Some(layers) = self
                .pack_sky
                .poll(shows_pack(sky.as_ref()) || shows_pack(preview.as_ref()))
            {
                gfx.renderer.set_pack_sky(&layers);
            }
            gfx.renderer.set_custom_sky(sky);
            let wants = MenuPictureWants::read(
                &self.mods,
                &mut self.theme_file_path,
                &mut self.system_dark,
                &gfx.window,
                gfx.renderer.size(),
                self.in_game,
            );
            let shown_before = self.launcher_look.shown().cloned();
            let look_change = self.launcher_look.poll(wants.look);
            // While the first theme is decoded, the built-in wallpaper is not started just to be replaced.
            let themed = self.launcher_look.shown().is_some()
                || (self.launcher_look.waiting() && !self.wallpaper.asked());
            let wanted = wants.wallpaper.filter(|_| !themed);
            let first_frame = self.frames == 0;
            match self.wallpaper.poll(wanted) {
                Some(crate::wallpaper::Change::Show(picture)) => {
                    let shown = gfx.renderer.set_theme_image(picture.size, &picture.rgba);
                    let aspect = picture.size.0 as f32 / picture.size.1 as f32;
                    self.wallpaper
                        .set_visible(shown.then_some(aspect), now, first_frame);
                }
                Some(crate::wallpaper::Change::Clear) if !themed => {
                    gfx.renderer.set_theme_image((1, 1), &[0, 0, 0, 0]);
                    self.wallpaper.set_visible(None, now, false);
                }
                _ => {}
            }
            match look_change {
                Some(crate::launcher_look::Change::Show(picture)) => {
                    let shown = gfx.renderer.set_theme_image(picture.size, &picture.rgba);
                    // The fade of the built-in wallpaper is reused; its aspect is not, the parts carry their own.
                    // The same theme read again, for example when the window gets the focus back, does not fade.
                    let again = shown_before
                        .zip(self.launcher_look.shown())
                        .is_some_and(|(before, shown)| before.name == shown.name);
                    self.wallpaper
                        .set_visible(shown.then_some(1.0), now, first_frame || again);
                }
                Some(crate::launcher_look::Change::Clear) => {
                    // The built-in wallpaper loads again and shows when it is decoded.
                    gfx.renderer.set_theme_image((1, 1), &[0, 0, 0, 0]);
                    self.wallpaper.set_visible(None, now, false);
                }
                None => {}
            }
            let look = self.launcher_look.shown().cloned();
            // The theme's in-game colours are copied once per theme load, never looked up per frame.
            if self.launcher_look.generation() != self.hud_theme_generation {
                self.hud_theme_generation = self.launcher_look.generation();
                let colors = look.as_ref().map(|shown| shown.hud).unwrap_or_default();
                if self.mods.config.hud_theme != colors {
                    self.mods.config.hud_theme = colors;
                    self.mods.sync();
                }
                self.hud.hud_theme = colors;
            }
            self.menu
                .set_launcher_look(look.clone(), self.launcher_look.generation());
            self.mod_menu.set_launcher_look(look);
            let view = self.wallpaper.view(now);
            self.mod_menu.set_wallpaper(view);
            self.menu.set_wallpaper(view);
            let panorama = self.panorama_loaded
                && !self.in_game
                && self.mods.config.wallpaper == mako_mods::Wallpaper::Panorama;
            gfx.renderer.set_panorama(
                panorama,
                now.saturating_duration_since(self.session_started_at)
                    .as_secs_f64(),
            );
            self.menu.set_panorama(panorama);
            self.menu.set_button_style(self.mods.config.button_style);
        }
        self.update_weather(dt);
        // The game tick, as the frame recording counts it: everything from the start of the frame to here.
        let tick_time = now.elapsed();
        if self.frame_stats.is_some() || self.perf.is_some() {
            let spent = t_phase.elapsed();
            if let Some(s) = &mut self.frame_stats {
                s.phase(0, spent);
            }
            if let Some(p) = &mut self.perf {
                p.stage(0, spent);
            }
            t_phase = Instant::now();
        }
        self.update_audio();
        let info = self.hud_info();
        let ping = self.hud_ping();
        let item_count = self.hud_item_count();
        self.update_block_info();
        let held_item = self.world.inventory.held().map(|stack| stack.item);
        let day = self.hud_day();
        let stopwatch = self.mods.stopwatch.elapsed(now);
        let combo = self.mods.combo.value(now);
        let memory = self.hud_memory(now);
        self.hud.advance(dt, &info);
        self.hud.track_held(&self.world.inventory);
        self.hud.border_warning = self.border_warning(now);
        self.hud.low_health = self.low_health(now);
        self.hud.server_ui.set_style(self.mods.ui);
        if self.chat_style != self.mods.ui.chat {
            self.chat_style = self.mods.ui.chat;
            self.hud
                .set_chat_settings(ChatSettings::new(&self.game_options, self.chat_style));
        }
        if self.in_game {
            let raw = self.input.physics();
            let axis = |plus: bool, minus: bool| f32::from(i8::from(plus) - i8::from(minus));
            self.peakstone
                .set_movement(peakstone_host::CameraMoveInput {
                    forward: axis(raw.forward, raw.back),
                    right: axis(raw.right, raw.left),
                    up: axis(raw.jump, raw.sneak),
                    sprint: raw.sprint,
                });
            self.fill_peakstone_world();
            let policy = &self.mods.policy;
            self.peakstone
                .update_cameras(dt, &mut self.world, &|id| policy.allows(id));
            if !self.hud.hidden && !self.hud.debug {
                self.peakstone
                    .render(&mut self.world, &|id| policy.allows(id));
            }
        }
        let render_camera = self.render_camera(dt);
        self.update_shaders(&render_camera);
        #[cfg(feature = "frame-log")]
        let camera_read = Instant::now();
        let cps = (
            self.mods.left_clicks.rate(now),
            self.mods.right_clicks.rate(now),
        );
        let keys = self.input.hud_keys(self.attack_held, self.use_held);
        let sprint = self.sprint_state();
        self.potions.update(&self.world.effects, now);
        let (mut boxes, mut figures, mut hand, mut shadows) = match &mut self.gfx {
            Some(gfx) => (
                std::mem::take(gfx.renderer.boxes_mut()),
                std::mem::take(gfx.renderer.entities_mut()),
                std::mem::take(gfx.renderer.hand_entities_mut()),
                std::mem::take(gfx.renderer.shadows_mut()),
            ),
            None => return,
        };
        self.animator.advance(dt, &self.world.entities);
        self.finish_deaths();
        let ahead = std::mem::take(&mut self.loose_ahead);
        self.advance_loose((elapsed - ahead).clamp(0.0, 0.1));
        let viewer = [self.sim.player.x, self.sim.player.y, self.sim.player.z];
        for (object, at) in self.projectiles.drain_impacts() {
            self.particles.thrown_impact(viewer, object, at);
        }
        for (at, motion) in self.projectiles.drain_trails() {
            self.particles.rocket_trail(viewer, at, motion);
        }
        if self.is_dead() {
            self.own_death = (self.own_death + dt * 20.0 / OWN_DEATH_TICKS).min(1.0);
        } else {
            self.own_death = 0.0;
        }
        if self.sim.is_active() {
            self.self_model.update(dt, &self.sim.player);
        } else {
            self.self_model.clear();
        }
        if self.in_game {
            let visible = self.boss_in_view(&render_camera);
            let gui_width = self.gfx.as_ref().map_or(427.0, |gfx| {
                let (w, h) = gfx.renderer.size();
                w as f32 / self.gui_scale(w, h)
            });
            self.hud
                .server_ui
                .sync(&self.world, &self.font, &self.lang, dt, gui_width, visible);
        }
        self.glint_clock = (self.glint_clock + dt * self.mods.visual.glint.speed) % 3600.0;
        if let Some(gfx) = &mut self.gfx {
            gfx.renderer.set_glint_time(self.glint_clock);
        }
        self.item_icons
            .set_needles(self.needles.compass_turn(), self.needles.clock_turn());
        let origin = render_camera.render_origin();
        figures.set_origin(origin);
        boxes.set_origin(origin);
        shadows.set_origin(origin);
        figures.set_eye(rel(self.camera.eye(), origin));
        figures.set_glint_tint(self.mods.visual.glint.tint);
        let old = self.mods.visual.old;
        figures.set_old_look(old.third_person_item, old.armour_tint);
        hand.set_glint_tint(self.mods.visual.glint.tint);
        self.item_icons
            .set_shiny_potions(self.mods.visual.glint.shiny_potions);
        let frustum = self.view_frustum(&render_camera);
        let forward = render_camera.forward();
        let right = forward.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(forward).normalize_or_zero();
        let entity_shadow_sweep = self
            .gfx
            .as_ref()
            .and_then(|gfx| gfx.renderer.entity_shadow_sweep());
        let view = EntityView {
            camera: &render_camera,
            frustum: &frustum,
            shadows: entity_shadow_sweep,
            forward,
            right,
            up,
            origin,
        };
        self.collect_entity_buckets(&mut boxes, dt, view.frustum, render_camera.position);
        self.push_debug_boxes(&mut boxes);
        self.animate_table_books();
        let lighting = self
            .gfx
            .as_ref()
            .map_or(Lighting::FULL, |gfx| gfx.renderer.world().lighting());
        let mut buckets = std::mem::take(&mut self.entity_buckets);
        let mut custom_labels = std::mem::take(&mut self.custom_labels);
        let mut label_scratch = std::mem::take(&mut self.label_scratch);
        let mut mob_crowd = std::mem::take(&mut self.mob_crowd);
        let frame_maps = self.frame_maps(&mut buckets.frame_maps);
        self.push_players(&mut figures, view, lighting, &buckets);
        self.push_mobs(
            &mut figures,
            lighting,
            view,
            &buckets.mobs,
            &mut custom_labels,
            &mut label_scratch,
            &mut mob_crowd,
        );
        self.push_objects(
            &mut figures,
            lighting,
            view,
            &buckets.objects,
            &frame_maps,
            &mut custom_labels,
            &mut label_scratch,
        );
        self.push_leashes(&mut figures, lighting, -view.forward, &buckets.leashed);
        self.push_tile_models(&mut figures, lighting, &render_camera);
        self.push_fire(&mut figures, view, &buckets.burning);
        self.push_border(&mut figures, &render_camera);
        self.entity_buckets = buckets;
        self.custom_labels = custom_labels;
        self.label_scratch = label_scratch;
        self.mob_crowd = mob_crowd;
        self.push_hand(&mut hand, lighting);
        self.push_shadows(&mut shadows, render_camera.position);
        let bobbing = self.view_bob_sample();
        let roll = self.view_roll_sample();
        let warp = self.view_warp_sample();
        let hand_fov_scale = if self.in_game && self.sim.is_active() {
            self.view_fov_scale()
        } else {
            1.0
        };
        let outline = self.outline_target();
        let own_crack = if self.in_game {
            self.clicker.crack()
        } else {
            None
        };
        collect_cracks(
            &self.world,
            own_crack,
            &mut self.cracks,
            &mut self.outline_boxes,
        );
        self.hud.server_ui.set_nick(self.mods.nick());
        let pack_names = self.pack_names();
        let marker_style = (!self.hud.hidden)
            .then(|| self.marker_style())
            .flatten()
            .and_then(|style| self.waypoint_scope().map(|scope| (style, scope)));
        let waypoint_view = marker_style
            .as_ref()
            .map(|_| (self.marker_view(&render_camera), origin));
        let (hud_speed, hud_saturation) = (self.hud_speed(), self.hud_saturation());
        let hud_doll = self.hud_doll();
        let physics_active = self.physics_active();
        let third_person = self.view_perspective() != Perspective::First;
        let peakstone_typing = !self.game_focused();
        let player_look = self.own_skin_look();
        self.mod_menu
            .set_player(&self.player_name, player_look.skin, player_look.model);
        let Some(gfx) = &mut self.gfx else { return };
        gfx.renderer.set_outline(outline);
        gfx.renderer.set_hand_offset(self.mods.visual.hand_offset);
        gfx.renderer.set_outline_style(self.mods.visual.outline);
        gfx.renderer
            .set_hit_colour(self.mods.visual.hit_colour, self.mods.visual.hit_strength);
        gfx.renderer.set_fullbright(self.mods.visual.fullbright);
        gfx.renderer.set_motion_blur(
            self.mods
                .visual
                .motion_blur
                .filter(|_| self.in_game)
                .map(|strength| mako_mods::blend_weight(strength, dt)),
        );
        self.particles.set_option(self.game_options.particles as u8);
        gfx.renderer.particle_batch_mut().origin = origin;
        self.particles
            .system
            .fill(gfx.renderer.particle_batch_mut(), self.sim.alpha());
        gfx.renderer.set_cracks(&self.cracks);
        self.tile_view.sync(
            &self.world,
            &mut gfx.renderer,
            self.animator.partial(),
            (self.camera.position.to_array(), origin),
            self.font.unicode().map(|u| &**u),
        );
        *gfx.renderer.boxes_mut() = boxes;
        *gfx.renderer.entities_mut() = figures;
        *gfx.renderer.hand_entities_mut() = hand;
        if self.frame_stats.is_some() || self.perf.is_some() {
            let spent = t_phase.elapsed();
            if let Some(s) = &mut self.frame_stats {
                s.phase(1, spent);
            }
            if let Some(p) = &mut self.perf {
                p.stage(1, spent);
            }
            t_phase = Instant::now();
        }
        *gfx.renderer.shadows_mut() = shadows;
        gfx.renderer.set_view_bob(bobbing);
        gfx.renderer.set_view_roll(roll);
        gfx.renderer.set_view_warp(warp);
        gfx.renderer.set_hand_fov_scale(hand_fov_scale);
        let (width, height) = gfx.renderer.size();
        let scale = scale_for(width, height, self.game_options.gui_scale);
        self.mods.config.gui_height = mako_mods::GuiHeight((height as f32 / scale).ceil());
        if let Some(installed) = self.pack_browser.as_mut().and_then(PackBrowser::poll) {
            self.pack_inventory = pack_inventory();
            if let Some(menu) = &mut self.pack_menu {
                menu.refresh(
                    self.pack_inventory.iter().map(PackEntry::from).collect(),
                    &installed,
                );
            }
        }
        if let Some(browser) = &mut self.pack_browser {
            if browser.take_icons_dirty() {
                gfx.renderer
                    .set_gui_region(PACK_ICON_X, PACK_ICON_Y, &browser.icon_sheet());
            }
        } else if self.pack_icons_dirty
            && let Some(menu) = &self.pack_menu
        {
            let icons = menu.icon_sheet((width as f32 / scale, height as f32 / scale));
            gfx.renderer
                .set_gui_region(PACK_ICON_X, PACK_ICON_Y, &icons);
            for (slot, image) in menu.icon_slots((width as f32 / scale, height as f32 / scale)) {
                gfx.renderer.set_server_icon(slot, &image);
            }
            self.pack_icons_dirty = false;
        }
        let ui = gfx.renderer.ui_mut();
        ui.begin(width, height, scale);
        ui.set_glint_time(self.glint_clock);
        ui.set_glint_tint(self.mods.visual.glint.tint);
        #[cfg(feature = "frame-log")]
        let draw_hud = self.frame_log.is_none();
        #[cfg(not(feature = "frame-log"))]
        let draw_hud = true;
        let draw_hud = draw_hud
            && !self.frame_stats.as_ref().is_some_and(|s| s.no_hud)
            && self.icon_leave.is_none();
        if !self.peakstone.is_empty() {
            let mut shared = self.peakstone.frame_mut();
            shared.fps = info.fps;
            shared.cps = peakstone_host::Clicks {
                left: u32::try_from(cps.0).unwrap_or(u32::MAX),
                right: u32::try_from(cps.1).unwrap_or(u32::MAX),
            };
            shared.armor = crate::peakstone_mods::armor(&self.world.inventory);
            shared.effects = crate::peakstone_mods::effects(&self.world.effects);
            shared.position = info
                .position
                .filter(|_| !self.server_reduced_debug)
                .map(|(x, y, z)| peakstone_host::Vec3 { x, y, z });
            shared.facing = Some(peakstone_host::Rotation {
                yaw: info.yaw.rem_euclid(360.0),
                pitch: self.sim.player.pitch,
            });
            shared.health = info.health.map(|current| peakstone_host::HealthBar {
                current,
                max: info.max_health.unwrap_or(current),
                absorption: info.absorption,
            });
            shared.food = info.food.map(|level| peakstone_host::FoodBar {
                level: u32::try_from(level).unwrap_or(0),
                saturation: info.saturation,
            });
            shared.experience =
                info.experience
                    .map(|(progress, level)| peakstone_host::ExperienceBar {
                        level: u32::try_from(level).unwrap_or(0),
                        progress,
                    });
            shared.held = crate::peakstone_mods::held(&self.world.inventory);
            shared.carried = crate::peakstone_mods::carried(&self.world.inventory);
            shared.typing = peakstone_typing;
        }
        let doll_shown = draw_hud && hud_doll && !self.hud.hidden;
        let mut preview = None;
        let mut hud_sampled = false;
        let frame = HudFrame {
            font: &self.font,
            items: &self.item_icons,
            inventory: &self.world.inventory,
            lang: &self.lang,
            server_ui: Some(&self.hud.server_ui),
            fps: info.fps,
            ping,
            item_count,
            playtime: now
                .saturating_duration_since(self.session_started_at)
                .as_secs(),
            day,
            stopwatch,
            combo,
            ender_pearl: self
                .mods
                .cooldown_seconds(mako_mods::Cooldown::EnderPearl, now),
            golden_apple: self
                .mods
                .cooldown_seconds(mako_mods::Cooldown::GoldenApple, now),
            server: self.server.as_deref(),
            server_icon: self.menu.connected_icon_slot(),
            memory,
            cps,
            keys,
            position: info.position,
            yaw: info.yaw,
            sprint,
            sneak_toggled: self.mods.sneak.is_latched(),
            potions: self.potions.lines(),
            block: self.block_info.view(held_item),
            packs: &pack_names,
            server_pack: self.server_pack.as_ref().map(|_| "Server pack"),
            speed: hud_speed,
            saturation: hud_saturation,
            action_bar: self.hud.server_ui.moved_action_line(),
            doll: hud_doll,
            modern: None,
            sample: false,
        };
        if self.in_game && self.waiting_for_spawn.is_none() {
            if draw_hud {
                self.hud.covered = self.options_menu.is_open() || self.mod_menu.is_open();
                let spectator = self.gamemode == 3;
                let targeting = !spectator
                    && self.mods.crosshair.is_some_and(|c| c.highlights())
                    && physics_active
                    && {
                        let player = &self.sim.player;
                        let (x, y, z) = player.interpolated_position(self.sim.alpha());
                        let eye = [x, y + f64::from(player.eye_height()), z];
                        crosshair_over_entity(
                            &self.world,
                            eye,
                            (player.head_yaw, player.pitch),
                            self.gamemode == 1,
                            self.vehicle,
                            &mut self.outline_boxes,
                        )
                    };
                self.hud.crosshair_context = crate::crosshair::CrosshairContext {
                    third_person,
                    spectator,
                    targeting,
                };
                self.hud.editing_layout = self.mod_menu.is_open();
                self.hud.tick_alpha = self.sim.alpha() as f32;
                if let (Some((style, (server, world))), Some(waypoint_view)) =
                    (&marker_style, waypoint_view)
                {
                    crate::waypoints::draw_markers(
                        ui,
                        &self.font,
                        waypoint_view,
                        self.camera.eye(),
                        self.waypoints.list(server, world),
                        style,
                    );
                }
                let editor = self.mod_menu.is_open() && !self.mod_menu.shows_hud();
                self.hud.draw(
                    ui,
                    &info,
                    &self.world.inventory,
                    now,
                    self.mods.crosshair,
                    Some((&self.mods.config, editor)),
                );
                if !self.hud.hidden && !self.hud.debug && !editor {
                    let shown = HudFrame {
                        sample: self.mod_menu.shows_hud(),
                        ..frame
                    };
                    hud_mods::draw_all(
                        ui,
                        &self.mods.config,
                        |id| self.mods.active(id),
                        &shown,
                        &mut self.hud_layout,
                    );
                    hud_sampled = true;
                }
                if !self.hud.hidden && !self.hud.debug {
                    self.peakstone
                        .paint(ui, &self.font, &self.item_icons, &self.mods.config);
                    self.mod_menu.set_peakstone_areas(self.peakstone.areas());
                } else {
                    self.mod_menu.set_peakstone_areas(&[]);
                }
                if !self.hud.hidden
                    && self.hud.debug
                    && !editor
                    && self.mods.active(mako_mods::ACTION_BAR)
                {
                    hud_mods::draw_one(ui, mako_mods::ACTION_BAR, &self.mods.config, &frame);
                }
                self.containers.set_tooltip_scroll(self.mods.tooltip_scroll);
                self.containers.set_center_inventory(
                    self.mods.active(mako_mods::POTION_STATUS)
                        && self
                            .mods
                            .config
                            .flag(mako_mods::POTION_STATUS, "center_inventory"),
                );
                preview = self.containers.draw(
                    ui,
                    &self.font,
                    &self.world.inventory,
                    &self.item_icons,
                    &self.lang,
                    &self.world.effects,
                );
                self.screenshot_panel.draw(
                    ui,
                    &self.font,
                    self.mods.config.accent,
                    now,
                    !self.grabbed,
                );
                self.hud.draw_chat_overlay(ui, now);
            }
        } else {
            let accent = self
                .launcher_look
                .shown()
                .and_then(|look| look.accent)
                .unwrap_or(self.mods.config.accent);
            self.menu.draw(ui, &self.font, now, accent, &self.lang);
        }
        self.options_menu
            .draw(ui, &self.font, &self.game_options, self.sounds.volumes());
        let view = Viewport::new(
            width,
            height,
            scale_for(width, height, self.game_options.gui_scale),
        );
        let health_preview = self.mod_menu.draw(ui, view, &self.mods, &frame);
        if let Some(settings) = &self.options.benchmark {
            let gui_scale = scale_for(width, height, self.game_options.gui_scale);
            draw_quick_setup_overlay(ui, &self.font, settings, width as f32 / gui_scale);
        }
        if let Some(menu) = &self.waypoint_menu {
            let (server, world) = menu.scope();
            let list = self.waypoints.list(server, world);
            let player = &self.sim.player;
            let blink = (self.session_started_at.elapsed().as_millis() / 300).is_multiple_of(2);
            menu.draw(
                ui,
                &self.font,
                list,
                Some((player.x, player.y, player.z)),
                blink,
            );
        }
        if let Some(browser) = &self.pack_browser {
            browser.draw(ui, &self.font);
        } else if let Some(menu) = &self.pack_menu {
            menu.draw(ui, &self.font, &self.lang);
        }
        if let Some((_, prompt)) = &self.pack_prompt {
            prompt.draw(ui, &self.font, &self.lang);
        } else if self.pack_download.is_some() {
            PackPrompt::draw_downloading(ui, &self.font, &self.lang);
        }
        let legacy_menu = self.mod_menu.is_open()
            || self.options_menu.is_open()
            || self.hud.screen == Screen::Paused;
        let any_menu = legacy_menu
            || self.containers.is_open()
            || self.pack_menu.is_some()
            || !matches!(self.hud.screen, Screen::Playing | Screen::Chat(_));
        let backdrop = self
            .mods
            .visual
            .menu_backdrop(
                self.mods.config.hud_editor.blur,
                legacy_menu,
                self.mod_menu.is_open(),
                any_menu,
            )
            .filter(|_| {
                self.in_game && self.waiting_for_spawn.is_none() && self.icon_leave.is_none()
            });
        gfx.renderer.set_background_blur(backdrop.is_some());
        if let Some(look) = backdrop {
            gfx.renderer.set_background_look(look);
        }
        if self.frame_stats.is_some() || self.perf.is_some() {
            let spent = t_phase.elapsed();
            if let Some(s) = &mut self.frame_stats {
                s.phase(2, spent);
            }
            if let Some(p) = &mut self.perf {
                p.stage(2, spent);
            }
            t_phase = Instant::now();
        }
        let glass = self.in_game
            && self.waiting_for_spawn.is_none()
            && hud_mods::hud_ids()
                .any(|id| self.mods.active(id) && self.mods.config.flag(id, "blur"));
        gfx.renderer.set_region_blur(glass);
        let mut gui_models = std::mem::take(gfx.renderer.gui_entities_mut());
        let overlaid = self.pack_browser.is_some()
            || self.pack_menu.is_some()
            || self.pack_prompt.is_some()
            || self.pack_download.is_some()
            || self.waypoint_menu.is_some();
        let dolls = self.menu_dolls(hud_sampled && !overlaid);
        if let Some(preview) = health_preview {
            gui_models.clear();
            preview.draw(
                &mut gui_models,
                &self.font,
                &self.mods,
                &self.own_skin_look(),
                self.skins_loaded,
            );
        } else if self.mod_menu.locker_preview().is_some()
            || !self.mod_menu.floating_hats().is_empty()
        {
            gui_models.clear();
            if let Some(preview) = self.mod_menu.locker_preview() {
                let look = self.own_skin_look();
                let cape = self.cosmetic_cape(preview.cape()).or(look.cape);
                crate::model_cosmetics::wear(&mut gui_models, self.mod_menu.preview_hat(), 0);
                preview.draw(&mut gui_models, &look, cape, self.skins_loaded);
            }
            for floating in self.mod_menu.floating_hats() {
                if let Some(worn) = crate::model_cosmetics::worn(floating.item()) {
                    floating.draw(&mut gui_models, &worn);
                }
            }
        } else {
            let preview = preview.or_else(|| self.doll_preview().filter(|_| doll_shown));
            self.push_inventory_player(&mut gui_models, preview);
            if let Some((anchor, pose)) = self.containers.book() {
                gui_models.gui_book(anchor, ENCHANT_BOOK_SCALE, &pose);
            }
        }
        self.push_menu_dolls(&mut gui_models, &dolls);
        if self.hud.account_switch {
            let look = self.own_skin_look();
            self.hud
                .profile
                .set(&self.player_name, look.skin, look.model);
            self.menu.set_face(look.skin, look.model);
        }
        let uuids = self.menu.account_uuids();
        if !uuids.is_empty() {
            let faces = uuids
                .iter()
                .map(|uuid| {
                    let textures = self.skins.profile_of(uuid);
                    let look = self
                        .skins
                        .look(parse_uuid(uuid).unwrap_or(0), textures.as_ref());
                    (look.skin, look.model)
                })
                .collect();
            self.menu.set_account_faces(faces);
        }
        let own_face = self
            .hud
            .server_ui
            .tab_open()
            .then(|| self.net.as_ref().and_then(NetSession::uuid))
            .flatten()
            .map(|uuid| (uuid, self.own_skin_look().skin));
        let Some(gfx) = &mut self.gfx else { return };
        *gfx.renderer.gui_entities_mut() = gui_models;
        gfx.renderer.set_sky_preview(self.mod_menu.sky_preview());
        let skins = &self.skins;
        self.hud
            .server_ui
            .resolve_tab_faces(|url| skins.texture(Kind::Skin, url), own_face);
        self.skins.pump(&gfx.renderer);
        crate::cosmetics::pump_hd(&mut gfx.renderer);
        crate::model_cosmetics::pump(&gfx.renderer);
        self.update_skin_meshes();
        let Some(gfx) = &mut self.gfx else { return };
        let own_uuid = self.net.as_ref().and_then(NetSession::uuid);
        let allowed = self.mods.cosmetics_allowed();
        self.cosmetics_sync.play(Instant::now(), self.in_game);
        self.cosmetics_sync.tick(
            Instant::now(),
            crate::cosmetics::current(),
            own_uuid,
            self.world
                .players
                .iter()
                .filter(|_| allowed)
                .map(|player| player.uuid),
        );
        let badge_owner = own_uuid.or_else(|| {
            let session = self.options.session.as_ref();
            session.and_then(|s| parse_uuid(&s.uuid))
        });
        self.hud.server_ui.set_badges(
            (self.cosmetics_sync.badge_generation(), allowed, badge_owner),
            self.cosmetics_sync
                .mako_players(badge_owner)
                .filter(|_| allowed),
        );
        self.menu.pump_icons(&gfx.renderer);
        self.mod_menu.pump_icons(&gfx.renderer);
        self.tile_view
            .pump_banners(&self.item_icons.banners(), &gfx.renderer);
        #[cfg(feature = "frame-log")]
        let timed = self.frame_stats.is_some() || self.latency_log.is_some() || self.perf.is_some();
        #[cfg(not(feature = "frame-log"))]
        let timed = self.frame_stats.is_some() || self.perf.is_some();
        let before_render = if timed {
            t_phase.elapsed()
        } else {
            Duration::ZERO
        };
        #[cfg(feature = "frame-log")]
        let presented_before = gfx.renderer.presented_frames();
        let eye = render_camera.eye();
        gfx.renderer.set_eye_in_solid(mako_physics::is_opaque_cube(
            self.world
                .block(
                    mako_physics::floor_double(eye.x),
                    mako_physics::floor_double(eye.y),
                    mako_physics::floor_double(eye.z),
                )
                .id(),
        ));
        let rendered = gfx.renderer.render(&render_camera);
        let sent = timed.then(Instant::now);
        #[cfg(feature = "frame-log")]
        let mesh_pending = self.mesh_queue.len();
        let pump_started = Instant::now();
        self.chunk_updates = self.mesh_queue.pump(
            &self.world,
            gfx.renderer.world_mut(),
            self.camera.position,
            MESH_BUDGET,
        );
        let mesh_time = pump_started.elapsed();
        let pumped = sent.map_or(Duration::ZERO, |sent| sent.elapsed());
        if !rendered {
            return;
        }
        let timings = gfx.renderer.last_timings();
        self.session_stats.parts(crate::telemetry::FrameParts {
            acquire: timings.acquire,
            gpu_wait: timings.wait,
            tick: tick_time,
            mesh: mesh_time,
            render: timings.prepare + timings.encode,
        });
        if let Some(trace) = &mut self.turn_trace {
            let world = gfx.renderer.world();
            let stats = world.stats();
            if let Some(line) = trace.observe(crate::turn_trace::Sample {
                yaw: render_camera.yaw,
                pitch: render_camera.pitch,
                visible: stats.visible_sections,
                occluded: stats.occluded_sections,
                culled: stats.culled_sections,
                pending_meshes: self.mesh_queue.len(),
                gpu_culling: world.culls_on_gpu(),
            }) {
                log::info!("{line}");
            }
        }
        #[cfg(feature = "frame-log")]
        if let (Some(log), Some(sent)) = (&mut self.latency_log, sent) {
            if !log.has_header() {
                let info = gfx.renderer.adapter_info();
                log.set_header(format!(
                    "# adapter={} backend={:?} driver={} {} present_mode={:?} vsync={} fps_limit={:?}",
                    info.name,
                    info.backend,
                    info.driver,
                    info.driver_info,
                    gfx.renderer.present_mode(),
                    gfx.renderer.vsync(),
                    self.game_options.fps_limit(),
                ));
            }
            let done = log.frame(
                crate::latency::Stamps {
                    camera: camera_read,
                    sent,
                },
                self.in_game,
                gfx.renderer.presented_frames() != presented_before,
                gfx.renderer.last_timings(),
                mesh_pending,
            );
            if mesh_pending > 0 {
                log.pumped(pumped);
            }
            if done {
                log.write();
                event_loop.exit();
            }
        }
        #[cfg(feature = "frame-log")]
        let latency_log = &mut self.latency_log;
        let frame_stats = &mut self.frame_stats;
        if timed {
            gfx.renderer.take_presents(|shown| {
                if let Some(s) = frame_stats.as_mut() {
                    s.presented(shown.submitted, &shown.inputs);
                }
                #[cfg(feature = "frame-log")]
                if let Some(log) = latency_log.as_mut() {
                    log.presented(shown);
                }
            });
        }
        if let Some(p) = &mut self.perf {
            p.stage(3, before_render + pumped);
            let t = gfx.renderer.last_timings();
            p.stage(4, t.acquire);
            p.stage(5, t.prepare);
            p.stage(6, t.encode);
            p.stage(7, t.submit);
            p.stage(8, t.present);
            p.stage(9, t.wait);
            p.stage(12, t.finish);
            t_phase = Instant::now();
        }
        if let Some(s) = &mut self.frame_stats {
            s.phase(3, before_render + pumped);
            let t = gfx.renderer.last_timings();
            s.phase(4, t.acquire);
            s.phase(5, t.prepare);
            s.phase(6, t.encode);
            s.phase(7, t.submit);
            s.phase(8, t.present);
            s.phase(9, t.wait);
            s.phase(12, t.finish);
            if !s.recording() {
                gfx.renderer.reset_gpu_timings();
            }
            t_phase = Instant::now();
        }
        let aspect = {
            let (width, height) = gfx.renderer.size();
            width as f32 / height.max(1) as f32
        };
        if let Some(timer) = self.world_start.as_mut().filter(|timer| !timer.finished()) {
            let now = Instant::now();
            let at = (self.sim.player.x, self.sim.player.z);
            while let Some(radius) = timer.next_near() {
                let ready = self.sandbox.as_ref().is_some_and(|session| {
                    session.square_ready(&self.world, &self.mesh_queue, at, radius)
                });
                if !ready {
                    break;
                }
                timer.near_ready(now);
            }
            if timer.front_pending() && timer.front_due(now) {
                let look = crate::sandbox::Look::new(
                    f64::from(self.camera.position.x),
                    f64::from(self.camera.position.z),
                    self.camera.yaw,
                    ((self.camera.fov_y * 0.5).tan() * aspect).atan(),
                );
                let view = gfx.renderer.world();
                if self.sandbox.as_ref().is_some_and(|session| {
                    session.view_ready(&self.world, &self.mesh_queue, &look, |pos| view.sees(pos))
                }) {
                    timer.front_ready(now);
                }
            }
            if gfx.renderer.far_terrain_active() {
                let far = gfx.renderer.lod_stats();
                timer.far_frame(now, far.coverage, far.settled);
            }
            let ready =
                self.mesh_queue.is_empty() && self.sandbox.as_ref().is_none_or(Practice::settled);
            timer.frame(now, ready);
        }
        self.frames += 1;
        if self.frames == 1 {
            crate::startup::mark("first frame drawn");
            crate::telemetry::reached(crate::telemetry::Phase::FirstFrame);
        }
        self.fps_frames += 1;
        #[cfg(feature = "frame-log")]
        if let Some(log) = &mut self.frame_log {
            let chunks = self.net.as_ref().map_or(0, |n| n.stats().chunks_loaded);
            if log.frame(now, chunks, self.mesh_queue.is_empty()) {
                event_loop.exit();
            }
        }
        let elapsed = now.duration_since(self.fps_since);
        if elapsed >= Duration::from_secs(1) {
            let seconds = elapsed.as_secs_f32();
            let presented = gfx.renderer.presented_frames();
            let shown = presented.saturating_sub(self.fps_presented) as f32 / seconds;
            self.fps_presented = presented;
            self.fps_shown = shown.round() as u32;
            self.fps = (self.fps_frames as f32 / seconds).round() as u32;
            self.fps_frames = 0;
            gfx.window.set_title(&format!("{TITLE} - {} FPS", self.fps));
            self.fps_since = now;
        }
        if self.perf.is_some() {
            let count = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
            let options = &self.game_options;
            let context = crate::perfrec::Context {
                in_game: self.in_game,
                unfocused: self.window_activity.state().unfocused,
                gui_open: self.in_game && !self.grabbed,
                vsync: options.vsync,
                fullscreen: match (options.fullscreen, options.fullscreen_mode) {
                    (false, _) => 0,
                    (true, crate::game_options::FullscreenMode::Borderless) => 1,
                    (true, crate::game_options::FullscreenMode::Exclusive) => 2,
                },
                render_distance: if self.sandbox.is_some() {
                    options.singleplayer_view()
                } else {
                    options.render_distance
                },
                fps_limit: options.fps_limit().unwrap_or(0),
                entities: count(self.world.entities.len()),
                players: 0,
                chunks_loaded: count(self.net.as_ref().map_or(0, |n| n.stats().chunks_loaded)),
                mesh_pending: count(self.mesh_queue.len()),
                post: gfx.renderer.post_parts(),
            };
            let meshes = u32::try_from(self.chunk_updates).unwrap_or(u32::MAX);
            let packets = self.net.as_mut().map(|net| net.packets_mut());
            if let Some(p) = &mut self.perf {
                p.stage(10, t_phase.elapsed());
                gfx.renderer.drain_gpu_frames(|frame| p.gpu(frame));
                p.set_gpu_frame(gfx.renderer.gpu_frame());
                if p.end(Instant::now(), context, meshes, packets) {
                    let players = self
                        .world
                        .entities
                        .iter()
                        .filter(|(_, entity)| {
                            matches!(entity.kind, mako_world::EntityKind::Player { .. })
                        })
                        .count();
                    let draw_calls = gfx.renderer.world().stats().draw_calls;
                    p.set_slow(u32::try_from(players).unwrap_or(u32::MAX), draw_calls);
                }
            }
        }
        if let Some(s) = &mut self.frame_stats {
            s.phase(10, t_phase.elapsed());
            if s.end(Instant::now(), gfx.renderer.presented_frames()) {
                if !s.benchmark {
                    s.add_gpu(&gfx.renderer.gpu_timings());
                    event_loop.exit();
                } else if let Some(waited) = self.benchmark_shot_wait {
                    let shot = gfx.renderer.take_screenshot();
                    if shot.is_some() || waited >= BENCHMARK_SHOT_FRAMES {
                        s.add_gpu(&gfx.renderer.gpu_timings());
                        finish_benchmark(
                            self.options.benchmark.as_ref(),
                            s,
                            &gfx.renderer,
                            &gfx.window,
                            &self.game_options,
                            shot.as_ref(),
                            self.world_start
                                .as_ref()
                                .map(crate::world_start::WorldStart::report),
                        );
                        event_loop.exit();
                    } else {
                        self.benchmark_shot_wait = Some(waited + 1);
                    }
                } else {
                    gfx.renderer.request_screenshot();
                    self.benchmark_shot_wait = Some(0);
                }
            }
        }
        self.update_screenshot_panel(Instant::now());
        self.update_screenshot_actions();
        self.finish_screenshot(event_loop);
        if self.options.smoke && self.frames >= SMOKE_FRAMES {
            event_loop.exit();
        }
    }
}

impl ApplicationHandler for App {
    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(game) = self.hosted.take() {
            // Saves a 1.21.11 singleplayer world while its server shuts down.
            drop(game.detach());
        }
        self.close_world_save();
        self.wait_for_saves();
        self.cosmetics_sync.finish();
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gfx.is_some() || self.hosted.is_some() {
            return;
        }
        match self.create_gfx(event_loop) {
            Ok(gfx) => {
                self.gfx = Some(gfx);
                self.last_frame = Instant::now();
                self.last_logic = self.last_frame;
                self.fps_since = self.last_frame;
                if self.options.singleplayer {
                    self.enter_default_world();
                }
            }
            Err(error) if self.options.benchmark.is_some() => {
                self.fail_benchmark(event_loop, error);
            }
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if self.hosted.is_some() {
            self.window_activity.event(&event);
            if let WindowEvent::CursorMoved { position, .. } = event {
                self.hosted_cursor = Some((position.x, position.y));
            }
            let redraw = matches!(event, WindowEvent::RedrawRequested);
            if redraw {
                self.begin_hosted_frame();
            }
            if let Some(game) = &mut self.hosted {
                game.window_event(event_loop, window_id, event);
            }
            if redraw {
                self.end_hosted_frame();
            }
            self.after_hosted(event_loop);
            return;
        }
        self.window_activity.event(&event);
        if self.quick_setup() {
            match crate::benchmark::gate(&event) {
                crate::benchmark::Gate::Cancel => {
                    crate::telemetry::deliberate_exit();
                    std::process::exit(crate::benchmark::CANCEL_EXIT_CODE)
                }
                crate::benchmark::Gate::Drop => return,
                crate::benchmark::Gate::Pass => {}
            }
        }
        if let WindowEvent::ModifiersChanged(modifiers) = &event {
            self.sync_modifiers(modifiers.state());
        }
        if matches!(
            event,
            WindowEvent::Focused(false) | WindowEvent::CloseRequested
        ) {
            self.mod_menu.finish_edit(&self.mods);
        }
        if matches!(
            event,
            WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. }
        ) {
            self.mark_input(Instant::now());
        }
        if self.in_game {
            self.peakstone_input(&event);
            if !self.game_focused() {
                self.track_screen_key(&event);
            }
        }
        if self.global_key(&event) {
            return;
        }
        if self.pack_event(&event) {
            if self.pack_menu.is_none() && self.in_game && self.game_focused() {
                self.set_grab(true);
            }
            return;
        }
        if self.waypoint_event(&event) {
            return;
        }
        if self.options_menu.is_open() && self.options_event(&event) {
            return;
        }
        if self.mod_menu.is_open() && self.mod_menu_event(&event) {
            return;
        }
        if self.in_game && self.containers.is_open() && self.container_event(&event) {
            return;
        }
        if self.in_game && !self.grabbed && self.screenshot_panel_click(&event) {
            return;
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                self.pack_icons_dirty = true;
                if let Some(gfx) = &mut self.gfx {
                    gfx.renderer.resize(size.width, size.height);
                }
            }
            WindowEvent::ModifiersChanged(_) => {}
            WindowEvent::ThemeChanged(theme) => {
                self.system_dark = Some(theme == winit::window::Theme::Dark);
            }
            WindowEvent::Focused(false) => self.focus_lost(),
            // Back from the launcher: its theme may have changed.
            WindowEvent::Focused(true) if !self.in_game => self.launcher_look.reload(),
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(gfx) = &self.gfx {
                    let (width, height) = gfx.renderer.size();
                    let scale = f64::from(self.gui_scale(width, height));
                    let (x, y) = ((position.x / scale) as f32, (position.y / scale) as f32);
                    let size = (width as f32 / scale as f32, height as f32 / scale as f32);
                    self.hud.set_cursor(x, y);
                    self.screenshot_panel.set_cursor(x, y);
                    self.menu.set_cursor(x, y);
                    self.menu.drag_move(size);
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if !self.in_game || self.waiting_for_spawn.is_some() => {
                if let Some(gfx) = &mut self.gfx {
                    let size = gfx.renderer.ui_mut().size();
                    if self.menu.button_hovered(size) {
                        self.sounds.ui_click();
                    }
                    if self.menu.editing_world() {
                        self.wait_for_saves();
                    }
                    if let Some(event) = self.menu.click(size, &self.lang) {
                        self.menu_event(event, event_loop);
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } if !self.in_game || self.waiting_for_spawn.is_some() => self.menu.release(),
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => match &self.hud.screen {
                Screen::Paused
                | Screen::Achievements
                | Screen::Statistics
                | Screen::ConfirmLink(_)
                | Screen::Dead { .. }
                | Screen::Sign(_)
                | Screen::Book(_)
                | Screen::ConfirmDeathQuit
                | Screen::ConfirmAccountSwitch => {
                    if let Some(gfx) = &mut self.gfx {
                        let size = gfx.renderer.ui_mut().size();
                        if self.hud.button_hovered(size) {
                            self.sounds.ui_click();
                        }
                        if let Some(action) = self.hud.click(size) {
                            self.menu_action(action, event_loop);
                        } else if self.hud.screen == Screen::Achievements {
                            self.hud.press_achievement_map(size);
                        }
                    }
                }
                Screen::Chat(_) => {
                    if let Some(gfx) = &mut self.gfx {
                        let height = gfx.renderer.ui_mut().size().1;
                        if let Some(click) = self.hud.chat_click(height) {
                            self.chat_clicked(&click);
                        }
                    }
                }
                Screen::Playing if !self.grabbed => self.set_grab(true),
                Screen::Playing => self.gameplay_left_press(),
            },
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } if self.hud.screen == Screen::Achievements => {
                self.hud.achievements.release();
            }
            WindowEvent::MouseInput { state, button, .. } if self.in_game => {
                let pressed = state == ElementState::Pressed;
                if pressed && (!self.grabbed || self.hud.screen != Screen::Playing) {
                    return;
                }
                self.playing_bind(LookTrigger::Mouse(button), pressed, false, false);
            }
            WindowEvent::KeyboardInput { event, .. }
                if !self.in_game || self.waiting_for_spawn.is_some() =>
            {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return;
                };
                if event.state == ElementState::Pressed && self.menu.editing_world() {
                    self.wait_for_saves();
                }
                if event.state == ElementState::Pressed
                    && self
                        .menu
                        .edit(code, self.ctrl, self.shift, &mut self.clipboard)
                {
                    return;
                }
                if event.state == ElementState::Pressed
                    && let Some(menu_event) =
                        self.menu
                            .key(code, event.text.as_deref(), self.shift, &self.lang)
                {
                    self.menu_event(menu_event, event_loop);
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return;
                };
                let pressed = event.state == ElementState::Pressed;
                if code == KeyCode::F3 {
                    self.f3_held = pressed;
                }
                match self.hud.screen.clone() {
                    Screen::Chat(line) => {
                        if !pressed {
                            return;
                        }
                        if code != KeyCode::Tab {
                            self.tab_completion.reset();
                        }
                        match code {
                            KeyCode::Escape => self.open_screen(Screen::Playing),
                            KeyCode::Enter | KeyCode::NumpadEnter => {
                                let text = line.text();
                                if let Some(text) = outgoing_chat(&text) {
                                    self.chat_history.push(text);
                                    self.send_typed_chat(text);
                                }
                                self.open_screen(Screen::Playing);
                            }
                            KeyCode::Tab => self.tab_complete_chat(line),
                            KeyCode::ArrowUp | KeyCode::ArrowDown => {
                                let recalled = if code == KeyCode::ArrowUp {
                                    self.chat_history.older(&line.text())
                                } else {
                                    self.chat_history.newer()
                                };
                                if let Some(text) = recalled {
                                    self.hud.screen = Screen::chat(text);
                                }
                            }
                            KeyCode::PageUp => self.hud.page_chat(true),
                            KeyCode::PageDown => self.hud.page_chat(false),
                            _ if self.hud.edit_chat(
                                code,
                                self.ctrl,
                                self.shift,
                                &mut self.clipboard,
                            ) => {}
                            _ => {
                                if let Some(typed) = &event.text {
                                    self.hud.type_text(typed);
                                }
                            }
                        }
                    }
                    Screen::Book(_) => {
                        if !pressed {
                            return;
                        }
                        match code {
                            KeyCode::Escape => self.open_screen(Screen::Playing),
                            KeyCode::Enter | KeyCode::NumpadEnter => {
                                if let Some(packet) = self.hud.book_enter() {
                                    self.close_book(packet);
                                }
                            }
                            KeyCode::Backspace => self.hud.backspace(),
                            _ => {
                                if let Some(typed) = &event.text {
                                    self.hud.type_text(typed);
                                }
                            }
                        }
                    }
                    Screen::Sign(_) => {
                        if !pressed {
                            return;
                        }
                        match code {
                            KeyCode::Escape => self.close_sign_editor(),
                            KeyCode::ArrowUp => self.hud.sign_line_up(),
                            KeyCode::ArrowDown | KeyCode::Enter | KeyCode::NumpadEnter => {
                                self.hud.sign_line_down();
                            }
                            KeyCode::Backspace => self.hud.backspace(),
                            _ => {
                                if let Some(typed) = &event.text {
                                    self.hud.type_text(typed);
                                }
                            }
                        }
                    }
                    Screen::Achievements | Screen::Statistics | Screen::ConfirmAccountSwitch => {
                        if pressed && code == KeyCode::Escape && !event.repeat {
                            self.open_screen(Screen::Paused);
                        }
                    }
                    Screen::Paused | Screen::ConfirmLink(_) | Screen::ConfirmDeathQuit => {
                        if pressed && code == KeyCode::Escape && !event.repeat {
                            self.open_screen(Screen::Playing);
                        }
                    }
                    Screen::Dead { .. } => {}
                    Screen::Playing => {
                        let first = pressed && !event.repeat;
                        match code {
                            KeyCode::Escape if first => {
                                self.open_screen(Screen::Paused);
                                return;
                            }
                            KeyCode::F1 if first => {
                                self.hud.hidden = !self.hud.hidden;
                                return;
                            }
                            KeyCode::F3 if first => {
                                self.hud.debug = !self.hud.debug;
                                // As in 1.8.9: holding Alt while opening F3 adds the frame-time graph.
                                self.hud.lagometer = self.hud.debug && self.alt;
                                return;
                            }
                            // KDE takes Alt+F3 for its window menu, so F3 held + Alt works too.
                            KeyCode::AltLeft | KeyCode::AltRight if first && self.f3_held => {
                                self.hud.debug = true;
                                self.hud.lagometer = !self.hud.lagometer;
                                return;
                            }
                            KeyCode::KeyB if first && self.f3_held => {
                                self.hitboxes = !self.hitboxes;
                                return;
                            }
                            KeyCode::KeyG if first && self.f3_held => {
                                self.chunk_borders = !self.chunk_borders;
                                return;
                            }
                            KeyCode::KeyH if first && self.f3_held => {
                                self.toggle_advanced_tooltips();
                                return;
                            }
                            KeyCode::ShiftRight if first => {
                                self.open_mod_menu();
                                return;
                            }
                            _ => {}
                        }
                        if self.playing_bind(
                            LookTrigger::Key(code),
                            pressed,
                            event.repeat,
                            is_synthetic,
                        ) || !first
                        {
                            return;
                        }
                        match code {
                            KeyCode::Enter if self.in_game => {
                                self.open_screen(Screen::chat(""));
                            }
                            KeyCode::KeyF => self.toggle_free_fly(),
                            _ => {}
                        }
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. }
                if matches!(self.hud.screen, Screen::Achievements | Screen::Statistics) =>
            {
                let notches = wheel_notches(delta).clamp(-1, 1);
                if notches != 0 {
                    if self.hud.screen == Screen::Achievements {
                        self.hud.achievements.zoom(notches);
                    } else if let Some(gfx) = &mut self.gfx {
                        self.hud.stats.scroll(gfx.renderer.ui_mut().size(), notches);
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } if !self.in_game => {
                if let Some(gfx) = &mut self.gfx {
                    let size = gfx.renderer.ui_mut().size();
                    self.menu.wheel(wheel_notches(delta), size);
                }
            }
            WindowEvent::MouseWheel { delta, .. }
                if self.in_game && matches!(self.hud.screen, Screen::Chat(_)) =>
            {
                let notches = wheel_notches(delta);
                if notches != 0 {
                    self.hud.scroll_chat(notches, self.shift);
                }
            }
            WindowEvent::MouseWheel { delta, .. }
                if self.in_game && self.hud.screen == Screen::Playing =>
            {
                self.scroll_playing(delta);
            }
            WindowEvent::RedrawRequested => self.redraw(event_loop),
            _ => {}
        }
    }

    fn device_event(&mut self, event_loop: &ActiveEventLoop, device: DeviceId, event: DeviceEvent) {
        if let Some(game) = &mut self.hosted {
            game.device_event(event_loop, device, event);
            return;
        }
        if let DeviceEvent::MouseMotion { delta } = event
            && self.grabbed
            && self.in_game
        {
            self.mark_input_now();
            self.mouse_motion(delta);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(game) = &mut self.hosted {
            game.about_to_wait(event_loop);
            self.after_hosted(event_loop);
            return;
        }
        self.poll_modern();
        // Here and not in `redraw`, which stops while a minimized window draws nothing.
        crate::telemetry::heartbeat(self.activity());
        if self.options.smoke {
            self.redraw(event_loop);
            return;
        }
        let Some(gfx) = &self.gfx else {
            return;
        };
        #[cfg(feature = "frame-log")]
        let limit = self
            .frame_log
            .is_none()
            .then(|| self.game_options.fps_limit())
            .flatten();
        #[cfg(not(feature = "frame-log"))]
        let limit = self.game_options.fps_limit();
        let limit = match &self.frame_stats {
            Some(stats) if stats.benchmark => None,
            Some(stats) => stats.fps_limit.or(limit),
            None => limit,
        };
        let menu = (!self.in_game || self.mod_menu.is_open()) && self.frame_stats.is_none();
        let limit = effective_limit(limit, menu, self.window_activity.state().unfocused);
        let now = Instant::now();
        if self.background_pacing_allowed() && self.window_activity.minimized_check_due(now) {
            self.window_activity
                .set_minimized(gfx.window.is_minimized());
        }
        let limit = match self.background_pacing_allowed() {
            true => pacing(
                limit,
                self.game_options.inactivity_fps,
                self.window_activity.state(),
            ),
            false => Pacing::Foreground(limit),
        };
        let limit = match limit {
            Pacing::Foreground(limit) => limit,
            Pacing::Background { frames, logic } => {
                self.background_frame(event_loop, now, frames, logic);
                return;
            }
        };
        self.skip_logic = false;
        if std::mem::take(&mut self.background) {
            self.limiter.reset();
            self.logic_limiter.reset();
        }
        match self.limiter.wait_until(now, limit) {
            Some(wake) => match wake.checked_sub(LIMITER_SPIN).filter(|&at| at > now) {
                Some(at) => event_loop.set_control_flow(ControlFlow::WaitUntil(at)),
                None => event_loop.set_control_flow(ControlFlow::Poll),
            },
            None => {
                event_loop.set_control_flow(ControlFlow::Poll);
                if limit.is_none()
                    && self
                        .gfx
                        .as_mut()
                        .and_then(|gfx| gfx.renderer.present_hold(now))
                        .is_some()
                {
                    return;
                }
                if DRAW_IN_ABOUT_TO_WAIT {
                    self.redraw(event_loop);
                } else if let Some(gfx) = &self.gfx {
                    gfx.window.request_redraw();
                }
            }
        }
    }
}

fn benchmark_start(terrain: &Terrain, view: crate::benchmark::View) -> [f64; 3] {
    let (x, z) = (view.x.floor() as i32, view.z.floor() as i32);
    let column = terrain.chunk(x.div_euclid(16), z.div_euclid(16));
    let top = (0..256)
        .rev()
        .find(|&y| column.get(x, y, z) != 0)
        .unwrap_or(64);
    [view.x, f64::from(top) + 1.0 + view.lift, view.z]
}

fn finish_benchmark(
    settings: Option<&crate::benchmark::Settings>,
    stats: &crate::framestats::FrameStats,
    renderer: &Renderer,
    window: &Window,
    options: &GameOptions,
    shot: Option<&mako_render::Screenshot>,
    start: Option<crate::world_start::Report>,
) {
    let (Some(settings), Some(summary)) = (settings, stats.summary()) else {
        println!("the benchmark recorded no frames");
        return;
    };
    let run = crate::benchmark::Run {
        settings,
        adapter: renderer.adapter_info(),
        present_mode: renderer.present_mode(),
        size: renderer.size(),
        fullscreen: window.fullscreen().is_some(),
        refresh_millihertz: refresh_millihertz(window),
        render_distance: options.singleplayer_view(),
        far_distance: options.far_distance,
        far_detail: options.far_detail,
        fancy_graphics: options.fancy_graphics,
        smooth_lighting: options.smooth_lighting,
        summary,
        world: renderer.world().stats(),
        far: renderer.lod_stats(),
        start,
    };
    let path = match crate::benchmark::save(&run, shot) {
        Ok(path) => Some(path),
        Err(error) => {
            log::warn!("{error:#}");
            None
        }
    };
    crate::benchmark::print(&run, path.as_deref());
    crate::benchmark::upload(&run);
}

fn clear_weather(weather: &mut WeatherState) {
    weather.apply_game_state(2, 0.0);
    weather.apply_game_state(7, 0.0);
    weather.apply_game_state(8, 0.0);
}

fn change_dimension(
    current: &mut Dimension,
    next: Dimension,
    weather: &mut WeatherState,
    rain_cache: &mut RainCache,
) -> bool {
    let changed = *current != next;
    *current = next;
    if changed {
        weather.clear();
        rain_cache.clear();
    }
    changed
}

fn music_context(
    in_game: bool,
    gamemode: u8,
    dimension: Dimension,
    boss: bool,
    credits: bool,
) -> MusicContext {
    if !in_game {
        return MusicContext::Menu;
    }
    if credits {
        return MusicContext::Credits;
    }
    match dimension {
        Dimension::Nether => MusicContext::Nether,
        Dimension::End if boss => MusicContext::EndBoss,
        Dimension::End => MusicContext::End,
        Dimension::Overworld if gamemode == 1 => MusicContext::Creative,
        Dimension::Overworld => MusicContext::Game,
    }
}

fn refresh_millihertz(window: &Window) -> Option<u32> {
    window
        .current_monitor()
        .or_else(|| window.available_monitors().next())
        .and_then(|monitor| monitor.refresh_rate_millihertz())
}

pub fn collect_cracks(
    world: &World,
    own: Option<([i32; 3], u8)>,
    out: &mut Vec<Crack>,
    scratch: &mut Vec<Aabb>,
) {
    out.clear();
    for (block, stage) in own.into_iter().chain(world.breaks.iter()) {
        if let Some(b) = outline_box(world, block, scratch) {
            out.push(Crack {
                block,
                min: Vec3::new(b.min_x as f32, b.min_y as f32, b.min_z as f32),
                max: Vec3::new(b.max_x as f32, b.max_y as f32, b.max_z as f32),
                stage,
                model: crack_model(world, block),
            });
        }
    }
}

fn crack_model(world: &World, block: [i32; 3]) -> Option<mako_render::block_models::Model> {
    let set = mako_render::block_models::installed()?;
    let [x, y, z] = block;
    let state = world.block(x, y, z);
    let model = set.resolve(
        state,
        block,
        |dx, dy, dz| world.block(x + dx, y + dy, z + dz),
        || match world.tiles.get(block).map(|tile| &tile.data) {
            Some(mako_world::TileData::FlowerPot { contents }) => *contents,
            _ => 0,
        },
    )?;
    (!set.quads(model).is_empty()).then_some(*model)
}

const SLIME_SIZE_META: usize = 16;
const SHADOW_MIN_LIGHT: u8 = 4;

#[derive(Clone, Copy)]
struct ShadowLight {
    sky: bool,
    ambient: f32,
}

/// What OptiFine shader packs are told about the player.
fn shader_player(world: &World, eye: DVec3, hide_gui: bool) -> mako_render::ShaderPlayer {
    let [x, y, z] = eye.floor().as_ivec3().to_array();
    let (sky, block) = world.entity_light(x, y, z);
    let item = world.inventory.held().map(|stack| stack.item);
    // Only the first 256 item ids are blocks; a block without a light level gives none.
    let held = item.filter(|item| *item < 256);
    let held_light = held.map_or(0, |item| {
        mako_world::light::light_tables().emission(mako_world::BlockState::new(item, 0))
    });
    mako_render::ShaderPlayer {
        held_item: item.map_or(-1, i32::from),
        held_light,
        eye_light: [block, sky],
        biome: world.biome_at(x, z),
        hide_gui,
    }
}

/// Adds the shadow of something standing at `exact`, relative to the
/// shadows' origin, darker where the ground is lit and absent in the dark.
fn push_shadow(
    shadows: &mut Shadows,
    world: &World,
    light: ShadowLight,
    exact: DVec3,
    radius: f32,
    strength: f32,
) {
    let origin = shadows.origin();
    let Some(ground_y) = shadow_ground(world, exact.as_vec3()) else {
        return;
    };
    let (sky, block) = world.entity_light(
        exact.x.floor() as i32,
        ground_y as i32,
        exact.z.floor() as i32,
    );
    let Some(lit) = shadow_lighting((sky, block), light) else {
        return;
    };
    let ground_y = ground_y - origin.y as f32;
    shadows.push(rel(exact, origin), ground_y, radius, strength * lit);
}

fn shadow_lighting((sky, block): (u8, u8), light: ShadowLight) -> Option<f32> {
    let level = if light.sky { sky.max(block) } else { block };
    (level >= SHADOW_MIN_LIGHT)
        .then(|| mako_render::daylight::light_brightness(level, light.ambient))
}

fn shadow_ground(world: &World, position: Vec3) -> Option<f32> {
    let x = position.x.floor() as i32;
    let z = position.z.floor() as i32;
    let y = position.y.floor() as i32;
    for dy in 0..=2 {
        let block_y = y - dy;
        let def = block_def(world.block(x, block_y, z).id());
        if def.kind == RenderKind::Solid && def.occludes {
            return Some((block_y + 1) as f32);
        }
    }
    None
}

#[cfg(test)]
mod music_tests {
    use super::*;

    #[test]
    fn music_follows_the_dimension_before_the_game_mode() {
        assert_eq!(
            music_context(false, 0, Dimension::Nether, false, false),
            MusicContext::Menu
        );
        assert_eq!(
            music_context(true, 0, Dimension::Overworld, false, false),
            MusicContext::Game
        );
        assert_eq!(
            music_context(true, 1, Dimension::Overworld, false, false),
            MusicContext::Creative
        );
        assert_eq!(
            music_context(true, 1, Dimension::Nether, false, false),
            MusicContext::Nether
        );
        assert_eq!(
            music_context(true, 0, Dimension::End, false, false),
            MusicContext::End
        );
        assert_eq!(
            music_context(true, 0, Dimension::End, true, false),
            MusicContext::EndBoss
        );
        assert_eq!(
            music_context(true, 0, Dimension::Overworld, true, true),
            MusicContext::Credits
        );
        assert_eq!(
            music_context(false, 0, Dimension::End, true, true),
            MusicContext::Menu
        );
    }

    #[test]
    fn clearing_the_weather_ends_the_rain_at_once() {
        let mut weather = WeatherState::default();
        weather.apply_game_state(1, 0.0);
        weather.apply_game_state(7, 1.0);
        weather.apply_game_state(8, 1.0);
        clear_weather(&mut weather);
        assert_eq!(weather.view().rain, 0.0);
        assert_eq!(weather.view().thunder, 0.0);
        weather.advance(0.5);
        assert_eq!(weather.view().rain, 0.0);
    }

    #[test]
    fn a_dimension_change_clears_weather_and_rain() {
        let mut weather = WeatherState::default();
        weather.set_raining(true);
        weather.set_thunder_strength(1.0);
        let mut rain = RainCache::default();
        let mut current = Dimension::Overworld;
        assert!(!change_dimension(
            &mut current,
            Dimension::Overworld,
            &mut weather,
            &mut rain
        ));
        assert!(!weather.view().is_calm());
        assert!(change_dimension(
            &mut current,
            Dimension::Nether,
            &mut weather,
            &mut rain
        ));
        assert_eq!(current, Dimension::Nether);
        assert!(weather.view().is_calm());
    }
}

fn object_label_height(entity: &Entity) -> Option<f32> {
    match entity.kind {
        EntityKind::Object {
            kind: OBJECT_ARMOR_STAND,
            ..
        } => {
            let flags = entity.meta_int(STAND_FLAGS_META);
            let full = object_size(OBJECT_ARMOR_STAND).map_or(STAND_HEIGHT, |size| size.height);
            Some(if flags & STAND_MARKER != 0 {
                0.0
            } else if flags & STAND_SMALL != 0 {
                full * 0.5
            } else {
                full
            })
        }
        EntityKind::Object {
            kind: OBJECT_ITEM_FRAME,
            ..
        }
        | EntityKind::Painting { .. }
        | EntityKind::Player { .. }
        | EntityKind::Mob { .. } => None,
        EntityKind::Object { kind, .. } => {
            Some(object_size(kind).map_or(OBJECT_LABEL_HEIGHT, |size| size.height))
        }
        EntityKind::XpOrb { .. } => Some(XP_ORB_HEIGHT),
    }
}

fn resting_floor(pos: Vec3, block: impl Fn(i32, i32, i32) -> BlockState) -> Vec3 {
    let (x, y, z) = (
        pos.x.floor() as i32,
        pos.y.floor() as i32,
        pos.z.floor() as i32,
    );
    if block(x, y, z).id() == BLOCK_SOUL_SAND {
        Vec3::new(pos.x, (y + 1) as f32, pos.z)
    } else {
        pos
    }
}

fn outgoing_chat(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::SPAWN;
    use mako_mods::{ModConfig, SettingValue};
    use mako_render::first_person::hand_projection;
    use mako_world::Entities;

    #[test]
    fn only_a_swing_of_our_own_arm_is_echoed() {
        assert!(is_own_swing(5, EntityEvent::Swing, Some(5)));
        assert!(!is_own_swing(6, EntityEvent::Swing, Some(5)));
        assert!(!is_own_swing(5, EntityEvent::Hurt, Some(5)));
        assert!(!is_own_swing(5, EntityEvent::Swing, None));
    }

    /// Server packets of StrafePvP's join check, byte for byte from two packet recordings of
    /// 2026-12-13 (15:56 failed, 16:19 passed): join, the two teleports, the iron trapdoor platform
    /// at y 204 of the failed run, held item -1 then 2, a swing of our own arm, then a boat at
    /// y 3000 with the var int id 0xca7884ca (negative as an i32) and Attach Entity seating us.
    const STRAFE_JOIN: &[&str] = &[
        "08402000000000000040a77000000000004020000000000000000000000000000000",
        "084020000000000000c0a5d00000000000402000000000000000000000c2b4000002",
        "21000000000000000001000100",
        "2200000000000000004044ccf01445ccf01446ccf01447ccf01448ccf01449ccf0144accf0144bccf01454ccf01455ccf01456ccf01457ccf01458ccf01459ccf0145accf0145bccf01464ccf01465ccf01466ccf01467ccf01468ccf01469ccf0146accf0146bccf01474ccf01475ccf01476ccf01477ccf01478ccf01479ccf0147accf0147bccf01484ccf01485ccf01486ccf01487ccf01488ccf01489ccf0148accf0148bccf01494ccf01495ccf01496ccf01497ccf01498ccf01499ccf0149accf0149bccf014a4ccf014a5ccf014a6ccf014a7ccf014a8ccf014a9ccf014aaccf014abccf014b4ccf014b5ccf014b6ccf014b7ccf014b8ccf014b9ccf014baccf014bbccf014",
        "09ff",
        "0902",
        "0be0ccf1a00e00",
        "0eca89e2d30c01000001000001770000000100000000000000",
        "1be41c6660ca7884ca00",
    ];
    /// The passing run then removed the boat, seated us on a minecart (type 10) with the same id
    /// at y 2984, and removed that too.
    const STRAFE_REMOUNT: &[&str] = &[
        "1301ca89e2d30c",
        "0eca89e2d30c0a000001000001750000000100000000000000",
        "1be41c6660ca7884ca00",
    ];
    const STRAFE_PLAYER: i32 = 0xe41c_6660_u32 as i32;
    const STRAFE_VEHICLE: i32 = 0xca78_84ca_u32 as i32;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    /// Polls until the packets sent so far have reached `world`, returning the vehicle the last
    /// Attach Entity named (resolved the way the app resolves it).
    fn poll_until(
        net: &mut crate::net::NetSession,
        world: &mut mako_world::World,
        done: impl Fn(&mako_world::World, Option<Option<i32>>) -> bool,
    ) -> Option<Option<i32>> {
        let start = std::time::Instant::now();
        let mut vehicle = None;
        while !done(world, vehicle) {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "packets never arrived"
            );
            std::thread::sleep(Duration::from_millis(1));
            if let Some(id) = net.poll(world).unwrap().vehicle {
                vehicle = Some(attached_vehicle(id));
            }
        }
        vehicle
    }

    #[test]
    fn strafe_join_check_seats_us_on_its_boat_through_the_real_packet_path() {
        let (mut net, mut server) = crate::net::tests::Server::connect(STRAFE_PLAYER);
        let mut world = mako_world::World::new();
        for packet in STRAFE_JOIN {
            server.send_raw(&hex(packet));
        }
        let vehicle = poll_until(&mut net, &mut world, |_, v| v.is_some()).unwrap();
        // Before the fix every negative id meant "get off", so this was None and we never rode.
        assert_eq!(vehicle, Some(STRAFE_VEHICLE));
        // Held Item -1 is ignored and 2 selects slot 2 (`jc_held_slot_minus_one_*`).
        assert_eq!(world.inventory.selected(), 2);
        let mount = mount_of(&world.entities, STRAFE_VEHICLE).expect("the boat is in the world");
        assert!(mount.boat);
        let boat = world.entities.get(STRAFE_VEHICLE).unwrap();
        assert_eq!(boat.pos.to_blocks(), (8.0, 3000.0, 8.0));

        server.send_raw(&hex(STRAFE_REMOUNT[0]));
        poll_until(&mut net, &mut world, |w, _| {
            w.entities.get(STRAFE_VEHICLE).is_none()
        });
        assert!(mount_of(&world.entities, STRAFE_VEHICLE).is_none());
        for packet in &STRAFE_REMOUNT[1..] {
            server.send_raw(&hex(packet));
        }
        let vehicle = poll_until(&mut net, &mut world, |_, v| v.is_some()).unwrap();
        assert_eq!(vehicle, Some(STRAFE_VEHICLE));
        let mount =
            mount_of(&world.entities, STRAFE_VEHICLE).expect("the minecart is in the world");
        assert!(!mount.boat);
        assert_eq!(attached_vehicle(-1), None);
    }

    #[test]
    fn leaving_a_vehicle_stands_the_rider_on_top_of_it_but_not_a_dropped_item() {
        let mut entities = mako_world::Entities::default();
        let pos = mako_world::FixedPos {
            x: 3 * 32,
            y: 244,
            z: 3 * 32,
        };
        let boat = mako_world::EntityKind::Object { kind: 1, data: 0 };
        entities.spawn(7, mako_world::Entity::new(boat, pos, 0, 0));
        let top = vehicle_top(&entities, 7).unwrap();
        assert!(top[1] > 7.625);
        // AstralMC's join check rides the player on a dropped item: he stays at the seat.
        let item = mako_world::EntityKind::Object { kind: 2, data: 1 };
        entities.spawn(9, mako_world::Entity::new(item, pos, 0, 0));
        assert_eq!(vehicle_top(&entities, 9), None);
        assert_eq!(vehicle_top(&entities, 8), None);
    }

    /// The server packets of AstralMC's join check at 2965 ms to 4103 ms of the recording
    /// (`astralmc.cc-25565-2026-12-18_12.49.34.makorec`): a dropped item (type 2, data 1,
    /// velocity -496 1600 99) at 3 5 3, the player (entity id -100) seated on it, the item moved
    /// 3.125 up, later 0.5 down, then Attach Entity -1.
    const ASTRAL_RIDE: &[&str] = &[
        "0ea18d060200000060000000a000000060005600000001fe1006400063",
        "1ca18d06aa01040100000004000300820021012c00007f",
        "189cffffff0f000000600000006000000060560000",
        "1bffffff9c000186a100",
        "15a18d0600640000",
    ];
    const ASTRAL_UP: &str = "15a18d0600f00000";
    const ASTRAL_DISMOUNT: &str = "1bffffff9cffffffff00";
    const ASTRAL_ITEM: i32 = 100_001;

    /// Replays that ride through the real packet path, the item simulation and the player
    /// simulation, ticking the way the real 1.8.9 client did on the same packets: 11 ticks until
    /// the item moves down, 9 after, then the dismount. The real client sent PosLook 2.5873
    /// 4.0091 3.0824 (yaw 120.9375), then Flying onGround at y 4.0, from the same packets.
    #[test]
    fn astral_join_check_rides_the_flying_item_and_dismounts_where_the_real_client_does() {
        use mako_physics::{Input, MovePacket};
        let (mut net, mut server) = crate::net::tests::Server::connect(-100);
        let mut world = mako_world::World::new();
        world.insert_column(
            mako_world::ColumnPos { x: 0, z: 0 },
            mako_world::Column::empty(),
        );
        for x in 0..16 {
            for z in 0..16 {
                world.set_block(x, 3, z, mako_world::BlockState::new(2, 0));
                world.set_block(x, 4, z, mako_world::BlockState::new(78, 2));
            }
        }
        // The join packets' fall first: it must stay what it was (8.9216 ... 4.2500).
        let mut sim = Sim::new();
        sim.spawn(8.0, 9.0, 8.0, 0.0, 0.0);
        let mut fall = Vec::new();
        // The first tick sends the join position (9.0) like the real client's first packet.
        for _ in 0..12 {
            sim.advance(&mut world, TICK_SECONDS as f32, &Input::default(), |_| {
                Ok(())
            })
            .unwrap();
            fall.push((sim.player.y * 1e4).round() / 1e4);
        }
        assert_eq!(
            fall,
            [
                9.0, 8.9216, 8.7664, 8.5358, 8.2315, 7.8549, 7.4074, 6.8904, 6.3054, 5.6537,
                4.9367, 4.25
            ]
        );
        assert!(sim.player.on_ground);

        for packet in ASTRAL_RIDE {
            server.send_raw(&hex(packet));
        }
        let vehicle = poll_until(&mut net, &mut world, |w, v| {
            v.is_some()
                && w.entities
                    .get(ASTRAL_ITEM)
                    .is_some_and(|e| e.pos.to_blocks().1 > 8.0)
        });
        assert_eq!(vehicle, Some(Some(ASTRAL_ITEM)));
        sim.ride = mount_of(&world.entities, ASTRAL_ITEM);
        sim.spawn(3.0, 3.0, 3.0, 0.0, 0.0);
        // The recording's look while riding (the rider turns; vanilla reports it only after).
        sim.player.yaw = 120.9375;
        let mut projectiles = Projectiles::default();
        let tick = |sim: &mut Sim, world: &mut mako_world::World, projectiles: &mut Projectiles| {
            projectiles.sync(&world.entities);
            projectiles.advance(TICK_SECONDS as f32, world, None, None);
            sim.ride_anchor = projectiles.dropped_position(ASTRAL_ITEM);
            let mut packet = None;
            sim.advance(world, TICK_SECONDS as f32, &Input::default(), |phase| {
                if let crate::sim::Phase::After(output, _, _) = phase {
                    packet = Some(output.packet);
                }
                Ok(())
            })
            .unwrap();
            packet
        };
        for _ in 0..11 {
            tick(&mut sim, &mut world, &mut projectiles);
        }
        server.send_raw(&hex(ASTRAL_UP));
        poll_until(&mut net, &mut world, |w, _| {
            w.entities
                .get(ASTRAL_ITEM)
                .is_some_and(|e| e.pos.to_blocks().1 < 8.0)
        });
        for _ in 0..9 {
            let packet = tick(&mut sim, &mut world, &mut projectiles);
            assert!(matches!(packet, Some(MovePacket::Look { .. })));
        }
        server.send_raw(&hex(ASTRAL_DISMOUNT));
        let vehicle = poll_until(&mut net, &mut world, |_, v| v.is_some()).unwrap();
        assert_eq!(vehicle, None);
        // The app's dismount: the rider stays at the seat of a dropped item.
        assert_eq!(vehicle_top(&world.entities, ASTRAL_ITEM), None);
        sim.ride = None;
        sim.ride_anchor = None;
        let first = tick(&mut sim, &mut world, &mut projectiles);
        let Some(MovePacket::PositionLook {
            x,
            y,
            z,
            yaw,
            on_ground,
            ..
        }) = first
        else {
            panic!("the first tick after the dismount sends a position and look: {first:?}");
        };
        assert!((x - 2.5873).abs() < 5e-4, "x {x}");
        assert!((y - 4.0091).abs() < 5e-4, "y {y}");
        assert!((z - 3.0824).abs() < 5e-4, "z {z}");
        assert_eq!(yaw, 120.9375);
        assert!(!on_ground);
        // Then it stands on the grass under the snow layer: Flying onGround, y 4.0.
        let packet = tick(&mut sim, &mut world, &mut projectiles);
        assert_eq!(packet, Some(MovePacket::Ground { on_ground: true }));
        assert!((sim.player.y - 4.0).abs() < 5e-4, "y {}", sim.player.y);
    }

    #[test]
    fn chat_is_trimmed_and_blank_chat_is_not_sent() {
        assert_eq!(outgoing_chat("  hello there \t"), Some("hello there"));
        assert_eq!(outgoing_chat("   "), None);
        assert_eq!(outgoing_chat(""), None);
        assert_eq!(outgoing_chat("/msg a b"), Some("/msg a b"));
    }

    #[test]
    fn resting_items_sit_on_the_visible_top_of_soul_sand() {
        let soul_sand = |_: i32, y: i32, _: i32| {
            if y == 4 {
                BlockState::new(BLOCK_SOUL_SAND, 0)
            } else {
                BlockState::AIR
            }
        };
        let on_soul_sand = resting_floor(Vec3::new(0.5, 4.875, 0.5), soul_sand);
        assert_eq!(on_soul_sand, Vec3::new(0.5, 5.0, 0.5));
        let stone = |_: i32, _: i32, _: i32| BlockState::new(1, 0);
        let on_stone = resting_floor(Vec3::new(0.5, 5.0, 0.5), stone);
        assert_eq!(on_stone, Vec3::new(0.5, 5.0, 0.5));
    }

    fn lobby_entity(kind: EntityKind, metadata: &[u8]) -> (Entities, Entity) {
        let mut entities = Entities::default();
        let flags = mako_protocol::play::players::metadata_flags(metadata)
            .unwrap()
            .unwrap_or(0);
        let mut entity = Entity::new(kind, mako_world::FixedPos { x: 0, y: 0, z: 0 }, 0, 0);
        entity.flags = flags;
        entities.spawn(1, entity);
        for (index, value) in mako_protocol::play::players::metadata_entries(metadata).unwrap() {
            entities.apply_meta(1, index, value);
        }
        let entity = entities.get(1).unwrap().clone();
        (entities, entity)
    }

    #[test]
    fn hologram_stands_put_their_name_where_vanilla_does() {
        let stand = EntityKind::Object {
            kind: OBJECT_ARMOR_STAND,
            data: 0,
        };
        let hologram = |flags: u8| {
            lobby_entity(
                stand,
                &[0x00, 0x20, 0x82, 2, b'S', b'G', 0x03, 1, 0x0a, flags, 0x7f],
            )
        };
        let (entities, normal) = hologram(0);
        assert!(normal.is_invisible());
        assert_eq!(entities.custom_name(1), Some("SG"));
        assert_eq!(normal.meta_int(META_ALWAYS_NAME), 1);
        assert_eq!(object_label_height(&normal), Some(STAND_HEIGHT));
        let (_, small) = hologram(0x01);
        assert_eq!(object_label_height(&small), Some(STAND_HEIGHT * 0.5));
        let (_, marker) = hologram(0x10 | 0x01);
        assert_eq!(object_label_height(&marker), Some(0.0));
    }

    #[test]
    fn named_objects_get_labels_but_frames_and_mobs_do_not() {
        let named = [0x82, 2, b'S', b'G', 0x03, 1, 0x7f];
        let (entities, item) = lobby_entity(
            EntityKind::Object {
                kind: OBJECT_ITEM,
                data: 1,
            },
            &named,
        );
        assert_eq!(entities.custom_name(1), Some("SG"));
        assert_eq!(object_label_height(&item), Some(OBJECT_LABEL_HEIGHT));
        let (_, frame) = lobby_entity(
            EntityKind::Object {
                kind: OBJECT_ITEM_FRAME,
                data: 2,
            },
            &named,
        );
        assert_eq!(object_label_height(&frame), None);
        let (_, giant) = lobby_entity(EntityKind::Mob { kind: 53 }, &[0x00, 0x20, 0x7f]);
        assert!(giant.is_invisible());
        assert_eq!(object_label_height(&giant), None);
        assert!(mako_render::mob_model::holds_items(MobKind::Giant));
    }

    #[test]
    fn adventure_outlines_need_the_block_in_a_held_list() {
        use mako_protocol::nbt::{Nbt, write_root};
        let tagged = |field: &str| {
            let mut raw = Vec::new();
            let list = Nbt::List(vec![Nbt::String("stone".to_owned())]);
            write_root(
                &mut raw,
                Some(&Nbt::Compound(vec![(field.to_owned(), list)])),
            );
            let mut stack = mako_world::ItemStack::new(280, 1, 0);
            stack.raw_tag = Some(raw.into_boxed_slice());
            stack.tag_hash = 1;
            stack
        };
        assert!(adventure_outline(&tagged("CanDestroy"), 1));
        assert!(adventure_outline(&tagged("CanPlaceOn"), 1));
        assert!(!adventure_outline(&tagged("CanDestroy"), 3));
        assert!(!adventure_outline(&tagged("Lore"), 1));
        assert!(!adventure_outline(
            &mako_world::ItemStack::new(280, 1, 0),
            1
        ));
    }

    fn back_button() -> mako_mods::KeyBind {
        mako_mods::KeyBind::single(mako_mods::keys::MOUSE_BASE + 3)
    }

    fn zoom_app() -> App {
        let mut app = App::new(Options {
            smoke: true,
            checker: false,
            vsync: false,
            singleplayer: false,
            connect: None,
            name: "ZoomTest".to_string(),
            capture: None,
            session: None,
            benchmark: None,
            backends: mako_render::backend_candidates(),
            record_packets: false,
            modern: false,
        });
        app.game_options = GameOptions::default();
        app.mods = Mods::new(ModConfig::default(), None);
        app.mods.toggle(mako_mods::ZOOM);
        app.in_game = true;
        app.grabbed = true;
        app.sim.spawn(SPAWN.0, SPAWN.1, SPAWN.2, SPAWN.3, SPAWN.4);
        app.sim.sync_camera(&mut app.camera);
        app
    }

    #[test]
    fn account_picker_marks_the_running_session_independently_of_the_launcher() {
        use mako_auth::channel::{AccountInfo, Reply};

        let mut app = zoom_app();
        app.in_game = false;
        let playing = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        app.options.session = Some(mako_auth::GameSession {
            uuid: playing.to_ascii_uppercase(),
            name: app.options.name.clone(),
            access_token: mako_auth::Secret::new("test-session".into()),
        });
        app.menu.open_accounts();
        app.launcher = Some(crate::launcher_link::LauncherLink::with_reply(
            Reply::Accounts {
                id: 1,
                accounts: vec![
                    AccountInfo {
                        uuid: playing.into(),
                        name: app.options.name.clone(),
                        active: false,
                    },
                    AccountInfo {
                        uuid: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
                        name: "Other".into(),
                        active: true,
                    },
                ],
            },
        ));
        app.poll_launcher();

        let Page::Accounts { accounts, .. } = &app.menu.page else {
            panic!("expected the account picker");
        };
        assert!(accounts[0].active);
        assert!(!accounts[1].active);
    }

    #[test]
    fn account_switch_confirmation_keeps_singleplayer_paused() {
        let root = tempfile::tempdir().unwrap();
        let saves = Saves::new(Some(root.path().to_path_buf()));
        let (folder, _) = saves.create("Paused", 1, GameMode::Survival, 0).unwrap();
        let mut app = zoom_app();
        app.enter_world_in(&saves, &folder);
        app.open_screen(Screen::Paused);
        assert_eq!(app.step_logic(Instant::now()), (true, false));
        assert!(app.world_paused());

        app.open_screen(Screen::ConfirmAccountSwitch);
        assert_eq!(app.step_logic(Instant::now()), (true, false));

        let mut remote = zoom_app();
        remote.open_screen(Screen::ConfirmAccountSwitch);
        assert_eq!(remote.step_logic(Instant::now()), (false, true));
    }

    #[test]
    fn a_world_with_unreadable_player_or_tile_files_stays_closed_and_untouched() {
        for file in ["player.json", "tiles.json"] {
            let root = tempfile::tempdir().unwrap();
            let saves = Saves::new(Some(root.path().to_path_buf()));
            let (folder, _) = saves.create("Damaged", 1, GameMode::Survival, 0).unwrap();
            let path = saves.dir(&folder).unwrap().join(file);
            std::fs::write(&path, b"{ not json").unwrap();
            let mut app = zoom_app();
            app.in_game = false;
            app.enter_world_in(&saves, &folder);
            assert!(!app.in_game, "{file}");
            assert!(app.world_save.is_none(), "{file}");
            assert_eq!(std::fs::read(&path).unwrap(), b"{ not json", "{file}");
        }
    }

    #[test]
    fn the_next_join_uses_the_account_picked_in_game() {
        let mut app = zoom_app();
        app.in_game = false;
        app.options.session = Some(mako_auth::GameSession {
            uuid: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            name: "Main".into(),
            access_token: mako_auth::Secret::new("SECRET-VALUE".into()),
        });
        let picked = mako_auth::GameSession {
            uuid: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
            name: "Alt".into(),
            access_token: mako_auth::Secret::new("OTHER-SECRET".into()),
        };
        app.menu.open_accounts();
        app.launcher = Some(crate::launcher_link::LauncherLink::with_reply(
            mako_auth::channel::Reply::Session {
                id: 1,
                session: picked.clone(),
            },
        ));
        app.poll_launcher();

        let target = app.connect_target(Target::parse("example.org", "Main").unwrap());
        assert_eq!(target.name, "Alt");
        let session = target.session.expect("the join has no session");
        assert!(
            session.uuid == picked.uuid
                && session.name == picked.name
                && session.access_token.expose() == "OTHER-SECRET",
            "the join does not use the account picked in game"
        );
    }

    #[test]
    fn account_switch_waits_for_pending_import_undo() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = zoom_app();
        app.in_game = false;
        let player = mako_import::Player {
            uuid: None,
            name: app.options.name.clone(),
        };
        let mut plan = Importer::scene("import-plan").plan.unwrap();
        plan.select_only(&["mod:fps"]);
        let live = mako_import::apply_live(
            &plan,
            dir.path(),
            &player,
            "",
            &app.mods.config,
            &mako_import::SavedFiles::default(),
        )
        .unwrap();
        let backup = live.applied.backup.unwrap();
        let mut importer = Importer::new(Some(dir.path().to_path_buf()), player);
        importer.undo(&backup.id);
        app.mod_menu.set_importer(importer);
        let session = mako_auth::GameSession {
            uuid: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
            name: "Other".into(),
            access_token: mako_auth::Secret::new("test-session".into()),
        };
        app.launcher = Some(crate::launcher_link::LauncherLink::with_reply(
            mako_auth::channel::Reply::Session {
                id: 1,
                session: session.clone(),
            },
        ));
        app.poll_launcher();
        assert!(app.options.session.is_none());

        let deadline = Instant::now() + Duration::from_secs(5);
        while app.mod_menu.importer_mut().unwrap().busy() {
            assert!(Instant::now() < deadline, "the import undo did not finish");
            app.mod_menu.poll_import(&mut app.mods);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(mako_import::list_backups(dir.path()).unwrap().is_empty());
        app.poll_launcher();
        assert_eq!(app.options.session, Some(session));
    }

    #[test]
    fn a_hidden_window_keeps_drops_falling_and_the_day_current() {
        let root = tempfile::tempdir().unwrap();
        let saves = Saves::new(Some(root.path().to_path_buf()));
        let settings = mako_integrated_server::WorldSettings {
            world_type: mako_integrated_server::WorldType::Flat,
            generator_options: mako_integrated_server::CLASSIC_FLAT.into(),
            ..Default::default()
        };
        let (folder, _) = saves.create("Hidden", 5, settings, 0).unwrap();
        let mut app = zoom_app();
        app.menu.open_worlds();
        app.enter_world_in(&saves, &folder);
        assert!(app.hud.local);
        assert!(app.sky_state().flat);
        app.hud.screen = Screen::chat("");
        app.day.set(1_000);
        let survival = app.survival.as_mut().unwrap();
        survival.set_time(14_000);
        survival.drop_stack(
            &mut app.world,
            mako_world::ItemStack::new(1, 1, 0),
            [6.5, 40.0, 6.5],
        );
        assert_eq!(app.gameplay_day_time(), 14_000);
        let height = |app: &App| {
            app.world
                .entities
                .iter()
                .find_map(|(id, _)| app.projectiles.sample(*id))
                .map(|sample| sample.position[1])
        };
        let mut now = app.last_logic;
        let mut seen = Vec::new();
        for _ in 0..20 {
            now += Duration::from_millis(50);
            app.background_logic(now);
            seen.extend(height(&app));
        }
        let (first, last) = (seen[0], *seen.last().unwrap());
        assert!(last < first - 1.0, "{first} {last}");
        assert!((app.loose_ahead - 1.0).abs() < 1e-3);
        app.leave_game(Page::Title);
        assert!(!app.menu.worlds_open());
    }

    #[test]
    fn a_new_flat_world_gets_one_bonus_chest_next_to_spawn() {
        let root = tempfile::tempdir().unwrap();
        let saves = Saves::new(Some(root.path().to_path_buf()));
        let settings = mako_integrated_server::WorldSettings {
            world_type: mako_integrated_server::WorldType::Flat,
            generator_options: mako_integrated_server::CLASSIC_FLAT.into(),
            bonus_chest: true,
            ..Default::default()
        };
        let (folder, _) = saves.create("Bonus", 5, settings, 0).unwrap();
        let chests = |app: &App| {
            let mut found = Vec::new();
            for x in -9..=9 {
                for z in -9..=9 {
                    if app.world.block(x, 4, z).id() == 54 {
                        found.push([x, 4, z]);
                    }
                }
            }
            found
        };
        let mut app = zoom_app();
        app.enter_world_in(&saves, &folder);
        assert_eq!(app.world.block(0, 3, 0).id(), 2);
        let placed = chests(&app);
        assert_eq!(placed.len(), 1);
        let survival = app.survival.as_ref().unwrap();
        assert!(
            survival
                .tiles()
                .chest(placed[0])
                .iter()
                .any(Option::is_some)
        );
        app.leave_game(Page::Title);
        app.wait_for_saves();
        let mut again = zoom_app();
        again.enter_world_in(&saves, &folder);
        assert_eq!(chests(&again), placed, "the chest is placed once");
    }

    #[test]
    fn local_commands_follow_the_cheats_setting_and_change_the_world() {
        let root = tempfile::tempdir().unwrap();
        let saves = Saves::new(Some(root.path().to_path_buf()));
        let settings = mako_integrated_server::WorldSettings {
            cheats: true,
            ..Default::default()
        };
        let (folder, _) = saves.create("Cheats", 5, settings, 0).unwrap();
        let mut app = zoom_app();
        app.player_name = "Steve".to_string();
        app.enter_world_in(&saves, &folder);
        assert!(app.world_save.is_some());
        app.send_typed_chat("/gamemode 1");
        app.send_typed_chat("/time set 6000");
        app.send_typed_chat("/difficulty peaceful");
        app.send_typed_chat("/gamerule keepInventory true");
        app.send_typed_chat("/xp 5L");
        assert_eq!(app.gamemode, 1);
        assert_eq!(app.difficulty, Some(0));
        let survival = app.survival.as_ref().unwrap();
        assert_eq!(survival.time_of_day(), 6000);
        assert_eq!(survival.experience().1, 5);
        let meta = app.world_save.as_ref().unwrap().meta().clone();
        assert_eq!(meta.game_mode, GameMode::Creative);
        assert_eq!(
            meta.difficulty,
            mako_integrated_server::Difficulty::Peaceful
        );
        assert!(meta.rules.keep_inventory);
        app.hud.screen = Screen::chat("");
        app.tab_complete_chat(Field::new("/gamer", crate::hud::MAX_CHAT_CHARS));
        assert_eq!(app.hud.screen, Screen::chat("/gamerule"));
        app.world_save.as_mut().unwrap().meta_mut().cheats = false;
        app.send_typed_chat("/time set 100");
        assert_eq!(app.survival.as_ref().unwrap().time_of_day(), 6000);
        let last = app.hud.chat_message_texts().pop().unwrap();
        assert!(last.contains("commands.generic.permission"), "{last}");
    }

    #[test]
    fn chat_opens_in_singleplayer_without_a_connection() {
        let mut app = zoom_app();
        assert!(app.net.is_none());
        assert!(app.bind_event(Bind::Key(KeyCode::KeyT), true, false));
        assert_eq!(app.hud.screen, Screen::chat(""));
    }

    #[test]
    fn singleplayer_chat_echoes_the_local_name_and_rejects_commands() {
        let mut app = zoom_app();
        app.player_name = "Steve".to_string();
        app.send_typed_chat("hello");
        app.send_typed_chat("/time set day");
        assert_eq!(
            app.hud.chat_message_texts(),
            vec!["<Steve> hello".to_string(), UNKNOWN_COMMAND.to_string()]
        );
    }

    #[test]
    fn singleplayer_tab_list_has_only_the_local_player() {
        let mut app = zoom_app();
        app.player_name = "Steve".to_string();
        app.world = World::new();
        app.enter_game();
        assert_eq!(app.world.players.len(), 1);
        assert_eq!(
            app.world
                .players
                .get(LOCAL_PLAYER_UUID)
                .map(|p| p.name.as_str()),
            Some("Steve")
        );
    }

    #[test]
    fn cinematic_key_updates_on_ticks_and_applies_to_the_player_camera() {
        let mut app = zoom_app();
        app.world = demo_world();
        let key = Bind::Key(KeyCode::KeyY);
        assert_eq!(app.game_options.keys.set(Action::SmoothCamera, key), Ok(()));
        let yaw = app.sim.player.yaw;

        assert!(app.bind_event(key, true, false));
        assert!(app.bind_event(key, true, true));
        app.mouse_motion((40.0, 10.0));
        assert_eq!(app.sim.player.yaw, yaw);

        app.run_physics(0.05).unwrap();
        assert!(app.cinematic.enabled());
        app.cinematic_frame();
        assert_eq!(app.sim.player.yaw, yaw);

        app.run_physics(0.075).unwrap();
        app.cinematic_frame();
        let smoothed = app.sim.player.yaw;
        assert!(smoothed > yaw);
        assert_eq!(app.camera.yaw, crate::sim::camera_yaw(smoothed));

        assert!(app.bind_event(key, true, false));
        app.run_physics(0.05).unwrap();
        app.cinematic_frame();
        assert!(!app.cinematic.enabled());
        let yaw_before_direct = app.sim.player.yaw;
        let mut direct = app.sim.player.clone();
        direct.turn(3.0, -2.0);
        app.mouse_motion((3.0, 2.0));
        assert_eq!(app.sim.player.yaw, yaw_before_direct);
        app.cinematic_frame();
        assert_eq!(app.sim.player.yaw, direct.yaw);
        assert_eq!(app.sim.player.pitch, direct.pitch);
    }

    #[test]
    fn zoom_only_adjusts_the_render_camera_and_routes_its_own_scroll() {
        let mut app = zoom_app();
        let c = LookTrigger::Key(KeyCode::KeyC);
        let before = app.camera;
        let unzoomed = app.render_camera(0.0);
        let angles = (app.sim.player.yaw, app.sim.player.pitch);
        assert!(!app.playing_bind(c, true, false, true));
        assert_eq!(app.render_camera(0.05).fov_y, before.fov_y);
        assert!(app.playing_bind(c, true, false, false));

        let default_zoom = app.render_camera(0.5);
        assert!(default_zoom.fov_y < before.fov_y);
        assert_eq!(default_zoom.position, unzoomed.position);
        assert_eq!(default_zoom.yaw, before.yaw);
        assert_eq!(default_zoom.pitch, before.pitch);
        assert_eq!(app.camera.fov_y, before.fov_y);
        assert_eq!((app.sim.player.yaw, app.sim.player.pitch), angles);
        app.scroll_playing(MouseScrollDelta::LineDelta(0.0, 1.0));
        assert_eq!(app.world.inventory.selected(), 0);
        assert!(app.render_camera(0.5).fov_y < default_zoom.fov_y);

        assert!(app.playing_bind(c, false, false, false));
        app.scroll_playing(MouseScrollDelta::LineDelta(0.0, 1.0));
        assert_eq!(app.world.inventory.selected(), 8);
        assert_eq!(app.render_camera(0.5).fov_y, before.fov_y);

        assert!(app.playing_bind(c, true, false, false));
        assert!(app.render_camera(0.5).fov_y < before.fov_y);
        app.open_screen(Screen::Paused);
        assert_eq!(app.render_camera(0.0).fov_y, before.fov_y);
        app.open_screen(Screen::Playing);
        assert!(app.playing_bind(c, true, true, false));
        assert_eq!(app.render_camera(0.5).fov_y, before.fov_y);
    }

    #[test]
    fn the_camera_packet_moves_the_render_camera_to_the_entity_eyes() {
        let mut app = zoom_app();
        let own = app.render_camera(0.0).position;
        let at = mako_world::FixedPos {
            x: 32 * 10,
            y: 32 * 70,
            z: 0,
        };
        app.world
            .entities
            .spawn(7, Entity::new(EntityKind::Player { uuid: 7 }, at, 0, 0));
        app.animator.track(&app.world.entities);
        app.camera_entity = Some(7);
        let view = app.render_camera(0.0);
        assert!(
            (view.position - Vec3::new(10.0, 71.62, 0.0)).length() < 0.01,
            "{:?}",
            view.position
        );
        assert!((view.yaw - camera_yaw(0.0)).abs() < 0.01);
        app.camera_entity = None;
        assert_eq!(app.render_camera(0.0).position, own);
    }

    #[test]
    fn a_camera_entity_takes_mouse_look_from_the_own_player() {
        let mut app = zoom_app();
        assert!(app.physics_active());
        let yaw = app.sim.player.yaw;
        app.mouse_motion((40.0, 0.0));
        app.cinematic_frame();
        assert_ne!(app.sim.player.yaw, yaw);
        let turned = app.sim.player.yaw;
        app.camera_entity = Some(7);
        app.mouse_motion((40.0, 0.0));
        app.cinematic_frame();
        assert_eq!(app.sim.player.yaw, turned);
    }

    #[test]
    fn shadows_scale_with_the_stored_light_and_vanish_below_level_four() {
        let overworld = ShadowLight {
            sky: true,
            ambient: 0.0,
        };
        assert_eq!(shadow_lighting((15, 0), overworld), Some(1.0));
        assert_eq!(shadow_lighting((3, 3), overworld), None);
        let torch = shadow_lighting((0, 12), overworld).unwrap();
        assert!((torch - 0.5).abs() < 1e-6, "{torch}");
        let dim = shadow_lighting((8, 0), overworld).unwrap();
        assert!(dim > 0.0 && dim < 0.5, "{dim}");
        let nether = ShadowLight {
            sky: false,
            ambient: 0.1,
        };
        assert_eq!(shadow_lighting((15, 3), nether), None);
    }

    #[test]
    fn the_cloud_mode_does_not_depend_on_the_graphics_mode() {
        let mut options = GameOptions::default();
        for fancy_graphics in [false, true] {
            options.fancy_graphics = fancy_graphics;
            options.clouds = Clouds::Fancy;
            assert!(cloud_settings(&options).fancy);
            options.clouds = Clouds::Fast;
            let fast = cloud_settings(&options);
            assert!(fast.enabled && !fast.fancy);
        }
    }

    #[test]
    fn the_bed_block_sets_the_head_direction_and_the_sleeping_view() {
        let mut app = zoom_app();
        let bed = [1, 60, 1];
        assert_eq!(app.bed_head(bed), [0.0, 1.0]);
        let state = mako_world::BlockState::new(BED_BLOCK, 3 | 8);
        app.world.insert_column(
            mako_world::ColumnPos { x: 0, z: 0 },
            mako_world::Column::empty(),
        );
        assert!(app.world.set_block(1, 60, 1, state).is_some());
        assert_eq!(app.bed_head(bed), [1.0, 0.0]);
        app.sleeping = Some(bed);
        let view = app.render_camera(0.0);
        assert!((view.yaw - camera_yaw(90.0)).abs() < 1e-4);
        assert_eq!(view.pitch, 0.0);
        let feet = app.sim.player.y as f32;
        assert!((view.position.y - feet - SLEEPING_EYE_HEIGHT).abs() < 0.01);
        app.sleeping = None;
        assert!(app.render_camera(0.0).position.y > feet + 1.0);
    }

    #[test]
    fn custom_fov_replaces_options_fov_and_zoom_divides_it() {
        let mut app = zoom_app();
        let normal = app.render_camera(0.0).fov_y;
        assert_eq!(normal, app.game_options.fov_radians());
        let fov_changer = mako_mods::FOV_CHANGER;
        app.mods.toggle(fov_changer);
        // The mod alone does nothing until the toggle is on.
        app.mods.changed();
        assert_eq!(app.render_camera(0.0).fov_y, normal);
        for (key, value) in [
            ("custom_fov", SettingValue::Bool(true)),
            ("fov", SettingValue::Number(130.0)),
        ] {
            assert!(app.mods.config.set_value(fov_changer, key, value));
        }
        app.mods.changed();
        let wide = app.render_camera(0.0).fov_y;
        assert!((wide - 130.0_f32.to_radians()).abs() < 1e-5, "{wide}");
        // The Options value is never touched.
        assert_eq!(app.game_options.fov, 70.0);
        assert!(!app.game_options.to_text().contains("fov:130"));

        for (key, value) in [
            ("fov_percent", SettingValue::Number(50.0)),
            ("scroll", SettingValue::Bool(false)),
            ("smooth", SettingValue::Bool(false)),
        ] {
            assert!(app.mods.config.set_value(mako_mods::ZOOM, key, value));
        }
        app.mods.changed();
        let c = LookTrigger::Key(KeyCode::KeyC);
        assert!(app.playing_bind(c, true, false, false));
        assert!((app.render_camera(0.0).fov_y - wide * 0.5).abs() < 1e-5);
        assert!(app.playing_bind(c, false, false, false));

        assert!(app.mods.toggle(fov_changer));
        app.mods.changed();
        assert_eq!(app.render_camera(0.0).fov_y, normal);
    }

    fn key_code(key: KeyCode) -> i32 {
        crate::keybinds::input_code(Some(key), None).unwrap()
    }

    #[test]
    fn held_forward_resumes_after_a_screen_closes() {
        let mut app = zoom_app();
        let w = LookTrigger::Key(KeyCode::KeyW);
        assert!(app.playing_bind(w, true, false, false));
        app.set_grab(false);
        assert!(!app.input.physics().forward);
        app.set_grab(true);
        assert!(app.input.physics().forward);
    }

    #[test]
    fn forward_released_inside_a_screen_stays_released() {
        let mut app = zoom_app();
        assert!(app.playing_bind(LookTrigger::Key(KeyCode::KeyW), true, false, false));
        app.set_grab(false);
        app.track_code(key_code(KeyCode::KeyW), false);
        app.set_grab(true);
        assert!(!app.input.physics().forward);
    }

    #[test]
    fn keys_pressed_inside_a_screen_apply_when_it_closes() {
        let mut app = zoom_app();
        app.set_grab(false);
        app.track_code(key_code(KeyCode::KeyA), true);
        app.set_grab(true);
        assert!(app.input.physics().left);
    }

    #[test]
    fn resume_does_not_refire_attack_or_use_or_flip_toggle_sneak() {
        let mut app = zoom_app();
        app.mods.sneak.set_enabled(true);
        let sneak = LookTrigger::Key(KeyCode::ShiftLeft);
        assert!(app.playing_bind(sneak, true, false, false));
        assert!(app.mods.sneak.is_latched());
        app.set_grab(false);
        app.held_codes.push(key_code(KeyCode::KeyQ));
        let clicks = (app.clicks, app.use_clicks, app.drops);
        app.set_grab(true);
        assert!(!app.attack_held && !app.use_held);
        assert_eq!((app.clicks, app.use_clicks, app.drops), clicks);
        assert!(!app.mods.sneak.is_latched());
        assert!(!app.mods.sneak.key_down(true, false));
    }

    #[test]
    fn zoom_narrows_the_world_but_not_the_first_person_hand() {
        let mut app = zoom_app();
        let c = LookTrigger::Key(KeyCode::KeyC);
        let aspect = 16.0 / 9.0;
        let hand = hand_projection(aspect);
        assert!(app.playing_bind(c, true, false, false));
        let zoomed = app.render_camera(0.5);
        assert!(zoomed.fov_y < app.camera.fov_y);
        assert_ne!(zoomed.view_proj(aspect), app.camera.view_proj(aspect));
        assert_eq!(hand_projection(aspect), hand);
    }

    #[test]
    fn zoom_uses_saved_fov_and_allows_hotbar_scroll_when_configured() {
        let mut app = zoom_app();
        for (key, value) in [
            ("fov_percent", SettingValue::Number(20.0)),
            ("scroll", SettingValue::Bool(false)),
            ("smooth", SettingValue::Bool(false)),
        ] {
            assert!(app.mods.config.set_value(mako_mods::ZOOM, key, value));
        }
        app.mods.changed();

        let c = LookTrigger::Key(KeyCode::KeyC);
        let normal = app.render_camera(0.0).fov_y;
        assert!(app.playing_bind(c, true, false, false));
        assert_eq!(app.render_camera(0.0).fov_y, normal * 0.2);
        app.scroll_playing(MouseScrollDelta::LineDelta(0.0, 1.0));
        assert_eq!(app.world.inventory.selected(), 8);
        assert_eq!(app.render_camera(0.0).fov_y, normal * 0.2);
        assert!(app.playing_bind(c, false, false, false));
        assert_eq!(app.render_camera(0.0).fov_y, normal);
    }

    #[test]
    fn the_paper_doll_follows_its_spot_and_side() {
        let mut app = zoom_app();
        app.mods.toggle(mako_mods::PAPER_DOLL);
        let spot = DollSpot {
            rect: crate::widgets::Rect::new(100.0, 50.0, 80.0, 132.0),
            scale: 2.0,
        };
        let right = app.doll_place(spot, 0.0);
        assert_eq!(right.anchor, (140.0, 174.0));
        assert_eq!(right.scale, INVENTORY_MODEL_SCALE * 2.0);
        assert!(right.mouse.0 < 0.0);
        assert!(
            app.mods
                .config
                .set_value(mako_mods::PAPER_DOLL, "side", SettingValue::Choice(1))
        );
        assert!(app.doll_place(spot, 0.0).mouse.0 > 0.0);
        let mut mesh = EntityMesh::default();
        app.push_menu_dolls(&mut mesh, &[spot]);
        assert!(!mesh.is_empty());
    }

    #[test]
    fn the_title_screen_has_no_paper_doll() {
        let mut app = zoom_app();
        app.mods.toggle(mako_mods::PAPER_DOLL);
        app.in_game = false;
        app.hud_layout = vec![(
            mako_mods::PAPER_DOLL,
            crate::widgets::Rect::new(10.0, 10.0, 40.0, 66.0),
            1.0,
        )];
        assert!(!app.hud_doll());
        assert!(app.menu_dolls(false).is_empty());
        let mut mesh = EntityMesh::default();
        app.push_menu_dolls(&mut mesh, &app.menu_dolls(false));
        assert!(mesh.is_empty());
    }

    #[test]
    fn losing_focus_pauses_only_when_no_menu_is_open() {
        let mut app = zoom_app();
        app.mod_menu.open(crate::mod_menu::Page::HudEditor);
        app.focus_lost();
        assert_eq!(app.hud.screen, Screen::Playing);
        app.mod_menu.close();
        app.options_menu.open(true, None);
        app.focus_lost();
        assert_eq!(app.hud.screen, Screen::Playing);
        app.options_menu = OptionsMenu::new();
        app.focus_lost();
        assert_eq!(app.hud.screen, Screen::Paused);
    }

    #[test]
    fn the_stopwatch_key_starts_stops_and_resets_only_when_enabled() {
        let mut app = zoom_app();
        let mouse = LookTrigger::Mouse(MouseButton::Back);
        assert!(app.mods.config.set_value(
            mako_mods::STOPWATCH,
            "key",
            SettingValue::Key(back_button())
        ));
        assert!(!app.playing_bind(mouse, true, false, false));
        assert!(!app.mods.stopwatch.is_running());
        app.mods.toggle(mako_mods::STOPWATCH);
        assert!(app.playing_bind(mouse, true, false, false));
        assert!(app.mods.stopwatch.is_running());
        app.playing_bind(mouse, true, true, false);
        assert!(app.mods.stopwatch.is_running());
        assert!(app.playing_bind(mouse, true, false, false));
        assert!(!app.mods.stopwatch.is_running());
    }

    #[test]
    fn zoom_rebinds_without_stealing_gameplay_or_freelook_keys() {
        let mut app = zoom_app();
        let normal = app.camera.fov_y;
        let c = LookTrigger::Key(KeyCode::KeyC);
        let mouse = LookTrigger::Mouse(MouseButton::Back);
        assert!(app.mods.config.set_value(
            mako_mods::ZOOM,
            "key",
            SettingValue::Key(back_button())
        ));
        assert!(!app.playing_bind(c, true, false, false));
        assert!(app.playing_bind(mouse, true, false, false));
        assert!(app.render_camera(0.5).fov_y < normal);
        assert!(app.playing_bind(mouse, false, false, false));
        assert_eq!(app.render_camera(0.5).fov_y, normal);

        assert_eq!(
            app.game_options.keys.set(Action::Attack, Bind::Mouse(3)),
            Ok(())
        );
        assert!(app.playing_bind(mouse, true, false, false));
        assert!(app.attack_held);
        assert_eq!(app.render_camera(0.5).fov_y, normal);
        assert!(app.playing_bind(mouse, false, false, false));
        assert!(!app.attack_held);

        assert_eq!(
            app.game_options.keys.set(Action::Attack, Bind::Mouse(0)),
            Ok(())
        );
        assert!(app.playing_bind(mouse, true, false, false));
        assert!(app.render_camera(0.5).fov_y < normal);
        app.mods.toggle(mako_mods::FREELOOK);
        assert!(app.mods.config.set_value(
            mako_mods::FREELOOK,
            "key",
            SettingValue::Key(back_button())
        ));
        assert!(app.playing_bind(mouse, false, false, false));
        assert_eq!(app.render_camera(0.5).fov_y, normal);
        assert!(app.playing_bind(mouse, true, false, false));
        assert!(app.mods.freelook.is_active());
        assert_eq!(app.render_camera(0.5).fov_y, normal);
    }

    #[test]
    fn toggle_sneak_holds_sneak_until_a_screen_flight_or_server_lock_releases_it() {
        let mut app = zoom_app();
        let shift = LookTrigger::Key(KeyCode::ShiftLeft);
        app.mods.toggle(mako_mods::TOGGLE_SNEAK);
        assert!(app.playing_bind(shift, true, false, false));
        assert!(app.mods.sneak.is_latched());
        assert!(app.playing_bind(shift, false, false, false));
        let held = app.input.physics().sneak;
        assert!(app.sneak_input(held));

        app.set_grab(false);
        assert!(!app.mods.sneak.is_latched());
        assert!(!app.sneak_input(false));

        assert!(app.playing_bind(shift, true, false, false));
        assert!(app.mods.sneak.is_latched());
        app.mods.receive(
            mako_mods::control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":["toggle_sneak"]}"#,
        );
        assert!(!app.mods.sneak.is_latched());
        app.mods.receive(
            mako_mods::control::CHANNEL,
            br#"{"v":1,"type":"allow","mods":["toggle_sneak"]}"#,
        );

        app.sim.player.abilities.flying = true;
        assert!(app.playing_bind(shift, true, false, false));
        assert!(!app.mods.sneak.is_latched());
        assert!(app.sneak_input(true));
        assert!(!app.sneak_input(false));
        assert!(app.playing_bind(shift, false, false, false));
        app.sim.player.abilities.flying = false;
        assert!(!app.sneak_input(false));
    }

    #[test]
    fn sneak_ends_when_focus_is_lost_while_the_cursor_is_not_grabbed() {
        let mut app = zoom_app();
        let shift = LookTrigger::Key(KeyCode::ShiftLeft);
        app.grabbed = false;
        assert!(app.playing_bind(shift, true, false, false));
        assert!(app.input.physics().sneak);
        app.focus_lost();
        assert!(!app.input.physics().sneak);
        assert!(!app.sneak_input(false));
    }

    #[test]
    fn toggle_sneak_ends_when_focus_is_lost() {
        let mut app = zoom_app();
        let shift = LookTrigger::Key(KeyCode::ShiftLeft);
        app.mods.toggle(mako_mods::TOGGLE_SNEAK);
        assert!(app.playing_bind(shift, true, false, false));
        assert!(app.playing_bind(shift, false, false, false));
        assert!(app.mods.sneak.is_latched());
        app.focus_lost();
        assert!(!app.mods.sneak.is_latched());
        assert!(!app.sneak_input(false));
    }

    fn container_app() -> App {
        let mut app = zoom_app();
        app.world
            .inventory
            .set_slot(9, Some(mako_world::ItemStack::new(1, 5, 0)));
        app.open_container();
        assert!(app.containers.is_open());
        app.containers.hover_slot(9);
        app
    }

    fn press_in_container(app: &mut App, code: KeyCode) -> Vec<ClientPacket> {
        app.container_key(code, None, true, false)
    }

    fn click_triples(packets: &[ClientPacket]) -> Vec<(i16, i8, i8)> {
        packets
            .iter()
            .filter_map(|p| match p {
                ClientPacket::ClickWindow(c) => Some((c.slot, c.button, c.mode)),
                _ => None,
            })
            .collect()
    }

    fn closes(packets: &[ClientPacket]) -> bool {
        packets
            .iter()
            .any(|p| matches!(p, ClientPacket::CloseWindow(_)))
    }

    #[test]
    fn default_hotbar_keys_swap_the_hovered_slot_in_the_inventory() {
        let digits = [
            KeyCode::Digit1,
            KeyCode::Digit2,
            KeyCode::Digit3,
            KeyCode::Digit4,
            KeyCode::Digit5,
            KeyCode::Digit6,
            KeyCode::Digit7,
            KeyCode::Digit8,
            KeyCode::Digit9,
        ];
        for (index, digit) in digits.into_iter().enumerate() {
            let mut app = container_app();
            let packets = press_in_container(&mut app, digit);
            assert_eq!(click_triples(&packets), vec![(9, index as i8, 2)]);
            assert!(app.containers.is_open());
        }
    }

    #[test]
    fn rebound_hotbar_key_swaps_and_the_old_key_does_nothing() {
        let mut app = container_app();
        let set = app
            .game_options
            .keys
            .set(Action::Hotbar(0), Bind::Key(KeyCode::KeyZ));
        assert!(set.is_ok());
        let packets = press_in_container(&mut app, KeyCode::KeyZ);
        assert_eq!(click_triples(&packets), vec![(9, 0, 2)]);
        let packets = press_in_container(&mut app, KeyCode::Digit1);
        assert!(click_triples(&packets).is_empty());
    }

    #[test]
    fn drop_key_drops_one_and_ctrl_drop_drops_the_stack() {
        let mut app = container_app();
        let packets = press_in_container(&mut app, KeyCode::KeyQ);
        assert_eq!(click_triples(&packets), vec![(9, 0, 4)]);
        app.sync_modifiers(ModifiersState::CONTROL);
        let packets = press_in_container(&mut app, KeyCode::KeyQ);
        assert_eq!(click_triples(&packets), vec![(9, 1, 4)]);
        app.sync_modifiers(ModifiersState::empty());
        app.world
            .inventory
            .set_slot(9, Some(mako_world::ItemStack::new(1, 5, 0)));
        let packets = press_in_container(&mut app, KeyCode::KeyQ);
        assert_eq!(click_triples(&packets), vec![(9, 0, 4)]);
    }

    #[test]
    fn ctrl_held_before_the_inventory_opens_still_drops_the_stack() {
        let mut app = zoom_app();
        app.world
            .inventory
            .set_slot(9, Some(mako_world::ItemStack::new(1, 5, 0)));
        app.sync_modifiers(ModifiersState::CONTROL);
        app.open_container();
        app.containers.hover_slot(9);
        assert!(app.containers.ctrl_down());
        let packets = press_in_container(&mut app, KeyCode::KeyQ);
        assert_eq!(click_triples(&packets), vec![(9, 1, 4)]);
    }

    #[test]
    fn rebound_drop_key_works_and_the_old_key_does_nothing() {
        let mut app = container_app();
        let set = app
            .game_options
            .keys
            .set(Action::Drop, Bind::Key(KeyCode::KeyX));
        assert!(set.is_ok());
        let packets = press_in_container(&mut app, KeyCode::KeyX);
        assert_eq!(click_triples(&packets), vec![(9, 0, 4)]);
        let packets = press_in_container(&mut app, KeyCode::KeyQ);
        assert!(click_triples(&packets).is_empty());
    }

    #[test]
    fn inventory_key_and_escape_close_the_inventory() {
        let mut app = container_app();
        let packets = press_in_container(&mut app, KeyCode::KeyE);
        assert!(closes(&packets));
        assert!(!app.containers.is_open());
        let mut app = container_app();
        let packets = press_in_container(&mut app, KeyCode::Escape);
        assert!(closes(&packets));
        assert!(!app.containers.is_open());
    }

    #[test]
    fn rebound_inventory_key_closes_the_inventory_and_the_old_key_does_not() {
        let mut app = container_app();
        let set = app
            .game_options
            .keys
            .set(Action::Inventory, Bind::Key(KeyCode::KeyI));
        assert!(set.is_ok());
        let packets = press_in_container(&mut app, KeyCode::KeyE);
        assert!(!closes(&packets));
        assert!(app.containers.is_open());
        let packets = press_in_container(&mut app, KeyCode::KeyI);
        assert!(closes(&packets));
        assert!(!app.containers.is_open());
    }

    #[test]
    fn mouse_button_binds_work_in_the_inventory() {
        let mut app = container_app();
        let set = app.game_options.keys.set(Action::Drop, Bind::Mouse(3));
        assert!(set.is_ok());
        let set = app.game_options.keys.set(Action::Hotbar(4), Bind::Mouse(4));
        assert!(set.is_ok());
        let drop = app.container_bind(Bind::mouse(MouseButton::Back), None, false);
        assert_eq!(click_triples(&drop.unwrap_or_default()), vec![(9, 0, 4)]);
        let swap = app.container_bind(Bind::mouse(MouseButton::Forward), None, false);
        assert_eq!(click_triples(&swap.unwrap_or_default()), vec![(9, 4, 2)]);
        assert!(
            app.container_bind(Bind::mouse(MouseButton::Left), None, false)
                .is_none()
        );
    }

    #[test]
    fn held_key_repeat_does_not_repeat_container_keys() {
        let mut app = container_app();
        let packets = app.container_key(KeyCode::KeyQ, None, true, true);
        assert!(packets.is_empty());
    }

    #[test]
    fn container_shift_follows_the_physical_modifier_state() {
        let mut app = zoom_app();
        app.sync_modifiers(ModifiersState::SHIFT);
        app.open_container();
        assert!(app.containers.is_open());
        assert!(app.containers.shift_down());
        app.sync_modifiers(ModifiersState::empty());
        assert!(!app.containers.shift_down());
    }

    #[test]
    fn container_opened_after_shift_was_released_is_not_shifted() {
        let mut app = zoom_app();
        app.sync_modifiers(ModifiersState::SHIFT);
        app.sync_modifiers(ModifiersState::empty());
        app.open_container();
        assert!(!app.containers.shift_down());
    }

    #[test]
    fn focus_loss_inside_a_container_clears_shift() {
        let mut app = zoom_app();
        app.sync_modifiers(ModifiersState::SHIFT);
        app.open_container();
        assert!(app.containers.shift_down());
        app.focus_lost();
        assert!(!app.containers.shift_down());
        assert!(!app.shift);
    }

    #[test]
    fn toggle_sneak_never_makes_container_clicks_shifted() {
        let mut app = zoom_app();
        let shift = LookTrigger::Key(KeyCode::ShiftLeft);
        app.mods.toggle(mako_mods::TOGGLE_SNEAK);
        assert!(app.playing_bind(shift, true, false, false));
        app.sync_modifiers(ModifiersState::SHIFT);
        assert!(app.playing_bind(shift, false, false, false));
        app.sync_modifiers(ModifiersState::empty());
        app.open_container();
        assert!(!app.containers.shift_down());
    }

    #[test]
    fn snap_freelook_switches_to_third_person_and_back_without_turning_the_player() {
        let mut app = zoom_app();
        let mouse = LookTrigger::Mouse(MouseButton::Back);
        app.mods.toggle(mako_mods::FREELOOK);
        assert!(app.mods.config.set_value(
            mako_mods::FREELOOK,
            "mode",
            SettingValue::Choice(FREELOOK_SNAP),
        ));
        assert!(app.mods.config.set_value(
            mako_mods::FREELOOK,
            "key",
            SettingValue::Key(back_button())
        ));
        let angles = (app.sim.player.yaw, app.sim.player.pitch);
        assert_eq!(app.view_perspective(), Perspective::First);

        assert!(app.playing_bind(mouse, true, false, false));
        assert!(app.mods.freelook.is_active());
        assert_eq!(app.view_perspective(), Perspective::Back);
        assert!(app.playing_bind(mouse, false, false, false));
        assert!(app.mods.freelook.is_active());
        assert_eq!(app.view_perspective(), Perspective::Back);

        app.mouse_motion((120.0, -40.0));
        assert_ne!(app.mods.freelook.angles(), Some(angles));
        assert_eq!((app.sim.player.yaw, app.sim.player.pitch), angles);

        assert!(app.playing_bind(mouse, true, false, false));
        assert!(!app.mods.freelook.is_active());
        assert_eq!(app.view_perspective(), Perspective::First);
        assert_eq!((app.sim.player.yaw, app.sim.player.pitch), angles);
    }

    fn hold_freelook_app() -> (App, LookTrigger) {
        let mut app = zoom_app();
        app.world = demo_world();
        app.mods.toggle(mako_mods::FREELOOK);
        assert!(app.mods.config.set_value(
            mako_mods::FREELOOK,
            "key",
            SettingValue::Key(back_button())
        ));
        (app, LookTrigger::Mouse(MouseButton::Back))
    }

    fn sent_look(app: &mut App) -> Option<(f32, f32)> {
        let input = app.input.physics();
        match app.sim.tick(&app.world, &input)?.packet {
            mako_physics::MovePacket::Look { yaw, pitch, .. }
            | mako_physics::MovePacket::PositionLook { yaw, pitch, .. } => Some((yaw, pitch)),
            _ => None,
        }
    }

    #[test]
    fn freelook_does_not_change_the_look_sent_to_the_server() {
        let (mut app, key) = hold_freelook_app();
        app.mouse_motion((50.0, 10.0));
        app.cinematic_frame();
        let sent = sent_look(&mut app);
        assert!(sent.is_some());
        let angles = (app.sim.player.yaw, app.sim.player.pitch);

        assert!(app.playing_bind(key, true, false, false));
        for delta in [(120.0, -40.0), (-300.0, 900.0), (15.0, 3.0)] {
            app.mouse_motion(delta);
            assert_eq!(sent_look(&mut app), None);
        }
        assert_eq!((app.sim.player.yaw, app.sim.player.pitch), angles);
        assert!(app.playing_bind(key, false, false, false));
        assert_eq!(sent_look(&mut app), None);

        app.mouse_motion((120.0, -40.0));
        app.cinematic_frame();
        assert_ne!(sent_look(&mut app), sent);
    }

    #[test]
    fn releasing_freelook_restores_the_view_mode_and_angles() {
        let (mut app, key) = hold_freelook_app();
        for perspective in [Perspective::First, Perspective::Front] {
            app.perspective = perspective;
            let camera = app.render_camera(0.0);
            let (yaw, pitch) = (camera.yaw, camera.pitch);

            assert!(app.playing_bind(key, true, false, false));
            assert!(app.view_perspective().is_third());
            app.mouse_motion((200.0, 80.0));
            let held = app.render_camera(0.0);
            assert_ne!((held.yaw, held.pitch), (yaw, pitch));

            assert!(app.playing_bind(key, false, false, false));
            assert!(!app.mods.freelook.is_active());
            assert_eq!(app.view_perspective(), perspective);
            let released = app.render_camera(0.0);
            assert_eq!((released.yaw, released.pitch), (yaw, pitch));
        }
    }

    #[test]
    fn held_freelook_hides_the_hand_in_both_view_settings() {
        let (mut app, key) = hold_freelook_app();
        for third_person in [true, false] {
            assert!(app.mods.config.set_value(
                mako_mods::FREELOOK,
                "third_person",
                SettingValue::Bool(third_person)
            ));
            assert!(hand_is_drawn(&mut app));
            assert!(app.playing_bind(key, true, false, false));
            assert!(!hand_is_drawn(&mut app));
            assert!(app.playing_bind(key, false, false, false));
            assert!(hand_is_drawn(&mut app));
        }
    }

    fn hand_is_drawn(app: &mut App) -> bool {
        let mut mesh = EntityMesh::default();
        app.self_model.update(0.0, &app.sim.player);
        app.push_hand(&mut mesh, Lighting::FULL);
        !mesh.is_empty()
    }

    #[test]
    fn objects_outside_the_view_are_not_built() {
        let mut app = zoom_app();
        app.world = demo_world();
        app.mobs_loaded = true;
        let camera = app.render_camera(0.0);
        let place = |distance: f32| {
            let at = camera.position + camera.forward() * distance;
            mako_world::FixedPos {
                x: (at.x * 32.0) as i32,
                y: (at.y * 32.0) as i32,
                z: (at.z * 32.0) as i32,
            }
        };
        let built = |app: &mut App| {
            app.animator.track(&app.world.entities);
            let frustum = app.view_frustum(&camera);
            let forward = camera.forward();
            let right = forward.cross(Vec3::Y).normalize_or_zero();
            let up = right.cross(forward).normalize_or_zero();
            let view = EntityView {
                camera: &camera,
                frustum: &frustum,
                shadows: None,
                forward,
                right,
                up,
                origin: camera.render_origin(),
            };
            let mut boxes = Boxes::default();
            app.collect_entity_buckets(&mut boxes, 0.0, &frustum, camera.position);
            let mut custom_labels = CustomLabelCache::default();
            let mut label_scratch = LabelLayout::default();
            let mut mesh = EntityMesh::default();
            app.push_objects(
                &mut mesh,
                Lighting::FULL,
                view,
                &app.entity_buckets.objects,
                &[],
                &mut custom_labels,
                &mut label_scratch,
            );
            mesh.quad_count()
        };
        let orb = EntityKind::XpOrb { count: 10 };
        app.world
            .entities
            .spawn(1, Entity::new(orb, place(4.0), 0, 0));
        let ahead = built(&mut app);
        assert!(ahead > 0);
        app.world
            .entities
            .spawn(2, Entity::new(orb, place(-6.0), 0, 0));
        assert_eq!(built(&mut app), ahead);

        let bobber = EntityKind::Object {
            kind: OBJECT_BOBBER,
            data: 0,
        };
        app.world
            .entities
            .spawn(3, Entity::new(bobber, place(-6.0), 0, 0));
        assert!(built(&mut app) > ahead);
    }

    fn cull_camera(eye: DVec3, yaw: f32, pitch: f32) -> Camera {
        let mut camera = Camera::new(eye.as_vec3(), yaw, pitch);
        camera.set_eye(eye);
        camera
    }

    /// Yaw every 15 degrees, pitch from -85 to 85 degrees.
    fn cull_looks() -> impl Iterator<Item = (f32, f32)> {
        (0..24).flat_map(|yaw| {
            (-5..=5).map(move |pitch| {
                (
                    (yaw as f32 * 15.0).to_radians(),
                    (pitch as f32 * 17.0).to_radians(),
                )
            })
        })
    }

    /// Feet of a player whose body centre is `distance` blocks along the view.
    fn player_feet_along(camera: &Camera, distance: f64) -> DVec3 {
        camera.eye() + camera.forward().as_dvec3() * distance - DVec3::Y * 0.9
    }

    #[test]
    fn a_player_in_front_passes_the_cull_far_from_the_origin() {
        let app = zoom_app();
        for base in [900_000.0, 29_999_000.0] {
            let eye = DVec3::new(base + 0.37, 70.62, base + 0.71);
            for (yaw, pitch) in cull_looks() {
                let camera = cull_camera(eye, yaw, pitch);
                let frustum = app.view_frustum(&camera);
                assert!(
                    player_in_view(&frustum, player_feet_along(&camera, 3.0)),
                    "{base}: yaw {yaw} pitch {pitch}"
                );
                // The cull box reaches 3.5 blocks, so test one well behind.
                assert!(
                    !player_in_view(&frustum, player_feet_along(&camera, -8.0)),
                    "{base}: behind, yaw {yaw} pitch {pitch}"
                );
            }
        }
    }

    #[test]
    fn player_culling_near_the_origin_is_unchanged() {
        let app = zoom_app();
        let (aspect, eye_shape) = app.view_shape();
        for (yaw, pitch) in cull_looks() {
            let camera = cull_camera(DVec3::new(0.37, 70.62, -0.71), yaw, pitch);
            let absolute =
                mako_render::Frustum::from_view_proj(&camera.view_proj_with(aspect, eye_shape));
            let frustum = app.view_frustum(&camera);
            for x in -8..=8 {
                for y in -4..=4 {
                    for z in -8..=8 {
                        let feet = DVec3::new(
                            f64::from(x) * 9.3 + 0.13,
                            70.0 + f64::from(y) * 9.3 + 0.29,
                            f64::from(z) * 9.3 - 0.41,
                        );
                        let world = feet.as_vec3();
                        assert_eq!(
                            absolute.intersects_aabb(
                                world - PLAYER_CULL_BELOW,
                                world + PLAYER_CULL_ABOVE
                            ),
                            player_in_view(&frustum, feet),
                            "yaw {yaw} pitch {pitch} at {feet}"
                        );
                    }
                }
            }
        }
    }

    fn players_drawn(app: &mut App, camera: &Camera) -> bool {
        players_drawn_with(app, camera, None)
    }

    fn players_drawn_with(app: &mut App, camera: &Camera, shadows: Option<Vec3>) -> bool {
        let frustum = app.view_frustum(camera);
        let forward = camera.forward();
        let right = forward.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(forward).normalize_or_zero();
        let view = EntityView {
            camera,
            frustum: &frustum,
            shadows,
            forward,
            right,
            up,
            origin: camera.render_origin(),
        };
        let mut boxes = Boxes::default();
        app.collect_entity_buckets(&mut boxes, 0.0, &frustum, camera.position);
        let buckets = std::mem::take(&mut app.entity_buckets);
        let mut mesh = EntityMesh::default();
        app.push_players(&mut mesh, view, Lighting::FULL, &buckets);
        app.entity_buckets = buckets;
        !mesh.is_empty()
    }

    /// Runs `ticks` animation ticks and removes finished deaths, as frames do.
    fn run_ticks(app: &mut App, ticks: u32) {
        for _ in 0..ticks {
            app.animator
                .advance(crate::sim::TICK_SECONDS as f32, &app.world.entities);
            app.finish_deaths();
        }
    }

    #[test]
    fn a_player_respawned_under_the_same_id_stays_drawn() {
        let mut app = zoom_app();
        let camera = cull_camera(DVec3::new(0.5, 70.62, 0.5), 0.0, 0.0);
        let feet = player_feet_along(&camera, 3.0);
        let at = mako_world::FixedPos {
            x: (feet.x * 32.0).round() as i32,
            y: (feet.y * 32.0).round() as i32,
            z: (feet.z * 32.0).round() as i32,
        };
        let player = || Entity::new(EntityKind::Player { uuid: 7 }, at, 0, 0);
        // Death status at the start of the batch: the batch must not start the
        // old death on the respawned player (with `same_batch`), and a death
        // already running must not finish on it (without).
        for same_batch in [true, false] {
            app.world = World::new();
            let mut changes = crate::net::Changes::default();
            crate::net::spawn_entity(&mut app.world, &mut changes, 7, player());
            animate_batch(&mut app.animator, &app.world.entities, &changes);
            run_ticks(&mut app, 2);
            let mut changes = crate::net::Changes::default();
            changes.entity_events.push((7, EntityEvent::Death));
            if !same_batch {
                animate_batch(&mut app.animator, &app.world.entities, &changes);
                run_ticks(&mut app, 10);
                changes = crate::net::Changes::default();
            }
            app.world.entities.remove(7);
            crate::net::spawn_entity(&mut app.world, &mut changes, 7, player());
            animate_batch(&mut app.animator, &app.world.entities, &changes);
            run_ticks(&mut app, 30);
            assert!(
                app.world.entities.get(7).is_some(),
                "same batch {same_batch}"
            );
            assert!(players_drawn(&mut app, &camera), "same batch {same_batch}");
        }

        // Without a respawn the death still ends with the player removed.
        app.world = World::new();
        let mut changes = crate::net::Changes::default();
        crate::net::spawn_entity(&mut app.world, &mut changes, 7, player());
        animate_batch(&mut app.animator, &app.world.entities, &changes);
        let mut changes = crate::net::Changes::default();
        changes.entity_events.push((7, EntityEvent::Death));
        animate_batch(&mut app.animator, &app.world.entities, &changes);
        run_ticks(&mut app, 30);
        assert!(app.world.entities.get(7).is_none());
        assert!(!players_drawn(&mut app, &camera));
    }

    #[test]
    fn a_player_out_of_view_is_drawn_for_a_shadow_in_view() {
        let mut app = zoom_app();
        let camera = cull_camera(DVec3::new(0.5, 70.62, 0.5), 0.0, 0.0);
        let feet = player_feet_along(&camera, -8.0);
        let at = mako_world::FixedPos {
            x: (feet.x * 32.0).round() as i32,
            y: (feet.y * 32.0).round() as i32,
            z: (feet.z * 32.0).round() as i32,
        };
        app.world = World::new();
        app.world
            .entities
            .spawn(7, Entity::new(EntityKind::Player { uuid: 7 }, at, 0, 0));
        app.animator.track(&app.world.entities);
        let forward = camera.forward();
        for (shadows, drawn) in [
            (None, false),
            (Some(forward * 64.0), true),
            (Some(forward * 4.0), false),
            (Some(forward * -64.0), false),
            (Some(Vec3::NEG_Y * 64.0), false),
        ] {
            assert_eq!(
                players_drawn_with(&mut app, &camera, shadows),
                drawn,
                "{shadows:?}"
            );
        }
    }

    #[test]
    fn a_player_far_from_the_origin_is_drawn() {
        let mut app = zoom_app();
        let eye = DVec3::new(900_000.37, 70.62, 900_000.71);
        for (id, yaw, pitch, drawn) in [
            (9, 0.0, 0.0, true),
            (10, 1.3, -0.4, true),
            (11, 0.0, 0.0, false),
        ] {
            let camera = cull_camera(eye, yaw, pitch);
            let distance = if drawn { 3.0 } else { -8.0 };
            let feet = player_feet_along(&camera, distance);
            app.world = World::new();
            let at = mako_world::FixedPos {
                x: (feet.x * 32.0).round() as i32,
                y: (feet.y * 32.0).round() as i32,
                z: (feet.z * 32.0).round() as i32,
            };
            app.world
                .entities
                .spawn(id, Entity::new(EntityKind::Player { uuid: 9 }, at, 0, 0));
            app.animator.track(&app.world.entities);
            let frustum = app.view_frustum(&camera);
            let forward = camera.forward();
            let right = forward.cross(Vec3::Y).normalize_or_zero();
            let up = right.cross(forward).normalize_or_zero();
            let view = EntityView {
                camera: &camera,
                frustum: &frustum,
                shadows: None,
                forward,
                right,
                up,
                origin: camera.render_origin(),
            };
            let mut boxes = Boxes::default();
            app.collect_entity_buckets(&mut boxes, 0.0, &frustum, camera.position);
            let buckets = std::mem::take(&mut app.entity_buckets);
            let mut mesh = EntityMesh::default();
            app.push_players(&mut mesh, view, Lighting::FULL, &buckets);
            assert_eq!(!mesh.is_empty(), drawn, "yaw {yaw} pitch {pitch}");
        }
    }

    #[test]
    fn rod_hand_sits_half_a_block_in_front_of_the_body() {
        let base = Vec3::new(1.0, 2.0, 3.0);
        assert!((rod_hand(base, 0.0) - (base + Vec3::new(0.0, 0.0, 0.5))).length() < 1e-6);
        assert!((rod_hand(base, 90.0) - (base + Vec3::new(-0.5, 0.0, 0.0))).length() < 1e-6);
    }

    #[test]
    fn the_rod_line_starts_at_the_interpolated_body_pose() {
        let mut app = zoom_app();
        app.world = demo_world();
        let from = mako_world::FixedPos {
            x: 32 * 10,
            y: 32 * 70,
            z: 32 * 10,
        };
        let to = mako_world::FixedPos { x: 32 * 12, ..from };
        let angler = EntityKind::Player { uuid: 5 };
        app.world.entities.spawn(5, Entity::new(angler, from, 0, 0));
        app.animator.track(&app.world.entities);
        app.world.entities.teleport(5, to, 64, 0, true);
        app.animator.advance(0.075, &app.world.entities);
        let sample = app.animator.get(5).unwrap().sample(app.animator.partial());
        let expected = rod_hand(sample.position + Vec3::Y * ROD_HAND_HEIGHT, sample.body_yaw);
        let hand = app.owner_hand(5).unwrap().as_vec3();
        assert!((hand - expected).length() < 1e-6);
        let raw = app.world.entities.get(5).unwrap().pos.to_blocks();
        assert!((f64::from(hand.x) - raw.0).abs() > 0.01);
    }

    fn waypoint_app(dir: &std::path::Path) -> App {
        let mut app = zoom_app();
        app.mods.toggle(mako_mods::WAYPOINTS);
        app.server = Some("play.example.net:25565".into());
        app.waypoints = mako_mods::WaypointStore::default();
        app.waypoints_file = Some(dir.join("waypoints.json"));
        app
    }

    #[test]
    fn a_dimension_change_during_an_edit_leaves_other_waypoints_alone() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = waypoint_app(dir.path());
        let server = "server:play.example.net:25565";
        let base = mako_mods::Waypoint::new("Base", (1, 70, 1), 0xff5555);
        let fort = mako_mods::Waypoint::new("Fort", (5, 40, 5), 0x55ff55);
        app.waypoints.add(server, "overworld", base.clone());
        app.waypoints.add(server, "nether", fort.clone());
        app.open_waypoint_menu();
        let menu = app.waypoint_menu.as_mut().unwrap();
        menu.edit(0, &base);
        menu.type_text("ment");
        let save = menu.submit();
        app.dimension = Dimension::Nether;
        app.apply_waypoint_action(save);
        assert_eq!(app.waypoints.list(server, "nether"), [fort]);
        assert_eq!(app.waypoints.list(server, "overworld"), [base]);
        assert!(app.waypoint_menu.is_none());
        assert!(!dir.path().join("waypoints.json").exists());
    }

    #[test]
    fn a_waypoint_that_would_make_the_file_too_large_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = waypoint_app(dir.path());
        let server = "server:play.example.net:25565";
        let path = dir.path().join("waypoints.json");
        app.open_waypoint_menu();
        app.apply_waypoint_action(WaypointAction::Add {
            name: "Base".into(),
            color: 0xff5555,
        });
        let good = std::fs::read(&path).unwrap();
        for host in 0..200 {
            for i in 0..mako_mods::MAX_PER_WORLD as i32 {
                let at = (-29_999_999, 255, 29_999_999 - i);
                let waypoint = mako_mods::Waypoint::new(&format!("Waypoint {i}"), at, 0);
                app.waypoints.add(
                    &format!("server:{host}.example.net:25565"),
                    "overworld",
                    waypoint,
                );
            }
        }
        app.apply_waypoint_action(WaypointAction::Add {
            name: "Mine".into(),
            color: 0xff5555,
        });
        assert_eq!(std::fs::read(&path).unwrap(), good);
        assert_eq!(app.waypoints.list(server, "overworld").len(), 1);
    }

    #[test]
    fn an_unreadable_waypoint_file_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("waypoints.json");
        std::fs::write(&path, b"{ not json").unwrap();
        let (store, file) = load_waypoints_from(Some(path.clone()));
        assert_eq!(store, mako_mods::WaypointStore::default());
        assert_eq!(file.as_deref(), Some(path.as_path()));
        assert_eq!(
            std::fs::read(path.with_extension("json.bad")).unwrap(),
            b"{ not json"
        );
    }

    #[test]
    fn left_click_shortcuts_open_the_waypoint_and_pack_menus() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = waypoint_app(dir.path());
        app.in_game = true;
        app.grabbed = true;
        let left = mako_mods::keys::MOUSE_BASE;
        assert!(app.mods.config.set_value(
            mako_mods::WAYPOINTS,
            "key",
            SettingValue::Key(mako_mods::KeyBind::single(left))
        ));
        app.gameplay_left_press();
        assert!(app.waypoint_menu.is_some());
        assert_eq!(app.clicks, 0);

        app.close_waypoint_menu();
        app.playing_bind(LookTrigger::Mouse(MouseButton::Left), false, false, false);
        app.grabbed = true;
        app.mods.toggle(mako_mods::PACK_DISPLAY);
        let shift = crate::keybinds::input_code(Some(KeyCode::ShiftLeft), None).unwrap();
        assert!(app.mods.config.set_value(
            mako_mods::PACK_DISPLAY,
            "key",
            SettingValue::Key(mako_mods::KeyBind::combo(shift, left))
        ));
        assert!(app.mods.config.set_value(
            mako_mods::WAYPOINTS,
            "key",
            SettingValue::Key(mako_mods::KeyBind::NONE)
        ));
        app.gameplay_left_press();
        assert!(app.pack_menu.is_none());
        assert_eq!(app.clicks, 1);
        app.playing_bind(LookTrigger::Mouse(MouseButton::Left), false, false, false);
        app.playing_bind(LookTrigger::Key(KeyCode::ShiftLeft), true, false, false);
        app.gameplay_left_press();
        assert!(app.pack_menu.is_some());
        assert_eq!(app.clicks, 1);
    }

    fn add_waypoint_here(app: &mut App, name: &str) {
        app.open_waypoint_menu();
        app.apply_waypoint_action(WaypointAction::Add {
            name: name.into(),
            color: 0xff5555,
        });
        app.close_waypoint_menu();
    }

    fn waypoint_names(app: &App) -> Vec<String> {
        let (server, world) = app.waypoint_scope().unwrap();
        let list = app.waypoints.list(&server, world);
        list.iter().map(|waypoint| waypoint.name.clone()).collect()
    }

    #[test]
    fn singleplayer_waypoints_follow_the_world_not_its_folder_name() {
        let root = tempfile::tempdir().unwrap();
        let saves = Saves::new(Some(root.path().to_path_buf()));
        let dir = tempfile::tempdir().unwrap();
        let mut app = waypoint_app(dir.path());
        let (first, _) = saves.create("Base", 1, GameMode::Survival, 0).unwrap();
        app.enter_world_in(&saves, &first);
        app.server = None;
        add_waypoint_here(&mut app, "Home");
        assert_eq!(waypoint_names(&app), ["Home"]);
        app.close_world_save();
        app.wait_for_saves();
        saves.delete(&first).unwrap();

        let (again, _) = saves.create("Base", 1, GameMode::Survival, 0).unwrap();
        assert_eq!(again, first);
        app.enter_world_in(&saves, &again);
        app.server = None;
        assert!(waypoint_names(&app).is_empty());
        add_waypoint_here(&mut app, "Tower");
        app.close_world_save();
        app.wait_for_saves();

        let (lower, _) = saves.create("base", 1, GameMode::Survival, 0).unwrap();
        app.enter_world_in(&saves, &lower);
        app.server = None;
        assert!(waypoint_names(&app).is_empty());
        app.close_world_save();
        app.wait_for_saves();

        app.enter_world_in(&saves, &again);
        app.server = None;
        assert_eq!(waypoint_names(&app), ["Tower"]);
    }

    #[test]
    fn an_old_world_keeps_its_folder_waypoints_after_it_gets_an_id() {
        let root = tempfile::tempdir().unwrap();
        let saves = Saves::new(Some(root.path().to_path_buf()));
        let dir = tempfile::tempdir().unwrap();
        let mut app = waypoint_app(dir.path());
        let (folder, _) = saves.create("Old", 1, GameMode::Survival, 0).unwrap();
        let meta_path = saves.dir(&folder).unwrap().join("world.json");
        let mut meta: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
        meta.as_object_mut().unwrap().remove("id");
        std::fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
        let legacy = mako_mods::waypoint_server_key(None, Some(&folder)).unwrap();
        let home = mako_mods::Waypoint::new("Home", (1, 70, 1), 0xff5555);
        app.waypoints.add(&legacy, "overworld", home);

        app.enter_world_in(&saves, &folder);
        app.server = None;
        assert_eq!(waypoint_names(&app), ["Home"]);
        app.close_world_save();
        app.wait_for_saves();
        let reloaded = mako_mods::WaypointStore::load(&dir.path().join("waypoints.json")).unwrap();
        app.waypoints = reloaded;
        app.enter_world_in(&saves, &folder);
        app.server = None;
        assert_eq!(waypoint_names(&app), ["Home"]);
    }

    #[test]
    fn leaving_the_game_closes_the_waypoint_menu() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = waypoint_app(dir.path());
        app.open_waypoint_menu();
        assert!(app.waypoint_menu.is_some());
        app.leave_game(Page::Disconnected {
            kind: DisconnectKind::Lost,
            reason: "Server closed".into(),
        });
        assert!(app.waypoint_menu.is_none());
        assert_eq!(app.waypoint_scope(), None);
        app.open_waypoint_menu();
        assert!(app.waypoint_menu.is_none());
    }

    #[test]
    fn waypoint_markers_follow_the_third_person_and_zoomed_camera() {
        let mut app = zoom_app();
        let eye = app.camera.position;
        let ahead = app.render_camera(0.0).forward() * 10.0;
        app.perspective = Perspective::Front;
        let front = app.render_camera(0.0);
        let screen = (320.0, 180.0);
        // The marker view is camera-relative: points go in relative to the
        // camera's render origin.
        let local = |camera: &Camera, at: Vec3| rel(at.as_dvec3(), camera.render_origin());
        let (x, y) = crate::waypoints::project(app.marker_view(&front), local(&front, eye), screen)
            .expect("the player is in front of the front camera");
        assert!((x - 160.0).abs() < 1.0 && (y - 90.0).abs() < 1.0, "{x} {y}");

        app.perspective = Perspective::First;
        let normal = app.render_camera(0.0);
        let side = eye + ahead + normal.forward().cross(Vec3::Y).normalize() * 2.0;
        let (wide, _) =
            crate::waypoints::project(app.marker_view(&normal), local(&normal, side), screen)
                .unwrap();
        app.mods.zoom.set_held(true);
        let zoomed = app.render_camera(0.5);
        let (narrow, _) =
            crate::waypoints::project(app.marker_view(&zoomed), local(&zoomed, side), screen)
                .unwrap();
        assert!(narrow > wide + 1.0, "{wide} {narrow}");
    }

    #[test]
    fn third_person_hides_the_hand_with_freelook_and_zoom() {
        let mut app = zoom_app();
        assert!(hand_is_drawn(&mut app));

        app.perspective = Perspective::Back;
        assert!(!hand_is_drawn(&mut app));
        app.perspective = Perspective::Front;
        assert!(!hand_is_drawn(&mut app));

        app.perspective = Perspective::First;
        app.mods
            .freelook
            .begin(app.sim.player.yaw, app.sim.player.pitch);
        assert!(app.mods.freelook.is_active());
        assert!(!hand_is_drawn(&mut app));
        app.perspective = Perspective::Front;
        assert!(!hand_is_drawn(&mut app));
    }

    #[test]
    fn shadow_ground_sits_on_the_highest_solid_block_below_the_feet() {
        let mut world = World::new();
        world.insert_column(
            mako_world::ColumnPos { x: 0, z: 0 },
            mako_world::Column::empty(),
        );
        world.set_block(0, 64, 0, mako_world::BlockState::new(1, 0));
        assert_eq!(shadow_ground(&world, Vec3::new(0.5, 65.0, 0.5)), Some(65.0));
        assert_eq!(shadow_ground(&world, Vec3::new(0.5, 66.5, 0.5)), Some(65.0));
        assert_eq!(shadow_ground(&world, Vec3::new(0.5, 68.0, 0.5)), None);
        assert_eq!(shadow_ground(&world, Vec3::new(5.5, 65.0, 5.5)), None);
    }

    #[test]
    fn the_nametag_mod_does_not_change_the_own_name_tag_setting() {
        let mut app = zoom_app();
        assert!(app.shows_own_name_tag());
        app.mods.toggle(mako_mods::NAMETAG);
        assert!(app.mods.nametag.is_some());
        assert!(app.shows_own_name_tag());
        app.game_options.own_name_tag = false;
        assert!(!app.shows_own_name_tag());
        app.mods.receive(
            mako_mods::control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":["nametag"]}"#,
        );
        assert_eq!(app.name_tag_style(), LabelStyle::default());
    }

    fn own_tag_app() -> App {
        let mut app = zoom_app();
        app.world
            .players
            .apply(PlayerListUpdate::Add(vec![PlayerInfo {
                uuid: LOCAL_PLAYER_UUID,
                name: app.player_name.clone(),
                properties: Vec::new(),
                gamemode: 0,
                ping: 0,
                display_name: None,
                textures: None,
            }]));
        let name = app.player_name.clone();
        app.hud.server_ui.set_local_name(&name);
        app.hud
            .server_ui
            .sync(&app.world, &app.font, &app.lang, 0.0, 427.0, |_| false);
        app
    }

    fn own_tag_drawn(app: &mut App) -> bool {
        let camera = app.render_camera(0.0);
        let forward = camera.forward();
        let right = forward.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(forward).normalize_or_zero();
        let mut mesh = EntityMesh::default();
        app.push_own_name_tag(&mut mesh, (right, up));
        !mesh.is_empty()
    }

    #[test]
    fn the_own_name_tag_is_drawn_in_third_person_only() {
        let mut app = own_tag_app();
        app.perspective = Perspective::First;
        assert!(!own_tag_drawn(&mut app));
        for perspective in [Perspective::Back, Perspective::Front] {
            app.perspective = perspective;
            assert!(own_tag_drawn(&mut app));
        }
        app.mods.toggle(mako_mods::NAMETAG);
        assert!(own_tag_drawn(&mut app));
        app.game_options.own_name_tag = false;
        assert!(!own_tag_drawn(&mut app));
        app.game_options.own_name_tag = true;
        app.mods.receive(
            mako_mods::control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":["cosmetics"]}"#,
        );
        assert!(!own_tag_drawn(&mut app));
    }

    #[test]
    fn the_own_name_tag_follows_the_setting_and_the_cosmetics_control() {
        let mut app = zoom_app();
        assert!(app.game_options.own_name_tag);
        assert!(app.shows_own_name_tag());
        app.mods.receive(
            mako_mods::control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":["cosmetics"]}"#,
        );
        assert!(!app.mods.cosmetics_allowed());
        assert!(!app.shows_own_name_tag());
        app.mods.leave_server();
        assert!(app.shows_own_name_tag());
        app.game_options.own_name_tag = false;
        assert!(!app.shows_own_name_tag());
    }

    #[test]
    fn reduced_debug_hides_coordinates_when_either_flag_is_set() {
        let mut app = zoom_app();
        assert!(!app.reduced_debug());
        assert!(!app.hud_info().reduced_debug);
        app.game_options.reduced_debug_info = true;
        assert!(app.reduced_debug());
        assert!(app.hud_info().reduced_debug);
        app.game_options.reduced_debug_info = false;
        app.server_reduced_debug = true;
        assert!(app.reduced_debug());
        assert!(app.hud_info().reduced_debug);
    }

    #[test]
    fn client_settings_carry_the_vanilla_fields() {
        let mut app = zoom_app();
        app.game_options.lang = "cs_CZ".into();
        app.game_options.render_distance = 9;
        app.game_options.chat_visibility = crate::game_options::ChatVisibility::CommandsOnly;
        app.game_options.chat_colors = false;
        app.game_options
            .set_skin_part(crate::game_options::SkinPart::Hat, false);
        let settings = app.client_settings();
        assert_eq!(settings.locale, "cs_CZ");
        assert_eq!(settings.view_distance, 9);
        app.game_options.render_distance = 64;
        assert_eq!(app.client_settings().view_distance, 32);
        assert_eq!(settings.chat_mode, 1);
        assert!(!settings.chat_colors);
        assert_eq!(settings.skin_parts, 0x7f & !0x40);
    }

    #[test]
    fn invisible_player_hides_empty_hand_and_map_arms_only() {
        let mut app = zoom_app();
        assert!(hand_is_drawn(&mut app));
        app.particles.own_potion.invisible = true;
        assert!(!hand_is_drawn(&mut app));

        app.particles.own_potion.invisible = false;
        let map = Carried {
            slot: 0,
            worn: Worn::plain(ITEM_FILLED_MAP),
        };
        for _ in 0..6 {
            app.hand.tick(Some(map.clone()));
        }
        let mut visible_map = EntityMesh::default();
        app.self_model.update(0.0, &app.sim.player);
        app.push_hand(&mut visible_map, Lighting::FULL);
        assert!(visible_map.quad_count() >= 12);

        app.particles.own_potion.invisible = true;
        let mut hidden_arms_map = EntityMesh::default();
        app.push_hand(&mut hidden_arms_map, Lighting::FULL);
        assert!(hidden_arms_map.quad_count() < visible_map.quad_count());
    }

    #[test]
    fn view_bob_off_zeroes_the_sampled_bobbing() {
        let mut app = zoom_app();
        app.sim.player.on_ground = true;
        app.sim.player.motion_z = 0.2;
        app.sim.player.z += 0.2;
        app.view_bob.tick(&app.sim.player, false, false);
        app.view_bob.tick(&app.sim.player, false, false);
        assert!(app.view_bob_sample().amount > 0.0);
        app.game_options.view_bobbing = false;
        assert_eq!(app.view_bob_sample(), Bobbing::default());
    }

    #[test]
    fn underwater_scales_both_world_and_hand_fov() {
        let mut app = zoom_app();
        let eye = app.camera.position;
        assert_eq!(app.view_fov_scale(), 1.0);
        let cx = eye.x.floor() as i32 >> 4;
        let cz = eye.z.floor() as i32 >> 4;
        app.world.insert_column(
            mako_world::ColumnPos { x: cx, z: cz },
            mako_world::Column::empty(),
        );
        app.world.set_block(
            eye.x.floor() as i32,
            eye.y.floor() as i32,
            eye.z.floor() as i32,
            mako_world::BlockState::new(9, 0),
        );
        assert!((app.view_fov_scale() - 60.0 / 70.0).abs() < 1e-6);
    }

    #[test]
    fn fov_easing_runs_before_sprint_updates_the_player() {
        let mut app = zoom_app();
        app.world = demo_world();
        app.sim.player.on_ground = true;
        app.input.set(Action::Forward, true);
        app.input.set(Action::Sprint, true);
        app.run_physics(0.05).unwrap();
        assert!(app.sim.player.sprinting);
        assert!((app.fov_ease.factor(1.0) - 1.0).abs() < 1e-6);
        app.run_physics(0.05).unwrap();
        assert!((app.fov_ease.factor(0.0) - 1.0).abs() < 1e-6);
        assert!((app.fov_ease.factor(1.0) - 1.075).abs() < 1e-6);
    }

    struct FakeServer {
        stream: std::net::TcpStream,
        reader: std::io::BufReader<std::net::TcpStream>,
        codec: mako_protocol::FrameCodec,
    }

    impl FakeServer {
        fn accept(listener: &std::net::TcpListener, name: &str) -> Self {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            stream.set_nodelay(true).unwrap();
            let mut server = Self {
                reader: std::io::BufReader::new(stream.try_clone().unwrap()),
                stream,
                codec: mako_protocol::FrameCodec::new(),
            };
            let handshake = server.read();
            assert_eq!(handshake[0], 0x00);
            let login_start = server.read();
            assert_eq!(login_start[0], 0x00);
            server.send(&mako_protocol::packet::LoginSuccess {
                uuid: "11111111-2222-3333-4444-555555555555".into(),
                name: name.into(),
            });
            server.send(&mako_protocol::play::clientbound::JoinGame {
                entity_id: 7,
                gamemode: 0,
                dimension: 0,
                difficulty: 1,
                max_players: 20,
                level_type: "flat".into(),
                reduced_debug_info: false,
            });
            server
        }

        fn send<P: mako_protocol::Packet>(&mut self, packet: &P) {
            self.codec
                .write_frame(&mut self.stream, &packet.encode().unwrap())
                .unwrap();
        }

        fn read(&mut self) -> Vec<u8> {
            self.codec.read_frame(&mut self.reader).unwrap()
        }

        fn read_plugin(&mut self) -> mako_protocol::play::serverbound::PluginMessage {
            use mako_protocol::Packet;
            loop {
                let frame = self.read();
                if frame[0] == mako_protocol::play::serverbound::PluginMessage::ID as u8 {
                    return mako_protocol::play::serverbound::PluginMessage::decode(&frame)
                        .unwrap();
                }
            }
        }
    }

    #[test]
    fn vanilla_server_gets_no_control_packets_over_real_tcp() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            let mut s = FakeServer::accept(&listener, "VanillaTest");
            s.send(&mako_protocol::play::clientbound::PluginMessage {
                channel: "REGISTER".into(),
                data: b"BungeeCord\0WECUI".to_vec(),
            });
            let brand = s.read_plugin();
            assert_eq!(brand.channel, "MC|Brand");
            s.stream
                .set_read_timeout(Some(std::time::Duration::from_millis(150)))
                .unwrap();
            assert!(s.codec.read_frame(&mut s.reader).is_err());
            let _ = done_rx.recv();
        });

        let mut app = zoom_app();
        let target = Target::parse(&format!("127.0.0.1:{port}"), "VanillaTest").unwrap();
        app.net = Some(NetSession::connect(&target).unwrap());
        app.enter_game();
        for _ in 0..20 {
            app.step_logic(Instant::now());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.mods.policy.is_empty());
        done_tx.send(()).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn server_control_handshake_disables_all_mods_with_wildcard_and_restores_on_leave() {
        use mako_protocol::play::clientbound as cb;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (step1_tx, step1_rx) = std::sync::mpsc::channel::<()>();
        let (step2_tx, step2_rx) = std::sync::mpsc::channel::<()>();
        let (step3_tx, step3_rx) = std::sync::mpsc::channel::<()>();

        let server = std::thread::spawn(move || {
            let mut s = FakeServer::accept(&listener, "ControlTest");
            s.send(&cb::PluginMessage {
                channel: "REGISTER".into(),
                data: b"BungeeCord\0mako:control".to_vec(),
            });
            let brand = s.read_plugin();
            assert_eq!(brand.channel, "MC|Brand");
            let reg = s.read_plugin();
            assert_eq!(reg.channel, "REGISTER");
            assert_eq!(reg.data, b"mako:control");
            let hello = s.read_plugin();
            assert_eq!(hello.channel, mako_mods::control::CHANNEL);
            let parsed: serde_json::Value = serde_json::from_slice(&hello.data).unwrap();
            assert_eq!(parsed["type"], "hello");
            assert_eq!(parsed["client"], "mako");
            let mods = parsed["mods"].as_array().unwrap();
            for info in mako_mods::BUILTIN {
                assert!(mods.iter().any(|v| v == info.id), "missing {}", info.id);
            }
            assert!(mods.iter().any(|v| v == mako_mods::RECONNECT));
            assert!(mods.iter().any(|v| v == mako_mods::COSMETICS));

            s.send(&cb::PluginMessage {
                channel: mako_mods::control::CHANNEL.into(),
                data: br#"{"v":1,"type":"disable","mods":[{"id":"freelook","reason":"No freelook."},{"id":"nick_hider","reason":"Show names."},"toggle_sprint","toggle_sneak","zoom","custom_crosshair","fly_boost","cosmetics"]}"#.to_vec(),
            });
            s.send(&cb::ChatMessage {
                json: r#"{"text":"<ControlTest> hello"}"#.into(),
                position: 0,
            });
            step1_rx.recv().unwrap();

            s.send(&cb::PluginMessage {
                channel: mako_mods::control::CHANNEL.into(),
                data:
                    br#"{"v":1,"type":"disable","mods":[{"id":"*","reason":"Tournament mode."}]}"#
                        .to_vec(),
            });
            step2_rx.recv().unwrap();

            s.send(&cb::PluginMessage {
                channel: mako_mods::control::CHANNEL.into(),
                data: br#"{"v":1,"type":"allow","mods":["fps","nick_hider"]}"#.to_vec(),
            });
            step3_rx.recv().unwrap();

            s.send(&cb::PluginMessage {
                channel: mako_mods::control::CHANNEL.into(),
                data: br#"{"v":1,"type":"disable","mods":["reconnect"]}"#.to_vec(),
            });
            s.send(&cb::Disconnect {
                reason: r#"{"text":"Match ended"}"#.into(),
            });
        });

        let mut config = ModConfig::default();
        for info in mako_mods::BUILTIN {
            config.set_enabled(info.id, true);
        }
        config.set_nick_text("MaskedName");

        let mut app = zoom_app();
        app.mods = Mods::new(config, None);
        app.player_name = "ControlTest".into();
        let address = format!("127.0.0.1:{port}");
        app.menu.set_connected_server(&address);
        let target = Target::parse(&address, "ControlTest").unwrap();
        app.net = Some(NetSession::connect(&target).unwrap());
        app.enter_game();
        app.mods.freelook.begin(0.0, 0.0);
        app.mods.sprint.press();
        app.mods.sneak.press();
        app.mods.zoom.set_held(true);

        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while app.mods.reason(mako_mods::FREELOOK).is_none()
            || app.hud.chat_message_texts().is_empty()
        {
            assert!(Instant::now() < deadline);
            app.step_logic(Instant::now());
            std::thread::sleep(std::time::Duration::from_millis(2));
        }

        assert_eq!(app.mods.reason(mako_mods::FREELOOK), Some("No freelook."));
        assert!(!app.mods.active(mako_mods::FREELOOK));
        assert!(!app.mods.freelook.is_active());
        assert!(!app.mods.sprint.is_enabled() && !app.mods.sprint.is_latched());
        assert!(!app.mods.sneak.is_enabled() && !app.mods.sneak.is_latched());
        assert!(!app.mods.active(mako_mods::ZOOM));
        assert_eq!(app.mods.zoom.apply_fov(1.0, 0.0), 1.0);
        assert!(app.mods.crosshair.is_none());
        assert_eq!(app.mods.fly_boost(), 1.0);
        assert!(!app.mods.cosmetics_allowed());
        assert_eq!(app.mods.nick(), None);
        assert!(app.mods.active(mako_mods::FPS));
        let chats = app.hud.chat_message_texts();
        let last_chat = chats.last().unwrap();
        assert!(last_chat.contains("ControlTest"), "{last_chat}");

        step1_tx.send(()).unwrap();
        while app.mods.reason(mako_mods::FPS).is_none() {
            assert!(Instant::now() < deadline);
            app.step_logic(Instant::now());
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        for info in mako_mods::BUILTIN {
            assert!(!app.mods.active(info.id), "{} active under *", info.id);
            assert_eq!(app.mods.reason(info.id), Some("Tournament mode."));
            assert!(!app.mods.toggle(info.id));
        }
        assert_eq!(app.mods.visual, crate::visual::Visual::default());
        assert!(!app.mods.cosmetics_allowed());

        step2_tx.send(()).unwrap();
        while !app.mods.active(mako_mods::FPS) {
            assert!(Instant::now() < deadline);
            app.step_logic(Instant::now());
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(app.mods.active(mako_mods::NICK_HIDER));
        assert!(!app.mods.active(mako_mods::FREELOOK));

        step3_tx.send(()).unwrap();
        while app.in_game {
            assert!(Instant::now() < deadline);
            app.step_logic(Instant::now());
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(matches!(app.menu.page, Page::Disconnected { .. }));
        assert!(!app.menu.reconnect_shown());
        assert!(app.mods.policy.is_empty());
        for info in mako_mods::BUILTIN {
            assert!(app.mods.active(info.id), "{} not restored", info.id);
            assert_eq!(app.mods.reason(info.id), None);
        }
        assert!(app.mods.cosmetics_allowed());
        assert!(app.mods.crosshair.is_some());
        assert_eq!(app.mods.nick(), Some("MaskedName"));
        server.join().unwrap();
    }
}

pub(crate) fn skin_mesh_box(b: &peakstone_host::SkinBox) -> mako_render::skin_mesh::MeshBox {
    use mako_render::player_model::PartKind;
    use peakstone_host::BodyPart;
    let part = match b.part {
        BodyPart::Head => PartKind::Head,
        BodyPart::Body => PartKind::Body,
        BodyPart::RightArm => PartKind::RightArm,
        BodyPart::LeftArm => PartKind::LeftArm,
        BodyPart::RightLeg => PartKind::RightLeg,
        BodyPart::LeftLeg => PartKind::LeftLeg,
    };
    mako_render::skin_mesh::MeshBox {
        part,
        min: [b.x, b.y, b.z],
        size: [b.width, b.height, b.depth],
        texel: [b.u as u8, b.v as u8],
    }
}

/// The address saved as `lastServer`. The game writes it as typed, with the colon; older versions of this client
/// wrote `host_port`, which is turned back into `host:port`.
fn saved_address(saved: &str) -> String {
    if !saved.contains(':')
        && let Some((host, port)) = saved.rsplit_once('_')
        && !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
    {
        return format!("{host}:{port}");
    }
    saved.to_string()
}

#[cfg(test)]
mod saved_address_tests {
    use super::saved_address;

    #[test]
    fn last_server_is_read_with_or_without_the_old_underscore() {
        assert_eq!(
            saved_address("Play.Example.com:25599"),
            "Play.Example.com:25599"
        );
        assert_eq!(
            saved_address("play.example.com_25566"),
            "play.example.com:25566"
        );
        assert_eq!(saved_address("my_host"), "my_host");
        assert_eq!(saved_address(""), "");
    }
}
