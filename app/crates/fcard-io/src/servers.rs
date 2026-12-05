//! Where the language servers of Go and Rust live.

use std::{path::Path, process::Command};

/// `name` from `PATH`, else from `~/go/bin` (where `go install` puts it), run in `root`.
pub fn command(name: &str, root: &Path) -> Command {
    let on_path = std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()));
    let go = std::env::var_os("HOME")
        .map(|h| Path::new(&h).join("go/bin").join(name))
        .filter(|p| !on_path && p.is_file());
    let mut cmd = go.map_or_else(|| Command::new(name), Command::new);
    cmd.current_dir(root);
    cmd
}
