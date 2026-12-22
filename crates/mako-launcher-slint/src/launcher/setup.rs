//! The launcher state for the settings import and Quick setup, as the Tauri `main.rs` keeps it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use mako_import::{HintState, Player};
use mako_launcher_core::quick_setup::{self, Progress};
use mako_launcher_core::{account, crash, download, preferences};

use super::{Handle, Launcher, lock, resolve_game_files};

const SETUP_CACHE_TTL: Duration = Duration::from_secs(5);

/// The slow parts of `QuickSetupView` (the game jar, the battery, the undo file), measured at most every few
/// seconds and not at all while the game runs.
pub struct SetupCache {
    at: Instant,
    kind: std::mem::Discriminant<Progress>,
    can_undo: bool,
    on_battery: bool,
    ready: bool,
}

/// What the Quick setup dialog and Settings need, copied out of the state.
#[derive(Clone, Debug)]
pub struct QuickSetupView {
    pub progress: Progress,
    pub can_undo: bool,
    pub on_battery: bool,
    /// The client exists, a player is signed in (or this is a dev build) and the game files are present.
    pub ready: bool,
    pub mode: quick_setup::Mode,
    pub offered: bool,
    pub game_running: bool,
}

impl Launcher {
    /// The player an import sets up, as `import_player` in the Tauri launcher.
    pub fn import_player(&self) -> Result<Player> {
        if let Some((uuid, name)) = self.accounts.active_player() {
            return Ok(Player {
                uuid: Some(uuid),
                name,
            });
        }
        if account::DEV_BUILD {
            return Ok(Player {
                uuid: None,
                name: self.preferences.player_name.clone(),
            });
        }
        bail!("Sign in first, so the import knows which player to set up.")
    }

    /// Marks an import as running and says whether the game runs (the import then only edits files the game
    /// does not hold).
    pub fn begin_import(&mut self) -> Result<bool> {
        if self.import_in_progress {
            bail!("Another settings import is still running.");
        }
        let running = self.launch_in_progress || self.process.status()?.running;
        self.import_in_progress = !running;
        Ok(running)
    }

    pub fn end_import(&mut self) {
        self.import_in_progress = false;
    }

    /// Saves the one-time choices (`import_hint`, `quick_setup_offered`, `quick_setup_mode`).
    pub fn set_setup_choices(
        &mut self,
        hint: Option<HintState>,
        offered: bool,
        mode: Option<quick_setup::Mode>,
    ) -> Result<()> {
        let mut next = self.preferences.clone();
        if let Some(hint) = hint
            && next.import_hint != hint
            && next.import_hint != HintState::Imported
            && hint != HintState::Open
        {
            next.import_hint = hint;
        }
        next.quick_setup_offered |= offered;
        if let Some(mode) = mode {
            next.quick_setup_mode = mode;
        }
        if next != self.preferences {
            preferences::save(&self.config_path, &next)?;
            self.preferences = next;
        }
        Ok(())
    }

    pub fn import_hint(&self) -> HintState {
        self.preferences.import_hint
    }

    fn undo_path(&self) -> PathBuf {
        self.config_path.with_file_name("quick-setup-undo.json")
    }

    fn options_path() -> Option<PathBuf> {
        crash::client_dir().map(|dir| dir.join("options.txt"))
    }

    pub fn quick_setup_view(&mut self) -> QuickSetupView {
        let progress = self.quick_setup.progress();
        let game_running =
            self.launch_in_progress || self.process.status().is_ok_and(|session| session.running);
        let kind = std::mem::discriminant(&progress);
        let stale = match &self.setup_cache {
            None => true,
            Some(cache) => {
                !game_running && (cache.kind != kind || cache.at.elapsed() > SETUP_CACHE_TTL)
            }
        };
        if stale {
            self.setup_cache = Some(self.measure_setup(kind));
        }
        let cache = self.setup_cache.as_ref();
        QuickSetupView {
            progress,
            can_undo: cache.is_some_and(|cache| cache.can_undo),
            on_battery: cache.is_some_and(|cache| cache.on_battery),
            ready: cache.is_some_and(|cache| cache.ready),
            mode: self.preferences.quick_setup_mode,
            offered: self.preferences.quick_setup_offered,
            game_running,
        }
    }

    fn measure_setup(&self, kind: std::mem::Discriminant<Progress>) -> SetupCache {
        let present = !matches!(
            resolve_game_files(&self.minecraft_dir, &self.preferences.game_version),
            download::GameFiles::Missing
        );
        let signed_in = self.accounts.active_player().is_some() || account::DEV_BUILD;
        SetupCache {
            at: Instant::now(),
            kind,
            can_undo: quick_setup::can_undo(&self.undo_path()),
            on_battery: mako_sysmem::power::on_battery(),
            ready: self.client_path.is_file() && signed_in && present,
        }
    }

    pub fn cancel_quick_setup(&self) {
        self.quick_setup.cancel();
    }

    pub fn undo_quick_setup(&mut self) -> Result<()> {
        if self.quick_setup.running() {
            bail!("Wait for Quick setup to finish.");
        }
        let mut next = self.preferences.clone();
        quick_setup::undo(
            &mut next,
            Self::options_path().as_deref(),
            &self.undo_path(),
        )?;
        preferences::save(&self.config_path, &next)?;
        self.preferences = next;
        self.quick_setup.forget();
        Ok(())
    }

    fn quick_setup_job(&mut self, mode: quick_setup::Mode) -> Result<quick_setup::Job> {
        if self.process.status()?.running || self.launch_in_progress {
            bail!("Close the game before running Quick setup.");
        }
        if !self.client_path.is_file() {
            bail!("Client executable was not found.");
        }
        if self.preferences.quick_setup_mode != mode {
            let mut next = self.preferences.clone();
            next.quick_setup_mode = mode;
            preferences::save(&self.config_path, &next)?;
            self.preferences = next;
        }
        Ok(quick_setup::Job {
            client: self.client_path.clone(),
            work_dir: self.config_path.with_file_name("quick-setup"),
            mode,
            crash_reports: self.preferences.crash_reports,
            minecraft_dir: match resolve_game_files(&self.minecraft_dir, mako_assets::GAME_VERSION)
            {
                download::GameFiles::Own(dir) => Some(dir),
                _ => None,
            },
            exit_note_dir: crash::client_dir().map(|dir| dir.join("telemetry")),
        })
    }
}

/// Starts Quick setup. The measuring runs on its own thread; when it is done the best choice is applied.
pub fn start_quick_setup(handle: &Handle, mode: quick_setup::Mode) -> Result<()> {
    let (job, quick) = {
        let mut launcher = lock(handle)?;
        (
            launcher.quick_setup_job(mode)?,
            launcher.quick_setup.clone(),
        )
    };
    let finished = handle.clone();
    quick.start(job, move |report, machine| {
        finish_quick_setup(&finished, report, machine)
    })
}

fn finish_quick_setup(
    handle: &Handle,
    report: &quick_setup::Report,
    machine: &quick_setup::Machine,
) -> bool {
    let Ok(mut launcher) = lock(handle) else {
        return false;
    };
    let share = launcher.preferences.analytics_allowed();
    let applied = report.choice.is_some_and(|choice| {
        let mut next = launcher.preferences.clone();
        let undo_path = launcher.undo_path();
        let result = quick_setup::apply(
            choice,
            &mut next,
            Launcher::options_path().as_deref(),
            &undo_path,
        )
        .and_then(|()| preferences::save(&launcher.config_path, &next));
        match result {
            Ok(()) => {
                launcher.preferences = next;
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
