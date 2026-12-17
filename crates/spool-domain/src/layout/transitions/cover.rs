use super::super::containment::calculate_offscreen_rect;
use super::super::effect::LayoutEffect;
use crate::{
    LogicalWindowId, PassFacts, Rect, SnapshotTarget, StandInContent, StandInMode,
    StandInPresenter, WindowWriteError, WindowWriting, WriteIntent, ids::legacy_logical_to_surface,
};

/// Enter one window's transition (ADR-0021 order): cover first, then park
/// once, so the cover may leave the old rect without exposing the real
/// window. The cover starts in [`StandInMode::Transition`] and registers its
/// capture target before the park so it has the window's content by the time
/// the real window leaves the screen. `Ok` means the real window is parked and
/// the caller may begin the flight from `from`.
pub(in crate::layout) fn cover_and_park(
    window_id: LogicalWindowId,
    from: Rect,
    effect: LayoutEffect,
    facts: &PassFacts,
    writer: &dyn WindowWriting,
    standins: &mut dyn StandInPresenter,
) -> Result<(), WindowWriteError> {
    let face = effect.flight_target().unwrap_or_else(|| effect.frame());
    let aspect = if face.size.height > 0.0 {
        face.size.width / face.size.height
    } else {
        1.0
    };
    standins.set_mode(window_id, StandInMode::Transition);
    standins.present(window_id, from, StandInContent::Snapshot(None));
    standins.register_snapshot(
        window_id,
        SnapshotTarget {
            target_aspect_ratio: aspect,
            best_capture_size: face.size,
        },
    );
    let park_at = match effect {
        LayoutEffect::SnapshotProxy { offscreen_rect, .. } => offscreen_rect,
        LayoutEffect::PlaceRealWindow(_) | LayoutEffect::ParkedRealWindow { .. } => {
            calculate_offscreen_rect(from.size, facts.screen_bounds, facts.offscreen_corner)
        }
    };
    writer.write(
        legacy_logical_to_surface(window_id),
        WriteIntent::park(park_at),
    )
}
