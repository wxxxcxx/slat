use super::types::{RefreshTarget, ResizeCompletion, SnapshotWorkerEvent};
use spool_domain::{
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
    let live = desktop.live_window(target.window_id).ok().flatten()?;
    target.title = live.title.clone();
    let needs_resize = target
        .resized_ratio
        .is_none_or(|ratio| (ratio - target.target.target_aspect_ratio).abs() > 0.02);
    if needs_resize && !target.resize_requested {
        let origin = live.frame?.origin;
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
    match capture.capture(target.window_id) {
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
            if diagnostics.is_enabled(DiagnosticLevel::Debug) {
                diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Debug,
                    "window capture unavailable",
                    diagnostic_fields(target.window_id, Some(&reason)),
                    BTreeMap::new(),
                ));
            }
            Some(SnapshotWorkerEvent::Unavailable {
                window_id: target.window_id,
                generation: target.generation,
            })
        }
    }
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
