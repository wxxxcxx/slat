use super::action::RuleAction;
use crate::{WindowClass, WindowFacts};

/// A fact value where "could not be read" is distinct from a known value.
///
/// ADR-0032: a failed read is unknown, never "no". A rule that needs an
/// unknown fact cannot conclude "no match"; evaluation stops as unresolved so
/// the caller can retry on a later pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FactValue<T> {
    #[default]
    Unknown,
    Known(T),
}

impl<T> FactValue<T> {
    pub const fn known(value: T) -> Self {
        Self::Known(value)
    }

    pub const fn unknown() -> Self {
        Self::Unknown
    }

    pub const fn is_known(&self) -> bool {
        matches!(self, Self::Known(_))
    }

    pub fn known_value(&self) -> Option<&T> {
        match self {
            Self::Known(value) => Some(value),
            Self::Unknown => None,
        }
    }
}

/// Current window facts a rule may read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleFacts {
    pub bundle_id: FactValue<Option<String>>,
    pub app_name: FactValue<Option<String>>,
    pub title: FactValue<Option<String>>,
    pub subrole: FactValue<Option<String>>,
    pub first_window_of_app: FactValue<bool>,
    pub fullscreen: FactValue<bool>,
    pub minimized: FactValue<bool>,
}

impl RuleFacts {
    /// Build self-consistent rule facts from platform-guaranteed [`WindowFacts`]
    /// and the session's first-window-of-app marker.
    pub fn from_window_facts(facts: &WindowFacts, first_window_of_app: bool) -> Self {
        Self {
            bundle_id: FactValue::Known(facts.bundle_id.clone()),
            app_name: FactValue::Known(facts.app_name.clone()),
            title: FactValue::Known(facts.title.clone()),
            subrole: FactValue::Known(facts.subrole.clone()),
            first_window_of_app: FactValue::Known(first_window_of_app),
            fullscreen: FactValue::Known(facts.is_full_screen),
            minimized: FactValue::Known(facts.is_minimized),
        }
    }

    /// The class override a matched action requests, if any.
    pub fn action_override(action: RuleAction) -> Option<WindowClass> {
        match action {
            RuleAction::Floating => Some(WindowClass::Floating),
            RuleAction::Ignore => Some(WindowClass::Ignored),
            RuleAction::Space { floating: true, .. } => Some(WindowClass::Floating),
            RuleAction::Space {
                floating: false, ..
            }
            | RuleAction::SpaceAtSlot { .. }
            | RuleAction::Slot { .. } => None,
        }
    }
}
