use super::*;

/// The Slot Drag MouseUp commit (interaction.rs's swap + interactive layout)
/// direct-writes the swapped windows into their new slots with animation
/// intent: the amended predicate (ADR-0044 §1, item #138) answers 放得下 for
/// both exchange targets — an exchange never parks — and the drag phase
/// itself never presents a stand-in follow (ticket 04, ADR-0040 open
/// question 4's boundary).
#[test]
fn a_slot_drag_mouseup_swap_animates_the_swapped_windows_into_their_new_slots() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    // Settle the startup layout before observing the drop.
    host.drain_transition_completions();
    // The pre-drop layout: a slot-drag swap exchanges two leaves without
    // changing any slot rectangle, so each window's target is the other's
    // live frame — the owner's exchange, direct-written.
    let pre_drop_frames: BTreeMap<_, _> = desktop_state
        .borrow()
        .windows
        .iter()
        .map(|live| (live.id(), live.frame.unwrap()))
        .collect();
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    // The drag phase (down → hover): zero stand-in presentations — the
    // gesture only paints the hover backdrop, no stand-in follows the
    // pointer. The synthetic drag walks the frozen targets only.
    for point in [
        Point::new(500.0, 300.0),
        Point::new(600.0, 350.0),
        Point::new(700.0, 400.0),
    ] {
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point,
        });
    }
    assert!(
        standins.presentations.borrow().is_empty(),
        "the drag phase never presents a stand-in follow"
    );

    // The MouseUp commit: the same engine calls the pointer path makes —
    // swap the chain contents, then the interactive layout. No live facts
    // are read (ADR-0014); the presentation is driven by the diff.
    assert!(
        host.spaces.swap_windows(WindowId(1), WindowId(3)),
        "the drag's source/target pair is swappable"
    );
    let report = host
        .apply_interactive_layout()
        .expect("the drop runs one interactive layout");

    // The commit direct-writes the two swapped windows with animation
    // intent: no park legs, no cover, no flight (ADR-0044 §1 amendment).
    let commit_writes: Vec<_> = writer.writes().borrow().clone();
    let written: BTreeSet<_> = commit_writes
        .iter()
        .filter(|write| write.kind.is_place())
        .map(|write| write.window_id)
        .collect();
    assert_eq!(
        written,
        BTreeSet::from([WindowId(1), WindowId(3)]),
        "the swap's two windows direct-write: {commit_writes:?}"
    );
    assert!(
        commit_writes.iter().all(|write| !write.kind.is_park()),
        "an exchange never parks: {commit_writes:?}"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no cover presents on the direct-write commit"
    );
    assert!(
        host.presentation.is_idle(),
        "the direct-write commit starts no flight"
    );

    // The layouts did not change: each window carries into the other's slot.
    let targets = current_layout_targets(&host);
    assert_eq!(targets[&WindowId(1)], pre_drop_frames[&WindowId(3)]);
    assert_eq!(targets[&WindowId(3)], pre_drop_frames[&WindowId(1)]);
    for place in commit_writes.iter().filter(|write| write.kind.is_place()) {
        assert_eq!(place.frame, Some(targets[&place.window_id]));
    }
    for window_id in [WindowId(1), WindowId(3)] {
        let live = desktop_state
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .unwrap()
            .frame
            .unwrap();
        assert_eq!(live, targets[&window_id], "the swap landed at the slot");
    }
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a successful drop still does not enqueue a settled reconcile"
    );
}

/// A drop onto windows whose flights are already running retargets them:
/// a running park-path flight redirects from the stand-in's current target
/// to the newest layout (one cancel + one animation call each, no new
/// park). The flights are seeded through the real presentation decision —
/// the amended predicate (item #138) routes only limit-violating targets
/// to the park path, so the mid-flight state is staged, not pass-produced.
fn layout_kind(write: &spool_testkit::ScriptedWrite) -> &'static str {
    if write.kind.is_place() {
        "place"
    } else if write.kind.is_park() {
        "park"
    } else {
        "other"
    }
}

#[test]
fn a_slot_drag_commit_mid_animation_retargets_the_running_timelines() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let recording = RecordingEngineStandIns::default();
    let mut standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    host.drain_transition_completions();
    writer.writes().borrow_mut().clear();
    standins.inner.presentations.borrow_mut().clear();

    // Seed one park-path flight per window through the real decision body,
    // toward each window's real layout slot (the state a running animation
    // episode presents to the next pass).
    let mut seeded_targets: BTreeMap<WindowId, Rect> = BTreeMap::new();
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
        seeded_targets.insert(window_id, to);
        seed_stand_in_flight(&mut host, &writer, &mut standins, window_id, from, to);
    }
    let writes_before_commit = writer.writes().borrow().len();

    // The drop lands mid-flight: the same swap + interactive commit. The
    // swapped pair's running flights redirect toward the post-swap slots —
    // the redirect is one cancel + one animation call each, no new park —
    // and the untouched window's flight keeps its target (same target
    // holds, ADR-0044 §3).
    assert!(
        host.spaces.swap_windows(WindowId(1), WindowId(3)),
        "the drag's source/target pair is swappable"
    );
    let report = host
        .apply_interactive_layout()
        .expect("the drop runs one interactive layout");
    assert_eq!(
        report.writes, 0,
        "the commit defers the real write to the landing"
    );

    // The redirect: two new animation calls (windows 1 and 3 retarget toward
    // the post-swap slots), each preceded by its own cancel; the untouched
    // window's flight is not re-issued (same target holds).
    let post_seed_flights = &standins.flights().clone()[3..];
    assert_eq!(
        post_seed_flights.len(),
        2,
        "two redirected flights, none for the held window: {post_seed_flights:?}"
    );
    // The flight targets after the commit: the redirected pair flies to the
    // post-swap slots; the held window keeps its seeded target (the
    // interactive commit's diff never moved it).
    let targets = current_layout_targets(&host);
    let mut flight_targets: BTreeMap<_, _> = post_seed_flights
        .iter()
        .map(|(window_id, rect, _)| (*window_id, *rect))
        .collect();
    for (window_id, rect, _) in post_seed_flights {
        assert_eq!(
            rect, &targets[window_id],
            "the redirect flies to the newest target"
        );
    }

    // The redirected flights land on the newest targets: one landing per
    // engine boundary (ticket 04), so drain until idle. The tracer's
    // completion mailbox is explicit: the platform callbacks fire for every
    // flying stand-in between boundaries.
    standins.complete(&[WindowId(1), WindowId(2), WindowId(3)]);
    let mut drains = 0;
    while !host.presentation.is_idle() {
        drains += 1;
        assert!(drains < 20, "drain never converges (iterations: {drains})");
        host.drain_transition_completions();
    }
    let writes = writer.writes().borrow().clone();
    let post_commit = &writes[writes_before_commit..];
    let places: Vec<_> = post_commit
        .iter()
        .filter(|write| write.kind.is_place())
        .collect();
    assert_eq!(
        places.len(),
        3,
        "every flying window lands exactly once (two redirects plus the held one): {places:?}"
    );
    for place in &places {
        let expected = if flight_targets.contains_key(&place.window_id) {
            flight_targets[&place.window_id]
        } else {
            // The held window (its seeded flight completed): it lands on the
            // target its own flight carried, the seed's target.
            seeded_targets[&place.window_id]
        };
        assert_eq!(
            place.frame,
            Some(expected),
            "the landing writes the flight's own newest target: {places:?}"
        );
        let live = desktop_state
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == place.window_id)
            .unwrap()
            .frame
            .unwrap();
        assert_eq!(live, place.frame.expect("the placement carries a frame"));
    }
    assert!(
        standins.presented_windows().is_empty(),
        "the covers leave after the landing"
    );
}

#[test]
fn changing_one_visible_display_space_does_not_cancel_a_drag_on_another_display() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().space = SpaceId(1);
    world.borrow_mut().windows = vec![
        live_window(WindowId(41)),
        live_window(WindowId(43)),
        live_window(WindowId(42)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(43), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(2)]),
    ]);
    let mut displays = two_display_visible_spaces();
    displays[1].spaces.as_mut().unwrap().push(SpaceInfo {
        id: SpaceId(3),
        kind: SpaceType::UserDesktop,
    });
    world.borrow_mut().displays = displays;
    host.start();
    let handle = current_split_handles(&host)
        .into_iter()
        .next()
        .expect("Space 1 exposes a split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });

    world.borrow_mut().displays[1].current_space = Some(SpaceId(3));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(42), vec![SpaceId(3)]);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        host.split_handle_drag.space_id(),
        Some(SpaceId(1)),
        "the drag's own Visible Space stayed visible on the other display"
    );
    assert!(host.split_handle_drag.is_active());
}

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
