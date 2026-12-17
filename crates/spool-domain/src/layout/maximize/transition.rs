//! The transition one Maximize write may carry, and the visible face a covered
//! target currently occupies.

use super::super::containment::calculate_offscreen_rect;
use super::super::effect::LayoutEffect;
use super::super::reconcile::LayoutMemory;
use super::super::transitions::FrameTransition;
use crate::{
    LayoutConfig, LogicalWindowId, Rect, SnapshotTarget, StandInContent, StandInMode,
    StandInPresenter,
};

/// The transition one Maximize write may carry.
///
/// Maximize is a transient geometry change, not a structural one: the target
/// leaves and rejoins the visible frame, while its neighbours park and unpark.
/// Only the target may keep the application's own tween, and only when the
/// user's configuration allows animation (ADR-0044 §5), the whole move happens
/// inside one display, and the target fits the size limits Layout Memory
/// recorded — the frame conditions `NativeAnim::decide_for_pass` applies to a
/// settled direct write. Maximize reaches this policy directly instead of
/// through `NativeAnim` because it never runs a settled pass, and it always
/// originates from a command, so no `PassOrigin` gate applies. A park, a proxy,
/// a non-target window, an off-screen leg, or a disabled switch stays `Instant`
/// so the historical no-flash contract holds (ADR-0041 decision 5).
pub(super) fn maximize_transition(
    _config: &LayoutConfig,
    _memory: &LayoutMemory,
    _window_id: LogicalWindowId,
    from: Option<Rect>,
    to: Rect,
    _screen_bounds: Rect,
    _on_screen_leg: bool,
) -> FrameTransition {
    FrameTransition::instant(from, to)
}

/// The visible face a covered Maximize target currently occupies: the
/// remembered proxy rect, else the cover window's own frame. `None` means the
/// record holds only a park (no cover was ever presented at a known rect), so
/// the ordinary placement write is the whole episode.
pub(super) fn cover_visible_frame(
    last_applied: Option<LayoutEffect>,
    window_id: LogicalWindowId,
    standins: &dyn StandInPresenter,
) -> Option<Rect> {
    match last_applied {
        Some(LayoutEffect::SnapshotProxy { proxy_rect, .. }) => Some(proxy_rect),
        _ => standins.stand_in_window_frame(window_id),
    }
}

/// Present the target's Transition cover and return the offscreen frame the
/// real target must park at. Shared by the entry cover and park paths.
pub(super) fn prepare_target_cover(
    target: LogicalWindowId,
    face: Rect,
    effect_frame: Rect,
    screen_bounds: Rect,
    config: &LayoutConfig,
    standins: &mut dyn StandInPresenter,
) -> Rect {
    let ratio = if effect_frame.size.height > 0.0 {
        effect_frame.size.width / effect_frame.size.height
    } else {
        1.0
    };
    standins.set_mode(target, StandInMode::Transition);
    standins.present(target, face, StandInContent::Snapshot(None));
    standins.register_snapshot(
        target,
        SnapshotTarget {
            target_aspect_ratio: ratio,
            best_capture_size: effect_frame.size,
        },
    );
    calculate_offscreen_rect(face.size, screen_bounds, config.offscreen_corner)
}
