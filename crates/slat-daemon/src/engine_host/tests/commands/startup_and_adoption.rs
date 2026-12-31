//! Startup ordering, insertion and the first adoption of new windows.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

/// The engine has no current Space while a display still shows an Owned Known
/// Space: the active display reports no current Space, only Space 7 is
/// Visible, and the active-Space read fails. The traversal's own adoption
/// leaves Space 7 current (ADR-0032 constraint 1's boundary is not crossed —
/// Space 7 is Visible, so adopting it is fact-backed), but the pass itself
/// must still run its post-pass tail — write settlement submission and the
/// deferral bookkeeping — on the projected state, not skip it.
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
    host.spaces.clear_current_space();
    assert_eq!(host.spaces.current_space(), None);
    // Windows 1 and 2 start at (0,0,100,100) on a 1000x750 display: the spine
    // targets differ, so the pass has real writes to issue.
    world.borrow_mut().frames.insert(WindowId(1), screen);
    world.borrow_mut().frames.insert(WindowId(2), screen);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        host.spaces.current_space(),
        Some(SpaceId(7)),
        "the traversal adopts the only Visible Space from the fact"
    );

    // The pass was not skipped: both windows were written and submitted for
    // write settlement.
    let events = world.borrow().events.borrow().clone();
    assert!(
        events.iter().any(|event| event.starts_with("write:")),
        "the Owned Space's windows are laid out despite no current Space"
    );
    assert!(
        host.write_is_pending(WindowId(1)) && host.write_is_pending(WindowId(2)),
        "the post-pass tail submits the window writes for settlement on the empty-report path"
    );

    // The deferral bookkeeping rides the same tail: an unreadable window of
    // the next pass defers through it, so the scheduler retries.
    world.borrow_mut().events.borrow_mut().clear();
    world.borrow_mut().fail_live_window_for = Some(WindowId(1));
    host.scheduler.take_for_tick();
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert!(
        host.layout_deferred(),
        "the empty-report path still marks a deferred write for retry"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(slat_engine::DirtyReason::LayoutFactsUnreadable)),
        "the deferral dirties the scheduler through the post-pass tail"
    );
}

#[test]
fn scripted_desktop_orders_same_round_discoveries_and_focuses_the_last_new_window() {
    let scenario = scripted_scenario(&[3, 1, 2]);
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(3), WindowId(1), WindowId(2)]
    );
    scripted_focus(&desktop, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
}

#[test]
fn scripted_desktop_appends_new_windows_and_the_system_moves_focus_to_each_one() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    scripted_focus(&desktop, Some(WindowId(1)));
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
    scripted_focus(&desktop, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));

    assert!(matches!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Prev,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(LogicalWindowId(1)),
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
        vec![WindowId(1), WindowId(2), WindowId(3)],
        "a new window appends: the focus event names another Space's window or none"
    );
    scripted_focus(&desktop, Some(WindowId(3)));
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
}

#[test]
fn scripted_insert_moves_content_to_an_exact_slot_without_changing_geometry() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    writer.writes().borrow_mut().clear();
    let profile_before = current_view(&host.spaces).slot_profile().clone();
    let slots_before = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(host.target_display().unwrap().visible_frame);

    assert!(matches!(
        host.execute(EngineCommand::Insert {
            window_id: LogicalWindowId(3),
            slot: 0,
        }),
        EngineCommandResult::Inserted { outcome: Ok(0) }
    ));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(3), WindowId(1), WindowId(2)]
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
            .any(|write| write.window_id == WindowId(3) && write.frame.is_some())
    );

    writer.writes().borrow_mut().clear();
    assert!(matches!(
        host.execute(EngineCommand::Insert {
            window_id: LogicalWindowId(99),
            slot: 0,
        }),
        EngineCommandResult::Inserted {
            outcome: Err(slat_platform_api::legacy::WindowInsertError::UnknownWindow)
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
fn scripted_desktop_focus_falls_back_to_successor_then_predecessor() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.note_focus_event(Some(WindowId(2)));
    scripted_focus(&desktop, Some(WindowId(2)));
    desktop.state().borrow_mut().windows[1].is_hidden = true;
    desktop.state().borrow_mut().windows[1].window.is_on_screen = false;

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    scripted_focus(&desktop, Some(WindowId(3)));
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));

    desktop.state().borrow_mut().windows[1].is_hidden = false;
    desktop.state().borrow_mut().windows[1].window.is_on_screen = true;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3)]
    );
    host.note_focus_event(Some(WindowId(3)));
    scripted_focus(&desktop, Some(WindowId(3)));
    desktop.state().borrow_mut().windows[2].is_hidden = true;
    desktop.state().borrow_mut().windows[2].window.is_on_screen = false;

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    scripted_focus(&desktop, Some(WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
}

#[test]
fn a_user_move_during_a_deferred_startup_adoption_wins() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        let mut minimized = scripted_window(1);
        minimized.is_minimized = true;
        minimized.window.is_on_screen = false;
        state.windows.push(minimized);
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                minimized: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Deferred)
    );

    // The user acts on the window while the rule waits: it lands on a Space
    // neither the rule nor the startup origin names, then becomes writable.
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(9)]);
        state.windows[0].is_minimized = false;
        state.windows[0].window.is_on_screen = true;
    }
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::UserOverridden)
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "the deferred startup adoption never overrides the user"
    );
}

#[test]
fn a_layout_pass_recomputes_the_difference_from_the_new_stack() {
    let (mut host, world, interaction, _diagnostics) = hover_handle_host();
    let handle = last_slot_handle_placement(&interaction).handle_rect;
    // No occluder at first: the difference covers the whole handle.
    world.borrow_mut().hit_test_order = vec![];
    interaction.slot_placements.borrow_mut().clear();
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.on_tick();
    host.present_current_interaction();
    let open = last_slot_handle_placement(&interaction);
    assert_eq!(open.visible_rects, vec![handle]);

    // The stack closes over the handle; a fresh layout pass must shrink the
    // difference without any pointer involvement.
    world.borrow_mut().hit_test_order = vec![hit_test_window(
        WindowId(9),
        WindowLayer::Normal,
        handle,
        false,
    )];
    interaction.slot_placements.borrow_mut().clear();
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.on_tick();
    host.present_current_interaction();
    let closed = last_slot_handle_placement(&interaction);
    assert!(
        closed.visible_rects.is_empty(),
        "the layout pass recomputed the difference against the new stack: {:?}",
        closed.visible_rects
    );
}
