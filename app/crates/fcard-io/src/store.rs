//! settings.json and session.json in the config/state dirs.

use crate::{dirs, fs};
use fcard_logic::config::{self, ConfigError, Session, Settings};
use std::io;
use std::path::Path;

fn describe(file: &str, e: &ConfigError) -> String {
    format!(
        "{file}: line {}, column {}: {}. Fix the file and restart, or delete it to reset.",
        e.line, e.column, e.message
    )
}

/// Missing file => defaults, no error. Broken => defaults + error text with line:col.
pub fn read_settings() -> (Settings, Vec<String>) {
    let path = dirs::config_dir().join("settings.json");
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (Settings::default(), vec![]),
        Err(e) => {
            return (
                Settings::default(),
                vec![format!("settings.json: cannot read ({e})")],
            );
        }
    };
    match config::parse_settings(&text) {
        Ok((s, mut w)) => {
            for m in &mut w {
                *m = format!("settings.json: {m}");
            }
            (s, w)
        }
        Err(e) => (Settings::default(), vec![describe("settings.json", &e)]),
    }
}

/// Broken session.json is renamed to session.json.bak; returns defaults and a message.
pub fn read_session() -> (Session, Option<String>) {
    let path = dirs::state_dir().join("session.json");
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (Session::default(), None),
        Err(e) => {
            return (
                Session::default(),
                Some(format!("session.json: cannot read ({e})")),
            );
        }
    };
    match config::parse_session(&text) {
        Ok(s) => (s, None),
        Err(e) => {
            let bak = path.with_extension("json.bak");
            let _ = std::fs::rename(&path, &bak);
            let msg = format!(
                "session.json was damaged (line {}, column {}); the old copy is kept at {}.",
                e.line,
                e.column,
                display(&bak)
            );
            (Session::default(), Some(msg))
        }
    }
}

fn display(p: &Path) -> String {
    p.display().to_string()
}

pub fn write_session(s: &Session) -> io::Result<()> {
    let dir = dirs::state_dir();
    fs::create_private_dir(&dir)?;
    let json = config::session_to_json(s);
    fs::write_private(&dir.join("session.json"), json.as_bytes())
}
