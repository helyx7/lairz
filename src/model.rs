use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    LlamaCpp,
    Transformers,
    Vllm,
}

impl Backend {
    pub fn tag(&self) -> &'static str {
        match self {
            Backend::LlamaCpp => "llama.cpp",
            Backend::Transformers => "transformers",
            Backend::Vllm => "vLLM",
        }
    }
    fn from_str(s: &str) -> Backend {
        match s.to_ascii_lowercase().as_str() {
            "transformers" | "hf" => Backend::Transformers,
            "vllm" => Backend::Vllm,
            _ => Backend::LlamaCpp,
        }
    }
    fn as_str(&self) -> &'static str {
        match self {
            Backend::LlamaCpp => "llamacpp",
            Backend::Transformers => "transformers",
            Backend::Vllm => "vllm",
        }
    }
}

#[derive(Clone)]
pub struct Model {
    pub name: String,
    pub label: String,
    pub size: String,
    pub backend: Backend,
    pub path: String,
    pub mmproj: Option<String>,
    pub port: u16,
    pub threads: u32,
    pub unit: Option<String>,
    pub note: Option<String>,
}

/// On-disk model entry (`models.toml`).
#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    name: String,
    label: String,
    #[serde(default)]
    size: String,
    #[serde(default = "def_backend")]
    backend: String,
    path: String,
    #[serde(default)]
    mmproj: Option<String>,
    #[serde(default)]
    port: u16,
    #[serde(default = "def_threads")]
    threads: u32,
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    note: Option<String>,
}
fn def_backend() -> String {
    "llamacpp".into()
}
fn def_threads() -> u32 {
    8
}

#[derive(Serialize, Deserialize)]
struct ModelFile {
    model: Vec<Entry>,
}

/// The pre-profiles models file (`<config>/models.toml`).
pub fn legacy_path() -> PathBuf {
    crate::paths::config_dir().join("models.toml")
}

/// "~/x" → "<home>/x" so model files can be written with ~.
fn expand(p: &str) -> String {
    match p.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().map(|h| h.join(rest).display().to_string()).unwrap_or_else(|| p.to_string()),
        None => p.to_string(),
    }
}

fn entry_to_model(e: Entry) -> Model {
    Model {
        backend: Backend::from_str(&e.backend),
        name: e.name,
        label: e.label,
        size: e.size,
        path: expand(&e.path),
        mmproj: e.mmproj.as_deref().map(expand),
        port: e.port,
        threads: e.threads,
        unit: e.unit,
        note: e.note,
    }
}

/// Load models from a `models.toml`. A missing file is created with the
/// built-in defaults (so it can be edited). A file that exists but does not
/// parse is NEVER overwritten: the defaults are used for this run only.
pub fn registry_at(p: &std::path::Path) -> Vec<Model> {
    match std::fs::read_to_string(p) {
        Ok(s) => match toml::from_str::<ModelFile>(&s) {
            Ok(f) => f.model.into_iter().map(entry_to_model).collect(),
            Err(_) => defaults().into_iter().map(entry_to_model).collect(),
        },
        Err(_) => {
            write_defaults(p);
            defaults().into_iter().map(entry_to_model).collect()
        }
    }
}

/// The commented example list written for new profiles / installs.
pub const EXAMPLE: &str = include_str!("../examples/models.toml");

/// Write the example models file to `p` (creating folders).
pub fn write_defaults(p: &std::path::Path) {
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(p, EXAMPLE);
}

/// Does this models file parse? (for a status message after editing)
pub fn check(p: &std::path::Path) -> Result<usize, String> {
    let s = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
    toml::from_str::<ModelFile>(&s).map(|f| f.model.len()).map_err(|e| e.message().to_string())
}

/// Models used when a models file can't be read: the example entries.
fn defaults() -> Vec<Entry> {
    toml::from_str::<ModelFile>(EXAMPLE).map(|f| f.model).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_file_parses_and_expands_home() {
        let m: Vec<Model> = defaults().into_iter().map(entry_to_model).collect();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].port, 8080);
        assert!(!m[0].path.starts_with('~'), "{}", m[0].path);
        assert!(m[0].unit.is_none());
    }
}
