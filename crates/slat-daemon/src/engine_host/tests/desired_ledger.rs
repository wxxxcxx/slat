//! Desired-state ledger, write settlement confirmer integration, and
//! geometry polling diff.

use super::*;
use crate::engine_host::desired::{DesiredDiff, DesiredStateLedger, DesiredWindowKind};
use crate::engine_host::reconcile::LIVENESS_POLL_INTERVAL;
use slat_platform::WriteOutcome;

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
fn desired_ledger_matches_exact_and_within_tolerance_and_detects_drift() {
    let mut ledger = DesiredStateLedger::new(ProcessId(9999));
    let id = WindowId(1);
    let target = rect(100.0, 50.0, 500.0, 600.0);
    ledger.record_settled(id, WriteOutcome::Landed(target), DesiredWindowKind::Tiled);

    assert_eq!(ledger.diff_window(id, target, false), DesiredDiff::Matched);
    // Within tolerance: origin <= 1pt, size <= 2pt.
    assert_eq!(
        ledger.diff_window(id, rect(101.0, 49.0, 502.0, 598.0), false),
        DesiredDiff::Matched
    );
    // Beyond tolerance: drifted.
    assert!(matches!(
        ledger.diff_window(id, rect(120.0, 50.0, 500.0, 600.0), false),
        DesiredDiff::Drifted { .. }
    ));
}

#[test]
fn desired_ledger_skips_pending_writes_and_suspends_unstable_until_two_identical_polls() {
    let mut ledger = DesiredStateLedger::new(ProcessId(9999));
    let id = WindowId(2);
    let target = rect(0.0, 0.0, 400.0, 400.0);
    ledger.record_settled(id, WriteOutcome::Landed(target), DesiredWindowKind::Tiled);

    // Pending write skips diff even when observed differs.
    assert_eq!(
        ledger.diff_window(id, rect(250.0, 0.0, 400.0, 400.0), true),
        DesiredDiff::SkippedPending
    );

    // Unstable suspends diff until two consecutive polls match.
    let mid1 = rect(150.0, 0.0, 400.0, 400.0);
    let mid2 = rect(220.0, 0.0, 400.0, 400.0);
    ledger.record_settled(id, WriteOutcome::Unstable(mid1), DesiredWindowKind::Tiled);
    assert_eq!(
        ledger.diff_window(id, mid2, false),
        DesiredDiff::SkippedUnstable
    );
    assert_eq!(
        ledger.diff_window(id, mid2, false),
        DesiredDiff::ResumedStable { settled: mid2 }
    );
    assert_eq!(ledger.diff_window(id, mid2, false), DesiredDiff::Matched);
}

#[test]
fn desired_ledger_handles_parked_clamped_and_floating_window_classes() {
    let mut ledger = DesiredStateLedger::new(ProcessId(9999));

    // Parked / SnapshotProxy tracks the actual parked frame (`visible == false`).
    let parked_id = WindowId(10);
    let park_rect = rect(-1000.0, 800.0, 400.0, 500.0);
    ledger.record_settled(
        parked_id,
        WriteOutcome::Landed(park_rect),
        DesiredWindowKind::Parked,
    );
    assert!(!ledger.entry(parked_id).unwrap().visible);
    assert_eq!(
        ledger.diff_window(parked_id, park_rect, false),
        DesiredDiff::Matched
    );
    assert!(matches!(
        ledger.diff_window(parked_id, rect(100.0, 100.0, 400.0, 500.0), false),
        DesiredDiff::Drifted { .. }
    ));

    // Constrained / clamped window records the actual clamped frame, not slot.
    let clamped_id = WindowId(11);
    let clamped_actual = rect(0.0, 0.0, 480.0, 600.0);
    ledger.record_settled(
        clamped_id,
        WriteOutcome::Clamped(clamped_actual),
        DesiredWindowKind::Tiled,
    );
    assert_eq!(
        ledger.diff_window(clamped_id, clamped_actual, false),
        DesiredDiff::Matched
    );

    // Floating window accepts external user moves and updates desired frame.
    let float_id = WindowId(12);
    let float_initial = rect(100.0, 100.0, 300.0, 300.0);
    let float_moved = rect(350.0, 220.0, 300.0, 300.0);
    ledger.record_settled(
        float_id,
        WriteOutcome::Landed(float_initial),
        DesiredWindowKind::Floating,
    );
    assert_eq!(
        ledger.diff_window(float_id, float_moved, false),
        DesiredDiff::FloatingAccepted {
            previous: float_initial,
            observed: float_moved,
        }
    );
    // Subsequent poll at the new position matches without drift.
    assert_eq!(
        ledger.diff_window(float_id, float_moved, false),
        DesiredDiff::Matched
    );
}

#[test]
fn own_process_windows_never_enter_desired_ledger() {
    let own_pid = ProcessId(4242);
    let mut ledger = DesiredStateLedger::new(own_pid);
    let own_win = WindowId(77);
    ledger.note_pending_kind(own_win, Some(own_pid), DesiredWindowKind::Tiled);
    ledger.seed_if_absent(
        own_win,
        own_pid,
        rect(0.0, 0.0, 100.0, 100.0),
        DesiredWindowKind::Tiled,
    );
    assert!(ledger.entry(own_win).is_none());
    assert_eq!(ledger.len(), 0);
}

#[test]
fn shadow_run_confirms_writes_and_detects_real_drift_without_missing() {
    let (mut host, world, _diagnostics) = started_liveness_host();
    // Advance one tick so startup writes settle in `write_confirmer` -> `desired_ledger`.
    host.on_tick();
    assert!(
        host.write_confirmer.is_empty(),
        "startup writes whose WindowServer bounds match target settle on tick 1"
    );
    assert!(
        host.desired_ledger.entry(WindowId(1)).is_some(),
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
    assert!(mark.contains(slat_domain::DirtyReason::WindowMoved));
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
    assert!(mark.contains(slat_domain::DirtyReason::WindowMoved));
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
            .is_none_or(|m| !m.contains(slat_domain::DirtyReason::WindowMoved)),
        "layout command write must not trigger geometry dirty while pending settlement"
    );
    host.on_tick();
    assert!(
        host.scheduler
            .take_for_tick()
            .is_none_or(|m| !m.contains(slat_domain::DirtyReason::WindowMoved)),
        "settled layout command write must not trigger geometry dirty"
    );

    let _ = host.execute(EngineCommand::Swap(FocusDirection::Left));
    host.on_tick();
    assert!(
        host.scheduler
            .take_for_tick()
            .is_none_or(|m| !m.contains(slat_domain::DirtyReason::WindowMoved)),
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
    assert!(host.write_confirmer.is_empty());

    // Mark the AX snapshot pending so a full reconcile would defer/fail at the
    // snapshot gate; the pre-snapshot fast path must short-circuit before it.
    world.borrow_mut().snapshot_pending = true;
    let reads_before = world.borrow().reads;
    let reconciles_before = host.completed_reconciles;

    host.scheduler
        .mark_dirty(slat_domain::DirtyReason::WindowMoved);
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
        .mark_dirty(slat_domain::DirtyReason::WindowAppeared);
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
        .mark_dirty(slat_domain::DirtyReason::WindowMoved);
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
    host.desired_ledger
        .note_pending_kind(WindowId(1), None, DesiredWindowKind::Floating);
    host.desired_ledger.record_settled(
        WindowId(1),
        WriteOutcome::Landed(float_rect),
        DesiredWindowKind::Floating,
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
            .is_none_or(|m| !m.contains(slat_domain::DirtyReason::WindowMoved)),
        "floating window move must not schedule a tiling pullback"
    );
}
