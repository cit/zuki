//! Tastennotation nach Yazi: `a`, `<C-a>`, `<S-Tab>`, `<C-[>`, Sequenzen.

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
    /// Name innerhalb von `<...>`, z. B. `Space`, `Tab`, `lt`.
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

    /// Kanonisiert `<S-a>` zu `A` bzw. `<C-S-a>` zu `<C-A>`.
    ///
    /// GDK liefert bei Shift+D bereits den Keyval `0x44` (= 'D') zusammen
    /// mit gesetztem `SHIFT`-Modifier. Wir werten deshalb den **Shift-Zustand
    /// selbst**: Das Zeichen wird auf den Buchstaben der physischen Taste
    /// zurückgesetzt (lowercase) und die Taste anschließend groß kanonisiert.
    ///
    /// Dasselbe gilt für Sonderzeichen, die das Layout per Shift erzeugt:
    /// Auf DE ist `/` = Shift+7, `?` = Shift+ß, `!` = Shift+1, … Der Keyval
    /// ist dann schon das verschobene Zeichen, also wird der verbrauchte
    /// Shift-Modifier entfernt — Terminals (und damit Yazis Keymap-Notation)
    /// kennen diese Modifier-Variante nicht.
    ///
    /// Unicode-Kleinbuchstaben bleiben unangetastet, weil `to_uppercase`
    /// mehrere Zeichen erzeugen kann (z. B. `ß` → `SS`).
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
            // Layout hat den Shift bereits in den Keyval eingerechnet
            // (`/`, `@`, `?`, `Ä`, …) — Modifier nur noch entfernen.
            // Ziffern bleiben außen vor: Bei `Shift+1` wissen wir nicht, ob
            // das Layout das Zeichen ('!') oder die Ziffer liefert; yazi
            // bindet Ziffern mit Shift explizit als <S-1>.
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

/// Parst eine einzelne Taste, nicht eine Sequenz.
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

    // Modifikatoren stehen als `C-`, `A-`, `S-`, `D-` am Anfang. `<C-->`
    // ist Ctrl+Minus, daher wird nach dem Präfix weiter geparst.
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

    // Namen sind case-insensitiv; Einzelzeichen wurden oben bereits behandelt.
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

/// GDK-Keyval-Konstanten, die für Yazi-Bindings relevant sind.
///
/// Keyvals für Sondertasten liegen im Bereich `0xff00..=0xffff`; Unicode-
/// Zeichen übernehmen ihren Codepoint, oberhalb von `0xff` mit Präfix
/// `0x01000000`. Damit lässt sich die Abbildung ohne Link gegen GTK testen.
pub mod gdk_keyval {
    pub const BACKSPACE: u32 = 0xff08;
    pub const TAB: u32 = 0xff09;
    pub const RETURN: u32 = 0xff0d;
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
    pub const DELETE: u32 = 0xffff;
    pub const ISO_LEFT_TAB: u32 = 0xfe20;
    pub const F1: u32 = 0xffbe;
    pub const UNICODE_PREFIX: u32 = 0x0100_0000;
}

/// Wandelt eine Taste in einen GDK-Keyval um.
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

/// Wandelt einen GDK-Keyval plus Modifier in eine kanonische Yazi-Taste um.
///
/// Behandelt die X11-/Wayland-Eigenheit, dass Shift+Tab als
/// `ISO_Left_Tab` ankommt. Nicht abbildbare Keyvals ergeben `None`.
pub fn from_keyval(keyval: u32, mods: Modifiers) -> Option<KeyEvent> {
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
        value @ gdk_keyval::F1..=0xffe7 => Key::F((value - gdk_keyval::F1 + 1) as u8),
        value if value & 0xff00_0000 == gdk_keyval::UNICODE_PREFIX => {
            Key::Char(char::from_u32(value & 0x00ff_ffff)?)
        }
        value => Key::Char(char::from_u32(value)?),
    };
    Some(KeyEvent::new(key, mods))
}

/// Kanonische Darstellung einer Sequenz. Tasten werden durch Leerzeichen
/// getrennt; `<Space>` enthält selbst kein Leerzeichen, daher ist das eindeutig.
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
        // Fall: Nutzer/Bindings schreiben "<S-d>"; ihr künstliches Shift.
        let ev = KeyEvent::new(Key::Char('d'), Modifiers::SHIFT);
        assert_eq!(ev.key, Key::Char('D'));
        assert!(!ev.mods.contains(Modifiers::SHIFT));
    }

    #[test]
    fn shift_uppercase_char_normalizes_to_uppercase() {
        // GDK-Fall: Shift+D liefert keyval 0x44 ('D') plus SHIFT-Modifier.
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
        // Shift+1: physische Taste ist die Ziffer — Layout-abhängig, würden
        // wir hier '!' erzeugen ('!' kann je nach Layout woanders liegen
        // und käme dann als eigener Keyval schon mit Shift). Daher bleibt
        // die Taste Shift+1, wie yazi.
        let ev = KeyEvent::new(Key::Char('1'), Modifiers::SHIFT);
        assert_eq!(ev.key, Key::Char('1'));
        assert!(ev.mods.contains(Modifiers::SHIFT));
    }

    #[test]
    fn shift_on_punctuation_clears_modifier() {
        // DE-Tastatur: '/' liegt auf Shift+7. GDK liefert Keyval '/' plus
        // SHIFT-Modifier; yazi kennt aber nur das Binding '/'. -> Modifier
        // wird als „verbraucht“ angesehen und entfernt.
        let ev = KeyEvent::new(Key::Char('/'), Modifiers::SHIFT);
        assert_eq!(ev.key, Key::Char('/'));
        assert!(ev.mods.is_empty());
        assert_eq!(ev.to_string(), "/");

        // Dasselbe gilt für '?', '!', '@', '$', '(' etc. — Layout erzeugt
        // sie via Shift; in der Keymap stehen sie als reine Zeichen.
        let ev = from_keyval(0x2f, Modifiers::SHIFT).unwrap(); // GDK_KEY_slash
        assert_eq!(ev.key, Key::Char('/'));
        assert!(ev.mods.is_empty());
    }

    #[test]
    fn ctrl_shift_char_keeps_ctrl_but_clears_shift() {
        // <C-/> geht nicht verloren: Shift wird konsumiert, Ctrl bleibt.
        let ev = KeyEvent::new(Key::Char('/'), Modifiers::CONTROL | Modifiers::SHIFT);
        assert_eq!(ev.key, Key::Char('/'));
        assert_eq!(ev.mods, Modifiers::CONTROL);
    }

    #[test]
    fn shift_tab_keeps_modifier() {
        // <S-Tab> ist ein bewusst konfigurierbares Binding; Tab ist kein
        // Char, darum von der Shift-Auflösung nicht betroffen.
        let ev = KeyEvent::new(Key::Tab, Modifiers::SHIFT);
        assert_eq!(ev.key, Key::Tab);
        assert!(ev.mods.contains(Modifiers::SHIFT));
    }
}
