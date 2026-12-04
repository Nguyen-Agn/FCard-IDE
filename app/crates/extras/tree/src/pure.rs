//! Pure helpers: no GPUI, no I/O.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use fcard_io::watch::FsChange;

/// A name typed by the user for a new or renamed entry.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

/// Lucide icon path for a file by extension.
pub fn file_icon(name: &str) -> &'static str {
    let ext = Path::new(name).extension().and_then(|e| e.to_str());
    match ext.map(str::to_ascii_lowercase).as_deref() {
        Some("java" | "rs" | "js" | "ts" | "py") => "icons/file-code.svg",
        Some("md" | "txt") => "icons/file-text.svg",
        Some("json") => "icons/file-braces.svg",
        Some("toml" | "yaml" | "yml") => "icons/file-cog.svg",
        _ => "icons/file.svg",
    }
}

/// One column of the tree's guide lines, left of a row's label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guide {
    /// `│`: an ancestor has more siblings below.
    Pass,
    /// Nothing: that ancestor was the last of its siblings.
    Blank,
    /// `├`: this row has more siblings below.
    Tee,
    /// `└`: this row is the last of its siblings.
    Last,
}

/// Guides of an entry and the prefix its children start from. `prefix` is the parent's child
/// prefix; top-level entries (`top`) get no guides.
pub fn guides(prefix: &[Guide], top: bool, last: bool) -> (Vec<Guide>, Vec<Guide>) {
    if top {
        return (Vec::new(), Vec::new());
    }
    let with = |g: Guide| prefix.iter().copied().chain([g]).collect();
    let (own, child) = if last {
        (Guide::Last, Guide::Blank)
    } else {
        (Guide::Tee, Guide::Pass)
    };
    (with(own), with(child))
}

/// Which shown directories must be re-read after a batch of changes (F7).
/// `shown` says whether a directory is the root or expanded.
pub fn affected_dirs(
    changes: &[FsChange],
    all_shown: impl Fn() -> Vec<PathBuf>,
    shown: impl Fn(&Path) -> bool,
) -> BTreeSet<PathBuf> {
    let mut out = BTreeSet::new();
    for change in changes {
        match change {
            FsChange::Rescan => return all_shown().into_iter().collect(),
            FsChange::Created(p) | FsChange::Removed(p) => {
                if let Some(parent) = p.parent().filter(|d| shown(d)) {
                    out.insert(parent.to_path_buf());
                }
            }
            FsChange::Modified(_) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_by_extension() {
        assert_eq!(file_icon("A.java"), "icons/file-code.svg");
        assert_eq!(file_icon("a.MD"), "icons/file-text.svg");
        assert_eq!(file_icon("a.json"), "icons/file-braces.svg");
        assert_eq!(file_icon("a.yml"), "icons/file-cog.svg");
        assert_eq!(file_icon("Makefile"), "icons/file.svg");
    }

    #[test]
    fn guides_nest() {
        assert_eq!(guides(&[], true, false), (vec![], vec![]));
        let (row, child) = guides(&[], false, false);
        assert_eq!((row, child.clone()), (vec![Guide::Tee], vec![Guide::Pass]));
        let (row, child) = guides(&child, false, true);
        assert_eq!(row, [Guide::Pass, Guide::Last]);
        assert_eq!(child, [Guide::Pass, Guide::Blank]);
    }

    #[test]
    fn names() {
        assert!(valid_name("a.rs"));
        for bad in ["", ".", "..", "a/b", "a\0"] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn only_shown_parents_of_created_or_removed() {
        let shown = |p: &Path| p == Path::new("/r") || p == Path::new("/r/open");
        let all = || vec![PathBuf::from("/r"), PathBuf::from("/r/open")];
        let batch = [
            FsChange::Created("/r/open/x".into()),
            FsChange::Removed("/r/closed/y".into()),
            FsChange::Modified("/r/z".into()),
            FsChange::Created("/r/deep/er/q".into()),
        ];
        let got = affected_dirs(&batch, all, shown);
        assert_eq!(
            got.into_iter().collect::<Vec<_>>(),
            [PathBuf::from("/r/open")]
        );
        let rescan = affected_dirs(&[FsChange::Rescan], all, shown);
        assert_eq!(rescan.len(), 2);
    }
}
