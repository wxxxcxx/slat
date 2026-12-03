use super::*;

/// The Slot Drag MouseUp commit (interaction.rs's swap + interactive layout)
/// animates the swapped windows into their new slots: the commit presents and
/// parks instead of writing, and the drag phase itself never presents a
/// stand-in follow — the only drag feedback is the hover backdrop (ticket 04,
/// ADR-0040 open question 4's boundary).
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
    // Land the startup layout's own writes before observing the drop.
    host.drain_transition_completions();
    // The pre-drop layout: a slot-drag swap exchanges two leaves without
    // changing any slot rectangle, so each window's `from` is its live frame.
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
    assert!(report.writes == 0, "the commit defers the real write");

    // The two swapped windows are covered at their live rects and parked
    // once at the offscreen anchor; the slot rectangles themselves do not
    // move. The commit's park rides the interactive writer chain, whose
    // `park_interactive` the scripted writer records as a place — so the
    // parks are identified by their offscreen-anchor frames.
    let display = host.target_display().unwrap().visible_frame;
    let corner = host.spaces.config().offscreen_corner;
    let park_at =
        |size: spool_domain::Size| spool_domain::calculate_offscreen_rect(size, display, corner);
    let commit_writes: Vec<_> = writer.writes().borrow().clone();
    let parked: BTreeSet<_> = commit_writes
        .iter()
        .filter(|write| {
            write.frame
                == pre_drop_frames
                    .get(&write.window_id)
                    .map(|frame| park_at(frame.size))
        })
        .map(|write| write.window_id)
        .collect();
    assert_eq!(
        parked,
        BTreeSet::from([WindowId(1), WindowId(3)]),
        "the swap's two windows park at the offscreen anchor: {commit_writes:?}"
    );
    for (window_id, rect, _) in standins.presentations.borrow().iter() {
        assert_eq!(
            rect, &pre_drop_frames[window_id],
            "the cover starts at the live rect"
        );
    }

    // The layouts did not change: the slide carries each window into the
    // other's slot.
    let targets = current_layout_targets(&host);
    assert_eq!(targets[&WindowId(1)], pre_drop_frames[&WindowId(3)]);
    assert_eq!(targets[&WindowId(3)], pre_drop_frames[&WindowId(1)]);

    // The two-leg landing and the covers leave: one landing per engine
    // boundary (ticket 04), so drain until idle.
    while !host.presentation.is_idle() {
        host.drain_transition_completions();
    }
    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind.is_place())
        .filter(|write| write.frame != Some(park_at(pre_drop_frames[&write.window_id].size)))
        .collect();
    assert_eq!(places.len(), 2, "one landing per swapped window");
    for place in &places {
        assert_eq!(place.frame, Some(targets[&place.window_id]));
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
        "the covers leave after the write lands (ADR-0021)"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a successful drop still does not enqueue a settled reconcile"
    );
}

/// A drop onto windows whose flights are already running redirects both
/// paths (ticket 03's redirect on the Slot Drag commit path, ticket 04's
/// dual path): park-path flights retarget from the stand-in's current
/// rect (no new park), while a direct-write window whose newest target is
/// still covered by the swap partner's stand-in demotes to a park begin —
/// the accommodation check blocks a tween into an occupied slot.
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
    let standins = RecordingEngineStandIns::default();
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
    standins.presentations.borrow_mut().clear();

    // First a ratio command starts flights on all three changed windows:
    // ratio 0.9 grows slot 0 into window 2's neighborhood, so every new
    // slot intersects another window's live frame — they park and fly.
    // Window 1's shrunk slot 0 fits between its neighbours' live frames,
    // so it rides the direct-write tween (both paths start together).
    assert!(matches!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.3
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied
        }
    ));
    let writes_before_commit = writer.writes().borrow().len();
    let ratio_writes: Vec<_> = writer
        .writes()
        .borrow()
        .iter()
        .map(|write| (write.window_id, layout_kind(write)))
        .collect();
    assert_eq!(
        ratio_writes,
        vec![
            (WindowId(1), "place"),
            (WindowId(2), "park"),
            (WindowId(3), "park"),
        ],
        "window 1 tweens directly; windows 2 and 3 park and fly: {ratio_writes:?}"
    );

    // The drop lands mid-animation: the same swap + interactive commit.
    // The running flights redirect silently — no new park, no write. The
    // direct-write window is different: its newest target is window 3's
    // slot, whose cover is still up, so the accommodation check blocks
    // the tween and the dual path demotes it to a park begin (cover,
    // park, flight from the tweening window's live rect).
    assert!(
        host.spaces.swap_windows(WindowId(1), WindowId(3)),
        "the drag's source/target pair is swappable"
    );
    let report = host
        .apply_interactive_layout()
        .expect("the drop runs one interactive layout");
    let commit_writes: Vec<_> = writer.writes().borrow()[writes_before_commit..]
        .iter()
        .map(|write| (write.window_id, layout_kind(write)))
        .collect();
    assert_eq!(
        commit_writes,
        vec![(WindowId(1), "park")],
        "the commit parks the direct-write window onto its covered newest target: {commit_writes:?}"
    );
    assert_eq!(
        report.writes, 0,
        "the commit still defers the real write to the landing"
    );

    let targets = current_layout_targets(&host);
    // The redirected flights land on the newest targets: one landing per
    // engine boundary (ticket 04), so drain until idle. The two redirected
    // flights and the new park-begin flight land once each, on their
    // post-swap slots.
    // The fake AppKit completes flights on the drain that reads them; the
    // landing queue emits one landing per boundary. The bound only guards
    // against a never-idle regression.
    let mut drains = 0;
    while !host.presentation.is_idle() {
        drains += 1;
        assert!(drains < 20, "drain never converges (iterations: {drains})");
        host.drain_transition_completions();
    }
    let writes = writer.writes().borrow().clone();
    // Skip the commit's own park begin; everything after it is landings.
    let post_commit = &writes[writes_before_commit + 1..];
    let places: Vec<_> = post_commit
        .iter()
        .filter(|write| write.kind.is_place())
        .collect();
    assert_eq!(
        places.len(),
        3,
        "each redirected flight lands exactly once: {places:?}"
    );
    for place in &places {
        assert_eq!(
            place.frame,
            Some(targets[&place.window_id]),
            "the landing writes the newest target"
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
    let parks: Vec<_> = post_commit
        .iter()
        .filter(|write| write.kind.is_park())
        .collect();
    assert_eq!(
        parks.len(),
        3,
        "each landing still carries its resize-at-anchor leg: {parks:?}"
    );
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
