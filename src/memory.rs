//! Chat memory: a global file shared by every profile and model, plus one
//! file per profile. Both are sent to the model as a system note; the user
//! adds with `/remember`, the model with `<remember>…</remember>` tags.
use std::path::{Path, PathBuf};

/// Most facts kept per file (oldest dropped first).
pub const MAX_FACTS: usize = 60;
/// Longest fact kept (characters).
pub const MAX_LEN: usize = 300;

pub fn global_path() -> PathBuf {
    crate::paths::config_dir().join("memory.md")
}

pub fn profile_path(slug: &str) -> PathBuf {
    crate::profile::dir(slug).join("memory.md")
}

const HEADER: &str = "# LairZ memory\n# One fact per line starting with \"- \". Lines starting with # are ignored.\n";

/// Facts in a memory file (lines starting with "- ").
pub fn load(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p)
        .map(|s| s.lines().filter_map(|l| l.trim().strip_prefix("- ")).map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
        .unwrap_or_default()
}

fn save(p: &Path, facts: &[String]) -> std::io::Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    // keep the user's own comment lines at the top
    let head: String = std::fs::read_to_string(p)
        .map(|s| s.lines().take_while(|l| l.trim().is_empty() || l.trim_start().starts_with('#')).map(|l| format!("{l}\n")).collect())
        .unwrap_or_default();
    let head = if head.trim().is_empty() { HEADER.to_string() } else { head };
    let body: String = facts.iter().map(|f| format!("- {f}\n")).collect();
    crate::paths::write_atomic(p, format!("{head}{body}").as_bytes())
}

/// Create an empty memory file (header only) so it can be opened in an editor.
pub fn ensure(p: &Path) {
    if !p.exists() {
        let _ = save(p, &[]);
    }
}

/// Looks like a secret (never stored).
pub fn is_secret(t: &str) -> bool {
    let l = t.to_lowercase();
    ["password", "passwd", "passphrase", "api key", "apikey", "api_key", "token", "secret", "private key", "seed phrase", "recovery code"]
        .iter()
        .any(|w| l.contains(w))
}

/// One line, trimmed, capped.
pub fn clean_fact(t: &str) -> String {
    let one: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let one = one.trim_start_matches("- ").trim().to_string();
    one.chars().take(MAX_LEN).collect()
}

#[derive(Debug, PartialEq)]
pub enum Added {
    Yes(String),
    Duplicate,
    Empty,
    Secret,
}

/// The fact as it would be stored, or why it would not be stored.
fn accept(p: &Path, text: &str) -> Result<String, Added> {
    let f = clean_fact(text);
    if f.is_empty() {
        return Err(Added::Empty);
    }
    if is_secret(&f) {
        return Err(Added::Secret);
    }
    if load(p).iter().any(|x| x.eq_ignore_ascii_case(&f) || covered(&f, x)) {
        return Err(Added::Duplicate);
    }
    Ok(f)
}

/// Would `add` save this text? (nothing is written)
pub fn would_save(p: &Path, text: &str) -> Option<String> {
    accept(p, text).ok()
}

/// Add a fact (deduplicated, case-insensitive).
pub fn add(p: &Path, text: &str) -> Added {
    let f = match accept(p, text) {
        Ok(f) => f,
        Err(why) => return why,
    };
    let mut facts = load(p);
    facts.push(f.clone());
    if facts.len() > MAX_FACTS {
        let extra = facts.len() - MAX_FACTS;
        facts.drain(..extra);
    }
    match save(p, &facts) {
        Ok(()) => Added::Yes(f),
        Err(_) => Added::Empty,
    }
}

fn words(t: &str) -> Vec<String> {
    const SKIP: &[&str] = &["the", "and", "user", "uses", "use", "with", "for", "his", "her", "their", "they", "likes", "prefers", "wants"];
    t.split(|c: char| !c.is_alphanumeric())
        .map(|w| w.to_lowercase())
        .filter(|w| w.len() > 2 && !SKIP.contains(&w.as_str()))
        .collect()
}

/// Already said by `old`: at least 85% of the new fact's words are in it.
pub fn covered(new: &str, old: &str) -> bool {
    let (n, o) = (words(new), words(old));
    if n.is_empty() {
        return false;
    }
    let hit = n.iter().filter(|w| o.contains(w)).count();
    hit * 100 >= n.len() * 85
}

/// Facts that contain every word of `words` (case-insensitive).
pub fn matching(facts: &[String], words: &str) -> Vec<String> {
    let ws: Vec<String> = words.split_whitespace().map(|w| w.to_lowercase()).collect();
    if ws.is_empty() {
        return Vec::new();
    }
    facts.iter().filter(|f| {
        let l = f.to_lowercase();
        ws.iter().all(|w| l.contains(w.as_str()))
    }).cloned().collect()
}

/// Remove these exact facts; returns how many went.
pub fn remove(p: &Path, gone: &[String]) -> usize {
    let facts = load(p);
    let keep: Vec<String> = facts.iter().filter(|f| !gone.contains(f)).cloned().collect();
    let n = facts.len() - keep.len();
    if n > 0 {
        let _ = save(p, &keep);
    }
    n
}

/// The system note sent before the chat (always: it also teaches the tags).
pub fn system_note(global: &[String], profile: &[String]) -> String {
    let mut s = String::from("You have a memory of earlier chats with this user.\n");
    if global.is_empty() && profile.is_empty() {
        s.push_str("It is empty so far.\n");
    }
    if !global.is_empty() {
        s.push_str("Known everywhere:\n");
        for f in global {
            s.push_str(&format!("- {f}\n"));
        }
    }
    if !profile.is_empty() {
        s.push_str("Known in this profile:\n");
        for f in profile {
            s.push_str(&format!("- {f}\n"));
        }
    }
    s.push_str(concat!(
        "Use these facts when they help; do not repeat them back for no reason.\n",
        "\n",
        "Saving to memory:\n",
        "- When the user tells you something lasting and useful for later chats (their name, setup, projects, preferences, ",
        "how they want answers), end your answer with one line: <remember>short fact about the user</remember>\n",
        "- Example: user says \"I'm Sam and I code in Rust\" -> end with <remember>The user is Sam and codes in Rust</remember>\n",
        "- Facts true in every profile: <remember scope=\"global\">...</remember>\n",
        "- Never save small talk, one-time details, guesses, or secrets (passwords, keys, tokens). Skip facts already listed above.\n",
        "- If a listed fact is now wrong, end with <forget>a few words from that fact</forget> (the user is asked first).\n",
        "- At most one remember and one forget per answer. Never mention these tags.",
    ));
    s
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Remember { global: bool, text: String },
    Forget(String),
}

/// Pull `<remember>` / `<forget>` tags out of an answer.
/// Returns the answer without them, and the actions found.
pub fn take_tags(text: &str) -> (String, Vec<Action>) {
    let mut out = String::new();
    let mut acts = Vec::new();
    let mut rest = text;
    loop {
        let r = rest.find("<remember");
        let f = rest.find("<forget>");
        let (start, is_rem) = match (r, f) {
            (Some(a), Some(b)) if a < b => (a, true),
            (Some(a), None) => (a, true),
            (_, Some(b)) => (b, false),
            (None, None) => break,
        };
        let close = if is_rem { "</remember>" } else { "</forget>" };
        let Some(open_end) = rest[start..].find('>').map(|i| start + i + 1) else { break };
        let Some(end) = rest[open_end..].find(close).map(|i| open_end + i) else { break };
        out.push_str(&rest[..start]);
        let inner = rest[open_end..end].trim().to_string();
        if is_rem {
            let global = rest[start..open_end].contains("global");
            acts.push(Action::Remember { global, text: inner });
        } else {
            acts.push(Action::Forget(inner));
        }
        rest = &rest[end + close.len()..];
    }
    out.push_str(rest);
    (out.trim_end().to_string(), acts)
}

/// What to show while an answer still streams: finished tags removed, and
/// a tag that is still being typed hidden.
pub fn visible(text: &str) -> String {
    let (mut t, _) = take_tags(text);
    // an open tag without its close (or a half-typed "<rem…")
    if let Some(i) = t.rfind('<') {
        let tail = &t[i..];
        let partial = |tag: &str| tag.starts_with(tail) || tail.starts_with(tag);
        if partial("<remember") || partial("<forget>") {
            t.truncate(i);
        }
    }
    t.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_taken_out() {
        let (t, a) = take_tags("Nice to meet you, Zoko.\n<remember>The user is called Zoko</remember>");
        assert_eq!(t, "Nice to meet you, Zoko.");
        assert_eq!(a, vec![Action::Remember { global: false, text: "The user is called Zoko".into() }]);
        let (t, a) = take_tags("ok <remember scope=\"global\">Uses CachyOS</remember> <forget>uses Ubuntu</forget>");
        assert_eq!(t, "ok");
        assert_eq!(a.len(), 2);
        assert_eq!(a[0], Action::Remember { global: true, text: "Uses CachyOS".into() });
        assert_eq!(a[1], Action::Forget("uses Ubuntu".into()));
        // no tags: untouched; an unclosed tag is left as is
        assert_eq!(take_tags("a < b").0, "a < b");
        assert_eq!(take_tags("x <remember>half").0, "x <remember>half");
    }

    #[test]
    fn partial_tags_hidden_while_streaming() {
        assert_eq!(visible("Hello <rem"), "Hello");
        assert_eq!(visible("Hello <remember>The user lik"), "Hello");
        assert_eq!(visible("Hello <forget"), "Hello");
        assert_eq!(visible("a < b"), "a < b");
        assert_eq!(visible("x <remember>y</remember> z"), "x  z");
    }

    #[test]
    fn add_dedupe_secret_remove() {
        crate::paths::use_test_root("memory");
        let p = global_path();
        let _ = std::fs::remove_file(&p);
        assert_eq!(add(&p, "  Likes   short answers "), Added::Yes("Likes short answers".into()));
        assert_eq!(add(&p, "likes short answers"), Added::Duplicate);
        add(&p, "The user is Zoko, uses CachyOS, and prefers short answers");
        assert_eq!(add(&p, "The user is Zoko and uses CachyOS"), Added::Duplicate, "near-copy");
        assert_eq!(add(&p, "The user is Zoko and uses Arch"), Added::Yes("The user is Zoko and uses Arch".into()), "new info kept");
        assert_eq!(add(&p, "my password is hunter2"), Added::Secret);
        assert_eq!(add(&p, "   "), Added::Empty);
        add(&p, "Runs CachyOS");
        assert_eq!(load(&p).last().map(String::as_str), Some("Runs CachyOS"));
        let m = matching(&load(&p), "runs cachyos");
        assert_eq!(m, vec!["Runs CachyOS"]);
        assert_eq!(remove(&p, &m), 1);
        assert!(!load(&p).contains(&"Runs CachyOS".to_string()));
        assert!(std::fs::read_to_string(&p).unwrap().starts_with("# LairZ memory"));
    }

    #[test]
    fn note_lists_both() {
        let n = system_note(&["A".into()], &["B".into()]);
        assert!(n.contains("Known everywhere:\n- A") && n.contains("Known in this profile:\n- B") && n.contains("<remember>"));
    }
}
