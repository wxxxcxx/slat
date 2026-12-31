//! Window rule fixtures: rule and rule-set builders, scripted rule hosts, and the
//! application-state readers.

use super::*;
use crate::test_support_ids::legacy_surface_to_logical;

// ---- Window rules -------------------------------------------------------

pub(crate) fn window_rule(matches: RuleMatch, action: RuleAction) -> WindowRule {
    WindowRule {
        name: None,
        matches,
        action,
    }
}

pub(crate) fn named_rule(name: &str, matches: RuleMatch, action: RuleAction) -> WindowRule {
    WindowRule {
        name: Some(name.into()),
        matches,
        action,
    }
}

pub(crate) fn rule_set(rules: Vec<WindowRule>) -> RuleSet {
    RuleSet {
        enabled: true,
        adopt_existing: false,
        rules,
    }
}

pub(crate) fn startup_rule_set(rules: Vec<WindowRule>) -> RuleSet {
    RuleSet {
        enabled: true,
        adopt_existing: true,
        rules,
    }
}

pub(crate) fn host_with_scripted_rules(
    scenario: ScriptedScenario,
    rules: RuleSet,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.set_rule_set(rules);
    host
}

pub(crate) fn rule_diagnostics(
    diagnostics: &RecordingDiagnostics,
) -> Vec<slat_platform_api::legacy::DiagnosticEvent> {
    diagnostics
        .events()
        .borrow()
        .iter()
        .filter(|event| event.message == "window rule decision")
        .cloned()
        .collect()
}

pub(crate) fn managed_layers(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    window_id: WindowId,
) -> (bool, bool) {
    host.spaces.current_view().map_or((false, false), |view| {
        (
            view.window_chain()
                .contains(legacy_surface_to_logical(window_id)),
            view.floating_layer()
                .contains(legacy_surface_to_logical(window_id)),
        )
    })
}

// ---- Window rules: Space and Slot actions --------------------------------

pub(crate) fn slot(value: usize) -> std::num::NonZeroUsize {
    std::num::NonZeroUsize::new(value).expect("test slots are 1-based")
}

pub(crate) fn space_index_action(index: usize) -> RuleAction {
    RuleAction::Space {
        target: RuleSpaceTarget::Index(index),
        follow: false,
        floating: false,
    }
}

/// Read the rule application state from `dump_snapshot`, the same projection
/// `slat status --windows` prints, instead of the private ledger.
pub(crate) fn rule_application(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    window_id: WindowId,
) -> Option<RuleApplication> {
    let dump = host.dump_snapshot();
    let label = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == window_id.0)?
        .rule_application
        .clone()?;
    Some(match label.as_str() {
        "pending" => RuleApplication::Pending,
        "applied" => RuleApplication::Applied,
        "deferred" => RuleApplication::Deferred,
        "failed" => RuleApplication::Failed,
        "overridden" => RuleApplication::UserOverridden,
        other => panic!("unknown rule application label {other:?}"),
    })
}

/// Application state straight from the ledger, for windows that are not (yet)
/// a managed dump row (minimized, fullscreen, hidden).
pub(crate) fn decision_application(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    window_id: WindowId,
) -> Option<RuleApplication> {
    host.rule_ledgers
        .decisions
        .get(legacy_surface_to_logical(window_id))
        .and_then(RuleDecision::application)
}

pub(crate) fn rule_diagnostic_reasons(diagnostics: &RecordingDiagnostics) -> Vec<String> {
    rule_diagnostics(diagnostics)
        .iter()
        .filter_map(|event| event.fields.get("reason").cloned())
        .collect()
}

/// The startup-adoption diagnostic the baseline emits once, if it ran.
pub(crate) fn startup_adoption_fields(
    diagnostics: &RecordingDiagnostics,
) -> Option<std::collections::BTreeMap<String, String>> {
    diagnostics
        .events()
        .borrow()
        .iter()
        .find(|event| event.message == "window rule startup adoption")
        .map(|event| event.fields.clone())
}
