use super::support::{fixture, fixture_for, run};
use super::transition_support::{animated, command_pass, hand_preview, write_entry};
use crate::legacy::layout::{
    LayoutMemory, LayoutWindowStatus, apply_settled_preview_with_transitions,
    calculate_offscreen_rect, preview_settled_layout,
};
use crate::legacy::{
    ContainerNode, InstantPresentation, LogicalWindowId, Rect, Size, WindowLimits,
};
use slat_core::OffscreenCorner;
use slat_core::frame_is_visible;
use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

/// A settled landing under the transition directive covers and parks each
/// changed on-screen window once, defers its write to the timeline's
/// landing, and reports the `PresentationBegin`s — the write sink and the
/// presentation sink split over the same diff (ADR-0041, ticket 02).
#[test]
fn transition_landing_covers_and_parks_changed_windows_without_writing_them() {
    let ids = [LogicalWindowId(5_200_070), LogicalWindowId(5_200_071)];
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
        // Both windows already fly (their stand-ins show the pre-swap
        // frames): the landing retargets each flight instead of parking.
        &mut animated(&BTreeMap::from_iter(
            before.iter().map(|(window_id, frame)| (*window_id, *frame)),
        )),
        command_pass(fixture.screen, fixture.tree.config.offscreen_corner),
    );

    assert_eq!(
        begins.len(),
        2,
        "every running flight retargets without parking again"
    );
    for begin in &begins {
        assert_eq!(begin.from, before[&begin.window_id]);
        assert_eq!(begin.to, targets[&begin.window_id]);
    }
    let targets: Vec<_> = begins
        .iter()
        .map(|begin| (begin.window_id, begin.to))
        .collect();
    for (window_id, target) in targets {
        assert!(
            !fixture.state.borrow().writes.contains(&(window_id, target)),
            "the landing defers the real write to the finished timeline"
        );
    }
    assert_eq!(report.writes, 0, "no real-window target writes this pass");
    assert!(
        !memory
            .last_applied
            .contains_key(&LogicalWindowId(5_200_070))
            || memory.last_applied[&LogicalWindowId(5_200_070)].frame()
                == before[&LogicalWindowId(5_200_070)],
        "the remembered effect stays the pre-swap one until the landing"
    );
}

/// The unified decision body routes on ADR-0044 §1 accommodation (2026-12-03
/// Amendment): a target that can hold the window's own limits direct-writes
/// (whoever occupies the target region is irrelevant — the exchange case);
/// a target the window's known minimum forbids parks under a cover.
#[test]
fn transition_landing_covers_and_parks_the_unaccommodated_window() {
    let ids = [LogicalWindowId(5_200_072), LogicalWindowId(5_200_073)];
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture_for(&ids, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    let from_a = Rect::new(0.0, 0.0, 100.0, 100.0);
    let target_a = Rect::new(250.0, 0.0, 100.0, 100.0);
    let from_b = Rect::new(300.0, 0.0, 100.0, 100.0);
    let target_b = Rect::new(600.0, 0.0, 100.0, 100.0);
    // Window A's known minimum forbids its 100×100 target: genuinely not
    // accommodated, regardless of who occupies the target region.
    memory.record_window_facts(
        ids[0],
        WindowLimits {
            min_width: Some(500.0),
            min_height: Some(500.0),
            ..WindowLimits::unconstrained()
        },
        Some(from_a),
    );

    let (report, begins) = apply_settled_preview_with_transitions(
        hand_preview(vec![
            write_entry(ids[0], Some(from_a), target_a),
            write_entry(ids[1], Some(from_b), target_b),
        ]),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&BTreeMap::new()),
        command_pass(screen, OffscreenCorner::BottomRight),
    );

    assert_eq!(
        begins.len(),
        2,
        "both changed windows fly stand-ins after Item #196 ticket 03"
    );
    let park_a = calculate_offscreen_rect(from_a.size, screen, OffscreenCorner::BottomRight);
    let park_b = calculate_offscreen_rect(from_b.size, screen, OffscreenCorner::BottomRight);
    let writes = fixture.state.borrow().writes.clone();
    assert!(writes.contains(&(ids[0], park_a)), "window A parks once");
    assert!(writes.contains(&(ids[1], park_b)), "window B parks once");
    for begin in &begins {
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
    assert_eq!(
        report.writes, 0,
        "real target writes are deferred to landing"
    );
    for begin in &begins {
        assert!(
            !writes.contains(&(begin.window_id, begin.to)),
            "the landing defers the real write to the finished timeline"
        );
    }
}

/// With the transition switch off, the same landing writes instantly —
/// off is a real off, not a downgrade to the app-side animation.
#[test]
fn a_disabled_directive_writes_every_changed_window_instantly() {
    let ids = [LogicalWindowId(5_200_080), LogicalWindowId(5_200_081)];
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
    let source = concat!(
        include_str!("../../layout_presentation/mod.rs"),
        include_str!("../../layout_presentation/contract.rs"),
        include_str!("../../layout_presentation/routing.rs"),
    );
    assert!(
        !source.to_lowercase().contains("transition"),
        "the instant presentation module must not reference transition types"
    );
}

/// A window already animating toward the same target is held: no write,
/// no second park, no second begin.
#[test]
fn a_held_window_is_left_to_its_running_timeline() {
    let id = LogicalWindowId(5_200_090);
    let from = Rect::new(0.0, 0.0, 100.0, 100.0);
    let target = Rect::new(200.0, 0.0, 100.0, 100.0);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    let active = BTreeMap::from([(id, target)]);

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
    let id = LogicalWindowId(5_200_091);
    let from = Rect::new(0.0, 0.0, 100.0, 100.0);
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let mut fixture = fixture(id, WindowLimits::unconstrained());
    let mut memory = LayoutMemory::default();
    let current = Rect::new(150.0, 0.0, 100.0, 100.0);
    let active = BTreeMap::from([(id, current)]);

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
    let id = LogicalWindowId(5_200_092);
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
    let ids = [LogicalWindowId(5_200_093), LogicalWindowId(5_200_094)];
    let from = Rect::new(0.0, 0.0, 100.0, 100.0);
    // The target violates the window's known minimum, so the decision
    // routes this window to the park path (ADR-0044 §1 accommodation,
    // 2026-12-03 Amendment).
    let target = Rect::new(250.0, 0.0, 100.0, 100.0);
    let other_from = Rect::new(300.0, 0.0, 100.0, 100.0);
    let other_target = Rect::new(600.0, 0.0, 100.0, 100.0);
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
        Some(from),
    );
    fixture.state.borrow_mut().rejected_window = Some(ids[0]);

    let (report, begins) = apply_settled_preview_with_transitions(
        hand_preview(vec![
            write_entry(ids[0], Some(from), target),
            write_entry(ids[1], Some(other_from), other_target),
        ]),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&BTreeMap::new()),
        command_pass(screen, OffscreenCorner::BottomRight),
    );

    assert!(
        begins.iter().all(|begin| begin.window_id != ids[0]),
        "the refused park starts no flight for that window"
    );
    assert_eq!(
        begins.len(),
        1,
        "the healthy window still begins its flight"
    );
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
            .any(|(window_id, rect, _)| *window_id == ids[0] && *rect == from),
        "the cover stays over the window it failed to park"
    );
    assert!(!memory.last_applied.contains_key(&ids[0]));
}

/// The resident static stand-in's settled routing (ADR-0044 §1, 2026-12-04
/// Amendment), through the real preview + landing adapter: a window whose
/// remembered effect is a Snapshot Proxy and whose container moved takes a
/// stand-in flight toward the new proxy rect — prepare_effect never presents
/// (no teleport), the real window's new offscreen park writes instantly, and
/// the flight is handed to the presentation as a Begin. The ratio entry
/// shapes the same change: a container resize re-proxies the window the same
/// way (放不下, both leaves re-proxy on a ratio change of the shared split).
#[test]
fn a_resident_proxy_container_change_begins_a_flight_instead_of_teleporting() {
    let ids = [LogicalWindowId(5_200_100), LogicalWindowId(5_200_101)];
    let screen = Rect::new(0.0, 0.0, 1000.0, 800.0);
    // Known minima far above every container: the three-state evaluation
    // answers SnapshotProxy for both leaves from the first pass on.
    let huge_min = WindowLimits {
        min_width: Some(4000.0),
        min_height: Some(4000.0),
        min_width_known: true,
        min_height_known: true,
        ..WindowLimits::unconstrained()
    };
    let mut fixture = fixture_for(&ids, huge_min);
    let mut memory = LayoutMemory::default();
    // Pass one: evaluate both leaves into resident proxy state (the covers
    // present, the real windows park offscreen, the memory remembers).
    run(&mut fixture, &mut memory);
    for window_id in ids {
        assert!(
            memory.has_standin_proxy(window_id),
            "the first pass parks {window_id:?} behind a resident proxy"
        );
    }
    let presents_before = fixture.standins.presentations.borrow().len();

    // The ratio change moves both leaves of the split (the same entry the
    // swap commands produce their container moves through).
    let Some(ContainerNode::Split { id: split_id, .. }) = fixture.tree.root().cloned() else {
        panic!("dwindle root is a split");
    };
    let parent_rect = fixture.tree.compute_layout(fixture.screen)[&split_id];
    fixture
        .tree
        .adjust_ratio(split_id, 0, 0.05, Size::new(80.0, 80.0), parent_rect);

    let facts = command_pass(screen, fixture.tree.config.offscreen_corner);
    let (report, begins) = apply_settled_preview_with_transitions(
        preview_settled_layout(
            &fixture.tree,
            fixture.screen,
            &fixture.desktop,
            &fixture.diagnostics,
            &mut memory,
            Instant::now(),
        ),
        &fixture.writer,
        &fixture.diagnostics,
        &mut fixture.standins,
        &mut memory,
        &mut animated(&BTreeMap::new()),
        facts,
    );

    assert_eq!(
        begins.len(),
        2,
        "both resident proxies fly: {begins:?} writes={:?}",
        fixture.state.borrow().writes
    );
    for begin in &begins {
        let layouts = fixture.tree.compute_layout(fixture.screen);
        let container = layouts
            .get(
                &fixture
                    .tree
                    .find_leaf(begin.window_id)
                    .expect("begin window is a leaf")
                    .0,
            )
            .copied()
            .unwrap();
        assert_eq!(
            begin.to, container,
            "the flight carries the new proxy rect (== container), never the offscreen anchor"
        );
        assert!(
            frame_is_visible(begin.to, &[screen]),
            "the flight target is on screen"
        );
    }
    // Adjudication 4: no present re-framed the covers in this pass.
    assert_eq!(
        fixture.standins.presentations.borrow().len(),
        presents_before,
        "no present teleports the flying covers"
    );
    assert_eq!(
        report.writes, 0,
        "the real windows' new offscreen parks are park legs, not target writes"
    );
}
