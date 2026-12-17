use super::action::{RuleAction, RuleEvaluation};
use crate::LogicalWindowId;
use std::collections::{BTreeMap, BTreeSet};

/// The durable part of a decision: which rule matched and what it asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleRef {
    pub index: usize,
    pub name: Option<String>,
    pub action: RuleAction,
}

impl RuleRef {
    pub fn from_evaluation(evaluation: &RuleEvaluation) -> Option<Self> {
        match evaluation {
            RuleEvaluation::Matched {
                index,
                name,
                action,
            } => Some(Self {
                index: *index,
                name: name.clone(),
                action: *action,
            }),
            _ => None,
        }
    }
}

/// How far a matched rule's action has progressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleApplication {
    /// Matched, action not applied yet (same pass or later tick).
    Pending,
    Applied,
    /// Waiting for the window to become writable (Q16: fullscreen/minimized).
    Deferred,
    /// Terminal: the action could not be applied this session.
    Failed,
    /// Terminal: the user overrode the rule; it is not replayed.
    UserOverridden,
}

impl RuleApplication {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Applied => "applied",
            Self::Deferred => "deferred",
            Self::Failed => "failed",
            Self::UserOverridden => "overridden",
        }
    }
}

/// One window's session-level rule decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleDecision {
    /// Rules were evaluated and none matched; the classifier owns the window.
    NoMatch,
    /// The window already existed when the daemon started and
    /// `adoptExisting = false`, so no rule was evaluated for it. Unlike
    /// [`Self::NoMatch`] this is not a rule verdict.
    NotAdopted,
    /// The user returned the window with `spool rules undo`. Terminal for the
    /// session: a still-matching rule must not move it back (ADR-0032).
    Undone,
    Matched {
        rule: RuleRef,
        application: RuleApplication,
        /// Why an action is deferred or failed.
        detail: Option<String>,
    },
}

impl RuleDecision {
    pub fn matched_rule(&self) -> Option<&RuleRef> {
        match self {
            Self::NoMatch | Self::NotAdopted | Self::Undone => None,
            Self::Matched { rule, .. } => Some(rule),
        }
    }

    pub fn application(&self) -> Option<RuleApplication> {
        match self {
            Self::NoMatch | Self::NotAdopted | Self::Undone => None,
            Self::Matched { application, .. } => Some(*application),
        }
    }

    pub fn is_terminal(&self) -> bool {
        match self {
            Self::NoMatch | Self::NotAdopted | Self::Undone => true,
            Self::Matched { application, .. } => matches!(
                application,
                RuleApplication::Applied
                    | RuleApplication::Failed
                    | RuleApplication::UserOverridden
            ),
        }
    }

    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::NoMatch | Self::NotAdopted | Self::Undone => None,
            Self::Matched { detail, .. } => detail.as_deref(),
        }
    }
}

/// Session-level decision ledger: one decision per window, dropped when the
/// window disappears and never persisted across daemon restarts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleDecisionLedger {
    decisions: BTreeMap<LogicalWindowId, RuleDecision>,
}

impl RuleDecisionLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, window_id: LogicalWindowId) -> Option<&RuleDecision> {
        self.decisions.get(&window_id)
    }

    pub fn insert(&mut self, window_id: LogicalWindowId, decision: RuleDecision) {
        self.decisions.insert(window_id, decision);
    }

    pub fn remove(&mut self, window_id: LogicalWindowId) -> Option<RuleDecision> {
        self.decisions.remove(&window_id)
    }

    pub fn contains(&self, window_id: LogicalWindowId) -> bool {
        self.decisions.contains_key(&window_id)
    }

    pub fn len(&self) -> usize {
        self.decisions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.decisions.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&LogicalWindowId, &RuleDecision)> {
        self.decisions.iter()
    }

    /// Drop decisions for windows that no longer exist. Only call this with an
    /// inventory that was actually read: a failed inventory is not evidence
    /// that every window vanished (ADR-0032).
    pub fn retain_open(&mut self, open: &BTreeSet<LogicalWindowId>) {
        self.decisions
            .retain(|window_id, _| open.contains(window_id));
    }

    /// Promote a matched decision to applied.
    pub fn mark_applied(&mut self, window_id: LogicalWindowId) {
        if let Some(RuleDecision::Matched {
            application,
            detail,
            ..
        }) = self.decisions.get_mut(&window_id)
        {
            *application = RuleApplication::Applied;
            *detail = None;
        }
    }

    /// Record that a move action was dispatched and awaits membership readback.
    pub fn mark_pending(&mut self, window_id: LogicalWindowId, detail: Option<String>) {
        if let Some(RuleDecision::Matched {
            application,
            detail: current,
            ..
        }) = self.decisions.get_mut(&window_id)
        {
            *application = RuleApplication::Pending;
            *current = detail;
        }
    }

    /// Terminal: bound retries ran out or the action cannot be applied. The
    /// window stays wherever it is; the detail is the readable diagnostic.
    pub fn mark_failed(&mut self, window_id: LogicalWindowId, detail: impl Into<String>) {
        if let Some(RuleDecision::Matched {
            application,
            detail: current,
            ..
        }) = self.decisions.get_mut(&window_id)
        {
            *application = RuleApplication::Failed;
            *current = Some(detail.into());
        }
    }

    /// Terminal: the user acted on the window; never replay the rule.
    pub fn mark_user_overridden(&mut self, window_id: LogicalWindowId) {
        if let Some(RuleDecision::Matched {
            application,
            detail,
            ..
        }) = self.decisions.get_mut(&window_id)
        {
            *application = RuleApplication::UserOverridden;
            *detail = None;
        }
    }
}
