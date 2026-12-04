//! File listing and text search through ripgrep (blocking; run on the background executor).

use fcard_logic::rg::{self, Hit};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

fn rg_cmd(root: &Path) -> Command {
    let mut cmd = Command::new("rg");
    cmd.current_dir(root)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    cmd
}

/// Every file under `root` via `rg --files`, absolute and sorted.
pub fn list_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    let out = rg_cmd(root).arg("--files").output()?;
    let mut files: Vec<PathBuf> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| root.join(l))
        .collect();
    files.sort();
    Ok(files)
}

/// Fixed-string, smart-case search; stops at `limit` hits or when `cancel` is set.
pub fn grep(root: &Path, query: &str, limit: usize, cancel: &AtomicBool) -> io::Result<Vec<Hit>> {
    let mut hits = Vec::new();
    if limit == 0 || query.is_empty() {
        return Ok(hits);
    }
    let mut child = rg_cmd(root)
        .args([
            "--json",
            "-S",
            "-F",
            "--max-columns",
            "300",
            "--",
            query,
            ".",
        ])
        .spawn()?;
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let Some(mut h) = rg::parse_line(&line) else {
                continue;
            };
            h.path = root.join(&h.path);
            hits.push(h);
            if hits.len() >= limit {
                break;
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        std::fs::create_dir(p.join("sub")).unwrap();
        std::fs::write(p.join(".ignore"), "skip.txt\n").unwrap();
        std::fs::write(p.join("a.txt"), "one\ntwo needle here\nneedle\n").unwrap();
        std::fs::write(p.join("sub/b.txt"), "é needle\n").unwrap();
        std::fs::write(p.join("skip.txt"), "needle\n").unwrap();
        d
    }

    #[test]
    fn lists_and_ignores() {
        let d = fixture();
        let f = list_files(d.path()).unwrap();
        assert_eq!(f, vec![d.path().join("a.txt"), d.path().join("sub/b.txt")]);
    }

    #[test]
    fn greps_with_positions_and_limit() {
        let d = fixture();
        let no = AtomicBool::new(false);
        let mut h = grep(d.path(), "needle", 10, &no).unwrap();
        h.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
        let got: Vec<_> = h.iter().map(|h| (h.path.clone(), h.line, h.col)).collect();
        assert_eq!(
            got,
            vec![
                (d.path().join("a.txt"), 1, 4),
                (d.path().join("a.txt"), 2, 0),
                (d.path().join("sub/b.txt"), 0, 2),
            ]
        );
        assert_eq!(grep(d.path(), "needle", 1, &no).unwrap().len(), 1);
        let yes = AtomicBool::new(true);
        assert_eq!(grep(d.path(), "needle", 10, &yes).unwrap().len(), 0);
    }
}
