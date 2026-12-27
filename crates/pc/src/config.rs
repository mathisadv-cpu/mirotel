use mirotel_core::StreamSettings;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub stream: StreamSettings,
    pub auto_update: bool,
    pub always_on_top: bool,
    pub show_stats: bool,
    pub fit_window: bool,
    /// Rotation manuelle, en quarts de tour.
    pub quarter_turns: i32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            stream: StreamSettings::default(),
            auto_update: true,
            always_on_top: false,
            show_stats: false,
            fit_window: true,
            quarter_turns: 0,
        }
    }
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("MiroTel").join("config.json"))
}

impl Config {
    pub fn load() -> Self {
        let mut c: Self = path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        c.stream = c.stream.sanitized();
        c.quarter_turns = c.quarter_turns.rem_euclid(4);
        c
    }

    pub fn save(&self) {
        if let Some(p) = path() {
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            let _ = std::fs::write(p, serde_json::to_vec_pretty(self).unwrap());
        }
    }
}
