//! ls, glob, grep in pure Rust (ripgrep's walker: respects .gitignore).
use super::{arg_str, resolve_path, ToolCtx, ToolOut};
use globset::{Glob, GlobMatcher};
use ignore::WalkBuilder;
use regex::Regex;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Max grep hits / glob paths returned.
pub const MAX_HITS: usize = 200;

pub fn ls(a: &Value, ctx: &ToolCtx) -> ToolOut {
    let dir = a["path"].as_str().map(|p| resolve_path(p, ctx)).unwrap_or_else(|| ctx.cwd.clone());
    let rd = match std::fs::read_dir(&dir) {
        Ok(r) => r,
        Err(e) => return ToolOut::err(format!("{}: {e}", dir.display())),
    };
    let mut names: Vec<String> = rd
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().into_string().ok()?;
            if n.starts_with('.') {
                return None;
            }
            Some(if e.path().is_dir() { format!("{n}/") } else { n })
        })
        .collect();
    names.sort();
    ToolOut::ok(names.iter().map(|n| format!("{n}\n")).collect::<String>())
}

/// Files under `root`, .gitignore respected, hidden skipped, sorted.
fn files(root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = WalkBuilder::new(root)
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .map(|e| e.into_path())
        .collect();
    v.sort();
    v
}

fn rel(p: &Path, root: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().into_owned()
}

fn matcher(pattern: &str) -> Result<GlobMatcher, ToolOut> {
    Glob::new(pattern)
        .map(|g| g.compile_matcher())
        .map_err(|e| ToolOut::err(format!("bad glob: {e}")))
}

pub fn glob(a: &Value, ctx: &ToolCtx) -> ToolOut {
    let pat = match arg_str(a, "pattern") {
        Ok(p) => p,
        Err(e) => return e,
    };
    let root = a["path"].as_str().map(|p| resolve_path(p, ctx)).unwrap_or_else(|| ctx.cwd.clone());
    // bare name pattern (no /) matches at any depth, like most shells' globstar habits
    let pat = if pat.contains('/') { pat.to_string() } else { format!("**/{pat}") };
    let m = match matcher(&pat) {
        Ok(m) => m,
        Err(e) => return e,
    };
    let hits: Vec<String> = files(&root).iter().map(|f| rel(f, &root)).filter(|r| m.is_match(r)).collect();
    list(hits, "no files")
}

fn list(hits: Vec<String>, empty: &str) -> ToolOut {
    if hits.is_empty() {
        return ToolOut::ok(empty);
    }
    let more = hits.len().saturating_sub(MAX_HITS);
    let mut out: String = hits.iter().take(MAX_HITS).map(|h| format!("{h}\n")).collect();
    if more > 0 {
        out.push_str(&format!("… {more} more\n"));
    }
    ToolOut::ok(out)
}

pub fn grep(a: &Value, ctx: &ToolCtx) -> ToolOut {
    let pat = match arg_str(a, "pattern") {
        Ok(p) => p,
        Err(e) => return e,
    };
    let re = match Regex::new(pat) {
        Ok(r) => r,
        Err(e) => return ToolOut::err(format!("bad pattern: {e}")),
    };
    let only = match a["glob"].as_str() {
        Some(g) => match matcher(&if g.contains('/') { g.to_string() } else { format!("**/{g}") }) {
            Ok(m) => Some(m),
            Err(e) => return e,
        },
        None => None,
    };
    let root = a["path"].as_str().map(|p| resolve_path(p, ctx)).unwrap_or_else(|| ctx.cwd.clone());
    let (base, list_of) = if root.is_file() {
        (root.parent().map(Path::to_path_buf).unwrap_or_default(), vec![root.clone()])
    } else {
        (root.clone(), files(&root))
    };
    let mut hits = Vec::new();
    for f in list_of {
        let r = rel(&f, &base);
        if only.as_ref().is_some_and(|m| !m.is_match(&r)) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&f) else { continue };
        if bytes.iter().take(8192).any(|b| *b == 0) {
            continue; // binary
        }
        let text = String::from_utf8_lossy(&bytes);
        for (i, line) in text.lines().enumerate() {
            if re.is_match(line) {
                let line: String = line.chars().take(300).collect();
                hits.push(format!("{r}:{}:{line}", i + 1));
                if hits.len() > MAX_HITS {
                    return list(hits, "no matches");
                }
            }
        }
    }
    list(hits, "no matches")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::exec::tests::ctx;
    use serde_json::json;
    use std::fs;

    fn tree(tag: &str) -> ToolCtx {
        let c = ctx(tag);
        fs::create_dir_all(c.cwd.join("src/deep")).unwrap();
        fs::write(c.cwd.join("b.rs"), "fn main() {}\n").unwrap();
        fs::write(c.cwd.join("a.txt"), "hello world\nnothing\nHello again\n").unwrap();
        fs::write(c.cwd.join("src/deep/c.rs"), "// hello from c\n").unwrap();
        fs::write(c.cwd.join("bin.dat"), b"hello\0\x01\x02").unwrap();
        fs::write(c.cwd.join(".gitignore"), "ignored/\n").unwrap();
        fs::create_dir_all(c.cwd.join("ignored")).unwrap();
        fs::write(c.cwd.join("ignored/x.rs"), "hello").unwrap();
        // ignore crate only honours .gitignore inside a git repo
        fs::create_dir_all(c.cwd.join(".git")).unwrap();
        c
    }

    #[test]
    fn ls_sorted_dirs_marked() {
        let c = tree("ls");
        let out = ls(&json!({}), &c);
        assert!(out.ok);
        assert_eq!(out.text, "a.txt\nb.rs\nbin.dat\nignored/\nsrc/\n");
    }

    #[test]
    fn glob_relative_sorted_respects_gitignore() {
        let c = tree("glob");
        let out = glob(&json!({"pattern": "**/*.rs"}), &c);
        assert!(out.ok, "{}", out.text);
        assert_eq!(out.text, "b.rs\nsrc/deep/c.rs\n");
    }

    #[test]
    fn grep_lines_sorted_skips_binary_and_ignored() {
        let c = tree("grep");
        let out = grep(&json!({"pattern": "(?i)hello"}), &c);
        assert!(out.ok, "{}", out.text);
        assert_eq!(out.text, "a.txt:1:hello world\na.txt:3:Hello again\nsrc/deep/c.rs:1:// hello from c\n");
        let only_rs = grep(&json!({"pattern": "hello", "glob": "*.rs"}), &c);
        assert_eq!(only_rs.text, "src/deep/c.rs:1:// hello from c\n");
        let bad = grep(&json!({"pattern": "("}), &c);
        assert!(!bad.ok && bad.text.contains("bad pattern"));
        let none = grep(&json!({"pattern": "zzz"}), &c);
        assert!(none.ok && none.text == "no matches");
    }
}
