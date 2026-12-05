//! Command registry and keymap (design 5.1, 12).

use std::collections::{BTreeMap, HashMap};

use gpui_kit::{App, KeyBinding, actions};

use crate::contracts::Command;

actions!(
    fcard,
    [
        OpenFolder,
        Save,
        CloseTab,
        Back,
        Forward,
        OpenSettings,
        ShowExtensions,
        CycleTheme,
        ZoomIn,
        ZoomOut,
        ResetZoom
    ]
);

fn always(_: &App) -> bool {
    true
}

#[expect(clippy::too_many_lines, reason = "flat command table")]
pub fn core_commands() -> Vec<Command> {
    let mk = |id, action: Box<dyn gpui_kit::Action>, title, icon, key, hub| Command {
        id,
        action,
        title,
        icon,
        default_key: key,
        hub: Some(hub),
        enabled: always,
    };
    let keyboard_only = |id, action: Box<dyn gpui_kit::Action>, title, icon, key| Command {
        id,
        action,
        title,
        icon,
        default_key: Some(key),
        hub: None,
        enabled: always,
    };
    vec![
        keyboard_only(
            "zoom-in",
            Box::new(ZoomIn),
            "Zoom In",
            "icons/zoom-in.svg",
            "ctrl-=",
        ),
        keyboard_only(
            "zoom-out",
            Box::new(ZoomOut),
            "Zoom Out",
            "icons/zoom-out.svg",
            "ctrl--",
        ),
        keyboard_only(
            "reset-zoom",
            Box::new(ResetZoom),
            "Reset Zoom",
            "icons/maximize.svg",
            "ctrl-0",
        ),
        mk(
            "settings",
            Box::new(OpenSettings),
            "Settings",
            "icons/settings.svg",
            Some("ctrl-,"),
            (0, 0),
        ),
        mk(
            "extensions",
            Box::new(ShowExtensions),
            "Extensions",
            "icons/blocks.svg",
            None,
            (1, 4),
        ),
        mk(
            "theme",
            Box::new(CycleTheme),
            "Next Theme",
            "icons/sun-moon.svg",
            None,
            (0, 1),
        ),
        mk(
            "open-folder",
            Box::new(OpenFolder),
            "Open Folder",
            "icons/folder-open.svg",
            Some("ctrl-o"),
            (0, 2),
        ),
        mk(
            "save",
            Box::new(Save),
            "Save",
            "icons/save.svg",
            Some("ctrl-s"),
            (0, 3),
        ),
        mk(
            "close-tab",
            Box::new(CloseTab),
            "Close Tab",
            "icons/x.svg",
            Some("ctrl-w"),
            (0, 4),
        ),
        mk(
            "back",
            Box::new(Back),
            "Back",
            "icons/arrow-left.svg",
            Some("alt-left"),
            (1, 0),
        ),
        mk(
            "forward",
            Box::new(Forward),
            "Forward",
            "icons/arrow-right.svg",
            Some("alt-right"),
            (1, 1),
        ),
    ]
}

/// All registered commands plus the effective key of each.
pub struct Commands {
    pub items: Vec<Command>,
    keys: HashMap<&'static str, String>,
}

impl Commands {
    /// Bind keys (settings override default); returns warnings for the user.
    pub fn bind(
        items: Vec<Command>,
        keymap: &BTreeMap<String, String>,
        cx: &mut App,
    ) -> (Self, Vec<String>) {
        let mut warnings = Vec::new();
        let mut keys = HashMap::new();
        let mut taken: HashMap<String, &'static str> = HashMap::new();
        for id in keymap.keys() {
            if !items.iter().any(|c| c.id == id) {
                warnings.push(format!("keymap: unknown command \"{id}\""));
            }
        }
        for c in &items {
            let key = keymap
                .get(c.id)
                .map(String::as_str)
                .or(c.default_key)
                .filter(|k| !k.is_empty());
            let Some(key) = key else { continue };
            if let Some(other) = taken.get(key) {
                warnings.push(format!(
                    "key {key} is used by both \"{other}\" and \"{}\"; keeping \"{other}\"",
                    c.id
                ));
                continue;
            }
            match KeyBinding::load(key, c.action.boxed_clone(), None, false, None, cx) {
                Ok(binding) => {
                    cx.bind_keys([binding]);
                    taken.insert(key.to_owned(), c.id);
                    keys.insert(c.id, key.to_owned());
                }
                Err(e) => warnings.push(format!("keymap: bad key \"{key}\" for \"{}\": {e}", c.id)),
            }
        }
        (Self { items, keys }, warnings)
    }

    pub fn key_of(&self, id: &str) -> Option<&str> {
        self.keys.get(id).map(String::as_str)
    }
}
