use super::*;

#[test]
fn a_rebuilt_standin_reuses_the_capabilities_already_read_for_its_window() {
    let standins = RecordingEngineStandIns::default();
    let mut world = proxied_window_world(SpaceId(7));
    world
        .control_capabilities
        .insert(WindowId(1), all_controls_enabled());
    let (mut host, _world, _diagnostics) = host_with_standin_space_probe(world, standins.clone());

    host.start();
    host.refresh_standin_control_capabilities();
    let rect = *standins
        .rects
        .borrow()
        .get(&WindowId(1))
        .expect("the proxied window starts covered");
    let point = Point::new(rect.origin.x + 10.0, rect.origin.y + 10.0);
    host.update_standin_control_hover(point);
    assert!(
        standins
            .control_presentations
            .borrow()
            .last()
            .is_some_and(|(_, presentation)| presentation
                .controls
                .iter()
                .all(|state| state.enabled))
    );

    // The presented frame drifts from the remembered layout rect: the first
    // reconcile rewrites it, the second destroys and re-presents the stand-in.
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            rect.origin.x + 40.0,
            rect.origin.y,
            rect.size.width,
            rect.size.height,
        ),
    );
    host.sync_windows(spool_domain::PassOrigin::Background);
    let presentations_before_rebuild = standins.control_presentations.borrow().len();
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        standins
            .events
            .borrow()
            .iter()
            .any(|event| event == "dismiss:1"),
        "the drifted stand-in is destroyed and re-presented: {:?}",
        standins.events.borrow()
    );
    let presentations = standins.control_presentations.borrow();
    assert!(
        presentations.len() > presentations_before_rebuild,
        "the re-presented stand-in re-pushes its cluster instead of leaving the new platform window blank"
    );
    let (window, presentation) = presentations.last().expect("a post-rebuild presentation");
    assert_eq!(*window, WindowId(1));
    assert!(
        presentation.controls.iter().all(|state| state.enabled),
        "the rebuild keeps the capabilities the engine already read, got {:?}",
        presentation.controls
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true)),
        "the pointer never left, so the rebuilt cluster stays revealed"
    );
}

#[test]
fn a_closed_window_dismisses_its_standin() {
    let (mut host, world, standins, _diagnostics) = control_host();
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(800.0),
            min_height: Some(600.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert!(standins.presented.borrow().contains_key(&WindowId(1)));

    world
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(1));
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        !standins.presented.borrow().contains_key(&WindowId(1)),
        "membership reconcile dismisses the cover after the close landed"
    );
}

#[test]
fn disabling_the_feature_restores_the_plain_standin() {
    let config = LayoutConfig {
        standin_controls: spool_domain::StandInControlsConfig {
            enabled: false,
            blur: true,
        },
        ..LayoutConfig::default()
    };
    let (mut host, world, standins, _diagnostics) = host_with_control_standin(config);

    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert_eq!(
        world.borrow().control_capability_reads,
        0,
        "disabled controls do not probe Accessibility"
    );
    assert!(standins.control_visibility.borrow().is_empty());
    assert!(standins.control_presentations.borrow().is_empty());
}

#[test]
fn minimizing_clears_grace_and_dismisses_the_standin_then_restoring_rebuilds_it() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));
    assert!(host.controls_are_pending_for(WindowId(1)));

    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(800.0),
            min_height: Some(600.0),
            ..WindowLimits::unconstrained()
        },
    );
    world.borrow_mut().windows[0].is_minimized = true;
    host.on_window_fact(WindowFactChange::Minimized(WindowId(1)));

    assert!(
        !host.controls_are_pending_for(WindowId(1)),
        "the Minimized fact ends the grace period"
    );
    assert!(
        standins.control_grace.borrow().is_empty(),
        "the published grace set is cleared too"
    );

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert!(
        !standins.presented.borrow().contains_key(&WindowId(1)),
        "membership reconcile removes the minimized window and dismisses its stand-in"
    );
    assert!(
        !host.engine.tiling_window_ids().contains(&WindowId(1)),
        "a minimized window is no longer layout writable"
    );

    let reads_before = world.borrow().control_capability_reads;
    world.borrow_mut().windows[0].is_minimized = false;
    host.on_window_fact(WindowFactChange::Restored(WindowId(1)));
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        standins.presented.borrow().contains_key(&WindowId(1)),
        "restoring re-adds the window and the layout builds its stand-in again"
    );
    assert!(
        world.borrow().control_capability_reads > reads_before,
        "the rebuilt stand-in probes capabilities again instead of reusing stale ones"
    );
}
