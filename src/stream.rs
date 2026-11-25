//! Background streaming worker: POSTs a chat request to the model server and
//! sends tokens back over a channel so the TUI stays responsive.
use std::sync::mpsc::{channel, Receiver};
use std::io::BufRead;
use std::time::Duration;

pub enum Ev {
    Token(String),
    /// a reasoning token arrived (content not forwarded, just "thinking")
    Thinking,
    Done,
    Err(String),
}

pub fn spawn(url: String, body: String) -> Receiver<Ev> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let req = ureq::post(&url)
            .set("Content-Type", "application/json")
            .timeout(Duration::from_secs(600));
        match req.send_string(&body) {
            Ok(resp) => {
                let reader = std::io::BufReader::new(resp.into_reader());
                for line in reader.lines() {
                    let line = match line {
                        Ok(x) => x,
                        Err(_) => break,
                    };
                    if let Some(d) = line.strip_prefix("data: ") {
                        if d.trim() == "[DONE]" {
                            break;
                        }
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(d) {
                            let delta = &v["choices"][0]["delta"];
                            if let Some(t) = delta["content"].as_str() {
                                if !t.is_empty() && tx.send(Ev::Token(t.to_string())).is_err() {
                                    return;
                                }
                            } else if delta["reasoning_content"].as_str().is_some_and(|t| !t.is_empty())
                                && tx.send(Ev::Thinking).is_err()
                            {
                                return; // receiver dropped (esc): stop reading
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
