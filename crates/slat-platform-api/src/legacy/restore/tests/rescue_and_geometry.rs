use super::super::{RescueOutcome, RescueSummary, centered, is_offscreen, reanchored_park_frame};
use crate::legacy::layout::calculate_offscreen_rect;
use crate::legacy::{DisplayId, DisplayInfo, Rect, Size, SpaceId, SpaceInfo, SpaceType};
use slat_core::OffscreenCorner;

#[test]
fn rescue_summary_never_reports_complete_when_a_write_was_refused() {
    let outcome = RescueOutcome::new(4, 4, 4, 3);
    let summary = RescueSummary::describe(outcome);
    assert!(summary.is_failure);
    assert!(summary.message.contains("moved 3 of 4"));
    assert!(!summary.message.contains("Rescued all"));
}

#[test]
fn unreadable_windows_are_not_reported_as_nothing_to_rescue() {
    let summary = RescueSummary::describe(RescueOutcome::new(3, 0, 0, 0));
    assert!(summary.is_failure);
    assert!(summary.message.contains("could not verify any window"));
    assert!(!summary.message.contains("Nothing to rescue"));
}

#[test]
fn clean_and_empty_rescues_have_distinct_success_text() {
    assert!(
        RescueSummary::describe(RescueOutcome::new(4, 4, 4, 4))
            .message
            .contains("Moved 4")
    );
    assert!(!RescueSummary::describe(RescueOutcome::new(4, 4, 4, 4)).is_failure);
    let empty = RescueSummary::describe(RescueOutcome::new(2, 2, 0, 0));
    assert_eq!(
        empty.message,
        "Nothing to rescue: no window was parked offscreen."
    );
    assert!(!empty.is_failure);
}

#[test]
fn visibility_requires_every_edge_to_fit_inside_one_display() {
    let screens = [
        Rect::new(0.0, 0.0, 1000.0, 800.0),
        Rect::new(1000.0, 0.0, 1000.0, 800.0),
    ];
    assert!(is_offscreen(
        Rect::new(2200.0, 50.0, 500.0, 400.0),
        &screens
    ));
    assert!(!is_offscreen(
        Rect::new(1050.0, 50.0, 500.0, 400.0),
        &screens
    ));
}

#[test]
fn rescue_and_restore_use_their_historical_centered_sizes() {
    let screen = Rect::new(100.0, 50.0, 1000.0, 800.0);
    assert_eq!(
        centered(Size::new(600.0, 400.0), screen),
        Rect::new(300.0, 250.0, 600.0, 400.0)
    );
}

fn display(id: &str, frame: Rect, current: Option<SpaceId>, active: bool) -> DisplayInfo {
    DisplayInfo {
        id: DisplayId(id.into()),
        frame,
        visible_frame: frame,
        menu_bar_height: 0.0,
        spaces: current.map(|space| {
            vec![SpaceInfo {
                id: space,
                kind: SpaceType::UserDesktop,
            }]
        }),
        current_space: current,
        name: id.into(),
        is_active: active,
    }
}

fn two_displays() -> Vec<DisplayInfo> {
    vec![
        display(
            "main",
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            Some(SpaceId(7)),
            true,
        ),
        display(
            "second",
            Rect::new(1000.0, 0.0, 1200.0, 900.0),
            Some(SpaceId(9)),
            false,
        ),
    ]
}

#[test]
fn a_parked_frame_on_a_vanished_display_moves_to_the_owner_display_edge() {
    let before = two_displays();
    let parked = calculate_offscreen_rect(
        Size::new(640.0, 480.0),
        before[1].visible_frame,
        OffscreenCorner::BottomRight,
    );
    // Space 9 belongs to the display that appeared, so it is still listed;
    // the frame has to stay on that display's edge.
    let still_two =
        reanchored_park_frame(parked, &before, &[SpaceId(9)], OffscreenCorner::BottomRight);
    assert_eq!(still_two, None, "no topology change, no write");

    // After the unplug only the main display remains. The window's Space 9
    // has no owner any more, so the active display anchors it.
    let after = vec![before[0].clone()];
    let reanchored =
        reanchored_park_frame(parked, &after, &[SpaceId(9)], OffscreenCorner::BottomRight)
            .expect("a parked frame outside every remaining display must be re-anchored");
    assert_eq!(
        reanchored,
        calculate_offscreen_rect(
            Size::new(640.0, 480.0),
            after[0].visible_frame,
            OffscreenCorner::BottomRight
        )
    );
    assert!(
        is_offscreen(reanchored, &[after[0].visible_frame]),
        "the new park frame is outside the remaining display, not inside it"
    );
    assert_eq!(
        reanchored.size, parked.size,
        "re-anchoring keeps the parked size so the restore target is preserved"
    );
}

#[test]
fn a_parked_frame_still_outside_a_current_display_is_left_alone() {
    let displays = two_displays();
    let parked = calculate_offscreen_rect(
        Size::new(400.0, 300.0),
        displays[1].visible_frame,
        OffscreenCorner::BottomRight,
    );
    assert_eq!(
        reanchored_park_frame(
            parked,
            &displays,
            &[SpaceId(9)],
            OffscreenCorner::BottomRight
        ),
        None,
        "a park edge that still belongs to a current display is not rewritten"
    );
}

#[test]
fn the_owner_display_anchors_the_rescue_when_it_still_lists_the_space() {
    // Three displays: drop the middle one. The window's Space belongs to a
    // display that is still present, so it — not the active one — anchors.
    let displays = vec![
        display(
            "main",
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            Some(SpaceId(7)),
            true,
        ),
        display(
            "third",
            Rect::new(4000.0, 0.0, 800.0, 600.0),
            Some(SpaceId(9)),
            false,
        ),
    ];
    let gone = display(
        "second",
        Rect::new(1000.0, 0.0, 1400.0, 900.0),
        Some(SpaceId(8)),
        false,
    );
    let parked = calculate_offscreen_rect(
        Size::new(500.0, 400.0),
        gone.visible_frame,
        OffscreenCorner::Right,
    );
    let reanchored =
        reanchored_park_frame(parked, &displays, &[SpaceId(9)], OffscreenCorner::Right)
            .expect("the window was parked on the gone display");
    assert_eq!(
        reanchored.origin,
        crate::legacy::Point::new(
            displays[1].visible_frame.origin.x + displays[1].visible_frame.size.width - 1.0,
            displays[1].visible_frame.origin.y + displays[1].visible_frame.size.height / 2.0
                - 200.0
        ),
        "the owner display wins over the active display (ADR-0035)"
    );
}

#[test]
fn no_display_to_anchor_to_leaves_the_park_frame_alone() {
    let deserted = vec![display(
        "second",
        Rect::new(1000.0, 0.0, 1200.0, 900.0),
        None,
        false,
    )];
    let parked = calculate_offscreen_rect(
        Size::new(400.0, 300.0),
        Rect::new(0.0, 0.0, 1000.0, 800.0),
        OffscreenCorner::BottomRight,
    );
    assert_eq!(
        reanchored_park_frame(
            parked,
            &deserted,
            &[SpaceId(9)],
            OffscreenCorner::BottomRight
        ),
        None,
        "with no display there is no active one to fall back to"
    );
    assert_eq!(
        reanchored_park_frame(parked, &[], &[SpaceId(9)], OffscreenCorner::BottomRight),
        None,
        "an empty inventory is not an anchor"
    );
}
