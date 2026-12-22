//! What the Mods page shows for a catalog. Pure data in, pure data out. The rules follow `launcher/mods-ui.js`.

use mako_peakstone::mods::{Catalog, ModView, Reach};

use crate::pages::listing::locale_cmp;

/// What a row's button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Install,
    Update,
    Remove,
    /// The mod has no version for this game version.
    None,
}

/// A short tag for each permission, and the plain sentence shown when the player points at it.
fn permission_names(permission: &str) -> (&str, &str) {
    match permission {
        "hud" => ("HUD", "Draws on screen"),
        "input" => ("Keys", "Reads your keys"),
        "player_state" => ("Position", "Reads your position"),
        "config" => ("Settings", "Saves its settings"),
        "player_skin_mesh" => ("3D skins", "Builds 3D shapes from player skins"),
        other => (other, other),
    }
}

pub fn matches(item: &ModView, query: &str) -> bool {
    let mut words = query.split_whitespace().peekable();
    if words.peek().is_none() {
        return true;
    }
    let text = [&item.name, &item.summary, &item.author, &item.id]
        .into_iter()
        .chain(item.categories.iter())
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    words.all(|word| text.contains(&word.to_lowercase()))
}

pub fn action_for(item: &ModView) -> Action {
    if item.local {
        return Action::Remove;
    }
    match (&item.installed, &item.version) {
        (None, Some(_)) => Action::Install,
        (None, None) => Action::None,
        (Some(installed), Some(version)) if version != installed => Action::Update,
        (Some(_), _) => Action::Remove,
    }
}

pub fn action_label(action: Action, game_version: &str) -> String {
    match action {
        Action::Install => "Install".into(),
        Action::Update => "Update".into(),
        Action::Remove => "Remove".into(),
        Action::None => format!("Not for {game_version}"),
    }
}

/// The catalog first, then the player's own mods (and installed ones the catalog does not list).
pub fn all_mods(catalog: &Catalog) -> Vec<&ModView> {
    let own = catalog
        .installed
        .iter()
        .filter(|item| item.local || !catalog.catalog.iter().any(|entry| entry.id == item.id));
    catalog.catalog.iter().chain(own).collect()
}

/// One of each label ignoring case; a spelling with capitals wins over all lower case.
pub fn unique_labels<'a>(labels: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut best: Vec<(String, String)> = Vec::new();
    for label in labels {
        let key = label.to_lowercase();
        match best.iter_mut().find(|(known, _)| *known == key) {
            None => best.push((key, label.to_owned())),
            Some((known, kept)) => {
                if kept == known && label != known {
                    *kept = label.to_owned();
                }
            }
        }
    }
    best.into_iter().map(|(_, label)| label).collect()
}

pub fn categories_of(list: &[&ModView]) -> Vec<String> {
    let mut names = unique_labels(
        list.iter()
            .flat_map(|item| item.categories.iter().map(String::as_str)),
    );
    names.sort_by(|a, b| locale_cmp(a, b));
    names
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub label: String,
    pub title: String,
    pub category: bool,
}

pub fn tags_of(item: &ModView) -> Vec<Tag> {
    let permissions: Vec<(&str, &str)> = item
        .permissions
        .iter()
        .map(|permission| permission_names(permission))
        .collect();
    let labels = unique_labels(
        item.categories
            .iter()
            .map(String::as_str)
            .chain(permissions.iter().map(|(name, _)| *name)),
    );
    labels
        .into_iter()
        .map(|label| {
            let lower = label.to_lowercase();
            let permission = permissions
                .iter()
                .find(|(name, _)| name.to_lowercase() == lower);
            let category = item.categories.iter().any(|c| c.to_lowercase() == lower);
            Tag {
                title: permission
                    .map(|(_, sentence)| (*sentence).to_owned())
                    .unwrap_or_default(),
                category: category && permission.is_none(),
                label,
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    No,
    Yes,
    Updates,
}

pub fn installed_state(item: &ModView) -> Installed {
    if item.installed.is_none() {
        Installed::No
    } else if action_for(item) == Action::Update {
        Installed::Updates
    } else {
        Installed::Yes
    }
}

/// The "Show" drop-down: all, installed, not installed, updates available.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    #[default]
    All,
    Installed,
    NotInstalled,
    Updates,
}

impl Show {
    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Installed,
            2 => Self::NotInstalled,
            3 => Self::Updates,
            _ => Self::All,
        }
    }
}

pub struct Filter<'a> {
    pub query: &'a str,
    pub show: Show,
    /// `None` is "All categories".
    pub category: Option<&'a str>,
}

pub fn filter_mods<'a>(list: &[&'a ModView], filter: &Filter<'_>) -> Vec<&'a ModView> {
    list.iter()
        .copied()
        .filter(|item| {
            if !matches(item, filter.query) {
                return false;
            }
            if let Some(category) = filter.category {
                let category = category.to_lowercase();
                if !item.categories.iter().any(|c| c.to_lowercase() == category) {
                    return false;
                }
            }
            let current = installed_state(item);
            match filter.show {
                Show::All => true,
                Show::Installed => current != Installed::No,
                Show::NotInstalled => current == Installed::No,
                Show::Updates => current == Installed::Updates,
            }
        })
        .collect()
}

/// The "Sort by" drop-down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Catalog,
    Name,
    NameDescending,
    Author,
    InstalledFirst,
}

impl Sort {
    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Name,
            2 => Self::NameDescending,
            3 => Self::Author,
            4 => Self::InstalledFirst,
            _ => Self::Catalog,
        }
    }
}

pub fn sort_mods(list: &mut [&ModView], sort: Sort) {
    let by_name = |a: &&ModView, b: &&ModView| locale_cmp(&a.name, &b.name);
    match sort {
        Sort::Catalog => {}
        Sort::Name => list.sort_by(by_name),
        Sort::NameDescending => list.sort_by(|a, b| by_name(b, a)),
        Sort::Author => list.sort_by(|a, b| {
            // Mods without an author come last.
            match (a.author.is_empty(), b.author.is_empty()) {
                (true, true) => std::cmp::Ordering::Equal,
                (true, false) => std::cmp::Ordering::Greater,
                (false, true) => std::cmp::Ordering::Less,
                (false, false) => locale_cmp(&a.author, &b.author),
            }
            .then_with(|| by_name(a, b))
        }),
        Sort::InstalledFirst => list.sort_by_key(|item| item.installed.is_none()),
    }
}

/// The line under the name: `(text, kind)` with kind 0 plain, 1 installed, 2 update available.
pub fn state_text(item: &ModView) -> (String, i32) {
    let kind = match (action_for(item), &item.installed) {
        (Action::Update, _) => 2,
        (_, Some(_)) => 1,
        _ => 0,
    };
    let text = if item.local {
        format!("Your mod {}", item.installed.as_deref().unwrap_or_default())
            .trim()
            .to_owned()
    } else {
        match (&item.installed, &item.version) {
            (None, Some(version)) => format!("Version {version}"),
            (None, None) => String::new(),
            (Some(installed), Some(version)) if version != installed => {
                format!("Installed {installed}, update to {version}")
            }
            (Some(installed), _) => format!("Installed {installed}"),
        }
    };
    (text, kind)
}

pub fn count_text(shown: usize, total: usize) -> String {
    if total == 0 {
        return String::new();
    }
    let noun = |n: usize| format!("{n} {}", if n == 1 { "mod" } else { "mods" });
    if shown == total {
        noun(total)
    } else {
        format!("{shown} of {}", noun(total))
    }
}

/// Why the list is empty, if it is.
pub fn catalog_note(reach: Reach, shown: usize, total: usize) -> Option<&'static str> {
    if reach == Reach::Unavailable {
        Some("Peakstone is offline. Your own mods still work.")
    } else if total == 0 {
        Some("No mods yet.")
    } else if shown == 0 {
        Some("No matches.")
    } else {
        None
    }
}

/// The file a typed path names: quotes (a path pasted from a file manager often has them) and a leading `~/` are
/// resolved, and a relative path is refused because the launcher's working directory means nothing to the player.
pub fn local_package_path(
    typed: &str,
    home: Option<&std::path::Path>,
) -> Result<std::path::PathBuf, &'static str> {
    let text = typed.trim().trim_matches(['"', '\'']);
    let path = if text == "~" || text.starts_with("~/") || text.starts_with("~\\") {
        let home = home.ok_or("Cannot find your home folder. Type the full path.")?;
        home.join(text[1..].trim_start_matches(['/', '\\']))
    } else {
        std::path::PathBuf::from(text)
    };
    if path.is_absolute() {
        Ok(path)
    } else {
        Err("Type the full path of the .mpk file, starting with / or ~/.")
    }
}

pub fn is_package_name(name: &str) -> bool {
    name.to_lowercase().ends_with(".mpk")
}

pub fn package_refusal(name: &str) -> Option<&'static str> {
    if is_package_name(name) {
        None
    } else if name.to_lowercase().ends_with(".jar") {
        Some(
            "That is a Java mod (.jar). Mako is not written in Java and cannot run it. It takes Mako mods (.mpk).",
        )
    } else {
        Some("Choose a Mako mod, a .mpk file.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, name: &str) -> ModView {
        ModView {
            id: id.into(),
            name: name.into(),
            summary: String::new(),
            author: String::new(),
            categories: Vec::new(),
            permissions: Vec::new(),
            version: Some("1.0.0".into()),
            installed: None,
            local: false,
            has_icon: false,
        }
    }

    #[test]
    fn a_java_mod_is_refused_with_the_reason() {
        assert_eq!(package_refusal("my.mpk"), None);
        assert!(
            package_refusal("OptiFine.JAR")
                .unwrap()
                .contains("Java mod")
        );
        assert!(package_refusal("mod.zip").unwrap().contains(".mpk"));
    }

    #[test]
    fn typed_paths_become_absolute() {
        use std::path::{Path, PathBuf};
        let (root, home) = if cfg!(windows) {
            ("C:\\", "C:\\Users\\jan")
        } else {
            ("/", "/home/jan")
        };
        let home = Path::new(home);
        assert_eq!(
            local_package_path(" \"~/mods/a.mpk\" ", Some(home)),
            Ok(home.join("mods").join("a.mpk"))
        );
        let absolute = format!("{root}tmp/a.mpk");
        assert_eq!(
            local_package_path(&absolute, None),
            Ok(PathBuf::from(&absolute))
        );
        assert!(local_package_path("mods/a.mpk", Some(home)).is_err());
        assert!(local_package_path("a.mpk", Some(home)).is_err());
        assert!(local_package_path("~/a.mpk", None).is_err());
    }

    #[test]
    fn actions() {
        let mut m = item("a", "A");
        assert_eq!(action_for(&m), Action::Install);
        m.version = None;
        assert_eq!(action_for(&m), Action::None);
        assert_eq!(action_label(Action::None, "1.8.9"), "Not for 1.8.9");
        m.version = Some("1.1.0".into());
        m.installed = Some("1.0.0".into());
        assert_eq!(action_for(&m), Action::Update);
        assert_eq!(
            state_text(&m),
            ("Installed 1.0.0, update to 1.1.0".into(), 2)
        );
        m.installed = Some("1.1.0".into());
        assert_eq!(action_for(&m), Action::Remove);
        assert_eq!(state_text(&m), ("Installed 1.1.0".into(), 1));
        m.local = true;
        assert_eq!(state_text(&m), ("Your mod 1.1.0".into(), 1));
        assert_eq!(state_text(&item("b", "B")), ("Version 1.0.0".into(), 0));
    }

    #[test]
    fn search_needs_every_word() {
        let mut m = item("travel-stats", "Travel stats");
        m.summary = "Distance walked".into();
        m.categories = vec!["hud".into()];
        assert!(matches(&m, ""));
        assert!(matches(&m, "  travel WALKED "));
        assert!(matches(&m, "hud"));
        assert!(!matches(&m, "travel flown"));
    }

    #[test]
    fn own_mods_follow_the_catalog() {
        let mut own = item("my-hud", "My HUD");
        own.local = true;
        let mut listed = item("a", "A");
        listed.installed = Some("1.0.0".into());
        let catalog = Catalog {
            reach: Reach::Fresh,
            message: None,
            catalog: vec![item("a", "A")],
            installed: vec![listed, own],
        };
        let all = all_mods(&catalog);
        let ids: Vec<_> = all.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["a", "my-hud"]);
    }

    #[test]
    fn labels_keep_the_capitalised_spelling() {
        assert_eq!(unique_labels(["hud", "HUD", "Utility"]), ["HUD", "Utility"]);
        assert_eq!(unique_labels(["HUD", "hud"]), ["HUD"]);
    }

    #[test]
    fn tags_mark_categories_and_permissions() {
        let mut m = item("a", "A");
        m.categories = vec!["hud".into(), "utility".into()];
        m.permissions = vec!["hud".into(), "config".into(), "odd".into()];
        let tags = tags_of(&m);
        let labels: Vec<_> = tags.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(labels, ["HUD", "utility", "Settings", "odd"]);
        assert!(!tags[0].category);
        assert_eq!(tags[0].title, "Draws on screen");
        assert!(tags[1].category);
        assert_eq!(tags[2].title, "Saves its settings");
    }

    #[test]
    fn filters_and_sorts() {
        let mut a = item("a", "Zed");
        a.installed = Some("1.0.0".into());
        a.categories = vec!["hud".into()];
        let mut b = item("b", "Alpha");
        b.author = "Bob".into();
        let mut c = item("c", "Mid");
        c.installed = Some("0.9.0".into());
        c.author = "Amy".into();
        let all = [&a, &b, &c];
        let filter = |show, category| Filter {
            query: "",
            show,
            category,
        };
        assert_eq!(filter_mods(&all, &filter(Show::Installed, None)).len(), 2);
        assert_eq!(
            filter_mods(&all, &filter(Show::NotInstalled, None)).len(),
            1
        );
        assert_eq!(filter_mods(&all, &filter(Show::Updates, None)).len(), 1);
        assert_eq!(filter_mods(&all, &filter(Show::All, Some("HUD"))).len(), 1);
        let ids = |list: &[&ModView]| list.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        let mut list = all.to_vec();
        sort_mods(&mut list, Sort::Name);
        assert_eq!(ids(&list), ["b", "c", "a"]);
        sort_mods(&mut list, Sort::NameDescending);
        assert_eq!(ids(&list), ["a", "c", "b"]);
        sort_mods(&mut list, Sort::Author);
        assert_eq!(ids(&list), ["c", "b", "a"]);
        list = all.to_vec();
        sort_mods(&mut list, Sort::InstalledFirst);
        assert_eq!(ids(&list), ["a", "c", "b"]);
    }

    #[test]
    fn texts() {
        assert_eq!(count_text(0, 0), "");
        assert_eq!(count_text(1, 1), "1 mod");
        assert_eq!(count_text(2, 5), "2 of 5 mods");
        assert!(catalog_note(Reach::Unavailable, 0, 0).is_some_and(|n| n.contains("offline")));
        assert_eq!(catalog_note(Reach::Fresh, 0, 0), Some("No mods yet."));
        assert_eq!(catalog_note(Reach::Offline, 0, 3), Some("No matches."));
        assert_eq!(catalog_note(Reach::Fresh, 2, 3), None);
        assert!(is_package_name("x.MPK"));
        assert!(!is_package_name("x.zip"));
        assert!(!is_package_name("mpk"));
    }
}
