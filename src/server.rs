//! Per-model server settings (context size, CPU threads) from `models.toml`,
//! handed to the model's systemd --user unit through a drop-in file:
//! `~/.config/systemd/user/<unit>.d/lairz.conf` repeats the unit's own
//! `ExecStart` with `-c <ctx> -t <threads>` appended (llama.cpp: the last
//! value wins). Delete that file to undo. Nothing is changed in the unit or
//! its start script.
//! On macOS the unit is a launchd agent instead: `launchd.rs` writes the
//! same arguments into its plist (launchd has no drop-ins).
use crate::model::Model;
use std::path::PathBuf;
use std::process::Command;

/// Common context sizes the settings page steps through.
pub const CTX_STEPS: &[u32] = &[2048, 4096, 8192, 16384, 32768, 65536, 131072, 262144];

/// Next context size up (dir > 0) or down (dir < 0) from `cur`.
pub fn step_ctx(cur: u32, dir: i32) -> u32 {
    if dir > 0 {
        CTX_STEPS.iter().copied().find(|&s| s > cur).unwrap_or(*CTX_STEPS.last().unwrap())
    } else {
        CTX_STEPS.iter().rev().copied().find(|&s| s < cur).unwrap_or(CTX_STEPS[0])
    }
}

/// The arguments LairZ adds to the server command line.
pub fn extra_args(m: &Model) -> Vec<String> {
    let mut a = Vec::new();
    if let Some(c) = m.ctx {
        a.extend(["-c".to_string(), c.to_string()]);
    }
    if let Some(t) = m.threads {
        a.extend(["-t".to_string(), t.to_string()]);
    }
    a
}

fn dropin_path(unit: &str) -> Option<PathBuf> {
    if unit.contains('/') || unit.starts_with('.') || unit.is_empty() {
        return None; // never write outside the systemd user folder
    }
    // systemd reads user units from $XDG_CONFIG_HOME/systemd/user
    Some(dirs::config_dir()?.join("systemd/user").join(format!("{unit}.d")).join("lairz.conf"))
}

/// The unit's own `ExecStart` (last one in its main file, drop-ins ignored).
fn own_exec_start(unit: &str) -> Option<String> {
    let out = Command::new("systemctl").args(["--user", "show", "-P", "FragmentPath", unit]).output().ok()?;
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if path.is_empty() {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    exec_start_in(&text)
}

/// Other drop-ins of the unit that set `ExecStart` (ours excluded): with
/// one of them, ours would silently replace or lose to it.
fn other_exec_dropins(unit: &str) -> Vec<String> {
    let Ok(out) = Command::new("systemctl").args(["--user", "show", "-P", "DropInPaths", unit]).output() else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .filter(|p| !p.ends_with("/lairz.conf"))
        .filter(|p| std::fs::read_to_string(p).is_ok_and(|t| sets_exec_start(&t)))
        .map(String::from)
        .collect()
}

/// Does a unit/drop-in text set ExecStart (to a command, not only reset it)?
pub fn sets_exec_start(text: &str) -> bool {
    text.lines().any(|l| l.trim().strip_prefix("ExecStart=").is_some_and(|v| !v.trim().is_empty()))
}

/// Remove `flags` (and the value after each) from a command line, so the
/// values LairZ appends are the only ones (also `--flag=value`).
pub fn strip_flags(exec: &str, flags: &[&str]) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut skip = false;
    for t in exec.split_whitespace() {
        if skip {
            skip = false;
            continue;
        }
        if flags.contains(&t) {
            skip = true;
            continue;
        }
        if flags.iter().any(|f| f.starts_with("--") && t.starts_with(&format!("{f}="))) {
            continue;
        }
        out.push(t);
    }
    out.join(" ")
}

/// Last non-empty `ExecStart=` value in a unit file (joins `\` continuations).
pub fn exec_start_in(unit_text: &str) -> Option<String> {
    let mut joined: Vec<String> = Vec::new();
    let mut cur = String::new();
    for line in unit_text.lines() {
        let l = line.trim_end();
        if let Some(head) = l.strip_suffix('\\') {
            cur.push_str(head);
            cur.push(' ');
        } else {
            cur.push_str(l);
            joined.push(std::mem::take(&mut cur));
        }
    }
    joined
        .iter()
        .rev()
        .filter_map(|l| l.trim().strip_prefix("ExecStart="))
        .map(|v| v.trim().to_string())
        .find(|v| !v.is_empty())
}

/// The program `ExecStart` runs, with systemd's `%h` expanded; a quoted
/// path is read whole. None when it can't be known here (a `$VAR`).
fn program(exec: &str) -> Option<PathBuf> {
    program_in(exec, &dirs::home_dir()?.display().to_string())
}

pub fn program_in(exec: &str, home: &str) -> Option<PathBuf> {
    let e = exec.trim_start().trim_start_matches(['-', '@', ':', '+', '!']);
    let first = match e.strip_prefix('"') {
        Some(rest) => rest.split_once('"')?.0.to_string(),
        None => e.split_whitespace().next()?.to_string(),
    };
    if first.contains('$') {
        return None;
    }
    Some(PathBuf::from(first.replace("%h", home)))
}

/// A start script that never passes its arguments on would silently ignore ours.
pub fn script_drops_args(text: &str) -> bool {
    text.starts_with("#!") && !text.contains("\"$@\"") && !text.contains("$@") && !text.contains("$*")
}

fn render(exec: &str, args: &[String]) -> String {
    format!(
        "# Written by LairZ: context/threads from models.toml. Delete this file to undo.\n\
         [Service]\nExecStart=\nExecStart={exec} {}\n",
        args.join(" ")
    )
}

/// Make the unit's drop-in match the model's settings (write, update or
/// remove it) and reload systemd if it changed. Ok(true) = changed.
#[cfg(not(target_os = "macos"))]
pub fn sync(m: &Model) -> Result<bool, String> {
    let Some(unit) = m.unit.as_deref() else { return Ok(false) };
    let path = dropin_path(unit).ok_or_else(|| format!("bad unit name `{unit}`"))?;
    let args = extra_args(m);
    let old = std::fs::read_to_string(&path).ok();
    let new = if args.is_empty() {
        None
    } else {
        let exec = own_exec_start(unit).ok_or_else(|| format!("can't read ExecStart of {unit}"))?;
        let others = other_exec_dropins(unit);
        if !others.is_empty() {
            return Err(format!("{} also sets ExecStart; edit it or remove it", others.join(", ")));
        }
        // only one value per flag: drop the unit's own -c/-t before ours
        let mut flags: Vec<&str> = Vec::new();
        if m.ctx.is_some() {
            flags.extend(["-c", "--ctx-size"]);
        }
        if m.threads.is_some() {
            flags.extend(["-t", "--threads"]);
        }
        let exec = strip_flags(&exec, &flags);
        if let Some(p) = program(&exec) {
            if std::fs::read_to_string(&p).is_ok_and(|t| script_drops_args(&t)) {
                return Err(format!("{} ignores extra arguments (no \"$@\")", p.display()));
            }
        }
        Some(render(&exec, &args))
    };
    if old == new {
        return Ok(false);
    }
    match &new {
        Some(text) => {
            if let Some(d) = path.parent() {
                std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
            std::fs::write(&path, text).map_err(|e| e.to_string())?;
        }
        None => {
            let _ = std::fs::remove_file(&path);
            if let Some(d) = path.parent() {
                let _ = std::fs::remove_dir(d); // only if empty
            }
        }
    }
    let reloaded = Command::new("systemctl").args(["--user", "daemon-reload"]).status().is_ok_and(|s| s.success());
    if !reloaded {
        return Err("saved, but systemd did not reload (run: systemctl --user daemon-reload)".into());
    }
    Ok(true)
}

/// macOS: the unit is a launchd agent; the settings go into its plist's
/// ProgramArguments instead of a drop-in (see `launchd.rs`).
#[cfg(target_os = "macos")]
pub fn sync(m: &Model) -> Result<bool, String> {
    crate::launchd::sync(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctx_steps() {
        assert_eq!(step_ctx(16384, 1), 32768);
        assert_eq!(step_ctx(16384, -1), 8192);
        assert_eq!(step_ctx(20000, 1), 32768);
        assert_eq!(step_ctx(20000, -1), 16384);
        assert_eq!(step_ctx(262144, 1), 262144);
        assert_eq!(step_ctx(2048, -1), 2048);
    }

    #[test]
    fn exec_start_parsing() {
        let unit = "[Unit]\nDescription=x\n[Service]\nExecStart=\nExecStart=%h/.local/bin/start.sh\nRestart=on-failure\n";
        assert_eq!(exec_start_in(unit).as_deref(), Some("%h/.local/bin/start.sh"));
        let multi = "[Service]\nExecStart=/usr/bin/llama-server -m a.gguf \\\n  --port 8080\n";
        assert_eq!(exec_start_in(multi).as_deref(), Some("/usr/bin/llama-server -m a.gguf    --port 8080"));
        assert_eq!(exec_start_in("[Service]\nType=simple\n"), None);
    }

    #[test]
    fn scripts_without_args_are_caught() {
        assert!(script_drops_args("#!/bin/bash\nexec llama serve -m x\n"));
        assert!(!script_drops_args("#!/bin/bash\nexec llama serve -m x \"$@\"\n"));
        assert!(!script_drops_args("\x7fELF binary"));
    }

    #[test]
    fn flags_programs_and_dropins() {
        assert_eq!(strip_flags("/bin/llama serve -m a -c 4096 -t 8 --port 1", &["-c", "--ctx-size"]), "/bin/llama serve -m a -t 8 --port 1");
        assert_eq!(strip_flags("x --ctx-size=4096 --threads 8 y", &["-c", "--ctx-size", "-t", "--threads"]), "x y");
        assert_eq!(program_in("%h/.local/bin/start.sh -x", "/home/u"), Some(PathBuf::from("/home/u/.local/bin/start.sh")));
        assert_eq!(program_in("-\"/opt/my app/run\" --a", "/h"), Some(PathBuf::from("/opt/my app/run")));
        assert_eq!(program_in("${BIN} serve", "/h"), None);
        assert!(sets_exec_start("[Service]\nExecStart=\nExecStart=/bin/x\n"));
        assert!(!sets_exec_start("[Service]\nExecStart=\nEnvironment=A=1\n"));
    }

    #[test]
    fn dropin_text() {
        let t = render("%h/.local/bin/start.sh", &["-c".into(), "65536".into(), "-t".into(), "16".into()]);
        assert!(t.contains("[Service]\nExecStart=\nExecStart=%h/.local/bin/start.sh -c 65536 -t 16\n"));
    }
}
