use super::support::{ax_pending, live, slot, state};
use crate::legacy::{
    ChainEdge, ContainerId, ContainerSpaceMoveOutcome, ContainerSwapOutcome,
    ContainerSwapRejection, FocusDirection, FocusOwner, LogicalWindowId, NodeId, Rect, SpaceId,
    WindowInsertError,
};
use slat_core::FocusWrapping;

#[test]
fn unreadable_accessibility_facts_do_not_demote_a_chain_member() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);

    spaces.reconcile_live_windows(&[ax_pending(1), ax_pending(2)], Rect::default(), focus);

    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2)],
        "a read with no AX facts is a missing fact, not a decision to float"
    );
    assert!(
        spaces
            .floating_layer_for_space(SpaceId(1))
            .unwrap()
            .is_empty()
    );

    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2)]
    );
    assert!(
        spaces
            .floating_layer_for_space(SpaceId(1))
            .unwrap()
            .is_empty(),
        "the readable read must not find a floating residue to correct"
    );
}

#[test]
fn a_window_the_pass_has_not_seen_before_still_earns_its_slot_from_readable_facts() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true)], Rect::default(), focus);

    spaces.reconcile_live_windows(&[live(1, true), ax_pending(2)], Rect::default(), focus);

    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(1)]
    );
    assert!(
        spaces
            .floating_layer_for_space(SpaceId(1))
            .unwrap()
            .contains(LogicalWindowId(2)),
        "an unknown window with no readable facts keeps the floating default"
    );
}

#[test]
fn insert_moves_an_existing_window_without_touching_profile_or_duplicating_content() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    let profile_before = spaces.current_view().unwrap().slot_profile().clone();
    focus = FocusOwner::Tiling(LogicalWindowId(2));

    assert_eq!(spaces.insert_window(LogicalWindowId(3), 0), Ok(0));
    let view = spaces.current_view().unwrap();
    assert_eq!(
        view.window_chain().window_ids(),
        vec![LogicalWindowId(3), LogicalWindowId(1), LogicalWindowId(2)]
    );
    assert_eq!(view.slot_profile(), &profile_before);
    assert_eq!(focus, FocusOwner::Tiling(LogicalWindowId(2)));

    assert_eq!(
        spaces.insert_window(LogicalWindowId(99), 1),
        Err(WindowInsertError::UnknownWindow)
    );
    assert_eq!(
        spaces.insert_window(LogicalWindowId(1), 4),
        Err(WindowInsertError::InvalidSlot)
    );
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(3), LogicalWindowId(1), LogicalWindowId(2)]
    );
    assert_eq!(
        spaces.current_view().unwrap().slot_profile(),
        &profile_before
    );
}

#[test]
fn directional_swap_does_not_wrap_even_when_focus_wrapping_is_enabled() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    let mut config = spaces.config().clone();
    config.focus_wrapping = FocusWrapping::On;
    spaces.set_config(config);
    focus = FocusOwner::Tiling(LogicalWindowId(2));

    assert_eq!(
        spaces.swap_focused_window(FocusDirection::Right, focus),
        ContainerSwapOutcome::Rejected(ContainerSwapRejection::NoNeighbour)
    );
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2)]
    );
}

#[test]
fn focused_insert_edges_move_the_focused_window_and_require_tiling_focus() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    focus = FocusOwner::Tiling(LogicalWindowId(2));
    assert_eq!(
        spaces.insert_focused_at_edge(ChainEdge::First, focus),
        Ok(0)
    );
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(2), LogicalWindowId(1), LogicalWindowId(3)]
    );
    assert_eq!(focus, FocusOwner::Tiling(LogicalWindowId(2)));

    focus = FocusOwner::Tiling(LogicalWindowId(1));
    assert_eq!(spaces.insert_focused_at_edge(ChainEdge::Last, focus), Ok(2));
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(2), LogicalWindowId(3), LogicalWindowId(1)]
    );

    spaces.add_floating_window(LogicalWindowId(4));
    focus = FocusOwner::Floating(LogicalWindowId(4));
    assert_eq!(
        spaces.insert_focused_at_edge(ChainEdge::First, focus),
        Err(WindowInsertError::NoFocusedWindow)
    );
}

#[test]
fn explicit_insert_treats_the_pre_move_chain_length_as_the_last_slot() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );

    assert_eq!(spaces.insert_window(LogicalWindowId(1), 3), Ok(2));
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(2), LogicalWindowId(3), LogicalWindowId(1)]
    );
}

#[test]
fn a_rule_slot_is_one_based_and_clamps_to_the_chain_tail() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );

    assert_eq!(
        spaces.insert_window_at_slot(SpaceId(1), LogicalWindowId(3), slot(1)),
        Some(0)
    );
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(3), LogicalWindowId(1), LogicalWindowId(2)]
    );
    assert_eq!(
        spaces.insert_window_at_slot(SpaceId(1), LogicalWindowId(3), slot(99)),
        Some(2),
        "a slot past the chain end clamps to the tail"
    );
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2), LogicalWindowId(3)]
    );
    assert_eq!(
        spaces.current_view().unwrap().slot_profile().ratios().len(),
        2,
        "the slot profile gains a default ratio for the new slot"
    );

    assert_eq!(
        spaces.insert_window_at_slot(SpaceId(1), LogicalWindowId(99), slot(1)),
        None,
        "only chain members can take a slot"
    );
    spaces.add_floating_window(LogicalWindowId(4));
    assert_eq!(
        spaces.insert_window_at_slot(SpaceId(1), LogicalWindowId(4), slot(1)),
        None,
        "a floating window has no chain slot"
    );
}

#[test]
fn a_window_container_resolves_from_chain_or_floating_truth() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    spaces.add_floating_window(LogicalWindowId(9));

    let (space, container) = spaces.window_container_id(LogicalWindowId(1)).unwrap();
    assert_eq!(space, SpaceId(1));
    assert!(matches!(container, ContainerId::Tiling(_)));
    assert_eq!(
        spaces.window_container_id(LogicalWindowId(9)),
        Some((SpaceId(1), ContainerId::floating(LogicalWindowId(9))))
    );
    assert_eq!(spaces.window_container_id(LogicalWindowId(77)), None);
}

/// RM-SPACE-002 premise: a Tiling ContainerID is a Spine leaf id keyed by
/// slot, so it repeats in every Space that has a window in that slot. The
/// id alone cannot name a Space; only the container's window can.
#[test]
fn a_slot_leaf_id_repeats_across_spaces_so_the_container_window_names_its_space() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true)], Rect::default(), focus);
    spaces.ensure_space(SpaceId(3987));
    assert!(spaces.insert_into_space(
        SpaceId(3987),
        LogicalWindowId(2),
        Rect::default(),
        FocusOwner::None
    ));

    let low = spaces
        .tree_for_space(SpaceId(1))
        .unwrap()
        .find_leaf(LogicalWindowId(1))
        .unwrap()
        .0;
    let high = spaces
        .tree_for_space(SpaceId(3987))
        .unwrap()
        .find_leaf(LogicalWindowId(2))
        .unwrap()
        .0;
    assert_eq!(low, high, "slot 0 has the same leaf id in both Spaces");
    assert_eq!(low, NodeId(1));

    assert_eq!(
        spaces.window_container_id(LogicalWindowId(2)),
        Some((SpaceId(3987), ContainerId::tiling(high))),
        "the high Space is the window's actual Space, not the lowest known one"
    );
}

#[test]
fn a_container_moves_between_space_one_and_a_high_space_in_both_directions() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true)], Rect::default(), focus);
    spaces.ensure_space(SpaceId(3987));
    assert!(spaces.insert_into_space(
        SpaceId(3987),
        LogicalWindowId(2),
        Rect::default(),
        FocusOwner::None
    ));
    let frame = Rect::default();

    let (source, container) = spaces.window_container_id(LogicalWindowId(2)).unwrap();
    assert_eq!(
        spaces.move_container_to_space(
            source,
            SpaceId(1),
            container,
            frame,
            false,
            FocusOwner::None
        ),
        ContainerSpaceMoveOutcome::Moved,
        "high to low"
    );
    assert_eq!(spaces.window_space(LogicalWindowId(2)), Some(SpaceId(1)));

    let (source, container) = spaces.window_container_id(LogicalWindowId(2)).unwrap();
    assert_eq!(source, SpaceId(1));
    assert_eq!(
        spaces.move_container_to_space(
            source,
            SpaceId(3987),
            container,
            frame,
            false,
            FocusOwner::None,
        ),
        ContainerSpaceMoveOutcome::Moved,
        "low to high"
    );
    assert_eq!(spaces.window_space(LogicalWindowId(2)), Some(SpaceId(3987)));
}
