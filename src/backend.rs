use crate::config::Config;
use crate::model::{Backend, Model};
use std::path::PathBuf;
use std::process::Command;

/// Resolve the real llama.cpp binary (CUDA build preferred, then fallback).
fn llama_bin() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let cands = [
        home.join("tools/llama.cpp/build/bin/llama"),
        home.join(".local/bin/llama-bin"),
    ];
    cands.into_iter().find(|p| p.exists())
}

fn ml_python() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let p = home.join("tools/ml-venv/bin/python");
    if p.exists() {
        Some(p)
    } else {
        None
    }
}

/// Build the interactive-chat command for a model. Returns an error string if
/// the backend cannot be set up.
pub fn chat_command(m: &Model, cfg: &Config) -> Result<Command, String> {
    match m.backend {
        Backend::LlamaCpp => {
            let bin = llama_bin().ok_or("llama.cpp binary not found")?;
            if !std::path::Path::new(&m.path).exists() {
                return Err(format!("model file missing: {}", m.path));
            }
            let mut c = Command::new(bin);
            c.arg("cli")
                .args(["-m", &m.path])
                .args(["-ngl", "auto", "--fit", "on", "--fit-target", "512"])
                .args(["-ctk", "q8_0", "-ctv", "q8_0"])
                .arg("--no-mmproj-offload")
                .arg("--jinja")
                .args(["-c", &cfg.ctx.to_string()])
                .args(["-t", &m.threads.to_string()])
                .args(["--temp", &cfg.temp.to_string()])
                .args(["-rea", &cfg.reasoning])
                .args(["--reasoning-effort", &cfg.effort])
                .args(["-co", &cfg.color]);
            if let Some(mm) = &m.mmproj {
                if std::path::Path::new(mm).exists() {
                    c.args(["--mmproj", mm]);
                }
            }
            Ok(c)
        }
        Backend::Transformers => {
            let py = ml_python().ok_or("ml-venv python not found (~/tools/ml-venv)")?;
            if !std::path::Path::new(&m.path).exists() {
                return Err(format!("model dir missing: {}", m.path));
            }
            let home = dirs::home_dir().ok_or("no home dir")?;
            let script = home.join("tools/zoko57/scripts/inkling_chat.py");
            if !script.exists() {
                return Err(format!("backend script missing: {}", script.display()));
            }
            let mut c = Command::new(py);
            c.arg("-I")
                .arg(script)
                .arg(&m.path)
                .args(["--temp", &cfg.temp.to_string()]);
            Ok(c)
        }
        Backend::VLLM => {
            let py = ml_python().ok_or("ml-venv python not found (~/tools/ml-venv)")?;
            if !std::path::Path::new(&m.path).exists() {
                return Err(format!("model dir missing: {}", m.path));
            }
            let home = dirs::home_dir().ok_or("no home dir")?;
            let script = home.join("tools/zoko57/scripts/inkling_chat_vllm.py");
            if !script.exists() {
                return Err(format!("backend script missing: {}", script.display()));
            }
            let mut c = Command::new(py);
            c.arg("-I")
                .arg(script)
                .arg(&m.path)
                .args(["--temp", &cfg.temp.to_string()]);
            Ok(c)
        }
    }
}
