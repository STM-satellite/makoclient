use std::fmt;
use std::io::{Read, Write};
use std::path::Path;

use mako_mods::{
    BUILTIN, CHUNK_BORDERS, CPS, CUSTOM_SKY, ENVIRONMENT, FPS, HEALTH_INDICATOR, MENU_BLUR,
    MOTION_BLUR, ModConfig, PARTICLE_CHANGER, SHADERS,
};
use serde_json::{Map, Value};

pub const MAX_NAME_CHARS: usize = 20;
pub const MAX_PROFILES: usize = 16;
pub const DEFAULT_NAME: &str = "Default";
pub const LOW_END_NAME: &str = "Low-end";

const MAX_FILE_BYTES: u64 = MAX_PROFILES as u64 * mako_mods::MAX_CONFIG_BYTES;
const VERSION: u64 = 1;
const LOW_END_KEEP: [&str; 2] = [FPS, CPS];
const LOW_END_OFF: [&str; 8] = [
    MOTION_BLUR,
    SHADERS,
    PARTICLE_CHANGER,
    MENU_BLUR,
    ENVIRONMENT,
    CUSTOM_SKY,
    CHUNK_BORDERS,
    HEALTH_INDICATOR,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileError {
    Empty,
    TooLong,
    BadCharacter,
    Exists,
    Missing,
    LastProfile,
    TooMany,
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("Type a name first."),
            Self::TooLong => write!(f, "Use at most {MAX_NAME_CHARS} characters."),
            Self::BadCharacter => f.write_str("Use letters, digits, spaces, - and _ only."),
            Self::Exists => f.write_str("A profile with this name already exists."),
            Self::Missing => f.write_str("This profile does not exist."),
            Self::LastProfile => f.write_str("The last profile cannot be deleted."),
            Self::TooMany => write!(f, "You can have at most {MAX_PROFILES} profiles."),
        }
    }
}

pub fn clean_name(text: &str) -> Result<String, ProfileError> {
    let name = text.trim();
    if name.is_empty() {
        return Err(ProfileError::Empty);
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(ProfileError::TooLong);
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'))
    {
        return Err(ProfileError::BadCharacter);
    }
    Ok(name.to_string())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub name: String,
    pub config: ModConfig,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProfileStore {
    profiles: Vec<Profile>,
    active: usize,
    /// Server key (see [`server_key`]) to the profile name used there.
    servers: std::collections::BTreeMap<String, String>,
}

/// Most servers a player can tie to a profile.
pub const MAX_SERVERS: usize = 64;

/// The key a server is remembered by: the host in lower case without a trailing dot, plus the port when it is not
/// 25565. `Mc.Hypixel.net:25565` and `mc.hypixel.net.` are the same server.
pub fn server_key(address: &str) -> Option<String> {
    let address = address.trim();
    let (host, port) = match address.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => (host, port.parse::<u16>().ok()?),
        _ => (address, 25565),
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty()
        || host.len() > 253
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return None;
    }
    Some(if port == 25565 {
        host
    } else {
        format!("{host}:{port}")
    })
}

fn low_end(current: &ModConfig) -> ModConfig {
    let mut config = current.clone();
    for info in BUILTIN {
        if info.hud.is_some() || LOW_END_OFF.contains(&info.id) {
            config.set_enabled(info.id, false);
        }
    }
    for id in LOW_END_KEEP {
        config.set_enabled(id, true);
    }
    config
}

impl ProfileStore {
    pub fn starting(current: &ModConfig) -> Self {
        Self {
            profiles: vec![
                Profile {
                    name: DEFAULT_NAME.to_string(),
                    config: current.clone(),
                },
                Profile {
                    name: LOW_END_NAME.to_string(),
                    config: low_end(current),
                },
            ],
            active: 0,
            servers: std::collections::BTreeMap::new(),
        }
    }

    pub fn load(path: Option<&Path>, current: &ModConfig) -> Self {
        let Some(path) = path else {
            return Self::starting(current);
        };
        match Self::read(path) {
            Ok(Some(store)) => store,
            Ok(None) => Self::starting(current),
            Err(error) => {
                log::warn!(
                    "cannot read {}: {error}; using the starting profiles",
                    path.display()
                );
                Self::starting(current)
            }
        }
    }

    fn read(path: &Path) -> Result<Option<Self>, String> {
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        let mut text = String::new();
        file.take(MAX_FILE_BYTES + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        if text.len() as u64 > MAX_FILE_BYTES {
            return Err("the file is too large".to_string());
        }
        Ok(Self::parse(&text))
    }

    fn parse(text: &str) -> Option<Self> {
        let root: Value = serde_json::from_str(text).ok()?;
        let entries = root.get("profiles")?.as_array()?;
        let mut profiles: Vec<Profile> = Vec::new();
        for entry in entries.iter().take(MAX_PROFILES * 2) {
            if profiles.len() >= MAX_PROFILES {
                break;
            }
            let Some(name) = entry
                .get("name")
                .and_then(Value::as_str)
                .and_then(|name| clean_name(name).ok())
            else {
                continue;
            };
            if profiles.iter().any(|p| same_name(&p.name, &name)) {
                continue;
            }
            let Some(config) = entry
                .get("config")
                .filter(|c| c.is_object())
                .and_then(|c| ModConfig::from_json(&c.to_string()).ok())
            else {
                continue;
            };
            profiles.push(Profile { name, config });
        }
        if profiles.is_empty() {
            return None;
        }
        let active = root
            .get("active")
            .and_then(Value::as_str)
            .and_then(|name| profiles.iter().position(|p| same_name(&p.name, name)))
            .unwrap_or(0);
        let mut servers = std::collections::BTreeMap::new();
        if let Some(map) = root.get("servers").and_then(Value::as_object) {
            for (server, name) in map.iter() {
                if servers.len() >= MAX_SERVERS {
                    break;
                }
                let (Some(key), Some(profile)) = (
                    server_key(server),
                    name.as_str()
                        .and_then(|name| profiles.iter().find(|p| same_name(&p.name, name))),
                ) else {
                    continue;
                };
                servers.insert(key, profile.name.clone());
            }
        }
        Some(Self {
            profiles,
            active,
            servers,
        })
    }

    fn to_json(&self) -> String {
        let profiles: Vec<Value> = self
            .profiles
            .iter()
            .map(|profile| {
                let config = serde_json::from_str(&profile.config.to_json()).unwrap_or(Value::Null);
                let mut entry = Map::new();
                entry.insert("name".into(), Value::from(profile.name.as_str()));
                entry.insert("config".into(), config);
                Value::Object(entry)
            })
            .collect();
        let mut root = Map::new();
        root.insert("version".into(), Value::from(VERSION));
        root.insert("active".into(), Value::from(self.active_name()));
        root.insert("profiles".into(), Value::Array(profiles));
        if !self.servers.is_empty() {
            let servers: Map<String, Value> = self
                .servers
                .iter()
                .map(|(server, name)| (server.clone(), Value::from(name.as_str())))
                .collect();
            root.insert("servers".into(), Value::Object(servers));
        }
        serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default()
    }

    pub fn save(&self, path: Option<&Path>) -> std::io::Result<()> {
        let Some(path) = path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("json.tmp");
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(self.to_json().as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(temp, path)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.profiles.len()
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.profiles.iter().map(|p| p.name.as_str())
    }

    pub fn name(&self, index: usize) -> Option<&str> {
        self.profiles.get(index).map(|p| p.name.as_str())
    }

    pub fn active(&self) -> usize {
        self.active
    }

    pub fn active_name(&self) -> &str {
        self.name(self.active).unwrap_or(DEFAULT_NAME)
    }

    pub fn remember(&mut self, live: &ModConfig) {
        if let Some(profile) = self.profiles.get_mut(self.active) {
            profile.config = live.clone();
        }
    }

    pub fn switch(&mut self, index: usize, live: &ModConfig) -> Option<ModConfig> {
        if index >= self.profiles.len() {
            return None;
        }
        self.remember(live);
        self.active = index;
        Some(self.profiles[index].config.clone())
    }

    pub fn create(&mut self, name: &str, live: &ModConfig) -> Result<(), ProfileError> {
        let name = clean_name(name)?;
        if self.profiles.len() >= MAX_PROFILES {
            return Err(ProfileError::TooMany);
        }
        if self.taken(&name, None) {
            return Err(ProfileError::Exists);
        }
        self.remember(live);
        self.profiles.push(Profile {
            name,
            config: live.clone(),
        });
        self.active = self.profiles.len() - 1;
        Ok(())
    }

    pub fn rename(&mut self, index: usize, name: &str) -> Result<(), ProfileError> {
        let name = clean_name(name)?;
        if index >= self.profiles.len() {
            return Err(ProfileError::Missing);
        }
        if self.taken(&name, Some(index)) {
            return Err(ProfileError::Exists);
        }
        let old = std::mem::replace(&mut self.profiles[index].name, name.clone());
        for used in self.servers.values_mut() {
            if same_name(used, &old) {
                used.clone_from(&name);
            }
        }
        Ok(())
    }

    pub fn delete(&mut self, index: usize) -> Result<Option<ModConfig>, ProfileError> {
        if index >= self.profiles.len() {
            return Err(ProfileError::Missing);
        }
        if self.profiles.len() == 1 {
            return Err(ProfileError::LastProfile);
        }
        let removed = self.profiles.remove(index);
        self.servers
            .retain(|_, used| !same_name(used, &removed.name));
        if index == self.active {
            self.active = index.saturating_sub(1).min(self.profiles.len() - 1);
            return Ok(Some(self.profiles[self.active].config.clone()));
        }
        if index < self.active {
            self.active -= 1;
        }
        Ok(None)
    }

    /// The profile tied to this server, if any.
    pub fn for_server(&self, key: &str) -> Option<usize> {
        let name = self.servers.get(key)?;
        self.profiles.iter().position(|p| same_name(&p.name, name))
    }

    /// Ties the active profile to this server, or unties it when it already was. Returns whether it is tied now.
    pub fn toggle_server(&mut self, key: &str) -> bool {
        let active = self.active_name().to_string();
        if self
            .servers
            .get(key)
            .is_some_and(|used| same_name(used, &active))
        {
            self.servers.remove(key);
            return false;
        }
        if self.servers.len() >= MAX_SERVERS && !self.servers.contains_key(key) {
            return false;
        }
        self.servers.insert(key.to_string(), active);
        true
    }

    /// Adds a shared profile and makes it active. A taken name gets a number (`PvP 2`).
    pub fn import(
        &mut self,
        name: &str,
        config: ModConfig,
        live: &ModConfig,
    ) -> Result<String, ProfileError> {
        let name = clean_name(name)?;
        if self.profiles.len() >= MAX_PROFILES {
            return Err(ProfileError::TooMany);
        }
        let mut unique = name.clone();
        let mut n = 2;
        while self.taken(&unique, None) {
            let suffix = format!(" {n}");
            let room = MAX_NAME_CHARS - suffix.len();
            let base: String = name.chars().take(room).collect();
            unique = format!("{}{suffix}", base.trim_end());
            n += 1;
        }
        self.remember(live);
        self.profiles.push(Profile {
            name: unique.clone(),
            config,
        });
        self.active = self.profiles.len() - 1;
        Ok(unique)
    }

    fn taken(&self, name: &str, except: Option<usize>) -> bool {
        self.profiles
            .iter()
            .enumerate()
            .any(|(i, p)| Some(i) != except && same_name(&p.name, name))
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Start of a profile share code. The rest is the profile as JSON, deflated and in URL-safe base64.
pub const CODE_PREFIX: &str = "MAKO-PROFILE-1:";
/// Longest code accepted from the clipboard.
const MAX_CODE_CHARS: usize = 512 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeError {
    NotACode,
    Broken,
}

impl fmt::Display for CodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotACode => f.write_str("The clipboard holds no Mako profile code."),
            Self::Broken => f.write_str("This profile code is damaged or too large."),
        }
    }
}

/// A code another player can paste to get this profile: name, mods, settings and HUD layout. The Nick hider text
/// goes back to its default, since it may be a real name.
pub fn share_code(name: &str, config: &ModConfig) -> String {
    use base64::Engine as _;
    let mut shared = config.clone();
    shared.set_nick_text("");
    let config: Value = serde_json::from_str(&shared.to_json()).unwrap_or(Value::Null);
    let mut root = Map::new();
    root.insert("name".into(), Value::from(name));
    root.insert("config".into(), config);
    let json = Value::Object(root).to_string();
    let mut packed = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    let _ = packed.write_all(json.as_bytes());
    let bytes = packed.finish().unwrap_or_default();
    format!(
        "{CODE_PREFIX}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    )
}

/// The name and settings in a share code. Unknown mods and bad values are dropped the same way as in the settings
/// file; the decoded text is capped at the settings file limit.
pub fn read_share_code(text: &str) -> Result<(String, ModConfig), CodeError> {
    use base64::Engine as _;
    let text = text.trim();
    let body = text.strip_prefix(CODE_PREFIX).ok_or(CodeError::NotACode)?;
    if body.len() > MAX_CODE_CHARS {
        return Err(CodeError::Broken);
    }
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(body.trim_end_matches('='))
        .map_err(|_| CodeError::Broken)?;
    let mut json = String::new();
    flate2::read::DeflateDecoder::new(bytes.as_slice())
        .take(mako_mods::MAX_CONFIG_BYTES + 1)
        .read_to_string(&mut json)
        .map_err(|_| CodeError::Broken)?;
    if json.len() as u64 > mako_mods::MAX_CONFIG_BYTES {
        return Err(CodeError::Broken);
    }
    let root: Value = serde_json::from_str(&json).map_err(|_| CodeError::Broken)?;
    let name = root
        .get("name")
        .and_then(Value::as_str)
        .and_then(|name| clean_name(name).ok())
        .unwrap_or_else(|| "Shared".to_string());
    let config = root
        .get("config")
        .filter(|c| c.is_object())
        .and_then(|c| ModConfig::from_json(&c.to_string()).ok())
        .ok_or(CodeError::Broken)?;
    Ok((name, config))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use mako_mods::{Placement, SettingValue};

    use super::*;

    fn live() -> ModConfig {
        let mut config = ModConfig::default();
        config.set_enabled(mako_mods::KEYSTROKES, true);
        config.set_enabled(mako_mods::FREELOOK, true);
        config.set_enabled(mako_mods::MOTION_BLUR, true);
        config.set_placement(
            mako_mods::KEYSTROKES,
            Some(Placement {
                x: 0.5,
                y: 0.25,
                scale: 1.5,
            }),
        );
        config.set_value(mako_mods::FREELOOK, "mode", SettingValue::Choice(1));
        config
    }

    #[test]
    fn the_starting_profiles_are_default_and_low_end() {
        let store = ProfileStore::starting(&live());
        assert_eq!(
            store.names().collect::<Vec<_>>(),
            vec![DEFAULT_NAME, LOW_END_NAME]
        );
        assert_eq!(store.active_name(), DEFAULT_NAME);
        assert_eq!(store.profiles[0].config, live());
    }

    #[test]
    fn low_end_turns_off_hud_and_heavy_mods_and_keeps_the_rest() {
        let mut config = live();
        config.set_enabled(mako_mods::ARMOR_STATUS, true);
        let store = ProfileStore::starting(&config);
        let low = &store.profiles[1].config;
        assert!(low.enabled(mako_mods::FPS));
        assert!(low.enabled(mako_mods::CPS));
        assert!(!low.enabled(mako_mods::KEYSTROKES));
        assert!(!low.enabled(mako_mods::ARMOR_STATUS));
        assert!(!low.enabled(mako_mods::MOTION_BLUR));
        assert!(low.enabled(mako_mods::FREELOOK));
        assert_eq!(
            low.value(mako_mods::FREELOOK, "mode"),
            Some(SettingValue::Choice(1))
        );
        assert_eq!(
            low.placement(mako_mods::KEYSTROKES),
            config.placement(mako_mods::KEYSTROKES)
        );
    }

    #[test]
    fn the_store_round_trips_through_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mods").join("player.profiles.json");
        let mut store = ProfileStore::starting(&live());
        store.create("Practice 2", &live()).unwrap();
        store.save(Some(&path)).unwrap();
        let loaded = ProfileStore::load(Some(&path), &ModConfig::default());
        assert_eq!(loaded, store);
        assert_eq!(loaded.active_name(), "Practice 2");
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn missing_or_broken_files_fall_back_to_the_starting_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("player.profiles.json");
        let current = live();
        let starting = ProfileStore::starting(&current);
        assert_eq!(ProfileStore::load(Some(&path), &current), starting);
        assert_eq!(ProfileStore::load(None, &current), starting);
        for text in [
            "{oops",
            "[]",
            "{}",
            r#"{"profiles":[]}"#,
            r#"{"profiles":"x"}"#,
            r#"{"profiles":[1,{"name":"","config":{}},{"name":"Bad/Name","config":{}},{"name":"A"},{"name":"B","config":[1]}]}"#,
        ] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(
                ProfileStore::load(Some(&path), &current),
                starting,
                "{text}"
            );
        }
        std::fs::write(&path, vec![b'x'; MAX_FILE_BYTES as usize + 8]).unwrap();
        assert_eq!(ProfileStore::load(Some(&path), &current), starting);
    }

    #[test]
    fn bad_entries_are_skipped_and_the_rest_is_kept() {
        let text = r#"{"active":"nobody","profiles":[
            {"name":"One","config":{"mods":{"fps":{"enabled":true}}}},
            {"name":"one","config":{}},
            {"name":"Two","config":{}},
            {"name":"Three"}
        ]}"#;
        let store = ProfileStore::parse(text).unwrap();
        assert_eq!(store.names().collect::<Vec<_>>(), vec!["One", "Two"]);
        assert_eq!(store.active(), 0);
        assert!(store.profiles[0].config.enabled(mako_mods::FPS));
    }

    #[test]
    fn a_file_cannot_hold_more_than_the_maximum_profiles() {
        let entries: Vec<String> = (0..40)
            .map(|i| format!(r#"{{"name":"P{i}","config":{{}}}}"#))
            .collect();
        let text = format!(r#"{{"profiles":[{}]}}"#, entries.join(","));
        assert_eq!(ProfileStore::parse(&text).unwrap().len(), MAX_PROFILES);
    }

    #[test]
    fn names_are_validated() {
        assert_eq!(clean_name("  PvP 1-v_1 ").unwrap(), "PvP 1-v_1");
        assert_eq!(clean_name("   "), Err(ProfileError::Empty));
        assert_eq!(clean_name(""), Err(ProfileError::Empty));
        assert_eq!(
            clean_name(&"a".repeat(MAX_NAME_CHARS + 1)),
            Err(ProfileError::TooLong)
        );
        assert!(clean_name(&"a".repeat(MAX_NAME_CHARS)).is_ok());
        for bad in [
            "a/b",
            "a\\b",
            "..",
            "a\tb",
            "caf\u{e9}",
            "a\u{202e}b",
            "a.b",
        ] {
            assert_eq!(clean_name(bad), Err(ProfileError::BadCharacter), "{bad}");
        }
    }

    #[test]
    fn switching_keeps_the_edits_of_the_profile_you_leave() {
        let mut store = ProfileStore::starting(&ModConfig::default());
        let mut edited = ModConfig::default();
        edited.set_enabled(mako_mods::COMPASS, true);
        let applied = store.switch(1, &edited).unwrap();
        assert_eq!(store.active_name(), LOW_END_NAME);
        assert!(!applied.enabled(mako_mods::COMPASS));
        assert!(applied.enabled(mako_mods::FPS));
        let back = store.switch(0, &applied).unwrap();
        assert!(back.enabled(mako_mods::COMPASS));
        assert!(store.switch(9, &back).is_none());
        assert_eq!(store.active(), 0);
    }

    #[test]
    fn a_new_profile_is_a_copy_of_the_current_settings_and_becomes_active() {
        let mut store = ProfileStore::starting(&ModConfig::default());
        let current = live();
        store.create("Mine", &current).unwrap();
        assert_eq!(store.active_name(), "Mine");
        assert_eq!(store.profiles[2].config, current);
        assert_eq!(store.profiles[0].config, current);
        assert_eq!(store.create("mine", &current), Err(ProfileError::Exists));
        assert_eq!(store.create("", &current), Err(ProfileError::Empty));
        assert_eq!(store.len(), 3);
    }

    #[test]
    fn the_profile_count_is_limited() {
        let mut store = ProfileStore::starting(&ModConfig::default());
        let current = ModConfig::default();
        for i in store.len()..MAX_PROFILES {
            store.create(&format!("P{i}"), &current).unwrap();
        }
        assert_eq!(store.create("More", &current), Err(ProfileError::TooMany));
    }

    #[test]
    fn rename_checks_the_name_and_allows_a_change_of_case() {
        let mut store = ProfileStore::starting(&ModConfig::default());
        assert_eq!(store.rename(0, LOW_END_NAME), Err(ProfileError::Exists));
        assert_eq!(store.rename(0, "a/b"), Err(ProfileError::BadCharacter));
        assert_eq!(store.rename(7, "Fine"), Err(ProfileError::Missing));
        store.rename(0, "default").unwrap();
        assert_eq!(store.name(0), Some("default"));
        store.rename(1, "Potato").unwrap();
        assert_eq!(store.name(1), Some("Potato"));
    }

    #[test]
    fn the_last_profile_cannot_be_deleted() {
        let mut store = ProfileStore::starting(&ModConfig::default());
        assert_eq!(store.delete(5), Err(ProfileError::Missing));
        store.delete(1).unwrap();
        assert_eq!(store.len(), 1);
        assert_eq!(store.delete(0), Err(ProfileError::LastProfile));
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn deleting_keeps_the_active_profile_valid() {
        let current = ModConfig::default();
        let mut store = ProfileStore::starting(&current);
        store.create("Three", &current).unwrap();
        assert_eq!(store.active(), 2);
        assert!(store.delete(0).unwrap().is_none());
        assert_eq!(store.active_name(), "Three");
        let applied = store.delete(1).unwrap();
        assert!(applied.is_some());
        assert_eq!(store.active_name(), LOW_END_NAME);
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn deleting_the_first_active_profile_moves_to_the_next_one() {
        let mut store = ProfileStore::starting(&ModConfig::default());
        assert!(store.delete(0).unwrap().is_some());
        assert_eq!(store.active_name(), LOW_END_NAME);
    }

    #[test]
    fn a_share_code_carries_the_name_and_settings_but_not_the_nick() {
        let mut config = live();
        config.set_nick_text("RealName");
        let code = share_code("PvP", &config);
        assert!(code.starts_with(CODE_PREFIX));
        assert!(code.len() < 4000, "{} characters", code.len());
        let (name, read) = read_share_code(&format!("  {code}\n")).unwrap();
        assert_eq!(name, "PvP");
        let default_nick = ModConfig::default().nick_text().to_string();
        assert_eq!(read.nick_text(), default_nick);
        assert!(!code.contains("RealName"));
        config.set_nick_text("");
        assert_eq!(read, config);
    }

    #[test]
    fn broken_or_foreign_codes_are_refused() {
        assert_eq!(read_share_code("hello").unwrap_err(), CodeError::NotACode);
        assert_eq!(
            read_share_code(&format!("{CODE_PREFIX}!!!")).unwrap_err(),
            CodeError::Broken
        );
        let code = share_code("PvP", &live());
        let cut = &code[..code.len() - 10];
        assert!(read_share_code(cut).is_err());
        use base64::Engine as _;
        let mut bomb = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
        bomb.write_all(&vec![b' '; 300 * 1024]).unwrap();
        let bomb = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bomb.finish().unwrap());
        assert_eq!(
            read_share_code(&format!("{CODE_PREFIX}{bomb}")).unwrap_err(),
            CodeError::Broken
        );
    }

    #[test]
    fn an_imported_profile_gets_a_free_name_and_becomes_active() {
        let current = live();
        let mut store = ProfileStore::starting(&current);
        let name = store
            .import("Default", ModConfig::default(), &current)
            .unwrap();
        assert_eq!(name, "Default 2");
        assert_eq!(store.active_name(), "Default 2");
        let long = "A".repeat(MAX_NAME_CHARS);
        store.import(&long, ModConfig::default(), &current).unwrap();
        let again = store.import(&long, ModConfig::default(), &current).unwrap();
        assert_eq!(again.chars().count(), MAX_NAME_CHARS);
        assert!(again.ends_with(" 2"));
    }

    #[test]
    fn servers_are_keyed_by_host_and_port() {
        assert_eq!(
            server_key("Mc.Hypixel.net").as_deref(),
            Some("mc.hypixel.net")
        );
        assert_eq!(
            server_key("mc.hypixel.net.:25565").as_deref(),
            Some("mc.hypixel.net")
        );
        assert_eq!(
            server_key("play.example.org:25570").as_deref(),
            Some("play.example.org:25570")
        );
        assert_eq!(server_key("127.0.0.1:25565").as_deref(), Some("127.0.0.1"));
        assert_eq!(server_key("bad host"), None);
        assert_eq!(server_key("host:notaport"), None);
        assert_eq!(server_key(""), None);
    }

    #[test]
    fn a_server_follows_its_profile_through_rename_delete_and_saving() {
        let current = live();
        let mut store = ProfileStore::starting(&current);
        store.switch(1, &current);
        assert!(store.toggle_server("mc.hypixel.net"));
        assert_eq!(store.for_server("mc.hypixel.net"), Some(1));
        store.rename(1, "Bedwars").unwrap();
        assert_eq!(store.for_server("mc.hypixel.net"), Some(1));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.json");
        store.save(Some(&path)).unwrap();
        let loaded = ProfileStore::load(Some(&path), &current);
        assert_eq!(loaded.for_server("mc.hypixel.net"), Some(1));
        assert!(!store.toggle_server("mc.hypixel.net"));
        assert_eq!(store.for_server("mc.hypixel.net"), None);
        assert!(store.toggle_server("mc.hypixel.net"));
        store.delete(1).unwrap();
        assert_eq!(store.for_server("mc.hypixel.net"), None);
    }
}
