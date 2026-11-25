use crate::config::Config;
use crate::model::Model;
use crate::stats;
use crate::stream;
use std::sync::mpsc::Receiver;

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Screen {
    Menu,
    Settings,
    Stats,
    Chat,
}

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Role {
    User,
    Assistant,
    System,
}

pub struct Msg {
    pub role: Role,
    pub text: String,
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
    /// per-model size string, computed once (fast fs scan)
    pub sizes: Vec<(String, bool)>,
    /// per-model running flag, refreshed cheaply on a timer
    pub running: Vec<bool>,
    // --- chat screen ---
    pub chat_model: usize,
    pub msgs: Vec<Msg>,
    pub input: String,
    pub streaming: bool,
    pub rx: Option<Receiver<stream::Ev>>,
    /// rotating placeholder index (advances whenever input goes empty)
    pub ph_idx: usize,
    /// settings modal open over the chat screen
    pub chat_modal: bool,
    /// chat scroll: None = follow the bottom (auto-scroll while streaming),
    /// Some(top) = pinned to this first visible line (user scrolled up)
    pub scroll_top: Option<usize>,
    /// (total lines, visible height) from the last chat draw, used to clamp scrolling
    pub chat_view: std::cell::Cell<(usize, usize)>,
    /// keys/help popup open (any screen)
    pub help_open: bool,
    /// previously sent chat lines (Up/Down recall), oldest first
    pub history: Vec<String>,
    /// position while browsing history; None = editing a fresh line
    pub hist_idx: Option<usize>,
    // --- update check ---
    pub update_rx: Option<Receiver<String>>,
    /// newer version found on origin
    pub update_avail: Option<String>,
    pub update_popup: bool,
    /// user accepted: leave the TUI, run `zoko update`, restart
    pub do_update: bool,
    // --- mouse selection (transcript coords: line index, display column) ---
    pub sel: Option<Sel>,
    /// plain text of every transcript line from the last draw
    pub chat_plain: std::cell::RefCell<Vec<String>>,
    /// screen rect the transcript was drawn in + first visible line
    pub chat_rect: std::cell::Cell<ratatui::layout::Rect>,
    pub chat_top: std::cell::Cell<usize>,
    /// short popup message ("copied 42 chars") and when it was shown
    pub toast: Option<(String, std::time::Instant)>,
}

/// A mouse selection from `anchor` (press) to `head` (current drag point).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sel {
    pub anchor: (usize, usize),
    pub head: (usize, usize),
}

impl Sel {
    /// (start, end) in reading order; end column is inclusive.
    pub fn ordered(&self) -> ((usize, usize), (usize, usize)) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }
}

/// Text of `line` between display columns [from, to) (wide chars count 2).
pub fn slice_cols(line: &str, from: usize, to: usize) -> String {
    use unicode_width::UnicodeWidthChar;
    let mut col = 0;
    let mut out = String::new();
    for c in line.chars() {
        let w = c.width().unwrap_or(0);
        if col >= from && col < to {
            out.push(c);
        }
        col += w;
        if col >= to {
            break;
        }
    }
    out
}

/// How long the toast stays up.
pub const TOAST_MS: u128 = 1600;

pub const PLACEHOLDERS: &[&str] = &[
    "ask anything…",
    "type a message…",
    "/help for commands",
    "/model to switch model",
    "/effort to tune reasoning",
    "/clear to reset chat",
];

pub const SETTINGS_FIELDS: usize = 8;

impl App {
    pub fn new() -> Self {
        let models = crate::model::registry();
        // sizes computed once at startup (fast, no `du`)
        let sizes: Vec<(String, bool)> = models
            .iter()
            .map(|m| {
                let exists = stats::path_exists(&m.path);
                let sz = if exists {
                    stats::size_of(&m.path)
                } else {
                    "missing".into()
                };
                (sz, exists)
            })
            .collect();
        let running = vec![false; models.len()];
        let mut app = App {
            cfg: Config::load(),
            models,
            screen: Screen::Menu,
            menu_idx: 0,
            settings_idx: 0,
            stats: None,
            status: String::new(),
            launch: None,
            quit: false,
            sizes,
            running,
            chat_model: 0,
            msgs: Vec::new(),
            input: String::new(),
            streaming: false,
            rx: None,
            ph_idx: 0,
            chat_modal: false,
            scroll_top: None,
            chat_view: std::cell::Cell::new((0, 0)),
            help_open: false,
            history: Vec::new(),
            hist_idx: None,
            update_rx: None,
            update_avail: None,
            update_popup: false,
            do_update: false,
            sel: None,
            chat_plain: std::cell::RefCell::new(Vec::new()),
            chat_rect: std::cell::Cell::new(ratatui::layout::Rect::default()),
            chat_top: std::cell::Cell::new(0),
            toast: None,
        };
        if app.cfg.update_check != "off" {
            app.update_rx = Some(crate::update::spawn_check());
        }
        // preselect the last-used model
        if !app.cfg.last_model.is_empty() {
            if let Some(i) = app.models.iter().position(|m| m.name == app.cfg.last_model) {
                app.menu_idx = i;
            }
        }
        app.refresh_running();
        app
    }

    /// Launch a model by index (used by ⏎ and number keys).
    pub fn launch_model(&mut self, idx: usize) {
        use crate::model::Backend;
        if idx >= self.models.len() {
            return;
        }
        self.cfg.last_model = self.models[idx].name.clone();
        self.cfg.save();
        match self.models[idx].backend {
            Backend::LlamaCpp => self.enter_chat(idx),
            // Transformers backend runs its own process outside the TUI
            Backend::Transformers => self.launch = Some(idx),
        }
    }

    /// Enter the in-TUI chat screen for a llama.cpp model (reuses its server).
    pub fn enter_chat(&mut self, idx: usize) {
        self.chat_model = idx;
        self.msgs.clear();
        self.input.clear();
        self.streaming = false;
        self.rx = None;
        self.chat_modal = false;
        self.scroll_top = None;
        // start the server if it is down (loads while the user reads the logo)
        let m = &self.models[idx];
        if let Some(u) = &m.unit {
            if !self.running.get(idx).copied().unwrap_or(false) {
                stats::unit_ctl("start", u);
            }
        }
        self.msgs.push(Msg {
            role: Role::System,
            text: String::new(), // welcome marker; renderer shows the logo
        });
        self.screen = Screen::Chat;
    }

    /// Send the current input as a chat turn (starts streaming).
    pub fn send(&mut self) {
        if self.streaming {
            return;
        }
        let text = self.input.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.input.clear();
        self.scroll_top = None; // jump back to the bottom on send
        self.ph_idx = self.ph_idx.wrapping_add(1); // rotate placeholder for next empty input
        self.msgs.push(Msg { role: Role::User, text: text.clone() });
        self.msgs.push(Msg { role: Role::Assistant, text: String::new() });

        // build OpenAI messages from history (skip system markers)
        let mut arr: Vec<serde_json::Value> = Vec::new();
        for m in &self.msgs {
            let role = match m.role {
                Role::User => "user",
                Role::Assistant => "assistant",
                Role::System => continue,
            };
            if m.text.is_empty() {
                continue;
            }
            arr.push(serde_json::json!({"role": role, "content": m.text}));
        }
        let model = &self.models[self.chat_model];
        let body = serde_json::json!({
            "model": model.name,
            "messages": arr,
            "stream": true,
            "temperature": self.cfg.temp,
        })
        .to_string();
        let url = format!("http://127.0.0.1:{}/v1/chat/completions", model.port);
        self.rx = Some(stream::spawn(url, body));
        self.streaming = true;
    }

    /// Drain streaming tokens into the last assistant message.
    pub fn drain_stream(&mut self) {
        let mut done = false;
        if let Some(rx) = &self.rx {
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    stream::Ev::Token(t) => {
                        if let Some(last) = self.msgs.last_mut() {
                            last.text.push_str(&t);
                        }
                    }
                    stream::Ev::Done => {
                        done = true;
                        break;
                    }
                    stream::Ev::Err(e) => {
                        self.msgs.push(Msg {
                            role: Role::System,
                            text: format!("error: {e}"),
                        });
                        done = true;
                        break;
                    }
                }
            }
        }
        if done {
            self.streaming = false;
            self.rx = None;
        }
    }

    /// Handle a `/command`. Returns to menu on /exit.
    pub fn chat_command(&mut self, raw: &str) {
        let mut parts = raw.trim().splitn(2, char::is_whitespace);
        let cmd = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("").trim();
        match cmd {
            "/exit" | "/quit" => {
                self.screen = Screen::Menu;
            }
            "/clear" => {
                self.msgs.clear();
                self.msgs.push(Msg { role: Role::System, text: String::new() });
                self.scroll_top = None;
                self.ph_idx = self.ph_idx.wrapping_add(1);
            }
            "/help" | "/command" | "/commands" => {
                self.msgs.push(Msg {
                    role: Role::System,
                    text: "commands: /clear  /help  /keys  /settings  /effort <low|medium|high>  /model <n|name>  /skills  /exit".into(),
                });
            }
            "/keys" | "/shortcuts" => {
                self.help_open = true;
            }
            "/settings" | "/set" => {
                self.chat_modal = true;
            }
            "/effort" => {
                if matches!(arg, "low" | "medium" | "high") {
                    self.cfg.effort = arg.to_string();
                    self.cfg.save();
                    self.sys(format!("effort → {arg}"));
                } else {
                    // no/invalid arg → open the settings modal
                    self.chat_modal = true;
                }
            }
            "/model" => {
                if let Some(i) = self.resolve_model(arg) {
                    self.enter_chat(i);
                } else {
                    let names: Vec<String> =
                        self.models.iter().enumerate().map(|(i, m)| format!("{}:{}", i + 1, m.name)).collect();
                    self.sys(format!("models: {}", names.join("  ")));
                }
            }
            "/skills" => {
                self.sys("skills: none configured (stub)".into());
            }
            other => {
                self.sys(format!("unknown command: {other}  (/help)"));
            }
        }
    }

    fn sys(&mut self, text: String) {
        self.msgs.push(Msg { role: Role::System, text });
        self.scroll_top = None; // show the new system line
    }

    /// Pick up the background update-check result (once).
    pub fn poll_update(&mut self) {
        let Some(rx) = &self.update_rx else { return };
        if let Ok(v) = rx.try_recv() {
            self.update_rx = None;
            // popup only if not skipped; the menu still shows a hint
            self.update_popup = self.cfg.skip_version != v;
            self.update_avail = Some(v);
        }
    }

    // --- selection / clipboard ---

    /// Screen cell → transcript (line, col), or None if outside the transcript.
    /// `clamp` pins points above/below the view to its edge (used while dragging).
    pub fn cell_to_pos(&self, x: u16, y: u16, clamp: bool) -> Option<(usize, usize)> {
        let r = self.chat_rect.get();
        if r.width == 0 || r.height == 0 {
            return None;
        }
        let inside = x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height;
        if !inside && !clamp {
            return None;
        }
        let row = y.clamp(r.y, r.y + r.height - 1) - r.y;
        let col = x.saturating_sub(r.x).min(r.width.saturating_sub(1));
        let n = self.chat_plain.borrow().len();
        let line = (self.chat_top.get() + row as usize).min(n.saturating_sub(1));
        Some((line, col as usize))
    }

    /// Selected text, trailing spaces trimmed per line.
    pub fn selected_text(&self) -> String {
        let Some(sel) = self.sel else { return String::new() };
        let (a, b) = sel.ordered();
        let plain = self.chat_plain.borrow();
        let mut out: Vec<String> = Vec::new();
        for i in a.0..=b.0.min(plain.len().saturating_sub(1)) {
            let from = if i == a.0 { a.1 } else { 0 };
            let to = if i == b.0 { b.1 + 1 } else { usize::MAX };
            out.push(slice_cols(&plain[i], from, to).trim_end().to_string());
        }
        // drop leading/trailing empty lines
        while out.last().is_some_and(|l| l.is_empty()) {
            out.pop();
        }
        while out.first().is_some_and(|l| l.is_empty()) {
            out.remove(0);
        }
        out.join("\n")
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), std::time::Instant::now()));
    }

    /// Copy text to the clipboard and say so in a toast.
    pub fn copy_to_clipboard(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let n = text.chars().count();
        if crate::clipboard::copy(text) {
            self.toast(format!("✓ copied {n} chars"));
        } else {
            self.toast("✗ copy failed (no clipboard)");
        }
    }

    /// Drop the toast once it has been visible long enough.
    pub fn expire_toast(&mut self) {
        if let Some((_, t)) = &self.toast {
            if t.elapsed().as_millis() > TOAST_MS {
                self.toast = None;
            }
        }
    }

    // --- input history ---

    /// Remember a sent line (skips repeats of the last entry).
    pub fn remember(&mut self, line: &str) {
        if !line.is_empty() && self.history.last().map(|s| s.as_str()) != Some(line) {
            self.history.push(line.to_string());
        }
        self.hist_idx = None;
    }

    pub fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let i = match self.hist_idx {
            None => self.history.len() - 1,
            Some(i) => i.saturating_sub(1),
        };
        self.hist_idx = Some(i);
        self.input = self.history[i].clone();
    }

    pub fn history_next(&mut self) {
        match self.hist_idx {
            Some(i) if i + 1 < self.history.len() => {
                self.hist_idx = Some(i + 1);
                self.input = self.history[i + 1].clone();
            }
            Some(_) => {
                self.hist_idx = None;
                self.input.clear();
            }
            None => {}
        }
    }

    // --- chat scrolling ---

    /// Highest valid first-visible-line index for the current transcript.
    fn scroll_max(&self) -> usize {
        let (total, h) = self.chat_view.get();
        total.saturating_sub(h)
    }

    pub fn scroll_up(&mut self, n: usize) {
        let max = self.scroll_max();
        if max == 0 {
            return;
        }
        let cur = self.scroll_top.unwrap_or(max).min(max);
        self.scroll_top = Some(cur.saturating_sub(n));
    }

    pub fn scroll_down(&mut self, n: usize) {
        if let Some(t) = self.scroll_top {
            let nt = t + n;
            // reaching the bottom re-enables follow mode
            self.scroll_top = if nt >= self.scroll_max() { None } else { Some(nt) };
        }
    }

    pub fn scroll_to_top(&mut self) {
        if self.scroll_max() > 0 {
            self.scroll_top = Some(0);
        }
    }

    pub fn scroll_to_bottom(&mut self) {
        self.scroll_top = None;
    }

    /// One page = visible height minus a little overlap for context.
    pub fn page(&self) -> usize {
        self.chat_view.get().1.saturating_sub(2).max(1)
    }

    /// Lines hidden below the view (0 when following the bottom).
    pub fn lines_below(&self) -> usize {
        match self.scroll_top {
            None => 0,
            Some(t) => {
                let (total, h) = self.chat_view.get();
                total.saturating_sub(t.min(self.scroll_max()) + h)
            }
        }
    }

    fn resolve_model(&self, arg: &str) -> Option<usize> {
        if arg.is_empty() {
            return None;
        }
        if let Ok(n) = arg.parse::<usize>() {
            if n >= 1 && n <= self.models.len() {
                return Some(n - 1);
            }
        }
        self.models
            .iter()
            .position(|m| m.name == arg || m.label.eq_ignore_ascii_case(arg))
    }

    /// Cheap probe (one pgrep): which models have a live server, matched by port.
    pub fn refresh_running(&mut self) {
        let servers = stats::servers();
        for (i, m) in self.models.iter().enumerate() {
            let p = m.port.to_string();
            self.running[i] = servers.iter().any(|(_, port)| *port == p);
        }
    }

    /// Start/stop/restart the selected model's systemd unit.
    pub fn server_action(&mut self, action: &str) {
        let m = &self.models[self.menu_idx.min(self.models.len().saturating_sub(1))];
        if self.menu_idx >= self.models.len() {
            return;
        }
        match &m.unit {
            Some(u) => {
                let label = m.label.clone();
                let u = u.clone();
                if stats::unit_ctl(action, &u) {
                    self.status = format!("{action} {label} ✓");
                } else {
                    self.status = format!("{action} {label} failed");
                }
                self.refresh_running();
            }
            None => {
                self.status = format!("{}: no server unit", m.label);
            }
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
            self.launch_model(self.menu_idx);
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
        // reuse the sizes computed once at startup; only GPU+servers are live
        let sizes = self
            .models
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let (sz, ex) = &self.sizes[i];
                (m.label.clone(), sz.clone(), *ex)
            })
            .collect();
        self.stats = Some(StatsCache {
            gpus: stats::gpus(),
            servers: stats::servers(),
            sizes,
        });
        self.refresh_running();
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
            6 => {
                let v = self.cfg.scroll_lines as i64 + dir as i64;
                self.cfg.scroll_lines = v.clamp(1, 10) as u32;
            }
            7 => cycle(&mut self.cfg.update_check, &["on", "off"], dir),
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
