use super::cleanup::{display_move_directions, frames_match_with_accessibility_rounding};
use super::floating::{
    floating_contains_window, json_contains_window_id, tree_contains_focused_window,
};
use super::probe::DisplayMoveTarget;
use super::tiled::{display_move_parameters, verify_tiled_window_chain};
use crate::*;

fn display(id: &str, x: f64, y: f64) -> slat_platform_api::legacy::DisplayInfo {
    slat_platform_api::legacy::DisplayInfo {
        id: slat_platform_api::legacy::DisplayId(id.into()),
        frame: Rect::new(x, y, 1000.0, 800.0),
        visible_frame: Rect::new(x, y + 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![slat_platform_api::legacy::SpaceInfo {
            id: slat_platform_api::legacy::SpaceId(1),
            kind: slat_platform_api::legacy::SpaceType::UserDesktop,
        }]),
        current_space: Some(slat_platform_api::legacy::SpaceId(1)),
        name: id.into(),
        is_active: id == "source",
    }
}

#[test]
fn cleanup_and_rejection_use_distinct_frame_tolerances() {
    let expected = Rect::new(10.0, 20.0, 100.0, 200.0);
    let one_point = Rect::new(11.0, 20.0, 100.0, 200.0);
    let beyond_rounding = Rect::new(11.01, 20.0, 100.0, 200.0);

    assert!(!FloatingGeometry::rects_equal(expected, one_point));
    assert!(!FloatingGeometry::rects_identical(expected, one_point));
    assert!(FloatingGeometry::rects_identical(expected, expected));
    assert!(frames_match_with_accessibility_rounding(
        expected, one_point
    ));
    assert!(!frames_match_with_accessibility_rounding(
        expected,
        beyond_rounding
    ));
}

#[test]
fn display_move_parameters_preserve_direction_and_exact_display_id() {
    assert_eq!(
        display_move_parameters(DisplayMoveTarget::Direction(FocusDirection::Right), true),
        serde_json::json!({"direction": "right", "follow": "true"})
    );
    let display_id = slat_platform_api::legacy::DisplayId("exact-target".into());
    assert_eq!(
        display_move_parameters(DisplayMoveTarget::Id(&display_id), false),
        serde_json::json!({"displayId": "exact-target", "follow": "false"})
    );
}

#[test]
fn display_move_directions_follow_the_actual_display_rectangles() {
    let displays = vec![
        display("source", 0.0, 800.0),
        display("above", 0.0, 0.0),
        display("right", 1000.0, 800.0),
    ];

    assert_eq!(
        display_move_directions(
            &displays,
            &slat_platform_api::legacy::DisplayId("source".into()),
            &slat_platform_api::legacy::DisplayId("above".into()),
        ),
        Some((FocusDirection::Up, FocusDirection::Down))
    );
    assert_eq!(
        display_move_directions(
            &displays,
            &slat_platform_api::legacy::DisplayId("source".into()),
            &slat_platform_api::legacy::DisplayId("right".into()),
        ),
        Some((FocusDirection::Right, FocusDirection::Left))
    );
}

#[test]
fn tiled_chain_assertions_require_both_helpers_and_a_focused_leaf() {
    let tree = serde_json::json!({
        "spaces": [{
            "spaceId": "7",
            "current": true,
            "tree": {
                "kind": "split",
                "focused": false,
                "children": [
                    { "kind": "leaf", "windowId": "42", "focused": true },
                    { "kind": "leaf", "windowId": "43", "focused": false }
                ]
            },
            "floating": []
        }]
    });

    assert!(
        verify_tiled_window_chain(
            &tree,
            slat_platform_api::legacy::SpaceId(7),
            &[WindowId(42), WindowId(43)],
            WindowId(42),
            "test chain",
        )
        .is_ok()
    );
    assert!(
        verify_tiled_window_chain(
            &tree,
            slat_platform_api::legacy::SpaceId(7),
            &[WindowId(42), WindowId(44)],
            WindowId(42),
            "test chain",
        )
        .is_err()
    );
    assert!(
        verify_tiled_window_chain(
            &tree,
            slat_platform_api::legacy::SpaceId(7),
            &[WindowId(42), WindowId(43)],
            WindowId(43),
            "test chain",
        )
        .is_err()
    );
}

#[test]
fn tree_assertions_distinguish_tiling_focus_from_floating_ownership() {
    let tree = serde_json::json!({
        "spaces": [{
            "spaceId": "7",
            "current": true,
            "tree": {
                "kind": "split",
                "focused": false,
                "children": [{
                    "kind": "leaf",
                    "windowId": "42",
                    "focused": true
                }]
            },
            "floating": [{
                "windowId": "43",
                "focused": false
            }]
        }]
    });

    assert!(tree_contains_focused_window(
        &tree["spaces"][0]["tree"],
        "42"
    ));
    assert!(!tree_contains_focused_window(
        &tree["spaces"][0]["tree"],
        "43"
    ));
    assert!(floating_contains_window(
        &tree["spaces"][0]["floating"],
        "43"
    ));
    assert!(json_contains_window_id(&tree["spaces"][0]["tree"], "42"));
    assert!(!json_contains_window_id(&tree["spaces"][0]["tree"], "43"));
}
