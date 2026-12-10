//! MCP (Model Context Protocol) client: the `mcp.toml` config here, and in
//! `client` one stdio server process. Nothing runs unless `mcp.toml` exists.
pub mod client;
#[cfg(any(test, debug_assertions))]
pub mod fake;

use crate::tools::ToolOut;
use client::{Client, McpTool};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, TryLockError, Weak};

/// One `[servers.<name>]` table of `mcp.toml`.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ServerCfg {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Per request. Startup (initialize) always gets `client::STARTUP_TIMEOUT_S`.
    #[serde(default = "default_timeout")]
    pub timeout_s: u64,
    /// Empty = every tool the server lists.
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    /// Never ask; allowed in plan mode.
    #[serde(default)]
    pub read_tools: Vec<String>,
    /// Ask, unless every path argument is inside `free_write`.
    #[serde(default)]
    pub write_tools: Vec<String>,
    #[serde(default)]
    pub always_ask_tools: Vec<String>,
    /// Argument names that hold a vault-relative path.
    #[serde(default)]
    pub path_args: Vec<String>,
    /// Path prefixes where `write_tools` run without asking.
    #[serde(default)]
    pub free_write: Vec<String>,
    /// Optional shared-brain entry note.
    #[serde(default)]
    pub hub: Option<String>,
}

fn yes() -> bool {
    true
}

fn default_timeout() -> u64 {
    30
}

impl Default for ServerCfg {
    fn default() -> Self {
        ServerCfg {
            command: String::new(),
            args: Vec::new(),
            enabled: true,
            timeout_s: default_timeout(),
            allowed_tools: Vec::new(),
            read_tools: Vec::new(),
            write_tools: Vec::new(),
            always_ask_tools: Vec::new(),
            path_args: Vec::new(),
            free_write: Vec::new(),
            hub: None,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpConfig {
    #[serde(default)]
    pub servers: BTreeMap<String, ServerCfg>,
}

/// `<config dir>/mcp.toml`.
pub fn config_path() -> PathBuf {
    crate::paths::config_dir().join("mcp.toml")
}

/// Server names: `[a-z0-9_-]+`, used inside tool names. No `__` and no trailing `_`,
/// so `mcp__<server>__<tool>` always splits in one place.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        && !name.contains("__")
        && !name.ends_with('_')
}

const PREFIX: &str = "mcp__";

/// The name the model sees: `mcp__<server>__<tool>`.
pub fn tool_name(server: &str, tool: &str) -> String {
    format!("{PREFIX}{server}__{tool}")
}

pub fn is_mcp(name: &str) -> bool {
    name.starts_with(PREFIX)
}

/// `(server, tool)` of a model-facing name; `None` if it is not one.
pub fn split_name(name: &str) -> Option<(&str, &str)> {
    let (server, tool) = name.strip_prefix(PREFIX)?.split_once("__")?;
    (!server.is_empty() && !tool.is_empty()).then_some((server, tool))
}

/// How a tool is treated. `Unlisted` (in no list) is a write with no path: it asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Read,
    Write,
    Always,
    Unlisted,
}

/// Safe first: always-ask beats write, write beats read.
pub fn classify(cfg: &ServerCfg, tool: &str) -> Class {
    let listed = |l: &[String]| l.iter().any(|t| t == tool);
    if listed(&cfg.always_ask_tools) {
        Class::Always
    } else if listed(&cfg.write_tools) {
        Class::Write
    } else if listed(&cfg.read_tools) {
        Class::Read
    } else {
        Class::Unlisted
    }
}

/// What the guard needs to decide one call of a ready tool.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub server: String,
    pub tool: String,
    pub class: Class,
    pub path_args: Vec<String>,
    pub free_write: Vec<String>,
}

/// Components of a vault-relative path: `/` and `.` dropped. `None` if it has a `..`.
fn components(path: &str) -> Option<Vec<&str>> {
    let mut out = Vec::new();
    for c in path.split('/') {
        match c {
            "" | "." => {}
            ".." => return None,
            c => out.push(c),
        }
    }
    Some(out)
}

/// The path with `components` joined by `/` (the raw text when it has `..`): the grant key.
pub fn normalized(path: &str) -> String {
    match components(path) {
        Some(c) => c.join("/"),
        None => path.to_string(),
    }
}

/// Is `path` inside one of the `free_write` prefixes? Whole components only:
/// `Vault/AIX/x.md` is not inside `Vault/AI`. Outside: any `..`, an absolute
/// path, a backslash, or a NUL.
pub fn inside_free_write(path: &str, free_write: &[String]) -> bool {
    if path.starts_with('/') || path.contains(['\\', '\0']) {
        return false;
    }
    let Some(p) = components(path) else { return false };
    free_write.iter().any(|prefix| match components(prefix) {
        Some(f) if !f.is_empty() => p.starts_with(&f),
        _ => false,
    })
}

/// Argument names that hold a path: the configured `path_args`, or a name that
/// suggests one. A miss here is safe: it only makes the guard ask more.
pub fn is_path_key(key: &str, configured: &[String]) -> bool {
    if configured.iter().any(|c| c == key) {
        return true;
    }
    let k = key.to_ascii_lowercase();
    // substrings: long enough that a match is a path name or a near miss (a near miss only asks)
    const PARTS: [&str; 13] = ["path", "file", "dir", "folder", "dest", "target", "from", "dst", "into", "location", "output", "save_as", "saveas"];
    // whole names only: too short to match as substrings
    const NAMES: [&str; 4] = ["to", "src", "out", "where"];
    PARTS.iter().any(|w| k.contains(w)) || NAMES.contains(&k.as_str())
}

/// Every path-like value of a call as `(argument name, value)`, at any depth: under a
/// path-like key, each string leaf (array elements and nested objects included) is a
/// path; a non-string leaf is `None` (outside). Configured names that the call lacks
/// are not listed here; the guard checks them separately.
pub fn path_values(args: &Value, configured: &[String]) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    walk(args, "", configured, false, &mut out);
    out
}

fn walk(v: &Value, name: &str, configured: &[String], in_path: bool, out: &mut Vec<(String, Option<String>)>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                walk(x, k, configured, in_path || is_path_key(k, configured), out);
            }
        }
        Value::Array(items) => {
            for x in items {
                walk(x, name, configured, in_path, out);
            }
        }
        leaf if in_path => out.push((name.to_string(), leaf.as_str().map(str::to_string))),
        _ => {}
    }
}

/// Tool names the API accepts: at most 64 of `[A-Za-z0-9_-]`.
fn api_name_ok(name: &str) -> bool {
    name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn allowed(cfg: &ServerCfg, tool: &str) -> bool {
    cfg.allowed_tools.is_empty() || cfg.allowed_tools.iter().any(|t| t == tool)
}

/// One server's line for `/mcp`.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: String,
    pub status: Status,
    /// tools the server lists (none unless ready)
    pub tools: usize,
    /// listed tools that pass `allowed_tools`
    pub allowed: usize,
}

/// Where one server stands. Tools are offered only while `Ready`.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Starting,
    Ready { tools: usize },
    Error(String),
    Disabled,
}

/// Live server groups of every Manager. Only `kill_all_groups` reads it, and
/// that is the signal watchdog's fallback (see signals.rs).
static ALL_GROUPS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Kill every live server process group, whatever Manager owns it. Used when
/// the UI loop cannot stop by itself (signals.rs).
pub fn kill_all_groups() {
    for pid in std::mem::take(&mut *lock(&ALL_GROUPS)) {
        client::kill_pgid(pid);
    }
}

/// Process groups of the server children, for killing them when LairZ ends.
#[derive(Default)]
struct Procs(Mutex<Vec<u32>>);

impl Procs {
    fn add(&self, pid: u32) {
        lock(&self.0).push(pid);
        lock(&ALL_GROUPS).push(pid);
    }

    fn remove(&self, pid: u32) {
        lock(&self.0).retain(|p| *p != pid);
        lock(&ALL_GROUPS).retain(|p| *p != pid);
    }

    /// Kill every registered group and forget them.
    fn kill_all(&self) {
        for pid in std::mem::take(&mut *lock(&self.0)) {
            client::kill_pgid(pid);
            lock(&ALL_GROUPS).retain(|p| *p != pid);
        }
    }
}

struct Entry {
    cfg: ServerCfg,
    status: Status,
    tools: Vec<McpTool>,
    client: Option<Arc<Mutex<Client>>>,
    /// process group of the running server (kept here so no status read takes the client lock)
    pid: Option<u32>,
}

#[derive(Default)]
struct State {
    servers: BTreeMap<String, Entry>,
    load_error: Option<String>,
}

/// The MCP servers of this run. Clones share one state: the background
/// starters and the tool threads hold clones. Locks are short; a server's
/// client lock is held only by the one tool call using it.
#[derive(Clone, Default)]
pub struct Manager {
    inner: Arc<Inner>,
}

/// Shared state. Dropping the last `Manager` kills every server process group.
/// Starter threads hold only a `Weak`, so they do not keep the servers alive.
#[derive(Default)]
struct Inner {
    st: Mutex<State>,
    procs: Procs,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.procs.kill_all();
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Start one server and list its tools. The process group is registered as soon
/// as it exists, so a shutdown during the start kills it; a failed start unregisters it.
fn start_one(name: &str, cfg: &ServerCfg, inner: &Weak<Inner>) -> Result<(Client, Vec<McpTool>), String> {
    let seen = std::cell::Cell::new(None);
    let r = Client::start_with(name, cfg, |pid| {
        seen.set(Some(pid));
        if let Some(i) = inner.upgrade() {
            i.procs.add(pid);
        }
    })
    .and_then(|mut c| {
        let tools = c.list_tools()?;
        Ok((c, tools))
    });
    if r.is_err() {
        if let (Some(pid), Some(i)) = (seen.get(), inner.upgrade()) {
            i.procs.remove(pid);
        }
    }
    r
}

fn finish(st: &Mutex<State>, name: &str, r: Result<(Client, Vec<McpTool>), String>) {
    let mut st = lock(st);
    let Some(e) = st.servers.get_mut(name) else { return };
    match r {
        Ok((c, tools)) => {
            e.status = Status::Ready { tools: tools.len() };
            e.tools = tools;
            e.pid = Some(c.pid());
            e.client = Some(Arc::new(Mutex::new(c)));
        }
        Err(err) => e.status = Status::Error(err),
    }
}

impl Manager {
    /// Start every enabled server, each on its own thread. Returns at once:
    /// servers show `Starting` until their thread is done.
    pub fn start_all(cfg: McpConfig) -> Manager {
        let m = Manager::default();
        let mut starts = Vec::new();
        {
            let mut st = lock(&m.inner.st);
            for (name, s) in cfg.servers {
                let status = if s.enabled { Status::Starting } else { Status::Disabled };
                if s.enabled {
                    starts.push((name.clone(), s.clone()));
                }
                st.servers.insert(name, Entry { cfg: s, status, tools: Vec::new(), client: None, pid: None });
            }
        }
        for (name, s) in starts {
            m.spawn_start(name, s);
        }
        m
    }

    /// Start one server on its own thread; it shows `Starting` until that is done.
    fn spawn_start(&self, name: String, cfg: ServerCfg) {
        let weak = Arc::downgrade(&self.inner);
        std::thread::spawn(move || {
            let r = start_one(&name, &cfg, &weak);
            if let Some(i) = weak.upgrade() {
                finish(&i.st, &name, r);
            }
        });
    }

    /// Stop one server and start it again with the settings it had at launch
    /// (a changed mcp.toml needs LairZ restarted). Refused for a disabled server
    /// or one still starting. The start runs on its own thread.
    pub fn restart(&self, name: &str) -> Result<(), String> {
        let (cfg, old) = {
            let mut st = lock(&self.inner.st);
            let e = st.servers.get_mut(name).ok_or_else(|| format!("no MCP server \"{name}\""))?;
            if !e.cfg.enabled {
                return Err(format!("\"{name}\" is disabled (enabled = false in mcp.toml)"));
            }
            if e.status == Status::Starting {
                return Err(format!("\"{name}\" is still starting"));
            }
            // never wait for a client a tool call holds: that call may run for a long time
            if let Some(c) = &e.client {
                match c.try_lock() {
                    Ok(_) => {}
                    Err(TryLockError::Poisoned(_)) => {}
                    Err(TryLockError::WouldBlock) => return Err(format!("{name} is busy (a tool call is running), try again")),
                }
            }
            e.status = Status::Starting;
            e.tools.clear();
            (e.cfg.clone(), (e.client.take(), e.pid.take()))
        };
        // outside the state lock: kill the old group, then let go of it
        if let (client, Some(pid)) = old {
            self.inner.procs.remove(pid);
            client::kill_pgid(pid);
            drop(client);
        }
        self.spawn_start(name.to_string(), cfg);
        Ok(())
    }

    /// Every configured server for `/mcp`: state, listed tools, tools passing `allowed_tools`.
    pub fn rows(&self) -> Vec<Row> {
        lock(&self.inner.st)
            .servers
            .iter()
            .map(|(name, e)| Row {
                name: name.clone(),
                status: e.status.clone(),
                tools: e.tools.len(),
                allowed: e.tools.iter().filter(|t| allowed(&e.cfg, &t.name)).count(),
            })
            .collect()
    }

    /// The shared-brain line for the system message: the first ready server (by name)
    /// with a `hub`. Its read tool is the first `read_tools` name containing "read" that
    /// is offered now; without one the line names no tool. `None` if no such server.
    pub fn brain_note(&self) -> Option<String> {
        let st = lock(&self.inner.st);
        st.servers.iter().find_map(|(server, e)| {
            let hub = e.cfg.hub.as_ref()?;
            if !matches!(e.status, Status::Ready { .. }) {
                return None;
            }
            let read = e.cfg.read_tools.iter().find(|t| {
                t.contains("read") && allowed(&e.cfg, t) && e.tools.iter().any(|x| x.name == **t)
            });
            let mut note = match read {
                Some(t) => format!(
                    "Shared second brain: the user's notes are reachable with the `{p}` tools (paths are relative to the notes folder). For non-trivial tasks, and whenever the user mentions their notes, projects, vault, Obsidian or memory, first read \"{hub}\" with {} and then only the notes it points to. Use these tools for notes (never `read`, `write`, `edit` or `shell`: the notes are not in the working directory); do not guess what the notes say. Write notes only where allowed.",
                    tool_name(server, t),
                    p = tool_name(server, "")
                ),
                None => format!(
                    "Shared second brain: for non-trivial tasks first read \"{hub}\", then only the notes it points to. Write notes only where allowed."
                ),
            };
            if let Some(dir) = e.cfg.free_write.first() {
                note.push_str(&format!(" Your own folder (write freely, new notes go there): \"{dir}\"."));
            }
            Some(note)
        })
    }

    /// The app's manager: `mcp.toml` of the config dir. A broken file is kept as `load_error`.
    pub fn from_disk() -> Manager {
        match load(&config_path()) {
            Ok(cfg) => Manager::start_all(cfg),
            Err(e) => {
                let m = Manager::default();
                lock(&m.inner.st).load_error = Some(e);
                m
            }
        }
    }

    pub fn load_error(&self) -> Option<String> {
        lock(&self.inner.st).load_error.clone()
    }

    /// Every configured server with its status, by name.
    pub fn statuses(&self) -> Vec<(String, Status)> {
        lock(&self.inner.st).servers.iter().map(|(n, e)| (n.clone(), e.status.clone())).collect()
    }

    /// Stop every server now: kills each process group, even one a tool call holds.
    pub fn shutdown(&self) {
        self.inner.procs.kill_all();
        let old = std::mem::take(&mut lock(&self.inner.st).servers);
        drop(old);
    }

    /// Process ids of the server children that are registered (tests).
    #[cfg(test)]
    pub fn pids(&self) -> Vec<u32> {
        lock(&self.inner.procs.0).clone()
    }

    /// Tool schemas for the request: every ready server's allowed tools; in plan
    /// mode only the read ones. Names that the API would refuse are left out.
    pub fn schemas(&self, plan: bool) -> Vec<Value> {
        let st = lock(&self.inner.st);
        let mut out = Vec::new();
        for (server, e) in &st.servers {
            for t in &e.tools {
                let name = tool_name(server, &t.name);
                if !allowed(&e.cfg, &t.name) || !api_name_ok(&name) {
                    continue;
                }
                if plan && classify(&e.cfg, &t.name) != Class::Read {
                    continue;
                }
                out.push(json!({"type": "function", "function": {
                    "name": name,
                    "description": format!("[{server}] {}", t.description),
                    "parameters": t.input_schema,
                }}));
            }
        }
        out
    }

    /// The guard's rule for a model-facing name. `None` if the tool is not offered now
    /// (server not ready, tool unknown or not in `allowed_tools`).
    pub fn rule(&self, name: &str) -> Option<Rule> {
        let (server, tool) = split_name(name)?;
        let st = lock(&self.inner.st);
        let e = st.servers.get(server)?;
        if !e.tools.iter().any(|t| t.name == tool) || !allowed(&e.cfg, tool) {
            return None;
        }
        Some(Rule {
            server: server.to_string(),
            tool: tool.to_string(),
            class: classify(&e.cfg, tool),
            path_args: e.cfg.path_args.clone(),
            free_write: e.cfg.free_write.clone(),
        })
    }

    /// Run one tool (on the tool thread). A server that died is marked stopped
    /// and its tools leave the next request.
    pub fn call(&self, name: &str, args: &Value, cancel: &AtomicBool) -> ToolOut {
        let Some((server, tool)) = split_name(name) else {
            return ToolOut::err(format!("bad mcp tool name `{name}`"));
        };
        let Some(client) = lock(&self.inner.st).servers.get(server).and_then(|e| e.client.clone()) else {
            return ToolOut::err(format!("mcp server `{server}` is not running"));
        };
        let mut c = lock(&client);
        match c.call(tool, args.clone(), cancel) {
            Ok(out) => out,
            Err(e) => {
                let alive = c.alive();
                drop(c);
                if !alive {
                    self.stopped(server, &client, &e);
                }
                ToolOut::err(e)
            }
        }
    }

    /// Mark a server stopped after its client died. Only the client this call used is
    /// marked: a restart may have replaced it meanwhile.
    fn stopped(&self, server: &str, client: &Arc<Mutex<Client>>, why: &str) {
        let mut st = lock(&self.inner.st);
        if let Some(e) = st.servers.get_mut(server) {
            if !e.client.as_ref().is_some_and(|c| Arc::ptr_eq(c, client)) {
                return;
            }
            if let Some(pid) = e.pid.take() {
                self.inner.procs.remove(pid);
            }
            e.status = Status::Error(format!("stopped: {why}"));
            e.tools.clear();
            e.client = None;
        }
    }
}

/// Read `mcp.toml`. A missing file is an empty config, not an error.
pub fn load(path: &Path) -> Result<McpConfig, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(McpConfig::default()),
        Err(e) => return Err(format!("mcp.toml: cannot read {}: {e}", path.display())),
    };
    let cfg: McpConfig = toml::from_str(&text).map_err(|e| format!("mcp.toml: {e}"))?;
    for (name, s) in &cfg.servers {
        if !valid_name(name) {
            return Err(format!("mcp.toml: server name \"{name}\" is invalid (use a-z, 0-9, _ and -)"));
        }
        if s.timeout_s == 0 {
            return Err(format!("mcp.toml: server \"{name}\": timeout_s must be at least 1"));
        }
    }
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::use_test_root;

    fn write(tag: &str, text: &str) -> PathBuf {
        let root = use_test_root(tag);
        let p = root.join("mcp.toml");
        std::fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn missing_file_is_empty_config() {
        let root = use_test_root("mcp-missing");
        let cfg = load(&root.join("nope.toml")).unwrap();
        assert!(cfg.servers.is_empty());
    }

    #[test]
    fn config_path_is_in_config_dir() {
        use_test_root("mcp-path");
        assert_eq!(config_path(), crate::paths::config_dir().join("mcp.toml"));
    }

    #[test]
    fn defaults_apply_to_minimal_server() {
        let p = write("mcp-defaults", "[servers.notes]\ncommand = \"npx\"\n");
        let s = &load(&p).unwrap().servers["notes"];
        assert_eq!(s.command, "npx");
        assert!(s.args.is_empty());
        assert!(s.enabled);
        assert_eq!(s.timeout_s, 30);
        assert!(s.allowed_tools.is_empty() && s.read_tools.is_empty() && s.write_tools.is_empty());
        assert!(s.always_ask_tools.is_empty() && s.path_args.is_empty() && s.free_write.is_empty());
        assert_eq!(s.hub, None);
    }

    #[test]
    fn full_example_parses() {
        let text = r#"
[servers.notes]
command = "npx"
args = ["-y", "some-mcp-server@1.2.3", "/path/to/vault"]
enabled = false
timeout_s = 12
allowed_tools = ["read_note"]
read_tools = ["read_note", "search_notes"]
write_tools = ["write_note", "patch_note"]
always_ask_tools = ["delete_note"]
path_args = ["path", "notePath"]
free_write = ["Vault/AI"]
hub = "Vault/AI/_index.md"
"#;
        let p = write("mcp-full", text);
        let s = &load(&p).unwrap().servers["notes"];
        assert_eq!(s.args.len(), 3);
        assert!(!s.enabled);
        assert_eq!(s.timeout_s, 12);
        assert_eq!(s.free_write, vec!["Vault/AI".to_string()]);
        assert_eq!(s.hub.as_deref(), Some("Vault/AI/_index.md"));
    }

    #[test]
    fn bad_server_name_is_rejected_with_its_name() {
        let p = write("mcp-badname", "[servers.\"My Notes\"]\ncommand = \"x\"\n");
        let err = load(&p).unwrap_err();
        assert!(err.contains("My Notes"), "{err}");
    }

    use serde_json::{json, Value};

    #[test]
    fn server_names_cannot_break_tool_names() {
        assert!(!valid_name("a__b"), "__ splits tool names");
        assert!(!valid_name("a_"), "trailing _ next to __ splits tool names");
        assert!(valid_name("_a"));
    }

    #[test]
    fn tool_names_round_trip() {
        assert_eq!(tool_name("notes", "write_note"), "mcp__notes__write_note");
        assert_eq!(split_name("mcp__notes__write_note"), Some(("notes", "write_note")));
        assert_eq!(split_name("mcp__notes__a__b"), Some(("notes", "a__b")), "tool names may hold __");
        assert_eq!(split_name("mcp___a__t"), Some(("_a", "t")));
        assert_eq!(split_name("mcp__notes"), None);
        assert_eq!(split_name("mcp____t"), None, "empty server");
        assert_eq!(split_name("shell"), None);
        assert!(is_mcp("mcp__x__y") && !is_mcp("read"));
    }

    /// Review Focus 3 and the free_write rule: whole path components, `..` never inside.
    #[test]
    fn free_write_path_table() {
        let free = vec!["Vault/AI".to_string()];
        let table: [(&str, bool); 17] = [
            ("Vault/AI/note.md", true),
            ("/Vault/AI/note.md", false),
            ("./Vault/AI/note.md", true),
            ("Vault//AI//x.md", true),
            ("Vault/./AI/x.md", true),
            ("Vault/AI", true),
            ("Vault/AI/../../secret.md", false),
            ("Vault/AI/x/../../../etc", false),
            ("Vault/AIX/x.md", false),
            ("Vault/x.md", false),
            ("Vault", false),
            ("secret/x.md", false),
            ("/etc/passwd", false),
            ("", false),
            ("Vault\\AI\\..\\..\\secret.md", false),
            ("Vault/AI\\x.md", false),
            ("Vault/AI/x\0.md", false),
        ];
        for (path, want) in table {
            assert_eq!(inside_free_write(path, &free), want, "{path:?}");
        }
        assert!(!inside_free_write("Vault/AI/x.md", &[]), "no free_write → nothing is inside");
        assert!(!inside_free_write("anything", &["".to_string()]), "empty prefix matches nothing");
        assert!(!inside_free_write("../AI/x.md", &["../AI".to_string()]), "a prefix with .. is ignored");
    }

    #[test]
    fn path_values_cover_configured_and_path_like_keys() {
        let args = json!({"path": "a.md", "newPath": "b.md", "paths": ["c.md", "d.md"], "body": "x", "notePath": 7});
        let mut got: Vec<(String, Option<String>)> = path_values(&args, &["path".to_string()]);
        got.sort();
        assert_eq!(got, vec![
            ("newPath".to_string(), Some("b.md".to_string())),
            ("notePath".to_string(), None),
            ("path".to_string(), Some("a.md".to_string())),
            ("paths".to_string(), Some("c.md".to_string())),
            ("paths".to_string(), Some("d.md".to_string())),
        ]);
        assert!(path_values(&json!({"body": "x"}), &[]).is_empty(), "no path keys, no values");
    }

    #[test]
    fn path_values_walk_nested_arguments() {
        let args = json!({"ops": [{"path": "secret/x.md"}, {"body": "x"}], "meta": {"target": {"deep": "Vault/AI/y.md"}}});
        let got = path_values(&args, &[]);
        assert!(got.contains(&("path".to_string(), Some("secret/x.md".to_string()))), "{got:?}");
        assert!(got.contains(&("deep".to_string(), Some("Vault/AI/y.md".to_string()))), "{got:?}");
        assert!(!got.iter().any(|(k, _)| k == "body"), "non-path keys are not paths");
        let num = path_values(&json!({"paths": [1, "a.md"]}), &[]);
        assert_eq!(num, vec![("paths".to_string(), None), ("paths".to_string(), Some("a.md".to_string()))]);
    }

    #[test]
    fn new_path_names_are_checked() {
        for key in ["dst", "into", "location", "output", "out", "save_as", "saveAs", "destination", "where", "newDestination", "outputDir"] {
            assert!(is_path_key(key, &[]), "{key} must count as a path");
        }
        assert!(!is_path_key("body", &[]) && !is_path_key("content", &[]) && !is_path_key("title", &[]));
        let v = path_values(&json!({"dst": "secret/x.md"}), &[]);
        assert_eq!(v, vec![("dst".to_string(), Some("secret/x.md".to_string()))]);
    }

    #[test]
    fn classify_order_is_safe_first() {
        let cfg = ServerCfg {
            read_tools: vec!["r".into(), "both".into()],
            write_tools: vec!["w".into(), "both".into()],
            always_ask_tools: vec!["d".into(), "w_and_d".into()],
            ..ServerCfg::default()
        };
        assert_eq!(classify(&cfg, "r"), Class::Read);
        assert_eq!(classify(&cfg, "w"), Class::Write);
        assert_eq!(classify(&cfg, "d"), Class::Always);
        assert_eq!(classify(&cfg, "both"), Class::Write, "listed as write and read: write wins");
        assert_eq!(classify(&cfg, "w_and_d"), Class::Always);
        assert_eq!(classify(&cfg, "other"), Class::Unlisted);
    }

    #[test]
    fn disabled_and_failed_servers_have_their_status() {
        let mut cfg = McpConfig::default();
        cfg.servers.insert("off".into(), ServerCfg { command: "x".into(), enabled: false, ..ServerCfg::default() });
        cfg.servers.insert("broken".into(), ServerCfg { command: "/nonexistent/lairz-mcp".into(), ..ServerCfg::default() });
        let m = Manager::start_all(cfg);
        let st = |m: &Manager, n: &str| m.statuses().into_iter().find(|(x, _)| x == n).unwrap().1;
        assert_eq!(st(&m, "off"), Status::Disabled);
        wait_settled(&m, "broken");
        assert!(matches!(st(&m, "broken"), Status::Error(e) if e.contains("cannot start")), "{:?}", st(&m, "broken"));
        assert!(m.schemas(false).is_empty(), "no tools from failed servers");
    }

    fn wait_settled(m: &Manager, name: &str) {
        let t = std::time::Instant::now();
        loop {
            let st = m.statuses().into_iter().find(|(n, _)| n == name).map(|(_, s)| s);
            if !matches!(st, Some(Status::Starting) | None) {
                return;
            }
            assert!(t.elapsed() < std::time::Duration::from_secs(20), "server {name} never settled");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    fn tool(name: &str) -> Value {
        json!({"name": name, "description": format!("does {name}"), "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}}})
    }

    #[test]
    fn schemas_are_named_prefixed_and_filtered_by_plan_and_allowed() {
        let (mut cfg, _) = crate::mcp::fake::server_cfg("mcp-schema-names", json!({"tools": [tool("search"), tool("write_note"), tool("delete")]}), 5);
        cfg.read_tools = vec!["search".into()];
        cfg.write_tools = vec!["write_note".into()];
        cfg.always_ask_tools = vec!["delete".into()];
        let mut mc = McpConfig::default();
        mc.servers.insert("notes".into(), cfg);
        let m = Manager::start_all(mc);
        wait_settled(&m, "notes");
        let names = |v: Vec<Value>| -> Vec<String> { v.iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect() };
        assert_eq!(names(m.schemas(false)), vec!["mcp__notes__search", "mcp__notes__write_note", "mcp__notes__delete"]);
        assert_eq!(names(m.schemas(true)), vec!["mcp__notes__search"], "plan mode: read tools only");
        let one = &m.schemas(false)[0];
        assert_eq!(one["type"], "function");
        assert_eq!(one["function"]["description"], "[notes] does search");
        assert_eq!(one["function"]["parameters"]["properties"]["path"]["type"], "string", "server's inputSchema");
    }

    #[test]
    fn allowed_tools_filters_a_huge_list() {
        let all: Vec<Value> = (0..120).map(|i| tool(&format!("t{i}"))).collect();
        let (mut cfg, _) = crate::mcp::fake::server_cfg("mcp-huge", json!({"tools": all}), 5);
        cfg.allowed_tools = vec!["t7".into(), "t99".into(), "nope".into()];
        let mut mc = McpConfig::default();
        mc.servers.insert("notes".into(), cfg);
        let m = Manager::start_all(mc);
        wait_settled(&m, "notes");
        let names: Vec<String> = m.schemas(false).iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, vec!["mcp__notes__t7", "mcp__notes__t99"]);
        assert!(m.rule("mcp__notes__t8").is_none(), "not allowed: no rule, so the guard refuses it");
        assert!(m.rule("mcp__notes__t7").is_some());
    }

    #[test]
    fn starting_server_is_killed_by_shutdown() {
        // the server stalls inside initialize; shutdown must still kill its process group
        let (cfg, _) = crate::mcp::fake::server_cfg("mcp-kill-start", json!({"stall_init_ms": 60000, "tools": []}), 5);
        let mut mc = McpConfig::default();
        mc.servers.insert("notes".into(), cfg);
        let m = Manager::start_all(mc);
        let t = std::time::Instant::now();
        while m.pids().is_empty() {
            assert!(t.elapsed() < std::time::Duration::from_secs(10), "no child spawned");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let pid = m.pids()[0] as libc::pid_t;
        m.shutdown();
        let t = std::time::Instant::now();
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(t.elapsed() < std::time::Duration::from_secs(2), "child {pid} still alive 2 s after shutdown");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn dropping_the_last_manager_kills_servers() {
        let (cfg, _) = crate::mcp::fake::server_cfg("mcp-kill-drop", json!({"stall_init_ms": 60000, "tools": []}), 5);
        let mut mc = McpConfig::default();
        mc.servers.insert("notes".into(), cfg);
        let m = Manager::start_all(mc);
        let t = std::time::Instant::now();
        while m.pids().is_empty() {
            assert!(t.elapsed() < std::time::Duration::from_secs(10));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let pid = m.pids()[0] as libc::pid_t;
        let m2 = m.clone();
        drop(m);
        assert_eq!(unsafe { libc::kill(pid, 0) }, 0, "a clone still holds the servers");
        drop(m2);
        let t = std::time::Instant::now();
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(t.elapsed() < std::time::Duration::from_secs(2), "child {pid} alive after drop");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn no_servers_no_schemas() {
        assert!(Manager::default().schemas(false).is_empty());
        assert!(Manager::default().rule("mcp__a__b").is_none());
    }

    #[test]
    fn tool_name_must_fit_the_api_pattern() {
        let (cfg, _) = crate::mcp::fake::server_cfg("mcp-badtool", json!({"tools": [tool("has.dot"), tool("ok")]}), 5);
        let mut mc = McpConfig::default();
        mc.servers.insert("notes".into(), cfg);
        let m = Manager::start_all(mc);
        wait_settled(&m, "notes");
        let names: Vec<String> = m.schemas(false).iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, vec!["mcp__notes__ok"]);
    }

    #[test]
    fn valid_names() {
        assert!(valid_name("notes"));
        assert!(valid_name("ok-name_1"));
        assert!(!valid_name("Notes"));
        assert!(!valid_name("a.b"));
        assert!(!valid_name(""));
    }

    #[test]
    fn zero_timeout_is_rejected() {
        let p = write("mcp-zero", "[servers.notes]\ncommand = \"x\"\ntimeout_s = 0\n");
        assert!(load(&p).unwrap_err().contains("notes"));
    }

    #[test]
    fn missing_command_and_unknown_key_are_errors() {
        let p = write("mcp-nocmd", "[servers.notes]\nargs = []\n");
        assert!(load(&p).is_err());
        let p = write("mcp-typo", "[servers.notes]\ncommand = \"x\"\ntimout_s = 5\n");
        assert!(load(&p).is_err());
    }

    #[test]
    fn broken_toml_is_an_error() {
        let p = write("mcp-broken", "[servers.notes\n");
        assert!(load(&p).is_err());
    }

    #[test]
    fn rows_count_listed_and_allowed_tools() {
        let (mut cfg, _) = fake::server_cfg("mcp-rows", json!({"tools": [tool("search"), tool("write_note"), tool("delete")]}), 5);
        cfg.allowed_tools = vec!["search".into(), "write_note".into()];
        let mut mc = McpConfig::default();
        mc.servers.insert("notes".into(), cfg);
        mc.servers.insert("off".into(), ServerCfg { command: "x".into(), enabled: false, ..ServerCfg::default() });
        let m = Manager::start_all(mc);
        wait_settled(&m, "notes");
        let rows = m.rows();
        let notes = rows.iter().find(|r| r.name == "notes").unwrap();
        assert_eq!((notes.status.clone(), notes.tools, notes.allowed), (Status::Ready { tools: 3 }, 3, 2));
        let off = rows.iter().find(|r| r.name == "off").unwrap();
        assert_eq!((off.status.clone(), off.tools, off.allowed), (Status::Disabled, 0, 0));
    }

    #[test]
    fn restart_kills_the_old_process_and_starts_a_new_one() {
        let (cfg, _) = fake::server_cfg("mcp-restart", json!({"tools": [tool("search")]}), 5);
        let mut mc = McpConfig::default();
        mc.servers.insert("notes".into(), cfg);
        let m = Manager::start_all(mc);
        wait_settled(&m, "notes");
        let old = m.pids()[0];
        m.restart("notes").unwrap();
        let t = std::time::Instant::now();
        while unsafe { libc::kill(old as libc::pid_t, 0) } == 0 {
            assert!(t.elapsed() < std::time::Duration::from_secs(2), "old child {old} still alive");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        wait_settled(&m, "notes");
        assert_eq!(m.statuses()[0].1, Status::Ready { tools: 1 });
        assert_eq!(m.schemas(false).len(), 1, "tools back after restart");
        assert!(m.pids().iter().any(|p| *p != old), "a new process was started");
    }

    #[test]
    fn restart_refuses_unknown_and_disabled_servers() {
        let mut mc = McpConfig::default();
        mc.servers.insert("off".into(), ServerCfg { command: "x".into(), enabled: false, ..ServerCfg::default() });
        let m = Manager::start_all(mc);
        assert!(m.restart("nope").is_err());
        assert!(m.restart("off").is_err());
    }

    #[test]
    fn brain_note_needs_a_hub_on_a_ready_server() {
        let (mut cfg, _) = fake::server_cfg("mcp-brain", json!({"tools": [tool("read_note"), tool("write_note")]}), 5);
        cfg.hub = Some("Agents/_index.md".into());
        cfg.read_tools = vec!["read_note".into()];
        let mut mc = McpConfig::default();
        mc.servers.insert("notes".into(), cfg.clone());
        let m = Manager::start_all(mc);
        wait_settled(&m, "notes");
        assert_eq!(
            m.brain_note().as_deref(),
            Some("Shared second brain: the user's notes are reachable with the `mcp__notes__` tools (paths are relative to the notes folder). For non-trivial tasks, and whenever the user mentions their notes, projects, vault, Obsidian or memory, first read \"Agents/_index.md\" with mcp__notes__read_note and then only the notes it points to. Use these tools for notes (never `read`, `write`, `edit` or `shell`: the notes are not in the working directory); do not guess what the notes say. Write notes only where allowed.")
        );
        // a free-write folder is named
        let mut fw = cfg.clone();
        fw.free_write = vec!["Agents".into()];
        let mut mc = McpConfig::default();
        mc.servers.insert("notes".into(), fw);
        let m = Manager::start_all(mc);
        wait_settled(&m, "notes");
        assert!(m.brain_note().unwrap().ends_with(" Your own folder (write freely, new notes go there): \"Agents\"."));

        // no read tool listed: the sentence names no tool
        cfg.read_tools.clear();
        let mut mc = McpConfig::default();
        mc.servers.insert("notes".into(), cfg.clone());
        let m = Manager::start_all(mc);
        wait_settled(&m, "notes");
        let note = m.brain_note().unwrap();
        assert!(note.starts_with("Shared second brain: for non-trivial tasks first read \"Agents/_index.md\", then only"), "{note}");
        assert!(!note.contains("mcp__"), "{note}");

        // no hub: nothing
        cfg.hub = None;
        let mut mc = McpConfig::default();
        mc.servers.insert("notes".into(), cfg.clone());
        assert!(Manager::start_all(mc).brain_note().is_none());

        // hub but the server does not start: nothing
        cfg.hub = Some("x.md".into());
        cfg.command = "/nonexistent/lairz-mcp".into();
        let mut mc = McpConfig::default();
        mc.servers.insert("notes".into(), cfg);
        let m = Manager::start_all(mc);
        wait_settled(&m, "notes");
        assert!(m.brain_note().is_none());
        assert!(Manager::default().brain_note().is_none());
    }

    #[test]
    fn restart_is_refused_while_a_tool_call_holds_the_client() {
        let (cfg, _) = fake::server_cfg("mcp-restart-busy", json!({"tools": [tool("search")]}), 5);
        let mut mc = McpConfig::default();
        mc.servers.insert("notes".into(), cfg);
        let m = Manager::start_all(mc);
        wait_settled(&m, "notes");
        let client = lock(&m.inner.st).servers["notes"].client.clone().unwrap();
        let in_flight = lock(&client); // a tool call is using the server
        let t = std::time::Instant::now();
        assert_eq!(m.restart("notes"), Err("notes is busy (a tool call is running), try again".to_string()));
        assert!(t.elapsed() < std::time::Duration::from_millis(200), "restart waited for the call");
        let t = std::time::Instant::now();
        let _ = (m.rows(), m.statuses(), m.schemas(false), m.brain_note(), m.rule("mcp__notes__search"));
        assert!(t.elapsed() < std::time::Duration::from_millis(200), "status reads waited for the call");
        drop(in_flight);
        m.restart("notes").unwrap();
        wait_settled(&m, "notes");
        assert_eq!(m.statuses()[0].1, Status::Ready { tools: 1 });
    }
}
