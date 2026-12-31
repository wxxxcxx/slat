//! Ticket 04: focus truth is the system. The engine keeps one trace of
//! `FocusChanged` events, commands resolve their source from a live read and
//! fail closed, and continuous consumers read only the trace.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

fn scripted_refusals(diagnostics: &RecordingDiagnostics) -> usize {
    diagnostics
        .events()
        .borrow()
        .iter()
        .filter(|event| {
            event.message == crate::engine_host::diagnostics_report::COMMAND_FOCUS_REFUSED_MESSAGE
        })
        .count()
}

fn refusals(diagnostics: &TestDiagnostics) -> usize {
    diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| {
            event.message == crate::engine_host::diagnostics_report::COMMAND_FOCUS_REFUSED_MESSAGE
        })
        .count()
}

#[test]
fn an_in_app_focus_switch_makes_the_next_command_act_on_the_new_window() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    writer.writes().borrow_mut().clear();

    // The user clicks the third window of the same App. No engine state
    // changes: only the system's live focus fact moves.
    scripted_focus(&desktop, Some(WindowId(3)));
    host.note_focus_event(Some(WindowId(3)));

    assert_eq!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: slat_platform_api::legacy::ContainerSwapOutcome::Rejected(
                slat_platform_api::legacy::ContainerSwapRejection::NoNeighbour
            )
        },
        "the swap resolves from the new window (the chain tail), not the old one"
    );
    assert_eq!(
        host.spaces
            .current_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2), LogicalWindowId(3)]
    );
}

#[test]
fn a_command_refuses_and_diagnoses_when_the_focused_window_is_unmanaged() {
    let scenario = scripted_scenario(&[1, 2, 3, 99]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    desktop.state().borrow_mut().windows[3].window.layer = WindowLayer::Dock;
    host.start();

    // The Dock owns the system focus; the engine does not manage it.
    scripted_focus(&desktop, Some(WindowId(99)));
    host.note_focus_event(Some(WindowId(99)));

    let refusals_before = scripted_refusals(&diagnostics);
    assert_eq!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating { layer: None },
        "an unmanaged focus makes the toggle do nothing"
    );
    assert_eq!(
        scripted_refusals(&diagnostics),
        refusals_before + 1,
        "one refusal episode writes one bounded diagnostic"
    );
}

#[test]
fn a_command_never_falls_back_to_the_trace_when_the_live_read_fails() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().fail_focused_now = true;

    let refusals_before = refusals(&diagnostics);
    assert_eq!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating { layer: None },
        "an unreadable live read refuses instead of acting on the traced window"
    );
    assert_eq!(refusals(&diagnostics), refusals_before + 1);
    assert_eq!(
        host.spaces
            .current_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2)],
        "nothing moved"
    );
}

#[test]
fn a_vanished_focused_window_follows_the_neighbour_event() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.note_focus_event(Some(WindowId(2)));
    world.borrow_mut().focused_window = Some(WindowId(2));
    world.borrow_mut().focused_now = Some(WindowId(2));

    // The focused window closes; macOS moves focus to its remaining
    // neighbour and reports the event. The engine keeps only that event.
    {
        let mut world = world.borrow_mut();
        world.windows.retain(|live| live.id() != WindowId(2));
        world.spaces.remove(&WindowId(2));
        world.focused_window = Some(WindowId(1));
        world.focused_now = Some(WindowId(1));
    }
    host.on_system_event(SystemEvent::FocusChanged(Some(WindowId(1))));
    let _ = host.request_reconcile();

    assert_eq!(host.focus_event_for_test(), Some(WindowId(1)));
    assert_eq!(
        host.focused_container_id(),
        host.spaces
            .current_view()
            .unwrap()
            .spine_tree()
            .find_leaf(LogicalWindowId(1))
            .map(|(node_id, _)| slat_platform_api::legacy::ContainerId::tiling(node_id)),
        "the Focused Container follows the neighbour the event named"
    );
}

#[test]
fn status_reports_the_live_focus_and_null_when_the_read_fails() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(2));
    world.borrow_mut().focused_now = Some(WindowId(2));

    assert_eq!(host.focused_window_id(), Some(WindowId(2)));

    world.borrow_mut().fail_focused_now = true;
    // No snapshot fallback: an unreadable live read is `null` on the wire.
    world.borrow_mut().focused_window = Some(WindowId(1));
    assert_eq!(host.focused_window_id(), None);
    assert_eq!(host.focus_event_for_test(), None);
}
