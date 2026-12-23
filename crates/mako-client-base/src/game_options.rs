use std::io::Write;
use std::path::Path;

use mako_render::FarDetail;

use crate::keybinds::{Action, KeyBinds};
use crate::limiter::InactivityFps;

const MAX_FILE_BYTES: u64 = 1 << 20;
const MAX_EXTRA_LINES: usize = 512;
const KEY_PREFIX: &str = "key_";
pub const UNLIMITED_FPS: u32 = 260;
pub const GUI_SCALES: u8 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slider {
    Fov,
    RenderDistance,
    MaxFps,
    Gamma,
    Sensitivity,
    Mipmap,
    ChatOpacity,
    ChatScale,
    ChatWidth,
    ChatHeightFocused,
    ChatHeightUnfocused,
}

impl Slider {
    fn range(self) -> (f32, f32, f32) {
        match self {
            Self::Fov => (30.0, 110.0, 1.0),
            Self::RenderDistance => (2.0, MAX_VANILLA_RENDER_DISTANCE as f32, 1.0),
            Self::MaxFps => (10.0, UNLIMITED_FPS as f32, 10.0),
            Self::Mipmap => (0.0, 4.0, 1.0),
            Self::Gamma
            | Self::Sensitivity
            | Self::ChatOpacity
            | Self::ChatScale
            | Self::ChatWidth
            | Self::ChatHeightFocused
            | Self::ChatHeightUnfocused => (0.0, 1.0, 0.0),
        }
    }

    fn snap(self, value: f32) -> f32 {
        let (min, max, step) = self.range();
        let snapped = if step > 0.0 {
            step * (value / step + 0.5).floor()
        } else {
            value
        };
        snapped.clamp(min, max)
    }

    pub fn normalize(self, value: f32) -> f32 {
        let (min, max, _) = self.range();
        ((self.snap(value) - min) / (max - min)).clamp(0.0, 1.0)
    }

    pub fn denormalize(self, t: f32) -> f32 {
        let (min, max, _) = self.range();
        self.snap(min + (max - min) * t.clamp(0.0, 1.0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmoothLighting {
    Off = 0,
    Minimum = 1,
    Maximum = 2,
}

impl SmoothLighting {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Minimum,
            Self::Minimum => Self::Maximum,
            Self::Maximum => Self::Off,
        }
    }

    fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Off),
            1 => Some(Self::Minimum),
            2 => Some(Self::Maximum),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Minimum => "Minimum",
            Self::Maximum => "Maximum",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clouds {
    Off,
    Fast,
    Fancy,
}

impl Clouds {
    pub fn next(self) -> Self {
        match self {
            Self::Fancy => Self::Fast,
            Self::Fast => Self::Off,
            Self::Off => Self::Fancy,
        }
    }

    fn from_str(value: &str) -> Option<Self> {
        match value {
            "true" => Some(Self::Fancy),
            "fast" => Some(Self::Fast),
            "false" => Some(Self::Off),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Fancy => "true",
            Self::Fast => "fast",
            Self::Off => "false",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Fancy => "Fancy",
            Self::Fast => "Fast",
            Self::Off => "OFF",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullscreenMode {
    Borderless,
    Exclusive,
}

impl FullscreenMode {
    pub fn next(self) -> Self {
        match self {
            Self::Borderless => Self::Exclusive,
            Self::Exclusive => Self::Borderless,
        }
    }

    fn from_str(value: &str) -> Option<Self> {
        match value {
            "borderless" => Some(Self::Borderless),
            "exclusive" => Some(Self::Exclusive),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Borderless => "borderless",
            Self::Exclusive => "exclusive",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Borderless => "Borderless",
            Self::Exclusive => "Exclusive",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Particles {
    All = 0,
    Decreased = 1,
    Minimal = 2,
}

impl Particles {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Decreased,
            Self::Decreased => Self::Minimal,
            Self::Minimal => Self::All,
        }
    }

    fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::All),
            1 => Some(Self::Decreased),
            2 => Some(Self::Minimal),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Decreased => "Decreased",
            Self::Minimal => "Minimal",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatVisibility {
    Shown = 0,
    CommandsOnly = 1,
    Hidden = 2,
}

impl ChatVisibility {
    pub fn next(self) -> Self {
        match self {
            Self::Shown => Self::CommandsOnly,
            Self::CommandsOnly => Self::Hidden,
            Self::Hidden => Self::Shown,
        }
    }

    fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Shown),
            1 => Some(Self::CommandsOnly),
            2 => Some(Self::Hidden),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Shown => "Shown",
            Self::CommandsOnly => "Commands Only",
            Self::Hidden => "Hidden",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkinPart {
    Cape,
    Jacket,
    LeftSleeve,
    RightSleeve,
    LeftPantsLeg,
    RightPantsLeg,
    Hat,
}

impl SkinPart {
    pub const ALL: [Self; 7] = [
        Self::Cape,
        Self::Jacket,
        Self::LeftSleeve,
        Self::RightSleeve,
        Self::LeftPantsLeg,
        Self::RightPantsLeg,
        Self::Hat,
    ];

    pub fn bit(self) -> u8 {
        match self {
            Self::Cape => 0x01,
            Self::Jacket => 0x02,
            Self::LeftSleeve => 0x04,
            Self::RightSleeve => 0x08,
            Self::LeftPantsLeg => 0x10,
            Self::RightPantsLeg => 0x20,
            Self::Hat => 0x40,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Cape => "modelPart_cape",
            Self::Jacket => "modelPart_jacket",
            Self::LeftSleeve => "modelPart_left_sleeve",
            Self::RightSleeve => "modelPart_right_sleeve",
            Self::LeftPantsLeg => "modelPart_left_pants_leg",
            Self::RightPantsLeg => "modelPart_right_pants_leg",
            Self::Hat => "modelPart_hat",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Cape => "Cape",
            Self::Jacket => "Jacket",
            Self::LeftSleeve => "Left Sleeve",
            Self::RightSleeve => "Right Sleeve",
            Self::LeftPantsLeg => "Left Pants Leg",
            Self::RightPantsLeg => "Right Pants Leg",
            Self::Hat => "Hat",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerformancePreset {
    MaxFps,
    Balanced,
    Quality,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Profile {
    render_distance: u8,
    far_distance: u16,
    far_detail: FarDetail,
    max_fps: u32,
    inactivity_fps: InactivityFps,
    fancy_graphics: bool,
    smooth_lighting: SmoothLighting,
    clouds: Clouds,
    particles: Particles,
    mipmap_levels: u8,
    entity_shadows: bool,
    animated_textures: bool,
    entity_distance: u8,
    mesh_threads: u8,
}

const BALANCED: Profile = Profile {
    render_distance: 12,
    far_distance: 0,
    far_detail: FarDetail::High,
    max_fps: 120,
    inactivity_fps: InactivityFps::Unfocused,
    fancy_graphics: true,
    smooth_lighting: SmoothLighting::Maximum,
    clouds: Clouds::Fancy,
    particles: Particles::All,
    mipmap_levels: 4,
    entity_shadows: true,
    animated_textures: true,
    entity_distance: 0,
    mesh_threads: 0,
};

impl PerformancePreset {
    pub const ALL: [Self; 3] = [Self::MaxFps, Self::Balanced, Self::Quality];

    pub fn label(self) -> &'static str {
        match self {
            Self::MaxFps => "Max FPS",
            Self::Balanced => "Balanced",
            Self::Quality => "Quality",
        }
    }

    fn profile(self) -> Profile {
        let balanced = BALANCED;
        match self {
            Self::Balanced => balanced,
            Self::MaxFps => Profile {
                render_distance: 6,
                far_distance: 0,
                far_detail: FarDetail::Low,
                max_fps: UNLIMITED_FPS,
                fancy_graphics: false,
                smooth_lighting: SmoothLighting::Off,
                clouds: Clouds::Off,
                particles: Particles::Minimal,
                mipmap_levels: 0,
                entity_shadows: false,
                animated_textures: false,
                entity_distance: 48,
                mesh_threads: 2,
                ..balanced
            },
            Self::Quality => Profile {
                render_distance: 16,
                max_fps: 240,
                ..balanced
            },
        }
    }
}

pub const MAX_VANILLA_RENDER_DISTANCE: u8 = 32;

/// The 1.21.11 client's default brightness.
pub const MODERN_DEFAULT_GAMMA: f32 = 0.5;

#[derive(Debug, Clone, PartialEq)]
pub struct GameOptions {
    pub fov: f32,
    pub render_distance: u8,
    pub far_distance: u16,
    pub exact_distance: u8,
    pub far_detail: FarDetail,
    pub max_fps: u32,
    pub chunk_cache_mib: u32,
    pub vsync: bool,
    pub low_latency: bool,
    pub perf_record: bool,
    pub render_scale: u8,
    pub inactivity_fps: InactivityFps,
    pub gui_scale: u8,
    pub fullscreen: bool,
    pub fullscreen_mode: FullscreenMode,
    /// 1.21.11 "Fullscreen Resolution": a video mode as `WxH@Hz:bits`, `None` for
    /// "Current".
    pub fullscreen_resolution: Option<String>,
    pub gamma: f32,
    pub sensitivity: f32,
    pub invert_mouse: bool,
    pub resource_packs: Vec<String>,
    pub fancy_graphics: bool,
    pub smooth_lighting: SmoothLighting,
    pub view_bobbing: bool,
    pub clouds: Clouds,
    pub particles: Particles,
    pub mipmap_levels: u8,
    pub entity_shadows: bool,
    pub animated_textures: bool,
    pub entity_distance: u8,
    pub mesh_threads: u8,
    pub alternate_blocks: bool,
    pub lang: String,
    pub force_unicode_font: bool,
    pub record_packets: bool,
    pub own_name_tag: bool,
    pub hat_replaces_helmet: bool,
    pub chat_visibility: ChatVisibility,
    pub chat_colors: bool,
    pub chat_links: bool,
    pub chat_links_prompt: bool,
    pub chat_opacity: f32,
    pub chat_scale: f32,
    pub chat_width: f32,
    pub chat_height_focused: f32,
    pub chat_height_unfocused: f32,
    pub reduced_debug_info: bool,
    pub advanced_item_tooltips: bool,
    /// F3+P: the game pauses when its window loses focus.
    pub pause_on_lost_focus: bool,
    pub skin_parts: u8,
    pub keys: KeyBinds,
    pub last_server: String,
    /// Options only the 1.21.11 client has, under their vanilla keys.
    pub modern: crate::v774_settings::ModernOptions,
    /// The 1.21.11 client's `soundDevice`, empty for the system's default.
    pub sound_device: String,
    extra: Vec<(String, String)>,
}

impl Default for GameOptions {
    fn default() -> Self {
        Self {
            fov: 70.0,
            render_distance: 12,
            far_distance: 0,
            exact_distance: DEFAULT_EXACT_DISTANCE,
            far_detail: FarDetail::High,
            max_fps: 120,
            chunk_cache_mib: crate::chunk_ram::DEFAULT_CAP_MIB,
            vsync: true,
            low_latency: true,
            perf_record: false,
            render_scale: 100,
            inactivity_fps: InactivityFps::default(),
            gui_scale: 0,
            fullscreen: false,
            fullscreen_mode: FullscreenMode::Borderless,
            fullscreen_resolution: None,
            gamma: 0.0,
            sensitivity: 0.5,
            invert_mouse: false,
            resource_packs: Vec::new(),
            fancy_graphics: true,
            smooth_lighting: SmoothLighting::Maximum,
            view_bobbing: true,
            clouds: Clouds::Fancy,
            particles: Particles::All,
            mipmap_levels: 4,
            entity_shadows: true,
            animated_textures: true,
            entity_distance: 0,
            mesh_threads: 0,
            alternate_blocks: true,
            lang: "en_US".into(),
            force_unicode_font: false,
            record_packets: false,
            own_name_tag: true,
            hat_replaces_helmet: true,
            chat_visibility: ChatVisibility::Shown,
            chat_colors: true,
            chat_links: true,
            chat_links_prompt: true,
            chat_opacity: 1.0,
            chat_scale: 1.0,
            chat_width: 1.0,
            chat_height_focused: 1.0,
            chat_height_unfocused: 0.44366196,
            reduced_debug_info: false,
            advanced_item_tooltips: false,
            pause_on_lost_focus: true,
            skin_parts: 0x7f,
            keys: KeyBinds::default(),
            last_server: String::new(),
            modern: crate::v774_settings::ModernOptions::default(),
            sound_device: String::new(),
            extra: Vec::new(),
        }
    }
}

pub const FAR_DISTANCES: [u16; 9] = [0, 64, 128, 256, 512, 1024, 2048, 4096, 10_000];

pub const EXACT_DISTANCES: [u8; 7] = [8, 12, 16, 24, 32, 48, 64];
pub const DEFAULT_EXACT_DISTANCE: u8 = 16;

pub const ENTITY_DISTANCES: [u8; 4] = [0, 32, 48, 64];
pub const MESH_THREAD_CHOICES: [u8; 5] = [0, 1, 2, 3, 4];
pub const RENDER_SCALES: [u8; 6] = [50, 60, 70, 80, 90, 100];

fn clamp_render_scale(percent: u8) -> u8 {
    RENDER_SCALES
        .iter()
        .copied()
        .rev()
        .find(|step| *step <= percent)
        .unwrap_or(RENDER_SCALES[0])
}

fn clamp_entity_distance(blocks: u8) -> u8 {
    ENTITY_DISTANCES
        .iter()
        .copied()
        .rev()
        .find(|step| *step <= blocks)
        .unwrap_or(0)
}

fn next_choice(choices: &[u8], current: u8) -> u8 {
    choices
        .iter()
        .copied()
        .find(|step| *step > current)
        .unwrap_or(choices[0])
}

fn clamp_exact_distance(chunks: u8) -> u8 {
    EXACT_DISTANCES
        .iter()
        .copied()
        .rev()
        .find(|step| *step <= chunks)
        .unwrap_or(EXACT_DISTANCES[0])
}

fn clamp_far_distance(chunks: u16) -> u16 {
    FAR_DISTANCES
        .iter()
        .copied()
        .rev()
        .find(|step| *step <= chunks)
        .unwrap_or(0)
}

fn on_off(value: bool) -> &'static str {
    if value { "ON" } else { "OFF" }
}

fn parse_float(text: &str, slider: Slider) -> Option<f32> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| slider.snap(v))
}

fn parse_bool(text: &str) -> Option<bool> {
    match text.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn parse_lang(text: &str) -> Option<String> {
    let value = text.trim();
    if value.is_empty() || value.len() > 16 {
        return None;
    }
    if !value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some(value.to_string())
}

impl GameOptions {
    pub fn reset_graphics(&mut self) {
        let defaults = Self::default();
        self.render_distance = defaults.render_distance;
        self.far_distance = defaults.far_distance;
        self.exact_distance = defaults.exact_distance;
        self.far_detail = defaults.far_detail;
        self.max_fps = defaults.max_fps;
        self.chunk_cache_mib = defaults.chunk_cache_mib;
        self.vsync = defaults.vsync;
        self.low_latency = defaults.low_latency;
        self.render_scale = defaults.render_scale;
        self.inactivity_fps = defaults.inactivity_fps;
        self.fullscreen = defaults.fullscreen;
        self.fullscreen_mode = defaults.fullscreen_mode;
        self.fullscreen_resolution = defaults.fullscreen_resolution.clone();
        self.fancy_graphics = defaults.fancy_graphics;
        self.smooth_lighting = defaults.smooth_lighting;
        self.clouds = defaults.clouds;
        self.particles = defaults.particles;
        self.mipmap_levels = defaults.mipmap_levels;
        self.entity_shadows = defaults.entity_shadows;
        self.animated_textures = defaults.animated_textures;
        self.entity_distance = defaults.entity_distance;
        self.mesh_threads = defaults.mesh_threads;
    }

    fn profile(&self) -> Profile {
        Profile {
            render_distance: self.render_distance,
            far_distance: self.far_distance,
            far_detail: self.far_detail,
            max_fps: self.max_fps,
            inactivity_fps: self.inactivity_fps,
            fancy_graphics: self.fancy_graphics,
            smooth_lighting: self.smooth_lighting,
            clouds: self.clouds,
            particles: self.particles,
            mipmap_levels: self.mipmap_levels,
            entity_shadows: self.entity_shadows,
            animated_textures: self.animated_textures,
            entity_distance: self.entity_distance,
            mesh_threads: self.mesh_threads,
        }
    }

    pub fn apply_preset(&mut self, preset: PerformancePreset) {
        let profile = preset.profile();
        self.render_distance = profile.render_distance;
        self.far_distance = profile.far_distance;
        self.far_detail = profile.far_detail;
        self.max_fps = profile.max_fps;
        self.inactivity_fps = profile.inactivity_fps;
        self.fancy_graphics = profile.fancy_graphics;
        self.smooth_lighting = profile.smooth_lighting;
        self.clouds = profile.clouds;
        self.particles = profile.particles;
        self.mipmap_levels = profile.mipmap_levels;
        self.entity_shadows = profile.entity_shadows;
        self.animated_textures = profile.animated_textures;
        self.entity_distance = profile.entity_distance;
        self.mesh_threads = profile.mesh_threads;
    }

    pub fn performance_preset(&self) -> Option<PerformancePreset> {
        let profile = self.profile();
        PerformancePreset::ALL
            .into_iter()
            .find(|preset| preset.profile() == profile)
    }

    pub fn get(&self, slider: Slider) -> f32 {
        match slider {
            Slider::Fov => self.fov,
            Slider::RenderDistance => f32::from(self.render_distance),
            Slider::MaxFps => self.max_fps as f32,
            Slider::Gamma => self.gamma,
            Slider::Sensitivity => self.sensitivity,
            Slider::Mipmap => f32::from(self.mipmap_levels),
            Slider::ChatOpacity => self.chat_opacity,
            Slider::ChatScale => self.chat_scale,
            Slider::ChatWidth => self.chat_width,
            Slider::ChatHeightFocused => self.chat_height_focused,
            Slider::ChatHeightUnfocused => self.chat_height_unfocused,
        }
    }

    pub fn set(&mut self, slider: Slider, value: f32) {
        let value = slider.snap(value);
        match slider {
            Slider::Fov => self.fov = value,
            Slider::RenderDistance => self.render_distance = value as u8,
            Slider::MaxFps => self.max_fps = value as u32,
            Slider::Gamma => self.gamma = value,
            Slider::Sensitivity => self.sensitivity = value,
            Slider::Mipmap => self.mipmap_levels = value as u8,
            Slider::ChatOpacity => self.chat_opacity = value,
            Slider::ChatScale => self.chat_scale = value,
            Slider::ChatWidth => self.chat_width = value,
            Slider::ChatHeightFocused => self.chat_height_focused = value,
            Slider::ChatHeightUnfocused => self.chat_height_unfocused = value,
        }
    }

    pub fn label(&self, slider: Slider) -> String {
        let t = slider.normalize(self.get(slider));
        match slider {
            Slider::Fov if self.fov == 70.0 => "FOV: Normal".into(),
            Slider::Fov if self.fov == 110.0 => "FOV: Quake Pro".into(),
            Slider::Fov => format!("FOV: {}", self.fov as i32),
            Slider::RenderDistance => format!("Render Distance: {} chunks", self.render_distance),
            Slider::MaxFps if self.max_fps >= UNLIMITED_FPS => "Max Framerate: Unlimited".into(),
            Slider::MaxFps => format!("Max Framerate: {} fps", self.max_fps),
            Slider::Gamma if t == 0.0 => "Brightness: Moody".into(),
            Slider::Gamma if t == 1.0 => "Brightness: Bright".into(),
            Slider::Gamma => format!("Brightness: +{}%", (t * 100.0) as i32),
            Slider::Sensitivity if t == 0.0 => "Sensitivity: *yawn*".into(),
            Slider::Sensitivity if t == 1.0 => "Sensitivity: HYPERSPEED!!!".into(),
            Slider::Sensitivity => format!("Sensitivity: {}%", (t * 200.0) as i32),
            Slider::Mipmap if self.mipmap_levels == 0 => "Mipmap Levels: OFF".into(),
            Slider::Mipmap => format!("Mipmap Levels: {}", self.mipmap_levels),
            Slider::ChatOpacity => {
                format!("Opacity: {}%", (self.chat_opacity * 90.0 + 10.0) as i32)
            }
            Slider::ChatScale => format!("Scale: {}%", (self.chat_scale * 100.0) as i32),
            Slider::ChatWidth => {
                format!(
                    "Width: {}px",
                    (self.chat_width * 280.0 + 40.0).floor() as i32
                )
            }
            Slider::ChatHeightFocused => format!(
                "Focused Height: {}px",
                (self.chat_height_focused * 160.0 + 20.0).floor() as i32
            ),
            Slider::ChatHeightUnfocused => format!(
                "Unfocused Height: {}px",
                (self.chat_height_unfocused * 160.0 + 20.0).floor() as i32
            ),
        }
    }

    pub fn gui_scale_label(&self) -> String {
        let name = match self.gui_scale {
            1 => "Small",
            2 => "Normal",
            3 => "Large",
            _ => "Auto",
        };
        format!("GUI Scale: {name}")
    }

    pub fn vsync_label(&self) -> String {
        format!("Use VSync: {}", on_off(self.vsync))
    }

    pub fn perf_record_label(&self) -> String {
        format!("Record Performance: {}", on_off(self.perf_record))
    }

    pub fn render_scale_label(&self) -> String {
        format!("Render Scale: {}%", self.render_scale)
    }

    pub fn cycle_render_scale(&mut self) {
        self.render_scale = next_choice(&RENDER_SCALES, self.render_scale);
    }

    pub fn low_latency_label(&self) -> String {
        format!("Low Latency Mode: {}", on_off(self.low_latency))
    }

    pub fn inactivity_fps_label(&self) -> String {
        format!("Inactivity FPS: {}", self.inactivity_fps.label())
    }

    pub fn cycle_inactivity_fps(&mut self) {
        self.inactivity_fps = self.inactivity_fps.next();
    }

    pub fn fullscreen_label(&self) -> String {
        format!("Fullscreen: {}", on_off(self.fullscreen))
    }

    pub fn invert_label(&self) -> String {
        format!("Invert Mouse: {}", on_off(self.invert_mouse))
    }

    pub fn cycle_gui_scale(&mut self) {
        self.gui_scale = (self.gui_scale + 1) % GUI_SCALES;
    }

    pub fn graphics_label(&self) -> String {
        format!(
            "Graphics: {}",
            if self.fancy_graphics { "Fancy" } else { "Fast" }
        )
    }

    pub fn cycle_graphics(&mut self) {
        self.fancy_graphics = !self.fancy_graphics;
    }

    pub fn smooth_lighting_label(&self) -> String {
        format!("Smooth Lighting: {}", self.smooth_lighting.label())
    }

    pub fn cycle_smooth_lighting(&mut self) {
        self.smooth_lighting = self.smooth_lighting.next();
    }

    pub fn view_bobbing_label(&self) -> String {
        format!("View Bobbing: {}", on_off(self.view_bobbing))
    }

    pub fn toggle_view_bobbing(&mut self) {
        self.view_bobbing = !self.view_bobbing;
    }

    pub fn clouds_label(&self) -> String {
        format!("Clouds: {}", self.clouds.label())
    }

    pub fn fullscreen_mode_label(&self) -> String {
        format!("Fullscreen Mode: {}", self.fullscreen_mode.label())
    }

    pub fn cycle_fullscreen_mode(&mut self) {
        self.fullscreen_mode = self.fullscreen_mode.next();
    }

    pub fn far_distance_label(&self) -> String {
        match self.far_distance {
            0 => "Far Terrain: Off".into(),
            chunks => format!("Far Terrain: {chunks} chunks"),
        }
    }

    pub fn cycle_far_distance(&mut self) {
        self.far_distance = FAR_DISTANCES
            .iter()
            .copied()
            .find(|steps| *steps > self.far_distance)
            .unwrap_or(FAR_DISTANCES[0]);
    }

    pub fn far_chunks(&self) -> Option<u32> {
        (self.far_distance > 0).then_some(u32::from(self.far_distance))
    }

    pub fn exact_distance_label(&self) -> String {
        format!("Exact Chunks: {}", self.exact_distance)
    }

    pub fn cycle_exact_distance(&mut self) {
        self.exact_distance = EXACT_DISTANCES
            .iter()
            .copied()
            .find(|steps| *steps > self.exact_distance)
            .unwrap_or(EXACT_DISTANCES[0]);
    }

    pub fn far_detail_label(&self) -> String {
        match self.far_detail {
            FarDetail::Low => "Far Detail: Low".into(),
            FarDetail::High => "Far Detail: High".into(),
        }
    }

    pub fn cycle_far_detail(&mut self) {
        self.far_detail = match self.far_detail {
            FarDetail::Low => FarDetail::High,
            FarDetail::High => FarDetail::Low,
        };
    }

    pub fn singleplayer_view(&self) -> u8 {
        if self.far_distance > 0 {
            self.exact_distance
        } else {
            self.render_distance
        }
    }

    pub fn cycle_clouds(&mut self) {
        self.clouds = self.clouds.next();
    }

    pub fn particles_label(&self) -> String {
        format!("Particles: {}", self.particles.label())
    }

    pub fn cycle_particles(&mut self) {
        self.particles = self.particles.next();
    }

    pub fn entity_shadows_label(&self) -> String {
        format!("Entity Shadows: {}", on_off(self.entity_shadows))
    }

    pub fn toggle_entity_shadows(&mut self) {
        self.entity_shadows = !self.entity_shadows;
    }

    pub fn entity_distance_label(&self) -> String {
        match self.entity_distance {
            0 => "Entity Distance: Unlimited".into(),
            blocks => format!("Entity Distance: {blocks} blocks"),
        }
    }

    pub fn cycle_entity_distance(&mut self) {
        self.entity_distance = next_choice(&ENTITY_DISTANCES, self.entity_distance);
    }

    pub fn entity_distance_blocks(&self) -> Option<f32> {
        (self.entity_distance > 0).then(|| f32::from(self.entity_distance))
    }

    pub fn mesh_threads_label(&self) -> String {
        match self.mesh_threads {
            0 => "Chunk Builder Threads: Auto".into(),
            count => format!("Chunk Builder Threads: {count}"),
        }
    }

    pub fn cycle_mesh_threads(&mut self) {
        self.mesh_threads = next_choice(&MESH_THREAD_CHOICES, self.mesh_threads);
    }

    pub fn alternate_blocks_label(&self) -> String {
        format!("Alternate Blocks: {}", on_off(self.alternate_blocks))
    }

    pub fn toggle_alternate_blocks(&mut self) {
        self.alternate_blocks = !self.alternate_blocks;
    }

    pub fn force_unicode_font_label(&self) -> String {
        format!("Force Unicode Font: {}", on_off(self.force_unicode_font))
    }

    pub fn toggle_force_unicode_font(&mut self) {
        self.force_unicode_font = !self.force_unicode_font;
    }

    pub fn chat_visibility_label(&self) -> String {
        format!("Chat: {}", self.chat_visibility.label())
    }

    pub fn cycle_chat_visibility(&mut self) {
        self.chat_visibility = self.chat_visibility.next();
    }

    pub fn chat_colors_label(&self) -> String {
        format!("Colors: {}", on_off(self.chat_colors))
    }

    pub fn toggle_chat_colors(&mut self) {
        self.chat_colors = !self.chat_colors;
    }

    pub fn chat_links_label(&self) -> String {
        format!("Web Links: {}", on_off(self.chat_links))
    }

    pub fn toggle_chat_links(&mut self) {
        self.chat_links = !self.chat_links;
    }

    pub fn chat_links_prompt_label(&self) -> String {
        format!("Prompt on Links: {}", on_off(self.chat_links_prompt))
    }

    pub fn toggle_chat_links_prompt(&mut self) {
        self.chat_links_prompt = !self.chat_links_prompt;
    }

    pub fn reduced_debug_info_label(&self) -> String {
        format!("Reduced Debug Info: {}", on_off(self.reduced_debug_info))
    }

    pub fn toggle_reduced_debug_info(&mut self) {
        self.reduced_debug_info = !self.reduced_debug_info;
    }

    pub fn skin_part_enabled(&self, part: SkinPart) -> bool {
        self.skin_parts & part.bit() != 0
    }

    pub fn skin_part_label(&self, part: SkinPart) -> String {
        format!("{}: {}", part.name(), on_off(self.skin_part_enabled(part)))
    }

    pub fn set_skin_part(&mut self, part: SkinPart, on: bool) {
        if on {
            self.skin_parts |= part.bit();
        } else {
            self.skin_parts &= !part.bit();
        }
    }

    pub fn toggle_skin_part(&mut self, part: SkinPart) {
        self.skin_parts ^= part.bit();
    }

    pub fn skin_parts_byte(&self) -> u8 {
        self.skin_parts
    }

    pub fn chat_mode(&self) -> u8 {
        self.chat_visibility as u8
    }

    pub fn locale(&self) -> &str {
        &self.lang
    }

    pub fn fps_limit(&self) -> Option<u32> {
        (self.max_fps < UNLIMITED_FPS).then_some(self.max_fps)
    }

    pub fn fov_radians(&self) -> f32 {
        self.fov.to_radians()
    }

    pub fn mouse_delta(&self, (x, y): (f64, f64)) -> (f64, f64) {
        if self.invert_mouse { (x, y) } else { (x, -y) }
    }

    pub fn parse(text: &str) -> Self {
        let mut options = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            if !options.apply(key, value) && options.extra.len() < MAX_EXTRA_LINES {
                options.extra.push((key.to_string(), value.to_string()));
            }
        }
        options
    }

    /// Applies `key:value` lines of an options.txt on top of these options (the screenshot
    /// harness uses it for a scenario's options). Unknown keys are ignored.
    pub fn apply_lines(&mut self, text: &str) {
        for line in text.lines() {
            if let Some((key, value)) = line.split_once(':') {
                self.apply(key, value);
            }
        }
    }

    fn apply(&mut self, key: &str, value: &str) -> bool {
        match key {
            "fov" => {
                if let Some(v) = parse_float(value, Slider::Fov) {
                    self.fov = v;
                }
            }
            "renderDistance" => {
                if let Some(v) = parse_float(value, Slider::RenderDistance) {
                    self.render_distance = v as u8;
                }
            }
            "makoFarDistance" => {
                if let Some(v) = value.trim().parse::<u16>().ok().map(clamp_far_distance) {
                    self.far_distance = v;
                }
            }
            "makoExactDistance" => {
                if let Ok(v) = value.trim().parse::<u8>() {
                    self.exact_distance = clamp_exact_distance(v);
                }
            }
            "makoFarDetail" => match value.trim() {
                "low" => self.far_detail = FarDetail::Low,
                "high" => self.far_detail = FarDetail::High,
                _ => {}
            },
            "makoChunkCacheMiB" => {
                if let Ok(v) = value.trim().parse::<u32>() {
                    self.chunk_cache_mib = v.min(crate::chunk_ram::MAX_CAP_MIB);
                }
            }
            "maxFps" => {
                if let Some(v) = parse_float(value, Slider::MaxFps) {
                    self.max_fps = v as u32;
                }
            }
            "gamma" => {
                if let Some(v) = parse_float(value, Slider::Gamma) {
                    self.gamma = v;
                }
            }
            "mouseSensitivity" => {
                if let Some(v) = parse_float(value, Slider::Sensitivity) {
                    self.sensitivity = v;
                }
            }
            // Written with quotes (`1.21.11-audio-device`).
            "soundDevice" => self.sound_device = value.trim().trim_matches('"').to_string(),
            "guiScale" => {
                if let Some(v) = value.trim().parse::<u8>().ok().filter(|v| *v < GUI_SCALES) {
                    self.gui_scale = v;
                }
            }
            "enableVsync" => {
                if let Some(v) = parse_bool(value) {
                    self.vsync = v;
                }
            }
            "makoPerfRecord" => {
                if let Some(v) = parse_bool(value) {
                    self.perf_record = v;
                }
            }
            "makoRenderScale" => {
                if let Ok(v) = value.trim().parse::<u8>() {
                    self.render_scale = clamp_render_scale(v);
                }
            }
            "makoLowLatency" => {
                if let Some(v) = parse_bool(value) {
                    self.low_latency = v;
                }
            }
            "fullscreen" => {
                if let Some(v) = parse_bool(value) {
                    self.fullscreen = v;
                }
            }
            "fullscreenResolution" => {
                let value = value.trim();
                self.fullscreen_resolution = (!value.is_empty()).then(|| value.to_string());
            }
            "resourcePacks" => {
                if let Ok(names) = serde_json::from_str::<Vec<String>>(value) {
                    self.resource_packs = names;
                }
            }
            "invertYMouse" => {
                if let Some(v) = parse_bool(value) {
                    self.invert_mouse = v;
                }
            }
            "fancyGraphics" => {
                if let Some(v) = parse_bool(value) {
                    self.fancy_graphics = v;
                }
            }
            "ao" => {
                // 1.21.11 writes the option as a boolean.
                let parsed = match value.trim() {
                    "true" => Some(SmoothLighting::Maximum),
                    "false" => Some(SmoothLighting::Off),
                    other => other.parse::<u8>().ok().and_then(SmoothLighting::from_u8),
                };
                if let Some(v) = parsed {
                    self.smooth_lighting = v;
                }
            }
            "bobView" => {
                if let Some(v) = parse_bool(value) {
                    self.view_bobbing = v;
                }
            }
            "makoInactivityFps" => {
                if let Some(v) = InactivityFps::parse(value.trim()) {
                    self.inactivity_fps = v;
                }
            }
            "fullscreenMode" => {
                if let Some(v) = FullscreenMode::from_str(value.trim()) {
                    self.fullscreen_mode = v;
                }
            }
            "renderClouds" => {
                if let Some(v) = Clouds::from_str(value.trim()) {
                    self.clouds = v;
                }
            }
            "particles" => {
                if let Some(v) = value.trim().parse::<u8>().ok().and_then(Particles::from_u8) {
                    self.particles = v;
                }
            }
            "mipmapLevels" => {
                if let Some(v) = parse_float(value, Slider::Mipmap) {
                    self.mipmap_levels = v as u8;
                }
            }
            "entityShadows" => {
                if let Some(v) = parse_bool(value) {
                    self.entity_shadows = v;
                }
            }
            "makoAnimatedTextures" => {
                if let Some(v) = parse_bool(value) {
                    self.animated_textures = v;
                }
            }
            "makoEntityDistance" => {
                if let Ok(v) = value.trim().parse::<u8>() {
                    self.entity_distance = clamp_entity_distance(v);
                }
            }
            "makoMeshThreads" => {
                if let Ok(v) = value.trim().parse::<u8>() {
                    self.mesh_threads = v.min(MESH_THREAD_CHOICES[MESH_THREAD_CHOICES.len() - 1]);
                }
            }
            "allowBlockAlternatives" => {
                if let Some(v) = parse_bool(value) {
                    self.alternate_blocks = v;
                }
            }
            "lastServer" => self.last_server = value.chars().take(128).collect(),
            "lang" => {
                if let Some(v) = parse_lang(value) {
                    self.lang = v;
                }
            }
            "forceUnicodeFont" => {
                if let Some(v) = parse_bool(value) {
                    self.force_unicode_font = v;
                }
            }
            "makoRecordPackets" => {
                if let Some(v) = parse_bool(value) {
                    self.record_packets = v;
                }
            }
            "makoOwnNameTag" => {
                if let Some(v) = parse_bool(value) {
                    self.own_name_tag = v;
                }
            }
            "makoHatOverHelmet" => {
                if let Some(v) = parse_bool(value) {
                    self.hat_replaces_helmet = v;
                }
            }
            "chatVisibility" => {
                if let Some(v) = value
                    .trim()
                    .parse::<u8>()
                    .ok()
                    .and_then(ChatVisibility::from_u8)
                {
                    self.chat_visibility = v;
                }
            }
            "chatColors" => {
                if let Some(v) = parse_bool(value) {
                    self.chat_colors = v;
                }
            }
            "chatLinks" => {
                if let Some(v) = parse_bool(value) {
                    self.chat_links = v;
                }
            }
            "chatLinksPrompt" => {
                if let Some(v) = parse_bool(value) {
                    self.chat_links_prompt = v;
                }
            }
            "chatOpacity" => {
                if let Some(v) = parse_float(value, Slider::ChatOpacity) {
                    self.chat_opacity = v;
                }
            }
            "chatScale" => {
                if let Some(v) = parse_float(value, Slider::ChatScale) {
                    self.chat_scale = v;
                }
            }
            "chatWidth" => {
                if let Some(v) = parse_float(value, Slider::ChatWidth) {
                    self.chat_width = v;
                }
            }
            "chatHeightFocused" => {
                if let Some(v) = parse_float(value, Slider::ChatHeightFocused) {
                    self.chat_height_focused = v;
                }
            }
            "chatHeightUnfocused" => {
                if let Some(v) = parse_float(value, Slider::ChatHeightUnfocused) {
                    self.chat_height_unfocused = v;
                }
            }
            "reducedDebugInfo" => {
                if let Some(v) = parse_bool(value) {
                    self.reduced_debug_info = v;
                }
            }
            "pauseOnLostFocus" => {
                if let Some(v) = parse_bool(value) {
                    self.pause_on_lost_focus = v;
                }
            }
            "advancedItemTooltips" => {
                if let Some(v) = parse_bool(value) {
                    self.advanced_item_tooltips = v;
                }
            }
            _ => {
                if self.modern.apply(key, value) {
                    return true;
                }
                if let Some(part) = SkinPart::ALL.iter().copied().find(|p| p.key() == key) {
                    if let Some(on) = parse_bool(value) {
                        self.set_skin_part(part, on);
                    }
                    return true;
                }
                let Some(id) = key.strip_prefix(KEY_PREFIX) else {
                    return false;
                };
                let Some(action) = Action::ALL.iter().find(|a| a.id() == id) else {
                    return false;
                };
                if let Some(bind) = crate::v774_settings::parse_bind(value) {
                    let _ = self.keys.set(*action, bind);
                }
            }
        }
        true
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let mut line = |key: &str, value: String| {
            out.push_str(key);
            out.push(':');
            out.push_str(&value);
            out.push('\n');
        };
        line("fov", format!("{}", self.fov));
        line("renderDistance", self.render_distance.to_string());
        line("makoFarDistance", self.far_distance.to_string());
        line("makoExactDistance", self.exact_distance.to_string());
        let detail = match self.far_detail {
            FarDetail::Low => "low",
            FarDetail::High => "high",
        };
        line("makoFarDetail", detail.to_string());
        line("maxFps", self.max_fps.to_string());
        line("makoChunkCacheMiB", self.chunk_cache_mib.to_string());
        line("enableVsync", self.vsync.to_string());
        line("makoLowLatency", self.low_latency.to_string());
        line("makoRenderScale", self.render_scale.to_string());
        line("makoPerfRecord", self.perf_record.to_string());
        line(
            "makoInactivityFps",
            self.inactivity_fps.as_str().to_string(),
        );
        line("guiScale", self.gui_scale.to_string());
        if !self.sound_device.is_empty() {
            line("soundDevice", format!("\"{}\"", self.sound_device));
        }
        line("fullscreen", self.fullscreen.to_string());
        line("fullscreenMode", self.fullscreen_mode.as_str().to_string());
        if let Some(mode) = &self.fullscreen_resolution {
            line("fullscreenResolution", mode.clone());
        }
        line("gamma", format!("{}", self.gamma));
        line("mouseSensitivity", format!("{}", self.sensitivity));
        line("invertYMouse", self.invert_mouse.to_string());
        if let Ok(packs) = serde_json::to_string(&self.resource_packs) {
            line("resourcePacks", packs);
        }
        line("fancyGraphics", self.fancy_graphics.to_string());
        line("ao", (self.smooth_lighting as u8).to_string());
        line("bobView", self.view_bobbing.to_string());
        line("renderClouds", self.clouds.as_str().to_string());
        line("particles", (self.particles as u8).to_string());
        line("mipmapLevels", self.mipmap_levels.to_string());
        line("entityShadows", self.entity_shadows.to_string());
        line("makoAnimatedTextures", self.animated_textures.to_string());
        line("makoEntityDistance", self.entity_distance.to_string());
        line("makoMeshThreads", self.mesh_threads.to_string());
        line("allowBlockAlternatives", self.alternate_blocks.to_string());
        line("lastServer", self.last_server.clone());
        line("lang", self.lang.clone());
        line("forceUnicodeFont", self.force_unicode_font.to_string());
        line("makoRecordPackets", self.record_packets.to_string());
        line("makoOwnNameTag", self.own_name_tag.to_string());
        line("makoHatOverHelmet", self.hat_replaces_helmet.to_string());
        line("chatVisibility", (self.chat_visibility as u8).to_string());
        line("chatColors", self.chat_colors.to_string());
        line("chatLinks", self.chat_links.to_string());
        line("chatLinksPrompt", self.chat_links_prompt.to_string());
        line("chatOpacity", format!("{}", self.chat_opacity));
        line("chatScale", format!("{}", self.chat_scale));
        line("chatWidth", format!("{}", self.chat_width));
        line("chatHeightFocused", format!("{}", self.chat_height_focused));
        line(
            "chatHeightUnfocused",
            format!("{}", self.chat_height_unfocused),
        );
        line("reducedDebugInfo", self.reduced_debug_info.to_string());
        line("pauseOnLostFocus", self.pause_on_lost_focus.to_string());
        line(
            "advancedItemTooltips",
            self.advanced_item_tooltips.to_string(),
        );
        for part in SkinPart::ALL {
            line(part.key(), self.skin_part_enabled(part).to_string());
        }
        for action in Action::ALL {
            line(
                &format!("{KEY_PREFIX}{}", action.id()),
                self.keys.get(action).code().to_string(),
            );
        }
        self.modern.write(&mut line);
        for (key, value) in &self.extra {
            line(key, value.clone());
        }
        out
    }

    pub fn load(path: Option<&Path>) -> Self {
        let Some(path) = path else {
            return Self::default();
        };
        match std::fs::metadata(path) {
            Ok(meta) if meta.len() > MAX_FILE_BYTES => {
                log::warn!("{} is too large; using default options", path.display());
                Self::default()
            }
            Ok(_) => match std::fs::read(path) {
                Ok(bytes) => Self::parse(&String::from_utf8_lossy(&bytes)),
                Err(error) => {
                    log::warn!("cannot read {}: {error}", path.display());
                    Self::default()
                }
            },
            Err(_) => Self::default(),
        }
    }

    /// Like [`Self::load`] for the 1.21.11 client, whose default brightness is 50 % (the real
    /// client's `options.txt` starts at `gamma:0.5`; 1.8.9's is 0): a file that has no `gamma`
    /// line, or no file, gets 0.5. A saved value is kept.
    pub fn load_modern(path: Option<&Path>) -> Self {
        let mut options = Self::load(path);
        let has_gamma = path
            .and_then(|p| std::fs::read_to_string(p).ok())
            .is_some_and(|text| text.lines().any(|l| l.starts_with("gamma:")));
        if !has_gamma {
            options.gamma = MODERN_DEFAULT_GAMMA;
        }
        options
    }

    pub fn save(&self, path: Option<&Path>) -> std::io::Result<()> {
        let Some(path) = path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("txt.tmp");
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(self.to_text().as_bytes())?;
        file.sync_all()?;
        std::fs::rename(temp, path)
    }
}

#[cfg(test)]
mod tests {
    use winit::keyboard::KeyCode;

    use super::*;

    /// The lines the real client writes (`1.21.11-audio-device`): the name in quotes.
    #[test]
    fn the_sound_device_is_read_and_written_like_the_real_client() {
        let mut options = GameOptions::default();
        assert!(!options.to_text().contains("soundDevice"));
        options.apply_lines("soundDevice:\"No Output\"");
        assert_eq!(options.sound_device, "No Output");
        assert!(options.to_text().contains("soundDevice:\"No Output\"\n"));
        options.apply_lines("soundDevice:\"\"");
        assert_eq!(options.sound_device, "");
    }
    use crate::keybinds::Bind;

    #[test]
    fn safe_mode_restores_default_graphics_and_keeps_the_rest() {
        let defaults = GameOptions::default();
        let mut options = GameOptions {
            render_distance: 24,
            max_fps: UNLIMITED_FPS,
            vsync: !defaults.vsync,
            low_latency: !defaults.low_latency,
            inactivity_fps: InactivityFps::Off,
            fullscreen: !defaults.fullscreen,
            fancy_graphics: !defaults.fancy_graphics,
            clouds: Clouds::Off,
            mipmap_levels: 4,
            entity_shadows: !defaults.entity_shadows,
            fov: 95.0,
            sensitivity: 0.75,
            invert_mouse: true,
            ..GameOptions::default()
        };
        options
            .keys
            .set(Action::Jump, Bind::Key(KeyCode::KeyX))
            .unwrap();
        options.reset_graphics();
        let expected = GameOptions {
            fov: 95.0,
            sensitivity: 0.75,
            invert_mouse: true,
            keys: options.keys.clone(),
            ..GameOptions::default()
        };
        assert_eq!(options, expected);
        assert_eq!(options.keys.get(Action::Jump), Bind::Key(KeyCode::KeyX));
    }

    #[test]
    fn options_round_trip_through_the_file() {
        let dir = std::env::temp_dir().join(format!("mako-options-{}", std::process::id()));
        let path = dir.join("options.txt");
        let mut options = GameOptions {
            fov: 95.0,
            render_distance: 6,
            max_fps: UNLIMITED_FPS,
            vsync: false,
            low_latency: false,
            inactivity_fps: InactivityFps::Minimized,
            gui_scale: 2,
            fullscreen: true,
            fullscreen_resolution: Some("1920x1080@60:24".to_string()),
            fancy_graphics: false,
            clouds: Clouds::Off,
            gamma: 0.25,
            sensitivity: 0.75,
            invert_mouse: true,
            ..GameOptions::default()
        };
        options
            .keys
            .set(Action::Jump, Bind::Key(KeyCode::KeyX))
            .unwrap();
        options.keys.set(Action::Attack, Bind::Mouse(4)).unwrap();
        options.save(Some(&path)).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("fov:95\n"));
        assert!(text.contains("makoInactivityFps:minimized\n"));
        assert!(text.contains("fancyGraphics:false\n"));
        assert!(text.contains("renderClouds:false\n"));
        assert!(text.contains("key_key.jump:45\n"));
        assert!(text.contains("key_key.attack:-96\n"));
        assert!(text.contains("key_key.hotbar.9:10\n"));
        assert_eq!(GameOptions::load(Some(&path)), options);
        assert_eq!(GameOptions::load(None), GameOptions::default());
        assert_eq!(GameOptions::load_modern(None).gamma, MODERN_DEFAULT_GAMMA);
        let saved = std::env::temp_dir().join(format!("mako-gamma-{}.txt", std::process::id()));
        std::fs::write(&saved, "gamma:0.0\n").unwrap();
        assert_eq!(GameOptions::load_modern(Some(&saved)).gamma, 0.0);
        std::fs::write(&saved, "fov:70\n").unwrap();
        assert_eq!(GameOptions::load_modern(Some(&saved)).gamma, 0.5);
        let _ = std::fs::remove_file(&saved);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn graphics_and_cloud_labels_follow_the_options() {
        let mut options = GameOptions::default();
        assert_eq!(options.graphics_label(), "Graphics: Fancy");
        assert_eq!(options.clouds_label(), "Clouds: Fancy");
        options.fancy_graphics = false;
        options.clouds = Clouds::Off;
        assert_eq!(options.graphics_label(), "Graphics: Fast");
        assert_eq!(options.clouds_label(), "Clouds: OFF");
        let bad = GameOptions::parse("fancyGraphics:2\nrenderClouds:maybe\n");
        assert!(bad.fancy_graphics && bad.clouds == Clouds::Fancy);
    }

    #[test]
    fn last_server_round_trips() {
        let options = GameOptions {
            last_server: "play.example.com:25566".into(),
            ..GameOptions::default()
        };
        let text = options.to_text();
        assert!(text.contains("lastServer:play.example.com:25566\n"));
        assert_eq!(GameOptions::parse(&text).last_server, options.last_server);
        assert_eq!(GameOptions::parse("fov:80\n").last_server, "");
    }

    #[test]
    fn unknown_lines_are_kept() {
        let options = GameOptions::parse("unknownOption:abc\nfov:80\nkey_key.unknown:5\n");
        let text = options.to_text();
        assert!(text.contains("unknownOption:abc\n"));
        assert!(text.contains("key_key.unknown:5\n"));
        assert_eq!(GameOptions::parse(&text), options);
    }

    #[test]
    fn corrupt_values_fall_back_to_defaults_or_clamp() {
        let text = "fov:NaN\nrenderDistance:-4\nmaxFps:9999\nenableVsync:maybe\nguiScale:7\n\
                    gamma:inf\nmouseSensitivity:3\ninvertYMouse:\nkey_key.jump:54\n\
                    key_key.drop:abc\nkey_key.chat:-500\n\u{0}\u{1}garbage\n:::\nfullscreen:true\nmakoInactivityFps:afk";
        let options = GameOptions::parse(text);
        let defaults = GameOptions::default();
        assert_eq!(options.fov, defaults.fov);
        assert_eq!(options.render_distance, 2);
        assert_eq!(options.max_fps, UNLIMITED_FPS);
        assert_eq!(options.vsync, defaults.vsync);
        assert!(options.low_latency);
        assert_eq!(options.inactivity_fps, defaults.inactivity_fps);
        assert_eq!(options.gui_scale, 0);
        assert_eq!(options.gamma, 0.0);
        assert_eq!(options.sensitivity, 1.0);
        assert!(!options.invert_mouse);
        assert!(options.fullscreen);
        assert!(options.fancy_graphics && options.clouds == Clouds::Fancy);
        assert_eq!(options.keys, KeyBinds::default());
        let binary = String::from_utf8_lossy(&[0xff, 0xfe, b':', 0x80, b'\n']).into_owned();
        assert_eq!(
            GameOptions::parse(&binary).keys,
            GameOptions::default().keys
        );
    }

    #[test]
    fn too_large_or_missing_files_give_defaults() {
        let dir = std::env::temp_dir().join(format!("mako-options-big-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("options.txt");
        assert_eq!(GameOptions::load(Some(&path)), GameOptions::default());
        std::fs::write(&path, "fov:90\n".repeat(200_000)).unwrap();
        assert_eq!(GameOptions::load(Some(&path)), GameOptions::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn options_file_fov_stays_between_30_and_110() {
        assert_eq!(GameOptions::parse("fov:150\n").fov, 110.0);
        assert_eq!(GameOptions::parse("fov:5\n").fov, 30.0);
        for text in ["fov:150\n", "fov:5\n", "fov:90\n"] {
            let saved = GameOptions::parse(text).to_text();
            let value: f32 = saved
                .lines()
                .find_map(|l| l.strip_prefix("fov:"))
                .unwrap()
                .parse()
                .unwrap();
            assert!((30.0..=110.0).contains(&value), "{value}");
        }
    }

    #[test]
    fn fov_slider_maps_like_vanilla() {
        let mut options = GameOptions::default();
        assert_eq!(options.label(Slider::Fov), "FOV: Normal");
        assert_eq!(Slider::Fov.normalize(70.0), 0.5);
        options.set(Slider::Fov, Slider::Fov.denormalize(1.0));
        assert_eq!(options.fov, 110.0);
        assert_eq!(options.label(Slider::Fov), "FOV: Quake Pro");
        options.set(Slider::Fov, Slider::Fov.denormalize(0.0));
        assert_eq!(options.label(Slider::Fov), "FOV: 30");
        assert_eq!(Slider::Fov.denormalize(0.3), 54.0);
        assert_eq!(Slider::Fov.denormalize(0.306), 54.0);
        assert_eq!(Slider::Fov.denormalize(0.307), 55.0);
        assert_eq!(Slider::Fov.denormalize(-2.0), 30.0);
    }

    #[test]
    fn sensitivity_maps_like_vanilla() {
        let mut options = GameOptions::default();
        assert_eq!(options.label(Slider::Sensitivity), "Sensitivity: 100%");
        options.set(Slider::Sensitivity, 0.0);
        assert_eq!(options.label(Slider::Sensitivity), "Sensitivity: *yawn*");
        options.set(Slider::Sensitivity, 1.0);
        assert_eq!(
            options.label(Slider::Sensitivity),
            "Sensitivity: HYPERSPEED!!!"
        );
        options.set(Slider::Sensitivity, 0.333);
        assert_eq!(options.label(Slider::Sensitivity), "Sensitivity: 66%");
        let mut player = mako_physics::Player::new(0.0, 64.0, 0.0, 0.0, 0.0);
        player.sensitivity = 0.5;
        player.turn(10.0, 0.0);
        assert_eq!(player.yaw, 1.5);
        player.sensitivity = 0.0;
        player.turn(10.0, 0.0);
        assert!((player.yaw - 1.5 - 0.096).abs() < 1e-5);
    }

    #[test]
    fn invert_mouse_flips_only_the_vertical_axis() {
        let mut options = GameOptions::default();
        assert_eq!(options.mouse_delta((3.0, 4.0)), (3.0, -4.0));
        options.invert_mouse = true;
        assert_eq!(options.mouse_delta((3.0, 4.0)), (3.0, 4.0));
    }

    #[test]
    fn max_fps_maps_like_vanilla() {
        let mut options = GameOptions::default();
        assert_eq!(options.label(Slider::MaxFps), "Max Framerate: 120 fps");
        assert_eq!(options.fps_limit(), Some(120));
        options.set(Slider::MaxFps, Slider::MaxFps.denormalize(1.0));
        assert_eq!(options.label(Slider::MaxFps), "Max Framerate: Unlimited");
        assert_eq!(options.fps_limit(), None);
        options.set(Slider::MaxFps, Slider::MaxFps.denormalize(0.0));
        assert_eq!(options.fps_limit(), Some(10));
        assert_eq!(Slider::MaxFps.denormalize(0.5), 140.0);
        assert_eq!(Slider::MaxFps.denormalize(0.51), 140.0);
        options.set(Slider::MaxFps, 133.0);
        assert_eq!(options.max_fps, 130);
    }

    #[test]
    fn far_distance_is_off_by_default_cycles_and_survives_a_save() {
        let mut options = GameOptions::default();
        assert_eq!(options.far_chunks(), None);
        assert_eq!(options.far_distance_label(), "Far Terrain: Off");
        options.cycle_far_distance();
        assert_eq!(options.far_distance_label(), "Far Terrain: 64 chunks");
        for _ in 0..7 {
            options.cycle_far_distance();
        }
        assert_eq!(options.far_chunks(), Some(10_000));
        let saved = GameOptions::parse(&options.to_text());
        assert_eq!(saved.far_distance, 10_000);
        options.cycle_far_distance();
        assert_eq!(options.far_chunks(), None);
        assert_eq!(GameOptions::parse("makoFarDistance:500").far_distance, 256);
        assert_eq!(
            GameOptions::parse("makoFarDistance:60000").far_distance,
            10_000
        );
        assert_eq!(GameOptions::parse("makoFarDistance:oops").far_distance, 0);
    }

    #[test]
    fn far_detail_cycles_and_survives_a_save() {
        let mut options = GameOptions::default();
        assert_eq!(options.far_detail_label(), "Far Detail: High");
        options.cycle_far_detail();
        assert_eq!(options.far_detail, FarDetail::Low);
        assert_eq!(
            GameOptions::parse(&options.to_text()).far_detail,
            FarDetail::Low
        );
        options.cycle_far_detail();
        assert_eq!(options.far_detail, FarDetail::High);
        assert_eq!(
            GameOptions::parse("makoFarDetail:oops").far_detail,
            FarDetail::High
        );
    }

    #[test]
    fn exact_distance_sets_the_singleplayer_view_only_with_far_terrain() {
        let mut options = GameOptions {
            render_distance: 10,
            ..GameOptions::default()
        };
        assert_eq!(options.exact_distance, DEFAULT_EXACT_DISTANCE);
        assert_eq!(options.singleplayer_view(), 10);
        options.far_distance = 1024;
        assert_eq!(options.singleplayer_view(), DEFAULT_EXACT_DISTANCE);
        options.exact_distance = 64;
        options.cycle_exact_distance();
        assert_eq!(options.exact_distance, 8);
        assert_eq!(options.exact_distance_label(), "Exact Chunks: 8");
        options.cycle_exact_distance();
        assert_eq!(GameOptions::parse(&options.to_text()).exact_distance, 12);
        assert_eq!(
            GameOptions::parse("makoExactDistance:20").exact_distance,
            16
        );
        assert_eq!(GameOptions::parse("makoExactDistance:3").exact_distance, 8);
        assert_eq!(
            GameOptions::parse("makoExactDistance:200").exact_distance,
            64
        );
        assert_eq!(
            GameOptions::parse("makoExactDistance:x").exact_distance,
            DEFAULT_EXACT_DISTANCE
        );
    }

    #[test]
    fn render_distance_gamma_and_toggles_label_like_vanilla() {
        let mut options = GameOptions::default();
        assert_eq!(
            options.label(Slider::RenderDistance),
            "Render Distance: 12 chunks"
        );
        assert_eq!(Slider::RenderDistance.normalize(12.0), 10.0 / 30.0);
        options.set(
            Slider::RenderDistance,
            Slider::RenderDistance.denormalize(1.0),
        );
        assert_eq!(options.render_distance, 32);
        options.set(Slider::RenderDistance, 32.0);
        assert_eq!(
            options.label(Slider::RenderDistance),
            "Render Distance: 32 chunks"
        );
        options.set(
            Slider::RenderDistance,
            Slider::RenderDistance.denormalize(0.0),
        );
        assert_eq!(options.render_distance, 2);
        assert_eq!(options.label(Slider::Gamma), "Brightness: Moody");
        options.set(Slider::Gamma, 0.5);
        assert_eq!(options.label(Slider::Gamma), "Brightness: +50%");
        options.set(Slider::Gamma, 1.0);
        assert_eq!(options.label(Slider::Gamma), "Brightness: Bright");
        assert_eq!(options.gui_scale_label(), "GUI Scale: Auto");
        for name in ["Small", "Normal", "Large", "Auto"] {
            options.cycle_gui_scale();
            assert_eq!(options.gui_scale_label(), format!("GUI Scale: {name}"));
        }
        assert_eq!(options.vsync_label(), "Use VSync: ON");
        assert_eq!(options.fullscreen_label(), "Fullscreen: OFF");
        assert_eq!(options.invert_label(), "Invert Mouse: OFF");
    }

    #[test]
    fn new_options_have_vanilla_defaults() {
        let options = GameOptions::default();
        assert!(options.fancy_graphics);
        assert_eq!(options.smooth_lighting, SmoothLighting::Maximum);
        assert!(options.view_bobbing);
        assert_eq!(options.clouds, Clouds::Fancy);
        assert_eq!(options.particles, Particles::All);
        assert_eq!(options.mipmap_levels, 4);
        assert!(options.entity_shadows);
        assert!(options.alternate_blocks);
        assert_eq!(options.lang, "en_US");
        assert!(!options.force_unicode_font);
        assert_eq!(options.chat_visibility, ChatVisibility::Shown);
        assert!(options.chat_colors);
        assert!(options.chat_links);
        assert!(options.chat_links_prompt);
        assert_eq!(options.chat_opacity, 1.0);
        assert_eq!(options.chat_scale, 1.0);
        assert_eq!(options.chat_width, 1.0);
        assert_eq!(options.chat_height_focused, 1.0);
        assert_eq!(options.chat_height_unfocused, 0.44366196);
        assert!(!options.reduced_debug_info);
        assert_eq!(options.skin_parts, 0x7f);
    }

    #[test]
    fn hats_replace_helmets_unless_an_old_file_or_the_player_says_otherwise() {
        assert!(GameOptions::default().hat_replaces_helmet);
        assert!(GameOptions::parse("fov:70\nmakoOwnNameTag:false\n").hat_replaces_helmet);
        assert!(!GameOptions::parse("makoHatOverHelmet:false\n").hat_replaces_helmet);
        assert!(GameOptions::parse("makoHatOverHelmet:maybe\n").hat_replaces_helmet);
    }

    #[test]
    fn new_keys_round_trip_with_vanilla_formats() {
        let options = GameOptions {
            fancy_graphics: false,
            smooth_lighting: SmoothLighting::Minimum,
            view_bobbing: false,
            clouds: Clouds::Fast,
            particles: Particles::Decreased,
            mipmap_levels: 2,
            entity_shadows: false,
            alternate_blocks: false,
            lang: "cs_CZ".into(),
            force_unicode_font: true,
            record_packets: true,
            own_name_tag: false,
            hat_replaces_helmet: false,
            chat_visibility: ChatVisibility::CommandsOnly,
            chat_colors: false,
            chat_links: false,
            chat_links_prompt: false,
            chat_opacity: 0.5,
            chat_scale: 0.75,
            chat_width: 0.25,
            chat_height_focused: 0.5,
            reduced_debug_info: true,
            advanced_item_tooltips: true,
            skin_parts: 0x00,
            ..GameOptions::default()
        };
        let text = options.to_text();
        assert!(text.contains("fancyGraphics:false\n"));
        assert!(text.contains("ao:1\n"));
        assert!(text.contains("bobView:false\n"));
        assert!(text.contains("renderClouds:fast\n"));
        assert!(text.contains("particles:1\n"));
        assert!(text.contains("mipmapLevels:2\n"));
        assert!(text.contains("entityShadows:false\n"));
        assert!(text.contains("allowBlockAlternatives:false\n"));
        assert!(text.contains("lang:cs_CZ\n"));
        assert!(text.contains("forceUnicodeFont:true\n"));
        assert!(text.contains("makoOwnNameTag:false\n"));
        assert!(text.contains("makoHatOverHelmet:false\n"));
        assert!(text.contains("makoRecordPackets:true\n"));
        assert!(text.contains("chatVisibility:1\n"));
        assert!(text.contains("chatColors:false\n"));
        assert!(text.contains("chatLinks:false\n"));
        assert!(text.contains("chatLinksPrompt:false\n"));
        assert!(text.contains("chatOpacity:0.5\n"));
        assert!(text.contains("chatScale:0.75\n"));
        assert!(text.contains("chatWidth:0.25\n"));
        assert!(text.contains("chatHeightFocused:0.5\n"));
        assert!(text.contains("reducedDebugInfo:true\n"));
        assert!(text.contains("advancedItemTooltips:true\n"));
        assert!(text.contains("modelPart_cape:false\n"));
        assert!(text.contains("modelPart_hat:false\n"));
        assert_eq!(GameOptions::parse(&text), options);
        let defaults = GameOptions::default();
        assert!(defaults.to_text().contains("renderClouds:true\n"));
        assert!(defaults.to_text().contains("ao:2\n"));
        assert_eq!(GameOptions::parse(&defaults.to_text()), defaults);
    }

    #[test]
    fn new_bad_values_fall_back_to_defaults_or_clamp() {
        let text = "fancyGraphics:maybe\nao:7\nbobView:\nrenderClouds:fluffy\nparticles:9\n\
                    mipmapLevels:abc\nentityShadows:1\nallowBlockAlternatives:nope\nlang:has space\n\
                    forceUnicodeFont:2\nmakoRecordPackets:2\nchatVisibility:5\nchatColors:yes\nchatLinks:0\n\
                    chatLinksPrompt:\nchatOpacity:NaN\nchatScale:inf\nchatWidth:-2\n\
                    chatHeightFocused:abc\nchatHeightUnfocused:99\nreducedDebugInfo:true\n\
                    modelPart_cape:perhaps\nmodelPart_hat:false";
        let options = GameOptions::parse(text);
        let defaults = GameOptions::default();
        assert_eq!(options.fancy_graphics, defaults.fancy_graphics);
        assert_eq!(options.smooth_lighting, defaults.smooth_lighting);
        assert_eq!(options.view_bobbing, defaults.view_bobbing);
        assert_eq!(options.clouds, defaults.clouds);
        assert_eq!(options.particles, defaults.particles);
        assert_eq!(options.mipmap_levels, defaults.mipmap_levels);
        assert_eq!(options.entity_shadows, defaults.entity_shadows);
        assert_eq!(options.alternate_blocks, defaults.alternate_blocks);
        assert_eq!(options.lang, defaults.lang);
        assert_eq!(options.force_unicode_font, defaults.force_unicode_font);
        assert_eq!(options.record_packets, defaults.record_packets);
        assert_eq!(options.chat_visibility, defaults.chat_visibility);
        assert_eq!(options.chat_colors, defaults.chat_colors);
        assert_eq!(options.chat_links, defaults.chat_links);
        assert_eq!(options.chat_links_prompt, defaults.chat_links_prompt);
        assert_eq!(options.chat_opacity, defaults.chat_opacity);
        assert_eq!(options.chat_scale, defaults.chat_scale);
        assert_eq!(options.chat_width, 0.0);
        assert_eq!(options.chat_height_focused, defaults.chat_height_focused);
        assert_eq!(options.chat_height_unfocused, 1.0);
        assert!(options.reduced_debug_info);
        assert_eq!(options.skin_parts, 0x3f);
        assert!(options.skin_part_enabled(SkinPart::Cape));
        assert!(!options.skin_part_enabled(SkinPart::Hat));
        assert_eq!(GameOptions::parse("mipmapLevels:9").mipmap_levels, 4);
        assert_eq!(GameOptions::parse("mipmapLevels:-3").mipmap_levels, 0);
        assert_eq!(GameOptions::parse("renderClouds:false").clouds, Clouds::Off);
    }

    #[test]
    fn video_buttons_label_and_cycle_like_vanilla() {
        let mut options = GameOptions::default();
        assert_eq!(options.graphics_label(), "Graphics: Fancy");
        options.cycle_graphics();
        assert_eq!(options.graphics_label(), "Graphics: Fast");
        options.cycle_graphics();
        assert_eq!(options.graphics_label(), "Graphics: Fancy");

        assert_eq!(options.smooth_lighting_label(), "Smooth Lighting: Maximum");
        options.cycle_smooth_lighting();
        assert_eq!(options.smooth_lighting_label(), "Smooth Lighting: OFF");
        options.cycle_smooth_lighting();
        assert_eq!(options.smooth_lighting_label(), "Smooth Lighting: Minimum");
        options.cycle_smooth_lighting();
        assert_eq!(options.smooth_lighting_label(), "Smooth Lighting: Maximum");

        assert_eq!(options.view_bobbing_label(), "View Bobbing: ON");
        options.toggle_view_bobbing();
        assert_eq!(options.view_bobbing_label(), "View Bobbing: OFF");

        assert_eq!(options.clouds_label(), "Clouds: Fancy");
        options.cycle_clouds();
        assert_eq!(options.clouds_label(), "Clouds: Fast");
        options.cycle_clouds();
        assert_eq!(options.clouds_label(), "Clouds: OFF");
        options.cycle_clouds();
        assert_eq!(options.clouds_label(), "Clouds: Fancy");

        assert_eq!(options.particles_label(), "Particles: All");
        options.cycle_particles();
        assert_eq!(options.particles_label(), "Particles: Decreased");
        options.cycle_particles();
        assert_eq!(options.particles_label(), "Particles: Minimal");
        options.cycle_particles();
        assert_eq!(options.particles_label(), "Particles: All");

        assert_eq!(options.entity_shadows_label(), "Entity Shadows: ON");
        options.toggle_entity_shadows();
        assert_eq!(options.entity_shadows_label(), "Entity Shadows: OFF");

        assert_eq!(options.alternate_blocks_label(), "Alternate Blocks: ON");
        options.toggle_alternate_blocks();
        assert_eq!(options.alternate_blocks_label(), "Alternate Blocks: OFF");
    }

    #[test]
    fn chat_buttons_label_and_cycle_like_vanilla() {
        let mut options = GameOptions::default();
        assert_eq!(options.chat_visibility_label(), "Chat: Shown");
        assert_eq!(options.chat_mode(), 0);
        options.cycle_chat_visibility();
        assert_eq!(options.chat_visibility_label(), "Chat: Commands Only");
        assert_eq!(options.chat_mode(), 1);
        options.cycle_chat_visibility();
        assert_eq!(options.chat_visibility_label(), "Chat: Hidden");
        assert_eq!(options.chat_mode(), 2);
        options.cycle_chat_visibility();
        assert_eq!(options.chat_visibility_label(), "Chat: Shown");

        assert_eq!(options.chat_colors_label(), "Colors: ON");
        options.toggle_chat_colors();
        assert_eq!(options.chat_colors_label(), "Colors: OFF");
        assert_eq!(options.chat_links_label(), "Web Links: ON");
        options.toggle_chat_links();
        assert_eq!(options.chat_links_label(), "Web Links: OFF");
        assert_eq!(options.chat_links_prompt_label(), "Prompt on Links: ON");
        options.toggle_chat_links_prompt();
        assert_eq!(options.chat_links_prompt_label(), "Prompt on Links: OFF");
        assert_eq!(
            options.reduced_debug_info_label(),
            "Reduced Debug Info: OFF"
        );
        options.toggle_reduced_debug_info();
        assert_eq!(options.reduced_debug_info_label(), "Reduced Debug Info: ON");
        assert_eq!(
            options.force_unicode_font_label(),
            "Force Unicode Font: OFF"
        );
        options.toggle_force_unicode_font();
        assert_eq!(options.force_unicode_font_label(), "Force Unicode Font: ON");
        assert_eq!(options.locale(), "en_US");
    }

    #[test]
    fn mipmap_slider_labels_like_vanilla() {
        let mut options = GameOptions::default();
        assert_eq!(options.label(Slider::Mipmap), "Mipmap Levels: 4");
        assert_eq!(Slider::Mipmap.denormalize(0.0), 0.0);
        assert_eq!(Slider::Mipmap.denormalize(0.5), 2.0);
        assert_eq!(Slider::Mipmap.denormalize(1.0), 4.0);
        options.set(Slider::Mipmap, 0.0);
        assert_eq!(options.label(Slider::Mipmap), "Mipmap Levels: OFF");
        options.set(Slider::Mipmap, 3.0);
        assert_eq!(options.label(Slider::Mipmap), "Mipmap Levels: 3");
        assert_eq!(options.get(Slider::Mipmap), 3.0);
        options.set(Slider::Mipmap, 9.0);
        assert_eq!(options.mipmap_levels, 4);
        options.set(Slider::Mipmap, -1.0);
        assert_eq!(options.mipmap_levels, 0);
    }

    #[test]
    fn chat_sliders_label_like_vanilla() {
        let mut options = GameOptions::default();
        assert_eq!(options.label(Slider::ChatOpacity), "Opacity: 100%");
        assert_eq!(options.label(Slider::ChatScale), "Scale: 100%");
        assert_eq!(options.label(Slider::ChatWidth), "Width: 320px");
        assert_eq!(
            options.label(Slider::ChatHeightFocused),
            "Focused Height: 180px"
        );
        assert_eq!(
            options.label(Slider::ChatHeightUnfocused),
            "Unfocused Height: 90px"
        );
        options.set(Slider::ChatOpacity, 0.0);
        assert_eq!(options.label(Slider::ChatOpacity), "Opacity: 10%");
        options.set(Slider::ChatOpacity, 0.5);
        assert_eq!(options.label(Slider::ChatOpacity), "Opacity: 55%");
        options.set(Slider::ChatScale, 0.0);
        assert_eq!(options.label(Slider::ChatScale), "Scale: 0%");
        options.set(Slider::ChatWidth, 0.0);
        assert_eq!(options.label(Slider::ChatWidth), "Width: 40px");
        options.set(Slider::ChatWidth, 0.5);
        assert_eq!(options.label(Slider::ChatWidth), "Width: 180px");
        options.set(Slider::ChatHeightFocused, 0.0);
        assert_eq!(
            options.label(Slider::ChatHeightFocused),
            "Focused Height: 20px"
        );
        options.set(Slider::ChatHeightUnfocused, 1.0);
        assert_eq!(
            options.label(Slider::ChatHeightUnfocused),
            "Unfocused Height: 180px"
        );
        options.set(Slider::ChatHeightUnfocused, 0.0);
        assert_eq!(
            options.label(Slider::ChatHeightUnfocused),
            "Unfocused Height: 20px"
        );
        options.set(Slider::ChatOpacity, 5.0);
        assert_eq!(options.chat_opacity, 1.0);
        options.set(Slider::ChatScale, -1.0);
        assert_eq!(options.chat_scale, 0.0);
    }

    #[test]
    fn skin_parts_byte_labels_and_toggles() {
        let mut options = GameOptions::default();
        assert_eq!(options.skin_parts_byte(), 0x7f);
        for part in SkinPart::ALL {
            assert!(options.skin_part_enabled(part));
            assert_eq!(
                options.skin_part_label(part),
                format!("{}: ON", part.name())
            );
        }
        assert_eq!(SkinPart::ALL[0], SkinPart::Cape);
        assert_eq!(SkinPart::ALL[6], SkinPart::Hat);
        assert_eq!(SkinPart::Cape.bit(), 0x01);
        assert_eq!(SkinPart::Jacket.bit(), 0x02);
        assert_eq!(SkinPart::LeftSleeve.bit(), 0x04);
        assert_eq!(SkinPart::RightSleeve.bit(), 0x08);
        assert_eq!(SkinPart::LeftPantsLeg.bit(), 0x10);
        assert_eq!(SkinPart::RightPantsLeg.bit(), 0x20);
        assert_eq!(SkinPart::Hat.bit(), 0x40);
        assert_eq!(SkinPart::LeftPantsLeg.name(), "Left Pants Leg");
        assert_eq!(SkinPart::RightSleeve.key(), "modelPart_right_sleeve");

        options.toggle_skin_part(SkinPart::Cape);
        assert_eq!(options.skin_parts_byte(), 0x7e);
        assert!(!options.skin_part_enabled(SkinPart::Cape));
        assert_eq!(options.skin_part_label(SkinPart::Cape), "Cape: OFF");
        options.toggle_skin_part(SkinPart::Cape);
        assert_eq!(options.skin_parts_byte(), 0x7f);
        options.set_skin_part(SkinPart::Hat, false);
        assert_eq!(options.skin_parts_byte(), 0x3f);
        options.set_skin_part(SkinPart::Hat, true);
        assert_eq!(options.skin_parts_byte(), 0x7f);

        let parsed = GameOptions::parse("modelPart_jacket:false\nmodelPart_hat:false\n");
        assert_eq!(parsed.skin_parts_byte(), 0x3d);
    }

    #[test]
    fn lang_is_validated() {
        let defaults = GameOptions::default();
        assert_eq!(GameOptions::parse("lang:cs_CZ\n").lang, "cs_CZ");
        assert_eq!(GameOptions::parse("lang:123_ABC\n").lang, "123_ABC");
        assert_eq!(
            GameOptions::parse("lang:abcdefghijklmnop\n").lang,
            "abcdefghijklmnop"
        );
        assert_eq!(GameOptions::parse("lang:\n").lang, defaults.lang);
        assert_eq!(GameOptions::parse("lang:has space\n").lang, defaults.lang);
        assert_eq!(GameOptions::parse("lang:bad-dash\n").lang, defaults.lang);
        assert_eq!(GameOptions::parse("lang:ümlaut\n").lang, defaults.lang);
        assert_eq!(
            GameOptions::parse("lang:abcdefghijklmnopq\n").lang,
            defaults.lang
        );
        assert_eq!(GameOptions::parse("lang:de_DE\n").locale(), "de_DE");
    }
}

#[cfg(test)]
mod resource_pack_tests {
    use super::{FullscreenMode, GameOptions};

    #[test]
    fn resource_pack_order_and_special_characters_survive_save() {
        let configured = GameOptions::parse(r#"resourcePacks:["A: ZIP.zip","Another Pack"]"#);
        assert_eq!(configured.resource_packs, ["A: ZIP.zip", "Another Pack"]);
        assert_eq!(
            GameOptions::parse(&configured.to_text()).resource_packs,
            configured.resource_packs
        );
        assert!(
            GameOptions::parse("resourcePacks:no")
                .resource_packs
                .is_empty()
        );
    }

    #[test]
    fn fullscreen_mode_defaults_to_borderless_and_round_trips() {
        let mut options = GameOptions::default();
        assert_eq!(options.fullscreen_mode, FullscreenMode::Borderless);
        assert_eq!(
            options.fullscreen_mode_label(),
            "Fullscreen Mode: Borderless"
        );
        options.cycle_fullscreen_mode();
        assert_eq!(
            options.fullscreen_mode_label(),
            "Fullscreen Mode: Exclusive"
        );
        let text = options.to_text();
        assert!(text.contains("fullscreenMode:exclusive\n"));
        assert_eq!(
            GameOptions::parse(&text).fullscreen_mode,
            FullscreenMode::Exclusive
        );
        let bad = GameOptions::parse("fullscreenMode:windowed");
        assert_eq!(bad.fullscreen_mode, FullscreenMode::Borderless);
        options.cycle_fullscreen_mode();
        assert_eq!(options.fullscreen_mode, FullscreenMode::Borderless);
    }

    #[test]
    fn performance_recording_is_off_by_default_and_round_trips() {
        let mut options = GameOptions::default();
        assert!(!options.perf_record);
        assert_eq!(options.perf_record_label(), "Record Performance: OFF");
        options.perf_record = true;
        assert_eq!(options.perf_record_label(), "Record Performance: ON");
        let text = options.to_text();
        assert!(text.contains("makoPerfRecord:true\n"));
        assert!(GameOptions::parse(&text).perf_record);
        assert!(!GameOptions::parse("makoPerfRecord:maybe").perf_record);
    }

    #[test]
    fn render_scale_is_full_by_default_and_cycles_through_the_steps() {
        let mut options = GameOptions::default();
        assert_eq!(options.render_scale, 100);
        assert_eq!(options.render_scale_label(), "Render Scale: 100%");
        let mut seen = Vec::new();
        for _ in 0..crate::game_options::RENDER_SCALES.len() {
            options.cycle_render_scale();
            seen.push(options.render_scale);
        }
        assert_eq!(seen, [50, 60, 70, 80, 90, 100]);
        options.cycle_render_scale();
        assert_eq!(options.render_scale_label(), "Render Scale: 50%");
    }

    #[test]
    fn render_scale_round_trips_and_bad_values_snap_to_a_step() {
        let options = GameOptions {
            render_scale: 70,
            ..GameOptions::default()
        };
        let text = options.to_text();
        assert!(text.contains("makoRenderScale:70\n"));
        assert_eq!(GameOptions::parse(&text).render_scale, 70);
        assert_eq!(GameOptions::parse("makoRenderScale:75").render_scale, 70);
        assert_eq!(GameOptions::parse("makoRenderScale:10").render_scale, 50);
        assert_eq!(GameOptions::parse("makoRenderScale:250").render_scale, 100);
        assert_eq!(GameOptions::parse("makoRenderScale:half").render_scale, 100);
        assert_eq!(GameOptions::parse("fov:90").render_scale, 100);
    }

    #[test]
    fn safe_mode_restores_full_render_scale() {
        let mut options = GameOptions {
            render_scale: 50,
            ..GameOptions::default()
        };
        options.reset_graphics();
        assert_eq!(options.render_scale, 100);
    }
}

#[cfg(test)]
mod performance_tests {
    use super::*;

    #[test]
    fn the_max_fps_preset_sets_the_low_end_values() {
        let mut options = GameOptions::default();
        options.apply_preset(PerformancePreset::MaxFps);
        assert_eq!(options.render_distance, 6);
        assert_eq!(options.far_distance, 0);
        assert_eq!(options.far_detail, FarDetail::Low);
        assert_eq!(options.max_fps, UNLIMITED_FPS);
        assert_eq!(options.fps_limit(), None);
        assert!(!options.fancy_graphics);
        assert_eq!(options.smooth_lighting, SmoothLighting::Off);
        assert_eq!(options.clouds, Clouds::Off);
        assert_eq!(options.particles, Particles::Minimal);
        assert_eq!(options.mipmap_levels, 0);
        assert!(!options.entity_shadows);
        assert!(!options.animated_textures);
        assert_eq!(options.entity_distance, 48);
        assert_eq!(options.mesh_threads, 2);
        assert_eq!(
            options.performance_preset(),
            Some(PerformancePreset::MaxFps)
        );
    }

    #[test]
    fn the_balanced_preset_matches_the_defaults() {
        let mut options = GameOptions {
            render_distance: 3,
            clouds: Clouds::Off,
            ..GameOptions::default()
        };
        options.apply_preset(PerformancePreset::Balanced);
        assert_eq!(GameOptions::default().profile(), BALANCED);
        assert_eq!(options, GameOptions::default());
        assert_eq!(
            options.performance_preset(),
            Some(PerformancePreset::Balanced)
        );
    }

    #[test]
    fn the_quality_preset_raises_distance_and_keeps_everything_on() {
        let mut options = GameOptions::default();
        options.apply_preset(PerformancePreset::Quality);
        assert_eq!(options.render_distance, 16);
        assert_eq!(options.max_fps, 240);
        assert!(options.fancy_graphics);
        assert_eq!(options.smooth_lighting, SmoothLighting::Maximum);
        assert_eq!(options.clouds, Clouds::Fancy);
        assert_eq!(options.particles, Particles::All);
        assert!(options.animated_textures);
        assert_eq!(options.entity_distance, 0);
        assert_eq!(
            options.performance_preset(),
            Some(PerformancePreset::Quality)
        );
    }

    #[test]
    fn presets_keep_the_settings_that_are_not_about_speed() {
        let mut options = GameOptions {
            fov: 95.0,
            sensitivity: 0.8,
            gamma: 0.5,
            vsync: false,
            low_latency: false,
            ..GameOptions::default()
        };
        let before = options.clone();
        for preset in PerformancePreset::ALL {
            options.apply_preset(preset);
            assert_eq!(options.fov, before.fov);
            assert_eq!(options.sensitivity, before.sensitivity);
            assert_eq!(options.gamma, before.gamma);
            assert_eq!(options.vsync, before.vsync);
            assert_eq!(options.low_latency, before.low_latency);
            assert_eq!(options.keys, before.keys);
        }
    }

    #[test]
    fn a_manual_change_makes_the_preset_custom() {
        for preset in PerformancePreset::ALL {
            let mut options = GameOptions::default();
            options.apply_preset(preset);
            options.cycle_particles();
            assert_eq!(options.performance_preset(), None, "{preset:?}");
            options.cycle_particles();
            options.cycle_particles();
            assert_eq!(options.performance_preset(), Some(preset), "{preset:?}");
            options.cycle_mesh_threads();
            assert_eq!(options.performance_preset(), None, "{preset:?}");
        }
    }

    #[test]
    fn a_preset_survives_the_options_file() {
        let mut options = GameOptions::default();
        options.apply_preset(PerformancePreset::MaxFps);
        let text = options.to_text();
        assert!(text.contains("makoAnimatedTextures:false\n"));
        assert!(text.contains("makoEntityDistance:48\n"));
        assert!(text.contains("makoMeshThreads:2\n"));
        let loaded = GameOptions::parse(&text);
        assert_eq!(loaded, options);
        assert_eq!(loaded.performance_preset(), Some(PerformancePreset::MaxFps));
    }

    #[test]
    fn old_files_without_the_new_keys_load_with_defaults() {
        let old = "fov:90\nrenderDistance:8\nparticles:2\nrenderClouds:false\n";
        let options = GameOptions::parse(old);
        assert_eq!(options.fov, 90.0);
        assert_eq!(options.render_distance, 8);
        assert!(options.animated_textures);
        assert_eq!(options.entity_distance, 0);
        assert_eq!(options.mesh_threads, 0);
        assert_eq!(options.performance_preset(), None);
    }

    #[test]
    fn bad_values_for_the_new_keys_are_fixed_or_ignored() {
        let options = GameOptions::parse(
            "makoAnimatedTextures:maybe\nmakoEntityDistance:50\nmakoMeshThreads:200\n",
        );
        assert!(options.animated_textures);
        assert_eq!(options.entity_distance, 48);
        assert_eq!(options.mesh_threads, 4);
        let options = GameOptions::parse("makoEntityDistance:-1\nmakoMeshThreads:many\n");
        assert_eq!(options.entity_distance, 0);
        assert_eq!(options.mesh_threads, 0);
    }

    #[test]
    fn entity_distance_and_mesh_threads_cycle_through_their_choices() {
        let mut options = GameOptions::default();
        assert_eq!(options.entity_distance_blocks(), None);
        assert_eq!(
            options.entity_distance_label(),
            "Entity Distance: Unlimited"
        );
        for expected in [32.0, 48.0, 64.0] {
            options.cycle_entity_distance();
            assert_eq!(options.entity_distance_blocks(), Some(expected));
        }
        options.cycle_entity_distance();
        assert_eq!(options.entity_distance_blocks(), None);
        assert_eq!(options.mesh_threads_label(), "Chunk Builder Threads: Auto");
        for count in 1..=4 {
            options.cycle_mesh_threads();
            assert_eq!(options.mesh_threads, count);
        }
        options.cycle_mesh_threads();
        assert_eq!(options.mesh_threads, 0);
    }

    #[test]
    fn safe_mode_resets_the_new_speed_settings() {
        let mut options = GameOptions::default();
        options.apply_preset(PerformancePreset::MaxFps);
        options.reset_graphics();
        assert_eq!(
            options.performance_preset(),
            Some(PerformancePreset::Balanced)
        );
    }
}
