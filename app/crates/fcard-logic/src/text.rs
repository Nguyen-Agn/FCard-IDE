//! Decode/encode file bytes keeping BOM and line endings.

const BOM: &[u8] = b"\xEF\xBB\xBF";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextFormat {
    pub bom: bool,
    /// Every line ending in the file is CRLF (mixed files stay `false` so they round-trip as-is).
    pub crlf: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DecodeError {
    Binary,
    NotUtf8,
}

/// Strip a UTF-8 BOM, keep line endings as-is. NUL byte in first 8 KiB => Binary.
pub fn decode(bytes: &[u8]) -> Result<(String, TextFormat), DecodeError> {
    if bytes.iter().take(8192).any(|&b| b == 0) {
        return Err(DecodeError::Binary);
    }
    let (bom, body) = match bytes.strip_prefix(BOM) {
        Some(rest) => (true, rest),
        None => (false, bytes),
    };
    let text = std::str::from_utf8(body).map_err(|_| DecodeError::NotUtf8)?;
    let crlf_count = text.matches("\r\n").count();
    let lf_count = text.matches('\n').count();
    let crlf = crlf_count > 0 && crlf_count == lf_count;
    Ok((text.to_owned(), TextFormat { bom, crlf }))
}

/// Add BOM back if `fmt.bom`; if `fmt.crlf` turn lone "\n" into "\r\n".
pub fn encode(text: &str, fmt: TextFormat) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 3);
    if fmt.bom {
        out.extend_from_slice(BOM);
    }
    if fmt.crlf {
        let mut prev = ' ';
        let mut buf = [0u8; 4];
        for c in text.chars() {
            if c == '\n' && prev != '\r' {
                out.push(b'\r');
            }
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            prev = c;
        }
    } else {
        out.extend_from_slice(text.as_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn roundtrip(b: &[u8]) {
        let (t, f) = decode(b).unwrap();
        assert_eq!(encode(&t, f), b);
    }

    #[test]
    fn roundtrips() {
        roundtrip(b"\xEF\xBB\xBFhello\n");
        roundtrip(b"a\r\nb\r\nc");
        roundtrip(b"a\r\nb\nc\r\n");
        roundtrip(b"no newline");
        roundtrip(b"");
        roundtrip(b"\xEF\xBB\xBF");
        roundtrip("h\u{e9}llo \u{1F600}\r\n".as_bytes());
    }

    #[test]
    fn lone_lf_in_crlf_file_becomes_crlf() {
        let (mut t, f) = decode(b"a\r\nb\r\n").unwrap();
        assert!(f.crlf);
        t.push_str("c\n");
        assert_eq!(encode(&t, f), b"a\r\nb\r\nc\r\n");
    }

    #[test]
    fn nul_is_binary_and_bad_utf8_rejected() {
        assert_eq!(decode(b"ab\0cd"), Err(DecodeError::Binary));
        assert_eq!(decode(b"\xCA\xFE\xBA\xBE\0\0"), Err(DecodeError::Binary));
        assert_eq!(decode(b"\xFF\xFE"), Err(DecodeError::NotUtf8));
    }

    proptest! {
        #[test]
        fn prop_roundtrip(s in "[^\0]*", bom in any::<bool>()) {
            let mut b = if bom { BOM.to_vec() } else { vec![] };
            b.extend_from_slice(s.as_bytes());
            let (t, f) = decode(&b).unwrap();
            prop_assert_eq!(encode(&t, f), b);
        }

        #[test]
        fn prop_roundtrip_line_endings(s in "[a-z\r\n]*") {
            let (t, f) = decode(s.as_bytes()).unwrap();
            prop_assert_eq!(encode(&t, f), s.as_bytes());
        }

        #[test]
        fn prop_decode_never_panics(b in proptest::collection::vec(any::<u8>(), 0..200)) {
            let _ = decode(&b);
        }
    }
}
