//! Update check: find the source checkout, fetch it quietly in the
//! background, and report when `origin`'s VERSION is newer than ours.
//! Works with a private repo because it goes through the user's own git/SSH
//! setup (no API token). Never prompts: batch-mode SSH, no terminal I/O.
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};

/// Where the source checkout lives, first match wins: `$LAIRZ_SRC` (or the
/// old `$ZOKO_SRC`), the directory it was built from, `~/tools/lairz`,
/// `~/tools/zoko57`.
/// Only checkouts with a `.git` count (a Nix store copy has none).
pub fn src_dir() -> Option<PathBuf> {
    let mut cands: Vec<PathBuf> = Vec::new();
    for var in ["LAIRZ_SRC", "ZOKO_SRC"] {
        if let Ok(p) = std::env::var(var) {
            cands.push(PathBuf::from(p));
        }
    }
    cands.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    if let Some(h) = dirs::home_dir() {
        cands.push(h.join("tools/lairz"));
        cands.push(h.join("tools/zoko57"));
    }
    cands.into_iter().find(|p| p.join(".git").exists() && p.join("Cargo.toml").exists())
}

/// Parse "a.b.c.d" (missing levels count as 0) for ordering.
pub fn parse(v: &str) -> [u32; 4] {
    let mut out = [0u32; 4];
    for (i, part) in v.trim().trim_start_matches('v').split('.').take(4).enumerate() {
        out[i] = part.trim().parse().unwrap_or(0);
    }
    out
}

pub fn is_newer(remote: &str, local: &str) -> bool {
    parse(remote) > parse(local)
}

fn git(dir: &PathBuf) -> Command {
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes -o ConnectTimeout=5")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    c
}

/// Spawn the check. The receiver yields the remote version only if newer.
pub fn spawn_check() -> Receiver<String> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let Some(dir) = src_dir() else { return };
        let fetched = git(&dir)
            .args(["fetch", "--quiet", "origin"])
            .stdout(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !fetched {
            return;
        }
        let out = match git(&dir).args(["show", "origin/main:VERSION"]).output() {
            Ok(o) if o.status.success() => o,
            _ => return,
        };
        let remote = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !remote.is_empty() && is_newer(&remote, crate::version()) {
            let _ = tx.send(remote);
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordering() {
        assert!(is_newer("0.5.9.1", "0.5.9.0"));
        assert!(is_newer("0.6.0.0", "0.5.9.9"));
        assert!(is_newer("1.0.0", "0.9.9.9"));
        assert!(!is_newer("0.5.9.0", "0.5.9.0"));
        assert!(!is_newer("0.5.7", "0.5.9.0"));
    }
}
