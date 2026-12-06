//! Color themes. EDIT COLORS in `app/themes/fcard.json` (embedded default) or, without rebuilding,
//! in `<config_dir>/theme.json` (same format; overrides the embedded one and hot-reloads).

use std::{collections::HashMap, rc::Rc};

use fcard_io::fs;
use gpui_kit::{
    App, AppContext as _, Context, Global, Hsla, Window, black,
    component::{ActiveTheme as _, Theme, ThemeConfig, ThemeMode, ThemeSet},
    rgb,
};
use serde_json::Value;

use crate::{
    notify::{Level, notify},
    workspace::Workspace,
};

const DEFAULT: &str = include_str!("../../../themes/fcard.json");

/// Colors for the node/edge kinds of the graph view, from the `graph.*` keys of the theme.
#[derive(Clone, Copy, Debug)]
pub struct GraphPalette {
    pub dir: Hsla,
    pub class: Hsla,
    pub interface: Hsla,
    pub enum_: Hsla,
    pub note: Hsla,
    /// Fields and methods.
    pub member: Hsla,
    pub edge: Hsla,
}

#[derive(Clone, Default)]
struct Palettes(HashMap<String, GraphPalette>); // key: theme name

impl Global for Palettes {}

/// Every installed theme by name; `editor.theme` picks one (`config::theme_for`).
#[derive(Default)]
struct Themes(HashMap<String, Rc<ThemeConfig>>);

impl Global for Themes {}

/// Name of the theme in use.
fn current_name(cx: &App) -> String {
    let t = cx.theme();
    let config = if t.is_dark() {
        &t.dark_theme
    } else {
        &t.light_theme
    };
    config.name.to_string()
}

/// The graph colors of the current theme (the embedded `FCard` ones of its mode when missing).
pub fn graph_palette(cx: &App) -> GraphPalette {
    let name = current_name(cx);
    let found = cx
        .try_global::<Palettes>()
        .and_then(|p| p.0.get(&name).copied());
    let (fallback, _) = fcard_logic::config::theme_for("system", cx.theme().is_dark());
    found
        .or_else(|| {
            palettes(DEFAULT, &Palettes::default())
                .0
                .get(fallback)
                .copied()
        })
        .unwrap_or(GraphPalette {
            dir: black(),
            class: black(),
            interface: black(),
            enum_: black(),
            note: black(),
            member: black(),
            edge: black(),
        })
}

fn hex(v: Option<&Value>) -> Option<Hsla> {
    let digits = v?.as_str()?.strip_prefix('#')?;
    if digits.len() != 6 {
        return None;
    }
    u32::from_str_radix(digits, 16).ok().map(|n| rgb(n).into())
}

fn palettes(text: &str, fallback: &Palettes) -> Palettes {
    let root: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let mut out = Palettes::default();
    for theme in root
        .get("themes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(name) = theme.get("name").and_then(Value::as_str) else {
            continue;
        };
        let c = theme.get("colors");
        let get = |k: &str| hex(c.and_then(|c| c.get(k)));
        let old = fallback.0.get(name);
        let pick = |k: &str, f: fn(&GraphPalette) -> Hsla| get(k).or_else(|| old.map(f));
        let all = (
            pick("graph.dir", |p| p.dir),
            pick("graph.class", |p| p.class),
            pick("graph.interface", |p| p.interface),
            pick("graph.enum", |p| p.enum_),
            pick("graph.note", |p| p.note),
            pick("graph.member", |p| p.member),
            pick("graph.edge", |p| p.edge),
        );
        if let (
            Some(dir),
            Some(class),
            Some(interface),
            Some(enum_),
            Some(note),
            Some(member),
            Some(edge),
        ) = all
        {
            out.0.insert(
                name.to_owned(),
                GraphPalette {
                    dir,
                    class,
                    interface,
                    enum_,
                    note,
                    member,
                    edge,
                },
            );
        }
    }
    out
}

/// Parse a theme file and add (or replace, by name) its themes; on error nothing changes.
/// `apply_mode` then puts the chosen one in use.
fn install(text: &str, cx: &mut App) -> Result<(), String> {
    let set: ThemeSet = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if set.themes.is_empty() {
        return Err("no themes in file".into());
    }
    let mut all = cx.try_global::<Palettes>().cloned().unwrap_or_default();
    all.0.extend(palettes(text, &all).0);
    cx.set_global(all);
    let mut themes = cx.try_global::<Themes>().map_or_default(|t| t.0.clone());
    for config in set.themes {
        themes.insert(config.name.to_string(), Rc::new(config));
    }
    cx.set_global(Themes(themes));
    Ok(())
}

/// Used by the tests: theme names in a file.
#[cfg(test)]
fn names(text: &str) -> Vec<(String, ThemeMode)> {
    let set: ThemeSet = serde_json::from_str(text).unwrap_or_default();
    set.themes
        .into_iter()
        .map(|t| (t.name.to_string(), t.mode))
        .collect()
}

impl Workspace {
    /// Startup: embedded default now (no I/O), then the user's `theme.json` if there is one.
    pub(crate) fn init_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = install(DEFAULT, cx) {
            log::error!("embedded theme is invalid: {e}");
        }
        self.apply_mode(window, cx);
        cx.observe_window_appearance(window, Workspace::apply_mode)
            .detach();
        self.reload_theme(window, cx);
    }

    /// The theme named by the `theme` setting (`system` follows the window), then re-apply zoom.
    pub(crate) fn apply_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let os: ThemeMode = window.appearance().into();
        let (name, dark) =
            fcard_logic::config::theme_for(&self.settings.editor.theme, os.is_dark());
        let config = cx
            .try_global::<Themes>()
            .and_then(|t| t.0.get(name).cloned());
        if let Some(config) = config {
            Theme::global_mut(cx).apply_config(&config);
        }
        let mode = if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Theme::change(mode, None, cx);
        // Root paints `tokens.background` under the whole window: make it the translucent outer
        // layer. Cards and the editor use the opaque `background`.
        let alpha = f32::from(self.settings.editor.opacity.clamp(30, 100)) / 100.;
        let theme = Theme::global_mut(cx);
        theme.tokens.background = theme.background.opacity(alpha).into();
        // Every animation of the app skips itself under GPUI's reduce-motion flag.
        cx.set_reduce_motion(!self.settings.editor.animations);
        self.apply_scale(window, cx);
    }

    /// Re-read `<config_dir>/theme.json` on the background executor; a missing file means the default.
    pub(crate) fn reload_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.config_dir.join("theme.json");
        let task = cx.background_spawn(async move { fs::load(&path) });
        cx.spawn_in(window, async move |this, cx| {
            let loaded = task.await;
            this.update_in(cx, |ws, window, cx| {
                // The embedded themes stay; the user's file adds themes or overrides them by name.
                let text = loaded.map_or_else(|_| DEFAULT.to_owned(), |l| l.text);
                match install(&text, cx) {
                    Ok(()) => ws.apply_mode(window, cx),
                    Err(e) => notify(
                        window,
                        cx,
                        Level::Warn,
                        format!("theme.json: {e}. Keeping the current theme."),
                    ),
                }
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_theme_has_both_modes() {
        let n = names(DEFAULT);
        assert!(n.contains(&("FCard Paper".into(), ThemeMode::Light)));
        assert!(n.contains(&("FCard Graphite".into(), ThemeMode::Dark)));
        let p = palettes(DEFAULT, &Palettes::default());
        for (_, name, _) in fcard_logic::config::THEMES {
            assert!(n.iter().any(|(t, _)| t == name), "{name}");
            assert!(p.0.contains_key(name), "{name}");
        }
    }

    /// Without `highlight` the editor keeps the previous (light) colors in dark mode.
    #[test]
    fn embedded_themes_style_the_editor() {
        let set: ThemeSet = serde_json::from_str(DEFAULT).unwrap_or_default();
        assert_eq!(set.themes.len(), fcard_logic::config::THEMES.len());
        assert!(set.themes.iter().all(|t| t.highlight.is_some()));
    }
}
