pub mod active_theme;
mod catalog;
mod clicks;
mod combo;
mod config;
pub mod control;
mod cooldown;
mod crosshair;
mod features;
mod fly_boost;
mod freelook;
mod game_theme;
mod glint;
mod hit_particles;
pub mod keys;
mod kill_sounds;
mod launcher_theme;
mod menu_blur;
mod motion_blur;
mod nick;
mod old_animations;
mod particle_pool;
mod paths;
pub mod picture_contrast;
pub mod picture_meta;
pub mod shader_options;
pub mod shader_pack;
pub mod shaders;
mod sneak;
mod sprint;
mod stopwatch;
mod theme;
mod waypoints;
mod zoom;

pub use catalog::{
    BUILTIN, COUNTER_ITEMS, Category, FREELOOK_MODES, ModInfo, STYLE_KEYS, SettingDef, SettingKind,
    find,
};
pub use clicks::ClickRate;
pub use combo::Combo;
pub use config::{
    ButtonStyle, ConfigError, DEFAULT_ACCENT, GuiHeight, MAX_CONFIG_BYTES, MenuTheme, ModConfig,
    PEAKSTONE_PREFIX, Placement, SettingValue, WALLPAPERS, Wallpaper, format_color, parse_color,
};
pub use control::{ControlError, ServerPolicy};
pub use cooldown::{Cooldown, Cooldowns, ENDER_PEARL, GOLDEN_APPLE, length as cooldown_length};
pub use crosshair::{CROSSHAIR_GRID, CrosshairPixels};
pub use features::{OTHER_FEATURES, ServerFeature, control_ids, server_features};
pub use fly_boost::multiplier as fly_boost_multiplier;
pub use freelook::FreeLook;
pub use game_theme::GameTheme;
pub use glint::{GlintStyle, VANILLA_TINT, is_shiny_potion, tint as glint_tint};
pub use hit_particles::HitParticles;
pub use keys::{Capture, KeyBind, KeyCapture};
pub use kill_sounds::{KILL_SOUND_EVENTS, KILL_WINDOW, KillTracker, kill_sound_event};
pub use launcher_theme::{
    ArtSide, AssetKind, BackgroundFit, BackgroundKind, FIGURE_OVERHANG, FONT_FAMILIES, HudColors,
    LauncherArt, LauncherBackground, LauncherButton, LauncherEffects, LauncherFigure,
    LauncherGradient, LauncherPalette, LauncherPart, LauncherParticles, LauncherParts,
    LauncherSounds, LauncherTheme, LauncherVariant, LauncherVariants, MAX_ART_SCALE, MAX_BLUR,
    MAX_FIGURE_HEIGHT, MAX_FIGURES, MAX_PAN, MAX_PARTICLE_DENSITY, MAX_PARTICLE_SPEED, MAX_RADIUS,
    MAX_VIGNETTE, MIN_ART_SCALE, MIN_FIGURE_HEIGHT, MIN_PARTICLE_SPEED, ParticleKind, SchemeMode,
};
pub use menu_blur::MenuBlur;
pub use motion_blur::{blend_weight, strength as motion_blur_strength};
pub use nick::{
    DEFAULT_NICK, MAX_NICK_CHARS, ampersand_to_codes, clean_nick_text, codes_to_ampersand,
    name_matches,
};
pub use old_animations::{OldAnimations, block_hit_swing, use_swing_active};
pub use particle_pool::{DEFAULT_DENSITY, DEFAULT_SPEED, Drift, ParticlePool};
pub use paths::{config_dir, config_dir_from, player_file};
pub use shaders::ShaderSettings;
pub use sneak::SneakToggle;
pub use sprint::SprintToggle;
pub use stopwatch::Stopwatch;
pub use theme::{
    MAX_CODE_CHARS, MAX_FILE_BYTES, MAX_THEME_BYTES, THEME_CODE_PREFIX, THEME_FILE_EXTENSION,
    THEME_VERSION, Theme, ThemeBundle, ThemeError,
};
pub use waypoints::{
    MAX_PER_WORLD, MAX_WAYPOINT_NAME, WAYPOINT_COLORS, Waypoint, WaypointError, WaypointStore,
    clean_name as clean_waypoint_name, server_key as waypoint_server_key,
    world_key as waypoint_world_key,
};
pub use zoom::Zoom;

pub const KEYSTROKES: &str = "keystrokes";
pub const CPS: &str = "cps";
pub const FPS: &str = "fps";
pub const PING: &str = "ping";
pub const DIRECTION: &str = "direction";
pub const ARMOR_STATUS: &str = "armor_status";
pub const POTION_STATUS: &str = "potion_status";
pub const COORDINATES: &str = "coordinates";
pub const TOGGLE_SPRINT: &str = "toggle_sprint";
pub const TOGGLE_SNEAK: &str = "toggle_sneak";
pub const FREELOOK: &str = "freelook";
pub const CUSTOM_CROSSHAIR: &str = "custom_crosshair";
pub const ZOOM: &str = "zoom";
pub const ITEM_COUNTER: &str = "item_counter";
pub const PLAYTIME: &str = "playtime";
pub const DAY_COUNTER: &str = "day_counter";
pub const STOPWATCH: &str = "stopwatch";
pub const RECONNECT: &str = "reconnect";
pub const COMBO: &str = "combo_counter";
pub const CLOCK: &str = "clock";
pub const SERVER_ADDRESS: &str = "server_address";
pub const MEMORY: &str = "memory";
pub const HURT_CAM: &str = "hurt_cam";
pub const BLOCK_OUTLINE: &str = "block_outline";
pub const FOV_CHANGER: &str = "fov_changer";
pub const HIT_COLOUR: &str = "hit_colour";
pub const NICK_HIDER: &str = "nick_hider";
pub const NAMETAG: &str = "nametag";
pub const HEALTH_INDICATOR: &str = "health_indicator";
pub const COOLDOWNS: &str = "cooldowns";
pub const GLINT_COLOR: &str = "glint_color";
pub const MOTION_BLUR: &str = "motion_blur";
pub const SHADERS: &str = "shaders";
pub const PARTICLE_CHANGER: &str = "particle_changer";
pub const MENU_BLUR: &str = "menu_blur";
pub const OLD_ANIMATIONS: &str = "old_animations";
pub const SMOOTH_SWAP: &str = "smooth_swap";
pub const WAYPOINTS: &str = "waypoints";
pub const PACK_DISPLAY: &str = "pack_display";
pub const FULLBRIGHT: &str = "fullbright";
pub const FLY_BOOST: &str = "fly_boost";
pub const BLOCK_INFO: &str = "block_info";
pub const TNT_COUNTDOWN: &str = "tnt_countdown";
pub const CHUNK_BORDERS: &str = "chunk_borders";
pub const HITBOX: &str = "hitbox";
pub const ITEMS_2D: &str = "items_2d";
pub const ITEM_PHYSICS: &str = "item_physics";
pub const KILL_SOUNDS: &str = "kill_sounds";
pub const SCROLL_TOOLTIPS: &str = "scroll_tooltips";
pub const ENVIRONMENT: &str = "environment";
pub const CUSTOM_SKY: &str = "custom_sky";
pub const SPEEDOMETER: &str = "speedometer";
pub const SATURATION: &str = "saturation";
pub const COMPASS: &str = "compass";
pub const INVENTORY_HUD: &str = "inventory_hud";
pub const LOW_FIRE: &str = "low_fire";
pub const VIEW_MODEL: &str = "view_model";
pub const LOW_HEALTH: &str = "low_health";
pub const SCOREBOARD: &str = "scoreboard";
pub const CHAT: &str = "chat";
pub const TAB_LIST: &str = "tab_list";
pub const TITLES: &str = "titles";
pub const BOSS_BAR: &str = "boss_bar";
pub const ACTION_BAR: &str = "action_bar";
pub const PAPER_DOLL: &str = "paper_doll";
pub const COSMETICS: &str = "cosmetics";
