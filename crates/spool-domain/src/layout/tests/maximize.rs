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
fn maximize_target_rect_insets_all_four_sides_without_negative_sizes() {
    // A primary display: 1920x1080 inset by the default 6pt ring.
    assert_eq!(
        maximize_target_rect(Rect::new(0.0, 0.0, 1920.0, 1080.0), 6.0),
        Rect::new(6.0, 6.0, 1908.0, 1068.0)
    );
    // A secondary display left of and above the main one keeps its
    // negative origin; every side still moves inward.
    assert_eq!(
        maximize_target_rect(Rect::new(-1920.0, -200.0, 1920.0, 1080.0), 6.0),
        Rect::new(-1914.0, -194.0, 1908.0, 1068.0)
    );
    // A ring of zero reproduces the old full-visible-frame target.
    let visible = Rect::new(0.0, 25.0, 1000.0, 750.0);
    assert_eq!(maximize_target_rect(visible, 0.0), visible);
    // An extremely narrow display clamps the inset per axis instead of
    // producing a negative width or height.
    assert_eq!(
        maximize_target_rect(Rect::new(10.0, 20.0, 8.0, 4.0), 6.0),
        Rect::new(14.0, 22.0, 0.0, 0.0)
    );
    // A ring larger than the display collapses to a zero-size rect centred
    // on the visible frame.
    assert_eq!(
        maximize_target_rect(Rect::new(0.0, 0.0, 100.0, 80.0), 1000.0),
        Rect::new(50.0, 40.0, 0.0, 0.0)
    );
    // A negative ring is not a wider target.
    assert_eq!(
        maximize_target_rect(visible, -6.0),
        maximize_target_rect(visible, 0.0)
    );
}

#[test]
fn maximize_layout_insets_the_target_by_the_space_padding_ring() {
    let ids = [WindowId(5_400_020), WindowId(5_400_021)];
    let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
    fixture.tree = ContainerTree::new(LayoutConfig {
        space_padding: LayoutPadding {
            top: 6.0,
            bottom: 6.0,
            left: 6.0,
            right: 6.0,
        },
        offscreen_corner: crate::OffscreenCorner::BottomRight,
        ..LayoutConfig::default()
    });
    fixture.tree.insert_dwindle(&ids, fixture.screen);
    let mut memory = LayoutMemory::default();
    let screen = Rect::new(0.0, 25.0, 1000.0, 750.0);
    fixture.screen = screen;
    fixture.state.borrow_mut().events.clear();
    let mut parked_return_frames = BTreeMap::new();

    apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &ids,
            target: ids[0],
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );

    let target = Rect::new(6.0, 31.0, 988.0, 738.0);
    assert_eq!(fixture.state.borrow().windows[&ids[0]].frame, Some(target));
    assert_eq!(target, maximize_target_rect(screen, 6.0));
    // Parking, the visibility check and the returned frames still use the
    // un-inset screen bounds.
    let other_size = fixture.state.borrow().windows[&ids[1]]
        .frame
        .expect("other window had a frame")
        .size;
    assert_eq!(
        fixture.state.borrow().windows[&ids[1]].frame,
        Some(crate::layout::calculate_offscreen_rect(
            other_size,
            screen,
            crate::OffscreenCorner::BottomRight,
        ))
    );
    assert_eq!(
        parked_return_frames.get(&ids[1]).copied(),
        Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
        "the parked window keeps its pre-maximize frame for exit"
    );
}

#[test]
fn maximize_layout_places_the_target_on_the_visible_frame_and_parks_others_at_the_configured_corner()
 {
    let ids = [WindowId(5_400_001), WindowId(5_400_002)];
    let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
    fixture.tree = ContainerTree::new(LayoutConfig {
        space_padding: LayoutPadding {
            top: 0.0,
            bottom: 0.0,
            left: 0.0,
            right: 0.0,
        },
        offscreen_corner: crate::OffscreenCorner::BottomRight,
        ..LayoutConfig::default()
    });
    fixture.tree.insert_dwindle(&ids, fixture.screen);
    let mut memory = LayoutMemory::default();
    let screen = Rect::new(0.0, 25.0, 1000.0, 750.0);
    fixture.screen = screen;
    fixture.state.borrow_mut().events.clear();
    let mut parked_return_frames = BTreeMap::new();

    let report = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &ids,
            target: ids[0],
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );

    assert_eq!(fixture.state.borrow().windows[&ids[0]].frame, Some(screen));
    let other_size = fixture.state.borrow().windows[&ids[1]]
        .frame
        .expect("other window had a frame")
        .size;
    let expected_park = crate::layout::calculate_offscreen_rect(
        other_size,
        screen,
        crate::OffscreenCorner::BottomRight,
    );
    assert_eq!(
        fixture.state.borrow().windows[&ids[1]].frame,
        Some(expected_park)
    );
    assert_eq!(report.writes, 2);
    assert!(
        report
            .window_results
            .iter()
            .all(|result| result.transition.kind == TransitionKind::Instant)
    );
    let events = fixture.state.borrow().events.clone();
    let target = events
        .iter()
        .position(|event| event == "write:5400001")
        .expect("maximize target written first");
    let park = events
        .iter()
        .position(|event| event == "write:5400002")
        .expect("non-target parked");
    assert!(
        target < park,
        "target owns visible frame before parking others: {events:?}"
    );
    assert_eq!(
        parked_return_frames.get(&ids[1]).copied(),
        Some(Rect::new(500.0, 400.0, 640.0, 480.0)),
        "the parked window keeps its pre-maximize frame for exit"
    );
}

#[test]
fn maximize_layout_retries_a_refused_target_without_reading_back() {
    let id = WindowId(5_400_003);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    let screen = Rect::new(0.0, 25.0, 1000.0, 750.0);
    fixture.screen = screen;
    fixture.state.borrow_mut().rejected_window = Some(id);
    let mut parked_return_frames = BTreeMap::new();

    let first = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );
    assert_eq!(first.writes, 1);
    assert_eq!(first.errors, 1);
    fixture.state.borrow_mut().rejected_window = None;
    fixture.state.borrow_mut().events.clear();

    let second = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &[id],
            target: id,
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );

    assert_eq!(second.writes, 1);
    assert!(second.accepted_windows.contains(&id));
    assert!(
        fixture
            .state
            .borrow()
            .events
            .iter()
            .all(|event| event != "read:frame:5400003"),
        "maximize retry uses the recorded effect, not a frame readback"
    );
}

#[test]
fn maximize_layout_leaves_a_dialog_and_open_panel_visible() {
    let ids = [
        WindowId(5_400_010),
        WindowId(5_400_011),
        WindowId(5_400_012),
    ];
    let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
    let dialog_frame = Rect::new(300.0, 200.0, 420.0, 180.0);
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&ids[1])
        .unwrap()
        .subrole = Some(["AX", "Dialog"].concat());
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&ids[1])
        .unwrap()
        .frame = Some(dialog_frame);
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&ids[2])
        .unwrap()
        .frame = Some(dialog_frame);
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&ids[2])
        .unwrap()
        .identifier = Some("save-panel".into());
    let screen = Rect::new(0.0, 25.0, 1000.0, 750.0);
    let mut memory = LayoutMemory::default();
    let mut parked_return_frames = BTreeMap::new();

    let report = apply_maximize_layout(
        crate::layout::MaximizeLayoutContext {
            window_ids: &ids,
            target: ids[0],
            screen_bounds: screen,
            config: &fixture.tree.config,
            desktop: &fixture.desktop,
            writer: &fixture.writer,
            diagnostics: &fixture.diagnostics,
            parked_return_frames: &mut parked_return_frames,
        },
        &mut memory,
        &mut fixture.standins,
    );

    assert_eq!(report.writes, 1, "only the target is written");
    assert_eq!(
        fixture.state.borrow().windows[&ids[1]].frame,
        Some(dialog_frame),
        "a dialog keeps its frame"
    );
    assert_eq!(
        fixture.state.borrow().windows[&ids[2]].frame,
        Some(dialog_frame),
        "an open/save panel keeps its frame even with a standard-window subrole"
    );
    for passed in [ids[1], ids[2]] {
        assert_eq!(
            report
                .window_results
                .iter()
                .find(|result| result.window_id == passed)
                .map(|result| result.status.clone()),
            Some(LayoutWindowStatus::Skipped(
                LayoutWindowReason::MaximizeWindowPassedThrough
            ))
        );
        assert!(
            !parked_return_frames.contains_key(&passed),
            "passed-through panels are not recorded as parked"
        );
    }
}
