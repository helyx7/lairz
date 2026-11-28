//! Per-model server settings (context size, CPU threads) from `models.toml`,
//! handed to the model's systemd --user unit through a drop-in file:
//! `~/.config/systemd/user/<unit>.d/lairz.conf` repeats the unit's own
//! `ExecStart` with `-c <ctx> -t <threads>` appended (llama.cpp: the last
//! value wins). Delete that file to undo. Nothing is changed in the unit or
//! its start script.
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

/// The program `ExecStart` runs, with systemd's `%h` expanded.
fn program(exec: &str) -> Option<PathBuf> {
    let first = exec.split_whitespace().next()?;
    let first = first.trim_start_matches(['-', '@', ':', '+', '!']);
    let home = dirs::home_dir()?;
    Some(PathBuf::from(first.replace("%h", &home.display().to_string())))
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
pub fn sync(m: &Model) -> Result<bool, String> {
    let Some(unit) = m.unit.as_deref() else { return Ok(false) };
    let path = dropin_path(unit).ok_or("no home folder")?;
    let args = extra_args(m);
    let old = std::fs::read_to_string(&path).ok();
    let new = if args.is_empty() {
        None
    } else {
        let exec = own_exec_start(unit).ok_or_else(|| format!("can't read ExecStart of {unit}"))?;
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
    fn dropin_text() {
        let t = render("%h/.local/bin/start.sh", &["-c".into(), "65536".into(), "-t".into(), "16".into()]);
        assert!(t.contains("[Service]\nExecStart=\nExecStart=%h/.local/bin/start.sh -c 65536 -t 16\n"));
    }
}
