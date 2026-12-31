//! The carrier geometry facts both Overlay members share (ADR-0043 §2,
//! ADR-0045 §2): the reveal region and the two occlusion rules.
//!
//! These are facts about the carrier, not about one member's verdict, so they
//! live here instead of inside either member. `slat-platform-macos` keeps the input
//! shape contract itself (`OverlayWindow::install_input_shape`); these functions
//! only answer what the daemon judges reachable.

use slat_platform_api::legacy::{Point, ProcessId, Rect, Window, WindowLayer};

/// Whether `point` lies in the reveal region `slot_rect ∪ visible_rects`.
///
/// The Slot half only counts while at least one handle pixel is reachable:
/// a fully covered handle has nothing to reveal, and revealing it would flip
/// the machine `Visible` behind an invisible control. This is the *reveal*
/// judgement only; hit membership never consults `slot_rect`, so window
/// content keeps every click.
pub(crate) fn reveal_contains(
    point: Point,
    slot_rect: Option<Rect>,
    visible_rects: &[Rect],
) -> bool {
    if visible_rects.is_empty() {
        return false;
    }
    visible_rects.iter().any(|rect| rect.contains(point))
        || slot_rect.is_some_and(|slot_rect| slot_rect.contains(point))
}

/// Whether `window` covers the pixels of a control carried below normal
/// windows.
///
/// Both interaction surfaces that use this rule — the Slot Drag Handle’s
/// carrier and the Split Divider’s line — sit at BelowNormal (ADR-0038), so
/// every Normal-layer window hides the pixels beneath it: other applications’
/// windows and Slat’s own stand-ins alike. Windows above Normal occlude only
/// when they belong to another process: Slat’s own Floating overlay is a
/// transparent carrier whose full-screen frame must not blank the difference
/// out, while a foreign floating panel really does cover the control.
/// Desktop-layer windows are below the carrier and never occlude.
pub(crate) fn occludes_below_normal_carrier(window: &Window, own_process: ProcessId) -> bool {
    match window.layer {
        WindowLayer::Normal => true,
        WindowLayer::Desktop => false,
        layer => layer.raw() > WindowLayer::Normal.raw() && window.pid != own_process,
    }
}

/// Whether `window` still clips a control the pointer is *dragging*.
///
/// A Split Handle drag moves the seam before the tiled windows are written
/// (ADR-0044 §6), so the not-yet-resized Normal-layer windows sit over the new
/// seam and would blank the very line the pointer is holding. Only windows
/// above the carrier that are not ordinary app windows — other applications’
/// floating panels — keep clipping; the tiled Normal windows are exactly what
/// the release is about to move. Slat’s own above-Normal windows stay excluded
/// because its floating carrier is transparent and full-screen.
pub(crate) fn occludes_dragging_carrier(window: &Window, own_process: ProcessId) -> bool {
    window.layer != WindowLayer::Normal && occludes_below_normal_carrier(window, own_process)
}
