//! Keys handled around the editor: copy line, and file-wide motions kept inside the focus.

use fcard_logic::{
    edit::{LineOp, line_op, slash_comments},
    text::copy_lines,
};
use gpui_kit::{
    Context, Div, Entity, InteractiveElement as _, Styled as _, Window,
    component::input::{
        EditorState, MovePageDown, MovePageUp, MoveToEnd, MoveToStart, Position, RopeExt as _,
        SelectAll, SelectToEnd, SelectToStart,
    },
    div,
};

use crate::{
    commands::{
        CopyLineDown, CopyLineUp, DeleteLine, MoveLineDown, MoveLineUp, NewLineAbove, NewLineBelow,
        SelectLine, ToggleComment,
    },
    documents::Document,
    workspace::Workspace,
};

#[derive(Clone, Copy)]
enum Jump {
    Start,
    End,
    SelectStart,
    SelectEnd,
    All,
    PageUp,
    PageDown,
}

/// Duplicate the selected lines; the selection stays on the upper (`up`) or lower copy.
fn copy_line(
    editor: &Entity<EditorState>,
    (up, top): (bool, u32),
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    editor.update(cx, |s, cx| {
        let sel = s.selected_range();
        // An insert above the first focused line would land outside the focus.
        let before = s.text().offset_to_point(sel.start).row > top as usize;
        let text = s.text().to_string();
        let Some((at, copy)) = copy_lines(&text, &sel, before) else {
            return;
        };
        let len = copy.len();
        s.set_selected_range(at..at, cx);
        s.insert(copy, window, cx);
        // Either way the upper copy sits at the old offsets and the lower one `len` further.
        let shift = if up { 0 } else { len };
        s.set_selected_range(sel.start + shift..sel.end + shift, cx);
    });
}

fn edit_lines(
    editor: &Entity<EditorState>,
    (op, shown): (LineOp, (u32, u32)),
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    editor.update(cx, |s, cx| {
        let text = s.text().to_string();
        let shown = shown.0..=shown.1;
        let Some(change) = line_op(&text, &s.selected_range(), op, &shown) else {
            return;
        };
        if let Some((range, new)) = change.replace {
            s.set_selected_range(range, cx);
            s.replace(new, window, cx);
        }
        s.set_selected_range(change.select, cx);
    });
}

/// Like the editor's own motion, with the focused lines `first..=last` as the whole file.
fn jump(
    editor: &Entity<EditorState>,
    (first, last): (u32, u32),
    to: Jump,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    editor.update(cx, |s, cx| {
        let start = s.text().line_start_offset(first as usize);
        let end = s.text().line_end_offset(last as usize);
        let sel = s.selected_range();
        let anchor = if s.is_selection_reversed() {
            sel.end
        } else {
            sel.start
        };
        let mut select = |head: usize, cx: &mut Context<EditorState>| {
            let range = anchor.min(head)..anchor.max(head);
            s.set_selected_range_with_direction(range, head < anchor, cx);
        };
        match to {
            Jump::Start => s.set_selected_range(start..start, cx),
            Jump::End => s.set_selected_range(end..end, cx),
            Jump::SelectStart => select(start, cx),
            Jump::SelectEnd => select(end, cx),
            Jump::All => s.set_selected_range(start..end, cx),
            Jump::PageUp | Jump::PageDown => {
                let height = f32::from(s.input_bounds().size.height);
                let line_height = s.line_height().map_or(height, f32::from);
                let mut line = s.cursor_position().line;
                let column = s.cursor_position().character;
                // Counted one line at a time: no float-to-int cast.
                let mut left = height - line_height;
                while left > 0. && line_height > 0. {
                    line = match to {
                        Jump::PageUp => line.saturating_sub(1),
                        _ => line.saturating_add(1),
                    };
                    left -= line_height;
                }
                let line = line.clamp(first, last.max(first));
                s.set_cursor_position(Position::new(line, column), window, cx);
            }
        }
    });
}

impl Workspace {
    /// The box around the editor that takes these keys before the editor does.
    pub(crate) fn editor_keys(doc: &Document, cx: &mut Context<Self>) -> Div {
        let mut el = div().flex_1().min_h_0().size_full();
        if !doc.virtual_doc {
            let top = doc.visible.as_ref().map_or(0, |r| *r.start());
            let (up, down) = (doc.editor().clone(), doc.editor().clone());
            el = el
                .on_action(cx.listener(move |_, _: &CopyLineUp, window, cx| {
                    copy_line(&up, (true, top), window, cx);
                }))
                .on_action(cx.listener(move |_, _: &CopyLineDown, window, cx| {
                    copy_line(&down, (false, top), window, cx);
                }));
        }
        if !doc.virtual_doc {
            let shown = doc
                .visible
                .as_ref()
                .map_or((0, u32::MAX), |r| (*r.start(), *r.end()));
            let slashes = slash_comments(&doc.path);
            macro_rules! line_keys {
                ($($action:ty => $op:expr),*) => {$(
                    let editor = doc.editor().clone();
                    el = el.on_action(cx.listener(move |_, _: &$action, window, cx| {
                        edit_lines(&editor, ($op, shown), window, cx);
                    }));
                )*};
            }
            line_keys!(
                DeleteLine => LineOp::Delete,
                MoveLineUp => LineOp::MoveUp,
                MoveLineDown => LineOp::MoveDown,
                SelectLine => LineOp::Select,
                NewLineBelow => LineOp::NewBelow,
                NewLineAbove => LineOp::NewAbove
            );
            if slashes {
                line_keys!(ToggleComment => LineOp::Comment);
            }
        }
        let Some(range) = doc.visible.as_ref() else {
            return el;
        };
        let lines = (*range.start(), *range.end());
        macro_rules! keep_inside {
            ($($action:ty => $to:expr),*) => {$(
                let editor = doc.editor().clone();
                el = el.capture_action(cx.listener(move |_, _: &$action, window, cx| {
                    cx.stop_propagation();
                    jump(&editor, lines, $to, window, cx);
                }));
            )*};
        }
        keep_inside!(
            MoveToStart => Jump::Start,
            MoveToEnd => Jump::End,
            SelectToStart => Jump::SelectStart,
            SelectToEnd => Jump::SelectEnd,
            SelectAll => Jump::All,
            MovePageUp => Jump::PageUp,
            MovePageDown => Jump::PageDown
        );
        el
    }
}
