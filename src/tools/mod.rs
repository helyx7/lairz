//! Tools the chat model can call (shell, files, search, web, todo, servers).
//! `schemas` describes them to the model; `run` executes one call.
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde_json::{json, Value};

#[cfg(any(test, debug_assertions))]
pub mod fake;
pub mod coerce;
pub mod exec;
pub mod fuzzy;
pub mod guard;
pub mod parse;
pub mod search;
pub mod secrets;
pub mod web;

#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub args: serde_json::Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Read,
    Edit,
    Exec,
    Server,
}

pub fn kind(name: &str) -> Option<Kind> {
    Some(match name {
        "read" | "ls" | "glob" | "grep" | "web_fetch" | "server_status" | "server_logs" | "todo" | "skill" | "ask_user" => Kind::Read,
        "write" | "edit" => Kind::Edit,
        "shell" => Kind::Exec,
        "server_restart" => Kind::Server,
        _ => return None,
    })
}

#[derive(Default, Clone)]
pub struct ToolCtx {
    pub cwd: PathBuf,
    pub shell: PathBuf,
    pub read_files: HashSet<PathBuf>,
    pub ai_written: HashSet<PathBuf>,
    pub todo: Vec<(String, bool)>,
    /// systemd unit of the model this chat runs on
    pub chat_unit: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolOut {
    pub text: String,
    pub ok: bool,
}

impl ToolOut {
    pub fn ok(text: impl Into<String>) -> ToolOut {
        ToolOut { text: text.into(), ok: true }
    }
    pub fn err(text: impl Into<String>) -> ToolOut {
        ToolOut { text: text.into(), ok: false }
    }
}

fn tool(name: &str, desc: &str, props: Value, required: &[&str]) -> Value {
    json!({"type": "function", "function": {
        "name": name, "description": desc,
        "parameters": {"type": "object", "properties": props, "required": required}
    }})
}

/// Most skills the `skill` tool lists, and the longest description of one.
const SKILL_LIST: usize = 60;
const SKILL_DESC: usize = 120;

/// The `skill` tool, listing the auto skills by folder name. Offered only
/// when there is at least one, so it is not part of `schemas`.
pub fn skill_schema(auto: &[crate::skills::Skill]) -> Value {
    let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    let mut names = Vec::new();
    let mut desc = String::from("Load a skill: instructions for one kind of task. Call it before doing that task. Skills:");
    for s in auto.iter().take(SKILL_LIST) {
        let folder = s.folder();
        let own = if s.name == folder { String::new() } else { format!(" ({})", cut(&s.name, SKILL_DESC / 2)) };
        desc.push_str(&format!("\n- {folder}{own}: {}", cut(&s.desc, SKILL_DESC)));
        names.push(folder);
    }
    tool("skill", &desc, json!({"name": {"type": "string", "enum": names, "description": "the skill to load"}}), &["name"])
}

/// OpenAI `tools` array. `plan` = read-only tools only.
pub fn schemas(shell_name: &str, plan: bool) -> Value {
    let s = |d: &str| json!({"type": "string", "description": d});
    let n = |d: &str| json!({"type": "integer", "description": d});
    let all = vec![
        tool("read", "Read a text file. Lines come back numbered. Use offset/limit for big files.",
            json!({"path": s("file path, relative to the working folder or absolute"), "offset": n("first line (1-based)"), "limit": n("max lines")}), &["path"]),
        tool("ls", "List a folder (folders end with /).", json!({"path": s("folder, default the working folder")}), &[]),
        tool("glob", "Find files by glob pattern, e.g. **/*.rs. Respects .gitignore.", json!({"pattern": s("glob pattern"), "path": s("folder to search, default the working folder")}), &["pattern"]),
        tool("grep", "Search file contents with a regex. Returns path:line:text. Respects .gitignore.",
            json!({"pattern": s("regex, (?i) for case-insensitive"), "path": s("folder or file, default the working folder"), "glob": s("only files matching this glob, e.g. *.rs")}), &["pattern"]),
        tool("web_fetch", "Fetch an http(s) URL and return its text.", json!({"url": s("http or https URL")}), &["url"]),
        tool("todo", "Replace your task list (shown to the user). Keep it short.",
            json!({"items": {"type": "array", "items": {"type": "object", "properties": {"text": s("task"), "done": {"type": "boolean"}}, "required": ["text"]}}}), &["items"]),
        tool("server_status", "Show the local model servers: name, systemd unit, running or not, port, RAM/VRAM.", json!({}), &[]),
        tool("server_logs", "Show the last log lines of a model server's systemd unit.", json!({"unit": s("systemd user unit"), "lines": n("how many lines, max 200")}), &["unit"]),
        tool("ask_user", "Ask the user a multiple-choice question and wait for the answer. They can also type their own.",
            json!({"question": s("the question"), "options": {"type": "array", "items": {"type": "string"}, "minItems": 2, "maxItems": 4, "description": "2 to 4 answers to choose from"}, "multi": {"type": "boolean", "description": "true: they may choose several"}}), &["question", "options"]),
        tool("write", "Create or overwrite a file. An existing file must be read first.", json!({"path": s("file path"), "content": s("full new content")}), &["path", "content"]),
        tool("edit", "Replace one exact piece of text in a file. `old` must occur exactly once.", json!({"path": s("file path"), "old": s("exact text to replace"), "new": s("replacement")}), &["path", "old", "new"]),
        tool("shell", &format!("Run a command in the user's shell ({shell_name}, so use {shell_name} syntax). Non-interactive: no prompts, use flags like --noconfirm only when allowed. Default timeout 120 s, max 600 s."),
            json!({"cmd": s("the command line"), "timeout": n("seconds, default 120, max 600")}), &["cmd"]),
        tool("server_restart", "Restart a model server's systemd unit (asks the user unless allowed).", json!({"unit": s("systemd user unit")}), &["unit"]),
    ];
    Value::Array(all.into_iter().filter(|t| !plan || kind(t["function"]["name"].as_str().unwrap_or("")) == Some(Kind::Read)).collect())
}

/// `shell` from config.toml, else `$SHELL`, else bash, else sh.
pub fn resolve_shell(cfg_shell: &str) -> PathBuf {
    shell_from(cfg_shell, std::env::var("SHELL").ok().as_deref())
}

fn shell_from(cfg: &str, env: Option<&str>) -> PathBuf {
    if !cfg.trim().is_empty() {
        return PathBuf::from(cfg.trim());
    }
    if let Some(e) = env.filter(|e| !e.trim().is_empty()) {
        return PathBuf::from(e);
    }
    for dir in ["/usr/bin", "/bin", "/usr/local/bin"] {
        let b = PathBuf::from(dir).join("bash");
        if b.exists() {
            return b;
        }
    }
    PathBuf::from("/bin/sh")
}

/// Output cap: 30 KB, head + tail kept.
pub const CAP: usize = 30 * 1024;

/// Lossy UTF-8; above `CAP` keep the first and last 15 KB.
pub fn cap(bytes: &[u8]) -> String {
    if bytes.len() <= CAP {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let half = CAP / 2;
    let cut = bytes.len() - 2 * half;
    // lossy decode turns each bad byte into 3-byte U+FFFD: trim each side back to `half` bytes
    let head = trim_to(String::from_utf8_lossy(&bytes[..half]).into_owned(), half, false);
    let tail = trim_to(String::from_utf8_lossy(&bytes[bytes.len() - half..]).into_owned(), half, true);
    format!("{head}\n… [{cut} bytes cut] …\n{tail}")
}

fn trim_to(s: String, max: usize, keep_end: bool) -> String {
    if s.len() <= max {
        return s;
    }
    if keep_end {
        let mut i = s.len() - max;
        while !s.is_char_boundary(i) {
            i += 1;
        }
        s[i..].to_string()
    } else {
        let mut i = max;
        while !s.is_char_boundary(i) {
            i -= 1;
        }
        s[..i].to_string()
    }
}

/// Run one call. Server tools are handled by the App (they need its state).
pub fn run(call: &ToolCall, ctx: &mut ToolCtx, cancel: &Arc<AtomicBool>) -> ToolOut {
    let a = &call.args;
    match call.name.as_str() {
        "shell" => exec::shell(a, ctx, cancel),
        "read" => exec::read(a, ctx),
        "write" => exec::write(a, ctx),
        "edit" => exec::edit(a, ctx),
        "todo" => exec::todo(a, ctx),
        "ls" => search::ls(a, ctx),
        "glob" => search::glob(a, ctx),
        "grep" => search::grep(a, ctx),
        "web_fetch" => web::fetch(a),
        n => ToolOut::err(format!("unknown tool `{n}`")),
    }
}

/// String argument, or an error naming it.
pub fn arg_str<'a>(a: &'a Value, key: &str) -> Result<&'a str, ToolOut> {
    a[key].as_str().ok_or_else(|| ToolOut::err(format!("missing string argument `{key}`")))
}

/// Path argument resolved against the working folder (`~/` expanded).
pub fn arg_path(a: &Value, key: &str, ctx: &ToolCtx) -> Result<PathBuf, ToolOut> {
    Ok(resolve_path(arg_str(a, key)?, ctx))
}

pub fn resolve_path(p: &str, ctx: &ToolCtx) -> PathBuf {
    let p = p.trim();
    let path = if p == "~" {
        dirs::home_dir().unwrap_or_default()
    } else if let Some(rest) = p.strip_prefix("~/") {
        dirs::home_dir().unwrap_or_default().join(rest)
    } else {
        PathBuf::from(p)
    };
    if path.is_absolute() { path } else { ctx.cwd.join(path) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn kinds() {
        assert_eq!(kind("read"), Some(Kind::Read));
        assert_eq!(kind("todo"), Some(Kind::Read));
        assert_eq!(kind("server_logs"), Some(Kind::Read));
        assert_eq!(kind("edit"), Some(Kind::Edit));
        assert_eq!(kind("write"), Some(Kind::Edit));
        assert_eq!(kind("shell"), Some(Kind::Exec));
        assert_eq!(kind("server_restart"), Some(Kind::Server));
        assert_eq!(kind("nope"), None);
    }

    #[test]
    fn schemas_plan_is_read_only() {
        let names = |v: serde_json::Value| -> Vec<String> {
            v.as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect()
        };
        let all = names(schemas("zsh", false));
        assert!(all.contains(&"shell".to_string()) && all.contains(&"edit".to_string()));
        let plan = names(schemas("zsh", true));
        assert!(!plan.contains(&"shell".to_string()) && !plan.contains(&"write".to_string()));
        assert!(plan.contains(&"read".to_string()) && plan.contains(&"grep".to_string()));
        let s = schemas("fish", false).to_string();
        assert!(s.contains("fish"), "shell description names the shell");
    }

    #[test]
    fn shell_choice_order() {
        assert_eq!(shell_from("/bin/fish", Some("/usr/bin/zsh")), PathBuf::from("/bin/fish"));
        assert_eq!(shell_from("", Some("/usr/bin/zsh")), PathBuf::from("/usr/bin/zsh"));
        let p = shell_from("", None);
        let n = p.file_name().unwrap().to_str().unwrap();
        assert!(n == "bash" || n == "sh", "{p:?}");
    }

    #[test]
    fn cap_big_and_invalid_utf8() {
        let mut b = vec![0xffu8; 50 * 1024 * 1024];
        b.extend_from_slice(b"tail text");
        let s = cap(&b);
        assert!(s.len() <= 31 * 1024, "{}", s.len());
        assert!(s.contains("bytes cut"));
        assert!(s.ends_with("tail text"));
        assert_eq!(cap(b"small"), "small");
    }

    #[test]
    fn unknown_tool_is_error() {
        let mut ctx = ToolCtx::default();
        let call = ToolCall { id: "1".into(), name: "nope".into(), args: json!({}) };
        let out = run(&call, &mut ctx, &Arc::new(AtomicBool::new(false)));
        assert!(!out.ok && out.text.contains("unknown tool"));
    }
}

/// Most diff lines the approval popup shows; the rest is one count line.
pub const DIFF_CAP: usize = 400;

/// Unified line diff with 3 lines of context: `(' ', line)` same, `('-', line)`
/// removed, `('+', line)` added, `('@', "")` between separate hunks. More than
/// `DIFF_CAP` lines: the first ones, then `(' ', "… N more lines")`.
pub fn diff_lines(old: &str, new: &str) -> Vec<(char, String)> {
    use similar::{ChangeTag, TextDiff};
    let diff = TextDiff::from_lines(old, new);
    let mut out: Vec<(char, String)> = Vec::new();
    for (gi, group) in diff.grouped_ops(3).iter().enumerate() {
        if gi > 0 {
            out.push(('@', String::new()));
        }
        for op in group {
            for ch in diff.iter_changes(op) {
                let c = match ch.tag() {
                    ChangeTag::Delete => '-',
                    ChangeTag::Insert => '+',
                    ChangeTag::Equal => ' ',
                };
                out.push((c, ch.value().trim_end_matches(['\n', '\r']).to_string()));
            }
        }
    }
    if out.len() > DIFF_CAP {
        let more = out.len() - DIFF_CAP;
        out.truncate(DIFF_CAP);
        out.push((' ', format!("… {more} more lines")));
    }
    out
}

#[cfg(test)]
mod diff_tests {
    use super::*;

    #[test]
    fn diff_basic() {
        let d = diff_lines("a\nold\nc\n", "a\nnew\nc\n");
        assert_eq!(
            d,
            vec![
                (' ', "a".to_string()),
                ('-', "old".to_string()),
                ('+', "new".to_string()),
                (' ', "c".to_string()),
            ]
        );
    }

    #[test]
    fn diff_cap_400() {
        let old: String = (0..300).map(|i| format!("old{i}\n")).collect();
        let new: String = (0..300).map(|i| format!("new{i}\n")).collect();
        let d = diff_lines(&old, &new);
        assert_eq!(d.len(), DIFF_CAP + 1);
        assert_eq!(d.last().unwrap(), &(' ', "… 200 more lines".to_string()));
    }

    #[test]
    fn diff_new_file_is_all_added() {
        let d = diff_lines("", "x\ny\n");
        assert_eq!(d, vec![('+', "x".to_string()), ('+', "y".to_string())]);
    }
}
