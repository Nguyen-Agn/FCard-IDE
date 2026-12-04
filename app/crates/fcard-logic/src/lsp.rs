//! LSP base protocol: `Content-Length` framing [C5], `file://` URIs.

use std::fmt::Write as _;

const SEP: &[u8] = b"\r\n\r\n";

/// Absolute path → `file://` URI, percent-encoding everything but unreserved bytes and `/`.
pub fn path_to_uri(path: &str) -> String {
    let mut out = String::from("file://");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// `file://` URI → path; `None` for other schemes or broken escapes.
pub fn uri_to_path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(rest.len());
    let mut it = rest.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let hex = [it.next()?, it.next()?];
            let s = std::str::from_utf8(&hex).ok()?;
            bytes.push(u8::from_str_radix(s, 16).ok()?);
        } else {
            bytes.push(b);
        }
    }
    String::from_utf8(bytes).ok()
}

/// One message, framed.
pub fn encode(body: &[u8]) -> Vec<u8> {
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body);
    out
}

/// A header without a valid `Content-Length`; its bytes were dropped.
#[derive(Debug, PartialEq, Eq)]
pub struct BadHeader;

/// Splits a byte stream (cut and glued anywhere) back into message bodies.
#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
}

impl Decoder {
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// The next complete body, or `None` until more bytes arrive.
    pub fn frame(&mut self) -> Option<Result<Vec<u8>, BadHeader>> {
        let end = self.buf.windows(SEP.len()).position(|w| w == SEP)?;
        let start = end.checked_add(SEP.len())?;
        let Some(len) = self.buf.get(..end).and_then(content_length) else {
            self.buf.drain(..start);
            return Some(Err(BadHeader));
        };
        let stop = start.checked_add(len)?;
        let body = self.buf.get(start..stop)?.to_vec();
        self.buf.drain(..stop);
        Some(Ok(body))
    }
}

fn content_length(header: &[u8]) -> Option<usize> {
    std::str::from_utf8(header)
        .ok()?
        .split("\r\n")
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse().ok())?
        })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn all(d: &mut Decoder) -> Vec<Result<Vec<u8>, BadHeader>> {
        std::iter::from_fn(|| d.frame()).collect()
    }

    #[test]
    fn two_glued_messages() {
        let mut d = Decoder::default();
        let mut bytes = encode(b"{\"a\":1}");
        bytes.extend(encode("{\"b\":\"ế😀\"}".as_bytes()));
        d.push(&bytes);
        assert_eq!(
            all(&mut d),
            vec![
                Ok(b"{\"a\":1}".to_vec()),
                Ok("{\"b\":\"ế😀\"}".as_bytes().to_vec())
            ]
        );
    }

    #[test]
    fn extra_headers_and_case() {
        let mut d = Decoder::default();
        d.push(b"content-type: x\r\ncontent-length: 2\r\n\r\nhi");
        assert_eq!(all(&mut d), vec![Ok(b"hi".to_vec())]);
    }

    #[test]
    fn bad_header_is_skipped() {
        let mut d = Decoder::default();
        d.push(b"Content-Length: x\r\n\r\n");
        d.push(&encode(b"ok"));
        assert_eq!(all(&mut d), vec![Err(BadHeader), Ok(b"ok".to_vec())]);
    }

    #[test]
    fn uris() {
        assert_eq!(
            path_to_uri("/a b/Tiếng.java"),
            "file:///a%20b/Ti%E1%BA%BFng.java"
        );
        assert_eq!(uri_to_path("file:///a%20b/x").as_deref(), Some("/a b/x"));
        assert_eq!(uri_to_path("jdt://contents/x"), None);
        assert_eq!(uri_to_path("file:///%G1"), None);
    }

    proptest! {
        #[test]
        fn uri_roundtrip(path in "/\\PC{0,30}") {
            prop_assert_eq!(uri_to_path(&path_to_uri(&path)), Some(path));
        }

        #[test]
        fn uri_never_panics(s in "file://.{0,30}") {
            let _ = uri_to_path(&s);
        }

        #[test]
        fn any_split_gives_the_same_bodies(
            bodies in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..50), 0..5),
            cuts in prop::collection::vec(0usize..400, 0..8),
        ) {
            let stream: Vec<u8> = bodies.iter().flat_map(|b| encode(b)).collect();
            let mut cuts: Vec<usize> = cuts.into_iter().map(|c| c.min(stream.len())).collect();
            cuts.sort_unstable();
            let mut d = Decoder::default();
            let mut got = Vec::new();
            let mut from = 0;
            for c in cuts.into_iter().chain([stream.len()]) {
                d.push(&stream[from..c]);
                from = c;
                got.extend(all(&mut d));
            }
            prop_assert_eq!(got, bodies.into_iter().map(Ok).collect::<Vec<_>>());
        }

        #[test]
        fn garbage_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..200)) {
            let mut d = Decoder::default();
            d.push(&bytes);
            let _ = all(&mut d);
        }
    }
}
