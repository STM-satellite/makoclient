use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};
use mako_import::HintState;
use serde::{Deserialize, Serialize};

use crate::account::DEV_BUILD;
use crate::mods::{self, ModKey};
use crate::quick_setup::Mode;
use crate::servers;
use crate::update::Channel;
use crate::versions;

const MAX_CONFIG_BYTES: u64 = 65536;
pub const CRASH_LIMIT: u8 = 2;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GraphicsApi {
    Dx12,
    Vulkan,
    Gl,
}

impl GraphicsApi {
    pub const fn offered() -> &'static [Self] {
        if cfg!(windows) {
            &[Self::Dx12, Self::Vulkan]
        } else {
            &[Self::Vulkan, Self::Gl]
        }
    }

    pub fn flag(self) -> &'static str {
        match self {
            Self::Dx12 => "dx12",
            Self::Vulkan => "vulkan",
            Self::Gl => "gl",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Dx12 => "DirectX 12",
            Self::Vulkan => "Vulkan",
            Self::Gl => "OpenGL",
        }
    }

    /// The API to try after this one keeps crashing; the first offered one is what automatic starts with.
    fn after(self) -> Self {
        let offered = Self::offered();
        let at = offered.iter().position(|&api| api == self);
        offered[at.map_or(0, |at| (at + 1) % offered.len())]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Recovery {
    pub safe_mode: bool,
    pub api_dropped: bool,
    /// Safe mode crashed too: the next start uses this graphics API.
    pub next_api: Option<GraphicsApi>,
}

impl Recovery {
    /// What the launcher tells the player.
    pub fn warning(self) -> Option<String> {
        if let Some(api) = self.next_api {
            return Some(format!(
                "The game crashed in safe mode too, so the next start uses {}. If it works, press Turn them back on: Mako keeps {} for you. Updating your graphics driver may help as well.",
                api.label(),
                api.label()
            ));
        }
        if !self.safe_mode {
            return None;
        }
        let mut warning = String::from(
            "The game crashed twice in a row, so Mako is in safe mode. All mods are off and graphics are on default settings. Nothing was deleted.",
        );
        if self.api_dropped {
            warning.push_str(" The graphics API is back on automatic.");
        }
        warning.push_str(" Press Turn them back on when you are ready.");
        Some(warning)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Preferences {
    pub player_name: String,
    pub checker: bool,
    pub auto_update: bool,
    pub update_channel: Channel,
    pub game_version: String,
    pub enabled_mods: Vec<ModKey>,
    pub analytics: Option<bool>,
    /// The consent text version the analytics answer was given for; an older answer is asked again.
    pub analytics_version: u32,
    pub crash_reports: bool,
    /// The anonymous daily player count: on unless the player turns it off.
    pub daily_count: bool,
    pub graphics_api: Option<GraphicsApi>,
    #[serde(alias = "graphics_failures")]
    pub failed_sessions: u8,
    pub safe_mode: bool,
    pub quick_setup_offered: bool,
    pub quick_setup_mode: Mode,
    pub import_hint: HintState,
    pub start_server: Option<String>,
    pub keep_open: bool,
    pub vertical_sync: bool,
    /// The installed launcher theme (a file name in the `themes` folder), or `None` for the default look.
    pub launcher_theme: Option<String>,
    /// Light launcher: no animated scene, particles or video, to save CPU and battery.
    pub light_launcher: bool,
    /// Colours of the launcher follow the theme the game uses.
    pub match_game_theme: bool,
    /// Volume of the theme's interface sounds, 0 to 100.
    pub sound_volume: u8,
}

pub const MAX_SOUND_VOLUME: u8 = 100;

/// Version 2 added the exact system, the speed settings and slow frame counts to the usage statistics.
pub const ANALYTICS_VERSION: u32 = 2;

impl Default for Preferences {
    fn default() -> Self {
        Self {
            player_name: "MakoDev".into(),
            checker: false,
            auto_update: true,
            update_channel: Channel::Stable,
            game_version: versions::DEFAULT.into(),
            enabled_mods: Vec::new(),
            analytics: None,
            analytics_version: 0,
            crash_reports: true,
            daily_count: true,
            graphics_api: None,
            failed_sessions: 0,
            safe_mode: false,
            quick_setup_offered: false,
            quick_setup_mode: Mode::default(),
            import_hint: HintState::Open,
            start_server: None,
            keep_open: false,
            vertical_sync: true,
            launcher_theme: None,
            light_launcher: false,
            match_game_theme: false,
            sound_volume: 60,
        }
    }
}

impl Preferences {
    pub fn analytics_allowed(&self) -> bool {
        self.analytics == Some(true) && self.analytics_version >= ANALYTICS_VERSION
    }

    pub fn analytics_unanswered(&self) -> bool {
        self.analytics.is_none() || (self.analytics == Some(true) && !self.analytics_allowed())
    }

    pub fn answer_analytics(&mut self, share: bool) {
        self.analytics = Some(share);
        self.analytics_version = ANALYTICS_VERSION;
    }

    pub fn validate(&self) -> Result<()> {
        if !(3..=16).contains(&self.player_name.len())
            || !self
                .player_name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            bail!("Player name must use 3–16 letters, numbers or underscores.");
        }
        if versions::playable(&self.game_version).is_none() {
            bail!("Choose an available Minecraft version.");
        }
        if self
            .start_server
            .as_deref()
            .is_some_and(|address| !servers::valid_address(address))
        {
            bail!("That server address is not valid.");
        }
        if self.sound_volume > MAX_SOUND_VOLUME {
            bail!("The sound volume must be between 0 and 100.");
        }
        for (index, key) in self.enabled_mods.iter().enumerate() {
            if !mods::usable(key) || self.enabled_mods[..index].contains(key) {
                bail!("Mods are not available yet.");
            }
        }
        if self
            .graphics_api
            .is_some_and(|api| !GraphicsApi::offered().contains(&api))
        {
            bail!("This graphics API is not available on this system.");
        }
        Ok(())
    }

    /// Counts how the game ended. A game that stopped because the Minecraft files are missing did not crash:
    /// safe mode would not bring them back.
    pub fn record_exit(&mut self, failed: bool, exit_code: Option<i32>) -> Recovery {
        if exit_code == Some(mako_assets::MISSING_FILES_EXIT_CODE) {
            return Recovery::default();
        }
        self.record_session(failed)
    }

    pub fn record_session(&mut self, failed: bool) -> Recovery {
        if !failed {
            self.failed_sessions = 0;
            return Recovery::default();
        }
        if self.safe_mode {
            // Mods and settings are ruled out, so what is left is the graphics API and its driver.
            let api = self.graphics_api.unwrap_or(GraphicsApi::offered()[0]);
            self.graphics_api = Some(api.after());
            return Recovery {
                next_api: self.graphics_api,
                ..Recovery::default()
            };
        }
        self.failed_sessions = self.failed_sessions.saturating_add(1);
        if self.failed_sessions < CRASH_LIMIT {
            return Recovery::default();
        }
        self.failed_sessions = 0;
        self.safe_mode = true;
        Recovery {
            safe_mode: true,
            api_dropped: self.graphics_api.take().is_some(),
            next_api: None,
        }
    }

    pub fn leave_safe_mode(&mut self) {
        self.safe_mode = false;
        self.failed_sessions = 0;
    }

    pub fn keep_dev_only(&mut self, dev_build: bool) {
        if !dev_build {
            self.checker = false;
        }
    }

    fn settle(&mut self) {
        self.keep_dev_only(DEV_BUILD);
        if versions::playable(&self.game_version).is_none() {
            self.game_version = versions::DEFAULT.into();
        }
        self.start_server = self
            .start_server
            .take()
            .filter(|address| servers::valid_address(address));
        let mut kept: Vec<ModKey> = Vec::new();
        for key in std::mem::take(&mut self.enabled_mods) {
            if mods::usable(&key) && !kept.contains(&key) {
                kept.push(key);
            }
        }
        self.enabled_mods = kept;
        if self
            .graphics_api
            .is_some_and(|api| !GraphicsApi::offered().contains(&api))
        {
            self.graphics_api = None;
        }
    }
}
pub fn load(path: &Path) -> Result<Preferences> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        bail!("Preferences file is too large.");
    }
    let mut preferences: Preferences =
        serde_json::from_slice(&bytes).context("Preferences file is not valid JSON.")?;
    preferences.settle();
    preferences.validate()?;
    Ok(preferences)
}

pub fn save(path: &Path, preferences: &Preferences) -> Result<()> {
    preferences.validate()?;
    let bytes = serde_json::to_vec_pretty(preferences)?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        bail!("Preferences file is too large.");
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).context("Could not create launcher preferences folder.")?;
    }
    let temporary = path.with_extension("tmp");
    let mut file = File::create(&temporary).context("Could not save launcher preferences.")?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .context("Could not save launcher preferences.")?;
    drop(file);
    fs::rename(temporary, path).context("Could not replace launcher preferences.")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_volume_defaults_to_60_and_stops_at_100() {
        let mut preferences = Preferences::default();
        assert_eq!(preferences.sound_volume, 60);
        assert!(!preferences.match_game_theme);
        preferences.sound_volume = 100;
        assert!(preferences.validate().is_ok());
        preferences.sound_volume = 101;
        assert!(preferences.validate().is_err());
    }

    #[test]
    fn rejects_invalid_names_versions_and_mods() {
        let mut preferences = Preferences::default();
        for name in ["ab", "a name", "--help", "abcdefghijklmnopq", "Žralok"] {
            preferences.player_name = name.into();
            assert!(preferences.validate().is_err(), "{name}");
        }
        preferences.player_name = "Jan_1k".into();
        assert!(preferences.validate().is_ok());
        for version in ["1.21.10", "--connect", "", "1.8"] {
            preferences.game_version = version.into();
            assert!(preferences.validate().is_err(), "{version}");
        }
        preferences.game_version = "1.21.11".into();
        assert_eq!(preferences.validate().is_ok(), DEV_BUILD);
        preferences.game_version = "1.8.9".into();
        preferences.enabled_mods = vec![ModKey {
            source: mods::Source::Builtin,
            id: "keystrokes".into(),
        }];
        assert!(preferences.validate().is_err());
    }

    #[test]
    fn start_server_is_validated_and_settled() {
        let mut preferences = Preferences {
            start_server: Some("mc.example.org:25570".into()),
            ..Preferences::default()
        };
        assert!(preferences.validate().is_ok());
        preferences.start_server = Some("--headless".into());
        assert!(preferences.validate().is_err());
        preferences.settle();
        assert_eq!(preferences.start_server, None);
    }

    #[test]
    fn old_files_with_servers_still_load() -> Result<()> {
        let directory =
            std::env::temp_dir().join(format!("mako-old-servers-{}", std::process::id()));
        let path = directory.join("preferences.json");
        fs::create_dir_all(&directory)?;
        fs::write(
            &path,
            r#"{"player_name":"Jan1k","vsync":false,"servers":[{"name":"Local test server","address":"localhost:25570"},{"name":"x","address":"--bad"}]}"#,
        )?;
        let loaded = load(&path)?;
        assert_eq!(loaded.player_name, "Jan1k");
        assert_eq!(loaded.game_version, "1.8.9");
        assert!(loaded.enabled_mods.is_empty());
        save(&path, &loaded)?;
        let saved = fs::read_to_string(&path)?;
        assert!(!saved.contains("servers"));
        assert!(!saved.contains("vsync"));
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn unknown_versions_and_mods_fall_back_on_load() -> Result<()> {
        let directory = std::env::temp_dir().join(format!("mako-settle-{}", std::process::id()));
        let path = directory.join("preferences.json");
        fs::create_dir_all(&directory)?;
        fs::write(
            &path,
            r#"{"game_version":"1.21.10","enabled_mods":[{"source":"peakstone","id":"x"},{"source":"builtin","id":"cps"}]}"#,
        )?;
        let loaded = load(&path)?;
        assert_eq!(loaded.game_version, "1.8.9");
        assert!(loaded.enabled_mods.is_empty());
        fs::write(
            &path,
            r#"{"enabled_mods":[{"source":"curseforge","id":"x"}]}"#,
        )?;
        assert!(load(&path).is_err());
        fs::remove_dir_all(directory)?;
        Ok(())
    }
    #[test]
    fn preferences_round_trip_and_replace_without_accepting_corrupt_data() -> Result<()> {
        let directory =
            std::env::temp_dir().join(format!("mako-preferences-{}", std::process::id()));
        let path = directory.join("preferences.json");
        let mut preferences = Preferences::default();
        save(&path, &preferences)?;
        assert_eq!(load(&path)?, preferences);
        preferences.player_name = "Jan1k".into();
        save(&path, &preferences)?;
        assert_eq!(load(&path)?, preferences);
        let mut invalid = preferences.clone();
        invalid.player_name = "bad name".into();
        assert!(save(&path, &invalid).is_err());
        assert_eq!(load(&path)?, preferences);
        fs::write(&path, b"{")?;
        assert!(load(&path).is_err());
        fs::write(&path, vec![b' '; MAX_CONFIG_BYTES as usize + 1])?;
        assert!(load(&path).is_err());
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn automatic_updates_default_on_and_persist() -> Result<()> {
        assert!(Preferences::default().auto_update);
        let old: Preferences = serde_json::from_str(r#"{"player_name":"Jan1k"}"#)?;
        assert!(old.auto_update);
        assert_eq!(old.update_channel, Channel::Stable);
        let beta: Preferences = serde_json::from_str(r#"{"update_channel":"experimental"}"#)?;
        assert_eq!(beta.update_channel, Channel::Experimental);
        assert!(serde_json::from_str::<Preferences>(r#"{"update_channel":"nightly"}"#).is_err());
        let directory =
            std::env::temp_dir().join(format!("mako-auto-update-{}", std::process::id()));
        let path = directory.join("preferences.json");
        let preferences = Preferences {
            auto_update: false,
            ..Preferences::default()
        };
        save(&path, &preferences)?;
        assert!(!load(&path)?.auto_update);
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn checker_textures_are_dev_only() -> Result<()> {
        let mut normal = Preferences {
            checker: true,
            ..Preferences::default()
        };
        normal.keep_dev_only(false);
        assert!(!normal.checker);
        let mut dev = Preferences {
            checker: true,
            ..Preferences::default()
        };
        dev.keep_dev_only(true);
        assert!(dev.checker);
        let directory = std::env::temp_dir().join(format!("mako-checker-{}", std::process::id()));
        let path = directory.join("preferences.json");
        fs::create_dir_all(&directory)?;
        fs::write(&path, r#"{"player_name":"Jan1k","checker":true}"#)?;
        assert_eq!(load(&path)?.checker, DEV_BUILD);
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn two_crashes_in_a_row_enter_safe_mode_and_drop_the_graphics_api() {
        let api = GraphicsApi::offered()[0];
        let mut preferences = Preferences {
            graphics_api: Some(api),
            ..Preferences::default()
        };
        assert_eq!(preferences.record_session(true), Recovery::default());
        assert_eq!(preferences.record_session(false), Recovery::default());
        assert_eq!(preferences.failed_sessions, 0);
        assert_eq!(preferences.record_session(true), Recovery::default());
        assert_eq!(
            preferences.record_session(true),
            Recovery {
                safe_mode: true,
                api_dropped: true,
                next_api: None
            }
        );
        assert!(preferences.safe_mode);
        assert_eq!(preferences.graphics_api, None);
        assert_eq!(preferences.failed_sessions, 0);
    }

    #[test]
    fn safe_mode_counts_crashes_without_a_graphics_api_and_keeps_mods() {
        let mods = vec![ModKey {
            source: mods::Source::Builtin,
            id: "keystrokes".into(),
        }];
        let mut preferences = Preferences {
            enabled_mods: mods.clone(),
            ..Preferences::default()
        };
        assert_eq!(preferences.record_session(true), Recovery::default());
        assert_eq!(
            preferences.record_session(true),
            Recovery {
                safe_mode: true,
                api_dropped: false,
                next_api: None
            }
        );
        assert_eq!(preferences.enabled_mods, mods);
    }

    #[test]
    fn a_crash_in_safe_mode_moves_to_the_other_graphics_api_which_stays() {
        let [first, second] = GraphicsApi::offered() else {
            panic!("two graphics APIs are offered");
        };
        let mut preferences = Preferences::default();
        preferences.record_session(true);
        preferences.record_session(true);
        assert!(preferences.safe_mode);
        assert_eq!(preferences.graphics_api, None);
        let recovery = preferences.record_session(true);
        assert_eq!(recovery.next_api, Some(*second));
        assert!(recovery.warning().unwrap().contains(second.label()));
        assert_eq!(preferences.graphics_api, Some(*second));
        assert_eq!(preferences.record_session(false), Recovery::default());
        preferences.leave_safe_mode();
        assert_eq!(preferences.graphics_api, Some(*second));
        preferences.safe_mode = true;
        assert_eq!(preferences.record_session(true).next_api, Some(*first));
    }

    #[test]
    fn missing_game_files_never_count_as_a_crash() {
        let mut preferences = Preferences::default();
        let missing = Some(mako_assets::MISSING_FILES_EXIT_CODE);
        preferences.record_exit(true, Some(101));
        assert_eq!(preferences.record_exit(true, missing), Recovery::default());
        assert_eq!(preferences.record_exit(true, missing), Recovery::default());
        assert!(!preferences.safe_mode);
        assert!(preferences.record_exit(true, Some(101)).safe_mode);
    }

    #[test]
    fn a_clean_exit_resets_the_count_and_safe_mode_stays_until_left() {
        let mut preferences = Preferences::default();
        preferences.record_session(true);
        preferences.record_session(false);
        assert_eq!(preferences.failed_sessions, 0);
        assert!(!preferences.safe_mode);
        preferences.record_session(true);
        preferences.record_session(true);
        assert!(preferences.safe_mode);
        // Another crash does not enter safe mode again.
        assert!(!preferences.record_session(true).safe_mode);
        assert_eq!(preferences.record_session(false), Recovery::default());
        assert!(preferences.safe_mode);
        preferences.leave_safe_mode();
        assert!(!preferences.safe_mode);
        assert_eq!(preferences.failed_sessions, 0);
    }

    #[test]
    fn old_preference_files_keep_their_crash_count() -> Result<()> {
        let old: Preferences = serde_json::from_str(r#"{"graphics_failures":1}"#)?;
        assert_eq!(old.failed_sessions, 1);
        assert!(!old.safe_mode);
        Ok(())
    }

    #[test]
    fn graphics_apis_from_other_systems_fall_back_to_automatic() -> Result<()> {
        let foreign = if cfg!(windows) { "gl" } else { "dx12" };
        let mut preferences = Preferences {
            graphics_api: serde_json::from_str(&format!("\"{foreign}\""))?,
            ..Preferences::default()
        };
        assert!(preferences.validate().is_err());
        preferences.settle();
        assert_eq!(preferences.graphics_api, None);
        let old: Preferences = serde_json::from_str(r#"{"player_name":"Jan1k"}"#)?;
        assert_eq!(old.graphics_api, None);
        assert!(serde_json::from_str::<Preferences>(r#"{"graphics_api":"metal"}"#).is_err());
        Ok(())
    }

    #[test]
    fn an_old_usage_statistics_consent_is_asked_again_once() -> Result<()> {
        let old: Preferences = serde_json::from_str(r#"{"analytics":true}"#)?;
        assert_eq!(old.analytics_version, 0);
        assert!(!old.analytics_allowed());
        assert!(old.analytics_unanswered());
        let mut answered = old.clone();
        answered.answer_analytics(true);
        assert!(answered.analytics_allowed());
        assert!(!answered.analytics_unanswered());
        let declined: Preferences = serde_json::from_str(r#"{"analytics":false}"#)?;
        assert!(!declined.analytics_unanswered());
        assert!(Preferences::default().analytics_unanswered());
        Ok(())
    }

    #[test]
    fn privacy_choices_default_to_unasked_and_crash_reports_on() -> Result<()> {
        let defaults = Preferences::default();
        assert_eq!(defaults.analytics, None);
        assert!(defaults.crash_reports);
        assert!(defaults.daily_count);
        let old: Preferences = serde_json::from_str(r#"{"player_name":"Jan1k"}"#)?;
        assert_eq!(old.analytics, None);
        assert!(old.crash_reports);
        assert!(old.daily_count);
        let directory = std::env::temp_dir().join(format!("mako-privacy-{}", std::process::id()));
        let path = directory.join("preferences.json");
        for analytics in [Some(true), Some(false), None] {
            let preferences = Preferences {
                analytics,
                crash_reports: false,
                daily_count: false,
                ..Preferences::default()
            };
            save(&path, &preferences)?;
            let loaded = load(&path)?;
            assert_eq!(loaded.analytics, analytics);
            assert!(!loaded.crash_reports);
            assert!(!loaded.daily_count);
        }
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn import_hint_defaults_open_and_persists() -> Result<()> {
        let old: Preferences = serde_json::from_str(r#"{"player_name":"Jan1k"}"#)?;
        assert_eq!(old.import_hint, HintState::Open);
        assert!(serde_json::from_str::<Preferences>(r#"{"import_hint":"later"}"#).is_err());
        let directory =
            std::env::temp_dir().join(format!("mako-import-hint-{}", std::process::id()));
        let path = directory.join("preferences.json");
        for import_hint in [HintState::Dismissed, HintState::Imported] {
            let preferences = Preferences {
                import_hint,
                ..Preferences::default()
            };
            save(&path, &preferences)?;
            assert_eq!(load(&path)?.import_hint, import_hint);
        }
        assert!(fs::read_to_string(&path)?.contains(r#""import_hint": "imported""#));
        fs::remove_dir_all(directory)?;
        Ok(())
    }
}
