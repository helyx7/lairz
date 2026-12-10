//! Runners for shell, read, write, edit and todo.
use super::{arg_path, arg_str, cap, ToolCtx, ToolOut, CAP};
use serde_json::Value;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Default and max shell timeout, seconds.
pub const TIMEOUT: u64 = 120;
pub const TIMEOUT_MAX: u64 = 600;

pub fn shell(a: &Value, ctx: &mut ToolCtx, cancel: &Arc<AtomicBool>) -> ToolOut {
    let cmd = match arg_str(a, "cmd") {
        Ok(c) => c,
        Err(e) => return e,
    };
    let secs = a["timeout"].as_u64().unwrap_or(TIMEOUT).clamp(1, TIMEOUT_MAX);
    let mut child = match Command::new(&ctx.shell)
        .arg("-c")
        .arg(cmd)
        .current_dir(&ctx.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return ToolOut::err(format!("could not start {}: {e}", ctx.shell.display())),
    };
    // read both pipes on threads so a chatty command never blocks on a full pipe
    let out = reader(child.stdout.take());
    let err = reader(child.stderr.take());
    let start = Instant::now();
    let pgid = child.id() as i32;
    let ended = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Ok(st),
            Ok(None) => {}
            Err(e) => break Err(format!("wait failed: {e}")),
        }
        if cancel.load(Ordering::SeqCst) {
            break Err("stopped by user".to_string());
        }
        if start.elapsed() >= Duration::from_secs(secs) {
            break Err(format!("timed out after {secs} s"));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if ended.is_err() {
        // whole group: the shell and everything it started
        unsafe { libc::killpg(pgid, libc::SIGKILL) };
        let _ = child.wait();
    }
    let mut text = out.join().unwrap_or_default();
    let e = err.join().unwrap_or_default();
    if !e.is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&e);
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    match ended {
        Ok(st) => {
            let code = st.code().unwrap_or(-1);
            text.push_str(&format!("exit code {code}"));
            ToolOut { text, ok: code == 0 }
        }
        Err(why) => {
            text.push_str(&why);
            ToolOut::err(text)
        }
    }
}

/// Drain a pipe on a thread, keeping at most the first and last `CAP / 2`
/// bytes in memory (a runaway `yes` must not eat the RAM).
fn reader<R: Read + Send + 'static>(r: Option<R>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let half = CAP / 2;
        let (mut head, mut tail, mut total) = (Vec::new(), Vec::new(), 0usize);
        if let Some(mut r) = r {
            let mut chunk = [0u8; 64 * 1024];
            loop {
                match r.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        total += n;
                        let mut c = &chunk[..n];
                        if head.len() < half {
                            let take = (half - head.len()).min(c.len());
                            head.extend_from_slice(&c[..take]);
                            c = &c[take..];
                        }
                        tail.extend_from_slice(c);
                        if tail.len() > 4 * half {
                            tail.drain(..tail.len() - half);
                        }
                    }
                }
            }
        }
        if total <= CAP {
            head.extend_from_slice(&tail);
            return cap(&head);
        }
        let keep = tail.len().min(half);
        let cut = total - head.len() - keep;
        format!(
            "{}\n… [{cut} bytes cut] …\n{}",
            String::from_utf8_lossy(&head),
            String::from_utf8_lossy(&tail[tail.len() - keep..])
        )
    })
}

pub fn read(a: &Value, ctx: &mut ToolCtx) -> ToolOut {
    let path = match arg_path(a, "path", ctx) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => return ToolOut::err(format!("{}: {e}", path.display())),
    };
    let text = String::from_utf8_lossy(&bytes);
    let offset = a["offset"].as_u64().unwrap_or(1).max(1) as usize;
    let limit = a["limit"].as_u64().map(|l| l as usize).unwrap_or(usize::MAX);
    let mut out = String::new();
    for (i, line) in text.lines().enumerate().skip(offset - 1).take(limit) {
        out.push_str(&format!("{}\t{line}\n", i + 1));
        if out.len() > CAP {
            out.push_str("… [cut: use offset/limit]\n");
            break;
        }
    }
    ctx.read_files.insert(path);
    ToolOut::ok(out)
}

pub fn write(a: &Value, ctx: &mut ToolCtx) -> ToolOut {
    let path = match arg_path(a, "path", ctx) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let content = match arg_str(a, "content") {
        Ok(c) => c,
        Err(e) => return e,
    };
    if path.exists() && !ctx.read_files.contains(&path) {
        return ToolOut::err(format!("{} exists: read it first", path.display()));
    }
    if let Some(dir) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(dir) {
            return ToolOut::err(format!("{}: {e}", dir.display()));
        }
    }
    match crate::paths::write_atomic(&path, content.as_bytes()) {
        Ok(()) => {
            ctx.read_files.insert(path.clone());
            ctx.ai_written.insert(path.clone());
            ToolOut::ok(format!("wrote {} ({} bytes)", path.display(), content.len()))
        }
        Err(e) => ToolOut::err(format!("{}: {e}", path.display())),
    }
}

pub fn edit(a: &Value, ctx: &mut ToolCtx) -> ToolOut {
    let path = match arg_path(a, "path", ctx) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let (old, new) = match (arg_str(a, "old"), arg_str(a, "new")) {
        (Ok(o), Ok(n)) => (o, n),
        (Err(e), _) | (_, Err(e)) => return e,
    };
    if old.is_empty() {
        return ToolOut::err("`old` is empty");
    }
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => return ToolOut::err(format!("{}: {e}", path.display())),
    };
    // exact first; else a forgiving match that must still find ONE place
    let found = match super::fuzzy::find(&text, old) {
        Ok(f) => f,
        Err(e) => return ToolOut::err(format!("{e} in {}", path.display())),
    };
    match crate::paths::write_atomic(&path, super::fuzzy::apply(&text, &found, new).as_bytes()) {
        Ok(()) => {
            ctx.read_files.insert(path.clone());
            ctx.ai_written.insert(path.clone());
            let how = if found.how == "exact" { String::new() } else { format!(" (matched ignoring {})", found.how) };
            ToolOut::ok(format!("edited {}{how}", path.display()))
        }
        Err(e) => ToolOut::err(format!("{}: {e}", path.display())),
    }
}

pub fn todo(a: &Value, ctx: &mut ToolCtx) -> ToolOut {
    let Some(items) = a["items"].as_array() else {
        return ToolOut::err("missing array argument `items`");
    };
    ctx.todo = items
        .iter()
        .filter_map(|i| Some((i["text"].as_str()?.to_string(), i["done"].as_bool().unwrap_or(false))))
        .collect();
    ToolOut::ok(todo_text(&ctx.todo))
}

pub fn todo_text(items: &[(String, bool)]) -> String {
    items.iter().map(|(t, d)| format!("[{}] {t}\n", if *d { "x" } else { " " })).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    pub(crate) fn ctx(tag: &str) -> ToolCtx {
        let dir = crate::paths::use_test_root(tag);
        ToolCtx { cwd: dir, shell: PathBuf::from("/bin/sh"), ..Default::default() }
    }
    fn no() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    #[test]
    fn shell_runs_in_cwd() {
        let mut c = ctx("sh-cwd");
        let out = shell(&json!({"cmd": "echo $PWD"}), &mut c, &no());
        assert!(out.ok, "{}", out.text);
        // macOS: /var is a symlink to /private/var, the shell reports the real path
        let real = c.cwd.canonicalize().unwrap();
        assert_eq!(out.text.lines().next().unwrap(), real.to_str().unwrap());
        assert!(out.text.contains("exit code 0"));
    }

    #[test]
    fn shell_cwd_through_symlink_runs_in_real_dir() {
        let root = crate::paths::use_test_root("sh-symlink");
        let real = root.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = root.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut c = ToolCtx { cwd: link, shell: PathBuf::from("/bin/sh"), ..Default::default() };
        let out = shell(&json!({"cmd": "pwd -P"}), &mut c, &no());
        assert!(out.ok, "{}", out.text);
        assert_eq!(out.text.lines().next().unwrap(), real.canonicalize().unwrap().to_str().unwrap());
    }

    #[test]
    fn shell_nonzero_exit_not_ok() {
        let mut c = ctx("sh-exit");
        let out = shell(&json!({"cmd": "echo oops >&2; exit 3"}), &mut c, &no());
        assert!(!out.ok);
        assert!(out.text.contains("oops") && out.text.contains("exit code 3"));
    }

    #[test]
    fn shell_timeout() {
        let mut c = ctx("sh-timeout");
        let t = Instant::now();
        let out = shell(&json!({"cmd": "sleep 5", "timeout": 1}), &mut c, &no());
        assert!(!out.ok);
        assert!(out.text.contains("timed out after 1 s"), "{}", out.text);
        assert!(t.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn shell_cancel() {
        let mut c = ctx("sh-cancel");
        let pidfile = c.cwd.join("child.pid");
        let cancel = no();
        let c2 = cancel.clone();
        let pf = pidfile.clone();
        // cancel once the shell has started its child and written the child's pid
        std::thread::spawn(move || {
            for _ in 0..400 {
                if std::fs::read_to_string(&pf).is_ok_and(|s| s.trim().parse::<i32>().is_ok()) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            c2.store(true, Ordering::SeqCst);
        });
        let t = Instant::now();
        // the shell's child (sleep) must die too: killing the group takes both.
        // `$!` is the pid of the background sleep; `wait` keeps the shell alive.
        let cmd = format!("sleep 31.7 & echo $! > '{}'; wait; echo after", pidfile.display());
        let out = shell(&json!({ "cmd": cmd }), &mut c, &cancel);
        // the cancel waits (up to 4 s) for the pid file, so allow for a slow start under load
        assert!(t.elapsed() < Duration::from_secs(5));
        assert!(!out.ok && out.text.contains("stopped"), "{}", out.text);
        let pid: i32 = std::fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
        // poll: the killed child is reaped by its parent's init (launchd, PID 1), which can take a moment
        let deadline = Instant::now() + Duration::from_secs(2);
        while process_running(pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!process_running(pid), "child {pid} left running");
    }

    /// True while `pid` exists and has not exited. A killed child that nobody has
    /// reaped yet is a zombie: it has exited, so it does not count as running.
    fn process_running(pid: i32) -> bool {
        // kill(pid, 0) only probes: -1 with ESRCH means no such process
        if unsafe { libc::kill(pid, 0) } == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            return false;
        }
        // Linux: field 3 of /proc/<pid>/stat is the state: "Z" = zombie, "X"/"x" = being
        // reaped right now (parent is releasing it). Both have exited.
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => !matches!(stat.rsplit(')').next().and_then(|rest| rest.split_whitespace().next()), Some("Z" | "X" | "x")),
            // gone between the kill probe and this read: reaped, not running
            Err(_) => (unsafe { libc::kill(pid, 0) }) == 0,
        }
    }

    #[test]
    fn shell_huge_output_is_capped() {
        let mut c = ctx("sh-huge");
        let out = shell(&json!({"cmd": "head -c 50000000 /dev/zero | tr '\\0' x; echo END"}), &mut c, &no());
        assert!(out.ok, "{}", &out.text[out.text.len().saturating_sub(200)..]);
        assert!(out.text.len() < 32 * 1024, "{}", out.text.len());
        assert!(out.text.contains("bytes cut") && out.text.contains("END"));
    }

    #[test]
    fn read_numbers_lines_with_offset_limit() {
        let mut c = ctx("read");
        std::fs::write(c.cwd.join("f.txt"), "a\nb\nc\nd\n").unwrap();
        let out = read(&json!({"path": "f.txt", "offset": 2, "limit": 2}), &mut c);
        assert!(out.ok, "{}", out.text);
        assert_eq!(out.text, "2\tb\n3\tc\n");
        assert!(c.read_files.contains(&c.cwd.join("f.txt")));
        assert!(!read(&json!({"path": "missing"}), &mut c).ok);
    }

    #[test]
    fn edit_requires_unique() {
        let mut c = ctx("edit");
        let f = c.cwd.join("e.txt");
        std::fs::write(&f, "x y x").unwrap();
        let zero = edit(&json!({"path": "e.txt", "old": "zzz", "new": "q"}), &mut c);
        assert!(!zero.ok && zero.text.contains("`old` not found"), "{}", zero.text);
        let two = edit(&json!({"path": "e.txt", "old": "x", "new": "q"}), &mut c);
        assert!(!two.ok && two.text.contains("found 2 times"), "{}", two.text);
        let one = edit(&json!({"path": "e.txt", "old": "y", "new": "Y"}), &mut c);
        assert!(one.ok, "{}", one.text);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "x Y x");
        assert!(c.ai_written.contains(&f));
    }

    #[test]
    fn write_existing_needs_read() {
        let mut c = ctx("write");
        let f = c.cwd.join("w.txt");
        std::fs::write(&f, "old").unwrap();
        let out = write(&json!({"path": "w.txt", "content": "new"}), &mut c);
        assert!(!out.ok && out.text.contains("read it first"), "{}", out.text);
        assert!(read(&json!({"path": "w.txt"}), &mut c).ok);
        let out = write(&json!({"path": "w.txt", "content": "new"}), &mut c);
        assert!(out.ok, "{}", out.text);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        assert!(c.ai_written.contains(&f));
        // new files (and new folders) need no read
        let out = write(&json!({"path": "sub/n.txt", "content": "hi"}), &mut c);
        assert!(out.ok, "{}", out.text);
        assert_eq!(std::fs::read_to_string(c.cwd.join("sub/n.txt")).unwrap(), "hi");
    }

    #[test]
    fn todo_replaces_and_echoes() {
        let mut c = ctx("todo");
        let out = todo(&json!({"items": [{"text": "a", "done": true}, {"text": "b"}]}), &mut c);
        assert!(out.ok);
        assert_eq!(c.todo, vec![("a".to_string(), true), ("b".to_string(), false)]);
        assert_eq!(out.text, "[x] a\n[ ] b\n");
        todo(&json!({"items": [{"text": "c"}]}), &mut c);
        assert_eq!(c.todo.len(), 1);
    }
}
