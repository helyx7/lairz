//! One MCP server over stdio: spawn it, JSON-RPC 2.0 lines in and out.
//! A reader thread owns stdout: it answers server pings, drops non-JSON lines
//! and notifications, and hands each response to the caller by its id.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use super::ServerCfg;
use crate::tools::ToolOut;

/// One line for the writer, with the flag of the request it belongs to (none for notifications).
type Frame = (Vec<u8>, Option<Arc<AtomicBool>>);

/// Startup (`initialize`) timeout in seconds.
pub const STARTUP_TIMEOUT_S: u64 = 60;
/// Protocol version this client speaks.
const PROTOCOL: &str = "2025-06-18";
/// Longest `tools/list` paging we follow before giving up.
const MAX_PAGES: usize = 100;
/// How often a waiting request checks its cancel flag and deadline.
const SLICE: Duration = Duration::from_millis(50);

/// A running MCP server. Dropping it kills the whole process group.
/// Writes go through a writer thread, so a server that stops reading stdin
/// can never block the caller: the caller waits on the response with its deadline.
pub struct Client {
    name: String,
    child: Child,
    wtx: Sender<Frame>,
    rx: Receiver<Value>,
    next_id: u64,
    timeout: Duration,
    /// set by the reader (stdout closed) or the writer (pipe broken) when it ends
    gone: Arc<AtomicBool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

impl Client {
    /// Spawn the server and run the `initialize` handshake.
    pub fn start(name: &str, cfg: &ServerCfg) -> Result<Client, String> {
        Client::start_with(name, cfg, |_| {})
    }

    /// As `start`; `on_spawn` gets the process group id right after the spawn.
    pub fn start_with(name: &str, cfg: &ServerCfg, on_spawn: impl FnOnce(u32)) -> Result<Client, String> {
        if !super::valid_name(name) {
            return Err(format!("mcp server name \"{name}\" is invalid"));
        }
        let mut child = Command::new(&cfg.command)
            .args(&cfg.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("mcp {name}: cannot start `{}`: {e}", cfg.command))?;
        on_spawn(child.id());
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            kill_group(&mut child);
            return Err(format!("mcp {name}: no stdin/stdout pipe"));
        };
        let gone = Arc::new(AtomicBool::new(false));
        let (wtx, wrx) = mpsc::channel::<Frame>();
        let g = gone.clone();
        std::thread::spawn(move || writer(stdin, wrx, g));
        let (tx, rx) = mpsc::channel();
        let pong = wtx.clone();
        let g = gone.clone();
        std::thread::spawn(move || reader(stdout, pong, tx, g));
        // from here on the Client's Drop kills the process group, even if initialize fails
        let mut client = Client { name: name.to_string(), child, wtx, rx, next_id: 1, timeout: Duration::from_secs(cfg.timeout_s.max(1)), gone };
        client.request(
            "initialize",
            json!({"protocolVersion": PROTOCOL, "capabilities": {}, "clientInfo": {"name": "lairz", "version": env!("CARGO_PKG_VERSION")}}),
            Duration::from_secs(STARTUP_TIMEOUT_S),
            None,
        )?;
        client.notify("notifications/initialized", json!({}))?;
        Ok(client)
    }

    /// False once the server has closed its output, broken its input, or exited.
    pub fn alive(&mut self) -> bool {
        !self.gone.load(Ordering::SeqCst) && matches!(self.child.try_wait(), Ok(None))
    }

    /// Process id of the server (its process group id).
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// All tools, following `nextCursor` pages.
    pub fn list_tools(&mut self) -> Result<Vec<McpTool>, String> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let params = match &cursor {
                Some(c) => json!({"cursor": c}),
                None => json!({}),
            };
            let res = self.request("tools/list", params, self.timeout, None)?;
            for t in res["tools"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                let Some(name) = t["name"].as_str() else { continue };
                out.push(McpTool {
                    name: name.to_string(),
                    description: t["description"].as_str().unwrap_or("").to_string(),
                    input_schema: t.get("inputSchema").filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({"type": "object"})),
                });
            }
            match res["nextCursor"].as_str() {
                Some(c) if !c.is_empty() => cursor = Some(c.to_string()),
                _ => return Ok(out),
            }
        }
        Err(format!("mcp {}: tools/list has more than {MAX_PAGES} pages", self.name))
    }

    /// Run one tool. `cancel` set → Err quickly. Tool-level errors give `ok = false`.
    pub fn call(&mut self, tool: &str, args: Value, cancel: &AtomicBool) -> Result<ToolOut, String> {
        let res = self.request("tools/call", json!({"name": tool, "arguments": args}), self.timeout, Some(cancel))?;
        let text = crate::tools::cap(content_text(&res["content"]).as_bytes());
        Ok(ToolOut { text, ok: !res["isError"].as_bool().unwrap_or(false) })
    }

    /// Send a request and wait for the response with its id.
    fn request(&mut self, method: &str, params: Value, timeout: Duration, cancel: Option<&AtomicBool>) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        // set when this request is given up: the writer then drops it if it has not gone out yet
        let abandoned = Arc::new(AtomicBool::new(false));
        self.queue(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}), Some(abandoned.clone()))?;
        let deadline = Instant::now() + timeout;
        loop {
            if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                abandoned.store(true, Ordering::SeqCst);
                self.cancelled(id);
                return Err(format!("mcp {}: cancelled", self.name));
            }
            let now = Instant::now();
            if now >= deadline {
                abandoned.store(true, Ordering::SeqCst);
                self.cancelled(id);
                return Err(format!("mcp {}: {method} timed out after {}s", self.name, timeout.as_secs()));
            }
            match self.rx.recv_timeout(SLICE.min(deadline - now)) {
                Ok(v) if v["id"].as_u64() == Some(id) => {
                    if let Some(e) = v.get("error") {
                        return Err(format!("mcp {}: {}", self.name, e["message"].as_str().unwrap_or("error")));
                    }
                    return match v.get("result") {
                        Some(r) if r.is_object() => Ok(r.clone()),
                        _ => Err(format!("mcp {}: malformed {method} response (no result object)", self.name)),
                    };
                }
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(format!("mcp {}: server exited during {method}", self.name)),
            }
        }
    }

    /// Best effort: tell the server to drop request `id`.
    fn cancelled(&self, id: u64) {
        let _ = self.notify("notifications/cancelled", json!({"requestId": id}));
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.queue(&json!({"jsonrpc": "2.0", "method": method, "params": params}), None)
    }

    /// Queue one message for the writer thread. Never blocks.
    fn queue(&self, v: &Value, abandoned: Option<Arc<AtomicBool>>) -> Result<(), String> {
        self.wtx.send((frame(v), abandoned)).map_err(|_| format!("mcp {}: write failed: server stdin closed", self.name))
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        kill_group(&mut self.child);
    }
}

/// SIGKILL a server's process group by its id (the group is the server's pid).
pub fn kill_pgid(pid: u32) {
    unsafe {
        libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
    }
}

/// Kill the server's process group (it is its own group: process_group(0)), then reap it.
fn kill_group(child: &mut Child) {
    kill_pgid(child.id());
    let _ = child.kill();
    let _ = child.wait();
}

/// One JSON-RPC message as a single line.
fn frame(v: &Value) -> Vec<u8> {
    let mut line = v.to_string().into_bytes();
    line.push(b'\n');
    line
}

/// Writer thread: the only thing that writes to the server's stdin. Ends when the
/// pipe breaks or every sender is gone. A request given up before its turn is dropped.
fn writer(mut stdin: ChildStdin, rx: Receiver<Frame>, gone: Arc<AtomicBool>) {
    for (line, abandoned) in rx {
        if abandoned.is_some_and(|a| a.load(Ordering::SeqCst)) {
            continue;
        }
        if stdin.write_all(&line).and_then(|_| stdin.flush()).is_err() {
            break;
        }
    }
    gone.store(true, Ordering::SeqCst);
}

/// Reader thread: runs until the server closes stdout (then the channel closes).
/// Lines are read as bytes, so invalid UTF-8 in noise cannot end the session.
fn reader(stdout: ChildStdout, pong: Sender<Frame>, tx: Sender<Value>, gone: Arc<AtomicBool>) {
    let mut stdout = BufReader::new(stdout);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match stdout.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Ok(v) = serde_json::from_str::<Value>(String::from_utf8_lossy(&buf).trim()) else { continue };
        match (v.get("method").and_then(Value::as_str), v.get("id")) {
            // a request from the server: only ping gets an answer, queued like any other write
            (Some("ping"), Some(id)) => {
                let _ = pong.send((frame(&json!({"jsonrpc": "2.0", "id": id, "result": {}})), None));
            }
            (Some(_), _) => {}
            // a response (has an id, no method)
            (None, Some(_)) => {
                if tx.send(v).is_err() {
                    break;
                }
            }
            (None, None) => {}
        }
    }
    gone.store(true, Ordering::SeqCst);
}

/// The text of a `content` array: text parts joined by newlines, other parts as `[image]` / `[<type>]`.
fn content_text(content: &Value) -> String {
    let Some(parts) = content.as_array() else { return String::new() };
    parts
        .iter()
        .map(|p| match p["type"].as_str() {
            Some("text") => p["text"].as_str().unwrap_or("").to_string(),
            Some("image") => "[image]".to_string(),
            Some(other) => format!("[{other}]"),
            None => "[unknown]".to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::use_test_root;
    use std::path::PathBuf;
    use std::sync::atomic::Ordering;
    use std::sync::Arc;
    use std::time::Instant;

    /// A fake server running `script` (see `fake.rs`).
    fn server(tag: &str, script: Value, timeout_s: u64) -> (ServerCfg, PathBuf) {
        crate::mcp::fake::server_cfg(tag, script, timeout_s)
    }

    fn tool(name: &str) -> Value {
        json!({"name": name, "description": format!("does {name}"), "inputSchema": {"type": "object", "properties": {"x": {"type": "string"}}}})
    }

    fn no_cancel() -> AtomicBool {
        AtomicBool::new(false)
    }

    #[test]
    fn initialize_then_list_tools() {
        let (cfg, _) = server("mcp-list", json!({"tools": [tool("alpha"), tool("beta")]}), 5);
        let mut c = Client::start("notes", &cfg).unwrap();
        let tools = c.list_tools().unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].name, "alpha");
        assert_eq!(tools[0].description, "does alpha");
        assert_eq!(tools[1].name, "beta");
        assert_eq!(tools[0].input_schema["properties"]["x"]["type"], "string");
    }

    #[test]
    fn missing_schema_defaults_to_object() {
        let (cfg, _) = server("mcp-schema", json!({"tools": [{"name": "bare"}]}), 5);
        let mut c = Client::start("notes", &cfg).unwrap();
        let tools = c.list_tools().unwrap();
        assert_eq!(tools[0].input_schema, json!({"type": "object"}));
        assert_eq!(tools[0].description, "");
        // an explicit null is missing too
        let (cfg, _) = server("mcp-schema-null", json!({"tools": [{"name": "nul", "inputSchema": null}]}), 5);
        let mut c = Client::start("notes", &cfg).unwrap();
        assert_eq!(c.list_tools().unwrap()[0].input_schema, json!({"type": "object"}));
    }

    #[test]
    fn list_follows_next_cursor_pages() {
        let all: Vec<Value> = (0..5).map(|i| tool(&format!("t{i}"))).collect();
        let (cfg, _) = server("mcp-page", json!({"tools": all, "page_size": 2}), 5);
        let mut c = Client::start("notes", &cfg).unwrap();
        let names: Vec<String> = c.list_tools().unwrap().into_iter().map(|t| t.name).collect();
        assert_eq!(names, vec!["t0", "t1", "t2", "t3", "t4"]);
    }

    #[test]
    fn call_ok_returns_joined_text() {
        let script = json!({"calls": {"echo": {"content": [
            {"type": "text", "text": "hello"},
            {"type": "text", "text": "world"}
        ]}}});
        let (cfg, _) = server("mcp-call-ok", script, 5);
        let mut c = Client::start("notes", &cfg).unwrap();
        let out = c.call("echo", json!({"x": "1"}), &no_cancel()).unwrap();
        assert!(out.ok);
        assert_eq!(out.text, "hello\nworld");
    }

    #[test]
    fn is_error_gives_not_ok_with_text() {
        let script = json!({"calls": {"boom": {"text": "file not found", "is_error": true}}});
        let (cfg, _) = server("mcp-iserror", script, 5);
        let mut c = Client::start("notes", &cfg).unwrap();
        let out = c.call("boom", json!({}), &no_cancel()).unwrap();
        assert!(!out.ok);
        assert_eq!(out.text, "file not found");
    }

    #[test]
    fn image_and_other_parts_become_placeholders() {
        let script = json!({"calls": {"mixed": {"content": [
            {"type": "text", "text": "a"},
            {"type": "image", "data": "AAAA", "mimeType": "image/png"},
            {"type": "resource", "resource": {"uri": "x://y"}}
        ]}}});
        let (cfg, _) = server("mcp-parts", script, 5);
        let mut c = Client::start("notes", &cfg).unwrap();
        let out = c.call("mixed", json!({}), &no_cancel()).unwrap();
        assert_eq!(out.text, "a\n[image]\n[resource]");
    }

    #[test]
    fn non_json_noise_and_stale_ids_are_skipped() {
        let script = json!({"noise": true, "tools": [tool("alpha")], "calls": {"echo": {"text": "ok"}}});
        let (cfg, _) = server("mcp-noise", script, 5);
        let mut c = Client::start("notes", &cfg).unwrap();
        assert_eq!(c.list_tools().unwrap().len(), 1);
        assert_eq!(c.call("echo", json!({}), &no_cancel()).unwrap().text, "ok");
    }

    #[test]
    fn server_ping_request_is_answered() {
        let (cfg, _) = server("mcp-ping", json!({"ping": true, "tools": [tool("alpha")]}), 5);
        let mut c = Client::start("notes", &cfg).unwrap();
        assert_eq!(c.list_tools().unwrap().len(), 1);
    }

    #[test]
    fn json_rpc_error_is_err() {
        let (cfg, _) = server("mcp-unknown", json!({"calls": {}}), 5);
        let mut c = Client::start("notes", &cfg).unwrap();
        assert!(c.call("nope", json!({}), &no_cancel()).is_err());
    }

    #[test]
    fn server_exit_mid_call_is_err_and_fast() {
        let (cfg, _) = server("mcp-exit", json!({"calls": {"die": {"text": "x"}}, "call_mode": {"die": "exit"}}), 30);
        let mut c = Client::start("notes", &cfg).unwrap();
        let t = Instant::now();
        let err = c.call("die", json!({}), &no_cancel()).unwrap_err();
        assert!(err.contains("exited"), "{err}");
        assert!(t.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn timeout_is_err() {
        let (cfg, _) = server("mcp-timeout", json!({"calls": {"hang": {"text": "x"}}, "call_mode": {"hang": "stall"}}), 1);
        let mut c = Client::start("notes", &cfg).unwrap();
        let t = Instant::now();
        let err = c.call("hang", json!({}), &no_cancel()).unwrap_err();
        assert!(err.contains("timed out"), "{err}");
        assert!(t.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn cancel_returns_quickly() {
        let (cfg, _) = server("mcp-cancel", json!({"calls": {"hang": {"text": "x"}}, "call_mode": {"hang": "stall"}}), 30);
        let mut c = Client::start("notes", &cfg).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let setter = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            flag.store(true, Ordering::SeqCst);
        });
        let t = Instant::now();
        let err = c.call("hang", json!({}), &cancel).unwrap_err();
        setter.join().unwrap();
        assert!(err.contains("cancelled"), "{err}");
        assert!(t.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn large_request_to_deaf_server_returns_at_deadline() {
        // the server never reads stdin, so the 1.5 MB request cannot be written
        let (cfg, _) = server("mcp-deaf", json!({"deaf": true, "calls": {"big": {"text": "x"}}}), 1);
        let mut c = Client::start("notes", &cfg).unwrap();
        let t = Instant::now();
        let err = c.call("big", json!({"x": "a".repeat(1_500_000)}), &no_cancel()).unwrap_err();
        assert!(err.contains("timed out"), "{err}");
        assert!(t.elapsed() < Duration::from_millis(2500), "took {:?}", t.elapsed());
    }

    #[test]
    fn server_ping_during_pending_large_write_does_not_deadlock() {
        // ping arrives, then the server stops reading: the reader must keep draining stdout
        let (cfg, _) = server("mcp-ping-deaf", json!({"ping_then_deaf": true, "calls": {"big": {"text": "x"}}}), 1);
        let mut c = Client::start("notes", &cfg).unwrap();
        let t = Instant::now();
        assert!(c.call("big", json!({"x": "a".repeat(1_500_000)}), &no_cancel()).is_err());
        assert!(t.elapsed() < Duration::from_millis(2500), "took {:?}", t.elapsed());
    }

    #[test]
    fn response_without_result_is_err() {
        let (cfg, _) = server("mcp-noresult", json!({"calls": {"bad": {"text": "x"}}, "call_mode": {"bad": "no_result"}}), 5);
        let mut c = Client::start("notes", &cfg).unwrap();
        let err = c.call("bad", json!({}), &no_cancel()).unwrap_err();
        assert!(err.contains("malformed"), "{err}");
    }

    #[test]
    fn cancelled_unsent_request_never_reaches_server() {
        // the server reads nothing for 2.5 s. `big` fills the pipe and blocks the writer;
        // `tiny` waits behind it and times out (1 s) before the writer gets to it.
        // Once the server reads again, `tiny` must be dropped, not written late.
        let log = use_test_root("mcp-abandon").join("log.txt");
        let script = json!({"stall_after_init_ms": 2500, "log": log, "calls": {"big": {"text": "x"}, "tiny": {"text": "y"}}});
        let (cfg, _) = server("mcp-abandon-srv", script, 1);
        let mut c = Client::start("notes", &cfg).unwrap();
        assert!(c.call("big", json!({"x": "a".repeat(1_500_000)}), &no_cancel()).is_err());
        assert!(c.call("tiny", json!({}), &no_cancel()).is_err());
        // wait until the server has read `big` (it reads in order, so `tiny` would follow)
        let t = Instant::now();
        while !std::fs::read_to_string(&log).unwrap_or_default().contains("tools/call big") {
            assert!(t.elapsed() < Duration::from_secs(10), "server never read big");
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(300));
        let seen = std::fs::read_to_string(&log).unwrap();
        assert!(!seen.contains("tiny"), "abandoned request was written late: {seen}");
    }

    #[test]
    fn missing_command_is_err() {
        let cfg = ServerCfg { command: "/nonexistent/lairz-mcp-binary".into(), ..ServerCfg::default() };
        let err = Client::start("notes", &cfg).err().expect("must fail");
        assert!(err.contains("cannot start"), "{err}");
    }

    #[test]
    fn dropping_client_kills_the_server() {
        let (cfg, _) = server("mcp-drop", json!({"tools": []}), 5);
        let c = Client::start("notes", &cfg).unwrap();
        let pid = c.pid() as libc::pid_t;
        drop(c);
        // reaped and gone: signal 0 fails with ESRCH
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
    }
}
