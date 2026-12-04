//! Loading, atomic saving and basic file operations.

use fcard_logic::text::{self, DecodeError, TextFormat};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_LOAD: u64 = 5 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    pub mtime: SystemTime,
    pub len: u64,
}

pub struct Loaded {
    pub text: String,
    pub format: TextFormat,
    pub stamp: FileStamp,
}

#[derive(Debug)]
pub enum LoadError {
    TooLarge(u64),
    Binary,
    NotUtf8,
    Io(io::Error),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge(n) => write!(
                f,
                "This file is {} MiB; FCard opens files up to 5 MiB. Open it in another tool.",
                n / (1024 * 1024)
            ),
            Self::Binary => write!(
                f,
                "This looks like a binary file, so FCard will not open it as text."
            ),
            Self::NotUtf8 => write!(
                f,
                "This file is not valid UTF-8 text. Convert it to UTF-8 and open it again."
            ),
            Self::Io(e) => write!(
                f,
                "Could not read the file ({e}). Check that it exists and you may read it."
            ),
        }
    }
}

impl std::error::Error for LoadError {}

#[derive(Debug)]
pub enum SaveError {
    ChangedOnDisk,
    Io(io::Error),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ChangedOnDisk => write!(
                f,
                "The file changed on disk since you opened it. Reload it, or save again to overwrite."
            ),
            Self::Io(e) => write!(
                f,
                "Could not save the file ({e}). Check disk space and folder permissions; your edits are still open."
            ),
        }
    }
}

impl std::error::Error for SaveError {}

impl From<io::Error> for SaveError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

fn stamp_of(m: &fs::Metadata) -> io::Result<FileStamp> {
    Ok(FileStamp {
        mtime: m.modified()?,
        len: m.len(),
    })
}

pub fn stamp(path: &Path) -> io::Result<FileStamp> {
    stamp_of(&fs::metadata(path)?)
}

pub fn load(path: &Path) -> Result<Loaded, LoadError> {
    let mut file = File::open(path).map_err(LoadError::Io)?;
    let meta = file.metadata().map_err(LoadError::Io)?;
    if meta.len() > MAX_LOAD {
        return Err(LoadError::TooLarge(meta.len()));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(LoadError::Io)?;
    let (text, format) = text::decode(&bytes).map_err(|e| match e {
        DecodeError::Binary => LoadError::Binary,
        DecodeError::NotUtf8 => LoadError::NotUtf8,
    })?;
    Ok(Loaded {
        text,
        format,
        stamp: stamp_of(&meta).map_err(LoadError::Io)?,
    })
}

/// Create `path` and missing parents with mode 0700.
pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

fn fsync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Atomic write of `bytes` to `path` (following a symlink). A new file gets `new_mode`;
/// an existing one keeps its permissions. Fails with `ChangedOnDisk` if `expected` no longer matches.
pub(crate) fn atomic_write(
    path: &Path,
    bytes: &[u8],
    expected: Option<FileStamp>,
    new_mode: u32,
) -> Result<FileStamp, SaveError> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = target
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let name = target
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let tmp = dir.join(format!(".{name}.fcard-tmp"));
    let result = write_and_rename(&target, &tmp, bytes, expected, new_mode);
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result?;
    fsync_dir(&dir)?;
    Ok(stamp(&target)?)
}

fn write_and_rename(
    target: &Path,
    tmp: &Path,
    bytes: &[u8],
    expected: Option<FileStamp>,
    new_mode: u32,
) -> Result<(), SaveError> {
    let _ = fs::remove_file(tmp);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(new_mode)
        .open(tmp)?;
    if let Ok(m) = fs::metadata(target) {
        f.set_permissions(fs::Permissions::from_mode(m.permissions().mode() & 0o7777))?;
    }
    f.write_all(bytes)?;
    f.sync_all()?;
    if let Some(exp) = expected
        && stamp(target).ok() != Some(exp)
    {
        return Err(SaveError::ChangedOnDisk);
    }
    fs::rename(tmp, target)?;
    Ok(())
}

/// Atomic 0600 write for private state files.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic_write(path, bytes, None, 0o600)
        .map(|_| ())
        .map_err(|e| match e {
            SaveError::Io(e) => e,
            SaveError::ChangedOnDisk => io::Error::other("changed on disk"),
        })
}

pub fn save(
    path: &Path,
    text: &str,
    format: TextFormat,
    expected: Option<FileStamp>,
) -> Result<FileStamp, SaveError> {
    atomic_write(path, &text::encode(text, format), expected, 0o666)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

pub fn list_dir(path: &Path, exclude: &[String]) -> io::Result<Vec<DirEntry>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if exclude.contains(&name) {
            continue;
        }
        let is_dir = entry.file_type()?.is_dir(); // symlinks report false: never followed
        out.push(DirEntry {
            name,
            path: entry.path(),
            is_dir,
        });
    }
    out.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
    Ok(out)
}

/// Every file under `root` the tree shows (names in `exclude` skipped, symlinks not followed,
/// `.gitignore` not applied), sorted; stops after `limit` entries. Unreadable folders are skipped.
pub fn walk_files(root: &Path, exclude: &[String], limit: usize) -> Vec<PathBuf> {
    let (mut files, mut dirs, mut seen) = (Vec::new(), vec![root.to_path_buf()], 0usize);
    while let Some(dir) = dirs.pop() {
        for e in list_dir(&dir, exclude).unwrap_or_default() {
            seen += 1;
            if seen > limit {
                files.sort();
                return files;
            }
            if e.is_dir {
                dirs.push(e.path);
            } else {
                files.push(e.path);
            }
        }
    }
    files.sort();
    files
}

pub fn create_file(path: &Path, contents: &str) -> io::Result<()> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(contents.as_bytes())
}

pub fn create_dir(path: &Path) -> io::Result<()> {
    fs::create_dir(path)
}

pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    // shortcut: check-then-rename is racy; use renameat2(NOREPLACE) if this ever matters.
    if to.symlink_metadata().is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "target already exists",
        ));
    }
    fs::rename(from, to)
}

pub fn move_to_trash(path: &Path) -> io::Result<()> {
    trash::delete(path).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    const LF: TextFormat = TextFormat {
        bom: false,
        crlf: false,
    };

    #[test]
    fn walk_skips_excluded_names_but_not_gitignored_ones() {
        let d = tempfile::tempdir().unwrap();
        for dir in ["demo", "target", "src/deep"] {
            fs::create_dir_all(d.path().join(dir)).unwrap();
        }
        for f in [".gitignore", "demo/A.java", "target/x.md", "src/deep/b.md"] {
            fs::write(d.path().join(f), "demo/\n").unwrap();
        }
        let ex = vec!["target".to_owned()];
        let rel = |v: Vec<PathBuf>| -> Vec<String> {
            v.iter()
                .map(|p| {
                    p.strip_prefix(d.path())
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect()
        };
        assert_eq!(
            rel(walk_files(d.path(), &ex, 100)),
            [".gitignore", "demo/A.java", "src/deep/b.md"]
        );
        assert!(walk_files(d.path(), &ex, 2).len() <= 2);
    }

    #[test]
    fn save_roundtrip_keeps_bom_crlf_and_perms() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.txt");
        fs::write(&p, b"\xEF\xBB\xBFa\r\nb\r\n").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o640)).unwrap();
        let l = load(&p).unwrap();
        assert!(l.format.bom && l.format.crlf);
        save(&p, &format!("{}c\n", l.text), l.format, Some(l.stamp)).unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"\xEF\xBB\xBFa\r\nb\r\nc\r\n");
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert!(!d.path().join(".a.txt.fcard-tmp").exists());
    }

    #[test]
    fn failed_write_leaves_original_intact() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.txt");
        fs::write(&p, "original").unwrap();
        fs::set_permissions(d.path(), fs::Permissions::from_mode(0o500)).unwrap();
        let r = save(&p, "new", LF, None);
        fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(r, Err(SaveError::Io(_))));
        assert_eq!(fs::read_to_string(&p).unwrap(), "original");
    }

    #[test]
    fn changed_on_disk_is_detected_and_keeps_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.txt");
        fs::write(&p, "one").unwrap();
        let st = stamp(&p).unwrap();
        fs::write(&p, "other!").unwrap();
        assert!(matches!(
            save(&p, "mine", LF, Some(st)),
            Err(SaveError::ChangedOnDisk)
        ));
        assert_eq!(fs::read_to_string(&p).unwrap(), "other!");
        assert!(!d.path().join(".a.txt.fcard-tmp").exists());
        save(&p, "mine", LF, None).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "mine");
    }

    #[test]
    fn symlink_writes_through() {
        let d = tempfile::tempdir().unwrap();
        let t = d.path().join("target.txt");
        let l = d.path().join("link.txt");
        fs::write(&t, "x").unwrap();
        symlink(&t, &l).unwrap();
        save(&l, "y", LF, None).unwrap();
        assert!(fs::symlink_metadata(&l).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(&t).unwrap(), "y");
    }

    #[test]
    fn load_rejects_large_and_binary() {
        let d = tempfile::tempdir().unwrap();
        let big = d.path().join("big");
        fs::write(&big, vec![b'a'; 5 * 1024 * 1024 + 1]).unwrap();
        assert!(matches!(load(&big), Err(LoadError::TooLarge(_))));
        let bin = d.path().join("A.class");
        fs::write(&bin, b"\xCA\xFE\xBA\xBE\0\0\0\x34").unwrap();
        let e = load(&bin).err().unwrap();
        assert!(matches!(e, LoadError::Binary));
        assert!(e.to_string().contains("binary"));
        fs::write(&bin, b"\xFF\xFE").unwrap();
        assert!(matches!(load(&bin), Err(LoadError::NotUtf8)));
        assert!(matches!(
            load(&d.path().join("nope")),
            Err(LoadError::Io(_))
        ));
    }

    #[test]
    fn errors_say_what_to_do() {
        assert!(LoadError::TooLarge(9 << 20).to_string().contains("5 MiB"));
        assert!(SaveError::ChangedOnDisk.to_string().contains("Reload"));
        assert!(
            SaveError::Io(io::Error::other("x"))
                .to_string()
                .contains("Check")
        );
    }

    #[test]
    fn list_dir_order_exclude_symlink_unreadable() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        for n in ["b.txt", "A.txt", "c.txt"] {
            fs::write(r.join(n), "").unwrap();
        }
        for n in ["zdir", "Adir", ".git"] {
            fs::create_dir(r.join(n)).unwrap();
        }
        symlink(r.join("zdir"), r.join("alink")).unwrap();
        let names: Vec<_> = list_dir(r, &[".git".into()])
            .unwrap()
            .into_iter()
            .map(|e| (e.name, e.is_dir))
            .collect();
        let want = [
            ("Adir", true),
            ("zdir", true),
            ("A.txt", false),
            ("alink", false),
            ("b.txt", false),
            ("c.txt", false),
        ];
        assert_eq!(names, want.map(|(n, d)| (n.to_owned(), d)));
        fs::set_permissions(r.join("Adir"), fs::Permissions::from_mode(0o000)).unwrap();
        let res = list_dir(&r.join("Adir"), &[]);
        fs::set_permissions(r.join("Adir"), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(res.is_err());
    }

    #[test]
    fn create_and_rename_refuse_to_overwrite() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        create_file(&a, "x").unwrap();
        assert!(create_file(&a, "y").is_err());
        create_file(&b, "").unwrap();
        assert!(rename(&a, &b).is_err());
        fs::remove_file(&b).unwrap();
        rename(&a, &b).unwrap();
        assert_eq!(fs::read_to_string(&b).unwrap(), "x");
        create_dir(&d.path().join("sub")).unwrap();
    }
}
