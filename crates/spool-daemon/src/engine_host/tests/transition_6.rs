use super::*;

/// Rapid repeated swaps inside one animation — keyboard repeat / 连按: every
/// command executes (engine semantics unchanged, only presentation merges),
/// the running timelines redirect toward the newest layout, and exactly one
/// landing per changed window writes the last command's layout — no second
/// gesture, no second landing (ticket 03).
#[test]
fn rapid_repeated_swaps_execute_every_command_and_land_once_on_the_last_layout() {
    let scenario = scripted_scenario(&[1, 2]);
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
    writer.writes().borrow_mut().clear();

    // Seed one park-path flight per window through the real presentation
    // decision (the amended predicate routes only limit-violating targets
    // to the park path): the flying set then retargets on every command.
    let display = host.target_display().unwrap().visible_frame;
    let initial: Vec<(Rect, Rect)> = desktop_state.borrow().windows[..2]
        .iter()
        .map(|live| {
            let from = live.frame.unwrap();
            (
                from,
                Rect::new(
                    from.origin.x.max(60.0) - 60.0,
                    from.origin.y,
                    from.size.width,
                    from.size.height,
                ),
            )
        })
        .collect();
    for (index, (from, to)) in initial.iter().enumerate() {
        let window_id = WindowId(index as u32 + 1);
        standins
            .inner
            .present(window_id, *from, StandInContent::Snapshot(None));
        seed_stand_in_flight(&mut host, &writer, &mut standins, window_id, *from, *to);
    }

    // Three commands inside one animation window: Right, Left, Right. Each
    // KeyDown is an independent command; the flying set retargets toward the
    // newest layout every time.
    for (direction, focused) in [
        (FocusDirection::Right, WindowId(1)),
        (FocusDirection::Left, WindowId(1)),
        (FocusDirection::Right, WindowId(1)),
    ] {
        host.spaces.set_focused_window(Some(focused));
        assert!(
            matches!(
                host.execute(EngineCommand::Swap(direction)),
                EngineCommandResult::Swapped {
                    outcome: ContainerSwapOutcome::Swapped { .. }
                }
            ),
            "every repeated command executes"
        );
    }
    // All three swaps mutated the chain: Right, Left, Right ends at [2, 1].
    assert_eq!(
        current_view(&host.spaces).window_chain().window_ids(),
        vec![WindowId(2), WindowId(1)]
    );
    // The animating set owns the ResizeRequest suppression across the
    // retargets (ticket 03 acceptance: the suppression survives redirection).
    assert_eq!(
        standins
            .inner
            .transition_resize_parking_suppressed
            .borrow()
            .last()
            .cloned()
            .unwrap(),
        BTreeSet::from([WindowId(1), WindowId(2)])
    );

    // Final layout: what the last command's landing must write.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    let mut targets = BTreeMap::new();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            targets.insert(window, frame);
        }
    }

    // The retargets keep re-issuing the AppKit animation toward the newest
    // target: every command cancels its predecessor and starts one new
    // flight, and nothing lands until the completion callbacks arrive.
    let flights = standins.flights().clone();
    let cancels = standins.cancels().clone();
    assert_eq!(
        flights.len(),
        8,
        "two seeded flights plus six retargets (two per command): {flights:?}"
    );
    assert_eq!(cancels.len(), 8, "every flight cancels its predecessor");
    for (index, (window_id, _, _)) in flights.iter().enumerate() {
        assert_eq!(cancels.get(index), Some(window_id));
    }
    // The completion callbacks fire between loop boundaries; the engine loop
    // emits the landings serially, one window per call (ADR-0044 §3).
    standins.complete(&[WindowId(1), WindowId(2)]);
    host.drain_transition_completions();
    host.drain_transition_completions();
    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind.is_place())
        .collect();
    assert_eq!(places.len(), 2, "one landing per window: {writes:?}");
    for place in &places {
        assert_eq!(
            place.frame,
            Some(targets[&place.window_id]),
            "the landing writes the last command's layout"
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
    assert!(standins.presented_windows().is_empty(), "the covers leave");
    assert!(
        standins
            .inner
            .transition_resize_parking_suppressed
            .borrow()
            .last()
            .cloned()
            .unwrap()
            .is_empty(),
        "the suppression is restored when the animation lands"
    );
}

/// The ticket-04 entry tracer (insert): every changed window is covered at
/// its live rect, parks once, advances monotonically, and lands in two legs
/// exactly once before the covers leave — the same presentation the keyboard
/// swap rides (ADR-0042: the decision reads the pass origin, not the entry).
#[test]
fn an_insert_animates_changed_windows_through_standins_and_lands_once() {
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
    // Settle the startup layout so only the insert's writes are observed.
    let _ = host.scheduler.take_for_tick();
    host.drain_transition_completions();
    let pre_insert_frames: BTreeMap<_, _> = desktop_state
        .borrow()
        .windows
        .iter()
        .map(|live| (live.id(), live.frame.unwrap()))
        .collect();
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Insert {
            window_id: WindowId(3),
            slot: 0,
        }),
        EngineCommandResult::Inserted { outcome: Ok(_) }
    ));

    // Begin: each changed window is covered at its live rect and parks once;
    // no real target write while the timelines run.
    let writes = writer.writes().borrow().clone();
    assert!(
        writes.iter().all(|write| write.kind.is_park()),
        "the insert's only writes are begin parks: {writes:?}"
    );
    assert!(!writes.is_empty(), "the insert changed at least one window");
    let parks: BTreeSet<_> = writes.iter().map(|write| write.window_id).collect();
    for (window_id, rect, _) in standins.presentations.borrow().iter() {
        assert_eq!(
            rect, &pre_insert_frames[window_id],
            "the cover starts at the live rect"
        );
        assert!(parks.contains(window_id), "the covered window parks once");
    }
    assert_eq!(
        standins.presentations.borrow().len(),
        parks.len(),
        "one cover per changed window"
    );

    // Land: one two-leg landing per changed window (one landing per engine
    // boundary, ticket 04), then the covers leave.
    let targets = current_layout_targets(&host);
    while !host.presentation.is_idle() {
        host.drain_transition_completions();
    }
    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind.is_place())
        .collect();
    assert_eq!(
        places.len(),
        parks.len(),
        "the landing writes each target exactly once: {writes:?}"
    );
    for place in &places {
        assert_eq!(place.frame, Some(targets[&place.window_id]));
    }
    for (window_id, target) in &targets {
        let live = desktop_state
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == *window_id)
            .unwrap()
            .frame
            .unwrap();
        assert_eq!(live, *target, "the real window sits at its target");
    }
    assert!(
        standins.presented_windows().is_empty(),
        "the covers leave after the write lands (ADR-0021)"
    );
}

/// The ratio shortcut (alt+0/=/- routes to `AdjustLayoutRatio`) animates its
/// changed windows the same way, and the profile is persisted at command time
/// — the persist order is unchanged by the presentation (ticket 04).
#[test]
fn a_ratio_shortcut_animates_changed_windows_and_persists_at_command_time() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-ratio-transition-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config_and_store(
        scenario,
        pinned_transition_mechanism_config(),
        store.clone(),
        Box::new(standins.clone()),
    );
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    host.drain_transition_completions();
    let pre_ratio_frames: BTreeMap<_, _> = desktop_state
        .borrow()
        .windows
        .iter()
        .map(|live| (live.id(), live.frame.unwrap()))
        .collect();
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    // The ratio shortcut is the same Slot Profile apply path as
    // `layout profile set` (EngineCommand::SetSlotProfileRatio): use it to
    // prove the persist ordering for the whole family.
    assert!(matches!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.2
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied
        }
    ));

    // Persist happens at command time, before any timeline lands: the ratio
    // is already in the store while the covers are still up (persist order
    // unchanged — the profile write trails the command's apply, not the
    // animation).
    assert_eq!(
        store.load().profiles[&SpaceId(1)].ratio(0),
        0.2,
        "the profile persisted at command time"
    );
    assert!(
        !standins.presented_windows().is_empty(),
        "the changed windows are covered"
    );

    let targets = current_layout_targets(&host);
    assert!(
        targets
            .iter()
            .any(|(window_id, target)| *target != pre_ratio_frames[window_id]),
        "the ratio change moved at least one window"
    );

    // The two-leg landing and withdrawal: one landing per engine boundary
    // (ticket 04), so drain until idle.
    while !host.presentation.is_idle() {
        host.drain_transition_completions();
    }
    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind.is_place())
        .collect();
    assert!(!places.is_empty(), "the landing writes the targets");
    for place in &places {
        assert_eq!(place.frame, Some(targets[&place.window_id]));
    }
    assert!(
        standins.presented_windows().is_empty(),
        "the covers leave after the write lands"
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// The whole-Space reflow (Slot Profile reset) starts every changed window's
/// animation in the same command pass — a cover (park + flight) or a
/// direct-write tween, no stagger — and every flight lands on the same
/// engine boundary (spec Q4, ticket 04).
#[test]
fn a_slot_profile_reset_animates_the_whole_space_at_once_without_stagger() {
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
    // A non-default profile before the reset, so the reset changes geometry.
    assert!(matches!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.2
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied
        }
    ));
    let _ = host.scheduler.take_for_tick();
    // Land the setup command's own animation before testing the reset's
    // (one landing per engine boundary, ticket 04 — drain until idle).
    while !host.presentation.is_idle() {
        host.drain_transition_completions();
    }
    assert!(
        standins.presented_windows().is_empty(),
        "the setup ratios settled before the reset"
    );
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::ResetSlotProfile),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied
        }
    ));

    // The reset starts one animation per changed window in the same command
    // pass: every changed window gets a write in that pass — a park (cover
    // + flight) or a direct-write tween, both paths, no stagger.
    let targets = current_layout_targets(&host);
    let changed: BTreeSet<_> = targets
        .iter()
        .filter_map(|(window_id, target)| {
            let live = desktop_state
                .borrow()
                .windows
                .iter()
                .find(|live| live.id() == *window_id)
                .unwrap()
                .frame
                .unwrap();
            (live != *target).then_some(*window_id)
        })
        .collect();
    assert!(!changed.is_empty(), "the reset changed at least one window");
    let covered: BTreeSet<_> = standins.presented_windows().into_iter().collect();
    assert!(
        !covered.is_empty() && covered.is_subset(&changed),
        "the covered windows are changed windows, in the same pass: {covered:?} vs {changed:?}"
    );

    // The flown windows land: one landing per engine boundary (ticket 04),
    // so drain until idle. The covers leave with the landings.
    let mut drains = 0;
    while !host.presentation.is_idle() {
        drains += 1;
        assert!(drains < 20, "drain never converges (iterations: {drains})");
        host.drain_transition_completions();
    }
    let writes = writer.writes().borrow().clone();
    assert!(
        standins.presented_windows().is_empty(),
        "the covers leave after the landing"
    );
    assert_eq!(
        host.presentation.animated_windows(),
        BTreeSet::<spool_domain::WindowId>::new(),
        "every flight lands"
    );
    let parks: BTreeSet<_> = writes
        .iter()
        .filter(|write| write.kind.is_park())
        .map(|write| write.window_id)
        .collect();
    assert!(
        parks.is_subset(&changed),
        "only flown (changed) windows park: {parks:?} vs {changed:?}"
    );
    let direct: BTreeSet<_> = writes
        .iter()
        .filter(|write| write.kind.is_place())
        .map(|write| write.window_id)
        .collect();
    assert!(
        direct.is_superset(&changed),
        "every changed window wrote: {direct:?} vs {changed:?}"
    );
}
