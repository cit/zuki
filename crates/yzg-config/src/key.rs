//! Key notation following Yazi: `a`, `<C-a>`, `<S-Tab>`, `<C-[>`, sequences.

use bitflags::bitflags;
use std::fmt;

bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
    pub struct Modifiers: u8 {
        const CONTROL = 1 << 0;
        const ALT     = 1 << 1;
        const SHIFT   = 1 << 2;
        const SUPER   = 1 << 3;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    Char(char),
    Enter,
    Esc,
    Tab,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    F(u8),
}

impl Key {
    /// Name inside `<...>`, e.g. `Space`, `Tab`, `lt`.
    pub fn name(self) -> String {
        match self {
            Key::Char(' ') => "Space".into(),
            Key::Char('<') => "lt".into(),
            Key::Char('>') => "gt".into(),
            Key::Char('\\') => "Bslash".into(),
            Key::Char(c) => c.to_string(),
            Key::Enter => "Enter".into(),
            Key::Esc => "Esc".into(),
            Key::Tab => "Tab".into(),
            Key::Backspace => "Backspace".into(),
            Key::Delete => "Delete".into(),
            Key::Insert => "Insert".into(),
            Key::Home => "Home".into(),
            Key::End => "End".into(),
            Key::PageUp => "PageUp".into(),
            Key::PageDown => "PageDown".into(),
            Key::Up => "Up".into(),
            Key::Down => "Down".into(),
            Key::Left => "Left".into(),
            Key::Right => "Right".into(),
            Key::F(n) => format!("F{n}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyEvent {
    pub key: Key,
    pub mods: Modifiers,
}

impl KeyEvent {
    pub fn new(key: Key, mods: Modifiers) -> Self {
        let mut event = Self { key, mods };
        event.normalize();
        event
    }

    /// Canonicalizes `<S-a>` to `A` resp. `<C-S-a>` to `<C-A>`.
    ///
    /// GDK already delivers the keyval `0x44` (= 'D') for Shift+D together
    /// with the set `SHIFT` modifier. We therefore evaluate the **shift state
    /// ourselves**: the character is reset to the letter of the physical key
    /// (lowercase) and the key is then canonicalized to uppercase.
    ///
    /// The same applies to special characters produced by the layout via shift:
    /// On DE, `/` = Shift+7, `?` = Shift+ß, `!` = Shift+1, … The keyval
    /// is then already the shifted character, so the consumed
    /// shift modifier is removed — terminals (and thus Yazi's keymap notation)
    /// do not know this modifier variant.
    ///
    /// Unicode lowercase letters are left untouched, because `to_uppercase`
    /// can produce multiple characters (e.g. `ß` → `SS`).
    fn normalize(&mut self) {
        if !self.mods.contains(Modifiers::SHIFT) {
            return;
        }
        let Key::Char(c) = self.key else {
            return;
        };
        if c.is_ascii_alphabetic() {
            self.key = Key::Char(c.to_ascii_uppercase());
            self.mods.remove(Modifiers::SHIFT);
        } else if (c.is_ascii_punctuation() || c == ' ')
            || (!c.is_lowercase() && c.is_alphabetic() && !c.is_ascii())
        {
            // The layout has already factored the shift into the keyval
            // (`/`, `@`, `?`, `Ä`, …) — just remove the modifier.
            // Digits stay out: for `Shift+1` we do not know whether
            // the layout delivers the character ('!') or the digit; yazi
            // binds digits with shift explicitly as <S-1>.
            self.mods.remove(Modifiers::SHIFT);
        }
    }
}

impl fmt::Display for KeyEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.mods.is_empty()
            && let Key::Char(c) = self.key
            && !matches!(c, ' ' | '<' | '>' | '\\')
        {
            return write!(f, "{c}");
        }

        write!(f, "<")?;
        if self.mods.contains(Modifiers::SUPER) {
            write!(f, "D-")?;
        }
        if self.mods.contains(Modifiers::CONTROL) {
            write!(f, "C-")?;
        }
        if self.mods.contains(Modifiers::ALT) {
            write!(f, "A-")?;
        }
        if self.mods.contains(Modifiers::SHIFT) {
            write!(f, "S-")?;
        }
        write!(f, "{}>", self.key.name())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyParseError {
    #[error("empty key notation")]
    Empty,
    #[error("expected exactly one character, got {0:?}")]
    MultipleChars(String),
    #[error("unclosed <...> notation: {0:?}")]
    Unclosed(String),
    #[error("unknown key name: <{0}>")]
    UnknownKey(String),
    #[error("missing key after modifiers: <{0}>")]
    MissingKey(String),
}

/// Parses a single key, not a sequence.
pub fn parse_key(src: &str) -> Result<KeyEvent, KeyParseError> {
    if src.is_empty() {
        return Err(KeyParseError::Empty);
    }

    if let Some(inner) = src.strip_prefix('<') {
        let Some(inner) = inner.strip_suffix('>') else {
            return Err(KeyParseError::Unclosed(src.to_string()));
        };
        if inner.is_empty() {
            return Err(KeyParseError::MissingKey(src.to_string()));
        }
        return parse_angle(inner, src);
    }

    let mut chars = src.chars();
    let c = chars.next().expect("non-empty");
    if chars.next().is_some() {
        return Err(KeyParseError::MultipleChars(src.to_string()));
    }
    Ok(KeyEvent::new(Key::Char(c), Modifiers::empty()))
}

fn parse_angle(inner: &str, original: &str) -> Result<KeyEvent, KeyParseError> {
    let mut rest = inner;
    let mut mods = Modifiers::empty();

    // Modifiers stand at the beginning as `C-`, `A-`, `S-`, `D-`. `<C-->`
    // is Ctrl+Minus, so parsing continues after the prefix.
    loop {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[1] == b'-' {
            let modifier = match bytes[0].to_ascii_uppercase() {
                b'C' => Modifiers::CONTROL,
                b'A' => Modifiers::ALT,
                b'S' => Modifiers::SHIFT,
                b'D' => Modifiers::SUPER,
                _ => break,
            };
            mods |= modifier;
            rest = &rest[2..];
        } else {
            break;
        }
    }

    if rest.is_empty() {
        return Err(KeyParseError::MissingKey(original.to_string()));
    }

    let key = parse_key_token(rest)?;
    Ok(KeyEvent::new(key, mods))
}

fn parse_key_token(token: &str) -> Result<Key, KeyParseError> {
    let mut chars = token.chars();
    let first = chars.next().expect("non-empty token");
    if chars.next().is_none() {
        return Ok(Key::Char(first));
    }

    // Names are case-insensitive; single characters were already handled above.
    let lower = token.to_ascii_lowercase();
    let key = match lower.as_str() {
        "esc" | "escape" => Key::Esc,
        "enter" | "return" => Key::Enter,
        "tab" => Key::Tab,
        "backspace" | "bs" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "insert" | "ins" => Key::Insert,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "space" => Key::Char(' '),
        "lt" => Key::Char('<'),
        "gt" => Key::Char('>'),
        "bslash" | "backslash" => Key::Char('\\'),
        "slash" => Key::Char('/'),
        "semicolon" => Key::Char(';'),
        "apostrophe" | "quote" => Key::Char('\''),
        "dquote" => Key::Char('"'),
        "backtick" => Key::Char('`'),
        "tilde" => Key::Char('~'),
        "minus" => Key::Char('-'),
        "plus" => Key::Char('+'),
        "equal" => Key::Char('='),
        "comma" => Key::Char(','),
        "period" | "dot" => Key::Char('.'),
        "underscore" => Key::Char('_'),
        "colon" => Key::Char(':'),
        "exclamation" => Key::Char('!'),
        "question" => Key::Char('?'),
        "at" => Key::Char('@'),
        "hash" => Key::Char('#'),
        "dollar" => Key::Char('$'),
        "percent" => Key::Char('%'),
        "caret" => Key::Char('^'),
        "ampersand" => Key::Char('&'),
        "asterisk" => Key::Char('*'),
        "parenleft" => Key::Char('('),
        "parenright" => Key::Char(')'),
        "braceleft" => Key::Char('{'),
        "braceright" => Key::Char('}'),
        "bracketleft" => Key::Char('['),
        "bracketright" => Key::Char(']'),
        "pipe" => Key::Char('|'),
        _ => {
            if let Some(number) = lower.strip_prefix('f')
                && let Ok(n) = number.parse::<u8>()
                && (1..=24).contains(&n)
            {
                return Ok(Key::F(n));
            }
            return Err(KeyParseError::UnknownKey(token.to_string()));
        }
    };

    Ok(key)
}

/// GDK keyval constants that are relevant for Yazi bindings.
///
/// Keyvals for special keys lie in the range `0xff00..=0xffff`; Unicode
/// characters take over their codepoint, above `0xff` with prefix
/// `0x01000000`. This allows the mapping to be tested without linking against GTK.
pub mod gdk_keyval {
    pub const BACKSPACE: u32 = 0xff08;
    pub const TAB: u32 = 0xff09;
    pub const RETURN: u32 = 0xff0d;
    pub const SCROLL_LOCK: u32 = 0xff14;
    pub const ESCAPE: u32 = 0xff1b;
    pub const HOME: u32 = 0xff50;
    pub const LEFT: u32 = 0xff51;
    pub const UP: u32 = 0xff52;
    pub const RIGHT: u32 = 0xff53;
    pub const DOWN: u32 = 0xff54;
    pub const PAGE_UP: u32 = 0xff55;
    pub const PAGE_DOWN: u32 = 0xff56;
    pub const END: u32 = 0xff57;
    pub const INSERT: u32 = 0xff63;
    pub const MODE_SWITCH: u32 = 0xff7e;
    pub const NUM_LOCK: u32 = 0xff7f;
    pub const DELETE: u32 = 0xffff;
    pub const ISO_LEVEL3_SHIFT: u32 = 0xfe03;
    pub const ISO_LEVEL5_SHIFT: u32 = 0xfe11;
    pub const ISO_LEFT_TAB: u32 = 0xfe20;
    pub const F1: u32 = 0xffbe;
    /// Real GDK F keys are contiguous, F1..=F35 = 0xffbe..=0xffe0.
    /// The modifier keyvals start at 0xffe1 (Shift_L).
    pub const F28: u32 = 0xffd9;
    pub const F35: u32 = 0xffe0;
    pub const SHIFT_L: u32 = 0xffe1;
    pub const SHIFT_R: u32 = 0xffe2;
    pub const CONTROL_L: u32 = 0xffe3;
    pub const CONTROL_R: u32 = 0xffe4;
    pub const CAPS_LOCK: u32 = 0xffe5;
    pub const SHIFT_LOCK: u32 = 0xffe6;
    pub const META_L: u32 = 0xffe7;
    pub const META_R: u32 = 0xffe8;
    pub const ALT_L: u32 = 0xffe9;
    pub const ALT_R: u32 = 0xffea;
    pub const SUPER_L: u32 = 0xffeb;
    pub const SUPER_R: u32 = 0xffec;
    pub const HYPER_L: u32 = 0xffed;
    pub const HYPER_R: u32 = 0xffee;
    pub const UNICODE_PREFIX: u32 = 0x0100_0000;
}

/// Converts a key into a GDK keyval.
pub fn to_keyval(event: KeyEvent) -> u32 {
    match event.key {
        Key::Char(c) => {
            let code = c as u32;
            if code <= 0xff {
                code
            } else {
                gdk_keyval::UNICODE_PREFIX | code
            }
        }
        Key::Enter => gdk_keyval::RETURN,
        Key::Esc => gdk_keyval::ESCAPE,
        Key::Tab if event.mods.contains(Modifiers::SHIFT) => gdk_keyval::ISO_LEFT_TAB,
        Key::Tab => gdk_keyval::TAB,
        Key::Backspace => gdk_keyval::BACKSPACE,
        Key::Delete => gdk_keyval::DELETE,
        Key::Insert => gdk_keyval::INSERT,
        Key::Home => gdk_keyval::HOME,
        Key::End => gdk_keyval::END,
        Key::PageUp => gdk_keyval::PAGE_UP,
        Key::PageDown => gdk_keyval::PAGE_DOWN,
        Key::Up => gdk_keyval::UP,
        Key::Down => gdk_keyval::DOWN,
        Key::Left => gdk_keyval::LEFT,
        Key::Right => gdk_keyval::RIGHT,
        Key::F(n) => gdk_keyval::F1 + u32::from(n - 1),
    }
}

/// Whether `keyval` is a modifier key (Shift, Ctrl, Alt, Super, lock
/// keys, …). On X11 a modifier arrives as a key press of its own, but
/// it carries no content; treating it as a key would abort running
/// sequences (for example the `,` prefix of the `,M` sort binding).
pub fn is_modifier_keyval(keyval: u32) -> bool {
    matches!(
        keyval,
        // Shift and Ctrl
        gdk_keyval::SHIFT_L
            | gdk_keyval::SHIFT_R
            | gdk_keyval::CONTROL_L
            | gdk_keyval::CONTROL_R
        // Alt, AltGr and other level shifts
            | gdk_keyval::ALT_L
            | gdk_keyval::ALT_R
            | gdk_keyval::ISO_LEVEL3_SHIFT
            | gdk_keyval::ISO_LEVEL5_SHIFT
            | gdk_keyval::MODE_SWITCH
        // Meta, Super and Hyper
            | gdk_keyval::META_L
            | gdk_keyval::META_R
            | gdk_keyval::SUPER_L
            | gdk_keyval::SUPER_R
            | gdk_keyval::HYPER_L
            | gdk_keyval::HYPER_R
        // Lock keys
            | gdk_keyval::CAPS_LOCK
            | gdk_keyval::SHIFT_LOCK
            | gdk_keyval::NUM_LOCK
            | gdk_keyval::SCROLL_LOCK
    )
}

/// Converts a GDK keyval plus modifiers into a canonical Yazi key.
///
/// Handles the X11/Wayland quirk that Shift+Tab arrives as
/// `ISO_Left_Tab`. Modifier-only keyvals and other non-mappable keyvals
/// yield `None`.
pub fn from_keyval(keyval: u32, mods: Modifiers) -> Option<KeyEvent> {
    if is_modifier_keyval(keyval) {
        return None;
    }
    let mut mods = mods;
    let key = match keyval {
        gdk_keyval::ISO_LEFT_TAB => {
            mods |= Modifiers::SHIFT;
            Key::Tab
        }
        gdk_keyval::RETURN | 0xff8d => Key::Enter,
        gdk_keyval::ESCAPE => Key::Esc,
        gdk_keyval::TAB => Key::Tab,
        gdk_keyval::BACKSPACE => Key::Backspace,
        gdk_keyval::DELETE => Key::Delete,
        gdk_keyval::INSERT => Key::Insert,
        gdk_keyval::HOME => Key::Home,
        gdk_keyval::END => Key::End,
        gdk_keyval::PAGE_UP => Key::PageUp,
        gdk_keyval::PAGE_DOWN => Key::PageDown,
        gdk_keyval::UP => Key::Up,
        gdk_keyval::DOWN => Key::Down,
        gdk_keyval::LEFT => Key::Left,
        gdk_keyval::RIGHT => Key::Right,
        value @ gdk_keyval::F1..=gdk_keyval::F35 => Key::F((value - gdk_keyval::F1 + 1) as u8),
        value if value & 0xff00_0000 == gdk_keyval::UNICODE_PREFIX => {
            Key::Char(char::from_u32(value & 0x00ff_ffff)?)
        }
        value => Key::Char(char::from_u32(value)?),
    };
    Some(KeyEvent::new(key, mods))
}

/// Canonical representation of a sequence. Keys are separated by spaces;
/// `<Space>` itself contains no space, so that is unambiguous.
pub fn format_chord(keys: &[KeyEvent]) -> String {
    keys.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_lowercase_char_normalizes_to_uppercase() {
        // Case: user/bindings write "<S-d>"; their artificial shift.
        let ev = KeyEvent::new(Key::Char('d'), Modifiers::SHIFT);
        assert_eq!(ev.key, Key::Char('D'));
        assert!(!ev.mods.contains(Modifiers::SHIFT));
    }

    #[test]
    fn shift_uppercase_char_normalizes_to_uppercase() {
        // GDK case: Shift+D delivers keyval 0x44 ('D') plus the SHIFT modifier.
        let ev = from_keyval(0x44, Modifiers::SHIFT).unwrap();
        assert_eq!(ev.key, Key::Char('D'));
        assert!(!ev.mods.contains(Modifiers::SHIFT));
        assert_eq!(ev.to_string(), "D");
    }

    #[test]
    fn lowercase_char_without_shift_stays_lowercase() {
        let ev = from_keyval(0x64, Modifiers::empty()).unwrap();
        assert_eq!(ev.key, Key::Char('d'));
        assert!(ev.mods.is_empty());
    }

    #[test]
    fn ctrl_shift_lowercase_normalizing_keeps_ctrl() {
        let ev = KeyEvent::new(Key::Char('a'), Modifiers::CONTROL | Modifiers::SHIFT);
        assert_eq!(ev.key, Key::Char('A'));
        assert_eq!(ev.mods, Modifiers::CONTROL);
        assert_eq!(ev.to_string(), "<C-A>");
    }

    #[test]
    fn shift_on_digit_keeps_modifier() {
        // Shift+1: the physical key is the digit — layout-dependent, if
        // we produced '!' here ('!' can lie elsewhere depending on the layout
        // and would then arrive as its own keyval already with shift). Therefore
        // the key stays Shift+1, like yazi.
        let ev = KeyEvent::new(Key::Char('1'), Modifiers::SHIFT);
        assert_eq!(ev.key, Key::Char('1'));
        assert!(ev.mods.contains(Modifiers::SHIFT));
    }

    #[test]
    fn shift_on_punctuation_clears_modifier() {
        // DE keyboard: '/' is on Shift+7. GDK delivers keyval '/' plus
        // the SHIFT modifier; but yazi only knows the binding '/'. -> The
        // modifier is considered "consumed" and removed.
        let ev = KeyEvent::new(Key::Char('/'), Modifiers::SHIFT);
        assert_eq!(ev.key, Key::Char('/'));
        assert!(ev.mods.is_empty());
        assert_eq!(ev.to_string(), "/");

        // The same applies to '?', '!', '@', '$', '(' etc. — the layout produces
        // them via shift; in the keymap they are plain characters.
        let ev = from_keyval(0x2f, Modifiers::SHIFT).unwrap(); // GDK_KEY_slash
        assert_eq!(ev.key, Key::Char('/'));
        assert!(ev.mods.is_empty());
    }

    #[test]
    fn ctrl_shift_char_keeps_ctrl_but_clears_shift() {
        // <C-/> is not lost: shift is consumed, ctrl remains.
        let ev = KeyEvent::new(Key::Char('/'), Modifiers::CONTROL | Modifiers::SHIFT);
        assert_eq!(ev.key, Key::Char('/'));
        assert_eq!(ev.mods, Modifiers::CONTROL);
    }

    #[test]
    fn shift_tab_keeps_modifier() {
        // <S-Tab> is an intentionally configurable binding; Tab is not a
        // char, so it is not affected by the shift resolution.
        let ev = KeyEvent::new(Key::Tab, Modifiers::SHIFT);
        assert_eq!(ev.key, Key::Tab);
        assert!(ev.mods.contains(Modifiers::SHIFT));
    }

    #[test]
    fn modifier_keyvals_are_not_keys() {
        // X11 sends a lone modifier press as a key press with the
        // modifier's own keyval; none of them may become a key.
        for keyval in [
            gdk_keyval::SHIFT_L,
            gdk_keyval::SHIFT_R,
            gdk_keyval::CONTROL_L,
            gdk_keyval::CONTROL_R,
            gdk_keyval::ALT_L,
            gdk_keyval::ALT_R,
            gdk_keyval::META_L,
            gdk_keyval::META_R,
            gdk_keyval::SUPER_L,
            gdk_keyval::SUPER_R,
            gdk_keyval::HYPER_L,
            gdk_keyval::HYPER_R,
            gdk_keyval::CAPS_LOCK,
            gdk_keyval::SHIFT_LOCK,
            gdk_keyval::NUM_LOCK,
            gdk_keyval::SCROLL_LOCK,
            gdk_keyval::MODE_SWITCH,
            gdk_keyval::ISO_LEVEL3_SHIFT,
            gdk_keyval::ISO_LEVEL5_SHIFT,
        ] {
            assert!(is_modifier_keyval(keyval), "{keyval:#x}");
            assert_eq!(from_keyval(keyval, Modifiers::empty()), None, "{keyval:#x}");
        }
        // The keys around the modifier range are unaffected.
        assert!(!is_modifier_keyval(gdk_keyval::F1));
        assert!(!is_modifier_keyval(gdk_keyval::ISO_LEFT_TAB));
        assert_eq!(
            from_keyval(gdk_keyval::F1, Modifiers::empty()).unwrap().key,
            Key::F(1)
        );
        // The F range ends at F35 (0xffe0) in real GDK; the modifier
        // keyvals from 0xffe1 on must never be mapped to F keys.
        assert_eq!(
            from_keyval(gdk_keyval::F28, Modifiers::empty())
                .unwrap()
                .key,
            Key::F(28)
        );
        assert_eq!(
            from_keyval(gdk_keyval::F35, Modifiers::empty())
                .unwrap()
                .key,
            Key::F(35)
        );
        assert!(from_keyval(0x6d, Modifiers::empty()).is_some());
    }
}
