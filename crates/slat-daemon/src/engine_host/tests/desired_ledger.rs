//! Desired-state ledger, write settlement confirmer integration, and
//! geometry polling diff.

use super::*;
use crate::engine_host::reconcile::LIVENESS_POLL_INTERVAL;
use slat_engine::{LedgerWindowKind, WriteOutcome};

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

fn started_liveness_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().cg_inventory_readable = true;
    host.start();
    let _ = host.scheduler.take_for_tick();
    (host, world, diagnostics)
}

#[test]
fn shadow_run_confirms_writes_and_detects_real_drift_without_missing() {
    let (mut host, world, _diagnostics) = started_liveness_host();
    // Advance one tick so startup writes settle in `write_confirmer` -> `desired_ledger`.
    host.on_tick();
    assert!(
        host.pending_writes_empty(),
        "startup writes whose WindowServer bounds match target settle on tick 1"
    );
    assert!(
        host.desired_entry(WindowId(1)).is_some(),
        "settled startup window enters the desired-state ledger"
    );

    // Poll at the settled frame: zero drift.
    let t0 = Instant::now();
    host.last_liveness_poll = None;
    host.poll_window_liveness_if_due(t0);
    assert_eq!(host.shadow_stats.poll_drifts, 0);

    // Simulate a real user move of WindowId(1) in WindowServer.
    let drifted = rect(333.0, 222.0, 400.0, 500.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), drifted);

    host.poll_window_liveness_if_due(t0 + LIVENESS_POLL_INTERVAL);
    assert_eq!(
        host.shadow_stats.poll_drifts, 1,
        "shadow polling diff detects the real window drift without missing it"
    );
}

#[test]
fn mouse_up_triggers_immediate_geometry_diff_and_marks_window_moved() {
    let (mut host, world, _diagnostics) = started_liveness_host();
    host.on_tick();
    assert!(host.scheduler.take_for_tick().is_none());

    // Simulate a user drag moving WindowId(1) off its slot before MouseUp.
    let drifted = rect(240.0, 180.0, 400.0, 500.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), drifted);

    // Without waiting 200ms, MouseUp immediately diffs and marks WindowMoved.
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: Point::new(300.0, 200.0),
    });
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("MouseUp must trigger immediate geometry diff and mark dirty");
    assert!(mark.contains(slat_engine::DirtyReason::WindowMoved));
}

#[test]
fn focus_change_triggers_immediate_geometry_diff() {
    let (mut host, world, _diagnostics) = started_liveness_host();
    host.on_tick();
    assert!(host.scheduler.take_for_tick().is_none());

    let drifted = rect(260.0, 190.0, 400.0, 500.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), drifted);

    host.on_focus_changed(Some(WindowId(2)));
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("focus change must trigger immediate geometry diff");
    assert!(mark.contains(slat_engine::DirtyReason::WindowMoved));
}

#[test]
fn consecutive_layout_commands_produce_zero_geometry_dirty_marks() {
    let (mut host, _world, _diagnostics) = started_liveness_host();
    host.on_tick();
    let _ = host.scheduler.take_for_tick();

    // Execute consecutive layout commands (swap right, swap left).
    let _ = host.execute(EngineCommand::Swap(FocusDirection::Right));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_none_or(|m| !m.contains(slat_engine::DirtyReason::WindowMoved)),
        "layout command write must not trigger geometry dirty while pending settlement"
    );
    host.on_tick();
    assert!(
        host.scheduler
            .take_for_tick()
            .is_none_or(|m| !m.contains(slat_engine::DirtyReason::WindowMoved)),
        "settled layout command write must not trigger geometry dirty"
    );

    let _ = host.execute(EngineCommand::Swap(FocusDirection::Left));
    host.on_tick();
    assert!(
        host.scheduler
            .take_for_tick()
            .is_none_or(|m| !m.contains(slat_engine::DirtyReason::WindowMoved)),
        "second consecutive layout command must also produce zero geometry dirty marks"
    );
    assert_eq!(
        host.shadow_stats.poll_drifts, 0,
        "diagnostic drift count must be zero across consecutive layout commands"
    );
}

#[test]
fn geometry_reconcile_fast_path_short_circuits_before_ax_snapshot_when_aligned() {
    let (mut host, world, _diagnostics) = started_liveness_host();
    // Settle startup writes into the desired-state ledger.
    host.on_tick();
    assert!(host.pending_writes_empty());

    // Mark the AX snapshot pending so a full reconcile would defer/fail at the
    // snapshot gate; the pre-snapshot fast path must short-circuit before it.
    world.borrow_mut().snapshot_pending = true;
    let reads_before = world.borrow().reads;
    let reconciles_before = host.completed_reconciles;

    host.scheduler
        .mark_dirty(slat_engine::DirtyReason::WindowMoved);
    host.on_tick();

    assert_eq!(
        host.shadow_stats.fast_path_skips, 1,
        "aligned pure-geometry dirty mark must short-circuit before prepare_window_snapshot"
    );
    assert_eq!(
        world.borrow().reads,
        reads_before,
        "fast path must not perform any AX inventory read"
    );
    assert_eq!(host.completed_reconciles, reconciles_before);
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "short-circuited mark must not be requeued"
    );
}

#[test]
fn geometry_reconcile_fast_path_does_not_skip_on_drift_or_structural_reason() {
    let (mut host, world, _diagnostics) = started_liveness_host();
    host.on_tick();
    let reconciles_before = host.completed_reconciles;

    // 1. Structural reason (WindowAppeared) must NOT short-circuit even when frames match.
    host.scheduler
        .mark_dirty(slat_engine::DirtyReason::WindowAppeared);
    host.on_tick();
    assert_eq!(host.shadow_stats.fast_path_skips, 0);
    assert_eq!(host.completed_reconciles, reconciles_before + 1);

    // 2. Actual geometry drift must NOT short-circuit.
    let drifted = rect(280.0, 150.0, 400.0, 500.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), drifted);
    host.scheduler
        .mark_dirty(slat_engine::DirtyReason::WindowMoved);
    host.on_tick();
    assert_eq!(host.shadow_stats.fast_path_skips, 0);
    assert_eq!(host.completed_reconciles, reconciles_before + 2);
}

#[test]
fn mouse_up_and_floating_move_mark_overlay_stack_dirty() {
    let (mut host, world, _diagnostics) = started_liveness_host();
    host.on_tick();
    host.overlay_reveal_probe_dirty = false;

    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: Point::new(200.0, 200.0),
    });
    assert!(
        host.overlay_reveal_probe_dirty,
        "MouseUp must mark overlay stack dirty so non-managed window occlusion refreshes"
    );

    // Floating window move via desired-state diff also marks overlay stack dirty
    // without scheduling a tiling reconcile.
    host.overlay_reveal_probe_dirty = false;
    let _ = host.scheduler.take_for_tick();
    let float_rect = rect(120.0, 120.0, 300.0, 300.0);
    let handle = host.platform_window(WindowId(1));
    host.engine
        .ledger_mut()
        .note_pending_kind(handle, None, LedgerWindowKind::Floating);
    host.engine.ledger_mut().record_settled(
        handle,
        WriteOutcome::Landed(float_rect),
        LedgerWindowKind::Floating,
    );
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), rect(320.0, 240.0, 300.0, 300.0));
    let _ = host.poll_geometry_diff_now();
    assert!(
        host.overlay_reveal_probe_dirty,
        "floating window move must mark overlay stack dirty"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_none_or(|m| !m.contains(slat_engine::DirtyReason::WindowMoved)),
        "floating window move must not schedule a tiling pullback"
    );
}
