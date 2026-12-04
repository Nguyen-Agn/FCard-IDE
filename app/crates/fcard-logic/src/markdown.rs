//! Markdown note facts: link targets and headings. Line based; no full CommonMark.

/// Opening fence marker of `line` (backtick or tilde, three of them), if it is one.
fn fence(line: &str) -> Option<char> {
    let t = line.trim_start();
    ['`', '~']
        .into_iter()
        .find(|&c| t.chars().take(3).filter(|&x| x == c).count() == 3)
}

/// Lines outside fenced code blocks, with their 0-based number.
fn prose(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut open: Option<char> = None;
    text.lines().enumerate().filter(move |&(_, line)| {
        match (open, fence(line)) {
            (None, Some(c)) => open = Some(c),
            (Some(o), Some(c)) if o == c => open = None,
            (None, None) => return true,
            _ => {}
        }
        false
    })
}

/// End of the next backtick run of exactly `n`, searching from `from`.
fn closing_run(cs: &[char], mut j: usize, n: usize) -> Option<usize> {
    while j < cs.len() {
        if cs.get(j) != Some(&'`') {
            j += 1;
            continue;
        }
        let m = cs.iter().skip(j).take_while(|&&c| c == '`').count();
        if m == n {
            return Some(j + m);
        }
        j += m;
    }
    None
}

/// `line` as chars with inline code spans removed (an unmatched backtick run stays).
fn strip_code(line: &str) -> Vec<char> {
    let cs: Vec<char> = line.chars().collect();
    let run = |from: usize| cs.iter().skip(from).take_while(|&&c| c == '`').count();
    let mut out = Vec::with_capacity(cs.len());
    let mut i = 0;
    while let Some(&c) = cs.get(i) {
        if c != '`' {
            out.push(c);
            i += 1;
            continue;
        }
        let n = run(i);
        let close = closing_run(&cs, i + n, n);
        if let Some(end) = close {
            i = end;
        } else {
            out.extend(std::iter::repeat_n('`', n));
            i += n;
        }
    }
    out
}

/// Index of the first `needle` at or after `from`.
fn find(cs: &[char], from: usize, needle: &[char]) -> Option<usize> {
    (from..cs.len()).find(|&i| cs.get(i..i + needle.len()) == Some(needle))
}

fn text_of(cs: &[char], a: usize, b: usize) -> String {
    cs.iter().skip(a).take(b.saturating_sub(a)).collect()
}

fn push(out: &mut Vec<String>, target: &str) {
    let t = target.trim();
    let external = t.contains("://") || t.starts_with("mailto:") || t.starts_with('#');
    if !t.is_empty() && !external && !t.contains('\n') && !out.iter().any(|o| o == t) {
        out.push(t.to_owned());
    }
}

/// For `[text](dest "title")` opening at `open`: the cleaned destination and the index of `)`.
fn inline_dest(cs: &[char], open: usize) -> Option<(String, usize)> {
    let mid = find(cs, open + 1, &[']', '('])?;
    let end = find(cs, mid + 2, &[')'])?;
    let raw = text_of(cs, mid + 2, end);
    let dest = raw.split_whitespace().next().unwrap_or("");
    let dest = dest.trim_start_matches('<').trim_end_matches('>');
    Some((dest.split('#').next().unwrap_or("").to_owned(), end))
}

/// Link construct starting at `i`: (target if it is a link, index to resume at).
fn link_at(cs: &[char], i: usize) -> Option<(Option<String>, usize)> {
    let next = cs.get(i + 1).copied();
    match (cs.get(i)?, next) {
        ('[', Some('[')) => {
            let end = find(cs, i + 2, &[']', ']'])?;
            let inner = text_of(cs, i + 2, end);
            Some((inner.split(['|', '#']).next().map(str::to_owned), end + 2))
        }
        ('[', _) => inline_dest(cs, i).map(|(d, end)| (Some(d), end + 1)),
        ('!', Some('[')) if cs.get(i + 2) != Some(&'[') => {
            inline_dest(cs, i + 1).map(|(_, end)| (None, end + 1))
        }
        _ => None,
    }
}

fn line_links(cs: &[char], out: &mut Vec<String>) {
    let mut i = 0;
    while i < cs.len() {
        let (target, next) = link_at(cs, i).unwrap_or((None, i + 1));
        if let Some(t) = target {
            push(out, &t);
        }
        i = next;
    }
}

/// Link targets in a markdown note, in order, deduplicated: `[[Target]]`, `[[Target|alias]]`,
/// `[[Target#heading]]` -> "Target"; `[text](rel/path.md)` and `[text](rel/path.md#x)` ->
/// "rel/path.md". Images, external targets, fenced code and inline code are skipped.
pub fn links(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (_, line) in prose(text) {
        line_links(&strip_code(line), &mut out);
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    pub level: u8,
    pub title: String,
    /// 0-based line
    pub line: usize,
}

/// ATX headings `# Title` .. `###### Title`, not inside fenced code blocks.
pub fn headings(text: &str) -> Vec<Heading> {
    prose(text)
        .filter_map(|(line, s)| {
            let hashes = s.chars().take_while(|&c| c == '#').count();
            let rest = s.get(hashes..)?;
            if !(1..=6).contains(&hashes) || !rest.starts_with(' ') {
                return None;
            }
            let t = rest.trim();
            let stripped = t.trim_end_matches('#');
            let title = if stripped.is_empty() || stripped.ends_with(' ') {
                stripped.trim_end()
            } else {
                t
            };
            (!title.is_empty()).then(|| Heading {
                level: u8::try_from(hashes).unwrap_or(6),
                title: title.to_owned(),
                line,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn link_forms() {
        let t = "See [[A]] and [[B|bee]] and [[C#sec]], [x](d/e.md) [y](f.md#z \"t\") [[A]]";
        assert_eq!(links(t), v(&["A", "B", "C", "d/e.md", "f.md"]));
    }

    #[test]
    fn link_skips() {
        let t = "![img](a.png) [web](https://x.y) [m](mailto:a@b) [h](#top) `[[Code]]` [[Ok]]\n\
                 ```\n[[Fenced]]\n```\n~~~\n[[Tilde]]\n~~~\n[[After]]";
        assert_eq!(links(t), v(&["Ok", "After"]));
        assert_eq!(links("[[ ]] [[|x]] [[#h]] [](  )"), Vec::<String>::new());
    }

    #[test]
    fn heading_cases() {
        let t =
            "# One\n## Two ##\ntext\n```\n# no\n```\n####### seven\n#nospace\n### C#\n###### Six";
        let h = headings(t);
        let got: Vec<_> = h
            .iter()
            .map(|h| (h.level, h.title.as_str(), h.line))
            .collect();
        assert_eq!(
            got,
            [(1, "One", 0), (2, "Two", 1), (3, "C#", 8), (6, "Six", 9)]
        );
    }

    proptest! {
        #[test]
        fn links_invariants(s in "\\PC{0,300}|[\\[\\]()!`~#|a-z \\n]{0,200}") {
            let l = links(&s);
            for (i, t) in l.iter().enumerate() {
                prop_assert!(!t.is_empty() && !t.contains('\n') && t.trim() == t);
                prop_assert!(!l.iter().skip(i + 1).any(|o| o == t));
            }
        }

        #[test]
        fn headings_invariants(s in "\\PC{0,300}|[#` a-z\\n]{0,200}") {
            let n = s.lines().count();
            for h in headings(&s) {
                prop_assert!((1..=6).contains(&h.level) && h.line < n && !h.title.is_empty());
            }
        }
    }
}
