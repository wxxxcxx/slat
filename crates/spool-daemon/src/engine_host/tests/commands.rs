use super::*;

#[test]
fn scripted_desktop_restores_only_the_profile_and_rebuilds_chain_order_from_the_new_session() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-restart-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let expected_profile = spool_domain::SlotProfile::from_ratios(vec![0.3]).unwrap();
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
            .engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![WindowId(1), WindowId(2)]
    );
    assert_eq!(
        first.engine.current_space_view().unwrap().slot_profile(),
        &expected_profile
    );
    assert_eq!(first.focused_window_id(), Some(WindowId(2)));
    drop(first);

    let mut restarted = host_with_scripted_store(
        scripted_scenario(&[2, 1]),
        crate::profile_store::SlotProfileStore::at(&path),
    );
    restarted.start();
    let view = restarted.engine.current_space_view().unwrap();
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(2), WindowId(1)],
        "window order is rebuilt from the new desktop session"
    );
    assert_eq!(view.slot_profile(), &expected_profile);
    let persisted = std::fs::read_to_string(&path).unwrap();
    assert!(!persisted.contains("window"));
    assert!(!persisted.contains("chain"));
    assert!(!persisted.contains("focus"));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// The engine has no current Space while a display still shows an Owned Known
/// Space: the active display reports no current Space, only Space 7 is
/// Visible, and the active-Space read fails. The traversal's own adoption
/// leaves Space 7 current (ADR-0032 constraint 1's boundary is not crossed —
/// Space 7 is Visible, so adopting it is fact-backed), but the pass itself
/// must still run its post-pass tail — echo arming and the deferral
/// bookkeeping — on the projected state, not skip it.
#[test]
fn a_layout_pass_without_a_current_space_still_runs_its_post_pass_tail() {
    let (mut host, world, _diagnostics) = host_with_state();
    world.borrow_mut().displays =
        displays_where_only_one_space_is_visible_and_the_active_display_reports_none(SpaceId(7));
    world.borrow_mut().fail_active_space = true;
    host.start();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().events.borrow_mut().clear();
    let screen = world.borrow().displays[0].visible_frame;

    // Drop the current Space without touching the Known Spaces: the engine
    // still owns Space 7's Chain, but no Space is current. The sync below
    // re-adopts the Visible Space (a fact-backed switch), so the assertions
    // target the pass mechanics, not the current-Space selection.
    host.engine.clear_current_space();
    assert_eq!(host.engine.current_space(), None);
    // Windows 1 and 2 start at (0,0,100,100) on a 1000x750 display: the spine
    // targets differ, so the pass has real writes to issue.
    world.borrow_mut().frames.insert(WindowId(1), screen);
    world.borrow_mut().frames.insert(WindowId(2), screen);
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert_eq!(
        host.engine.current_space(),
        Some(SpaceId(7)),
        "the traversal adopts the only Visible Space from the fact"
    );

    // The pass was not skipped: both windows were written and echoes armed.
    let events = world.borrow().events.borrow().clone();
    assert!(
        events.iter().any(|event| event.starts_with("write:")),
        "the Owned Space's windows are laid out despite no current Space"
    );
    assert!(
        host.layout_geometry_echoes.contains_key(&WindowId(1))
            && host.layout_geometry_echoes.contains_key(&WindowId(2)),
        "the post-pass tail arms the write echoes on the empty-report path"
    );

    // The deferral bookkeeping rides the same tail: an unreadable window of
    // the next pass defers through it, so the scheduler retries.
    world.borrow_mut().events.borrow_mut().clear();
    world.borrow_mut().fail_live_window_for = Some(WindowId(1));
    host.scheduler.take_for_tick();
    host.sync_windows(spool_domain::PassOrigin::Background);
    assert!(
        host.layout_deferred(),
        "the empty-report path still marks a deferred write for retry"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::LayoutFactsUnreadable)),
        "the deferral dirties the scheduler through the post-pass tail"
    );
}

#[test]
fn scripted_desktop_orders_same_round_discoveries_and_focuses_the_last_new_window() {
    let mut host = host_with_scripted_store(
        scripted_scenario(&[3, 1, 2]),
        crate::profile_store::SlotProfileStore::default(),
    );
    host.start();
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(3), WindowId(1), WindowId(2)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
}

#[test]
fn scripted_desktop_inserts_new_windows_after_focus_and_moves_focus_to_each_new_window() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    assert_eq!(host.focused_window_id(), Some(WindowId(1)));

    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));

    assert!(matches!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Prev,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(WindowId(1)),
            ..
        }
    ));
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(3));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(3), WindowId(2)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
}

#[test]
fn layout_ratio_shortcuts_edit_the_focused_split_and_apply_one_layout() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-ratio-shortcut-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let mut host = host_with_scripted_store(scenario, store.clone());
    host.start();
    assert_eq!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::First,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            command: FocusCommand::First,
            owner: FocusOwner::Tiling(WindowId(1)),
            focused_window: Some(WindowId(1)),
            changed: true,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.2,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );

    let writes_before = writer.writes().borrow().len();
    assert_eq!(
        host.execute(EngineCommand::AdjustLayoutRatio(
            spool_domain::LayoutRatioAction::Cycle
        )),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    assert!(
        writer.writes().borrow().len() > writes_before,
        "a ratio shortcut must write the layout it changed"
    );
    let first = store.load().profiles[&SpaceId(1)].ratio(0);
    assert!(
        (first - spool_domain::DEFAULT_RATIO_PRESETS[1]).abs() < 1e-12,
        "0.2 cycles to 1/3, got {first}"
    );

    assert_eq!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Last,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            command: FocusCommand::Last,
            owner: FocusOwner::Tiling(WindowId(3)),
            focused_window: Some(WindowId(3)),
            changed: true,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::AdjustLayoutRatio(
            spool_domain::LayoutRatioAction::Grow
        )),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let inverted = store.load().profiles[&SpaceId(1)].ratio(1);
    assert!(
        (inverted - (spool_domain::DEFAULT_SLOT_RATIO - 0.05)).abs() < 1e-12,
        "growing the last window's share must store the complement, got {inverted}"
    );

    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_ratio_shortcut_without_a_neighbour_is_a_diagnosed_no_op() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-ratio-noop-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1]);
    let writer = scenario.writer.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_store(scenario, store);
    host.start();

    let writes_before = writer.writes().borrow().len();
    assert_eq!(
        host.execute(EngineCommand::AdjustLayoutRatio(
            spool_domain::LayoutRatioAction::Cycle
        )),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::NoRatioNeighbour,
        }
    );
    assert_eq!(writer.writes().borrow().len(), writes_before);
    assert!(diagnostics.events().borrow().iter().any(|event| {
        event.message == "layout ratio shortcut has no target"
            && event.level == spool_domain::DiagnosticLevel::Notice
            && event.fields.get("reason").map(String::as_str) == Some("noRatioNeighbour")
            && event.fields.get("action").map(String::as_str) == Some("cycle")
    }));

    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn scripted_window_minimum_only_constrains_the_frame_and_never_writes_back_profile() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-minimum-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1, 2, 3]);
    scenario.desktop.state().borrow_mut().limits.insert(
        WindowId(1),
        spool_domain::WindowLimits::from_sizes(Some(spool_domain::Size::new(350.0, 100.0)), None),
    );
    let writer = scenario.writer.clone();
    let mut host = host_with_scripted_store(scenario, store.clone());
    host.start();

    let writes_before = writer.writes().borrow().len();
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.25,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let constrained_frame = writer.writes().borrow()[writes_before..]
        .iter()
        .rev()
        .find(|write| {
            write.window_id == WindowId(1) && write.kind == spool_testkit::ScriptedWriteKind::Place
        })
        .and_then(|write| write.frame)
        .expect("minimum-constrained layout places the real window");
    assert!((constrained_frame.size.width - 350.0).abs() < 1e-9);
    assert_eq!(
        store.load().profiles[&SpaceId(1)].ratios(),
        &[0.25, spool_domain::DEFAULT_SLOT_RATIO]
    );

    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.engine.view(SpaceId(1)).unwrap().spine_tree();
    let handle = spool_domain::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("three windows expose a split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 50.0, start.y),
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 50.0, start.y),
    });

    let edited = store.load().profiles[&SpaceId(1)].ratio(0);
    assert!((edited - (0.25 + 50.0 / visible.size.width)).abs() < 1e-9);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
