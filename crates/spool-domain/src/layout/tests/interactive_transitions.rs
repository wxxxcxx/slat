use super::support::{fixture, fixture_for, run};
use super::transition_support::{animated, command_pass, interactive_entry, interactive_preview};
use crate::layout::{
    LayoutEffect, LayoutMemory, TransitionHold, apply_interactive_layout_with_presentation,
    apply_interactive_preview_with_transitions, calculate_offscreen_rect,
};
use crate::{
    ContainerNode, InstantPresentation, OffscreenCorner, OnScreenTransitionPolicy, Rect, Size,
    WindowId, WindowLimits,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The interactive landing with the presentation strategy (ticket 04):
/// a changed on-screen window is covered at its remembered frame, parks
/// once, and is handed over as a `TransitionBegin` — the Slot Drag
/// MouseUp commit's slide into the new slot — instead of being written.
#[test]
fn the_interactive_transition_landing_covers_parks_and_hands_over_without_writing() {
    let ids = [WindowId(5_200_110), WindowId(5_200_111)];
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
    let policy = OnScreenTransitionPolicy::new();

    let (report, begins) = apply_interactive_layout_with_presentation(
        &fixture.tree,
        command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&BTreeMap::new()),
        &policy,
        &BTreeSet::new(),
    );

    assert_eq!(begins.len(), 2, "every changed window starts a timeline");
    for begin in &begins {
        assert_eq!(begin.from, before[&begin.window_id]);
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
            "the cover presents the window's remembered rect first"
        );
    }
    let targets: Vec<_> = begins
        .iter()
        .map(|begin| (begin.window_id, begin.effect.frame()))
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
/// `ParkedLandingWriter` two-leg landing in production — and never begin
/// a second animation on top of their follow covers (ADR-0040, decision 5).
#[test]
fn the_interactive_transition_landing_writes_follow_windows_through() {
    let ids = [WindowId(5_200_120), WindowId(5_200_121)];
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
    let policy = OnScreenTransitionPolicy::new();
    let write_through: BTreeSet<WindowId> = ids.iter().copied().collect();

    let (report, begins) = apply_interactive_layout_with_presentation(
        &fixture.tree,
        command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&BTreeMap::new()),
        &policy,
        &write_through,
    );

    assert!(begins.is_empty(), "a follow window never begins a timeline");
    assert_eq!(report.writes, 2, "the gesture's windows write through");
    let writes = fixture.state.borrow().writes.clone();
    for window_id in ids {
        let target = memory.last_applied[&window_id].frame();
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
    let id = WindowId(5_200_130);
    let from = Rect::new(0.0, 0.0, 100.0, 100.0);
    let target = Rect::new(200.0, 0.0, 100.0, 100.0);
    let moved_target = Rect::new(400.0, 0.0, 100.0, 100.0);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    // The window rests at `from` with a remembered effect pointing at
    // `target`, as if a command pass began a transition toward it.
    memory.record_applied(id, LayoutEffect::PlaceRealWindow(target));
    let active = BTreeMap::from([(
        id,
        TransitionHold {
            current_rect: Rect::new(100.0, 0.0, 100.0, 100.0),
            target,
        },
    )]);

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
        &mut animated(&active),
        command_pass(screen, OffscreenCorner::BottomRight),
        &BTreeSet::new(),
    );

    assert_eq!(begins.len(), 1, "the running timeline re-begins");
    assert_eq!(begins[0].from, Rect::new(100.0, 0.0, 100.0, 100.0));
    assert_eq!(begins[0].effect.frame(), moved_target);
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

    // The same target holds: no write, no second begin.
    fixture.state.borrow_mut().writes.clear();
    let preview = interactive_preview(vec![interactive_entry(id, Some(from), target)]);
    let (report, begins) = apply_interactive_preview_with_transitions(
        preview,
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&active),
        command_pass(screen, OffscreenCorner::BottomRight),
        &BTreeSet::new(),
    );
    assert!(begins.is_empty(), "the unchanged target holds");
    assert_eq!(report.writes, 0);
}

/// With the strategy closed (Instant), the interactive landing is the
/// plain instant write — closing the switch is structurally off for the
/// Slot Drag commit too (ADR-0042 decision 3, ticket 04's off switch).
#[test]
fn the_interactive_transition_landing_writes_instantly_under_the_instant_presentation() {
    let ids = [WindowId(5_200_140), WindowId(5_200_141)];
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
    let policy = OnScreenTransitionPolicy::new();

    let (report, begins) = apply_interactive_layout_with_presentation(
        &fixture.tree,
        command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut InstantPresentation,
        &policy,
        &BTreeSet::new(),
    );

    assert!(begins.is_empty());
    assert_eq!(report.writes, 2);
    for window_id in ids {
        let target = memory.last_applied[&window_id].frame();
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
    let ids = [WindowId(5_200_150), WindowId(5_200_151)];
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
    let policy = OnScreenTransitionPolicy::new();
    fixture.state.borrow_mut().reject_writes = true;

    let (report, begins) = apply_interactive_layout_with_presentation(
        &fixture.tree,
        command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&BTreeMap::new()),
        &policy,
        &BTreeSet::new(),
    );

    assert!(begins.is_empty(), "a refused park starts no timeline");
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
