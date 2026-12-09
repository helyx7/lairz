//! Clean exit on SIGHUP / SIGTERM / SIGINT. The handler only sets a flag; the
//! event loop sees it on its next tick and quits the normal way (terminal
//! restore, MCP servers stopped). Ctrl-C in raw mode is a key event, not a
//! signal, so it still goes through `run`'s key handling.
//!
//! The loop waits in 50 ms slices (`wait_for_input`), so it sees the flag at
//! once. Fallback: if the loop still has not returned after the grace period
//! (stuck somewhere else), the watchdog kills the MCP server groups and exits.
use crossterm::{
    cursor::Show,
    event::{DisableBracketedPaste, DisableMouseCapture},
    execute,
    terminal::{disable_raw_mode, LeaveAlternateScreen},
};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static STOP: AtomicBool = AtomicBool::new(false);
/// Set once the event loop has returned: the watchdog then leaves cleanup alone.
static LOOP_RETURNED: AtomicBool = AtomicBool::new(false);

/// Signals that ask LairZ to quit cleanly.
const STOP_SIGNALS: [libc::c_int; 3] = [libc::SIGHUP, libc::SIGTERM, libc::SIGINT];

/// How long the loop gets to quit after a stop signal before the watchdog acts.
const GRACE: Duration = Duration::from_secs(3);

extern "C" fn on_stop(_sig: libc::c_int) {
    // Only an atomic store: the one thing that is safe inside a signal handler.
    STOP.store(true, Ordering::SeqCst);
}

/// Install the handlers. Call once, before the event loop starts.
pub fn install() {
    for sig in STOP_SIGNALS {
        unsafe {
            let mut act: libc::sigaction = std::mem::zeroed();
            act.sa_sigaction = on_stop as extern "C" fn(libc::c_int) as libc::sighandler_t;
            // SA_RESTART: ordinary reads and writes keep going without EINTR.
            act.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut act.sa_mask);
            libc::sigaction(sig, &act, std::ptr::null_mut());
        }
    }
}

/// True once a stop signal has arrived.
pub fn stop_requested() -> bool {
    STOP.load(Ordering::SeqCst)
}

/// Called right after the event loop returns. Disarms the watchdog.
pub fn loop_returned() {
    LOOP_RETURNED.store(true, Ordering::SeqCst);
}

/// Wait up to `total` for input, in slices of at most 50 ms, so a stop is seen
/// within one slice. `poll(d)` waits up to `d` for input; `stopped()` says whether to give up.
/// Returns whether input is ready (false also when stopped).
pub fn wait_for_input(
    total: Duration,
    stopped: impl Fn() -> bool,
    mut poll: impl FnMut(Duration) -> io::Result<bool>,
) -> io::Result<bool> {
    let slice_max = Duration::from_millis(50);
    let end = std::time::Instant::now() + total;
    loop {
        if stopped() {
            return Ok(false);
        }
        let left = end.saturating_duration_since(std::time::Instant::now());
        let slice = left.min(slice_max);
        if poll(slice)? {
            return Ok(true);
        }
        if left <= slice {
            return Ok(false);
        }
    }
}

/// Start the fallback thread. Call once, from `main` (not from tests: it exits the process).
pub fn spawn_watchdog() {
    std::thread::spawn(|| {
        while !stop_requested() {
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(GRACE);
        if LOOP_RETURNED.load(Ordering::SeqCst) {
            return; // the loop quit: its normal cleanup is running
        }
        // The loop did not quit in time: it is stuck, so clean up here.
        crate::mcp::kill_all_groups();
        let _ = disable_raw_mode();
        let _ = execute!(
            io::stdout(),
            Show,
            LeaveAlternateScreen,
            DisableMouseCapture,
            DisableBracketedPaste
        );
        std::process::exit(0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sigterm_sets_the_stop_flag() {
        install();
        unsafe {
            libc::raise(libc::SIGTERM);
        }
        assert!(stop_requested(), "handler did not set the flag");
    }

    #[test]
    fn wait_leaves_early_once_stopped() {
        use std::time::Instant;
        let start = Instant::now();
        // "input" never arrives; the stop flag appears after ~100 ms
        let got = wait_for_input(
            Duration::from_secs(1),
            || start.elapsed() >= Duration::from_millis(100),
            |d| {
                std::thread::sleep(d);
                Ok(false)
            },
        )
        .unwrap();
        assert!(!got);
        assert!(start.elapsed() < Duration::from_millis(400), "took {:?}", start.elapsed());
    }

    #[test]
    fn wait_runs_full_time_without_stop() {
        use std::time::Instant;
        let start = Instant::now();
        let got = wait_for_input(Duration::from_millis(120), || false, |d| {
            std::thread::sleep(d);
            Ok(false)
        })
        .unwrap();
        assert!(!got);
        assert!(start.elapsed() >= Duration::from_millis(120));
    }
}
