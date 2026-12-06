//! Monocle's target rule (ADR-0023 2026-12-06 Amendment §2) and the direct
//! target handoff (§3), tested as external behavior of the Known Space.

use super::support::{live, state};
use crate::{
    KnownSpaces, MaximizeLayer, MonocleDecision, MonocleFocusFact, Rect, SpaceId, WindowId,
    monocle_decision,
};

fn two_window_spaces(space: SpaceId) -> KnownSpaces {
    let mut spaces = state(space);
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true)],
        Rect::default(),
        crate::FocusOwner::None,
    );
    spaces
}

fn maximized_target(spaces: &KnownSpaces, space: SpaceId) -> Option<WindowId> {
    spaces.maximize_for_space(space).map(|state| state.target)
}

#[test]
fn monocle_target_rule_covers_every_branch() {
    let tiled = WindowId(1);
    let target_other = WindowId(2);
    // Focus is this Space's tiling window: maximize it, or keep it as is.
    assert_eq!(
        monocle_decision(true, Some(target_other), MonocleFocusFact::Tiled(tiled)),
        MonocleDecision::Maximize(tiled)
    );
    assert_eq!(
        monocle_decision(true, Some(tiled), MonocleFocusFact::Tiled(tiled)),
        MonocleDecision::Keep
    );
    // A floating or unmanaged standard window is never maximized: the active
    // maximize is restored instead.
    assert_eq!(
        monocle_decision(true, Some(tiled), MonocleFocusFact::Displaced),
        MonocleDecision::Restore
    );
    assert_eq!(
        monocle_decision(true, None, MonocleFocusFact::Displaced),
        MonocleDecision::Keep
    );
    // Sheets, dialogs, panels, menus and tooltips leave the layout alone, and
    // so do another Space's window and an unreadable focus fact.
    assert_eq!(
        monocle_decision(true, Some(tiled), MonocleFocusFact::NonStandard),
        MonocleDecision::Keep
    );
    assert_eq!(
        monocle_decision(true, Some(tiled), MonocleFocusFact::OtherSpace),
        MonocleDecision::Keep
    );
    assert_eq!(
        monocle_decision(true, Some(tiled), MonocleFocusFact::Unknown),
        MonocleDecision::Keep
    );
    // The mode itself is off: nothing evaluates.
    assert_eq!(
        monocle_decision(false, Some(tiled), MonocleFocusFact::Tiled(tiled)),
        MonocleDecision::Off
    );
}

#[test]
fn the_monocle_flag_is_per_space_and_cleared_globally() {
    let mut spaces = two_window_spaces(SpaceId(1));
    spaces.ensure_space(SpaceId(2));
    assert!(!spaces.is_monocle_in_space(SpaceId(1)));
    spaces.set_monocle_in_space(SpaceId(1), true);
    assert!(spaces.is_monocle_in_space(SpaceId(1)));
    assert!(
        !spaces.is_monocle_in_space(SpaceId(2)),
        "one Space focusing does not put another Space in Monocle"
    );
    // A press in Space 2 toggles Space 2 only.
    spaces.set_monocle_in_space(SpaceId(2), true);
    assert!(spaces.is_monocle_in_space(SpaceId(1)) && spaces.is_monocle_in_space(SpaceId(2)));
    spaces.clear_all_monocle();
    assert!(!spaces.is_monocle_in_space(SpaceId(1)) && !spaces.is_monocle_in_space(SpaceId(2)));
    assert!(
        !spaces.is_monocle_in_space(SpaceId(9)),
        "an unknown Space is never in Monocle, and setting the flag never creates one"
    );
    spaces.set_monocle_in_space(SpaceId(9), true);
    assert!(!spaces.is_monocle_in_space(SpaceId(9)));
}

#[test]
fn retargeting_a_maximize_moves_the_target_and_only_edits_the_parked_set() {
    let mut spaces = two_window_spaces(SpaceId(1));
    let first_return = Rect::new(0.0, 0.0, 500.0, 800.0);
    let mut parked = std::collections::BTreeMap::new();
    parked.insert(WindowId(2), Rect::new(500.0, 0.0, 500.0, 800.0));
    assert!(
        spaces
            .start_maximize(WindowId(1), first_return, parked)
            .is_some()
    );
    assert_eq!(maximized_target(&spaces, SpaceId(1)), Some(WindowId(1)));

    let second_return = Rect::new(500.0, 0.0, 500.0, 800.0);
    let handed = spaces
        .retarget_maximize_in_space(
            SpaceId(1),
            WindowId(2),
            second_return,
            Some((WindowId(1), first_return)),
        )
        .expect("an active maximize hands over to another tiling window");

    assert_eq!(handed.target, WindowId(2));
    assert_eq!(handed.layer, MaximizeLayer::Tiling);
    assert_eq!(handed.target_return_frame, second_return);
    assert_eq!(
        handed
            .parked_return_frames
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        vec![WindowId(1)],
        "the outgoing target joins the parked set and the incoming one leaves it"
    );
    assert_eq!(
        handed.parked_return_frames.get(&WindowId(1)),
        Some(&first_return)
    );
    assert_eq!(maximized_target(&spaces, SpaceId(1)), Some(WindowId(2)));

    // Only a tiling window can take over, and only an active maximize can hand
    // over at all.
    assert!(
        spaces
            .retarget_maximize_in_space(SpaceId(1), WindowId(2), second_return, None)
            .is_none(),
        "a handoff never targets the window that already holds the frame"
    );
    spaces.stop_maximize_in_space(SpaceId(1));
    assert!(
        spaces
            .retarget_maximize_in_space(SpaceId(1), WindowId(1), first_return, None)
            .is_none(),
        "there is no maximize to hand over"
    );
}
