use super::super::{DisplayTarget, adjacent_display, focus_display, resolve_display_target};
use super::support::{display, space};
use crate::{DisplayId, FocusDirection, SpaceId, SpaceType};

#[test]
fn adjacent_display_requires_projection_overlap() {
    let displays = vec![
        display("main", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]),
        display(
            "right",
            1000.0,
            800.0,
            vec![space(2, SpaceType::UserDesktop)],
        ),
        display(
            "corner",
            1000.0,
            800.0,
            vec![space(3, SpaceType::UserDesktop)],
        ),
    ];
    let mut corner = displays[2].clone();
    corner.frame.origin.y = 900.0;
    let mut displays = displays;
    displays[2] = corner;
    assert_eq!(
        adjacent_display(&displays, &DisplayId("main".into()), FocusDirection::Right)
            .unwrap()
            .id,
        DisplayId("right".into())
    );
    assert_eq!(
        adjacent_display(&displays, &DisplayId("main".into()), FocusDirection::Up),
        None
    );
}

/// Spec §3.2: the directional neighbour is the display with the smallest
/// gap among those whose projection overlaps; identical gaps are broken by
/// `DisplayId`, so a direction never depends on inventory order.
#[test]
fn adjacent_display_takes_the_nearest_gap_and_breaks_ties_by_display_id() {
    let main = display("main", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]);
    let near = display(
        "alpha",
        1300.0,
        800.0,
        vec![space(2, SpaceType::UserDesktop)],
    );
    let far = display(
        "bravo",
        1600.0,
        800.0,
        vec![space(3, SpaceType::UserDesktop)],
    );
    let mut displays = vec![main.clone(), far, near];
    assert_eq!(
        adjacent_display(&displays, &DisplayId("main".into()), FocusDirection::Right)
            .unwrap()
            .id,
        DisplayId("alpha".into()),
        "the nearest gap wins regardless of inventory order"
    );

    // Same gap on both sides of the tie: inventory order must not decide.
    let tie_beta = display(
        "beta",
        1300.0,
        800.0,
        vec![space(4, SpaceType::UserDesktop)],
    );
    let tie_alpha = display(
        "alpha",
        1300.0,
        800.0,
        vec![space(5, SpaceType::UserDesktop)],
    );
    displays = vec![main, tie_beta, tie_alpha];
    assert_eq!(
        adjacent_display(&displays, &DisplayId("main".into()), FocusDirection::Right)
            .unwrap()
            .id,
        DisplayId("alpha".into()),
        "equal gaps are broken by DisplayId, not by list position"
    );
}

#[test]
fn focus_display_prefers_the_display_owning_focused_window_space() {
    let displays = vec![
        display("main", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]),
        display(
            "right",
            1000.0,
            800.0,
            vec![space(2, SpaceType::UserDesktop)],
        ),
    ];
    assert_eq!(
        focus_display(&displays, Some(&[SpaceId(2)]), None)
            .unwrap()
            .id,
        DisplayId("right".into())
    );
    assert_eq!(
        focus_display(&displays, None, None).unwrap().id,
        DisplayId("main".into())
    );
}

/// Spec §3.5, tier by tier: the focused window's Space wins over the
/// remembered display, the remembered display wins over the active one,
/// and the inventory head is the last resort — never "the main display".
#[test]
fn focus_display_follows_the_fixed_chain() {
    let (left, right) = (DisplayId("left".into()), DisplayId("right".into()));
    let mut displays = vec![
        display("left", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]),
        display(
            "right",
            1000.0,
            800.0,
            vec![space(2, SpaceType::UserDesktop)],
        ),
    ];
    displays[0].is_active = true;
    let remembered_right = right.clone();

    // Tier 1 beats tiers 2–4.
    assert_eq!(
        focus_display(&displays, Some(&[SpaceId(2)]), Some(&remembered_right))
            .unwrap()
            .id,
        right
    );

    // Tier 2: no readable focused-window Space, but a remembered display
    // still in the inventory.
    assert_eq!(
        focus_display(&displays, None, Some(&remembered_right))
            .unwrap()
            .id,
        right
    );

    // A remembered display that is no longer connected does not answer.
    assert_eq!(
        focus_display(&displays, None, Some(&DisplayId("gone".into())))
            .unwrap()
            .id,
        left,
        "an unplugged remembered display must not win over the active one"
    );

    // Tier 3: no remembered display at all → the active display.
    displays[1].is_active = true;
    displays[0].is_active = false;
    assert_eq!(
        focus_display(&displays, None, None).unwrap().id,
        right,
        "the active display answers, not the inventory head"
    );

    // Tier 4: no display reports itself active → the inventory head.
    displays[1].is_active = false;
    assert_eq!(
        focus_display(&displays, None, None).unwrap().id,
        left,
        "the inventory head is the last tier"
    );
}

/// The focused window's Space only names the focus display while a display
/// is showing it. A window parked in a background Space falls through to
/// the next tier instead of claiming a display it is not visible on.
#[test]
fn focus_display_skips_a_focused_space_nobody_is_showing() {
    let mut displays = vec![
        display(
            "left",
            0.0,
            1000.0,
            vec![
                space(1, SpaceType::UserDesktop),
                space(9, SpaceType::UserDesktop),
            ],
        ),
        display(
            "right",
            1000.0,
            800.0,
            vec![space(2, SpaceType::UserDesktop)],
        ),
    ];
    // `right` is the active display. Space 9 is listed by `left`
    // (so ownership would name `left`) while `current_space` is Space 1,
    // so nobody is showing it and tier 1 must not name `left`.
    displays[0].is_active = false;
    displays[1].is_active = true;
    assert_eq!(
        focus_display(&displays, Some(&[SpaceId(9)]), None)
            .unwrap()
            .id,
        DisplayId("right".into()),
        "an unshown focused Space falls through to the active display"
    );
    assert_eq!(
        focus_display(
            &displays,
            Some(&[SpaceId(9)]),
            Some(&DisplayId("left".into()))
        )
        .unwrap()
        .id,
        DisplayId("left".into()),
        "with a remembered display the chain stops there before the active one"
    );
}

#[test]
fn display_targets_keep_id_and_direction_distinct() {
    let displays = vec![
        display("main", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]),
        display(
            "right",
            1000.0,
            800.0,
            vec![space(2, SpaceType::UserDesktop)],
        ),
    ];
    assert_eq!(
        resolve_display_target(
            &displays,
            &DisplayId("main".into()),
            &DisplayTarget::Direction(FocusDirection::Right)
        )
        .unwrap()
        .id,
        DisplayId("right".into())
    );
    assert_eq!(
        resolve_display_target(
            &displays,
            &DisplayId("main".into()),
            &DisplayTarget::Id(DisplayId("right".into()))
        )
        .unwrap()
        .id,
        DisplayId("right".into())
    );
}
