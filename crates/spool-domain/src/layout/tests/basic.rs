use super::support::{
    DesktopState, FakeDesktop, FakeWriter, Fixture, RecordingDiagnostics, RecordingStandIns,
    RecordingTransitionPolicy, fixture, fixture_for, live_window, run,
};
use crate::LAYOUT_TRANSITION_ECHO_EXEMPTION;
use crate::layout::{
    CLAMPED_RETRY_LIMIT, FrameTransition, InteractivePreview, InteractivePreviewEntry,
    LayoutEffect, LayoutMemory, LayoutPass, LayoutPassReport, LayoutWindowReason,
    LayoutWindowStatus, MaximizeLayoutContext, MismatchProgress, ORIGIN_TOLERANCE, SIZE_TOLERANCE,
    SettledDiffAction, SettledPreview, SettledPreviewEntry, TransitionHold, TransitionKind,
    TransitionPolicy, WindowTileState, apply_interactive_layout,
    apply_interactive_layout_with_presentation, apply_interactive_preview_with_transitions,
    apply_maximize_layout, apply_settled_layout_with_transitions,
    apply_settled_preview_with_transitions, calculate_offscreen_rect, evaluate_window_state,
    evaluate_window_state_with_frame, land_transition_window, land_transition_window_off_space,
    maximize_target_rect, preview_interactive_layout, preview_settled_layout,
    rectangles_within_tolerance, transition_decision,
};
use crate::{
    AnimationTick, ContainerNode, ContainerTree, DiagnosticEvent, DiagnosticLevel,
    DiagnosticsReporting, DisplayId, InstantPresentation, LayoutConfig, LayoutPadding,
    LayoutPresentation, LiveWindow, OffscreenCorner, OnScreenTransitionPolicy, PassFacts,
    PassOrigin, Point, PresentFrames, PresentationBegin, PresentationDecision, ProcessId,
    ReadError, Rect, Size, SnapshotTarget, StandIn, StandInContent, StandInPresenter, Window,
    WindowFilterOptions, WindowId, WindowLayer, WindowLimits, WindowReading, WindowWriteError,
    WindowWriting,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};

#[test]
fn normal_state_places_the_real_window_at_the_container_rect() {
    let id = WindowId(5_200_001);
    let mut fixture = fixture(
        id,
        WindowLimits {
            min_width: Some(100.0),
            min_height: Some(100.0),
            ..WindowLimits::unconstrained()
        },
    );
    let mut memory = LayoutMemory::default();

    let report = run(&mut fixture, &mut memory);

    let container = Rect::new(12.0, 12.0, 976.0, 776.0);
    assert_eq!(fixture.state.borrow().writes, vec![(id, container)]);
    assert_eq!(report.writes, 1);
    assert_eq!(fixture.state.borrow().windows[&id].frame, Some(container));
}

#[test]
fn a_first_reconcile_skips_a_window_already_at_its_target_frame() {
    let id = WindowId(5_200_014);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let target = fixture.tree.compute_layout(fixture.screen)[&fixture.tree.all_leaves()[0].0];
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&id)
        .unwrap()
        .frame = Some(target);
    let mut memory = LayoutMemory::default();

    let report = run(&mut fixture, &mut memory);

    assert_eq!(report.writes, 0);
    assert_eq!(report.skipped, 1);
    assert!(fixture.state.borrow().writes.is_empty());
    assert!(fixture.standins.dismissals.borrow().contains(&id));
    assert_eq!(report.window_results.len(), 1);
    let result = &report.window_results[0];
    assert_eq!(result.transition.from, Some(target));
    assert_eq!(result.transition.to, target);
    assert_eq!(result.transition.kind, TransitionKind::Instant);
    assert_eq!(
        result.status,
        LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget)
    );
}

#[test]
fn settled_layout_uses_the_injected_transition_policy() {
    let id = WindowId(5_200_017);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let target = fixture.tree.compute_layout(fixture.screen)[&fixture.tree.all_leaves()[0].0];
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&id)
        .unwrap()
        .frame = Some(target);
    let policy = RecordingTransitionPolicy::default();
    let mut memory = LayoutMemory::default();

    let report = LayoutPass::new(
        &fixture.tree,
        fixture.screen,
        &fixture.desktop,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &policy,
    )
    .apply(&mut memory);

    assert_eq!(policy.calls.borrow().as_slice(), &[(Some(target), target)]);
    assert_eq!(
        report.window_results[0].transition.kind,
        TransitionKind::Instant
    );
}

#[test]
fn layout_report_contains_only_mismatched_windows_in_the_write_projection() {
    let settled = WindowId(5_200_015);
    let displaced = WindowId(5_200_016);
    let mut fixture = fixture_for(&[settled, displaced], WindowLimits::unconstrained());
    let layouts = fixture.tree.compute_layout(fixture.screen);
    let settled_leaf = fixture.tree.find_leaf(settled).unwrap().0;
    let displaced_leaf = fixture.tree.find_leaf(displaced).unwrap().0;
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&settled)
        .unwrap()
        .frame = Some(layouts[&settled_leaf]);
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&displaced)
        .unwrap()
        .frame = Some(Rect::new(400.0, 300.0, 200.0, 100.0));
    let mut memory = LayoutMemory::default();

    let report = run(&mut fixture, &mut memory);

    assert_eq!(report.window_results.len(), 2);
    assert_eq!(report.written_windows, vec![displaced]);
    let settled_report = report
        .window_results
        .iter()
        .find(|result| result.window_id == settled)
        .unwrap();
    let displaced_report = report
        .window_results
        .iter()
        .find(|result| result.window_id == displaced)
        .unwrap();
    assert_eq!(
        settled_report.status,
        LayoutWindowStatus::Skipped(LayoutWindowReason::AlreadyAtTarget)
    );
    assert_eq!(
        displaced_report.status,
        LayoutWindowStatus::Written(LayoutWindowReason::InitialTarget)
    );
    assert_eq!(
        displaced_report.transition.from,
        Some(Rect::new(400.0, 300.0, 200.0, 100.0))
    );
    assert_eq!(displaced_report.transition.to, layouts[&displaced_leaf]);
    assert_eq!(displaced_report.transition.kind, TransitionKind::Instant);
}

#[test]
fn layout_report_still_describes_a_window_whose_facts_disappeared() {
    let settled = WindowId(5_200_018);
    let vanished = WindowId(5_200_019);
    let mut fixture = fixture_for(&[settled, vanished], WindowLimits::unconstrained());
    fixture.state.borrow_mut().windows.remove(&vanished);
    let mut memory = LayoutMemory::default();

    let report = run(&mut fixture, &mut memory);

    let vanished_report = report
        .window_results
        .iter()
        .find(|result| result.window_id == vanished)
        .expect("every tree leaf remains visible in the layout result");
    assert_eq!(vanished_report.transition.from, None);
    assert_eq!(
        vanished_report.status,
        LayoutWindowStatus::Skipped(LayoutWindowReason::WindowUnavailable)
    );
    assert!(!report.written_windows.contains(&vanished));
    assert!(
        report.unreadable_windows.is_empty(),
        "a readable absent window is not a facts-read failure"
    );
}

#[test]
fn layout_report_separates_unreadable_facts_from_absent_windows() {
    let readable = WindowId(5_200_020);
    let unreadable = WindowId(5_200_021);
    let mut fixture = fixture_for(&[readable, unreadable], WindowLimits::unconstrained());
    fixture.state.borrow_mut().unreadable_window_for = Some(unreadable);
    let mut memory = LayoutMemory::default();

    let report = run(&mut fixture, &mut memory);

    assert_eq!(report.unreadable_windows, vec![unreadable]);
    assert!(
        !report.written_windows.contains(&unreadable),
        "the pass must not write a window whose facts it could not read"
    );
    let unreadable_report = report
        .window_results
        .iter()
        .find(|result| result.window_id == unreadable)
        .expect("the skipped window remains in the diff projection");
    assert_eq!(
        unreadable_report.status,
        LayoutWindowStatus::Skipped(LayoutWindowReason::WindowUnavailable)
    );
}
