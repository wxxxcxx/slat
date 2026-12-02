use super::*;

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
    // but a Slot Drag is a Spool-owned interaction: its "exactly one
    // interactive layout at the commit" contract must survive a queued
    // reconcile, so the force release only clears the native press half.
    let (mut host, _world, _) = native_press_world();
    let slot_handle = slot_drag_handle(&host);
    let slot_point = slot_handle.click_point().unwrap();
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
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

#[test]
fn the_e2e_debug_gate_rides_the_producer_counts() {
    // The e2e seam closes the drag gate without a gesture; a user-request
    // force release on the same RPC must clear it through the same counts
    // instead of leaving a stuck debug half behind.
    let (mut host, _world, _) = native_press_world();

    host.close_drag_gate_for_e2e();
    assert!(!host.scheduler.gates_open());
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the debug half gates exactly like a gesture half"
    );

    assert!(host.force_release_drag_gate());
    assert!(
        host.scheduler.gates_open(),
        "the debug half releases with the user request"
    );
}

#[test]
fn a_long_lived_native_press_reports_once_after_ten_seconds() {
    let (mut host, _world, diagnostics) = native_press_world();
    let press_point = Point::new(250.0, 400.0);
    native_press_mouse_down(&mut host, press_point);
    let press = host.native_press.unwrap();
    // Age the press past the diagnostic threshold without a wall-clock wait.
    host.native_press = Some(NativePress {
        started_at: Instant::now() - Duration::from_secs(11),
        ..press
    });

    host.on_tick();

    let overdue: Vec<_> = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "native drag press outlives expectation")
        .cloned()
        .collect();
    assert_eq!(
        overdue.len(),
        1,
        "the overdue press reports exactly once: {:?}",
        diagnostics.0.borrow()
    );
    assert!(
        overdue[0]
            .fields
            .get("remedy")
            .is_some_and(|remedy| remedy.contains("reconcile")),
        "the diagnostic names the manual reconcile remedy: {overdue:?}"
    );
    assert!(
        host.native_press.is_some() && host.scheduler.take_for_tick().is_none(),
        "the diagnostic does not clear the state or reopen the gate"
    );

    // The next tick does not repeat the report.
    let notice_count = diagnostics.0.borrow().len();
    host.on_tick();
    assert_eq!(diagnostics.0.borrow().len(), notice_count);
}

#[test]
fn a_fresh_native_press_reports_no_overdue_diagnostic() {
    let (mut host, _world, diagnostics) = native_press_world();
    let press_point = Point::new(250.0, 400.0);
    native_press_mouse_down(&mut host, press_point);

    host.on_tick();

    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .all(|event| event.message != "native drag press outlives expectation"),
        "a fresh press is not overdue"
    );
}

#[test]
fn native_drag_does_not_rewrite_the_window_until_mouse_up() {
    // The contract the pull-back defect broke, as a deterministic test: the
    // settled pass must not write the dragged window while the user holds
    // it, and must converge it in exactly one pass after MouseUp.
    let (mut host, world, _) = native_press_world();
    let press_point = Point::new(250.0, 400.0);
    native_press_mouse_down(&mut host, press_point);
    let writes_at_press = world.borrow().writes;

    // The user drags the window off its Slot; each OS event marks dirty.
    for _ in 0..3 {
        host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
        host.on_tick();
        assert_eq!(
            world.borrow().writes,
            writes_at_press,
            "no settled write may land while the drag is held"
        );
    }

    // MouseUp: the next open tick converges once.
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: Point::new(450.0, 400.0),
    });
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.on_tick();
    let converged = world.borrow().writes;
    assert!(
        converged > writes_at_press,
        "MouseUp converges the window in one pass"
    );
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.on_tick();
    let echoed = world.borrow().writes;
    assert_eq!(converged, echoed, "the convergence writes exactly once");
}

#[test]
fn slot_drag_gate_still_commits_one_interactive_layout_through_producer_counts() {
    // R2 lock: the producer refactor must not change the accepted Slot Drag
    // contract (RM-INPUT-002: exactly one interactive layout at commit).
    let (mut host, world, _) = native_press_world();
    world
        .borrow_mut()
        .windows
        .extend([scripted_window(3), scripted_window(4)]);
    for window_id in [WindowId(3), WindowId(4)] {
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(7)]);
    }
    let _ = install_slot_drag_tree(
        &mut host,
        &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    let tree = current_view(&host.engine).spine_tree();
    let (target_node, _) = tree
        .all_leaves()
        .into_iter()
        .find(|(_, window)| *window == WindowId(3))
        .unwrap();
    let target_rect =
        tree.compute_layout(host.target_display().unwrap().visible_frame)[&target_node];
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    let target_center = Point::new(
        target_rect.origin.x + target_rect.size.width / 2.0,
        target_rect.origin.y + target_rect.size.height / 2.0,
    );
    let interactive_before = world.borrow().interactive_writes;

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    assert!(
        !host.scheduler.gates_open(),
        "the Slot Drag still closes the drag gate"
    );
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    assert!(host.scheduler.gates_open());
    assert_eq!(
        world.borrow().interactive_writes - interactive_before,
        2,
        "exactly one interactive layout at the commit (two swapped windows)"
    );
}

#[test]
fn an_unreadable_hit_test_inventory_clears_the_difference_and_diagnoses_once() {
    let (mut host, world, interaction, diagnostics) = hover_handle_host();
    world.borrow_mut().fail_hit_test_order = true;
    host.on_window_fact(WindowFactChange::Moved(WindowId(9)));
    host.on_tick();
    host.present_current_interaction();

    let cleared = last_slot_handle_placement(&interaction);
    assert!(
        cleared.visible_rects.is_empty(),
        "an unreadable enumeration never silently keeps the old difference"
    );
    let failures = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "slot drag handle visibility unreadable")
        .count();
    assert_eq!(failures, 1, "one outage episode reports one line");

    host.on_window_fact(WindowFactChange::Moved(WindowId(9)));
    host.on_tick();
    host.present_current_interaction();
    assert_eq!(
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "slot drag handle visibility unreadable")
            .count(),
        1,
        "the same outage episode does not repeat the diagnostic"
    );
}

/// Item #132 ticket 03: the three grip states are color targets the daemon's
/// existing reveal machine and pointer path already drive — no new state
/// machine. The fake presenter must therefore see exactly this placement
/// sequence: rest (delivered, not revealed, non-empty difference), hover
/// (revealed after the enter delay), armed/pressed (revealed while the drag
/// gate holds), hover again on release, and rest after the pointer leaves and
/// the exit delay elapses.
pub(crate) mod slot_drag_grip_states {
    use super::super::*;
    use spool_domain::{SLOT_DRAG_HANDLE_ENTER_DELAY, SLOT_DRAG_HANDLE_EXIT_DELAY};

    pub(crate) fn revealed_sequence(interaction: &RecordingInteraction) -> Vec<bool> {
        interaction
            .slot_placements
            .borrow()
            .iter()
            .map(|placement| placement.revealed)
            .collect()
    }

    /// One daemon step may present more than once (the arm path presents and
    /// so does an explicit pass); the state checkpoint is that every delivery
    /// in the step carries the same verdict.
    pub(crate) fn assert_step_revealed(interaction: &RecordingInteraction, message: &str) {
        let sequence = revealed_sequence(interaction);
        assert!(!sequence.is_empty(), "{message}: no delivery");
        assert!(
            sequence.iter().all(|revealed| *revealed),
            "{message}: {sequence:?}"
        );
    }

    #[test]
    fn enter_down_up_and_leave_drive_the_three_grip_states_through_the_presenter() {
        let (mut host, _world, interaction, _diagnostics) = hover_handle_host();
        _world.borrow_mut().hit_test_order = vec![];
        host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
        host.on_tick();
        host.present_current_interaction();

        // Rest: the placement is delivered (the grip draws its rest color)
        // but not revealed, and the difference is non-empty.
        let rest = last_slot_handle_placement(&interaction);
        assert!(!rest.revealed, "before the reveal verdict the grip rests");
        assert!(
            !rest.visible_rects.is_empty(),
            "the rest grip is visible but inert: the difference still holds"
        );
        let point = handle_hit_point(&rest).expect("an unoccluded handle has a visible centre");

        // Enter: one pointer move plus one advance through the enter delay.
        interaction.slot_placements.borrow_mut().clear();
        let enter_at = Instant::now();
        host.slot_handle_presenter.pointer_moved(point, enter_at);
        host.slot_handle_presenter
            .advance(enter_at + SLOT_DRAG_HANDLE_ENTER_DELAY);
        host.present_current_interaction();
        assert_step_revealed(
            &interaction,
            "the enter verdict reveals the grip (hover color)",
        );

        // Down: the press arms the drag and re-presents; the machine is
        // frozen, so the delivery stays revealed (pressed color on the grip).
        interaction.slot_placements.borrow_mut().clear();
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Local,
            point,
        });
        assert!(host.slot_drag.is_some(), "the press arms the drag");
        host.present_current_interaction();
        assert_step_revealed(
            &interaction,
            "the armed drag keeps the grip revealed (pressed color)",
        );

        // Up: the drag ends over the handle; the hover verdict still holds.
        interaction.slot_placements.borrow_mut().clear();
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Local,
            point,
        });
        host.present_current_interaction();
        assert!(host.slot_drag.is_none(), "the release ends the drag");
        assert_step_revealed(
            &interaction,
            "the release over the handle returns the grip to hover",
        );

        // Leave: one pointer move out plus one advance through the exit
        // delay parks the machine back at rest.
        interaction.slot_placements.borrow_mut().clear();
        let leave_at = Instant::now();
        host.slot_handle_presenter
            .pointer_moved(Point::new(5000.0, 5000.0), leave_at);
        host.slot_handle_presenter
            .advance(leave_at + SLOT_DRAG_HANDLE_EXIT_DELAY);
        host.present_current_interaction();
        let sequence = revealed_sequence(&interaction);
        assert!(!sequence.is_empty(), "the exit verdict: no delivery");
        assert!(
            sequence.iter().all(|revealed| !revealed),
            "the exit verdict parks the grip back at rest: {sequence:?}"
        );
    }
}
