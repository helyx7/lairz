//! Where the app keeps its files. One place to change for a rename.
use std::path::{Path, PathBuf};

/// Folder name under ~/.config and ~/.local/share.
pub const APP_DIR: &str = "lairz";
/// Folder used before the LairZ rename (migrated once, then left alone).
pub const OLD_DIR: &str = "zoko57";

pub fn config_dir() -> PathBuf {
    #[cfg(test)]
    if let Some(r) = test_root() {
        return r.join("config");
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join(APP_DIR)
}

pub fn data_dir() -> PathBuf {
    #[cfg(test)]
    if let Some(r) = test_root() {
        return r.join("data");
    }
    let home = dirs::home_dir().unwrap_or_else(|| ".".into());
    dirs::data_dir().unwrap_or_else(|| home.join(".local/share")).join(APP_DIR)
}

pub fn profiles_dir() -> PathBuf {
    config_dir().join("profiles")
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type()?.is_dir() {
            copy_tree(&src, &dst)?;
        } else if e.file_type()?.is_file() {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// Copy folder `old` to `new` unless `new` already exists. True if copied.
fn migrate_dir(old: &Path, new: &Path) -> bool {
    if new.exists() || !old.is_dir() {
        return false;
    }
    copy_tree(old, new).is_ok()
}

/// Rename migration: the first time LairZ starts, copy ~/.config/zoko57 to
/// ~/.config/lairz (and ~/.local/share/zoko57 to ~/.local/share/lairz).
/// The old folders are kept. True if this was an upgrade from Zoko57.
pub fn migrate_old() -> bool {
    let sibling = |p: PathBuf| p.parent().map(|d| d.join(OLD_DIR));
    let cfg = config_dir();
    let Some(old_cfg) = sibling(cfg.clone()) else { return false };
    let migrated = migrate_dir(&old_cfg, &cfg);
    if migrated {
        let data = data_dir();
        if let Some(old_data) = sibling(data.clone()) {
            migrate_dir(&old_data, &data);
        }
    }
    migrated
}

// Tests run in parallel threads: each gets its own fake home via a
// thread-local root, so no test ever touches the real ~/.config.
#[cfg(test)]
thread_local! {
    static TEST_ROOT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn test_root() -> Option<PathBuf> {
    TEST_ROOT.with(|r| r.borrow().clone())
}

/// Give this test thread a fresh empty root folder.
#[cfg(test)]
pub fn use_test_root(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lairz-test-{}-{}-{}", std::process::id(), tag, N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    TEST_ROOT.with(|r| *r.borrow_mut() = Some(dir.clone()));
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_old_folder_once() {
        // in tests config_dir() is <root>/config, so its sibling is <root>/zoko57
        let root = use_test_root("migrate");
        let old = root.join(OLD_DIR);
        std::fs::create_dir_all(old.join("profiles/zoko57")).unwrap();
        std::fs::write(old.join("config.toml"), "effort = \"high\"\n").unwrap();
        std::fs::write(old.join("profiles/zoko57/profile.toml"), "name = \"X\"\n").unwrap();
        assert!(migrate_old());
        assert!(config_dir().join("config.toml").is_file());
        assert!(config_dir().join("profiles/zoko57/profile.toml").is_file());
        assert!(old.join("config.toml").is_file()); // original kept
        assert!(!migrate_old()); // only once
    }

    #[test]
    fn no_old_folder_no_migration() {
        use_test_root("nomigrate");
        assert!(!migrate_old());
        assert!(!config_dir().exists());
    }
}
