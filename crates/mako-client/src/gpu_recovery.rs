//! A graphics device lost on Windows moves that graphics API to the back of the queue for the next starts,
//! until the game is updated.

use std::path::Path;
use std::sync::OnceLock;

use crate::menu::config_dir;

const FILE: &str = "graphics-lost";
const VERSION: &str = env!("MAKO_RELEASE_VERSION");

static BACKEND: OnceLock<wgpu::Backend> = OnceLock::new();

const DX12_NOTICE: [&str; 5] = [
    "The graphics driver stopped",
    "DirectX 12 failed last time,",
    "so Mako now uses Vulkan.",
    "Updating your graphics driver",
    "may fix it.",
];

const VULKAN_NOTICE: [&str; 5] = [
    "The graphics driver stopped",
    "Vulkan failed last time,",
    "so Mako now uses DirectX 12.",
    "Updating your graphics driver",
    "may fix it.",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Lost {
    api: Api,
    told: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Api {
    Dx12,
    Vulkan,
}

impl Api {
    const fn name(self) -> &'static str {
        match self {
            Self::Dx12 => "dx12",
            Self::Vulkan => "vulkan",
        }
    }

    const fn backends(self) -> wgpu::Backends {
        match self {
            Self::Dx12 => wgpu::Backends::DX12,
            Self::Vulkan => wgpu::Backends::VULKAN,
        }
    }

    const fn other(self) -> Self {
        match self {
            Self::Dx12 => Self::Vulkan,
            Self::Vulkan => Self::Dx12,
        }
    }

    const fn notice(self) -> &'static [&'static str] {
        match self {
            Self::Dx12 => &DX12_NOTICE,
            Self::Vulkan => &VULKAN_NOTICE,
        }
    }
}

/// Remembers which graphics API the running game draws with.
pub fn using(backend: wgpu::Backend) {
    let _ = BACKEND.set(backend);
}

/// Call when the graphics device is lost.
pub fn device_lost() {
    if let (Some(dir), Some(&backend)) = (config_dir(), BACKEND.get()) {
        record(&dir, backend);
    }
}

/// The order to try graphics APIs in, after a lost device. Only Windows has a second API worth moving to.
pub fn order(candidates: Vec<wgpu::Backends>) -> Vec<wgpu::Backends> {
    match config_dir() {
        Some(dir) if cfg!(windows) => reorder(read(&dir), candidates),
        _ => candidates,
    }
}

/// What to tell the player, once after each lost device.
pub fn take_notice() -> Option<&'static [&'static str]> {
    if !cfg!(windows) {
        return None;
    }
    notice_in(&config_dir()?)
}

fn record(dir: &Path, backend: wgpu::Backend) {
    let api = match backend {
        wgpu::Backend::Dx12 => Api::Dx12,
        wgpu::Backend::Vulkan => Api::Vulkan,
        _ => return,
    };
    if let Err(error) =
        std::fs::create_dir_all(dir).and_then(|()| write(dir, Lost { api, told: false }))
    {
        log::warn!("cannot remember the lost graphics device: {error}");
    }
}

fn write(dir: &Path, lost: Lost) -> std::io::Result<()> {
    let text = format!(
        "version={VERSION}\napi={}\ntold={}\n",
        lost.api.name(),
        u8::from(lost.told)
    );
    std::fs::write(dir.join(FILE), text)
}

fn read(dir: &Path) -> Option<Lost> {
    let text = std::fs::read_to_string(dir.join(FILE)).ok()?;
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
    };
    if value("version")? != VERSION {
        return None;
    }
    let api = match value("api")? {
        "dx12" => Api::Dx12,
        "vulkan" => Api::Vulkan,
        _ => return None,
    };
    Some(Lost {
        api,
        told: value("told") == Some("1"),
    })
}

fn reorder(lost: Option<Lost>, candidates: Vec<wgpu::Backends>) -> Vec<wgpu::Backends> {
    let Some(Lost { api, .. }) = lost else {
        return candidates;
    };
    let (bad, good) = (api.backends(), api.other().backends());
    let mut order = vec![good];
    order.extend(
        candidates
            .into_iter()
            .filter(|&backends| backends != good && backends != bad),
    );
    order.push(bad);
    order
}

fn notice_in(dir: &Path) -> Option<&'static [&'static str]> {
    let lost = read(dir).filter(|lost| !lost.told)?;
    write(dir, Lost { told: true, ..lost }).ok()?;
    Some(lost.api.notice())
}

#[cfg(test)]
mod tests {
    use wgpu::{Backend, Backends};

    use super::*;

    fn auto() -> Vec<Backends> {
        vec![Backends::DX12, Backends::all()]
    }

    #[test]
    fn a_lost_dx12_device_starts_vulkan_first_even_when_dx12_was_chosen() {
        let dir = tempfile::tempdir().unwrap();
        record(dir.path(), Backend::Dx12);
        assert_eq!(
            reorder(read(dir.path()), auto()),
            [Backends::VULKAN, Backends::all(), Backends::DX12]
        );
    }

    #[test]
    fn a_lost_vulkan_device_starts_dx12_first_even_when_vulkan_was_chosen() {
        let dir = tempfile::tempdir().unwrap();
        record(dir.path(), Backend::Vulkan);
        let chosen = vec![Backends::VULKAN, Backends::DX12, Backends::all()];
        assert_eq!(
            reorder(read(dir.path()), chosen),
            [Backends::DX12, Backends::all(), Backends::VULKAN]
        );
    }

    #[test]
    fn nothing_changes_without_a_lost_device_or_after_an_update() {
        let dir = tempfile::tempdir().unwrap();
        record(dir.path(), Backend::Gl);
        assert_eq!(reorder(read(dir.path()), auto()), auto());
        std::fs::write(dir.path().join(FILE), "version=0.0.0\napi=dx12\ntold=0\n").unwrap();
        assert_eq!(reorder(read(dir.path()), auto()), auto());
        assert_eq!(notice_in(dir.path()), None);
    }

    #[test]
    fn the_player_is_told_once_and_the_order_stays() {
        let dir = tempfile::tempdir().unwrap();
        record(dir.path(), Backend::Dx12);
        assert_eq!(notice_in(dir.path()), Some(&DX12_NOTICE[..]));
        assert_eq!(notice_in(dir.path()), None);
        assert_eq!(reorder(read(dir.path()), auto())[0], Backends::VULKAN);
    }
}
