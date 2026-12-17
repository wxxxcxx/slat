//! Monocle's target rule (ADR-0023 2026-12-06 Amendment §2) and the direct
//! target handoff (§3), tested as external behavior of the Known Space.

use super::support::{live, state};
use crate::{
    KnownSpaces, LogicalWindowId, MaximizeLayer, MonocleDecision, MonocleFocusFact, Rect, SpaceId,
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

fn maximized_target(spaces: &KnownSpaces, space: SpaceId) -> Option<LogicalWindowId> {
    spaces.maximize_for_space(space).map(|state| state.target)
}

#[test]
fn monocle_target_rule_covers_every_branch() {
    let tiled = LogicalWindowId(1);
    let target_other = LogicalWindowId(2);
    // Focus is this Space's tiling window: maximize it, or keep it as is.
    assert_eq!(
        monocle_decision(true, Some(target_other), MonocleFocusFact::Tiled(tiled)),
        MonocleDecision::Maximize(tiled)
    );
    assert_eq!(
        monocle_decision(true, Some(tiled), MonocleFocusFact::Tiled(tiled)),
        MonocleDecision::Keep
    );
    // A standard window outside the Window Chain (Floating Layer or unmanaged
    // standard) is a target too: it is maximized instead of restoring.
    assert_eq!(
        monocle_decision(
            true,
            Some(tiled),
            MonocleFocusFact::FloatingStandard(target_other)
        ),
        MonocleDecision::Maximize(target_other)
    );
    assert_eq!(
        monocle_decision(
            true,
            Some(target_other),
            MonocleFocusFact::FloatingStandard(target_other)
        ),
        MonocleDecision::Keep
    );
    // A standard window with no usable frame has no target: the active
    // maximize is restored and the mode stays on.
    assert_eq!(
        monocle_decision(true, Some(tiled), MonocleFocusFact::Unmaximizable),
        MonocleDecision::Restore
    );
    assert_eq!(
        monocle_decision(true, None, MonocleFocusFact::Unmaximizable),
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
    parked.insert(LogicalWindowId(2), Rect::new(500.0, 0.0, 500.0, 800.0));
    assert!(
        spaces
            .start_maximize(LogicalWindowId(1), first_return, parked)
            .is_some()
    );
    assert_eq!(
        maximized_target(&spaces, SpaceId(1)),
        Some(LogicalWindowId(1))
    );

    let second_return = Rect::new(500.0, 0.0, 500.0, 800.0);
    let handed = spaces
        .retarget_maximize_in_space(
            SpaceId(1),
            LogicalWindowId(2),
            second_return,
            Some((LogicalWindowId(1), first_return)),
        )
        .expect("an active maximize hands over to another tiling window");

    assert_eq!(handed.target, LogicalWindowId(2));
    assert_eq!(handed.layer, MaximizeLayer::Tiling);
    assert_eq!(handed.target_return_frame, second_return);
    assert_eq!(
        handed
            .parked_return_frames
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        vec![LogicalWindowId(1)],
        "the outgoing target joins the parked set and the incoming one leaves it"
    );
    assert_eq!(
        handed.parked_return_frames.get(&LogicalWindowId(1)),
        Some(&first_return)
    );
    assert_eq!(
        maximized_target(&spaces, SpaceId(1)),
        Some(LogicalWindowId(2))
    );

    // Only a standard window can take over, and only an active maximize can
    // hand over at all.
    assert!(
        spaces
            .retarget_maximize_in_space(SpaceId(1), LogicalWindowId(2), second_return, None)
            .is_none(),
        "a handoff never targets the window that already holds the frame"
    );
    spaces.stop_maximize_in_space(SpaceId(1));
    assert!(
        spaces
            .retarget_maximize_in_space(SpaceId(1), LogicalWindowId(1), first_return, None)
            .is_none(),
        "there is no maximize to hand over"
    );
}

#[test]
fn a_handoff_to_a_floating_standard_window_switches_the_layer_and_back() {
    let mut spaces = two_window_spaces(SpaceId(1));
    spaces.add_floating_window(LogicalWindowId(3));
    let tiled_return = Rect::new(0.0, 0.0, 500.0, 800.0);
    spaces
        .start_maximize(LogicalWindowId(1), tiled_return, Default::default())
        .expect("a tiling window starts the mode");
    let floating_return = Rect::new(120.0, 80.0, 320.0, 240.0);

    let handed = spaces
        .retarget_maximize_in_space(
            SpaceId(1),
            LogicalWindowId(3),
            floating_return,
            Some((LogicalWindowId(1), tiled_return)),
        )
        .expect("a Floating Layer standard window can take over");

    assert_eq!(handed.target, LogicalWindowId(3));
    assert_eq!(
        handed.layer,
        MaximizeLayer::Floating,
        "the target's durable layer decides how exit restores it"
    );
    assert_eq!(handed.target_return_frame, floating_return);
    assert_eq!(
        handed.parked_return_frames.get(&LogicalWindowId(1)),
        Some(&tiled_return),
        "the outgoing tiling target joins the parked set"
    );

    // Handing back to the Window Chain target returns the record to Tiling.
    let handed_back = spaces
        .retarget_maximize_in_space(
            SpaceId(1),
            LogicalWindowId(1),
            tiled_return,
            Some((LogicalWindowId(3), floating_return)),
        )
        .expect("the chain target can take over again");
    assert_eq!(handed_back.layer, MaximizeLayer::Tiling);
    assert_eq!(
        handed_back.parked_return_frames.get(&LogicalWindowId(3)),
        Some(&floating_return)
    );

    let exit = spaces.stop_maximize_in_space(SpaceId(1)).unwrap();
    assert_eq!(exit.layer, MaximizeLayer::Tiling);
}

#[test]
fn a_floating_target_keeps_its_layer_on_entry_and_exit() {
    let mut spaces = two_window_spaces(SpaceId(1));
    spaces.add_floating_window(LogicalWindowId(3));
    let floating_return = Rect::new(120.0, 80.0, 320.0, 240.0);
    let state = spaces
        .start_maximize(LogicalWindowId(3), floating_return, Default::default())
        .expect("a floating standard window starts the mode");
    assert_eq!(state.layer, MaximizeLayer::Floating);

    let exit = spaces.stop_maximize_in_space(SpaceId(1)).unwrap();
    assert_eq!(exit.target, LogicalWindowId(3));
    assert_eq!(exit.layer, MaximizeLayer::Floating);
    assert_eq!(exit.target_return_frame, floating_return);
    assert!(
        spaces
            .floating_layer_for_space(SpaceId(1))
            .is_some_and(|layer| layer.contains(LogicalWindowId(3))),
        "the durable Floating Layer membership never moves to the chain"
    );
}
