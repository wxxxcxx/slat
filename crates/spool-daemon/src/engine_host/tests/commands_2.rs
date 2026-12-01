use super::*;

#[test]
fn scripted_profile_commands_reflow_persist_and_enforce_reset_undo_lifecycle() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-commands-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let mut host = host_with_scripted_store(scenario, store.clone());
    host.start();

    let writes_before_set = writer.writes().borrow().len();
    let first_width_before = writer
        .writes()
        .borrow()
        .iter()
        .rev()
        .find(|write| {
            write.window_id == WindowId(1) && write.kind == spool_testkit::ScriptedWriteKind::Place
        })
        .and_then(|write| write.frame)
        .expect("initial layout places window 1")
        .size
        .width;
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.25,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let writes = writer.writes();
    let writes = writes.borrow();
    assert!(writes.len() > writes_before_set);
    let first_width_after = writes[writes_before_set..]
        .iter()
        .find(|write| {
            write.window_id == WindowId(1) && write.kind == spool_testkit::ScriptedWriteKind::Place
        })
        .and_then(|write| write.frame)
        .expect("profile set rewrites window 1")
        .size
        .width;
    assert!(first_width_after < first_width_before);
    drop(writes);
    assert_eq!(
        store.load().profiles[&SpaceId(1)].ratios(),
        &[0.25, spool_domain::DEFAULT_SLOT_RATIO]
    );

    let writes_before_reset = writer.writes().borrow().len();
    assert_eq!(
        host.execute(EngineCommand::ResetSlotProfile),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    assert!(writer.writes().borrow().len() > writes_before_reset);
    assert_eq!(
        store.load().profiles[&SpaceId(1)].ratios(),
        &[spool_domain::DEFAULT_SLOT_RATIO; 2]
    );
    assert_eq!(
        host.execute(EngineCommand::UndoSlotProfileReset),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    assert_eq!(store.load().profiles[&SpaceId(1)].ratios()[0], 0.25);
    assert_eq!(
        host.execute(EngineCommand::UndoSlotProfileReset),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::NoResetSnapshot,
        }
    );

    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.4,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let persisted = store.load().profiles[&SpaceId(1)].clone();
    let writes_before_invalid = writer.writes().borrow().len();
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 1.0,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::InvalidRatio,
        }
    );
    assert_eq!(store.load().profiles[&SpaceId(1)], persisted);
    assert_eq!(writer.writes().borrow().len(), writes_before_invalid);

    drop(host);
    let mut restarted = host_with_scripted_store(
        scripted_scenario(&[1, 2, 3]),
        crate::profile_store::SlotProfileStore::at(&path),
    );
    restarted.start();
    assert_eq!(
        restarted
            .engine
            .current_space_view()
            .unwrap()
            .slot_profile(),
        &persisted
    );
    assert_eq!(
        restarted.execute(EngineCommand::UndoSlotProfileReset),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::NoResetSnapshot,
        },
        "the in-memory undo snapshot must not survive daemon restart"
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn scripted_desktop_keeps_slot_profiles_isolated_per_known_space() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-spaces-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let one = spool_domain::SlotProfile::from_ratios(vec![0.2]).unwrap();
    let two = spool_domain::SlotProfile::from_ratios(vec![0.7]).unwrap();
    crate::profile_store::SlotProfileStore::at(&path)
        .save(&std::collections::BTreeMap::from([
            (SpaceId(1), one.clone()),
            (SpaceId(2), two.clone()),
        ]))
        .unwrap();

    let scenario = scripted_scenario(&[1, 2]);
    let state = scenario.desktop.state();
    state.borrow_mut().window_spaces = std::collections::BTreeMap::from([
        (WindowId(1), vec![SpaceId(1)]),
        (WindowId(2), vec![SpaceId(2)]),
    ]);
    state.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(1),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(1)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(2),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(2)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::at(&path));
    host.start();
    assert_eq!(host.engine.slot_profile_for_space(SpaceId(1)), Some(&one));
    assert_eq!(host.engine.slot_profile_for_space(SpaceId(2)), Some(&two));
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(1)),
        vec![WindowId(1)]
    );
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(2)),
        vec![WindowId(2)]
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn layer_toggle_moves_focus_immediately_and_the_next_hotkey_uses_the_new_domain() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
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
        current_view(&host.engine).focus_owner(),
        FocusOwner::Floating(WindowId(2))
    );
    let floating_chain = payload_window_ids(&host, "1");
    writer.writes().borrow_mut().clear();
    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Left),
        super::super::DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied)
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
        floating_frame.origin.x - spool_domain::LayoutConfig::default().floating_move_step
    );

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Tiled)
        }
    ));
    assert_eq!(
        current_view(&host.engine).focus_owner(),
        FocusOwner::Tiling(WindowId(2))
    );
    let profile = current_view(&host.engine).slot_profile().clone();
    writer.writes().borrow_mut().clear();
    assert!(matches!(
        host.execute_directional_hotkey(FocusDirection::Left),
        super::super::DirectionalHotkeyOutcome::Swapped(ContainerSwapOutcome::Swapped { .. })
    ));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(2), WindowId(1)]
    );
    assert_eq!(current_view(&host.engine).slot_profile(), &profile);
}

#[test]
fn scripted_directional_focus_and_swap_stay_inside_the_window_chain() {
    let scenario = scripted_scenario(&[1, 2, 3, 99, 100]);
    {
        let desktop = scenario.desktop.state();
        let mut state = desktop.borrow_mut();
        state.windows[3].subrole = Some(["AX", "Dialog"].concat());
        state.windows[4].window.layer = WindowLayer::Dock;
    }
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    writer.writes().borrow_mut().clear();
    assert_eq!(host.tiled_window_count(), 3);

    assert!(host.engine.focus_floating_window(WindowId(99)));
    writer.writes().borrow_mut().clear();
    assert!(matches!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            focused_window: Some(WindowId(99)),
            ..
        }
    ));
    assert_eq!(host.focused_window_id(), Some(WindowId(99)));
    assert!(
        writer.writes().borrow().is_empty(),
        "a directional no-op must not activate or raise an already-current floating window"
    );

    host.engine.set_focused_window(Some(WindowId(1)));
    assert!(matches!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));

    host.engine.set_focused_window(Some(WindowId(1)));
    let profile_before = current_view(&host.engine).slot_profile().clone();
    let slots_before = current_view(&host.engine)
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
    assert_eq!(current_view(&host.engine).slot_profile(), &profile_before);
    assert_eq!(
        current_view(&host.engine)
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

    host.engine.set_focused_window(Some(WindowId(1)));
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
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    writer.writes().borrow_mut().clear();
    let profile = current_view(&host.engine).slot_profile().clone();

    host.engine.set_focused_window(Some(WindowId(1)));
    assert!(matches!(
        host.execute_directional_hotkey(FocusDirection::Right),
        super::super::DirectionalHotkeyOutcome::Swapped(ContainerSwapOutcome::Swapped { .. })
    ));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(2), WindowId(1), WindowId(3)]
    );
    assert_eq!(current_view(&host.engine).slot_profile(), &profile);

    host.engine.set_focused_window(Some(WindowId(3)));
    writer.writes().borrow_mut().clear();
    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Right),
        super::super::DirectionalHotkeyOutcome::Swapped(ContainerSwapOutcome::Rejected(
            spool_domain::ContainerSwapRejection::NoNeighbour
        ))
    );
    assert!(writer.writes().borrow().is_empty());

    host.engine.set_focused_window(None);
    writer.writes().borrow_mut().clear();
    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Right),
        super::super::DirectionalHotkeyOutcome::NoFocus
    );
    assert!(writer.writes().borrow().is_empty());

    host.engine.add_floating_window(WindowId(99));
    assert!(host.engine.focus_floating_window(WindowId(99)));
    let chain = payload_window_ids(&host, "1");
    writer.writes().borrow_mut().clear();
    assert_eq!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Rejected(
                spool_domain::ContainerSwapRejection::UnsupportedContainer
            )
        }
    );
    assert_eq!(payload_window_ids(&host, "1"), chain);
    assert!(writer.writes().borrow().is_empty());
}

#[test]
fn directional_hotkey_surfaces_pause_without_panicking_or_writing() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    assert!(host.engine.set_stage_manager_enabled(true));
    writer.writes().borrow_mut().clear();

    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Right),
        super::super::DirectionalHotkeyOutcome::Paused(PauseReason::StageManager)
    );
    assert!(writer.writes().borrow().is_empty());
}
