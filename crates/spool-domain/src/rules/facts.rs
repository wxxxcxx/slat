use super::action::RuleAction;
use crate::{LiveWindow, WindowClass};

/// A fact value where "could not be read" is distinct from a known value.
///
/// ADR-0032: a failed read is unknown, never "no". A rule that needs an
/// unknown fact cannot conclude "no match"; evaluation stops as unresolved so
/// the daemon can retry on a later pass.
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
///
/// Only current (`live_windows`) facts feed this value; retained AX facts are
/// diagnostics-only (ADR-0034). `Unknown` marks a fact the read could not
/// establish, which keeps evaluation unresolved instead of pretending "no".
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
    /// Build facts for one live window. `bundle_id` and `first_window_of_app`
    /// come from the shared per-pid application facts and the session-level
    /// first-observation ledger, not from a second system read.
    pub fn for_live_window(
        live: &LiveWindow,
        bundle_id: FactValue<Option<String>>,
        first_window_of_app: bool,
    ) -> Self {
        let ax_known = live.has_accessibility_facts();
        let known = |value: Option<String>| FactValue::Known(value);
        Self {
            bundle_id,
            app_name: live
                .app_name()
                .map_or(FactValue::Unknown, |name| known(Some(name.to_owned()))),
            title: if ax_known {
                known(live.title.clone())
            } else {
                FactValue::Unknown
            },
            subrole: if ax_known {
                known(live.subrole.clone())
            } else {
                FactValue::Unknown
            },
            first_window_of_app: FactValue::Known(first_window_of_app),
            fullscreen: if ax_known {
                FactValue::Known(live.is_full_screen)
            } else {
                FactValue::Unknown
            },
            minimized: if ax_known {
                FactValue::Known(live.is_minimized)
            } else {
                FactValue::Unknown
            },
        }
    }

    /// The class override a matched action requests, if any.
    ///
    /// A `space` action may additionally ask to keep the window floating; a
    /// pure move leaves the classifier in charge.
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
