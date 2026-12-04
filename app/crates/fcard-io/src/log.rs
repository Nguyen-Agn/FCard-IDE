//! Rotating file logger and crash reports.

use crate::{dirs, fs};
use log::{LevelFilter, Log, Metadata, Record};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 5 * 1024 * 1024;
const KEEP: usize = 3;
const MARKER: &str = "last-start";

fn log_dir() -> PathBuf {
    dirs::state_dir().join("log")
}

fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `fcard.log` plus `fcard.log.1`, `.2` (KEEP files in total).
pub struct Rotating {
    path: PathBuf,
    max: u64,
    file: File,
    size: u64,
}

impl Rotating {
    pub fn open(path: PathBuf, max: u64) -> io::Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode_600()
            .open(&path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            path,
            max,
            file,
            size,
        })
    }

    /// `rotated(0)` is the live file.
    fn rotated(&self, n: usize) -> PathBuf {
        if n == 0 {
            return self.path.clone();
        }
        let mut s = self.path.clone().into_os_string();
        s.push(format!(".{n}"));
        PathBuf::from(s)
    }

    pub fn write_line(&mut self, line: &str) -> io::Result<()> {
        if self.size > 0 && self.size + line.len() as u64 > self.max {
            for n in (1..KEEP).rev() {
                let _ = std::fs::rename(self.rotated(n - 1), self.rotated(n));
            }
            self.file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode_600()
                .open(&self.path)?;
            self.size = 0;
        }
        self.file.write_all(line.as_bytes())?;
        self.size += line.len() as u64;
        Ok(())
    }
}

trait Mode600 {
    fn mode_600(&mut self) -> &mut Self;
}

impl Mode600 for OpenOptions {
    fn mode_600(&mut self) -> &mut Self {
        std::os::unix::fs::OpenOptionsExt::mode(self, 0o600)
    }
}

struct Logger {
    file: Mutex<Rotating>,
    level: LevelFilter,
    stderr: bool,
}

impl Log for Logger {
    fn enabled(&self, m: &Metadata<'_>) -> bool {
        m.level() <= self.level
    }

    fn log(&self, r: &Record<'_>) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let line = format!(
            "{} {} {}: {}\n",
            unix_secs(),
            r.level(),
            r.target(),
            r.args()
        );
        if let Ok(mut f) = self.file.lock() {
            let _ = f.write_line(&line);
        }
        if self.stderr {
            let _ = io::stderr().write_all(line.as_bytes());
        }
    }

    fn flush(&self) {}
}

static LOGGER: OnceLock<Logger> = OnceLock::new();
static PREV_START: OnceLock<Option<SystemTime>> = OnceLock::new();

pub fn init() -> io::Result<()> {
    let dir = log_dir();
    fs::create_private_dir(&dir)?;
    let marker = dir.join(MARKER);
    let _ = PREV_START.set(std::fs::metadata(&marker).and_then(|m| m.modified()).ok());
    fs::write_private(&marker, b"")?;
    let env = std::env::var("FCARD_LOG").ok();
    let level = env
        .as_deref()
        .and_then(|v| v.parse().ok())
        .unwrap_or(LevelFilter::Info);
    let stderr = env.is_some() || std::env::var("FCARD_PERF").is_ok_and(|v| v == "1");
    let file = Mutex::new(Rotating::open(dir.join("fcard.log"), MAX_BYTES)?);
    let logger = LOGGER.get_or_init(|| Logger {
        file,
        level,
        stderr,
    });
    log::set_logger(logger).map_err(|e| io::Error::other(e.to_string()))?;
    log::set_max_level(level);
    Ok(())
}

/// Write a crash report into `dir`; includes the last 200 lines of `fcard.log`.
pub fn write_crash_report(
    dir: &Path,
    message: &str,
    location: &str,
    backtrace: &str,
    version: &str,
) -> io::Result<PathBuf> {
    let tail = std::fs::read_to_string(dir.join("fcard.log")).unwrap_or_default();
    let lines: Vec<&str> = tail.lines().collect();
    let recent = lines
        .get(lines.len().saturating_sub(200)..)
        .unwrap_or_default()
        .join("\n");
    let body = format!(
        "FCard {version}\npanic: {message}\nat: {location}\n\nbacktrace:\n{backtrace}\n\nlast log lines:\n{recent}\n"
    );
    let path = dir.join(format!("crash-{}.txt", unix_secs()));
    fs::write_private(&path, body.as_bytes())?;
    Ok(path)
}

pub fn install_panic_hook(version: &'static str) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let location = info
            .location()
            .map_or_else(String::new, ToString::to_string);
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let _ = write_crash_report(&log_dir(), &message, &location, &bt, version);
        prev(info);
    }));
}

/// Crash reports in `dir` modified after `since` (all of them if `None`).
pub fn crash_reports_since(dir: &Path, since: Option<SystemTime>) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut out: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("crash-"))
        .filter(|e| {
            since.is_none_or(|s| e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t > s))
        })
        .map(|e| e.path())
        .collect();
    out.sort();
    out
}

pub fn pending_crash_reports() -> Vec<PathBuf> {
    let dir = log_dir();
    let since = PREV_START.get().copied().unwrap_or_else(|| {
        std::fs::metadata(dir.join(MARKER))
            .and_then(|m| m.modified())
            .ok()
    });
    crash_reports_since(&dir, since)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_at_limit_and_keeps_three_files() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("fcard.log");
        let mut r = Rotating::open(p.clone(), 100).unwrap();
        for i in 0..40 {
            r.write_line(&format!("line {i:02} xxxxxxxxxxxxxxxxxxxx\n"))
                .unwrap();
        }
        assert!(p.metadata().unwrap().len() <= 100);
        assert!(r.rotated(1).exists() && r.rotated(2).exists());
        assert!(!r.rotated(3).exists());
        assert!(std::fs::read_to_string(&p).unwrap().contains("line 39"));
    }

    #[test]
    fn crash_report_has_message_version_and_log_tail() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("fcard.log"), "1 INFO a: hello\n").unwrap();
        let p = write_crash_report(d.path(), "boom", "src/x.rs:1:2", "bt", "9.9").unwrap();
        let s = std::fs::read_to_string(&p).unwrap();
        assert!(
            s.contains("boom")
                && s.contains("src/x.rs:1:2")
                && s.contains("9.9")
                && s.contains("hello")
        );
        assert_eq!(crash_reports_since(d.path(), None), vec![p.clone()]);
        let later = SystemTime::now() + std::time::Duration::from_secs(60);
        assert_eq!(
            crash_reports_since(d.path(), Some(later)),
            Vec::<PathBuf>::new()
        );
    }
}
