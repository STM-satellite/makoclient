use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::preferences::{GraphicsApi, Preferences};
use crate::process;

const WARMUP_SECONDS: &str = "3";
const MEASURE_SECONDS: &str = "4";
const RUN_TIMEOUT: Duration = Duration::from_secs(90);
const POLL: Duration = Duration::from_millis(100);
const MAX_RESULT_BYTES: u64 = 256 * 1024;
const MAX_OPTIONS_BYTES: u64 = 256 * 1024;
const MAX_UNDO_BYTES: u64 = 16 * 1024;
const MIN_VARIED_PERCENT: f64 = 5.0;
const FALLBACK_TARGET: u32 = 240;
const FALLBACK_REFRESH: u32 = 60;
const CANCEL_EXIT_CODE: i32 = 3;
const UNLIMITED_FPS: u32 = 260;
const TIE_FRACTION: f64 = 0.05;
const REPORT_URL: &str = "https://telemetry.makoclient.com/v1/quick-setup";

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Max,
    Balanced,
    PowerSaver,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Cap {
    Uncapped,
    Limit { fps: u32 },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Video {
    pub render_distance: u8,
    pub fancy: bool,
    pub smooth_lighting: u8,
}

const BASELINE: Video = Video {
    render_distance: 12,
    fancy: true,
    smooth_lighting: 2,
};
const RICHER: Video = Video {
    render_distance: 16,
    fancy: true,
    smooth_lighting: 2,
};
const LIGHTER: Video = Video {
    render_distance: 8,
    fancy: true,
    smooth_lighting: 1,
};
pub const MIN_RENDER_DISTANCE: u8 = 8;
pub const MIN_SMOOTH_LIGHTING: u8 = 1;
const MAX_PERFORMANCE: Video = Video {
    render_distance: MIN_RENDER_DISTANCE,
    fancy: false,
    smooth_lighting: MIN_SMOOTH_LIGHTING,
};
const LIGHTEST: Video = Video {
    render_distance: 6,
    fancy: false,
    smooth_lighting: 0,
};

impl Video {
    fn graphics(self) -> &'static str {
        if self.fancy { "fancy" } else { "fast" }
    }

    fn smooth_flag(self) -> &'static str {
        match self.smooth_lighting {
            0 => "off",
            1 => "min",
            _ => "max",
        }
    }

    fn option_lines(self) -> [(&'static str, String); 3] {
        [
            ("renderDistance", self.render_distance.to_string()),
            ("fancyGraphics", self.fancy.to_string()),
            ("ao", self.smooth_lighting.min(2).to_string()),
        ]
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Ok,
    Failed,
    Crashed,
    Timeout,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub backend: String,
    pub driver: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Measured {
    pub api: GraphicsApi,
    pub video: Video,
    pub outcome: Outcome,
    pub fps: f64,
    pub low1_fps: f64,
    pub gpu: Option<Gpu>,
}

impl Measured {
    fn ok(&self) -> bool {
        self.outcome == Outcome::Ok
    }
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Machine {
    pub cpu: String,
    pub cpu_cores: u32,
    pub ram_gb: f64,
    pub refresh_hz: Option<u32>,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub struct Choice {
    pub api: GraphicsApi,
    pub video: Video,
    pub cap: Cap,
}

impl Choice {
    fn option_lines(self) -> Vec<(&'static str, String)> {
        let mut lines = self.video.option_lines().to_vec();
        match self.cap {
            Cap::Uncapped => {
                lines.push(("maxFps", UNLIMITED_FPS.to_string()));
                lines.push(("enableVsync", "false".into()));
            }
            Cap::Limit { fps } => lines.push(("maxFps", fps.to_string())),
        }
        lines
    }
}

#[derive(Debug, PartialEq)]
enum Next {
    Run(GraphicsApi, Video),
    Done(Option<Choice>),
}

fn plan(mode: Mode, offered: &[GraphicsApi], runs: &[Measured], refresh_hz: Option<u32>) -> Next {
    match mode {
        Mode::Balanced => plan_balanced(offered, runs, balanced_target(refresh_hz)),
        Mode::Max => plan_fixed(offered, runs, MAX_PERFORMANCE, Cap::Uncapped),
        Mode::PowerSaver => plan_fixed(
            offered,
            runs,
            LIGHTEST,
            Cap::Limit {
                fps: refresh_hz.unwrap_or(FALLBACK_REFRESH),
            },
        ),
    }
}

fn fastest<'a>(runs: impl Iterator<Item = &'a Measured>) -> Option<&'a Measured> {
    let ok: Vec<&Measured> = runs.filter(|run| run.ok()).collect();
    let best = ok.iter().map(|run| run.fps).fold(0.0, f64::max);
    ok.into_iter()
        .filter(|run| run.fps >= best * (1.0 - TIE_FRACTION))
        .max_by(|a, b| {
            a.low1_fps
                .total_cmp(&b.low1_fps)
                .then(a.fps.total_cmp(&b.fps))
        })
}

fn plan_fixed(offered: &[GraphicsApi], runs: &[Measured], video: Video, cap: Cap) -> Next {
    let on_api = |api: GraphicsApi| runs.iter().find(|run| run.api == api && run.video == video);
    for &api in offered {
        if on_api(api).is_none() {
            return Next::Run(api, video);
        }
    }
    Next::Done(
        fastest(offered.iter().filter_map(|&api| on_api(api))).map(|run| Choice {
            api: run.api,
            video,
            cap,
        }),
    )
}

fn plan_balanced(offered: &[GraphicsApi], runs: &[Measured], target: u32) -> Next {
    let find = |api: GraphicsApi, video: Video| {
        runs.iter().find(|run| run.api == api && run.video == video)
    };
    for &api in offered {
        if find(api, BASELINE).is_none() {
            return Next::Run(api, BASELINE);
        }
    }
    let Some(winner) = offered
        .iter()
        .filter_map(|&api| find(api, BASELINE).filter(|run| run.ok()))
        .max_by(|a, b| a.fps.total_cmp(&b.fps))
    else {
        return Next::Done(None);
    };
    let api = winner.api;
    let holds =
        |video: Video| find(api, video).is_some_and(|run| run.ok() && run.fps >= f64::from(target));
    // Balanced aims for twice the refresh rate, so it must not leave the game at its default 120 FPS limit
    // with VSync on: it turns both off, like Max.
    let pick = |video: Video| {
        Next::Done(Some(Choice {
            api,
            video,
            cap: Cap::Uncapped,
        }))
    };
    if winner.fps >= f64::from(target) {
        if find(api, RICHER).is_none() {
            return Next::Run(api, RICHER);
        }
        return pick(if holds(RICHER) { RICHER } else { BASELINE });
    }
    if find(api, LIGHTER).is_none() {
        return Next::Run(api, LIGHTER);
    }
    if holds(LIGHTER) {
        return pick(LIGHTER);
    }
    if find(api, LIGHTEST).is_none() {
        return Next::Run(api, LIGHTEST);
    }
    let ok = |video: Video| find(api, video).is_some_and(Measured::ok);
    pick(if ok(LIGHTEST) {
        LIGHTEST
    } else if ok(LIGHTER) {
        LIGHTER
    } else {
        BASELINE
    })
}

fn balanced_target(refresh_hz: Option<u32>) -> u32 {
    refresh_hz
        .map(|hz| hz.saturating_mul(2))
        .unwrap_or(FALLBACK_TARGET)
}

fn reported_target(
    mode: Mode,
    choice: Option<Choice>,
    runs: &[Measured],
    refresh_hz: Option<u32>,
) -> u32 {
    match mode {
        Mode::Balanced => balanced_target(refresh_hz),
        Mode::PowerSaver => refresh_hz.unwrap_or(FALLBACK_REFRESH),
        Mode::Max => choice
            .and_then(|choice| {
                runs.iter()
                    .find(|run| run.api == choice.api && run.video == choice.video)
            })
            .map_or(1, |run| (run.fps.round() as u32).max(1)),
    }
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Progress {
    #[default]
    Idle,
    Running {
        done: usize,
        total: usize,
        api: GraphicsApi,
    },
    Finished(Report),
    Failed {
        message: String,
    },
    Cancelled,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub mode: Mode,
    pub runs: Vec<Measured>,
    pub choice: Option<Choice>,
    pub target_fps: u32,
    pub on_battery: bool,
    pub applied: bool,
}

pub struct Job {
    pub client: PathBuf,
    pub work_dir: PathBuf,
    pub mode: Mode,
    pub crash_reports: bool,
    pub minecraft_dir: Option<PathBuf>,
    /// The client's `telemetry` folder, so a run the launcher ends is not reported as a crash.
    pub exit_note_dir: Option<PathBuf>,
}

#[derive(Default)]
pub struct QuickSetup {
    progress: Mutex<Progress>,
    cancel: AtomicBool,
    running: AtomicBool,
}

impl QuickSetup {
    pub fn progress(&self) -> Progress {
        self.progress.lock().map_or(Progress::Idle, |p| p.clone())
    }

    pub fn running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    pub fn forget(&self) {
        if !self.running() {
            self.set(Progress::Idle);
        }
    }

    fn set(&self, progress: Progress) {
        if let Ok(mut current) = self.progress.lock() {
            *current = progress;
        }
    }

    pub fn start(
        self: &Arc<Self>,
        job: Job,
        on_done: impl FnOnce(&Report, &Machine) -> bool + Send + 'static,
    ) -> Result<()> {
        if self.running.swap(true, Ordering::AcqRel) {
            bail!("Quick setup is already running.");
        }
        self.cancel.store(false, Ordering::Release);
        let on_battery = mako_sysmem::power::on_battery();
        self.set(Progress::Running {
            done: 0,
            total: estimate(job.mode, GraphicsApi::offered().len()),
            api: GraphicsApi::offered()[0],
        });
        let this = Arc::clone(self);
        std::thread::spawn(move || {
            let progress = match this.measure(&job, on_battery) {
                Ok(Some((mut report, machine))) => {
                    report.applied = on_done(&report, &machine);
                    Progress::Finished(report)
                }
                Ok(None) => Progress::Cancelled,
                Err(error) => Progress::Failed {
                    message: format!("{error:#}"),
                },
            };
            this.set(progress);
            this.running.store(false, Ordering::Release);
        });
        Ok(())
    }

    fn measure(&self, job: &Job, on_battery: bool) -> Result<Option<(Report, Machine)>> {
        fs::create_dir_all(&job.work_dir).context("Could not create the Quick setup folder.")?;
        let offered = GraphicsApi::offered();
        let mut runs: Vec<Measured> = Vec::new();
        let mut machine = Machine::default();
        loop {
            let (api, video) = match plan(job.mode, offered, &runs, machine.refresh_hz) {
                Next::Run(api, video) => (api, video),
                Next::Done(choice) => {
                    let target_fps = reported_target(job.mode, choice, &runs, machine.refresh_hz);
                    let report = Report {
                        mode: job.mode,
                        runs,
                        choice,
                        target_fps,
                        on_battery,
                        applied: false,
                    };
                    return Ok(Some((report, machine)));
                }
            };
            let total = estimate(job.mode, offered.len()).max(runs.len() + 1);
            self.set(Progress::Running {
                done: runs.len(),
                total,
                api,
            });
            let step = format!(
                "Testing {}, step {} of {total}",
                GraphicsApi::label(api),
                runs.len() + 1
            );
            let result = job.work_dir.join(format!("run-{}.json", runs.len()));
            let _ = fs::remove_file(&result);
            let Some(outcome) = self.run_client(job, api, video, &result, &step)? else {
                return Ok(None);
            };
            let measured = read_result(&result, api, video, outcome);
            if measured.ok() && machine.cpu.is_empty() {
                machine = read_machine(&result);
            }
            runs.push(measured);
        }
    }

    fn run_client(
        &self,
        job: &Job,
        api: GraphicsApi,
        video: Video,
        result: &Path,
        step: &str,
    ) -> Result<Option<Outcome>> {
        let mut command = Command::new(&job.client);
        command
            .args(arguments(api, video, result, job.crash_reports, step))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(target_os = "linux")]
        crate::appimage_env::clean(&mut command);
        if let Some(dir) = &job.minecraft_dir {
            command.env("MAKO_MINECRAFT_DIR", dir);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let note = |how: &str| {
            if let Some(dir) = &job.exit_note_dir {
                process::write_exit_note(dir, how);
            }
        };
        let mut child = command.spawn().context("Could not start the client.")?;
        let started = Instant::now();
        loop {
            if self.cancel.load(Ordering::Acquire) {
                let _ = child.kill();
                let _ = child.wait();
                note("stopped");
                return Ok(None);
            }
            if let Some(status) = child.try_wait().context("Could not check the client.")? {
                note(&process::describe_exit(&status));
                if status.code() == Some(CANCEL_EXIT_CODE) {
                    return Ok(None);
                }
                return Ok(Some(if status.success() {
                    Outcome::Ok
                } else {
                    Outcome::Crashed
                }));
            }
            if started.elapsed() > RUN_TIMEOUT {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(Some(Outcome::Timeout));
            }
            std::thread::sleep(POLL);
        }
    }
}

fn estimate(mode: Mode, apis: usize) -> usize {
    match mode {
        Mode::Balanced => apis + 1,
        Mode::Max | Mode::PowerSaver => apis,
    }
}

fn arguments(
    api: GraphicsApi,
    video: Video,
    result: &Path,
    crash_reports: bool,
    step: &str,
) -> Vec<String> {
    let mut args: Vec<String> = [
        "--benchmark",
        "--quick-setup",
        "--step",
        step,
        "--backend",
        api.flag(),
        "--warmup",
        WARMUP_SECONDS,
        "--seconds",
        MEASURE_SECONDS,
        "--render-distance",
        &video.render_distance.to_string(),
        "--graphics",
        video.graphics(),
        "--smooth-lighting",
        video.smooth_flag(),
        "--result",
    ]
    .iter()
    .map(|arg| (*arg).to_string())
    .collect();
    args.push(result.display().to_string());
    if !crash_reports {
        args.push("--no-crash-reports".into());
    }
    args
}

fn read_json(path: &Path, limit: u64) -> Option<Value> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > limit {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn text(value: &Value, max: usize) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(max)
        .collect()
}

fn read_result(path: &Path, api: GraphicsApi, video: Video, exit: Outcome) -> Measured {
    let failed = |outcome| Measured {
        api,
        video,
        outcome,
        fps: 0.0,
        low1_fps: 0.0,
        gpu: None,
    };
    if exit != Outcome::Ok {
        return failed(exit);
    }
    let Some(report) = read_json(path, MAX_RESULT_BYTES) else {
        return failed(Outcome::Failed);
    };
    let number = |value: &Value| value.as_f64().filter(|v| v.is_finite() && *v >= 0.0);
    let fps = number(&report["result"]["fps"]);
    let low1 = number(&report["result"]["low_1_percent_fps"]);
    let varied = number(&report["screenshot_varied_percent"]);
    let (Some(fps), Some(low1)) = (fps, low1) else {
        return failed(Outcome::Failed);
    };
    if !report["error"].is_null() || fps <= 0.0 || varied.is_some_and(|v| v < MIN_VARIED_PERCENT) {
        return failed(Outcome::Failed);
    }
    let gpu = &report["gpu"];
    Measured {
        api,
        video,
        outcome: Outcome::Ok,
        fps,
        low1_fps: low1,
        gpu: Some(Gpu {
            name: text(&gpu["name"], 128),
            backend: text(&gpu["backend"], 16),
            driver: text(&gpu["driver"], 128),
        }),
    }
}

fn read_machine(path: &Path) -> Machine {
    let Some(report) = read_json(path, MAX_RESULT_BYTES) else {
        return Machine::default();
    };
    Machine {
        cpu: text(&report["cpu"], 128),
        cpu_cores: report["logical_cpus"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0),
        ram_gb: report["ram_gb"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0),
        refresh_hz: report["refresh_hz"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|hz| (1..=1000).contains(hz)),
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
struct Undo {
    graphics_api: Option<GraphicsApi>,
    options: Vec<(String, Option<String>)>,
}

fn edit_options(text: &str, lines: &[(&str, String)]) -> (String, Vec<(String, Option<String>)>) {
    let mut out: Vec<String> = Vec::new();
    let mut previous: Vec<(String, Option<String>)> = lines
        .iter()
        .map(|(key, _)| ((*key).to_string(), None))
        .collect();
    for line in text.lines() {
        let key = line.split_once(':').map(|(key, _)| key);
        match lines.iter().position(|(name, _)| Some(*name) == key) {
            Some(index) => {
                if previous[index].1.is_none() {
                    previous[index].1 = line.split_once(':').map(|(_, v)| v.to_string());
                    out.push(format!("{}:{}", lines[index].0, lines[index].1));
                }
            }
            None => out.push(line.to_string()),
        }
    }
    for (index, (key, value)) in lines.iter().enumerate() {
        if previous[index].1.is_none() {
            out.push(format!("{key}:{value}"));
        }
    }
    let mut joined = out.join("\n");
    joined.push('\n');
    (joined, previous)
}

fn restore_options(text: &str, previous: &[(String, Option<String>)]) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let key = line.split_once(':').map(|(key, _)| key);
        match previous.iter().find(|(name, _)| Some(name.as_str()) == key) {
            Some((name, Some(value))) => out.push(format!("{name}:{value}")),
            Some((_, None)) => {}
            None => out.push(line.to_string()),
        }
    }
    let mut joined = out.join("\n");
    joined.push('\n');
    joined
}

fn read_text(path: &Path, limit: u64) -> Result<String> {
    let mut bytes = Vec::new();
    match File::open(path) {
        Ok(file) => {
            file.take(limit + 1).read_to_end(&mut bytes)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error.into()),
    }
    if bytes.len() as u64 > limit {
        bail!("{} is too large.", path.display());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("quick-setup.tmp");
    fs::write(&temporary, bytes)?;
    fs::rename(temporary, path)?;
    Ok(())
}

pub fn apply(
    choice: Choice,
    preferences: &mut Preferences,
    options_path: Option<&Path>,
    undo_path: &Path,
) -> Result<()> {
    let mut undo = Undo {
        graphics_api: preferences.graphics_api,
        options: Vec::new(),
    };
    if let Some(path) = options_path {
        let (text, previous) =
            edit_options(&read_text(path, MAX_OPTIONS_BYTES)?, &choice.option_lines());
        undo.options = previous;
        write_atomic(path, text.as_bytes()).context("Could not save the video settings.")?;
    }
    write_atomic(undo_path, &serde_json::to_vec(&undo)?)
        .context("Could not save the undo data.")?;
    preferences.graphics_api = Some(choice.api);
    preferences.failed_sessions = 0;
    Ok(())
}

pub fn undo(
    preferences: &mut Preferences,
    options_path: Option<&Path>,
    undo_path: &Path,
) -> Result<()> {
    let text = read_text(undo_path, MAX_UNDO_BYTES)?;
    if text.is_empty() {
        bail!("There is nothing to undo.");
    }
    let undo: Undo = serde_json::from_str(&text).context("The undo data is damaged.")?;
    if let Some(path) = options_path
        && !undo.options.is_empty()
    {
        let restored = restore_options(&read_text(path, MAX_OPTIONS_BYTES)?, &undo.options);
        write_atomic(path, restored.as_bytes()).context("Could not restore the video settings.")?;
    }
    preferences.graphics_api = undo
        .graphics_api
        .filter(|api| GraphicsApi::offered().contains(api));
    preferences.failed_sessions = 0;
    fs::remove_file(undo_path).context("Could not remove the undo data.")?;
    Ok(())
}

pub fn can_undo(undo_path: &Path) -> bool {
    undo_path.is_file()
}

pub fn report_body(report: &Report, machine: &Machine) -> Value {
    let setting = |api: GraphicsApi, video: Video| {
        json!({
            "api": api.flag(),
            "render_distance": video.render_distance,
            "graphics": video.graphics(),
            "smooth_lighting": video.smooth_lighting,
        })
    };
    let runs: Vec<Value> = report
        .runs
        .iter()
        .map(|run| {
            let mut value = setting(run.api, run.video);
            value["gpu"] = run.gpu.as_ref().map_or(
                Value::Null,
                |gpu| json!({ "name": gpu.name, "backend": gpu.backend, "driver": gpu.driver }),
            );
            value["outcome"] = json!(run.outcome);
            value["fps"] = json!(run.fps);
            value["low1_fps"] = json!(run.low1_fps);
            value
        })
        .collect();
    json!({
        "v": 1,
        "version": env!("MAKO_RELEASE_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "cpu": machine.cpu,
        "cpu_cores": machine.cpu_cores,
        "ram_gb": machine.ram_gb,
        "refresh_hz": machine.refresh_hz,
        "on_battery": report.on_battery,
        "target_fps": report.target_fps,
        "runs": runs,
        "chosen": report.choice.map_or(Value::Null, |choice| setting(choice.api, choice.video)),
    })
}

pub fn send_report(body: &Value) -> bool {
    let Ok(client) = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    else {
        return false;
    };
    client
        .post(REPORT_URL)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body.to_string())
        .send()
        .is_ok_and(|response| response.status().is_success())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(api: GraphicsApi, video: Video, fps: f64) -> Measured {
        Measured {
            api,
            video,
            outcome: if fps > 0.0 {
                Outcome::Ok
            } else {
                Outcome::Crashed
            },
            fps,
            low1_fps: fps / 2.0,
            gpu: None,
        }
    }

    const A: GraphicsApi = GraphicsApi::Vulkan;
    const B: GraphicsApi = GraphicsApi::Gl;

    /// What Balanced picks: the video settings with no frame limit and VSync off.
    fn keep(api: GraphicsApi, video: Video) -> Next {
        Next::Done(Some(Choice {
            api,
            video,
            cap: Cap::Uncapped,
        }))
    }

    fn finish(api: GraphicsApi, cap: Cap) -> Next {
        let video = if matches!(cap, Cap::Uncapped) {
            MAX_PERFORMANCE
        } else {
            LIGHTEST
        };
        Next::Done(Some(Choice { api, video, cap }))
    }

    fn measured(api: GraphicsApi, fps: f64, low1_fps: f64) -> Measured {
        Measured {
            low1_fps,
            ..run(api, MAX_PERFORMANCE, fps)
        }
    }

    fn measured_light(api: GraphicsApi, fps: f64, low1_fps: f64) -> Measured {
        Measured {
            video: LIGHTEST,
            ..measured(api, fps, low1_fps)
        }
    }

    #[test]
    fn max_performance_never_goes_below_the_playable_floors() {
        const {
            assert!(MIN_RENDER_DISTANCE >= 8);
            assert!(MIN_SMOOTH_LIGHTING >= 1);
            assert!(MAX_PERFORMANCE.render_distance >= MIN_RENDER_DISTANCE);
            assert!(MAX_PERFORMANCE.smooth_lighting >= MIN_SMOOTH_LIGHTING);
            assert!(LIGHTEST.render_distance < MIN_RENDER_DISTANCE);
        }
        let offered = [A];
        assert_eq!(
            plan(Mode::Max, &offered, &[], Some(60)),
            Next::Run(A, MAX_PERFORMANCE)
        );
    }

    #[test]
    fn every_api_is_measured_first_and_the_fastest_wins() {
        let offered = [A, B];
        assert_eq!(
            plan(Mode::Balanced, &offered, &[], Some(120)),
            Next::Run(A, BASELINE)
        );
        let runs = vec![run(A, BASELINE, 400.0)];
        assert_eq!(
            plan(Mode::Balanced, &offered, &runs, Some(120)),
            Next::Run(B, BASELINE)
        );
        let runs = vec![run(A, BASELINE, 400.0), run(B, BASELINE, 500.0)];
        assert_eq!(
            plan(Mode::Balanced, &offered, &runs, Some(120)),
            Next::Run(B, RICHER)
        );
    }

    #[test]
    fn a_crashed_api_is_never_picked() {
        let offered = [A, B];
        let runs = vec![run(A, BASELINE, 0.0), run(B, BASELINE, 100.0)];
        assert_eq!(
            plan(Mode::Balanced, &offered, &runs, Some(120)),
            Next::Run(B, LIGHTER)
        );
        let runs = vec![run(A, BASELINE, 0.0), run(B, BASELINE, 0.0)];
        assert_eq!(
            plan(Mode::Balanced, &offered, &runs, Some(120)),
            Next::Done(None)
        );
    }

    #[test]
    fn a_fast_pc_gets_the_richer_settings_only_when_they_hold_the_target() {
        let offered = [A];
        let mut runs = vec![run(A, BASELINE, 600.0), run(A, RICHER, 300.0)];
        assert_eq!(
            plan(Mode::Balanced, &offered, &runs, Some(120)),
            keep(A, RICHER)
        );
        runs[1].fps = 200.0;
        assert_eq!(
            plan(Mode::Balanced, &offered, &runs, Some(120)),
            keep(A, BASELINE)
        );
    }

    #[test]
    fn a_slow_pc_steps_down_until_the_target_holds() {
        let offered = [A];
        let mut runs = vec![run(A, BASELINE, 100.0), run(A, LIGHTER, 250.0)];
        assert_eq!(
            plan(Mode::Balanced, &offered, &runs, Some(120)),
            keep(A, LIGHTER)
        );
        runs[1].fps = 150.0;
        assert_eq!(
            plan(Mode::Balanced, &offered, &runs, Some(120)),
            Next::Run(A, LIGHTEST)
        );
        runs.push(run(A, LIGHTEST, 180.0));
        assert_eq!(
            plan(Mode::Balanced, &offered, &runs, Some(120)),
            keep(A, LIGHTEST)
        );
        runs[2] = run(A, LIGHTEST, 0.0);
        assert_eq!(
            plan(Mode::Balanced, &offered, &runs, Some(120)),
            keep(A, LIGHTER)
        );
    }

    #[test]
    fn the_balanced_target_is_twice_the_refresh_rate() {
        assert_eq!(balanced_target(Some(144)), 288);
        assert_eq!(balanced_target(Some(60)), 120);
        assert_eq!(balanced_target(None), FALLBACK_TARGET);
    }

    #[test]
    fn max_performance_tests_the_floor_settings_on_every_api() {
        let offered = [A, B];
        assert_eq!(
            plan(Mode::Max, &offered, &[], Some(60)),
            Next::Run(A, MAX_PERFORMANCE)
        );
        let runs = vec![measured(A, 400.0, 300.0)];
        assert_eq!(
            plan(Mode::Max, &offered, &runs, Some(60)),
            Next::Run(B, MAX_PERFORMANCE)
        );
        let runs = vec![measured(A, 400.0, 300.0), measured(B, 500.0, 200.0)];
        assert_eq!(
            plan(Mode::Max, &offered, &runs, Some(60)),
            finish(B, Cap::Uncapped)
        );
    }

    #[test]
    fn max_performance_prefers_steadier_lows_when_the_fps_is_close() {
        let offered = [A, B];
        let runs = vec![measured(A, 480.0, 400.0), measured(B, 500.0, 200.0)];
        assert_eq!(
            plan(Mode::Max, &offered, &runs, None),
            finish(A, Cap::Uncapped)
        );
        let runs = vec![measured(A, 300.0, 290.0), measured(B, 500.0, 200.0)];
        assert_eq!(
            plan(Mode::Max, &offered, &runs, None),
            finish(B, Cap::Uncapped)
        );
    }

    #[test]
    fn max_performance_never_picks_a_crashed_api() {
        let offered = [A, B];
        let runs = vec![measured(A, 0.0, 0.0), measured(B, 100.0, 50.0)];
        assert_eq!(
            plan(Mode::Max, &offered, &runs, None),
            finish(B, Cap::Uncapped)
        );
        let runs = vec![measured(A, 0.0, 0.0), measured(B, 0.0, 0.0)];
        assert_eq!(plan(Mode::Max, &offered, &runs, None), Next::Done(None));
    }

    #[test]
    fn power_saver_caps_the_frame_rate_at_the_refresh_rate() {
        let offered = [A];
        let runs = vec![measured_light(A, 400.0, 300.0)];
        assert_eq!(
            plan(Mode::PowerSaver, &offered, &runs, Some(144)),
            finish(A, Cap::Limit { fps: 144 })
        );
        assert_eq!(
            plan(Mode::PowerSaver, &offered, &runs, None),
            finish(
                A,
                Cap::Limit {
                    fps: FALLBACK_REFRESH
                }
            )
        );
    }

    #[test]
    fn each_mode_writes_its_own_frame_rate_lines() {
        let line = |cap| {
            Choice {
                api: A,
                video: LIGHTEST,
                cap,
            }
            .option_lines()
        };
        let uncapped = line(Cap::Uncapped);
        assert!(uncapped.contains(&("maxFps", "260".to_string())));
        assert!(uncapped.contains(&("enableVsync", "false".to_string())));
        let limited = line(Cap::Limit { fps: 60 });
        assert!(limited.contains(&("maxFps", "60".to_string())));
        assert!(!limited.iter().any(|(key, _)| *key == "enableVsync"));
    }

    #[test]
    fn the_reported_target_follows_the_mode() {
        let runs = vec![measured(A, 412.4, 300.0)];
        let choice = Some(Choice {
            api: A,
            video: MAX_PERFORMANCE,
            cap: Cap::Uncapped,
        });
        assert_eq!(reported_target(Mode::Max, choice, &runs, Some(60)), 412);
        assert_eq!(reported_target(Mode::Max, None, &[], Some(60)), 1);
        assert_eq!(
            reported_target(Mode::Balanced, choice, &runs, Some(60)),
            120
        );
        assert_eq!(
            reported_target(Mode::PowerSaver, choice, &runs, Some(60)),
            60
        );
    }

    #[test]
    fn the_mode_is_stored_in_preferences_and_defaults_to_max() -> Result<()> {
        assert_eq!(Preferences::default().quick_setup_mode, Mode::Max);
        let preferences = Preferences {
            quick_setup_mode: Mode::PowerSaver,
            ..Preferences::default()
        };
        let text = serde_json::to_string(&preferences)?;
        assert!(text.contains("\"quick_setup_mode\":\"power_saver\""));
        let back: Preferences = serde_json::from_str(&text)?;
        assert_eq!(back.quick_setup_mode, Mode::PowerSaver);
        let old: Preferences = serde_json::from_str("{}")?;
        assert_eq!(old.quick_setup_mode, Mode::Max);
        Ok(())
    }

    #[test]
    fn options_are_changed_and_restored_without_touching_other_lines() {
        let before = "fov:70.0\nrenderDistance:4\nao:0\nkey_key.jump:57\n";
        let (after, previous) = edit_options(before, &RICHER.option_lines());
        assert_eq!(
            after,
            "fov:70.0\nrenderDistance:16\nao:2\nkey_key.jump:57\nfancyGraphics:true\n"
        );
        assert_eq!(
            previous,
            [
                ("renderDistance".into(), Some("4".into())),
                ("fancyGraphics".into(), None),
                ("ao".into(), Some("0".into())),
            ]
        );
        assert_eq!(restore_options(&after, &previous), before);
        let (fresh, previous) = edit_options("", &LIGHTEST.option_lines());
        assert_eq!(fresh, "renderDistance:6\nfancyGraphics:false\nao:0\n");
        assert_eq!(restore_options(&fresh, &previous), "\n");
    }

    #[test]
    fn apply_and_undo_round_trip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let options = dir.path().join("options.txt");
        let undo_path = dir.path().join("quick-setup-undo.json");
        fs::write(&options, "renderDistance:4\nfov:90.0\n")?;
        let mut preferences = Preferences::default();
        assert!(!can_undo(&undo_path));
        let choice = Choice {
            api: GraphicsApi::offered()[0],
            video: LIGHTER,
            cap: Cap::Limit { fps: 75 },
        };
        apply(choice, &mut preferences, Some(&options), &undo_path)?;
        assert_eq!(preferences.graphics_api, Some(choice.api));
        let written = fs::read_to_string(&options)?;
        assert!(written.contains("renderDistance:8") && written.contains("maxFps:75"));
        assert!(can_undo(&undo_path));
        undo(&mut preferences, Some(&options), &undo_path)?;
        assert_eq!(preferences.graphics_api, None);
        assert_eq!(
            fs::read_to_string(&options)?,
            "renderDistance:4\nfov:90.0\n"
        );
        assert!(!can_undo(&undo_path));
        assert!(undo(&mut preferences, Some(&options), &undo_path).is_err());
        Ok(())
    }

    #[test]
    fn results_are_read_and_blank_or_broken_runs_fail() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("run.json");
        fs::write(
            &path,
            r#"{"result":{"fps":412.5,"low_1_percent_fps":250.0},"screenshot_varied_percent":60.0,
               "gpu":{"name":"AMD Radeon","backend":"Vulkan","driver":"Mesa"},
               "cpu":"Ryzen","logical_cpus":12,"ram_gb":15.4,"refresh_hz":60}"#,
        )?;
        let ok = read_result(&path, A, BASELINE, Outcome::Ok);
        assert_eq!(ok.outcome, Outcome::Ok);
        assert_eq!(ok.fps, 412.5);
        assert_eq!(
            ok.gpu.as_ref().map(|gpu| gpu.name.as_str()),
            Some("AMD Radeon")
        );
        assert_eq!(
            read_machine(&path),
            Machine {
                cpu: "Ryzen".into(),
                cpu_cores: 12,
                ram_gb: 15.4,
                refresh_hz: Some(60),
            }
        );
        assert_eq!(
            read_result(&path, A, BASELINE, Outcome::Crashed).outcome,
            Outcome::Crashed
        );
        fs::write(
            &path,
            r#"{"result":{"fps":900.0,"low_1_percent_fps":800.0},"screenshot_varied_percent":0.5}"#,
        )?;
        assert_eq!(
            read_result(&path, A, BASELINE, Outcome::Ok).outcome,
            Outcome::Failed
        );
        fs::write(&path, r#"{"error":"cannot start the renderer"}"#)?;
        assert_eq!(
            read_result(&path, A, BASELINE, Outcome::Ok).outcome,
            Outcome::Failed
        );
        fs::remove_file(&path)?;
        assert_eq!(
            read_result(&path, A, BASELINE, Outcome::Ok).outcome,
            Outcome::Failed
        );
        Ok(())
    }

    #[test]
    fn the_report_matches_the_telemetry_schema_keys() {
        let report = Report {
            runs: vec![run(A, BASELINE, 300.0)],
            mode: Mode::Balanced,
            choice: Some(Choice {
                api: A,
                video: BASELINE,
                cap: Cap::Uncapped,
            }),
            target_fps: 240,
            on_battery: false,
            applied: true,
        };
        let body = report_body(&report, &Machine::default());
        let mut keys: Vec<&str> = body
            .as_object()
            .map_or(Vec::new(), |o| o.keys().map(String::as_str).collect());
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "arch",
                "chosen",
                "cpu",
                "cpu_cores",
                "on_battery",
                "os",
                "ram_gb",
                "refresh_hz",
                "runs",
                "target_fps",
                "v",
                "version"
            ]
        );
        assert_eq!(body["runs"][0]["api"], "vulkan");
        assert_eq!(body["runs"][0]["outcome"], "ok");
        assert_eq!(body["chosen"]["graphics"], "fancy");
    }

    #[test]
    fn benchmark_arguments_name_the_api_settings_and_result_file() {
        let args = arguments(
            A,
            LIGHTEST,
            Path::new("r.json"),
            false,
            "Testing Vulkan, step 1 of 2",
        );
        let joined = args.join(" ");
        assert!(joined.starts_with(
            "--benchmark --quick-setup --step Testing Vulkan, step 1 of 2 --backend vulkan --warmup 3 --seconds 4"
        ));
        assert!(joined.contains("--render-distance 6 --graphics fast --smooth-lighting off"));
        assert!(joined.ends_with("--result r.json --no-crash-reports"));
    }
}
