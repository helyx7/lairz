//! Copy text to the system clipboard without extra crates.
//! 1. OSC 52 escape (kitty, foot, wezterm, alacritty, ghostty, tmux with
//!    set-clipboard on) — goes through the terminal, works over SSH too.
//! 2. plus `wl-copy` (Wayland) or `xclip`/`xsel` (X11) when present,
//!    or `pbcopy` on macOS (Terminal.app has no OSC 52).
use std::io::Write;
use std::process::{Command, Stdio};

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

fn have(bin: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
        .unwrap_or(false)
}

fn pipe_to(cmd: &str, args: &[&str], text: &str) -> bool {
    let child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    } // stdin dropped here → EOF
    child.wait().map(|s| s.success()).unwrap_or(false)
}

/// Copy `text`; returns true if at least one method was used.
pub fn copy(text: &str) -> bool {
    // OSC 52 through the terminal (ignored silently by terminals without it)
    let seq = format!("\x1b]52;c;{}\x07", base64(text.as_bytes()));
    let mut out = std::io::stdout();
    let osc = out.write_all(seq.as_bytes()).and_then(|_| out.flush()).is_ok();

    let native = if std::env::var_os("WAYLAND_DISPLAY").is_some() && have("wl-copy") {
        pipe_to("wl-copy", &[], text)
    } else if std::env::var_os("DISPLAY").is_some() && have("xclip") {
        pipe_to("xclip", &["-selection", "clipboard"], text)
    } else if std::env::var_os("DISPLAY").is_some() && have("xsel") {
        pipe_to("xsel", &["--clipboard", "--input"], text)
    } else if cfg!(target_os = "macos") && have("pbcopy") {
        pipe_to("pbcopy", &[], text)
    } else {
        false
    };
    osc || native
}

#[cfg(test)]
mod tests {
    use super::base64;
    #[test]
    fn b64() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64("é".as_bytes()), "w6k=");
    }
}
