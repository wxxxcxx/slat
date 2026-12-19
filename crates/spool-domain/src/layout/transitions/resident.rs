//! The resident static stand-in's begin leg and route input.

use super::super::containment::persistent_stand_in_limits;
use super::super::effect::{
    LayoutEffect, WriteNote, apply_effect, finish_effect, prepare_and_write_effect,
    prepare_and_write_effect_from_park,
};
use super::super::reconcile::LayoutMemory;
use super::super::report::LayoutPassReport;
use super::FrameTransition;
use crate::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, LogicalWindowId, PresentationBegin,
    Rect, StandInMode, StandInPresenter, WindowLimits, WindowReading, WindowWriteError,
    WindowWriting, ids::legacy_logical_to_surface,
};
use std::collections::BTreeMap;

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

/// Whether a real placement after a resident proxy landed. Without a reader
/// (interactive command path) the accepted write is trusted, preserving the
/// legacy instant restore; an unreadable frame stays conservative and waits
/// for the next readback instead of withdrawing the cover.
pub(in crate::layout) fn effect_landed(
    reader: Option<&dyn WindowReading>,
    window_id: LogicalWindowId,
    effect: LayoutEffect,
) -> bool {
    let Some(reader) = reader else {
        return true;
    };
    let surface = legacy_logical_to_surface(window_id);
    let observed = reader.window_server_frame(surface).or_else(|| {
        reader
            .live_window(surface)
            .ok()
            .flatten()
            .and_then(|live| live.frame)
    });
    observed.is_some_and(|frame| super::super::reconcile::in_place(effect, Some(frame)))
}

/// The bounded `Notice` for a resident stand-in retained while the real
/// window landing is unconfirmed or application-clamped.
pub(in crate::layout) fn report_retained_standin(
    diagnostics: &dyn DiagnosticsReporting,
    window_id: LogicalWindowId,
    message: &str,
) {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    fields.insert("state".into(), "snapshot-proxy".into());
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Notice,
        message,
        fields,
        BTreeMap::new(),
    ));
}

/// Write one real placement that follows a resident Snapshot Proxy. The
/// stand-in is withdrawn only when a readback proves the application let the
/// window land; otherwise the proxy memory and its cover stay in place and the
/// bounded retry owns the episode. Returns the write result and whether the
/// stand-in was retained unconfirmed.
#[allow(clippy::too_many_arguments)]
pub(in crate::layout) fn apply_proxy_placement(
    window_id: LogicalWindowId,
    intent: WriteNote<'_>,
    effect: LayoutEffect,
    unpark: Option<Rect>,
    writer: &dyn WindowWriting,
    diagnostics: &dyn DiagnosticsReporting,
    standins: &mut dyn StandInPresenter,
    report: &mut LayoutPassReport,
    memory: &mut LayoutMemory,
    reader: Option<&dyn WindowReading>,
    fade_out_ms: u32,
) -> (Result<(), WindowWriteError>, bool) {
    let result = match unpark {
        Some(park_at) => prepare_and_write_effect_from_park(
            window_id,
            intent,
            effect,
            park_at,
            writer,
            diagnostics,
            standins,
            report,
        ),
        None => prepare_and_write_effect(
            window_id,
            intent,
            effect,
            writer,
            diagnostics,
            standins,
            report,
        ),
    };
    if result.is_err() {
        return (result, false);
    }
    if effect_landed(reader, window_id, effect) {
        finish_effect(window_id, effect, standins, fade_out_ms);
        return (result, false);
    }
    if memory.record_landing_attempt(window_id, effect) {
        report_retained_standin(
            diagnostics,
            window_id,
            "stand-in retained; real window landing awaits confirmation",
        );
    }
    (result, true)
}
