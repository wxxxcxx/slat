//! What the settled pass after a reconcile writes, evicts and rebuilds.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use spool_domain::LogicalWindowId;

#[test]
fn the_settled_pass_after_a_fast_path_write_does_not_write_the_window_again() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );

    host.on_window_fact(WindowFactChange::Appeared(window_id));
    assert_eq!(writes_to_window(&world, window_id), 1);
    let writes_before_tick = world.borrow().writes;

    host.on_tick();

    assert_eq!(
        writes_to_window(&world, window_id),
        1,
        "the settled pass finds the window at the frame the unified Cached pass wrote"
    );
    // Unified Cached pass already reflowed the whole visible Space on Appeared,
    // so the subsequent settled pass converges without rewriting any window.
    assert_eq!(
        world.borrow().writes,
        writes_before_tick,
        "the chain's other windows were already reflowed by the unified Cached pass"
    );
}

#[test]
fn an_unreadable_appeared_window_defers_to_the_reconcile() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world.borrow_mut().fail_live_window_for = Some(window_id);
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "a read failure never becomes a write attempt"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("appeared window fast path deferred")),
        "the fallback is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowAppeared)),
        "the reconcile still owns the window"
    );

    world.borrow_mut().fail_live_window_for = None;
    host.on_tick();

    assert!(
        host.spaces
            .contains_window_in_space(SpaceId(7), legacy_surface_to_logical(window_id)),
        "the fallback reconcile still adopts the window"
    );
    let display = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.spaces).spine_tree();
    let node = tree
        .find_leaf(legacy_surface_to_logical(window_id))
        .map(|(node_id, _)| node_id)
        .unwrap();
    assert_eq!(
        world.borrow().frames[&window_id],
        tree.compute_layout(display)[&node],
        "the reconcile lands the same frame the fast path would have"
    );
}

#[test]
fn switching_spaces_keeps_each_tree_and_ratios_then_reconciles_new_members() {
    let (mut host, world, _) = host_with_state();
    host.start();
    assert_eq!(host.spaces.current_space(), Some(SpaceId(7)));
    let space_one_tree = current_view(&host.spaces).spine_tree().clone();

    for window_id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(window_id));
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(8)]);
    }
    world.borrow_mut().space = SpaceId(8);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert_eq!(
        current_view(&host.spaces).spine_tree().all_window_ids(),
        vec![LogicalWindowId(3), LogicalWindowId(4)]
    );

    let root = current_view(&host.spaces)
        .spine_tree()
        .root()
        .unwrap()
        .clone();
    world.borrow_mut().windows.push(live_window(WindowId(5)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(5), vec![SpaceId(8)]);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        current_view(&host.spaces).spine_tree().root().unwrap().id(),
        root.id()
    );
    assert_eq!(
        current_view(&host.spaces).spine_tree().all_window_ids(),
        vec![LogicalWindowId(3), LogicalWindowId(4), LogicalWindowId(5)]
    );

    world.borrow_mut().space = SpaceId(7);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(current_view(&host.spaces).spine_tree(), space_one_tree);
}

#[test]
fn reconcile_evicts_a_window_that_floats_in_a_background_known_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    // The window belongs to both Spaces, so the background Space keeps it in
    // its own membership. What reconcile must drop is the stale Floating Layer
    // entry: the window is showing in the current Space, not there.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(7), SpaceId(8)]);
    host.start();
    assert_eq!(
        current_view(&host.spaces).spine_tree().all_window_ids(),
        vec![LogicalWindowId(1)]
    );

    host.spaces.ensure_space(SpaceId(8));
    assert!(
        host.spaces
            .insert_floating_into_space(SpaceId(8), LogicalWindowId(1))
    );
    assert!(
        host.spaces
            .floating_layer_for_space(SpaceId(8))
            .is_some_and(|layer| layer.contains(LogicalWindowId(1)))
    );

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        host.spaces
            .floating_layer_for_space(SpaceId(8))
            .is_some_and(|layer| !layer.contains(LogicalWindowId(1))),
        "a window reconciled into the current Known Space must not stay floating in a background one"
    );
    assert!(
        host.spaces
            .contains_window_in_space(SpaceId(7), LogicalWindowId(1)),
        "the current Known Space keeps the window"
    );
}

#[test]
fn hidden_space_floating_containers_stay_out_of_the_tiling_tree_during_reconcile() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(WindowId(9)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.add_floating_window(LogicalWindowId(9));
    assert_eq!(
        host.spaces.move_container_to_space(
            SpaceId(7),
            SpaceId(8),
            spool_domain::ContainerId::floating(LogicalWindowId(9)),
            Rect::new(1000.0, 25.0, 1000.0, 800.0),
            false,
            FocusOwner::None,
        ),
        spool_domain::ContainerSpaceMoveOutcome::Moved
    );

    let _ = host.request_reconcile();

    assert!(
        !host
            .spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .contains(&LogicalWindowId(9))
    );
    assert!(
        host.spaces
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(LogicalWindowId(9))
    );
}

pub(crate) fn three_proxied_windows_world(pinned_space: SpaceId) -> TestWorld {
    TestWorld {
        windows: (1..=3).map(|id| live_window(WindowId(id))).collect(),
        limits: (1..=3)
            .map(|id| {
                (
                    WindowId(id),
                    WindowLimits {
                        min_width: Some(1_500.0),
                        min_height: Some(1_200.0),
                        ..WindowLimits::unconstrained()
                    },
                )
            })
            .collect(),
        spaces: (1..=3)
            .flat_map(|id| {
                [
                    (WindowId(id), vec![SpaceId(7)]),
                    (
                        standin_window_number(legacy_surface_to_logical(WindowId(id))),
                        vec![pinned_space],
                    ),
                ]
            })
            .collect(),
        space: SpaceId(7),
        ..TestWorld::default()
    }
}

#[test]
fn one_reconcile_rebuilds_at_most_two_standins_and_the_next_one_finishes_the_rest() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(three_proxied_windows_world(SpaceId(8)), standins.clone());
    host.start();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "present:2", "present:3"]
    );

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &[
            "present:1",
            "present:2",
            "present:3",
            "retire:1",
            "retire:2",
            "retire:3",
            "present:1",
            "present:2",
        ],
        "one reconcile rebuilds at most two stand-ins"
    );
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::StandinRebuildPending)
            .copied(),
        Some(1),
        "the stand-in left over the per-tick budget marks the next reconcile dirty"
    );

    // The two rebuilt stand-ins land in their expected Space; the third is
    // still waiting for the budget.
    for id in [1, 2] {
        world.borrow_mut().spaces.insert(
            standin_window_number(legacy_surface_to_logical(WindowId(id))),
            vec![SpaceId(7)],
        );
    }
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &[
            "present:1",
            "present:2",
            "present:3",
            "retire:1",
            "retire:2",
            "retire:3",
            "present:1",
            "present:2",
            "present:3",
        ],
        "the next reconcile consumes the remaining pending rebuild"
    );
}

#[test]
fn rects_differing_exactly_at_the_tolerance_boundary_stay_untouched() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let expected = expected_standin_rect(&standins);
    // 1pt of origin drift and exactly 2pt on each size dimension is inside the
    // tolerances, so the stand-in counts as consistent.
    standins.frames.borrow_mut().insert(
        LogicalWindowId(1),
        DomainRect::new(
            expected.origin.x + 1.0,
            expected.origin.y - 1.0,
            expected.size.width + 2.0,
            expected.size.height - 2.0,
        ),
    );

    for _ in 0..2 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
    assert_eq!(
        standins.presentations.borrow().len(),
        1,
        "a frame inside the tolerance never triggers a rewrite"
    );
    assert_eq!(
        standins.frame_reads.borrow().len(),
        2,
        "the comparison runs on every reconcile even when it finds nothing"
    );
    assert!(standin_rect_events(&diagnostics).is_empty());
}
