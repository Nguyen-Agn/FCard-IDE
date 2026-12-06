//! The Settings page: switches and steppers over settings.toml, which stays the one source.

use fcard_logic::config::THEMES;
use gpui_kit::{
    App, Context, Entity, ParentElement as _, SharedString, Styled as _,
    component::{
        ActiveTheme as _, Sizable as _,
        button::{Button, ButtonVariants},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};
use serde_json::Value;

use crate::workspace::Workspace;

/// `section.key` and the value a click writes.
#[derive(Clone)]
struct Choice {
    section: String,
    key: String,
    value: Value,
}

fn button(ws: &Entity<Workspace>, label: &str, on: bool, choice: Choice) -> Button {
    let ws = ws.clone();
    let id = format!("set-{}-{}-{label}", choice.section, choice.key);
    Button::new(SharedString::from(id))
        .small()
        .label(SharedString::from(label.to_owned()))
        .when(on, ButtonVariants::primary)
        .on_click(move |_, window, cx| {
            let c = choice.clone();
            ws.update(cx, |ws, cx| {
                ws.change_setting((&c.section, &c.key), c.value, window, cx);
            });
        })
}

/// The controls for one value: a switch for booleans, `−`/`+` for numbers within `limits`.
fn controls(
    ws: &Entity<Workspace>,
    (section, key): (&str, &str),
    value: &Value,
) -> Option<gpui_kit::Div> {
    let choice = |value: Value| Choice {
        section: section.to_owned(),
        key: key.to_owned(),
        value,
    };
    let row = h_flex().gap_2().items_center();
    if let Some(on) = value.as_bool() {
        let label = if on { "On" } else { "Off" };
        return Some(row.child(button(ws, label, on, choice((!on).into()))));
    }
    let (low, high, by) = match key {
        "font_size" => (6, 40, 1),
        "tab_size" => (1, 16, 1),
        "opacity" => (30, 100, 5),
        _ => (1, 99, 1),
    };
    let shown = value.to_string();
    // Font sizes are floats; the step is always a whole number.
    #[expect(clippy::cast_possible_truncation, reason = "a small setting value")]
    let now = value.as_f64()?.round() as i64;
    let step = |label, to: i64| button(ws, label, false, choice(to.clamp(low, high).into()));
    Some(
        row.child(step("−", now - by))
            .child(
                div()
                    .w_10()
                    .flex()
                    .justify_center()
                    .child(SharedString::from(shown)),
            )
            .child(step("+", now + by)),
    )
}

fn line(title: String, control: gpui_kit::Div) -> gpui_kit::Div {
    h_flex()
        .gap_4()
        .items_center()
        .justify_between()
        .child(SharedString::from(title))
        .child(control)
}

/// `tab_size` → `Tab size`.
fn title(key: &str) -> String {
    let words = key.replace('_', " ");
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

impl Workspace {
    /// The switches and numbers of the editor and of every extra's section.
    fn setting_rows(&self, ws: &Entity<Workspace>) -> Vec<gpui_kit::Div> {
        let editor = serde_json::to_value(&self.settings.editor).unwrap_or_default();
        let mut sections = vec![("editor".to_owned(), editor)];
        for (name, defaults) in &self.setting_defaults {
            let mut merged = defaults.clone();
            let own = self.settings.sections.get(name).and_then(Value::as_object);
            if let (Some(m), Some(own)) = (merged.as_object_mut(), own) {
                m.extend(own.clone());
            }
            sections.push((name.clone(), merged));
        }
        let mut rows = Vec::new();
        for (section, values) in sections {
            let Some(values) = values.as_object() else {
                continue;
            };
            let found: Vec<_> = values
                .iter()
                .filter_map(|(key, v)| Some((key, controls(ws, (&section, key), v)?)))
                .collect();
            if found.is_empty() {
                continue;
            }
            rows.push(
                div()
                    .pt_2()
                    .font_weight(gpui_kit::FontWeight::BOLD)
                    .child(SharedString::from(title(&section))),
            );
            rows.extend(found.into_iter().map(|(key, c)| line(title(key), c)));
        }
        rows
    }

    fn theme_row(&self, ws: &Entity<Workspace>) -> gpui_kit::Div {
        let keys = std::iter::once("system").chain(THEMES.iter().map(|t| t.0));
        let buttons = keys.map(|key| {
            let choice = Choice {
                section: "editor".into(),
                key: "theme".into(),
                value: key.into(),
            };
            button(ws, key, self.settings.editor.theme == key, choice)
        });
        v_flex()
            .gap_1()
            .child("Theme")
            .child(h_flex().flex_wrap().gap_1().children(buttons))
    }

    pub(crate) fn render_settings(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ws = cx.entity();
        let muted = cx.theme().muted_foreground;
        let open = Button::new("settings-open-file")
            .small()
            .label("Open TOML")
            .on_click(cx.listener(|ws, _, window, cx| ws.open_settings_file(window, cx)));
        let rows = self.setting_rows(&ws);
        let themes = self.theme_row(&ws);
        let note = |_: &App| {
            div()
                .text_xs()
                .text_color(muted)
                .child("Keys, excluded folders and lists are edited in the TOML file.")
        };
        div()
            .id("settings-page")
            .size_full()
            .overflow_y_scroll()
            .child(
                v_flex().w_full().p_4().items_center().child(
                    v_flex()
                        .w_full()
                        .max_w(px(560.))
                        .gap_2()
                        .child(h_flex().justify_end().child(open))
                        .child(themes)
                        .children(rows)
                        .child(note(cx)),
                ),
            )
    }
}
