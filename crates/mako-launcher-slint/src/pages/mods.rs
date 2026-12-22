//! The Mods page: third-party mods from the Peakstone catalog and the player's own mods. The rules follow the Mods
//! section of `launcher/app.js`; the requests are the core crate's `peakstone` module.
//!
//! Every request runs on a worker thread and its result goes to the event loop. Icons load on their own threads
//! and are cached (see `listing.rs`).

mod logic;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use mako_launcher_core::{peakstone, versions};
use mako_peakstone::catalog::MAX_PACKAGE_BYTES;
use mako_peakstone::mods::{Catalog, ModView, Reach};
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel, Weak};

use super::listing::{self, ERROR_TOAST_TIME, Icons, TOAST_TIME, Toasts};
use crate::launcher::{self, Handle};
use crate::ui::{AppWindow, ListRow, ModsState, RowTag};
use logic::{Action, Filter, Show, Sort};

pub const NAME: &str = "mods";

struct Controller {
    launcher: Handle,
    window: Weak<AppWindow>,
    data: Mutex<Data>,
    busy: AtomicBool,
    request: AtomicU64,
    toasts: Toasts,
    icons: Arc<Icons>,
}

#[derive(Default)]
struct Data {
    catalog: Option<Catalog>,
    /// The mods on screen, in the order of the rows: the buttons name a row by its position.
    shown: Vec<ModView>,
    game_version: String,
}

/// Connects the page to the launcher state. Call once, on the main thread, before the event loop starts.
pub fn attach(app: &AppWindow, launcher: Handle) {
    let window = app.as_weak();
    let icons = Icons::start(move |icons| {
        let _ = window.upgrade_in_event_loop(move |app| {
            listing::apply(&app.global::<ModsState>().get_rows(), &icons);
        });
    });
    let controller = Arc::new(Controller {
        launcher,
        window: app.as_weak(),
        data: Mutex::new(Data::default()),
        busy: AtomicBool::new(false),
        request: AtomicU64::new(0),
        toasts: Toasts::default(),
        icons,
    });
    let state = app.global::<ModsState>();
    state.on_opened({
        let controller = controller.clone();
        move || controller.reload()
    });
    state.on_changed({
        let controller = controller.clone();
        move || controller.render_now_from_window()
    });
    state.on_action({
        let controller = controller.clone();
        move |index| controller.act(usize::try_from(index).unwrap_or(usize::MAX))
    });
    state.on_add({
        let controller = controller.clone();
        move |path| controller.add(path.as_str())
    });
    let window = app.as_weak();
    state.on_browse(move || {
        crate::file_pick::pick(window.clone(), crate::file_pick::Kind::Mod, |app, path| {
            let state = app.global::<ModsState>();
            state.set_add_path(path.as_str().into());
            state.invoke_add(path.into());
        });
    });
}

impl Controller {
    fn game_version(&self) -> String {
        launcher::lock(&self.launcher)
            .map(|launcher| launcher.game_version())
            .unwrap_or_else(|_| versions::DEFAULT.to_owned())
    }

    /// Loads the catalog again in the background and shows it.
    fn reload(self: &Arc<Self>) {
        let controller = self.clone();
        std::thread::spawn(move || controller.load());
    }

    fn load(self: &Arc<Self>) {
        let request = self.request.fetch_add(1, Ordering::SeqCst) + 1;
        let game_version = self.game_version();
        let catalog = peakstone::catalog(&game_version).unwrap_or_else(|error| Catalog {
            reach: Reach::Unavailable,
            message: Some(format!("{error:#}")),
            catalog: Vec::new(),
            installed: Vec::new(),
        });
        if self.request.load(Ordering::SeqCst) != request {
            return;
        }
        if let Ok(mut data) = self.data.lock() {
            data.catalog = Some(catalog);
            data.game_version = game_version;
        }
        let controller = self.clone();
        let _ = self
            .window
            .upgrade_in_event_loop(move |app| controller.render_now(&app));
    }

    fn render_now_from_window(&self) {
        if let Some(app) = self.window.upgrade() {
            self.render_now(&app);
        }
    }

    fn render_now(&self, app: &AppWindow) {
        let Ok(mut data) = self.data.lock() else {
            return;
        };
        let shown = match data.catalog.as_ref() {
            Some(catalog) => show(app, catalog, &data.game_version, Some(&self.icons)),
            None => return,
        };
        data.shown = shown;
    }

    fn toast(&self, text: &str, time: std::time::Duration) {
        self.toasts.show(&self.window, text, time, |app, text| {
            app.global::<ModsState>().set_toast(text);
        });
    }

    fn act(self: &Arc<Self>, index: usize) {
        let Some(item) = self
            .data
            .lock()
            .ok()
            .and_then(|data| data.shown.get(index).cloned())
        else {
            return;
        };
        match logic::action_for(&item) {
            Action::None => {}
            Action::Remove => self.task(
                move |game_version| {
                    peakstone::remove(&item.id, item.local, game_version)?;
                    Ok(format!("{} removed.", item.name))
                },
                |_| {},
            ),
            Action::Install | Action::Update => self.task(
                move |game_version| {
                    let installed = peakstone::install(&item.id, game_version)?;
                    Ok(format!(
                        "{installed} installed. It runs the next time you join a world."
                    ))
                },
                |_| {},
            ),
        }
    }

    fn add(self: &Arc<Self>, typed: &str) {
        let path = match logic::local_package_path(typed, dirs::home_dir().as_deref()) {
            Ok(path) => path,
            Err(message) => {
                self.toast(message, TOAST_TIME);
                return;
            }
        };
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(refusal) = logic::package_refusal(&name) {
            self.toast(refusal, TOAST_TIME);
            return;
        }
        self.task(
            move |game_version| {
                let shown = path.display();
                let size = std::fs::metadata(&path)
                    .with_context(|| format!("Could not read {shown}."))?
                    .len();
                if size > MAX_PACKAGE_BYTES {
                    bail!("{shown} is too big for a mod package.");
                }
                let bytes =
                    std::fs::read(&path).with_context(|| format!("Could not read {shown}."))?;
                let name = peakstone::add_local(bytes, game_version)?;
                Ok(format!(
                    "{name} added. It runs the next time you join a world."
                ))
            },
            |app| {
                let state = app.global::<ModsState>();
                state.set_add_open(false);
                state.set_add_path(SharedString::new());
            },
        );
    }

    /// Runs one change (install, remove, add) off the UI thread, one at a time, then shows the catalog again.
    /// `done` runs on the event loop after a change worked.
    fn task(
        self: &Arc<Self>,
        work: impl FnOnce(&str) -> Result<String> + Send + 'static,
        done: fn(&AppWindow),
    ) {
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let controller = self.clone();
        let _ = self
            .window
            .upgrade_in_event_loop(|app| app.global::<ModsState>().set_busy(true));
        std::thread::spawn(move || {
            let game_version = controller.game_version();
            match work(&game_version) {
                Ok(message) => {
                    controller.icons.forget_prefix("local:");
                    controller.toast(&message, TOAST_TIME);
                    let _ = controller
                        .window
                        .upgrade_in_event_loop(move |app| done(&app));
                    controller.load();
                }
                Err(error) => controller.toast(&format!("{error:#}"), ERROR_TOAST_TIME),
            }
            controller.busy.store(false, Ordering::SeqCst);
            let _ = controller
                .window
                .upgrade_in_event_loop(|app| app.global::<ModsState>().set_busy(false));
        });
    }
}

/// Puts a catalog on the page, through the page's filters, and returns the mods in the order of the rows.
fn show(
    app: &AppWindow,
    catalog: &Catalog,
    game_version: &str,
    icons: Option<&Icons>,
) -> Vec<ModView> {
    let state = app.global::<ModsState>();
    let all = logic::all_mods(catalog);

    // The category list follows the mods; a category that is gone falls back to "All categories".
    let names = logic::categories_of(&all);
    let options = state.get_category_options();
    let chosen = usize::try_from(state.get_category_index())
        .ok()
        .filter(|index| *index > 0)
        .and_then(|index| options.row_data(index));
    let category = chosen
        .as_ref()
        .map(SharedString::as_str)
        .filter(|name| names.iter().any(|known| known == name));
    let position = category.and_then(|name| names.iter().position(|known| known == name));
    let mut labels = Vec::with_capacity(names.len() + 1);
    labels.push(SharedString::from("All categories"));
    labels.extend(names.iter().map(|name| SharedString::from(name.as_str())));
    state.set_category_options(ModelRc::new(VecModel::from(labels)));
    state.set_category_index(position.map_or(0, |position| position as i32 + 1));
    state.set_category_visible(!names.is_empty());

    let query = state.get_query();
    let filter = Filter {
        query: query.as_str(),
        show: Show::from_index(state.get_state_index()),
        category,
    };
    let mut list = logic::filter_mods(&all, &filter);
    logic::sort_mods(&mut list, Sort::from_index(state.get_sort_index()));

    let rows: Vec<ListRow> = list
        .iter()
        .map(|item| row(item, game_version, icons))
        .collect();
    state.set_rows(ModelRc::new(VecModel::from(rows)));
    state.set_count_text(logic::count_text(list.len(), all.len()).into());
    state.set_note(
        logic::catalog_note(catalog.reach, list.len(), all.len())
            .unwrap_or_default()
            .into(),
    );
    list.into_iter().cloned().collect()
}

fn row(item: &ModView, game_version: &str, icons: Option<&Icons>) -> ListRow {
    let action = logic::action_for(item);
    let (state_text, state_kind) = logic::state_text(item);
    let tags: Vec<RowTag> = logic::tags_of(item)
        .into_iter()
        .map(|tag| RowTag {
            label: tag.label.into(),
            title: tag.title.into(),
            category: tag.category,
        })
        .collect();
    let by = if item.local {
        "Your mod".to_owned()
    } else if item.author.is_empty() {
        String::new()
    } else {
        format!("by {}", item.author)
    };
    let mut row = ListRow {
        title: item.name.as_str().into(),
        by: by.into(),
        summary: item.summary.as_str().into(),
        tags: ModelRc::new(VecModel::from(tags)),
        state_text: state_text.into(),
        state_kind,
        action_label: logic::action_label(action, game_version).into(),
        action_enabled: action != Action::None,
        action_accent: matches!(action, Action::Install | Action::Update),
        letter: listing::letter(&item.name).into(),
        icon: Image::default(),
        has_icon: false,
        icon_key: SharedString::new(),
    };
    if item.has_icon {
        let key = format!(
            "{}:{}:{game_version}",
            if item.local { "local" } else { "catalog" },
            item.id
        );
        if let Some(icons) = icons
            && let Some(pixels) = icons.get(&key, || {
                let (id, local, game_version) =
                    (item.id.clone(), item.local, game_version.to_owned());
                listing::job(move || peakstone::icon(&id, local, &game_version))
            })
        {
            row.icon = Image::from_rgba8(pixels);
            row.has_icon = true;
        }
        row.icon_key = key.into();
    }
    row
}

/// Puts the page into a fixed state for the screenshot mode.
pub fn fixture(app: &AppWindow, name: &str) -> Result<()> {
    let view =
        |id: &str, name: &str, summary: &str, categories: &[&str], permissions: &[&str]| ModView {
            id: id.into(),
            name: name.into(),
            summary: summary.into(),
            author: "Peakstone".into(),
            categories: categories.iter().map(|c| (*c).into()).collect(),
            permissions: permissions.iter().map(|p| (*p).into()).collect(),
            version: Some("1.0.0".into()),
            installed: None,
            local: false,
            has_icon: false,
        };
    let mut travel = view(
        "travel-stats",
        "Travel stats",
        "Distance walked, sprinted and flown this session.",
        &["hud"],
        &["hud", "player_state"],
    );
    travel.version = Some("1.1.0".into());
    travel.installed = Some("1.0.0".into());
    let reminder = view(
        "break-reminder",
        "Break reminder",
        "A quiet note on screen after an hour of play.",
        &["utility"],
        &["hud", "config"],
    );
    let mut nether = view(
        "nether-coords",
        "Nether coords",
        "Shows where you would be in the other dimension.",
        &["hud"],
        &["hud", "player_state"],
    );
    nether.version = None;
    let mut own = view("my-hud", "My HUD", "", &[], &["hud"]);
    own.author = String::new();
    own.local = true;
    own.version = Some("0.1.0".into());
    own.installed = Some("0.1.0".into());
    let mut catalog = Catalog {
        reach: Reach::Fresh,
        message: None,
        catalog: vec![travel, reminder, nether],
        installed: vec![own],
    };
    match name {
        "list" => {}
        "offline" => {
            catalog.reach = Reach::Unavailable;
            catalog.catalog.clear();
            catalog.installed.clear();
        }
        "empty" => {
            catalog.catalog.clear();
            catalog.installed.clear();
        }
        "add" => app.global::<ModsState>().set_add_open(true),
        "toast" => app
            .global::<ModsState>()
            .set_toast("Travel stats removed.".into()),
        other => {
            anyhow::bail!("unknown mods state {other}, use one of list, offline, empty, add, toast")
        }
    }
    show(app, &catalog, "1.8.9", None);
    Ok(())
}
