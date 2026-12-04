//! Find a file in the project by the tail of its path (stack-trace links, design 7.6).

use std::path::{Path, PathBuf};

use crate::fs;

/// First file under `root` whose path ends with `suffix` (e.g. `com/acme/Account.java`).
/// Skips names in `exclude`; never follows symlinks. Run on the background executor.
pub fn find_suffix(root: &Path, suffix: &Path, exclude: &[String]) -> Option<PathBuf> {
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for e in fs::list_dir(&dir, exclude).unwrap_or_default() {
            if e.is_dir {
                todo.push(e.path);
            } else if e.path.ends_with(suffix) {
                return Some(e.path);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_whole_components_only() {
        let dir = tempfile::tempdir().expect("tmp");
        let pkg = dir.path().join("src/main/java/com/acme");
        std::fs::create_dir_all(&pkg).expect("mkdir");
        std::fs::write(pkg.join("Account.java"), "").expect("write");
        std::fs::write(pkg.join("MyAccount.java"), "").expect("write");
        let hit = find_suffix(dir.path(), Path::new("com/acme/Account.java"), &[]);
        assert_eq!(hit, Some(pkg.join("Account.java")));
        assert_eq!(
            find_suffix(dir.path(), Path::new("acme/ccount.java"), &[]),
            None
        );
    }
}
