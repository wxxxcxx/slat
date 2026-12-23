//! Rapid repeated swaps and same-key mid-flight chaining.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use spool_domain::LogicalWindowId;

/// Rapid repeated swaps inside one animation — keyboard repeat / 连按: every
/// command executes (engine semantics unchanged, only presentation merges),
/// the running timelines redirect toward the newest layout, and exactly one
/// landing per changed window writes the last command's layout — no second
/// gesture, no second landing (ticket 03).
#[test]
fn rapid_repeated_swaps_execute_every_command_and_land_once_on_the_last_layout() {
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let desktop_state = scenario.desktop.state();
    let recording = RecordingEngineStandIns::default();
    let mut standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    writer.writes().borrow_mut().clear();

    // Seed one park-path flight per window through the real presentation
    // decision (the amended predicate routes only limit-violating targets
    // to the park path): the flying set then retargets on every command.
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
        host.note_focus_event(Some(focused));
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
        vec![LogicalWindowId(2), LogicalWindowId(1)]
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
        BTreeSet::from([LogicalWindowId(1), LogicalWindowId(2)])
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

    // The retargets keep restarting the engine timeline toward the newest
    // target: every command starts one new segment, and nothing lands until
    // a segment reaches the end of the spec's duration (Item #155).
    let flights = standins.flights().clone();
    assert_eq!(
        flights.len(),
        8,
        "two seeded flights plus six retargets (two per command): {flights:?}"
    );
    // A segment whose origin already is the newest target needs no frame and
    // ends at once; every other retarget restarts the timeline in place.
    assert!(
        standins.cancels().len() <= flights.len(),
        "ends never outnumber started segments: {:?} vs {flights:?}",
        standins.cancels()
    );
    // The engine timeline ends the flight; the loop boundary emits the
    // landings serially, one window per call (ADR-0044 §3).
    settle_frame_animations(&mut host);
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
            Some(targets[&legacy_surface_to_logical(place.window_id)]),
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

/// Same hotkey pressed while its own switch is still in flight: the follow-up
/// dispatch chains with zero steps from the in-flight target — the gesture
/// already heads at the destination, so nothing new is posted and the landing
/// stays exact (the v1 drift cannot recur).
#[test]
fn same_key_mid_flight_chains_zero_steps_from_the_in_flight_target() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Superseded;
    host.start();
    settle_frame_animations(&mut host);

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Superseded
    );
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Switched;

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched,
        "the follow-up dispatch confirms the in-flight landing"
    );
    assert_eq!(
        world.borrow().space_switch_origins[1],
        Some(SpaceId(8)),
        "the repeat dispatch must chain from the in-flight target"
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
}

/// Ticket 03 acceptance: a second swap mid-flight keeps the real windows in
/// their park spot (no intermediate Unpark/Park), retargets the stand-ins from
/// their current half-way frame, and lands each real window exactly once.
#[test]
fn ticket_03_mid_flight_swap_keeps_real_windows_parked_until_final_landing() {
    let scenario = scripted_scenario(&[1, 2]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    writer.writes().borrow_mut().clear();
    standins.clear_flight_recordings();

    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    let parked = writer.writes().borrow().clone();
    assert_eq!(parked.len(), 2);
    assert!(parked.iter().all(|write| write.kind.is_park()));

    // Second swap before any frame lands: the real windows must stay parked.
    writer.writes().borrow_mut().clear();
    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Left)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    assert!(
        writer.writes().borrow().is_empty(),
        "a running retarget writes no real window: {:?}",
        writer.writes().borrow()
    );
    assert_eq!(
        host.presentation.animated_windows().len(),
        2,
        "both flights are still owned by the presentation"
    );
    assert_eq!(
        standins.presented_windows().len(),
        2,
        "both Transition covers stay up across the retarget"
    );

    settle_frame_animations(&mut host);
    let landed = writer.writes().borrow().clone();
    assert_eq!(landed.len(), 2, "only the final landing writes: {landed:?}");
    assert!(
        landed.iter().all(|write| write.kind.is_unpark()),
        "each window lands through one Unpark: {landed:?}"
    );
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    for write in &landed {
        let logical = legacy_surface_to_logical(write.window_id);
        let target = layouts
            .iter()
            .find_map(|(node_id, frame)| {
                tree.find_node(*node_id)
                    .and_then(|node| node.window_id())
                    .filter(|window| *window == logical)
                    .map(|_| *frame)
            })
            .expect("the window has a slot");
        assert_eq!(write.frame, Some(target));
    }
    let _ = desktop_state;
}
