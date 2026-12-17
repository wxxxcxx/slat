use super::super::containment::calculate_offscreen_rect;
use crate::{
    LogicalWindowId, PassFacts, Rect, SnapshotTarget, StandInContent, StandInPresenter,
    WindowWriteError, WindowWriting, WriteIntent, ids::legacy_logical_to_surface,
};

/// Enter one window's transition (ADR-0021 order): cover first, then park
/// once, so the cover may leave the old rect without exposing the real
/// window (ticket 07 semantics generalized to command transitions). The
/// cover registers its capture target before the park so the stand-in has
/// the window's content by the time the real window leaves the screen.
/// `Ok` means the real window is parked and the caller may begin the
/// flight from `from`; `Err` leaves the cover over the window where it is
/// and starts no flight — the next reconcile converges the container.
pub(in crate::layout) fn cover_and_park(
    window_id: LogicalWindowId,
    from: Rect,
    to: Rect,
    facts: &PassFacts,
    writer: &dyn WindowWriting,
    standins: &mut dyn StandInPresenter,
) -> Result<(), WindowWriteError> {
    let aspect = if to.size.height > 0.0 {
        to.size.width / to.size.height
    } else {
        1.0
    };
    standins.present(window_id, from, StandInContent::Snapshot(None));
    standins.register_snapshot(
        window_id,
        SnapshotTarget {
            target_aspect_ratio: aspect,
            best_capture_size: to.size,
        },
    );
    let park_at = calculate_offscreen_rect(from.size, facts.screen_bounds, facts.offscreen_corner);
    writer.write(
        legacy_logical_to_surface(window_id),
        WriteIntent::park(park_at),
    )
}
