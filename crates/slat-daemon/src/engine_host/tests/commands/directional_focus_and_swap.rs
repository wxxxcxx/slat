//! Directional focus, hotkey swap and max-layer toggles.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn layer_toggle_moves_focus_immediately_and_the_next_hotkey_uses_the_new_domain() {
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    scripted_focus(&desktop, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    let floating_frame = host
        .desktop
        .live_window(WindowId(2))
        .unwrap()
        .unwrap()
        .frame
        .unwrap();

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    ));
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(2)),
        "the command activated the window, so the system focus names it"
    );
    let floating_chain = payload_window_ids(&host, "1");
    writer.writes().borrow_mut().clear();
    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Left),
        DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied)
    );
    assert_eq!(payload_window_ids(&host, "1"), floating_chain);
    assert_eq!(
        writer
            .writes()
            .borrow()
            .iter()
            .filter(|write| write.window_id == WindowId(2) && write.frame.is_some())
            .count(),
        1,
        "the first chord after alt+f must move the new floating focus once"
    );
    let moved_frame = host
        .desktop
        .live_window(WindowId(2))
        .unwrap()
        .unwrap()
        .frame
        .unwrap();
    assert_eq!(
        moved_frame.origin.x,
        floating_frame.origin.x
            - slat_platform_api::legacy::LayoutConfig::default().floating_move_step
    );

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Tiled)
        }
    ));
    // The toggle activated the window it moved, so the system focus names it.
    scripted_focus(&desktop, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    let profile = current_view(&host.spaces).slot_profile().clone();
    writer.writes().borrow_mut().clear();
    assert!(matches!(
        host.execute_directional_hotkey(FocusDirection::Left),
        DirectionalHotkeyOutcome::Swapped(ContainerSwapOutcome::Swapped { .. })
    ));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(2), WindowId(1)]
    );
    assert_eq!(current_view(&host.spaces).slot_profile(), &profile);
}

#[test]
fn scripted_directional_focus_and_swap_stay_inside_the_window_chain() {
    let scenario = scripted_scenario(&[1, 2, 3, 99, 100]);
    let _desktop = scenario.desktop.clone();
    {
        let desktop = scenario.desktop.state();
        let mut state = desktop.borrow_mut();
        state.windows[3].subrole = Some(["AX", "Dialog"].concat());
        state.windows[4].window.layer = WindowLayer::Dock;
    }
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    writer.writes().borrow_mut().clear();
    assert_eq!(host.tiled_window_count(), 3);

    assert!(host.spaces.focus_floating_window(LogicalWindowId(99)));
    scripted_focus(&desktop, Some(WindowId(99)));
    writer.writes().borrow_mut().clear();
    // 99 is a Dialog, so it lives on the Floating Layer: a directional focus
    // command from the floating domain stays there instead of entering the
    // chain, and it writes nothing.
    assert!(matches!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            owner: FocusOwner::Floating(owner),
            changed: false,
            ..
        } if owner == LogicalWindowId(99)
    ));
    assert_eq!(host.focused_window_id(), Some(WindowId(99)));
    assert!(
        writer.writes().borrow().is_empty(),
        "a directional no-op must not activate or raise an already-current floating window"
    );

    host.note_focus_event(Some(WindowId(1)));

    scripted_focus(&desktop, Some(WindowId(1)));
    assert!(matches!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            focused_window: Some(LogicalWindowId(2)),
            ..
        }
    ));
    scripted_focus(&desktop, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));

    host.note_focus_event(Some(WindowId(1)));

    scripted_focus(&desktop, Some(WindowId(1)));
    let profile_before = current_view(&host.spaces).slot_profile().clone();
    let slots_before = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(host.target_display().unwrap().visible_frame);
    let outcome = host.execute(EngineCommand::Swap(FocusDirection::Right));
    assert!(matches!(
        outcome,
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(2), WindowId(1), WindowId(3)]
    );
    assert_eq!(current_view(&host.spaces).slot_profile(), &profile_before);
    assert_eq!(
        current_view(&host.spaces)
            .spine_tree()
            .compute_layout(host.target_display().unwrap().visible_frame),
        slots_before
    );
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .any(|write| write.window_id == WindowId(1) && write.frame.is_some())
    );
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .any(|write| write.window_id == WindowId(2) && write.frame.is_some())
    );

    host.note_focus_event(Some(WindowId(1)));

    scripted_focus(&desktop, Some(WindowId(1)));
    writer.writes().borrow_mut().clear();
    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::NoNeighbour)
        }
    ));
    assert!(
        writer.writes().borrow().is_empty(),
        "a no-neighbour swap must not write windows"
    );
}

#[test]
fn directional_hotkey_swaps_in_tiling_domain_and_has_no_write_without_focus() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    writer.writes().borrow_mut().clear();
    let profile = current_view(&host.spaces).slot_profile().clone();

    host.note_focus_event(Some(WindowId(1)));

    scripted_focus(&desktop, Some(WindowId(1)));
    assert!(matches!(
        host.execute_directional_hotkey(FocusDirection::Right),
        DirectionalHotkeyOutcome::Swapped(ContainerSwapOutcome::Swapped { .. })
    ));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(2), WindowId(1), WindowId(3)]
    );
    assert_eq!(current_view(&host.spaces).slot_profile(), &profile);

    host.note_focus_event(Some(WindowId(3)));

    scripted_focus(&desktop, Some(WindowId(3)));
    writer.writes().borrow_mut().clear();
    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Right),
        DirectionalHotkeyOutcome::Swapped(ContainerSwapOutcome::Rejected(
            slat_platform_api::legacy::ContainerSwapRejection::NoNeighbour
        ))
    );
    assert!(writer.writes().borrow().is_empty());

    host.note_focus_event(None);

    scripted_focus(&desktop, None);
    writer.writes().borrow_mut().clear();
    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Right),
        DirectionalHotkeyOutcome::NoFocus
    );
    assert!(writer.writes().borrow().is_empty());

    host.spaces.add_floating_window(LogicalWindowId(99));
    assert!(host.spaces.focus_floating_window(LogicalWindowId(99)));
    scripted_focus(&desktop, Some(WindowId(99)));
    host.note_focus_event(Some(WindowId(99)));
    let chain = payload_window_ids(&host, "1");
    writer.writes().borrow_mut().clear();
    assert_eq!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Rejected(
                slat_platform_api::legacy::ContainerSwapRejection::UnsupportedContainer
            )
        }
    );
    assert_eq!(payload_window_ids(&host, "1"), chain);
    assert!(writer.writes().borrow().is_empty());
}

#[test]
fn directional_hotkey_surfaces_pause_without_panicking_or_writing() {
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    assert!(host.facts.set_stage_manager_enabled(true));
    writer.writes().borrow_mut().clear();

    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Right),
        DirectionalHotkeyOutcome::Paused(PauseReason::StageManager)
    );
    assert!(writer.writes().borrow().is_empty());
}

// ---------------------------------------------------------------------------
// Activation Space invariant: command path (ticket space-activation/02)
// ---------------------------------------------------------------------------

#[test]
fn directional_focus_never_switches_to_the_target_space() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    // The engine still holds Window 2 in Space 7's chain; the live desktop is
    // the authority, and it reports Window 2 on Space 8.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(2), vec![SpaceId(8)]);
    world.borrow_mut().activated.clear();
    world.borrow_mut().activation_order.clear();
    let diagnostics_before = diagnostics.0.borrow().len();

    let _ = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    let activated = world.borrow().activated.clone();
    let switch_requests = world.borrow().space_switch_requests.clone();
    let order = world.borrow().activation_order.clone();
    assert!(
        activated.is_empty(),
        "directional navigation must not activate a window outside the Visible Space: {activated:?}"
    );
    assert!(
        switch_requests.is_empty(),
        "directional navigation never switches Spaces: {switch_requests:?}"
    );
    assert!(
        order.is_empty(),
        "neither a Space switch nor an activation happened: {order:?}"
    );
    assert_eq!(
        diagnostics.0.borrow()[diagnostics_before..]
            .iter()
            .filter(|event| event.message == "activation refused across a Space boundary")
            .count(),
        1,
        "the refusal is diagnosed once"
    );
}
