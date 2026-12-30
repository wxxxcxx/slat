//! Platform-neutral modifier flags carried by pointer and hotkey observations.

use std::fmt;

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
