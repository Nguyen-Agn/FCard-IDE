//! Recursive file watching with 100 ms batching.

use notify::{EventKind, RecursiveMode, Watcher as _};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FsChange {
    Created(PathBuf),
    Modified(PathBuf),
    Removed(PathBuf),
    Rescan,
}

/// Dropping it stops watching.
pub struct Watcher {
    _inner: notify::RecommendedWatcher,
}

fn ignored(path: &Path, root: &Path, exclude: &[String]) -> bool {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let names: Vec<&OsStr> = rel
        .components()
        .map(std::path::Component::as_os_str)
        .collect();
    names
        .iter()
        .any(|n| exclude.iter().any(|x| OsStr::new(x) == *n))
        || names
            .windows(2)
            .any(|w| matches!(w, [a, b] if *a == ".git" && *b == "objects"))
}

fn convert(res: notify::Result<notify::Event>, root: &Path, exclude: &[String]) -> Vec<FsChange> {
    let Ok(ev) = res else {
        return vec![FsChange::Rescan];
    };
    if ev.need_rescan() {
        return vec![FsChange::Rescan];
    }
    let make: fn(PathBuf) -> FsChange = match ev.kind {
        EventKind::Create(_) => FsChange::Created,
        EventKind::Modify(_) => FsChange::Modified,
        EventKind::Remove(_) => FsChange::Removed,
        _ => return vec![],
    };
    ev.paths
        .into_iter()
        .filter(|p| !ignored(p, root, exclude))
        .map(make)
        .collect()
}

fn batch_loop(rx: &mpsc::Receiver<Vec<FsChange>>, on_batch: &impl Fn(Vec<FsChange>)) {
    while let Ok(first) = rx.recv() {
        let mut all = first;
        let deadline = Instant::now() + WINDOW;
        while let Ok(more) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            all.extend(more);
        }
        let mut seen = HashSet::new();
        all.retain(|c| seen.insert(c.clone()));
        if !all.is_empty() {
            on_batch(all);
        }
    }
}

pub fn watch(
    root: &Path,
    exclude: Vec<String>,
    on_batch: impl Fn(Vec<FsChange>) + Send + 'static,
) -> io::Result<Watcher> {
    let (tx, rx) = mpsc::channel();
    let root_owned = root.to_path_buf();
    let mut inner = notify::recommended_watcher(move |res| {
        let changes = convert(res, &root_owned, &exclude);
        if !changes.is_empty() {
            let _ = tx.send(changes);
        }
    })
    .map_err(io::Error::other)?;
    inner
        .watch(root, RecursiveMode::Recursive)
        .map_err(io::Error::other)?;
    std::thread::Builder::new()
        .name("fcard-watch".into())
        .spawn(move || batch_loop(&rx, &on_batch))?;
    Ok(Watcher { _inner: inner })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn batches_and_ignores_excluded() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("target")).unwrap();
        fs::create_dir_all(root.join(".git/objects")).unwrap();
        let (tx, rx) = mpsc::channel();
        let _w = watch(&root, vec!["target".into()], move |b| {
            let _ = tx.send(b);
        })
        .unwrap();
        fs::write(root.join("target/x.class"), "x").unwrap();
        fs::write(root.join(".git/objects/o"), "x").unwrap();
        for i in 0..20 {
            fs::write(root.join(format!("f{i}.txt")), "x").unwrap();
        }
        let first = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let created = first
            .iter()
            .filter(|c| matches!(c, FsChange::Created(_)))
            .count();
        assert_eq!(created, 20, "{first:?}");
        let all_paths = |b: &[FsChange]| {
            b.iter().all(|c| matches!(c, FsChange::Created(p) | FsChange::Modified(p) if p.starts_with(&root) && !p.to_string_lossy().contains("target") && !p.to_string_lossy().contains("objects")))
        };
        assert!(all_paths(&first), "{first:?}");
        assert!(
            rx.recv_timeout(Duration::from_millis(400)).is_err(),
            "second batch"
        );
    }
}
