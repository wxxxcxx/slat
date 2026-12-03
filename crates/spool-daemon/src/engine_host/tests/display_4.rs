use super::*;

/// Ticket 04: with a managed window on the target display, activation happens
/// and the engine's current Space points at the Space that display is showing
/// — the same Space the platform was left on, so nothing visibly switched.
#[test]
fn focus_display_activates_the_target_window_without_moving_the_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(WindowId(1)), live_window(WindowId(2))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    host.start();
    world.borrow_mut().activated.clear();
    let display_spaces_before = world
        .borrow()
        .displays
        .iter()
        .map(|display| display.current_space)
        .collect::<Vec<_>>();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(world.borrow().activated.last(), Some(&WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(8)),
        "the engine points at the Space the target display is showing"
    );
    assert_eq!(
        world
            .borrow()
            .displays
            .iter()
            .map(|display| display.current_space)
            .collect::<Vec<_>>(),
        display_spaces_before
    );
    assert!(
        world.borrow().space_switch_requests.is_empty(),
        "activation is not a Space switch"
    );
}

/// Ticket 04: a target display showing nothing Spool manages gets the pointer
/// at its visible-frame centre, and the engine's current Space still points at
/// the Space that display is showing (not at a Space nobody shows).
#[test]
fn focus_display_on_an_empty_display_moves_only_the_pointer() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = Vec::new();
    world.borrow_mut().spaces = HashMap::new();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    host.start();
    world.borrow_mut().activated.clear();
    let switches_before = world.borrow().space_switch_requests.len();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert!(world.borrow().activated.is_empty());
    assert_eq!(
        world.borrow().pointer,
        Point::new(1600.0, 450.0),
        "the pointer lands at the target display's visible-frame centre"
    );
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert_eq!(host.spaces.focus_owner(), FocusOwner::None);
    assert_eq!(world.borrow().space_switch_requests.len(), switches_before);
}

/// Ticket 04: an unreadable target Space is an explicit failure, never a
/// guess. Nothing may be activated, warped, or recorded as the focus display.
#[test]
fn focus_display_fails_when_the_target_space_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    displays[1].current_space = None;
    world.borrow_mut().displays = displays;
    host.start();
    world.borrow_mut().activated.clear();
    let current_space = host.spaces.current_space();
    let focus_owner = host.spaces.focus_owner();
    let pointer = world.borrow().pointer;
    let writes = world.borrow().writes;
    let switches_before = world.borrow().space_switch_requests.len();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Failed
    );
    assert_eq!(host.spaces.current_space(), current_space);
    assert_eq!(host.spaces.focus_owner(), focus_owner);
    assert!(world.borrow().activated.is_empty());
    assert_eq!(world.borrow().pointer, pointer);
    assert_eq!(world.borrow().writes, writes);
    assert_eq!(host.focus_guard.focus_display_id, None);
    assert_eq!(world.borrow().space_switch_requests.len(), switches_before);
    let events = diagnostics.0.borrow().clone();
    assert!(
        events.iter().any(
            |event| event.message == "display focus target Space unreadable"
                && event
                    .fields
                    .get("reason")
                    .is_some_and(|reason| reason.contains("right"))
        ),
        "the failure names the display it could not read: {events:?}"
    );
}

/// Ticket 04, spec §3.5: the focus-display chain is fixed. With no readable
/// focused window the remembered display answers over the active one, and the
/// role of "active" is never played by a display merely because it is first.
#[test]
fn focus_display_remembered_display_wins_over_the_active_one() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    displays[0].is_active = false;
    displays[1].is_active = false;
    world.borrow_mut().displays = displays.clone();
    host.start();
    host.spaces.set_focused_window(None);
    host.focus_guard.focus_display_id = Some(DisplayId("right".into()));

    assert_eq!(
        host.focus_display(&displays).map(|display| display.id),
        Some(DisplayId("right".into())),
        "the remembered display answers before the inventory head"
    );

    // The remembered display disappears from inventory: the chain falls to
    // the first entry, which is the only remaining tier.
    assert_eq!(
        host.focus_display(&displays[..1]).map(|display| display.id),
        Some(DisplayId("left".into())),
        "an unplugged remembered display is not the focus display"
    );
}

#[test]
fn a_rebuild_after_a_display_change_registers_the_target_of_its_own_layout_projection() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
    let stale_target = *standins
        .targets
        .borrow()
        .get(&WindowId(1))
        .expect("the initial layout registered a snapshot target");
    let stale_rect = expected_standin_rect(&standins);

    // The stand-in follows the new front Space while the window's own Space
    // goes to the background, so the rebuild waits for Space 7 to return.
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(WindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"],
        "the rebuild is pending while the target Space is hidden"
    );
    let registered_before_display_change = standins.registered.borrow().len();

    // The display shrinks while the rebuild is pending, and the stand-in's own
    // Space read is missing on the tick the rebuild runs: no live fact either
    // verifies or dismisses the stand-in, so the pending entry survives the
    // layout pass that lays the proxy out at its new size.
    let mut resized = single_display_with_spaces(7, 8);
    resized.frame = Rect::new(0.0, 0.0, 500.0, 800.0);
    resized.visible_frame = Rect::new(0.0, 25.0, 500.0, 750.0);
    resized.current_space = Some(SpaceId(7));
    world.borrow_mut().displays = vec![resized];
    world.borrow_mut().space = SpaceId(7);
    world.borrow_mut().fail_spaces_for = Some(standin_window_number(WindowId(1)));
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    let presentations = standins.presentations.borrow();
    let (rebuilt_window, rebuilt_rect, _) = presentations
        .last()
        .expect("the pending rebuild presents the stand-in again");
    assert_eq!(*rebuilt_window, WindowId(1));
    assert_ne!(
        *rebuilt_rect, stale_rect,
        "the display change moved the proxy rect"
    );
    let registered = standins.registered.borrow();
    let registered_after = &registered[registered_before_display_change..];
    assert_eq!(
        registered_after.len(),
        2,
        "the layout pass and the rebuild each register one target"
    );
    let rebuilt_target = registered_after[1].1;
    assert_ne!(
        rebuilt_target, stale_target,
        "the rebuild must not reuse the target captured when the stand-in was dismissed"
    );
    assert_ne!(
        rebuilt_target.best_capture_size, stale_target.best_capture_size,
        "the old best capture size must not survive a display change"
    );
    assert_eq!(
        registered_after[0].1, rebuilt_target,
        "the rebuild registers the same projection the layout pass just applied"
    );
    let rect_aspect = rebuilt_rect.size.width / rebuilt_rect.size.height;
    assert!(
        (rebuilt_target.target_aspect_ratio - rect_aspect).abs() < 1e-9,
        "the target aspect ratio follows the presented rect: {rebuilt_target:?} vs {rebuilt_rect:?}"
    );
    let capture_aspect =
        rebuilt_target.best_capture_size.width / rebuilt_target.best_capture_size.height;
    assert!(
        (capture_aspect - rect_aspect).abs() < 1e-9,
        "the capture size keeps the presented rect's proportions: {rebuilt_target:?}"
    );
}

#[test]
fn the_rule_display_falls_back_to_the_focus_display_when_no_owner_is_listed() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(scenario, RuleSet::empty());
    host.start();
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1), vec![SpaceId(99)]);
    let displays = desktop.state().borrow().displays.clone();

    // Space #99 is listed by no display and the engine Space is unknown, so
    // the focus display is the documented Q3 fallback.
    let display = host
        .rule_window_display(&displays, WindowId(1), SpaceId(99))
        .expect("the focus display answers");
    assert_eq!(display.id.0, "scripted-display");
}

/// Checkbox 4 + §6.4: `focusDisplay` aimed at a display showing a native
/// fullscreen Space moves only the pointer. It must not point the engine at
/// the fullscreen Space, activate anything, switch any display's Space, or
/// lay anything out.
#[test]
fn focus_display_on_a_fullscreen_sibling_moves_only_the_pointer() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = Vec::new();
    world.borrow_mut().spaces = HashMap::new();
    world.borrow_mut().displays = displays_with_a_fullscreen_sibling();
    host.start();
    let engine_space_before = host.spaces.current_space();
    let display_spaces_before = world
        .borrow()
        .displays
        .iter()
        .map(|display| display.current_space)
        .collect::<Vec<_>>();
    let switches_before = world.borrow().space_switch_requests.len();
    let writes_before = world.borrow().writes;
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused,
        "pointer-only focus still reports `focused` (§3.4)"
    );

    let target = world.borrow().displays[1].visible_frame;
    assert_eq!(
        world.borrow().pointer,
        Point::new(
            target.origin.x + target.size.width / 2.0,
            target.origin.y + target.size.height / 2.0
        ),
        "the pointer lands at the fullscreen display's visible-frame centre"
    );
    assert!(world.borrow().activated.is_empty(), "nothing is activated");
    assert_eq!(
        host.spaces.current_space(),
        engine_space_before,
        "the engine's current Space is not pointed at the fullscreen Space"
    );
    assert_eq!(
        world
            .borrow()
            .displays
            .iter()
            .map(|display| display.current_space)
            .collect::<Vec<_>>(),
        display_spaces_before,
        "neither display's visible Space changes"
    );
    assert_eq!(
        world.borrow().space_switch_requests.len(),
        switches_before,
        "the command never switches a Space"
    );
    assert_eq!(world.borrow().writes, writes_before, "no window is written");
    assert_eq!(
        host.focus_guard.focus_display_id,
        Some(DisplayId("right".into())),
        "the focus display fact still records which display was aimed at"
    );
}
