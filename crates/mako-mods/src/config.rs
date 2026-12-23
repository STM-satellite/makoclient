use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;

use serde_json::{Map, Value};

use crate::catalog::{BUILTIN, ModInfo, SettingKind};
use crate::nick::{DEFAULT_NICK, MAX_NICK_CHARS, ampersand_to_codes, clean_nick_text};
use crate::{
    CROSSHAIR_GRID, CUSTOM_CROSSHAIR, CrosshairPixels, KeyBind, NICK_HIDER, OLD_ANIMATIONS,
};

fn clean_nick(text: &str) -> String {
    let cleaned = clean_nick_text(text, MAX_NICK_CHARS);
    if cleaned.is_empty() {
        DEFAULT_NICK.to_string()
    } else {
        cleaned
    }
}

pub const MAX_CONFIG_BYTES: u64 = 256 * 1024;
pub const DEFAULT_ACCENT: u32 = 0x27a9e1;
const VERSION: u64 = 1;
/// Element ids of Peakstone mods in the HUD editor start with this, followed by the mod id.
pub const PEAKSTONE_PREFIX: &str = "peakstone:";
pub(crate) const MAX_PEAKSTONE_PLACEMENTS: usize = 256;
const MAX_PEAKSTONE_ID: usize = 64;

pub fn parse_color(text: &str) -> Option<u32> {
    let hex = text.strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(value << 8 | 0xff),
        8 => Some(value),
        _ => None,
    }
}

pub fn format_color(rgba: u32) -> String {
    format!("#{rgba:08x}")
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read the mod settings: {0}")]
    Io(#[from] std::io::Error),
    #[error("the mod settings file is larger than {MAX_CONFIG_BYTES} bytes")]
    TooLarge,
    #[error("the mod settings file is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("the mod settings file is not a JSON object")]
    NotObject,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SettingValue {
    Bool(bool),
    Number(f32),
    Choice(usize),
    Key(KeyBind),
    Color(u32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

impl Placement {
    pub const MIN_SCALE: f32 = 0.5;
    pub const MAX_SCALE: f32 = 3.0;

    pub fn clamped(self) -> Self {
        let unit = |v: f32| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let scale = if self.scale.is_finite() {
            self.scale.clamp(Self::MIN_SCALE, Self::MAX_SCALE)
        } else {
            1.0
        };
        Self {
            x: unit(self.x),
            y: unit(self.y),
            scale,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct State {
    enabled: bool,
    favorite: bool,
    values: Vec<SettingValue>,
    placement: Option<Placement>,
}

impl State {
    fn new(info: &ModInfo) -> Self {
        Self {
            enabled: false,
            favorite: false,
            values: info
                .settings
                .iter()
                .map(|s| default_value(s.kind))
                .collect(),
            placement: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct GuiHeight(pub f32);

impl PartialEq for GuiHeight {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

const HUD_MARGIN: f32 = 2.0;
const TEXT_LINE: f32 = 8.0;
const FROM_BOTTOM: &[(&str, f32)] = &[(crate::ACTION_BAR, 72.0)];
const DEFAULT_SCALE: &[(&str, f32)] = &[(crate::INVENTORY_HUD, 0.6)];

#[derive(Debug, Clone, PartialEq)]
pub struct ModConfig {
    states: Vec<State>,
    crosshair_pixels: Option<CrosshairPixels>,
    nick_text: String,
    pub hud_editor: HudEditorSettings,
    pub menu_theme: MenuTheme,
    pub button_style: ButtonStyle,
    pub wallpaper: Wallpaper,
    pub accent: u32,
    /// The title screen and menus show the theme chosen in the launcher (its picture, figure, logo and colours)
    /// instead of `menu_theme`. On by default; picking a built-in theme in the game turns it off.
    pub launcher_theme: bool,
    /// A `.makotheme` from the game's themes folder applied in the game, whose pictures and colours the title
    /// screen and menus show (before the launcher's theme). A plain file name.
    theme_file: Option<String>,
    /// The picked shader pack: a plain folder or `.zip` name in the shader packs folder.
    shader_pack: Option<String>,
    pub panel_opacity: f32,
    pub gui_height: GuiHeight,
    /// The in-game HUD colours of the theme on screen. Never saved: the game sets it from the theme file when
    /// one loads, and it stays empty (everything as it is) without a theme.
    pub hud_theme: crate::HudColors,
    peakstone_placements: BTreeMap<String, Placement>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum MenuTheme {
    #[default]
    Default,
    Sakura,
    Autumn,
    Winter,
}

impl MenuTheme {
    pub const ALL: [Self; 4] = [Self::Default, Self::Sakura, Self::Autumn, Self::Winter];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Sakura => "Sakura",
            Self::Autumn => "Autumn",
            Self::Winter => "Winter",
        }
    }

    pub const fn wallpaper(self) -> &'static str {
        match self {
            Self::Default => "graphite",
            Self::Sakura => "sakura",
            Self::Autumn => "autumn",
            Self::Winter => "winter",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    #[default]
    Vanilla,
    Modern,
}

impl ButtonStyle {
    pub const ALL: [Self; 2] = [Self::Vanilla, Self::Modern];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Vanilla => "Vanilla",
            Self::Modern => "Modern",
        }
    }
}

pub const WALLPAPERS: [(&str, &str); 4] = [
    ("graphite", "Graphite"),
    ("sakura", "Sakura"),
    ("autumn", "Autumn"),
    ("winter", "Winter"),
];

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Wallpaper {
    #[default]
    Theme,
    Off,
    Panorama,
    Picture(usize),
}

impl Wallpaper {
    pub const COUNT: usize = WALLPAPERS.len() + 3;

    pub fn from_index(index: usize) -> Self {
        match index % Self::COUNT {
            0 => Self::Theme,
            1 => Self::Off,
            2 => Self::Panorama,
            n => Self::Picture(n - 3),
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Theme => 0,
            Self::Off => 1,
            Self::Panorama => 2,
            Self::Picture(n) => n.min(WALLPAPERS.len() - 1) + 3,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::Off => "none",
            Self::Panorama => "panorama",
            Self::Picture(n) => WALLPAPERS[n.min(WALLPAPERS.len() - 1)].0,
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "theme" => Some(Self::Theme),
            "none" => Some(Self::Off),
            "panorama" => Some(Self::Panorama),
            _ => WALLPAPERS
                .iter()
                .position(|(k, _)| *k == key)
                .map(Self::Picture),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Theme => "Match theme",
            Self::Off => "None",
            Self::Panorama => "Panorama",
            Self::Picture(n) => WALLPAPERS[n.min(WALLPAPERS.len() - 1)].1,
        }
    }

    pub fn picture(self, theme: MenuTheme) -> Option<&'static str> {
        let key = match self {
            Self::Theme => theme.wallpaper(),
            Self::Off | Self::Panorama => return None,
            Self::Picture(n) => WALLPAPERS[n.min(WALLPAPERS.len() - 1)].0,
        };
        WALLPAPERS.iter().map(|(k, _)| *k).find(|k| *k == key)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HudEditorSettings {
    pub blur: bool,
    pub guides: bool,
    pub snap: bool,
}

impl Default for HudEditorSettings {
    fn default() -> Self {
        Self {
            blur: true,
            guides: true,
            snap: true,
        }
    }
}

impl Default for ModConfig {
    fn default() -> Self {
        Self {
            states: BUILTIN.iter().map(State::new).collect(),
            crosshair_pixels: None,
            nick_text: DEFAULT_NICK.to_string(),
            hud_editor: HudEditorSettings::default(),
            menu_theme: MenuTheme::default(),
            button_style: ButtonStyle::default(),
            wallpaper: Wallpaper::default(),
            accent: DEFAULT_ACCENT,
            launcher_theme: true,
            theme_file: None,
            shader_pack: None,
            panel_opacity: 0.0,
            gui_height: GuiHeight::default(),
            hud_theme: crate::HudColors::default(),
            peakstone_placements: BTreeMap::new(),
        }
    }
}

fn opaque(rgba: u32, alpha: bool) -> u32 {
    if alpha { rgba } else { rgba | 0xff }
}

fn default_value(kind: SettingKind) -> SettingValue {
    match kind {
        SettingKind::Toggle { default } => SettingValue::Bool(default),
        SettingKind::Range { default, .. } => SettingValue::Number(default),
        SettingKind::Choice { default, .. } => SettingValue::Choice(default),
        SettingKind::Key { default } => SettingValue::Key(default),
        SettingKind::Color { default, alpha } => SettingValue::Color(opaque(default, alpha)),
    }
}

fn snap(min: f32, max: f32, step: f32, value: f32) -> f32 {
    let steps = ((value - min) / step).round();
    (min + steps * step).clamp(min, max)
}

fn validate(kind: SettingKind, value: SettingValue) -> Option<SettingValue> {
    match (kind, value) {
        (SettingKind::Toggle { .. }, SettingValue::Bool(_)) => Some(value),
        (SettingKind::Range { min, max, step, .. }, SettingValue::Number(v)) if v.is_finite() => {
            Some(SettingValue::Number(snap(min, max, step, v)))
        }
        (SettingKind::Choice { options, .. }, SettingValue::Choice(i)) if i < options.len() => {
            Some(value)
        }
        (SettingKind::Key { .. }, SettingValue::Key(bind))
            if bind.codes().all(crate::keys::valid_code) =>
        {
            Some(value)
        }
        (SettingKind::Color { alpha, .. }, SettingValue::Color(c)) => {
            Some(SettingValue::Color(opaque(c, alpha)))
        }
        _ => None,
    }
}

fn from_json_value(kind: SettingKind, value: &Value) -> Option<SettingValue> {
    let raw = match kind {
        SettingKind::Toggle { .. } => SettingValue::Bool(value.as_bool()?),
        SettingKind::Range { .. } => SettingValue::Number(value.as_f64()? as f32),
        SettingKind::Choice { options, .. } => {
            let name = value.as_str()?;
            SettingValue::Choice(options.iter().position(|o| *o == name)?)
        }
        SettingKind::Key { .. } => SettingValue::Key(KeyBind::from_json(value)?),
        SettingKind::Color { .. } => SettingValue::Color(parse_color(value.as_str()?)?),
    };
    validate(kind, raw)
}

fn to_json_value(kind: SettingKind, value: SettingValue) -> Value {
    match (kind, value) {
        (_, SettingValue::Key(bind)) => bind.to_json(),
        (_, SettingValue::Color(c)) => Value::String(format_color(c)),
        (_, SettingValue::Bool(b)) => Value::Bool(b),
        (_, SettingValue::Number(n)) => {
            serde_json::Number::from_f64(f64::from(n)).map_or(Value::Null, Value::Number)
        }
        (SettingKind::Choice { options, .. }, SettingValue::Choice(i)) => options
            .get(i)
            .map_or(Value::Null, |o| Value::String((*o).to_string())),
        (_, SettingValue::Choice(i)) => Value::from(i),
    }
}

fn placement_from(entry: &Map<String, Value>) -> Option<Placement> {
    let (x, y) = (number(entry, "x")?, number(entry, "y")?);
    let scale = number(entry, "scale").unwrap_or(1.0);
    Some(Placement { x, y, scale }.clamped())
}

pub(crate) fn placement_to(p: Placement) -> Value {
    let mut hud = Map::new();
    for (key, value) in [("x", p.x), ("y", p.y), ("scale", p.scale)] {
        if let Some(n) = serde_json::Number::from_f64(f64::from(value)) {
            hud.insert(key.into(), Value::Number(n));
        }
    }
    Value::Object(hud)
}

pub(crate) fn valid_peakstone_id(id: &str) -> bool {
    (1..=MAX_PEAKSTONE_ID).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(crate) fn number(entry: &Map<String, Value>, key: &str) -> Option<f32> {
    entry
        .get(key)?
        .as_f64()
        .map(|v| v as f32)
        .filter(|v| v.is_finite())
}

pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension("json.tmp");
    let mut file = std::fs::File::create(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(temp, path)
}

fn migrate_item_positions(info: &ModInfo, values: &Map<String, Value>, slots: &mut [SettingValue]) {
    let Some(old) = values.get("first_person_items").and_then(Value::as_bool) else {
        return;
    };
    for (def, slot) in info.settings.iter().zip(slots) {
        if matches!(def.key, "block_pose" | "bow_pose") && !values.contains_key(def.key) {
            *slot = SettingValue::Bool(old);
        }
    }
}

fn migrate_armor_durability(
    info: &ModInfo,
    values: &Map<String, Value>,
    slots: &mut [SettingValue],
) {
    if values.get("durability").and_then(Value::as_bool) != Some(false) {
        return;
    }
    if let Some((index, _)) = info
        .settings
        .iter()
        .enumerate()
        .find(|(_, def)| def.key == "durability")
    {
        slots[index] = SettingValue::Choice(4);
    }
}

/// A plain folder or file name in the shader packs folder, never a path. The same rule as
/// `mako_render::shader_pack::valid_pack_name`, which a test in mako-client holds this to; this crate does not
/// depend on the renderer.
pub fn valid_pack_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && !name.contains("..")
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

impl ModConfig {
    fn index(id: &str) -> Option<usize> {
        BUILTIN.iter().position(|m| m.id == id)
    }

    /// The theme file applied in the game whose pictures show, if any.
    pub fn theme_file(&self) -> Option<&str> {
        self.theme_file.as_deref()
    }

    /// Keeps a plain `.makotheme` file name (no folders, no hidden files); anything else clears it.
    pub fn set_theme_file(&mut self, name: Option<&str>) {
        self.theme_file = name
            .filter(|name| {
                name.len() <= 128
                    && name.len() > ".makotheme".len()
                    && name.to_ascii_lowercase().ends_with(".makotheme")
                    && !name.starts_with('.')
                    && !name.contains(['/', '\\', ':'])
                    && !name.contains("..")
                    && !name.chars().any(char::is_control)
            })
            .map(str::to_owned);
    }

    pub fn shader_pack(&self) -> Option<&str> {
        self.shader_pack.as_deref()
    }

    /// Keeps a plain folder or file name; anything that could be a path clears it.
    pub fn set_shader_pack(&mut self, name: Option<&str>) {
        self.shader_pack = name.filter(|name| valid_pack_name(name)).map(str::to_owned);
    }

    pub fn from_json(text: &str) -> Result<Self, ConfigError> {
        let root: Value = serde_json::from_str(text)?;
        let root = root.as_object().ok_or(ConfigError::NotObject)?;
        let mut config = Self::default();
        if let Some(theme) = root.get("menu_theme").and_then(Value::as_str) {
            config.menu_theme = MenuTheme::ALL
                .into_iter()
                .find(|preset| preset.name() == theme)
                .unwrap_or_default();
        }
        if let Some(style) = root.get("button_style").and_then(Value::as_str) {
            config.button_style = ButtonStyle::ALL
                .into_iter()
                .find(|preset| preset.name() == style)
                .unwrap_or_default();
        }
        if let Some(key) = root.get("wallpaper").and_then(Value::as_str) {
            config.wallpaper = Wallpaper::from_key(key).unwrap_or_default();
        }
        if let Some(on) = root.get("launcher_theme").and_then(Value::as_bool) {
            config.launcher_theme = on;
        }
        config.set_theme_file(root.get("theme_file").and_then(Value::as_str));
        config.set_shader_pack(root.get("shader_pack").and_then(Value::as_str));
        if let Some(accent) = root
            .get("accent")
            .and_then(Value::as_str)
            .and_then(parse_color)
        {
            config.accent = accent >> 8;
        }
        if let Some(opacity) = root.get("panel_opacity").and_then(Value::as_f64) {
            let opacity = opacity as f32;
            if opacity.is_finite() {
                config.panel_opacity = opacity.clamp(0.0, 1.0);
            }
        }
        if let Some(editor) = root.get("hud_editor").and_then(Value::as_object) {
            let enabled = |key| editor.get(key).and_then(Value::as_bool).unwrap_or(true);
            config.hud_editor = HudEditorSettings {
                blur: enabled("blur"),
                guides: editor
                    .get("guides")
                    .and_then(Value::as_bool)
                    .unwrap_or_else(|| enabled("grid")),
                snap: enabled("snap"),
            };
        }
        if let Some(placed) = root.get("peakstone_hud").and_then(Value::as_object) {
            for (id, entry) in placed {
                if config.peakstone_placements.len() >= MAX_PEAKSTONE_PLACEMENTS {
                    break;
                }
                if let Some(placement) = entry.as_object().and_then(placement_from)
                    && valid_peakstone_id(id)
                {
                    config.peakstone_placements.insert(id.clone(), placement);
                }
            }
        }
        let Some(mods) = root.get("mods").and_then(Value::as_object) else {
            return Ok(config);
        };
        for (info, state) in BUILTIN.iter().zip(&mut config.states) {
            let Some(entry) = mods.get(info.id).and_then(Value::as_object) else {
                continue;
            };
            state.enabled = entry
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            state.favorite = entry
                .get("favorite")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if let Some(values) = entry.get("settings").and_then(Value::as_object) {
                for (def, slot) in info.settings.iter().zip(&mut state.values) {
                    if let Some(value) = values
                        .get(def.key)
                        .and_then(|v| from_json_value(def.kind, v))
                    {
                        *slot = value;
                    }
                }
                if info.id == OLD_ANIMATIONS {
                    migrate_item_positions(info, values, &mut state.values);
                }
                if info.id == crate::ARMOR_STATUS {
                    migrate_armor_durability(info, values, &mut state.values);
                }
            }
            if info.id == NICK_HIDER
                && let Some(text) = entry.get("text").and_then(Value::as_str)
            {
                config.nick_text = clean_nick(text);
            }
            if info.id == CUSTOM_CROSSHAIR {
                config.crosshair_pixels = entry
                    .get("pixels")
                    .and_then(|pixels| {
                        serde_json::from_value::<[u16; CROSSHAIR_GRID]>(pixels.clone()).ok()
                    })
                    .and_then(CrosshairPixels::from_rows);
            }
            if info.movable_hud()
                && let Some(placement) = entry
                    .get("hud")
                    .and_then(Value::as_object)
                    .and_then(placement_from)
            {
                state.placement = Some(placement);
            }
        }
        Ok(config)
    }

    pub fn to_json(&self) -> String {
        let mut mods = Map::new();
        for (info, state) in BUILTIN.iter().zip(&self.states) {
            let mut entry = Map::new();
            entry.insert("enabled".into(), Value::Bool(state.enabled));
            if state.favorite {
                entry.insert("favorite".into(), Value::Bool(true));
            }
            let settings: Map<String, Value> = info
                .settings
                .iter()
                .zip(&state.values)
                .map(|(def, value)| (def.key.to_string(), to_json_value(def.kind, *value)))
                .collect();
            entry.insert("settings".into(), Value::Object(settings));
            if info.id == CUSTOM_CROSSHAIR
                && let Some(pixels) = self.crosshair_pixels
            {
                entry.insert("pixels".into(), Value::from(pixels.rows().as_slice()));
            }
            if info.id == NICK_HIDER {
                entry.insert("text".into(), Value::from(self.nick_text.as_str()));
            }
            if let Some(p) = state.placement {
                entry.insert("hud".into(), placement_to(p));
            }
            mods.insert(info.id.to_string(), Value::Object(entry));
        }
        let mut root = Map::new();
        root.insert("version".into(), Value::from(VERSION));
        root.insert("menu_theme".into(), Value::from(self.menu_theme.name()));
        root.insert("button_style".into(), Value::from(self.button_style.name()));
        root.insert("wallpaper".into(), Value::from(self.wallpaper.key()));
        root.insert("launcher_theme".into(), Value::from(self.launcher_theme));
        if let Some(file) = &self.theme_file {
            root.insert("theme_file".into(), Value::from(file.as_str()));
        }
        if let Some(pack) = &self.shader_pack {
            root.insert("shader_pack".into(), Value::from(pack.as_str()));
        }
        root.insert(
            "accent".into(),
            Value::from(format!("#{:06x}", self.accent & 0xff_ffff)),
        );
        if let Some(n) = serde_json::Number::from_f64(f64::from(self.panel_opacity)) {
            root.insert("panel_opacity".into(), Value::Number(n));
        }
        root.insert(
            "hud_editor".into(),
            serde_json::json!({
                "blur": self.hud_editor.blur,
                "guides": self.hud_editor.guides,
                "snap": self.hud_editor.snap,
            }),
        );
        root.insert("mods".into(), Value::Object(mods));
        if !self.peakstone_placements.is_empty() {
            let placed: Map<String, Value> = self
                .peakstone_placements
                .iter()
                .map(|(id, p)| (id.clone(), placement_to(*p)))
                .collect();
            root.insert("peakstone_hud".into(), Value::Object(placed));
        }
        serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default()
    }

    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error.into()),
        };
        let mut text = String::new();
        file.take(MAX_CONFIG_BYTES + 1).read_to_string(&mut text)?;
        if text.len() as u64 > MAX_CONFIG_BYTES {
            return Err(ConfigError::TooLarge);
        }
        Self::from_json(&text)
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        write_atomically(path, self.to_json().as_bytes())
    }

    pub fn enabled(&self, id: &str) -> bool {
        Self::index(id).is_some_and(|i| self.states[i].enabled)
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        if let Some(i) = Self::index(id) {
            self.states[i].enabled = enabled;
        }
    }

    pub fn favorite(&self, id: &str) -> bool {
        Self::index(id).is_some_and(|i| self.states[i].favorite)
    }

    pub fn set_favorite(&mut self, id: &str, favorite: bool) {
        if let Some(i) = Self::index(id) {
            self.states[i].favorite = favorite;
        }
    }

    pub fn value(&self, id: &str, key: &str) -> Option<SettingValue> {
        let i = Self::index(id)?;
        let (slot, _) = BUILTIN[i].setting(key)?;
        self.states[i].values.get(slot).copied()
    }

    pub fn flag(&self, id: &str, key: &str) -> bool {
        matches!(self.value(id, key), Some(SettingValue::Bool(true)))
    }

    pub fn choice(&self, id: &str, key: &str) -> usize {
        match self.value(id, key) {
            Some(SettingValue::Choice(i)) => i,
            _ => 0,
        }
    }

    pub fn key(&self, id: &str, key: &str) -> KeyBind {
        match self.value(id, key) {
            Some(SettingValue::Key(bind)) => bind,
            _ => KeyBind::NONE,
        }
    }

    pub fn color(&self, id: &str, key: &str) -> u32 {
        match self.value(id, key) {
            Some(SettingValue::Color(c)) => c,
            _ => 0xffffffff,
        }
    }

    /// The player has not changed this setting from its default, so a theme may colour it instead.
    pub fn is_default(&self, id: &str, key: &str) -> bool {
        let Some(i) = Self::index(id) else {
            return true;
        };
        let Some((slot, def)) = BUILTIN[i].setting(key) else {
            return true;
        };
        self.states[i].values[slot] == default_value(def.kind)
    }

    pub fn set_value(&mut self, id: &str, key: &str, value: SettingValue) -> bool {
        let Some(i) = Self::index(id) else {
            return false;
        };
        let Some((slot, def)) = BUILTIN[i].setting(key) else {
            return false;
        };
        let Some(value) = validate(def.kind, value) else {
            return false;
        };
        self.states[i].values[slot] = value;
        true
    }

    pub fn placement(&self, id: &str) -> Option<Placement> {
        if let Some(mod_id) = id.strip_prefix(PEAKSTONE_PREFIX) {
            return self.peakstone_placements.get(mod_id).copied();
        }
        let i = Self::index(id)?;
        let default = BUILTIN[i].hud.map(|(x, y)| {
            let scale = DEFAULT_SCALE
                .iter()
                .find(|(known, _)| *known == id)
                .map_or(1.0, |(_, scale)| *scale);
            let y = self.bottom_anchor(id).unwrap_or(y);
            Placement { x, y, scale }
        });
        self.states[i].placement.or(default)
    }

    fn bottom_anchor(&self, id: &str) -> Option<f32> {
        let (_, lift) = FROM_BOTTOM.iter().find(|(known, _)| *known == id)?;
        let height = self.gui_height.0;
        if !height.is_finite() || height <= TEXT_LINE + 2.0 * HUD_MARGIN {
            return None;
        }
        let room = height - TEXT_LINE - 2.0 * HUD_MARGIN;
        Some(((height - lift - HUD_MARGIN) / room).clamp(0.0, 1.0))
    }

    pub fn set_placement(&mut self, id: &str, placement: Option<Placement>) {
        if let Some(mod_id) = id.strip_prefix(PEAKSTONE_PREFIX) {
            match placement {
                Some(p) if valid_peakstone_id(mod_id) => {
                    if self.peakstone_placements.len() < MAX_PEAKSTONE_PLACEMENTS
                        || self.peakstone_placements.contains_key(mod_id)
                    {
                        self.peakstone_placements
                            .insert(mod_id.to_string(), p.clamped());
                    }
                }
                Some(_) => {}
                None => {
                    self.peakstone_placements.remove(mod_id);
                }
            }
            return;
        }
        if let Some(i) = Self::index(id)
            && BUILTIN[i].movable_hud()
        {
            self.states[i].placement = placement.map(Placement::clamped);
        }
    }

    pub fn saved_placement(&self, id: &str) -> Option<Placement> {
        if let Some(mod_id) = id.strip_prefix(PEAKSTONE_PREFIX) {
            return self.peakstone_placements.get(mod_id).copied();
        }
        self.states[Self::index(id)?].placement
    }

    pub(crate) fn peakstone_placements(&self) -> impl Iterator<Item = (&str, Placement)> {
        self.peakstone_placements
            .iter()
            .map(|(id, placement)| (id.as_str(), *placement))
    }

    pub fn clear_peakstone_placements(&mut self) {
        self.peakstone_placements.clear();
    }

    pub fn reset(&mut self, id: &str) {
        if id == CUSTOM_CROSSHAIR {
            self.crosshair_pixels = None;
        }
        if id == NICK_HIDER {
            self.nick_text = DEFAULT_NICK.to_string();
        }
        if id == crate::SHADERS {
            self.shader_pack = None;
        }
        if let Some(i) = Self::index(id) {
            let State {
                enabled, favorite, ..
            } = self.states[i];
            self.states[i] = State::new(&BUILTIN[i]);
            self.states[i].enabled = enabled;
            self.states[i].favorite = favorite;
        }
    }

    pub fn crosshair_pixels(&self) -> Option<CrosshairPixels> {
        self.crosshair_pixels
    }

    pub fn set_crosshair_pixels(&mut self, pixels: Option<CrosshairPixels>) {
        self.crosshair_pixels = pixels;
    }

    pub fn nick_text(&self) -> &str {
        &self.nick_text
    }

    pub fn set_nick_text(&mut self, text: &str) {
        self.nick_text = clean_nick(&ampersand_to_codes(text));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn server_hud_mods_save_editor_placements() {
        let mut config = ModConfig::default();
        let placed = Placement {
            x: 0.25,
            y: 0.75,
            scale: 1.25,
        };
        for id in [crate::BOSS_BAR, crate::SCOREBOARD] {
            assert!(!config.enabled(id));
            config.set_placement(id, Some(placed));
            assert_eq!(config.placement(id), Some(placed));
            assert_eq!(config.saved_placement(id), Some(placed));
        }
        assert_eq!(ModConfig::from_json(&config.to_json()).unwrap(), config);
    }

    #[test]
    fn saved_placement_covers_peakstone_ids_and_ignores_defaults() {
        let mut config = ModConfig::default();
        assert_eq!(config.saved_placement(crate::BOSS_BAR), None);
        assert_eq!(config.saved_placement(crate::ACTION_BAR), None);
        assert!(config.placement(crate::ACTION_BAR).is_some());
        let placed = Placement {
            x: 0.5,
            y: 0.5,
            scale: 1.0,
        };
        config.set_placement("peakstone:nether-coords", Some(placed));
        assert_eq!(
            config.saved_placement("peakstone:nether-coords"),
            Some(placed)
        );
    }

    #[test]
    fn peakstone_placements_round_trip_and_reject_bad_entries() {
        let mut config = ModConfig::default();
        let id = "peakstone:nether-coords";
        assert_eq!(config.placement(id), None);
        let placed = Placement {
            x: 0.25,
            y: 0.75,
            scale: 1.5,
        };
        config.set_placement(id, Some(placed));
        config.set_placement(
            "peakstone:Bad Id",
            Some(Placement {
                x: 0.5,
                y: 0.5,
                scale: 1.0,
            }),
        );
        assert_eq!(config.placement(id), Some(placed));
        assert_eq!(config.placement("peakstone:Bad Id"), None);
        let loaded = ModConfig::from_json(&config.to_json()).unwrap();
        assert_eq!(loaded, config);

        let json = r#"{"peakstone_hud":{"a-mod":{"x":2,"y":-1,"scale":9},"BAD":{"x":0,"y":0},"no-y":{"x":0},"x":[]}}"#;
        let loaded = ModConfig::from_json(json).unwrap();
        assert_eq!(
            loaded.placement("peakstone:a-mod"),
            Some(Placement {
                x: 1.0,
                y: 0.0,
                scale: Placement::MAX_SCALE,
            })
        );
        for missing in ["peakstone:BAD", "peakstone:no-y", "peakstone:x"] {
            assert_eq!(loaded.placement(missing), None);
        }

        config.set_placement(id, None);
        assert_eq!(config.placement(id), None);
        config.set_placement(id, Some(placed));
        config.clear_peakstone_placements();
        assert_eq!(config, ModConfig::default());
    }

    #[test]
    fn crosshair_drawing_round_trips_and_rejects_out_of_bounds_bits() {
        let mut config = ModConfig::default();
        let mut pixels = CrosshairPixels::EMPTY;
        pixels.set(14, 14, true);
        config.set_crosshair_pixels(Some(pixels));
        assert_eq!(ModConfig::from_json(&config.to_json()).unwrap(), config);
        for data in ["[65535,0,0,0,0,0,0,0,0,0,0,0,0,0,0]", "[0]", "null"] {
            let json = format!(r#"{{"mods":{{"custom_crosshair":{{"pixels":{data}}}}}}}"#);
            assert_eq!(
                ModConfig::from_json(&json).unwrap().crosshair_pixels(),
                None
            );
        }
    }

    #[test]
    fn old_crosshair_settings_keep_their_meaning_and_new_ones_default() {
        let json = r#"{"mods":{"custom_crosshair":{"enabled":true,"settings":{"shape":"Gapped cross","size":8,"color":"Yellow","thickness":2,"gap":3,"outline":true}}}}"#;
        let config = ModConfig::from_json(json).unwrap();
        let id = CUSTOM_CROSSHAIR;
        assert_eq!(config.choice(id, "shape"), 1);
        assert_eq!(config.choice(id, "color"), 4);
        assert!(config.flag(id, "outline"));
        assert_eq!(config.value(id, "size"), Some(SettingValue::Number(8.0)));
        assert_eq!(config.value(id, "gap"), Some(SettingValue::Number(3.0)));
        assert_eq!(
            config.value(id, "opacity"),
            Some(SettingValue::Number(100.0))
        );
        assert_eq!(config.value(id, "scale"), Some(SettingValue::Number(1.0)));
        assert_eq!(config.color(id, "custom_color"), 0xffffffff);
        assert_eq!(config.color(id, "outline_color"), 0x000000ff);
        assert_eq!(config.color(id, "highlight_color"), 0xff5555ff);
        for key in [
            "dot",
            "vanilla_blend",
            "third_person",
            "hide_in_chat",
            "hide_spectator",
            "highlight",
            "fixed_scale",
        ] {
            assert!(!config.flag(id, key), "{key}");
        }
    }

    #[test]
    fn new_crosshair_settings_round_trip_and_clamp() {
        let id = CUSTOM_CROSSHAIR;
        let mut config = ModConfig::default();
        assert!(config.set_value(id, "shape", SettingValue::Choice(9)));
        assert!(!config.set_value(id, "shape", SettingValue::Choice(10)));
        assert!(config.set_value(id, "color", SettingValue::Choice(5)));
        assert!(!config.set_value(id, "color", SettingValue::Choice(6)));
        assert!(config.set_value(id, "custom_color", SettingValue::Color(0x33669900)));
        assert_eq!(config.color(id, "custom_color"), 0x336699ff);
        assert!(config.set_value(id, "opacity", SettingValue::Number(500.0)));
        assert_eq!(
            config.value(id, "opacity"),
            Some(SettingValue::Number(100.0))
        );
        assert!(config.set_value(id, "opacity", SettingValue::Number(0.0)));
        assert_eq!(
            config.value(id, "opacity"),
            Some(SettingValue::Number(10.0))
        );
        assert!(config.set_value(id, "scale", SettingValue::Number(2.3)));
        assert_eq!(config.value(id, "scale"), Some(SettingValue::Number(2.25)));
        assert!(config.set_value(id, "outline_thickness", SettingValue::Number(1.5)));
        assert!(config.set_value(id, "vanilla_blend", SettingValue::Bool(true)));
        assert!(config.set_value(id, "highlight", SettingValue::Bool(true)));
        let loaded = ModConfig::from_json(&config.to_json()).unwrap();
        assert_eq!(loaded, config);
        assert_eq!(loaded.choice(id, "shape"), 9);
        assert!(loaded.flag(id, "vanilla_blend"));
    }

    #[test]
    fn nick_text_takes_ampersand_codes_and_keeps_the_limit() {
        let mut config = ModConfig::default();
        assert_eq!(config.nick_text(), DEFAULT_NICK);
        config.set_nick_text("&cRed &lname");
        assert_eq!(config.nick_text(), "§cRed §lname");
        let loaded = ModConfig::from_json(&config.to_json()).unwrap();
        assert_eq!(loaded.nick_text(), "§cRed §lname");
        config.set_nick_text(&"x".repeat(40));
        assert_eq!(config.nick_text().chars().count(), MAX_NICK_CHARS);
        config.set_nick_text("   ");
        assert_eq!(config.nick_text(), DEFAULT_NICK);
    }

    #[test]
    fn nick_text_from_the_settings_file_is_cleaned() {
        let json = r#"{"mods":{"nick_hider":{"text":"§zA§cB§r"}}}"#;
        let config = ModConfig::from_json(json).unwrap();
        assert_eq!(config.nick_text(), "A§cB§r");
    }

    #[test]
    fn defaults_are_all_off_with_catalog_settings() {
        let config = ModConfig::default();
        for info in BUILTIN {
            assert!(!config.enabled(info.id));
        }
        assert!(config.flag(crate::KEYSTROKES, "mouse"));
        assert!(!config.flag(crate::KEYSTROKES, "mouse_cps"));
        assert_eq!(
            config.key(crate::FREELOOK, "key"),
            KeyBind::single(crate::keys::LEFT_ALT)
        );
        assert_eq!(
            config.key(crate::ZOOM, "key"),
            KeyBind::single(crate::keys::KEY_C)
        );
        assert_eq!(config.accent, DEFAULT_ACCENT);
        assert_eq!(config.panel_opacity, 0.0);
        assert_eq!(config.color(crate::FPS, "text_color"), 0xffffffff);
        assert!(!config.flag(crate::FPS, "border"));
        assert!(!config.flag(crate::ARMOR_STATUS, "background"));
        assert_eq!(
            config.placement(crate::FPS),
            Some(Placement {
                x: 0.0,
                y: 0.0,
                scale: 1.0
            })
        );
        assert_eq!(config.placement(crate::FREELOOK), None);
    }

    #[test]
    fn wallpapers_follow_the_theme_and_map_to_indices() {
        assert_eq!(
            Wallpaper::Theme.picture(MenuTheme::Default),
            Some("graphite")
        );
        assert_eq!(Wallpaper::Theme.picture(MenuTheme::Sakura), Some("sakura"));
        assert_eq!(Wallpaper::Theme.picture(MenuTheme::Autumn), Some("autumn"));
        assert_eq!(Wallpaper::Theme.picture(MenuTheme::Winter), Some("winter"));
        assert_eq!(Wallpaper::Off.picture(MenuTheme::Sakura), None);
        let graphite = Wallpaper::from_key("graphite").unwrap();
        assert_eq!(graphite.picture(MenuTheme::Sakura), Some("graphite"));
        assert_eq!(graphite.label(), "Graphite");
        assert_eq!(
            Wallpaper::from_index(Wallpaper::COUNT - 1),
            Wallpaper::Picture(3)
        );
        assert_eq!(Wallpaper::from_index(Wallpaper::COUNT), Wallpaper::Theme);
        assert_eq!(Wallpaper::Picture(3).index(), Wallpaper::COUNT - 1);
        for removed in ["aurora", "obsidian", "moonless-coast"] {
            let text = format!("{{\"wallpaper\": \"{removed}\"}}");
            let config = ModConfig::from_json(&text).unwrap();
            assert_eq!(config.wallpaper, Wallpaper::Theme, "{removed}");
        }
        assert_eq!(Wallpaper::from_key("panorama"), Some(Wallpaper::Panorama));
        assert_eq!(Wallpaper::Panorama.key(), "panorama");
        assert_eq!(Wallpaper::Panorama.label(), "Panorama");
        assert_eq!(Wallpaper::from_index(2), Wallpaper::Panorama);
        assert_eq!(Wallpaper::Panorama.index(), 2);
        assert_eq!(Wallpaper::Panorama.picture(MenuTheme::Default), None);
        for theme in MenuTheme::ALL {
            assert!(
                Wallpaper::Theme.picture(theme).is_some(),
                "{}",
                theme.name()
            );
        }
        assert_eq!(Wallpaper::from_key("missing"), None);
    }

    #[test]
    fn the_action_bar_default_sits_72_units_above_the_bottom_at_every_height() {
        let mut config = ModConfig::default();
        for height in [240.0_f32, 270.0, 360.0, 540.0] {
            config.gui_height = GuiHeight(height);
            let placement = config.placement(crate::ACTION_BAR).unwrap();
            let room = height - TEXT_LINE - 2.0 * HUD_MARGIN;
            let top = HUD_MARGIN + placement.y * room;
            assert!((top - (height - 72.0)).abs() < 1e-3, "{height}: {top}");
            assert_eq!((placement.x, placement.scale), (0.5, 1.0));
        }
        config.gui_height = GuiHeight(0.0);
        assert_eq!(config.placement(crate::ACTION_BAR).unwrap().y, 0.73);
        config.set_placement(
            crate::ACTION_BAR,
            Some(Placement {
                x: 0.1,
                y: 0.2,
                scale: 1.0,
            }),
        );
        config.gui_height = GuiHeight(360.0);
        assert_eq!(config.placement(crate::ACTION_BAR).unwrap().y, 0.2);
    }

    #[test]
    fn the_inventory_hud_starts_small_and_other_huds_start_at_full_size() {
        let config = ModConfig::default();
        assert_eq!(config.placement(crate::INVENTORY_HUD).unwrap().scale, 0.6);
        assert_eq!(config.placement(crate::FPS).unwrap().scale, 1.0);
    }
    #[test]
    fn panorama_wallpaper_round_trips_and_old_configs_keep_loading() {
        let config = ModConfig {
            wallpaper: Wallpaper::Panorama,
            ..Default::default()
        };
        let text = config.to_json();
        assert!(text.contains("\"wallpaper\": \"panorama\""));
        assert_eq!(ModConfig::from_json(&text).unwrap(), config);
        let old_picture = ModConfig::from_json(r#"{"version":1,"wallpaper":"graphite"}"#).unwrap();
        assert_eq!(old_picture.wallpaper, Wallpaper::Picture(0));
        let old_theme = ModConfig::from_json(r#"{"version":1,"wallpaper":"theme"}"#).unwrap();
        assert_eq!(old_theme.wallpaper, Wallpaper::Theme);
        let old_none = ModConfig::from_json(r#"{"version":1,"wallpaper":"none"}"#).unwrap();
        assert_eq!(old_none.wallpaper, Wallpaper::Off);
    }

    #[test]
    fn old_theme_names_fall_back_to_default() {
        for name in [
            "Graphite", "Ocean", "Matcha", "Lavender", "Ember", "missing",
        ] {
            let text = format!("{{\"menu_theme\": \"{name}\"}}");
            let config = ModConfig::from_json(&text).unwrap();
            assert_eq!(config.menu_theme, MenuTheme::Default, "{name}");
        }
        let config = ModConfig::from_json("{\"menu_theme\": \"Sakura\"}").unwrap();
        assert_eq!(config.menu_theme, MenuTheme::Sakura);
    }

    #[test]
    fn an_applied_theme_file_is_kept_by_plain_name_only() {
        let mut config = ModConfig::default();
        assert_eq!(config.theme_file(), None);
        config.set_theme_file(Some("My theme 2.makotheme"));
        assert_eq!(config.theme_file(), Some("My theme 2.makotheme"));
        let read = ModConfig::from_json(&config.to_json()).unwrap();
        assert_eq!(read.theme_file(), Some("My theme 2.makotheme"));
        for bad in [
            "../x.makotheme",
            "a/b.makotheme",
            "a\\b.makotheme",
            ".makotheme",
            "x.txt",
            "",
        ] {
            config.set_theme_file(Some(bad));
            assert_eq!(config.theme_file(), None, "{bad}");
        }
    }

    #[test]
    fn a_shader_pack_is_kept_by_plain_name_only() {
        let mut config = ModConfig::default();
        assert_eq!(config.shader_pack(), None);
        for good in ["Glow v1.2.zip", "my pack"] {
            config.set_shader_pack(Some(good));
            assert_eq!(config.shader_pack(), Some(good));
            let read = ModConfig::from_json(&config.to_json()).unwrap();
            assert_eq!(read.shader_pack(), Some(good));
        }
        for bad in ["", ".", "..", "../x", "a/b", "a\\b", "a\0b", "C:x"] {
            config.set_shader_pack(Some("good"));
            config.set_shader_pack(Some(bad));
            assert_eq!(config.shader_pack(), None, "{bad:?}");
        }
        let read = ModConfig::from_json(r#"{"shader_pack": "../../etc"}"#).unwrap();
        assert_eq!(read.shader_pack(), None);
        config.set_shader_pack(Some("good"));
        config.reset(crate::SHADERS);
        assert_eq!(config.shader_pack(), None);
    }

    #[test]
    fn launcher_theme_is_on_by_default_and_saved() {
        assert!(ModConfig::default().launcher_theme);
        let off = ModConfig::from_json("{\"launcher_theme\": false}").unwrap();
        assert!(!off.launcher_theme);
        assert!(!ModConfig::from_json(&off.to_json()).unwrap().launcher_theme);
        assert!(
            ModConfig::from_json("{\"launcher_theme\": 1}")
                .unwrap()
                .launcher_theme
        );
    }

    #[test]
    fn button_style_defaults_to_vanilla_and_rejects_unknown_names() {
        assert_eq!(ModConfig::default().button_style, ButtonStyle::Vanilla);
        let modern = ModConfig::from_json("{\"button_style\": \"Modern\"}").unwrap();
        assert_eq!(modern.button_style, ButtonStyle::Modern);
        for text in [
            "{\"button_style\": \"Glass\"}",
            "{\"button_style\": 3}",
            "{}",
        ] {
            let config = ModConfig::from_json(text).unwrap();
            assert_eq!(config.button_style, ButtonStyle::Vanilla, "{text}");
        }
        let text = modern.to_json();
        assert!(text.contains("\"button_style\": \"Modern\""));
        assert_eq!(ModConfig::from_json(&text).unwrap(), modern);
    }

    #[test]
    fn round_trips_through_json() {
        let mut config = ModConfig::default();
        config.hud_editor.blur = false;
        config.hud_editor.snap = false;
        config.hud_editor.guides = false;
        config.menu_theme = MenuTheme::Sakura;
        config.wallpaper = Wallpaper::Off;
        config.accent = 0x3b82f6;
        config.panel_opacity = 0.5;
        assert!(config.set_value(crate::FPS, "text_color", SettingValue::Color(0x12345600)));
        assert_eq!(config.color(crate::FPS, "text_color"), 0x123456ff);
        assert!(config.set_value(crate::FPS, "border_color", SettingValue::Color(0xabcdef40)));
        assert!(config.set_value(
            crate::ZOOM,
            "key",
            SettingValue::Key(KeyBind::combo(
                crate::keys::LEFT_CONTROL,
                crate::keys::KEY_V
            ))
        ));
        config.set_enabled(crate::FPS, true);
        config.set_enabled(crate::FREELOOK, true);
        config.set_favorite(crate::ZOOM, true);
        assert!(config.set_value(crate::FREELOOK, "mode", SettingValue::Choice(1)));
        assert!(config.set_value(crate::FPS, "background", SettingValue::Bool(false)));
        config.set_placement(
            crate::FPS,
            Some(Placement {
                x: 0.5,
                y: 0.25,
                scale: 1.5,
            }),
        );
        let text = config.to_json();
        assert!(text.contains("\"mode\": \"Toggle\""));
        assert!(text.contains("\"border_color\": \"#abcdef40\""));
        assert!(text.contains("\"accent\": \"#3b82f6\""));
        assert_eq!(ModConfig::from_json(&text).unwrap(), config);
    }

    #[test]
    fn old_zoom_settings_keep_the_binding_and_get_new_defaults() {
        let mut config = ModConfig::from_json(
            r#"{"version":1,"mods":{"zoom":{"enabled":true,"settings":{"key":"Mouse 4"}}}}"#,
        )
        .unwrap();
        let id = crate::ZOOM;
        assert!(config.enabled(id));
        assert_eq!(
            config.key(id, "key"),
            KeyBind::single(crate::keys::MOUSE_BASE + 3)
        );
        assert_eq!(
            config.value(id, "fov_percent"),
            Some(SettingValue::Number(35.0))
        );
        assert!(config.flag(id, "scroll"));
        assert!(config.flag(id, "smooth"));
        assert!(config.set_value(id, "fov_percent", SettingValue::Number(22.0)));
        assert_eq!(
            config.value(id, "fov_percent"),
            Some(SettingValue::Number(20.0))
        );
        assert!(config.set_value(id, "scroll", SettingValue::Bool(false)));
        assert!(config.set_value(id, "smooth", SettingValue::Bool(false)));
        assert_eq!(ModConfig::from_json(&config.to_json()).unwrap(), config);
    }

    #[test]
    fn broken_values_fall_back_to_defaults() {
        let text = r#"{
            "version": 1,
            "mods": {
                "fps": {"enabled": "yes", "settings": {"background": 3}, "hud": {"x": 9, "y": -2, "scale": 40}},
                "freelook": {"enabled": true, "settings": {"key": "F13", "mode": "Toggle"}, "hud": {"x": 0.1, "y": 0.1}},
                "reach": {"enabled": true},
                "cps": [1, 2, 3]
            }
        }"#;
        let config = ModConfig::from_json(text).unwrap();
        assert!(!config.enabled(crate::FPS));
        assert!(config.flag(crate::FPS, "background"));
        assert_eq!(
            config.placement(crate::FPS),
            Some(Placement {
                x: 1.0,
                y: 0.0,
                scale: Placement::MAX_SCALE
            })
        );
        assert!(config.enabled(crate::FREELOOK));
        assert_eq!(
            config.key(crate::FREELOOK, "key"),
            KeyBind::single(crate::keys::LEFT_ALT)
        );
        assert_eq!(config.choice(crate::FREELOOK, "mode"), 1);
        assert_eq!(config.placement(crate::FREELOOK), None);
        assert!(!config.enabled("reach"));
        assert!(ModConfig::from_json("[1]").is_err());
        assert!(ModConfig::from_json("{oops").is_err());
        assert_eq!(ModConfig::from_json("{}").unwrap(), ModConfig::default());
    }

    #[test]
    fn rejects_values_of_the_wrong_kind() {
        let mut config = ModConfig::default();
        assert!(!config.set_value(crate::FPS, "background", SettingValue::Number(1.0)));
        assert!(!config.set_value(crate::FREELOOK, "key", SettingValue::Choice(99)));
        assert!(!config.set_value(crate::FPS, "text_color", SettingValue::Bool(true)));
        assert_eq!(parse_color("#12345g"), None);
        assert_eq!(parse_color("123456"), None);
        assert_eq!(parse_color("#+1234567"), None);
        assert_eq!(parse_color("#abcdef"), Some(0xabcdefff));
        assert!(!config.set_value(crate::FPS, "missing", SettingValue::Bool(true)));
        assert!(!config.set_value("reach", "x", SettingValue::Bool(true)));
        config.set_placement(
            crate::FREELOOK,
            Some(Placement {
                x: 0.5,
                y: 0.5,
                scale: 1.0,
            }),
        );
        assert_eq!(config.placement(crate::FREELOOK), None);
    }

    #[test]
    fn saves_atomically_and_refuses_huge_files() {
        let dir = std::env::temp_dir().join(format!("mako-mods-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("mods").join("player.json");
        assert_eq!(ModConfig::load(&path).unwrap(), ModConfig::default());
        let mut config = ModConfig::default();
        config.set_enabled(crate::CPS, true);
        config.save(&path).unwrap();
        assert_eq!(ModConfig::load(&path).unwrap(), config);
        assert!(!path.with_extension("json.tmp").exists());
        std::fs::write(&path, vec![b' '; MAX_CONFIG_BYTES as usize + 10]).unwrap();
        assert!(matches!(ModConfig::load(&path), Err(ConfigError::TooLarge)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reset_keeps_the_enabled_state_and_favorite() {
        let mut config = ModConfig::default();
        config.set_enabled(crate::CPS, true);
        config.set_value(crate::CPS, "right", SettingValue::Bool(false));
        config.set_placement(
            crate::CPS,
            Some(Placement {
                x: 0.3,
                y: 0.3,
                scale: 1.0,
            }),
        );
        config.set_favorite(crate::CPS, true);
        config.reset(crate::CPS);
        assert!(config.enabled(crate::CPS));
        assert!(config.favorite(crate::CPS));
        assert!(config.flag(crate::CPS, "right"));
        assert_eq!(config.placement(crate::CPS).map(|p| p.x), Some(0.0));
    }

    #[test]
    fn a_setting_is_default_until_the_player_changes_it() {
        let mut config = ModConfig::default();
        assert!(config.is_default(crate::FPS, "text_color"));
        assert!(config.set_value(crate::FPS, "text_color", SettingValue::Color(0x12345600)));
        assert!(!config.is_default(crate::FPS, "text_color"));
        assert!(config.is_default(crate::FPS, "background_color"));
    }

    #[test]
    fn old_item_positions_setting_carries_over_to_the_split_poses() {
        let text = |settings: &str| {
            format!(
                r#"{{"version":1,"mods":{{"old_animations":{{"enabled":true,"settings":{settings}}}}}}}"#
            )
        };
        let off = ModConfig::from_json(&text(r#"{"first_person_items":false}"#)).unwrap();
        for key in ["block_pose", "bow_pose", "first_person_items"] {
            assert!(!off.flag(OLD_ANIMATIONS, key), "{key}");
        }
        let mixed =
            ModConfig::from_json(&text(r#"{"first_person_items":false,"bow_pose":true}"#)).unwrap();
        assert!(mixed.flag(OLD_ANIMATIONS, "bow_pose"));
        assert!(!mixed.flag(OLD_ANIMATIONS, "block_pose"));
        let fresh = ModConfig::from_json(&text("{}")).unwrap();
        assert!(fresh.flag(OLD_ANIMATIONS, "block_pose") && fresh.flag(OLD_ANIMATIONS, "bow_pose"));
    }
}
