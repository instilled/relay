//! The keys you can set (`config.json`'s `keys`): `detach` and `read`, a
//! ctrl key each, heard in the bytes typed while attached, however the
//! terminal sends them; and `back`, a key the list reads (crossterm's
//! events) that steps back out of the reader and the picker.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::{Deserialize, Serialize};

/// A ctrl key: `ctrl+` and a letter, one of `\ ] [ ^ _`, or a digit from 2
/// to 7 — what a terminal sends as one control byte (where there is one), or
/// as an escape once the program attached has switched on an enhanced
/// keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CtrlKey(char);

impl CtrlKey {
    pub const DETACH: CtrlKey = CtrlKey('\\');
    pub const READ: CtrlKey = CtrlKey(']');

    /// `ctrl+]`, `ctrl+g`, `ctrl+\`; case aside. Letters that are a key every
    /// session needs (`ctrl+m` enter, `ctrl+i` tab, `ctrl+j` a new line,
    /// `ctrl+h` backspace) and `ctrl+c` are refused.
    pub fn parse(s: &str) -> Result<CtrlKey, String> {
        let lower = s.trim().to_lowercase();
        let Some(rest) = lower.strip_prefix("ctrl+") else {
            return Err(format!("{s:?} is not a ctrl key (ctrl+] , ctrl+\\, ctrl+g)"));
        };
        let mut chars = rest.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return Err(format!("{s:?} is not ctrl and one key"));
        };
        match c {
            'm' | 'i' | 'j' | 'h' | 'c' => Err(format!("{s:?} is a key every session needs; pick another")),
            'a'..='z' | '\\' | ']' | '[' | '^' | '_' | '2'..='7' => Ok(CtrlKey(c)),
            _ => Err(format!(
                "{s:?}: ctrl goes with a letter, one of \\ ] [ ^ _, or a digit from 2 to 7"
            )),
        }
    }

    /// As you would write it: `ctrl+]`.
    pub fn label(self) -> String {
        format!("ctrl+{}", self.0)
    }

    /// As a terminal's title says it: `^]`.
    pub fn caret(self) -> String {
        format!("^{}", self.0.to_ascii_uppercase())
    }

    /// The control byte a terminal sends for it, where there is one other
    /// than `ESC` (which `ctrl+[` and `ctrl+3` are, and would be every escape).
    pub fn byte(self) -> Option<u8> {
        let b = match self.0 {
            'a'..='z' => self.0 as u8 - b'a' + 1,
            '\\' | '4' => 0x1c,
            ']' | '5' => 0x1d,
            '^' | '6' => 0x1e,
            '_' | '7' => 0x1f,
            '2' => 0x00,
            _ => return None,
        };
        Some(b)
    }

    /// Bytes a terminal could have sent for it: its control byte, else its
    /// kitty keyboard escape.
    pub fn typed(self) -> Vec<u8> {
        match self.byte() {
            Some(b) => vec![b],
            None => format!("\x1b[{};5u", self.code()).into_bytes(),
        }
    }

    /// The key's code in the kitty keyboard protocol and xterm's
    /// modifyOtherKeys: its character.
    fn code(self) -> u32 {
        self.0 as u32
    }

    /// Whether a key the list read is this one: the key with ctrl, as an
    /// enhanced keyboard reports it, or as crossterm reads its control byte
    /// (`0x1c`–`0x1f` come as ctrl and `4`–`7`, `0x00` as ctrl and space).
    pub fn is(self, k: &KeyEvent) -> bool {
        if !k.modifiers.contains(KeyModifiers::CONTROL) {
            return false;
        }
        let KeyCode::Char(c) = k.code else { return false };
        if c.to_ascii_lowercase() == self.0 {
            return true;
        }
        match self.byte() {
            Some(b @ 0x1c..=0x1f) => c == (b - 0x1c + b'4') as char,
            Some(0x00) => c == ' ',
            _ => false,
        }
    }

    /// Whether a CSI's parameters and final byte are a press of it: the
    /// kitty keyboard protocol's `<code>;<mods>u` (the key may carry its
    /// shifted and base alternates, `54:94`, and the mods an event type,
    /// `5:1`; a release, `:3`, is no press) or xterm's modifyOtherKeys
    /// `27;<mods>;<code>~`, where the mods hold ctrl.
    fn is_csi(self, params: &[u8], fin: u8) -> bool {
        let Ok(params) = std::str::from_utf8(params) else {
            return false;
        };
        let fields: Vec<&str> = params.split(';').collect();
        let num = |f: &str| f.parse::<u32>().ok();
        let first = |f: &str| f.split(':').next().and_then(num);
        // Ctrl among the modifiers (1 + a bit set: ctrl is 4), and not a release.
        let ctrl = |f: &str| {
            let mut parts = f.split(':');
            let mods = parts.next().and_then(num);
            let event = parts.next().and_then(num).unwrap_or(1);
            mods.is_some_and(|m| m >= 1 && (m - 1) & 4 != 0) && event != 3
        };
        let want = self.code();
        match (fin, fields.as_slice()) {
            // The key, or what shift made of it (`ctrl+^` is ctrl+shift+6).
            (b'u', [key, mods, ..]) => key.split(':').take(2).filter_map(num).any(|k| k == want) && ctrl(mods),
            (b'~', [code, mods, key]) => first(code) == Some(27) && ctrl(mods) && first(key) == Some(want),
            _ => false,
        }
    }
}

/// Where the first of `keys` starts in typed bytes, and which of them it
/// is, however the terminal sent it: the plain control byte; or, once the
/// attached program switched on an enhanced keyboard, the kitty keyboard
/// protocol's escape (Ghostty, kitty, WezTerm, iTerm2 with CSI u) or
/// xterm's modifyOtherKeys.
pub fn find(bytes: &[u8], keys: &[CtrlKey]) -> Option<(usize, usize)> {
    let mut i = 0;
    while i < bytes.len() {
        if let Some(k) = keys.iter().position(|k| k.byte() == Some(bytes[i])) {
            return Some((i, k));
        }
        if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'[') {
            // The parameters up to the final byte.
            let start = i + 2;
            let end = (start..bytes.len()).find(|&j| (0x40..=0x7e).contains(&bytes[j]));
            if let Some(end) = end
                && let Some(k) = keys.iter().position(|k| k.is_csi(&bytes[start..end], bytes[end]))
            {
                return Some((i, k));
            }
        }
        i += 1;
    }
    None
}

/// A key as crossterm reads it: `esc`, `q`, `ctrl+g`, `alt+left`, `enter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeySpec {
    pub code: KeyCode,
    pub mods: KeyModifiers,
}

impl KeySpec {
    pub const BACK: KeySpec = KeySpec {
        code: KeyCode::Esc,
        mods: KeyModifiers::NONE,
    };

    pub fn parse(s: &str) -> Result<KeySpec, String> {
        let lower = s.trim().to_lowercase();
        let mut parts: Vec<&str> = lower.split('+').collect();
        // `ctrl++`: the last key is a plus.
        if lower.ends_with("++") {
            parts.truncate(parts.len() - 2);
            parts.push("+");
        }
        let Some(key) = parts.pop().filter(|k| !k.is_empty()) else {
            return Err(format!("{s:?} names no key"));
        };
        let mut mods = KeyModifiers::NONE;
        for m in parts {
            mods |= match m {
                "ctrl" => KeyModifiers::CONTROL,
                "alt" => KeyModifiers::ALT,
                "shift" => KeyModifiers::SHIFT,
                _ => return Err(format!("{s:?}: {m:?} is not ctrl, alt or shift")),
            };
        }
        let code = match key {
            "esc" | "escape" => KeyCode::Esc,
            "enter" | "return" => KeyCode::Enter,
            "tab" => KeyCode::Tab,
            "backspace" => KeyCode::Backspace,
            "left" => KeyCode::Left,
            "right" => KeyCode::Right,
            "up" => KeyCode::Up,
            "down" => KeyCode::Down,
            "space" => KeyCode::Char(' '),
            k if k.chars().count() == 1 => KeyCode::Char(k.chars().next().expect("one")),
            _ => return Err(format!("{s:?}: {key:?} is not a key (esc, q, ctrl+g, left, …)")),
        };
        Ok(KeySpec { code, mods })
    }

    pub fn label(self) -> String {
        let mut out = String::new();
        for (m, w) in [
            (KeyModifiers::CONTROL, "ctrl+"),
            (KeyModifiers::ALT, "alt+"),
            (KeyModifiers::SHIFT, "shift+"),
        ] {
            if self.mods.contains(m) {
                out.push_str(w);
            }
        }
        out.push_str(&match self.code {
            KeyCode::Esc => "esc".into(),
            KeyCode::Enter => "enter".into(),
            KeyCode::Tab => "tab".into(),
            KeyCode::Backspace => "backspace".into(),
            KeyCode::Left => "left".into(),
            KeyCode::Right => "right".into(),
            KeyCode::Up => "up".into(),
            KeyCode::Down => "down".into(),
            KeyCode::Char(' ') => "space".into(),
            KeyCode::Char(c) => c.to_string(),
            other => format!("{other:?}").to_lowercase(),
        });
        out
    }

    /// Whether the list read it: the same key with the same modifiers (a
    /// letter's case aside).
    pub fn is(self, k: &KeyEvent) -> bool {
        let same = match (self.code, k.code) {
            (KeyCode::Char(a), KeyCode::Char(b)) => a.eq_ignore_ascii_case(&b),
            (a, b) => a == b,
        };
        same && k.modifiers - KeyModifiers::SHIFT == self.mods - KeyModifiers::SHIFT
    }
}

/// The keys as set: `detach` and `read` while attached, `back` in the
/// reader and the picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keys {
    pub detach: CtrlKey,
    pub read: CtrlKey,
    pub back: KeySpec,
}

impl Default for Keys {
    fn default() -> Self {
        Keys {
            detach: CtrlKey::DETACH,
            read: CtrlKey::READ,
            back: KeySpec::BACK,
        }
    }
}

/// The `keys` section as written: each a key in words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct KeysFile {
    pub detach: String,
    pub read: String,
    pub back: String,
}

impl Default for KeysFile {
    fn default() -> Self {
        Keys::default().file()
    }
}

impl KeysFile {
    pub fn is_default(&self) -> bool {
        *self == KeysFile::default()
    }
}

impl Keys {
    /// The section read: each key checked, and `detach` and `read` apart
    /// (two keys a terminal sends the same byte for are one).
    pub fn parse(f: &KeysFile) -> Result<Keys, String> {
        let detach = CtrlKey::parse(&f.detach).map_err(|e| format!("keys.detach: {e}"))?;
        let read = CtrlKey::parse(&f.read).map_err(|e| format!("keys.read: {e}"))?;
        let back = KeySpec::parse(&f.back).map_err(|e| format!("keys.back: {e}"))?;
        if detach == read || detach.byte().is_some() && detach.byte() == read.byte() {
            return Err(format!(
                "keys.detach and keys.read are the same key to a terminal ({} and {})",
                detach.label(),
                read.label()
            ));
        }
        Ok(Keys { detach, read, back })
    }

    pub fn file(&self) -> KeysFile {
        KeysFile {
            detach: self.detach.label(),
            read: self.read.label(),
            back: self.back.label(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(s: &str) -> CtrlKey {
        CtrlKey::parse(s).unwrap()
    }

    #[test]
    fn a_ctrl_key_is_ctrl_and_a_letter_a_mark_or_a_digit_a_terminal_can_send() {
        assert_eq!(k("ctrl+]").byte(), Some(0x1d));
        assert_eq!(k("ctrl+\\").byte(), Some(0x1c));
        assert_eq!(k("Ctrl+G").byte(), Some(0x07));
        assert_eq!(k("ctrl+^").byte(), Some(0x1e));
        assert_eq!(k("ctrl+_").byte(), Some(0x1f));
        assert_eq!(k("ctrl+5").byte(), Some(0x1d));
        assert_eq!(k("ctrl+[").byte(), None, "ESC: only as an escape");
        assert_eq!(k("ctrl+]").label(), "ctrl+]");
        assert_eq!(k("ctrl+]").caret(), "^]");
        for bad in [
            "]", "alt+]", "ctrl+", "ctrl+ab", "ctrl+m", "ctrl+i", "ctrl+c", "ctrl+1", "ctrl+8", "ctrl+/", "ctrl+é",
        ] {
            assert!(CtrlKey::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_ctrl_key_is_found_in_every_way_a_terminal_sends_it() {
        let both = [CtrlKey::DETACH, CtrlKey::READ];
        // The plain bytes.
        assert_eq!(find(b"ab\x1dcd", &both), Some((2, 1)));
        assert_eq!(find(b"\x1c", &both), Some((0, 0)));
        // The kitty keyboard protocol.
        assert_eq!(find(b"x\x1b[93;5u", &both), Some((1, 1)));
        assert_eq!(find(b"\x1b[93;5:1u", &both), Some((0, 1)), "a press");
        assert_eq!(find(b"\x1b[93;5:3u", &both), None, "a release");
        assert_eq!(find(b"\x1b[93:125;5u", &both), Some((0, 1)), "with alternates");
        assert_eq!(find(b"\x1b[93;133u", &both), Some((0, 1)), "ctrl with num lock");
        assert_eq!(find(b"\x1b[92;5u", &both), Some((0, 0)));
        // xterm's modifyOtherKeys.
        assert_eq!(find(b"\x1b[27;5;93~", &both), Some((0, 1)));
        assert_eq!(find(b"\x1b[27;5;92~", &both), Some((0, 0)));
        // ctrl+^ is ctrl+shift+6: the shifted key is an alternate.
        assert_eq!(find(b"\x1b[54:94;6u", &[k("ctrl+^")]), Some((0, 0)));
        // A letter.
        assert_eq!(find(b"\x1b[103;5u", &[k("ctrl+g")]), Some((0, 0)));
        assert_eq!(find(b"\x07", &[k("ctrl+g")]), Some((0, 0)));
        // Not it.
        for not in [
            b"\x1b[93u".as_slice(),
            b"\x1b[93;3u",
            b"\x1b[97;5u",
            b"\x1b[27;5;97~",
            b"\x1b[A",
            b"\x1b[1;5A",
            b"]",
            b"\x1b",
            b"\x1b[93;5",
        ] {
            assert_eq!(find(not, &both), None, "{not:?}");
        }
        // The first of them, after what was typed.
        assert_eq!(find(b"hi\x1b[A\x1b[93;5u\x1c", &both), Some((5, 1)));
    }

    #[test]
    fn the_list_hears_a_ctrl_key_as_crossterm_reads_it() {
        let ev = |c, m| KeyEvent::new(KeyCode::Char(c), m);
        let read = CtrlKey::READ;
        assert!(read.is(&ev(']', KeyModifiers::CONTROL)), "an enhanced keyboard");
        assert!(
            read.is(&ev('5', KeyModifiers::CONTROL)),
            "the byte 0x1d, as crossterm reads it"
        );
        assert!(!read.is(&ev(']', KeyModifiers::NONE)));
        assert!(!read.is(&ev('4', KeyModifiers::CONTROL)));
        assert!(k("ctrl+g").is(&ev('g', KeyModifiers::CONTROL)));
    }

    #[test]
    fn back_is_a_key_in_words() {
        let esc = KeySpec::parse("esc").unwrap();
        assert!(esc.is(&KeyEvent::from(KeyCode::Esc)));
        assert!(!esc.is(&KeyEvent::from(KeyCode::Char('q'))));
        let g = KeySpec::parse("ctrl+g").unwrap();
        assert!(g.is(&KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL)));
        assert!(!g.is(&KeyEvent::from(KeyCode::Char('g'))));
        assert_eq!(g.label(), "ctrl+g");
        assert_eq!(KeySpec::parse("q").unwrap().label(), "q");
        assert_eq!(KeySpec::parse("alt+left").unwrap().label(), "alt+left");
        for bad in ["", "hyper+q", "f13", "ctrl+"] {
            assert!(KeySpec::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_keys_parse_from_their_section_and_two_that_are_one_byte_are_refused() {
        assert_eq!(Keys::parse(&KeysFile::default()).unwrap(), Keys::default());
        let f = |d: &str, r: &str| KeysFile {
            detach: d.into(),
            read: r.into(),
            back: "esc".into(),
        };
        assert!(Keys::parse(&f("ctrl+\\", "ctrl+4")).is_err(), "both 0x1c");
        assert!(Keys::parse(&f("ctrl+g", "ctrl+g")).is_err());
        let e = Keys::parse(&f("q", "ctrl+]")).unwrap_err();
        assert!(e.starts_with("keys.detach"), "{e}");
        assert!(Keys::parse(&f("ctrl+g", "ctrl+]")).is_ok());
    }
}
