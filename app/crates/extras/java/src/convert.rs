//! LSP (UTF-16) ↔ editor (characters) positions, through `fcard_logic::pos` [C1].

use fcard_logic::pos::{chars_to_utf16, utf16_to_chars};
use gpui_kit::component::input::{Position, Rope, RopeExt as _};
use lsp_types::{CompletionResponse, CompletionTextEdit, Range};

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
}
