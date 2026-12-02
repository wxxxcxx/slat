use super::*;

/// With the transition switch closed, the insert command writes instantly —
/// every command entry shares the one off switch (ticket 04's equivalence
/// with ticket 02's closed-switch swap test).
#[test]
fn a_closed_transition_switch_writes_the_command_entries_instantly() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig {
            layout_transition_animation: false,
            ..LayoutConfig::default()
        },
        Box::new(standins.clone()),
    );
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();

    // Insert: instant places, no covers.
    assert!(matches!(
        host.execute(EngineCommand::Insert {
            window_id: WindowId(3),
            slot: 0,
        }),
        EngineCommandResult::Inserted { outcome: Ok(_) }
    ));
    let writes = writer.writes().borrow().clone();
    assert!(
        writes
            .iter()
            .all(|write| write.kind == spool_testkit::ScriptedWriteKind::Place),
        "no park legs on the instant path: {writes:?}"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no covers on the instant path"
    );
    let insert_frames: BTreeMap<_, _> = desktop_state
        .borrow()
        .windows
        .iter()
        .map(|live| (live.id(), live.frame.unwrap()))
        .collect();
    writer.writes().borrow_mut().clear();

    // Ratio: same instant shape.
    assert!(matches!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.2
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied
        }
    ));
    let writes = writer.writes().borrow().clone();
    assert!(
        writes
            .iter()
            .all(|write| write.kind == spool_testkit::ScriptedWriteKind::Place),
        "no park legs on the instant ratio path: {writes:?}"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no covers on the instant ratio path"
    );
    writer.writes().borrow_mut().clear();

    // Profile reset: same instant shape.
    assert!(matches!(
        host.execute(EngineCommand::ResetSlotProfile),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied
        }
    ));
    let writes = writer.writes().borrow().clone();
    assert!(
        writes
            .iter()
            .all(|write| write.kind == spool_testkit::ScriptedWriteKind::Place),
        "no park legs on the instant reset path: {writes:?}"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no covers on the instant reset path"
    );
    let _ = insert_frames;
}

/// A restore write the application refuses leaves the reused proxy cover
/// standing on the preview rect (ADR-0021 / follow-resize ticket 03: the
/// stand-in is the only covering surface until a later pass converges) while
/// the successfully landed sibling's cover is withdrawn, and the refusal is
/// visible in the diagnostics.
#[test]
fn a_refused_restore_keeps_the_preexisting_proxy_cover() {
    let scenario = scripted_scenario(&[1, 2]);
    let state = scenario.desktop.state();
    state.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(1200.0),
            min_height: Some(100.0),
            ..WindowLimits::unconstrained()
        },
    );
    state.borrow_mut().limits.insert(
        WindowId(2),
        WindowLimits {
            min_width: Some(300.0),
            min_height: Some(100.0),
            ..WindowLimits::unconstrained()
        },
    );
    drop(state);
    let writer = scenario.writer.clone();
    let standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_store_and_standins(
        scenario,
        crate::profile_store::SlotProfileStore::default(),
        Box::new(standins.clone()),
    );
    host.start();
    let start = scripted_first_handle_point(&host);

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 580.0, start.y),
    });
    writer.reject_window(WindowId(1));
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 580.0, start.y),
    });

    assert_eq!(
        standins.presented_windows(),
        vec![WindowId(1), WindowId(2)],
        "the refused restore keeps its cover; the sibling landed into the proxy state"
    );
    assert!(
        !standins
            .events
            .borrow()
            .iter()
            .any(|event| event.as_str() == "dismiss:1"),
        "a refused restore never dismisses the pre-existing cover"
    );
    assert!(
        diagnostics
            .events()
            .borrow()
            .iter()
            .any(|event| event.message == "window write refused"),
        "the refusal is visible, never silent"
    );
}

/// The `windowFrameAnimation` key is redefined, not deprecated (ticket 08):
/// Floating Move has no stand-in, so it is the one path that still asks the
/// application to animate.
#[test]
fn a_floating_move_keeps_the_application_animation_switch() {
    let (mut host, world, _, id) = host_with_dialog();
    world.borrow_mut().events.borrow_mut().clear();

    host.window_frame_animation = true;
    assert_eq!(
        host.move_floating(FocusDirection::Right),
        Some(GeometryOutcome::Applied)
    );
    assert!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == &format!("animated-write:{id}", id = id.0)),
        "Floating Move uses the application's animation when the switch is on"
    );

    host.window_frame_animation = false;
    world.borrow_mut().events.borrow_mut().clear();
    assert_eq!(
        host.move_floating(FocusDirection::Left),
        Some(GeometryOutcome::Applied)
    );
    let events = world.borrow().events.borrow().clone();
    assert!(
        events
            .iter()
            .any(|event| event == &format!("write:{}", id.0)),
        "the switch off makes the Floating Move an instant write"
    );
    assert!(
        !events
            .iter()
            .any(|event| event.starts_with("animated-write:")),
        "no animated write with the switch off"
    );
}

/// Same hotkey pressed while its own switch is still in flight: the follow-up
/// dispatch chains with zero steps from the in-flight target — the gesture
/// already heads at the destination, so nothing new is posted and the landing
/// stays exact (the v1 drift cannot recur).
#[test]
fn same_key_mid_flight_chains_zero_steps_from_the_in_flight_target() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Superseded;
    host.start();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Superseded
    );
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Switched;

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched,
        "the follow-up dispatch confirms the in-flight landing"
    );
    assert_eq!(
        world.borrow().space_switch_origins[1],
        Some(SpaceId(8)),
        "the repeat dispatch must chain from the in-flight target"
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
}

#[test]
fn a_space_transition_does_not_make_an_untouched_rule_look_user_overridden() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    let mut fullscreen = scripted_window(2);
    fullscreen.is_full_screen = true;
    desktop.state().borrow_mut().windows.push(fullscreen);
    // A transition reports the leaving Space first, then the visible one.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2), SpaceId(1)]);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        host.rule_ledgers
            .decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Deferred)
    );

    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_full_screen = false;
    host.sync_windows(spool_domain::PassOrigin::Background);

    assert_ne!(
        host.rule_ledgers
            .decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::UserOverridden),
        "the leaving Space in a transition is not a user move"
    );
}
