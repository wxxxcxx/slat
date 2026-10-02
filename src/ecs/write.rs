//! Write: the one native frame write.
//!
//! [`write_window_frame`] picks which of the three native calls a target needs
//! and makes it. It reads no layout, no admission gate, and no attempt budget:
//! ownership, fullscreen, inactive-tab and settling gates plus the
//! `WindowStateSync` retry accounting stay in the effects layer
//! (`systems::commit_window_frames`). Animation and movement therefore trade
//! only positions, never admission decisions.

use bevy::math::IRect;

use crate::manager::Window;

/// Writes `target` to the native window.
///
/// `complete_frame` forces a full `set_frame` for writes that must land the whole
/// rectangle at once (defaults, pointer intent, corrections, transfers).
/// Otherwise the cheapest call that reaches the target is used: a height-only
/// change resizes without touching the origin, a size change uses `set_frame`
/// because resizing can move the origin, and a pure move repositions.
pub(crate) fn write_window_frame(
    window: &mut Window,
    target: IRect,
    observed: Option<IRect>,
    complete_frame: bool,
) -> crate::errors::Result<IRect> {
    if complete_frame {
        return window.set_frame(target);
    }
    if observed == Some(target) {
        return Ok(target);
    }
    let height_only = observed.is_some_and(|frame| {
        frame.min == target.min
            && frame.width() == target.width()
            && frame.height() != target.height()
    });
    if height_only {
        // Dock/menu-bar changes need only a height write unless AX moves the origin.
        window.resize_preserving_origin(target)
    } else if observed.is_none_or(|frame| frame.size() != target.size()) {
        // Resizing can move the origin, so commit the complete presentation.
        window.set_frame(target)
    } else {
        window.reposition(target.min)
    }
}
