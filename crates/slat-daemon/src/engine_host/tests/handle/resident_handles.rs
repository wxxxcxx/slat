//! Resident Slot Drag Handle windows across focus, Space and placement changes.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn split_handle_drag_changes_only_the_adjacent_ratio_and_keeps_the_gate_until_mouse_up() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    host.spaces
        .update_layout_config(|config| config.container_padding = 5.0);
    let _ = host.scheduler.take_for_tick();

    let regular_writes_before = world.borrow().writes;
    let interactive_writes_before = world.borrow().interactive_writes;
    let reads_before = world.borrow().reads;
    world.borrow_mut().pointer = Point::new(500.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: pointer,
    });
    assert_eq!(
        world.borrow().reads,
        reads_before,
        "Split Handle MouseDown must not take a Slot Drag window snapshot"
    );
    // Item #196 ticket 04: MouseDown covers and parks both cascade windows
    // offscreen, so the gesture can follow through the stand-ins.
    let writes_after_mouse_down = world.borrow().writes;
    assert_eq!(
        writes_after_mouse_down,
        regular_writes_before + 2,
        "MouseDown writes one Park per covered real window"
    );
    assert_eq!(
        world.borrow().interactive_writes,
        interactive_writes_before,
        "MouseDown takes no interactive write"
    );
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Queued);

    world.borrow_mut().pointer = Point::new(600.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: pointer,
    });
    let ratio = current_view(&host.spaces).slot_profile().ratio(0);
    assert!(
        ratio > 0.5,
        "the slot profile must follow the drag: {ratio}"
    );
    assert!(ratio < 1.0);

    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: pointer,
    });
    assert_eq!(
        world.borrow().writes,
        writes_after_mouse_down + 2,
        "mouse-up returns both parked windows through Unpark"
    );
    let events = world.borrow().events.borrow().clone();
    assert!(
        events.iter().any(|event| event == "unpark:1")
            && events.iter().any(|event| event == "unpark:2"),
        "mouse-up writes only the input Unpark landings: {events:?}"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("the explicit queued manual reconcile survives the gate")
            .contains(slat_engine::DirtyReason::ManualReconcile)
    );

    assert!(
        host.write_is_pending(WindowId(1)) || host.write_is_pending(WindowId(2)),
        "interactive AX writes are submitted to the settlement confirmer"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "interactive AX writes must not enqueue their own settled reconcile"
    );
    host.on_window_fact(slat_platform_api::legacy::WindowFactChange::Moved(
        WindowId(999),
    ));
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("unrelated geometry facts still schedule a reconcile")
            .contains(slat_engine::DirtyReason::WindowMoved)
    );
}

#[test]
fn slot_drag_handle_follows_tiling_focus_and_disappears_for_floating_focus() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        TestStandIns::default().into(),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    system_focused(&world, Some(WindowId(1)));
    host.note_focus_event(Some(WindowId(1)));
    interaction.events.borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(LogicalWindowId(2)),
            ..
        }
    ));
    // The activation makes the system report the new window; the handle
    // follows the event, not a stored owner.
    system_focused(&world, Some(WindowId(2)));
    host.note_focus_event(Some(WindowId(2)));
    host.present_current_interaction();
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event.ends_with(":2:1"))
    );

    interaction.events.borrow_mut().clear();
    let _ = host.execute(EngineCommand::ToggleFloating);
    assert_eq!(
        interaction.events.borrow().last().map(String::as_str),
        Some("slot-handle-hide:7")
    );
}

pub(crate) fn resident_handle_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingInteraction,
) {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        TestStandIns::default().into(),
        Box::new(interaction.clone()),
    );
    world.borrow_mut().windows = vec![live_window(WindowId(1)), live_window(WindowId(2))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(7)]),
    ]);
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    install_drag_tree(&mut host);
    // The system, not the engine, owns focus: model both the live read and the
    // `FocusChanged` event the drag tree's focused window would produce.
    system_focused(&world, Some(WindowId(1)));
    host.note_focus_event(Some(WindowId(1)));
    host.present_current_interaction();
    (host, world, interaction)
}

#[test]
fn a_space_switch_keeps_resident_handles_and_reuses_their_windows() {
    let (mut host, world, interaction) = resident_handle_host();
    let slot_window = interaction
        .slot_handle_window(SpaceId(7))
        .expect("Space 7 presents a resident Slot Drag Handle");
    assert!(
        interaction.has_split_handles_for(SpaceId(7)),
        "the split tree presents resident Split Handles"
    );
    interaction.events.borrow_mut().clear();

    world.borrow_mut().space = SpaceId(8);
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert!(
        !handle_destroyed(&interaction.events),
        "leaving a Space must not destroy its resident handles: {:?}",
        interaction.events.borrow()
    );
    assert_eq!(
        interaction.slot_handle_window(SpaceId(7)),
        Some(slot_window),
        "Space 7 keeps the same Slot Drag Handle window while it is off screen"
    );
    assert!(
        interaction.has_split_handles_for(SpaceId(7)),
        "Space 7 keeps its Split Handle windows while it is off screen"
    );
    assert!(
        interaction
            .retained
            .borrow()
            .iter()
            .all(|set| !set.is_empty()),
        "a Space switch never retires every handle"
    );

    world.borrow_mut().space = SpaceId(7);
    world.borrow_mut().displays[0].current_space = Some(SpaceId(7));
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        interaction.slot_handle_window(SpaceId(7)),
        Some(slot_window),
        "returning to Space 7 reuses the resident window instead of rebuilding it"
    );
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == &format!("slot-handle:7:{slot_window}:1:0")),
        "the returning Space is presented with the original window identity: {:?}",
        interaction.events.borrow()
    );
    assert!(
        !handle_destroyed(&interaction.events),
        "the A→B→A round trip never destroys a resident handle"
    );
}

#[test]
fn a_slot_handle_placement_change_moves_the_same_space_window() {
    let (mut host, world, interaction) = resident_handle_host();
    let slot_window = interaction
        .slot_handle_window(SpaceId(7))
        .expect("Space 7 presents a resident Slot Drag Handle");
    interaction.events.borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(LogicalWindowId(2)),
            ..
        }
    ));
    system_focused(&world, Some(WindowId(2)));
    host.note_focus_event(Some(WindowId(2)));
    host.present_current_interaction();

    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == &format!("slot-handle:7:{slot_window}:2:1")),
        "the handle follows the new focused Slot: {:?}",
        interaction.events.borrow()
    );
    assert_eq!(
        interaction.slot_handle_window(SpaceId(7)),
        Some(slot_window),
        "a placement change moves the existing window instead of replacing it"
    );
    assert!(!handle_destroyed(&interaction.events));
}

#[test]
fn a_vanished_container_destroys_only_its_split_handle() {
    let (mut host, world, interaction) = resident_handle_host();
    let slot_window = interaction
        .slot_handle_window(SpaceId(7))
        .expect("Space 7 presents a resident Slot Drag Handle");
    assert!(interaction.has_split_handles_for(SpaceId(7)));
    interaction.events.borrow_mut().clear();

    world
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(2));
    world.borrow_mut().spaces.remove(&WindowId(2));
    host.on_window_fact(WindowFactChange::Vanished(WindowId(2)));
    host.on_tick();

    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("split-handle-destroy:7:")),
        "the boundary that no longer exists is destroyed: {:?}",
        interaction.events.borrow()
    );
    assert!(!interaction.has_split_handles_for(SpaceId(7)));
    assert_eq!(
        interaction.slot_handle_window(SpaceId(7)),
        Some(slot_window),
        "losing a boundary must not destroy the Space's Slot Drag Handle"
    );
}

#[test]
fn daemon_shutdown_retires_every_resident_handle() {
    let (mut host, _world, interaction) = resident_handle_host();
    assert!(interaction.slot_handle_window(SpaceId(7)).is_some());
    assert!(interaction.has_split_handles_for(SpaceId(7)));
    interaction.events.borrow_mut().clear();

    host.shutdown();

    assert!(
        interaction.slot_handle_windows.borrow().is_empty(),
        "shutdown destroys the resident Slot Drag Handles"
    );
    assert!(
        !interaction.has_split_handles_for(SpaceId(7)),
        "shutdown destroys the resident Split Handles"
    );
    assert_eq!(
        interaction.retained.borrow().last(),
        Some(&BTreeSet::new()),
        "shutdown retires every Space at once"
    );
    assert!(handle_destroyed(&interaction.events));
}

/// The AX window snapshot is invalidated by the very window writes and Space
/// events that precede a press, so a mouse-down can land while the background
/// snapshot is between generations. A pointer gesture is not a reconcile pass:
/// it must wait for one fresh generation instead of dropping an explicit grab
/// on Slat's own Slot Drag Handle.
#[test]
fn a_slot_drag_handle_press_survives_an_invalidated_window_inventory() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        TestStandIns::default().into(),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    {
        let mut world = world.borrow_mut();
        world.fail_windows_until_snapshot_ensured = true;
        world.snapshot_ensures = 0;
        world.snapshot_commits = 0;
    }
    interaction.events.borrow_mut().clear();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });

    assert!(
        host.slot_drag.is_some(),
        "a stale AX inventory must not swallow the Slot Drag Handle press"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        1,
        "the pointer path waits for exactly one fresh snapshot generation"
    );
    assert_eq!(
        world.borrow().snapshot_commits,
        1,
        "the pointer path releases the pinned generation when it is done"
    );
    assert!(
        presented_drag_state(&world),
        "the drag starts with the source Slot presented"
    );
}

/// Occlusion only needs WindowServer bounds. Reading them must not depend on
/// an AX snapshot generation: a full AX capture outlasts any wait a mouse-down
/// can afford, so a press would be dropped even though the bounds inventory is
/// readily available.
#[test]
fn a_slot_drag_handle_press_reads_windowserver_bounds_without_waiting_for_ax() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        TestStandIns::default().into(),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    {
        let mut world = world.borrow_mut();
        world.fail_windows = true;
        world.fail_windows_until_snapshot_ensured = false;
        world.cg_inventory_readable = true;
        world.snapshot_ensures = 0;
        world.snapshot_commits = 0;
    }
    interaction.events.borrow_mut().clear();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });

    assert!(
        host.slot_drag.is_some(),
        "the WindowServer bounds inventory arms the drag while the AX snapshot is stale"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        0,
        "the press must not wait for an AX snapshot generation"
    );
    assert!(
        presented_drag_state(&world),
        "the drag starts with the source Slot presented"
    );
}

/// space-activation/03's stand-in Space guard runs after the Slot Drag and
/// Split Handle hit tests. A press on the handle must therefore own the
/// gesture even when a stand-in that the guard would refuse sits under it.
#[test]
fn a_stand_in_space_refusal_does_not_swallow_a_slot_drag_handle_press() {
    let standins = TestStandIns {
        stand_in: Some((LogicalWindowId(1), Rect::new(0.0, 25.0, 1000.0, 750.0))),
        ..Default::default()
    };
    let (mut host, world, _) = host_with_state_and_stand_ins(standins.into());
    host.start();
    import_world(
        &mut host.spaces,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(2))
            .without_layout_facts(),
    );
    // The stand-in's live membership is another Space, so a click at this point
    // is refused by the pointer Space guard unless a Slat gesture claims it.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    assert!(
        Rect::new(0.0, 25.0, 1000.0, 750.0).contains(handle_center),
        "the stand-in is under the handle, so the press reaches the guard only if no gesture claims it"
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });

    assert!(
        host.slot_drag.is_some(),
        "the Slot Drag Handle owns the press before the stand-in Space guard"
    );
    assert!(
        world.borrow().activated.is_empty(),
        "the refused stand-in is never activated"
    );
}
