//! The native press gate, its manual reconcile overrides and gate ordering.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn manual_reconcile_queues_behind_a_gate_and_disabled_does_no_work() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.set_gate(ReconcileGate::Dragging, false);
    let reads = world.borrow().reads;
    let writes = world.borrow().writes;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Queued);
    assert_eq!(world.borrow().reads, reads);
    assert_eq!(world.borrow().writes, writes);

    host.set_gate(ReconcileGate::Dragging, true);
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    let reads = world.borrow().reads;
    let writes = world.borrow().writes;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Disabled);
    assert_eq!(world.borrow().reads, reads);
    assert_eq!(world.borrow().writes, writes);
}

#[test]
fn a_native_press_on_a_managed_window_closes_the_drag_gate() {
    let (mut host, _world, _diagnostics) = native_press_world();
    let press_point = Point::new(250.0, 400.0);

    native_press_mouse_down(&mut host, press_point);

    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the press half closes the drag gate: dirty facts must not run a pass"
    );
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a moved fact during the native drag must not trigger the settled pass"
    );
    // A press arms silently: only the release, the cancel and the overdue
    // diagnostic report, so an ordinary click on a managed window stays quiet.
}

#[test]
fn a_press_on_an_unmanaged_or_own_window_never_closes_the_gate() {
    let (mut host, world, _) = native_press_world();
    // Window 3 is on screen but not a member of any Known Space.
    world.borrow_mut().hit_test_order = vec![hit_test_window(
        WindowId(3),
        WindowLayer::Normal,
        Rect::new(0.0, 25.0, 500.0, 750.0),
        false,
    )];
    let press_point = Point::new(250.0, 400.0);

    native_press_mouse_down(&mut host, press_point);

    assert!(
        host.native_press.is_none(),
        "an unmanaged topmost window must not arm a native press"
    );
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler.take_for_tick().is_some(),
        "without a press the moved fact reconciles as before"
    );

    // Slat's own windows (stand-ins, overlays) are excluded the same way:
    // the pid filter keeps their presses from gating the engine. The fake's
    // `own` flag stamps pid 999, but the daemon compares against the real
    // process id, so the window's pid is set directly.
    let (mut host, world, _) = native_press_world();
    let own_window = {
        let mut window = hit_test_window(
            WindowId(1),
            WindowLayer::Normal,
            Rect::new(0.0, 25.0, 500.0, 750.0),
            true,
        );
        window.pid = ProcessId(std::process::id() as i32);
        window
    };
    world.borrow_mut().hit_test_order = vec![own_window];
    native_press_mouse_down(&mut host, press_point);
    assert!(
        host.native_press.is_none(),
        "a press that reached a Slat-owned window must not arm a native press"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "no dirty facts yet"
    );

    // The window the press landed on is the front-to-back first window whose
    // bounds contain the point. An unmanaged window in front of a managed one
    // receives the press, so the managed window behind it must not gate.
    let (mut host, world, _) = native_press_world();
    world.borrow_mut().hit_test_order = vec![
        hit_test_window(
            WindowId(3),
            WindowLayer::Normal,
            Rect::new(0.0, 25.0, 500.0, 750.0),
            false,
        ),
        hit_test_window(
            WindowId(1),
            WindowLayer::Normal,
            Rect::new(0.0, 25.0, 500.0, 750.0),
            false,
        ),
    ];
    native_press_mouse_down(&mut host, press_point);
    assert!(
        host.native_press.is_none(),
        "a press the WindowServer delivered to the unmanaged front window must not arm a native press"
    );
    assert!(host.scheduler.gates_open());
}

#[test]
fn a_stand_in_under_the_pointer_never_arms_a_native_press() {
    let (mut host, world, _) = host_with_state_and_stand_ins(TestStandIns::default().into());
    world.borrow_mut().displays = vec![DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(7)),
        name: "Main".into(),
        is_active: true,
    }];
    host.start();
    install_drag_tree(&mut host);
    host.standins.present(
        LogicalWindowId(1),
        Rect::new(0.0, 25.0, 500.0, 750.0),
        StandInContent::Snapshot(None),
    );
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().hit_test_order = vec![hit_test_window(
        WindowId(1),
        WindowLayer::Normal,
        Rect::new(0.0, 25.0, 500.0, 750.0),
        false,
    )];
    let press_point = Point::new(250.0, 400.0);

    native_press_mouse_down(&mut host, press_point);

    assert!(
        host.native_press.is_none(),
        "a stand-in hit at the press point must be excluded from the native press"
    );
}

#[test]
fn mouse_up_after_a_native_drag_converges_in_one_pass() {
    let (mut host, world, diagnostics) = native_press_world();
    let press_point = Point::new(250.0, 400.0);
    native_press_mouse_down(&mut host, press_point);
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(host.scheduler.take_for_tick().is_none());
    let writes_before_release = world.borrow().writes;

    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: Point::new(450.0, 400.0),
    });

    assert!(
        host.native_press.is_none(),
        "MouseUp releases the native press"
    );
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("the next tick after MouseUp runs the convergence pass");
    assert!(
        mark.contains(slat_engine::DirtyReason::WindowMoved),
        "the drag's end state converges: {mark:?}"
    );
    host.on_tick();
    assert!(
        world.borrow().writes > writes_before_release,
        "the convergence pass writes the window back into its Slot"
    );
    let messages: Vec<String> = diagnostics
        .0
        .borrow()
        .iter()
        .map(|event| event.message.clone())
        .collect();
    assert!(
        messages.iter().any(|m| m == "native drag press released"),
        "the release is diagnosed: {messages:?}"
    );
}

#[test]
fn a_second_mouse_down_while_a_native_press_is_live_is_refused() {
    let (mut host, _world, _) = native_press_world();
    let press_point = Point::new(250.0, 400.0);
    native_press_mouse_down(&mut host, press_point);
    let first_press = host.native_press.unwrap();

    // A second MouseDown (two-finger tap, synthetic duplicate) must not arm a
    // second press: its MouseUp would reopen the gate under the first drag.
    native_press_mouse_down(&mut host, press_point);

    assert_eq!(
        host.native_press.map(|press| press.window_id),
        Some(first_press.window_id),
        "the first press stays armed and owns the gate half"
    );
    assert!(host.native_press.unwrap().started_at == first_press.started_at);

    // The first MouseUp releases everything: the gate opens on the release
    // of the only live producer, not on a stale second state.
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: press_point,
    });
    assert!(host.native_press.is_none());
    assert!(
        host.scheduler.gates_open(),
        "the gate opens after the single live press releases"
    );
}

#[test]
fn mouse_up_ordering_with_slot_drag_keeps_producers_independent() {
    // The begin guard makes a native press and a Slot Drag mutually
    // exclusive, so a MouseUp while a Slot Drag is live releases the drag's
    // half, never the press's. Ordering assert: the slot branch returns
    // before the press branch can run.
    let (mut host, _world, _) = native_press_world();
    let slot_handle = slot_drag_handle(&host);
    let slot_point = slot_handle.click_point().unwrap();
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: slot_point,
    });
    assert!(
        host.slot_drag.is_some() && host.native_press.is_none(),
        "a Local handle click arms the Slot Drag, not a native press"
    );
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: slot_point,
    });
    assert!(
        host.slot_drag.is_none() && host.native_press.is_none(),
        "the slot branch releases only its own half"
    );
    assert!(
        host.scheduler.gates_open(),
        "both producers released: the gate is open"
    );
}

#[test]
fn cancel_all_pointer_interactions_releases_a_native_press() {
    let (mut host, _world, diagnostics) = native_press_world();
    let press_point = Point::new(250.0, 400.0);
    native_press_mouse_down(&mut host, press_point);
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(host.scheduler.take_for_tick().is_none());

    host.cancel_all_pointer_interactions();

    assert!(
        host.native_press.is_none(),
        "the cancel path clears the press"
    );
    assert!(
        host.scheduler.gates_open(),
        "the cancel path reopens the gate"
    );
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("the moved fact survived the gated interval");
    assert!(mark.contains(slat_engine::DirtyReason::WindowMoved));
    let messages: Vec<String> = diagnostics
        .0
        .borrow()
        .iter()
        .map(|event| event.message.clone())
        .collect();
    assert!(
        messages.iter().any(|m| m == "native drag press canceled"),
        "the cancel is diagnosed: {messages:?}"
    );
}

#[test]
fn a_space_change_outside_the_press_space_cancels_the_native_press() {
    let (mut host, _world, _) = native_press_world();
    let press_point = Point::new(250.0, 400.0);
    native_press_mouse_down(&mut host, press_point);
    assert!(host.native_press.is_some());

    // The press's Space is no longer visible: the event path must release
    // the press (this is the only live self-healing while the pass is gated).
    host.cancel_pointer_interactions_not_visible(&BTreeSet::from([SpaceId(8)]));

    assert!(host.native_press.is_none());
    assert!(host.scheduler.gates_open());

    // A press whose Space is still visible survives.
    let (mut host, _world, _) = native_press_world();
    native_press_mouse_down(&mut host, press_point);
    host.cancel_pointer_interactions_not_visible(&BTreeSet::from([SpaceId(7)]));
    assert!(
        host.native_press.is_some(),
        "the visible Space keeps the live press"
    );
}

#[test]
fn an_unreadable_hit_test_order_leaves_the_gate_open() {
    let (mut host, world, diagnostics) = native_press_world();
    world.borrow_mut().fail_hit_test_order = true;
    let press_point = Point::new(250.0, 400.0);

    native_press_mouse_down(&mut host, press_point);

    assert!(
        host.native_press.is_none(),
        "an unreadable inventory must not arm a press"
    );
    assert!(
        host.scheduler.gates_open(),
        "read failure degrades to the pre-fix behavior, never to a stuck gate"
    );
    let events = diagnostics.0.borrow();
    assert!(
        events
            .iter()
            .any(|event| event.message == "window hit-test order unreadable"),
        "the read failure is visible: {events:?}"
    );
}

#[test]
fn manual_reconcile_forces_the_native_press_gate_open() {
    let (mut host, world, diagnostics) = native_press_world();
    let press_point = Point::new(250.0, 400.0);
    native_press_mouse_down(&mut host, press_point);
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(host.scheduler.take_for_tick().is_none());
    let writes_before = world.borrow().writes;

    assert!(
        host.force_release_drag_gate(),
        "the closed gate is reported as force-released"
    );
    assert!(host.native_press.is_none());
    assert!(
        host.scheduler.gates_open(),
        "the user request reopens the gate even mid-drag"
    );
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    host.on_tick();
    assert!(
        world.borrow().writes > writes_before,
        "the convergence the user asked for runs immediately"
    );
    let messages: Vec<String> = diagnostics
        .0
        .borrow()
        .iter()
        .map(|event| event.message.clone())
        .collect();
    assert!(
        messages
            .iter()
            .any(|m| m == "drag gate force-released by user request"),
        "the force release is diagnosed: {messages:?}"
    );

    // An open gate is a no-op force release: no duplicate diagnostic.
    let notice_count = diagnostics.0.borrow().len();
    assert!(!host.force_release_drag_gate());
    assert_eq!(diagnostics.0.borrow().len(), notice_count);
}

#[test]
fn a_force_release_keeps_a_live_slot_drag_gated() {
    // The user's manual reconcile outranks the application-owned native drag,
    // but a Slot Drag is a Slat-owned interaction: its "exactly one
    // interactive layout at the commit" contract must survive a queued
    // reconcile, so the force release only clears the native press half.
    let (mut host, _world, _) = native_press_world();
    let slot_handle = slot_drag_handle(&host);
    let slot_point = slot_handle.click_point().unwrap();
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: slot_point,
    });
    assert!(host.slot_drag.is_some());
    assert!(!host.scheduler.gates_open());

    assert!(host.force_release_drag_gate());

    assert!(
        !host.scheduler.gates_open(),
        "the live Slot Drag keeps its half: the gate stays closed"
    );
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: slot_point,
    });
    assert!(
        host.scheduler.gates_open(),
        "the Slot Drag's own release reopens the gate"
    );
}
