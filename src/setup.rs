//! Look editor / setup wizard and the profile manager.
//!
//! The same wizard runs in three modes:
//! - FirstRun: name → theme → art → launch command (alias) → save
//! - New:      name → theme → art → models (copy or examples) → settings → save
//! - Edit:     name → theme → art → save (keeps that profile's models + settings)
//!
//! The preview at the top always shows the result live, in its own colors.
use crate::app::{App, Look, Screen};
use crate::profile::{self, Profile};
use crate::theme::{self, th, Theme, PALETTES};
use crate::ui::{centered_rect, fit_line, keys_lines, title_spans, welcome_lines, DIM, FG, WHITE};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    FirstRun,
    New,
    Edit(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Name,
    Theme,
    Custom,
    Art,
    Import,
    Models,
    Settings,
    Alias,
    Done,
}

pub struct Wizard {
    pub mode: Mode,
    steps: Vec<Step>,
    at: usize,
    /// sub-step (Custom / Import) shown instead of steps[at]
    sub: Option<Step>,
    pub name: String,
    /// title kept from the edited profile while the name is unchanged
    keep_title: Option<(String, String, usize)>,
    theme_idx: usize,
    hex: [String; 2],
    hex_field: usize,
    art_idx: usize,
    custom_art: Vec<String>,
    path: String,
    copy_models: bool,
    copy_settings: bool,
    pub alias: String,
    error: String,
    /// selected row on the last (review) step
    review_idx: usize,
    /// a step opened from the review: ⏎ / esc go straight back to it
    back_to_done: bool,
}

/// Rows of the review step: jump to a step, save, or throw the draft away.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Review {
    Go(Step),
    Save,
    Discard,
}

/// Rows in the art list: library pieces, [your imported art], import…, none.
#[derive(Clone, Debug, PartialEq)]
enum ArtRow {
    Lib(String, String),
    Custom,
    Import,
    None,
}

impl Wizard {
    pub fn new(mode: Mode, base: &Profile, default_alias: &str) -> Wizard {
        let steps = match mode {
            Mode::FirstRun => vec![Step::Name, Step::Theme, Step::Art, Step::Alias, Step::Done],
            Mode::New => vec![Step::Name, Step::Theme, Step::Art, Step::Models, Step::Settings, Step::Done],
            Mode::Edit(_) => vec![Step::Name, Step::Theme, Step::Art, Step::Done],
        };
        let theme_idx = if base.theme == "custom" {
            PALETTES.len()
        } else {
            PALETTES.iter().position(|p| p.0 == base.theme).unwrap_or(0)
        };
        let mut w = Wizard {
            mode: mode.clone(),
            steps,
            at: 0,
            sub: None,
            name: if mode == Mode::New { String::new() } else { base.name.clone() },
            keep_title: None,
            theme_idx,
            hex: [
                if base.theme_top.is_empty() { "#ff5c5c".into() } else { base.theme_top.clone() },
                if base.theme_bottom.is_empty() { "#730c0c".into() } else { base.theme_bottom.clone() },
            ],
            hex_field: 0,
            art_idx: 0,
            custom_art: if base.art == "custom" { base.art_rows.clone() } else { Vec::new() },
            path: String::new(),
            copy_models: true,
            copy_settings: true,
            alias: default_alias.to_string(),
            error: String::new(),
            review_idx: 0,
            back_to_done: false,
        };
        w.review_idx = w.review_rows().iter().position(|r| *r == Review::Save).unwrap_or(0);
        if mode != Mode::New {
            w.keep_title = Some((base.name.clone(), base.title.clone(), base.title_white));
        }
        let rows = w.art_rows();
        w.art_idx = rows
            .iter()
            .position(|r| match r {
                ArtRow::Lib(id, _) => *id == base.art,
                ArtRow::Custom => base.art == "custom",
                ArtRow::None => base.art == "none",
                ArtRow::Import => false,
            })
            .unwrap_or(0);
        w
    }

    fn review_rows(&self) -> Vec<Review> {
        let mut v: Vec<Review> = self.steps.iter().filter(|s| **s != Step::Done).map(|s| Review::Go(*s)).collect();
        v.push(Review::Save);
        if self.mode != Mode::FirstRun {
            v.push(Review::Discard);
        }
        v
    }

    fn step(&self) -> Step {
        self.sub.unwrap_or(self.steps[self.at])
    }

    fn art_rows(&self) -> Vec<ArtRow> {
        let mut v: Vec<ArtRow> = crate::art::library().into_iter().map(|p| ArtRow::Lib(p.id, p.name)).collect();
        if !self.custom_art.is_empty() {
            v.push(ArtRow::Custom);
        }
        v.push(ArtRow::Import);
        v.push(ArtRow::None);
        v
    }

    /// The profile this wizard would save (look part; settings from `base`).
    pub fn profile(&self, base: &Profile) -> Profile {
        let mut p = base.clone();
        p.name = crate::font::sanitize(&self.name);
        if p.name.trim().is_empty() {
            p.name = "LAIRZ".into();
        }
        match &self.keep_title {
            Some((n, t, white)) if *n == p.name => {
                p.title = t.clone();
                p.title_white = *white;
            }
            _ => {
                p.title = Profile::title_for(&p.name);
                p.title_white = crate::app::trailing_digits(&p.title);
            }
        }
        if self.theme_idx < PALETTES.len() {
            p.theme = PALETTES[self.theme_idx].0.into();
        } else {
            p.theme = "custom".into();
            p.theme_top = self.hex[0].clone();
            p.theme_bottom = self.hex[1].clone();
        }
        match self.art_rows().get(self.art_idx) {
            Some(ArtRow::Lib(id, _)) => {
                p.art = id.clone();
                p.art_rows.clear();
            }
            Some(ArtRow::Custom) => {
                p.art = "custom".into();
                p.art_rows = self.custom_art.clone();
            }
            _ => {
                p.art = "none".into();
                p.art_rows.clear();
            }
        }
        p
    }

    fn preview_theme(&self, base: &Profile) -> Theme {
        if self.step() == Step::Custom {
            if let (Some(a), Some(b)) = (theme::parse_hex(&self.hex[0]), theme::parse_hex(&self.hex[1])) {
                return Theme::from_gradient(a, b);
            }
        }
        self.profile(base).theme()
    }

    fn title(&self) -> &'static str {
        match self.mode {
            Mode::FirstRun => "SETUP",
            Mode::New => "NEW PROFILE",
            Mode::Edit(_) => "EDIT LOOK",
        }
    }
}

// ---------------------------------------------------------------- alias ----

/// Detail panel of the profile manager: everything about the highlighted
/// profile (or what "new profile" does).
fn profile_detail(app: &App, width: usize) -> Vec<Line<'static>> {
    let kw = width.saturating_sub(2);
    let kv = |k: &str, v: String| Line::from(vec![Span::styled(format!("   {k:<10}"), Style::default().fg(th().dim)), Span::styled(v, Style::default().fg(FG))]);
    let title = |t: String, c: Color| Line::from(Span::styled(format!("   {t}"), Style::default().fg(c).add_modifier(Modifier::BOLD)));
    let mut l: Vec<Line<'static>> = Vec::new();
    let Some((slug, p)) = app.prof_list.get(app.prof_idx) else {
        l.push(title("New profile".into(), WHITE));
        l.push(Line::from(Span::styled("   a new look with its own models and settings", Style::default().fg(DIM))));
        l.push(Line::from(""));
        l.push(kv("steps", "name · theme · art · models · settings · review".into()));
        l.push(kv("room", format!("{} of {} used (+ default)", profile::user_count(&app.prof_list), profile::MAX)));
        l.push(Line::from(""));
        l.extend(keys_lines(&[("⏎", "create")], kw));
        return l;
    };
    let default = slug == profile::DEFAULT;
    let active = *slug == app.cfg.profile;
    l.push(title(if default { "◭ default".into() } else { p.title.clone() }, if default { GREY } else { WHITE }));
    let mut tags = Vec::new();
    if active {
        tags.push("★ in use");
    }
    if default {
        tags.push("built-in · can't be deleted");
    }
    if !tags.is_empty() {
        l.push(Line::from(Span::styled(format!("   {}", tags.join("  ·  ")), Style::default().fg(if active { Color::Rgb(230, 190, 80) } else { DIM }))));
    }
    l.push(Line::from(""));
    let t = p.theme();
    let mut sw = vec![Span::styled(format!("   {:<10}", "theme"), Style::default().fg(th().dim))];
    sw.extend(swatch(t.top, t.bottom, 10));
    sw.push(Span::styled(format!("  {}", p.theme_name()), Style::default().fg(FG)));
    l.push(Line::from(sw));
    l.push(kv("art", p.art_name()));
    l.push(kv("logo", p.name.clone()));
    l.push(Line::from(""));
    let models = crate::model::registry_at(&profile::models_path(slug));
    l.push(kv("models", format!("{}", models.len())));
    for m in models.iter().take(6) {
        l.push(Line::from(Span::styled(format!("             · {}", m.label), Style::default().fg(FG))));
    }
    if models.len() > 6 {
        l.push(Line::from(Span::styled(format!("             … {} more", models.len() - 6), Style::default().fg(DIM))));
    }
    l.push(Line::from(""));
    let s = &p.settings;
    l.push(kv("effort", s.effort.clone()));
    l.push(kv("reasoning", s.reasoning.clone()));
    l.push(kv("temp", format!("{:.2}", s.temp)));
    let mem = crate::memory::load(&crate::memory::profile_path(slug)).len();
    l.push(kv("memory", format!("{mem} fact{}", if mem == 1 { "" } else { "s" })));
    l.push(Line::from(""));
    let mut keys = vec![("⏎", "switch"), ("e", "look"), ("m", "models"), ("r", "memory")];
    if !default {
        keys.push(("d", "delete"));
    }
    l.extend(keys_lines(&keys, kw));
    l
}

/// Name color of the built-in default profile.
const GREY: Color = Color::Rgb(140, 140, 140);

const BUILTINS: &[&str] = &[
    "alias", "bg", "cd", "command", "echo", "eval", "exec", "exit", "export", "false", "fg", "hash", "history",
    "jobs", "kill", "printf", "pwd", "read", "return", "set", "shift", "source", "test", "time", "trap", "true",
    "type", "ulimit", "umask", "unalias", "unset", "wait", "sudo", "su",
];

/// The folder alias links go to.
pub fn bin_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| ".".into()).join(".local/bin")
}

/// Is `p` this app (any version): our binary, or a link to it?
fn is_ours(p: &std::path::Path) -> bool {
    let me = std::env::current_exe().ok().and_then(|e| e.canonicalize().ok());
    if let (Ok(t), Some(me)) = (p.canonicalize(), me.as_ref()) {
        if &t == me {
            return true;
        }
    }
    // an older install of this app (zoko = pre-rename, or lairz): compare
    // the real file name instead of running whatever binary is on PATH
    p.canonicalize()
        .ok()
        .and_then(|t| t.file_name().map(|n| n.to_string_lossy().to_string()))
        .is_some_and(|n| n == "zoko" || n == "lairz" || n == env!("CARGO_BIN_NAME"))
}

/// `validate_alias` for the draw code: the PATH scan runs only when the typed
/// name changes, not on every frame.
fn validate_alias_cached(name: &str) -> Result<(), String> {
    thread_local! {
        static LAST: std::cell::RefCell<Option<(String, Result<(), String>)>> = const { std::cell::RefCell::new(None) };
    }
    LAST.with(|c| {
        let mut c = c.borrow_mut();
        if let Some((n, r)) = c.as_ref() {
            if n == name {
                return r.clone();
            }
        }
        let r = validate_alias(name);
        *c = Some((name.to_string(), r.clone()));
        r
    })
}

/// Check a launch-command name: 1-65 chars, letters/digits/._- (starting with
/// a letter or digit), not a shell builtin, not someone else's command.
pub fn validate_alias(name: &str) -> Result<(), String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("type a name".into());
    }
    if n.chars().count() > 65 {
        return Err("65 characters max".into());
    }
    if !n.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) {
        return Err("must start with a letter or digit".into());
    }
    if let Some(c) = n.chars().find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))) {
        return Err(format!("'{c}' not allowed (letters, digits, - _ . only)"));
    }
    if BUILTINS.contains(&n) {
        return Err(format!("`{n}` is a shell command, pick another"));
    }
    if let Some(path) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&path) {
            let p = d.join(n);
            if p.exists() && !is_ours(&p) {
                return Err(format!("`{n}` already exists ({}), pick another", p.display()));
            }
        }
    }
    let here = bin_dir().join(n);
    if here.exists() && !is_ours(&here) {
        return Err(format!("{} already exists", here.display()));
    }
    Ok(())
}

/// Create (or refresh) `~/.local/bin/<name>` → the installed binary.
pub fn install_alias(name: &str) -> Result<PathBuf, String> {
    validate_alias(name)?;
    let dir = bin_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = {
        let installed = dir.join(env!("CARGO_BIN_NAME"));
        if installed.is_file() { installed } else { std::env::current_exe().map_err(|e| e.to_string())? }
    };
    let link = dir.join(name.trim());
    if link == target {
        return Ok(link); // the binary itself
    }
    if link.exists() || link.symlink_metadata().is_ok() {
        std::fs::remove_file(&link).map_err(|e| e.to_string())?; // ours (checked above)
    }
    std::os::unix::fs::symlink(&target, &link).map_err(|e| e.to_string())?;
    Ok(link)
}

// ----------------------------------------------------------------- keys ----

fn base_profile(app: &App, mode: &Mode) -> Profile {
    match mode {
        Mode::Edit(slug) => profile::load(slug).unwrap_or_default(),
        _ => profile::load(&app.cfg.profile).unwrap_or_default(),
    }
}

/// Open the wizard.
pub fn open(app: &mut App, mode: Mode) {
    let base = base_profile(app, &mode);
    let alias = if app.cfg.alias.is_empty() { env!("CARGO_BIN_NAME").to_string() } else { app.cfg.alias.clone() };
    app.wizard = Some(Wizard::new(mode, &base, &alias));
    app.wizard_return = app.screen;
    app.screen = Screen::Wizard;
}

fn close(app: &mut App) {
    app.wizard = None;
    app.screen = if app.wizard_return == Screen::Wizard { Screen::Menu } else { app.wizard_return };
    if app.screen == Screen::Profiles {
        app.refresh_profiles();
    }
}

fn type_into(field: &mut String, k: &KeyEvent, max: usize, ok: impl Fn(char) -> bool) {
    match k.code {
        KeyCode::Backspace => {
            field.pop();
        }
        KeyCode::Char('u') if k.modifiers.contains(KeyModifiers::CONTROL) => field.clear(),
        KeyCode::Char(c) if ok(c) && field.chars().count() < max => field.push(c),
        _ => {}
    }
}

pub fn handle_key(app: &mut App, k: KeyEvent) {
    let Some(mut w) = app.wizard.take() else {
        app.screen = Screen::Menu;
        return;
    };
    let base = base_profile(app, &w.mode);
    let step = w.step();
    let mut finish = false;
    let mut cancel = false;
    let back = |w: &mut Wizard, cancel: &mut bool| {
        w.error.clear();
        if w.sub.is_some() {
            w.sub = None;
        } else if w.back_to_done {
            w.back_to_done = false;
            w.at = w.steps.len() - 1;
        } else if w.at > 0 {
            w.at -= 1;
        } else {
            *cancel = true;
        }
    };
    let next = |w: &mut Wizard| {
        w.error.clear();
        w.sub = None;
        if w.back_to_done {
            w.back_to_done = false;
            w.at = w.steps.len() - 1;
        } else if w.at + 1 < w.steps.len() {
            w.at += 1;
        }
    };
    match (step, k.code) {
        (_, KeyCode::Esc) => back(&mut w, &mut cancel),
        // --- name ---
        (Step::Name, KeyCode::Enter) => {
            if crate::font::sanitize(&w.name).trim().is_empty() {
                w.error = "type a name (letters, digits, space - _ . ! ? + &)".into();
            } else {
                next(&mut w);
            }
        }
        (Step::Name, _) => type_into(&mut w.name, &k, crate::font::MAX_LEN, crate::font::supported),
        // --- theme ---
        (Step::Theme, KeyCode::Up) => w.theme_idx = (w.theme_idx + PALETTES.len()) % (PALETTES.len() + 1),
        (Step::Theme, KeyCode::Down) => w.theme_idx = (w.theme_idx + 1) % (PALETTES.len() + 1),
        (Step::Theme, KeyCode::Enter) => {
            if w.theme_idx == PALETTES.len() {
                w.sub = Some(Step::Custom);
            } else {
                next(&mut w);
            }
        }
        (Step::Custom, KeyCode::Up | KeyCode::Down | KeyCode::Tab) => w.hex_field ^= 1,
        (Step::Custom, KeyCode::Enter) => {
            if theme::parse_hex(&w.hex[0]).is_some() && theme::parse_hex(&w.hex[1]).is_some() {
                next(&mut w);
            } else {
                w.error = "both colors as #rrggbb, e.g. #ff5c5c".into();
            }
        }
        (Step::Custom, _) => {
            let f = w.hex_field;
            type_into(&mut w.hex[f], &k, 7, |c| c == '#' || c.is_ascii_hexdigit());
        }
        // --- art ---
        (Step::Art, KeyCode::Up) => {
            let n = w.art_rows().len();
            w.art_idx = (w.art_idx + n - 1) % n;
        }
        (Step::Art, KeyCode::Down) => {
            let n = w.art_rows().len();
            w.art_idx = (w.art_idx + 1) % n;
        }
        (Step::Art, KeyCode::Enter) => {
            if w.art_rows().get(w.art_idx) == Some(&ArtRow::Import) {
                w.sub = Some(Step::Import);
            } else {
                next(&mut w);
            }
        }
        (Step::Import, KeyCode::Enter) => match crate::art::import(&w.path) {
            Ok(rows) => {
                w.custom_art = rows;
                w.art_idx = w.art_rows().iter().position(|r| *r == ArtRow::Custom).unwrap_or(0);
                w.sub = None;
                w.error.clear();
            }
            Err(e) => w.error = e,
        },
        (Step::Import, _) => type_into(&mut w.path, &k, 1024, |c| !c.is_control()),
        // --- copy choices (new profile) ---
        (Step::Models, KeyCode::Up | KeyCode::Down) => w.copy_models = !w.copy_models,
        (Step::Settings, KeyCode::Up | KeyCode::Down) => w.copy_settings = !w.copy_settings,
        (Step::Models | Step::Settings, KeyCode::Enter) => next(&mut w),
        // --- alias (first run) ---
        (Step::Alias, KeyCode::Enter) => match validate_alias(&w.alias) {
            Ok(()) => next(&mut w),
            Err(e) => w.error = e,
        },
        (Step::Alias, _) => {
            w.error.clear();
            type_into(&mut w.alias, &k, 65, |c| c.is_ascii_graphic());
        }
        // --- done ---
        (Step::Done, KeyCode::Up | KeyCode::Down) => {
            let n = w.review_rows().len();
            w.review_idx = if k.code == KeyCode::Up { (w.review_idx + n - 1) % n } else { (w.review_idx + 1) % n };
        }
        (Step::Done, KeyCode::Enter) => match w.review_rows().get(w.review_idx).copied() {
            Some(Review::Go(s)) => {
                if let Some(i) = w.steps.iter().position(|x| *x == s) {
                    w.at = i;
                    w.back_to_done = true;
                    w.error.clear();
                }
            }
            Some(Review::Discard) => cancel = true,
            _ => finish = true,
        },
        _ => {}
    }
    if cancel {
        app.wizard = None;
        close(app);
        return;
    }
    if finish {
        match save(app, &w, &base) {
            Ok(msg) => {
                app.toast(msg);
                app.wizard = None;
                close(app);
            }
            Err(e) => {
                w.error = e;
                app.wizard = Some(w);
            }
        }
        return;
    }
    app.wizard = Some(w);
}

/// Apply the wizard. Returns the toast text.
fn save(app: &mut App, w: &Wizard, base: &Profile) -> Result<String, String> {
    let mut p = w.profile(base);
    match &w.mode {
        Mode::New => {
            if !w.copy_settings {
                p.settings = profile::Settings::default();
            }
            let from = if w.copy_models { Some(app.cfg.profile.clone()) } else { None };
            let slug = profile::create(&p, from.as_deref())?;
            app.switch_profile(&slug);
            Ok(format!("✓ profile {} created", p.title))
        }
        Mode::Edit(slug) => {
            // a profile.toml that does not parse is never overwritten
            let mut cur = profile::read(slug)?.unwrap_or_default();
            p.settings = cur.settings.clone();
            cur = p;
            profile::save(slug, &cur)?;
            if *slug == app.cfg.profile {
                app.look = cur.look();
            }
            Ok("✓ look saved".into())
        }
        Mode::FirstRun => {
            p.settings = profile::Settings::from_cfg(&app.cfg);
            profile::save(&app.cfg.profile, &p)?;
            app.look = p.look();
            let alias = w.alias.trim().to_string();
            let link = install_alias(&alias)?;
            app.cfg.alias = alias.clone();
            app.cfg.setup_done = true;
            app.cfg.save();
            let on_path = std::env::var_os("PATH")
                .map(|v| std::env::split_paths(&v).any(|d| Some(d.as_path()) == link.parent()))
                .unwrap_or(false);
            Ok(if on_path { format!("✓ ready — launch with `{alias}`") } else { "✓ ready — add ~/.local/bin to your PATH".to_string() })
        }
    }
}

// ----------------------------------------------------------------- draw ----

fn swatch(top: theme::Rgb, bottom: theme::Rgb, n: usize) -> Vec<Span<'static>> {
    (0..n)
        .map(|i| {
            let t = i as f64 / (n.max(2) - 1) as f64;
            Span::styled("█", Style::default().fg(theme::rgb(theme::lerp(top, bottom, t))))
        })
        .collect()
}

fn hint(t: &str) -> Line<'static> {
    Line::from(Span::styled(format!("  {t}"), Style::default().fg(DIM)))
}

fn field(label: &str, value: &str, active: bool, cursor: bool) -> Line<'static> {
    Line::from(vec![
        Span::styled(if active { "  ▌ " } else { "    " }, Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
        Span::styled(format!("{label:<10}"), Style::default().fg(if active { WHITE } else { FG })),
        Span::styled(value.to_string(), Style::default().fg(WHITE).add_modifier(Modifier::BOLD)),
        Span::styled(if active && cursor { "▌" } else { "" }, Style::default().fg(th().dim)),
    ])
}

fn choice(sel: bool, label: String, extra: Vec<Span<'static>>) -> Line<'static> {
    let mut v = vec![
        Span::styled(if sel { "  ▌ " } else { "    " }, Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
        Span::styled(label, if sel { Style::default().fg(WHITE).add_modifier(Modifier::BOLD) } else { Style::default().fg(FG) }),
    ];
    v.extend(extra);
    Line::from(v)
}

/// Scroll window for a long list so `sel` stays visible.
fn window(len: usize, sel: usize, rows: usize) -> (usize, usize) {
    if len <= rows {
        return (0, len);
    }
    let start = sel.saturating_sub(rows / 2).min(len - rows);
    (start, start + rows)
}

pub fn draw(f: &mut Frame, app: &App) {
    let Some(w) = &app.wizard else { return };
    let base = base_profile(app, &w.mode);
    // live colors: the whole wizard is drawn in the theme being picked
    theme::set(w.preview_theme(&base));
    let area = f.area();
    let prof = w.profile(&base);
    let mut look: Look = prof.look();
    look.theme = th();
    if w.step() == Step::Name && w.name.trim().is_empty() {
        look.logo = crate::font::render("_");
    }

    let preview = welcome_lines(&look, "your model");
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(preview.len() as u16),
            Constraint::Length(1),
            Constraint::Min(4),
            Constraint::Length(1),
        ])
        .split(area);

    // header: mode · step n/m · step name
    let step = w.step();
    let names = |s: Step| match s {
        Step::Name => "Name",
        Step::Theme => "Theme",
        Step::Custom => "Custom gradient",
        Step::Art => "Art",
        Step::Import => "Import art",
        Step::Models => "Models",
        Step::Settings => "Chat settings",
        Step::Alias => "Launch command",
        Step::Done => "Review",
    };
    let mut head = title_spans(&look, " ");
    head.push(Span::styled(
        format!("  {}  ·  step {}/{}  ·  {}", w.title(), w.at + 1, w.steps.len(), names(step)),
        Style::default().fg(th().dim).add_modifier(Modifier::BOLD),
    ));
    f.render_widget(Paragraph::new(Line::from(head)), chunks[0]);
    f.render_widget(Paragraph::new(preview), chunks[1]);
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(format!("  {}", "─".repeat(56)), Style::default().fg(th().rule)))),
        chunks[2],
    );

    let body_h = chunks[3].height as usize;
    let mut lines: Vec<Line> = Vec::new();
    let blink = app.cursor_on();
    match step {
        Step::Name => {
            lines.push(hint("The word for your block logo (max 10: letters, digits, space - _ . ! ? + &)"));
            lines.push(Line::from(""));
            lines.push(field("name", &w.name, true, blink));
            lines.push(Line::from(""));
            lines.push(hint(&format!("{}/{} chars  ·  ⏎ next  ·  esc cancel", w.name.chars().count(), crate::font::MAX_LEN)));
        }
        Step::Theme => {
            lines.push(hint("Color gradient (top → bottom)"));
            let n = PALETTES.len() + 1;
            let (a, b) = window(n, w.theme_idx, body_h.saturating_sub(2));
            for i in a..b {
                let sel = i == w.theme_idx;
                if i < PALETTES.len() {
                    let p = PALETTES[i];
                    let mut sw = vec![Span::raw(" ".repeat(12usize.saturating_sub(p.1.len())))];
                    sw.extend(swatch(p.2, p.3, 16));
                    lines.push(choice(sel, p.1.to_string(), sw));
                } else {
                    let (t, bt) = (theme::parse_hex(&w.hex[0]).unwrap_or((255, 92, 92)), theme::parse_hex(&w.hex[1]).unwrap_or((115, 12, 12)));
                    let mut sw = vec![Span::raw("  ")];
                    sw.extend(swatch(t, bt, 16));
                    lines.push(choice(sel, "Custom…".into(), sw));
                }
            }
        }
        Step::Custom => {
            lines.push(hint("Two colors as #rrggbb (top and bottom of the gradient)"));
            lines.push(Line::from(""));
            lines.push(field("top", &w.hex[0], w.hex_field == 0, blink));
            lines.push(field("bottom", &w.hex[1], w.hex_field == 1, blink));
            lines.push(Line::from(""));
            if let (Some(t), Some(b)) = (theme::parse_hex(&w.hex[0]), theme::parse_hex(&w.hex[1])) {
                let mut sw = vec![Span::raw("    ")];
                sw.extend(swatch(t, b, 26));
                lines.push(Line::from(sw));
            }
            lines.push(hint("↑↓ switch field  ·  ⏎ use  ·  esc back"));
        }
        Step::Art => {
            lines.push(hint("Art next to your logo (or import your own: text or image)"));
            let rows = w.art_rows();
            let (a, b) = window(rows.len(), w.art_idx, body_h.saturating_sub(2));
            for (i, r) in rows.iter().enumerate().take(b).skip(a) {
                let sel = i == w.art_idx;
                let label = match r {
                    ArtRow::Lib(_, name) => name.clone(),
                    ArtRow::Custom => "Your art (imported)".into(),
                    ArtRow::Import => "Import from file…".into(),
                    ArtRow::None => "None".into(),
                };
                lines.push(choice(sel, label, vec![]));
            }
        }
        Step::Import => {
            lines.push(hint("Path to a text file (.txt) or an image (.png .jpg .gif .webp .bmp)."));
            lines.push(hint("It is resized into the skull's box (9 rows), keeping its proportions."));
            lines.push(Line::from(""));
            lines.push(field("file", &w.path, true, blink));
            lines.push(Line::from(""));
            lines.push(hint("⏎ import  ·  esc back"));
        }
        Step::Models => {
            let cur = app.look.title.clone();
            lines.push(hint("Which models should this profile have? (you can change it later)"));
            lines.push(Line::from(""));
            lines.push(choice(w.copy_models, format!("Copy the model list of {cur}"), vec![]));
            lines.push(choice(!w.copy_models, "Start with the example list (edit later with m)".into(), vec![]));
        }
        Step::Settings => {
            let cur = app.look.title.clone();
            lines.push(hint("Chat settings (effort, temperature, context…)"));
            lines.push(Line::from(""));
            lines.push(choice(w.copy_settings, format!("Copy the settings of {cur}"), vec![]));
            lines.push(choice(!w.copy_settings, "Use the default settings".into(), vec![]));
        }
        Step::Alias => {
            lines.push(hint("Command you type to start it (a link in ~/.local/bin). Max 65 chars."));
            lines.push(Line::from(""));
            lines.push(field("command", &w.alias, true, blink));
            lines.push(Line::from(""));
            let ok = validate_alias_cached(&w.alias);
            lines.push(match &ok {
                Ok(()) => Line::from(Span::styled("    ✓ available", Style::default().fg(Color::Green))),
                Err(e) => Line::from(Span::styled(format!("    ✗ {e}"), Style::default().fg(th().accent))),
            });
        }
        Step::Done => {
            lines.push(hint("Check everything — pick a line to change it"));
            lines.push(Line::from(""));
            for (i, r) in w.review_rows().into_iter().enumerate() {
                let sel = i == w.review_idx;
                let bar = Span::styled(if sel { "  ▌ " } else { "    " }, Style::default().fg(th().accent).add_modifier(Modifier::BOLD));
                let line = match r {
                    Review::Go(s) => {
                        let (k, v) = match s {
                            Step::Name => ("name", prof.name.clone()),
                            Step::Theme => ("theme", prof.theme_name()),
                            Step::Art => ("art", prof.art_name()),
                            Step::Models => ("models", if w.copy_models { "copied from this profile".into() } else { "example list".into() }),
                            Step::Settings => ("settings", if w.copy_settings { "copied from this profile".into() } else { "defaults".into() }),
                            Step::Alias => ("command", w.alias.trim().to_string()),
                            _ => ("", String::new()),
                        };
                        Line::from(vec![
                            bar,
                            Span::styled(format!("{k:<10}"), Style::default().fg(if sel { WHITE } else { DIM })),
                            Span::styled(v, Style::default().fg(WHITE).add_modifier(if sel { Modifier::BOLD } else { Modifier::empty() })),
                            Span::styled(if sel { "   ⏎ change" } else { "" }, Style::default().fg(th().dim)),
                        ])
                    }
                    Review::Save => {
                        let label = match w.mode {
                            Mode::New => "✓ create the profile",
                            Mode::Edit(_) => "✓ save",
                            Mode::FirstRun => "✓ finish setup",
                        };
                        lines.push(Line::from(""));
                        Line::from(vec![bar, Span::styled(label, Style::default().fg(Color::Green).add_modifier(if sel { Modifier::BOLD } else { Modifier::empty() }))])
                    }
                    Review::Discard => {
                        let label = match w.mode {
                            Mode::New => "✗ discard — don't create it",
                            _ => "✗ discard the changes",
                        };
                        Line::from(vec![bar, Span::styled(label, Style::default().fg(th().accent).add_modifier(if sel { Modifier::BOLD } else { Modifier::empty() }))])
                    }
                };
                lines.push(line);
            }
            lines.push(Line::from(""));
            lines.push(hint("↑↓ pick  ·  ⏎ change / save  ·  esc back"));
        }
    }
    if !w.error.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(format!("    ✗ {}", w.error), Style::default().fg(th().accent).add_modifier(Modifier::BOLD))));
    }
    f.render_widget(Paragraph::new(lines), chunks[3]);
    let keys = match step {
        Step::Theme | Step::Art | Step::Models | Step::Settings => "  ↑↓ choose   ⏎ next   esc back",
        Step::Done => "  ⏎ save   esc back",
        _ => "  type   ⏎ next   esc back",
    };
    f.render_widget(Paragraph::new(hint(keys.trim_start())), chunks[4]);
}

// ------------------------------------------------------- profile manager ----

/// Copy picker state: (source index in the list, what: 0 models, 1 settings, 2 both).
#[derive(Clone, Copy, Debug)]
pub struct CopyPick {
    pub src: usize,
    pub what: usize,
}

pub fn handle_profiles_key(app: &mut App, k: KeyEvent) {
    let n = app.prof_list.len();
    let rows = n + usize::from(profile::user_count(&app.prof_list) < profile::MAX);
    // delete confirmation
    if app.prof_confirm {
        if let KeyCode::Char('y') | KeyCode::Char('Y') = k.code {
            let (slug, p) = app.prof_list[app.prof_idx].clone();
            match profile::delete(&slug) {
                Ok(()) => {
                    if slug == app.cfg.profile {
                        let other = profile::list().first().map(|x| x.0.clone()).unwrap_or_default();
                        app.switch_profile(&other);
                        app.screen = Screen::Profiles;
                    }
                    app.toast(format!("✓ deleted {}", p.title));
                }
                Err(e) => app.toast(format!("✗ {e}")),
            }
            app.refresh_profiles();
        }
        app.prof_confirm = false;
        return;
    }
    // copy picker
    if let Some(mut c) = app.prof_copy {
        let others: Vec<usize> = (0..n).filter(|i| *i != app.prof_idx).collect();
        match k.code {
            KeyCode::Up | KeyCode::Down => {
                let pos = others.iter().position(|i| *i == c.src).unwrap_or(0);
                let step = if k.code == KeyCode::Up { others.len() - 1 } else { 1 };
                c.src = others[(pos + step) % others.len()];
                app.prof_copy = Some(c);
            }
            KeyCode::Left => {
                c.what = (c.what + 2) % 3;
                app.prof_copy = Some(c);
            }
            KeyCode::Right | KeyCode::Tab => {
                c.what = (c.what + 1) % 3;
                app.prof_copy = Some(c);
            }
            KeyCode::Enter => {
                let to = app.prof_list[app.prof_idx].0.clone();
                let from = app.prof_list[c.src].0.clone();
                let mut res = Ok(());
                if c.what != 1 {
                    res = profile::copy_models(&from, &to);
                }
                if c.what != 0 && res.is_ok() {
                    res = profile::copy_settings(&from, &to);
                }
                match res {
                    Ok(()) => {
                        if to == app.cfg.profile {
                            app.load_profile();
                            app.screen = Screen::Profiles;
                        }
                        app.toast("✓ copied");
                    }
                    Err(e) => app.toast(format!("✗ {e}")),
                }
                app.prof_copy = None;
                app.refresh_profiles();
            }
            _ => app.prof_copy = None,
        }
        return;
    }
    let on_new = app.prof_idx >= n;
    match k.code {
        KeyCode::Esc | KeyCode::Char('q') => app.screen = Screen::Menu,
        KeyCode::Up | KeyCode::Char('k') => app.prof_idx = (app.prof_idx + rows - 1) % rows.max(1),
        KeyCode::Down | KeyCode::Char('j') => app.prof_idx = (app.prof_idx + 1) % rows.max(1),
        KeyCode::Char('n') => new_profile(app),
        KeyCode::Enter if on_new => new_profile(app),
        KeyCode::Enter => {
            let slug = app.prof_list[app.prof_idx].0.clone();
            app.switch_profile(&slug);
        }
        KeyCode::Char('e') if !on_new => {
            let slug = app.prof_list[app.prof_idx].0.clone();
            open(app, Mode::Edit(slug));
        }
        KeyCode::Char('m') if !on_new => {
            app.edit_file = Some(profile::models_path(&app.prof_list[app.prof_idx].0));
        }
        KeyCode::Char('r') if !on_new => {
            let p = crate::memory::profile_path(&app.prof_list[app.prof_idx].0);
            crate::memory::ensure(&p);
            app.edit_file = Some(p);
        }
        KeyCode::Char('g') => {
            let p = crate::memory::global_path();
            crate::memory::ensure(&p);
            app.edit_file = Some(p);
        }
        KeyCode::Char('c') if !on_new => {
            if n < 2 {
                app.toast("✗ need another profile to copy from");
            } else {
                let src = (0..n).find(|i| *i != app.prof_idx).unwrap_or(0);
                app.prof_copy = Some(CopyPick { src, what: 0 });
            }
        }
        KeyCode::Char('d') | KeyCode::Delete if !on_new => {
            if app.prof_list.get(app.prof_idx).is_some_and(|(s, _)| s == profile::DEFAULT) {
                app.toast("✗ the default profile can't be deleted");
            } else if n <= 1 {
                app.toast("✗ can't delete the only profile");
            } else {
                app.prof_confirm = true;
            }
        }
        _ => {}
    }
}

fn new_profile(app: &mut App) {
    if profile::user_count(&app.prof_list) >= profile::MAX {
        app.toast(format!("✗ max {} profiles — delete one first (d)", profile::MAX));
    } else {
        open(app, Mode::New);
    }
}

pub fn draw_profiles(f: &mut Frame, app: &App) {
    let area = f.area();
    let n = app.prof_list.len();
    // preview of the highlighted profile in its own colors
    let sel = app.prof_list.get(app.prof_idx).map(|x| &x.1);
    if let Some(p) = sel {
        theme::set(p.theme());
    }
    let look = sel.map(|p| p.look()).unwrap_or_else(|| app.look.clone());
    let preview = welcome_lines(&look, "");
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(preview.len() as u16),
            Constraint::Min(4),
            Constraint::Length(1),
        ])
        .split(area);
    let mut head = title_spans(&app.look, " ");
    head.push(Span::styled(
        format!("  PROFILES  ·  {}/{} + default", profile::user_count(&app.prof_list), profile::MAX),
        Style::default().fg(th().dim).add_modifier(Modifier::BOLD),
    ));
    f.render_widget(Paragraph::new(Line::from(head)), chunks[0]);
    f.render_widget(Paragraph::new(preview), chunks[1]);

    // wide window: names on the left, the highlighted profile in detail on the right
    // tall narrow window (sideways monitor): the same detail under the names
    let list_h = 1 + n as u16 + u16::from(profile::user_count(&app.prof_list) < profile::MAX);
    let panel = crate::ui::panel_layout(chunks[2], 50, list_h);
    let side = !matches!(panel, crate::ui::Panel::Off);
    let mut lines: Vec<Line> = vec![Line::from("")];
    for (i, (slug, p)) in app.prof_list.iter().enumerate() {
        let on = i == app.prof_idx;
        let active = *slug == app.cfg.profile;
        let models = crate::model::check(&profile::models_path(slug)).map(|m| format!("{m} models")).unwrap_or_else(|_| "models.toml error".into());
        let t = p.theme();
        let mut sw = vec![Span::raw("  ")];
        sw.extend(swatch(t.top, t.bottom, 8));
        let mut row = vec![
            Span::styled(if on { "  ▌ " } else { "    " }, Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
            Span::styled(if active { "★ " } else { "  " }, Style::default().fg(Color::Rgb(230, 190, 80))),
            if slug == profile::DEFAULT {
                // the built-in one: grey name with a small prism mark
                Span::styled(format!("◭ {:<10}", p.title.to_lowercase()), Style::default().fg(if on { Color::Rgb(200, 200, 200) } else { GREY }).add_modifier(if on { Modifier::BOLD } else { Modifier::empty() }))
            } else {
                Span::styled(format!("{:<12}", p.title), if on { Style::default().fg(WHITE).add_modifier(Modifier::BOLD) } else { Style::default().fg(FG) })
            },
        ];
        row.extend(sw);
        if !side {
            let mem = crate::memory::load(&crate::memory::profile_path(slug)).len();
            row.push(Span::styled(format!("  {:<11} {:<10} {:<10} effort {:<7} {mem} memor{}", p.theme_name(), p.art_name(), models, p.settings.effort, if mem == 1 { "y" } else { "ies" }), Style::default().fg(DIM)));
        }
        lines.push(Line::from(row));
    }
    if profile::user_count(&app.prof_list) < profile::MAX {
        let on = app.prof_idx >= n;
        lines.push(Line::from(vec![
            Span::styled(if on { "  ▌ " } else { "    " }, Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
            Span::styled("＋ new profile", if on { Style::default().fg(WHITE).add_modifier(Modifier::BOLD) } else { Style::default().fg(th().accent) }),
        ]));
    }
    if let crate::ui::Panel::Beside(left, right) | crate::ui::Panel::Below(left, right) = panel {
        let below = matches!(panel, crate::ui::Panel::Below(..));
        f.render_widget(Paragraph::new(lines), left);
        // short window: fewer model names, then fewer blank rows, so the
        // keys at the bottom always show
        let dw = if below { right.width.saturating_sub(2) } else { right.width };
        let mut d = profile_detail(app, dw as usize);
        let room = right.height.saturating_sub(if below { 3 } else { 1 }) as usize;
        while d.len() > room {
            let model_row = d.iter().rposition(|l| l.spans.first().is_some_and(|s| s.content.starts_with("             ·")));
            let blank = d.iter().rposition(|l| l.width() == 0);
            match model_row.or(blank) {
                Some(i) => {
                    d.remove(i);
                }
                None => break,
            }
        }
        if below {
            crate::ui::draw_below(f, right, d);
        } else {
            crate::ui::draw_side(f, right, d);
        }
    } else {
        let w = chunks[2].width as usize;
        f.render_widget(Paragraph::new(lines.into_iter().map(|l| fit_line(l, w)).collect::<Vec<_>>()), chunks[2]);
    }
    // key hints: shorter on narrow windows; no "delete" on the default profile
    let on_default = app.prof_list.get(app.prof_idx).is_some_and(|(s, _)| s == profile::DEFAULT);
    let del = if on_default { "" } else { "   d delete" };
    let full = format!("⏎ switch   n new   e look   m models   r memory   g global memory   c copy{del}   esc back");
    let mid = format!("⏎ switch  n new  e look  m models  r mem  g global  c copy{}  esc", if on_default { "" } else { "  d del" });
    let short = format!("⏎ n e m r g c{} esc", if on_default { "" } else { " d" });
    let w = chunks[3].width as usize;
    let txt = [full, mid, short].into_iter().find(|t| t.chars().count() + 2 <= w).unwrap_or_default();
    f.render_widget(Paragraph::new(fit_line(hint(&txt), w)), chunks[3]);

    // popups
    if app.prof_confirm {
        if let Some((_, p)) = app.prof_list.get(app.prof_idx) {
            popup(
                f,
                area,
                " DELETE ",
                vec![
                    Line::from(""),
                    Line::from(Span::styled(format!("   Delete profile {}?", p.title), Style::default().fg(WHITE).add_modifier(Modifier::BOLD))),
                    hint(" Its look, model list and settings are removed."),
                    Line::from(""),
                    hint(" y delete   ·   any other key cancels"),
                ],
            );
        }
    }
    if let Some(c) = app.prof_copy {
        let to = app.prof_list.get(app.prof_idx).map(|x| x.1.title.clone()).unwrap_or_default();
        let from = app.prof_list.get(c.src).map(|x| x.1.title.clone()).unwrap_or_default();
        let whats = ["models", "settings", "models + settings"];
        let mut what = vec![Span::raw("   copy  ")];
        for (i, wt) in whats.iter().enumerate() {
            what.push(Span::styled(
                format!(" {wt} "),
                if i == c.what { Style::default().fg(WHITE).bg(th().sel).add_modifier(Modifier::BOLD) } else { Style::default().fg(DIM) },
            ));
        }
        popup(
            f,
            area,
            " COPY ",
            vec![
                Line::from(""),
                Line::from(what),
                Line::from(vec![
                    Span::raw("   from  "),
                    Span::styled(format!("◂ {from} ▸"), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)),
                    Span::raw(format!("   into {to}")),
                ]),
                Line::from(""),
                hint(" ←→ what   ↑↓ from   ⏎ copy   esc cancel"),
            ],
        );
    }
}

fn popup(f: &mut Frame, area: Rect, title: &str, lines: Vec<Line>) {
    let rect = centered_rect(58, lines.len() as u16 + 2, area);
    f.render_widget(Clear, rect);
    let block = Block::default()
        .title(Span::styled(title.to_string(), Style::default().fg(th().accent).add_modifier(Modifier::BOLD)))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(th().dim))
        .style(Style::default().bg(th().panel));
    f.render_widget(Paragraph::new(lines).block(block), rect);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alias_rules() {
        assert!(validate_alias("").is_err());
        assert!(validate_alias(&"a".repeat(66)).is_err());
        assert!(validate_alias("-x").is_err());
        assert!(validate_alias("my lair").is_err());
        assert!(validate_alias("cd").is_err());
        assert!(validate_alias("ls").is_err()); // exists in PATH
        assert!(validate_alias("my-lair_2.0").is_ok());
        assert!(validate_alias(&"b".repeat(65)).is_ok());
    }

    #[test]
    fn wizard_builds_profile() {
        let base = Profile::classic();
        let mut w = Wizard::new(Mode::Edit("x".into()), &base, "zoko");
        // unchanged name keeps the hand-made title
        assert_eq!(w.profile(&base).title, "Z0K057");
        w.name = "NEON 9".into();
        w.theme_idx = PALETTES.iter().position(|p| p.0 == "synth").unwrap();
        w.art_idx = w.art_rows().iter().position(|r| matches!(r, ArtRow::Lib(id, _) if id == "ghost")).unwrap();
        let p = w.profile(&base);
        assert_eq!((p.title.as_str(), p.title_white), ("NEON9", 1));
        assert_eq!((p.theme.as_str(), p.art.as_str()), ("synth", "ghost"));
        w.theme_idx = PALETTES.len();
        w.hex = ["#00ff00".into(), "#003300".into()];
        assert_eq!(w.profile(&base).theme().top, (0, 255, 0));
    }

    #[test]
    fn review_step_jumps_back_and_discards() {
        crate::paths::use_test_root("review");
        let mut app = App::bare(crate::config::Config::default(), Vec::new(), Vec::new());
        let key = |app: &mut App, c: KeyCode| handle_key(app, KeyEvent::new(c, KeyModifiers::NONE));
        let mut w = Wizard::new(Mode::New, &Profile::classic(), "x");
        w.name = "OLD".into();
        w.at = w.steps.len() - 1; // on the review
        assert_eq!(w.review_rows()[w.review_idx], Review::Save);
        app.wizard = Some(w);
        app.screen = Screen::Wizard;
        // pick "name", change it, ⏎ comes straight back to the review
        for _ in 0..5 {
            key(&mut app, KeyCode::Up);
        }
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.wizard.as_ref().unwrap().step(), Step::Name);
        key(&mut app, KeyCode::Char('X'));
        key(&mut app, KeyCode::Enter);
        let w = app.wizard.as_ref().unwrap();
        assert_eq!(w.step(), Step::Done);
        assert_eq!(w.name, "OLDX");
        // esc from a step opened from the review also goes back to it
        key(&mut app, KeyCode::Enter); // name row still selected
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.wizard.as_ref().unwrap().step(), Step::Done);
        // discard: wizard closes, nothing created
        for _ in 0..6 {
            key(&mut app, KeyCode::Down);
        }
        assert_eq!(app.wizard.as_ref().unwrap().review_rows()[app.wizard.as_ref().unwrap().review_idx], Review::Discard);
        key(&mut app, KeyCode::Enter);
        assert!(app.wizard.is_none());
        assert!(profile::list().iter().all(|(_, p)| p.name != "OLDX"));
    }

    #[test]
    fn window_keeps_selection_visible() {
        assert_eq!(window(5, 3, 10), (0, 5));
        let (a, b) = window(22, 21, 8);
        assert!(a <= 21 && 21 < b && b - a == 8);
    }
}
