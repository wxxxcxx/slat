use super::super::effect::LayoutEffect;
use super::super::reconcile::LayoutMemory;
use super::super::report::{
    LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus,
    StandInCoverFlight,
};
use super::super::transitions::{
    FrameTransition, cover_transition_parts, report_park_refused, write_park,
};
use super::geometry::push_out_rect_for_sibling;
use super::transition::cover_visible_frame;
use crate::{
    DiagnosticsReporting, LogicalWindowId, Rect, StandInPresenter, WindowReading, WindowWriting,
    ids::legacy_logical_to_surface,
};

pub(super) fn target_origin_for_push(
    animation_enabled: bool,
    target: LogicalWindowId,
    target_previous_effect_frame: Option<Rect>,
    target_rect: Rect,
    screen_bounds: Rect,
    desktop: &dyn WindowReading,
    standins: &dyn StandInPresenter,
    memory: &LayoutMemory,
) -> Rect {
    if !animation_enabled {
        return target_rect;
    }
    cover_visible_frame(memory.last_applied.get(&target).copied(), target, standins)
        .or_else(|| {
            target_previous_effect_frame
                .filter(|frame| crate::frame_is_visible(*frame, &[screen_bounds]))
        })
        .or_else(|| {
            desktop
                .live_window(legacy_logical_to_surface(target))
                .ok()
                .flatten()
                .and_then(|live| live.frame)
                .filter(|frame| crate::frame_is_visible(*frame, &[screen_bounds]))
        })
        .unwrap_or(target_rect)
}

fn rects_intersect(lhs: Rect, rhs: Rect) -> bool {
    lhs.origin.x < rhs.origin.x + rhs.size.width
        && lhs.origin.x + lhs.size.width > rhs.origin.x
        && lhs.origin.y < rhs.origin.y + rhs.size.height
        && lhs.origin.y + lhs.size.height > rhs.origin.y
}

/// Attempt to start an off-screen push-out cover flight for a visible sibling
/// window entering Maximize. Returns `true` when the sibling was handled (its
/// cover presented, real window parked, and flight/rejection recorded).
#[allow(clippy::too_many_arguments)]
pub(super) fn try_push_out_sibling(
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    last_applied: Option<LayoutEffect>,
    live_frame: Option<Rect>,
    target_origin: Rect,
    target_rect: Rect,
    screen_bounds: Rect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    report: &mut LayoutPassReport,
) -> bool {
    let sibling_face = cover_visible_frame(last_applied, window_id, standins)
        .or_else(|| live_frame.filter(|frame| rects_intersect(*frame, screen_bounds)));
    let Some(face) = sibling_face else {
        return false;
    };
    let push_out = push_out_rect_for_sibling(target_origin, target_rect, screen_bounds, face);
    // Reuse each sibling's cached screenshot instead of starting a concurrent
    // ScreenCaptureKit capture storm for windows about to fade out in 250ms
    // (installing fresh Retina NSImages mid-flight stalls the main thread ~68ms
    // per window).
    cover_transition_parts(window_id, Some(face), None, standins);
    let park_at = effect.frame();
    report.writes += 1;
    report.written_windows.push(window_id);
    match write_park(window_id, park_at, writer) {
        Ok(()) => {
            report.accepted_windows.push(window_id);
            memory.clear_mismatch(window_id);
            memory.record_applied(window_id, effect);
            memory.record_live_frame(window_id, park_at);
            report.standin_cover_flights.push(StandInCoverFlight {
                window_id,
                from: face,
                to: push_out,
                intent: crate::FlightIntent::DismissParked,
                opacity: Some((1.0, 0.0)),
            });
            report.window_results.push(LayoutWindowReport {
                window_id,
                transition: FrameTransition::instant(live_frame, park_at),
                status: LayoutWindowStatus::Written(if last_applied.is_some() {
                    LayoutWindowReason::TargetChanged
                } else {
                    LayoutWindowReason::InitialTarget
                }),
            });
        }
        Err(error) => {
            standins.dismiss(window_id);
            report_park_refused(window_id, &error, diagnostics, report);
            report.window_results.push(LayoutWindowReport {
                window_id,
                transition: FrameTransition::instant(live_frame, park_at),
                status: LayoutWindowStatus::Rejected {
                    reason: LayoutWindowReason::WriteRefused,
                    error: error.to_string(),
                },
            });
        }
    }
    true
}
