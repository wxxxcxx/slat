//! Display-inventory fixtures: one display with two Spaces, side-by-side
//! displays, their derived hosts, and the fullscreen-sibling layout.

use super::*;

pub(crate) fn single_display_with_spaces(current: u64, other: u64) -> DisplayInfo {
    DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(current),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(other),
                kind: SpaceType::UserDesktop,
            },
        ]),
        current_space: Some(SpaceId(current)),
        name: "Main".into(),
        is_active: true,
    }
}

/// One display whose Space strip is `spaces`, showing `current`.
///
/// The Toast's `3 / 4` hint counts this strip, not the engine's Known Spaces,
/// so a fixture can make the two numbers disagree on purpose.
pub(crate) fn single_display_with_strip(spaces: &[u64], current: u64) -> DisplayInfo {
    let mut display = single_display_with_spaces(current, current);
    display.spaces = Some(
        spaces
            .iter()
            .map(|id| SpaceInfo {
                id: SpaceId(*id),
                kind: SpaceType::UserDesktop,
            })
            .collect(),
    );
    display.current_space = Some(SpaceId(current));
    display
}

pub(crate) fn side_by_side_displays(
    source_space: SpaceId,
    target_space: SpaceId,
) -> Vec<DisplayInfo> {
    vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: source_space,
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(source_space),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: target_space,
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(target_space),
            name: "Right".into(),
            is_active: false,
        },
    ]
}

/// The active display reports no current Space and only `visible` is shown, so
/// the current Space from before the traversal is no longer Visible.
pub(crate) fn displays_where_only_one_space_is_visible_and_the_active_display_reports_none(
    visible: SpaceId,
) -> Vec<DisplayInfo> {
    let mut displays = side_by_side_displays(visible, visible);
    // The left display becomes the active one without a readable current
    // Space; the right display keeps showing `visible`.
    displays[0].current_space = None;
    displays[0].spaces = None;
    displays
}

// ---------------------------------------------------------------------------
// Focus adoption only follows Visible Spaces (space-activation/04)
// ---------------------------------------------------------------------------

/// A host where Space 7 is the only visible Space, but AX focus sits on
/// window 2, which the engine knows lives in the hidden Space 8.
pub(crate) fn host_with_ax_focus_in_a_hidden_space() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    // Both windows start in Space 7. Move window 2 into the known but hidden
    // Space 8 so the engine's tree for Space 8 owns it.
    host.note_focus_event(Some(WindowId(2)));
    world.borrow_mut().focused_window = Some(WindowId(2));
    host.note_focus_event(Some(WindowId(2)));
    world.borrow_mut().focused_now = Some(WindowId(2));
    let moved = host.move_focused_container_to_space(
        slat_platform_api::legacy::SpaceTarget::Id(SpaceId(8)),
        false,
    );
    assert_eq!(
        moved,
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    // AX focus now lands on the window that lives in the hidden Space.
    world.borrow_mut().focused_window = Some(WindowId(2));
    host.note_focus_event(Some(WindowId(2)));
    (host, world, diagnostics)
}

// ---------------------------------------------------------------------------
// Ticket 07: a native fullscreen Space takes over one display only.
//
// The fixture is two fake displays. The left one keeps a user desktop (Space
// 1); the right one is showing a native fullscreen Space (Space 2). The
// fullscreen Space is Visible — a display reports it as `current_space` — but
// it is not Managed: no adopt, no layout, no handles, no focus, no engine
// current Space.
// ---------------------------------------------------------------------------

/// The two-display fixture for ticket 07: `left` shows user desktop Space 1,
/// `right` shows native fullscreen Space 2 (and lists both, like SkyLight).
pub(crate) fn displays_with_a_fullscreen_sibling() -> Vec<DisplayInfo> {
    let mut displays = two_display_visible_spaces();
    displays[1].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::FullscreenApp,
        },
    ]);
    displays[1].current_space = Some(SpaceId(2));
    displays
}
