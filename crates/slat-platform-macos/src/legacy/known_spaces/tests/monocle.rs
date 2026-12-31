//! Per-window Maximize focus response (ADR-0023 2026-12-19 Amendment), tested
//! as external behavior of the Known Space.

use super::support::{live, state};
use crate::legacy::{
    KnownSpaces, LogicalWindowId, MaximizeLayer, MonocleDecision, MonocleFocusFact, Rect, SpaceId,
    monocle_decision,
};

fn two_window_spaces(space: SpaceId) -> KnownSpaces {
    let mut spaces = state(space);
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true)],
        Rect::default(),
        crate::legacy::FocusOwner::None,
    );
    spaces
}

#[test]
fn maximize_focus_rule_covers_every_branch() {
    let target = LogicalWindowId(1);
    let other = LogicalWindowId(2);
    // Without an active maximize nothing auto-maximizes.
    assert_eq!(
        monocle_decision(None, MonocleFocusFact::Tiled(target)),
        MonocleDecision::Keep
    );
    // Focusing the maximized target keeps Maximize active.
    assert_eq!(
        monocle_decision(Some(target), MonocleFocusFact::Tiled(target)),
        MonocleDecision::Keep
    );
    assert_eq!(
        monocle_decision(Some(target), MonocleFocusFact::FloatingStandard(target)),
        MonocleDecision::Keep
    );
    // Focusing another managed window of the same Space restores the layout.
    assert_eq!(
        monocle_decision(Some(target), MonocleFocusFact::Tiled(other)),
        MonocleDecision::Restore
    );
    assert_eq!(
        monocle_decision(Some(target), MonocleFocusFact::FloatingStandard(other)),
        MonocleDecision::Restore
    );
    // A managed window that cannot take a maximize write also ends Maximize.
    assert_eq!(
        monocle_decision(Some(target), MonocleFocusFact::Unmaximizable),
        MonocleDecision::Restore
    );
    // Non-standard, unmanaged, other-Space and unreadable facts freeze the layout.
    for fact in [
        MonocleFocusFact::NonStandard,
        MonocleFocusFact::Unmanaged,
        MonocleFocusFact::OtherSpace,
        MonocleFocusFact::Unknown,
    ] {
        assert_eq!(monocle_decision(Some(target), fact), MonocleDecision::Keep);
    }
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

#[test]
fn forgetting_the_maximize_target_keeps_the_record_until_the_engine_exits() {
    let mut spaces = two_window_spaces(SpaceId(1));
    let mut parked = std::collections::BTreeMap::new();
    parked.insert(LogicalWindowId(2), Rect::new(500.0, 0.0, 500.0, 800.0));
    spaces
        .start_maximize(
            LogicalWindowId(1),
            Rect::new(0.0, 0.0, 500.0, 800.0),
            parked,
        )
        .expect("maximize starts");
    spaces.remove_from_space(SpaceId(1), LogicalWindowId(1));
    let state = spaces
        .maximize_for_space(SpaceId(1))
        .expect("the engine needs the record to restore parked neighbours");
    assert_eq!(state.target, LogicalWindowId(1));
    assert!(state.parked_return_frames.contains_key(&LogicalWindowId(2)));
}
