//! Function focus (design 6.3): pure line arithmetic.

use crate::outline::{Outline, Symbol, SymbolKind, SymbolPath};
use std::ops::RangeInclusive;

/// First..=last line to show for a member, pulled up over directly preceding
/// javadoc/comments/annotations (no blank line in between).
pub fn member_span(text: &str, sym: &Symbol) -> RangeInclusive<u32> {
    let (first, last) = (*sym.lines.start(), *sym.lines.end());
    let lines: Vec<&str> = text.lines().take(first as usize).collect();
    let mut start = first;
    for line in lines.iter().rev() {
        let t = line.trim_start();
        let attached = ["/*", "*", "//", "@", "#["]
            .iter()
            .any(|p| t.starts_with(p));
        if !attached {
            break;
        }
        start = start.saturating_sub(1);
    }
    start..=last
}

/// Bytes to remove to delete a member: its whole lines (with javadoc and annotations) and one
/// following blank line. Only the symbol itself when it shares a line with other code.
pub fn delete_span(text: &str, sym: &Symbol) -> Option<std::ops::Range<usize>> {
    let before = text.get(..sym.range.start)?;
    let after = text.get(sym.range.end..)?;
    let head = before.rfind('\n').map_or(0, |i| i + 1);
    let rest = after.find('\n').map_or(after.len(), |i| i + 1);
    if !before.get(head..)?.trim().is_empty() || !after.get(..rest)?.trim().is_empty() {
        return Some(sym.range.clone());
    }
    let above = member_span(text, sym).start().to_owned();
    let start: usize = text
        .split_inclusive('\n')
        .take(above as usize)
        .map(str::len)
        .sum();
    let mut end = sym.range.end + rest;
    let next = text.get(end..)?.split_inclusive('\n').next();
    if let Some(blank) = next.filter(|l| l.ends_with('\n') && l.trim().is_empty()) {
        end += blank.len();
    }
    Some(start..end)
}

/// A new method to insert before the closing `}` of a type.
#[derive(Debug, PartialEq, Eq)]
pub struct Stub {
    /// Byte offset to insert `text` at.
    pub at: usize,
    pub text: String,
    /// Bytes of the method name once inserted, to select it.
    pub name: std::ops::Range<usize>,
    /// Outline key of the new method.
    pub key: String,
}

/// `class` is the type's symbol; `None` when its `}` is not there yet.
pub fn method_stub(source: &str, class: &Symbol, is_static: bool) -> Option<Stub> {
    let close = class.range.end.checked_sub(1)?;
    if !source.get(close..)?.starts_with('}') {
        return None;
    }
    let before = source.get(..close)?;
    let line = before.rfind('\n').map_or(0, |i| i + 1);
    let head = source.get(line..close)?;
    let pad: String = head.chars().take_while(|c| c.is_whitespace()).collect();
    // `}` alone on its line: insert above it. Otherwise (`class A {}`) break the line first.
    let alone = head.trim().is_empty();
    let (at, lead) = if alone { (line, "\n") } else { (close, "\n\n") };
    let mut name = "newMethod".to_owned();
    let mut n = 1;
    while class.children.iter().any(|c| c.name == name) {
        n += 1;
        name = format!("newMethod{n}");
    }
    let interface = class.kind == SymbolKind::Interface;
    let word = if is_static && !interface {
        "static "
    } else {
        ""
    };
    let body = if interface {
        ";".to_owned()
    } else {
        format!(" {{\n{pad}    }}")
    };
    let open = format!("{lead}{pad}    {word}void ");
    let start = at + open.len();
    let tail = if alone { String::new() } else { pad.clone() };
    Some(Stub {
        at,
        name: start..start + name.len(),
        key: format!("{name}()"),
        text: format!("{open}{name}(){body}\n{tail}"),
    })
}

/// One edit, in lines: lines `start..start+removed` were replaced by `inserted` lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineEdit {
    pub start: u32,
    pub removed: u32,
    pub inserted: u32,
}

/// Map a visible range through edits (applied in order).
pub fn map_lines(range: RangeInclusive<u32>, edits: &[LineEdit]) -> RangeInclusive<u32> {
    let mut s = *range.start();
    let mut e = range.end().saturating_add(1); // half-open
    for ed in edits {
        (s, e) = map_one(s, e, *ed);
        e = e.max(s.saturating_add(1)); // never empty
    }
    s..=e.saturating_sub(1)
}

fn map_one(s: u32, e: u32, ed: LineEdit) -> (u32, u32) {
    let LineEdit {
        start: es,
        removed: rem,
        inserted: ins,
    } = ed;
    let ee = es.saturating_add(rem);
    let shift = |x: u32| x.saturating_add(ins).saturating_sub(rem);
    if (rem == 0 && es <= s) || (rem > 0 && ee <= s) {
        (shift(s), shift(e)) // entirely before
    } else if es >= e {
        (s, e) // entirely after
    } else if ee >= e {
        (s.min(es), es.saturating_add(ins)) // covers the end
    } else {
        (s.min(es), shift(e)) // inside, or covers the start
    }
}

fn overlap(a: &RangeInclusive<u32>, b: &RangeInclusive<u32>) -> u32 {
    let lo = *a.start().max(b.start());
    let hi = *a.end().min(b.end());
    if hi >= lo { hi - lo + 1 } else { 0 }
}

fn best_in(
    level: &[Symbol],
    path: &mut SymbolPath,
    range: &RangeInclusive<u32>,
    kind: SymbolKind,
    best: &mut Option<((bool, u32, usize), SymbolPath)>,
) {
    for s in level {
        path.push(s.key.clone());
        let ov = overlap(&s.lines, range);
        let score = (s.kind == kind, ov, path.len());
        if ov > 0 && best.as_ref().is_none_or(|(b, _)| score > *b) {
            *best = Some((score, path.clone()));
        }
        best_in(&s.children, path, range, kind, best);
        path.pop();
    }
}

/// After a re-parse: the symbol whose lines overlap `range` most, preferring the same kind.
pub fn reidentify(
    outline: &Outline,
    range: &RangeInclusive<u32>,
    kind: SymbolKind,
) -> Option<SymbolPath> {
    let mut best = None;
    best_in(&outline.symbols, &mut Vec::new(), range, kind, &mut best);
    best.map(|(_, p)| p)
}

/// Fold candidates showing only line 0 and `range`: `(0, a)` if `a >= 2`, `(b, line_count)` if `b + 1 < line_count`.
pub fn folds_for(range: &RangeInclusive<u32>, line_count: u32) -> Vec<(u32, u32)> {
    let (a, b) = (*range.start(), *range.end());
    let mut out = Vec::new();
    if a >= 2 {
        out.push((0, a));
    }
    if b.saturating_add(1) < line_count {
        out.push((b, line_count));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::java;

    fn ed(start: u32, removed: u32, inserted: u32) -> LineEdit {
        LineEdit {
            start,
            removed,
            inserted,
        }
    }

    #[test]
    fn delete_span_takes_doc_and_blank_line() {
        let src = "class A {\n  /** d */\n  void foo() {\n  }\n\n  int x;\n}\n";
        let o = java::outline(src, 1);
        let m = o.find(&["A".into(), "foo()".into()]).unwrap();
        let mut out = src.to_owned();
        out.replace_range(delete_span(src, m).unwrap(), "");
        assert_eq!(out, "class A {\n  int x;\n}\n");
        let one = "class A { void f() {} }\n";
        let o = java::outline(one, 1);
        let m = o.find(&["A".into(), "f()".into()]).unwrap();
        assert_eq!(delete_span(one, m), Some(m.range.clone()));
    }

    #[test]
    fn map_before_inside_after() {
        let r = 10..=20;
        assert_eq!(map_lines(r.clone(), &[ed(2, 0, 3)]), 13..=23);
        assert_eq!(map_lines(r.clone(), &[ed(2, 5, 1)]), 6..=16);
        assert_eq!(map_lines(r.clone(), &[ed(10, 0, 1)]), 11..=21);
        assert_eq!(map_lines(r.clone(), &[ed(12, 0, 2)]), 10..=22);
        assert_eq!(map_lines(r.clone(), &[ed(12, 3, 1)]), 10..=18);
        assert_eq!(map_lines(r.clone(), &[ed(15, 1, 2)]), 10..=21);
        assert_eq!(map_lines(r.clone(), &[ed(21, 0, 4)]), 10..=20);
        assert_eq!(map_lines(r.clone(), &[ed(30, 2, 9)]), 10..=20);
        assert_eq!(map_lines(r, &[]), 10..=20);
    }

    #[test]
    fn map_last_line_and_spanning() {
        let r = 10..=20;
        assert_eq!(map_lines(r.clone(), &[ed(20, 1, 3)]), 10..=22);
        assert_eq!(map_lines(r.clone(), &[ed(8, 5, 2)]), 8..=17);
        assert_eq!(map_lines(r.clone(), &[ed(18, 10, 1)]), 10..=18);
        assert_eq!(map_lines(r, &[ed(2, 0, 1), ed(0, 0, 2)]), 13..=23);
    }

    #[test]
    fn map_collapse_does_not_panic() {
        assert_eq!(map_lines(10..=20, &[ed(5, 30, 0)]), 5..=5);
        assert_eq!(map_lines(10..=20, &[ed(10, 11, 0)]), 10..=10);
        assert_eq!(map_lines(10..=20, &[ed(10, 11, 2)]), 10..=11);
        assert_eq!(map_lines(0..=0, &[ed(0, 1, 0)]), 0..=0);
        let _ = map_lines(u32::MAX - 1..=u32::MAX, &[ed(0, 0, u32::MAX)]);
    }

    #[test]
    fn reidentify_survives_rename() {
        let src = "class A {\n  void foo() {\n  }\n  int x;\n}\n";
        let renamed = "class A {\n  void bar() {\n  }\n  int x;\n}\n";
        let o = java::outline(src, 1);
        let m = o.find(&["A".into(), "foo()".into()]).unwrap();
        let o2 = java::outline(renamed, 2);
        let got = reidentify(&o2, &m.lines, SymbolKind::Method);
        assert_eq!(got, Some(vec!["A".to_owned(), "bar()".to_owned()]));
        assert_eq!(reidentify(&o2, &(50..=60), SymbolKind::Method), None);
        // no same-kind match: falls back to the best overlap of any kind
        let got = reidentify(&o2, &(3..=3), SymbolKind::Method);
        assert_eq!(got, Some(vec!["A".to_owned(), "x".to_owned()]));
    }

    #[test]
    fn stub_adds_a_parsable_method() {
        for src in [
            "class A {\n    void newMethod() {\n    }\n}\n",
            "class A {}",
            "class O {\n    static class A {\n    }\n}\n",
        ] {
            let o = java::outline(src, 0);
            let path: &[String] = &if src.starts_with("class O") {
                vec!["O".into(), "A".into()]
            } else {
                vec!["A".into()]
            };
            let stub = method_stub(src, o.find(path).unwrap(), true).unwrap();
            let mut out = src.to_owned();
            out.insert_str(stub.at, &stub.text);
            assert_eq!(
                format!("{}()", out.get(stub.name.clone()).unwrap()),
                stub.key
            );
            let mut p = path.to_vec();
            p.push(stub.key);
            assert!(java::outline(&out, 1).find(&p).is_some(), "{out}");
        }
    }

    #[test]
    fn folds() {
        assert_eq!(folds_for(&(10..=20), 100), vec![(0, 10), (20, 100)]);
        assert_eq!(folds_for(&(0..=5), 100), vec![(5, 100)]);
        assert_eq!(folds_for(&(1..=5), 100), vec![(5, 100)]);
        assert_eq!(folds_for(&(2..=5), 100), vec![(0, 2), (5, 100)]);
        assert_eq!(folds_for(&(10..=99), 100), vec![(0, 10)]);
        assert_eq!(folds_for(&(0..=99), 100), vec![]);
        assert_eq!(folds_for(&(0..=0), 0), vec![]);
    }

    #[test]
    fn span_pulls_javadoc_and_annotations() {
        let src = "class A {\n  int x;\n\n  /**\n   * doc\n   */\n  @Override\n  public void f() {\n  }\n}\n";
        let o = java::outline(src, 0);
        let f = o.find(&["A".into(), "f()".into()]).unwrap();
        assert_eq!(*f.lines.start(), 7);
        assert_eq!(member_span(src, f), 3..=8);
        let x = o.find(&["A".into(), "x".into()]).unwrap();
        assert_eq!(member_span(src, x), 1..=1); // `class A {` is not attached
    }

    #[test]
    fn span_stops_at_blank_line_and_handles_crlf() {
        let src = "class A {\r\n  // c1\r\n\r\n  // c2\r\n  void f() {}\r\n}\r\n";
        let o = java::outline(src, 0);
        let f = o.find(&["A".into(), "f()".into()]).unwrap();
        assert_eq!(member_span(src, f), 3..=4);
    }
}
