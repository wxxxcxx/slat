//! Window rules: ordered, first-match-wins predicates over current window facts.
//!
//! Rules are intent, not fact (ADR-0032). A rule decides once per window per
//! session; the daemon records the decision and never replays it. This module
//! is pure: matching reads a [`RuleFacts`] value and never touches the system.

use crate::{LiveWindow, WindowClass, WindowId};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Longest accepted `titleRegex` pattern.
pub const MAX_TITLE_REGEX_LEN: usize = 1024;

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

/// A compiled `titleRegex`. Compilation happens at config load, so a bad
/// pattern rejects the whole document instead of failing per window.
#[derive(Debug, Clone)]
pub struct TitlePattern {
    pattern: String,
    compiled: regex::Regex,
}

impl TitlePattern {
    pub fn new(pattern: &str) -> Result<Self, TitlePatternError> {
        if pattern.len() > MAX_TITLE_REGEX_LEN {
            return Err(TitlePatternError {
                pattern: pattern.to_owned(),
                reason: format!(
                    "is {} bytes long; the limit is {MAX_TITLE_REGEX_LEN} bytes",
                    pattern.len()
                ),
            });
        }
        let compiled = regex::Regex::new(pattern).map_err(|error| TitlePatternError {
            pattern: pattern.to_owned(),
            reason: error.to_string(),
        })?;
        Ok(Self {
            pattern: pattern.to_owned(),
            compiled,
        })
    }

    pub fn as_str(&self) -> &str {
        &self.pattern
    }

    pub fn is_match(&self, title: &str) -> bool {
        self.compiled.is_match(title)
    }
}

impl PartialEq for TitlePattern {
    fn eq(&self, other: &Self) -> bool {
        self.pattern == other.pattern
    }
}

impl Eq for TitlePattern {}

/// Why one `titleRegex` was rejected. Positions are added by the config
/// validator, which knows the field path and source span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitlePatternError {
    pub pattern: String,
    pub reason: String,
}

impl fmt::Display for TitlePatternError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "invalid titleRegex {:?}: {}",
            self.pattern, self.reason
        )
    }
}

impl std::error::Error for TitlePatternError {}

/// The v1 match predicate. Every present field must hold (AND); a missing field
/// does not constrain the window.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RuleMatch {
    pub bundle_id: Option<String>,
    pub app_name: Option<String>,
    pub title: Option<String>,
    pub title_regex: Option<TitlePattern>,
    pub subrole: Option<String>,
    pub first_window_of_app: Option<bool>,
    pub fullscreen: Option<bool>,
    pub minimized: Option<bool>,
}

impl RuleMatch {
    pub fn is_empty(&self) -> bool {
        self.bundle_id.is_none()
            && self.app_name.is_none()
            && self.title.is_none()
            && self.title_regex.is_none()
            && self.subrole.is_none()
            && self.first_window_of_app.is_none()
            && self.fullscreen.is_none()
            && self.minimized.is_none()
    }

    /// One rule's verdict against the facts.
    ///
    /// A definitively failed key rules the rule out even when another key is
    /// unreadable; otherwise any unreadable key leaves the rule unresolved.
    fn evaluate(&self, facts: &RuleFacts) -> RuleMatchOutcome {
        let mut unreadable = false;
        let mut mismatched = false;

        fn compare<T: PartialEq>(
            actual: &FactValue<T>,
            expected: &T,
            unreadable: &mut bool,
            mismatched: &mut bool,
        ) {
            match actual {
                FactValue::Unknown => *unreadable = true,
                FactValue::Known(value) => {
                    if value != expected {
                        *mismatched = true;
                    }
                }
            }
        }

        if let Some(expected) = &self.bundle_id {
            compare(
                &facts.bundle_id,
                &Some(expected.clone()),
                &mut unreadable,
                &mut mismatched,
            );
        }
        if let Some(expected) = &self.app_name {
            compare(
                &facts.app_name,
                &Some(expected.clone()),
                &mut unreadable,
                &mut mismatched,
            );
        }
        if let Some(expected) = &self.title {
            compare(
                &facts.title,
                &Some(expected.clone()),
                &mut unreadable,
                &mut mismatched,
            );
        }
        if let Some(pattern) = &self.title_regex {
            match &facts.title {
                FactValue::Unknown => unreadable = true,
                FactValue::Known(title) => {
                    if !title
                        .as_deref()
                        .is_some_and(|title| pattern.is_match(title))
                    {
                        mismatched = true;
                    }
                }
            }
        }
        if let Some(expected) = &self.subrole {
            compare(
                &facts.subrole,
                &Some(expected.clone()),
                &mut unreadable,
                &mut mismatched,
            );
        }
        if let Some(expected) = self.first_window_of_app {
            compare(
                &facts.first_window_of_app,
                &expected,
                &mut unreadable,
                &mut mismatched,
            );
        }
        if let Some(expected) = self.fullscreen {
            compare(
                &facts.fullscreen,
                &expected,
                &mut unreadable,
                &mut mismatched,
            );
        }
        if let Some(expected) = self.minimized {
            compare(
                &facts.minimized,
                &expected,
                &mut unreadable,
                &mut mismatched,
            );
        }

        if mismatched {
            RuleMatchOutcome::NotMatched
        } else if unreadable {
            RuleMatchOutcome::Unresolved
        } else {
            RuleMatchOutcome::Matched
        }
    }

    /// A canonical, debug-friendly rendering used by `spool rules list`.
    pub fn summary(&self) -> String {
        let mut fields = Vec::new();
        if let Some(value) = &self.bundle_id {
            fields.push(format!("bundleId={value:?}"));
        }
        if let Some(value) = &self.app_name {
            fields.push(format!("appName={value:?}"));
        }
        if let Some(value) = &self.title {
            fields.push(format!("title={value:?}"));
        }
        if let Some(value) = &self.title_regex {
            fields.push(format!("titleRegex={:?}", value.as_str()));
        }
        if let Some(value) = &self.subrole {
            fields.push(format!("subrole={value:?}"));
        }
        if let Some(value) = self.first_window_of_app {
            fields.push(format!("firstWindowOfApp={value}"));
        }
        if let Some(value) = self.fullscreen {
            fields.push(format!("fullscreen={value}"));
        }
        if let Some(value) = self.minimized {
            fields.push(format!("minimized={value}"));
        }
        fields.join(", ")
    }
}

enum RuleMatchOutcome {
    Matched,
    NotMatched,
    Unresolved,
}

/// The v1 actions. Space/Slot actions arrive with a later slice; the config
/// validator rejects them today rather than accepting a rule that does nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleAction {
    /// Force the window into the Floating Layer.
    Floating,
    /// Stop managing the window entirely.
    Ignore,
}

impl RuleAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Floating => "floating",
            Self::Ignore => "ignore",
        }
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
        format!("{} -> {}", self.matches.summary(), self.action.as_str())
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
    /// No rule matched; the classifier owns the window.
    NoMatch,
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
            Self::NoMatch => None,
            Self::Matched { rule, .. } => Some(rule),
        }
    }

    pub fn application(&self) -> Option<RuleApplication> {
        match self {
            Self::NoMatch => None,
            Self::Matched { application, .. } => Some(*application),
        }
    }

    pub fn is_terminal(&self) -> bool {
        match self {
            Self::NoMatch => true,
            Self::Matched { application, .. } => matches!(
                application,
                RuleApplication::Applied
                    | RuleApplication::Failed
                    | RuleApplication::UserOverridden
            ),
        }
    }
}

/// Session-level decision ledger: one decision per window, dropped when the
/// window disappears and never persisted across daemon restarts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleDecisionLedger {
    decisions: BTreeMap<WindowId, RuleDecision>,
}

impl RuleDecisionLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, window_id: WindowId) -> Option<&RuleDecision> {
        self.decisions.get(&window_id)
    }

    pub fn insert(&mut self, window_id: WindowId, decision: RuleDecision) {
        self.decisions.insert(window_id, decision);
    }

    pub fn remove(&mut self, window_id: WindowId) -> Option<RuleDecision> {
        self.decisions.remove(&window_id)
    }

    pub fn contains(&self, window_id: WindowId) -> bool {
        self.decisions.contains_key(&window_id)
    }

    pub fn len(&self) -> usize {
        self.decisions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.decisions.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&WindowId, &RuleDecision)> {
        self.decisions.iter()
    }

    /// Drop decisions for windows that no longer exist. Only call this with an
    /// inventory that was actually read: a failed inventory is not evidence
    /// that every window vanished (ADR-0032).
    pub fn retain_open(&mut self, open: &BTreeSet<WindowId>) {
        self.decisions
            .retain(|window_id, _| open.contains(window_id));
    }

    /// Promote a matched decision to applied.
    pub fn mark_applied(&mut self, window_id: WindowId) {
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

    /// Terminal: the user acted on the window; never replay the rule.
    pub fn mark_user_overridden(&mut self, window_id: WindowId) {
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
    pub fn action_override(action: RuleAction) -> WindowClass {
        match action {
            RuleAction::Floating => WindowClass::Floating,
            RuleAction::Ignore => WindowClass::Ignored,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FactValue, RuleAction, RuleDecision, RuleDecisionLedger, RuleEvaluation, RuleFacts,
        RuleMatch, RuleSet, TitlePattern, WindowRule,
    };
    use crate::{WindowClass, WindowId};

    #[test]
    fn rules_start_enabled_without_adopting_existing_windows() {
        let rule_set = RuleSet::default();
        assert!(rule_set.enabled);
        assert!(!rule_set.adopt_existing);
        assert!(rule_set.rules.is_empty());
    }

    fn facts() -> RuleFacts {
        RuleFacts {
            bundle_id: FactValue::Known(Some("com.example.app".into())),
            app_name: FactValue::Known(Some("Example".into())),
            title: FactValue::Known(Some("Example - Document".into())),
            subrole: FactValue::Known(Some("AXStandardWindow".into())),
            first_window_of_app: FactValue::Known(true),
            fullscreen: FactValue::Known(false),
            minimized: FactValue::Known(false),
        }
    }

    fn rule(matches: RuleMatch, action: RuleAction) -> WindowRule {
        WindowRule {
            name: None,
            matches,
            action,
        }
    }

    fn rule_set(rules: Vec<WindowRule>) -> RuleSet {
        RuleSet {
            enabled: true,
            adopt_existing: false,
            rules,
        }
    }

    fn matched_index(evaluation: RuleEvaluation) -> Option<usize> {
        match evaluation {
            RuleEvaluation::Matched { index, .. } => Some(index),
            RuleEvaluation::NoMatch => None,
            RuleEvaluation::Unresolved => None,
        }
    }

    #[test]
    fn every_single_key_matches_its_fact() {
        let cases = [
            (
                RuleMatch {
                    bundle_id: Some("com.example.app".into()),
                    ..Default::default()
                },
                true,
            ),
            (
                RuleMatch {
                    bundle_id: Some("com.other.app".into()),
                    ..Default::default()
                },
                false,
            ),
            (
                RuleMatch {
                    app_name: Some("Example".into()),
                    ..Default::default()
                },
                true,
            ),
            (
                RuleMatch {
                    app_name: Some("Other".into()),
                    ..Default::default()
                },
                false,
            ),
            (
                RuleMatch {
                    title: Some("Example - Document".into()),
                    ..Default::default()
                },
                true,
            ),
            (
                RuleMatch {
                    title: Some("Example".into()),
                    ..Default::default()
                },
                false,
            ),
            (
                RuleMatch {
                    subrole: Some("AXStandardWindow".into()),
                    ..Default::default()
                },
                true,
            ),
            (
                RuleMatch {
                    subrole: Some("AXDialog".into()),
                    ..Default::default()
                },
                false,
            ),
            (
                RuleMatch {
                    first_window_of_app: Some(true),
                    ..Default::default()
                },
                true,
            ),
            (
                RuleMatch {
                    first_window_of_app: Some(false),
                    ..Default::default()
                },
                false,
            ),
            (
                RuleMatch {
                    fullscreen: Some(false),
                    ..Default::default()
                },
                true,
            ),
            (
                RuleMatch {
                    fullscreen: Some(true),
                    ..Default::default()
                },
                false,
            ),
            (
                RuleMatch {
                    minimized: Some(false),
                    ..Default::default()
                },
                true,
            ),
            (
                RuleMatch {
                    minimized: Some(true),
                    ..Default::default()
                },
                false,
            ),
        ];
        for (index, (matcher, expected)) in cases.into_iter().enumerate() {
            let set = rule_set(vec![rule(matcher, RuleAction::Floating)]);
            let evaluation = set.evaluate(&facts());
            assert_eq!(
                matched_index(evaluation).is_some(),
                expected,
                "case {index}"
            );
        }
    }

    #[test]
    fn title_regex_is_compiled_and_matches_against_the_current_title() {
        let matcher = RuleMatch {
            title_regex: Some(TitlePattern::new(" - Document$").unwrap()),
            ..Default::default()
        };
        let set = rule_set(vec![rule(matcher.clone(), RuleAction::Floating)]);
        assert_eq!(matched_index(set.evaluate(&facts())), Some(1));

        let matcher = RuleMatch {
            title_regex: Some(TitlePattern::new("^Other").unwrap()),
            ..matcher
        };
        let set = rule_set(vec![rule(matcher, RuleAction::Floating)]);
        assert_eq!(matched_index(set.evaluate(&facts())), None);
    }

    #[test]
    fn fields_within_one_rule_are_anded() {
        let matcher = RuleMatch {
            bundle_id: Some("com.example.app".into()),
            app_name: Some("Example".into()),
            ..Default::default()
        };
        let set = rule_set(vec![rule(matcher.clone(), RuleAction::Floating)]);
        assert_eq!(matched_index(set.evaluate(&facts())), Some(1));

        let matcher = RuleMatch {
            app_name: Some("Other".into()),
            ..matcher
        };
        let set = rule_set(vec![rule(matcher, RuleAction::Floating)]);
        assert_eq!(matched_index(set.evaluate(&facts())), None);
    }

    #[test]
    fn the_first_matching_rule_wins_and_later_rules_are_not_consulted() {
        let set = rule_set(vec![
            rule(
                RuleMatch {
                    app_name: Some("Example".into()),
                    ..Default::default()
                },
                RuleAction::Ignore,
            ),
            rule(
                RuleMatch {
                    bundle_id: Some("com.example.app".into()),
                    ..Default::default()
                },
                RuleAction::Floating,
            ),
        ]);
        assert_eq!(
            set.evaluate(&facts()),
            RuleEvaluation::Matched {
                index: 1,
                name: None,
                action: RuleAction::Ignore,
            }
        );
    }

    #[test]
    fn no_rule_matching_is_a_clean_no_match() {
        let set = rule_set(vec![rule(
            RuleMatch {
                bundle_id: Some("com.example.missing".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]);
        assert_eq!(set.evaluate(&facts()), RuleEvaluation::NoMatch);
        assert_eq!(RuleSet::empty().evaluate(&facts()), RuleEvaluation::NoMatch);
    }

    #[test]
    fn an_unresolved_fact_stops_at_the_rule_that_needs_it() {
        let set = rule_set(vec![rule(
            RuleMatch {
                title: Some("Example - Document".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]);
        let mut facts = facts();
        facts.title = FactValue::Unknown;
        assert_eq!(set.evaluate(&facts), RuleEvaluation::Unresolved);
    }

    #[test]
    fn a_known_absent_fact_is_a_definite_no_match_not_unresolved() {
        let set = rule_set(vec![rule(
            RuleMatch {
                bundle_id: Some("com.example.app".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]);
        let mut facts = facts();
        // `Ok(None)` from the bundle-id read: the application really has no id.
        facts.bundle_id = FactValue::Known(None);
        assert_eq!(set.evaluate(&facts), RuleEvaluation::NoMatch);

        // It can still match a rule that does not depend on the missing fact.
        let set = rule_set(vec![rule(
            RuleMatch {
                app_name: Some("Example".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]);
        assert_eq!(matched_index(set.evaluate(&facts)), Some(1));
    }

    #[test]
    fn a_degraded_window_leaves_ax_dependent_facts_unknown() {
        let live = degraded_live_window();
        let facts = RuleFacts::for_live_window(&live, FactValue::Known(None), true);
        assert!(facts.title.is_known());
        assert_eq!(facts.title, FactValue::Known(None));

        let live = degraded_live_window_without_facts();
        let facts = RuleFacts::for_live_window(&live, FactValue::Known(None), true);
        assert!(!facts.title.is_known());
        assert!(!facts.subrole.is_known());
        assert!(!facts.fullscreen.is_known());
        assert!(!facts.minimized.is_known());
    }

    #[test]
    fn invalid_or_oversized_regexes_are_rejected_at_load() {
        let error = TitlePattern::new("([unclosed").unwrap_err();
        assert!(error.to_string().contains("invalid titleRegex"), "{error}");

        let long = "a".repeat(super::MAX_TITLE_REGEX_LEN + 1);
        let error = TitlePattern::new(&long).unwrap_err();
        assert!(error.reason.contains("limit"), "{error}");
    }

    #[test]
    fn ledger_keeps_one_decision_per_window_and_drops_vanished_windows() {
        let mut ledger = RuleDecisionLedger::new();
        ledger.insert(WindowId(1), RuleDecision::NoMatch);
        ledger.insert(
            WindowId(2),
            RuleDecision::Matched {
                rule: super::RuleRef {
                    index: 2,
                    name: Some("float".into()),
                    action: RuleAction::Floating,
                },
                application: super::RuleApplication::Pending,
                detail: None,
            },
        );
        assert_eq!(ledger.len(), 2);
        assert_eq!(
            ledger.get(WindowId(2)).and_then(RuleDecision::application),
            Some(super::RuleApplication::Pending)
        );

        ledger.mark_applied(WindowId(2));
        assert_eq!(
            ledger.get(WindowId(2)).and_then(RuleDecision::application),
            Some(super::RuleApplication::Applied)
        );
        assert!(ledger.get(WindowId(2)).unwrap().is_terminal());

        ledger.retain_open(&std::collections::BTreeSet::from([WindowId(1)]));
        assert_eq!(ledger.len(), 1);
        assert!(ledger.get(WindowId(2)).is_none());
    }

    #[test]
    fn actions_map_to_the_engine_class_override() {
        assert_eq!(
            RuleFacts::action_override(RuleAction::Floating),
            WindowClass::Floating
        );
        assert_eq!(
            RuleFacts::action_override(RuleAction::Ignore),
            WindowClass::Ignored
        );
    }

    fn degraded_live_window() -> crate::LiveWindow {
        let mut window = basic_live_window();
        window.title = None;
        window.subrole = Some("AXStandardWindow".into());
        window
    }

    fn degraded_live_window_without_facts() -> crate::LiveWindow {
        let mut window = basic_live_window();
        window.title = None;
        window.subrole = None;
        window.has_titlebar = false;
        window.is_movable = false;
        window.is_resizable = false;
        window
    }

    fn basic_live_window() -> crate::LiveWindow {
        use crate::{ProcessId, Rect, Window, WindowId, WindowLayer};
        crate::LiveWindow {
            window: Window {
                id: WindowId(1),
                pid: ProcessId(7),
                app_name: Some("Example".into()),
                layer: WindowLayer::Normal,
                is_on_screen: true,
                snapshot: None,
                cg_bounds: Some(Rect::new(0.0, 0.0, 400.0, 300.0)),
            },
            frame: Some(Rect::new(0.0, 0.0, 400.0, 300.0)),
            title: Some("Example - Document".into()),
            subrole: Some("AXStandardWindow".into()),
            identifier: None,
            has_titlebar: true,
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        }
    }
}
