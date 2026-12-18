//! The resident static stand-in's begin leg and route input.

use super::super::containment::persistent_stand_in_limits;
use super::super::effect::{LayoutEffect, WriteNote, apply_effect};
use super::super::reconcile::LayoutMemory;
use super::super::report::LayoutPassReport;
use super::FrameTransition;
use crate::{
    DiagnosticsReporting, LogicalWindowId, PresentationBegin, Rect, StandInMode, StandInPresenter,
    WindowLimits, WindowWriting,
};

/// The begin leg of a resident proxy's flight: the cover is already up, so no
/// present and no park — the real window stays parked where it is. The proxy
/// keeps its Resident style and flies to the target; a fitting real target
/// lands the real window at the endpoint.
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
    fade_out_ms: u32,
) {
    match effect {
        LayoutEffect::SnapshotProxy { .. } => {
            standins.set_mode(window_id, StandInMode::Resident);
            if let Some(target) = effect.snapshot_target() {
                standins.register_snapshot(window_id, target);
            }
            memory.record_applied(window_id, effect);
            begins.push(begin);
        }
        LayoutEffect::PlaceRealWindow(_) => begins.push(begin),
        LayoutEffect::ParkedRealWindow { .. } => {
            let result = apply_effect(
                window_id,
                WriteNote::whole_frame(title, transition.kind),
                effect,
                writer,
                diagnostics,
                standins,
                report,
                fade_out_ms,
            );
            if result.is_ok() {
                memory.record_applied(window_id, effect);
            }
        }
    }
}

/// The limits one `decide` call reads, with the persistent-static-stand-in
/// identity folded in.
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
