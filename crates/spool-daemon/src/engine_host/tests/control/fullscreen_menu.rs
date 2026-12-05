//! The fullscreen control menu: presses, dismissal and pointer Space.

use super::super::*;

#[test]
fn a_disabled_or_missing_fullscreen_button_never_dispatches() {
    for availability in [
        spool_domain::ControlAvailability::disabled(),
        spool_domain::ControlAvailability::missing(),
    ] {
        let (mut host, world, standins, _diagnostics) = control_host();
        world.borrow_mut().control_capabilities.insert(
            WindowId(1),
            StandInControlCapabilities {
                fullscreen: availability,
                ..all_controls_enabled()
            },
        );
        host.refresh_standin_control_capabilities();
        host.update_standin_control_hover(fullscreen_control_center());

        let presentation = standins
            .control_presentations
            .borrow()
            .last()
            .cloned()
            .expect("hover presents the controls");
        let shown = presentation
            .1
            .controls
            .iter()
            .any(|state| state.control == StandInControl::Fullscreen);
        assert_eq!(
            shown, availability.available,
            "{availability:?}: a missing fullscreen attribute hides the green control"
        );
        let started = host.begin_standin_control_press(fullscreen_control_center());
        if started {
            assert!(host.finish_standin_control_press(fullscreen_control_center()));
        }
        assert!(
            world.borrow().fullscreen_attempts.is_empty(),
            "{availability:?}: no fullscreen dispatch"
        );
    }
}

#[test]
fn an_absent_fullscreen_fact_presses_the_button_from_the_engine_loop() {
    let (mut host, world, _standins, diagnostics) = control_host();
    world.borrow_mut().windows.push(live_window(WindowId(1)));
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    assert!(host.begin_standin_control_press(fullscreen_control_center()));
    assert!(host.finish_standin_control_press(fullscreen_control_center()));

    // Reveal, activate and the attribute write happen on the input path; the
    // button press must not.
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("press-fullscreen:")),
        "the button fallback belongs to the engine loop"
    );

    host.set_standin_control_fallback_deadline(WindowId(1), Instant::now());
    host.confirm_pending_control_actions();
    host.confirm_pending_control_actions();

    assert_eq!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .filter(|event| event.starts_with("press-fullscreen:"))
            .count(),
        1,
        "the full-screen button fallback runs at most once"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "standin control action"
                && event.fields.get("control").map(String::as_str) == Some("fullscreen")
                && event.fields.get("action").map(String::as_str) == Some("write")
                && event.fields.get("outcome").map(String::as_str) == Some("unconfirmed")
        }),
        "the missing full-screen fact is diagnosed before the press"
    );
}

#[test]
fn a_click_outside_the_menu_closes_it_and_returns_to_the_ordinary_path() {
    let (mut host, world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    assert!(
        !host.begin_standin_control_press(Point::new(300.0, 200.0)),
        "a click on the stand-in but outside the menu is not a control press"
    );

    assert_eq!(last_presented_menu(&standins), Some(None));
    assert!(world.borrow().fullscreen_attempts.is_empty());
}

#[test]
fn choosing_the_menu_entry_enters_fullscreen_once() {
    let (mut host, world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    assert!(host.begin_standin_control_press(menu_item_center()));
    assert!(host.finish_standin_control_press(menu_item_center()));

    assert_eq!(world.borrow().fullscreen_attempts, vec![WindowId(1)]);
    assert_eq!(
        world.borrow().events.borrow().as_slice(),
        &["write:1", "activate:1", "fullscreen:1"],
        "a menu entry goes through the same reveal-first dispatch as the button"
    );
    assert_eq!(last_presented_menu(&standins), Some(None));
    assert!(host.controls_are_pending_for(WindowId(1)));
}

#[test]
fn dragging_off_a_menu_row_cancels_it() {
    let (mut host, world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    assert!(host.begin_standin_control_press(menu_item_center()));
    assert!(host.update_standin_control_drag(Point::new(900.0, 700.0)));
    assert!(
        !host.finish_standin_control_press(Point::new(900.0, 700.0)),
        "the drag already consumed the menu press"
    );
    assert!(world.borrow().fullscreen_attempts.is_empty());
}

#[test]
fn a_menu_entry_disabled_by_a_new_capability_read_never_dispatches() {
    let (mut host, world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    world.borrow_mut().control_capabilities.insert(
        WindowId(1),
        StandInControlCapabilities {
            fullscreen: spool_domain::ControlAvailability::disabled(),
            ..all_controls_enabled()
        },
    );
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.refresh_standin_control_capabilities();

    let menu = last_presented_menu(&standins)
        .flatten()
        .expect("the menu stays open");
    assert!(
        !menu.items[0].enabled,
        "a disabled capability greys the row"
    );

    assert!(host.begin_standin_control_press(menu_item_center()));
    assert!(host.finish_standin_control_press(menu_item_center()));
    assert!(world.borrow().fullscreen_attempts.is_empty());
}

#[test]
fn a_space_switch_and_a_dismissal_close_the_menu() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    host.on_system_event(SystemEvent::SpaceChanged);

    assert_eq!(last_presented_menu(&standins), Some(None));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
}

#[test]
fn the_menu_path_never_reads_accessibility() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.controls.set_menu_open_delay(std::time::Duration::ZERO);
    let reads_before = world.borrow().control_capability_reads;

    host.update_standin_control_hover(fullscreen_control_center());
    host.update_standin_control_menu();
    host.update_standin_control_hover(menu_item_center());
    let _ = host.begin_standin_control_press(menu_item_center());
    let _ = host.update_standin_control_drag(Point::new(900.0, 700.0));
    let _ = host.finish_standin_control_press(Point::new(900.0, 700.0));

    assert_eq!(
        world.borrow().control_capability_reads,
        reads_before,
        "hover, dwell, and menu clicks never read Accessibility"
    );
    assert!(
        standins.presented.borrow().contains_key(&WindowId(1)),
        "the menu path never touches the stand-in window"
    );
}

#[test]
fn a_control_action_outside_the_pointer_space_is_refused() {
    let (mut host, world, _standins, diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    assert!(host.begin_standin_control_press(fullscreen_control_center()));

    // The stand-in moves to another Space without a SpaceChanged event; the
    // action must still be refused at dispatch time.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    assert!(host.finish_standin_control_press(fullscreen_control_center()));

    assert!(
        world.borrow().fullscreen_attempts.is_empty(),
        "an action on a stand-in outside the pointer's Space never dispatches"
    );
    assert!(world.borrow().activated.is_empty());
    assert_eq!(world.borrow().interactive_writes, 0);
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("refused across a Space boundary")),
        "the refusal is aggregated, not written per click"
    );

    // Leaving the pointer's Space ends the episode and writes its one line.
    world.borrow_mut().space = SpaceId(8);
    if let Some(display) = world.borrow_mut().displays.first_mut() {
        display.current_space = Some(SpaceId(8));
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    let events = diagnostics.0.borrow().clone();
    let refusals = events
        .iter()
        .filter(|event| event.message == "pointer click refused across a Space boundary")
        .collect::<Vec<_>>();
    assert_eq!(refusals.len(), 1, "{events:?}");
    assert_eq!(refusals[0].level, spool_domain::DiagnosticLevel::Notice);
    assert_eq!(
        refusals[0].fields.get("window").map(String::as_str),
        Some("1")
    );
}

#[test]
fn a_menu_click_outside_the_pointer_space_is_refused() {
    let (mut host, world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);
    assert!(host.begin_standin_control_press(menu_item_center()));

    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    assert!(host.finish_standin_control_press(menu_item_center()));

    assert!(world.borrow().fullscreen_attempts.is_empty());
}

#[test]
fn a_vanished_window_closes_its_menu() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.refresh_standin_control_capabilities();

    assert_eq!(last_presented_menu(&standins), Some(None));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
}

#[test]
fn a_missing_fullscreen_capability_closes_an_open_menu() {
    let (mut host, world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    world.borrow_mut().control_capabilities.insert(
        WindowId(1),
        StandInControlCapabilities {
            fullscreen: spool_domain::ControlAvailability::missing(),
            ..all_controls_enabled()
        },
    );
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.refresh_standin_control_capabilities();

    assert_eq!(
        last_presented_menu(&standins),
        Some(None),
        "a control that vanished from the window takes its menu row away"
    );
}

#[test]
fn clicking_a_button_while_the_menu_is_open_closes_the_menu_and_presses_the_button() {
    let (mut host, world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    assert!(host.begin_standin_control_press(fullscreen_control_center()));

    assert_eq!(
        last_presented_menu(&standins),
        Some(None),
        "the click outside the menu dismisses it without swallowing the press"
    );
    assert!(host.finish_standin_control_press(fullscreen_control_center()));
    assert_eq!(world.borrow().fullscreen_attempts, vec![WindowId(1)]);
}
