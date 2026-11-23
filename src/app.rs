use crate::config::Config;
use crate::model::Model;
use crate::stats;

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Screen {
    Menu,
    Settings,
    Stats,
}

pub struct StatsCache {
    pub gpus: Vec<stats::Gpu>,
    pub servers: Vec<(String, String)>,
    pub sizes: Vec<(String, String, bool)>, // (label, size, exists)
}

pub struct App {
    pub cfg: Config,
    pub models: Vec<Model>,
    pub screen: Screen,
    pub menu_idx: usize,
    pub settings_idx: usize,
    pub stats: Option<StatsCache>,
    pub status: String,
    pub launch: Option<usize>,
    pub quit: bool,
}

pub const SETTINGS_FIELDS: usize = 6;

impl App {
    pub fn new() -> Self {
        let models = crate::model::registry();
        App {
            cfg: Config::load(),
            models,
            screen: Screen::Menu,
            menu_idx: 0,
            settings_idx: 0,
            stats: None,
            status: String::new(),
            launch: None,
            quit: false,
        }
    }

    /// Total selectable rows in the main menu: models + Settings, Stats, Quit.
    pub fn menu_len(&self) -> usize {
        self.models.len() + 3
    }

    pub fn menu_down(&mut self) {
        let n = self.menu_len();
        self.menu_idx = (self.menu_idx + 1) % n;
    }
    pub fn menu_up(&mut self) {
        let n = self.menu_len();
        self.menu_idx = (self.menu_idx + n - 1) % n;
    }

    /// Activate the current menu row.
    pub fn menu_activate(&mut self) {
        let m = self.models.len();
        if self.menu_idx < m {
            self.launch = Some(self.menu_idx);
        } else if self.menu_idx == m {
            self.screen = Screen::Settings;
            self.settings_idx = 0;
        } else if self.menu_idx == m + 1 {
            self.refresh_stats();
            self.screen = Screen::Stats;
        } else {
            self.quit = true;
        }
    }

    pub fn refresh_stats(&mut self) {
        let sizes = self
            .models
            .iter()
            .map(|m| {
                let exists = stats::path_exists(&m.path);
                let sz = if exists {
                    stats::size_of(&m.path)
                } else {
                    "missing".into()
                };
                (m.label.clone(), sz, exists)
            })
            .collect();
        self.stats = Some(StatsCache {
            gpus: stats::gpus(),
            servers: stats::servers(),
            sizes,
        });
    }

    pub fn settings_down(&mut self) {
        self.settings_idx = (self.settings_idx + 1) % SETTINGS_FIELDS;
    }
    pub fn settings_up(&mut self) {
        self.settings_idx = (self.settings_idx + SETTINGS_FIELDS - 1) % SETTINGS_FIELDS;
    }

    /// Adjust the selected setting. dir = +1 / -1.
    pub fn settings_adjust(&mut self, dir: i32) {
        match self.settings_idx {
            0 => cycle(&mut self.cfg.effort, &["low", "medium", "high"], dir),
            1 => {
                let step = 2048i64;
                let v = self.cfg.ctx as i64 + dir as i64 * step;
                self.cfg.ctx = v.clamp(2048, 131072) as u32;
            }
            2 => {
                let v = self.cfg.threads as i64 + dir as i64;
                self.cfg.threads = v.clamp(1, 32) as u32;
            }
            3 => {
                let v = (self.cfg.temp + dir as f32 * 0.05).clamp(0.0, 2.0);
                self.cfg.temp = (v * 100.0).round() / 100.0;
            }
            4 => cycle(&mut self.cfg.reasoning, &["on", "off", "auto"], dir),
            5 => cycle(&mut self.cfg.color, &["on", "off", "auto"], dir),
            _ => {}
        }
        self.cfg.save();
    }
}

fn cycle(cur: &mut String, opts: &[&str], dir: i32) {
    let i = opts.iter().position(|o| o == cur).unwrap_or(0) as i32;
    let n = opts.len() as i32;
    let ni = ((i + dir) % n + n) % n;
    *cur = opts[ni as usize].to_string();
}
