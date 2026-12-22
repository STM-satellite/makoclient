use std::fmt::Write as _;
use std::io;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::menu::config_dir;
use crate::telemetry::{anonymize, cap};

const DIR: &str = "crash-reports";
const MAX_MESSAGE: usize = 2048;
const MAX_LOCATION: usize = 512;
const MAX_GPU: usize = 384;
const MAX_BACKTRACE: usize = 48 * 1024;
const MAX_LOG: usize = 64 * 1024;
const DEVICE_LOST_EXIT: i32 = 101;

static COUNT: AtomicU32 = AtomicU32::new(0);

pub struct Report<'a> {
    pub time: &'a str,
    pub message: &'a str,
    pub location: &'a str,
    pub thread: &'a str,
    pub gpu: &'a str,
    pub backtrace: &'a str,
    pub log_tail: &'a str,
}

pub fn install() {
    install_in(config_dir().map(|dir| dir.join(DIR)));
    mako_render::gpu::set_device_lost_handler(device_lost);
}

fn install_in(dir: Option<PathBuf>) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(dir) = &dir {
            let message = info
                .payload()
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic payload".to_owned());
            capture(dir, &message, &location(info));
        }
        previous(info);
    }));
}

fn location(info: &PanicHookInfo<'_>) -> String {
    info.location()
        .map_or_else(|| "unknown".to_owned(), |location| location.to_string())
}

fn device_lost(message: &str) {
    if let Some(dir) = config_dir().map(|dir| dir.join(DIR)) {
        capture(&dir, message, "graphics device");
    }
    crate::gpu_recovery::device_lost();
    std::process::exit(DEVICE_LOST_EXIT);
}

static SOFTWARE_RENDERER: AtomicBool = AtomicBool::new(false);

pub fn note_software_renderer() {
    SOFTWARE_RENDERER.store(true, Ordering::Relaxed);
}

fn gpu_summary() -> String {
    let gpu = crate::telemetry::gpu();
    if gpu.name.is_empty() {
        return "not initialised".to_owned();
    }
    describe_gpu(&gpu, SOFTWARE_RENDERER.load(Ordering::Relaxed))
}

fn describe_gpu(gpu: &crate::telemetry::Gpu, software: bool) -> String {
    let kind = if software { ", software renderer" } else { "" };
    format!(
        "{} ({}, driver {}{kind})",
        gpu.name, gpu.backend, gpu.driver
    )
}

fn capture(dir: &Path, message: &str, location: &str) {
    let now = jiff::Zoned::now();
    let thread = std::thread::current();
    let backtrace = std::backtrace::Backtrace::force_capture().to_string();
    let message = mako_auth::redact(message);
    let location = mako_auth::redact(location);
    let report = Report {
        time: &now.strftime("%Y-%m-%d %H:%M:%S").to_string(),
        message: &message,
        location: &location,
        thread: thread.name().unwrap_or("unnamed"),
        gpu: &gpu_summary(),
        backtrace: &backtrace,
        log_tail: &crate::crash_log::snapshot(),
    };
    let stamp = now.strftime("%Y-%m-%d_%H.%M.%S");
    let name = match COUNT.fetch_add(1, Ordering::Relaxed) {
        0 => format!("crash-{stamp}-client.txt"),
        n => format!("crash-{stamp}-client-{n}.txt"),
    };
    match write(dir, &name, &report) {
        Ok(()) => eprintln!(
            "Mako Client crashed. The report is saved in {}",
            dir.join(&name).display()
        ),
        Err(error) => eprintln!("Mako Client crashed. Could not save the report: {error}"),
    }
    crate::telemetry::record_panic(&message, &location, report.thread, &backtrace);
}

pub fn render(report: &Report<'_>) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "---- Mako Client crash report ----");
    let _ = writeln!(text, "Time: {}", report.time);
    let _ = writeln!(text, "Client version: {}", env!("MAKO_RELEASE_VERSION"));
    let _ = writeln!(text, "Git commit: {}", env!("MAKO_GIT_COMMIT"));
    let _ = writeln!(
        text,
        "OS: {} ({})",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let _ = writeln!(text, "GPU: {}", cap(&anonymize(report.gpu), MAX_GPU));
    let _ = writeln!(text, "Thread: {}", cap(report.thread, 64));
    let _ = writeln!(
        text,
        "Message: {}",
        cap(&anonymize(report.message), MAX_MESSAGE)
    );
    let _ = writeln!(
        text,
        "Location: {}",
        cap(&anonymize(report.location), MAX_LOCATION)
    );
    let _ = writeln!(
        text,
        "\nBacktrace:\n{}",
        cap(&anonymize(report.backtrace), MAX_BACKTRACE)
    );
    let _ = writeln!(
        text,
        "\nLast client log lines:\n{}",
        cap(&anonymize(report.log_tail), MAX_LOG)
    );
    text
}

pub fn write(dir: &Path, name: &str, report: &Report<'_>) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(name), render(report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_names_a_software_renderer() {
        let gpu = crate::telemetry::Gpu {
            name: "llvmpipe".into(),
            backend: "Vulkan".into(),
            driver: "Mesa".into(),
        };
        assert_eq!(
            describe_gpu(&gpu, true),
            "llvmpipe (Vulkan, driver Mesa, software renderer)"
        );
        assert_eq!(describe_gpu(&gpu, false), "llvmpipe (Vulkan, driver Mesa)");
    }

    fn sample() -> Report<'static> {
        Report {
            time: "2026-11-14 10:00:00",
            message: "boom",
            location: "src/app.rs:1:1",
            thread: "main",
            gpu: "Test GPU (Vulkan, driver 1.0)",
            backtrace: "0: frame",
            log_tail: "[INFO] started",
        }
    }

    #[test]
    fn the_report_has_the_expected_fields_and_no_environment() {
        let text = render(&sample());
        for needle in [
            "Mako Client crash report",
            "Time: 2026-11-14 10:00:00",
            "Client version: ",
            "Git commit: ",
            "OS: ",
            "GPU: Test GPU (Vulkan, driver 1.0)",
            "Thread: main",
            "Message: boom",
            "Location: src/app.rs:1:1",
            "0: frame",
            "Last client log lines:\n[INFO] started",
        ] {
            assert!(text.contains(needle), "{needle}");
        }
        assert!(!text.contains("PATH="));
    }

    #[test]
    fn tokens_never_reach_the_report() {
        let report = Report {
            message: "failed access_token=MSAGAMETOKEN1&user=me",
            location: "https://login.example/?code=M.R3_BAY.CODEVALUE2",
            backtrace: "frame Authorization: Bearer BEARERVALUE3.abc",
            log_tail: "{\"refresh_token\":\"REFRESHVALUE4\"}",
            ..sample()
        };
        let text = render(&report);
        for secret in [
            "MSAGAMETOKEN1",
            "CODEVALUE2",
            "BEARERVALUE3",
            "REFRESHVALUE4",
        ] {
            assert!(!text.contains(secret), "{secret}");
        }
        assert!(text.contains("[redacted]"));
    }

    #[test]
    fn a_huge_report_is_cut_to_the_size_limit() {
        let huge = "x".repeat(10 * 1024 * 1024);
        let report = Report {
            message: &huge,
            location: &huge,
            gpu: &huge,
            backtrace: &huge,
            log_tail: &huge,
            ..sample()
        };
        let text = render(&report);
        assert!(text.len() < 128 * 1024, "{}", text.len());
        assert!(text.contains("Last client log lines:"));
    }

    #[test]
    fn the_report_is_written_into_a_new_folder() {
        let dir = tempfile::tempdir().unwrap();
        let reports = dir.path().join("crash-reports");
        write(&reports, "crash-x-client.txt", &sample()).unwrap();
        let text = std::fs::read_to_string(reports.join("crash-x-client.txt")).unwrap();
        assert!(text.contains("Message: boom"));
    }

    #[test]
    fn a_failed_write_returns_an_error_without_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("file");
        std::fs::write(&blocker, b"x").unwrap();
        assert!(write(&blocker.join("crash-reports"), "a.txt", &sample()).is_err());
    }

    #[test]
    fn a_panic_on_a_worker_thread_writes_a_report() {
        let dir = tempfile::tempdir().unwrap();
        let reports = dir.path().join("crash-reports");
        install_in(Some(reports.clone()));
        let worker = std::thread::Builder::new()
            .name("mako-test-worker".into())
            .spawn(|| {
                panic!("worker exploded");
            })
            .unwrap();
        assert!(worker.join().is_err());
        // The panic hook is global, so other tests that panic on purpose can add reports here.
        let texts: Vec<_> = std::fs::read_dir(&reports)
            .unwrap()
            .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
            .filter(|text| text.contains("Thread: mako-test-worker"))
            .collect();
        assert_eq!(texts.len(), 1);
        let text = &texts[0];
        assert!(text.contains("Message: worker exploded"));
        assert!(text.contains("Backtrace:"));
    }
}
