//! Who owns focus when membership changes underneath the engine.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

/// A background application opening a window must not become the Focus Owner
/// just because it was inserted last. The same pass reads the system focus
/// after the layout, so the window the user is actually using keeps focus.
#[test]
fn membership_change_keeps_the_system_focus_owner_over_the_new_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    assert_eq!(host.focus_owner(), FocusOwner::Tiling(LogicalWindowId(1)));
    // Drain whatever the startup reconcile left behind so the assertion below
    // can only see a mark this pass produced.
    let _ = host.scheduler.take_for_tick();

    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);

    host.sync_visible_spaces(true);

    assert_eq!(
        host.focus_owner(),
        FocusOwner::Tiling(LogicalWindowId(1)),
        "a newly appeared window must not steal focus from the system focus fact"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the adopted focus must be persistent state, not a correction left for another pass"
    );
}

/// The mirror case: when the system already focuses one of the new windows,
/// the pass must adopt that fact instead of the last-inserted derivation.
#[test]
fn membership_change_adopts_system_focus_that_already_moved_to_a_new_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    let _ = host.scheduler.take_for_tick();

    {
        let mut world = world.borrow_mut();
        world.windows.push(live_window(WindowId(3)));
        world.windows.push(live_window(WindowId(4)));
        world.spaces.insert(WindowId(3), vec![SpaceId(7)]);
        world.spaces.insert(WindowId(4), vec![SpaceId(7)]);
        // Insertion order would focus the last discovery (4); the system
        // focus event already names the first of the two new windows, and that
        // event is the only focus the engine has.
        world.focused_window = Some(WindowId(3));
        world.focused_now = Some(WindowId(3));
    }
    host.note_focus_event(Some(WindowId(3)));

    host.sync_visible_spaces(true);

    assert_eq!(
        host.focus_owner(),
        FocusOwner::Tiling(LogicalWindowId(3)),
        "the system focus fact wins over the last-inserted derivation"
    );
}

#[test]
fn scripted_desktop_restores_multiple_windows_in_stable_first_seen_order() {
    let scenario = scripted_scenario(&[1, 2, 3, 4]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();

    for index in [2, 1] {
        desktop.state().borrow_mut().windows[index].is_hidden = true;
        desktop.state().borrow_mut().windows[index]
            .window
            .is_on_screen = false;
    }
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(4)]
    );

    for index in [1, 2] {
        desktop.state().borrow_mut().windows[index].is_hidden = false;
        desktop.state().borrow_mut().windows[index]
            .window
            .is_on_screen = true;
    }
    let writes_before_restore = writer.writes().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3), WindowId(4)]
    );
    scripted_focus(&desktop, Some(WindowId(3)));
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
    let restored_activations = writer.writes().borrow()[writes_before_restore..]
        .iter()
        .filter(|write| write.kind == slat_testkit::ScriptedWriteKind::Activate)
        .map(|write| write.window_id)
        .collect::<Vec<_>>();
    assert_eq!(restored_activations, vec![WindowId(2), WindowId(3)]);
}

#[test]
fn unreadable_space_membership_is_diagnosed_not_treated_as_empty() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().fail_spaces_for = Some(WindowId(1));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        current_view(&host.spaces)
            .spine_tree()
            .all_window_ids()
            .contains(&LogicalWindowId(1)),
        "a read failure is not evidence that the window left"
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == slat_platform_api::legacy::DiagnosticLevel::Error
            && event.fields.get("window") == Some(&"1".into())
    }));
}

#[test]
fn a_cross_space_move_keeps_membership_and_layout_facts_straight_on_both_sides() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    let moved = WindowId(1);

    let outcome = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        false,
    );

    assert_eq!(
        outcome,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.spaces.window_ids_for_space(SpaceId(7)),
        vec![LogicalWindowId(2)]
    );
    assert_eq!(
        host.spaces.window_ids_for_space(SpaceId(8)),
        vec![legacy_surface_to_logical(moved)]
    );
    assert!(
        host.spaces
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(legacy_surface_to_logical(moved))
            .is_none(),
        "a window that left a Known Space keeps no layout fact there"
    );
    assert!(
        host.spaces
            .layout_memory_for_space(SpaceId(8))
            .unwrap()
            .interaction_rect(legacy_surface_to_logical(moved))
            .is_none(),
        "the target forgets the rect the window had before it arrived"
    );

    world.borrow_mut().space = SpaceId(8);
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    assert_eq!(
        host.spaces.window_ids_for_space(SpaceId(8)),
        vec![legacy_surface_to_logical(moved)],
        "the target's membership survives its first layout pass"
    );
    assert!(
        host.spaces
            .layout_memory_for_space(SpaceId(8))
            .unwrap()
            .interaction_rect(legacy_surface_to_logical(moved))
            .is_some(),
        "the target's layout pass records the moved window"
    );
    assert!(
        host.spaces
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(legacy_surface_to_logical(moved))
            .is_none(),
        "the source stays clean after the target lays the window out"
    );
}

#[test]
fn an_unreadable_or_empty_space_membership_never_destroys_the_standin() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());
    host.start();
    let standin_window = standin_window_number(LogicalWindowId(1));

    world.borrow_mut().fail_spaces_for = Some(standin_window);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "a transient Space read failure must not tear the stand-in down"
    );
    assert_eq!(standins.presentations.borrow().len(), 1);

    world.borrow_mut().fail_spaces_for = None;
    world.borrow_mut().spaces.insert(standin_window, Vec::new());
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
    assert_eq!(standins.presentations.borrow().len(), 1);

    let readable = standin_space_events(&diagnostics);
    let unreadable = readable
        .iter()
        .filter(|event| {
            event
                .message
                .starts_with("stand-in Space membership unreadable")
        })
        .collect::<Vec<_>>();
    assert_eq!(unreadable.len(), 2, "{readable:?}");
    assert!(
        unreadable
            .iter()
            .all(|event| event.level == slat_platform_api::legacy::DiagnosticLevel::Notice),
        "a newly presented stand-in whose Space is not listed yet is expected, not an Error"
    );
    assert!(
        unreadable
            .iter()
            .all(|event| event.message.contains("fail-closed")),
        "the wording names the fail-closed transient"
    );
    assert_eq!(
        unreadable[0]
            .fields
            .get("consecutiveFailures")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        unreadable[1]
            .fields
            .get("consecutiveFailures")
            .map(String::as_str),
        Some("2")
    );
    assert!(unreadable[0].fields.contains_key("reason"));
    assert!(unreadable[1].fields.contains_key("reason"));
}
