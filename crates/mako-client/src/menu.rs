use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use mako_assets::{Image, MinecraftDir};
use mako_auth::channel::{AccountInfo, AddProgress, MAX_LISTED_ACCOUNTS};
use mako_integrated_server::Saves;
use mako_mods::ButtonStyle;
use mako_protocol::ProtocolVersion;
use mako_render::{Renderer, Ui, Weight, rgb, rgba};
use mako_world::SkinModel;
use serde::{Deserialize, Serialize};
use winit::keyboard::KeyCode;

use crate::chat::{self, Span, Translations};
use crate::chat_view::{draw_tooltip, draw_tooltip_above};
use crate::coin_pill;
use crate::coins;
use crate::favicon;
use crate::font::{BitmapFont, LINE};
use crate::hud::icon;
use crate::lan::{self, Discovery};
use crate::menu_theme::Palette;
use crate::mod_menu::{Glyph, glyph_icon};
use crate::net::Target;
use crate::profile_chip::{self, Profile};
use crate::scoreboard_ui::ping_icon;
use crate::text::{draw_spans, spans_width, wrap_spans};
use crate::widgets::{self, BUTTON_H, FIELD_H, Field, List, Rect, background, dim};
use crate::world_screen::{Outcome, WorldScreen};
use mako_inventory::text_edit::Clipboard;

const PING_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_SERVERS: usize = 64;
const MAX_NAME: usize = 32;
const MAX_ADDRESS: usize = 128;
const ROW_H: f32 = 36.0;
const LIST_W: f32 = 305.0;
const ICON: f32 = 32.0;
const ICON_X: f32 = 3.0;
const TEXT_X: f32 = 38.0;
const DRAG_START: f32 = 4.0;
const DEFAULT_ICON: &str = "";
const UNKNOWN_SERVER: &str = "assets/minecraft/textures/misc/unknown_server.png";
const GRAY: u32 = 0xa0a0a0;
const DARK_GRAY: u32 = 0x808080;
const RED: u32 = 0xff5555;
const DARK_RED: u32 = 0xaa0000;
const MOTD_Y: f32 = 12.0;
const MOTD_LINES: usize = 2;
const COUNT_GAP: f32 = 10.0;
const PING_ICON_FROM_RIGHT: f32 = 8.0;
const PING_ICON_W: f32 = 10.0;
const PING_ICON_H: f32 = 8.0;
const WHITE: u32 = 0xffffff;
const OFFER_BANNER_H: f32 = BUTTON_H + 4.0;
const OFFER_IMPORT_W: f32 = 90.0;
const OFFER_LATER_W: f32 = 50.0;
const OFFER_MARGIN: f32 = 6.0;
const SAFE_LINE_H: f32 = 10.0;
const SAFE_PAD: f32 = 8.0;
const SAFE_PANEL_W: f32 = 260.0;
const SAFE_BUTTON_W: f32 = 80.0;
const ACCOUNT_ROWS_Y: f32 = 48.0;
const ACCOUNT_ROW_STEP: f32 = BUTTON_H + 4.0;
const ACCOUNT_FOOTER: f32 = 28.0;
const ACCOUNT_STATUS_LINES: usize = 3;
const ACCOUNT_REMOVE_W: f32 = BUTTON_H;
const ACCOUNT_HEAD: f32 = 16.0;
const CROSS: i32 = 7;
const YES_NO_W: f32 = 150.0;
const YELLOW: u32 = 0xffff55;
const COIN_TOAST_FOR: Duration = Duration::from_secs(5);
const PROFILE_GAP: f32 = 6.0;
const MAIN_RADIUS: f32 = 5.0;
const BAR_MARGIN: f32 = 12.0;
const LOGO_SIZE: f32 = 26.0;
const LOGO_GAP: f32 = 16.0;
const LABEL_SIZE: f32 = 8.0;
const NOTE_SIZE: f32 = 5.5;
const TIP_SIZE: f32 = 6.0;
const DANGER: u32 = 0xe5484d;
const BAR: [(&str, Action); 4] = [
    ("Mods", Action::Mods),
    ("Locker", Action::Locker),
    ("Options", Action::Options),
    ("Quit Game", Action::Quit),
];

#[derive(Debug, Clone, Copy)]
struct TitleMetrics {
    width: f32,
    height: f32,
    gap: f32,
    icon: f32,
    icon_gap: f32,
}

const MODERN_METRICS: TitleMetrics = TitleMetrics {
    width: 230.0,
    height: 26.0,
    gap: 6.0,
    icon: 24.0,
    icon_gap: 8.0,
};

const VANILLA_METRICS: TitleMetrics = TitleMetrics {
    width: 200.0,
    height: BUTTON_H,
    gap: 4.0,
    icon: BUTTON_H,
    icon_gap: 4.0,
};

struct TitleLayout {
    width: f32,
    logo_top: f32,
    logo_size: f32,
    buttons_top: f32,
    bar_top: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackMode {
    #[default]
    Prompt,
    Enabled,
    Disabled,
}

impl PackMode {
    fn next(self) -> Self {
        match self {
            Self::Prompt => Self::Enabled,
            Self::Enabled => Self::Disabled,
            Self::Disabled => Self::Prompt,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Prompt => "Prompt",
            Self::Enabled => "Enabled",
            Self::Disabled => "Disabled",
        }
    }

    fn is_prompt(&self) -> bool {
        *self == Self::Prompt
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerEntry {
    pub name: String,
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "PackMode::is_prompt")]
    pub packs: PackMode,
}

pub use mako_mods::config_dir;

pub fn singleplayer_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("singleplayer"))
}

pub fn load_servers(path: Option<&Path>) -> Vec<ServerEntry> {
    let Some(path) = path else {
        return Vec::new();
    };
    match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<Vec<ServerEntry>>(&text) {
            Ok(mut list) => {
                list.truncate(MAX_SERVERS);
                list
            }
            Err(error) => {
                log::warn!("ignoring broken server list {}: {error}", path.display());
                Vec::new()
            }
        },
        Err(_) => Vec::new(),
    }
}

pub fn save_servers(path: Option<&Path>, servers: &[ServerEntry]) {
    let Some(path) = path else { return };
    let result = (|| -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(servers).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, path)
    })();
    if let Err(error) = result {
        log::warn!("cannot save server list {}: {error}", path.display());
    }
}

#[derive(Debug, Clone)]
pub enum Ping {
    Pending,
    Online {
        motd: Vec<Span>,
        online: Option<i32>,
        max: Option<i32>,
        millis: Option<u128>,
        version: Option<String>,
        protocol: Option<i32>,
        favicon: Option<String>,
    },
    #[allow(dead_code)] // the reason is kept with the result; the list only shows the vanilla line
    Failed(String),
}

#[derive(Debug, Clone)]
struct Slot {
    id: u64,
    ping: Ping,
    icon: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectKind {
    Lost,
    Failed,
}

impl DisconnectKind {
    fn title(self, lang: &Translations) -> String {
        let (key, fallback) = match self {
            Self::Lost => ("disconnect.lost", "Connection Lost"),
            Self::Failed => ("connect.failed", "Failed to connect to the server"),
        };
        lang.get(key).unwrap_or(fallback).to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    Title,
    Servers {
        selected: Option<usize>,
    },
    Edit {
        index: Option<usize>,
        name: Field,
        address: Field,
        focus: usize,
        packs: PackMode,
    },
    Direct {
        address: Field,
    },
    ConfirmDelete {
        index: usize,
    },
    Connecting {
        target: String,
    },
    LoadingTerrain {
        target: String,
    },
    Disconnected {
        kind: DisconnectKind,
        reason: String,
    },
    Accounts {
        accounts: Vec<AccountInfo>,
        status: AccountStatus,
        page: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddStage {
    Starting,
    Browser,
    Code {
        user_code: String,
        verification_uri: String,
    },
    Checking,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountStatus {
    Loading,
    Ready,
    Switching(String),
    Failed(String),
    Adding(AddStage),
    ConfirmRemove(AccountInfo),
    Removing(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEvent {
    Connect(Target),
    /// Singleplayer for a version whose world list is not the 1.8.9 one.
    Singleplayer,
    PlayWorld(String),
    Copy(String),
    Quit,
    CancelConnect,
    Options,
    Store,
    Themes,
    Mods,
    Locker,
    Import,
    ImportLater,
    Accounts,
    SwitchAccount(AccountInfo),
    AddAccount {
        code: bool,
    },
    CancelAdd,
    RemoveAccount(AccountInfo),
}

/// Text colours over a launcher theme's picture on the title screen.
#[derive(Debug, Clone, Copy)]
struct TitleInks {
    logo: crate::launcher_look::Ink,
    footer: crate::launcher_look::Ink,
}

pub struct Menu {
    pub page: Page,
    worlds: Option<WorldScreen>,
    worlds_root: Option<PathBuf>,
    last_size: (f32, f32),
    pub servers: Vec<ServerEntry>,
    pings: Vec<Slot>,
    next_id: u64,
    generation: u64,
    results: Receiver<(u64, u64, Ping)>,
    sender: Sender<(u64, u64, Ping)>,
    live_generation: Arc<AtomicU64>,
    path: Option<PathBuf>,
    username: String,
    profile: Profile,
    account_faces: Vec<(Option<u16>, SkinModel)>,
    cursor: (f32, f32),
    last_click: Option<(usize, Instant)>,
    direct_address: String,
    last_server: Option<String>,
    reconnect_allowed: bool,
    started_at: Instant,
    wallpaper: Option<(f32, f32)>,
    panorama: bool,
    lang: Arc<Translations>,
    lan: Option<Discovery>,
    lan_tried: bool,
    drag: Option<Drag>,
    scroll: f32,
    bar_drag: Option<(f32, f32)>,
    icons: Icons,
    icons_dirty: bool,
    default_icon: Option<u16>,
    import_offer: Option<String>,
    coin_toast: Option<(String, Instant)>,
    notice: Option<&'static [&'static str]>,
    accounts_available: bool,
    button_style: ButtonStyle,
    /// The launcher's theme, when it shows (`launcher_look.rs`), with the text colours worked out for one size.
    look: Option<Arc<crate::launcher_look::Shown>>,
    look_generation: u64,
    look_inks: Option<((f32, f32), u64, TitleInks)>,
    /// The game version servers are pinged for and joined with.
    version: ProtocolVersion,
}

#[derive(Debug, Clone, Copy)]
struct Drag {
    row: usize,
    start: (f32, f32),
    grab: (f32, f32),
    target: usize,
    active: bool,
}

#[derive(Default)]
struct Icons {
    slots: HashMap<String, u16>,
    pending: Vec<(u16, Image)>,
    next: u16,
    picture: Option<Image>,
    picture_tried: bool,
}

impl Icons {
    fn resolve(&mut self, key: &str) -> Option<u16> {
        if let Some(&slot) = self.slots.get(key) {
            return Some(slot);
        }
        let image = if key == DEFAULT_ICON {
            self.picture().cloned()
        } else {
            favicon::decode(key)
        }?;
        if self.next >= crate::importer::PEAKSTONE_ICON_BASE {
            return None;
        }
        let slot = self.next;
        self.next += 1;
        self.slots.insert(key.to_string(), slot);
        self.pending.push((slot, image));
        Some(slot)
    }

    fn picture(&mut self) -> Option<&Image> {
        if !self.picture_tried {
            self.picture_tried = true;
            self.picture = load_default_icon();
        }
        self.picture.as_ref()
    }

    fn pump(&mut self, renderer: &Renderer) {
        for (slot, image) in self.pending.drain(..) {
            renderer.set_server_icon(slot, &image);
        }
    }

    fn full(&self) -> bool {
        self.next >= crate::importer::PEAKSTONE_ICON_BASE
    }

    fn clear(&mut self) {
        self.slots.clear();
        self.pending.clear();
        self.next = 0;
    }
}

fn load_default_icon() -> Option<Image> {
    let load = || -> mako_assets::Result<Image> {
        let mut jar = MinecraftDir::locate()?.version("1.8.9")?;
        let bytes = jar.read(UNKNOWN_SERVER)?;
        mako_assets::decode_png(&bytes)
    };
    match load() {
        // a 128x128 picture is kept as it is, like the real client draws it
        Ok(image) if image.width == 128 && image.height == 128 => Some(image),
        Ok(image) => Some(favicon::resize(&image)),
        Err(error) => {
            log::warn!("cannot load the default server picture: {error}");
            None
        }
    }
}

const SCAN_DOTS: [&str; 4] = ["O o o", "o O o", "o o O", "o O o"];

struct Item {
    rect: Rect,
    label: Cow<'static, str>,
    enabled: bool,
    id: Action,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Singleplayer,
    Multiplayer,
    Options,
    Store,
    Themes,
    Mods,
    Locker,
    Quit,
    Join,
    Direct,
    Add,
    Edit,
    Delete,
    ConfirmDelete,
    Packs,
    Refresh,
    Back,
    Done,
    CancelConnect,
    Reconnect,
    ImportNow,
    ImportLater,
    DismissNotice,
    Accounts,
    PickAccount(usize),
    AccountPage(usize),
    AddAccount,
    AddWithCode,
    CancelAdd,
    AskRemove(usize),
    ConfirmRemove,
    KeepAccount,
}

const PING_WORKERS: usize = 4;

fn run_pings(
    jobs: VecDeque<(u64, ServerEntry)>,
    workers: usize,
    generation: u64,
    live: Arc<AtomicU64>,
    sender: Sender<(u64, u64, Ping)>,
    ping: impl Fn(&ServerEntry) -> Ping + Send + Sync + 'static,
) {
    let count = workers.min(jobs.len());
    let queue = Arc::new(Mutex::new(jobs));
    let ping = Arc::new(ping);
    for _ in 0..count {
        let queue = Arc::clone(&queue);
        let live = Arc::clone(&live);
        let sender = sender.clone();
        let ping = Arc::clone(&ping);
        std::thread::spawn(move || {
            while live.load(Ordering::Acquire) == generation {
                let job = queue
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .pop_front();
                let Some((id, entry)) = job else { break };
                if sender.send((generation, id, ping(&entry))).is_err() {
                    break;
                }
            }
        });
    }
}

fn ping_entry(entry: &ServerEntry, lang: &Translations, version: ProtocolVersion) -> Ping {
    let target = match Target::parse(&entry.address, "") {
        Ok(t) => t,
        Err(_) => return Ping::Failed("Can't resolve hostname".into()),
    };
    let endpoint =
        mako_protocol::resolve::resolve(&target.host, target.explicit_port.then_some(target.port));
    match mako_protocol::status::ping_version(&endpoint.host, endpoint.port, PING_TIMEOUT, version)
    {
        Ok(status) => {
            let json = serde_json::to_string(&status.description).unwrap_or_default();
            Ping::Online {
                motd: chat::parse_with_base(&json, lang, rgb(DARK_GRAY)),
                online: status.players.as_ref().map(|p| p.online),
                max: status.players.as_ref().map(|p| p.max),
                millis: status.latency.map(|latency| latency.as_millis()),
                version: status.version.as_ref().map(|v| v.name.clone()),
                protocol: status.version.as_ref().map(|v| v.protocol),
                favicon: status.favicon.filter(|url| favicon::decode(url).is_some()),
            }
        }
        Err(error) => Ping::Failed(error.to_string()),
    }
}

impl Menu {
    pub fn new(username: &str) -> Self {
        let path = config_dir().map(|d| d.join("servers.json"));
        let servers = load_servers(path.as_deref());
        let (sender, results) = channel();
        let pings = (0..servers.len() as u64)
            .map(|id| Slot {
                id,
                ping: Ping::Pending,
                icon: None,
            })
            .collect();
        Self {
            page: Page::Title,
            worlds: None,
            worlds_root: singleplayer_dir(),
            last_size: (427.0, 240.0),
            pings,
            next_id: servers.len() as u64,
            servers,
            generation: 0,
            results,
            sender,
            live_generation: Arc::new(AtomicU64::new(0)),
            path,
            username: username.to_string(),
            profile: Profile::default(),
            account_faces: Vec::new(),
            cursor: (-1.0, -1.0),
            last_click: None,
            direct_address: String::new(),
            last_server: None,
            reconnect_allowed: true,
            started_at: Instant::now(),
            wallpaper: None,
            panorama: false,
            version: ProtocolVersion::V1_8_9,
            lang: Arc::new(Translations::default()),
            lan: None,
            lan_tried: false,
            drag: None,
            scroll: 0.0,
            bar_drag: None,
            icons: Icons::default(),
            icons_dirty: true,
            default_icon: None,
            import_offer: None,
            coin_toast: None,
            notice: None,
            accounts_available: false,
            button_style: ButtonStyle::default(),
            look: None,
            look_generation: 0,
            look_inks: None,
        }
    }

    pub fn reload_servers(&mut self) {
        self.servers = load_servers(self.path.as_deref());
        self.sync_slots();
        self.icons_dirty = true;
        if matches!(self.page, Page::Servers { .. }) {
            let lang = Arc::clone(&self.lang);
            self.refresh(&lang);
        }
    }

    pub fn set_import_offer(&mut self, offer: Option<String>) {
        self.import_offer = offer;
    }

    /// A panel over the title screen until OK. The first one wins, so safe mode is not replaced.
    pub fn show_notice(&mut self, lines: &'static [&'static str]) {
        self.notice.get_or_insert(lines);
    }

    fn notice_panel(h: f32, lines: usize) -> (f32, f32, f32) {
        let text_h = lines as f32 * SAFE_LINE_H;
        let height = text_h + BUTTON_H + SAFE_PAD * 3.0;
        let top = ((h - height) / 2.0).max(0.0);
        (top, height, top + SAFE_PAD + text_h + SAFE_PAD)
    }

    fn offer_buttons_x(w: f32) -> (f32, f32) {
        let later = w - OFFER_MARGIN - OFFER_LATER_W;
        (later - 2.0 - OFFER_IMPORT_W, later)
    }

    fn connected_entry(&mut self) -> Option<&mut ServerEntry> {
        let address = self.last_server.as_deref()?;
        self.servers.iter_mut().find(|e| e.address == address)
    }

    pub fn pack_mode(&mut self) -> PackMode {
        self.connected_entry().map_or(PackMode::Prompt, |e| e.packs)
    }

    pub fn remember_pack_mode(&mut self, mode: PackMode) {
        if let Some(entry) = self.connected_entry()
            && entry.packs != mode
        {
            entry.packs = mode;
            self.save();
        }
    }

    pub fn set_reconnect_allowed(&mut self, allowed: bool) {
        self.reconnect_allowed = allowed;
    }

    pub fn set_connected_server(&mut self, address: &str) {
        self.last_server = Some(address.to_string());
        self.reconnect_allowed = true;
    }

    pub fn reconnect_shown(&self) -> bool {
        self.reconnect_allowed && self.last_server.is_some()
    }

    pub fn connected_icon_slot(&mut self) -> Option<u16> {
        let address = self.last_server.as_deref()?;
        let target = crate::net::Target::parse(address, "").ok()?;
        let icon = self.servers.iter().find_map(|entry| {
            let saved = crate::net::Target::parse(&entry.address, "").ok()?;
            (saved.host.eq_ignore_ascii_case(&target.host) && saved.port == target.port)
                .then(|| entry.icon.clone())
                .flatten()
        })?;
        self.icons.resolve(&icon)
    }

    fn connect_to(&mut self, address: String) -> Option<MenuEvent> {
        let target = self.target(&address)?;
        self.set_connected_server(&address);
        self.page = Page::Connecting { target: address };
        Some(MenuEvent::Connect(target))
    }

    pub fn set_wallpaper(&mut self, view: Option<(f32, f32)>) {
        self.wallpaper = view;
    }

    /// Pings servers for `version`, marks the others out of date, and lets
    /// the caller open its own world list for any version but 1.8.9.
    pub fn set_version(&mut self, version: ProtocolVersion) {
        self.version = version;
    }

    pub fn set_panorama(&mut self, active: bool) {
        self.panorama = active;
    }

    pub fn set_button_style(&mut self, style: ButtonStyle) {
        // A launcher theme brings its own button shape: the modern buttons at its corner radius.
        self.button_style = if self.look_radius().is_some() {
            ButtonStyle::Modern
        } else {
            style
        };
    }

    /// Shows the launcher's theme on the title screen (`None`: the game's own look). `generation` changes with
    /// every new theme, so the cached text colours are worked out again.
    pub fn set_launcher_look(
        &mut self,
        look: Option<Arc<crate::launcher_look::Shown>>,
        generation: u64,
    ) {
        if generation != self.look_generation {
            self.look_inks = None;
        }
        self.look_generation = generation;
        self.look = look;
    }

    /// The corner radius of the title buttons from the launcher theme, in GUI units.
    fn look_radius(&self) -> Option<f32> {
        let radius = self.look.as_ref()?.radius?;
        Some((radius * 0.5).clamp(0.0, 12.0))
    }

    /// The text colours over the theme picture for this size: worked out once per size and theme.
    fn title_inks(&mut self, size: (f32, f32)) -> Option<TitleInks> {
        let look = self.look.as_ref()?;
        if let Some((at, generation, inks)) = self.look_inks
            && at == size
            && generation == self.look_generation
        {
            return Some(inks);
        }
        let (w, h) = size;
        let layout = self.title_layout(size);
        let logo_h = layout.logo_size * mako_render::ui::LINE_HEIGHT;
        let area = |x: f32, y: f32, width: f32, height: f32| mako_mods::picture_contrast::Area {
            x,
            y,
            width,
            height,
        };
        let inks = TitleInks {
            logo: look.light_ink(
                w,
                h,
                area(w * 0.2, layout.logo_top, w * 0.6, logo_h.max(1.0)),
            ),
            footer: look.ink(w, h, area(0.0, h - 14.0, w, 14.0)),
        };
        self.look_inks = Some((size, self.look_generation, inks));
        Some(inks)
    }

    fn metrics(&self) -> TitleMetrics {
        match self.button_style {
            ButtonStyle::Vanilla => VANILLA_METRICS,
            ButtonStyle::Modern => MODERN_METRICS,
        }
    }

    pub fn set_cursor(&mut self, x: f32, y: f32) {
        self.cursor = (x, y);
        if let Some((mouse_y, scroll)) = self.bar_drag {
            let list = self.list(self.last_size);
            if let Some(thumb) = list.scrollbar_thumb() {
                let track = list.bottom - list.top - thumb;
                self.scroll = list.clamp(scroll + (y - mouse_y) * list.max_scroll() / track);
            }
        }
        if let Some(worlds) = &mut self.worlds {
            worlds.set_cursor(x, y);
        }
    }

    pub fn set_worlds_root(&mut self, root: Option<PathBuf>) {
        self.worlds_root = root;
    }

    pub fn open_worlds(&mut self) {
        let mut screen = WorldScreen::new(Saves::new(self.worlds_root.clone()));
        screen.set_cursor(self.cursor.0, self.cursor.1);
        self.icons.clear();
        self.icons_dirty = true;
        self.worlds = Some(screen);
    }

    pub fn editing_world(&self) -> bool {
        self.worlds.as_ref().is_some_and(WorldScreen::editing)
    }

    #[cfg(test)]
    pub fn worlds_open(&self) -> bool {
        self.worlds.is_some()
    }

    pub fn close_worlds(&mut self) {
        self.worlds = None;
    }

    pub fn refresh_worlds(&mut self) {
        if let Some(worlds) = &mut self.worlds {
            worlds.refresh();
        }
    }

    pub fn show_world_error(&mut self, message: String) {
        if self.worlds.is_none() {
            self.open_worlds();
        }
        if let Some(worlds) = &mut self.worlds {
            worlds.show_error(message);
        }
    }

    fn worlds_outcome(&mut self, outcome: Option<Outcome>) -> Option<MenuEvent> {
        match outcome? {
            Outcome::Close => {
                self.worlds = None;
                None
            }
            Outcome::Play(folder) => Some(MenuEvent::PlayWorld(folder)),
            Outcome::Copy(text) => Some(MenuEvent::Copy(text)),
        }
    }

    pub fn direct_address(&self) -> &str {
        &self.direct_address
    }

    pub fn set_direct_address(&mut self, address: String) {
        self.direct_address = address;
    }

    pub fn set_ping(&mut self, index: usize, ping: Ping) {
        self.sync_slots();
        if let Some(slot) = self.pings.get_mut(index) {
            slot.ping = ping;
        }
    }

    pub fn set_lan_games(&mut self, games: Vec<lan::Game>) {
        self.lan = Some(Discovery::with_games(games));
        self.lan_tried = true;
    }

    pub fn button_center(&self, size: (f32, f32), label: &str) -> Option<(f32, f32)> {
        self.items(size)
            .into_iter()
            .find(|item| item.label == label)
            .map(|item| {
                (
                    item.rect.x + item.rect.w / 2.0,
                    item.rect.y + item.rect.h / 2.0,
                )
            })
    }

    pub fn button_hovered(&self, size: (f32, f32)) -> bool {
        if let Some(worlds) = &self.worlds {
            return worlds.button_hovered(size);
        }
        self.items(size)
            .iter()
            .any(|i| i.enabled && i.rect.contains(self.cursor))
    }

    pub fn refresh(&mut self, lang: &Arc<Translations>) {
        self.lang = Arc::clone(lang);
        self.sync_slots();
        self.generation += 1;
        for slot in &mut self.pings {
            slot.ping = Ping::Pending;
        }
        self.live_generation
            .store(self.generation, Ordering::Release);
        let jobs = self
            .servers
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, entry)| (self.pings[index].id, entry))
            .collect();
        let lang = Arc::clone(lang);
        let version = self.version;
        run_pings(
            jobs,
            PING_WORKERS,
            self.generation,
            Arc::clone(&self.live_generation),
            self.sender.clone(),
            move |entry| ping_entry(entry, &lang, version),
        );
    }

    pub fn poll(&mut self, now: Instant) {
        while let Ok((generation, id, ping)) = self.results.try_recv() {
            if generation != self.generation {
                continue;
            }
            let Some(index) = self.pings.iter().position(|slot| slot.id == id) else {
                continue;
            };
            if let Ping::Online { favicon, .. } = &ping
                && self.servers.get(index).is_some_and(|e| e.icon != *favicon)
            {
                if let Some(entry) = self.servers.get_mut(index) {
                    entry.icon = favicon.clone();
                }
                self.icons_dirty = true;
                self.save();
            }
            self.pings[index].ping = ping;
        }
        self.poll_lan(now);
        self.drag_autoscroll();
    }

    pub fn pump_icons(&mut self, renderer: &Renderer) {
        self.icons.pump(renderer);
        if let Some(worlds) = &mut self.worlds {
            for (slot, image) in worlds.take_icon_uploads() {
                renderer.set_server_icon(slot, &image);
            }
        }
    }

    fn poll_lan(&mut self, now: Instant) {
        if matches!(self.page, Page::Servers { .. }) {
            if self.lan.is_none() && !self.lan_tried {
                self.lan_tried = true;
                self.lan = Discovery::start();
            }
            if let Some(lan) = &mut self.lan {
                lan.poll(now);
            }
        } else {
            self.lan_tried = false;
            self.drag = None;
            if let Some(mut lan) = self.lan.take() {
                lan.stop();
            }
        }
        let count = self.slot_count();
        if let Page::Servers { selected } = &mut self.page
            && selected.is_some_and(|slot| slot >= count)
        {
            *selected = None;
        }
    }

    fn sync_slots(&mut self) {
        if self.pings.len() == self.servers.len() {
            return;
        }
        while self.pings.len() < self.servers.len() {
            let id = self.next_id;
            self.next_id += 1;
            self.pings.push(Slot {
                id,
                ping: Ping::Pending,
                icon: None,
            });
        }
        self.pings.truncate(self.servers.len());
        self.icons_dirty = true;
    }

    pub fn reupload_icons(&mut self) {
        self.icons.clear();
        self.icons_dirty = true;
        if let Some(worlds) = &mut self.worlds {
            worlds.refresh();
        }
    }

    fn refresh_icons(&mut self) {
        self.icons_dirty = false;
        if self.icons.full() {
            self.icons.clear();
        }
        for (slot, entry) in self.pings.iter_mut().zip(&self.servers) {
            slot.icon = self
                .icons
                .resolve(entry.icon.as_deref().unwrap_or(DEFAULT_ICON));
        }
        self.default_icon = self.icons.resolve(DEFAULT_ICON);
    }

    fn lan_games(&self) -> &[lan::Game] {
        match &self.lan {
            Some(lan) => lan.games(),
            None => &[],
        }
    }

    fn slot_count(&self) -> usize {
        self.servers.len() + 1 + self.lan_games().len()
    }

    fn lan_slot(&self, slot: usize) -> Option<usize> {
        let index = slot.checked_sub(self.servers.len() + 1)?;
        (index < self.lan_games().len()).then_some(index)
    }

    fn row_rect(area: Rect, slot: usize) -> Rect {
        Rect::new(area.x, area.y + slot as f32 * ROW_H, area.w, ROW_H)
    }

    fn icon_rect(area: Rect, slot: usize) -> Rect {
        let row = Self::row_rect(area, slot);
        Rect::new(row.x + ICON_X, row.y, ICON, ICON)
    }

    fn list(&self, size: (f32, f32)) -> List {
        let area = Self::list_area(size);
        List {
            top: area.y,
            bottom: area.y + area.h,
            slot: ROW_H,
            rows: self.slot_count(),
            bar_x: (size.0 / 2.0).floor() + 154.0,
            lead: 0.0,
        }
    }

    fn rows_area(&self, size: (f32, f32)) -> Rect {
        let area = Self::list_area(size);
        let scroll = self.list(size).clamp(self.scroll).trunc();
        Rect::new(area.x, area.y + 4.0 - scroll, area.w - 4.0, area.h)
    }

    fn clamp_scroll(&mut self, size: (f32, f32)) {
        self.scroll = self.list(size).clamp(self.scroll);
    }

    fn show_slot(&mut self, slot: usize, size: (f32, f32)) {
        let list = self.list(size);
        let top = slot as f32 * ROW_H;
        let view = list.bottom - list.top;
        if top < self.scroll {
            self.scroll = list.clamp(top);
        } else if top + ROW_H > self.scroll + view {
            self.scroll = list.clamp(top + ROW_H - view);
        }
    }

    pub fn wheel(&mut self, notches: i32, size: (f32, f32)) {
        if let Some(worlds) = &mut self.worlds {
            worlds.wheel(notches, size);
        } else if matches!(self.page, Page::Servers { .. }) {
            self.scroll = self.list(size).wheel(self.scroll, notches);
        }
    }

    fn slot_at(&self, size: (f32, f32)) -> Option<usize> {
        let area = Self::list_area(size);
        if !area.contains(self.cursor) {
            return None;
        }
        let rows = self.rows_area(size);
        let slot = ((self.cursor.1 - rows.y) / ROW_H) as usize;
        (slot < self.slot_count()).then_some(slot)
    }

    fn move_server(&mut self, from: usize, to: usize) {
        if from == to || from >= self.servers.len() || to >= self.servers.len() {
            return;
        }
        let entry = self.servers.remove(from);
        let slot = self.pings.remove(from);
        self.servers.insert(to, entry);
        self.pings.insert(to, slot);
        self.last_click = None;
        self.page = Page::Servers { selected: Some(to) };
        self.show_slot(to, self.last_size);
        self.save();
    }

    fn move_by(&mut self, row: usize, delta: i32) {
        if row >= self.servers.len() {
            return;
        }
        let last = self.servers.len() as i32 - 1;
        let to = (row as i32 + delta).clamp(0, last) as usize;
        self.move_server(row, to);
    }

    fn drop_index(&self, drag: Drag) -> usize {
        if drag.target > drag.row {
            drag.target - 1
        } else {
            drag.target
        }
    }

    fn save(&self) {
        save_servers(self.path.as_deref(), &self.servers);
    }

    fn target(&self, address: &str) -> Option<Target> {
        Target::parse(address.trim(), &self.username).ok()
    }

    fn items(&self, (w, h): (f32, f32)) -> Vec<Item> {
        let cx = w / 2.0;
        let item = |x: f32, y: f32, width: f32, label: &'static str, enabled, id| Item {
            rect: Rect::new(x, y, width, BUTTON_H),
            label: Cow::Borrowed(label),
            enabled,
            id,
        };
        let translated =
            |x: f32, y: f32, width: f32, key: &str, fallback: &'static str, enabled, id| Item {
                rect: Rect::new(x, y, width, BUTTON_H),
                label: self
                    .lang
                    .get(key)
                    .map_or(Cow::Borrowed(fallback), |text| Cow::Owned(text.to_owned())),
                enabled,
                id,
            };
        match &self.page {
            Page::Title if let Some(lines) = self.notice => {
                let (_, _, button_y) = Self::notice_panel(h, lines.len());
                vec![item(
                    cx - SAFE_BUTTON_W / 2.0,
                    button_y,
                    SAFE_BUTTON_W,
                    "OK",
                    true,
                    Action::DismissNotice,
                )]
            }
            Page::Title => {
                let layout = self.title_layout((w, h));
                let width = layout.width;
                let left = cx - width / 2.0;
                let metrics = self.metrics();
                let half = (width - metrics.gap) / 2.0;
                let row = |i: f32| layout.buttons_top + i * (metrics.height + metrics.gap);
                let big = |x: f32, y: f32, width: f32, label: &'static str, id| Item {
                    rect: Rect::new(x, y, width, metrics.height),
                    label: Cow::Borrowed(label),
                    enabled: true,
                    id,
                };
                let mut items = vec![
                    big(left, row(0.0), width, "Singleplayer", Action::Singleplayer),
                    big(left, row(1.0), width, "Multiplayer", Action::Multiplayer),
                    big(left, row(2.0), half, "Store", Action::Store),
                    big(
                        left + width - half,
                        row(2.0),
                        half,
                        "Themes",
                        Action::Themes,
                    ),
                ];
                let bar_w =
                    BAR.len() as f32 * metrics.icon + (BAR.len() - 1) as f32 * metrics.icon_gap;
                for (i, (label, id)) in BAR.into_iter().enumerate() {
                    items.push(Item {
                        rect: Rect::new(
                            cx - bar_w / 2.0 + i as f32 * (metrics.icon + metrics.icon_gap),
                            layout.bar_top,
                            metrics.icon,
                            metrics.icon,
                        ),
                        label: Cow::Borrowed(label),
                        enabled: true,
                        id,
                    });
                }
                if self.accounts_available {
                    items.push(Item {
                        rect: profile_chip::rect(w, self.profile_top(), &self.username),
                        label: Cow::Owned(format!("Account: {}", self.username)),
                        enabled: true,
                        id: Action::Accounts,
                    });
                }
                if self.import_offer.is_some() {
                    let y = (OFFER_BANNER_H - BUTTON_H) / 2.0;
                    let (import_x, later_x) = Self::offer_buttons_x(w);
                    items.push(item(
                        import_x,
                        y,
                        OFFER_IMPORT_W,
                        "Import settings",
                        true,
                        Action::ImportNow,
                    ));
                    items.push(item(
                        later_x,
                        y,
                        OFFER_LATER_W,
                        "Not now",
                        true,
                        Action::ImportLater,
                    ));
                }
                items
            }
            Page::Servers { selected } => {
                let join = selected.is_some_and(|i| i < self.slot_count());
                let selected = selected.is_some_and(|i| i < self.servers.len());
                let row1 = h - 52.0;
                let row2 = h - 28.0;
                vec![
                    translated(
                        cx - 154.0,
                        row1,
                        100.0,
                        "selectServer.select",
                        "Join Server",
                        join,
                        Action::Join,
                    ),
                    translated(
                        cx - 50.0,
                        row1,
                        100.0,
                        "selectServer.direct",
                        "Direct Connect",
                        true,
                        Action::Direct,
                    ),
                    translated(
                        cx + 54.0,
                        row1,
                        100.0,
                        "selectServer.add",
                        "Add server",
                        self.servers.len() < MAX_SERVERS,
                        Action::Add,
                    ),
                    translated(
                        cx - 154.0,
                        row2,
                        70.0,
                        "selectServer.edit",
                        "Edit",
                        selected,
                        Action::Edit,
                    ),
                    translated(
                        cx - 74.0,
                        row2,
                        70.0,
                        "selectServer.delete",
                        "Delete",
                        selected,
                        Action::Delete,
                    ),
                    translated(
                        cx + 4.0,
                        row2,
                        70.0,
                        "selectServer.refresh",
                        "Refresh",
                        true,
                        Action::Refresh,
                    ),
                    translated(
                        cx + 80.0,
                        row2,
                        75.0,
                        "gui.cancel",
                        "Cancel",
                        true,
                        Action::Back,
                    ),
                ]
            }
            Page::Edit {
                name,
                address,
                packs,
                ..
            } => vec![
                Item {
                    rect: Rect::new(cx - 100.0, h / 4.0 + 72.0, 200.0, BUTTON_H),
                    label: Cow::Owned(format!("Server Resource Packs: {}", packs.label())),
                    enabled: true,
                    id: Action::Packs,
                },
                item(
                    cx - 100.0,
                    h / 4.0 + 96.0 + 18.0,
                    200.0,
                    "Done",
                    !address.text().trim().is_empty() && !name.text().trim().is_empty(),
                    Action::Done,
                ),
                item(
                    cx - 100.0,
                    h / 4.0 + 120.0 + 18.0,
                    200.0,
                    "Cancel",
                    true,
                    Action::Back,
                ),
            ],
            Page::Direct { address } => vec![
                item(
                    cx - 100.0,
                    h / 4.0 + 96.0 + 12.0,
                    200.0,
                    "Join Server",
                    !address.text().trim().is_empty(),
                    Action::Done,
                ),
                item(
                    cx - 100.0,
                    h / 4.0 + 120.0 + 12.0,
                    200.0,
                    "Cancel",
                    true,
                    Action::Back,
                ),
            ],
            Page::ConfirmDelete { .. } => vec![
                item(
                    cx - 155.0,
                    h / 6.0 + 96.0,
                    150.0,
                    "Delete",
                    true,
                    Action::ConfirmDelete,
                ),
                item(
                    cx + 5.0,
                    h / 6.0 + 96.0,
                    150.0,
                    "Cancel",
                    true,
                    Action::Back,
                ),
            ],
            Page::Accounts {
                accounts,
                status,
                page,
            } => {
                let idle = matches!(status, AccountStatus::Ready | AccountStatus::Failed(_));
                if let AccountStatus::Adding(stage) = status {
                    let mut y = h / 2.0 + 30.0;
                    let mut items = Vec::new();
                    if matches!(stage, AddStage::Starting | AddStage::Browser) {
                        items.push(item(
                            cx - 100.0,
                            y,
                            200.0,
                            "Use a code instead",
                            true,
                            Action::AddWithCode,
                        ));
                        y += BUTTON_H + 4.0;
                    }
                    items.push(item(
                        cx - 100.0,
                        y,
                        200.0,
                        "Cancel",
                        true,
                        Action::CancelAdd,
                    ));
                    return items;
                }
                if let AccountStatus::ConfirmRemove(_) = status {
                    let x = cx.floor() - 155.0;
                    let y = (h / 6.0).floor() + 96.0;
                    return vec![
                        item(x, y, YES_NO_W, "Remove", true, Action::ConfirmRemove),
                        item(x + 160.0, y, YES_NO_W, "Cancel", true, Action::KeepAccount),
                    ];
                }
                let slots = ((Self::account_status_y(h) - ACCOUNT_ROWS_Y) / ACCOUNT_ROW_STEP)
                    .floor() as usize;
                let rows = slots.saturating_sub(1).max(1);
                let pages = accounts.len().div_ceil(rows).max(1);
                let page = (*page).min(pages - 1);
                let width = (w - 8.0).clamp(0.0, 200.0);
                let left = cx - width / 2.0;
                let name_width = (width - ACCOUNT_REMOVE_W - 4.0).max(0.0);
                let shown: Vec<(usize, &AccountInfo)> = accounts
                    .iter()
                    .enumerate()
                    .skip(page * rows)
                    .take(rows)
                    .collect();
                let mut items: Vec<Item> = Vec::new();
                for (row, (i, account)) in shown.iter().enumerate() {
                    let y = ACCOUNT_ROWS_Y + row as f32 * ACCOUNT_ROW_STEP;
                    items.push(Item {
                        rect: Rect::new(left, y, name_width, BUTTON_H),
                        label: if account.active {
                            Cow::Owned(format!("{} (playing)", account.name))
                        } else {
                            Cow::Owned(account.name.clone())
                        },
                        enabled: idle && !account.active,
                        id: Action::PickAccount(*i),
                    });
                    items.push(Item {
                        rect: Rect::new(
                            left + width - ACCOUNT_REMOVE_W,
                            y,
                            ACCOUNT_REMOVE_W,
                            BUTTON_H,
                        ),
                        label: Cow::Borrowed(""),
                        enabled: idle && !account.active,
                        id: Action::AskRemove(*i),
                    });
                }
                let add_y = ACCOUNT_ROWS_Y + shown.len() as f32 * ACCOUNT_ROW_STEP + 4.0;
                items.push(item(
                    left,
                    add_y,
                    width,
                    "Add account",
                    idle && accounts.len() < MAX_LISTED_ACCOUNTS,
                    Action::AddAccount,
                ));
                let footer_y = h - ACCOUNT_FOOTER;
                let can_go_back = !matches!(
                    status,
                    AccountStatus::Switching(_) | AccountStatus::Removing(_)
                );
                let mut back_width = width;
                if rows > 0 && pages > 1 {
                    back_width = (width - 8.0).max(0.0) / 3.0;
                    items.push(item(
                        left,
                        footer_y,
                        back_width,
                        "Previous",
                        can_go_back && page > 0,
                        Action::AccountPage(page.saturating_sub(1)),
                    ));
                    items.push(item(
                        left + width - back_width,
                        footer_y,
                        back_width,
                        "Next",
                        can_go_back && page + 1 < pages,
                        Action::AccountPage(page + 1),
                    ));
                }
                items.push(item(
                    cx - back_width / 2.0,
                    footer_y,
                    back_width,
                    "Back",
                    can_go_back,
                    Action::Back,
                ));
                items
            }
            Page::Connecting { .. } | Page::LoadingTerrain { .. } => vec![item(
                cx - 100.0,
                h / 4.0 + 120.0 + 12.0,
                200.0,
                "Cancel",
                true,
                Action::CancelConnect,
            )],
            Page::Disconnected { .. } => {
                let back = h / 2.0 + 30.0;
                let mut buttons = Vec::new();
                if self.reconnect_shown() {
                    buttons.push(item(
                        cx - 100.0,
                        back - BUTTON_H - 4.0,
                        200.0,
                        "Reconnect",
                        true,
                        Action::Reconnect,
                    ));
                }
                buttons.push(item(
                    cx - 100.0,
                    back,
                    200.0,
                    if self.version == ProtocolVersion::V1_21_11 {
                        "Back to Server List"
                    } else {
                        "Back to server list"
                    },
                    true,
                    Action::Back,
                ));
                buttons
            }
        }
    }

    fn account_status_y(h: f32) -> f32 {
        h - ACCOUNT_FOOTER - ACCOUNT_STATUS_LINES as f32 * LINE - 6.0
    }

    pub fn set_accounts_available(&mut self, available: bool) {
        self.accounts_available = available;
        if !available && let Page::Accounts { status, .. } = &mut self.page {
            *status = AccountStatus::Failed(crate::launcher_link::CLOSED.into());
        }
    }

    pub fn set_username(&mut self, name: &str) {
        self.username = name.to_string();
    }

    pub fn set_face(&mut self, face: Option<u16>, model: SkinModel) {
        self.profile.set(&self.username, face, model);
    }

    fn profile_top(&self) -> f32 {
        if self.import_offer.is_some() {
            OFFER_BANNER_H + PROFILE_GAP
        } else {
            PROFILE_GAP
        }
    }

    fn title_layout(&self, (w, h): (f32, f32)) -> TitleLayout {
        let top = if self.accounts_available {
            self.profile_top() + profile_chip::HEIGHT + 4.0
        } else {
            self.profile_top()
        };
        let metrics = self.metrics();
        let bar_top = h - BAR_MARGIN - metrics.icon;
        let bottom = bar_top - 8.0;
        let buttons = 3.0 * metrics.height + 2.0 * metrics.gap;
        let room = bottom - top - buttons;
        let fitted = ((room - LOGO_GAP - 8.0) / mako_render::ui::LINE_HEIGHT).min(LOGO_SIZE);
        let logo_size = if fitted >= 8.0 { fitted } else { 0.0 };
        let logo = if logo_size > 0.0 {
            logo_size * mako_render::ui::LINE_HEIGHT + LOGO_GAP
        } else {
            0.0
        };
        let start = top + ((room - logo) * 0.45).max(0.0);
        TitleLayout {
            width: (w - 24.0).clamp(0.0, metrics.width),
            logo_top: start,
            logo_size,
            buttons_top: (start + logo).floor(),
            bar_top: bar_top.floor(),
        }
    }

    pub fn open_accounts(&mut self) {
        self.page = Page::Accounts {
            accounts: Vec::new(),
            status: AccountStatus::Loading,
            page: 0,
        };
    }

    pub fn show_accounts(&mut self, list: Vec<AccountInfo>) {
        if let Page::Accounts {
            accounts, status, ..
        } = &mut self.page
        {
            *accounts = list;
            if !matches!(status, AccountStatus::Failed(_)) {
                *status = AccountStatus::Ready;
            }
        }
    }

    pub fn add_progress(&mut self, progress: AddProgress) -> bool {
        let Page::Accounts { status, .. } = &mut self.page else {
            return false;
        };
        if !matches!(status, AccountStatus::Adding(_)) {
            return false;
        }
        let stage = match progress {
            AddProgress::Done => {
                *status = AccountStatus::Loading;
                return true;
            }
            AddProgress::Starting => AddStage::Starting,
            AddProgress::Browser => AddStage::Browser,
            AddProgress::Code {
                user_code,
                verification_uri,
            } => AddStage::Code {
                user_code,
                verification_uri,
            },
            AddProgress::Checking => AddStage::Checking,
        };
        *status = AccountStatus::Adding(stage);
        false
    }

    pub fn account_uuids(&self) -> Vec<String> {
        match &self.page {
            Page::Accounts { accounts, .. } => accounts
                .iter()
                .map(|account| account.uuid.clone())
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn set_account_faces(&mut self, faces: Vec<(Option<u16>, SkinModel)>) {
        self.account_faces = faces;
    }

    pub fn account_failed(&mut self, message: String) {
        if let Page::Accounts { status, .. } = &mut self.page {
            *status = AccountStatus::Failed(message);
        }
    }

    pub fn account_switched(&mut self, name: &str) {
        self.set_username(name);
        if matches!(self.page, Page::Accounts { .. }) {
            self.page = Page::Title;
        }
    }

    fn list_area((w, h): (f32, f32)) -> Rect {
        Rect::new(
            w / 2.0 - LIST_W / 2.0,
            32.0,
            LIST_W,
            (h - 64.0 - 32.0).max(ROW_H),
        )
    }

    fn fields((w, _): (f32, f32), page: &Page) -> Vec<Rect> {
        match page {
            Page::Edit { .. } => vec![
                Rect::new(w / 2.0 - 100.0, 66.0, 200.0, FIELD_H),
                Rect::new(w / 2.0 - 100.0, 106.0, 200.0, FIELD_H),
            ],
            Page::Direct { .. } => vec![Rect::new(w / 2.0 - 100.0, 116.0, 200.0, FIELD_H)],
            _ => Vec::new(),
        }
    }

    pub fn open_servers(&mut self, lang: &Arc<Translations>) {
        self.page = Page::Servers { selected: None };
        self.drag = None;
        self.bar_drag = None;
        self.scroll = 0.0;
        self.refresh(lang);
    }

    fn act(&mut self, action: Action, lang: &Arc<Translations>) -> Option<MenuEvent> {
        match (action, self.page.clone()) {
            (Action::Multiplayer, _) => self.open_servers(lang),
            (Action::Singleplayer, _) if self.version != ProtocolVersion::V1_8_9 => {
                return Some(MenuEvent::Singleplayer);
            }
            (Action::Singleplayer, _) => self.open_worlds(),
            (Action::Quit, _) => return Some(MenuEvent::Quit),
            (Action::Options, _) => return Some(MenuEvent::Options),
            (Action::Store, _) => return Some(MenuEvent::Store),
            (Action::Themes, _) => return Some(MenuEvent::Themes),
            (Action::Mods, _) => return Some(MenuEvent::Mods),
            (Action::Locker, _) => return Some(MenuEvent::Locker),
            (Action::ImportNow, _) => {
                self.import_offer = None;
                return Some(MenuEvent::Import);
            }
            (Action::DismissNotice, _) => self.notice = None,
            (Action::Accounts, _) if self.accounts_available => {
                self.open_accounts();
                return Some(MenuEvent::Accounts);
            }
            (Action::AccountPage(next), Page::Accounts { .. }) => {
                if let Page::Accounts { page, .. } = &mut self.page {
                    *page = next;
                }
            }
            (
                Action::PickAccount(i),
                Page::Accounts {
                    accounts,
                    status: AccountStatus::Ready | AccountStatus::Failed(_),
                    ..
                },
            ) => {
                let account = accounts.get(i).filter(|account| !account.active)?.clone();
                if let Page::Accounts { status, .. } = &mut self.page {
                    *status = AccountStatus::Switching(account.name.clone());
                }
                return Some(MenuEvent::SwitchAccount(account));
            }
            (
                Action::Back,
                Page::Accounts {
                    status: AccountStatus::Switching(_),
                    ..
                },
            ) => {}
            (
                Action::AskRemove(i),
                Page::Accounts {
                    accounts,
                    status: AccountStatus::Ready | AccountStatus::Failed(_),
                    ..
                },
            ) => {
                let account = accounts.get(i).filter(|account| !account.active)?.clone();
                if let Page::Accounts { status, .. } = &mut self.page {
                    *status = AccountStatus::ConfirmRemove(account);
                }
            }
            (
                Action::ConfirmRemove,
                Page::Accounts {
                    status: AccountStatus::ConfirmRemove(account),
                    ..
                },
            ) => {
                if let Page::Accounts { status, .. } = &mut self.page {
                    *status = AccountStatus::Removing(account.name.clone());
                }
                return Some(MenuEvent::RemoveAccount(account));
            }
            (
                Action::KeepAccount,
                Page::Accounts {
                    status: AccountStatus::ConfirmRemove(_),
                    ..
                },
            ) => {
                if let Page::Accounts { status, .. } = &mut self.page {
                    *status = AccountStatus::Ready;
                }
            }
            (
                Action::AddAccount,
                Page::Accounts {
                    status: AccountStatus::Ready | AccountStatus::Failed(_),
                    accounts,
                    ..
                },
            ) if accounts.len() < MAX_LISTED_ACCOUNTS => {
                if let Page::Accounts { status, .. } = &mut self.page {
                    *status = AccountStatus::Adding(AddStage::Starting);
                }
                return Some(MenuEvent::AddAccount { code: false });
            }
            (
                Action::AddWithCode,
                Page::Accounts {
                    status: AccountStatus::Adding(AddStage::Starting | AddStage::Browser),
                    ..
                },
            ) => {
                if let Page::Accounts { status, .. } = &mut self.page {
                    *status = AccountStatus::Adding(AddStage::Starting);
                }
                return Some(MenuEvent::AddAccount { code: true });
            }
            (
                Action::CancelAdd,
                Page::Accounts {
                    status: AccountStatus::Adding(_),
                    ..
                },
            ) => {
                if let Page::Accounts { status, .. } = &mut self.page {
                    *status = AccountStatus::Loading;
                }
                return Some(MenuEvent::CancelAdd);
            }
            (Action::Back, Page::Accounts { .. }) => self.page = Page::Title,
            (Action::ImportLater, _) => {
                self.import_offer = None;
                return Some(MenuEvent::ImportLater);
            }
            (Action::Join, Page::Servers { selected: Some(i) }) => {
                let address = if let Some(entry) = self.servers.get(i) {
                    entry.address.clone()
                } else {
                    let index = self.lan_slot(i)?;
                    self.lan_games()[index].address.to_string()
                };
                return self.connect_to(address);
            }
            (Action::Direct, _) => {
                self.page = Page::Direct {
                    address: Field::new(&self.direct_address, MAX_ADDRESS),
                }
            }
            (Action::Add, _) => {
                self.page = Page::Edit {
                    index: None,
                    name: Field::new("Minecraft Server", MAX_NAME),
                    address: Field::new("", MAX_ADDRESS),
                    focus: 0,
                    packs: PackMode::Prompt,
                }
            }
            (Action::Packs, Page::Edit { packs, .. }) => {
                if let Page::Edit { packs: current, .. } = &mut self.page {
                    *current = packs.next();
                }
            }
            (Action::Edit, Page::Servers { selected: Some(i) }) => {
                if let Some(entry) = self.servers.get(i) {
                    self.page = Page::Edit {
                        index: Some(i),
                        name: Field::new(&entry.name, MAX_NAME),
                        address: Field::new(&entry.address, MAX_ADDRESS),
                        focus: 0,
                        packs: entry.packs,
                    };
                }
            }
            (Action::Delete, Page::Servers { selected: Some(i) }) => {
                if i < self.servers.len() {
                    self.page = Page::ConfirmDelete { index: i };
                }
            }
            (Action::ConfirmDelete, Page::ConfirmDelete { index }) => {
                if index < self.servers.len() {
                    self.servers.remove(index);
                    self.pings.remove(index);
                    self.save();
                }
                self.open_servers(lang);
            }
            (Action::Refresh, _) => self.open_servers(lang),
            (Action::Back, Page::Servers { .. }) => self.page = Page::Title,
            (Action::Back, Page::Title) => {}
            (Action::Back, _) => self.open_servers(lang),
            (
                Action::Done,
                Page::Edit {
                    index,
                    name,
                    address,
                    packs,
                    ..
                },
            ) => {
                let entry = ServerEntry {
                    packs,
                    name: name.text().trim().to_string(),
                    address: address.text().trim().to_string(),
                    icon: None,
                };
                if entry.address.is_empty() || entry.name.is_empty() {
                    return None;
                }
                match index {
                    Some(i) if i < self.servers.len() => {
                        let icon = self.servers[i].icon.clone();
                        self.servers[i] = ServerEntry { icon, ..entry };
                    }
                    _ => self.servers.push(entry),
                }
                self.save();
                self.open_servers(lang);
            }
            (Action::Done, Page::Direct { address }) => {
                self.direct_address = address.text().trim().to_string();
                let address = self.direct_address.clone();
                return self.connect_to(address);
            }
            (Action::Reconnect, Page::Disconnected { .. }) if self.reconnect_shown() => {
                let address = self.last_server.clone()?;
                return self.connect_to(address);
            }
            (Action::CancelConnect, _) => {
                self.open_servers(lang);
                return Some(MenuEvent::CancelConnect);
            }
            _ => {}
        }
        None
    }

    pub fn click(&mut self, size: (f32, f32), lang: &Arc<Translations>) -> Option<MenuEvent> {
        if let Some(worlds) = &mut self.worlds {
            let outcome = worlds.click(size);
            return self.worlds_outcome(outcome);
        }
        let cursor = self.cursor;
        if let Some(item) = self
            .items(size)
            .into_iter()
            .find(|i| i.enabled && i.rect.contains(cursor))
        {
            return self.act(item.id, lang);
        }
        let fields = Self::fields(size, &self.page);
        if let Page::Edit { focus, .. } = &mut self.page
            && let Some(i) = fields.iter().position(|r| r.contains(cursor))
        {
            *focus = i;
        }
        if !matches!(self.page, Page::Servers { .. }) {
            return None;
        }
        let list = self.list(size);
        if cursor.0 >= list.bar_x && list.holds(cursor.1) && list.scrollbar_thumb().is_some() {
            self.bar_drag = Some((cursor.1, list.clamp(self.scroll)));
            return None;
        }
        let slot = self.slot_at(size)?;
        if slot == self.servers.len() {
            return None;
        }
        let area = self.rows_area(size);
        if slot < self.servers.len() {
            let icon = Self::icon_rect(area, slot);
            if icon.contains(cursor) {
                let up = cursor.1 < icon.y + ICON / 2.0;
                if (up && slot > 0) || (!up && slot + 1 < self.servers.len()) {
                    self.move_by(slot, if up { -1 } else { 1 });
                    return None;
                }
            }
            let row = Self::row_rect(area, slot);
            self.drag = Some(Drag {
                row: slot,
                start: cursor,
                grab: (cursor.0 - row.x, cursor.1 - row.y),
                target: slot,
                active: false,
            });
        }
        let now = Instant::now();
        let double = matches!(self.last_click, Some((r, t)) if r == slot && now.duration_since(t) < Duration::from_millis(400));
        self.page = Page::Servers {
            selected: Some(slot),
        };
        self.last_click = Some((slot, now));
        if double {
            self.drag = None;
            return self.act(Action::Join, lang);
        }
        None
    }

    pub fn drag_move(&mut self, size: (f32, f32)) {
        let area = self.rows_area(size);
        let Some(drag) = &mut self.drag else {
            return;
        };
        let (dx, dy) = (self.cursor.0 - drag.start.0, self.cursor.1 - drag.start.1);
        if !drag.active {
            if dx * dx + dy * dy < DRAG_START * DRAG_START {
                return;
            }
            drag.active = true;
        }
        let count = self.servers.len() as f32;
        drag.target = ((self.cursor.1 - area.y) / ROW_H).floor().clamp(0.0, count) as usize;
    }

    fn drag_autoscroll(&mut self) {
        let size = self.last_size;
        if !self.drag.is_some_and(|drag| drag.active) {
            return;
        }
        let list = self.list(size);
        let edge = ROW_H / 2.0;
        let step = if self.cursor.1 < list.top + edge {
            -2.0
        } else if self.cursor.1 > list.bottom - edge {
            2.0
        } else {
            return;
        };
        self.scroll = list.clamp(self.scroll + step);
        self.drag_move(size);
    }

    pub fn release(&mut self) {
        self.bar_drag = None;
        let Some(drag) = self.drag.take() else {
            return;
        };
        if drag.active {
            let to = self.drop_index(drag);
            self.move_server(drag.row, to);
        }
    }

    fn next_slot(&self, from: Option<usize>, up: bool) -> Option<usize> {
        let header = self.servers.len();
        let total = self.slot_count().checked_sub(1)?;
        if total == 0 {
            return None;
        }
        let current = from.map(|i| if i > header { i - 1 } else { i });
        let next = match (current, up) {
            (None, true) => total - 1,
            (None, false) => 0,
            (Some(i), true) => i.saturating_sub(1),
            (Some(i), false) => (i + 1).min(total - 1),
        };
        Some(if next >= header { next + 1 } else { next })
    }

    pub fn key(
        &mut self,
        code: KeyCode,
        text: Option<&str>,
        shift: bool,
        lang: &Arc<Translations>,
    ) -> Option<MenuEvent> {
        if let Some(worlds) = &mut self.worlds {
            let outcome = worlds.key(code, text, self.last_size);
            return self.worlds_outcome(outcome);
        }
        if self.notice.is_some() && self.page == Page::Title {
            if matches!(
                code,
                KeyCode::Escape | KeyCode::Enter | KeyCode::NumpadEnter
            ) {
                self.notice = None;
            }
            return None;
        }
        match code {
            KeyCode::Escape => {
                let back = match self.page {
                    Page::Title => return None,
                    Page::Connecting { .. } | Page::LoadingTerrain { .. } => Action::CancelConnect,
                    _ => Action::Back,
                };
                return self.act(back, lang);
            }
            KeyCode::Enter | KeyCode::NumpadEnter => match &self.page {
                Page::Edit { .. } | Page::Direct { .. } => return self.act(Action::Done, lang),
                Page::Servers { selected: Some(_) } => return self.act(Action::Join, lang),
                _ => {}
            },
            KeyCode::ShiftRight if matches!(self.page, Page::Title) => {
                return Some(MenuEvent::Mods);
            }
            KeyCode::Tab => {
                if let Page::Edit { focus, .. } = &mut self.page {
                    *focus = (*focus + 1) % 2;
                }
            }
            KeyCode::ArrowUp | KeyCode::ArrowDown => {
                if let Page::Servers { selected } = self.page {
                    let up = code == KeyCode::ArrowUp;
                    if shift {
                        if let Some(i) = selected {
                            self.move_by(i, if up { -1 } else { 1 });
                        }
                    } else {
                        let next = self.next_slot(selected, up);
                        self.page = Page::Servers { selected: next };
                        if let Some(slot) = next {
                            self.show_slot(slot, self.last_size);
                        }
                    }
                }
            }
            KeyCode::Delete => {
                if matches!(self.page, Page::Servers { selected: Some(_) }) {
                    return self.act(Action::Delete, lang);
                }
            }
            KeyCode::Backspace => {
                if let Some(field) = self.focused_field() {
                    field.backspace();
                }
            }
            _ => {
                if let (Some(text), Some(field)) = (text, self.focused_field()) {
                    field.type_text(text);
                }
            }
        }
        None
    }

    pub fn edit(
        &mut self,
        code: KeyCode,
        ctrl: bool,
        shift: bool,
        clipboard: &mut dyn Clipboard,
    ) -> bool {
        if let Some(worlds) = &mut self.worlds {
            return worlds.edit(code, ctrl, shift, clipboard);
        }
        self.focused_field()
            .is_some_and(|field| field.press(code, ctrl, shift, clipboard))
    }

    fn focused_field(&mut self) -> Option<&mut Field> {
        match &mut self.page {
            Page::Edit {
                name,
                address,
                focus,
                ..
            } => Some(if *focus == 0 { name } else { address }),
            Page::Direct { address } => Some(address),
            _ => None,
        }
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        font: &BitmapFont,
        now: Instant,
        accent: u32,
        lang: &Arc<Translations>,
    ) {
        self.last_size = ui.size();
        if let Some(worlds) = &mut self.worlds {
            worlds.draw(ui, font, now);
            return;
        }
        self.sync_slots();
        if matches!(self.page, Page::Servers { .. }) {
            self.clamp_scroll(ui.size());
        }
        if self.icons_dirty && matches!(self.page, Page::Servers { .. }) {
            self.refresh_icons();
        }
        let size = ui.size();
        let (w, h) = size;
        let palette = Palette::new(accent);
        let title = self.page == Page::Title;
        // The renderer draws the panorama behind the UI on these pages.
        let panorama = self.panorama && matches!(self.page, Page::Title | Page::Servers { .. });
        let look = self.look.clone();
        let inks = if title { self.title_inks(size) } else { None };
        if !panorama {
            if title {
                palette.backdrop(ui);
                match (&look, self.wallpaper) {
                    (Some(look), Some((_, alpha))) => draw_look_background(ui, look, size, alpha),
                    (None, Some((aspect, alpha))) => {
                        ui.image(0.0, 0.0, w, h, aspect, mako_render::rgba(WHITE, alpha));
                        ui.rect(0.0, 0.0, w, h, mako_render::rgba(0, 0.22 * alpha), 0.0);
                    }
                    _ => {}
                }
            } else {
                widgets::background(ui);
            }
        }
        let elapsed = now.saturating_duration_since(self.started_at).as_millis();
        let blink = (elapsed / 300).is_multiple_of(2);
        if title && let Some(text) = coins::take_toast() {
            self.coin_toast = Some((text, now));
        }
        if self
            .coin_toast
            .as_ref()
            .is_some_and(|(_, at)| now.saturating_duration_since(*at) >= COIN_TOAST_FOR)
        {
            self.coin_toast = None;
        }
        match &self.page {
            Page::Title => {
                let layout = self.title_layout(size);
                if let Some(balance) = coins::balance() {
                    let text = coins::label(balance);
                    let right = if self.accounts_available {
                        profile_chip::rect(w, self.profile_top(), &self.username).x - coin_pill::GAP
                    } else {
                        w - coin_pill::GAP
                    };
                    let top = self.profile_top();
                    let pill = coin_pill::rect(right, top, font.width(&text));
                    coin_pill::draw(ui, font, pill, &text);
                    if let Some((toast, _)) = &self.coin_toast {
                        let rect = coin_pill::toast_rect(
                            pill.x + pill.w,
                            top + coin_pill::HEIGHT + 4.0,
                            font.width(toast),
                        );
                        coin_pill::draw_toast(ui, font, rect, toast);
                    }
                }
                let alpha = self.wallpaper.map_or(0.0, |(_, alpha)| alpha);
                if let Some(pool) = look.as_ref().and_then(|look| look.particles.as_deref()) {
                    crate::theme_particles::draw(ui, pool, size, elapsed as f32 / 1000.0, alpha);
                }
                if let Some(look) = look.as_ref() {
                    for figure in &look.figures {
                        draw_look_figure(ui, *figure, size, alpha);
                    }
                }
                if let Some(art) = look.as_ref().and_then(|look| look.art) {
                    draw_look_art(ui, art, size, alpha);
                }
                let logo_ink = inks.map(|inks| inks.logo);
                let theme_logo = look.as_ref().and_then(|look| look.logo);
                if layout.logo_size > 0.0
                    && let Some(part) = theme_logo
                {
                    let full = layout.logo_size * mako_render::ui::LINE_HEIGHT;
                    let height = full.min((w - 24.0).max(0.0) / part.aspect.max(0.01));
                    let width = height * part.aspect;
                    let (x, y) = ((w - width) / 2.0, layout.logo_top + (full - height) / 2.0);
                    ui.rounded_image_region(
                        x,
                        y,
                        width,
                        height,
                        part.aspect,
                        part.region,
                        mako_render::rgba(WHITE, alpha),
                        0.0,
                    );
                } else if layout.logo_size > 0.0 {
                    let mut logo = layout.logo_size;
                    let (width, _) = crate::brand::lockup_size(ui, logo, true);
                    if width > w - 24.0 {
                        logo *= (w - 24.0).max(0.0) / width;
                    }
                    let (width, height) = crate::brand::lockup_size(ui, logo, true);
                    let full = layout.logo_size * mako_render::ui::LINE_HEIGHT;
                    let (x, y) = ((w - width) / 2.0, layout.logo_top + (full - height) / 2.0);
                    // The brand mark keeps its own colours on every picture; a light picture gets a soft
                    // dark backing of the strength it needs instead (`launcher_look::Shown::light_ink`).
                    if let Some(ink) = logo_ink {
                        logo_backing(ui, ink.scrim * alpha, (x, y, width, height));
                    }
                    let shadow = crate::brand::Colors::flat(mako_render::rgba(0, 0.55));
                    crate::brand::lockup(ui, (x + 1.0, y + 1.0), logo, true, shadow);
                    crate::brand::lockup(ui, (x, y), logo, true, palette.brand);
                }
                if let Some(offer) = &self.import_offer {
                    let (import_x, _) = Self::offer_buttons_x(w);
                    let max = (import_x - OFFER_MARGIN * 2.0).max(0.0);
                    let lines = offer_lines(ui, font, offer, max);
                    let banner_h = offer_banner_height(lines.len());
                    ui.rect(0.0, 0.0, w, banner_h, mako_render::rgba(0, 0.65), 0.0);
                    if !lines.is_empty() {
                        let start_y = if lines.len() == 1 {
                            (banner_h - 8.0) / 2.0
                        } else {
                            let text_h = lines.len() as f32 * LINE;
                            ((banner_h - text_h) / 2.0).floor().max(2.0)
                        };
                        for (i, line) in lines.iter().enumerate() {
                            font.draw(
                                ui,
                                OFFER_MARGIN,
                                start_y + i as f32 * LINE,
                                line,
                                rgb(WHITE),
                            );
                        }
                    }
                }
                let note_y = h - 3.0 - ui.line_height(NOTE_SIZE);
                let footer = inks.map(|inks| inks.footer);
                let grey = footer.map_or(mako_render::rgba(WHITE, 0.55), |ink| {
                    mako_render::rgba(ink.color, 0.8)
                });
                let version = match self.version {
                    ProtocolVersion::V1_8_9 => "Mako Client 1.8.9",
                    ProtocolVersion::V1_21_11 => "Mako Client 1.21.11",
                };
                let note = "Not affiliated with Mojang or Microsoft";
                let line = ui.line_height(NOTE_SIZE);
                let version_w = ui.text_width(version, NOTE_SIZE, Weight::Regular);
                let width = ui.text_width(note, NOTE_SIZE, Weight::Regular);
                if let Some(ink) = footer {
                    // Small shades behind the two notes only, where the picture needs them.
                    let small = |ui: &mut Ui, x: f32, text_w: f32| {
                        if ink.scrim > 0.0 {
                            let color = crisp_shade(ink);
                            ui.rect(x - 3.0, note_y - 1.0, text_w + 6.0, line + 2.0, color, 3.0);
                        }
                    };
                    small(ui, 6.0, version_w);
                    small(ui, w - width - 6.0, width);
                }
                ui.text(6.0, note_y, version, NOTE_SIZE, Weight::Regular, grey);
                ui.text(
                    w - width - 6.0,
                    note_y,
                    note,
                    NOTE_SIZE,
                    Weight::Regular,
                    grey,
                );
                if let Some(lines) = self.notice {
                    ui.rect(0.0, 0.0, w, h, mako_render::rgba(0, 0.6), 0.0);
                    let (top, height, _) = Self::notice_panel(h, lines.len());
                    let panel_w = SAFE_PANEL_W.min(w - 8.0);
                    ui.rect(
                        (w - panel_w) / 2.0,
                        top,
                        panel_w,
                        height,
                        mako_render::rgba(0, 0.85),
                        0.0,
                    );
                    for (index, line) in lines.iter().enumerate() {
                        let color = if index == 0 { YELLOW } else { WHITE };
                        font.draw_centered(
                            ui,
                            w / 2.0,
                            top + SAFE_PAD + index as f32 * SAFE_LINE_H,
                            line,
                            rgb(color),
                        );
                    }
                }
            }
            Page::Servers { selected } => {
                let list = self.list(size);
                let area = self.rows_area(size);
                ui.rect(
                    0.0,
                    list.top,
                    w,
                    list.bottom - list.top,
                    mako_render::rgba(0, 0.65),
                    0.0,
                );
                let drag = self.drag.filter(|d| d.active);
                for slot in 0..self.slot_count() {
                    let row = Self::row_rect(area, slot);
                    if row.y + ROW_H < list.top {
                        continue;
                    }
                    if row.y > list.bottom {
                        break;
                    }
                    if drag.is_some_and(|d| d.row == slot) {
                        continue;
                    }
                    if *selected == Some(slot) {
                        ui.rect(
                            row.x - 2.0,
                            row.y - 2.0,
                            row.w + 4.0,
                            ROW_H,
                            rgb(DARK_GRAY),
                            0.0,
                        );
                        ui.rect(
                            row.x - 1.0,
                            row.y - 1.0,
                            row.w + 2.0,
                            ROW_H - 2.0,
                            rgb(0),
                            0.0,
                        );
                    }
                    self.draw_slot(ui, font, slot, row, elapsed);
                }
                if self.servers.is_empty() && self.lan_games().is_empty() {
                    font.draw_centered(
                        ui,
                        w / 2.0,
                        area.y + ROW_H + 12.0,
                        "Enter an address with Direct Connect or Add Server.",
                        rgb(GRAY),
                    );
                }
                if let Some(drag) = drag {
                    let line = area.y + drag.target as f32 * ROW_H;
                    ui.rect(area.x - 2.0, line - 1.0, area.w + 4.0, 2.0, rgb(WHITE), 0.0);
                    let row = Rect::new(
                        self.cursor.0 - drag.grab.0,
                        self.cursor.1 - drag.grab.1,
                        area.w,
                        ROW_H,
                    );
                    ui.rect(row.x, row.y, row.w, row.h, mako_render::rgba(0, 0.7), 0.0);
                    ui.stroke(row.x, row.y, row.w, row.h, rgb(DARK_GRAY), 0.0, 1.0);
                    self.draw_saved(ui, font, drag.row, row);
                }
                list.draw_front(ui, self.scroll);
                self.ping_tooltip(ui, font, size);
                let title = self
                    .lang
                    .get("multiplayer.title")
                    .unwrap_or("Play Multiplayer");
                font.draw_centered(ui, w / 2.0, 20.0, title, rgb(WHITE));
            }
            Page::Edit {
                name,
                address,
                focus,
                ..
            } => {
                let title = self
                    .lang
                    .get("addServer.title")
                    .unwrap_or("Edit Server Info");
                font.draw_centered(ui, w / 2.0, 17.0, title, rgb(WHITE));
                let fields = Self::fields(size, &self.page);
                font.draw(
                    ui,
                    fields[0].x,
                    fields[0].y - 13.0,
                    "Server Name",
                    rgb(GRAY),
                );
                name.draw(ui, font, fields[0], *focus == 0, blink);
                font.draw(
                    ui,
                    fields[1].x,
                    fields[1].y - 12.0,
                    "Server Address",
                    rgb(GRAY),
                );
                address.draw(ui, font, fields[1], *focus == 1, blink);
            }
            Page::Direct { address } => {
                font.draw_centered(ui, w / 2.0, 20.0, "Direct Connect", rgb(WHITE));
                let fields = Self::fields(size, &self.page);
                font.draw(
                    ui,
                    fields[0].x,
                    fields[0].y - 16.0,
                    "Server Address",
                    rgb(GRAY),
                );
                address.draw(ui, font, fields[0], true, blink);
            }
            Page::ConfirmDelete { index } => {
                let question = self
                    .lang
                    .get("selectServer.deleteQuestion")
                    .unwrap_or("Are you sure you want to remove this server?");
                let name = self
                    .servers
                    .get(*index)
                    .map(|entry| entry.name.as_str())
                    .unwrap_or_default();
                let warning = format!(
                    "'{name}' {}",
                    self.lang
                        .get("selectServer.deleteWarning")
                        .unwrap_or("will be lost forever! (A long time!)")
                );
                font.draw_centered(ui, w / 2.0, 70.0, question, rgb(WHITE));
                font.draw_centered(ui, w / 2.0, 90.0, &warning, rgb(WHITE));
            }
            Page::Accounts { status, .. } => {
                let adding = matches!(status, AccountStatus::Adding(_));
                let heading = if adding {
                    "Add Account"
                } else {
                    "Switch Account"
                };
                font.draw_centered(ui, w / 2.0, 20.0, heading, rgb(WHITE));
                match status {
                    AccountStatus::Adding(stage) => {
                        let mut y = h / 2.0 - 50.0;
                        let mut line = |ui: &mut Ui, text: &str, color: u32| {
                            for part in wrap(ui, font, text, w - 16.0) {
                                font.draw_centered(ui, w / 2.0, y, &part, rgb(color));
                                y += LINE;
                            }
                        };
                        match stage {
                            AddStage::Starting => {
                                line(ui, "Starting Microsoft sign-in...", WHITE);
                            }
                            AddStage::Browser => {
                                line(ui, "Finish sign-in in your browser...", WHITE);
                                line(ui, "Mako Launcher opened the Microsoft page.", GRAY);
                            }
                            AddStage::Code {
                                user_code,
                                verification_uri,
                            } => {
                                line(ui, "Open this page on any device:", WHITE);
                                line(ui, verification_uri, YELLOW);
                                line(ui, "Then enter this code:", WHITE);
                                let x = 2.0
                                    * ((w / 4.0).floor() - (font.width(user_code) / 2.0).floor());
                                font.draw_scaled(
                                    ui,
                                    (x, y + 4.0),
                                    user_code,
                                    rgb(YELLOW),
                                    2.0,
                                    true,
                                );
                            }
                            AddStage::Checking => {
                                line(ui, "Checking your Minecraft license...", WHITE);
                            }
                        }
                    }
                    AccountStatus::ConfirmRemove(account) => {
                        dim(ui);
                        let question = format!("Remove account {}?", account.name);
                        font.draw_centered(ui, w / 2.0, 70.0, &question, rgb(WHITE));
                        font.draw_centered(
                            ui,
                            w / 2.0,
                            90.0,
                            "You will need to sign in again to use it.",
                            rgb(GRAY),
                        );
                    }
                    _ => {
                        let mut y = Self::account_status_y(h);
                        let hint = self.items(size).into_iter().any(|item| {
                            matches!(item.id, Action::AskRemove(_))
                                && !item.enabled
                                && item.rect.contains(self.cursor)
                        });
                        let (text, color) = match status {
                            AccountStatus::Loading => (
                                Cow::Borrowed("Asking Mako Launcher for your accounts..."),
                                GRAY,
                            ),
                            AccountStatus::Ready if hint => (
                                Cow::Borrowed("Switch to another account to remove this one."),
                                GRAY,
                            ),
                            AccountStatus::Ready => (Cow::Borrowed(""), GRAY),
                            AccountStatus::Switching(name) => {
                                (Cow::Owned(format!("Signing in as {name}...")), WHITE)
                            }
                            AccountStatus::Removing(name) => {
                                (Cow::Owned(format!("Removing {name}...")), WHITE)
                            }
                            AccountStatus::Failed(message) => {
                                (Cow::Borrowed(message.as_str()), RED)
                            }
                            AccountStatus::Adding(_) | AccountStatus::ConfirmRemove(_) => {
                                (Cow::Borrowed(""), GRAY)
                            }
                        };
                        for line in wrap(ui, font, &text, w - 16.0)
                            .into_iter()
                            .take(ACCOUNT_STATUS_LINES)
                        {
                            font.draw_centered(ui, w / 2.0, y, &line, rgb(color));
                            y += LINE;
                        }
                    }
                }
            }
            Page::Connecting { target } | Page::LoadingTerrain { target } => {
                let dots = ".".repeat((elapsed / 400 % 4) as usize);
                let message = if matches!(self.page, Page::LoadingTerrain { .. }) {
                    "Waiting for spawn"
                } else {
                    "Connecting to the server"
                };
                font.draw_centered(
                    ui,
                    w / 2.0,
                    h / 2.0 - 30.0,
                    &format!("{message}{dots}"),
                    rgb(WHITE),
                );
                font.draw_centered(ui, w / 2.0, h / 2.0 - 15.0, target, rgb(GRAY));
            }
            Page::Disconnected { kind, reason } => {
                background(ui);
                dim(ui);
                let lift = if self.reconnect_shown() { 24.0 } else { 0.0 };
                font.draw_centered(
                    ui,
                    w / 2.0,
                    h / 2.0 - 40.0 - lift,
                    &kind.title(lang),
                    rgb(GRAY),
                );
                let mut y = h / 2.0 - 20.0 - lift;
                if reason.contains('\u{a7}') {
                    // A server reason with colour codes, such as "§cBanned".
                    let spans = chat::legacy(reason, rgb(WHITE));
                    for line in wrap_spans(font, &spans, w - 40.0).iter().take(5) {
                        let width = spans_width(font, line);
                        draw_spans(font, ui, ((w - width) / 2.0, y), line, 1.0, true);
                        y += LINE;
                    }
                } else {
                    for line in wrap(ui, font, reason, w - 40.0).into_iter().take(5) {
                        font.draw_centered(ui, w / 2.0, y, &line, rgb(WHITE));
                        y += LINE;
                    }
                }
            }
        }
        let mut tip = None;
        let vanilla = self.button_style == ButtonStyle::Vanilla;
        let shape = Glass {
            radius: self.look_radius().unwrap_or(MAIN_RADIUS),
            hover_edge: if look.is_some() {
                palette.accent
            } else {
                rgba(WHITE, 0.42)
            },
        };
        for item in self.items(size) {
            let hover = item.rect.contains(self.cursor);
            if title && item.id == Action::Accounts {
                profile_chip::draw(ui, font, item.rect, &self.profile, self.cursor);
            } else if title
                && vanilla
                && let Some(glyph) = bar_glyph(item.id)
            {
                widgets::button(ui, font, item.rect, "", true, self.cursor);
                vanilla_bar_icon(ui, item.rect, glyph, hover);
                if hover {
                    tip = Some((item.rect, item.label));
                }
            } else if title && vanilla && main_glyph(item.id).is_some() {
                widgets::button(ui, font, item.rect, &item.label, item.enabled, self.cursor);
            } else if title && let Some(glyph) = main_glyph(item.id) {
                main_button(ui, shape, item.rect, glyph, &item.label, hover);
            } else if title && let Some(glyph) = bar_glyph(item.id) {
                bar_button(ui, shape, item.rect, glyph, hover, item.id == Action::Quit);
                if hover {
                    tip = Some((item.rect, item.label));
                }
            } else if title {
                widgets::title_button(
                    ui,
                    font,
                    item.rect,
                    &item.label,
                    item.enabled,
                    hover,
                    palette,
                );
            } else {
                widgets::button(ui, font, item.rect, &item.label, item.enabled, self.cursor);
                match item.id {
                    Action::PickAccount(i) => self.draw_account_head(ui, i, item.rect),
                    Action::AskRemove(_) => {
                        Self::draw_cross(ui, item.rect, item.enabled, self.cursor)
                    }
                    _ => {}
                }
            }
        }
        if let Some((rect, label)) = tip {
            if vanilla {
                let spans = [Span {
                    text: label.to_string(),
                    color: rgb(WHITE),
                    format: Default::default(),
                }];
                draw_tooltip_above(ui, font, &spans, (rect.x, rect.y, rect.w));
            } else {
                bar_tooltip(ui, rect, &label);
            }
        }
    }

    fn draw_account_head(&self, ui: &mut Ui, index: usize, row: Rect) {
        let Page::Accounts { accounts, .. } = &self.page else {
            return;
        };
        let Some(account) = accounts.get(index) else {
            return;
        };
        let (face, model) = self.account_faces.get(index).copied().unwrap_or_else(|| {
            let uuid = crate::net::parse_uuid(&account.uuid).unwrap_or(0);
            (None, SkinModel::default_for(uuid))
        });
        let size = ACCOUNT_HEAD;
        let y = row.y + ((row.h - size) / 2.0).floor();
        crate::heads::draw_sized(ui, row.x + 3.0, y, size, model, face);
    }

    fn draw_cross(ui: &mut Ui, rect: Rect, enabled: bool, cursor: (f32, f32)) {
        let color = match (enabled, rect.contains(cursor)) {
            (false, _) => 0xa0a0a0,
            (true, true) => 0xffffa0,
            (true, false) => 0xe0e0e0,
        };
        let (cx, cy) = (
            rect.x + (rect.w / 2.0).floor(),
            rect.y + (rect.h / 2.0).floor(),
        );
        for k in 0..CROSS {
            let d = k as f32 - (CROSS as f32 - 1.0) / 2.0;
            for x in [cx + d, cx - d] {
                ui.rect(x, cy + d, 1.0, 1.0, rgb(color), 0.0);
            }
        }
    }

    fn draw_slot(&self, ui: &mut Ui, font: &BitmapFont, slot: usize, row: Rect, elapsed: u128) {
        if slot < self.servers.len() {
            self.draw_saved(ui, font, slot, row);
            self.draw_arrows(ui, slot, row);
        } else if slot == self.servers.len() {
            let scanning = self
                .lang
                .get("lanServer.scanning")
                .unwrap_or("Scanning for games on your local network");
            // centred on the whole list, scroll bar included
            let cx = row.x + (row.w + 4.0) / 2.0;
            let dots = SCAN_DOTS[(elapsed / 300 % 4) as usize];
            for (text, y, color) in [(scanning, 12.0, WHITE), (dots, 21.0, DARK_GRAY)] {
                let x = (cx - font.rendered_width(ui, text) / 2.0).round();
                font.draw_flat(ui, x, row.y + y, text, rgb(color));
            }
        } else if let Some(index) = self.lan_slot(slot) {
            self.draw_lan(ui, font, &self.lan_games()[index], row);
        }
    }

    fn draw_saved(&self, ui: &mut Ui, font: &BitmapFont, index: usize, row: Rect) {
        let entry = &self.servers[index];
        let icon = self.pings.get(index).and_then(|slot| slot.icon);
        self.draw_icon(ui, icon, row);
        font.draw_flat(ui, row.x + TEXT_X, row.y + 1.0, &entry.name, rgb(WHITE));
        self.draw_ping(ui, font, index, row);
    }

    fn draw_lan(&self, ui: &mut Ui, font: &BitmapFont, game: &lan::Game, row: Rect) {
        let x = row.x + TEXT_X;
        let title = self.lang.get("lanServer.title").unwrap_or("LAN World");
        font.draw_flat(ui, x, row.y + 1.0, title, rgb(WHITE));
        font.draw_flat(ui, x, row.y + 12.0, &game.motd, rgb(0x808080));
        font.draw_flat(
            ui,
            x,
            row.y + 23.0,
            &game.address.to_string(),
            rgb(0x303030),
        );
    }

    fn draw_icon(&self, ui: &mut Ui, icon: Option<u16>, row: Rect) {
        let (x, y) = (row.x + ICON_X, row.y);
        match icon {
            Some(slot) => ui.icon(x, y, ICON, ICON, slot, rgb(WHITE)),
            None => ui.rect(x, y, ICON, ICON, rgb(0x202020), 0.0),
        }
    }

    fn draw_arrows(&self, ui: &mut Ui, slot: usize, row: Rect) {
        if self.drag.is_some_and(|drag| drag.active) {
            return;
        }
        let icon = Rect::new(row.x + ICON_X, row.y, ICON, ICON);
        if !icon.contains(self.cursor) {
            return;
        }
        let cx = icon.x + ICON / 2.0;
        if slot > 0 {
            ui.rect(
                icon.x,
                icon.y,
                ICON,
                ICON / 2.0,
                mako_render::rgba(0, 0.55),
                0.0,
            );
            arrow(ui, cx, icon.y + 5.0, true);
        }
        if slot + 1 < self.servers.len() {
            ui.rect(
                icon.x,
                icon.y + ICON / 2.0,
                ICON,
                ICON / 2.0,
                mako_render::rgba(0, 0.55),
                0.0,
            );
            arrow(ui, cx, icon.y + ICON / 2.0 + 5.0, false);
        }
    }

    fn draw_ping(&self, ui: &mut Ui, font: &BitmapFont, i: usize, row: Rect) {
        let x = row.x + TEXT_X;
        let y = row.y;
        match self.pings.get(i).map(|slot| &slot.ping) {
            Some(Ping::Online {
                motd,
                online,
                max,
                millis,
                version,
                protocol,
                favicon: _,
            }) => {
                for (number, line) in motd_lines(font, motd, motd_width(row)).iter().enumerate() {
                    draw_spans(
                        font,
                        ui,
                        (x, y + MOTD_Y + number as f32 * LINE),
                        line,
                        1.0,
                        false,
                    );
                }
                let mismatch = protocol.is_some_and(|p| p != self.version.number());
                if mismatch {
                    if let Some(version) = version {
                        let label = chat::legacy(version, rgb(DARK_RED));
                        let width = spans_width(font, &label);
                        draw_spans(
                            font,
                            ui,
                            (row.x + row.w - width - COUNT_GAP, y + 1.0),
                            &label,
                            1.0,
                            false,
                        );
                    }
                } else if let (Some(online), Some(max)) = (online, max) {
                    let (online, max) = (online.to_string(), max.to_string());
                    let width = font.rendered_width(ui, &online)
                        + font.rendered_width(ui, "/")
                        + font.rendered_width(ui, &max);
                    let mut pen = row.x + row.w - width - COUNT_GAP;
                    for (text, color) in [
                        (&online[..], 0xaaaaaa),
                        ("/", 0x555555),
                        (&max[..], 0xaaaaaa),
                    ] {
                        pen += font.draw_flat(ui, pen, y + 1.0, text, rgb(color));
                    }
                }
                let level = if mismatch {
                    5
                } else {
                    millis.map_or(5, |m| ping_icon(m.min(i32::MAX as u128) as i32) as usize)
                };
                self.draw_ping_icon(ui, row, level);
            }
            Some(Ping::Failed(_)) => {
                font.draw_flat(ui, x, y + MOTD_Y, "Can't connect to server.", rgb(DARK_RED));
                self.draw_ping_icon(ui, row, 5);
            }
            _ => {
                font.draw_flat(ui, x, y + MOTD_Y, "Pinging...", rgb(GRAY));
            }
        }
    }

    /// The ping sprite of `icons.png`: five levels from full bars to one red bar, then the crossed-out one.
    fn draw_ping_icon(&self, ui: &mut Ui, row: Rect, level: usize) {
        ui.sprite(
            row.x + row.w - PING_ICON_FROM_RIGHT,
            row.y,
            PING_ICON_W,
            PING_ICON_H,
            icon(
                0.0,
                176.0 + level as f32 * PING_ICON_H,
                PING_ICON_W,
                PING_ICON_H,
            ),
            rgb(WHITE),
        );
    }

    fn ping_tooltip(&self, ui: &mut Ui, font: &BitmapFont, size: (f32, f32)) {
        let area = self.rows_area(size);
        let list = self.list(size);
        if !list.holds(self.cursor.1) || self.drag.is_some_and(|d| d.active) {
            return;
        }
        let slot = ((self.cursor.1 - area.y) / ROW_H).floor();
        if slot < 0.0 || slot as usize >= self.servers.len() {
            return;
        }
        let row = Self::row_rect(area, slot as usize);
        let icon = Rect::new(
            row.x + row.w - PING_ICON_FROM_RIGHT,
            row.y,
            PING_ICON_W,
            PING_ICON_H,
        );
        if !icon.contains(self.cursor) {
            return;
        }
        let Some(text) = self
            .pings
            .get(slot as usize)
            .map(|s| ping_hover(&s.ping, self.version.number()))
        else {
            return;
        };
        let spans = [Span {
            text,
            color: rgb(WHITE),
            format: Default::default(),
        }];
        draw_tooltip(ui, font, &spans, self.cursor);
    }
}

fn main_glyph(id: Action) -> Option<Glyph> {
    match id {
        Action::Singleplayer => Some(Glyph::Person),
        Action::Multiplayer => Some(Glyph::People),
        Action::Store => Some(Glyph::Cart),
        Action::Themes => Some(Glyph::Palette),
        _ => None,
    }
}

fn bar_glyph(id: Action) -> Option<Glyph> {
    match id {
        Action::Mods => Some(Glyph::All),
        Action::Locker => Some(Glyph::Locker),
        Action::Options => Some(Glyph::Gear),
        Action::Quit => Some(Glyph::Power),
        _ => None,
    }
}

/// The shape of the modern title buttons: the corner radius and the edge under the cursor.
#[derive(Clone, Copy)]
struct Glass {
    radius: f32,
    hover_edge: mako_render::Color,
}

fn glass(ui: &mut Ui, shape: Glass, rect: Rect, hover: bool) {
    let (fill, edge) = if hover {
        (rgba(0x262a33, 0.82), shape.hover_edge)
    } else {
        (rgba(0x0b0d11, 0.66), rgba(WHITE, 0.14))
    };
    ui.rect(rect.x, rect.y, rect.w, rect.h, fill, shape.radius);
    ui.stroke(rect.x, rect.y, rect.w, rect.h, edge, shape.radius, 0.8);
}

/// The backing behind text the picture alone cannot carry: near-solid light or dark, never a milky haze.
fn crisp_shade(ink: crate::launcher_look::Ink) -> mako_render::Color {
    rgba(if ink.dark { 0xf5f8fc } else { 0x0a0d12 }, SHADE_ALPHA)
}

/// How solid the backing behind text over a picture is.
const SHADE_ALPHA: f32 = 0.86;

/// A soft dark glow behind the brand logo over a light picture, darkest behind the logo and fading out past
/// its edges. `scrim` is the black backing the picture needs (`launcher_look::Shown::light_ink`).
fn logo_backing(ui: &mut Ui, scrim: f32, (x, y, w, h): (f32, f32, f32, f32)) {
    // The logo is large and has its own shadow, so it needs less than body text: keep the picture showing.
    let strength = (scrim * 0.6).clamp(0.0, 0.45);
    if strength <= 0.01 {
        return;
    }
    let feather = (h * 0.6).clamp(8.0, 40.0);
    ui.soft_rect(
        x - feather * 0.2,
        y,
        w + feather * 0.4,
        h,
        rgba(0x05070a, strength),
        h * 0.5,
        feather,
    );
}

/// The launcher theme's background over the whole title screen, with its dim.
fn draw_look_background(
    ui: &mut Ui,
    look: &crate::launcher_look::Shown,
    (w, h): (f32, f32),
    alpha: f32,
) {
    let Some(part) = look.background else {
        return;
    };
    let tint = rgba(WHITE, alpha);
    if look.contain {
        let scale = (w / part.aspect).min(h);
        let (pw, ph) = (scale * part.aspect, scale);
        ui.rounded_image_region(
            (w - pw) / 2.0,
            (h - ph) / 2.0,
            pw,
            ph,
            part.aspect,
            part.region,
            tint,
            0.0,
        );
    } else {
        ui.rounded_image_region(0.0, 0.0, w, h, part.aspect, part.region, tint, 0.0);
    }
    if look.dim > 0.0 {
        ui.rect(
            0.0,
            0.0,
            w,
            h,
            rgba(crate::launcher_look::WINDOW_COLOUR, look.dim * alpha),
            0.0,
        );
    }
}

/// The theme's figure standing at the bottom on its side, as on the launcher's Play page.
/// A placed figure: centred on its spot, its height a share of the window's.
fn draw_look_figure(
    ui: &mut Ui,
    figure: crate::launcher_look::Figure,
    (w, h): (f32, f32),
    alpha: f32,
) {
    let height = h * figure.height;
    let width = height * figure.part.aspect;
    ui.rounded_image_region(
        w * figure.x - width / 2.0,
        h * figure.y - height / 2.0,
        width,
        height,
        figure.part.aspect,
        figure.part.region,
        rgba(WHITE, alpha * figure.opacity),
        0.0,
    );
}

fn draw_look_art(ui: &mut Ui, art: crate::launcher_look::Art, (w, h): (f32, f32), alpha: f32) {
    let height = (h * 0.78 * art.scale).min(h);
    let width = (height * art.part.aspect).min(w * 0.45);
    let height = width / art.part.aspect.max(0.01);
    let x = if art.left { w * 0.02 } else { w * 0.98 - width };
    let tint = rgba(WHITE, alpha * art.opacity);
    ui.rounded_image_region(
        x,
        h - height,
        width,
        height,
        art.part.aspect,
        art.part.region,
        tint,
        0.0,
    );
}

fn main_button(ui: &mut Ui, shape: Glass, rect: Rect, glyph: Glyph, label: &str, hover: bool) {
    glass(ui, shape, rect, hover);
    let color = rgba(WHITE, if hover { 1.0 } else { 0.9 });
    let icon = LABEL_SIZE * 0.7;
    let gap = 7.0;
    let text_w = ui.text_width(label, LABEL_SIZE, Weight::SemiBold);
    let left = (rect.x + (rect.w - icon * 2.0 - gap - text_w) / 2.0).round();
    let cy = rect.y + rect.h / 2.0;
    glyph_icon(ui, glyph, (left + icon, cy), icon, color);
    let top = rect.y + (rect.h - ui.line_height(LABEL_SIZE)) / 2.0;
    ui.text(
        left + icon * 2.0 + gap,
        top,
        label,
        LABEL_SIZE,
        Weight::SemiBold,
        color,
    );
}

fn bar_button(ui: &mut Ui, shape: Glass, rect: Rect, glyph: Glyph, hover: bool, danger: bool) {
    if hover && danger {
        ui.rect(
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            rgba(DANGER, 0.85),
            shape.radius,
        );
    } else {
        glass(ui, shape, rect, hover);
    }
    let color = rgba(WHITE, if hover { 1.0 } else { 0.85 });
    let center = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    glyph_icon(ui, glyph, center, rect.w * 0.25, color);
}

fn vanilla_bar_icon(ui: &mut Ui, rect: Rect, glyph: Glyph, hover: bool) {
    let color = rgb(if hover { 0xffffa0 } else { 0xe0e0e0 });
    let center = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    glyph_icon(ui, glyph, center, rect.w * 0.25, color);
}

fn bar_tooltip(ui: &mut Ui, rect: Rect, label: &str) {
    let (w, _) = ui.size();
    let text_w = ui.text_width(label, TIP_SIZE, Weight::SemiBold);
    let line = ui.line_height(TIP_SIZE);
    let (tw, th) = (text_w + 10.0, line + 4.0);
    let x = (rect.x + (rect.w - tw) / 2.0).clamp(2.0, (w - tw - 2.0).max(2.0));
    let y = rect.y - th - 5.0;
    ui.rect(x, y, tw, th, rgba(0x08090c, 0.92), 4.0);
    ui.stroke(x, y, tw, th, rgba(WHITE, 0.18), 4.0, 0.7);
    ui.text(
        x + 5.0,
        y + 2.0,
        label,
        TIP_SIZE,
        Weight::SemiBold,
        rgb(WHITE),
    );
}

fn ping_hover(ping: &Ping, ours: i32) -> String {
    match ping {
        Ping::Pending => "Pinging...".into(),
        Ping::Failed(_) => "No connection".into(),
        Ping::Online {
            protocol, millis, ..
        } => match protocol.map(|p| p.cmp(&ours)) {
            Some(std::cmp::Ordering::Greater) => "Client out of date!".into(),
            Some(std::cmp::Ordering::Less) => "Server out of date!".into(),
            _ => millis.map_or_else(|| "Latency unknown".into(), |ms| format!("{ms}ms")),
        },
    }
}

fn motd_width(row: Rect) -> f32 {
    row.w - TEXT_X - 1.0
}

fn motd_lines(font: &BitmapFont, motd: &[Span], width: f32) -> Vec<Vec<Span>> {
    let mut lines = wrap_spans(font, motd, width);
    lines.truncate(MOTD_LINES);
    lines
}

fn arrow(ui: &mut Ui, cx: f32, top: f32, up: bool) {
    for step in 0..5 {
        let width = 1.0 + step as f32 * 2.0;
        let y = if up {
            top + step as f32
        } else {
            top + 4.0 - step as f32
        };
        ui.rect(cx - width / 2.0, y, width, 1.0, rgb(WHITE), 0.0);
    }
}

fn wrap(ui: &mut Ui, font: &BitmapFont, text: &str, max: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let candidate = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if font.rendered_width(ui, &candidate) > max && !line.is_empty() {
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

fn offer_lines(ui: &mut Ui, font: &BitmapFont, offer: &str, max: f32) -> Vec<String> {
    if max <= 0.0 {
        return Vec::new();
    }
    if font.rendered_width(ui, offer) <= max {
        return vec![offer.to_string()];
    }
    if let Some((head, tail)) = offer.split_once('?') {
        let first = format!("{head}?").trim().to_string();
        let second = tail.trim();
        if !second.is_empty()
            && font.rendered_width(ui, &first) <= max
            && font.rendered_width(ui, second) <= max
        {
            return vec![first, second.to_string()];
        }
    }
    wrap(ui, font, offer, max)
}

fn offer_banner_height(lines: usize) -> f32 {
    if lines <= 1 {
        return OFFER_BANNER_H;
    }
    (lines as f32 * LINE + 8.0).max(OFFER_BANNER_H)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, address: &str) -> ServerEntry {
        ServerEntry {
            name: name.into(),
            address: address.into(),
            icon: None,
            packs: PackMode::Prompt,
        }
    }

    fn slots(pings: Vec<Ping>) -> Vec<Slot> {
        pings
            .into_iter()
            .enumerate()
            .map(|(id, ping)| Slot {
                id: id as u64,
                ping,
                icon: None,
            })
            .collect()
    }

    fn menu() -> Menu {
        let mut m = Menu::new("Tester");
        m.path = None;
        m.servers = vec![entry("Local test server", "127.0.0.1:25570")];
        m.pings = slots(vec![Ping::Pending]);
        m.next_id = 1;
        m
    }

    fn list_menu(names: &[&str]) -> Menu {
        let mut m = menu();
        m.servers = names
            .iter()
            .map(|name| entry(name, "127.0.0.1:25565"))
            .collect();
        m.pings = slots(vec![Ping::Pending; names.len()]);
        m.next_id = names.len() as u64;
        m.page = Page::Servers { selected: None };
        m
    }

    fn click_label(m: &mut Menu, size: (f32, f32), label: &str) -> Option<MenuEvent> {
        let item = m
            .items(size)
            .into_iter()
            .find(|i| i.label == label)
            .expect(label);
        m.set_cursor(item.rect.x + 2.0, item.rect.y + 2.0);
        m.click(size, &Arc::new(Translations::default()))
    }

    fn has_label(m: &Menu, size: (f32, f32), label: &str) -> bool {
        m.items(size).iter().any(|i| i.label == label)
    }

    fn lost_from_server(address_entry: usize) -> Menu {
        let lang = Arc::new(Translations::default());
        let mut m = menu();
        m.page = Page::Servers {
            selected: Some(address_entry),
        };
        assert!(matches!(
            m.act(Action::Join, &lang),
            Some(MenuEvent::Connect(_))
        ));
        m.page = Page::Disconnected {
            kind: DisconnectKind::Lost,
            reason: "Kicked for flying".into(),
        };
        m
    }

    #[test]
    fn reconnect_sits_above_back_and_rejoins_the_same_address_once() {
        let size = (427.0, 240.0);
        let lang = Arc::new(Translations::default());
        let mut m = lost_from_server(0);
        let items = m.items(size);
        let reconnect = items
            .iter()
            .find(|i| i.label == "Reconnect")
            .expect("reconnect");
        let back = items
            .iter()
            .find(|i| i.label == "Back to server list")
            .expect("back");
        assert_eq!(
            (reconnect.rect.w, reconnect.rect.h),
            (back.rect.w, back.rect.h)
        );
        assert_eq!(reconnect.rect.x, back.rect.x);
        assert_eq!(reconnect.rect.y + reconnect.rect.h + 4.0, back.rect.y);

        let Some(MenuEvent::Connect(target)) = click_label(&mut m, size, "Reconnect") else {
            panic!("expected connect");
        };
        assert_eq!((target.host.as_str(), target.port), ("127.0.0.1", 25570));
        assert!(matches!(m.page, Page::Connecting { ref target } if target == "127.0.0.1:25570"));
        assert_eq!(m.act(Action::Reconnect, &lang), None);
    }

    #[test]
    fn reconnect_is_hidden_without_a_server_and_when_the_server_disabled_it() {
        let size = (427.0, 240.0);
        let mut fresh = menu();
        fresh.page = Page::Disconnected {
            kind: DisconnectKind::Failed,
            reason: "Nope".into(),
        };
        assert!(!has_label(&fresh, size, "Reconnect"));

        let mut m = lost_from_server(0);
        assert!(has_label(&m, size, "Reconnect"));
        m.set_reconnect_allowed(false);
        assert!(!has_label(&m, size, "Reconnect"));
        assert!(has_label(&m, size, "Back to server list"));
        assert_eq!(
            m.act(Action::Reconnect, &Arc::new(Translations::default())),
            None
        );
    }

    #[test]
    fn server_list_round_trips_and_survives_bad_files() {
        let dir = std::env::temp_dir().join(format!("mako-menu-test-{}", std::process::id()));
        let path = dir.join("servers.json");
        let list = vec![entry("A", "a.example:25565")];
        save_servers(Some(&path), &list);
        assert_eq!(load_servers(Some(&path)), list);
        std::fs::write(&path, "not json").unwrap();
        assert!(load_servers(Some(&path)).is_empty());
        assert!(load_servers(None).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn title_to_add_server_to_list() {
        let size = (427.0, 240.0);
        let mut m = menu();
        assert_eq!(click_label(&mut m, size, "Multiplayer"), None);
        assert!(matches!(m.page, Page::Servers { selected: None }));
        click_label(&mut m, size, "Add server");
        let lang = Arc::new(Translations::default());
        m.key(KeyCode::Tab, None, false, &lang);
        for c in "play.example.net".chars() {
            m.key(KeyCode::KeyA, Some(&c.to_string()), false, &lang);
        }
        m.key(KeyCode::Enter, None, false, &lang);
        assert_eq!(m.servers.len(), 2);
        assert_eq!(m.servers[1].address, "play.example.net");
        assert_eq!(m.servers[1].name, "Minecraft Server");
    }

    #[test]
    fn add_server_focuses_the_name_and_needs_both_fields() {
        let size = (427.0, 240.0);
        let mut m = menu();
        let lang = Arc::new(Translations::default());
        click_label(&mut m, size, "Multiplayer");
        click_label(&mut m, size, "Add server");
        assert!(matches!(m.page, Page::Edit { focus: 0, .. }));
        m.key(KeyCode::Tab, None, false, &lang);
        for c in "a.b".chars() {
            m.key(KeyCode::KeyA, Some(&c.to_string()), false, &lang);
        }
        let done = m.items(size).into_iter().find(|i| i.label == "Done");
        assert!(done.is_some_and(|i| i.enabled));
        m.key(KeyCode::Tab, None, false, &lang);
        for _ in 0.."Minecraft Server".len() {
            m.key(KeyCode::Backspace, None, false, &lang);
        }
        let done = m.items(size).into_iter().find(|i| i.label == "Done");
        assert!(done.is_some_and(|i| !i.enabled));
        let before = m.servers.len();
        m.key(KeyCode::Enter, None, false, &lang);
        assert_eq!(m.servers.len(), before);
        assert!(matches!(m.page, Page::Edit { .. }));
    }

    #[test]
    fn direct_connect_remembers_the_address() {
        let mut m = menu();
        m.set_direct_address("play.example.com:25566".into());
        assert_eq!(m.direct_address(), "play.example.com:25566");
    }

    #[test]
    fn join_needs_a_selection_and_connects_with_username() {
        let size = (427.0, 240.0);
        let mut m = menu();
        let lang = Arc::new(Translations::default());
        m.open_servers(&lang);
        assert_eq!(click_label(&mut m, size, "Join Server"), None);
        m.key(KeyCode::ArrowDown, None, false, &lang);
        let Some(MenuEvent::Connect(target)) = click_label(&mut m, size, "Join Server") else {
            panic!("expected connect");
        };
        assert_eq!(
            (target.host.as_str(), target.port, target.name.as_str()),
            ("127.0.0.1", 25570, "Tester")
        );
        assert!(matches!(m.page, Page::Connecting { .. }));
        assert_eq!(
            m.key(KeyCode::Escape, None, false, &lang),
            Some(MenuEvent::CancelConnect)
        );
    }

    #[test]
    fn direct_connect_and_delete() {
        let size = (427.0, 240.0);
        let mut m = menu();
        let lang = Arc::new(Translations::default());
        m.open_servers(&lang);
        click_label(&mut m, size, "Direct Connect");
        m.key(KeyCode::KeyA, Some("localhost"), false, &lang);
        assert!(matches!(
            m.key(KeyCode::Enter, None, false, &lang),
            Some(MenuEvent::Connect(_))
        ));
        m.open_servers(&lang);
        m.key(KeyCode::ArrowDown, None, false, &lang);
        m.key(KeyCode::Delete, None, false, &lang);
        assert_eq!(m.servers.len(), 1);
        assert!(matches!(m.page, Page::ConfirmDelete { index: 0 }));
        m.act(Action::ConfirmDelete, &lang);
        assert!(m.servers.is_empty());
    }

    fn accounts() -> Vec<AccountInfo> {
        vec![
            AccountInfo {
                uuid: "069a79f444e94726a5befca90e38aaf5".into(),
                name: "Tester".into(),
                active: true,
            },
            AccountInfo {
                uuid: "853c80ef3c3749fdaa49938b674adae6".into(),
                name: "jeb_".into(),
                active: false,
            },
        ]
    }

    fn eight_accounts() -> Vec<AccountInfo> {
        (0..8)
            .map(|i| AccountInfo {
                uuid: format!("{i:032x}"),
                name: format!("Player{i}"),
                active: i == 0,
            })
            .collect()
    }

    #[test]
    fn account_picker_back_does_not_switch_the_last_account() {
        let scale = crate::hud::gui_scale(1280, 720);
        let size = (1280.0 / scale, 720.0 / scale);
        let mut m = menu();
        m.open_accounts();
        m.show_accounts(eight_accounts());
        m.set_cursor(size.0 / 2.0, size.1 - 18.0);
        assert_eq!(m.click(size, &Arc::new(Translations::default())), None);
        assert_eq!(m.page, Page::Title);
    }

    #[test]
    fn account_picker_can_reach_the_last_account_on_another_page() {
        let size = (1280.0 / 3.0, 240.0);
        let mut m = menu();
        m.open_accounts();
        m.show_accounts(eight_accounts());
        assert!(!has_label(&m, size, "Player7"));
        assert_eq!(click_label(&mut m, size, "Next"), None);
        assert!(has_label(&m, size, "Player7"));
        assert_eq!(click_label(&mut m, size, "Previous"), None);
        assert!(!has_label(&m, size, "Player7"));
        assert_eq!(click_label(&mut m, size, "Next"), None);
        assert_eq!(
            click_label(&mut m, size, "Player7"),
            Some(MenuEvent::SwitchAccount(eight_accounts().pop().unwrap()))
        );
    }

    fn click_id(m: &mut Menu, size: (f32, f32), id: Action) -> Option<MenuEvent> {
        let item = m
            .items(size)
            .into_iter()
            .find(|i| i.id == id)
            .unwrap_or_else(|| panic!("{id:?}"));
        m.set_cursor(item.rect.x + 2.0, item.rect.y + 2.0);
        m.click(size, &Arc::new(Translations::default()))
    }

    fn enabled(m: &Menu, size: (f32, f32), id: Action) -> bool {
        m.items(size)
            .into_iter()
            .find(|i| i.id == id)
            .is_some_and(|i| i.enabled)
    }

    fn status(m: &Menu) -> AccountStatus {
        let Page::Accounts { status, .. } = &m.page else {
            panic!("not on the account page");
        };
        status.clone()
    }

    fn account_page() -> Menu {
        let mut m = menu();
        m.set_accounts_available(true);
        m.open_accounts();
        m.show_accounts(accounts());
        m
    }

    #[test]
    fn removing_an_account_asks_first_and_the_playing_one_cannot_be_removed() {
        let size = (427.0, 240.0);
        let mut m = account_page();
        assert!(!enabled(&m, size, Action::AskRemove(0)));
        assert!(enabled(&m, size, Action::AskRemove(1)));
        assert_eq!(click_id(&mut m, size, Action::AskRemove(0)), None);
        assert_eq!(status(&m), AccountStatus::Ready);

        assert_eq!(click_id(&mut m, size, Action::AskRemove(1)), None);
        assert_eq!(
            status(&m),
            AccountStatus::ConfirmRemove(accounts()[1].clone())
        );
        assert!(has_label(&m, size, "Remove"));
        assert!(!has_label(&m, size, "Back"));
        assert_eq!(click_label(&mut m, size, "Cancel"), None);
        assert_eq!(status(&m), AccountStatus::Ready);

        click_id(&mut m, size, Action::AskRemove(1));
        assert_eq!(
            click_label(&mut m, size, "Remove"),
            Some(MenuEvent::RemoveAccount(accounts()[1].clone()))
        );
        assert_eq!(status(&m), AccountStatus::Removing("jeb_".into()));
        assert!(!enabled(&m, size, Action::PickAccount(1)));
        assert!(!enabled(&m, size, Action::Back));
        m.show_accounts(accounts()[..1].to_vec());
        assert_eq!(status(&m), AccountStatus::Ready);
        assert!(!has_label(&m, size, "jeb_"));
    }

    #[test]
    fn adding_an_account_shows_the_launcher_progress_and_can_be_cancelled() {
        let size = (427.0, 240.0);
        let mut m = account_page();
        assert_eq!(
            click_label(&mut m, size, "Add account"),
            Some(MenuEvent::AddAccount { code: false })
        );
        assert_eq!(status(&m), AccountStatus::Adding(AddStage::Starting));
        assert!(has_label(&m, size, "Use a code instead"));
        assert!(!has_label(&m, size, "Back"));
        assert!(!m.add_progress(AddProgress::Browser));
        assert_eq!(status(&m), AccountStatus::Adding(AddStage::Browser));
        assert_eq!(
            click_label(&mut m, size, "Use a code instead"),
            Some(MenuEvent::AddAccount { code: true })
        );
        assert!(!m.add_progress(AddProgress::Code {
            user_code: "AB12".into(),
            verification_uri: "https://www.microsoft.com/link".into(),
        }));
        assert!(matches!(
            status(&m),
            AccountStatus::Adding(AddStage::Code { .. })
        ));
        assert!(!has_label(&m, size, "Use a code instead"));
        assert_eq!(
            click_label(&mut m, size, "Cancel"),
            Some(MenuEvent::CancelAdd)
        );
        assert_eq!(status(&m), AccountStatus::Loading);
        assert!(!m.add_progress(AddProgress::Checking));
        m.show_accounts(accounts());
        assert_eq!(status(&m), AccountStatus::Ready);

        click_label(&mut m, size, "Add account");
        assert!(m.add_progress(AddProgress::Done));
        assert_eq!(status(&m), AccountStatus::Loading);
        m.show_accounts(eight_accounts());
        assert_eq!(status(&m), AccountStatus::Ready);
        assert!(!enabled(&m, size, Action::AddAccount));
    }

    #[test]
    fn a_failed_request_keeps_its_message_when_the_list_refreshes() {
        let size = (427.0, 240.0);
        let mut m = account_page();
        click_label(&mut m, size, "Add account");
        m.account_failed("Sign-in was cancelled.".into());
        m.show_accounts(accounts());
        assert_eq!(
            status(&m),
            AccountStatus::Failed("Sign-in was cancelled.".into())
        );
        assert!(enabled(&m, size, Action::AddAccount));
        assert!(!m.add_progress(AddProgress::Browser));
    }

    #[test]
    fn listed_accounts_report_their_uuids_for_the_head_lookup() {
        let mut m = account_page();
        assert_eq!(m.account_uuids().len(), 2);
        m.set_account_faces(vec![(Some(3), SkinModel::Slim), (None, SkinModel::Classic)]);
        m.page = Page::Title;
        assert!(m.account_uuids().is_empty());
    }
    #[test]
    fn title_account_button_does_not_open_options_at_a_narrow_gui_size() {
        let scale = crate::hud::gui_scale(1024, 768);
        let lang = Arc::new(Translations::default());
        for size in [(1024.0 / scale, 768.0 / scale), (320.0, 184.0)] {
            let mut m = menu();
            m.set_accounts_available(true);
            let button = m
                .items(size)
                .into_iter()
                .find(|item| item.id == Action::Accounts)
                .unwrap()
                .rect;
            m.set_cursor(button.x + button.w / 2.0, button.y + button.h / 2.0);
            assert_eq!(m.click(size, &lang), Some(MenuEvent::Accounts), "{size:?}");
        }
    }

    #[test]
    fn the_account_button_needs_the_launcher_and_lists_its_accounts() {
        let size = (427.0, 240.0);
        let mut m = menu();
        assert!(!has_label(&m, size, "Account: Tester"));
        m.set_accounts_available(true);
        assert!(matches!(
            click_label(&mut m, size, "Account: Tester"),
            Some(MenuEvent::Accounts)
        ));
        assert!(matches!(
            m.page,
            Page::Accounts {
                status: AccountStatus::Loading,
                ..
            }
        ));
        m.show_accounts(accounts());
        assert_eq!(click_label(&mut m, size, "Tester (playing)"), None);
        let Some(MenuEvent::SwitchAccount(picked)) = click_label(&mut m, size, "jeb_") else {
            panic!("expected a switch");
        };
        assert_eq!(picked.name, "jeb_");
        assert_eq!(click_label(&mut m, size, "Back"), None);
        assert!(matches!(m.page, Page::Accounts { .. }));
        m.account_failed("Sign-in expired".into());
        assert!(matches!(
            click_label(&mut m, size, "jeb_"),
            Some(MenuEvent::SwitchAccount(_))
        ));
        m.account_switched("jeb_");
        assert!(matches!(m.page, Page::Title));
        assert!(has_label(&m, size, "Account: jeb_"));
    }

    #[test]
    fn a_closed_launcher_hides_the_button_and_fails_the_open_list() {
        let size = (427.0, 240.0);
        let mut m = menu();
        m.set_accounts_available(true);
        m.open_accounts();
        m.set_accounts_available(false);
        assert!(matches!(
            &m.page,
            Page::Accounts { status: AccountStatus::Failed(message), .. }
                if message == crate::launcher_link::CLOSED
        ));
        click_label(&mut m, size, "Back");
        assert!(!has_label(&m, size, "Account: Tester"));
    }

    #[test]
    fn every_page_draws() {
        let mut ui = Ui::new();
        let font = BitmapFont::from_atlas(&[]);
        let mut m = menu();
        m.pings = slots(vec![Ping::Failed("refused".into())]);
        let pages = [
            Page::Title,
            Page::Servers { selected: Some(0) },
            Page::Edit {
                index: Some(0),
                name: Field::new("A", 32),
                address: Field::new("b", 64),
                focus: 0,
                packs: PackMode::Prompt,
            },
            Page::ConfirmDelete { index: 0 },
            Page::Direct {
                address: Field::new("x", 64),
            },
            Page::Connecting { target: "x".into() },
            Page::LoadingTerrain { target: "x".into() },
            Page::Disconnected {
                kind: DisconnectKind::Lost,
                reason: "Kicked for flying ".repeat(20),
            },
            Page::Accounts {
                accounts: accounts(),
                status: AccountStatus::Failed("launcher is busy".into()),
                page: 0,
            },
            Page::Accounts {
                accounts: Vec::new(),
                status: AccountStatus::Loading,
                page: 0,
            },
        ];
        for page in pages {
            m.page = page;
            ui.begin(854, 480, 2.0);
            m.draw(
                &mut ui,
                &font,
                Instant::now(),
                mako_mods::DEFAULT_ACCENT,
                &Arc::new(Translations::default()),
            );
        }
        assert!(wrap(&mut ui, &font, "a b c", 1000.0).len() == 1);
    }

    #[test]
    fn singleplayer_comes_first_and_there_are_no_test_worlds() {
        let m = menu();
        let labels: Vec<String> = m
            .items((427.0, 240.0))
            .into_iter()
            .map(|i| i.label.into_owned())
            .collect();
        assert_eq!(labels[0], "Singleplayer");
        assert_eq!(labels[1], "Multiplayer");
        assert!(!labels.iter().any(|l| l == "Demo World" || l == "Practice"));
    }

    #[test]
    fn the_singleplayer_button_opens_the_world_list_and_play_names_the_folder() {
        let guard = tempfile::tempdir().expect("temp dir");
        let mut m = menu();
        m.worlds_root = Some(guard.path().join("singleplayer"));
        let size = (427.0, 240.0);
        let lang = Arc::new(Translations::default());
        assert_eq!(click_label(&mut m, size, "Singleplayer"), None);
        assert!(m.worlds.is_some());
        assert!(m.button_hovered(size) || m.cursor.0 >= 0.0);
        assert_eq!(m.key(KeyCode::Escape, None, false, &lang), None);
        assert!(m.worlds.is_none());
        m.open_worlds();
        m.worlds.as_mut().expect("screen").set_cursor(0.0, 0.0);
        let item = m
            .worlds
            .as_ref()
            .expect("screen")
            .button_rect(size, "Create New World");
        m.set_cursor(item.x + 2.0, item.y + 2.0);
        assert_eq!(m.click(size, &lang), None);
        assert_eq!(
            m.key(KeyCode::Enter, None, false, &lang),
            Some(MenuEvent::PlayWorld("New World".into()))
        );
    }

    #[test]
    fn title_buttons_are_vanilla_sized_by_default_and_bigger_in_the_modern_style() {
        let size = (427.0, 240.0);
        let mut m = menu();
        assert_eq!(m.button_style, ButtonStyle::Vanilla);
        let sing = m.items(size).remove(0).rect;
        assert_eq!((sing.w, sing.h), (200.0, BUTTON_H));
        m.set_button_style(ButtonStyle::Modern);
        let sing = m.items(size).remove(0).rect;
        assert_eq!((sing.w, sing.h), (230.0, 26.0));
    }

    #[test]
    fn title_has_big_buttons_a_store_and_themes_row_and_a_bottom_icon_bar() {
        let lang = Arc::new(Translations::default());
        for size in [
            (320.0, 184.0),
            (427.0, 240.0),
            (480.0, 270.0),
            (854.0, 480.0),
        ] {
            for (accounts, style) in [
                (false, ButtonStyle::Vanilla),
                (true, ButtonStyle::Vanilla),
                (false, ButtonStyle::Modern),
                (true, ButtonStyle::Modern),
            ] {
                let mut m = menu();
                m.set_button_style(style);
                m.set_accounts_available(accounts);
                let items = m.items(size);
                let labels: Vec<_> = items.iter().map(|i| i.label.to_string()).collect();
                assert_eq!(
                    labels[..8],
                    [
                        "Singleplayer",
                        "Multiplayer",
                        "Store",
                        "Themes",
                        "Mods",
                        "Locker",
                        "Options",
                        "Quit Game"
                    ]
                );
                let r: Vec<Rect> = items.iter().map(|i| i.rect).collect();
                let metrics = m.metrics();
                assert_eq!(r[1].y - r[0].y, metrics.height + metrics.gap);
                assert_eq!(r[2].y, r[3].y);
                assert_eq!(r[2].x, r[0].x);
                assert_eq!(r[3].x + r[3].w, r[0].x + r[0].w);
                assert!(r[2].x + r[2].w < r[3].x);
                assert_eq!((r[0].x + r[0].w / 2.0 - size.0 / 2.0).abs().floor(), 0.0);
                for icon in &r[4..8] {
                    assert_eq!(icon.y, r[4].y);
                    assert_eq!(icon.w, icon.h);
                    assert!(icon.y + icon.h <= size.1 - 8.0);
                    assert!(icon.y >= r[3].y + r[3].h);
                }
                let middle = (r[4].x + r[7].x + r[7].w) / 2.0;
                assert!((middle - size.0 / 2.0).abs() <= 1.0);
                for (i, a) in r.iter().enumerate() {
                    assert!(a.x >= 0.0 && a.y >= 0.0 && a.x + a.w <= size.0, "{size:?}");
                    for b in &r[i + 1..] {
                        let apart = a.x + a.w <= b.x
                            || b.x + b.w <= a.x
                            || a.y + a.h <= b.y
                            || b.y + b.h <= a.y;
                        assert!(apart, "{a:?} overlaps {b:?} at {size:?}");
                    }
                }
            }
        }
        let size = (427.0, 240.0);
        let mut m = menu();
        for (label, event) in [
            ("Store", MenuEvent::Store),
            ("Themes", MenuEvent::Themes),
            ("Mods", MenuEvent::Mods),
            ("Locker", MenuEvent::Locker),
            ("Options", MenuEvent::Options),
            ("Quit Game", MenuEvent::Quit),
        ] {
            assert_eq!(click_label(&mut m, size, label), Some(event));
        }
        assert_eq!(click_label(&mut m, size, "Multiplayer"), None);
        assert!(matches!(m.page, Page::Servers { .. }));
        assert_eq!(m.key(KeyCode::Escape, None, false, &lang), None);
        assert_eq!(m.page, Page::Title);
    }

    #[test]
    fn the_title_screen_draws_a_tooltip_over_a_hovered_icon() {
        let font = BitmapFont::from_atlas(&[]);
        let mut ui = Ui::new();
        let mut m = menu();
        let size = (427.0, 240.0);
        let mods = m
            .items(size)
            .into_iter()
            .find(|i| i.id == Action::Mods)
            .expect("mods icon")
            .rect;
        let mut vertices = |m: &mut Menu| {
            ui.begin(1280, 720, 3.0);
            m.draw(
                &mut ui,
                &font,
                Instant::now(),
                mako_mods::DEFAULT_ACCENT,
                &Arc::new(Translations::default()),
            );
            ui.vertex_count()
        };
        let plain = vertices(&mut m);
        m.set_cursor(mods.x + mods.w / 2.0, mods.y + mods.h / 2.0);
        assert!(m.button_hovered(size));
        assert!(vertices(&mut m) > plain);
    }

    #[test]
    fn the_import_offer_is_a_top_banner_that_always_fits_and_closes_after_one_click() {
        let size = (480.0, 270.0);
        let mut m = menu();
        assert!(!has_label(&m, size, "Import settings"));
        m.set_import_offer(Some("Coming from Lunar Client?".into()));
        for size in [
            (320.0, 180.0),
            (427.0, 240.0),
            (640.0, 360.0),
            (480.0, 270.0),
        ] {
            let items = m.items(size);
            let import = items.iter().find(|i| i.label == "Import settings");
            let later = items.iter().find(|i| i.label == "Not now");
            assert!(import.is_some_and(|i| i.rect.y + BUTTON_H <= OFFER_BANNER_H));
            assert!(later.is_some_and(|i| i.rect.x + i.rect.w <= size.0));
        }
        assert!(has_label(&m, size, "Not now"));
        assert_eq!(
            click_label(&mut m, size, "Import settings"),
            Some(MenuEvent::Import)
        );
        assert!(!has_label(&m, size, "Import settings"));
        m.set_import_offer(Some("Coming from Lunar Client?".into()));
        assert_eq!(
            click_label(&mut m, size, "Not now"),
            Some(MenuEvent::ImportLater)
        );
        assert!(!has_label(&m, size, "Not now"));
    }

    #[test]
    fn the_safe_mode_notice_blocks_the_title_until_ok_and_always_fits() {
        let lang = Arc::new(Translations::default());
        let mut m = menu();
        m.show_notice(&crate::safe_mode::NOTICE);
        m.show_notice(&crate::software_renderer::NOTICE);
        assert_eq!(m.notice, Some(&crate::safe_mode::NOTICE[..]));
        for size in [(320.0, 180.0), (427.0, 240.0), (854.0, 480.0)] {
            let items = m.items(size);
            assert_eq!(items.len(), 1);
            let (top, height, _) = Menu::notice_panel(size.1, crate::safe_mode::NOTICE.len());
            assert!(top >= 0.0);
            assert!(items[0].rect.y + BUTTON_H <= top + height);
            assert!(items[0].rect.y + BUTTON_H <= size.1);
        }
        let size = (427.0, 240.0);
        assert!(!has_label(&m, size, "Singleplayer"));
        assert_eq!(m.key(KeyCode::ShiftRight, None, true, &lang), None);
        assert!(!has_label(&m, size, "Singleplayer"));
        assert_eq!(click_label(&mut m, size, "OK"), None);
        assert!(has_label(&m, size, "Singleplayer"));
        m.show_notice(&crate::software_renderer::NOTICE);
        assert_eq!(m.key(KeyCode::Enter, None, false, &lang), None);
        assert!(has_label(&m, size, "Singleplayer"));
    }

    #[test]
    fn the_import_offer_wraps_the_full_message_at_large_gui_scales() {
        let offer = crate::importer::OFFER.replace("{label}", "Lunar Client");
        let font = BitmapFont::from_atlas(&[]);
        let mut ui = Ui::new();
        ui.begin(1280, 720, 3.0);

        for width in [320.0, 427.0, 480.0, 640.0, 800.0] {
            let (import_x, _) = Menu::offer_buttons_x(width);
            let max = (import_x - OFFER_MARGIN * 2.0).max(0.0);
            let lines = offer_lines(&mut ui, &font, &offer, max);
            assert!(!lines.is_empty());
            assert_eq!(lines.join(" "), offer);
            for line in &lines {
                assert!(
                    font.rendered_width(&mut ui, line) <= max,
                    "line {line:?} exceeded {max} at width {width}"
                );
            }
            let banner_h = offer_banner_height(lines.len());
            let text_h = lines.len() as f32 * LINE;
            assert!(banner_h >= OFFER_BANNER_H);
            assert!(banner_h >= text_h + 8.0);
        }

        let second = offer.split_once('?').unwrap().1.trim();
        let sentence_max = font.rendered_width(&mut ui, second) + 2.0;
        assert_eq!(
            offer_lines(&mut ui, &font, &offer, sentence_max),
            vec!["Coming from Lunar Client?".to_string(), second.to_string()]
        );
        assert_eq!(offer_banner_height(1), OFFER_BANNER_H);
        assert_eq!(offer_banner_height(2), 2.0 * LINE + 8.0);
        assert!(offer_banner_height(3) > offer_banner_height(2));
        assert!(offer_lines(&mut ui, &font, &offer, 0.0).is_empty());
    }

    #[test]
    fn mods_button_and_right_shift_open_the_mod_list() {
        let size = (427.0, 240.0);
        let lang = Arc::new(Translations::default());
        let mut m = menu();
        assert_eq!(click_label(&mut m, size, "Mods"), Some(MenuEvent::Mods));
        assert_eq!(
            m.key(KeyCode::ShiftRight, None, true, &lang),
            Some(MenuEvent::Mods)
        );
        m.page = Page::Servers { selected: None };
        assert_eq!(m.key(KeyCode::ShiftRight, None, true, &lang), None);
    }

    fn names(m: &Menu) -> Vec<&str> {
        m.servers.iter().map(|e| e.name.as_str()).collect()
    }

    fn solid_icon() -> Image {
        Image {
            width: favicon::SIZE,
            height: favicon::SIZE,
            rgba: vec![0x40; (favicon::SIZE * favicon::SIZE * 4) as usize],
        }
    }

    #[test]
    fn old_server_files_load_and_icons_round_trip() {
        let dir = std::env::temp_dir().join(format!("mako-menu-icons-{}", std::process::id()));
        let path = dir.join("servers.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, r#"[{"name":"A","address":"a.example:25565"}]"#).unwrap();
        let mut list = load_servers(Some(&path));
        assert_eq!(list.len(), 1);
        assert!(list[0].icon.is_none());
        save_servers(Some(&path), &list);
        assert!(!std::fs::read_to_string(&path).unwrap().contains("icon"));
        list[0].icon = Some("data:image/png;base64,AAAA".into());
        save_servers(Some(&path), &list);
        assert_eq!(load_servers(Some(&path)), list);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn moving_a_server_keeps_pings_and_icons_with_it() {
        let mut m = list_menu(&["A", "B", "C"]);
        m.lan_tried = true;
        for (i, reason) in ["a", "b", "c"].into_iter().enumerate() {
            m.pings[i].ping = Ping::Failed(reason.into());
        }
        m.pings[0].icon = Some(7);
        m.page = Page::Servers { selected: Some(0) };
        m.move_server(0, 2);
        assert_eq!(names(&m), ["B", "C", "A"]);
        assert!(matches!(&m.pings[2].ping, Ping::Failed(r) if r == "a"));
        assert_eq!(m.pings[2].icon, Some(7));
        assert_eq!(m.page, Page::Servers { selected: Some(2) });
        let id = m.pings[2].id;
        m.sender
            .send((m.generation, id, Ping::Failed("late".into())))
            .unwrap();
        m.poll(Instant::now());
        assert!(matches!(&m.pings[2].ping, Ping::Failed(r) if r == "late"));
        assert!(matches!(&m.pings[0].ping, Ping::Failed(r) if r == "b"));
    }

    fn pool_entries(n: u64) -> VecDeque<(u64, ServerEntry)> {
        (0..n)
            .map(|id| {
                (
                    id,
                    ServerEntry {
                        name: format!("s{id}"),
                        address: format!("127.0.0.1:{}", 20000 + id),
                        icon: None,
                        packs: PackMode::default(),
                    },
                )
            })
            .collect()
    }

    #[test]
    fn server_pings_run_in_a_small_pool() {
        use std::sync::atomic::AtomicUsize;
        let (sender, results) = channel();
        let running = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let (r, k) = (Arc::clone(&running), Arc::clone(&peak));
        run_pings(
            pool_entries(20),
            PING_WORKERS,
            1,
            Arc::new(AtomicU64::new(1)),
            sender,
            move |_| {
                let now = r.fetch_add(1, Ordering::SeqCst) + 1;
                k.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(5));
                r.fetch_sub(1, Ordering::SeqCst);
                Ping::Failed("test".into())
            },
        );
        let mut ids: Vec<u64> = (0..20)
            .map(|_| results.recv_timeout(Duration::from_secs(5)).unwrap().1)
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, (0..20).collect::<Vec<_>>());
        assert!(peak.load(Ordering::SeqCst) <= PING_WORKERS);
    }

    #[test]
    fn a_new_refresh_stops_the_old_ping_round() {
        let (sender, results) = channel();
        let live = Arc::new(AtomicU64::new(1));
        let stop = Arc::clone(&live);
        run_pings(pool_entries(50), 1, 1, live, sender, move |_| {
            stop.store(2, Ordering::Release);
            Ping::Failed("test".into())
        });
        let first = results.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(first.0, 1);
        assert!(results.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn results_from_an_old_generation_are_dropped() {
        let mut m = list_menu(&["A"]);
        m.lan_tried = true;
        let id = m.pings[0].id;
        m.sender
            .send((m.generation + 1, id, Ping::Failed("stale".into())))
            .unwrap();
        m.poll(Instant::now());
        assert!(matches!(m.pings[0].ping, Ping::Pending));
    }

    #[test]
    fn shift_arrows_move_the_selected_server() {
        let lang = Arc::new(Translations::default());
        let mut m = list_menu(&["A", "B", "C"]);
        m.page = Page::Servers { selected: Some(1) };
        m.key(KeyCode::ArrowUp, None, true, &lang);
        assert_eq!(names(&m), ["B", "A", "C"]);
        assert_eq!(m.page, Page::Servers { selected: Some(0) });
        m.key(KeyCode::ArrowUp, None, true, &lang);
        assert_eq!(names(&m), ["B", "A", "C"]);
        m.key(KeyCode::ArrowDown, None, true, &lang);
        assert_eq!(names(&m), ["A", "B", "C"]);
        assert_eq!(m.page, Page::Servers { selected: Some(1) });
        m.key(KeyCode::ArrowDown, None, false, &lang);
        assert_eq!(names(&m), ["A", "B", "C"]);
        assert_eq!(m.page, Page::Servers { selected: Some(2) });
    }

    #[test]
    fn dragging_a_row_moves_it_on_release() {
        let size = (427.0, 240.0);
        let lang = Arc::new(Translations::default());
        let mut m = list_menu(&["A", "B", "C"]);
        let area = Menu::list_area(size);
        let row = Menu::row_rect(area, 0);
        m.set_cursor(row.x + 60.0, row.y + 10.0);
        m.click(size, &lang);
        assert_eq!(m.page, Page::Servers { selected: Some(0) });
        m.set_cursor(row.x + 61.0, row.y + 11.0);
        m.drag_move(size);
        assert!(!m.drag.unwrap().active);
        m.release();
        assert_eq!(names(&m), ["A", "B", "C"]);
        m.last_click = None;
        m.set_cursor(row.x + 60.0, row.y + 10.0);
        m.click(size, &lang);
        let target = Menu::row_rect(area, 2);
        m.set_cursor(row.x + 60.0, target.y + 10.0);
        m.drag_move(size);
        let drag = m.drag.unwrap();
        assert!(drag.active);
        assert_eq!(drag.target, 2);
        m.release();
        assert_eq!(names(&m), ["B", "A", "C"]);
        assert!(m.drag.is_none());
        assert_eq!(m.page, Page::Servers { selected: Some(1) });
    }

    #[test]
    fn clicking_the_icon_arrows_moves_the_row() {
        let size = (427.0, 240.0);
        let lang = Arc::new(Translations::default());
        let mut m = list_menu(&["A", "B", "C"]);
        let area = Menu::list_area(size);
        let icon = Menu::icon_rect(area, 1);
        m.set_cursor(icon.x + 16.0, icon.y + 4.0);
        m.click(size, &lang);
        assert_eq!(names(&m), ["B", "A", "C"]);
        assert_eq!(m.page, Page::Servers { selected: Some(0) });
        let icon = Menu::icon_rect(area, 0);
        m.set_cursor(icon.x + 16.0, icon.y + 28.0);
        m.click(size, &lang);
        assert_eq!(names(&m), ["A", "B", "C"]);
        let icon = Menu::icon_rect(area, 0);
        m.set_cursor(icon.x + 16.0, icon.y + 4.0);
        m.click(size, &lang);
        assert_eq!(names(&m), ["A", "B", "C"]);
        assert_eq!(m.page, Page::Servers { selected: Some(0) });
        let icon = Menu::icon_rect(area, 2);
        m.set_cursor(icon.x + 16.0, icon.y + 28.0);
        m.click(size, &lang);
        assert_eq!(names(&m), ["A", "B", "C"]);
        assert_eq!(m.page, Page::Servers { selected: Some(2) });
    }

    #[test]
    fn lan_rows_join_but_cannot_be_edited_or_moved() {
        let size = (427.0, 240.0);
        let lang = Arc::new(Translations::default());
        let mut m = list_menu(&["A"]);
        let game = lan::Game::new("My World", "192.168.1.20:25565".parse().unwrap());
        m.lan = Some(Discovery::with_games(vec![game]));
        m.lan_tried = true;
        assert_eq!(m.slot_count(), 3);
        let area = Menu::list_area(size);
        let scanning = Menu::row_rect(area, 1);
        m.set_cursor(scanning.x + 60.0, scanning.y + 10.0);
        assert_eq!(m.click(size, &lang), None);
        assert_eq!(m.page, Page::Servers { selected: None });
        let row = Menu::row_rect(area, 2);
        m.set_cursor(row.x + 60.0, row.y + 10.0);
        m.click(size, &lang);
        assert_eq!(m.page, Page::Servers { selected: Some(2) });
        let items = m.items(size);
        for label in ["Edit", "Delete"] {
            assert!(!items.iter().find(|i| i.label == label).unwrap().enabled);
        }
        assert!(
            items
                .iter()
                .find(|i| i.label == "Join Server")
                .unwrap()
                .enabled
        );
        m.key(KeyCode::ArrowDown, None, true, &lang);
        assert_eq!(names(&m), ["A"]);
        m.key(KeyCode::Delete, None, false, &lang);
        assert_eq!(names(&m), ["A"]);
        let Some(MenuEvent::Connect(target)) = m.act(Action::Join, &lang) else {
            panic!("expected connect");
        };
        assert_eq!((target.host.as_str(), target.port), ("192.168.1.20", 25565));
        m.page = Page::Servers { selected: Some(2) };
        m.last_click = None;
        m.set_cursor(row.x + 60.0, row.y + 10.0);
        assert_eq!(m.click(size, &lang), None);
        assert!(matches!(m.click(size, &lang), Some(MenuEvent::Connect(_))));
    }

    #[test]
    fn lan_discovery_stops_when_the_page_closes() {
        let mut m = list_menu(&["A"]);
        let game = lan::Game::new("My World", "192.168.1.20:25565".parse().unwrap());
        m.set_lan_games(vec![game]);
        assert_eq!(m.lan_games().len(), 1);
        m.page = Page::Title;
        m.poll(Instant::now());
        assert!(m.lan.is_none());
        assert!(m.lan_games().is_empty());
    }

    fn motd_span(text: &str) -> Span {
        Span {
            text: text.into(),
            color: rgb(WHITE),
            format: Default::default(),
        }
    }

    #[test]
    fn a_short_motd_stays_on_one_line() {
        let font = BitmapFont::from_atlas(&[]);
        let lines = motd_lines(&font, &[motd_span("Hello there")], 271.0);
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn a_long_motd_wraps_inside_the_entry_and_keeps_two_lines() {
        let font = BitmapFont::from_atlas(&[]);
        let text = "word ".repeat(80);
        let lines = motd_lines(&font, &[motd_span(&text)], 271.0);
        assert_eq!(lines.len(), 2);
        for line in &lines {
            assert!(crate::text::spans_width(&font, line) <= 271.0);
        }
    }

    #[test]
    fn a_motd_line_break_starts_the_second_line_and_a_third_is_cut() {
        let font = BitmapFont::from_atlas(&[]);
        let spans = [motd_span("first\nsecond\nthird")];
        let lines = motd_lines(&font, &spans, 271.0);
        let texts: Vec<String> = lines
            .iter()
            .map(|line| line.iter().map(|s| s.text.as_str()).collect())
            .collect();
        assert_eq!(texts, ["first", "second"]);
    }

    #[test]
    fn motd_styles_survive_wrapping() {
        let font = BitmapFont::from_atlas(&[]);
        let mut green = motd_span(&"green ".repeat(60));
        green.color = rgb(0x55ff55);
        let lines = motd_lines(&font, &[motd_span("plain "), green], 271.0);
        assert_eq!(lines[1][0].color, rgb(0x55ff55));
    }

    #[test]
    fn the_motd_width_leaves_room_for_the_icon_inside_the_entry() {
        let row = Rect::new(0.0, 0.0, LIST_W, ROW_H);
        assert_eq!(motd_width(row), 266.0);
    }

    #[test]
    fn the_ping_icon_tooltip_names_the_out_of_date_side() {
        let online = |protocol| Ping::Online {
            motd: Vec::new(),
            online: Some(1),
            max: Some(2),
            millis: Some(23),
            version: Some("x".into()),
            protocol: Some(protocol),
            favicon: None,
        };
        let ours = mako_protocol::PROTOCOL_VERSION;
        assert_eq!(ping_hover(&online(ours + 1), ours), "Client out of date!");
        assert_eq!(ping_hover(&online(ours - 1), ours), "Server out of date!");
        assert_eq!(ping_hover(&online(ours), ours), "23ms");
        assert_eq!(ping_hover(&Ping::Pending, ours), "Pinging...");
        assert_eq!(ping_hover(&Ping::Failed("x".into()), ours), "No connection");
    }

    #[test]
    fn a_ping_result_caches_the_icon_on_the_entry() {
        let mut m = list_menu(&["A"]);
        m.lan_tried = true;
        let url = favicon::data_url(&solid_icon()).unwrap();
        let id = m.pings[0].id;
        m.sender
            .send((
                m.generation,
                id,
                Ping::Online {
                    motd: Vec::new(),
                    online: Some(1),
                    max: Some(20),
                    millis: Some(12),
                    version: Some("1.8.9".into()),
                    protocol: Some(mako_protocol::PROTOCOL_VERSION),
                    favicon: Some(url.clone()),
                },
            ))
            .unwrap();
        m.poll(Instant::now());
        assert_eq!(m.servers[0].icon.as_deref(), Some(url.as_str()));
        assert!(m.icons_dirty);
        assert!(matches!(m.pings[0].ping, Ping::Online { .. }));
    }

    #[test]
    fn icon_slots_are_reused_and_follow_the_row() {
        let mut m = list_menu(&["A", "B"]);
        m.servers[0].icon = Some(favicon::data_url(&solid_icon()).unwrap());
        m.icons_dirty = true;
        m.refresh_icons();
        assert_eq!(m.pings[0].icon, Some(0));
        assert_eq!(m.pings[1].icon, m.default_icon);
        let allocated = m.icons.next;
        m.refresh_icons();
        assert_eq!(m.icons.next, allocated);
        m.move_server(0, 1);
        assert_eq!(m.pings[1].icon, Some(0));
    }

    #[test]
    fn server_icons_are_uploaded_again() {
        let mut m = list_menu(&["A"]);
        m.servers[0].icon = Some(favicon::data_url(&solid_icon()).unwrap());
        m.refresh_icons();
        assert!(!m.icons.pending.is_empty());
        m.icons.pending.clear();
        m.refresh_icons();
        assert!(m.icons.pending.is_empty());
        m.reupload_icons();
        assert!(m.icons_dirty);
        m.refresh_icons();
        assert!(!m.icons.pending.is_empty());
    }

    #[test]
    fn disconnect_title_falls_back_to_english() {
        let lang = Translations::default();
        assert_eq!(DisconnectKind::Lost.title(&lang), "Connection Lost");
        assert_eq!(
            DisconnectKind::Failed.title(&lang),
            "Failed to connect to the server"
        );
    }

    #[test]
    fn disconnect_title_reads_lang_keys() {
        let lang = Translations::parse(
            "disconnect.lost=Lost connection\nconnect.failed=Could not connect",
        );
        assert_eq!(DisconnectKind::Lost.title(&lang), "Lost connection");
        assert_eq!(DisconnectKind::Failed.title(&lang), "Could not connect");

        let partial = Translations::parse("disconnect.lost=Lost connection");
        assert_eq!(DisconnectKind::Lost.title(&partial), "Lost connection");
        assert_eq!(
            DisconnectKind::Failed.title(&partial),
            "Failed to connect to the server"
        );
    }

    #[test]
    fn options_button_opens_options_and_buttons_report_hover() {
        let mut m = menu();
        let size = (427.0, 240.0);
        assert!(!m.button_hovered(size));
        assert_eq!(
            click_label(&mut m, size, "Options"),
            Some(MenuEvent::Options)
        );
        assert!(m.button_hovered(size));
        m.set_cursor(0.0, 0.0);
        assert!(!m.button_hovered(size));
    }

    #[test]
    fn long_server_list_scrolls_and_rows_below_can_be_selected() {
        let size = (427.0, 240.0);
        let lang = Arc::new(Translations::default());
        let names: Vec<String> = (0..20).map(|i| format!("S{i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut m = list_menu(&refs);
        m.last_size = size;
        m.wheel(-100, size);
        let list = m.list(size);
        assert_eq!(m.scroll, list.max_scroll());
        let area = m.rows_area(size);
        let row = Menu::row_rect(area, 19);
        m.set_cursor(row.x + 60.0, row.y + 10.0);
        m.click(size, &lang);
        assert_eq!(m.page, Page::Servers { selected: Some(19) });
        m.wheel(100, size);
        assert_eq!(m.scroll, 0.0);
    }

    #[test]
    fn resource_pack_mode_cycles_saves_and_follows_the_connected_server() {
        let size = (427.0, 240.0);
        let lang = Arc::new(Translations::default());
        let mut m = list_menu(&["A"]);
        m.page = Page::Servers { selected: Some(0) };
        click_label(&mut m, size, "Edit");
        click_label(&mut m, size, "Server Resource Packs: Prompt");
        click_label(&mut m, size, "Server Resource Packs: Enabled");
        assert!(has_label(&m, size, "Server Resource Packs: Disabled"));
        click_label(&mut m, size, "Server Resource Packs: Disabled");
        click_label(&mut m, size, "Server Resource Packs: Prompt");
        click_label(&mut m, size, "Done");
        assert_eq!(m.servers[0].packs, PackMode::Enabled);
        m.page = Page::Servers { selected: Some(0) };
        m.act(Action::Join, &lang);
        assert_eq!(m.pack_mode(), PackMode::Enabled);
        m.remember_pack_mode(PackMode::Disabled);
        assert_eq!(m.servers[0].packs, PackMode::Disabled);
        m.last_server = Some("elsewhere".into());
        assert_eq!(m.pack_mode(), PackMode::Prompt);
        m.remember_pack_mode(PackMode::Enabled);
        assert_eq!(m.servers[0].packs, PackMode::Disabled);
    }

    #[test]
    fn resource_pack_mode_round_trips_and_old_files_default_to_prompt() {
        let text = r#"[{"name":"A","address":"a"},{"name":"B","address":"b","packs":"disabled"}]"#;
        let list: Vec<ServerEntry> = serde_json::from_str(text).expect("list");
        assert_eq!(list[0].packs, PackMode::Prompt);
        assert_eq!(list[1].packs, PackMode::Disabled);
        let saved = serde_json::to_string(&list).expect("json");
        assert!(saved.matches("packs").count() == 1);
    }

    #[test]
    fn delete_asks_before_removing() {
        let size = (427.0, 240.0);
        let mut m = list_menu(&["A", "B"]);
        m.page = Page::Servers { selected: Some(0) };
        click_label(&mut m, size, "Delete");
        assert_eq!(m.page, Page::ConfirmDelete { index: 0 });
        assert_eq!(names(&m), ["A", "B"]);
        click_label(&mut m, size, "Cancel");
        assert_eq!(names(&m), ["A", "B"]);
        m.page = Page::Servers { selected: Some(0) };
        click_label(&mut m, size, "Delete");
        click_label(&mut m, size, "Delete");
        assert_eq!(names(&m), ["B"]);
    }
}
