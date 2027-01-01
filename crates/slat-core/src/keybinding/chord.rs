use std::collections::HashMap;
use std::fmt;
use std::sync::LazyLock;

pub use crate::key_modifiers::KeyModifiers;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub modifiers: KeyModifiers,
    pub key_code: u16,
    pub key_name: &'static str,
}

impl KeyChord {
    pub fn parse(value: &str) -> Result<Self, KeyChordError> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(KeyChordError::EmptyChord);
        }

        let tokens: Vec<&str> = trimmed
            .split('+')
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .collect();
        let Some((key_token, modifier_tokens)) = tokens.split_last() else {
            return Err(KeyChordError::EmptyChord);
        };

        let mut modifiers = KeyModifiers::empty();
        for token in modifier_tokens {
            let modifier = modifier_for(&token.to_ascii_lowercase())
                .ok_or_else(|| KeyChordError::UnknownModifier((*token).to_owned()))?;
            if modifiers.contains(modifier) {
                return Err(KeyChordError::DuplicateModifier((*token).to_owned()));
            }
            modifiers.insert(modifier);
        }

        let lowered_key = key_token.to_ascii_lowercase();
        if modifier_for(&lowered_key).is_some() {
            return Err(KeyChordError::NoKey);
        }
        let (key_name, key_code) = key_for(&lowered_key)
            .ok_or_else(|| KeyChordError::UnknownKey((*key_token).to_owned()))?;
        Ok(Self {
            modifiers,
            key_code,
            key_name,
        })
    }
}

impl fmt::Display for KeyChord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let modifiers = self.modifiers.to_string();
        if modifiers.is_empty() {
            formatter.write_str(self.key_name)
        } else {
            write!(formatter, "{modifiers}+{}", self.key_name)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyChordError {
    EmptyChord,
    UnknownModifier(String),
    UnknownKey(String),
    NoKey,
    DuplicateModifier(String),
}

impl fmt::Display for KeyChordError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyChord => formatter.write_str("empty key chord"),
            Self::UnknownModifier(token) => write!(
                formatter,
                "unknown modifier '{token}' (expected cmd, alt, ctrl, or shift)"
            ),
            Self::UnknownKey(token) => write!(formatter, "unknown key '{token}'"),
            Self::NoKey => formatter.write_str("key chord has modifiers but no key"),
            Self::DuplicateModifier(token) => write!(formatter, "duplicate modifier '{token}'"),
        }
    }
}

impl std::error::Error for KeyChordError {}

fn modifier_for(name: &str) -> Option<KeyModifiers> {
    match name {
        "cmd" | "command" => Some(KeyModifiers::COMMAND),
        "alt" | "opt" | "option" => Some(KeyModifiers::OPTION),
        "ctrl" | "control" => Some(KeyModifiers::CONTROL),
        "shift" => Some(KeyModifiers::SHIFT),
        _ => None,
    }
}

fn key_for(name: &str) -> Option<(&'static str, u16)> {
    static KEY_TABLE: LazyLock<HashMap<&'static str, (&'static str, u16)>> = LazyLock::new(|| {
        let mut table = HashMap::new();
        for (name, code) in [
            ("a", 0),
            ("s", 1),
            ("d", 2),
            ("f", 3),
            ("h", 4),
            ("g", 5),
            ("z", 6),
            ("x", 7),
            ("c", 8),
            ("v", 9),
            ("b", 11),
            ("q", 12),
            ("w", 13),
            ("e", 14),
            ("r", 15),
            ("y", 16),
            ("t", 17),
            ("1", 18),
            ("2", 19),
            ("3", 20),
            ("4", 21),
            ("6", 22),
            ("5", 23),
            ("equal", 24),
            ("9", 25),
            ("7", 26),
            ("minus", 27),
            ("8", 28),
            ("0", 29),
            ("rightbracket", 30),
            ("o", 31),
            ("u", 32),
            ("leftbracket", 33),
            ("i", 34),
            ("p", 35),
            ("return", 36),
            ("l", 37),
            ("j", 38),
            ("quote", 39),
            ("k", 40),
            ("semicolon", 41),
            ("backslash", 42),
            ("comma", 43),
            ("slash", 44),
            ("n", 45),
            ("m", 46),
            ("period", 47),
            ("tab", 48),
            ("space", 49),
            ("grave", 50),
            ("escape", 53),
            ("left", 123),
            ("right", 124),
            ("down", 125),
            ("up", 126),
            ("home", 115),
            ("end", 119),
            ("backspace", 51),
        ] {
            table.insert(name, (name, code));
        }
        table
    });

    KEY_TABLE.get(name).copied().or(match name {
        "esc" => Some(("escape", 53)),
        "enter" => Some(("return", 36)),
        "[" => Some(("leftbracket", 33)),
        "]" => Some(("rightbracket", 30)),
        "=" => Some(("equal", 24)),
        "-" => Some(("minus", 27)),
        _ => None,
    })
}
