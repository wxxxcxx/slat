//! The WindowServer liveness poll (Item #137 ticket 137b).
//!
//! The poll asks the compositor, once per `LIVENESS_POLL_INTERVAL`, which of
//! the managed windows still exist. A window it omits is evicted from the
//! engine tree immediately — before the reconcile gate, so a stuck AX snapshot
//! generation cannot keep a dead window in the layout — and the survivors
//! refill through the ordinary `WindowGone` pass.

use super::*;
use crate::engine_host::reconcile::LIVENESS_POLL_INTERVAL;

/// Everything below runs on the `TestDesktop` world unless it needs the
/// scripted writer's per-window records. Turning the batch read on is what
/// models a compositor that answers; the default fake reports the read as
/// unavailable.
fn world_answering_liveness(world: &Rc<RefCell<TestWorld>>) {
    world.borrow_mut().cg_inventory_readable = true;
}

/// Mark `window_id` dead for the WindowServer while the AX snapshot stays
/// pending. A pass that ran now would re-insert the window from the inventory
/// it still lists; the poll's own eviction is what is under test, so the gate
/// stays closed until the test opens it.
fn mark_dead_while_snapshot_pending(world: &Rc<RefCell<TestWorld>>, window_id: WindowId) {
    let mut world = world.borrow_mut();
    world.cg_inventory_readable = true;
    world.snapshot_pending = true;
    world.window_server_dead.insert(window_id);
}

/// Mark `window_id` dead and let the AX inventory catch up with it, so the
/// reconcile pass that follows agrees with the compositor.
fn mark_dead_with_inventory_caught_up(world: &Rc<RefCell<TestWorld>>, window_id: WindowId) {
    let mut world = world.borrow_mut();
    world.cg_inventory_readable = true;
    world.window_server_dead.insert(window_id);
    world.windows.retain(|live| live.id() != window_id);
}

/// One written, animated both-axes result: the pass report a staged size leg
/// is registered from.
fn animated_report(window_id: WindowId, from: Rect, to: Rect) -> spool_domain::LayoutPassReport {
    spool_domain::LayoutPassReport {
        window_results: vec![spool_domain::LayoutWindowReport {
            window_id,
            transition: spool_domain::FrameTransition {
                from: Some(from),
                to,
                kind: spool_domain::TransitionKind::Animated,
            },
            status: spool_domain::LayoutWindowStatus::Written(
                spool_domain::LayoutWindowReason::TargetChanged,
            ),
        }],
        ..spool_domain::LayoutPassReport::default()
    }
}

/// `start()` builds the initial tree; its own pass must not be mistaken for
/// the poll's work.
fn started_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    (host, world, diagnostics)
}

/// A tick before the interval elapsed reads nothing, so a window marked dead
/// in between stays managed; the tick after it evicts.
#[test]
fn the_liveness_poll_runs_once_per_interval() {
    let (mut host, world, _diagnostics) = started_host();
    world_answering_liveness(&world);
    // Arm the interval without anything to evict.
    host.on_tick();

    mark_dead_while_snapshot_pending(&world, WindowId(1));
    host.on_tick();
    assert!(
        host.spaces.managed_window_ids().contains(&WindowId(1)),
        "a tick inside the interval must not read the WindowServer again"
    );

    std::thread::sleep(LIVENESS_POLL_INTERVAL + Duration::from_millis(40));
    host.on_tick();
    assert!(
        !host.spaces.managed_window_ids().contains(&WindowId(1)),
        "the next interval's poll evicts the window WindowServer omitted"
    );
}

/// The same cadence, judged on the poll's own clock instead of wall-clock
/// ticks: `now` is the caller's, so the exact boundary is provable without a
/// sleep.
#[test]
fn the_poll_answers_its_interval_from_the_instant_it_is_given() {
    let (mut host, world, _diagnostics) = started_host();
    host.last_liveness_poll = None;
    world_answering_liveness(&world);
    let start = Instant::now();
    host.poll_window_liveness_if_due(start);
    assert!(
        host.spaces.managed_window_ids().contains(&WindowId(1)),
        "the first poll finds every window alive"
    );

    mark_dead_while_snapshot_pending(&world, WindowId(1));
    host.poll_window_liveness_if_due(start + LIVENESS_POLL_INTERVAL / 2);
    assert!(
        host.spaces.managed_window_ids().contains(&WindowId(1)),
        "half an interval is not due"
    );

    host.poll_window_liveness_if_due(start + LIVENESS_POLL_INTERVAL);
    assert!(
        !host.spaces.managed_window_ids().contains(&WindowId(1)),
        "exactly one interval later the omitted window is evicted"
    );
}

/// The window leaves the tree even though the AX snapshot is still
/// invalidated, and the removal's mark is a `WindowVanished`, so the next
/// pass reflows the survivors with the `WindowGone` origin.
#[test]
fn a_dead_window_is_evicted_while_the_snapshot_stays_pending() {
    let (mut host, world, _diagnostics) = started_host();
    mark_dead_while_snapshot_pending(&world, WindowId(1));
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
    host.on_tick();

    assert!(
        !host.spaces.managed_window_ids().contains(&WindowId(1)),
        "the liveness poll evicts before the gate: {:?}",
        host.spaces.managed_window_ids()
    );
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("the deferred pass requeued its mark");
    assert!(
        mark.contains(spool_domain::DirtyReason::WindowVanished),
        "the eviction marks the survivors' reflow: {:?}",
        mark.reasons().collect::<Vec<_>>()
    );
}

/// Once the snapshot recovers, the survivors refill through the `WindowGone`
/// pass: the mark's own origin animates them, no stand-in covers anything.
#[test]
fn the_survivors_refill_through_a_window_gone_pass() {
    let (mut host, world, _diagnostics) = host_with_state_and_config(
        pinned_transition_mechanism_config(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().snapshot_pending = true;
    mark_dead_with_inventory_caught_up(&world, WindowId(1));
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
    host.on_tick();
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("the deferred pass requeued its mark");
    assert_eq!(
        mark.pass_origin(),
        spool_domain::PassOrigin::WindowGone,
        "the eviction's mark animates the survivors: {:?}",
        mark.reasons().collect::<Vec<_>>()
    );
    host.scheduler.requeue_for_tick(mark);

    world.borrow_mut().snapshot_pending = false;
    world.borrow_mut().events.borrow_mut().clear();
    world.borrow_mut().write_axes.clear();
    host.on_tick();

    let world = world.borrow();
    let written = world
        .write_axes
        .iter()
        .map(|(window_id, _)| *window_id)
        .collect::<BTreeSet<_>>();
    assert_eq!(
        written,
        BTreeSet::from([WindowId(2)]),
        "only the survivor is written: {:?}",
        world.write_axes
    );
    // A place write is the only thing the writer records as `write:` or
    // `animated-write:`; one survivor means exactly one place.
    let places = world
        .events
        .borrow()
        .iter()
        .filter(|event| event.starts_with("write:") || event.starts_with("animated-write:"))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(places.len(), 1, "one place for the freed space: {places:?}");
    assert_eq!(places, vec!["animated-write:2".to_string()]);
}

/// A failed batch read is a missing fact: nothing is evicted and nothing is
/// marked as vanished.
#[test]
fn an_unreadable_window_server_evicts_nothing() {
    let (mut host, world, diagnostics) = started_host();
    {
        let mut world = world.borrow_mut();
        world.cg_inventory_readable = false;
        world.window_server_dead.insert(WindowId(1));
    }
    host.on_tick();

    assert!(
        host.spaces.managed_window_ids().contains(&WindowId(1)),
        "an unreadable WindowServer proves nothing about the window"
    );
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "window liveness"),
        "no eviction, no liveness diagnostic: {:?}",
        diagnostics.0.borrow()
    );
}

/// The poll covers every known Space, not only the visible one: a dead
/// window in a Space this display does not show is evicted too, and the
/// visible Space keeps both of its windows.
#[test]
fn a_dead_window_in_another_space_is_evicted_without_touching_this_one() {
    let (mut host, world, _diagnostics) = started_host();
    host.spaces.ensure_space(SpaceId(9));
    let current = host.spaces.current_space().expect("a current Space");
    assert_ne!(current, SpaceId(9), "the fixture plants a hidden Space");
    add_appeared_window(
        &world,
        WindowId(3),
        Rect::new(0.0, 0.0, 60.0, 60.0),
        vec![SpaceId(9)],
    );
    host.spaces.insert_into_space(
        SpaceId(9),
        WindowId(3),
        Rect::new(0.0, 0.0, 60.0, 60.0),
        FocusOwner::None,
    );
    assert_eq!(host.spaces.window_space(WindowId(3)), Some(SpaceId(9)));
    mark_dead_while_snapshot_pending(&world, WindowId(3));
    host.on_tick();

    assert_eq!(
        host.spaces.window_space(WindowId(3)),
        None,
        "the off-Space dead window is evicted from its own Space"
    );
    let ids = host.spaces.window_ids_for_space(current);
    assert!(
        ids.contains(&WindowId(1)) && ids.contains(&WindowId(2)),
        "the visible Space is untouched: {ids:?}"
    );
}

/// A cover for the dead window is dismissed in the same tick: nothing else
/// visits a window the tree no longer holds.
#[test]
fn the_eviction_clears_the_dead_windows_stand_in() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) = host_with_state_and_stand_ins(Box::new(standins.clone()));
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.standins.present(
        WindowId(1),
        Rect::new(0.0, 0.0, 100.0, 100.0),
        spool_domain::StandInContent::Snapshot(None),
    );
    assert!(
        standins.presented_windows().contains(&WindowId(1)),
        "the fixture presents a cover for the dead window"
    );
    // The dead window still owes a staged size leg of an animated write.
    let space = host.spaces.current_space();
    let report = animated_report(
        WindowId(1),
        Rect::new(0.0, 0.0, 100.0, 100.0),
        Rect::new(200.0, 200.0, 300.0, 400.0),
    );
    host.register_staged_animated_writes(&report, space, false, &BTreeSet::new(), Instant::now());
    assert!(
        host.pending_animated_size_stages.contains_key(&WindowId(1)),
        "the fixture stages a size leg for the dead window"
    );
    mark_dead_while_snapshot_pending(&world, WindowId(1));
    host.on_tick();

    assert!(!host.spaces.managed_window_ids().contains(&WindowId(1)));
    assert!(
        !standins.presented_windows().contains(&WindowId(1)),
        "the cover of an evicted window is dismissed: {:?}",
        standins.presented_windows()
    );
    assert!(
        host.pending_animated_size_stages.is_empty(),
        "no staged size leg survives the eviction"
    );
}
