use crate::legacy::{
    FocusCommand, FocusOwner, KnownSpaces, LiveWindow, LogicalWindowId, ProcessId, Rect, SpaceId,
    Window, WindowId, WindowLayer,
};
use slat_core::LayoutConfig;

/// The window id the daemon's `FocusChanged` trace would name for this Focus
/// Owner. Continuous consumers take the event and re-resolve it per Space.
pub(super) fn event(focus: FocusOwner) -> Option<LogicalWindowId> {
    focus
        .tiling_window_id()
        .or_else(|| focus.floating_window_id())
}

/// Runs one focus command against `focus` and updates it, standing in for the
/// daemon that activates the window the command resolved.
pub(super) fn focus_command(
    spaces: &mut KnownSpaces,
    command: FocusCommand,
    focus: &mut FocusOwner,
) -> Option<bool> {
    let outcome = spaces.focus_command(command, None, *focus)?;
    *focus = outcome.owner;
    Some(outcome.changed)
}

pub(super) fn slot(value: usize) -> std::num::NonZeroUsize {
    std::num::NonZeroUsize::new(value).expect("test slots are 1-based")
}

pub(super) fn state(space: SpaceId) -> KnownSpaces {
    let mut spaces = KnownSpaces::new(LayoutConfig::default());
    spaces.ensure_space(space);
    spaces.switch_space(space);
    spaces
}

pub(super) fn live(window_id: u32, has_titlebar: bool) -> LiveWindow {
    LiveWindow {
        window: Window {
            id: WindowId(window_id),
            pid: ProcessId(1),
            app_name: Some("Fixture".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: None,
        },
        frame: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        title: Some("Fixture".into()),
        subrole: Some(["AX", "StandardWindow"].concat()),
        identifier: None,
        has_titlebar,
        is_movable: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
        tab_group_hash: None,
    }
}

/// A CoreGraphics-only read: the window identity was read, its
/// Accessibility element was not. Every AX-derived field is at its
/// default, which is the shape a Space switch produces for a moment.
pub(super) fn ax_pending(window_id: u32) -> LiveWindow {
    LiveWindow {
        frame: None,
        title: None,
        subrole: None,
        identifier: None,
        has_titlebar: false,
        is_movable: false,
        is_resizable: false,
        ..live(window_id, false)
    }
}

pub(super) fn assert_ratio(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-12, "{actual} != {expected}");
}

pub(super) fn replace_profile(spaces: &mut KnownSpaces, ratios: Vec<f64>) {
    spaces.set_slot_profile(
        SpaceId(1),
        crate::legacy::SlotProfile::from_ratios(ratios).expect("valid fixture ratios"),
    );
}
