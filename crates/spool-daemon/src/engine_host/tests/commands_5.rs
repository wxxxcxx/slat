use super::*;

/// `Unsupported` (no Accessibility / failed event construction) and `Failed`
/// (readback timeout) are terminal outcomes for every mode. The engine must
/// keep its own Space/Focus/layout untouched; only the diagnostic is emitted.
#[test]
fn failed_switches_do_not_mutate_engine_state_in_any_mode() {
    for mode in [
        spool_domain::SpaceSwitchAnimation::System,
        spool_domain::SpaceSwitchAnimation::Stretch,
        spool_domain::SpaceSwitchAnimation::Instant,
    ] {
        for outcome in [SpaceSwitchOutcome::Failed, SpaceSwitchOutcome::Unsupported] {
            let (mut host, world, diagnostics) = host_with_state_and_config(
                LayoutConfig {
                    space_switch_animation: mode,
                    space_stretch_duration_ms: 120,
                    ..LayoutConfig::default()
                },
                Box::new(TestStandIns::default()),
                Box::new(TestInteraction),
                Box::new(FakeStageManager::default()),
            );
            world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
            host.start();

            let current_space = host.engine.current_space();
            let tree = current_view(&host.engine).spine_tree().clone();
            let activated = world.borrow().activated.clone();
            let writes = world.borrow().writes;
            let reported = diagnostics.0.borrow().len();
            world.borrow_mut().switch_space_outcome = outcome;

            assert_eq!(
                host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
                SpaceSwitchCommandOutcome::from(outcome),
                "mode {mode:?}, outcome {outcome:?}"
            );
            assert_eq!(
                world.borrow().space_switch_modes,
                vec![mode],
                "the mode still reached the platform"
            );
            assert_eq!(host.engine.current_space(), current_space);
            assert_eq!(current_view(&host.engine).spine_tree(), tree);
            assert_eq!(world.borrow().activated, activated);
            assert_eq!(world.borrow().writes, writes);
            assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(7)));
            let events = diagnostics.0.borrow();
            let failure = events
                .iter()
                .skip(reported)
                .find(|event| event.message == "Space switch failed")
                .unwrap_or_else(|| panic!("mode {mode:?} outcome {outcome:?} has a diagnostic"));
            assert_eq!(failure.level, spool_domain::DiagnosticLevel::Error);
            assert_eq!(
                failure.fields.get("outcome"),
                Some(&outcome.as_str().to_string())
            );
        }
    }
}

pub(crate) fn assert_tiled_window_on_display(
    host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
    window_id: WindowId,
    expected_space: SpaceId,
    expected_display: &DisplayId,
) {
    assert_eq!(host.engine.current_space(), Some(expected_space));
    assert_eq!(
        host.focus_guard.focus_display_id.as_ref(),
        Some(expected_display)
    );
    assert_eq!(host.engine.focus_owner(), FocusOwner::Tiling(window_id));
    assert_eq!(world.borrow().spaces[&window_id], vec![expected_space]);
    assert!(
        host.engine
            .tree_for_space(expected_space)
            .unwrap()
            .all_window_ids()
            .contains(&window_id)
    );
}

#[test]
fn follow_failure_after_full_move_keeps_engine_on_source_and_reports_moved_follow_failed() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Failed;
    host.start();

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), true);

    assert_eq!(
        outcome,
        spool_domain::ContainerMoveOutcome::MovedFollowFailed
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .len(),
        1
    );
    assert_eq!(
        current_view(&host.engine)
            .spine_tree()
            .all_window_ids()
            .len(),
        1,
        "source must retain only the windows that were not moved"
    );
}

#[test]
fn following_a_moved_split_container_activates_a_descendant_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().focused_on_root(),
    );
    world.borrow_mut().activated.clear();

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), true);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert!(
        world
            .borrow()
            .activated
            .iter()
            .any(|window_id| [WindowId(1), WindowId(2)].contains(window_id)),
        "a split root must activate one of its descendant windows"
    );
}

#[test]
fn tiled_container_display_moves_follow_and_restore_by_direction_and_exact_id() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(1)));

    let left = DisplayId("left".into());
    let right = DisplayId("right".into());

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            true,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_tiled_window_on_display(&host, &world, WindowId(1), SpaceId(8), &right);
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(2)]
    );

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Left),
            true,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_tiled_window_on_display(&host, &world, WindowId(1), SpaceId(7), &left);

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Id(right.clone()),
            true,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_tiled_window_on_display(&host, &world, WindowId(1), SpaceId(8), &right);

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Id(left.clone()),
            true,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_tiled_window_on_display(&host, &world, WindowId(1), SpaceId(7), &left);
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(1), WindowId(2)]
    );
    assert_eq!(
        world.borrow().window_move_requests,
        vec![
            (vec![WindowId(1)], SpaceId(8)),
            (vec![WindowId(1)], SpaceId(7)),
            (vec![WindowId(1)], SpaceId(8)),
            (vec![WindowId(1)], SpaceId(7)),
        ]
    );
}

/// §4.1: the destination is whatever Space the target display is *showing*,
/// not a slot index, a Space-number offset, or a Space of the same name. The
/// right display's strip is [#7, #8] but it is showing #8, so moving right
/// must land in #8 even though #7 is also listed and is the lower id.
#[test]
fn a_display_move_lands_in_the_target_display_current_space_not_a_slot_or_id_offset() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    // Give the right display a two-entry strip and show the *second* entry.
    displays[1].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(8),
            kind: SpaceType::UserDesktop,
        },
    ]);
    displays[1].current_space = Some(SpaceId(8));
    world.borrow_mut().displays = displays;
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(1)));

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.engine.window_space(WindowId(1)),
        Some(SpaceId(8)),
        "the destination is the display's shown Space, not its first listed or lowest id"
    );
    assert_eq!(
        world.borrow().window_move_requests,
        vec![(vec![WindowId(1)], SpaceId(8))],
        "the platform is asked for exactly that shown Space"
    );
}

/// §4.3: the target Space's layout is computed from the *target* display's
/// `visibleFrame`, so a window that fits the source display is not left at a
/// source-sized frame on the new display. The target Space here has a
/// three-window chain so its layout is a real split, not a single full frame.
#[test]
fn a_display_move_lays_the_container_out_with_the_target_display_visible_frame() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(1)));
    for id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(id));
        world.borrow_mut().spaces.insert(id, vec![SpaceId(8)]);
        assert!(host.engine.insert_into_initialized_space(
            SpaceId(8),
            id,
            Rect::new(1000.0, 25.0, 1200.0, 850.0),
        ));
    }

    let right_visible = Rect::new(1000.0, 25.0, 1200.0, 850.0);
    let left_visible = Rect::new(0.0, 25.0, 1000.0, 750.0);
    let writes_before = world.borrow().writes;
    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            true,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );

    // Three windows in the target Space mean the pass writes every one of
    // them; the moved window is the one whose frame proves which display's
    // visibleFrame drove the split.
    assert!(
        world.borrow().writes > writes_before,
        "the target Space's layout actually ran"
    );
    let frame = world.borrow().frames[&WindowId(1)];
    assert!(
        right_visible.contains_rect(frame),
        "the moved window's written frame {frame:?} must sit inside the target display's \
         visibleFrame {right_visible:?}"
    );
    // The rectangular source/target displays share only the x=1000 edge, and
    // the focused window occupies the half of the target's split nearest that
    // edge. A layout computed from the 1000pt source display would land the
    // split (and this window) left of x=1000 — the failing probe in the
    // ticket Answer produced x=624. So containment inside the target
    // visibleFrame is exactly what tells the two displays' frames apart.
    assert!(
        frame.origin.x >= right_visible.origin.x,
        "a layout computed from the source display's visibleFrame lands left of x=1000; \
         got {frame:?}"
    );
    assert!(
        !left_visible.contains_rect(frame),
        "the frame is not the source display's layout: {frame:?}"
    );
}

/// §4.2: a tiled container lands immediately after the target Space's Current
/// Focused Container. With a focus there, the moved window takes the slot
/// right after it, so the target chain is [anchor, moved, tail] and not the
/// tail-append the same-Space move uses.
#[test]
fn a_display_move_inserts_after_the_target_space_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    // Seed the target Space with a three-window chain [3, 4, 5] and make 3 the
    // focused one, so "after the focus" lands the moved window at index 1.
    for id in [WindowId(3), WindowId(4), WindowId(5)] {
        world.borrow_mut().windows.push(live_window(id));
        world.borrow_mut().spaces.insert(id, vec![SpaceId(8)]);
    }
    for id in [WindowId(3), WindowId(4), WindowId(5)] {
        assert!(host.engine.insert_into_initialized_space(
            SpaceId(8),
            id,
            Rect::new(1000.0, 25.0, 1200.0, 850.0),
        ));
    }
    // Focus 3 in the target Space by switching to it and then back, so the
    // focus fact belongs to the target Space's own state, not the source.
    host.engine.switch_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(3)));
    host.engine.switch_space(SpaceId(7));
    host.engine.set_focused_window(Some(WindowId(1)));

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(3), WindowId(1), WindowId(4), WindowId(5)],
        "the moved window takes the slot right after the target Space's focus"
    );
}

/// §4.2: with no Current Focused Container in the target Space, the moved
/// window appends to the chain tail.
#[test]
fn a_display_move_appends_to_the_target_chain_tail_when_it_has_no_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    for id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(id));
        world.borrow_mut().spaces.insert(id, vec![SpaceId(8)]);
        assert!(host.engine.insert_into_initialized_space(
            SpaceId(8),
            id,
            Rect::new(1000.0, 25.0, 1200.0, 850.0),
        ));
    }
    // Clear the target Space's focus while leaving it a non-empty chain.
    host.engine.switch_space(SpaceId(8));
    host.engine.set_focused_window(None);
    host.engine.switch_space(SpaceId(7));
    host.engine.set_focused_window(Some(WindowId(1)));

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(3), WindowId(4), WindowId(1)],
        "no target focus appends at the tail"
    );
}

/// §4.4: when the platform accepts the dispatch but the 2s readback never
/// confirms membership, the command returns `failed` and leaves the engine
/// tree where it was — no half-migration, and no attempt to move the window
/// back.
#[test]
fn an_unconfirmed_display_move_reports_failed_and_does_not_commit_the_engine() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(1)));
    let source_tree = host
        .engine
        .tree_for_space(SpaceId(7))
        .unwrap()
        .all_window_ids();
    // The platform "accepts" the dispatch, but its membership read keeps
    // reporting the source Space, so the settle loop times out.
    world.borrow_mut().window_move_memberships =
        Some(HashMap::from([(WindowId(1), vec![SpaceId(7)])]));

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            true,
        ),
        spool_domain::ContainerMoveOutcome::Failed
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        source_tree,
        "an unconfirmed move leaves the source tree untouched"
    );
    assert_eq!(
        host.engine.window_space(WindowId(1)),
        Some(SpaceId(7)),
        "the window is still classified in its source Space"
    );
    assert_eq!(
        host.engine.current_space(),
        Some(SpaceId(7)),
        "follow never runs on a failed readback"
    );
    assert_eq!(
        world.borrow().space_switch_requests,
        Vec::new(),
        "a failed move writes no Space switch"
    );
    assert_eq!(
        world.borrow().window_move_requests,
        vec![(vec![WindowId(1)], SpaceId(8))],
        "exactly one dispatch was issued: the failure is not answered by moving the window back"
    );
}
