use super::*;

#[test]
fn replugging_a_display_only_rereads_facts_and_restores_nothing() {
    let (mut host, world, _) = host_with_a_window_parked_on_the_secondary_display();
    world.borrow_mut().displays.remove(1);
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    let repaired = world.borrow().frames[&WindowId(2)];

    // The display comes back showing a Space of its own. No Space switch, no
    // focus restore, no frame write and no Space migration: Spool keeps no
    // display→Space or focus memory to restore from (Spec §5.3 / Q10 default A).
    //
    // The display deliberately comes back on Space 21 rather than Space 9: had
    // it shown Space 9, the ordinary layout pass for that Visible Space would
    // park the oversized window again — that is layout convergence, not this
    // rescue, and it would hide what the replug itself does.
    let switches = world.borrow().space_switch_requests.len();
    let activations = world.borrow().activated.len();
    let writes = world.borrow().writes;
    world.borrow_mut().displays = hotplug_pair();
    world.borrow_mut().displays[1].spaces = Some(vec![SpaceInfo {
        id: SpaceId(21),
        kind: SpaceType::UserDesktop,
    }]);
    world.borrow_mut().displays[1].current_space = Some(SpaceId(21));
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert_eq!(
        world.borrow().space_switch_requests.len(),
        switches,
        "a replug does not switch any Space"
    );
    assert_eq!(
        world.borrow().activated.len(),
        activations,
        "a replug does not restore focus"
    );
    assert_eq!(
        world.borrow().writes,
        writes,
        "a replug writes no frame: the parked window stays where the unplug left it"
    );
    assert_eq!(
        world.borrow().frames[&WindowId(2)],
        repaired,
        "the parked frame is not moved back to the display that returned"
    );
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(9)),
        "a replug does not migrate a window between Known Spaces"
    );
}

#[test]
fn a_vanished_space_keeps_its_known_state_and_index_switches_diagnose_the_focus_display() {
    let (mut host, world, diagnostics) = host_with_a_window_parked_on_the_secondary_display();
    let tree_before = host.engine.tree_for_space(SpaceId(9));
    assert!(tree_before.is_some());
    world.borrow_mut().displays.remove(1);
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert_eq!(
        host.engine.tree_for_space(SpaceId(9)),
        tree_before,
        "a Space no display shows keeps its Known Space state for the session (Spec §5.4)"
    );
    let reported = diagnostics.0.borrow().len();
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Index(4)),
        SpaceSwitchCommandOutcome::Failed
    );
    let events = diagnostics.0.borrow();
    let failure = events
        .iter()
        .skip(reported)
        .find(|event| event.message == "Space index out of range")
        .expect("alt+N past the live list is diagnosed, not clamped");
    assert_eq!(
        failure.fields.get("display"),
        Some(&"main".to_string()),
        "the out-of-range index names the focus display it was resolved against"
    );
    assert_eq!(
        failure.fields.get("availableSpaces"),
        Some(&"2".to_string()),
        "the count comes from the live Space list, not the retained Known Spaces"
    );
    assert!(
        world.borrow().space_switch_requests.is_empty(),
        "an out-of-range index switches nothing"
    );
}

#[test]
fn display_change_exit_retries_after_the_display_inventory_becomes_readable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(2)));

    world.borrow_mut().fail_displays = true;
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert!(
        host.engine.maximize_for_space(SpaceId(7)).is_some(),
        "an unreadable display inventory leaves Maximize state intact for retry"
    );

    world.borrow_mut().fail_displays = false;
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert!(
        host.engine.maximize_for_space(SpaceId(7)).is_none(),
        "the pending topology exit runs once the display inventory is readable"
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "the retried topology exit restores the parked neighbour: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
}

#[test]
fn system_focus_can_adopt_a_window_on_another_visible_display() {
    let left = WindowId(51);
    let right = WindowId(52);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(left), live_window(right)];
    world.borrow_mut().spaces =
        HashMap::from([(left, vec![SpaceId(1)]), (right, vec![SpaceId(2)])]);
    let left_display = DisplayInfo {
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
    };
    let right_display = DisplayInfo {
        id: DisplayId("right".into()),
        frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
        visible_frame: Rect::new(1000.0, 0.0, 1200.0, 875.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(2)),
        name: "Right".into(),
        is_active: false,
    };
    world.borrow_mut().displays = vec![left_display.clone(), right_display.clone()];
    host.start();
    world.borrow_mut().focused_window = Some(right);

    host.on_tick();

    assert_eq!(host.engine.current_space(), Some(SpaceId(2)));
    assert_eq!(host.focused_window_id(), Some(right));
}

/// First adoption does not correct the user's placement: a new window that
/// already sits where its owner display's layout puts it is not written, and
/// the layout is computed from that display's `visibleFrame` (§2.3).
#[test]
fn first_adoption_writes_no_geometry_and_uses_the_owner_display_frame() {
    let new_window = WindowId(46);
    let (mut host, world, _) = host_with_state();
    let displays = two_display_visible_spaces();
    // The owner display's layout target for a single window: its visible frame
    // inset by the Space padding (6).
    let right = displays[1].visible_frame;
    let target = Rect::new(
        right.origin.x + 6.0,
        right.origin.y + 6.0,
        right.size.width - 12.0,
        right.size.height - 12.0,
    );
    let mut live = live_window(new_window);
    live.window.cg_bounds = Some(right);
    live.frame = Some(target);
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(new_window, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(host.engine.window_space(new_window), Some(SpaceId(2)));
    assert_eq!(
        world.borrow().frames[&new_window],
        target,
        "the frame stays on the owning display instead of being pulled left"
    );
    assert_eq!(
        world.borrow().writes,
        0,
        "a window already at its owner display's layout target is not rewritten"
    );
}

#[test]
fn two_screens_publish_owner_frame_geometry_and_one_switch_leaves_the_other_alone() {
    let placements = Rc::new(RefCell::new(Vec::new()));
    let retained = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        placements: placements.clone(),
        retained: retained.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![
        live_window(WindowId(41)),
        live_window(WindowId(43)),
        live_window(WindowId(42)),
        live_window(WindowId(44)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(43), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(2)]),
        (WindowId(44), vec![SpaceId(2)]),
    ]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    placements.borrow_mut().clear();

    host.sync_visible_spaces(false);

    let left = latest_placements(&placements, SpaceId(1));
    let right = latest_placements(&placements, SpaceId(2));
    let left_frame = world.borrow().displays[0].visible_frame;
    let right_frame = world.borrow().displays[1].visible_frame;
    assert_eq!(left.len(), 1, "left screen publishes its own split handle");
    assert_eq!(
        right.len(),
        1,
        "right screen publishes its own split handle"
    );
    assert!(
        frame_contains_point(left_frame, handle_center(&left[0])),
        "left handle geometry follows the left owner display: {left:?}"
    );
    assert!(
        frame_contains_point(right_frame, handle_center(&right[0])),
        "right handle geometry follows the right owner display: {right:?}"
    );
    assert_ne!(
        left[0].handle_rect, right[0].handle_rect,
        "the two screens must not share one geometry"
    );
    placements.borrow_mut().clear();

    world.borrow_mut().displays[1].current_space = Some(SpaceId(3));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(42), vec![SpaceId(3)]);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(44), vec![SpaceId(3)]);
    host.sync_visible_spaces(false);

    assert_eq!(
        latest_placements(&placements, SpaceId(1)),
        left,
        "switching the other screen's Space must not hide or move the left handles"
    );
    assert!(
        latest_placements(&placements, SpaceId(2)).is_empty(),
        "the departed Space must receive an empty set"
    );
    assert_eq!(
        retained.borrow().last(),
        Some(&BTreeSet::from([SpaceId(1), SpaceId(2), SpaceId(3)])),
        "the departed Space stays Known, so its resident handles survive the switch"
    );
}

#[test]
fn an_unchanged_two_display_sync_does_not_rewrite_the_same_windows() {
    let first = WindowId(41);
    let second = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(first), live_window(second)];
    world.borrow_mut().spaces =
        HashMap::from([(first, vec![SpaceId(1)]), (second, vec![SpaceId(2)])]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    let writes_after_start = world.borrow().writes;
    assert!(writes_after_start > 0);
    let _ = host.scheduler.take_for_tick();

    host.on_window_fact(WindowFactChange::Moved(first));
    host.on_tick();

    assert_eq!(
        world.borrow().writes,
        writes_after_start,
        "switching visible Spaces for reconciliation must not discard layout memory"
    );
}

#[test]
fn a_managed_window_visible_on_a_secondary_display_is_left_alone() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("main".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Main".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("second".into()),
            frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
            menu_bar_height: 0.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Second".into(),
            is_active: false,
        },
    ];
    host.start();
    let secondary = Rect::new(1200.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(2), secondary);
        let window = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(2))
            .unwrap();
        window.frame = Some(secondary);
        window.window.cg_bounds = Some(secondary);
    }
    let writes = world.borrow().writes;
    let errors = diagnostics.0.borrow().len();
    assert_eq!(host.graceful_restore(), 0);
    assert_eq!(world.borrow().writes, writes);
    assert_eq!(world.borrow().frames[&WindowId(2)], secondary);
    assert_eq!(diagnostics.0.borrow().len(), errors);
}

#[test]
fn focus_display_missing_exact_id_fails_without_side_effects() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let current_space = host.engine.current_space();
    let activated = world.borrow().activated.clone();
    let pointer = world.borrow().pointer;
    let writes = world.borrow().writes;

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Id(DisplayId("missing".into()))),
        DisplayFocusOutcome::Failed
    );
    assert_eq!(host.engine.current_space(), current_space);
    assert_eq!(world.borrow().activated, activated);
    assert_eq!(world.borrow().pointer, pointer);
    assert_eq!(world.borrow().writes, writes);
}

#[test]
fn focus_display_activates_a_window_on_the_directional_neighbour() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(WindowId(1)), live_window(WindowId(2))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
    ]);
    let left_display = DisplayInfo {
        id: DisplayId("left".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(7)),
        name: "Left".into(),
        is_active: true,
    };
    let right_display = DisplayInfo {
        id: DisplayId("right".into()),
        frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
        visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(8),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(8)),
        name: "Right".into(),
        is_active: false,
    };
    world.borrow_mut().displays = vec![left_display.clone(), right_display.clone()];
    host.start();

    let outcome = host.focus_display_target(spool_domain::DisplayTarget::Direction(
        FocusDirection::Right,
    ));

    assert_eq!(outcome, spool_domain::DisplayFocusOutcome::Focused);
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated.last(), Some(&WindowId(2)));

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Id(DisplayId("left".into()))),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Id(DisplayId("right".into()))),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
}
