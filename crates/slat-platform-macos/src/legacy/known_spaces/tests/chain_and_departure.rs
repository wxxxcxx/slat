use super::support::{event, live, state};
use crate::legacy::{
    FocusOwner, KnownSpaceSwitchOutcome, LogicalWindowId, Rect, SpaceId, WindowClass,
};

#[test]
fn chain_and_profile_are_the_only_tiling_state() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    let view = spaces.current_view().unwrap();
    assert_eq!(
        view.window_chain().window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2)]
    );
    assert_eq!(
        view.focus_owner(Some(LogicalWindowId(2))),
        FocusOwner::Tiling(LogicalWindowId(2))
    );
    assert_eq!(
        view.slot_profile().ratio(0),
        crate::legacy::DEFAULT_SLOT_RATIO
    );
    assert_eq!(
        view.spine_tree().all_window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2)]
    );
}

#[test]
fn new_windows_insert_after_focus_and_batch_order_is_stable() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    focus = FocusOwner::Tiling(LogicalWindowId(1));
    spaces.reconcile_live_windows(&[live(3, true), live(4, true)], Rect::default(), focus);
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![
            LogicalWindowId(1),
            LogicalWindowId(3),
            LogicalWindowId(4),
            LogicalWindowId(2),
        ]
    );
}

#[test]
fn returning_window_restores_its_previous_slot_and_gets_focus() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    focus = FocusOwner::Tiling(LogicalWindowId(2));
    spaces.remove_window(LogicalWindowId(2));

    spaces.reconcile_live_windows(&[live(2, true)], Rect::default(), focus);

    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2), LogicalWindowId(3)]
    );
}

#[test]
fn returning_window_appends_when_its_previous_slot_is_gone() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true), live(4, true)],
        Rect::default(),
        focus,
    );
    spaces.remove_window(LogicalWindowId(3));
    spaces.remove_window(LogicalWindowId(2));
    spaces.remove_window(LogicalWindowId(4));

    spaces.reconcile_live_windows(&[live(3, true)], Rect::default(), focus);

    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(3)]
    );
}

#[test]
fn multiple_returning_windows_restore_in_stable_first_seen_order() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true), live(4, true)],
        Rect::default(),
        focus,
    );
    spaces.remove_window(LogicalWindowId(3));
    spaces.remove_window(LogicalWindowId(2));

    spaces.reconcile_live_windows(
        &[live(1, true), live(4, true), live(3, true), live(2, true)],
        Rect::default(),
        focus,
    );

    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![
            LogicalWindowId(1),
            LogicalWindowId(2),
            LogicalWindowId(3),
            LogicalWindowId(4)
        ]
    );
}

#[test]
fn returning_windows_restore_by_slot_after_the_chain_was_reordered() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    assert!(spaces.swap_windows(LogicalWindowId(1), LogicalWindowId(2)));
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(2), LogicalWindowId(1), LogicalWindowId(3)]
    );
    assert!(
        spaces.remove_windows_from_space(SpaceId(1), &[LogicalWindowId(2), LogicalWindowId(1)])
    );

    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);

    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(2), LogicalWindowId(1), LogicalWindowId(3)]
    );
}

#[test]
fn returning_window_slot_memory_is_scoped_to_its_known_space() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    spaces.remove_window(LogicalWindowId(2));

    spaces.ensure_space(SpaceId(2));
    spaces.switch_space(SpaceId(2));
    spaces.reconcile_live_windows(&[live(4, true), live(5, true)], Rect::default(), focus);
    spaces.reconcile_live_windows(&[live(2, true)], Rect::default(), focus);
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(4), LogicalWindowId(5), LogicalWindowId(2)],
        "Space 2 must not reuse Space 1's remembered slot"
    );

    spaces.switch_space(SpaceId(1));
    spaces.reconcile_live_windows(
        &[live(1, true), live(3, true), live(2, true)],
        Rect::default(),
        focus,
    );
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![LogicalWindowId(1), LogicalWindowId(2), LogicalWindowId(3)]
    );
}

#[test]
fn a_focus_event_naming_a_removed_window_resolves_to_the_entry_point() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    spaces.add_floating_window(LogicalWindowId(4));

    // The last event named 2; the system moves focus on its own after a
    // close, and until that event arrives the consumers read the Space's
    // entry point instead of inventing a successor.
    focus = FocusOwner::Tiling(LogicalWindowId(2));
    spaces.remove_window(LogicalWindowId(2));
    assert_eq!(
        spaces.focus_owner(event(focus)),
        FocusOwner::Tiling(LogicalWindowId(1))
    );

    focus = FocusOwner::Tiling(LogicalWindowId(1));
    spaces.remove_window(LogicalWindowId(1));
    spaces.remove_window(LogicalWindowId(3));
    assert_eq!(
        spaces.focus_owner(event(focus)),
        FocusOwner::Floating(LogicalWindowId(4))
    );

    spaces.remove_window(LogicalWindowId(4));
    assert_eq!(spaces.focus_owner(event(focus)), FocusOwner::None);
}

#[test]
fn non_whitelisted_windows_do_not_enter_the_chain() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    assert_eq!(
        spaces
            .reconcile_live_windows(&[live(1, false)], Rect::default(), focus)
            .first()
            .and_then(|outcome| outcome.class),
        Some(WindowClass::Floating)
    );
    assert!(spaces.current_view().unwrap().window_chain().is_empty());
}

#[test]
fn container_swap_keeps_groups_contiguous_in_slot_order() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[
            live(1, true),
            live(2, true),
            live(3, true),
            live(4, true),
            live(5, true),
        ],
        Rect::default(),
        focus,
    );
    let outcome = spaces.swap_containers(
        crate::legacy::ContainerId::tiling(crate::legacy::spine_leaf_id(0)),
        crate::legacy::ContainerId::tiling(crate::legacy::spine_split_id(1)),
    );
    assert!(matches!(
        outcome,
        crate::legacy::ContainerSwapOutcome::Swapped { .. }
    ));
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![
            LogicalWindowId(2),
            LogicalWindowId(3),
            LogicalWindowId(4),
            LogicalWindowId(5),
            LogicalWindowId(1)
        ]
    );
    assert!(matches!(
        spaces.swap_containers(
            crate::legacy::ContainerId::tiling(crate::legacy::spine_split_id(0)),
            crate::legacy::ContainerId::tiling(crate::legacy::spine_split_id(1)),
        ),
        crate::legacy::ContainerSwapOutcome::Rejected(
            crate::legacy::ContainerSwapRejection::OverlappingSubtrees
        )
    ));
}

#[test]
fn profiles_are_per_space_and_removal_does_not_shorten_them() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    let profile = crate::legacy::SlotProfile::from_ratios(vec![0.2, 0.3]).unwrap();
    spaces.set_slot_profile(SpaceId(1), profile.clone());
    spaces.ensure_space(SpaceId(2));
    spaces.switch_space(SpaceId(2));
    assert_eq!(
        spaces.current_view().unwrap().slot_profile().ratios(),
        &[] as &[f64]
    );
    spaces.switch_space(SpaceId(1));
    spaces.remove_window(LogicalWindowId(2));
    assert_eq!(spaces.slot_profile_for_space(SpaceId(1)), Some(&profile));
    assert_eq!(spaces.known_spaces(), vec![SpaceId(1), SpaceId(2)]);
    assert_eq!(
        spaces.switch_space(SpaceId(99)),
        KnownSpaceSwitchOutcome::UnknownSpace
    );
}
