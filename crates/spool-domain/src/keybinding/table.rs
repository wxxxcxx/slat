use super::action::HotkeyAction;
use super::chord::{KeyChord, KeyModifiers};
use super::command::HotkeyCommand;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBinding {
    pub chord: KeyChord,
    pub command: HotkeyCommand,
}

/// An immutable, exact-match table assembled from configured key bindings.
///
/// Configuration order is preserved. A repeated chord keeps its first
/// binding, matching the programmatic-list contract; the config parser still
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
            .map(|binding| binding.command.action())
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
            .map(|binding| format!("{} ({})", binding.chord, binding.command.summary()))
            .collect::<Vec<_>>()
            .join(", ")
    }
}
