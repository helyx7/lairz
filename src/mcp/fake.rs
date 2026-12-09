//! Fake MCP server for tests and e2e runs: `lairz fake-mcp <script.json>`.
//! Reads JSON-RPC lines on stdin and answers from a script (JSON object).
//! Debug builds and tests only. Script keys, all optional:
//!   "tools":     [ {name, description, inputSchema}, ... ]
//!   "page_size": N     tools/list pages of N with nextCursor (0 or missing = one page)
//!   "calls":     { "<tool>": {"text": "...", "is_error": bool} or {"content": [raw parts]} }
//!   "call_mode": { "<tool>": "exit" | "stall" }   exit = process ends, stall = never answers
//!   "noise":     true  print non-JSON lines, a notification and a stale response before each answer
//!   "ping":      true  send a ping request during initialize; the client must answer id 900
//!   "deaf":      true  after initialize, never read stdin again (requests back up)
//!   "ping_then_deaf": true  after initialize, send a ping request, then never read stdin
//!   "stall_after_init_ms": N  after answering initialize, sleep N ms before reading stdin again
//!   "stall_init_ms": N  sleep N ms before answering initialize (a server still starting)
//!   "log":       "<file>"  append "<method> <tool name>" for every message read from stdin
//! call_mode "no_result" answers with a response that has neither result nor error.
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Run until stdin closes.
pub fn run(script: &Path) {
    let text = std::fs::read_to_string(script).unwrap_or_else(|e| panic!("fake mcp: read {}: {e}", script.display()));
    let cfg: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("fake mcp: bad script json: {e}"));
    let noise = cfg["noise"].as_bool().unwrap_or(false);
    let log = cfg["log"].as_str().map(PathBuf::from);
    let mut lines = std::io::stdin().lock().lines();
    while let Some(Ok(line)) = lines.next() {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        if let (Some(log), Some(method)) = (&log, msg["method"].as_str()) {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            let entry = format!("{method} {name}\n");
            let _ = std::fs::OpenOptions::new().create(true).append(true).open(log).and_then(|mut f| f.write_all(entry.as_bytes()));
        }
        let (Some(method), Some(id)) = (msg["method"].as_str(), msg.get("id").cloned()) else { continue };
        match method {
            "initialize" => {
                if let Some(ms) = cfg["stall_init_ms"].as_u64() {
                    std::thread::sleep(Duration::from_millis(ms));
                }
                if cfg["ping"].as_bool().unwrap_or(false) {
                    emit(&json!({"jsonrpc": "2.0", "id": 900, "method": "ping"}), noise);
                    let pong = lines.next().and_then(|l| l.ok()).and_then(|l| serde_json::from_str::<Value>(&l).ok());
                    if pong.as_ref().map(|p| p["id"] == 900 && p["result"] == json!({})) != Some(true) {
                        return reply_err(id, -32000, "no pong", noise);
                    }
                }
                reply(id, json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "fake", "version": "0.0.0"}}), noise);
                if let Some(ms) = cfg["stall_after_init_ms"].as_u64() {
                    std::thread::sleep(Duration::from_millis(ms));
                }
                if cfg["ping_then_deaf"].as_bool().unwrap_or(false) {
                    emit(&json!({"jsonrpc": "2.0", "id": 901, "method": "ping"}), noise);
                }
                if cfg["deaf"].as_bool().unwrap_or(false) || cfg["ping_then_deaf"].as_bool().unwrap_or(false) {
                    park();
                }
            }
            "tools/list" => {
                let all = cfg["tools"].as_array().cloned().unwrap_or_default();
                let page = cfg["page_size"].as_u64().unwrap_or(0) as usize;
                let start = msg["params"]["cursor"].as_str().and_then(|c| c.parse().ok()).unwrap_or(0usize).min(all.len());
                let end = if page == 0 { all.len() } else { (start + page).min(all.len()) };
                let mut result = json!({"tools": &all[start..end]});
                if page > 0 && end < all.len() {
                    result["nextCursor"] = json!(end.to_string());
                }
                reply(id, result, noise);
            }
            "tools/call" => {
                let name = msg["params"]["name"].as_str().unwrap_or("").to_string();
                match cfg["call_mode"][name.as_str()].as_str() {
                    Some("exit") => std::process::exit(3),
                    Some("stall") => park(),
                    Some("no_result") => {
                        emit(&json!({"jsonrpc": "2.0", "id": id}), noise);
                        continue;
                    }
                    _ => {}
                }
                match cfg["calls"].get(name.as_str()) {
                    None => reply_err(id, -32602, "unknown tool", noise),
                    Some(entry) => {
                        let content = entry.get("content").cloned().unwrap_or_else(|| json!([{"type": "text", "text": entry["text"].as_str().unwrap_or("")}]));
                        reply(id, json!({"content": content, "isError": entry["is_error"].as_bool().unwrap_or(false)}), noise);
                    }
                }
            }
            "ping" => reply(id, json!({}), noise),
            _ => reply_err(id, -32601, "method not found", noise),
        }
    }
}

/// Test helper: a `ServerCfg` that runs this test binary as the fake server
/// with `script` (written to a scratch root named by `tag`).
#[cfg(test)]
pub fn server_cfg(tag: &str, script: Value, timeout_s: u64) -> (super::ServerCfg, PathBuf) {
    let root = crate::paths::use_test_root(tag);
    let path = root.join("mcp-script.json");
    std::fs::write(&path, script.to_string()).unwrap();
    // the test binary itself is the fake server (see tests::child_mode)
    let cfg = super::ServerCfg {
        command: std::env::current_exe().unwrap().to_string_lossy().into_owned(),
        args: vec![
            "--exact".into(),
            "mcp::fake::tests::child_mode".into(),
            "--nocapture".into(),
            "--test-threads=1".into(),
            format!("LAIRZ_FAKE_MCP={}", path.display()),
        ],
        timeout_s,
        ..super::ServerCfg::default()
    };
    (cfg, path)
}

/// Never return: the server is alive but stops reading and answering.
fn park() -> ! {
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

fn reply(id: Value, result: Value, noise: bool) {
    emit(&json!({"jsonrpc": "2.0", "id": id, "result": result}), noise);
}

fn reply_err(id: Value, code: i64, message: &str, noise: bool) {
    emit(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}), noise);
}

/// Write one answer; with `noise` put junk lines before it.
fn emit(v: &Value, noise: bool) {
    let mut out = std::io::stdout().lock();
    if noise {
        let _ = writeln!(out, "booting model, please wait...");
        let _ = writeln!(out, "{{not json");
        let _ = writeln!(out, r#"{{"jsonrpc":"2.0","method":"notifications/message","params":{{"level":"info"}}}}"#);
        let _ = writeln!(out, r#"{{"jsonrpc":"2.0","id":4242,"result":{{}}}}"#);
        let _ = out.write_all(b"\xff\xfe not utf-8\n");
    }
    // leading newline: ends the line the test harness may have left open ("test x ... ")
    let _ = writeln!(out, "\n{v}");
    let _ = out.flush();
}

#[cfg(test)]
mod tests {
    /// Child mode. A client test spawns this test binary with `LAIRZ_FAKE_MCP=<script>`
    /// among the args: this then runs the fake server on stdin/stdout and exits.
    /// In a normal test run the arg is absent and this does nothing.
    #[test]
    fn child_mode() {
        let script = std::env::args().find_map(|a| a.strip_prefix("LAIRZ_FAKE_MCP=").map(std::path::PathBuf::from));
        if let Some(script) = script {
            super::run(&script);
            std::process::exit(0);
        }
    }
}
