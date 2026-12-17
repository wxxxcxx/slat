//! The resident static stand-in's begin leg and route input (ADR-0044 §1,
//! 2026-12-04 Amendment, item #138b): the begin choreography a resident
//! Snapshot Proxy takes instead of `cover_and_park`, and the limits both
//! landing adapters hand the presentation decide with the resident identity
//! folded in.

use super::super::containment::persistent_stand_in_limits;
use super::super::effect::{LayoutEffect, WriteNote, apply_effect};
use super::super::reconcile::{LayoutMemory, report_error};
use super::super::report::LayoutPassReport;
use super::FrameTransition;
use crate::{
    DiagnosticsReporting, LogicalWindowId, PresentationBegin, Rect, StandInPresenter, WindowLimits,
    WindowWriting, WriteIntent, ids::legacy_logical_to_surface,
};

/// The begin leg of a resident proxy's flight (ADR-0044 §1, 2026-12-04
/// Amendment): the cover is already up, so no `cover_and_park` — its
/// present would teleport the proxy and cancel the very flight this pass
/// just decided (adjudication 4). The proxy keeps showing the container at
/// its current rect while it tweens to `to`; the real window's new
/// offscreen park is invisible and instant. A resident proxy whose
/// evaluation flipped to a fitting real window (the landing branch) needs
/// no park either — the real window is already parked offscreen by the
/// proxy state, and the two-phase landing writes it at the endpoint. Only
/// the park-effect bookkeeping and the snapshot registration (the target
/// may have changed aspect/size with the container) run here.
#[allow(clippy::too_many_arguments)]
pub(in crate::layout) fn resident_proxy_begin(
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    begin: PresentationBegin,
    title: Option<&str>,
    transition: FrameTransition,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    memory: &mut LayoutMemory,
    report: &mut LayoutPassReport,
    begins: &mut Vec<PresentationBegin>,
) {
    match effect {
        LayoutEffect::SnapshotProxy { offscreen_rect, .. } => {
            if let Some(target) = effect.snapshot_target() {
                standins.register_snapshot(window_id, target);
            }
            // The park write is the leg's only failure path: a refused park
            // starts no flight — the cover stays where it is and the next
            // reconcile converges the container, exactly like a refused
            // `cover_and_park`.
            if writer
                .write(
                    legacy_logical_to_surface(window_id),
                    WriteIntent::park(offscreen_rect),
                )
                .inspect_err(|error| {
                    report_error(
                        diagnostics,
                        "transition park write refused",
                        window_id,
                        error.to_string(),
                        title,
                        report,
                    );
                })
                .is_ok()
            {
                memory.record_applied(window_id, effect);
                begins.push(begin);
            }
        }
        // The flight will land the real window at the endpoint
        // (FlightIntent::Land); nothing to stage.
        LayoutEffect::PlaceRealWindow(_) => begins.push(begin),
        // Unreachable for a resident proxy (the preview never hands one a
        // `ParkedRealWindow` without a flight in progress); writing
        // instantly is the same degradation a lost memory would take.
        LayoutEffect::ParkedRealWindow { .. } => {
            let result = apply_effect(
                window_id,
                WriteNote::whole_frame(title, transition.kind),
                effect,
                writer,
                diagnostics,
                standins,
                report,
            );
            if result.is_ok() {
                memory.record_applied(window_id, effect);
            }
        }
    }
}

/// The limits one `decide` call reads, with the persistent-static-stand-in
/// identity (ADR-0044 §1, 2026-12-04 Amendment) folded in: a resident
/// Snapshot Proxy routes through the stand-in branches against the
/// container/proxy rect, and for an unknown minimum the projection is the
/// live frame — for a parked proxy that is the parked capture size
/// (`persistent_stand_in_limits`), the same projection the three-state
/// evaluation reads, so predicate and evaluation answer 放不下 together.
/// Both landing adapters build the same pair; this is their one body.
pub(in crate::layout) fn route_input_limits(
    memory: &LayoutMemory,
    window_id: LogicalWindowId,
    live_frame: Option<Rect>,
    resident: bool,
) -> WindowLimits {
    let limits = memory
        .known_limits(window_id)
        .unwrap_or_else(WindowLimits::unconstrained);
    if resident {
        persistent_stand_in_limits(limits, live_frame)
    } else {
        limits
    }
}
