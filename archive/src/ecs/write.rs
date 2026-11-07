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

/// Writes the current presented frame, with `endpoint` naming the final desired
/// frame if that sample cannot be realized.
///
/// `complete_frame` forces a full `set_frame` for writes that must land the whole
/// rectangle at once (defaults, pointer intent, corrections, transfers).
/// Otherwise the cheapest call that reaches the target is used: a height-only
/// change resizes without touching the origin, a size change uses `set_frame`
/// because resizing can move the origin, and a pure move repositions. If readback
/// shows an incomplete sample, the position fallback uses the endpoint origin so
/// a constrained size cannot freeze a window between columns.
pub(crate) fn write_window_frame(
    window: &mut Window,
    target: IRect,
    endpoint: IRect,
    observed: Option<IRect>,
    complete_frame: bool,
) -> crate::errors::Result<IRect> {
    if complete_frame {
        return set_frame_then_place_at_endpoint(window, target, endpoint);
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
        let observed = window.resize_preserving_origin(target)?;
        place_at_endpoint_after_incomplete_write(window, target, endpoint, observed)
    } else if observed.is_none_or(|frame| frame.size() != target.size()) {
        // Resizing can move the origin, so commit the complete presentation.
        set_frame_then_place_at_endpoint(window, target, endpoint)
    } else {
        window.reposition(target.min)
    }
}

/// A constrained size can leave a presented sample incomplete. Place the window
/// at the final origin before the commit loop suspends that animation.
fn set_frame_then_place_at_endpoint(
    window: &mut Window,
    target: IRect,
    endpoint: IRect,
) -> crate::errors::Result<IRect> {
    let observed = window.set_frame(target)?;
    place_at_endpoint_after_incomplete_write(window, target, endpoint, observed)
}

fn place_at_endpoint_after_incomplete_write(
    window: &mut Window,
    target: IRect,
    endpoint: IRect,
    observed: IRect,
) -> crate::errors::Result<IRect> {
    if super::reconcile::frames_equivalent(observed, target) || observed.min == endpoint.min {
        Ok(observed)
    } else {
        window.reposition(endpoint.min)
    }
}
