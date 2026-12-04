//! Quick Fix (Ctrl+.) and completion auto-import through jdtls (design 7.2, C4).
//!
//! The editor offers no hook after a completion is inserted, so `watch_imports` listens to
//! the editor's edit events and recognises the insertion by its start and text.

use std::{
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    str::FromStr,
};

use anyhow::Result;
use fcard_core::Level;
use fcard_logic::lsp::path_to_uri;
use gpui_kit::base::input::{DiagnosticEntry, DiagnosticSeverity};
use gpui_kit::{
    App, AppContext as _, AsyncApp, AsyncWindowContext, Entity, SharedString, Task, Window,
    component::input::{CodeActionProvider, EditorState, InputEditsEvent, Rope, RopeExt as _},
};
use lsp_types::{
    CodeAction, CodeActionOrCommand, CompletionItem, CompletionResponse, CompletionTextEdit,
    Diagnostic, NumberOrString, TextEdit, Uri, WorkspaceEdit,
};
use serde_json::{Value, json};

use crate::{convert, edits, server};

/// A completion jdtls offered: where it starts, what it inserts, and the item as jdtls sent it.
pub struct Pending {
    start: usize,
    new_text: String,
    raw: CompletionItem,
}

pub type Last = Rc<RefCell<Vec<Pending>>>;

/// Index the items of a completion response (LSP ranges) against the text they were asked on.
pub fn pending(text: &Rope, resp: &CompletionResponse) -> Vec<Pending> {
    let items = match resp {
        CompletionResponse::Array(items) => items,
        CompletionResponse::List(list) => &list.items,
    };
    items
        .iter()
        .filter_map(|item| {
            let (range, new_text) = match item.text_edit.as_ref()? {
                CompletionTextEdit::Edit(e) => (e.range, &e.new_text),
                CompletionTextEdit::InsertAndReplace(e) => (e.replace, &e.new_text),
            };
            let start = text.position_to_offset(&convert::to_editor(text, range.start));
            Some(Pending {
                start,
                new_text: new_text.clone(),
                raw: item.clone(),
            })
        })
        .collect()
}

/// The pending items an insertion of `inserted` at byte `start` could have come from.
fn matching<'a>(last: &'a [Pending], start: usize, inserted: &str) -> Vec<&'a Pending> {
    last.iter()
        .filter(|p| p.start == start && p.new_text == inserted)
        .take(8)
        .collect()
}

fn workspace_edit(path: &str, mut edits: Vec<TextEdit>) -> Option<WorkspaceEdit> {
    // Later ranges first, so earlier positions stay valid.
    edits.sort_by_key(|e| std::cmp::Reverse((e.range.start.line, e.range.start.character)));
    let uri = Uri::from_str(&path_to_uri(path)).ok()?;
    Some(WorkspaceEdit {
        changes: Some(HashMap::from([(uri, edits)])),
        ..WorkspaceEdit::default()
    })
}

/// After a listed completion is inserted, resolve it and apply its `additionalTextEdits`
/// (the import); then tell jdtls which item was chosen.
pub fn watch_imports(path: PathBuf, editor: &Entity<EditorState>, last: Last, cx: &mut App) {
    cx.subscribe(editor, move |_, ev: &InputEditsEvent, cx| {
        for (edit, after) in ev.edits() {
            let Some(slice) = after.try_slice(edit.start_byte..edit.new_end_byte).ok() else {
                continue;
            };
            let inserted = slice.to_string();
            let items: Vec<CompletionItem> = matching(&last.borrow(), edit.start_byte, &inserted)
                .into_iter()
                .map(|p| p.raw.clone())
                .collect();
            if items.is_empty() {
                continue;
            }
            last.borrow_mut().clear();
            let (path, text) = (path.clone(), after.clone());
            cx.spawn(async move |cx| import(&path, &text, items, cx).await)
                .detach();
        }
    })
    .detach();
}

async fn ask(path: &Path, text: &Rope, method: &str, params: Value, cx: &mut AsyncApp) -> Value {
    let rx = cx.update(|cx| server::request(path, text, (method, &params), cx));
    match rx {
        Some(rx) => server::value(rx).await,
        None => Value::Null,
    }
}

async fn import(path: &Path, text: &Rope, items: Vec<CompletionItem>, cx: &mut AsyncApp) {
    let mut resolved = Vec::new();
    for item in items {
        let v = ask(path, text, "completionItem/resolve", json!(item), cx).await;
        resolved.push(serde_json::from_value::<CompletionItem>(v).unwrap_or(item));
    }
    let edits_of = |i: &CompletionItem| i.additional_text_edits.clone().unwrap_or_default();
    let Some(first) = resolved.first() else {
        return;
    };
    let wanted = edits_of(first);
    // Same label, different packages (java.util.List / java.awt.List): the editor does not
    // say which was chosen, so import nothing; Quick Fix offers the choice.
    let ambiguous = resolved.iter().any(|i| edits_of(i) != wanted);
    if let Some(cmd) = first.command.as_ref() {
        let params = json!({"command": cmd.command, "arguments": cmd.arguments});
        ask(path, text, "workspace/executeCommand", params, cx).await;
    }
    let path = path.to_string_lossy().into_owned();
    cx.update(|cx| {
        let Some(handle) = cx.active_window() else {
            return;
        };
        let edit = if ambiguous {
            None
        } else {
            workspace_edit(&path, wanted)
        };
        let _ = handle.update(cx, |_, window, cx| match edit {
            Some(e) => {
                if !edits::apply(&e, window, cx) {
                    log::warn!("auto-import not applied");
                }
            }
            None if ambiguous => fcard_core::notify(
                window,
                cx,
                Level::Info,
                "Several imports match; use Quick Fix (Ctrl+.) to pick one",
            ),
            None => {}
        });
    });
}

pub struct Actions {
    pub path: PathBuf,
}

/// The editor's diagnostic as jdtls sent it, with the range back in UTF-16.
fn lsp_diagnostic(text: &Rope, e: &DiagnosticEntry) -> Diagnostic {
    let d = &e.diagnostic;
    let severity = match d.severity {
        DiagnosticSeverity::Error => lsp_types::DiagnosticSeverity::ERROR,
        DiagnosticSeverity::Warning => lsp_types::DiagnosticSeverity::WARNING,
        DiagnosticSeverity::Info => lsp_types::DiagnosticSeverity::INFORMATION,
        DiagnosticSeverity::Hint => lsp_types::DiagnosticSeverity::HINT,
    };
    Diagnostic {
        range: lsp_types::Range::new(
            convert::to_lsp(text, d.range.start),
            convert::to_lsp(text, d.range.end),
        ),
        severity: Some(severity),
        code: d.code.as_ref().map(|c| {
            c.parse::<i32>().map_or_else(
                |_| NumberOrString::String(c.to_string()),
                NumberOrString::Number,
            )
        }),
        source: d.source.as_ref().map(ToString::to_string),
        message: d.message.to_string(),
        data: d.data.clone(),
        ..Diagnostic::default()
    }
}

/// A command result or argument is applicable only if it looks like a `WorkspaceEdit`.
fn as_edit(v: &Value) -> Option<WorkspaceEdit> {
    let o = v.as_object()?;
    if !o.contains_key("changes") && !o.contains_key("documentChanges") {
        return None;
    }
    serde_json::from_value(v.clone()).ok()
}

fn apply_edit(e: &WorkspaceEdit, cx: &mut AsyncWindowContext) -> bool {
    cx.update(|window, cx| edits::apply(e, window, cx))
        .unwrap_or(false)
}

async fn run(path: &Path, text: &Rope, mut action: CodeAction, cx: &mut AsyncWindowContext) {
    if action.edit.is_none() && action.data.is_some() {
        let v = cx
            .update(|_, cx| server::request(path, text, ("codeAction/resolve", &json!(action)), cx))
            .ok()
            .flatten();
        if let Some(rx) = v {
            let v = server::value(rx).await;
            action = serde_json::from_value(v).unwrap_or(action);
        }
    }
    if let Some(e) = &action.edit {
        apply_edit(e, cx);
    }
    let Some(cmd) = action.command else { return };
    // The client-side commands of jdtls carry the edit as their argument.
    if cmd.command == "java.apply.workspaceEdit" {
        for e in cmd.arguments.iter().flatten().filter_map(as_edit) {
            apply_edit(&e, cx);
        }
        return;
    }
    let params = json!({"command": cmd.command, "arguments": cmd.arguments});
    let rx = cx
        .update(|_, cx| server::request(path, text, ("workspace/executeCommand", &params), cx))
        .ok()
        .flatten();
    if let Some(rx) = rx {
        // e.g. `java.action.organizeImports` answers with an edit; others send `workspace/applyEdit`.
        if let Some(e) = as_edit(&server::value(rx).await) {
            apply_edit(&e, cx);
        }
    }
}

/// The code action menu takes its width from the first row only: pad that title with no-break
/// spaces to the longest one, so no row is cut. Titles are display only (`run` never reads them).
/// shortcut: exact for the monospace menu font only; drop once the menu measures its widest row.
fn widen_first(actions: &mut [CodeAction]) {
    let widest = actions
        .iter()
        .map(|a| a.title.chars().count())
        .max()
        .unwrap_or(0);
    if let Some(first) = actions.first_mut() {
        let pad = widest.saturating_sub(first.title.chars().count());
        first.title.extend(std::iter::repeat_n('\u{a0}', pad));
    }
}

impl CodeActionProvider for Actions {
    fn id(&self) -> SharedString {
        "jdtls".into()
    }

    fn code_actions(
        &self,
        state: Entity<EditorState>,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<CodeAction>>> {
        let s = state.read(cx);
        let text = s.text().clone();
        let diagnostics: Vec<Diagnostic> = s.diagnostics().map_or_else(Vec::new, |set| {
            set.range(range.start..range.end.max(range.start.saturating_add(1)))
                .filter(|e| e.range.end >= range.start)
                .map(|e| lsp_diagnostic(&text, e))
                .collect()
        });
        let params = json!({
            "textDocument": {"uri": path_to_uri(&self.path.to_string_lossy())},
            "range": {
                "start": convert::offset_to_lsp(&text, range.start),
                "end": convert::offset_to_lsp(&text, range.end),
            },
            "context": {"diagnostics": diagnostics},
        });
        let Some(rx) = server::request(&self.path, &text, ("textDocument/codeAction", &params), cx)
        else {
            return Task::ready(Ok(Vec::new()));
        };
        cx.background_spawn(async move {
            let v = server::value(rx).await;
            let list = serde_json::from_value::<Option<Vec<CodeActionOrCommand>>>(v)
                .ok()
                .flatten()
                .unwrap_or_default();
            let mut actions: Vec<CodeAction> = list
                .into_iter()
                .map(|a| match a {
                    CodeActionOrCommand::CodeAction(a) => a,
                    CodeActionOrCommand::Command(c) => CodeAction {
                        title: c.title.clone(),
                        command: Some(c),
                        ..CodeAction::default()
                    },
                })
                .collect();
            widen_first(&mut actions);
            Ok(actions)
        })
    }

    fn perform_code_action(
        &self,
        state: Entity<EditorState>,
        action: CodeAction,
        _: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<()>> {
        let path = self.path.clone();
        // Called inside the editor's own update: read its text only once the task runs.
        window.spawn(cx, async move |cx| {
            let Ok(text) = cx.update(|_, cx| state.read(cx).text().clone()) else {
                return Ok(());
            };
            run(&path, &text, action, cx).await;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_action_is_as_wide_as_the_widest() {
        let act = |t: &str| CodeAction {
            title: t.into(),
            ..CodeAction::default()
        };
        let mut actions = vec![
            act("Add Javadoc"),
            act("Generate Getters and Setters"),
            act("x"),
        ];
        widen_first(&mut actions);
        let n = |a: &CodeAction| a.title.chars().count();
        assert_eq!(actions.first().map(n), actions.get(1).map(n));
        assert!(
            actions
                .first()
                .is_some_and(|a| a.title.starts_with("Add Javadoc\u{a0}"))
        );
        widen_first(&mut []);
    }
    use lsp_types::{Position, Range as LspRange};

    fn item(label: &str, line: u32, col: (u32, u32)) -> CompletionItem {
        CompletionItem {
            label: label.into(),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(
                LspRange::new(Position::new(line, col.0), Position::new(line, col.1)),
                label.into(),
            ))),
            ..CompletionItem::default()
        }
    }

    #[test]
    fn pending_matches_by_start_and_text() {
        let text = Rope::from("class A {\n  Li\n}\n");
        let resp = CompletionResponse::Array(vec![item("List", 1, (2, 4)), item("Lib", 1, (2, 4))]);
        let p = pending(&text, &resp);
        let start = text.to_string().find("Li").unwrap();
        assert_eq!(matching(&p, start, "List").len(), 1);
        assert!(matching(&p, start + 1, "List").is_empty());
        assert!(matching(&p, start, "Li").is_empty());
    }

    #[test]
    fn pending_converts_utf16_columns() {
        // The emoji is two UTF-16 units but one character: LSP column 5 is character 4.
        let text = Rope::from("//😀 Li\n");
        let resp = CompletionResponse::Array(vec![item("List", 0, (5, 7))]);
        let p = pending(&text, &resp);
        assert_eq!(p.first().map(|p| p.start), text.to_string().find("Li"));
    }

    #[test]
    fn edits_apply_bottom_up() {
        let e = |l| {
            TextEdit::new(
                LspRange::new(Position::new(l, 0), Position::new(l, 0)),
                String::new(),
            )
        };
        let w = workspace_edit("/a/B.java", vec![e(1), e(5), e(3)]).unwrap();
        let lines: Vec<u32> = w
            .changes
            .unwrap()
            .into_values()
            .next()
            .unwrap()
            .iter()
            .map(|e| e.range.start.line)
            .collect();
        assert_eq!(lines, [5, 3, 1]);
    }

    #[test]
    fn only_edit_shaped_values_apply() {
        assert!(as_edit(&json!({"changes": {}})).is_some());
        assert!(as_edit(&json!({"x": 1})).is_none());
        assert!(as_edit(&Value::Null).is_none());
    }
}
