use super::*;

#[test]
fn cancelling_an_invisible_space_slot_drag_clears_that_overlay() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let config = current_view(&host.engine).spine_tree().config;
    let chain = spool_domain::WindowChain::from_entries(vec![spool_domain::WindowChainEntry {
        window_id: WindowId(1),
        first_seen_seq: 0,
    }]);
    let tree = spool_domain::spine_tree(&chain, &spool_domain::SlotProfile::default(), config);
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(tree.root().unwrap().clone())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    let handle = slot_drag_handle(&host);
    let center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: center,
    });
    let canceled_space = host.engine.current_space().expect("current space");
    let presentations_before = world.borrow().backdrop.len();

    host.cancel_pointer_interactions_not_visible(&BTreeSet::new());

    let (cleared, presentations) = {
        let world = world.borrow();
        let cleared = world.backdrop[presentations_before..]
            .iter()
            .zip(&world.backdrop_spaces[presentations_before..])
            .any(|(surfaces, space)| surfaces.is_none() && *space == Some(canceled_space));
        (cleared, world.backdrop[presentations_before..].to_vec())
    };
    assert!(
        cleared,
        "canceling the invisible Space must clear its overlay before any repaint: {presentations:?}"
    );
}

#[test]
fn slot_drag_any_tracked_window_loss_cancels_before_release() {
    for (label, change) in [
        ("target vanished", WindowFactChange::Vanished(WindowId(3))),
        ("source minimized", WindowFactChange::Minimized(WindowId(1))),
    ] {
        let interaction = RecordingInteraction::default();
        let (mut host, world, _) = host_with_state_components(
            Box::new(TestStandIns::default()),
            Box::new(interaction.clone()),
        );
        world
            .borrow_mut()
            .windows
            .extend([scripted_window(3), scripted_window(4)]);
        for window_id in [WindowId(3), WindowId(4)] {
            world
                .borrow_mut()
                .spaces
                .insert(window_id, vec![SpaceId(7)]);
        }
        host.start();
        let _ = install_slot_drag_tree(
            &mut host,
            &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
        );
        host.apply_current_layout();
        absorb_settled_layout_echoes(&mut host);
        let _ = host.scheduler.take_for_tick();

        let chain_before = current_view(&host.engine).window_chain().window_ids();
        let writes_before = world.borrow().interactive_writes;
        let handle = slot_drag_handle(&host);
        let handle_center = Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        );
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Local,
            point: handle_center,
        });
        let target_rect = host
            .slot_drag
            .as_ref()
            .unwrap()
            .targets()
            .next()
            .unwrap()
            .slot_rect;
        let target_center = Point::new(
            target_rect.origin.x + target_rect.size.width / 2.0,
            target_rect.origin.y + target_rect.size.height / 2.0,
        );
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point: target_center,
        });

        host.on_window_fact(change);
        assert!(host.slot_drag.is_none(), "{label}");
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Local,
            point: target_center,
        });

        assert_eq!(
            current_view(&host.engine).window_chain().window_ids(),
            chain_before,
            "{label} must not reuse the frozen target"
        );
        assert_eq!(world.borrow().interactive_writes, writes_before);
        let _ = host.scheduler.take_for_tick();
    }
}

#[test]
fn slot_drag_profile_change_cancels_before_the_old_target_can_commit() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world
        .borrow_mut()
        .windows
        .extend([scripted_window(3), scripted_window(4)]);
    for window_id in [WindowId(3), WindowId(4)] {
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(7)]);
    }
    host.start();
    let _ = install_slot_drag_tree(
        &mut host,
        &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let chain_before = current_view(&host.engine).window_chain().window_ids();
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    let target_rect = host
        .slot_drag
        .as_ref()
        .unwrap()
        .targets()
        .next()
        .unwrap()
        .slot_rect;
    let target_center = Point::new(
        target_rect.origin.x + target_rect.size.width / 2.0,
        target_rect.origin.y + target_rect.size.height / 2.0,
    );

    assert!(matches!(
        host.execute(spool_domain::EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.73,
        }),
        spool_domain::EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    ));
    assert!(host.slot_drag.is_none());
    let writes_after_profile_change = world.borrow().interactive_writes;

    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    assert_eq!(
        current_view(&host.engine).window_chain().window_ids(),
        chain_before
    );
    assert_eq!(
        world.borrow().interactive_writes,
        writes_after_profile_change
    );
}

#[test]
fn slot_drag_source_disappearance_cancels_without_commit_or_drag_dirty_mark() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world
        .borrow_mut()
        .windows
        .extend([scripted_window(3), scripted_window(4)]);
    for window_id in [WindowId(3), WindowId(4)] {
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(7)]);
    }
    host.start();
    let _ = install_slot_drag_tree(
        &mut host,
        &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let view = current_view(&host.engine);
    let chain_before = view.window_chain().window_ids();
    let profile_before = view.slot_profile().clone();
    let focus_before = view.focus_owner();
    let frames_before = world.borrow().frames.clone();
    let writes_before = world.borrow().interactive_writes;
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    let target_rect = host
        .slot_drag
        .as_ref()
        .unwrap()
        .targets()
        .next()
        .unwrap()
        .slot_rect;
    let target_center = Point::new(
        target_rect.origin.x + target_rect.size.width / 2.0,
        target_rect.origin.y + target_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    interaction.events.borrow_mut().clear();

    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    assert!(host.slot_drag.is_none());
    assert!(!last_backdrop_has_drag_state(&world));
    assert_eq!(
        interaction.events.borrow().last().map(String::as_str),
        Some("cursor:Arrow")
    );
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("source disappearance itself remains a reconcile reason");
    assert_eq!(
        mark.reasons().collect::<Vec<_>>(),
        vec![spool_domain::DirtyReason::WindowVanished]
    );

    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });

    let view = current_view(&host.engine);
    assert_eq!(view.window_chain().window_ids(), chain_before);
    assert_eq!(view.slot_profile(), &profile_before);
    assert_eq!(view.focus_owner(), focus_before);
    assert_eq!(world.borrow().frames, frames_before);
    assert_eq!(world.borrow().interactive_writes, writes_before);
    assert!(host.scheduler.take_for_tick().is_none());
}

#[test]
fn slot_drag_lifecycle_interruptions_cancel_and_release_the_gate() {
    for interruption in [
        "space",
        "display",
        "applicationHidden",
        "stageManager",
        "candidateAppeared",
    ] {
        let interaction = RecordingInteraction::default();
        let (mut host, world, _) = host_with_state_components(
            Box::new(TestStandIns::default()),
            Box::new(interaction.clone()),
        );
        world
            .borrow_mut()
            .windows
            .extend([scripted_window(3), scripted_window(4)]);
        for window_id in [WindowId(3), WindowId(4)] {
            world
                .borrow_mut()
                .spaces
                .insert(window_id, vec![SpaceId(7)]);
        }
        world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
        host.start();
        let _ = install_slot_drag_tree(
            &mut host,
            &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
        );
        host.apply_current_layout();
        absorb_settled_layout_echoes(&mut host);
        let _ = host.scheduler.take_for_tick();
        let chain_before = current_view(&host.engine).window_chain().window_ids();
        let writes_before = world.borrow().interactive_writes;
        let handle = slot_drag_handle(&host);
        let handle_center = Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        );
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Local,
            point: handle_center,
        });
        let target_rect = host
            .slot_drag
            .as_ref()
            .unwrap()
            .targets()
            .next()
            .unwrap()
            .slot_rect;
        let target_center = Point::new(
            target_rect.origin.x + target_rect.size.width / 2.0,
            target_rect.origin.y + target_rect.size.height / 2.0,
        );
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point: target_center,
        });

        match interruption {
            "space" => {
                world.borrow_mut().space = SpaceId(8);
                world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
                host.on_system_event(SystemEvent::SpaceChanged);
            }
            "display" => host.on_system_event(SystemEvent::DisplaysChanged),
            "applicationHidden" => host.on_system_event(SystemEvent::ApplicationHidden),
            "stageManager" => host
                .on_stage_manager_observation(spool_domain::StageManagerObservation::Enabled(true)),
            "candidateAppeared" => host.on_window_fact(WindowFactChange::Appeared(WindowId(9))),
            _ => unreachable!(),
        }

        assert!(host.slot_drag.is_none(), "{interruption}");
        assert!(
            !handle_destroyed(&interaction.events),
            "{interruption} must not retire resident handle windows"
        );
        assert!(
            !last_backdrop_has_drag_state(&world),
            "{interruption} clears Slot feedback"
        );
        assert!(
            interaction
                .events
                .borrow()
                .iter()
                .any(|event| event == "cursor:Arrow"),
            "{interruption} restores the cursor"
        );
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Local,
            point: target_center,
        });
        assert_eq!(
            current_view(&host.engine).window_chain().window_ids(),
            chain_before,
            "{interruption} cannot reuse the frozen target"
        );
        assert_eq!(world.borrow().interactive_writes, writes_before);
        let _ = host.scheduler.take_for_tick();
        assert_eq!(
            host.request_reconcile(),
            if interruption == "stageManager" {
                ManualReconcileOutcome::Paused
            } else {
                ManualReconcileOutcome::Ran
            }
        );
    }
}
