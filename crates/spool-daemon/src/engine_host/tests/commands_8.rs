use super::*;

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
    host.sync_windows(spool_domain::PassOrigin::Background);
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
    host.sync_windows(spool_domain::PassOrigin::Background);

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
