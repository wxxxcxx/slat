//! Moving a tiled container to another display and following it there.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

pub(crate) fn assert_tiled_window_on_display(
    host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
    window_id: WindowId,
    expected_space: SpaceId,
    expected_display: &DisplayId,
) {
    assert_eq!(host.spaces.current_space(), Some(expected_space));
    assert_eq!(
        host.focus_guard.focus_display_id.as_ref(),
        Some(expected_display)
    );
    assert_eq!(
        host.focus_owner(),
        FocusOwner::Tiling(legacy_surface_to_logical(window_id))
    );
    assert_eq!(world.borrow().spaces[&window_id], vec![expected_space]);
    assert!(
        host.spaces
            .tree_for_space(expected_space)
            .unwrap()
            .all_window_ids()
            .contains(&legacy_surface_to_logical(window_id))
    );
}

#[test]
fn tiled_container_display_moves_follow_and_restore_by_direction_and_exact_id() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));

    let left = DisplayId("left".into());
    let right = DisplayId("right".into());

    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Right),
            true,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_tiled_window_on_display(&host, &world, WindowId(1), SpaceId(8), &right);
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        vec![LogicalWindowId(2)]
    );

    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Left),
            true,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_tiled_window_on_display(&host, &world, WindowId(1), SpaceId(7), &left);

    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Id(right.clone()),
            true,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_tiled_window_on_display(&host, &world, WindowId(1), SpaceId(8), &right);

    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Id(left.clone()),
            true,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_tiled_window_on_display(&host, &world, WindowId(1), SpaceId(7), &left);
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2)]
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
    host.spaces.ensure_space(SpaceId(8));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));

    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(1)),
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
    host.spaces.ensure_space(SpaceId(8));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    for id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(id));
        world.borrow_mut().spaces.insert(id, vec![SpaceId(8)]);
        assert!(host.spaces.insert_into_space(
            SpaceId(8),
            legacy_surface_to_logical(id),
            Rect::new(1000.0, 25.0, 1200.0, 850.0),
            FocusOwner::None,
        ));
    }

    let right_visible = Rect::new(1000.0, 25.0, 1200.0, 850.0);
    let left_visible = Rect::new(0.0, 25.0, 1000.0, 750.0);
    let writes_before = world.borrow().writes;
    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Right),
            true,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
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
fn a_display_move_appends_when_the_target_space_owns_no_focus_event() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    // Seed the target Space with a three-window chain [3, 4, 5] and make 3 the
    // focused one, so "after the focus" lands the moved window at index 1.
    for id in [WindowId(3), WindowId(4), WindowId(5)] {
        world.borrow_mut().windows.push(live_window(id));
        world.borrow_mut().spaces.insert(id, vec![SpaceId(8)]);
    }
    for id in [WindowId(3), WindowId(4), WindowId(5)] {
        assert!(host.spaces.insert_into_space(
            SpaceId(8),
            legacy_surface_to_logical(id),
            Rect::new(1000.0, 25.0, 1200.0, 850.0),
            FocusOwner::None,
        ));
    }
    // Focus 3 in the target Space by switching to it and then back, so the
    // focus fact belongs to the target Space's own state, not the source.
    host.spaces.switch_space(SpaceId(8));
    host.note_focus_event(Some(WindowId(3)));
    world.borrow_mut().focused_window = Some(WindowId(3));
    world.borrow_mut().focused_now = Some(WindowId(3));
    host.spaces.switch_space(SpaceId(7));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));

    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![
            LogicalWindowId(3),
            LogicalWindowId(4),
            LogicalWindowId(5),
            LogicalWindowId(1)
        ],
        "one focus event cannot name a target-Space window, so the move appends"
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
    host.spaces.ensure_space(SpaceId(8));
    for id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(id));
        world.borrow_mut().spaces.insert(id, vec![SpaceId(8)]);
        assert!(host.spaces.insert_into_space(
            SpaceId(8),
            legacy_surface_to_logical(id),
            Rect::new(1000.0, 25.0, 1200.0, 850.0),
            FocusOwner::None,
        ));
    }
    // Clear the target Space's focus while leaving it a non-empty chain.
    host.spaces.switch_space(SpaceId(8));
    host.note_focus_event(None);
    world.borrow_mut().focused_window = None;
    world.borrow_mut().focused_now = None;
    host.spaces.switch_space(SpaceId(7));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));

    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![LogicalWindowId(3), LogicalWindowId(4), LogicalWindowId(1)],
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
    host.spaces.ensure_space(SpaceId(8));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    let source_tree = host
        .spaces
        .tree_for_space(SpaceId(7))
        .unwrap()
        .all_window_ids();
    // The platform "accepts" the dispatch, but its membership read keeps
    // reporting the source Space, so the settle loop times out.
    world.borrow_mut().window_move_memberships =
        Some(HashMap::from([(WindowId(1), vec![SpaceId(7)])]));

    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Right),
            true,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Failed
    );
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        source_tree,
        "an unconfirmed move leaves the source tree untouched"
    );
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(1)),
        Some(SpaceId(7)),
        "the window is still classified in its source Space"
    );
    assert_eq!(
        host.spaces.current_space(),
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

/// §4.4 / Q7: a confirmed move whose `--follow` activation fails returns
/// `movedFollowFailed` and leaves the window in the *target* Space. It must
/// not roll the window back to the source; the next reconcile converges.
#[test]
fn a_display_move_follow_failure_keeps_the_window_in_the_target_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().reject_activation_for = Some(WindowId(1));

    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Right),
            true,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::MovedFollowFailed
    );

    // The window stays where the platform and engine committed it: the target
    // Space. Follow failure does not undo the membership move.
    assert_eq!(
        world.borrow().spaces[&WindowId(1)],
        vec![SpaceId(8)],
        "the platform membership keeps the window in the target Space"
    );
    assert_eq!(
        host.spaces.window_space(LogicalWindowId(1)),
        Some(SpaceId(8))
    );
    assert!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .contains(&LogicalWindowId(1)),
        "the engine commits the container into the target Space tree"
    );
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        vec![LogicalWindowId(2)],
        "the source Space does not keep the moved window"
    );
    // The follow path tries to restore the *source display's* Space view after
    // the refused activation (ADR-0013); that is a Space switch on the source
    // display, not a rollback of the membership move.
    assert!(
        world
            .borrow()
            .space_switch_requests
            .iter()
            .any(|(space, _)| *space == SpaceId(7)),
        "follow failure returns the source display to the source Space"
    );
}

#[test]
fn follow_true_switches_the_display_only_after_the_move_is_confirmed() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Space {
                target: RuleSpaceTarget::Index(2),
                follow: true,
                floating: false,
            },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);
    assert_eq!(
        desktop.state().borrow().current_space,
        SpaceId(1),
        "follow waits for the confirmed move"
    );

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows(slat_platform_api::legacy::PassOrigin::Background);

    assert_eq!(desktop.state().borrow().current_space, SpaceId(2));
    assert_eq!(host.spaces.current_space(), Some(SpaceId(2)));
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
}
