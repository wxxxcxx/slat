//! Rescuing windows parked on an unplugged or changed display.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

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
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(9)),
        "rescuing a parked window never changes its Known Space"
    );
    assert_eq!(
        world.borrow().spaces[&WindowId(2)],
        vec![SpaceId(9)],
        "the live Space membership is untouched: macOS owns it, not Slat"
    );
    assert!(
        diagnostics.0.borrow().iter().skip(before).all(|event| {
            event.fields.get("window") != Some(&"2".to_string())
                || event.level != slat_platform_api::legacy::DiagnosticLevel::Error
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
        // Slat never adopts it and no frame write of its own can happen.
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
    assert!(!host.spaces.parks_real_window(LogicalWindowId(5)));
    assert_eq!(host.spaces.window_space(LogicalWindowId(5)), None);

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
    assert_eq!(host.spaces.window_space(LogicalWindowId(5)), None);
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
    assert_eq!(
        failure.level,
        slat_platform_api::legacy::DiagnosticLevel::Error
    );
    assert_eq!(
        failure.fields.get("window"),
        Some(&"2".to_string()),
        "the diagnostic names the window that stayed offscreen"
    );
    assert!(
        host.spaces.parks_real_window(LogicalWindowId(2)),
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

#[test]
fn reanchored_park_write_is_a_park_for_eui_suppression() {
    let (mut host, world, _) = host_with_a_window_parked_on_the_secondary_display();
    world.borrow_mut().displays.remove(1);
    world.borrow_mut().events.borrow_mut().clear();

    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    let events = world.borrow().events.borrow().clone();
    assert!(
        events.iter().any(|event| event == "park:2"),
        "re-anchoring a parked frame emits Park, not Place: {events:?}"
    );
    assert!(
        events.iter().all(|event| event != "unpark:2"),
        "a parked re-anchor never unparks: {events:?}"
    );
}
