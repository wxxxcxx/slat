use super::*;

#[test]
fn corrupt_profile_store_uses_defaults_reports_diagnostics_and_still_starts() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-corrupt-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, br#"{"spaces":{"1":[2.0]}}"#).unwrap();
    let scenario = scripted_scenario(&[1, 2]);
    let diagnostics = scenario.diagnostics.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::at(&path));
    host.start();
    assert_eq!(host.tiled_window_count(), 2);
    assert_eq!(
        host.engine
            .current_space_view()
            .unwrap()
            .slot_profile()
            .ratio(0),
        spool_domain::DEFAULT_SLOT_RATIO
    );
    assert!(diagnostics.events().borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "slot profile store invalid; using defaults"
    }));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn scripted_desktop_uses_first_seen_order_not_snapshot_order_when_windows_return_together() {
    let scenario = scripted_scenario(&[1, 2]);
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(2));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(payload_window_ids(&host, "1"), vec![WindowId(1)]);

    desktop.state().borrow_mut().windows =
        vec![scripted_window(3), scripted_window(1), scripted_window(2)];
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3)],
        "window 2's earlier firstSeenSeq outranks window 3 despite snapshot order [3, 2]"
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
}

/// Adoption is decided by live Space membership: a window that belongs to the
/// inactive display's Visible Space joins that chain, and the engine's own
/// Space chain is untouched (§2.1, §2.3).
#[test]
fn a_new_window_joins_the_visible_space_its_live_membership_names() {
    let current = WindowId(41);
    let new_window = WindowId(42);
    let (mut host, world, _) = host_with_state();
    let displays = two_display_visible_spaces();
    world.borrow_mut().windows = vec![
        window_on_display(&displays[0], current),
        window_on_display(&displays[1], new_window),
    ];
    let first = world.borrow().windows[0].clone();
    let second = world.borrow().windows[1].clone();
    record_frames(&world, &first);
    record_frames(&world, &second);
    world.borrow_mut().spaces =
        HashMap::from([(current, vec![SpaceId(1)]), (new_window, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    // Model the real platform: a display enumerates by CG bounds, not by Space
    // ownership, so both displays report both windows.
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(
        host.engine.window_space(new_window),
        Some(SpaceId(2)),
        "the new window joins the Visible Space its live membership names"
    );
    assert_eq!(
        host.engine.window_space(current),
        Some(SpaceId(1)),
        "the pre-existing window keeps its own chain"
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(1))
            .map(|tree| tree.all_window_ids()),
        Some(vec![current]),
        "the engine's Space chain is unchanged by the new window"
    );
    let restored = world.borrow().frames[&new_window];
    let right = world.borrow().displays[1].visible_frame;
    assert!(
        frame_contains_point(
            right,
            Point::new(restored.origin.x + 1.0, restored.origin.y + 1.0)
        ),
        "the new window is laid out on the display that owns its Space: {restored:?}"
    );
}

/// A window whose bounds straddle both displays is reported by both platform
/// enumerations. Live membership names one Space, so it must appear in exactly
/// one chain.
#[test]
fn a_cross_display_window_joins_only_one_visible_space_chain() {
    let straddling = WindowId(43);
    let (mut host, world, _) = host_with_state();
    let displays = two_display_visible_spaces();
    let mut live = live_window(straddling);
    // 800..1400: overlaps the left frame and the right frame.
    live.window.cg_bounds = Some(Rect::new(800.0, 100.0, 600.0, 400.0));
    live.frame = live.window.cg_bounds;
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(straddling, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(host.engine.window_space(straddling), Some(SpaceId(2)));
    assert!(
        !host.engine.contains_window_in_space(SpaceId(1), straddling),
        "both displays report the window, but only its live Space may hold it"
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(1))
            .map(|tree| tree.all_window_ids())
            .unwrap_or_default(),
        Vec::<WindowId>::new()
    );
}

/// An unreadable membership read is not evidence that the window has no Space
/// (ADR-0032). Geometry decides, and the diagnostic says it was a fallback.
#[test]
fn an_unreadable_membership_falls_back_to_geometry_and_says_so() {
    let fallback = WindowId(45);
    let (mut host, world, diagnostics) = host_with_state();
    let displays = two_display_visible_spaces();
    let live = window_on_display(&displays[1], fallback);
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(fallback, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world.borrow_mut().fail_spaces_for = Some(fallback);
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(
        host.engine.window_space(fallback),
        Some(SpaceId(2)),
        "the window joins the Visible Space of the display whose bounds hold it"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "window Space membership unreadable"
                && event.fields.get("window") == Some(&fallback.0.to_string())
                && event.fields.get("fallback") == Some(&"display geometry".into())
        }),
        "the fallback is labelled, not passed off as a membership fact: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn startup_builds_the_window_chain_in_snapshot_order_and_focuses_the_last_discovery() {
    let mut host = host();
    host.start();
    assert_eq!(host.tiled_window_count(), 2);
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
}

/// A background application opening a window must not become the Focus Owner
/// just because it was inserted last. The same pass reads the system focus
/// after the layout, so the window the user is actually using keeps focus.
#[test]
fn membership_change_keeps_the_system_focus_owner_over_the_new_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    assert_eq!(host.engine.focus_owner(), FocusOwner::Tiling(WindowId(1)));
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
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(1)),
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
        // focus fact already names the first of the two new windows.
        world.focused_window = Some(WindowId(3));
    }

    host.sync_visible_spaces(true);

    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(3)),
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
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
    let restored_activations = writer.writes().borrow()[writes_before_restore..]
        .iter()
        .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Activate)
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
        current_view(&host.engine)
            .spine_tree()
            .all_window_ids()
            .contains(&WindowId(1)),
        "a read failure is not evidence that the window left"
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.fields.get("window") == Some(&"1".into())
    }));
}

#[test]
fn a_cross_space_move_keeps_membership_and_layout_facts_straight_on_both_sides() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    let moved = WindowId(1);

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(7)),
        vec![WindowId(2)]
    );
    assert_eq!(host.engine.window_ids_for_space(SpaceId(8)), vec![moved]);
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(moved)
            .is_none(),
        "a window that left a Known Space keeps no layout fact there"
    );
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(8))
            .unwrap()
            .interaction_rect(moved)
            .is_none(),
        "the target forgets the rect the window had before it arrived"
    );

    world.borrow_mut().space = SpaceId(8);
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(8)),
        vec![moved],
        "the target's membership survives its first layout pass"
    );
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(8))
            .unwrap()
            .interaction_rect(moved)
            .is_some(),
        "the target's layout pass records the moved window"
    );
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(moved)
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
    let standin_window = standin_window_number(WindowId(1));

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
            .all(|event| event.level == spool_domain::DiagnosticLevel::Notice),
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
