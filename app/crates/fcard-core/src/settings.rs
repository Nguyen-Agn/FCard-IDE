//! settings.json: open it as a tab, reload it when it changes (design 5.1 Settings, F3).

use std::{path::PathBuf, sync::Arc};

use fcard_io::fs;
use fcard_logic::{
    config::{default_settings_json, next_theme, parse_settings, theme_for, with_theme},
    text::TextFormat,
};
use gpui_kit::{
    AppContext as _, Context, Window,
    component::{ThemeMode, input::TabSize},
};

use crate::{
    contracts::WorkspaceEvent,
    notify::{Level, notify},
    workspace::Workspace,
};

impl Workspace {
    pub fn settings_path(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }

    pub(crate) fn tab_size(&self) -> TabSize {
        TabSize {
            tab_size: self.settings.editor.tab_size.clamp(1, 16),
            hard_tabs: false,
        }
    }

    /// Ctrl+, : write every default (editor, keys, extras' sections) when the file is missing or
    /// still `{}`, then open it as a normal tab.
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (dir, path) = (self.config_dir.clone(), self.settings_path());
        let create = path.clone();
        // Every command, unbound ones as "", so the file shows what can be bound.
        let items = &self.commands.items;
        let keymap = items
            .iter()
            .map(|c| {
                (
                    c.id.to_owned(),
                    c.default_key.unwrap_or_default().to_owned(),
                )
            })
            .collect();
        let titles = items
            .iter()
            .map(|c| (c.id.to_owned(), c.title.to_owned()))
            .collect();
        let text = default_settings_json(&keymap, &titles, &self.setting_defaults);
        let task = cx.background_spawn(async move {
            fs::create_dir(&dir).ok(); // fails harmlessly when it exists
            match fs::load(&create) {
                // Only an untouched file is replaced; anything the user wrote is kept.
                Ok(l) if l.text.trim() == "{}" => {
                    fs::save(&create, &text, l.format, Some(l.stamp)).ok();
                }
                Ok(_) => {}
                Err(_) => {
                    fs::create_file(&create, &text).ok();
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            task.await;
            this.update_in(cx, |ws, window, cx| ws.settings_ready(path, window, cx))
                .ok();
        })
        .detach();
    }

    /// Hub button: next theme (system, then each of `config::THEMES`), shown at once, named in a
    /// notice and kept in settings.json (the reload that follows the write confirms it).
    pub fn cycle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = next_theme(&self.settings.editor.theme);
        let mut settings = (*self.settings).clone();
        theme.clone_into(&mut settings.editor.theme);
        self.settings = Arc::new(settings);
        self.apply_mode(window, cx);
        let os: ThemeMode = window.appearance().into();
        let (name, _) = theme_for(theme, os.is_dark());
        let label = if theme == "system" {
            format!("Theme: System ({name})")
        } else {
            format!("Theme: {name}")
        };
        notify(window, cx, Level::Info, label);
        cx.notify();
        let (dir, path) = (self.config_dir.clone(), self.settings_path());
        let task = cx.background_spawn(async move {
            fs::create_dir(&dir).ok(); // fails harmlessly when it exists
            let (old, format, stamp) = match fs::load(&path) {
                Ok(l) => (l.text, l.format, Some(l.stamp)),
                Err(_) => (String::new(), TextFormat::default(), None),
            };
            let text = with_theme(&old, theme).map_err(|e| e.message)?;
            fs::save(&path, &text, format, stamp)
                .map(|_| ())
                .map_err(|e| e.to_string())
        });
        cx.spawn_in(window, async move |_, cx| {
            let Err(e) = task.await else { return };
            let msg = format!("Theme not saved to settings.json: {e}");
            cx.update(|window, cx| notify(window, cx, Level::Warn, msg))
                .ok();
        })
        .detach();
    }

    fn settings_ready(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.config_watcher.is_none() {
            self.watch_config(cx); // the folder did not exist at startup
        }
        self.open_path(path, window, cx);
    }

    /// Re-read settings.json; a broken file keeps the old settings and reports line:column.
    pub(crate) fn reload_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.settings_path();
        let task = cx.background_spawn(async move { fs::load(&path) });
        cx.spawn_in(window, async move |this, cx| {
            let loaded = task.await;
            this.update_in(cx, |ws, window, cx| {
                ws.settings_loaded(loaded.map(|l| l.text), window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn settings_loaded(
        &mut self,
        text: Result<String, fs::LoadError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(text) = text else {
            return; // file missing or unreadable: keep what we have
        };
        match parse_settings(&text) {
            Ok((settings, warnings)) => {
                for w in warnings {
                    notify(window, cx, Level::Warn, format!("settings.json: {w}"));
                }
                let settings = Arc::new(settings);
                self.settings = settings.clone();
                self.apply_mode(window, cx);
                let tab = self.tab_size();
                for doc in &self.docs {
                    doc.state.update(cx, |s, cx| s.set_tab_size(tab, cx));
                }
                self.emit(WorkspaceEvent::SettingsChanged(settings), window, cx);
                cx.notify();
            }
            Err(e) => notify(
                window,
                cx,
                Level::Error,
                format!(
                    "settings.json line {}, column {}: {}. Keeping the previous settings; fix the file and save it.",
                    e.line, e.column, e.message
                ),
            ),
        }
    }
}
