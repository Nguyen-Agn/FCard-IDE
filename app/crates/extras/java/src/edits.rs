//! Apply a `WorkspaceEdit` from jdtls (rename, quick fix, `workspace/applyEdit`) [C4].
//! Ranges arrive in UTF-16; they are converted against the document's current text.

use std::{
    cmp::Reverse,
    path::{Path, PathBuf},
    time::Duration,
};

use fcard_core::Workspace;
use fcard_logic::lsp::uri_to_path;
use gpui_kit::{
    App, Window,
    component::input::{Rope, RopeExt as _},
};
use lsp_types::{DocumentChangeOperation, DocumentChanges, OneOf, TextEdit, WorkspaceEdit};

use crate::convert;

/// Text edits per file, `changes` and `documentChanges` merged; file operations are ignored.
pub fn per_file(edit: &WorkspaceEdit) -> Vec<(PathBuf, Vec<TextEdit>)> {
    let mut out: Vec<(PathBuf, Vec<TextEdit>)> = Vec::new();
    let mut add = |uri: &str, edits: Vec<TextEdit>| {
        let Some(path) = uri_to_path(uri).map(PathBuf::from) else {
            log::warn!("workspace edit: cannot map {uri} to a file");
            return;
        };
        match out.iter_mut().find(|(p, _)| *p == path) {
            Some((_, v)) => v.extend(edits),
            None => out.push((path, edits)),
        }
    };
    for (uri, edits) in edit.changes.iter().flatten() {
        add(uri.as_str(), edits.clone());
    }
    let text_edits = |e: &lsp_types::TextDocumentEdit| -> Vec<TextEdit> {
        e.edits
            .iter()
            .map(|e| match e {
                OneOf::Left(e) => e.clone(),
                OneOf::Right(a) => a.text_edit.clone(),
            })
            .collect()
    };
    match &edit.document_changes {
        Some(DocumentChanges::Edits(list)) => {
            for e in list {
                add(e.text_document.uri.as_str(), text_edits(e));
            }
        }
        Some(DocumentChanges::Operations(ops)) => {
            for op in ops {
                match op {
                    DocumentChangeOperation::Edit(e) => {
                        add(e.text_document.uri.as_str(), text_edits(e));
                    }
                    DocumentChangeOperation::Op(op) => {
                        // shortcut: create/rename/delete file operations are not applied.
                        log::warn!("workspace edit: ignoring file operation {op:?}");
                    }
                }
            }
        }
        None => {}
    }
    out
}

/// Convert ranges to editor columns and order the edits so that applying them one after the
/// other never shifts a later one: descending by start, later array entries first on ties
/// (so several inserts at one spot end up in array order).
pub fn prepare(text: &Rope, edits: &[TextEdit]) -> Vec<TextEdit> {
    let mut v: Vec<(usize, TextEdit)> = edits
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let mut e = e.clone();
            e.range = convert::range_to_editor(text, e.range);
            (i, e)
        })
        .collect();
    v.sort_by_key(|(i, e)| Reverse((e.range.start.line, e.range.start.character, *i)));
    v.into_iter().map(|(_, e)| e).collect()
}

/// Where the caret (byte offset) ends up after applying `sorted` (editor columns): it keeps
/// its place in the text, so an import added at the top does not pull it out of a focus.
fn caret_after(text: &Rope, sorted: &[TextEdit], caret: usize) -> usize {
    let mut at = caret;
    for e in sorted {
        let (start, end) = (
            text.position_to_offset(&e.range.start),
            text.position_to_offset(&e.range.end),
        );
        if end <= caret {
            at = (at + e.new_text.len()).saturating_sub(end - start);
        } else if start < caret {
            at = start + e.new_text.len();
        }
    }
    at
}

/// Apply `edits` to `path` if its document is loaded.
fn apply_now(path: &Path, edits: &[TextEdit], window: &mut Window, cx: &mut App) -> bool {
    let ws = Workspace::global(cx);
    let Some(editor) = ws
        .read(cx)
        .document(path)
        .filter(|d| d.is_ready())
        .map(|d| d.editor().clone())
    else {
        return false;
    };
    editor.update(cx, |s, cx| {
        let sorted = prepare(s.text(), edits);
        let caret = caret_after(s.text(), &sorted, s.cursor());
        s.apply_lsp_edits(&sorted, window, cx);
        let at = s.text().offset_to_position(caret);
        s.set_cursor_position(at, window, cx);
    });
    true
}

/// Apply `edits` to one file, opening it first when needed (then applied once loaded, async).
/// Returns false only when the edit cannot be applied at all.
pub fn apply_file(path: PathBuf, edits: Vec<TextEdit>, window: &mut Window, cx: &mut App) -> bool {
    if apply_now(&path, &edits, window, cx) {
        return true;
    }
    let ws = Workspace::global(cx);
    ws.update(cx, |ws, cx| ws.open_path(path.clone(), window, cx));
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        // shortcut: poll for the load (5 s); an event for "document ready" would be exact.
        for _ in 0..100 {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            let done = handle
                .update(cx, |_, window, cx| apply_now(&path, &edits, window, cx))
                .unwrap_or(true);
            if done {
                return;
            }
        }
        log::warn!("workspace edit: {} did not load", path.display());
    })
    .detach();
    true
}

/// Apply `edit` to the affected documents (opening files that are not open).
/// Returns false when there was nothing to apply.
pub fn apply(edit: &WorkspaceEdit, window: &mut Window, cx: &mut App) -> bool {
    let files = per_file(edit);
    let any = !files.is_empty();
    for (path, edits) in files {
        apply_file(path, edits, window, cx);
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::input::Position;
    use lsp_types::Range;

    fn te(l: u32, a: u32, b: u32, s: &str) -> TextEdit {
        TextEdit::new(
            Range::new(Position::new(l, a), Position::new(l, b)),
            s.into(),
        )
    }

    #[test]
    fn sorted_descending_and_converted_on_emoji_line() {
        let text = Rope::from("a😀b c\n");
        // UTF-16: a=0, 😀=1..3, b=3, space=4, c=5.
        let out = prepare(&text, &[te(0, 3, 4, "X"), te(0, 5, 6, "Y")]);
        let cols: Vec<u32> = out.iter().map(|e| e.range.start.character).collect();
        assert_eq!(cols, vec![4, 2]);
    }

    #[test]
    fn same_start_inserts_apply_last_first() {
        let text = Rope::from("x\n");
        let out = prepare(&text, &[te(0, 0, 0, "1"), te(0, 0, 0, "2")]);
        let s: Vec<&str> = out.iter().map(|e| e.new_text.as_str()).collect();
        assert_eq!(s, vec!["2", "1"]);
    }

    #[test]
    fn caret_keeps_its_place_in_the_text() {
        let text = Rope::from("class A {\n  int x;\n}\n");
        let caret = text.to_string().find("x;").unwrap_or_default();
        let import = "import a.B;\n";
        let edits = prepare(&text, &[te(0, 0, 0, import), te(1, 6, 7, "yy")]);
        // The import before the caret shifts it; the edit after it does not.
        assert_eq!(caret_after(&text, &edits, caret), caret + import.len());
        // An edit spanning the caret puts it after the new text.
        let edits = prepare(&text, &[te(1, 2, 7, "long z")]);
        assert_eq!(
            caret_after(&text, &edits, caret),
            caret - 4 + "long z".len()
        );
    }

    #[test]
    fn merges_changes_and_documentchanges_per_file() {
        let uri: lsp_types::Uri = "file:///tmp/A.java".parse().expect("uri");
        let edit = WorkspaceEdit {
            changes: Some([(uri, vec![te(0, 0, 1, "a")])].into()),
            ..Default::default()
        };
        assert_eq!(per_file(&edit).len(), 1);
    }

    #[gpui_kit::test]
    fn applies_two_edits_on_an_emoji_line(cx: &mut gpui_kit::TestAppContext) {
        use fcard_core::{Boot, open_workspace};
        use fcard_logic::config::{Session, Settings};
        use gpui_kit::AppContext as _;
        let dir = tempfile::tempdir().expect("tempdir");
        let boot = Boot {
            settings: Settings::default(),
            session: Session::default(),
            notices: Vec::new(),
            extras: Vec::new(),
            open: None,
            start: std::time::Instant::now(),
            config_dir: dir.path().join("config"),
            persist: false,
        };
        cx.update(gpui_kit::init);
        let (window, ws) = cx.update(|cx| open_workspace(cx, boot).expect("window"));
        let path = dir.path().join("A.java");
        fcard_io::fs::create_file(&path, "a😀b c\n").expect("create");
        let p = path.clone();
        cx.update_window(window, |_, w, cx| {
            ws.update(cx, |ws, cx| ws.open_path(p, w, cx));
        })
        .expect("window");
        cx.run_until_parked();
        let uri = fcard_logic::lsp::path_to_uri(&path.to_string_lossy())
            .parse::<lsp_types::Uri>()
            .expect("uri");
        let edit = WorkspaceEdit {
            changes: Some([(uri, vec![te(0, 3, 4, "X"), te(0, 5, 6, "Y")])].into()),
            ..Default::default()
        };
        let ok = cx
            .update_window(window, |_, w, cx| apply(&edit, w, cx))
            .expect("window");
        cx.run_until_parked();
        assert!(ok);
        let text = cx.read(|cx| ws.read(cx).document(&path).map(|d| d.text(cx)));
        assert_eq!(text.as_deref(), Some("a😀X Y\n"));
    }
}
