//! Clickable locations in terminal output: JVM stack frames and Maven compiler errors (design 7.6).

use std::ops::Range;

/// A source location found in a line of output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// FQCN of the top-level class (`$Inner` stripped). `None` for the Maven path form.
    pub class: Option<String>,
    /// Stack form: file name as printed (`Account.java`). Maven form: the absolute path.
    pub file: String,
    /// 1-based line.
    pub line: u32,
    /// 1-based column, Maven form only.
    pub col: Option<u32>,
}

/// Frame whose range contains byte offset `col` of `line`.
pub fn find_at(line: &str, col: usize) -> Option<Frame> {
    frames(line)
        .into_iter()
        .find(|(r, _)| r.contains(&col))
        .map(|(_, f)| f)
}

/// All frames in `line` with their byte ranges (on char boundaries).
pub fn frames(line: &str) -> Vec<(Range<usize>, Frame)> {
    line.char_indices()
        .filter_map(|(i, c)| match c {
            '(' => stack(line, i),
            '[' => maven(line, i),
            _ => None,
        })
        .collect()
}

fn token_start(head: &str) -> usize {
    head.char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8())
}

/// `pkg.Class$In.method(File.java:42)`, optionally `module/` prefixed.
fn stack(line: &str, open: usize) -> Option<(Range<usize>, Frame)> {
    let rest = line.get(open + 1..)?;
    let close = rest.find(')')?;
    let (file, n) = rest.get(..close)?.rsplit_once(':')?;
    let n: u32 = n.parse().ok()?;
    if file.is_empty() || file.contains(char::is_whitespace) {
        return None;
    }
    let head = line.get(..open)?;
    let start = token_start(head);
    let tok = head.get(start..)?;
    let tok = tok.rsplit_once('/').map_or(tok, |(_, t)| t);
    let (cls, method) = tok.rsplit_once('.')?;
    let cls = cls.split('$').next().unwrap_or_default();
    if cls.is_empty() || method.is_empty() {
        return None;
    }
    let frame = Frame {
        class: Some(cls.to_owned()),
        file: file.to_owned(),
        line: n,
        col: None,
    };
    Some((start..open + 1 + close + 1, frame))
}

/// `/abs/path/Account.java:[42,17]` (the part after `[ERROR] `).
fn maven(line: &str, open: usize) -> Option<(Range<usize>, Frame)> {
    let head = line.get(..open)?.strip_suffix(':')?;
    let start = token_start(head);
    let path = head.get(start..)?;
    let rest = line.get(open + 1..)?;
    let close = rest.find(']')?;
    let (l, c) = rest.get(..close)?.split_once(',')?;
    if path.is_empty() || !path.contains(['/', '\\']) {
        return None;
    }
    let frame = Frame {
        class: None,
        file: path.to_owned(),
        line: l.parse().ok()?,
        col: Some(c.parse().ok()?),
    };
    Some((start..open + 1 + close + 1, frame))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn one(line: &str) -> (Range<usize>, Frame) {
        let mut f = frames(line);
        assert_eq!(f.len(), 1, "{line}");
        f.remove(0)
    }

    #[test]
    fn plain_frame() {
        let l = "\tat com.acme.Account.deposit(Account.java:42)";
        let (r, f) = one(l);
        assert_eq!(
            l.get(r.clone()),
            Some("com.acme.Account.deposit(Account.java:42)")
        );
        assert_eq!(f.class.as_deref(), Some("com.acme.Account"));
        assert_eq!((f.file.as_str(), f.line), ("Account.java", 42));
        assert_eq!(find_at(l, r.start), Some(f.clone()));
        assert_eq!(find_at(l, r.end - 1), Some(f));
        assert_eq!(find_at(l, r.end), None);
        assert_eq!(find_at(l, 0), None);
    }

    #[test]
    fn inner_lambda_module() {
        let f = one("\tat com.acme.Outer$Inner.lambda$run$0(Outer.java:7)").1;
        assert_eq!((f.class.as_deref(), f.line), (Some("com.acme.Outer"), 7));
        let f = one("\tat java.base/java.lang.Thread.run(Thread.java:1583)").1;
        assert_eq!(f.class.as_deref(), Some("java.lang.Thread"));
        let f = one("\tat app//com.acme.Main.main(Main.java:3)").1;
        assert_eq!(f.class.as_deref(), Some("com.acme.Main"));
        let f = one("\tat com.acme.Account.<init>(Account.java:9)").1;
        assert_eq!(f.line, 9);
    }

    #[test]
    fn not_clickable() {
        assert_eq!(
            frames("\tat java.base/java.lang.Thread.run(Native Method)").len(),
            0
        );
        assert_eq!(frames("\tat com.acme.A.b(Unknown Source)").len(), 0);
        assert_eq!(
            frames("Exception in thread \"main\" java.lang.IllegalStateException: x"),
            Vec::new()
        );
        assert_eq!(frames("foo(bar:1)").len(), 0);
    }

    #[test]
    fn maven_error() {
        let l =
            "[ERROR] /home/u/proj/src/main/java/com/acme/Account.java:[42,17] cannot find symbol";
        let (r, f) = one(l);
        assert_eq!(
            l.get(r),
            Some("/home/u/proj/src/main/java/com/acme/Account.java:[42,17]")
        );
        assert_eq!(f.class, None);
        assert_eq!(f.file, "/home/u/proj/src/main/java/com/acme/Account.java");
        assert_eq!((f.line, f.col), (42, Some(17)));
        assert_eq!(frames("[ERROR] COMPILATION ERROR :").len(), 0);
    }

    #[test]
    fn caused_by_and_unicode() {
        let l = "é\tat a.B.c(B.java:1) ü";
        let (r, _) = one(l);
        assert!(l.is_char_boundary(r.start) && l.is_char_boundary(r.end));
    }

    proptest! {
        #[test]
        fn never_panics(s in "\\PC{0,200}", col in 0usize..300) {
            let _ = find_at(&s, col);
            for (r, _) in frames(&s) {
                prop_assert!(s.is_char_boundary(r.start) && s.is_char_boundary(r.end));
            }
        }

        #[test]
        fn never_panics_tokens(s in "[a-zA-Z.$/() :\\[\\],0-9\\\\é\\t]{0,120}") {
            for (r, _) in frames(&s) {
                prop_assert!(s.is_char_boundary(r.start) && s.is_char_boundary(r.end));
            }
        }
    }
}
