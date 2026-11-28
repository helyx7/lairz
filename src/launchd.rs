//! macOS server control: a model's `unit` in models.toml is the Label of a
//! launchd user agent, `~/Library/LaunchAgents/<label>.plist`. It is run
//! with `launchctl bootstrap/bootout/kickstart gui/<uid>`, the macOS
//! counterpart of `systemctl --user start/stop/restart`.
//!
//! launchd has no drop-in files, so per-model context/threads go straight
//! into the plist's `ProgramArguments` (the unit's own `-c`/`-t` removed,
//! ours appended). The original arguments are kept in
//! `~/.local/share/lairz/launchd/<label>.json`; clearing the settings puts
//! them back. If someone edits the plist after LairZ wrote it, that edit
//! becomes the new original.
//!
//! The planning and parsing below build on every OS (tested on Linux too);
//! the parts that run launchctl/plutil are macOS-only.
use serde::{Deserialize, Serialize};

/// Labels never reach outside ~/Library/LaunchAgents.
pub fn valid_label(l: &str) -> bool {
    !l.is_empty() && !l.contains('/') && !l.starts_with('.')
}

/// "com.x.llama" or "com.x.llama.plist" → "com.x.llama".
pub fn label_of(unit: &str) -> &str {
    unit.strip_suffix(".plist").unwrap_or(unit)
}

/// What `launchctl print gui/<uid>/<label>` says about a loaded job.
#[derive(Debug, Default, PartialEq)]
pub struct Job {
    pub state: String,
    pub pid: Option<u32>,
}

impl Job {
    pub fn running(&self) -> bool {
        self.state == "running" || self.pid.is_some()
    }
}

/// Top-level `key = value` lines of `launchctl print` (nested blocks such
/// as `endpoints = { … }` are skipped: they have their own `state` lines).
pub fn parse_print(s: &str) -> Job {
    let mut job = Job::default();
    let mut depth = 0i32;
    for line in s.lines() {
        let t = line.trim();
        if t == "}" {
            depth -= 1;
            continue;
        }
        if depth == 1 {
            if let Some((k, v)) = t.split_once(" = ") {
                match k {
                    "state" => job.state = v.trim().to_string(),
                    "pid" => job.pid = v.trim().parse().ok(),
                    _ => {}
                }
            }
        }
        if t.ends_with('{') {
            depth += 1;
        }
    }
    job
}

/// Remove `flags` and the value after each (also `--flag=value`) from an
/// argument list; the list form of `server::strip_flags`, so paths with
/// spaces stay whole.
pub fn strip_flag_args(args: &[String], flags: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
            continue;
        }
        if flags.contains(&a.as_str()) {
            skip = true;
            continue;
        }
        if flags.iter().any(|f| f.starts_with("--") && a.starts_with(&format!("{f}="))) {
            continue;
        }
        out.push(a.clone());
    }
    out
}

/// What LairZ remembers about a plist it rewrote.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    /// ProgramArguments before LairZ touched them
    pub orig: Vec<String>,
    /// what LairZ wrote last
    pub written: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum Plan {
    /// plist and saved state stay as they are
    Keep,
    /// forget the saved state, plist unchanged (it was edited by hand)
    Forget,
    /// write these ProgramArguments; then keep `Some` state or remove it
    Write(Vec<String>, Option<Saved>),
}

/// Decide what to do with a plist whose ProgramArguments are `current`.
/// `extra` = the args LairZ adds, `flags` = the ones they replace.
pub fn plan(current: &[String], saved: Option<&Saved>, extra: &[String], flags: &[&str]) -> Plan {
    // ours, unchanged since we wrote it? then its original is the base
    let ours = saved.filter(|s| s.written == current);
    if extra.is_empty() {
        return match (saved, ours) {
            (_, Some(s)) => Plan::Write(s.orig.clone(), None),
            (Some(_), None) => Plan::Forget,
            (None, _) => Plan::Keep,
        };
    }
    let base = ours.map_or_else(|| current.to_vec(), |s| s.orig.clone());
    let mut new = strip_flag_args(&base, flags);
    new.extend(extra.iter().cloned());
    if new == current {
        // already right; keep a valid record (or none)
        return if saved.is_some() && ours.is_none() { Plan::Forget } else { Plan::Keep };
    }
    Plan::Write(new.clone(), Some(Saved { orig: base, written: new }))
}

#[cfg(target_os = "macos")]
pub use live::*;

#[cfg(target_os = "macos")]
mod live {
    use super::*;
    use crate::macos::{run, run_full};
    use crate::model::Model;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    const T: u64 = 5000; // launchctl / plutil time limit, ms

    fn domain() -> String {
        // SAFETY: getuid has no preconditions and cannot fail
        format!("gui/{}", unsafe { libc::getuid() })
    }

    fn target(label: &str) -> String {
        format!("{}/{label}", domain())
    }

    pub fn plist_path(unit: &str) -> Option<PathBuf> {
        let label = label_of(unit);
        if !valid_label(label) {
            return None;
        }
        Some(dirs::home_dir()?.join("Library/LaunchAgents").join(format!("{label}.plist")))
    }

    fn saved_path(label: &str) -> PathBuf {
        crate::paths::data_dir().join("launchd").join(format!("{label}.json"))
    }

    /// The loaded job, or None when launchd doesn't know it.
    pub fn job(unit: &str) -> Option<Job> {
        let label = label_of(unit);
        if !valid_label(label) {
            return None;
        }
        let (ok, out) = run_full("launchctl", &["print", &target(label)], T)?;
        ok.then(|| parse_print(&out))
    }

    pub fn active(unit: &str) -> bool {
        job(unit).is_some_and(|j| j.running())
    }

    pub fn main_pid(unit: &str) -> Option<u32> {
        job(unit)?.pid
    }

    fn launchctl(args: &[&str]) -> bool {
        run_full("launchctl", args, T).is_some_and(|(ok, _)| ok)
    }

    /// Unload the job; wait (up to 5 s) until launchd has let go of it.
    fn bootout(label: &str) -> bool {
        let gone = |l: &str| run_full("launchctl", &["print", &target(l)], T).is_none_or(|(ok, _)| !ok);
        if gone(label) {
            return true;
        }
        launchctl(&["bootout", &target(label)]);
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if gone(label) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }

    /// Load the plist from disk (fresh ProgramArguments) and start it.
    fn bootstrap(label: &str, plist: &str) -> bool {
        // right after a bootout launchd may still say "Input/output error"
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            if launchctl(&["bootstrap", &domain(), plist]) {
                break;
            }
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        // no RunAtLoad in the plist: start it now (a no-op if running)
        launchctl(&["kickstart", &target(label)])
    }

    /// `systemctl --user <action>` for a launchd agent: start|stop|restart.
    pub fn ctl(action: &str, unit: &str) -> bool {
        let label = label_of(unit);
        let Some(plist) = plist_path(unit) else { return false };
        let plist = plist.display().to_string();
        match action {
            "stop" => bootout(label),
            "start" => match job(unit) {
                Some(j) if j.running() => true,
                // loaded but stopped: reload so new settings are read
                Some(_) => bootout(label) && bootstrap(label, &plist),
                None => bootstrap(label, &plist),
            },
            "restart" => bootout(label) && bootstrap(label, &plist),
            _ => false,
        }
    }

    fn read_args(plist: &str) -> Option<Vec<String>> {
        let json = run("plutil", &["-extract", "ProgramArguments", "json", "-o", "-", plist], T)?;
        serde_json::from_str(&json).ok()
    }

    fn write_args(plist: &str, args: &[String]) -> Result<(), String> {
        let json = serde_json::to_string(args).map_err(|e| e.to_string())?;
        match run_full("plutil", &["-replace", "ProgramArguments", "-json", &json, plist], T) {
            Some((true, _)) => Ok(()),
            _ => Err(format!("plutil could not write {plist}")),
        }
    }

    /// Make the agent's ProgramArguments match the model's settings.
    /// Ok(true) = the plist changed (restart the server to use it).
    pub fn sync(m: &Model) -> Result<bool, String> {
        let Some(unit) = m.unit.as_deref() else { return Ok(false) };
        let label = label_of(unit);
        let path = plist_path(unit).ok_or_else(|| format!("bad unit name `{unit}`"))?;
        let extra = crate::server::extra_args(m);
        let sp = saved_path(label);
        let saved: Option<Saved> = std::fs::read_to_string(&sp).ok().and_then(|t| serde_json::from_str(&t).ok());
        if extra.is_empty() && saved.is_none() {
            return Ok(false); // nothing of ours to undo; don't even read the plist
        }
        let plist = path.display().to_string();
        if !path.is_file() {
            return Err(format!("no {plist} (the unit is a launchd Label)"));
        }
        let current = read_args(&plist).ok_or_else(|| format!("can't read ProgramArguments of {label}"))?;
        let mut flags: Vec<&str> = Vec::new();
        if m.ctx.is_some() {
            flags.extend(["-c", "--ctx-size"]);
        }
        if m.threads.is_some() {
            flags.extend(["-t", "--threads"]);
        }
        match plan(&current, saved.as_ref(), &extra, &flags) {
            Plan::Keep => Ok(false),
            Plan::Forget => {
                let _ = std::fs::remove_file(&sp);
                Ok(false)
            }
            Plan::Write(args, keep) => {
                if keep.is_some() {
                    if let Some(p) = args.first() {
                        if std::fs::read_to_string(p).is_ok_and(|t| crate::server::script_drops_args(&t)) {
                            return Err(format!("{p} ignores extra arguments (no \"$@\")"));
                        }
                    }
                }
                write_args(&plist, &args)?;
                match keep {
                    Some(s) => {
                        let text = serde_json::to_string_pretty(&s).map_err(|e| e.to_string())?;
                        if let Some(d) = sp.parent() {
                            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                        }
                        crate::paths::write_atomic(&sp, text.as_bytes()).map_err(|e| e.to_string())?;
                    }
                    None => {
                        let _ = std::fs::remove_file(&sp);
                    }
                }
                Ok(true)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn labels() {
        assert!(valid_label("com.lairz.llama-server"));
        assert!(!valid_label("../x") && !valid_label(".hidden") && !valid_label(""));
        assert_eq!(label_of("com.x.y.plist"), "com.x.y");
        assert_eq!(label_of("com.x.y"), "com.x.y");
    }

    #[test]
    fn print_output() {
        let running = "gui/501/com.lairz.llama-server = {
	active count = 1
	path = /Users/u/Library/LaunchAgents/com.lairz.llama-server.plist
	type = LaunchAgent
	state = running

	program = /opt/homebrew/bin/llama-server
	arguments = {
		/opt/homebrew/bin/llama-server
		-m
		/Users/u/models/a.gguf
		--port
		8080
	}

	endpoints = {
		state = active
	}

	pid = 4242
	immediate reason = speculative
	last exit code = (never exited)
}
";
        assert_eq!(parse_print(running), Job { state: "running".into(), pid: Some(4242) });
        assert!(parse_print(running).running());
        let stopped = "gui/501/com.x = {\n\tstate = not running\n\tlast exit code = 0\n\tevent triggers = {\n\t\tstate = running\n\t}\n}\n";
        let j = parse_print(stopped);
        assert_eq!(j, Job { state: "not running".into(), pid: None });
        assert!(!j.running());
        assert!(!parse_print("").running());
    }

    #[test]
    fn strips_listed_flags() {
        let a = v(&["/opt/my app/llama-server", "-m", "a.gguf", "-c", "4096", "--threads=8", "--port", "1"]);
        assert_eq!(strip_flag_args(&a, &["-c", "--ctx-size", "-t", "--threads"]), v(&["/opt/my app/llama-server", "-m", "a.gguf", "--port", "1"]));
    }

    #[test]
    fn plans() {
        let flags = ["-c", "--ctx-size"];
        let orig = v(&["/bin/llama-server", "-m", "a", "-c", "4096"]);
        let extra = v(&["-c", "65536"]);
        let ours = v(&["/bin/llama-server", "-m", "a", "-c", "65536"]);
        let saved = Saved { orig: orig.clone(), written: ours.clone() };

        // first time: write ours, remember the original
        assert_eq!(plan(&orig, None, &extra, &flags), Plan::Write(ours.clone(), Some(saved.clone())));
        // same again: nothing to do
        assert_eq!(plan(&ours, Some(&saved), &extra, &flags), Plan::Keep);
        // new value: built from the original, not from ours
        let extra2 = v(&["-c", "8192"]);
        let ours2 = v(&["/bin/llama-server", "-m", "a", "-c", "8192"]);
        assert_eq!(plan(&ours, Some(&saved), &extra2, &flags), Plan::Write(ours2.clone(), Some(Saved { orig: orig.clone(), written: ours2 })));
        // settings cleared: put the original back, forget the record
        assert_eq!(plan(&ours, Some(&saved), &[], &[]), Plan::Write(orig.clone(), None));
        // nothing set, nothing saved: leave it
        assert_eq!(plan(&orig, None, &[], &[]), Plan::Keep);
        // edited by hand after us: the edit is the new original
        let edited = v(&["/bin/llama-server", "-m", "b"]);
        assert_eq!(plan(&edited, Some(&saved), &[], &[]), Plan::Forget);
        let ours3 = v(&["/bin/llama-server", "-m", "b", "-c", "65536"]);
        assert_eq!(plan(&edited, Some(&saved), &extra, &flags), Plan::Write(ours3.clone(), Some(Saved { orig: edited, written: ours3 })));
    }
}
