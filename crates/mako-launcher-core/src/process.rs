use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use mako_auth::GameSession;
use mako_auth::channel::LINK_ENV;
use serde::Serialize;

use crate::client_log::{self, ClientLog};
use crate::crash;
use crate::link::{self, Provider};
use crate::preferences::Preferences;
use crate::versions;

const EXIT_POLL: Duration = Duration::from_millis(500);
const CLOCK_GRACE: Duration = Duration::from_secs(2);

pub struct Link {
    pub provider: Arc<dyn Provider>,
    pub log: Box<dyn Write + Send>,
}

pub trait WindowControl: Send + Sync {
    fn close(&self);
    fn show(&self);
}

/// Closes the launcher window while the game runs and opens it again when the game exits. Closing (not hiding)
/// ends the window's web view, which held about 100 MB of RAM for the whole game (WebKitGTK on Linux, WebView2 on
/// Windows). The launcher process stays: it answers the game's account requests. The binary keeps the app alive
/// while the game runs, because closing the last window would otherwise quit it.
pub fn close_until_exit(
    window: Arc<dyn WindowControl>,
    running: impl Fn() -> bool + Send + 'static,
) {
    window.close();
    std::thread::spawn(move || {
        wait_for_exit(running, EXIT_POLL);
        window.show();
    });
}

fn wait_for_exit(mut running: impl FnMut() -> bool, tick: Duration) {
    while running() {
        std::thread::sleep(tick);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Session {
    pub running: bool,
    pub exit_code: Option<i32>,
    pub failed: bool,
    pub crash: Option<String>,
}

/// Tells the game where the launcher program is (`mako-launcher --theme-studio`).
pub const LAUNCHER_EXE_ENV: &str = "MAKO_LAUNCHER_EXE";

/// This launcher as a program the game can start: the AppImage file when it runs from one (the mounted copy
/// goes away with this process), else this program.
fn launcher_exe() -> Option<std::path::PathBuf> {
    std::env::var_os("APPIMAGE")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(|| std::env::current_exe().ok())
}

#[derive(Default)]
pub struct ClientProcess {
    child: Option<Child>,
    session: Session,
    started: Option<SystemTime>,
    crash_dir: Option<PathBuf>,
    /// The client's `telemetry` folder. The launcher leaves a note there on how the process ended, so the client's
    /// next report on an unexpected exit can name the exit code and skip runs the player stopped from the launcher.
    exit_note_dir: Option<PathBuf>,
    crash_report: Option<PathBuf>,
    previous_report: Option<PathBuf>,
    ended: Option<Session>,
}

const EXIT_NOTE: &str = "last-exit";

pub(crate) fn write_exit_note(dir: &Path, how: &str) {
    if std::fs::create_dir_all(dir).is_ok() {
        let _ = std::fs::write(dir.join(EXIT_NOTE), format!("exit={how}\n"));
    }
}

/// A short, plain description of how the client ended: the exit code (Windows crash codes such as 0xC0000005 in
/// hex, the way they are looked up) or the signal that ended it.
pub(crate) fn describe_exit(status: &std::process::ExitStatus) -> String {
    if let Some(code) = status.code() {
        return if cfg!(windows) && code < 0 {
            format!("0x{:08X}", code as u32)
        } else {
            code.to_string()
        };
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return format!("signal {signal}");
        }
    }
    "unknown".to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    Multiplayer,
    Join(String),
}

pub fn arguments(
    preferences: &Preferences,
    session: Option<&GameSession>,
    start: Start,
) -> Result<Vec<String>> {
    preferences.validate()?;
    let version = versions::playable(&preferences.game_version)
        .context("Choose an available Minecraft version.")?;
    let name = session.map_or(&preferences.player_name, |session| &session.name);
    let mut args = vec![
        "--name".into(),
        name.clone(),
        "--game-version".into(),
        version.id.into(),
    ];
    if session.is_some() {
        args.push("--session-from-stdin".into());
    }
    if preferences.checker && crate::account::DEV_BUILD {
        args.push("--checker".into());
    }
    if preferences.analytics_allowed() {
        args.push("--analytics".into());
    }
    if !preferences.crash_reports {
        args.push("--no-crash-reports".into());
    }
    if preferences.daily_count {
        args.push("--daily-count".into());
    }
    if preferences.safe_mode {
        args.push("--safe-mode".into());
    }
    // Entering safe mode clears the choice; one made after that is there to get the game running.
    if let Some(api) = preferences.graphics_api {
        args.push("--prefer-backend".into());
        args.push(api.flag().into());
    }
    if !preferences.vertical_sync {
        args.push("--no-vsync".into());
    }
    match start {
        Start::Multiplayer => {}
        Start::Join(address) => {
            if !crate::servers::valid_address(&address) {
                anyhow::bail!("That server address is not valid.");
            }
            args.push("--connect".into());
            args.push(address);
        }
    }
    Ok(args)
}

impl ClientProcess {
    pub fn with_crash_dir(crash_dir: Option<PathBuf>) -> Self {
        Self {
            crash_dir,
            ..Self::default()
        }
    }

    pub fn with_exit_notes(mut self, dir: Option<PathBuf>) -> Self {
        self.exit_note_dir = dir;
        self
    }

    fn note_exit(&self, how: &str) {
        if let Some(dir) = &self.exit_note_dir {
            write_exit_note(dir, how);
        }
    }

    pub fn crash_report(&self) -> Option<&Path> {
        self.crash_report.as_deref()
    }

    fn find_crash_report(&self) -> Option<PathBuf> {
        let since = self.started?.checked_sub(CLOCK_GRACE)?;
        crash::latest_report(self.crash_dir.as_deref()?, since)
            .filter(|report| Some(report) != self.previous_report.as_ref())
    }

    pub fn status(&mut self) -> Result<Session> {
        if let Some(child) = &mut self.child
            && let Some(status) = child
                .try_wait()
                .context("Could not check the client process.")?
        {
            self.crash_report = self.find_crash_report();
            self.note_exit(&describe_exit(&status));
            self.session = Session {
                running: false,
                exit_code: status.code(),
                failed: !status.success(),
                crash: self
                    .crash_report
                    .as_deref()
                    .and_then(Path::file_name)
                    .map(|name| name.to_string_lossy().into_owned()),
            };
            self.child = None;
            self.ended = Some(self.session.clone());
        }
        Ok(self.session.clone())
    }

    pub fn take_ended(&mut self) -> Result<Option<Session>> {
        self.status()?;
        Ok(self.ended.take())
    }

    fn start(
        &mut self,
        command: &mut Command,
        session: Option<&GameSession>,
        link: Option<Link>,
    ) -> Result<Session> {
        if self.status()?.running {
            bail!("The client is already running.");
        }
        let link = link.filter(|_| session.is_some());
        command.stdin(if session.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        if link.is_some() {
            command.stdout(Stdio::piped()).env(LINK_ENV, "1");
        }
        self.crash_report = None;
        self.ended = None;
        self.previous_report = self
            .crash_dir
            .as_deref()
            .and_then(|dir| crash::latest_report(dir, SystemTime::UNIX_EPOCH));
        self.started = Some(SystemTime::now());
        let mut child = command.spawn().context("Could not start the client.")?;
        if let Some(session) = session {
            let sent = child
                .stdin
                .take()
                .context("The client has no input pipe.")
                .and_then(|mut stdin| {
                    session
                        .write_to(&mut stdin)
                        .context("Could not pass the sign-in to the client.")?;
                    Ok(stdin)
                });
            match (sent, link) {
                (Err(error), _) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    self.note_exit("stopped");
                    return Err(error);
                }
                (Ok(stdin), Some(link)) => match child.stdout.take() {
                    Some(stdout) => {
                        std::thread::spawn(move || {
                            link::serve_client(
                                BufReader::new(stdout),
                                stdin,
                                &*link.provider,
                                link.log,
                            )
                        });
                    }
                    None => drop(stdin),
                },
                (Ok(stdin), None) => drop(stdin),
            }
        }
        self.child = Some(child);
        self.session = Session {
            running: true,
            ..Session::default()
        };
        Ok(self.session.clone())
    }

    pub fn launch(
        &mut self,
        executable: &Path,
        log: &Path,
        args: &[String],
        session: Option<&GameSession>,
        minecraft_dir: Option<&Path>,
        provider: Arc<dyn Provider>,
    ) -> Result<Session> {
        if self.status()?.running {
            bail!("The client is already running.");
        }
        if !executable.is_file() {
            bail!("Client executable was not found. Build mako-client beside the launcher first.");
        }
        let sink = ClientLog::create(log, client_log::LIMIT)
            .context("Could not create the client log.")?;
        let (reader, writer) = std::io::pipe().context("Could not create the client log.")?;
        let link = Link {
            provider,
            log: Box::new(writer.try_clone()?),
        };
        let mut command = Command::new(executable);
        command
            .args(args)
            .stdout(writer.try_clone()?)
            .stderr(writer);
        #[cfg(target_os = "linux")]
        crate::appimage_env::clean(&mut command);
        if let Some(dir) = minecraft_dir {
            command.env("MAKO_MINECRAFT_DIR", dir);
        }
        // The game's "Edit theme" starts the launcher's Theme Studio window with this program.
        if let Some(launcher) = launcher_exe() {
            command.env(LAUNCHER_EXE_ENV, launcher);
        }
        std::thread::spawn(move || client_log::pump(reader, sink));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        self.start(&mut command, session, Some(link))
    }

    pub fn stop(&mut self) -> Result<Session> {
        self.status()?;
        if let Some(child) = &mut self.child {
            child.kill().context("Could not stop the client.")?;
            child
                .wait()
                .context("Could not collect the client exit status.")?;
            self.child = None;
            self.note_exit("stopped");
        }
        self.crash_report = None;
        self.session = Session::default();
        Ok(self.session.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::time::{Duration, Instant};

    use super::*;

    fn fixture(mode: &str) -> Result<Command> {
        let mut command = Command::new(std::env::current_exe()?);
        command
            .args(["--ignored", "--exact", "process::tests::child_fixture"])
            .env("MAKO_FIXTURE_MODE", mode)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Ok(command)
    }

    #[test]
    #[ignore = "child process fixture, invoked by lifecycle tests"]
    fn child_fixture() {
        match std::env::var("MAKO_FIXTURE_MODE").as_deref() {
            Ok("sleep") => std::thread::sleep(Duration::from_secs(30)),
            Ok("failure") => std::process::exit(23),
            Ok("crash") => {
                let dir = std::env::var_os("MAKO_FIXTURE_CRASH_DIR").map(PathBuf::from);
                if let Some(dir) = dir {
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::fs::write(dir.join("crash-fixture-client.txt"), "report");
                }
                std::process::exit(101);
            }
            Ok("session") => {
                let expected = std::env::var("MAKO_FIXTURE_NAME").unwrap_or_default();
                let mut bytes = Vec::new();
                let matches = std::io::stdin().lock().read_to_end(&mut bytes).is_ok()
                    && GameSession::read_from(&mut bytes.as_slice()).is_ok_and(|session| {
                        session.name == expected && session.access_token.expose() == "SECRET-VALUE"
                    });
                std::process::exit(if matches { 0 } else { 24 });
            }
            Ok("link") => {
                use mako_auth::channel::{Reply, Request, write_ready};
                let mut input = std::io::stdin().lock();
                let passed = (|| -> Option<()> {
                    std::env::var_os(LINK_ENV)?;
                    let mut out = std::io::stdout().lock();
                    write_ready(&mut out).ok()?;
                    let first = GameSession::read_from(&mut input).ok()?;
                    Request::Accounts { id: 1 }.write_to(&mut out).ok()?;
                    let Reply::Accounts { id: 1, accounts } =
                        Reply::read_from(&mut input).ok()??
                    else {
                        return None;
                    };
                    let other = accounts.iter().find(|account| !account.active)?;
                    Request::Switch {
                        id: 2,
                        uuid: other.uuid.clone(),
                    }
                    .write_to(&mut out)
                    .ok()?;
                    let Reply::Session { id: 2, session } = Reply::read_from(&mut input).ok()??
                    else {
                        return None;
                    };
                    (first.name == "Notch"
                        && session.name == "jeb_"
                        && session.access_token.expose() == "OTHER-SECRET")
                        .then_some(())
                })();
                std::process::exit(if passed.is_some() { 0 } else { 25 });
            }
            _ => {}
        }
    }

    #[test]
    fn prevents_duplicate_launch_and_can_stop_and_restart() -> Result<()> {
        let mut client = ClientProcess::default();
        assert!(client.start(&mut fixture("sleep")?, None, None)?.running);
        assert!(client.start(&mut fixture("sleep")?, None, None).is_err());
        assert!(!client.stop()?.running);
        assert!(!client.status()?.running);
        assert!(client.start(&mut fixture("sleep")?, None, None)?.running);
        client.stop()?;
        Ok(())
    }

    #[test]
    fn collects_success_and_failure_exits() -> Result<()> {
        for (mode, code) in [("success", 0), ("failure", 23)] {
            let mut client = ClientProcess::default();
            client.start(&mut fixture(mode)?, None, None)?;
            let deadline = Instant::now() + Duration::from_secs(10);
            while client.status()?.running && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            let session = client.status()?;
            assert!(!session.running);
            assert_eq!(session.exit_code, Some(code));
            assert_eq!(session.failed, code != 0);
            assert_eq!(client.take_ended()?, Some(session));
            assert_eq!(client.take_ended()?, None);
        }
        Ok(())
    }

    #[test]
    fn the_end_of_each_run_is_noted_for_the_client() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let note = || std::fs::read_to_string(dir.path().join(EXIT_NOTE)).unwrap_or_default();
        let mut client = ClientProcess::default().with_exit_notes(Some(dir.path().to_path_buf()));
        client.start(&mut fixture("failure")?, None, None)?;
        wait_for_session_end(&mut client)?;
        assert_eq!(note(), "exit=23\n");
        client.start(&mut fixture("sleep")?, None, None)?;
        client.stop()?;
        assert_eq!(note(), "exit=stopped\n");
        Ok(())
    }

    fn wait_for_session_end(client: &mut ClientProcess) -> Result<Session> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while client.status()?.running && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        client.status()
    }

    #[test]
    fn a_crash_report_written_during_the_run_is_reported() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let reports = dir.path().join("crash-reports");
        let mut client = ClientProcess::with_crash_dir(Some(reports.clone()));
        let mut command = fixture("crash")?;
        command.env("MAKO_FIXTURE_CRASH_DIR", &reports);
        client.start(&mut command, None, None)?;
        let session = wait_for_session_end(&mut client)?;
        assert!(session.failed);
        assert_eq!(session.crash.as_deref(), Some("crash-fixture-client.txt"));
        assert_eq!(
            client.crash_report(),
            Some(reports.join("crash-fixture-client.txt").as_path())
        );
        client.start(&mut fixture("success")?, None, None)?;
        assert!(client.crash_report().is_none());
        let session = wait_for_session_end(&mut client)?;
        assert!(session.crash.is_none());
        Ok(())
    }

    #[test]
    fn an_old_crash_report_is_not_shown_for_a_clean_run() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let old = dir.path().join("crash-old-client.txt");
        std::fs::write(&old, "old")?;
        std::fs::File::options()
            .write(true)
            .open(&old)?
            .set_modified(SystemTime::now() - Duration::from_secs(3600))?;
        let mut client = ClientProcess::with_crash_dir(Some(dir.path().to_path_buf()));
        client.start(&mut fixture("success")?, None, None)?;
        let session = wait_for_session_end(&mut client)?;
        assert!(!session.failed);
        assert!(session.crash.is_none());
        Ok(())
    }

    fn session() -> GameSession {
        GameSession {
            name: "Notch".into(),
            uuid: "069a79f444e94726a5befca90e38aaf5".into(),
            access_token: mako_auth::Secret::new("SECRET-VALUE".into()),
        }
    }

    #[derive(Clone, Default)]
    struct SharedLog(Arc<std::sync::Mutex<Vec<u8>>>);

    impl Write for SharedLog {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct TwoAccounts;

    impl Provider for TwoAccounts {
        fn accounts(&self) -> Vec<mako_auth::channel::AccountInfo> {
            [
                ("069a79f444e94726a5befca90e38aaf5", "Notch", true),
                ("853c80ef3c3749fdaa49938b674adae6", "jeb_", false),
            ]
            .into_iter()
            .map(|(uuid, name, active)| mako_auth::channel::AccountInfo {
                uuid: uuid.into(),
                name: name.into(),
                active,
            })
            .collect()
        }

        fn session(&self, uuid: &str) -> std::result::Result<GameSession, String> {
            (uuid == "853c80ef3c3749fdaa49938b674adae6")
                .then(|| GameSession {
                    name: "jeb_".into(),
                    uuid: uuid.into(),
                    access_token: mako_auth::Secret::new("OTHER-SECRET".into()),
                })
                .ok_or_else(|| "not listed".to_string())
        }

        fn add_account(&self, _: bool) -> std::result::Result<(), String> {
            Err("not supported".into())
        }

        fn add_progress(&self) -> std::result::Result<mako_auth::channel::AddProgress, String> {
            Err("not supported".into())
        }

        fn cancel_add(&self) {}

        fn remove_account(&self, _: &str) -> std::result::Result<(), String> {
            Err("not supported".into())
        }
    }

    #[test]
    fn a_running_client_lists_accounts_and_gets_a_new_session_over_its_pipes() -> Result<()> {
        let mut client = ClientProcess::default();
        let log = SharedLog::default();
        let link = Link {
            provider: Arc::new(TwoAccounts),
            log: Box::new(log.clone()),
        };
        client.start(&mut fixture("link")?, Some(&session()), Some(link))?;
        let ended = wait_for_session_end(&mut client)?;
        assert_eq!(ended.exit_code, Some(0));
        let log = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
        assert!(!log.contains("SECRET"), "{log}");
        assert!(!log.contains("\"request\""), "{log}");
        assert!(!log.contains("mako-account-link"), "{log}");
        Ok(())
    }

    #[test]
    fn a_legacy_client_gets_eof_after_the_initial_session() -> Result<()> {
        let mut client = ClientProcess::default();
        let mut command = fixture("session")?;
        command.env("MAKO_FIXTURE_NAME", "Notch");
        let link = Link {
            provider: Arc::new(TwoAccounts),
            log: Box::new(std::io::sink()),
        };
        client.start(&mut command, Some(&session()), Some(link))?;
        let ended = wait_for_session_end(&mut client)?;
        if ended.running {
            client.stop()?;
        }
        assert_eq!(ended.exit_code, Some(0));
        Ok(())
    }

    #[test]
    fn the_session_reaches_the_client_through_stdin_only() -> Result<()> {
        let mut client = ClientProcess::default();
        let mut command = fixture("session")?;
        command.env("MAKO_FIXTURE_NAME", "Notch");
        client.start(&mut command, Some(&session()), None)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while client.status()?.running && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(client.status()?.exit_code, Some(0));
        let args = arguments(
            &Preferences::default(),
            Some(&session()),
            Start::Multiplayer,
        )?;
        assert_eq!(
            args,
            [
                "--name",
                "Notch",
                "--game-version",
                "1.8.9",
                "--session-from-stdin",
                "--daily-count"
            ]
        );
        assert!(args.iter().all(|arg| !arg.contains("SECRET-VALUE")));
        Ok(())
    }

    #[test]
    fn waits_until_the_client_stops_running() {
        let mut checks = 0;
        wait_for_exit(
            || {
                checks += 1;
                checks < 3
            },
            Duration::from_millis(1),
        );
        assert_eq!(checks, 3);
    }

    #[test]
    fn builds_only_valid_client_arguments() -> Result<()> {
        let mut preferences = Preferences {
            checker: true,
            daily_count: false,
            ..Preferences::default()
        };
        let mut expected = vec!["--name", "MakoDev", "--game-version", "1.8.9"];
        if crate::account::DEV_BUILD {
            expected.push("--checker");
        }
        assert_eq!(arguments(&preferences, None, Start::Multiplayer)?, expected);
        let joined: Vec<String> = expected
            .iter()
            .map(|item| (*item).to_string())
            .chain(["--connect".into(), "mc.example.org:25570".into()])
            .collect();
        assert_eq!(
            arguments(
                &preferences,
                None,
                Start::Join("mc.example.org:25570".into())
            )?,
            joined
        );
        assert!(arguments(&preferences, None, Start::Join("--headless".into())).is_err());
        preferences.vertical_sync = false;
        let mut without_vsync = expected.clone();
        without_vsync.push("--no-vsync");
        assert_eq!(
            arguments(&preferences, None, Start::Multiplayer)?,
            without_vsync
        );
        preferences.vertical_sync = true;
        preferences.graphics_api = Some(crate::preferences::GraphicsApi::offered()[0]);
        let args = arguments(&preferences, None, Start::Multiplayer)?;
        let flag = args.iter().position(|arg| arg == "--prefer-backend");
        assert_eq!(
            flag.and_then(|i| args.get(i + 1)).map(String::as_str),
            Some(crate::preferences::GraphicsApi::offered()[0].flag())
        );
        preferences.game_version = "1.21.10".into();
        assert!(arguments(&preferences, None, Start::Multiplayer).is_err());
        preferences.game_version = "1.21.11".into();
        let modern = arguments(&preferences, None, Start::Multiplayer);
        if crate::account::DEV_BUILD {
            let modern = modern?;
            assert_eq!(
                modern[..4],
                ["--name", "MakoDev", "--game-version", "1.21.11"]
            );
            assert!(!modern.iter().any(|arg| arg == "--connect"));
        } else {
            assert!(modern.is_err());
        }
        preferences.game_version = "--headless".into();
        assert!(arguments(&preferences, None, Start::Multiplayer).is_err());
        Ok(())
    }

    #[test]
    fn privacy_flags_follow_the_players_choices() -> Result<()> {
        let base = ["--name", "MakoDev", "--game-version", "1.8.9"];
        let args = |analytics, crash_reports| {
            arguments(
                &Preferences {
                    analytics,
                    analytics_version: crate::preferences::ANALYTICS_VERSION,
                    crash_reports,
                    daily_count: false,
                    ..Preferences::default()
                },
                None,
                Start::Multiplayer,
            )
        };
        assert_eq!(args(None, true)?, base);
        assert_eq!(args(Some(false), true)?, base);
        let mut expected = base.to_vec();
        expected.push("--analytics");
        assert_eq!(args(Some(true), true)?, expected);
        let mut expected = base.to_vec();
        expected.push("--no-crash-reports");
        assert_eq!(args(None, false)?, expected);
        expected.insert(base.len(), "--analytics");
        assert_eq!(args(Some(true), false)?, expected);
        let stale = Preferences {
            analytics: Some(true),
            daily_count: false,
            ..Preferences::default()
        };
        assert_eq!(arguments(&stale, None, Start::Multiplayer)?, base);
        let counted = arguments(&Preferences::default(), None, Start::Multiplayer)?;
        assert_eq!(counted.last().map(String::as_str), Some("--daily-count"));
        Ok(())
    }

    #[test]
    fn safe_mode_passes_its_flag_and_only_a_graphics_api_chosen_since() -> Result<()> {
        let api = crate::preferences::GraphicsApi::offered()[0];
        let preferences = Preferences {
            graphics_api: Some(api),
            ..Preferences::default()
        };
        let normal = arguments(&preferences, None, Start::Multiplayer)?;
        assert!(normal.iter().any(|arg| arg == "--prefer-backend"));
        assert!(!normal.iter().any(|arg| arg == "--safe-mode"));
        let mut crashing = preferences;
        crashing.record_session(true);
        crashing.record_session(true);
        let safe = arguments(&crashing, None, Start::Multiplayer)?;
        assert!(safe.iter().any(|arg| arg == "--safe-mode"));
        assert!(!safe.iter().any(|arg| arg == "--prefer-backend"));
        crashing.record_session(true);
        let other = arguments(&crashing, None, Start::Multiplayer)?;
        assert!(other.iter().any(|arg| arg == "--safe-mode"));
        assert!(other.iter().any(|arg| arg == "--prefer-backend"));
        Ok(())
    }
}
