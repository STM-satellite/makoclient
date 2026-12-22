use std::f32::consts::{PI, TAU};
use std::sync::Arc;
use std::time::Instant;

use mako_import::HintState;
use mako_inventory::text_edit::{Clipboard, EditKey, TextEdit};
use mako_mods::{
    BUILTIN, ButtonStyle, CROSSHAIR_GRID, CUSTOM_CROSSHAIR, Capture, Category, CrosshairPixels,
    KeyBind, KeyCapture, MAX_NICK_CHARS, MenuTheme, ModInfo, NICK_HIDER, Placement, STYLE_KEYS,
    SettingKind, SettingValue, Wallpaper, codes_to_ampersand,
};
use mako_render::custom_sky::SkyPreview;
use mako_render::{Color, Renderer, Ui, Weight, rgb, rgba};
use winit::event::{MouseButton, MouseScrollDelta};
use winit::keyboard::KeyCode;

use crate::brand;
use crate::cosmetics::{CapeChoice, Claim};
use crate::crosshair::Crosshair;
use crate::game_options::{GameOptions, PerformancePreset, Slider};
use crate::hud_mods::{self, HudFrame};
use crate::importer::{self, Importer, Status};
use crate::keybinds::{RESERVED_CODE, bind_label, code_label};
use crate::menu_theme::Palette;
use crate::mod_preview::{self, FloatHat, HealthPreview, LockerPreview};
use crate::mods::Mods;
use crate::peakstone_mods::{self, Area};
use crate::smooth_scroll::{SmoothScroll, wheel_lines};
use crate::widgets::{Field, Rect};

mod input;
mod locker;
mod peakstone;
mod profiles;
mod shop;
pub use profiles::ClipboardRequest;
mod pack_options;
mod settings_search;
mod shaders;
mod theme_share;
pub(crate) use shaders::shader_packs_dir;
use theme_share::ThemeHit;
pub(crate) use theme_share::themes_dir;

pub use peakstone::PeakstoneAction;

const MENU_HEIGHT: f32 = 405.0;
const TEXT: u32 = 0xffffff;
const PRESS_A_KEY: &str = "Press a key...";
const DANGER: u32 = 0xe5484d;
const MAX_SEARCH_CHARS: usize = 32;
const CARD_H: f32 = 98.0;
const CARD_MIN_W: f32 = 110.0;
const RAIL_W: f32 = 36.0;
const DRAWER_W: f32 = 122.0;
const DRAWER_SECONDS: f32 = 0.16;
const HEADER_H: f32 = 44.0;
const TAB_H: f32 = 28.0;
const TAB_PAD: f32 = 12.0;
const TAB_SECONDS: f32 = 0.18;
const HELP_DELAY: f32 = 0.35;
const HELP_W: f32 = 176.0;
const HELP_TEXT: f32 = 5.4;
const INFO_R: f32 = 3.4;
const SIDE_ROW_H: f32 = 26.0;
const SEARCH_H: f32 = 24.0;
const GEAR_BUTTON: f32 = 18.0;
const HUB_BUTTON: f32 = 24.0;
const HUB_MODS_W: f32 = 88.0;
const SWITCH_W: f32 = 22.0;
const SWITCH_H: f32 = 11.0;
const SLIDER_W: f32 = 84.0;
const SLIDER_H: f32 = 12.0;
const PAD: f32 = 14.0;
const LINE_STEP: f32 = 36.0;
const BRAND_SIZE: f32 = 9.0;
const RAIL_BRAND: f32 = 9.5;
const EDITOR_BRAND: f32 = 30.0;
const HUB_WHILE_DRAGGING: f32 = 0.4;
const HUB_FADE_SECONDS: f32 = 0.16;
const SNAP_GAP: f32 = 2.0;
const CARD_RADIUS: f32 = 6.0;
const CARD_FOCUS: isize = 3;
const GAP: f32 = 10.0;
/// Store tiles: the cape, its name and whether you have it. Click one to open its side panel.
const STORE_CLAIM_W: f32 = 240.0;
const STORE_BUTTON_H: f32 = 17.0;
const STORE_CLAIM_H: f32 = 12.0;
const CLAIM_ERROR: u32 = 0xf0_7a_7a;
const HANDLE: f32 = 4.0;
const SHOP_BACK: u32 = 0x101114;
const PANEL_RADIUS: f32 = 10.0;
const LOCKER_MARGIN: f32 = 14.0;
const ROW_H: f32 = 26.0;
const ROW_GAP: f32 = 6.0;
const SECTION_H: f32 = 20.0;
const EDITOR_GEAR: f32 = 7.5;
const PICKER_W: f32 = 128.0;
const ACCENTS: [u32; 8] = [
    mako_mods::DEFAULT_ACCENT,
    0x3b82f6,
    0x14b8a6,
    0x22c55e,
    0xf59e0b,
    0xef4444,
    0xa78bfa,
    0xe5e7eb,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreView {
    Home,
    Explore,
    Collections,
    Collection(usize),
    Creators,
    Creator(usize),
    Detail(usize),
    Coins,
}

/// Where typed text goes on the Store page. A code can be typed or pasted without clicking its field first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StoreField {
    Idle,
    Code,
    Search,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Mods,
    Settings,
    Mod(usize),
    HudEditor,
    Store,
    Locker,
    Peakstone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColorTarget {
    Accent,
    Mod(usize, usize),
}

impl ColorTarget {
    fn alpha(self) -> bool {
        match self {
            Self::Accent => false,
            Self::Mod(i, slot) => matches!(
                BUILTIN[i].settings[slot].kind,
                SettingKind::Color { alpha: true, .. }
            ),
        }
    }

    fn get(self, mods: &Mods) -> u32 {
        match self {
            Self::Accent => (mods.config.accent & 0xff_ffff) << 8 | 0xff,
            Self::Mod(i, slot) => {
                let info = &BUILTIN[i];
                mods.config.color(info.id, info.settings[slot].key)
            }
        }
    }

    fn set(self, rgba: u32, mods: &mut Mods) {
        match self {
            Self::Accent => mods.config.accent = rgba >> 8,
            Self::Mod(i, slot) => {
                let info = &BUILTIN[i];
                mods.config
                    .set_value(info.id, info.settings[slot].key, SettingValue::Color(rgba));
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SliderTarget {
    PanelOpacity,
    Game(Slider),
    Range(usize, usize),
    /// The option at this place in the shader pack's list.
    PackOption(usize),
    Scale(usize),
    Hue,
    Saturation,
    Brightness,
    Alpha,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Picker {
    target: ColorTarget,
    anchor: Rect,
    hsv: [f32; 3],
    alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Item {
    Section(&'static str),
    Setting(usize),
    Scale,
    NickText,
    ShaderPack,
    ShaderOptions,
    ShaderStatus,
}

fn rgb_to_hsv(rgb: u32) -> [f32; 3] {
    let [r, g, b, _] = mako_render::rgb(rgb);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let hue = if delta <= 0.0 {
        0.0
    } else if max == r {
        ((g - b) / delta).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / delta + 2.0) / 6.0
    } else {
        ((r - g) / delta + 4.0) / 6.0
    };
    let saturation = if max <= 0.0 { 0.0 } else { delta / max };
    [hue, saturation, max]
}

fn hsv_to_rgb([h, s, v]: [f32; 3]) -> u32 {
    let h = h.rem_euclid(1.0) * 6.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let byte = |value: f32| ((value + m).clamp(0.0, 1.0) * 255.0).round() as u32;
    byte(r) << 16 | byte(g) << 8 | byte(b)
}

fn rgba_color(rgba: u32) -> Color {
    mako_render::rgba(rgba >> 8, (rgba & 0xff) as f32 / 255.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Favorites,
    Enabled,
    Category(Category),
    Server,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Glyph {
    All,
    Heart,
    Check,
    Hud,
    Eye,
    Server,
    Sliders,
    Gauge,
    Chat,
    Shield,
    Gear,
    Import,
    Locker,
    Cart,
    Peak,
    Person,
    People,
    Palette,
    Power,
}

const FILTERS: [(Filter, &str, Glyph); 6] = [
    (Filter::All, "All", Glyph::All),
    (Filter::Favorites, "Favorites", Glyph::Heart),
    (Filter::Enabled, "Enabled", Glyph::Check),
    (Filter::Category(Category::PvpHud), "HUD", Glyph::Hud),
    (Filter::Category(Category::Visual), "Visual", Glyph::Eye),
    (Filter::Server, "Server", Glyph::Server),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    General,
    Performance,
    Hud,
    Import,
    Chat,
    Privacy,
    Developer,
}

const SECTIONS: [(Section, &str, &str, Glyph); 7] = [
    (
        Section::General,
        "General",
        "How the Mako menus look",
        Glyph::Sliders,
    ),
    (
        Section::Performance,
        "Performance",
        "Mako's own speed options",
        Glyph::Gauge,
    ),
    (
        Section::Hud,
        "HUD",
        "Your name tag, the HUD editor and the layout",
        Glyph::Hud,
    ),
    (
        Section::Import,
        "Import",
        "Settings from another client",
        Glyph::Import,
    ),
    (Section::Chat, "Chat", "How the chat looks", Glyph::Chat),
    (
        Section::Privacy,
        "Privacy",
        "Links and debug information",
        Glyph::Shield,
    ),
    (
        Section::Developer,
        "Developer",
        "Tools for finding bugs",
        Glyph::Gear,
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flag {
    ChatColors,
    ChatLinks,
    ChatLinksPrompt,
    ReducedDebug,
    RecordPackets,
    OwnNameTag,
    Vsync,
    LowLatency,
    EntityShadows,
    AnimatedTextures,
}

impl Flag {
    fn get(self, options: &GameOptions) -> bool {
        match self {
            Self::RecordPackets => options.record_packets,
            Self::OwnNameTag => options.own_name_tag,
            Self::ChatColors => options.chat_colors,
            Self::ChatLinks => options.chat_links,
            Self::ChatLinksPrompt => options.chat_links_prompt,
            Self::ReducedDebug => options.reduced_debug_info,
            Self::Vsync => options.vsync,
            Self::LowLatency => options.low_latency,
            Self::EntityShadows => options.entity_shadows,
            Self::AnimatedTextures => options.animated_textures,
        }
    }

    fn flip(self, options: &mut GameOptions) {
        let value = match self {
            Self::RecordPackets => &mut options.record_packets,
            Self::OwnNameTag => &mut options.own_name_tag,
            Self::ChatColors => &mut options.chat_colors,
            Self::ChatLinks => &mut options.chat_links,
            Self::ChatLinksPrompt => &mut options.chat_links_prompt,
            Self::ReducedDebug => &mut options.reduced_debug_info,
            Self::Vsync => &mut options.vsync,
            Self::LowLatency => &mut options.low_latency,
            Self::EntityShadows => &mut options.entity_shadows,
            Self::AnimatedTextures => &mut options.animated_textures,
        };
        *value = !*value;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cycle {
    FarDistance,
    ExactDistance,
    FarDetail,
    ChatVisibility,
    Graphics,
    SmoothLighting,
    Clouds,
    Particles,
    EntityDistance,
    MeshThreads,
    InactivityFps,
}

impl Cycle {
    fn next(self, options: &mut GameOptions) {
        match self {
            Self::FarDistance => options.cycle_far_distance(),
            Self::ExactDistance => options.cycle_exact_distance(),
            Self::FarDetail => options.cycle_far_detail(),
            Self::ChatVisibility => options.cycle_chat_visibility(),
            Self::Graphics => options.cycle_graphics(),
            Self::SmoothLighting => options.cycle_smooth_lighting(),
            Self::Clouds => options.cycle_clouds(),
            Self::Particles => options.cycle_particles(),
            Self::EntityDistance => options.cycle_entity_distance(),
            Self::MeshThreads => options.cycle_mesh_threads(),
            Self::InactivityFps => options.cycle_inactivity_fps(),
        }
    }

    fn previous(self, options: &mut GameOptions) {
        let start = options.clone();
        let mut previous = options.clone();
        for _ in 0..16 {
            self.next(options);
            if *options == start {
                *options = previous;
                return;
            }
            previous = options.clone();
        }
    }

    fn value(self, options: &GameOptions) -> String {
        let label = match self {
            Self::FarDistance => options.far_distance_label(),
            Self::ExactDistance => options.exact_distance_label(),
            Self::FarDetail => options.far_detail_label(),
            Self::ChatVisibility => options.chat_visibility_label(),
            Self::Graphics => options.graphics_label(),
            Self::SmoothLighting => options.smooth_lighting_label(),
            Self::Clouds => options.clouds_label(),
            Self::Particles => options.particles_label(),
            Self::EntityDistance => options.entity_distance_label(),
            Self::MeshThreads => options.mesh_threads_label(),
            Self::InactivityFps => options.inactivity_fps_label(),
        };
        label_value(label)
    }
}

fn label_value(label: String) -> String {
    match label.split_once(": ") {
        Some((_, value)) => value.to_string(),
        None => label,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Row {
    LauncherTheme,
    Theme,
    Wallpaper,
    Accent,
    PanelOpacity,
    ButtonStyle,
    Blur,
    Guides,
    Snap,
    ResetLayout,
    ThemeCode,
    ThemeFile,
    ThemeEntry(usize),
    Preset,
    Slider(Slider),
    Flag(Flag),
    Cycle(Cycle),
}

impl Row {
    fn help(self) -> &'static str {
        match self {
            Self::LauncherTheme => {
                "Shows the theme picked or made in the launcher's Theme Studio here too: its picture, figure, logo and colors. Edit theme opens the Theme Studio. Picking a built-in theme turns it off."
            }
            Self::Theme => "Picks the picture behind the Mako menus and the title screen.",
            Self::Wallpaper => {
                "Shows the theme picture, the spinning title panorama or no picture."
            }
            Self::Accent => "The color of switches, sliders and highlights in the Mako menus.",
            Self::PanelOpacity => "How dark the menu window is. Lower shows more of the picture.",
            Self::ButtonStyle => {
                "Vanilla draws the title screen buttons like Minecraft. Modern draws rounded dark buttons."
            }
            Self::Blur => "Softens the game behind open menus so the text is easier to read.",
            Self::Guides => "Shows lines while you drag a HUD mod, to line it up.",
            Self::Snap => "HUD mods jump to the screen center, the edges and other mods.",
            Self::ResetLayout => "Moves every HUD mod back to where it started.",
            Self::ThemeCode => {
                "Copy turns your menu look, HUD places and crosshair into a short text to share in chat. Paste applies a code from a friend. Themes change looks only."
            }
            Self::ThemeFile => {
                "Export saves a .makotheme file in the themes folder. Folder opens it. Put a friend's file there to see it below."
            }
            Self::ThemeEntry(_) => {
                "Applies this theme file. It changes colors, wallpaper, HUD places and crosshair only."
            }
            Self::Preset => {
                "Sets many speed options at once. Max FPS is for weak laptops. Changing any option after that shows Custom."
            }
            Self::Slider(slider) => match slider {
                Slider::Fov => "How much of the world you see. 70 is normal.",
                Slider::Gamma => "Makes dark places lighter. It does not change the sky.",
                Slider::RenderDistance => "How many chunks are drawn. Lower gives more frames.",
                Slider::MaxFps => {
                    "Frame limit when VSync is off. Unlimited draws as fast as it can."
                }
                Slider::Mipmap => "Smooths far textures. 0 keeps them sharp.",
                Slider::Sensitivity => "How far the camera turns when you move the mouse.",
                Slider::ChatOpacity => "How strong the chat text and its background are.",
                Slider::ChatScale => "Size of the chat text.",
                Slider::ChatWidth => "How wide the chat box is.",
                Slider::ChatHeightFocused => "How many lines show while you type.",
                Slider::ChatHeightUnfocused => "How many lines show while you play.",
            },
            Self::Flag(flag) => match flag {
                Flag::ChatColors => "Shows the colors that servers use in chat.",
                Flag::ChatLinks => "Lets you click web links in chat.",
                Flag::ChatLinksPrompt => "Asks before a clicked link opens in your browser.",
                Flag::ReducedDebug => "Hides your position and other details on the F3 screen.",
                Flag::RecordPackets => {
                    "Saves what the server sends to a file, starting now. For bug reports."
                }
                Flag::OwnNameTag => {
                    "Shows your own name tag above your head in third person. Only you see it."
                }
                Flag::Vsync => {
                    "Matches the frame rate to your screen. Stops tearing but can add delay."
                }
                Flag::LowLatency => {
                    "Keeps fewer frames waiting so your clicks show sooner. Can lower FPS a little."
                }
                Flag::EntityShadows => {
                    "Draws the dark spots under mobs and players. Off saves GPU time."
                }
                Flag::AnimatedTextures => {
                    "Moves water, lava and portals. Off freezes them and saves some GPU time. Fire always moves."
                }
            },
            Self::Cycle(cycle) => match cycle {
                Cycle::FarDistance => "Draws simple land past the normal render distance.",
                Cycle::ExactDistance => {
                    "With far terrain in singleplayer: how many chunks keep full detail."
                }
                Cycle::FarDetail => {
                    "Low keeps block-shaped far terrain only just past the exact chunks. Faster on laptops."
                }
                Cycle::ChatVisibility => "Shows all chat, only commands, or nothing.",
                Cycle::Graphics => {
                    "Fast draws simpler leaves, grass and clouds. It gives more frames."
                }
                Cycle::SmoothLighting => "Blends the light between blocks. OFF is the fastest.",
                Cycle::Clouds => "Fancy has thick clouds, Fast has flat ones. OFF draws none.",
                Cycle::Particles => {
                    "How many particles show. Minimal keeps frames steady in big fights."
                }
                Cycle::EntityDistance => {
                    "Hides mobs and items that are farther than this. Players are always shown."
                }
                Cycle::MeshThreads => {
                    "How many threads build chunks. Fewer leaves CPU for the game. Auto picks for you."
                }
                Cycle::InactivityFps => {
                    "Slows the game to 30 FPS when the window is not in focus. Saves CPU and battery."
                }
            },
        }
    }

    fn text(self) -> (&'static str, &'static str) {
        match self {
            Self::LauncherTheme => ("Launcher theme", "The theme from the launcher"),
            Self::Theme => ("Theme", "Picks the menu picture"),
            Self::Wallpaper => ("Wallpaper", "Blurred picture, or the title panorama"),
            Self::Accent => ("Accent color", "Color of switches and highlights"),
            Self::PanelOpacity => ("Panel opacity", "0 % shows only the picture"),
            Self::ButtonStyle => ("Button style", "Title screen buttons"),
            Self::Blur => ("Blur behind menus", "Blur the game while a menu is open"),
            Self::Guides => ("Alignment guides", "Lines while you drag a HUD mod"),
            Self::Snap => ("Snap while dragging", "Snap to the screen and other mods"),
            Self::ResetLayout => ("Reset HUD layout", "Every HUD mod back to its place"),
            Self::ThemeCode => ("Share code", "Copy your look as text, or paste one"),
            Self::ThemeFile => ("Theme file", "Save your look as a file, or open the folder"),
            Self::ThemeEntry(_) => ("Theme file", "Saved in the themes folder"),
            Self::Preset => ("Preset", ""),
            Self::Slider(slider) => match slider {
                Slider::Fov => ("Field of view", "How wide the camera sees"),
                Slider::Gamma => ("Brightness", "Lighter dark areas"),
                Slider::RenderDistance => ("Render distance", "Chunks drawn around you"),
                Slider::MaxFps => ("Max framerate", "Frame limit when VSync is off"),
                Slider::Mipmap => ("Mipmap levels", "Smoother far textures"),
                Slider::Sensitivity => ("Mouse sensitivity", "How fast the camera turns"),
                Slider::ChatOpacity => ("Chat opacity", "Text and background strength"),
                Slider::ChatScale => ("Chat scale", "Size of the chat text"),
                Slider::ChatWidth => ("Chat width", "Width of the chat box"),
                Slider::ChatHeightFocused => ("Height while open", "Chat height while typing"),
                Slider::ChatHeightUnfocused => ("Height while closed", "Chat height in game"),
            },
            Self::Flag(flag) => match flag {
                Flag::ChatColors => ("Chat colors", "Show colored chat text"),
                Flag::ChatLinks => ("Web links", "Links in chat can be clicked"),
                Flag::ChatLinksPrompt => ("Ask before links", "Confirm before a link opens"),
                Flag::ReducedDebug => ("Reduced debug info", "Shorter F3 screen"),
                Flag::RecordPackets => ("Record server packets", "Saves what the server sends"),
                Flag::OwnNameTag => ("Show own nametag", "Your name above you in third person"),
                Flag::Vsync => ("VSync", "Match the screen refresh rate"),
                Flag::LowLatency => ("Low latency mode", "Show clicks sooner"),
                Flag::EntityShadows => ("Entity shadows", "Dark spots under mobs and players"),
                Flag::AnimatedTextures => (
                    "Animated textures",
                    "Moving water and lava, fire always moves",
                ),
            },
            Self::Cycle(cycle) => match cycle {
                Cycle::FarDistance => ("Far distance", "Low-detail land past the chunks"),
                Cycle::ExactDistance => ("Exact distance", "Full-detail chunks with far terrain"),
                Cycle::FarDetail => ("Far detail", "Shape detail of the far terrain"),
                Cycle::ChatVisibility => ("Chat", "Which messages are shown"),
                Cycle::Graphics => ("Graphics", "Fast or fancy leaves and grass"),
                Cycle::SmoothLighting => ("Smooth lighting", "Soft light between blocks"),
                Cycle::Clouds => ("Clouds", "Fancy, fast or off"),
                Cycle::Particles => ("Particles", "How many particles are drawn"),
                Cycle::EntityDistance => ("Entity distance", "How far mobs and items are drawn"),
                Cycle::MeshThreads => ("Chunk builder threads", "CPU threads that build chunks"),
                Cycle::InactivityFps => ("Inactivity FPS", "Slow the game when out of focus"),
            },
        }
    }
}

const GENERAL_ROWS: [Row; 6] = [
    Row::Theme,
    Row::Wallpaper,
    Row::Accent,
    Row::PanelOpacity,
    Row::ButtonStyle,
    Row::Blur,
];
const APPEARANCE_ROWS: usize = 5;

fn section_rows(section: Section) -> &'static [Row] {
    match section {
        Section::General => &GENERAL_ROWS,
        Section::Performance => &[
            Row::Preset,
            Row::Slider(Slider::RenderDistance),
            Row::Slider(Slider::MaxFps),
            Row::Flag(Flag::Vsync),
            Row::Flag(Flag::LowLatency),
            Row::Cycle(Cycle::Graphics),
            Row::Cycle(Cycle::SmoothLighting),
            Row::Cycle(Cycle::Clouds),
            Row::Cycle(Cycle::Particles),
            Row::Slider(Slider::Mipmap),
            Row::Flag(Flag::EntityShadows),
            Row::Flag(Flag::AnimatedTextures),
            Row::Cycle(Cycle::EntityDistance),
            Row::Cycle(Cycle::MeshThreads),
            Row::Cycle(Cycle::InactivityFps),
            Row::Cycle(Cycle::FarDistance),
            Row::Cycle(Cycle::ExactDistance),
            Row::Cycle(Cycle::FarDetail),
        ],
        Section::Import => &[],
        Section::Chat => &[
            Row::Cycle(Cycle::ChatVisibility),
            Row::Flag(Flag::ChatColors),
            Row::Slider(Slider::ChatOpacity),
            Row::Slider(Slider::ChatScale),
            Row::Slider(Slider::ChatWidth),
            Row::Slider(Slider::ChatHeightFocused),
            Row::Slider(Slider::ChatHeightUnfocused),
        ],
        Section::Hud => &[
            Row::Flag(Flag::OwnNameTag),
            Row::Guides,
            Row::Snap,
            Row::ResetLayout,
        ],
        Section::Privacy => &[
            Row::Flag(Flag::ChatLinks),
            Row::Flag(Flag::ChatLinksPrompt),
            Row::Flag(Flag::ReducedDebug),
        ],
        Section::Developer => &[Row::Flag(Flag::RecordPackets)],
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Hit {
    Backdrop,
    Close,
    TabMods,
    TabSettings,
    TabPeakstone,
    TabStore,
    StoreSection,
    PeakstoneReload,
    PeakstoneFolder,
    PeakstoneToggle(usize),
    PeakstoneRemove(usize),
    PeakstoneInstall(usize),
    PeakstoneBind(usize, usize),
    Theme(MenuTheme),
    WallpaperMode(Wallpaper),
    LauncherTheme(bool),
    EditTheme,
    ButtonStyle(ButtonStyle),
    Preset(ColorTarget, usize),
    Swatch(ColorTarget),
    Slider(SliderTarget),
    KeyChip(usize, usize),
    Picker,
    EditHud,
    Filter(usize),
    Search,
    SearchClear,
    SearchResult(settings_search::Target),
    Toggle(usize),
    Gear(usize),
    Favorite(usize),
    Card(usize),
    Back,
    Setting(usize, usize, i8),
    ResetMod(usize),
    ResetLayout,
    PerfPreset(PerformancePreset),
    EditorMods,
    Shop,
    Locker,
    TabLocker,
    LockerStage,
    LockerTab(usize),
    Hat(usize),
    CapeButton(CapeChoice),
    Cape(CapeChoice),
    StoreEquip(usize),
    StoreCard(usize),
    StoreTab(usize),
    StoreCoins,
    StoreBack,
    StoreSlide(usize),
    StoreChip(usize),
    StoreCategory(usize),
    StoreCreator(usize),
    StoreCollection(usize),
    StoreLink(usize, usize),
    StoreJoin,
    StoreSearch,
    StoreSearchClear,
    StoreSort,
    StoreBuy(usize),
    StoreBuyCancel,
    StoreAll,
    FilterChip(usize),
    PreviewZoom(i8),
    PreviewReset,
    ClaimField,
    ClaimSend,
    Redeem,
    EditorBlur,
    EditorGuides,
    EditorSnap,
    ClearCrosshair,
    ResetCrosshair,
    UseCrosshairShape,
    CrosshairTab(bool),
    NickField,
    Profile(profiles::ProfileHit),
    ThemeShare(theme_share::ThemeHit),
    /// A row of the list; the first is for no pack.
    ShaderPack(usize),
    ShaderList,
    ShaderReload,
    Pack(pack_options::PackHit),
    Flag(Flag),
    Cycle(Cycle, i8),
    Section(usize),
    SidebarPin,
    Drawer,
    Help(Help),
    ImportQuick(usize),
    ImportChoose(usize),
    ImportItem(usize),
    ImportGroup(usize),
    ImportApply,
    ImportBack,
    ImportUndo(usize),
    ImportUndoLast,
    ImportHud,
    ImportUnchanged,
    ImportUnmapped,
    ImportRescan,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Help {
    Mod(usize),
    Section(usize),
    Setting(usize, usize),
    Row(Row),
    Pack(pack_options::PackHelp),
}

fn help_target(hit: Hit) -> Option<Help> {
    match hit {
        Hit::Card(i) | Hit::Toggle(i) | Hit::Gear(i) | Hit::Favorite(i) if i != usize::MAX => {
            Some(Help::Mod(i))
        }
        Hit::Help(help) => Some(help),
        Hit::Setting(i, slot, _)
        | Hit::KeyChip(i, slot)
        | Hit::Slider(SliderTarget::Range(i, slot))
        | Hit::Swatch(ColorTarget::Mod(i, slot)) => Some(Help::Setting(i, slot)),
        Hit::Pack(hit) => hit.help().map(Help::Pack),
        Hit::Slider(SliderTarget::PackOption(option)) => {
            Some(Help::Pack(pack_options::PackHelp::Option(option)))
        }
        Hit::Flag(flag) => Some(Help::Row(Row::Flag(flag))),
        Hit::Cycle(cycle, _) => Some(Help::Row(Row::Cycle(cycle))),
        Hit::Slider(SliderTarget::Game(slider)) => Some(Help::Row(Row::Slider(slider))),
        Hit::Slider(SliderTarget::PanelOpacity) => Some(Help::Row(Row::PanelOpacity)),
        Hit::Theme(_) => Some(Help::Row(Row::Theme)),
        Hit::LauncherTheme(_) | Hit::EditTheme => Some(Help::Row(Row::LauncherTheme)),
        Hit::WallpaperMode(_) => Some(Help::Row(Row::Wallpaper)),
        Hit::ButtonStyle(_) => Some(Help::Row(Row::ButtonStyle)),
        Hit::Preset(ColorTarget::Accent, _) | Hit::Swatch(ColorTarget::Accent) => {
            Some(Help::Row(Row::Accent))
        }
        Hit::EditorBlur => Some(Help::Row(Row::Blur)),
        Hit::EditorGuides => Some(Help::Row(Row::Guides)),
        Hit::EditorSnap => Some(Help::Row(Row::Snap)),
        Hit::ResetLayout => Some(Help::Row(Row::ResetLayout)),
        Hit::PerfPreset(_) => Some(Help::Row(Row::Preset)),
        Hit::ThemeShare(action) => Some(Help::Row(match action {
            theme_share::ThemeHit::Copy | theme_share::ThemeHit::Paste => Row::ThemeCode,
            theme_share::ThemeHit::Export | theme_share::ThemeHit::Folder => Row::ThemeFile,
            theme_share::ThemeHit::Apply(n) => Row::ThemeEntry(n),
        })),
        _ => None,
    }
}

fn place_beside(anchor: Rect, (w, h): (f32, f32), bounds: Rect) -> Rect {
    let gap = 6.0;
    let right = anchor.x + anchor.w + gap;
    let left = anchor.x - gap - w;
    let (x, y) = if right + w <= bounds.x + bounds.w {
        (right, anchor.y)
    } else if left >= bounds.x {
        (left, anchor.y)
    } else if anchor.y + anchor.h + gap + h <= bounds.y + bounds.h {
        (anchor.x + 8.0, anchor.y + anchor.h + gap)
    } else {
        (anchor.x + 8.0, anchor.y - gap - h)
    };
    Rect::new(
        x.clamp(bounds.x, (bounds.x + bounds.w - w).max(bounds.x)),
        y.clamp(bounds.y, (bounds.y + bounds.h - h).max(bounds.y)),
        w,
        h,
    )
}

fn split_line<'a>(ui: &mut Ui, text: &'a str, size: f32, max: f32) -> (&'a str, &'a str) {
    let text = text.trim_start();
    let mut end = 0;
    for (at, _) in text.match_indices(' ').chain([(text.len(), "")]) {
        if end > 0 && ui.text_width(&text[..at], size, Weight::Regular) > max {
            break;
        }
        end = at;
        if at == text.len() {
            break;
        }
    }
    (&text[..end], &text[end..])
}

impl Hit {
    fn pressable(self) -> bool {
        self.focusable()
            || matches!(self, Self::Filter(_) | Self::Close | Self::SidebarPin)
            || matches!(self, Self::Card(index) if index < BUILTIN.len())
    }

    fn focusable(self) -> bool {
        matches!(
            self,
            Self::Toggle(_)
                | Self::Gear(_)
                | Self::Favorite(_)
                | Self::StoreEquip(_)
                | Self::StoreCard(_)
                | Self::StoreTab(_)
                | Self::StoreCoins
                | Self::StoreBack
                | Self::StoreSlide(_)
                | Self::StoreChip(_)
                | Self::StoreCategory(_)
                | Self::StoreCreator(_)
                | Self::StoreCollection(_)
                | Self::StoreLink(..)
                | Self::StoreJoin
                | Self::StoreSearchClear
                | Self::StoreSort
                | Self::StoreBuy(_)
                | Self::StoreBuyCancel
                | Self::StoreAll
                | Self::PreviewZoom(_)
                | Self::PreviewReset
                | Self::ClaimSend
                | Self::Redeem
                | Self::LockerTab(_)
                | Self::Hat(_)
                | Self::CapeButton(_)
                | Self::Cape(_)
                | Self::EditHud
                | Self::WallpaperMode(_)
                | Self::ButtonStyle(_)
                | Self::Preset(..)
                | Self::Swatch(_)
                | Self::KeyChip(..)
                | Self::Back
                | Self::Setting(..)
                | Self::ResetMod(_)
                | Self::ResetLayout
                | Self::PerfPreset(_)
                | Self::EditorMods
                | Self::EditorBlur
                | Self::EditorGuides
                | Self::Theme(_)
                | Self::EditorSnap
                | Self::ClearCrosshair
                | Self::ResetCrosshair
                | Self::UseCrosshairShape
                | Self::CrosshairTab(_)
                | Self::NickField
                | Self::ThemeShare(_)
                | Self::ShaderPack(_)
                | Self::ShaderReload
                | Self::Pack(_)
                | Self::Flag(_)
                | Self::Cycle(..)
                | Self::Section(_)
                | Self::SearchClear
                | Self::SearchResult(_)
                | Self::ImportQuick(_)
                | Self::ImportChoose(_)
                | Self::ImportItem(_)
                | Self::ImportGroup(_)
                | Self::ImportApply
                | Self::ImportBack
                | Self::ImportUndo(_)
                | Self::ImportUndoLast
                | Self::ImportHud
                | Self::ImportUnchanged
                | Self::ImportUnmapped
                | Self::ImportRescan
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
    pub gui_scale: u32,
}

impl Viewport {
    pub fn new(width: u32, height: u32, gui_scale: f32) -> Self {
        Self {
            width,
            height,
            gui_scale: gui_scale.max(1.0) as u32,
        }
    }

    pub fn menu_scale(self) -> f32 {
        (self.height as f32 / MENU_HEIGHT).max(1.0)
    }

    fn gui(self) -> f32 {
        self.gui_scale.max(1) as f32
    }

    fn gui_size(self) -> (f32, f32) {
        (
            self.width as f32 / self.gui(),
            self.height as f32 / self.gui(),
        )
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub click: bool,
    pub closed: bool,
    pub save_settings: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    const ALL: [Self; 4] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    fn left(self) -> bool {
        matches!(self, Self::TopLeft | Self::BottomLeft)
    }

    fn top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopRight)
    }

    fn point(self, rect: Rect) -> (f32, f32) {
        let x = if self.left() {
            rect.x - 1.0
        } else {
            rect.x + rect.w + 1.0
        };
        let y = if self.top() {
            rect.y - 1.0
        } else {
            rect.y + rect.h + 1.0
        };
        (x, y)
    }

    fn handle(self, rect: Rect) -> Rect {
        let (x, y) = self.point(rect);
        Rect::new(x - HANDLE / 2.0, y - HANDLE / 2.0, HANDLE, HANDLE)
    }

    fn opposite(self, rect: Rect) -> (f32, f32) {
        let x = if self.left() { rect.x + rect.w } else { rect.x };
        let y = if self.top() { rect.y + rect.h } else { rect.y };
        (x, y)
    }
}

#[derive(Debug, Clone, Copy)]
enum DragKind {
    Move {
        grab: (f32, f32),
    },
    Resize {
        corner: Corner,
        anchor: (f32, f32),
        unit: (f32, f32),
    },
}

#[derive(Debug, Clone, Copy)]
struct Drag {
    id: &'static str,
    kind: DragKind,
    guides: (Option<f32>, Option<f32>),
    before: Option<Placement>,
}

const UNDO_STEPS: usize = 64;

fn scale_bounds(_base: f32) -> (f32, f32) {
    (Placement::MIN_SCALE, Placement::MAX_SCALE)
}

fn snap_to_others(
    origin: f32,
    extent: f32,
    others: impl Iterator<Item = (f32, f32)>,
    radius: f32,
) -> Option<(f32, f32)> {
    let mut best: Option<(f32, f32, f32)> = None;
    for (start, size) in others {
        let end = start + size;
        let candidates = [
            (start, start),
            (end - extent, end),
            (start + (size - extent) / 2.0, start + size / 2.0),
            (end + SNAP_GAP, end),
            (start - SNAP_GAP - extent, start),
        ];
        for (position, guide) in candidates {
            let distance = (origin - position).abs();
            if distance <= radius && best.is_none_or(|(.., d)| distance < d) {
                best = Some((position, guide, distance));
            }
        }
    }
    best.map(|(position, guide, _)| (position, guide))
}

struct Stroke {
    button: MouseButton,
    previous: Option<(usize, usize)>,
}

fn snap_axis(origin: f32, extent: f32, screen: f32, radius: f32) -> Option<(f32, f32)> {
    let margin = hud_mods::MARGIN;
    if extent + 2.0 * margin >= screen {
        return None;
    }
    let room = screen - extent - 2.0 * margin;
    [(0.5, screen * 0.5), (0.0, margin), (1.0, screen - margin)]
        .into_iter()
        .map(|(anchor, guide)| (anchor, guide, (origin - (margin + anchor * room)).abs()))
        .filter(|&(_, _, distance)| distance <= radius)
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(anchor, guide, _)| (anchor, guide))
}

pub use input::{Handled, Held};

pub struct ModMenu {
    open: bool,
    /// The mods the running game has; `None` is every mod and every page.
    only: Option<fn(&str) -> bool>,
    themes_only: bool,
    locker_only: bool,
    locker_from_editor: bool,
    store_from_title: bool,
    store_from_tab: bool,
    wallpaper: Option<(f32, f32)>,
    look: Option<std::sync::Arc<crate::launcher_look::Shown>>,
    /// What "Edit theme" did: the studio opened, or why it could not.
    studio_note: Option<String>,
    page: Page,
    filter: usize,
    section: usize,
    search: TextEdit,
    claim: TextEdit,
    claim_text: String,
    store_view: StoreView,
    store_zoom: f32,
    store_slide: usize,
    store_slide_time: f32,
    store_chip: usize,
    store_sort: shop::Sort,
    store_search: TextEdit,
    store_search_text: String,
    store_query: String,
    store_field: StoreField,
    store_trail: Vec<(StoreView, f32)>,
    /// The item whose price the player was asked to confirm, and when.
    store_confirm: Option<(usize, Instant)>,
    avatar_slots: Vec<(Arc<str>, u16)>,
    player_name: String,
    player_skin: Option<u16>,
    player_model: mako_world::SkinModel,
    search_text: String,
    query: String,
    settings_search: settings_search::Search,
    search_target: Option<settings_search::Target>,
    from_settings_search: bool,
    grid_scroll: SmoothScroll,
    grid_view: f32,
    list_scroll: SmoothScroll,
    wheel_rest: f32,
    anim_tick: Option<Instant>,
    drawer: f32,
    tab_anim: f32,
    locker_anim: f32,
    peakstone_anim: f32,
    peakstone: peakstone::PeakstoneView,
    locker_yaw: f32,
    locker_drag: Option<(f32, f32)>,
    locker_pick: CapeChoice,
    locker_tab: usize,
    locker_preview: Option<LockerPreview>,
    sky_preview: Option<SkyPreview>,
    float_hats: Vec<FloatHat>,
    locker_hat: Option<Arc<str>>,
    preview_hat: Option<Arc<str>>,
    cape_clock: f32,
    drawer_pinned: bool,
    drawer_hover: bool,
    rail: Rect,
    clip: Option<Rect>,
    center_cursor: bool,
    game: GameOptions,
    help: Option<Help>,
    help_time: f32,
    help_now: bool,
    frame_rect: Rect,
    game_changed: bool,
    pending_save: bool,
    columns: usize,
    visible: Vec<usize>,
    cursor: (f32, f32),
    focus: Option<usize>,
    hits: Vec<(Rect, Hit)>,
    hovered: Option<Hit>,
    pressed: Option<Hit>,
    palette: Palette,
    drag: Option<Drag>,
    hub_opacity: f32,
    hub_tick: Option<Instant>,
    paint_grid: Option<Rect>,
    crosshair_editor: bool,
    stroke: Option<Stroke>,
    elements: Vec<(&'static str, Rect, f32)>,
    peakstone_areas: Vec<Area>,
    editor_screen: (f32, f32),
    editor_hover: Option<&'static str>,
    undo: Vec<(&'static str, Option<Placement>)>,
    wheeled: Option<&'static str>,
    picker: Option<Picker>,
    slider: Option<(SliderTarget, Rect)>,
    capture: Option<(usize, usize, KeyCapture)>,
    nick_edit: Option<Field>,
    profiles: profiles::Profiles,
    theme_share: theme_share::ThemeShare,
    shaders: shaders::ShaderPanel,
    from_editor: bool,
    importer: Option<Importer>,
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn tab_width(label_w: f32, open: f32) -> f32 {
    TAB_H + (label_w + TAB_PAD) * open.clamp(0.0, 1.0)
}

fn count_text(count: usize, buf: &mut [u8; 4]) -> &str {
    let mut rest = count.min(9999);
    let mut start = buf.len();
    loop {
        start -= 1;
        buf[start] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[start..]).unwrap_or("")
}

fn approach(value: f32, target: f32, step: f32) -> f32 {
    if value < target {
        (value + step).min(target)
    } else {
        (value - step).max(target)
    }
}

fn search_query(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn contains_query(text: &str, query: &str) -> bool {
    query_offset(text, query).is_some()
}

fn query_offset(text: &str, query: &str) -> Option<usize> {
    if query.is_empty() {
        return Some(0);
    }
    text.as_bytes()
        .windows(query.len())
        .position(|window| window.eq_ignore_ascii_case(query.as_bytes()))
}

fn matches(info: &ModInfo, filter: Filter, query: &str, mods: &Mods) -> bool {
    let wanted = match filter {
        Filter::All => true,
        Filter::Category(category) => info.category == category,
        Filter::Favorites => mods.config.favorite(info.id),
        Filter::Enabled => mods.config.enabled(info.id),
        Filter::Server => mods.reason(info.id).is_some(),
    };
    wanted
        && (contains_query(info.name, query)
            || contains_query(info.description, query)
            || contains_query(info.category.name(), query))
}

fn fit(ui: &mut Ui, text: &str, size: f32, weight: Weight, max: f32) -> String {
    if ui.text_width(text, size, weight) <= max {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let candidate: String = chars.iter().collect::<String>().trim_end().to_string() + "...";
        if ui.text_width(&candidate, size, weight) <= max {
            return candidate;
        }
    }
    String::new()
}

fn wrap(ui: &mut Ui, text: &str, size: f32, max: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let candidate = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if !line.is_empty() && ui.text_width(&candidate, size, Weight::Regular) > max {
            lines.push(std::mem::take(&mut line));
            line = word.to_string();
        } else {
            line = candidate;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[derive(Clone, Copy)]
struct Caps {
    size: f32,
    weight: Weight,
    tracking: f32,
}

const TAB: Caps = Caps {
    size: 6.8,
    weight: Weight::SemiBold,
    tracking: 1.0,
};
const LABEL: Caps = Caps {
    size: 4.8,
    weight: Weight::SemiBold,
    tracking: 0.7,
};
const SECTION: Caps = Caps {
    size: 4.6,
    weight: Weight::SemiBold,
    tracking: 0.9,
};

impl Caps {
    fn width(self, ui: &mut Ui, text: &str) -> f32 {
        let mut buf = [0u8; 4];
        let mut width = 0.0;
        let mut count = 0usize;
        for c in text.chars().flat_map(char::to_uppercase) {
            width += ui.text_width(c.encode_utf8(&mut buf), self.size, self.weight);
            count += 1;
        }
        width + self.tracking * count.saturating_sub(1) as f32
    }

    fn draw(self, ui: &mut Ui, (x, y): (f32, f32), text: &str, color: Color) -> f32 {
        let mut buf = [0u8; 4];
        let mut cursor = x;
        for c in text.chars().flat_map(char::to_uppercase) {
            let advance = ui.text(
                cursor,
                y,
                c.encode_utf8(&mut buf),
                self.size,
                self.weight,
                color,
            );
            cursor += advance + self.tracking;
        }
        (cursor - x - self.tracking).max(0.0)
    }

    fn centered(self, ui: &mut Ui, rect: Rect, text: &str, color: Color) {
        let width = self.width(ui, text);
        let line = ui.line_height(self.size);
        self.draw(
            ui,
            (
                rect.x + (rect.w - width) / 2.0,
                rect.y + (rect.h - line) / 2.0,
            ),
            text,
            color,
        );
    }
}

fn chip(ui: &mut Ui, rect: Rect, label: &str, on: bool, hovered: bool, palette: Palette) {
    if on {
        let fill = alpha(palette.accent, if hovered { 1.0 } else { 0.82 });
        ui.rect(rect.x, rect.y, rect.w, rect.h, fill, 3.0);
        LABEL.centered(ui, rect, label, rgb(TEXT));
    } else {
        let fill = if hovered {
            palette.control_hover
        } else {
            palette.control
        };
        ui.rect(rect.x, rect.y, rect.w, rect.h, fill, 3.0);
        ui.stroke(rect.x, rect.y, rect.w, rect.h, palette.border, 3.0, 0.6);
        let color = if hovered { rgb(TEXT) } else { palette.muted };
        LABEL.centered(ui, rect, label, color);
    }
}

fn switch(ui: &mut Ui, rect: Rect, on: bool, hovered: bool, palette: Palette) {
    let radius = rect.h / 2.0;
    let track = if on {
        alpha(palette.accent, if hovered { 1.0 } else { 0.9 })
    } else if hovered {
        palette.control_hover
    } else {
        palette.control
    };
    ui.rect(rect.x, rect.y, rect.w, rect.h, track, radius);
    if !on {
        ui.stroke(rect.x, rect.y, rect.w, rect.h, palette.divider, radius, 0.6);
    }
    let knob = rect.h - 3.0;
    let x = if on {
        rect.x + rect.w - knob - 1.5
    } else {
        rect.x + 1.5
    };
    let color = if on { rgb(TEXT) } else { rgba(TEXT, 0.75) };
    ui.rect(x, rect.y + 1.5, knob, knob, color, knob / 2.0);
}
fn gear_icon(ui: &mut Ui, (cx, cy): (f32, f32), r: f32, color: Color) {
    let w = (r * 0.2).max(0.8);
    ring(ui, (cx, cy), r * 0.56, w, 0.0, TAU, color);
    ring(ui, (cx, cy), r * 0.2, w, 0.0, TAU, color);
    for tooth in 0..8 {
        let (s, c) = (tooth as f32 * TAU / 8.0 + TAU / 16.0).sin_cos();
        ui.line(
            (cx + c * r * 0.6, cy + s * r * 0.6),
            (cx + c * r * 0.84, cy + s * r * 0.84),
            r * 0.3,
            color,
        );
    }
}
fn heart_icon(ui: &mut Ui, (cx, cy): (f32, f32), r: f32, color: Color, filled: bool) {
    let lobe = r * 0.5;
    let (lx, rx, ly) = (cx - r * 0.5, cx + r * 0.5, cy - r * 0.3);
    let tip = (cx, cy + r * 0.95);
    let (ox, oy) = (r * 0.933, cy - r * 0.05);
    if filled {
        for x in [lx, rx] {
            ui.rect(x - lobe, ly - lobe, lobe * 2.0, lobe * 2.0, color, lobe);
        }
        const ROWS: usize = 10;
        let step = (tip.1 - oy) / ROWS as f32;
        for i in 0..ROWS {
            let t = i as f32 / ROWS as f32;
            let half = ox * (1.0 - t);
            ui.rect(
                cx - half,
                oy + step * i as f32,
                half * 2.0,
                step + 0.4,
                color,
                0.0,
            );
        }
        return;
    }
    let w = (r * 0.2).max(0.8);
    ring(ui, (lx, ly), lobe, w, PI * 5.0 / 6.0, TAU, color);
    ring(ui, (rx, ly), lobe, w, PI, PI * 13.0 / 6.0, color);
    ui.line((cx - ox, oy), tip, w, color);
    ui.line((cx + ox, oy), tip, w, color);
}

fn alpha(color: Color, amount: f32) -> Color {
    [color[0], color[1], color[2], color[3] * amount]
}

fn shop_icon(ui: &mut Ui, (cx, cy): (f32, f32), r: f32, color: Color) {
    let w = (r * 0.2).max(0.9);
    let p = |x: f32, y: f32| (cx + x * r, cy + y * r);
    let body = [
        p(-1.0, -0.8),
        p(-0.68, -0.8),
        p(-0.45, 0.3),
        p(0.72, 0.3),
        p(0.95, -0.42),
        p(-0.6, -0.42),
    ];
    for pair in body.windows(2) {
        ui.line(pair[0], pair[1], w, color);
    }
    for x in [-0.32, 0.6] {
        let (wx, wy) = p(x, 0.72);
        let d = r * 0.17;
        ui.rect(wx - d, wy - d, d * 2.0, d * 2.0, color, d);
    }
}

fn cosmetics_icon(ui: &mut Ui, (cx, cy): (f32, f32), r: f32, color: Color) {
    let w = (r * 0.22).max(0.9);
    let k = r * 0.9;
    let shirt = [
        (-1.0, -0.55),
        (-0.45, -0.85),
        (-0.2, -0.6),
        (0.2, -0.6),
        (0.45, -0.85),
        (1.0, -0.55),
        (0.7, -0.1),
        (0.5, -0.2),
        (0.5, 0.85),
        (-0.5, 0.85),
        (-0.5, -0.2),
        (-0.7, -0.1),
    ]
    .map(|(x, y)| (cx + x * k, cy + y * k));
    poly(ui, &shirt, w, color);
}

fn centered_text(ui: &mut Ui, rect: Rect, text: &str, size: f32, weight: Weight, color: Color) {
    let width = ui.text_width(text, size, weight);
    let line = ui.line_height(size);
    ui.text(
        rect.x + (rect.w - width) / 2.0,
        rect.y + (rect.h - line) / 2.0,
        text,
        size,
        weight,
        color,
    );
}

fn outline(ui: &mut Ui, rect: Rect, color: Color, radius: f32) {
    ui.stroke(
        rect.x - 1.5,
        rect.y - 1.5,
        rect.w + 3.0,
        rect.h + 3.0,
        color,
        radius + 1.5,
        1.0,
    );
}

fn ring(ui: &mut Ui, (cx, cy): (f32, f32), r: f32, width: f32, from: f32, to: f32, color: Color) {
    const SEGMENTS: usize = 24;
    let step = (to - from) / SEGMENTS as f32;
    for i in 0..SEGMENTS {
        let a = from + step * i as f32;
        let b = a + step;
        ui.line(
            (cx + r * a.cos(), cy + r * a.sin()),
            (cx + r * b.cos(), cy + r * b.sin()),
            width,
            color,
        );
    }
}

const CARET_HEIGHT: f32 = 1.25;

struct TextBox<'a> {
    edit: &'a TextEdit,
    text: &'a str,
    hint: &'static str,
    hovered: bool,
    left: f32,
    caret: bool,
}

impl TextBox<'_> {
    fn draw(&self, ui: &mut Ui, rect: Rect, palette: &Palette) {
        ui.rect(rect.x, rect.y, rect.w, rect.h, palette.well, 5.0);
        let edge = if self.edit.is_empty() && !self.hovered {
            palette.divider
        } else {
            palette.accent
        };
        ui.stroke(rect.x, rect.y, rect.w, rect.h, edge, 5.0, 0.6);
        let size = 6.0;
        let line = ui.line_height(size);
        let ty = rect.y + (rect.h - line) / 2.0;
        let x = rect.x + self.left;
        if self.edit.is_empty() {
            ui.text(x + 3.0, ty, self.hint, size, Weight::Regular, palette.muted);
        }
        let prefix = |ui: &mut Ui, text: &str, count: usize| {
            let mut buf = [0u8; 4];
            text.chars()
                .take(count)
                .map(|c| ui.text_width(c.encode_utf8(&mut buf), size, Weight::Regular))
                .sum::<f32>()
        };
        let mark_h = size * CARET_HEIGHT;
        let mark_y = rect.y + (rect.h - mark_h) / 2.0;
        if let Some((from, to)) = self.edit.selection() {
            let start = prefix(ui, self.text, from);
            let end = prefix(ui, self.text, to);
            let fill = alpha(palette.accent, 0.4);
            ui.rect(x + start, mark_y, end - start, mark_h, fill, 1.0);
        }
        ui.text(x, ty, self.text, size, Weight::Regular, rgb(TEXT));
        if self.caret {
            let caret = x + prefix(ui, self.text, self.edit.cursor());
            ui.rect(caret, mark_y, 0.8, mark_h, palette.accent, 0.0);
        }
    }
}

fn search_icon(ui: &mut Ui, (cx, cy): (f32, f32), r: f32, color: Color) {
    ring(ui, (cx, cy), r, 1.1, 0.0, TAU, color);
    let d = r * 0.72;
    ui.line((cx + d, cy + d), (cx + r * 1.6, cy + r * 1.6), 1.2, color);
}

fn close_icon(ui: &mut Ui, (cx, cy): (f32, f32), r: f32, color: Color) {
    ui.line((cx - r, cy - r), (cx + r, cy + r), 1.3, color);
    ui.line((cx - r, cy + r), (cx + r, cy - r), 1.3, color);
}

fn chevron_left(ui: &mut Ui, (cx, cy): (f32, f32), r: f32, color: Color) {
    ui.line((cx + r * 0.5, cy - r), (cx - r * 0.5, cy), 1.3, color);
    ui.line((cx - r * 0.5, cy), (cx + r * 0.5, cy + r), 1.3, color);
}

fn chevron_right(ui: &mut Ui, (cx, cy): (f32, f32), r: f32, color: Color) {
    ui.line((cx - r * 0.5, cy - r), (cx + r * 0.5, cy), 1.3, color);
    ui.line((cx + r * 0.5, cy), (cx - r * 0.5, cy + r), 1.3, color);
}

fn info_icon(ui: &mut Ui, (cx, cy): (f32, f32), r: f32, color: Color) {
    ring(ui, (cx, cy), r, 0.8, 0.0, TAU, color);
    let dot = r * 0.32;
    ui.rect(
        cx - dot / 2.0,
        cy - r * 0.52 - dot / 2.0,
        dot,
        dot,
        color,
        dot / 2.0,
    );
    ui.line((cx, cy - r * 0.12), (cx, cy + r * 0.55), 0.9, color);
}

fn lock_icon(ui: &mut Ui, (cx, cy): (f32, f32), r: f32, color: Color) {
    ui.rect(cx - r, cy - r * 0.15, r * 2.0, r * 1.3, color, r * 0.25);
    ring(ui, (cx, cy - r * 0.15), r * 0.6, 1.1, PI, TAU, color);
    ui.line(
        (cx - r * 0.6, cy - r * 0.15),
        (cx - r * 0.6, cy + 0.2),
        1.1,
        color,
    );
    ui.line(
        (cx + r * 0.6, cy - r * 0.15),
        (cx + r * 0.6, cy + 0.2),
        1.1,
        color,
    );
}

fn mods_icon(ui: &mut Ui, (cx, cy): (f32, f32), r: f32, color: Color) {
    let w = (r * 0.24).max(0.9);
    let tile = r * 0.78;
    let gap = r * 0.22;
    for (col, row) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let x = cx - tile - gap / 2.0 + col * (tile + gap);
        let y = cy - tile - gap / 2.0 + row * (tile + gap);
        if col == 1.0 && row == 0.0 {
            ring(
                ui,
                (x + tile / 2.0, y + tile / 2.0),
                tile / 2.0,
                w,
                0.0,
                TAU,
                color,
            );
        } else {
            ui.stroke(x, y, tile, tile, color, tile * 0.3, w);
        }
    }
}

pub(crate) fn glyph_icon(ui: &mut Ui, glyph: Glyph, (cx, cy): (f32, f32), r: f32, color: Color) {
    let w = (r * 0.2).max(0.9);
    let p = |x: f32, y: f32| (cx + x * r, cy + y * r);
    let dot = |ui: &mut Ui, (x, y): (f32, f32), size: f32| {
        ui.rect(x - size, y - size, size * 2.0, size * 2.0, color, size);
    };
    match glyph {
        Glyph::All => mods_icon(ui, (cx, cy), r * 0.9, color),
        Glyph::Gear => gear_icon(ui, (cx, cy), r * 1.05, color),
        Glyph::Heart => heart_icon(ui, (cx, cy + r * 0.05), r * 0.9, color, false),
        Glyph::Check => {
            ui.line(p(-0.8, 0.05), p(-0.25, 0.6), w * 1.2, color);
            ui.line(p(-0.25, 0.6), p(0.85, -0.6), w * 1.2, color);
        }
        Glyph::Hud => {
            let (x, y) = p(-1.0, -0.75);
            ui.stroke(x, y, 2.0 * r, 1.5 * r, color, r * 0.25, w);
            let (x, y) = p(-0.7, -0.45);
            ui.rect(x, y, 0.6 * r, 0.3 * r, color, 0.0);
            let (x, y) = p(0.2, 0.2);
            ui.rect(x, y, 0.5 * r, 0.3 * r, color, 0.0);
        }
        Glyph::Eye => {
            let k: f32 = 0.75;
            let corner = k.atan();
            ring(ui, p(0.0, k), r * 1.25, w, -PI + corner, -corner, color);
            ring(ui, p(0.0, -k), r * 1.25, w, corner, PI - corner, color);
            dot(ui, (cx, cy), r * 0.3);
        }
        Glyph::Server => {
            for top in [-0.85, 0.1] {
                let (x, y) = p(-0.95, top);
                ui.stroke(x, y, 1.9 * r, 0.75 * r, color, r * 0.15, w);
                dot(ui, p(-0.55, top + 0.375), r * 0.12);
            }
        }
        Glyph::Sliders => {
            for (y, knob) in [(-0.6, 0.35), (0.0, -0.4), (0.6, 0.15)] {
                ui.line(p(-0.95, y), p(0.95, y), w, color);
                dot(ui, p(knob, y), r * 0.22);
            }
        }
        Glyph::Gauge => {
            ring(ui, (cx, cy + r * 0.15), r, w, PI * 0.8, PI * 2.2, color);
            ui.line((cx, cy + r * 0.15), p(0.5, -0.45), w, color);
            dot(ui, (cx, cy + r * 0.15), r * 0.15);
        }
        Glyph::Chat => {
            let (x, y) = p(-1.0, -0.8);
            ui.stroke(x, y, 2.0 * r, 1.3 * r, color, r * 0.3, w);
            ui.line(p(-0.45, 0.5), p(-0.6, 0.95), w, color);
            ui.line(p(-0.6, 0.95), p(0.05, 0.5), w, color);
        }
        Glyph::Shield => {
            let shape = [
                (0.0, -0.95),
                (0.8, -0.6),
                (0.7, 0.25),
                (0.0, 0.95),
                (-0.7, 0.25),
                (-0.8, -0.6),
            ]
            .map(|(x, y)| p(x, y));
            poly(ui, &shape, w, color);
        }
        Glyph::Locker => cosmetics_icon(ui, (cx, cy), r, color),
        Glyph::Cart => shop_icon(ui, (cx, cy), r, color),
        Glyph::Peak => {
            // Two mountain tops with a snow line on the higher one: Peakstone.
            let ridge = [
                p(-1.0, 0.8),
                p(-0.2, -0.75),
                p(0.22, 0.05),
                p(0.5, -0.35),
                p(1.0, 0.8),
            ];
            for pair in ridge.windows(2) {
                ui.line(pair[0], pair[1], w, color);
            }
            ui.line(p(-1.0, 0.8), p(1.0, 0.8), w, color);
            ui.line(p(-0.48, -0.2), p(-0.2, 0.02), w, color);
            ui.line(p(-0.2, 0.02), p(0.06, -0.24), w, color);
        }
        Glyph::Import => {
            ui.line(p(0.0, -0.95), p(0.0, 0.35), w, color);
            ui.line(p(-0.45, -0.1), p(0.0, 0.35), w, color);
            ui.line(p(0.45, -0.1), p(0.0, 0.35), w, color);
            ui.line(p(-0.95, 0.2), p(-0.95, 0.9), w, color);
            ui.line(p(-0.95, 0.9), p(0.95, 0.9), w, color);
            ui.line(p(0.95, 0.9), p(0.95, 0.2), w, color);
        }
        Glyph::Person => person_icon(ui, (cx, cy), r, w, color),
        Glyph::People => {
            person_icon(ui, p(0.45, -0.1), r * 0.7, w, color);
            person_icon(ui, p(-0.3, 0.05), r * 0.9, w, color);
        }
        Glyph::Palette => {
            ring(ui, (cx, cy), r, w, PI * 0.35, PI * 2.05, color);
            ring(ui, p(0.75, 0.55), r * 0.45, w, PI * 0.73, PI * 1.67, color);
            for (x, y) in [(-0.45, -0.35), (0.05, -0.55), (-0.5, 0.25)] {
                dot(ui, p(x, y), r * 0.16);
            }
        }
        Glyph::Power => {
            ring(
                ui,
                (cx, cy + r * 0.1),
                r * 0.85,
                w,
                -PI * 0.3,
                PI * 1.3,
                color,
            );
            ui.line(p(0.0, -1.0), p(0.0, 0.05), w, color);
        }
    }
}

fn person_icon(ui: &mut Ui, (cx, cy): (f32, f32), r: f32, w: f32, color: Color) {
    ring(ui, (cx, cy - r * 0.4), r * 0.4, w, 0.0, TAU, color);
    let base = cy + r * 0.95;
    ring(ui, (cx, base), r * 0.8, w, PI, TAU, color);
    ui.line((cx - r * 0.8, base), (cx + r * 0.8, base), w, color);
}

fn poly(ui: &mut Ui, points: &[(f32, f32)], width: f32, color: Color) {
    for (i, &from) in points.iter().enumerate() {
        ui.line(from, points[(i + 1) % points.len()], width, color);
    }
}

pub(crate) const PIXEL_ICONS: [(&str, &[u8]); 6] = [
    (
        mako_mods::ITEMS_2D,
        include_bytes!("../../../brand/icons/items-2d-16.png"),
    ),
    (
        mako_mods::ITEM_PHYSICS,
        include_bytes!("../../../brand/icons/item-physics-16.png"),
    ),
    (
        mako_mods::KILL_SOUNDS,
        include_bytes!("../../../brand/icons/kill-sounds-16.png"),
    ),
    (
        mako_mods::NAMETAG,
        include_bytes!("../../../brand/icons/nametag-16.png"),
    ),
    (
        "action_bar",
        include_bytes!("../../../brand/icons/action-bar-16.png"),
    ),
    (
        mako_mods::CUSTOM_SKY,
        include_bytes!("../../../brand/icons/custom-sky-16.png"),
    ),
];

fn mod_icon(ui: &mut Ui, id: &str, (cx, cy): (f32, f32), r: f32, color: Color) {
    if let Some((slot, (_, png))) = PIXEL_ICONS
        .iter()
        .enumerate()
        .find(|(_, (key, _))| *key == id)
    {
        let edge = mako_assets::GLYPH_CELL;
        // Unicode glyphs start their font IDs at one in the high 32 bits.
        if let Some([u, v]) = ui.glyph_cell(slot as u64, || {
            let image = mako_assets::decode_png(png).ok()?;
            if (image.width, image.height) != (edge, edge) {
                return None;
            }
            image.rgba.try_into().ok()
        }) {
            let edge = edge as f32;
            ui.sprite(cx - r, cy - r, r * 2.0, r * 2.0, [u, v, edge, edge], color);
            return;
        }
    }
    let w = (r * 0.14).max(0.9);
    let p = |x: f32, y: f32| (cx + x * r, cy + y * r);
    let dot = |ui: &mut Ui, (x, y): (f32, f32), size: f32| {
        ui.rect(x - size, y - size, size * 2.0, size * 2.0, color, size);
    };
    match id {
        mako_mods::KEYSTROKES => {
            let key = 0.56;
            for (x, y) in [(0.0, -0.36), (-0.62, 0.3), (0.0, 0.3), (0.62, 0.3)] {
                let (kx, ky) = p(x - key / 2.0, y - key / 2.0);
                ui.stroke(kx, ky, key * r, key * r, color, r * 0.12, w);
            }
        }
        mako_mods::SHADERS => {
            ring(ui, (cx, cy), 0.42 * r, w, 0.0, TAU, color);
            for step in 0..8 {
                let (s, c) = (step as f32 * PI / 4.0).sin_cos();
                ui.line(p(0.66 * c, 0.66 * s), p(0.92 * c, 0.92 * s), w, color);
            }
        }
        mako_mods::CPS => {
            let (x, y) = p(-0.5, -0.82);
            ui.stroke(x, y, r, 1.64 * r, color, 0.5 * r, w);
            ui.line(p(0.0, -0.82), p(0.0, -0.22), w, color);
            ui.line(p(-0.5, -0.22), p(0.5, -0.22), w, color);
        }
        mako_mods::FPS => {
            ring(ui, p(0.0, 0.25), 0.88 * r, w, PI, TAU, color);
            for angle in [PI * 1.2, PI * 1.5, PI * 1.8] {
                let (s, c) = angle.sin_cos();
                ui.line(
                    p(0.62 * c, 0.25 + 0.62 * s),
                    p(0.78 * c, 0.25 + 0.78 * s),
                    w,
                    color,
                );
            }
            ui.line(p(0.0, 0.25), p(0.42, -0.3), w, color);
            dot(ui, p(0.0, 0.25), 0.13 * r);
        }
        mako_mods::ARMOR_STATUS => poly(
            ui,
            &[
                p(0.0, -0.86),
                p(0.72, -0.6),
                p(0.66, 0.08),
                p(0.0, 0.86),
                p(-0.66, 0.08),
                p(-0.72, -0.6),
            ],
            w,
            color,
        ),
        mako_mods::POTION_STATUS => {
            ring(ui, p(0.0, 0.3), 0.55 * r, w, -1.2, 4.34, color);
            ui.line(p(-0.2, -0.68), p(-0.2, -0.2), w, color);
            ui.line(p(0.2, -0.68), p(0.2, -0.2), w, color);
            ui.line(p(-0.32, -0.68), p(0.32, -0.68), w, color);
            ui.line(p(-0.42, 0.34), p(0.42, 0.34), w, color);
        }
        mako_mods::COORDINATES => {
            let head = p(0.0, -0.25);
            ring(ui, head, 0.55 * r, w, PI * 0.82, PI * 2.18, color);
            let tip = p(0.0, 0.9);
            for angle in [PI * 0.18, PI * 0.82] {
                let (s, c) = angle.sin_cos();
                ui.line(p(0.55 * c, -0.25 + 0.55 * s), tip, w, color);
            }
            ring(ui, head, 0.18 * r, w, 0.0, TAU, color);
        }
        mako_mods::TOGGLE_SNEAK => {
            ui.line(p(-0.62, -0.5), p(0.0, -0.05), w, color);
            ui.line(p(0.62, -0.5), p(0.0, -0.05), w, color);
            ui.line(p(-0.62, 0.15), p(0.0, 0.6), w, color);
            ui.line(p(0.62, 0.15), p(0.0, 0.6), w, color);
        }
        mako_mods::TOGGLE_SPRINT => poly(
            ui,
            &[
                p(0.18, -0.9),
                p(-0.42, 0.1),
                p(0.02, 0.1),
                p(-0.18, 0.9),
                p(0.42, -0.12),
                p(-0.02, -0.12),
            ],
            w,
            color,
        ),
        mako_mods::FREELOOK => {
            ring(ui, p(0.0, 0.75), 1.15 * r, w, -2.43, -0.71, color);
            ring(ui, p(0.0, -0.75), 1.15 * r, w, 0.71, 2.43, color);
            ring(ui, (cx, cy), 0.3 * r, w, 0.0, TAU, color);
            dot(ui, (cx, cy), 0.1 * r);
        }
        mako_mods::PING => {
            for (i, height) in [0.35, 0.65, 0.95, 1.3].into_iter().enumerate() {
                let (x, y) = p(-0.86 + i as f32 * 0.5, 0.65 - height);
                ui.rect(x, y, 0.22 * r, height * r, color, 0.06 * r);
            }
        }
        mako_mods::DIRECTION => {
            ring(ui, (cx, cy), 0.88 * r, w, 0.0, TAU, color);
            poly(
                ui,
                &[p(0.0, -0.58), p(0.22, 0.0), p(0.0, 0.58), p(-0.22, 0.0)],
                w,
                color,
            );
            ui.line(p(0.0, -0.58), (cx, cy), w * 1.6, color);
        }
        mako_mods::CUSTOM_CROSSHAIR => {
            ring(ui, (cx, cy), 0.55 * r, w, 0.0, TAU, color);
            for (dx, dy) in [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)] {
                ui.line(p(dx * 0.3, dy * 0.3), p(dx * 0.92, dy * 0.92), w, color);
            }
        }
        mako_mods::ZOOM => {
            ring(ui, p(-0.15, -0.15), 0.58 * r, w, 0.0, TAU, color);
            ui.line(p(0.28, 0.28), p(0.86, 0.86), w * 1.4, color);
            ui.line(p(-0.42, -0.15), p(0.12, -0.15), w, color);
            ui.line(p(-0.15, -0.42), p(-0.15, 0.12), w, color);
        }
        mako_mods::ITEM_COUNTER => {
            poly(
                ui,
                &[
                    p(0.0, -0.86),
                    p(0.76, -0.46),
                    p(0.0, -0.06),
                    p(-0.76, -0.46),
                ],
                w,
                color,
            );
            ui.line(p(-0.76, -0.46), p(-0.76, 0.42), w, color);
            ui.line(p(0.76, -0.46), p(0.76, 0.42), w, color);
            ui.line(p(0.0, -0.06), p(0.0, 0.86), w, color);
            ui.line(p(-0.76, 0.42), p(0.0, 0.86), w, color);
            ui.line(p(0.76, 0.42), p(0.0, 0.86), w, color);
        }
        mako_mods::PLAYTIME => {
            ring(ui, (cx, cy), 0.86 * r, w, 0.0, TAU, color);
            ui.line((cx, cy), p(0.0, -0.56), w, color);
            ui.line((cx, cy), p(0.4, 0.2), w, color);
        }
        mako_mods::STOPWATCH => {
            ring(ui, (cx, cy + 0.1 * r), 0.74 * r, w, 0.0, TAU, color);
            ui.line(p(0.0, 0.1), p(0.0, -0.36), w, color);
            ui.line(p(0.0, -0.64), p(0.0, -0.9), w, color);
            ui.line(p(-0.24, -0.9), p(0.24, -0.9), w, color);
        }
        mako_mods::DAY_COUNTER => {
            ring(ui, (cx, cy), 0.42 * r, w, 0.0, TAU, color);
            for i in 0..8 {
                let (dy, dx) = (i as f32 * TAU / 8.0).sin_cos();
                ui.line(p(dx * 0.62, dy * 0.62), p(dx * 0.9, dy * 0.9), w, color);
            }
        }
        mako_mods::COOLDOWNS => {
            ui.line(p(-0.6, -0.8), p(0.6, -0.8), w, color);
            ui.line(p(-0.6, 0.8), p(0.6, 0.8), w, color);
            ui.line(p(-0.5, -0.8), p(0.0, 0.0), w, color);
            ui.line(p(0.5, -0.8), p(0.0, 0.0), w, color);
            ui.line(p(-0.5, 0.8), p(0.0, 0.0), w, color);
            ui.line(p(0.5, 0.8), p(0.0, 0.0), w, color);
        }
        mako_mods::HEALTH_INDICATOR => {
            ui.line(p(0.0, 0.8), p(-0.75, -0.05), w, color);
            ui.line(p(0.0, 0.8), p(0.75, -0.05), w, color);
            ui.line(p(-0.75, -0.05), p(-0.4, -0.6), w, color);
            ui.line(p(-0.4, -0.6), p(0.0, -0.1), w, color);
            ui.line(p(0.0, -0.1), p(0.4, -0.6), w, color);
            ui.line(p(0.4, -0.6), p(0.75, -0.05), w, color);
        }
        mako_mods::COMBO => {
            ui.line(p(-0.8, 0.5), p(0.0, -0.1), w * 1.4, color);
            ui.line(p(0.0, -0.1), p(0.8, 0.5), w * 1.4, color);
            ui.line(p(-0.8, -0.2), p(0.0, -0.8), w * 1.4, color);
            ui.line(p(0.0, -0.8), p(0.8, -0.2), w * 1.4, color);
        }
        mako_mods::SCOREBOARD => {
            let (x, y) = p(-0.7, -0.8);
            ui.stroke(x, y, 1.4 * r, 1.6 * r, color, 0.12 * r, w);
            ui.line(p(-0.3, -0.46), p(0.3, -0.46), w * 1.3, color);
            for row in [-0.08, 0.24, 0.54] {
                ui.line(p(-0.42, row), p(0.14, row), w, color);
                dot(ui, p(0.4, row), 0.07 * r);
            }
        }
        mako_mods::CHAT => {
            poly(
                ui,
                &[
                    p(-0.86, -0.66),
                    p(0.86, -0.66),
                    p(0.86, 0.4),
                    p(-0.16, 0.4),
                    p(-0.5, 0.8),
                    p(-0.5, 0.4),
                    p(-0.86, 0.4),
                ],
                w,
                color,
            );
            ui.line(p(-0.5, -0.28), p(0.5, -0.28), w, color);
            ui.line(p(-0.5, 0.04), p(0.2, 0.04), w, color);
        }
        mako_mods::TAB_LIST => {
            for row in [-0.56, 0.0, 0.56] {
                dot(ui, p(-0.64, row), 0.14 * r);
                ui.line(p(-0.3, row), p(0.8, row), w * 1.2, color);
            }
        }
        mako_mods::TITLES => {
            ui.line(p(-0.6, -0.66), p(0.6, -0.66), w * 1.6, color);
            ui.line(p(0.0, -0.66), p(0.0, 0.34), w * 1.6, color);
            ui.line(p(-0.5, 0.74), p(0.5, 0.74), w, color);
        }
        mako_mods::BOSS_BAR => {
            let (x, y) = p(-0.9, 0.06);
            ui.stroke(x, y, 1.8 * r, 0.42 * r, color, 0.1 * r, w);
            ui.line(p(-0.68, 0.27), p(0.24, 0.27), w * 1.4, color);
            poly(
                ui,
                &[
                    p(-0.44, -0.22),
                    p(-0.54, -0.74),
                    p(-0.18, -0.46),
                    p(0.0, -0.82),
                    p(0.18, -0.46),
                    p(0.54, -0.74),
                    p(0.44, -0.22),
                ],
                w,
                color,
            );
        }
        mako_mods::PAPER_DOLL => {
            ring(ui, p(0.0, -0.58), 0.26 * r, w, 0.0, TAU, color);
            ui.line(p(0.0, -0.3), p(0.0, 0.26), w * 1.3, color);
            ui.line(p(-0.46, -0.1), p(0.46, -0.1), w * 1.3, color);
            ui.line(p(0.0, 0.26), p(-0.3, 0.84), w * 1.3, color);
            ui.line(p(0.0, 0.26), p(0.3, 0.84), w * 1.3, color);
        }
        mako_mods::SPEEDOMETER => {
            ring(
                ui,
                (cx, cy + 0.2 * r),
                0.82 * r,
                w,
                TAU * 0.46,
                TAU * 1.04,
                color,
            );
            ui.line((cx, cy + 0.2 * r), p(0.42, -0.3), w * 1.2, color);
            dot(ui, p(0.0, 0.2), 0.1 * r);
        }
        mako_mods::SATURATION => {
            ring(ui, p(-0.2, -0.2), 0.52 * r, w, 0.0, TAU, color);
            ui.line(p(0.18, 0.18), p(0.6, 0.6), w * 1.6, color);
            dot(ui, p(0.72, 0.56), 0.12 * r);
            dot(ui, p(0.56, 0.72), 0.12 * r);
        }
        mako_mods::COMPASS => {
            ring(ui, (cx, cy), 0.86 * r, w, 0.0, TAU, color);
            poly(
                ui,
                &[p(0.4, -0.4), p(0.12, 0.12), p(-0.4, 0.4), p(-0.12, -0.12)],
                w,
                color,
            );
            ui.line(p(-0.12, -0.12), p(0.4, -0.4), w, color);
        }
        mako_mods::INVENTORY_HUD => {
            for row in 0..2 {
                for column in 0..3 {
                    let (x, y) = p(-0.86 + column as f32 * 0.6, -0.56 + row as f32 * 0.6);
                    ui.stroke(x, y, 0.5 * r, 0.5 * r, color, 0.08 * r, w);
                }
            }
        }
        mako_mods::LOW_FIRE => {
            poly(
                ui,
                &[
                    p(-0.5, 0.8),
                    p(-0.62, 0.24),
                    p(-0.3, -0.2),
                    p(-0.14, 0.12),
                    p(0.1, -0.7),
                    p(0.44, -0.06),
                    p(0.6, 0.34),
                    p(0.46, 0.8),
                    p(-0.5, 0.8),
                ],
                w,
                color,
            );
        }
        mako_mods::VIEW_MODEL => {
            ui.line(p(-0.7, 0.7), p(0.5, -0.5), w * 1.4, color);
            ui.line(p(-0.56, 0.16), p(-0.16, 0.56), w, color);
            poly(ui, &[p(0.5, -0.8), p(0.8, -0.8), p(0.8, -0.5)], w, color);
        }
        mako_mods::LOW_HEALTH => {
            ui.line(p(0.0, 0.8), p(-0.75, -0.05), w, color);
            ui.line(p(0.0, 0.8), p(0.75, -0.05), w, color);
            ui.line(p(-0.75, -0.05), p(-0.4, -0.6), w, color);
            ui.line(p(-0.4, -0.6), p(0.0, -0.1), w, color);
            ui.line(p(0.0, -0.1), p(0.4, -0.6), w, color);
            ui.line(p(0.4, -0.6), p(0.75, -0.05), w, color);
            ui.line(p(0.0, 0.08), p(0.0, 0.3), w, color);
            dot(ui, p(0.0, 0.5), 0.07 * r);
        }
        mako_mods::CLOCK => {
            ring(ui, (cx, cy), 0.86 * r, w, 0.0, TAU, color);
            for (x, y) in [(0.0, -0.66), (0.66, 0.0), (0.0, 0.66), (-0.66, 0.0)] {
                dot(ui, p(x, y), 0.07 * r);
            }
            ui.line((cx, cy), p(0.0, -0.42), w, color);
            ui.line((cx, cy), p(0.3, 0.1), w, color);
        }
        mako_mods::SERVER_ADDRESS => {
            for row in [-0.78, 0.02] {
                let (x, y) = p(-0.86, row);
                ui.stroke(x, y, 1.72 * r, 0.76 * r, color, 0.12 * r, w);
                dot(ui, p(0.5, row + 0.38), 0.07 * r);
            }
        }
        mako_mods::HITBOX => {
            let (x, y) = p(-0.42, -0.86);
            ui.stroke(x, y, 0.84 * r, 1.72 * r, color, 0.08 * r, w);
            ui.line(p(-0.42, -0.2), p(0.42, -0.2), w, color);
        }
        mako_mods::MEMORY => {
            let (x, y) = p(-0.6, -0.6);
            ui.stroke(x, y, 1.2 * r, 1.2 * r, color, 0.12 * r, w);
            for t in [-0.3, 0.0, 0.3] {
                ui.line(p(t, -0.6), p(t, -0.86), w, color);
                ui.line(p(t, 0.6), p(t, 0.86), w, color);
            }
        }
        _ => {
            for (x, y) in [(-0.42, -0.42), (0.42, -0.42), (-0.42, 0.42), (0.42, 0.42)] {
                let (sx, sy) = p(x - 0.28, y - 0.28);
                ui.stroke(sx, sy, 0.56 * r, 0.56 * r, color, 0.12 * r, w);
            }
        }
    }
}

fn setting_text(info: &ModInfo, slot: usize, mods: &Mods) -> String {
    let def = &info.settings[slot];
    match (def.kind, mods.config.value(info.id, def.key)) {
        (SettingKind::Toggle { .. }, Some(SettingValue::Bool(on))) => {
            if on { "On" } else { "Off" }.to_string()
        }
        (SettingKind::Choice { options, .. }, Some(SettingValue::Choice(i))) => {
            options.get(i).copied().unwrap_or("").to_string()
        }
        (SettingKind::Range { .. }, Some(SettingValue::Number(v))) => {
            if (info.id == mako_mods::ZOOM && def.key == "fov_percent")
                || (info.id == mako_mods::KILL_SOUNDS && def.key == "volume")
                || info.id == mako_mods::CUSTOM_SKY
            {
                format!("{v:.0}%")
            } else if info.id == mako_mods::SHADERS {
                format!("{:.0}%", v * 100.0)
            } else {
                format!("{v:.1}")
            }
        }
        _ => String::new(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ImportLine {
    Status,
    Source(usize),
    Empty,
    Backups,
    Backup(usize),
    Header,
    Group(usize),
    Item(usize),
    Toggle(Hit, usize),
    Unmapped(usize),
    Apply,
}

fn import_lines(importer: &Importer) -> Vec<ImportLine> {
    let mut lines = Vec::new();
    if importer.status != Status::Idle {
        lines.push(ImportLine::Status);
    }
    let Some(plan) = &importer.plan else {
        if importer.scanned && importer.sources.is_empty() {
            lines.push(ImportLine::Empty);
        }
        lines.extend((0..importer.sources.len()).map(ImportLine::Source));
        let mut backups = importer.player_backups().peekable();
        if backups.peek().is_some() {
            lines.push(ImportLine::Backups);
            lines.extend(backups.map(ImportLine::Backup));
        }
        return lines;
    };
    lines.push(ImportLine::Header);
    let mut flat = 0;
    let mut unchanged = 0;
    for (g, group) in plan.groups.iter().enumerate() {
        lines.push(ImportLine::Group(g));
        for item in &group.items {
            if item.unchanged {
                unchanged += 1;
            }
            if !item.unchanged || importer.show_unchanged {
                lines.push(ImportLine::Item(flat));
            }
            flat += 1;
        }
    }
    if unchanged > 0 {
        lines.push(ImportLine::Toggle(Hit::ImportUnchanged, unchanged));
    }
    if !plan.unmapped.is_empty() {
        lines.push(ImportLine::Toggle(Hit::ImportUnmapped, plan.unmapped.len()));
        if importer.show_unmapped {
            lines.extend((0..plan.unmapped.len()).map(ImportLine::Unmapped));
        }
    }
    lines.push(ImportLine::Apply);
    lines
}

fn import_time(created: &str) -> String {
    created
        .parse::<jiff::Timestamp>()
        .map(|time| {
            time.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%b %-d, %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| created.to_string())
}

impl Default for ModMenu {
    fn default() -> Self {
        Self::new()
    }
}

impl ModMenu {
    pub fn new() -> Self {
        Self {
            open: false,
            only: None,
            themes_only: false,
            locker_only: false,
            locker_from_editor: false,
            store_from_title: false,
            store_from_tab: false,
            wallpaper: None,
            look: None,
            studio_note: None,
            page: Page::Mods,
            filter: 0,
            section: 0,
            search: TextEdit::new(MAX_SEARCH_CHARS),
            claim: TextEdit::new(mako_auth::MAX_CODE_CHARS),
            claim_text: String::new(),
            store_view: StoreView::Home,
            store_zoom: 1.0,
            store_slide: 0,
            store_slide_time: 0.0,
            store_chip: 0,
            store_sort: shop::Sort::Newest,
            store_search: TextEdit::new(MAX_SEARCH_CHARS),
            store_search_text: String::new(),
            store_query: String::new(),
            store_field: StoreField::Idle,
            store_trail: Vec::new(),
            store_confirm: None,
            avatar_slots: Vec::new(),
            player_name: String::new(),
            player_skin: None,
            player_model: mako_world::SkinModel::Classic,
            search_text: String::new(),
            query: String::new(),
            settings_search: settings_search::Search::new(),
            search_target: None,
            from_settings_search: false,
            grid_scroll: SmoothScroll::default(),
            grid_view: 0.0,
            list_scroll: SmoothScroll::default(),
            wheel_rest: 0.0,
            anim_tick: None,
            drawer: 0.0,
            tab_anim: 0.0,
            locker_anim: 0.0,
            peakstone_anim: 0.0,
            peakstone: peakstone::PeakstoneView::default(),
            locker_yaw: locker::START_YAW,
            locker_drag: None,
            locker_pick: CapeChoice::NONE,
            locker_tab: 0,
            locker_preview: None,
            sky_preview: None,
            float_hats: Vec::new(),
            locker_hat: None,
            preview_hat: None,
            cape_clock: 0.0,
            drawer_pinned: false,
            drawer_hover: false,
            rail: Rect::new(0.0, 0.0, 0.0, 0.0),
            clip: None,
            center_cursor: false,
            game: GameOptions::default(),
            help: None,
            help_time: 0.0,
            help_now: false,
            frame_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            game_changed: false,
            pending_save: false,
            columns: 4,
            visible: Vec::new(),
            cursor: (-1.0, -1.0),
            focus: None,
            hits: Vec::new(),
            hovered: None,
            pressed: None,
            palette: Palette::new(mako_mods::DEFAULT_ACCENT),
            drag: None,
            hub_opacity: 1.0,
            hub_tick: None,
            paint_grid: None,
            crosshair_editor: false,
            stroke: None,
            elements: Vec::new(),
            peakstone_areas: Vec::new(),
            editor_screen: (0.0, 0.0),
            editor_hover: None,
            undo: Vec::new(),
            wheeled: None,
            picker: None,
            slider: None,
            capture: None,
            nick_edit: None,
            profiles: profiles::Profiles::default(),
            theme_share: theme_share::ThemeShare::default(),
            shaders: shaders::ShaderPanel::default(),
            from_editor: false,
            importer: None,
        }
    }

    pub fn set_options(&mut self, game: &GameOptions) {
        if !self.game_changed && self.game != *game {
            self.game.clone_from(game);
        }
    }

    pub fn take_options(&mut self) -> Option<GameOptions> {
        std::mem::take(&mut self.game_changed).then(|| self.game.clone())
    }

    pub fn take_save(&mut self) -> bool {
        self.slider.is_none() && std::mem::take(&mut self.pending_save)
    }

    pub fn set_player(&mut self, name: &str, skin: Option<u16>, model: mako_world::SkinModel) {
        if self.player_name != name {
            self.player_name.clear();
            self.player_name.push_str(name);
        }
        self.player_skin = skin;
        self.player_model = model;
    }

    fn draw_player_chip(&self, ui: &mut Ui, panel: Rect, close: Rect) {
        if !self.shop_frame() || self.player_name.is_empty() {
            return;
        }
        let size = 15.0;
        let head_x = close.x - 10.0 - size;
        let top = panel.y + (HEADER_H - size) / 2.0;
        crate::heads::draw_sized(ui, head_x, top, size, self.player_model, self.player_skin);
        let name_w = ui.text_width(&self.player_name, 5.6, Weight::SemiBold);
        let ty = panel.y + (HEADER_H - ui.line_height(5.6)) / 2.0;
        ui.text(
            head_x - 6.0 - name_w,
            ty,
            &self.player_name,
            5.6,
            Weight::SemiBold,
            rgb(TEXT),
        );
    }

    pub fn floating_hats(&self) -> &[FloatHat] {
        &self.float_hats
    }

    pub fn preview_hat(&self) -> Option<&str> {
        self.preview_hat.as_deref()
    }

    pub fn set_locker_tab(&mut self, tab: usize) {
        if self.locker_tab != tab {
            self.locker_yaw = locker::start_yaw(tab == 1);
        }
        self.locker_tab = tab;
    }

    pub fn locker_preview(&self) -> Option<LockerPreview> {
        self.locker_preview
    }

    pub fn sky_preview(&self) -> Option<SkyPreview> {
        self.sky_preview
    }

    pub fn take_cursor_request(&mut self, view: Viewport) -> Option<(f32, f32)> {
        if !std::mem::take(&mut self.center_cursor) || !self.open {
            return None;
        }
        let center = if self.page == Page::HudEditor {
            let scale = view.menu_scale();
            let size = (view.width as f32 / scale, view.height as f32 / scale);
            let button = editor_hub_mods_button(size);
            (
                ((button.x + button.w / 2.0) * scale).round(),
                ((button.y + button.h / 2.0) * scale).round(),
            )
        } else {
            ((view.width / 2) as f32, (view.height / 2) as f32)
        };
        self.cursor = center;
        Some(center)
    }

    fn refresh_mod_search(&mut self) {
        self.search_text = self.search.text();
        self.query = search_query(&self.search_text);
        self.grid_scroll.reset();
        self.focus = None;
    }

    fn search_editor(&mut self) -> Option<&mut TextEdit> {
        match self.page {
            Page::Mods | Page::Peakstone => Some(&mut self.search),
            Page::Settings if !self.themes_only => Some(&mut self.settings_search.edit),
            _ => None,
        }
    }

    fn refresh_search(&mut self) {
        if self.page == Page::Settings {
            self.settings_search.refresh();
            self.list_scroll.reset();
            self.picker = None;
            self.focus = None;
        } else {
            self.refresh_mod_search();
        }
    }

    pub fn set_settings_query(&mut self, query: &str) {
        self.settings_search.edit.set(query);
        self.refresh_search();
    }

    fn clear_settings_search(&mut self) {
        self.settings_search.clear();
        self.search_target = None;
        self.list_scroll.reset();
        self.focus = None;
    }

    pub fn show_section(&mut self, label: &str) {
        if let Some(section) = SECTIONS
            .iter()
            .position(|(_, name, ..)| name.eq_ignore_ascii_case(label))
        {
            self.select_section(section);
        }
    }

    fn select_section(&mut self, section: usize) {
        self.section = section.min(SECTIONS.len() - 1);
        self.list_scroll.reset();
        if SECTIONS[self.section].0 == Section::Import
            && let Some(importer) = &mut self.importer
        {
            importer.mark_hint(HintState::Dismissed);
            importer.scan();
        }
    }

    pub fn pin_sidebar(&mut self, pinned: bool) {
        self.drawer_pinned = pinned;
    }

    pub fn set_importer(&mut self, importer: Importer) {
        self.importer = Some(importer);
    }

    pub fn importer_mut(&mut self) -> Option<&mut Importer> {
        self.importer.as_mut()
    }

    pub fn open_import(&mut self) {
        self.open(Page::Settings);
        self.show_section("Import");
    }

    pub fn quick_import(&mut self, source: usize, mods: &Mods) {
        let options = self.game.to_text();
        if let Some(importer) = &mut self.importer {
            importer.quick(source, &options, &mods.config);
        }
    }

    pub fn pump_icons(&mut self, renderer: &Renderer) {
        self.pump_avatars(renderer);
        self.peakstone.icons.pump(renderer);
        if let Some(importer) = &mut self.importer {
            importer.pump_icons(renderer);
        }
    }

    pub fn poll_import(&mut self, mods: &mut Mods) -> bool {
        let Some(live) = self.importer.as_mut().and_then(Importer::poll) else {
            return false;
        };
        if live.sound_changed {
            self.pending_save = true;
        }
        if let Some(text) = live.options {
            self.game = GameOptions::parse(&text);
            self.game_changed = true;
            self.pending_save = true;
        }
        if let Some(config) = live.config {
            mods.config = config;
            mods.changed();
        }
        live.servers_changed
    }

    pub fn reset_hud_history(&mut self) {
        self.undo.clear();
        self.wheeled = None;
        self.wheel_rest = 0.0;
    }

    fn remember(&mut self, id: &'static str, before: Option<Placement>) {
        self.wheeled = None;
        if self.undo.len() == UNDO_STEPS {
            self.undo.remove(0);
        }
        self.undo.push((id, before));
    }

    pub fn undo(&mut self, mods: &mut Mods) -> bool {
        if self.page != Page::HudEditor {
            return false;
        }
        self.end_drag(mods);
        let Some((id, before)) = self.undo.pop() else {
            return false;
        };
        mods.config.set_placement(id, before);
        mods.save();
        true
    }

    fn end_drag(&mut self, mods: &Mods) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        if mods.config.saved_placement(drag.id) != drag.before {
            self.remember(drag.id, drag.before);
        }
        true
    }

    fn nudge(&mut self, (dx, dy): (f32, f32), mods: &mut Mods) -> bool {
        let Some(id) = self.editor_hover.filter(|_| self.drag.is_none()) else {
            return false;
        };
        let Some(&(_, rect, scale)) = self.elements.iter().find(|(e, ..)| *e == id) else {
            return false;
        };
        let before = mods.config.saved_placement(id);
        let screen = self.editor_screen;
        let placement = Placement {
            scale: before.map_or(scale, |p| p.scale),
            ..hud_mods::placement_at((rect.x + dx, rect.y + dy), rect, screen, scale)
        };
        if before == Some(placement) {
            return true;
        }
        self.remember(id, before);
        mods.config.set_placement(id, Some(placement));
        mods.save();
        let size = (rect.w / scale, rect.h / scale);
        let moved = hud_mods::element_rect(Placement { scale, ..placement }, size, screen);
        if let Some(entry) = self.elements.iter_mut().find(|(e, ..)| *e == id) {
            entry.1 = moved;
        }
        true
    }

    fn commit_nick(&mut self, mods: &mut Mods) {
        let Some(field) = self.nick_edit.take() else {
            return;
        };
        mods.config.set_nick_text(&field.text());
        mods.changed();
    }

    pub fn start_capture(&mut self, index: usize, key: &str) {
        if let Some((slot, _)) = BUILTIN.get(index).and_then(|info| info.setting(key)) {
            self.capture = Some((index, slot, KeyCapture::default()));
        }
    }

    pub fn open_style_picker(&mut self, index: usize, key: &str, mods: &Mods) {
        if let Some((slot, _)) = BUILTIN.get(index).and_then(|info| info.setting(key)) {
            self.open_picker(ColorTarget::Mod(index, slot), mods);
        }
    }

    pub fn capturing(&self) -> bool {
        self.open && self.capture.is_some()
    }

    pub fn cancel_capture(&mut self) {
        self.capture = None;
        self.peakstone.cancel_capture();
    }

    pub fn capture(&mut self, code: Option<i32>, pressed: bool, mods: &mut Mods) -> Outcome {
        let Some((index, slot, mut keys)) = self.capture else {
            return Outcome::default();
        };
        let Some(code) = code.filter(|&code| code != RESERVED_CODE) else {
            return Outcome::default();
        };
        let result = if pressed {
            keys.press(code)
        } else {
            keys.release(code)
        };
        let info = &BUILTIN[index];
        let key = info.settings[slot].key;
        let bind = match result {
            Capture::Waiting => {
                self.capture = Some((index, slot, keys));
                return Outcome::default();
            }
            Capture::Cancel => {
                self.capture = None;
                return Outcome::default();
            }
            Capture::Clear => KeyBind::NONE,
            Capture::Set(bind) => bind,
        };
        self.capture = None;
        mods.config.set_value(info.id, key, SettingValue::Key(bind));
        mods.changed();
        Outcome {
            click: true,
            ..Outcome::default()
        }
    }

    fn slider_value(&self, target: SliderTarget, mods: &Mods) -> f32 {
        let fraction = |v: f32, min: f32, max: f32| ((v - min) / (max - min)).clamp(0.0, 1.0);
        match target {
            SliderTarget::PanelOpacity => mods.config.panel_opacity,
            SliderTarget::Game(slider) => slider.normalize(self.game.get(slider)),
            SliderTarget::Range(i, slot) => {
                let info = &BUILTIN[i];
                let def = &info.settings[slot];
                match (def.kind, mods.config.value(info.id, def.key)) {
                    (SettingKind::Range { min, max, .. }, Some(SettingValue::Number(v))) => {
                        fraction(v, min, max)
                    }
                    _ => 0.0,
                }
            }
            SliderTarget::PackOption(option) => self.shaders.option_fraction(option),
            SliderTarget::Scale(i) => mods.config.placement(BUILTIN[i].id).map_or(0.0, |p| {
                fraction(p.scale, Placement::MIN_SCALE, Placement::MAX_SCALE)
            }),
            SliderTarget::Hue => self.picker.map_or(0.0, |p| p.hsv[0]),
            SliderTarget::Saturation => self.picker.map_or(0.0, |p| p.hsv[1]),
            SliderTarget::Brightness => self.picker.map_or(0.0, |p| p.hsv[2]),
            SliderTarget::Alpha => self.picker.map_or(1.0, |p| p.alpha),
        }
    }

    fn set_slider(&mut self, target: SliderTarget, t: f32, mods: &mut Mods) {
        let t = t.clamp(0.0, 1.0);
        match target {
            SliderTarget::PanelOpacity => mods.config.panel_opacity = (t * 20.0).round() / 20.0,
            SliderTarget::Game(slider) => {
                let value = slider.denormalize(t);
                if self.game.get(slider) != value {
                    self.game.set(slider, value);
                    self.game_changed = true;
                    self.pending_save = true;
                }
                return;
            }
            SliderTarget::Range(i, slot) => {
                let info = &BUILTIN[i];
                let def = &info.settings[slot];
                if let SettingKind::Range { min, max, .. } = def.kind {
                    mods.config.set_value(
                        info.id,
                        def.key,
                        SettingValue::Number(min + (max - min) * t),
                    );
                }
            }
            SliderTarget::PackOption(option) => {
                self.shaders.set_option_fraction(option, t);
                return;
            }
            SliderTarget::Scale(i) => {
                let id = BUILTIN[i].id;
                if let Some(placement) = mods.config.placement(id) {
                    let range = Placement::MAX_SCALE - Placement::MIN_SCALE;
                    let scale = ((Placement::MIN_SCALE + range * t) * 20.0).round() / 20.0;
                    mods.config
                        .set_placement(id, Some(Placement { scale, ..placement }));
                }
            }
            SliderTarget::Hue | SliderTarget::Saturation | SliderTarget::Brightness => {
                let Some(picker) = &mut self.picker else {
                    return;
                };
                let channel = match target {
                    SliderTarget::Hue => 0,
                    SliderTarget::Saturation => 1,
                    _ => 2,
                };
                picker.hsv[channel] = t;
                let picker = *picker;
                self.write_picker(picker, mods);
            }
            SliderTarget::Alpha => {
                let Some(picker) = &mut self.picker else {
                    return;
                };
                picker.alpha = t;
                let picker = *picker;
                self.write_picker(picker, mods);
            }
        }
        mods.sync();
    }

    fn write_picker(&self, picker: Picker, mods: &mut Mods) {
        let alpha = if picker.target.alpha() {
            (picker.alpha * 255.0).round() as u32
        } else {
            0xff
        };
        picker.target.set(hsv_to_rgb(picker.hsv) << 8 | alpha, mods);
    }

    fn drag_slider(&mut self, view: Viewport, mods: &mut Mods) {
        let Some((target, track)) = self.slider else {
            return;
        };
        let (x, _) = self.menu_point(view);
        let t = if track.w > 0.0 {
            (x - track.x) / track.w
        } else {
            0.0
        };
        self.set_slider(target, t, mods);
    }

    fn open_picker(&mut self, target: ColorTarget, mods: &Mods) {
        let anchor = self
            .hits
            .iter()
            .find(|(_, hit)| *hit == Hit::Swatch(target))
            .map_or(Rect::new(0.0, 0.0, 0.0, 0.0), |(rect, _)| *rect);
        let rgba = target.get(mods);
        self.picker = Some(Picker {
            target,
            anchor,
            hsv: rgb_to_hsv(rgba >> 8),
            alpha: (rgba & 0xff) as f32 / 255.0,
        });
    }

    fn gear_rect(rect: Rect) -> Rect {
        Rect::new(
            rect.x + rect.w - EDITOR_GEAR - 1.0,
            rect.y + rect.h - EDITOR_GEAR - 1.0,
            EDITOR_GEAR,
            EDITOR_GEAR,
        )
    }

    fn gear_at(&self, point: (f32, f32)) -> Option<&'static str> {
        self.elements
            .iter()
            .rev()
            .find(|(_, rect, _)| rect.contains(point))
            .filter(|(_, rect, _)| Self::gear_rect(*rect).contains(point))
            .map(|(id, ..)| *id)
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn shows_hud(&self) -> bool {
        self.open && self.page != Page::HudEditor
    }

    pub fn blur_background(&self, mods: &Mods) -> bool {
        self.open && mods.config.hud_editor.blur
    }

    /// Offers only the mods `has` names, their settings and the HUD editor: no store,
    /// locker, general settings, theme, profile or import pages.
    pub fn limit_to(&mut self, has: fn(&str) -> bool) {
        self.only = Some(has);
    }

    fn offers(&self, id: &str) -> bool {
        self.only.is_none_or(|has| has(id))
    }

    pub fn open(&mut self, page: Page) {
        self.open = true;
        self.themes_only = false;
        self.locker_only = false;
        self.locker_from_editor = false;
        self.store_from_title = false;
        self.search.clear();
        self.refresh_mod_search();
        self.settings_search.clear();
        self.filter = 0;
        self.section = 0;
        self.drawer = 0.0;
        self.drawer_hover = false;
        self.anim_tick = None;
        self.center_cursor = true;
        self.show(page);
    }

    pub fn set_wallpaper(&mut self, view: Option<(f32, f32)>) {
        self.wallpaper = view;
    }

    /// The launcher's theme, when the game shows it: its accent and background replace the game's own.
    pub fn set_launcher_look(&mut self, look: Option<std::sync::Arc<crate::launcher_look::Shown>>) {
        self.look = look;
    }

    /// The wallpaper as `(aspect, region, alpha)`: the launcher theme's background or the built-in picture.
    fn wallpaper_part(&self) -> Option<(f32, [f32; 4], f32)> {
        let (aspect, alpha) = self.wallpaper?;
        match &self.look {
            Some(look) => {
                let part = look.background?;
                Some((part.aspect, part.region, alpha))
            }
            None => Some((aspect, mako_render::ui::FULL_REGION, alpha)),
        }
    }

    pub fn open_locker(&mut self) {
        let from_editor = self.open && self.page == Page::HudEditor;
        self.open(Page::Locker);
        self.locker_only = true;
        self.locker_from_editor = from_editor;
        self.center_cursor = false;
    }

    pub fn open_store(&mut self) {
        self.open(Page::Store);
        self.store_from_title = true;
        self.center_cursor = false;
    }

    pub fn open_themes(&mut self) {
        self.open(Page::Settings);
        self.themes_only = true;
        self.theme_share.reset();
        self.center_cursor = false;
    }

    pub fn skip_animation(&mut self) {
        self.hub_tick = None;
        self.anim_tick = None;
    }

    fn animate(&mut self) {
        let now = Instant::now();
        let dt = self
            .anim_tick
            .map(|last| now.saturating_duration_since(last).as_secs_f32());
        self.anim_tick = Some(now);
        self.advance(dt);
    }

    pub fn show_help_now(&mut self) {
        self.help_now = true;
    }

    fn help_visible(&self) -> bool {
        self.help.is_some() && self.help_time >= HELP_DELAY
    }

    fn advance(&mut self, dt: Option<f32>) {
        let target = self.hovered.and_then(help_target);
        if target != self.help {
            self.help = target;
            self.help_time = if self.help_now { HELP_DELAY } else { 0.0 };
        } else if let Some(dt) = dt.filter(|_| target.is_some()) {
            self.help_time += dt;
        }
        let target = if self.drawer_pinned || self.drawer_hover {
            1.0
        } else {
            0.0
        };
        let tab = if self.page == Page::Settings {
            1.0
        } else {
            0.0
        };
        let locker = if self.page == Page::Locker { 1.0 } else { 0.0 };
        let peakstone = if self.page == Page::Peakstone {
            1.0
        } else {
            0.0
        };
        match dt {
            Some(dt) => {
                self.grid_scroll.step(dt);
                self.list_scroll.step(dt);
                self.shaders.pack_scroll.step(dt);
                self.drawer = approach(self.drawer, target, dt / DRAWER_SECONDS);
                self.tab_anim = approach(self.tab_anim, tab, dt / TAB_SECONDS);
                self.locker_anim = approach(self.locker_anim, locker, dt / TAB_SECONDS);
                self.peakstone_anim = approach(self.peakstone_anim, peakstone, dt / TAB_SECONDS);
                self.step_menu_clock(dt);
                if self.page == Page::Store && self.store_view == StoreView::Home {
                    self.store_slide_time += dt;
                    if self.store_slide_time >= shop::SLIDE_SECONDS {
                        self.store_slide_time = 0.0;
                        self.store_slide = self.store_slide.wrapping_add(1);
                    }
                }
                if locker > 0.0 && self.locker_drag.is_none() {
                    self.locker_yaw = (self.locker_yaw + dt * locker::SPIN_DEGREES) % 360.0;
                }
            }
            None => {
                self.grid_scroll.finish();
                self.list_scroll.finish();
                self.shaders.pack_scroll.finish();
                self.drawer = target;
                self.tab_anim = tab;
                self.locker_anim = locker;
                self.peakstone_anim = peakstone;
            }
        }
    }

    fn shop_frame(&self) -> bool {
        self.locker_only || matches!(self.page, Page::Store | Page::Locker)
    }

    fn has_sidebar(&self) -> bool {
        self.open && !self.themes_only && self.page != Page::HudEditor && !self.shop_frame()
    }

    fn drawer_amount(&self) -> f32 {
        smoothstep(self.drawer)
    }

    fn hub_fade(&mut self) -> f32 {
        let target = if self.drag.is_some() {
            HUB_WHILE_DRAGGING
        } else {
            1.0
        };
        let now = Instant::now();
        let step = self.hub_tick.map_or(1.0, |last| {
            now.saturating_duration_since(last).as_secs_f32() / HUB_FADE_SECONDS
                * (1.0 - HUB_WHILE_DRAGGING)
        });
        self.hub_tick = Some(now);
        self.hub_opacity = if self.hub_opacity > target {
            (self.hub_opacity - step).max(target)
        } else {
            (self.hub_opacity + step).min(target)
        };
        self.hub_opacity
    }

    fn claim_code(&mut self) {
        if crate::cosmetics::request_claim(&self.claim_text) {
            self.claim.clear();
            self.claim_text.clear();
        }
    }

    fn clear_claim(&mut self) {
        self.claim.clear();
        self.claim_text.clear();
        if matches!(crate::cosmetics::claim(), Claim::Done(_) | Claim::Failed(_)) {
            crate::cosmetics::set_claim(Claim::Idle);
        }
    }

    pub fn set_crosshair_editor(&mut self, editor: bool) {
        self.crosshair_editor = editor;
    }

    pub fn show(&mut self, page: Page) {
        self.crosshair_editor = false;
        if page == Page::Store {
            self.clear_claim();
            self.reset_store();
        }
        if !matches!(page, Page::Mod(_)) {
            self.from_editor = false;
        }
        if page != Page::Store {
            self.store_from_title = false;
            self.store_from_tab = false;
        }
        self.page = page;
        self.shaders.leave_options();
        self.shaders.reveal_pack = true;
        self.search_target = None;
        self.from_settings_search = false;
        self.focus = None;
        self.drag = None;
        self.locker_drag = None;
        if page == Page::Peakstone {
            self.open_peakstone();
        }
        if page == Page::Locker {
            self.locker_pick = crate::cosmetics::effective();
            self.locker_yaw = locker::START_YAW;
            self.locker_tab = 0;
            self.locker_hat = crate::model_cosmetics::hat();
        }
        self.hub_opacity = 1.0;
        self.hub_tick = None;
        self.paint_grid = None;
        self.stroke = None;
        self.picker = None;
        self.slider = None;
        self.cancel_capture();
        self.profiles.reset();
        self.list_scroll.reset();
        self.hits.clear();
        self.hovered = None;
        self.pressed = None;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.drag = None;
        self.paint_grid = None;
        self.stroke = None;
        self.picker = None;
        self.slider = None;
        self.cancel_capture();
        self.nick_edit = None;
        self.profiles.reset();
        self.from_editor = false;
        self.center_cursor = false;
        self.hits.clear();
    }

    fn hit_at(&self, point: (f32, f32)) -> Option<Hit> {
        self.hits
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains(point))
            .map(|&(_, hit)| hit)
    }

    fn menu_point(&self, view: Viewport) -> (f32, f32) {
        let s = view.menu_scale();
        (self.cursor.0 / s, self.cursor.1 / s)
    }

    fn gui_point(&self, view: Viewport) -> (f32, f32) {
        let s = view.gui();
        (self.cursor.0 / s, self.cursor.1 / s)
    }

    pub fn cursor(&mut self, x: f32, y: f32, view: Viewport, mods: &mut Mods, frame: &HudFrame) {
        self.cursor = (x, y);
        self.drawer_hover = self.has_sidebar() && self.rail.contains(self.menu_point(view));
        if let Some((from, yaw)) = self.locker_drag {
            self.locker_yaw = yaw - (x - from) / view.menu_scale() * locker::DRAG_DEGREES;
            return;
        }
        self.paint(view, mods);
        if self.slider.is_some() {
            self.drag_slider(view, mods);
            return;
        }
        let Some(drag) = self.drag else {
            return;
        };
        let screen = view.gui_size();
        self.editor_layout(view, mods, frame);
        let Some(&(_, rect, scale)) = self.elements.iter().find(|(id, ..)| *id == drag.id) else {
            return;
        };
        let (gx, gy) = self.gui_point(view);
        let grab = match drag.kind {
            DragKind::Move { grab } => grab,
            DragKind::Resize {
                corner,
                anchor,
                unit,
            } => {
                let base = view.gui();
                let (min, max) = scale_bounds(base);
                let wanted = ((gx - anchor.0).abs() / unit.0).max((gy - anchor.1).abs() / unit.1);
                let next = hud_mods::snapped_scale(wanted.clamp(min, max), base).clamp(min, max);
                let (w, h) = (unit.0 * next, unit.1 * next);
                let x = if corner.left() {
                    anchor.0 - w
                } else {
                    anchor.0
                };
                let y = if corner.top() { anchor.1 - h } else { anchor.1 };
                let placement = hud_mods::placement_at((x, y), Rect::new(x, y, w, h), screen, next);
                mods.config.set_placement(drag.id, Some(placement));
                return;
            }
        };
        let top_left = (gx - grab.0, gy - grab.1);
        let mut placement = hud_mods::placement_at(top_left, rect, screen, scale);
        let mut guides = (None, None);
        let settings = mods.config.hud_editor;
        if settings.snap || settings.guides {
            let radius = 8.0 / view.gui();
            let others = self
                .elements
                .iter()
                .filter(|(id, ..)| *id != drag.id)
                .map(|&(_, r, _)| r)
                .collect::<Vec<_>>();
            let mut pixel = top_left;
            let mut by_mod = (false, false);
            if let Some((anchor, line)) = snap_axis(top_left.0, rect.w, screen.0, radius) {
                if settings.snap {
                    placement.x = anchor;
                }
                guides.0 = Some(line);
            } else if let Some((x, line)) = snap_to_others(
                top_left.0,
                rect.w,
                others.iter().map(|r| (r.x, r.w)),
                radius,
            ) {
                pixel.0 = x;
                by_mod.0 = true;
                guides.0 = Some(line);
            }
            if let Some((anchor, line)) = snap_axis(top_left.1, rect.h, screen.1, radius) {
                if settings.snap {
                    placement.y = anchor;
                }
                guides.1 = Some(line);
            } else if let Some((y, line)) = snap_to_others(
                top_left.1,
                rect.h,
                others.iter().map(|r| (r.y, r.h)),
                radius,
            ) {
                pixel.1 = y;
                by_mod.1 = true;
                guides.1 = Some(line);
            }
            if settings.snap && (by_mod.0 || by_mod.1) {
                let snapped = hud_mods::placement_at(pixel, rect, screen, scale);
                if by_mod.0 {
                    placement.x = snapped.x;
                }
                if by_mod.1 {
                    placement.y = snapped.y;
                }
            }
        }
        self.drag = Some(Drag { guides, ..drag });
        mods.config.set_placement(drag.id, Some(placement));
    }

    fn paint_cell(&self, view: Viewport) -> Option<(usize, usize)> {
        let grid = self.paint_grid?;
        let point = self.menu_point(view);
        if !grid.contains(point) {
            return None;
        }
        let cell = grid.w / CROSSHAIR_GRID as f32;
        Some((
            ((point.0 - grid.x) / cell) as usize,
            ((point.1 - grid.y) / cell) as usize,
        ))
    }

    fn paint(&mut self, view: Viewport, mods: &mut Mods) {
        let cell = self.paint_cell(view);
        let Some(stroke) = &mut self.stroke else {
            return;
        };
        let previous = std::mem::replace(&mut stroke.previous, cell);
        let Some((x, y)) = cell else { return };
        let (from_x, from_y) = previous.unwrap_or((x, y));
        let (dx, dy) = (x as i32 - from_x as i32, y as i32 - from_y as i32);
        let steps = dx.abs().max(dy.abs()).max(1);
        let mut pixels = Crosshair::from_config(&mods.config).pixels();
        for step in 0..=steps {
            let px = (from_x as f32 + dx as f32 * step as f32 / steps as f32).round();
            let py = (from_y as f32 + dy as f32 * step as f32 / steps as f32).round();
            pixels.set(px as usize, py as usize, stroke.button == MouseButton::Left);
        }
        if mods.config.crosshair_pixels() != Some(pixels) {
            mods.config.set_crosshair_pixels(Some(pixels));
            mods.sync();
        }
    }

    fn editor_layout(&mut self, view: Viewport, mods: &Mods, frame: &HudFrame) {
        let editing = HudFrame {
            sample: true,
            ..*frame
        };
        self.editor_screen = view.gui_size();
        hud_mods::layout(
            &mods.config,
            |id| self.only.is_none_or(|has| has(id)) && mods.active(id),
            &editing,
            (self.editor_screen, view.gui()),
            &mut self.elements,
        );
        peakstone_mods::layout(
            &mods.config,
            &self.peakstone_areas,
            (self.editor_screen, view.gui()),
            &mut self.elements,
        );
    }

    /// The Peakstone mods' HUD areas from the last frame, so the HUD editor can place them.
    pub fn set_peakstone_areas(&mut self, areas: &[Area]) {
        self.peakstone_areas.clear();
        self.peakstone_areas.extend_from_slice(areas);
    }

    fn element_name(&self, id: &str) -> Option<&'static str> {
        mako_mods::find(id).map(|info| info.name).or_else(|| {
            self.peakstone_areas
                .iter()
                .find(|area| area.id == id)
                .map(|area| area.name)
        })
    }

    fn hub_blocks(&self, view: Viewport) -> bool {
        let menu = view.menu_scale();
        let size = (view.width as f32 / menu, view.height as f32 / menu);
        let Some(&(button, _)) = editor_hub_buttons(size).iter().find(|(rect, hit)| {
            (self.only.is_none() || *hit == Hit::EditorMods) && rect.contains(self.menu_point(view))
        }) else {
            return false;
        };
        let point = self.gui_point(view);
        let Some(&(_, rect, _)) = self
            .elements
            .iter()
            .rev()
            .find(|(_, r, _)| r.contains(point))
        else {
            return true;
        };
        let k = view.gui() / menu;
        let (x0, y0, x1, y1) = (
            rect.x * k,
            rect.y * k,
            (rect.x + rect.w) * k,
            (rect.y + rect.h) * k,
        );
        let inside = x0 >= button.x
            && y0 >= button.y
            && x1 <= button.x + button.w
            && y1 <= button.y + button.h;
        !inside
    }

    fn element_at(
        &mut self,
        view: Viewport,
        mods: &Mods,
        frame: &HudFrame,
    ) -> Option<(&'static str, Rect, f32)> {
        self.editor_layout(view, mods, frame);
        let point = self.gui_point(view);
        self.elements
            .iter()
            .rev()
            .find(|(_, rect, _)| rect.contains(point))
            .copied()
    }

    fn handle_at(&self, point: (f32, f32)) -> Option<(&'static str, Rect, Corner)> {
        self.elements.iter().rev().find_map(|&(id, rect, _)| {
            Corner::ALL
                .into_iter()
                .find(|corner| corner.handle(rect).contains(point))
                .map(|corner| (id, rect, corner))
        })
    }

    pub fn press(
        &mut self,
        button: MouseButton,
        view: Viewport,
        mods: &mut Mods,
        frame: &HudFrame,
    ) -> Outcome {
        self.finish_edit(mods);
        self.commit_nick(mods);
        if self.paint_cell(view).is_some()
            && matches!(button, MouseButton::Left | MouseButton::Right)
        {
            self.stroke = Some(Stroke {
                button,
                previous: None,
            });
            self.paint(view, mods);
            return Outcome::default();
        }
        let hit = self.hit_at(self.menu_point(view));
        let editor_first = self.page == Page::HudEditor && {
            self.editor_layout(view, mods, frame);
            hit.is_none() || !self.hub_blocks(view)
        };
        if button == MouseButton::Left {
            self.pressed = hit.filter(|hit| hit.pressable() && !editor_first);
            if hit != Some(Hit::Pack(pack_options::PackHit::Search)) {
                self.shaders.unfocus_search();
            }
        }
        if editor_first && button == MouseButton::Left {
            self.editor_layout(view, mods, frame);
            let gear = self.gear_at(self.gui_point(view));
            let page = gear.and_then(|id| {
                if id.starts_with(mako_mods::PEAKSTONE_PREFIX) {
                    return Some(Page::Peakstone);
                }
                BUILTIN.iter().position(|info| info.id == id).map(Page::Mod)
            });
            if let Some(page) = page {
                self.show(page);
                self.from_editor = true;
                return Outcome {
                    click: true,
                    ..Outcome::default()
                };
            }
        }
        if self.picker.is_some() && self.page != Page::HudEditor {
            let inside = match hit {
                Some(Hit::Picker) => true,
                Some(Hit::Slider(target)) => matches!(
                    target,
                    SliderTarget::Hue
                        | SliderTarget::Saturation
                        | SliderTarget::Brightness
                        | SliderTarget::Alpha
                ),
                Some(Hit::Preset(target, _)) => self.picker.is_some_and(|p| p.target == target),
                _ => false,
            };
            if !inside {
                self.picker = None;
                return Outcome::default();
            }
        }
        if button == MouseButton::Left
            && let Some(Hit::Slider(target)) = hit
            && let Some(&(track, _)) = self
                .hits
                .iter()
                .rev()
                .find(|(_, h)| *h == Hit::Slider(target))
        {
            self.slider = Some((target, track));
            self.drag_slider(view, mods);
            return Outcome {
                click: true,
                ..Outcome::default()
            };
        }
        if editor_first {
            let point = self.gui_point(view);
            if button == MouseButton::Left
                && let Some((id, rect, corner)) = self.handle_at(point)
                && let Some(&(.., scale)) = self.elements.iter().find(|(e, ..)| *e == id)
            {
                self.drag = Some(Drag {
                    id,
                    kind: DragKind::Resize {
                        corner,
                        anchor: corner.opposite(rect),
                        unit: (rect.w / scale, rect.h / scale),
                    },
                    guides: (None, None),
                    before: mods.config.saved_placement(id),
                });
                return Outcome::default();
            }
            let Some((id, rect, _)) = self.element_at(view, mods, frame) else {
                return Outcome::default();
            };
            match button {
                MouseButton::Left => {
                    self.drag = Some(Drag {
                        id,
                        kind: DragKind::Move {
                            grab: (point.0 - rect.x, point.1 - rect.y),
                        },
                        guides: (None, None),
                        before: mods.config.saved_placement(id),
                    });
                }
                MouseButton::Right => {
                    let before = mods.config.saved_placement(id);
                    mods.config.set_placement(id, None);
                    if before.is_some() {
                        self.remember(id, before);
                    }
                    mods.save();
                    return Outcome {
                        click: true,
                        ..Outcome::default()
                    };
                }
                _ => {}
            }
            return Outcome::default();
        }
        if button == MouseButton::Right
            && let Some(Help::Mod(index)) = hit.and_then(help_target)
            && self.page == Page::Mods
        {
            self.focus = None;
            self.show(Page::Mod(index));
            return Outcome {
                click: true,
                ..Outcome::default()
            };
        }
        if button == MouseButton::Right
            && let Some(Help::Pack(pack_options::PackHelp::Option(option))) =
                hit.and_then(help_target)
        {
            return Outcome {
                click: self.shaders.reset_option(option),
                ..Outcome::default()
            };
        }
        if button != MouseButton::Left {
            return Outcome::default();
        }
        self.focus = None;
        if self.profile_outside(hit) {
            return Outcome::default();
        }
        match hit {
            Some(hit) => self.activate(hit, 1, mods),
            None => Outcome::default(),
        }
    }

    pub fn release(&mut self, button: MouseButton, mods: &mut Mods) {
        if button == MouseButton::Left {
            self.pressed = None;
            self.locker_drag = None;
        }
        if self
            .stroke
            .as_ref()
            .is_some_and(|stroke| stroke.button == button)
        {
            self.finish_edit(mods);
        }
        if button == MouseButton::Left && (self.end_drag(mods) | self.slider.take().is_some()) {
            mods.save();
        }
    }

    pub fn finish_edit(&mut self, mods: &Mods) {
        let moved = self.end_drag(mods);
        let painted = self.stroke.take().is_some();
        let slid = self.slider.take().is_some();
        if moved || painted || slid {
            mods.save();
        }
    }

    pub fn scroll(
        &mut self,
        delta: MouseScrollDelta,
        fast: bool,
        view: Viewport,
        mods: &mut Mods,
        frame: &HudFrame,
    ) {
        let (amount, direct) = match delta {
            MouseScrollDelta::LineDelta(_, y) => (y * LINE_STEP, false),
            MouseScrollDelta::PixelDelta(p) => (p.y as f32 / view.menu_scale(), true),
        };
        let wheel = |scroll: &mut SmoothScroll| {
            scroll.by(-amount);
            if direct {
                scroll.finish();
            }
        };
        match self.page {
            Page::Mods => wheel(&mut self.grid_scroll),
            Page::HudEditor => {
                self.wheel_rest += wheel_lines(delta);
                let notches = self.wheel_rest.trunc();
                if notches == 0.0 {
                    return;
                }
                self.wheel_rest -= notches;
                let Some((id, rect, scale)) = self.element_at(view, mods, frame) else {
                    return;
                };
                let step = if fast { 0.10 } else { 0.01 };
                let (min, max) = scale_bounds(view.gui());
                let wanted = scale + step * notches.signum();
                let next = hud_mods::snapped_scale(wanted, view.gui()).clamp(min, max);
                if (next - scale).abs() < f32::EPSILON {
                    return;
                }
                let before = mods.config.saved_placement(id);
                if self.wheeled != Some(id) {
                    self.remember(id, before);
                    self.wheeled = Some(id);
                }
                let placement = before.unwrap_or_else(|| {
                    hud_mods::placement_at((rect.x, rect.y), rect, view.gui_size(), scale)
                });
                mods.config.set_placement(
                    id,
                    Some(Placement {
                        scale: next,
                        ..placement
                    }),
                );
                mods.save();
            }
            Page::Mod(_) | Page::Settings => {
                let over = self.hit_at(self.menu_point(view));
                let packs = matches!(over, Some(Hit::ShaderList | Hit::ShaderPack(_)));
                if packs && self.shaders.pack_scroll.max() > 0.0 {
                    wheel(&mut self.shaders.pack_scroll);
                } else {
                    wheel(&mut self.list_scroll);
                }
                self.picker = None;
            }
            Page::Locker | Page::Peakstone => wheel(&mut self.list_scroll),
            Page::Store => wheel(&mut self.list_scroll),
        }
    }

    fn back(&mut self) -> Outcome {
        if self.picker.take().is_some() {
            return Outcome::default();
        }
        if self.page == Page::Store && self.store_back() {
            return Outcome::default();
        }
        if self.pack_options_back() {
            return Outcome::default();
        }
        if self.themes_only {
            self.close();
            return Outcome {
                closed: true,
                ..Outcome::default()
            };
        }
        if self.locker_only {
            if self.page == Page::Store {
                self.show(Page::Locker);
            } else if self.locker_from_editor {
                self.locker_only = false;
                self.locker_from_editor = false;
                self.show(Page::HudEditor);
            } else {
                self.close();
                return Outcome {
                    closed: true,
                    ..Outcome::default()
                };
            }
            return Outcome::default();
        }
        match self.page {
            Page::Mods if !self.search.is_empty() => {
                self.search.clear();
                self.refresh_search();
            }
            Page::Settings if !self.settings_search.edit.is_empty() => self.clear_settings_search(),
            Page::HudEditor | Page::Mods => {
                self.close();
                return Outcome {
                    closed: true,
                    ..Outcome::default()
                };
            }
            Page::Mod(_) if self.from_editor => self.show(Page::HudEditor),
            Page::Mod(_) if self.from_settings_search => self.show(Page::Settings),
            Page::Store if self.store_from_title => {
                self.close();
                return Outcome {
                    closed: true,
                    ..Outcome::default()
                };
            }
            Page::Store if self.store_from_tab => self.show(Page::Mods),
            Page::Store => self.show(Page::HudEditor),
            Page::Mod(_) | Page::Settings | Page::Locker | Page::Peakstone => self.show(Page::Mods),
        }
        Outcome::default()
    }

    pub fn key(
        &mut self,
        code: KeyCode,
        text: Option<&str>,
        shift: bool,
        mods: &mut Mods,
    ) -> Outcome {
        if self.profile_key(code, text, mods) {
            return Outcome::default();
        }
        if let Some(field) = self.nick_edit.as_mut() {
            match (code, text) {
                (KeyCode::Backspace, _) => {
                    field.backspace();
                    return Outcome::default();
                }
                (KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Escape, _) => {
                    self.commit_nick(mods);
                    return Outcome::default();
                }
                (_, Some(typed)) => {
                    field.type_text(typed);
                    return Outcome::default();
                }
                _ => self.commit_nick(mods),
            }
        }
        self.finish_edit(mods);
        if self.shaders.search_focused() && self.pack_search_key(code, text) {
            return Outcome::default();
        }
        let focusable: Vec<Hit> = self
            .hits
            .iter()
            .map(|&(_, h)| h)
            .filter(|h| h.focusable())
            .collect();
        let step = |focus: Option<usize>, delta: isize| -> Option<usize> {
            if focusable.is_empty() {
                return None;
            }
            let len = focusable.len() as isize;
            let current = focus.map_or(if delta > 0 { -1 } else { 0 }, |f| f as isize);
            Some((current + delta).rem_euclid(len) as usize)
        };
        let wide = if self.page == Page::Mods {
            CARD_FOCUS * self.columns.max(1) as isize
        } else {
            1
        };
        if self.page == Page::HudEditor {
            let step = if shift { 10.0 } else { 1.0 };
            let delta = match code {
                KeyCode::ArrowLeft => Some((-step, 0.0)),
                KeyCode::ArrowRight => Some((step, 0.0)),
                KeyCode::ArrowUp => Some((0.0, -step)),
                KeyCode::ArrowDown => Some((0.0, step)),
                _ => None,
            };
            if delta.is_some_and(|delta| self.nudge(delta, mods)) {
                return Outcome::default();
            }
        }
        match code {
            KeyCode::ShiftRight => {
                self.close();
                return Outcome {
                    closed: true,
                    ..Outcome::default()
                };
            }
            KeyCode::Escape => return self.back(),
            KeyCode::ArrowRight | KeyCode::Tab => self.focus = step(self.focus, 1),
            KeyCode::ArrowLeft => self.focus = step(self.focus, -1),
            KeyCode::ArrowDown => self.focus = step(self.focus, wide),
            KeyCode::ArrowUp => self.focus = step(self.focus, -wide),
            KeyCode::Enter | KeyCode::NumpadEnter
                if self.page == Page::Store
                    && self.store_field != StoreField::Search
                    && (self.focus.is_none() || !self.claim_text.is_empty()) =>
            {
                self.claim_code();
            }
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let Some(hit) = self.focus.and_then(|f| focusable.get(f).copied()) else {
                    return Outcome::default();
                };
                let hit = match hit {
                    Hit::Toggle(i) if shift => Hit::Gear(i),
                    other => other,
                };
                let keep = self.focus;
                let page = self.page;
                let outcome = self.activate(hit, 1, mods);
                if self.page == page {
                    self.focus = keep;
                }
                return outcome;
            }
            KeyCode::Backspace if matches!(self.page, Page::Mods | Page::Settings) => {
                if self
                    .search_editor()
                    .is_some_and(|edit| edit.backspace(false))
                {
                    self.refresh_search();
                }
                self.focus = None;
            }
            KeyCode::Backspace if self.page == Page::Store => {
                if self.store_field == StoreField::Search {
                    if self.store_search.backspace(false) {
                        self.refresh_store_search();
                    }
                } else if self.claim.backspace(false) {
                    self.claim_text = self.claim.text();
                }
                self.focus = None;
            }
            KeyCode::Backspace if matches!(self.page, Page::Mod(_)) => return self.back(),
            _ => {
                if self.page == Page::Store
                    && let Some(text) = text
                {
                    if self.store_field == StoreField::Search {
                        if self.store_search.insert(text) {
                            self.refresh_store_search();
                        }
                    } else if self.claim.insert(text) {
                        self.store_field = StoreField::Code;
                        self.claim_text = self.claim.text();
                        self.focus = None;
                    }
                }
                if let Some(text) = text
                    && self.search_editor().is_some_and(|edit| edit.insert(text))
                {
                    self.refresh_search();
                }
            }
        }
        if let Some(Hit::ShaderPack(row)) = self.focus.and_then(|f| focusable.get(f).copied()) {
            self.shaders.reveal_row(row);
        }
        if let Some(Hit::Toggle(i) | Hit::Gear(i) | Hit::Favorite(i)) =
            self.focus.and_then(|f| focusable.get(f).copied())
            && let Some(position) = self.visible.iter().position(|&v| v == i)
        {
            let top = (position / self.columns.max(1)) as f32 * (CARD_H + GAP);
            self.grid_scroll.reveal(top, top + CARD_H, self.grid_view);
        }
        Outcome::default()
    }

    pub fn edit_search(
        &mut self,
        key: EditKey,
        word: bool,
        select: bool,
        clipboard: &mut dyn Clipboard,
    ) -> bool {
        if self.shaders.search_focused() {
            self.edit_pack_search(key, word, select, clipboard);
            return true;
        }
        if !matches!(
            self.page,
            Page::Mods | Page::Peakstone | Page::Store | Page::Settings
        ) || self.nick_edit.is_some()
            || self.profiles.editing()
            || self.capture.is_some()
        {
            return false;
        }
        if matches!(key, EditKey::Left | EditKey::Right) && !word && !select {
            return false;
        }
        if self.page == Page::Store {
            if self.store_field == StoreField::Search {
                if self.store_search.apply(key, word, select, clipboard) {
                    self.refresh_store_search();
                }
            } else if self.claim.apply(key, word, select, clipboard) {
                self.claim_text = self.claim.text();
            }
        } else {
            let Some(edit) = self.search_editor() else {
                return false;
            };
            if edit.apply(key, word, select, clipboard) {
                self.refresh_search();
            }
        }
        true
    }

    fn activate(&mut self, hit: Hit, delta: i8, mods: &mut Mods) -> Outcome {
        let mut outcome = Outcome {
            click: true,
            ..Outcome::default()
        };
        match hit {
            Hit::Backdrop
            | Hit::Search
            | Hit::Card(usize::MAX)
            | Hit::Picker
            | Hit::Drawer
            | Hit::Help(_)
            | Hit::ShaderList
            | Hit::Slider(_) => outcome.click = false,
            Hit::SearchClear => self.clear_settings_search(),
            Hit::SearchResult(target) => match target {
                settings_search::Target::Section(section)
                | settings_search::Target::Row(section, _) => {
                    self.clear_settings_search();
                    self.select_section(section);
                    self.search_target = Some(target);
                }
                settings_search::Target::Mod(index, _) => {
                    self.show(Page::Mod(index));
                    self.crosshair_editor = false;
                    self.from_settings_search = true;
                    self.search_target = Some(target);
                }
            },
            Hit::SidebarPin => self.drawer_pinned = !self.drawer_pinned,
            Hit::Shop => self.show(Page::Store),
            Hit::Locker => self.open_locker(),
            Hit::TabLocker => {
                self.locker_only = true;
                self.show(Page::Locker);
            }
            Hit::TabPeakstone => self.show(Page::Peakstone),
            Hit::PeakstoneReload
            | Hit::PeakstoneFolder
            | Hit::PeakstoneToggle(_)
            | Hit::PeakstoneRemove(_)
            | Hit::PeakstoneInstall(_)
            | Hit::PeakstoneBind(..) => self.peakstone_hit(hit),
            Hit::TabStore => {
                if self.page != Page::Store {
                    let from_hud_editor = self.page == Page::HudEditor;
                    self.show(Page::Store);
                    self.store_from_tab = !self.locker_only && !from_hud_editor;
                }
            }
            Hit::StoreSection => {}
            Hit::ClaimField => {
                self.store_field = StoreField::Code;
                outcome.click = false;
            }
            Hit::StoreSearch => {
                self.store_field = StoreField::Search;
                outcome.click = false;
            }
            Hit::StoreSearchClear => {
                self.store_search.clear();
                self.refresh_store_search();
            }
            Hit::StoreSort => {
                self.store_sort = self.store_sort.next();
                self.list_scroll.reset();
            }
            Hit::StoreCard(i) => self.open_store_item(i),
            Hit::StoreTab(n) => {
                self.enter_store(match n {
                    0 => StoreView::Home,
                    1 => StoreView::Explore,
                    2 => StoreView::Collections,
                    _ => StoreView::Creators,
                });
            }
            Hit::StoreCoins => self.enter_store(StoreView::Coins),
            Hit::StoreSlide(n) => {
                self.store_slide = n;
                self.store_slide_time = 0.0;
            }
            Hit::StoreCreator(n) => self.enter_store(StoreView::Creator(n)),
            Hit::StoreCollection(n) => self.enter_store(StoreView::Collection(n)),
            Hit::StoreLink(creator, link) => shop::open_creator_link(creator, link),
            Hit::StoreJoin => shop::open_discord(),
            Hit::StoreChip(n) => {
                self.store_chip = n;
                self.list_scroll.reset();
            }
            Hit::StoreCategory(chip) => {
                self.store_chip = chip;
                self.enter_store(StoreView::Explore);
            }
            Hit::StoreBack => {
                self.store_back();
            }
            Hit::StoreBuy(i) => self.buy_store_item(i),
            Hit::StoreBuyCancel => self.cancel_store_buy(),
            Hit::StoreAll => self.enter_store(StoreView::Explore),
            Hit::PreviewZoom(step) => {
                self.store_zoom = (self.store_zoom + f32::from(step) * 0.2).clamp(0.6, 1.8);
            }
            Hit::PreviewReset => self.reset_store_preview(),
            Hit::LockerTab(n) => {
                self.set_locker_tab(n);
                self.list_scroll.reset();
            }
            Hit::Hat(n) => {
                let key = n.checked_sub(1).and_then(|at| {
                    crate::model_cosmetics::items()
                        .get(at)
                        .map(|m| m.item.clone())
                });
                self.locker_hat = key.clone();
                if key.as_deref().is_none_or(locker::hat_unlocked) {
                    crate::model_cosmetics::set_hat(key.as_deref());
                    self.pending_save = true;
                }
            }
            Hit::LockerStage => {
                self.locker_drag = Some((self.cursor.0, self.locker_yaw));
                outcome.click = false;
            }
            Hit::Cape(choice) => {
                self.locker_pick = choice;
                if locker::cape_action(choice, crate::cosmetics::owned().as_ref())
                    == locker::CapeAction::Equip
                {
                    crate::cosmetics::set(choice);
                    self.pending_save = true;
                }
            }
            Hit::CapeButton(choice) => {
                self.locker_pick = choice;
                match locker::cape_action(choice, crate::cosmetics::owned().as_ref()) {
                    locker::CapeAction::Equip => {
                        crate::cosmetics::set(choice);
                        self.pending_save = true;
                    }
                    locker::CapeAction::Store => {
                        self.show(Page::Store);
                        let at = crate::store::items()
                            .iter()
                            .position(|item| item.cape == Some(choice));
                        if let Some(at) = at {
                            self.open_store_item(at);
                        }
                    }
                    locker::CapeAction::Nothing => {}
                }
            }
            Hit::StoreEquip(i) => {
                let items = crate::store::items();
                if let Some(cape) = items
                    .get(i)
                    .filter(|item| item.owned())
                    .and_then(|item| item.cape)
                {
                    let next = if crate::cosmetics::current() == cape {
                        CapeChoice::NONE
                    } else {
                        cape
                    };
                    crate::cosmetics::set(next);
                    outcome.save_settings = true;
                } else if let Some(hat) = i
                    .checked_sub(items.len())
                    .and_then(|at| crate::model_cosmetics::items().get(at).cloned())
                    .filter(|hat| {
                        crate::cosmetics::owned().is_some_and(|owned| owned.has(&hat.item))
                    })
                {
                    let worn = crate::model_cosmetics::hat().is_some_and(|now| now == hat.item);
                    crate::model_cosmetics::set_hat(if worn { None } else { Some(&*hat.item) });
                    outcome.save_settings = true;
                }
            }
            Hit::ClaimSend => self.claim_code(),
            Hit::Redeem => {
                if self.page != Page::Store {
                    self.show(Page::Store);
                }
                self.store_field = StoreField::Code;
            }
            Hit::Section(n) => {
                if self.page != Page::Settings {
                    self.show(Page::Settings);
                }
                self.clear_settings_search();
                self.select_section(n);
            }
            Hit::PerfPreset(preset) => {
                self.game.apply_preset(preset);
                self.game_changed = true;
                self.pending_save = true;
            }
            Hit::Flag(flag) => {
                flag.flip(&mut self.game);
                self.game_changed = true;
                self.pending_save = true;
            }
            Hit::Cycle(cycle, direction) => {
                if direction * delta < 0 {
                    cycle.previous(&mut self.game);
                } else {
                    cycle.next(&mut self.game);
                }
                self.game_changed = true;
                self.pending_save = true;
            }
            Hit::WallpaperMode(mode) => {
                mods.config.wallpaper = mode;
                mods.save();
            }
            Hit::LauncherTheme(on) => {
                mods.config.launcher_theme = on;
                mods.config.set_theme_file(None);
                mods.save();
            }
            Hit::EditTheme => {
                let applied = mods
                    .config
                    .theme_file()
                    .and_then(|name| Some(themes_dir(mods)?.join(name)));
                let opened = crate::theme_studio::open(applied.clone());
                self.studio_note = Some(match &opened {
                    Ok(()) => "The Theme Studio opens in its own window. Saved themes show here by themselves."
                        .to_string(),
                    Err(message) => message.clone(),
                });
                // Saving there picks the theme in the launcher, so it shows here too. An applied theme file stays:
                // saved under its own name, it shows again by itself. Only when the studio really opened.
                if opened.is_ok() && applied.is_none() {
                    mods.config.launcher_theme = true;
                    mods.save();
                }
            }
            Hit::ButtonStyle(style) => {
                mods.config.button_style = style;
                mods.save();
            }
            Hit::Preset(target, n) => {
                let color = ACCENTS[n.min(ACCENTS.len() - 1)];
                let alpha = target.get(mods) & 0xff;
                target.set(color << 8 | alpha, mods);
                if let Some(picker) = &mut self.picker {
                    picker.hsv = rgb_to_hsv(color);
                }
                mods.changed();
            }
            Hit::Swatch(target) => {
                if self.picker.is_some_and(|p| p.target == target) {
                    self.picker = None;
                } else {
                    self.open_picker(target, mods);
                }
            }
            Hit::KeyChip(i, slot) => {
                self.capture = Some((i, slot, KeyCapture::default()));
            }
            Hit::Profile(action) => {
                self.profile_action(action, mods);
                outcome.click = !matches!(
                    action,
                    profiles::ProfileHit::Panel | profiles::ProfileHit::Name
                );
            }
            Hit::ThemeShare(action) => self.theme_action(action, mods),
            Hit::ShaderPack(row) => self.pick_shader_pack(row, mods),
            Hit::ShaderReload => self.reload_shaders(),
            Hit::Pack(hit) => self.pack_options_hit(hit, delta, mods),
            Hit::NickField => {
                let text = codes_to_ampersand(mods.config.nick_text());
                self.nick_edit = Some(Field::new(&text, MAX_NICK_CHARS));
            }
            Hit::Close => {
                self.close();
                outcome.closed = true;
            }
            Hit::TabMods | Hit::EditorMods => self.show(Page::Mods),
            Hit::EditorBlur | Hit::EditorGuides | Hit::EditorSnap => {
                let settings = &mut mods.config.hud_editor;
                let option = match hit {
                    Hit::EditorBlur => &mut settings.blur,
                    Hit::EditorGuides => &mut settings.guides,
                    _ => &mut settings.snap,
                };
                *option = !*option;
                mods.save();
            }
            Hit::TabSettings => self.show(Page::Settings),
            Hit::Theme(theme) => {
                mods.config.menu_theme = theme;
                // A built-in theme is a choice of look: the launcher's theme and an applied theme file step aside.
                mods.config.launcher_theme = false;
                mods.config.set_theme_file(None);
                mods.save();
            }
            Hit::EditHud => self.show(Page::HudEditor),
            Hit::Back => {
                let back = self.back();
                outcome.closed = back.closed;
            }
            Hit::Filter(i) | Hit::FilterChip(i) => {
                self.filter = i;
                self.grid_scroll.reset();
                if self.page != Page::Mods {
                    self.show(Page::Mods);
                }
            }
            Hit::Toggle(i) => {
                outcome.click = mods.toggle(BUILTIN[i].id);
            }
            Hit::Card(i) | Hit::Gear(i) => self.show(Page::Mod(i)),
            Hit::Favorite(i) => {
                let id = BUILTIN[i].id;
                mods.config.set_favorite(id, !mods.config.favorite(id));
                mods.save();
            }
            Hit::Setting(i, slot, direction) => {
                let info = &BUILTIN[i];
                let def = &info.settings[slot];
                let value = match (def.kind, mods.config.value(info.id, def.key)) {
                    (SettingKind::Toggle { .. }, Some(SettingValue::Bool(on))) => {
                        SettingValue::Bool(!on)
                    }
                    (SettingKind::Choice { options, .. }, Some(SettingValue::Choice(c))) => {
                        let len = options.len() as isize;
                        let next = (c as isize + isize::from(direction * delta)).rem_euclid(len);
                        SettingValue::Choice(next as usize)
                    }
                    (SettingKind::Range { step, .. }, Some(SettingValue::Number(v))) => {
                        SettingValue::Number(v + step * f32::from(direction * delta))
                    }
                    _ => return Outcome::default(),
                };
                mods.config.set_value(info.id, def.key, value);
                mods.changed();
            }
            Hit::ResetMod(i) => {
                let id = BUILTIN[i].id;
                mods.config.reset(id);
                if id == mako_mods::ZOOM {
                    mods.zoom.reset();
                }
                mods.changed();
            }
            Hit::ResetLayout => {
                for id in hud_mods::hud_ids() {
                    mods.config.set_placement(id, None);
                }
                mods.config.clear_peakstone_placements();
                mods.changed();
            }
            Hit::ClearCrosshair => {
                mods.config
                    .set_crosshair_pixels(Some(CrosshairPixels::EMPTY));
                mods.changed();
            }
            Hit::UseCrosshairShape => {
                mods.config.set_crosshair_pixels(None);
                mods.changed();
            }
            Hit::CrosshairTab(editor) => self.crosshair_editor = editor,
            Hit::ResetCrosshair => {
                mods.config.reset(CUSTOM_CROSSHAIR);
                mods.config
                    .set_crosshair_pixels(Some(CrosshairPixels::default()));
                mods.changed();
            }
            Hit::ImportHud => self.show(Page::HudEditor),
            Hit::ImportQuick(_)
            | Hit::ImportChoose(_)
            | Hit::ImportItem(_)
            | Hit::ImportGroup(_)
            | Hit::ImportApply
            | Hit::ImportBack
            | Hit::ImportUndo(_)
            | Hit::ImportUndoLast
            | Hit::ImportUnchanged
            | Hit::ImportUnmapped
            | Hit::ImportRescan => self.import_action(hit, mods),
        }
        outcome
    }

    fn push(&mut self, rect: Rect, hit: Hit) {
        let rect = match self.clip {
            Some(clip) => {
                let x = rect.x.max(clip.x);
                let y = rect.y.max(clip.y);
                let w = (rect.x + rect.w).min(clip.x + clip.w) - x;
                let h = (rect.y + rect.h).min(clip.y + clip.h) - y;
                if w <= 0.0 || h <= 0.0 {
                    return;
                }
                Rect::new(x, y, w, h)
            }
            None => rect,
        };
        self.hits.push((rect, hit));
    }

    fn set_clip(&mut self, ui: &mut Ui, clip: Option<Rect>) {
        self.clip = clip;
        ui.set_clip(clip.map(|r| (r.x, r.y, r.w, r.h)));
    }

    fn is_hovered(&self, hit: Hit) -> bool {
        self.hovered == Some(hit)
    }

    fn is_focused(&self, hit: Hit) -> bool {
        let Some(focus) = self.focus else {
            return false;
        };
        self.hits
            .iter()
            .map(|&(_, h)| h)
            .filter(|h| h.focusable())
            .nth(focus)
            == Some(hit)
    }

    fn button(&mut self, ui: &mut Ui, rect: Rect, hit: Hit, label: &str, primary: bool) {
        let hovered = self.is_hovered(hit);
        if self.is_focused(hit) {
            outline(ui, rect, self.palette.accent, 4.0);
        }
        let shop = self.shop_frame();
        let fill = match (primary, hovered) {
            (true, true) if shop => self.palette.action_hover,
            (true, false) if shop => self.palette.action,
            (true, _) => self.palette.accent_soft,
            (false, false) => self.palette.control,
            (false, true) => self.palette.control_hover,
        };
        ui.rect(rect.x, rect.y, rect.w, rect.h, fill, 4.0);
        let mut color = rgb(TEXT);
        if primary && !shop {
            let mut edge = self.palette.accent;
            edge[3] = if hovered { 0.9 } else { 0.55 };
            ui.stroke(rect.x, rect.y, rect.w, rect.h, edge, 4.0, 0.7);
            color = self.palette.accent_text;
        }
        LABEL.centered(ui, rect, label, color);
        self.push(rect, hit);
    }

    fn toggle(&mut self, ui: &mut Ui, rect: Rect, hit: Hit, on: bool) {
        if self.is_focused(hit) {
            outline(ui, rect, self.palette.accent, 3.0);
        }
        switch(ui, rect, on, self.is_hovered(hit), self.palette);
        self.push(rect, hit);
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        view: Viewport,
        mods: &Mods,
        frame: &HudFrame,
    ) -> Option<HealthPreview> {
        self.locker_preview = None;
        self.sky_preview = None;
        self.float_hats.clear();
        self.preview_hat = None;
        if !self.open {
            return None;
        }
        let accent = self
            .look
            .as_ref()
            .and_then(|look| look.accent)
            .unwrap_or(mods.config.accent);
        self.palette = Palette::new(accent);
        if self.shop_frame() {
            self.palette = self.palette.plain();
        }
        let base = ui.scale();
        let menu = view.menu_scale();
        let over_mod = self.page == Page::HudEditor && {
            let point = self.gui_point(view);
            self.handle_at(point).is_some()
                || self.gear_at(point).is_some()
                || self
                    .elements
                    .iter()
                    .any(|(_, rect, _)| rect.contains(point))
        };
        self.hovered = if self.drag.is_some() || over_mod {
            None
        } else {
            self.hit_at(self.menu_point(view))
        };
        let previous_focus = self.focus_hit();
        self.hits.clear();
        self.paint_grid = None;
        ui.set_scale(menu);
        let size = ui.size();
        let preview = match self.page {
            Page::HudEditor => {
                self.editor_layout(view, mods, frame);
                let over_hub = self.hub_blocks(view);
                ui.set_scale(view.gui());
                self.draw_editor(ui, view, mods, frame, over_hub);
                ui.set_scale(menu);
                let opacity = self.hub_fade();
                let start = ui.vertex_count();
                self.draw_editor_hub(ui, size);
                ui.fade_since(start, opacity);
                None
            }
            Page::Mods
            | Page::Settings
            | Page::Mod(_)
            | Page::Store
            | Page::Locker
            | Page::Peakstone => {
                self.animate();
                let preview = self.draw_panel(ui, size, mods, frame, base);
                self.set_clip(ui, None);
                self.draw_pressed(ui);
                preview
            }
        };
        self.restore_focus(previous_focus);
        ui.set_scale(base);
        preview
    }

    fn draw_pressed(&self, ui: &mut Ui) {
        let Some(hit) = self.pressed.filter(|&hit| self.is_hovered(hit)) else {
            return;
        };
        if let Some(&(rect, _)) = self.hits.iter().rev().find(|(_, h)| *h == hit) {
            ui.rect(rect.x, rect.y, rect.w, rect.h, rgba(TEXT, 0.2), 4.0);
        }
    }

    fn focus_hit(&self) -> Option<Hit> {
        let focus = self.focus?;
        self.hits
            .iter()
            .map(|&(_, h)| h)
            .filter(|h| h.focusable())
            .nth(focus)
    }

    fn restore_focus(&mut self, previous: Option<Hit>) {
        let Some(previous) = previous else {
            return;
        };
        let position = self
            .hits
            .iter()
            .map(|&(_, h)| h)
            .filter(|h| h.focusable())
            .position(|h| h == previous);
        if position.is_some() {
            self.focus = position;
        }
    }

    fn draw_panel(
        &mut self,
        ui: &mut Ui,
        (w, h): (f32, f32),
        mods: &Mods,
        frame: &HudFrame,
        gui_scale: f32,
    ) -> Option<HealthPreview> {
        self.push(Rect::new(0.0, 0.0, w, h), Hit::Backdrop);
        let (pw, ph) = if self.shop_frame() {
            (
                (w - 2.0 * LOCKER_MARGIN).max(300.0),
                (h - 2.0 * LOCKER_MARGIN).max(200.0),
            )
        } else {
            (
                (w - 48.0).clamp(300.0, 600.0),
                (h - 44.0).clamp(200.0, 340.0),
            )
        };
        let p = Rect::new(((w - pw) / 2.0).round(), ((h - ph) / 2.0).round(), pw, ph);
        let shop = self.shop_frame();
        if shop {
            ui.rect(0.0, 0.0, w, h, rgb(SHOP_BACK), 0.0);
        } else if self.themes_only {
            self.palette.backdrop(ui);
            if let Some((aspect, region, alpha)) = self.wallpaper_part() {
                ui.rounded_image_region(0.0, 0.0, w, h, aspect, region, rgba(TEXT, alpha), 0.0);
            }
            ui.rect(p.x, p.y, p.w, p.h, rgba(0x08090c, 0.62), PANEL_RADIUS);
        } else if let Some((aspect, region, shown)) = self.wallpaper_part() {
            let dark = rgba(0x08090c, 0.6 * (1.0 - shown));
            ui.rect(p.x, p.y, p.w, p.h, dark, PANEL_RADIUS);
            let tint = rgba(TEXT, shown);
            ui.rounded_image_region(p.x, p.y, p.w, p.h, aspect, region, tint, PANEL_RADIUS);
            let shade = rgba(0x05070a, 0.5 * shown);
            ui.rect(p.x, p.y, p.w, p.h, shade, PANEL_RADIUS);
        } else {
            ui.rect(p.x, p.y, p.w, p.h, rgba(0x08090c, 0.96), PANEL_RADIUS);
        }
        if !shop {
            ui.rect(p.x, p.y, p.w, p.h, self.palette.scrim, PANEL_RADIUS);
            let glass = alpha(self.palette.panel, mods.config.panel_opacity / 0.72);
            ui.rect(p.x, p.y, p.w, p.h, glass, PANEL_RADIUS);
            ui.stroke(p.x, p.y, p.w, p.h, self.palette.border, PANEL_RADIUS, 0.7);
        }
        self.push(p, Hit::Card(usize::MAX));

        let sidebar = !self.themes_only && !self.shop_frame();
        let left = if sidebar {
            p.x + RAIL_W + (DRAWER_W - RAIL_W) * self.drawer_amount()
        } else {
            p.x
        };
        let mut x = left + PAD;
        if !sidebar {
            let (client_w, brand_h) = brand::lockup_size(ui, BRAND_SIZE, true);
            let at = (x, p.y + (HEADER_H - brand_h) / 2.0);
            x += if self.page == Page::Store {
                // As wide as the other name, so the tabs stay in place between the pages.
                brand::lockup_store(ui, at, BRAND_SIZE, self.palette.brand).max(client_w)
            } else {
                brand::lockup(ui, at, BRAND_SIZE, true, self.palette.brand)
            } + 16.0;
        }
        let settings = smoothstep(self.tab_anim);
        let locker = smoothstep(self.locker_anim);
        let peakstone = smoothstep(self.peakstone_anim);
        for (hit, label, glyph, active, open) in [
            (
                Hit::TabMods,
                "Mods",
                Glyph::All,
                matches!(self.page, Page::Mods | Page::Mod(_)),
                (1.0 - settings - locker - peakstone).max(0.0),
            ),
            (
                Hit::TabPeakstone,
                "Peakstone",
                Glyph::Peak,
                self.page == Page::Peakstone,
                peakstone,
            ),
            (
                Hit::TabLocker,
                "Locker",
                Glyph::Locker,
                self.page == Page::Locker,
                locker,
            ),
            (
                Hit::TabSettings,
                "Settings",
                Glyph::Gear,
                self.page == Page::Settings,
                settings,
            ),
            (
                Hit::TabStore,
                "Store",
                Glyph::Cart,
                self.page == Page::Store,
                1.0,
            ),
        ] {
            if (self.only.is_some() && hit != Hit::TabMods)
                || (self.themes_only && hit != Hit::TabSettings)
                || (self.shop_frame() && !matches!(hit, Hit::TabLocker | Hit::TabStore))
                || (!self.shop_frame() && hit == Hit::TabLocker)
            {
                continue;
            }
            let open = if self.themes_only || self.shop_frame() {
                1.0
            } else if hit == Hit::TabStore {
                if self.page == Page::Store { 1.0 } else { 0.0 }
            } else if self.page == Page::Store {
                0.0
            } else {
                open
            };
            let label_w = TAB.width(ui, label);
            let rect = Rect::new(
                x,
                p.y + (HEADER_H - TAB_H) / 2.0,
                tab_width(label_w, open),
                TAB_H,
            );
            let hovered = self.is_hovered(hit);
            if open > 0.0 && (active || !self.shop_frame()) {
                let fill = alpha(self.palette.control, open);
                ui.rect(rect.x, rect.y, rect.w, rect.h, fill, 5.0);
            }
            if hovered && !active {
                ui.rect(rect.x, rect.y, rect.w, rect.h, self.palette.card_hover, 5.0);
            }
            if self.is_focused(hit) {
                outline(ui, rect, self.palette.accent, 5.0);
            }
            let color = if active || hovered {
                rgb(TEXT)
            } else {
                self.palette.muted
            };
            let center = (rect.x + TAB_H / 2.0, rect.y + TAB_H / 2.0);
            glyph_icon(ui, glyph, center, 5.4, color);
            if open > 0.0 {
                self.set_clip(ui, Some(rect));
                let start = ui.vertex_count();
                let top = rect.y + (TAB_H - ui.line_height(TAB.size)) / 2.0;
                TAB.draw(ui, (rect.x + TAB_H - 2.0, top), label, rgb(TEXT));
                ui.fade_since(start, open);
                self.set_clip(ui, None);
            }
            self.push(rect, hit);
            x += rect.w + 8.0;
        }

        let close = Rect::new(
            p.x + p.w - PAD - 22.0,
            p.y + (HEADER_H - 22.0) / 2.0,
            22.0,
            22.0,
        );
        let color = if self.is_hovered(Hit::Close) {
            ui.rect(close.x, close.y, close.w, close.h, rgb(DANGER), 5.0);
            rgb(TEXT)
        } else {
            self.palette.muted
        };
        close_icon(ui, (close.x + 11.0, close.y + 11.0), 3.4, color);
        self.push(close, Hit::Close);
        self.draw_player_chip(ui, p, close);
        ui.rect(
            left + 1.0,
            p.y + HEADER_H,
            p.x + p.w - left - 2.0,
            0.6,
            self.palette.divider,
            0.0,
        );

        let top = p.y + HEADER_H + 14.0;
        let body = Rect::new(
            left + PAD,
            top,
            p.x + p.w - PAD - (left + PAD),
            p.y + p.h - PAD - top,
        );
        let mut preview = None;
        match self.page {
            Page::Mods => {
                self.draw_mods(ui, body, mods);
                self.draw_profile_menu(ui, body, mods);
            }
            Page::Settings => self.draw_settings(ui, body, mods),
            Page::Mod(i) => preview = self.draw_mod(ui, body, i, mods, frame, gui_scale),
            Page::Store => self.draw_store(ui, body, gui_scale),
            Page::Locker => self.draw_locker(ui, body, mods, gui_scale),
            Page::Peakstone => self.draw_peakstone(ui, body),
            Page::HudEditor => {}
        }
        self.set_clip(ui, None);
        if sidebar {
            self.draw_sidebar(ui, p, mods);
        }
        self.frame_rect = p;
        match self.picker {
            Some(picker) => self.draw_picker(ui, picker, (w, h)),
            None if self.help_visible() => self.draw_help(ui, mods, frame),
            None => {}
        }
        preview
    }

    fn help_anchor(&self, help: Help) -> Option<Rect> {
        let wanted = match help {
            Help::Mod(i) => Hit::Card(i),
            other => Hit::Help(other),
        };
        self.hits
            .iter()
            .find(|(_, hit)| *hit == wanted)
            .map(|(rect, _)| *rect)
    }

    fn draw_help(&mut self, ui: &mut Ui, mods: &Mods, frame: &HudFrame) {
        let Some(help) = self.help else {
            return;
        };
        let Some(anchor) = self.help_anchor(help) else {
            return;
        };
        let pack_help = match help {
            Help::Pack(help) => self.shaders.help(help),
            _ => None,
        };
        let (title, text, preview) = match help {
            Help::Pack(_) => match &pack_help {
                Some((title, text)) => (title.as_str(), text.as_str(), None),
                None => return,
            },
            Help::Mod(i) => {
                let info = &BUILTIN[i];
                let text = mods.reason(info.id).unwrap_or(info.description);
                let preview = info.movable_hud().then_some(info.id);
                (info.name, text, preview)
            }
            Help::Setting(i, slot) => {
                let info = &BUILTIN[i];
                let def = &info.settings[slot];
                let looks = info.movable_hud() && !matches!(def.kind, SettingKind::Key { .. });
                (def.label, def.help, looks.then_some(info.id))
            }
            Help::Row(row) => (row.text().0, row.help(), None),
            Help::Section(i) => {
                let (_, title, about, _) = SECTIONS[i.min(SECTIONS.len() - 1)];
                (title, about, None)
            }
        };
        let sample = HudFrame {
            sample: true,
            ..*frame
        };
        let size = preview.and_then(|id| hud_mods::element_size(id, &mods.config, &sample));
        let inner = HELP_W - 16.0;
        let text_line = ui.line_height(HELP_TEXT);
        let title_h = ui.line_height(6.4);
        let mut lines = 0;
        let mut rest = text;
        while !rest.trim().is_empty() {
            rest = split_line(ui, rest, HELP_TEXT, inner).1;
            lines += 1;
        }
        let well_h = size.map_or(0.0, |(w, h)| (inner * h / w).clamp(28.0, 110.0) + 6.0);
        let height = 8.0 + title_h + 2.0 + lines as f32 * text_line + well_h + 8.0;
        let panel = place_beside(anchor, (HELP_W, height), self.frame_rect);
        ui.rect(
            panel.x + 1.0,
            panel.y + 2.0,
            panel.w,
            panel.h,
            rgba(0, 0.35),
            6.0,
        );
        ui.rect(panel.x, panel.y, panel.w, panel.h, rgb(0x0c0d10), 6.0);
        self.palette.panel(ui, panel, 6.0);
        let x = panel.x + 8.0;
        let mut y = panel.y + 8.0;
        ui.text(x, y, title, 6.4, Weight::SemiBold, rgb(TEXT));
        y += title_h + 2.0;
        let mut rest = text;
        while !rest.trim().is_empty() {
            let (line, next) = split_line(ui, rest, HELP_TEXT, inner);
            ui.text(x, y, line, HELP_TEXT, Weight::Regular, self.palette.muted);
            y += text_line;
            rest = next;
        }
        if let (Some(id), Some(size)) = (preview, size) {
            let well = Rect::new(x, y + 6.0, inner, well_h - 6.0);
            ui.rect(well.x, well.y, well.w, well.h, self.palette.well, 4.0);
            fitted(ui, well, size, 2.5, |ui, origin| {
                hud_mods::paint(ui, id, &mods.config, &sample, origin, size);
            });
        }
    }

    fn draw_picker(&mut self, ui: &mut Ui, picker: Picker, (w, h): (f32, f32)) {
        let with_alpha = picker.target.alpha();
        let rows = if with_alpha { 4.0 } else { 3.0 };
        let height = 24.0 + rows * 14.0 + 6.0;
        let anchor = picker.anchor;
        let x = (anchor.x + anchor.w - PICKER_W).clamp(4.0, w - PICKER_W - 4.0);
        let y = if anchor.y + anchor.h + 4.0 + height < h - 4.0 {
            anchor.y + anchor.h + 4.0
        } else {
            (anchor.y - height - 4.0).max(4.0)
        };
        let panel = Rect::new(x, y, PICKER_W, height);
        ui.rect(
            panel.x + 1.0,
            panel.y + 2.0,
            panel.w,
            panel.h,
            rgba(0, 0.35),
            6.0,
        );
        ui.rect(
            panel.x,
            panel.y,
            panel.w,
            panel.h,
            rgba(0x15171b, 0.97),
            6.0,
        );
        ui.stroke(
            panel.x,
            panel.y,
            panel.w,
            panel.h,
            self.palette.border,
            6.0,
            0.7,
        );
        self.push(panel, Hit::Picker);
        let dot = 10.0;
        let spacing = (panel.w - 16.0 - dot) / (ACCENTS.len() - 1) as f32;
        let current = hsv_to_rgb(picker.hsv);
        for (n, color) in ACCENTS.into_iter().enumerate() {
            let rect = Rect::new(panel.x + 8.0 + n as f32 * spacing, panel.y + 8.0, dot, dot);
            let hit = Hit::Preset(picker.target, n);
            ui.rect(rect.x, rect.y, rect.w, rect.h, rgb(color), dot / 2.0);
            if color == current || self.is_hovered(hit) {
                outline(ui, rect, rgba(TEXT, 0.9), dot / 2.0);
            }
            self.push(rect, hit);
        }
        let mut row = panel.y + 24.0;
        let mut sliders = vec![
            (SliderTarget::Hue, "Hue"),
            (SliderTarget::Saturation, "Saturation"),
            (SliderTarget::Brightness, "Brightness"),
        ];
        if with_alpha {
            sliders.push((SliderTarget::Alpha, "Opacity"));
        }
        for (target, label) in sliders {
            ui.text(
                panel.x + 8.0,
                row + 1.5,
                label,
                4.6,
                Weight::Regular,
                self.palette.muted,
            );
            let track = Rect::new(panel.x + 46.0, row + 2.5, panel.w - 54.0, 5.0);
            const STEPS: usize = 24;
            let step = track.w / STEPS as f32;
            for i in 0..STEPS {
                let t = (i as f32 + 0.5) / STEPS as f32;
                let [hue, sat, val] = picker.hsv;
                let color = match target {
                    SliderTarget::Hue => rgb(hsv_to_rgb([t, 1.0, 1.0])),
                    SliderTarget::Saturation => rgb(hsv_to_rgb([hue, t, val.max(0.2)])),
                    SliderTarget::Brightness => rgb(hsv_to_rgb([hue, sat, t])),
                    _ => rgba(current, t),
                };
                let radius = if i == 0 || i == STEPS - 1 { 2.5 } else { 0.0 };
                ui.rect(
                    track.x + i as f32 * step,
                    track.y,
                    step + 0.3,
                    track.h,
                    color,
                    radius,
                );
            }
            ui.stroke(
                track.x,
                track.y,
                track.w,
                track.h,
                self.palette.divider,
                2.5,
                0.5,
            );
            let value = match target {
                SliderTarget::Hue => picker.hsv[0],
                SliderTarget::Saturation => picker.hsv[1],
                SliderTarget::Brightness => picker.hsv[2],
                _ => picker.alpha,
            };
            let knob = track.x + track.w * value;
            ui.rect(
                knob - 2.0,
                track.y - 1.5,
                4.0,
                track.h + 3.0,
                rgb(TEXT),
                1.5,
            );
            ui.stroke(
                knob - 2.0,
                track.y - 1.5,
                4.0,
                track.h + 3.0,
                rgba(0, 0.5),
                1.5,
                0.5,
            );
            let hit_rect = Rect::new(track.x - 3.0, row, track.w + 6.0, 12.0);
            self.push(
                Rect {
                    x: track.x,
                    w: track.w,
                    ..hit_rect
                },
                Hit::Slider(target),
            );
            row += 14.0;
        }
    }

    fn draw_sidebar(&mut self, ui: &mut Ui, p: Rect, mods: &Mods) {
        let open = self.drawer_amount();
        let side = Rect::new(p.x, p.y, RAIL_W + (DRAWER_W - RAIL_W) * open, p.h);
        self.rail = side;
        if open > 0.0 && !self.drawer_pinned {
            let shadow = rgba(0, 0.3 * open);
            ui.rect(side.x + 2.0, side.y, side.w, side.h, shadow, PANEL_RADIUS);
            let fill = alpha(rgba(0x101216, 0.97), open);
            ui.rect(side.x, side.y, side.w, side.h, fill, PANEL_RADIUS);
        }
        ui.rect(
            side.x,
            side.y,
            side.w,
            side.h,
            self.palette.card,
            PANEL_RADIUS,
        );
        ui.rect(
            side.x + side.w - 0.6,
            side.y + 8.0,
            0.6,
            side.h - 16.0,
            self.palette.divider,
            0.0,
        );
        self.push(side, Hit::Drawer);

        self.set_clip(ui, Some(side));
        let (mark_w, logo_h) = brand::lockup_size(ui, RAIL_BRAND, false);
        brand::lockup(
            ui,
            (
                p.x + ((RAIL_W - mark_w) / 2.0).round(),
                p.y + (HEADER_H - logo_h) / 2.0,
            ),
            RAIL_BRAND,
            open > 0.0,
            self.palette.brand,
        );

        let mut y = p.y + HEADER_H + 8.0;
        let items = match self.page {
            Page::Settings => SECTIONS.len(),
            Page::Locker => locker::TABS.len(),
            Page::Store => 1,
            _ => FILTERS.len(),
        };
        for i in 0..items {
            let (hit, label, glyph, active, count) = match self.page {
                Page::Settings => {
                    let (_, label, _, glyph) = SECTIONS[i];
                    (Hit::Section(i), label, glyph, self.section == i, None)
                }
                Page::Store => (
                    Hit::StoreSection,
                    "Capes",
                    Glyph::Locker,
                    true,
                    Some(crate::store::items().len()),
                ),
                Page::Locker => {
                    let (label, glyph) = locker::TABS[i];
                    let active = self.locker_tab == i;
                    (
                        Hit::LockerTab(i),
                        label,
                        glyph,
                        active,
                        Some(locker::count(i)),
                    )
                }
                _ => {
                    let (filter, label, glyph) = FILTERS[i];
                    let count = BUILTIN
                        .iter()
                        .filter(|info| self.offers(info.id) && matches(info, filter, "", mods))
                        .count();
                    (Hit::Filter(i), label, glyph, self.filter == i, Some(count))
                }
            };
            let rect = Rect::new(side.x + 5.0, y, side.w - 10.0, SIDE_ROW_H);
            let hovered = self.is_hovered(hit);
            if active {
                ui.rect(rect.x, rect.y, rect.w, rect.h, self.palette.control, 5.0);
            } else if hovered {
                ui.rect(rect.x, rect.y, rect.w, rect.h, self.palette.card_hover, 5.0);
            }
            if self.is_focused(hit) {
                outline(ui, rect, self.palette.accent, 5.0);
            }
            let color = if active || hovered {
                rgb(TEXT)
            } else {
                self.palette.muted
            };
            let center = (p.x + RAIL_W / 2.0, rect.y + rect.h / 2.0);
            glyph_icon(ui, glyph, center, 5.2, color);
            if open > 0.0 {
                let start = ui.vertex_count();
                ui.text(
                    p.x + RAIL_W + 1.0,
                    rect.y + (rect.h - ui.line_height(6.0)) / 2.0,
                    label,
                    6.0,
                    Weight::SemiBold,
                    color,
                );
                if let Some(count) = count {
                    let mut digits = [0u8; 4];
                    let text = count_text(count, &mut digits);
                    let width = ui.text_width(text, 5.2, Weight::Regular);
                    ui.text(
                        p.x + DRAWER_W - width - 13.0,
                        rect.y + (rect.h - ui.line_height(5.2)) / 2.0,
                        text,
                        5.2,
                        Weight::Regular,
                        self.palette.muted,
                    );
                }
                ui.fade_since(start, open);
            }
            self.push(rect, hit);
            y += SIDE_ROW_H + 4.0;
        }

        let pin = Rect::new(
            side.x + (RAIL_W - 22.0) / 2.0,
            side.y + side.h - 22.0 - 8.0,
            22.0,
            22.0,
        );
        let hovered = self.is_hovered(Hit::SidebarPin);
        let fill = if self.drawer_pinned {
            self.palette.control
        } else if hovered {
            self.palette.card_hover
        } else {
            [0.0; 4]
        };
        ui.rect(pin.x, pin.y, pin.w, pin.h, fill, 5.0);
        let color = if hovered || self.drawer_pinned {
            rgb(TEXT)
        } else {
            self.palette.muted
        };
        let center = (pin.x + pin.w / 2.0, pin.y + pin.h / 2.0);
        if self.drawer_pinned {
            chevron_left(ui, center, 3.2, color);
        } else {
            chevron_right(ui, center, 3.2, color);
        }
        self.push(pin, Hit::SidebarPin);
        self.set_clip(ui, None);
    }

    fn draw_search(&mut self, ui: &mut Ui, search: Rect) {
        let settings = self.page == Page::Settings;
        let (edit, text, hint) = if settings {
            (
                &self.settings_search.edit,
                &self.settings_search.text,
                "Search settings",
            )
        } else {
            (&self.search, &self.search_text, "Search mods")
        };
        let clear = settings && !edit.is_empty();
        TextBox {
            edit,
            text,
            hint,
            hovered: self.is_hovered(Hit::Search),
            left: 22.0,
            caret: true,
        }
        .draw(ui, search, &self.palette);
        search_icon(
            ui,
            (search.x + 11.0, search.y + search.h / 2.0 - 0.5),
            3.0,
            self.palette.muted,
        );
        self.push(search, Hit::Search);
        if clear {
            let button = Rect::new(search.x + search.w - search.h, search.y, search.h, search.h);
            let hit = Hit::SearchClear;
            let color = if self.is_hovered(hit) || self.is_focused(hit) {
                rgb(TEXT)
            } else {
                self.palette.muted
            };
            close_icon(
                ui,
                (button.x + button.w / 2.0, button.y + button.h / 2.0),
                2.7,
                color,
            );
            self.push(button, hit);
        }
    }

    fn draw_mods(&mut self, ui: &mut Ui, body: Rect, mods: &Mods) {
        let bar = if self.only.is_some() {
            0.0
        } else {
            profiles::BAR_W + GAP
        };
        let search = Rect::new(body.x, body.y, body.w - bar, SEARCH_H);
        self.set_clip(ui, Some(search));
        self.draw_search(ui, search);
        self.set_clip(ui, None);
        let chip = Rect::new(
            body.x + body.w - profiles::BAR_W,
            body.y,
            profiles::BAR_W,
            SEARCH_H,
        );
        if self.only.is_none() {
            self.draw_profile_chip(ui, chip, mods);
        }

        let chips_y = body.y + SEARCH_H + 5.0;
        let mut chip_x = body.x;
        for (i, (_, label, _)) in FILTERS.iter().enumerate() {
            let width = ui.text_width(label, 4.8, Weight::SemiBold) + 14.0;
            let rect = Rect::new(chip_x, chips_y, width, 11.0);
            let hit = Hit::FilterChip(i);
            let (fill, color) = if self.filter == i {
                (self.palette.accent_soft, self.palette.accent_text)
            } else if self.is_hovered(hit) {
                (locker::glass(true), rgb(TEXT))
            } else {
                (locker::glass(false), self.palette.muted)
            };
            ui.rect(rect.x, rect.y, rect.w, rect.h, fill, 5.0);
            centered_text(ui, rect, label, 4.8, Weight::SemiBold, color);
            self.push(rect, hit);
            chip_x += width + 4.0;
        }
        let top = chips_y + 11.0 + 6.0;
        let grid = Rect::new(body.x, top, body.w - 8.0, body.y + body.h - top);
        self.visible.clear();
        let filter = FILTERS[self.filter.min(FILTERS.len() - 1)].0;
        for (i, info) in BUILTIN.iter().enumerate() {
            if self.offers(info.id) && matches(info, filter, &self.query, mods) {
                self.visible.push(i);
            }
        }
        self.visible
            .sort_by_key(|&i| !mods.config.favorite(BUILTIN[i].id));
        self.columns = (((grid.w + GAP) / (CARD_MIN_W + GAP)).floor() as usize).max(1);
        let total_rows = self.visible.len().div_ceil(self.columns);
        let step = CARD_H + GAP;
        let content = (total_rows as f32 * step - GAP).max(0.0);
        self.grid_view = grid.h;
        self.grid_scroll.set_max(content - grid.h);
        let card_w = ((grid.w - GAP * (self.columns as f32 - 1.0)) / self.columns as f32).floor();
        if self.visible.is_empty() {
            let text = match filter {
                Filter::Server => "No mod is limited by this server.",
                Filter::Favorites => "Click the heart on a mod to add it here.",
                Filter::Enabled => "Turn a mod on to see it here.",
                _ => "No mods match your search.",
            };
            centered_text(ui, grid, text, 6.5, Weight::Regular, self.palette.muted);
            return;
        }
        let offset = self.grid_scroll.offset();
        let first_row = (offset / step).floor() as usize;
        let last_row = (((offset + grid.h) / step).ceil() as usize).min(total_rows);
        self.set_clip(ui, Some(grid));
        for row in first_row..last_row {
            for col in 0..self.columns {
                let Some(&index) = self.visible.get(row * self.columns + col) else {
                    break;
                };
                let card = Rect::new(
                    grid.x + col as f32 * (card_w + GAP),
                    grid.y + row as f32 * step - offset,
                    card_w,
                    CARD_H,
                );
                self.draw_card(ui, card, index, mods);
            }
        }
        self.set_clip(ui, None);
        self.scrollbar(
            ui,
            Rect::new(body.x + body.w - 2.5, grid.y, 2.5, grid.h),
            self.grid_scroll,
            content,
        );
    }

    fn scrollbar(&self, ui: &mut Ui, track: Rect, scroll: SmoothScroll, content: f32) {
        if scroll.max() <= 0.0 || content <= 0.0 {
            return;
        }
        ui.rect(track.x, track.y, track.w, track.h, self.palette.card, 1.25);
        let span = (track.h * (content - scroll.max()) / content).max(12.0);
        let offset = (track.h - span) * (scroll.offset() / scroll.max()).clamp(0.0, 1.0);
        ui.rect(
            track.x,
            track.y + offset,
            track.w,
            span,
            self.palette.accent,
            1.25,
        );
    }

    fn draw_claim(&mut self, ui: &mut Ui, row: Rect) -> f32 {
        let state = crate::cosmetics::claim();
        let busy = matches!(state, Claim::Requested(_) | Claim::Sending);
        let button_w = 36.0;
        let field = Rect::new(row.x, row.y, row.w - button_w - 4.0, row.h);
        self.set_clip(ui, Some(field));
        TextBox {
            edit: &self.claim,
            text: &self.claim_text,
            hint: "Have a code? Type it here",
            hovered: self.is_hovered(Hit::ClaimField),
            left: 6.0,
            caret: self.store_field == StoreField::Code,
        }
        .draw(ui, field, &self.palette);
        self.set_clip(ui, None);
        self.push(field, Hit::ClaimField);
        let button = Rect::new(field.x + field.w + 4.0, row.y, button_w, row.h);
        if busy {
            LABEL.centered(ui, button, "Wait", self.palette.muted);
        } else {
            let main = !self.shop_frame() || !self.claim.is_empty();
            self.button(ui, button, Hit::ClaimSend, "Redeem", main);
        }
        let (text, color) = match &state {
            Claim::Idle => ("", self.palette.muted),
            Claim::Requested(_) | Claim::Sending => ("Checking the code...", self.palette.muted),
            Claim::Done(text) => (text.as_str(), self.palette.accent),
            Claim::Failed(text) => (*text, rgb(CLAIM_ERROR)),
        };
        let y = row.y + row.h + 2.0;
        let text = fit(ui, text, 5.0, Weight::Regular, row.w);
        ui.text(row.x, y, &text, 5.0, Weight::Regular, color);
        y + ui.line_height(5.0)
    }

    pub fn open_store_view(&mut self, view: StoreView) {
        self.enter_store(view);
    }

    pub fn scroll_store_to_end(&mut self) {
        self.list_scroll.by(self.list_scroll.max());
        self.list_scroll.finish();
    }

    fn draw_card(&mut self, ui: &mut Ui, card: Rect, index: usize, mods: &Mods) {
        let info = &BUILTIN[index];
        let locked = mods.reason(info.id);
        let hovered = self.hovered.is_some_and(|h| {
            matches!(
                h,
                Hit::Card(i) | Hit::Toggle(i) | Hit::Gear(i) | Hit::Favorite(i) if i == index
            )
        });
        let enabled = locked.is_none() && mods.config.enabled(info.id);
        let Rect { x, y, w, h } = card;
        if hovered {
            ui.rect(x, y, w, h, locker::glass(true), CARD_RADIUS);
            ui.stroke(x, y, w, h, self.palette.card_edge, CARD_RADIUS, 0.5);
        } else {
            ui.rect(x, y, w, h, alpha(locker::glass(false), 0.22), CARD_RADIUS);
            shop::faint_corner_edge(ui, card, self.palette.card_edge, CARD_RADIUS);
        }
        self.push(card, Hit::Card(index));

        let pad = 7.0;
        let name_size = 6.6;
        let name_h = ui.line_height(name_size);
        let row_y = card.y + card.h - pad - GEAR_BUTTON;
        // One line under the name says what the mod does (or why a server locked it), so the grid can be read
        // without hovering every card. The full text stays in the hover help.
        let about_size = 4.6;
        let about_h = ui.line_height(about_size);
        let about_y = row_y - 4.0 - about_h;
        let name_y = about_y - name_h;
        let (about, about_color) = match locked {
            Some(reason) => (reason, rgba(DANGER, 0.85)),
            None => (info.description, alpha(self.palette.muted, 0.9)),
        };
        let about = fit(ui, about, about_size, Weight::Regular, card.w - 2.0 * pad);
        centered_text(
            ui,
            Rect::new(card.x + pad, about_y, card.w - 2.0 * pad, about_h),
            &about,
            about_size,
            Weight::Regular,
            about_color,
        );
        let name = fit(
            ui,
            info.name,
            name_size,
            Weight::SemiBold,
            card.w - 2.0 * pad,
        );
        let name_color = if enabled { rgb(TEXT) } else { rgba(TEXT, 0.82) };
        centered_text(
            ui,
            Rect::new(card.x + pad, name_y, card.w - 2.0 * pad, name_h),
            &name,
            name_size,
            Weight::SemiBold,
            name_color,
        );

        let top = card.y + pad;
        let bottom = name_y - 2.0;
        let icon_color = if enabled {
            rgb(TEXT)
        } else {
            self.palette.muted
        };
        mod_icon(
            ui,
            info.id,
            (card.x + card.w / 2.0, (top + bottom) / 2.0),
            ((bottom - top) * 0.3).clamp(5.0, 14.0),
            icon_color,
        );

        let state = Rect::new(
            card.x + pad,
            row_y,
            card.w - 2.0 * pad - GEAR_BUTTON - 4.0,
            GEAR_BUTTON,
        );
        self.state_button(ui, state, index, locked.is_some(), enabled);
        let gear = Rect::new(
            card.x + card.w - pad - GEAR_BUTTON,
            row_y,
            GEAR_BUTTON,
            GEAR_BUTTON,
        );
        self.gear_button(ui, gear, Hit::Gear(index));
        let heart = Rect::new(
            card.x + card.w - pad - GEAR_BUTTON,
            card.y + pad - 1.0,
            GEAR_BUTTON,
            GEAR_BUTTON,
        );
        let favorite = mods.config.favorite(info.id);
        let accent = rgb(DANGER);
        self.icon_button(ui, heart, Hit::Favorite(index), |ui, center, color| {
            if favorite {
                heart_icon(ui, center, 4.6, accent, true);
            } else {
                heart_icon(ui, center, 4.6, color, false);
            }
        });
    }

    fn icon_button(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        hit: Hit,
        icon: impl FnOnce(&mut Ui, (f32, f32), Color),
    ) {
        let hovered = self.is_hovered(hit);
        if self.is_focused(hit) {
            outline(ui, rect, self.palette.accent, 3.0);
        }
        if hovered {
            let fill = self.palette.control_hover;
            ui.rect(rect.x, rect.y, rect.w, rect.h, fill, 3.0);
        }
        let color = if hovered {
            rgb(TEXT)
        } else {
            self.palette.muted
        };
        icon(ui, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0), color);
        self.push(rect, hit);
    }

    fn gear_button(&mut self, ui: &mut Ui, rect: Rect, hit: Hit) {
        let hovered = self.is_hovered(hit);
        if self.is_focused(hit) {
            outline(ui, rect, self.palette.accent, 4.0);
        }
        let fill = if hovered {
            alpha(self.palette.accent, 0.9)
        } else {
            self.palette.control
        };
        ui.rect(rect.x, rect.y, rect.w, rect.h, fill, 4.0);
        let edge = if hovered {
            self.palette.accent
        } else {
            self.palette.border
        };
        ui.stroke(rect.x, rect.y, rect.w, rect.h, edge, 4.0, 0.6);
        let center = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
        gear_icon(ui, center, rect.w * 0.37, rgb(TEXT));
        self.push(rect, hit);
    }

    fn state_button(&mut self, ui: &mut Ui, rect: Rect, index: usize, locked: bool, enabled: bool) {
        let hit = Hit::Toggle(index);
        if self.is_focused(hit) {
            outline(ui, rect, self.palette.accent, 3.0);
        }
        if locked {
            ui.rect(rect.x, rect.y, rect.w, rect.h, self.palette.well, 3.0);
            ui.stroke(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                self.palette.divider,
                3.0,
                0.6,
            );
            let width = LABEL.width(ui, "Locked") + 9.0;
            let x = rect.x + (rect.w - width) / 2.0;
            lock_icon(
                ui,
                (x + 2.6, rect.y + rect.h / 2.0),
                2.3,
                self.palette.muted,
            );
            LABEL.draw(
                ui,
                (
                    x + 9.0,
                    rect.y + (rect.h - ui.line_height(LABEL.size)) / 2.0,
                ),
                "Locked",
                self.palette.muted,
            );
        } else {
            let label = if enabled { "Enabled" } else { "Disabled" };
            chip(ui, rect, label, enabled, self.is_hovered(hit), self.palette);
        }
        self.push(rect, hit);
    }

    fn section(&mut self, ui: &mut Ui, (x, y): (f32, f32), w: f32, title: &str) {
        let width = SECTION.draw(ui, (x + 2.0, y + 2.0), title, self.palette.muted);
        let line_x = x + width + 8.0;
        let line_w = (x + w - line_x).max(0.0);
        ui.rect(line_x, y + 6.0, line_w, 0.5, self.palette.divider, 0.0);
    }

    fn setting_row(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        label: &str,
        hint: Option<&str>,
    ) -> (f32, f32) {
        let Rect { x, y, w, h } = rect;
        ui.rect(x, y, w, h, self.palette.card, 5.0);
        let size = 6.0;
        let small = 5.0;
        match hint {
            None => {
                let ty = y + (h - ui.line_height(size)) / 2.0;
                let end = ui.text(x + 10.0, ty, label, size, Weight::Regular, rgb(TEXT));
                (x + 10.0 + end, ty + ui.line_height(size) / 2.0)
            }
            Some(hint) => {
                let top = y + (h - ui.line_height(size) - ui.line_height(small) + 1.0) / 2.0;
                let end = ui.text(x + 10.0, top, label, size, Weight::Regular, rgb(TEXT));
                let hint = fit(ui, hint, small, Weight::Regular, w * 0.55);
                let below = top + ui.line_height(size) - 1.0;
                ui.text(
                    x + 10.0,
                    below,
                    &hint,
                    small,
                    Weight::Regular,
                    self.palette.muted,
                );
                (x + 10.0 + end, top + ui.line_height(size) / 2.0)
            }
        }
    }

    fn info_button(&mut self, ui: &mut Ui, (cx, cy): (f32, f32), target: Help) {
        let hit = Hit::Help(target);
        let color = if self.is_hovered(hit) {
            rgb(TEXT)
        } else {
            alpha(self.palette.muted, 0.7)
        };
        info_icon(ui, (cx, cy), INFO_R, color);
        let reach = INFO_R + 3.0;
        self.push(
            Rect::new(cx - reach, cy - reach, 2.0 * reach, 2.0 * reach),
            hit,
        );
    }

    fn help_row(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        (label, hint): (&str, Option<&str>),
        target: Help,
    ) {
        self.setting_row(ui, rect, label, hint);
        self.push(rect, Hit::Help(target));
    }

    fn right_control(row: Rect, width: f32, height: f32) -> Rect {
        Rect::new(
            row.x + row.w - width - 8.0,
            row.y + (row.h - height) / 2.0,
            width,
            height,
        )
    }

    fn slider(&mut self, ui: &mut Ui, track: Rect, target: SliderTarget, value: f32, text: &str) {
        let hit = Hit::Slider(target);
        let active = self.slider.is_some_and(|(t, _)| t == target) || self.is_hovered(hit);
        let t = value.clamp(0.0, 1.0);
        let bar = Rect::new(track.x, track.y + track.h / 2.0 - 1.25, track.w, 2.5);
        ui.rect(bar.x, bar.y, bar.w, bar.h, self.palette.control_hover, 1.25);
        ui.rect(bar.x, bar.y, bar.w * t, bar.h, self.palette.accent, 1.25);
        let knob = if active { 7.0 } else { 6.0 };
        let kx = bar.x + bar.w * t - knob / 2.0;
        let ky = bar.y + bar.h / 2.0 - knob / 2.0;
        ui.rect(kx, ky, knob, knob, rgb(TEXT), knob / 2.0);
        if self.is_focused(hit) {
            outline(ui, track, self.palette.accent, 3.0);
        }
        let tw = ui.text_width(text, 5.0, Weight::SemiBold);
        let ty = track.y + (track.h - ui.line_height(5.0)) / 2.0;
        ui.text(
            track.x - tw - 6.0,
            ty,
            text,
            5.0,
            Weight::SemiBold,
            self.palette.muted,
        );
        self.push(track, hit);
    }

    fn swatch(&mut self, ui: &mut Ui, rect: Rect, target: ColorTarget, color: u32) {
        let hit = Hit::Swatch(target);
        let Rect { x, y, w, h } = rect;
        ui.rect(x, y, w, h, rgb(0x2b2e34), 3.0);
        ui.rect(x, y, w / 2.0, h / 2.0, rgb(0x4a4e56), 0.0);
        ui.rect(
            x + w / 2.0,
            y + h / 2.0,
            w / 2.0,
            h / 2.0,
            rgb(0x4a4e56),
            0.0,
        );
        ui.rect(x, y, w, h, rgba_color(color), 3.0);
        let open = self.picker.is_some_and(|p| p.target == target);
        let edge = if open || self.is_hovered(hit) {
            rgba(TEXT, 0.9)
        } else {
            rgba(TEXT, 0.3)
        };
        ui.stroke(x, y, w, h, edge, 3.0, 0.7);
        if self.is_focused(hit) {
            outline(ui, rect, self.palette.accent, 3.0);
        }
        self.push(rect, hit);
    }

    fn key_chip(&mut self, ui: &mut Ui, rect: Rect, index: usize, slot: usize, mods: &Mods) {
        let hit = Hit::KeyChip(index, slot);
        let info = &BUILTIN[index];
        let capture = self
            .capture
            .filter(|(i, s, _)| *i == index && *s == slot)
            .map(|(.., keys)| keys);
        let label = match capture {
            Some(keys) => match keys.pending() {
                Some(code) => format!("{} + ...", code_label(code)),
                None => PRESS_A_KEY.to_string(),
            },
            None => bind_label(mods.config.key(info.id, info.settings[slot].key)),
        };
        self.chip_face(ui, rect, hit, &label, capture.is_some());
    }

    fn chip_face(&mut self, ui: &mut Ui, rect: Rect, hit: Hit, label: &str, capturing: bool) {
        let Rect { x, y, w, h } = rect;
        let color = if capturing {
            self.palette.accent_text
        } else {
            rgb(TEXT)
        };
        let fill = if capturing {
            self.palette.accent_soft
        } else if self.is_hovered(hit) {
            self.palette.control_hover
        } else {
            self.palette.control
        };
        ui.rect(x, y, w, h, fill, 3.0);
        let edge = if capturing {
            self.palette.accent
        } else {
            self.palette.divider
        };
        ui.stroke(x, y, w, h, edge, 3.0, 0.7);
        if self.is_focused(hit) {
            outline(ui, rect, self.palette.accent, 3.0);
        }
        let label = fit(ui, label, 5.0, Weight::SemiBold, w - 6.0);
        centered_text(ui, rect, &label, 5.0, Weight::SemiBold, color);
        self.push(rect, hit);
    }

    fn choice_control(
        &mut self,
        ui: &mut Ui,
        control: Rect,
        (back, next): (Hit, Hit),
        value: &str,
    ) {
        let Rect { x, y, w, h } = control;
        ui.rect(x, y, w, h, self.palette.control, 3.0);
        let left = Rect::new(x, y, 15.0, h);
        let right = Rect::new(x + w - 15.0, y, 15.0, h);
        let draw_left: fn(&mut Ui, (f32, f32), f32, Color) = chevron_left;
        for (part, hit, draw) in [(left, back, draw_left), (right, next, chevron_right)] {
            if self.is_focused(hit) {
                outline(ui, part, self.palette.accent, 3.0);
            }
            if self.is_hovered(hit) {
                let fill = self.palette.control_hover;
                ui.rect(part.x, part.y, part.w, part.h, fill, 3.0);
            }
            let center = (part.x + part.w / 2.0, part.y + part.h / 2.0);
            draw(ui, center, 2.2, rgb(TEXT));
            self.push(part, hit);
        }
        let value = fit(ui, value, 5.0, Weight::SemiBold, w - 28.0);
        centered_text(ui, control, &value, 5.0, Weight::SemiBold, rgb(TEXT));
    }

    fn segmented(&mut self, ui: &mut Ui, seg: Rect, parts: &[(Hit, &str, bool)]) {
        ui.rect(seg.x, seg.y, seg.w, seg.h, self.palette.well, 3.0);
        let width = seg.w / parts.len().max(1) as f32;
        for (n, &(hit, label, current)) in parts.iter().enumerate() {
            let part = Rect::new(seg.x + n as f32 * width, seg.y, width, seg.h);
            if current {
                let fill = alpha(self.palette.accent, 0.85);
                ui.rect(part.x, part.y, part.w, part.h, fill, 3.0);
            } else if self.is_hovered(hit) {
                let fill = self.palette.control_hover;
                ui.rect(part.x, part.y, part.w, part.h, fill, 3.0);
            }
            if self.is_focused(hit) {
                outline(ui, part, self.palette.accent, 3.0);
            }
            let color = if current {
                rgb(TEXT)
            } else {
                self.palette.muted
            };
            centered_text(ui, part, label, 5.0, Weight::SemiBold, color);
            self.push(part, hit);
        }
    }

    fn draw_settings(&mut self, ui: &mut Ui, mut body: Rect, mods: &Mods) {
        if !self.themes_only {
            let search = Rect::new(body.x, body.y, body.w, SEARCH_H);
            self.set_clip(ui, Some(search));
            self.draw_search(ui, search);
            self.set_clip(ui, None);
            body.y += SEARCH_H + GAP;
            body.h -= SEARCH_H + GAP;
            if self.settings_search.active() {
                self.draw_settings_results(ui, body);
                return;
            }
        }
        let index = self.section.min(SECTIONS.len() - 1);
        let (section, title, _, _) = SECTIONS[index];
        let themes_rows: Vec<Row>;
        let (rows, column) = if self.themes_only {
            let w = body.w.min(300.0);
            let x = body.x + ((body.w - w) / 2.0).round();
            self.theme_sync(mods);
            themes_rows = [Row::LauncherTheme]
                .into_iter()
                .chain(GENERAL_ROWS[..APPEARANCE_ROWS].iter().copied())
                .chain([Row::ThemeCode, Row::ThemeFile])
                .chain((0..self.theme_share.files().len()).map(Row::ThemeEntry))
                .collect();
            (&themes_rows[..], Rect::new(x, body.y, w, body.h))
        } else {
            (section_rows(section), body)
        };
        let title_w = ui.text(
            column.x,
            column.y - 1.0,
            title,
            8.4,
            Weight::SemiBold,
            rgb(TEXT),
        );
        let center = (
            column.x + title_w + 4.0 + INFO_R,
            ui.cap_middle(column.y - 1.0, 8.4, Weight::SemiBold),
        );
        self.info_button(ui, center, Help::Section(index));
        let top = column.y + ui.line_height(8.4) + 8.0;
        let notice = if self.themes_only {
            self.theme_notice_height(ui, column.w)
        } else {
            0.0
        };
        let list = Rect::new(column.x, top, column.w, column.y + column.h - top - notice);
        let step = ROW_H + ROW_GAP;
        let content = (rows.len() as f32 * step - ROW_GAP).max(0.0);
        self.list_scroll.set_max(content - list.h);
        if let Some(settings_search::Target::Row(_, slot)) = self.search_target.take() {
            self.list_scroll.by(slot as f32 * step);
            self.list_scroll.finish();
        }
        let offset = self.list_scroll.offset();
        if section == Section::Import && !self.themes_only {
            self.draw_import(ui, list);
            return;
        }
        let width = list.w - 8.0;
        self.set_clip(ui, Some(list));
        for (n, &row) in rows.iter().enumerate() {
            let y = list.y + n as f32 * step - offset;
            if y + ROW_H < list.y || y > list.y + list.h {
                continue;
            }
            self.draw_row(ui, Rect::new(list.x, y, width, ROW_H), row, mods);
        }
        self.set_clip(ui, None);
        self.scrollbar(
            ui,
            Rect::new(list.x + list.w - 2.5, list.y, 2.5, list.h),
            self.list_scroll,
            content,
        );
        if notice > 0.0 {
            let at = Rect::new(column.x, list.y + list.h + 4.0, column.w, notice - 4.0);
            self.draw_theme_notice(ui, at);
        }
    }

    fn import_action(&mut self, hit: Hit, mods: &Mods) {
        let options = self.game.to_text();
        let Some(importer) = &mut self.importer else {
            return;
        };
        match hit {
            Hit::ImportQuick(n) => importer.quick(n, &options, &mods.config),
            Hit::ImportChoose(n) => importer.choose(n, &options, &mods.config),
            Hit::ImportItem(n) => {
                let id = importer
                    .plan
                    .as_ref()
                    .and_then(|plan| plan.items().nth(n))
                    .map(|item| item.id.clone());
                if let Some(id) = id {
                    importer.toggle_item(&id);
                }
            }
            Hit::ImportGroup(n) => importer.toggle_group(n),
            Hit::ImportApply => importer.apply_chosen(&options, &mods.config),
            Hit::ImportBack => importer.close_plan(),
            Hit::ImportUndo(n) => {
                if let Some(id) = importer.backups.get(n).map(|backup| backup.id.clone()) {
                    importer.undo(&id);
                }
            }
            Hit::ImportUndoLast => {
                if let Some(id) = importer
                    .last_backup
                    .as_ref()
                    .map(|backup| backup.id.clone())
                {
                    importer.undo(&id);
                }
            }
            Hit::ImportUnchanged => importer.show_unchanged = !importer.show_unchanged,
            Hit::ImportUnmapped => importer.show_unmapped = !importer.show_unmapped,
            Hit::ImportRescan => importer.scan(),
            _ => {}
        }
        if matches!(
            hit,
            Hit::ImportQuick(_) | Hit::ImportChoose(_) | Hit::ImportApply | Hit::ImportBack
        ) {
            self.list_scroll.reset();
        }
    }

    fn draw_import(&mut self, ui: &mut Ui, list: Rect) {
        let Some(importer) = self.importer.take() else {
            return;
        };
        let mut lines = import_lines(&importer);
        let pinned = lines.last() == Some(&ImportLine::Apply);
        if pinned {
            lines.pop();
        }
        let step = ROW_H + ROW_GAP;
        let footer = if pinned { step } else { 0.0 };
        let list = Rect::new(list.x, list.y, list.w, (list.h - footer).max(0.0));
        let content = (lines.len() as f32 * step - ROW_GAP).max(0.0);
        self.list_scroll.set_max(content - list.h);
        let offset = self.list_scroll.offset();
        let width = list.w - 8.0;
        self.set_clip(ui, Some(list));
        for (n, &line) in lines.iter().enumerate() {
            let y = list.y + n as f32 * step - offset;
            if y + ROW_H < list.y || y > list.y + list.h {
                continue;
            }
            let rect = Rect::new(list.x, y, width, ROW_H);
            self.draw_import_line(ui, rect, line, &importer);
        }
        self.set_clip(ui, None);
        self.scrollbar(
            ui,
            Rect::new(list.x + list.w - 2.5, list.y, 2.5, list.h),
            self.list_scroll,
            content,
        );
        if pinned {
            let rect = Rect::new(list.x, list.y + list.h + ROW_GAP, width, ROW_H);
            self.draw_import_line(ui, rect, ImportLine::Apply, &importer);
        }
        self.importer = Some(importer);
    }

    fn import_right(ui: &mut Ui, rect: Rect, buttons: &[(Hit, &str, bool)]) -> f32 {
        let mut right = rect.x + rect.w - 8.0;
        for &(_, label, _) in buttons {
            right -= LABEL.width(ui, label) + 16.0 + 6.0;
        }
        right
    }

    fn import_buttons(&mut self, ui: &mut Ui, rect: Rect, buttons: &[(Hit, &str, bool)]) {
        let mut right = rect.x + rect.w - 8.0;
        for &(hit, label, primary) in buttons {
            let w = LABEL.width(ui, label) + 16.0;
            let button = Rect::new(right - w, rect.y + (rect.h - 15.0) / 2.0, w, 15.0);
            self.button(ui, button, hit, label, primary);
            right = button.x - 6.0;
        }
    }

    fn import_text(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        right: f32,
        (label, hint): (&str, &str),
        color: Color,
    ) {
        self.import_text_with_icon(ui, rect, right, (label, hint), color, None);
    }

    fn import_text_with_icon(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        right: f32,
        (label, hint): (&str, &str),
        color: Color,
        icon: Option<u16>,
    ) {
        ui.rect(rect.x, rect.y, rect.w, rect.h, self.palette.card, 5.0);
        let text_x = match icon {
            Some(slot) => {
                const SIZE: f32 = 16.0;
                ui.icon(
                    rect.x + 8.0,
                    rect.y + (rect.h - SIZE) / 2.0,
                    SIZE,
                    SIZE,
                    slot,
                    rgb(TEXT),
                );
                rect.x + 30.0
            }
            None => rect.x + 10.0,
        };
        let max = (right - text_x - 8.0).max(0.0);
        let label = fit(ui, label, 6.0, Weight::Regular, max);
        if hint.is_empty() {
            let ty = rect.y + (rect.h - ui.line_height(6.0)) / 2.0;
            ui.text(text_x, ty, &label, 6.0, Weight::Regular, color);
            return;
        }
        let top = rect.y + (rect.h - ui.line_height(6.0) - ui.line_height(5.0) + 1.0) / 2.0;
        ui.text(text_x, top, &label, 6.0, Weight::Regular, color);
        let hint = fit(ui, hint, 5.0, Weight::Regular, max);
        let below = top + ui.line_height(6.0) - 1.0;
        let muted = self.palette.muted;
        ui.text(text_x, below, &hint, 5.0, Weight::Regular, muted);
    }

    fn draw_import_line(&mut self, ui: &mut Ui, rect: Rect, line: ImportLine, importer: &Importer) {
        let white = rgb(TEXT);
        match line {
            ImportLine::Status => {
                let (text, color) = match &importer.status {
                    Status::Working(text) => ((*text).to_string(), self.palette.muted),
                    Status::Done(text) => (text.clone(), white),
                    Status::Failed(text) => (text.clone(), rgb(DANGER)),
                    Status::Idle => (String::new(), white),
                };
                let mut buttons = Vec::new();
                if importer.last_backup.is_some() {
                    buttons.push((Hit::ImportUndoLast, "Undo", false));
                }
                if importer.hud_changed {
                    buttons.push((Hit::ImportHud, "Open HUD editor", false));
                }
                let right = Self::import_right(ui, rect, &buttons);
                let (label, hint) = text.split_once(": ").unwrap_or((text.as_str(), ""));
                self.import_text(ui, rect, right, (label, hint), color);
                if !buttons.is_empty() {
                    self.import_buttons(ui, rect, &buttons);
                }
            }
            ImportLine::Source(i) => {
                let Some(source) = importer.sources.get(i) else {
                    return;
                };
                if source.supported() {
                    let buttons = [
                        (Hit::ImportQuick(i), "Import settings", true),
                        (Hit::ImportChoose(i), "Choose what to import", false),
                    ];
                    let right = Self::import_right(ui, rect, &buttons);
                    self.import_text_with_icon(
                        ui,
                        rect,
                        right,
                        (source.label(), &source.detail),
                        white,
                        source.icon_slot,
                    );
                    self.import_buttons(ui, rect, &buttons);
                } else {
                    let note = "Not supported yet";
                    let w = ui.text_width(note, 5.0, Weight::SemiBold);
                    let right = rect.x + rect.w - 8.0 - w;
                    self.import_text_with_icon(
                        ui,
                        rect,
                        right,
                        (source.label(), &source.detail),
                        white,
                        source.icon_slot,
                    );
                    let ty = rect.y + (rect.h - ui.line_height(5.0)) / 2.0;
                    let muted = self.palette.muted;
                    ui.text(right, ty, note, 5.0, Weight::SemiBold, muted);
                }
            }
            ImportLine::Empty => {
                let buttons = [(Hit::ImportRescan, "Check again", false)];
                let right = Self::import_right(ui, rect, &buttons);
                let text = (
                    "No other client found on this computer",
                    "Lunar Client, Dawn and Minecraft are found by themselves",
                );
                self.import_text(ui, rect, right, text, white);
                self.import_buttons(ui, rect, &buttons);
            }
            ImportLine::Backups => {
                self.section(
                    ui,
                    (rect.x, rect.y + rect.h - 12.0),
                    rect.w,
                    "Previous imports",
                );
            }
            ImportLine::Backup(i) => {
                let Some(backup) = importer.backups.get(i) else {
                    return;
                };
                let buttons = [(Hit::ImportUndo(i), "Undo", false)];
                let right = Self::import_right(ui, rect, &buttons);
                let label = match &backup.profile {
                    Some(profile) => format!("{} · {profile}", backup.label),
                    None => backup.label.clone(),
                };
                let count = backup.items.len();
                let noun = if count == 1 { "setting" } else { "settings" };
                let hint = format!("{} · {count} {noun}", import_time(&backup.created));
                self.import_text(ui, rect, right, (&label, &hint), white);
                self.import_buttons(ui, rect, &buttons);
            }
            ImportLine::Header => {
                let Some(plan) = &importer.plan else {
                    return;
                };
                let buttons = [(Hit::ImportBack, "Back", false)];
                let right = Self::import_right(ui, rect, &buttons);
                let title = format!("Choose what to import from {}", plan.label);
                self.import_text(
                    ui,
                    rect,
                    right,
                    (&title, "Switch off what you want to keep"),
                    white,
                );
                self.import_buttons(ui, rect, &buttons);
            }
            ImportLine::Group(g) => {
                let Some(group) = importer.plan.as_ref().and_then(|plan| plan.groups.get(g)) else {
                    return;
                };
                let (picked, total) = importer.group_state(g);
                let hint = if total == 0 {
                    "No changes".to_string()
                } else {
                    format!("{picked} of {total}")
                };
                let switch = Self::right_control(rect, SWITCH_W, SWITCH_H);
                self.import_text(
                    ui,
                    rect,
                    switch.x,
                    (importer::group_name(group.group), &hint),
                    white,
                );
                if total > 0 {
                    self.toggle(ui, switch, Hit::ImportGroup(g), picked == total);
                }
            }
            ImportLine::Item(n) => {
                let Some(item) = importer.plan.as_ref().and_then(|plan| plan.items().nth(n)) else {
                    return;
                };
                let row = Rect::new(rect.x + 8.0, rect.y, rect.w - 8.0, rect.h);
                let label = importer::item_label(&item.id, &item.label);
                let imported = importer::value_text(Some(&item.imported));
                let mut hint = if item.unchanged {
                    format!("Already the same: {imported}")
                } else {
                    format!(
                        "{} » {imported}",
                        importer::value_text(item.current.as_ref())
                    )
                };
                if item.best_effort {
                    hint.push_str(" · best effort");
                }
                let switch = Self::right_control(row, SWITCH_W, SWITCH_H);
                let swatch = importer::color_of(Some(&item.imported));
                let right = if swatch.is_some() {
                    switch.x - 16.0
                } else {
                    switch.x
                };
                self.import_text(ui, row, right, (&label, &hint), white);
                if let Some(color) = swatch {
                    let at = Rect::new(switch.x - 14.0, row.y + (row.h - 9.0) / 2.0, 9.0, 9.0);
                    ui.rect(at.x, at.y, at.w, at.h, rgba_color(color), 2.0);
                    ui.stroke(at.x, at.y, at.w, at.h, self.palette.divider, 2.0, 0.6);
                }
                if !item.unchanged {
                    let on = importer.selected.contains(&item.id);
                    self.toggle(ui, switch, Hit::ImportItem(n), on);
                }
            }
            ImportLine::Toggle(hit, count) => {
                let label = match (hit, importer.show_unchanged, importer.show_unmapped) {
                    (Hit::ImportUnchanged, true, _) => format!("Hide unchanged ({count})"),
                    (Hit::ImportUnchanged, false, _) => format!("Show unchanged ({count})"),
                    (_, _, true) => format!("Hide not imported ({count})"),
                    _ => format!("Not imported ({count})"),
                };
                let w = LABEL.width(ui, &label) + 16.0;
                let button = Rect::new(rect.x, rect.y + (rect.h - 15.0) / 2.0, w, 15.0);
                self.button(ui, button, hit, &label, false);
            }
            ImportLine::Unmapped(i) => {
                let Some(entry) = importer.plan.as_ref().and_then(|plan| plan.unmapped.get(i))
                else {
                    return;
                };
                let row = Rect::new(rect.x + 8.0, rect.y, rect.w - 8.0, rect.h);
                let text = (entry.item.as_str(), importer::reason_text(entry.reason));
                self.import_text(ui, row, row.x + row.w, text, self.palette.muted);
            }
            ImportLine::Apply => {
                let count = importer.selected_count();
                let label = match count {
                    0 => "Nothing to apply".to_string(),
                    1 => "Apply 1 change".to_string(),
                    n => format!("Apply {n} changes"),
                };
                self.import_buttons(ui, rect, &[(Hit::ImportApply, &label, true)]);
            }
        }
    }

    fn draw_row(&mut self, ui: &mut Ui, rect: Rect, row: Row, mods: &Mods) {
        let (label, hint) = row.text();
        let entry = match row {
            Row::ThemeEntry(n) => self
                .theme_share
                .files()
                .get(n)
                .map(|file| file.stem.clone()),
            _ => None,
        };
        let label = match &entry {
            Some(name) => fit(ui, name, 6.0, Weight::Regular, rect.w * 0.45),
            None => label.to_string(),
        };
        let status = match row {
            Row::Preset => Some(match self.game.performance_preset() {
                Some(preset) => format!("{} is on", preset.label()),
                None => "Custom".to_string(),
            }),
            Row::LauncherTheme => Some(match (&self.studio_note, &self.look) {
                (Some(note), _) => note.clone(),
                (None, Some(look)) => look.name.clone(),
                (None, None) if mods.config.launcher_theme => {
                    "None chosen in the launcher".to_string()
                }
                (None, None) => "Off".to_string(),
            }),
            _ => None,
        };
        let hint = status.as_deref().unwrap_or(hint);
        let text = (label.as_str(), (!hint.is_empty()).then_some(hint));
        self.help_row(ui, rect, text, Help::Row(row));
        let editor = mods.config.hud_editor;
        match row {
            Row::LauncherTheme => {
                let seg = Self::right_control(rect, 72.0, 14.0);
                let edit = Rect::new(seg.x - 62.0, seg.y, 56.0, seg.h);
                self.button(ui, edit, Hit::EditTheme, "Edit theme", false);
                let on = mods.config.launcher_theme;
                let choices = [
                    (Hit::LauncherTheme(true), "On", on),
                    (Hit::LauncherTheme(false), "Off", !on),
                ];
                self.segmented(ui, seg, &choices);
            }
            Row::Theme => {
                let seg = Self::right_control(rect, 176.0, 14.0);
                let themes = MenuTheme::ALL.map(|theme| {
                    let label = match theme {
                        MenuTheme::Default => "Mako",
                        MenuTheme::Sakura => "Sakura",
                        MenuTheme::Autumn => "Autumn",
                        MenuTheme::Winter => "Winter",
                    };
                    (Hit::Theme(theme), label, mods.config.menu_theme == theme)
                });
                self.segmented(ui, seg, &themes);
            }
            Row::Wallpaper => {
                let seg = Self::right_control(rect, 132.0, 14.0);
                let current = mods.config.wallpaper;
                let modes = [
                    (Wallpaper::Theme, "Picture"),
                    (Wallpaper::Panorama, "Panorama"),
                    (Wallpaper::Off, "Off"),
                ]
                .map(|(mode, label)| {
                    let on = match mode {
                        Wallpaper::Theme => {
                            matches!(current, Wallpaper::Theme | Wallpaper::Picture(_))
                        }
                        other => current == other,
                    };
                    (Hit::WallpaperMode(mode), label, on)
                });
                self.segmented(ui, seg, &modes);
            }
            Row::Accent => {
                let swatch = Self::right_control(rect, 22.0, 12.0);
                let accent = (mods.config.accent & 0xff_ffff) << 8 | 0xff;
                self.swatch(ui, swatch, ColorTarget::Accent, accent);
                let dot = 9.0;
                let gap = 3.5;
                let mut dx = swatch.x - 8.0 - ACCENTS.len() as f32 * (dot + gap);
                for (n, color) in ACCENTS.into_iter().enumerate() {
                    let at = Rect::new(dx, rect.y + (rect.h - dot) / 2.0, dot, dot);
                    let hit = Hit::Preset(ColorTarget::Accent, n);
                    ui.rect(at.x, at.y, at.w, at.h, rgb(color), dot / 2.0);
                    if color == mods.config.accent & 0xff_ffff || self.is_hovered(hit) {
                        outline(ui, at, rgba(TEXT, 0.85), dot / 2.0);
                    }
                    self.push(at, hit);
                    dx += dot + gap;
                }
            }
            Row::PanelOpacity => {
                let track = Self::right_control(rect, SLIDER_W, SLIDER_H);
                let text = format!("{:.0}%", mods.config.panel_opacity * 100.0);
                let value = self.slider_value(SliderTarget::PanelOpacity, mods);
                self.slider(ui, track, SliderTarget::PanelOpacity, value, &text);
            }
            Row::ButtonStyle => {
                let seg = Self::right_control(rect, 110.0, 14.0);
                let styles = ButtonStyle::ALL.map(|style| {
                    (
                        Hit::ButtonStyle(style),
                        style.name(),
                        mods.config.button_style == style,
                    )
                });
                self.segmented(ui, seg, &styles);
            }
            Row::Blur | Row::Guides | Row::Snap => {
                let (hit, on) = match row {
                    Row::Blur => (Hit::EditorBlur, editor.blur),
                    Row::Guides => (Hit::EditorGuides, editor.guides),
                    _ => (Hit::EditorSnap, editor.snap),
                };
                let switch = Self::right_control(rect, SWITCH_W, SWITCH_H);
                self.toggle(ui, switch, hit, on);
            }
            Row::ResetLayout => {
                let button = Self::right_control(rect, 52.0, 15.0);
                self.button(ui, button, Hit::ResetLayout, "Reset", false);
            }
            Row::ThemeCode | Row::ThemeFile => {
                let (first, second) = if row == Row::ThemeCode {
                    ((ThemeHit::Copy, "Copy"), (ThemeHit::Paste, "Paste"))
                } else {
                    ((ThemeHit::Export, "Export"), (ThemeHit::Folder, "Folder"))
                };
                let pair = Self::right_control(rect, 108.0, 15.0);
                for (n, (action, label)) in [first, second].into_iter().enumerate() {
                    let at = Rect::new(pair.x + n as f32 * 56.0, pair.y, 52.0, pair.h);
                    self.button(ui, at, Hit::ThemeShare(action), label, false);
                }
            }
            Row::ThemeEntry(n) => {
                let button = Self::right_control(rect, 52.0, 15.0);
                self.button(
                    ui,
                    button,
                    Hit::ThemeShare(ThemeHit::Apply(n)),
                    "Apply",
                    false,
                );
            }
            Row::Preset => {
                let seg = Self::right_control(rect, 150.0, 14.0);
                let active = self.game.performance_preset();
                let parts = PerformancePreset::ALL.map(|preset| {
                    (
                        Hit::PerfPreset(preset),
                        preset.label(),
                        active == Some(preset),
                    )
                });
                self.segmented(ui, seg, &parts);
            }
            Row::Slider(slider) => {
                let track = Self::right_control(rect, SLIDER_W, SLIDER_H);
                let target = SliderTarget::Game(slider);
                let text = label_value(self.game.label(slider));
                let value = self.slider_value(target, mods);
                self.slider(ui, track, target, value, &text);
            }
            Row::Flag(flag) => {
                let switch = Self::right_control(rect, SWITCH_W, SWITCH_H);
                self.toggle(ui, switch, Hit::Flag(flag), flag.get(&self.game));
            }
            Row::Cycle(cycle) => {
                let control = Self::right_control(rect, 96.0, 14.0);
                let value = cycle.value(&self.game);
                let hits = (Hit::Cycle(cycle, -1), Hit::Cycle(cycle, 1));
                self.choice_control(ui, control, hits, &value);
            }
        }
    }

    fn mod_items(info: &ModInfo) -> Vec<Item> {
        let style = |slot: &usize| STYLE_KEYS.contains(&info.settings[*slot].key);
        let slots: Vec<usize> = (0..info.settings.len()).collect();
        let general: Vec<usize> = slots.iter().copied().filter(|s| !style(s)).collect();
        let styled: Vec<usize> = slots.iter().copied().filter(style).collect();
        let mut items = Vec::new();
        if !general.is_empty() {
            items.push(Item::Section("Options"));
            if info.id == mako_mods::SHADERS {
                items.extend([Item::ShaderPack, Item::ShaderOptions, Item::ShaderStatus]);
            }
            items.extend(general.into_iter().map(Item::Setting));
            if info.id == NICK_HIDER {
                items.push(Item::NickText);
            }
        }
        if !styled.is_empty() || info.hud.is_some() {
            items.push(Item::Section("Style"));
            items.extend(styled.into_iter().map(Item::Setting));
            if info.hud.is_some() {
                items.push(Item::Scale);
            }
        }
        items
    }

    fn item_height(item: Item) -> f32 {
        match item {
            Item::Section(_) => SECTION_H,
            Item::Setting(_)
            | Item::Scale
            | Item::NickText
            | Item::ShaderOptions
            | Item::ShaderStatus => ROW_H + ROW_GAP,
            Item::ShaderPack => shaders::PACK_CARD_H + ROW_GAP,
        }
    }

    fn draw_mod(
        &mut self,
        ui: &mut Ui,
        body: Rect,
        index: usize,
        mods: &Mods,
        frame: &HudFrame,
        gui_scale: f32,
    ) -> Option<HealthPreview> {
        let info = &BUILTIN[index];
        let back = Rect::new(body.x, body.y, 20.0, 20.0);
        if self.is_focused(Hit::Back) {
            outline(ui, back, self.palette.accent, 5.0);
        }
        let fill = if self.is_hovered(Hit::Back) {
            self.palette.control_hover
        } else {
            self.palette.control
        };
        ui.rect(back.x, back.y, back.w, back.h, fill, 5.0);
        chevron_left(ui, (back.x + 9.5, back.y + 10.0), 3.2, rgb(TEXT));
        self.push(back, Hit::Back);
        let locked = mods.reason(info.id);
        let enabled = locked.is_none() && mods.config.enabled(info.id);
        let icon_color = if locked.is_some() {
            self.palette.muted
        } else {
            rgb(TEXT)
        };
        mod_icon(ui, info.id, (body.x + 35.0, body.y + 10.0), 7.0, icon_color);
        ui.text(
            body.x + 49.0,
            body.y - 1.5,
            info.name,
            8.4,
            Weight::SemiBold,
            rgb(TEXT),
        );
        let (detail, color) = if self.capture.is_some() {
            (
                "Press a key, a mouse button or two keys together. Esc cancels, Backspace clears.",
                self.palette.accent_text,
            )
        } else {
            (info.description, self.palette.muted)
        };
        let detail = fit(ui, detail, 5.2, Weight::Regular, body.w - 140.0);
        ui.text(
            body.x + 49.0,
            body.y + 11.0,
            &detail,
            5.2,
            Weight::Regular,
            color,
        );
        let state = Rect::new(body.x + body.w - 70.0, body.y + 2.0, 70.0, GEAR_BUTTON);
        self.state_button(ui, state, index, locked.is_some(), enabled);

        let mut y = body.y + 32.0;
        if let Some(reason) = locked {
            let rect = Rect::new(body.x, y, body.w * 0.56, 18.0);
            ui.rect(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                self.palette.accent_soft,
                5.0,
            );
            lock_icon(ui, (rect.x + 9.0, rect.y + 9.0), 2.8, self.palette.accent);
            let text = fit(ui, reason, 5.2, Weight::Regular, rect.w - 24.0);
            let ty = rect.y + (rect.h - ui.line_height(5.2)) / 2.0;
            ui.text(rect.x + 18.0, ty, &text, 5.2, Weight::Regular, rgb(TEXT));
            y += 18.0 + GAP;
        }

        if info.id == CUSTOM_CROSSHAIR {
            let editor = self.crosshair_editor;
            let mut x = body.x;
            for (hit, label, active) in [
                (Hit::CrosshairTab(false), "Settings", !editor),
                (Hit::CrosshairTab(true), "Draw your own", editor),
            ] {
                self.button(ui, Rect::new(x, y, 100.0, 18.0), hit, label, active);
                x += 100.0 + 6.0;
            }
            if mods.config.crosshair_pixels().is_some() {
                let rect = Rect::new(x, y, 120.0, 18.0);
                self.button(
                    ui,
                    rect,
                    Hit::UseCrosshairShape,
                    "Use shape settings",
                    false,
                );
            }
            y += 18.0 + GAP;
            if editor {
                self.draw_crosshair(ui, Rect::new(body.x, y, body.w, body.y + body.h - y), mods);
                return None;
            }
        }
        if info.id == mako_mods::SHADERS {
            self.shader_sync(mods);
            if self.shaders.options_open() {
                let rest = Rect::new(body.x, y, body.w, body.y + body.h - y);
                self.draw_pack_options(ui, rest, mods);
                return None;
            }
        }
        let column = (body.w * 0.58).floor();
        let list = Rect::new(body.x, y, column, body.y + body.h - y);
        let mut items = Self::mod_items(info);
        if !self.shaders.has_options() {
            items.retain(|&item| item != Item::ShaderOptions);
        }
        let content = items
            .iter()
            .map(|&item| Self::item_height(item))
            .sum::<f32>()
            - ROW_GAP;
        self.list_scroll.set_max(content - list.h);
        if let Some(settings_search::Target::Mod(_, Some(target))) = self.search_target.take() {
            let top = items
                .iter()
                .copied()
                .take_while(|&item| item != target)
                .map(Self::item_height)
                .sum::<f32>();
            self.list_scroll.by(top);
            self.list_scroll.finish();
        }
        let offset = self.list_scroll.offset();
        let mut row_y = list.y - offset;
        self.set_clip(ui, Some(list));
        for &item in &items {
            let height = Self::item_height(item);
            if row_y + height < list.y || row_y > list.y + list.h {
                row_y += height;
                continue;
            }
            let row = Rect::new(list.x, row_y, list.w - 8.0, ROW_H);
            match item {
                Item::Section(title) => self.section(ui, (row.x, row_y), row.w, title),
                Item::Setting(slot) => self.draw_setting(ui, row, index, slot, mods),
                Item::NickText => self.nick_row(ui, row, mods),
                Item::ShaderPack => {
                    let card = Rect::new(row.x, row.y, row.w, shaders::PACK_CARD_H);
                    self.shader_pack_list(ui, card, mods);
                }
                Item::ShaderOptions => self.pack_options_row(ui, row),
                Item::ShaderStatus => self.shader_status_row(ui, row, mods),
                Item::Scale => {
                    self.setting_row(ui, row, "Scale", None);
                    let track = Self::right_control(row, SLIDER_W, SLIDER_H);
                    let scale = mods.config.placement(info.id).map_or(1.0, |p| p.scale);
                    let text = format!("{:.0}%", scale * 100.0);
                    let target = SliderTarget::Scale(index);
                    let value = self.slider_value(target, mods);
                    self.slider(ui, track, target, value, &text);
                }
            }
            row_y += height;
        }
        self.set_clip(ui, None);
        self.scrollbar(
            ui,
            Rect::new(list.x + list.w - 2.5, list.y, 2.5, list.h),
            self.list_scroll,
            content,
        );

        let right = Rect::new(
            body.x + column + 12.0,
            y,
            body.w - column - 12.0,
            body.y + body.h - y,
        );
        let well = Rect::new(right.x, right.y, right.w, (right.h - 24.0).max(60.0));
        ui.rect(well.x, well.y, well.w, well.h, self.palette.well, 7.0);
        ui.stroke(
            well.x,
            well.y,
            well.w,
            well.h,
            self.palette.divider,
            7.0,
            0.6,
        );
        let buttons_y = well.y + well.h + 6.0;
        let half = ((right.w - 6.0) / 2.0).floor();
        let reset = if info.movable_hud() {
            Rect::new(right.x, buttons_y, half, 18.0)
        } else {
            Rect::new(right.x, buttons_y, right.w, 18.0)
        };
        self.button(ui, reset, Hit::ResetMod(index), "Reset", false);
        if info.movable_hud() {
            let edit = Rect::new(right.x + half + 6.0, buttons_y, half, 18.0);
            self.button(ui, edit, Hit::EditHud, "Edit position", false);
        }
        if info.id == CUSTOM_CROSSHAIR {
            ui.rect(well.x, well.y, well.w, well.h, rgb(0x808080), 7.0);
            let center = (well.x + well.w / 2.0, well.y + well.h / 2.0);
            Crosshair::from_config(&mods.config)
                .for_preview()
                .draw(ui, center, false);
            let label = rgb(0xe8e8e8);
            ui.text(
                well.x + 7.0,
                well.y + 4.0,
                "Preview",
                4.6,
                Weight::Regular,
                label,
            );
            return None;
        }
        if info.id == mako_mods::ZOOM {
            zoom_controls(ui, well, mods, self.palette);
            return None;
        }
        if info.id == mako_mods::CUSTOM_SKY {
            ui.split_for_models();
            self.sky_preview = Some(SkyPreview {
                rect: sky_rect(ui.scale(), well),
                look: crate::visual::custom_sky(&mods.config),
            });
            ui.text(
                well.x + 7.0,
                well.y + 4.0,
                "Preview",
                4.6,
                Weight::Regular,
                self.palette.muted,
            );
            return None;
        }
        let health = if info.id == mako_mods::HEALTH_INDICATOR {
            ui.split_for_models();
            Some(fitted(ui, well, HealthPreview::SIZE, 4.0, |ui, origin| {
                HealthPreview::new(ui, origin, self.cursor, gui_scale)
            }))
        } else {
            preview(ui, well, info, mods, frame, self.palette.muted);
            None
        };
        ui.text(
            well.x + 7.0,
            well.y + 4.0,
            "Preview",
            4.6,
            Weight::Regular,
            self.palette.muted,
        );
        health
    }

    fn draw_setting(&mut self, ui: &mut Ui, row: Rect, index: usize, slot: usize, mods: &Mods) {
        let info = &BUILTIN[index];
        let def = &info.settings[slot];
        self.help_row(ui, row, (def.label, None), Help::Setting(index, slot));
        match def.kind {
            SettingKind::Toggle { .. } => {
                let on = mods.config.flag(info.id, def.key);
                let rect = Self::right_control(row, SWITCH_W, SWITCH_H);
                self.toggle(ui, rect, Hit::Setting(index, slot, 1), on);
            }
            SettingKind::Choice { .. } => {
                let value = setting_text(info, slot, mods);
                let control = Self::right_control(row, 84.0, 14.0);
                let hits = (Hit::Setting(index, slot, -1), Hit::Setting(index, slot, 1));
                self.choice_control(ui, control, hits, &value);
            }
            SettingKind::Range { .. } => {
                let text = setting_text(info, slot, mods);
                let track = Self::right_control(row, SLIDER_W, SLIDER_H);
                let target = SliderTarget::Range(index, slot);
                let value = self.slider_value(target, mods);
                self.slider(ui, track, target, value, &text);
            }
            SettingKind::Key { .. } => {
                let chip = Self::right_control(row, 84.0, 14.0);
                self.key_chip(ui, chip, index, slot, mods);
            }
            SettingKind::Color { .. } => {
                let color = mods.config.color(info.id, def.key);
                let rect = Self::right_control(row, 22.0, 12.0);
                self.swatch(ui, rect, ColorTarget::Mod(index, slot), color);
                let hex = format!("#{:06X}", color >> 8);
                let tw = ui.text_width(&hex, 4.6, Weight::Regular);
                let ty = row.y + (row.h - ui.line_height(4.6)) / 2.0;
                let muted = self.palette.muted;
                ui.text(rect.x - tw - 5.0, ty, &hex, 4.6, Weight::Regular, muted);
            }
        }
    }

    fn nick_row(&mut self, ui: &mut Ui, row: Rect, mods: &Mods) {
        self.setting_row(
            ui,
            row,
            "Name text",
            Some("Shown instead of your name. Type & and a code for a colour."),
        );
        let hit = Hit::NickField;
        let rect = Self::right_control(row, 84.0, 12.0);
        let editing = self.nick_edit.is_some();
        let text = match &self.nick_edit {
            Some(field) => format!("{}|", field.text()),
            None => codes_to_ampersand(mods.config.nick_text()),
        };
        let fill = if editing {
            self.palette.accent_soft
        } else if self.is_hovered(hit) {
            self.palette.control_hover
        } else {
            self.palette.control
        };
        ui.rect(rect.x, rect.y, rect.w, rect.h, fill, 3.0);
        let edge = if editing {
            self.palette.accent
        } else {
            self.palette.divider
        };
        ui.stroke(rect.x, rect.y, rect.w, rect.h, edge, 3.0, 0.7);
        if self.is_focused(hit) {
            outline(ui, rect, self.palette.accent, 3.0);
        }
        let text = fit(ui, &text, 5.0, Weight::SemiBold, rect.w - 6.0);
        centered_text(ui, rect, &text, 5.0, Weight::SemiBold, rgb(TEXT));
        self.push(rect, hit);
    }

    fn draw_crosshair(&mut self, ui: &mut Ui, body: Rect, mods: &Mods) {
        let crosshair = Crosshair::from_config(&mods.config);
        let pixels = crosshair.pixels();
        let (pad, side) = (8.0, 112.0);
        let room = (body.h - 2.0 * pad).min(body.w - side - 12.0 - 2.0 * pad);
        let cell = (room / CROSSHAIR_GRID as f32).floor().clamp(2.0, 13.0);
        let extent = CROSSHAIR_GRID as f32 * cell;
        let frame = Rect::new(
            (body.x + (body.w - extent - 2.0 * pad - 12.0 - side) / 2.0).round(),
            body.y,
            extent + 2.0 * pad,
            extent + 2.0 * pad,
        );
        ui.rect(frame.x, frame.y, frame.w, frame.h, self.palette.well, 8.0);
        ui.stroke(
            frame.x,
            frame.y,
            frame.w,
            frame.h,
            self.palette.divider,
            8.0,
            0.6,
        );
        let grid = Rect::new(frame.x + pad, frame.y + pad, extent, extent);
        self.paint_grid = Some(grid);
        let line = (1.0 / ui.scale()).min(0.5);
        for i in 0..=CROSSHAIR_GRID {
            let edge = i as f32 * cell;
            ui.rect(
                grid.x + edge,
                grid.y,
                line,
                extent,
                self.palette.divider,
                0.0,
            );
            ui.rect(
                grid.x,
                grid.y + edge,
                extent,
                line,
                self.palette.divider,
                0.0,
            );
        }
        let center = CROSSHAIR_GRID as f32 / 2.0 * cell;
        ui.rect(
            grid.x + center - 1.0,
            grid.y + center - 1.0,
            2.0,
            2.0,
            self.palette.accent,
            1.0,
        );
        crate::crosshair::draw_pixels(ui, pixels, (grid.x, grid.y), cell, crosshair.color());

        let x = frame.x + frame.w + 12.0;
        let preview = Rect::new(x, frame.y, side, 64.0);
        ui.rect(
            preview.x,
            preview.y,
            preview.w,
            preview.h,
            rgb(0x808080),
            8.0,
        );
        ui.stroke(
            preview.x,
            preview.y,
            preview.w,
            preview.h,
            self.palette.divider,
            8.0,
            0.6,
        );
        ui.text(
            preview.x + 8.0,
            preview.y + 5.0,
            "Preview",
            5.0,
            Weight::Regular,
            rgb(0xe8e8e8),
        );
        crosshair.draw(
            ui,
            (
                preview.x + preview.w / 2.0,
                preview.y + preview.h / 2.0 + 4.0,
            ),
            false,
        );
        let mut y = preview.y + preview.h + 10.0;
        for text in ["Left click paints.", "Right click erases."] {
            ui.text(x, y, text, 5.5, Weight::Regular, self.palette.muted);
            y += 9.0;
        }
        let mut y = (y + 7.0).max(frame.y + frame.h - 36.0 - GAP);
        for (hit, label) in [
            (Hit::ClearCrosshair, "Clear"),
            (Hit::ResetCrosshair, "Reset"),
        ] {
            self.button(ui, Rect::new(x, y, side, 18.0), hit, label, false);
            y += 18.0 + GAP;
        }
    }

    fn draw_editor(
        &mut self,
        ui: &mut Ui,
        view: Viewport,
        mods: &Mods,
        frame: &HudFrame,
        over_hub: bool,
    ) {
        let thin = 1.0 / view.gui();
        let editing = HudFrame {
            sample: true,
            ..*frame
        };
        if mods.config.hud_editor.guides
            && let Some(drag) = self.drag
            && let Some(&(_, rect, _)) = self.elements.iter().find(|(id, ..)| *id == drag.id)
        {
            alignment_guides(ui, rect, drag.guides, thin, self.palette.accent);
        }
        let point = self.gui_point(view);
        let hovered = self.drag.map(|d| d.id).or_else(|| {
            if over_hub {
                return None;
            }
            self.handle_at(point).map(|(id, ..)| id).or_else(|| {
                self.elements
                    .iter()
                    .rev()
                    .find(|(_, rect, _)| rect.contains(point))
                    .map(|(id, ..)| *id)
            })
        });
        self.editor_hover = hovered;
        for &(id, rect, scale) in &self.elements {
            let active = hovered == Some(id);
            ui.swap_mc_font();
            hud_mods::draw_scaled(ui, id, &mods.config, &editing, rect, scale);
            ui.swap_mc_font();
            let edge = if active {
                self.palette.accent
            } else {
                self.palette.border
            };
            let (x0, y0, x1, y1) = (
                rect.x - 1.0,
                rect.y - 1.0,
                rect.x + rect.w + 1.0,
                rect.y + rect.h + 1.0,
            );
            ui.rect(x0, y0, x1 - x0, thin, edge, 0.0);
            ui.rect(x0, y1 - thin, x1 - x0, thin, edge, 0.0);
            ui.rect(x0, y0, thin, y1 - y0, edge, 0.0);
            ui.rect(x1 - thin, y0, thin, y1 - y0, edge, 0.0);
            for corner in Corner::ALL {
                let handle = corner.handle(rect);
                ui.rect(handle.x, handle.y, handle.w, handle.h, edge, 0.5);
            }
            if active && self.drag.is_none() {
                let gear = Self::gear_rect(rect);
                let on_gear = gear.contains(point);
                let (fill, edge) = if on_gear {
                    (self.palette.accent, rgb(TEXT))
                } else {
                    (rgb(0x15171b), alpha(self.palette.accent, 0.9))
                };
                ui.rect(gear.x, gear.y, gear.w, gear.h, fill, 2.0);
                ui.stroke(gear.x, gear.y, gear.w, gear.h, edge, 2.0, thin);
                let center = (gear.x + gear.w / 2.0, gear.y + gear.h / 2.0);
                gear_icon(ui, center, gear.w * 0.42, rgb(TEXT));
            }
            if active && let Some(name) = self.element_name(id) {
                let label = format!("{name}  {}%", (scale * 100.0).round());
                let width = ui.text_width(&label, 5.0, Weight::SemiBold) + 8.0;
                let above = if rect.y > 12.0 {
                    rect.y - 11.0
                } else {
                    rect.y + rect.h + 2.0
                };
                ui.rect(rect.x - 1.0, above, width, 9.0, self.palette.selected, 2.0);
                ui.text(
                    rect.x + 3.0,
                    above + 0.75,
                    &label,
                    5.0,
                    Weight::SemiBold,
                    rgb(TEXT),
                );
            }
        }
    }

    fn draw_editor_hub(&mut self, ui: &mut Ui, (w, h): (f32, f32)) {
        const EMPTY: &str = "Turn on a HUD mod in the mod menu to place it here.";
        let glass = |amount: f32| rgba(0x0c0d10, amount);
        let (brand_w, _) = brand::lockup_size(ui, EDITOR_BRAND, false);
        let main = editor_hub_mods_button((w, h));
        let row = main.y;
        let top = row - brand::mark_lockup_height(EDITOR_BRAND) - 12.0;
        let at = ((w - brand_w) / 2.0, top);
        let shadow = brand::Colors::flat(rgba(0, 0.4));
        brand::lockup(ui, (at.0 + 0.7, at.1 + 0.7), EDITOR_BRAND, false, shadow);
        brand::lockup(ui, at, EDITOR_BRAND, false, self.palette.brand);
        let round = HUB_BUTTON / 2.0;
        if self.is_focused(Hit::EditorMods) {
            outline(ui, main, self.palette.accent, round);
        }
        let hovered = self.is_hovered(Hit::EditorMods);
        let fill = glass(if hovered { 0.62 } else { 0.42 });
        ui.rect(main.x, main.y, main.w, main.h, fill, round);
        if hovered {
            let edge = alpha(self.palette.accent, 0.7);
            ui.stroke(main.x, main.y, main.w, main.h, edge, round, 0.6);
        }
        let label = "Mods";
        let start = main.x + (main.w - LABEL.width(ui, label) - 13.0) / 2.0;
        mods_icon(ui, (start + 4.0, main.y + main.h / 2.0), 3.8, rgb(TEXT));
        LABEL.draw(
            ui,
            (
                start + 13.0,
                main.y + (main.h - ui.line_height(LABEL.size)) / 2.0,
            ),
            label,
            rgb(TEXT),
        );
        self.push(main, Hit::EditorMods);
        let draw_shop: fn(&mut Ui, (f32, f32), f32, Color) = shop_icon;
        let [_, (shop, _), (locker, _)] = editor_hub_buttons((w, h));
        let sides = [
            (Hit::Shop, shop, draw_shop),
            (Hit::Locker, locker, cosmetics_icon),
        ];
        let sides: &[_] = if self.only.is_some() { &[] } else { &sides };
        for &(hit, side, draw) in sides {
            let hovered = self.is_hovered(hit);
            if hovered {
                ui.rect(side.x, side.y, side.w, side.h, glass(0.42), round);
            }
            let color = rgba(TEXT, if hovered { 0.95 } else { 0.7 });
            let middle = (side.x + HUB_BUTTON / 2.0, side.y + HUB_BUTTON / 2.0);
            draw(ui, (middle.0 + 0.5, middle.1 + 0.5), 5.8, rgba(0, 0.45));
            draw(ui, middle, 5.8, color);
            self.push(side, hit);
        }
        let hint = if self.is_hovered(Hit::Shop) {
            "Store"
        } else if self.is_hovered(Hit::Locker) {
            "Locker"
        } else if self.elements.is_empty() {
            EMPTY
        } else {
            return;
        };
        let line = Rect::new(0.0, row + HUB_BUTTON + 9.0, w, 8.0);
        centered_text(
            ui,
            Rect::new(line.x + 0.4, line.y + 0.4, line.w, line.h),
            hint,
            4.6,
            Weight::Regular,
            rgba(0, 0.55),
        );
        centered_text(ui, line, hint, 4.6, Weight::Regular, rgba(TEXT, 0.8));
    }
}

fn alignment_guides(
    ui: &mut Ui,
    rect: Rect,
    (x, y): (Option<f32>, Option<f32>),
    pixel: f32,
    mut color: Color,
) {
    let (w, h) = ui.size();
    let gap = 4.0 * pixel;
    let tick = 6.0 * pixel;
    let bounds = 9.0 * pixel;
    color[3] = 0.9;
    if let Some(x) = x {
        let (start, end) = (rect.y - gap, rect.y + rect.h + gap);
        if start > bounds {
            ui.line((x, bounds), (x, start), pixel, color);
        }
        if end < h - bounds {
            ui.line((x, end), (x, h - bounds), pixel, color);
        }
        for y in [bounds, h - bounds] {
            ui.line((x - tick, y), (x + tick, y), pixel, color);
        }
    }
    if let Some(y) = y {
        let (start, end) = (rect.x - gap, rect.x + rect.w + gap);
        if start > bounds {
            ui.line((bounds, y), (start, y), pixel, color);
        }
        if end < w - bounds {
            ui.line((end, y), (w - bounds, y), pixel, color);
        }
        for x in [bounds, w - bounds] {
            ui.line((x, y - tick), (x, y + tick), pixel, color);
        }
    }
}

fn zoom_controls(ui: &mut Ui, well: Rect, mods: &Mods, palette: Palette) {
    let id = mako_mods::ZOOM;
    let key = mods.config.key(id, "key");
    let key_name = bind_label(key);
    let (x, width) = (well.x + 12.0, well.w - 24.0);
    search_icon(ui, (x + 8.0, well.y + 19.0), 7.0, rgb(TEXT));
    ui.text(
        x + 22.0,
        well.y + 13.0,
        "Zoom controls",
        6.5,
        Weight::SemiBold,
        rgb(TEXT),
    );
    let scroll = if mods.config.flag(id, "scroll") {
        "Scroll up to zoom in or down to zoom out."
    } else {
        "Scrolling selects hotbar slots."
    };
    let hold = format!("Hold {key_name} to zoom.");
    let conflict = mods.active(mako_mods::FREELOOK)
        && mods.config.key(mako_mods::FREELOOK, "key").same_as(key);
    let lines = [
        (
            if conflict {
                "This key is used by Freelook."
            } else {
                &hold
            },
            if conflict {
                palette.accent_text
            } else {
                rgb(TEXT)
            },
        ),
        (scroll, palette.muted),
        ("Gameplay bindings take priority.", palette.muted),
    ];
    let mut y = well.y + 38.0;
    for (text, color) in lines {
        for line in wrap(ui, text, 5.5, width) {
            ui.text(x, y, &line, 5.5, Weight::Regular, color);
            y += 9.0;
        }
        y += 5.0;
    }
}

fn sky_rect(scale: f32, well: Rect) -> [u32; 4] {
    let px = |v: f32| (v * scale).round().max(0.0) as u32;
    let (left, top) = (px(well.x + 5.0), px(well.y + 14.0));
    let (right, bottom) = (px(well.x + well.w - 5.0), px(well.y + well.h - 5.0));
    [
        left,
        top,
        right.saturating_sub(left),
        bottom.saturating_sub(top),
    ]
}

fn preview(ui: &mut Ui, well: Rect, info: &ModInfo, mods: &Mods, frame: &HudFrame, muted: Color) {
    let sample = HudFrame {
        sample: true,
        ..*frame
    };
    if let Some(size) = hud_mods::element_size(info.id, &mods.config, &sample) {
        fitted(ui, well, size, 2.5, |ui, origin| {
            ui.swap_mc_font();
            hud_mods::paint(ui, info.id, &mods.config, &sample, origin, size);
            ui.swap_mc_font();
        });
    } else if let Some(size) = mod_preview::size(info.id) {
        fitted(ui, well, size, 4.0, |ui, origin| {
            mod_preview::paint(ui, info.id, mods, frame, origin);
        });
    } else {
        let r = (well.w.min(well.h) * 0.16).min(22.0);
        let center = (well.x + well.w / 2.0, well.y + well.h / 2.0 - r);
        mod_icon(ui, info.id, center, r, muted);
        let mut y = center.1 + r + 10.0;
        for line in wrap(ui, info.description, 5.5, well.w - 24.0) {
            let w = ui.text_width(&line, 5.5, Weight::Regular);
            let x = well.x + (well.w - w) / 2.0;
            ui.text(x, y, &line, 5.5, Weight::Regular, muted);
            y += ui.line_height(5.5);
        }
    }
}

fn fitted<R>(
    ui: &mut Ui,
    well: Rect,
    (w, h): (f32, f32),
    most: f32,
    paint: impl FnOnce(&mut Ui, (f32, f32)) -> R,
) -> R {
    let center = (well.x + well.w / 2.0, well.y + well.h / 2.0);
    let base = ui.scale();
    let raw = ((well.w - 12.0) / w).min((well.h - 10.0) / h).min(most);
    let fit = ((base * raw).floor().max(1.0)) / base;
    let (dw, dh) = (w * fit, h * fit);
    let x = (center.0 - dw / 2.0) * base;
    let y = (center.1 - dh / 2.0) * base;
    ui.set_scale(base * fit);
    let painted = paint(ui, (x.round() / (base * fit), y.round() / (base * fit)));
    ui.set_scale(base);
    painted
}

fn editor_hub_buttons(size: (f32, f32)) -> [(Rect, Hit); 3] {
    let main = editor_hub_mods_button(size);
    let side = |x: f32| Rect::new(x, main.y, HUB_BUTTON, HUB_BUTTON);
    [
        (main, Hit::EditorMods),
        (side(main.x - HUB_BUTTON - 5.0), Hit::Shop),
        (side(main.x + main.w + 5.0), Hit::Locker),
    ]
}

fn editor_hub_mods_button((w, h): (f32, f32)) -> Rect {
    let brand_h = brand::mark_lockup_height(EDITOR_BRAND);
    let total = brand_h + 12.0 + HUB_BUTTON + 9.0 + 8.0;
    let top = ((h - total) / 2.0).round();
    Rect::new(
        ((w - HUB_MODS_W) / 2.0).round(),
        top + brand_h + 12.0,
        HUB_MODS_W,
        HUB_BUTTON,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::Translations;
    use crate::font::BitmapFont;
    use crate::hud_mods::{Keys, SprintState};
    use crate::items::ItemIcons;
    use mako_mods::ModConfig;
    use mako_world::Inventory;

    #[test]
    fn november_mod_icons_draw_as_sprites() {
        let mut ui = Ui::new();
        for id in [
            mako_mods::ITEMS_2D,
            mako_mods::ITEM_PHYSICS,
            mako_mods::KILL_SOUNDS,
            mako_mods::NAMETAG,
            "action_bar",
            mako_mods::CUSTOM_SKY,
        ] {
            ui.begin(320, 180, 1.0);
            mod_icon(&mut ui, id, (16.0, 16.0), 8.0, rgb(TEXT));
            assert_eq!(ui.vertex_count(), 4, "{id}");
        }
    }

    struct Fixture {
        font: BitmapFont,
        items: ItemIcons,
        inventory: Inventory,
        lang: Translations,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                font: BitmapFont::from_atlas(&[]),
                items: ItemIcons::default(),
                inventory: Inventory::default(),
                lang: Translations::default(),
            }
        }

        fn frame(&self) -> HudFrame<'_> {
            HudFrame {
                font: &self.font,
                items: &self.items,
                inventory: &self.inventory,
                lang: &self.lang,
                server_ui: None,
                fps: 120,
                ping: None,
                item_count: None,
                playtime: 0,
                day: None,
                stopwatch: std::time::Duration::ZERO,
                combo: 0,
                ender_pearl: None,
                golden_apple: None,
                server: None,
                server_icon: None,
                memory: None,
                cps: (0, 0),
                keys: Keys::default(),
                position: Some((1.0, 2.0, 3.0)),
                yaw: 0.0,
                sprint: SprintState::Idle,
                sneak_toggled: false,
                potions: &[],
                block: None,
                packs: &[],
                server_pack: None,
                speed: None,
                saturation: None,
                action_bar: None,
                doll: false,
                modern: None,
                sample: false,
            }
        }
    }

    const VIEW: Viewport = Viewport {
        width: 1280,
        height: 720,
        gui_scale: 3,
    };

    fn draw(menu: &mut ModMenu, mods: &Mods, fixture: &Fixture) {
        let mut ui = Ui::new();
        ui.begin(VIEW.width, VIEW.height, 3.0);
        menu.anim_tick = Some(Instant::now());
        let _ = menu.draw(&mut ui, VIEW, mods, &fixture.frame());
        assert_eq!(ui.scale(), 3.0);
    }

    fn center_of(menu: &ModMenu, hit: Hit) -> (f32, f32) {
        let rect = menu
            .hits
            .iter()
            .find(|(_, h)| *h == hit)
            .map(|(r, _)| *r)
            .unwrap_or_else(|| panic!("{hit:?} is not on screen"));
        let s = VIEW.menu_scale();
        ((rect.x + rect.w / 2.0) * s, (rect.y + rect.h / 2.0) * s)
    }

    fn settle(menu: &mut ModMenu) {
        for _ in 0..20 {
            menu.advance(Some(0.25));
        }
    }

    fn lines(y: f32) -> MouseScrollDelta {
        MouseScrollDelta::LineDelta(0.0, y)
    }

    fn section_hit(section: Section) -> Hit {
        Hit::Section(SECTIONS.iter().position(|(s, ..)| *s == section).unwrap())
    }

    fn filter_hit(filter: Filter) -> Hit {
        Hit::Filter(FILTERS.iter().position(|(f, ..)| *f == filter).unwrap())
    }

    fn reveal(menu: &mut ModMenu, mods: &Mods, fixture: &Fixture, hit: Hit) -> bool {
        menu.list_scroll.reset();
        draw(menu, mods, fixture);
        for _ in 0..64 {
            if menu.hits.iter().any(|&(_, h)| h == hit) {
                return true;
            }
            menu.list_scroll.by(60.0);
            settle(menu);
            draw(menu, mods, fixture);
        }
        false
    }

    fn click(menu: &mut ModMenu, mods: &mut Mods, fixture: &Fixture, hit: Hit) -> Outcome {
        let (x, y) = center_of(menu, hit);
        menu.cursor(x, y, VIEW, mods, &fixture.frame());
        let outcome = menu.press(MouseButton::Left, VIEW, mods, &fixture.frame());
        menu.release(MouseButton::Left, mods);
        draw(menu, mods, fixture);
        outcome
    }

    fn drag_slider_to(
        menu: &mut ModMenu,
        mods: &mut Mods,
        fixture: &Fixture,
        target: SliderTarget,
        t: f32,
    ) {
        let rect = menu
            .hits
            .iter()
            .rev()
            .find(|(_, h)| *h == Hit::Slider(target))
            .map(|(r, _)| *r)
            .unwrap_or_else(|| panic!("{target:?} is not on screen"));
        let s = VIEW.menu_scale();
        let x = (rect.x + rect.w * t.min(0.999)) * s;
        let y = (rect.y + rect.h / 2.0) * s;
        menu.cursor(x, y, VIEW, mods, &fixture.frame());
        menu.press(MouseButton::Left, VIEW, mods, &fixture.frame());
        menu.release(MouseButton::Left, mods);
        draw(menu, mods, fixture);
    }

    #[test]
    fn a_held_button_shows_as_pressed_until_release() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        draw(&mut menu, &mods, &fixture);
        let hit = Hit::Toggle(0);
        let (x, y) = center_of(&menu, hit);
        menu.cursor(x, y, VIEW, &mut mods, &fixture.frame());
        let outcome = menu.press(MouseButton::Left, VIEW, &mut mods, &fixture.frame());
        assert!(outcome.click);
        assert_eq!(menu.pressed, Some(hit));
        menu.release(MouseButton::Left, &mut mods);
        assert_eq!(menu.pressed, None);
    }

    #[test]
    fn a_screen_from_the_server_closes_the_1_21_11_menu_saved_and_lets_go_of_the_keys() {
        use crate::v774_controls::Controls;
        use crate::v774_mod_menu::{MenuInput, MenuScreen, ModMenuHost, yield_to_screen};
        use crate::v774_mod_menu_host::Host;

        let fixture = Fixture::new();
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("mods.json");
        let mut mods = Mods::new(ModConfig::default(), Some(path.clone()));
        mods.config.set_enabled(mako_mods::FPS, true);
        let mut controls = Controls::new(&GameOptions::default());
        let forward = GameOptions::default()
            .keys
            .get(crate::keybinds::Action::Forward);
        controls.bind_changed(forward, true, false, Instant::now());
        assert!(controls.input().forward);

        let mut host = Host::new();
        let screen = MenuScreen {
            width: VIEW.width,
            height: VIEW.height,
            gui_scale: VIEW.gui_scale as f32,
        };
        host.open(screen);
        let mut ui = Ui::new();
        ui.begin(screen.width, screen.height, screen.gui_scale);
        host.draw(&mut ui, screen, &mods, &fixture.frame());
        let (_, rect, _) = *host
            .menu
            .elements
            .iter()
            .find(|(id, ..)| *id == mako_mods::FPS)
            .expect("the FPS widget");
        let g = screen.gui_scale;
        let at = |dx: f32, dy: f32| MenuInput::Cursor {
            x: (rect.x + rect.w / 2.0 + dx) * g,
            y: (rect.y + rect.h / 2.0 + dy) * g,
        };
        let press = MenuInput::Button {
            button: MouseButton::Left,
            pressed: true,
        };
        for input in [at(0.0, 0.0), press, at(60.0, 40.0)] {
            host.input(input, screen, false, false, &mut mods, &fixture.frame());
        }

        // The button is still down when the server's screen arrives.
        assert!(yield_to_screen(&mut host, &mods, &mut controls));
        assert!(!host.is_open());
        assert!(!controls.input().forward);
        let saved = ModConfig::load(&path).expect("mods.json");
        assert!(saved.enabled(mako_mods::FPS));
        assert!(saved.placement(mako_mods::FPS).is_some());
        assert!(!yield_to_screen(&mut host, &mods, &mut controls));
    }

    #[test]
    fn a_limited_menu_offers_only_its_mods_and_no_other_pages() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut config_on = |id| mods.config.set_enabled(id, true);
        config_on(mako_mods::FPS);
        config_on(mako_mods::CUSTOM_CROSSHAIR);
        let mut menu = ModMenu::new();
        menu.limit_to(crate::v774_mod_menu::has);
        menu.open(Page::HudEditor);
        draw(&mut menu, &mods, &fixture);
        let has = |menu: &ModMenu, hit| menu.hits.iter().any(|&(_, h)| h == hit);
        assert!(has(&menu, Hit::EditorMods));
        assert!(!has(&menu, Hit::Shop) && !has(&menu, Hit::Locker));
        assert!(menu.elements.iter().any(|(id, ..)| *id == mako_mods::FPS));
        click(&mut menu, &mut mods, &fixture, Hit::EditorMods);
        draw(&mut menu, &mods, &fixture);
        assert!(has(&menu, Hit::TabMods));
        for hit in [Hit::TabSettings, Hit::TabStore, Hit::TabPeakstone] {
            assert!(!has(&menu, hit), "{hit:?}");
        }
        assert!(
            menu.visible
                .iter()
                .all(|&i| crate::v774_mod_menu::has(BUILTIN[i].id))
        );
        assert_eq!(
            menu.visible.len(),
            BUILTIN
                .iter()
                .filter(|info| crate::v774_mod_menu::has(info.id))
                .count()
        );
        assert!(menu.key(KeyCode::Escape, None, false, &mut mods).closed);
        assert!(!menu.is_open());
    }

    #[test]
    fn menu_opens_the_mod_grid_and_rows_toggle() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.page, Page::Mods);
        assert_eq!(menu.visible.len(), BUILTIN.len());
        let fps = BUILTIN
            .iter()
            .position(|m| m.id == mako_mods::FPS)
            .unwrap_or(0);
        click(&mut menu, &mut mods, &fixture, Hit::Toggle(fps));
        assert!(mods.active(mako_mods::FPS));
        click(&mut menu, &mut mods, &fixture, Hit::Card(fps));
        assert_eq!(menu.page, Page::Mod(fps));
        click(&mut menu, &mut mods, &fixture, Hit::Setting(fps, 0, 1));
        assert!(!mods.config.flag(mako_mods::FPS, "background"));
        click(&mut menu, &mut mods, &fixture, Hit::Back);
        let outcome = click(&mut menu, &mut mods, &fixture, Hit::Close);
        assert!(outcome.closed && !menu.is_open());
    }

    #[test]
    fn crosshair_paints_continuous_strokes_erases_and_resets() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        let index = BUILTIN
            .iter()
            .position(|info| info.id == CUSTOM_CROSSHAIR)
            .unwrap();
        menu.open(Page::Mods);
        menu.show(Page::Mod(index));
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::CrosshairTab(true));
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::ClearCrosshair);
        let grid = menu.paint_grid.unwrap();
        let cell = grid.w / CROSSHAIR_GRID as f32;
        let point = |x: usize, y: usize| {
            (
                (grid.x + (x as f32 + 0.5) * cell) * VIEW.menu_scale(),
                (grid.y + (y as f32 + 0.5) * cell) * VIEW.menu_scale(),
            )
        };
        let (x, y) = point(3, 5);
        menu.cursor(x, y, VIEW, &mut mods, &frame);
        menu.press(MouseButton::Left, VIEW, &mut mods, &frame);
        let (x, y) = point(9, 5);
        menu.cursor(x, y, VIEW, &mut mods, &frame);
        menu.release(MouseButton::Left, &mut mods);
        let pixels = mods.config.crosshair_pixels().unwrap();
        assert!((3..=9).all(|x| pixels.is_set(x, 5)));
        assert!(!pixels.is_set(2, 5));

        menu.press(MouseButton::Right, VIEW, &mut mods, &frame);
        menu.release(MouseButton::Right, &mut mods);
        assert!(!mods.config.crosshair_pixels().unwrap().is_set(9, 5));
        click(&mut menu, &mut mods, &fixture, Hit::ResetCrosshair);
        assert_eq!(
            mods.config.crosshair_pixels(),
            Some(CrosshairPixels::default())
        );
    }

    #[test]
    fn search_and_filters_narrow_the_grid() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        menu.show(Page::Mods);
        for c in ["f", "r", "e", "e"] {
            menu.key(KeyCode::KeyA, Some(c), false, &mut mods);
        }
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.visible.len(), 1);
        menu.key(KeyCode::Escape, None, false, &mut mods);
        assert!(menu.search.is_empty() && menu.page == Page::Mods);
        draw(&mut menu, &mods, &fixture);
        click(
            &mut menu,
            &mut mods,
            &fixture,
            filter_hit(Filter::Category(Category::Visual)),
        );
        assert!(
            menu.visible
                .iter()
                .all(|&i| BUILTIN[i].category == Category::Visual)
        );
        click(&mut menu, &mut mods, &fixture, filter_hit(Filter::Server));
        assert!(menu.visible.is_empty());
    }

    #[test]
    fn server_locked_mods_stay_visible_and_cannot_be_enabled() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        mods.receive(
            mako_mods::control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":[{"id":"freelook","reason":"Not on this server."}]}"#,
        );
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        menu.show(Page::Mods);
        draw(&mut menu, &mods, &fixture);
        let freelook = BUILTIN
            .iter()
            .position(|m| m.id == mako_mods::FREELOOK)
            .unwrap_or(0);
        assert!(menu.visible.contains(&freelook));
        let outcome = click(&mut menu, &mut mods, &fixture, Hit::Toggle(freelook));
        assert!(!outcome.click);
        assert!(!mods.config.enabled(mako_mods::FREELOOK));
        click(&mut menu, &mut mods, &fixture, filter_hit(Filter::Server));
        assert_eq!(menu.visible, vec![freelook]);
    }

    #[test]
    fn favorites_come_first_and_have_their_own_filter() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        draw(&mut menu, &mods, &fixture);
        let armor = BUILTIN
            .iter()
            .position(|m| m.id == mako_mods::ARMOR_STATUS)
            .unwrap();
        click(&mut menu, &mut mods, &fixture, Hit::Favorite(armor));
        assert!(mods.config.favorite(mako_mods::ARMOR_STATUS));
        assert_eq!(menu.visible.first(), Some(&armor));
        click(
            &mut menu,
            &mut mods,
            &fixture,
            filter_hit(Filter::Favorites),
        );
        assert_eq!(menu.visible, vec![armor]);
    }

    #[test]
    fn enabled_filter_lists_only_the_mods_that_are_on() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        draw(&mut menu, &mods, &fixture);
        let enabled = filter_hit(Filter::Enabled);
        click(&mut menu, &mut mods, &fixture, enabled);
        draw(&mut menu, &mods, &fixture);
        let on: Vec<usize> = BUILTIN
            .iter()
            .enumerate()
            .filter(|(_, info)| mods.config.enabled(info.id))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(menu.visible, on);

        mods.toggle(mako_mods::ZOOM);
        mods.toggle(mako_mods::FPS);
        draw(&mut menu, &mods, &fixture);
        let position = |id: &str| BUILTIN.iter().position(|m| m.id == id).unwrap();
        assert!(menu.visible.contains(&position(mako_mods::ZOOM)));
        assert!(menu.visible.contains(&position(mako_mods::FPS)));
        let fps = position(mako_mods::FPS);
        click(&mut menu, &mut mods, &fixture, Hit::Toggle(fps));
        draw(&mut menu, &mods, &fixture);
        assert!(!menu.visible.contains(&fps));
        assert!(menu.visible.contains(&position(mako_mods::ZOOM)));
    }

    #[test]
    fn keyboard_moves_focus_and_toggles() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        draw(&mut menu, &mods, &fixture);
        menu.key(KeyCode::ArrowRight, None, false, &mut mods);
        draw(&mut menu, &mods, &fixture);
        menu.key(KeyCode::Enter, None, false, &mut mods);
        assert!(mods.config.enabled(BUILTIN[0].id));
        draw(&mut menu, &mods, &fixture);
        menu.key(KeyCode::Enter, None, true, &mut mods);
        assert_eq!(menu.page, Page::Mod(0));
        menu.key(KeyCode::Escape, None, false, &mut mods);
        assert_eq!(menu.page, Page::Mods);
        let outcome = menu.key(KeyCode::Escape, None, false, &mut mods);
        assert!(outcome.closed);
    }

    #[test]
    fn zoom_menu_updates_and_resets_the_camera_settings() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        let index = BUILTIN
            .iter()
            .position(|info| info.id == mako_mods::ZOOM)
            .unwrap();
        let info = &BUILTIN[index];
        let (fov, _) = info.setting("fov_percent").unwrap();
        let (smooth, _) = info.setting("smooth").unwrap();
        menu.open(Page::Mods);
        menu.show(Page::Mod(index));
        draw(&mut menu, &mods, &fixture);
        assert!(click(&mut menu, &mut mods, &fixture, Hit::Toggle(index)).click);
        drag_slider_to(
            &mut menu,
            &mut mods,
            &fixture,
            SliderTarget::Range(index, fov),
            (30.0 - 10.0) / 65.0,
        );
        assert_eq!(setting_text(info, fov, &mods), "30%");
        assert!(
            click(
                &mut menu,
                &mut mods,
                &fixture,
                Hit::Setting(index, smooth, 1)
            )
            .click
        );
        mods.zoom.set_held(true);
        assert_eq!(mods.zoom.apply_fov(1.0, 0.0), 0.3);

        assert!(click(&mut menu, &mut mods, &fixture, Hit::ResetMod(index)).click);
        assert!(mods.active(mako_mods::ZOOM));
        assert_eq!(mods.zoom.apply_fov(1.0, 0.0), 1.0);
        assert_eq!(setting_text(info, fov, &mods), "35%");
    }

    #[test]
    fn hud_editor_drags_scales_and_resets() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        mods.toggle(mako_mods::ITEM_COUNTER);
        let mut menu = ModMenu::new();
        menu.open(Page::HudEditor);
        draw(&mut menu, &mods, &fixture);
        let frame = fixture.frame();
        let (_, rect, _) = menu.elements[0];
        let g = VIEW.gui();
        let start = ((rect.x + 2.0) * g, (rect.y + 2.0) * g);
        menu.cursor(start.0, start.1, VIEW, &mut mods, &frame);
        menu.press(MouseButton::Left, VIEW, &mut mods, &frame);
        menu.cursor(start.0 - 300.0, start.1 + 150.0, VIEW, &mut mods, &frame);
        menu.release(MouseButton::Left, &mut mods);
        let moved = mods
            .config
            .placement(mako_mods::ITEM_COUNTER)
            .unwrap_or(Placement {
                x: 0.0,
                y: 0.0,
                scale: 1.0,
            });
        assert!(moved.x < 0.9 && moved.y > 0.2, "{moved:?}");
        menu.scroll(lines(1.0), true, VIEW, &mut mods, &frame);
        let bigger = mods
            .config
            .placement(mako_mods::ITEM_COUNTER)
            .map(|p| p.scale);
        assert!(bigger.is_some_and(|s| s > 1.0), "{bigger:?}");
        menu.press(MouseButton::Right, VIEW, &mut mods, &frame);
        assert_eq!(
            mods.config.placement(mako_mods::ITEM_COUNTER).map(|p| p.x),
            Some(1.0)
        );
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::EditorMods);
        assert_eq!(menu.page, Page::Mods);
        draw(&mut menu, &mods, &fixture);
        assert!(menu.shows_hud());
        assert!(menu.hits.iter().all(|&(_, hit)| hit != Hit::EditHud));
        assert!(menu.back().closed);
    }

    #[test]
    fn arrows_nudge_the_hovered_widget_and_undo_steps_back() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        mods.toggle(mako_mods::ITEM_COUNTER);
        let mut menu = ModMenu::new();
        menu.open(Page::HudEditor);
        draw(&mut menu, &mods, &fixture);
        let frame = fixture.frame();
        let id = mako_mods::ITEM_COUNTER;
        let (_, start, _) = menu.elements[0];
        let g = VIEW.gui();
        menu.key(KeyCode::ArrowLeft, None, false, &mut mods);
        assert_eq!(menu.elements[0].1, start, "nothing hovered, nothing moves");

        let grab = ((start.x + 2.0) * g, (start.y + 2.0) * g);
        menu.cursor(grab.0, grab.1, VIEW, &mut mods, &frame);
        draw(&mut menu, &mods, &fixture);
        let original = mods.config.placement(id);
        menu.key(KeyCode::ArrowLeft, None, false, &mut mods);
        menu.key(KeyCode::ArrowUp, None, true, &mut mods);
        menu.key(KeyCode::ArrowDown, None, false, &mut mods);
        draw(&mut menu, &mods, &fixture);
        let (_, nudged, _) = menu.elements[0];
        assert_eq!((nudged.x, nudged.y), (start.x - 1.0, start.y - 9.0));
        assert_eq!(menu.page, Page::HudEditor);

        menu.press(MouseButton::Left, VIEW, &mut mods, &frame);
        menu.release(MouseButton::Left, &mut mods);
        assert_eq!(menu.undo.len(), 3, "a click without a move is no step");
        menu.scroll(lines(1.0), false, VIEW, &mut mods, &frame);
        menu.scroll(lines(1.0), false, VIEW, &mut mods, &frame);
        assert_eq!(menu.undo.len(), 4, "one scroll is one step");
        menu.press(MouseButton::Right, VIEW, &mut mods, &frame);

        let mut config = mods.config.clone();
        while menu.undo(&mut mods) {
            assert_ne!(mods.config, config);
            config = mods.config.clone();
        }
        assert_eq!(mods.config.placement(id), original);
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.elements[0].1, start);
        menu.show(Page::Mods);
        assert!(!menu.undo(&mut mods));
    }

    #[test]
    fn hud_undo_history_is_cleared_only_when_switching_profiles() {
        let id = mako_mods::FPS;
        let original = Placement {
            x: 0.2,
            y: 0.3,
            scale: 1.0,
        };
        let updated = Placement { x: 0.5, ..original };
        let mut first = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::HudEditor);
        menu.remember(id, Some(original));
        first.config.set_placement(id, Some(updated));
        menu.close();
        menu.open(Page::HudEditor);
        assert!(menu.undo(&mut first));
        assert_eq!(first.config.placement(id), Some(original));

        menu.remember(id, Some(original));
        menu.wheeled = Some(id);
        menu.wheel_rest = 0.5;
        menu.close();
        menu.reset_hud_history();

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("other.json");
        let mut config = ModConfig::default();
        config.set_placement(id, Some(updated));
        config.save(&path).unwrap();
        let mut second = Mods::load(Some(path.clone()));
        menu.open(Page::HudEditor);
        assert!(!menu.undo(&mut second));
        assert_eq!(ModConfig::load(&path).unwrap(), config);
        assert_eq!(menu.wheeled, None);
        assert_eq!(menu.wheel_rest, 0.0);
    }

    #[test]
    fn settings_tab_has_no_editor_or_options_shortcuts() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Settings);
        draw(&mut menu, &mods, &fixture);
        assert!(menu.shows_hud());
        assert!(menu.hits.iter().all(|&(_, hit)| hit != Hit::EditHud));
        click(&mut menu, &mut mods, &fixture, section_hit(Section::Hud));
        assert!(menu.hits.iter().all(|&(_, hit)| hit != Hit::EditHud));
        assert!(menu.hits.iter().any(|&(_, hit)| hit == Hit::ResetLayout));
        menu.show(Page::Mod(0));
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::EditHud);
        assert_eq!(menu.page, Page::HudEditor);
        assert!(!menu.shows_hud());
    }

    #[test]
    fn hub_stays_visible_and_fades_while_dragging() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        mods.toggle(mako_mods::ITEM_COUNTER);
        let mut menu = ModMenu::new();
        menu.open(Page::HudEditor);
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.hub_opacity, 1.0);
        let frame = fixture.frame();
        let (_, rect, _) = menu.elements[0];
        let g = VIEW.gui();
        menu.cursor(
            (rect.x + 2.0) * g,
            (rect.y + 2.0) * g,
            VIEW,
            &mut mods,
            &frame,
        );
        menu.press(MouseButton::Left, VIEW, &mut mods, &frame);
        menu.skip_animation();
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.hub_opacity, HUB_WHILE_DRAGGING);
        assert!(menu.hits.iter().any(|&(_, hit)| hit == Hit::EditorMods));
        for side in [Hit::Shop, Hit::Locker] {
            assert!(menu.hits.iter().any(|&(_, hit)| hit == side));
        }
        menu.release(MouseButton::Left, &mut mods);
        menu.skip_animation();
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.hub_opacity, 1.0);
    }

    #[test]
    fn snapping_lines_up_with_other_mods() {
        let others = [(10.0, 30.0)];
        assert_eq!(
            snap_to_others(11.5, 20.0, others.into_iter(), 2.0),
            Some((10.0, 10.0))
        );
        assert_eq!(
            snap_to_others(21.0, 20.0, others.into_iter(), 2.0),
            Some((20.0, 40.0))
        );
        assert_eq!(
            snap_to_others(43.0, 20.0, others.into_iter(), 2.0),
            Some((42.0, 40.0))
        );
        assert_eq!(snap_to_others(60.0, 20.0, others.into_iter(), 2.0), None);
    }

    #[test]
    fn scroll_changes_scale_by_one_percent() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        mods.toggle(mako_mods::ITEM_COUNTER);
        let mut menu = ModMenu::new();
        menu.open(Page::HudEditor);
        draw(&mut menu, &mods, &fixture);
        let (_, rect, _) = menu.elements[0];
        let gui = VIEW.gui();
        menu.cursor(
            (rect.x + 2.0) * gui,
            (rect.y + 2.0) * gui,
            VIEW,
            &mut mods,
            &frame,
        );
        menu.scroll(lines(1.0), false, VIEW, &mut mods, &frame);
        let scale = mods
            .config
            .placement(mako_mods::ITEM_COUNTER)
            .unwrap()
            .scale;
        assert!((scale - 1.01).abs() < 0.001, "{scale}");
        menu.scroll(lines(-1.0), true, VIEW, &mut mods, &frame);
        let scale = mods
            .config
            .placement(mako_mods::ITEM_COUNTER)
            .unwrap()
            .scale;
        assert!((scale - 0.91).abs() < 0.001, "{scale}");
    }

    #[test]
    fn hud_editor_snaps_to_center_until_turned_off() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        mods.toggle(mako_mods::ITEM_COUNTER);
        let mut menu = ModMenu::new();
        menu.open(Page::HudEditor);
        draw(&mut menu, &mods, &fixture);
        let (_, rect, _) = menu.elements[0];
        let gui = VIEW.gui();
        let center = (VIEW.width as f32 / 2.0, VIEW.height as f32 / 2.0);
        menu.cursor(
            (rect.x + rect.w / 2.0) * gui,
            (rect.y + rect.h / 2.0) * gui,
            VIEW,
            &mut mods,
            &frame,
        );
        menu.press(MouseButton::Left, VIEW, &mut mods, &frame);
        menu.cursor(center.0 + 5.0, center.1 - 5.0, VIEW, &mut mods, &frame);
        assert_eq!(
            menu.drag.unwrap().guides,
            (Some(center.0 / gui), Some(center.1 / gui))
        );
        menu.release(MouseButton::Left, &mut mods);
        menu.scroll(lines(1.0), true, VIEW, &mut mods, &frame);
        let id = mako_mods::ITEM_COUNTER;
        let placement = mods.config.placement(id).unwrap();
        assert_eq!((placement.x, placement.y), (0.5, 0.5));
        assert!(placement.scale > 1.0);
        let resized = hud_mods::element_rect(placement, (39.0, 16.0), (501.0, 303.0));
        assert!((resized.x + resized.w / 2.0 - 250.5).abs() < 0.001);
        assert!((resized.y + resized.h / 2.0 - 151.5).abs() < 0.001);

        menu.show(Page::Settings);
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, section_hit(Section::Hud));
        click(&mut menu, &mut mods, &fixture, Hit::EditorSnap);
        assert!(!mods.config.hud_editor.snap);
        menu.show(Page::HudEditor);
        draw(&mut menu, &mods, &fixture);
        menu.cursor(center.0, center.1, VIEW, &mut mods, &frame);
        menu.press(MouseButton::Left, VIEW, &mut mods, &frame);
        menu.cursor(center.0 + 5.0, center.1 - 5.0, VIEW, &mut mods, &frame);
        menu.release(MouseButton::Left, &mut mods);
        let placement = mods.config.placement(id).unwrap();
        assert!(placement.x > 0.5 && placement.y < 0.5);
    }

    #[test]
    fn settings_page_sets_wallpaper_accent_and_opacity() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Settings);
        draw(&mut menu, &mods, &fixture);
        let modes = menu
            .hits
            .iter()
            .filter(|(_, hit)| matches!(hit, Hit::WallpaperMode(_)))
            .count();
        assert_eq!(modes, 3);
        click(
            &mut menu,
            &mut mods,
            &fixture,
            Hit::WallpaperMode(Wallpaper::Off),
        );
        assert_eq!(mods.config.wallpaper, Wallpaper::Off);
        click(
            &mut menu,
            &mut mods,
            &fixture,
            Hit::WallpaperMode(Wallpaper::Panorama),
        );
        assert_eq!(mods.config.wallpaper, Wallpaper::Panorama);
        assert_eq!(Wallpaper::from_index(2).label(), "Panorama");
        click(
            &mut menu,
            &mut mods,
            &fixture,
            Hit::WallpaperMode(Wallpaper::Theme),
        );
        assert_eq!(mods.config.wallpaper, Wallpaper::Theme);
        click(
            &mut menu,
            &mut mods,
            &fixture,
            Hit::Preset(ColorTarget::Accent, 1),
        );
        assert_eq!(mods.config.accent, ACCENTS[1]);
        drag_slider_to(
            &mut menu,
            &mut mods,
            &fixture,
            SliderTarget::PanelOpacity,
            0.5,
        );
        assert!((mods.config.panel_opacity - 0.5).abs() < 0.051);
        click(
            &mut menu,
            &mut mods,
            &fixture,
            Hit::Swatch(ColorTarget::Accent),
        );
        assert!(menu.picker.is_some());
        drag_slider_to(&mut menu, &mut mods, &fixture, SliderTarget::Hue, 0.0);
        let [r, _, _, _] = rgb(mods.config.accent);
        assert!(r > 0.9, "{:06x}", mods.config.accent);
        assert!(!menu.key(KeyCode::Escape, None, false, &mut mods).closed);
        assert!(menu.picker.is_none());
        assert_eq!(menu.page, Page::Settings);
    }

    #[test]
    fn mod_style_colors_use_the_picker() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        let fps = BUILTIN.iter().position(|m| m.id == mako_mods::FPS).unwrap();
        let (text, _) = BUILTIN[fps].setting("text_color").unwrap();
        menu.open(Page::Mods);
        menu.show(Page::Mod(fps));
        draw(&mut menu, &mods, &fixture);
        let target = ColorTarget::Mod(fps, text);
        click(&mut menu, &mut mods, &fixture, Hit::Swatch(target));
        click(&mut menu, &mut mods, &fixture, Hit::Preset(target, 3));
        assert_eq!(
            mods.config.color(mako_mods::FPS, "text_color"),
            ACCENTS[3] << 8 | 0xff
        );
        assert!(menu.picker.is_some());
        let outcome = click(&mut menu, &mut mods, &fixture, Hit::Card(usize::MAX));
        assert!(!outcome.click && menu.picker.is_none());
        for _ in 0..40 {
            menu.scroll(lines(-1.0), false, VIEW, &mut mods, &fixture.frame());
        }
        settle(&mut menu);
        draw(&mut menu, &mods, &fixture);
        drag_slider_to(
            &mut menu,
            &mut mods,
            &fixture,
            SliderTarget::Scale(fps),
            1.0,
        );
        assert_eq!(
            mods.config.placement(mako_mods::FPS).map(|p| p.scale),
            Some(Placement::MAX_SCALE)
        );
    }

    #[test]
    fn nick_text_field_types_limits_and_saves_the_name() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        let nick = BUILTIN.iter().position(|m| m.id == NICK_HIDER).unwrap();
        menu.open(Page::Mods);
        menu.show(Page::Mod(nick));
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::NickField);
        assert_eq!(menu.nick_edit.as_ref().unwrap().text(), "You");
        for _ in 0..3 {
            menu.key(KeyCode::Backspace, None, false, &mut mods);
        }
        menu.key(KeyCode::KeyA, Some("&c"), false, &mut mods);
        menu.key(KeyCode::KeyB, Some("Notch"), false, &mut mods);
        assert_eq!(menu.nick_edit.as_ref().unwrap().text(), "&cNotch");
        menu.key(KeyCode::Enter, None, false, &mut mods);
        assert!(menu.nick_edit.is_none());
        assert_eq!(mods.config.nick_text(), "§cNotch");

        click(&mut menu, &mut mods, &fixture, Hit::NickField);
        for _ in 0..7 {
            menu.key(KeyCode::Backspace, None, false, &mut mods);
        }
        menu.key(KeyCode::KeyC, Some("0123456789abcdefXYZ"), false, &mut mods);
        assert_eq!(menu.nick_edit.as_ref().unwrap().text().chars().count(), 16);
        menu.key(KeyCode::Escape, None, false, &mut mods);
        assert_eq!(mods.config.nick_text(), "0123456789abcdef");
        assert_eq!(menu.page, Page::Mod(nick));

        click(&mut menu, &mut mods, &fixture, Hit::NickField);
        menu.key(KeyCode::KeyD, Some("x"), false, &mut mods);
        menu.cursor(0.0, 0.0, VIEW, &mut mods, &fixture.frame());
        menu.press(MouseButton::Left, VIEW, &mut mods, &fixture.frame());
        assert!(menu.nick_edit.is_none());
        assert_eq!(mods.config.nick_text(), "0123456789abcdef");
    }

    #[test]
    fn key_chips_capture_single_keys_combos_and_cancel() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        let zoom = BUILTIN
            .iter()
            .position(|m| m.id == mako_mods::ZOOM)
            .unwrap();
        let (slot, _) = BUILTIN[zoom].setting("key").unwrap();
        menu.open(Page::Mods);
        menu.show(Page::Mod(zoom));
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::KeyChip(zoom, slot));
        assert!(menu.capturing());
        let left = crate::keybinds::input_code(None, Some(MouseButton::Left));
        assert_eq!(menu.capture(left, false, &mut mods), Outcome::default());
        assert!(menu.capturing());
        let ctrl = crate::keybinds::input_code(Some(KeyCode::ControlLeft), None);
        let v = crate::keybinds::input_code(Some(KeyCode::KeyV), None);
        menu.capture(ctrl, true, &mut mods);
        draw(&mut menu, &mods, &fixture);
        assert!(menu.capture(v, true, &mut mods).click);
        assert!(!menu.capturing());
        assert_eq!(
            mods.config.key(mako_mods::ZOOM, "key"),
            KeyBind::combo(29, 47)
        );

        click(&mut menu, &mut mods, &fixture, Hit::KeyChip(zoom, slot));
        let back = crate::keybinds::input_code(None, Some(MouseButton::Back));
        menu.capture(back, true, &mut mods);
        menu.capture(back, false, &mut mods);
        assert_eq!(
            mods.config.key(mako_mods::ZOOM, "key"),
            KeyBind::single(mako_mods::keys::MOUSE_BASE + 3)
        );

        click(&mut menu, &mut mods, &fixture, Hit::KeyChip(zoom, slot));
        let shift = crate::keybinds::input_code(Some(KeyCode::ShiftRight), None);
        menu.capture(shift, true, &mut mods);
        assert!(menu.capturing());
        let escape = crate::keybinds::input_code(Some(KeyCode::Escape), None);
        menu.capture(escape, true, &mut mods);
        assert!(!menu.capturing());
        assert_eq!(
            mods.config.key(mako_mods::ZOOM, "key"),
            KeyBind::single(mako_mods::keys::MOUSE_BASE + 3)
        );
    }

    #[test]
    fn hub_buttons_stay_on_top_of_hud_elements() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        mods.toggle(mako_mods::FPS);
        let mut menu = ModMenu::new();
        menu.open(Page::HudEditor);
        draw(&mut menu, &mods, &fixture);
        let g = VIEW.gui();
        let (_, rect, _) = menu.elements[0];
        let grab = ((rect.x + 2.0) * g, (rect.y + 2.0) * g);
        let hub = center_of(&menu, Hit::EditorMods);
        menu.cursor(grab.0, grab.1, VIEW, &mut mods, &frame);
        menu.press(MouseButton::Left, VIEW, &mut mods, &frame);
        menu.cursor(hub.0, hub.1, VIEW, &mut mods, &frame);
        menu.release(MouseButton::Left, &mut mods);
        draw(&mut menu, &mods, &fixture);
        let point = (hub.0 / g, hub.1 / g);
        assert!(
            menu.elements.iter().any(|(_, r, _)| r.contains(point)),
            "the FPS element covers the Mods button"
        );
        assert_eq!(menu.editor_hover, None);
        let before = mods.config.placement(mako_mods::FPS);
        click(&mut menu, &mut mods, &fixture, Hit::EditorMods);
        assert_eq!(menu.page, Page::Mods);
        assert_eq!(mods.config.placement(mako_mods::FPS), before);
    }

    #[test]
    fn a_widget_inside_a_hub_button_stays_reachable() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::HudEditor);
        draw(&mut menu, &mods, &fixture);
        let button = menu
            .hits
            .iter()
            .find(|(_, h)| *h == Hit::EditorMods)
            .map(|(r, _)| *r)
            .unwrap();
        let k = VIEW.gui() / VIEW.menu_scale();
        let middle = (
            (button.x + button.w / 2.0) / k,
            (button.y + button.h / 2.0) / k,
        );
        let s = VIEW.menu_scale();
        menu.cursor(
            (button.x + button.w / 2.0) * s,
            (button.y + button.h / 2.0) * s,
            VIEW,
            &mut mods,
            &frame,
        );
        assert!(menu.hub_blocks(VIEW), "no widget: the button wins");
        let small = Rect::new(middle.0 - 1.0, middle.1 - 1.0, 2.0, 2.0);
        menu.elements = vec![(mako_mods::FPS, small, 1.0)];
        assert!(!menu.hub_blocks(VIEW), "a widget inside the button wins");
        let big = Rect::new(middle.0 - 200.0, middle.1 - 50.0, 400.0, 100.0);
        menu.elements = vec![(mako_mods::FPS, big, 1.0)];
        assert!(
            menu.hub_blocks(VIEW),
            "a widget reaching outside: the button wins"
        );
    }

    #[test]
    fn peakstone_binds_show_under_their_mod_and_take_a_new_key() {
        use crate::peakstone_mods::{BindStatus, Status};
        use peakstone_host::Button;
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Peakstone);
        let bind = |name: &str, button| BindStatus {
            name: name.to_owned(),
            label: name.to_owned(),
            button,
        };
        menu.peakstone_view().installed = vec![Status {
            id: "bind-mod".to_owned(),
            name: "Bind mod".to_owned(),
            version: "1.0.0".to_owned(),
            local: true,
            enabled: true,
            permissions: vec!["input".to_owned()],
            problem: None,
            binds: vec![bind("toggle", Some(Button::Key(11))), bind("zoom", None)],
        }];
        assert_eq!(menu.take_peakstone_action(), Some(PeakstoneAction::Refresh));
        assert!(reveal(&mut menu, &mods, &fixture, Hit::PeakstoneBind(0, 1)));
        let (row, chip) = (
            center_of(&menu, Hit::PeakstoneToggle(0)),
            center_of(&menu, Hit::PeakstoneBind(0, 0)),
        );
        assert!(chip.1 > row.1);

        click(&mut menu, &mut mods, &fixture, Hit::PeakstoneBind(0, 1));
        assert!(menu.peakstone_capturing());
        assert_eq!(
            menu.peakstone_capture(Button::Key(229), true),
            Outcome::default()
        );
        assert_eq!(
            menu.peakstone_capture(Button::Key(10), false),
            Outcome::default()
        );
        assert!(menu.peakstone_capture(Button::Key(10), true).click);
        assert!(!menu.peakstone_capturing());
        assert_eq!(
            menu.take_peakstone_action(),
            Some(PeakstoneAction::Bind(
                "bind-mod".to_owned(),
                "zoom".to_owned(),
                Some(Button::Key(10))
            ))
        );
        assert_eq!(
            menu.peakstone_view().installed[0].binds[1].button,
            Some(Button::Key(10))
        );

        click(&mut menu, &mut mods, &fixture, Hit::PeakstoneBind(0, 0));
        menu.peakstone_capture(Button::Key(41), true);
        assert!(!menu.peakstone_capturing());
        assert_eq!(menu.take_peakstone_action(), None);

        click(&mut menu, &mut mods, &fixture, Hit::PeakstoneBind(0, 0));
        menu.peakstone_capture(Button::Key(42), true);
        assert_eq!(
            menu.take_peakstone_action(),
            Some(PeakstoneAction::Bind(
                "bind-mod".to_owned(),
                "toggle".to_owned(),
                None
            ))
        );

        click(&mut menu, &mut mods, &fixture, Hit::PeakstoneBind(0, 0));
        menu.close();
        assert!(!menu.peakstone_capturing());
    }

    #[test]
    fn hud_editor_places_peakstone_mods() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        let id = "peakstone:nether-coords";
        menu.set_peakstone_areas(&[Area {
            id,
            name: "Nether Coords",
            size: (100.0, 20.0),
        }]);
        menu.open(Page::HudEditor);
        draw(&mut menu, &mods, &fixture);
        let g = VIEW.gui();
        let screen = VIEW.gui_size();
        let (found, rect, scale) = menu.elements[0];
        assert_eq!(found, id);
        assert_eq!(scale, 1.0);
        assert_eq!(
            rect,
            Rect::new((screen.0 - 102.0).round(), 2.0, 100.0, 20.0)
        );
        assert_eq!(menu.element_name(id), Some("Nether Coords"));

        let start = ((rect.x + 2.0) * g, (rect.y + 2.0) * g);
        menu.cursor(start.0, start.1, VIEW, &mut mods, &frame);
        menu.press(MouseButton::Left, VIEW, &mut mods, &frame);
        menu.cursor(start.0 - 300.0, start.1 + 150.0, VIEW, &mut mods, &frame);
        menu.release(MouseButton::Left, &mut mods);
        let moved = mods.config.placement(id).expect("placed");
        assert!(moved.x < 0.9 && moved.y > 0.2, "{moved:?}");
        menu.scroll(lines(1.0), true, VIEW, &mut mods, &frame);
        let bigger = mods.config.placement(id).map(|p| p.scale);
        assert!(bigger.is_some_and(|s| s > 1.0), "{bigger:?}");
        menu.press(MouseButton::Right, VIEW, &mut mods, &frame);
        assert_eq!(mods.config.placement(id), None);
        assert!(menu.undo(&mut mods));
        assert!(mods.config.placement(id).is_some());

        draw(&mut menu, &mods, &fixture);
        let (_, rect, _) = menu.elements[0];
        let gear = ModMenu::gear_rect(rect);
        menu.cursor(
            (gear.x + gear.w / 2.0) * g,
            (gear.y + gear.h / 2.0) * g,
            VIEW,
            &mut mods,
            &frame,
        );
        assert!(menu.press(MouseButton::Left, VIEW, &mut mods, &frame).click);
        assert_eq!(menu.page, Page::Peakstone);

        menu.set_peakstone_areas(&[]);
        menu.show(Page::HudEditor);
        draw(&mut menu, &mods, &fixture);
        assert!(menu.elements.is_empty());
    }

    #[test]
    fn hud_editor_moves_server_widgets_next_to_peakstone_mods() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        mods.toggle(mako_mods::BOSS_BAR);
        mods.toggle(mako_mods::SCOREBOARD);
        let mut menu = ModMenu::new();
        let id = "peakstone:nether-coords";
        menu.set_peakstone_areas(&[Area {
            id,
            name: "Nether Coords",
            size: (60.0, 20.0),
        }]);
        menu.open(Page::HudEditor);
        draw(&mut menu, &mods, &fixture);
        let ids: Vec<_> = menu.elements.iter().map(|(id, ..)| *id).collect();
        for expected in [mako_mods::BOSS_BAR, mako_mods::SCOREBOARD, id] {
            assert!(ids.contains(&expected), "{expected} missing from {ids:?}");
        }
        assert_eq!(menu.element_name(mako_mods::BOSS_BAR), Some("Boss bar"));

        let (_, rect, _) = *menu
            .elements
            .iter()
            .find(|(found, ..)| *found == mako_mods::BOSS_BAR)
            .expect("boss bar");
        let g = VIEW.gui();
        let start = ((rect.x + 2.0) * g, (rect.y + 2.0) * g);
        menu.cursor(start.0, start.1, VIEW, &mut mods, &frame);
        menu.press(MouseButton::Left, VIEW, &mut mods, &frame);
        menu.cursor(start.0, start.1 + 120.0, VIEW, &mut mods, &frame);
        menu.release(MouseButton::Left, &mut mods);
        let moved = mods.config.saved_placement(mako_mods::BOSS_BAR);
        assert!(moved.is_some_and(|p| p.y > 0.1), "{moved:?}");
        assert_eq!(mods.config.saved_placement(id), None);
        assert_eq!(mods.config.saved_placement(mako_mods::SCOREBOARD), None);

        assert!(menu.undo(&mut mods));
        assert_eq!(mods.config.saved_placement(mako_mods::BOSS_BAR), None);
    }

    #[test]
    fn hud_editor_gear_opens_the_mod_and_back_returns() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        mods.toggle(mako_mods::FPS);
        let mut menu = ModMenu::new();
        menu.open(Page::HudEditor);
        draw(&mut menu, &mods, &fixture);
        let (id, rect, _) = menu.elements[0];
        let g = VIEW.gui();
        let gear = ModMenu::gear_rect(rect);
        menu.cursor(
            (gear.x + gear.w / 2.0) * g,
            (gear.y + gear.h / 2.0) * g,
            VIEW,
            &mut mods,
            &frame,
        );
        assert!(menu.press(MouseButton::Left, VIEW, &mut mods, &frame).click);
        let index = BUILTIN.iter().position(|m| m.id == id).unwrap();
        assert_eq!(menu.page, Page::Mod(index));
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::Back);
        assert_eq!(menu.page, Page::HudEditor);
        assert!(mods.config.placement(mako_mods::FPS).is_some());
    }

    #[test]
    fn long_mod_pages_scroll() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        let keystrokes = 0;
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        menu.show(Page::Mod(keystrokes));
        let small = Viewport {
            width: 854,
            height: 480,
            gui_scale: 2,
        };
        let mut ui = Ui::new();
        ui.begin(small.width, small.height, 2.0);
        let _ = menu.draw(&mut ui, small, &mods, &frame);
        let max = menu.list_scroll.max();
        assert!(max > LINE_STEP, "{max}");
        menu.scroll(lines(-1.0), false, small, &mut mods, &frame);
        assert_eq!(menu.list_scroll.offset(), 0.0, "a wheel line eases in");
        menu.advance(Some(0.02));
        let early = menu.list_scroll.offset();
        assert!(early > 0.0 && early < LINE_STEP, "{early}");
        settle(&mut menu);
        assert_eq!(menu.list_scroll.offset(), LINE_STEP);
        for _ in 0..40 {
            menu.scroll(lines(-1.0), false, small, &mut mods, &frame);
        }
        settle(&mut menu);
        assert_eq!(menu.list_scroll.offset(), max);
        let up = MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, 30.0));
        menu.scroll(up, false, small, &mut mods, &frame);
        let moved = max - 30.0 / small.menu_scale();
        assert!(
            (menu.list_scroll.offset() - moved).abs() < 1e-3,
            "touchpad pixels move at once"
        );
    }

    #[test]
    fn mod_grid_scrolls_smoothly_and_clips_hidden_cards() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        draw(&mut menu, &mods, &fixture);
        let last = *menu.visible.last().unwrap();
        assert!(menu.hits.iter().all(|&(_, hit)| hit != Hit::Card(last)));
        let grid_bottom = menu
            .hits
            .iter()
            .filter(|(_, hit)| matches!(hit, Hit::Card(i) if *i != usize::MAX))
            .map(|(rect, _)| rect.y + rect.h)
            .fold(0.0, f32::max);
        for _ in 0..60 {
            menu.scroll(lines(-1.0), false, VIEW, &mut mods, &frame);
        }
        settle(&mut menu);
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.grid_scroll.offset(), menu.grid_scroll.max());
        assert!(menu.hits.iter().any(|&(_, hit)| hit == Hit::Card(last)));
        assert!(
            menu.hits
                .iter()
                .filter(|(_, hit)| matches!(hit, Hit::Card(i) if *i != usize::MAX))
                .all(|(rect, _)| rect.y + rect.h <= grid_bottom + 0.01),
            "cards never leave the grid"
        );
    }

    #[test]
    fn hidden_hit_areas_are_cut_to_the_clip() {
        let mut menu = ModMenu::new();
        let mut ui = Ui::new();
        ui.begin(100, 100, 1.0);
        menu.set_clip(&mut ui, Some(Rect::new(10.0, 10.0, 50.0, 20.0)));
        menu.push(Rect::new(0.0, 0.0, 30.0, 15.0), Hit::Back);
        menu.push(Rect::new(0.0, 40.0, 30.0, 15.0), Hit::Close);
        menu.set_clip(&mut ui, None);
        menu.push(Rect::new(0.0, 40.0, 30.0, 15.0), Hit::Search);
        assert_eq!(
            menu.hits,
            vec![
                (Rect::new(10.0, 10.0, 20.0, 5.0), Hit::Back),
                (Rect::new(0.0, 40.0, 30.0, 15.0), Hit::Search),
            ]
        );
    }

    #[test]
    fn right_shift_puts_the_cursor_on_the_mods_button() {
        let fixture = Fixture::new();
        let mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::HudEditor);
        let at = menu.take_cursor_request(VIEW).unwrap();
        assert_eq!(menu.cursor, at);
        draw(&mut menu, &mods, &fixture);
        let scale = VIEW.menu_scale();
        assert_eq!(
            menu.hit_at((at.0 / scale, at.1 / scale)),
            Some(Hit::EditorMods)
        );
        assert_eq!(menu.take_cursor_request(VIEW), None);
        menu.open_themes();
        assert_eq!(menu.take_cursor_request(VIEW), None);
        menu.open(Page::Mods);
        menu.close();
        assert_eq!(menu.take_cursor_request(VIEW), None);
    }

    #[derive(Default)]
    struct Clip(Option<String>);

    impl Clipboard for Clip {
        fn get(&mut self) -> Option<String> {
            self.0.clone()
        }

        fn set(&mut self, text: &str) {
            self.0 = Some(text.to_owned());
        }
    }

    #[test]
    fn settings_search_filters_the_open_section() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        let has_theme = |menu: &ModMenu| {
            menu.hits
                .iter()
                .any(|&(_, hit)| hit == Hit::Theme(MenuTheme::Default))
        };
        menu.open(Page::Settings);
        draw(&mut menu, &mods, &fixture);
        assert!(has_theme(&menu));

        menu.key(KeyCode::KeyT, Some("  TEARING  "), false, &mut mods);
        draw(&mut menu, &mods, &fixture);
        assert!(!has_theme(&menu));

        menu.key(KeyCode::Escape, None, false, &mut mods);
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.page, Page::Settings);
        assert!(has_theme(&menu));
    }

    #[test]
    fn settings_search_opens_a_matching_option_in_another_section() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Settings);
        let section = SECTIONS
            .iter()
            .position(|(s, ..)| *s == Section::Performance)
            .unwrap();
        let row = section_rows(Section::Performance)
            .iter()
            .position(|&row| row == Row::Cycle(Cycle::MeshThreads))
            .unwrap();

        menu.set_settings_query("cpu threads");
        draw(&mut menu, &mods, &fixture);
        click(
            &mut menu,
            &mut mods,
            &fixture,
            Hit::SearchResult(settings_search::Target::Row(section, row)),
        );
        assert_eq!(menu.section, section);
        assert!(menu.settings_search.edit.is_empty());
        assert!(
            menu.hits
                .iter()
                .any(|&(_, hit)| hit == Hit::Cycle(Cycle::MeshThreads, 1))
        );
    }

    #[test]
    fn back_from_a_mod_option_restores_settings_search() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Settings);
        let index = BUILTIN
            .iter()
            .position(|info| info.id == mako_mods::NAMETAG)
            .unwrap();
        let (slot, _) = BUILTIN[index].setting("shadow").unwrap();

        menu.set_settings_query("name tag text");
        draw(&mut menu, &mods, &fixture);
        let result = Hit::SearchResult(settings_search::Target::Mod(
            index,
            Some(Item::Setting(slot)),
        ));
        click(&mut menu, &mut mods, &fixture, result);
        assert_eq!(menu.page, Page::Mod(index));
        assert!(
            menu.hits
                .iter()
                .any(|&(_, hit)| hit == Hit::Setting(index, slot, 1))
        );

        menu.key(KeyCode::Escape, None, false, &mut mods);
        assert_eq!(menu.page, Page::Settings);
        assert_eq!(menu.settings_search.text, "name tag text");
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::SearchClear);
        assert!(menu.settings_search.edit.is_empty());
    }

    #[test]
    fn settings_search_finds_sections_by_description() {
        let fixture = Fixture::new();
        let mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Settings);
        menu.set_settings_query("finding bugs");
        draw(&mut menu, &mods, &fixture);

        let developer = SECTIONS
            .iter()
            .position(|(s, ..)| *s == Section::Developer)
            .unwrap();
        let results: Vec<_> = menu
            .hits
            .iter()
            .filter_map(|&(_, hit)| match hit {
                Hit::SearchResult(target) => Some(target),
                _ => None,
            })
            .collect();
        assert_eq!(results, [settings_search::Target::Section(developer)]);
    }

    #[test]
    fn search_supports_select_all_copy_cut_paste_and_word_delete() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut clip = Clip::default();
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        menu.key(KeyCode::KeyA, Some("zoom"), false, &mut mods);
        assert!(menu.edit_search(EditKey::SelectAll, true, false, &mut clip));
        assert_eq!(menu.search.selection(), Some((0, 4)));
        assert!(menu.edit_search(EditKey::Copy, true, false, &mut clip));
        assert_eq!(clip.0.as_deref(), Some("zoom"));
        menu.key(KeyCode::KeyF, Some("free"), false, &mut mods);
        assert_eq!(menu.search_text, "free");
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.visible.len(), 1);
        menu.edit_search(EditKey::SelectAll, true, false, &mut clip);
        menu.edit_search(EditKey::Cut, true, false, &mut clip);
        assert!(menu.search.is_empty() && menu.query.is_empty());
        menu.edit_search(EditKey::Paste, true, false, &mut clip);
        menu.key(KeyCode::Space, Some(" look"), false, &mut mods);
        assert_eq!(menu.search_text, "free look");
        menu.edit_search(EditKey::Backspace, true, false, &mut clip);
        assert_eq!(menu.search_text, "free ");
        assert!(!menu.edit_search(EditKey::Left, false, false, &mut clip));
        menu.open_themes();
        assert!(!menu.edit_search(EditKey::SelectAll, true, false, &mut clip));
    }

    #[test]
    fn a_cape_button_equips_an_owned_cape_and_opens_the_store_for_a_locked_one() {
        use crate::cosmetics::Owned;
        let none = Owned::from_items([]);
        let beta = Owned::from_items(["mako_beta"]);
        assert_eq!(
            locker::cape_action(CapeChoice::NONE, Some(&none)),
            locker::CapeAction::Equip
        );
        assert_eq!(
            locker::cape_action(CapeChoice::MAKO_BETA, None),
            locker::CapeAction::Equip
        );
        assert_eq!(
            locker::cape_action(CapeChoice::MAKO_BETA, Some(&beta)),
            locker::CapeAction::Equip
        );
        assert_eq!(
            locker::cape_action(CapeChoice::MAKO_BETA, Some(&none)),
            locker::CapeAction::Store
        );
    }

    #[test]
    fn store_claims_a_typed_or_pasted_code_once() {
        use crate::cosmetics::{claim, request_claim, set_claim, take_claim};
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Store);
        draw(&mut menu, &mods, &fixture);
        assert!(!request_claim("   "));
        menu.key(KeyCode::Enter, None, false, &mut mods);
        assert_eq!(claim(), Claim::Idle);

        menu.key(KeyCode::KeyM, Some("MAKO-12"), false, &mut mods);
        menu.key(KeyCode::Backspace, None, false, &mut mods);
        menu.key(KeyCode::ArrowLeft, None, false, &mut mods);
        menu.key(KeyCode::Enter, None, false, &mut mods);
        assert_eq!(claim(), Claim::Requested("MAKO-1".into()));
        assert!(menu.claim_text.is_empty());
        assert!(!request_claim("MAKO-2"));
        assert_eq!(take_claim().as_deref(), Some("MAKO-1"));
        assert_eq!(take_claim(), None);
        assert_eq!(claim(), Claim::Sending);
        draw(&mut menu, &mods, &fixture);
        assert!(menu.hits.iter().all(|&(_, hit)| hit != Hit::ClaimSend));

        set_claim(Claim::Failed("no"));
        let mut clip = Clip(Some("MAKO-3".into()));
        assert!(menu.edit_search(EditKey::Paste, true, false, &mut clip));
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::ClaimSend);
        assert_eq!(take_claim().as_deref(), Some("MAKO-3"));
        set_claim(Claim::Done("ok".into()));
        menu.show(Page::Store);
        assert_eq!(claim(), Claim::Idle);
    }

    #[test]
    fn a_store_row_opens_the_item_page_and_back_returns_where_it_was() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Store);
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::StoreTab(1));
        assert_eq!(menu.store_view, StoreView::Explore);
        draw(&mut menu, &mods, &fixture);
        assert!(menu.hits.iter().any(|&(_, hit)| hit == Hit::StoreCard(1)));
        assert!(menu.hits.iter().all(|&(_, hit)| hit != Hit::StoreBack));
        click(&mut menu, &mut mods, &fixture, Hit::StoreCard(1));
        assert_eq!(menu.store_view, StoreView::Detail(1));
        draw(&mut menu, &mods, &fixture);
        assert!(menu.hits.iter().any(|&(_, hit)| hit == Hit::StoreBack));
        click(&mut menu, &mut mods, &fixture, Hit::StoreBack);
        assert_eq!(menu.store_view, StoreView::Explore);
        menu.key(KeyCode::Escape, None, false, &mut mods);
        assert_eq!(menu.store_view, StoreView::Home);
        assert_eq!(menu.page, Page::Store);
        menu.open_store_view(StoreView::Coins);
        menu.show(Page::Store);
        assert_eq!(menu.store_view, StoreView::Home);
    }

    #[test]
    fn typing_goes_to_the_store_search_once_it_is_clicked() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Store);
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::StoreTab(1));
        draw(&mut menu, &mods, &fixture);
        let cards = |menu: &ModMenu| {
            menu.hits
                .iter()
                .filter(|(_, hit)| matches!(hit, Hit::StoreCard(_)))
                .count()
        };
        assert!(cards(&menu) > 1);
        click(&mut menu, &mut mods, &fixture, Hit::StoreSearch);
        menu.key(KeyCode::KeyP, Some("PIZZA"), false, &mut mods);
        assert!(menu.claim_text.is_empty());
        draw(&mut menu, &mods, &fixture);
        assert_eq!(cards(&menu), 1);
        menu.key(KeyCode::KeyX, Some(" zzz"), false, &mut mods);
        draw(&mut menu, &mods, &fixture);
        assert_eq!(cards(&menu), 0);
        menu.key(KeyCode::Escape, None, false, &mut mods);
        assert_eq!(menu.store_view, StoreView::Explore);
        draw(&mut menu, &mods, &fixture);
        assert!(cards(&menu) > 1);
        click(&mut menu, &mut mods, &fixture, Hit::ClaimField);
        menu.key(KeyCode::KeyM, Some("MAKO"), false, &mut mods);
        assert_eq!(menu.claim_text, "MAKO");
        assert!(menu.store_search_text.is_empty());
    }

    #[test]
    fn search_ignores_case_and_extra_spaces() {
        let mods = Mods::new(ModConfig::default(), None);
        let freelook = mako_mods::find(mako_mods::FREELOOK).unwrap();
        let query = search_query("  FrEe   ");
        assert_eq!(query, "free");
        assert!(matches(freelook, Filter::All, &query, &mods));
        assert!(!matches(freelook, Filter::Favorites, &query, &mods));
        assert!(matches(freelook, Filter::All, "", &mods));
        assert!(!matches(freelook, Filter::All, "zzz", &mods));
        assert!(contains_query("Toggle Sprint", "sprint"));
        assert!(!contains_query("abc", "abcd"));
        let mut digits = [0u8; 4];
        assert_eq!(count_text(0, &mut digits), "0");
        assert_eq!(count_text(31, &mut digits), "31");
        assert_eq!(count_text(123_456, &mut digits), "9999");
    }

    #[test]
    fn sidebar_opens_on_hover_or_pin_and_shows_labels_only_when_open() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        draw(&mut menu, &mods, &fixture);
        let filter = filter_hit(Filter::All);
        let width = |menu: &ModMenu| {
            menu.hits
                .iter()
                .find(|(_, hit)| *hit == filter)
                .map(|(rect, _)| rect.w)
                .unwrap()
        };
        assert_eq!(menu.drawer_amount(), 0.0);
        assert!(width(&menu) < RAIL_W);
        let (x, y) = center_of(&menu, filter);
        menu.cursor(x, y, VIEW, &mut mods, &frame);
        assert!(menu.drawer_hover);
        menu.advance(Some(DRAWER_SECONDS / 2.0));
        let half = menu.drawer_amount();
        assert!(half > 0.0 && half < 1.0, "{half}");
        menu.advance(Some(DRAWER_SECONDS));
        assert_eq!(menu.drawer_amount(), 1.0);
        draw(&mut menu, &mods, &fixture);
        assert!(width(&menu) > RAIL_W * 2.0);
        menu.cursor(VIEW.width as f32 - 2.0, y, VIEW, &mut mods, &frame);
        assert!(!menu.drawer_hover);
        menu.advance(Some(1.0));
        assert_eq!(menu.drawer_amount(), 0.0);

        let tab = |menu: &ModMenu| center_of(menu, Hit::TabMods).0;
        draw(&mut menu, &mods, &fixture);
        let before = tab(&menu);
        click(&mut menu, &mut mods, &fixture, Hit::SidebarPin);
        menu.advance(Some(1.0));
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.drawer_amount(), 1.0);
        assert!(tab(&menu) > before, "a pinned sidebar pushes the content");
        click(&mut menu, &mut mods, &fixture, Hit::TabSettings);
        assert!(menu.hits.iter().any(|&(_, hit)| hit == Hit::Section(0)));
        assert!(menu.hits.iter().all(|&(_, hit)| hit != filter));
        click(&mut menu, &mut mods, &fixture, Hit::TabMods);
        assert!(menu.hits.iter().any(|&(_, hit)| hit == filter));
    }

    #[test]
    fn content_starts_clear_of_the_drawer_pinned_or_not() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        let left_edge = |menu: &ModMenu, pick: fn(Hit) -> bool| {
            menu.hits
                .iter()
                .filter(|(_, hit)| pick(*hit))
                .map(|(rect, _)| rect.x)
                .fold(f32::MAX, f32::min)
        };
        let is_row = |hit: Hit| matches!(hit, Hit::Theme(_));
        let is_card = |hit: Hit| matches!(hit, Hit::Card(i) if i != usize::MAX);

        let mut menu = ModMenu::new();
        menu.open(Page::Settings);
        draw(&mut menu, &mods, &fixture);
        assert!(left_edge(&menu, is_row) >= RAIL_W);
        let (x, y) = center_of(&menu, Hit::Section(0));
        menu.cursor(x, y, VIEW, &mut mods, &frame);
        menu.advance(Some(DRAWER_SECONDS));
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.drawer_amount(), 1.0);
        let drawer_right = menu.rail.x + menu.rail.w;
        assert!(drawer_right >= DRAWER_W);
        assert!(left_edge(&menu, is_row) >= drawer_right);
        assert!(left_edge(&menu, |hit| hit == Hit::TabSettings) >= drawer_right);

        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        draw(&mut menu, &mods, &fixture);
        assert!(left_edge(&menu, is_card) >= RAIL_W);
        let (x, y) = center_of(&menu, filter_hit(Filter::All));
        menu.cursor(x, y, VIEW, &mut mods, &frame);
        menu.advance(Some(DRAWER_SECONDS));
        draw(&mut menu, &mods, &fixture);
        let drawer_right = menu.rail.x + menu.rail.w;
        assert!(left_edge(&menu, is_card) >= drawer_right);
    }

    #[test]
    fn import_section_offers_one_click_and_a_detailed_plan() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Settings);
        menu.show_section("Import");
        let mut importer = Importer::scene("import");
        importer.sources[0].icon_slot = Some(importer::icon_slot(mako_import::Client::Lunar));
        menu.set_importer(importer);
        draw(&mut menu, &mods, &fixture);
        let has = |menu: &ModMenu, hit: Hit| menu.hits.iter().any(|&(_, h)| h == hit);
        assert!(has(&menu, Hit::ImportQuick(0)));
        assert!(has(&menu, Hit::ImportChoose(0)));
        assert!(!has(&menu, Hit::ImportQuick(1)));
        assert!(has(&menu, Hit::ImportUndo(0)));

        click(&mut menu, &mut mods, &fixture, Hit::ImportChoose(0));
        draw(&mut menu, &mods, &fixture);
        assert!(has(&menu, Hit::ImportApply));
        assert!(has(&menu, Hit::ImportGroup(0)));
        let before = menu.importer.as_ref().map_or(0, Importer::selected_count);
        assert!(before > 0);
        click(&mut menu, &mut mods, &fixture, Hit::ImportItem(0));
        let after = menu.importer.as_ref().map_or(0, Importer::selected_count);
        assert_eq!(after + 1, before);

        click(&mut menu, &mut mods, &fixture, Hit::ImportBack);
        draw(&mut menu, &mods, &fixture);
        assert!(has(&menu, Hit::ImportQuick(0)));
        assert!(!has(&menu, Hit::ImportApply));
    }

    #[test]
    fn settings_sections_change_the_real_game_options() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Settings);
        menu.set_options(&GameOptions::default());
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.take_options(), None);
        for section in [
            Section::General,
            Section::Performance,
            Section::Hud,
            Section::Chat,
            Section::Privacy,
            Section::Developer,
        ] {
            click(&mut menu, &mut mods, &fixture, section_hit(section));
            for &row in section_rows(section) {
                let hit = match row {
                    Row::Flag(flag) => Hit::Flag(flag),
                    Row::Cycle(cycle) => Hit::Cycle(cycle, 1),
                    Row::Slider(slider) => Hit::Slider(SliderTarget::Game(slider)),
                    Row::Preset => Hit::PerfPreset(PerformancePreset::MaxFps),
                    _ => continue,
                };
                assert!(
                    reveal(&mut menu, &mods, &fixture, hit),
                    "{row:?} is not reachable"
                );
            }
        }

        click(
            &mut menu,
            &mut mods,
            &fixture,
            section_hit(Section::Performance),
        );
        assert!(reveal(
            &mut menu,
            &mods,
            &fixture,
            Hit::Cycle(Cycle::FarDistance, 1)
        ));
        click(
            &mut menu,
            &mut mods,
            &fixture,
            Hit::Cycle(Cycle::FarDistance, 1),
        );
        assert_eq!(menu.take_options().unwrap().far_distance, 64);
        assert!(menu.take_save());
    }

    #[test]
    fn performance_presets_apply_and_show_custom_after_a_change() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Settings);
        menu.set_options(&GameOptions::default());
        draw(&mut menu, &mods, &fixture);
        click(
            &mut menu,
            &mut mods,
            &fixture,
            section_hit(Section::Performance),
        );
        click(
            &mut menu,
            &mut mods,
            &fixture,
            Hit::PerfPreset(PerformancePreset::MaxFps),
        );
        let options = menu.take_options().unwrap();
        assert_eq!(
            options.performance_preset(),
            Some(PerformancePreset::MaxFps)
        );
        assert!(menu.take_save());
        assert!(reveal(
            &mut menu,
            &mods,
            &fixture,
            Hit::Cycle(Cycle::Particles, 1)
        ));
        click(
            &mut menu,
            &mut mods,
            &fixture,
            Hit::Cycle(Cycle::Particles, 1),
        );
        let options = menu.take_options().unwrap();
        assert_eq!(options.performance_preset(), None);
        assert_eq!(options.render_distance, 6);
    }

    #[test]
    fn top_tabs_show_the_label_only_on_the_selected_tab() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        draw(&mut menu, &mods, &fixture);
        let rect = |menu: &ModMenu, hit: Hit| {
            menu.hits
                .iter()
                .find(|(_, h)| *h == hit)
                .map(|(r, _)| *r)
                .unwrap()
        };
        let check_hits = |menu: &ModMenu| {
            for hit in [Hit::TabMods, Hit::TabPeakstone, Hit::TabSettings] {
                let r = rect(menu, hit);
                for point in [(r.x + 0.5, r.y + 0.5), (r.x + r.w - 0.5, r.y + r.h - 0.5)] {
                    assert_eq!(menu.hit_at(point), Some(hit));
                }
            }
        };
        let (mods_tab, peakstone_tab, settings_tab) = (
            rect(&menu, Hit::TabMods),
            rect(&menu, Hit::TabPeakstone),
            rect(&menu, Hit::TabSettings),
        );
        assert!(menu.hits.iter().all(|&(_, h)| h != Hit::TabLocker));
        assert_eq!(settings_tab.w, TAB_H);
        assert_eq!(peakstone_tab.w, TAB_H);
        assert!(mods_tab.w > 2.0 * TAB_H, "{}", mods_tab.w);
        assert!((peakstone_tab.x - (mods_tab.x + mods_tab.w + 8.0)).abs() < 1.0);
        assert!((settings_tab.x - (peakstone_tab.x + peakstone_tab.w + 8.0)).abs() < 1.0);
        check_hits(&menu);

        click(&mut menu, &mut mods, &fixture, Hit::TabSettings);
        let mut settings_w = rect(&menu, Hit::TabSettings).w;
        let mut mods_w = rect(&menu, Hit::TabMods).w;
        for _ in 0..12 {
            menu.advance(Some(TAB_SECONDS / 10.0));
            draw(&mut menu, &mods, &fixture);
            let (m, p, s) = (
                rect(&menu, Hit::TabMods),
                rect(&menu, Hit::TabPeakstone),
                rect(&menu, Hit::TabSettings),
            );
            assert!(s.w >= settings_w && m.w <= mods_w, "{} {}", m.w, s.w);
            assert!((p.x - (m.x + m.w + 8.0)).abs() < 1.0);
            assert!((s.x - (p.x + p.w + 8.0)).abs() < 1.0);
            check_hits(&menu);
            (settings_w, mods_w) = (s.w, m.w);
        }
        assert_eq!(mods_w, TAB_H);
        assert!(settings_w > 2.0 * TAB_H, "{settings_w}");

        assert_eq!(tab_width(10.0, 0.0), TAB_H);
        assert_eq!(tab_width(10.0, 1.0), TAB_H + 10.0 + TAB_PAD);
        let half = tab_width(10.0, 0.5);
        assert!(half > TAB_H && half < TAB_H + 10.0 + TAB_PAD);
    }

    #[test]
    fn the_locker_is_its_own_screen_and_not_a_settings_section() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Settings);
        draw(&mut menu, &mods, &fixture);
        assert!(SECTIONS.iter().all(|(_, name, ..)| *name != "Cosmetics"));
        assert!(menu.locker_preview().is_none());

        menu.open_locker();
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.page, Page::Locker);
        let (w, h) = (VIEW.width as f32 / 3.0, VIEW.height as f32 / 3.0);
        assert!(menu.frame_rect.w >= w - 2.0 * LOCKER_MARGIN - 1.0);
        assert!(menu.frame_rect.h >= h - 2.0 * LOCKER_MARGIN - 1.0);
        assert!(menu.locker_preview().is_some());
        let shown = |menu: &ModMenu, hit: Hit| menu.hits.iter().any(|&(_, h)| h == hit);
        for hit in [
            Hit::LockerTab(0),
            Hit::LockerStage,
            Hit::Cape(CapeChoice::NONE),
            Hit::Cape(CapeChoice::MAKO_BETA),
        ] {
            assert!(shown(&menu, hit), "{hit:?} is not on screen");
        }
        assert!(!shown(&menu, Hit::Section(0)));
        for hit in [Hit::TabMods, Hit::TabPeakstone, Hit::TabSettings] {
            assert!(!shown(&menu, hit), "{hit:?} is on the locker screen");
        }

        click(
            &mut menu,
            &mut mods,
            &fixture,
            Hit::Cape(CapeChoice::MAKO_BETA),
        );
        assert_eq!(menu.locker_pick, CapeChoice::MAKO_BETA);
        assert!(menu.key(KeyCode::Escape, None, false, &mut mods).closed);
        assert!(!menu.is_open());
    }

    #[test]
    fn the_locker_opened_from_the_hud_editor_goes_back_to_it() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::HudEditor);
        menu.activate(Hit::Locker, 1, &mut mods);
        assert_eq!(menu.page, Page::Locker);
        draw(&mut menu, &mods, &fixture);
        assert!(!menu.key(KeyCode::Escape, None, false, &mut mods).closed);
        assert_eq!(menu.page, Page::HudEditor);
        menu.open_locker();
        menu.show(Page::Store);
        assert!(!menu.key(KeyCode::Escape, None, false, &mut mods).closed);
        assert_eq!(menu.page, Page::Locker);
    }

    #[test]
    fn the_store_opened_from_the_title_screen_closes_on_escape() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open_store();
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.page, Page::Store);
        assert!(menu.hits.iter().any(|&(_, hit)| hit == Hit::TabStore));
        assert!(menu.key(KeyCode::Escape, None, false, &mut mods).closed);
        assert!(!menu.is_open());
        menu.open(Page::HudEditor);
        menu.show(Page::Store);
        assert!(!menu.key(KeyCode::Escape, None, false, &mut mods).closed);
        assert_eq!(menu.page, Page::HudEditor);
    }

    #[test]
    fn the_locker_shows_hats_from_the_front() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Locker);
        let capes = menu.locker_yaw;
        // The stage turns slowly by itself between two frames.
        let near = |yaw: f32, wanted: f32| (yaw - wanted).abs() < 1.0;
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::LockerTab(1));
        assert!(near(menu.locker_yaw, capes - 180.0), "{}", menu.locker_yaw);
        menu.locker_yaw += 40.0;
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::LockerTab(1));
        assert!(near(menu.locker_yaw, capes - 140.0), "{}", menu.locker_yaw);
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::LockerTab(0));
        assert!(near(menu.locker_yaw, capes), "{}", menu.locker_yaw);
    }

    #[test]
    fn dragging_the_locker_stage_turns_the_player() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Locker);
        draw(&mut menu, &mods, &fixture);
        let (x, y) = center_of(&menu, Hit::LockerStage);
        menu.cursor(x, y, VIEW, &mut mods, &frame);
        menu.press(MouseButton::Left, VIEW, &mut mods, &frame);
        let near_side = |yaw: f32| {
            use mako_render::player_model::{InventoryLook, inventory_matrix, root_matrix};
            let look = InventoryLook {
                body_yaw: yaw,
                head_yaw: 0.0,
                head_pitch: 0.0,
                tilt: 0.0,
            };
            inventory_matrix(0.0, 0.0, 1.0, look) * root_matrix(glam::Vec3::ZERO, yaw, false)
        };
        let before = near_side(menu.locker_yaw);
        // The point of the model closest to the viewer, who looks from +z.
        let grabbed = before
            .inverse()
            .transform_point3(before.w_axis.truncate() + glam::Vec3::Z);
        menu.cursor(x + 40.0, y, VIEW, &mut mods, &frame);
        let after = near_side(menu.locker_yaw);
        assert!(after.transform_point3(grabbed).x > before.transform_point3(grabbed).x);
        let turned = menu.locker_yaw;
        menu.advance(Some(1.0));
        assert_eq!(menu.locker_yaw, turned);
        menu.release(MouseButton::Left, &mut mods);
        menu.advance(Some(1.0));
        assert!(menu.locker_yaw != turned);
    }

    fn vertices(menu: &mut ModMenu, mods: &Mods, fixture: &Fixture) -> usize {
        let mut ui = Ui::new();
        ui.begin(VIEW.width, VIEW.height, 3.0);
        menu.anim_tick = Some(Instant::now());
        let _ = menu.draw(&mut ui, VIEW, mods, &fixture.frame());
        ui.vertex_count()
    }

    #[test]
    fn hover_help_waits_and_costs_nothing_without_hover() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        draw(&mut menu, &mods, &fixture);
        menu.cursor(1.0, 1.0, VIEW, &mut mods, &frame);
        let idle = vertices(&mut menu, &mods, &fixture);
        let hits = menu.hits.clone();
        menu.advance(Some(5.0));
        assert_eq!(menu.help, None);
        assert_eq!(vertices(&mut menu, &mods, &fixture), idle);
        assert_eq!(menu.hits, hits);

        let (x, y) = center_of(&menu, Hit::Card(0));
        menu.cursor(x, y, VIEW, &mut mods, &frame);
        let hovered = vertices(&mut menu, &mods, &fixture);
        assert_eq!(menu.help, Some(Help::Mod(0)));
        menu.advance(Some(HELP_DELAY * 0.5));
        assert!(!menu.help_visible());
        assert_eq!(vertices(&mut menu, &mods, &fixture), hovered);
        menu.advance(Some(HELP_DELAY * 0.6));
        assert!(menu.help_visible());
        assert!(vertices(&mut menu, &mods, &fixture) > hovered);

        let (x, y) = center_of(&menu, Hit::Card(1));
        menu.cursor(x, y, VIEW, &mut mods, &frame);
        vertices(&mut menu, &mods, &fixture);
        assert_eq!(menu.help, Some(Help::Mod(1)));
        assert!(!menu.help_visible(), "a new card waits again");
        menu.cursor(1.0, 1.0, VIEW, &mut mods, &frame);
        vertices(&mut menu, &mods, &fixture);
        assert_eq!(menu.help, None);
    }

    #[test]
    fn section_info_icon_shows_the_description_on_hover() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Settings);
        draw(&mut menu, &mods, &fixture);
        for (index, (section, ..)) in SECTIONS.iter().enumerate() {
            click(&mut menu, &mut mods, &fixture, section_hit(*section));
            menu.cursor(1.0, 1.0, VIEW, &mut mods, &frame);
            settle(&mut menu);
            draw(&mut menu, &mods, &fixture);
            let info = Hit::Help(Help::Section(index));
            let rect = menu
                .hits
                .iter()
                .find(|(_, hit)| *hit == info)
                .map(|(rect, _)| *rect)
                .unwrap_or_else(|| panic!("{info:?} is not on screen"));
            assert!(rect.w <= 2.0 * (INFO_R + 3.0) && rect.h <= 2.0 * (INFO_R + 3.0));
            assert!(
                menu.hits
                    .iter()
                    .filter(|(_, hit)| matches!(hit, Hit::Flag(_) | Hit::Theme(_)))
                    .all(|(row, _)| row.y >= rect.y + rect.h),
                "the rows start below the title"
            );
            assert_eq!(menu.help, None);
            let (x, y) = center_of(&menu, info);
            menu.cursor(x, y, VIEW, &mut mods, &frame);
            draw(&mut menu, &mods, &fixture);
            assert_eq!(menu.help, Some(Help::Section(index)));
            menu.advance(Some(HELP_DELAY * 1.1));
            assert!(menu.help_visible());
            let s = VIEW.menu_scale();
            menu.cursor(x + (INFO_R + 6.0) * s, y, VIEW, &mut mods, &frame);
            draw(&mut menu, &mods, &fixture);
            assert_eq!(menu.help, None, "the hover area stays small");
        }
    }

    #[test]
    fn help_panels_stay_inside_and_flip_near_edges() {
        let bounds = Rect::new(0.0, 0.0, 400.0, 200.0);
        let size = (100.0, 50.0);
        let beside = place_beside(Rect::new(20.0, 20.0, 60.0, 40.0), size, bounds);
        assert_eq!((beside.x, beside.y), (86.0, 20.0));
        let flipped = place_beside(Rect::new(280.0, 20.0, 60.0, 40.0), size, bounds);
        assert_eq!((flipped.x, flipped.y), (174.0, 20.0));
        let below = place_beside(Rect::new(10.0, 20.0, 380.0, 30.0), size, bounds);
        assert_eq!((below.x, below.y), (18.0, 56.0));
        let above = place_beside(Rect::new(10.0, 170.0, 380.0, 25.0), size, bounds);
        assert_eq!((above.x, above.y), (18.0, 114.0));
        let low = place_beside(Rect::new(20.0, 180.0, 60.0, 15.0), size, bounds);
        assert_eq!((low.x, low.y), (86.0, 150.0));

        let mut ui = Ui::new();
        ui.begin(1280, 720, 1.0);
        let text = "Draws a dark box behind the text so it is easy to read.";
        let mut rest = text;
        let mut lines = 0;
        while !rest.trim().is_empty() {
            let (line, next) = split_line(&mut ui, rest, HELP_TEXT, 60.0);
            assert!(!line.is_empty());
            assert!(ui.text_width(line, HELP_TEXT, Weight::Regular) <= 60.0 || !line.contains(' '));
            rest = next;
            lines += 1;
        }
        assert!(lines > 1);
    }

    #[test]
    fn right_click_on_a_card_opens_its_settings() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        draw(&mut menu, &mods, &fixture);
        let fps = BUILTIN.iter().position(|m| m.id == mako_mods::FPS).unwrap();
        for hit in [Hit::Card(fps), Hit::Toggle(fps), Hit::Favorite(fps)] {
            menu.show(Page::Mods);
            draw(&mut menu, &mods, &fixture);
            let (x, y) = center_of(&menu, hit);
            menu.cursor(x, y, VIEW, &mut mods, &frame);
            let outcome = menu.press(MouseButton::Right, VIEW, &mut mods, &frame);
            assert!(outcome.click);
            assert_eq!(menu.page, Page::Mod(fps));
            assert!(!mods.config.enabled(mako_mods::FPS));
            assert!(!mods.config.favorite(mako_mods::FPS));
        }
        draw(&mut menu, &mods, &fixture);
        let (x, y) = center_of(&menu, Hit::Back);
        menu.cursor(x, y, VIEW, &mut mods, &frame);
        assert!(
            !menu
                .press(MouseButton::Right, VIEW, &mut mods, &frame)
                .click
        );
        assert_eq!(menu.page, Page::Mod(fps));
    }

    #[test]
    fn cycles_step_back_to_the_previous_value() {
        let mut options = GameOptions::default();
        for cycle in [
            Cycle::FarDistance,
            Cycle::ExactDistance,
            Cycle::FarDetail,
            Cycle::ChatVisibility,
            Cycle::Graphics,
            Cycle::SmoothLighting,
            Cycle::Clouds,
            Cycle::Particles,
            Cycle::EntityDistance,
            Cycle::MeshThreads,
            Cycle::InactivityFps,
        ] {
            let start = options.clone();
            cycle.next(&mut options);
            assert_ne!(options, start, "{cycle:?}");
            cycle.previous(&mut options);
            assert_eq!(options, start, "{cycle:?}");
            assert!(!cycle.value(&options).contains(':'));
        }
        assert_eq!(label_value("Graphics: Fancy".into()), "Fancy");
        assert_eq!(label_value("Plain".into()), "Plain");
    }

    #[test]
    fn colors_convert_between_rgb_and_hsv() {
        for color in [0xff0000, 0x00ff00, 0x0000ff, 0x27a9e1, 0x808080, 0x000000] {
            assert_eq!(hsv_to_rgb(rgb_to_hsv(color)), color, "{color:06x}");
        }
    }

    #[test]
    fn themes_apply_from_the_title_picker() {
        let fixture = Fixture::new();
        let mut mods = Mods::new(ModConfig::default(), None);
        let mut menu = ModMenu::new();
        menu.open_themes();
        draw(&mut menu, &mods, &fixture);
        click(
            &mut menu,
            &mut mods,
            &fixture,
            Hit::Theme(MenuTheme::Sakura),
        );
        assert_eq!(mods.config.menu_theme, MenuTheme::Sakura);
        assert!(menu.key(KeyCode::Escape, None, false, &mut mods).closed);
    }

    #[test]
    fn corner_handles_resize_past_double_size_and_keep_the_far_corner() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut mods = Mods::new(ModConfig::default(), None);
        mods.toggle(mako_mods::FPS);
        let mut menu = ModMenu::new();
        menu.open(Page::HudEditor);
        draw(&mut menu, &mods, &fixture);
        let g = VIEW.gui();
        let (_, rect, scale) = menu.elements[0];
        assert_eq!(scale, 1.0);
        let (hx, hy) = Corner::BottomRight.point(rect);
        menu.cursor(hx * g, hy * g, VIEW, &mut mods, &frame);
        menu.press(MouseButton::Left, VIEW, &mut mods, &frame);
        menu.cursor(
            (rect.x + rect.w * 2.6) * g,
            (rect.y + rect.h * 2.6) * g,
            VIEW,
            &mut mods,
            &frame,
        );
        menu.release(MouseButton::Left, &mut mods);
        draw(&mut menu, &mods, &fixture);
        let (_, bigger, scale) = menu.elements[0];
        assert!(scale > 2.0 && scale <= Placement::MAX_SCALE, "{scale}");
        assert_eq!((bigger.x, bigger.y), (rect.x, rect.y));
        let saved = mods.config.placement(mako_mods::FPS).map(|p| p.scale);
        assert!(saved.is_some_and(|s| (s - scale).abs() < 1e-4), "{saved:?}");

        let (hx, hy) = Corner::BottomRight.point(bigger);
        menu.cursor(hx * g, hy * g, VIEW, &mut mods, &frame);
        menu.press(MouseButton::Left, VIEW, &mut mods, &frame);
        menu.cursor(rect.x * g, rect.y * g, VIEW, &mut mods, &frame);
        menu.release(MouseButton::Left, &mut mods);
        draw(&mut menu, &mods, &fixture);
        let (_, _, smallest) = menu.elements[0];
        assert_eq!(smallest, scale_bounds(g).0);
    }

    #[test]
    fn wildcard_locks_all_mods_in_menu_and_leaving_server_restores_them() {
        let fixture = Fixture::new();
        let frame = fixture.frame();
        let mut config = ModConfig::default();
        for info in BUILTIN {
            config.set_enabled(info.id, true);
        }
        let mut mods = Mods::new(config, None);
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        menu.show(Page::Mods);

        mods.receive(
            mako_mods::control::CHANNEL,
            br#"{"v":1,"type":"disable","mods":[{"id":"*","reason":"Ranked lock."}]}"#,
        );
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.visible.len(), BUILTIN.len());

        click(&mut menu, &mut mods, &fixture, filter_hit(Filter::Server));
        draw(&mut menu, &mods, &fixture);
        assert_eq!(menu.visible.len(), BUILTIN.len());

        let freelook = BUILTIN
            .iter()
            .position(|m| m.id == mako_mods::FREELOOK)
            .unwrap();
        let fps = BUILTIN.iter().position(|m| m.id == mako_mods::FPS).unwrap();
        assert!(!click(&mut menu, &mut mods, &fixture, Hit::Toggle(freelook)).click);
        assert!(!mods.active(mako_mods::FREELOOK));
        assert!(mods.config.enabled(mako_mods::FREELOOK));

        let (x, y) = center_of(&menu, Hit::Card(freelook));
        menu.cursor(x, y, VIEW, &mut mods, &frame);
        assert_eq!(menu.help, Some(Help::Mod(freelook)));

        menu.show(Page::Mod(freelook));
        draw(&mut menu, &mods, &fixture);
        assert!(!click(&mut menu, &mut mods, &fixture, Hit::Toggle(freelook)).click);
        assert_eq!(mods.reason(mako_mods::FREELOOK), Some("Ranked lock."));

        mods.receive(
            mako_mods::control::CHANNEL,
            br#"{"v":1,"type":"allow","mods":["fps"]}"#,
        );
        assert!(mods.active(mako_mods::FPS));
        assert!(!mods.active(mako_mods::FREELOOK));

        menu.show(Page::Mods);
        draw(&mut menu, &mods, &fixture);
        assert!(!menu.visible.contains(&fps));
        assert!(menu.visible.contains(&freelook));

        mods.leave_server();
        draw(&mut menu, &mods, &fixture);
        assert!(menu.visible.is_empty());
        for info in BUILTIN {
            assert!(mods.active(info.id));
        }
    }

    fn shader_page(properties: &str) -> (tempfile::TempDir, Mods, ModMenu) {
        let dir = tempfile::tempdir().unwrap();
        let shaders = dir.path().join("shaderpacks/glow/shaders");
        std::fs::create_dir_all(shaders.join("lang")).unwrap();
        let main = "#define SIZE 2 // [1 2 4]\n#define SOFT 1 // [1 2]\n#define BLOOM\n\
            void main() { gl_FragColor = vec4(SIZE); }";
        std::fs::write(shaders.join("final.fsh"), main).unwrap();
        std::fs::write(shaders.join("shaders.properties"), properties).unwrap();
        let lang = "option.SIZE=\u{a7}aSize\noption.SIZE.comment=How big\noption.SOFT=Shadow edges\n\
            profile.HIGH=Best\nscreen.LIGHT=Light";
        std::fs::write(shaders.join("lang/en_US.lang"), lang).unwrap();
        let path = dir.path().join("mods/player.json");
        std::fs::create_dir_all(dir.path().join("mods")).unwrap();
        let mut mods = Mods::new(ModConfig::default(), Some(path));
        mods.config.set_shader_pack(Some("glow"));
        let page = BUILTIN
            .iter()
            .position(|info| info.id == mako_mods::SHADERS);
        let mut menu = ModMenu::new();
        menu.open(Page::Mods);
        menu.show(Page::Mod(page.unwrap()));
        (dir, mods, menu)
    }

    const SCREENS: &str = "profile.LOW=SIZE=1\nprofile.HIGH=SIZE=4\nsliders=SIZE\n\
        screen=<profile> <empty> SIZE [LIGHT] *\nscreen.LIGHT=BLOOM\nscreen.LIGHT.columns=1";

    #[test]
    fn pack_options_are_changed_applied_and_reset() {
        use pack_options::PackHit;
        let fixture = Fixture::new();
        let (dir, mut mods, mut menu) = shader_page(SCREENS);
        let saved = || std::fs::read_to_string(dir.path().join("shaderpacks/glow.txt"));
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::Pack(PackHit::Open));
        let options = |menu: &ModMenu| menu.shaders.options.clone().unwrap();
        assert_eq!(options(&menu).profile(), None, "neither has SIZE 2");
        let next = Hit::Pack(PackHit::Profile(1));
        click(&mut menu, &mut mods, &fixture, next);
        click(&mut menu, &mut mods, &fixture, next);
        assert_eq!(options(&menu).profile(), Some("HIGH"));

        // By name: BLOOM, SIZE, SOFT.
        let size = SliderTarget::PackOption(1);
        drag_slider_to(&mut menu, &mut mods, &fixture, size, 0.5);
        assert_eq!(options(&menu).value("SIZE"), Some("2"));
        drag_slider_to(&mut menu, &mut mods, &fixture, size, 1.0);
        let soft = Hit::Pack(PackHit::Option(2, 1));
        click(&mut menu, &mut mods, &fixture, soft);

        let light = Hit::Pack(PackHit::Screen(3));
        click(&mut menu, &mut mods, &fixture, light);
        let bloom = Hit::Pack(PackHit::Option(0, 1));
        click(&mut menu, &mut mods, &fixture, bloom);
        assert!(!menu.hits.iter().any(|&(_, hit)| hit == soft));
        assert!(saved().is_err() && !menu.take_shader_reload());

        click(&mut menu, &mut mods, &fixture, Hit::Pack(PackHit::Apply));
        assert_eq!(saved().unwrap(), "BLOOM=false\nSIZE=4\nSOFT=2\n");
        assert!(menu.take_shader_reload());
        menu.set_shader_error(Some("glow: final.fsh:1: bad"));
        click(&mut menu, &mut mods, &fixture, Hit::Pack(PackHit::Reset));
        assert_eq!(saved().unwrap(), "");
        assert!(menu.take_shader_reload());
        assert!(menu.shaders.options_open(), "the screen stays open");

        // Back goes one screen at a time.
        click(&mut menu, &mut mods, &fixture, Hit::Pack(PackHit::Back));
        assert!(menu.hits.iter().any(|&(_, hit)| hit == light));
        menu.key(KeyCode::Escape, None, false, &mut mods);
        assert!(!menu.shaders.options_open());
        assert!(matches!(menu.page, Page::Mod(_)));
    }

    #[test]
    fn pack_options_use_the_names_of_the_pack() {
        use pack_options::PackHelp;
        let fixture = Fixture::new();
        let (_dir, mods, mut menu) = shader_page(SCREENS);
        draw(&mut menu, &mods, &fixture);
        let help = |option| menu.shaders.help(PackHelp::Option(option));
        assert_eq!(help(1), Some(("Size".into(), "How big".into())));
        assert_eq!(help(0), None, "nothing to say");
    }

    #[test]
    fn pack_options_hide_without_any_and_leave_with_the_pack() {
        use pack_options::PackHit;
        let fixture = Fixture::new();
        let (dir, mut mods, mut menu) = shader_page("");
        let open = Hit::Pack(PackHit::Open);
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, open);
        assert!(menu.shaders.options_open());
        let main = "void main() { gl_FragColor = vec4(1.0); }";
        let plain = dir.path().join("shaderpacks/plain/shaders");
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::write(plain.join("final.fsh"), main).unwrap();
        for pack in [Some("plain"), None] {
            mods.config.set_shader_pack(pack);
            draw(&mut menu, &mods, &fixture);
            assert!(!menu.shaders.options_open());
            assert!(!menu.hits.iter().any(|&(_, hit)| hit == open));
        }
    }

    fn type_text(menu: &mut ModMenu, mods: &mut Mods, fixture: &Fixture, text: &str) {
        let mut buf = [0u8; 4];
        for c in text.chars() {
            let typed = c.encode_utf8(&mut buf);
            menu.key(KeyCode::KeyA, Some(typed), false, mods);
        }
        draw(menu, mods, fixture);
    }

    fn right_click(menu: &mut ModMenu, mods: &mut Mods, fixture: &Fixture, hit: Hit) -> Outcome {
        let (x, y) = center_of(menu, hit);
        menu.cursor(x, y, VIEW, mods, &fixture.frame());
        let outcome = menu.press(MouseButton::Right, VIEW, mods, &fixture.frame());
        menu.release(MouseButton::Right, mods);
        draw(menu, mods, fixture);
        outcome
    }

    #[test]
    fn pack_options_are_searched_across_screens() {
        use pack_options::PackHit;
        let fixture = Fixture::new();
        let (_dir, mut mods, mut menu) = shader_page(SCREENS);
        let shows = |menu: &ModMenu, hit| menu.hits.iter().any(|&(_, h)| h == hit);
        let search = Hit::Pack(PackHit::Search);
        let light = Hit::Pack(PackHit::Screen(3));
        let bloom = Hit::Pack(PackHit::Option(0, 1));
        let soft = Hit::Pack(PackHit::Option(2, 1));
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::Pack(PackHit::Open));
        assert!(shows(&menu, light) && !shows(&menu, bloom));

        click(&mut menu, &mut mods, &fixture, search);
        type_text(&mut menu, &mut mods, &fixture, "bLoO");
        assert!(shows(&menu, bloom), "it is on another screen");
        assert!(!shows(&menu, soft) && !shows(&menu, light));
        click(&mut menu, &mut mods, &fixture, bloom);
        let options = menu.shaders.options.as_ref().unwrap();
        assert_eq!(options.value("BLOOM"), Some("false"));
        assert!(!menu.shaders.search_focused(), "the click was elsewhere");

        // The first Escape only leaves the search.
        assert!(!menu.key(KeyCode::Escape, None, false, &mut mods).closed);
        draw(&mut menu, &mods, &fixture);
        assert!(menu.shaders.options_open() && shows(&menu, light));

        // The same from another screen, by the label, with an empty box at the end.
        click(&mut menu, &mut mods, &fixture, light);
        click(&mut menu, &mut mods, &fixture, search);
        type_text(&mut menu, &mut mods, &fixture, "SHADOWx");
        assert!(!shows(&menu, soft) && !shows(&menu, bloom));
        menu.key(KeyCode::Backspace, None, false, &mut mods);
        draw(&mut menu, &mods, &fixture);
        assert!(shows(&menu, soft) && !shows(&menu, bloom));
        click(
            &mut menu,
            &mut mods,
            &fixture,
            Hit::Pack(PackHit::SearchClear),
        );
        assert!(shows(&menu, bloom) && !shows(&menu, soft), "LIGHT is back");
        click(&mut menu, &mut mods, &fixture, search);
        assert!(menu.shaders.search_focused());
        menu.key(KeyCode::Escape, None, false, &mut mods);
        draw(&mut menu, &mods, &fixture);
        assert!(!menu.shaders.search_focused() && shows(&menu, bloom));
        menu.key(KeyCode::Escape, None, false, &mut mods);
        draw(&mut menu, &mods, &fixture);
        assert!(shows(&menu, light), "then Escape goes back as before");
    }

    #[test]
    fn right_click_resets_one_pack_option_and_discard_all_changes() {
        use pack_options::PackHit;
        let fixture = Fixture::new();
        let (dir, mut mods, mut menu) = shader_page(SCREENS);
        let saved = || std::fs::read_to_string(dir.path().join("shaderpacks/glow.txt"));
        let value = |menu: &ModMenu, name: &str| {
            let options = menu.shaders.options.as_ref().unwrap();
            options.value(name).unwrap().to_owned()
        };
        let soft = Hit::Pack(PackHit::Option(2, 1));
        let size = SliderTarget::PackOption(1);
        let discard = Hit::Pack(PackHit::Discard);
        let shows = |menu: &ModMenu, hit| menu.hits.iter().any(|&(_, h)| h == hit);
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::Pack(PackHit::Open));
        assert!(!shows(&menu, discard), "nothing to discard");
        assert!(!right_click(&mut menu, &mut mods, &fixture, soft).click);
        assert_eq!(value(&menu, "SOFT"), "1", "it does not step");

        click(&mut menu, &mut mods, &fixture, soft);
        drag_slider_to(&mut menu, &mut mods, &fixture, size, 1.0);
        assert!(right_click(&mut menu, &mut mods, &fixture, soft).click);
        assert_eq!(value(&menu, "SOFT"), "1");
        assert_eq!(value(&menu, "SIZE"), "4");
        click(&mut menu, &mut mods, &fixture, Hit::Pack(PackHit::Apply));
        assert!(menu.take_shader_reload() && !shows(&menu, discard));

        assert!(right_click(&mut menu, &mut mods, &fixture, Hit::Slider(size)).click);
        click(&mut menu, &mut mods, &fixture, soft);
        assert_eq!(value(&menu, "SIZE"), "2");
        click(&mut menu, &mut mods, &fixture, discard);
        assert_eq!(value(&menu, "SIZE"), "4");
        assert_eq!(value(&menu, "SOFT"), "1");
        assert!(!shows(&menu, discard) && !menu.take_shader_reload());
        assert_eq!(saved().unwrap(), "SIZE=4\n");
    }

    #[test]
    fn the_pack_list_scrolls_and_picks() {
        let fixture = Fixture::new();
        let (dir, mut mods, mut menu) = shader_page("");
        for n in 10..22 {
            let pack = dir.path().join(format!("shaderpacks/a{n}/shaders"));
            std::fs::create_dir_all(pack).unwrap();
        }
        // None, a10 to a21, glow.
        let (first, last) = (Hit::ShaderPack(0), Hit::ShaderPack(13));
        let on_screen = |menu: &ModMenu, hit| {
            let found = menu.hits.iter().find(|&&(_, h)| h == hit);
            found.is_some_and(|(rect, _)| rect.h > 0.0)
        };
        draw(&mut menu, &mods, &fixture);
        assert!(on_screen(&menu, last), "it starts at the picked pack");
        assert!(!on_screen(&menu, first));

        let (x, y) = center_of(&menu, last);
        menu.cursor(x, y, VIEW, &mut mods, &fixture.frame());
        for _ in 0..10 {
            menu.scroll(lines(1.0), false, VIEW, &mut mods, &fixture.frame());
        }
        settle(&mut menu);
        draw(&mut menu, &mods, &fixture);
        assert!(on_screen(&menu, first) && !on_screen(&menu, last));
        assert_eq!(menu.list_scroll.offset(), 0.0, "the page stays");

        click(&mut menu, &mut mods, &fixture, Hit::ShaderPack(2));
        assert_eq!(mods.config.shader_pack(), Some("a11"));
        assert!(on_screen(&menu, first), "a click does not scroll");
        click(&mut menu, &mut mods, &fixture, first);
        assert_eq!(mods.config.shader_pack(), None);

        // The keyboard gets to the packs that are scrolled away.
        for _ in 0..64 {
            if menu.is_focused(last) {
                break;
            }
            menu.key(KeyCode::ArrowDown, None, false, &mut mods);
        }
        settle(&mut menu);
        draw(&mut menu, &mods, &fixture);
        assert!(menu.is_focused(last) && on_screen(&menu, last));
        menu.key(KeyCode::Enter, None, false, &mut mods);
        assert_eq!(mods.config.shader_pack(), Some("glow"));
        click(&mut menu, &mut mods, &fixture, Hit::ShaderReload);
        assert!(menu.take_shader_reload());
    }

    #[test]
    fn options_that_cannot_be_saved_say_so() {
        use pack_options::PackHit;
        let fixture = Fixture::new();
        let (dir, mut mods, mut menu) = shader_page(SCREENS);
        std::fs::create_dir(dir.path().join("shaderpacks/glow.txt")).unwrap();
        draw(&mut menu, &mods, &fixture);
        click(&mut menu, &mut mods, &fixture, Hit::Pack(PackHit::Open));
        click(&mut menu, &mut mods, &fixture, Hit::Pack(PackHit::Apply));
        assert!(menu.shaders.save_error.is_some());
        assert!(!menu.take_shader_reload());
    }
}
