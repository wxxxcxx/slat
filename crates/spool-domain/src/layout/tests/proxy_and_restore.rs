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
fn restoring_a_real_window_places_it_before_dismissing_the_standin() {
    let id = WindowId(5_300_103);
    let mut fixture = fixture(
        id,
        WindowLimits {
            min_width: Some(1500.0),
            min_height: Some(1200.0),
            ..WindowLimits::unconstrained()
        },
    );
    let mut memory = LayoutMemory::default();

    run(&mut fixture, &mut memory);
    fixture.state.borrow_mut().events.clear();
    fixture
        .state
        .borrow_mut()
        .limits
        .insert(id, WindowLimits::unconstrained());

    let report = run(&mut fixture, &mut memory);

    assert_eq!(report.writes, 1);
    assert!(report.accepted_windows.contains(&id));
    let events = fixture.state.borrow().events.clone();
    let place = events
        .iter()
        .position(|event| event == "write:5300103")
        .expect("real window was placed");
    let dismiss = events
        .iter()
        .position(|event| event == "standin:dismiss:5300103")
        .expect("stand-in was dismissed");
    assert!(place < dismiss, "reveal-first ordering: {events:?}");
}

#[test]
fn a_refused_real_window_write_keeps_the_standin_visible() {
    let id = WindowId(5_300_104);
    let mut fixture = fixture(
        id,
        WindowLimits {
            min_width: Some(1500.0),
            min_height: Some(1200.0),
            ..WindowLimits::unconstrained()
        },
    );
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);
    assert_eq!(fixture.standins.presentations.borrow().len(), 1);

    fixture
        .state
        .borrow_mut()
        .limits
        .insert(id, WindowLimits::unconstrained());
    fixture.state.borrow_mut().rejected_window = Some(id);
    let report = run(&mut fixture, &mut memory);

    assert!(report.accepted_windows.is_empty());
    assert_eq!(report.errors, 1);
    assert!(fixture.standins.dismissals.borrow().is_empty());
    assert_eq!(fixture.standins.presentations.borrow().len(), 1);
}

#[test]
fn proxy_to_real_uses_the_injected_transition_policy() {
    let id = WindowId(5_300_105);
    let mut fixture = fixture(
        id,
        WindowLimits {
            min_width: Some(1500.0),
            min_height: Some(1200.0),
            ..WindowLimits::unconstrained()
        },
    );
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);
    let previous = memory
        .last_applied
        .get(&id)
        .copied()
        .expect("proxy effect recorded")
        .frame();
    fixture
        .state
        .borrow_mut()
        .limits
        .insert(id, WindowLimits::unconstrained());
    let policy = RecordingTransitionPolicy::default();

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

    assert_eq!(
        policy.calls.borrow().as_slice(),
        &[(
            Some(previous),
            report.layouts[&fixture.tree.all_leaves()[0].0]
        )]
    );
    assert_eq!(
        report.window_results[0].transition.kind,
        TransitionKind::Instant
    );
}

#[test]
fn proxy_states_cover_before_parking_and_repeat_only_when_the_effect_changes() {
    let id = WindowId(5_300_101);
    let mut fixture = fixture(
        id,
        WindowLimits {
            min_width: Some(1500.0),
            min_height: Some(1200.0),
            ..WindowLimits::unconstrained()
        },
    );
    let mut memory = LayoutMemory::default();

    let first = run(&mut fixture, &mut memory);
    assert_eq!(first.writes, 1);
    assert_eq!(fixture.state.borrow().writes.len(), 1);
    let events = fixture.state.borrow().events.clone();
    let present = events
        .iter()
        .position(|event| event == "standin:present:5300101")
        .expect("snapshot proxy presented");
    let park = events
        .iter()
        .position(|event| event == "write:5300101")
        .expect("real window parked");
    assert!(present < park, "cover-first ordering: {events:?}");
    assert_eq!(
        fixture.standins.presentations.borrow()[0].2,
        StandInContent::Snapshot(None)
    );

    let second = run(&mut fixture, &mut memory);
    assert_eq!(second.skipped, 1);
    assert_eq!(fixture.state.borrow().writes.len(), 1);
    assert_eq!(fixture.standins.presentations.borrow().len(), 1);

    fixture
        .state
        .borrow_mut()
        .limits
        .insert(id, WindowLimits::unconstrained());
    let third = run(&mut fixture, &mut memory);
    assert_eq!(third.writes, 1);
    assert_eq!(fixture.standins.dismissals.borrow().as_slice(), &[id]);

    let fourth = run(&mut fixture, &mut memory);
    assert_eq!(fourth.skipped, 1);
    assert_eq!(
        fixture.standins.dismissals.borrow().len(),
        1,
        "a fitting window dismisses its old stand-in exactly once"
    );
}

#[test]
fn a_small_container_proxy_presents_snapshot_content_and_registers_capture() {
    let id = WindowId(5_300_102);
    let mut fixture = fixture(
        id,
        WindowLimits {
            min_width: Some(500.0),
            min_height: Some(400.0),
            ..WindowLimits::unconstrained()
        },
    );
    fixture.screen = Rect::new(0.0, 0.0, 180.0, 140.0);
    fixture.tree = ContainerTree::new(LayoutConfig {
        space_padding: LayoutPadding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        },
        ..LayoutConfig::default()
    });
    fixture.tree.insert_dwindle(&[id], fixture.screen);
    let mut memory = LayoutMemory::default();

    run(&mut fixture, &mut memory);

    assert_eq!(
        fixture.standins.presentations.borrow()[0].2,
        StandInContent::Snapshot(None),
        "a container below the minimum still presents snapshot content"
    );
    let events = &fixture.state.borrow().events;
    assert!(
        events
            .iter()
            .any(|event| event == "standin:present:5300102")
    );
    assert!(
        events
            .iter()
            .any(|event| event == "standin:snapshot:5300102"),
        "every proxy state registers the capture target: {events:?}"
    );
}

#[test]
fn best_capture_size_respects_minimums_and_container_ratio() {
    let state = evaluate_window_state(
        WindowLimits {
            min_width: Some(500.0),
            min_height: Some(400.0),
            ..WindowLimits::unconstrained()
        },
        Rect::new(0.0, 0.0, 300.0, 200.0),
        Rect::new(0.0, 0.0, 1000.0, 800.0),
        &LayoutConfig::default(),
    );
    let WindowTileState::SnapshotProxy {
        target_aspect_ratio,
        best_capture_size,
        ..
    } = state
    else {
        panic!("expected snapshot proxy, got {state:?}");
    };
    assert_eq!(target_aspect_ratio, 1.5);
    assert_eq!(best_capture_size, crate::Size::new(600.0, 400.0));
}

#[test]
fn a_refused_interactive_restore_retries_next_frame_and_dismisses_once_accepted() {
    let id = WindowId(5_300_204);
    let mut fixture = fixture(
        id,
        WindowLimits {
            min_width: Some(600.0),
            min_height: Some(100.0),
            ..WindowLimits::unconstrained()
        },
    );
    let mut memory = LayoutMemory::default();
    let initial_screen = fixture.screen;
    run(&mut fixture, &mut memory);

    fixture.screen = Rect::new(0.0, 0.0, 500.0, 800.0);
    apply_interactive_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );
    assert!(memory.parks_real_window(id));
    fixture.standins.dismissals.borrow_mut().clear();

    fixture.state.borrow_mut().rejected_window = Some(id);
    fixture.screen = initial_screen;
    let refused = apply_interactive_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );
    assert_eq!(refused.errors, 1);
    assert!(memory.parks_real_window(id));
    assert!(fixture.standins.dismissals.borrow().is_empty());

    fixture.state.borrow_mut().rejected_window = None;
    let retried = apply_interactive_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );
    assert_eq!(retried.writes, 1);
    assert!(retried.accepted_windows.contains(&id));
    assert!(!memory.parks_real_window(id));
    assert_eq!(fixture.standins.dismissals.borrow().as_slice(), &[id]);
}

#[test]
fn dirty_reconcile_converges_park_writes_idempotently_without_readback() {
    let id = WindowId(5_300_205);
    let mut fixture = fixture(
        id,
        WindowLimits {
            min_width: Some(1500.0),
            min_height: Some(1200.0),
            ..WindowLimits::unconstrained()
        },
    );
    fixture.state.borrow_mut().rejected_window = Some(id);
    let mut memory = LayoutMemory::default();

    let first = run(&mut fixture, &mut memory);
    assert_eq!(first.writes, 1);
    assert_eq!(first.errors, 1);
    assert!(fixture.standins.dismissals.borrow().is_empty());

    fixture.state.borrow_mut().rejected_window = None;
    let second = run(&mut fixture, &mut memory);
    assert_eq!(second.writes, 1);
    assert!(second.accepted_windows.contains(&id));
    assert!(fixture.standins.dismissals.borrow().is_empty());

    let third = run(&mut fixture, &mut memory);
    assert_eq!(third.writes, 0);
    assert_eq!(third.skipped, 1);
    assert!(fixture.standins.dismissals.borrow().is_empty());
}
