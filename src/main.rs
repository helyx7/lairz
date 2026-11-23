#![allow(dead_code)]
mod app;
mod backend;
mod config;
mod model;
mod stats;
mod ui;

use app::{App, Screen};
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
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
    execute!(out, EnterAlternateScreen, EnableMouseCapture)?;
    Terminal::new(CrosstermBackend::new(out))
}

fn teardown(term: &mut Term) -> io::Result<()> {
    disable_raw_mode()?;
    execute!(
        term.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    term.show_cursor()
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(cmd) = args.get(1) {
        match cmd.as_str() {
            "update" => return cmd_update(),
            "-v" | "--version" | "version" => {
                println!("zoko {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "-h" | "--help" | "help" => {
                println!("zoko {}  —  local AI model manager", env!("CARGO_PKG_VERSION"));
                println!("usage: zoko [update|version|help]   (no args: launch the TUI)");
                return Ok(());
            }
            _ => {}
        }
    }
    // Restore the terminal even if we panic, so the shell is never left in
    // raw mode / the alternate screen.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
        default_hook(info);
    }));

    let mut term = setup()?;
    let mut app = App::new();
    let res = run(&mut term, &mut app);
    teardown(&mut term)?;
    res
}

/// `zoko update`: pull latest source, rebuild release, reinstall the binary.
fn cmd_update() -> io::Result<()> {
    use std::process::Command;
    let home = dirs::home_dir().ok_or_else(|| io::Error::other("no home dir"))?;
    let repo = home.join("tools/zoko57");
    let dest = home.join(".local/bin/zoko");

    let old = env!("CARGO_PKG_VERSION");
    println!("\x1b[1;31mzoko update\x1b[0m  (current v{old})");

    let step = |label: &str, c: &mut Command| -> io::Result<()> {
        println!("\x1b[2m▶ {label}\x1b[0m");
        let st = c.status()?;
        if !st.success() {
            return Err(io::Error::other(format!("{label} failed")));
        }
        Ok(())
    };

    step(
        "git pull",
        Command::new("git").args(["-C", repo.to_str().unwrap(), "pull", "--ff-only"]),
    )?;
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
            repo.join("target/release/zoko").to_str().unwrap(),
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
        term.draw(|f| ui::draw(f, app))?;

        // Launch requested: drop the TUI, run the backend, then restore.
        if let Some(idx) = app.launch.take() {
            run_backend(term, app, idx)?;
            continue;
        }
        if app.quit {
            return Ok(());
        }

        // Poll so the Stats screen can refresh periodically.
        if event::poll(Duration::from_millis(1000))? {
            if let Event::Key(k) = event::read()? {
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
                handle_key(app, k.code);
            }
        } else {
            match app.screen {
                Screen::Stats => app.refresh_stats(),
                Screen::Menu => app.refresh_running(),
                _ => {}
            }
        }
    }
}

fn handle_key(app: &mut App, code: KeyCode) {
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
            KeyCode::Char('x') => {
                let running = app.running.get(app.menu_idx).copied().unwrap_or(false);
                app.server_action(if running { "stop" } else { "start" });
            }
            KeyCode::Char('R') => app.server_action("restart"),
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
            KeyCode::Char('r') => app.refresh_stats(),
            KeyCode::Esc => app.screen = Screen::Menu,
            _ => {}
        },
    }
}

/// Leave the alternate screen, run the chat backend with inherited stdio,
/// wait for it, then re-enter the TUI.
fn run_backend(term: &mut Term, app: &mut App, idx: usize) -> io::Result<()> {
    let m = app.models[idx].clone();
    let cmd = backend::chat_command(&m, &app.cfg);

    // Free VRAM: if this model's own server is running, stop it for the chat
    // then restart it afterwards (8 GB GPU can't hold model twice).
    let mut paused_unit: Option<String> = None;
    if app.running.get(idx).copied().unwrap_or(false) {
        if let Some(u) = &m.unit {
            stats::unit_ctl("stop", u);
            paused_unit = Some(u.clone());
        }
    }

    teardown(term)?;
    {
        let mut out = io::stdout();
        if paused_unit.is_some() {
            println!("\n\x1b[2m  stopped {}'s server to free VRAM; will restart on return\x1b[0m", m.label);
        }
        match cmd {
            Ok(mut c) => {
                println!("\n\x1b[1;32m▶ launching {}\x1b[0m  [{}]", m.label, m.backend.tag());
                println!("\x1b[2m  ctx={} threads={} effort={} temp={}\x1b[0m",
                    app.cfg.ctx, m.threads, app.cfg.effort, app.cfg.temp);
                println!("\x1b[2m  first load is slow; /exit or Ctrl+C returns to Zoko57\x1b[0m\n");
                let _ = out.flush();
                match c.status() {
                    Ok(_) => {}
                    Err(e) => {
                        eprintln!("\x1b[1;31mbackend failed to start: {e}\x1b[0m");
                    }
                }
            }
            Err(e) => {
                eprintln!("\n\x1b[1;31m✗ cannot launch {}: {e}\x1b[0m", m.label);
            }
        }
        print!("\n\x1b[2mpress enter to return…\x1b[0m");
        let _ = out.flush();
        let mut buf = String::new();
        let _ = io::stdin().read_line(&mut buf);
    }
    // restart the server we paused
    if let Some(u) = paused_unit {
        stats::unit_ctl("start", &u);
    }
    app.refresh_running();
    // restore TUI
    *term = setup()?;
    term.clear()?;
    Ok(())
}
