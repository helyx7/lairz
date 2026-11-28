//! Themed chat launch screen + HTTP chat loop against a model's OpenAI-compatible
//! server (llama.cpp). Replaces llama.cpp's own banner/`cli` so the whole screen
//! is in the active theme.
use crate::config::Config;
use crate::model::Model;
use std::io::{self, BufRead, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const RST: &str = "\x1b[0m";
fn fg(r: u8, g: u8, b: u8) -> String {
    format!("\x1b[38;2;{r};{g};{b}m")
}
// theme
fn red() -> String { fg(238, 44, 44) }
fn red_dim() -> String { fg(130, 24, 24) }
fn dim() -> String { fg(120, 120, 120) }
fn body() -> String { fg(214, 214, 214) }
fn white() -> String { fg(250, 250, 250) }

const RAMP: [(u8, u8, u8); 4] = [(255, 92, 92), (244, 52, 52), (222, 30, 30), (142, 14, 14)];

/// Logo top-left; model name right-aligned under it (small gap); themed info box
/// with a fine bottom line; settings.
pub fn header(m: &Model, cfg: &Config, logo: &[String]) {
    let width = logo.iter().map(|s| s.chars().count()).max().unwrap_or(40);
    let t = crate::theme::th();
    let tup = |c: ratatui::style::Color| match c {
        ratatui::style::Color::Rgb(r, g, b) => (r, g, b),
        _ => (238, 44, 44),
    };
    println!();
    for (i, row) in logo.iter().enumerate() {
        // blood theme: the original RAMP; others: the theme's ramp
        let (r, g, b) = if t == crate::theme::Theme::blood() { RAMP[i.min(RAMP.len() - 1)] } else { tup(t.ramp[i.min(4)]) };
        println!("  {}{}{}", fg(r, g, b), row, RST);
    }
    // 3D base shadow
    let shadow: String = logo
        .last()
        .map(|r| r.chars().map(|c| if c == '█' { '▀' } else { ' ' }).collect())
        .unwrap_or_default();
    let (r, g, b) = tup(t.shadow);
    println!("  {}{}{}", fg(r, g, b), shadow, RST);
    // model name, right-aligned under the logo, after a little gap
    let name = &m.label;
    let pad = width.saturating_sub(name.chars().count());
    println!();
    println!("  {}{}{}{}", " ".repeat(pad), red_dim(), name, RST);

    // info box
    let line = "─".repeat(width);
    println!();
    println!(
        "  {}model  {} {}{}{}",
        red_dim(), RST, body(), short_path(&m.path), RST
    );
    println!(
        "  {}backend{} {}{}  ·  :{}{}",
        red_dim(), RST, dim(), m.backend.tag(), m.port, RST
    );
    println!(
        "  {}set    {} {}ctx {}  threads {}  effort {}  temp {}{}",
        red_dim(), RST, dim(), m.ctx.unwrap_or(cfg.ctx), m.threads.unwrap_or(cfg.threads), cfg.effort, cfg.temp, RST
    );
    println!("  {}{}{}", red_dim(), line, RST);
    println!(
        "  {}commands{}  {}/exit{}  {}/clear{}",
        red_dim(), RST, dim(), RST, dim(), RST
    );
}

fn short_path(p: &str) -> String {
    std::path::Path::new(p)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| p.to_string())
}

/// Wait until the server's TCP port accepts connections (or time out).
fn wait_port(port: u16, secs: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    let addr = format!("127.0.0.1:{port}");
    while Instant::now() < deadline {
        if TcpStream::connect_timeout(
            &addr.parse().unwrap(),
            Duration::from_millis(500),
        )
        .is_ok()
        {
            return true;
        }
        std::thread::sleep(Duration::from_millis(400));
    }
    false
}

/// Draw the header, make sure the server is reachable, then chat.
pub fn run_http(m: &Model, cfg: &Config, logo: &[String]) -> io::Result<()> {
    header(m, cfg, logo);
    if !wait_port(m.port, 2) {
        print!("\n  {}waiting for server on :{}…{}", dim(), m.port, RST);
        let _ = io::stdout().flush();
        if !wait_port(m.port, 90) {
            println!(
                "\n  {}✗ server on :{} not reachable. start it from the menu (x).{}",
                red(), m.port, RST
            );
            return Ok(());
        }
        println!(" {}ready{}", fg(60, 200, 90), RST);
    }

    let url = format!("http://127.0.0.1:{}/v1/chat/completions", m.port);
    let mut history: Vec<serde_json::Value> = Vec::new();

    loop {
        print!("\n{}❯{} ", red(), RST);
        io::stdout().flush()?;
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            break; // EOF / Ctrl-D
        }
        let msg = line.trim();
        match msg {
            "/exit" | "/quit" => break,
            "/clear" => {
                history.clear();
                println!("  {}history cleared{}", red_dim(), RST);
                continue;
            }
            "" => continue,
            _ => {}
        }
        history.push(serde_json::json!({"role": "user", "content": msg}));
        let payload = serde_json::json!({
            "model": m.name,
            "messages": history,
            "stream": true,
            "temperature": cfg.temp,
        })
        .to_string();

        match ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_secs(30))
            .timeout_read(std::time::Duration::from_secs(600))
            .build()
            .post(&url)
            .set("Content-Type", "application/json")
            .send_string(&payload)
        {
            Ok(resp) => {
                let reader = io::BufReader::new(resp.into_reader());
                print!("{}", body());
                let _ = io::stdout().flush();
                let mut full = String::new();
                for l in reader.lines() {
                    let l = match l {
                        Ok(x) => x,
                        Err(_) => break,
                    };
                    if let Some(d) = l.strip_prefix("data: ") {
                        if d.trim() == "[DONE]" {
                            break;
                        }
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(d) {
                            if let Some(tok) = v["choices"][0]["delta"]["content"].as_str() {
                                print!("{tok}");
                                let _ = io::stdout().flush();
                                full.push_str(tok);
                            }
                        }
                    }
                }
                print!("{RST}");
                println!();
                history.push(serde_json::json!({"role": "assistant", "content": full}));
            }
            Err(e) => {
                println!("  {}request failed: {e}{RST}", red());
                history.pop();
            }
        }
    }
    Ok(())
}
