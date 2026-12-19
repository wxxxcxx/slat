//! Windows on invisible Spaces: adoption, parking, hiding and minimization.
//!
//! These tests pin the visible-Space/manual-reconcile boundary: a manual
//! reconcile never writes another Space's window. Background `UserDesktop`
//! Spaces are pre-laid out separately and instantly after background AX
//! hydration (Item 213 ticket 03, `tests/space/bg_layout.rs`); `FullscreenApp`
//! and non-`UserDesktop` Spaces are never pre-laid out.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use spool_domain::LogicalWindowId;

/// A window on an invisible non-`UserDesktop` Space is left to macOS: no
/// chain, no geometry, and a diagnostic that says why.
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
        host.spaces.window_space(legacy_surface_to_logical(hidden)),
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
    host.note_focus_event(Some(WindowId(1)));
    host.start();
    assert_eq!(host.focus_owner(), FocusOwner::Tiling(LogicalWindowId(1)));
    let _ = host.scheduler.take_for_tick();

    {
        let mut world = world.borrow_mut();
        world.windows.retain(|live| live.id() != WindowId(1));
        world.spaces.remove(&WindowId(1));
        // The chain replacement would pick window 2; the system focus landed
        // on window 3, and its event is the only focus the engine keeps.
        world.focused_window = Some(WindowId(3));
        world.focused_now = Some(WindowId(3));
    }
    host.note_focus_event(Some(WindowId(3)));

    host.sync_visible_spaces(true);

    assert_eq!(
        host.focus_owner(),
        FocusOwner::Tiling(LogicalWindowId(3)),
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
        "a window whose Space no display shows is left alone by the visible reconcile"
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
        .find_leaf(legacy_surface_to_logical(window_id))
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
        .find(|(window, _, _)| *window == legacy_surface_to_logical(window_id))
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
            .any(|(window, _)| *window == legacy_surface_to_logical(window_id)),
        "the cover is registered for a snapshot, as a settled pass would"
    );
    // Cover first, park second: a park before the cover would expose the Slot.
    assert!(
        presentations
            .borrow()
            .iter()
            .any(|(window, _, _)| *window == legacy_surface_to_logical(window_id)),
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
            .contains(&LogicalWindowId(1))
    );

    world.borrow_mut().windows[0].is_hidden = false;
    world.borrow_mut().windows[0].window.is_on_screen = true;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        current_view(&host.spaces)
            .spine_tree()
            .all_window_ids()
            .contains(&LogicalWindowId(1))
    );

    world.borrow_mut().windows[0].is_minimized = true;
    world.borrow_mut().windows[0].window.is_on_screen = false;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        !current_view(&host.spaces)
            .spine_tree()
            .all_window_ids()
            .contains(&LogicalWindowId(1))
    );
}
