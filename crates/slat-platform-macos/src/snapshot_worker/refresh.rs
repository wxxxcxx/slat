use super::types::{RefreshTarget, ResizeCompletion, SnapshotWorkerEvent};
use slat_platform_api::legacy::{
    Capture, CaptureFailure, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, Rect,
    WindowId, WindowReading,
};
use std::collections::BTreeMap;

pub(crate) fn refresh_target<D, C, G>(
    target: &mut RefreshTarget,
    desktop: &D,
    capture: &C,
    diagnostics: &G,
) -> Option<SnapshotWorkerEvent>
where
    D: WindowReading,
    C: Capture,
    G: DiagnosticsReporting,
{
    let live = match desktop.live_window(target.window_id) {
        Ok(Some(live)) => live,
        Ok(None) => {
            starved(target, diagnostics, "windowMissing");
            return None;
        }
        Err(_) => {
            starved(target, diagnostics, "windowReadFailed");
            return None;
        }
    };
    target.title = live.title.clone();
    // Accessibility can report no frame for a window WindowServer still frames
    // (the live daemon observed exactly that for one parked window). The park
    // target only needs an origin, and CoreGraphics bounds carry one, so a
    // missing AX frame must not starve the stand-in of every capture.
    let origin = live
        .frame
        .map(|frame| frame.origin)
        .or_else(|| live.window.cg_bounds.map(|bounds| bounds.origin));
    if live.frame.is_none() {
        degraded(target, diagnostics, "axFrameMissing");
    }
    let needs_resize = target
        .resized_ratio
        .is_none_or(|ratio| (ratio - target.target.target_aspect_ratio).abs() > 0.02);
    if needs_resize && !target.resize_requested {
        let Some(origin) = origin else {
            // No geometry fact to park by. A capture only needs the window id,
            // so take one frame of the window as it is instead of waiting for
            // a frame fact that may never arrive (ADR-0025 keeps the cue).
            if target.last_captured_ratio.is_some() {
                starved(target, diagnostics, "noParkGeometry");
                return None;
            }
            degraded(target, diagnostics, "noParkGeometry");
            return capture_target(target, capture, diagnostics);
        };
        target.resize_requested = true;
        return Some(SnapshotWorkerEvent::ResizeRequest {
            window_id: target.window_id,
            generation: target.generation,
            frame: Rect::new(
                origin.x,
                origin.y,
                target.target.best_capture_size.width,
                target.target.best_capture_size.height,
            ),
        });
    }
    if target.resize_requested {
        starved(target, diagnostics, "resizeInFlight");
        return None;
    }

    capture_target(target, capture, diagnostics)
}

pub(crate) fn finish_resize<C, G>(
    target: &mut RefreshTarget,
    completion: ResizeCompletion,
    capture: &C,
    diagnostics: &G,
) -> Option<SnapshotWorkerEvent>
where
    C: Capture,
    G: DiagnosticsReporting,
{
    target.resize_requested = false;
    if completion == ResizeCompletion::Deferred {
        // Nothing was written, so the old ratio still describes the window.
        // Leave one diagnosable record per deferral episode (a grace period
        // can span several refreshes); the next refresh re-issues the request.
        if !target.deferred_reported {
            target.deferred_reported = true;
            diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Info,
                "stand-in resize deferred; the snapshot keeps its previous ratio and retries",
                diagnostic_fields(target.window_id, Some("deferred")),
                BTreeMap::new(),
            ));
        }
        // A window whose resize is suppressed for a whole episode (ADR-0041
        // layout transitions, ADR-0040 drags) and never captured yet would
        // otherwise starve its stand-in of any frame — the cover renders as
        // blank glass. Let one old-ratio capture through; the presenter
        // stretches it, the accepted degraded look for a suppressed episode.
        // A failed capture keeps `last_captured_ratio` unset, so the next
        // deferral retries rather than silently dropping the attempt.
        if target.last_captured_ratio.is_none() {
            return capture_target(target, capture, diagnostics);
        }
        starved(target, diagnostics, "deferredResize");
        return None;
    }
    target.deferred_reported = false;
    target.resized_ratio = Some(target.target.target_aspect_ratio);
    if let ResizeCompletion::Refused(reason) = completion {
        report_write_refusal(
            diagnostics,
            target.window_id,
            &reason,
            target.title.as_deref(),
        );
    }
    capture_target(target, capture, diagnostics)
}

fn capture_target<C, G>(
    target: &mut RefreshTarget,
    capture: &C,
    diagnostics: &G,
) -> Option<SnapshotWorkerEvent>
where
    C: Capture,
    G: DiagnosticsReporting,
{
    match capture.capture_decoded(target.window_id) {
        Ok(screenshot) if !screenshot.has_visible_content() => {
            // Defensive: a Capture implementation that returns a fully
            // transparent frame must not mark the target as captured, or the
            // deferred/resize branches would starve retries on a blank frame.
            unavailable(target, diagnostics, "blank frame (fully transparent)");
            Some(SnapshotWorkerEvent::Unavailable {
                window_id: target.window_id,
                generation: target.generation,
            })
        }
        Ok(screenshot) => {
            target.last_captured_ratio = Some(target.target.target_aspect_ratio);
            Some(SnapshotWorkerEvent::Ready {
                window_id: target.window_id,
                generation: target.generation,
                screenshot,
            })
        }
        Err(CaptureFailure::PermissionDenied) => {
            let event = DiagnosticEvent::new(
                DiagnosticLevel::Error,
                "Screen Recording permission denied; stand-in keeps its current content until a new snapshot arrives",
                diagnostic_fields(target.window_id, None),
                BTreeMap::new(),
            );
            diagnostics.report(event);
            Some(SnapshotWorkerEvent::PermissionDenied {
                window_id: target.window_id,
                generation: target.generation,
            })
        }
        Err(CaptureFailure::Unavailable(reason)) => {
            // A window that stays uncapturable is the visible symptom of a
            // blank stand-in, so it must reach the log at a level the file
            // sink actually writes (Debug is never enabled). Its own throttle
            // slot keeps an earlier Info record from swallowing it.
            unavailable(target, diagnostics, &reason);
            Some(SnapshotWorkerEvent::Unavailable {
                window_id: target.window_id,
                generation: target.generation,
            })
        }
    }
}

/// How often one stand-in may restate that its refresh is starved or
/// degraded. A window whose live facts stay unreadable would otherwise write
/// a record on every 500 ms tick.
const STARVATION_REPORT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);

fn starved<G>(target: &mut RefreshTarget, diagnostics: &G, reason: &str)
where
    G: DiagnosticsReporting,
{
    report_throttled(
        target,
        diagnostics,
        ThrottleSlot::Starvation,
        DiagnosticLevel::Info,
        reason,
        "stand-in snapshot starved; retried on the next refresh",
    );
}

/// A refresh that captured or parked through a weaker fact than the AX frame.
fn degraded<G>(target: &mut RefreshTarget, diagnostics: &G, reason: &str)
where
    G: DiagnosticsReporting,
{
    report_throttled(
        target,
        diagnostics,
        ThrottleSlot::Starvation,
        DiagnosticLevel::Info,
        reason,
        "stand-in snapshot degraded; park uses the remaining geometry fact",
    );
}

/// A window ScreenCaptureKit could not produce a frame for.
fn unavailable<G>(target: &mut RefreshTarget, diagnostics: &G, reason: &str)
where
    G: DiagnosticsReporting,
{
    report_throttled(
        target,
        diagnostics,
        ThrottleSlot::Unavailable,
        DiagnosticLevel::Notice,
        reason,
        "stand-in window capture unavailable",
    );
}

/// Which throttle owns the record. Starvation records are `Info` and say the
/// refresh did nothing; the `Unavailable` `Notice` says a capture was
/// attempted and failed. One shared slot would let a just-reported degraded
/// frame read swallow the Notice for that same window (Item #170 review).
enum ThrottleSlot {
    Starvation,
    Unavailable,
}

fn report_throttled<G>(
    target: &mut RefreshTarget,
    diagnostics: &G,
    slot: ThrottleSlot,
    level: DiagnosticLevel,
    reason: &str,
    message: &str,
) where
    G: DiagnosticsReporting,
{
    if !diagnostics.is_enabled(level) {
        return;
    }
    let now = std::time::Instant::now();
    let last = match slot {
        ThrottleSlot::Starvation => &mut target.last_starvation_report,
        ThrottleSlot::Unavailable => &mut target.last_unavailable_report,
    };
    if last.is_some_and(|at| now.saturating_duration_since(at) < STARVATION_REPORT_INTERVAL) {
        return;
    }
    *last = Some(now);
    diagnostics.report(DiagnosticEvent::new(
        level,
        message,
        diagnostic_fields(target.window_id, Some(reason)),
        BTreeMap::new(),
    ));
}

fn report_write_refusal(
    diagnostics: &dyn DiagnosticsReporting,
    window_id: WindowId,
    reason: &str,
    title: Option<&str>,
) {
    let mut private_fields = BTreeMap::new();
    if let Some(title) = title {
        private_fields.insert("title".into(), title.into());
    }
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        "window write refused",
        diagnostic_fields(window_id, Some(reason)),
        private_fields,
    ));
}

fn diagnostic_fields(window_id: WindowId, reason: Option<&str>) -> BTreeMap<String, String> {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    if let Some(reason) = reason {
        fields.insert("reason".into(), reason.into());
    }
    fields
}
