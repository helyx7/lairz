//! Permission check for tool calls: mode + grants + the always-ask list.
//! Strict: anything the shell splitter cannot read cleanly asks.
use super::{kind, resolve_path, Kind, ToolCall, ToolCtx};
use crate::app::ChatMode;
use crate::mcp::{self, Class, Rule};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Once,
    Task,
    Chat,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Grant {
    pub tool: String,
    pub key: String,
    pub scope: Scope,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Run,
    Ask,
    AlwaysAsk(String),
    Refuse(String),
}

/// What an "allow" grant matches on: shell = trimmed command, file tools =
/// full path, server_restart = unit.
pub fn grant_key(call: &ToolCall, ctx: &ToolCtx) -> String {
    let a = &call.args;
    match call.name.as_str() {
        "shell" => a["cmd"].as_str().unwrap_or("").trim().to_string(),
        "edit" | "write" => resolve_path(a["path"].as_str().unwrap_or(""), ctx).to_string_lossy().into_owned(),
        "server_restart" => a["unit"].as_str().unwrap_or("").to_string(),
        n => n.to_string(),
    }
}

/// Grant key of an MCP call. Read and always-ask: the name alone. Write and
/// unlisted tools: name + every path-like argument (see `mcp::path_values`), so
/// "allow for this chat" covers those paths only. A call with no path-like
/// argument is keyed on its exact arguments, so the grant covers that call only.
pub fn mcp_grant_key(call: &ToolCall, rule: &Rule) -> String {
    match rule.class {
        Class::Read | Class::Always => call.name.clone(),
        Class::Write | Class::Unlisted => {
            let vals = mcp::path_values(&call.args, &rule.path_args);
            if vals.is_empty() {
                return crate::convo::call_key(call);
            }
            let parts: Vec<String> = vals
                .iter()
                .map(|(k, v)| format!("{k}={}", v.as_deref().map(mcp::normalized).unwrap_or_else(|| "\u{0}non-string".into())))
                .collect();
            format!("{}\n{}", call.name, parts.join("\n"))
        }
    }
}

/// True when the call has every configured path argument, and every path-like
/// value is inside `free_write`. No configured path argument = never inside.
fn mcp_paths_inside(args: &serde_json::Value, rule: &Rule) -> bool {
    !rule.path_args.is_empty()
        && rule.path_args.iter().all(|k| args.get(k).is_some())
        && mcp::path_values(args, &rule.path_args).iter().all(|(_, v)| v.as_deref().is_some_and(|p| mcp::inside_free_write(p, &rule.free_write)))
}

/// Permission for an MCP tool. Plan: read tools only. Always: always asks (never
/// granted). Read: runs. Write: runs in full, and in ask/auto when its paths are inside
/// `free_write`; otherwise asks. Unlisted tools never get the path exemption.
pub fn check_mcp(call: &ToolCall, mode: ChatMode, grants: &[Grant], rule: &Rule) -> Verdict {
    if mode == ChatMode::Plan && rule.class != Class::Read {
        return Verdict::Refuse("plan mode: read-only tools only".into());
    }
    match rule.class {
        Class::Read => Verdict::Run,
        Class::Always => Verdict::AlwaysAsk(format!("{} {} always asks", rule.server, rule.tool)),
        Class::Write | Class::Unlisted => {
            let key = mcp_grant_key(call, rule);
            if grants.iter().any(|g| g.tool == call.name && g.key == key) {
                return Verdict::Run;
            }
            let inside = rule.class == Class::Write && mcp_paths_inside(&call.args, rule);
            match mode {
                ChatMode::Full => Verdict::Run,
                ChatMode::AutoEdit | ChatMode::Ask if inside => Verdict::Run,
                _ => Verdict::Ask,
            }
        }
    }
}

pub fn check(call: &ToolCall, mode: ChatMode, ctx: &ToolCtx, grants: &[Grant], extra: &[String]) -> Verdict {
    let Some(k) = kind(&call.name) else {
        return Verdict::Refuse(format!("unknown tool `{}`", call.name));
    };
    if k != Kind::Read && mode == ChatMode::Plan {
        return Verdict::Refuse("plan mode: read-only tools only".into());
    }
    if let Some(why) = always_reason(call, ctx, extra) {
        return Verdict::AlwaysAsk(why);
    }
    if k == Kind::Read {
        return Verdict::Run;
    }
    let key = grant_key(call, ctx);
    if grants.iter().any(|g| g.tool == call.name && g.key == key) {
        return Verdict::Run;
    }
    match (mode, k) {
        (ChatMode::Full, _) | (ChatMode::AutoEdit, Kind::Edit) => Verdict::Run,
        // look-only shell commands (ls, cat, git status…) never ask
        (ChatMode::Ask | ChatMode::AutoEdit, Kind::Exec) if read_only_shell(call.args["cmd"].as_str().unwrap_or(""), ctx) => Verdict::Run,
        _ => Verdict::Ask,
    }
}

/// Commands that only look (no flags needed to be safe).
const LOOK: &[&str] = &[
    "cd", "ls", "cat", "head", "tail", "wc", "pwd", "which", "whereis", "file", "stat", "du", "df", "free", "uname",
    "uptime", "whoami", "id", "lsblk", "lscpu", "lsusb", "lspci", "nvidia-smi", "ps", "realpath", "basename",
    "dirname", "uniq", "cut", "tr", "diff", "jq", "rg", "grep", "echo", "printf", "true", "nproc",
];

/// True when every command of `cmd` only reads: a known look-only command,
/// no redirect, no substitution, no variable assignment, no flag that runs or
/// writes something. Anything unclear is not read-only (it asks as before).
pub fn read_only_shell(cmd: &str, ctx: &ToolCtx) -> bool {
    let fish = ctx.shell.file_name().is_some_and(|n| n == "fish");
    let Some((parts, subst)) = scan(cmd, fish) else { return false };
    if subst || parts.is_empty() {
        return false;
    }
    parts.iter().all(|part| {
        if part.contains(|c: char| "<>(){}`$".contains(c)) {
            return false;
        }
        let Some(w) = words(part) else { return false };
        let Some(first) = w.first() else { return false };
        if is_assign(first) || first.contains('/') {
            return false;
        }
        let rest = &w[1..];
        let any = |f: &dyn Fn(&str) -> bool| rest.iter().any(|a| f(a));
        match first.as_str() {
            "rg" => !any(&|a| a.starts_with("--pre")),
            n if LOOK.contains(&n) => true,
            "find" => !any(&|a| matches!(a, "-exec" | "-execdir" | "-ok" | "-okdir" | "-delete") || a.starts_with("-fprint") || a.starts_with("-fls")),
            "fd" => !any(&|a| a == "-x" || a == "-X" || a.starts_with("--exec")),
            "tree" => !any(&|a| a == "-o"),
            "sort" => !any(&|a| a == "-o" || a.starts_with("--output") || (a.starts_with('-') && !a.starts_with("--") && a.contains('o'))),
            "date" => !any(&|a| a.starts_with("-s") || a.starts_with("--set")),
            "journalctl" => !any(&|a| a.starts_with("--vacuum") || a == "--rotate" || a == "--flush" || a == "--sync" || a == "--relinquish-var" || a == "-f" || a == "--follow"),
            "git" => {
                let sub = rest.iter().find(|a| !a.starts_with('-')).map(String::as_str);
                rest.first().is_some_and(|a| !a.starts_with('-'))
                    && matches!(sub, Some("status" | "log" | "diff" | "show" | "ls-files" | "rev-parse" | "describe" | "blame" | "shortlog"))
                    && !any(&|a| a.starts_with("--output") || a == "--ext-diff")
            }
            "systemctl" => {
                let sub = rest.iter().find(|a| !a.starts_with('-')).map(String::as_str);
                matches!(sub, Some("status" | "list-units" | "list-unit-files" | "is-active" | "is-enabled" | "is-failed" | "show" | "cat" | "list-timers"))
            }
            _ => false,
        }
    })
}

/// Why this call must always ask (even in full mode, even with a grant).
fn always_reason(call: &ToolCall, ctx: &ToolCtx, extra: &[String]) -> Option<String> {
    let a = &call.args;
    match call.name.as_str() {
        "shell" => {
            let cmd = a["cmd"].as_str().unwrap_or("");
            if let Some(x) = extra.iter().find(|x| !x.is_empty() && cmd.contains(x.as_str())) {
                return Some(format!("matches your always-ask entry `{x}`"));
            }
            shell_reason(cmd, ctx)
        }
        "write" | "edit" => {
            let p = resolve_path(a["path"].as_str().unwrap_or(""), ctx);
            if sensitive(&p) {
                Some("touches a secret file".into())
            } else if !inside_home(&p) {
                Some("writes outside your home folder".into())
            } else {
                None
            }
        }
        "read" | "ls" | "glob" | "grep" => {
            let p = a["path"].as_str().map(|p| resolve_path(p, ctx))?;
            sensitive(&p).then(|| "reads a secret file".into())
        }
        "server_restart" => {
            let unit = a["unit"].as_str().unwrap_or("");
            (ctx.chat_unit.as_deref() != Some(unit)).then(|| format!("restarts another model's server ({unit}): RAM/VRAM"))
        }
        _ => None,
    }
}

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/nonexistent-home"))
}

fn inside_home(p: &Path) -> bool {
    p.starts_with(home())
}

/// Device files every command may name freely.
const HARMLESS: [&str; 6] = ["/dev/null", "/dev/zero", "/dev/stdin", "/dev/stdout", "/dev/stderr", "/dev/urandom"];

fn sensitive(p: &Path) -> bool {
    let h = home();
    for d in [".ssh", ".gnupg", ".local/share/keyrings", ".password-store"] {
        if p.starts_with(h.join(d)) {
            return true;
        }
    }
    let s = p.to_string_lossy();
    if s.contains("/.ssh/") || s.ends_with("/.ssh") {
        return true;
    }
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    name.contains("token") || name.contains("secret") || name.ends_with(".pem") || name.starts_with("id_")
        || matches!(name.as_str(), ".git-credentials" | ".netrc" | "credentials.json" | ".credentials.json")
}

const SHELLS: [&str; 6] = ["sh", "bash", "zsh", "fish", "dash", "ksh"];
const INTERPRETERS: [&str; 7] = ["python", "python3", "perl", "node", "ruby", "source", "."];

fn shell_reason(cmd: &str, ctx: &ToolCtx) -> Option<String> {
    let fish = ctx.shell.file_name().is_some_and(|n| n == "fish");
    let Some((parts, subst)) = scan(cmd, fish) else {
        return Some("command too complex to check (quotes, heredoc)".into());
    };
    if subst {
        return Some("uses $( ) or backticks".into());
    }
    parts.iter().find_map(|p| part_reason(p, ctx))
}

fn part_reason(part: &str, ctx: &ToolCtx) -> Option<String> {
    let Some(words) = words(part) else {
        return Some("command too complex to check".into());
    };
    // redirects: `>`, `>>`, `2>`, `&>`, `>file`
    let mut args: Vec<String> = Vec::new();
    let mut targets: Vec<String> = Vec::new();
    let mut it = words.into_iter().peekable();
    while let Some(w) = it.next() {
        let t = w.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&');
        if let Some(rest) = t.strip_prefix(">>").or_else(|| t.strip_prefix('>')) {
            let rest = rest.trim_start_matches('&');
            if !rest.is_empty() {
                if !rest.chars().all(|c| c.is_ascii_digit()) {
                    targets.push(rest.to_string());
                }
            } else if let Some(n) = it.next() {
                targets.push(n);
            }
            continue;
        }
        if t.starts_with('<') {
            if t.len() == 1 {
                it.next();
            }
            continue;
        }
        args.push(w);
    }
    for t in &targets {
        let p = resolve_path(t, ctx);
        if HARMLESS.contains(&t.as_str()) {
            continue;
        }
        if sensitive(&p) {
            return Some("touches a secret file".into());
        }
        if !inside_home(&p) || (p.exists() && !p.starts_with(&ctx.cwd)) {
            return Some(format!("overwrites {t} (outside the working folder)"));
        }
    }
    // skip VAR=value prefixes
    let start = args.iter().position(|w| !is_assign(w)).unwrap_or(args.len());
    let args = &args[start..];
    let first = args.first()?;
    let name = Path::new(first).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let has = |f: &dyn Fn(&str) -> bool| args[1..].iter().any(|w| f(w));
    let short = |w: &str, c: char| w.starts_with('-') && !w.starts_with("--") && w.contains(c);
    let reason = |r: &str| Some(r.to_string());
    match name.as_str() {
        "sudo" | "su" | "doas" | "pkexec" | "run0" => return reason(&format!("runs as root ({name})")),
        "dd" | "shred" | "wipefs" | "fdisk" | "parted" => return reason(&format!("disk tool ({name})")),
        n if n.starts_with("mkfs") => return reason("formats a disk (mkfs)"),
        "eval" | "exec" => return reason(&format!("{name} runs hidden code")),
        "rm" if has(&|w| short(w, 'r') || short(w, 'R') || w == "--recursive") => return reason("deletes folders (rm -r)"),
        "chmod" | "chown" if has(&|w| short(w, 'R') || w == "--recursive") => return reason(&format!("{name} -R")),
        "git" => {
            let sub = args[1..].iter().find(|w| !w.starts_with('-')).map(String::as_str).unwrap_or("");
            match sub {
                "push" if has(&|w| w == "-f" || w.starts_with("--force") || (short(w, 'f') && !w.starts_with("--"))) => {
                    return reason("git push --force")
                }
                "reset" if has(&|w| w == "--hard") => return reason("git reset --hard"),
                "clean" => return reason("git clean deletes files"),
                _ => {}
            }
        }
        "pacman" | "yay" | "paru" => {
            // bare `yay` / `paru` = full system upgrade
            if (args.len() == 1 && name != "pacman") || has(&|w| w.starts_with("-S") || w.starts_with("-R") || w.starts_with("-U") || w.starts_with("--sync") || w.starts_with("--remove") || w.starts_with("--upgrade")) {
                return reason(&format!("installs or removes packages ({name})"));
            }
        }
        "find" if has(&|w| w == "-delete") => return reason("find -delete"),
        "find" if args.windows(2).any(|p| matches!(p[0].as_str(), "-exec" | "-execdir" | "-ok") && matches!(Path::new(&p[1]).file_name().and_then(|n| n.to_str()), Some("rm" | "shred" | "dd" | "chmod" | "chown"))) => {
            return reason("find -exec with a deleting command")
        }
        "xargs" if has(&|w| matches!(w, "rm" | "dd" | "chmod" | "chown" | "shred" | "mv")) => return reason("xargs with a risky command"),
        n if SHELLS.contains(&n) && has(&|w| w == "-c") => return reason(&format!("{n} -c runs hidden code")),
        _ => {}
    }
    // scripts the AI wrote in this chat
    let script = if SHELLS.contains(&name.as_str()) || INTERPRETERS.contains(&name.as_str()) {
        args[1..].iter().find(|w| !w.starts_with('-'))
    } else {
        Some(first)
    };
    if let Some(sc) = script {
        if ctx.ai_written.contains(&resolve_path(sc, ctx)) {
            return reason("runs a script the AI wrote in this chat");
        }
    }
    for w in args {
        if w.starts_with('/') || w.starts_with('~') {
            let p = resolve_path(w, ctx);
            if sensitive(&p) {
                return reason("touches a secret file");
            }
            if !inside_home(&p) && !HARMLESS.contains(&w.as_str()) {
                return reason(&format!("uses a path outside your home folder ({w})"));
            }
        } else if sensitive(&resolve_path(w, ctx)) && !w.starts_with('-') {
            return reason("touches a secret file");
        }
    }
    None
}

fn is_assign(w: &str) -> bool {
    match w.split_once('=') {
        Some((k, _)) => !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !k.starts_with(|c: char| c.is_ascii_digit()),
        None => false,
    }
}

/// Split one simple command into words, quotes removed. None = unclosed quote.
fn words(s: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        x => cur.push(x),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => cur.push(chars.next()?),
                        x => cur.push(x),
                    }
                }
            }
            '\\' => {
                in_word = true;
                cur.push(chars.next()?);
            }
            c if c.is_whitespace() => {
                if in_word {
                    out.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            c => {
                in_word = true;
                cur.push(c);
            }
        }
    }
    if in_word {
        out.push(cur);
    }
    Some(out)
}

/// Split on `; && || | & newline` outside quotes. None = can't parse cleanly
/// (unclosed quote, heredoc). Fish `; and` / `; or` / `; not` words dropped.
pub fn split_commands(cmd: &str, fish: bool) -> Option<Vec<String>> {
    scan(cmd, fish).map(|(v, _)| v)
}

/// Like `split_commands`, plus whether `$(` or a backtick appears outside single quotes.
fn scan(cmd: &str, fish: bool) -> Option<(Vec<String>, bool)> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut subst = false;
    let cs: Vec<char> = cmd.chars().collect();
    let mut i = 0;
    let (mut sq, mut dq) = (false, false);
    while i < cs.len() {
        let c = cs[i];
        let next = cs.get(i + 1).copied();
        if sq {
            if c == '\'' {
                sq = false;
            }
            cur.push(c);
            i += 1;
            continue;
        }
        match c {
            '\\' => {
                cur.push(c);
                if let Some(n) = next {
                    cur.push(n);
                }
                i += 2;
                continue;
            }
            '\'' if !dq => sq = true,
            '"' => dq = !dq,
            '`' => subst = true,
            '$' if next == Some('(') => subst = true,
            '(' if fish && !dq => subst = true, // fish command substitution
            '<' if !dq && next == Some('<') => return None,
            ';' | '\n' | '|' | '&' if !dq => {
                // `2>&1`, `&>` and `>&` are redirects, not separators
                let prev = if i > 0 { cs[i - 1] } else { ' ' };
                if c == '&' && (prev == '>' || next == Some('>')) {
                    cur.push(c);
                    i += 1;
                    continue;
                }
                push_part(&mut parts, &mut cur, fish);
                if (c == '|' || c == '&') && next == Some(c) {
                    i += 1;
                }
                i += 1;
                continue;
            }
            _ => {}
        }
        cur.push(c);
        i += 1;
    }
    if sq || dq {
        return None;
    }
    push_part(&mut parts, &mut cur, fish);
    Some((parts, subst))
}

fn push_part(parts: &mut Vec<String>, cur: &mut String, fish: bool) {
    let mut p = cur.trim().to_string();
    cur.clear();
    if fish {
        for w in ["and ", "or ", "not "] {
            if let Some(r) = p.strip_prefix(w) {
                p = r.trim().to_string();
            }
        }
    }
    if !p.is_empty() {
        parts.push(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn ctx() -> ToolCtx {
        let home = dirs::home_dir().unwrap();
        ToolCtx { cwd: home.join("proj"), shell: PathBuf::from("/usr/bin/zsh"), ..Default::default() }
    }
    fn sh(cmd: &str) -> ToolCall {
        ToolCall { id: "1".into(), name: "shell".into(), args: json!({ "cmd": cmd }) }
    }
    fn always(v: &Verdict) -> bool {
        matches!(v, Verdict::AlwaysAsk(_))
    }

    #[test]
    fn always_ask_cases() {
        let c = ctx();
        for cmd in [
            "sudo pacman -Syu", "rm -rf build", "ls && rm -r x", "git push -f origin main",
            "git push --force-with-lease", "bash -c \"ls\"", "zsh -c ls", "echo $(cat x)", "echo `id`",
            "find . -name '*.o' -delete", "find . -exec rm {} ;", "echo hi > /etc/hosts", "cat ~/.ssh/id_ed25519",
            "yay -S foo", "pacman -R foo", "echo \"hi", "git reset --hard HEAD~1", "git clean -fd", "chmod -R 777 .",
            "eval ls", "ls | xargs rm", "dd if=/dev/zero of=x", "mkfs.ext4 /dev/sda1", "FOO=1 sudo ls", "cat <<EOF",
            "cp a.txt /usr/local/bin/", "cat ~/.config/gh/hosts.yml.token", "doas ls",
        ] {
            let v = check(&sh(cmd), ChatMode::Full, &c, &[], &[]);
            assert!(always(&v), "{cmd} → {v:?}");
        }
    }

    #[test]
    fn fish_and_or() {
        let mut c = ctx();
        c.shell = PathBuf::from("/usr/bin/fish");
        assert!(always(&check(&sh("ls; and rm -r x"), ChatMode::Full, &c, &[], &[])));
        assert_eq!(split_commands("ls; and echo hi; or echo no", true).unwrap(), vec!["ls", "echo hi", "echo no"]);
    }

    #[test]
    fn plain_cases() {
        let c = ctx();
        for cmd in ["ls -la", "cargo test", "git status", "echo hi > out.txt", "grep -rn 'a|b' src", "echo 'rm -rf /'",
            "ls 2>/dev/null", "rm x.txt", "git push origin main"] {
            assert_eq!(check(&sh(cmd), ChatMode::Full, &c, &[], &[]), Verdict::Run, "{cmd}");
        }
    }

    #[test]
    fn extra_substrings() {
        let c = ctx();
        let extra = vec!["docker".to_string()];
        assert!(always(&check(&sh("docker ps"), ChatMode::Full, &c, &[], &extra)));
    }

    #[test]
    fn modes() {
        let c = ctx();
        let ls = sh("mkdir x");
        assert!(matches!(check(&ls, ChatMode::Plan, &c, &[], &[]), Verdict::Refuse(_)));
        assert_eq!(check(&ls, ChatMode::Ask, &c, &[], &[]), Verdict::Ask);
        assert_eq!(check(&ls, ChatMode::AutoEdit, &c, &[], &[]), Verdict::Ask);
        assert_eq!(check(&ls, ChatMode::Full, &c, &[], &[]), Verdict::Run);
        // a look-only command runs in ask and auto
        assert_eq!(check(&sh("ls"), ChatMode::Ask, &c, &[], &[]), Verdict::Run);
        assert_eq!(check(&sh("ls"), ChatMode::AutoEdit, &c, &[], &[]), Verdict::Run);
        let ed = ToolCall { id: "2".into(), name: "edit".into(), args: json!({"path": "src/a.rs", "old": "a", "new": "b"}) };
        assert!(matches!(check(&ed, ChatMode::Plan, &c, &[], &[]), Verdict::Refuse(_)));
        assert_eq!(check(&ed, ChatMode::Ask, &c, &[], &[]), Verdict::Ask);
        assert_eq!(check(&ed, ChatMode::AutoEdit, &c, &[], &[]), Verdict::Run);
        assert_eq!(check(&ed, ChatMode::Full, &c, &[], &[]), Verdict::Run);
        let rd = ToolCall { id: "3".into(), name: "read".into(), args: json!({"path": "src/a.rs"}) };
        assert_eq!(check(&rd, ChatMode::Plan, &c, &[], &[]), Verdict::Run);
        let out = ToolCall { id: "4".into(), name: "write".into(), args: json!({"path": "/etc/x", "content": ""}) };
        assert!(always(&check(&out, ChatMode::Full, &c, &[], &[])));
        let key = ToolCall { id: "5".into(), name: "read".into(), args: json!({"path": "~/.ssh/id_ed25519"}) };
        assert!(always(&check(&key, ChatMode::Plan, &c, &[], &[])), "secret files ask even to read");
        let unknown = ToolCall { id: "6".into(), name: "nope".into(), args: json!({}) };
        assert!(matches!(check(&unknown, ChatMode::Full, &c, &[], &[]), Verdict::Refuse(_)));
    }

    #[test]
    fn grant_matches() {
        let c = ctx();
        let g = vec![Grant { tool: "shell".into(), key: "cargo test".into(), scope: Scope::Chat }];
        assert_eq!(check(&sh(" cargo test "), ChatMode::Ask, &c, &g, &[]), Verdict::Run);
        assert_eq!(check(&sh("cargo build"), ChatMode::Ask, &c, &g, &[]), Verdict::Ask);
        let g = vec![Grant { tool: "shell".into(), key: "sudo ls".into(), scope: Scope::Chat }];
        assert!(always(&check(&sh("sudo ls"), ChatMode::Ask, &c, &g, &[])));
        let ed = ToolCall { id: "2".into(), name: "edit".into(), args: json!({"path": "a.rs", "old": "a", "new": "b"}) };
        assert_eq!(grant_key(&ed, &c), c.cwd.join("a.rs").to_string_lossy());
    }

    #[test]
    fn script_written_by_ai() {
        let mut c = ctx();
        c.ai_written.insert(c.cwd.join("fix.sh"));
        assert!(always(&check(&sh("./fix.sh"), ChatMode::Full, &c, &[], &[])));
        assert!(always(&check(&sh("zsh fix.sh"), ChatMode::Full, &c, &[], &[])));
        assert_eq!(check(&sh("cat fix.sh"), ChatMode::Full, &c, &[], &[]), Verdict::Run);
    }

    #[test]
    fn server_restart_other_unit_always_asks() {
        let mut c = ctx();
        c.chat_unit = Some("llama-server.service".into());
        let own = ToolCall { id: "1".into(), name: "server_restart".into(), args: json!({"unit": "llama-server.service"}) };
        let other = ToolCall { id: "2".into(), name: "server_restart".into(), args: json!({"unit": "llama-server-qwen4.service"}) };
        assert_eq!(check(&own, ChatMode::Full, &c, &[], &[]), Verdict::Run);
        assert_eq!(check(&own, ChatMode::AutoEdit, &c, &[], &[]), Verdict::Ask);
        assert!(always(&check(&other, ChatMode::Full, &c, &[], &[])));
    }

    fn mrule(class: crate::mcp::Class) -> crate::mcp::Rule {
        crate::mcp::Rule {
            server: "notes".into(),
            tool: "write_note".into(),
            class,
            path_args: vec!["path".into()],
            free_write: vec!["Vault/AI".into()],
        }
    }
    fn mcall(args: serde_json::Value) -> ToolCall {
        ToolCall { id: "m1".into(), name: "mcp__notes__write_note".into(), args }
    }
    fn mc(call: &ToolCall, mode: ChatMode, grants: &[Grant], rule: crate::mcp::Rule) -> Verdict {
        check_mcp(call, mode, grants, &rule)
    }

    #[test]
    fn mcp_verdict_table() {
        use crate::mcp::Class::*;
        let inside = mcall(json!({"path": "Vault/AI/a.md", "body": "x"}));
        let outside = mcall(json!({"path": "Vault/AIX/a.md"}));
        let none = mcall(json!({"body": "x"}));
        let read = mcall(json!({"path": "anything"}));
        // (call, class, mode, want) — Plan refuses every non-read tool
        let rows: Vec<(&ToolCall, crate::mcp::Class, ChatMode, &str)> = vec![
            (&read, Read, ChatMode::Plan, "run"),
            (&read, Read, ChatMode::Ask, "run"),
            (&read, Read, ChatMode::Full, "run"),
            (&inside, Write, ChatMode::Plan, "refuse"),
            (&inside, Write, ChatMode::Ask, "run"),
            (&inside, Write, ChatMode::AutoEdit, "run"),
            (&inside, Write, ChatMode::Full, "run"),
            (&outside, Write, ChatMode::Ask, "ask"),
            (&outside, Write, ChatMode::AutoEdit, "ask"),
            (&outside, Write, ChatMode::Full, "run"),
            (&none, Write, ChatMode::AutoEdit, "ask"),
            (&none, Write, ChatMode::Full, "run"),
            (&inside, Unlisted, ChatMode::AutoEdit, "ask"),
            (&inside, Unlisted, ChatMode::Full, "run"),
            (&inside, Always, ChatMode::Ask, "always"),
            (&inside, Always, ChatMode::Full, "always"),
            (&inside, Always, ChatMode::Plan, "refuse"),
        ];
        for (call, class, mode, want) in rows {
            let v = mc(call, mode, &[], mrule(class));
            let got = match v {
                Verdict::Run => "run",
                Verdict::Ask => "ask",
                Verdict::AlwaysAsk(_) => "always",
                Verdict::Refuse(_) => "refuse",
            };
            assert_eq!(got, want, "{class:?} {mode:?} {} → {v:?}", call.args);
        }
    }

    #[test]
    fn mcp_always_reason_names_server_and_tool() {
        let v = mc(&mcall(json!({})), ChatMode::Full, &[], crate::mcp::Rule { class: crate::mcp::Class::Always, ..mrule(crate::mcp::Class::Always) });
        assert_eq!(v, Verdict::AlwaysAsk("notes write_note always asks".into()));
    }

    #[test]
    fn mcp_grant_is_per_path_for_write_tools() {
        let c = inside_call("Notes/a.md");
        let key = mcp_grant_key(&c, &mrule(crate::mcp::Class::Write));
        let g = vec![Grant { tool: c.name.clone(), key, scope: Scope::Chat }];
        assert_eq!(mc(&c, ChatMode::Ask, &g, mrule(crate::mcp::Class::Write)), Verdict::Run, "same path granted");
        let other = mcall(json!({"path": "Notes/b.md"}));
        assert_eq!(mc(&other, ChatMode::Ask, &g, mrule(crate::mcp::Class::Write)), Verdict::Ask, "other path asks");
        let outside = mcall(json!({"path": "Vault/AIX/a.md"}));
        assert_eq!(mc(&outside, ChatMode::Ask, &g, mrule(crate::mcp::Class::Write)), Verdict::Ask, "outside path asks");
    }

    #[test]
    fn auto_mode_checks_every_path_like_argument() {
        // a second destination outside free_write (not in path_args) must ask in auto
        let mv = mcall(json!({"path": "Vault/AI/a.md", "newPath": "Other/x.md"}));
        assert_eq!(mc(&mv, ChatMode::AutoEdit, &[], mrule(crate::mcp::Class::Write)), Verdict::Ask);
        let ok = mcall(json!({"path": "Vault/AI/a.md", "newPath": "Vault/AI/b.md", "body": "x"}));
        assert_eq!(mc(&ok, ChatMode::AutoEdit, &[], mrule(crate::mcp::Class::Write)), Verdict::Run);
        let arr = mcall(json!({"path": "Vault/AI/a.md", "paths": ["Vault/AI/b.md", "../x.md"]}));
        assert_eq!(mc(&arr, ChatMode::AutoEdit, &[], mrule(crate::mcp::Class::Write)), Verdict::Ask, "one bad element asks");
        let back = mcall(json!({"path": "Vault/AI/a\\..\\..\\x.md"}));
        assert_eq!(mc(&back, ChatMode::AutoEdit, &[], mrule(crate::mcp::Class::Write)), Verdict::Ask, "backslash asks");
        let abs = mcall(json!({"path": "/Vault/AI/a.md"}));
        assert_eq!(mc(&abs, ChatMode::AutoEdit, &[], mrule(crate::mcp::Class::Write)), Verdict::Ask, "absolute asks");
    }

    #[test]
    fn auto_mode_checks_nested_destinations() {
        let nested = mcall(json!({"path": "Vault/AI/a.md", "ops": [{"path": "secret/x.md"}]}));
        assert_eq!(mc(&nested, ChatMode::AutoEdit, &[], mrule(crate::mcp::Class::Write)), Verdict::Ask);
        let dst = mcall(json!({"path": "Vault/AI/a.md", "dst": "secret/x.md"}));
        assert_eq!(mc(&dst, ChatMode::AutoEdit, &[], mrule(crate::mcp::Class::Write)), Verdict::Ask);
    }

    #[test]
    fn chat_grant_on_one_destination_does_not_cover_another() {
        let a = mcall(json!({"path": "Notes/a.md", "newPath": "Notes/b.md"}));
        let g = vec![Grant { tool: a.name.clone(), key: mcp_grant_key(&a, &mrule(crate::mcp::Class::Write)), scope: Scope::Chat }];
        assert_eq!(mc(&a, ChatMode::Ask, &g, mrule(crate::mcp::Class::Write)), Verdict::Run);
        let other = mcall(json!({"path": "Notes/a.md", "newPath": "Notes/c.md"}));
        assert_eq!(mc(&other, ChatMode::Ask, &g, mrule(crate::mcp::Class::Write)), Verdict::Ask);
    }

    #[test]
    fn grant_for_a_call_without_paths_is_for_that_exact_call() {
        // path_args configured, but this call has none: the grant is the exact arguments
        let rule = mrule(crate::mcp::Class::Write);
        let first = mcall(json!({"body": "x"}));
        let g = vec![Grant { tool: first.name.clone(), key: mcp_grant_key(&first, &rule), scope: Scope::Chat }];
        assert_eq!(mc(&first, ChatMode::Ask, &g, rule.clone()), Verdict::Run);
        let same_tool_other_args = mcall(json!({"body": "y"}));
        assert_eq!(mc(&same_tool_other_args, ChatMode::Ask, &g, rule.clone()), Verdict::Ask);
    }

    #[test]
    fn mcp_grant_key_is_server_and_tool_for_read() {
        let r = mcall(json!({"path": "x"}));
        assert_eq!(mcp_grant_key(&r, &mrule(crate::mcp::Class::Read)), "mcp__notes__write_note");
        let w = mcall(json!({"path": "Vault/AI//./a.md"}));
        assert_eq!(mcp_grant_key(&w, &mrule(crate::mcp::Class::Write)), "mcp__notes__write_note\npath=Vault/AI/a.md");
    }

    fn inside_call(p: &str) -> ToolCall {
        mcall(json!({"path": p}))
    }

    #[test]
    fn splitter() {
        assert_eq!(split_commands("a; b && c || d | e\nf", false).unwrap(), vec!["a", "b", "c", "d", "e", "f"]);
        assert_eq!(split_commands("echo 'a; b' \"c && d\"", false).unwrap(), vec!["echo 'a; b' \"c && d\""]);
        assert!(split_commands("echo 'open", false).is_none());
        assert!(split_commands("cat <<EOF", false).is_none());
    }

    #[test]
    fn look_only_shell_runs_without_asking() {
        let c = ctx();
        for cmd in ["ls -la", "cd ~/x && git log --oneline -15 && echo --- && git log -3 --stat --pretty=format:'%h %s'", "cat README.md | head -20", "git status", "git log --oneline -5", "rg foo src", "find . -name '*.rs'", "systemctl --user status llama-server.service", "du -sh . && df -h", "nvidia-smi"] {
            assert!(read_only_shell(cmd, &c), "{cmd}");
            assert_eq!(check(&sh(cmd), ChatMode::Ask, &c, &[], &[]), Verdict::Run, "{cmd}");
        }
        for cmd in ["rm -rf x", "ls > out.txt", "cat $(which ls)", "find . -delete", "find . -exec rm {} ;", "git push", "git -c core.pager=sh log", "git branch -D x", "rg --pre sh x", "fd -x rm", "sort -o f x", "X=1 ls", "systemctl --user stop x", "./script.sh", "/bin/ls", "ls `id`", "echo hi; rm x", "journalctl --vacuum-time=1d", "cat <(rm x)", "tree -o f"] {
            assert!(!read_only_shell(cmd, &c), "{cmd}");
        }
        // still asks: a secret file
        assert!(always(&check(&sh("cat ~/.ssh/id_rsa"), ChatMode::Ask, &c, &[], &[])));
        // plan mode stays read-only tools only
        assert!(matches!(check(&sh("ls"), ChatMode::Plan, &c, &[], &[]), Verdict::Refuse(_)));
    }

}
