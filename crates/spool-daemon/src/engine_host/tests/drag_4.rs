use super::*;

/// Both cases are app windows at the Normal layer: a managed float and a
/// window Spool does not manage. Either one covers the target Slot, so the
/// drop is refused. System-level windows (the Space backdrop, the Dock, the
/// menu bar) are a different class and never occlude; see
/// `system_windowserver_windows_never_mask_a_slot_drag_target`.
#[test]
fn slot_drag_rejects_floating_and_ignored_window_occlusion() {
    for (occluder, floating) in [(WindowId(5), true), (WindowId(6), false)] {
        let interaction = RecordingInteraction::default();
        let (mut host, world, _) = host_with_state_components(
            Box::new(TestStandIns::default()),
            Box::new(interaction.clone()),
        );
        world
            .borrow_mut()
            .windows
            .insert(0, scripted_window(occluder.0));
        world
            .borrow_mut()
            .windows
            .extend([scripted_window(3), scripted_window(4)]);
        for window_id in [WindowId(3), WindowId(4), occluder] {
            world
                .borrow_mut()
                .spaces
                .insert(window_id, vec![SpaceId(7)]);
        }
        host.start();
        let _ = install_slot_drag_tree(
            &mut host,
            &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
        );
        if floating {
            host.engine.add_floating_window(occluder);
        }

        let display = host.target_display().unwrap();
        let tree = current_view(&host.engine).spine_tree();
        let target_node = tree
            .all_leaves()
            .into_iter()
            .find_map(|(node, window)| (window == WindowId(3)).then_some(node))
            .unwrap();
        let target_rect = tree.compute_layout(display.visible_frame)[&target_node];
        if let Some(window) = world
            .borrow_mut()
            .windows
            .iter_mut()
            .find(|window| window.id() == occluder)
        {
            window.window.cg_bounds = Some(target_rect);
            window.window.layer = WindowLayer::Normal;
            window.frame = Some(target_rect);
        }
        host.apply_current_layout();
        absorb_settled_layout_echoes(&mut host);
        let _ = host.scheduler.take_for_tick();
        interaction.events.borrow_mut().clear();

        let chain_before = current_view(&host.engine).window_chain().window_ids();
        let writes_before = world.borrow().interactive_writes;
        let handle = slot_drag_handle(&host);
        let handle_center = Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        );
        let target_center = Point::new(
            target_rect.origin.x + target_rect.size.width / 2.0,
            target_rect.origin.y + target_rect.size.height / 2.0,
        );

        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Local,
            point: handle_center,
        });
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point: target_center,
        });
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Local,
            point: target_center,
        });

        assert_eq!(
            current_view(&host.engine).window_chain().window_ids(),
            chain_before,
            "occluder {occluder:?} must prevent a Slot swap"
        );
        assert_eq!(world.borrow().interactive_writes, writes_before);
        assert!(!last_backdrop_has_drag_state(&world));
    }
}

pub(crate) fn native_press_mouse_down(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    point: Point,
) {
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point,
    });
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

    // Spool's own windows (stand-ins, overlays) are excluded the same way:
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
        "a press that reached a Spool-owned window must not arm a native press"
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
    let stand_ins = TestStandIns {
        stand_in: Some((WindowId(1), Rect::new(0.0, 25.0, 500.0, 750.0))),
    };
    let (mut host, world, _) = host_with_state_and_stand_ins(Box::new(stand_ins));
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
        mark.contains(spool_domain::DirtyReason::WindowMoved),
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
        modifiers: spool_domain::KeyModifiers::empty(),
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
    assert!(mark.contains(spool_domain::DirtyReason::WindowMoved));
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
