use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use glam::{DVec3, Vec3};
use mako_assets::{
    AssetStore, BlockAtlas, MinecraftDir, VersionJar, decode_png, read_language_json,
};
use mako_physics_v774::{BlockHit, BlockPhysicsTable, Input, InteractionPacket, WorldCollider};
use mako_protocol::Packet;
use mako_protocol::v774::entities::clientbound::CloseContainer as ClosedContainer;
use mako_protocol::v774::entities::serverbound::{
    CloseContainer, ContainerClick, HashedSlot, PlayerAction,
};
use mako_protocol::v774::hud::clientbound::LevelEvent;
use mako_protocol::v774::metadata::{
    EntityDataValue, Particle as WireParticle, ParticleData, PositionSource,
};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound::SyncPosition;
use mako_protocol::v774::play::serverbound::{
    ChangeGameMode, PickItemFromBlock, SwingArm, TeleportToEntity,
};
use mako_protocol::v774::screens::DialogRef;
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_protocol::v774::{ConnectOptions, PlayEvent, PlaySender, PlaySession};
use mako_render::boxes::LineView;
use mako_render::first_person::Bobbing;
use mako_render::screen_overlay::{
    FIRE_ALPHA, FireView, OverlayView, PortalView, SPYGLASS_OPENING, freeze_alpha, portal_alpha,
    spyglass_opening, view_distortion,
};
use mako_render::v774::biome_tint;
use mako_render::v774::{GlintClock, MesherV774, ModelSetV774, TintKind, tint_rgb};
use mako_render::{
    Camera, CloudSettings, DayClock, Renderer, SkyState, TerrainSettings, WeatherView,
};
use mako_world::SectionPos;
use mako_world_v774::{
    BlockRegistry, BlockState, Dimension, InventoryState, ItemRegistry, MenuKind, MotionEvent,
    Motions, RegistryLookups, World,
};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::dpi::PhysicalSize;
use winit::event::{
    DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

use crate::framestats::{Entry, FrameStats, Lap, MOUSE_COUNTS_PER_EVENT};
use crate::game_options::{Clouds, GameOptions, SmoothLighting};
use crate::keybinds::{Action, Bind};
use crate::limiter::{FrameLimiter, WindowActivity, lower_cap, vanilla_inactivity_cap};
use crate::net_types::{Target, parse_uuid};
use crate::v774_ambient;
use crate::v774_chat::{
    ChatFormat, ChatOrder, ChatOverlay, ClickOutcome, ORDER_ERROR, chat_formats,
};
use crate::v774_containers::{
    Background, CartographyPreview, ContainerPacket, ContainerScreen, ContainerTextures,
    PlayerView, swings,
};
use crate::v774_controls::Controls;
use crate::v774_corrections::{Correction, Corrections};
use crate::v774_crafting::{draw_table, table_icons, table_open, table_slot_at};
use crate::v774_creative::Creative;
use crate::v774_death::{Death, DeathClick};
use crate::v774_debug::{self, DebugAction, DebugScreen};
use crate::v774_debug_world;
use crate::v774_displays::{DisplayScene, Displays};
use crate::v774_edit::Mods;
use crate::v774_effect_list::EffectList;
use crate::v774_effects::{self, Effects};
use crate::v774_entity_events::{self, Body};
use crate::v774_event_particles::{self, BoneMeal, EventBlock};
use crate::v774_hand::{self, Hand, HandItem, HandScene};
use crate::v774_hud::bundle_tooltip::{self, BundleView};
use crate::v774_hud::{
    AttackIndicator, Backdrop, Hud, HudInput, IconSource, MENU_HOTBAR_END, MENU_HOTBAR_FIRST,
    SlotIcon, SpriteSheet, draw_inventory, inventory_slot_at, item_icon, menu_icons, slot_icon,
};
use crate::v774_hud_mods::{self, ModHud, ModInput};
use crate::v774_hurt::HurtView;
use crate::v774_icons::ItemIcons;
use crate::v774_item_name;
use crate::v774_item_use;
use crate::v774_join;
use crate::v774_level_events::LevelEvents;
use crate::v774_loading::{LoadingBackdrop, LoadingScreen, neighbours_loaded, terrain_ready};
use crate::v774_locator::{Locator, LocatorSprites, LocatorView};
use crate::v774_menu_keys::BoundInput;
use crate::v774_mod_menu::{MenuInput, MenuScreen, ModMenuHost};
use crate::v774_more_particles::{self, ItemTexture};
use crate::v774_motion_sounds::{self, Chime};
use crate::v774_music::{BOSS_MUSIC_FLAG, Music, Places, Situation};
use crate::v774_overlay;
use crate::v774_pack_screen::{Consent, PackAction, PackScreen};
use crate::v774_packs;
use crate::v774_particles::{self, BlockParticles, Texture};
use crate::v774_pause::{Pause, PauseAction};
use crate::v774_player::{LocalPlayer, Outgoing, pick_targets};
use crate::v774_recipe_book::{BookPacket, Press, RecipeBookUi, Screen};
use crate::v774_reload::{Job as ReloadJob, Overlay as ReloadOverlay};
use crate::v774_server_hud::{ServerHud, TabList, TabSource, TagScene, entity_height};
use crate::v774_server_packs::{ConfigPacks, DownloadNote, PackEffects, PlayPacks};
use crate::v774_settings::{self, ModernBind, Setting};
#[cfg(feature = "dev")]
use crate::v774_shots::GameInput;
use crate::v774_sign_text::{SignScene, SignTexts};
use crate::v774_sounds::Sounds;
use crate::v774_spectator_menu::SpectatorMenu;
use crate::v774_switcher::{MODES, Switcher};
use crate::v774_view::{Perspective, view_for};
use crate::v774_weather::Weather;
use crate::v774_worlds::{WorldAction, WorldScreen};
use crate::widgets::Rect;
#[cfg(feature = "dev")]
use mako_integrated_server::GameMode;
#[cfg(feature = "dev")]
use mako_integrated_server::v774::{SavesV774, WorldTypeV774};
use mako_physics_v774::ItemCooldowns;
use mako_physics_v774::pose::remote_dimensions;

/// The game event "start waiting for level chunks".
const GAME_EVENT_WAIT_FOR_CHUNKS: u8 = 13;
/// An eighth of a texel: enough to put every pixel of an item icon inside one texel.
const ICON_NUDGE: f32 = 0.125;

/// A loyalty trident starting back plays this sound at volume 10, on the client
/// (wiki sound name; volume 10 as in the task brief, not measured: sounds are not in the trace).
const TRIDENT_RETURN_SOUND: &str = "item.trident.return";
const TRIDENT_RETURN_VOLUME: f32 = 10.0;

/// The id of the offline player `MakoOracle` (the oracle runs with `--username MakoOracle`) the oracle client plays as: the player a build
/// without a session is drawn as, so its default skin is the real one's.
const DEV_PLAYER_UUID: u128 = 0xe6fe4328f87735aa9a4415294b77b1e6;

mod banners;
mod block_things;
mod bundle;
mod dirty;
pub(crate) mod entities;
mod lids;
pub(crate) mod maps;
mod signs;
mod skulls;
use dirty::DirtyQueue;
use entities::EntitiesV774Client;
pub use entities::{default_skin_index, default_skin_model, default_skin_path, upside_down};

pub const VERSION_ID: &str = "1.21.11";
// Player Action statuses (minecraft-data pc/1.21.11).
const OUTSIDE_WINDOW: i16 = -999;
const ACTION_DROP_STACK: i32 = 3;
const ACTION_DROP_ITEM: i32 = 4;
const ACTION_SWAP_HANDS: i32 = 6;
const WRITABLE_BOOK: &str = "minecraft:writable_book";
const OFF_HAND_MENU_INDEX: usize = 45;
const DAY_TICKS: u64 = 24_000;
const OFF_HAND_SLOT: i32 = 40;
const EYE_HEIGHT: f64 = 1.62;
const FLY_SPEED: f32 = 10.0;
const FAST_FLY_FACTOR: f32 = 4.0;
const MESH_BUDGET: Duration = Duration::from_millis(4);
const MAX_EVENTS_PER_FRAME: usize = 512;
// A hair under 90: `90f32.to_radians()` is past a quarter turn, which would point the flat part of
// `Camera::forward` backwards for everything that takes a right hand side from it.
const MAX_PITCH_DEGREES: f32 = 89.999;
const TICKS_PER_SECOND: f64 = 20.0;
const DEFAULT_RENDER_DISTANCE: u32 = 8;
const GAME_MODE_CREATIVE: i8 = 1;
const GAME_MODE_SPECTATOR: i8 = 3;
/// Item icons with the player's cooldowns.
struct Cooling<'a, F> {
    icon: F,
    cooldowns: &'a ItemCooldowns,
    partial: f32,
}

impl<F: FnMut(&str) -> Option<u16>> IconSource for Cooling<'_, F> {
    fn icon(&mut self, name: &str) -> Option<u16> {
        (self.icon)(name)
    }

    fn cooldown(&self, group: &str) -> f32 {
        self.cooldowns.fraction(group, self.partial)
    }
}

const PARTICLE_TICK: f32 = 0.05;
const MAX_PARTICLE_TICKS: u32 = 3;
const LEVEL_EVENT_BLOCK_BREAK: i32 = 2001;
const OWN_BREAK_ECHO: Duration = Duration::from_secs(1);
const HIT_SOUND_TICKS: u32 = 4;
const LEVEL_EVENT_SPLASH_POTION: i32 = 2002;
const LEVEL_EVENT_INSTANT_POTION: i32 = 2007;
/// Entity Event 35: the totem of undying pops.
const ENTITY_EVENT_TOTEM: i8 = 35;
const ENTITY_EVENT_OP_FIRST: i8 = 24;
const ENTITY_EVENT_OP_LAST: i8 = 28;
const ID_DRIPSTONE_LAVA: i32 = 93;
const ID_DRIPSTONE_WATER: i32 = 95;
const ENTITY_EVENT_FIREWORK: i8 = 17;
/// The entity data index of a rocket's item.
const ROCKET_ITEM_INDEX: u8 = 8;

/// The equipment slot whose item an entity event says has broken.
fn broken_equipment(status: i8) -> Option<u8> {
    Some(match status {
        47 => 0,
        48 => 1,
        49 => 5,
        50 => 4,
        51 => 3,
        52 => 2,
        65 => 6,
        68 => 7,
        _ => return None,
    })
}
/// The permission level that lets a player use game master blocks (Wiki: Permission level).
const OPERATOR_LEVEL: i8 = 2;
const LEVEL_EVENT_RECORD_START: i32 = 1010;
const LEVEL_EVENT_RECORD_STOP: i32 = 1011;
const LABEL_FONT: &str = "assets/minecraft/textures/font/ascii.png";

pub enum NetMessage {
    Event(Box<PlayEvent>),
    Dimension(Dimension),
    /// The dimension type's `has_skylight` flag, sent with `Ultrawarm`.
    SkyLight(bool),
    /// The dimension type's `ultrawarm` flag, sent before the Join Game or Respawn it belongs to.
    Ultrawarm(bool),
    DimensionType(i32),
    Registries(Box<RegistryLookups>),
    ChatTypes(Vec<ChatFormat>),
    Closed(String),
}

/// Waypoints of loaded entities move with them.
fn follow_waypoints(locator: &mut Locator, world: &World, motions: &Motions) {
    locator.unfollow();
    if !locator.is_tracking() {
        return;
    }
    for entity in world.entities.iter() {
        if !locator.may_follow(entity.uuid) {
            continue;
        }
        let Some(name) = world.registries.entity_type_name(entity.kind) else {
            continue;
        };
        // A player's eyes go with the pose; other entities take the usual 85 % of their height.
        let eye_height = if name == "minecraft:player" {
            f64::from(remote_dimensions(entity, 1.0).eye_height)
        } else {
            entity_height(name, entity) * 0.85
        };
        let feet = motions
            .sample(entity.id)
            .map_or(entity.position, |pose| pose.position);
        locator.follow(entity.uuid, feet, eye_height);
    }
}

pub struct Assets {
    registry: BlockRegistry,
    physics: BlockPhysicsTable,
    items: ItemRegistry,
    models: ModelSetV774,
    atlas: BlockAtlas,
    /// The animated block textures (water, lava, magma, sea lantern, ...) from the jar's `.mcmeta`.
    animations: Vec<mako_assets::TileAnimation>,
    tiles: Vec<[f32; 4]>,
    sprites: SpriteSheet,
    locator: LocatorSprites,
    icons: ItemIcons,
    containers: ContainerTextures,
    language: std::collections::HashMap<String, String>,
    entity_textures: Vec<(u16, [u32; 2], Vec<u8>)>,
    /// The eighteen default skins (index, 64x64 image) for the tab list's faces.
    default_faces: Vec<(usize, mako_assets::Image)>,
    particle_sheet: mako_assets::Image,
    /// The enchantment glint picture the GUI draws over enchanted items.
    glint: Option<mako_assets::Image>,
    weather_textures: Option<(mako_assets::Image, mako_assets::Image)>,
    /// The ground shadow (`textures/misc/shadow.png`), RGBA.
    shadow: Vec<u8>,
    underwater: Option<mako_assets::Image>,
    /// The title panorama behind the loading screen.
    panorama: Option<[mako_assets::Image; 6]>,
    /// The frames of the portal texture, which moves behind the loading screen.
    portal_frames: Vec<mako_assets::Image>,
    /// The darkness vignette (`textures/misc/vignette.png`).
    vignette: Option<mako_assets::Image>,
    cloud_mask: Option<mako_assets::Image>,
    /// The sun, and the eight moon phases side by side in two rows.
    celestial: Option<(mako_assets::Image, mako_assets::Image)>,
    /// The powder snow freeze overlay (`textures/misc/powder_snow_outline.png`).
    freeze_overlay: Option<mako_assets::Image>,
    /// The spyglass scope (`textures/misc/spyglass_scope.png`).
    spyglass: Option<mako_assets::Image>,
    /// The nether portal's animation strip and the nausea glow, for the screen overlays.
    portal_strip: Option<mako_assets::Image>,
    nausea: Option<mako_assets::Image>,
    /// The game's files, for pictures a server names later (camera overlays).
    jar: mako_assets::VersionJar,
    label_font: Option<mako_assets::Image>,
    text_font: Option<Arc<mako_render::McFont>>,
    fire: Option<entities::FireAnimation>,
    /// The resource packs these assets were built with.
    stamp: v774_packs::Stamp,
}

pub struct Net {
    /// What the configuration state decided about server resource packs.
    pub packs: ConfigPacks,
    rx: Receiver<NetMessage>,
    sender: PlaySender,
    /// The uuid the server gave the player at login.
    uuid: u128,
}

/// How the 1.21.11 window starts: joining a server, or the singleplayer world
/// screen. `Singleplayer` carries the player's name and session for joining
/// the local world.
pub enum Start {
    Connect(Target),
    Singleplayer(Target),
    /// Joined already: the title screen connected on a worker thread.
    Connected(Target, Net),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PerfView {
    pub in_world: bool,
    pub gui_open: bool,
    pub entities: u32,
    pub render_distance: u8,
}

/// Why a game hosted by the title screen wants to end.
#[derive(Debug, PartialEq, Eq)]
pub enum Exit {
    /// Back to the title screen, with the disconnect reason to show.
    Menu(Option<String>),
    Quit,
}

/// The right edge and top of the inventory panel the effects are listed beside, `None`
/// when the screen has no list or there is no room.
fn effect_list_panel(
    creative: bool,
    plain_inventory: bool,
    recipe_book: &RecipeBookUi,
    (width, height): (f32, f32),
) -> Option<(f32, f32)> {
    let panel = if creative {
        crate::v774_creative::panel_edge(width, height)
    } else if plain_inventory {
        let (left, top) = crate::v774_hud::inventory_origin(recipe_book.layout(width), height);
        (left + crate::v774_hud::INV_PANEL_WIDTH, top)
    } else {
        return None;
    };
    EffectList::fits(panel.0, width).then_some(panel)
}

/// Keeps the cartography table's map picture in the GUI atlas current: the map in its first
/// slot, drawn again only when that map's data changed.
fn refresh_map_preview(
    world: &World,
    maps: &maps::MapStore,
    containers: &mut ContainerScreen,
    textures: &ContainerTextures,
    shown: &mut Option<(i32, u32)>,
    renderer: &Renderer,
) {
    let slot = |menu: usize| world.inventory.menu_slot(menu);
    let map_id = slot(0)
        .filter(|stack| !stack.is_empty())
        .filter(|stack| world.item_name(stack.item_id) == Some("minecraft:filled_map"))
        .and_then(|stack| {
            stack.added.iter().find_map(|c| match c {
                mako_protocol::v774::slot::DataComponent::MapId(id) => Some(*id),
                _ => None,
            })
        });
    let under = slot(1)
        .filter(|stack| !stack.is_empty())
        .and_then(|stack| world.item_name(stack.item_id));
    let Some((id, entry)) = map_id.and_then(|id| maps.get(id).map(|entry| (id, entry))) else {
        containers.set_map_shown(None);
        return;
    };
    containers.set_map_shown(Some(match under {
        Some("minecraft:paper") if entry.locked => CartographyPreview::Refused,
        Some("minecraft:paper") => CartographyPreview::Zoom,
        Some("minecraft:map") => CartographyPreview::Clone,
        Some("minecraft:glass_pane") => CartographyPreview::Lock,
        _ => CartographyPreview::Plain,
    }));
    if *shown != Some((id, entry.revision)) {
        *shown = Some((id, entry.revision));
        textures.write_dynamic(
            renderer,
            crate::v774_containers::Background::MapPreview,
            &entry.preview(&textures.map_markers),
        );
    }
}

/// The pattern a banner layer names, by its short texture name.
fn layer_pattern_name(
    world: &World,
    layer: &mako_protocol::v774::slot::BannerPatternLayer,
) -> Option<String> {
    use mako_protocol::v774::slot::RegistryHolder;
    let name = match &layer.pattern {
        RegistryHolder::Registry(id) => world.registries.name("minecraft:banner_pattern", *id)?,
        RegistryHolder::Direct(data) => data.asset_id.as_str(),
    };
    Some(name.strip_prefix("minecraft:").unwrap_or(name).to_string())
}

/// The dev shot harness has no server to craft the loom's result: this fills the result slot
/// with the banner plus the pattern chosen on the loom, like the real menu does.
#[cfg(feature = "dev")]
fn fake_loom_result(world: &mut World, containers: &ContainerScreen) {
    use mako_protocol::v774::slot::{BannerPatternLayer, DataComponent, RegistryHolder};
    let Some(open) = world.inventory.open_container.as_ref() else {
        return;
    };
    let mut chosen = open.properties.get(&0).copied().unwrap_or(-1);
    // The real menu picks the only pattern a pattern item offers by itself.
    if chosen < 0 && containers.loom_pattern(1).is_none() && containers.loom_pattern(0).is_some() {
        chosen = 0;
        if let Some(open) = world.inventory.open_container.as_mut() {
            open.properties.insert(0, 0);
        }
    }
    let Some(open) = world.inventory.open_container.as_ref() else {
        return;
    };
    let pattern = usize::try_from(chosen)
        .ok()
        .and_then(|index| containers.loom_pattern(index));
    let (Some(banner), Some(dye)) = (open.slots.first(), open.slots.get(1)) else {
        return;
    };
    let dye = world
        .item_name(dye.item_id)
        .and_then(|name| name.strip_prefix("minecraft:"))
        .and_then(|name| name.strip_suffix("_dye"))
        .and_then(|colour| {
            mako_render::v774::block_entities::DYE_NAMES
                .iter()
                .position(|d| *d == colour)
        });
    let result = match (pattern, dye) {
        (Some(pattern), Some(dye)) if !banner.is_empty() => {
            let mut stack = banner.clone();
            stack.count = 1;
            let mut layers = stack
                .added
                .iter()
                .find_map(|c| match c {
                    DataComponent::BannerPatterns(layers) => Some(layers.clone()),
                    _ => None,
                })
                .unwrap_or_default();
            layers.push(BannerPatternLayer {
                pattern: RegistryHolder::Registry(pattern),
                color: dye as i32,
            });
            stack
                .added
                .retain(|c| !matches!(c, DataComponent::BannerPatterns(_)));
            stack.added.push(DataComponent::BannerPatterns(layers));
            stack
        }
        _ => Default::default(),
    };
    if let Some(open) = world.inventory.open_container.as_mut()
        && open.slots.len() > 3
    {
        open.slots[3] = result;
    }
}

/// Where the GUI player model stands and how it looks: the inventory's preview or the paper doll.
#[derive(Clone, Copy)]
struct PreviewPlace {
    /// The feet, in logical GUI pixels.
    at: (f32, f32),
    /// The mouse's offset from the look point, in whole GUI pixels (what turns the model).
    look: (f32, f32),
    /// Pixels per model block.
    scale: f32,
}

#[derive(Clone, Copy)]
struct PreviewInput {
    place: Option<PreviewPlace>,
    /// The skin is not drawn (invisible or spectator).
    hidden: bool,
    left_handed: bool,
    uuid: u128,
    selected: i16,
}

const OFF_HAND_MENU: usize = 45;

/// Keeps the GUI player model current (inventory preview, paper doll). It is a GPU model drawn
/// with the GUI projection (the world's own player mesh); its quads are rebuilt only when the
/// skin, the armour, the look or the scale change, and nothing is drawn otherwise.
fn refresh_player_preview(
    input: PreviewInput,
    world: &World,
    entities: &mut entities::EntitiesV774Client,
    last: &mut u64,
    renderer: &mut Renderer,
) {
    use std::hash::{Hash, Hasher};
    // The model holds the selected item, which needs its texture cell like a mob's.
    let held = input
        .place
        .and_then(|_| {
            let menu = hotbar_menu(input.selected);
            world.inventory.player_slots.get(menu)
        })
        .filter(|stack| !stack.is_empty())
        .and_then(|stack| world.item_name(stack.item_id));
    if let Some(name) = held {
        entities.item_icon_origin(name, &mut |name| {
            let dir = MinecraftDir::locate().ok()?;
            dir.version(VERSION_ID).ok()?.held_item_v774(name)
        });
    }
    let Some(place) = input.place else {
        if *last != 0 {
            *last = 0;
            renderer.set_gui_v774_at(None);
            renderer.gui_v774_mut().clear();
        }
        return;
    };
    let (slot, model) = entities.own_skin(world, input.uuid);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (
        slot,
        model == mako_world::SkinModel::Slim,
        place.look.0 as i32,
        place.look.1 as i32,
        place.scale.to_bits(),
        input.hidden,
        input.left_handed,
    )
        .hash(&mut hasher);
    for menu in (5..9).chain([hotbar_menu(input.selected), OFF_HAND_MENU]) {
        world
            .inventory
            .player_slots
            .get(menu)
            .filter(|stack| !stack.is_empty())
            .map(|stack| (stack.item_id, stack.added.len()))
            .hash(&mut hasher);
    }
    let key = hasher.finish() | 1;
    renderer.set_gui_v774_at(Some(place.at));
    if key == *last {
        return;
    }
    *last = key;
    let tilt = mako_render::player_model::InventoryLook::new(place.look.0, place.look.1);
    let matrix = mako_render::player_model::inventory_matrix(0.0, 0.0, place.scale, tilt);
    entities.fill_inventory_player(
        world,
        input.uuid,
        entities::PreviewHands {
            selected: input.selected,
            left_handed: input.left_handed,
            hidden: input.hidden,
        },
        tilt,
        matrix,
        renderer.gui_v774_mut(),
    );
}

/// Keeps the smithing table's armor stand picture current: it wears what the result slot
/// holds and is redrawn only when that item changes.
fn refresh_smithing_stand(
    world: &World,
    textures: &ContainerTextures,
    shown: &mut i64,
    renderer: &Renderer,
) {
    use mako_protocol::v774::slot::{DataComponent, RegistryHolder};
    let stack = world
        .inventory
        .menu_slot(3)
        .filter(|stack| !stack.is_empty());
    let result = stack.map_or(-1, |stack| stack.item_id);
    let dye = stack.and_then(|stack| {
        stack.added.iter().find_map(|c| match c {
            DataComponent::DyedColor(rgb) => Some(*rgb),
            _ => None,
        })
    });
    // The trim's pattern and material names: a registry id or a direct entry.
    let trim = stack.and_then(|stack| {
        stack.added.iter().find_map(|c| match c {
            DataComponent::Trim(trim) => {
                let pattern = match &trim.pattern {
                    RegistryHolder::Registry(id) => world
                        .registries
                        .name("minecraft:trim_pattern", *id)?
                        .to_string(),
                    RegistryHolder::Direct(data) => data.asset_id.clone(),
                };
                let material = match &trim.material {
                    RegistryHolder::Registry(id) => world
                        .registries
                        .name("minecraft:trim_material", *id)?
                        .to_string(),
                    RegistryHolder::Direct(data) => data.asset_base.clone(),
                };
                Some((
                    pattern
                        .strip_prefix("minecraft:")
                        .unwrap_or(&pattern)
                        .to_string(),
                    material
                        .strip_prefix("minecraft:")
                        .unwrap_or(&material)
                        .to_string(),
                ))
            }
            _ => None,
        })
    });
    let key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (dye, &trim).hash(&mut hasher);
        i64::from(result) ^ ((hasher.finish() >> 24) as i64) << 24
    };
    if *shown == key {
        return;
    }
    *shown = key;
    let Ok(dir) = MinecraftDir::locate() else {
        return;
    };
    let Ok(mut jar) = dir.version(VERSION_ID) else {
        return;
    };
    let mut load = |path: &str| {
        jar.read(path)
            .ok()
            .and_then(|bytes| mako_assets::decode_png(&bytes).ok())
    };
    let Some(wood) = load("assets/minecraft/textures/entity/armorstand/wood.png") else {
        return;
    };
    let item_name = (result >= 0).then(|| world.item_name(result)).flatten();
    let armour = item_name.and_then(crate::v774_gui_stand::armour_of);
    let mut layers: Vec<(
        mako_render::v774::mob_models::ArmourPiece,
        mako_assets::Image,
    )> = Vec::new();
    if let Some((piece, kind, path)) = &armour {
        let leather = path.ends_with("/leather.png");
        if let Some(base) = load(path) {
            if leather {
                // Leather is tinted by its dye (the default brown when undyed) and has an
                // untinted overlay layer.
                let colour = dye.unwrap_or(crate::v774_gui_stand::LEATHER_DEFAULT);
                layers.push((*piece, crate::v774_gui_stand::tint(&base, colour)));
                let overlay = path.replace("/leather.png", "/leather_overlay.png");
                if let Some(overlay) = load(&overlay) {
                    layers.push((*piece, overlay));
                }
            } else {
                layers.push((*piece, base));
            }
        }
        if let Some((pattern, material)) = &trim {
            let worn_material = path
                .rsplit('/')
                .next()
                .and_then(|name| name.strip_suffix(".png"))
                .unwrap_or("");
            // The same material as the armour uses its darker palette.
            let palette =
                if worn_material == material || (worn_material == "gold" && material == "gold") {
                    format!("{material}_darker")
                } else {
                    material.clone()
                };
            let folder = if *kind == "humanoid_leggings" {
                "humanoid_leggings"
            } else {
                "humanoid"
            };
            let base = "assets/minecraft/textures/trims/";
            if let (Some(grey), Some(key), Some(colours)) = (
                load(&format!("{base}entity/{folder}/{pattern}.png")),
                load(&format!("{base}color_palettes/trim_palette.png")),
                load(&format!("{base}color_palettes/{palette}.png")),
            ) {
                layers.push((
                    *piece,
                    crate::v774_gui_stand::recolour(&grey, &key, &colours),
                ));
            }
        }
    }
    let worn: Vec<_> = layers
        .iter()
        .map(|(piece, texture)| crate::v774_gui_stand::Worn {
            piece: *piece,
            texture,
        })
        .collect();
    let picture = crate::v774_gui_stand::render(&wood, &worn);
    textures.write_dynamic(
        renderer,
        crate::v774_containers::Background::SmithingStand,
        &picture,
    );
}

/// Keeps the loom's flags in the GUI atlas current: its visible patterns on a gray banner and
/// the banner in the result slot, redrawn only when one of them changed.
fn refresh_loom_flags(
    world: &World,
    containers: &ContainerScreen,
    banners: &mut banners::Banners,
    textures: &ContainerTextures,
    shown: &mut u64,
    renderer: &Renderer,
) {
    use std::hash::{Hash, Hasher};
    const GRAY: usize = 7;
    let result = world
        .inventory
        .menu_slot(3)
        .filter(|stack| !stack.is_empty());
    let layers = result.map(|stack| {
        stack.added.iter().find_map(|c| match c {
            mako_protocol::v774::slot::DataComponent::BannerPatterns(layers) => Some(layers),
            _ => None,
        })
    });
    let mut hasher = rustc_hash::FxHasher::default();
    for id in containers.loom_visible() {
        id.hash(&mut hasher);
    }
    if let Some(stack) = result {
        stack.item_id.hash(&mut hasher);
        for layer in layers.flatten().into_iter().flatten() {
            layer.color.hash(&mut hasher);
            layer_pattern_name(world, layer).hash(&mut hasher);
        }
    }
    let key = hasher.finish();
    if *shown == key {
        return;
    }
    *shown = key;
    let mut read = |path: &str| {
        let dir = MinecraftDir::locate().ok()?;
        dir.version(VERSION_ID).ok()?.read(path).ok()
    };
    let cells = crate::v774_containers::LOOM_FLAG_CELLS;
    let (width, height) = (banners::FLAG_WIDTH as usize, banners::FLAG_HEIGHT as usize);
    let mut strip = mako_assets::Image {
        width: (width * cells) as u32,
        height: height as u32,
        rgba: vec![0; width * cells * height * 4],
    };
    let mut put = |cell: usize, flag: mako_assets::Image| {
        for y in 0..height {
            let from = y * width * 4;
            let to = (y * width * cells + cell * width) * 4;
            strip.rgba[to..to + width * 4].copy_from_slice(&flag.rgba[from..from + width * 4]);
        }
    };
    for (cell, id) in containers.loom_visible().enumerate() {
        let Some(name) = world.registries.name("minecraft:banner_pattern", id) else {
            continue;
        };
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        if let Some(flag) = banners.flag_image(GRAY, &[(name, 0)], &mut read) {
            put(cell, flag);
        }
    }
    if let Some(stack) = result {
        let base = world
            .item_name(stack.item_id)
            .and_then(|name| name.strip_prefix("minecraft:"))
            .and_then(|name| name.strip_suffix("_banner"))
            .and_then(|colour| {
                mako_render::v774::block_entities::DYE_NAMES
                    .iter()
                    .position(|dye| *dye == colour)
            })
            .unwrap_or(0);
        let names: Vec<(String, usize)> = layers
            .flatten()
            .into_iter()
            .flatten()
            .filter_map(|layer| {
                Some((
                    layer_pattern_name(world, layer)?,
                    usize::try_from(layer.color).ok()?,
                ))
            })
            .collect();
        let refs: Vec<(&str, usize)> = names.iter().map(|(n, d)| (n.as_str(), *d)).collect();
        if let Some(flag) = banners.flag_image(base, &refs, &mut read) {
            put(cells - 1, flag);
        }
    }
    textures.write_dynamic(
        renderer,
        crate::v774_containers::Background::LoomFlags,
        &strip,
    );
}

/// The icon of a banner item: its flag from the base colour in the item name and the
/// `pattern:dye` layers the icon key carries.
fn banner_item_icon(
    banners: &mut banners::Banners,
    item: &str,
    layers: &str,
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> Option<mako_assets::Image> {
    let base = item
        .strip_prefix("minecraft:")
        .and_then(|name| name.strip_suffix("_banner"))
        .and_then(|colour| {
            mako_render::v774::block_entities::DYE_NAMES
                .iter()
                .position(|dye| *dye == colour)
        })?;
    let layers: Vec<(&str, usize)> = layers
        .split(',')
        .filter_map(|layer| {
            let (pattern, dye) = layer.rsplit_once(':')?;
            Some((pattern, dye.parse().ok()?))
        })
        .collect();
    let flag = banners.flag_image(base, &layers, read)?;
    Some(crate::v774_icons::banner_icon(&flag))
}

struct Gfx {
    window: Arc<Window>,
    renderer: Renderer,
}

/// The boss bar world darkening, per second: 0.05 of the full effect each tick while a bar asks
/// for it and 0.0125 back (real wither frames every 2 ticks, run 50914065702).
const BOSS_DARKEN_RATE: f32 = 1.0;
const BOSS_LIGHTEN_RATE: f32 = 0.25;

fn boss_darkening(level: f32, wanted: bool, seconds: f32) -> f32 {
    if wanted {
        (level + seconds * BOSS_DARKEN_RATE).min(1.0)
    } else {
        (level - seconds * BOSS_LIGHTEN_RATE).max(0.0)
    }
}

fn takes_mouse(focused: bool, screens_open: impl IntoIterator<Item = bool>) -> bool {
    focused && !screens_open.into_iter().any(|open| open)
}

pub struct Game {
    target_name: String,
    net: Option<Net>,
    player: Target,
    singleplayer: bool,
    hosted: Option<crate::v774_host::Hosted>,
    worlds: Option<WorldScreen>,
    assets: Assets,
    world: World,
    mesher: MesherV774,
    biome_blend: u8,
    dirty: DirtyQueue,
    camera: Camera,
    /// Where the picture is taken from: the player's camera, or the F5 views behind or in front.
    view_cam: Camera,
    /// Whether the camera the picture is taken from is in water (it is not the player's eye in
    /// the F5 views).
    view_in_water: bool,
    perspective: Perspective,
    view_boxes: Vec<mako_physics_v774::Aabb>,
    empty_slot: Slot,
    controls: Controls,
    held_keys: Vec<KeyCode>,
    options: GameOptions,
    pause: Pause,
    loading: LoadingScreen,
    /// A resource reload under way, and whether the packs changed again since it began.
    reload: Option<(ReloadJob, bool)>,
    reload_overlay: Option<ReloadOverlay>,
    /// The dimension the server last put the player in, for the loading screen's backdrop.
    dimension_name: String,
    /// The boss bar darkening of the world, 0 to 1, easing toward the bars' `darken` flag.
    boss_darken: f32,
    /// The processor line of the debug screen, read once.
    cpu_line: Option<String>,
    /// The current dimension type's `ultrawarm` flag (lava push), given to the player on join.
    ultrawarm: bool,
    hud_hidden: bool,
    /// The smoothed darkness at the eyes that scales the vignette, 1 in the dark.
    vignette: f32,
    /// The camera overlay texture id the renderer holds.
    camera_overlays: [Option<Box<str>>; 4],
    /// The spyglass scope's size on the last frame.
    spyglass_size: f32,
    /// The player's time on that frame, ticks.
    spyglass_time: f32,
    screenshot_pending: bool,
    /// The game mode last seen and the one played before it, which F3+N and F3+F4 return to.
    seen_mode: Option<i8>,
    previous_mode: Option<i8>,
    switcher: Switcher,
    hotbar_wheel: crate::v774_controls::HotbarWheel,
    /// The player list generation the chat has the names of.
    chat_players: u64,
    day: DayClock,
    flat_world: bool,
    grabbed: bool,
    /// The view follows the cursor instead of raw mouse motion (Raw Input off).
    cursor_look: bool,
    last_frame: Instant,
    frame_ms: f32,
    corrections: Corrections,
    gfx: Option<Gfx>,
    failure: Option<anyhow::Error>,
    render_distance: u32,
    freecam: bool,
    local: LocalPlayer,
    outgoing: Vec<Outgoing>,
    hud: Hud,
    spectator_menu: SpectatorMenu,
    chat: ChatOverlay,
    ctrl: bool,
    shift: bool,
    death: Death,
    /// The server window that was open when the player died.
    hurt_view: HurtView,
    cursor: (f32, f32),
    entities: EntitiesV774Client,
    inventory_open: bool,
    creative: Option<Creative>,
    containers: ContainerScreen,
    recipe_book: RecipeBookUi,
    server_screens: crate::v774_server_screens::ServerScreens,
    advancements: crate::v774_advancements::Advancements,
    sounds: Sounds,
    chime: Chime,
    level_events: LevelEvents,
    music: Music,
    music_places: Places,
    dimension_type: i32,
    own_break: Option<([i32; 3], Instant)>,
    hit_ticks: u32,
    debug: DebugScreen,
    hand: Hand,
    effects: Effects,
    effect_list: EffectList,
    ambient: v774_ambient::Ambient,
    particles: BlockParticles,
    particle_clock: f32,
    /// Harness ticks the particles have still to run (`harness_tick_clock` scenarios).
    shot_particle_ticks: u32,
    /// Seconds the local player has still to advance (`harness_tick_clock` scenarios).
    shot_local_seconds: f32,
    /// The server's game time in ticks, kept running between its updates (banners wave by it).
    game_ticks: f64,
    /// The shot harness pins the game time to the real client's.
    shot_game_time: Option<f64>,
    /// The real client's world age at the frame a shot mirrors.
    shot_world_time: Option<f64>,
    /// The shot harness tick last fed to the entity clock (`harness_tick_clock`).
    #[cfg(feature = "dev")]
    shot_last_tick: u32,
    /// Where the harness tick clock of the toasts starts.
    #[cfg(feature = "dev")]
    shot_epoch: Instant,
    /// The pointer shape the window was last given.
    cursor_icon: winit::window::CursorIcon,
    /// Harness ticks the hurt timer has still to run (`harness_tick_clock` scenarios).
    shot_hurt_seconds: f32,
    shot_boss_seconds: f32,
    /// The cracked blocks, own and other diggers'.
    cracks: v774_overlay::Cracks,
    /// Game ticks since the window opened, which the fire overlay animates by.
    fire_clock: f32,
    /// Seconds the item glint has scrolled (the oracle's pinned clock in a shot).
    glint_seconds: f32,
    weather: Weather,
    server_hud: ServerHud,
    titles: crate::v774_titles::Titles,
    captions: crate::v774_captions::Captions,
    ui_style: crate::ui_style::UiStyle,
    /// Mako's HUD mods (keystrokes, CPS, FPS, coordinates).
    mod_hud: ModHud,
    /// The in-game mod menu and HUD editor; `None` when nothing handed one in.
    mod_menu: Option<Box<dyn ModMenuHost>>,
    /// The day of the server's clock, for the Day counter mod.
    world_day: Option<u64>,
    tag_style: mako_render::LabelStyle,
    sign_text: SignTexts,
    displays: Displays,
    banners: banners::Banners,
    /// Its own flag compositor for banner item icons (the loom refresh holds `banners`).
    icon_banners: banners::Banners,
    maps: maps::MapStore,
    map_draw: maps::MapDraw,
    /// The map and revision the cartography table's picture shows.
    map_preview: Option<(i32, u32)>,
    /// What the loom's flags in the GUI atlas show (a hash of the patterns and the result).
    loom_flags: u64,
    /// The result item the smithing table's stand picture shows (-1 for none, -2 for unset).
    stand_shown: i64,
    /// The world spawn the compass points at: its dimension and block.
    spawn: Option<(String, [i32; 3])>,
    clock_needle: crate::v774_dynamic_icons::Needle,
    compass_needle: crate::v774_dynamic_icons::Needle,
    /// What the inventory's player model was last built from (0: nothing).
    preview_shown: u64,
    /// The permission level the server sent for the player.
    op_level: i8,
    /// The creative screen's tab, kept between openings (the real client keeps it too).
    creative_memory: (Option<usize>, bool),
    lids: lids::Lids,
    signs: signs::Signs,
    sign_dirty: Vec<[i32; 3]>,
    lid_dirty: Vec<[i32; 3]>,
    skulls: skulls::Skulls,
    block_things: block_things::BlockThings,
    /// The view distance the server sent; the renderer draws the smaller of
    /// it and the Render Distance option.
    server_distance: u32,
    /// What was last sent in Client Information, to send changes only.
    sent_information: Option<v774_settings::ClientInformation>,
    terrain: TerrainSettings,
    limiter: FrameLimiter,
    /// Focus, occlusion and minimized state for "Reduce FPS when".
    window_activity: WindowActivity,
    /// The last key, click, scroll or mouse movement: AFK starts from here.
    last_input: Instant,
    /// The locale the menus and chat translations were loaded for.
    loaded_locale: String,
    /// Server resource packs: the flow, the consent question and the pack list screen.
    server_packs: PlayPacks,
    consent: Option<Consent>,
    pack_screen: Option<PackScreen>,
    /// The open link prompt came from the Credits page: its end leads back there.
    credits_link: bool,
    pack_disconnect: Option<String>,
    /// Hosted by the title screen: ending returns there instead of closing.
    shell: bool,
    exit: Option<Exit>,
    /// The MAKO_FRAME_STATS harness, shared with the 1.8.9 path. None in normal play.
    frame_stats: Option<FrameStats>,
    /// The oracle screenshot harness (`MAKO_SHOT_SCENARIO`); dev builds only.
    #[cfg(feature = "dev")]
    shots: Option<crate::v774_shots::Shots>,
    /// The name of the frame the harness asked for, saved after the next draw.
    #[cfg(feature = "dev")]
    shot_name: Option<String>,
    /// The jump bar fill the shot harness takes from the real client's state file.
    shot_jump: Option<f32>,
    shot_jump_rest: bool,
    /// The harness holds the attack key (a shot step with `L` in its keys).
    #[cfg(feature = "dev")]
    shot_attack: bool,
    #[cfg(feature = "dev")]
    shot_use: bool,
    #[cfg(feature = "dev")]
    shot_sneak: bool,
    #[cfg(feature = "dev")]
    shot_jump_key: bool,
    #[cfg(feature = "dev")]
    shot_forward: bool,
    #[cfg(feature = "dev")]
    shot_sprint: bool,
    #[cfg(feature = "dev")]
    shot_strafe: [bool; 3],
    /// True once the measured world has loaded and the clock was restarted.
    stats_live: bool,
}

static ACTIVITY_HOOK: std::sync::OnceLock<fn(u8)> = std::sync::OnceLock::new();

pub fn set_activity_hook(hook: fn(u8)) {
    let _ = ACTIVITY_HOOK.set(hook);
}

pub fn run(start: Start, freecam: bool) -> Result<()> {
    let mut game = Game::new(start, freecam, load_assets()?)?;
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    event_loop.run_app(&mut game)?;
    match game.failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

impl Game {
    /// Builds the game state for a start; the window and renderer come later
    /// in `resumed`.
    fn new(start: Start, freecam: bool, assets: Assets) -> Result<Self> {
        #[allow(unused_mut)]
        let mut options = GameOptions::load_modern(crate::wheel::options_path().as_deref());
        #[cfg(feature = "dev")]
        let shots = match crate::v774_shots::Shots::from_env() {
            Ok(Some(mut shots)) => {
                options.gui_scale = crate::v774_shots::GUI_SCALE;
                options.fov = crate::v774_shots::FOV;
                options.apply_lines(shots.options_text());
                match MinecraftDir::locate()
                    .ok()
                    .and_then(|dir| dir.registries_report_path(VERSION_ID))
                {
                    Some(path) => {
                        if let Err(error) = shots.load_names(&path) {
                            log::warn!("shot harness: {error:#}");
                        }
                    }
                    None => log::warn!("shot harness: no registries report for {VERSION_ID}"),
                }
                Some(shots)
            }
            Ok(None) => None,
            Err(error) => bail!("shot harness: {error:#}"),
        };
        let (net, player, target_name, worlds) = match start {
            Start::Connect(target) => {
                let net = connect(&target, &options)?;
                let name = format!("{}:{}", target.host, target.port);
                (Some(net), target, name, None)
            }
            Start::Connected(target, net) => {
                let name = format!("{}:{}", target.host, target.port);
                (Some(net), target, name, None)
            }
            Start::Singleplayer(player) => (
                None,
                player,
                "Singleplayer".to_string(),
                Some(WorldScreen::new(crate::v774_host::saves())),
            ),
        };
        let singleplayer = worlds.is_some();
        let pack_flow = net
            .as_ref()
            .map(|net| net.packs.take_flow())
            .unwrap_or_default();
        // The Tab List, Scoreboard, Boss Bar and Nametag mods restyle the server
        // HUD only when the player turned them on; the defaults are vanilla.
        #[cfg_attr(not(feature = "dev"), allow(unused_mut))]
        let mut mods = crate::mods::Mods::load(crate::mods::mods_path(
            player.session.as_ref().map(|session| session.uuid.as_str()),
            &player.name,
        ));
        // The screenshot harness turns mods on by id, and moves them with `id:x:y`
        // (`MAKO_SHOT_MODS=armor_status,boss_bar:0:0.5`).
        #[cfg(feature = "dev")]
        if let Some(ids) = std::env::var_os("MAKO_SHOT_MODS") {
            for entry in ids.to_string_lossy().split(',').filter(|id| !id.is_empty()) {
                let mut parts = entry.split(':');
                let id = parts.next().unwrap_or(entry);
                mods.config.set_enabled(id, true);
                let mut number = || parts.next().and_then(|part| part.parse::<f32>().ok());
                if let (Some(x), Some(y)) = (number(), number()) {
                    mods.config
                        .set_placement(id, Some(mako_mods::Placement { x, y, scale: 1.0 }));
                }
            }
            mods.sync();
        }
        let hud_colors = mods.config.hud_theme;
        let ui_style = mods.ui;
        let tag_style = mods.nametag.map(|tag| tag.style).unwrap_or_default();
        let mut mod_hud = ModHud::new(mods, Instant::now());
        mod_hud.set_packs(options.resource_packs.iter().map(String::as_str));
        let mut assets = assets;
        let mut language = std::mem::take(&mut assets.language);
        let locale = v774_settings::locale(&options);
        if locale != "en_us" {
            language = crate::v774_options::load_translations(&locale);
        }
        let mut pause = Pause::new(singleplayer);
        pause.set_language(language.clone());
        // Item names, creative tab names, the recipe book and dialogs read this table.
        assets.language.clone_from(&language);
        let terrain = terrain_settings(&options);
        if !terrain.fancy {
            assets.tiles = assets.models.tile_table(&assets.atlas, false);
        }
        let sent_information = net
            .as_ref()
            .map(|_| v774_settings::client_information(&options));
        mod_hud.name_tools(|key| language.get(key).map(String::as_str));
        let mut world = World::new(Dimension::OVERWORLD);
        world.track_block_entities(block_things::tracked_states(&assets.registry));
        world.track_light_changes();
        let mut mesher = MesherV774::with_settings(terrain);
        let biome_blend = options.modern.int(Setting::BiomeBlend) as u8;
        mesher.set_biome_blend(biome_blend);
        let mut game = Game {
            target_name,
            net,
            player,
            singleplayer,
            hosted: None,
            worlds,
            assets,
            world,
            mesher,
            biome_blend,
            dirty: DirtyQueue::default(),
            camera: Camera::new(Vec3::new(0.0, 100.0, 0.0), 0.0, 0.0),
            view_cam: Camera::new(Vec3::new(0.0, 100.0, 0.0), 0.0, 0.0),
            view_in_water: false,
            perspective: Perspective::First,
            view_boxes: Vec::new(),
            empty_slot: Slot::empty(),
            controls: Controls::new(&options),
            held_keys: Vec::new(),
            options,
            pause,
            loading: LoadingScreen::default(),
            reload: None,
            reload_overlay: None,
            dimension_name: String::new(),
            boss_darken: 0.0,
            cpu_line: v774_debug::read_cpu(),
            ultrawarm: false,
            hud_hidden: false,
            vignette: 1.0,
            camera_overlays: Default::default(),
            spyglass_size: SPYGLASS_OPENING,
            spyglass_time: 0.0,
            screenshot_pending: false,
            seen_mode: None,
            previous_mode: None,
            switcher: Switcher::default(),
            hotbar_wheel: Default::default(),
            chat_players: 0,
            day: DayClock::default(),
            flat_world: false,
            grabbed: false,
            cursor_look: false,
            last_frame: Instant::now(),
            frame_ms: 0.0,
            corrections: Corrections::default(),
            gfx: None,
            failure: None,
            render_distance: DEFAULT_RENDER_DISTANCE,
            freecam,
            local: LocalPlayer::new(),
            outgoing: Vec::new(),
            spectator_menu: SpectatorMenu::default(),
            hud: {
                let mut hud = Hud::default();
                hud.set_colors(hud_colors);
                hud
            },
            chat: ChatOverlay::new(language),
            ctrl: false,
            shift: false,
            death: Death::default(),
            hurt_view: HurtView::default(),
            cursor: (0.0, 0.0),
            entities: EntitiesV774Client::default(),
            inventory_open: false,
            creative: None,
            containers: ContainerScreen::new(),
            recipe_book: RecipeBookUi::new(),
            server_screens: crate::v774_server_screens::ServerScreens::new(),
            advancements: crate::v774_advancements::Advancements::default(),
            sounds: Sounds::start_with(v774_packs::current_stack()),
            chime: Chime::default(),
            level_events: LevelEvents::new(particle_seed()),
            music: Music::new(particle_seed()),
            music_places: Places::default(),
            dimension_type: 0,
            own_break: None,
            hit_ticks: 0,
            debug: DebugScreen::default(),
            hand: Hand::default(),
            effects: Effects::new(particle_seed()),
            effect_list: EffectList::default(),
            ambient: Default::default(),
            particles: BlockParticles::new(particle_seed()),
            particle_clock: 0.0,
            shot_particle_ticks: 0,
            shot_local_seconds: 0.0,
            game_ticks: 0.0,
            shot_game_time: None,
            shot_world_time: None,
            #[cfg(feature = "dev")]
            shot_last_tick: 0,
            #[cfg(feature = "dev")]
            shot_epoch: Instant::now(),
            cursor_icon: winit::window::CursorIcon::Default,
            shot_hurt_seconds: 0.0,
            shot_boss_seconds: 0.0,
            cracks: Default::default(),
            fire_clock: 0.0,
            glint_seconds: 0.0,
            weather: Weather::default(),
            server_hud: ServerHud::default(),
            titles: crate::v774_titles::Titles::default(),
            captions: Default::default(),
            ui_style,
            mod_hud,
            mod_menu: crate::v774_mod_menu::host(),
            world_day: None,
            tag_style,
            sign_text: SignTexts::default(),
            displays: Displays::default(),
            banners: banners::Banners::default(),
            icon_banners: banners::Banners::default(),
            maps: maps::MapStore::default(),
            map_draw: maps::MapDraw::default(),
            map_preview: None,
            loom_flags: u64::MAX,
            stand_shown: -2,
            spawn: None,
            clock_needle: Default::default(),
            compass_needle: Default::default(),
            preview_shown: 0,
            op_level: 0,
            creative_memory: (Some(0), false),
            lids: lids::Lids::default(),
            signs: signs::Signs::default(),
            sign_dirty: Vec::new(),
            lid_dirty: Vec::new(),
            skulls: skulls::Skulls::default(),
            block_things: block_things::BlockThings::default(),
            server_distance: DEFAULT_RENDER_DISTANCE,
            sent_information,
            terrain,
            limiter: FrameLimiter::default(),
            window_activity: WindowActivity::default(),
            last_input: Instant::now(),
            loaded_locale: locale,
            server_packs: PlayPacks::new(pack_flow),
            consent: None,
            pack_screen: None,
            credits_link: false,
            pack_disconnect: None,
            frame_stats: FrameStats::from_env(),
            #[cfg(feature = "dev")]
            shots,
            #[cfg(feature = "dev")]
            shot_name: None,
            shot_jump: None,
            shot_jump_rest: false,
            #[cfg(feature = "dev")]
            shot_attack: false,
            #[cfg(feature = "dev")]
            shot_use: false,
            #[cfg(feature = "dev")]
            shot_sneak: false,
            #[cfg(feature = "dev")]
            shot_jump_key: false,
            #[cfg(feature = "dev")]
            shot_forward: false,
            #[cfg(feature = "dev")]
            shot_sprint: false,
            #[cfg(feature = "dev")]
            shot_strafe: [false; 3],
            stats_live: false,
            shell: false,
            exit: None,
        };
        game.chat
            .set_action_bar_moved(game.ui_style.action_bar_moved);
        game.chat
            .set_look(crate::v774_chat::ChatLook::from_options(&game.options));
        game.sounds.set_volumes(&game.options);
        Ok(game)
    }
}

/// The vignette to draw: none with Show Vignette off.
fn vignette_drawn(in_view: bool, option: bool, strength: f32) -> Option<f32> {
    (in_view && option).then_some(strength)
}

/// The vignette strength one frame on: it follows the darkness at the eyes (1 minus the light brightness) a
/// hundredth per tick, so it fades in and out over a few seconds. Measured on the real client in dark rooms:
/// full strength there, none under an open sky.
fn vignette_next(current: f32, eye_light: u8, dt: f32) -> f32 {
    let target = 1.0 - mako_render::daylight::light_brightness(eye_light, 0.0);
    let follow = 1.0 - 0.99f32.powf(dt * 20.0);
    current + (target - current) * follow
}

/// The mesher settings of the Smooth Lighting, Mipmap Levels and See-Through
/// Leaves options.
fn terrain_settings(options: &GameOptions) -> TerrainSettings {
    TerrainSettings {
        smooth_lighting: if options.smooth_lighting == SmoothLighting::Off {
            0
        } else {
            2
        },
        fancy: options.modern.on(Setting::CutoutLeaves),
        mipmap_levels: options.mipmap_levels,
        ..TerrainSettings::default()
    }
}

fn cloud_settings(options: &GameOptions) -> CloudSettings {
    CloudSettings {
        enabled: options.clouds != Clouds::Off,
        fancy: options.clouds == Clouds::Fancy,
    }
}

/// Joins with the saved options; used off the main thread by the title screen.
pub fn connect_saved(target: &Target) -> Result<Net> {
    connect(
        target,
        &GameOptions::load_modern(crate::wheel::options_path().as_deref()),
    )
}

pub fn connect(target: &Target, game_options: &GameOptions) -> Result<Net> {
    let (mut options, signing) = v774_join::connect_options(target);
    let packs = ConfigPacks::new();
    options.packs = mako_protocol::v774::PackHook(Some(Arc::new(packs.clone())));
    options.client_information = v774_settings::client_information(game_options);
    log::info!("connecting to {}:{}", target.host, target.port);
    let play = v774_join::connect(target, &options)?;
    let sender = play.sender();
    let uuid = play.configured().profile.uuid;
    let (tx, rx) = mpsc::channel();
    spawn_network(play, options, signing, tx)?;
    Ok(Net {
        packs,
        rx,
        sender,
        uuid,
    })
}

fn particle_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |elapsed| elapsed.as_nanos() as u64)
}

/// The largest camera overlay picture taken from a server's pack.
const MAX_OVERLAY_SIDE: u32 = 4096;

/// The texture `namespace:path` names, read from the packs and the game. The id comes from
/// the server, so anything that is not a plain resource id gives nothing.
fn overlay_image(
    jar: &mut mako_assets::VersionJar,
    id: &str,
) -> Option<(mako_assets::Image, bool)> {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    let plain = |part: &str, extra: &str| {
        !part.is_empty()
            && part.bytes().all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || b"_-.".contains(&b)
                    || extra.as_bytes().contains(&b)
            })
    };
    if !plain(namespace, "") || !plain(path, "/") || id.contains("..") {
        return None;
    }
    let file = format!("assets/{namespace}/textures/{path}.png");
    let image = jar
        .read(&file)
        .and_then(|bytes| decode_png(&bytes))
        .map_err(|error| log::warn!("cannot read the camera overlay {file}: {error}"))
        .ok()
        .filter(|image| image.width.max(image.height) <= MAX_OVERLAY_SIDE)?;
    // `texture.blur` in the texture's metadata file asks for smooth sampling.
    let blur = jar
        .read(&format!("{file}.mcmeta"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|meta| meta["texture"]["blur"].as_bool() == Some(true));
    Some((image, blur))
}

/// The overlays drawn over each other as one picture, the first at the bottom.
fn stack_overlays(
    mut images: Vec<(mako_assets::Image, bool)>,
) -> Option<(mako_assets::Image, bool)> {
    if images.len() <= 1 {
        return images.pop();
    }
    let width = images.iter().map(|(image, _)| image.width).max()?;
    let height = images.iter().map(|(image, _)| image.height).max()?;
    let blur = images.iter().any(|(_, blur)| *blur);
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    for (image, _) in &images {
        if image.width == 0 || image.height == 0 {
            continue;
        }
        for (at, under) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (at as u64 % u64::from(width), at as u64 / u64::from(width));
            let sx = x * u64::from(image.width) / u64::from(width);
            let sy = y * u64::from(image.height) / u64::from(height);
            let from = (sy * u64::from(image.width) + sx) as usize * 4;
            let Some(over) = image.rgba.get(from..from + 4) else {
                continue;
            };
            let top = f32::from(over[3]) / 255.0;
            let bottom = f32::from(under[3]) / 255.0 * (1.0 - top);
            let alpha = top + bottom;
            if alpha > 0.0 {
                for c in 0..3 {
                    under[c] = ((f32::from(over[c]) * top + f32::from(under[c]) * bottom) / alpha)
                        .round() as u8;
                }
                under[3] = (alpha * 255.0).round() as u8;
            }
        }
    }
    Some((
        mako_assets::Image {
            width,
            height,
            rgba,
        },
        blur,
    ))
}

pub fn load_assets() -> Result<Assets> {
    let dir = MinecraftDir::locate().context("cannot find the Minecraft folder")?;
    let options = GameOptions::load_modern(crate::wheel::options_path().as_deref());
    let stamp = v774_packs::Stamp::now(&options);
    let packs = v774_packs::full_stack(&dir, &options);
    load_assets_with(&dir, packs, stamp)
}

/// Builds the assets from the game's files with these resource packs on top.
pub fn load_assets_with(
    dir: &MinecraftDir,
    packs: Vec<mako_assets::ResourcePack>,
    stamp: v774_packs::Stamp,
) -> Result<Assets> {
    let report = dir.blocks_report_path(VERSION_ID).with_context(|| {
        format!("no blocks report for {VERSION_ID}; run the Mojang data generator once")
    })?;
    let registry = BlockRegistry::from_file(&report)
        .map_err(|error| anyhow!("cannot read the blocks report: {error}"))?;
    let items = dir
        .items_report_path(VERSION_ID)
        .map(|path| ItemRegistry::from_file(&path))
        .transpose()
        .map_err(|error| anyhow!("cannot read the items report: {error}"))?
        .unwrap_or_else(ItemRegistry::empty);
    let mut jar = dir
        .version(VERSION_ID)
        .with_context(|| format!("Minecraft {VERSION_ID} is not installed"))?
        .with_packs(packs.clone());
    let atlas = jar
        .block_atlas_with_entities()
        .context("cannot build the block texture atlas")?;
    let animations = jar.block_animations(&atlas);
    let models = ModelSetV774::build(&registry, &mut |path| jar.read(path).ok());
    mako_render::v774::biome_tint::install_from_jar(&mut jar);
    log::info!(
        "1.21.11 assets: {} block states, {} models, {} textures",
        registry.state_count(),
        models.model_count(),
        models.textures().len()
    );
    let tiles = models.tile_table(&atlas, true);
    let sprites = SpriteSheet::load(&mut jar);
    let locator = LocatorSprites::load(&mut jar);
    let language = load_language(&mut jar, dir, &packs);
    let mut entity_textures = Vec::new();
    for (slot, path, tex_size) in entities::texture_plan() {
        if let Some(image) = jar.entity_texture(path, tex_size[0], tex_size[1]) {
            entity_textures.push((slot, tex_size, image.rgba));
        } else {
            log::warn!("missing entity texture {path}");
        }
    }
    let default_faces: Vec<(usize, mako_assets::Image)> = (0..18)
        .filter_map(|index| {
            let image = jar.entity_texture(&entities::default_skin_path(index), 64, 64)?;
            Some((
                index,
                mako_assets::Image {
                    width: 64,
                    height: 64,
                    rgba: image.rgba,
                },
            ))
        })
        .collect();
    for (slot, path) in entities::projectile_textures() {
        let [w, h] = mako_render::v774::PROJECTILE_TEX_SIZE;
        if let Some(image) = jar.entity_texture(path, w, h) {
            entity_textures.push((slot, [w, h], image.rgba));
        } else {
            log::warn!("missing projectile texture {path}");
        }
    }
    if let Some(image) = jar.entity_texture(
        "assets/minecraft/textures/entity/enderdragon/dragon.png",
        256,
        256,
    ) {
        entity_textures.push((entities::dragon_slot(), [256, 256], image.rgba));
    } else {
        log::warn!("missing dragon texture; dragon heads are not drawn");
    }
    let (slot, path, [w, h]) = entities::crystal_texture();
    if let Some(image) = jar.entity_texture(path, w, h) {
        entity_textures.push((slot, [w, h], image.rgba));
    } else {
        log::warn!("missing entity texture {path}");
    }
    let [w, h] = mako_render::v774::BEAM_TEX_SIZE;
    if let Some(cell) = jar
        .entity_texture(entities::beam_texture(), w, h)
        .and_then(|image| mako_render::v774::beam_cell(&image.rgba))
    {
        entity_textures.push((
            entities::beam_slot(),
            mako_render::v774::BEAM_CELL_SIZE,
            cell,
        ));
    } else {
        log::warn!("missing end crystal beam texture");
    }
    let glint = jar.glint_texture_v774();
    if let Some(image) = &glint {
        // The item glint and, right of it in the same cell, the armour one.
        let size = mako_render::v774::GLINT_TEX_SIZE as usize;
        let armour = jar.armour_glint_texture_v774();
        let mut rgba = vec![0; size * size * 8];
        for (y, row) in rgba.chunks_exact_mut(size * 8).enumerate() {
            let line = y * size * 4..(y + 1) * size * 4;
            row[..size * 4].copy_from_slice(&image.rgba[line.clone()]);
            if let Some(armour) = &armour {
                row[size * 4..].copy_from_slice(&armour.rgba[line]);
            }
        }
        let size = size as u32;
        entity_textures.push((entities::glint_slot(), [size * 2, size], rgba));
    } else {
        log::warn!("missing enchantment glint texture; enchanted things show no glint");
    }
    for (slot, path) in entities::armour_textures() {
        let [w, h] = mako_render::v774::ARMOUR_TEX_SIZE;
        if let Some(image) = jar.entity_texture(&path, w, h) {
            entity_textures.push((slot, [w, h], image.rgba));
        } else {
            log::warn!("missing armour texture {path}");
        }
    }
    let effects = dir
        .registries_report_path(VERSION_ID)
        .and_then(|path| {
            mako_world_v774::ReportNames::from_file(&path, &["minecraft:mob_effect"]).ok()
        })
        .and_then(|mut names| names.pop());
    let containers = ContainerTextures::load(&mut jar, effects.as_ref());
    let label_font = match jar.read(LABEL_FONT).and_then(|bytes| decode_png(&bytes)) {
        Ok(image) => Some(image),
        Err(error) => {
            log::warn!("cannot read {LABEL_FONT}; name tags stay hidden: {error}");
            None
        }
    };
    let text_font = load_text_font(&mut jar, dir, &packs);
    let particle_sheet = jar.particle_sprite_sheet_rows(
        &v774_effects::sheet_cells(),
        v774_effects::SHEET_ROWS as usize,
    );
    let weather_textures = match jar.weather_textures() {
        Ok(textures) => Some(textures),
        Err(error) => {
            log::warn!("cannot read the rain and snow textures, weather is not drawn: {error}");
            None
        }
    };
    let vignette = jar
        .read("assets/minecraft/textures/misc/vignette.png")
        .and_then(|bytes| decode_png(&bytes))
        .map_err(|error| log::warn!("cannot read the vignette, it is not drawn: {error}"))
        .ok();
    let cloud_mask = jar
        .read("assets/minecraft/textures/environment/clouds.png")
        .and_then(|bytes| decode_png(&bytes))
        .map_err(|error| log::warn!("cannot read the cloud texture: {error}"))
        .ok();
    let celestial = load_celestial(&mut jar)
        .map_err(|error| log::warn!("cannot read the sun and moon, they are not drawn: {error}"))
        .ok();
    let freeze_overlay = jar
        .read("assets/minecraft/textures/misc/powder_snow_outline.png")
        .and_then(|bytes| decode_png(&bytes))
        .map_err(|error| log::warn!("cannot read the freeze overlay, it is not drawn: {error}"))
        .ok();
    let spyglass = jar
        .read("assets/minecraft/textures/misc/spyglass_scope.png")
        .and_then(|bytes| decode_png(&bytes))
        .map_err(|error| log::warn!("cannot read the spyglass scope, it is not drawn: {error}"))
        .ok();
    let portal_strip = jar
        .read("assets/minecraft/textures/block/nether_portal.png")
        .and_then(|bytes| decode_png(&bytes))
        .map_err(|error| log::warn!("cannot read the portal texture: {error}"))
        .ok();
    let nausea = jar
        .read("assets/minecraft/textures/misc/nausea.png")
        .and_then(|bytes| decode_png(&bytes))
        .map_err(|error| log::warn!("cannot read the nausea picture, it is not drawn: {error}"))
        .ok();
    let shadow = jar
        .read("assets/minecraft/textures/misc/shadow.png")
        .and_then(|bytes| decode_png(&bytes))
        .map_err(|error| log::warn!("cannot read the ground shadow: {error}"))
        .ok()
        .filter(|image| [image.width, image.height] == [entities::SHADOW_CELL; 2])
        .map_or_else(entities::shadow_texture, |image| image.rgba);
    let panorama = load_panorama(dir, &packs);
    let portal_frames = load_portal_frames(&mut jar);
    let underwater = match jar.underwater_texture() {
        Ok(texture) => Some(texture),
        Err(error) => {
            log::warn!("cannot read the underwater overlay, it is not drawn: {error}");
            None
        }
    };
    let fire = jar
        .fire_texture(0)
        .zip(jar.fire_texture(1))
        .and_then(|(first, second)| entities::FireAnimation::new([first, second]));
    let icons = ItemIcons::new(move |path| jar.read(path).ok());
    Ok(Assets {
        physics: BlockPhysicsTable::new(&registry),
        registry,
        items,
        models,
        atlas,
        animations,
        tiles,
        sprites,
        locator,
        icons,
        containers,
        language,
        entity_textures,
        default_faces,
        particle_sheet,
        glint,
        weather_textures,
        shadow,
        underwater,
        panorama,
        portal_frames,
        vignette,
        cloud_mask,
        celestial,
        freeze_overlay,
        spyglass,
        portal_strip,
        nausea,
        jar: dir
            .version(VERSION_ID)
            .with_context(|| format!("Minecraft {VERSION_ID} is not installed"))?
            .with_packs(packs),
        label_font,
        text_font,
        fire,
        stamp,
    })
}

/// The jar ships `font/include/unifont.json` as an empty stub: the real list of unifont providers
/// (the fallback for symbols, CJK and the rest) is in the asset index, so font files read from
/// there first. Without it every character outside the bitmap pages drew as a box.
fn font_file_comes_from_assets(path: &str) -> bool {
    path.starts_with("assets/minecraft/font/")
}

/// The frames of the nether portal texture, a strip of squares; none when the jar lacks it.
fn load_portal_frames(jar: &mut VersionJar) -> Vec<mako_assets::Image> {
    let strip = jar
        .read("assets/minecraft/textures/block/nether_portal.png")
        .and_then(|bytes| decode_png(&bytes));
    let Ok(strip) = strip else {
        return Vec::new();
    };
    if strip.width != 16 {
        return Vec::new();
    }
    strip
        .rgba
        .as_chunks::<{ 16 * 16 * 4 }>()
        .0
        .iter()
        .map(|frame| mako_assets::Image {
            width: 16,
            height: 16,
            rgba: frame.to_vec(),
        })
        .collect()
}

/// The phases in the order of the day they belong to, as `timeline/moon.json` lists them.
const MOON_PHASES: [&str; 8] = [
    "full_moon",
    "waning_gibbous",
    "third_quarter",
    "waning_crescent",
    "new_moon",
    "waxing_crescent",
    "first_quarter",
    "waxing_gibbous",
];

fn load_celestial(
    jar: &mut VersionJar,
) -> mako_assets::Result<(mako_assets::Image, mako_assets::Image)> {
    let mut read = |name: &str| {
        let path = format!("assets/minecraft/textures/environment/celestial/{name}.png");
        jar.read(&path).and_then(|bytes| decode_png(&bytes))
    };
    let sun = read("sun")?;
    let mut phases = Vec::with_capacity(MOON_PHASES.len());
    for name in MOON_PHASES {
        phases.push(read(&format!("moon/{name}"))?);
    }
    Ok((sun, phase_sheet(&phases)))
}

/// The eight phases in four columns and two rows, each mirrored left to right: that is how the real
/// client's moon overhead lies against the sky renderer's quad (oracle run 51054100450). A phase
/// of another size than the first (a resource pack) is left out.
fn phase_sheet(phases: &[mako_assets::Image]) -> mako_assets::Image {
    let (width, height) = phases.first().map_or((1, 1), |p| (p.width, p.height));
    let (width, height) = (width as usize, height as usize);
    let (columns, rows) = (4, 2);
    let line = width * 4;
    let mut rgba = vec![0; line * columns * height * rows];
    for (phase, image) in phases.iter().take(columns * rows).enumerate() {
        if (image.width as usize, image.height as usize) != (width, height)
            || image.rgba.len() != line * height
        {
            continue;
        }
        for (y, source) in image.rgba.chunks_exact(line).enumerate() {
            let at = ((phase / columns * height + y) * columns + phase % columns) * line;
            let pixels = source.as_chunks::<4>().0.iter().rev();
            for (to, from) in rgba[at..at + line]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(pixels)
            {
                to.copy_from_slice(from);
            }
        }
    }
    mako_assets::Image {
        width: (width * columns) as u32,
        height: (height * rows) as u32,
        rgba,
    }
}

/// The six faces of the title panorama. The client jar holds only placeholders: the pictures are
/// objects of the asset index, which the launcher downloads with the game.
fn load_panorama(
    dir: &MinecraftDir,
    packs: &[mako_assets::ResourcePack],
) -> Option<[mako_assets::Image; 6]> {
    let store = dir
        .asset_index_for_version(VERSION_ID)
        .and_then(|index| dir.asset_store(&index))
        .ok()?
        .with_packs(packs.to_vec());
    let mut faces = Vec::with_capacity(6);
    for face in 0..6 {
        let name = format!("minecraft/textures/gui/title/background/panorama_{face}.png");
        match store.read(&name).and_then(|bytes| decode_png(&bytes)) {
            Ok(image) => faces.push(image),
            Err(error) => {
                log::warn!("cannot read the title panorama, the loading screen is flat: {error}");
                return None;
            }
        }
    }
    crate::v774_loading::shrink_panorama(faces.try_into().ok()?)
}

/// The game's own font, from the font JSON in the jar and the unifont files in
/// the asset index. `None` keeps the stand-in font.
fn load_text_font(
    jar: &mut VersionJar,
    dir: &MinecraftDir,
    packs: &[mako_assets::ResourcePack],
) -> Option<Arc<mako_render::McFont>> {
    let started = std::time::Instant::now();
    let store = dir
        .asset_index_for_version(VERSION_ID)
        .and_then(|index| dir.asset_store(&index))
        .ok()
        .map(|store| store.with_packs(packs.to_vec()));
    let mut read = |path: &str| -> Option<Vec<u8>> {
        let name = path.strip_prefix("assets/");
        let from_store = |name: Option<&str>| store.as_ref()?.read(name?).ok();
        if path.ends_with(".json") {
            // Every pack's font file adds to the ones below it. Both lists end with the same
            // packs; the asset index comes first when it has the file itself.
            let assets = store
                .as_ref()
                .zip(name)
                .and_then(|(store, name)| store.read_layers(name).ok())
                .unwrap_or_default();
            let own = jar.read_layers(path).unwrap_or_default();
            let layers = if own.len() > assets.len() {
                own
            } else {
                assets
            };
            return mako_render::mc_font::merge_layers(&layers);
        }
        if font_file_comes_from_assets(path)
            && let Some(bytes) = from_store(name)
        {
            return Some(bytes);
        }
        if let Ok(bytes) = jar.read(path) {
            return Some(bytes);
        }
        from_store(name)
    };
    let font = mako_render::McFont::load(&mut read);
    match &font {
        Some(font) => log::info!(
            "1.21.11 font loaded in {} ms ({:?})",
            started.elapsed().as_millis(),
            font
        ),
        None => log::warn!("cannot read the 1.21.11 font files, text uses the stand-in font"),
    }
    font.map(Arc::new)
}

fn load_language(
    jar: &mut VersionJar,
    dir: &MinecraftDir,
    packs: &[mako_assets::ResourcePack],
) -> std::collections::HashMap<String, String> {
    let store = match dir
        .asset_index_for_version(VERSION_ID)
        .and_then(|index| dir.asset_store(&index))
    {
        Ok(store) => store.with_packs(packs.to_vec()),
        Err(error) => {
            log::warn!("1.21.11 asset index unavailable for chat translations: {error:#}");
            match AssetStore::from_index(br#"{"objects":{}}"#, PathBuf::new()) {
                Ok(store) => store,
                Err(_) => return std::collections::HashMap::new(),
            }
        }
    };
    match read_language_json(jar, &store, "en_us") {
        Ok(language) => language,
        Err(error) => {
            log::warn!("1.21.11 en_us language unavailable, translations render raw: {error:#}");
            std::collections::HashMap::new()
        }
    }
}

/// The three tabs of the Statistics screen from an Award Statistics packet: the entries of the
/// `minecraft:custom` type for General, the item and block types for Items and the entity types
/// for Mobs, named from the registries report. Anything the report cannot name is left out.
fn statistics_data(
    packet: &mako_protocol::v774::hud::clientbound::Statistics,
) -> crate::v774_pause::StatsData {
    use crate::v774_pause::StatsData;
    const REGISTRIES: [&str; 5] = [
        "minecraft:stat_type",
        "minecraft:custom_stat",
        "minecraft:block",
        "minecraft:item",
        "minecraft:entity_type",
    ];
    let Some(path) = mako_assets::MinecraftDir::locate()
        .ok()
        .and_then(|dir| dir.registries_report_path(VERSION_ID))
    else {
        log::warn!("no registries report: the statistics stay unnamed");
        return StatsData::default();
    };
    let names = match mako_world_v774::ReportNames::from_file(&path, &REGISTRIES) {
        Ok(names) => names,
        Err(error) => {
            log::warn!("cannot read the statistic names: {error}");
            return StatsData::default();
        }
    };
    let [types, custom, blocks, items, entities] = names.as_slice() else {
        return StatsData::default();
    };
    crate::v774_pause::stats_from_entries(
        &packet.entries,
        &crate::v774_pause::StatNames {
            types,
            custom,
            blocks,
            items,
            entities,
        },
    )
}

/// The entity type names in id order from the game's registries report: a vanilla server does
/// not send the entity type registry.
pub fn report_entity_types() -> Vec<String> {
    const ENTITY_TYPE: &str = "minecraft:entity_type";
    let Some(path) = mako_assets::MinecraftDir::locate()
        .ok()
        .and_then(|dir| dir.registries_report_path(VERSION_ID))
    else {
        log::warn!("no registries report: entity types stay unnamed");
        return Vec::new();
    };
    match mako_world_v774::ReportNames::from_file(&path, &[ENTITY_TYPE]) {
        Ok(mut names) => names
            .pop()
            .map(|names| {
                (0..names.len())
                    .filter_map(|id| names.name(i32::try_from(id).ok()?).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        Err(error) => {
            log::warn!("cannot read the entity types: {error}");
            Vec::new()
        }
    }
}

/// The registries the game looks names up in that a server never sends. Without the items nobody
/// wears armour or holds anything in third person, and a writable book does not open.
const NAMED: [&str; 5] = [
    "minecraft:item",
    "minecraft:mob_effect",
    "minecraft:potion",
    "minecraft:attribute",
    "minecraft:block",
];

/// Names the registries a server never sends (items, effects, potions, attributes, blocks) from
/// the report.
pub fn fill_static_registries(lookups: &mut RegistryLookups) {
    if NAMED.iter().all(|name| lookups.entries(name) > 0) {
        return;
    }
    let Some(path) = mako_assets::MinecraftDir::locate()
        .ok()
        .and_then(|dir| dir.registries_report_path(VERSION_ID))
    else {
        log::warn!("no registries report: items, effects and potions stay unnamed");
        return;
    };
    fill_from_report(lookups, &path);
}

fn fill_from_report(lookups: &mut RegistryLookups, path: &Path) {
    match mako_world_v774::ReportNames::from_file(path, &NAMED) {
        Ok(reports) => {
            for (registry, names) in NAMED.iter().zip(reports) {
                if lookups.entries(registry) == 0 {
                    let list: Vec<String> = (0..names.len())
                        .map(|id| {
                            i32::try_from(id)
                                .ok()
                                .and_then(|id| names.name(id))
                                .unwrap_or_default()
                                .to_string()
                        })
                        .collect();
                    lookups.set_names(registry, &list);
                }
            }
        }
        Err(error) => log::warn!("cannot read the registry names: {error}"),
    }
}

/// Names the entity types from the report when the session has none.
pub fn fill_entity_types(lookups: &mut RegistryLookups) {
    if lookups.entries("minecraft:entity_type") == 0 {
        lookups.set_names("minecraft:entity_type", &report_entity_types());
    }
}

pub fn spawn_network(
    mut play: PlaySession,
    options: ConnectOptions,
    mut signing: Option<v774_join::ChatSigning>,
    tx: Sender<NetMessage>,
) -> Result<()> {
    // The game answers pings and teleports in packet order, like the vanilla main thread.
    play.reply_from_caller();
    std::thread::Builder::new()
        .name("v774-net".into())
        .spawn(move || {
            let mut chat_order = ChatOrder::default();
            let reason = loop {
                v774_join::apply_refresh(&mut play, signing.as_mut());
                let event = match play.next_event(&options) {
                    Ok(event) => event,
                    Err(error) => break error.to_string(),
                };
                match &event {
                    PlayEvent::PlayerChat(chat) if !chat_order.accept(chat.sender, chat.index) => {
                        break ORDER_ERROR.to_string();
                    }
                    PlayEvent::PlayerInfoUpdate(update) => {
                        for entry in &update.entries {
                            if entry.chat_session.is_some() {
                                chat_order.reset(entry.uuid);
                            }
                        }
                    }
                    PlayEvent::PlayerInfoRemove(remove) => {
                        for uuid in &remove.players {
                            chat_order.reset(*uuid);
                        }
                    }
                    _ => {}
                }
                let dimension_type = match &event {
                    PlayEvent::Joined(login) => Some(login.spawn.dimension_type),
                    PlayEvent::Respawn(respawn) => Some(respawn.spawn.dimension_type),
                    _ => None,
                };
                if let Some(kind) = dimension_type {
                    let ultrawarm = play.configured().dimension_ultrawarm(kind);
                    let sky_light = play.configured().dimension_has_sky_light(kind);
                    if tx.send(NetMessage::Ultrawarm(ultrawarm)).is_err()
                        || tx.send(NetMessage::SkyLight(sky_light)).is_err()
                        || tx.send(NetMessage::DimensionType(kind)).is_err()
                    {
                        break "window closed".to_string();
                    }
                    let dimension = play
                        .configured()
                        .dimension_info(kind)
                        .and_then(|(min_y, height)| Dimension::from_min_y_height(min_y, height));
                    if let Some(dimension) = dimension
                        && tx.send(NetMessage::Dimension(dimension)).is_err()
                    {
                        break "window closed".to_string();
                    }
                }
                if matches!(&event, PlayEvent::Joined(_) | PlayEvent::Reconfigured) {
                    match RegistryLookups::from_session(play.configured()) {
                        Ok(lookups) => {
                            if tx.send(NetMessage::Registries(Box::new(lookups))).is_err() {
                                break "window closed".to_string();
                            }
                        }
                        Err(error) => log::warn!("cannot read the registries: {error}"),
                    }
                    if let Some(registry) = play.configured().registry("minecraft:chat_type")
                        && tx
                            .send(NetMessage::ChatTypes(chat_formats(registry)))
                            .is_err()
                    {
                        break "window closed".to_string();
                    }
                }
                if tx.send(NetMessage::Event(Box::new(event))).is_err() {
                    break "window closed".to_string();
                }
            };
            play.close();
            let _ = tx.send(NetMessage::Closed(reason));
        })
        .context("cannot start the network thread")?;
    Ok(())
}

// The server does not compare component hashes: it is authoritative for the
// player inventory and resends any slot the click changed.
/// The wood of a sign block state name (`minecraft:birch_wall_sign[...]` is `birch`), empty for any
/// other block.
fn sign_wood(name: &str) -> String {
    let base = name.split('[').next().unwrap_or(name);
    let base = base.strip_prefix("minecraft:").unwrap_or(base);
    for suffix in ["_wall_hanging_sign", "_hanging_sign", "_wall_sign", "_sign"] {
        if let Some(wood) = base.strip_suffix(suffix) {
            return wood.to_owned();
        }
    }
    String::new()
}

pub fn hashed(slot: &Slot) -> Option<HashedSlot> {
    if slot.is_empty() {
        return None;
    }
    Some(HashedSlot {
        item_id: slot.item_id,
        item_count: slot.count,
        components: Vec::new(),
        remove_components: Vec::new(),
    })
}

fn refresh_millihertz(window: &Window) -> Option<u32> {
    window
        .current_monitor()
        .or_else(|| window.available_monitors().next())
        .and_then(|monitor| monitor.refresh_rate_millihertz())
}

impl Game {
    fn open_graphics(&mut self, event_loop: &ActiveEventLoop) -> Result<Gfx> {
        let (width, height) = self
            .frame_stats
            .as_ref()
            .and_then(|stats| stats.window)
            .unwrap_or((1280, 720));
        #[cfg(feature = "dev")]
        let (width, height) = self
            .shots
            .as_ref()
            .map_or((width, height), |shots| shots.window);
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title(format!("Mako Client {VERSION_ID} - {}", self.target_name))
                        .with_inner_size(PhysicalSize::new(width, height)),
                )
                .context("cannot create window")?,
        );
        let mut renderer = self.open_renderer(&window)?;
        self.install(&mut renderer);
        Ok(Gfx { window, renderer })
    }

    /// Opens the GPU on the first backend that starts, with the 1.21.11
    /// block atlas.
    fn open_renderer(&self, window: &Arc<Window>) -> Result<Renderer> {
        let size = window.inner_size();
        let mut failure = None;
        let mut opened = None;
        mako_render::request_gpu_timing(self.frame_stats.is_some());
        for backends in mako_render::backend_candidates() {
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
            match pollster::block_on(Renderer::connect(
                &instance,
                surface,
                (size.width, size.height),
                self.options.vsync,
                refresh_millihertz(window),
            )) {
                Ok(gpu) => {
                    opened = Some(gpu);
                    break;
                }
                Err(error) => {
                    log::warn!("cannot start the {backends:?} renderer: {error}");
                    failure = Some(error.into());
                }
            }
        }
        let gpu = match (opened, failure) {
            (Some(gpu), _) => gpu,
            (None, Some(error)) => return Err(error),
            (None, None) => bail!("no graphics backend is available"),
        };
        Ok(Renderer::from_opened(gpu, &self.assets.atlas)?)
    }

    /// Uploads everything the 1.21.11 world, HUD and screens draw with.
    fn install(&mut self, renderer: &mut Renderer) {
        renderer.set_v774(true);
        renderer.set_low_latency(self.options.low_latency);
        renderer.set_cloud_settings(cloud_settings(&self.options));
        renderer.ui_mut().set_mc_font(self.assets.text_font.clone());
        if self.frame_stats.is_some() {
            renderer.track_presents();
            renderer.set_gpu_timing(std::env::var_os("MAKO_GPU_TIMING").is_none_or(|v| v != "0"));
            log::info!("gpu timing: {}", renderer.gpu_timing_mode().name());
        }
        renderer
            .world_mut()
            .set_tile_table(self.assets.tiles.clone());
        renderer.set_block_animations(mako_assets::Animator::new(self.assets.animations.clone()));
        renderer.set_render_distance(Some(self.render_distance));
        renderer.set_brightness(self.options.gamma);
        self.assets.sprites.upload(renderer);
        self.assets.locator.upload(renderer);
        self.hud.locator.set_sprites(self.assets.locator.clone());
        self.assets.containers.upload(renderer);
        if let Some(glint) = &self.assets.glint
            && !renderer.set_glint_texture(glint)
        {
            log::warn!("the glint texture was rejected, enchanted items show no glint");
        }
        if !renderer.set_particle_sheet(&self.assets.particle_sheet) {
            log::warn!("the particle sheet was rejected, effect particles are hidden");
        }
        if let Some((rain, snow)) = &self.assets.weather_textures
            && !renderer.set_weather_textures(rain, snow)
        {
            log::warn!("the rain and snow textures were rejected, weather is not drawn");
        }
        // The title screen loads its own again when this game gives the window back.
        if let Some(faces) = &self.assets.panorama
            && !renderer.set_panorama_textures(faces)
        {
            log::warn!("the title panorama was rejected");
        }
        if let Some(underwater) = &self.assets.underwater
            && !renderer.set_water_overlay_texture(underwater)
        {
            log::warn!("the underwater overlay texture was rejected, it is not drawn");
        }
        if !renderer.write_entity_v774_texture(
            entities::shadow_slot(),
            [entities::SHADOW_CELL; 2],
            &self.assets.shadow,
        ) {
            log::warn!("the ground shadow texture was rejected");
        }
        for (slot, tex_size, rgba) in &self.assets.entity_textures {
            if !renderer.write_entity_v774_texture(*slot, *tex_size, rgba) {
                log::warn!("entity texture cell {slot} rejected");
            }
        }
        let default_skin = |slot: u16| {
            self.assets
                .entity_textures
                .iter()
                .find(|(cell, _, _)| *cell == slot)
                .map(|(_, [width, height], rgba)| mako_assets::Image {
                    width: *width,
                    height: *height,
                    rgba: rgba.clone(),
                })
        };
        if let (Some(steve), Some(alex)) = (
            default_skin(entities::steve_slot()),
            default_skin(entities::alex_slot()),
        ) {
            self.server_hud.heads.set_defaults(&steve, &alex);
        }
        for (index, skin) in &self.assets.default_faces {
            self.server_hud.heads.set_default_skin(*index, skin);
        }
        if let Some(fire) = &mut self.assets.fire {
            fire.reset();
        }
        if let Some(mask) = &self.assets.cloud_mask {
            if !renderer.set_cloud_texture(mask) {
                log::warn!("the cloud texture is not 256x256, clouds are not drawn");
            }
            renderer.set_cloud_layer(Some(mako_render::clouds::MODERN_LAYER));
        }
        if let Some((sun, moon)) = &self.assets.celestial
            && !renderer.set_sky_textures(sun, moon)
        {
            log::warn!("the sun and moon textures were rejected, they are not drawn");
        }
        renderer.set_screen_overlay_textures(&[
            self.assets
                .fire
                .as_ref()
                .map(|fire| fire.overlay_strip().clone()),
            None,
            self.assets.portal_strip.clone(),
            self.assets.vignette.clone(),
        ]);
        if let Some(freeze) = &self.assets.freeze_overlay {
            renderer.set_freeze_overlay_texture(freeze);
        }
        if let Some(spyglass) = &self.assets.spyglass {
            renderer.set_spyglass_texture(spyglass);
        }
        if let Some(nausea) = &self.assets.nausea {
            renderer.set_nausea_texture(nausea);
        }
        self.camera_overlays = Default::default();
        renderer.set_camera_overlay_texture(None);
        self.entities.set_flames(self.assets.fire.is_some());
        if let Some(font) = &self.assets.label_font {
            if renderer.set_label_font(font) {
                self.server_hud.tags.set_font(font);
                self.sign_text.set_font(font);
                self.displays.set_font(font);
            } else {
                log::warn!("{LABEL_FONT} is not a 128x128 glyph sheet; name tags stay hidden");
            }
        }
    }

    /// Without Raw Input the view turns by how far the system moves the cursor, which
    /// takes its acceleration with it. Where the cursor cannot be put back to the middle
    /// (Wayland), raw motion stays.
    fn start_cursor_look(&self) -> bool {
        let Some(gfx) = &self.gfx else {
            return false;
        };
        !self.options.modern.on(Setting::RawInput)
            && gfx.window.set_cursor_grab(CursorGrabMode::Confined).is_ok()
            && gfx.window.set_cursor_position(self.window_middle()).is_ok()
    }

    fn window_middle(&self) -> PhysicalPosition<f64> {
        let (width, height) = self.gfx.as_ref().map_or((0, 0), |gfx| gfx.renderer.size());
        PhysicalPosition::new(f64::from(width / 2), f64::from(height / 2))
    }

    fn turn_view(&mut self, dx: f64, dy: f64) {
        if self.pause.is_open() {
            return;
        }
        if self.freecam {
            self.camera.rotate(dx as f32, dy as f32);
        } else {
            // Through a spyglass the mouse turns an eighth as fast (Minecraft Wiki).
            let slow = if self.perspective.is_first() && self.local.scoping() {
                0.125
            } else {
                1.0
            };
            let (yaw, pitch) = self.controls.look(dx * slow, dy * slow);
            self.local.turn(yaw, pitch);
        }
    }

    fn set_grab(&mut self, grab: bool) {
        if grab {
            self.set_fullscreen(self.options.fullscreen);
            let held: Vec<Bind> = self.held_keys.iter().map(|k| Bind::Key(*k)).collect();
            self.controls.resume(&held, Instant::now());
        }
        if !grab {
            // Vanilla lets go of every key when a screen opens: an item in use
            // is released on the next tick.
            self.local.release_use();
            self.mod_hud.release();
        }
        let Some(gfx) = &self.gfx else {
            return;
        };
        if grab {
            let cursor_look = self.start_cursor_look();
            let result = if cursor_look {
                Ok(())
            } else {
                gfx.window
                    .set_cursor_grab(CursorGrabMode::Locked)
                    .or_else(|_| gfx.window.set_cursor_grab(CursorGrabMode::Confined))
            };
            if result.is_ok() {
                self.cursor_look = cursor_look;
                gfx.window.set_cursor_visible(false);
                self.grabbed = true;
            }
        } else {
            let _ = gfx.window.set_cursor_grab(CursorGrabMode::None);
            gfx.window.set_cursor_visible(true);
            self.grabbed = false;
            self.server_hud.tab_held = false;
            self.controls.clear();
            self.local.release_attack(&mut self.outgoing);
        }
    }

    fn inventory_click(&mut self, button: MouseButton) {
        self.inventory_press(button);
        self.bundle_after_click();
    }

    fn inventory_press(&mut self, button: MouseButton) {
        let button = match button {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            _ => return,
        };
        let Some(gfx) = &self.gfx else {
            return;
        };
        let (width, height) = gfx.renderer.size();
        let scale = crate::hud::scale_for(width, height, self.options.gui_scale);
        let logical = (self.cursor.0 / scale, self.cursor.1 / scale);
        let size = (width as f32 / scale, height as f32 / scale);
        if self.containers.is_open(&self.world.inventory) {
            if button == 1
                && let Some(screen) = self.containers.book_screen()
                && self.recipe_book.press_right(logical, size, screen) == Press::Handled
            {
                return;
            }
            if button == 0
                && let Some(screen) = self.containers.book_screen()
            {
                let container_id = self
                    .world
                    .inventory
                    .open_container
                    .as_ref()
                    .map_or(0, |open| open.id);
                let ctx = crate::v774_recipe_book::Ctx {
                    inventory: &self.world.inventory,
                    lookups: &self.world.registries,
                    items: &self.assets.items,
                    language: self.chat.lang(),
                };
                let pressed =
                    self.recipe_book
                        .press(logical, size, screen, container_id, self.shift, &ctx);
                self.send_book_packets();
                self.containers.set_book_open(self.recipe_book.is_open());
                if pressed == Press::Handled {
                    return;
                }
            }
            let player = self.container_player();
            let packets = self.containers.press(
                &mut self.world.inventory,
                &self.assets.items,
                &self.assets.containers,
                logical,
                size,
                button,
                self.shift,
                player,
            );
            self.container_packets(packets);
            return;
        }
        let table = table_open(&self.world.inventory);
        let layout = self.recipe_book.layout(size.0);
        if button == 1 {
            let screen = if table {
                Screen::Table
            } else {
                Screen::Inventory
            };
            if self.recipe_book.press_right(logical, size, screen) == Press::Handled {
                return;
            }
        }
        if button == 0 {
            let container_id = self
                .world
                .inventory
                .open_container
                .as_ref()
                .filter(|_| table)
                .map_or(0, |open| open.id);
            let screen = if table {
                Screen::Table
            } else {
                Screen::Inventory
            };
            let ctx = crate::v774_recipe_book::Ctx {
                inventory: &self.world.inventory,
                lookups: &self.world.registries,
                items: &self.assets.items,
                language: self.chat.lang(),
            };
            let pressed =
                self.recipe_book
                    .press(logical, size, screen, container_id, self.shift, &ctx);
            self.send_book_packets();
            if pressed == Press::Handled {
                return;
            }
        }
        let menu = Self::menu_slot_under(logical, size, layout, table);
        let packets = self.containers.menu_press(
            &mut self.world.inventory,
            &self.assets.items,
            menu,
            button,
            self.shift,
        );
        for packet in packets {
            self.send_click(&packet);
        }
    }

    /// The menu slot of the player inventory or crafting table screen under
    /// `logical`: a menu index, `OUTSIDE_WINDOW` beside the panel, -1 on bare panel.
    fn menu_slot_under(logical: (f32, f32), size: (f32, f32), layout: f32, table: bool) -> i16 {
        let slot = if table {
            table_slot_at(logical, layout, size.1)
        } else {
            inventory_slot_at(logical, layout, size.1)
        };
        if let Some(slot) = slot {
            return slot;
        }
        let (left, top) = crate::v774_hud::inventory_origin(layout, size.1);
        let inside = logical.0 >= left
            && logical.0 < left + crate::v774_hud::INV_PANEL_WIDTH
            && logical.1 >= top
            && logical.1 < top + crate::v774_hud::INV_PANEL_HEIGHT;
        if inside { -1 } else { OUTSIDE_WINDOW }
    }

    /// A mouse button went up on the inventory or crafting screen.
    fn inventory_release(&mut self, button: MouseButton) {
        let button = match button {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            _ => return,
        };
        let Some(gfx) = &self.gfx else {
            return;
        };
        let (width, height) = gfx.renderer.size();
        let scale = crate::hud::scale_for(width, height, self.options.gui_scale);
        let logical = (self.cursor.0 / scale, self.cursor.1 / scale);
        let size = (width as f32 / scale, height as f32 / scale);
        if self.containers.is_open(&self.world.inventory) {
            let packets = self.containers.release_click(
                &mut self.world.inventory,
                &self.assets.items,
                button,
                self.shift,
            );
            self.container_packets(packets);
            return;
        }
        let table = table_open(&self.world.inventory);
        let layout = self.recipe_book.layout(size.0);
        let slot = Self::menu_slot_under(logical, size, layout, table);
        let packets = self.containers.menu_release(
            &mut self.world.inventory,
            &self.assets.items,
            slot,
            button,
            self.shift,
        );
        for packet in packets {
            self.send_click(&packet);
        }
    }

    /// The pointer moved on the inventory or crafting screen: slots a drag passes over.
    fn inventory_drag(&mut self) {
        let Some(gfx) = &self.gfx else {
            return;
        };
        let (width, height) = gfx.renderer.size();
        let scale = crate::hud::scale_for(width, height, self.options.gui_scale);
        let logical = (self.cursor.0 / scale, self.cursor.1 / scale);
        let size = (width as f32 / scale, height as f32 / scale);
        if self.containers.is_open(&self.world.inventory) {
            self.containers
                .drag_over(&self.world.inventory, &self.assets.items);
            return;
        }
        let table = table_open(&self.world.inventory);
        let layout = self.recipe_book.layout(size.0);
        let slot = Self::menu_slot_under(logical, size, layout, table);
        self.containers
            .menu_drag(&self.world.inventory, &self.assets.items, slot);
    }

    /// Sends a menu click; one that throws a stack out swings the arm first.
    fn send_click(&mut self, click: &ContainerClick) {
        self.bundle_before_click(click);
        if swings(click) {
            self.send(&SwingArm { hand: 0 }, "a swing");
            self.hand.swing(false);
            self.entities.own_event(MotionEvent::Swing);
        }
        self.send(click, "a container click");
    }

    /// The menu slot of the inventory or crafting screen under the mouse.
    fn inventory_hover(&self) -> i16 {
        let (size, cursor) = self.gui_geometry();
        let table = table_open(&self.world.inventory);
        let layout = self.recipe_book.layout(size.0);
        Self::menu_slot_under(cursor, size, layout, table)
    }

    fn menu_input(&self, bind: Bind) -> BoundInput {
        BoundInput::of(bind, &self.options.keys, &self.options.modern)
    }

    /// A hotbar, off hand, pick block or drop key over a slot of the inventory
    /// or crafting screen.
    fn inventory_key(&mut self, code: KeyCode) -> bool {
        let input = self.menu_input(Bind::Key(code));
        if input.is_none() {
            return false;
        }
        let hover = self.inventory_hover().max(-1);
        let creative = self.local.game_mode() == GAME_MODE_CREATIVE;
        let click = self.containers.menu_key(
            &mut self.world.inventory,
            &self.assets.items,
            hover,
            input,
            0,
            self.ctrl,
            creative,
        );
        match click {
            Some(packet) => {
                self.send_click(&packet);
                true
            }
            None => false,
        }
    }

    /// A mouse button past left and right on a survival menu screen.
    fn menu_extra_button(&mut self, button: MouseButton, pressed: bool) {
        let Some(bind @ Bind::Mouse(index)) = Bind::mouse(button) else {
            return;
        };
        let input = self.menu_input(bind);
        let hover = if self.containers.is_open(&self.world.inventory) {
            self.containers.pointer_slot()
        } else {
            self.inventory_hover()
        };
        let button = index as i8;
        let click = if pressed {
            let creative = self.local.game_mode() == GAME_MODE_CREATIVE;
            self.containers.extra_press(
                &mut self.world.inventory,
                &self.assets.items,
                hover,
                input,
                button,
                creative,
            )
        } else {
            self.containers.extra_release(
                &mut self.world.inventory,
                &self.assets.items,
                hover,
                input,
                button,
            )
        };
        if let Some(packet) = click {
            self.send_click(&packet);
        }
    }

    /// Leaves the inventory or crafting screen; the server hands the crafting
    /// grid back to the inventory.
    fn close_inventory(&mut self) {
        if !self.inventory_open {
            return;
        }
        let container_id = self
            .world
            .inventory
            .open_container
            .as_ref()
            .map_or(0, |open| open.id);
        self.send(&CloseContainer { container_id }, "a container close");
        self.experience_screen_closing(container_id);
        self.world
            .inventory
            .close_container(&ClosedContainer { container_id });
        self.containers.close();
        self.bundle_close();
        self.recipe_book.screen_closed();
        self.inventory_open = false;
    }

    /// Closing an anvil or an enchanting table brings the experience bar back for a moment.
    fn experience_screen_closing(&mut self, container_id: i32) {
        if let Some(open) = &self.world.inventory.open_container
            && (container_id == 0 || open.id == container_id)
            && matches!(
                MenuKind::from_id(open.kind),
                Some(MenuKind::Anvil | MenuKind::Enchantment)
            )
        {
            self.hud.locator.experience_screen_closed();
        }
    }

    fn container_player(&self) -> PlayerView {
        PlayerView {
            xp_level: self.local.xp_level(),
            creative: self.local.game_mode() == GAME_MODE_CREATIVE,
        }
    }

    /// Sends what a container screen asked for; `Close` leaves the screen.
    fn container_packets(&mut self, packets: Vec<ContainerPacket>) {
        for packet in packets {
            if let ContainerPacket::Click(click) = &packet {
                self.bundle_before_click(click);
            }
            if let ContainerPacket::Close(_) = packet {
                self.close_inventory();
                self.set_grab(true);
            } else if let Some(net) = &self.net
                && let Err(error) = packet.send(&net.sender)
            {
                log::warn!("cannot send a container packet: {error}");
            }
        }
    }

    fn container_changed(&mut self) {
        if let Some(packet) = self.containers.sync(
            &self.world.inventory,
            &self.world.registries,
            &self.assets.items,
            self.chat.lang(),
        ) {
            self.container_packets(vec![packet]);
        }
    }

    fn creative_click(&mut self, button: MouseButton, pressed: bool) {
        let Some(bind @ Bind::Mouse(index)) = Bind::mouse(button) else {
            return;
        };
        let input = self.menu_input(bind);
        let (size, cursor) = self.gui_geometry();
        let Some(creative) = &mut self.creative else {
            return;
        };
        if index > 1 {
            let writes = creative.extra_button(
                cursor,
                size,
                index,
                input,
                pressed,
                self.shift,
                &mut self.world.inventory,
                &self.assets.items,
            );
            self.creative_writes(writes);
            return;
        }
        let button = index as i8;
        if pressed && self.shift {
            self.bundle_before_move();
        }
        let Some(creative) = &mut self.creative else {
            return;
        };
        let inventory = &mut self.world.inventory;
        let writes = if pressed {
            let double = creative.double_click(cursor, size, button);
            creative.press(
                cursor,
                size,
                button,
                self.shift,
                double,
                inventory,
                &self.assets.items,
            )
        } else {
            creative.release(
                cursor,
                size,
                button,
                self.shift,
                inventory,
                &self.assets.items,
            )
        };
        self.creative_writes(writes);
        if pressed {
            self.bundle_after_click();
        }
    }

    /// Sends what the creative screen wrote; a stack thrown out swings the arm first.
    fn creative_writes(&mut self, writes: crate::v774_creative::Writes) {
        for (slot, item) in writes {
            if slot == crate::v774_creative::DROP_SLOT {
                self.send(&SwingArm { hand: 0 }, "a swing");
                self.hand.swing(false);
                self.entities.own_event(MotionEvent::Swing);
            }
            self.send(&SetCreativeModeSlot { slot, item }, "a creative slot");
        }
    }

    /// The creative screen's bound keys on the slot under the mouse.
    fn creative_key(&mut self, code: KeyCode) -> bool {
        let input = self.menu_input(Bind::Key(code));
        if input.is_none() {
            return false;
        }
        let (size, cursor) = self.gui_geometry();
        let Some(creative) = &mut self.creative else {
            return false;
        };
        let writes = creative.slot_key(
            cursor,
            size,
            input,
            self.ctrl,
            &mut self.world.inventory,
            &self.assets.items,
        );
        match writes {
            Some(writes) => {
                self.creative_writes(writes);
                true
            }
            None => false,
        }
    }

    fn drain_network(&mut self, event_loop: &ActiveEventLoop) {
        for _ in 0..MAX_EVENTS_PER_FRAME {
            let Some(net) = &self.net else {
                return;
            };
            match net.rx.try_recv() {
                Ok(NetMessage::Event(event)) => {
                    self.debug.frames.count_rx();
                    // The shot harness builds the oracle's world on the client only; our hosted
                    // server has air there and would take the dug block away at the first click.
                    #[cfg(feature = "dev")]
                    if self.shots.is_some() && matches!(*event, PlayEvent::BlockUpdate(_)) {
                        continue;
                    }
                    self.apply(*event);
                }
                Ok(NetMessage::Dimension(dimension)) => self.reset_world(dimension),
                Ok(NetMessage::Ultrawarm(flag)) => self.ultrawarm = flag,
                Ok(NetMessage::SkyLight(flag)) => self.world.set_has_sky_light(flag),
                Ok(NetMessage::DimensionType(kind)) => self.dimension_type = kind,
                Ok(NetMessage::Registries(lookups)) => {
                    self.world.registries = *lookups;
                    fill_entity_types(&mut self.world.registries);
                    fill_static_registries(&mut self.world.registries);
                    #[cfg(feature = "dev")]
                    if let Some(shots) = &self.shots {
                        self.world
                            .registries
                            .set_names("minecraft:entity_type", &shots.entity_type_names());
                        for (registry, names) in [
                            (
                                "minecraft:cat_variant",
                                &crate::v774_shots::CAT_VARIANTS[..],
                            ),
                            (
                                "minecraft:wolf_variant",
                                &crate::v774_shots::WOLF_VARIANTS[..],
                            ),
                            (
                                "minecraft:frog_variant",
                                &crate::v774_shots::FROG_VARIANTS[..],
                            ),
                        ] {
                            let names: Vec<String> =
                                names.iter().map(|n| format!("minecraft:{n}")).collect();
                            self.world.registries.set_names(registry, &names);
                        }
                        // The data pack registries the tooltips name (trims, banner patterns,
                        // instruments, jukebox songs), in the order the real server sent them.
                        if let Ok(registries) = serde_json::from_slice::<
                            std::collections::HashMap<String, Vec<String>>,
                        >(include_bytes!(
                            "../../mako-difftest/traces/1.21.11-tooltips/registry-names.json"
                        )) {
                            for (registry, names) in registries {
                                if self.world.registries.entries(&registry) == 0 {
                                    self.world.registries.set_names(&registry, &names);
                                }
                            }
                        }
                        // The hosted world does not send the enchantments; the oracle's own
                        // registry order stands in so the harness can name an offer's clue.
                        if self.world.registries.entries("minecraft:enchantment") == 0
                            && let Ok(names) =
                                serde_json::from_slice::<Vec<String>>(include_bytes!(
                                    "../../mako-difftest/traces/1.21.11-inventory/enchantments.json"
                                ))
                        {
                            self.world
                                .registries
                                .set_names("minecraft:enchantment", &names);
                        }
                    }
                    #[cfg(feature = "dev")]
                    if self.shots.is_some()
                        && self
                            .world
                            .registries
                            .tag("minecraft:banner_pattern", "minecraft:no_item_required")
                            .is_none()
                    {
                        // The oracle's banner pattern registry and tags stand in for what the
                        // hosted world does not send, so the loom lists its patterns.
                        if let Ok(patterns) =
                            serde_json::from_slice::<serde_json::Value>(include_bytes!(
                                "../../mako-difftest/traces/1.21.11-inventory/banner_patterns.json"
                            ))
                        {
                            let registry = &mut self.world.registries;
                            let names: Vec<String> = patterns["names"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|n| n.as_str().map(str::to_string))
                                .collect();
                            if registry.entries("minecraft:banner_pattern") == 0 {
                                registry.set_names("minecraft:banner_pattern", &names);
                            }
                            for (tag, ids) in patterns["tags"].as_object().into_iter().flatten() {
                                let ids: Vec<i32> = ids
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|i| i.as_i64().map(|i| i as i32))
                                    .collect();
                                registry.set_tag("minecraft:banner_pattern", tag, &ids);
                            }
                        }
                    }
                    self.containers.set_lookups(&self.world.registries);
                    self.weather.forget_biomes();
                    self.music_places = Places::new(&self.world.registries);
                }
                Ok(NetMessage::ChatTypes(formats)) => self.chat.set_chat_formats(formats),
                Ok(NetMessage::Closed(reason)) => {
                    if self.singleplayer {
                        self.leave_world();
                        if let Some(worlds) = &mut self.worlds {
                            worlds.show_error(format!("The world closed: {reason}"));
                        }
                        return;
                    }
                    if self.shell {
                        self.exit = Some(Exit::Menu(Some(reason.to_string())));
                    } else {
                        self.failure = Some(anyhow!("the 1.21.11 connection ended: {reason}"));
                        event_loop.exit();
                    }
                    return;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    if self.singleplayer {
                        self.leave_world();
                        return;
                    }
                    self.finish(event_loop, Exit::Menu(Some("Connection lost".into())));
                    return;
                }
            }
        }
    }

    fn reset_world(&mut self, dimension: Dimension) {
        self.cracks.clear();
        self.world.reset(dimension);
        self.entities.clear();
        self.banners.clear();
        self.maps.clear();
        self.map_draw.clear();
        self.map_preview = None;
        self.loom_flags = u64::MAX;
        self.stand_shown = -2;
        self.lids.clear();
        self.signs.clear();
        self.skulls.clear();
        self.block_things.clear();
        self.dirty.clear();
        self.weather.clear();
        if let Some(gfx) = &mut self.gfx {
            gfx.renderer.set_rain_columns(&[], 0);
            gfx.renderer.set_bolts(&[]);
            gfx.renderer.world_mut().clear();
        }
    }

    fn set_render_distance(&mut self, chunks: i32) {
        self.server_distance = u32::try_from(chunks)
            .unwrap_or(DEFAULT_RENDER_DISTANCE)
            .max(2);
        self.apply_render_distance();
    }

    fn apply_render_distance(&mut self) {
        let option = u32::from(v774_settings::render_distance(&self.options));
        let chunks = self.server_distance.min(option);
        if chunks == self.render_distance {
            return;
        }
        self.render_distance = chunks;
        if let Some(gfx) = &mut self.gfx {
            gfx.renderer.set_render_distance(Some(chunks));
        }
    }

    fn apply(&mut self, event: PlayEvent) {
        self.apply_hurt(&event);
        if let PlayEvent::PlayerCombatKill(kill) = &event {
            let spans = crate::v774_chat::flatten(&kill.message, self.chat.lang());
            self.death.set_message(spans);
        }
        let died = self.death.apply_event(&event);
        // A server that skips the death screen gets the respawn at once.
        if let Some(command) = self.death.take_immediate() {
            self.outgoing.push(Outgoing::Command(command));
        } else if died {
            self.score_death();
            self.close_screens_for_death();
            self.set_grab(false);
        }
        if let PlayEvent::Position(sync) = &event
            && self.freecam
        {
            self.teleport(sync);
            return;
        }
        if let PlayEvent::EntityMotion(motion) = &event {
            self.world.entities.set_velocity(motion);
        }
        if let PlayEvent::Position(sync) = &event
            && self.loading.waits_for_placement()
        {
            let in_air = self.in_loaded_air(sync.position);
            self.loading.placed(in_air);
        }
        if let PlayEvent::Experience(experience) = &event {
            self.hud.locator.experience(experience.progress);
        }
        let slept = self.local.sleeping();
        let before = (matches!(event, PlayEvent::Position(_))
            && self.local.is_positioned()
            && !self.loading.is_open())
        .then(|| self.before_correction());
        let consumed = self.local.apply_event(&event, &mut self.outgoing);
        if let Some(before) = before {
            self.log_correction(before);
        }
        // The score may arrive after the death it belongs to.
        if let PlayEvent::SetEntityData(data) = &event
            && data.entity_id == self.local.entity_id()
            && self.death.is_dead()
        {
            self.score_death();
        }
        if slept != self.local.sleeping() {
            // The cursor is free for the "Leave Bed" button, and comes back to the game only
            // when no screen wants it.
            if !slept {
                self.set_grab(false);
            } else if !self.screen_wants_mouse() {
                self.set_grab(true);
            }
        }
        if consumed {
            return;
        }
        match event {
            PlayEvent::Joined(login) => {
                self.hud.locator.clear();
                self.world.inventory.new_player();
                self.chat
                    .set_enforce_secure_chat(login.enforces_secure_chat);
                #[cfg_attr(not(feature = "dev"), allow(unused_mut))]
                let mut unverified = !self.singleplayer && !login.enforces_secure_chat;
                #[cfg(feature = "dev")]
                if let Some(shots) = &self.shots {
                    unverified = shots.unverified_toast();
                }
                if unverified {
                    self.advancements.unverified_chat(self.chat.lang());
                }
                log::info!(
                    "joined {}: entity {}, view distance {}",
                    self.target_name,
                    login.entity_id,
                    login.view_distance
                );
                self.set_render_distance(login.view_distance);
                self.local
                    .join(login.entity_id, login.spawn.game_mode, login.hardcore);
                (self.seen_mode, self.previous_mode) =
                    spawn_modes(login.spawn.game_mode, login.spawn.previous_game_mode);
                self.spectator_menu.close();
                self.local.set_ultrawarm(self.ultrawarm);
                self.loading.begin(Instant::now(), LoadingBackdrop::Plain);
                self.local.begin_loading();
                self.dimension_name = login.spawn.dimension.clone();
                self.flat_world = login.spawn.flat;
                #[cfg(feature = "dev")]
                if let Some(shots) = &mut self.shots {
                    shots.joined(&self.player.name);
                }
            }
            PlayEvent::MapItemData(packet) => {
                self.entities.note_map(packet.map_id);
                self.maps.apply(&packet);
            }
            PlayEvent::ViewDistance(chunks) => self.set_render_distance(chunks),
            PlayEvent::Time(time) => {
                // Keep our own count unless the server's is off by more than a few ticks.
                if (time.world_age as f64 - self.game_ticks).abs() > 3.0 {
                    self.game_ticks = time.world_age as f64;
                }
                self.world_day = Some(time.time_of_day.unsigned_abs() / DAY_TICKS);
                if time.tick_day_time {
                    self.day.set(time.time_of_day);
                } else {
                    self.day = DayClock::fixed(time.time_of_day);
                }
            }
            PlayEvent::Chunk(chunk) => match self.world.load_chunk(&chunk) {
                Ok(()) => self.mark_column(chunk.x, chunk.z),
                Err(error) => log::warn!("bad chunk {} {}: {error}", chunk.x, chunk.z),
            },
            PlayEvent::ChunkBiomes(packet) => {
                for (x, z) in self.world.apply_chunk_biomes(&packet) {
                    self.mark_column(x, z);
                }
            }
            PlayEvent::Unload(unload) => {
                if self.world.unload(unload.x, unload.z) {
                    self.drop_column(unload.x, unload.z);
                }
            }
            PlayEvent::AcknowledgeBlockChange(sequence) => {
                for at in self
                    .local
                    .acknowledge_block_changes(&mut self.world, sequence)
                {
                    self.mark_block(at[0], at[1], at[2]);
                }
            }
            PlayEvent::BlockUpdate(update)
                if self.local.hold_block_update(
                    [update.location.x, update.location.y, update.location.z],
                    update.block_state as mako_world_v774::BlockState,
                ) => {}
            PlayEvent::BlockUpdate(update) => {
                if let Ok(true) = self.world.apply_block_update(&update) {
                    let at = update.location;
                    self.mark_block(at.x, at.y, at.z);
                }
            }
            PlayEvent::SectionBlocksUpdate(update) => {
                if self.world.apply_section_blocks_update(&update) > 0 {
                    let section = update.section;
                    self.mark_section_with_neighbours(SectionPos {
                        x: section.x,
                        y: section.y,
                        z: section.z,
                    });
                }
            }
            PlayEvent::LightUpdate(update) => {
                if let Ok(true) = self.world.apply_light_update(&update) {
                    let dimension = self.world.dimension;
                    dirty::mark_light(
                        &mut self.dirty,
                        (update.chunk_x, update.chunk_z),
                        dimension.light_update_section_ys(&update.light),
                        (dimension.min_section_y(), dimension.sections() as i32),
                        |x, z| self.world.column(x, z).is_some(),
                    );
                }
            }
            PlayEvent::PluginMessage(message) => {
                for reply in self.mod_hud.plugin_message(&message.channel, &message.data) {
                    self.send(&reply, "plugin message");
                }
                self.restyle();
            }
            PlayEvent::Reconfigured => {
                self.hud.locator.clear();
                self.mod_hud.leave_server();
                self.restyle();
            }
            PlayEvent::SpawnPosition(spawn) => {
                let at = spawn.global_pos.block_pos();
                self.spawn = Some((spawn.global_pos.dimension.clone(), [at.x, at.y, at.z]));
            }
            PlayEvent::Respawn(respawn) => {
                self.world.inventory.new_player();
                self.mod_hud.respawned();
                self.hud.locator.respawned();
                self.dimension_name = respawn.spawn.dimension.clone();
                log::info!(
                    "respawn: dimension {} type {} game mode {} kept {:#04x} flat {}",
                    respawn.spawn.dimension,
                    respawn.spawn.dimension_type,
                    respawn.spawn.game_mode,
                    respawn.copy_metadata,
                    respawn.spawn.flat
                );
                self.dirty.clear();
                self.particles.clear();
                self.effects.clear();
                self.level_events.clear();
                self.sounds.stop_all_records();
                self.music.dimension_changed(&self.sounds);
                self.weather.clear();
                let entity_id = self.local.entity_id();
                let hardcore = self.local.hardcore();
                self.local.respawn(
                    entity_id,
                    respawn.spawn.game_mode,
                    hardcore,
                    respawn.copy_metadata,
                );
                (self.seen_mode, self.previous_mode) =
                    spawn_modes(respawn.spawn.game_mode, respawn.spawn.previous_game_mode);
                self.local.set_ultrawarm(self.ultrawarm);
                self.flat_world = respawn.spawn.flat;
                let backdrop = LoadingBackdrop::for_change(
                    Some(self.dimension_name.as_str()),
                    &respawn.spawn.dimension,
                );
                self.loading.begin(Instant::now(), backdrop);
                self.local.begin_loading();
                self.dimension_name = respawn.spawn.dimension.clone();
                if let Some(container_id) = self.death.take_window() {
                    self.send(&CloseContainer { container_id }, "a container close");
                    self.world
                        .inventory
                        .close_container(&ClosedContainer { container_id });
                }
            }
            PlayEvent::Chat {
                text,
                content,
                action_bar,
            } => {
                log::info!("chat: {text}");
                self.chat.system(&content, action_bar, Instant::now());
            }
            PlayEvent::PlayerChat(chat) => {
                log::info!("chat: {}", chat.plain_text());
                self.chat.player_chat(chat.as_ref(), Instant::now());
            }
            PlayEvent::ContainerSetContent(content) => {
                self.world.inventory.apply_content(&content);
                self.container_changed();
            }
            PlayEvent::ContainerSetSlot(slot) => {
                self.world.inventory.apply_slot(&slot);
                self.container_changed();
                // The real creative screen answers a slot from the server with what it has not told it.
                if self.creative.is_some() {
                    let writes = self.world.inventory.creative_changes();
                    self.creative_writes(writes);
                }
            }
            PlayEvent::DeclareRecipes(recipes) => {
                self.world
                    .inventory
                    .set_property_sets(&recipes.property_sets);
                self.containers.set_recipes(&recipes)
            }
            PlayEvent::MerchantOffers(offers) => self
                .containers
                .set_offers(&mut self.world.inventory, &offers),
            PlayEvent::RecipeBookAdd(add) => {
                let lang = self.chat.lang();
                let tr = |key, fallback| lang.get(key).map_or(fallback, String::as_str);
                self.advancements.toasts.recipes(
                    &add,
                    tr("recipe.toast.title", "New Recipes Unlocked!"),
                    tr("recipe.toast.description", "Check your recipe book"),
                );
                self.recipe_book.add(&add, &self.world.registries);
            }
            PlayEvent::RecipeBookRemove(remove) => self.recipe_book.remove(&remove.display_ids),
            PlayEvent::RecipeBookSettings(settings) => self.recipe_book.settings(&settings),
            PlayEvent::PlaceGhostRecipe(ghost) => {
                self.recipe_book.set_ghost(&ghost, &self.world.registries);
            }
            PlayEvent::ContainerSetData(data) => {
                self.world.inventory.apply_data(&data);
            }
            PlayEvent::SetCursorItem(item) => self.world.inventory.apply_cursor(&item),
            PlayEvent::SetPlayerInventory(slot) => {
                self.world.inventory.apply_player_inventory(&slot);
            }
            PlayEvent::OpenScreen(screen) => {
                self.world.inventory.open_screen(&screen);
                let handled = self
                    .containers
                    .open(&self.world.inventory, self.chat.lang());
                if handled || table_open(&self.world.inventory) {
                    self.close_advancements();
                    self.close_mod_menu();
                    self.inventory_open = true;
                    let book = self.containers.book_screen().unwrap_or(
                        if table_open(&self.world.inventory) {
                            Screen::Table
                        } else {
                            Screen::Inventory
                        },
                    );
                    self.recipe_book.screen_opened(book);
                    self.creative = None;
                    self.set_grab(false);
                }
            }
            PlayEvent::CloseContainer(container) => {
                self.death.window_closed(container.container_id);
                self.experience_screen_closing(container.container_id);
                if self.world.inventory.close_container(&container) && self.inventory_open {
                    self.containers.close();
                    self.inventory_open = false;
                    self.set_grab(true);
                }
            }
            PlayEvent::DeleteChat(packet) => self.chat.delete(&packet),
            PlayEvent::DisguisedChat(chat) => self.chat.disguised(chat.as_ref(), Instant::now()),
            PlayEvent::Title(p) => {
                let spans = crate::v774_chat::flatten(&p.text, self.chat.lang());
                self.titles.set_title(spans);
            }
            PlayEvent::Subtitle(p) => {
                let spans = crate::v774_chat::flatten(&p.text, self.chat.lang());
                self.titles.set_subtitle(spans);
            }
            PlayEvent::TitleTimes(p) => self.titles.set_times(&p),
            PlayEvent::ClearTitles(p) => self.titles.clear(&p),
            PlayEvent::ActionBar(bar) => self.chat.set_action_bar(&bar.text, Instant::now()),
            PlayEvent::Commands(commands) => {
                self.chat
                    .set_commands(commands.nodes, commands.root, &self.world.registries);
            }
            PlayEvent::CommandCompletions(completions) => self.chat.completions(&completions),
            PlayEvent::ChatSuggestions(suggestions) => self.chat.chat_suggestions(&suggestions),
            PlayEvent::GameEvent(event) => {
                if event.reason == GAME_EVENT_WAIT_FOR_CHUNKS {
                    self.loading.chunks_coming(Instant::now());
                }
                self.weather.on_game_event(event.reason, event.value);
            }
            PlayEvent::SpawnEntity(spawn) => {
                if Weather::is_lightning(self.world.entity_kind_name(spawn.kind)) {
                    self.weather.strike(spawn.position.map(|v| v as f32));
                    self.sounds.thunder(spawn.position);
                }
                self.world.entities.spawn(&spawn);
            }
            PlayEvent::RemoveEntities(remove) => {
                self.local.entities_removed(&remove.entity_ids);
                self.world.entities.remove(&remove);
            }
            PlayEvent::MoveEntityPos(p) => {
                self.world.entities.move_rel(&p);
            }
            PlayEvent::MoveEntityPosRot(p) => {
                self.world.entities.move_rel_rot(&p);
            }
            PlayEvent::MoveEntityRot(p) => {
                self.world.entities.rotate(&p);
            }
            PlayEvent::RotateHead(p) => {
                self.world.entities.rotate_head(&p);
            }
            PlayEvent::SyncEntityPosition(p) => {
                self.world.entities.sync_position(&p);
            }
            PlayEvent::TeleportEntity(p) => {
                self.world.entities.teleport(&p);
            }
            PlayEvent::MoveMinecart(p) => {
                self.world.entities.move_minecart(&p);
            }
            PlayEvent::Passengers(p) => {
                self.local.passengers_changed(p.entity_id, &p.passengers);
                self.world.entities.set_passengers(&p);
            }
            PlayEvent::AttachEntity(p) => {
                self.world.entities.attach(&p);
            }
            PlayEvent::VehicleMove(p) => self.local.vehicle_moved(&p, &mut self.outgoing),
            PlayEvent::Attributes(p) => {
                self.world.entities.update_attributes(&p);
            }
            PlayEvent::MobEffect(p) => {
                self.world.entities.update_effect(&p);
            }
            PlayEvent::RemoveMobEffect(p) => {
                self.world.entities.remove_effect(&p);
            }
            PlayEvent::SetEntityData(p) => {
                self.world.entities.apply_metadata(&p);
            }
            PlayEvent::SetEquipment(p) => {
                self.world.entities.apply_equipment(&p);
            }
            PlayEvent::PlayerInfoUpdate(p) => {
                for entry in &p.entries {
                    if let Some(session) = &entry.chat_session {
                        self.chat.set_chat_session(entry.uuid, session.is_some());
                    }
                }
                self.world.players.apply_update(&p)
            }
            PlayEvent::BossEvent(p) => self.world.ui.apply_boss_event(&p),
            PlayEvent::TrackedWaypoint(p) => self.hud.locator.apply(&p),
            PlayEvent::Objective(p) => self.world.ui.scoreboard.apply_objective(&p),
            PlayEvent::DisplayObjective(p) => self.world.ui.scoreboard.apply_display(&p),
            PlayEvent::Score(p) => {
                self.world.ui.scoreboard.apply_score(&p);
            }
            PlayEvent::ResetScore(p) => self.world.ui.scoreboard.reset_score(&p),
            PlayEvent::Team(p) => self.world.ui.scoreboard.apply_team(&p),
            PlayEvent::TabList(p) => self.world.ui.apply_tab_list(&p),
            PlayEvent::PlayerInfoRemove(p) => {
                self.world.players.apply_remove(&p);
            }
            PlayEvent::Animate(p) if p.animation == 4 || p.animation == 5 => {
                self.crit_effect(p.entity_id, p.animation == 5);
            }
            PlayEvent::Animate(p) if MotionEvent::from_animation(p.animation).is_some() => {
                if let Some(event) = MotionEvent::from_animation(p.animation) {
                    self.entities.event(p.entity_id, event);
                }
            }
            PlayEvent::EntityEvent(p)
                if (ENTITY_EVENT_OP_FIRST..=ENTITY_EVENT_OP_LAST).contains(&p.status)
                    && p.entity_id == self.local.entity_id() =>
            {
                // The player's permission level: 24 to 28 mean 0 to 4; levels 2 and up show the
                // creative screen's operator tab.
                self.op_level = p.status - ENTITY_EVENT_OP_FIRST;
                if let Some(creative) = &mut self.creative {
                    creative.set_operator(
                        self.options.modern.on(Setting::OperatorItemsTab)
                            && self.op_level >= OPERATOR_LEVEL,
                    );
                }
            }
            PlayEvent::EntityEvent(p) if p.status == ENTITY_EVENT_TOTEM => {
                self.totem_effect(p.entity_id);
            }
            PlayEvent::EntityEvent(p) => {
                self.entities.status(&self.world, p.entity_id, p.status);
                self.entity_event(p.entity_id, p.status);
            }
            PlayEvent::HurtAnimation(p) => {
                self.entities.event(p.entity_id, MotionEvent::Hurt);
            }
            PlayEvent::DamageEvent(p) => {
                self.entities.event(p.entity_id, MotionEvent::Damage);
                self.mod_hud
                    .hurt(p.entity_id, self.local.entity_id(), Instant::now());
            }
            PlayEvent::TakeItemEntity(take) => {
                if let Some(entity) = self.world.entities.get(take.item_entity_id) {
                    self.sounds.on_item_pickup(entity.position);
                }
            }
            PlayEvent::ResourcePackPush(push) => {
                let effects = self
                    .server_packs
                    .push(crate::v774_server_packs::offer(&push.0));
                self.pack_effects(effects);
            }
            PlayEvent::ResourcePackPop(pop) => {
                let effects = self.server_packs.pop(pop.0.uuid);
                self.pack_effects(effects);
            }
            PlayEvent::Sound(packet) => self.sounds.on_sound(&packet),
            PlayEvent::SoundEntity(packet) => {
                let at = self.sound_position(packet.entity_id);
                self.sounds.on_entity_sound(&packet, at);
            }
            PlayEvent::StopSound(packet) => self.sounds.on_stop_sound(&packet),
            PlayEvent::Explosion(explosion) => {
                self.local.apply_explosion(explosion.player_knockback);
                self.sounds.on_explosion(&explosion);
                self.ready_effects();
                let world = &self.world;
                self.effects.explosion_packet(&explosion, |p| {
                    let [x, y, z] = p.map(|v| v.floor() as i32);
                    world.block(x, y, z) == Some(0)
                });
            }
            PlayEvent::LevelEvent(packet) => {
                let at = [packet.location.x, packet.location.y, packet.location.z];
                let own = packet.event == LEVEL_EVENT_BLOCK_BREAK
                    && self
                        .own_break
                        .take_if(|(pos, when)| *pos == at && when.elapsed() < OWN_BREAK_ECHO)
                        .is_some();
                if !own {
                    self.sounds.on_level_event(&packet, &self.assets.registry);
                }
                self.level_event(&packet);
                if packet.event == LEVEL_EVENT_BLOCK_BREAK
                    && !own
                    && let Some(texture) = self.particle_texture(packet.data as BlockState)
                {
                    self.particles.destroy(at, texture);
                }
            }
            PlayEvent::BlockEntity(packet) => {
                self.world.set_block_entity(&packet);
            }
            PlayEvent::BlockDestruction(packet) => {
                let at = packet.location;
                self.cracks.report(
                    packet.entity_id,
                    [at.x, at.y, at.z],
                    packet.stage,
                    self.fire_clock,
                );
            }
            PlayEvent::BlockEvent(event) => {
                let at = [event.location.x, event.location.y, event.location.z];
                if self.lids.on_event(
                    &mut self.world,
                    &self.assets.registry,
                    at,
                    event.b0,
                    event.b1,
                    event.block_id,
                ) {
                    self.mark_block(at[0], at[1], at[2]);
                }
                let name = self
                    .world
                    .block(at[0], at[1], at[2])
                    .and_then(|state| self.assets.registry.short_name(state));
                if let Some(name) = name {
                    self.block_things.on_event(at, name, event.b0, event.b1);
                }
                let note_block = self
                    .world
                    .block(at[0], at[1], at[2])
                    .and_then(|state| self.assets.registry.short_name(state))
                    == Some("note_block");
                if note_block {
                    self.ready_effects();
                    self.effects.note_block(at, event.b1.min(24));
                }
            }
            PlayEvent::OpenSignEditor(packet) => {
                let data = self
                    .world
                    .block_entity(packet.pos.x, packet.pos.y, packet.pos.z)
                    .and_then(|entry| entry.data.as_ref());
                let text = crate::v774_server_screens::sign_text(data, packet.front);
                let name = self
                    .world
                    .block(packet.pos.x, packet.pos.y, packet.pos.z)
                    .and_then(|state| self.assets.registry.state_name(state))
                    .unwrap_or_default();
                let wood = sign_wood(&name);
                self.server_screens.open_sign(
                    packet.pos,
                    packet.front,
                    &wood,
                    name.contains("hanging_sign"),
                    text,
                    Instant::now(),
                );
                self.screen_opened();
            }
            PlayEvent::OpenBook(packet) => {
                let held = if packet.hand == 1 {
                    self.world.inventory.player_slots.get(45)
                } else {
                    Some(held_stack(&self.world.inventory, &self.local))
                };
                let pages: Option<Vec<Nbt>> = held.and_then(|slot| {
                    slot.added.iter().find_map(|c| match c {
                        DataComponent::WrittenBookContent(book) => Some(
                            book.pages
                                .iter()
                                .map(|p| p.filtered.clone().unwrap_or_else(|| p.raw.clone()))
                                .collect(),
                        ),
                        _ => None,
                    })
                });
                if let Some(pages) = pages {
                    self.server_screens
                        .open_book(&pages, self.chat.lang(), Instant::now());
                    self.screen_opened();
                }
            }
            PlayEvent::ShowDialog(packet) => match &packet.dialog {
                DialogRef::Inline(tag) => {
                    if self
                        .server_screens
                        .show_dialog(tag, self.chat.lang(), Instant::now())
                    {
                        self.screen_opened();
                    }
                }
                DialogRef::Registry(id) => {
                    log::warn!(
                        "a server showed registry dialog {id}, which this client does not look up"
                    );
                }
            },
            PlayEvent::ClearDialog => {
                if self.server_screens.close_dialog_only() {
                    self.set_grab(true);
                }
            }
            PlayEvent::Statistics(packet) => {
                let data = statistics_data(&packet);
                self.pause.set_statistics(&data);
            }
            PlayEvent::ChangeDifficulty(packet) => {
                self.pause
                    .set_difficulty(u8::try_from(packet.difficulty).unwrap_or(2));
            }
            PlayEvent::ServerLinks(links) => {
                self.server_screens.set_links(&links, self.chat.lang());
                self.pause.set_links(self.server_screens.has_links());
            }
            PlayEvent::UpdateAdvancements(packet) => {
                self.advancements.update(&packet, self.chat.lang());
            }
            PlayEvent::SelectAdvancementsTab(packet) => self.advancements.select(&packet),
            PlayEvent::LevelParticles(mut packet) => {
                self.aim_vibration(&mut packet.particle);
                let eye = self.local.eye();
                let block = match packet.particle.data {
                    ParticleData::BlockState(state)
                        if packet.particle.id == v774_more_particles::ID_FALLING_DUST =>
                    {
                        self.dust_texture(state as BlockState)
                    }
                    ParticleData::BlockState(state) => self.particle_texture(state as BlockState),
                    _ => None,
                };
                let item = match &packet.particle.data {
                    ParticleData::Item(slot) if !slot.is_empty() => {
                        self.item_particle_texture(slot.item_id)
                    }
                    _ => crate::v774_more_particles::fixed_item(packet.particle.id)
                        .and_then(|name| self.item_particle_texture_named(name)),
                };
                self.ready_effects();
                self.effects
                    .on_packet_with_item(&packet, [eye.x, eye.y, eye.z], |_| block, item);
            }
            _ => {}
        }
    }

    fn level_event(&mut self, packet: &LevelEvent) {
        let at = [packet.location.x, packet.location.y, packet.location.z];
        if matches!(
            packet.event,
            LEVEL_EVENT_SPLASH_POTION | LEVEL_EVENT_INSTANT_POTION
        ) {
            let item = self.item_particle_texture_named("splash_potion");
            self.ready_effects();
            self.effects.splash_potion(
                [f64::from(at[0]), f64::from(at[1]), f64::from(at[2])],
                packet.data,
                packet.event == LEVEL_EVENT_INSTANT_POTION,
                item,
            );
        }
        if !packet.global {
            self.event_particles(packet.event, packet.data, at);
        }
        match packet.event {
            LEVEL_EVENT_RECORD_START if !packet.global => {
                let registries = &self.world.registries;
                let Some(song) = registries
                    .jukebox_song(packet.data)
                    .filter(|song| !song.sound_event.is_empty())
                else {
                    return;
                };
                self.sounds.stop_record(at);
                self.sounds.play_record(&song.sound_event, at);
                let text = Nbt::Compound(vec![
                    ("translate".into(), Nbt::String("record.nowPlaying".into())),
                    ("with".into(), Nbt::List(vec![song.description.clone()])),
                ]);
                self.chat.set_action_bar(&text, Instant::now());
            }
            LEVEL_EVENT_RECORD_STOP if !packet.global => self.sounds.stop_record(at),
            _ => {
                let camera = self
                    .local
                    .is_positioned()
                    .then(|| self.local.eye().to_array());
                let vault = self
                    .world
                    .block(at[0], at[1], at[2])
                    .and_then(|state| self.assets.registry.short_name(state))
                    == Some("vault");
                let effects = &mut self.effects;
                self.level_events.handle(
                    packet.event,
                    packet.data,
                    at,
                    packet.global,
                    camera,
                    vault,
                    &self.sounds,
                    &mut |dust, pos, velocity| effects.level_particle(dust, pos, velocity),
                );
            }
        }
    }

    fn level_sound(&self, at: [i32; 3], event: &str, volume: f32, pitch: f32) {
        let centre = at.map(|v| f64::from(v) + 0.5);
        let name = format!("minecraft:{event}");
        self.sounds.play_event(
            &name,
            Some(centre),
            volume,
            pitch,
            mako_audio::Category::Block,
        );
    }

    /// The drip level event 1504 makes at a stalactite's tip: water, or lava under lava.
    fn event_drip(&mut self, at: [i32; 3]) {
        let [x, y, z] = at;
        let lava = (1..12).any(|up| {
            self.world
                .block(x, y + up, z)
                .and_then(|state| self.assets.registry.short_name(state))
                == Some("lava")
        });
        let id = if lava {
            ID_DRIPSTONE_LAVA
        } else {
            ID_DRIPSTONE_WATER
        };
        self.ready_effects();
        let offset = mako_world_v774::position::block_offset("pointed_dripstone", x, z);
        let pos = [
            f64::from(x) + 0.5 + offset[0],
            f64::from(y) + 0.25,
            f64::from(z) + 0.5 + offset[2],
        ];
        self.effects.spawn_id(id, pos, [0.0; 3]);
    }

    /// The particles of the level events that depend on the block they name.
    fn event_particles(&mut self, event: i32, data: i32, at: [i32; 3]) {
        if !matches!(event, 1500 | 1504 | 1505 | 2003 | 2006 | 2010..=2013 | 3002..=3021) {
            return;
        }
        let state = self.world.block(at[0], at[1], at[2]);
        let name = state.and_then(|state| self.assets.registry.short_name(state));
        let mut target = EventBlock::default();
        match event {
            1500 => {
                target.composter = state
                    .and_then(|state| self.assets.registry.property(state, "level"))
                    .and_then(|level| level.parse().ok());
            }
            1505 => {
                target.bone_meal = match name {
                    Some("grass_block") => BoneMeal::Ground,
                    Some("water") => BoneMeal::Water,
                    Some("air" | "stone") | None => BoneMeal::None,
                    Some(_) => BoneMeal::Plant(
                        v774_overlay::shape_boxes(&self.assets.registry, state, at)
                            .iter()
                            .map(|b| f64::from(b[1][1]))
                            .fold(0.0, f64::max),
                    ),
                };
            }
            1504 => {
                if name == Some("pointed_dripstone") {
                    self.event_drip(at);
                }
            }
            3006 => {
                target.full = state.is_some_and(|state| {
                    let shape = v774_overlay::shape_boxes(&self.assets.registry, Some(state), at);
                    v774_overlay::bounds(&shape) == [[0.0; 3], [1.0; 3]]
                });
                let charge = (data >> 6).clamp(0, 32) as f32;
                if charge == 0.0 {
                    self.level_sound(at, "block.sculk.charge", 1.0, 1.0);
                } else if self.sounds.roll() < 0.3 + 0.1 * charge {
                    let volume = 0.15 + 0.02 * charge * charge * self.sounds.roll();
                    let pitch = 0.4 + 0.3 * charge * self.sounds.roll();
                    self.level_sound(at, "block.sculk.charge", volume, pitch);
                }
            }
            3008 => {
                let brushed = match self.assets.registry.short_name(data as BlockState) {
                    Some("suspicious_sand") => Some("item.brush.brushing.sand.complete"),
                    Some("suspicious_gravel") => Some("item.brush.brushing.gravel.complete"),
                    _ => None,
                };
                if let Some(event) = brushed {
                    self.level_sound(at, event, 1.0, 1.0);
                }
                if let Some(texture) = self.particle_texture(data as BlockState) {
                    self.particles.destroy(at, texture);
                }
            }
            2013 => target.texture = state.and_then(|state| self.particle_texture(state)),
            _ => {}
        }
        let eye = (event == 2003)
            .then(|| self.item_particle_texture_named("ender_eye"))
            .flatten();
        self.ready_effects();
        v774_event_particles::draw(&mut self.effects, event, data, at, target, eye.as_ref());
    }

    /// The solid tile and quarter colours an item crack particle of `item_id` is drawn from.
    fn item_particle_texture_named(&mut self, name: &str) -> Option<ItemTexture> {
        let quarters = self.assets.icons.quarter_colours(name)?;
        let white = self.assets.registry.default_state("white_concrete")?;
        let solid = self.particle_texture(white as BlockState)?.rect;
        let texels = self.item_texels(name);
        Some(ItemTexture {
            solid,
            quarters,
            texels,
        })
    }

    /// Sheet UVs of the four quarters of an item's icon, from a texture cell it is given now.
    fn item_texels(&mut self, name: &str) -> Option<[[f32; 4]; 4]> {
        let registry = &self.assets.registry;
        let (x, y) = self.entities.item_icon_origin(name, &mut |name| {
            let dir = MinecraftDir::locate().ok()?;
            let mut jar = dir.version(VERSION_ID).ok()?;
            if let Some(model) = name.strip_prefix("model:") {
                jar.held_model_v774(model)
            } else if let Some(state) = name.strip_prefix("state:") {
                let short = registry.short_name(state.parse().ok()?)?;
                jar.held_model_v774(&format!("block/{short}"))
            } else {
                jar.held_item_v774(name)
            }
        })?;
        let (w, h) = (
            mako_render::entities::SHEET_WIDTH as f32,
            mako_render::entities::SHEET_HEIGHT as f32,
        );
        Some(std::array::from_fn(|q| {
            let u = (x + (q as u32 % 2) * 8) as f32;
            let v = (y + (q as u32 / 2) * 8) as f32;
            [u / w, v / h, (u + 8.0) / w, (v + 8.0) / h]
        }))
    }

    fn item_particle_texture(&mut self, item_id: i32) -> Option<ItemTexture> {
        let name = self
            .world
            .registries
            .item_name(item_id)
            .map(str::to_string)
            .or_else(|| {
                u16::try_from(item_id)
                    .ok()
                    .and_then(|id| self.assets.items.name(id).map(str::to_string))
            })?;
        let quarters = self.assets.icons.quarter_colours(&name)?;
        let white = self.assets.registry.default_state("white_concrete")?;
        let solid = self.particle_texture(white as BlockState)?.rect;
        let texels = self.item_texels(&name);
        Some(ItemTexture {
            solid,
            quarters,
            texels,
        })
    }

    /// The block piece a sprinting player kicks up this tick.
    fn sprint_particle(&mut self) {
        if !self.local.sprinting() || !self.in_world_view() {
            return;
        }
        let [x, y, z] = self.local.position();
        let Some(state) =
            self.world
                .block(x.floor() as i32, (y - 0.2).floor() as i32, z.floor() as i32)
        else {
            return;
        };
        let Some(texture) = self.particle_texture(state) else {
            return;
        };
        let motion = self.local.velocity();
        self.ready_effects();
        self.effects.sprint([x, y, z], motion, 0.6, texture);
    }

    /// Readies the effects for particles the client makes: the option and the camera.
    fn ready_effects(&mut self) {
        let setting = self.effect_setting();
        let eye = self.local.eye();
        self.effects.set_setting(setting);
        self.effects.set_viewer([eye.x, eye.y, eye.z]);
    }

    fn effect_setting(&self) -> mako_particles::Setting {
        mako_particles::Setting::from_option(self.options.particles as u8)
    }

    fn crit_effect(&mut self, entity_id: i32, magic: bool) {
        let Some((feet, width, height)) = self.entity_box(entity_id) else {
            return;
        };
        self.ready_effects();
        self.effects.crit_burst(feet, width, height, magic);
    }

    fn entity_event(&mut self, entity_id: i32, status: i8) {
        let Some((feet, width, height)) = self.entity_box(entity_id) else {
            return;
        };
        self.ready_effects();
        if status == ENTITY_EVENT_FIREWORK {
            self.firework_effect(entity_id, feet);
            return;
        }
        if let Some(slot) = broken_equipment(status) {
            self.broken_item(entity_id, slot, feet, height);
            return;
        }
        let entity = self.world.entities.get(entity_id);
        let name = entity
            .and_then(|e| self.world.registries.entity_type_name(e.kind))
            .map(|name| name.trim_start_matches("minecraft:").to_string());
        let name = name.as_deref();
        let body = Body {
            feet,
            width,
            height,
            velocity: entity.map_or([0.0; 3], |e| e.velocity),
            allay: name == Some("allay"),
            colour: entity.and_then(|e| {
                match e.metadata.get(&entities::projectiles::ARROW_COLOR_INDEX) {
                    Some(EntityDataValue::Int(colour))
                        if *colour != -1 && name == Some("arrow") =>
                    {
                        Some(*colour)
                    }
                    _ => None,
                }
            }),
        };
        match (status, name) {
            (3, Some(name @ ("snowball" | "egg"))) => {
                let item = self.item_particle_texture_named(name);
                if let Some(item) = item {
                    self.effects.item_burst(body.feet, &item);
                }
            }
            (53 | 54, _) => {
                let texture = self
                    .assets
                    .registry
                    .default_state("minecraft:honey_block")
                    .and_then(|state| self.particle_texture(state));
                if let Some(texture) = texture {
                    for _ in 0..if status == 53 { 5 } else { 10 } {
                        self.effects.thrown_piece(body.feet, [0.0; 3], texture);
                    }
                }
            }
            // Status 0 on anything but a tipped arrow and 4 on anything but evoker fangs mean
            // other things; 3 on a living entity is its death.
            (0, Some("arrow")) | (4, Some("evoker_fangs")) => {
                v774_entity_events::draw(&mut self.effects, status, &body);
            }
            (0 | 3 | 4, _) => {}
            _ => v774_entity_events::draw(&mut self.effects, status, &body),
        }
    }

    /// A rocket going off, with its sound (further off than 16 blocks it sounds far away).
    fn firework_effect(&mut self, entity_id: i32, at: [f64; 3]) {
        let Some(entity) = self.world.entities.get(entity_id) else {
            return;
        };
        let is_rocket = self
            .world
            .registries
            .entity_type_name(entity.kind)
            .is_some_and(|name| name.ends_with("firework_rocket"));
        if !is_rocket {
            return;
        }
        let stars = match entity.metadata.get(&ROCKET_ITEM_INDEX) {
            Some(EntityDataValue::ItemStack(slot)) => {
                slot.added.iter().find_map(|component| match component {
                    DataComponent::Fireworks(fireworks) => Some(fireworks.explosions.as_slice()),
                    _ => None,
                })
            }
            _ => None,
        }
        .unwrap_or_default();
        if !stars.is_empty() {
            let large = stars.len() >= 3 || stars.iter().any(|star| star.shape == 1);
            let eye = self.local.eye();
            let distance = (eye - DVec3::from_array(at)).length_squared();
            let event = match (large, distance >= 256.0) {
                (false, false) => "minecraft:entity.firework_rocket.blast",
                (false, true) => "minecraft:entity.firework_rocket.blast_far",
                (true, false) => "minecraft:entity.firework_rocket.large_blast",
                (true, true) => "minecraft:entity.firework_rocket.large_blast_far",
            };
            let pitch = 0.95 + self.sounds.roll() * 0.1;
            self.sounds
                .play_event(event, Some(at), 20.0, pitch, mako_audio::Category::Ambient);
        }
        self.effects.firework(at, stars);
    }

    /// A tool or piece of armour that broke: its pieces and the breaking sound.
    fn broken_item(&mut self, entity_id: i32, slot: u8, feet: [f64; 3], height: f64) {
        let own = entity_id == self.local.entity_id();
        let item = if own {
            let inventory = &self.world.inventory;
            match slot {
                0 => Some(inventory.held_item()),
                1 => inventory.player_slots.get(45),
                // Feet, legs, chest, head are menu slots 8 down to 5.
                2..=5 => inventory.player_slots.get(10 - usize::from(slot)),
                _ => None,
            }
        } else {
            self.world
                .entities
                .get(entity_id)
                .and_then(|e| e.equipment.get(&slot))
        };
        let Some(item_id) = item
            .filter(|item| !item.is_empty())
            .map(|item| item.item_id)
        else {
            return;
        };
        let pitch = 0.8 + self.sounds.roll() * 0.4;
        self.sounds.play_event(
            "minecraft:entity.item.break",
            Some(feet),
            0.8,
            pitch,
            mako_audio::Category::Player,
        );
        let (eye, yaw, pitch) = if own {
            (
                self.local.eye().to_array(),
                self.local.yaw(),
                self.local.pitch(),
            )
        } else {
            let (yaw, pitch) = self
                .world
                .entities
                .get(entity_id)
                .map_or((0.0, 0.0), |e| (e.yaw, e.pitch));
            ([feet[0], feet[1] + height * 0.85, feet[2]], yaw, pitch)
        };
        if let Some(texture) = self.item_particle_texture(item_id) {
            self.effects.eat_crumbs(eye, yaw, pitch, 5, texture);
        }
    }

    /// The totem of undying burst around the entity.
    fn totem_effect(&mut self, entity_id: i32) {
        let Some((feet, width, height)) = self.entity_box(entity_id) else {
            return;
        };
        self.ready_effects();
        self.effects.totem_burst(feet, width, height);
    }

    /// The feet position and box size (width, height) of an entity.
    fn entity_box(&self, entity_id: i32) -> Option<([f64; 3], f64, f64)> {
        let feet = self.sound_position(entity_id)?;
        let (width, height) = self
            .world
            .entities
            .get(entity_id)
            .and_then(|entity| {
                let name = self.world.registries.entity_type_name(entity.kind)?;
                if mako_physics_v774::pose::is_posed_player(name) {
                    // A player's box follows its pose.
                    let dims = mako_physics_v774::pose::remote_dimensions(entity, 1.0);
                    return Some((f64::from(dims.width), f64::from(dims.height)));
                }
                let size = mako_world_v774::sizes::entity_size(name)?;
                Some((f64::from(size.width), f64::from(size.height)))
            })
            .unwrap_or((0.6, 1.8));
        Some((feet, width, height))
    }

    fn sound_position(&self, entity_id: i32) -> Option<[f64; 3]> {
        if entity_id == self.local.entity_id() {
            let eye = self.local.eye();
            return Some([eye.x, eye.y - EYE_HEIGHT, eye.z]);
        }
        self.world
            .entities
            .get(entity_id)
            .map(|entity| entity.position)
    }

    fn before_correction(&self) -> ([f64; 3], Correction) {
        let physics = self.local.physics();
        let correction = Correction {
            moved: 0.0,
            on_ground: physics.on_ground,
            jumping: self.playing() && self.controls.input().jump,
            flying: physics.abilities.flying,
            tick: self.local.ticks_and_clock().0,
            frame_ms: self.frame_ms,
        };
        (self.local.position(), correction)
    }

    fn log_correction(&mut self, (from, mut correction): ([f64; 3], Correction)) {
        let to = self.local.position();
        correction.moved = (to[0] - from[0])
            .hypot(to[1] - from[1])
            .hypot(to[2] - from[2]);
        if let Some(line) = self.corrections.note(Instant::now(), correction) {
            log::info!("{line}");
        }
    }

    fn teleport(&mut self, sync: &SyncPosition) {
        let relative = |bit: u32| sync.relative & (1 << bit) != 0;
        let eye = self.camera.eye();
        let [x, y, z] = sync.position;
        let eye = DVec3::new(
            if relative(0) { eye.x + x } else { x },
            if relative(1) {
                eye.y + y
            } else {
                y + EYE_HEIGHT
            },
            if relative(2) { eye.z + z } else { z },
        );
        let current_yaw = 180.0 - self.camera.yaw.to_degrees();
        let current_pitch = -self.camera.pitch.to_degrees();
        let yaw = if relative(3) {
            current_yaw + sync.yaw
        } else {
            sync.yaw
        };
        let pitch = if relative(4) {
            current_pitch + sync.pitch
        } else {
            sync.pitch
        };
        self.camera.set_eye(eye);
        self.camera.yaw = (180.0 - yaw).to_radians();
        self.camera.pitch = (-pitch)
            .clamp(-MAX_PITCH_DEGREES, MAX_PITCH_DEGREES)
            .to_radians();
    }

    fn mark_section(&mut self, pos: SectionPos) {
        let min = self.world.dimension.min_section_y();
        let sections = self.world.dimension.sections() as i32;
        if pos.y >= min && pos.y < min + sections {
            self.dirty.insert(pos);
        }
    }

    /// Works out the light round changed blocks and queues the sections it changed.
    fn relight(&mut self) {
        let mut lit = Vec::new();
        self.world.relight(&mut lit);
        for [x, y, z] in lit {
            self.mark_section(SectionPos { x, y, z });
        }
    }

    fn mark_section_with_neighbours(&mut self, pos: SectionPos) {
        self.mark_section(pos);
        for (dx, dy, dz) in [
            (1, 0, 0),
            (-1, 0, 0),
            (0, 1, 0),
            (0, -1, 0),
            (0, 0, 1),
            (0, 0, -1),
        ] {
            self.mark_section(SectionPos {
                x: pos.x + dx,
                y: pos.y + dy,
                z: pos.z + dz,
            });
        }
    }

    fn mark_block(&mut self, x: i32, y: i32, z: i32) {
        let pos = SectionPos {
            x: x >> 4,
            y: y >> 4,
            z: z >> 4,
        };
        self.mark_section(pos);
        let edge = |local: i32| match local {
            0 => -1,
            15 => 1,
            _ => 0,
        };
        let (ex, ey, ez) = (edge(x & 15), edge(y & 15), edge(z & 15));
        if ex != 0 {
            self.mark_section(SectionPos {
                x: pos.x + ex,
                ..pos
            });
        }
        if ey != 0 {
            self.mark_section(SectionPos {
                y: pos.y + ey,
                ..pos
            });
        }
        if ez != 0 {
            self.mark_section(SectionPos {
                z: pos.z + ez,
                ..pos
            });
        }
    }

    fn mark_column(&mut self, chunk_x: i32, chunk_z: i32) {
        let min = self.world.dimension.min_section_y();
        let sections = self.world.dimension.sections() as i32;
        for (dx, dz) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (x, z) = (chunk_x + dx, chunk_z + dz);
            if self.world.column(x, z).is_none() {
                continue;
            }
            for y in min..min + sections {
                self.dirty.insert(SectionPos { x, y, z });
            }
        }
    }

    fn drop_column(&mut self, chunk_x: i32, chunk_z: i32) {
        self.dirty
            .retain(|pos| pos.x != chunk_x || pos.z != chunk_z);
        let Some(gfx) = &mut self.gfx else {
            return;
        };
        let min = self.world.dimension.min_section_y();
        let sections = self.world.dimension.sections() as i32;
        for y in min..min + sections {
            gfx.renderer.world_mut().remove_section(SectionPos {
                x: chunk_x,
                y,
                z: chunk_z,
            });
        }
    }

    fn mesh_dirty(&mut self) {
        self.relight();
        let Some(gfx) = &mut self.gfx else {
            return;
        };
        if self.dirty.is_empty() {
            return;
        }
        let begun = Instant::now();
        let eye = self.camera.eye();
        self.dirty
            .set_center(((eye.x.floor() as i32) >> 4, (eye.z.floor() as i32) >> 4));
        while let Some(pos) = self.dirty.pop() {
            let mesh = self.mesher.mesh_section(
                &self.world,
                &self.assets.registry,
                &self.assets.models,
                pos,
            );
            // Empty meshes are uploaded too: that records their connectivity,
            // so all-solid sections occlude like on the 1.8.9 path.
            gfx.renderer.world_mut().upload_section(pos, &mesh);
            if begun.elapsed() >= MESH_BUDGET {
                break;
            }
        }
    }

    /// Rain falls on the player's feet or on the top of the player's box (a Riptide trident
    /// works in either).
    fn rain_on_player(&mut self) -> bool {
        let [x, y, z] = self.local.position();
        let top = y + f64::from(self.local.height());
        let (bx, bz) = (x.floor() as i32, z.floor() as i32);
        let (registry, physics) = (&self.assets.registry, &self.assets.physics);
        [y, top].into_iter().any(|at| {
            self.weather
                .rains_on(&self.world, registry, physics, [bx, at.floor() as i32, bz])
        })
    }

    /// The camera tilt starts when the server says the player was hurt.
    fn apply_hurt(&mut self, event: &PlayEvent) {
        let own = self.local.entity_id();
        if matches!(event, PlayEvent::HurtAnimation(p) if p.entity_id == own) {
            self.entities.own_event(MotionEvent::Hurt);
        }
        if matches!(event, PlayEvent::DamageEvent(p) if p.entity_id == own) {
            self.entities.own_event(MotionEvent::Damage);
        }
        match event {
            PlayEvent::HurtAnimation(p) if p.entity_id == own => self.hurt_view.hit(p.yaw),
            PlayEvent::DamageEvent(p) if p.entity_id == own => {
                self.sounds.play_hurt(self.local.position());
                match p.source_position {
                    Some(source) => {
                        self.hurt_view
                            .hit_from(source, self.local.position(), self.local.yaw());
                    }
                    None => self.hurt_view.hit(0.0),
                }
            }
            PlayEvent::Respawn(_) | PlayEvent::Joined(_) => self.hurt_view.reset(),
            _ => {}
        }
    }

    /// The uuid of the player without a session: the dev one, and in the shot harness the one
    /// the oracle's player has (measured: its skin is the default "ari" in every oracle run).
    fn dev_own_uuid(&self) -> u128 {
        #[cfg(feature = "dev")]
        if self.shots.is_some() {
            return crate::v774_shots::ORACLE_OWN_UUID;
        }
        DEV_PLAYER_UUID
    }

    fn step_player(&mut self, dt: f32, elapsed: f32) {
        // A scenario on the harness tick clock runs the hurt tilt in scenario ticks, as the
        // entity animations do (the frames of a shot run fast and carry no wall time).
        let hurt_dt = if entities::SHOT_TICK_CLOCK.load(std::sync::atomic::Ordering::Relaxed) {
            std::mem::take(&mut self.shot_hurt_seconds)
        } else {
            dt
        };
        self.hurt_view.advance(hurt_dt, self.death.is_dead());
        #[cfg_attr(not(feature = "dev"), allow(unused_mut))]
        let mut input = if self.playing() {
            self.controls.input()
        } else {
            Input::default()
        };
        // The shot harness steers a boat or a mount with the `W`, `S`, `A`, `D` of a step.
        #[cfg(feature = "dev")]
        if self.local.vehicle_id().is_some()
            && (self.shot_forward || self.shot_strafe.contains(&true))
        {
            input.forward |= self.shot_forward;
            input.backward |= self.shot_strafe[0];
            input.left |= self.shot_strafe[1];
            input.right |= self.shot_strafe[2];
        }
        // A step with `R` also walks or swims the local player on foot, which a scenario
        // needs for the swimming pose (sprint with the head under water).
        #[cfg(feature = "dev")]
        if self.shot_sprint && self.shot_forward {
            input.forward = true;
            input.sprint = true;
        }
        // Its sneak and jump keys too: the harness holds no mouse, so the controls are not read.
        #[cfg(feature = "dev")]
        {
            input.shift |= self.shot_sneak;
            input.jump |= self.shot_jump_key;
        }
        self.local.gather_pushers(&self.world, &self.player.name);
        let raining = self.local.holds_riptide() && self.rain_on_player();
        self.local.set_in_rain(raining);
        let collider =
            WorldCollider::new(&self.world, &self.assets.registry).with_table(&self.assets.physics);
        #[cfg(feature = "dev")]
        let held = self
            .shots
            .as_ref()
            .is_some_and(|shots| shots.holds_player());
        #[cfg(not(feature = "dev"))]
        let held = false;
        // The harness tick clock runs the player in scenario ticks too: one frame is one physics
        // tick, whatever the speed of the renderer (a fast frame carried so little wall time that
        // 30 frames of swimming moved the player 0.26 blocks).
        #[cfg(feature = "dev")]
        let elapsed = if self.shots.is_some()
            && entities::SHOT_TICK_CLOCK.load(std::sync::atomic::Ordering::Relaxed)
        {
            0.05
        } else {
            elapsed
        };
        if !held {
            // On the harness tick clock the player lives in scenario ticks, as the entities do.
            let local_dt = if entities::SHOT_TICK_CLOCK.load(std::sync::atomic::Ordering::Relaxed) {
                std::mem::take(&mut self.shot_local_seconds)
            } else {
                elapsed
            };
            self.local
                .advance(local_dt, input, &collider, &mut self.outgoing);
        }
        self.open_book_editor_if_used();
        // The blocks this tick breaks are still in the world here: their sound and particles
        // come from them, and the commit below replaces them with the client's guess.
        let broken: Vec<([i32; 3], Option<mako_world_v774::BlockState>)> =
            v774_particles::broken_blocks(&self.outgoing, self.local.dig_progress().is_some())
                .into_iter()
                .map(|at| (at, self.world.block(at[0], at[1], at[2])))
                .collect();
        for at in self.local.commit_predicted_placements(&mut self.world) {
            self.mark_block(at[0], at[1], at[2]);
        }
        if let Some((id, position, yaw)) = self.local.controlled_vehicle() {
            self.world.entities.place(id, position, yaw);
        }
        if let Some(used) = self.local.take_tool_use() {
            if let Some(event) = used.event {
                self.ready_effects();
                self.event_particles(event, 0, used.at);
            }
            self.level_sound(used.at, used.sound, 1.0, 1.0);
        }
        let crumbs: Vec<_> = self.local.drain_eat_crumbs().collect();
        for bite in crumbs {
            if let Some(texture) = self.item_particle_texture(bite.item_id) {
                self.ready_effects();
                self.effects
                    .eat_crumbs(bite.eye, bite.yaw, bite.pitch, bite.count, texture);
            }
        }
        let setting = self.effect_setting();
        let motion = self.local.velocity();
        for sound in self.local.drain_motion_sounds() {
            if matches!(sound.kind, v774_motion_sounds::MotionKind::Splash { .. }) {
                self.effects.set_setting(setting);
                self.effects.water_entry(sound.at, 0.6, motion);
            }
            v774_motion_sounds::play(
                &sound,
                &self.world,
                &self.assets.registry,
                &mut self.sounds,
                &mut self.chime,
            );
        }
        // The rower's boat turns its paddles at once, as the real client sets its own boat's
        // paddle flags (entity data 11 and 12) without waiting for the server.
        let paddles = self.outgoing.iter().find_map(|packet| match packet {
            Outgoing::SteerBoat(steer) => Some([steer.left_paddle, steer.right_paddle]),
            _ => None,
        });
        if let Some(paddles) = paddles
            && let Some((id, _, _)) = self.local.controlled_vehicle()
        {
            use mako_protocol::v774::metadata::EntityDataEntry;
            self.world.entities.apply_metadata(
                &mako_protocol::v774::metadata::clientbound::SetEntityData {
                    entity_id: id,
                    entries: vec![
                        EntityDataEntry {
                            index: 11,
                            value: EntityDataValue::Boolean(paddles[0]),
                        },
                        EntityDataEntry {
                            index: 12,
                            value: EntityDataValue::Boolean(paddles[1]),
                        },
                    ],
                },
            );
        }
        let sender = self.net.as_ref().map(|net| net.sender.clone());
        let sent_at = Instant::now();
        let selected = self.local.selected_slot();
        for packet in self.outgoing.drain(..) {
            if let Outgoing::Interact(interaction) = &packet {
                let (world, mods) = (&self.world, &mut self.mod_hud);
                mods.sent(
                    interaction,
                    |hand| {
                        let inventory = &world.inventory;
                        let slot = if hand == mako_physics_v774::OFF_HAND {
                            inventory.offhand_item()
                        } else {
                            inventory.hotbar_item(selected)
                        };
                        (!slot.is_empty())
                            .then(|| world.registries.item_name(slot.item_id))
                            .flatten()
                    },
                    |target| {
                        world.entities.get(target).is_some_and(|entity| {
                            world.registries.entity_type_name(entity.kind)
                                == Some("minecraft:player")
                        })
                    },
                    sent_at,
                );
            }
            if let Outgoing::Interact(InteractionPacket::Swing(swing)) = &packet {
                let off_hand = swing.hand == mako_physics_v774::OFF_HAND;
                self.hand.swing(off_hand);
                self.entities.own_event(if off_hand {
                    MotionEvent::SwingOffHand
                } else {
                    MotionEvent::Swing
                });
            }
            let Some(sender) = &sender else {
                break;
            };
            if let Err(error) = packet.send(sender) {
                log::warn!("cannot send a packet: {error}");
                break;
            }
        }
        self.outgoing.clear();
        for (at, state) in broken {
            if let Some(state) = state {
                self.sounds
                    .on_block_broken(&self.assets.registry, state, at);
                self.own_break = Some((at, Instant::now()));
            }
            if let Some(texture) = state.and_then(|state| self.particle_texture(state)) {
                self.particles.destroy(at, texture);
            }
        }
        let effects = self.options.modern.get(Setting::FovEffectScale);
        self.local.set_fov_effects(effects);
        if self.local.is_positioned() {
            self.camera.set_eye(self.local.camera_eye());
            self.camera.yaw = (180.0 - self.local.yaw()).to_radians();
            self.camera.pitch = (-self.local.pitch())
                .clamp(-MAX_PITCH_DEGREES, MAX_PITCH_DEGREES)
                .to_radians();
        }
    }

    /// Keeps the chat's player names current and sends what its input line asks the server.
    fn serve_chat_suggestions(&mut self) {
        let generation = self.world.players.generation();
        if self.chat_players != generation {
            self.chat_players = generation;
            let names = self.world.players.names().map(str::to_string).collect();
            self.chat.set_players(names);
        }
        if let Some(send) = self.chat.take_request()
            && let Some(net) = &self.net
            && let Err(error) = send.deliver(&net.sender)
        {
            log::warn!("cannot send a chat packet: {error}");
        }
    }

    /// The chunk at `at` is in and the 16 block section around it has no blocks.
    fn in_loaded_air(&self, at: [f64; 3]) -> bool {
        let [x, y, z] = at.map(|v| v.floor() as i32);
        let (x0, y0, z0) = (x & !15, y & !15, z & !15);
        self.world.column(x >> 4, z >> 4).is_some()
            && (0..4096).all(|i| {
                let block = self
                    .world
                    .block(x0 + (i & 15), y0 + (i >> 8), z0 + ((i >> 4) & 15));
                block.is_none_or(|state| state == mako_world_v774::AIR)
            })
    }

    /// Closes the loading screen once the player's section can be built, as the real client does.
    fn update_loading(&mut self, now: Instant) {
        if !self.loading.is_open() {
            return;
        }
        #[cfg(feature = "dev")]
        let held = self
            .shots
            .as_ref()
            .is_some_and(|shots| shots.holds_loading());
        #[cfg(not(feature = "dev"))]
        let held = false;
        let ready = !held && self.local.is_positioned() && {
            let at = self.local.position();
            let (cx, cz) = ((at[0].floor() as i32) >> 4, (at[2].floor() as i32) >> 4);
            let bottom = f64::from(self.world.dimension.min_y);
            let outside =
                at[1] < bottom || at[1] >= bottom + f64::from(self.world.dimension.height);
            terrain_ready(
                self.local.is_dead(),
                outside,
                self.loading.placed_in_air(),
                || {
                    neighbours_loaded(cx, cz, |x, z| self.world.column(x, z).is_some())
                        && (self.gfx.is_none() || !self.dirty.has_column(cx, cz))
                },
            )
        };
        if let Some(open) = self.loading.update(now, ready) {
            // Player Loaded goes out ahead of this tick's movement, as in the real client.
            self.local.finish_loading(&mut self.outgoing);
            log::info!(
                "loading screen closed after {} ms ({})",
                open.as_millis(),
                if ready { "terrain loaded" } else { "timed out" }
            );
            self.take_mouse_after_loading();
        }
    }

    /// The real client holds the mouse as soon as no screen is left: a join needs no click.
    fn take_mouse_after_loading(&mut self) {
        #[cfg(feature = "dev")]
        if self.shots.is_some() {
            return;
        }
        let focused = self.gfx.as_ref().is_some_and(|gfx| gfx.window.has_focus());
        if takes_mouse(
            focused,
            [
                self.chat.is_open(),
                self.pause.is_open(),
                self.inventory_open,
                self.death.screen_open(),
                self.server_screens.is_open(),
                self.advancements.is_open(),
                self.consent.is_some(),
                self.pack_screen.is_some(),
                self.worlds.is_some(),
            ],
        ) {
            self.set_grab(true);
        }
    }

    /// Places the camera the picture is taken from: the player's own, or backed off along the
    /// view for the F5 views. The player's camera, movement and packets do not change.
    fn update_view(&mut self) {
        self.view_cam = self.camera;
        self.view_in_water = self.local.eyes_in_water();
        let sleeping = if self.local.physics().pose == mako_physics_v774::pose::Pose::Sleeping {
            let feet = self.local.position();
            crate::v774_view::bed_facing_yaw(
                &WorldCollider::new(&self.world, &self.assets.registry),
                feet,
            )
        } else {
            None
        };
        if self.perspective.is_first() || !self.in_world_view() {
            if let Some(bed) = sleeping {
                self.view_cam.yaw = (-bed).to_radians();
                self.view_cam.pitch = 0.0;
                let lift = DVec3::Y * crate::v774_view::SLEEPING_CAMERA_LIFT;
                self.view_cam.set_eye(self.camera.eye() + lift);
            }
            return;
        }
        let collider = crate::v774_view::CameraWorld(
            WorldCollider::new(&self.world, &self.assets.registry).with_table(&self.assets.physics),
        );
        let eye = self.camera.eye();
        let view = view_for(
            self.perspective,
            &collider,
            eye.to_array(),
            self.local.yaw(),
            if sleeping.is_some() {
                0.0
            } else {
                self.local.pitch()
            },
            &mut self.view_boxes,
        );
        self.view_cam.set_eye(DVec3::from_array(view.eye));
        self.view_in_water = crate::v774_view::point_in_water(&collider.0, view.eye);
        self.view_cam.yaw = (180.0 - view.yaw).to_radians();
        self.view_cam.pitch = (-view.pitch)
            .clamp(-MAX_PITCH_DEGREES, MAX_PITCH_DEGREES)
            .to_radians();
    }

    /// The time the toasts and the spectator menu run on: the harness tick in a tick clocked shot, else `now`.
    fn toast_clock(&self, now: Instant) -> Instant {
        #[cfg(feature = "dev")]
        if entities::SHOT_TICK_CLOCK.load(std::sync::atomic::Ordering::Relaxed) {
            return self.shot_epoch + std::time::Duration::from_millis(50) * self.shot_last_tick;
        }
        now
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let raw_dt = (now - self.last_frame).as_secs_f32();
        let dt = raw_dt.min(0.1);
        self.last_frame = now;
        self.frame_ms = raw_dt * 1000.0;
        if let Some(hook) = ACTIVITY_HOOK.get() {
            hook(if self.worlds.is_some() {
                0
            } else if self.singleplayer {
                1
            } else {
                2
            });
        }
        self.stats_begin(now);
        let mut lap = Lap::start(self.stats_live);
        self.drain_network(event_loop);
        self.poll_packs(event_loop);
        self.update_loading(now);
        self.serve_chat_suggestions();
        if self.freecam {
            let speed = if self.controls.fast() {
                FLY_SPEED * FAST_FLY_FACTOR
            } else {
                FLY_SPEED
            };
            self.camera.translate(self.controls.movement(), dt, speed);
        } else {
            self.step_player(dt, raw_dt);
        }
        self.update_view();
        let eye = self.view_cam.eye();
        self.sounds
            .set_listener(eye, 180.0 - self.view_cam.yaw.to_degrees());
        if let Some(s) = self.frame_stats.as_mut().filter(|_| self.stats_live) {
            s.phase(0, lap.lap());
        }
        self.mesh_dirty();
        if let Some(s) = self.frame_stats.as_mut().filter(|_| self.stats_live) {
            s.phase(3, lap.lap());
        }
        #[cfg(feature = "dev")]
        self.drive_shots(event_loop, now);
        self.day.advance(dt);
        self.weather.advance(dt);
        self.debug.frames.advance(dt);
        self.hand.advance(dt);
        let first_person = self.perspective.is_first();
        self.local.set_first_person(first_person);
        let scoping = self.in_world_view() && first_person && self.local.scoping();
        let third_person = !first_person && self.in_world_view();
        let in_bed = self.local.sleeping() && self.in_world_view();
        let zoom_hides_hand = v774_hud_mods::zoom_hides_hand(&self.mod_hud.mods);
        let hand_visible = self.world_on_screen()
            && !self.hud_hidden
            && first_person
            && !self.local.sleeping()
            && !zoom_hides_hand
            && self.local.has_hand()
            && !scoping;
        let fire_overlay = self.in_world_view() && first_person && self.local.fire_overlay();
        let vignette_shown = self.in_world_view() && !self.hud_hidden;
        let eyes_in_water = self.in_world_view() && self.view_in_water;
        let water_view = eyes_in_water.then(|| {
            let [x, y, z] = eye.to_array().map(|v| v.floor() as i32);
            let brightness = self.world.sky_light(x, y, z).map_or(1.0, |sky| {
                f32::from(sky.max(self.world.block_light(x, y, z).unwrap_or(0))) / 15.0
            });
            mako_render::water_overlay::WaterView {
                brightness,
                yaw_degrees: 180.0 - self.camera.yaw.to_degrees(),
                pitch_degrees: -self.camera.pitch.to_degrees(),
                alpha: mako_render::water_overlay::MODERN_OVERLAY_ALPHA,
            }
        });
        let hit = self.crosshair_hit();
        let target = hit.map(|hit| hit.pos);
        self.tick_particles(dt, hit);
        self.tick_music(dt);
        let outline = self.block_outline(target);
        let dig = self
            .local
            .dig_progress()
            .filter(|_| self.in_world_view())
            .map(|(pos, progress)| ([pos.x, pos.y, pos.z], progress));
        let debug_snapshot = self.debug.shown().then(|| self.debug_snapshot(target));
        let (biome_sky, biome_fog) = match mako_render::v774::biome_tint::installed() {
            Some(tints) if self.in_world_view() => {
                let at = eye.to_array();
                (
                    Some(biome_tint::blend_around(&self.world, tints, at, |v| {
                        v.sky_rgb()
                    })),
                    Some(biome_tint::blend_around(&self.world, tints, at, |v| {
                        v.fog_rgb()
                    })),
                )
            }
            _ => (None, None),
        };
        let in_end = self.in_world_view() && self.dimension_name == "minecraft:the_end";
        let button_sprites = self.button_sprites();
        self.send_book_packets();
        let own_default_uuid = self.dev_own_uuid();
        let zoom_playing = self.playing();
        let toast_now = self.toast_clock(now);
        let bundle_hover = self.bundle_hovered();
        if let Some(gfx) = &mut self.gfx {
            // The sky's void darkening counts from the world floor (y 0 in
            // 1.8.9, the dimension's minimum here).
            // The `darken` flag of any boss bar (a wither) dims the world.
            let darkening = self.world.ui.boss_bars.iter().any(|bar| bar.flags & 1 != 0);
            // Not clamped to 0.1 s: a slow frame must still move the fade by the time that passed.
            // The shot harness's tick clock counts the ticks that ran, not the wall time.
            let boss_dt = if entities::SHOT_TICK_CLOCK.load(std::sync::atomic::Ordering::Relaxed) {
                std::mem::take(&mut self.shot_boss_seconds)
            } else {
                raw_dt.min(1.0)
            };
            self.boss_darken = boss_darkening(self.boss_darken, darkening, boss_dt);
            let darken = self.boss_darken;
            // Sky and fog colours at full darkening, fitted on the same frames.
            let scaled = |color: Option<[f32; 3]>, factor: [f32; 3]| {
                color.map(|c| [0, 1, 2].map(|i| c[i] * (1.0 + (factor[i] - 1.0) * darken)))
            };
            let biome_sky = scaled(biome_sky, [0.945, 0.93, 0.95]);
            let biome_fog = scaled(biome_fog, [0.69, 0.585, 0.57]);
            // The fog flag (the ender dragon's bar sends music and fog, flags 6) tints the fog:
            // the real End frame with the bar against the same view after the dragon died went from
            // (18.2, 13.7, 24.5) to (21, 16, 21) at the sky.
            let fogging = self.world.ui.boss_bars.iter().any(|bar| bar.flags & 4 != 0);
            // The End's sky and fog are one colour, (18.2, 13.6, 24.4) on screen without a bar.
            let (biome_sky, biome_fog) = if in_end {
                let end = Some([18.2 / 255.0, 13.6 / 255.0, 24.4 / 255.0]);
                (end, end)
            } else {
                (biome_sky, biome_fog)
            };
            let biome_fog = if fogging {
                biome_fog.map(|c| [c[0] * 1.15, c[1] * 1.17, c[2] * 0.86])
            } else {
                biome_fog
            };
            gfx.renderer.set_boss_darken(darken);
            let sky_lift = entities::SHOT_SKY_LIFT.load(std::sync::atomic::Ordering::Relaxed);
            let sky_eye_y = eye.y + f64::from(sky_lift);
            let flat = self.flat_world && sky_lift == 0;
            gfx.renderer.set_sky_state(SkyState {
                time: self.day.time(),
                eye_y: (sky_eye_y - f64::from(self.world.dimension.min_y)) as f32,
                flat,
                void_plane: sky_eye_y < horizon_height(flat, self.world.dimension.min_y),
                dimension: if in_end {
                    mako_render::daylight::Dimension::End
                } else {
                    mako_render::daylight::Dimension::Overworld
                },
                medium: if eyes_in_water {
                    mako_world::Medium::Water
                } else {
                    mako_world::Medium::Air
                },
                modern_water_fog: true,
                modern_sky: true,
                biome_sky,
                biome_fog,
                ..SkyState::default()
            });
            gfx.renderer.set_water_view(water_view);
            gfx.renderer.advance_block_animations(f64::from(dt), true);
            Self::update_weather(
                gfx,
                &mut self.weather,
                &self.world,
                &self.assets,
                &self.options,
                [eye.x as f32, eye.y as f32, eye.z as f32],
                dt,
            );
            let batch = gfx.renderer.particle_batch_mut();
            batch.clear();
            batch.origin = self.view_cam.render_origin();
            let partial = f64::from(self.particle_clock / PARTICLE_TICK);
            self.effects.fill(batch, partial);
            self.particles.fill(batch, partial);
            gfx.renderer.set_outline_boxes(&outline);
            let changed = self.cracks.update(
                dig,
                self.view_cam.eye().as_vec3(),
                self.fire_clock,
                |[x, y, z]| self.world.block(x, y, z),
                &self.assets.models,
                &self.assets.registry,
            );
            if let Some((cubes, faces)) = changed {
                gfx.renderer.set_cracks(cubes);
                gfx.renderer.set_face_cracks(faces);
            }
            let boxes = gfx.renderer.boxes_mut();
            let origin = self.view_cam.render_origin();
            v774_debug_world::begin(boxes, origin);
            let height = gfx.window.inner_size().height.max(1) as f32;
            let lines = LineView {
                eye: (self.view_cam.eye() - origin.as_dvec3()).as_vec3(),
                forward: self.view_cam.forward(),
                per_pixel: 2.0 * (self.view_cam.fov_y / 2.0).tan() / height,
            };
            if self.debug.chunk_borders {
                let dimension = &self.world.dimension;
                let ceiling = dimension.min_y.saturating_add_unsigned(dimension.height);
                let feet = self.local.position();
                v774_debug_world::chunk_borders(boxes, &lines, feet, dimension.min_y, ceiling);
            }
            if self.debug.hitboxes {
                v774_debug_world::hitboxes(boxes, &lines, &self.world, self.local.entity_id());
            }
            for (slot, image) in self.entities.drain_uploads() {
                gfx.renderer.write_entity_v774_texture(
                    slot,
                    [image.width, image.height],
                    &image.rgba,
                );
            }
            let bobbing = if self.options.view_bobbing && !self.freecam {
                self.local.bobbing()
            } else {
                Bobbing::default()
            };
            let mut fire_frame = 0;
            if let Some(fire) = &mut self.assets.fire {
                fire_frame = fire.overlay_frame(self.fire_clock);
                fire.update(self.fire_clock, |slot, size, rgba| {
                    gfx.renderer.write_entity_v774_texture(slot, size, rgba)
                });
            }
            gfx.renderer.set_view_bobbing(self.options.view_bobbing);
            gfx.renderer.set_view_bob(bobbing);
            let tilt = if self.freecam {
                0.0
            } else {
                self.options.modern.get(Setting::DamageTilt)
            };
            // Distortion Effects scales the view distortion by its square; what it takes off
            // nausea shows as a green picture instead, while no portal overlay is up.
            let scale = self.options.modern.get(Setting::ScreenEffectScale);
            let portal = self.local.portal_intensity();
            let nausea = self.local.nausea_intensity();
            let distorted = view_distortion(
                portal.max(nausea) * scale * scale,
                self.local.distortion_angle(),
            );
            gfx.renderer
                .set_view_warp(self.hurt_view.eye(tilt) * distorted);
            let glow = if portal > 0.0 {
                0.0
            } else {
                nausea * (1.0 - scale)
            };
            let glint = GlintClock::new(
                f64::from(self.glint_seconds),
                self.options.modern.get(Setting::GlintSpeed),
            );
            let glint_strength = self.options.modern.get(Setting::GlintStrength);
            gfx.renderer
                .entities_v774_mut()
                .set_glint(glint, glint_strength);
            gfx.renderer
                .hand_v774_mut()
                .set_glint(glint, glint_strength);
            let eye_light = {
                let [x, y, z] = eye.to_array().map(|v| v.floor() as i32);
                let sky = self.world.sky_light(x, y, z).unwrap_or(15);
                sky.max(self.world.block_light(x, y, z).unwrap_or(0))
            };
            // The picture harness shoots seconds after joining, when the vignette of the join would
            // still darken the corners; the real client's frames are taken long after it has faded.
            #[cfg(feature = "dev")]
            let faded = if self.shots.is_some() { 60.0 } else { dt };
            #[cfg(not(feature = "dev"))]
            let faded = dt;
            self.vignette = vignette_next(self.vignette, eye_light, faded);
            let worn = self.local.camera_overlays(&self.world);
            if worn
                .iter()
                .zip(&self.camera_overlays)
                .any(|(now, drawn)| *now != drawn.as_deref())
            {
                let jar = &mut self.assets.jar;
                let images: Vec<_> = worn
                    .iter()
                    .flatten()
                    .filter_map(|id| overlay_image(jar, id))
                    .collect();
                let image = stack_overlays(images);
                gfx.renderer
                    .set_camera_overlay_texture(image.as_ref().map(|(image, blur)| (image, *blur)));
                self.camera_overlays = worn.map(|id| id.map(Into::into));
            }
            let worn_overlay = self.camera_overlays.iter().any(Option::is_some);
            let time = self.local.screen_time();
            let passed = (time - std::mem::replace(&mut self.spyglass_time, time)).max(0.0);
            self.spyglass_size = if scoping {
                spyglass_opening(self.spyglass_size, passed)
            } else {
                SPYGLASS_OPENING
            };
            gfx.renderer.set_screen_overlay(OverlayView {
                pumpkin: vignette_shown && first_person && worn_overlay,
                portal: (vignette_shown && portal > 0.0).then(|| PortalView {
                    frame: u64::from(self.local.screen_ticks()),
                    alpha: portal_alpha(portal),
                }),
                nausea: (vignette_shown && glow > 0.0).then_some(glow),
                spyglass: (scoping && !self.hud_hidden).then_some(self.spyglass_size),
                fire: fire_overlay.then_some(FireView {
                    frame: fire_frame,
                    drop: 0.0,
                    alpha: FIRE_ALPHA,
                }),
                vignette: vignette_drawn(
                    vignette_shown,
                    self.options.modern.on(Setting::Vignette),
                    self.vignette,
                ),
                freeze: Some(freeze_alpha(self.local.frozen_ticks()))
                    .filter(|alpha| vignette_shown && *alpha > 0.0),
                ..OverlayView::default()
            });
            self.map_draw.begin_frame();
            if hand_visible {
                let uuid = self
                    .player
                    .session
                    .as_ref()
                    .and_then(|session| parse_uuid(&session.uuid))
                    .unwrap_or(own_default_uuid);
                // The same lightmap as the entities', so the hand is dim at night.
                let (brightness, tint) =
                    self.entities
                        .light_at(&self.world, self.local.eye().as_vec3(), 0.0);
                let frame = self.local.hand_frame();
                let off = self.local.off_hand_frame();
                let name = |slot: &Slot| {
                    if slot.is_empty() {
                        return None;
                    }
                    let name = self.world.item_name(slot.item_id)?;
                    Some(
                        v774_item_use::loaded_crossbow_model(name, slot, |id| {
                            self.world.item_name(id)
                        })
                        .unwrap_or(name),
                    )
                };
                let scene = HandScene {
                    main: HandItem {
                        name: name(frame.visible),
                        lowered: frame.lowered,
                        glint: crate::v774_hud::glints(frame.visible, &self.world.registries),
                    },
                    off: HandItem {
                        name: name(off.visible),
                        lowered: off.lowered,
                        glint: crate::v774_hud::glints(off.visible, &self.world.registries),
                    },
                    left_handed: self.options.modern.int(Setting::MainHand) == 0,
                    sway: frame.sway,
                    skin: self.entities.own_skin(&self.world, uuid),
                    invisible: crate::v774_hand::own_skin_hidden(
                        self.local.has_effect("minecraft:invisibility"),
                        self.local.game_mode() == 3,
                    ),
                    brightness,
                    tint,
                    yaw: self.local.yaw(),
                    pitch: self.local.pitch(),
                    bobbing,
                    using: self.local.hand_use(),
                };
                let held_map = (scene.main.name == Some("minecraft:filled_map"))
                    .then(|| {
                        frame.visible.added.iter().find_map(|c| match c {
                            mako_protocol::v774::slot::DataComponent::MapId(id) => Some(*id),
                            _ => None,
                        })
                    })
                    .flatten();
                let bake = |name: &str| {
                    let dir = MinecraftDir::locate().ok()?;
                    dir.version(VERSION_ID)
                        .ok()?
                        .with_packs(v774_packs::current_stack())
                        .held_item_v774(name)
                };
                let uploads = if let Some(id) = held_map {
                    let (matrix, off_upload) = self.hand.fill_map(
                        &scene,
                        scene.off.name.is_none(),
                        entities::offhand_item_slot(),
                        bake,
                        gfx.renderer.hand_v774_mut(),
                    );
                    self.map_draw.draw(
                        &self.maps,
                        id,
                        maps::Placement {
                            matrix,
                            mount: maps::Mount::Held,
                            brightness: brightness * maps::HELD_LIGHT,
                        },
                        gfx.renderer.hand_v774_mut(),
                        &mut |path| {
                            let dir = MinecraftDir::locate().ok()?;
                            dir.version(VERSION_ID).ok()?.read(path).ok()
                        },
                    );
                    [None, off_upload]
                } else {
                    self.hand.fill(
                        &scene,
                        [entities::held_item_slot(), entities::offhand_item_slot()],
                        bake,
                        gfx.renderer.hand_v774_mut(),
                    )
                };
                for upload in uploads.into_iter().flatten() {
                    if !gfx.renderer.write_entity_v774_texture(
                        upload.slot,
                        upload.size,
                        &upload.rgba,
                    ) {
                        log::warn!("held item texture rejected");
                    }
                }
            } else {
                gfx.renderer.hand_v774_mut().clear();
            }
            // The renderer keeps the size from the last resize event; asking
            // the window costs a windowing round trip (about 60 us on X11).
            let (view_width, view_height) = gfx.renderer.size();
            let aspect = view_width as f32 / (view_height.max(1) as f32);
            let blocks = WorldCollider::new(&self.world, &self.assets.registry)
                .with_table(&self.assets.physics);
            let local = (self.local.entity_id(), self.local.eye().to_array());
            self.entities
                .advance_projectiles(dt, &self.world, &blocks, local);
            let looks = entities::falling::BlockLooks {
                registry: &self.assets.registry,
                models: &self.assets.models,
                smooth: self.terrain.smooth_lighting,
            };
            self.entities
                .advance_falling(dt, &self.world, &blocks, looks);
            for at in self.entities.drain_return_sounds() {
                self.sounds.play_event(
                    TRIDENT_RETURN_SOUND,
                    Some(at),
                    TRIDENT_RETURN_VOLUME,
                    1.0,
                    mako_audio::Category::Neutral,
                );
            }
            // Tamed animals name their owner by the uuid the server knows.
            self.local
                .set_uuid(self.net.as_ref().map_or(own_default_uuid, |net| net.uuid));
            let own_uuid = self
                .player
                .session
                .as_ref()
                .and_then(|session| parse_uuid(&session.uuid))
                .unwrap_or(own_default_uuid);
            let boat_yaw = self
                .local
                .controlled_vehicle()
                .filter(|_| {
                    self.world
                        .entities
                        .get(self.local.vehicle_id().unwrap_or(0))
                        .is_some_and(|e| {
                            self.world
                                .registries
                                .entity_type_name(e.kind)
                                .is_some_and(|n| n.ends_with("boat") || n.ends_with("raft"))
                        })
                })
                .map(|v| v.2);
            self.entities.set_own_ride_yaw(boat_yaw);
            // A sleeper sees their own body lying in the bed (real frames, `1.21.11-shots-sleep`).
            let own_shown = third_person || in_bed;
            self.entities.set_own(own_shown.then(|| {
                Self::own_view(
                    &self.local,
                    &self.world,
                    own_uuid,
                    &self.empty_slot,
                    self.options.modern.int(Setting::MainHand) == 0,
                    self.options.skin_parts_byte(),
                )
            }));
            let scene = entities::EntityScene {
                world: &self.world,
                camera: &self.view_cam,
                aspect,
                dt,
                local_id: self.local.entity_id(),
                render_distance: self.render_distance,
                water: Some(blocks),
            };
            let eye = self.camera.eye();
            self.entities.prepare_items(
                &self.world,
                [eye.x, eye.y, eye.z],
                f64::from(self.render_distance) * 16.0 + 16.0,
                &mut |name| {
                    let dir = MinecraftDir::locate().ok()?;
                    let mut jar = dir.version(VERSION_ID).ok()?;
                    // `model:block/hopper` is a block model an entity carries, not an item.
                    if let Some(model) = name.strip_prefix("model:") {
                        jar.held_model_v774(model)
                    } else if let Some(state) = name.strip_prefix("state:") {
                        // A cart's or a block display's block, by state id.
                        let registry = &self.assets.registry;
                        let id = state.parse().ok()?;
                        let short = registry.short_name(id)?;
                        let properties: Vec<(&str, &str)> = registry
                            .state(id)?
                            .properties
                            .iter()
                            .map(|(key, value)| (key.as_ref(), value.as_ref()))
                            .collect();
                        registry
                            .state(id)
                            .and_then(|info| block_entity_sprite(&mut jar, short, &info.properties))
                            .or_else(|| jar.held_state_v774(short, &properties))
                            .or_else(|| jar.held_model_v774(&format!("block/{short}")))
                    } else {
                        jar.held_item_v774(name)
                    }
                },
            );
            self.entities.prepare_hanging(
                &self.world,
                [eye.x, eye.y, eye.z],
                f64::from(self.render_distance) * 16.0 + 16.0,
                &mut |path| {
                    let dir = MinecraftDir::locate().ok()?;
                    dir.version(VERSION_ID).ok()?.read(path).ok()
                },
            );
            // Opened once, and only when a trim has to be baked.
            let mut trim_jar = None;
            self.entities.prepare_trims(
                &self.world,
                [eye.x, eye.y, eye.z],
                f64::from(self.render_distance) * 16.0 + 16.0,
                &mut |path| {
                    if trim_jar.is_none() {
                        trim_jar = MinecraftDir::locate().ok()?.version(VERSION_ID).ok();
                    }
                    trim_jar.as_mut()?.read(path).ok()
                },
            );
            self.entities.prepare_passive(
                &self.world,
                [eye.x, eye.y, eye.z],
                f64::from(self.render_distance) * 16.0 + 16.0,
                &mut |path| {
                    let dir = MinecraftDir::locate().ok()?;
                    dir.version(VERSION_ID).ok()?.read(path).ok()
                },
            );
            self.entities.set_lighting(gfx.renderer.world().lighting());
            self.entities
                .set_scale_attribute(self.local.scale_attribute_id());
            self.entities.light_falling(&scene, looks);
            self.entities.fill(&scene, gfx.renderer.entities_v774_mut());
            let game_ticks = self.shot_game_time.unwrap_or_else(|| {
                self.game_ticks + f64::from(self.particle_clock / PARTICLE_TICK).clamp(0.0, 1.0)
            });
            // Clouds move with the world's age, which a shot takes from the real client's run.
            gfx.renderer
                .set_cloud_ticks(self.shot_world_time.unwrap_or(game_ticks));
            #[cfg(feature = "dev")]
            if self.shots.is_some() {
                gfx.renderer
                    .set_cloud_layer(Some(crate::v774_shots::harness_cloud_layer()));
            }
            for frame_map in self.entities.drain_frame_maps() {
                self.map_draw.draw(
                    &self.maps,
                    frame_map.id,
                    maps::Placement {
                        matrix: frame_map.matrix,
                        mount: maps::Mount::Framed,
                        brightness: frame_map.brightness,
                    },
                    gfx.renderer.entities_v774_mut(),
                    &mut |path| {
                        let dir = MinecraftDir::locate().ok()?;
                        dir.version(VERSION_ID).ok()?.read(path).ok()
                    },
                );
            }
            self.banners.fill(
                &self.world,
                &self.assets.registry,
                [eye.x, eye.y, eye.z],
                game_ticks,
                gfx.renderer.entities_v774_mut(),
                &mut |path| {
                    let dir = MinecraftDir::locate().ok()?;
                    dir.version(VERSION_ID).ok()?.read(path).ok()
                },
            );
            self.skulls.fill(
                &self.world,
                &self.assets.registry,
                [eye.x, eye.y, eye.z],
                game_ticks,
                &mut self.entities,
                gfx.renderer.entities_v774_mut(),
            );
            let readers = block_things::book_readers(&self.world, &self.local);
            // Opened once for all the textures a frame may load.
            let mut jar = None;
            self.block_things.fill(
                &self.world,
                &self.assets.registry,
                [eye.x, eye.y, eye.z],
                &readers,
                (self.particle_clock / PARTICLE_TICK).clamp(0.0, 1.0),
                game_ticks,
                Instant::now(),
                gfx.renderer.entities_v774_mut(),
                &mut |path| {
                    if jar.is_none() {
                        jar = MinecraftDir::locate().ok()?.version(VERSION_ID).ok();
                    }
                    jar.as_mut()?.read(path).ok()
                },
            );
            self.lids.fill(
                &self.world,
                [eye.x, eye.y, eye.z],
                (self.particle_clock / PARTICLE_TICK).clamp(0.0, 1.0),
                gfx.renderer.entities_v774_mut(),
                &mut |path| {
                    let dir = MinecraftDir::locate().ok()?;
                    dir.version(VERSION_ID).ok()?.read(path).ok()
                },
            );
            for (slot, image) in self.map_draw.drain_uploads() {
                gfx.renderer.write_entity_v774_texture(
                    slot,
                    [image.width, image.height],
                    &image.rgba,
                );
            }
            for (slot, image) in self.lids.drain_uploads() {
                gfx.renderer.write_entity_v774_texture(
                    slot,
                    [image.width, image.height],
                    &image.rgba,
                );
            }
            for (slot, image) in self.block_things.drain_uploads() {
                gfx.renderer.write_entity_v774_texture(
                    slot,
                    [image.width, image.height],
                    &image.rgba,
                );
            }
            for (slot, image) in self.banners.drain_uploads() {
                gfx.renderer.write_entity_v774_texture(
                    slot,
                    [image.width, image.height],
                    &image.rgba,
                );
            }
            for (slot, image) in self.entities.drain_item_uploads() {
                gfx.renderer.write_entity_v774_texture(
                    slot,
                    [image.width, image.height],
                    &image.rgba,
                );
            }
            for (slot, image) in self.entities.drain_trim_uploads() {
                gfx.renderer.write_entity_v774_texture(
                    slot,
                    [image.width, image.height],
                    &image.rgba,
                );
            }
            for (slot, image) in self.entities.drain_passive_uploads() {
                gfx.renderer.write_entity_v774_texture(
                    slot,
                    [image.width, image.height],
                    &image.rgba,
                );
            }
            for (slot, image) in self.entities.drain_hanging_uploads() {
                gfx.renderer.write_entity_v774_texture(
                    slot,
                    [image.width, image.height],
                    &image.rgba,
                );
            }
            for (hash, face, hat) in self.entities.drain_faces() {
                self.server_hud.heads.accept(hash, face, hat);
            }
            for ((x, y), image) in self.server_hud.heads.drain_uploads() {
                if !gfx.renderer.set_gui_region(x, y, &image) {
                    log::warn!("cannot upload a tab list face at {x},{y}");
                }
            }
            if self.hud_hidden || self.worlds.is_some() {
                gfx.renderer.entities_mut().clear();
            } else {
                let tags = TagScene {
                    world: &self.world,
                    motions: &self.entities.motions,
                    camera: &self.view_cam,
                    local_id: self.local.entity_id(),
                    local_name: &self.player.name,
                    lang: self.chat.lang(),
                    style: self.tag_style,
                    scale_attribute: self.local.scale_attribute_id(),
                    lighting: gfx.renderer.world().lighting(),
                };
                self.server_hud
                    .tags
                    .fill(&tags, gfx.renderer.entities_mut());
            }
            if self.worlds.is_none() {
                let signs = SignScene {
                    world: &self.world,
                    registry: &self.assets.registry,
                    camera: &self.view_cam,
                    lang: self.chat.lang(),
                };
                self.sign_text.fill(&signs, gfx.renderer.entities_mut());
                let lighting = gfx.renderer.world().lighting();
                let displays = DisplayScene {
                    world: &self.world,
                    camera: &self.view_cam,
                    aspect: view_width as f32 / (view_height.max(1) as f32),
                    lang: self.chat.lang(),
                    dt,
                    light: &|sky, block| lighting.light(sky, block),
                };
                self.displays.fill(&displays, gfx.renderer.entities_mut());
            }
            let mut input = HudInput::from_player(&self.local, self.grabbed, self.freecam);
            input.attack_indicator =
                AttackIndicator::from_option(self.options.modern.int(Setting::AttackIndicator));
            input.left_handed = self.options.modern.int(Setting::MainHand) == 0;
            // F5 has no crosshair, and F3 draws its own.
            let collider = WorldCollider::new(&self.world, &self.assets.registry)
                .with_table(&self.assets.physics);
            input.crosshair = self.perspective.is_first()
                && debug_snapshot.is_none()
                && self
                    .local
                    .crosshair_shown(&self.world, &self.assets.registry, &collider);
            input.mount_health = self.local.mount_health(&self.world);
            follow_waypoints(&mut self.hud.locator, &self.world, &self.entities.motions);
            let eye = self.view_cam.eye();
            input.view = LocatorView {
                eye: eye.to_array(),
                feet: self.local.feet(),
                yaw: 180.0 - self.view_cam.yaw.to_degrees(),
                pitch: -self.view_cam.pitch.to_degrees(),
                fov_y: self.camera.fov_y,
            };
            if let Some(scale) = self.shot_jump.filter(|_| input.mount_health.is_some()) {
                input.jump_bar = Some((scale, self.shot_jump_rest));
            }
            if input.attack_indicator == AttackIndicator::Crosshair
                && input.grabbed
                && input.attack_strength >= 1.0
            {
                let collider = WorldCollider::new(&self.world, &self.assets.registry)
                    .with_table(&self.assets.physics);
                let world = &self.world;
                input.attack_ready = self.local.attack_ready(
                    &collider,
                    || pick_targets(world, self.local.scale_attribute_id()),
                    |id| {
                        world
                            .entities
                            .get(id)
                            .and_then(|entity| world.registries.entity_type_name(entity.kind))
                            .is_some_and(is_living)
                    },
                );
            }
            self.assets.icons.begin_frame();
            let (width, height) = gfx.renderer.size();
            let scale = crate::hud::scale_for(width, height, self.options.gui_scale);
            let preview_shown = self.inventory_open
                && self.creative.is_none()
                && !self.containers.is_open(&self.world.inventory)
                && !table_open(&self.world.inventory);
            let creative_model = self
                .creative
                .as_ref()
                .filter(|_| self.inventory_open)
                .and_then(|creative| {
                    creative.player_model((width as f32 / scale, height as f32 / scale))
                });
            #[allow(unused_mut)]
            let mut preview_uuid = own_uuid;
            #[cfg(feature = "dev")]
            if self.shots.is_some() {
                preview_uuid = 0;
            }
            let menu_dolls =
                !self.inventory_open && self.mod_menu.as_ref().is_some_and(|menu| menu.is_open());
            let place = if preview_shown {
                let origin = crate::v774_hud::inventory_origin(
                    self.recipe_book.layout(width as f32 / scale),
                    height as f32 / scale,
                );
                let mouse = (self.cursor.0 / scale, self.cursor.1 / scale);
                Some(PreviewPlace {
                    at: (
                        origin.0 + crate::v774_hud::INV_PREVIEW_FEET.0,
                        origin.1 + crate::v774_hud::INV_PREVIEW_FEET.1,
                    ),
                    look: (
                        (origin.0 + crate::v774_hud::INV_PREVIEW_LOOK.0 - mouse.0).round(),
                        (origin.1 + crate::v774_hud::INV_PREVIEW_LOOK.1 - mouse.1).round(),
                    ),
                    scale: mako_render::player_model::INVENTORY_MODEL_SCALE,
                })
            } else if let Some(model) = creative_model {
                let mouse = (self.cursor.0 / scale, self.cursor.1 / scale);
                Some(PreviewPlace {
                    at: model.feet,
                    look: (
                        (model.look.0 - mouse.0).round(),
                        (model.look.1 - mouse.1).round(),
                    ),
                    scale: model.scale,
                })
            } else if !self.inventory_open {
                self.mod_hud
                    .doll_view(self.local.pitch())
                    .map(|view| PreviewPlace {
                        at: view.at,
                        look: view.look,
                        scale: view.scale,
                    })
            } else {
                None
            };
            // The real client's inventory shows the skin of its session uuid (0 in the
            // oracle: slim Alex), not of the offline uuid the server knows it by.
            let preview_input = PreviewInput {
                place,
                uuid: preview_uuid,
                selected: self.local.selected_slot(),
                hidden: crate::v774_hand::own_skin_hidden(
                    self.local.has_effect("minecraft:invisibility"),
                    self.local.game_mode() == 3,
                ),
                left_handed: self.options.modern.int(Setting::MainHand) == 0,
            };
            if menu_dolls {
                gfx.renderer.set_gui_v774_at(None);
            } else {
                refresh_player_preview(
                    preview_input,
                    &self.world,
                    &mut self.entities,
                    &mut self.preview_shown,
                    &mut gfx.renderer,
                );
            }
            let renderer = &gfx.renderer;
            if self.pause.is_open() {
                let icons = &mut self.assets.icons;
                let mut upload =
                    |slot, image: &mako_assets::Image| renderer.set_server_icon(slot, image);
                self.pause.resolve_roll_icons(&mut |key, image| {
                    icons.slot_with(key, &mut upload, |_| Some(image.clone()))
                });
            }
            if let Some(worlds) = &mut self.worlds {
                let icons = &mut self.assets.icons;
                let mut upload =
                    |slot, image: &mako_assets::Image| renderer.set_server_icon(slot, image);
                worlds.resolve_icons(&mut |key, image| {
                    icons.slot_with(key, &mut upload, |_| Some(image.clone()))
                });
            }
            if let Some(screen) = &mut self.pack_screen {
                let icons = &mut self.assets.icons;
                let mut upload =
                    |slot, image: &mako_assets::Image| renderer.set_server_icon(slot, image);
                screen.resolve_icons(&mut |key, image| {
                    icons.slot_with(key, &mut upload, |_| Some(image.clone()))
                });
            }
            let icon_cache = &mut self.assets.icons;
            let banner_cache = &mut self.icon_banners;
            // The clock and compass frames of this moment (overworld only: elsewhere both spin
            // at random, which is not measured, so they keep frame 0).
            let in_overworld = self.dimension_name == "minecraft:overworld";
            use crate::v774_dynamic_icons as dynamic;
            let needle_ticks = f64::from(dt) * 20.0;
            let clock_frame = if in_overworld {
                let target = dynamic::clock_angle(self.day.time().rem_euclid(24000.0));
                let angle = self
                    .clock_needle
                    .advance(needle_ticks, target, dynamic::CLOCK_SPRING);
                Some(dynamic::clock_frame(angle))
            } else {
                // Measured (run 50613421111, 80 ticks in the Nether and the End): frame 0.
                self.clock_needle.reset();
                Some(0)
            };
            let [player_x, _, player_z] = self.local.position();
            let compass_target = self
                .spawn
                .as_ref()
                .filter(|(dimension, _)| *dimension == self.dimension_name)
                .map(|(_, at)| {
                    dynamic::compass_angle((player_x, player_z), self.local.yaw(), (at[0], at[2]))
                });
            let compass_frame = match compass_target {
                Some(target) => {
                    let angle =
                        self.compass_needle
                            .advance(needle_ticks, target, dynamic::COMPASS_SPRING);
                    Some(dynamic::compass_frame(angle))
                }
                None => {
                    // No spawn in this dimension: measured at frame 8 for 80 ticks (same run).
                    self.compass_needle.reset();
                    Some(8)
                }
            };
            let dimension_now = self.dimension_name.as_str();
            let player_yaw = self.local.yaw();
            let mut icon_slot = |name: &str| {
                let mut upload =
                    |slot, image: &mako_assets::Image| renderer.set_server_icon(slot, image);
                let frame = match name {
                    "minecraft:clock" => clock_frame,
                    "minecraft:compass" => compass_frame,
                    _ => None,
                };
                let lodestone = crate::v774_dynamic_icons::parse_lodestone_key(name)
                    .filter(|(dimension, ..)| *dimension == dimension_now)
                    .map(|(_, x, z)| {
                        dynamic::compass_frame(dynamic::compass_angle(
                            (player_x, player_z),
                            player_yaw,
                            (x, z),
                        ))
                    });
                let item = if lodestone.is_some() {
                    "minecraft:compass"
                } else {
                    name
                };
                if let Some(texture) = lodestone
                    .or(frame)
                    .and_then(|frame| crate::v774_dynamic_icons::frame_texture(item, frame))
                {
                    return icon_cache.slot_with(&texture.clone(), &mut upload, |read| {
                        crate::v774_icons::build_frame_icon(read, &texture)
                    });
                }
                match name.split_once('|') {
                    Some(("tile", texture)) => icon_cache.slot_with(name, &mut upload, |read| {
                        crate::v774_icons::build_frame_icon(read, texture)
                    }),
                    Some(("open", pair)) => icon_cache.slot_with(name, &mut upload, |read| {
                        let (bag, item) = pair.split_once('|')?;
                        crate::v774_icons::build_open_bundle_icon(read, bag, item)
                    }),
                    Some((item, layers)) => icon_cache.slot_with(name, &mut upload, |read| {
                        match layers.strip_prefix("tint:") {
                            Some(hex) => crate::v774_icons::build_icon_tinted(
                                read,
                                item,
                                u32::from_str_radix(hex, 16).ok(),
                            ),
                            None => banner_item_icon(banner_cache, item, layers, read),
                        }
                    }),
                    None => icon_cache.slot(name, &mut upload),
                }
            };
            self.pause.resolve_stat_icons(&mut icon_slot);
            let switcher_icons = self.switcher.is_open().then(|| {
                MODES.map(|(_, _, item)| SlotIcon {
                    count: 1,
                    slot: icon_slot(item),
                    ..SlotIcon::EMPTY
                })
            });
            let (cooldowns, partial) = self.local.item_cooldowns();
            let mut resolve = Cooling {
                icon: icon_slot,
                cooldowns,
                partial,
            };
            let mut icons = menu_icons(
                &self.world.inventory,
                &self.world.registries,
                &self.assets.items,
                &mut resolve,
            );
            if self.advancements.needs_icons() {
                let lookups = &self.world.registries;
                let items = &self.assets.items;
                self.advancements.resolve_icons(&mut |slot| {
                    let mut icon = slot_icon(slot, lookups, items, &mut resolve);
                    (icon.bar, icon.cooldown) = (None, 0);
                    icon
                });
                self.advancements
                    .resolve_backgrounds(&mut |key| resolve.icon(key));
            }
            input
                .hotbar
                .copy_from_slice(&icons[MENU_HOTBAR_FIRST..MENU_HOTBAR_END]);
            input.off_hand = icons
                .get(OFF_HAND_MENU_INDEX)
                .copied()
                .unwrap_or(SlotIcon::EMPTY);
            // The item definition shows an item being used as such everywhere, not only in hand.
            if let Some((off_hand, using)) = self.local.hand_use() {
                let slot = if off_hand {
                    OFF_HAND_MENU_INDEX
                } else {
                    MENU_HOTBAR_FIRST + usize::from(self.local.selected_slot().unsigned_abs())
                };
                let stage = self
                    .world
                    .inventory
                    .player_slots
                    .get(slot)
                    .filter(|slot| !slot.is_empty())
                    .and_then(|slot| self.world.item_name(slot.item_id))
                    .and_then(|name| v774_hand::use_model(name, using))
                    .filter(|model| !model.ends_with("trident_throwing"))
                    .and_then(|model| resolve.icon(model));
                let icon = if off_hand {
                    Some(&mut input.off_hand)
                } else {
                    input
                        .hotbar
                        .get_mut(usize::from(self.local.selected_slot().unsigned_abs()))
                };
                if let (Some(icon), Some(stage)) = (icon, stage) {
                    icon.slot = Some(stage);
                }
            }
            let mut tab_icons: Vec<SlotIcon> = Vec::new();
            let (carried, grid) = match (&self.creative, self.inventory_open) {
                (Some(creative), true) => {
                    let lookups = &self.world.registries;
                    let items = &self.assets.items;
                    let carried =
                        slot_icon(&self.world.inventory.cursor, lookups, items, &mut resolve);
                    let grid = creative
                        .grid_icons(&mut |slot| slot_icon(slot, lookups, items, &mut resolve));
                    tab_icons = creative
                        .tab_icon_ids()
                        .into_iter()
                        .map(|id| item_icon(id, 1, lookups, items, &mut resolve))
                        .collect();
                    (carried, grid)
                }
                (None, true) => {
                    let carried = slot_icon(
                        &self.world.inventory.cursor,
                        &self.world.registries,
                        &self.assets.items,
                        &mut resolve,
                    );
                    (carried, Vec::new())
                }
                _ => (SlotIcon::EMPTY, Vec::new()),
            };
            let container = self.inventory_open && self.containers.is_open(&self.world.inventory);
            let smelting = if container {
                self.containers.book_screen()
            } else {
                None
            };
            if let Some(screen) = smelting {
                let ctx = crate::v774_recipe_book::Ctx {
                    inventory: &self.world.inventory,
                    lookups: &self.world.registries,
                    items: &self.assets.items,
                    language: self.chat.lang(),
                };
                self.recipe_book.advance(dt * 20.0);
                self.recipe_book.prepare(screen, &ctx, &mut resolve);
                self.containers.set_book_open(self.recipe_book.is_open());
            }
            self.containers.advance_book(
                &self.world.inventory,
                std::time::Duration::from_secs_f32(dt.clamp(0.0, 1.0)),
            );
            if container {
                if self.containers.is_smithing() {
                    refresh_smithing_stand(
                        &self.world,
                        &self.assets.containers,
                        &mut self.stand_shown,
                        &gfx.renderer,
                    );
                }
                if self.containers.is_loom() {
                    #[cfg(feature = "dev")]
                    if self.shots.is_some() {
                        fake_loom_result(&mut self.world, &self.containers);
                    }
                    refresh_loom_flags(
                        &self.world,
                        &self.containers,
                        &mut self.banners,
                        &self.assets.containers,
                        &mut self.loom_flags,
                        &gfx.renderer,
                    );
                }
                if self.containers.is_cartography() {
                    refresh_map_preview(
                        &self.world,
                        &self.maps,
                        &mut self.containers,
                        &self.assets.containers,
                        &mut self.map_preview,
                        &gfx.renderer,
                    );
                }
                self.containers.prepare(
                    &self.world.inventory,
                    &self.world.registries,
                    &self.assets.items,
                    &mut resolve,
                );
            }
            let player = PlayerView {
                xp_level: self.local.xp_level(),
                creative: self.local.game_mode() == GAME_MODE_CREATIVE,
            };
            let mut table = (self.inventory_open && table_open(&self.world.inventory)).then(|| {
                table_icons(
                    &self.world.inventory,
                    &self.world.registries,
                    &self.assets.items,
                    &mut resolve,
                )
            });
            let bundle_view = bundle_hover.and_then(|menu| {
                let (inventory, lookups, items) = (
                    &self.world.inventory,
                    &self.world.registries,
                    &self.assets.items,
                );
                let stack = mako_world_v774::bundle::bundle_at(inventory, items, menu)?;
                let selected = mako_world_v774::bundle::selected(inventory, menu);
                let mut view = BundleView::new(stack, selected, items, &mut |slot| {
                    slot_icon(slot, lookups, items, &mut resolve)
                });
                if let Some(picked) = view
                    .selected
                    .and_then(|index| mako_world_v774::bundle::contents(stack).get(index))
                {
                    let mut lines =
                        crate::v774_tooltip::lines(picked, lookups, items, self.chat.lang());
                    lines.truncate(1);
                    view.selected_name =
                        crate::v774_tooltip::spans(lines).pop().unwrap_or_default();
                    // The slot shows the bag open with the picked item in it.
                    let open = lookups
                        .item_name(stack.item_id)
                        .zip(lookups.item_name(picked.item_id))
                        .and_then(|(bag, item)| resolve.icon(&format!("open|{bag}|{item}")));
                    if let (Some(open), Ok(menu)) = (open, usize::try_from(menu)) {
                        if container {
                            self.containers.set_icon(menu, open);
                        } else if let Some(table) = &mut table {
                            if let Some(icon) = table.get_mut(menu) {
                                icon.slot = Some(open);
                            }
                        } else if let Some(icon) = icons.get_mut(menu) {
                            icon.slot = Some(open);
                        }
                    }
                }
                Some(view)
            });
            let book_screen = self.inventory_open
                && self.creative.is_none()
                && !container
                && self.local.game_mode() != GAME_MODE_CREATIVE;
            if book_screen {
                let ctx = crate::v774_recipe_book::Ctx {
                    inventory: &self.world.inventory,
                    lookups: &self.world.registries,
                    items: &self.assets.items,
                    language: self.chat.lang(),
                };
                let screen = if table.is_some() {
                    Screen::Table
                } else {
                    Screen::Inventory
                };
                self.recipe_book.advance(dt * 20.0);
                self.recipe_book.prepare(screen, &ctx, &mut resolve);
            }
            let held = held_stack(&self.world.inventory, &self.local);
            let (lookups, items, lang) =
                (&self.world.registries, &self.assets.items, self.chat.lang());
            if self.net.is_some() {
                let mode = self.local.game_mode();
                if let Some(seen) = self.seen_mode.replace(mode)
                    && seen != mode
                {
                    self.previous_mode = Some(seen);
                }
            }
            self.hud.set_held(held, || {
                v774_item_name::display_name(held, lookups, items, lang)
            });
            self.hud.advance(dt, &input);
            self.titles.advance(dt);
            self.death.advance(dt);
            let (width, height) = gfx.renderer.size();
            let scale = crate::hud::scale_for(width, height, self.options.gui_scale);
            if let Some(s) = self.frame_stats.as_mut().filter(|_| self.stats_live) {
                s.phase(1, lap.lap());
            }
            // The glint's two periods both fit 3300 seconds at the default speed.
            self.glint_seconds = (self.glint_seconds + dt) % 3300.0;
            // The inventory screens list the effects beside their panel instead of the HUD.
            let gui_scale = if scale > 0.0 { scale } else { 1.0 };
            let size = (width as f32 / gui_scale, height as f32 / gui_scale);
            // A container or table screen has no effect list.
            let plain = !self.containers.is_open(&self.world.inventory)
                && !table_open(&self.world.inventory);
            let list_panel = self
                .inventory_open
                .then(|| effect_list_panel(self.creative.is_some(), plain, &self.recipe_book, size))
                .flatten();
            let looked_at = target.and_then(|pos| {
                let state = self.world.block(pos[0], pos[1], pos[2])?;
                let name = self.assets.registry.block_name(state)?;
                let key = format!("block.{}", name.replacen(':', ".", 1));
                Some((name, self.chat.lang().get(&key)?.as_str()))
            });
            let menu_open = self.mod_menu.as_ref().is_some_and(|menu| menu.is_open());
            self.mod_hud.update_items(
                &self.world.inventory,
                self.local.selected_slot(),
                &self.world.registries,
                &self.assets.items,
                &icons,
                &mut resolve,
                looked_at,
                menu_open,
            );
            let ui = gfx.renderer.ui_mut();
            ui.begin(width, height, scale);
            ui.set_icon_nudge(ICON_NUDGE);
            ui.set_glint_time(self.glint_seconds);
            ui.set_item_glint(glint, glint_strength);
            if let Some(worlds) = &self.worlds {
                let cursor = (
                    self.cursor.0 / scale.max(1.0),
                    self.cursor.1 / scale.max(1.0),
                );
                crate::v774_options::set_button_sprites(button_sprites);
                crate::v774_options::begin_buttons();
                // At the title the panorama turns behind the screen; over a world it is blurred.
                let in_world = self.local.is_positioned();
                let panorama =
                    (!in_world && self.assets.panorama.is_some()).then(|| worlds.seconds());
                worlds.draw(
                    ui,
                    cursor,
                    self.chat.lang(),
                    &self.assets.containers,
                    in_world || panorama.is_some(),
                );
                gfx.renderer.set_plain_panorama(panorama);
                gfx.renderer.set_background_blur(in_world);
                gfx.renderer
                    .set_background_look(mako_render::BlurLook::MENU);
                if self.screenshot_pending {
                    gfx.renderer.request_screenshot();
                }
                gfx.renderer.render(&self.camera);
                if std::mem::take(&mut self.screenshot_pending) {
                    self.save_screenshot(now);
                }
                return;
            }
            let menu_shows_hud = self.mod_menu.as_ref().is_some_and(|menu| menu.shows_hud());
            // The HUD editor draws the widgets itself, the boss bars and sidebar among them.
            let editing = menu_open && !menu_shows_hud;
            if !self.hud_hidden {
                if list_panel.is_some() {
                    input.effects.clear();
                }
                self.hud.draw(ui, &input);
                if input.game_mode == GAME_MODE_SPECTATOR
                    && let Some((menu, alpha)) = self.spectator_menu.menu(toast_now)
                {
                    let title = menu.title(self.chat.lang());
                    let heads = &self.server_hud.heads;
                    let entities = &mut self.entities;
                    crate::v774_hud::draw_spectator_menu(
                        ui,
                        menu,
                        alpha,
                        &title,
                        &self.hud.colors(),
                        &mut |ui, member, at, alpha| {
                            if heads.draw_large(ui, member.uuid, &member.properties, at, alpha) {
                                entities.request_skin(member.uuid, &member.properties);
                            }
                        },
                    );
                }
                let ping = if self.singleplayer || !self.mod_hud.wants_ping() {
                    None
                } else {
                    self.player
                        .session
                        .as_ref()
                        .and_then(|session| parse_uuid(&session.uuid))
                        .and_then(|uuid| self.world.players.get(uuid))
                        .map(|info| info.latency)
                };
                let [x, y, z] = self.local.position();
                let (flat, rise) = self.local.tick_motion();
                let (attack, use_item) = self.mod_hud.held();
                let mod_input = ModInput {
                    fps: self.debug.frames.fps(),
                    ping,
                    server: (!self.singleplayer).then_some(self.target_name.as_str()),
                    keys: self.controls.hud_keys(attack, use_item),
                    position: (!self.freecam).then_some((x, y, z)),
                    yaw: self.local.yaw(),
                    sprint: v774_hud_mods::sprint_state(
                        self.controls.sprint_toggled(),
                        self.local.sprinting(),
                        self.local.crouching(),
                    ),
                    sneak_toggled: self.controls.sneak_toggled(),
                    flying: self.local.flying(),
                    speed: Some((
                        (flat * TICKS_PER_SECOND) as f32,
                        (rise * TICKS_PER_SECOND) as f32,
                    )),
                    saturation: Some(self.local.vitals().saturation),
                    day: self.world_day,
                    server_pack: !self.server_packs.stack().is_empty(),
                    action_bar: (self.ui_style.action_bar_moved && self.ui_style.titles.action_bar)
                        .then(|| self.chat.action_line(now))
                        .flatten(),
                };
                self.mod_hud.remember(&mod_input);
                let lang = self.chat.lang();
                let hud = &mut self.server_hud;
                hud.bosses.sync(ui, &self.world.ui, lang, now);
                hud.sidebar
                    .sync(ui, &self.world.ui.scoreboard, &self.player.name, lang);
                let placed = |id| {
                    let mods = &self.mod_hud.mods;
                    mods.active(id)
                        .then(|| mods.config.saved_placement(id))
                        .flatten()
                };
                let boss_place = placed(mako_mods::BOSS_BAR);
                let board_place = placed(mako_mods::SCOREBOARD);
                if debug_snapshot.is_none() {
                    let screen = ui.size();
                    let none = Rect::new(0.0, 0.0, 0.0, 0.0);
                    let mut server = [(mako_mods::BOSS_BAR, none, 1.0); 2];
                    let mut shown = 0;
                    for (id, place) in [
                        (
                            mako_mods::BOSS_BAR,
                            hud.bosses.rect(screen, self.ui_style.boss, boss_place),
                        ),
                        (
                            mako_mods::SCOREBOARD,
                            hud.sidebar.rect(screen, self.ui_style.board, board_place),
                        ),
                    ] {
                        if let Some((rect, scale)) = place
                            && self.mod_hud.mods.active(id)
                        {
                            server[shown] = (id, rect, scale);
                            shown += 1;
                        }
                    }
                    self.mod_hud.update_potions(self.local.status_effects());
                    if !editing {
                        let shown = &server[..shown];
                        self.mod_hud
                            .draw(ui, &mod_input, shown, menu_shows_hud, now);
                    }
                }
                let hud = &mut self.server_hud;
                let moved = |id| editing && self.mod_hud.mods.active(id);
                if !moved(mako_mods::BOSS_BAR) {
                    hud.bosses.draw(ui, now, self.ui_style.boss, boss_place);
                }
                if !moved(mako_mods::SCOREBOARD) {
                    hud.sidebar.draw(ui, self.ui_style.board, board_place);
                }
            }
            // Titles and the closed chat lie under every screen; a sleeper's chat lies over
            // the darkness, so it is drawn further down.
            let chat_over = self.chat.is_open() || self.local.sleeping();
            if !self.hud_hidden {
                let backdrop = (!self.options.modern.on(Setting::BackgroundForChatOnly))
                    .then(|| self.options.modern.get(Setting::TextBackgroundOpacity));
                self.titles.draw(ui, backdrop);
                if !chat_over {
                    self.chat.draw(ui, now, (0.0, 0.0));
                }
            }
            if let Some(creative) = &self.creative {
                self.creative_memory = creative.memory();
            }
            let heard = self.sounds.take_heard();
            // The lines of this frame, and whether a window will take them.
            let windowed = self.inventory_open || self.server_screens.dims_world();
            let mut subtitles = None;
            if self.options.modern.on(Setting::ShowSubtitles) {
                let time = self.options.modern.get(Setting::NotificationTime);
                // The harness's tick clock where a shot runs on it, like the toasts.
                self.captions.update(heard, toast_now, time);
                // F1 hides them with the HUD, but not in a window.
                if windowed || !self.hud_hidden {
                    let box_alpha = if self.options.modern.on(Setting::BackgroundForChatOnly) {
                        crate::v774_captions::BOX_ALPHA
                    } else {
                        self.options.modern.get(Setting::TextBackgroundOpacity)
                    };
                    let view = (self.view_cam.eye(), self.view_cam.forward());
                    subtitles = Some(self.captions.lay_out(
                        self.chat.lang(),
                        view,
                        toast_now,
                        time,
                        box_alpha,
                    ));
                }
            } else {
                self.captions.clear();
            }
            // Under every screen with the titles, or held back for a window to draw.
            let under_window = if windowed {
                subtitles
            } else {
                if let Some(subtitles) = subtitles {
                    subtitles.draw(ui);
                }
                None
            };
            crate::v774_captions::set_under_window(under_window);
            if self.inventory_open {
                let mouse = (self.cursor.0 / scale, self.cursor.1 / scale);
                match &self.creative {
                    Some(creative) => creative.draw(
                        ui,
                        mouse,
                        &self.assets.containers,
                        &grid,
                        &icons[MENU_HOTBAR_FIRST..MENU_HOTBAR_END],
                        &icons,
                        &tab_icons,
                        carried,
                    ),
                    None if container => {
                        self.containers.draw(
                            ui,
                            &self.world.inventory,
                            &self.assets.containers,
                            mouse,
                            carried,
                            player,
                        );
                        if let Some(screen) = smelting {
                            self.recipe_book
                                .draw(ui, &self.assets.containers, screen, mouse);
                            self.recipe_book.draw_button(
                                ui,
                                &self.assets.containers,
                                screen,
                                mouse,
                            );
                            self.recipe_book.draw_ghost(ui, screen);
                            self.recipe_book.draw_overlay(
                                ui,
                                &self.assets.containers,
                                screen,
                                mouse,
                            );
                        }
                    }
                    None => {
                        let title = self
                            .world
                            .inventory
                            .open_container
                            .as_ref()
                            .filter(|_| table.is_some())
                            .map(|open| {
                                crate::v774_containers::flat_text(&open.title, self.chat.lang())
                            });
                        let backdrop = Backdrop {
                            title: title.as_deref(),
                            layout: self.recipe_book.layout(ui.size().0),
                            textures: Some(&self.assets.containers),
                            language: Some(self.chat.lang()),
                        };
                        let screen = if table.is_some() {
                            Screen::Table
                        } else {
                            Screen::Inventory
                        };
                        // The dimmed world lies under the recipe book too.
                        crate::v774_containers::draw_dim(ui);
                        if book_screen {
                            self.recipe_book
                                .draw(ui, &self.assets.containers, screen, mouse);
                        }
                        match &table {
                            Some(table) => draw_table(ui, table, carried, mouse, backdrop),
                            None => draw_inventory(ui, &icons, carried, mouse, backdrop),
                        }
                        if book_screen {
                            self.recipe_book.draw_button(
                                ui,
                                &self.assets.containers,
                                screen,
                                mouse,
                            );
                            self.recipe_book.draw_ghost(ui, screen);
                            self.recipe_book.draw_overlay(
                                ui,
                                &self.assets.containers,
                                screen,
                                mouse,
                            );
                        }
                    }
                }
            }
            let mouse = (self.cursor.0 / scale, self.cursor.1 / scale);
            let hovered_effect = list_panel.and_then(|panel| {
                self.effect_list
                    .update(self.local.status_effects(), self.chat.lang());
                self.effect_list
                    .draw(ui, &self.assets.containers, panel, mouse)
            });
            if self.inventory_open
                && let Some(creative) = &self.creative
                && let Some(stack) = creative.hovered_slot(
                    (self.cursor.0 / scale, self.cursor.1 / scale),
                    ui.size(),
                    &self.world.inventory.player_slots,
                )
                // A bundle keeps its tooltip with a stack on the mouse.
                && (carried.is_empty() || bundle_view.is_some())
            {
                let lines = crate::v774_tooltip::lines(
                    &stack,
                    &self.world.registries,
                    &self.assets.items,
                    self.chat.lang(),
                );
                let mut lines = lines;
                if self.options.advanced_item_tooltips {
                    crate::v774_tooltip::advanced_lines(
                        &stack,
                        &self.world.registries,
                        &self.assets.items,
                        self.chat.lang(),
                        &mut lines,
                    );
                }
                if !lines.is_empty() {
                    let tabs = creative
                        .hovered_tabs((self.cursor.0 / scale, self.cursor.1 / scale), ui.size());
                    for (at, name) in tabs.into_iter().enumerate() {
                        lines.insert(
                            (1 + at).min(lines.len()),
                            crate::v774_tooltip::TooltipLine {
                                text: name.to_string(),
                                color: 0x5555ff,
                                italic: false,
                            },
                        );
                    }
                    let at = (self.cursor.0 / scale, self.cursor.1 / scale);
                    let lines = crate::v774_tooltip::spans(lines);
                    match &bundle_view {
                        Some(view) => bundle_tooltip::draw(
                            ui,
                            &self.assets.containers,
                            view,
                            &lines,
                            self.chat.lang(),
                            at,
                        ),
                        None => crate::v774_chat::draw_tooltip(ui, &lines, at),
                    }
                }
            }
            if self.inventory_open && self.creative.is_none() {
                let logical = (self.cursor.0 / scale, self.cursor.1 / scale);
                let hovered = if container {
                    self.containers.hovered()
                } else {
                    let layout = self.recipe_book.layout(ui.size().0);
                    let table = table_open(&self.world.inventory);
                    let menu = Self::menu_slot_under(logical, ui.size(), layout, table);
                    (menu >= 0).then_some(menu)
                };
                let stack = hovered
                    .and_then(|menu| usize::try_from(menu).ok())
                    .and_then(|menu| {
                        // The plain inventory screen is menu 0, which is no open container: its
                        // stacks are the player's own slots.
                        self.world
                            .inventory
                            .menu_slot(menu)
                            .or_else(|| self.world.inventory.player_slots.get(menu))
                    })
                    .filter(|slot| {
                        !slot.is_empty() && (carried.is_empty() || bundle_view.is_some())
                    });
                let offer = if container && stack.is_none() {
                    self.containers.enchant_offer(&self.world.inventory)
                } else {
                    None
                };
                if let Some(offer) = offer {
                    let lines = crate::v774_tooltip::enchant_offer_lines(
                        &offer,
                        player.xp_level,
                        player.creative,
                        &self.world.registries,
                        self.chat.lang(),
                    );
                    if !lines.is_empty() {
                        crate::v774_chat::draw_tooltip(ui, &lines, logical);
                    }
                }
                let book_screen_kind = if let Some(screen) = smelting {
                    Some(screen)
                } else if book_screen {
                    Some(if table_open(&self.world.inventory) {
                        Screen::Table
                    } else {
                        Screen::Inventory
                    })
                } else {
                    None
                };
                if stack.is_none()
                    && carried.is_empty()
                    && let Some(screen) = book_screen_kind
                    && let Some(((item_id, count), many)) =
                        self.recipe_book.hovered_item(logical, ui.size(), screen)
                {
                    let shown = Slot {
                        count,
                        item_id,
                        added: Vec::new(),
                        removed: Vec::new(),
                    };
                    let mut lines = crate::v774_tooltip::lines(
                        &shown,
                        &self.world.registries,
                        &self.assets.items,
                        self.chat.lang(),
                    );
                    if many && let Some(more) = self.chat.lang().get("gui.recipebook.moreRecipes") {
                        lines.push(crate::v774_tooltip::TooltipLine {
                            text: more.clone(),
                            color: 0xffffff,
                            italic: false,
                        });
                    }
                    if !lines.is_empty() {
                        crate::v774_chat::draw_tooltip(
                            ui,
                            &crate::v774_tooltip::spans(lines),
                            logical,
                        );
                    }
                }
                if let Some(stack) = stack {
                    let mut lines = crate::v774_tooltip::lines(
                        stack,
                        &self.world.registries,
                        &self.assets.items,
                        self.chat.lang(),
                    );
                    if self.world.item_name(stack.item_id) == Some("minecraft:filled_map") {
                        let locked = stack
                            .added
                            .iter()
                            .find_map(|c| match c {
                                mako_protocol::v774::slot::DataComponent::MapId(id) => Some(*id),
                                _ => None,
                            })
                            .and_then(|id| self.maps.get(id))
                            .map(|entry| entry.locked);
                        crate::v774_tooltip::map_lines(stack, locked, self.chat.lang(), &mut lines);
                    }
                    if self.options.advanced_item_tooltips {
                        crate::v774_tooltip::advanced_lines(
                            stack,
                            &self.world.registries,
                            &self.assets.items,
                            self.chat.lang(),
                            &mut lines,
                        );
                    }
                    // The real client's item tooltip: pitch 10 and a 2 pixel gap under the name (the
                    // same box as the enchanting offers', measured with a map in run 50504124983).
                    if !lines.is_empty() {
                        let lines = crate::v774_tooltip::spans(lines);
                        match &bundle_view {
                            Some(view) => bundle_tooltip::draw(
                                ui,
                                &self.assets.containers,
                                view,
                                &lines,
                                self.chat.lang(),
                                logical,
                            ),
                            None => crate::v774_chat::draw_tooltip(ui, &lines, logical),
                        }
                    }
                }
            }
            if let Some(row) = hovered_effect
                && carried.is_empty()
            {
                self.effect_list.tooltip(ui, row, mouse);
            }
            // Over the HUD and under the chat, as on the real sleeper's screen.
            let darkness = self.local.sleep_darkness();
            if darkness > 0 {
                let (w, h) = ui.size();
                let tint = mako_render::rgba(0x101020, f32::from(darkness) / 255.0);
                ui.rect(0.0, 0.0, w, h, tint, 0.0);
            }
            let chat_cursor = (
                self.cursor.0 / scale.max(1.0),
                self.cursor.1 / scale.max(1.0),
            );
            if chat_over && (!self.hud_hidden || self.chat.is_open()) {
                self.chat.draw(ui, now, chat_cursor);
                if let Some(events) = self.chat.hovered_item()
                    && let Some(hover) = &events.hover
                    && let Some(item) = &hover.item
                {
                    let lines = crate::v774_tooltip::hover_stack(
                        &item.id,
                        item.count,
                        item.components.as_ref(),
                        &self.world.registries,
                        &self.assets.items,
                    )
                    .map(|stack| {
                        crate::v774_tooltip::spans(crate::v774_tooltip::lines(
                            &stack,
                            &self.world.registries,
                            &self.assets.items,
                            self.chat.lang(),
                        ))
                    });
                    crate::v774_chat::draw_tooltip(
                        ui,
                        lines.as_deref().unwrap_or(&hover.lines),
                        chat_cursor,
                    );
                }
            }
            let toast_mode = self
                .options
                .modern
                .int(crate::v774_settings::Setting::MusicToast);
            self.music.draw(
                ui,
                toast_mode,
                self.pause.is_open(),
                &self.assets.containers,
            );
            if self.server_hud.tab_held
                && !self.hud_hidden
                && !self.death.screen_open()
                && TabList::shows(&self.world, self.singleplayer)
            {
                let source = TabSource {
                    world: &self.world,
                    lang: self.chat.lang(),
                    heads: &self.server_hud.heads,
                };
                let entities = &mut self.entities;
                let style = self.ui_style.tab;
                self.server_hud
                    .tab
                    .sync(ui, &source, style, &mut |uuid, properties| {
                        entities.request_skin(uuid, properties);
                    });
                self.server_hud.tab.draw(ui, style);
            }
            let cursor = (
                self.cursor.0 / scale.max(1.0),
                self.cursor.1 / scale.max(1.0),
            );
            crate::v774_options::set_button_sprites(button_sprites);
            crate::v774_options::begin_buttons();
            self.death
                .draw(ui, self.local.hardcore(), cursor, self.chat.lang());
            if self.local.sleeping() {
                let label = self.chat.lang().get("multiplayer.stopSleeping");
                crate::v774_death::draw_bed(ui, cursor, label.map(String::as_str));
            }
            self.advancements
                .draw(ui, cursor, self.chat.lang(), &self.assets.containers);
            self.server_screens
                .draw(ui, cursor, self.chat.lang(), now, &self.assets.containers);
            if self.pack_screen.is_none() {
                self.pause.draw(ui, cursor, &self.options);
            }
            if let Some(icons) = switcher_icons {
                let key = self.options.modern.bind(ModernBind::DebugGameMode).name();
                let textures = &self.assets.containers;
                self.switcher
                    .draw(ui, textures, icons, self.chat.lang(), &key);
            }
            // The debug screen's text lies over the screens (real recording).
            if !self.hud_hidden
                && let Some(snapshot) = &debug_snapshot
            {
                self.debug.draw(ui, snapshot);
            }
            let panorama_speed = f64::from(self.options.modern.get(Setting::PanoramaSpeed));
            let panorama = self
                .loading
                .panorama_seconds(now)
                .filter(|_| self.assets.panorama.is_some())
                .map(|seconds| seconds * panorama_speed);
            self.loading.draw(
                ui,
                self.chat.lang(),
                &self.assets.containers,
                panorama.is_some(),
            );
            if let Some(overlay) = &self.reload_overlay {
                let monochrome = self.options.modern.on(Setting::MonochromeLogo);
                overlay.draw(ui, monochrome, now);
            }
            // Toasts lie over every screen; F1 hides them while their time runs on.
            let toast_time = self
                .options
                .modern
                .get(crate::v774_settings::Setting::NotificationTime);
            let sounds = self.advancements.toasts.update(toast_now, toast_time);
            if !self.hud_hidden {
                self.advancements
                    .toasts
                    .draw(ui, toast_now, &self.assets.containers);
            }
            for (play, event) in [
                (sounds.appears, "minecraft:ui.toast.in"),
                (sounds.leaves, "minecraft:ui.toast.out"),
                (sounds.challenge, "minecraft:ui.toast.challenge_complete"),
            ] {
                if play {
                    self.sounds.play_ui(event);
                }
            }
            if let Some(screen) = &self.pack_screen {
                screen.draw(ui, cursor, Some(&self.assets.containers));
            }
            if let Some(consent) = &self.consent {
                consent.draw(ui, cursor);
            }
            // A screen the server or a death opened takes the menu's place.
            if (self.death.screen_open() || self.inventory_open || self.server_screens.is_open())
                && let Some(menu) = &mut self.mod_menu
                && menu.is_open()
            {
                menu.close(&self.mod_hud.mods);
            }
            let (menu_width, menu_height) = gfx.renderer.size();
            let menu_screen = MenuScreen {
                width: menu_width,
                height: menu_height,
                gui_scale: crate::hud::scale_for(menu_width, menu_height, self.options.gui_scale),
            };
            if let Some(menu) = &mut self.mod_menu
                && menu.is_open()
            {
                let ui = gfx.renderer.ui_mut();
                self.mod_hud.with_seen(now, |mods, frame| {
                    menu.draw(ui, menu_screen, mods, frame);
                });
            }
            if menu_dolls {
                let behind = self.mod_menu.as_ref().and_then(|menu| {
                    if !menu.shows_hud() || self.hud_hidden || debug_snapshot.is_some() {
                        return None;
                    }
                    self.mod_hud
                        .doll_spot()
                        .filter(|spot| !menu.covers(spot.rect))
                });
                let place = self
                    .mod_menu
                    .as_ref()
                    .and_then(|menu| menu.dolls().last().copied())
                    .or(behind)
                    .map(|spot| {
                        let view = self.mod_hud.view_of(spot, self.local.pitch());
                        PreviewPlace {
                            at: view.at,
                            look: view.look,
                            scale: view.scale,
                        }
                    });
                refresh_player_preview(
                    PreviewInput {
                        place,
                        ..preview_input
                    },
                    &self.world,
                    &mut self.entities,
                    &mut self.preview_shown,
                    &mut gfx.renderer,
                );
            }
            let zoom = &mut self.mod_hud.mods.zoom;
            if zoom.is_held() && !zoom_playing {
                zoom.cancel();
            }
            let water = if self.view_in_water {
                self.local.water_fov_scale()
            } else {
                1.0
            };
            // The hand narrows with the world under water (real frames), not with speed.
            gfx.renderer.set_hand_fov_scale(water);
            let fov = (self.options.fov * self.local.fov_scale() * water).to_radians();
            self.camera.fov_y = crate::fov::clamp_view(self.mod_hud.mods.zoom.apply_fov(fov, dt));
            if self.screenshot_pending {
                gfx.renderer.request_screenshot();
            }
            let mods = &self.mod_hud.mods;
            let menu_look = self
                .mod_menu
                .as_ref()
                .is_some_and(|menu| menu.is_open())
                .then(|| {
                    let blur = mods.config.hud_editor.blur;
                    mods.visual.menu_backdrop(blur, true, true, true)
                })
                .flatten();
            if let Some(frame) = self
                .loading
                .portal_frame(now, self.assets.portal_frames.len())
            {
                self.assets.containers.write_dynamic(
                    &gfx.renderer,
                    Background::NetherPortal,
                    &self.assets.portal_frames[frame],
                );
            }
            gfx.renderer.set_plain_panorama(panorama);
            // The panorama blurs itself; the scene blur would draw the world over it.
            let screen_look =
                mako_render::BlurLook::menu(self.options.modern.int(Setting::MenuBlur));
            gfx.renderer.set_background_blur(
                panorama.is_none()
                    && (menu_look.is_some()
                        || screen_look.is_some()
                            && (self.pause.wants_blur()
                                || self.pack_screen.is_some()
                                || self.server_screens.wants_blur()
                                || self.advancements.wants_blur())),
            );
            if let Some(look) = menu_look.or(screen_look) {
                gfx.renderer.set_background_look(look);
            }
            let pointer = self.advancements.cursor_icon(cursor);
            if pointer != self.cursor_icon {
                self.cursor_icon = pointer;
                gfx.window.set_cursor(pointer);
            }
            let stats_phase = self.stats_live.then(|| lap.lap());
            self.view_cam.fov_y = self.camera.fov_y;
            let rendered = gfx.renderer.render(&self.view_cam);
            if let Some(s) = self.frame_stats.as_mut().filter(|_| rendered) {
                s.phase(2, stats_phase.unwrap_or_default());
                if Self::stats_finish(s, &mut gfx.renderer) {
                    event_loop.exit();
                }
            }
        }
        if std::mem::take(&mut self.screenshot_pending) {
            self.save_screenshot(now);
        }
    }

    /// Starts the measured run once the world is in: the first frames after
    /// joining wait for the server and the first chunk meshes.
    fn stats_begin(&mut self, now: Instant) {
        if self.frame_stats.is_none() {
            return;
        }
        if self.worlds.is_some()
            && self.gfx.is_some()
            && let Some(entry) = self.frame_stats.as_mut().and_then(|s| s.entry())
        {
            match entry {
                Entry::World(folder) => self.enter_world(&folder),
                _ => log::warn!("frame stats on 1.21.11 need MAKO_FRAME_STATS_WORLD=<folder>"),
            }
        }
        if !self.stats_live
            && self.worlds.is_none()
            && self.local.is_positioned()
            && self.dirty.is_empty()
            && let Some(s) = &mut self.frame_stats
        {
            s.restart(now);
            self.stats_live = true;
        }
        if !self.stats_live {
            return;
        }
        while let Some(at) = self
            .frame_stats
            .as_mut()
            .and_then(|s| s.next_mouse_event(now))
        {
            if let Some(gfx) = &mut self.gfx {
                gfx.renderer.mark_input(at);
            }
            let (yaw, pitch) = self.controls.look(MOUSE_COUNTS_PER_EVENT, 0.0);
            self.local.turn(yaw, pitch);
        }
        if let Some(s) = &mut self.frame_stats {
            s.begin(now);
        }
    }

    /// Adds the renderer's own stage times to the frame stats and reports
    /// when the run is over. True when the game should exit.
    fn stats_finish(stats: &mut FrameStats, renderer: &mut Renderer) -> bool {
        renderer.take_presents(|shown| stats.presented(shown.submitted, &shown.inputs));
        let t = renderer.last_timings();
        stats.phase(4, t.acquire);
        stats.phase(5, t.prepare);
        stats.phase(6, t.encode);
        stats.phase(7, t.submit);
        stats.phase(8, t.present);
        stats.phase(9, t.wait);
        stats.phase(12, t.finish);
        if !stats.recording() {
            renderer.reset_gpu_timings();
        }
        if stats.end(Instant::now(), renderer.presented_frames()) {
            stats.add_gpu(&renderer.gpu_timings());
            return true;
        }
        false
    }

    /// The music rules for this frame's ticks.
    fn tick_music(&mut self, dt: f32) {
        use crate::v774_settings::Setting;
        #[cfg(feature = "dev")]
        if let Some(title) = self.shots.as_ref().and_then(|shots| shots.now_playing()) {
            self.music.hold_toast(title);
            return;
        }
        let positioned = self.local.is_positioned() && self.worlds.is_none();
        let eye = self.local.eye();
        let [x, y, z] = eye.to_array().map(|v| v.floor() as i32);
        let biome = positioned
            .then(|| {
                let dimension = self.world.dimension;
                let y = y.clamp(
                    dimension.min_y,
                    dimension.min_y + dimension.height as i32 - 1,
                );
                self.world.biome(x, y, z).map(|id| id as i32)
            })
            .flatten();
        let name = biome.and_then(|id| self.world.registries.name("minecraft:worldgen/biome", id));
        let in_end = self.dimension_name == "minecraft:the_end";
        let place = self
            .music_places
            .at(self.dimension_type, biome, name, in_end);
        let situation = Situation {
            in_world: positioned,
            in_end,
            creative: self.local.game_mode() == GAME_MODE_CREATIVE,
            eyes_in_water: self.local.eyes_in_water(),
            boss_music: self
                .world
                .ui
                .boss_bars
                .iter()
                .any(|bar| bar.flags & BOSS_MUSIC_FLAG != 0),
            place,
        };
        let modern = &self.options.modern;
        self.music.advance(
            dt,
            &situation,
            modern.int(Setting::MusicFrequency),
            modern.get(Setting::VolumeMusic),
            self.chat.lang(),
            &self.sounds,
        );
    }

    /// What the local player's model is drawn from in the F5 views.
    fn own_view<'a>(
        local: &LocalPlayer,
        world: &'a World,
        uuid: u128,
        empty: &'a Slot,
        left_handed: bool,
        skin_parts: u8,
    ) -> entities::OwnView<'a> {
        let inventory = &world.inventory;
        let slot = |index: usize| inventory.player_slots.get(index).unwrap_or(empty);
        entities::OwnView {
            id: local.entity_id(),
            uuid,
            feet: local.feet(),
            yaw: local.yaw(),
            pitch: local.pitch(),
            pose: local.physics().pose,
            burning: local.fire_overlay(),
            invisible: crate::v774_hand::own_skin_hidden(
                local.has_effect("minecraft:invisibility"),
                local.game_mode() == 3,
            ),
            left_handed,
            skin_parts,
            using: local.use_hand(),
            equipment: [
                held_stack(inventory, local),
                inventory.offhand_item(),
                slot(8),
                slot(7),
                slot(6),
                slot(5),
            ],
        }
    }

    fn in_world_view(&self) -> bool {
        !self.death.screen_open() && self.world_on_screen()
    }

    /// The death screen keeps the hand and the HUD behind it, as the real one does.
    fn world_on_screen(&self) -> bool {
        !self.freecam
            && self.worlds.is_none()
            && self.local.is_positioned()
            && self.consent.is_none()
            && self.pack_screen.is_none()
    }

    /// Does what a step of the server pack flow asks for.
    fn pack_effects(&mut self, effects: PackEffects) {
        for (uuid, result) in effects.replies {
            self.send(
                &mako_protocol::v774::play::serverbound::ResourcePackResponse { uuid, result },
                "resource pack response",
            );
        }
        if let Some(offer) = effects.ask {
            self.consent = Some(Consent::new(offer));
            self.set_grab(false);
        }
        if let Some(reason) = effects.disconnect {
            self.pack_disconnect = Some(reason);
        }
        if effects.reload {
            self.reload_packs();
        }
    }

    /// The packs the game reads through now: the enabled folder packs, then the server's.
    fn pack_stack(&self) -> Vec<mako_assets::ResourcePack> {
        let mut stack = MinecraftDir::locate()
            .map(|dir| v774_packs::local_stack(&dir, &self.options))
            .unwrap_or_default();
        stack.extend(self.server_packs.stack());
        stack
    }

    /// Puts newly built assets in place, with their sounds and language. The renderer is not
    /// touched.
    fn adopt_assets(&mut self, mut assets: Assets, stack: Vec<mako_assets::ResourcePack>) {
        let language = std::mem::take(&mut assets.language);
        assets.tiles = assets.models.tile_table(&assets.atlas, self.terrain.fancy);
        self.assets = assets;
        self.hand.forget_items();
        self.sounds.reload(stack);
        let locale = v774_settings::locale(&self.options);
        let lang = if locale == "en_us" {
            language
        } else {
            crate::v774_options::load_translations(&locale)
        };
        self.assets.language.clone_from(&lang);
        self.mod_hud
            .name_tools(|key| lang.get(key).map(String::as_str));
        self.chat.set_language(lang.clone());
        self.pause.set_language(lang);
    }

    /// Builds the assets again from the current pack stack and swaps them in, holding up the
    /// caller. The old assets stay when the new ones fail.
    fn rebuild_assets(&mut self) -> Result<()> {
        let dir = MinecraftDir::locate().context("cannot find the Minecraft folder")?;
        let stack = self.pack_stack();
        let stamp = v774_packs::Stamp::now(&self.options);
        let assets = load_assets_with(&dir, stack.clone(), stamp)?;
        self.adopt_assets(assets, stack);
        Ok(())
    }

    /// Like vanilla's resource reload: new assets built beside the running game, under the
    /// overlay. Without a window they are built at once.
    fn reload_packs(&mut self) {
        if let Some((_, again)) = &mut self.reload {
            *again = true;
            return;
        }
        let dir = match MinecraftDir::locate() {
            Ok(dir) if self.gfx.is_some() => dir,
            _ => {
                let ok = self
                    .rebuild_assets()
                    .inspect_err(|error| log::warn!("resource pack reload failed: {error:#}"))
                    .is_ok();
                self.finish_reload(ok);
                return;
            }
        };
        let stack = self.pack_stack();
        let stamp = v774_packs::Stamp::now(&self.options);
        self.controls.clear();
        self.held_keys.clear();
        self.local.release_use();
        let now = Instant::now();
        match &mut self.reload_overlay {
            Some(overlay) => overlay.resume(now),
            None => self.reload_overlay = Some(ReloadOverlay::new(now)),
        }
        let server_packs = self.server_packs.flow().pending_ids();
        self.reload = Some((ReloadJob::start(dir, stack, server_packs, stamp), false));
    }

    /// Swaps in what the reload thread built: uploaded again, and the world re-meshed.
    fn poll_reload(&mut self) {
        let now = Instant::now();
        if self
            .reload_overlay
            .is_some_and(|overlay| overlay.is_over(now))
        {
            self.reload_overlay = None;
        }
        let Some(result) = self.reload.as_ref().and_then(|(job, _)| job.poll()) else {
            return;
        };
        let Some((job, again)) = self.reload.take() else {
            return;
        };
        // A server pack downloaded since the job began is not in what it built: reporting the
        // reload now would call that pack loaded too.
        if again || job.server_packs != self.server_packs.flow().pending_ids() {
            self.reload_packs();
            return;
        }
        let ok = match result {
            Ok(assets) => {
                self.adopt_assets(assets, job.stack);
                let mut gfx = self.gfx.take();
                if let Some(gfx) = &mut gfx {
                    match gfx.renderer.set_block_atlas(&self.assets.atlas) {
                        Ok(()) => self.install(&mut gfx.renderer),
                        Err(error) => log::warn!("the new block atlas was rejected: {error}"),
                    }
                }
                self.gfx = gfx;
                let columns: Vec<(i32, i32)> = self.world.column_positions().collect();
                for (x, z) in columns {
                    self.mark_column(x, z);
                }
                true
            }
            Err(error) => {
                log::warn!("resource pack reload failed: {error:#}");
                false
            }
        };
        if let Some(overlay) = &mut self.reload_overlay {
            overlay.finish(Instant::now());
        }
        self.finish_reload(ok);
    }

    fn finish_reload(&mut self, ok: bool) {
        let effects = self.server_packs.reloaded(ok);
        self.pack_effects(effects);
    }

    /// The toast for a dropped pack the pack screen could not copy.
    fn say_copy_failure(&mut self) {
        let Some(folder) = self
            .pack_screen
            .as_mut()
            .and_then(PackScreen::take_copy_failure)
        else {
            return;
        };
        let title = self
            .assets
            .language
            .get("pack.copyFailure")
            .map_or("Failed to copy packs", String::as_str)
            .to_owned();
        self.advancements.toasts.failure(title, folder);
    }

    fn show_download(&mut self, (note, over): (DownloadNote, bool)) {
        let text = |key: &str, english: &str, values: [String; 2]| {
            let mut text = self
                .assets
                .language
                .get(key)
                .map_or(english, String::as_str)
                .to_owned();
            for value in values {
                text = text.replacen("%s", &value, 1);
            }
            text.replace("%%", "%")
        };
        let title = |index: usize, count: usize| {
            let values = [index.to_string(), count.to_string()];
            text(
                "download.pack.title",
                "Downloading resource pack %s/%s",
                values,
            )
        };
        let (title, message) = match note {
            DownloadNote::Title { index, count } => (title(index, count), None),
            DownloadNote::Percent {
                index,
                count,
                percent,
            } => {
                let message = text(
                    "download.pack.progress.percent",
                    "Progress: %s%%",
                    [percent.to_string(), String::new()],
                );
                (title(index, count), Some(message))
            }
            DownloadNote::Bytes {
                index,
                count,
                bytes,
            } => {
                let size = size_text(bytes);
                let message = text(
                    "download.pack.progress.bytes",
                    "Progress: %s (total size unknown)",
                    [size, String::new()],
                );
                (title(index, count), Some(message))
            }
            DownloadNote::Failed { failed, count } => {
                let values = [failed.to_string(), count.to_string()];
                let english = "%s out of %s pack(s) failed to download";
                (text("download.pack.failed", english, values), None)
            }
        };
        self.advancements.toasts.download(title, message, over);
    }

    /// Steps of the server pack flow that finished off the main thread.
    fn poll_packs(&mut self, event_loop: &ActiveEventLoop) {
        self.poll_reload();
        let effects = self.server_packs.poll();
        self.pack_effects(effects);
        if let Some(note) = self.server_packs.download_note() {
            self.show_download(note);
        }
        if let Some(reason) = self.pack_disconnect.take() {
            if self.shell {
                self.exit = Some(Exit::Menu(Some(reason)));
            } else {
                self.failure = Some(anyhow!("the 1.21.11 connection ended: {reason}"));
                event_loop.exit();
            }
        }
    }

    fn consent_answer(&mut self, accept: bool) {
        let Some(consent) = self.consent.take() else {
            return;
        };
        let effects = self.server_packs.answer(consent.offer().uuid, accept);
        self.pack_effects(effects);
        if self.consent.is_none() && !self.pause.is_open() && self.pack_screen.is_none() {
            self.set_grab(true);
        }
    }

    fn close_pack_screen(&mut self) {
        let Some(screen) = self.pack_screen.take() else {
            return;
        };
        if screen.changed() {
            self.options.resource_packs = screen.entries();
            self.mod_hud
                .set_packs(self.options.resource_packs.iter().map(String::as_str));
            if let Err(error) = self.options.save(crate::wheel::options_path().as_deref()) {
                log::warn!("cannot save the options: {error}");
            }
            self.reload_packs();
        }
    }

    fn crosshair_hit(&self) -> Option<BlockHit> {
        if !self.in_world_view() {
            return None;
        }
        let collider =
            WorldCollider::new(&self.world, &self.assets.registry).with_table(&self.assets.physics);
        self.local.crosshair_hit(&collider)
    }

    /// What colours the dust under a falling block: its own colour for the blocks that have one,
    /// else the tint of its pieces. Blocks without a model drop none.
    fn dust_texture(&self, state: BlockState) -> Option<Texture> {
        let texture = self.particle_texture(state)?;
        let name = self
            .assets
            .registry
            .block(state)
            .map_or("", |entry| &entry.short_name);
        Some(Texture {
            tint: v774_more_particles::dust_colour(name).unwrap_or(texture.tint),
            ..texture
        })
    }

    /// A vibration on its way to an entity goes to where that entity is now.
    fn aim_vibration(&self, particle: &mut WireParticle) {
        let ParticleData::Vibration {
            source:
                PositionSource::Entity {
                    entity_id,
                    eye_height,
                },
            ticks,
        } = particle.data
        else {
            return;
        };
        if let Some((feet, _, _)) = self.entity_box(entity_id) {
            particle.data = ParticleData::Trail {
                target: [feet[0], feet[1] + f64::from(eye_height), feet[2]],
                color: 0,
                duration: ticks,
            };
        }
    }

    /// The particle texture and tint of a block state, `None` for air,
    /// liquids and states without a model.
    fn particle_texture(&self, state: BlockState) -> Option<Texture> {
        let assets = &self.assets;
        let model = assets
            .models
            .model(state)
            .filter(|model| !model.is_liquid)?;
        let rect = *assets.tiles.get(usize::from(model.particle))?;
        if rect[2] <= rect[0] || rect[3] <= rect[1] {
            return None;
        }
        let name = assets
            .registry
            .block(state)
            .map_or("", |entry| &entry.short_name);
        let mesher_rgb = (model.tint_kind != TintKind::None).then(|| tint_rgb(model.tint_kind));
        Some(Texture {
            rect,
            tint: v774_particles::tint_of(name, mesher_rgb),
        })
    }

    /// Runs the particles at 20 ticks a second and, while a block is being
    /// mined, adds a speck on the face under the crosshair each tick.
    /// Hands the weather to the renderer: the levels (sky, fog, clouds), new
    /// bolts, and the rain and snow columns around the camera.
    fn update_weather(
        gfx: &mut Gfx,
        weather: &mut Weather,
        world: &World,
        assets: &Assets,
        options: &GameOptions,
        eye: [f32; 3],
        dt: f32,
    ) {
        // Thunder is only felt where it rains: the game's thunder level is thunder times rain.
        let mut view = weather.state().view_combined();
        let follows = Weather::sky_follows(world, eye);
        if !follows {
            view = WeatherView::default();
        } else if options.modern.on(Setting::HideLightningFlashes) {
            view.flash = 0.0;
        }
        gfx.renderer.set_cloud_weather(view.rain, view.thunder);
        gfx.renderer.set_weather(view);
        if weather.take_bolts_dirty() {
            gfx.renderer.set_bolts(weather.state().bolts());
        }
        let radius = options.modern.int(Setting::WeatherRadius).clamp(3, 10);
        let raining = follows && view.rain > 0.0;
        if weather.refresh(
            world,
            &assets.registry,
            &assets.physics,
            eye,
            radius,
            raining,
            dt,
        ) {
            gfx.renderer.set_rain_columns(weather.columns(), radius);
        }
    }

    /// One game tick of rain around the player: the splashes and the sound.
    fn tick_rain(&mut self) {
        let rain = self.weather.state().view().rain;
        if rain <= 0.0 || !self.in_world_view() {
            return;
        }
        let eye = self.camera.eye();
        let feet = [eye.x, eye.y - EYE_HEIGHT, eye.z];
        let effects = &mut self.effects;
        self.weather
            .splashes(feet, rain, self.terrain.fancy, |at| effects.rain_drop(at));
        if let Some(sound) = self.weather.rain_sound(feet, rain) {
            self.sounds
                .play_weather(sound.event, sound.at, sound.volume, sound.pitch);
        }
    }

    /// Moves the swinging chest lids one client tick; chests whose lid shut go back to the mesh.
    fn tick_lids(&mut self) {
        if self.lids.is_empty() {
            return;
        }
        self.lid_dirty.clear();
        self.lids
            .tick(&mut self.world, &self.assets.registry, &mut self.lid_dirty);
        for i in 0..self.lid_dirty.len() {
            let [x, y, z] = self.lid_dirty[i];
            self.mark_block(x, y, z);
        }
    }

    /// Leaves the boards of signs out of the chunk mesh while they are past 64 blocks.
    fn tick_signs(&mut self) {
        if !self.in_world_view() {
            return;
        }
        let eye = self.local.eye();
        self.sign_dirty.clear();
        self.signs.tick(
            &mut self.world,
            &self.assets.registry,
            [eye.x, eye.y, eye.z],
            &mut self.sign_dirty,
        );
        for i in 0..self.sign_dirty.len() {
            let [x, y, z] = self.sign_dirty[i];
            self.mark_block(x, y, z);
        }
    }

    /// The particles blocks make by themselves (bubble columns, firefly bushes).
    fn tick_ambient(&mut self) {
        if !self.in_world_view() {
            return;
        }
        self.ready_effects();
        let held = self.creative.is_some().then(|| {
            self.world
                .inventory
                .held_item_name(&self.world.registries)
                .map(|name| name.trim_start_matches("minecraft:"))
        });
        let weather = self.weather.state().view_combined();
        let world = &self.world;
        let biome_name = |at: [i32; 3]| {
            let id = world.biome(at[0], at[1], at[2])?;
            world.registries.name("minecraft:worldgen/biome", id as i32)
        };
        let feet = self.local.position();
        let sample = v774_ambient::Sample {
            feet: [feet[0], feet[1], feet[2]],
            night: v774_ambient::is_night(self.day.time()),
            game_time: self.game_ticks as i64,
            raining: weather.rain > 0.2,
            thundering: weather.thunder > 0.9,
            held: held.flatten(),
            biome_name: &biome_name,
        };
        self.ambient
            .tick(world, &self.assets.registry, &mut self.effects, &sample);
    }

    /// The potion swirl around every entity that has visible mob effects.
    fn tick_effect_swirls(&mut self) {
        if !self.in_world_view() {
            return;
        }
        self.ready_effects();
        for trail in self.entities.drain_arrow_trails() {
            match trail {
                entities::projectiles::Trail::Crit { from, motion } => {
                    self.effects.arrow_crit_trail(from, motion);
                }
                entities::projectiles::Trail::Tipped {
                    feet,
                    colour,
                    count,
                } => self.effects.tipped_arrow_trail(feet, colour, count),
            }
        }
        for entity in self.world.entities.iter() {
            if self
                .world
                .registries
                .entity_type_name(entity.kind)
                .is_some_and(|name| name.ends_with("spectral_arrow"))
                && !matches!(
                    entity.metadata.get(&10),
                    Some(mako_protocol::v774::metadata::EntityDataValue::Boolean(
                        true
                    ))
                )
            {
                self.effects.spectral_arrow_trail(entity.position);
            }
            if self
                .world
                .registries
                .entity_type_name(entity.kind)
                .is_some_and(|name| name.ends_with("firework_rocket"))
            {
                self.effects.rocket_trail(entity.position, entity.velocity);
            }
            if entity.effects.is_empty() {
                continue;
            }
            // Only the effects that show particles (flag 2), none of the ambient ones (flag 1).
            let mut colours = [0i32; 8];
            let mut count = 0;
            for (id, effect) in &entity.effects {
                if effect.flags & 0x02 == 0 || effect.flags & 0x01 != 0 || count == colours.len() {
                    continue;
                }
                let name = self.world.registries.name("minecraft:mob_effect", *id);
                if let Some(colour) = name.and_then(crate::v774_more_particles::effect_colour) {
                    colours[count] = colour;
                    count += 1;
                }
            }
            if count == 0 {
                continue;
            }
            let (width, height) = self
                .world
                .registries
                .entity_type_name(entity.kind)
                .and_then(|name| {
                    if mako_physics_v774::pose::is_posed_player(name) {
                        let dims = mako_physics_v774::pose::remote_dimensions(entity, 1.0);
                        return Some((f64::from(dims.width), f64::from(dims.height)));
                    }
                    let size = mako_world_v774::sizes::entity_size(name)?;
                    Some((f64::from(size.width), f64::from(size.height)))
                })
                .unwrap_or((0.6, 1.8));
            self.effects
                .entity_effect_swirl(entity.position, width, height, &colours[..count]);
        }
        // The local player is not in the entity list: its own effects swirl around it too.
        let mut colours = [0i32; 8];
        let mut count = 0;
        for (name, effect) in self.local.status_effects() {
            if !effect.show_particles || effect.ambient || count == colours.len() {
                continue;
            }
            if let Some(colour) = crate::v774_more_particles::effect_colour(name) {
                colours[count] = colour;
                count += 1;
            }
        }
        if count > 0 {
            let feet = self.local.position();
            let height = f64::from(self.local.height());
            self.effects
                .entity_effect_swirl(feet, 0.6, height, &colours[..count]);
        }
    }

    fn tick_particles(&mut self, dt: f32, hit: Option<BlockHit>) {
        self.particle_clock += dt;
        self.fire_clock += dt / PARTICLE_TICK;
        let mut ticks = 0;
        if entities::SHOT_TICK_CLOCK.load(std::sync::atomic::Ordering::Relaxed) {
            // The shot harness runs one particle tick per scenario tick, whatever the frames take.
            self.particle_clock = 0.0;
            ticks = std::mem::take(&mut self.shot_particle_ticks);
        } else {
            while self.particle_clock >= PARTICLE_TICK {
                self.particle_clock -= PARTICLE_TICK;
                ticks = (ticks + 1).min(MAX_PARTICLE_TICKS);
            }
        }
        let digging = self
            .local
            .dig_progress()
            .filter(|_| self.in_world_view())
            .and_then(|(pos, _)| hit.filter(|hit| hit.pos == [pos.x, pos.y, pos.z]));
        self.game_ticks += f64::from(ticks);
        for _ in 0..ticks {
            self.tick_rain();
            self.tick_lids();
            self.block_things.tick();
            self.tick_signs();
            self.sprint_particle();
            self.tick_effect_swirls();
            self.tick_ambient();
        }
        let collider =
            WorldCollider::new(&self.world, &self.assets.registry).with_table(&self.assets.physics);
        let light = |x, y, z| {
            [
                self.world.sky_light(x, y, z).unwrap_or(15),
                self.world.block_light(x, y, z).unwrap_or(0),
            ]
        };
        if digging.is_none() {
            self.hit_ticks = 0;
        }
        for _ in 0..ticks {
            self.particles.tick(&collider, light);
            self.effects.tick(light);
            self.level_events.tick(&self.sounds);
            if let Some(hit) = digging {
                if self.hit_ticks.is_multiple_of(HIT_SOUND_TICKS) {
                    let [x, y, z] = hit.pos;
                    if let Some(state) = self.world.block(x, y, z) {
                        self.sounds
                            .on_block_hit(&self.assets.registry, state, hit.pos);
                    }
                }
                self.hit_ticks += 1;
            }
            let Some(hit) = digging else {
                continue;
            };
            let [x, y, z] = hit.pos;
            let state = self.world.block(x, y, z);
            let Some(texture) = state.and_then(|state| self.particle_texture(state)) else {
                continue;
            };
            let shape = v774_overlay::shape_boxes(&self.assets.registry, state, hit.pos);
            self.particles.hit(
                hit.pos,
                hit.face.id() as u8,
                v774_overlay::bounds(&shape),
                texture,
            );
        }
    }

    /// The selection outline on the block under the crosshair.
    fn block_outline(&self, target: Option<[i32; 3]>) -> Vec<(Vec3, Vec3)> {
        target.map_or_else(Vec::new, |block| {
            let [x, y, z] = block;
            let state = self.world.block(x, y, z);
            let shape = v774_overlay::shape_boxes(&self.assets.registry, state, block);
            v774_overlay::outline(block, &shape)
        })
    }

    /// The oracle screenshot harness drives this game (dev builds only).
    fn in_harness(&self) -> bool {
        #[cfg(feature = "dev")]
        return self.shots.is_some();
        #[cfg(not(feature = "dev"))]
        false
    }

    /// Does what an F3 combination asks and says so in chat.
    fn debug_action(&mut self, action: DebugAction) {
        let now = Instant::now();
        let say = |chat: &mut ChatOverlay, key: &str| chat.debug_feedback(key, false, now);
        match action {
            DebugAction::ReloadChunks => {
                let columns: Vec<(i32, i32)> = self.world.column_positions().collect();
                for (x, z) in columns {
                    self.mark_column(x, z);
                }
                say(&mut self.chat, "debug.reload_chunks.message");
            }
            DebugAction::Hitboxes => {
                self.debug.hitboxes = !self.debug.hitboxes;
                let key = if self.debug.hitboxes {
                    "debug.show_hitboxes.on"
                } else {
                    "debug.show_hitboxes.off"
                };
                say(&mut self.chat, key);
            }
            DebugAction::ChunkBorders => {
                self.debug.chunk_borders = !self.debug.chunk_borders;
                let key = if self.debug.chunk_borders {
                    "debug.chunk_boundaries.on"
                } else {
                    "debug.chunk_boundaries.off"
                };
                say(&mut self.chat, key);
            }
            DebugAction::AdvancedTooltips => {
                self.options.advanced_item_tooltips ^= true;
                let key = if self.options.advanced_item_tooltips {
                    "debug.advanced_tooltips.on"
                } else {
                    "debug.advanced_tooltips.off"
                };
                say(&mut self.chat, key);
                self.apply_options(true);
            }
            DebugAction::FocusPause => {
                self.options.pause_on_lost_focus ^= true;
                let key = if self.options.pause_on_lost_focus {
                    "debug.pause_focus.on"
                } else {
                    "debug.pause_focus.off"
                };
                say(&mut self.chat, key);
                self.apply_options(true);
            }
            DebugAction::ClearChat => self.chat.clear_messages(),
            DebugAction::CopyLocation => {
                let [x, y, z] = self.local.position();
                let (yaw, pitch) = (self.local.yaw(), self.local.pitch());
                let dimension = &self.dimension_name;
                self.chat.copy(&format!(
                    "/execute in {dimension} run tp @s {x:.2} {y:.2} {z:.2} {yaw:.2} {pitch:.2}"
                ));
                say(&mut self.chat, "debug.copy_location.message");
            }
            DebugAction::CopyData => {
                let target = self.crosshair_hit().map(|hit| hit.pos);
                if let Some(target) = self.debug_snapshot(target).target {
                    let [x, y, z] = target.block;
                    self.chat
                        .copy(&format!("/setblock {x} {y} {z} {}", target.state_name));
                    say(&mut self.chat, "debug.inspect.client.block");
                }
            }
            DebugAction::Spectate => {
                match spectate_request(self.op_level, self.local.game_mode(), self.previous_mode) {
                    Some(mode) => self.request_game_mode(mode),
                    None => self
                        .chat
                        .debug_feedback("debug.creative_spectator.error", true, now),
                }
            }
            DebugAction::Switcher => {
                if self.op_level >= OPERATOR_LEVEL {
                    self.switcher
                        .press(self.local.game_mode(), self.previous_mode);
                } else {
                    self.chat.debug_feedback("debug.gamemodes.error", true, now);
                }
            }
            DebugAction::VersionInfo => {
                say(&mut self.chat, "debug.version.header");
                self.chat.local_message(v774_debug::VERSION, now);
                self.chat.local_message("Protocol: 774", now);
            }
            DebugAction::ReloadPacks => {
                self.reload_packs();
                say(&mut self.chat, "debug.reload_resourcepacks.message");
            }
        }
    }

    fn request_game_mode(&mut self, mode: i32) {
        if let Some(net) = &self.net
            && let Err(error) = net.sender.send(&ChangeGameMode { mode })
        {
            log::warn!("cannot ask for a game mode: {error}");
        }
    }

    fn debug_snapshot(&self, target: Option<[i32; 3]>) -> v774_debug::Snapshot {
        #[allow(unused_mut)]
        let mut position = self.local.position();
        #[cfg(feature = "dev")]
        if let Some(shots) = &self.shots {
            position[1] += shots.debug_y_offset();
        }
        let target = target.and_then(|[tx, ty, tz]| {
            let state = self.world.block(tx, ty, tz)?;
            Some(v774_debug::Target {
                block: [tx, ty, tz],
                state_name: self.assets.registry.state_name(state)?,
            })
        });
        v774_debug::Snapshot {
            fps: self.debug.frames.fps(),
            fps_limit: (self.options.max_fps < mako_client_base::game_options::UNLIMITED_FPS)
                .then_some(self.options.max_fps),
            vsync: self.options.vsync,
            clouds: match self.options.clouds {
                Clouds::Off => "off",
                Clouds::Fast => "fast",
                Clouds::Fancy => "fancy",
            },
            biome_blend: self.biome_blend,
            memory: self.debug.frames.memory(),
            cpu: self.cpu_line.clone(),
            server: (self.hosted.is_some() || self.in_harness()).then(|| {
                (
                    mako_integrated_server::v774::tick_millis(),
                    self.debug.frames.packets(),
                )
            }),
            gui_scale: self.gfx.as_ref().map_or(2.0, |gfx| {
                let (w, h) = gfx.renderer.size();
                crate::hud::scale_for(w, h, self.options.gui_scale)
            }),
            gpu: self.gfx.as_ref().map(|gfx| {
                let info = gfx.renderer.adapter_info();
                v774_debug::GpuInfo {
                    display: gfx.renderer.size(),
                    vendor: match info.vendor {
                        0x10de => "NVIDIA",
                        0x1002 => "ATI",
                        0x8086 => "Intel",
                        0x10005 => "Mesa",
                        _ => "Unknown",
                    }
                    .to_string(),
                    name: info.name.clone(),
                    api: format!("{:?} {}", info.backend, info.driver_info),
                }
            }),
            dimension: if self.dimension_name.is_empty() {
                "minecraft:overworld".to_string()
            } else {
                self.dimension_name.clone()
            },
            position,
            yaw: self.local.yaw(),
            pitch: self.local.pitch(),
            target,
        }
    }

    /// Sends what the recipe book wants the server to know, in order.
    fn send_book_packets(&mut self) {
        let packets: Vec<BookPacket> = self.recipe_book.drain().collect();
        for packet in packets {
            match packet {
                BookPacket::Settings(settings) => self.send(&settings, "a recipe book setting"),
                BookPacket::Place(place) => {
                    #[cfg(feature = "dev")]
                    if let Some(ghost) = self
                        .shots
                        .as_ref()
                        .and_then(|shots| shots.ghost_for(place.recipe, place.container_id))
                    {
                        self.recipe_book.set_ghost(&ghost, &self.world.registries);
                    }
                    self.send(&place, "a recipe click")
                }
                BookPacket::Seen(seen) => self.send(&seen, "a seen recipe"),
            }
        }
    }

    fn operator_items_tab(&self) -> bool {
        self.options.modern.on(Setting::OperatorItemsTab) && self.op_level >= OPERATOR_LEVEL
    }

    fn open_inventory_screen(&mut self) {
        self.inventory_open = true;
        self.recipe_book.screen_opened(Screen::Inventory);
        self.creative = (self.local.game_mode() == GAME_MODE_CREATIVE).then(|| {
            let mut creative = Creative::new(&self.assets.items, self.chat.lang());
            // The real client lists the operator items tab only when its option (off by default)
            // is on, even for operators (oracle run 50577188211, player with `op`).
            creative.set_operator(self.operator_items_tab());
            creative.resolve_variants(&self.world.registries, &|slot| {
                crate::v774_tooltip::lines(
                    slot,
                    &self.world.registries,
                    &self.assets.items,
                    self.chat.lang(),
                )
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
            });
            creative.remember(self.creative_memory);
            creative
        });
        if self.creative.is_some() {
            let writes = self.world.inventory.creative_changes();
            self.creative_writes(writes);
        }
        self.set_grab(false);
    }

    /// The oracle screenshot harness: applies the scenario's packets and asks for the frames.
    #[cfg(feature = "dev")]
    fn drive_shots(&mut self, event_loop: &ActiveEventLoop, now: Instant) {
        let Some(shots) = &mut self.shots else {
            return;
        };
        let mut frame = shots.frame(
            now,
            &crate::v774_shots::FrameContext {
                entity_id: self.local.entity_id(),
                items: &self.assets.items,
                blocks: &self.assets.registry,
                world: &self.world,
            },
        );
        self.server_hud.tab_held = frame.tab;
        if entities::SHOT_TICK_CLOCK.load(std::sync::atomic::Ordering::Relaxed) {
            // A frame that waits for its shot carries tick 0: it says nothing about the clock.
            let behind = frame.tick.saturating_sub(self.shot_last_tick);
            if frame.tick != 0 {
                self.shot_last_tick = frame.tick;
            }
            self.shot_hurt_seconds += behind as f32 * 0.05;
            self.shot_boss_seconds += behind as f32 * 0.05;
            self.shot_particle_ticks += behind.min(400);
            self.shot_local_seconds += behind as f32 * 0.05;
            let pending = f32::from_bits(
                entities::SHOT_TICK_SECONDS.load(std::sync::atomic::Ordering::Relaxed),
            );
            entities::SHOT_TICK_SECONDS.store(
                (pending + behind as f32 * 0.05).to_bits(),
                std::sync::atomic::Ordering::Relaxed,
            );
        }
        self.shot_jump = frame.jump_scale;
        if let Some([walked_o, walked, amount_o, amount]) = frame.bob {
            self.local.set_view_bob(walked_o, walked, amount_o, amount);
        }
        self.local.set_shot_partial(frame.partial_tick);
        if let Some(at) = frame.camera_pos {
            self.view_cam.set_eye(DVec3::from_array(at));
        }
        self.shot_jump_rest = frame.jump_cooldown > 0;
        self.shot_game_time = frame.game_time;
        self.shot_world_time = frame.real_time;
        // The real client's texture animations count world ticks, so a shot that carries the
        // real world time plays the fire frames of that tick.
        if let Some(time) = frame.real_time {
            self.fire_clock = time as f32;
        }
        if let Some(millis) = frame.glint_millis {
            self.glint_seconds = (millis / 1000.0).rem_euclid(3300.0) as f32;
        }
        self.lids.force_openness(frame.lid_openness);
        // The oracle's typed text and keys reach the open chat before the step that closes it.
        for (code, text, mods) in &frame.keys {
            if self.chat.is_open() {
                let outcome = self
                    .chat
                    .key(*code, text.as_deref(), mods.ctrl, mods.shift, false);
                if let Some(send) = outcome.send
                    && let Some(net) = &self.net
                    && let Err(error) = send.deliver(&net.sender)
                {
                    log::warn!("cannot send a chat packet: {error}");
                }
            }
        }
        self.chat.hold_open(frame.chat, now);
        self.chat.drop_request();
        if frame.vanilla_chat_types {
            self.chat.set_chat_formats(ChatFormat::vanilla_list());
        }
        if frame.hardcore {
            self.local.set_hardcore(true);
        }
        for event in frame.events {
            self.apply(event);
        }
        if frame.f1 {
            self.hud_hidden = !self.hud_hidden;
        }
        // The key does nothing on the sleeper's screen.
        for _ in 0..frame
            .f5
            .min(if self.local.sleeping() { 0 } else { u32::MAX })
        {
            self.perspective = self.perspective.next();
        }
        if frame.sneak != self.shot_sneak {
            self.shot_sneak = frame.sneak;
            self.action(Action::Sneak, frame.sneak);
        }
        if frame.jump != self.shot_jump_key {
            self.shot_jump_key = frame.jump;
            self.action(Action::Jump, frame.jump);
        }
        if frame.forward != self.shot_forward {
            self.shot_forward = frame.forward;
            self.action(Action::Forward, frame.forward);
        }
        if frame.sprint != self.shot_sprint {
            self.shot_sprint = frame.sprint;
            self.action(Action::Sprint, frame.sprint);
        }
        self.shot_strafe = frame.strafe;
        if frame.use_key != self.shot_use {
            self.shot_use = frame.use_key;
            self.action(Action::Use, frame.use_key);
        }
        if frame.attack != self.shot_attack {
            self.shot_attack = frame.attack;
            self.action(Action::Attack, frame.attack);
        }
        if frame.toggle_debug {
            self.debug.toggle();
        }
        if frame.open_inventory {
            self.open_inventory_screen();
        }
        if let Some(menu) = frame.menu {
            if menu == "worlds" {
                self.open_shot_worlds(&frame.worlds);
            } else {
                self.open_shot_menu(&menu);
            }
        }
        if let Some(name) = &frame.screenshot_message {
            self.chat
                .screenshot_saved(std::path::Path::new(name), Instant::now());
        }
        if let Some(notches) = frame.wheel {
            if self.advancements.is_open() {
                self.advancements.wheel(notches);
            }
            if self.mod_menu_open() {
                let delta = winit::event::MouseScrollDelta::LineDelta(0.0, notches as f32);
                self.mod_menu_input(MenuInput::Wheel(delta));
            }
            self.chat.wheel(notches, false);
            let (size, _) = self.gui_geometry();
            self.pause.scroll(notches, size);
        }
        if let Some((x, y)) = frame.cursor {
            let scale = f32::from(crate::v774_shots::GUI_SCALE);
            self.cursor = (x * scale, y * scale);
            self.bundle_follow_pointer();
        }
        if frame.toggle_hud {
            self.hud_hidden = !self.hud_hidden;
        }
        if self.pack_screen.is_some() {
            let (size, cursor) = self.gui_geometry();
            let mut done = false;
            if let Some(screen) = &mut self.pack_screen {
                for path in std::mem::take(&mut frame.dropped) {
                    screen.dropped(path);
                }
                if let Some(notches) = frame.wheel {
                    screen.scroll(cursor, size, notches);
                }
                for click in std::mem::take(&mut frame.clicks) {
                    done |= screen.press(click, size) == PackAction::Done;
                    screen.release();
                }
                for (code, text, mods) in std::mem::take(&mut frame.keys) {
                    screen.key(code, text.as_deref(), mods);
                }
            }
            if done {
                self.close_pack_screen();
            }
        }
        self.say_copy_failure();
        if self.worlds.is_some() {
            let scale = f32::from(crate::v774_shots::GUI_SCALE);
            for &(x, y) in &frame.clicks {
                let (size, _) = self.gui_geometry();
                self.cursor = (x * scale, y * scale);
                if let Some(worlds) = &mut self.worlds {
                    worlds.press((x, y), size);
                }
            }
            for (code, text, _) in &frame.keys {
                let (size, _) = self.gui_geometry();
                if let Some(worlds) = &mut self.worlds {
                    worlds.key(*code, text.as_deref(), size.1);
                }
            }
        }
        for drag in frame.drags {
            let scale = f32::from(crate::v774_shots::GUI_SCALE);
            match drag {
                Some((x, y)) => {
                    self.cursor = (x * scale, y * scale);
                    self.advancements.drag((x, y));
                }
                None => self.advancements.release(),
            }
        }
        for (code, text, mods) in frame.keys {
            if self.death.screen_open() {
                self.death_key(code, event_loop);
                continue;
            }
            let input = self.menu_input(Bind::Key(code));
            let creative = self.local.game_mode() == GAME_MODE_CREATIVE;
            if self.inventory_open {
                if let Some(creative) = self.creative.as_mut().filter(|c| c.typing()) {
                    creative.key(code, text.as_deref(), mods);
                } else if self.recipe_book.key(code, text.as_deref(), mods) {
                } else if self.containers.is_open(&self.world.inventory) {
                    if let Some(packets) = self.containers.key(
                        &mut self.world.inventory,
                        &self.assets.items,
                        code,
                        text.as_deref(),
                        input,
                        mods,
                        creative,
                    ) {
                        self.container_packets(packets);
                    }
                } else if self.creative.is_none() {
                    self.inventory_key(code);
                } else if input.swap.is_some() {
                    self.bundle_before_move();
                    self.creative_key(code);
                }
            }
            if self.server_screens.is_open() {
                let out = self.server_screens.key(
                    code,
                    text.as_deref(),
                    false,
                    false,
                    self.chat.lang(),
                    Instant::now(),
                );
                self.screens_outcome(out);
            }
        }
        for input in frame.inputs {
            match input {
                GameInput::Hotbar(slot) => self.action(Action::Hotbar(slot), true),
                GameInput::Wheel(amount) => {
                    let amount = MouseScrollDelta::LineDelta(0.0, amount as f32);
                    self.scroll_hotbar(crate::wheel::wheel_notches(amount));
                }
                GameInput::Middle => {
                    if let Some(bind) = Bind::mouse(MouseButton::Middle) {
                        self.spectator_bind(bind);
                    }
                }
            }
        }
        for notches in frame.scrolls {
            if self.inventory_open {
                self.bundle_wheel(notches);
            } else if self.server_screens.takes_wheel() {
                let (size, _) = self.gui_geometry();
                self.server_screens.scroll(notches, size);
            }
        }
        if frame.close_inventory && self.inventory_open {
            // Without the packet: the harness server answers it with its own inventory.
            self.containers.close();
            self.bundle_close();
            self.recipe_book.screen_closed();
            self.inventory_open = false;
        }
        let click_button = if frame.click_right {
            MouseButton::Right
        } else {
            MouseButton::Left
        };
        if self.inventory_open && frame.open_inventory {
            // Like the real client, the mouse starts in the middle of the window.
            let (width, height) = crate::v774_shots::WINDOW;
            self.cursor = (width as f32 / 2.0, height as f32 / 2.0);
        }
        for (x, y) in frame.panel_clicks {
            // The oracle's clicks on the crafting screens count from the panel's corner.
            let scale = f32::from(crate::v774_shots::GUI_SCALE);
            let (size, _) = self.gui_geometry();
            let layout = self.recipe_book.layout(size.0);
            let (left, top) = crate::v774_hud::inventory_origin(layout, size.1);
            let pointer =
                std::mem::replace(&mut self.cursor, ((left + x) * scale, (top + y) * scale));
            let shift = std::mem::replace(&mut self.shift, frame.click_shift);
            self.inventory_click(click_button);
            self.inventory_release(click_button);
            self.shift = shift;
            // The oracle's clicks never move its mouse.
            self.cursor = pointer;
        }
        if let Some((x, y)) = frame.panel_hover
            && self.inventory_open
        {
            let scale = f32::from(crate::v774_shots::GUI_SCALE);
            let (size, _) = self.gui_geometry();
            let layout = self.recipe_book.layout(size.0);
            let (left, top) = crate::v774_hud::inventory_origin(layout, size.1);
            self.cursor = ((left + x) * scale, (top + y) * scale);
        }
        for (x, y, right) in frame.container_clicks {
            let scale = f32::from(crate::v774_shots::GUI_SCALE);
            self.cursor = (x * scale, y * scale);
            self.inventory_click(if right {
                MouseButton::Right
            } else {
                MouseButton::Left
            });
            self.containers.release();
            let (width, height) = crate::v774_shots::WINDOW;
            self.cursor = (width as f32 / 2.0, height as f32 / 2.0);
        }
        for (x, y) in frame.clicks {
            let scale = f32::from(crate::v774_shots::GUI_SCALE);
            let pointer = std::mem::replace(&mut self.cursor, (x * scale, y * scale));
            if self.creative.is_some() {
                let shift = std::mem::replace(&mut self.shift, frame.click_shift);
                self.creative_click(click_button, true);
                self.creative_click(click_button, false);
                self.shift = shift;
            } else if self.advancements.is_open() {
                let (_, cursor) = self.gui_geometry();
                let out = self.advancements.press(MouseButton::Left, cursor);
                self.screens_outcome(out);
            } else if self.server_screens.is_open() {
                let (size, cursor) = self.gui_geometry();
                let out = self.server_screens.press(
                    MouseButton::Left,
                    cursor,
                    size,
                    self.chat.lang(),
                    Instant::now(),
                );
                self.screens_outcome(out);
                self.server_screens.release();
            } else if self.pause.is_open() {
                let (size, cursor) = self.gui_geometry();
                let action = self
                    .pause
                    .press(MouseButton::Left, cursor, size, &mut self.options);
                self.pause_action(action, event_loop);
                self.pause.release();
            } else if self.chat.is_open() && !frame.click_right {
                let (_, cursor) = self.gui_geometry();
                let outcome = self.chat.press(cursor, frame.click_shift);
                self.chat_clicked(outcome);
            } else if self.death.screen_open() {
                let (size, cursor) = self.gui_geometry();
                self.death_click(cursor, size, event_loop);
            }
            self.cursor = pointer;
        }
        if frame.reload {
            self.reload_packs();
        }
        if let Some(percent) = frame.download {
            let note = match u64::try_from(percent) {
                Ok(percent) => DownloadNote::Percent {
                    index: 1,
                    count: 1,
                    percent,
                },
                Err(_) => DownloadNote::Failed {
                    failed: 1,
                    count: 1,
                },
            };
            self.show_download((note, false));
        }
        if let Some(name) = frame.shot {
            self.shot_name = Some(name);
            self.screenshot_pending = true;
        }
        if frame.done {
            event_loop.exit();
        }
    }

    /// Writes the frame the harness asked for to its own folder, not the player's screenshots.
    #[cfg(feature = "dev")]
    fn save_harness_shot(&mut self, name: &str) {
        log::info!("shot {name}: dig progress {:?}", self.local.dig_progress());
        log::info!(
            "shot {name}: feet {:?} camera {:?} view {:?} yaw {:.1} pitch {:.1} eye {:.3}",
            self.local.position(),
            self.camera.eye().to_array(),
            self.view_cam.eye().to_array(),
            self.local.yaw(),
            self.local.pitch(),
            self.local.camera_eye().y - self.local.position()[1],
        );
        log::info!(
            "shot {name}: {} entities in the world, {} named",
            self.world.entities.len(),
            self.world
                .entities
                .iter()
                .filter(|e| self.world.entity_name(e.id).is_some())
                .count()
        );
        let Some(shots) = &mut self.shots else {
            return;
        };
        let path = shots.file_for(name);
        let saved = self
            .gfx
            .as_mut()
            .and_then(|gfx| gfx.renderer.take_screenshot())
            .map(|shot| {
                std::fs::create_dir_all(shots.dir())
                    .map_err(anyhow::Error::from)
                    .and_then(|()| crate::screenshot::write_png(&path, &shot))
            });
        match saved {
            Some(Ok(())) => log::info!(
                "saved harness frame {} feet {:?} eye {:?} view eye {:?} pose {:?}",
                path.display(),
                self.local.feet(),
                self.camera.eye().to_array(),
                self.view_cam.eye().to_array(),
                self.local.physics().pose
            ),
            Some(Err(error)) => log::warn!("cannot save {}: {error:#}", path.display()),
            None => log::warn!("no frame to save for {name}"),
        }
        shots.shot_saved();
    }

    fn save_screenshot(&mut self, now: Instant) {
        #[cfg(feature = "dev")]
        if let Some(name) = self.shot_name.take() {
            self.save_harness_shot(&name);
            return;
        }
        let Some(shot) = self
            .gfx
            .as_mut()
            .and_then(|gfx| gfx.renderer.take_screenshot())
        else {
            return;
        };
        let saved = MinecraftDir::locate()
            .map_err(anyhow::Error::from)
            .and_then(|dir| {
                crate::screenshot::save(
                    &dir.root().join("screenshots"),
                    &shot,
                    std::time::SystemTime::now(),
                )
            });
        match saved {
            Ok(path) => {
                log::info!("saved screenshot {}", path.display());
                self.chat.screenshot_saved(&path, now);
            }
            Err(error) => {
                let template = self.chat.lang().get("screenshot.failure");
                let template = template.map_or("Couldn't save screenshot: %s", String::as_str);
                let line = template.replacen("%s", &format!("{error:#}"), 1);
                self.chat.local_message(&line, now);
            }
        }
    }

    /// The server HUD styles follow the mods the server allows.
    fn restyle(&mut self) {
        let mods = &self.mod_hud.mods;
        self.ui_style = mods.ui;
        self.tag_style = mods.nametag.map(|tag| tag.style).unwrap_or_default();
        self.chat
            .set_action_bar_moved(self.ui_style.action_bar_moved);
    }

    fn send<P: Packet>(&self, packet: &P, what: &str) {
        self.debug.frames.count_tx();
        if let Some(net) = &self.net
            && let Err(error) = net.sender.send(packet)
        {
            log::warn!("cannot send {what}: {error}");
        }
    }

    /// Starts the integrated server for a saved world and joins it.
    fn enter_world(&mut self, folder: &str) {
        let result = (|| -> Result<(crate::v774_host::Hosted, Net)> {
            let hosted = crate::v774_host::open_world(
                folder,
                mako_integrated_server::v774::HostConfig::localhost(0),
            )?;
            let address = format!("127.0.0.1:{}", hosted.address().port());
            let target = Target::parse(&address, &self.player.name)?
                .with_session(self.player.session.clone());
            let net = connect(&target, &self.options)?;
            Ok((hosted, net))
        })();
        match result {
            Ok((hosted, net)) => {
                self.hosted = Some(hosted);
                self.net = Some(net);
                self.sent_information = Some(v774_settings::client_information(&self.options));
                self.worlds = None;
                self.set_grab(true);
            }
            Err(error) => {
                log::warn!("cannot open the world {folder}: {error:#}");
                if let Some(worlds) = &mut self.worlds {
                    worlds.show_error(format!("Cannot open the world: {error:#}"));
                }
            }
        }
    }

    /// A game shown by the title screen in its window: ending it returns
    /// there instead of closing the client.
    pub fn hosted(start: Start, assets: Assets) -> Result<Self> {
        let mut game = Self::new(start, false, assets)?;
        game.shell = true;
        Ok(game)
    }

    /// Takes over the title screen's window and renderer. On failure the
    /// renderer goes back unchanged apart from the block atlas attempt.
    pub fn attach(
        &mut self,
        window: Arc<Window>,
        mut renderer: Renderer,
    ) -> std::result::Result<(), Box<(anyhow::Error, Renderer)>> {
        // Packs the server pushed while connecting, or a changed pack list, since the assets
        // were built.
        let stale = self.assets.stamp != v774_packs::Stamp::now(&self.options);
        // A pack the server pushed while connecting comes in as the real client brings it in:
        // by a reload under the overlay.
        let server_pack = stale && !self.server_packs.stack().is_empty();
        if stale
            && !server_pack
            && let Err(error) = self.rebuild_assets()
        {
            log::warn!("the resource packs are not applied: {error:#}");
        }
        // The 1.21.11 tile table first, so the atlas swap does not build
        // (and warn about) a 1.8.9 table that is replaced right away.
        renderer
            .world_mut()
            .set_tile_table(self.assets.tiles.clone());
        if let Err(error) = renderer.set_block_atlas(&self.assets.atlas) {
            return Err(Box::new((error.into(), renderer)));
        }
        self.install(&mut renderer);
        self.last_frame = Instant::now();
        self.gfx = Some(Gfx { window, renderer });
        if server_pack {
            self.reload_packs();
        }
        Ok(())
    }

    pub fn renderer_mut(&mut self) -> Option<&mut Renderer> {
        self.gfx.as_mut().map(|gfx| &mut gfx.renderer)
    }

    pub fn perf_view(&self) -> PerfView {
        PerfView {
            in_world: self.net.is_some() && self.worlds.is_none() && !self.loading.is_open(),
            gui_open: !self.grabbed,
            entities: u32::try_from(self.world.entities.iter().count()).unwrap_or(u32::MAX),
            render_distance: u8::try_from(self.render_distance).unwrap_or(u8::MAX),
        }
    }

    /// Set once the hosted game wants to end.
    pub fn take_exit(&mut self) -> Option<Exit> {
        self.exit.take()
    }

    /// Leaves the server or world (a singleplayer world saves while its
    /// server shuts down) and hands the renderer back with everything the
    /// 1.21.11 world put in it cleared. The assets are kept for the next join.
    pub fn detach(mut self) -> (Option<(Arc<Window>, Renderer)>, Assets) {
        self.set_grab(false);
        let net = self.net.take();
        drop(self.hosted.take());
        drop(net);
        self.reset_world(Dimension::OVERWORLD);
        let gfx = self.gfx.take().map(
            |Gfx {
                 window,
                 mut renderer,
             }| {
                renderer.ui_mut().set_mc_font(None);
                renderer.set_v774(false);
                renderer.world_mut().forget_tile_table();
                renderer.set_block_animations(mako_assets::Animator::new(Vec::new()));
                renderer.entities_mut().clear();
                renderer.entities_v774_mut().clear();
                renderer.hand_v774_mut().clear();
                renderer.set_gui_v774_at(None);
                renderer.gui_v774_mut().clear();
                renderer.set_boss_darken(0.0);
                renderer.set_camera_overlay_texture(None);
                renderer.set_cracks(&[]);
                renderer.set_face_cracks(&[]);
                renderer.set_outline_boxes(&[]);
                renderer.set_cloud_weather(0.0, 0.0);
                renderer.set_cloud_layer(None);
                renderer.set_weather(WeatherView::default());
                renderer.set_sky_state(SkyState::default());
                (window, renderer)
            },
        );
        (gfx, self.assets)
    }

    fn finish(&mut self, event_loop: &ActiveEventLoop, exit: Exit) {
        if self.shell {
            self.exit = Some(exit);
        } else {
            event_loop.exit();
        }
    }

    /// Leaves the singleplayer world: the server saves it while shutting down.
    fn leave_world(&mut self) {
        self.set_grab(false);
        let net = self.net.take();
        if let Some(hosted) = self.hosted.take() {
            drop(hosted);
        }
        drop(net);
        self.pause.close();
        self.close_inventory();
        self.reload_overlay = None;
        self.advancements = Default::default();
        self.death = Death::default();
        self.local = LocalPlayer::new();
        self.outgoing.clear();
        self.level_events.clear();
        self.sounds.stop_all_records();
        self.music.world_changed(&self.sounds);
        self.reset_world(Dimension::OVERWORLD);
        self.worlds = Some(WorldScreen::new(crate::v774_host::saves()));
    }

    fn world_action(&mut self, action: WorldAction, event_loop: &ActiveEventLoop) {
        match action {
            WorldAction::None => {}
            WorldAction::Play(folder) => self.enter_world(&folder),
            WorldAction::OpenFolder(path) => crate::v774_packs::open_folder(&path),
            WorldAction::Quit => self.finish(event_loop, Exit::Menu(None)),
        }
    }

    /// The player is in the world: no screen, chat or menu owns the input.
    /// The Zoom mod's key or mouse button: holding it zooms (when the server allows the mod),
    /// releasing it always ends the zoom. Returns whether the input was the zoom key.
    fn zoom_input(&mut self, code: Option<i32>, pressed: bool, repeat: bool) -> bool {
        let mods = &mut self.mod_hud.mods;
        if !mods.active(mako_mods::ZOOM) && !(mods.zoom.is_held() && !pressed) {
            return false;
        }
        let held_keys = &self.held_keys;
        let hit = v774_hud_mods::zoom_key_hit(mods, code, pressed, |held| {
            held_keys
                .iter()
                .any(|key| crate::keybinds::input_code(Some(*key), None) == Some(held))
        });
        if !hit {
            return false;
        }
        if !pressed {
            mods.zoom.set_held(false);
            return false;
        }
        if !(self.grabbed && self.playing()) {
            return false;
        }
        if !repeat {
            self.mod_hud.mods.zoom.set_held(true);
        }
        true
    }

    fn screen_wants_mouse(&self) -> bool {
        self.chat.is_open()
            || self.pause.is_open()
            || self.inventory_open
            || self.death.screen_open()
            || self.advancements.is_open()
            || self.server_screens.is_open()
            || self.worlds.is_some()
            || self.consent.is_some()
            || self.pack_screen.is_some()
    }

    fn stopwatch_input(&mut self, code: Option<i32>) -> bool {
        let held_keys = &self.held_keys;
        self.mod_hud.stopwatch_key(
            code,
            |held| {
                held_keys
                    .iter()
                    .any(|key| crate::keybinds::input_code(Some(*key), None) == Some(held))
            },
            Instant::now(),
        )
    }

    fn playing(&self) -> bool {
        self.grabbed
            && !self.chat.is_open()
            && !self.pause.is_open()
            && !self.inventory_open
            && !self.death.screen_open()
    }

    /// A server screen opened: it takes the place of any other screen and the mouse.
    /// Using a book and quill opens its editor (the server gets Use Item as usual): looks for the
    /// Use Item the player just queued and, when the hand held a writable book, shows the pages.
    fn open_book_editor_if_used(&mut self) {
        if self.server_screens.is_open() {
            return;
        }
        let hand = self.outgoing.iter().find_map(|packet| match packet {
            Outgoing::Interact(InteractionPacket::UseItem(use_item)) => Some(use_item.hand),
            _ => None,
        });
        if let Some(hand) = hand {
            self.open_book_editor(hand);
        }
    }

    /// Shows the pages of the book and quill in `hand` (0 main, 1 off hand).
    fn open_book_editor(&mut self, hand: i32) {
        let inventory = &self.world.inventory;
        let (slot, number) = if hand == 1 {
            (
                inventory.player_slots.get(OFF_HAND_MENU_INDEX),
                OFF_HAND_SLOT,
            )
        } else {
            (
                Some(held_stack(inventory, &self.local)),
                i32::from(self.local.selected_slot()),
            )
        };
        let Some(slot) = slot.filter(|s| !s.is_empty()) else {
            return;
        };
        if self.world.registries.item_name(slot.item_id) != Some(WRITABLE_BOOK) {
            return;
        }
        let pages: Vec<String> = slot
            .added
            .iter()
            .find_map(|component| match component {
                DataComponent::WritableBookContent(pages) => {
                    Some(pages.iter().map(|page| page.raw.clone()).collect())
                }
                _ => None,
            })
            .unwrap_or_default();
        self.server_screens
            .open_edit_book(pages, number, &self.player.name, Instant::now());
        self.screen_opened();
    }

    fn mod_menu_open(&self) -> bool {
        self.mod_menu.as_ref().is_some_and(|menu| menu.is_open())
    }

    fn menu_screen(&self) -> Option<MenuScreen> {
        let (width, height) = self.gfx.as_ref()?.renderer.size();
        Some(MenuScreen {
            width,
            height,
            gui_scale: crate::hud::scale_for(width, height, self.options.gui_scale),
        })
    }

    fn open_mod_menu(&mut self) {
        let Some(screen) = self.menu_screen() else {
            return;
        };
        let Some(menu) = &mut self.mod_menu else {
            return;
        };
        let centre = menu.open(screen);
        self.set_grab(false);
        if let (Some((x, y)), Some(gfx)) = (centre, &self.gfx) {
            self.cursor = (x, y);
            let at = winit::dpi::PhysicalPosition::new(f64::from(x), f64::from(y));
            if let Err(error) = gfx.window.set_cursor_position(at) {
                log::debug!("cannot move the cursor to the centre: {error}");
            }
        }
    }

    fn close_mod_menu(&mut self) {
        if let Some(menu) = &mut self.mod_menu
            && crate::v774_mod_menu::yield_to_screen(
                menu.as_mut(),
                &self.mod_hud.mods,
                &mut self.controls,
            )
        {
            self.restyle();
        }
    }

    /// The open menu takes the mouse and the keyboard, as any screen does.
    fn mod_menu_event(&mut self, event: &WindowEvent) -> bool {
        let Some(input) = MenuInput::of(event) else {
            return matches!(event, WindowEvent::KeyboardInput { .. });
        };
        self.mod_menu_input(input)
    }

    fn mod_menu_input(&mut self, input: MenuInput<'_>) -> bool {
        match input {
            MenuInput::Cursor { x, y } => self.cursor = (x, y),
            MenuInput::Key { code, pressed, .. } => self.track_key(code, pressed),
            _ => {}
        }
        let Some(screen) = self.menu_screen() else {
            return true;
        };
        let (shift, ctrl) = (self.shift, self.ctrl);
        let Some(menu) = &mut self.mod_menu else {
            return false;
        };
        let reply = self
            .mod_hud
            .with_seen(Instant::now(), |mods, frame| {
                menu.input(input, screen, shift, ctrl, mods, frame)
            })
            .unwrap_or_default();
        let closed = reply.closed || !menu.is_open();
        if reply.click {
            self.sounds.play_event(
                "ui.button.click",
                None,
                0.25,
                1.0,
                mako_audio::Category::Master,
            );
        }
        self.restyle();
        if closed {
            self.set_grab(true);
        }
        true
    }

    /// The keys held down, which a closing screen hands back to the movement binds.
    fn track_key(&mut self, code: KeyCode, pressed: bool) {
        if !pressed {
            self.held_keys.retain(|k| *k != code);
        } else if !self.held_keys.contains(&code) && self.held_keys.len() < 16 {
            self.held_keys.push(code);
        }
    }

    fn screen_opened(&mut self) {
        self.close_advancements();
        self.close_mod_menu();
        self.close_inventory();
        self.pause.close();
        self.set_grab(false);
    }

    /// Another screen takes the advancements screen's place.
    fn close_advancements(&mut self) {
        if self.advancements.is_open() {
            let out = self.advancements.close();
            self.screens_outcome(crate::v774_server_screens::Outcome {
                closed: false,
                ..out
            });
        }
    }

    /// Sends what a server screen produced and hands the mouse back when it closed.
    fn screens_outcome(&mut self, out: crate::v774_server_screens::Outcome) {
        if let Some(net) = &self.net {
            for send in &out.send {
                if let Err(error) = send.deliver(&net.sender) {
                    log::warn!("cannot send a screen packet: {error}");
                }
            }
        }
        if let Some(text) = out.suggest {
            self.chat.open(&text, Instant::now());
        }
        if self.server_screens.take_reopen_pause() {
            if std::mem::take(&mut self.credits_link) {
                self.pause.open_credits(&self.options);
            } else {
                self.pause.open();
            }
        }
        if self.advancements.take_reopen_pause() {
            self.pause.open();
        }
        if out.closed {
            self.set_grab(true);
        }
    }

    /// The advancements screen (key L): asks the server for the tab it shows.
    fn open_advancements(&mut self, from_pause: bool) {
        self.screen_opened();
        let out = self.advancements.open(from_pause);
        self.screens_outcome(crate::v774_server_screens::Outcome {
            closed: false,
            ..out
        });
    }

    /// The oracle's `worlds` screen with the scenario's saved worlds in a folder of our own.
    #[cfg(feature = "dev")]
    fn open_shot_worlds(&mut self, fixtures: &[crate::v774_shots::WorldFixture]) {
        let root = std::env::temp_dir().join(format!("mako-shot-worlds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let saves = SavesV774::new(Some(root.clone()));
        for world in fixtures {
            let mode = if world.creative {
                GameMode::Creative
            } else {
                GameMode::Survival
            };
            // Our worlds keep 32 characters of a name.
            let name: String = world.name.chars().take(32).collect();
            match saves.create(&name, 1, mode, WorldTypeV774::Flat, world.played) {
                Ok((folder, _)) => {
                    if let Err(error) = std::fs::rename(root.join(folder), root.join(&world.folder))
                    {
                        log::warn!("cannot name a fixture world: {error}");
                    }
                }
                Err(error) => log::warn!("cannot write a fixture world: {error}"),
            }
        }
        self.worlds = Some(WorldScreen::new(saves));
        let (width, height) = crate::v774_shots::WINDOW;
        self.cursor = (width as f32 / 2.0, height as f32 / 2.0);
    }

    /// The shot harness opens the pause menu or an options page, with the mouse in the middle of
    /// the window as the real client leaves it.
    #[cfg(feature = "dev")]
    fn open_shot_menu(&mut self, menu: &str) {
        if menu == "f3_switcher" {
            self.switcher
                .press(self.local.game_mode(), self.previous_mode);
            return;
        }
        if menu == "f3_advanced" {
            self.debug_action(DebugAction::AdvancedTooltips);
            return;
        }
        if menu == "f3_hitboxes" {
            self.debug_action(DebugAction::Hitboxes);
            return;
        }
        if menu == "f3_chunk_borders" {
            self.debug_action(DebugAction::ChunkBorders);
            return;
        }
        if let Some(page) = menu.strip_prefix("mod_menu:") {
            if let Some(menu) = &mut self.mod_menu {
                menu.show(page);
            }
            self.set_grab(false);
            let (width, height) = crate::v774_shots::WINDOW;
            self.cursor = (width as f32 / 2.0, height as f32 / 2.0);
            return;
        }
        if menu == "quill" {
            self.open_book_editor(0);
            return;
        }
        if menu == "advancements" {
            self.open_advancements(false);
            let (width, height) = crate::v774_shots::WINDOW;
            self.cursor = (width as f32 / 2.0, height as f32 / 2.0);
            return;
        }
        if menu == "packs" || menu == "packs_prog" {
            // The pack list over the blurred world (the pause menu stays open under it for the blur).
            self.open_pause();
            if let Ok(dir) = MinecraftDir::locate() {
                let mut screen = PackScreen::open(&dir, &self.options);
                if menu == "packs_prog" {
                    // The search box with "prog" typed into it.
                    for c in ["p", "r", "o", "g"] {
                        screen.key(KeyCode::KeyA, Some(c), Mods::default());
                    }
                }
                self.pack_screen = Some(screen);
            }
            let (width, height) = crate::v774_shots::WINDOW;
            self.cursor = (width as f32 / 2.0, height as f32 / 2.0);
            return;
        }
        self.open_pause();
        // The oracle's world is singleplayer; ours is hosted over a socket. The Server Links scenarios
        // were recorded on the fixture server (a multiplayer pause menu: Player Reporting and Disconnect).
        // `options_online`: the Options page while joined to a server (real frame `options_online`);
        // `pause_online`: the pause menu there (real frame `words_pause`, run 50995324333).
        let connected = matches!(menu, "options_online" | "pause_online");
        self.pause
            .set_singleplayer(!connected && !self.server_screens.has_links());
        self.pause
            .open_page_for_shot(menu.trim_end_matches("_online"), &self.options);
        let (width, height) = crate::v774_shots::WINDOW;
        self.cursor = (width as f32 / 2.0, height as f32 / 2.0);
    }

    /// Where the widget sprites of the jar are in the GUI atlas, once they are loaded.
    fn button_sprites(&self) -> Option<crate::v774_options::ButtonSprites> {
        use crate::v774_containers::Sprite as S;
        let at = |sprite| self.assets.containers.sprite(sprite);
        Some(crate::v774_options::ButtonSprites {
            button: [
                at(S::WidgetButton)?,
                at(S::WidgetButtonHighlighted)?,
                at(S::WidgetButtonDisabled)?,
            ],
            slider: [at(S::WidgetSlider)?, at(S::WidgetSliderHighlighted)?],
            handle: [
                at(S::WidgetSliderHandle)?,
                at(S::WidgetSliderHandleHighlighted)?,
            ],
            unlocked: at(S::WidgetUnlockedButton)
                .zip(at(S::WidgetUnlockedButtonHighlighted))
                .map(|(plain, lit)| [plain, lit]),
            warning: at(S::DialogWarningButton)
                .zip(at(S::DialogWarningButtonHighlighted))
                .map(|(plain, lit)| [plain, lit]),
            checkbox: (|| {
                Some([
                    at(S::WidgetCheckbox)?,
                    at(S::WidgetCheckboxHighlighted)?,
                    at(S::WidgetCheckboxSelected)?,
                    at(S::WidgetCheckboxSelectedHighlighted)?,
                ])
            })(),
            stats: (|| {
                Some([
                    at(S::StatHeader)?,
                    at(S::StatBlockMined)?,
                    at(S::StatItemBroken)?,
                    at(S::StatItemCrafted)?,
                    at(S::StatItemUsed)?,
                    at(S::StatItemPickedUp)?,
                    at(S::StatItemDropped)?,
                    at(S::ContainerSlot)?,
                ])
            })(),
        })
    }

    fn open_pause(&mut self) {
        self.close_mod_menu();
        self.close_inventory();
        self.pause.open();
        self.set_grab(false);
    }

    fn apply_options(&mut self, save: bool) {
        self.controls.apply_options(&self.options);
        self.list_video_modes();
        self.set_fullscreen(self.options.fullscreen);
        self.chat
            .set_look(crate::v774_chat::ChatLook::from_options(&self.options));
        self.sounds.set_volumes(&self.options);
        if let Some(gfx) = &mut self.gfx {
            gfx.renderer.set_vsync(self.options.vsync);
            gfx.renderer.set_low_latency(self.options.low_latency);
            gfx.renderer.set_brightness(self.options.gamma);
            gfx.renderer
                .set_cloud_settings(cloud_settings(&self.options));
        }
        self.limiter.reset();
        self.apply_render_distance();
        self.apply_terrain();
        let information = v774_settings::client_information(&self.options);
        if information.locale != self.loaded_locale {
            let lang = crate::v774_options::load_translations(&information.locale);
            self.assets.language.clone_from(&lang);
            self.mod_hud
                .name_tools(|key| lang.get(key).map(String::as_str));
            self.chat.set_language(lang.clone());
            self.pause.set_language(lang);
            self.loaded_locale.clone_from(&information.locale);
        }
        if self.net.is_some() && self.sent_information.as_ref() != Some(&information) {
            self.send(
                &mako_protocol::v774::hud::serverbound::ClientInformation(information.clone()),
                "client information",
            );
            self.sent_information = Some(information);
        }
        if save && let Err(error) = self.options.save(crate::wheel::options_path().as_deref()) {
            log::warn!("cannot save options: {error}");
        }
    }

    /// Re-meshes every loaded section when Smooth Lighting, Mipmap Levels or
    /// See-Through Leaves changed.
    fn apply_terrain(&mut self) {
        let terrain = terrain_settings(&self.options);
        let blend = self.options.modern.int(Setting::BiomeBlend) as u8;
        let blend_changed = blend != self.biome_blend;
        if blend_changed {
            self.biome_blend = blend;
            self.mesher.set_biome_blend(blend);
        }
        if terrain == self.terrain {
            if blend_changed {
                let columns: Vec<(i32, i32)> = self.world.column_positions().collect();
                for (x, z) in columns {
                    self.mark_column(x, z);
                }
            }
            return;
        }
        let leaves_changed = terrain.fancy != self.terrain.fancy;
        self.terrain = terrain;
        self.mesher.set_settings(terrain);
        if leaves_changed {
            self.assets.tiles = self
                .assets
                .models
                .tile_table(&self.assets.atlas, terrain.fancy);
            if let Some(gfx) = &mut self.gfx {
                gfx.renderer
                    .world_mut()
                    .set_tile_table(self.assets.tiles.clone());
            }
        }
        let columns: Vec<(i32, i32)> = self.world.column_positions().collect();
        for (x, z) in columns {
            self.mark_column(x, z);
        }
    }

    /// Fullscreen in the chosen video mode, or borderless for "Current". A new mode waits
    /// until the menu is closed, so that dragging the slider does not switch the monitor.
    fn set_fullscreen(&mut self, on: bool) {
        let Some(gfx) = &self.gfx else {
            return;
        };
        let current = gfx.window.fullscreen();
        if current.is_some() == on && self.pause.is_open() {
            return;
        }
        let chosen = self
            .options
            .fullscreen_resolution
            .as_ref()
            .and_then(|wanted| {
                let monitor = gfx.window.current_monitor()?;
                monitor.video_modes().find(|mode| {
                    crate::v774_options::video_mode_names([mode_key(mode)]).first() == Some(wanted)
                })
            });
        let want = on.then(|| chosen.map_or(Fullscreen::Borderless(None), Fullscreen::Exclusive));
        let unchanged = matches!(
            (&current, &want),
            (
                Some(Fullscreen::Borderless(_)),
                Some(Fullscreen::Borderless(_))
            )
        ) || current == want;
        if !unchanged {
            gfx.window.set_fullscreen(want);
        }
    }

    /// Wayland ignores exclusive modes, so none are offered there.
    fn list_video_modes(&self) {
        let wayland = cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some();
        let monitor = self
            .gfx
            .as_ref()
            .and_then(|gfx| gfx.window.current_monitor());
        let modes = monitor.filter(|_| !wayland).map(|monitor| {
            crate::v774_options::video_mode_names(monitor.video_modes().map(|m| mode_key(&m)))
        });
        crate::v774_options::set_video_modes(modes.unwrap_or_default());
    }

    fn pause_action(&mut self, action: PauseAction, event_loop: &ActiveEventLoop) {
        match action {
            PauseAction::None => {}
            PauseAction::Resume => self.set_grab(true),
            PauseAction::Advancements => self.open_advancements(true),
            PauseAction::ServerLinks => {
                self.server_screens
                    .open_links(self.chat.lang(), Instant::now());
                self.screen_opened();
            }
            PauseAction::Statistics => {
                self.outgoing.push(Outgoing::Command(
                    mako_protocol::v774::play::serverbound::ClientCommand {
                        action:
                            mako_protocol::v774::play::serverbound::CLIENT_COMMAND_REQUEST_STATS,
                    },
                ));
            }
            PauseAction::OpenUrl(url) | PauseAction::OpenCreditsUrl(url) => {
                self.credits_link = matches!(action, PauseAction::OpenCreditsUrl(_));
                if self.server_screens.open_link_prompt(url) {
                    self.screen_opened();
                }
            }
            PauseAction::Quit if self.singleplayer && !self.shell => self.leave_world(),
            PauseAction::Quit => self.finish(event_loop, Exit::Menu(None)),
            PauseAction::Options { save } => self.apply_options(save),
            PauseAction::Difficulty(level) => {
                self.outgoing.push(Outgoing::Difficulty(
                    mako_protocol::v774::hud::serverbound::ChangeDifficulty {
                        difficulty: i32::from(level),
                    },
                ));
            }
            PauseAction::Packs => {
                if let Ok(dir) = MinecraftDir::locate() {
                    self.pack_screen = Some(PackScreen::open(&dir, &self.options));
                }
            }
        }
    }

    /// Runs a bound action the player triggered while in the world.
    fn action(&mut self, action: Action, pressed: bool) {
        if action == Action::PlayerList {
            self.server_hud.tab_held = pressed;
        }
        match action {
            Action::Attack => self
                .mod_hud
                .attack(pressed && !self.freecam, Instant::now()),
            Action::Use => self
                .mod_hud
                .use_item(pressed && !self.freecam, Instant::now()),
            _ => {}
        }
        if !pressed {
            if action == Action::Attack && !self.freecam {
                self.local.release_attack(&mut self.outgoing);
            }
            if action == Action::Use {
                self.local.release_use();
            }
            return;
        }
        match action {
            Action::Attack if !self.freecam => {
                let collider = WorldCollider::new(&self.world, &self.assets.registry)
                    .with_table(&self.assets.physics);
                let targets = pick_targets(&self.world, self.local.scale_attribute_id());
                self.local
                    .press_attack(&collider, targets, &mut self.outgoing);
            }
            Action::Use if !self.freecam => {
                let collider = WorldCollider::new(&self.world, &self.assets.registry)
                    .with_table(&self.assets.physics);
                self.local.press_use(&collider, &mut self.outgoing);
                self.open_book_editor_if_used();
            }
            Action::PickBlock if !self.freecam => self.pick_block(),
            Action::TogglePerspective if !self.freecam && !self.local.sleeping() => {
                self.perspective = self.perspective.next();
            }
            Action::Drop if !self.freecam && !self.spectating() => self.drop_item(self.ctrl),
            Action::Inventory if !self.freecam => self.open_inventory_screen(),
            Action::Chat | Action::Command => {
                let prefix = if action == Action::Command { "/" } else { "" };
                self.chat.open(prefix, Instant::now());
                self.set_grab(false);
            }
            Action::Hotbar(slot) if !self.freecam && self.spectating() => {
                let target = self.spectator_menu.key(
                    usize::from(slot),
                    &self.world,
                    self.chat.lang(),
                    self.toast_clock(Instant::now()),
                );
                self.spectator_teleport(target);
            }
            Action::Hotbar(slot) if !self.freecam => {
                self.local.select_slot(i16::from(slot));
            }
            Action::Screenshot => self.screenshot_pending = true,
            Action::Fullscreen => {
                self.options.fullscreen = !self.options.fullscreen;
                self.apply_options(true);
            }
            _ => {}
        }
    }

    fn spectating(&self) -> bool {
        self.local.game_mode() == GAME_MODE_SPECTATOR
    }

    /// The spectator hotbar bind: it is the middle button by default, and pick block still
    /// sends what it sends.
    fn spectator_bind(&mut self, bind: Bind) {
        if self.spectating()
            && !self.freecam
            && self.options.modern.bind(ModernBind::SpectatorHotbar) == bind
        {
            let target = self.spectator_menu.use_selected(
                &self.world,
                self.chat.lang(),
                self.toast_clock(Instant::now()),
            );
            self.spectator_teleport(target);
        }
    }

    fn spectator_teleport(&mut self, target: Option<u128>) {
        if let Some(target) = target {
            self.send(&TeleportToEntity { target }, "teleport to player");
        }
    }

    fn pick_block(&mut self) {
        let collider =
            WorldCollider::new(&self.world, &self.assets.registry).with_table(&self.assets.physics);
        let Some(hit) = self.local.crosshair_hit(&collider) else {
            return;
        };
        let packet = PickItemFromBlock {
            position: BlockPos {
                x: hit.pos[0],
                y: hit.pos[1],
                z: hit.pos[2],
            },
            include_data: self.ctrl,
        };
        self.send(&packet, "pick block");
    }

    fn drop_item(&mut self, whole_stack: bool) {
        self.send_owed_slot();
        let packet = PlayerAction {
            status: if whole_stack {
                ACTION_DROP_STACK
            } else {
                ACTION_DROP_ITEM
            },
            location: BlockPos { x: 0, y: 0, z: 0 },
            face: 0,
            sequence: 0,
        };
        self.send(&packet, "drop item");
    }

    /// A wheel change the next tick would tell goes before an action sent right away.
    fn send_owed_slot(&mut self) {
        if let Some(packet) = self.local.owed_slot() {
            self.send(&packet, "held slot");
        }
    }

    fn swap_hands(&mut self) {
        self.send_owed_slot();
        let packet = PlayerAction {
            status: ACTION_SWAP_HANDS,
            location: BlockPos { x: 0, y: 0, z: 0 },
            face: 0,
            sequence: 0,
        };
        self.send(&packet, "swap hands");
    }

    fn scroll_hotbar(&mut self, notches: i32) {
        if notches == 0 || self.freecam {
            return;
        }
        if self.spectating() {
            let now = self.toast_clock(Instant::now());
            if self.spectator_menu.is_open(now) {
                self.spectator_menu.scroll(notches, now);
            } else {
                self.local.scroll_flying_speed(notches);
            }
            return;
        }
        // Wheel down moves right, like vanilla.
        let slot = (i32::from(self.local.selected_slot()) - notches).rem_euclid(9);
        self.local.scroll_slot(slot as i16);
    }

    fn gui_geometry(&self) -> ((f32, f32), (f32, f32)) {
        let Some(gfx) = &self.gfx else {
            return ((0.0, 0.0), (0.0, 0.0));
        };
        let (width, height) = gfx.renderer.size();
        let scale = crate::hud::scale_for(width, height, self.options.gui_scale).max(1.0);
        let size = (width as f32 / scale, height as f32 / scale);
        let cursor = (self.cursor.0 / scale, self.cursor.1 / scale);
        (size, cursor)
    }

    fn chat_clicked(&mut self, outcome: ClickOutcome) {
        if let Some(send) = outcome.send
            && let Some(net) = &self.net
            && let Err(error) = send.deliver(&net.sender)
        {
            log::warn!("cannot send a chat packet: {error}");
        }
        if let Some(url) = outcome.open_url
            && let Err(error) = crate::links::open(&url)
        {
            log::warn!("cannot open {}: {error}", mako_auth::redact(&url));
        }
        if let Some(path) = outcome.open_file
            && let Err(error) = crate::links::open_file(&path)
        {
            log::warn!("cannot open {}: {error}", path.display());
        }
    }

    /// The death screen takes the place of every other one. A server window is closed with
    /// the respawn, as the real client does.
    fn close_screens_for_death(&mut self) {
        self.death.keep_window(
            self.world
                .inventory
                .open_container
                .as_ref()
                .map(|open| open.id),
        );
        self.containers.close();
        self.close_mod_menu();
        self.recipe_book.screen_closed();
        self.inventory_open = false;
        self.creative = None;
        self.pause.close();
        self.server_screens.close();
        self.close_advancements();
        if self.chat.is_open() {
            let _ = self.chat.key(KeyCode::Escape, None, false, false, false);
        }
    }

    fn score_death(&mut self) {
        let line = self.chat.lang().get("deathScreen.score.value");
        self.death
            .set_score(self.local.score(), line.map(String::as_str));
    }

    fn death_click(&mut self, cursor: (f32, f32), size: (f32, f32), event_loop: &ActiveEventLoop) {
        let pressed = self.death.click(cursor, size, self.local.hardcore());
        self.death_pressed(pressed, event_loop);
    }

    fn death_key(&mut self, code: KeyCode, event_loop: &ActiveEventLoop) {
        let hardcore = self.local.hardcore();
        let pressed = match code {
            KeyCode::Tab => {
                self.death.tab();
                None
            }
            KeyCode::Enter | KeyCode::NumpadEnter => self.death.enter(hardcore),
            KeyCode::Escape => self.death.escape(),
            _ => None,
        };
        // A mouse press on a button sounds where it is handled; a key press sounds here.
        if pressed.is_some() {
            self.sounds.play_button_click();
        }
        self.death_pressed(pressed, event_loop);
    }

    fn death_pressed(&mut self, pressed: Option<DeathClick>, event_loop: &ActiveEventLoop) {
        match pressed {
            Some(DeathClick::Respawn(command)) => {
                self.outgoing.push(Outgoing::Command(command));
            }
            Some(DeathClick::TitleScreen) => self.pause_action(PauseAction::Quit, event_loop),
            Some(DeathClick::Asked) | None => {}
        }
    }

    /// The real client sends the command twice on Escape (`22_bed_leave`).
    fn leave_bed(&mut self, times: usize) {
        for _ in 0..times {
            self.outgoing.extend(self.local.leave_bed());
        }
    }
}

/// The height the sky's lower half is counted from: under it the dark plane shows, above it only
/// fog (real frames from y 290, `1.21.11-shots-own/own_glide_down`). A superflat world counts from
/// its floor.
fn horizon_height(flat: bool, min_y: i32) -> f64 {
    if flat {
        f64::from(min_y)
    } else {
        f64::from(mako_render::daylight::VANILLA_HORIZON)
    }
}

fn mode_key(mode: &winit::monitor::VideoModeHandle) -> (u32, u32, u32, u16) {
    let size = mode.size();
    let millihertz = mode.refresh_rate_millihertz();
    (size.width, size.height, millihertz, mode.bit_depth())
}

impl ApplicationHandler for Game {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        match self.open_graphics(event_loop) {
            Ok(gfx) => self.gfx = Some(gfx),
            Err(error) => {
                self.failure = Some(error);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        self.window_activity.event(&event);
        if matches!(
            event,
            WindowEvent::KeyboardInput { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::MouseWheel { .. }
                | WindowEvent::CursorMoved { .. }
        ) {
            self.last_input = Instant::now();
        }
        if self.mod_menu_open() && self.mod_menu_event(&event) {
            return;
        }
        // The reload overlay takes every new press; releases still arrive.
        if self.reload_overlay.is_some()
            && match &event {
                WindowEvent::KeyboardInput { event, .. } => event.state.is_pressed(),
                WindowEvent::MouseInput { state, .. } => state.is_pressed(),
                WindowEvent::MouseWheel { .. } => true,
                _ => false,
            }
        {
            return;
        }
        match event {
            WindowEvent::CloseRequested => self.finish(event_loop, Exit::Quit),
            WindowEvent::Resized(size) => {
                if let Some(gfx) = &mut self.gfx {
                    gfx.renderer.resize(size.width, size.height);
                }
            }
            WindowEvent::Focused(false) if self.worlds.is_some() => {}
            WindowEvent::Focused(false) => {
                self.held_keys.clear();
                self.controls.clear();
                self.debug.release_keys();
                // Vanilla pauses when the window loses focus while in the world.
                if self.playing() && self.options.pause_on_lost_focus {
                    self.open_pause();
                } else {
                    self.set_grab(false);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x as f32, position.y as f32);
                if self.grabbed && self.cursor_look {
                    let middle = self.window_middle();
                    let (dx, dy) = (position.x - middle.x, position.y - middle.y);
                    if (dx, dy) != (0.0, 0.0) {
                        self.turn_view(dx, dy);
                        if let Some(gfx) = &self.gfx {
                            let _ = gfx.window.set_cursor_position(middle);
                        }
                    }
                }
                if self.server_screens.is_open() {
                    let (_, cursor) = self.gui_geometry();
                    self.server_screens.drag(cursor);
                }
                if self.pack_screen.is_some() {
                    let (size, cursor) = self.gui_geometry();
                    if let Some(screen) = &mut self.pack_screen {
                        screen.drag(cursor, size);
                    }
                }
                if self.advancements.is_open() {
                    let (_, cursor) = self.gui_geometry();
                    self.advancements.drag(cursor);
                }
                if self.pause.is_open() {
                    let (size, cursor) = self.gui_geometry();
                    let action = self.pause.drag(cursor, size, &mut self.options);
                    self.pause_action(action, event_loop);
                }
                if self.inventory_open {
                    let (size, cursor) = self.gui_geometry();
                    if let Some(creative) = &mut self.creative {
                        creative.drag(cursor, size, &self.world.inventory, &self.assets.items);
                    }
                    self.containers.drag(cursor, size);
                    self.inventory_drag();
                    self.bundle_follow_pointer();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let amount = crate::v774_controls::scroll_amount(
                    crate::smooth_scroll::wheel_lines(delta),
                    self.options.modern.get(Setting::ScrollSensitivity),
                    self.options.modern.on(Setting::DiscreteScroll),
                );
                let notches = crate::wheel::wheel_notches(MouseScrollDelta::LineDelta(0.0, amount));
                if self.chat.is_open() {
                    self.chat.wheel(notches, self.shift);
                } else if self.pack_screen.is_some() {
                    let (size, cursor) = self.gui_geometry();
                    if let Some(screen) = &mut self.pack_screen {
                        screen.scroll(cursor, size, notches);
                    }
                } else if self.consent.is_some() {
                } else if self.advancements.is_open() {
                    self.advancements.wheel(notches);
                } else if self.server_screens.wants_blur() || self.server_screens.takes_wheel() {
                    let (size, _) = self.gui_geometry();
                    self.server_screens.scroll(notches, size);
                } else if self.pause.is_open() {
                    let (size, _) = self.gui_geometry();
                    self.pause.scroll(notches, size);
                } else if self.worlds.is_some() {
                    let (size, _) = self.gui_geometry();
                    if let Some(worlds) = &mut self.worlds {
                        worlds.scroll(notches, size.1);
                    }
                } else if self.inventory_open && !self.bundle_wheel(notches) {
                    if let Some(creative) = &mut self.creative {
                        creative.scroll(notches);
                    }
                    self.containers.scroll(notches);
                } else if self.playing()
                    && !self
                        .mod_hud
                        .mods
                        .zoom
                        .scroll(crate::smooth_scroll::wheel_lines(delta))
                {
                    let notches = self.hotbar_wheel.turn(
                        crate::smooth_scroll::wheel_lines(delta),
                        self.options.modern.get(Setting::ScrollSensitivity),
                        self.options.modern.on(Setting::DiscreteScroll),
                    );
                    self.scroll_hotbar(notches);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = state == ElementState::Pressed;
                if !pressed
                    && self.mod_hud.mods.zoom.is_held()
                    && self.zoom_input(
                        crate::keybinds::input_code(None, Some(button)),
                        false,
                        false,
                    )
                {
                    return;
                }
                if pressed
                    && button == MouseButton::Left
                    && crate::v774_options::button_at(self.gui_geometry().1)
                {
                    self.sounds.play_button_click();
                }
                if self.consent.is_some() || self.pack_screen.is_some() {
                    if pressed && button == MouseButton::Left {
                        let (size, cursor) = self.gui_geometry();
                        if let Some(consent) = &self.consent {
                            if let Some(accept) = consent.press(cursor, size) {
                                self.consent_answer(accept);
                            }
                        } else if let Some(screen) = &mut self.pack_screen {
                            match screen.press(cursor, size) {
                                PackAction::Done => self.close_pack_screen(),
                                PackAction::OpenFolder => {
                                    if let Ok(dir) = MinecraftDir::locate() {
                                        v774_packs::open_folder(&dir.resource_pack_dir());
                                    }
                                }
                                PackAction::None => {}
                            }
                            self.say_copy_failure();
                        }
                    } else if button == MouseButton::Left
                        && let Some(screen) = &mut self.pack_screen
                    {
                        screen.release();
                    }
                    return;
                }
                if self.worlds.is_some() {
                    if pressed && button == MouseButton::Left {
                        let (size, cursor) = self.gui_geometry();
                        let action = self
                            .worlds
                            .as_mut()
                            .map_or(WorldAction::None, |worlds| worlds.press(cursor, size));
                        self.world_action(action, event_loop);
                    }
                    return;
                }
                if self.advancements.is_open() {
                    if pressed {
                        let (_, cursor) = self.gui_geometry();
                        let out = self.advancements.press(button, cursor);
                        self.screens_outcome(out);
                    } else {
                        self.advancements.release();
                    }
                    return;
                }
                if self.server_screens.is_open() {
                    if pressed {
                        let (size, cursor) = self.gui_geometry();
                        let out = self.server_screens.press(
                            button,
                            cursor,
                            size,
                            self.chat.lang(),
                            Instant::now(),
                        );
                        self.screens_outcome(out);
                        if self.server_screens.take_disconnect() {
                            self.pause_action(PauseAction::Quit, event_loop);
                        }
                    } else if button == MouseButton::Left {
                        self.server_screens.release();
                    }
                    return;
                }
                if self.pause.is_open() {
                    if pressed {
                        let (size, cursor) = self.gui_geometry();
                        let action = self.pause.press(button, cursor, size, &mut self.options);
                        self.pause_action(action, event_loop);
                    } else if button == MouseButton::Left {
                        self.pause.release();
                    }
                    return;
                }
                if self.inventory_open {
                    if self.creative.is_some() {
                        self.creative_click(button, pressed);
                    } else if !matches!(button, MouseButton::Left | MouseButton::Right) {
                        self.menu_extra_button(button, pressed);
                    } else if !pressed {
                        self.containers.release();
                        self.inventory_release(button);
                    } else {
                        self.inventory_click(button);
                    }
                    return;
                }
                if self.local.sleeping() && !self.grabbed && !self.pause.is_open() {
                    if pressed && button == MouseButton::Left {
                        let (size, cursor) = self.gui_geometry();
                        if crate::v774_death::bed_button(size.0, size.1).contains(cursor) {
                            self.leave_bed(1);
                        }
                    }
                    return;
                }
                if self.death.screen_open() {
                    if pressed && button == MouseButton::Left {
                        let (size, cursor) = self.gui_geometry();
                        self.death_click(cursor, size, event_loop);
                    }
                    return;
                }
                if self.chat.is_open() {
                    if pressed && button == MouseButton::Left {
                        let (_, cursor) = self.gui_geometry();
                        let outcome = self.chat.press(cursor, self.shift);
                        self.chat_clicked(outcome);
                    }
                    return;
                }
                if !self.grabbed {
                    if pressed && button == MouseButton::Left {
                        self.set_grab(true);
                    }
                    return;
                }
                if self.zoom_input(
                    crate::keybinds::input_code(None, Some(button)),
                    pressed,
                    false,
                ) {
                    return;
                }
                if pressed && self.stopwatch_input(crate::keybinds::input_code(None, Some(button)))
                {
                    return;
                }
                let Some(bind) = Bind::mouse(button) else {
                    return;
                };
                if pressed {
                    self.spectator_bind(bind);
                }
                for action in self
                    .controls
                    .bind_changed(bind, pressed, false, Instant::now())
                {
                    self.action(action, pressed);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return;
                };
                let pressed = event.state == ElementState::Pressed;
                self.track_key(code, pressed);
                let zoom_code = crate::keybinds::input_code(Some(code), None);
                if self.zoom_input(zoom_code, pressed, event.repeat) {
                    return;
                }
                if pressed
                    && !event.repeat
                    && !self.pause.capturing()
                    && let Some(action) = self.controls.works_everywhere(Bind::Key(code))
                {
                    self.action(action, true);
                    return;
                }
                if !pressed
                    && self.options.modern.bind(ModernBind::DebugModifier) == Bind::Key(code)
                    && let Some(mode) = self.switcher.close()
                    && mode != self.local.game_mode()
                {
                    self.request_game_mode(i32::from(mode));
                }
                // F3 and its combinations work with a screen open too (real recording).
                if !self.pause.capturing()
                    && self.consent.is_none()
                    && self
                        .debug
                        .key(code, pressed, event.repeat, &self.options.modern)
                {
                    if let Some(action) = self.debug.take_action() {
                        self.debug_action(action);
                    }
                    return;
                }
                if self.consent.is_some() || self.pack_screen.is_some() {
                    if pressed
                        && self.consent.is_none()
                        && code != KeyCode::Escape
                        && let Some(screen) = &mut self.pack_screen
                    {
                        let mods = Mods {
                            ctrl: self.ctrl,
                            shift: self.shift,
                        };
                        screen.key(code, event.text.as_deref(), mods);
                    }
                    if pressed && code == KeyCode::Escape {
                        if self.consent.is_some() {
                            self.consent_answer(false);
                        } else if !self.pack_screen.as_mut().is_some_and(PackScreen::escape) {
                            self.close_pack_screen();
                        }
                    }
                    return;
                }
                let (size, _) = self.gui_geometry();
                if let Some(worlds) = &mut self.worlds {
                    if pressed {
                        let action = worlds.key(code, event.text.as_deref(), size.1);
                        self.world_action(action, event_loop);
                    }
                    return;
                }
                if self.advancements.is_open() {
                    if pressed {
                        let bound = self.options.modern.bind(ModernBind::Advancements);
                        let out = self.advancements.key(code, bound);
                        self.screens_outcome(out);
                    }
                    return;
                }
                if self.server_screens.is_open() {
                    if pressed {
                        let out = self.server_screens.key(
                            code,
                            event.text.as_deref(),
                            self.ctrl,
                            self.shift,
                            self.chat.lang(),
                            Instant::now(),
                        );
                        self.screens_outcome(out);
                    }
                    return;
                }
                if self.chat.is_open() {
                    if pressed {
                        let outcome = self.chat.key(
                            code,
                            event.text.as_deref(),
                            self.ctrl,
                            self.shift,
                            event.repeat,
                        );
                        if let Some(send) = outcome.send
                            && let Some(net) = &self.net
                            && let Err(error) = send.deliver(&net.sender)
                        {
                            log::warn!("cannot send a chat packet: {error}");
                        }
                        if outcome.closed {
                            self.set_grab(true);
                        }
                    }
                    return;
                }
                if self.pause.is_open() {
                    if pressed {
                        let action = self.pause.key(code, &mut self.options);
                        self.pause_action(action, event_loop);
                    }
                    return;
                }
                if self.death.screen_open() {
                    if pressed && !event.repeat {
                        self.death_key(code, event_loop);
                    }
                    return;
                }
                if pressed && code == KeyCode::Escape {
                    if self.local.sleeping() {
                        self.leave_bed(2);
                    } else if self.inventory_open {
                        if !self.creative.as_mut().is_some_and(Creative::stop_typing) {
                            self.close_inventory();
                            self.set_grab(true);
                        }
                    } else {
                        self.open_pause();
                    }
                    return;
                }
                if self.inventory_open {
                    if pressed
                        && self.creative.is_some()
                        && self.menu_input(Bind::Key(code)).swap.is_some()
                    {
                        self.bundle_before_move();
                    }
                    let mods = Mods {
                        ctrl: self.ctrl,
                        shift: self.shift,
                    };
                    if pressed && self.creative_key(code) {
                        return;
                    }
                    if let Some(creative) = self.creative.as_mut().filter(|c| c.typing()) {
                        if pressed {
                            creative.key(code, event.text.as_deref(), mods);
                        }
                        return;
                    }
                    if pressed && self.recipe_book.key(code, event.text.as_deref(), mods) {
                        return;
                    }
                    if pressed
                        && !event.repeat
                        && self.creative.is_none()
                        && !self.containers.is_open(&self.world.inventory)
                        && self.inventory_key(code)
                    {
                        return;
                    }
                    if pressed && self.containers.is_open(&self.world.inventory) {
                        let input = self.menu_input(Bind::Key(code));
                        let creative = self.local.game_mode() == GAME_MODE_CREATIVE;
                        let packets = self.containers.key(
                            &mut self.world.inventory,
                            &self.assets.items,
                            code,
                            event.text.as_deref(),
                            input,
                            mods,
                            creative,
                        );
                        if let Some(packets) = packets {
                            self.container_packets(packets);
                            return;
                        }
                    }
                    if pressed
                        && !event.repeat
                        && self.options.keys.get(Action::Inventory) == Bind::Key(code)
                    {
                        self.close_inventory();
                        self.set_grab(true);
                    }
                    return;
                }
                if pressed
                    && !event.repeat
                    && self.options.modern.bind(ModernBind::Advancements) == Bind::Key(code)
                    && self.grabbed
                    && self.net.is_some()
                {
                    self.open_advancements(false);
                    return;
                }
                if pressed && !event.repeat && code == KeyCode::ShiftRight && self.playing() {
                    self.open_mod_menu();
                    return;
                }
                if pressed
                    && !event.repeat
                    && self.playing()
                    && self.stopwatch_input(crate::keybinds::input_code(Some(code), None))
                {
                    return;
                }
                if pressed && !event.repeat {
                    let bind = Bind::Key(code);
                    if self.options.modern.bind(ModernBind::ToggleGui) == bind {
                        self.hud_hidden = !self.hud_hidden;
                    }
                    self.spectator_bind(bind);
                    if self.options.modern.bind(ModernBind::SwapOffhand) == bind
                        && !self.freecam
                        && !self.spectating()
                    {
                        self.swap_hands();
                    }
                }
                let now = Instant::now();
                for action in
                    self.controls
                        .bind_changed(Bind::Key(code), pressed, event.repeat, now)
                {
                    if !event.repeat {
                        self.action(action, pressed);
                    }
                }
            }
            WindowEvent::DroppedFile(path) => {
                if let Some(screen) = &mut self.pack_screen {
                    screen.dropped(path);
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                let state = modifiers.state();
                self.ctrl = state.control_key();
                self.shift = state.shift_key();
            }
            WindowEvent::RedrawRequested => self.frame(event_loop),
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if matches!(event, DeviceEvent::MouseMotion { .. }) && self.grabbed {
            self.last_input = Instant::now();
        }
        if let DeviceEvent::MouseMotion { delta } = event
            && self.grabbed
            && !self.cursor_look
        {
            self.turn_view(delta.0, delta.1);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(gfx) = &self.gfx else {
            return;
        };
        // The player's Max Framerate, paced like the 1.8.9 path, lowered by
        // the vanilla "Reduce FPS when" option.
        let now = Instant::now();
        if self.window_activity.minimized_check_due(now) {
            self.window_activity
                .set_minimized(gfx.window.is_minimized());
        }
        let afk_mode = self.options.modern.int(Setting::InactivityFpsLimit) == 1;
        let cap = vanilla_inactivity_cap(
            afk_mode,
            self.window_activity.state().hidden,
            now.saturating_duration_since(self.last_input),
        );
        let limit = match &self.frame_stats {
            Some(stats) => stats.fps_limit.or(self.options.fps_limit()),
            None => lower_cap(self.options.fps_limit(), cap),
        };
        match self.limiter.wait_until(now, limit) {
            Some(wake) => event_loop.set_control_flow(ControlFlow::WaitUntil(wake)),
            None => {
                event_loop.set_control_flow(ControlFlow::Poll);
                gfx.window.request_redraw();
            }
        }
    }
}

/// The main hand stack. The selected slot lives in the player only: the inventory's own
/// `held_slot` is the integrated server's and stays 0 on the client.
fn held_stack<'a>(inventory: &'a InventoryState, local: &LocalPlayer) -> &'a Slot {
    inventory.hotbar_item(local.selected_slot())
}

fn hotbar_menu(selected: i16) -> usize {
    36 + selected.clamp(0, 8) as usize
}

/// A pickable entity is living unless it is a vehicle, a hanging entity or a few projectiles.
fn is_living(name: &str) -> bool {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    !(short.ends_with("_boat")
        || short.ends_with("_raft")
        || short.ends_with("minecart")
        || matches!(
            short,
            "end_crystal"
                | "fireball"
                | "glow_item_frame"
                | "item_frame"
                | "leash_knot"
                | "painting"
                | "shulker_bullet"
        ))
}

/// A chest, shulker box, bed or head carried by a block display: the block entity shape with
/// its entity texture, `None` for every other block. The real client draws these as it draws
/// their items: chests face south whatever the state says, and a bed state shows both halves
/// (`1.21.11-shots-displays3/block_entities`).
fn block_entity_sprite(
    jar: &mut VersionJar,
    short_name: &str,
    properties: &[(Box<str>, Box<str>)],
) -> Option<mako_assets::HeldSprite> {
    use mako_render::v774::block_entities::{self, shape_of};
    let property = |key: &str, value: &str| (Box::<str>::from(key), Box::<str>::from(value));
    let shape = if block_entities::is_chest(short_name) {
        shape_of(short_name, &[property("facing", "south")])
    } else if short_name.ends_with("_bed") {
        let mut head = shape_of(short_name, &[property("part", "head")])?;
        let foot = shape_of(short_name, &[property("part", "foot")])?;
        head.quads.extend(foot.quads.into_iter().map(|mut quad| {
            for corner in &mut quad.corners {
                corner[2] -= 16.0;
            }
            quad
        }));
        Some(head)
    } else {
        let mut shape = shape_of(short_name, properties)?;
        // A player head's faces come with its skin; with no profile it wears the default.
        if shape.quads.is_empty()
            && let Some(skull) = block_entities::skull_of(short_name)
        {
            shape.quads = block_entities::player_head_quads(skull, properties);
        }
        Some(shape)
    }?;
    let path = format!("assets/minecraft/textures/{}.png", shape.texture);
    let image = decode_png(&jar.read(&path).ok()?).ok()?;
    held_shape(&shape, &image)
}

/// `shape` as a held model, its texture at the top left of the model's own atlas.
fn held_shape(
    shape: &mako_render::v774::block_entities::Shape,
    image: &mako_assets::Image,
) -> Option<mako_assets::HeldSprite> {
    const SIZE: u32 = mako_assets::HELD_ATLAS;
    if image.width == 0 || image.width > SIZE || image.height > SIZE {
        return None;
    }
    let mut rgba = vec![0; (SIZE * SIZE * 4) as usize];
    let row = image.width as usize * 4;
    for (from, to) in image
        .rgba
        .chunks_exact(row)
        .zip(rgba.chunks_mut(SIZE as usize * 4))
    {
        to[..row].copy_from_slice(from);
    }
    let scale = [
        image.width as f32 / shape.size[0],
        image.height as f32 / shape.size[1],
    ];
    // The order of `block_entities`' directions.
    let normals = [
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, -1.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
    ];
    let quads = shape
        .quads
        .iter()
        .map(|quad| {
            // Held quads run top left, top right, bottom right, bottom left.
            let order = [0, 3, 2, 1];
            mako_assets::HeldQuad {
                corners: order.map(|i| quad.corners[i].map(|v| v / 16.0)),
                uv: order.map(|i| [quad.uvs[i][0] * scale[0], quad.uvs[i][1] * scale[1]]),
                normal: normals[usize::from(quad.direction).min(5)],
                tint: u8::MAX,
            }
        })
        .collect();
    Some(mako_assets::HeldSprite {
        model: mako_assets::HeldModel {
            quads,
            block: true,
            frame_turned: false,
            third_person: Default::default(),
            first_person: Default::default(),
            head: Default::default(),
        },
        special: None,
        atlas: mako_assets::Image {
            width: SIZE,
            height: SIZE,
            rgba,
        },
        first_person_left: None,
        contexts: Box::default(),
    })
}

/// The current and the previous game mode as the Login and Respawn packets give them; -1
/// (255 on the wire) stands for no previous mode.
fn spawn_modes(mode: i8, previous: u8) -> (Option<i8>, Option<i8>) {
    let previous = i8::try_from(previous).ok().filter(|p| (0..=3).contains(p));
    (Some(mode), previous)
}

/// F3+N: the mode to ask for, or `None` without the permission to change it.
fn spectate_request(op_level: i8, mode: i8, previous: Option<i8>) -> Option<i32> {
    if op_level < OPERATOR_LEVEL {
        return None;
    }
    Some(i32::from(if mode == GAME_MODE_SPECTATOR {
        previous.unwrap_or(GAME_MODE_CREATIVE)
    } else {
        GAME_MODE_SPECTATOR
    }))
}

/// A download's size as the real toast writes it: units of 1024, `KB` below one `MB` (run
/// 51050072890, `toast_nolength`: "366.5 KB", "916.2 KB", "1.3 MB").
fn size_text(bytes: u64) -> String {
    const MEGA: u64 = 1024 * 1024;
    if bytes < MEGA {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / MEGA as f64)
    }
}

#[cfg(test)]
mod horizon_tests {
    use super::horizon_height;

    #[test]
    fn a_superflat_world_counts_its_horizon_from_the_floor() {
        assert_eq!(horizon_height(false, -64), 63.0);
        assert_eq!(horizon_height(true, -64), -64.0);
    }
}

#[cfg(test)]
mod spectate_tests {
    use super::spectate_request;

    #[test]
    fn spectating_needs_permission_and_returns_to_the_old_mode() {
        assert_eq!(spectate_request(1, 0, Some(1)), None);
        assert_eq!(spectate_request(2, 2, None), Some(3));
        assert_eq!(spectate_request(2, 3, Some(2)), Some(2));
        assert_eq!(spectate_request(2, 3, None), Some(1));
    }
}

#[cfg(test)]
mod held_slot_tests {
    use super::{
        Dimension, Game, InventoryState, LocalPlayer, Slot, World, held_stack, hotbar_menu,
    };

    fn stack(item_id: i32) -> Slot {
        Slot {
            item_id,
            count: 1,
            ..Slot::empty()
        }
    }

    #[test]
    fn the_held_stack_follows_the_keys_and_the_server() {
        let mut inventory = InventoryState::default();
        for slot in 0..9 {
            inventory.player_slots[hotbar_menu(slot)] = stack(i32::from(slot) + 1);
        }
        let mut local = LocalPlayer::new();
        local.select_slot(4);
        assert_eq!(held_stack(&inventory, &local).item_id, 5);
        local.apply_held_slot(7);
        assert_eq!(held_stack(&inventory, &local).item_id, 8);
    }

    #[test]
    fn the_own_body_holds_the_selected_stack() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.inventory.player_slots[hotbar_menu(3)] = stack(9);
        let mut local = LocalPlayer::new();
        local.apply_held_slot(3);
        let empty = Slot::empty();
        let view = Game::own_view(&local, &world, 0, &empty, false, 0x7f);
        assert_eq!(view.equipment[0].item_id, 9);
    }
}

#[cfg(test)]
mod boss_darkening_tests {
    use super::boss_darkening;

    #[test]
    fn the_boss_darkening_takes_20_ticks_to_come_and_80_to_go() {
        let after = |start, wanted, ticks: u32| {
            (0..ticks).fold(start, |level, _| boss_darkening(level, wanted, 0.05))
        };
        assert!((after(0.0, true, 10) - 0.5).abs() < 1e-5);
        assert!((after(0.0, true, 20) - 1.0).abs() < 1e-5);
        assert_eq!(after(0.0, true, 30), 1.0);
        assert!((after(1.0, false, 40) - 0.5).abs() < 1e-5);
        assert!(after(1.0, false, 80) < 1e-5);
    }
}

#[cfg(test)]
mod join_mouse_tests {
    use super::takes_mouse;

    #[test]
    fn the_mouse_is_taken_after_loading_only_with_focus_and_no_screen() {
        assert!(takes_mouse(true, [false, false]));
        assert!(!takes_mouse(false, [false, false]));
        assert!(!takes_mouse(true, [false, true]));
    }
}

#[cfg(test)]
mod vignette_tests {
    use super::{vignette_drawn, vignette_next};

    #[test]
    fn show_vignette_off_draws_none() {
        assert_eq!(vignette_drawn(true, true, 0.5), Some(0.5));
        assert_eq!(vignette_drawn(true, false, 0.5), None);
        assert_eq!(vignette_drawn(false, true, 0.5), None);
    }

    #[test]
    fn the_vignette_fills_in_the_dark_and_clears_under_the_sky() {
        let mut dark = 0.0;
        let mut lit = 1.0;
        for _ in 0..600 {
            dark = vignette_next(dark, 0, 0.05);
            lit = vignette_next(lit, 15, 0.05);
        }
        assert!(dark > 0.99, "{dark}");
        assert!(lit < 0.01, "{lit}");
        let step = vignette_next(1.0, 15, 0.05);
        assert!((step - 0.99).abs() < 1e-4, "{step}");
    }
}

#[cfg(test)]
mod registry_tests {
    use super::{NAMED, RegistryLookups, fill_from_report};

    /// A real server never names its items: without them no armour is drawn and no book opens.
    #[test]
    fn a_session_without_item_names_gets_them_from_the_report() {
        let path = std::env::temp_dir().join(format!("mako-report-{}.json", std::process::id()));
        let entries = r#"{"entries":{"minecraft:first":{"protocol_id":0},"minecraft:second":{"protocol_id":1}}}"#;
        let report: Vec<String> = NAMED
            .iter()
            .map(|name| format!("\"{name}\":{entries}"))
            .collect();
        std::fs::write(&path, format!("{{{}}}", report.join(","))).unwrap();
        let mut lookups = RegistryLookups::empty();
        lookups.set_names("minecraft:block", &["minecraft:sent".to_string()]);
        fill_from_report(&mut lookups, &path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(lookups.item_name(1), Some("minecraft:second"));
        assert_eq!(lookups.block_name(0), Some("minecraft:sent"));
    }
}

#[cfg(test)]
mod font_tests {
    use super::font_file_comes_from_assets;

    #[test]
    fn font_json_prefers_the_asset_index_over_the_jar_stub() {
        assert!(font_file_comes_from_assets(
            "assets/minecraft/font/include/unifont.json"
        ));
        assert!(font_file_comes_from_assets(
            "assets/minecraft/font/unifont.zip"
        ));
        assert!(!font_file_comes_from_assets(
            "assets/minecraft/textures/font/ascii.png"
        ));
    }
}

#[cfg(test)]
mod block_entity_sprite_tests {
    use mako_render::v774::block_entities::{player_head_quads, shape_of, skull_of};

    #[test]
    fn a_displayed_player_head_has_faces() {
        assert!(shape_of("player_head", &[]).unwrap().quads.is_empty());
        let skull = skull_of("player_head").unwrap();
        assert_eq!(player_head_quads(skull, &[]).len(), 12);
    }
}

#[cfg(test)]
mod celestial_tests {
    use super::*;

    #[test]
    fn the_moon_phases_fill_four_columns_of_two_rows() {
        // Each phase: its number in the left column, 9 in the right one.
        let phases: Vec<_> = (0..8u8)
            .map(|n| mako_assets::Image {
                width: 2,
                height: 2,
                rgba: [[n; 4], [9; 4], [n; 4], [9; 4]].concat(),
            })
            .collect();
        let sheet = phase_sheet(&phases);
        assert_eq!((sheet.width, sheet.height), (8, 4));
        let at = |x: usize, y: usize| sheet.rgba[(y * 8 + x) * 4];
        for n in 0..8 {
            let (x, y) = (n % 4 * 2, n / 4 * 2);
            assert_eq!([at(x, y), at(x + 1, y + 1)], [9, n as u8]);
        }
    }
}
#[test]
fn the_previous_game_mode_comes_from_the_spawn_packets() {
    assert_eq!(spawn_modes(1, 3), (Some(1), Some(3)));
    assert_eq!(spawn_modes(0, 255), (Some(0), None));
    assert_eq!(spawn_modes(2, 9), (Some(2), None));
}

#[cfg(test)]
mod cloud_option_tests {
    use super::*;

    #[test]
    fn the_saved_clouds_option_reaches_the_renderer_settings() {
        let of = |line: &str| {
            let mut options = GameOptions::default();
            options.apply_lines(line);
            let settings = cloud_settings(&options);
            (settings.enabled, settings.fancy)
        };
        assert!(!of("renderClouds:false").0);
        assert_eq!(of("renderClouds:fast"), (true, false));
        assert_eq!(of("renderClouds:true"), (true, true));
    }
}
