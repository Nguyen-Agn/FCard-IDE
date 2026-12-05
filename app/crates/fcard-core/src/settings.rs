//! settings.toml: write it, open it as a tab, reload it when it changes (design 5.1 Settings, F3).

use std::{path::PathBuf, sync::Arc};

use serde_json::Value;

use fcard_io::fs;
use fcard_logic::{
    config::{Settings, default_settings_toml, next_theme, parse_settings, theme_for, with_value},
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
        self.config_dir.join("settings.toml")
    }

    pub(crate) fn tab_size(&self) -> TabSize {
        TabSize {
            tab_size: self.settings.editor.tab_size.clamp(1, 16),
            hard_tabs: false,
        }
    }

    /// Write every default (editor, keys, extras' sections) when the file is missing or
    /// still empty, then open it as a normal tab.
    pub fn open_settings_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let text = default_settings_toml(&keymap, &titles, &self.setting_defaults);
        let task = cx.background_spawn(async move {
            fs::create_dir(&dir).ok(); // fails harmlessly when it exists
            match fs::load(&create) {
                // Only an untouched file is replaced; anything the user wrote is kept.
                Ok(l) if l.text.trim().is_empty() => {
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

    /// Hub button: next theme (system, then each of `config::THEMES`), named in a notice.
    pub fn cycle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = next_theme(&self.settings.editor.theme);
        self.change_setting(("editor", "theme"), theme.into(), window, cx);
        let os: ThemeMode = window.appearance().into();
        let (name, _) = theme_for(theme, os.is_dark());
        let label = if theme == "system" {
            format!("Theme: System ({name})")
        } else {
            format!("Theme: {name}")
        };
        notify(window, cx, Level::Info, label);
    }

    /// A change made in the app: apply it now, then write only that value to settings.toml. A
    /// file that does not parse is left alone.
    pub fn change_setting(
        &mut self,
        (section, key): (&str, &str),
        value: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut settings = (*self.settings).clone();
        settings.set(section, key, value.clone());
        self.use_settings(settings, window, cx);
        let (dir, path) = (self.config_dir.clone(), self.settings_path());
        let (section, key) = (section.to_owned(), key.to_owned());
        // One write at a time: each reads what the one before it wrote.
        let before = self.settings_write.take();
        self.settings_write = Some(cx.spawn_in(window, async move |_, cx| {
            if let Some(before) = before {
                before.await;
            }
            let task = cx.background_executor().spawn(async move {
                fs::create_dir(&dir).ok(); // fails harmlessly when it exists
                let (old, format, stamp) = match fs::load(&path) {
                    Ok(l) => (l.text, l.format, Some(l.stamp)),
                    Err(_) => (String::new(), TextFormat::default(), None),
                };
                let text = with_value(&old, &section, &key, &value)
                    .map_err(|e| format!("line {}: {}", e.line, e.message))?;
                fs::save(&path, &text, format, stamp)
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            });
            let Err(e) = task.await else { return };
            let msg = format!("Not saved to settings.toml: {e}");
            cx.update(|window, cx| notify(window, cx, Level::Warn, msg))
                .ok();
        }));
    }

    fn use_settings(&mut self, settings: Settings, window: &mut Window, cx: &mut Context<Self>) {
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

    fn settings_ready(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.config_watcher.is_none() {
            self.watch_config(cx); // the folder did not exist at startup
        }
        self.open_path(path, window, cx);
    }

    /// Re-read settings.toml; a broken file keeps the old settings and reports line:column.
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
                    notify(window, cx, Level::Warn, format!("settings.toml: {w}"));
                }
                self.use_settings(settings, window, cx);
            }
            Err(e) => notify(
                window,
                cx,
                Level::Error,
                format!(
                    "settings.toml line {}, column {}: {}. Keeping the previous settings; fix the file and save it.",
                    e.line, e.column, e.message
                ),
            ),
        }
    }
}
