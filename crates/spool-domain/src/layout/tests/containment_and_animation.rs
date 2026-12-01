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
fn rectangle_tolerance_counts_the_exact_boundary_as_equal() {
    let expected = Rect::new(10.0, 20.0, 300.0, 400.0);

    assert!(rectangles_within_tolerance(expected, expected));
    assert!(
        rectangles_within_tolerance(expected, Rect::new(11.0, 19.0, 302.0, 398.0)),
        "1pt of origin drift and exactly 2pt of size drift is consistent"
    );
    assert!(!rectangles_within_tolerance(
        expected,
        Rect::new(11.5, 20.0, 300.0, 400.0)
    ));
    assert!(!rectangles_within_tolerance(
        expected,
        Rect::new(10.0, 20.0, 302.5, 400.0)
    ));
    assert!(!rectangles_within_tolerance(
        expected,
        Rect::new(10.0, 20.0, 300.0, 402.5)
    ));
}

/// macOS 27 never reports `AXMinSize` / `AXMaxSize`, so most windows carry
/// unknown constraints. This locks the fallback this crate already had and
/// that the probe-once change deliberately does not alter:
///
/// - an unknown minimum projects from the live frame, so a container
///   smaller than the window still becomes a Snapshot Proxy (the window is
///   not assumed to shrink);
/// - an unknown maximum is unbounded for this pass only, so a large
///   container keeps the real window.
#[test]
fn unknown_limits_keep_the_live_frame_projection_and_stay_unbounded() {
    use crate::layout::evaluate_window_state_with_frame;
    use crate::{Size, WindowLimits};

    let config = LayoutConfig::default();
    let screen = Rect::new(0.0, 0.0, 1920.0, 1080.0);

    // Unknown minimum, live frame wider than the slot: the window would
    // have to shrink below its current size, so it is parked as a proxy.
    let parked = evaluate_window_state_with_frame(
        WindowLimits::unknown(),
        Some(Rect::new(0.0, 0.0, 900.0, 600.0)),
        Rect::new(0.0, 0.0, 400.0, 600.0),
        screen,
        &config,
    );
    assert!(
        matches!(parked, WindowTileState::SnapshotProxy { .. }),
        "an unknown minimum must not assume the window can shrink: {parked:?}"
    );

    // Unknown minimum, live frame fits: nothing is parked.
    let normal = evaluate_window_state_with_frame(
        WindowLimits::unknown(),
        Some(Rect::new(0.0, 0.0, 400.0, 600.0)),
        Rect::new(0.0, 0.0, 400.0, 600.0),
        screen,
        &config,
    );
    assert!(matches!(normal, WindowTileState::Normal { .. }));

    // Unknown maximum: a container larger than any plausible bound is not
    // rejected, because the pass treats the maximum as unbounded.
    let unbounded = evaluate_window_state_with_frame(
        WindowLimits {
            min_width: None,
            min_height: None,
            max_width: None,
            max_height: None,
            min_width_known: true,
            min_height_known: true,
            max_width_known: false,
            max_height_known: false,
        },
        Some(Rect::new(0.0, 0.0, 400.0, 600.0)),
        Rect::new(0.0, 0.0, 1900.0, 1000.0),
        screen,
        &config,
    );
    assert!(
        matches!(unbounded, WindowTileState::Normal { .. }),
        "an unknown maximum is unbounded for this pass: {unbounded:?}"
    );

    // Sanity: a known finite maximum still clamps.
    let clamped = evaluate_window_state(
        WindowLimits::from_sizes(None, Some(Size::new(800.0, 600.0))),
        Rect::new(0.0, 0.0, 1900.0, 1000.0),
        screen,
        &config,
    );
    assert!(!matches!(clamped, WindowTileState::Normal { .. }));
}
/// Ticket 08 retired the application's own animation for the tiled path:
/// an on-screen real→real move is instant even with `windowFrameAnimation`
/// on. Park and proxy→real legs never animate either.
#[test]
fn tiled_on_screen_writes_stay_instant_even_with_the_app_side_switch_on() {
    let id = WindowId(5_400_001);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    fixture.tree.config.window_frame_animation = true;
    // The fixture's default live frame overhangs the display; put it fully
    // on-screen so this is a genuinely real→real on-screen move.
    fixture
        .state
        .borrow_mut()
        .windows
        .get_mut(&id)
        .unwrap()
        .frame = Some(Rect::new(100.0, 100.0, 300.0, 200.0));
    let mut memory = LayoutMemory::default();

    let on_screen = run(&mut fixture, &mut memory);
    assert_eq!(
        on_screen.window_results[0].transition.kind,
        TransitionKind::Instant
    );
    assert_eq!(fixture.state.borrow().animated_writes.len(), 0);
    assert!(
        !fixture
            .state
            .borrow()
            .events
            .iter()
            .any(|event| event.starts_with("animated-write:"))
    );

    // A display change that keeps both endpoints on-screen stays instant
    // too: the tiled path never consults the app-side switch.
    fixture.screen = Rect::new(0.0, 0.0, 1200.0, 900.0);
    fixture.tree = ContainerTree::new(LayoutConfig {
        window_frame_animation: true,
        ..LayoutConfig::default()
    });
    fixture.tree.insert_dwindle(&[id], fixture.screen);
    fixture.state.borrow_mut().events.clear();
    let moved = run(&mut fixture, &mut memory);
    assert_eq!(
        moved.window_results[0].transition.kind,
        TransitionKind::Instant
    );
    assert_eq!(fixture.state.borrow().animated_writes.len(), 0);

    // With the switch off the same on-screen change is instant as well.
    fixture.tree.config.window_frame_animation = false;
    fixture.state.borrow_mut().events.clear();
    fixture.screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    fixture.tree = ContainerTree::new(LayoutConfig {
        window_frame_animation: false,
        ..LayoutConfig::default()
    });
    fixture.tree.insert_dwindle(&[id], fixture.screen);
    let instant = run(&mut fixture, &mut memory);
    assert_eq!(
        instant.window_results[0].transition.kind,
        TransitionKind::Instant
    );
    assert_eq!(fixture.state.borrow().animated_writes.len(), 0);
}

/// A park (real→off-screen) and a proxy→real reveal stay instant even with
/// the animation switch on. The historical no-flash contract is red line.
#[test]
fn park_and_proxy_reveal_stay_instant_with_animation_enabled() {
    let id = WindowId(5_400_002);
    let mut fixture = fixture(
        id,
        WindowLimits {
            min_width: Some(1500.0),
            min_height: Some(1200.0),
            ..WindowLimits::unconstrained()
        },
    );
    fixture.tree.config.window_frame_animation = true;
    let mut memory = LayoutMemory::default();

    run(&mut fixture, &mut memory);
    assert_eq!(
        fixture.state.borrow().animated_writes.len(),
        0,
        "parking an oversized window must not animate"
    );
    assert_eq!(fixture.state.borrow().writes.len(), 1);

    fixture
        .state
        .borrow_mut()
        .limits
        .insert(id, WindowLimits::unconstrained());
    let reveal = run(&mut fixture, &mut memory);
    assert_eq!(
        reveal.window_results[0].transition.kind,
        TransitionKind::Instant
    );
    assert_eq!(
        fixture.state.borrow().animated_writes.len(),
        0,
        "proxy→real restore must never animate"
    );
}
