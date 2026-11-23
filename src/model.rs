use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    LlamaCpp,
    Transformers,
}

impl Backend {
    pub fn tag(&self) -> &'static str {
        match self {
            Backend::LlamaCpp => "llama.cpp",
            Backend::Transformers => "transformers",
        }
    }
    fn from_str(s: &str) -> Backend {
        match s.to_ascii_lowercase().as_str() {
            "transformers" | "hf" => Backend::Transformers,
            _ => Backend::LlamaCpp,
        }
    }
    fn as_str(&self) -> &'static str {
        match self {
            Backend::LlamaCpp => "llamacpp",
            Backend::Transformers => "transformers",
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

/// On-disk model entry (`~/.config/zoko57/models.toml`).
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

fn models_path() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("zoko57").join("models.toml")
}

fn entry_to_model(e: Entry) -> Model {
    Model {
        backend: Backend::from_str(&e.backend),
        name: e.name,
        label: e.label,
        size: e.size,
        path: e.path,
        mmproj: e.mmproj,
        port: e.port,
        threads: e.threads,
        unit: e.unit,
        note: e.note,
    }
}

/// Load models from `models.toml`; if absent, write the built-in defaults there
/// (so they can be edited) and use them.
pub fn registry() -> Vec<Model> {
    let p = models_path();
    if let Ok(s) = std::fs::read_to_string(&p) {
        if let Ok(f) = toml::from_str::<ModelFile>(&s) {
            if !f.model.is_empty() {
                return f.model.into_iter().map(entry_to_model).collect();
            }
        }
    }
    let defaults = defaults();
    // best-effort: persist a template the user can customize
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let file = ModelFile {
        model: defaults.iter().cloned().collect(),
    };
    if let Ok(s) = toml::to_string_pretty(&file) {
        let _ = std::fs::write(&p, s);
    }
    defaults.into_iter().map(entry_to_model).collect()
}

fn defaults() -> Vec<Entry> {
    let home = dirs::home_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "/home/magicfrog75".into());
    vec![
        Entry {
            name: "qwen3.6-35b-abl".into(),
            label: "Qwen3.6 35B-A3B abliterated".into(),
            size: "Q4_K".into(),
            backend: "llamacpp".into(),
            path: format!(
                "{home}/models/Huihui-Qwen3.6-35B-A3B/Huihui-Qwen3.6-35B-A3B-abliterated-ggml-model-Q4_K.gguf"
            ),
            mmproj: Some(format!(
                "{home}/models/Huihui-Qwen3.6-35B-A3B/mmproj-model-f16.gguf"
            )),
            port: 8081,
            threads: 16,
            unit: Some("llama-server-35b.service".into()),
            note: None,
        },
        Entry {
            name: "qwen3.5-4b-unc".into(),
            label: "Qwen3.5 4B uncensored".into(),
            size: "Q4_K_M".into(),
            backend: "llamacpp".into(),
            path: format!("{home}/models/Qwen3.5-4B-Uncensored-HauhauCS-Aggressive-Q4_K_M.gguf"),
            mmproj: Some(format!(
                "{home}/models/mmproj-Qwen3.5-4B-Uncensored-HauhauCS-Aggressive-BF16.gguf"
            )),
            port: 8080,
            threads: 8,
            unit: Some("llama-server.service".into()),
            note: None,
        },
        Entry {
            name: "inkling-2-mini-base".into(),
            label: "Inkling-2-Mini (base)".into(),
            size: "safetensors".into(),
            backend: "transformers".into(),
            path: format!("{home}/inkling-2-mini-base"),
            mmproj: None,
            port: 8090,
            threads: 16,
            unit: None,
            note: Some("custom arch inkling2_loop; needs vendor code, may not load".into()),
        },
    ]
}
