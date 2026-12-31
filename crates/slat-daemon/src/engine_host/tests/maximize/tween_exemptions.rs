//! Maximize entry and exit writes are submitted for write settlement.

use super::super::*;

/// With the tween-capable configuration both the Maximize target and its parked
/// neighbour submit their writes to the write settlement confirmer, so the
/// desired-state ledger records the confirmed frames once they settle.
#[test]
fn maximize_entry_submits_target_and_parked_neighbour_writes_for_settlement() {
    let (mut host, world, _) = animated_maximize_host();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.request_reconcile(),
        slat_engine::ManualReconcileOutcome::Ran,
        "the pre-maximize geometry settles so the target has a remembered frame"
    );

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );

    assert!(
        host.write_is_pending(WindowId(1)),
        "the maximize target write is submitted for settlement"
    );
    assert!(
        host.write_is_pending(WindowId(2)),
        "the parked neighbour write is submitted for settlement"
    );
}

/// Exiting Maximize restores the same windows and submits the restored target's
/// write for settlement.
#[test]
fn maximize_exit_submits_the_restored_target_write_for_settlement() {
    let (mut host, world, _) = animated_maximize_host();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.request_reconcile(),
        slat_engine::ManualReconcileOutcome::Ran
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );

    host.forget_desired_tracking(WindowId(1));
    host.forget_desired_tracking(WindowId(2));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Exited,
        }
    );

    assert!(
        host.write_is_pending(WindowId(1)),
        "the restored target write is submitted for settlement"
    );
}

/// With `layoutTransitionAnimation = false` the Maximize pass stays on the
/// instant baseline and submits the same write settlement as the animated one.
#[test]
fn maximize_with_animation_disabled_submits_the_target_write_for_settlement() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.request_reconcile(),
        slat_engine::ManualReconcileOutcome::Ran
    );

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );

    assert!(
        host.write_is_pending(WindowId(1)),
        "the instant maximize write is submitted for settlement"
    );
}

/// A two-window Engine Host with both animation switches on (the product
/// defaults) and no Space padding, so the Maximize target lands exactly on the
/// display's visible frame.
fn animated_maximize_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    host_with_state_and_config(
        LayoutConfig {
            layout_transition_animation: true,
            layout_transition_duration_ms: 300,
            ..LayoutConfig::default()
        },
        TestStandIns::default().into(),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    )
}
