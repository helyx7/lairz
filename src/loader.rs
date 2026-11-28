//! Watch a model server while it loads: how far along it is (memory the
//! server process already holds against the model's file size) and when it
//! is ready (`/health` answers 200). Runs on its own thread; it ends when
//! the server is ready, gives up, or the receiver is dropped.
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

pub enum LoadEv {
    /// percent loaded (estimate, never 100 before ready)
    Progress(u8),
    /// the process died and systemd is starting it again
    Retry,
    Ready,
    /// not ready after the time limit
    Failed,
}

/// Is the server at `port` ready to answer?
pub fn ready(port: u16) -> bool {
    ureq::get(&format!("http://127.0.0.1:{port}/health"))
        .timeout(Duration::from_millis(250))
        .call()
        .is_ok_and(|r| r.status() == 200)
}

/// Start watching the server at `port`; `need` = model + vision file bytes.
pub fn spawn(port: u16, need: u64) -> Receiver<LoadEv> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let start = Instant::now();
        let mut last_pid = None;
        let mut best = 0u8;
        while start.elapsed() < Duration::from_secs(300) {
            if ready(port) {
                let _ = tx.send(LoadEv::Ready);
                return;
            }
            let pid = pid_on(port);
            if let (Some(old), Some(new)) = (last_pid, pid) {
                if old != new {
                    best = 0; // a new process: start over
                    if tx.send(LoadEv::Retry).is_err() {
                        return;
                    }
                }
            }
            if pid.is_some() {
                last_pid = pid;
            }
            if let Some(p) = pid {
                let held = rss(p) + vram(p);
                let pct = if need > 0 { (held.saturating_mul(100) / need).min(99) as u8 } else { 0 };
                best = best.max(pct); // never goes backwards
                if tx.send(LoadEv::Progress(best)).is_err() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        let _ = tx.send(LoadEv::Failed);
    });
    rx
}

/// pid of the `llama … serve --port <port>` process.
#[cfg(not(target_os = "macos"))]
fn pid_on(port: u16) -> Option<u32> {
    let out = std::process::Command::new("pgrep").args(["-af", "llama.*serve"]).output().ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(crate::sampler::parse_pgrep_line)
        .filter(|(pid, _)| crate::sampler::is_server_comm(std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default().trim()))
        .find(|(_, p)| *p == port)
        .map(|(pid, _)| pid)
}

#[cfg(not(target_os = "macos"))]
fn rss(pid: u32) -> u64 {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    s.lines().find(|l| l.starts_with("VmRSS:")).and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()).unwrap_or(0) * 1024
}

#[cfg(not(target_os = "macos"))]
fn vram(pid: u32) -> u64 {
    let Some(o) = crate::sampler::nvidia_smi(&["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"]) else { return 0 };
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| {
            let (a, b) = l.split_once(',')?;
            (a.trim().parse::<u32>().ok()? == pid).then(|| b.trim().parse::<u64>().ok()).flatten()
        })
        .sum::<u64>()
        * 1024
        * 1024
}

// macOS: the same from one cached `ps`; GPU memory is unified (in the RSS).
#[cfg(target_os = "macos")]
fn pid_on(port: u16) -> Option<u32> {
    crate::macos::server_lines().iter().filter_map(|l| crate::sampler::parse_pgrep_line(l)).find(|(_, p)| *p == port).map(|(pid, _)| pid)
}

#[cfg(target_os = "macos")]
fn rss(pid: u32) -> u64 {
    crate::macos::proc(pid).map_or(0, |r| r.rss)
}

#[cfg(target_os = "macos")]
fn vram(_pid: u32) -> u64 {
    0
}
