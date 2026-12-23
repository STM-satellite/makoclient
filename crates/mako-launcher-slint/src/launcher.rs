//! The launcher's own state: preferences, the client process and the accounts.
//!
//! Same rules as `Launcher` in `crates/mako-launcher` (the Tauri build), without Tauri types and without the parts
//! that later steps of the plan add (imports, Quick setup, the game files download). Every method here
//! blocks; the pages call them from worker threads and send the result to the event loop.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, Result, bail};
use mako_launcher_core::account::{self, Accounts};
use mako_launcher_core::preferences::{self, Preferences};
use mako_launcher_core::process::{self, ClientProcess, Session};
use mako_launcher_core::quick_setup::QuickSetup;
use mako_launcher_core::update::{self, Channel, Updates};
use mako_launcher_core::{client_binary, crash, download, import, keychain, link, versions};

mod setup;
pub use setup::{QuickSetupView, start_quick_setup};

/// The folder name under the per-user config, cache and log folders. The Tauri launcher uses the same one, so
/// players who update keep their preferences and accounts.
const IDENTIFIER: &str = if cfg!(feature = "dev") {
    "eu.makomc.launcher.dev"
} else {
    "eu.makomc.launcher"
};

/// What the Play page needs to know, copied out of the state so the lock is not held while the UI draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub preferences: Preferences,
    pub client_available: bool,
    pub session: Session,
    pub warning: Option<String>,
    pub account: account::View,
    pub files: Files,
}

/// The Minecraft files, as the Tauri launcher's `GameFilesView` has them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Files {
    /// The last check found the files, or none are needed.
    pub ready: bool,
    pub progress: download::Progress,
}

pub struct Launcher {
    preferences: Preferences,
    config_path: PathBuf,
    client_path: PathBuf,
    log_path: PathBuf,
    warning: Option<String>,
    process: ClientProcess,
    launch_in_progress: bool,
    accounts: Arc<Accounts>,
    minecraft_dir: PathBuf,
    import_in_progress: bool,
    quick_setup: Arc<QuickSetup>,
    downloader: Arc<download::VersionInstaller>,
    game_files_ready: bool,
    setup_cache: Option<setup::SetupCache>,
    updates: Arc<Updates>,
    updated_to: Option<String>,
}

/// The state shared by the event loop, the worker threads and the window watcher.
pub type Handle = Arc<Mutex<Launcher>>;

/// Per-user folders, as the Tauri launcher resolves them (`app_config_dir`, `app_log_dir`, `app_cache_dir`).
pub struct Folders {
    pub config: PathBuf,
    pub logs: PathBuf,
    pub cache: Option<PathBuf>,
}

impl Folders {
    pub fn for_user() -> Result<Self> {
        let config = dirs::config_dir()
            .context("The per-user config folder is not known.")?
            .join(IDENTIFIER);
        let logs = if cfg!(target_os = "macos") {
            dirs::home_dir()
                .context("The home folder is not known.")?
                .join("Library/Logs")
                .join(IDENTIFIER)
        } else {
            dirs::data_local_dir()
                .context("The per-user data folder is not known.")?
                .join(IDENTIFIER)
                .join("logs")
        };
        Ok(Self {
            config,
            logs,
            cache: dirs::cache_dir().map(|dir| dir.join(IDENTIFIER)),
        })
    }
}

pub fn lock(handle: &Handle) -> Result<MutexGuard<'_, Launcher>> {
    handle
        .lock()
        .map_err(|_| anyhow::anyhow!("Launcher state is unavailable."))
}

impl Launcher {
    /// Opens the real launcher state: loads the preferences, finds the client beside the launcher and restores the
    /// signed-in accounts from the system keychain.
    pub fn open(boot: crate::updates::Boot) -> Result<Self> {
        let folders = Folders::for_user()?;
        let accounts = Arc::new(Accounts::new(
            account::client_id(
                option_env!("MAKO_MSA_CLIENT_ID"),
                std::env::var("MAKO_MSA_CLIENT_ID").ok().as_deref(),
            ),
            account::DEV_BUILD,
            mako_auth::Endpoints::default(),
            keychain::TokenStore::new(Box::new(keychain::SystemKeychain)),
            folders.cache.as_ref().map(|dir| dir.join("skins")),
            Some(folders.config.join("accounts.json")),
            Some(folders.config.join("entitlements.json")),
        ));
        import::set_launcher_minecraft_dir(folders.config.join("minecraft"));
        let mut launcher = Self::with_parts(&folders, client_path()?, accounts.clone())?;
        launcher.updates = boot.updates;
        launcher.updated_to = boot.updated_to;
        accounts.restore();
        Ok(launcher)
    }

    /// The state the pop-out Theme Studio needs: the preferences, to save the chosen theme. No accounts are
    /// restored and no updates are checked, so it opens fast and never touches the keychain.
    pub fn for_studio() -> Result<Self> {
        let folders = Folders::for_user()?;
        let accounts = Arc::new(Accounts::new(
            None,
            account::DEV_BUILD,
            mako_auth::Endpoints::default(),
            keychain::TokenStore::new(Box::new(keychain::SystemKeychain)),
            None,
            None,
            None,
        ));
        Self::with_parts(&folders, client_path()?, accounts)
    }

    pub fn with_parts(
        folders: &Folders,
        client_path: PathBuf,
        accounts: Arc<Accounts>,
    ) -> Result<Self> {
        std::fs::create_dir_all(&folders.logs).context("Could not create the log folder.")?;
        let config_path = folders.config.join("preferences.json");
        let (preferences, warning) = load_preferences(&config_path);
        Ok(Self {
            preferences,
            minecraft_dir: folders.config.join("minecraft"),
            log_path: folders.logs.join("client.log"),
            config_path,
            client_path,
            warning,
            process: ClientProcess::with_crash_dir(crash::reports_dir())
                .with_exit_notes(crash::client_dir().map(|dir| dir.join("telemetry"))),
            launch_in_progress: false,
            accounts,
            import_in_progress: false,
            quick_setup: Arc::new(QuickSetup::default()),
            downloader: Arc::default(),
            game_files_ready: false,
            setup_cache: None,
            // `open` replaces this with the real updater; without it the launcher never checks for updates.
            updates: Arc::new(Updates::new(None, false, crate::VERSION.to_owned())),
            updated_to: None,
        })
    }

    pub fn snapshot(&mut self) -> Result<Snapshot> {
        self.track_crashes()?;
        Ok(Snapshot {
            preferences: self.preferences.clone(),
            client_available: self.client_path.is_file(),
            session: self.process.status()?,
            warning: self.warning.clone(),
            account: self.accounts.view(),
            files: Files {
                ready: self.game_files_ready,
                progress: self.downloader.progress(),
            },
        })
    }

    pub fn running(&mut self) -> bool {
        self.process.status().is_ok_and(|session| session.running)
    }

    /// True while a start is being prepared or the game runs: the saved server list must not change then.
    pub fn busy(&mut self) -> bool {
        self.launch_in_progress || self.running()
    }

    pub fn log_path(&self) -> PathBuf {
        self.log_path.clone()
    }

    /// Counts a finished session and reacts to crashes in a row (`Preferences::record_session`).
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

    /// Saves a changed preference set the way the Tauri `save_preferences` command does.
    fn save(&mut self, mut preferences: Preferences) -> Result<()> {
        preferences.keep_dev_only(account::DEV_BUILD);
        if self.preferences.safe_mode && !preferences.safe_mode {
            preferences.leave_safe_mode();
        }
        preferences::save(&self.config_path, &preferences)?;
        if self.preferences.update_channel != preferences.update_channel {
            // The old channel's check can no longer change anything (`for_channel_change` fences it).
            self.updates = Arc::new(self.updates.for_channel_change());
        }
        self.preferences = preferences;
        self.warning = None;
        Ok(())
    }

    /// Takes a theme choice another process saved in `preferences.json` (the pop-out Theme Studio), so the next
    /// save here keeps it instead of writing the old one back. Nothing is written.
    pub fn adopt_look(&mut self, theme: Option<String>, match_game: bool) {
        self.preferences.launcher_theme = theme;
        self.preferences.match_game_theme = match_game;
    }

    /// Applies one edit to the preferences and saves the result. Nothing is written when nothing changed.
    pub fn change_preferences(
        &mut self,
        edit: impl FnOnce(&mut Preferences),
    ) -> Result<Preferences> {
        let mut next = self.preferences.clone();
        edit(&mut next);
        if next != self.preferences {
            self.save(next)?;
        }
        Ok(self.preferences.clone())
    }

    pub fn select_version(&mut self, id: &str) -> Result<()> {
        if versions::playable(id).is_none() {
            bail!("Choose an available Minecraft version.");
        }
        let mut next = self.preferences.clone();
        next.game_version = id.to_owned();
        self.save(next)
    }

    pub fn leave_safe_mode(&mut self) -> Result<()> {
        let mut next = self.preferences.clone();
        next.safe_mode = false;
        self.save(next)
    }

    pub fn stop(&mut self) -> Result<()> {
        self.process.stop().map(drop)
    }

    pub fn recheck_beta(&self) {
        self.accounts.recheck_beta();
    }

    /// The accounts, for an action that changes them (sign in, switch, remove). Refused while the game starts or
    /// runs, as `account_change_allowed` does in the Tauri launcher: the running game holds its own session.
    pub fn accounts_for_change(&mut self) -> Result<Arc<Accounts>> {
        if self.launch_in_progress || self.process.status()?.running {
            bail!("Close the game first, or change the account in its Accounts screen.");
        }
        Ok(self.accounts.clone())
    }

    pub fn accounts(&self) -> Arc<Accounts> {
        self.accounts.clone()
    }

    pub fn updates(&self) -> Arc<Updates> {
        self.updates.clone()
    }

    /// The update channel and "Automatic updates" setting the update checks use.
    pub fn update_prefs(&self) -> (Channel, bool) {
        (
            self.preferences.update_channel,
            self.preferences.auto_update,
        )
    }

    /// True while the game starts or runs, or Quick setup, an import or a game-file download is working: an
    /// update must not install then.
    pub fn game_busy(&mut self) -> bool {
        self.launch_in_progress
            || self.import_in_progress
            || self.quick_setup.running()
            || self.downloader.running()
            || self
                .process
                .status()
                .map_or(true, |session| session.running)
    }

    /// Takes the staged update for the installer. The busy check and the state change happen under one lock hold,
    /// so a Play click cannot slip in between (`begin_start` refuses while an install runs).
    pub fn begin_update_install(&mut self) -> Result<(update::Staged, PathBuf), String> {
        let busy = self.game_busy();
        let staged = self.updates.begin_install(busy)?;
        Ok((staged, self.install_marker()))
    }

    pub fn session(&mut self) -> Result<Session> {
        self.process.status()
    }

    /// The version the launcher just updated to, once.
    pub fn take_updated_to(&mut self) -> Option<String> {
        self.updated_to.take()
    }

    /// Where the updater records an install it starts (`update::take_install_confirmation` reads it).
    pub fn install_marker(&self) -> PathBuf {
        self.config_path.with_file_name(update::INSTALL_MARKER)
    }

    /// The crash report file of the last session and whether it is sent to us (consent, never in a dev build).
    pub fn crash_report(&self) -> Result<(PathBuf, bool)> {
        let path = self
            .process
            .crash_report()
            .map(Path::to_path_buf)
            .context("There is no crash report.")?;
        Ok((path, self.preferences.crash_reports && !account::DEV_BUILD))
    }

    /// The part of a start that must run under the lock before the slow checks: refuses a second start and returns
    /// what the checks need.
    fn begin_start(&mut self) -> Result<(Arc<Accounts>, PathBuf, String)> {
        if self.updates.installing() {
            bail!("Wait for the launcher update to finish.");
        }
        if self.launch_in_progress || self.process.status()?.running {
            bail!("The client is already starting or running.");
        }
        if self.import_in_progress {
            bail!("Wait for the settings import to finish.");
        }
        if self.quick_setup.running() {
            bail!("Wait for Quick setup to finish.");
        }
        if self.downloader.running() {
            bail!("Wait for the Minecraft files to finish downloading.");
        }
        self.launch_in_progress = true;
        Ok((
            self.accounts.clone(),
            self.minecraft_dir.clone(),
            self.preferences.game_version.clone(),
        ))
    }

    fn needs_game_files(&self) -> bool {
        !(account::DEV_BUILD && self.preferences.checker)
    }
}

/// Checks the files of the selected version and starts the download when they are missing, as the Tauri
/// `ensure_game_files` command does. True when the game can start now. Blocks while it reads the disk.
pub fn ensure_game_files(handle: &Handle) -> Result<bool> {
    let (own_dir, version_id) = {
        let launcher = lock(handle)?;
        (
            launcher.minecraft_dir.clone(),
            launcher.preferences.game_version.clone(),
        )
    };
    let files = resolve_game_files(&own_dir, &version_id);
    let mut launcher = lock(handle)?;
    let missing = files == download::GameFiles::Missing && launcher.needs_game_files();
    launcher.game_files_ready = !missing;
    if missing && !launcher.downloader.running() {
        launcher.downloader.start(own_dir, version_id)?;
    }
    Ok(!missing)
}

/// Asks the running download to stop. It ends within a chunk or two.
pub fn cancel_download(handle: &Handle) -> Result<()> {
    lock(handle)?.downloader.cancel();
    Ok(())
}

/// Starts the client. The slow checks (the sign-in session and the game files) run without the lock.
/// Returns the new snapshot and whether the launcher window should close while the game runs.
pub fn start(handle: &Handle, start: process::Start) -> Result<(Snapshot, bool)> {
    let (accounts, own_dir, version_id) = lock(handle)?.begin_start()?;
    let checked_version = version_id.clone();
    let (session, files) = {
        let session = accounts.launch_session();
        let files = resolve_game_files(&own_dir, &checked_version);
        (session, files)
    };
    let mut launcher = lock(handle)?;
    launcher.launch_in_progress = false;
    let session = session.map_err(anyhow::Error::msg)?;
    let minecraft_dir = match files {
        download::GameFiles::Own(dir) => Some(dir),
        download::GameFiles::Existing => None,
        download::GameFiles::Missing if !launcher.needs_game_files() => None,
        download::GameFiles::Missing => bail!(
            "The Minecraft {version_id} files are missing. Press Play again to download them."
        ),
    };
    let start = match (start, launcher.preferences.start_server.clone()) {
        (process::Start::Multiplayer, Some(address)) => process::Start::Join(address),
        (start, _) => start,
    };
    let args = process::arguments(&launcher.preferences, session.as_ref(), start)?;
    let provider: Arc<dyn link::Provider> = Arc::new(launcher.accounts.clone());
    let Launcher {
        process,
        client_path,
        log_path,
        ..
    } = &mut *launcher;
    process.launch(
        client_path,
        log_path,
        &args,
        session.as_ref(),
        minecraft_dir.as_deref(),
        provider,
    )?;
    let snapshot = launcher.snapshot()?;
    let close = !snapshot.preferences.keep_open;
    Ok((snapshot, close))
}

pub fn resolve_game_files(own_dir: &Path, version_id: &str) -> download::GameFiles {
    let existing = mako_assets::MinecraftDir::locate().ok();
    download::resolve_version(existing.as_ref(), own_dir, version_id)
}

fn client_path() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("MAKO_CLIENT_PATH") {
        return Ok(std::path::absolute(PathBuf::from(path))?);
    }
    let file_name = format!("mako-client{}", std::env::consts::EXE_SUFFIX);
    let beside = std::env::current_exe()?.with_file_name(file_name);
    Ok(client_binary::choose(
        beside,
        client_binary::cpu_supports_v3(),
    ))
}

fn load_preferences(path: &Path) -> (Preferences, Option<String>) {
    if !path.exists() {
        return (Preferences::default(), None);
    }
    match preferences::load(path) {
        Ok(preferences) => (preferences, None),
        Err(_) => {
            let kept = std::fs::copy(path, path.with_extension("bak")).is_ok();
            let detail = if kept {
                " A copy was kept as preferences.bak."
            } else {
                ""
            };
            (
                Preferences::default(),
                Some(format!(
                    "Saved preferences could not be loaded. Defaults are in use; saving settings will replace the old file.{detail}"
                )),
            )
        }
    }
}

/// What the Mods and Packs pages read (they run their own requests, outside the lock).
impl Launcher {
    pub fn game_version(&self) -> String {
        self.preferences.game_version.clone()
    }

    pub fn minecraft_dir(&self) -> PathBuf {
        self.minecraft_dir.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoItems;

    impl keychain::Items for NoItems {
        fn get(&self, _: &str) -> Result<Option<Vec<u8>>, String> {
            Ok(None)
        }
        fn set(&self, _: &str, _: &[u8]) -> Result<(), String> {
            Ok(())
        }
        fn delete(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    fn launcher(dir: &Path, client: PathBuf) -> Result<Launcher> {
        let accounts = Arc::new(Accounts::new(
            None,
            false,
            mako_auth::Endpoints::default(),
            keychain::TokenStore::new(Box::new(NoItems)),
            None,
            None,
            None,
        ));
        Launcher::with_parts(
            &Folders {
                config: dir.join("config"),
                logs: dir.join("logs"),
                cache: None,
            },
            client,
            accounts,
        )
    }

    #[test]
    fn a_missing_client_is_reported_and_start_fails_cleanly() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let handle: Handle = Arc::new(Mutex::new(launcher(dir.path(), dir.path().join("none"))?));
        assert!(!lock(&handle)?.snapshot()?.client_available);
        assert!(start(&handle, process::Start::Multiplayer).is_err());
        // The failed start released the guard, so the next try is not refused as "already starting".
        let again = start(&handle, process::Start::Multiplayer);
        let message = again.err().map(|error| format!("{error:#}"));
        assert!(
            message.is_some_and(|text| !text.contains("already starting")),
            "a failed start must not stay marked as in progress"
        );
        Ok(())
    }

    #[test]
    fn accounts_change_only_while_no_game_starts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut launcher = launcher(dir.path(), dir.path().join("none"))?;
        assert!(launcher.accounts_for_change().is_ok());
        launcher.launch_in_progress = true;
        let refused = launcher
            .accounts_for_change()
            .err()
            .map(|error| format!("{error:#}"));
        assert!(refused.is_some_and(|text| text.contains("Close the game first")));
        Ok(())
    }

    #[test]
    fn a_selected_version_is_saved_and_unavailable_ones_are_refused() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut launcher = launcher(dir.path(), dir.path().join("none"))?;
        assert!(launcher.select_version("26.3").is_err());
        launcher.select_version(versions::DEFAULT)?;
        let saved = preferences::load(&dir.path().join("config/preferences.json"))?;
        assert_eq!(saved.game_version, versions::DEFAULT);
        Ok(())
    }

    #[test]
    fn a_changed_preference_is_saved_and_an_invalid_one_is_refused() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut launcher = launcher(dir.path(), dir.path().join("none"))?;
        let path = dir.path().join("config/preferences.json");
        let saved = launcher.change_preferences(|next| next.vertical_sync = false)?;
        assert!(!saved.vertical_sync);
        assert!(!preferences::load(&path)?.vertical_sync);
        assert!(
            launcher
                .change_preferences(|next| next.player_name = "no".into())
                .is_err()
        );
        assert_eq!(launcher.preferences.player_name, "MakoDev");
        assert!(!preferences::load(&path)?.vertical_sync);
        Ok(())
    }

    #[test]
    fn leaving_safe_mode_saves_and_clears_the_crash_count() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut launcher = launcher(dir.path(), dir.path().join("none"))?;
        launcher.preferences.safe_mode = true;
        launcher.preferences.failed_sessions = 1;
        launcher.warning = Some("safe".into());
        launcher.leave_safe_mode()?;
        assert!(!launcher.preferences.safe_mode);
        assert_eq!(launcher.preferences.failed_sessions, 0);
        assert_eq!(launcher.warning, None);
        let saved = preferences::load(&dir.path().join("config/preferences.json"))?;
        assert!(!saved.safe_mode);
        Ok(())
    }

    #[test]
    fn broken_preferences_fall_back_to_defaults_with_a_warning() -> Result<()> {
        let dir = tempfile::tempdir()?;
        std::fs::create_dir_all(dir.path().join("config"))?;
        std::fs::write(dir.path().join("config/preferences.json"), "{nope")?;
        let launcher = launcher(dir.path(), dir.path().join("none"))?;
        assert!(
            launcher
                .warning
                .is_some_and(|text| text.contains("preferences.bak"))
        );
        assert!(dir.path().join("config/preferences.bak").is_file());
        Ok(())
    }
}
