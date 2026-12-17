//! Two-display sync: replugging, owner frames, rebuilds and rule display fallback.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use spool_domain::LogicalWindowId;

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
        host.spaces.window_space(LogicalWindowId(2)),
        Some(SpaceId(9)),
        "a replug does not migrate a window between Known Spaces"
    );
}

#[test]
fn a_vanished_space_keeps_its_known_state_and_index_switches_diagnose_the_focus_display() {
    let (mut host, world, diagnostics) = host_with_a_window_parked_on_the_secondary_display();
    let tree_before = host.spaces.tree_for_space(SpaceId(9));
    assert!(tree_before.is_some());
    world.borrow_mut().displays.remove(1);
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert_eq!(
        host.spaces.tree_for_space(SpaceId(9)),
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
    host.echo_ledger.clear();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(LogicalWindowId(2)));

    world.borrow_mut().fail_displays = true;
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert!(
        host.spaces.maximize_for_space(SpaceId(7)).is_some(),
        "an unreadable display inventory leaves Maximize state intact for retry"
    );

    world.borrow_mut().fail_displays = false;
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert!(
        host.maximize_exits.pending_spaces.is_empty(),
        "the pending topology exit runs once the display inventory is readable"
    );
    // Monocle keeps the Space's mode, so its own evaluation maximizes the
    // tiled focus again at the geometry the readable inventory reports.
    assert!(host.spaces.is_monocle_in_space(SpaceId(7)));
    assert_eq!(
        host.spaces
            .maximize_for_space(SpaceId(7))
            .map(|state| state.target),
        Some(legacy_surface_to_logical(WindowId(1)))
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        !spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "the re-evaluated Monocle parks the neighbour again: {:?}",
        world.borrow().frames[&WindowId(2)]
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
fn a_rebuild_after_a_display_change_registers_the_target_of_its_own_layout_projection() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
    let stale_target = *standins
        .targets
        .borrow()
        .get(&LogicalWindowId(1))
        .expect("the initial layout registered a snapshot target");
    let stale_rect = expected_standin_rect(&standins);

    // The stand-in follows the new front Space while the window's own Space
    // goes to the background, so the rebuild waits for Space 7 to return.
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(LogicalWindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "retire:1"],
        "the rebuild is pending while the target Space is hidden"
    );
    let registered_before_display_change = standins.registered.borrow().len();

    // The display shrinks while the rebuild is pending, and the stand-in's own
    // Space read is missing on the tick the rebuild runs: no live fact either
    // verifies or dismisses the stand-in, so the pending entry survives the
    // layout pass that lays the proxy out at its new size.
    let mut resized = single_display_with_spaces(7, 8);
    resized.frame = Rect::new(0.0, 0.0, 500.0, 800.0);
    resized.visible_frame = Rect::new(0.0, 25.0, 500.0, 750.0);
    resized.current_space = Some(SpaceId(7));
    world.borrow_mut().displays = vec![resized];
    world.borrow_mut().space = SpaceId(7);
    world.borrow_mut().fail_spaces_for = Some(standin_window_number(LogicalWindowId(1)));
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    let presentations = standins.presentations.borrow();
    let (rebuilt_window, rebuilt_rect, _) = presentations
        .last()
        .expect("the pending rebuild presents the stand-in again");
    assert_eq!(*rebuilt_window, LogicalWindowId(1));
    assert_ne!(
        *rebuilt_rect, stale_rect,
        "the display change moved the proxy rect"
    );
    let registered = standins.registered.borrow();
    let registered_after = &registered[registered_before_display_change..];
    assert_eq!(
        registered_after.len(),
        2,
        "the layout pass and the rebuild each register one target"
    );
    let rebuilt_target = registered_after[1].1;
    assert_ne!(
        rebuilt_target, stale_target,
        "the rebuild must not reuse the target captured when the stand-in was dismissed"
    );
    assert_ne!(
        rebuilt_target.best_capture_size, stale_target.best_capture_size,
        "the old best capture size must not survive a display change"
    );
    assert_eq!(
        registered_after[0].1, rebuilt_target,
        "the rebuild registers the same projection the layout pass just applied"
    );
    let rect_aspect = rebuilt_rect.size.width / rebuilt_rect.size.height;
    assert!(
        (rebuilt_target.target_aspect_ratio - rect_aspect).abs() < 1e-9,
        "the target aspect ratio follows the presented rect: {rebuilt_target:?} vs {rebuilt_rect:?}"
    );
    let capture_aspect =
        rebuilt_target.best_capture_size.width / rebuilt_target.best_capture_size.height;
    assert!(
        (capture_aspect - rect_aspect).abs() < 1e-9,
        "the capture size keeps the presented rect's proportions: {rebuilt_target:?}"
    );
}

#[test]
fn the_rule_display_falls_back_to_the_focus_display_when_no_owner_is_listed() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(scenario, RuleSet::empty());
    host.start();
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1), vec![SpaceId(99)]);
    let displays = desktop.state().borrow().displays.clone();

    // Space #99 is listed by no display and the engine Space is unknown, so
    // the focus display is the documented Q3 fallback.
    let display = host
        .rule_window_display(&displays, WindowId(1), SpaceId(99))
        .expect("the focus display answers");
    assert_eq!(display.id.0, "scripted-display");
}
