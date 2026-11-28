#![allow(dead_code)]
mod app;
mod art;
mod backend;
mod chat;
mod clipboard;
mod stream;
mod theme;
mod config;
mod font;
mod launchd;
mod macos;
mod memory;
mod model;
mod paths;
mod profile;
mod loader;
mod sampler;
mod server;
mod setup;
mod skills;
mod sysinfo;
mod stats;
mod ui;
mod update;
mod usage;

/// Four-level version (MAJOR.FEATURE.CHANGE.FIX) from the VERSION file.
/// Cargo.toml only holds the first three levels (semver).
pub fn version() -> &'static str {
    include_str!("../VERSION").trim()
}

use app::{App, Screen};
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, MouseButton, MouseEventKind, EnableBracketedPaste, DisableBracketedPaste,
    },
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::prelude::*;
use std::io::{self, Stdout, Write};
use std::time::Duration;

type Term = Terminal<CrosstermBackend<Stdout>>;

fn setup() -> io::Result<Term> {
    enable_raw_mode()?;
    let mut out = io::stdout();
    execute!(out, EnterAlternateScreen, EnableMouseCapture, EnableBracketedPaste)?;
    Terminal::new(CrosstermBackend::new(out))
}

fn teardown(term: &mut Term) -> io::Result<()> {
    disable_raw_mode()?;
    execute!(
        term.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture,
        DisableBracketedPaste
    )?;
    term.show_cursor()
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(cmd) = args.get(1) {
        match cmd.as_str() {
            "update" => return cmd_update(false),
            "-v" | "--version" | "version" => {
                println!("lairz {}", version());
                return Ok(());
            }
            "-h" | "--help" | "help" => {
                println!("lairz {}  —  your local-AI lair", version());
                println!("usage: lairz [setup|update|version|help]   (no args: launch the TUI)");
                println!("  setup    run the setup wizard again (name, theme, art, launch command)");
                return Ok(());
            }
            "setup" => {}
            _ => {}
        }
    }
    // Restore the terminal even if we panic, so the shell is never left in
    // raw mode / the alternate screen.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(
            io::stdout(),
            LeaveAlternateScreen,
            DisableMouseCapture,
            DisableBracketedPaste
        );
        default_hook(info);
    }));

    // upgrade from Zoko57: copy its config once, keep its `zoko` command
    let migrated = paths::migrate_old();
    let first_start = !config::Config::path().exists();
    let mut term = setup()?;
    let mut app = App::new();
    // setup wizard: on a brand-new install, or `lairz setup`
    let want_setup = args.get(1).map(|a| a == "setup").unwrap_or(false);
    if want_setup || (first_start && !app.cfg.setup_done) {
        setup::open(&mut app, setup::Mode::FirstRun);
    } else if !app.cfg.setup_done {
        // existing install from before setup existed: keep it as it is
        app.cfg.setup_done = true;
        app.cfg.save();
    }
    if migrated && app.cfg.alias.is_empty() {
        // the old binary was ~/.local/bin/zoko: keep that command working
        if setup::install_alias("zoko").is_ok() {
            app.cfg.alias = "zoko".into();
            app.cfg.save();
        }
    }
    let res = run(&mut term, &mut app);
    teardown(&mut term)?;
    res?;
    if app.do_update {
        // accepted in the update popup: rebuild, then restart into the new binary
        cmd_update(true)?; // the start-up check already fetched origin
        let bin = install_dest();
        use std::os::unix::process::CommandExt;
        let err = std::process::Command::new(&bin).exec();
        eprintln!("could not restart {}: {err}", bin.display());
    }
    Ok(())
}

/// Where `lairz update` installs the binary: `$LAIRZ_BIN` or `~/.local/bin/lairz`.
fn install_dest() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("LAIRZ_BIN") {
        return p.into();
    }
    dirs::home_dir()
        .unwrap_or_else(|| ".".into())
        .join(".local/bin/lairz")
}

/// `lairz update`: pull latest source, rebuild release, reinstall the binary.
/// `fetched`: origin was just fetched (update popup), so only fast-forward
/// to it — no second trip to GitHub.
fn cmd_update(fetched: bool) -> io::Result<()> {
    use std::process::Command;
    let repo = update::src_dir().ok_or_else(|| {
        io::Error::other(
            "lairz source checkout not found. Installed with Nix? run `nix profile upgrade lairz`. \
             Otherwise set LAIRZ_SRC=/path/to/lairz",
        )
    })?;
    let dest = install_dest();
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }

    let old = version();
    println!("\x1b[1;31mlairz update\x1b[0m  (current v{old})");

    let step = |label: &str, c: &mut Command| -> io::Result<()> {
        println!("\x1b[2m▶ {label}\x1b[0m");
        let st = c.status()?;
        if !st.success() {
            return Err(io::Error::other(format!("{label} failed")));
        }
        Ok(())
    };

    if fetched {
        step(
            "git merge (already fetched)",
            Command::new("git").args(["-C", repo.to_str().unwrap(), "merge", "--ff-only", "-q", "origin/main"]),
        )?;
    } else {
        // fetch + fast-forward to origin/main, not `git pull`: with
        // pull.rebase=true and a second fetch running at the same time
        // (FETCH_HEAD with several branches) pull fails with
        // "Cannot rebase onto multiple branches"
        step(
            "git fetch",
            Command::new("git").args(["-C", repo.to_str().unwrap(), "fetch", "--quiet", "origin", "main"]),
        )?;
        step(
            "git merge",
            Command::new("git").args(["-C", repo.to_str().unwrap(), "merge", "--ff-only", "-q", "origin/main"]),
        )?;
    }
    step(
        "cargo build --release",
        Command::new("cargo")
            .args(["build", "--release"])
            .current_dir(&repo),
    )?;
    step(
        "install",
        Command::new("install").args([
            "-m",
            "755",
            repo.join("target/release/lairz").to_str().unwrap(),
            dest.to_str().unwrap(),
        ]),
    )?;

    // report the freshly installed version
    let out = Command::new(&dest).arg("--version").output();
    let new = out
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "?".into());
    println!("\x1b[1;32m✓ updated → {new}\x1b[0m");
    Ok(())
}

fn run(term: &mut Term, app: &mut App) -> io::Result<()> {
    loop {
        app.expire_toast(); // before drawing, so it disappears on time
        term.draw(|f| ui::draw(f, app))?;

        // Edit a file (models.toml) in $EDITOR with the TUI suspended.
        if let Some(path) = app.edit_file.take() {
            edit_in_editor(term, app, &path)?;
            continue;
        }
        // Launch requested: drop the TUI, run the backend, then restore.
        if let Some(idx) = app.launch.take() {
            run_backend(term, app, idx)?;
            continue;
        }
        if app.quit {
            return Ok(());
        }

        app.poll_update();

        // drain streaming tokens into the transcript
        if app.streaming {
            app.drain_stream();
        }

        // chat: a loading server's progress (and a held message)
        if app.loading.is_some() {
            if app.screen == Screen::Chat {
                app.poll_loading();
            } else {
                app.loading = None; // left the chat: stop watching
                app.send_when_ready = false;
            }
        }
        // stats: take the sampler's snapshots; stop it on other screens
        if app.screen == Screen::Stats {
            app.refresh_stats();
        } else {
            app.stop_stats();
        }

        // short poll while streaming (smooth tokens) or a toast is up (expiry)
        let timeout = if app.ghost_alive() {
            16 // delete fade-out: ~60 fps
        } else if app.streaming {
            33 // turning pyramid: ~30 fps
        } else if app.toast_moving() {
            16 // toast sliding: ~60 fps
        } else if app.toast.is_some() {
            100
        } else if app.loading.is_some() {
            120 // loading bar + spinner
        } else if app.screen == Screen::Stats {
            200 // pick up each 1 s snapshot quickly
        } else if matches!(app.screen, Screen::Chat | Screen::Wizard) {
            (app::BLINK_MS as u64) / 2 // cursor blink
        } else {
            1000
        };
        if event::poll(Duration::from_millis(timeout))? {
            match event::read()? {
                Event::Key(k) => {
                    if k.kind != KeyEventKind::Press {
                        continue;
                    }
                    // Ctrl-C / Ctrl-D always quit cleanly (raw mode eats the signal).
                    if k.modifiers.contains(KeyModifiers::CONTROL)
                        && matches!(k.code, KeyCode::Char('c') | KeyCode::Char('d'))
                    {
                        app.quit = true;
                        continue;
                    }
                    handle_key(app, k);
                }
                // mouse wheel scrolls the chat transcript
                Event::Mouse(m)
                    if app.screen == Screen::Chat
                        && !app.chat_modal
                        && !app.help_open
                        && !app.update_popup =>
                {
                    let n = app.cfg.scroll_lines.max(1) as usize;
                    match m.kind {
                        MouseEventKind::ScrollUp => app.scroll_up(n),
                        MouseEventKind::ScrollDown => app.scroll_down(n),
                        // click-drag selects (no Shift needed), release copies
                        MouseEventKind::Down(MouseButton::Left) => {
                            app.sel = app
                                .cell_to_pos(m.column, m.row, false)
                                .map(|p| app::Sel { anchor: p, head: p });
                        }
                        MouseEventKind::Drag(MouseButton::Left) => {
                            if app.sel.is_some() {
                                // dragging past the top/bottom edge scrolls
                                let r = app.chat_rect.get();
                                if m.row < r.y {
                                    app.scroll_up(1);
                                } else if m.row >= r.y + r.height {
                                    app.scroll_down(1);
                                }
                                if let (Some(p), Some(sel)) =
                                    (app.cell_to_pos(m.column, m.row, true), app.sel.as_mut())
                                {
                                    sel.head = p;
                                }
                            }
                        }
                        MouseEventKind::Up(MouseButton::Left) => match app.sel {
                            Some(sel) if sel.anchor != sel.head => {
                                let text = app.selected_text();
                                app.copy_to_clipboard(&text);
                            }
                            _ => app.sel = None, // plain click clears
                        },
                        _ => {}
                    }
                }
                // bracketed paste: insert as text so a pasted newline never sends early
                Event::Paste(text) if app.screen == Screen::Chat && !app.chat_modal && !app.streaming => {
                    let clean: String = text
                        .replace("\r\n", "\n")
                        .chars()
                        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
                        .collect();
                    app.insert_str(&clean);
                }
                _ => {}
            }
        } else {
            match app.screen {
                Screen::Menu => app.refresh_running(),
                _ => {}
            }
        }
    }
}

fn handle_key(app: &mut App, k: KeyEvent) {
    let code = k.code;
    // forget popup: y = forget, esc = keep
    if app.forget_ask.is_some() {
        match code {
            KeyCode::Char('y') | KeyCode::Enter => app.answer_forget(true),
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('q') => app.answer_forget(false),
            _ => {}
        }
        return;
    }
    // memory popup: y = stop the other server(s) first, s = start anyway, esc = cancel
    if app.mem_ask.is_some() {
        match code {
            KeyCode::Char('y') | KeyCode::Enter => app.answer_memory(true),
            KeyCode::Char('s') => app.answer_memory(false),
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('q') => app.mem_ask = None,
            _ => {}
        }
        return;
    }
    // update popup: u = update now, n = skip this version, esc = later
    if app.update_popup {
        match code {
            KeyCode::Char('u') | KeyCode::Enter => {
                app.update_popup = false;
                app.do_update = true;
                app.quit = true;
            }
            KeyCode::Char('n') => {
                app.update_popup = false;
                app.cfg.skip_version = app.update_avail.clone().unwrap_or_default();
                app.cfg.save();
            }
            KeyCode::Esc | KeyCode::Char('q') => app.update_popup = false,
            _ => {}
        }
        return;
    }
    // keys popup captures everything until closed
    if app.help_open {
        if matches!(code, KeyCode::Esc | KeyCode::F(1) | KeyCode::Char('?') | KeyCode::Char('q') | KeyCode::Enter) {
            app.help_open = false;
        }
        return;
    }
    if code == KeyCode::F(1) {
        app.help_open = true;
        return;
    }
    // wizard and profile manager have their own keys (typing, q = back)
    if app.screen == Screen::Wizard {
        setup::handle_key(app, k);
        return;
    }
    if app.screen == Screen::Profiles {
        setup::handle_profiles_key(app, k);
        return;
    }
    // Chat has its own key handling (typing), so branch before the global 'q'.
    if app.screen == Screen::Chat {
        handle_chat_key(app, k);
        return;
    }
    // global quit
    if let KeyCode::Char('q') = code {
        app.quit = true;
        return;
    }
    match app.screen {
        Screen::Menu => match code {
            KeyCode::Up | KeyCode::Char('k') => app.menu_up(),
            KeyCode::Down | KeyCode::Char('j') => app.menu_down(),
            KeyCode::Enter => app.menu_activate(),
            KeyCode::Char('s') => {
                app.screen = Screen::Settings;
                app.settings_idx = 0;
            }
            KeyCode::Char('t') => {
                app.refresh_stats();
                app.screen = Screen::Stats;
            }
            KeyCode::Char('p') => app.open_profiles(),
            KeyCode::Char('x') => {
                let running = app.running.get(app.menu_idx).copied().unwrap_or(false);
                app.server_action(if running { "stop" } else { "start" });
            }
            KeyCode::Char('R') => app.server_action("restart"),
            KeyCode::Char('?') => app.help_open = true,
            KeyCode::Char('U') if app.update_avail.is_some() => app.update_popup = true,
            KeyCode::Char(c @ '1'..='9') => {
                let idx = (c as u8 - b'1') as usize;
                if idx < app.models.len() {
                    app.menu_idx = idx;
                    app.launch_model(idx);
                }
            }
            _ => {}
        },
        Screen::Settings => match code {
            KeyCode::Up | KeyCode::Char('k') => app.settings_up(),
            KeyCode::Down | KeyCode::Char('j') => app.settings_down(),
            KeyCode::Left | KeyCode::Char('h') => app.settings_adjust(-1),
            KeyCode::Right | KeyCode::Char('l') => app.settings_adjust(1),
            KeyCode::Esc => app.screen = Screen::Menu,
            _ => {}
        },
        Screen::Stats => match code {
            KeyCode::Tab | KeyCode::BackTab => {
                app.stats_tab ^= 1;
                if app.stats_tab == 1 {
                    app.load_usage();
                }
            }
            KeyCode::Char('u') => {
                app.stats_tab = 1;
                app.load_usage();
            }
            // usage calendar: ←→ day, ↑↓ week, [ ] or PgUp/PgDn month, m model, Home today
            KeyCode::Left | KeyCode::Char('h') if app.stats_tab == 1 => app.usage_move_day(-1),
            KeyCode::Right | KeyCode::Char('l') if app.stats_tab == 1 => app.usage_move_day(1),
            KeyCode::Up | KeyCode::Char('k') if app.stats_tab == 1 => app.usage_move_day(-7),
            KeyCode::Down | KeyCode::Char('j') if app.stats_tab == 1 => app.usage_move_day(7),
            KeyCode::Char('[') | KeyCode::PageUp if app.stats_tab == 1 => app.usage_month_step(-1),
            KeyCode::Char(']') | KeyCode::PageDown if app.stats_tab == 1 => app.usage_month_step(1),
            KeyCode::Home if app.stats_tab == 1 => app.usage_today(),
            KeyCode::Char('m') if app.stats_tab == 1 => {
                let n = usage::by_model(&app.usage_cache).len() + 1;
                app.usage_model = (app.usage_model + 1) % n;
            }
            KeyCode::Char('r') => {
                app.refresh_stats();
                if app.stats_tab == 1 {
                    app.load_usage();
                }
            }
            KeyCode::Esc => app.screen = Screen::Menu,
            _ => {}
        },
        Screen::Chat | Screen::Wizard | Screen::Profiles => {}
    }
}

fn handle_chat_key(app: &mut App, k: KeyEvent) {
    let code = k.code;
    app.sel = None; // typing drops the highlight
    app.blink_epoch = std::time::Instant::now(); // cursor solid while typing
    let shift = k.modifiers.contains(KeyModifiers::SHIFT);
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    // picker (/model /effort /profile /export without args) captures keys
    if app.picker.is_some() {
        let n = app.picker_len();
        let typing = app.picker.as_ref().is_some_and(|p| p.kind == app::PickKind::Export);
        match code {
            KeyCode::Esc => app.picker = None,
            KeyCode::Enter => app.picker_choose(),
            KeyCode::Up if n > 0 => {
                if let Some(p) = &mut app.picker {
                    p.idx = (p.idx + n - 1) % n;
                }
            }
            KeyCode::Down if n > 0 => {
                if let Some(p) = &mut app.picker {
                    p.idx = (p.idx + 1) % n;
                }
            }
            KeyCode::Left | KeyCode::Right if app.picker.as_ref().is_some_and(|p| p.kind == app::PickKind::Effort) => {
                app.effort_adjust(if code == KeyCode::Left { -1 } else { 1 });
            }
            KeyCode::Char(c @ '1'..='3') if app.picker.as_ref().is_some_and(|p| p.kind == app::PickKind::Effort) => {
                app.effort_pick((c as u8 - b'0') as usize);
            }
            KeyCode::Char(c) if c.is_ascii_digit() && !typing && app.picker.as_ref().is_some_and(|p| p.kind != app::PickKind::Skill) => {
                // number keys pick directly
                let i = (c as u8 - b'0') as usize;
                if i >= 1 && i <= n {
                    if let Some(p) = &mut app.picker {
                        p.idx = i - 1;
                    }
                    app.picker_choose();
                }
            }
            KeyCode::Backspace if typing => {
                if let Some(p) = &mut app.picker {
                    p.input.pop();
                }
            }
            KeyCode::Char('u') if typing && ctrl => {
                if let Some(p) = &mut app.picker {
                    p.input.clear();
                }
            }
            KeyCode::Char(c) if typing => {
                if let Some(p) = &mut app.picker {
                    p.input.push(c);
                }
            }
            _ => {}
        }
        return;
    }
    // settings modal captures keys first
    if app.chat_modal {
        match code {
            KeyCode::Esc => app.chat_modal = false,
            KeyCode::Up | KeyCode::Char('k') => app.settings_up(),
            KeyCode::Down | KeyCode::Char('j') => app.settings_down(),
            KeyCode::Left | KeyCode::Char('h') => app.settings_adjust(-1),
            KeyCode::Right | KeyCode::Char('l') => app.settings_adjust(1),
            _ => {}
        }
        return;
    }
    // command popup (typing "/xyz"): ↑↓ pick, Tab complete, ⏎ run, esc clear
    let pal = app.palette();
    if !pal.is_empty() && app.hist_idx.is_none() {
        let n = pal.len();
        let sel = app.cmd_idx.min(n - 1);
        match code {
            KeyCode::Up => {
                app.cmd_idx = (sel + n - 1) % n;
                return;
            }
            KeyCode::Down => {
                app.cmd_idx = (sel + 1) % n;
                return;
            }
            KeyCode::Tab => {
                let c = pal[sel];
                app.input = if c.args.is_empty() { c.name.to_string() } else { format!("{} ", c.name) };
                app.cursor_back = 0;
                app.cmd_idx = 0;
                return;
            }
            KeyCode::Enter => {
                let name = pal[sel].name;
                app.remember(name);
                app.input.clear();
                app.cmd_idx = 0;
                app.chat_command(name);
                return;
            }
            KeyCode::Esc => {
                app.input.clear();
                app.cmd_idx = 0;
                return;
            }
            _ => {}
        }
    }
    match code {
        // Shift+Tab cycles plan / build
        KeyCode::BackTab => app.cycle_mode(),
        // Ctrl-O shows / hides the full thinking of every answer
        KeyCode::Char('o') if ctrl => {
            app.show_thinking = !app.show_thinking;
            app.toast(if app.show_thinking { "✓ thinking expanded" } else { "✓ thinking collapsed" });
        }
        // --- transcript scrolling (works while streaming too) ---
        KeyCode::PageUp => app.scroll_up(app.page()),
        KeyCode::PageDown => app.scroll_down(app.page()),
        KeyCode::Up if shift => app.scroll_up(1),
        KeyCode::Down if shift => app.scroll_down(1),
        KeyCode::Home => app.scroll_to_top(),
        KeyCode::End => app.scroll_to_bottom(),
        // input history (plain Up/Down), like a shell
        KeyCode::Up if !app.streaming => app.history_prev(),
        KeyCode::Down if !app.streaming => app.history_next(),
        // Ctrl-U clears the input line
        KeyCode::Char('u') if ctrl => {
            if !app.streaming {
                app.clear_input();
                app.hist_idx = None;
                app.ph_idx = app.ph_idx.wrapping_add(1);
            }
        }
        // esc twice (within 3 s): interrupts while answering, else back to the menu
        KeyCode::Esc => {
            app.chat_esc();
        }
        // cursor movement / editing
        KeyCode::Left if !app.streaming => app.cursor_left(),
        KeyCode::Right if !app.streaming => app.cursor_right(),
        KeyCode::Delete if !app.streaming => app.delete_forward(),
        KeyCode::Char('a') if ctrl => app.cursor_home(),
        KeyCode::Char('e') if ctrl => app.cursor_end(),
        KeyCode::Char('w') if ctrl => {
            if !app.streaming {
                app.delete_word();
            }
        }
        KeyCode::Enter => {
            if app.streaming {
                return;
            }
            let line = app.input.trim().to_string();
            app.remember(&line);
            if line.starts_with('/') {
                app.input.clear();
                app.chat_command(&line);
            } else {
                app.send();
            }
        }
        KeyCode::Backspace => {
            if !app.streaming {
                app.cmd_idx = 0;
                app.backspace();
                if app.input.is_empty() {
                    app.ph_idx = app.ph_idx.wrapping_add(1); // new placeholder after deleting
                }
            }
        }
        KeyCode::Char(c) => {
            if !app.streaming {
                app.cmd_idx = 0;
                let mut b = [0u8; 4];
                app.insert_str(c.encode_utf8(&mut b));
            }
        }
        _ => {}
    }
}

/// Suspend the TUI, open `path` in $VISUAL / $EDITOR (or nano / vi), then
/// come back, say whether the file still parses and reload the profile.
fn edit_in_editor(term: &mut Term, app: &mut App, path: &std::path::Path) -> io::Result<()> {
    if !path.exists() {
        crate::model::write_defaults(path);
    }
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .ok()
        .filter(|e| !e.trim().is_empty())
        .unwrap_or_else(|| if std::process::Command::new("nano").arg("--version").output().is_ok() { "nano".into() } else { "vi".into() });
    teardown(term)?;
    let mut parts = editor.split_whitespace();
    let prog = parts.next().unwrap_or("vi").to_string();
    let status = std::process::Command::new(&prog).args(parts).arg(path).status();
    *term = setup()?;
    term.clear()?;
    match status {
        Err(e) => app.toast(format!("✗ cannot start {prog}: {e}")),
        Ok(_) => match crate::model::check(path) {
            Ok(n) => app.toast(format!("✓ models.toml ok ({n} models)")),
            Err(e) => app.toast(format!("✗ models.toml: {}", e.lines().next().unwrap_or(""))),
        },
    }
    // reload if it was the active profile's list
    if path == crate::profile::models_path(&app.cfg.profile) {
        let back = app.screen;
        app.load_profile();
        app.screen = back;
    }
    app.refresh_profiles();
    Ok(())
}

/// Leave the alternate screen, run the chat backend with inherited stdio,
/// wait for it, then re-enter the TUI.
fn run_backend(term: &mut Term, app: &mut App, idx: usize) -> io::Result<()> {
    use crate::model::Backend;
    let m = app.models[idx].clone();

    teardown(term)?;
    {
        match m.backend {
            Backend::LlamaCpp => {
                // reuse the model's server; start it if down (no double VRAM load)
                if m.unit.is_some() && !app.running.get(idx).copied().unwrap_or(false) {
                    println!("\n\x1b[2m  starting {} server…\x1b[0m", m.label);
                    app.start_unit(idx, "start");
                }
                let _ = chat::run_http(&m, &app.cfg, &app.look.logo);
            }
            Backend::Transformers | Backend::Vllm => {
                chat::header(&m, &app.cfg, &app.look.logo);
                match backend::chat_command(&m, &app.cfg) {
                    Ok(mut c) => {
                        let _ = c.status();
                    }
                    Err(e) => {
                        eprintln!("\n\x1b[1;31m✗ cannot launch {}: {e}\x1b[0m", m.label);
                    }
                }
            }
        }
        print!("\n\x1b[2mpress enter to return…\x1b[0m");
        let _ = io::stdout().flush();
        let mut buf = String::new();
        let _ = io::stdin().read_line(&mut buf);
    }
    app.refresh_running();
    *term = setup()?;
    term.clear()?;
    Ok(())
}
