//! Fake llama-server for tests and e2e runs. Answers `POST /v1/chat/completions`
//! from a script (one entry per request, the last one repeats) with the SSE shape
//! llama-server uses. Also `GET /health` and `GET /props`. Every request body is
//! appended as one line to `<script>.requests.jsonl`. Debug builds and tests only.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

struct State {
    entries: Vec<Value>,
    next: Mutex<usize>,
    log: PathBuf,
}

/// Start the fake server for `script` (a JSON array of answers) on 127.0.0.1 with
/// a free port. Returns the port; the server runs on background threads.
pub fn serve(script: PathBuf) -> u16 {
    let text = std::fs::read_to_string(&script).unwrap_or_else(|e| panic!("fake server: read {}: {e}", script.display()));
    let parsed: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("fake server: bad script json: {e}"));
    let mut entries = parsed.as_array().cloned().unwrap_or_else(|| panic!("fake server: script must be a JSON array"));
    if entries.is_empty() {
        entries.push(json!({"content": ""}));
    }
    let log = PathBuf::from(format!("{}.requests.jsonl", script.display()));
    std::fs::write(&log, "").unwrap_or_else(|e| panic!("fake server: reset {}: {e}", log.display()));
    let listener = TcpListener::bind("127.0.0.1:0").expect("fake server: bind");
    let port = listener.local_addr().expect("fake server: addr").port();
    let state = Arc::new(State { entries, next: Mutex::new(0), log });
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let st = Arc::clone(&state);
            thread::spawn(move || {
                let _ = handle(conn, &st);
            });
        }
    });
    port
}

fn handle(mut conn: TcpStream, st: &State) -> std::io::Result<()> {
    let mut reader = BufReader::new(conn.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    let mut len = 0usize;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 {
            break;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    match (method.as_str(), path.as_str()) {
        ("GET", "/health") => respond(&mut conn, 200, r#"{"status":"ok"}"#),
        ("GET", "/props") => respond(&mut conn, 200, r#"{"default_generation_settings":{"n_ctx":32768}}"#),
        ("POST", "/v1/chat/completions") => {
            let mut body = vec![0u8; len];
            reader.read_exact(&mut body)?;
            log_request(st, &String::from_utf8_lossy(&body));
            let entry = pick(st);
            stream(&mut conn, &entry)
        }
        _ => respond(&mut conn, 404, "not found"),
    }
}

fn respond(conn: &mut TcpStream, code: u16, body: &str) -> std::io::Result<()> {
    let (reason, ctype) = if code == 200 { ("OK", "application/json") } else { ("Not Found", "text/plain") };
    write!(
        conn,
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    conn.flush()
}

fn log_request(st: &State, body: &str) {
    let one = serde_json::from_str::<Value>(body)
        .map(|v| v.to_string())
        .unwrap_or_else(|_| body.replace(['\n', '\r'], " "));
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&st.log) {
        let _ = writeln!(f, "{one}");
    }
}

/// The entry for this request: the next one in the script, the last one repeats.
fn pick(st: &State) -> Value {
    let mut n = st.next.lock().unwrap_or_else(|e| e.into_inner());
    let i = (*n).min(st.entries.len() - 1);
    *n += 1;
    st.entries[i].clone()
}

/// Send one answer as SSE: reasoning, content, tool calls (index 0,1,… and ids
/// `call-<index>`), a final chunk with `finish_reason` and `usage`, then `[DONE]`.
fn stream(conn: &mut TcpStream, entry: &Value) -> std::io::Result<()> {
    let delay = entry["delay_ms"].as_u64().unwrap_or(0);
    if delay > 0 {
        thread::sleep(Duration::from_millis(delay));
    }
    write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n")?;
    let mut out_tokens = 0u64;
    if let Some(r) = entry["reasoning"].as_str().filter(|s| !s.is_empty()) {
        send(conn, &json!({"choices": [{"delta": {"reasoning_content": r}}]}))?;
        out_tokens += words(r);
    }
    if let Some(c) = entry["content"].as_str().filter(|s| !s.is_empty()) {
        send(conn, &json!({"choices": [{"delta": {"content": c}}]}))?;
        out_tokens += words(c);
    }
    let calls = entry["tool_calls"].as_array().cloned().unwrap_or_default();
    let split = entry["split"].as_bool().unwrap_or(false);
    for (i, call) in calls.iter().enumerate() {
        let name = call["name"].as_str().unwrap_or("").to_string();
        let args = match &call["arguments"] {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        send(
            conn,
            &json!({"choices": [{"delta": {"tool_calls": [{
                "index": i, "id": format!("call-{i}"), "type": "function",
                "function": {"name": name, "arguments": ""}
            }]}}]}),
        )?;
        for piece in pieces(&args, split) {
            send(conn, &json!({"choices": [{"delta": {"tool_calls": [{"index": i, "function": {"arguments": piece}}]}}]}))?;
        }
        out_tokens += 5;
    }
    // test switches: stop talking for `stall_ms`, or drop the connection
    // here (no finish chunk, no [DONE]) as a server that died mid-answer
    let stall = entry["stall_ms"].as_u64().unwrap_or(0);
    if stall > 0 {
        conn.flush()?;
        thread::sleep(Duration::from_millis(stall));
    }
    if entry["close_early"].as_bool().unwrap_or(false) {
        return Ok(());
    }
    let finish = if calls.is_empty() { "stop" } else { "tool_calls" };
    let completion = out_tokens.max(1);
    send(
        conn,
        &json!({
            "choices": [{"delta": {}, "finish_reason": finish}],
            "usage": {"prompt_tokens": 100, "completion_tokens": completion, "total_tokens": 100 + completion}
        }),
    )?;
    write!(conn, "data: [DONE]\n\n")?;
    conn.flush()
}

fn send(conn: &mut TcpStream, v: &Value) -> std::io::Result<()> {
    write!(conn, "data: {v}\n\n")?;
    conn.flush()
}

/// Arguments text as sent: one piece, or (split) 2–3 pieces of equal size.
fn pieces(s: &str, split: bool) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    if !split || chars.len() < 2 {
        return if chars.is_empty() { vec![] } else { vec![s.to_string()] };
    }
    let n = chars.len().min(3);
    chars.chunks(chars.len().div_ceil(n)).map(|c| c.iter().collect()).collect()
}

fn words(s: &str) -> u64 {
    s.split_whitespace().count() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(port: u16, body: &str) -> String {
        ureq::post(&format!("http://127.0.0.1:{port}/v1/chat/completions"))
            .set("Content-Type", "application/json")
            .send_string(body)
            .expect("post")
            .into_string()
            .expect("body")
    }

    /// The `data:` JSON events of an SSE body, without `[DONE]`.
    fn events(sse: &str) -> Vec<Value> {
        sse.lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .filter(|d| *d != "[DONE]")
            .map(|d| serde_json::from_str(d).expect("event json"))
            .collect()
    }

    #[test]
    fn serves_script_in_order_and_logs_requests() {
        let dir = std::env::temp_dir().join(format!("lairz-fake-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let script = dir.join("script.json");
        std::fs::write(
            &script,
            r#"[
                {"content": "hello one"},
                {"tool_calls": [{"name": "read", "arguments": "{\"path\":\"a.txt\"}"}], "split": true}
            ]"#,
        )
        .expect("write script");
        let port = serve(script.clone());

        let health = ureq::get(&format!("http://127.0.0.1:{port}/health")).call().expect("health");
        assert_eq!(health.into_string().expect("health body"), r#"{"status":"ok"}"#);

        let first = post(port, r#"{"messages":[{"role":"user","content":"hi"}]}"#);
        let ev = events(&first);
        assert!(first.contains("hello one"), "first answer: {first}");
        assert!(first.trim_end().ends_with("data: [DONE]"), "no [DONE]: {first}");
        assert_eq!(ev[0]["choices"][0]["delta"]["content"], "hello one");
        assert!(ev.last().expect("final chunk")["usage"].is_object(), "no usage chunk");

        let second = post(port, "{}");
        let ev = events(&second);
        let mut args = String::new();
        let mut pieces_seen = 0;
        for e in &ev {
            if let Some(tc) = e["choices"][0]["delta"]["tool_calls"].get(0) {
                assert_eq!(tc["index"], 0);
                if let Some(id) = tc["id"].as_str() {
                    assert_eq!(id, "call-0");
                    assert_eq!(tc["function"]["name"], "read");
                }
                if let Some(a) = tc["function"]["arguments"].as_str().filter(|a| !a.is_empty()) {
                    args.push_str(a);
                    pieces_seen += 1;
                }
            }
        }
        assert_eq!(args, r#"{"path":"a.txt"}"#);
        assert!(pieces_seen >= 2, "arguments not split: {second}");

        // the last entry repeats
        let third = post(port, "{}");
        assert!(third.contains("call-0"), "last entry should repeat: {third}");

        let log = std::fs::read_to_string(format!("{}.requests.jsonl", script.display())).expect("log");
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), 3, "one line per request: {log}");
        assert!(lines[0].contains("\"messages\""), "line 1: {}", lines[0]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
