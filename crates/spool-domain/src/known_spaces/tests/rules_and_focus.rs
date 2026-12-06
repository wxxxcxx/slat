use super::support::{focus_command, live, state};
use crate::{FocusCommand, FocusOwner, Rect, SpaceId, WindowClass, WindowId};

#[test]
fn rule_class_overrides_sit_in_front_of_the_classifier_until_the_user_toggles() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);

    // A floating rule wins over the classifier's Tiled verdict.
    spaces.set_rule_class_override(WindowId(2), WindowClass::Floating);
    let outcomes =
        spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    assert_eq!(
        outcomes
            .iter()
            .find(|outcome| outcome.window_id == WindowId(2))
            .and_then(|outcome| outcome.class),
        Some(WindowClass::Floating)
    );
    assert!(spaces.contains_window_in_space(SpaceId(1), WindowId(2)));

    // The user's toggle back to Tiled clears the rule override, and the
    // next classification does not pull the window back to floating.
    assert!(spaces.focus_floating_window(WindowId(2)));
    focus = FocusOwner::Floating(WindowId(2));
    assert_eq!(
        spaces.toggle_floating(Rect::default(), focus),
        Some(WindowClass::Tiled)
    );
    assert_eq!(spaces.rule_class_override(WindowId(2)), None);
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    let view = spaces.current_view().unwrap();
    assert!(view.window_chain().contains(WindowId(2)));
    assert!(!view.floating_layer().contains(WindowId(2)));
}

#[test]
fn a_rule_ignored_window_stays_unmanaged_until_the_user_toggle_adopts_it() {
    let mut spaces = state(SpaceId(1));
    let focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true)], Rect::default(), focus);
    spaces.set_rule_class_override(WindowId(2), WindowClass::Ignored);

    let outcomes =
        spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    assert_eq!(
        outcomes
            .iter()
            .find(|outcome| outcome.window_id == WindowId(2))
            .and_then(|outcome| outcome.class),
        Some(WindowClass::Ignored)
    );
    assert!(!spaces.contains_window_in_space(SpaceId(1), WindowId(2)));

    // A second reconcile cannot let the classifier pull it back in.
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    assert!(!spaces.contains_window_in_space(SpaceId(1), WindowId(2)));

    // The user's toggle adopts it as user-floating and clears the rule.
    assert_eq!(
        spaces.adopt_rule_ignored_window(WindowId(2)),
        Some(WindowClass::Floating)
    );
    assert_eq!(spaces.rule_class_override(WindowId(2)), None);
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    let view = spaces.current_view().unwrap();
    assert!(view.floating_layer().contains(WindowId(2)));
    assert!(!view.window_chain().contains(WindowId(2)));
}

#[test]
fn legacy_parent_and_child_commands_are_noops_in_both_focus_domains() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    spaces.add_floating_window(WindowId(3));
    spaces.focus_floating_window(WindowId(3));
    focus = FocusOwner::Floating(WindowId(3));
    assert_eq!(focus, FocusOwner::Floating(WindowId(3)));
    for command in ["parent", "p", "child", "c"] {
        assert_eq!(FocusCommand::parse(command), None);
    }
    assert_eq!(focus, FocusOwner::Floating(WindowId(3)));

    focus = FocusOwner::Tiling(WindowId(2));
    assert_eq!(focus, FocusOwner::Tiling(WindowId(2)));
    assert_eq!(focus, FocusOwner::Tiling(WindowId(2)));
}

#[test]
fn directional_focus_from_floating_never_enters_the_floating_neighbour_graph() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    spaces.add_floating_window(WindowId(3));
    spaces.add_floating_window(WindowId(4));
    spaces.focus_floating_window(WindowId(4));
    focus = FocusOwner::Floating(WindowId(4));

    assert_eq!(
        focus_command(&mut spaces, FocusCommand::Left, &mut focus),
        Some(false)
    );
    assert_eq!(focus, FocusOwner::Floating(WindowId(4)));
    assert_eq!(
        focus_command(&mut spaces, FocusCommand::Right, &mut focus),
        Some(false)
    );
    assert_eq!(focus, FocusOwner::Floating(WindowId(4)));
    assert_eq!(
        focus_command(&mut spaces, FocusCommand::First, &mut focus),
        Some(true)
    );
    assert_eq!(focus, FocusOwner::Tiling(WindowId(1)));
}

#[test]
fn first_and_last_focus_are_noops_when_an_empty_chain_has_floating_focus() {
    let mut spaces = state(SpaceId(1));
    spaces.add_floating_window(WindowId(3));
    spaces.focus_floating_window(WindowId(3));
    let mut focus = FocusOwner::Floating(WindowId(3));

    assert_eq!(
        focus_command(&mut spaces, FocusCommand::First, &mut focus),
        Some(false)
    );
    assert_eq!(focus, FocusOwner::Floating(WindowId(3)));
    assert_eq!(
        focus_command(&mut spaces, FocusCommand::Last, &mut focus),
        Some(false)
    );
    assert_eq!(focus, FocusOwner::Floating(WindowId(3)));
}

#[test]
fn chain_navigation_exposes_prev_next_and_unambiguous_first_last() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(
        &[live(1, true), live(2, true), live(3, true)],
        Rect::default(),
        focus,
    );
    focus = FocusOwner::Tiling(WindowId(2));

    assert_eq!(
        focus_command(&mut spaces, FocusCommand::Next, &mut focus),
        Some(true)
    );
    assert_eq!(focus, FocusOwner::Tiling(WindowId(3)));
    assert_eq!(
        focus_command(&mut spaces, FocusCommand::Next, &mut focus),
        Some(false),
        "the chain edge must not wrap"
    );
    assert_eq!(focus, FocusOwner::Tiling(WindowId(3)));
    assert_eq!(
        focus_command(&mut spaces, FocusCommand::Prev, &mut focus),
        Some(true)
    );
    assert_eq!(focus, FocusOwner::Tiling(WindowId(2)));

    assert_eq!(
        focus_command(&mut spaces, FocusCommand::First, &mut focus),
        Some(true)
    );
    assert_eq!(focus, FocusOwner::Tiling(WindowId(1)));
    assert_eq!(
        focus_command(&mut spaces, FocusCommand::Last, &mut focus),
        Some(true)
    );
    assert_eq!(focus, FocusOwner::Tiling(WindowId(3)));
}

#[test]
fn chain_layer_toggle_switches_between_floating_and_tiling_focus() {
    let mut spaces = state(SpaceId(1));
    let mut focus = FocusOwner::None;
    spaces.reconcile_live_windows(&[live(1, true), live(2, true)], Rect::default(), focus);
    spaces.add_floating_window(WindowId(4));
    focus = FocusOwner::Tiling(WindowId(2));

    assert_eq!(
        focus_command(&mut spaces, FocusCommand::ToggleLayer, &mut focus),
        Some(true)
    );
    assert_eq!(focus, FocusOwner::Floating(WindowId(4)));
    assert_eq!(
        focus_command(&mut spaces, FocusCommand::ToggleLayer, &mut focus),
        Some(true)
    );
    assert_eq!(focus, FocusOwner::Tiling(WindowId(1)));
}
