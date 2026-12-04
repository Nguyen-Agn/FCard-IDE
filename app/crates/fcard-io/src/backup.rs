//! Emergency copies of dirty buffers.

use crate::{dirs, fs};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

fn backup_dir() -> PathBuf {
    dirs::state_dir().join("backup")
}

/// FNV-1a: stable across Rust versions, unlike `DefaultHasher`.
fn name_of(original: &Path) -> String {
    let h = original
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        });
    format!("{h:016x}.bak")
}

pub fn write(original: &Path, text: &str) -> io::Result<()> {
    let dir = backup_dir();
    fs::create_private_dir(&dir)?;
    // shortcut: header is one line, so a path containing "\n" is not supported.
    let data = format!("{}\n{text}", original.display());
    fs::write_private(&dir.join(name_of(original)), data.as_bytes())
}

pub fn remove(original: &Path) -> io::Result<()> {
    match std::fs::remove_file(backup_dir().join(name_of(original))) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

pub struct Backup {
    pub original: PathBuf,
    pub text: String,
    pub saved: SystemTime,
}

pub fn list() -> io::Result<Vec<Backup>> {
    let rd = match std::fs::read_dir(backup_dir()) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    for entry in rd {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != "bak") {
            continue;
        }
        let Ok(data) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Some((head, text)) = data.split_once('\n') else {
            continue;
        };
        let saved = std::fs::metadata(&path)?.modified()?;
        out.push(Backup {
            original: PathBuf::from(head),
            text: text.to_owned(),
            saved,
        });
    }
    Ok(out)
}
