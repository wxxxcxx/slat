//! Window rules façade re-exporting pure rule types from `slat-core` and
//! providing the `LiveWindow` fact-projection adapter.

#[cfg(test)]
mod tests;

use crate::legacy::LiveWindow;
pub use slat_core::{
    FactValue, MAX_TITLE_REGEX_LEN, RuleAction, RuleApplication, RuleDecision, RuleDecisionLedger,
    RuleEvaluation, RuleFacts, RuleMatch, RuleRef, RuleSet, RuleSpaceTarget, TitlePattern,
    TitlePatternError, WindowRule,
};

/// Build [`RuleFacts`] for one [`LiveWindow`]. `bundle_id` and
/// `first_window_of_app` come from the shared per-pid application facts and
/// session-level ledger, not from a second system read.
pub fn rule_facts_for_live_window(
    live: &LiveWindow,
    bundle_id: FactValue<Option<String>>,
    first_window_of_app: bool,
) -> RuleFacts {
    let ax_known = live.has_accessibility_facts();
    let known = |value: Option<String>| FactValue::Known(value);
    RuleFacts {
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
