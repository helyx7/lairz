//! Skills: folders with a `SKILL.md` (Claude Code / OpenCode format: a
//! `name` + `description` front matter, then instructions). One skill can
//! be switched on per chat; its instructions are sent as a system note.
use std::path::{Path, PathBuf};

/// Longest skill text sent to the model (characters).
pub const MAX_CHARS: usize = 12_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub desc: String,
    pub path: PathBuf,
}

pub fn dir() -> PathBuf {
    crate::paths::config_dir().join("skills")
}

/// Where other tools keep skills (used by `/skills import`).
pub fn import_sources() -> Vec<PathBuf> {
    let Some(h) = dirs::home_dir() else { return Vec::new() };
    vec![h.join(".claude/skills"), h.join(".config/opencode/skills")]
}

/// Split `---` front matter off; returns (name, description, body).
pub fn parse(text: &str) -> (Option<String>, String, String) {
    let t = text.trim_start_matches('\u{feff}');
    let Some(rest) = t.strip_prefix("---") else { return (None, String::new(), t.trim().to_string()) };
    let Some(end) = rest.find("\n---") else { return (None, String::new(), t.trim().to_string()) };
    let (fm, body) = (&rest[..end], &rest[end + 4..]);
    let field = |k: &str| {
        fm.lines()
            .find_map(|l| l.trim().strip_prefix(k).and_then(|v| v.strip_prefix(':')))
            .map(|v| v.trim().trim_matches('"').trim_matches('\'').to_string())
            .filter(|v| !v.is_empty())
    };
    (field("name"), field("description").unwrap_or_default(), body.trim().to_string())
}

/// Skills in a folder (each `<dir>/<skill>/SKILL.md`), sorted by name.
pub fn list_in(d: &Path) -> Vec<Skill> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(d) {
        for e in rd.flatten() {
            let p = e.path().join("SKILL.md");
            if let Ok(t) = std::fs::read_to_string(&p) {
                let (name, desc, _) = parse(&t);
                let folder = e.file_name().to_string_lossy().to_string();
                out.push(Skill { name: name.unwrap_or(folder), desc, path: p });
            }
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

pub fn list() -> Vec<Skill> {
    list_in(&dir())
}

/// The instructions sent to the model (front matter removed, capped).
pub fn note(s: &Skill) -> Option<String> {
    let t = std::fs::read_to_string(&s.path).ok()?;
    let (_, _, body) = parse(&t);
    let mut b: String = body.chars().take(MAX_CHARS).collect();
    if body.chars().count() > MAX_CHARS {
        b.push_str("\n[… skill text cut here]");
    }
    Some(format!("Follow this skill for the whole chat.\n\n# Skill: {}\n{}\n\n{}", s.name, s.desc, b))
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        let ft = e.file_type()?;
        if ft.is_dir() {
            copy_dir(&src, &dst)?;
        } else if ft.is_file() {
            std::fs::copy(&src, &dst)?;
        }
        // links are skipped: never follow them out of the skill folder
    }
    Ok(())
}

/// Copy skills that are not here yet from `sources`; returns their names.
pub fn import(sources: &[PathBuf], to: &Path) -> Vec<String> {
    let have: Vec<String> = list_in(to).into_iter().map(|s| s.name).collect();
    let mut added = Vec::new();
    for src in sources {
        for s in list_in(src) {
            if have.contains(&s.name) || added.contains(&s.name) {
                continue;
            }
            let Some(folder) = s.path.parent() else { continue };
            let Some(fname) = folder.file_name() else { continue };
            if copy_dir(folder, &to.join(fname)).is_ok() {
                added.push(s.name);
            }
        }
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_matter() {
        let (n, d, b) = parse("---\nname: grill\ndescription: \"Ask hard questions\"\n---\n\nDo it.\n");
        assert_eq!((n.as_deref(), d.as_str(), b.as_str()), (Some("grill"), "Ask hard questions", "Do it."));
        let (n, _, b) = parse("just text");
        assert_eq!((n, b.as_str()), (None, "just text"));
    }

    #[test]
    fn import_copies_new_only() {
        crate::paths::use_test_root("skills");
        let root = crate::paths::config_dir().join("src-skills");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(dir());
        for (f, n) in [("a", "alpha"), ("b", "beta")] {
            std::fs::create_dir_all(root.join(f)).unwrap();
            std::fs::write(root.join(f).join("SKILL.md"), format!("---\nname: {n}\ndescription: d\n---\nbody {n}")).unwrap();
        }
        std::fs::write(root.join("a/extra.md"), "x").unwrap();
        assert_eq!(import(&[root.clone()], &dir()), vec!["alpha", "beta"]);
        assert!(dir().join("a/extra.md").exists());
        assert!(import(&[root], &dir()).is_empty(), "second import adds nothing");
        let l = list();
        assert_eq!(l.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["alpha", "beta"]);
        assert!(note(&l[0]).unwrap().contains("# Skill: alpha") && note(&l[0]).unwrap().contains("body alpha"));
    }
}
