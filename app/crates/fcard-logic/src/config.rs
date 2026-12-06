//! settings.toml / session.json parsing.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use toml_edit::{DocumentMut, Item, Table};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorSettings {
    pub autosave: bool,
    pub font_size: f32,
    /// Fades and slides of buttons, panels and the graph.
    pub animations: bool,
    /// Spaces per indent level.
    pub tab_size: usize,
    /// "system" (follow the OS: `FCard` light or dark) or a key of [`THEMES`].
    pub theme: String,
    /// Opacity of the window around the editor cards, in percent (30 to 100).
    pub opacity: u8,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            autosave: true,
            font_size: 13.0,
            tab_size: 4,
            animations: true,
            theme: "system".into(),
            opacity: 85,
        }
    }
}

const EDITOR_KEYS: [&str; 6] = [
    "animations",
    "autosave",
    "font_size",
    "opacity",
    "tab_size",
    "theme",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub editor: EditorSettings,
    pub files_exclude: Vec<String>,
    pub extras_disabled: Vec<String>,
    pub keymap: BTreeMap<String, String>,
    pub sections: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            editor: EditorSettings::default(),
            files_exclude: default_exclude(),
            extras_disabled: Vec::new(),
            keymap: BTreeMap::new(),
            sections: Map::new(),
        }
    }
}

fn default_exclude() -> Vec<String> {
    [".git", "target", "build", "node_modules"]
        .map(String::from)
        .to_vec()
}

/// What a key of settings.toml does (`section.key`, or a top-level key), written above it in a
/// fresh file.
fn hint(key: &str) -> Option<&'static str> {
    Some(match key {
        "editor" => "Editor",
        "editor.autosave" => "Save when you leave a tab or the window loses focus.",
        "editor.font_size" => "Editor text size, in points.",
        "editor.animations" => "Fades and slides of buttons, panels and the graph.",
        "editor.tab_size" => "Spaces per indent level (1 to 16).",
        "editor.opacity" => "Opacity of the window around the editor, in percent (30 to 100).",
        "editor.theme" => {
            "\"system\" (follows the OS), \"light\", \"dark\", \"ayu-light\", \"ayu-mirage\", \"ayu-dark\"."
        }
        "files.exclude" => "Folders and files hidden from the tree, search and graph.",
        "extras.disabled" => {
            "Features to turn off: tree, java, focus, panel, graph, terminal, run, search, go, rust, \
             js, python, cpp, csharp, lua, ruby."
        }
        "keymap" => {
            "Key of each command. \"\" unbinds it. Keys look like \"ctrl-shift-p\", \"alt-f\"."
        }
        "graph" => "Graph (Alt+G)",
        "graph.depth" => "Hops shown around the current symbol in the side graph.",
        "graph.members" => "Show fields and methods as dots under their class.",
        "graph.folders" => "Show folders as dots, linking files to where they sit.",
        "graph.text" => "Plain-text file extensions shown as notes (besides .java and .md).",
        _ => return None,
    })
}

/// A JSON value as TOML; `null` has no TOML form.
fn toml_value(v: &Value) -> Option<toml_edit::Value> {
    Some(match v {
        Value::Null => return None,
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.into(),
            None => n.as_f64()?.into(),
        },
        Value::String(s) => s.as_str().into(),
        Value::Array(a) => toml_edit::Value::Array(a.iter().filter_map(toml_value).collect()),
        Value::Object(o) => {
            let pairs = o
                .iter()
                .filter_map(|(k, v)| Some((k.as_str(), toml_value(v)?)));
            toml_edit::Value::InlineTable(pairs.collect())
        }
    })
}

fn key_text(key: &str) -> String {
    toml_edit::Key::new(key).to_string()
}

/// One `[name]` table: each key under its [`hint`], `keymap` entries noted with the title.
fn section(out: &mut String, name: &str, entries: &Value, titles: &BTreeMap<String, String>) {
    let Some(entries) = entries.as_object() else {
        return;
    };
    out.push('\n');
    if let Some(h) = hint(name) {
        writeln!(out, "# {h}").ok();
    }
    writeln!(out, "[{}]", key_text(name)).ok();
    for (k, v) in entries {
        let Some(value) = toml_value(v) else {
            continue;
        };
        if let Some(h) = hint(&format!("{name}.{k}")) {
            writeln!(out, "# {h}").ok();
        }
        write!(out, "{} = {value}", key_text(k)).ok();
        match titles.get(k).filter(|_| name == "keymap") {
            Some(t) => writeln!(out, " # {t}").ok(),
            None => writeln!(out).ok(),
        };
    }
}

fn render(settings: &Settings, titles: &BTreeMap<String, String>) -> String {
    let mut out = String::from(
        "# FCard settings. Lines starting with # are notes. Delete a key to get its default back;\n\
         # changes apply when you save (keymap: after a restart).\n",
    );
    let editor = serde_json::to_value(&settings.editor).unwrap_or_default();
    section(&mut out, "editor", &editor, titles);
    let files = serde_json::json!({ "exclude": settings.files_exclude });
    section(&mut out, "files", &files, titles);
    let extras = serde_json::json!({ "disabled": settings.extras_disabled });
    section(&mut out, "extras", &extras, titles);
    let keymap = serde_json::to_value(&settings.keymap).unwrap_or_default();
    section(&mut out, "keymap", &keymap, titles);
    for (name, entries) in &settings.sections {
        section(&mut out, name, entries, titles);
    }
    out
}

/// A full settings.toml with every default spelled out and a note above each key, so the file
/// shows what can be changed: the editor, excluded folders, disabled extras, every command's
/// key (`keymap`, noted with the command `titles`) and each extra's own section (`sections`).
pub fn default_settings_toml(
    keymap: &BTreeMap<String, String>,
    titles: &BTreeMap<String, String>,
    sections: &Map<String, Value>,
) -> String {
    let settings = Settings {
        keymap: keymap.clone(),
        sections: sections.clone(),
        ..Settings::default()
    };
    render(&settings, titles)
}

/// The old settings.json (comments allowed) as settings.toml. Its notes are not carried over.
pub fn migrate_json(text: &str) -> Result<String, ConfigError> {
    let value: Value = serde_json::from_str(&strip_comments(text))?;
    let (settings, _) = from_value(value)?;
    Ok(render(&settings, &BTreeMap::new()))
}

/// `text` with `//` and `/* */` comments outside strings blanked to spaces (newlines kept), so
/// settings.json may carry notes, and parse errors still point at the right line and column.
pub fn strip_comments(text: &str) -> String {
    #[derive(Clone, Copy)]
    enum At {
        Code,
        Str,
        Escape,
        Line,
        Block,
    }
    let blank = |out: &mut String, c: char| {
        if c == '\n' {
            out.push('\n');
        } else {
            out.extend(std::iter::repeat_n(' ', c.len_utf8()));
        }
    };
    let mut out = String::with_capacity(text.len());
    let mut at = At::Code;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        at = match (at, c) {
            // A quote opens a string; an escaped character stays inside it.
            (At::Code, '"') | (At::Escape, _) => {
                out.push(c);
                At::Str
            }
            (At::Code, '/') if chars.peek() == Some(&'/') => {
                out.push(' ');
                At::Line
            }
            (At::Code, '/') if chars.peek() == Some(&'*') => {
                chars.next();
                out.push_str("  ");
                At::Block
            }
            (At::Code, _) => {
                out.push(c);
                At::Code
            }
            (At::Str, _) => {
                out.push(c);
                match c {
                    '\\' => At::Escape,
                    '"' => At::Code,
                    _ => At::Str,
                }
            }
            (At::Line, '\n') => {
                out.push('\n');
                At::Code
            }
            (At::Block, '*') if chars.peek() == Some(&'/') => {
                chars.next();
                out.push_str("  ");
                At::Code
            }
            (At::Line | At::Block, _) => {
                blank(&mut out, c);
                at
            }
        };
    }
    out
}

/// `editor.theme` keys, in cycle order after "system": `(key, theme name, is dark)`. The names
/// are the `name`s in `themes/fcard.json`.
pub const THEMES: [(&str, &str, bool); 5] = [
    ("light", "FCard Paper", false),
    ("dark", "FCard Graphite", true),
    ("ayu-light", "Ayu Light", false),
    ("ayu-mirage", "Ayu Mirage", true),
    ("ayu-dark", "Ayu Dark", true),
];

/// Theme name and darkness for a setting; "system" (or an unknown key) follows `os_dark`.
pub fn theme_for(setting: &str, os_dark: bool) -> (&'static str, bool) {
    THEMES.iter().find(|t| t.0 == setting).map_or(
        if os_dark {
            ("FCard Graphite", true)
        } else {
            ("FCard Paper", false)
        },
        |t| (t.1, t.2),
    )
}

/// The theme after `current` in the cycle system → each of [`THEMES`] → system.
pub fn next_theme(current: &str) -> &'static str {
    let at = THEMES.iter().position(|t| t.0 == current);
    match at {
        None => THEMES.first().map_or("system", |t| t.0),
        Some(i) => THEMES.get(i + 1).map_or("system", |t| t.0),
    }
}

/// 1-based line and column of a byte offset.
fn position(text: &str, at: usize) -> (usize, usize) {
    let before = text.get(..at).unwrap_or(text);
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, column)
}

fn document(text: &str) -> Result<DocumentMut, ConfigError> {
    text.parse().map_err(|e: toml_edit::TomlError| {
        let (line, column) = position(text, e.span().map_or(0, |s| s.start));
        ConfigError {
            line,
            column,
            message: e.message().to_owned(),
        }
    })
}

/// `text` (settings.toml, may be empty) with `section.key` set to `value`. Only that value
/// changes: notes, order and layout stay.
pub fn with_value(
    text: &str,
    section: &str,
    key: &str,
    value: &Value,
) -> Result<String, ConfigError> {
    let fail = |message: String| ConfigError {
        line: 1,
        column: 1,
        message,
    };
    let mut doc = document(text)?;
    let mut new = toml_value(value).ok_or_else(|| fail(format!("no value for {key}")))?;
    let table = doc
        .entry(section)
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or_else(|| fail(format!("\"{section}\" is not a table")))?;
    match table.get_mut(key) {
        Some(Item::Value(old)) => {
            *new.decor_mut() = old.decor().clone();
            *old = new;
        }
        _ => {
            table.insert(key, Item::Value(new));
        }
    }
    Ok(doc.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

impl From<serde_json::Error> for ConfigError {
    fn from(e: serde_json::Error) -> Self {
        Self {
            line: e.line(),
            column: e.column(),
            message: e.to_string(),
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawSettings {
    editor: Map<String, Value>,
    #[serde(rename = "files.exclude")]
    files_exclude: Option<Vec<String>>,
    #[serde(rename = "extras.disabled")]
    extras_disabled: Vec<String>,
    keymap: BTreeMap<String, String>,
    #[serde(flatten)]
    rest: Map<String, Value>,
}

fn json_value(v: &toml_edit::Value) -> Value {
    use toml_edit::Value as T;
    match v {
        T::String(s) => s.value().as_str().into(),
        T::Integer(i) => (*i.value()).into(),
        T::Float(f) => (*f.value()).into(),
        T::Boolean(b) => (*b.value()).into(),
        T::Datetime(d) => d.value().to_string().into(),
        T::Array(a) => a.iter().map(json_value).collect(),
        T::InlineTable(t) => Value::Object(
            t.iter()
                .map(|(k, v)| (k.to_owned(), json_value(v)))
                .collect(),
        ),
    }
}

fn json_table(table: &Table) -> Value {
    let item = |i: &Item| match i {
        Item::None => Value::Null,
        Item::Value(v) => json_value(v),
        Item::Table(t) => json_table(t),
        Item::ArrayOfTables(a) => a.iter().map(json_table).collect(),
    };
    Value::Object(table.iter().map(|(k, v)| (k.to_owned(), item(v))).collect())
}

/// `[files] exclude` and `[extras] disabled` are the keys `files.exclude`, `extras.disabled`.
fn join_dotted(root: &mut Value) {
    let Some(root) = root.as_object_mut() else {
        return;
    };
    for (table, key) in [("files", "exclude"), ("extras", "disabled")] {
        let Some(inner) = root.get_mut(table).and_then(Value::as_object_mut) else {
            continue;
        };
        let value = inner.remove(key);
        if inner.is_empty() {
            root.remove(table);
        }
        if let Some(value) = value {
            root.insert(format!("{table}.{key}"), value);
        }
    }
}

/// Unknown keys never fail: unknown `editor` keys and non-table unknown top-level keys warn;
/// other tables are extras sections and kept silently.
pub fn parse_settings(text: &str) -> Result<(Settings, Vec<String>), ConfigError> {
    let mut root = json_table(document(text)?.as_table());
    join_dotted(&mut root);
    from_value(root)
}

fn from_value(root: Value) -> Result<(Settings, Vec<String>), ConfigError> {
    let raw: RawSettings = serde_json::from_value(root)?;
    let mut warnings = Vec::new();
    for k in raw
        .editor
        .keys()
        .filter(|k| !EDITOR_KEYS.contains(&k.as_str()))
    {
        warnings.push(format!("unknown setting \"editor.{k}\" ignored"));
    }
    for (k, v) in raw.rest.iter().filter(|(_, v)| !v.is_object()) {
        warnings.push(format!("unknown setting \"{k}\" ignored (value {v})"));
    }
    let editor = serde_json::from_value(Value::Object(raw.editor)).map_err(|e| ConfigError {
        line: 1,
        column: 1,
        message: format!("invalid \"editor\" section: {e}"),
    })?;
    let settings = Settings {
        editor,
        files_exclude: raw.files_exclude.unwrap_or_else(default_exclude),
        extras_disabled: raw.extras_disabled,
        keymap: raw.keymap,
        sections: raw.rest,
    };
    Ok((settings, warnings))
}

impl Settings {
    /// The effect of [`with_value`] on parsed settings, for what the UI can change. A value of
    /// the wrong type changes nothing.
    pub fn set(&mut self, section: &str, key: &str, value: Value) {
        match (section, key) {
            ("editor", _) => {
                let mut editor = serde_json::to_value(&self.editor).unwrap_or_default();
                if let Some(e) = editor.as_object_mut() {
                    e.insert(key.to_owned(), value);
                }
                if let Ok(e) = serde_json::from_value(editor) {
                    self.editor = e;
                }
            }
            ("extras", "disabled") => {
                if let Ok(ids) = serde_json::from_value(value) {
                    self.extras_disabled = ids;
                }
            }
            _ => {
                let table = self
                    .sections
                    .entry(section)
                    .or_insert_with(|| Value::Object(Map::new()));
                if let Some(t) = table.as_object_mut() {
                    t.insert(key.to_owned(), value);
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub project: Option<PathBuf>,
    pub tabs: Vec<PathBuf>,
    pub active: Option<usize>,
    pub zoom: f32,
    pub extras: Map<String, Value>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            project: None,
            tabs: Vec::new(),
            active: None,
            zoom: 1.0,
            extras: Map::new(),
        }
    }
}

pub fn parse_session(text: &str) -> Result<Session, ConfigError> {
    Ok(serde_json::from_str(text)?)
}

pub fn session_to_json(s: &Session) -> String {
    serde_json::to_string_pretty(s).unwrap_or_else(|_| "{}".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn default_file_parses_back_to_the_defaults() {
        let keymap = BTreeMap::from([("save".to_owned(), "ctrl-s".to_owned())]);
        let mut sections = Map::new();
        sections.insert(
            "graph".into(),
            serde_json::json!({"depth": 2, "text": ["txt"]}),
        );
        let titles = BTreeMap::from([("save".to_owned(), "Save".to_owned())]);
        let text = default_settings_toml(&keymap, &titles, &sections);
        assert!(text.contains("save = \"ctrl-s\" # Save"), "{text}");
        let (s, w) = parse_settings(&text).unwrap();
        assert_eq!(w, Vec::<String>::new());
        assert_eq!(s.editor, EditorSettings::default());
        assert_eq!(s.files_exclude, default_exclude());
        assert_eq!(s.keymap, keymap);
        assert_eq!(s.sections, sections);
    }

    #[test]
    fn writing_one_value_keeps_notes_and_order() {
        let text = "# mine\n[editor]\ntab_size = 4 # wide\ntheme = \"dark\"\n";
        let out = with_value(text, "editor", "tab_size", &2.into()).unwrap();
        assert_eq!(out, text.replace("= 4", "= 2"));
        let off = with_value(&out, "extras", "disabled", &serde_json::json!(["go"])).unwrap();
        assert_eq!(parse_settings(&off).unwrap().0.extras_disabled, ["go"]);
        assert!(off.starts_with("# mine\n"));
        assert!(with_value("[editor\n", "editor", "tab_size", &2.into()).is_err());
        let mut s = Settings::default();
        s.set("editor", "tab_size", 2.into());
        s.set("editor", "autosave", "yes".into());
        assert_eq!((s.editor.tab_size, s.editor.autosave), (2, true));
    }

    #[test]
    fn opacity_is_a_known_editor_key() {
        let (s, w) = parse_settings("[editor]\nopacity = 60\n").unwrap();
        assert_eq!((s.editor.opacity, w.len()), (60, 0));
        assert_eq!(Settings::default().editor.opacity, 85);
    }

    #[test]
    fn partial_file_keeps_defaults_and_errors_name_the_line() {
        assert_eq!(
            parse_settings("").unwrap(),
            (Settings::default(), Vec::new())
        );
        let (s, w) = parse_settings("[editor]\nfont_size = 20\nbogus = 1\n").unwrap();
        assert_eq!(
            (s.editor.font_size, s.editor.tab_size, w.len()),
            (20.0, 4, 1)
        );
        assert_eq!(parse_settings("[editor]\ntheme = \n").unwrap_err().line, 2);
    }

    #[test]
    fn old_json_is_migrated() {
        let json = "{ // note\n \"editor\": {\"font_size\": 12.0, \"theme\": \"ayu-mirage\"},\n \
                    \"extras.disabled\": [\"go\"], \"keymap\": {\"zoom-in\": \"ctrl-=\"},\n \
                    \"graph\": {\"depth\": 3}}";
        let (s, w) = parse_settings(&migrate_json(json).unwrap()).unwrap();
        assert_eq!(w, Vec::<String>::new());
        assert_eq!(
            (s.editor.theme.as_str(), s.editor.font_size),
            ("ayu-mirage", 12.0)
        );
        assert_eq!(s.extras_disabled, ["go"]);
        assert_eq!(s.keymap.get("zoom-in").map(String::as_str), Some("ctrl-="));
        assert_eq!(s.sections["graph"]["depth"], 3);
        assert!(migrate_json("{oops").is_err());
    }

    #[test]
    fn theme_cycles() {
        assert_eq!(next_theme("system"), "light");
        assert_eq!(next_theme("light"), "dark");
        assert_eq!(next_theme("ayu-dark"), "system");
        assert_eq!(next_theme("bogus"), "light");
        assert_eq!(theme_for("ayu-mirage", false), ("Ayu Mirage", true));
        assert_eq!(theme_for("system", true), ("FCard Graphite", true));
        assert_eq!(theme_for("bogus", false), ("FCard Paper", false));
    }

    proptest::proptest! {
        #[test]
        fn strip_keeps_length_and_lines(text in ".{0,120}") {
            let out = strip_comments(&text);
            proptest::prop_assert_eq!(out.len(), text.len());
            proptest::prop_assert_eq!(out.matches('\n').count(), text.matches('\n').count());
            if !text.contains('/') {
                proptest::prop_assert_eq!(out, text);
            }
        }

        #[test]
        fn writers_never_panic(text in "(\\PC|\\[editor\\]|\n|=){0,80}") {
            let _ = migrate_json(&text);
            if let Ok(out) = with_value(&text, "editor", "theme", &"dark".into()) {
                proptest::prop_assert!(document(&out).is_ok());
            }
        }
    }

    #[test]
    fn session_roundtrip_and_defaults() {
        let s = Session {
            project: Some("/p".into()),
            tabs: vec!["/p/a".into()],
            active: Some(0),
            zoom: 1.5,
            ..Session::default()
        };
        assert_eq!(parse_session(&session_to_json(&s)).unwrap(), s);
        assert_eq!(parse_session("{}").unwrap(), Session::default());
        assert!(parse_session("{").is_err());
    }

    proptest! {
        #[test]
        fn never_panics(s in ".*") {
            let _ = parse_settings(&s);
            let _ = parse_session(&s);
        }
    }
}
