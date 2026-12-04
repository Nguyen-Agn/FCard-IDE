//! Subsequence fuzzy matching (smart case).

use std::cmp::Reverse;

fn eq(a: char, b: char, sensitive: bool) -> bool {
    a == b || (!sensitive && a.to_lowercase().eq(b.to_lowercase()))
}

/// Leftmost greedy match of `q` in `c` starting at char index `from`.
fn greedy(q: &[char], c: &[char], from: usize, sensitive: bool) -> Option<Vec<usize>> {
    let mut want = q.iter().peekable();
    let mut out = Vec::with_capacity(q.len());
    for (i, &ch) in c.iter().enumerate().skip(from) {
        if let Some(&&qc) = want.peek()
            && eq(qc, ch, sensitive)
        {
            out.push(i);
            want.next();
        }
    }
    want.peek().is_none().then_some(out)
}

fn is_sep(c: char) -> bool {
    matches!(c, '/' | '.' | '_' | '-' | ' ')
}

fn at_boundary(c: &[char], i: usize) -> bool {
    let Some(prev) = i.checked_sub(1).and_then(|p| c.get(p)) else {
        return true;
    };
    is_sep(*prev) || (prev.is_lowercase() && c.get(i).is_some_and(|x| x.is_uppercase()))
}

/// `None` when `query` is not an ordered subsequence of `candidate`. Higher is better.
// shortcut: greedy (not optimal) placement, tried first inside the file name; upgrade to DP if ranking feels off.
#[must_use]
pub fn score(query: &str, candidate: &str) -> Option<(i64, Vec<usize>)> {
    let q: Vec<char> = query.chars().collect();
    if q.is_empty() {
        return Some((0, Vec::new()));
    }
    let c: Vec<char> = candidate.chars().collect();
    let sensitive = q.iter().any(|x| x.is_uppercase());
    let name = c.iter().rposition(|&x| x == '/').map_or(0, |p| p + 1);
    let idx = greedy(&q, &c, name, sensitive).or_else(|| greedy(&q, &c, 0, sensitive))?;
    let mut total = 0i64;
    let mut prev: Option<usize> = None;
    for &i in &idx {
        total += 1;
        if at_boundary(&c, i) {
            total += 10;
        }
        if prev.is_some_and(|p| p + 1 == i) {
            total += 20;
        }
        if i >= name {
            total += 20;
        }
        prev = Some(i);
    }
    Some((total - i64::try_from(c.len()).unwrap_or(i64::MAX), idx))
}

/// Best `limit` matches, best first; ties: shorter candidate, then input order.
#[must_use]
pub fn rank<'a>(
    query: &str,
    candidates: impl IntoIterator<Item = &'a str>,
    limit: usize,
) -> Vec<(usize, Vec<usize>)> {
    let mut hits: Vec<(i64, usize, usize, Vec<usize>)> = candidates
        .into_iter()
        .enumerate()
        .filter_map(|(i, s)| score(query, s).map(|(sc, m)| (sc, s.chars().count(), i, m)))
        .collect();
    hits.sort_by_key(|(sc, len, i, _)| (Reverse(*sc), *len, *i));
    hits.into_iter()
        .take(limit)
        .map(|(_, _, i, m)| (i, m))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn prefers_file_name_match() {
        let c = ["src/a/c/c/o/u/n/t.java", "Account.java"];
        assert_eq!(rank("acc", c, 5).first().map(|h| h.0), Some(1));
        assert!(score("zzz", "Account.java").is_none());
        assert_eq!(score("", "x"), Some((0, vec![])));
        assert_eq!(score("Ac", "account").map(|_| ()), None);
    }

    #[test]
    fn rank_limits_and_is_stable() {
        let r = rank("a", ["ba", "ab", "ab"], 2);
        assert_eq!(r.iter().map(|h| h.0).collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn perf_10k() {
        let paths: Vec<String> = (0..10_000)
            .map(|i| format!("src/module{}/pkg{}/Account{i}Service.java", i % 50, i % 7))
            .collect();
        let t = std::time::Instant::now();
        let r = rank("acnt", paths.iter().map(String::as_str), 50);
        let dt = t.elapsed();
        #[expect(clippy::print_stderr, reason = "perf measurement")]
        {
            eprintln!("rank 10k: {dt:?}");
        }
        assert_eq!(r.len(), 50);
        let limit = if cfg!(debug_assertions) { 1000 } else { 100 };
        assert!(dt.as_millis() < limit, "{dt:?}");
    }

    proptest! {
        #[test]
        fn score_invariants(q in "\\PC{0,6}", c in "\\PC{0,40}") {
            if let Some((_, idx)) = score(&q, &c) {
                let cc: Vec<char> = c.chars().collect();
                prop_assert!(idx.windows(2).all(|w| w[0] < w[1]));
                prop_assert_eq!(idx.len(), q.chars().count());
                for (qc, &i) in q.chars().zip(&idx) {
                    prop_assert!(i < cc.len());
                    prop_assert!(eq(qc, cc[i], false));
                }
            }
        }
    }
}
