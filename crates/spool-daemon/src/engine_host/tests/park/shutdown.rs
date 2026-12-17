//! Shutdown restore and the grace period before a window counts as vanished.

use super::super::*;
use crate::identity_bridge::surface_vec;
use spool_domain::LogicalWindowId;

#[test]
fn shutdown_restores_once_and_reuses_the_same_result() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0));
    let first = host.shutdown();
    assert!(first.restore_executed);
    assert_eq!(first.unrestored, 0);
    let writes = world.borrow().writes;
    let diagnostics_after_first = diagnostics.0.borrow().len();
    let second = host.shutdown();
    assert!(!second.restore_executed);
    assert_eq!(second.unrestored, first.unrestored);
    assert_eq!(world.borrow().writes, writes);
    assert_eq!(diagnostics.0.borrow().len(), diagnostics_after_first);
}

/// A quit with an unreadable window inventory cannot claim a clean restore,
/// even when the engine has no parked windows to fall back on: the pass never
/// learned which managed windows still need moving. The failure must reach
/// `ShutdownReport`, which is the value the quit RPC hands to the CLI.
#[test]
fn shutdown_reports_an_unreadable_restore_inventory_as_incomplete() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        // Snapshot waits cannot rescue this generation: the inventory stays
        // invalid for the whole pass, the way it did in the 0.77s quit run.
        world.fail_windows = true;
        world.fail_windows_until_snapshot_ensured = true;
    }

    let report = host.shutdown();

    assert!(report.restore_executed);
    assert!(
        report.unrestored > 0,
        "an unreadable inventory must not produce a clean quit: {report:?}"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "restore window enumeration failed"
                || event.message == "graceful restore incomplete"
        }),
        "the failure is visible in diagnostics as well as the RPC payload"
    );
}

#[test]
fn the_vanished_fact_clears_the_grace_period() {
    let (mut host, _world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());
    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.finish_standin_control_press(close_control_center()));
    assert!(host.controls_are_pending_for(WindowId(1)));

    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));

    assert!(
        !host.controls_are_pending_for(WindowId(1)),
        "the confirming fact ends the grace period without waiting for the timeout"
    );
}

/// Shutdown restore is a seam: the production composition root installs the
/// per-application parallel runner, and every other host keeps the sequential
/// default. This proves the lifecycle calls whichever runner is installed
/// instead of hard-coding one strategy.
#[test]
fn shutdown_restore_dispatches_to_the_installed_runner() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();

    let managed = host.spaces.managed_window_ids();
    let parked = host.spaces.parked_window_ids();
    assert_eq!(parked, vec![LogicalWindowId(1)]);

    type RestoreCalls = std::sync::Arc<std::sync::Mutex<Vec<(Vec<WindowId>, Vec<WindowId>)>>>;
    struct RecordingRunner(RestoreCalls);
    impl GracefulRestoreRunner for RecordingRunner {
        fn restore(&self, managed: &[WindowId], parked: &[WindowId]) -> usize {
            self.0
                .lock()
                .unwrap()
                .push((managed.to_vec(), parked.to_vec()));
            7
        }
    }

    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    host.restore_runner = Some(Box::new(RecordingRunner(std::sync::Arc::clone(&calls))));

    let report = host.shutdown();

    assert!(report.restore_executed);
    assert_eq!(
        report.unrestored, 7,
        "the installed runner's count is what quit reports"
    );
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        &[(surface_vec(&managed), surface_vec(&parked))],
        "the runner receives the engine's managed and parked projections"
    );
}
