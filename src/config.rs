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
    /// permission mode: plan | ask | auto | full (full is saved as auto)
    pub mode: String,
    /// chat memory: off (nothing sent or saved) | ask (popup first) | auto
    pub memory: String,
    /// shell for the shell tool: empty = $SHELL, else the path given
    pub shell: String,
    /// tool names that always ask first, even in full mode
    pub always_ask: Vec<String>,
    /// skills (by folder name) the model may load by itself; none by default
    pub skills_auto: Vec<String>,
    /// tool rounds per task before the model is asked to wrap up (0 = no limit)
    pub max_steps: u32,
    /// set when config.toml exists but does not parse: the defaults are used
    /// for this run only and the file is never overwritten (not saved)
    #[serde(skip)]
    pub load_err: Option<String>,
}

fn default_mode() -> String {
    "plan".into()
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
            mode: default_mode(),
            memory: "off".into(),
            shell: String::new(),
            always_ask: Vec::new(),
            skills_auto: Vec::new(),
            max_steps: 30,
            load_err: None,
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
            // a file that does not parse is NEVER overwritten (like models.toml)
            Ok(s) => toml::from_str(&s).unwrap_or_else(|e: toml::de::Error| Config {
                load_err: Some(e.message().trim().replace('\n', ", ")),
                ..Config::default()
            }),
            Err(_) => {
                let c = Config::default();
                c.save();
                c
            }
        }
    }

    pub fn save(&self) {
        if self.load_err.is_some() {
            return; // broken config.toml: keep the user's file as it is
        }
        let p = Config::path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = toml::to_string_pretty(self) {
            let _ = crate::paths::write_atomic(&p, s.as_bytes());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_config_is_never_overwritten() {
        crate::paths::use_test_root("badcfg");
        let p = Config::path();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "effort = [broken").unwrap();
        let c = Config::load();
        assert!(c.load_err.is_some());
        c.save();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "effort = [broken");
    }

    #[test]
    fn good_config_saves() {
        crate::paths::use_test_root("goodcfg");
        let mut c = Config::load(); // missing: defaults written
        assert!(c.load_err.is_none());
        c.effort = "high".into();
        c.save();
        assert_eq!(Config::load().effort, "high");
        let dir = Config::path().parent().unwrap().to_path_buf();
        assert!(std::fs::read_dir(dir).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".tmp")));
    }
}
