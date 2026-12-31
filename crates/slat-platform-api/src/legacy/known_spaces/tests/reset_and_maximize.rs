use super::support::{live, state};
use crate::legacy::{
    FocusOwner, LogicalWindowId, MaximizeLayer, Rect, SlotProfileEditOutcome, SpaceId,
};

#[test]
fn reset_snapshots_the_complete_current_profile_and_undo_is_one_shot() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    let one = crate::legacy::SlotProfile::from_ratios(vec![0.2, 0.3]).unwrap();
    spaces.set_slot_profile(SpaceId(1), one.clone());

    spaces.ensure_space(SpaceId(2));
    spaces.switch_space(SpaceId(2));
    spaces.reconcile_live_windows(&[live(4, true), live(5, true)], Rect::default(), focus);
    let two = crate::legacy::SlotProfile::from_ratios(vec![0.7]).unwrap();
    spaces.set_slot_profile(SpaceId(2), two.clone());
    spaces.switch_space(SpaceId(1));

    assert_eq!(
        spaces.reset_current_slot_profile(),
        SlotProfileEditOutcome::Applied
    );
    assert_eq!(
        spaces.current_view().unwrap().slot_profile().ratios(),
        &[
            crate::legacy::DEFAULT_SLOT_RATIO,
            crate::legacy::DEFAULT_SLOT_RATIO
        ]
    );
    assert_eq!(
        spaces.undo_current_slot_profile_reset(),
        SlotProfileEditOutcome::Applied
    );
    assert_eq!(spaces.current_view().unwrap().slot_profile(), &one);
    assert_eq!(
        spaces.undo_current_slot_profile_reset(),
        SlotProfileEditOutcome::NoResetSnapshot
    );
    assert_eq!(
        spaces.slot_profile_for_space(SpaceId(2)),
        Some(&two),
        "reset/undo in the current Space must not touch another Space"
    );
}

#[test]
fn reset_defaults_every_stored_slot_without_shrinking_the_profile() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    spaces.set_slot_profile(
        SpaceId(1),
        crate::legacy::SlotProfile::from_ratios(vec![0.2, 0.3, 0.4]).unwrap(),
    );

    assert_eq!(
        spaces.reset_current_slot_profile(),
        SlotProfileEditOutcome::Applied
    );
    assert_eq!(
        spaces.current_view().unwrap().slot_profile().ratios(),
        &[crate::legacy::DEFAULT_SLOT_RATIO; 3]
    );
    spaces.undo_current_slot_profile_reset();
    assert_eq!(
        spaces.current_view().unwrap().slot_profile().ratios(),
        &[0.2, 0.3, 0.4]
    );
}

#[test]
fn successful_profile_edits_clear_undo_but_chain_edits_do_not() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    let original = crate::legacy::SlotProfile::from_ratios(vec![0.2, 0.3]).unwrap();
    spaces.set_slot_profile(SpaceId(1), original.clone());

    assert_eq!(
        spaces.reset_current_slot_profile(),
        SlotProfileEditOutcome::Applied
    );
    assert!(spaces.swap_windows(LogicalWindowId(1), LogicalWindowId(2)));
    assert_eq!(
        spaces.undo_current_slot_profile_reset(),
        SlotProfileEditOutcome::Applied,
        "swap does not modify profile and must leave the reset snapshot intact"
    );
    assert_eq!(spaces.current_view().unwrap().slot_profile(), &original);

    assert_eq!(
        spaces.reset_current_slot_profile(),
        SlotProfileEditOutcome::Applied
    );
    assert_eq!(spaces.insert_window(LogicalWindowId(3), 0), Ok(0));
    assert_eq!(
        spaces.undo_current_slot_profile_reset(),
        SlotProfileEditOutcome::Applied,
        "insert does not modify profile and must leave the reset snapshot intact"
    );
    assert_eq!(spaces.current_view().unwrap().slot_profile(), &original);

    assert_eq!(
        spaces.reset_current_slot_profile(),
        SlotProfileEditOutcome::Applied
    );
    spaces.remove_window(LogicalWindowId(2));
    assert_eq!(
        spaces.undo_current_slot_profile_reset(),
        SlotProfileEditOutcome::Applied,
        "window membership changes do not modify profile and must remain undoable"
    );
    assert_eq!(spaces.current_view().unwrap().slot_profile(), &original);

    assert_eq!(
        spaces.reset_current_slot_profile(),
        SlotProfileEditOutcome::Applied
    );
    spaces.adjust_ratio(
        crate::legacy::spine_split_id(0),
        0,
        0.1,
        crate::legacy::Size::default(),
        Rect::new(0.0, 0.0, 1000.0, 800.0),
    );
    assert_eq!(
        spaces.undo_current_slot_profile_reset(),
        SlotProfileEditOutcome::NoResetSnapshot,
        "a successful handle edit invalidates the undo snapshot"
    );

    assert_eq!(
        spaces.reset_current_slot_profile(),
        SlotProfileEditOutcome::Applied
    );
    assert_eq!(
        spaces.set_current_slot_ratio(0, 0.55),
        SlotProfileEditOutcome::Applied
    );
    assert_eq!(
        spaces.undo_current_slot_profile_reset(),
        SlotProfileEditOutcome::NoResetSnapshot,
        "a successful profile set invalidates the undo snapshot"
    );

    assert_eq!(
        spaces.reset_current_slot_profile(),
        SlotProfileEditOutcome::Applied
    );
    let unchanged = spaces.current_view().unwrap().slot_profile().ratio(0);
    assert_eq!(
        spaces.set_current_slot_ratio(0, unchanged),
        SlotProfileEditOutcome::Applied
    );
    assert_eq!(
        spaces.undo_current_slot_profile_reset(),
        SlotProfileEditOutcome::NoResetSnapshot,
        "a successful profile command invalidates undo even when the ratio is unchanged"
    );
}

#[test]
fn handle_edits_preserve_profile_entries_beyond_the_current_chain() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    spaces.set_slot_profile(
        SpaceId(1),
        crate::legacy::SlotProfile::from_ratios(vec![0.2, 0.3, 0.4]).unwrap(),
    );
    spaces.remove_window(LogicalWindowId(3));

    spaces.adjust_ratio(
        crate::legacy::spine_split_id(0),
        0,
        0.1,
        crate::legacy::Size::default(),
        Rect::new(0.0, 0.0, 1000.0, 800.0),
    );

    let ratios = spaces.current_view().unwrap().slot_profile().ratios();
    assert_eq!(ratios.len(), 3);
    assert!((ratios[0] - 0.3).abs() < 1e-12);
    assert_eq!(&ratios[1..], &[0.3, 0.4]);
}

#[test]
fn window_minimums_never_become_the_next_handle_drag_baseline() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    spaces.set_slot_profile(
        SpaceId(1),
        crate::legacy::SlotProfile::from_ratios(vec![0.6, 0.5]).unwrap(),
    );

    spaces.adjust_ratio(
        crate::legacy::spine_split_id(0),
        0,
        -0.5,
        crate::legacy::Size::new(900.0, 700.0),
        Rect::new(0.0, 0.0, 1000.0, 800.0),
    );
    assert!((spaces.current_view().unwrap().slot_profile().ratio(0) - 0.1).abs() < 1e-12);

    spaces.adjust_ratio(
        crate::legacy::spine_split_id(0),
        0,
        0.1,
        crate::legacy::Size::new(900.0, 700.0),
        Rect::new(0.0, 0.0, 1000.0, 800.0),
    );
    assert!((spaces.current_view().unwrap().slot_profile().ratio(0) - 0.2).abs() < 1e-12);
}

#[test]
fn maximize_preserves_durable_layout_truth_and_records_proxy_targets() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    spaces.add_floating_window(LogicalWindowId(4));
    spaces.focus_floating_window(LogicalWindowId(4));
    let chain_before = spaces.current_view().unwrap().window_chain().clone();
    let profile_before = spaces.current_view().unwrap().slot_profile().clone();
    let floating_before = spaces.current_view().unwrap().floating_layer().clone();

    let target_return_frame = Rect::new(10.0, 20.0, 300.0, 200.0);
    let parked = std::collections::BTreeMap::from([(
        LogicalWindowId(2),
        Rect::new(40.0, 50.0, 400.0, 300.0),
    )]);
    let state = spaces
        .start_maximize(LogicalWindowId(4), target_return_frame, parked.clone())
        .unwrap();

    assert_eq!(state.target, LogicalWindowId(4));
    assert_eq!(state.layer, MaximizeLayer::Floating);
    assert_eq!(state.target_return_frame, target_return_frame);
    assert_eq!(state.parked_return_frames, parked);
    assert!(spaces.is_maximizing());
    assert_eq!(spaces.maximize_target(), Some(LogicalWindowId(4)));
    assert_eq!(
        spaces.focus_owner(Some(LogicalWindowId(4))),
        FocusOwner::Floating(LogicalWindowId(4))
    );
    let view = spaces.current_view().unwrap();
    assert_eq!(view.window_chain(), &chain_before);
    assert_eq!(view.slot_profile(), &profile_before);
    assert_eq!(view.floating_layer(), &floating_before);
    assert!(view.user_floating().contains(&LogicalWindowId(4)));

    let exit = spaces.stop_maximize_in_space(SpaceId(1)).unwrap();
    assert_eq!(exit.target, LogicalWindowId(4));
    assert_eq!(exit.layer, MaximizeLayer::Floating);
    assert_eq!(exit.target_return_frame, target_return_frame);
    assert_eq!(exit.parked_return_frames, parked);
    assert!(!spaces.is_maximizing());
}

#[test]
fn maximize_can_be_stopped_in_a_named_space_without_switching_the_current_space() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    let parked = std::collections::BTreeMap::from([(
        LogicalWindowId(2),
        Rect::new(40.0, 50.0, 400.0, 300.0),
    )]);
    spaces
        .start_maximize(
            LogicalWindowId(1),
            Rect::new(10.0, 20.0, 300.0, 200.0),
            parked.clone(),
        )
        .unwrap();

    spaces.ensure_space(SpaceId(2));
    spaces.switch_space(SpaceId(2));
    assert!(
        spaces.maximize_for_space(SpaceId(1)).is_some(),
        "Maximize in Space 1 survives an unrelated Space switch"
    );
    assert!(!spaces.is_maximizing(), "Space 2 is not maximizing");

    let exit = spaces.stop_maximize_in_space(SpaceId(1)).unwrap();
    assert_eq!(exit.target, LogicalWindowId(1));
    assert_eq!(exit.parked_return_frames, parked);
    assert!(spaces.maximize_for_space(SpaceId(1)).is_none());
    assert_eq!(spaces.current_space(), Some(SpaceId(2)));
}

#[test]
fn maximize_spaces_reports_exactly_the_spaces_holding_transient_state() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    spaces
        .start_maximize(
            LogicalWindowId(1),
            Rect::new(0.0, 0.0, 300.0, 200.0),
            Default::default(),
        )
        .unwrap();
    assert_eq!(spaces.maximizing_spaces(), vec![SpaceId(1)]);

    spaces.ensure_space(SpaceId(2));
    spaces.switch_space(SpaceId(2));
    assert_eq!(
        spaces.maximizing_spaces(),
        vec![SpaceId(1)],
        "a non-current Space keeps its transient state visible to lifecycle exits"
    );
}
