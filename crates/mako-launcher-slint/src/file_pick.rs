//! The system's own "Open file" window (`rfd`) for the fields that take a path: a mod, a theme and a background
//! picture. The window runs on its own thread so the launcher keeps drawing; the chosen path is handed to the same
//! code a typed path goes through, so the text fields stay as the fallback when no file chooser is available (for
//! example a Linux desktop without the file chooser portal).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use slint::Weak;

use crate::ui::AppWindow;

/// What the window looks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Mod,
    Theme,
    Picture,
    /// A figure for the Play page: PNG or WebP, usually with a see-through background.
    Figure,
    Logo,
    /// A click, hover or launch sound: OGG or WAV.
    Sound,
}

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Self::Mod => "Add a mod",
            Self::Theme => "Add a theme",
            Self::Picture => "Background picture",
            Self::Figure => "Figure",
            Self::Logo => "Logo",
            Self::Sound => "Sound",
        }
    }

    fn filter(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Mod => ("Mako mod (.mpk)", &["mpk"]),
            Self::Theme => ("Mako theme", &["makotheme"]),
            Self::Picture => ("Picture", &["png", "jpg", "jpeg", "webp"]),
            Self::Figure => ("Picture", &["png", "webp"]),
            Self::Logo => ("PNG picture", &["png"]),
            Self::Sound => ("Sound", &["ogg", "wav"]),
        }
    }

    fn start_dir(self) -> Option<PathBuf> {
        match self {
            Self::Mod | Self::Theme => dirs::download_dir(),
            Self::Picture | Self::Figure | Self::Logo => dirs::picture_dir(),
            Self::Sound => dirs::audio_dir(),
        }
        .or_else(dirs::home_dir)
    }
}

/// One file window at a time: a second click while one is open does nothing.
static OPEN: AtomicBool = AtomicBool::new(false);

/// Opens the file window and, when a file is chosen, calls `chosen` on the UI thread with its path. Nothing happens
/// when the window is closed without a choice, or the path is not valid UTF-8 (the fields only take text).
pub fn pick(
    window: Weak<AppWindow>,
    kind: Kind,
    chosen: impl FnOnce(&AppWindow, String) + Send + 'static,
) {
    if OPEN.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("file-pick".into())
        .spawn(move || {
            let (name, extensions) = kind.filter();
            let mut dialog = rfd::FileDialog::new()
                .set_title(kind.title())
                .add_filter(name, extensions);
            if let Some(dir) = kind.start_dir() {
                dialog = dialog.set_directory(dir);
            }
            let path = dialog.pick_file();
            OPEN.store(false, Ordering::Release);
            let Some(path) = path.and_then(|path| path.into_os_string().into_string().ok()) else {
                return;
            };
            let _ = window.upgrade_in_event_loop(move |app| chosen(&app, path));
        });
    if spawned.is_err() {
        OPEN.store(false, Ordering::Release);
    }
}
