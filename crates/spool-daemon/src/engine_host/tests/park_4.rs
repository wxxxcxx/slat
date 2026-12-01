use super::*;

#[test]
fn the_vanished_fact_clears_the_grace_period() {
    let (mut host, _world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));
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

    let managed = host.engine.managed_window_ids();
    let parked = host.engine.parked_window_ids();
    assert_eq!(parked, vec![WindowId(1)]);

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
        &[(managed, parked)],
        "the runner receives the engine's managed and parked projections"
    );
}
