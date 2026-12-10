#![allow(dead_code)]
mod app;
mod art;
mod backend;
mod chat;
mod convo;
mod clipboard;
mod stream;
mod tool_view;
mod tools;
mod theme;
mod config;
mod font;
mod launchd;
mod macos;
mod mcp;
mod markdown;
mod memory;
mod model;
mod paths;
mod profile;
mod loader;
mod sampler;
mod server;
mod setup;
mod signals;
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
            "update" => return report_update(cmd_update(false)),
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
            #[cfg(debug_assertions)]
            "fake-server" => {
                let Some(script) = args.get(2) else {
                    eprintln!("usage: lairz fake-server <script.json>");
                    return Ok(());
                };
                let port = tools::fake::serve(std::path::PathBuf::from(script));
                println!("port {port}");
                io::stdout().flush()?;
                loop {
                    std::thread::park();
                }
            }
            #[cfg(debug_assertions)]
            "fake-mcp" => {
                let Some(script) = args.get(2) else {
                    eprintln!("usage: lairz fake-mcp <script.json>");
                    return Ok(());
                };
                mcp::fake::run(std::path::Path::new(script));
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

    // SIGHUP / SIGTERM / SIGINT: quit through the normal path (see signals.rs)
    signals::install();
    signals::spawn_watchdog();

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
    signals::loop_returned(); // the watchdog stands down from here
    app.mcp.shutdown(); // MCP server process groups go with LairZ
    teardown(&mut term)?;
    res?;
    if app.do_update {
        // accepted in the update popup: rebuild, then restart into the new binary
        report_update(cmd_update(true))?; // the start-up check already fetched origin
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

/// cargo flags for `lairz update`: the same as install.sh (`--locked` keeps
/// the versions pinned in Cargo.lock; without it the lock may be updated).
fn update_build_args(manifest: &std::path::Path, locked: bool) -> Vec<std::ffi::OsString> {
    let mut v: Vec<std::ffi::OsString> = vec!["build".into(), "--release".into()];
    if locked {
        v.push("--locked".into());
    }
    v.push("--manifest-path".into());
    v.push(manifest.as_os_str().to_os_string());
    v
}

/// How the release build went.
#[derive(Debug)]
enum Build {
    /// built with --locked, as install.sh does
    Locked,
    /// --locked failed, the retry without it worked
    Unlocked,
    /// both attempts failed
    Failed,
}

/// Shown when the build only worked without --locked.
const LOCK_WARNING: &str = "⚠ Cargo.lock was out of date: built without --locked";

/// Build the release binary. `run` runs cargo with these args and says
/// whether it succeeded. One retry without --locked, and no more.
fn build_release(
    manifest: &std::path::Path,
    mut run: impl FnMut(&[std::ffi::OsString]) -> bool,
) -> Build {
    if run(&update_build_args(manifest, true)) {
        Build::Locked
    } else if run(&update_build_args(manifest, false)) {
        Build::Unlocked
    } else {
        Build::Failed
    }
}

/// Shown when the source moved to `new` but the build failed, so the
/// installed binary is still `old`.
fn stuck_message(new: &str, old: &str) -> String {
    format!(
        "source moved to v{new}, but the installed binary is still v{old}.\n\
         Try again: run `lairz update`, or from the source folder run ./install.sh"
    )
}

/// What `lairz update` does with the local branch against origin/main.
#[derive(Debug, PartialEq)]
enum Sync {
    /// local already contains origin/main; local commits kept
    UpToDate,
    /// local was behind: fast-forwarded
    FastForward,
    /// local commits replayed on top of origin/main
    Replay,
    /// diverged, but local changes are not committed: nothing changed
    DirtyStop,
    /// diverged and the replay conflicts: aborted, nothing changed
    ConflictStop,
}

/// Pick the outcome from the checks. A check that was not run counts as false.
fn sync_outcome(is_ancestor: bool, ff_ok: bool, clean: bool, rebase_ok: bool) -> Sync {
    if is_ancestor {
        Sync::UpToDate
    } else if ff_ok {
        Sync::FastForward
    } else if !clean {
        Sync::DirtyStop
    } else if rebase_ok {
        Sync::Replay
    } else {
        Sync::ConflictStop
    }
}

/// Bring the local branch onto origin/main without losing local commits.
/// Shared by both `lairz update` paths. Git's own diverging hint is silenced
/// and its output is captured, so the user only sees the plain message.
fn sync_with_origin(repo: &std::path::Path) -> io::Result<()> {
    use std::process::{Command, Output};
    let r = repo.to_str().unwrap();
    let run = |args: &[&str]| -> io::Result<Output> { Command::new("git").args(["-C", r]).args(args).output() };
    let is_ancestor = run(&["merge-base", "--is-ancestor", "origin/main", "HEAD"])?.status.success();
    let ff_ok = !is_ancestor
        && run(&["-c", "advice.diverging=false", "merge", "--ff-only", "-q", "origin/main"])?.status.success();
    let clean = !is_ancestor && !ff_ok && run(&["status", "--porcelain"])?.stdout.is_empty();
    let rebase_ok =
        clean && run(&["-c", "advice.diverging=false", "rebase", "-q", "origin/main"])?.status.success();
    match sync_outcome(is_ancestor, ff_ok, clean, rebase_ok) {
        Sync::UpToDate => println!("\x1b[2m▶ already up to date with origin/main (local commits kept)\x1b[0m"),
        Sync::FastForward => println!("\x1b[2m▶ git merge\x1b[0m"),
        Sync::Replay => println!("\x1b[1;33mlocal commits replayed on top of origin/main (not pushed)\x1b[0m"),
        Sync::DirtyStop => {
            return Err(io::Error::other(format!(
                "update stopped: local changes not committed and your branch differs from origin/main. \
                 Nothing was changed. Commit or stash in {}, then run `lairz update` again.",
                repo.display()
            )));
        }
        Sync::ConflictStop => {
            let _ = run(&["rebase", "--abort"]);
            return Err(io::Error::other(format!(
                "update stopped: your local commits conflict with origin/main. Nothing was changed. \
                 Fix in {} (git rebase origin/main) then run `lairz update` again.",
                repo.display()
            )));
        }
    }
    Ok(())
}

/// Print an update error in red and exit 1, instead of Rust's `Error: Custom { .. }`.
fn report_update(r: io::Result<()>) -> io::Result<()> {
    if let Err(e) = &r {
        eprintln!("\x1b[1;31m{e}\x1b[0m");
        std::process::exit(1);
    }
    r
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
        sync_with_origin(&repo)?;
    } else {
        // fetch + sync to origin/main, not `git pull`: with
        // pull.rebase=true and a second fetch running at the same time
        // (FETCH_HEAD with several branches) pull fails with
        // "Cannot rebase onto multiple branches"
        step(
            "git fetch",
            Command::new("git").args(["-C", repo.to_str().unwrap(), "fetch", "--quiet", "origin", "main"]),
        )?;
        sync_with_origin(&repo)?;
    }
    let built = build_release(&repo.join("Cargo.toml"), |args| {
        let locked = if args.iter().any(|a| a.to_str() == Some("--locked")) { " --locked" } else { "" };
        println!("\x1b[2m▶ cargo build --release{locked}\x1b[0m");
        Command::new("cargo")
            .args(args)
            .current_dir(&repo)
            .status()
            .map(|st| st.success())
            .unwrap_or(false)
    });
    match built {
        Build::Locked => {}
        Build::Unlocked => println!("\x1b[1;33m{LOCK_WARNING}\x1b[0m"),
        Build::Failed => {
            let new = std::fs::read_to_string(repo.join("VERSION")).map(|v| v.trim().to_string()).unwrap_or_else(|_| "?".into());
            println!("\x1b[1;31m{}\x1b[0m", stuck_message(&new, &old));
            return Err(io::Error::other("cargo build failed"));
        }
    }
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
        // a stop signal (terminal closed, kill) counts as the q key
        if signals::stop_requested() {
            app.quit = true;
        }
        if app.quit {
            return Ok(());
        }

        app.poll_update();

        // drain streaming tokens into the transcript
        if app.streaming {
            app.drain_stream();
        }
        // a tool running for the agent loop: take its result when it is done
        app.poll_tools();
        app.poll_skills();

        // chat: a loading server's progress (and a held message)
        if app.loading.is_some() {
            // the skills page opened from the chat keeps the chat waiting
            if app.screen == Screen::Chat || (app.screen == Screen::Skills && app.skills.from == Screen::Chat) {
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
        } else if app.streaming || app.convo.running.is_some() {
            33 // turning pyramid: ~30 fps
        } else if app.toast_moving() {
            16 // toast sliding: ~60 fps
        } else if app.toast.is_some() {
            100
        } else if app.loading.is_some() || app.skills.job.is_some() {
            120 // loading bar + spinner, or a git job
        } else if app.screen == Screen::Stats {
            200 // pick up each 1 s snapshot quickly
        } else if matches!(app.screen, Screen::Chat | Screen::Wizard) {
            (app::BLINK_MS as u64) / 2 // cursor blink
        } else {
            1000
        };
        // wait in short slices so a stop signal ends the loop within ~50 ms
        let ready = signals::wait_for_input(Duration::from_millis(timeout), signals::stop_requested, |d| {
            event::poll(d)
        })?;
        if ready {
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
                    handle_paste(app, &text);
                }
                // a pasted git URL
                Event::Paste(text) if app.screen == Screen::Skills => {
                    if let Some(url) = app.skills.url.as_mut() {
                        url.push_str(text.trim());
                    }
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

/// A paste into the chat. While an approval question is open the paste
/// goes into its note line if that is open, and is dropped otherwise.
fn handle_paste(app: &mut App, text: &str) {
    let clean: String = text
        .replace("\r\n", "\n")
        .chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
        .collect();
    if app.convo.approval.is_some() || app.convo.loop_ask.is_some() || app.convo.user_ask.is_some() {
        if let Some(note) = app.approval_ui.tell.as_mut() {
            note.push_str(&clean);
        }
        return;
    }
    app.insert_str(&clean);
}

/// What a key did in the note line of a choice popup.
enum NoteKey {
    /// ⏎: the note, trimmed
    Send(String),
    /// esc: close the note line
    Back,
    /// typing or editing: only the text changed
    Typing,
}

/// The note line of a choice popup (approval, LOOP?, ask_user): type, backspace, ⏎ sends, esc closes.
fn note_key(text: &mut String, k: KeyEvent) -> NoteKey {
    match k.code {
        KeyCode::Enter => NoteKey::Send(text.trim().to_string()),
        KeyCode::Esc => NoteKey::Back,
        KeyCode::Backspace => {
            text.pop();
            NoteKey::Typing
        }
        KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::CONTROL) => {
            text.push(c);
            NoteKey::Typing
        }
        _ => NoteKey::Typing,
    }
}

/// Approval popup: 1-4 choose, ↑↓ + ⏎ pick, PgUp/PgDn scroll the body, esc = no.
/// After "4" the keys type the note for the model (⏎ sends, esc goes back).
fn handle_approval_key(app: &mut App, k: KeyEvent) {
    use convo::{shown_options, Choice};
    let Some(always) = app.convo.approval.as_ref().map(|a| a.always) else { return };
    let opts = shown_options(always);
    if let Some(text) = app.approval_ui.tell.as_mut() {
        match note_key(text, k) {
            NoteKey::Send(note) => {
                let choice = if note.is_empty() { Choice::Deny } else { Choice::Tell(note) };
                app.answer_approval(choice);
            }
            NoteKey::Back => app.approval_ui.tell = None,
            NoteKey::Typing => {}
        }
        return;
    }
    let ui = &mut app.approval_ui;
    match k.code {
        KeyCode::Esc => app.answer_approval(Choice::Deny),
        KeyCode::Up => ui.sel = ui.sel.saturating_sub(1),
        KeyCode::Down => ui.sel = (ui.sel + 1).min(opts.len() - 1),
        KeyCode::PageUp => ui.scroll = ui.scroll.saturating_sub(5),
        KeyCode::PageDown => ui.scroll = (ui.scroll + 5).min(ui.max_scroll.get()),
        KeyCode::Enter => {
            let key = opts[ui.sel.min(opts.len() - 1)];
            approval_pick(app, key);
        }
        KeyCode::Char(c) if opts.contains(&c) => approval_pick(app, c),
        _ => {}
    }
}

/// Loop popup: 1 keep going, 2 stop, 3 tell it (then type the note, ⏎ sends).
/// ↑↓ + ⏎ pick, PgUp/PgDn scroll the calls, esc stops (or closes the note line).
fn handle_loop_key(app: &mut App, k: KeyEvent) {
    use convo::{LoopChoice, LOOP_OPTIONS};
    if let Some(text) = app.approval_ui.tell.as_mut() {
        match note_key(text, k) {
            // an empty note sends nothing: the popup stays open
            NoteKey::Send(note) if !note.is_empty() => app.answer_loop(LoopChoice::Tell(note)),
            NoteKey::Send(_) | NoteKey::Typing => {}
            NoteKey::Back => app.approval_ui.tell = None,
        }
        return;
    }
    let ui = &mut app.approval_ui;
    let last = LOOP_OPTIONS.len() - 1;
    match k.code {
        KeyCode::Esc => app.answer_loop(LoopChoice::Stop),
        KeyCode::Up => ui.sel = ui.sel.saturating_sub(1),
        KeyCode::Down => ui.sel = (ui.sel + 1).min(last),
        KeyCode::PageUp => ui.scroll = ui.scroll.saturating_sub(5),
        KeyCode::PageDown => ui.scroll = (ui.scroll + 5).min(ui.max_scroll.get()),
        KeyCode::Enter => {
            let key = LOOP_OPTIONS[ui.sel.min(last)].0;
            loop_pick(app, key);
        }
        KeyCode::Char(c) if LOOP_OPTIONS.iter().any(|(k, _)| *k == c) => loop_pick(app, c),
        _ => {}
    }
}

/// ask_user popup: the options, then "other…" (type the answer, ⏎ sends).
/// A number or ↑↓ + ⏎ picks; with `multi` a number or space ticks and ⏎ sends
/// the ticked ones. esc skips the question (or closes the note line).
fn handle_user_ask_key(app: &mut App, k: KeyEvent) {
    let Some(q) = app.convo.user_ask.as_mut() else { return };
    let other = q.options.len(); // the row after the options
    let ticked = |q: &convo::UserAsk| -> Vec<String> {
        q.options.iter().zip(&q.ticked).filter(|(_, on)| **on).map(|(o, _)| o.clone()).collect()
    };
    if let Some(text) = app.approval_ui.tell.as_mut() {
        match note_key(text, k) {
            // an empty answer sends nothing: the popup stays open
            NoteKey::Send(note) if !note.is_empty() => {
                let mut all = ticked(q);
                all.push(format!("other: {note}"));
                app.answer_user(Some(all.join("\n")));
            }
            NoteKey::Send(_) | NoteKey::Typing => {}
            NoteKey::Back => app.approval_ui.tell = None,
        }
        return;
    }
    let ui = &mut app.approval_ui;
    let number = match k.code {
        KeyCode::Char(c) => c.to_digit(10).map(|n| n as usize).filter(|n| (1..=other + 1).contains(n)),
        _ => None,
    };
    let row = match k.code {
        KeyCode::Esc => return app.answer_user(None),
        KeyCode::Up => return ui.sel = ui.sel.saturating_sub(1),
        KeyCode::Down => return ui.sel = (ui.sel + 1).min(other),
        KeyCode::PageUp => return ui.scroll = ui.scroll.saturating_sub(5),
        KeyCode::PageDown => return ui.scroll = (ui.scroll + 5).min(ui.max_scroll.get()),
        KeyCode::Enter => ui.sel.min(other),
        KeyCode::Char(' ') if q.multi => ui.sel.min(other),
        _ => match number {
            Some(n) => n - 1,
            None => return,
        },
    };
    if row == other {
        ui.sel = other;
        ui.tell = Some(String::new());
    } else if !q.multi {
        let picked = q.options[row].clone();
        app.answer_user(Some(picked));
    } else if k.code == KeyCode::Enter {
        let mut all = ticked(q);
        if all.is_empty() {
            all.push(q.options[row].clone());
        }
        app.answer_user(Some(all.join("\n")));
    } else {
        q.ticked[row] = !q.ticked[row];
        ui.sel = row;
    }
}

/// Act on a loop option by its key.
fn loop_pick(app: &mut App, key: char) {
    use convo::LoopChoice;
    match key {
        '1' => app.answer_loop(LoopChoice::Keep),
        '2' => app.answer_loop(LoopChoice::Stop),
        _ => app.approval_ui.tell = Some(String::new()),
    }
}

/// Act on an approval option by its key.
fn approval_pick(app: &mut App, key: char) {
    use convo::Choice;
    match key {
        '1' => app.answer_approval(Choice::Once),
        '2' => app.answer_approval(Choice::Task),
        '3' => app.answer_approval(Choice::Chat),
        _ => app.approval_ui.tell = Some(String::new()),
    }
}

fn handle_key(app: &mut App, k: KeyEvent) {
    let code = k.code;
    // approval question over the chat: it takes every key until answered
    if app.convo.approval.is_some() {
        handle_approval_key(app, k);
        return;
    }
    // loop popup: the held call waits for the answer
    if app.convo.loop_ask.is_some() {
        handle_loop_key(app, k);
        return;
    }
    // the model's own question
    if app.convo.user_ask.is_some() {
        handle_user_ask_key(app, k);
        return;
    }
    // forget popup: y = forget, esc = keep
    if app.forget_ask.is_some() {
        match code {
            KeyCode::Char('y') | KeyCode::Enter => app.answer_forget(true),
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('q') => app.answer_forget(false),
            _ => {}
        }
        return;
    }
    // remember popup (after FORGET?): y = save, esc = skip
    if app.remember_ask.is_some() && app.forget_ask.is_none() {
        match code {
            KeyCode::Char('y') | KeyCode::Enter => app.answer_remember(true),
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('q') => app.answer_remember(false),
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
    if app.screen == Screen::Skills {
        handle_skills_key(app, k);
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
        Screen::Chat | Screen::Wizard | Screen::Profiles | Screen::Skills => {}
    }
}

/// Skills page. The URL line and the delete question take every key.
fn handle_skills_key(app: &mut App, k: KeyEvent) {
    if let Some(url) = app.skills.url.as_mut() {
        match note_key(url, k) {
            NoteKey::Send(u) if u.is_empty() => app.skills.url = None,
            NoteKey::Send(u) => app.skills_add(&u),
            NoteKey::Back => app.skills.url = None,
            NoteKey::Typing => {}
        }
        return;
    }
    if app.skills.confirm {
        match k.code {
            KeyCode::Char('y') | KeyCode::Enter => {
                app.skills.confirm = false;
                app.skills_delete();
            }
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('q') => app.skills.confirm = false,
            _ => {}
        }
        return;
    }
    let n = app.skills.rows.len().max(1);
    match k.code {
        KeyCode::Up | KeyCode::Char('k') => app.skills.idx = (app.skills.idx + n - 1) % n,
        KeyCode::Down | KeyCode::Char('j') => app.skills.idx = (app.skills.idx + 1) % n,
        KeyCode::Char(' ') => app.skills_toggle_auto(),
        KeyCode::Enter => app.skills_use(),
        KeyCode::Char('a') => app.skills.url = Some(String::new()),
        KeyCode::Char('u') => app.skills_update(),
        KeyCode::Char('i') => app.skills.report = vec![app.skills_import()],
        KeyCode::Char('d') => app.skills.confirm = !app.skills.rows.is_empty(),
        KeyCode::Char('?') => app.help_open = true,
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Esc => app.screen = app.skills.from,
        _ => {}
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
            KeyCode::Char(c) if c.is_ascii_digit() && !typing => {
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
/// Wait for a launched chat program. A stop signal kills it first, so it does
/// not outlive LairZ. (Only the direct child: a program that starts its own
/// children may leave them behind.)
fn wait_child(c: &mut std::process::Child) {
    loop {
        if signals::stop_requested() {
            let _ = c.kill();
            let _ = c.wait();
            return;
        }
        match c.try_wait() {
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            _ => return, // finished, or cannot be waited on
        }
    }
}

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
                        if let Ok(mut child) = c.spawn() {
                            wait_child(&mut child);
                        }
                    }
                    Err(e) => {
                        eprintln!("\n\x1b[1;31m✗ cannot launch {}: {e}\x1b[0m", m.label);
                    }
                }
            }
        }
        // a stop signal skips the prompt: LairZ is quitting
        if !signals::stop_requested() {
            print!("\n\x1b[2mpress enter to return…\x1b[0m");
            let _ = io::stdout().flush();
            let mut buf = String::new();
            let _ = io::stdin().read_line(&mut buf);
        }
    }
    app.refresh_running();
    *term = setup()?;
    term.clear()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn update_retries_once_without_lock_and_warns() {
        use super::{build_release, update_build_args, Build, LOCK_WARNING};
        let m = std::path::Path::new("/src/lairz/Cargo.toml");
        let mut calls: Vec<Vec<String>> = Vec::new();
        // locked build works: no retry
        calls.clear();
        let got = build_release(m, |a| {
            calls.push(a.iter().map(|x| x.to_string_lossy().into_owned()).collect());
            true
        });
        assert!(matches!(got, Build::Locked));
        assert_eq!(calls.len(), 1);
        assert!(calls[0].contains(&"--locked".to_string()));
        // locked fails, plain works: one retry without --locked
        calls.clear();
        let got = build_release(m, |a| {
            calls.push(a.iter().map(|x| x.to_string_lossy().into_owned()).collect());
            calls.len() > 1
        });
        assert!(matches!(got, Build::Unlocked));
        assert_eq!(calls.len(), 2);
        assert!(!calls[1].contains(&"--locked".to_string()));
        assert_eq!(calls[1], update_build_args(m, false).iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>());
        assert!(LOCK_WARNING.contains("Cargo.lock was out of date: built without --locked"));
        // both fail: give up after the retry
        calls.clear();
        let got = build_release(m, |a| {
            calls.push(a.iter().map(|x| x.to_string_lossy().into_owned()).collect());
            false
        });
        assert!(matches!(got, Build::Failed));
        assert_eq!(calls.len(), 2);
    }

    #[test]
    fn stuck_message_says_what_happened_and_how_to_retry() {
        use super::stuck_message;
        let m = stuck_message("0.2.0", "0.1.0");
        assert!(m.contains("source moved to v0.2.0"), "{m}");
        assert!(m.contains("installed binary is still v0.1.0"), "{m}");
        assert!(m.contains("lairz update"), "{m}");
        assert!(m.contains("./install.sh"), "{m}");
    }

    #[test]
    fn sync_picks_the_safe_action_for_each_state() {
        use super::{sync_outcome, Sync};
        // local already has origin/main (also when equal): keep local commits
        assert_eq!(sync_outcome(true, false, false, false), Sync::UpToDate);
        // local behind: fast-forward
        assert_eq!(sync_outcome(false, true, true, false), Sync::FastForward);
        // diverged with a dirty tree: never rebase
        assert_eq!(sync_outcome(false, false, false, false), Sync::DirtyStop);
        // diverged, clean, replay works
        assert_eq!(sync_outcome(false, false, true, true), Sync::Replay);
        // diverged, clean, replay conflicts
        assert_eq!(sync_outcome(false, false, true, false), Sync::ConflictStop);
    }

    #[test]
    fn update_builds_locked_like_install_sh() {
        use super::update_build_args;
        let args = update_build_args(std::path::Path::new("/src/lairz/Cargo.toml"), true);
        let got: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            got,
            ["build", "--release", "--locked", "--manifest-path", "/src/lairz/Cargo.toml"]
        );
    }

    use super::handle_key;
    use crate::app::{App, Role};
    use crate::config::Config;
    use crate::convo::Approval;
    use crate::model::{Backend, Model};
    use crate::tools::guard::Scope;
    use crate::tools::ToolCall;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use serde_json::json;

    fn app() -> App {
        crate::paths::use_test_root("main-keys");
        let m = Model {
            name: "t".into(),
            label: "Test Model".into(),
            size: String::new(),
            backend: Backend::LlamaCpp,
            path: "/nonexistent".into(),
            mmproj: None,
            port: 1,
            ctx: None,
            threads: Some(1),
            unit: None,
            note: None,
            tools: true,
        };
        let mut a = App::bare(Config::default(), vec![m], vec![("".into(), false)]);
        a.enter_chat(0);
        a.tool_ctx.cwd = std::env::temp_dir();
        a.tool_ctx.shell = "/bin/sh".into();
        a
    }

    fn asking(a: &mut App) {
        a.convo.approval = Some(Approval::new(ToolCall { id: "c1".into(), name: "shell".into(), args: json!({"cmd": "echo hi"}) }, None, false, &a.tool_ctx));
    }

    fn press(a: &mut App, c: KeyCode) {
        handle_key(a, KeyEvent::new(c, KeyModifiers::NONE));
    }

    fn loop_asking(a: &mut App) {
        let call = ToolCall { id: "c9".into(), name: "shell".into(), args: json!({"cmd": "git remote -v"}) };
        a.convo.loop_ask = Some(crate::convo::LoopAsk { held: call.clone(), cycle: vec![call] });
    }

    #[test]
    fn loop_popup_keys() {
        // 1 keeps going: the popup closes, the call is no longer held
        let mut a = app();
        loop_asking(&mut a);
        press(&mut a, KeyCode::Char('1'));
        assert!(a.convo.loop_ask.is_none(), "keep going closes the popup");
        // 2 stops
        let mut a = app();
        loop_asking(&mut a);
        press(&mut a, KeyCode::Char('2'));
        assert!(a.convo.loop_ask.is_none());
        assert!(!a.busy(), "stop ends the task");
        // esc stops
        let mut a = app();
        loop_asking(&mut a);
        press(&mut a, KeyCode::Esc);
        assert!(a.convo.loop_ask.is_none());
        // 3 opens the note line: typing, then enter sends it; an empty note does nothing
        let mut a = app();
        loop_asking(&mut a);
        press(&mut a, KeyCode::Char('3'));
        assert_eq!(a.approval_ui.tell.as_deref(), Some(""));
        press(&mut a, KeyCode::Enter);
        assert!(a.convo.loop_ask.is_some(), "empty note: still asking");
        press(&mut a, KeyCode::Char('o'));
        press(&mut a, KeyCode::Char('k'));
        assert_eq!(a.approval_ui.tell.as_deref(), Some("ok"));
        press(&mut a, KeyCode::Enter);
        assert!(a.convo.loop_ask.is_none(), "note sent");
    }

    #[test]
    fn approval_is_answered_before_remember() {
        use crate::memory;
        let mut a = app();
        let pr = memory::profile_path(&a.cfg.profile);
        let _ = std::fs::remove_file(&pr);
        asking(&mut a);
        a.remember_ask = Some(vec![(pr.clone(), "Likes green tea".into())]);
        press(&mut a, KeyCode::Enter); // the approval, not the remember popup
        assert!(a.convo.approval.is_none());
        assert!(a.remember_ask.is_some(), "still pending");
        assert!(memory::load(&pr).is_empty());
        press(&mut a, KeyCode::Char('y'));
        assert_eq!(memory::load(&pr), vec!["Likes green tea"]);
        assert!(a.remember_ask.is_none());
    }

    #[test]
    fn forget_is_answered_before_remember() {
        use crate::memory;
        let mut a = app();
        let (g, pr) = (memory::global_path(), memory::profile_path(&a.cfg.profile));
        let _ = std::fs::remove_file(&g);
        let _ = std::fs::remove_file(&pr);
        memory::add(&g, "Runs CachyOS");
        a.forget_ask = Some(vec![(g.clone(), "Runs CachyOS".into())]);
        a.remember_ask = Some(vec![(pr.clone(), "Likes green tea".into())]);
        press(&mut a, KeyCode::Char('y')); // forget first
        assert!(memory::load(&g).is_empty(), "forgotten");
        assert!(a.forget_ask.is_none());
        assert!(a.remember_ask.is_some(), "remember still waits");
        press(&mut a, KeyCode::Char('n')); // remember: skip
        assert!(a.remember_ask.is_none());
        assert!(memory::load(&pr).is_empty(), "skipped, not saved");
    }

    #[test]
    fn key_3_allows_for_the_chat() {
        let mut a = app();
        asking(&mut a);
        press(&mut a, KeyCode::Char('3'));
        assert!(a.convo.approval.is_none());
        assert!(a.convo.grants.iter().any(|g| g.scope == Scope::Chat), "chat grant stored");
    }

    #[test]
    fn key_4_sends_typed_text_to_the_model() {
        let mut a = app();
        asking(&mut a);
        press(&mut a, KeyCode::Char('4'));
        for c in "use cargo check".chars() {
            press(&mut a, KeyCode::Char(c));
        }
        press(&mut a, KeyCode::Enter);
        assert!(a.convo.approval.is_none());
        let t = a.msgs.iter().rev().find(|m| m.role == Role::Tool).expect("tool message");
        assert!(t.text.contains("use cargo check"), "{}", t.text);
        assert!(!t.tool_ok);
    }

    fn always_asking(a: &mut App) {
        a.convo.approval = Some(Approval::new(ToolCall { id: "c1".into(), name: "shell".into(), args: json!({"cmd": "echo hi"}) }, Some("always asks: shell".into()), true, &a.tool_ctx));
    }

    #[test]
    fn always_ask_ignores_keys_2_and_3() {
        let mut a = app();
        always_asking(&mut a);
        press(&mut a, KeyCode::Char('2'));
        press(&mut a, KeyCode::Char('3'));
        assert!(a.convo.approval.is_some(), "still asking");
        assert!(a.convo.grants.is_empty(), "no grant stored");
    }

    #[test]
    fn always_ask_arrows_then_enter_on_hidden_option_does_nothing() {
        let mut a = app();
        always_asking(&mut a);
        // shown: 1 and 4 only; down twice must not reach a hidden option
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Enter);
        assert!(a.convo.approval.is_some(), "option 4 opened its line, still asking");
        assert!(a.approval_ui.tell.is_some(), "option 4 is the last shown one");
        assert!(a.convo.grants.is_empty(), "no grant stored");
    }

    #[test]
    fn always_ask_key_1_runs_once_without_grant() {
        let mut a = app();
        always_asking(&mut a);
        press(&mut a, KeyCode::Char('1'));
        assert!(a.convo.approval.is_none());
        let t = std::time::Instant::now();
        while a.convo.running.is_some() {
            a.poll_tools();
            assert!(t.elapsed() < std::time::Duration::from_secs(10), "tool did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let res = a.msgs.iter().find(|m| m.role == Role::Tool && m.tool_id.as_deref() == Some("c1"));
        assert!(res.is_some_and(|m| m.tool_ok && m.text.contains("hi")), "the call ran and its result is there");
        assert!(a.convo.grants.is_empty(), "allow once stores no grant");
    }

    #[test]
    fn paste_while_asking_does_not_reach_chat_input() {
        let mut a = app();
        always_asking(&mut a);
        super::handle_paste(&mut a, "rm -rf /\n");
        assert!(a.input.is_empty(), "chat input untouched");
        assert!(a.convo.approval.is_some(), "paste does not answer");
    }

    #[test]
    fn paste_goes_into_open_tell_line() {
        let mut a = app();
        always_asking(&mut a);
        press(&mut a, KeyCode::Char('4'));
        super::handle_paste(&mut a, "use\tcargo\ncheck");
        assert!(a.input.is_empty(), "chat input untouched");
        assert_eq!(a.approval_ui.tell.as_deref(), Some("use cargo check"));
    }

    #[test]
    fn esc_in_tell_line_goes_back_to_options() {
        let mut a = app();
        asking(&mut a);
        press(&mut a, KeyCode::Char('4'));
        press(&mut a, KeyCode::Esc);
        assert!(a.convo.approval.is_some(), "still asking");
        assert!(a.approval_ui.tell.is_none(), "input closed");
        press(&mut a, KeyCode::Esc);
        assert!(a.convo.approval.is_none(), "esc again says no");
    }

    mod skills_page {
        use crate::app::{App, Screen};
        use crate::config::Config;
        use crate::model::{Backend, Model};
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use std::time::{Duration, Instant};

        fn app() -> App {
            crate::paths::use_test_root("skpage");
            let m = Model {
                name: "t".into(),
                label: "Test Model".into(),
                size: String::new(),
                backend: Backend::LlamaCpp,
                path: "/nonexistent".into(),
                mmproj: None,
                port: 1,
                ctx: None,
                threads: None,
                unit: None,
                note: None,
                tools: true,
            };
            let mut a = App::bare(Config::default(), vec![m], vec![("".into(), false)]);
            for (f, n) in [("a", "alpha"), ("b", "beta")] {
                let d = crate::skills::dir().join(f);
                std::fs::create_dir_all(&d).unwrap();
                std::fs::write(d.join("SKILL.md"), format!("---\nname: {n}\ndescription: about {n}\n---\nFirst line of {n}")).unwrap();
            }
            a.enter_chat(0);
            a
        }

        fn key(a: &mut App, c: KeyCode) {
            super::super::handle_key(a, KeyEvent::new(c, KeyModifiers::NONE));
        }

        fn typed(a: &mut App, s: &str) {
            s.chars().for_each(|c| key(a, KeyCode::Char(c)));
        }

        fn screen(a: &App, w: u16, h: u16) -> String {
            let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
            t.draw(|f| crate::ui::draw(f, a)).unwrap();
            let b = t.backend().buffer();
            (0..h).map(|y| (0..w).map(|x| b[(x, y)].symbol()).collect::<String>() + "\n").collect()
        }

        #[test]
        fn command_opens_the_page_space_toggles_auto_and_esc_goes_back() {
            let mut a = app();
            assert!(Config::default().skills_auto.is_empty(), "no skill is auto by default");
            a.chat_command("/skills");
            assert!(a.screen == Screen::Skills && a.picker.is_none());
            let s = screen(&a, 130, 40);
            for want in ["SKILLS", "alpha", "beta", "folder", "about alpha", "First line of alpha", "space"] {
                assert!(s.contains(want), "{want}:\n{s}");
            }
            key(&mut a, KeyCode::Down);
            key(&mut a, KeyCode::Char(' '));
            assert_eq!(a.cfg.skills_auto, ["b"], "by folder");
            assert_eq!(Config::load().skills_auto, ["b"], "saved");
            assert!(screen(&a, 130, 40).contains("auto ✓"));
            key(&mut a, KeyCode::Char(' '));
            assert!(Config::load().skills_auto.is_empty());
            key(&mut a, KeyCode::Esc);
            assert!(a.screen == Screen::Chat);
            // narrow and tiny windows still draw
            a.chat_command("/skills");
            for (w, h) in [(60, 40), (60, 14), (20, 6)] {
                screen(&a, w, h);
            }
        }

        #[test]
        fn enter_uses_the_skill_in_the_chat_it_came_from() {
            let mut a = app();
            a.chat_command("/skills");
            key(&mut a, KeyCode::Enter);
            assert!(a.screen == Screen::Chat);
            assert_eq!(a.active_skill.as_ref().map(|s| s.name.as_str()), Some("alpha"));
        }

        #[test]
        fn menu_row_opens_the_page_and_enter_asks_for_a_chat() {
            let mut a = app();
            a.screen = Screen::Menu;
            a.menu_idx = a.models.len() + 2; // settings, profiles, skills
            assert!(screen(&a, 130, 40).contains("skills"));
            key(&mut a, KeyCode::Enter);
            assert!(a.screen == Screen::Skills);
            key(&mut a, KeyCode::Enter);
            assert!(a.screen == Screen::Skills && a.active_skill.is_none());
            assert!(a.toast.as_ref().is_some_and(|(m, _)| m.contains("open a model")));
            key(&mut a, KeyCode::Esc);
            assert!(a.screen == Screen::Menu);
            // the rows after it still do what they say
            a.menu_idx = a.menu_len() - 1;
            key(&mut a, KeyCode::Enter);
            assert!(a.quit);
        }

        #[test]
        fn delete_asks_first_and_also_forgets_auto() {
            let mut a = app();
            a.chat_command("/skills alpha");
            a.chat_command("/skills");
            key(&mut a, KeyCode::Char(' '));
            key(&mut a, KeyCode::Char('d'));
            assert!(screen(&a, 100, 40).contains("DELETE SKILL?"));
            key(&mut a, KeyCode::Char('q'));
            assert!(!a.quit && crate::skills::dir().join("a").exists(), "q cancels");
            key(&mut a, KeyCode::Char('d'));
            key(&mut a, KeyCode::Char('y'));
            assert!(!crate::skills::dir().join("a").exists());
            assert_eq!(std::fs::read_dir(crate::skills::trash_dir()).unwrap().count(), 1);
            assert!(a.cfg.skills_auto.is_empty() && a.active_skill.is_none());
            assert_eq!(a.skills.rows.len(), 1);
        }

        #[test]
        fn broken_link_is_listed_and_deletable() {
            let mut a = app();
            std::os::unix::fs::symlink("/nonexistent/skill", crate::skills::dir().join("zz")).unwrap();
            a.chat_command("/skills");
            a.skills.idx = 2;
            assert!(screen(&a, 130, 40).contains("broken"));
            key(&mut a, KeyCode::Char(' '));
            key(&mut a, KeyCode::Enter);
            assert!(a.cfg.skills_auto.is_empty() && a.active_skill.is_none() && a.screen == Screen::Skills);
            key(&mut a, KeyCode::Char('d'));
            key(&mut a, KeyCode::Char('y'));
            assert!(crate::skills::dir().join("zz").symlink_metadata().is_err());
            assert!(!crate::skills::trash_dir().exists());
        }

        #[test]
        fn a_finished_job_keeps_the_same_skill_selected() {
            let mut a = app();
            a.chat_command("/skills");
            key(&mut a, KeyCode::Down); // beta
            key(&mut a, KeyCode::Char('d'));
            // a clone ends while the question is open and adds a row above
            let d = crate::skills::dir().join("0");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("SKILL.md"), "---\nname: aaa\n---\nx").unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(crate::skills::AddReport { added: vec!["0".into()], lines: vec!["done".into()] }).unwrap();
            a.skills.job = Some(rx);
            a.cfg.skills_auto = vec!["0".into()]; // a leftover of an older skill
            a.poll_skills();
            assert!(a.cfg.skills_auto.is_empty(), "a new skill is never auto");
            assert_eq!(a.skills.rows[a.skills.idx].name, "beta");
            key(&mut a, KeyCode::Char('y'));
            assert!(!crate::skills::dir().join("b").exists() && crate::skills::dir().join("a").exists());
        }

        #[test]
        fn url_input_and_background_job() {
            let mut a = app();
            a.chat_command("/skills");
            key(&mut a, KeyCode::Char('a'));
            typed(&mut a, "file:///q");
            assert!(!a.quit, "q is typed, not quit");
            assert!(screen(&a, 100, 40).contains("file:///q"));
            key(&mut a, KeyCode::Enter);
            assert!(a.skills.job.is_none() && a.skills.url.is_some(), "refused: the input stays");
            assert!(a.toast.as_ref().is_some_and(|(m, _)| m.contains("only https")));
            key(&mut a, KeyCode::Esc);
            assert!(a.skills.url.is_none() && a.screen == Screen::Skills);
            // update runs in the background and reports
            key(&mut a, KeyCode::Char('u'));
            assert!(a.skills.job.is_some());
            let t = Instant::now();
            while a.skills.job.is_some() && t.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(10));
                a.poll_skills();
            }
            assert_eq!(a.skills.report, ["no repos to update (a adds one)"]);
            assert!(screen(&a, 100, 40).contains("no repos to update"));
        }
    }

    fn user_asking(a: &mut App, multi: bool) {
        a.convo.user_ask = Some(crate::convo::UserAsk {
            call: ToolCall { id: "u1".into(), name: "ask_user".into(), args: json!({}) },
            question: "Which?".into(),
            options: vec!["red".into(), "blue".into()],
            multi,
            ticked: vec![false, false],
        });
    }

    fn answered(a: &App) -> String {
        assert!(a.convo.user_ask.is_none(), "popup closed");
        a.msgs.iter().rev().find(|m| m.role == Role::Tool).expect("tool message").text.clone()
    }

    fn keys(multi: bool, codes: &[KeyCode]) -> App {
        let mut a = app();
        user_asking(&mut a, multi);
        for c in codes {
            press(&mut a, *c);
        }
        a
    }

    #[test]
    fn ask_user_keys_single() {
        use KeyCode::{Char, Down, Enter, Esc};
        assert_eq!(answered(&keys(false, &[Char('2')])), "blue");
        assert_eq!(answered(&keys(false, &[Down, Enter])), "blue");
        assert_eq!(answered(&keys(false, &[Enter])), "red");
        assert_eq!(answered(&keys(false, &[Esc])), "user skipped the question");
        // 3 = other…: type the text; an empty one keeps asking, esc goes back
        let mut a = keys(false, &[Char('3'), Enter]);
        assert!(a.convo.user_ask.is_some() && a.approval_ui.tell.is_some());
        press(&mut a, Char('n'));
        press(&mut a, Char('o'));
        press(&mut a, Enter);
        assert_eq!(answered(&a), "other: no");
        let a = keys(false, &[Down, Down, Down, Enter, Esc]);
        assert!(a.convo.user_ask.is_some() && a.approval_ui.tell.is_none());
        // a key with no option does nothing
        assert!(keys(false, &[Char('4'), Char('y')]).convo.user_ask.is_some());
    }

    #[test]
    fn ask_user_keys_multi() {
        use KeyCode::{Char, Down, Enter, Esc};
        let a = keys(true, &[Char('1')]);
        assert_eq!(a.convo.user_ask.as_ref().unwrap().ticked, vec![true, false], "a number ticks");
        assert_eq!(answered(&keys(true, &[Char('1'), Char('2'), Enter])), "red\nblue");
        assert_eq!(answered(&keys(true, &[Char('1'), Char('1'), Char('2'), Enter])), "blue");
        assert_eq!(answered(&keys(true, &[Down, Char(' '), Enter])), "blue");
        assert_eq!(answered(&keys(true, &[Down, Enter])), "blue", "nothing ticked: the highlighted one");
        assert_eq!(answered(&keys(true, &[Char('1'), Char('3'), Char('x'), Enter])), "red\nother: x");
        assert_eq!(answered(&keys(true, &[Char('1'), Esc])), "user skipped the question");
    }

    #[test]
    fn ask_user_gets_keys_and_paste_before_remember() {
        let mut a = app();
        let path = crate::memory::global_path();
        a.remember_ask = Some(vec![(path.clone(), "likes tea".into())]);
        user_asking(&mut a, false);
        assert!(!a.remember_on_top() && !a.forget_on_top());
        press(&mut a, KeyCode::Char('3'));
        super::handle_paste(&mut a, "two\nlines");
        assert_eq!(a.approval_ui.tell.as_deref(), Some("two lines"));
        assert!(a.input.is_empty(), "paste did not reach the chat input");
        press(&mut a, KeyCode::Enter);
        assert_eq!(answered(&a), "other: two lines");
        assert!(a.remember_ask.is_some(), "the memory question is still to be answered");
    }
}
