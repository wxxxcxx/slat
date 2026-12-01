use super::dump::DumpRule;
use serde::{Deserialize, Serialize};

/// One window's rule explanation, returned by the `rulesExplain` RPC.
///
/// This is the daemon's answer for a window that may not be managed at all, so
/// `exists`, `managed` and `facts` are deliberately independent: a window can
/// exist and be unmanaged, or be managed while its live facts are unreadable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleExplainReport {
    pub window_id: u32,
    /// `None` means the window inventory could not be read; `Some(false)` is a
    /// readable "no window with this id exists".
    pub exists: Option<bool>,
    /// Whether the engine currently holds the window in a Space (tiled or
    /// floating). An ignored window is deliberately not managed.
    pub managed: bool,
    /// The daemon's startup `windowRules.enabled` switch.
    pub rules_enabled: bool,
    /// Whether `spool rules undo` removed this window from rule evaluation for
    /// the rest of the session.
    pub undone: bool,
    /// Where the rule verdict came from: `startup` for a window adopted when
    /// the daemon started, `new` for one that appeared afterwards. `None`
    /// when window rules are off.
    pub source: Option<String>,
    /// The current facts rules would read. `None` when they could not be read
    /// or the window does not exist.
    pub facts: Option<RuleFactsReport>,
    /// `None` means no decision was recorded (never evaluated, unreadable, or
    /// rules disabled). `Some` with no `rule` is an explicit "no rule matched".
    pub decision: Option<RuleDecisionReport>,
    /// Human-readable context that is not implied by the fields above.
    pub notes: Vec<String>,
}

/// A window's current facts, one tri-state value per fact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleFactsReport {
    pub bundle_id: RuleFactReport,
    pub app_name: RuleFactReport,
    pub title: RuleFactReport,
    pub subrole: RuleFactReport,
    pub first_window_of_app: RuleFactReport,
    pub fullscreen: RuleFactReport,
    pub minimized: RuleFactReport,
}

/// One fact value. `known = false` is "could not be read", distinct from a
/// known-absent value (`known = true, value = null`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleFactReport {
    pub known: bool,
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleDecisionReport {
    /// The matched rule; `None` means the rules were evaluated and none
    /// matched (`RuleDecision::NoMatch`).
    pub rule: Option<DumpRule>,
    /// Applied/deferred/failed/pending/overridden for a matched rule.
    pub application: Option<String>,
    /// The readable reason a matched action is deferred or failed.
    pub detail: Option<String>,
}

/// The result of `rulesUndo`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleUndoReport {
    pub window_id: u32,
    /// `moved`, `alreadyVisible`, `notFound`, `unreadable`, `unsupported` or
    /// `failed`.
    pub outcome: String,
    pub target_space: Option<u64>,
    pub from_space: Option<u64>,
    pub cleared_decision: bool,
    pub cleared_class_override: bool,
    /// Why the window could not be moved, or how a partial move will be
    /// corrected. Never contains a window title.
    pub detail: Option<String>,
}
