use super::super::containment::calculate_offscreen_rect;
use super::super::effect::{LayoutEffect, finish_effect};
use super::super::reconcile::{LayoutMemory, emit_window_error};
use crate::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, LogicalWindowId, OffscreenCorner,
    Reach, Rect, StandInPresenter, TransitionKind, WindowWriting, WriteAxes, WriteIntent,
    WriteKind, ids::legacy_logical_to_surface,
};
use std::collections::BTreeMap;

/// Land one finished transition timeline: the two-leg write — resize at the
/// offscreen anchor, then one placement (ticket 08 semantics, the same legs
/// `ParkedLandingWriter` issues on the drag path) — followed by the stand-in
/// withdrawal (ADR-0021: write first, cover second).
///
/// Returns whether the write landed. A refusal keeps the cover up — it is the
/// only surface over the container — and leaves the remembered effect
/// untouched, so the next reconcile converges; the refusal and the retained
/// cover are both diagnosed, never silent (engineering rule 5).
// The two-leg landing's facts: window, effect, geometry, and the three
// ports it needs (restore.rs precedent).
#[allow(clippy::too_many_arguments)]
pub fn land_transition_window(
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    screen_bounds: Rect,
    offscreen_corner: OffscreenCorner,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> bool {
    land_transition_window_with_reach(
        window_id,
        effect,
        screen_bounds,
        offscreen_corner,
        Reach::Visible,
        writer,
        diagnostics,
        standins,
        memory,
    )
}

/// [`land_transition_window`] for a window whose Space is no longer visible
/// (ticket 06): `AXWindows` does not list a background Space's windows, so
/// both legs go through the bounded off-Space locator. Everything else — the
/// two-leg order, the remembered effect, the cover-first withdrawal — is the
/// same landing, not a second mechanism.
#[allow(clippy::too_many_arguments)]
pub fn land_transition_window_off_space(
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    screen_bounds: Rect,
    offscreen_corner: OffscreenCorner,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> bool {
    land_transition_window_with_reach(
        window_id,
        effect,
        screen_bounds,
        offscreen_corner,
        Reach::OffSpace,
        writer,
        diagnostics,
        standins,
        memory,
    )
}

/// A placement through the landing's locator, with the animation suppressed:
/// instant, no clamping, no known pid, and the interactive flag off (the
/// interactive pass rewrites it at its writer-stack assembly point).
fn landing_place_intent(frame: Rect, reach: Reach) -> WriteIntent {
    WriteIntent {
        frame,
        kind: WriteKind::Place {
            transition: TransitionKind::Instant,
            reach,
            clamping: false,
            pid: None,
            interactive: false,
            axes: WriteAxes::Full,
        },
    }
}

/// The landing's park leg. On the visible path it is a plain park (the same
/// instant place the adapter issues for it); a background-Space window goes
/// through the off-Space locator on both legs.
fn landing_park_intent(resize_at: Rect, reach: Reach) -> WriteIntent {
    match reach {
        Reach::Visible => WriteIntent::park(resize_at),
        Reach::OffSpace => landing_place_intent(resize_at, reach),
    }
}

#[allow(clippy::too_many_arguments)]
fn land_transition_window_with_reach(
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    screen_bounds: Rect,
    offscreen_corner: OffscreenCorner,
    reach: Reach,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
) -> bool {
    let target = effect.frame();
    let resize_at = calculate_offscreen_rect(target.size, screen_bounds, offscreen_corner);
    let result = writer
        .write(
            legacy_logical_to_surface(window_id),
            landing_park_intent(resize_at, reach),
        )
        .and_then(|()| {
            writer.write(
                legacy_logical_to_surface(window_id),
                landing_place_intent(target, reach),
            )
        });
    match result {
        Ok(()) => {
            finish_effect(window_id, effect, standins);
            memory.record_applied(window_id, effect);
            true
        }
        Err(error) => {
            emit_window_error(
                diagnostics,
                "window write refused",
                window_id,
                error.to_string(),
                None,
            );
            let mut fields = BTreeMap::new();
            fields.insert("window".into(), window_id.0.to_string());
            diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Notice,
                "transition landing retained until reconcile converges",
                fields,
                BTreeMap::new(),
            ));
            false
        }
    }
}
