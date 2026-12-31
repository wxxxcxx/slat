//! Fake-time single tick scheduler tests on the engine host.

use super::super::*;
use super::*;

fn converge_idle(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    t0: Instant,
) -> Instant {
    let mut now = t0;
    for _ in 0..8 {
        host.on_tick_at(now);
        if !host.is_tick_dirty(now) {
            return now;
        }
        now += Duration::from_millis(16);
    }
    let _ = host.derive_desired_state();
    panic!(
        "host did not converge: converged={} scheduler={} floating={} bg={}",
        host.converged,
        host.scheduler.has_pending_work(),
        host.floating_settle_deadline().is_some(),
        host.bg_pipeline.has_ready_work(now)
    );
}

#[test]
fn converged_idle_tick_writes_nothing_and_the_fallback_tick_advances_platform() {
    let (mut host, world, _, _) = host_with_dialog();
    world.borrow_mut().cg_inventory_readable = true;
    let t0 = Instant::now();
    let now = converge_idle(&mut host, t0);
    let writes = world.borrow().writes;
    let write_intents = world.borrow().write_intents.len();

    host.on_tick_at(now + Duration::from_millis(16));
    assert_eq!(
        world.borrow().writes,
        writes,
        "converged idle must not write"
    );
    assert_eq!(
        world.borrow().write_intents.len(),
        write_intents,
        "converged idle must not issue write intents"
    );

    let fallback_at = now + Duration::from_millis(216);
    host.on_tick_at(fallback_at);
    let advanced = host.engine.platform().advanced.clone();
    assert_eq!(
        advanced.last().copied(),
        Some(fallback_at),
        "the fallback tick injects its now into Platform::advance"
    );
}

#[test]
fn an_injected_event_marks_the_host_dirty_and_the_next_frame_advances() {
    let (mut host, world, _, id) = host_with_dialog();
    world.borrow_mut().cg_inventory_readable = true;
    let t0 = Instant::now();
    let now = converge_idle(&mut host, t0);
    let completed = host.completed_reconciles;
    let writes = world.borrow().writes;
    let fast_path_skips = host.shadow_stats.fast_path_skips;

    host.on_window_fact_at(WindowFactChange::Moved(id), now);
    assert!(
        host.is_tick_dirty(now),
        "an injected window fact must wake the scheduler"
    );
    assert!(
        host.host_next_deadline(now).is_some(),
        "the host exposes its next A-group deadline"
    );

    let next = now + Duration::from_millis(16);
    host.on_tick_at(next);
    assert_eq!(
        host.engine.platform().advanced.last().copied(),
        Some(next),
        "the woken frame advances the engine and platform with the same now"
    );
    assert!(
        host.completed_reconciles > completed
            || world.borrow().writes > writes
            || host.shadow_stats.fast_path_skips > fast_path_skips,
        "the woken frame must advance reconcile work"
    );
    assert!(
        !host.scheduler.has_pending_work(),
        "the woken frame consumes the injected dirty mark"
    );
}

#[test]
fn host_deadline_query_reports_the_next_a_group_timer() {
    let (mut host, world, _, _) = host_with_dialog();
    world.borrow_mut().cg_inventory_readable = true;
    let t0 = Instant::now();
    let now = converge_idle(&mut host, t0);
    assert_eq!(
        host.host_next_deadline(now),
        Some(now + Duration::from_millis(200)),
        "the liveness poll deadline is the earliest A-group timer after convergence"
    );
}

#[test]
fn floating_settle_is_a_cross_frame_state_machine_with_a_fake_time_deadline() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    world.borrow_mut().ignore_writes = true;
    let t0 = Instant::now();

    assert_eq!(
        host.move_floating_by_at(t0, 24.0, 0.0),
        FloatingMoveOutcome::Refused,
        "an unchanged immediate frame reports the same timeout outcome"
    );
    assert!(
        host.is_floating_geometry_settling(),
        "the unsettled write stays pending across frames"
    );
    assert_eq!(
        host.floating_settle_deadline(),
        Some(t0 + Duration::from_millis(slat_platform_api::legacy::SETTLE_TIMEOUT_MILLIS))
    );

    let landed = Rect::new(
        before.origin.x + 24.0,
        before.origin.y,
        before.size.width,
        before.size.height,
    );
    world.borrow_mut().frames.insert(id, landed);
    host.on_tick_at(t0 + Duration::from_millis(16));
    assert!(
        !host.is_floating_geometry_settling(),
        "the next frame resolves the pending settle when the observed frame moves"
    );
    assert_eq!(host.floating_settle_deadline(), None);
}

#[test]
fn floating_settle_expires_at_its_deadline_without_blocking() {
    let (mut host, world, _, _) = host_with_dialog();
    world.borrow_mut().ignore_writes = true;
    let t0 = Instant::now();
    let _ = host.move_floating_by_at(t0, 24.0, 0.0);
    assert!(host.is_floating_geometry_settling());

    host.on_tick_at(t0 + Duration::from_millis(slat_platform_api::legacy::SETTLE_TIMEOUT_MILLIS));
    assert!(
        !host.is_floating_geometry_settling(),
        "the settle state machine drops an unchanged write at its deadline"
    );
}
