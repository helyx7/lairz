//! macOS versions of the Linux /proc, /sys and nvidia-smi probes: CPU ticks
//! (Mach `host_processor_info`), memory (`vm_stat`, `sysctl`), processes
//! (`ps`), GPU (`system_profiler` once, `ioreg` per tick) and the PC sheet
//! facts (`sw_vers`, `sysctl`, `mount`). Apple Silicon memory is unified:
//! the GPU uses the same RAM, so VRAM is shown as that RAM and never added
//! on top of it.
//!
//! The parsers are plain functions on captured text and build on every OS
//! (so Linux CI tests them); only the parts that run commands or call Mach
//! are macOS-only. Every command runs through [`run`], which kills it after
//! a time limit so a stuck tool never freezes the UI or the sampler.
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Run `cmd args`, kill it after `ms` milliseconds. (exit ok, stdout).
/// None if it can't start or ran out of time.
pub fn run_full(cmd: &str, args: &[&str], ms: u64) -> Option<(bool, String)> {
    let mut child = Command::new(cmd).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    // read in a thread: a full pipe would block the child before it exits
    let reader = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = out.read_to_end(&mut b);
        b
    });
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                let b = reader.join().ok()?;
                return Some((st.success(), String::from_utf8_lossy(&b).into_owned()));
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None; // reader ends on EOF by itself
            }
        }
    }
}

/// stdout of a command that exited ok within `ms`.
pub fn run(cmd: &str, args: &[&str], ms: u64) -> Option<String> {
    run_full(cmd, args, ms).filter(|(ok, _)| *ok).map(|(_, s)| s)
}

// ---- parsers (any OS) ------------------------------------------------------

/// Memory from `vm_stat`, in bytes.
#[derive(Debug, Default, PartialEq)]
pub struct VmStat {
    pub page: u64,
    pub free: u64,
    pub active: u64,
    pub inactive: u64,
    pub speculative: u64,
    pub wired: u64,
    pub compressed: u64,
}

impl VmStat {
    /// What can be handed out without swapping (free + inactive + speculative),
    /// like Linux `MemAvailable`.
    pub fn available(&self) -> u64 {
        self.free + self.inactive + self.speculative
    }
}

/// `vm_stat` output → bytes per kind (page size from its first line).
pub fn parse_vm_stat(s: &str) -> Option<VmStat> {
    let head = s.lines().next()?;
    let page: u64 = head.split("page size of ").nth(1)?.split_whitespace().next()?.parse().ok()?;
    let get = |k: &str| -> u64 {
        s.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix(':'))
            .and_then(|v| v.trim().trim_end_matches('.').parse::<u64>().ok())
            .unwrap_or(0)
            * page
    };
    Some(VmStat {
        page,
        free: get("Pages free"),
        active: get("Pages active"),
        inactive: get("Pages inactive"),
        speculative: get("Pages speculative"),
        wired: get("Pages wired down"),
        compressed: get("Pages occupied by compressor"),
    })
}

/// `sysctl -n vm.swapusage` ("total = 2048.00M  used = 1024.50M  free = 1023.50M  (encrypted)")
/// → (total, free) bytes.
pub fn parse_swapusage(s: &str) -> Option<(u64, u64)> {
    let val = |k: &str| -> Option<u64> {
        let v = s.split(&format!("{k} = ")).nth(1)?.split_whitespace().next()?;
        let (n, unit) = v.split_at(v.find(|c: char| c.is_ascii_alphabetic())?);
        let mul = match unit {
            "K" => 1u64 << 10,
            "M" => 1 << 20,
            "G" => 1 << 30,
            "T" => 1 << 40,
            _ => return None,
        };
        Some((n.parse::<f64>().ok()? * mul as f64) as u64)
    };
    Some((val("total")?, val("free")?))
}

/// `sysctl -n kern.boottime` ("{ sec = 1732780800, usec = 5 } Thu Nov 28 …") → seconds.
pub fn parse_boottime(s: &str) -> Option<u64> {
    s.split("sec = ").nth(1)?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// A ps time ("[dd-][hh:]mm:ss[.cc]", cputime or etime) → seconds.
pub fn parse_ps_time(s: &str) -> Option<f64> {
    let (days, rest) = match s.split_once('-') {
        Some((d, r)) => (d.parse::<f64>().ok()?, r),
        None => (0.0, s),
    };
    let mut secs = 0.0;
    for part in rest.split(':') {
        secs = secs * 60.0 + part.parse::<f64>().ok()?;
    }
    Some(days * 86400.0 + secs)
}

/// One process from `ps -axww -o pid=,rss=,time=,etime=,ucomm=,args=`.
#[derive(Clone, Debug, PartialEq)]
pub struct PsRow {
    pub pid: u32,
    /// resident memory, bytes
    pub rss: u64,
    /// CPU time used, seconds
    pub cpu: f64,
    /// running for, seconds
    pub elapsed: u64,
    /// process name (like Linux /proc/<pid>/comm)
    pub comm: String,
    pub args: String,
}

impl PsRow {
    /// The same "pid args…" line `pgrep -af` prints on Linux.
    pub fn pgrep_line(&self) -> String {
        format!("{} {}", self.pid, self.args)
    }
}

pub const PS_ARGS: &[&str] = &["-axww", "-o", "pid=,rss=,time=,etime=,ucomm=,args="];

pub fn parse_ps_row(l: &str) -> Option<PsRow> {
    let mut t = l.split_whitespace();
    let pid = t.next()?.parse().ok()?;
    let rss = t.next()?.parse::<u64>().ok()? * 1024;
    let cpu = parse_ps_time(t.next()?)?;
    let elapsed = parse_ps_time(t.next()?)? as u64;
    let comm = t.next()?.to_string();
    let args = t.collect::<Vec<_>>().join(" ");
    Some(PsRow { pid, rss, cpu, elapsed, comm, args })
}

pub fn parse_ps(s: &str) -> Vec<PsRow> {
    s.lines().filter_map(parse_ps_row).collect()
}

/// A GPU from `system_profiler SPDisplaysDataType`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuInfo {
    pub name: String,
    pub cores: Option<u32>,
    /// own VRAM (Intel Macs with a discrete GPU); None = unified memory
    pub vram: Option<u64>,
}

/// "8 GB" / "1536 MB" → bytes.
fn size_bytes(s: &str) -> Option<u64> {
    let mut t = s.split_whitespace();
    let n: f64 = t.next()?.parse().ok()?;
    let mul: u64 = match t.next()? {
        "KB" => 1 << 10,
        "MB" => 1 << 20,
        "GB" => 1 << 30,
        "TB" => 1 << 40,
        _ => return None,
    };
    Some((n * mul as f64) as u64)
}

pub fn parse_displays(s: &str) -> Vec<GpuInfo> {
    let mut v: Vec<GpuInfo> = Vec::new();
    for l in s.lines() {
        let Some((k, val)) = l.trim().split_once(':') else { continue };
        let val = val.trim();
        match k {
            "Chipset Model" => v.push(GpuInfo { name: val.to_string(), ..Default::default() }),
            "Total Number of Cores" => {
                if let Some(g) = v.last_mut() {
                    g.cores = val.parse().ok();
                }
            }
            k if k.starts_with("VRAM (") => {
                if let Some(g) = v.last_mut() {
                    // "Total" wins over "Dynamic, Max"
                    if g.vram.is_none() || k == "VRAM (Total)" {
                        g.vram = size_bytes(val);
                    }
                }
            }
            _ => {}
        }
    }
    v
}

/// Live GPU numbers from `ioreg -r -d 1 -w 0 -c IOAccelerator`, one per GPU:
/// (busy %, memory in use in bytes).
pub fn parse_ioreg(s: &str) -> Vec<(Option<f64>, Option<u64>)> {
    let num = |line: &str, key: &str| -> Option<u64> {
        let rest = line.split(&format!("\"{key}\"=")).nth(1)?;
        rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
    };
    s.lines()
        .filter(|l| l.contains("\"PerformanceStatistics\""))
        .map(|l| {
            let util = num(l, "Device Utilization %").map(|u| u as f64);
            let mem = num(l, "In use system memory").or_else(|| num(l, "vramUsedBytes"));
            (util, mem)
        })
        .collect()
}

/// `sw_vers` → "macOS 15.1".
pub fn parse_sw_vers(s: &str) -> String {
    let get = |k: &str| s.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(':')).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    match (get("ProductName"), get("ProductVersion")) {
        (Some(n), Some(v)) => format!("{n} {v}"),
        (Some(n), None) => n,
        (None, Some(v)) => format!("macOS {v}"),
        (None, None) => "macOS".into(),
    }
}

/// Filesystem of `/` from `mount` ("/dev/disk3s1s1 on / (apfs, sealed, …)").
pub fn parse_mount_root(s: &str) -> String {
    s.lines()
        .filter_map(|l| {
            let rest = l.split_once(" on / (")?.1;
            rest.split([',', ')']).next().map(|t| t.trim().to_string())
        })
        .next_back()
        .unwrap_or_default()
}

// ---- live probes (macOS only) ----------------------------------------------

#[cfg(target_os = "macos")]
pub use live::*;

#[cfg(target_os = "macos")]
mod live {
    use super::*;
    use std::sync::{Mutex, OnceLock};

    /// One sysctl value as text.
    pub fn sysctl(key: &str) -> Option<String> {
        run("sysctl", &["-n", key], 2000).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    /// Physical RAM in bytes (cached: it doesn't change).
    pub fn mem_total() -> u64 {
        static T: OnceLock<u64> = OnceLock::new();
        *T.get_or_init(|| sysctl("hw.memsize").and_then(|s| s.parse().ok()).unwrap_or(0))
    }

    pub fn vm_stat() -> Option<VmStat> {
        parse_vm_stat(&run("vm_stat", &[], 2000)?)
    }

    pub fn mem_available() -> u64 {
        vm_stat().map_or(0, |v| v.available())
    }

    pub fn swap() -> (u64, u64) {
        sysctl("vm.swapusage").and_then(|s| parse_swapusage(&s)).unwrap_or((0, 0))
    }

    pub fn mem() -> crate::sampler::Mem {
        let (swap_total, swap_free) = swap();
        crate::sampler::Mem { total: mem_total(), available: mem_available(), swap_total, swap_free }
    }

    /// Seconds since boot.
    pub fn uptime() -> f64 {
        let boot = sysctl("kern.boottime").and_then(|s| parse_boottime(&s)).unwrap_or(0);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if boot == 0 { 0.0 } else { now.saturating_sub(boot) as f64 }
    }

    /// All processes. One `ps` run serves a whole sampler tick: answers
    /// younger than 300 ms are reused.
    pub fn procs() -> Vec<PsRow> {
        static CACHE: Mutex<Option<(Instant, Vec<PsRow>)>> = Mutex::new(None);
        let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, rows)) = c.as_ref() {
            if at.elapsed() < Duration::from_millis(300) {
                return rows.clone();
            }
        }
        let rows = run("ps", PS_ARGS, 3000).map(|s| parse_ps(&s)).unwrap_or_default();
        *c = Some((Instant::now(), rows.clone()));
        rows
    }

    pub fn proc(pid: u32) -> Option<PsRow> {
        procs().into_iter().find(|r| r.pid == pid)
    }

    /// Running llama.cpp servers as `pgrep -af` lines ("pid args…").
    pub fn server_lines() -> Vec<String> {
        procs()
            .into_iter()
            .filter(|r| crate::sampler::is_server_comm(&r.comm) && r.args.contains("serve"))
            .map(|r| r.pgrep_line())
            .collect()
    }

    /// (busy, total) CPU ticks: the whole CPU first, then each core (the
    /// same shape as the `cpu`, `cpu0`… lines of Linux /proc/stat).
    // libc marks the Mach calls deprecated in favour of the mach2 crate; they
    // still work and save a dependency.
    #[allow(deprecated)]
    pub fn cpu_ticks() -> Vec<(u64, u64)> {
        let mut n: libc::natural_t = 0;
        let mut info: libc::processor_info_array_t = std::ptr::null_mut();
        let mut cnt: libc::mach_msg_type_number_t = 0;
        // SAFETY: plain Mach call; on success the kernel hands us `cnt`
        // integers that we copy out and then give back with vm_deallocate.
        let cores: Vec<(u64, u64)> = unsafe {
            let r = libc::host_processor_info(libc::mach_host_self(), libc::PROCESSOR_CPU_LOAD_INFO, &mut n, &mut info, &mut cnt);
            if r != libc::KERN_SUCCESS || info.is_null() {
                return Vec::new();
            }
            let raw = std::slice::from_raw_parts(info, cnt as usize).to_vec();
            libc::vm_deallocate(libc::mach_task_self(), info as libc::vm_address_t, cnt as usize * std::mem::size_of::<libc::integer_t>());
            raw
        }
        .chunks(libc::CPU_STATE_MAX as usize)
        .take(n as usize)
        .map(|c| {
            let t = |i: libc::c_int| c.get(i as usize).map_or(0, |v| *v as u32 as u64);
            let busy = t(libc::CPU_STATE_USER) + t(libc::CPU_STATE_SYSTEM) + t(libc::CPU_STATE_NICE);
            (busy, busy + t(libc::CPU_STATE_IDLE))
        })
        .collect();
        if cores.is_empty() {
            return cores;
        }
        let all = cores.iter().fold((0, 0), |a, c| (a.0 + c.0, a.1 + c.1));
        std::iter::once(all).chain(cores).collect()
    }

    /// "Apple M2 Pro" / "Intel Core i9-9980HK" (cached).
    pub fn cpu_model() -> String {
        static M: OnceLock<String> = OnceLock::new();
        M.get_or_init(|| sysctl("machdep.cpu.brand_string").map(|s| crate::sampler::tidy_cpu_name(&s)).unwrap_or_default()).clone()
    }

    /// GPUs from system_profiler, asked once per run (it takes ~1 s).
    pub fn gpu_info() -> Vec<GpuInfo> {
        static G: OnceLock<Vec<GpuInfo>> = OnceLock::new();
        G.get_or_init(|| run("system_profiler", &["SPDisplaysDataType"], 10_000).map(|s| parse_displays(&s)).unwrap_or_default()).clone()
    }

    /// Stats-screen GPUs. Memory is in MiB like nvidia-smi's; a GPU without
    /// its own VRAM shows the unified RAM.
    pub fn gpus() -> Vec<crate::sampler::Gpu> {
        let live = run("ioreg", &["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"], 2000).map(|s| parse_ioreg(&s)).unwrap_or_default();
        let mib = |b: u64| b as f64 / (1024.0 * 1024.0);
        gpu_info()
            .into_iter()
            .enumerate()
            .map(|(i, g)| {
                let (util, used) = live.get(i).copied().unwrap_or((None, None));
                crate::sampler::Gpu {
                    name: g.name,
                    util: util.unwrap_or(0.0),
                    mem_used: used.map_or(0.0, mib),
                    mem_total: mib(g.vram.unwrap_or_else(mem_total)),
                    ..Default::default()
                }
            })
            .collect()
    }

    /// (name, memory bytes) for the PC sheet; unified memory is named so.
    pub fn sheet_gpus() -> Vec<(String, u64)> {
        gpu_info()
            .into_iter()
            .map(|g| match g.vram {
                Some(v) => (g.name, v),
                None => (format!("{} (unified memory)", g.name), mem_total()),
            })
            .collect()
    }

    pub fn os_name() -> String {
        parse_sw_vers(&run("sw_vers", &[], 2000).unwrap_or_default())
    }

    pub fn kernel() -> String {
        sysctl("kern.osrelease").map(|v| format!("Darwin {v}")).unwrap_or_default()
    }

    pub fn root_fs() -> String {
        parse_mount_root(&run("mount", &[], 2000).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VM_STAT: &str = "Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                                9817.
Pages active:                            612000.
Pages inactive:                          598000.
Pages speculative:                         4183.
Pages throttled:                              0.
Pages wired down:                        180000.
Pages purgeable:                          10000.
\"Translation faults\":                1234567890.
Pages copy-on-write:                   12345678.
File-backed pages:                       500000.
Anonymous pages:                         714183.
Pages stored in compressor:              400000.
Pages occupied by compressor:            120000.
Swapins:                                      0.
";

    #[test]
    fn vm_stat_parses() {
        let v = parse_vm_stat(VM_STAT).unwrap();
        assert_eq!(v.page, 16384);
        assert_eq!(v.free, 9817 * 16384);
        assert_eq!(v.inactive, 598000 * 16384);
        assert_eq!(v.wired, 180000 * 16384);
        assert_eq!(v.compressed, 120000 * 16384);
        assert_eq!(v.available(), (9817 + 598000 + 4183) * 16384);
        assert_eq!(parse_vm_stat(""), None);
        assert_eq!(parse_vm_stat("Mach Virtual Memory Statistics:"), None);
        // Intel Macs: 4 KiB pages
        let intel = "Mach Virtual Memory Statistics: (page size of 4096 bytes)\nPages free: 10.\n";
        assert_eq!(parse_vm_stat(intel).unwrap().free, 40960);
    }

    #[test]
    fn sysctl_values() {
        assert_eq!(parse_swapusage("total = 2048.00M  used = 1024.50M  free = 1023.50M  (encrypted)"), Some((2048 << 20, (1023.5 * 1048576.0) as u64)));
        assert_eq!(parse_swapusage("total = 0.00M  used = 0.00M  free = 0.00M  (encrypted)"), Some((0, 0)));
        assert_eq!(parse_swapusage("total = 1.50G  used = 0.00M  free = 1.50G"), Some((3 << 29, 3 << 29)));
        assert_eq!(parse_swapusage("garbage"), None);
        assert_eq!(parse_boottime("{ sec = 1732780800, usec = 123456 } Thu Nov 28 08:00:00 2024"), Some(1732780800));
        assert_eq!(parse_boottime(""), None);
    }

    #[test]
    fn ps_rows() {
        assert_eq!(parse_ps_time("0:00.03"), Some(0.03));
        assert_eq!(parse_ps_time("125:01.50"), Some(7501.5));
        assert_eq!(parse_ps_time("01:02:03"), Some(3723.0));
        assert_eq!(parse_ps_time("2-01:00:00"), Some(2.0 * 86400.0 + 3600.0));
        assert_eq!(parse_ps_time("x"), None);
        let out = "    1  12345   3:21.07 12-03:04:05 launchd          /sbin/launchd
 1739 5242880  12:34.56    01:02:03 llama-server     /opt/homebrew/bin/llama-server -m /Users/u/m/a.gguf --port 8080 -c 8192
 1800   2048   0:00.01       00:05 zsh              -zsh
";
        let rows = parse_ps(out);
        assert_eq!(rows.len(), 3);
        let r = &rows[1];
        assert_eq!((r.pid, r.rss, r.elapsed, r.comm.as_str()), (1739, 5242880 * 1024, 3723, "llama-server"));
        assert!((r.cpu - 754.56).abs() < 1e-9);
        assert_eq!(r.pgrep_line(), "1739 /opt/homebrew/bin/llama-server -m /Users/u/m/a.gguf --port 8080 -c 8192");
        // the Linux pgrep parser reads it the same way
        assert_eq!(crate::sampler::parse_pgrep_line(&r.pgrep_line()), None); // no "serve" word
        let serve = PsRow { args: "/usr/local/bin/llama serve -m a --port 9090".into(), ..r.clone() };
        assert_eq!(crate::sampler::parse_pgrep_line(&serve.pgrep_line()), Some((1739, 9090)));
        assert_eq!(parse_ps_row("abc"), None);
        assert_eq!(parse_ps_row("12 34"), None);
    }

    #[test]
    fn displays_apple_and_intel() {
        let apple = "Graphics/Displays:

    Apple M2 Pro:

      Chipset Model: Apple M2 Pro
      Type: GPU
      Bus: Built-In
      Total Number of Cores: 19
      Vendor: Apple (0x106b)
      Metal Support: Metal 3
      Displays:
        Color LCD:
          Display Type: Built-in Liquid Retina XDR Display
          Resolution: 3456 x 2234 Retina
";
        assert_eq!(parse_displays(apple), vec![GpuInfo { name: "Apple M2 Pro".into(), cores: Some(19), vram: None }]);
        let intel = "Graphics/Displays:

    Intel UHD Graphics 630:

      Chipset Model: Intel UHD Graphics 630
      Type: GPU
      Bus: Built-In
      VRAM (Dynamic, Max): 1536 MB
      Vendor: Intel

    AMD Radeon Pro 5500M:

      Chipset Model: AMD Radeon Pro 5500M
      Type: GPU
      Bus: PCIe
      PCIe Lane Width: x16
      VRAM (Total): 8 GB
      Vendor: AMD (0x1002)
";
        let g = parse_displays(intel);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].vram, Some(1536 << 20));
        assert_eq!((g[1].name.as_str(), g[1].vram), ("AMD Radeon Pro 5500M", Some(8 << 30)));
        assert!(parse_displays("").is_empty());
    }

    #[test]
    fn ioreg_stats() {
        let s = r#"+-o AGXAcceleratorG14X  <class AGXAcceleratorG14X, id 0x100000abc, registered, matched, active, busy 0 (0 ms), retain 50>
    {
      "IOClass" = "AGXAcceleratorG14X"
      "PerformanceStatistics" = {"In use system memory (driver)"=0,"Alloc system memory"=6123456512,"Tiler Utilization %"=3,"Renderer Utilization %"=4,"Device Utilization %"=12,"In use system memory"=1073741824}
    }
"#;
        assert_eq!(parse_ioreg(s), vec![(Some(12.0), Some(1 << 30))]);
        assert!(parse_ioreg("nothing").is_empty());
    }

    #[test]
    fn os_facts() {
        assert_eq!(parse_sw_vers("ProductName:\t\tmacOS\nProductVersion:\t\t15.1\nBuildVersion:\t\t24B83\n"), "macOS 15.1");
        assert_eq!(parse_sw_vers(""), "macOS");
        let m = "/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)\ndevfs on /dev (devfs, local, nobrowse)\n/dev/disk3s5 on /System/Volumes/Data (apfs, local, journaled, nobrowse)\n";
        assert_eq!(parse_mount_root(m), "apfs");
        assert_eq!(parse_mount_root(""), "");
        assert_eq!(crate::sampler::tidy_cpu_name("Apple M2 Pro"), "Apple M2 Pro");
        assert_eq!(crate::sampler::tidy_cpu_name("Intel(R) Core(TM) i9-9980HK CPU @ 2.40GHz"), "Intel Core i9-9980HK 2.40GHz");
    }

    #[test]
    fn commands_time_out() {
        let t = Instant::now();
        assert_eq!(run("sleep", &["5"], 200), None);
        assert!(t.elapsed() < Duration::from_secs(2));
        assert_eq!(run("echo", &["hi"], 2000).as_deref(), Some("hi\n"));
        assert_eq!(run("false", &[], 2000), None);
        assert_eq!(run_full("false", &[], 2000), Some((false, String::new())));
        assert_eq!(run("/nonexistent-lairz-cmd", &[], 200), None);
    }
}
