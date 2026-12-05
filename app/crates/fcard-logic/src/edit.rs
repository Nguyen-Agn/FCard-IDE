//! Whole-line editor commands, as one replacement of bytes.

use std::{
    ops::{Range, RangeInclusive},
    path::Path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineOp {
    Delete,
    MoveUp,
    MoveDown,
    Select,
    NewBelow,
    NewAbove,
    /// Toggle `//` comments.
    Comment,
}

/// Replace `range` with `text` (none for a pure selection change), then select `select`.
#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub replace: Option<(Range<usize>, String)>,
    pub select: Range<usize>,
}

/// Does this file's language comment lines with `//`?
pub fn slash_comments(path: &Path) -> bool {
    let known = [
        "java", "rs", "go", "js", "jsx", "mjs", "cjs", "ts", "tsx", "c", "h", "cpp", "cc", "cxx",
        "hpp", "hh", "cs", "kt",
    ];
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| known.contains(&e))
}

/// Start of the line holding `at`.
fn line_start(text: &str, at: usize) -> Option<usize> {
    Some(text.get(..at)?.rfind('\n').map_or(0, |i| i + 1))
}

/// End of the line holding `at`, before its newline.
fn line_end(text: &str, at: usize) -> Option<usize> {
    Some(text.get(at..)?.find('\n').map_or(text.len(), |i| at + i))
}

fn line_of(text: &str, at: usize) -> Option<u32> {
    u32::try_from(text.get(..at)?.matches('\n').count()).ok()
}

/// `op` on the lines touched by `sel`. Lines never move in or out of `shown`.
pub fn line_op(
    text: &str,
    sel: &Range<usize>,
    op: LineOp,
    shown: &RangeInclusive<u32>,
) -> Option<Change> {
    let first = line_start(text, sel.start)?;
    // A selection ending at column 0 does not include that line.
    let tail = if sel.end > sel.start && text.get(..sel.end)?.ends_with('\n') {
        sel.end - 1
    } else {
        sel.end
    };
    let last = line_end(text, tail)?;
    let block = text.get(first..last)?;
    let indent: String = block
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let change = |range: Range<usize>, new: String, select: Range<usize>| {
        Some(Change {
            replace: Some((range, new)),
            select,
        })
    };
    match op {
        LineOp::Select => Some(Change {
            replace: None,
            select: first..(last + 1).min(text.len()),
        }),
        LineOp::Delete => {
            let (range, caret) = if last < text.len() {
                (first..last + 1, first)
            } else {
                // The last line takes the newline before it.
                let start = first.saturating_sub(1);
                (start..last, line_start(text, start)?)
            };
            change(range, String::new(), caret..caret)
        }
        LineOp::MoveUp | LineOp::MoveDown => move_lines(text, sel, first..last, op, shown),
        LineOp::NewBelow => {
            let caret = last + 1 + indent.len();
            change(last..last, format!("\n{indent}"), caret..caret)
        }
        LineOp::NewAbove => {
            // A line above the first focused one would be born hidden.
            let top = *shown.start();
            if top > 0 && line_of(text, first)? <= top {
                return None;
            }
            let caret = first + indent.len();
            change(first..first, format!("{indent}\n"), caret..caret)
        }
        LineOp::Comment => {
            let new = toggle_comment(block);
            let end = first + new.len();
            let select = if sel.is_empty() {
                // Keep the caret on the same character.
                let at = (sel.start + new.len()).saturating_sub(block.len());
                let at = at.clamp(first, end);
                at..at
            } else {
                first..end
            };
            // Not in the middle of a character that stayed.
            let select = if new.is_char_boundary(select.start - first) {
                select
            } else {
                first..first
            };
            change(first..last, new, select)
        }
    }
}

/// Swap the lines `block` with the line above or below.
fn move_lines(
    text: &str,
    sel: &Range<usize>,
    block: Range<usize>,
    op: LineOp,
    shown: &RangeInclusive<u32>,
) -> Option<Change> {
    let (first, last) = (block.start, block.end);
    let moved = text.get(block)?;
    let (range, new, select) = if op == LineOp::MoveUp {
        if first == 0 || line_of(text, first)? <= *shown.start() {
            return None;
        }
        let above = line_start(text, first - 1)?;
        let new = format!("{moved}\n{}", text.get(above..first - 1)?);
        let by = first - above;
        (above..last, new, sel.start - by..sel.end - by)
    } else {
        if last >= text.len() || line_of(text, last)? >= *shown.end() {
            return None;
        }
        let below = line_end(text, last + 1)?;
        let other = text.get(last + 1..below)?;
        let by = other.len() + 1;
        let new = format!("{other}\n{moved}");
        (first..below, new, sel.start + by..sel.end + by)
    };
    Some(Change {
        replace: Some((range, new)),
        select,
    })
}

/// Remove `//` when every non-blank line has it, else add it at the smallest indent.
fn toggle_comment(block: &str) -> String {
    let lines = || block.split('\n').filter(|l| !l.trim().is_empty());
    let all = lines().all(|l| l.trim_start().starts_with("//"));
    let column = lines()
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let out: Vec<String> = block
        .split('\n')
        .map(|line| {
            if line.trim().is_empty() {
                return line.to_owned();
            }
            if all {
                let marker = if line.contains("// ") { "// " } else { "//" };
                line.replacen(marker, "", 1)
            } else {
                match line.split_at_checked(column) {
                    Some((pad, rest)) => format!("{pad}// {rest}"),
                    None => format!("// {line}"),
                }
            }
        })
        .collect();
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, sel: Range<usize>, op: LineOp) -> Option<String> {
        let c = line_op(text, &sel, op, &(0..=u32::MAX))?;
        let mut out = text.to_owned();
        if let Some((range, new)) = c.replace {
            out.replace_range(range, &new);
        }
        assert!(out.get(c.select).is_some(), "selection off a boundary");
        Some(out)
    }

    #[test]
    fn line_ops() {
        let t = "a\n  é\nc";
        assert_eq!(run(t, 4..4, LineOp::Delete).as_deref(), Some("a\nc"));
        assert_eq!(run(t, 7..7, LineOp::Delete).as_deref(), Some("a\n  é"));
        assert_eq!(run(t, 4..4, LineOp::MoveUp).as_deref(), Some("  é\na\nc"));
        assert_eq!(run(t, 4..4, LineOp::MoveDown).as_deref(), Some("a\nc\n  é"));
        assert_eq!(run(t, 0..0, LineOp::MoveUp), None);
        assert_eq!(run(t, 7..7, LineOp::MoveDown), None);
        assert_eq!(
            run(t, 4..4, LineOp::NewBelow).as_deref(),
            Some("a\n  é\n  \nc")
        );
        assert_eq!(
            run(t, 4..4, LineOp::NewAbove).as_deref(),
            Some("a\n  \n  é\nc")
        );
        let commented = run(t, 0..7, LineOp::Comment);
        assert_eq!(commented.as_deref(), Some("// a\n//   é\nc"));
        let back = run("// a\n//   é\nc", 0..10, LineOp::Comment);
        assert_eq!(back.as_deref(), Some(t));
        assert_eq!(line_op(t, &(4..4), LineOp::MoveUp, &(1..=1)), None);
    }
}
