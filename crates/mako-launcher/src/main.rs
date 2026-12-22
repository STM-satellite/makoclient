#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(test)]
mod acl_tests;
mod tauri_update;
mod window;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

use account::Accounts;
use anyhow::{Context, Result};
use mako_launcher_core::{
    account, client_binary, crash, delta, download, import, keychain, link, mods, packs, peakstone,
    preferences, process, quick_setup, servers, update, version_art, versions,
};
use preferences::{GraphicsApi, Preferences};
use process::{ClientProcess, Session};
use serde::Serialize;
use tauri::{Emitter, Manager, State};
use update::Updates;

struct Launcher {
    preferences: Preferences,
    config_path: PathBuf,
    client_path: PathBuf,
    log_path: PathBuf,
    warning: Option<String>,
    updated_to: Option<String>,
    process: ClientProcess,
    launch_in_progress: bool,
    import_in_progress: bool,
    updates: Arc<Updates>,
    accounts: Arc<Accounts>,
    quick_setup: Arc<quick_setup::QuickSetup>,
    downloader: Arc<download::VersionInstaller>,
    minecraft_dir: PathBuf,
    game_files_ready: bool,
    game_files_present: bool,
    game_files_for: String,
}

#[derive(Serialize)]
struct GameFilesView {
    ready: bool,
    present: bool,
    progress: download::Progress,
}

#[derive(Serialize)]
struct Catalogue {
    versions: &'static [versions::GameVersion],
    mods: &'static [mods::Mod],
    categories: &'static [mods::CategoryInfo],
    graphics_apis: &'static [GraphicsApi],
}

const CATALOGUE: Catalogue = Catalogue {
    versions: versions::VERSIONS,
    mods: mods::MODS,
    categories: mods::CATEGORIES,
    graphics_apis: GraphicsApi::offered(),
};

#[derive(Serialize)]
struct Snapshot {
    preferences: Preferences,
    analytics_version: u32,
    catalogue: &'static Catalogue,
    client_available: bool,
    session: Session,
    warning: Option<String>,
    updated_to: Option<String>,
    update: update::View,
    account: account::View,
    quick_setup: QuickSetupView,
    game_files: GameFilesView,
    download: download::Progress,
    installed_versions: Vec<String>,
}

#[derive(Serialize)]
struct QuickSetupView {
    progress: quick_setup::Progress,
    can_undo: bool,
    on_battery: bool,
    apis: &'static [preferences::GraphicsApi],
}

impl Launcher {
    fn snapshot(&mut self) -> Result<Snapshot> {
        self.track_crashes()?;
        if self.game_files_for != self.preferences.game_version {
            self.game_files_for
                .clone_from(&self.preferences.game_version);
            self.game_files_present = false;
        }
        if !self.game_files_present {
            self.game_files_present = !self.needs_game_files()
                || resolve_game_files(&self.minecraft_dir, &self.preferences.game_version)
                    != download::GameFiles::Missing;
        }
        let installed_versions = mako_assets::MinecraftDir::default_root()
            .map(|root| {
                versions::VERSIONS
                    .iter()
                    .filter(|version| {
                        version.available && download::is_version_installed(&root, version.id)
                    })
                    .map(|version| version.id.to_string())
                    .collect()
            })
            .unwrap_or_default();
        Ok(Snapshot {
            preferences: self.preferences.clone(),
            analytics_version: preferences::ANALYTICS_VERSION,
            catalogue: &CATALOGUE,
            client_available: self.client_path.is_file(),
            session: self.process.status()?,
            warning: self.warning.clone(),
            updated_to: self.updated_to.clone(),
            update: self.updates.view(),
            account: self.accounts.view(),
            quick_setup: QuickSetupView {
                progress: self.quick_setup.progress(),
                can_undo: quick_setup::can_undo(&self.undo_path()),
                on_battery: mako_sysmem::power::on_battery(),
                apis: preferences::GraphicsApi::offered(),
            },
            game_files: GameFilesView {
                ready: self.game_files_ready,
                present: self.game_files_present,
                progress: self.downloader.progress(),
            },
            download: self.downloader.progress(),
            installed_versions,
        })
    }

    fn needs_game_files(&self) -> bool {
        !(account::DEV_BUILD && self.preferences.checker)
    }
}

impl Launcher {
    fn undo_path(&self) -> PathBuf {
        self.config_path.with_file_name("quick-setup-undo.json")
    }

    fn options_path() -> Option<PathBuf> {
        crash::client_dir().map(|dir| dir.join("options.txt"))
    }

    fn track_crashes(&mut self) -> Result<()> {
        let Some(ended) = self.process.take_ended()? else {
            return Ok(());
        };
        let before = self.preferences.clone();
        let recovery = self.preferences.record_exit(ended.failed, ended.exit_code);
        if let Some(warning) = recovery.warning() {
            self.warning = Some(warning);
        }
        if self.preferences != before
            && let Err(error) = preferences::save(&self.config_path, &self.preferences)
        {
            eprintln!("Cannot save the crash count: {error:#}");
        }
        Ok(())
    }
}

type CommandResult = std::result::Result<Snapshot, String>;

fn with_launcher<T>(
    state: State<'_, Mutex<Launcher>>,
    action: impl FnOnce(&mut Launcher) -> Result<T>,
) -> std::result::Result<T, String> {
    let mut launcher = state
        .lock()
        .map_err(|_| "Launcher state is unavailable.".to_string())?;
    action(&mut launcher).map_err(|error| format!("{error:#}"))
}

#[tauri::command]
fn get_state(state: State<'_, Mutex<Launcher>>, presented_update: Option<String>) -> CommandResult {
    with_launcher(state, |launcher| {
        if let Some(version) = presented_update {
            launcher.updates.acknowledge_ready(&version);
        }
        launcher.updates.confirm_start();
        launcher.snapshot()
    })
}

#[tauri::command]
fn save_preferences(
    state: State<'_, Mutex<Launcher>>,
    mut preferences: Preferences,
) -> CommandResult {
    preferences.keep_dev_only(account::DEV_BUILD);
    with_launcher(state, |launcher| {
        if launcher.updates.installing() {
            anyhow::bail!("Wait for the launcher update to finish.");
        }
        if launcher.preferences.safe_mode && !preferences.safe_mode {
            preferences.leave_safe_mode();
        }
        preferences::save(&launcher.config_path, &preferences)?;
        if launcher.preferences.update_channel != preferences.update_channel {
            launcher.updates = Arc::new(launcher.updates.for_channel_change());
        }
        launcher.preferences = preferences;
        launcher.warning = None;
        launcher.snapshot()
    })
}

#[tauri::command]
fn start_quick_setup(
    app: tauri::AppHandle,
    state: State<'_, Mutex<Launcher>>,
    mode: quick_setup::Mode,
) -> CommandResult {
    with_launcher(state, |launcher| {
        if launcher.process.status()?.running || launcher.launch_in_progress {
            anyhow::bail!("Close the game before running Quick setup.");
        }
        if !launcher.client_path.is_file() {
            anyhow::bail!("Client executable was not found.");
        }
        if launcher.preferences.quick_setup_mode != mode {
            let mut preferences = launcher.preferences.clone();
            preferences.quick_setup_mode = mode;
            preferences::save(&launcher.config_path, &preferences)?;
            launcher.preferences = preferences;
        }
        let work_dir = launcher.config_path.with_file_name("quick-setup");
        let job = quick_setup::Job {
            client: launcher.client_path.clone(),
            work_dir,
            mode,
            crash_reports: launcher.preferences.crash_reports,
            minecraft_dir: match resolve_game_files(
                &launcher.minecraft_dir,
                mako_assets::GAME_VERSION,
            ) {
                download::GameFiles::Own(dir) => Some(dir),
                _ => None,
            },
            exit_note_dir: crash::client_dir().map(|dir| dir.join("telemetry")),
        };
        let handle = app.clone();
        launcher.quick_setup.start(job, move |report, machine| {
            finish_quick_setup(&handle, report, machine)
        })?;
        launcher.snapshot()
    })
}

fn finish_quick_setup(
    app: &tauri::AppHandle,
    report: &quick_setup::Report,
    machine: &quick_setup::Machine,
) -> bool {
    let state = app.state::<Mutex<Launcher>>();
    let Ok(mut launcher) = state.lock() else {
        return false;
    };
    let share = launcher.preferences.analytics_allowed();
    let applied = report.choice.is_some_and(|choice| {
        let mut preferences = launcher.preferences.clone();
        let undo_path = launcher.undo_path();
        let result = quick_setup::apply(
            choice,
            &mut preferences,
            Launcher::options_path().as_deref(),
            &undo_path,
        )
        .and_then(|()| preferences::save(&launcher.config_path, &preferences));
        match result {
            Ok(()) => {
                launcher.preferences = preferences;
                true
            }
            Err(error) => {
                launcher.warning = Some(format!(
                    "Quick setup could not apply the settings. {error:#}"
                ));
                false
            }
        }
    });
    drop(launcher);
    if share {
        let body = quick_setup::report_body(report, machine);
        std::thread::spawn(move || {
            if !quick_setup::send_report(&body) {
                eprintln!("Quick setup result was not sent.");
            }
        });
    }
    applied
}

#[tauri::command]
fn cancel_quick_setup(state: State<'_, Mutex<Launcher>>) -> CommandResult {
    with_launcher(state, |launcher| {
        launcher.quick_setup.cancel();
        launcher.snapshot()
    })
}

#[tauri::command]
fn undo_quick_setup(state: State<'_, Mutex<Launcher>>) -> CommandResult {
    with_launcher(state, |launcher| {
        if launcher.quick_setup.running() {
            anyhow::bail!("Wait for Quick setup to finish.");
        }
        let mut preferences = launcher.preferences.clone();
        quick_setup::undo(
            &mut preferences,
            Launcher::options_path().as_deref(),
            &launcher.undo_path(),
        )?;
        preferences::save(&launcher.config_path, &preferences)?;
        launcher.preferences = preferences;
        launcher.quick_setup.forget();
        launcher.snapshot()
    })
}

fn client_running(app: &tauri::AppHandle) -> bool {
    app.state::<Mutex<Launcher>>()
        .lock()
        .ok()
        .and_then(|mut launcher| launcher.process.status().ok())
        .is_some_and(|session| session.running)
}

#[tauri::command]
async fn launch_client(app: tauri::AppHandle, state: State<'_, Mutex<Launcher>>) -> CommandResult {
    start_client(app, state, process::Start::Multiplayer).await
}

#[tauri::command]
async fn join_server(
    app: tauri::AppHandle,
    state: State<'_, Mutex<Launcher>>,
    address: String,
) -> CommandResult {
    if !servers::valid_address(&address) {
        return Err("That server address is not valid.".into());
    }
    start_client(app, state, process::Start::Join(address)).await
}

#[tauri::command]
fn saved_servers() -> Vec<servers::Saved> {
    servers::load(servers::game_config_dir().as_deref())
}

fn change_servers(
    state: State<'_, Mutex<Launcher>>,
    change: impl FnOnce(&std::path::Path) -> Result<()>,
) -> std::result::Result<Vec<servers::Saved>, String> {
    with_launcher(state, |launcher| {
        if launcher.launch_in_progress || launcher.process.status()?.running {
            anyhow::bail!("Close the game first, or change servers in its Multiplayer screen.");
        }
        if launcher.import_in_progress {
            anyhow::bail!("Wait for the settings import to finish.");
        }
        let dir = servers::game_config_dir().context("The game settings folder was not found.")?;
        change(&dir)?;
        Ok(servers::load(Some(&dir)))
    })
}

#[tauri::command]
fn add_server(
    state: State<'_, Mutex<Launcher>>,
    name: String,
    address: String,
) -> std::result::Result<Vec<servers::Saved>, String> {
    change_servers(state, |dir| servers::add(dir, &name, &address))
}

#[tauri::command]
fn edit_server(
    state: State<'_, Mutex<Launcher>>,
    index: usize,
    current: String,
    name: String,
    address: String,
) -> std::result::Result<Vec<servers::Saved>, String> {
    change_servers(state, |dir| {
        servers::edit(dir, index, &current, &name, &address)
    })
}

#[tauri::command]
fn remove_server(
    state: State<'_, Mutex<Launcher>>,
    index: usize,
    current: String,
) -> std::result::Result<Vec<servers::Saved>, String> {
    change_servers(state, |dir| servers::remove(dir, index, &current))
}

#[tauri::command]
async fn version_art(app: tauri::AppHandle, line: String) -> Option<String> {
    let cache = app.path().app_cache_dir().ok()?.join("version-art");
    tauri::async_runtime::spawn_blocking(move || version_art::load(&line, &cache))
        .await
        .ok()
        .flatten()
}

#[tauri::command]
async fn mod_catalog(
    game_version: String,
) -> std::result::Result<mako_peakstone::mods::Catalog, String> {
    tauri::async_runtime::spawn_blocking(move || peakstone::catalog(&game_version))
        .await
        .map_err(|_| "Could not load the mods.".to_string())?
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
async fn install_mod(id: String, game_version: String) -> std::result::Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || peakstone::install(&id, &game_version))
        .await
        .map_err(|_| "Could not install the mod.".to_string())?
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
fn add_own_mod(request: tauri::ipc::Request<'_>) -> std::result::Result<String, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Send the mod file as bytes.".to_string());
    };
    let game_version = request
        .headers()
        .get("Mako-Game-Version")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| "No game version was given.".to_string())?;
    peakstone::add_local(bytes.clone(), game_version).map_err(|error| format!("{error:#}"))
}

#[tauri::command]
fn remove_mod(id: String, local: bool, game_version: String) -> std::result::Result<(), String> {
    peakstone::remove(&id, local, &game_version).map_err(|error| format!("{error:#}"))
}

#[tauri::command]
async fn mod_icon(id: String, local: bool, game_version: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || peakstone::icon(&id, local, &game_version))
        .await
        .ok()
        .flatten()
}

fn pack_places(state: State<'_, Mutex<Launcher>>) -> std::result::Result<PathBuf, String> {
    with_launcher(state, |launcher| Ok(launcher.minecraft_dir.clone()))
}

/// The launcher's pack record sits beside its own Minecraft folder; packs go where the game will read them.
fn resolve_pack_places(own_dir: &std::path::Path) -> packs::Places {
    let game_dir = match resolve_game_files(own_dir, mako_assets::GAME_VERSION) {
        download::GameFiles::Existing => mako_assets::MinecraftDir::locate()
            .map(|dir| dir.root().to_path_buf())
            .unwrap_or_else(|_| own_dir.to_path_buf()),
        download::GameFiles::Own(dir) => dir,
        download::GameFiles::Missing => own_dir.to_path_buf(),
    };
    packs::Places {
        manifest: own_dir.with_file_name("modrinth-packs.json"),
        pack_dir: mako_assets::MinecraftDir::at(game_dir).resource_pack_dir(),
    }
}

#[tauri::command]
async fn pack_search(
    state: State<'_, Mutex<Launcher>>,
    query: String,
    sort: String,
    offset: u32,
) -> std::result::Result<packs::Page, String> {
    let own_dir = pack_places(state)?;
    tauri::async_runtime::spawn_blocking(move || {
        let places = resolve_pack_places(&own_dir);
        let http = packs::Http::new().map_err(|error| format!("{error:#}"))?;
        Ok(packs::search(&http, &places, &query, &sort, offset))
    })
    .await
    .map_err(|_| "Could not load the packs.".to_string())?
}

#[tauri::command]
async fn install_pack(
    state: State<'_, Mutex<Launcher>>,
    id: String,
    title: String,
    license: String,
) -> std::result::Result<String, String> {
    let own_dir = pack_places(state)?;
    tauri::async_runtime::spawn_blocking(move || {
        let places = resolve_pack_places(&own_dir);
        packs::install(&packs::Http::new()?, &places, &id, &title, &license)
    })
    .await
    .map_err(|_| "Could not install the pack.".to_string())?
    .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
async fn remove_pack(
    state: State<'_, Mutex<Launcher>>,
    id: String,
) -> std::result::Result<(), String> {
    let own_dir = pack_places(state)?;
    tauri::async_runtime::spawn_blocking(move || packs::remove(&resolve_pack_places(&own_dir), &id))
        .await
        .map_err(|_| "Could not remove the pack.".to_string())?
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
async fn pack_icon(url: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || packs::icon(&packs::Http::new().ok()?, &url))
        .await
        .ok()
        .flatten()
}

#[tauri::command]
async fn ping_server(address: String) -> std::result::Result<servers::Reach, String> {
    tauri::async_runtime::spawn_blocking(move || servers::ping(&address))
        .await
        .map_err(|_| "Could not reach the server.".to_string())?
        .map_err(|error| format!("{error:#}"))
}

async fn start_client(
    app: tauri::AppHandle,
    state: State<'_, Mutex<Launcher>>,
    start: process::Start,
) -> CommandResult {
    let accounts = with_launcher(state.clone(), |launcher| {
        if launcher.updates.installing() {
            anyhow::bail!("Wait for the launcher update to finish.");
        }
        if launcher.launch_in_progress || launcher.process.status()?.running {
            anyhow::bail!("The client is already starting or running.");
        }
        if launcher.import_in_progress {
            anyhow::bail!("Wait for the settings import to finish.");
        }
        if launcher.quick_setup.running() {
            anyhow::bail!("Wait for Quick setup to finish.");
        }
        if launcher.downloader.running() {
            anyhow::bail!("Wait for the Minecraft files to finish downloading.");
        }
        launcher.launch_in_progress = true;
        Ok((
            launcher.accounts.clone(),
            launcher.minecraft_dir.clone(),
            launcher.preferences.game_version.clone(),
        ))
    })?;
    let (accounts, own_dir, version_id) = accounts;
    let pressed = std::time::Instant::now();
    let checked_version = version_id.clone();
    let (session, files) = tauri::async_runtime::spawn_blocking(move || {
        let begun = std::time::Instant::now();
        let session = accounts.launch_session();
        let signed = begun.elapsed();
        let files = resolve_game_files(&own_dir, &checked_version);
        eprintln!(
            "launch: sign-in check {:.1} ms, game files {:.1} ms",
            signed.as_secs_f64() * 1000.0,
            (begun.elapsed() - signed).as_secs_f64() * 1000.0
        );
        (session, files)
    })
    .await
    .map_err(|_| "Could not check the sign-in.".to_string())?;
    let snapshot = with_launcher(state, |launcher| {
        launcher.launch_in_progress = false;
        let session = session.map_err(anyhow::Error::msg)?;
        let minecraft_dir = match files {
            download::GameFiles::Own(dir) => Some(dir),
            download::GameFiles::Existing => None,
            download::GameFiles::Missing if !launcher.needs_game_files() => None,
            download::GameFiles::Missing => anyhow::bail!(
                "The Minecraft {version_id} files are missing. Press Play again to download them."
            ),
        };
        let start = match (start, launcher.preferences.start_server.clone()) {
            (process::Start::Multiplayer, Some(address)) => process::Start::Join(address),
            (start, _) => start,
        };
        let args = process::arguments(&launcher.preferences, session.as_ref(), start)?;
        let provider: Arc<dyn link::Provider> = Arc::new(launcher.accounts.clone());
        launcher.process.launch(
            &launcher.client_path,
            &launcher.log_path,
            &args,
            session.as_ref(),
            minecraft_dir.as_deref(),
            provider,
        )?;
        eprintln!(
            "launch: client started {:.1} ms after Play",
            pressed.elapsed().as_secs_f64() * 1000.0
        );
        launcher.snapshot()
    })?;
    if !snapshot.preferences.keep_open {
        let watched = app.clone();
        process::close_until_exit(Arc::new(window::MainWindow(app)), move || {
            client_running(&watched)
        });
    }
    Ok(snapshot)
}

fn resolve_game_files(own_dir: &std::path::Path, version_id: &str) -> download::GameFiles {
    let existing = mako_assets::MinecraftDir::locate().ok();
    download::resolve_version(existing.as_ref(), own_dir, version_id)
}

#[tauri::command]
async fn ensure_game_files(state: State<'_, Mutex<Launcher>>) -> CommandResult {
    let (own_dir, version_id) = with_launcher(state.clone(), |launcher| {
        Ok((
            launcher.minecraft_dir.clone(),
            launcher.preferences.game_version.clone(),
        ))
    })?;
    let files = {
        let own_dir = own_dir.clone();
        let version_id = version_id.clone();
        tauri::async_runtime::spawn_blocking(move || resolve_game_files(&own_dir, &version_id))
            .await
            .map_err(|_| "Could not check the Minecraft files.".to_string())?
    };
    with_launcher(state, |launcher| {
        let missing = files == download::GameFiles::Missing && launcher.needs_game_files();
        launcher.game_files_ready = !missing;
        if missing && !launcher.downloader.running() {
            launcher.downloader.start(own_dir, version_id)?;
        }
        launcher.snapshot()
    })
}

#[tauri::command]
fn cancel_download(state: State<'_, Mutex<Launcher>>) -> CommandResult {
    with_launcher(state, |launcher| {
        launcher.downloader.cancel();
        launcher.snapshot()
    })
}

#[tauri::command]
fn sign_in(
    app: tauri::AppHandle,
    state: State<'_, Mutex<Launcher>>,
    via_link: Option<bool>,
) -> CommandResult {
    with_launcher(state, |launcher| {
        account_change_allowed(launcher)?;
        launcher
            .accounts
            .sign_in(via_link.unwrap_or(false), move || bring_to_front(&app))
            .map_err(anyhow::Error::msg)?;
        launcher.snapshot()
    })
}

fn account_change_allowed(launcher: &mut Launcher) -> Result<()> {
    if launcher.launch_in_progress || launcher.process.status()?.running {
        anyhow::bail!("Close the game first, or change the account in its Accounts screen.");
    }
    Ok(())
}

fn bring_to_front(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

#[tauri::command]
fn cancel_sign_in(state: State<'_, Mutex<Launcher>>) -> CommandResult {
    with_launcher(state, |launcher| {
        launcher.accounts.cancel_sign_in();
        launcher.snapshot()
    })
}

#[tauri::command]
fn sign_out(state: State<'_, Mutex<Launcher>>) -> CommandResult {
    with_launcher(state, |launcher| {
        account_change_allowed(launcher)?;
        launcher.accounts.sign_out().map_err(anyhow::Error::msg)?;
        launcher.snapshot()
    })
}

#[tauri::command]
fn switch_account(state: State<'_, Mutex<Launcher>>, uuid: String) -> CommandResult {
    with_launcher(state, |launcher| {
        account_change_allowed(launcher)?;
        launcher
            .accounts
            .switch_account(&uuid)
            .map_err(anyhow::Error::msg)?;
        launcher.snapshot()
    })
}

#[tauri::command]
fn remove_account(state: State<'_, Mutex<Launcher>>, uuid: String) -> CommandResult {
    with_launcher(state, |launcher| {
        account_change_allowed(launcher)?;
        launcher
            .accounts
            .remove_account(&uuid)
            .map_err(anyhow::Error::msg)?;
        launcher.snapshot()
    })
}

#[tauri::command]
fn recheck_beta(state: State<'_, Mutex<Launcher>>) -> CommandResult {
    with_launcher(state, |launcher| {
        launcher.accounts.recheck_beta();
        launcher.snapshot()
    })
}

#[tauri::command]
fn stop_client(state: State<'_, Mutex<Launcher>>) -> CommandResult {
    with_launcher(state, |launcher| {
        launcher.process.stop()?;
        launcher.snapshot()
    })
}

#[tauri::command]
fn read_client_log(state: State<'_, Mutex<Launcher>>) -> std::result::Result<String, String> {
    with_launcher(state, |launcher| {
        use std::io::{Read, Seek, SeekFrom};
        let mut file =
            std::fs::File::open(&launcher.log_path).context("No client log is available yet.")?;
        let length = file.metadata()?.len();
        file.seek(SeekFrom::Start(length.saturating_sub(16384)))?;
        let mut bytes = Vec::new();
        file.take(16384).read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    })
}

#[derive(Serialize)]
struct CrashView {
    name: String,
    text: String,
    sharing: bool,
}

fn crash_report_path(launcher: &Launcher) -> Result<PathBuf> {
    launcher
        .process
        .crash_report()
        .map(PathBuf::from)
        .context("There is no crash report.")
}

#[tauri::command]
fn read_crash_report(state: State<'_, Mutex<Launcher>>) -> std::result::Result<CrashView, String> {
    with_launcher(state, |launcher| {
        let path = crash_report_path(launcher)?;
        Ok(CrashView {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            text: crash::read_report(&path).context("Could not read the crash report.")?,
            sharing: launcher.preferences.crash_reports && !account::DEV_BUILD,
        })
    })
}

#[tauri::command]
fn open_crash_report(state: State<'_, Mutex<Launcher>>) -> std::result::Result<(), String> {
    with_launcher(state, |launcher| {
        let path = crash_report_path(launcher)?;
        crash::open_report(&path).context("Could not open the crash report.")
    })
}

const IMPORT_STOPPED: &str = "The settings import stopped unexpectedly.";

fn import_player(launcher: &Launcher) -> Result<mako_import::Player> {
    if let Some((uuid, name)) = launcher.accounts.active_player() {
        return Ok(mako_import::Player {
            uuid: Some(uuid),
            name,
        });
    }
    if account::DEV_BUILD {
        return Ok(mako_import::Player {
            uuid: None,
            name: launcher.preferences.player_name.clone(),
        });
    }
    anyhow::bail!("Sign in first, so the import knows which player to set up.")
}

fn begin_import(launcher: &mut Launcher) -> Result<bool> {
    if launcher.import_in_progress {
        anyhow::bail!("Another settings import is still running.");
    }
    let running = launcher.launch_in_progress || launcher.process.status()?.running;
    launcher.import_in_progress = !running;
    Ok(running)
}

fn end_import(state: &State<'_, Mutex<Launcher>>) {
    if let Ok(mut launcher) = state.lock() {
        launcher.import_in_progress = false;
    }
}

async fn run_import<T: Send + 'static>(
    work: impl FnOnce() -> std::result::Result<T, String> + Send + 'static,
) -> std::result::Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| IMPORT_STOPPED.to_string())
        .and_then(|result| result)
}

#[tauri::command]
async fn import_detect() -> std::result::Result<Vec<import::Source>, String> {
    run_import(|| Ok(import::detect())).await
}

#[tauri::command]
async fn import_preview(
    state: State<'_, Mutex<Launcher>>,
    source: String,
) -> std::result::Result<mako_import::ImportPlan, String> {
    let player = with_launcher(state, |launcher| import_player(launcher))?;
    run_import(move || import::preview(&source, &player)).await
}

#[tauri::command]
async fn import_apply(
    state: State<'_, Mutex<Launcher>>,
    source: String,
    selected_ids: Vec<String>,
) -> std::result::Result<mako_import::Applied, String> {
    let (player, running) = with_launcher(state.clone(), |launcher| {
        let player = import_player(launcher)?;
        Ok((player, begin_import(launcher)?))
    })?;
    let result = run_import(move || import::apply(&source, &selected_ids, &player, running)).await;
    end_import(&state);
    result
}

#[tauri::command]
async fn import_undo(
    state: State<'_, Mutex<Launcher>>,
    backup_id: String,
) -> std::result::Result<mako_import::Backup, String> {
    let running = with_launcher(state.clone(), begin_import)?;
    let result = run_import(move || import::undo(&backup_id, running)).await;
    end_import(&state);
    result
}

#[tauri::command]
async fn import_hint() -> std::result::Result<mako_import::HintState, String> {
    run_import(|| Ok(import::hint())).await
}

#[tauri::command]
async fn import_hint_mark(state: mako_import::HintState) -> std::result::Result<(), String> {
    run_import(move || import::mark_hint(state)).await
}

fn start_update_check(app: &tauri::AppHandle, launcher: &Launcher, manual: bool) -> bool {
    let updates = launcher.updates.clone();
    if !updates.begin_check() {
        return false;
    }
    let channel = launcher.preferences.update_channel;
    let auto_update = launcher.preferences.auto_update;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tauri_update::run_check(&app, &updates, channel, auto_update, manual).await;
    });
    true
}

#[tauri::command]
fn check_for_updates(app: tauri::AppHandle, state: State<'_, Mutex<Launcher>>) -> CommandResult {
    with_launcher(state, |launcher| {
        start_update_check(&app, launcher, true);
        launcher.snapshot()
    })
}

fn install_staged(app: &tauri::AppHandle, launcher: &mut Launcher) -> Result<()> {
    let running = launcher.launch_in_progress
        || launcher.import_in_progress
        || launcher.quick_setup.running()
        || launcher.downloader.running()
        || launcher.process.status()?.running;
    let updates = launcher.updates.clone();
    let staged = updates.begin_install(running).map_err(anyhow::Error::msg)?;
    let marker = launcher.config_path.with_file_name(update::INSTALL_MARKER);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(update::INSTALL_HANDOFF_DELAY).await;
        let installed = tauri::async_runtime::spawn_blocking(move || {
            let launcher = std::env::current_exe().map_err(|error| error.to_string())?;
            staged.install(&marker, &launcher)
        })
        .await;
        match installed {
            Ok(Ok(update::Installed::Restart)) => app.restart(),
            Ok(Ok(update::Installed::HandedOff)) => app.exit(0),
            Ok(Err(message)) => updates.fail(message),
            Err(_) => updates.fail("Could not start the update installer.".into()),
        }
    });
    Ok(())
}

#[tauri::command]
fn install_update(app: tauri::AppHandle, state: State<'_, Mutex<Launcher>>) -> CommandResult {
    with_launcher(state, |launcher| {
        install_staged(&app, launcher)?;
        launcher.snapshot()
    })
}

#[tauri::command]
fn download_version(state: State<'_, Mutex<Launcher>>, version_id: String) -> CommandResult {
    with_launcher(state, |launcher| {
        if versions::find(&version_id).is_none() {
            anyhow::bail!("Unknown Minecraft version.");
        }
        let root = mako_assets::MinecraftDir::default_root()
            .context("Could not find the Minecraft folder.")?;
        launcher.downloader.start(root, version_id)?;
        launcher.snapshot()
    })
}

fn update_settings(app: &tauri::App) -> Option<update::Settings> {
    if account::DEV_BUILD {
        return None;
    }
    let allow_insecure = app
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|config| config.get("dangerousInsecureTransportProtocol"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    match update::Settings::parse(
        option_env!("MAKO_UPDATE_ENDPOINT"),
        option_env!("MAKO_UPDATE_PUBKEY"),
        allow_insecure,
    ) {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("Updates are off: {error}");
            None
        }
    }
}

fn spawn_update_scheduler(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last_check: Option<Instant> = None;
        let mut last_updates = Weak::new();
        let mut ready_since = None;
        loop {
            {
                let state = app.state::<Mutex<Launcher>>();
                let Ok(mut launcher) = state.lock() else {
                    break;
                };
                let active_updates = Arc::downgrade(&launcher.updates);
                if !Weak::ptr_eq(&last_updates, &active_updates) {
                    last_check = None;
                    ready_since = None;
                    last_updates = active_updates;
                }
                let auto = launcher.preferences.auto_update;
                let notice_shown = launcher.updates.ready_notice_shown();
                let game_busy = launcher.launch_in_progress
                    || launcher.import_in_progress
                    || launcher.quick_setup.running()
                    || launcher.downloader.running()
                    || (auto
                        && notice_shown
                        && launcher.process.status().map_or(true, |s| s.running));
                let now = Instant::now();
                if update::auto_install_due(auto, notice_shown, game_busy, now, &mut ready_since) {
                    last_check = Some(now);
                    if let Err(error) = install_staged(&app, &mut launcher) {
                        eprintln!("Automatic update failed: {error:#}");
                    }
                }
                if update::check_due(
                    auto,
                    last_check.map(|at| now.duration_since(at)),
                    launcher.updates.failed(),
                ) && start_update_check(&app, &launcher, false)
                {
                    last_check = Some(now);
                }
            }
            tokio::time::sleep(update::SCHEDULER_TICK).await;
        }
    });
}

fn main() -> Result<()> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let Some(helper) = delta::Helper::from_args(&args) {
        if let Err(error) = helper.run() {
            eprintln!("The delta update helper failed: {error}");
        }
        return Ok(());
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            window::show_main_window(app);
        }))
        .setup(|app| {
            let config_path = app.path().app_config_dir()?.join("preferences.json");
            let log_directory = app.path().app_log_dir()?;
            std::fs::create_dir_all(&log_directory)?;
            let (preferences, warning) = if config_path.exists() {
                match preferences::load(&config_path) {
                    Ok(preferences) => (preferences, None),
                    Err(_) => {
                        let kept = std::fs::copy(&config_path, config_path.with_extension("bak")).is_ok();
                        let detail = if kept { " A copy was kept as preferences.bak." } else { "" };
                        (Preferences::default(), Some(format!("Saved preferences could not be loaded. Defaults are in use; saving settings will replace the old file.{detail}")))
                    }
                }
            } else {
                (Preferences::default(), None)
            };
            let client_path = match std::env::var_os("MAKO_CLIENT_PATH") {
                Some(path) => std::path::absolute(PathBuf::from(path))?,
                None => {
                    let file_name = format!("mako-client{}", std::env::consts::EXE_SUFFIX);
                    let beside = std::env::current_exe()?.with_file_name(&file_name);
                    let bundled = app.path().resource_dir().map(|dir| dir.join(&file_name));
                    let base = match bundled {
                        Ok(bundled) if !beside.is_file() && bundled.is_file() => bundled,
                        _ => beside,
                    };
                    client_binary::choose(base, client_binary::cpu_supports_v3())
                }
            };
            let minecraft_dir = config_path.with_file_name("minecraft");
            import::set_launcher_minecraft_dir(minecraft_dir.clone());
            let settings = update_settings(app);
            let current_version = app.package_info().version.to_string();
            let updated_to = update::take_install_confirmation(
                &config_path.with_file_name(update::INSTALL_MARKER),
                &current_version,
            );
            let kind = tauri_update::install_kind(tauri::utils::platform::bundle_type());
            let can_self_update =
                update::can_self_update(kind, std::env::var_os("APPIMAGE").is_some());
            let delta_dir =
                update::delta_install_dir(kind, can_self_update, &std::env::current_exe()?);
            if let Some(dir) = &delta_dir {
                match delta::resume(dir, &current_version) {
                    Ok(delta::Resumed::Busy) => std::process::exit(0),
                    Ok(delta::Resumed::RollBack) => {
                        let launcher = std::env::current_exe()?;
                        match delta::hand_off(dir, &launcher, delta::HelperMode::RollBack) {
                            Ok(()) => std::process::exit(0),
                            Err(error) => {
                                eprintln!("Could not start the delta rollback helper: {error}");
                                match delta::roll_back(dir) {
                                    Ok(files) => eprintln!("Undid an unfinished delta update ({} files).", files.len()),
                                    Err(error) => eprintln!("Could not undo the delta update: {error}"),
                                }
                                app.handle().restart();
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(error) => eprintln!("Could not check the last delta update: {error}"),
                }
            }
            let updates = Arc::new(
                Updates::new(settings, can_self_update, current_version)
                    .with_delta_dir(delta_dir),
            );
            let update_events = app.handle().clone();
            updates.set_emitter(Box::new(move |view| {
                let _ = update_events.emit("update-status", view);
            }));
            let updates_enabled = updates.enabled();
            let accounts = Arc::new(Accounts::new(
                account::client_id(
                    option_env!("MAKO_MSA_CLIENT_ID"),
                    std::env::var("MAKO_MSA_CLIENT_ID").ok().as_deref(),
                ),
                account::DEV_BUILD,
                mako_auth::Endpoints::default(),
                keychain::TokenStore::new(Box::new(keychain::SystemKeychain)),
                app.path().app_cache_dir().ok().map(|dir| dir.join("skins")),
                config_path.with_file_name("accounts.json").into(),
                config_path.with_file_name("entitlements.json").into(),
            ));
            app.manage(Mutex::new(Launcher {
                preferences,
                config_path,
                client_path,
                log_path: log_directory.join("client.log"),
                warning,
                updated_to,
                process: ClientProcess::with_crash_dir(crash::reports_dir())
                    .with_exit_notes(crash::client_dir().map(|dir| dir.join("telemetry"))),
                launch_in_progress: false,
                import_in_progress: false,
                updates,
                accounts: accounts.clone(),
                quick_setup: Arc::default(),
                downloader: Arc::default(),
                minecraft_dir,
                game_files_ready: false,
                game_files_present: false,
                game_files_for: String::new(),
            }));
            if updates_enabled {
                spawn_update_scheduler(app.handle().clone());
            }
            accounts.restore();
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Focused(true))
                && let Some(state) = window.try_state::<Mutex<Launcher>>()
                && let Ok(launcher) = state.lock()
            {
                let accounts = launcher.accounts.clone();
                drop(launcher);
                std::thread::spawn(move || accounts.warm_session());
            }
        })
        .invoke_handler(tauri::generate_handler![get_state, save_preferences, launch_client, join_server, saved_servers, add_server, edit_server, remove_server, ping_server, version_art, mod_catalog, install_mod, add_own_mod, remove_mod, mod_icon, pack_search, install_pack, remove_pack, pack_icon, sign_in, cancel_sign_in, sign_out, switch_account, remove_account, recheck_beta, stop_client, read_client_log, read_crash_report, open_crash_report, check_for_updates, install_update, ensure_game_files, download_version, cancel_download, import_detect, import_preview, import_apply, import_undo, import_hint, import_hint_mark, start_quick_setup, cancel_quick_setup, undo_quick_setup])
        .build(tauri::generate_context!())
        .context("Could not start Mako launcher.")?
        .run(|app, event| {
            // The window is closed while the game runs (`process::close_until_exit`); stay alive for the game's
            // account requests and to open the window again when it exits. A real quit (`exit(code)`) still ends.
            if let tauri::RunEvent::ExitRequested { code: None, api, .. } = event
                && client_running(app)
            {
                api.prevent_exit();
            }
        });
    Ok(())
}
