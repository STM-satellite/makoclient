use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use reqwest::header::CONTENT_TYPE;
use serde::Serialize;

use crate::menu::config_dir;
use crate::os_info;

pub const ENDPOINT: &str = "https://telemetry.makoclient.com";
const SENDS: bool = !cfg!(any(debug_assertions, feature = "dev"));
/// Reports carry the release version and the commit they were built from.
const VERSION: &str = concat!(env!("MAKO_RELEASE_VERSION"), "+", env!("MAKO_GIT_COMMIT"));
const MAX_OUTBOX: usize = 50;
const MAX_BODY: usize = 64 * 1024;
const MAX_BACKTRACE: usize = 48 * 1024;
const MARKER: &str = "running";
/// Locked by a running game for as long as it lives, so a second one does not report it as ended.
const MARKER_LOCK: &str = "running.lock";
/// Written by the launcher when the game process ends: `exit=<code>`, `exit=signal <n>` or `exit=stopped`.
const LAST_EXIT: &str = "last-exit";
const NOTE_EVERY: Duration = Duration::from_secs(30);
/// How often a running game says it is still open, for the "playing now" count.
const ONLINE_EVERY: Duration = Duration::from_secs(5 * 60);
const INSTALL_ID: &str = "install-id";
const OUTBOX: &str = "outbox";
/// The daily player count's state: the last day it was sent, and the seconds in a world on the day it counts.
const DAILY: &str = "daily";
/// A day's minutes are capped at a full day, as the telemetry service expects.
const MAX_DAY_MINUTES: u64 = 1440;
const BUCKET_MS: f64 = 0.25;
const BUCKETS: usize = 1024;
/// Version 2 of the session and "playing now" messages carry the system, settings and slow frame counts.
const BODY_VERSION: u8 = 2;
/// The first "playing now" message waits until the window is open, so it can say which display server it uses.
const ONLINE_FIRST: Duration = Duration::from_secs(10);
/// A frame is slow when it takes more than this many times the usual frame time...
const SLOW_FACTOR: f32 = 2.0;
/// ...and at least this many milliseconds more, so frames of a few milliseconds are not counted for jitter.
const SLOW_EXCESS_MS: f32 = 1.0;
/// Frames that only set the usual frame time at the start of a session.
const SLOW_WARMUP: u32 = 120;
/// A frame that took this long was a pause (the window was moved or the game was suspended), not a slow frame.
const SLOW_PAUSE_MS: f32 = 1000.0;
/// A part must take this share of a slow frame to be named as its cause.
const CAUSE_SHARE: f32 = 0.3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Consent {
    pub analytics: bool,
    pub crash_reports: bool,
    /// The anonymous daily player count. The launcher asks for it (`--daily-count`) unless the player turned it
    /// off; a game started any other way, such as a test run, is not counted.
    pub daily_count: bool,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Gpu {
    pub name: String,
    pub backend: String,
    pub driver: String,
}

/// What the player is doing, for the "playing now" count and the time spent in each mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Activity {
    /// In a menu or on a loading screen.
    #[default]
    Menu,
    /// In a world of their own (the built-in server).
    Singleplayer,
    /// Connected to a server.
    Multiplayer,
}

impl Activity {
    pub const fn in_game(self) -> bool {
        !matches!(self, Self::Menu)
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Menu => "menu",
            Self::Singleplayer => "singleplayer",
            Self::Multiplayer => "multiplayer",
        }
    }

    const fn code(self) -> u8 {
        match self {
            Self::Menu => 0,
            Self::Singleplayer => 1,
            Self::Multiplayer => 2,
        }
    }

    const fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Singleplayer,
            2 => Self::Multiplayer,
            _ => Self::Menu,
        }
    }
}

/// Says which Minecraft version this run plays (`1.8.9` or `1.21.11`). The 1.8.9 client is the default.
pub fn set_game(version: &'static str) {
    let _ = GAME.set(version);
}

fn game() -> &'static str {
    GAME.get().copied().unwrap_or("1.8.9")
}

/// Says which display server the window really uses (`wayland` or `x11`); it can differ from the session when
/// the game runs through XWayland.
pub fn set_display_server(name: &'static str) {
    let _ = DISPLAY.set(name);
}

fn display_server() -> &'static str {
    if let Some(name) = DISPLAY.get() {
        return name;
    }
    if !cfg!(target_os = "linux") {
        return "";
    }
    match std::env::var("XDG_SESSION_TYPE").as_deref() {
        Ok("wayland") => "wayland",
        Ok("x11") => "x11",
        _ => "",
    }
}

static CONSENT: OnceLock<Consent> = OnceLock::new();
static GPU: OnceLock<Gpu> = OnceLock::new();
static GAME: OnceLock<&'static str> = OnceLock::new();
static DISPLAY: OnceLock<&'static str> = OnceLock::new();
static ACTIVITY: AtomicU8 = AtomicU8::new(0);
static RUN: std::sync::Mutex<Option<Run>> = std::sync::Mutex::new(None);
static HAS_RUN: AtomicBool = AtomicBool::new(false);
static HEARTBEAT_STATE: AtomicU8 = AtomicU8::new(2);
static HEARTBEAT_LAST_SECS: AtomicU64 = AtomicU64::new(0);
static START_INSTANT: OnceLock<Instant> = OnceLock::new();
static MARKER_WRITER: OnceLock<Sender<MarkerWrite>> = OnceLock::new();
static HELD_LOCK: OnceLock<File> = OnceLock::new();
static OTHER_RUNNING: AtomicBool = AtomicBool::new(false);

enum MarkerWrite {
    Write(PathBuf, String),
    Remove(PathBuf),
}

fn monotonic_secs() -> u64 {
    START_INSTANT.get_or_init(Instant::now).elapsed().as_secs()
}

fn marker_writer() -> Option<&'static Sender<MarkerWrite>> {
    if MARKER_WRITER.get().is_none() {
        let (tx, rx) = mpsc::channel::<MarkerWrite>();
        if std::thread::Builder::new()
            .name("mako-telemetry-marker".into())
            .spawn(move || {
                while let Ok(msg) = rx.recv() {
                    match msg {
                        MarkerWrite::Write(path, text) => {
                            let _ = std::fs::write(path, text);
                        }
                        MarkerWrite::Remove(path) => {
                            let _ = std::fs::remove_file(path);
                        }
                    }
                }
            })
            .is_ok()
        {
            let _ = MARKER_WRITER.set(tx);
        }
    }
    MARKER_WRITER.get()
}

/// What the running marker says about this run, so a report after a hard crash can say how far the game got.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Note {
    version: String,
    started: u64,
    alive: u64,
    in_game: bool,
    gpu: Gpu,
}

impl Note {
    fn text(&self) -> String {
        format!(
            "version={}\nstarted={}\nalive={}\nin_game={}\ngpu_name={}\ngpu_backend={}\ngpu_driver={}\n",
            one_line(&self.version),
            self.started,
            self.alive,
            u8::from(self.in_game),
            one_line(&self.gpu.name),
            one_line(&self.gpu.backend),
            one_line(&self.gpu.driver),
        )
    }

    fn parse(text: &str) -> Option<Self> {
        let mut note = Self::default();
        let mut started = false;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key {
                "started" => {
                    note.started = value.parse().ok()?;
                    started = true;
                }
                "alive" => note.alive = value.parse().unwrap_or(0),
                "version" => note.version = cap(value, 32),
                "in_game" => note.in_game = value == "1",
                "gpu_name" => note.gpu.name = cap(value, 128),
                "gpu_backend" => note.gpu.backend = cap(value, 16),
                "gpu_driver" => note.gpu.driver = cap(value, 128),
                _ => {}
            }
        }
        started.then_some(note)
    }
}

struct Run {
    marker: PathBuf,
    note: Note,
    written: std::time::Instant,
}

fn one_line(text: &str) -> String {
    text.replace(['\n', '\r'], " ")
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn dir() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("telemetry"))
}

pub fn set_gpu(info: &wgpu::AdapterInfo) {
    let _ = GPU.set(Gpu {
        name: cap(&info.name, 128),
        backend: format!("{:?}", info.backend),
        driver: cap(&format!("{} {}", info.driver, info.driver_info), 128),
    });
    update_note(|note| note.gpu = gpu(), true);
}

/// Called every frame. Rewrites the running marker when the player enters or leaves a world, and every 30 seconds.
pub fn heartbeat(activity: Activity) {
    ACTIVITY.store(activity.code(), Ordering::Relaxed);
    if !HAS_RUN.load(Ordering::Relaxed) {
        return;
    }
    let in_game = activity.in_game();
    let state = u8::from(in_game);
    let now_secs = monotonic_secs();
    let prev = HEARTBEAT_STATE.load(Ordering::Relaxed);
    let last = HEARTBEAT_LAST_SECS.load(Ordering::Relaxed);
    if prev == state && now_secs.saturating_sub(last) < NOTE_EVERY.as_secs() {
        return;
    }
    HEARTBEAT_STATE.store(state, Ordering::Relaxed);
    HEARTBEAT_LAST_SECS.store(now_secs, Ordering::Relaxed);
    update_note(|note| note.in_game = in_game, false);
}

fn update_note(change: impl FnOnce(&mut Note), force: bool) {
    let Ok(mut run) = RUN.lock() else {
        return;
    };
    let Some(run) = run.as_mut() else {
        return;
    };
    let was_in_game = run.note.in_game;
    let changed = if force {
        change(&mut run.note);
        true
    } else {
        change(&mut run.note);
        run.note.in_game != was_in_game
    };
    if !force && !changed && run.written.elapsed() < NOTE_EVERY {
        return;
    }
    run.note.alive = unix_now();
    run.written = std::time::Instant::now();
    let path = run.marker.clone();
    let text = run.note.text();
    if let Some(writer) = marker_writer() {
        let _ = writer.send(MarkerWrite::Write(path, text));
    } else {
        let _ = std::fs::write(&path, text);
    }
}

pub fn gpu() -> Gpu {
    GPU.get().cloned().unwrap_or_default()
}

pub fn start(consent: Consent) {
    let _ = CONSENT.set(consent);
    if !SENDS {
        return;
    }
    let Some(dir) = dir() else {
        return;
    };
    match claim(&dir) {
        Some(lock) => {
            if let Some(lock) = lock {
                let _ = HELD_LOCK.set(lock);
            }
            prepare(&dir, consent);
        }
        None => {
            OTHER_RUNNING.store(true, Ordering::Relaxed);
            apply_consent(&dir, consent);
        }
    }
    if consent.analytics || consent.crash_reports || consent.daily_count {
        let outbox = dir.join(OUTBOX);
        let _ = std::thread::Builder::new()
            .name("mako-telemetry".into())
            .spawn(move || send_outbox(&outbox, ENDPOINT));
    }
    if consent.daily_count {
        let _ = std::thread::Builder::new()
            .name("mako-online".into())
            .spawn(|| online_loop(ENDPOINT));
    }
}

/// The "playing now" count: while the game is open it says so every 5 minutes, under the same setting as
/// the daily count. The id is random for each start of the game and is never stored, so two starts, or this
/// and the daily count, cannot be linked. The server forgets it 10 minutes after the last message.
fn online_loop(endpoint: &str) {
    let Some(session) = random_hex() else {
        return;
    };
    let Some(client) = http_client() else {
        return;
    };
    let url = format!("{endpoint}/v1/online");
    std::thread::sleep(ONLINE_FIRST);
    loop {
        let _ = client
            .post(&url)
            .header(CONTENT_TYPE, "application/json")
            .body(online_body(&session, activity()))
            .send();
        std::thread::sleep(ONLINE_EVERY);
    }
}

/// The message holds a random id, what the player is doing and a coarse description of the system and the
/// game: nothing that names the player or the machine, and nothing that is the same for one player only.
fn online_body(session: &str, activity: Activity) -> Vec<u8> {
    let os = os_info::detect();
    serde_json::to_vec(&serde_json::json!({
        "v": BODY_VERSION,
        "session": session,
        "activity": activity.name(),
        "version": env!("MAKO_RELEASE_VERSION"),
        "game": game(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "os_name": os.name,
        "os_version": os.version,
        "display": display_server(),
    }))
    .unwrap_or_default()
}

fn activity() -> Activity {
    Activity::from_code(ACTIVITY.load(Ordering::Relaxed))
}

fn random_hex() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// `None` when another running game holds the marker. `Some(None)` when the folder cannot be locked, which
/// is treated as running alone.
fn claim(dir: &Path) -> Option<Option<File>> {
    let file = std::fs::create_dir_all(dir)
        .and_then(|()| File::create(dir.join(MARKER_LOCK)))
        .ok();
    let Some(file) = file else {
        return Some(None);
    };
    match file.try_lock() {
        Ok(()) => Some(Some(file)),
        Err(TryLockError::WouldBlock) => None,
        Err(TryLockError::Error(_)) => Some(None),
    }
}

fn apply_consent(dir: &Path, consent: Consent) {
    let outbox = dir.join(OUTBOX);
    if !consent.analytics {
        let _ = std::fs::remove_file(dir.join(INSTALL_ID));
        remove_kind(&outbox, "session");
    }
    if !consent.crash_reports {
        remove_kind(&outbox, "crash");
    }
    if consent.daily_count {
        count_day(dir, &utc_day(unix_now()));
    } else {
        let _ = std::fs::remove_file(dir.join(DAILY));
        remove_kind(&outbox, "daily");
    }
}

fn prepare(dir: &Path, consent: Consent) {
    apply_consent(dir, consent);
    let outbox = dir.join(OUTBOX);
    let marker = dir.join(MARKER);
    let last_exit = std::fs::read_to_string(dir.join(LAST_EXIT)).ok();
    let _ = std::fs::remove_file(dir.join(LAST_EXIT));
    if consent.crash_reports
        && let Ok(text) = std::fs::read_to_string(&marker)
    {
        let exit = last_exit.as_deref().and_then(parse_exit);
        if exit.as_deref() != Some("stopped") {
            let note = Note::parse(&text);
            queue_at(
                &outbox,
                "crash",
                &CrashBody::unexpected_exit_after(note.as_ref(), exit.as_deref()),
            );
        }
    }
    if std::fs::create_dir_all(dir).is_ok() {
        let now = unix_now();
        let note = Note {
            version: VERSION.to_owned(),
            started: now,
            alive: now,
            ..Note::default()
        };
        if consent.crash_reports {
            let _ = std::fs::write(&marker, note.text());
            if let Ok(mut run) = RUN.lock() {
                *run = Some(Run {
                    marker,
                    note,
                    written: std::time::Instant::now(),
                });
                HEARTBEAT_STATE.store(0, Ordering::Relaxed);
                HEARTBEAT_LAST_SECS.store(monotonic_secs(), Ordering::Relaxed);
                HAS_RUN.store(true, Ordering::Release);
            }
        } else {
            // No marker for a run without crash reports, so nothing about it is sent if reports are turned on
            // later.
            let _ = std::fs::remove_file(&marker);
        }
    }
}

/// The launcher's note on how the process ended. Only short, plain values are passed on.
fn parse_exit(text: &str) -> Option<String> {
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix("exit="))?
        .trim();
    let plain = !value.is_empty()
        && value.len() <= 24
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b' ' || b == b'-');
    plain.then(|| value.to_owned())
}

pub fn clean_exit(stats: &SessionStats, view: SessionView) {
    let Some(dir) = dir() else {
        return;
    };
    if !SENDS {
        return;
    }
    remove_marker(&dir);
    if CONSENT.get().is_some_and(|consent| consent.daily_count) {
        add_played(&dir, &utc_day(unix_now()), stats.in_game as u64);
    }
    if CONSENT.get().is_some_and(|consent| consent.analytics)
        && let Some(body) = stats.body(install_id(&dir), view)
    {
        queue_at(&dir.join(OUTBOX), "session", &body);
    }
}

pub fn record_panic(message: &str, location: &str, thread: &str, backtrace: &str) {
    if !SENDS || !CONSENT.get().is_some_and(|consent| consent.crash_reports) {
        return;
    }
    let Some(dir) = dir() else {
        return;
    };
    queue_at(
        &dir.join(OUTBOX),
        "crash",
        &CrashBody::panic(message, location, thread, backtrace),
    );
    remove_marker(&dir);
}

/// The game ended on purpose before it could run, with an error or a missing file. The run is not a crash:
/// its marker is removed, and when crash reports are on, one report carries the error text.
pub fn startup_failed(error: &str) {
    if !SENDS {
        return;
    }
    let Some(dir) = dir() else {
        return;
    };
    if CONSENT.get().is_some_and(|consent| consent.crash_reports) {
        queue_startup_error(&dir.join(OUTBOX), error);
    }
    remove_marker(&dir);
}

/// The game ended on purpose, such as a cancelled quick setup, with nothing to report.
pub fn deliberate_exit() {
    if !SENDS {
        return;
    }
    if let Some(dir) = dir() {
        remove_marker(&dir);
    }
}

fn remove_marker(dir: &Path) {
    end_run();
    if OTHER_RUNNING.load(Ordering::Relaxed) {
        return;
    }
    let marker = dir.join(MARKER);
    if let Some(writer) = MARKER_WRITER.get() {
        let _ = writer.send(MarkerWrite::Remove(marker.clone()));
    }
    let _ = std::fs::remove_file(marker);
}

fn queue_startup_error(outbox: &Path, error: &str) {
    queue_at(outbox, "crash", &CrashBody::startup_error(error));
}

/// Stops heartbeats from writing the marker again after it was removed.
fn end_run() {
    HAS_RUN.store(false, Ordering::Release);
    if let Ok(mut run) = RUN.lock() {
        *run = None;
    }
}

#[derive(Debug, Serialize)]
struct CrashBody {
    v: u8,
    kind: &'static str,
    version: String,
    os: &'static str,
    arch: &'static str,
    gpu: Gpu,
    message: String,
    location: String,
    thread: String,
    backtrace: String,
}

impl CrashBody {
    fn base(kind: &'static str) -> Self {
        Self {
            v: 1,
            kind,
            version: VERSION.to_owned(),
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            gpu: gpu(),
            message: String::new(),
            location: String::new(),
            thread: String::new(),
            backtrace: String::new(),
        }
    }

    #[cfg(test)]
    fn unexpected_exit() -> Self {
        Self::base("unexpected_exit")
    }

    /// A report for a run that left its marker behind. The message says how long the run lasted, whether the
    /// player was in a world and how the process ended, when the marker and the launcher know it.
    fn unexpected_exit_after(note: Option<&Note>, exit: Option<&str>) -> Self {
        let mut parts = Vec::new();
        if let Some(note) = note {
            if note.alive >= note.started {
                parts.push(format!("ran about {} s", note.alive - note.started));
            }
            parts.push(
                if note.in_game {
                    "in a world"
                } else {
                    "in the menus"
                }
                .to_owned(),
            );
        }
        if let Some(exit) = exit {
            parts.push(format!("exit {exit}"));
        }
        // The crashed run may have been an older build than the one sending the report.
        let version = note
            .map(|note| note.version.clone())
            .filter(|version| !version.is_empty())
            .unwrap_or_else(|| VERSION.to_owned());
        Self {
            version,
            gpu: note.map_or_else(gpu, |note| note.gpu.clone()),
            message: parts.join(", "),
            ..Self::base("unexpected_exit")
        }
    }

    /// Sent as a `panic` report with the location `startup`, because the telemetry service takes only
    /// `panic` and `unexpected_exit`.
    fn startup_error(error: &str) -> Self {
        Self {
            message: cap(
                &anonymize(&format!("startup error: {}", one_line(error))),
                2048,
            ),
            location: "startup".to_owned(),
            thread: "main".to_owned(),
            ..Self::base("panic")
        }
    }

    fn panic(message: &str, location: &str, thread: &str, backtrace: &str) -> Self {
        Self {
            message: cap(&anonymize(message), 2048),
            location: cap(&anonymize(location), 512),
            thread: cap(thread, 64),
            backtrace: cap(&anonymize(backtrace), MAX_BACKTRACE),
            ..Self::base("panic")
        }
    }
}

/// The settings that explain how fast the game ran, as they were when the session ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionView {
    pub render_distance: u8,
    pub width: u32,
    pub height: u32,
    /// Render scale in percent.
    pub render_scale: u8,
    pub motion_blur: bool,
    /// The frame rate limit, 0 for none.
    pub fps_limit: u32,
    pub vsync: bool,
    pub low_latency: bool,
    pub fullscreen: bool,
    pub fancy_graphics: bool,
    /// 0 off, 1 minimum, 2 maximum.
    pub smooth_lighting: u8,
    pub present_mode: &'static str,
}

/// The name the statistics service knows a wgpu present mode by.
pub fn present_mode_name(mode: wgpu::PresentMode) -> &'static str {
    match mode {
        wgpu::PresentMode::AutoVsync => "AutoVsync",
        wgpu::PresentMode::AutoNoVsync => "AutoNoVsync",
        wgpu::PresentMode::Fifo => "Fifo",
        wgpu::PresentMode::FifoRelaxed => "FifoRelaxed",
        wgpu::PresentMode::Immediate => "Immediate",
        wgpu::PresentMode::Mailbox => "Mailbox",
    }
}

/// How long the parts of one frame took, as far as the game measures them all the time. A frame that was
/// slow gets the part that took most of it as its cause.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameParts {
    /// Waiting for the next image of the window.
    pub acquire: Duration,
    /// Waiting for the graphics card to finish an earlier frame.
    pub gpu_wait: Duration,
    /// The game tick (the built-in server and the player's physics).
    pub tick: Duration,
    /// Building and uploading terrain meshes.
    pub mesh: Duration,
    /// Preparing and encoding the frame's draw commands.
    pub render: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    Acquire,
    GpuWait,
    Tick,
    Mesh,
    Render,
    Other,
}

impl FrameParts {
    fn cause(&self, frame_ms: f32) -> Cause {
        let parts = [
            (Cause::Acquire, self.acquire),
            (Cause::GpuWait, self.gpu_wait),
            (Cause::Tick, self.tick),
            (Cause::Mesh, self.mesh),
            (Cause::Render, self.render),
        ];
        let (cause, longest) = parts
            .into_iter()
            .max_by_key(|(_, time)| *time)
            .unwrap_or((Cause::Other, Duration::ZERO));
        if longest.as_secs_f32() * 1000.0 >= frame_ms * CAUSE_SHARE {
            cause
        } else {
            Cause::Other
        }
    }
}

/// Finds slow frames: those far above the usual frame time, which follows the game as it changes.
#[derive(Debug, Default)]
struct Typical {
    ms: f32,
    seen: u32,
}

impl Typical {
    fn slow(&mut self, ms: f32) -> bool {
        if self.seen < SLOW_WARMUP {
            self.seen += 1;
            self.ms = if self.seen == 1 {
                ms
            } else {
                self.ms + (ms - self.ms) / 16.0
            };
            return false;
        }
        let slow = ms > self.ms * SLOW_FACTOR && ms - self.ms > SLOW_EXCESS_MS;
        // A slow frame hardly moves the usual time, but a lasting change (a bigger scene, a lower frame rate
        // limit) is followed in the end.
        self.ms += (ms - self.ms) / if slow { 256.0 } else { 32.0 };
        slow
    }
}

/// Time and frames in one mode, and how many of its frames were slow for each cause.
#[derive(Debug, Default, Clone, PartialEq)]
struct ModeStats {
    seconds: f64,
    frames: u64,
    slow: u64,
    causes: [u64; 6],
}

impl ModeStats {
    fn body(&self) -> ModeBody {
        let [acquire, gpu_wait, tick, mesh, render, other] = self.causes;
        ModeBody {
            seconds: self.seconds as u64,
            frames: self.frames,
            slow: self.slow,
            acquire,
            gpu_wait,
            tick,
            mesh,
            render,
            other,
        }
    }
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct ModeBody {
    seconds: u64,
    frames: u64,
    slow: u64,
    acquire: u64,
    gpu_wait: u64,
    tick: u64,
    mesh: u64,
    render: u64,
    other: u64,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct PlayBody {
    singleplayer: ModeBody,
    multiplayer: ModeBody,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct SystemBody {
    name: String,
    version: String,
    edition: String,
    kernel: String,
    display: &'static str,
    desktop: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct SettingsBody {
    render_scale: u8,
    motion_blur: bool,
    fps_limit: u32,
    vsync: bool,
    low_latency: bool,
    fullscreen: bool,
    graphics: &'static str,
    smooth_lighting: u8,
    present_mode: &'static str,
}

#[derive(Debug, Serialize, PartialEq)]
struct SessionBody {
    v: u8,
    install: String,
    version: &'static str,
    os: &'static str,
    arch: &'static str,
    gpu: Gpu,
    seconds_total: u64,
    seconds_in_game: u64,
    frames: u64,
    avg_fps: f64,
    low1_fps: f64,
    render_distance: u8,
    width: u32,
    height: u32,
    game: &'static str,
    system: SystemBody,
    settings: SettingsBody,
    play: PlayBody,
}

pub struct SessionStats {
    started: std::time::Instant,
    in_game: f64,
    frames: u64,
    histogram: Box<[u32; BUCKETS]>,
    singleplayer: ModeStats,
    multiplayer: ModeStats,
    typical: Typical,
    /// The parts of the frame that just ended; the next call to `frame` says how long that frame took.
    pending: FrameParts,
}

impl Default for SessionStats {
    fn default() -> Self {
        Self {
            started: std::time::Instant::now(),
            in_game: 0.0,
            frames: 0,
            histogram: Box::new([0; BUCKETS]),
            singleplayer: ModeStats::default(),
            multiplayer: ModeStats::default(),
            typical: Typical::default(),
            pending: FrameParts::default(),
        }
    }
}

impl SessionStats {
    /// Remembers how the frame that just ended spent its time.
    pub fn parts(&mut self, parts: FrameParts) {
        self.pending = parts;
    }

    /// Counts a frame that took `seconds`, in the mode the player was in.
    pub fn frame(&mut self, seconds: f32, activity: Activity) {
        let parts = std::mem::take(&mut self.pending);
        if !activity.in_game() || !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        let secs = f64::from(seconds);
        self.in_game += secs;
        self.frames += 1;
        let bucket = ((secs * 1000.0 / BUCKET_MS) as usize).min(BUCKETS - 1);
        self.histogram[bucket] += 1;
        let ms = seconds * 1000.0;
        let slow = ms < SLOW_PAUSE_MS && self.typical.slow(ms);
        let mode = match activity {
            Activity::Multiplayer => &mut self.multiplayer,
            _ => &mut self.singleplayer,
        };
        mode.seconds += secs;
        mode.frames += 1;
        if slow {
            mode.slow += 1;
            mode.causes[parts.cause(ms) as usize] += 1;
        }
    }

    fn slow_frame_ms(&self) -> f64 {
        let mut left = self.frames.div_ceil(100);
        for (bucket, count) in self.histogram.iter().enumerate().rev() {
            let count = u64::from(*count);
            if count >= left {
                return (bucket as f64 + 1.0) * BUCKET_MS;
            }
            left -= count;
        }
        BUCKET_MS
    }

    fn body(&self, install: Option<String>, view: SessionView) -> Option<SessionBody> {
        if self.frames == 0 {
            return None;
        }
        let os = os_info::detect();
        Some(SessionBody {
            v: BODY_VERSION,
            install: install?,
            version: VERSION,
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            gpu: gpu(),
            seconds_total: self.started.elapsed().as_secs(),
            seconds_in_game: self.in_game as u64,
            frames: self.frames,
            avg_fps: round(self.frames as f64 / self.in_game),
            low1_fps: round(1000.0 / self.slow_frame_ms()),
            render_distance: view.render_distance,
            width: view.width,
            height: view.height,
            game: game(),
            system: SystemBody {
                name: os.name.clone(),
                version: os.version.clone(),
                edition: os.edition.clone(),
                kernel: os.kernel.clone(),
                display: display_server(),
                desktop: os.desktop.clone(),
            },
            settings: SettingsBody {
                render_scale: view.render_scale,
                motion_blur: view.motion_blur,
                fps_limit: view.fps_limit,
                vsync: view.vsync,
                low_latency: view.low_latency,
                fullscreen: view.fullscreen,
                graphics: if view.fancy_graphics { "fancy" } else { "fast" },
                smooth_lighting: view.smooth_lighting,
                present_mode: view.present_mode,
            },
            play: PlayBody {
                singleplayer: self.singleplayer.body(),
                multiplayer: self.multiplayer.body(),
            },
        })
    }
}

/// The UTC date of a Unix time, as `2026-12-01`.
fn utc_day(unix: u64) -> String {
    // Days to a civil date (Howard Hinnant's algorithm), for dates after 1970.
    let z = unix / 86400 + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// What the `daily` file says: the last day the count was sent, and the day the stored seconds belong to.
#[derive(Debug, Default, PartialEq, Eq)]
struct DailyState {
    sent: String,
    day: String,
    seconds: u64,
}

impl DailyState {
    fn read(dir: &Path) -> Self {
        let mut state = Self::default();
        let text = std::fs::read_to_string(dir.join(DAILY)).unwrap_or_default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("sent", v)) => state.sent = cap(v, 10),
                Some(("day", v)) => state.day = cap(v, 10),
                Some(("seconds", v)) => state.seconds = v.parse().unwrap_or(0),
                _ => {}
            }
        }
        state
    }

    fn write(&self, dir: &Path) {
        if std::fs::create_dir_all(dir).is_ok() {
            let text = format!(
                "sent={}\nday={}\nseconds={}\n",
                self.sent, self.day, self.seconds
            );
            let _ = std::fs::write(dir.join(DAILY), text);
        }
    }
}

#[derive(Debug, Serialize, PartialEq)]
struct Played {
    day: String,
    minutes: u64,
}

/// The daily player count: no install id, only the day and, for an earlier day, the minutes in a world.
#[derive(Debug, Serialize, PartialEq)]
struct DailyBody {
    v: u8,
    version: &'static str,
    os: &'static str,
    arch: &'static str,
    day: String,
    played: Option<Played>,
}

/// On the first start of a UTC day, queues that day's count with the minutes played on the last day stored.
fn count_day(dir: &Path, today: &str) {
    let mut state = DailyState::read(dir);
    if state.sent == today {
        return;
    }
    let minutes = (state.seconds / 60).min(MAX_DAY_MINUTES);
    let played =
        (!state.day.is_empty() && state.day.as_str() < today && minutes > 0).then(|| Played {
            day: state.day.clone(),
            minutes,
        });
    queue_at(
        &dir.join(OUTBOX),
        "daily",
        &DailyBody {
            v: 1,
            version: VERSION,
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            day: today.to_owned(),
            played,
        },
    );
    state = DailyState {
        sent: today.to_owned(),
        day: today.to_owned(),
        seconds: 0,
    };
    state.write(dir);
}

/// Adds a session's seconds in a world to today's total, sent with the first count of a later day.
fn add_played(dir: &Path, today: &str, seconds: u64) {
    let mut state = DailyState::read(dir);
    if state.day != today {
        // The game ran past midnight: the seconds count for the new day.
        state.day = today.to_owned();
        state.seconds = 0;
    }
    state.seconds = state
        .seconds
        .saturating_add(seconds)
        .min(MAX_DAY_MINUTES * 60);
    state.write(dir);
}

fn round(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn install_id(dir: &Path) -> Option<String> {
    let path = dir.join(INSTALL_ID);
    if let Ok(text) = std::fs::read_to_string(&path) {
        let text = text.trim();
        if text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(text.to_owned());
        }
    }
    let id = random_hex()?;
    std::fs::create_dir_all(dir).ok()?;
    std::fs::write(&path, &id).ok()?;
    Some(id)
}

fn queue_at(outbox: &Path, kind: &str, body: &impl Serialize) {
    let Ok(bytes) = serde_json::to_vec(body) else {
        return;
    };
    if bytes.len() > MAX_BODY || std::fs::create_dir_all(outbox).is_err() {
        return;
    }
    let mut files = entries(outbox);
    while files.len() >= MAX_OUTBOX {
        let _ = std::fs::remove_file(files.remove(0));
    }
    let mut suffix = [0u8; 4];
    let _ = getrandom::fill(&mut suffix);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let name = format!(
        "{kind}-{millis:013}-{:08x}.json",
        u32::from_le_bytes(suffix)
    );
    let _ = std::fs::write(outbox.join(name), bytes);
}

fn entries(outbox: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(outbox)
        .map(|read| {
            read.filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
                .collect()
        })
        .unwrap_or_default();
    files.sort_by_key(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.split('-').nth(1))
            .map(str::to_owned)
    });
    files
}

fn kind_of(path: &Path) -> Option<&'static str> {
    let name = path.file_name()?.to_str()?;
    ["crash", "session", "daily"]
        .into_iter()
        .find(|kind| name.starts_with(&format!("{kind}-")))
}

fn remove_kind(outbox: &Path, kind: &str) {
    for path in entries(outbox) {
        if kind_of(&path) == Some(kind) {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub fn analytics_allowed() -> bool {
    SENDS && CONSENT.get().is_some_and(|consent| consent.analytics)
}

pub fn post_json(url: &str, body: Vec<u8>) -> bool {
    let Some(client) = http_client() else {
        return false;
    };
    client
        .post(url)
        .header(CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .is_ok_and(|response| response.status().is_success())
}

fn http_client() -> Option<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()
}

fn send_outbox(outbox: &Path, endpoint: &str) -> usize {
    let files = entries(outbox);
    if files.is_empty() {
        return 0;
    }
    let Some(client) = http_client() else {
        return 0;
    };
    let mut sent = 0;
    for path in files {
        let Some(kind) = kind_of(&path) else {
            let _ = std::fs::remove_file(&path);
            continue;
        };
        let Ok(body) = std::fs::read(&path) else {
            continue;
        };
        if body.len() > MAX_BODY {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        let response = client
            .post(format!("{endpoint}/v1/{kind}"))
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send();
        match response {
            Ok(response) if response.status().is_success() => {
                let _ = std::fs::remove_file(&path);
                sent += 1;
            }
            Ok(response) if response.status().is_client_error() => {
                log::warn!("telemetry refused: HTTP {}", response.status());
                let _ = std::fs::remove_file(&path);
            }
            Ok(_) | Err(_) => break,
        }
    }
    sent
}

pub fn cap(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

pub fn anonymize(text: &str) -> String {
    let mut text = mako_auth::redact(text);
    for var in ["HOME", "USERPROFILE"] {
        if let Some(home) = std::env::var_os(var).and_then(|home| home.into_string().ok())
            && home.len() > 3
        {
            text = text.replace(&home, "~");
        }
    }
    for var in ["USER", "USERNAME"] {
        if let Some(user) = std::env::var_os(var).and_then(|user| user.into_string().ok())
            && user.len() >= 3
        {
            text = text.replace(&user, "[user]");
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    #[test]
    fn slow_frames_give_the_one_percent_low() {
        let mut stats = SessionStats::default();
        for _ in 0..990 {
            stats.frame(0.004, Activity::Singleplayer);
        }
        for _ in 0..10 {
            stats.frame(0.020, Activity::Singleplayer);
        }
        stats.frame(0.5, Activity::Menu);
        let body = stats
            .body(Some("a".repeat(32)), SessionView::default())
            .unwrap();
        assert_eq!(body.frames, 1000);
        assert!((body.low1_fps - 49.4).abs() < 1.0, "{}", body.low1_fps);
        assert!((body.avg_fps - 240.4).abs() < 0.2, "{}", body.avg_fps);
        assert_eq!(body.install.len(), 32);
    }

    #[test]
    fn a_session_without_frames_or_install_id_sends_nothing() {
        let mut stats = SessionStats::default();
        assert!(
            stats
                .body(Some("a".repeat(32)), SessionView::default())
                .is_none()
        );
        stats.frame(0.01, Activity::Singleplayer);
        assert!(stats.body(None, SessionView::default()).is_none());
    }

    #[test]
    fn the_install_id_is_random_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let first = install_id(dir.path()).unwrap();
        assert_eq!(first.len(), 32);
        assert_eq!(install_id(dir.path()).unwrap(), first);
        let other = tempfile::tempdir().unwrap();
        assert_ne!(install_id(other.path()).unwrap(), first);
    }

    #[test]
    fn the_outbox_keeps_the_newest_files_only() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..MAX_OUTBOX + 5 {
            queue_at(dir.path(), "crash", &CrashBody::unexpected_exit());
        }
        assert_eq!(entries(dir.path()).len(), MAX_OUTBOX);
    }

    #[test]
    fn withdrawing_consent_deletes_the_install_id_and_queued_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let outbox = dir.path().join(OUTBOX);
        install_id(dir.path()).unwrap();
        queue_at(&outbox, "session", &serde_json::json!({"v": 1}));
        queue_at(&outbox, "crash", &serde_json::json!({"v": 1}));
        prepare(
            dir.path(),
            Consent {
                analytics: false,
                crash_reports: true,
                daily_count: false,
            },
        );
        assert!(!dir.path().join(INSTALL_ID).exists());
        let left: Vec<_> = entries(&outbox).iter().filter_map(|p| kind_of(p)).collect();
        assert_eq!(left, ["crash"]);
    }

    #[test]
    fn a_marker_left_by_the_last_run_queues_an_unexpected_exit() {
        let dir = tempfile::tempdir().unwrap();
        let consent = Consent {
            analytics: false,
            crash_reports: true,
            daily_count: false,
        };
        prepare(dir.path(), consent);
        assert!(entries(&dir.path().join(OUTBOX)).is_empty());
        prepare(dir.path(), consent);
        let queued = entries(&dir.path().join(OUTBOX));
        assert_eq!(queued.len(), 1);
        let body: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&queued[0]).unwrap()).unwrap();
        assert_eq!(body["kind"], "unexpected_exit");
        assert!(body.get("install").is_none());
    }

    #[test]
    fn a_startup_error_removes_the_marker_and_is_not_a_zero_second_crash() {
        let dir = tempfile::tempdir().unwrap();
        let consent = Consent {
            analytics: false,
            crash_reports: true,
            daily_count: false,
        };
        prepare(dir.path(), consent);
        assert!(dir.path().join(MARKER).exists());
        queue_startup_error(&dir.path().join(OUTBOX), "cannot read the session");
        remove_marker(dir.path());
        assert!(!dir.path().join(MARKER).exists());
        let bodies = queued_bodies(dir.path());
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0]["kind"], "panic");
        assert_eq!(bodies[0]["location"], "startup");
        assert_eq!(
            bodies[0]["message"],
            "startup error: cannot read the session"
        );
        prepare(dir.path(), consent);
        let bodies = queued_bodies(dir.path());
        assert_eq!(bodies.len(), 1);
        assert!(bodies.iter().all(|body| body["kind"] != "unexpected_exit"));
    }

    #[test]
    fn a_startup_error_hides_the_home_folder_and_is_capped() {
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_default();
        let error = format!(
            "cannot open {home}/mako/file\nsecond line {}",
            "x".repeat(5000)
        );
        let body = serde_json::to_value(CrashBody::startup_error(&error)).unwrap();
        let message = body["message"].as_str().unwrap();
        assert!(message.len() <= 2048);
        assert!(!message.contains('\n'));
        if home.len() > 3 {
            assert!(!message.contains(&home));
            assert!(message.contains("cannot open ~"));
        }
    }

    fn queued_bodies(dir: &Path) -> Vec<serde_json::Value> {
        entries(&dir.join(OUTBOX))
            .iter()
            .map(|path| serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap())
            .collect()
    }

    #[test]
    fn the_running_marker_round_trips_its_note() {
        let note = Note {
            version: "0.1.0+abc".into(),
            started: 100,
            alive: 160,
            in_game: true,
            gpu: Gpu {
                name: "Card\nwith newline".into(),
                backend: "Vulkan".into(),
                driver: "radv 26.0".into(),
            },
        };
        let parsed = Note::parse(&note.text()).unwrap();
        assert_eq!(parsed.gpu.name, "Card with newline");
        assert_eq!(parsed.alive, 160);
        assert!(parsed.in_game);
        assert_eq!(Note::parse(""), None);
    }

    #[test]
    fn an_unexpected_exit_says_how_long_where_and_how_the_run_ended() {
        let dir = tempfile::tempdir().unwrap();
        let consent = Consent {
            analytics: false,
            crash_reports: true,
            daily_count: false,
        };
        let note = Note {
            version: "0.1.0+0123456789ab".into(),
            started: 1000,
            alive: 1754,
            in_game: true,
            gpu: Gpu {
                name: "Radeon".into(),
                backend: "Dx12".into(),
                driver: "26.1".into(),
            },
        };
        std::fs::write(dir.path().join(MARKER), note.text()).unwrap();
        std::fs::write(dir.path().join(LAST_EXIT), "exit=0xC0000005\n").unwrap();
        prepare(dir.path(), consent);
        let bodies = queued_bodies(dir.path());
        assert_eq!(bodies.len(), 1);
        assert_eq!(
            bodies[0]["message"],
            "ran about 754 s, in a world, exit 0xC0000005"
        );
        assert_eq!(bodies[0]["gpu"]["name"], "Radeon");
        assert_eq!(bodies[0]["version"], "0.1.0+0123456789ab");
        assert!(!dir.path().join(LAST_EXIT).exists());
        let fresh = Note::parse(&std::fs::read_to_string(dir.path().join(MARKER)).unwrap());
        assert!(fresh.is_some_and(|note| !note.in_game));
    }

    #[test]
    fn a_second_game_cannot_take_the_marker_of_a_running_one() {
        let dir = tempfile::tempdir().unwrap();
        let first = claim(dir.path());
        assert!(first.as_ref().is_some_and(Option::is_some));
        assert!(claim(dir.path()).is_none());
        drop(first);
        assert!(claim(dir.path()).is_some_and(|lock| lock.is_some()));
    }

    #[test]
    fn a_run_stopped_from_the_launcher_is_not_a_crash() {
        let dir = tempfile::tempdir().unwrap();
        let consent = Consent {
            analytics: false,
            crash_reports: true,
            daily_count: false,
        };
        std::fs::write(dir.path().join(MARKER), "started=5\n").unwrap();
        std::fs::write(dir.path().join(LAST_EXIT), "exit=stopped\n").unwrap();
        prepare(dir.path(), consent);
        assert!(queued_bodies(dir.path()).is_empty());
    }

    #[test]
    fn a_run_without_crash_reports_leaves_nothing_to_report_later() {
        let dir = tempfile::tempdir().unwrap();
        let off = Consent {
            analytics: false,
            crash_reports: false,
            daily_count: false,
        };
        let on = Consent {
            analytics: false,
            crash_reports: true,
            daily_count: false,
        };
        prepare(dir.path(), off);
        assert!(!dir.path().join(MARKER).exists());
        std::fs::write(dir.path().join(LAST_EXIT), "exit=signal 9\n").unwrap();
        prepare(dir.path(), on);
        assert!(queued_bodies(dir.path()).is_empty());
    }

    #[test]
    fn only_plain_exit_notes_are_passed_on() {
        assert_eq!(parse_exit("exit=signal 9\n").as_deref(), Some("signal 9"));
        assert_eq!(
            parse_exit("exit=-1073741819").as_deref(),
            Some("-1073741819")
        );
        assert_eq!(parse_exit("exit=/home/someone/x"), None);
        assert_eq!(parse_exit(&format!("exit={}", "9".repeat(40))), None);
        assert_eq!(parse_exit("nothing"), None);
    }

    #[test]
    fn crash_text_loses_the_home_folder_and_user_name() {
        let home = std::env::var("HOME").unwrap_or_default();
        if home.len() <= 3 {
            return;
        }
        let text = anonymize(&format!(
            "cannot open {home}/.minecraft access_token=abcdef0123456789"
        ));
        assert!(!text.contains(&home), "{text}");
        assert!(text.contains("~/.minecraft"), "{text}");
        assert!(!text.contains("abcdef0123456789"), "{text}");
    }

    #[test]
    fn sent_files_leave_the_outbox_and_refused_ones_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        queue_at(dir.path(), "crash", &serde_json::json!({"v": 1}));
        queue_at(dir.path(), "session", &serde_json::json!({"v": 1}));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut paths = Vec::new();
            for status in ["201 Created", "400 Bad Request"] {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                paths.push(line.split_whitespace().nth(1).unwrap().to_owned());
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    if header.trim().is_empty() {
                        break;
                    }
                    if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:")
                    {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let mut stream = stream;
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
            }
            paths
        });
        let sent = send_outbox(dir.path(), &format!("http://127.0.0.1:{port}"));
        assert_eq!(sent, 1);
        let mut paths = server.join().unwrap();
        paths.sort();
        assert_eq!(paths, ["/v1/crash", "/v1/session"]);
        assert!(entries(dir.path()).is_empty());
    }

    #[test]
    fn utc_days_are_civil_dates() {
        assert_eq!(utc_day(0), "1970-01-01");
        assert_eq!(utc_day(951_782_400), "2000-02-29");
        assert_eq!(utc_day(1_796_083_199), "2026-11-30");
        assert_eq!(utc_day(1_796_083_200), "2026-12-01");
    }

    #[test]
    fn the_daily_count_goes_once_a_day_with_the_last_days_minutes() {
        let dir = tempfile::tempdir().unwrap();
        let outbox = dir.path().join(OUTBOX);
        let read = |path: &PathBuf| -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
        };

        count_day(dir.path(), "2026-11-30");
        count_day(dir.path(), "2026-11-30");
        let queued = entries(&outbox);
        assert_eq!(queued.len(), 1);
        let first = read(&queued[0]);
        assert_eq!(first["day"], "2026-11-30");
        assert!(first["played"].is_null());
        assert!(first.get("install").is_none());

        add_played(dir.path(), "2026-11-30", 1500);
        add_played(dir.path(), "2026-11-30", 1320);
        std::fs::remove_file(&queued[0]).unwrap();
        count_day(dir.path(), "2026-12-01");
        let queued = entries(&outbox);
        assert_eq!(queued.len(), 1);
        let second = read(&queued[0]);
        assert_eq!(second["day"], "2026-12-01");
        assert_eq!(
            second["played"],
            serde_json::json!({"day": "2026-11-30", "minutes": 47})
        );

        // Under a minute in a world is not reported.
        std::fs::remove_file(&queued[0]).unwrap();
        add_played(dir.path(), "2026-12-01", 59);
        count_day(dir.path(), "2026-12-02");
        assert!(read(&entries(&outbox)[0])["played"].is_null());
    }

    #[test]
    fn the_online_message_holds_a_random_id_and_coarse_facts_only() {
        let a = random_hex().unwrap();
        let b = random_hex().unwrap();
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
        let body: serde_json::Value =
            serde_json::from_slice(&online_body(&a, Activity::Singleplayer)).unwrap();
        let mut keys: Vec<_> = body.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "activity",
                "arch",
                "display",
                "game",
                "os",
                "os_name",
                "os_version",
                "session",
                "v",
                "version"
            ]
        );
        assert_eq!(body["v"], 2);
        assert_eq!(body["session"], a);
        assert_eq!(body["activity"], "singleplayer");
        assert_eq!(body["game"], "1.8.9");
        let menu: serde_json::Value =
            serde_json::from_slice(&online_body(&a, Activity::Menu)).unwrap();
        assert_eq!(menu["activity"], "menu");
    }

    #[test]
    fn the_activity_survives_the_trip_through_the_atomic() {
        for activity in [
            Activity::Menu,
            Activity::Singleplayer,
            Activity::Multiplayer,
        ] {
            assert_eq!(Activity::from_code(activity.code()), activity);
        }
        assert!(!Activity::Menu.in_game());
        assert!(Activity::Multiplayer.in_game());
    }

    fn parts(acquire: u64, gpu_wait: u64, tick: u64, mesh: u64, render: u64) -> FrameParts {
        let ms = Duration::from_millis;
        FrameParts {
            acquire: ms(acquire),
            gpu_wait: ms(gpu_wait),
            tick: ms(tick),
            mesh: ms(mesh),
            render: ms(render),
        }
    }

    fn warmed_up() -> SessionStats {
        let mut stats = SessionStats::default();
        for _ in 0..SLOW_WARMUP + 10 {
            stats.frame(0.004, Activity::Singleplayer);
        }
        stats
    }

    #[test]
    fn a_slow_frame_is_blamed_on_the_part_that_took_most_of_it() {
        let mut stats = warmed_up();
        // 12 ms frames, three times the usual 4 ms, one for each part.
        for (parts, expect) in [
            (parts(9, 0, 0, 0, 1), 0),
            (parts(0, 9, 0, 0, 1), 1),
            (parts(0, 0, 9, 0, 1), 2),
            (parts(0, 0, 0, 9, 1), 3),
            (parts(0, 0, 0, 0, 9), 4),
            (parts(1, 1, 1, 1, 1), 5),
        ] {
            stats.parts(parts);
            stats.frame(0.012, Activity::Singleplayer);
            for _ in 0..50 {
                stats.frame(0.004, Activity::Singleplayer);
            }
            let causes = stats.singleplayer.causes;
            assert_eq!(causes[expect], 1, "cause {expect}: {causes:?}");
        }
        assert_eq!(stats.singleplayer.slow, 6);
        assert_eq!(stats.singleplayer.causes, [1; 6]);
        assert_eq!(stats.multiplayer.slow, 0);
    }

    #[test]
    fn frames_of_normal_length_and_pauses_are_not_slow() {
        let mut stats = warmed_up();
        // Jitter of under a millisecond, a bit more than twice the usual time at high frame rates.
        stats.frame(0.0009, Activity::Singleplayer);
        stats.frame(0.0035, Activity::Singleplayer);
        stats.frame(0.0049, Activity::Singleplayer);
        // The window was moved for two seconds.
        stats.frame(2.0, Activity::Singleplayer);
        assert_eq!(stats.singleplayer.slow, 0);
    }

    #[test]
    fn slow_frames_in_a_server_count_for_multiplayer_only() {
        let mut stats = SessionStats::default();
        for _ in 0..SLOW_WARMUP + 10 {
            stats.frame(0.004, Activity::Multiplayer);
        }
        stats.parts(parts(0, 0, 0, 0, 20));
        stats.frame(0.03, Activity::Multiplayer);
        assert_eq!(stats.multiplayer.slow, 1);
        assert_eq!(stats.multiplayer.causes[4], 1);
        assert_eq!(stats.singleplayer.frames, 0);
        // Menu frames are not counted at all.
        stats.frame(0.5, Activity::Menu);
        assert_eq!(stats.multiplayer.frames, u64::from(SLOW_WARMUP) + 11);
    }

    #[test]
    fn a_lasting_change_in_frame_time_stops_being_slow() {
        let mut stats = warmed_up();
        let mut slow_late = 0;
        for i in 0..3000 {
            let before = stats.singleplayer.slow;
            stats.frame(0.010, Activity::Singleplayer);
            if i >= 2000 && stats.singleplayer.slow > before {
                slow_late += 1;
            }
        }
        assert_eq!(slow_late, 0);
    }

    #[test]
    fn the_session_message_carries_the_system_settings_and_slow_counts() {
        let mut stats = warmed_up();
        stats.parts(parts(0, 0, 9, 0, 1));
        stats.frame(0.012, Activity::Singleplayer);
        let view = SessionView {
            render_distance: 12,
            width: 1920,
            height: 1080,
            render_scale: 80,
            motion_blur: true,
            fps_limit: 0,
            vsync: false,
            low_latency: true,
            fullscreen: true,
            fancy_graphics: false,
            smooth_lighting: 2,
            present_mode: present_mode_name(wgpu::PresentMode::Mailbox),
        };
        let body = stats.body(Some("a".repeat(32)), view).unwrap();
        let json = serde_json::to_value(&body).unwrap();
        assert_eq!(json["v"], 2);
        assert_eq!(json["game"], "1.8.9");
        assert_eq!(json["settings"]["render_scale"], 80);
        assert_eq!(json["settings"]["motion_blur"], true);
        assert_eq!(json["settings"]["graphics"], "fast");
        assert_eq!(json["settings"]["present_mode"], "Mailbox");
        assert_eq!(json["play"]["singleplayer"]["slow"], 1);
        assert_eq!(json["play"]["singleplayer"]["tick"], 1);
        assert_eq!(json["play"]["multiplayer"]["frames"], 0);
        for field in ["name", "version", "edition", "kernel", "display", "desktop"] {
            assert!(json["system"][field].is_string(), "{field}");
        }
        // Nothing that names the player or the machine: these are all the fields there are.
        let mut keys: Vec<_> = json.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "arch",
                "avg_fps",
                "frames",
                "game",
                "gpu",
                "height",
                "install",
                "low1_fps",
                "os",
                "play",
                "render_distance",
                "seconds_in_game",
                "seconds_total",
                "settings",
                "system",
                "v",
                "version",
                "width"
            ]
        );
    }

    #[test]
    fn turning_the_daily_count_off_forgets_it() {
        let dir = tempfile::tempdir().unwrap();
        let on = Consent {
            analytics: false,
            crash_reports: false,
            daily_count: true,
        };
        prepare(dir.path(), on);
        assert!(dir.path().join(DAILY).exists());
        assert_eq!(entries(&dir.path().join(OUTBOX)).len(), 1);
        prepare(
            dir.path(),
            Consent {
                daily_count: false,
                ..on
            },
        );
        assert!(!dir.path().join(DAILY).exists());
        assert!(entries(&dir.path().join(OUTBOX)).is_empty());
    }
}
