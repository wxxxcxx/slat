use super::super::{
    DisplayInfo, OwnerRule, SpaceInfo, geometry_hint_display, owner_display, owner_display_for_any,
    owner_display_with_rule, visible_space_for_window,
};
use super::support::{display_at, display_named};
use crate::{DisplayId, Rect, SpaceId, SpaceType};

#[test]
fn display_type_preserves_names_and_unknown_identifiers() {
    for id in ["Main", "", "37D8832A-2D66-02CA-B9F7-8F30A301B230"] {
        let display = DisplayInfo {
            id: DisplayId(id.into()),
            frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
            visible_frame: Rect::new(0.0, 25.0, 1920.0, 1030.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(1),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(1)),
            name: "Display".into(),
            is_active: true,
        };
        assert_eq!(display.id.0, id);
    }
}

#[test]
fn unavailable_spaces_are_not_the_same_as_an_empty_inventory() {
    let unavailable = DisplayInfo {
        id: DisplayId("first".into()),
        frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
        visible_frame: Rect::new(0.0, 25.0, 1920.0, 1030.0),
        menu_bar_height: 25.0,
        spaces: None,
        current_space: None,
        name: "first".into(),
        is_active: true,
    };
    assert_ne!(unavailable.spaces, Some(Vec::new()));
}

#[test]
fn owner_display_prefers_the_display_showing_the_space() {
    let displays = [
        display_named("lists-only", true, Some(2), &[1, 2]),
        display_named("showing", false, Some(1), &[1]),
    ];
    assert_eq!(
        owner_display(&displays, SpaceId(1)).map(|display| display.id.0.as_str()),
        Some("showing"),
        "a display that merely lists the Space does not own it"
    );
}

#[test]
fn owner_display_takes_the_active_display_when_two_show_the_space() {
    let displays = [
        display_named("left", false, Some(1), &[1]),
        display_named("right", true, Some(1), &[1]),
    ];
    assert_eq!(
        owner_display(&displays, SpaceId(1)).map(|display| display.id.0.as_str()),
        Some("right")
    );
}

#[test]
fn owner_display_falls_back_to_the_first_display_listing_a_background_space() {
    let displays = [
        display_named("left", false, Some(1), &[1, 2]),
        display_named("right", true, Some(3), &[3, 2]),
    ];
    assert_eq!(
        owner_display(&displays, SpaceId(2)).map(|display| display.id.0.as_str()),
        Some("left"),
        "no display shows the Space, so inventory order decides"
    );
}

#[test]
fn owner_display_on_a_single_display_keeps_the_only_screen_for_every_listed_space() {
    let displays = [display_named("only", true, Some(1), &[1, 2])];
    assert_eq!(
        owner_display(&displays, SpaceId(1)).map(|display| display.id.0.as_str()),
        Some("only")
    );
    assert_eq!(
        owner_display(&displays, SpaceId(2)).map(|display| display.id.0.as_str()),
        Some("only"),
        "a background Space still belongs to the only screen"
    );
    assert_eq!(owner_display(&displays, SpaceId(9)), None);
}

#[test]
fn owner_display_without_any_display_has_no_answer() {
    assert_eq!(owner_display(&[], SpaceId(1)), None);
    assert_eq!(owner_display_for_any(&[], &[SpaceId(1)]), None);
    assert_eq!(owner_display_for_any(&[], &[]), None);
}

#[test]
fn owner_display_distinguishes_an_unknown_space_from_an_empty_inventory() {
    let unreadable = DisplayInfo {
        spaces: None,
        ..display_named("unreadable", true, None, &[])
    };
    assert_eq!(
        owner_display(&[unreadable], SpaceId(1)),
        None,
        "an unreadable inventory cannot own a Space"
    );
    let empty = display_named("empty", true, None, &[]);
    assert_eq!(
        owner_display(&[empty], SpaceId(1)),
        None,
        "an empty inventory cannot own a Space either"
    );
    let listed = display_named("listed", true, Some(1), &[1]);
    assert!(owner_display(&[listed], SpaceId(1)).is_some());
}

#[test]
fn owner_rule_reports_which_tier_named_the_display() {
    let single = [display_named("only", true, Some(1), &[1, 2])];
    assert_eq!(
        owner_display_with_rule(&single, SpaceId(1)).map(|owned| owned.rule),
        Some(OwnerRule::Showing)
    );
    assert_eq!(
        owner_display_with_rule(&single, SpaceId(2)).map(|owned| owned.rule),
        Some(OwnerRule::ListedOnly),
        "a background Space is owned by inventory order, not by showing"
    );

    let shared = [
        display_named("left", false, Some(1), &[1]),
        display_named("right", true, Some(1), &[1]),
    ];
    assert_eq!(
        owner_display_with_rule(&shared, SpaceId(1))
            .map(|owned| (owned.display.id.0.as_str(), owned.rule)),
        Some(("right", OwnerRule::ActiveShowing)),
        "two displays show the Space, so the active one wins"
    );

    assert!(owner_display_with_rule(&[], SpaceId(1)).is_none());
}

#[test]
fn owner_display_for_a_window_space_list_uses_the_same_rule() {
    let displays = [
        display_named("left", false, Some(1), &[1, 2]),
        display_named("right", true, Some(9), &[3, 2, 9]),
    ];
    assert_eq!(
        owner_display_for_any(&displays, &[SpaceId(2), SpaceId(9)])
            .map(|display| display.id.0.as_str()),
        Some("right"),
        "one of the window's Spaces is shown by the active display"
    );
    assert_eq!(
        owner_display_for_any(&displays, &[SpaceId(2)]).map(|display| display.id.0.as_str()),
        Some("left"),
        "with no Space shown, the first listing display owns it"
    );
    assert_eq!(owner_display_for_any(&displays, &[]), None);
}

#[test]
fn visible_space_for_a_window_is_the_only_intersecting_visible_space() {
    let displays = [
        display_at("left", true, Some(1), 0.0),
        display_at("right", false, Some(2), 1000.0),
    ];
    assert_eq!(
        visible_space_for_window(&displays, &[SpaceId(2)]),
        Some(SpaceId(2)),
        "a window on the inactive display's Space belongs to that Space"
    );
    assert_eq!(
        visible_space_for_window(&displays, &[SpaceId(1), SpaceId(2)]),
        Some(SpaceId(1)),
        "a transition that reports both Spaces resolves through the active display"
    );
}

#[test]
fn visible_space_for_a_window_is_none_when_no_visible_space_matches() {
    let displays = [
        display_at("left", true, Some(1), 0.0),
        display_at("right", false, Some(2), 1000.0),
    ];
    assert_eq!(
        visible_space_for_window(&displays, &[SpaceId(5)]),
        None,
        "a window on a background Space has no Visible Space to join"
    );
    assert_eq!(visible_space_for_window(&displays, &[]), None);
    assert_eq!(visible_space_for_window(&[], &[SpaceId(1)]), None);
}

#[test]
fn visible_space_for_a_window_breaks_a_transition_tie_by_display_id() {
    // Both Spaces are shown, but neither display is active: the winner must
    // still be the same on every pass, so the owning display id decides.
    let displays = [
        display_at("zulu", false, Some(2), 1000.0),
        display_at("alpha", false, Some(1), 0.0),
    ];
    assert_eq!(
        visible_space_for_window(&displays, &[SpaceId(2), SpaceId(1)]),
        Some(SpaceId(1)),
        "the alpha display owns Space 1; a stable order beats inventory order"
    );
}

#[test]
fn geometry_hint_is_the_display_with_the_largest_overlap() {
    let displays = [
        display_at("left", false, Some(1), 0.0),
        display_at("right", true, Some(2), 1000.0),
    ];
    let mostly_right = Some(Rect::new(900.0, 100.0, 400.0, 300.0));
    assert_eq!(
        geometry_hint_display(&displays, mostly_right).map(|display| display.id.0.as_str()),
        Some("right")
    );
    let mostly_left = Some(Rect::new(0.0, 100.0, 400.0, 300.0));
    assert_eq!(
        geometry_hint_display(&displays, mostly_left).map(|display| display.id.0.as_str()),
        Some("left")
    );
    assert_eq!(
        geometry_hint_display(&displays, None),
        None,
        "no bounds cannot name a display"
    );
    assert_eq!(
        geometry_hint_display(&displays, Some(Rect::new(-500.0, 0.0, 10.0, 10.0))),
        None,
        "bounds outside every display are not a hint"
    );
}

#[test]
fn geometry_hint_breaks_an_equal_overlap_tie_by_display_id() {
    let displays = [
        display_at("zulu", false, Some(2), 1000.0),
        display_at("alpha", false, Some(1), 0.0),
    ];
    // Symmetric across the 1000pt boundary: both displays overlap 200x300.
    let straddling = Some(Rect::new(800.0, 50.0, 400.0, 300.0));
    assert_eq!(
        geometry_hint_display(&displays, straddling).map(|display| display.id.0.as_str()),
        Some("alpha"),
        "a tie must not depend on inventory order"
    );
}
