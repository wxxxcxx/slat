//! Monocle's direct target handoff (ADR-0023 2026-12-06 Amendment §3).

use super::containment::calculate_offscreen_rect;
use super::effect::{WriteNote, apply_effect, apply_effect_from_park, unpark_arm};
use super::maximize::maximize_target_rect;
use super::reconcile::LayoutMemory;
use super::report::{LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus};
use super::transitions::{FrameTransition, TransitionKind};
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
    let effects = [
        (
            previous_target,
            LayoutEffect::ParkedRealWindow {
                offscreen_rect: parked_rect,
            },
        ),
        (target, LayoutEffect::PlaceRealWindow(target_rect)),
    ];
    let mut report = LayoutPassReport::default();
    for (window_id, effect) in effects {
        let from = memory
            .last_applied
            .get(&window_id)
            .map(|remembered| remembered.frame());
        let transition = FrameTransition::instant(from, effect.frame());
        report.writes += 1;
        report.written_windows.push(window_id);
        let note = WriteNote::whole_frame(None, TransitionKind::Instant);
        // The incoming target starts from its offscreen park: unpark arm first,
        // so the resize happens off screen (Item #164).
        let unpark = memory
            .parks_real_window(window_id)
            .then(|| unpark_arm(effect, screen_bounds, config.offscreen_corner))
            .flatten();
        let result = match unpark {
            Some(park_at) => apply_effect_from_park(
                window_id,
                note,
                effect,
                park_at,
                writer,
                diagnostics,
                standins,
                &mut report,
            ),
            None => apply_effect(
                window_id,
                note,
                effect,
                writer,
                diagnostics,
                standins,
                &mut report,
            ),
        };
        let accepted = result.is_ok();
        report.window_results.push(LayoutWindowReport {
            window_id,
            transition,
            status: match result {
                Ok(()) => {
                    report.accepted_windows.push(window_id);
                    LayoutWindowStatus::Written(LayoutWindowReason::TargetChanged)
                }
                Err(error) => LayoutWindowStatus::Rejected {
                    reason: LayoutWindowReason::WriteRefused,
                    error: error.to_string(),
                },
            },
        });
        if accepted {
            memory.record_applied(window_id, effect);
            memory.record_live_frame(window_id, effect.frame());
        }
    }
    report
}
