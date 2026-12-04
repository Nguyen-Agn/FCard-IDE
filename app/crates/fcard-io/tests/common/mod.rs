//! Run a test body in a child process with XDG_* pointed at a tempdir (setting env in-process is unsafe).

use std::path::Path;
use std::process::Command;

pub fn with_xdg(test_name: &str, body: impl FnOnce(&Path)) {
    if let Ok(root) = std::env::var("FCARD_TEST_ROOT") {
        body(Path::new(&root));
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    let out = Command::new(std::env::current_exe().unwrap())
        .args([test_name, "--exact", "--nocapture", "--test-threads=1"])
        .env("FCARD_TEST_ROOT", r)
        .env("HOME", r)
        .env("XDG_CONFIG_HOME", r.join("config"))
        .env("XDG_STATE_HOME", r.join("state"))
        .env("XDG_CACHE_HOME", r.join("cache"))
        .env("XDG_DATA_HOME", r.join("data"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "child failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
