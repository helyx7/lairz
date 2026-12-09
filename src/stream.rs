//! Background streaming worker: POSTs a chat request to the model server and
//! sends tokens back over a channel so the TUI stays responsive.
use crate::tools::parse::ToolAcc;
use std::io::BufRead;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

pub enum Ev {
    Token(String),
    /// reasoning text (llama-server `reasoning_content`)
    Thinking(String),
    /// token counts from the final chunk (prompt, completion)
    Usage(u64, u64),
    /// speeds from llama-server `timings`: (generation, prompt) tokens/s
    Speed(f64, f64),
    /// native tool calls of this answer, sent once just before `Done`
    ToolCalls(Vec<crate::tools::ToolCall>),
    /// tool calls that could not be read (text for the model), before `Done`
    BadCall(String),
    Done,
    Err(String),
}

pub fn spawn(url: String, body: String) -> Receiver<Ev> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        // per-read timeout (no total limit): a long answer may stream for as
        // long as it needs, but a server that goes silent for 10 min fails
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(30))
            .timeout_read(Duration::from_secs(600))
            .build();
        let req = agent.post(&url).set("Content-Type", "application/json");
        match req.send_string(&body) {
            Ok(resp) => pump(std::io::BufReader::new(resp.into_reader()), &tx),
            Err(e) => {
                let _ = tx.send(Ev::Err(format!("{e}")));
            }
        }
    });
    rx
}

/// Read SSE lines until `[DONE]` / end, sending events. Tool-call deltas are
/// collected and sent as one `ToolCalls` (or `BadCall`) just before `Done`.
fn pump<R: BufRead>(reader: R, tx: &Sender<Ev>) {
    let mut acc = ToolAcc::default();
    for line in reader.lines() {
        let line = match line {
            Ok(x) => x,
            Err(e) => {
                // cut off mid-answer: an error, not a finished answer
                let _ = tx.send(Ev::Err(format!("{e}")));
                return;
            }
        };
        let Some(d) = line.strip_prefix("data: ") else { continue };
        if d.trim() == "[DONE]" {
            break;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(d) else { continue };
        if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
            let n = |k: &str| u[k].as_u64().unwrap_or(0);
            let _ = tx.send(Ev::Usage(n("prompt_tokens"), n("completion_tokens")));
        }
        if let Some(tps) = v["timings"]["predicted_per_second"].as_f64().filter(|t| *t > 0.0) {
            let pp = v["timings"]["prompt_per_second"].as_f64().unwrap_or(0.0);
            let _ = tx.send(Ev::Speed(tps, pp));
        }
        let delta = &v["choices"][0]["delta"];
        acc.push_delta(delta);
        let sent = if let Some(t) = delta["content"].as_str().filter(|t| !t.is_empty()) {
            tx.send(Ev::Token(t.to_string()))
        } else if let Some(t) = delta["reasoning_content"].as_str().filter(|t| !t.is_empty()) {
            tx.send(Ev::Thinking(t.to_string()))
        } else {
            Ok(())
        };
        if sent.is_err() {
            return; // receiver dropped (esc esc): stop reading
        }
    }
    if !acc.is_empty() {
        let _ = tx.send(match acc.finish() {
            Ok(calls) => Ev::ToolCalls(calls),
            Err(e) => Ev::BadCall(e),
        });
    }
    let _ = tx.send(Ev::Done);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn run(sse: &str) -> Vec<Ev> {
        let (tx, rx) = channel();
        pump(Cursor::new(sse.to_string()), &tx);
        drop(tx);
        rx.iter().collect()
    }

    #[test]
    fn pump_collects_tool_calls_before_done() {
        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"ls\",\"arguments\":\"{\\\"pa\"}}]}}]}\n\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"th\\\":\\\"src\\\"}\"}}]}}]}\n\
data: [DONE]\n";
        let ev = run(sse);
        assert!(matches!(&ev[0], Ev::Token(t) if t == "hi"));
        match &ev[1] {
            Ev::ToolCalls(c) => assert_eq!(c[0].args["path"], "src"),
            _ => panic!("no ToolCalls"),
        }
        assert!(matches!(ev[2], Ev::Done));
    }

    #[test]
    fn pump_bad_call_before_done() {
        let sse = "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"ls\",\"arguments\":\"%%%\"}}]}}]}\n\
data: [DONE]\n";
        let ev = run(sse);
        assert!(matches!(&ev[0], Ev::BadCall(e) if e.contains("ls")));
        assert!(matches!(ev[1], Ev::Done));
    }

    #[test]
    fn pump_plain_answer_has_no_calls() {
        let ev = run("data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\ndata: [DONE]\n");
        assert_eq!(ev.len(), 2);
        assert!(matches!(ev[1], Ev::Done));
    }
}
