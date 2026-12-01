use super::*;

#[test]
fn scripted_insert_moves_content_to_an_exact_slot_without_changing_geometry() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    writer.writes().borrow_mut().clear();
    let profile_before = current_view(&host.engine).slot_profile().clone();
    let slots_before = current_view(&host.engine)
        .spine_tree()
        .compute_layout(host.target_display().unwrap().visible_frame);

    assert!(matches!(
        host.execute(EngineCommand::Insert {
            window_id: WindowId(3),
            slot: 0,
        }),
        EngineCommandResult::Inserted { outcome: Ok(0) }
    ));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(3), WindowId(1), WindowId(2)]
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
            .any(|write| write.window_id == WindowId(3) && write.frame.is_some())
    );

    writer.writes().borrow_mut().clear();
    assert!(matches!(
        host.execute(EngineCommand::Insert {
            window_id: WindowId(99),
            slot: 0,
        }),
        EngineCommandResult::Inserted {
            outcome: Err(spool_domain::WindowInsertError::UnknownWindow)
        }
    ));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(3), WindowId(1), WindowId(2)]
    );
    assert!(writer.writes().borrow().is_empty());
}

#[test]
fn toggle_and_window_chain_share_the_engine_command_entry() {
    let mut host = host();
    host.start();

    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    assert!(!host.effective_tiling_enabled());
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: true
        }
    );
    assert!(host.effective_tiling_enabled());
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
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert!(
        writer.writes().borrow()[writes_before_restore..]
            .iter()
            .any(|write| {
                write.window_id == WindowId(2)
                    && write.kind == spool_testkit::ScriptedWriteKind::Activate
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
            !host.engine.managed_window_ids().contains(&WindowId(2)),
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
    host.engine.ensure_space(SpaceId(2));
    assert!(host.engine.insert_into_initialized_space(
        SpaceId(2),
        WindowId(2),
        Rect::new(0.0, 25.0, 1440.0, 850.0),
    ));
    desktop.state().borrow_mut().windows[1].is_hidden = true;
    desktop.state().borrow_mut().windows[1].window.is_on_screen = false;
    let writes_before = writer.writes().borrow().len();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        !host
            .engine
            .window_ids_for_space(SpaceId(2))
            .contains(&WindowId(2)),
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
    let profile = spool_domain::SlotProfile::from_ratios(vec![0.3, 0.4]).unwrap();
    host.engine.set_slot_profile(SpaceId(1), profile.clone());
    host.engine.set_focused_window(Some(WindowId(2)));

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
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
    assert_eq!(
        host.engine.current_space_view().unwrap().slot_profile(),
        &profile,
        "the profile belongs to slots, not to the windows that occupy them"
    );
    let successor_frame = writer.writes().borrow()[writes_before..]
        .iter()
        .rev()
        .find(|write| {
            write.window_id == WindowId(3) && write.kind == spool_testkit::ScriptedWriteKind::Place
        })
        .and_then(|write| write.frame);
    let successor_frame = successor_frame.expect("the successor receives a new frame");
    assert!((successor_frame.origin.x - 438.0).abs() < 1e-9);
    assert!((successor_frame.origin.y - 31.0).abs() < 1e-9);
    assert!((successor_frame.size.width - 996.0).abs() < 1e-9);
    assert!((successor_frame.size.height - 838.0).abs() < 1e-9);
}

#[test]
fn scripted_desktop_focus_falls_back_to_successor_then_predecessor() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.engine.set_focused_window(Some(WindowId(2)));
    desktop.state().borrow_mut().windows[1].is_hidden = true;
    desktop.state().borrow_mut().windows[1].window.is_on_screen = false;

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));

    desktop.state().borrow_mut().windows[1].is_hidden = false;
    desktop.state().borrow_mut().windows[1].window.is_on_screen = true;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3)]
    );
    host.engine.set_focused_window(Some(WindowId(3)));
    desktop.state().borrow_mut().windows[2].is_hidden = true;
    desktop.state().borrow_mut().windows[2].window.is_on_screen = false;

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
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
        host.engine.window_ids_for_space(SpaceId(1)),
        vec![WindowId(1), WindowId(3)]
    );
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(2)),
        vec![WindowId(2)]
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

    assert_eq!(host.engine.current_space(), Some(SpaceId(1)));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert!(
        !host
            .engine
            .window_ids_for_space(SpaceId(2))
            .contains(&WindowId(2))
    );
    assert!(
        writer.writes().borrow()[writes_before_return..]
            .iter()
            .any(|write| {
                write.window_id == WindowId(2)
                    && write.kind == spool_testkit::ScriptedWriteKind::Activate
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
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
    assert!(
        writer.writes().borrow()[writes_before_restore..]
            .iter()
            .any(|write| {
                write.window_id == WindowId(3)
                    && write.kind == spool_testkit::ScriptedWriteKind::Activate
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
    host.engine.ensure_space(SpaceId(2));
    assert!(host.engine.insert_into_initialized_space(
        SpaceId(2),
        WindowId(2),
        Rect::new(0.0, 25.0, 1440.0, 850.0),
    ));
    assert!(host.engine.insert_into_initialized_space(
        SpaceId(2),
        WindowId(3),
        Rect::new(0.0, 25.0, 1440.0, 850.0),
    ));

    {
        let desktop_state = desktop.state();
        let mut desktop = desktop_state.borrow_mut();
        desktop.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        desktop.window_spaces.insert(WindowId(3), vec![SpaceId(1)]);
    }
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(1)),
        vec![WindowId(1), WindowId(2), WindowId(3)]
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
