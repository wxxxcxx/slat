//! Profile reflow and persistence, Slot restore and non-writable window states.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn scripted_desktop_restores_only_the_profile_and_rebuilds_chain_order_from_the_new_session() {
    let path = std::env::temp_dir().join(format!(
        "slat-engine-profile-restart-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let expected_profile = slat_platform_api::legacy::SlotProfile::from_ratios(vec![0.3]).unwrap();
    store
        .save(&std::collections::BTreeMap::from([(
            SpaceId(1),
            expected_profile.clone(),
        )]))
        .unwrap();

    let mut first = host_with_scripted_store(
        scripted_scenario(&[1, 2]),
        crate::profile_store::SlotProfileStore::at(&path),
    );
    first.start();
    assert_eq!(
        first
            .spaces
            .current_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2)]
    );
    assert_eq!(
        first.spaces.current_view().unwrap().slot_profile(),
        &expected_profile
    );
    // Startup inserts both windows; the system's focus event names the last.
    assert_eq!(first.focus_event_for_test(), None);
    assert_eq!(first.focused_window_id(), Some(WindowId(1)));
    drop(first);

    let mut restarted = host_with_scripted_store(
        scripted_scenario(&[2, 1]),
        crate::profile_store::SlotProfileStore::at(&path),
    );
    restarted.start();
    let view = restarted.spaces.current_view().unwrap();
    assert_eq!(
        view.window_chain().window_ids(),
        vec![LogicalWindowId(2), LogicalWindowId(1)],
        "window order is rebuilt from the new desktop session"
    );
    assert_eq!(view.slot_profile(), &expected_profile);
    let persisted = std::fs::read_to_string(&path).unwrap();
    assert!(!persisted.contains("window"));
    assert!(!persisted.contains("chain"));
    assert!(!persisted.contains("focus"));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn scripted_profile_commands_reflow_persist_and_enforce_reset_undo_lifecycle() {
    let path = std::env::temp_dir().join(format!(
        "slat-engine-profile-commands-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1, 2, 3]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host = host_with_scripted_store(scenario, store.clone());
    host.start();

    let writes_before_set = writer.writes().borrow().len();
    let first_width_before = writer
        .writes()
        .borrow()
        .iter()
        .rev()
        .find(|write| write.window_id == WindowId(1) && write.kind.is_place())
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
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied,
        }
    );
    let writes = writer.writes();
    let writes = writes.borrow();
    assert!(writes.len() > writes_before_set);
    let first_width_after = writes[writes_before_set..]
        .iter()
        .find(|write| write.window_id == WindowId(1) && write.kind.is_place())
        .and_then(|write| write.frame)
        .expect("profile set rewrites window 1")
        .size
        .width;
    assert!(first_width_after < first_width_before);
    drop(writes);
    assert_eq!(
        store.load().profiles[&SpaceId(1)].ratios(),
        &[0.25, slat_platform_api::legacy::DEFAULT_SLOT_RATIO]
    );

    let writes_before_reset = writer.writes().borrow().len();
    assert_eq!(
        host.execute(EngineCommand::ResetSlotProfile),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied,
        }
    );
    assert!(writer.writes().borrow().len() > writes_before_reset);
    assert_eq!(
        store.load().profiles[&SpaceId(1)].ratios(),
        &[slat_platform_api::legacy::DEFAULT_SLOT_RATIO; 2]
    );
    assert_eq!(
        host.execute(EngineCommand::UndoSlotProfileReset),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied,
        }
    );
    assert_eq!(store.load().profiles[&SpaceId(1)].ratios()[0], 0.25);
    assert_eq!(
        host.execute(EngineCommand::UndoSlotProfileReset),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::NoResetSnapshot,
        }
    );

    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.4,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::Applied,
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
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::InvalidRatio,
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
        restarted.spaces.current_view().unwrap().slot_profile(),
        &persisted
    );
    assert_eq!(
        restarted.execute(EngineCommand::UndoSlotProfileReset),
        EngineCommandResult::SlotProfileEdited {
            outcome: slat_platform_api::legacy::SlotProfileEditOutcome::NoResetSnapshot,
        },
        "the in-memory undo snapshot must not survive daemon restart"
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn scripted_desktop_keeps_slot_profiles_isolated_per_known_space() {
    let path = std::env::temp_dir().join(format!(
        "slat-engine-profile-spaces-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let one = slat_platform_api::legacy::SlotProfile::from_ratios(vec![0.2]).unwrap();
    let two = slat_platform_api::legacy::SlotProfile::from_ratios(vec![0.7]).unwrap();
    crate::profile_store::SlotProfileStore::at(&path)
        .save(&std::collections::BTreeMap::from([
            (SpaceId(1), one.clone()),
            (SpaceId(2), two.clone()),
        ]))
        .unwrap();

    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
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
    assert_eq!(host.spaces.slot_profile_for_space(SpaceId(1)), Some(&one));
    assert_eq!(host.spaces.slot_profile_for_space(SpaceId(2)), Some(&two));
    assert_eq!(
        host.spaces.window_ids_for_space(SpaceId(1)),
        vec![LogicalWindowId(1)]
    );
    assert_eq!(
        host.spaces.window_ids_for_space(SpaceId(2)),
        vec![LogicalWindowId(2)]
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn scripted_desktop_restores_hidden_window_to_its_original_slot_and_activates_it() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();

    desktop.state().borrow_mut().windows[1].is_hidden = true;
    desktop.state().borrow_mut().windows[1].window.is_on_screen = false;
    let writes_before_hide = writer.writes().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(3)]
    );
    assert!(
        writer.writes().borrow()[writes_before_hide..]
            .iter()
            .all(|write| write.window_id != WindowId(2)),
        "a hidden window must not receive a layout write"
    );

    desktop.state().borrow_mut().windows[1].is_hidden = false;
    desktop.state().borrow_mut().windows[1].window.is_on_screen = true;
    let writes_before_restore = writer.writes().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3)]
    );
    scripted_focus(&desktop, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert!(
        writer.writes().borrow()[writes_before_restore..]
            .iter()
            .any(|write| {
                write.window_id == WindowId(2)
                    && write.kind == slat_testkit::ScriptedWriteKind::Activate
            }),
        "the restored window must receive focus"
    );
}

#[test]
fn scripted_desktop_non_writable_window_states_leave_the_chain_without_layout_writes() {
    for state in [
        "hidden",
        "offscreen",
        "minimized",
        "fullscreen",
        "other-space",
    ] {
        let scenario = scripted_scenario(&[1, 2, 3]);
        let desktop = scenario.desktop.clone();
        let writer = scenario.writer.clone();
        let mut host =
            host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
        host.start();

        {
            let desktop_state = desktop.state();
            let mut desktop = desktop_state.borrow_mut();
            match state {
                "hidden" => desktop.windows[1].is_hidden = true,
                "offscreen" => desktop.windows[1].window.is_on_screen = false,
                "minimized" => desktop.windows[1].is_minimized = true,
                "fullscreen" => desktop.windows[1].is_full_screen = true,
                "other-space" => {
                    desktop.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
                }
                _ => unreachable!(),
            }
        }
        let writes_before = writer.writes().borrow().len();
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

        assert_eq!(
            payload_window_ids(&host, "1"),
            vec![WindowId(1), WindowId(3)],
            "{state} window must leave the Window Chain"
        );
        assert!(
            !host
                .spaces
                .managed_window_ids()
                .contains(&LogicalWindowId(2)),
            "{state} window must leave managed targets"
        );
        assert!(
            writer.writes().borrow()[writes_before..]
                .iter()
                .all(|write| write.window_id != WindowId(2)),
            "{state} window must not receive a layout write"
        );
    }
}

#[test]
fn scripted_desktop_hidden_window_leaves_a_background_known_space() {
    let scenario = scripted_scenario(&[1, 2]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    {
        let desktop_state = desktop.state();
        let mut desktop = desktop_state.borrow_mut();
        desktop.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
    }
    host.spaces.ensure_space(SpaceId(2));
    assert!(host.spaces.insert_into_space(
        SpaceId(2),
        LogicalWindowId(2),
        Rect::new(0.0, 25.0, 1440.0, 850.0),
        FocusOwner::None,
    ));
    desktop.state().borrow_mut().windows[1].is_hidden = true;
    desktop.state().borrow_mut().windows[1].window.is_on_screen = false;
    let writes_before = writer.writes().borrow().len();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        !host
            .spaces
            .window_ids_for_space(SpaceId(2))
            .contains(&LogicalWindowId(2)),
        "a hidden window must leave every Known Space it belonged to"
    );
    assert!(
        writer.writes().borrow()[writes_before..]
            .iter()
            .all(|write| write.window_id != WindowId(2))
    );
}

#[test]
fn scripted_desktop_closing_middle_window_reshapes_successor_with_the_slot_profile() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    let profile = slat_platform_api::legacy::SlotProfile::from_ratios(vec![0.3, 0.4]).unwrap();
    host.spaces.set_slot_profile(SpaceId(1), profile.clone());
    host.note_focus_event(Some(WindowId(2)));
    scripted_focus(&desktop, Some(WindowId(2)));

    desktop
        .state()
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(2));
    let writes_before = writer.writes().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(3)]
    );
    scripted_focus(&desktop, Some(WindowId(3)));
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
    assert_eq!(
        host.spaces.current_view().unwrap().slot_profile(),
        &profile,
        "the profile belongs to slots, not to the windows that occupy them"
    );
    let successor_frame = writer.writes().borrow()[writes_before..]
        .iter()
        .rev()
        .find(|write| write.window_id == WindowId(3) && write.kind.is_place())
        .and_then(|write| write.frame);
    let successor_frame = successor_frame.expect("the successor receives a new frame");
    assert!((successor_frame.origin.x - 438.0).abs() < 1e-9);
    assert!((successor_frame.origin.y - 31.0).abs() < 1e-9);
    assert!((successor_frame.size.width - 996.0).abs() < 1e-9);
    assert!((successor_frame.size.height - 838.0).abs() < 1e-9);
}

#[test]
fn scripted_desktop_restores_a_window_to_its_original_slot_across_known_spaces() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();

    {
        let desktop_state = desktop.state();
        let mut desktop = desktop_state.borrow_mut();
        desktop.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        desktop.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
        desktop.window_spaces.insert(WindowId(3), vec![SpaceId(1)]);
        desktop.current_space = SpaceId(2);
        desktop.displays[0].current_space = Some(SpaceId(2));
    }
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        host.spaces.window_ids_for_space(SpaceId(1)),
        vec![LogicalWindowId(1), LogicalWindowId(3)]
    );
    assert_eq!(
        host.spaces.window_ids_for_space(SpaceId(2)),
        vec![LogicalWindowId(2)]
    );

    {
        let desktop_state = desktop.state();
        let mut desktop = desktop_state.borrow_mut();
        desktop.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        desktop.current_space = SpaceId(1);
        desktop.displays[0].current_space = Some(SpaceId(1));
    }
    let writes_before_return = writer.writes().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(host.spaces.current_space(), Some(SpaceId(1)));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3)]
    );
    scripted_focus(&desktop, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert!(
        !host
            .spaces
            .window_ids_for_space(SpaceId(2))
            .contains(&LogicalWindowId(2))
    );
    assert!(
        writer.writes().borrow()[writes_before_return..]
            .iter()
            .any(|write| {
                write.window_id == WindowId(2)
                    && write.kind == slat_testkit::ScriptedWriteKind::Activate
            })
    );
}

#[test]
fn scripted_desktop_appends_restored_window_when_its_old_slot_is_out_of_bounds() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();

    for index in [2, 1, 0] {
        desktop.state().borrow_mut().windows[index].is_hidden = true;
        desktop.state().borrow_mut().windows[index]
            .window
            .is_on_screen = false;
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    }
    assert!(payload_window_ids(&host, "1").is_empty());

    desktop.state().borrow_mut().windows[2].is_hidden = false;
    desktop.state().borrow_mut().windows[2].window.is_on_screen = true;
    let writes_before_restore = writer.writes().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(payload_window_ids(&host, "1"), vec![WindowId(3)]);
    scripted_focus(&desktop, Some(WindowId(3)));
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
    assert!(
        writer.writes().borrow()[writes_before_restore..]
            .iter()
            .any(|write| {
                write.window_id == WindowId(3)
                    && write.kind == slat_testkit::ScriptedWriteKind::Activate
            })
    );
}

#[test]
fn scripted_desktop_preserves_multiple_background_slots_during_cross_space_restore() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    {
        let desktop_state = desktop.state();
        let mut desktop = desktop_state.borrow_mut();
        desktop.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        desktop.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
        desktop.window_spaces.insert(WindowId(3), vec![SpaceId(2)]);
    }
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.spaces.ensure_space(SpaceId(2));
    assert!(host.spaces.insert_into_space(
        SpaceId(2),
        LogicalWindowId(2),
        Rect::new(0.0, 25.0, 1440.0, 850.0),
        FocusOwner::None,
    ));
    assert!(host.spaces.insert_into_space(
        SpaceId(2),
        LogicalWindowId(3),
        Rect::new(0.0, 25.0, 1440.0, 850.0),
        FocusOwner::None,
    ));

    {
        let desktop_state = desktop.state();
        let mut desktop = desktop_state.borrow_mut();
        desktop.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        desktop.window_spaces.insert(WindowId(3), vec![SpaceId(1)]);
    }
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        host.spaces.window_ids_for_space(SpaceId(1)),
        vec![LogicalWindowId(1), LogicalWindowId(2), LogicalWindowId(3)]
    );

    {
        let desktop_state = desktop.state();
        let mut desktop = desktop_state.borrow_mut();
        desktop.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
        desktop.window_spaces.insert(WindowId(3), vec![SpaceId(2)]);
        desktop.current_space = SpaceId(2);
        desktop.displays[0].current_space = Some(SpaceId(2));
    }
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        payload_window_ids(&host, "2"),
        vec![WindowId(2), WindowId(3)],
        "windows moved from the same background chain must retain their original slots"
    );
}
