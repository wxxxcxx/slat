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
fn an_unchanged_in_place_window_is_skipped_without_a_write() {
    let id = WindowId(5_200_002);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.diagnostics.enabled_debug = true;
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);

    let report = run(&mut fixture, &mut memory);

    assert_eq!(fixture.state.borrow().writes.len(), 1);
    assert_eq!(report.skipped, 1);
    let events = fixture.diagnostics.events.borrow();
    assert_eq!(
        events.last().map(|event| event.level),
        Some(DiagnosticLevel::Debug)
    );
    assert_eq!(
        events
            .last()
            .and_then(|event| event.fields.get("reason"))
            .map(String::as_str),
        Some("already in place")
    );
}

#[test]
fn an_external_move_is_rewritten_on_the_next_pass() {
    let id = WindowId(5_200_003);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&id)
        .unwrap()
        .frame = Some(Rect::new(500.0, 400.0, 640.0, 480.0));

    let report = run(&mut fixture, &mut memory);

    assert_eq!(fixture.state.borrow().writes.len(), 2);
    assert_eq!(
        fixture.state.borrow().windows[&id].frame,
        Some(Rect::new(12.0, 12.0, 976.0, 776.0))
    );
    assert_eq!(
        report.window_results[0].status,
        LayoutWindowStatus::Written(LayoutWindowReason::GeometryMismatch)
    );
}

#[test]
fn centered_state_clamps_only_the_window_not_the_container_geometry() {
    let limits = WindowLimits {
        min_width: Some(300.0),
        min_height: Some(200.0),
        max_width: Some(740.0),
        max_height: Some(600.0),
        min_width_known: true,
        min_height_known: true,
        max_width_known: true,
        max_height_known: true,
    };
    let container = Rect::new(100.0, 100.0, 1000.0, 800.0);

    let state = evaluate_window_state(
        limits,
        container,
        Rect::new(0.0, 0.0, 1000.0, 800.0),
        &LayoutConfig::default(),
    );

    assert_eq!(
        state,
        WindowTileState::Centered {
            frame: Rect::new(230.0, 200.0, 740.0, 600.0),
            container_rect: container,
        }
    );
    assert_eq!(container.size, crate::Size::new(1000.0, 800.0));
}

#[test]
fn a_refused_write_reports_an_error_with_the_title_private() {
    let id = WindowId(5_300_001);
    let title = "Untitled — secret document";
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.state.borrow_mut().reject_writes = true;
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&id)
        .unwrap()
        .title = Some(title.into());
    let mut memory = LayoutMemory::default();

    let report = run(&mut fixture, &mut memory);

    let events = fixture.diagnostics.events.borrow();
    let error = events
        .iter()
        .find(|event| event.level == DiagnosticLevel::Error)
        .unwrap();
    assert_eq!(error.message, "window write refused");
    assert_eq!(
        error.fields.get("window").map(String::as_str),
        Some("5300001")
    );
    assert!(error.fields.contains_key("reason"));
    assert_eq!(
        error.private_fields.get("title").map(String::as_str),
        Some(title)
    );
    assert!(!error.fields.contains_key("title"));
    assert!(matches!(
        report.window_results[0].status,
        LayoutWindowStatus::Rejected {
            reason: LayoutWindowReason::WriteRefused,
            ..
        }
    ));
}

#[test]
fn a_write_is_one_request_without_a_readback() {
    let id = WindowId(5_300_201);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();

    let report = run(&mut fixture, &mut memory);

    assert_eq!(report.writes, 1);
    let events = fixture.state.borrow().events.clone();
    let geometry = events
        .iter()
        .filter(|event| event.starts_with("read:") || event.starts_with("write:"))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        geometry,
        vec![
            format!("read:frame:{}", id.0),
            format!("read:limits:{}", id.0),
            format!("write:{}", id.0),
        ],
        "a pass reads the live frame once per leaf before the write and never reads it back"
    );
}

#[test]
fn a_refused_write_is_reported_and_the_pass_keeps_writing_the_rest() {
    let (refused, accepted) = (WindowId(5_300_202), WindowId(5_300_203));
    let mut fixture = fixture_for(&[refused, accepted], WindowLimits::unconstrained());
    fixture.state.borrow_mut().rejected_window = Some(refused);
    let mut memory = LayoutMemory::default();

    let report = run(&mut fixture, &mut memory);

    assert_eq!(report.written_windows, vec![refused, accepted]);
    assert_eq!(report.accepted_windows, vec![accepted]);
    assert_eq!(report.errors, 1);
    let events = fixture.diagnostics.events.borrow();
    let refusal = events
        .iter()
        .find(|event| event.message == "window write refused")
        .expect("a refused write stays visible");
    assert_eq!(
        refusal.fields.get("window").map(String::as_str),
        Some("5300202")
    );
    drop(events);
    assert_eq!(
        fixture.state.borrow().windows[&refused].frame,
        Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
        "the refusing application keeps its own frame"
    );

    fixture.state.borrow_mut().rejected_window = None;
    let report = run(&mut fixture, &mut memory);

    assert_eq!(report.written_windows, vec![refused]);
    assert!(
        fixture
            .diagnostics
            .events
            .borrow()
            .iter()
            .any(|event| event.message == "window frame not as requested on consecutive passes"),
        "the next pass observes the refused frame instead of a same-pass confirmation"
    );
    assert_eq!(
        fixture.state.borrow().windows[&refused].frame,
        Some(Rect::new(12.0, 12.0, 482.0, 776.0))
    );
}

#[test]
fn a_clamped_within_tolerance_width_converges_without_rewriting() {
    let id = WindowId(5_300_002);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    // Container width 976; a 978pt readback differs by exactly SIZE_TOLERANCE.
    fixture.state.borrow_mut().clamped_width = Some(978.0);
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);

    let report = run(&mut fixture, &mut memory);

    assert_eq!(fixture.state.borrow().writes.len(), 1);
    assert_eq!(report.skipped, 1);
}

#[test]
fn a_fixed_size_window_near_its_minimum_stays_real_and_centers_at_the_minimum() {
    let limits = WindowLimits {
        min_width: Some(360.0),
        min_height: Some(240.0),
        max_width: Some(360.0),
        max_height: None,
        min_width_known: true,
        min_height_known: true,
        max_width_known: true,
        max_height_known: true,
    };
    let container = Rect::new(100.0, 100.0, 352.5, 443.0);

    let state = evaluate_window_state(
        limits,
        container,
        Rect::new(0.0, 0.0, 1000.0, 800.0),
        &LayoutConfig::default(),
    );

    assert_eq!(
        state,
        WindowTileState::Centered {
            frame: Rect::new(96.25, 100.0, 360.0, 443.0),
            container_rect: container,
        }
    );
}

#[test]
fn an_unreadable_frame_is_retried_on_every_pass() {
    let id = WindowId(5_300_004);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.state.borrow_mut().unreadable_frame = true;
    let mut memory = LayoutMemory::default();

    let reports = (0..4)
        .map(|_| run(&mut fixture, &mut memory))
        .collect::<Vec<_>>();

    assert!(reports.iter().all(|report| report.writes == 1));
    assert_eq!(fixture.state.borrow().writes.len(), 4);
    let events = fixture.diagnostics.events.borrow();
    let count = events
        .iter()
        .filter(|event| event.message == "window frame unreadable on consecutive passes")
        .count();
    assert_eq!(
        count, 3,
        "every pass after the initial write retries: {events:?}"
    );
}

#[test]
fn a_frame_mismatch_reports_the_retry_context() {
    let id = WindowId(5_300_012);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.state.borrow_mut().clamped_width = Some(930.0);
    let mut memory = LayoutMemory::default();

    for _ in 0..4 {
        run(&mut fixture, &mut memory);
    }

    let events = fixture.diagnostics.events.borrow();
    let mismatches = events
        .iter()
        .filter(|event| event.message == "window frame not as requested on consecutive passes")
        .collect::<Vec<_>>();
    let mismatch = mismatches
        .first()
        .copied()
        .expect("the second pass reports the persistent mismatch");
    assert_eq!(
        mismatch.fields.get("expectedFrame").map(String::as_str),
        Some("12.0,12.0,976.0,776.0")
    );
    assert_eq!(
        mismatch.fields.get("actualFrame").map(String::as_str),
        Some("12.0,12.0,930.0,776.0")
    );
    assert_eq!(
        mismatch.fields.get("sizeLimits").map(String::as_str),
        Some("min:nonexnone,max:nonexnone")
    );
    assert_eq!(
        mismatches
            .iter()
            .map(|event| event.fields.get("retryStreak").map(String::as_str))
            .collect::<Vec<_>>(),
        vec![Some("1"), Some("2"), Some("3")]
    );
    assert_eq!(
        mismatch.fields.get("giveUpReason").map(String::as_str),
        Some("none")
    );
    assert_eq!(
        mismatch.fields.get("retryDecision").map(String::as_str),
        Some("retry")
    );
}

#[test]
fn a_frame_mismatch_does_not_invent_limits_when_the_read_failed() {
    let id = WindowId(5_300_013);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.state.borrow_mut().clamped_width = Some(930.0);
    fixture.state.borrow_mut().unreadable_limits = true;
    let mut memory = LayoutMemory::default();

    run(&mut fixture, &mut memory);
    run(&mut fixture, &mut memory);

    let events = fixture.diagnostics.events.borrow();
    let mismatch = events
        .iter()
        .find(|event| event.message == "window frame not as requested on consecutive passes")
        .expect("the second pass reports the persistent mismatch");
    assert_eq!(
        mismatch.fields.get("sizeLimits").map(String::as_str),
        Some("unreadable")
    );
}

// The compositor cross-check (diag-131b Fix A): a window this engine wrote
// and the AX snapshot already claims in place is exactly the window whose
// write the application may have silently refused — the snapshot echoes the
// requested frame the moment the write is accepted, whether or not the
// window moved. The tests below judge that echo by the WindowServer frame.
