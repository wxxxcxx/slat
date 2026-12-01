use super::super::{
    DisplayInfo, SpaceInfo, SpaceSwitchCommandOutcome, SpaceSwitchOutcome,
    current_space_is_fullscreen, owned_current_space, visible_space_for_window,
};
use super::support::display_named;
use crate::{SpaceId, SpaceType};

#[test]
fn unsupported_space_switching_is_a_real_outcome() {
    assert_ne!(
        SpaceSwitchOutcome::Unsupported,
        SpaceSwitchOutcome::Switched
    );
    assert_ne!(SpaceSwitchOutcome::Unsupported, SpaceSwitchOutcome::Failed);
    assert_eq!(
        SpaceSwitchCommandOutcome::from(SpaceSwitchOutcome::Switched).as_str(),
        "switched"
    );
    assert_eq!(
        SpaceSwitchCommandOutcome::SwitchedFocusFailed.as_str(),
        "switchedFocusFailed"
    );
}

#[test]
fn a_display_showing_a_fullscreen_space_is_recognized() {
    let mut display = display_named("right", false, Some(2), &[1, 2]);
    display.spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::FullscreenApp,
        },
    ]);
    assert!(
        current_space_is_fullscreen(&display),
        "the Space the display is showing is the fullscreen one"
    );
}

#[test]
fn a_fullscreen_space_the_display_is_not_showing_is_not_a_refusal() {
    let mut display = display_named("right", false, Some(1), &[1, 2]);
    display.spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::FullscreenApp,
        },
    ]);
    assert!(
        !current_space_is_fullscreen(&display),
        "only the currently shown Space decides; a listed fullscreen Space elsewhere does not"
    );
}

#[test]
fn a_display_that_names_a_current_space_it_does_not_list_is_not_fullscreen() {
    let mut display = display_named("right", false, Some(2), &[1]);
    display.spaces = Some(vec![SpaceInfo {
        id: SpaceId(1),
        kind: SpaceType::UserDesktop,
    }]);
    assert!(
        !current_space_is_fullscreen(&display),
        "an unknown Space kind is not the same fact as a known fullscreen Space"
    );
    display.spaces = None;
    assert!(
        !current_space_is_fullscreen(&display),
        "an unreadable inventory cannot claim fullscreen"
    );
    display.current_space = None;
    assert!(!current_space_is_fullscreen(&display));
}

/// One display shows its user desktop #1, the other is showing a native
/// fullscreen Space #2. That is the two-display shape ticket 07 tests.
fn display_showing_a_fullscreen_space() -> DisplayInfo {
    DisplayInfo {
        current_space: Some(SpaceId(2)),
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(1),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(2),
                kind: SpaceType::FullscreenApp,
            },
        ]),
        ..display_named("right", false, Some(2), &[])
    }
}

#[test]
fn a_display_showing_a_fullscreen_space_has_no_managed_space() {
    let fullscreen = display_showing_a_fullscreen_space();
    assert_eq!(
        owned_current_space(&fullscreen),
        None,
        "a native fullscreen Space is the system's, not a tiling Space"
    );

    let desktop = display_named("left", true, Some(1), &[1, 2]);
    assert_eq!(
        owned_current_space(&desktop),
        Some(SpaceId(1)),
        "an ordinary desktop stays managed"
    );

    let mut unreadable = display_named("left", true, None, &[1]);
    unreadable.current_space = None;
    assert_eq!(
        owned_current_space(&unreadable),
        None,
        "no readable current Space names nothing to manage"
    );
}

#[test]
fn a_window_on_a_display_showing_a_fullscreen_space_is_never_adopted() {
    // Display B is the *active* one and shows its fullscreen Space #2.
    // Without the §6.2 exclusion the ownership rule would answer 2 here
    // and a fullscreen window would join a chain.
    let mut fullscreen = display_showing_a_fullscreen_space();
    fullscreen.is_active = true;
    let left = DisplayInfo {
        current_space: Some(SpaceId(1)),
        is_active: false,
        ..display_named("left", false, Some(1), &[1])
    };
    let displays = [left, fullscreen];

    assert_eq!(
        visible_space_for_window(&displays, &[SpaceId(2)]),
        None,
        "the only display showing Space 2 is showing it as native fullscreen"
    );
    assert_eq!(
        visible_space_for_window(&displays, &[SpaceId(1)]),
        Some(SpaceId(1)),
        "the sibling display's user desktop is still adoptable"
    );
    assert_eq!(
        visible_space_for_window(&displays, &[SpaceId(1), SpaceId(2)]),
        Some(SpaceId(1)),
        "a transition through the fullscreen Space resolves to the managed one"
    );
}
