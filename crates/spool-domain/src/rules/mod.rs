//! Window rules: ordered, first-match-wins predicates over current window facts.
//!
//! Rules are intent, not fact (ADR-0032). A rule decides once per window per
//! session; the daemon records the decision and never replays it. This module
//! is pure: matching reads a [`RuleFacts`] value and never touches the system.

mod action;
mod facts;
mod ledger;
mod matcher;
#[cfg(test)]
mod tests;

pub use action::{RuleAction, RuleEvaluation, RuleSet, RuleSpaceTarget, WindowRule};
pub use facts::{FactValue, RuleFacts};
pub use ledger::{RuleApplication, RuleDecision, RuleDecisionLedger, RuleRef};
pub use matcher::{MAX_TITLE_REGEX_LEN, RuleMatch, TitlePattern, TitlePatternError};
