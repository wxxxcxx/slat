use super::support::{
    DesktopState, FakeDesktop, FakeWriter, Fixture, RecordingDiagnostics, RecordingStandIns,
    RecordingTransitionPolicy, fixture, fixture_for, live_window, run,
};
use super::transition_support::{
    ScriptedPresentation, animated, command_pass, hand_preview, interactive_entry,
    interactive_preview, write_entry,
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

/// A settled landing under the transition directive covers and parks each
/// changed on-screen window once, defers its write to the timeline's
/// landing, and reports the `TransitionBegin`s — the write sink and the
/// presentation sink split over the same diff (ADR-0041, ticket 02).
#[test]
fn transition_landing_covers_and_parks_changed_windows_without_writing_them() {
    let ids = [WindowId(5_200_070), WindowId(5_200_071)];
    let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);

    let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
        panic!("dwindle root is a split");
    };
    let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
    // The pre-swap live frames: what the timeline's `from` must be.
    let before: HashMap<_, _> = fixture
        .state
        .borrow()
        .windows
        .iter()
        .filter_map(|(window_id, live)| live.frame.map(|frame| (*window_id, frame)))
        .collect();
    fixture
        .tree
        .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);
    let preview = preview_settled_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.desktop,
        &fixture.diagnostics,
        &mut memory,
        &OnScreenTransitionPolicy::new(),
        Instant::now(),
    );
    assert_eq!(
        preview.entries.iter().filter(|entry| entry.changed).count(),
        2,
        "a ratio change moves both leaves of the split"
    );
    let targets: HashMap<_, _> = preview
        .entries
        .iter()
        .map(|entry| (entry.window_id, entry.effect.frame()))
        .collect();

    let (report, begins) = apply_settled_preview_with_transitions(
        preview,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&BTreeMap::new()),
        command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
    );

    assert_eq!(begins.len(), 2, "every changed window starts a timeline");
    for begin in &begins {
        assert_eq!(begin.from, before[&begin.window_id]);
        assert_eq!(begin.effect.frame(), targets[&begin.window_id]);
        let park_at = calculate_offscreen_rect(
            begin.from.size,
            fixture.screen,
            fixture.tree.config.offscreen_corner,
        );
        assert!(
            fixture
                .state
                .borrow()
                .writes
                .contains(&(begin.window_id, park_at)),
            "the real window parks once at the offscreen anchor"
        );
        assert!(
            fixture
                .standins
                .presentations
                .borrow()
                .iter()
                .any(|(window_id, rect, _)| *window_id == begin.window_id && *rect == begin.from),
            "the cover presents the window's live rect first"
        );
    }
    let targets: Vec<_> = begins
        .iter()
        .map(|begin| (begin.window_id, begin.effect.frame()))
        .collect();
    for (window_id, target) in targets {
        assert!(
            !fixture.state.borrow().writes.contains(&(window_id, target)),
            "the landing defers the real write to the finished timeline"
        );
    }
    assert_eq!(report.writes, 0, "no real-window target writes this pass");
    assert!(
        !memory.last_applied.contains_key(&WindowId(5_200_070))
            || memory.last_applied[&WindowId(5_200_070)].frame() == before[&WindowId(5_200_070)],
        "the remembered effect stays the pre-swap one until the landing"
    );
}

/// With the transition switch off, the same landing writes instantly —
/// off is a real off, not a downgrade to the app-side animation.
#[test]
fn a_disabled_directive_writes_every_changed_window_instantly() {
    let ids = [WindowId(5_200_080), WindowId(5_200_081)];
    let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);
    let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
        panic!("dwindle root is a split");
    };
    let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
    fixture
        .tree
        .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);
    let preview = preview_settled_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.desktop,
        &fixture.diagnostics,
        &mut memory,
        &OnScreenTransitionPolicy::new(),
        Instant::now(),
    );

    let (report, begins) = apply_settled_preview_with_transitions(
        preview,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut InstantPresentation,
        command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
    );

    assert!(begins.is_empty());
    assert_eq!(report.writes, 2);
    for entry in report
        .window_results
        .iter()
        .filter(|result| matches!(result.status, LayoutWindowStatus::Written(_)))
    {
        let target = memory.last_applied[&entry.window_id].frame();
        assert!(
            fixture
                .state
                .borrow()
                .writes
                .contains(&(entry.window_id, target)),
            "the real window is written to its new target"
        );
    }
}
/// ADR-0042 decision 3, as a structural fact: the instant presentation's
/// module must not name any transition-machinery type — closing the
/// switch makes the animation path type-unreachable, not merely empty.
#[test]
fn the_instant_presentation_module_carries_no_transition_knowledge() {
    let source = include_str!("../../layout_presentation.rs");
    assert!(
        !source.to_lowercase().contains("transition"),
        "the instant presentation module must not reference transition types"
    );
}

/// A window already animating toward the same target is held: no write,
/// no second park, no second begin.
#[test]
fn a_held_window_is_left_to_its_running_timeline() {
    let id = WindowId(5_200_090);
    let from = Rect::new(0.0, 0.0, 100.0, 100.0);
    let target = Rect::new(200.0, 0.0, 100.0, 100.0);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    let active = BTreeMap::from([(
        id,
        crate::layout::TransitionHold {
            current_rect: Rect::new(150.0, 0.0, 100.0, 100.0),
            target,
        },
    )]);

    let (report, begins) = apply_settled_preview_with_transitions(
        hand_preview(vec![write_entry(id, Some(from), target)]),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&active),
        command_pass(screen, OffscreenCorner::BottomRight),
    );

    assert!(begins.is_empty());
    assert_eq!(report.writes, 0);
    assert_eq!(report.skipped, 1);
    assert!(fixture.state.borrow().writes.is_empty());
}

/// A running window whose target moved re-begins from the stand-in's
/// current rect without parking again — the real window is already
/// offscreen (the scheduler redirects that re-begin from its current
/// progress over half the duration; ticket 03).
#[test]
fn a_moved_target_rebegins_from_the_hold_rect_without_reparking() {
    let id = WindowId(5_200_091);
    let from = Rect::new(0.0, 0.0, 100.0, 100.0);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    let current = Rect::new(150.0, 0.0, 100.0, 100.0);
    let active = BTreeMap::from([(
        id,
        crate::layout::TransitionHold {
            current_rect: current,
            target: Rect::new(200.0, 0.0, 100.0, 100.0),
        },
    )]);

    let (_, begins) = apply_settled_preview_with_transitions(
        hand_preview(vec![write_entry(
            id,
            Some(from),
            Rect::new(300.0, 0.0, 100.0, 100.0),
        )]),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&active),
        command_pass(screen, OffscreenCorner::BottomRight),
    );

    assert_eq!(begins.len(), 1);
    assert_eq!(begins[0].from, current);
    assert!(fixture.state.borrow().writes.is_empty(), "no re-park");
}

/// An off-screen endpoint is never a tween: the window writes instantly
/// through the ordinary park/place semantics.
#[test]
fn an_off_screen_target_writes_instantly_under_the_directive() {
    let id = WindowId(5_200_092);
    let from = Rect::new(0.0, 0.0, 100.0, 100.0);
    let off_screen = Rect::new(5000.0, 0.0, 100.0, 100.0);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();

    let (_, begins) = apply_settled_preview_with_transitions(
        hand_preview(vec![write_entry(id, Some(from), off_screen)]),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&BTreeMap::new()),
        command_pass(screen, OffscreenCorner::BottomRight),
    );

    assert!(begins.is_empty());
    assert_eq!(fixture.state.borrow().writes, vec![(id, off_screen)]);
    assert!(memory.last_applied.contains_key(&id));
}

/// A refused park keeps the cover where it is and reports the refusal;
/// no timeline starts and the reconcile converges the container.
#[test]
fn a_refused_park_reports_and_starts_no_timeline() {
    let id = WindowId(5_200_093);
    let from = Rect::new(0.0, 0.0, 100.0, 100.0);
    let target = Rect::new(200.0, 0.0, 100.0, 100.0);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    fixture.state.borrow_mut().reject_writes = true;

    let (report, begins) = apply_settled_preview_with_transitions(
        hand_preview(vec![write_entry(id, Some(from), target)]),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&BTreeMap::new()),
        command_pass(screen, OffscreenCorner::BottomRight),
    );

    assert!(begins.is_empty());
    assert_eq!(report.errors, 1);
    assert!(
        fixture
            .diagnostics
            .events
            .borrow()
            .iter()
            .any(|event| event.message == "transition park write refused"),
        "the park refusal must be diagnosed, never silent"
    );
    assert!(
        fixture
            .standins
            .presentations
            .borrow()
            .iter()
            .any(|(window_id, rect, _)| *window_id == id && *rect == from),
        "the cover stays over the window it failed to park"
    );
    assert!(!memory.last_applied.contains_key(&id));
}
