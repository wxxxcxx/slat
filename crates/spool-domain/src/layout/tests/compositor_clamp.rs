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

/// After a write the application refused to apply, the AX snapshot echoes
/// the requested frame while the WindowServer still reports the old one:
/// the pass must not settle in place, must rewrite through the bounded
/// mismatch path, and must say so.
#[test]
fn a_written_window_the_window_server_refutes_is_not_settled_by_the_ax_echo() {
    let id = WindowId(5_300_018);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    let stuck = Rect::new(500.0, 400.0, 640.0, 480.0);

    run(&mut fixture, &mut memory);
    assert_eq!(
        fixture.state.borrow().windows[&id].frame,
        Some(Rect::new(12.0, 12.0, 976.0, 776.0)),
        "the write is accepted and the snapshot echoes it"
    );
    fixture
        .state
        .borrow_mut()
        .window_server_frames
        .insert(id, stuck);

    let report = run(&mut fixture, &mut memory);

    assert_eq!(
        report.writes, 1,
        "the echoed frame is not in place: the pass rewrites"
    );
    assert_eq!(report.skipped, 0, "not a SettleInPlace pass");
    assert!(report.clamped_windows.is_empty());
    let events = fixture.diagnostics.events.borrow();
    let mismatch = events
        .iter()
        .find(|event| event.message == "window frame not as requested on consecutive passes")
        .expect("the refused write is diagnosed, not swallowed");
    assert_eq!(
        mismatch.fields.get("expectedFrame").map(String::as_str),
        Some("12.0,12.0,976.0,776.0")
    );
    assert_eq!(
        mismatch.fields.get("actualFrame").map(String::as_str),
        Some("500.0,400.0,640.0,480.0"),
        "the diagnostic reports the compositor's frame, the one that contradicts"
    );
    assert_eq!(
        mismatch.fields.get("retryStreak").map(String::as_str),
        Some("1")
    );
}

/// A compositor frame that agrees with the write settles in place as
/// before — the effect-skip must not regress — and the confirmation
/// latches: one readable answer is all the pass asks for.
#[test]
fn a_window_server_frame_that_agrees_settles_in_place_and_is_asked_once() {
    let id = WindowId(5_300_019);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    let target = Rect::new(12.0, 12.0, 976.0, 776.0);

    run(&mut fixture, &mut memory);
    fixture
        .state
        .borrow_mut()
        .window_server_frames
        .insert(id, target);

    let first = run(&mut fixture, &mut memory);
    assert_eq!(first.writes, 0);
    assert_eq!(first.skipped, 1);
    assert_eq!(
        fixture.state.borrow().compositor_reads,
        1,
        "one written window is cross-checked once"
    );

    let second = run(&mut fixture, &mut memory);
    assert_eq!(second.writes, 0);
    assert_eq!(second.skipped, 1);
    assert_eq!(
        fixture.state.borrow().compositor_reads,
        1,
        "the agreeing answer settles the check until the next write"
    );
    assert!(
        !fixture
            .diagnostics
            .events
            .borrow()
            .iter()
            .any(|event| event.message.starts_with("window frame")),
        "an agreeing compositor never diagnoses a mismatch"
    );
}

/// An unreadable compositor frame is a missing fact, not a refusal and not
/// an agreement: the pass judges by the AX frame as before and asks again
/// on the next pass.
#[test]
fn an_unreadable_window_server_frame_keeps_the_accessibility_judgment() {
    let id = WindowId(5_300_020);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();

    run(&mut fixture, &mut memory);
    let first = run(&mut fixture, &mut memory);
    assert_eq!(first.writes, 0);
    assert_eq!(first.skipped, 1);
    assert_eq!(fixture.state.borrow().compositor_reads, 1);

    let second = run(&mut fixture, &mut memory);
    assert_eq!(second.writes, 0);
    assert_eq!(second.skipped, 1);
    assert_eq!(
        fixture.state.borrow().compositor_reads,
        2,
        "no answer is never remembered as agreement"
    );
    assert!(
        !fixture
            .diagnostics
            .events
            .borrow()
            .iter()
            .any(|event| event.message.starts_with("window frame")),
        "the AX judgment stands: no mismatch is reported"
    );
}

/// The echo the WindowServer keeps refuting is rewritten through the same
/// bound as any other mismatch, and the give-up is reported once.
#[test]
fn a_refuted_echo_is_rewritten_a_bounded_number_of_times() {
    let id = WindowId(5_300_021);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    let stuck = Rect::new(500.0, 400.0, 640.0, 480.0);

    run(&mut fixture, &mut memory);
    fixture
        .state
        .borrow_mut()
        .window_server_frames
        .insert(id, stuck);
    let reports = (0..9)
        .map(|_| run(&mut fixture, &mut memory))
        .collect::<Vec<_>>();

    assert_eq!(
        fixture.state.borrow().writes.len(),
        crate::layout::CLAMPED_RETRY_LIMIT,
        "the initial write plus three corrective rewrites, then nothing"
    );
    assert!(
        reports[crate::layout::CLAMPED_RETRY_LIMIT - 1..]
            .iter()
            .all(|report| report.writes == 0 && report.skipped == 1),
        "every pass after the bound leaves the clamped window alone"
    );

    let events = fixture.diagnostics.events.borrow();
    assert_eq!(
        events
            .iter()
            .filter(|event| event.message == "window frame not as requested on consecutive passes")
            .count(),
        crate::layout::CLAMPED_RETRY_LIMIT - 1
    );
    let terminals = events
        .iter()
        .filter(|event| event.message == "window frame stays clamped after repeated writes")
        .collect::<Vec<_>>();
    assert_eq!(
        terminals.len(),
        1,
        "the give-up is reported once, not on every later pass: {events:?}"
    );
    assert_eq!(
        terminals[0].fields.get("retryStreak").map(String::as_str),
        Some("4")
    );
    assert_eq!(
        terminals[0].fields.get("actualFrame").map(String::as_str),
        Some("500.0,400.0,640.0,480.0")
    );
    assert_eq!(
        terminals[0].fields.get("giveUpReason").map(String::as_str),
        Some("application-clamped")
    );
}

// Ticket 02 (ADR-0044 §4): the daemon arms a bounded tween exemption on
// the memory after an animation-intent write. While it runs, the
// compositor cross-check waits — the application is still tweening the
// frame toward the written target, so the compositor's intermediate
// frame must not be judged a mismatch. At expiry the check resumes and
// judges the settled frame through the existing bounded retry.

/// An exempt window is not cross-checked: the pass settles by the AX
/// echo exactly as if the compositor had agreed, and no compositor read
/// happens. At expiry the same refuting frame is judged: the check asks
/// once, the mismatch path rewrites, retry streak 1.
#[test]
fn a_tween_exemption_delays_the_compositor_cross_check_until_it_expires() {
    let id = WindowId(5_300_022);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    let stuck = Rect::new(500.0, 400.0, 640.0, 480.0);

    run(&mut fixture, &mut memory);
    memory.arm_tween_exemption(id, Instant::now() + LAYOUT_TRANSITION_ECHO_EXEMPTION);
    fixture
        .state
        .borrow_mut()
        .window_server_frames
        .insert(id, stuck);

    let exempt = run(&mut fixture, &mut memory);
    assert_eq!(
        exempt.writes, 0,
        "the tween is in flight: the refuting frame is not judged"
    );
    assert_eq!(
        exempt.skipped, 1,
        "the AX echo still settles the pass in place"
    );
    assert_eq!(
        fixture.state.borrow().compositor_reads,
        0,
        "the exempt window is not asked for the compositor's frame"
    );
    assert!(
        !fixture
            .diagnostics
            .events
            .borrow()
            .iter()
            .any(|event| event.message.starts_with("window frame")),
        "a mid-tween frame never diagnoses a mismatch"
    );

    // Expiry: the deadline passes, the check resumes and judges the
    // settled frame — the existing bounded retry converges from here.
    memory.arm_tween_exemption(id, Instant::now() - Duration::from_millis(1));
    let expired = run(&mut fixture, &mut memory);
    assert_eq!(
        expired.writes, 1,
        "the settled frame contradicts the write: the bounded retry rewrites"
    );
    assert_eq!(
        fixture.state.borrow().compositor_reads,
        1,
        "the resumed check asks the compositor once"
    );
    let events = fixture.diagnostics.events.borrow();
    let mismatch = events
        .iter()
        .find(|event| event.message == "window frame not as requested on consecutive passes")
        .expect("expiry judges the frame the tween left behind");
    assert_eq!(
        mismatch.fields.get("retryStreak").map(String::as_str),
        Some("1")
    );
}

/// The exemption delays the compositor judgment, never a needed write: a
/// window whose AX frame genuinely differs from the target is written
/// while exempt, and the fresh write supersedes the old deadline.
#[test]
fn a_tween_exemption_never_blocks_a_needed_write() {
    let id = WindowId(5_300_023);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    let displaced = Rect::new(480.0, 380.0, 600.0, 450.0);

    run(&mut fixture, &mut memory);
    memory.arm_tween_exemption(id, Instant::now() + LAYOUT_TRANSITION_ECHO_EXEMPTION);
    // The AX frame itself moved: this is a real change, exempt or not.
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&id)
        .expect("the fixture tracks the window")
        .frame = Some(displaced);

    let report = run(&mut fixture, &mut memory);
    assert_eq!(
        report.writes, 1,
        "the exemption delays the cross-check, not the write"
    );
}

/// The cross-check distrusts only this engine's own echo: a window found
/// already at its target that nobody wrote is judged by the AX frame and
/// never asked for the compositor's.
#[test]
fn an_unwritten_window_is_never_judged_by_the_window_server_frame() {
    let id = WindowId(5_300_022);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let target = fixture.tree.compute_layout(fixture.screen)[&fixture.tree.all_leaves()[0].0];
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&id)
        .unwrap()
        .frame = Some(target);
    fixture
        .state
        .borrow_mut()
        .window_server_frames
        .insert(id, Rect::new(500.0, 400.0, 640.0, 480.0));
    let mut memory = LayoutMemory::default();

    let report = run(&mut fixture, &mut memory);

    assert_eq!(report.writes, 0);
    assert_eq!(report.skipped, 1);
    assert_eq!(
        fixture.state.borrow().compositor_reads,
        0,
        "no write, no echo to distrust, no compositor read"
    );
}

#[test]
fn a_frame_that_never_matches_is_rewritten_a_bounded_number_of_times() {
    let id = WindowId(5_300_003);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.state.borrow_mut().clamped_width = Some(930.0);
    let mut memory = LayoutMemory::default();

    let reports = (0..10)
        .map(|_| run(&mut fixture, &mut memory))
        .collect::<Vec<_>>();

    assert_eq!(
        fixture.state.borrow().writes.len(),
        crate::layout::CLAMPED_RETRY_LIMIT,
        "the initial write plus three corrective rewrites, then nothing"
    );
    assert_eq!(
        reports
            .iter()
            .take(crate::layout::CLAMPED_RETRY_LIMIT)
            .filter(|report| report.writes == 1)
            .count(),
        crate::layout::CLAMPED_RETRY_LIMIT
    );
    assert!(
        reports[crate::layout::CLAMPED_RETRY_LIMIT..]
            .iter()
            .all(|report| report.writes == 0 && report.skipped == 1),
        "every pass after the bound leaves the clamped window alone"
    );

    let events = fixture.diagnostics.events.borrow();
    let retries = events
        .iter()
        .filter(|event| event.message == "window frame not as requested on consecutive passes")
        .count();
    assert_eq!(retries, crate::layout::CLAMPED_RETRY_LIMIT - 1);
    let terminals = events
        .iter()
        .filter(|event| event.message == "window frame stays clamped after repeated writes")
        .collect::<Vec<_>>();
    assert_eq!(
        terminals.len(),
        1,
        "the give-up is reported once, not on every later pass: {events:?}"
    );
    let terminal = terminals[0];
    assert_eq!(
        terminal.fields.get("retryStreak").map(String::as_str),
        Some("4")
    );
    assert_eq!(
        terminal.fields.get("giveUpReason").map(String::as_str),
        Some("application-clamped")
    );
    assert_eq!(
        terminal.fields.get("retryDecision").map(String::as_str),
        Some("stop")
    );
    assert_eq!(
        terminal.fields.get("expectedFrame").map(String::as_str),
        Some("12.0,12.0,976.0,776.0")
    );
    assert_eq!(
        terminal.fields.get("actualFrame").map(String::as_str),
        Some("12.0,12.0,930.0,776.0")
    );
}

#[test]
fn a_mismatch_that_lands_on_the_next_write_stops_without_a_terminal_report() {
    let id = WindowId(5_300_014);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.state.borrow_mut().clamped_width = Some(930.0);
    let mut memory = LayoutMemory::default();

    run(&mut fixture, &mut memory);
    fixture.state.borrow_mut().clamped_width = None;
    let second = run(&mut fixture, &mut memory);

    assert_eq!(second.writes, 1);
    assert!(second.clamped_windows.is_empty());
    let third = run(&mut fixture, &mut memory);
    assert_eq!(third.writes, 0, "a landed second write stops the episode");

    let events = fixture.diagnostics.events.borrow();
    assert_eq!(
        events
            .iter()
            .filter(|event| event.message == "window frame not as requested on consecutive passes")
            .count(),
        1
    );
    assert!(
        !events
            .iter()
            .any(|event| event.message == "window frame stays clamped after repeated writes"),
        "one retry is progress, not a clamp: {events:?}"
    );
}
