//! Pure hotkey values and parsing shared by configuration and the event adapter.

use std::collections::HashMap;
use std::fmt;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct KeyModifiers(u8);

impl KeyModifiers {
    pub const COMMAND: Self = Self(1 << 0);
    pub const OPTION: Self = Self(1 << 1);
    pub const CONTROL: Self = Self(1 << 2);
    pub const SHIFT: Self = Self(1 << 3);

    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for KeyModifiers {
    type Output = Self;

    fn bitor(mut self, rhs: Self) -> Self::Output {
        self.insert(rhs);
        self
    }
}

impl fmt::Display for KeyModifiers {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut names = Vec::new();
        if self.contains(Self::CONTROL) {
            names.push("ctrl");
        }
        if self.contains(Self::OPTION) {
            names.push("alt");
        }
        if self.contains(Self::SHIFT) {
            names.push("shift");
        }
        if self.contains(Self::COMMAND) {
            names.push("cmd");
        }
        formatter.write_str(&names.join("+"))
    }
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyAction {
    Reconcile,
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    FocusParent,
    FocusChild,
    ToggleTiling,
    FocusFloating,
    FocusTiling,
    ToggleFloating,
    Quit,
    Swap,
    SwitchSpace,
    MoveContainerToSpace,
    FocusDisplay,
    MoveContainerToDisplay,
}

impl HotkeyAction {
    pub const ALL: [Self; 17] = [
        Self::Reconcile,
        Self::FocusLeft,
        Self::FocusRight,
        Self::FocusUp,
        Self::FocusDown,
        Self::FocusParent,
        Self::FocusChild,
        Self::ToggleTiling,
        Self::FocusFloating,
        Self::FocusTiling,
        Self::ToggleFloating,
        Self::Quit,
        Self::Swap,
        Self::SwitchSpace,
        Self::MoveContainerToSpace,
        Self::FocusDisplay,
        Self::MoveContainerToDisplay,
    ];

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "reconcile" => Some(Self::Reconcile),
            "focusLeft" => Some(Self::FocusLeft),
            "focusRight" => Some(Self::FocusRight),
            "focusUp" => Some(Self::FocusUp),
            "focusDown" => Some(Self::FocusDown),
            "focusParent" => Some(Self::FocusParent),
            "focusChild" => Some(Self::FocusChild),
            "toggleTiling" => Some(Self::ToggleTiling),
            "focusFloating" => Some(Self::FocusFloating),
            "focusTiling" => Some(Self::FocusTiling),
            "toggleFloating" => Some(Self::ToggleFloating),
            "quit" => Some(Self::Quit),
            "swap" => Some(Self::Swap),
            "switchSpace" => Some(Self::SwitchSpace),
            "moveContainerToSpace" => Some(Self::MoveContainerToSpace),
            "focusDisplay" => Some(Self::FocusDisplay),
            "moveContainerToDisplay" => Some(Self::MoveContainerToDisplay),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reconcile => "reconcile",
            Self::FocusLeft => "focusLeft",
            Self::FocusRight => "focusRight",
            Self::FocusUp => "focusUp",
            Self::FocusDown => "focusDown",
            Self::FocusParent => "focusParent",
            Self::FocusChild => "focusChild",
            Self::ToggleTiling => "toggleTiling",
            Self::FocusFloating => "focusFloating",
            Self::FocusTiling => "focusTiling",
            Self::ToggleFloating => "toggleFloating",
            Self::Quit => "quit",
            Self::Swap => "swap",
            Self::SwitchSpace => "switchSpace",
            Self::MoveContainerToSpace => "moveContainerToSpace",
            Self::FocusDisplay => "focusDisplay",
            Self::MoveContainerToDisplay => "moveContainerToDisplay",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyBinding {
    pub chord: KeyChord,
    pub action: HotkeyAction,
    pub direction: Option<String>,
    pub space_id: Option<String>,
    pub display_id: Option<String>,
    pub follow: bool,
}

/// An immutable, exact-match table assembled from configured key bindings.
///
/// Configuration order is preserved. A repeated chord keeps its first
/// binding, matching the programmatic-list contract; the Lua parser still
/// rejects duplicate chords before this table is constructed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBindingTable {
    bindings: Vec<KeyBinding>,
}

impl KeyBindingTable {
    pub fn new(bindings: impl IntoIterator<Item = KeyBinding>) -> Self {
        Self {
            bindings: bindings.into_iter().collect(),
        }
    }

    pub fn bindings(&self) -> &[KeyBinding] {
        &self.bindings
    }

    pub fn command(&self, modifiers: KeyModifiers, key_code: u16) -> Option<KeyBinding> {
        self.bindings
            .iter()
            .find(|binding| {
                binding.chord.modifiers == modifiers && binding.chord.key_code == key_code
            })
            .cloned()
    }

    pub fn action(&self, modifiers: KeyModifiers, key_code: u16) -> Option<HotkeyAction> {
        self.command(modifiers, key_code)
            .map(|binding| binding.action)
    }

    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    pub fn distinct_chord_count(&self) -> usize {
        let mut chords = Vec::new();
        for binding in &self.bindings {
            if !chords.contains(&(binding.chord.modifiers, binding.chord.key_code)) {
                chords.push((binding.chord.modifiers, binding.chord.key_code));
            }
        }
        chords.len()
    }

    pub fn summary(&self) -> String {
        if self.bindings.is_empty() {
            return "(none)".into();
        }
        self.bindings
            .iter()
            .map(|binding| {
                let mut command = binding.action.as_str().to_owned();
                if let Some(direction) = &binding.direction {
                    command.push_str(&format!(" direction={direction}"));
                }
                if let Some(space_id) = &binding.space_id {
                    command.push_str(&format!(" spaceId={space_id}"));
                }
                if let Some(display_id) = &binding.display_id {
                    command.push_str(&format!(" displayId={display_id}"));
                }
                if binding.follow {
                    command.push_str(" follow=true");
                }
                format!("{} ({command})", binding.chord)
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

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
        ] {
            table.insert(name, (name, code));
        }
        table
    });

    KEY_TABLE
        .get(name)
        .copied()
        .or_else(|| (name == "esc").then_some(("escape", 53)))
}

#[cfg(test)]
mod tests {
    use super::{HotkeyAction, KeyBinding, KeyBindingTable, KeyChord, KeyChordError, KeyModifiers};

    #[test]
    fn parses_all_modifier_spellings_and_canonicalizes_order() {
        let chord = KeyChord::parse("cmd+alt+ctrl+shift+h").unwrap();
        assert!(chord.modifiers.contains(KeyModifiers::COMMAND));
        assert!(chord.modifiers.contains(KeyModifiers::OPTION));
        assert!(chord.modifiers.contains(KeyModifiers::CONTROL));
        assert!(chord.modifiers.contains(KeyModifiers::SHIFT));
        assert_eq!(chord.key_code, 4);
        assert_eq!(chord.to_string(), "ctrl+alt+shift+cmd+h");
        assert_eq!(
            KeyChord::parse("command+h").unwrap().modifiers,
            KeyModifiers::COMMAND
        );
        assert_eq!(
            KeyChord::parse("opt+h").unwrap().modifiers,
            KeyModifiers::OPTION
        );
        assert_eq!(
            KeyChord::parse("control+h").unwrap().modifiers,
            KeyModifiers::CONTROL
        );
    }

    #[test]
    fn parses_every_documented_key_name() {
        let names = [
            "a",
            "z",
            "0",
            "9",
            "left",
            "right",
            "up",
            "down",
            "space",
            "tab",
            "return",
            "escape",
            "minus",
            "equal",
            "comma",
            "period",
            "slash",
            "semicolon",
            "quote",
            "backslash",
            "grave",
            "leftbracket",
            "rightbracket",
        ];
        for name in names {
            assert_eq!(KeyChord::parse(name).unwrap().key_name, name);
        }
        assert_eq!(KeyChord::parse("esc").unwrap().key_name, "escape");
    }

    #[test]
    fn all_letters_digits_arrows_and_punctuation_have_distinct_physical_codes() {
        let letters = "abcdefghijklmnopqrstuvwxyz"
            .chars()
            .map(|letter| letter.to_string())
            .collect::<Vec<_>>();
        let mut letter_codes = letters
            .iter()
            .map(|letter| KeyChord::parse(letter).unwrap().key_code)
            .collect::<Vec<_>>();
        letter_codes.sort_unstable();
        letter_codes.dedup();
        assert_eq!(letter_codes.len(), 26);

        let digits = "0123456789"
            .chars()
            .map(|digit| digit.to_string())
            .collect::<Vec<_>>();
        let mut digit_codes = digits
            .iter()
            .map(|digit| KeyChord::parse(digit).unwrap().key_code)
            .collect::<Vec<_>>();
        digit_codes.sort_unstable();
        digit_codes.dedup();
        assert_eq!(digit_codes.len(), 10);

        assert_eq!(KeyChord::parse("h").unwrap().key_code, 4);
        assert_eq!(KeyChord::parse("space").unwrap().key_code, 49);
        assert_eq!(KeyChord::parse("left").unwrap().key_code, 123);
        assert_eq!(KeyChord::parse("right").unwrap().key_code, 124);
        assert_eq!(KeyChord::parse("down").unwrap().key_code, 125);
        assert_eq!(KeyChord::parse("up").unwrap().key_code, 126);
        assert_eq!(KeyChord::parse("minus").unwrap().key_code, 27);
        assert_eq!(KeyChord::parse("rightbracket").unwrap().key_code, 30);
        assert_eq!(KeyChord::parse("grave").unwrap().key_code, 50);
    }

    #[test]
    fn parsing_is_case_insensitive_and_tolerates_redundant_separators() {
        let canonical = KeyChord::parse("cmd+alt+h").unwrap();
        assert_eq!(KeyChord::parse("CMD+ALT+H").unwrap(), canonical);
        assert_eq!(KeyChord::parse("alt+command+h").unwrap(), canonical);
        assert_eq!(
            KeyChord::parse("cmd++h+").unwrap(),
            KeyChord::parse("cmd+h").unwrap()
        );
        assert_eq!(KeyChord::parse(" cmd + alt + h ").unwrap(), canonical);
        assert_eq!(KeyChord::parse(&canonical.to_string()).unwrap(), canonical);
    }

    #[test]
    fn rejects_bad_chords_with_offending_tokens() {
        assert_eq!(KeyChord::parse(""), Err(KeyChordError::EmptyChord));
        assert_eq!(KeyChord::parse("cmd+alt"), Err(KeyChordError::NoKey));
        assert!(matches!(
            KeyChord::parse("hyper+h"),
            Err(KeyChordError::UnknownModifier(token)) if token == "hyper"
        ));
        assert!(matches!(
            KeyChord::parse("cmd+nosuchkey"),
            Err(KeyChordError::UnknownKey(token)) if token == "nosuchkey"
        ));
        assert!(matches!(
            KeyChord::parse("cmd+command+h"),
            Err(KeyChordError::DuplicateModifier(token)) if token == "command"
        ));
    }

    #[test]
    fn every_action_round_trips() {
        for action in HotkeyAction::ALL {
            assert_eq!(HotkeyAction::parse(action.as_str()), Some(action));
        }
    }

    #[test]
    fn event_matching_requires_the_exact_modifiers_and_key_code() {
        let chord = KeyChord::parse("cmd+alt+h").unwrap();
        let table = KeyBindingTable::new([KeyBinding {
            chord,
            action: HotkeyAction::FocusLeft,
            direction: None,
            space_id: None,
            display_id: None,
            follow: false,
        }]);

        assert_eq!(
            table.action(KeyModifiers::COMMAND | KeyModifiers::OPTION, chord.key_code),
            Some(HotkeyAction::FocusLeft)
        );
        assert_eq!(
            table.action(
                KeyModifiers::COMMAND | KeyModifiers::OPTION | KeyModifiers::SHIFT,
                chord.key_code
            ),
            None
        );
        assert_eq!(table.action(KeyModifiers::COMMAND, chord.key_code), None);
        assert_eq!(
            table.action(
                KeyModifiers::COMMAND | KeyModifiers::OPTION,
                chord.key_code + 1
            ),
            None
        );
    }

    #[test]
    fn programmatic_duplicate_chords_keep_the_first_binding() {
        let chord = KeyChord::parse("cmd+alt+h").unwrap();
        let table = KeyBindingTable::new([
            KeyBinding {
                chord,
                action: HotkeyAction::FocusLeft,
                direction: None,
                space_id: None,
                display_id: None,
                follow: false,
            },
            KeyBinding {
                chord,
                action: HotkeyAction::FocusRight,
                direction: None,
                space_id: None,
                display_id: None,
                follow: false,
            },
        ]);

        assert_eq!(table.bindings().len(), 2);
        assert_eq!(table.distinct_chord_count(), 1);
        assert_eq!(
            table.action(KeyModifiers::COMMAND | KeyModifiers::OPTION, chord.key_code),
            Some(HotkeyAction::FocusLeft)
        );
    }

    #[test]
    fn empty_binding_tables_match_nothing_and_summarize_explicitly() {
        let table = KeyBindingTable::new([]);
        assert!(table.is_empty());
        assert_eq!(table.action(KeyModifiers::empty(), 0), None);
        assert_eq!(table.summary(), "(none)");
    }
}
