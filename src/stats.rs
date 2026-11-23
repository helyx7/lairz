use std::process::Command;

pub struct Gpu {
    pub name: String,
    pub mem_used: String,
    pub mem_total: String,
    pub util: String,
    pub temp: String,
}

pub fn gpus() -> Vec<Gpu> {
    let out = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu",
            "--format=csv,noheader,nounits",
        ])
        .output();
    let mut v = Vec::new();
    if let Ok(o) = out {
        let s = String::from_utf8_lossy(&o.stdout);
        for line in s.lines() {
            let f: Vec<&str> = line.split(',').map(|x| x.trim()).collect();
            if f.len() >= 5 {
                v.push(Gpu {
                    name: f[0].to_string(),
                    mem_used: f[1].to_string(),
                    mem_total: f[2].to_string(),
                    util: f[3].to_string(),
                    temp: f[4].to_string(),
                });
            }
        }
    }
    v
}

/// (alias, port) of running `llama ... serve` processes.
pub fn servers() -> Vec<(String, String)> {
    let out = Command::new("pgrep").args(["-af", "llama.*serve"]).output();
    let mut v = Vec::new();
    if let Ok(o) = out {
        let s = String::from_utf8_lossy(&o.stdout);
        for line in s.lines() {
            let alias = extract(line, "--alias").unwrap_or_else(|| "?".into());
            let port = extract(line, "--port").unwrap_or_else(|| "?".into());
            if line.contains("serve") {
                v.push((alias, port));
            }
        }
    }
    v
}

fn extract(line: &str, flag: &str) -> Option<String> {
    let toks: Vec<&str> = line.split_whitespace().collect();
    for i in 0..toks.len() {
        if toks[i] == flag && i + 1 < toks.len() {
            return Some(toks[i + 1].to_string());
        }
    }
    None
}

/// Human size of a file or directory path.
pub fn size_of(path: &str) -> String {
    let out = Command::new("du").args(["-sh", path]).output();
    if let Ok(o) = out {
        if o.status.success() {
            let s = String::from_utf8_lossy(&o.stdout);
            if let Some(first) = s.split_whitespace().next() {
                return first.to_string();
            }
        }
    }
    "missing".into()
}

pub fn path_exists(path: &str) -> bool {
    std::path::Path::new(path).exists()
}
