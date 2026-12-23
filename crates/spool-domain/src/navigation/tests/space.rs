use super::super::{
    ContainerMoveOutcome, SpaceStep, SpaceTarget, adjacent_space, resolve_space_target,
    space_at_index, space_strip_ordinal,
};
use super::support::{display, space};
use crate::display::owner_display;
use crate::{DisplayId, SpaceId, SpaceType};

#[test]
fn space_target_resolution_uses_the_owner_display() {
    // Two displays list Space 1 but only `right` shows it, so a command
    // naming that Space goes to the display the user is looking at.
    let mut displays = vec![
        display(
            "main",
            0.0,
            1000.0,
            vec![
                space(1, SpaceType::UserDesktop),
                space(2, SpaceType::UserDesktop),
            ],
        ),
        display(
            "right",
            1000.0,
            800.0,
            vec![space(1, SpaceType::UserDesktop)],
        ),
    ];
    displays[0].current_space = Some(SpaceId(2));
    let resolved = resolve_space_target(
        &displays,
        &DisplayId("main".into()),
        &SpaceTarget::Id(SpaceId(1)),
    )
    .unwrap();
    assert_eq!(resolved.display.id, DisplayId("right".into()));
    assert_eq!(
        owner_display(&displays, SpaceId(1)).map(|display| display.id.clone()),
        Some(DisplayId("right".into()))
    );
}

#[test]
fn display_move_rejection_has_a_distinct_rpc_outcome() {
    assert_eq!(
        ContainerMoveOutcome::RequiresTilingContainer.as_str(),
        "requiresTilingContainer"
    );
    // The fullscreen-target refusal (multi-display spec §6.3) is its own
    // wire name so ticket 07 can reuse it and the CLI/RPC can tell it
    // apart from a generic failure.
    assert_eq!(
        ContainerMoveOutcome::TargetSpaceFullscreen.as_str(),
        "targetSpaceFullscreen"
    );
}

#[test]
fn relative_space_steps_through_every_entry_in_the_display_order() {
    // macOS 27 reported [1, 3987, 3794] with 3794 a fullscreen Space.
    // next/prev must step to the adjacent entry and wrap at the strip
    // boundary; skipping the fullscreen Space sent both directions to the
    // same neighbour.
    let mut display = display(
        "main",
        0.0,
        1000.0,
        vec![
            space(1, SpaceType::UserDesktop),
            space(3987, SpaceType::UserDesktop),
            space(3794, SpaceType::FullscreenApp),
        ],
    );
    for (current, expected_next, expected_prev) in [
        (SpaceId(1), SpaceId(3987), SpaceId(3794)),
        (SpaceId(3987), SpaceId(3794), SpaceId(1)),
        (SpaceId(3794), SpaceId(1), SpaceId(3987)),
    ] {
        display.current_space = Some(current);
        assert_eq!(
            adjacent_space(&display, current, SpaceStep::Next),
            Some(expected_next),
            "next from {current:?}"
        );
        assert_eq!(
            adjacent_space(&display, current, SpaceStep::Prev),
            Some(expected_prev),
            "prev from {current:?}"
        );
        assert_eq!(
            resolve_space_target(
                &[display.clone()],
                &DisplayId("main".into()),
                &SpaceTarget::StepWrap(SpaceStep::Next)
            )
            .map(|resolved| resolved.space),
            Some(expected_next),
            "wrapped next from {current:?}"
        );
    }
    // Default `Step` does not wrap past the ends of the strip.
    display.current_space = Some(SpaceId(3794));
    assert_eq!(
        resolve_space_target(
            &[display.clone()],
            &DisplayId("main".into()),
            &SpaceTarget::Step(SpaceStep::Next)
        )
        .map(|resolved| resolved.space),
        Some(SpaceId(3794)),
        "default next stops at the last Space"
    );
    display.current_space = Some(SpaceId(1));
    assert_eq!(
        resolve_space_target(
            &[display],
            &DisplayId("main".into()),
            &SpaceTarget::Step(SpaceStep::Prev)
        )
        .map(|resolved| resolved.space),
        Some(SpaceId(1)),
        "default prev stops at the first Space"
    );
}

#[test]
fn relative_space_wraps_across_two_spaces() {
    let mut display = display(
        "main",
        0.0,
        1000.0,
        vec![
            space(1, SpaceType::UserDesktop),
            space(2, SpaceType::FullscreenApp),
        ],
    );
    display.current_space = Some(SpaceId(1));
    assert_eq!(
        adjacent_space(&display, SpaceId(1), SpaceStep::Next),
        Some(SpaceId(2))
    );
    assert_eq!(
        adjacent_space(&display, SpaceId(1), SpaceStep::Prev),
        Some(SpaceId(2))
    );
    display.current_space = Some(SpaceId(2));
    assert_eq!(
        adjacent_space(&display, SpaceId(2), SpaceStep::Next),
        Some(SpaceId(1))
    );
    assert_eq!(
        adjacent_space(&display, SpaceId(2), SpaceStep::Prev),
        Some(SpaceId(1))
    );
}

#[test]
fn relative_space_has_no_neighbour_when_the_target_is_not_in_the_order() {
    let display = display("main", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]);
    assert_eq!(adjacent_space(&display, SpaceId(1), SpaceStep::Next), None);
    assert_eq!(adjacent_space(&display, SpaceId(99), SpaceStep::Next), None);
    let resolved = resolve_space_target(
        &[display],
        &DisplayId("main".into()),
        &SpaceTarget::Step(SpaceStep::Next),
    )
    .unwrap();
    assert_eq!(resolved.space, SpaceId(1));
}

#[test]
fn relative_space_target_reaches_a_lone_fullscreen_neighbour() {
    // A fullscreen Space is a real step even when no other user desktop
    // follows it; the old type filter made this a silent no-op.
    let displays = vec![display(
        "main",
        0.0,
        1000.0,
        vec![
            space(1, SpaceType::UserDesktop),
            space(2, SpaceType::FullscreenApp),
        ],
    )];
    let resolved = resolve_space_target(
        &displays,
        &DisplayId("main".into()),
        &SpaceTarget::Step(SpaceStep::Next),
    )
    .unwrap();
    assert_eq!(resolved.space, SpaceId(2));
}

#[test]
fn exact_space_resolves_its_owning_display() {
    let displays = vec![
        display("main", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]),
        display(
            "right",
            1000.0,
            800.0,
            vec![space(9, SpaceType::UserDesktop)],
        ),
    ];
    let resolved = resolve_space_target(
        &displays,
        &DisplayId("main".into()),
        &SpaceTarget::Id(SpaceId(9)),
    )
    .unwrap();
    assert_eq!(resolved.display.id, DisplayId("right".into()));
    assert_eq!(resolved.space, SpaceId(9));
    assert_eq!(
        owner_display(&displays, SpaceId(9)).unwrap().id,
        DisplayId("right".into())
    );
}

#[test]
fn space_index_takes_the_nth_entry_in_the_display_order() {
    // Same raw strip as the gesture delta: user desktops and fullscreen
    // Spaces interleave, so index 3 is the fullscreen Space, not "id 3".
    let displays = vec![display(
        "main",
        0.0,
        1000.0,
        vec![
            space(1, SpaceType::UserDesktop),
            space(3987, SpaceType::UserDesktop),
            space(3794, SpaceType::FullscreenApp),
        ],
    )];
    let focus = DisplayId("main".into());
    for (index, expected) in [(1, 1), (2, 3987), (3, 3794)] {
        let resolved = resolve_space_target(&displays, &focus, &SpaceTarget::Index(index)).unwrap();
        assert_eq!(resolved.space, SpaceId(expected), "index {index}");
        assert_eq!(resolved.display.id, focus);
    }
    assert_eq!(space_at_index(&displays[0], 2), Some(SpaceId(3987)));
    assert_eq!(space_at_index(&displays[0], 0), None);
    // Out of range fails instead of clamping to the nearest Space.
    for out_of_range in [0, 4, 9] {
        assert_eq!(
            resolve_space_target(&displays, &focus, &SpaceTarget::Index(out_of_range)),
            None,
            "index {out_of_range}"
        );
    }
}

#[test]
fn space_index_uses_the_focused_displays_own_order() {
    // The displays interleave their Space ids, so the same index lands on a
    // different Space per display.
    let displays = [
        display(
            "main",
            0.0,
            1000.0,
            vec![
                space(1, SpaceType::UserDesktop),
                space(2, SpaceType::UserDesktop),
            ],
        ),
        display(
            "right",
            1000.0,
            800.0,
            vec![
                space(9, SpaceType::UserDesktop),
                space(7, SpaceType::UserDesktop),
            ],
        ),
        display(
            "third",
            1800.0,
            800.0,
            vec![space(5, SpaceType::UserDesktop)],
        ),
    ];
    let main =
        resolve_space_target(&displays, &DisplayId("main".into()), &SpaceTarget::Index(2)).unwrap();
    let right = resolve_space_target(
        &displays,
        &DisplayId("right".into()),
        &SpaceTarget::Index(2),
    )
    .unwrap();
    assert_eq!(
        (main.display.id.0.as_str(), main.space),
        ("main", SpaceId(2))
    );
    assert_eq!(
        (right.display.id.0.as_str(), right.space),
        ("right", SpaceId(7))
    );
    // A display with only one Space rejects an index the others accept.
    assert_eq!(
        resolve_space_target(
            &displays,
            &DisplayId("third".into()),
            &SpaceTarget::Index(2)
        ),
        None
    );
    assert_eq!(
        resolve_space_target(
            &displays,
            &DisplayId("third".into()),
            &SpaceTarget::Index(1)
        )
        .map(|resolved| resolved.space),
        Some(SpaceId(5))
    );
}

#[test]
fn space_index_has_no_target_without_a_readable_space_list() {
    let mut unknown = display("main", 0.0, 1000.0, vec![]);
    unknown.spaces = None;
    assert_eq!(space_at_index(&unknown, 1), None);
    assert_eq!(
        resolve_space_target(
            &[unknown],
            &DisplayId("main".into()),
            &SpaceTarget::Index(1)
        ),
        None
    );
}

#[test]
fn the_strip_ordinal_counts_one_display_not_the_whole_desktop() {
    // Two displays, each with its own strip. Space 3 sits second on `main`,
    // so the Toast says `2 / 3` even though the desktop's displays list four
    // Spaces between them: the hint never splices the strips together.
    let displays = [
        display(
            "main",
            0.0,
            1000.0,
            vec![
                space(2, SpaceType::UserDesktop),
                space(3, SpaceType::UserDesktop),
                space(4, SpaceType::UserDesktop),
            ],
        ),
        display(
            "right",
            1000.0,
            800.0,
            vec![space(7, SpaceType::UserDesktop)],
        ),
    ];
    assert_eq!(
        space_strip_ordinal(&displays[0], SpaceId(3)),
        Some((2, 3)),
        "position inside the owning display's strip, over its own length"
    );
    assert_eq!(space_strip_ordinal(&displays[0], SpaceId(2)), Some((1, 3)));
    assert_eq!(
        space_strip_ordinal(
            &display(
                "right",
                1000.0,
                800.0,
                vec![space(7, SpaceType::UserDesktop)]
            ),
            SpaceId(7)
        ),
        Some((1, 1)),
        "a one-Space strip still answers; the Toast suppresses `1 / 1` itself"
    );
}

#[test]
fn the_strip_ordinal_names_no_position_without_a_readable_list() {
    let mut unreadable = display("main", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]);
    unreadable.spaces = None;
    assert_eq!(space_strip_ordinal(&unreadable, SpaceId(1)), None);
    let listed = display("main", 0.0, 1000.0, vec![space(1, SpaceType::UserDesktop)]);
    assert_eq!(
        space_strip_ordinal(&listed, SpaceId(9)),
        None,
        "a Space the display does not list has no position there"
    );
}
