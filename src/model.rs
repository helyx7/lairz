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
    /// server context size (llama.cpp `-c`); None = the server's own value
    pub ctx: Option<u32>,
    /// server CPU threads (llama.cpp `-t`); None = the server's own value
    pub threads: Option<u32>,
    pub unit: Option<String>,
    pub note: Option<String>,
    /// the model may call the chat tools (shell, files, web…); false = plain chat
    pub tools: bool,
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
    #[serde(default)]
    ctx: Option<u32>,
    #[serde(default)]
    threads: Option<u32>,
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default = "def_true")]
    tools: bool,
}
fn def_backend() -> String {
    "llamacpp".into()
}
fn def_true() -> bool {
    true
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
        ctx: e.ctx,
        threads: e.threads,
        unit: e.unit,
        note: e.note,
        tools: e.tools,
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

/// Set `key = value` in the `[[model]]` block whose `name` is `name`, keeping
/// every other line (and comment) as it is. `None` removes the key. The file
/// is only written if the result still parses.
pub fn set_field(p: &std::path::Path, name: &str, key: &str, value: Option<u32>) -> Result<(), String> {
    let text = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
    let out = set_field_in(&text, name, key, value).ok_or_else(|| format!("model `{name}` not found in {}", p.display()))?;
    toml::from_str::<ModelFile>(&out).map_err(|e| e.message().to_string())?;
    std::fs::write(p, out).map_err(|e| e.to_string())
}

fn key_of(line: &str) -> Option<&str> {
    let l = line.trim_start();
    if l.starts_with('#') {
        return None;
    }
    l.split_once('=').map(|(k, _)| k.trim())
}

/// Text-only part of `set_field` (testable).
pub fn set_field_in(text: &str, name: &str, key: &str, value: Option<u32>) -> Option<String> {
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    // find the block: from a `[[model]]` line to the next table header
    let mut start = None;
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim() == "[[model]]" {
            let end = (i + 1..lines.len()).find(|&j| lines[j].trim_start().starts_with('[')).unwrap_or(lines.len());
            let is_it = lines[i + 1..end].iter().any(|l| {
                key_of(l) == Some("name")
                    && l.split_once('=').is_some_and(|(_, v)| {
                        let v = v.split('#').next().unwrap_or("").trim();
                        v.trim_matches('"') == name
                    })
            });
            if is_it {
                start = Some((i, end));
                break;
            }
            i = end;
        } else {
            i += 1;
        }
    }
    let (s, e) = start?;
    let existing = (s + 1..e).find(|&j| key_of(&lines[j]) == Some(key));
    match (existing, value) {
        (Some(j), Some(v)) => lines[j] = format!("{key} = {v}"),
        (Some(j), None) => {
            lines.remove(j);
        }
        (None, Some(v)) => {
            // after the block's last key line (before its trailing blanks/comments)
            let last = (s + 1..e).rev().find(|&j| key_of(&lines[j]).is_some()).unwrap_or(s);
            lines.insert(last + 1, format!("{key} = {v}"));
        }
        (None, None) => {}
    }
    let mut out = lines.join("\n");
    if text.ends_with('\n') {
        out.push('\n');
    }
    Some(out)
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

    #[test]
    fn set_field_keeps_the_rest() {
        let t = "# top comment\n[[model]]\nname = \"a\"\nport = 8080 # main\nthreads = 8\n\n[[model]]\nname = \"b\"\nport = 8081\n";
        let o = set_field_in(t, "b", "ctx", Some(65536)).unwrap();
        assert_eq!(o, "# top comment\n[[model]]\nname = \"a\"\nport = 8080 # main\nthreads = 8\n\n[[model]]\nname = \"b\"\nport = 8081\nctx = 65536\n");
        let o = set_field_in(&o, "a", "threads", Some(16)).unwrap();
        assert!(o.contains("name = \"a\"\nport = 8080 # main\nthreads = 16\n\n"));
        let o = set_field_in(&o, "b", "ctx", None).unwrap();
        assert!(!o.contains("ctx"));
        assert!(set_field_in(t, "zzz", "ctx", Some(1)).is_none());
        // a key name inside a comment is not the key
        let c = "[[model]]\nname = \"a\"\n# ctx = 4096\nport = 1\n";
        assert_eq!(set_field_in(c, "a", "ctx", Some(8192)).unwrap(), "[[model]]\nname = \"a\"\n# ctx = 4096\nport = 1\nctx = 8192\n");
    }

    #[test]
    fn models_toml_tools_default_true() {
        let f: ModelFile = toml::from_str("[[model]]\nname=\"a\"\nlabel=\"A\"\npath=\"/x\"\n\n[[model]]\nname=\"b\"\nlabel=\"B\"\npath=\"/y\"\ntools = false\n").unwrap();
        let m: Vec<Model> = f.model.into_iter().map(entry_to_model).collect();
        assert!(m[0].tools);
        assert!(!m[1].tools);
    }

    #[test]
    fn ctx_and_threads_are_optional() {
        let f: ModelFile = toml::from_str("[[model]]\nname=\"a\"\nlabel=\"A\"\npath=\"/x\"\nctx = 4096\n").unwrap();
        let m = entry_to_model(f.model.into_iter().next().unwrap());
        assert_eq!(m.ctx, Some(4096));
        assert_eq!(m.threads, None);
    }
}
