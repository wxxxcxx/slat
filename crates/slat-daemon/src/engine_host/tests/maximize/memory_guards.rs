//! Item #196: entering Monocle must cover and park a target whose real window
//! is still on screen, even when Layout Memory is empty or stale.

use super::super::*;
use super::monocle::{animated_monocle_host, press_monocle_on};
use slat_platform_api::legacy::LogicalWindowId;

fn event_position(events: &[String], needle: &str) -> usize {
    events
        .iter()
        .position(|event| event == needle)
        .unwrap_or_else(|| panic!("missing event {needle:?}: {events:?}"))
}

#[test]
fn monocle_entry_with_empty_memory_parks_the_visible_target_before_flight() {
    let (mut host, world, _) = animated_monocle_host();
    host.start();
    let display = host.target_display().unwrap().visible_frame;
    let target = LogicalWindowId(1);
    let live_frame = world.borrow().frames[&WindowId(1)];
    assert!(
        slat_platform_api::legacy::frame_is_visible(live_frame, &[display]),
        "the fixture target starts on screen: {live_frame:?}"
    );
    host.spaces.clear_all_layout_memory();
    assert!(
        !host.spaces.parks_real_window(target),
        "Layout Memory starts empty"
    );
    world.borrow_mut().events.borrow_mut().clear();

    press_monocle_on(&mut host, &world, WindowId(1));

    let before_settle = world.borrow().events.borrow().clone();
    let present = event_position(&before_settle, "standin-present:1");
    let park = event_position(&before_settle, "park:1");
    let frame = event_position(&before_settle, "standin-frame:1");
    assert!(
        present < park && park < frame,
        "cover presents, target parks, then the flight starts: {before_settle:?}"
    );
    assert!(
        !before_settle.iter().any(|event| event == "unpark:1"),
        "the target does not land before the flight ends: {before_settle:?}"
    );
    assert!(
        !host.spaces.parks_real_window(target),
        "the entry records the covered target placement, not a park"
    );

    settle_frame_animations(&mut host);
    let after_settle = world.borrow().events.borrow().clone();
    let frame = event_position(&after_settle, "standin-frame:1");
    let unpark = event_position(&after_settle, "unpark:1");
    assert!(
        frame < unpark,
        "the target lands through Unpark after the flight: {after_settle:?}"
    );
    assert!(
        slat_platform_api::legacy::maximize_target_rect(
            display,
            host.spaces.config().space_padding,
            host.spaces.config().container_padding,
        ) == world.borrow().frames[&WindowId(1)],
        "the target ends on the maximize frame"
    );
}

#[test]
fn monocle_entry_parks_a_target_that_memory_believes_is_covered() {
    let (mut host, world, _) = animated_monocle_host();
    host.start();
    let display = host.target_display().unwrap().visible_frame;
    let target = LogicalWindowId(1);
    let proxy_rect = Rect::new(100.0, 100.0, 400.0, 300.0);
    let offscreen_rect = slat_platform_api::legacy::calculate_offscreen_rect(
        proxy_rect.size,
        display,
        host.spaces.config().offscreen_corner,
    );
    // Memory says a cover owns the target, but the real window is still on
    // screen. Entry must not trust memory alone: it must park the real window.
    {
        let memory = host
            .spaces
            .layout_memory_mut_for_space(Some(SpaceId(7)))
            .expect("the current Space has Layout Memory");
        memory.record_resident_proxy(
            target,
            proxy_rect,
            offscreen_rect,
            4.0 / 3.0,
            proxy_rect.size,
        );
    }
    world.borrow_mut().frames.insert(WindowId(1), proxy_rect);
    if let Some(live) = world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == WindowId(1))
    {
        live.frame = Some(proxy_rect);
    }
    world.borrow_mut().events.borrow_mut().clear();

    press_monocle_on(&mut host, &world, WindowId(1));

    let before_settle = world.borrow().events.borrow().clone();
    let park = event_position(&before_settle, "park:1");
    let frame = event_position(&before_settle, "standin-frame:1");
    assert!(
        park < frame,
        "the visible real target parks before the flight: {before_settle:?}"
    );
    assert!(
        !slat_platform_api::legacy::frame_is_visible(
            world.borrow().frames[&WindowId(1)],
            &[display]
        ),
        "the real window really leaves the display: {:?}",
        world.borrow().frames[&WindowId(1)]
    );
    settle_frame_animations(&mut host);
    let after_settle = world.borrow().events.borrow().clone();
    assert!(
        event_position(&after_settle, "standin-frame:1")
            < event_position(&after_settle, "unpark:1"),
        "the parked target lands through Unpark after the flight: {after_settle:?}"
    );
}
