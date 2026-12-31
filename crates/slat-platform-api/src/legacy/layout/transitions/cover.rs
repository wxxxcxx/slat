use super::super::containment::calculate_offscreen_rect;
use super::super::effect::LayoutEffect;
use super::super::reconcile::report_error;
use super::super::report::LayoutPassReport;
use crate::legacy::{
    DiagnosticsReporting, LogicalWindowId, PassFacts, Rect, Size, SnapshotTarget, StandInContent,
    StandInMode, StandInPresenter, WindowWriteError, WindowWriting, WriteIntent,
    ids::legacy_logical_to_surface,
};

/// The snapshot target a Transition cover registers for one face: its aspect
/// ratio and capture size.
pub(in crate::legacy::layout) fn snapshot_target_for(face: Rect) -> SnapshotTarget {
    SnapshotTarget {
        target_aspect_ratio: if face.size.height > 0.0 {
            face.size.width / face.size.height
        } else {
            1.0
        },
        best_capture_size: face.size,
    }
}

/// Present the Transition cover at `face` and register the capture target
/// implied by `capture_face` — the shared cover-first half of ADR-0021.
pub fn cover_transition(
    window_id: LogicalWindowId,
    face: Rect,
    capture_face: Rect,
    standins: &mut dyn StandInPresenter,
) {
    cover_transition_parts(
        window_id,
        Some(face),
        Some(snapshot_target_for(capture_face)),
        standins,
    );
}

/// The optional core behind every Transition cover: a cover that is already
/// up presents nothing, and a flight with a precomputed capture registers it.
pub(in crate::legacy::layout) fn cover_transition_parts(
    window_id: LogicalWindowId,
    face: Option<Rect>,
    capture: Option<SnapshotTarget>,
    standins: &mut dyn StandInPresenter,
) {
    if let Some(face) = face {
        standins.set_mode(window_id, StandInMode::Transition);
        standins.present(window_id, face, StandInContent::Snapshot(None));
    }
    if let Some(target) = capture {
        standins.register_snapshot(window_id, target);
    }
}

/// The offscreen frame one effect parks its real window at.
pub(in crate::legacy::layout) fn park_at_for_effect(
    effect: LayoutEffect,
    face_size: Size,
    screen_bounds: Rect,
    offscreen_corner: crate::legacy::OffscreenCorner,
) -> Rect {
    match effect {
        LayoutEffect::SnapshotProxy { offscreen_rect, .. } => offscreen_rect,
        LayoutEffect::PlaceRealWindow(_) | LayoutEffect::ParkedRealWindow { .. } => {
            calculate_offscreen_rect(face_size, screen_bounds, offscreen_corner)
        }
    }
}

/// Issue the park leg for a logical window through its legacy surface id.
pub(in crate::legacy::layout) fn write_park(
    window_id: LogicalWindowId,
    park_at: Rect,
    writer: &dyn WindowWriting,
) -> Result<(), WindowWriteError> {
    writer.write(
        legacy_logical_to_surface(window_id),
        WriteIntent::park(park_at),
    )
}

/// The one diagnostic every refused cover park reports, so entry, handoff and
/// exit failures read alike.
pub(in crate::legacy::layout) fn report_park_refused(
    window_id: LogicalWindowId,
    error: &WindowWriteError,
    diagnostics: &dyn DiagnosticsReporting,
    report: &mut LayoutPassReport,
) {
    report_error(
        diagnostics,
        "transition park write refused",
        window_id,
        error.to_string(),
        None,
        report,
    );
}

/// Enter one window's transition (ADR-0021 order): cover first, then park
/// once, so the cover may leave the old rect without exposing the real
/// window. The cover starts in [`StandInMode::Transition`] and registers its
/// capture target before the park so it has the window's content by the time
/// the real window leaves the screen. `Ok` means the real window is parked and
/// the caller may begin the flight from `from`.
pub(in crate::legacy::layout) fn cover_and_park(
    window_id: LogicalWindowId,
    from: Rect,
    effect: LayoutEffect,
    facts: &PassFacts,
    writer: &dyn WindowWriting,
    standins: &mut dyn StandInPresenter,
) -> Result<(), WindowWriteError> {
    let capture_face = effect.flight_target().unwrap_or_else(|| effect.frame());
    cover_transition(window_id, from, capture_face, standins);
    let park_at = park_at_for_effect(
        effect,
        from.size,
        facts.screen_bounds,
        facts.offscreen_corner,
    );
    write_park(window_id, park_at, writer)
}
