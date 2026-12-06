//! Which Maximize entry and exit writes arm the animation guard.

use super::super::*;

/// The tween-capable configuration: a Maximize press ticks the target with the
/// application's own animation, so its write arms the bounded 400 ms
/// compositor-check exemption while the parked neighbours keep the instant
/// burst (an EUI-suppressing park must not tween).
#[test]
fn maximize_entry_arms_the_animation_guard_for_the_target_only() {
    let (mut host, world, _) = animated_maximize_host();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.request_reconcile(),
        spool_domain::ManualReconcileOutcome::Ran,
        "the pre-maximize geometry settles so the target has a remembered frame"
    );
    host.echo_ledger.clear();

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let target_echo = host
        .echo_ledger
        .round_state(WindowId(1))
        .expect("the animated maximize write armed an echo round");
    assert!(
        target_echo.exempt_tween,
        "the maximized target keeps the animation guard"
    );
    let remaining = target_echo.suppress_until.duration_since(Instant::now());
    assert!(
        remaining >= Duration::from_millis(300),
        "the exemption covers the tween's measured bound: {remaining:?}"
    );
    let neighbour_echo = host
        .echo_ledger
        .round_state(WindowId(2))
        .expect("the parked neighbour armed its own echo round");
    assert!(
        !neighbour_echo.exempt_tween,
        "a parked neighbour keeps the instant burst, never the animation guard"
    );
}

/// Exiting Maximize restores the same windows: the target tweens back to its
/// return frame and arms the exemption again, so the exit's own bounds read and
/// the next reconcile judge the settled frame rather than a mid-flight one.
#[test]
fn maximize_exit_arms_the_animation_guard_for_the_restored_target() {
    let (mut host, world, _) = animated_maximize_host();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.request_reconcile(),
        spool_domain::ManualReconcileOutcome::Ran
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    host.echo_ledger.clear();

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );

    let target_echo = host
        .echo_ledger
        .round_state(WindowId(1))
        .expect("the animated exit write armed an echo round");
    assert!(
        target_echo.exempt_tween,
        "the restored target keeps the animation guard"
    );
    let remaining = target_echo.suppress_until.duration_since(Instant::now());
    assert!(
        remaining >= Duration::from_millis(300),
        "the exemption covers the tween's measured bound: {remaining:?}"
    );
}

/// With `layoutTransitionAnimation = false` the Maximize passes stay on the
/// instant baseline: the target arms the landing burst, not the tween
/// exemption, and no animated write reaches the writer.
#[test]
fn maximize_arms_the_burst_not_the_animation_guard_when_animation_is_disabled() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.request_reconcile(),
        spool_domain::ManualReconcileOutcome::Ran
    );
    host.echo_ledger.clear();

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let target_echo = host
        .echo_ledger
        .round_state(WindowId(1))
        .expect("the instant maximize write armed an echo round");
    assert!(
        !target_echo.exempt_tween,
        "the disabled configuration writes instantly"
    );
    assert!(
        target_echo.suppress_until <= Instant::now() + LAYOUT_GEOMETRY_ECHO_BURST,
        "the instant path arms the short landing burst, not the 400 ms tween"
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
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    )
}
