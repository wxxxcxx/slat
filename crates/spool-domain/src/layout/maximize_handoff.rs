//! Monocle's direct target handoff (ADR-0023 2026-12-06 Amendment §3).

use super::containment::calculate_offscreen_rect;
use super::effect::{WriteNote, apply_effect, apply_effect_from_park, unpark_arm};
use super::maximize::maximize_target_rect;
use super::reconcile::LayoutMemory;
use super::report::{
    LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus,
    StandInCoverFlight,
};
use super::transitions::{
    FrameTransition, TransitionKind, cover_transition, park_at_for_effect, report_park_refused,
    write_park,
};
use crate::{
    DiagnosticsReporting, LayoutConfig, LayoutEffect, LogicalWindowId, Rect, StandInPresenter,
    WindowWriting,
};

/// The facts one Monocle handoff pass needs (ADR-0023 Amendment §3).
pub struct MaximizeHandoffContext<'a> {
    /// The target leaving the maximize frame. It joins the parked set.
    pub previous_target: LogicalWindowId,
    /// The frame the outgoing target returns to in the ordinary layout. Its
    /// size is the size it is parked at; the recorded frame is what exit restores.
    pub previous_return_frame: Rect,
    /// The tiling window taking over the maximize frame.
    pub target: LogicalWindowId,
    /// The frame the incoming target returns to in the ordinary layout; the
    /// stand-in flight starts here before flying to the maximize frame.
    pub target_return_frame: Rect,
    /// The incoming target's live frame at decision time; `None` if unreadable.
    pub target_live_frame: Option<Rect>,
    pub screen_bounds: Rect,
    pub config: &'a LayoutConfig,
    pub writer: &'a dyn WindowWriting,
    pub diagnostics: &'a dyn DiagnosticsReporting,
}

/// Hand the maximize frame from one tiling window to another inside the same
/// Space, writing exactly those two windows.
///
/// This is not an exit followed by an entry: every other parked neighbour keeps
/// its recorded frame and its live offscreen position, so the handoff cannot
/// flash the Space. Both legs are `Instant` — the outgoing target has no
/// visible destination (it parks), and the incoming one starts from its
/// offscreen park, which is exactly the leg the park contract keeps instant.
pub fn apply_maximize_handoff(
    context: MaximizeHandoffContext<'_>,
    memory: &mut LayoutMemory,
    standins: &mut dyn StandInPresenter,
) -> LayoutPassReport {
    let MaximizeHandoffContext {
        previous_target,
        previous_return_frame,
        target,
        target_return_frame,
        target_live_frame,
        screen_bounds,
        config,
        writer,
        diagnostics,
    } = context;
    let target_rect = maximize_target_rect(screen_bounds, config.space_padding.largest_inset());
    let parked_rect = calculate_offscreen_rect(
        previous_return_frame.size,
        screen_bounds,
        config.offscreen_corner,
    );
    let mut report = LayoutPassReport::default();
    let target_really_on_screen =
        target_live_frame.is_some_and(|frame| crate::frame_is_visible(frame, &[screen_bounds]));
    let max_animation = crate::is_layout_animation_enabled(config)
        && crate::frame_is_visible(target_rect, &[screen_bounds]);
    let previous_effect = LayoutEffect::ParkedRealWindow {
        offscreen_rect: parked_rect,
    };
    // The outgoing target has no visible destination: one instant Park. When
    // the incoming target animates, its cover must be up first (Phase 1), then
    // the outgoing target parks (Phase 2), then the incoming target parks if it
    // was not already offscreen (Item #196).
    if !max_animation {
        park_outgoing_via_effect(
            previous_target,
            previous_effect,
            writer,
            diagnostics,
            standins,
            memory,
            &mut report,
            config.standin_fade_out_duration_ms,
        );
    }
    // Incoming target flies a stand-in from its return frame to the maximize
    // frame when animation is enabled; the real window is written once at the
    // endpoint (`Unpark`). Otherwise the historical instant unpark arm applies.
    let effect = LayoutEffect::PlaceRealWindow(target_rect);
    let transition = FrameTransition::instant(
        memory
            .last_applied
            .get(&target)
            .map(|remembered| remembered.frame()),
        target_rect,
    );
    if max_animation {
        let face = standins
            .stand_in_window_frame(target)
            .filter(|frame| crate::frame_is_visible(*frame, &[screen_bounds]))
            .unwrap_or(target_return_frame);
        // Memory alone is not proof: the real target must also be offscreen
        // (or unreadable). A visible live frame always deserves a Park write.
        let already_parked = memory.parks_real_window(target) && !target_really_on_screen;
        cover_transition(target, face, target_rect, standins);
        park_outgoing_via_effect(
            previous_target,
            previous_effect,
            writer,
            diagnostics,
            standins,
            memory,
            &mut report,
            config.standin_fade_out_duration_ms,
        );
        let mut park_ok = true;
        if !already_parked {
            let park_at =
                park_at_for_effect(effect, face.size, screen_bounds, config.offscreen_corner);
            match write_park(target, park_at, writer) {
                Ok(()) => {
                    report.writes += 1;
                    report.written_windows.push(target);
                    report.accepted_windows.push(target);
                }
                Err(error) => {
                    park_ok = false;
                    report_park_refused(target, &error, diagnostics, &mut report);
                    report.window_results.push(LayoutWindowReport {
                        window_id: target,
                        transition,
                        status: LayoutWindowStatus::Rejected {
                            reason: LayoutWindowReason::WriteRefused,
                            error: error.to_string(),
                        },
                    });
                }
            }
        }
        if park_ok {
            memory.clear_mismatch(target);
            memory.record_applied(target, effect);
            memory.record_live_frame(target, effect.frame());
            report.standin_cover_flights.push(StandInCoverFlight {
                window_id: target,
                from: face,
                to: target_rect,
                lands_real_window: true,
            });
            report.window_results.push(LayoutWindowReport {
                window_id: target,
                transition,
                status: LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged),
            });
        }
        return report;
    }
    report.writes += 1;
    report.written_windows.push(target);
    let note = WriteNote::whole_frame(None, TransitionKind::Instant);
    let unpark = (memory.parks_real_window(target) || target_really_on_screen)
        .then(|| unpark_arm(effect, screen_bounds, config.offscreen_corner))
        .flatten();
    let result = match unpark {
        Some(park_at) => apply_effect_from_park(
            target,
            note,
            effect,
            park_at,
            writer,
            diagnostics,
            standins,
            &mut report,
            config.standin_fade_out_duration_ms,
        ),
        None => apply_effect(
            target,
            note,
            effect,
            writer,
            diagnostics,
            standins,
            &mut report,
            config.standin_fade_out_duration_ms,
        ),
    };
    let accepted = result.is_ok();
    report.window_results.push(LayoutWindowReport {
        window_id: target,
        transition,
        status: match result {
            Ok(()) => {
                report.accepted_windows.push(target);
                LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged)
            }
            Err(error) => LayoutWindowStatus::Rejected {
                reason: LayoutWindowReason::WriteRefused,
                error: error.to_string(),
            },
        },
    });
    if accepted {
        memory.record_applied(target, effect);
        memory.record_live_frame(target, effect.frame());
    }
    report
}

/// Park the outgoing handoff target through the shared effect path (park
/// write first, then dismiss any cover it holds).
#[allow(clippy::too_many_arguments)]
fn park_outgoing_via_effect(
    previous_target: LogicalWindowId,
    effect: LayoutEffect,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    report: &mut LayoutPassReport,
    fade_out_ms: u32,
) {
    let from = memory
        .last_applied
        .get(&previous_target)
        .map(|remembered| remembered.frame());
    let transition = FrameTransition::instant(from, effect.frame());
    report.writes += 1;
    report.written_windows.push(previous_target);
    let note = WriteNote::whole_frame(None, TransitionKind::Instant);
    let result = apply_effect(
        previous_target,
        note,
        effect,
        writer,
        diagnostics,
        standins,
        report,
        fade_out_ms,
    );
    let status = match result {
        Ok(()) => {
            report.accepted_windows.push(previous_target);
            memory.record_applied(previous_target, effect);
            memory.record_live_frame(previous_target, effect.frame());
            LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged)
        }
        Err(error) => LayoutWindowStatus::Rejected {
            reason: LayoutWindowReason::WriteRefused,
            error: error.to_string(),
        },
    };
    report.window_results.push(LayoutWindowReport {
        window_id: previous_target,
        transition,
        status,
    });
}
