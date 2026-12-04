//! Column conversions: the editor counts characters, LSP (jdtls) counts UTF-16 units [V6, V7, C1].
//! Every LSP position passes through here.

/// UTF-16 column on `line` → character column. Past the end (or inside a surrogate pair) clamps.
pub fn utf16_to_chars(line: &str, col16: u32) -> u32 {
    let mut units = 0u32;
    let mut chars = 0u32;
    for c in line.chars() {
        let next = units.saturating_add(u32::try_from(c.len_utf16()).unwrap_or(2));
        if next > col16 {
            break;
        }
        units = next;
        chars = chars.saturating_add(1);
    }
    chars
}

/// Character column on `line` → UTF-16 column. Past the end clamps.
pub fn chars_to_utf16(line: &str, col: u32) -> u32 {
    line.chars()
        .take(usize::try_from(col).unwrap_or(usize::MAX))
        .map(|c| u32::try_from(c.len_utf16()).unwrap_or(2))
        .fold(0u32, u32::saturating_add)
}

/// Character column of the first non-blank on `line` (its end when blank): where a jump to a
/// line lands, so the cursor is inside a declaration that starts after the indentation.
pub fn first_non_blank(line: &str) -> u32 {
    let n = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn first_non_blank_skips_indentation() {
        assert_eq!(first_non_blank("    public void f() {"), 4);
        assert_eq!(first_non_blank("\tx"), 1);
        assert_eq!(first_non_blank("x"), 0);
        assert_eq!(first_non_blank("   "), 3);
    }

    #[test]
    fn ascii_is_identity() {
        assert_eq!(utf16_to_chars("abc", 2), 2);
        assert_eq!(chars_to_utf16("abc", 2), 2);
    }

    #[test]
    fn emoji_takes_two_units() {
        let line = "a😀b";
        assert_eq!(chars_to_utf16(line, 2), 3);
        assert_eq!(utf16_to_chars(line, 3), 2);
        // Inside the surrogate pair: stay before the emoji.
        assert_eq!(utf16_to_chars(line, 2), 1);
    }

    #[test]
    fn accents_and_cjk_take_one_unit() {
        assert_eq!(chars_to_utf16("tiếng 中文", 8), 8);
    }

    #[test]
    fn clamps_past_end() {
        assert_eq!(utf16_to_chars("ab", 9), 2);
        assert_eq!(chars_to_utf16("ab", 9), 2);
    }

    proptest! {
        #[test]
        fn roundtrip(line in "\\PC{0,40}", col in 0u32..50) {
            let col = col.min(u32::try_from(line.chars().count()).unwrap());
            prop_assert_eq!(utf16_to_chars(&line, chars_to_utf16(&line, col)), col);
        }

        #[test]
        fn never_past_end(line in "\\PC{0,40}", col16 in 0u32..100) {
            prop_assert!(utf16_to_chars(&line, col16) as usize <= line.chars().count());
        }
    }
}
