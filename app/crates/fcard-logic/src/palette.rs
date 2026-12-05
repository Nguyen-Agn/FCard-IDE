//! Command-palette input prefixes.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Query<'a> {
    File(&'a str),
    Symbol(&'a str),
    Text(&'a str),
    Command(&'a str),
    Line(&'a str),
}

/// Prefix decides: `@` Symbol, `/` Text, `>` Command, `:` Line, else File.
#[must_use]
pub fn parse(input: &str) -> Query<'_> {
    if let Some(r) = input.strip_prefix('@') {
        Query::Symbol(r.trim_start())
    } else if let Some(r) = input.strip_prefix('/') {
        Query::Text(r)
    } else if let Some(r) = input.strip_prefix('>') {
        Query::Command(r.trim_start())
    } else if let Some(r) = input.strip_prefix(':') {
        Query::Line(r.trim())
    } else {
        Query::File(input.trim_start())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes() {
        assert_eq!(parse("foo"), Query::File("foo"));
        assert_eq!(parse("  foo"), Query::File("foo"));
        assert_eq!(parse("@ sym"), Query::Symbol("sym"));
        assert_eq!(parse("/ a b"), Query::Text(" a b"));
        assert_eq!(parse(">  run"), Query::Command("run"));
        assert_eq!(parse(""), Query::File(""));
        assert_eq!(parse(": 12"), Query::Line("12"));
    }
}
