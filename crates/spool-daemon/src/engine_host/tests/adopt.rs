use super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use spool_domain::LogicalWindowId;

#[test]
fn session_window_set_poll_ignores_auxiliary_layers_and_tiny_windows() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.poll_session_window_set();
    let _ = host.scheduler.take_for_tick();

    let mut dock = live_window(WindowId(9));
    dock.window.layer = WindowLayer::Dock;
    dock.window.cg_bounds = Some(Rect::new(0.0, 900.0, 1000.0, 180.0));
    let mut tiny = live_window(WindowId(10));
    tiny.window.cg_bounds = Some(Rect::new(10.0, 10.0, 40.0, 40.0));
    world.borrow_mut().windows.extend([dock, tiny]);

    host.poll_session_window_set();

    assert!(
        host.scheduler.take_for_tick().is_none(),
        "Dock/menu surfaces and sub-50pt helper windows are not tiling candidates"
    );
}

#[test]
fn session_window_set_poll_marks_only_real_collection_changes() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();

    host.poll_session_window_set();
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("the first real snapshot establishes a baseline mark")
            .contains(spool_domain::DirtyReason::SessionWindowSetChanged)
    );
    host.poll_session_window_set();
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "an unchanged poll must stay idle"
    );

    world.borrow_mut().windows[0].window.is_on_screen = false;
    host.poll_session_window_set();
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("an on-screen membership change marks dirty")
            .contains(spool_domain::DirtyReason::SessionWindowSetChanged)
    );
}

#[test]
fn appeared_window_is_placed_from_a_single_live_read_before_the_next_tick() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    let default_frame = Rect::new(250.0, 180.0, 720.0, 520.0);
    add_appeared_window(&world, window_id, default_frame, vec![SpaceId(7)]);
    let display = host.target_display().unwrap().visible_frame;
    let snapshot_reads_before = world.borrow().reads;
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        writes_to_window(&world, window_id),
        1,
        "the appearance itself writes the window, without waiting for a tick"
    );
    assert!(
        world.borrow().writes > writes_before + 1,
        "the unified Cached pass also reflows shifted neighbours immediately"
    );
    assert_eq!(
        world.borrow().reads,
        snapshot_reads_before,
        "the fast path reads one named window, never the snapshot inventory"
    );
    let tree = current_view(&host.spaces).spine_tree();
    let node = tree
        .find_leaf(legacy_surface_to_logical(window_id))
        .map(|(node_id, _)| node_id)
        .expect("the new window joins the current chain");
    assert_eq!(
        world.borrow().frames[&window_id],
        tree.compute_layout(display)[&node],
        "the fast-path frame is exactly the chain's target for this window"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowAppeared)),
        "the settled pass is still scheduled as the correction"
    );
}

#[test]
fn a_known_window_reannounced_as_appeared_is_not_written_again() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    let writes_before = world.borrow().writes;

    // A Space change re-registers observation and announces the windows that
    // became enumerable, including ones already at their target.
    host.on_window_fact(WindowFactChange::Appeared(WindowId(1)));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "an already-placed window owes no fast-path write"
    );
}

#[test]
fn an_appeared_window_the_classifier_does_not_tile_is_never_written() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == window_id)
        .unwrap()
        .subrole = Some(["AX", "Dialog"].concat());
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "a floating window owes no tiled frame write"
    );
    assert!(
        host.spaces
            .is_floating_container(legacy_surface_to_logical(window_id)),
        "the same classification the reconcile would apply happened now"
    );
    assert!(
        !current_view(&host.spaces)
            .window_chain()
            .contains(legacy_surface_to_logical(window_id)),
        "a floating window never joins the Window Chain"
    );
}

#[test]
fn unreadable_membership_places_the_appeared_window_by_display_geometry() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    // After startup the system focus sits on the last window the engine
    // inserted, which is what the next insertion follows.
    system_focused(&world, Some(WindowId(2)));
    host.note_focus_event(Some(WindowId(2)));
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world.borrow_mut().fail_spaces_for = Some(window_id);
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        writes_to_window(&world, window_id),
        1,
        "the largest-overlap display is the geometry fallback"
    );
    assert!(world.borrow().writes > writes_before);
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("window Space membership unreadable")),
        "the fallback is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn the_fast_path_judges_geometry_by_windowserver_bounds_not_the_ax_frame() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    // Accessibility already echoes the frame Spool is about to ask for, while
    // the compositor still shows the application's default frame. Judging by
    // the AX frame would conclude "already in place" and skip the write the
    // user needs; the WindowServer bounds are what the decision must use.
    //
    // The target is computed from the chain the fast path will create, so it
    // is the frame the write is about to request.
    let display = host.target_display().unwrap().visible_frame;
    let default_frame = Rect::new(250.0, 180.0, 720.0, 520.0);
    {
        let mut world = world.borrow_mut();
        world
            .windows
            .iter_mut()
            .find(|live| live.id() == window_id)
            .unwrap()
            .frame = Some(expected_target_frame(&host.spaces, window_id, display));
        world.frames.insert(window_id, default_frame);
        world.window_server_frames.insert(window_id, default_frame);
    }
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        writes_to_window(&world, window_id),
        1,
        "the stale AX echo must not make the compositor's default frame look placed"
    );
    assert!(world.borrow().writes > writes_before);
}

#[test]
fn the_fast_path_runs_without_waiting_for_a_snapshot_generation() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    // A whole-session capture is outstanding: every generation-gated read
    // fails until a caller waits, which is the 1.1s tail this path exists to
    // bypass. The fast path must still place the window.
    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world.borrow_mut().fail_live_until_snapshot_ensured = true;
    let ensures_before = world.borrow().snapshot_ensures;
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before,
        "the fast path never waits for the snapshot generation"
    );
    assert_eq!(
        writes_to_window(&world, window_id),
        1,
        "the window is placed while the generation is still invalidated"
    );
    assert!(world.borrow().writes > writes_before);
}

#[test]
fn unreadable_visible_window_does_not_prevent_adopting_readable_windows() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().fail_live_window_for = Some(WindowId(1));

    host.start();

    let managed = host.spaces.managed_window_ids();
    assert!(managed.contains(&LogicalWindowId(2)));
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window fact unreadable"
            && event.fields.get("window") == Some(&"1".into())
    }));
}

#[test]
fn first_window_of_app_is_the_first_window_observed_for_the_pid() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                first_window_of_app: Some(true),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    let mut first = scripted_window(3);
    let mut second = scripted_window(4);
    second.window.pid = first.window.pid;
    second.title = Some("Scripted second".into());
    first.title = Some("Scripted first".into());
    desktop.state().borrow_mut().windows = vec![first, second];

    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        managed_layers(&host, WindowId(3)),
        (false, true),
        "the first observed window of the pid matches"
    );
    assert_eq!(managed_layers(&host, WindowId(4)), (true, false));
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

#[test]
fn an_application_that_undoes_the_fast_path_write_is_reasserted_and_then_hands_off() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    // After startup the system focus sits on the last window the engine
    // inserted, which is what the next insertion follows.
    system_focused(&world, Some(WindowId(2)));
    host.note_focus_event(Some(WindowId(2)));
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    let default_frame = Rect::new(250.0, 180.0, 720.0, 520.0);
    add_appeared_window(&world, window_id, default_frame, vec![SpaceId(7)]);
    let display = host.target_display().unwrap().visible_frame;
    host.on_window_fact(WindowFactChange::Appeared(window_id));
    let target = expected_target_frame(&host.spaces, window_id, display);
    assert_eq!(world.borrow().frames.get(&window_id), Some(&target));
    let writes_after_fast_path = writes_to_window(&world, window_id);

    // A newly launched application's opening animation restores its default
    // frame after the fast-path write and posts no further notification.
    world.borrow_mut().frames.insert(window_id, default_frame);
    let mut clock = std::time::Instant::now();
    let mut later = || {
        clock += Duration::from_secs(1);
        clock
    };
    host.confirm_appeared_writes(later());
    assert_eq!(
        writes_to_window(&world, window_id),
        writes_after_fast_path + 1,
        "the confirmation re-asserts the settled target"
    );
    assert_eq!(world.borrow().frames.get(&window_id), Some(&target));

    // The first confirmation can still race the animation, so one more loss
    // gets one more attempt.
    world.borrow_mut().frames.insert(window_id, default_frame);
    host.confirm_appeared_writes(later());
    assert_eq!(
        writes_to_window(&world, window_id),
        writes_after_fast_path + 2
    );

    // A third loss is diagnosed and handed back to the reconcile instead of
    // rewriting the frame forever.
    world.borrow_mut().frames.insert(window_id, default_frame);
    host.confirm_appeared_writes(later());
    assert_eq!(
        writes_to_window(&world, window_id),
        writes_after_fast_path + 2,
        "confirmation attempts are bounded"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.fields.get("reason").map(String::as_str) == Some("frame not retained")
        }),
        "an application that keeps rejecting its target must be diagnosed"
    );
}

#[test]
fn a_covered_appeared_window_confirmation_reasserts_with_a_park() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    let default_frame = Rect::new(250.0, 180.0, 720.0, 520.0);
    add_appeared_window(&world, window_id, default_frame, vec![SpaceId(7)]);
    world.borrow_mut().limits.insert(
        window_id,
        WindowLimits {
            min_width: Some(900.0),
            min_height: Some(700.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.on_window_fact(WindowFactChange::Appeared(window_id));
    assert!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "park:3"),
        "the covered appearance parks the real window"
    );

    // The application restores its default frame without posting a fact.
    world.borrow_mut().frames.insert(window_id, default_frame);
    if let Some(live) = world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == window_id)
    {
        live.frame = Some(default_frame);
    }
    world.borrow_mut().events.borrow_mut().clear();
    host.confirm_appeared_writes(std::time::Instant::now() + Duration::from_secs(1));

    assert!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "park:3"),
        "a Cover confirmation reasserts through Park so EUI stays suppressed: {:?}",
        world.borrow().events.borrow()
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        !spool_domain::frame_is_visible(world.borrow().frames[&window_id], &[display]),
        "the confirmation puts the real window back off screen"
    );
}

#[test]
fn an_onscreen_layout_correction_stays_a_place_without_eui_suppression() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    let display = host.target_display().unwrap().visible_frame;
    let displaced = Rect::new(30.0, 50.0, 200.0, 150.0);
    assert!(spool_domain::frame_is_visible(displaced, &[display]));
    world.borrow_mut().frames.insert(WindowId(1), displaced);
    if let Some(live) = world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == WindowId(1))
    {
        live.frame = Some(displaced);
    }
    world.borrow_mut().events.borrow_mut().clear();

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.on_tick();

    let events = world.borrow().events.borrow().clone();
    assert!(
        events.iter().any(|event| event == "write:1"),
        "the on-screen correction writes the window: {events:?}"
    );
    assert!(
        events
            .iter()
            .all(|event| event != "park:1" && event != "unpark:1"),
        "an on-screen Place must not suppress EUI: {events:?}"
    );
}
