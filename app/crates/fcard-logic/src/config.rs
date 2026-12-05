//! settings.json / session.json parsing.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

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
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            autosave: true,
            font_size: 13.0,
            tab_size: 4,
            animations: true,
            theme: "system".into(),
        }
    }
}

const EDITOR_KEYS: [&str; 5] = ["animations", "autosave", "font_size", "tab_size", "theme"];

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

/// What a key of settings.json does (`section.key`, or a top-level key), written above it in a
/// fresh file.
fn hint(key: &str) -> Option<&'static str> {
    Some(match key {
        "editor" => "Editor",
        "editor.autosave" => "Save when you leave a tab or the window loses focus.",
        "editor.font_size" => "Editor text size, in points.",
        "editor.animations" => "Fades and slides of buttons, panels and the graph.",
        "editor.tab_size" => "Spaces per indent level (1 to 16).",
        "editor.theme" => {
            "\"system\" (follows the OS), \"light\", \"dark\", \"ayu-light\", \"ayu-mirage\", \"ayu-dark\"."
        }
        "files.exclude" => "Folders and files hidden from the tree, search and graph.",
        "extras.disabled" => {
            "Features to turn off: tree, java, focus, panel, graph, terminal, run, search."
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

/// One value on one line, `[a, b]` spaced like the rest of the file.
fn inline(v: &Value) -> String {
    match v {
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(inline).collect();
            format!("[{}]", parts.join(", "))
        }
        other => serde_json::to_string(other).unwrap_or_else(|_| "null".into()),
    }
}

/// `entries` as JSON object members at `indent`, each under its [`hint`] (`prefix` + key);
/// `titles` notes `keymap` entries at the end of their line.
fn members(
    out: &mut String,
    entries: &Map<String, Value>,
    (prefix, titles): (&str, &BTreeMap<String, String>),
    indent: usize,
) {
    let pad = " ".repeat(indent);
    let last = entries.len().saturating_sub(1);
    for (i, (k, v)) in entries.iter().enumerate() {
        let path = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        if let Some(h) = hint(&path) {
            writeln!(out, "{pad}// {h}").ok();
        }
        let key = serde_json::to_string(k).unwrap_or_default();
        match v {
            Value::Object(inner) if !inner.is_empty() && indent == 2 => {
                writeln!(out, "{pad}{key}: {{").ok();
                members(out, inner, (k, titles), indent + 2);
                write!(out, "{pad}}}").ok();
            }
            other => {
                write!(out, "{pad}{key}: {}", inline(other)).ok();
            }
        }
        if i != last {
            out.push(',');
        }
        match titles.get(k).filter(|_| prefix == "keymap") {
            Some(t) => {
                writeln!(out, " // {t}").ok();
            }
            None => out.push('\n'),
        }
        if indent == 2 && i != last {
            out.push('\n');
        }
    }
}

/// A full settings.json with every default spelled out and a `//` note above each key, so the
/// file shows what can be changed: the editor, excluded folders, disabled extras, every
/// command's key (`keymap`, noted with the command `titles`) and each extra's own section
/// (`sections`, the extras' defaults).
pub fn default_settings_json(
    keymap: &BTreeMap<String, String>,
    titles: &BTreeMap<String, String>,
    sections: &Map<String, Value>,
) -> String {
    let mut root = Map::new();
    root.insert(
        "editor".into(),
        serde_json::to_value(EditorSettings::default()).unwrap_or_default(),
    );
    root.insert("files.exclude".into(), default_exclude().into());
    root.insert("extras.disabled".into(), Value::Array(Vec::new()));
    root.insert(
        "keymap".into(),
        serde_json::to_value(keymap).unwrap_or_default(),
    );
    for (k, v) in sections {
        root.insert(k.clone(), v.clone());
    }
    let mut out = String::from(
        "// FCard settings. Lines starting with // are notes. Delete a key to get its default back;\n\
         // changes apply when you save (keymap: after a restart).\n{\n",
    );
    members(&mut out, &root, ("", titles), 2);
    out.push_str("}\n");
    out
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

/// Byte range of the string value of the first `"theme"` key in `code` (comments stripped).
fn theme_span(code: &str) -> Option<std::ops::Range<usize>> {
    let mut from = 0;
    loop {
        let key_end = from + code.get(from..)?.find("\"theme\"")? + "\"theme\"".len();
        let value = code
            .get(key_end..)?
            .trim_start()
            .strip_prefix(':')
            .map(str::trim_start)
            .and_then(|v| v.strip_prefix('"'));
        if let Some(body) = value {
            let start = code.len() - body.len();
            return Some(start..start + body.find('"')?);
        }
        from = key_end;
    }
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

/// `text` with `extras.disabled` set to `ids`. Like [`with_theme`]: replaced in place when the
/// list is there (notes stay), else the file is rewritten.
pub fn with_disabled(text: &str, ids: &[String]) -> Result<String, ConfigError> {
    let code = strip_comments(text);
    let list = Value::from(ids.to_vec());
    let want = parse_settings(text).ok().map(|(mut s, _)| {
        s.extras_disabled = ids.to_vec();
        s
    });
    let spliced = list_span(&code, "\"extras.disabled\"")
        .and_then(|r| text.get(..r.start).zip(text.get(r.end..)))
        .map(|(head, tail)| format!("{head}{list}{tail}"))
        .filter(|out| want.is_some() && parse_settings(out).ok().map(|(s, _)| s) == want);
    if let Some(out) = spliced {
        return Ok(out);
    }
    let mut root: Value = if code.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(&code)?
    };
    let Some(obj) = root.as_object_mut() else {
        return Err(ConfigError {
            line: 1,
            column: 1,
            message: "settings.json is not an object".into(),
        });
    };
    obj.insert("extras.disabled".into(), list);
    Ok(serde_json::to_string_pretty(&root).unwrap_or_else(|_| text.to_owned()) + "\n")
}

/// Byte range of the `[...]` after `key` in `code` (a flat list of plain strings).
fn list_span(code: &str, key: &str) -> Option<std::ops::Range<usize>> {
    let key_end = code.find(key)? + key.len();
    let rest = code.get(key_end..)?.trim_start().strip_prefix(':')?;
    let value = rest.trim_start();
    let body = value.strip_prefix('[')?;
    let start = code.len() - value.len();
    Some(start..start + body.find(']')? + 2)
}

/// `text` (settings.json, may be empty) with `editor.theme` set; every other key is kept, in order.
/// An existing theme value is replaced in place, so notes and layout stay; otherwise the file is
/// rewritten (without its notes).
pub fn with_theme(text: &str, theme: &str) -> Result<String, ConfigError> {
    let code = strip_comments(text);
    if let Some(r) = theme_span(&code) {
        let spliced = text
            .get(..r.start)
            .zip(text.get(r.end..))
            .map(|(head, tail)| format!("{head}{theme}{tail}"));
        // Kept only if it changed `editor.theme` and nothing else (a `"theme"` key in `keymap`
        // comes first in some files).
        let want = parse_settings(text).ok().map(|(mut s, _)| {
            theme.clone_into(&mut s.editor.theme);
            s
        });
        if let Some(out) =
            spliced.filter(|out| want.is_some() && parse_settings(out).ok().map(|(s, _)| s) == want)
        {
            return Ok(out);
        }
    }
    let mut root: Value = if code.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(&code)?
    };
    let Some(obj) = root.as_object_mut() else {
        return Err(ConfigError {
            line: 1,
            column: 1,
            message: "settings.json is not an object".into(),
        });
    };
    let editor = obj
        .entry("editor")
        .or_insert_with(|| Value::Object(Map::new()));
    if !editor.is_object() {
        *editor = Value::Object(Map::new());
    }
    if let Some(e) = editor.as_object_mut() {
        e.insert("theme".into(), theme.into());
    }
    Ok(serde_json::to_string_pretty(&root).unwrap_or_else(|_| text.to_owned()) + "\n")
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

/// Unknown keys never fail: unknown `editor` keys and non-object unknown top-level keys warn;
/// object-valued top-level keys are extras sections and kept silently.
pub fn parse_settings(text: &str) -> Result<(Settings, Vec<String>), ConfigError> {
    let raw: RawSettings = serde_json::from_str(&strip_comments(text))?;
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
    fn disabled_list_is_replaced_in_place() {
        let text = "{\n  // mine\n  \"extras.disabled\": [],\n  \"keymap\": {}\n}\n";
        let off = with_disabled(text, &["go".to_owned()]).unwrap();
        assert_eq!(off, text.replace("[]", "[\"go\"]"));
        assert_eq!(with_disabled(&off, &[]).unwrap(), text);
        let new = with_disabled("", &["rust".to_owned()]).unwrap();
        assert_eq!(parse_settings(&new).unwrap().0.extras_disabled, ["rust"]);
    }

    proptest::proptest! {
        #[test]
        fn with_disabled_never_panics(s in "(\\PC|\"extras.disabled\"|[\\[\\]:{} ]){0,60}") {
            let _ = with_disabled(&s, &["go".to_owned()]);
        }
    }

    #[test]
    fn default_file_parses_back_to_the_defaults() {
        let keymap = BTreeMap::from([("save".to_owned(), "ctrl-s".to_owned())]);
        let mut sections = Map::new();
        sections.insert("graph".into(), serde_json::json!({"depth": 2}));
        let titles = BTreeMap::from([("save".to_owned(), "Save".to_owned())]);
        let text = default_settings_json(&keymap, &titles, &sections);
        let (s, w) = parse_settings(&text).unwrap();
        assert_eq!(w, Vec::<String>::new());
        assert_eq!(s.editor, EditorSettings::default());
        assert_eq!(s.files_exclude, default_exclude());
        assert_eq!(s.keymap, keymap);
        assert_eq!(s.sections, sections);
    }

    #[test]
    fn theme_cycles_and_is_written_in_place() {
        assert_eq!(next_theme("system"), "light");
        assert_eq!(next_theme("light"), "dark");
        assert_eq!(next_theme("dark"), "ayu-light");
        assert_eq!(next_theme("ayu-light"), "ayu-mirage");
        assert_eq!(next_theme("ayu-mirage"), "ayu-dark");
        assert_eq!(next_theme("ayu-dark"), "system");
        assert_eq!(next_theme("bogus"), "light");
        assert_eq!(theme_for("ayu-mirage", false), ("Ayu Mirage", true));
        assert_eq!(theme_for("system", true), ("FCard Graphite", true));
        assert_eq!(theme_for("bogus", false), ("FCard Paper", false));
        let text = with_theme(
            r#"{"keymap":{"save":"f2"},"editor":{"font_size":15}}"#,
            "dark",
        );
        let (s, _) = parse_settings(&text.unwrap()).unwrap();
        assert_eq!(s.editor.theme, "dark");
        assert_eq!(s.editor.font_size, 15.0);
        assert_eq!(s.keymap.get("save").map(String::as_str), Some("f2"));
        let empty = with_theme("", "light").unwrap();
        assert_eq!(parse_settings(&empty).unwrap().0.editor.theme, "light");
        assert!(with_theme("[1]", "light").is_err());
        assert!(with_theme("{oops", "light").is_err());
    }

    proptest::proptest! {
        /// Any text: no panic, and a success always reads back with the theme set.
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
        fn with_theme_never_panics(text in ".{0,80}") {
            if let Ok(out) = with_theme(&text, "dark") {
                let v: Value = serde_json::from_str(&strip_comments(&out)).unwrap();
                proptest::prop_assert_eq!(&v["editor"]["theme"], "dark");
            }
        }
    }

    #[test]
    fn notes_are_ignored_and_kept_when_the_theme_changes() {
        let text = "// top\n{\n  /* a\n block */ \"editor\": {\n    // which theme\n    \"theme\": \"light\" // inline\n  },\n  \"url\": {\"x\": \"http://a//b\"}\n}\n";
        let (s, _) = parse_settings(text).unwrap();
        assert_eq!(s.editor.theme, "light");
        let out = with_theme(text, "ayu-dark").unwrap();
        assert_eq!(out, text.replace("\"light\"", "\"ayu-dark\""));
        assert_eq!(parse_settings(&out).unwrap().0.editor.theme, "ayu-dark");
        // A keymap entry named "theme" is not the editor theme.
        let keyed = r#"{"keymap":{"theme":"alt-t"},"editor":{"font_size":15}}"#;
        let (s, _) = parse_settings(&with_theme(keyed, "system").unwrap()).unwrap();
        assert_eq!(s.keymap["theme"], "alt-t");
        assert_eq!(s.editor.theme, "system");
        // `//` inside a string is text, not a note.
        let url = &parse_settings(text).unwrap().0.sections["url"]["x"];
        assert_eq!(url, "http://a//b");
    }

    #[test]
    fn fresh_file_has_a_note_on_every_key() {
        let keymap = BTreeMap::from([("save".to_owned(), "ctrl-s".to_owned())]);
        let graph = serde_json::to_value(crate::graph::GraphSettings::default()).unwrap();
        let sections = Map::from_iter([("graph".to_owned(), graph)]);
        let titles = BTreeMap::from([("save".to_owned(), "Save".to_owned())]);
        let text = default_settings_json(&keymap, &titles, &sections);
        assert!(text.contains("\"save\": \"ctrl-s\" // Save\n"));
        for key in [
            "editor",
            "autosave",
            "font_size",
            "theme",
            "files.exclude",
            "extras.disabled",
            "keymap",
            "graph",
            "depth",
            "members",
            "folders",
            "text",
        ] {
            let line = text
                .lines()
                .position(|l| l.trim_start().starts_with(&format!("\"{key}\"")));
            let above = line.and_then(|i| text.lines().nth(i.checked_sub(1)?));
            assert!(
                above.is_some_and(|l| l.trim_start().starts_with("//")),
                "{key}"
            );
        }
    }

    #[test]
    fn defaults_when_missing() {
        let (s, w) = parse_settings("{}").unwrap();
        assert_eq!(s, Settings::default());
        assert_eq!(w, Vec::<String>::new());
        let (s, _) = parse_settings(r#"{"editor":{"font_size":20}}"#).unwrap();
        assert!((s.editor.font_size - 20.0).abs() < f32::EPSILON);
        assert!(s.editor.autosave);
    }

    #[test]
    fn broken_json_has_position() {
        let e = parse_settings("{\n  \"editor\": {,\n}").unwrap_err();
        assert_eq!((e.line, e.column), (2, 14));
        assert_ne!(e.message, "");
    }

    #[test]
    fn unknown_keys_warn_and_sections_kept() {
        let t = r#"{"editor":{"bogus":1},"nope":3,"java":{"jdk":"21"},"files.exclude":["x"],"keymap":{"save":"ctrl-s"}}"#;
        let (s, w) = parse_settings(t).unwrap();
        assert_eq!(w.len(), 2);
        assert!(s.sections.contains_key("java"));
        assert_eq!(s.files_exclude, ["x"]);
        assert_eq!(s.keymap.get("save").map(String::as_str), Some("ctrl-s"));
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
