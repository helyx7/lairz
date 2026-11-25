//! Where the app keeps its files. One place to change for a rename.
use std::path::PathBuf;

/// Folder name under ~/.config and ~/.local/share.
pub const APP_DIR: &str = "zoko57";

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
