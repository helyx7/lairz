//! A short, read-only sheet about this PC (OS, CPU, GPU, RAM, disk, desktop,
//! shell, package managers) added to the system message, so models give
//! advice that fits the machine. Nothing personal (no user or host name).
//! Built once per run: the hardware doesn't change while LairZ is open.
use std::sync::OnceLock;

#[derive(Default, Debug, PartialEq)]
pub struct Facts {
    pub os: String,
    pub kernel: String,
    pub cpu: String,
    pub threads: usize,
    /// (name, VRAM bytes)
    pub gpus: Vec<(String, u64)>,
    pub ram: u64,
    pub swap: u64,
    /// filesystem of `/` (btrfs, ext4…)
    pub root_fs: String,
    pub desktop: String,
    pub shell: String,
    pub pkg: Vec<String>,
}

/// The note for the system message (built on first call, then cached).
pub fn spec_note() -> String {
    static NOTE: OnceLock<String> = OnceLock::new();
    NOTE.get_or_init(|| render(&gather())).clone()
}

#[cfg(not(target_os = "macos"))]
pub fn gather() -> Facts {
    let mem = crate::sampler::parse_meminfo(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default());
    Facts {
        os: os_name(&std::fs::read_to_string("/etc/os-release").unwrap_or_default()),
        kernel: std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default().trim().to_string(),
        cpu: cpu(),
        threads: std::thread::available_parallelism().map_or(0, |n| n.get()),
        gpus: gpus(),
        ram: mem.total,
        swap: mem.swap_total,
        root_fs: root_fs(&std::fs::read_to_string("/proc/mounts").unwrap_or_default()),
        desktop: std::env::var("XDG_CURRENT_DESKTOP").or_else(|_| std::env::var("DESKTOP_SESSION")).unwrap_or_default(),
        shell: std::env::var("SHELL").ok().and_then(|s| s.rsplit('/').next().map(str::to_string)).unwrap_or_default(),
        pkg: ["pacman", "paru", "yay", "apt", "dnf", "zypper", "nix", "flatpak", "snap", "brew"]
            .into_iter()
            .filter(|p| in_path(p))
            .map(str::to_string)
            .collect(),
    }
}

/// macOS: sw_vers, sysctl, system_profiler, mount. Apple GPUs have no
/// VRAM of their own: they are listed with the unified RAM.
#[cfg(target_os = "macos")]
pub fn gather() -> Facts {
    use crate::macos;
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "Aqua".into());
    Facts {
        os: macos::os_name(),
        kernel: macos::kernel(),
        cpu: macos::cpu_model(),
        threads: std::thread::available_parallelism().map_or(0, |n| n.get()),
        gpus: macos::sheet_gpus(),
        ram: macos::mem_total(),
        swap: macos::swap().0,
        root_fs: macos::root_fs(),
        desktop,
        shell: std::env::var("SHELL").ok().and_then(|s| s.rsplit('/').next().map(str::to_string)).unwrap_or_default(),
        pkg: ["brew", "port", "nix"].into_iter().filter(|p| in_path(p)).map(str::to_string).collect(),
    }
}

/// "CachyOS (Arch-based)" from /etc/os-release.
pub fn os_name(os_release: &str) -> String {
    let get = |k: &str| {
        os_release
            .lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .map(|v| v.trim().trim_matches('"').to_string())
            .filter(|v| !v.is_empty())
    };
    let name = get("PRETTY_NAME").or_else(|| get("NAME")).unwrap_or_else(|| "Linux".into());
    match get("ID_LIKE") {
        Some(like) if !name.to_lowercase().contains(&like.to_lowercase()) => {
            let first = like.split_whitespace().next().unwrap_or(&like);
            let mut c = first.chars();
            let cap = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
            format!("{name} ({cap}-based)")
        }
        _ => name,
    }
}

fn cpu() -> String {
    let s = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    s.lines()
        .find(|l| l.starts_with("model name"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| crate::sampler::tidy_cpu_name(v.trim()))
        .unwrap_or_default()
}

fn gpus() -> Vec<(String, u64)> {
    let Some(o) = crate::sampler::nvidia_smi(&["--query-gpu=name,memory.total", "--format=csv,noheader,nounits"]) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&o.stdout).lines().filter_map(parse_gpu).collect()
}

/// "NVIDIA GeForce RTX 4060 Laptop GPU, 8188" (MiB) → (name, bytes).
pub fn parse_gpu(line: &str) -> Option<(String, u64)> {
    let (name, mib) = line.rsplit_once(',')?;
    Some((name.trim().to_string(), mib.trim().parse::<u64>().ok()? * 1024 * 1024))
}

/// Filesystem type mounted at `/` (last match wins, like the kernel's view).
pub fn root_fs(mounts: &str) -> String {
    mounts
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.get(1) == Some(&"/")).then(|| f.get(2).map(|t| t.to_string())).flatten()
        })
        .last()
        .unwrap_or_default()
}

fn in_path(prog: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(prog).is_file()))
}

fn gb(b: u64) -> String {
    format!("{:.0} GB", b as f64 / 1024f64.powi(3))
}

pub fn render(f: &Facts) -> String {
    let mut s = String::from(
        "About the user's computer (read-only facts; use them so advice, commands and model \
         or settings suggestions fit this machine):\n",
    );
    let mut line = |k: &str, v: String| {
        if !v.trim().is_empty() {
            s.push_str(&format!("- {k}: {v}\n"));
        }
    };
    let os = if f.kernel.is_empty() { f.os.clone() } else { format!("{}, kernel {}", f.os, f.kernel) };
    line("OS", os);
    let cpu = match (f.cpu.is_empty(), f.threads) {
        (true, _) => String::new(),
        (false, 0) => f.cpu.clone(),
        (false, t) => format!("{}, {t} threads", f.cpu),
    };
    line("CPU", cpu);
    line("GPU", f.gpus.iter().map(|(n, v)| format!("{n}, {} VRAM", gb(*v))).collect::<Vec<_>>().join("; "));
    if f.ram > 0 {
        line("RAM", if f.swap > 0 { format!("{}, swap {}", gb(f.ram), gb(f.swap)) } else { gb(f.ram) });
    }
    line("Root filesystem", f.root_fs.clone());
    line("Desktop", f.desktop.clone());
    line("Shell", f.shell.clone());
    line("Package managers", f.pkg.join(", "));
    if !f.pkg.is_empty() {
        s.push_str("Give install commands for these package managers, not others.\n");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_name_adds_base_distro() {
        let cachy = "NAME=\"CachyOS Linux\"\nPRETTY_NAME=\"CachyOS\"\nID=cachyos\nID_LIKE=arch\n";
        assert_eq!(os_name(cachy), "CachyOS (Arch-based)");
        assert_eq!(os_name("PRETTY_NAME=\"Arch Linux\"\nID=arch\n"), "Arch Linux");
        assert_eq!(os_name("NAME=Fedora\nID_LIKE=\"fedora\"\n"), "Fedora"); // no "(Fedora-based)"
        assert_eq!(os_name(""), "Linux");
    }

    #[test]
    fn parses_gpu_and_mounts() {
        assert_eq!(parse_gpu("NVIDIA GeForce RTX 4060 Laptop GPU, 8188"), Some(("NVIDIA GeForce RTX 4060 Laptop GPU".into(), 8188 * 1024 * 1024)));
        assert_eq!(parse_gpu("garbage"), None);
        let m = "proc /proc proc rw 0 0\n/dev/nvme0n1p2 / btrfs rw,subvol=/@ 0 0\n/dev/nvme0n1p2 /home btrfs rw 0 0\n";
        assert_eq!(root_fs(m), "btrfs");
        assert_eq!(root_fs(""), "");
    }

    #[test]
    fn render_skips_unknowns_and_names_nothing_personal() {
        let f = Facts {
            os: "CachyOS (Arch-based)".into(),
            kernel: "7.3.6-3-cachyos".into(),
            cpu: "Intel Core i9-14900HX".into(),
            threads: 32,
            gpus: vec![("RTX 4060".into(), 8 << 30)],
            ram: 31 << 30,
            swap: 0,
            root_fs: String::new(),
            desktop: "Hyprland".into(),
            shell: "fish".into(),
            pkg: vec!["pacman".into(), "paru".into()],
        };
        let s = render(&f);
        assert!(s.contains("- OS: CachyOS (Arch-based), kernel 7.3.6-3-cachyos\n"));
        assert!(s.contains("- CPU: Intel Core i9-14900HX, 32 threads\n"));
        assert!(s.contains("- GPU: RTX 4060, 8 GB VRAM\n"));
        assert!(s.contains("- RAM: 31 GB\n"));
        assert!(!s.contains("filesystem"));
        assert!(s.contains("- Package managers: pacman, paru\n"));
        let empty = render(&Facts::default());
        assert!(!empty.contains("- ") && !empty.contains("install commands"));
    }

    #[test]
    fn real_machine_sheet_has_basics() {
        let s = spec_note();
        assert!(s.contains("- OS: "));
        assert!(s.len() < 600, "{} chars:\n{s}", s.len());
        // nothing personal goes into every prompt
        for v in ["USER", "HOSTNAME", "HOME"] {
            if let Ok(x) = std::env::var(v) {
                assert!(x.len() < 3 || !s.contains(&x), "{v} leaked");
            }
        }
        let host = std::fs::read_to_string("/etc/hostname").unwrap_or_default();
        assert!(host.trim().len() < 3 || !s.contains(host.trim()));
    }
}
