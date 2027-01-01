use super::support::{fixture, fixture_for, run};
use super::transition_support::{animated, command_pass, interactive_entry, interactive_preview};
use crate::legacy::layout::{
    LayoutEffect, LayoutMemory, apply_interactive_layout_with_presentation,
    apply_interactive_preview_with_transitions,
};
use crate::legacy::{InstantPresentation, LogicalWindowId, Rect, Size, WindowLimits};
use slat_core::ContainerNode;
use slat_core::OffscreenCorner;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The interactive landing with the presentation strategy (ticket 04):
/// a changed on-screen window is covered at its remembered frame, parks
/// once, and is handed over as a `PresentationBegin` — the Slot Drag
/// MouseUp commit's slide into the new slot — instead of being written.
#[test]
fn the_interactive_transition_landing_retargets_running_flights_and_defers_the_write() {
    let ids = [LogicalWindowId(5_200_110), LogicalWindowId(5_200_111)];
    let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);

    let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
        panic!("dwindle root is a split");
    };
    let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
    // The remembered pre-change frames: what the timeline's `from` must be.
    let before: HashMap<_, _> = fixture
        .state
        .borrow()
        .windows
        .iter()
        .filter_map(|(window_id, live)| live.frame.map(|frame| (*window_id, frame)))
        .collect();
    // One drag tick: shift the root split's ratio like a handle drag does.
    fixture
        .tree
        .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);

    let (report, begins) = apply_interactive_layout_with_presentation(
        &fixture.tree,
        command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        // Both windows already fly (their stand-ins show the pre-change
        // frames): the landing retargets each flight instead of parking.
        &mut animated(&BTreeMap::from_iter(
            before.iter().map(|(window_id, frame)| (*window_id, *frame)),
        )),
        &BTreeSet::new(),
        None,
    );

    assert_eq!(
        begins.len(),
        2,
        "every running flight retargets without parking again"
    );
    for begin in &begins {
        assert_eq!(begin.from, before[&begin.window_id]);
    }
    let targets: Vec<_> = begins
        .iter()
        .map(|begin| (begin.window_id, begin.to))
        .collect();
    for (window_id, target) in &targets {
        assert!(
            !fixture
                .state
                .borrow()
                .writes
                .contains(&(*window_id, *target)),
            "the landing defers the real write to the finished timeline"
        );
    }
    assert_eq!(report.writes, 0, "no real-window target writes this pass");
}

/// The interactive landing's follow hand-off: windows the pointer gesture
/// owns (its parked covers) are written through the caller's writer — a
/// follow-write landing in production — and never begin a second animation
/// on top of their follow covers (ADR-0040, decision 5).
#[test]
fn the_interactive_transition_landing_writes_follow_windows_through() {
    let ids = [LogicalWindowId(5_200_120), LogicalWindowId(5_200_121)];
    let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    run(&mut fixture, &mut memory);

    let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
        panic!("dwindle root is a split");
    };
    let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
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
    let write_through: BTreeSet<LogicalWindowId> = ids.iter().copied().collect();

    let (report, begins) = apply_interactive_layout_with_presentation(
        &fixture.tree,
        command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&BTreeMap::new()),
        &write_through,
        None,
    );

    assert!(begins.is_empty(), "a follow window never begins a timeline");
    assert_eq!(report.writes, 2, "the gesture's windows write through");
    let writes = fixture.state.borrow().writes.clone();
    for window_id in ids {
        let target = memory.applied(window_id).unwrap().frame();
        assert!(
            writes.contains(&(window_id, target)),
            "the follow window was written to its new target"
        );
        assert_ne!(
            target, before[&window_id],
            "the ratio change moved the follow window"
        );
    }
}

/// A window already animating retargets from the stand-in's current rect:
/// the interactive landing re-begins its timeline without parking again —
/// the real window is already offscreen — and the same target holds.
#[test]
fn the_interactive_transition_landing_retargets_running_timelines() {
    let id = LogicalWindowId(5_200_130);
    let from = Rect::new(0.0, 0.0, 100.0, 100.0);
    let target = Rect::new(200.0, 0.0, 100.0, 100.0);
    let moved_target = Rect::new(400.0, 0.0, 100.0, 100.0);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    // The window rests at `from` with a remembered effect pointing at
    // `target`, as if a command pass began a transition toward it; the
    // stand-in flies toward the rect it shows right now.
    memory.record_applied(id, LayoutEffect::PlaceRealWindow(target));
    let mut flying_to_current =
        animated(&BTreeMap::from([(id, Rect::new(100.0, 0.0, 100.0, 100.0))]));

    // The hand-built entries below carry the effect the strategy sees;
    // `preview_interactive_layout` would diff from the remembered effect
    // (no change) instead of the moved target, so hand one changed entry.
    let preview = interactive_preview(vec![interactive_entry(id, Some(from), moved_target)]);
    let (report, begins) = apply_interactive_preview_with_transitions(
        preview,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut flying_to_current,
        command_pass(screen, OffscreenCorner::BottomRight),
        &BTreeSet::new(),
        None,
    );

    assert_eq!(begins.len(), 1, "the running timeline re-begins");
    assert_eq!(begins[0].from, Rect::new(100.0, 0.0, 100.0, 100.0));
    assert_eq!(begins[0].to, moved_target);
    assert!(report.writes == 0, "the retarget defers the real write");
    let parks: Vec<_> = fixture
        .state
        .borrow()
        .writes
        .iter()
        .filter(|(window_id, _)| *window_id == id)
        .copied()
        .collect();
    assert!(
        parks.is_empty(),
        "a retarget never parks again: the window is already offscreen"
    );

    // The same target holds: the next pass finds the flight already
    // heading at `target`, so no write, no second begin.
    fixture.state.borrow_mut().writes.clear();
    let mut flying_to_target = animated(&BTreeMap::from([(id, target)]));
    let preview = interactive_preview(vec![interactive_entry(id, Some(from), target)]);
    let (report, begins) = apply_interactive_preview_with_transitions(
        preview,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut flying_to_target,
        command_pass(screen, OffscreenCorner::BottomRight),
        &BTreeSet::new(),
        None,
    );
    assert!(begins.is_empty(), "the unchanged target holds");
    assert_eq!(report.writes, 0);
}

/// With the strategy closed (Instant), the interactive landing is the
/// plain instant write — closing the switch is structurally off for the
/// Slot Drag commit too (ADR-0042 decision 3, ticket 04's off switch).
#[test]
fn the_interactive_transition_landing_writes_instantly_under_the_instant_presentation() {
    let ids = [LogicalWindowId(5_200_140), LogicalWindowId(5_200_141)];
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

    let (report, begins) = apply_interactive_layout_with_presentation(
        &fixture.tree,
        command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut InstantPresentation,
        &BTreeSet::new(),
        None,
    );

    assert!(begins.is_empty());
    assert_eq!(report.writes, 2);
    for window_id in ids {
        let target = memory.applied(window_id).unwrap().frame();
        assert!(
            fixture.state.borrow().writes.contains(&(window_id, target)),
            "the real window is written to its new target"
        );
    }
}

/// A refused interactive park keeps the cover up with the diagnosed
/// refusal and no timeline — the settled begin branch's refusal
/// semantics on the pointer-command path (engineering rule 5).
#[test]
fn a_refused_interactive_park_reports_and_defers_to_reconcile() {
    let ids = [LogicalWindowId(5_200_150), LogicalWindowId(5_200_151)];
    let from_a = Rect::new(0.0, 0.0, 100.0, 100.0);
    // The target violates the window's known minimum, so the decision
    // routes this window to the park path (ADR-0044 §1 accommodation,
    // 2026-12-03 Amendment).
    let target_a = Rect::new(250.0, 0.0, 100.0, 100.0);
    let from_b = Rect::new(300.0, 0.0, 100.0, 100.0);
    let target_b = Rect::new(600.0, 0.0, 100.0, 100.0);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    memory.record_window_facts(
        ids[0],
        WindowLimits {
            min_width: Some(500.0),
            min_height: Some(500.0),
            ..WindowLimits::unconstrained()
        },
        Some(from_a),
    );
    fixture.state.borrow_mut().rejected_window = Some(ids[0]);
    let preview = interactive_preview(vec![
        interactive_entry(ids[0], Some(from_a), target_a),
        interactive_entry(ids[1], Some(from_b), target_b),
    ]);

    let (report, begins) = apply_interactive_preview_with_transitions(
        preview,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&BTreeMap::new()),
        command_pass(screen, OffscreenCorner::BottomRight),
        &BTreeSet::new(),
        None,
    );

    assert!(
        begins.iter().all(|begin| begin.window_id != ids[0]),
        "a refused park starts no timeline for that window"
    );
    assert!(
        !begins.is_empty(),
        "the healthy window still begins its flight"
    );
    let messages: Vec<_> = fixture
        .diagnostics
        .events
        .borrow()
        .iter()
        .map(|event| event.message.clone())
        .collect();
    let refused = messages
        .iter()
        .filter(|message| *message == "transition park write refused")
        .count();
    assert!(
        refused > 0,
        "the refusal is diagnosed, never silent: {messages:?}"
    );
    assert_eq!(
        report.errors, refused,
        "each refused park is counted exactly once — one error per emitted diagnostic"
    );
}
