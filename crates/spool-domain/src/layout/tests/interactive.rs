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
fn interactive_layout_uses_cached_limits_for_standin_transitions() {
    let id = WindowId(5_200_010);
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
    assert!(fixture.standins.presentations.borrow().is_empty());
    fixture.standins.dismissals.borrow_mut().clear();

    fixture.screen = Rect::new(0.0, 0.0, 500.0, 800.0);
    apply_interactive_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );
    assert!(matches!(
        fixture.standins.presentations.borrow().last(),
        Some((window_id, _, StandInContent::Snapshot(None))) if *window_id == id
    ));

    fixture.screen = initial_screen;
    fixture.state.borrow_mut().events.clear();
    apply_interactive_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );
    assert_eq!(fixture.standins.dismissals.borrow().as_slice(), &[id]);
    let events = fixture.state.borrow().events.clone();
    let place = events
        .iter()
        .position(|event| event == "write:5200010")
        .expect("interactive restore wrote the real window");
    let dismiss = events
        .iter()
        .position(|event| event == "standin:dismiss:5200010")
        .expect("interactive restore dismissed the stand-in");
    assert!(
        place < dismiss,
        "interactive reveal-first ordering: {events:?}"
    );
    assert_eq!(
        fixture.state.borrow().windows[&id].frame,
        Some(Rect::new(12.0, 12.0, 976.0, 776.0))
    );
}

#[test]
fn an_interactive_restore_refusal_keeps_the_standin() {
    let id = WindowId(5_200_012);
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
    fixture.standins.dismissals.borrow_mut().clear();
    fixture.state.borrow_mut().rejected_window = Some(id);

    fixture.screen = initial_screen;
    let report = apply_interactive_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );

    assert_eq!(report.errors, 1);
    assert!(fixture.standins.dismissals.borrow().is_empty());
}

#[test]
fn an_interactive_layout_refusal_is_not_an_accepted_write() {
    let id = WindowId(5_200_011);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);
    fixture.state.borrow_mut().rejected_window = Some(id);
    fixture.screen = Rect::new(0.0, 0.0, 500.0, 800.0);

    let report = apply_interactive_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );

    assert_eq!(report.written_windows, vec![id]);
    assert!(report.accepted_windows.is_empty());
    assert_eq!(report.errors, 1);
}

/// Ticket 08: the interactive landing (drag MouseUp, Slot Drag commit)
/// shares the tiled policy, so its preview transitions are instant even
/// when both endpoints are on-screen and `windowFrameAnimation` is on.
#[test]
fn an_interactive_preview_never_carries_application_animation() {
    let ids = [WindowId(5_200_050), WindowId(5_200_051)];
    let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
    fixture.tree.config.window_frame_animation = true;
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);

    let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
        panic!("dwindle root is a split");
    };
    let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
    fixture
        .tree
        .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);

    let policy = OnScreenTransitionPolicy::new();
    let preview = preview_interactive_layout(&fixture.tree, fixture.screen, &memory, &policy);
    assert!(!preview.entries.is_empty());
    assert!(
        preview
            .entries
            .iter()
            .all(|entry| entry.transition.kind == TransitionKind::Instant),
        "the interactive tiled path never asks the application to animate"
    );
}

/// The shared geometry pass must predict the landing exactly: same tree,
/// same cached constraints, so the drag preview's frames and the landing's
/// written frames agree window for window (follow-resize ticket 01).
#[test]
fn preview_traversal_matches_the_following_interactive_landing() {
    let ids = [
        WindowId(5_200_040),
        WindowId(5_200_041),
        WindowId(5_200_042),
    ];
    let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);

    // One drag tick: shift the root split's ratio like a handle drag does.
    let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
        panic!("dwindle root is a split");
    };
    let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
    fixture
        .tree
        .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);

    let policy = OnScreenTransitionPolicy::new();
    let memory_before = memory.clone();
    fixture.state.borrow_mut().events.clear();
    let preview = preview_interactive_layout(&fixture.tree, fixture.screen, &memory, &policy);

    // The preview is pure: no live reads, no writes, no presentations, and
    // the memory the landing will start from is untouched.
    assert!(
        fixture.state.borrow().events.is_empty(),
        "preview must not read live facts: {:?}",
        fixture.state.borrow().events
    );
    assert!(fixture.standins.presentations.borrow().is_empty());
    assert_eq!(memory, memory_before);

    assert!(!preview.entries.is_empty());
    let changed: Vec<_> = preview
        .entries
        .iter()
        .filter(|entry| entry.changed)
        .map(|entry| entry.window_id)
        .collect();
    assert!(
        !changed.is_empty(),
        "a ratio change must move at least one container"
    );

    let report = apply_interactive_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );

    assert_eq!(
        report.written_windows, changed,
        "landing writes the preview's changed set in tree order"
    );
    let writes = fixture.state.borrow().writes.clone();
    for entry in &preview.entries {
        if !entry.changed {
            assert!(!report.written_windows.contains(&entry.window_id));
            continue;
        }
        match entry.effect {
            LayoutEffect::PlaceRealWindow(frame) => assert!(
                writes.contains(&(entry.window_id, frame)),
                "landing must write the preview frame {frame:?} for {:?}; wrote {writes:?}",
                entry.window_id
            ),
            LayoutEffect::SnapshotProxy { proxy_rect, .. } => assert!(
                fixture.standins.presentations.borrow().iter().any(
                    |(window_id, rect, _)| *window_id == entry.window_id && *rect == proxy_rect
                ),
                "landing must present the preview proxy rect {proxy_rect:?} for {:?}",
                entry.window_id
            ),
            // A parked effect never starts an interactive pass: the
            // landing turns a remembered park back into a place.
            LayoutEffect::ParkedRealWindow { .. } => {
                panic!("interactive landing never parks off a cached preview")
            }
        }
        let status = &report
            .window_results
            .iter()
            .find(|result| result.window_id == entry.window_id)
            .unwrap()
            .status;
        assert_eq!(
            status,
            &LayoutWindowStatus::Written(if entry.had_previous {
                LayoutWindowReason::TargetChanged
            } else {
                LayoutWindowReason::InitialTarget
            })
        );
    }

    // After the landing converged, the same pass previews as unchanged and
    // the next landing writes nothing.
    let settled_preview =
        preview_interactive_layout(&fixture.tree, fixture.screen, &memory, &policy);
    assert!(settled_preview.entries.iter().all(|entry| !entry.changed));
    fixture.state.borrow_mut().writes.clear();
    let settled_report = apply_interactive_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
    );
    assert_eq!(settled_report.writes, 0);
    assert_eq!(settled_report.skipped, settled_preview.entries.len());
    assert!(fixture.state.borrow().writes.is_empty());
}

/// The settled and the interactive traversals share one geometry: for the
/// same layout change, both previews produce the same changed set in the
/// same tree order and the same target effect per window — the two-sinks
/// one-geometry guarantee generalized to the settled path (#117 ticket
/// 01). The settled traversal reads live facts (that read is its job), so
/// it runs first; it records no remembered effect, so the interactive
/// preview still diffs from the same memory state.
#[test]
fn settled_preview_matches_the_interactive_preview_for_the_same_layout_change() {
    let ids = [
        WindowId(5_200_070),
        WindowId(5_200_071),
        WindowId(5_200_072),
    ];
    let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);

    // One drag tick: shift the root split's ratio like a handle drag does.
    let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
        panic!("dwindle root is a split");
    };
    let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
    fixture
        .tree
        .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);

    let policy = OnScreenTransitionPolicy::new();
    let settled = preview_settled_layout(
        &fixture.tree,
        fixture.screen,
        &fixture.desktop,
        &fixture.diagnostics,
        &mut memory,
        &policy,
        Instant::now(),
    );
    let interactive = preview_interactive_layout(&fixture.tree, fixture.screen, &memory, &policy);

    assert_eq!(settled.entries.len(), interactive.entries.len());
    let settled_changed: Vec<_> = settled
        .entries
        .iter()
        .filter(|entry| entry.changed)
        .map(|entry| entry.window_id)
        .collect();
    let interactive_changed: Vec<_> = interactive
        .entries
        .iter()
        .filter(|entry| entry.changed)
        .map(|entry| entry.window_id)
        .collect();
    assert_eq!(
        settled_changed, interactive_changed,
        "the two traversals must agree on which windows moved"
    );
    assert!(
        !settled_changed.is_empty(),
        "a ratio change must move at least one container"
    );

    let interactive_effects: HashMap<_, _> = interactive
        .entries
        .iter()
        .map(|entry| (entry.window_id, entry.effect))
        .collect();
    for entry in &settled.entries {
        assert_eq!(
            interactive_effects.get(&entry.window_id),
            Some(&entry.effect),
            "settled and interactive previews must project the same target effect for {:?}",
            entry.window_id
        );
    }
}
