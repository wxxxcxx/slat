//! The control cluster's visibility and colour matrix: hover, focus, rest.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

/// The last control presentation the engine handed to the platform.
fn last_presentation(standins: &RecordingEngineStandIns) -> StandInControlsPresentation {
    standins
        .control_presentations
        .borrow()
        .last()
        .map(|(_, presentation)| presentation.clone())
        .expect("a control presentation reached the platform")
}

/// The last visibility the engine handed to the platform.
fn last_visibility(standins: &RecordingEngineStandIns) -> Option<(LogicalWindowId, bool)> {
    standins.control_visibility.borrow().last().copied()
}

#[test]
fn controls_hide_at_rest_and_show_grey_on_hover_and_colour_on_focus() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();

    // Rest: neither hovered nor focused. The cluster and its title band are
    // fully hidden, exactly like a window nobody is interacting with.
    host.refresh_standin_control_visibility();
    assert_eq!(
        last_visibility(&standins),
        Some((LogicalWindowId(1), false))
    );

    // Hover: visible, but grey because the stand-in is not the focused window.
    host.update_standin_control_hover(Point::new(390.0, 290.0));
    assert_eq!(last_visibility(&standins), Some((LogicalWindowId(1), true)));
    assert!(!last_presentation(&standins).focused);

    // Focus: visible and coloured.
    host.on_focus_changed(Some(WindowId(1)));
    assert_eq!(last_visibility(&standins), Some((LogicalWindowId(1), true)));
    assert!(last_presentation(&standins).focused);

    // Leaving the pointer while focused keeps the cluster (grey would be
    // pointless here: focus still owns the colour).
    host.update_standin_control_hover(Point::new(900.0, 700.0));
    assert_eq!(last_visibility(&standins), Some((LogicalWindowId(1), true)));
    assert!(last_presentation(&standins).focused);

    // Losing focus hides it again, because the pointer is elsewhere.
    host.on_focus_changed(Some(WindowId(2)));
    assert_eq!(
        last_visibility(&standins),
        Some((LogicalWindowId(1), false))
    );
}

#[test]
fn a_focused_standin_greys_out_as_soon_as_another_window_takes_focus() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.on_focus_changed(Some(WindowId(1)));
    assert!(last_presentation(&standins).focused);

    // The pointer stays on the buttons: visibility does not change, but the
    // three colours must drop back to the inactive grey.
    host.update_standin_control_hover(fullscreen_control_center());
    host.on_focus_changed(Some(WindowId(2)));
    assert_eq!(last_visibility(&standins), Some((LogicalWindowId(1), true)));
    assert!(!last_presentation(&standins).focused);
}
