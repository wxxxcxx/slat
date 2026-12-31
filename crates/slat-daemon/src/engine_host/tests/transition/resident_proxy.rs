//! Persistent Snapshot Proxy swap/ratio flights and their landings.

use super::super::*;
use crate::test_support_ids::{legacy_logical_to_surface, legacy_surface_to_logical};
use slat_platform_api::legacy::LogicalWindowId;

fn proxy_scenario() -> (
    ScriptedScenario,
    Rc<RefCell<ScriptedDesktopState>>,
    RecordingEngineStandIns,
) {
    let scenario = scripted_scenario(&[1, 2]);
    let state = scenario.desktop.state();
    // Known minima above every container the two-slot tree computes: the
    // three-state evaluation answers SnapshotProxy for both leaves from the
    // first layout pass on, and the windows park offscreen behind their
    // resident covers.
    state.borrow_mut().limits.insert(
        WindowId(1),
        slat_platform_api::legacy::WindowLimits::from_sizes(
            Some(slat_platform_api::legacy::Size::new(4000.0, 4000.0)),
            None,
        ),
    );
    state.borrow_mut().limits.insert(
        WindowId(2),
        slat_platform_api::legacy::WindowLimits::from_sizes(
            Some(slat_platform_api::legacy::Size::new(4000.0, 4000.0)),
            None,
        ),
    );
    let recording = RecordingEngineStandIns::default();
    (scenario, state, recording)
}

/// 放不下支: swapping two resident proxy windows flies each proxy's AppKit
/// tween toward its new proxy rect — no cover_and_park present teleports the
/// cover, no instant re-frame cancels the flight (adjudication 4), and the
/// real windows' offscreen parks write instantly.
#[test]
fn resident_proxy_swap_flies_the_proxy_tween_without_representing() {
    let (scenario, _state, recording) = proxy_scenario();
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    // The startup pass evaluated both leaves into SnapshotProxy state: two
    // resident covers, two parked real windows, no flight yet.
    assert_eq!(
        recording.presented_windows(),
        vec![LogicalWindowId(1), LogicalWindowId(2)],
        "both leaves run resident proxy covers after the first pass"
    );
    let parked_after_start: Vec<_> = writer
        .writes()
        .borrow()
        .iter()
        .filter(|write| write.kind.is_park())
        .map(|write| write.window_id)
        .collect();
    assert_eq!(
        parked_after_start.len(),
        2,
        "both real windows parked offscreen behind their covers"
    );

    let flights_before = standins.flights().len();
    let presents_before = recording.presentations.borrow().len();
    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));

    // 放不下: the unknown-min projection (persistent_stand_in_limits) keeps
    // the parked capture size as the minimum, so the new proxy rects stay
    // unaccommodated and each resident cover takes a stand-in flight.
    let flights = standins.flights().clone();
    assert_eq!(
        flights.len() - flights_before,
        2,
        "one AppKit flight per resident proxy: {flights:?}"
    );
    // The visible endpoint is the new proxy rect, never an offscreen rect.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    let mut proxy_targets = BTreeMap::new();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            proxy_targets.insert(window, frame);
        }
    }
    for (window_id, rect, _) in flights.iter().skip(flights_before) {
        assert_eq!(
            &proxy_targets[&legacy_surface_to_logical(*window_id)],
            rect,
            "the flight carries the new proxy rect (window {window_id:?})"
        );
        assert!(
            frame_is_visible(*rect, &[display]),
            "the flight target is the on-screen container, never the offscreen anchor: {rect:?}"
        );
    }
    // Adjudication 4: no present re-framed the covers mid-episode (the last
    // presentations are the startup ones), so the flight survives.
    assert_eq!(
        recording.presentations.borrow().len(),
        presents_before,
        "no present teleports the flying covers"
    );
    assert!(
        standins
            .cancels()
            .iter()
            .filter(|id| **id == WindowId(1) || **id == WindowId(2))
            .count()
            <= 2,
        "each flight's own cancel, nothing re-cancels it: {:?}",
        standins.cancels()
    );
    // The real windows' new offscreen parks write instantly (invisible).
    let parks: Vec<_> = writer
        .writes()
        .borrow()
        .iter()
        .filter(|write| write.kind.is_park())
        .map(|write| write.window_id)
        .collect();
    assert!(
        parks.contains(&WindowId(1)) && parks.contains(&WindowId(2)),
        "both real windows re-park instantly: {parks:?}"
    );
}

/// Review finding 2 (#138b): a second swap inside the first flight's window
/// retargets each cover to the newest proxy rect. The running begin must
/// carry the effect's visible face — the same target `decide` claimed; an
/// offscreen park frame does not match the claim, the composite host drops it
/// as a stale aborted-pass claim, and the cover keeps flying to the
/// superseded target (ADR-0032 latest-wins, no rebound).
#[test]
fn resident_proxy_second_swap_mid_flight_retargets_to_the_new_proxy_rects() {
    let (scenario, state, recording) = proxy_scenario();
    let standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_state_focus(&state, Some(WindowId(1)));
    let swap = EngineCommand::Swap(FocusDirection::Right);
    assert!(matches!(
        host.execute(swap),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    let flights_after_first = standins.flights().len();
    assert_eq!(
        flights_after_first, 2,
        "the first swap starts one flight per resident proxy"
    );

    // Second swap before the fake AppKit completes anything: the covers are
    // still flying toward the first swap's targets. The focused window moved
    // to the right slot, so the return swap points left.
    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Left)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    let flights = standins.flights().clone();
    assert_eq!(
        flights.len(),
        4,
        "the second swap retargets both covers instead of silently dropping \
         the begins: {flights:?}"
    );

    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    let mut proxy_targets = BTreeMap::new();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            proxy_targets.insert(window, frame);
        }
    }
    for (window_id, rect, _) in flights.iter().skip(flights_after_first) {
        assert_eq!(
            &proxy_targets[&legacy_surface_to_logical(*window_id)],
            rect,
            "the retarget flies to the newest proxy rect (window {window_id:?})"
        );
    }
    assert_eq!(
        host.presentation.animated_windows().len(),
        2,
        "the same two windows stay animated, now toward the newest targets"
    );
}

/// 放得下支: when the windows' known minima drop below the containers, the
/// swap routes each resident proxy to the landing flight — the proxy flies
/// to the container rect and the queued landing writes the real window and
/// withdraws the cover (the endpoint identity switch).
#[test]
fn resident_proxy_swap_with_fitting_limits_lands_the_real_windows() {
    let (scenario, state, recording) = proxy_scenario();
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    assert_eq!(
        recording.presented_windows().len(),
        2,
        "both leaves start as resident proxies"
    );

    // The minima become known and small: the containers now accommodate the
    // real windows, so the swap routes the landing flights.
    {
        let mut world = state.borrow_mut();
        world.limits.insert(
            WindowId(1),
            slat_platform_api::legacy::WindowLimits::from_sizes(
                Some(slat_platform_api::legacy::Size::new(50.0, 50.0)),
                None,
            ),
        );
        world.limits.insert(
            WindowId(2),
            slat_platform_api::legacy::WindowLimits::from_sizes(
                Some(slat_platform_api::legacy::Size::new(50.0, 50.0)),
                None,
            ),
        );
    }
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    // 放得下: one flight per window, each landing-intent (the endpoint
    // switches identity once the size matches).
    let flights = standins.flights().clone();
    assert_eq!(
        flights.len(),
        2,
        "the fitting swap flies each cover toward its container: {flights:?}"
    );
    assert_eq!(
        host.presentation.animated_windows().len(),
        2,
        "both flights are in the air before the boundary lands them"
    );

    // The fake AppKit completes every flight between boundaries: the
    // completion mailbox fills, the drain queues the landings, the boundary
    // writes one real window per pass (ADR-0044 §3) and withdraws its cover.
    settle_frame_animations(&mut host);
    // One landing write burst per boundary (ADR-0044 §3): the two
    // completions serialize over two boundaries.
    host.on_tick();
    settle_frame_animations(&mut host);
    host.on_tick();
    let landing_events: Vec<String> = host
        .diagnostics
        .events()
        .borrow()
        .iter()
        .filter(|event| event.message == "layout transitions landed")
        .map(|event| event.fields["windows"].clone())
        .collect();
    assert!(
        !landing_events.is_empty(),
        "the fitting swap lands its flights: {landing_events:?}"
    );
    for window_id in [WindowId(1), WindowId(2)] {
        let placed: Vec<_> = writer
            .writes()
            .borrow()
            .iter()
            .filter(|write| write.window_id == window_id && write.kind.is_place())
            .map(|write| write.frame)
            .collect();
        assert!(
            !placed.is_empty(),
            "the real window {window_id:?} landed through the two-phase write"
        );
        assert!(
            !recording
                .presented_windows()
                .contains(&legacy_surface_to_logical(window_id)),
            "the cover withdrew after the landing (window {window_id:?})"
        );
    }
}

/// Review finding 4 (#138b): a resident cover flight's visible endpoint is
/// the proxy rect, not the real window's landing frame (ADR-0044 §3,
/// 2026-12-04 Amendment). When the window's Space leaves the visible set,
/// the cover is withdrawn but the real window stays at its offscreen park —
/// it must never be placed at the visible proxy rect.
#[test]
fn a_space_interrupt_leaves_resident_real_windows_parked() {
    let (scenario, state, recording) = proxy_scenario();
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    let proxy_targets: BTreeMap<WindowId, Rect> = standins
        .flights()
        .iter()
        .map(|(window_id, rect, _)| (*window_id, *rect))
        .collect();
    assert_eq!(proxy_targets.len(), 2, "both resident covers fly");
    let writes_before = writer.writes().borrow().len();

    // Both windows live on the Space about to become invisible.
    {
        let mut world = state.borrow_mut();
        world.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        world.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        // The resident proxy windows live on Space 1 with their real windows;
        // the current Space moving to 2 does not move them.
        world
            .window_spaces
            .insert(standin_window_number(LogicalWindowId(1)), vec![SpaceId(1)]);
        world
            .window_spaces
            .insert(standin_window_number(LogicalWindowId(2)), vec![SpaceId(1)]);
        world.displays[0].current_space = Some(SpaceId(2));
        world.current_space = SpaceId(2);
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert!(
        host.presentation.is_idle(),
        "the resident flights are interrupted: {:?}",
        host.presentation.animated_windows()
    );
    for window_id in [LogicalWindowId(1), LogicalWindowId(2)] {
        let surface = legacy_logical_to_surface(window_id);
        assert!(
            recording.presented_windows().contains(&window_id),
            "the resident cover stays presented instead of being dismissed: {:?}",
            recording.presented_windows()
        );
        assert_eq!(
            standins
                .frames
                .borrow()
                .iter()
                .rev()
                .find(|(frame_window, _)| *frame_window == surface)
                .map(|(_, rect)| *rect),
            Some(proxy_targets[&surface]),
            "the interrupted resident cover is pinned to its newest target"
        );
        assert_eq!(
            recording.modes.borrow().last().map(|(_, mode)| *mode),
            Some(slat_platform_api::legacy::StandInMode::Resident),
            "the resident cover stays in Resident mode"
        );
        assert!(
            host.standins.snapshot_target(window_id).is_some(),
            "the snapshot registration survives the interruption"
        );
    }
    assert!(
        recording
            .events
            .borrow()
            .iter()
            .all(|event| !event.starts_with("dismiss:") && !event.starts_with("retire:")),
        "an interrupted resident cover is never dismissed or retired: {:?}",
        recording.events.borrow()
    );
    let writes = writer.writes();
    let resolved = &writes.borrow()[writes_before..];
    for window_id in [WindowId(1), WindowId(2)] {
        let landed_at_proxy = resolved
            .iter()
            .filter(|write| {
                write.window_id == window_id
                    && write.kind.is_off_space_place()
                    && write.frame == Some(proxy_targets[&window_id])
            })
            .count();
        assert_eq!(
            landed_at_proxy, 0,
            "the real window stays at its offscreen park instead of landing \
             at the visible proxy rect (window {window_id:?}): {resolved:?}"
        );
        assert!(
            resolved.iter().all(|write| write.window_id != window_id),
            "a resident cover interruption writes nothing to the real window \
             (window {window_id:?}): {resolved:?}"
        );
    }
    assert!(
        host.diagnostics.events().borrow().iter().any(|event| {
            event.message
                == "layout transition resident cover interrupted; cover kept at its target"
                && event.fields.get("reason").map(String::as_str) == Some("space no longer visible")
        }),
        "the resident interruption path is diagnosed: {:?}",
        host.diagnostics
            .events()
            .borrow()
            .iter()
            .map(|event| &event.message)
            .collect::<Vec<_>>()
    );

    // Returning to the Space shows the same resident cover at its target; no
    // rebuild or live-window write is needed.
    {
        let mut world = state.borrow_mut();
        world.displays[0].current_space = Some(SpaceId(1));
        world.current_space = SpaceId(1);
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    for window_id in [LogicalWindowId(1), LogicalWindowId(2)] {
        let surface = legacy_logical_to_surface(window_id);
        assert!(
            recording.presented_windows().contains(&window_id),
            "the resident cover is still presented after returning to its Space"
        );
        assert_eq!(
            standins
                .frames
                .borrow()
                .iter()
                .rev()
                .find(|(frame_window, _)| *frame_window == surface)
                .map(|(_, rect)| *rect),
            Some(proxy_targets[&surface]),
            "the returned resident cover sits on its target slot rect"
        );
    }
}

/// A resident cover flight retires on its AppKit completion and the
/// ResizeRequest-parking suppression follows in the same drain: leaving the
/// window in the suppression set would keep the worker from parking the real
/// window until an unrelated layout pass (review finding 4).
#[test]
fn resident_cover_completion_lifts_the_resize_parking_suppression() {
    let (scenario, state, recording) = proxy_scenario();
    let standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_state_focus(&state, Some(WindowId(1)));
    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    assert_eq!(
        host.standins
            .parking_suppressed(ParkingSuppressionOwner::Transition)
            .len(),
        2,
        "both resident covers animate"
    );

    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.drain_transition_completions();

    assert!(
        host.presentation.is_idle(),
        "the cover flights retire without a landing"
    );
    assert!(
        host.standins
            .parking_suppressed(ParkingSuppressionOwner::Transition)
            .is_empty(),
        "the suppression set empties with the flights"
    );
}

/// ADR-0044 §2 iron rule, deterministic test: every AppKit flight is
/// preceded by an explicit cancel (the spike proved a plain frame write
/// does not interrupt a running animation), and the flight carries the
/// whole target rect — origin and size interpolated together, one
/// animation call, zero Slat-drawn frames. The flight is seeded through
/// the real presentation decision (the amended predicate routes only
/// limit-violating targets to the park path).
#[test]
fn a_swap_flight_moves_the_whole_target_on_the_shared_timeline() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let desktop_state = scenario.desktop.state();
    let recording = RecordingEngineStandIns::default();
    let mut standins =
        super::fakes::native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_state_focus(&desktop_state, Some(WindowId(1)));

    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    for (node_id, frame) in layouts {
        let Some(window_id) = tree.find_node(node_id).and_then(|node| node.window_id()) else {
            continue;
        };
        let from = desktop_state
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == legacy_logical_to_surface(window_id))
            .unwrap()
            .frame
            .unwrap();
        seed_stand_in_flight(
            &mut host,
            &writer,
            &mut standins,
            legacy_logical_to_surface(window_id),
            from,
            frame,
        );
    }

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

    let flights = standins.flights().clone();
    assert_eq!(flights.len(), 2, "one timeline per changed window");
    for (window_id, rect, duration_ms) in flights.iter() {
        assert_eq!(
            rect,
            &targets[&legacy_surface_to_logical(*window_id)],
            "the timeline carries the whole target rect"
        );
        assert_eq!(
            *duration_ms,
            host.frame_animation_spec.duration.as_millis() as u64,
            "the cover moves on the same timeline spec as the real windows"
        );
    }
    assert_eq!(
        recording.presentations.borrow().len(),
        2,
        "the covers present once at begin; the engine's tick owns every frame after"
    );
}

/// Ticket 03 acceptance: swapping a real window with a resident proxy parks
/// only the real window, keeps the resident proxy in Resident style (no
/// re-present), lands the fitting window with Unpark, and leaves the resident
/// proxy covering its parked real window.
#[test]
fn ticket_03_swap_between_real_and_resident_skips_resident_park_and_keeps_resident() {
    use slat_platform_api::legacy::StandInMode;
    let scenario = scripted_scenario(&[1, 2]);
    let state = scenario.desktop.state();
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    // Window 2's minimum forbids every slot: it starts as a resident proxy.
    state.borrow_mut().limits.insert(
        WindowId(2),
        slat_platform_api::legacy::WindowLimits::from_sizes(
            Some(slat_platform_api::legacy::Size::new(4000.0, 4000.0)),
            None,
        ),
    );
    let recording = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        recording.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    recording.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    settle_frame_animations(&mut host);
    recording.clear_flight_recordings();
    assert!(
        recording.presented_windows().contains(&LogicalWindowId(2)),
        "precondition: window 2 is a resident proxy"
    );
    writer.writes().borrow_mut().clear();
    recording.modes.borrow_mut().clear();
    recording.presentations.borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    let begin_writes = writer.writes().borrow().clone();
    assert!(
        begin_writes
            .iter()
            .any(|write| write.window_id == WindowId(1) && write.kind.is_park()),
        "the real window parks behind its Transition cover: {begin_writes:?}"
    );
    assert!(
        begin_writes
            .iter()
            .all(|write| write.window_id != WindowId(2) || !write.kind.is_park()),
        "the resident proxy skips Park: {begin_writes:?}"
    );
    assert!(
        recording
            .modes
            .borrow()
            .iter()
            .any(|(id, mode)| *id == LogicalWindowId(1) && *mode == StandInMode::Transition),
        "the real window starts in Transition style"
    );
    assert!(
        recording
            .modes
            .borrow()
            .iter()
            .all(|(id, mode)| *id != LogicalWindowId(2) || *mode == StandInMode::Resident),
        "the resident proxy keeps Resident style: {:?}",
        recording.modes.borrow()
    );
    assert!(
        recording
            .presentations
            .borrow()
            .iter()
            .all(|(id, _, _)| *id != LogicalWindowId(2)),
        "the resident proxy is not re-presented (no teleport): {:?}",
        recording.presentations.borrow()
    );

    writer.writes().borrow_mut().clear();
    settle_frame_animations(&mut host);
    let landed = writer.writes().borrow().clone();
    assert!(
        landed
            .iter()
            .any(|write| write.window_id == WindowId(1) && write.kind.is_unpark()),
        "the fitting window lands through Unpark: {landed:?}"
    );
    assert!(
        landed.iter().all(|write| write.window_id != WindowId(2)),
        "the resident real window stays parked, never Unparked: {landed:?}"
    );
    assert!(
        !recording.presented_windows().contains(&LogicalWindowId(1)),
        "the landed window hides its cover"
    );
    assert!(
        recording.presented_windows().contains(&LogicalWindowId(2)),
        "the resident proxy stays presented"
    );
}

/// Ticket 03 acceptance: two resident proxies swap with no Park and no
/// Unpark; only their Resident stand-ins fly and they stay resident.
#[test]
fn ticket_03_resident_swap_skips_park_and_stays_resident() {
    use slat_platform_api::legacy::StandInMode;
    let (scenario, _state, recording) = proxy_scenario();
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    writer.writes().borrow_mut().clear();
    recording.modes.borrow_mut().clear();
    recording.presentations.borrow_mut().clear();
    recording.events.borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    assert!(
        writer.writes().borrow().is_empty(),
        "resident proxies skip every Park/Place write: {:?}",
        writer.writes().borrow()
    );
    assert_eq!(standins.flights().len(), 2, "both Resident covers fly");
    assert!(
        recording
            .modes
            .borrow()
            .iter()
            .all(|(_, mode)| *mode == StandInMode::Resident),
        "resident covers keep Resident style: {:?}",
        recording.modes.borrow()
    );
    assert!(
        recording.presentations.borrow().is_empty(),
        "resident covers are not re-presented"
    );

    settle_frame_animations(&mut host);
    assert!(
        writer.writes().borrow().is_empty(),
        "resident completion never Unparks a real window: {:?}",
        writer.writes().borrow()
    );
    assert!(host.presentation.is_idle());
    assert_eq!(recording.presented_windows().len(), 2);
    assert!(
        recording
            .events
            .borrow()
            .iter()
            .all(|event| !event.starts_with("dismiss:") && !event.starts_with("retire:")),
        "resident completion hides/retires nothing: {:?}",
        recording.events.borrow()
    );
}

/// Ticket 03 acceptance: a swap whose target cannot hold the real window ends
/// as a Resident stand-in (no Unpark, no retire); the fitting other window
/// still lands through Unpark.
#[test]
fn ticket_03_swap_unaccommodated_target_stays_resident_without_unpark() {
    use slat_platform_api::legacy::StandInMode;
    let scenario = scripted_scenario(&[1, 2]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let recording = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        recording.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    recording.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    settle_frame_animations(&mut host);
    recording.clear_flight_recordings();
    let too_small = slat_platform_api::legacy::WindowLimits {
        min_width: Some(4000.0),
        min_height: Some(4000.0),
        min_width_known: true,
        min_height_known: true,
        ..slat_platform_api::legacy::WindowLimits::unconstrained()
    };
    desktop
        .state()
        .borrow_mut()
        .limits
        .insert(WindowId(1), too_small);
    writer.writes().borrow_mut().clear();
    recording.modes.borrow_mut().clear();
    recording.presentations.borrow_mut().clear();
    recording.events.borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    assert!(
        recording
            .modes
            .borrow()
            .iter()
            .any(|(id, mode)| *id == LogicalWindowId(1) && *mode == StandInMode::Transition),
        "the real window starts behind its Transition cover"
    );
    writer.writes().borrow_mut().clear();
    settle_frame_animations(&mut host);
    let landed = writer.writes().borrow().clone();
    assert!(
        landed
            .iter()
            .any(|write| write.window_id == WindowId(2) && write.kind.is_unpark()),
        "the fitting window lands through Unpark: {landed:?}"
    );
    assert!(
        landed.iter().all(|write| write.window_id != WindowId(1)),
        "the unaccommodated window stays parked, never Unparked: {landed:?}"
    );
    assert!(
        recording
            .modes
            .borrow()
            .iter()
            .any(|(id, mode)| *id == LogicalWindowId(1) && *mode == StandInMode::Resident),
        "the unaccommodated endpoint switches to Resident style: {:?}",
        recording.modes.borrow()
    );
    assert!(
        recording.presented_windows().contains(&LogicalWindowId(1)),
        "the Resident cover stays presented"
    );
    assert!(
        recording
            .events
            .borrow()
            .iter()
            .all(|event| !event.starts_with("retire:")),
        "the cover is never retired: {:?}",
        recording.events.borrow()
    );
}
