//! Focus-display refusals: unreadable Space, missing ids and fullscreen siblings.

use super::super::*;

#[test]
fn focus_display_missing_exact_id_fails_without_side_effects() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let current_space = host.spaces.current_space();
    let activated = world.borrow().activated.clone();
    let pointer = world.borrow().pointer;
    let writes = world.borrow().writes;

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Id(DisplayId(
            "missing".into()
        ))),
        DisplayFocusOutcome::Failed
    );
    assert_eq!(host.spaces.current_space(), current_space);
    assert_eq!(world.borrow().activated, activated);
    assert_eq!(world.borrow().pointer, pointer);
    assert_eq!(world.borrow().writes, writes);
}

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
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(world.borrow().activated.last(), Some(&WindowId(2)));
    system_focused(&world, Some(WindowId(2)));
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

/// Ticket 04: a target display showing nothing Slat manages gets the pointer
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
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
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
    assert_eq!(host.focus_owner(), FocusOwner::None);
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
    let focus_owner = host.focus_owner();
    let pointer = world.borrow().pointer;
    let writes = world.borrow().writes;
    let switches_before = world.borrow().space_switch_requests.len();

    assert_eq!(
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Failed
    );
    assert_eq!(host.spaces.current_space(), current_space);
    assert_eq!(host.focus_owner(), focus_owner);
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
    host.note_focus_event(None);
    world.borrow_mut().focused_window = None;
    host.note_focus_event(None);
    world.borrow_mut().focused_now = None;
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
        host.focus_display_target(slat_platform_api::legacy::DisplayTarget::Direction(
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
