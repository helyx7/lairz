#![allow(dead_code)]
mod app;
mod backend;
mod config;
mod model;
mod stats;
mod ui;

use app::{App, Screen};
use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind},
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
    let mut term = setup()?;
    let mut app = App::new();
    let res = run(&mut term, &mut app);
    teardown(&mut term)?;
    res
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
