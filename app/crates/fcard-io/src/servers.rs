//! Where the language servers live.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// Where `go install`, `dotnet tool` and `gem install` put programs, often not on `PATH`.
fn tool_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![home.join("go/bin"), home.join(".dotnet/tools")];
    let gems = std::fs::read_dir(home.join(".local/share/gem/ruby"));
    dirs.extend(
        gems.into_iter()
            .flatten()
            .flatten()
            .map(|version| version.path().join("bin")),
    );
    dirs
}

/// `name` from `PATH`, else from a tool folder, run in `root`. Blocking: call it off the main
/// thread.
pub fn command(name: &str, root: &Path) -> Command {
    let on_path = std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()));
    let tool = std::env::var_os("HOME").filter(|_| !on_path).and_then(|h| {
        tool_dirs(Path::new(&h))
            .into_iter()
            .map(|d| d.join(name))
            .find(|p| p.is_file())
    });
    let mut cmd = tool.map_or_else(|| Command::new(name), Command::new);
    cmd.current_dir(root);
    cmd
}
