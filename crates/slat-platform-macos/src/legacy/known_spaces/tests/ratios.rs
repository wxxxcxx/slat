use super::support::{assert_ratio, focus_command, live, replace_profile, state};
use crate::legacy::{
    FocusOwner, KnownSpaces, LayoutConfig, LayoutRatioAction, LogicalWindowId, RATIO_SHARE_MAX,
    RATIO_SHARE_MIN, Rect, SlotProfileEditOutcome, SpaceId,
};

#[test]
fn profile_ratio_edits_reject_invalid_values_without_mutating_profile() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    let original = crate::legacy::SlotProfile::from_ratios(vec![0.2, 0.3]).unwrap();
    spaces.set_slot_profile(SpaceId(1), original.clone());

    for ratio in [0.0, 1.0, -0.1, f64::NAN, f64::INFINITY] {
        assert_eq!(
            spaces.set_current_slot_ratio(1, ratio),
            SlotProfileEditOutcome::InvalidRatio
        );
        assert_eq!(spaces.current_view().unwrap().slot_profile(), &original);
    }

    assert_eq!(
        spaces.set_current_slot_ratio(1, 0.75),
        SlotProfileEditOutcome::Applied
    );
    assert_eq!(
        spaces.current_view().unwrap().slot_profile().ratios(),
        &[0.2, 0.75]
    );
    assert_eq!(
        spaces.set_current_slot_ratio(9, 0.5),
        SlotProfileEditOutcome::InvalidSlot
    );
    assert_eq!(
        spaces.set_current_slot_ratio(0, f64::NAN),
        SlotProfileEditOutcome::InvalidRatio,
        "ratio validation must win before an otherwise invalid slot changes state"
    );
}

#[test]
fn ratio_cycle_uses_the_focused_windows_own_share_on_either_side() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    let _ = focus_command(&mut spaces, crate::legacy::FocusCommand::First, &mut focus);
    replace_profile(&mut spaces, vec![0.5, 0.4]);

    assert_eq!(
        spaces.adjust_focused_layout_ratio(LayoutRatioAction::Cycle, focus),
        SlotProfileEditOutcome::Applied
    );
    assert_ratio(
        spaces.current_view().unwrap().slot_profile().ratio(0),
        crate::legacy::DEFAULT_RATIO_PRESETS[4],
    );

    let _ = focus_command(&mut spaces, crate::legacy::FocusCommand::Last, &mut focus);
    assert_eq!(focus, FocusOwner::Tiling(LogicalWindowId(3)));
    assert_eq!(
        spaces.adjust_focused_layout_ratio(LayoutRatioAction::Cycle, focus),
        SlotProfileEditOutcome::Applied
    );
    // Slot 1 ratio 0.4 -> focused share 0.6 -> next preset 0.618.
    assert_ratio(
        spaces.current_view().unwrap().slot_profile().ratio(1),
        1.0 - crate::legacy::DEFAULT_RATIO_PRESETS[4],
    );

    assert_eq!(
        spaces.adjust_focused_layout_ratio(LayoutRatioAction::Cycle, focus),
        SlotProfileEditOutcome::Applied
    );
    assert_ratio(
        spaces.current_view().unwrap().slot_profile().ratio(1),
        1.0 - crate::legacy::DEFAULT_RATIO_PRESETS[5],
    );
}

#[test]
fn a_middle_window_targets_its_own_split_not_the_outer_one() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    let _ = focus_command(&mut spaces, crate::legacy::FocusCommand::First, &mut focus);
    let _ = focus_command(&mut spaces, crate::legacy::FocusCommand::Next, &mut focus);
    assert_eq!(focus, FocusOwner::Tiling(LogicalWindowId(2)));
    replace_profile(&mut spaces, vec![0.5, 0.5]);

    assert_eq!(
        spaces.adjust_focused_layout_ratio(LayoutRatioAction::Cycle, focus),
        SlotProfileEditOutcome::Applied
    );
    let profile = spaces.current_view().unwrap().slot_profile().clone();
    assert_ratio(profile.ratio(0), 0.5);
    assert_ratio(profile.ratio(1), crate::legacy::DEFAULT_RATIO_PRESETS[4]);
}

#[test]
fn ratio_cycle_skips_to_the_next_strictly_larger_preset_and_wraps() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    let _ = focus_command(&mut spaces, crate::legacy::FocusCommand::First, &mut focus);

    replace_profile(&mut spaces, vec![0.382]);
    assert_eq!(
        spaces.adjust_focused_layout_ratio(LayoutRatioAction::Cycle, focus),
        SlotProfileEditOutcome::Applied
    );
    assert_ratio(spaces.current_view().unwrap().slot_profile().ratio(0), 0.5);

    replace_profile(&mut spaces, vec![0.05]);
    assert_eq!(
        spaces.adjust_focused_layout_ratio(LayoutRatioAction::Cycle, focus),
        SlotProfileEditOutcome::Applied
    );
    assert_ratio(
        spaces.current_view().unwrap().slot_profile().ratio(0),
        crate::legacy::DEFAULT_RATIO_PRESETS[0],
    );

    replace_profile(&mut spaces, vec![0.9]);
    assert_eq!(
        spaces.adjust_focused_layout_ratio(LayoutRatioAction::Cycle, focus),
        SlotProfileEditOutcome::Applied
    );
    assert_ratio(
        spaces.current_view().unwrap().slot_profile().ratio(0),
        crate::legacy::DEFAULT_RATIO_PRESETS[0],
    );
}

#[test]
fn ratio_grow_and_shrink_step_the_focused_share_and_clamp() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    let _ = focus_command(&mut spaces, crate::legacy::FocusCommand::First, &mut focus);
    replace_profile(&mut spaces, vec![0.5]);

    assert_eq!(
        spaces.adjust_focused_layout_ratio(LayoutRatioAction::Grow, focus),
        SlotProfileEditOutcome::Applied
    );
    assert_ratio(spaces.current_view().unwrap().slot_profile().ratio(0), 0.55);
    assert_eq!(
        spaces.adjust_focused_layout_ratio(LayoutRatioAction::Shrink, focus),
        SlotProfileEditOutcome::Applied
    );
    assert_ratio(spaces.current_view().unwrap().slot_profile().ratio(0), 0.5);

    replace_profile(&mut spaces, vec![0.88]);
    spaces.adjust_focused_layout_ratio(LayoutRatioAction::Grow, focus);
    assert_ratio(
        spaces.current_view().unwrap().slot_profile().ratio(0),
        RATIO_SHARE_MAX,
    );
    assert_eq!(
        spaces.adjust_focused_layout_ratio(LayoutRatioAction::Grow, focus),
        SlotProfileEditOutcome::Applied
    );
    assert_ratio(
        spaces.current_view().unwrap().slot_profile().ratio(0),
        RATIO_SHARE_MAX,
    );

    replace_profile(&mut spaces, vec![0.12]);
    spaces.adjust_focused_layout_ratio(LayoutRatioAction::Shrink, focus);
    assert_ratio(
        spaces.current_view().unwrap().slot_profile().ratio(0),
        RATIO_SHARE_MIN,
    );
    assert_eq!(
        spaces.adjust_focused_layout_ratio(LayoutRatioAction::Shrink, focus),
        SlotProfileEditOutcome::Applied
    );
    assert_ratio(
        spaces.current_view().unwrap().slot_profile().ratio(0),
        RATIO_SHARE_MIN,
    );
}

#[test]
fn ratio_steps_invert_for_the_last_window_in_the_chain() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    let _ = focus_command(&mut spaces, crate::legacy::FocusCommand::Last, &mut focus);
    replace_profile(&mut spaces, vec![0.5, 0.7]);

    spaces.adjust_focused_layout_ratio(LayoutRatioAction::Grow, focus);
    // Slot 1 ratio 0.7 -> focused share 0.3 -> 0.35 -> stored 0.65.
    assert_ratio(spaces.current_view().unwrap().slot_profile().ratio(1), 0.65);

    spaces.adjust_focused_layout_ratio(LayoutRatioAction::Shrink, focus);
    // Shrinking the same share returns it to the original stored ratio.
    assert_ratio(spaces.current_view().unwrap().slot_profile().ratio(1), 0.7);
}

#[test]
fn ratio_shortcuts_are_no_ops_without_a_tiled_neighbour() {
    let mut empty = state(SpaceId(1));
    let _focus = FocusOwner::None;
    assert_eq!(
        empty.adjust_focused_layout_ratio(LayoutRatioAction::Cycle, FocusOwner::None),
        SlotProfileEditOutcome::NoFocusedTilingWindow
    );

    let mut single = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    single.reconcile_live_windows(&[live(1, true)], Rect::default(), focus);
    focus = FocusOwner::Tiling(LogicalWindowId(1));
    let before = single.current_view().unwrap().slot_profile().clone();
    assert_eq!(
        single.adjust_focused_layout_ratio(LayoutRatioAction::Grow, focus),
        SlotProfileEditOutcome::NoRatioNeighbour
    );
    assert_eq!(single.current_view().unwrap().slot_profile(), &before);

    let mut floating = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    floating.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    focus = FocusOwner::Floating(LogicalWindowId(1));
    assert!(focus.is_floating());

    let before = floating.current_view().unwrap().slot_profile().clone();
    assert_eq!(
        floating.adjust_focused_layout_ratio(LayoutRatioAction::Shrink, FocusOwner::None),
        SlotProfileEditOutcome::NoFocusedTilingWindow
    );
    assert_eq!(floating.current_view().unwrap().slot_profile(), &before);

    let mut no_space = KnownSpaces::new(LayoutConfig::default());
    assert_eq!(
        no_space.adjust_focused_layout_ratio(LayoutRatioAction::Cycle, FocusOwner::None),
        SlotProfileEditOutcome::NoActiveSpace
    );
}

#[test]
fn a_ratio_shortcut_invalidates_the_reset_undo_snapshot() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    focus = FocusOwner::Tiling(LogicalWindowId(1));
    assert_eq!(
        spaces.reset_current_slot_profile(),
        SlotProfileEditOutcome::Applied
    );
    assert_eq!(
        spaces.adjust_focused_layout_ratio(LayoutRatioAction::Grow, focus),
        SlotProfileEditOutcome::Applied
    );
    assert_eq!(
        spaces.undo_current_slot_profile_reset(),
        SlotProfileEditOutcome::NoResetSnapshot
    );
}

#[test]
fn the_focused_share_reads_back_what_the_shortcut_just_wrote() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    let _ = focus_command(&mut spaces, crate::legacy::FocusCommand::First, &mut focus);
    replace_profile(&mut spaces, vec![0.5]);

    assert_eq!(
        spaces.adjust_focused_layout_ratio(LayoutRatioAction::Cycle, focus),
        SlotProfileEditOutcome::Applied
    );
    assert_ratio(
        spaces
            .focused_layout_share(focus)
            .expect("a tiled focus with a split neighbour has a share"),
        crate::legacy::DEFAULT_RATIO_PRESETS[4],
    );

    // The second child owns the complement: the stored ratio is the first
    // child's, the share a user reads is the focused window's own.
    let _ = focus_command(&mut spaces, crate::legacy::FocusCommand::Last, &mut focus);
    assert_eq!(focus, FocusOwner::Tiling(LogicalWindowId(2)));
    let stored = spaces.current_view().unwrap().slot_profile().ratio(0);
    assert_ratio(
        spaces
            .focused_layout_share(focus)
            .expect("second child reads"),
        1.0 - stored,
    );

    assert_eq!(
        spaces.focused_layout_share(FocusOwner::None),
        None,
        "no tiled focus means no share to name"
    );
}
