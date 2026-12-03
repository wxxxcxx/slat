use super::support::{live, state};
use crate::{FocusOwner, KnownSpaceSwitchOutcome, Rect, SpaceId, WindowClass, WindowId};

#[test]
fn chain_and_profile_are_the_only_tiling_state() {
    let mut spaces = state(SpaceId(1));
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default());
    let view = spaces.current_view().unwrap();
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(1), WindowId(2)]
    );
    assert_eq!(view.focus_owner(), FocusOwner::Tiling(WindowId(2)));
    assert_eq!(view.slot_profile().ratio(0), crate::DEFAULT_SLOT_RATIO);
    assert_eq!(
        view.spine_tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)]
    );
}

#[test]
fn new_windows_insert_after_focus_and_batch_order_is_stable() {
    let mut spaces = state(SpaceId(1));
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default());
    spaces.set_focused_window(Some(WindowId(1)));
    spaces.reconcile_live_windows(&[live(3, true), live(4, true)], Rect::default());
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![WindowId(1), WindowId(3), WindowId(4), WindowId(2),]
    );
    assert_eq!(spaces.focused_window_id(), Some(WindowId(4)));
}

#[test]
fn returning_window_restores_its_previous_slot_and_gets_focus() {
    let mut spaces = state(SpaceId(1));
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
    );
    spaces.set_focused_window(Some(WindowId(2)));
    spaces.remove_window(WindowId(2));

    spaces.reconcile_live_windows(&[live(2, true)], Rect::default());

    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![WindowId(1), WindowId(2), WindowId(3)]
    );
    assert_eq!(spaces.focused_window_id(), Some(WindowId(2)));
}

#[test]
fn returning_window_appends_when_its_previous_slot_is_gone() {
    let mut spaces = state(SpaceId(1));
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true), live(4, true)],
        Rect::default(),
    );
    spaces.remove_window(WindowId(3));
    spaces.remove_window(WindowId(2));
    spaces.remove_window(WindowId(4));

    spaces.reconcile_live_windows(&[live(3, true)], Rect::default());

    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![WindowId(1), WindowId(3)]
    );
    assert_eq!(spaces.focused_window_id(), Some(WindowId(3)));
}

#[test]
fn multiple_returning_windows_restore_in_stable_first_seen_order() {
    let mut spaces = state(SpaceId(1));
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true), live(4, true)],
        Rect::default(),
    );
    spaces.remove_window(WindowId(3));
    spaces.remove_window(WindowId(2));

    spaces.reconcile_live_windows(
        &[live(1, true), live(4, true), live(3, true), live(2, true)],
        Rect::default(),
    );

    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![WindowId(1), WindowId(2), WindowId(3), WindowId(4)]
    );
    assert_eq!(spaces.focused_window_id(), Some(WindowId(3)));
}

#[test]
fn returning_windows_restore_by_slot_after_the_chain_was_reordered() {
    let mut spaces = state(SpaceId(1));
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
    );
    assert!(spaces.swap_windows(WindowId(1), WindowId(2)));
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![WindowId(2), WindowId(1), WindowId(3)]
    );
    assert!(spaces.remove_windows_from_space(SpaceId(1), &[WindowId(2), WindowId(1)]));

    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default());

    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![WindowId(2), WindowId(1), WindowId(3)]
    );
}

#[test]
fn returning_window_slot_memory_is_scoped_to_its_known_space() {
    let mut spaces = state(SpaceId(1));
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
    );
    spaces.remove_window(WindowId(2));

    spaces.ensure_space(SpaceId(2));
    spaces.switch_space(SpaceId(2));
    spaces.reconcile_live_windows(&[live(4, true), live(5, true)], Rect::default());
    spaces.reconcile_live_windows(&[live(2, true)], Rect::default());
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![WindowId(4), WindowId(5), WindowId(2)],
        "Space 2 must not reuse Space 1's remembered slot"
    );

    spaces.switch_space(SpaceId(1));
    spaces.reconcile_live_windows(
        &[live(1, true), live(3, true), live(2, true)],
        Rect::default(),
    );
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![WindowId(1), WindowId(2), WindowId(3)]
    );
}

#[test]
fn focus_after_removal_prefers_successor_then_predecessor_then_floating() {
    let mut spaces = state(SpaceId(1));
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
    );
    spaces.add_floating_window(WindowId(4));

    spaces.set_focused_window(Some(WindowId(2)));
    spaces.remove_window(WindowId(2));
    assert_eq!(spaces.focus_owner(), FocusOwner::Tiling(WindowId(3)));

    spaces.set_focused_window(Some(WindowId(3)));
    spaces.remove_window(WindowId(3));
    assert_eq!(spaces.focus_owner(), FocusOwner::Tiling(WindowId(1)));

    spaces.remove_window(WindowId(1));
    assert_eq!(spaces.focus_owner(), FocusOwner::Floating(WindowId(4)));

    spaces.remove_window(WindowId(4));
    assert_eq!(spaces.focus_owner(), FocusOwner::None);
}

#[test]
fn non_whitelisted_windows_do_not_enter_the_chain() {
    let mut spaces = state(SpaceId(1));
    assert_eq!(
        spaces
            .reconcile_live_windows(&[live(1, false)], Rect::default())
            .first()
            .and_then(|outcome| outcome.class),
        Some(WindowClass::Floating)
    );
    assert!(spaces.current_view().unwrap().window_chain().is_empty());
}

#[test]
fn container_swap_keeps_groups_contiguous_in_slot_order() {
    let mut spaces = state(SpaceId(1));
    spaces.reconcile_live_windows(
        &[
            live(1, true),
            live(2, true),
            live(3, true),
            live(4, true),
            live(5, true),
        ],
        Rect::default(),
    );
    let outcome = spaces.swap_containers(
        crate::ContainerId::tiling(crate::spine_leaf_id(0)),
        crate::ContainerId::tiling(crate::spine_split_id(1)),
    );
    assert!(matches!(
        outcome,
        crate::ContainerSwapOutcome::Swapped { .. }
    ));
    assert_eq!(
        spaces.current_view().unwrap().window_chain().window_ids(),
        vec![
            WindowId(2),
            WindowId(3),
            WindowId(4),
            WindowId(5),
            WindowId(1)
        ]
    );
    assert!(matches!(
        spaces.swap_containers(
            crate::ContainerId::tiling(crate::spine_split_id(0)),
            crate::ContainerId::tiling(crate::spine_split_id(1)),
        ),
        crate::ContainerSwapOutcome::Rejected(crate::ContainerSwapRejection::OverlappingSubtrees)
    ));
}

#[test]
fn profiles_are_per_space_and_removal_does_not_shorten_them() {
    let mut spaces = state(SpaceId(1));
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
    );
    let profile = crate::SlotProfile::from_ratios(vec![0.2, 0.3]).unwrap();
    spaces.set_slot_profile(SpaceId(1), profile.clone());
    spaces.ensure_space(SpaceId(2));
    spaces.switch_space(SpaceId(2));
    assert_eq!(
        spaces.current_view().unwrap().slot_profile().ratios(),
        &[] as &[f64]
    );
    spaces.switch_space(SpaceId(1));
    spaces.remove_window(WindowId(2));
    assert_eq!(spaces.slot_profile_for_space(SpaceId(1)), Some(&profile));
    assert_eq!(spaces.known_spaces(), vec![SpaceId(1), SpaceId(2)]);
    assert_eq!(
        spaces.switch_space(SpaceId(99)),
        KnownSpaceSwitchOutcome::UnknownSpace
    );
}
