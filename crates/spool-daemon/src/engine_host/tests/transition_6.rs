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

/// The ticket-04 entry tracer (insert) under the amended predicate (item
/// #138): every changed window's target holds its own limits, so the insert
/// direct-writes each once with animation intent — the system tweens, no
/// stand-in appears, nothing parks — and the real windows sit at their
/// targets the moment the pass returns (ADR-0042: the decision reads the
/// pass origin, not the entry).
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
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Insert {
            window_id: WindowId(3),
            slot: 0,
        }),
        EngineCommandResult::Inserted { outcome: Ok(_) }
    ));

    // Begin: one direct write per changed window with animation intent; no
    // park, no cover, no flight (ADR-0044 §1, 2026-12-03 Amendment).
    let writes = writer.writes().borrow().clone();
    assert!(
        writes.iter().all(|write| write.kind.is_place()),
        "the insert's only writes are direct places: {writes:?}"
    );
    assert!(!writes.is_empty(), "the insert changed at least one window");
    assert!(
        standins.presentations.borrow().is_empty(),
        "no stand-in covers a fitting insert"
    );
    assert!(
        host.presentation.is_idle(),
        "the direct-write path needs no presentation state"
    );

    // The real windows already sit at the post-insert layout targets.
    let targets = current_layout_targets(&host);
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind.is_place())
        .collect();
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

    // Persist happens at command time, before any write lands: the ratio is
    // already in the store (persist order unchanged — the profile write
    // trails the command's apply, not the animation).
    assert_eq!(
        store.load().profiles[&SpaceId(1)].ratio(0),
        0.2,
        "the profile persisted at command time"
    );

    let targets = current_layout_targets(&host);
    assert!(
        targets
            .iter()
            .any(|(window_id, target)| *target != pre_ratio_frames[window_id]),
        "the ratio change moved at least one window"
    );

    // The amended predicate direct-writes every changed window in the same
    // pass — one animation-intent place each, no park, no cover, no flight
    // (ADR-0044 §1, item #138).
    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind.is_place())
        .collect();
    assert!(!places.is_empty(), "the pass writes the targets");
    assert!(
        writes.iter().all(|write| !write.kind.is_park()),
        "nothing parks on a fitting ratio change: {writes:?}"
    );
    assert!(
        standins.presented_windows().is_empty(),
        "no stand-in covers a fitting ratio change"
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
        if *target != pre_ratio_frames[window_id] {
            assert_eq!(live, *target, "the written window sits at its target");
        }
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// The whole-Space reflow (Slot Profile reset) writes every changed window
/// in the same command pass — one animation-intent place each, no park, no
/// cover (the amended predicate, item #138) — no stagger.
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
    let _ = host.scheduler.take_for_tick();
    while !host.presentation.is_idle() {
        host.drain_transition_completions();
    }
    // Drift one window off its slot (what a user drag leaves behind): the
    // reset's reflow must write it back with the rest of the Space.
    {
        let state_ref = desktop_state.borrow_mut();
        let mut state = state_ref;
        let live = state
            .windows
            .iter_mut()
            .find(|live| live.id() == WindowId(1))
            .expect("window 1 exists");
        let slot = live.frame.unwrap();
        live.frame = Some(Rect::new(
            slot.origin.x + 40.0,
            slot.origin.y + 20.0,
            slot.size.width,
            slot.size.height,
        ));
    }
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();
    // The pre-reset live frames: what the reset's pass must move.
    let pre_reset_frames: BTreeMap<_, _> = desktop_state
        .borrow()
        .windows
        .iter()
        .map(|live| (live.id(), live.frame.unwrap()))
        .collect();

    assert!(matches!(
        host.execute(EngineCommand::ResetSlotProfile),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied
        }
    ));

    // The reset writes every changed window in the same command pass: the
    // drifted window's write is among them (spec Q4, ticket 04, item #138).
    let targets = current_layout_targets(&host);
    let changed: BTreeSet<_> = targets
        .iter()
        .filter_map(|(window_id, target)| {
            (pre_reset_frames[window_id] != *target).then_some(*window_id)
        })
        .collect();
    assert!(!changed.is_empty(), "the reset changed at least one window");

    let writes = writer.writes().borrow().clone();
    assert!(
        standins.presented_windows().is_empty(),
        "no cover on a fitting reset: {:?}",
        standins.presented_windows()
    );
    assert!(
        host.presentation.is_idle(),
        "the direct-write path starts no flight"
    );
    let direct: BTreeSet<_> = writes
        .iter()
        .filter(|write| write.kind.is_place())
        .map(|write| write.window_id)
        .collect();
    assert!(
        direct.is_superset(&changed),
        "every changed window wrote in the same pass: {direct:?} vs {changed:?}"
    );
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
}
