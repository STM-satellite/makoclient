use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};
use mako_auth::GameSession;
use mako_protocol::client::ClientSettingsConfig;
use mako_protocol::play::server_ui::TitleAction;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub explicit_port: bool,
    pub name: String,
    pub session: Option<GameSession>,
    pub view_distance: Option<u8>,
    pub client_settings: Option<ClientSettingsConfig>,
    pub record_packets: bool,
}

impl Target {
    pub fn parse(address: &str, name: &str) -> Result<Self> {
        let (host, port) =
            mako_protocol::resolve::split_address(address).context("invalid server address")?;
        Ok(Self {
            host,
            port: port.unwrap_or(mako_protocol::resolve::DEFAULT_PORT),
            explicit_port: port.is_some(),
            name: name.to_string(),
            session: None,
            view_distance: None,
            client_settings: None,
            record_packets: false,
        })
    }

    pub fn with_session(mut self, session: Option<GameSession>) -> Self {
        if let Some(session) = &session {
            self.name.clone_from(&session.name);
        }
        self.session = session;
        self
    }
}

pub fn recording_file(host: &str, port: u16, suffix: &str) -> Option<PathBuf> {
    let dir = mako_mods::config_dir()?.join("recordings");
    let stamp = crate::screenshot::file_stem(SystemTime::now());
    Some(free_recording_path(&dir, host, port, &stamp, suffix))
}

fn free_recording_path(dir: &Path, host: &str, port: u16, stamp: &str, suffix: &str) -> PathBuf {
    let server: String = format!("{host}-{port}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let mut path = dir.join(format!("{server}-{stamp}{suffix}.makorec"));
    for n in 1..100 {
        if !path.exists() {
            break;
        }
        path = dir.join(format!("{server}-{stamp}{suffix}_{n}.makorec"));
    }
    path
}

pub fn parse_uuid(text: &str) -> Option<u128> {
    let hex: String = text.chars().filter(|&c| c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    u128::from_str_radix(&hex, 16).ok()
}

#[derive(Debug, Clone, PartialEq)]
pub enum UiEvent {
    Title(TitleAction),
    ActionBar(String),
    RainbowActionBar(String),
    TabHeaderFooter {
        header: String,
        footer: String,
    },
    BossData {
        id: i32,
        name: Option<String>,
        health: Option<f32>,
    },
}

#[cfg(test)]
mod recording_tests {
    use super::*;

    #[test]
    fn the_name_carries_the_server_and_the_version() {
        let path = free_recording_path(Path::new("x"), "mc/example", 25565, "now", "-1.21.11");
        assert_eq!(
            path,
            Path::new("x").join("mc_example-25565-now-1.21.11.makorec")
        );
    }
}
