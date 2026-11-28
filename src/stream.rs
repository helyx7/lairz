//! Background streaming worker: POSTs a chat request to the model server and
//! sends tokens back over a channel so the TUI stays responsive.
use std::sync::mpsc::{channel, Receiver};
use std::io::BufRead;
use std::time::Duration;

pub enum Ev {
    Token(String),
    /// reasoning text (llama-server `reasoning_content`)
    Thinking(String),
    /// token counts from the final chunk (prompt, completion)
    Usage(u64, u64),
    /// speeds from llama-server `timings`: (generation, prompt) tokens/s
    Speed(f64, f64),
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
            Ok(resp) => {
                let reader = std::io::BufReader::new(resp.into_reader());
                for line in reader.lines() {
                    let line = match line {
                        Ok(x) => x,
                        Err(e) => {
                            // cut off mid-answer: an error, not a finished answer
                            let _ = tx.send(Ev::Err(format!("{e}")));
                            return;
                        }
                    };
                    if let Some(d) = line.strip_prefix("data: ") {
                        if d.trim() == "[DONE]" {
                            break;
                        }
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(d) {
                            if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
                                let n = |k: &str| u[k].as_u64().unwrap_or(0);
                                let _ = tx.send(Ev::Usage(n("prompt_tokens"), n("completion_tokens")));
                            }
                            if let Some(tps) = v["timings"]["predicted_per_second"].as_f64().filter(|t| *t > 0.0) {
                                let pp = v["timings"]["prompt_per_second"].as_f64().unwrap_or(0.0);
                                let _ = tx.send(Ev::Speed(tps, pp));
                            }
                            let delta = &v["choices"][0]["delta"];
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
                    }
                }
                let _ = tx.send(Ev::Done);
            }
            Err(e) => {
                let _ = tx.send(Ev::Err(format!("{e}")));
            }
        }
    });
    rx
}
