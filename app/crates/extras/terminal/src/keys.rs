//! Keystroke to xterm bytes (design 7.6). Pure.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Mods {
    /// xterm modifier parameter: 1 + shift + 2 alt + 4 ctrl (1 = none).
    fn param(self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.ctrl)
    }

    fn any(self) -> bool {
        self.ctrl || self.alt || self.shift
    }
}

/// Keys the app keeps for itself while the terminal has focus: copy, paste, the terminal commands.
pub fn reserved(key: &str, m: Mods) -> bool {
    // shortcut: fixed list; follow `settings.keymap` if users rebind these.
    (m.ctrl && m.shift && matches!(key, "c" | "v" | "`" | "~")) || (m.ctrl && !m.alt && key == "`")
}

/// `CSI <final>` or, with modifiers, `CSI 1;<m> <final>`.
fn csi_letter(fin: char, m: Mods) -> String {
    if m.any() {
        format!("\x1b[1;{}{fin}", m.param())
    } else {
        format!("\x1b[{fin}")
    }
}

/// `CSI <n> ~` with optional modifiers.
fn csi_tilde(n: u8, m: Mods) -> String {
    if m.any() {
        format!("\x1b[{n};{}~", m.param())
    } else {
        format!("\x1b[{n}~")
    }
}

fn named(key: &str, m: Mods, app_cursor: bool) -> Option<String> {
    let arrow = |fin: char| {
        if app_cursor && !m.any() {
            format!("\x1bO{fin}")
        } else {
            csi_letter(fin, m)
        }
    };
    let ss3 = |fin: char| {
        if m.any() {
            csi_letter(fin, m)
        } else {
            format!("\x1bO{fin}")
        }
    };
    Some(match key {
        "up" => arrow('A'),
        "down" => arrow('B'),
        "right" => arrow('C'),
        "left" => arrow('D'),
        "home" if app_cursor && !m.any() => "\x1bOH".into(),
        "end" if app_cursor && !m.any() => "\x1bOF".into(),
        "home" => csi_letter('H', m),
        "end" => csi_letter('F', m),
        "insert" => csi_tilde(2, m),
        "delete" => csi_tilde(3, m),
        "pageup" => csi_tilde(5, m),
        "pagedown" => csi_tilde(6, m),
        "f1" => ss3('P'),
        "f2" => ss3('Q'),
        "f3" => ss3('R'),
        "f4" => ss3('S'),
        "f5" => csi_tilde(15, m),
        "f6" => csi_tilde(17, m),
        "f7" => csi_tilde(18, m),
        "f8" => csi_tilde(19, m),
        "f9" => csi_tilde(20, m),
        "f10" => csi_tilde(21, m),
        "f11" => csi_tilde(23, m),
        "f12" => csi_tilde(24, m),
        _ => return None,
    })
}

/// The control byte for Ctrl + `c`, if there is one.
fn control(c: char) -> Option<u8> {
    let b = u8::try_from(c.to_ascii_lowercase()).ok()?;
    match b {
        b'a'..=b'z' => Some(b - b'a' + 1),
        b'@' | b' ' => Some(0),
        b'[' => Some(0x1b),
        b'\\' => Some(0x1c),
        b']' => Some(0x1d),
        b'^' | b'6' => Some(0x1e),
        b'_' | b'-' => Some(0x1f),
        _ => None,
    }
}

/// Bytes to send for a key press. `key` is GPUI's key name, `key_char` the text it types.
pub fn key_bytes(key: &str, key_char: Option<&str>, m: Mods, app_cursor: bool) -> Option<Vec<u8>> {
    let simple = match key {
        "enter" => Some("\r"),
        "tab" if m.shift => Some("\x1b[Z"),
        "tab" => Some("\t"),
        "escape" => Some("\x1b"),
        "backspace" if m.ctrl => Some("\x08"),
        "backspace" => Some("\x7f"),
        _ => None,
    };
    let seq = named(key, m, app_cursor);
    let body: Vec<u8> = if let Some(s) = simple {
        s.into()
    } else if let Some(s) = &seq {
        s.clone().into_bytes()
    } else if m.ctrl && key == "space" {
        vec![0]
    } else if m.ctrl {
        let mut chars = key.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => vec![control(c)?],
            _ => return None,
        }
    } else {
        key_char.filter(|s| !s.is_empty())?.as_bytes().to_vec()
    };
    // Alt sends ESC first; the modified named keys already carry alt in their parameter.
    let escaped = m.alt && seq.is_none();
    Some(if escaped {
        [&[0x1b][..], &body].concat()
    } else {
        body
    })
}

/// Text to paste, wrapped when the program asked for bracketed paste.
pub fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    if bracketed {
        // Strip ESC so pasted text cannot end the bracket early.
        let clean = text.replace('\x1b', "");
        format!("\x1b[200~{clean}\x1b[201~").into_bytes()
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Mods = Mods {
        ctrl: false,
        alt: false,
        shift: false,
    };
    const CTRL: Mods = Mods { ctrl: true, ..NONE };
    const ALT: Mods = Mods { alt: true, ..NONE };

    fn b(key: &str, ch: Option<&str>, m: Mods, app: bool) -> Option<Vec<u8>> {
        key_bytes(key, ch, m, app)
    }

    #[test]
    fn text_and_controls() {
        assert_eq!(b("a", Some("a"), NONE, false), Some(b"a".to_vec()));
        assert_eq!(b("c", None, CTRL, false), Some(vec![3]));
        assert_eq!(b("c", Some("\u{3}"), CTRL, false), Some(vec![3]));
        assert_eq!(b("space", None, CTRL, false), Some(vec![0]));
        assert_eq!(b("a", Some("a"), ALT, false), Some(vec![0x1b, b'a']));
        assert_eq!(b("enter", None, NONE, false), Some(b"\r".to_vec()));
        assert_eq!(b("backspace", None, NONE, false), Some(vec![0x7f]));
        assert_eq!(b("f12", None, CTRL, false), Some(b"\x1b[24;5~".to_vec()));
        assert_eq!(b("unknown", None, NONE, false), None);
    }

    #[test]
    fn arrows_follow_cursor_mode() {
        assert_eq!(b("up", None, NONE, false), Some(b"\x1b[A".to_vec()));
        assert_eq!(b("up", None, NONE, true), Some(b"\x1bOA".to_vec()));
        assert_eq!(b("left", None, CTRL, true), Some(b"\x1b[1;5D".to_vec()));
        assert_eq!(b("left", None, ALT, false), Some(b"\x1b[1;3D".to_vec()));
        assert_eq!(b("delete", None, NONE, false), Some(b"\x1b[3~".to_vec()));
        assert_eq!(b("f1", None, NONE, false), Some(b"\x1bOP".to_vec()));
    }

    #[test]
    fn paste() {
        assert_eq!(paste_bytes("a\nb", false), b"a\rb");
        assert_eq!(paste_bytes("a\x1bb", true), b"\x1b[200~ab\x1b[201~");
    }

    #[test]
    fn app_keys_stay_with_the_app() {
        let cs = Mods {
            ctrl: true,
            shift: true,
            alt: false,
        };
        assert!(reserved("c", cs));
        assert!(reserved("`", CTRL));
        assert!(!reserved("c", CTRL));
    }
}
