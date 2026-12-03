use super::*;

#[test]
fn unplugging_the_display_that_holds_a_parked_window_reanchors_it_to_a_remaining_edge() {
    let (mut host, world, diagnostics) = host_with_a_window_parked_on_the_secondary_display();
    let before = diagnostics.0.borrow().len();
    let parked = world.borrow().frames[&WindowId(2)];
    assert!(
        is_offscreen(parked, &[world.borrow().displays[1].visible_frame]),
        "the fixture parks the window outside the secondary display: {parked:?}"
    );

    // The user unplugs the secondary display. Its Space survives in the engine
    // (Spec §5.4 / Q12) but no display lists it any more, so the owner rule has
    // no answer and the active display has to anchor the parked frame.
    world.borrow_mut().displays.remove(1);
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    let main = world.borrow().displays[0].visible_frame;
    let after = world.borrow().frames[&WindowId(2)];
    assert!(
        is_offscreen(after, &[main]),
        "the re-anchored park frame sits outside the remaining display: {after:?}"
    );
    assert_ne!(
        after, parked,
        "the frame was rewritten, not left on the gone edge"
    );
    assert_eq!(
        after.size, parked.size,
        "re-anchoring keeps the parked size"
    );
    assert_eq!(
        host.spaces.window_space(WindowId(2)),
        Some(SpaceId(9)),
        "rescuing a parked window never changes its Known Space"
    );
    assert_eq!(
        world.borrow().spaces[&WindowId(2)],
        vec![SpaceId(9)],
        "the live Space membership is untouched: macOS owns it, not Spool"
    );
    assert!(
        diagnostics.0.borrow().iter().skip(before).all(|event| {
            event.fields.get("window") != Some(&"2".to_string())
                || event.level != spool_domain::DiagnosticLevel::Error
        }),
        "a successful rescue is not diagnosed as a failure: {:?}",
        diagnostics
            .0
            .borrow()
            .iter()
            .skip(before)
            .collect::<Vec<_>>()
    );
}

#[test]
fn the_parked_rescue_leaves_a_user_window_on_the_vanished_display_where_macos_put_it() {
    let (mut host, world, _) = host_with_a_window_parked_on_the_secondary_display();
    world.borrow_mut().displays[1].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(9),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(20),
            kind: SpaceType::UserDesktop,
        },
    ]);
    let user_frame = Rect::new(1200.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        // Back to the primary display's own Space, and the user window lives on
        // a background Space of the secondary display: no display shows it, so
        // Spool never adopts it and no frame write of its own can happen.
        world.displays[0].current_space = Some(SpaceId(7));
        world.space = SpaceId(7);
        world.windows.push(live_window(WindowId(5)));
        world.spaces.insert(WindowId(5), vec![SpaceId(20)]);
        world.frames.insert(WindowId(5), user_frame);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(5))
            .unwrap()
            .frame = Some(user_frame);
    }
    assert!(!host.spaces.parks_real_window(WindowId(5)));
    assert_eq!(host.spaces.window_space(WindowId(5)), None);

    world.borrow_mut().displays.remove(1);
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert_eq!(
        world.borrow().frames[&WindowId(5)],
        user_frame,
        "the hot-plug rescue must not write a window it did not park (Spec §5.1)"
    );
    assert_eq!(
        world.borrow().spaces[&WindowId(5)],
        vec![SpaceId(20)],
        "the vanished display's window keeps the Space macOS gave it"
    );
    assert_eq!(host.spaces.window_space(WindowId(5)), None);
}

#[test]
fn a_parked_window_still_outside_a_current_display_is_not_rewritten() {
    let (mut host, world, _) = host_with_a_window_parked_on_the_secondary_display();
    let parked = world.borrow().frames[&WindowId(2)];
    let writes = world.borrow().writes;

    // The display list changes but the secondary display is still there: the
    // park edge belongs to a live display, so nothing is written.
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert_eq!(
        world.borrow().writes,
        writes,
        "a park frame that still sits outside a current display needs no write"
    );
    assert_eq!(
        world.borrow().frames[&WindowId(2)],
        parked,
        "the parked frame is untouched"
    );
}

#[test]
fn a_refused_parked_rescue_leaves_a_failure_diagnostic_and_keeps_the_old_frame() {
    let (mut host, world, diagnostics) = host_with_a_window_parked_on_the_secondary_display();
    let parked = world.borrow().frames[&WindowId(2)];
    world.borrow_mut().displays.remove(1);
    world.borrow_mut().reject_writes_for = Some(WindowId(2));
    let before = diagnostics.0.borrow().len();

    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert_eq!(
        world.borrow().frames[&WindowId(2)],
        parked,
        "a refused write does not move the window"
    );
    let events = diagnostics.0.borrow();
    let failure = events
        .iter()
        .skip(before)
        .find(|event| event.message == "parked window rescue refused")
        .expect("a rescue that could not be written is not reported as success");
    assert_eq!(failure.level, spool_domain::DiagnosticLevel::Error);
    assert_eq!(
        failure.fields.get("window"),
        Some(&"2".to_string()),
        "the diagnostic names the window that stayed offscreen"
    );
    assert!(
        host.spaces.parks_real_window(WindowId(2)),
        "the memory entry keeps the old parked frame so a later change retries it"
    );
}

#[test]
fn a_parked_rescue_that_cannot_read_the_display_inventory_retries_and_reports_once() {
    let (mut host, world, diagnostics) = host_with_a_window_parked_on_the_secondary_display();
    let parked = world.borrow().frames[&WindowId(2)];
    world.borrow_mut().displays.remove(1);
    world.borrow_mut().fail_displays = true;
    let before = diagnostics.0.borrow().len();

    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert_eq!(
        world.borrow().frames[&WindowId(2)],
        parked,
        "an unreadable inventory is not 'nothing to rescue': no guess is written"
    );
    let failures = diagnostics
        .0
        .borrow()
        .iter()
        .skip(before)
        .filter(|event| event.message == "parked rescue deferred")
        .count();
    assert_eq!(failures, 1, "the deferred retry leaves one diagnostic");

    // The next dirty tick retries without a new topology change. A repeated
    // failure inside the same episode does not repeat the line.
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    let failures = diagnostics
        .0
        .borrow()
        .iter()
        .skip(before)
        .filter(|event| event.message == "parked rescue deferred")
        .count();
    assert_eq!(failures, 1, "one episode, one diagnostic");

    world.borrow_mut().fail_displays = false;
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert!(
        is_offscreen(
            world.borrow().frames[&WindowId(2)],
            &[world.borrow().displays[0].visible_frame]
        ),
        "the retried rescue lands the window outside the remaining display"
    );
    assert_ne!(world.borrow().frames[&WindowId(2)], parked);
}

/// A window on a Space no display shows is left to macOS: no chain, no
/// geometry, and a diagnostic that says why.
#[test]
fn a_window_on_an_invisible_space_is_not_adopted_and_is_diagnosed() {
    let hidden = WindowId(44);
    let (mut host, world, diagnostics) = host_with_state();
    let displays = vec![single_display_with_spaces(1, 2)];
    let live = window_on_display(&displays[0], hidden);
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(hidden, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;
    let frame_before = world.borrow().frames[&hidden];

    host.start();

    assert_eq!(
        host.spaces.window_space(hidden),
        None,
        "a background Space's window is not adopted by the visible Space"
    );
    assert_eq!(
        world.borrow().frames[&hidden],
        frame_before,
        "Spool does not move a window it did not adopt"
    );
    assert_eq!(
        world.borrow().writes,
        0,
        "adoption on an invisible Space writes no geometry"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "window on a Space that is not visible"
                && event.fields.get("window") == Some(&hidden.0.to_string())
        }),
        "the skipped window is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
}

/// A vanished window's derived replacement must not beat the system focus fact
/// either: closing a window is a membership change like an appearance.
#[test]
fn membership_change_after_a_window_vanishes_adopts_the_system_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    assert_eq!(host.spaces.focus_owner(), FocusOwner::Tiling(WindowId(1)));
    let _ = host.scheduler.take_for_tick();

    {
        let mut world = world.borrow_mut();
        world.windows.retain(|live| live.id() != WindowId(1));
        world.spaces.remove(&WindowId(1));
        // The chain replacement would pick window 2; the system focus landed
        // on window 3.
        world.focused_window = Some(WindowId(3));
    }

    host.sync_visible_spaces(true);

    assert_eq!(
        host.spaces.focus_owner(),
        FocusOwner::Tiling(WindowId(3)),
        "a vanished window's derived replacement must not beat the system focus fact"
    );
}

#[test]
fn an_appeared_window_on_an_invisible_space_is_not_written() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(8)],
    );
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "a window whose Space no display shows is left alone"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| event
            .message
            .contains("window on a Space that is not visible")),
        "the skip is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn an_appeared_window_that_cannot_fit_is_parked_from_its_live_limits() {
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
    // A Slot this narrow cannot hold the application's minimum width, so the
    // settled pass would cover it with a stand-in and park the real window.
    world.borrow_mut().limits.insert(
        window_id,
        WindowLimits {
            min_width: Some(900.0),
            min_height: Some(700.0),
            ..WindowLimits::unconstrained()
        },
    );
    let display = host.target_display().unwrap().visible_frame;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    let parked = world.borrow().frames[&window_id];
    assert!(
        !spool_domain::frame_is_visible(parked, &[display]),
        "the real window is parked instead of staying on its default frame: {parked:?}"
    );
    let view = current_view(&host.spaces);
    let tree = view.spine_tree();
    let node = tree
        .find_leaf(window_id)
        .map(|(node_id, _)| node_id)
        .unwrap();
    let container = tree.compute_layout(display)[&node];
    assert!(
        container.size.width < 900.0,
        "the fixture really is below the application's minimum"
    );
}

#[test]
fn an_appeared_window_that_cannot_fit_is_covered_before_it_is_parked() {
    let stand_ins = RecordingEngineStandIns::default();
    let presentations = Rc::clone(&stand_ins.presentations);
    let registered = Rc::clone(&stand_ins.registered);
    let (mut host, world, _) = host_with_state_and_stand_ins(Box::new(stand_ins));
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
    world.borrow_mut().limits.insert(
        window_id,
        WindowLimits {
            min_width: Some(900.0),
            min_height: Some(700.0),
            ..WindowLimits::unconstrained()
        },
    );

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    let presented = presentations
        .borrow()
        .iter()
        .find(|(window, _, _)| *window == window_id)
        .cloned();
    let (_, cover_rect, _) =
        presented.expect("the Slot is covered before the real window is parked");
    assert!(
        spool_domain::frame_is_visible(cover_rect, &[host.target_display().unwrap().visible_frame]),
        "the cover sits in the Slot, not at the offscreen park frame: {cover_rect:?}"
    );
    assert!(
        registered
            .borrow()
            .iter()
            .any(|(window, _)| *window == window_id),
        "the cover is registered for a snapshot, as a settled pass would"
    );
    // Cover first, park second: a park before the cover would expose the Slot.
    assert!(
        presentations
            .borrow()
            .iter()
            .any(|(window, _, _)| *window == window_id),
        "the cover was presented in the same call as the park"
    );
}

#[test]
fn hidden_and_minimized_windows_release_their_slot_and_rejoin() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().windows[0].is_hidden = true;
    world.borrow_mut().windows[0].window.is_on_screen = false;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        !current_view(&host.spaces)
            .spine_tree()
            .all_window_ids()
            .contains(&WindowId(1))
    );

    world.borrow_mut().windows[0].is_hidden = false;
    world.borrow_mut().windows[0].window.is_on_screen = true;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        current_view(&host.spaces)
            .spine_tree()
            .all_window_ids()
            .contains(&WindowId(1))
    );

    world.borrow_mut().windows[0].is_minimized = true;
    world.borrow_mut().windows[0].window.is_on_screen = false;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        !current_view(&host.spaces)
            .spine_tree()
            .all_window_ids()
            .contains(&WindowId(1))
    );
}
