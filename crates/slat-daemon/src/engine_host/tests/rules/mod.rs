//! Theme helpers shared by the modules in this directory.

use super::*;
use slat_platform_api::legacy::LogicalWindowId;

/// `ruleSource` from the same dump projection `slat status --windows` prints.
pub(crate) fn dump_rule_source(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    window_id: WindowId,
) -> Option<String> {
    let dump = host.dump_snapshot();
    dump.displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == window_id.0)?
        .rule_source
        .clone()
}

pub(crate) fn moved_window_host(
    scenario: ScriptedScenario,
    desktop: &ScriptedDesktop,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "send-to-two",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(2)),
        "fixture: the rule move is committed"
    );
    host
}
mod adoption_and_diagnostics;
mod claim_and_match;
mod explain_and_undo;
mod moves;
