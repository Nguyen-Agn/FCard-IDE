//! Parse ripgrep `--json` output.

use serde_json::Value;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    /// 0-based.
    pub line: u32,
    /// 0-based char column of the first submatch.
    pub col: u32,
    /// Line text without trailing newline, at most 300 chars.
    pub text: String,
}

fn text_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.get("text")?.as_str()
}

/// One JSON line of `rg --json`; only `match` lines give hits.
#[must_use]
pub fn parse_line(json: &str) -> Option<Hit> {
    let v: Value = serde_json::from_str(json).ok()?;
    if v.get("type")?.as_str()? != "match" {
        return None;
    }
    let d = v.get("data")?;
    let path = PathBuf::from(text_of(d, "path")?);
    let line = u32::try_from(d.get("line_number")?.as_u64()?.saturating_sub(1)).ok()?;
    let raw = text_of(d, "lines")?;
    let start = d
        .get("submatches")
        .and_then(|s| s.get(0))
        .and_then(|m| m.get("start"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let col = raw
        .char_indices()
        .take_while(|(b, _)| u64::try_from(*b).is_ok_and(|b| b < start))
        .count();
    let text = raw
        .trim_end_matches(['\n', '\r'])
        .chars()
        .take(300)
        .collect();
    Some(Hit {
        path,
        line,
        col: u32::try_from(col).ok()?,
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    #[test]
    fn match_and_non_match() {
        let l = r#"{"type":"match","data":{"path":{"text":"a/b.rs"},"lines":{"text":"héllo wörld\n"},"line_number":3,"submatches":[{"match":{"text":"w"},"start":7,"end":8}]}}"#;
        let h = parse_line(l).unwrap();
        assert_eq!((h.line, h.col, h.text.as_str()), (2, 6, "héllo wörld"));
        assert_eq!(h.path, PathBuf::from("a/b.rs"));
        assert!(parse_line(r#"{"type":"begin","data":{}}"#).is_none());
        let b = r#"{"type":"match","data":{"path":{"bytes":"YQ=="},"lines":{"text":"x"},"line_number":1,"submatches":[]}}"#;
        assert!(parse_line(b).is_none());
    }

    proptest! {
        #[test]
        fn never_panics(s in "\\PC{0,200}") {
            let _ = parse_line(&s);
        }

        #[test]
        fn round_trip(path in "[a-z/]{1,20}", pre in "\\PC{0,30}", suf in "[^\\n\\r]{0,30}", ln in 1u32..100_000) {
            let text = format!("{pre}X{suf}");
            let j = json!({"type":"match","data":{
                "path":{"text":path},"lines":{"text":format!("{text}\n")},
                "line_number":ln,"submatches":[{"start":pre.len(),"end":pre.len()+1}]}});
            let h = parse_line(&j.to_string()).unwrap();
            prop_assert_eq!(h.line, ln - 1);
            prop_assert_eq!(h.col as usize, pre.chars().count());
            prop_assert_eq!(h.text, text.chars().take(300).collect::<String>());
        }
    }
}
