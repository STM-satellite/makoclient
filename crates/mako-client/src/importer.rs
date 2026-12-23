use std::collections::HashSet;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use mako_assets::Image;
use mako_audio::{Category, Volumes};
use mako_import::{
    Backup, Client, Env, Group, HintState, IconSearch, ImportPlan, ImportReport, ItemValue,
    LiveApplied, Player, Reason, Restored, SavedFiles, Support,
};
use mako_mods::ModConfig;
use mako_render::Renderer;
use mako_render::ui::{ICON_SIZE, ICON_SLOTS};

use crate::keybinds::code_label;

pub const OFFER: &str =
    "Coming from {label}? Import your settings and play like you always do, with better FPS.";
/// Slots for the icons of the packs on the Resource Packs screen, just below the logo.
pub const PACK_ICON_SLOTS: u16 = 16;
pub const PACK_ICON_BASE: u16 = ICON_SLOTS - 1 - PACK_ICON_SLOTS;
pub const ICON_SLOT_BASE: u16 = PACK_ICON_BASE - Client::ALL.len() as u16;
pub const PEAKSTONE_ICON_SLOTS: u16 = 24;
pub const PEAKSTONE_ICON_BASE: u16 = ICON_SLOT_BASE - PEAKSTONE_ICON_SLOTS;
const MAX_ICON_BYTES: usize = 1024 * 1024;
const MAX_ICON_EDGE: u32 = 1024;

pub fn icon_slot(client: Client) -> u16 {
    let offset = Client::ALL
        .iter()
        .position(|&candidate| candidate == client)
        .unwrap_or(0) as u16;
    ICON_SLOT_BASE + offset
}

pub struct Source {
    pub client: Client,
    pub detail: String,
    pub icon_slot: Option<u16>,
    report: Option<ImportReport>,
}

impl Source {
    pub fn label(&self) -> &'static str {
        self.client.name()
    }

    pub fn supported(&self) -> bool {
        self.report.is_some()
    }
}

struct Scan {
    sources: Vec<Source>,
    icons: Vec<(u16, Image)>,
    backups: Vec<Backup>,
    hint: HintState,
    saved: SavedFiles,
}

enum Job {
    Scan(Receiver<Scan>),
    Apply(Receiver<Result<LiveApplied, String>>, ImportPlan),
    Undo(Receiver<Result<Restored, String>>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Idle,
    Working(&'static str),
    Done(String),
    Failed(String),
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Live {
    pub options: Option<String>,
    pub config: Option<ModConfig>,
    pub sound_changed: bool,
    pub servers_changed: bool,
}

pub struct Importer {
    dir: Option<PathBuf>,
    player: Player,
    player_file: String,
    pub sources: Vec<Source>,
    pub backups: Vec<Backup>,
    pub hint: HintState,
    pub scanned: bool,
    pub plan: Option<ImportPlan>,
    pub selected: HashSet<String>,
    pub show_unchanged: bool,
    pub show_unmapped: bool,
    pub status: Status,
    pub last_backup: Option<Backup>,
    pub hud_changed: bool,
    saved: SavedFiles,
    volumes: Option<Arc<Volumes>>,
    icons: Vec<(u16, Image)>,
    icons_sent: usize,
    job: Option<Job>,
}

pub fn group_name(group: Group) -> &'static str {
    match group {
        Group::Video => "Video",
        Group::Controls => "Controls",
        Group::Sound => "Sound",
        Group::Packs => "Resource packs",
        Group::Servers => "Servers",
        Group::Mods => "Mods",
        Group::Hud => "HUD",
    }
}

pub fn reason_text(reason: Reason) -> &'static str {
    match reason {
        Reason::NoMakoMod => "No Mako mod yet",
        Reason::NoEquivalent => "Mako has no matching setting",
        Reason::NotAllowed => "Not allowed in Mako",
        Reason::NeedsCheck(_) => "Needs a check before we can import it",
        Reason::KeyCodesUnknown => "The key could not be read",
        Reason::KeyBindsSkipped => "Keybinds from this client are not imported yet",
        Reason::ReservedKey => "That key is used by Mako",
        Reason::NotSupportedYet => "Not supported yet",
        Reason::TooLarge => "The file is too large",
        Reason::Unreadable => "The file could not be read",
        Reason::Refused => "Skipped to keep your account safe",
        Reason::BadFormat => "The file format is not known",
    }
}

fn third(value: f32) -> usize {
    if value < 1.0 / 3.0 {
        0
    } else if value < 2.0 / 3.0 {
        1
    } else {
        2
    }
}

fn round(value: f32) -> String {
    format!("{}", (value * 100.0).round() / 100.0)
}

pub fn value_text(value: Option<&ItemValue>) -> String {
    let Some(value) = value else {
        return "default".into();
    };
    match value {
        ItemValue::Text { shown, .. } => shown.clone(),
        ItemValue::Switch { on } => if *on { "On" } else { "Off" }.into(),
        ItemValue::Number { number } => round(*number),
        ItemValue::Choice { index, name } => {
            name.map_or_else(|| format!("Option {}", index + 1), str::to_string)
        }
        ItemValue::Key { codes } if codes.is_empty() => "None".into(),
        ItemValue::Key { codes } => codes
            .iter()
            .map(|&code| code_label(code))
            .collect::<Vec<_>>()
            .join(" + "),
        ItemValue::Color { rgba } => {
            let hex = rgba.get(..7).unwrap_or(rgba).to_uppercase();
            match rgba.get(7..9).and_then(|a| u8::from_str_radix(a, 16).ok()) {
                Some(alpha) if alpha < 255 => {
                    format!("{hex} {}%", (f32::from(alpha) / 255.0 * 100.0).round())
                }
                _ => hex,
            }
        }
        ItemValue::Placement { x, y, scale } => {
            let row = ["Top", "Middle", "Bottom"][third(*y)];
            let column = ["left", "center", "right"][third(*x)];
            let place = if third(*y) == 1 && third(*x) == 1 {
                "Center".to_string()
            } else {
                format!("{row} {column}")
            };
            if (scale - 1.0).abs() < 0.005 {
                place
            } else {
                format!("{place} · {}×", round(*scale))
            }
        }
    }
}

pub fn color_of(value: Option<&ItemValue>) -> Option<u32> {
    match value {
        Some(ItemValue::Color { rgba }) => {
            u32::from_str_radix(rgba.trim_start_matches('#'), 16).ok()
        }
        _ => None,
    }
}

pub fn item_label(id: &str, label: &str) -> String {
    if !id.starts_with("key:") {
        return label.to_string();
    }
    let mut words = String::new();
    let mut last_lower = false;
    for c in label.trim_start_matches("key.").chars() {
        if c == '.' {
            words.push(' ');
        } else if c.is_ascii_uppercase() && last_lower {
            words.push(' ');
            words.push(c.to_ascii_lowercase());
        } else {
            words.push(c.to_ascii_lowercase());
        }
        last_lower = c.is_ascii_lowercase();
    }
    let mut chars = words.chars();
    chars
        .next()
        .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
        .unwrap_or_default()
}

fn changed_ids(plan: &ImportPlan) -> Vec<String> {
    plan.items()
        .filter(|item| item.selected && !item.unchanged)
        .map(|item| item.id.clone())
        .collect()
}

fn summary(plan: &ImportPlan, applied: &[String]) -> String {
    let parts: Vec<String> = plan
        .groups
        .iter()
        .filter_map(|group| {
            let count = group
                .items
                .iter()
                .filter(|item| applied.contains(&item.id))
                .count();
            let name = match group.group {
                Group::Hud => "HUD".to_string(),
                other => group_name(other).to_lowercase(),
            };
            (count > 0).then(|| format!("{count} {name}"))
        })
        .collect();
    let noun = if applied.len() == 1 {
        "setting"
    } else {
        "settings"
    };
    format!(
        "Imported {} {noun} from {}: {}.",
        applied.len(),
        plan.label,
        parts.join(", ")
    )
}

pub(crate) fn decode_client_icon(bytes: &[u8]) -> Option<Image> {
    if bytes.is_empty() || bytes.len() > MAX_ICON_BYTES {
        return None;
    }
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.width == 0
        || info.height == 0
        || info.width > MAX_ICON_EDGE
        || info.height > MAX_ICON_EDGE
    {
        return None;
    }
    drop(reader);
    let image = mako_assets::decode_png(bytes).ok()?;
    fit_icon(&image)
}

pub(crate) fn fit_icon(image: &Image) -> Option<Image> {
    let (w, h) = (image.width, image.height);
    if w == 0 || h == 0 || image.rgba.len() != (w * h * 4) as usize {
        return None;
    }
    if w == ICON_SIZE && h == ICON_SIZE {
        return Some(image.clone());
    }
    let edge = ICON_SIZE;
    let longest = w.max(h);
    let cols = ((edge * w + longest / 2) / longest).clamp(1, edge);
    let rows = ((edge * h + longest / 2) / longest).clamp(1, edge);
    let (left, top) = ((edge - cols) / 2, (edge - rows) / 2);
    let mut rgba = vec![0u8; (edge * edge * 4) as usize];
    for dy in 0..rows {
        for dx in 0..cols {
            let (x0, x1) = (dx * w / cols, ((dx + 1) * w / cols).max(dx * w / cols + 1));
            let (y0, y1) = (dy * h / rows, ((dy + 1) * h / rows).max(dy * h / rows + 1));
            let mut sum = [0u64; 3];
            let mut alpha = 0u64;
            let mut count = 0u64;
            for y in y0..y1.min(h) {
                for x in x0..x1.min(w) {
                    let at = ((y * w + x) * 4) as usize;
                    let a = u64::from(image.rgba[at + 3]);
                    for (channel, &src) in sum.iter_mut().zip(&image.rgba[at..at + 3]) {
                        *channel += u64::from(src) * a;
                    }
                    alpha += a;
                    count += 1;
                }
            }
            if count == 0 || alpha == 0 {
                continue;
            }
            let dst = (((top + dy) * edge + left + dx) * 4) as usize;
            for (dst_c, &channel) in rgba[dst..dst + 3].iter_mut().zip(&sum) {
                *dst_c = (channel / alpha) as u8;
            }
            rgba[dst + 3] = (alpha / count) as u8;
        }
    }
    Some(Image {
        width: edge,
        height: edge,
        rgba,
    })
}

fn scan(dir: Option<PathBuf>) -> Scan {
    let search = IconSearch::from_process();
    let cache = dir.as_deref().map(|dir| dir.join("client-icons"));
    let mut icons = Vec::new();
    let mut uploaded = HashSet::new();
    let sources = mako_import::detect(&Env::from_process())
        .into_iter()
        .map(|install| {
            let report =
                (install.support == Support::Supported).then(|| mako_import::import(&install));
            let profile = report
                .as_ref()
                .and_then(|report| report.profile.clone())
                .or(install.profile.clone());
            let detail = [
                profile.map(|profile| format!("Profile {profile}")),
                install
                    .minecraft_version
                    .clone()
                    .map(|version| format!("Minecraft {version}")),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            let slot = icon_slot(install.client);
            let icon_slot = if uploaded.contains(&slot) {
                Some(slot)
            } else if let Some(image) =
                mako_import::cached_client_icon(install.client, &search, cache.as_deref())
                    .and_then(|png| decode_client_icon(&png))
            {
                uploaded.insert(slot);
                icons.push((slot, image));
                Some(slot)
            } else {
                None
            };
            Source {
                client: install.client,
                detail: if detail.is_empty() {
                    "Settings found".into()
                } else {
                    detail
                },
                icon_slot,
                report,
            }
        })
        .collect();
    let (backups, hint) = match &dir {
        Some(dir) => (
            mako_import::list_backups(dir).unwrap_or_default(),
            mako_import::load_hint(dir),
        ),
        None => (Vec::new(), HintState::Shown),
    };
    Scan {
        sources,
        icons,
        backups,
        hint,
        saved: dir
            .as_deref()
            .and_then(|dir| mako_import::read_saved(dir).ok())
            .unwrap_or_default(),
    }
}

impl Importer {
    pub fn new(dir: Option<PathBuf>, player: Player) -> Self {
        Self {
            dir,
            player_file: player.file_name(),
            player,
            sources: Vec::new(),
            backups: Vec::new(),
            hint: HintState::Open,
            scanned: false,
            plan: None,
            selected: HashSet::new(),
            show_unchanged: false,
            show_unmapped: false,
            status: Status::Idle,
            last_backup: None,
            hud_changed: false,
            saved: SavedFiles::default(),
            volumes: None,
            icons: Vec::new(),
            icons_sent: 0,
            job: None,
        }
    }

    pub fn set_player(&mut self, player: Player) {
        let player_file = player.file_name();
        self.player = player;
        if player_file == self.player_file {
            return;
        }
        self.player_file = player_file;
        self.plan = None;
        self.selected.clear();
        self.last_backup = None;
        self.hud_changed = false;
        if self.scanned || !self.busy() {
            self.status = Status::Idle;
        }
    }

    pub fn player_backups(&self) -> impl Iterator<Item = usize> {
        self.backups
            .iter()
            .enumerate()
            .filter(|(_, backup)| backup.matches_player_file(&self.player_file))
            .map(|(index, _)| index)
    }

    pub fn pump_icons(&mut self, renderer: &Renderer) {
        for (slot, image) in self.unsent_icons() {
            renderer.set_server_icon(*slot, image);
        }
        self.icons_sent = self.icons.len();
    }

    pub fn reupload_icons(&mut self) {
        self.icons_sent = 0;
    }

    fn unsent_icons(&self) -> &[(u16, Image)] {
        &self.icons[self.icons_sent..]
    }

    pub fn set_volumes(&mut self, volumes: Arc<Volumes>) {
        self.volumes = Some(volumes);
    }

    fn live_saved(&self) -> SavedFiles {
        let mut saved = self.saved.clone();
        if let Some(volumes) = &self.volumes {
            for category in Category::ALL {
                saved
                    .sound
                    .insert(category.name().to_string(), volumes.get(category));
            }
        }
        saved
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn applying_changes(&self) -> bool {
        matches!(self.job, Some(Job::Apply(..) | Job::Undo(..)))
    }

    pub fn scan(&mut self) {
        if self.busy() {
            return;
        }
        let (sender, receiver) = channel();
        let dir = self.dir.clone();
        std::thread::spawn(move || {
            let _ = sender.send(scan(dir));
        });
        if !self.scanned {
            self.status = Status::Working("Looking for other clients…");
        }
        self.job = Some(Job::Scan(receiver));
    }

    pub fn offer(&self, options: &str, config: &ModConfig) -> Option<usize> {
        if !self.scanned || self.hint != HintState::Open {
            return None;
        }
        let saved = self.live_saved();
        let changes = |source: &Source| {
            source.report.as_ref().is_some_and(|report| {
                let plan = mako_import::preview_live(report, options, config, &saved);
                !changed_ids(&plan).is_empty()
            })
        };
        let other = self
            .sources
            .iter()
            .position(|source| source.client != Client::Vanilla && changes(source));
        other.or_else(|| {
            self.sources
                .iter()
                .position(|source| source.client == Client::Vanilla && changes(source))
        })
    }

    pub fn mark_hint(&mut self, state: HintState) {
        if state <= self.hint {
            return;
        }
        self.hint = state;
        if let Some(dir) = self.dir.clone() {
            std::thread::spawn(move || {
                if let Err(error) = mako_import::mark_hint(&dir, state) {
                    log::warn!("cannot save the import hint: {error}");
                }
            });
        }
    }

    fn plan_for(&self, index: usize, options: &str, config: &ModConfig) -> Option<ImportPlan> {
        let report = self.sources.get(index)?.report.as_ref()?;
        Some(mako_import::preview_live(
            report,
            options,
            config,
            &self.live_saved(),
        ))
    }

    pub fn choose(&mut self, index: usize, options: &str, config: &ModConfig) {
        if self.busy() {
            return;
        }
        if let Some(plan) = self.plan_for(index, options, config) {
            self.selected = changed_ids(&plan).into_iter().collect();
            self.plan = Some(plan);
            self.show_unchanged = false;
            self.show_unmapped = false;
            self.status = Status::Idle;
        }
    }

    pub fn close_plan(&mut self) {
        self.plan = None;
    }

    pub fn quick(&mut self, index: usize, options: &str, config: &ModConfig) {
        if self.busy() {
            return;
        }
        let Some(plan) = self.plan_for(index, options, config) else {
            return;
        };
        let ids = changed_ids(&plan);
        if ids.is_empty() {
            self.status = Status::Done("Nothing to import. Your settings already match.".into());
            return;
        }
        self.start_apply(plan, &ids, options, config);
    }

    pub fn apply_chosen(&mut self, options: &str, config: &ModConfig) {
        let Some(plan) = self.plan.clone() else {
            return;
        };
        let ids: Vec<String> = changed_ids(&plan)
            .into_iter()
            .filter(|id| self.selected.contains(id))
            .collect();
        if !self.busy() && !ids.is_empty() {
            self.start_apply(plan, &ids, options, config);
        }
    }

    pub fn selected_count(&self) -> usize {
        self.plan.as_ref().map_or(0, |plan| {
            plan.items()
                .filter(|item| !item.unchanged && self.selected.contains(&item.id))
                .count()
        })
    }

    pub fn toggle_item(&mut self, id: &str) {
        if !self.selected.remove(id) {
            self.selected.insert(id.to_string());
        }
    }

    pub fn group_state(&self, group: usize) -> (usize, usize) {
        let Some(group) = self.plan.as_ref().and_then(|plan| plan.groups.get(group)) else {
            return (0, 0);
        };
        let changed = group.items.iter().filter(|item| !item.unchanged);
        let total = changed.clone().count();
        let picked = changed
            .filter(|item| self.selected.contains(&item.id))
            .count();
        (picked, total)
    }

    pub fn toggle_group(&mut self, group: usize) {
        let (picked, total) = self.group_state(group);
        let Some(group) = self.plan.as_ref().and_then(|plan| plan.groups.get(group)) else {
            return;
        };
        let select = picked < total;
        for item in group.items.iter().filter(|item| !item.unchanged) {
            if select {
                self.selected.insert(item.id.clone());
            } else {
                self.selected.remove(&item.id);
            }
        }
    }

    fn start_apply(
        &mut self,
        mut plan: ImportPlan,
        ids: &[String],
        options: &str,
        config: &ModConfig,
    ) {
        let Some(dir) = self.dir.clone() else {
            self.status = Status::Failed("Could not find the Mako settings folder.".into());
            return;
        };
        plan.select_only(ids);
        let (sender, receiver) = channel();
        let player = self.player.clone();
        let options = options.to_string();
        let config = config.clone();
        let work = plan.clone();
        let saved = self.live_saved();
        std::thread::spawn(move || {
            let result = mako_import::apply_live(&work, &dir, &player, &options, &config, &saved)
                .map_err(|error| error.to_string());
            let _ = sender.send(result);
        });
        self.status = Status::Working("Importing…");
        self.job = Some(Job::Apply(receiver, plan));
    }

    pub fn undo(&mut self, backup_id: &str) {
        if self.busy() {
            return;
        }
        let Some(dir) = self.dir.clone() else {
            return;
        };
        let (sender, receiver) = channel();
        let player = self.player.clone();
        let id = backup_id.to_string();
        std::thread::spawn(move || {
            let result =
                mako_import::undo_live(&dir, &id, &player).map_err(|error| error.to_string());
            let _ = sender.send(result);
        });
        self.status = Status::Working("Undoing…");
        self.job = Some(Job::Undo(receiver));
    }

    fn set_volume(&self, name: &str, volume: f32) {
        if let (Some(volumes), Some(category)) = (&self.volumes, Category::from_name(name)) {
            volumes.set(category, volume);
        }
    }

    pub fn poll(&mut self) -> Option<Live> {
        let job = self.job.take()?;
        match job {
            Job::Scan(receiver) => match receiver.try_recv() {
                Ok(scan) => {
                    self.sources = scan.sources;
                    self.icons = scan.icons;
                    self.icons_sent = 0;
                    self.backups = scan.backups;
                    self.saved = scan.saved;
                    self.hint = self.hint.max(scan.hint);
                    if !self.scanned {
                        self.status = Status::Idle;
                    }
                    self.scanned = true;
                    None
                }
                Err(TryRecvError::Empty) => {
                    self.job = Some(Job::Scan(receiver));
                    None
                }
                Err(TryRecvError::Disconnected) => {
                    self.scanned = true;
                    self.status = Status::Idle;
                    None
                }
            },
            Job::Apply(receiver, plan) => match receiver.try_recv() {
                Ok(Ok(live)) => {
                    let applied = &live.applied.applied;
                    self.hud_changed = applied.iter().any(|id| id.starts_with("hud:"));
                    self.status = Status::Done(if applied.is_empty() {
                        "Nothing changed. Your settings already match.".into()
                    } else {
                        summary(&plan, applied)
                    });
                    self.last_backup = live.applied.backup.clone();
                    if let Some(backup) = live.applied.backup {
                        self.backups.insert(0, backup);
                        self.backups.truncate(mako_import::MAX_BACKUPS);
                        self.mark_hint(HintState::Imported);
                    }
                    self.plan = None;
                    let sound_changed = !live.sound.is_empty();
                    for (name, volume) in &live.sound {
                        self.set_volume(name, *volume);
                    }
                    if live.servers_changed {
                        self.scan();
                    }
                    Some(Live {
                        options: live.options,
                        config: live.config,
                        sound_changed,
                        servers_changed: live.servers_changed,
                    })
                }
                Ok(Err(error)) => {
                    self.status = Status::Failed(sentence(&error));
                    None
                }
                Err(TryRecvError::Empty) => {
                    self.job = Some(Job::Apply(receiver, plan));
                    None
                }
                Err(TryRecvError::Disconnected) => {
                    self.status = Status::Failed("The import stopped unexpectedly.".into());
                    None
                }
            },
            Job::Undo(receiver) => match receiver.try_recv() {
                Ok(Ok(restored)) => {
                    self.backups
                        .retain(|backup| backup.id != restored.backup.id);
                    if self
                        .last_backup
                        .as_ref()
                        .is_some_and(|backup| backup.id == restored.backup.id)
                    {
                        self.last_backup = None;
                    }
                    self.hud_changed = false;
                    self.status = Status::Done("Import undone. Your old settings are back.".into());
                    let sound_changed = restored.sound.is_some();
                    if let Some(sound) = &restored.sound {
                        for category in Category::ALL {
                            let volume = sound.get(category.name()).copied().unwrap_or(1.0);
                            self.set_volume(category.name(), volume);
                        }
                    }
                    if restored.servers_changed {
                        self.scan();
                    }
                    Some(Live {
                        options: Some(restored.options),
                        config: Some(restored.config),
                        sound_changed,
                        servers_changed: restored.servers_changed,
                    })
                }
                Ok(Err(error)) => {
                    self.status = Status::Failed(sentence(&error));
                    self.scan();
                    None
                }
                Err(TryRecvError::Empty) => {
                    self.job = Some(Job::Undo(receiver));
                    None
                }
                Err(TryRecvError::Disconnected) => {
                    self.status = Status::Failed("The undo stopped unexpectedly.".into());
                    None
                }
            },
        }
    }
    pub fn scene(name: &str) -> Self {
        use mako_import::{ModChange, Unmapped};
        use mako_mods::Placement;
        let options = crate::game_options::GameOptions::default().to_text();
        let config = ModConfig::default();
        let report = ImportReport {
            client: Client::Lunar,
            profile: Some("default".into()),
            minecraft_version: Some("1.8.9".into()),
            option_lines: [
                "fov:95.0",
                "renderDistance:8",
                "gamma:1.0",
                "mouseSensitivity:0.42",
                "key_key.drop:45",
            ]
            .map(str::to_string)
            .to_vec(),
            mod_changes: vec![
                ModChange {
                    id: mako_mods::KEYSTROKES,
                    enabled: Some(true),
                    placement: Some(Placement {
                        x: 0.02,
                        y: 0.1,
                        scale: 1.0,
                    }),
                    crosshair: None,
                    settings: Vec::new(),
                },
                ModChange {
                    id: mako_mods::FPS,
                    enabled: Some(true),
                    placement: Some(Placement {
                        x: 0.02,
                        y: 0.24,
                        scale: 1.25,
                    }),
                    crosshair: None,
                    settings: Vec::new(),
                },
            ],
            sounds: vec![("music".into(), 0.25), ("hostile".into(), 0.8)],
            servers: vec![mako_import::ServerImport {
                name: "Hypixel".into(),
                address: "mc.hypixel.net".into(),
                accept_textures: None,
            }],
            unmapped: vec![
                Unmapped {
                    item: "Reach display".into(),
                    reason: Reason::NotAllowed,
                },
                Unmapped {
                    item: "Waypoints".into(),
                    reason: Reason::NoMakoMod,
                },
            ],
        };
        let mut importer = Self::new(
            None,
            Player {
                uuid: None,
                name: "MakoDev".into(),
            },
        );
        importer.scanned = true;
        if name == "import-empty" {
            return importer;
        }
        importer.sources = vec![
            Source {
                client: Client::Lunar,
                detail: "Profile default · Minecraft 1.8.9".into(),
                icon_slot: None,
                report: Some(report),
            },
            Source {
                client: Client::Badlion,
                detail: "Settings found".into(),
                icon_slot: None,
                report: None,
            },
        ];
        importer.backups = vec![Backup {
            id: "20261120T153012Z-lunar".into(),
            source: "lunar".into(),
            label: "Lunar Client".into(),
            profile: Some("default".into()),
            created: "2026-11-20T15:30:12Z".into(),
            files: vec!["options.txt".into()],
            items: vec!["option:fov".into(); 7],
        }];
        match name {
            "import-plan" => importer.choose(0, &options, &config),
            "import-done" => {
                importer.status = Status::Done(
                    "Imported 7 settings from Lunar Client: 3 video, 2 controls, 2 HUD.".into(),
                );
                importer.last_backup = importer.backups.first().cloned();
                importer.hud_changed = true;
            }
            _ => {}
        }
        importer
    }
}

fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let mut out = chars
        .next()
        .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default();
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_import::ModChange;
    use mako_mods::Placement;
    use std::time::{Duration, Instant};

    fn wait_for_settings(importer: &mut Importer) -> Live {
        let deadline = Instant::now() + Duration::from_secs(5);
        while importer.busy() && Instant::now() < deadline {
            if let Some(live) = importer.poll() {
                return live;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("expected changed settings, got {:?}", importer.status);
    }

    #[test]
    fn import_undo_after_switching_only_restores_the_new_profile() {
        let dir = tempfile::tempdir().unwrap();
        let alex = Player {
            uuid: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
            name: "Alex".into(),
        };
        let steve = Player {
            uuid: Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into()),
            name: "Steve".into(),
        };
        let mods = dir.path().join("mods");
        let alex_path = mods.join(alex.file_name());
        let steve_path = mods.join(steve.file_name());
        let mut alex_config = ModConfig::default();
        alex_config.set_enabled(mako_mods::KEYSTROKES, true);
        alex_config.save(&alex_path).unwrap();
        let steve_config = ModConfig::default();
        steve_config.save(&steve_path).unwrap();

        let mut importer = Importer::new(Some(dir.path().to_path_buf()), alex);
        importer.set_player(steve);
        let report = ImportReport {
            client: Client::Lunar,
            profile: None,
            minecraft_version: None,
            option_lines: Vec::new(),
            mod_changes: vec![ModChange {
                id: mako_mods::FPS,
                enabled: Some(true),
                placement: Some(Placement {
                    x: 0.5,
                    y: 0.5,
                    scale: 1.0,
                }),
                crosshair: None,
                settings: Vec::new(),
            }],
            unmapped: Vec::new(),
            sounds: Vec::new(),
            servers: Vec::new(),
        };
        let plan = mako_import::preview_live(
            &report,
            "",
            &steve_config,
            &mako_import::SavedFiles::default(),
        );
        let ids = changed_ids(&plan);
        importer.start_apply(plan, &ids, "", &steve_config);
        let imported = wait_for_settings(&mut importer).config.unwrap();
        assert_ne!(imported, steve_config);
        imported.save(&steve_path).unwrap();

        let backup_id = importer.last_backup.as_ref().unwrap().id.clone();
        importer.undo(&backup_id);
        let restored = wait_for_settings(&mut importer);
        assert_eq!(ModConfig::load(&alex_path).unwrap(), alex_config);
        assert_eq!(ModConfig::load(&steve_path).unwrap(), steve_config);
        assert_eq!(restored.config, Some(steve_config));
    }

    #[test]
    fn values_read_like_the_launcher() {
        let place = ItemValue::Placement {
            x: 0.02,
            y: 0.1,
            scale: 1.25,
        };
        assert_eq!(value_text(Some(&place)), "Top left · 1.25×");
        let center = ItemValue::Placement {
            x: 0.5,
            y: 0.5,
            scale: 1.0,
        };
        assert_eq!(value_text(Some(&center)), "Center");
        assert_eq!(value_text(None), "default");
        let color = ItemValue::Color {
            rgba: "#ff3355cc".into(),
        };
        assert_eq!(value_text(Some(&color)), "#FF3355 80%");
        assert_eq!(color_of(Some(&color)), Some(0xff3355cc));
        let choice = ItemValue::Choice {
            index: 2,
            name: Some("Degrees"),
        };
        assert_eq!(value_text(Some(&choice)), "Degrees");
        assert_eq!(
            item_label("key:key.togglePerspective", "key.togglePerspective"),
            "Toggle perspective"
        );
        assert_eq!(item_label("key:key.hotbar.1", "key.hotbar.1"), "Hotbar 1");
        assert_eq!(item_label("option:fov", "FOV"), "FOV");
        assert_eq!(sentence("the backup is damaged"), "The backup is damaged.");
    }

    #[test]
    fn client_icons_are_uploaded_again() {
        let player = Player {
            uuid: None,
            name: "Alex".into(),
        };
        let mut importer = Importer::new(None, player);
        let image = Image {
            width: 64,
            height: 64,
            rgba: vec![0; 64 * 64 * 4],
        };
        importer.icons.push((ICON_SLOT_BASE, image));
        importer.icons_sent = importer.icons.len();
        assert!(importer.unsent_icons().is_empty());
        importer.reupload_icons();
        assert_eq!(importer.unsent_icons().len(), 1);
    }

    #[test]
    fn client_icon_slots_are_unique_and_leave_room_for_servers_and_logo() {
        let mut seen = HashSet::new();
        for client in Client::ALL {
            let slot = icon_slot(client);
            assert!(slot >= ICON_SLOT_BASE);
            assert!(slot < ICON_SLOTS - 1);
            assert!(seen.insert(slot));
        }
        const { assert!(ICON_SLOT_BASE > 64) };
        const { assert!(PEAKSTONE_ICON_BASE > 32) };
    }

    #[test]
    fn client_icons_decode_fit_aspect_ratio_and_reject_bad_input() {
        let wide = Image {
            width: 128,
            height: 64,
            rgba: [40, 120, 220, 255].repeat(128 * 64),
        };
        let bytes = mako_assets::encode_png(&wide).unwrap();
        let fitted = decode_client_icon(&bytes).unwrap();
        assert_eq!((fitted.width, fitted.height), (ICON_SIZE, ICON_SIZE));
        let top_row_alpha = fitted.rgba[3];
        let center = (((ICON_SIZE / 2) * ICON_SIZE + ICON_SIZE / 2) * 4) as usize;
        assert_eq!(top_row_alpha, 0);
        assert_eq!(&fitted.rgba[center..center + 4], &[40, 120, 220, 255]);

        let exact = Image {
            width: ICON_SIZE,
            height: ICON_SIZE,
            rgba: [10, 20, 30, 255].repeat((ICON_SIZE * ICON_SIZE) as usize),
        };
        let exact_bytes = mako_assets::encode_png(&exact).unwrap();
        assert_eq!(decode_client_icon(&exact_bytes), Some(exact));

        assert!(decode_client_icon(&[]).is_none());
        assert!(decode_client_icon(b"not a png").is_none());
        let huge = Image {
            width: MAX_ICON_EDGE + 1,
            height: 1,
            rgba: vec![255; ((MAX_ICON_EDGE + 1) * 4) as usize],
        };
        let huge_bytes = mako_assets::encode_png(&huge).unwrap();
        assert!(decode_client_icon(&huge_bytes).is_none());
    }
}
