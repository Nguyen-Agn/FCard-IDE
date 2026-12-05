//! LSP answers made editor-ready: positions (UTF-16 ↔ characters, through `fcard_logic::pos`
//! [C1]), text edits, hover and definition results. Shared by the language extras.

use std::cmp::Reverse;

use fcard_logic::pos::{chars_to_utf16, utf16_to_chars};
use gpui_kit::{
    App, Entity, Window,
    component::input::{EditorState, Position, Rope, RopeExt as _},
};
use lsp_types::{
    CompletionResponse, CompletionTextEdit, GotoDefinitionResponse, HoverContents, LocationLink,
    MarkedString, Range, TextEdit,
};

fn line(text: &Rope, row: u32) -> String {
    text.slice_line(usize::try_from(row).unwrap_or(usize::MAX))
        .to_string()
}

pub fn to_lsp(text: &Rope, p: Position) -> Position {
    Position::new(p.line, chars_to_utf16(&line(text, p.line), p.character))
}

pub fn to_editor(text: &Rope, p: Position) -> Position {
    Position::new(p.line, utf16_to_chars(&line(text, p.line), p.character))
}

pub fn range_to_editor(text: &Rope, r: Range) -> Range {
    Range::new(to_editor(text, r.start), to_editor(text, r.end))
}

/// The LSP position of a byte offset.
pub fn offset_to_lsp(text: &Rope, offset: usize) -> Position {
    to_lsp(text, text.offset_to_position(offset))
}

/// Make every edit range of a completion list editor-ready.
pub fn completions(text: &Rope, mut resp: CompletionResponse) -> CompletionResponse {
    let items = match &mut resp {
        CompletionResponse::Array(items) => items,
        CompletionResponse::List(list) => &mut list.items,
    };
    for item in items {
        match &mut item.text_edit {
            Some(CompletionTextEdit::Edit(e)) => e.range = range_to_editor(text, e.range),
            Some(CompletionTextEdit::InsertAndReplace(e)) => {
                e.insert = range_to_editor(text, e.insert);
                e.replace = range_to_editor(text, e.replace);
            }
            None => {}
        }
        for e in item.additional_text_edits.iter_mut().flatten() {
            e.range = range_to_editor(text, e.range);
        }
    }
    resp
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
            e.range = range_to_editor(text, e.range);
            (i, e)
        })
        .collect();
    v.sort_by_key(|(i, e)| Reverse((e.range.start.line, e.range.start.character, *i)));
    v.into_iter().map(|(_, e)| e).collect()
}

/// Where the caret (byte offset) ends up after applying `sorted` (editor columns): it keeps
/// its place in the text, so an import added at the top does not pull it out of a focus.
pub fn caret_after(text: &Rope, sorted: &[TextEdit], caret: usize) -> usize {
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

/// Apply LSP `edits` (UTF-16) to the editor, keeping the caret in its place in the text.
pub fn apply_edits(
    editor: &Entity<EditorState>,
    edits: &[TextEdit],
    window: &mut Window,
    cx: &mut App,
) {
    editor.update(cx, |s, cx| {
        let sorted = prepare(s.text(), edits);
        let caret = caret_after(s.text(), &sorted, s.cursor());
        s.apply_lsp_edits(&sorted, window, cx);
        let at = s.text().offset_to_position(caret);
        s.set_cursor_position(at, window, cx);
    });
}

/// Hover contents with no visible text.
pub fn is_blank(contents: &HoverContents) -> bool {
    let text = |m: &MarkedString| match m {
        MarkedString::String(s) => s.trim().is_empty(),
        MarkedString::LanguageString(l) => l.value.trim().is_empty(),
    };
    match contents {
        HoverContents::Scalar(m) => text(m),
        HoverContents::Array(ms) => ms.iter().all(text),
        HoverContents::Markup(m) => m.value.trim().is_empty(),
    }
}

/// Every answer shape as links; ranges in this file converted to editor columns.
pub fn links(resp: Option<GotoDefinitionResponse>, own: &str, text: &Rope) -> Vec<LocationLink> {
    let plain = |l: lsp_types::Location| LocationLink {
        origin_selection_range: None,
        target_uri: l.uri,
        target_range: l.range,
        target_selection_range: l.range,
    };
    let list: Vec<LocationLink> = match resp {
        None => Vec::new(),
        Some(GotoDefinitionResponse::Scalar(l)) => vec![plain(l)],
        Some(GotoDefinitionResponse::Array(ls)) => ls.into_iter().map(plain).collect(),
        Some(GotoDefinitionResponse::Link(ls)) => ls,
    };
    list.into_iter()
        .map(|mut l| {
            l.origin_selection_range = None;
            if l.target_uri.as_str() == own {
                l.target_range = range_to_editor(text, l.target_range);
                l.target_selection_range = range_to_editor(text, l.target_selection_range);
            }
            l
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_line_roundtrip() {
        let text = Rope::from("int a;\nString s = \"😀\"; s.\n");
        // Byte offset just after "s." on line 1.
        let offset = text.to_string().rfind("s.").unwrap() + 2;
        let lsp = offset_to_lsp(&text, offset);
        assert_eq!(lsp, Position::new(1, 19));
        assert_eq!(to_editor(&text, lsp), Position::new(1, 18));
    }

    #[test]
    fn blank_hovers() {
        let s = |t: &str| MarkedString::String(t.into());
        assert!(is_blank(&HoverContents::Scalar(s(" \n"))));
        assert!(is_blank(&HoverContents::Array(vec![s(""), s(" ")])));
        assert!(!is_blank(&HoverContents::Array(vec![s(""), s("int x")])));
    }
}
