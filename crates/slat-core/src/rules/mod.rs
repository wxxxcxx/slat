//! Window rules: ordered, first-match-wins predicates over pure window facts.
//!
//! Rules are intent, not fact (ADR-0032). A rule decides once per window per
//! session; the core records the decision and never replays it.

mod action;
mod facts;
mod ledger;
mod matcher;

pub use action::{RuleAction, RuleEvaluation, RuleSet, RuleSpaceTarget, WindowRule};
pub use facts::{FactValue, RuleFacts};
pub use ledger::{RuleApplication, RuleDecision, RuleDecisionLedger, RuleRef};
pub use matcher::{MAX_TITLE_REGEX_LEN, RuleMatch, TitlePattern, TitlePatternError};
