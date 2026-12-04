//! Rename (F2 in an editor) and Format (Ctrl+Shift+I) through jdtls [C4].

use std::path::{Path, PathBuf};

use fcard_core::{Command, ExtraHost, Level, Workspace, notify};
use fcard_logic::lsp::path_to_uri;
use gpui_kit::{
    App, AppContext as _, Entity, KeyBinding, ParentElement as _, Window, actions,
    component::{
        WindowExt as _,
        button::{Button, ButtonVariants as _},
        dialog::DialogFooter,
        input::{EditorState, Input, InputEvent, InputState, Position, Rope, RopeExt as _},
    },
};
use lsp_types::{TextEdit, WorkspaceEdit};
use serde_json::{Value, json};

use crate::{convert, edits, server};

actions!(fcard_java, [RenameSymbol, FormatDocument]);

fn always(_: &App) -> bool {
    true
}

pub fn register(host: &mut ExtraHost, cx: &mut App) {
    // F2 is also the tree's rename key: the editor-only context binding wins while an editor
    // has focus, the tree's plain binding everywhere else.
    host.command(Command {
        id: "java-rename",
        action: Box::new(RenameSymbol),
        title: "Rename Symbol",
        icon: "icons/pencil.svg",
        default_key: None,
        hub: None,
        enabled: always,
    });
    cx.bind_keys([KeyBinding::new(
        "f2",
        RenameSymbol,
        Some("Input && mode == editor"),
    )]);
    host.command(Command {
        id: "java-format",
        action: Box::new(FormatDocument),
        title: "Format Document",
        icon: "icons/wand-sparkles.svg",
        default_key: Some("ctrl-shift-i"),
        hub: None,
        enabled: always,
    });
    cx.on_action(|_: &RenameSymbol, cx| on_active(cx, rename));
    cx.on_action(|_: &FormatDocument, cx| on_active(cx, format));
}

/// Run on the active window, deferred: the window is busy dispatching the action.
fn on_active(cx: &mut App, f: fn(&mut Window, &mut App)) {
    cx.defer(move |cx| {
        let window = cx.active_window().or_else(|| cx.windows().first().copied());
        if let Some(window) = window {
            window.update(cx, |_, window, cx| f(window, cx)).ok();
        }
    });
}

/// The active Java document: path, editor, text, cursor (editor columns).
fn active(cx: &App) -> Option<(PathBuf, Entity<EditorState>, Rope, Position)> {
    let ws = Workspace::global(cx);
    let doc = ws.read(cx).active_document().filter(|d| d.is_ready())?;
    if !server::is_java(&doc.path) {
        return None;
    }
    let editor = doc.editor().clone();
    let s = editor.read(cx);
    let (text, pos) = (s.text().clone(), s.cursor_position());
    Some((doc.path.clone(), editor, text, pos))
}

fn doc_id(path: &std::path::Path) -> Value {
    json!({"uri": path_to_uri(&path.to_string_lossy())})
}

/// Suggested name from a `prepareRename` result; `None` = the position cannot be renamed.
pub fn placeholder(text: &Rope, v: &Value) -> Option<String> {
    if v.is_null() {
        return None;
    }
    if let Some(p) = v.get("placeholder").and_then(Value::as_str) {
        return Some(p.to_owned());
    }
    let range = v.get("range").unwrap_or(v);
    let r: lsp_types::Range = serde_json::from_value(range.clone()).ok()?;
    let r = convert::range_to_editor(text, r);
    if r.start.line != r.end.line {
        return Some(String::new());
    }
    let line = text
        .slice_line(usize::try_from(r.start.line).unwrap_or(usize::MAX))
        .to_string();
    let skip = usize::try_from(r.start.character).unwrap_or(0);
    let take = usize::try_from(r.end.character.saturating_sub(r.start.character)).unwrap_or(0);
    Some(line.chars().skip(skip).take(take).collect())
}

fn rename(window: &mut Window, cx: &mut App) {
    let Some((path, _, text, pos)) = active(cx) else {
        return;
    };
    let params = json!({"textDocument": doc_id(&path), "position": convert::to_lsp(&text, pos)});
    let Some(rx) = server::request(&path, &text, ("textDocument/prepareRename", &params), cx)
    else {
        notify(window, cx, Level::Info, "Java server is not ready");
        return;
    };
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let v = server::value(rx).await;
        handle
            .update(cx, |_, window, cx| match placeholder(&text, &v) {
                Some(name) => prompt(path, params, name, window, cx),
                None => notify(window, cx, Level::Info, "Nothing to rename here"),
            })
            .ok();
    })
    .detach();
}

/// Ask for the new name, then send `textDocument/rename`.
fn prompt(path: PathBuf, params: Value, name: String, window: &mut Window, cx: &mut App) {
    let input = cx.new(|cx| InputState::new(window, cx));
    input.update(cx, |i, cx| {
        i.set_value(name, window, cx);
        i.focus(window, cx);
    });
    let go = {
        let input = input.clone();
        move |window: &mut Window, cx: &mut App| {
            let new_name = input.read(cx).value().to_string();
            window.close_dialog(cx);
            if !new_name.trim().is_empty() {
                send_rename(
                    &path,
                    params.clone(),
                    new_name.trim().to_owned(),
                    window,
                    cx,
                );
            }
        }
    };
    let on_enter = go.clone();
    window
        .subscribe(&input, cx, move |_, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                on_enter(window, cx);
            }
        })
        .detach();
    window.open_dialog(cx, move |dialog, _, _| {
        let go = go.clone();
        let ok = Button::new("rename-ok")
            .label("Rename")
            .primary()
            .on_click(move |_, window, cx| go(window, cx));
        dialog
            .title("Rename Symbol")
            .child(Input::new(&input))
            .footer(DialogFooter::new().child(ok))
    });
}

fn send_rename(
    path: &Path,
    mut params: Value,
    new_name: String,
    window: &mut Window,
    cx: &mut App,
) {
    let Some((_, _, text, _)) = active(cx) else {
        return;
    };
    if let Some(o) = params.as_object_mut() {
        o.insert("newName".into(), Value::String(new_name));
    }
    let Some(rx) = server::request(path, &text, ("textDocument/rename", &params), cx) else {
        return;
    };
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let v = server::value(rx).await;
        handle
            .update(cx, |_, window, cx| {
                match serde_json::from_value::<WorkspaceEdit>(v) {
                    Ok(edit) if edits::apply(&edit, window, cx) => {}
                    _ => notify(window, cx, Level::Warn, "Rename failed"),
                }
            })
            .ok();
    })
    .detach();
}

fn format(window: &mut Window, cx: &mut App) {
    let Some((path, _, text, _)) = active(cx) else {
        return;
    };
    // shortcut: editor settings expose no tab size to read; jdtls gets 4 / spaces.
    let params = json!({
        "textDocument": doc_id(&path),
        "options": {"tabSize": 4, "insertSpaces": true},
    });
    let Some(rx) = server::request(&path, &text, ("textDocument/formatting", &params), cx) else {
        notify(window, cx, Level::Info, "Java server is not ready");
        return;
    };
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let v = server::value(rx).await;
        let list: Vec<TextEdit> = serde_json::from_value(v).unwrap_or_default();
        handle
            .update(cx, |_, window, cx| {
                if !list.is_empty() {
                    edits::apply_file(path, list, window, cx);
                }
            })
            .ok();
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_from_range_with_emoji() {
        let text = Rope::from("String s = \"😀\"; int foo;\n");
        // UTF-16 columns of "foo": the emoji takes 2 units.
        let v = json!({"start": {"line": 0, "character": 21}, "end": {"line": 0, "character": 24}});
        assert_eq!(placeholder(&text, &v).as_deref(), Some("foo"));
        assert_eq!(placeholder(&text, &Value::Null), None);
        let v = json!({"range": v, "placeholder": "bar"});
        assert_eq!(placeholder(&text, &v).as_deref(), Some("bar"));
    }
}
