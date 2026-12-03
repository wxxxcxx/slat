use super::*;

#[test]
fn pointer_gestures_outside_the_slot_drag_handle_remain_unowned() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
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
    host.start();
    let _ = install_slot_drag_tree(
        &mut host,
        &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    interaction.events.borrow_mut().clear();

    let frames_before = world.borrow().frames.clone();
    let reads_before = world.borrow().reads;
    let writes_before = world.borrow().interactive_writes;
    let regular_writes_before = world.borrow().writes;
    let chain_before = current_view(&host.spaces).window_chain().window_ids();
    let profile_before = current_view(&host.spaces).slot_profile().clone();
    let focus_before = current_view(&host.spaces).focus_owner();
    let handle = slot_drag_handle(&host);
    let content_point = Point::new(
        handle.slot_rect.origin.x + handle.slot_rect.size.width / 2.0,
        handle.slot_rect.origin.y + handle.slot_rect.size.height / 2.0,
    );
    let titlebar_point = Point::new(
        handle.slot_rect.origin.x + handle.slot_rect.size.width * 0.25,
        handle.slot_rect.origin.y + 10.0,
    );
    // Release over a *different* Slot: a native drag crossing another Slot must
    // not be armed, committed, or cancelled by Slot Drag.
    let target_frame = world.borrow().frames[&WindowId(3)];
    let target_point = Point::new(
        target_frame.origin.x + target_frame.size.width / 2.0,
        target_frame.origin.y + target_frame.size.height / 2.0,
    );
    assert!(!handle.slot_rect.contains(target_point));

    for start in [content_point, titlebar_point] {
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Local,
            point: start,
        });
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point: target_point,
        });
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Local,
            point: target_point,
        });
    }

    assert!(host.slot_drag.is_none(), "native drags never own Slot Drag");
    assert!(!host.split_handle_drag.is_active());
    assert_eq!(world.borrow().frames, frames_before);
    assert_eq!(world.borrow().interactive_writes, writes_before);
    assert_eq!(
        world.borrow().writes,
        regular_writes_before,
        "native drags crossing another Slot perform no settled layout"
    );
    assert_eq!(
        world.borrow().reads,
        reads_before,
        "native drags outside the Slot Drag Handle never snapshot windows"
    );
    let view = current_view(&host.spaces);
    assert_eq!(view.window_chain().window_ids(), chain_before);
    assert_eq!(view.slot_profile(), &profile_before);
    assert_eq!(view.focus_owner(), focus_before);
    assert!(host.scheduler.take_for_tick().is_none());
    let events = interaction.events.borrow();
    assert!(!events.iter().any(|event| event == "cursor:ClosedHand"));
    assert!(
        !presented_drag_state(&world),
        "native drags never present a backdrop state"
    );
    assert!(
        !events
            .iter()
            .any(|event| event.starts_with("slot-handle:")
                && !event.starts_with("slot-handle-hide:")),
        "native drags never move or replace the Slot Drag Handle: {events:?}"
    );
}

/// Ticket 07 / Q9: a Split Handle drag takes over only its own cascade. A
/// window outside it keeps animating while the gesture runs, and its landing
/// touches no covered window — follow and transition clocks coexist on one
/// Space without geometric interference.
#[test]
fn a_split_handle_drag_leaves_transitions_outside_its_cascade_running() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let mut standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();

    // Seed one park-path flight per window through the real decision body
    // (the amended predicate routes only limit-violating targets to the
    // park path): the flying set is what the gesture must leave alone
    // (ADR-0044 §6).
    let mut targets = BTreeMap::new();
    for index in 0..3 {
        let window_id = WindowId(index + 1);
        let from = desktop_state
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .unwrap()
            .frame
            .unwrap();
        let to = Rect::new(
            from.origin.x.max(60.0) - 60.0,
            from.origin.y,
            from.size.width,
            from.size.height,
        );
        targets.insert(window_id, to);
        seed_stand_in_flight(&mut host, &writer, &mut standins, window_id, from, to);
    }
    assert_eq!(
        host.presentation.animated_windows(),
        BTreeSet::from([WindowId(1), WindowId(2), WindowId(3)]),
        "precondition: every seeded flight runs"
    );

    let display = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.spaces).spine_tree().clone();
    let placements = spool_domain::split_handle_placements(&tree, display);
    let handle = placements
        .iter()
        .find(|placement| {
            tree.find_node(placement.split_id)
                .is_some_and(|node| node.all_leaves().len() == 2)
        })
        .expect("the three-window tree has an inner Split handle")
        .clone();
    let cascade: BTreeSet<WindowId> = tree
        .find_node(handle.split_id)
        .unwrap()
        .all_leaves()
        .into_iter()
        .map(|(_, window_id)| window_id)
        .collect();
    let outside: BTreeSet<WindowId> = host
        .presentation
        .animated_windows()
        .difference(&cascade)
        .copied()
        .collect();
    assert_eq!(
        cascade,
        BTreeSet::from([WindowId(2), WindowId(3)]),
        "precondition: the inner Split's cascade is the two lower windows"
    );
    assert_eq!(
        outside,
        BTreeSet::from([WindowId(1)]),
        "precondition: the flown outside window is window 1"
    );

    let point = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point,
    });
    assert_eq!(
        host.presentation.animated_windows(),
        BTreeSet::from([WindowId(1), WindowId(2), WindowId(3)]),
        "ADR-0044 §6: the gesture takes nothing over — every flight keeps running"
    );

    let presentations_before_drag = standins.presentations.borrow().len();
    let writes_before_tick = writer.writes().borrow().len();
    // The inner Split is vertical, so the gesture's ratio axis is y.
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(point.x, point.y + 10.0),
    });
    assert_eq!(
        &standins.presentations.borrow()[presentations_before_drag..],
        &[][..],
        "a drag tick presents nothing: the follow clock is retired"
    );
    assert_eq!(
        writer.writes().borrow().len(),
        writes_before_tick,
        "a drag tick writes nothing"
    );

    // The flights complete while the gesture is live: the completion
    // mailbox is engine work, not gesture work, so drains inside the drag
    // land them — alone, on their own newest targets, without any write
    // from the gesture itself (two clocks, one Space, no interference).
    // One landing per boundary, so drain until idle.
    while !host.presentation.is_idle() {
        host.drain_transition_completions();
    }
    let writes = writer.writes().borrow().clone();
    let landed = &writes[writes_before_tick..];
    let landing_writes: BTreeSet<WindowId> = landed.iter().map(|write| write.window_id).collect();
    assert_eq!(
        landing_writes,
        BTreeSet::from([WindowId(1), WindowId(2), WindowId(3)]),
        "only the flights' own landings wrote: {landed:?}"
    );
    let place = landed
        .iter()
        .find(|write| write.window_id == WindowId(1) && write.kind.is_place())
        .expect("the outside window lands with a placement leg");
    assert_eq!(
        place.frame,
        Some(targets[&WindowId(1)]),
        "the outside window lands on the layout target it was flying toward"
    );
}

#[test]
fn split_handle_gate_still_closes_and_opens_through_producer_counts() {
    // R2 lock: the Split Handle path keeps its gate behavior through the
    // producer refactor.
    let (mut host, _world, _) = native_press_world();
    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.spaces.view(SpaceId(7)).unwrap().spine_tree();
    let handle = spool_domain::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two windows expose one split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    assert!(
        !host.scheduler.gates_open(),
        "the Split Handle drag still closes the drag gate"
    );
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: start,
    });
    assert!(
        host.scheduler.gates_open(),
        "the Split Handle release reopens the drag gate"
    );
}
