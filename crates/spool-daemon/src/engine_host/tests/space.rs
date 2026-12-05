use super::*;

/// Ticket 06: when the user leaves the animated Space, the transition is
/// resolved on the next reconcile tick — the handler itself does no extra
/// work, so the Space switch is not delayed. The newest target wins
/// (ADR-0032): both legs of the landing go through the off-Space locator,
/// because `AXWindows` no longer lists the leaving Space's windows. The
/// flights are seeded through the real presentation decision (the amended
/// predicate routes only limit-violating targets to the park path).
#[test]
fn a_space_switch_lands_the_leaving_transitions_on_their_newest_targets() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let mut standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.spaces.set_focused_window(Some(WindowId(1)));
    let mut targets = BTreeMap::new();
    for index in 0..2 {
        let window_id = WindowId(index + 1);
        let from = desktop
            .state()
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .unwrap()
            .frame
            .unwrap();
        let to = Rect::new(
            from.origin.x.max(60.0) - 60.0,
            from.origin.y,
            from.size.width,
            from.size.height,
        );
        seed_stand_in_flight(&mut host, &writer, &mut standins, window_id, from, to);
        targets.insert(window_id, to);
    }
    let writes_before = writer.writes().borrow().len();

    // Both windows really live on the Space about to become invisible.
    {
        let state_ref = desktop.state();
        let mut state = state_ref.borrow_mut();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        state.displays[0].current_space = Some(SpaceId(2));
        state.current_space = SpaceId(2);
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    assert!(
        writer.writes().borrow().len() == writes_before,
        "the Space switch handler itself issues no write: the resolve rides the reconcile tick"
    );

    host.sync_windows(spool_domain::PassOrigin::Background);

    assert!(
        host.presentation.is_idle(),
        "no transition outlives the visible Space: {:?}",
        host.presentation.animated_windows()
    );
    assert!(
        standins.presented_windows().is_empty(),
        "both covers leave with the landing: {:?}",
        standins.presented_windows()
    );
    let writes = writer.writes();
    let resolved = &writes.borrow()[writes_before..];
    for window_id in [WindowId(1), WindowId(2)] {
        let off_space: Vec<_> = resolved
            .iter()
            .filter(|write| write.window_id == window_id && write.kind.is_off_space_place())
            .collect();
        assert_eq!(
            off_space.len(),
            2,
            "two off-Space legs (resize, then place) for {window_id:?}: {resolved:?}"
        );
        assert_eq!(
            off_space.last().unwrap().frame,
            Some(targets[&window_id]),
            "the landing is the newest target, not a rollback"
        );
    }
    let events = diagnostics.events();
    assert!(
        events.borrow().iter().any(|event| {
            event.message == "layout transition landed at its newest target"
                && event.fields.get("reason").map(String::as_str) == Some("space no longer visible")
        }),
        "the chosen path is filterable in the diagnostics: {:?}",
        events
            .borrow()
            .iter()
            .map(|event| &event.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn display_change_exit_keeps_a_space_whose_display_read_failed() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.echo_ledger.clear();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.spaces.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(WindowId(2)));

    {
        let mut world = world.borrow_mut();
        world.space = SpaceId(8);
        world.windows.push(live_window(WindowId(3)));
        world.windows.push(live_window(WindowId(4)));
        world.spaces.insert(WindowId(3), vec![SpaceId(8)]);
        world.spaces.insert(WindowId(4), vec![SpaceId(8)]);
        world
            .frames
            .insert(WindowId(3), Rect::new(0.0, 25.0, 500.0, 750.0));
        world
            .frames
            .insert(WindowId(4), Rect::new(500.0, 25.0, 500.0, 750.0));
    }
    host.on_window_fact(WindowFactChange::Appeared(WindowId(3)));
    host.on_window_fact(WindowFactChange::Appeared(WindowId(4)));
    host.on_tick();
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(3));
    host.spaces.set_focused_window(Some(WindowId(3)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.spaces.parks_real_window(WindowId(4)));
    assert_eq!(
        host.spaces.maximizing_spaces(),
        vec![SpaceId(7), SpaceId(8)]
    );

    // Both Spaces owe the topology exit, but the pass reads the display
    // inventory once per Space and the first read fails. Space 7 must stay
    // pending instead of being cleared by Space 8's success.
    host.on_system_event(SystemEvent::DisplaysChanged);
    world.borrow().fail_displays_for_reads.set(1);
    host.on_tick();
    assert!(
        host.spaces.maximize_for_space(SpaceId(7)).is_some(),
        "a Space whose display facts were unreadable keeps its exit pending"
    );
    assert!(
        host.spaces.maximize_for_space(SpaceId(8)).is_none(),
        "the Space whose display facts were readable still exits"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("maximize lifecycle exit")),
        "the deferred exit is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(4)], &[display]),
        "the readable Space's parked neighbour returns: {:?}",
        world.borrow().frames[&WindowId(4)]
    );

    // The next readable pass retries only the Space that still owes an exit.
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    assert!(
        host.spaces.maximize_for_space(SpaceId(7)).is_none(),
        "the retained Space exits once its display facts become readable"
    );
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "the retried exit restores Space 7's parked neighbour: {:?}",
        world.borrow().frames[&WindowId(2)]
    );

    // Both exits are done, so the intent is gone: a Maximize entered now is
    // untouched by later dirty ticks.
    world.borrow_mut().focused_window = Some(WindowId(3));
    host.spaces.set_focused_window(Some(WindowId(3)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    host.on_window_fact(WindowFactChange::Appeared(WindowId(4)));
    host.on_tick();
    assert!(
        host.spaces.maximize_for_space(SpaceId(8)).is_some(),
        "once every triggered exit ran, later Maximize state is never retired"
    );
}

/// `AXWindows` only lists the active Space's windows, so an application first
/// observed on another Space has no window notifications. A Space change must
/// ask the observer to re-enumerate the tracked applications.
#[test]
fn a_space_change_reregisters_the_observed_applications() {
    let scenario = scripted_scenario(&[1]);
    let observer = scenario.observer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());

    host.on_system_event(SystemEvent::SpaceChanged);

    assert_eq!(
        observer.reregister_count(),
        1,
        "the active Space change is the moment the tracked applications' windows become enumerable"
    );
}

pub(crate) fn cursor_after_moving_pointer(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    events: &RefCell<Vec<String>>,
    point: Point,
) -> PointerCursor {
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point,
    });
    let cursor = events.borrow().iter().rev().find_map(|event| {
        event
            .strip_prefix("cursor:")
            .and_then(pointer_cursor_from_debug)
    });
    cursor.expect("a pointer move presents a cursor")
}

pub(crate) fn pointer_cursor_from_debug(name: &str) -> Option<PointerCursor> {
    [
        PointerCursor::Arrow,
        PointerCursor::OpenHand,
        PointerCursor::ClosedHand,
        PointerCursor::HorizontalResize,
        PointerCursor::VerticalResize,
    ]
    .into_iter()
    .find(|cursor| format!("{cursor:?}") == name)
}

#[test]
fn each_display_current_visible_space_gets_a_full_layout() {
    let first = WindowId(41);
    let second = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(first), live_window(second)];
    world.borrow_mut().spaces =
        HashMap::from([(first, vec![SpaceId(1)]), (second, vec![SpaceId(2)])]);
    world.borrow_mut().displays = two_display_visible_spaces();

    host.start();

    assert!(world.borrow().frames.contains_key(&first));
    assert!(world.borrow().frames.contains_key(&second));
    assert!(host.spaces.tree_for_space(SpaceId(1)).is_some());
    assert!(host.spaces.tree_for_space(SpaceId(2)).is_some());
}

#[test]
fn visible_space_sync_restores_handles_for_the_active_space() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(2)]),
    ]);
    world.borrow_mut().displays = two_display_visible_spaces();

    host.start();

    assert_eq!(
        calls.borrow().last().map(|(space, _)| *space),
        Some(SpaceId(1)),
        "the active display Space is displayed last after multi-display sync"
    );
}

pub(crate) fn duplicate_space_displays() -> Vec<DisplayInfo> {
    let mut displays = two_display_visible_spaces();
    // The inactive display is listed first and reports the active display's
    // Space. Its frame is distinct so an owner mix-up is observable in the
    // published handle geometry.
    displays.swap(0, 1);
    displays[0].current_space = Some(SpaceId(1));
    displays[1].current_space = Some(SpaceId(1));
    displays
}

#[test]
fn a_space_reported_by_two_displays_publishes_only_the_active_owner_geometry() {
    let placements = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        placements: placements.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(1)]),
    ]);
    world.borrow_mut().displays = duplicate_space_displays();
    host.start();
    placements.borrow_mut().clear();

    host.sync_visible_spaces(false);

    let active = world.borrow().displays[1].clone();
    let expected = spool_domain::split_handle_placements(
        &current_view(&host.spaces).spine_tree(),
        active.visible_frame,
    );
    // The published set is the geometry *plus* the daemon's occlusion
    // difference (ADR-0045 §3). The occlusion itself is a fact about the
    // window stack, not about the display that owns the Space — but the
    // *placement* it is computed against is the owner's, so a second display
    // that computed the difference from its own frame would publish a
    // different reachable set. Comparing the geometry alone would hide that,
    // so the comparison keeps the state and the reachable rectangles too.
    let geometry = |placements: &[spool_domain::SplitHandlePlacement]| {
        placements
            .iter()
            .map(|placement| {
                (
                    placement.split_id,
                    placement.left_child_index,
                    placement.handle_rect,
                    placement.parent_rect,
                )
            })
            .collect::<Vec<_>>()
    };
    // The occlusion difference the daemon stamps on top of the geometry: it is
    // computed against the owning display's frame, so the full placement — not
    // just the geometry — is what proves the wrong display did not compute it.
    let reached = |placements: &[spool_domain::SplitHandlePlacement]| {
        placements
            .iter()
            .map(|placement| (placement.state, placement.visible_rects.clone()))
            .collect::<Vec<_>>()
    };
    {
        // The record is read in its own scope: the press below publishes a
        // fresh set (the pressed divider presents `Dragging`) and the
        // recorder's cell must be free for that write.
        let published = placements.borrow();
        let space_one: Vec<_> = published
            .iter()
            .filter(|(space, _)| *space == SpaceId(1))
            .collect();
        assert!(
            space_one
                .iter()
                .all(|(_, set)| geometry(set) == geometry(&expected)),
            "the active display owns the Space, not the first listed display: {space_one:?}"
        );
        let mut distinct = space_one
            .iter()
            .map(|(_, set)| geometry(set))
            .collect::<Vec<_>>();
        distinct.dedup();
        assert_eq!(
            distinct.len(),
            1,
            "one Space must generate one geometry set: {space_one:?}"
        );
        let mut distinct_reach = space_one
            .iter()
            .map(|(_, set)| reached(set))
            .collect::<Vec<_>>();
        distinct_reach.dedup();
        assert_eq!(
            distinct_reach.len(),
            1,
            "one Space must generate one reachable set, whichever display owns it: \
             {space_one:?}"
        );
    }

    let handle = expected.first().expect("two windows expose a split handle");
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        ),
    });
    assert_eq!(
        host.split_handle_drag.space_id(),
        Some(SpaceId(1)),
        "pointer hit-testing must use the same owner display as presentation"
    );
}

#[test]
fn a_duplicate_space_hits_handles_only_inside_the_active_owner_frame() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let events = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        events: events.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(1)]),
    ]);
    world.borrow_mut().displays = duplicate_space_displays();
    host.start();

    let active = world.borrow().displays[1].clone();
    let owned = spool_domain::split_handle_placements(
        &current_view(&host.spaces).spine_tree(),
        active.visible_frame,
    )
    .into_iter()
    .next()
    .expect("two tiled windows expose one split handle");
    let inactive_frame = world.borrow().displays[0].visible_frame;
    let inactive_geometry = spool_domain::split_handle_placements(
        &current_view(&host.spaces).spine_tree(),
        inactive_frame,
    )
    .into_iter()
    .next()
    .expect("the non-owner frame would yield a handle if used");

    assert_eq!(
        cursor_after_moving_pointer(&mut host, &events, handle_center(&owned)),
        PointerCursor::HorizontalResize,
        "the owner display's handle is hit-testable"
    );
    assert_eq!(
        cursor_after_moving_pointer(&mut host, &events, handle_center(&inactive_geometry)),
        PointerCursor::Arrow,
        "a non-owner display's projected handle must not be hit-testable"
    );
}

#[test]
fn a_duplicate_space_moves_its_owner_when_the_active_display_switches_away() {
    let placements = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        placements: placements.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(1)]),
    ]);
    let mut displays = duplicate_space_displays();
    displays[1].spaces.as_mut().unwrap().push(SpaceInfo {
        id: SpaceId(3),
        kind: SpaceType::UserDesktop,
    });
    world.borrow_mut().displays = displays;
    host.start();
    placements.borrow_mut().clear();

    world.borrow_mut().displays[1].current_space = Some(SpaceId(3));
    host.sync_visible_spaces(false);

    let remaining = world.borrow().displays[0].clone();
    let expected = host
        .spaces
        .view(SpaceId(1))
        .map(|view| {
            spool_domain::split_handle_placements(&view.spine_tree(), remaining.visible_frame)
        })
        .unwrap_or_default();
    assert_eq!(
        latest_placements(&placements, SpaceId(1)),
        expected,
        "when the active display leaves the Space, the remaining current display becomes its owner"
    );
    assert!(
        latest_placements(&placements, SpaceId(3)).is_empty(),
        "the new active Space has no geometry in the fixture"
    );
}
