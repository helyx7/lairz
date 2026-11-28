//! Background system sampler for the stats screen: one snapshot per second
//! (CPU, GPU, memory, every model server with its live token rate), taken
//! off the UI thread so drawing never waits on `nvidia-smi` or HTTP. It runs
//! only while someone listens: the thread ends when the receiver is dropped.
use std::collections::HashMap;
use std::process::Command;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct Cpu {
    pub model: String,
    pub threads: usize,
    /// whole CPU busy %, and per logical CPU
    pub total: f64,
    pub cores: Vec<f64>,
    /// package temperature °C
    pub temp: Option<f64>,
    /// average and highest current clock, MHz
    pub mhz_avg: f64,
    pub mhz_max: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Gpu {
    pub name: String,
    pub util: f64,
    pub mem_used: f64,
    pub mem_total: f64,
    pub temp: Option<f64>,
    pub power: Option<f64>,
    pub power_limit: Option<f64>,
    pub clock: Option<f64>,
    pub clock_max: Option<f64>,
    pub mem_clock: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Mem {
    pub total: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

/// What a server is doing right now (from its `/slots`).
#[derive(Clone, Debug, PartialEq)]
pub enum Activity {
    Idle,
    /// reading the prompt: (tokens done, of total, tokens/s)
    Prompt(u64, u64, f64),
    /// writing the answer: tokens/s
    Generating(f64),
    /// no answer from /slots
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Server {
    pub port: u16,
    pub pid: u32,
    pub ram: u64,
    pub vram: u64,
    /// % of the whole CPU
    pub cpu: f64,
    pub uptime: u64,
    pub activity: Activity,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub cpu: Cpu,
    pub gpus: Vec<Gpu>,
    pub mem: Mem,
    /// running servers by port
    pub servers: HashMap<u16, Server>,
}

/// Start sampling every second. Every running `llama … serve` is found
/// again on each tick, so a server started on any port while the screen is
/// open shows up at once. The first snapshot comes at once (rates need two
/// samples).
pub fn spawn() -> Receiver<Snapshot> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut st = State::default();
        let tick = Duration::from_secs(1);
        let mut next = Instant::now();
        loop {
            let snap = st.sample();
            if tx.send(snap).is_err() {
                return; // stats screen closed
            }
            next += tick;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else {
                next = now; // fell behind (suspend): don't burst
            }
        }
    });
    rx
}

/// Values kept between samples to turn counters into rates.
#[derive(Default)]
struct State {
    at: Option<Instant>,
    cpu: Vec<(u64, u64)>,
    /// pid → busy ticks
    proc_ticks: HashMap<u32, u64>,
    /// port → (task id, decoded, prompt processed)
    slots: HashMap<u16, (i64, u64, u64)>,
    cpu_model: String,
    /// per-process VRAM, refreshed every few ticks (it changes slowly and
    /// costs an nvidia-smi run)
    vram: HashMap<u32, u64>,
    vram_age: u32,
}

/// Re-read per-process VRAM every this many ticks (or when a server appears).
const VRAM_EVERY: u32 = 3;

impl State {
    fn sample(&mut self) -> Snapshot {
        let now = Instant::now();
        let dt = self.at.map(|t| now.duration_since(t).as_secs_f64()).filter(|d| *d > 0.05);
        self.at = Some(now);

        // CPU
        let lines: Vec<(u64, u64)> = cpu_lines();
        let pct = |a: (u64, u64), b: (u64, u64)| {
            let (busy, total) = (b.0.saturating_sub(a.0), b.1.saturating_sub(a.1));
            if total == 0 { 0.0 } else { busy as f64 * 100.0 / total as f64 }
        };
        let rates: Vec<f64> = if self.cpu.len() == lines.len() {
            self.cpu.iter().zip(&lines).map(|(a, b)| pct(*a, *b)).collect()
        } else {
            vec![0.0; lines.len()]
        };
        self.cpu = lines;
        if self.cpu_model.is_empty() {
            self.cpu_model = cpu_model();
        }
        let (mhz_avg, mhz_max) = cpu_mhz();
        let cpu = Cpu {
            model: self.cpu_model.clone(),
            threads: rates.len().saturating_sub(1),
            total: rates.first().copied().unwrap_or(0.0),
            cores: rates.iter().skip(1).copied().collect(),
            temp: cpu_temp(),
            mhz_avg,
            mhz_max,
        };

        // GPU + per-process VRAM
        let gpus = gpus();

        // servers
        let ticks_per_s = 100.0; // USER_HZ on Linux
        let uptime_s = uptime();
        let by_port = server_pids();
        let new_pid = by_port.values().any(|p| !self.vram.contains_key(p));
        if self.vram_age == 0 || new_pid {
            self.vram = gpu_apps();
            for p in by_port.values() {
                self.vram.entry(*p).or_insert(0); // known, even without VRAM
            }
            self.vram_age = VRAM_EVERY;
        }
        self.vram_age -= 1;
        self.slots.retain(|port, _| by_port.contains_key(port));
        // all servers' /slots at once: one slow server doesn't delay the rest
        let ports: Vec<u16> = by_port.keys().copied().collect();
        let answers: HashMap<u16, Option<Vec<serde_json::Value>>> =
            std::thread::scope(|s| ports.iter().map(|&p| (p, s.spawn(move || slots(p)))).collect::<Vec<_>>().into_iter().map(|(p, h)| (p, h.join().ok().flatten())).collect());
        let mut servers = HashMap::new();
        let mut seen = Vec::new();
        for (&port, &pid) in &by_port {
            seen.push(pid);
            // unreadable (process exiting): no fake 0 that would spike next tick
            let times = proc_times(pid);
            let cpu_pct = match (times, dt) {
                (Some((busy, _)), Some(dt)) => match self.proc_ticks.insert(pid, busy) {
                    Some(prev) => (busy.saturating_sub(prev) as f64 / ticks_per_s / dt * 100.0 / cpu.threads.max(1) as f64).min(100.0),
                    None => 0.0,
                },
                (Some((busy, _)), None) => {
                    self.proc_ticks.insert(pid, busy);
                    0.0
                }
                (None, _) => 0.0,
            };
            let start = times.map(|t| t.1);
            let activity = self.activity(port, answers.get(&port).cloned().flatten(), dt);
            servers.insert(
                port,
                Server {
                    port,
                    pid,
                    ram: proc_rss(pid),
                    vram: self.vram.get(&pid).copied().unwrap_or(0),
                    cpu: cpu_pct,
                    uptime: start.map_or(0, |st| (uptime_s - st as f64 / ticks_per_s).max(0.0) as u64),
                    activity,
                },
            );
        }
        self.proc_ticks.retain(|p, _| seen.contains(p));

        Snapshot { cpu, gpus, mem: mem(), servers }
    }

    /// Live state from `/slots`: token rates from the counters' change.
    fn activity(&mut self, port: u16, slots: Option<Vec<serde_json::Value>>, dt: Option<f64>) -> Activity {
        let Some(slots) = slots else {
            // a missed tick: don't divide two ticks of tokens by one dt later
            self.slots.remove(&port);
            return Activity::Unknown;
        };
        let Some(s) = slots.iter().find(|s| s["is_processing"].as_bool() == Some(true)) else {
            self.slots.remove(&port);
            return Activity::Idle;
        };
        let task = s["id_task"].as_i64().unwrap_or(-1);
        let decoded = s["next_token"][0]["n_decoded"].as_u64().unwrap_or(0);
        let done = s["n_prompt_tokens_processed"].as_u64().unwrap_or(0);
        let total = s["n_prompt_tokens"].as_u64().unwrap_or(0);
        let prev = self.slots.insert(port, (task, decoded, done));
        let rate = |a: u64, b: u64| match (prev, dt) {
            (Some((t, _, _)), Some(dt)) if t == task => b.saturating_sub(a) as f64 / dt,
            _ => 0.0,
        };
        let (pd, pp) = prev.filter(|p| p.0 == task).map_or((decoded, done), |p| (p.1, p.2));
        if decoded == 0 {
            Activity::Prompt(done, total, rate(pp, done))
        } else {
            Activity::Generating(rate(pd, decoded))
        }
    }
}

/// (busy, total) ticks: whole CPU first, then each core (`cpu`, `cpu0`… of /proc/stat).
#[cfg(not(target_os = "macos"))]
fn cpu_lines() -> Vec<(u64, u64)> {
    let stat = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    stat
        .lines()
        .take_while(|l| l.starts_with("cpu"))
        .filter_map(crate::stats::parse_cpu_line)
        .collect()
}

/// Seconds since boot.
#[cfg(not(target_os = "macos"))]
fn uptime() -> f64 {
    std::fs::read_to_string("/proc/uptime").ok().and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok()).unwrap_or(0.0)
}

fn slots(port: u16) -> Option<Vec<serde_json::Value>> {
    let r = ureq::get(&format!("http://127.0.0.1:{port}/slots")).timeout(Duration::from_millis(150)).call().ok()?;
    serde_json::from_str(&r.into_string().ok()?).ok()
}

#[cfg(not(target_os = "macos"))]
fn cpu_model() -> String {
    let s = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    s.lines()
        .find(|l| l.starts_with("model name"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| tidy_cpu_name(v.trim()))
        .unwrap_or_default()
}

/// "13th Gen Intel(R) Core(TM) i9-14900HX" → "Intel Core i9-14900HX".
pub fn tidy_cpu_name(s: &str) -> String {
    let s = s.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let s = s.split(" with ").next().unwrap_or(&s).to_string();
    let words: Vec<&str> = s.split_whitespace().filter(|w| !w.ends_with("Gen") && !matches!(*w, "Processor" | "CPU")).collect();
    let words: Vec<&str> = words.into_iter().filter(|w| !w.ends_with("th") || w.len() > 4 || w.parse::<u32>().is_ok()).collect();
    words.join(" ").replace(" @ ", " ").trim().to_string()
}

/// (average, highest) current CPU clock in MHz.
#[cfg(not(target_os = "macos"))]
fn cpu_mhz() -> (f64, f64) {
    let s = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let v: Vec<f64> = s.lines().filter(|l| l.starts_with("cpu MHz")).filter_map(|l| l.split_once(':')?.1.trim().parse().ok()).collect();
    if v.is_empty() {
        return (0.0, 0.0);
    }
    (v.iter().sum::<f64>() / v.len() as f64, v.iter().copied().fold(0.0, f64::max))
}

/// CPU package temperature from hwmon (Intel coretemp, AMD k10temp/zenpower).
#[cfg(not(target_os = "macos"))]
fn cpu_temp() -> Option<f64> {
    for e in std::fs::read_dir("/sys/class/hwmon").ok()?.flatten() {
        let name = std::fs::read_to_string(e.path().join("name")).unwrap_or_default();
        if matches!(name.trim(), "coretemp" | "k10temp" | "zenpower" | "cpu_thermal") {
            let v: f64 = std::fs::read_to_string(e.path().join("temp1_input")).ok()?.trim().parse().ok()?;
            return Some(v / 1000.0);
        }
    }
    None
}

/// `nvidia-smi …` that can't hang the sampler: killed after 2 s.
pub fn nvidia_smi(args: &[&str]) -> Option<std::process::Output> {
    Command::new("timeout").arg("2").arg("nvidia-smi").args(args).output().ok().filter(|o| o.status.success())
}

fn num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok()
}

#[cfg(not(target_os = "macos"))]
fn gpus() -> Vec<Gpu> {
    let out = nvidia_smi(&[
        "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw,power.limit,clocks.gr,clocks.max.gr,clocks.mem",
        "--format=csv,noheader,nounits",
    ]);
    let Some(o) = out else { return Vec::new() };
    String::from_utf8_lossy(&o.stdout).lines().filter_map(parse_gpu_line).collect()
}

/// One `nvidia-smi --query-gpu` CSV line ("[N/A]" fields become None).
pub fn parse_gpu_line(line: &str) -> Option<Gpu> {
    let f: Vec<&str> = line.split(',').map(str::trim).collect();
    if f.len() < 10 {
        return None;
    }
    Some(Gpu {
        name: f[0].replace("NVIDIA ", "").replace("GeForce ", ""),
        util: num(f[1]).unwrap_or(0.0),
        mem_used: num(f[2]).unwrap_or(0.0),
        mem_total: num(f[3]).unwrap_or(0.0),
        temp: num(f[4]),
        power: num(f[5]),
        power_limit: num(f[6]),
        clock: num(f[7]),
        clock_max: num(f[8]),
        mem_clock: num(f[9]),
    })
}

/// pid → VRAM bytes of GPU compute processes.
#[cfg(not(target_os = "macos"))]
fn gpu_apps() -> HashMap<u32, u64> {
    let out = nvidia_smi(&["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"]);
    let mut m = HashMap::new();
    if let Some(o) = out {
        for l in String::from_utf8_lossy(&o.stdout).lines() {
            if let Some((p, v)) = l.split_once(',') {
                if let (Ok(p), Ok(v)) = (p.trim().parse::<u32>(), v.trim().parse::<u64>()) {
                    *m.entry(p).or_insert(0) += v * 1024 * 1024;
                }
            }
        }
    }
    m
}

/// port → pid of running `llama … serve` processes.
#[cfg(not(target_os = "macos"))]
fn server_pids() -> HashMap<u16, u32> {
    let out = Command::new("pgrep").args(["-af", "llama.*serve"]).output();
    let mut m = HashMap::new();
    if let Ok(o) = out {
        for l in String::from_utf8_lossy(&o.stdout).lines() {
            if let Some((pid, port)) = parse_pgrep_line(l) {
                // a wrapper shell with the same words is not the server
                let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
                if is_server_comm(comm.trim()) {
                    m.insert(port, pid);
                }
            }
        }
    }
    m
}

/// Process names of llama.cpp servers (llama, llama-bin, llama-server…),
/// not shells or tools that only mention them.
pub fn is_server_comm(comm: &str) -> bool {
    comm.starts_with("llama")
}

/// "1739 /path/llama-bin serve … --port 8080 …" → (1739, 8080).
pub fn parse_pgrep_line(l: &str) -> Option<(u32, u16)> {
    let toks: Vec<&str> = l.split_whitespace().collect();
    if !toks.contains(&"serve") {
        return None;
    }
    let pid = toks.first()?.parse().ok()?;
    let port = toks.iter().position(|t| *t == "--port").and_then(|i| toks.get(i + 1))?.parse().ok()?;
    Some((pid, port))
}

/// (utime + stime, start time) in clock ticks from /proc/<pid>/stat.
#[cfg(not(target_os = "macos"))]
fn proc_times(pid: u32) -> Option<(u64, u64)> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_proc_stat(&s)
}

pub fn parse_proc_stat(s: &str) -> Option<(u64, u64)> {
    // the command name is in parentheses and may contain spaces
    let rest = s.get(s.rfind(')')? + 2..)?; // a cut read must not panic
    let f: Vec<&str> = rest.split_whitespace().collect();
    // after ")": state is field 3, utime 14, stime 15, starttime 22 → index -3
    let get = |i: usize| f.get(i - 3).and_then(|v| v.parse::<u64>().ok());
    Some((get(14)? + get(15)?, get(22)?))
}

/// Resident memory (anon + file + shmem) in bytes.
#[cfg(not(target_os = "macos"))]
fn proc_rss(pid: u32) -> u64 {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    s.lines().find(|l| l.starts_with("VmRSS:")).and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()).unwrap_or(0) * 1024
}

#[cfg(not(target_os = "macos"))]
fn mem() -> Mem {
    let s = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    parse_meminfo(&s)
}

pub fn parse_meminfo(s: &str) -> Mem {
    let kb = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()).unwrap_or(0) * 1024;
    Mem { total: kb("MemTotal:"), available: kb("MemAvailable:"), swap_total: kb("SwapTotal:"), swap_free: kb("SwapFree:") }
}

// ---- macOS: the same values from Mach, ps, sysctl, vm_stat and ioreg -------
// (Apple Silicon has no per-process VRAM: GPU memory is in the RSS.)

#[cfg(target_os = "macos")]
fn cpu_lines() -> Vec<(u64, u64)> {
    crate::macos::cpu_ticks()
}

#[cfg(target_os = "macos")]
fn uptime() -> f64 {
    crate::macos::uptime()
}

#[cfg(target_os = "macos")]
fn cpu_model() -> String {
    crate::macos::cpu_model()
}

/// Apple Silicon doesn't report clocks to normal users: 0 hides the row part.
#[cfg(target_os = "macos")]
fn cpu_mhz() -> (f64, f64) {
    (0.0, 0.0)
}

/// Needs the SMC (root or a private API): not shown.
#[cfg(target_os = "macos")]
fn cpu_temp() -> Option<f64> {
    None
}

#[cfg(target_os = "macos")]
fn gpus() -> Vec<Gpu> {
    crate::macos::gpus()
}

#[cfg(target_os = "macos")]
fn gpu_apps() -> HashMap<u32, u64> {
    HashMap::new()
}

#[cfg(target_os = "macos")]
fn server_pids() -> HashMap<u16, u32> {
    crate::macos::server_lines().iter().filter_map(|l| parse_pgrep_line(l)).map(|(pid, port)| (port, pid)).collect()
}

/// (CPU time, start time) in 1/100 s ticks, like Linux USER_HZ.
#[cfg(target_os = "macos")]
fn proc_times(pid: u32) -> Option<(u64, u64)> {
    let r = crate::macos::proc(pid)?;
    let start = (uptime() - r.elapsed as f64).max(0.0);
    Some(((r.cpu * 100.0) as u64, (start * 100.0) as u64))
}

#[cfg(target_os = "macos")]
fn proc_rss(pid: u32) -> u64 {
    crate::macos::proc(pid).map_or(0, |r| r.rss)
}

#[cfg(target_os = "macos")]
fn mem() -> Mem {
    crate::macos::mem()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsers() {
        let g = parse_gpu_line("NVIDIA GeForce RTX 4060 Laptop GPU, 41, 7656, 8188, 62, 94.52, [N/A], 2610, 3105, 8001").unwrap();
        assert_eq!(g.name, "RTX 4060 Laptop GPU");
        assert_eq!((g.util, g.mem_used, g.temp, g.power, g.power_limit), (41.0, 7656.0, Some(62.0), Some(94.52), None));
        assert!(parse_gpu_line("short, line").is_none());

        assert_eq!(parse_pgrep_line("1739 /home/x/.local/bin/llama-bin serve -m a.gguf --port 8080 -t 8"), Some((1739, 8080)));
        assert_eq!(parse_pgrep_line("22 bash -c llama serve"), None);
        assert!(is_server_comm("llama-bin") && is_server_comm("llama"));
        assert!(!is_server_comm("bash") && !is_server_comm("start-qwen36-35"));

        // pid (comm with space) state … utime=14 stime=15 … starttime=22
        let st = "4242 (llama bin) S 1 2 3 4 5 6 7 8 9 10 500 70 0 0 20 0 30 0 12345 999";
        assert_eq!(parse_proc_stat(st), Some((570, 12345)));
        assert_eq!(parse_proc_stat("4242 (llama)"), None); // cut read
        assert_eq!(parse_proc_stat("4242 (llama) "), None);

        let m = parse_meminfo("MemTotal: 100 kB\nMemAvailable: 40 kB\nSwapTotal: 8 kB\nSwapFree: 6 kB\n");
        assert_eq!((m.total, m.available, m.swap_total, m.swap_free), (102400, 40960, 8192, 6144));

        assert_eq!(tidy_cpu_name("13th Gen Intel(R) Core(TM) i9-14900HX"), "Intel Core i9-14900HX");
        assert_eq!(tidy_cpu_name("AMD Ryzen 9 7950X 16-Core Processor"), "AMD Ryzen 9 7950X 16-Core");
    }
}
