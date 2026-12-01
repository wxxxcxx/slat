use super::*;

#[test]
fn three_failed_rebuilds_abandon_the_window_with_a_snapshotless_placeholder() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());
    host.start();
    let screenshot = WindowScreenshot {
        data: vec![3],
        pixel_width: 4,
        pixel_height: 2,
    };
    standins.content.borrow_mut().insert(
        WindowId(1),
        StandInContent::Snapshot(Some(screenshot.clone())),
    );

    for _ in 0..4 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    let (presentation_count, last_content) = {
        let presentations = standins.presentations.borrow();
        let rebuilds = presentations
            .iter()
            .filter(|(_, _, content)| {
                *content == StandInContent::Snapshot(Some(screenshot.clone()))
            })
            .count();
        assert_eq!(
            rebuilds, 3,
            "the stand-in is rebuilt three times, never four"
        );
        (
            presentations.len(),
            presentations.last().map(|(_, _, content)| content.clone()),
        )
    };
    assert_eq!(
        last_content,
        Some(StandInContent::Snapshot(None)),
        "abandoning draws one snapshot-less placeholder for the container"
    );

    let errors = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message.starts_with("stand-in Space")
        })
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].message, "stand-in Space rebuild abandoned");
    assert_eq!(
        errors[0].fields.get("abandoned").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        errors[0].fields.get("rebuildCount").map(String::as_str),
        Some("3")
    );
    assert!(errors[0].fields.contains_key("reason"));

    let events_after_abandon = standins.events.borrow().clone();
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        events_after_abandon.as_slice(),
        "an abandoned window is not touched again in this round"
    );
    assert_eq!(standins.presentations.borrow().len(), presentation_count);
}

#[test]
fn a_correctly_placed_standin_stays_quiet_on_the_default_path() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let presentations_before = standins.presentations.borrow().len();

    for _ in 0..3 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    assert!(
        standin_space_events(&diagnostics).is_empty(),
        "a consistent stand-in is not logged on every reconcile"
    );
    assert_eq!(standins.presentations.borrow().len(), presentations_before);
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
}

#[test]
fn dismiss_all_and_stop_clear_pending_rebuilds() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    // Move the window's Space to the background; the stand-in follows the
    // front Space and a rebuild is now pending.
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(WindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"]
    );
    let presentations_before_pause = standins.presentations.borrow().len();

    // Stage Manager pause dismisses every stand-in and drops the table, so a
    // later reconcile cannot resurrect the dismissed stand-in.
    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    host.on_stage_manager_observation(StageManagerObservation::Enabled(false));
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.presentations.borrow().len(),
        presentations_before_pause,
        "dismiss_all must not leave a pending rebuild behind"
    );

    // `stop` clears the table as well: the next round starts from a zero
    // failure count instead of abandoning the window immediately.
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());
    host.start();
    for _ in 0..3 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }
    let failures_before_stop = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "stand-in Space mismatch detected")
        .filter_map(|event| event.fields.get("rebuildCount").cloned())
        .collect::<Vec<_>>();
    assert_eq!(failures_before_stop, ["0", "1", "2"]);

    host.shutdown();
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let events = diagnostics.0.borrow();
    assert!(
        !events.iter().any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message.starts_with("stand-in Space")
        }),
        "stop must not leave a pending rebuild behind: {events:?}"
    );
    let last_failure = events
        .iter()
        .filter(|event| event.message == "stand-in Space mismatch detected")
        .filter_map(|event| event.fields.get("rebuildCount").cloned())
        .next_back();
    assert_eq!(
        last_failure.as_deref(),
        Some("0"),
        "the cleared table starts a new failure count"
    );
}

#[test]
fn a_window_that_stops_being_a_proxy_drops_its_pending_rebuild() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(WindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"]
    );
    let presentations_before = standins.presentations.borrow().len();

    // The window now fits its container, so the layout memory records a real
    // window instead of a snapshot proxy.
    world
        .borrow_mut()
        .limits
        .insert(WindowId(1), WindowLimits::unconstrained());
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        standins.presentations.borrow().len(),
        presentations_before,
        "a window that is no longer a proxy must not get a stand-in back"
    );
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "stand-in Space stand-in rebuilt"),
        "the stale pending entry is dropped instead of rebuilt"
    );
}

#[test]
fn a_rect_mismatch_rewrites_the_standin_frame_once_and_never_dismisses() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let expected = expected_standin_rect(&standins);
    // The platform clamped the stand-in beyond the layout tolerance.
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            expected.origin.x,
            expected.origin.y,
            expected.size.width + 40.0,
            expected.size.height + 40.0,
        ),
    );
    let writes_before = world.borrow().writes;
    let live_reads_before = world.borrow().live_read_ids.len();

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "the first mismatch rewrites the frame in place instead of dismissing"
    );
    let presentations = standins.presentations.borrow();
    assert_eq!(
        presentations.len(),
        2,
        "the first mismatch rewrites exactly one frame"
    );
    assert_eq!(
        presentations[1].1, expected,
        "the rewrite uses the cached layout rect"
    );
    assert_eq!(
        world.borrow().writes,
        writes_before,
        "rewriting a stand-in frame never writes a real window"
    );
    assert!(
        !world.borrow().live_read_ids[live_reads_before..]
            .contains(&standin_window_number(WindowId(1))),
        "the comparison reads Spool's own frame, not the real window's live frame"
    );
    assert_eq!(
        standins.frame_reads.borrow().as_slice(),
        &[WindowId(1)],
        "rect convergence reads the Spool-owned stand-in frame exactly once"
    );

    let rect_events = standin_rect_events(&diagnostics);
    assert_eq!(rect_events.len(), 1, "{rect_events:?}");
    assert_eq!(rect_events[0].level, spool_domain::DiagnosticLevel::Notice);
    assert_eq!(
        diagnostics.category(),
        spool_domain::DiagnosticCategory::StandinSpace
    );
}

#[test]
fn a_second_rect_mismatch_dismisses_and_rebuilds_from_the_cached_rect() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let expected = expected_standin_rect(&standins);
    let screenshot = WindowScreenshot {
        data: vec![7],
        pixel_width: 10,
        pixel_height: 5,
    };
    standins.content.borrow_mut().insert(
        WindowId(1),
        StandInContent::Snapshot(Some(screenshot.clone())),
    );
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            expected.origin.x + 30.0,
            expected.origin.y + 30.0,
            expected.size.width,
            expected.size.height,
        ),
    );

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "the first observation only rewrites"
    );

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1", "present:1"],
        "the second observation takes the dismiss-and-rebuild path"
    );
    let presentations = standins.presentations.borrow();
    assert_eq!(
        presentations.len(),
        3,
        "one rewrite, then one rebuild from the pending table"
    );
    let (rebuilt_window, rebuilt_rect, rebuilt_content) = presentations
        .last()
        .expect("the pending rebuild presents the stand-in again");
    assert_eq!(*rebuilt_window, WindowId(1));
    assert_eq!(
        *rebuilt_rect, expected,
        "the rebuild uses the cached interaction rect"
    );
    assert_eq!(
        *rebuilt_content,
        StandInContent::Snapshot(Some(screenshot)),
        "the rebuild keeps the content captured before dismiss"
    );

    let rect_events = standin_rect_events(&diagnostics);
    assert_eq!(
        rect_events
            .iter()
            .filter(|event| event.message.contains("rewrote"))
            .count(),
        1,
        "{rect_events:?}"
    );
    assert_eq!(
        rect_events
            .iter()
            .filter(|event| event.message.contains("dismissed"))
            .count(),
        1,
        "{rect_events:?}"
    );
}

#[test]
fn a_persistently_clamped_rect_abandons_after_three_failed_rebuilds() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let expected = expected_standin_rect(&standins);
    // AppKit rejects the frame on every rebuild: without the 3-strike bound
    // this would rewrite and destroy forever.
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            expected.origin.x,
            expected.origin.y,
            expected.size.width + 40.0,
            expected.size.height + 40.0,
        ),
    );

    for _ in 0..8 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    let errors = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "stand-in Space rebuild abandoned"
        })
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(
        errors[0].fields.get("abandoned").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        errors[0].fields.get("rebuildCount").map(String::as_str),
        Some("3"),
        "three failed rebuilds end the round"
    );
    assert!(
        errors[0]
            .fields
            .get("reason")
            .is_some_and(|reason| reason.contains("frame")),
        "{errors:?}"
    );
    let rewrites = standin_rect_events(&diagnostics)
        .iter()
        .filter(|event| event.message.contains("rewrote"))
        .count();
    assert_eq!(
        rewrites, 4,
        "one rewrite per presented stand-in, including each rebuild"
    );

    // The abandoned placeholder is left alone from here on.
    let events_after_abandon = standins.events.borrow().clone();
    let presentations_after_abandon = standins.presentations.borrow().len();
    let reads_after_abandon = standins.frame_reads.borrow().len();
    for _ in 0..2 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }
    assert_eq!(standins.events.borrow().as_slice(), events_after_abandon);
    assert_eq!(
        standins.presentations.borrow().len(),
        presentations_after_abandon,
        "an abandoned placeholder is not rewritten or rebuilt"
    );
    assert_eq!(
        standins.frame_reads.borrow().len(),
        reads_after_abandon,
        "an abandoned placeholder is not compared again"
    );
}
