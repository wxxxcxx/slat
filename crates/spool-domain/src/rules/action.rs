use super::facts::RuleFacts;
use super::matcher::{RuleMatch, RuleMatchOutcome};
use crate::SpaceId;
use std::num::NonZeroUsize;

/// Where a `space` action sends a window.
///
/// `Id` is a macOS Space identifier and is stable across Space reordering.
/// `Index` is the display's own Nth Space (1-based), resolved against the
/// window's Owner Display — the same derivation the multi-display work owns
/// (ADR-0035, multi-display ticket 01), never a rule-local window→display
/// rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleSpaceTarget {
    Id(SpaceId),
    /// The Owner Display's Nth Space, 1-based.
    Index(usize),
}

impl RuleSpaceTarget {
    pub fn summary(self) -> String {
        match self {
            Self::Id(space) => format!("id={}", space.0),
            Self::Index(index) => format!("index={index}"),
        }
    }
}

/// The v1 actions. An action applies atomically; there is no field merge with
/// any other rule.
///
/// The move variants keep the illegal combinations out of the type: `floating`
/// can only accompany a `space` target without a slot, and `slot` always
/// carries a `space` target or stands alone. A 1-based ordinal is a
/// [`NonZeroUsize`], so slot 0 is unrepresentable rather than something a
/// downstream clamp has to hide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleAction {
    /// Force the window into the Floating Layer.
    Floating,
    /// Stop managing the window entirely.
    Ignore,
    /// Move the window to another Space, optionally keeping it floating. The
    /// window is first classified into its current Space, then migrated, so a
    /// successful action leaves no half container behind (spec §动作的应用路径).
    Space {
        target: RuleSpaceTarget,
        follow: bool,
        /// `floating: true` combined with `space`: keep the window in the
        /// Floating Layer while migrating it.
        floating: bool,
    },
    /// Move the window to another Space and insert it at a 1-based slot in
    /// that Space's Window Chain.
    SpaceAtSlot {
        target: RuleSpaceTarget,
        slot: NonZeroUsize,
        follow: bool,
    },
    /// Insert the window at a 1-based slot in its current Space's chain.
    Slot { index: NonZeroUsize },
}

impl RuleAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Floating => "floating",
            Self::Ignore => "ignore",
            Self::Space { .. } => "space",
            Self::SpaceAtSlot { .. } => "space+slot",
            Self::Slot { .. } => "slot",
        }
    }

    /// The 1-based chain slot this action asks for, if any.
    pub const fn slot(self) -> Option<NonZeroUsize> {
        match self {
            Self::SpaceAtSlot { slot, .. } => Some(slot),
            Self::Slot { index } => Some(index),
            Self::Floating | Self::Ignore | Self::Space { .. } => None,
        }
    }

    /// The Space target, if the action moves the window.
    pub const fn space_target(self) -> Option<RuleSpaceTarget> {
        match self {
            Self::Space { target, .. } | Self::SpaceAtSlot { target, .. } => Some(target),
            Self::Floating | Self::Ignore | Self::Slot { .. } => None,
        }
    }

    /// A canonical rendering for `spool rules list` and diagnostics.
    pub fn summary(self) -> String {
        match self {
            Self::Floating => "floating".into(),
            Self::Ignore => "ignore".into(),
            Self::Space {
                target,
                follow,
                floating,
            } => {
                let mut summary = format!("space {}", target.summary());
                if follow {
                    summary.push_str(" follow=true");
                }
                if floating {
                    summary.push_str(" floating=true");
                }
                summary
            }
            Self::SpaceAtSlot {
                target,
                slot,
                follow,
            } => {
                let mut summary = format!("space {} slot={}", target.summary(), slot.get());
                if follow {
                    summary.push_str(" follow=true");
                }
                summary
            }
            Self::Slot { index } => format!("slot={}", index.get()),
        }
    }

    /// Whether the action needs the classification pass to run first.
    ///
    /// `floating`/`ignore` are class overrides the classifier reads; the move
    /// actions act on the container identity classification establishes.
    pub const fn is_move(self) -> bool {
        matches!(
            self,
            Self::Space { .. } | Self::SpaceAtSlot { .. } | Self::Slot { .. }
        )
    }
}

/// One `match` + `action` declaration. `name` is optional and only feeds
/// diagnostics and `spool rules list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowRule {
    pub name: Option<String>,
    pub matches: RuleMatch,
    pub action: RuleAction,
}

impl WindowRule {
    pub fn summary(&self) -> String {
        format!("{} -> {}", self.matches.summary(), self.action.summary())
    }
}

/// The ordered rule list plus its global switches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleSet {
    /// Global kill switch. `false` means no rule is evaluated or applied.
    pub enabled: bool,
    /// Whether the daemon evaluates rules for windows that already exist.
    pub adopt_existing: bool,
    /// Ordered rules; the first match wins and the action applies atomically.
    pub rules: Vec<WindowRule>,
}

impl RuleSet {
    /// An empty, enabled rule set that leaves today's behavior untouched.
    pub fn empty() -> Self {
        Self {
            enabled: true,
            adopt_existing: false,
            rules: Vec::new(),
        }
    }

    /// Evaluate the rules in order. The first matching rule wins; a rule that
    /// needs an unreadable fact yields [`RuleEvaluation::Unresolved`] because
    /// it precedes every later rule and could have matched.
    pub fn evaluate(&self, facts: &RuleFacts) -> RuleEvaluation {
        for (index, rule) in self.rules.iter().enumerate() {
            match rule.matches.evaluate(facts) {
                RuleMatchOutcome::Matched => {
                    return RuleEvaluation::Matched {
                        index: index + 1,
                        name: rule.name.clone(),
                        action: rule.action,
                    };
                }
                RuleMatchOutcome::Unresolved => return RuleEvaluation::Unresolved,
                RuleMatchOutcome::NotMatched => {}
            }
        }
        RuleEvaluation::NoMatch
    }
}

impl Default for RuleSet {
    fn default() -> Self {
        Self::empty()
    }
}

/// Pure evaluation output, before any action is applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleEvaluation {
    Matched {
        /// 1-based position in the ordered list, matching `spool rules list`.
        index: usize,
        name: Option<String>,
        action: RuleAction,
    },
    NoMatch,
    /// A fact a rule needs could not be read. No decision may be recorded.
    Unresolved,
}
