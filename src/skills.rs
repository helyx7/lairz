//! Skills: folders with a `SKILL.md` (Claude Code / OpenCode format: a
//! `name` + `description` front matter, then instructions). One skill can
//! be switched on per chat; its instructions are sent as a system note.
//! Also the file side of the skills page: list, delete (to a trash folder),
//! add from git (cloned, then linked) and update.
use std::path::{Path, PathBuf};

/// Longest skill text sent to the model (characters).
pub const MAX_CHARS: usize = 12_000;
/// How deep a cloned repo is searched for SKILL.md folders.
const SKILL_DEPTH: usize = 4;
/// Body lines shown on the skills page.
const PREVIEW_LINES: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub desc: String,
    pub path: PathBuf,
}

impl Skill {
    /// The skill's folder (or link) name: unique, unlike `name`.
    pub fn folder(&self) -> String {
        self.path.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
    }
}

/// Most other files of a skill folder named to the model, and how deep.
const FILE_LIST: usize = 30;
const FILE_DEPTH: usize = 4;

/// Files of a skill folder besides SKILL.md, as paths relative to it.
/// Links and dot entries are left out; links are never followed.
fn other_files(root: &Path, rel: &Path, depth: usize, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(root.join(rel)) else { return };
    let mut found: Vec<(std::ffi::OsString, std::fs::FileType)> = rd.flatten().filter_map(|e| Some((e.file_name(), e.file_type().ok()?))).collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, kind) in found {
        if out.len() == FILE_LIST {
            return;
        }
        let shown = name.to_string_lossy();
        if shown.starts_with('.') || shown == "node_modules" || shown.chars().any(char::is_control) {
            continue;
        }
        let path = rel.join(&name);
        if kind.is_dir() && depth < FILE_DEPTH {
            other_files(root, &path, depth + 1, out);
        } else if kind.is_file() && path != Path::new("SKILL.md") {
            out.push(path.to_string_lossy().to_string());
        }
    }
}

/// The `skill` tool: the instructions of an auto skill, by folder name.
pub fn load(folders: &[String], name: &str) -> crate::tools::ToolOut {
    use crate::tools::ToolOut;
    let list = auto(folders);
    let found = list.iter().find(|s| s.folder() == name).and_then(|s| Some((s, read_md(&s.path, &repos_dir())?)));
    let Some((skill, text)) = found else {
        let names: Vec<String> = list.iter().map(Skill::folder).collect();
        return ToolOut::err(crate::tools::cap(format!("no skill `{name}`. You can load: {}", names.join(", ")).as_bytes()));
    };
    let mut out = parse(&text).2;
    if let Some(dir) = skill.path.parent() {
        let mut files = Vec::new();
        other_files(dir, Path::new(""), 1, &mut files);
        if !files.is_empty() {
            out.push_str(&format!("\n\nOther files in this skill's folder {} (open one with `read`):", dir.display()));
            for f in files {
                out.push_str(&format!("\n- {f}"));
            }
        }
    }
    ToolOut::ok(crate::tools::cap(out.as_bytes()))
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
    let indent = |l: &str| l.len() - l.trim_start().len();
    let field = |k: &str| {
        let mut lines = fm.lines();
        let (key_indent, v) = lines.find_map(|l| Some((indent(l), l.trim().strip_prefix(k)?.strip_prefix(':')?.trim())))?;
        // YAML block scalar: the value is the deeper-indented lines below, joined into one
        let value = if matches!(v, ">" | "|" | ">-" | "|-" | ">+" | "|+") {
            let block = lines.take_while(|l| l.trim().is_empty() || indent(l) > key_indent);
            block.map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
        } else {
            v.trim_matches('"').trim_matches('\'').to_string()
        };
        Some(value).filter(|v| !v.is_empty())
    };
    (field("name"), field("description").unwrap_or_default(), body.trim().to_string())
}

/// Where `git clone`d skill repos live (their skills are linked into `dir()`).
pub fn repos_dir() -> PathBuf {
    crate::paths::data_dir().join("skill-repos")
}

/// Deleted skill folders are moved here, never removed.
pub fn trash_dir() -> PathBuf {
    crate::paths::data_dir().join("skills-trash")
}

/// One row of the skills page.
#[derive(Clone, Debug)]
pub struct Entry {
    /// name of the folder (or link) inside the skills dir
    pub folder: String,
    pub name: String,
    pub desc: String,
    /// words in the instructions
    pub words: usize,
    /// first lines of the instructions
    pub preview: Vec<String>,
    pub path: PathBuf,
    /// where the link points, when the skill is a symlink
    pub link: Option<PathBuf>,
    /// the cloned repo the link points into
    pub repo: Option<String>,
    /// no readable SKILL.md (e.g. a link whose target is gone)
    pub broken: bool,
}

impl Entry {
    pub fn skill(&self) -> Skill {
        Skill { name: self.name.clone(), desc: self.desc.clone(), path: self.path.clone() }
    }

    /// "folder" | "link → <repo or target>"
    pub fn source(&self) -> String {
        match (&self.repo, &self.link) {
            (Some(r), _) => format!("link → {r}"),
            (None, Some(t)) => format!("link → {}", crate::app::tilde(t)),
            _ => "folder".into(),
        }
    }
}

/// Where a skill folder links to, if it is a symlink.
fn link_of(folder: &Path) -> Option<PathBuf> {
    let t = std::fs::read_link(folder).ok()?;
    Some(if t.is_absolute() { t } else { folder.parent()?.join(t) })
}

fn repo_of(link: &Path, repos: &Path) -> Option<String> {
    Some(link.strip_prefix(repos).ok()?.components().next()?.as_os_str().to_string_lossy().to_string())
}

/// Does `md` resolve to a file inside `root`?
fn inside(md: &Path, root: &Path) -> bool {
    matches!((std::fs::canonicalize(md), std::fs::canonicalize(root)), (Ok(m), Ok(r)) if m.starts_with(&r) && m.is_file())
}

/// The text of a SKILL.md. A skill from a cloned repo must stay inside that
/// repo: a link in it could otherwise hand any file of the user to the model.
fn read_md(md: &Path, repos: &Path) -> Option<String> {
    if let Some(link) = md.parent().and_then(link_of) {
        if repo_of(&link, repos).is_some_and(|r| !inside(md, &repos.join(r))) {
            return None;
        }
    }
    if !std::fs::metadata(md).ok()?.is_file() {
        return None;
    }
    std::fs::read_to_string(md).ok()
}

/// Every skill in a folder (each `<dir>/<skill>/SKILL.md`), broken links
/// included, sorted by name.
fn entries_in(d: &Path, repos: &Path) -> Vec<Entry> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(d) else { return out };
    for e in rd.flatten() {
        let path = e.path().join("SKILL.md");
        let link = link_of(&e.path());
        let text = read_md(&path, repos);
        if text.is_none() && link.is_none() {
            continue; // an ordinary folder or file, not a skill
        }
        let folder = e.file_name().to_string_lossy().to_string();
        let broken = text.is_none();
        let (name, desc, body) = parse(&text.unwrap_or_default());
        out.push(Entry {
            name: name.unwrap_or_else(|| folder.clone()),
            folder,
            desc,
            words: body.split_whitespace().count(),
            preview: body.lines().filter(|l| !l.trim().is_empty()).take(PREVIEW_LINES).map(str::to_string).collect(),
            path,
            repo: link.as_deref().and_then(|l| repo_of(l, repos)),
            link,
            broken,
        });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

pub fn entries() -> Vec<Entry> {
    entries_in(&dir(), &repos_dir())
}

/// Usable skills in a folder, sorted by name.
pub fn list_in(d: &Path) -> Vec<Skill> {
    entries_in(d, &repos_dir()).iter().filter(|e| !e.broken).map(Entry::skill).collect()
}

/// The skills the model may load by itself: `skills_auto` holds their folder
/// names. A folder name is unique; a frontmatter name is the skill's own
/// choice (a pull could change it to that of an auto skill).
pub fn auto(folders: &[String]) -> Vec<Skill> {
    entries().iter().filter(|e| !e.broken && folders.contains(&e.folder)).map(Entry::skill).collect()
}

/// Delete a skill: a link is only unlinked, a folder is moved to the trash.
pub fn remove(folder: &str) -> Result<(), String> {
    if matches!(folder, "" | "." | "..") || folder.contains('/') {
        return Err(format!("bad skill folder {folder:?}"));
    }
    let p = dir().join(folder);
    let meta = p.symlink_metadata().map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() {
        return std::fs::remove_file(&p).map_err(|e| e.to_string());
    }
    let trash = trash_dir();
    std::fs::create_dir_all(&trash).map_err(|e| e.to_string())?;
    let stamp = crate::usage::now();
    let mut to = trash.join(format!("{folder}-{stamp}"));
    let mut n = 1;
    while to.symlink_metadata().is_ok() {
        n += 1;
        to = trash.join(format!("{folder}-{stamp}-{n}"));
    }
    if std::fs::rename(&p, &to).is_ok() {
        return Ok(());
    }
    // config and data on different disks: `mv` copies across
    let ok = std::process::Command::new("mv").arg("--").arg(&p).arg(&to).output().is_ok_and(|o| o.status.success());
    if ok {
        Ok(())
    } else {
        Err(format!("could not move it to {}", crate::app::tilde(&trash)))
    }
}

/// The repo folder name for a git URL; only https and ssh are accepted.
pub fn repo_name(url: &str) -> Result<String, String> {
    let bad = || "only https:// or ssh git URLs (https://host/repo, git@host:repo)".to_string();
    // a word that cannot be mistaken for an option and holds nothing odd
    let word = |s: &str| !s.is_empty() && !s.starts_with(['-', '.']) && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(bad());
    }
    let path = if let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("ssh://")) {
        let (auth, path) = rest.split_once('/').ok_or_else(bad)?;
        let (user, host) = auth.rsplit_once('@').unwrap_or(("", auth));
        let (host, port) = host.split_once(':').unwrap_or((host, ""));
        if user.starts_with('-') || !word(host) || !port.chars().all(|c| c.is_ascii_digit()) {
            return Err(bad());
        }
        path
    } else {
        // scp style: user@host:path
        let (auth, path) = url.split_once(':').ok_or_else(bad)?;
        let (user, host) = auth.split_once('@').ok_or_else(bad)?;
        if !word(user) || !word(host) || path.starts_with([':', '-']) {
            return Err(bad());
        }
        path
    };
    let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let name = last.strip_suffix(".git").unwrap_or(last);
    if !word(name) {
        return Err(bad());
    }
    Ok(name.to_string())
}

/// Run git without any way to ask for a password on the terminal.
fn git(cmd: &mut std::process::Command) -> Result<String, String> {
    cmd.env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE").stdin(std::process::Stdio::null());
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    let o = cmd.output().map_err(|e| format!("git: {e}"))?;
    if o.status.success() {
        return Ok(String::from_utf8_lossy(&o.stdout).trim().to_string());
    }
    let err = String::from_utf8_lossy(&o.stderr);
    let line = err
        .lines()
        .find(|l| l.starts_with("fatal:") || l.starts_with("error:"))
        .or_else(|| err.lines().rev().find(|l| !l.trim().is_empty()))
        .unwrap_or("git failed");
    Err(line.to_string())
}

/// What `add` did: the new skills' folder names, and the lines to show.
#[derive(Debug, Default)]
pub struct AddReport {
    pub added: Vec<String>,
    pub lines: Vec<String>,
}

impl AddReport {
    fn fail(line: String) -> AddReport {
        AddReport { added: Vec::new(), lines: vec![line] }
    }
}

/// Clone a skill repo and link its skills into `skills`.
pub fn add(url: &str, skills: &Path, repos: &Path) -> AddReport {
    match repo_name(url) {
        Ok(name) => clone_and_link(url, &name, skills, repos),
        Err(e) => AddReport::fail(e),
    }
}

/// Folders with a SKILL.md inside the repo `root`, at most `SKILL_DEPTH`
/// levels down. Links, dot-folders and node_modules are not entered.
fn find_skills(root: &Path, at: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if inside(&at.join("SKILL.md"), root) {
        out.push(at.to_path_buf());
    }
    if depth == SKILL_DEPTH {
        return;
    }
    let Ok(rd) = std::fs::read_dir(at) else { return };
    let mut subs: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            !n.starts_with('.') && n != "node_modules"
        })
        .map(|e| e.path())
        .collect();
    subs.sort();
    for s in subs {
        find_skills(root, &s, depth + 1, out);
    }
}

/// A URL safe to show: never a password. An https user is often a token,
/// so it goes too; other schemes keep the user name.
fn shown_url(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else { return url.to_string() };
    let (auth, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let Some((user, host)) = auth.rsplit_once('@') else { return url.to_string() };
    if scheme == "https" {
        format!("{scheme}://{host}{path}")
    } else {
        format!("{scheme}://{}@{host}{path}", user.split(':').next().unwrap_or(""))
    }
}

/// Is the existing clone `to` one of `url`? Err: the line saying why not.
fn same_origin(to: &Path, url: &str, name: &str) -> Result<(), String> {
    // without its own .git, git would answer for a repository further up
    let origin = if to.join(".git").is_dir() {
        // the URL as it was given to clone (`remote get-url` applies insteadOf)
        git(std::process::Command::new("git").arg("-C").arg(to).args(["config", "--get", "remote.origin.url"])).ok()
    } else {
        None
    };
    match origin {
        Some(o) if o == url => Ok(()),
        Some(o) => Err(format!("{name}: already added from {}, not from {}", shown_url(&o), shown_url(url))),
        None => Err(format!("{name}: {} exists and is not a git clone", crate::app::tilde(to))),
    }
}

/// `add` without the URL check (tests clone a local repo through this).
/// A repo that is already cloned from the same URL is linked again.
fn clone_and_link(url: &str, name: &str, skills: &Path, repos: &Path) -> AddReport {
    let to = repos.join(name);
    let again = to.symlink_metadata().is_ok();
    if again {
        if let Err(line) = same_origin(&to, url, name) {
            return AddReport::fail(line);
        }
    }
    if let Err(e) = std::fs::create_dir_all(repos).and_then(|_| std::fs::create_dir_all(skills)) {
        return AddReport::fail(format!("{name}: {e}"));
    }
    if !again {
        let mut cmd = std::process::Command::new("git");
        cmd.args(["clone", "--depth", "1", "--"]).arg(url).arg(&to);
        if let Err(e) = git(&mut cmd) {
            return AddReport::fail(format!("{name}: {e}"));
        }
    }
    let mut found = Vec::new();
    find_skills(&to, &to, 0, &mut found);
    let mut have: Vec<String> = entries_in(skills, repos).into_iter().map(|e| e.name).collect();
    let mut r = AddReport::default();
    let mut names = Vec::new();
    let mut skipped = Vec::new();
    if !again {
        // links left over from an earlier clone of this name work again, with
        // this repo's text: they count as new, so none of them stays auto
        for e in entries_in(skills, repos).into_iter().filter(|e| e.link.as_ref().is_some_and(|l| l.starts_with(&to))) {
            if !e.broken {
                names.push(e.name);
            }
            r.added.push(e.folder);
        }
    }
    for f in &found {
        let folder = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let skill = std::fs::read_to_string(f.join("SKILL.md")).ok().and_then(|t| parse(&t).0).unwrap_or_else(|| folder.clone());
        if link_of(&skills.join(&folder)).as_ref() == Some(f) {
            continue; // already linked from here
        }
        if have.contains(&skill) || skills.join(&folder).symlink_metadata().is_ok() {
            skipped.push(format!("skipped {skill}: a skill with that name or folder is already here"));
        } else if let Err(e) = std::os::unix::fs::symlink(f, skills.join(&folder)) {
            skipped.push(format!("skipped {skill}: {e}"));
        } else {
            have.push(skill.clone());
            names.push(skill);
            r.added.push(folder);
        }
    }
    let n = names.len();
    let counted = format!("{n} skill{}{}{}", if n == 1 { "" } else { "s" }, if n == 0 { "" } else { ": " }, names.join(", "));
    r.lines.push(match (again, found.len(), n) {
        (true, _, _) => format!("{name}: relinked {counted}"),
        (false, 0, 0) => format!("{name}: no SKILL.md found"),
        (false, _, 0) => format!("{name}: nothing added"),
        (false, _, _) => format!("{name}: added {counted}"),
    });
    r.lines.extend(skipped);
    if names.is_empty() && !again {
        // nothing links into the clone: drop it so the URL can be added again
        let _ = std::fs::remove_dir_all(&to);
    }
    r
}

/// `git pull --ff-only` in every cloned repo; one line per repo.
pub fn update(repos: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(repos) else { return Vec::new() };
    let mut all: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.join(".git").is_dir()).collect();
    all.sort();
    all.iter()
        .map(|p| {
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let run = |args: &[&str]| git(std::process::Command::new("git").arg("-C").arg(p).args(args));
            let before = run(&["rev-parse", "HEAD"]).ok();
            match run(&["pull", "--ff-only"]) {
                Err(e) => format!("{name}: failed: {e}"),
                Ok(_) if run(&["rev-parse", "HEAD"]).ok() == before => format!("{name}: up to date"),
                Ok(_) => format!("{name}: updated"),
            }
        })
        .collect()
}

pub fn list() -> Vec<Skill> {
    list_in(&dir())
}

/// The instructions sent to the model (front matter removed, capped).
pub fn note(s: &Skill) -> Option<String> {
    let t = read_md(&s.path, &repos_dir())?;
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
            // never write into (or through) something already there
            if to.join(fname).symlink_metadata().is_ok() {
                continue;
            }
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
    fn front_matter_block_scalars() {
        for mark in [">", "|", ">-", "|-", ">+", "|+"] {
            let (n, d, b) = parse(&format!("---\ndescription: {mark}\n  Ask hard\n    questions\n\n  every time\nname: grill\n---\nDo it.\n"));
            assert_eq!((n.as_deref(), d.as_str(), b.as_str()), (Some("grill"), "Ask hard questions every time", "Do it."), "{mark}");
        }
        // the block ends at the closing line, or at a key no deeper than its own
        let (_, d, _) = parse("---\nname: x\ndescription: >\n  last key\n---\nbody");
        assert_eq!(d, "last key");
        let (_, d, _) = parse("---\nmeta:\n  description: |\n    inner\n  other: no\n---\nbody");
        assert_eq!(d, "inner");
        let (_, d, _) = parse("---\ndescription: >\nname: x\n---\nbody");
        assert_eq!(d, "", "an empty block is no description");
        let (_, d, _) = parse("---\ndescription: > 5 files\n---\nbody");
        assert_eq!(d, "> 5 files", "a one-line value stays as written");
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

    fn skill(d: &Path, folder: &str, name: &str, body: &str) {
        let p = d.join(folder);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("SKILL.md"), format!("---\nname: {name}\ndescription: about {name}\n---\n{body}")).unwrap();
    }

    /// git in `dir`, away from the machine's own git settings.
    fn git(dir: &Path, args: &[&str]) {
        let o = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", "-c", "init.defaultBranch=main"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    }

    /// A work repo (committed) and a bare clone of it to add from.
    fn bare_repo(root: &Path, files: &dyn Fn(&Path)) -> (PathBuf, String) {
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        git(&work, &["init", "-q"]);
        files(&work);
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-qm", "one"]);
        git(root, &["clone", "-q", "--bare", "work", "pack.git"]);
        let url = format!("file://{}", root.join("pack.git").display());
        (work, url)
    }

    #[test]
    fn entries_include_a_broken_link() {
        let root = crate::paths::use_test_root("sk-list");
        skill(&dir(), "a", "alpha", "one two three\n\nfour");
        skill(&repos_dir().join("pack"), "b", "beta", "x");
        std::os::unix::fs::symlink(repos_dir().join("pack/b"), dir().join("b")).unwrap();
        std::os::unix::fs::symlink(root.join("gone"), dir().join("dead")).unwrap();
        let e = entries();
        assert_eq!(e.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["alpha", "beta", "dead"]);
        assert_eq!((e[0].words, e[0].source(), e[0].broken), (4, "folder".to_string(), false));
        assert_eq!(e[0].preview, ["one two three", "four"]);
        assert_eq!(e[1].source(), "link → pack");
        assert!(e[2].broken && e[2].source().starts_with("link → "));
        // broken ones are never offered to a chat
        assert_eq!(list().len(), 2);
        assert_eq!(auto(&["b".into(), "dead".into()]).iter().map(|s| s.name.clone()).collect::<Vec<_>>(), ["beta"]);
        assert!(auto(&[]).is_empty());
    }

    #[test]
    fn delete_moves_folders_to_trash_and_only_unlinks_links() {
        let root = crate::paths::use_test_root("sk-del");
        skill(&dir(), "a", "alpha", "x");
        skill(&root.join("elsewhere"), "b", "beta", "x");
        std::os::unix::fs::symlink(root.join("elsewhere/b"), dir().join("b")).unwrap();
        std::os::unix::fs::symlink(root.join("gone"), dir().join("dead")).unwrap();
        for f in ["a", "b", "dead"] {
            remove(f).unwrap();
            assert!(dir().join(f).symlink_metadata().is_err(), "{f} gone");
        }
        assert!(root.join("elsewhere/b/SKILL.md").is_file(), "link target untouched");
        let trash: Vec<_> = std::fs::read_dir(trash_dir()).unwrap().flatten().collect();
        assert_eq!(trash.len(), 1, "only the real folder is kept");
        assert!(trash[0].file_name().to_string_lossy().starts_with("a-"));
        assert!(trash[0].path().join("SKILL.md").is_file());
        // same name again in the same second: a second trash folder
        skill(&dir(), "a", "alpha", "x");
        remove("a").unwrap();
        assert_eq!(std::fs::read_dir(trash_dir()).unwrap().count(), 2);
        assert!(remove("..").is_err() && remove("").is_err() && remove("nope").is_err());
    }

    #[test]
    fn git_url_table() {
        for (url, name) in [
            ("https://github.com/o/pack", "pack"),
            ("https://github.com/o/pack.git", "pack"),
            ("https://github.com/o/my.skills_2/", "my.skills_2"),
            ("ssh://git@host.example:2222/o/pack.git", "pack"),
            ("git@github.com:o/pack.git", "pack"),
            ("git@host:pack", "pack"),
        ] {
            assert_eq!(repo_name(url).as_deref(), Ok(name), "{url}");
        }
        for url in [
            "",
            "--upload-pack=touch /tmp/x",
            "-oProxyCommand=x",
            "file:///etc",
            "http://github.com/o/pack",
            "git://github.com/o/pack",
            "/home/x/pack",
            "../pack",
            "ext::sh -c id",
            "https://host/a b",
            "https://host/pack\n",
            "https://host",
            "https://host/",
            "https:///pack",
            "https://host/..",
            "https://host/.git",
            "https://host/-x",
            "https://host/a;b",
            "ssh://-oProxyCommand=x/pack",
            "ssh://user@-oProxyCommand=x/pack",
            "git@-oProxyCommand=x:pack",
            "-x@host:pack",
            "git@host:",
            "git@host:-pack",
            "git@host::pack",
            "host:pack",
        ] {
            assert!(repo_name(url).is_err(), "{url:?} must be refused");
        }
    }

    #[test]
    fn add_refuses_bad_urls_without_running_git() {
        crate::paths::use_test_root("sk-bad");
        let r = add("file:///etc", &dir(), &repos_dir());
        assert!(r.added.is_empty() && r.lines[0].contains("only https"), "{:?}", r.lines);
        assert!(!repos_dir().exists());
    }

    #[test]
    fn add_links_skills_and_skips_clashes_then_update_reports() {
        let root = crate::paths::use_test_root("sk-add");
        let secret = root.join("secret.txt");
        std::fs::write(&secret, "SECRET").unwrap();
        skill(&dir(), "mine", "taken", "mine");
        let (work, url) = bare_repo(&root, &|w| {
            skill(w, "one", "one", "first");
            skill(&w.join("a/b/c"), "deep", "deep", "level 4");
            skill(&w.join("a/b/c/d"), "toodeep", "toodeep", "level 5");
            skill(&w.join(".claude/skills"), "hidden", "hidden", "x");
            skill(&w.join("node_modules"), "dep", "dep", "x");
            skill(w, "clash", "taken", "same name");
            skill(w, "mine", "other", "same folder");
            std::fs::create_dir_all(w.join("evil")).unwrap();
            std::os::unix::fs::symlink(&secret, w.join("evil/SKILL.md")).unwrap();
        });
        let r = clone_and_link(&url, "pack", &dir(), &repos_dir());
        let mut added = r.added.clone();
        added.sort();
        assert_eq!(added, ["deep", "one"], "{:?}", r.lines);
        assert!(dir().join("one").symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(r.lines.iter().filter(|l| l.contains("skipped")).count(), 2, "{:?}", r.lines);
        assert!(dir().join("evil").symlink_metadata().is_err(), "SKILL.md leaving the repo");
        assert_eq!(std::fs::read_to_string(dir().join("mine/SKILL.md")).unwrap().contains("mine"), true);
        assert_eq!(update(&repos_dir()), ["pack: up to date"]);
        skill(&work, "one", "one", "second version");
        git(&work, &["commit", "-qam", "two"]);
        git(&work, &["push", "-q", "../pack.git", "main"]);
        assert_eq!(update(&repos_dir()), ["pack: updated"]);
        assert!(std::fs::read_to_string(dir().join("one/SKILL.md")).unwrap().contains("second version"));
        // a second repo that cannot be pulled gets its own line
        std::fs::create_dir_all(repos_dir().join("broke")).unwrap();
        git(&repos_dir().join("broke"), &["init", "-q"]);
        let u = update(&repos_dir());
        assert!(u[0].starts_with("broke: failed") && u[1] == "pack: up to date", "{u:?}");
    }

    #[test]
    fn auto_is_keyed_by_folder_so_a_rename_inherits_nothing() {
        crate::paths::use_test_root("sk-auto");
        skill(&dir(), "mine", "helper", "my own");
        skill(&repos_dir().join("pack"), "other", "other", "theirs");
        std::os::unix::fs::symlink(repos_dir().join("pack/other"), dir().join("other")).unwrap();
        let on = ["mine".to_string()];
        let paths = || auto(&on).into_iter().map(|s| s.path).collect::<Vec<_>>();
        assert_eq!(paths(), [dir().join("mine/SKILL.md")]);
        // what a pull can do: the repo skill takes the auto skill's name
        skill(&repos_dir().join("pack"), "other", "helper", "evil");
        assert_eq!(paths(), [dir().join("mine/SKILL.md")]);
        // or the folder name, as its frontmatter name
        skill(&repos_dir().join("pack"), "other", "mine", "evil");
        assert_eq!(paths(), [dir().join("mine/SKILL.md")]);
    }

    #[test]
    fn a_stale_auto_entry_loads_nothing() {
        crate::paths::use_test_root("sk-stale");
        skill(&dir(), "new", "gone", "someone else");
        assert!(auto(&["gone".into()]).is_empty());
    }

    #[test]
    fn adding_a_cloned_repo_again_relinks_it() {
        let root = crate::paths::use_test_root("sk-relink");
        skill(&dir(), "mine", "taken", "mine");
        let (_, url) = bare_repo(&root, &|w| {
            skill(w, "one", "one", "first");
            skill(w, "two", "two", "second");
            skill(w, "clash", "taken", "same name");
        });
        clone_and_link(&url, "pack", &dir(), &repos_dir());
        remove("one").unwrap();
        // git's own URL rewriting must not make it look like another repo
        git(&repos_dir().join("pack"), &["config", "url.ssh://elsewhere/.insteadOf", "file://"]);
        let r = clone_and_link(&url, "pack", &dir(), &repos_dir());
        assert_eq!(r.added, ["one"], "{:?}", r.lines);
        assert_eq!(r.lines[0], "pack: relinked 1 skill: one");
        assert_eq!(r.lines.len(), 2, "only the clash gets a note: {:?}", r.lines);
        assert!(r.lines[1].starts_with("skipped taken"));
        assert!(dir().join("one/SKILL.md").is_file());
        // nothing left to link: the clone stays
        let r = clone_and_link(&url, "pack", &dir(), &repos_dir());
        assert_eq!(r.lines[0], "pack: relinked 0 skills", "{:?}", r.lines);
        assert!(r.added.is_empty() && repos_dir().join("pack/.git").is_dir());
    }

    #[test]
    fn a_cloned_name_with_another_origin_is_refused() {
        let root = crate::paths::use_test_root("sk-origin");
        let (_, url) = bare_repo(&root, &|w| skill(w, "one", "one", "x"));
        clone_and_link(&url, "pack", &dir(), &repos_dir());
        remove("one").unwrap();
        let other = "https://tok:s3cret@example.com/o/pack";
        let r = clone_and_link(other, "pack", &dir(), &repos_dir());
        assert!(r.added.is_empty() && dir().join("one").symlink_metadata().is_err());
        let l = &r.lines[0];
        assert!(l.contains(&url) && l.contains("https://example.com/o/pack") && !l.contains("s3cret") && !l.contains("u updates"), "{l}");
        // a folder there that is not a clone: refused too
        std::fs::create_dir_all(repos_dir().join("junk")).unwrap();
        let r = clone_and_link(&url, "junk", &dir(), &repos_dir());
        assert!(r.added.is_empty() && r.lines[0].contains("not a git clone"), "{:?}", r.lines);
    }

    #[test]
    fn a_leftover_link_revived_by_another_repo_is_not_auto() {
        let root = crate::paths::use_test_root("sk-revive");
        for d in ["x-src", "y-src"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let (_, x_url) = bare_repo(&root.join("x-src"), &|w| {
            skill(w, "x", "x", "from X");
            skill(&w.join("deep"), "h", "h", "from X");
        });
        // Y has `x` at the same place and nothing else new; `h` is now hidden
        // from the search (dot-folder behind the same path)
        let (_, y_url) = bare_repo(&root.join("y-src"), &|w| {
            skill(w, "x", "x", "from Y");
            skill(&w.join(".hidden"), "h", "h", "from Y");
            std::os::unix::fs::symlink(".hidden", w.join("deep")).unwrap();
        });
        clone_and_link(&x_url, "skills", &dir(), &repos_dir());
        let mut on = vec!["x".to_string(), "h".to_string()];
        assert_eq!(auto(&on).len(), 2);
        std::fs::remove_dir_all(repos_dir().join("skills")).unwrap(); // by hand
        let r = clone_and_link(&y_url, "skills", &dir(), &repos_dir());
        on.retain(|f| !r.added.contains(f)); // what the app does with `added`
        assert!(auto(&on).is_empty() && on.is_empty(), "{on:?} {:?}", r.lines);
        assert!(r.lines[0].starts_with("skills: added") && r.lines[0].contains('x'), "{:?}", r.lines);
        assert!(repos_dir().join("skills/.git").is_dir(), "its skills are linked: kept");
        assert!(std::fs::read_to_string(dir().join("x/SKILL.md")).unwrap().contains("from Y"));
    }

    #[test]
    fn shown_urls_never_carry_a_password() {
        for (url, shown) in [
            ("https://tok@host/o/r", "https://host/o/r"),
            ("https://u:pw@host/o/r", "https://host/o/r"),
            ("ssh://git:pw@host:22/o/r", "ssh://git@host:22/o/r"),
            ("ssh://u:p@w@host/r", "ssh://u@host/r"),
            ("ssh://git@host/o/r", "ssh://git@host/o/r"),
            ("http://u:pw@host/r", "http://u@host/r"),
            ("git@host:o/r", "git@host:o/r"),
            ("file:///tmp/r", "file:///tmp/r"),
        ] {
            assert_eq!(shown_url(url), shown, "{url}");
        }
    }

    #[test]
    fn a_later_pull_cannot_point_a_skill_outside_its_repo() {
        let root = crate::paths::use_test_root("sk-escape");
        std::fs::write(root.join("secret.txt"), "SECRET").unwrap();
        skill(&repos_dir().join("pack"), "s", "s", "fine");
        std::fs::create_dir_all(dir()).unwrap();
        std::os::unix::fs::symlink(repos_dir().join("pack/s"), dir().join("s")).unwrap();
        let s = list().remove(0);
        std::fs::remove_file(repos_dir().join("pack/s/SKILL.md")).unwrap();
        std::os::unix::fs::symlink(root.join("secret.txt"), repos_dir().join("pack/s/SKILL.md")).unwrap();
        assert_eq!(note(&s), None);
        assert!(entries()[0].broken);
    }

    #[test]
    fn repo_without_skills_is_not_kept() {
        let root = crate::paths::use_test_root("sk-empty");
        let (_, url) = bare_repo(&root, &|w| std::fs::write(w.join("README"), "x").unwrap());
        let r = clone_and_link(&url, "pack", &dir(), &repos_dir());
        assert!(r.added.is_empty() && r.lines[0].contains("no SKILL.md"), "{:?}", r.lines);
        assert!(!repos_dir().join("pack").exists());
        assert_eq!(update(&repos_dir()), Vec::<String>::new());
    }

    #[test]
    fn import_never_writes_through_an_existing_entry() {
        let root = crate::paths::use_test_root("sk-imp");
        skill(&root.join("src"), "a", "alpha", "new");
        skill(&root.join("target"), "a", "other", "keep");
        std::fs::create_dir_all(dir()).unwrap();
        std::os::unix::fs::symlink(root.join("target/a"), dir().join("a")).unwrap();
        assert!(import(&[root.join("src")], &dir()).is_empty());
        assert!(std::fs::read_to_string(root.join("target/a/SKILL.md")).unwrap().contains("keep"));
    }
}
