use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    /// reasoning effort: low | medium | high
    pub effort: String,
    pub ctx: u32,
    pub threads: u32,
    pub temp: f32,
    /// on | off | auto
    pub reasoning: String,
    /// on | off | auto
    pub color: String,
    /// name of the last model launched (menu preselects it)
    #[serde(default)]
    pub last_model: String,
    /// chat: lines moved per mouse-wheel tick (1-10)
    pub scroll_lines: u32,
    /// check the source repo for a newer version on start: on | off
    pub update_check: String,
    /// version the user chose to skip in the update popup
    pub skip_version: String,
    /// active profile (folder name under profiles/)
    pub profile: String,
    /// launch command chosen in setup (symlink in ~/.local/bin)
    pub alias: String,
    /// first-run setup finished
    pub setup_done: bool,
    /// live thinking preview while the model reasons: mini | medium | off
    pub think_preview: String,
    /// art next to the logo: compact (close to the logo height) | large
    pub art_size: String,
    /// thinking-token limit for effort "low"
    pub budget_low: u32,
    /// thinking-token limit for effort "medium" ("high" = no limit)
    pub budget_medium: u32,
    /// send a short sheet about this PC (OS, CPU, GPU, RAM…) to the models
    pub pc_info: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            effort: "medium".into(),
            ctx: 16384,
            threads: 16,
            temp: 0.7,
            reasoning: "auto".into(),
            color: "on".into(),
            last_model: String::new(),
            scroll_lines: 3,
            update_check: "on".into(),
            skip_version: String::new(),
            profile: String::new(),
            alias: String::new(),
            setup_done: false,
            think_preview: "mini".into(),
            art_size: "compact".into(),
            budget_low: 1024,
            budget_medium: 8192,
            pc_info: true,
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        crate::paths::config_dir().join("config.toml")
    }

    pub fn load() -> Config {
        let p = Config::path();
        match std::fs::read_to_string(&p) {
            Ok(s) => toml::from_str(&s).unwrap_or_default(),
            Err(_) => {
                let c = Config::default();
                c.save();
                c
            }
        }
    }

    pub fn save(&self) {
        let p = Config::path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = toml::to_string_pretty(self) {
            let _ = std::fs::write(&p, s);
        }
        // chat settings also live in the active profile
        if !self.profile.is_empty() {
            if let Some(mut prof) = crate::profile::load(&self.profile) {
                let st = crate::profile::Settings::from_cfg(self);
                if prof.settings != st {
                    prof.settings = st;
                    let _ = crate::profile::save(&self.profile, &prof);
                }
            }
        }
    }
}
