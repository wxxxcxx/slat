use super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn stage_manager_pause_hides_ui_keeps_dirty_facts_and_resumes_with_one_reconcile() {
    let standins = RecordingEngineStandIns::default();
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) =
        host_with_state_components(standins.clone().into(), Box::new(interaction.clone()));
    host.start();
    host.spaces.add_floating_window(LogicalWindowId(3));
    host.spaces.focus_floating_window(LogicalWindowId(3));
    let chain = current_view(&host.spaces).spine_tree().all_window_ids();
    let profile = current_view(&host.spaces).slot_profile().clone();
    let focus = host.focus_owner();
    let floating = host.floating_order();
    let completed_before = host.completed_reconciles;
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().writes = 0;
    world.borrow_mut().reads = 0;
    world.borrow_mut().backdrop.clear();
    interaction.calls.borrow_mut().clear();
    interaction.events.borrow_mut().clear();

    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));

    assert!(host.tiling_enabled());
    assert!(!host.effective_tiling_enabled());
    assert_eq!(host.pause_reason(), Some(PauseReason::StageManager));
    assert!(host.standins.presented_all().next().is_none());
    assert_eq!(world.borrow().backdrop.last(), Some(&None));
    assert!(
        !last_backdrop_has_drag_state(&world),
        "stage-manager pause must clear Slot Drag feedback"
    );
    assert!(
        !interaction.slot_handle_windows.borrow().is_empty(),
        "stage-manager pause keeps the resident Slot Drag Handles"
    );
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == "clear-presentation"),
        "stage-manager pause clears layers and shape without destroying windows"
    );
    assert!(
        !interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == "retain:0"),
        "stage-manager pause is not a retirement"
    );

    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();
    assert_eq!(world.borrow().writes, 0, "pause must not write windows");
    assert_eq!(
        current_view(&host.spaces).spine_tree().all_window_ids(),
        chain
    );
    assert_eq!(current_view(&host.spaces).slot_profile(), &profile);
    assert_eq!(host.focus_owner(), focus);
    assert_eq!(host.floating_order(), floating);
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("pause retains dirty facts")
            .contains(slat_engine::DirtyReason::WindowVanished)
    );
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Paused);
    assert_eq!(host.completed_reconciles, completed_before);

    let displaced = world
        .borrow()
        .frames
        .get(&WindowId(1))
        .copied()
        .expect("startup wrote the first window");
    world.borrow_mut().frames.insert(
        WindowId(1),
        Rect::new(
            displaced.origin.x + 25.0,
            displaced.origin.y,
            displaced.size.width,
            displaced.size.height,
        ),
    );
    host.on_stage_manager_observation(StageManagerObservation::Enabled(false));
    host.on_tick();
    assert!(host.effective_tiling_enabled());
    assert_eq!(host.completed_reconciles, completed_before + 1);
    assert!(world.borrow().reads > 0);
    assert!(world.borrow().writes > 0);
}

#[test]
fn stage_manager_resume_does_not_override_a_user_disabled_tiling_intent() {
    let mut host = host();
    host.start();
    let completed_before = host.completed_reconciles;
    let _ = host.scheduler.take_for_tick();
    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );

    host.on_stage_manager_observation(StageManagerObservation::Enabled(false));
    host.on_tick();

    assert!(!host.tiling_enabled());
    assert!(!host.effective_tiling_enabled());
    assert_eq!(host.completed_reconciles, completed_before);
}

#[test]
fn stage_manager_read_failure_keeps_the_last_stable_pause_state_and_reports_it() {
    let (observation_tx, observation_rx) = mpsc::channel();
    let mut fake = FakeStageManager::default();
    fake.set_on_change(Some(Box::new(move |observation| {
        let _ = observation_tx.send(observation);
    })));
    let (mut host, _world, diagnostics) = host_with_state_components_and_stage_manager(
        TestStandIns::default().into(),
        Box::new(TestInteraction),
        Box::new(fake.clone()),
    );
    fake.set_state(Err("defaults unavailable".into()));
    host.start();
    assert_eq!(host.pause_reason(), None);
    let events = diagnostics.0.borrow();
    assert!(
        events.iter().any(|event| {
            event.message == "stage manager state unreadable"
                && event.fields.get("reason") == Some(&"defaults unavailable".into())
        }),
        "{events:?}"
    );
    drop(events);

    fake.set_state(Ok(true));
    fake.emit_current();
    host.on_stage_manager_observation(observation_rx.recv().unwrap());
    assert_eq!(host.pause_reason(), Some(PauseReason::StageManager));

    fake.set_state(Ok(false));
    fake.emit_current();
    host.on_stage_manager_observation(observation_rx.recv().unwrap());
    assert_eq!(host.pause_reason(), None);
}

#[test]
fn shutdown_while_stage_manager_is_paused_still_restores_once() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), offscreen);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(offscreen);
    }
    let writes_before_shutdown = world.borrow().writes;

    let report = host.shutdown();

    assert!(report.restore_executed);
    assert_eq!(report.unrestored, 0);
    assert!(
        world.borrow().writes > writes_before_shutdown,
        "lifecycle restore is the explicit shutdown exception to paused layout writes"
    );
    assert!(!host.shutdown().restore_executed);
}

#[test]
fn stage_manager_pause_hides_the_cluster() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((LogicalWindowId(1), true))
    );

    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));

    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((LogicalWindowId(1), false))
    );
}
