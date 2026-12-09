use std::path::Path;
use std::process::Command;

pub struct Gpu {
    pub name: String,
    pub mem_used: String,
    pub mem_total: String,
    pub util: String,
    pub temp: String,
}

pub fn gpus() -> Vec<Gpu> {
    let out = crate::sampler::nvidia_smi(&[
        "--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu",
        "--format=csv,noheader,nounits",
    ]);
    let mut v = Vec::new();
    if let Some(o) = out {
        let s = String::from_utf8_lossy(&o.stdout);
        for line in s.lines() {
            let f: Vec<&str> = line.split(',').map(|x| x.trim()).collect();
            if f.len() >= 5 {
                v.push(Gpu {
                    name: f[0].into(),
                    mem_used: f[1].into(),
                    mem_total: f[2].into(),
                    util: f[3].into(),
                    temp: f[4].into(),
                });
            }
        }
    }
    v
}

/// (alias, port) of running `llama ... serve` processes. Cheap (one pgrep).
#[cfg(not(target_os = "macos"))]
pub fn servers() -> Vec<(String, String)> {
    let out = Command::new("pgrep").args(["-af", "llama.*serve"]).output();
    let mut v = Vec::new();
    if let Ok(o) = out {
        let s = String::from_utf8_lossy(&o.stdout);
        for line in s.lines() {
            if !line.contains("serve") {
                continue;
            }
            // only real llama.cpp servers, not shells or tools that mention them
            let pid = line.split_whitespace().next().unwrap_or("");
            let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
            if !crate::sampler::is_server_comm(comm.trim()) {
                continue;
            }
            let alias = extract(line, "--alias").unwrap_or_else(|| "?".into());
            let port = extract(line, "--port").unwrap_or_else(|| "?".into());
            v.push((alias, port));
        }
    }
    v
}

fn extract(line: &str, flag: &str) -> Option<String> {
    let toks: Vec<&str> = line.split_whitespace().collect();
    toks.iter()
        .position(|t| *t == flag)
        .and_then(|i| toks.get(i + 1))
        .map(|s| s.to_string())
}

/// Fast human size of a file or a (shallow) directory, via fs metadata — no `du`.
pub fn size_of(path: &str) -> String {
    let p = Path::new(path);
    let bytes = if p.is_file() {
        p.metadata().map(|m| m.len()).unwrap_or(0)
    } else if p.is_dir() {
        let mut sum = 0u64;
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                if let Ok(m) = e.metadata() {
                    if m.is_file() {
                        sum += m.len();
                    }
                }
            }
        }
        sum
    } else {
        return "missing".into();
    };
    human(bytes)
}

fn human(b: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{b} B")
    } else {
        format!("{v:.1} {}", U[i])
    }
}

pub fn path_exists(path: &str) -> bool {
    Path::new(path).exists()
}

/// Bytes the kernel can still hand out (`MemAvailable` in /proc/meminfo).
#[cfg(not(target_os = "macos"))]
pub fn mem_available() -> u64 {
    std::fs::read_to_string("/proc/meminfo").ok().and_then(|s| parse_meminfo_available(&s)).unwrap_or(0)
}

pub fn parse_meminfo_available(s: &str) -> Option<u64> {
    let line = s.lines().find(|l| l.starts_with("MemAvailable:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

/// Free VRAM over all NVIDIA GPUs, in bytes (0 without nvidia-smi).
#[cfg(not(target_os = "macos"))]
pub fn vram_free() -> u64 {
    let out = crate::sampler::nvidia_smi(&["--query-gpu=memory.free", "--format=csv,noheader,nounits"]);
    match out {
        Some(o) => String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.trim().parse::<u64>().ok()).sum::<u64>() * 1024 * 1024,
        None => 0,
    }
}

/// What a running server really holds: (file pages in RAM, all RAM, VRAM)
/// in bytes, from /proc/<MainPID>/status and nvidia-smi. None if not running.
#[cfg(not(target_os = "macos"))]
pub fn unit_usage(unit: &str) -> Option<(u64, u64, u64)> {
    let out = Command::new("systemctl").args(["--user", "show", "-p", "MainPID", "--value", unit]).output().ok()?;
    let pid: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().ok().filter(|p| *p > 0)?;
    let st = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let kb = |k: &str| -> u64 {
        st.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)?.parse().ok()).unwrap_or(0) * 1024
    };
    let (file, anon, shmem) = (kb("RssFile:"), kb("RssAnon:"), kb("RssShmem:"));
    let vram = crate::sampler::nvidia_smi(&["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"])
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(|l| {
                    let (a, b) = l.split_once(',')?;
                    (a.trim().parse::<u32>().ok()? == pid).then(|| b.trim().parse::<u64>().ok()).flatten()
                })
                .sum::<u64>()
                * 1024
                * 1024
        })
        .unwrap_or(0);
    Some((file, file + anon + shmem, vram))
}

/// File size in bytes (0 if missing).
pub fn file_bytes(path: &str) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// systemd --user unit active?
#[cfg(not(target_os = "macos"))]
pub fn unit_active(unit: &str) -> bool {
    Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", unit])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Run `systemctl --user <action> <unit>` (start|stop|restart). Non-blocking enough.
#[cfg(not(target_os = "macos"))]
pub fn unit_ctl(action: &str, unit: &str) -> bool {
    Command::new("systemctl")
        .args(["--user", action, unit])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// (busy, total) CPU jiffies from the first line of /proc/stat.
#[cfg(not(target_os = "macos"))]
pub fn cpu_times() -> Option<(u64, u64)> {
    let s = std::fs::read_to_string("/proc/stat").ok()?;
    parse_cpu_line(s.lines().next()?)
}

/// "cpu  user nice system idle iowait irq softirq steal …" → (busy, total).
pub fn parse_cpu_line(line: &str) -> Option<(u64, u64)> {
    let v: Vec<u64> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    if v.len() < 4 {
        return None;
    }
    let total: u64 = v.iter().take(8).sum();
    let idle = v[3] + v.get(4).copied().unwrap_or(0); // idle + iowait
    Some((total - idle, total))
}

/// CPU % between two samples.
pub fn cpu_percent(prev: (u64, u64), now: (u64, u64)) -> f64 {
    let (db, dt) = (now.0.saturating_sub(prev.0), now.1.saturating_sub(prev.1));
    if dt == 0 { 0.0 } else { (db as f64 / dt as f64 * 100.0).clamp(0.0, 100.0) }
}

// ---- macOS (same answers from ps, vm_stat, launchd; unified memory) -------

/// (alias, port) of running `llama … serve` processes, from one `ps`.
#[cfg(target_os = "macos")]
pub fn servers() -> Vec<(String, String)> {
    crate::macos::server_lines()
        .iter()
        .map(|line| (extract(line, "--alias").unwrap_or_else(|| "?".into()), extract(line, "--port").unwrap_or_else(|| "?".into())))
        .collect()
}

/// Free + inactive + speculative pages (`vm_stat`), like `MemAvailable`.
#[cfg(target_os = "macos")]
pub fn mem_available() -> u64 {
    crate::macos::mem_available()
}

/// Unified memory: the GPU's share is already in `mem_available`.
#[cfg(target_os = "macos")]
pub fn vram_free() -> u64 {
    0
}

/// (file pages, all RAM, VRAM) of a running agent. macOS can't split out
/// a process's file pages cheaply, and GPU memory is part of its RAM, so
/// both are 0 and RAM is the resident size.
#[cfg(target_os = "macos")]
pub fn unit_usage(unit: &str) -> Option<(u64, u64, u64)> {
    let pid = crate::launchd::main_pid(unit)?;
    Some((0, crate::macos::proc(pid)?.rss, 0))
}

/// launchd agent running?
#[cfg(target_os = "macos")]
pub fn unit_active(unit: &str) -> bool {
    crate::launchd::active(unit)
}

/// start|stop|restart a launchd agent (bootstrap/bootout/kickstart).
#[cfg(target_os = "macos")]
pub fn unit_ctl(action: &str, unit: &str) -> bool {
    crate::launchd::ctl(action, unit)
}

/// (busy, total) CPU ticks over all cores (Mach host_processor_info).
#[cfg(target_os = "macos")]
pub fn cpu_times() -> Option<(u64, u64)> {
    crate::macos::cpu_ticks().first().copied()
}

#[cfg(test)]
mod tests {
    #[test]
    fn meminfo_available() {
        let s = "MemTotal:       32000000 kB\nMemFree:  100 kB\nMemAvailable:   12500000 kB\n";
        assert_eq!(super::parse_meminfo_available(s), Some(12_500_000 * 1024));
        assert_eq!(super::parse_meminfo_available("MemTotal: 1 kB"), None);
    }

    use super::*;
    #[test]
    fn cpu_math() {
        let a = parse_cpu_line("cpu  100 0 100 700 100 0 0 0 0 0").unwrap();
        assert_eq!(a, (200, 1000));
        let b = parse_cpu_line("cpu  200 0 200 1300 100 0 0 0 0 0").unwrap();
        assert_eq!(cpu_percent(a, b), 25.0);
        assert!(parse_cpu_line("cpu 1 2").is_none());
        assert!(cpu_times().is_some()); // Linux (and macOS)
    }

    #[test]
    fn gpus_gives_up_on_a_hung_nvidia_smi() {
        // a stand-in nvidia-smi that hangs: gpus() must return in time, empty
        let dir = crate::paths::use_test_root("gpus-hang");
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let fake = bin.join("nvidia-smi");
        std::fs::write(&fake, "#!/bin/sh\nsleep 8\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        // PATH is process-wide: it is restored below, and no other test runs
        // nvidia-smi, so the fake one cannot leak into them
        let old = std::env::var_os("PATH").unwrap_or_default();
        let mut path = std::ffi::OsString::from(&bin);
        path.push(":");
        path.push(&old);
        std::env::set_var("PATH", &path);
        let t = std::time::Instant::now();
        let g = gpus();
        let took = t.elapsed();
        std::env::set_var("PATH", &old);
        assert!(took < std::time::Duration::from_secs(6), "took {took:?}");
        assert!(g.is_empty());
    }
}
