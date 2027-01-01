use super::super::FrameTransition;
use super::super::effect::LayoutEffect;
use super::super::report::{
    LayoutPassReport, LayoutWindowReason, LayoutWindowReport, LayoutWindowStatus,
};
use super::memory::LayoutMemory;
use crate::legacy::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, LogicalWindowId, Rect, WindowLimits,
};
use slat_core::MismatchProgress;
use std::collections::BTreeMap;

/// What one settled pass should do after it read a frame the already-applied
/// target does not match.
pub(in crate::legacy::layout) enum MismatchOutcome {
    /// Rewrite the target: this episode has progress (a new target or a new
    /// readback) or has not reached the bound yet.
    Retry(LayoutWindowReason),
    /// The application answered the same target with the same frame
    /// [`CLAMPED_RETRY_LIMIT`] times. Leave the window alone until the target
    /// or the readback changes, or the user asks for a Manual Reconcile.
    Clamped,
}

/// The per-pass facts a stalled write needs for its diagnostics and its
/// skipped-window projection.
pub(in crate::legacy::layout) struct MismatchReport<'a> {
    pub(in crate::legacy::layout) diagnostics: &'a dyn DiagnosticsReporting,
    pub(in crate::legacy::layout) limits: Option<WindowLimits>,
    pub(in crate::legacy::layout) transition: FrameTransition,
}

/// Decide and report one stalled write. Only the Maximize path still lands
/// through this: the settled path re-decided the same shape in its preview
/// (ticket 01 of ADR-0041) and its landing does the clamp accounting.
pub(in crate::legacy::layout) fn handle_mismatch(
    memory: &mut LayoutMemory,
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    live_frame: Option<Rect>,
    report_context: MismatchReport<'_>,
    report: &mut LayoutPassReport,
) -> MismatchOutcome {
    let MismatchReport {
        diagnostics,
        limits,
        transition,
    } = report_context;
    match memory.record_mismatch(window_id, effect, live_frame) {
        MismatchProgress::Retry { streak } => {
            report_frame_mismatch(
                diagnostics,
                window_id,
                effect,
                live_frame,
                limits,
                streak,
                report,
            );
            MismatchOutcome::Retry(LayoutWindowReason::GeometryMismatch)
        }
        MismatchProgress::Clamped { streak, first } => {
            if first {
                report_clamped(
                    diagnostics,
                    window_id,
                    effect,
                    live_frame,
                    limits,
                    streak,
                    report,
                );
            }
            report.skipped += 1;
            report.clamped_windows.push(window_id);
            report.window_results.push(LayoutWindowReport {
                window_id,
                transition,
                status: LayoutWindowStatus::Skipped(LayoutWindowReason::ApplicationClamped),
            });
            MismatchOutcome::Clamped
        }
    }
}

/// The one terminal line of a stalled-write episode. Later passes of the same
/// episode report nothing: the point of the bound is to stop the log noise as
/// well as the writes.
pub(in crate::legacy::layout) fn report_clamped(
    diagnostics: &dyn DiagnosticsReporting,
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    live_frame: Option<Rect>,
    limits: Option<WindowLimits>,
    retry_streak: usize,
    report: &mut LayoutPassReport,
) {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    fields.insert("expectedFrame".into(), format_rect(effect.frame()));
    fields.insert(
        "actualFrame".into(),
        live_frame
            .map(format_rect)
            .unwrap_or_else(|| "unreadable".into()),
    );
    fields.insert(
        "sizeLimits".into(),
        limits
            .map(format_limits)
            .unwrap_or_else(|| "unreadable".into()),
    );
    fields.insert("retryStreak".into(), retry_streak.to_string());
    fields.insert("giveUpReason".into(), "application-clamped".into());
    fields.insert("retryDecision".into(), "stop".into());
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        "window frame stays clamped after repeated writes",
        fields,
        BTreeMap::new(),
    ));
    report.errors += 1;
}

pub(in crate::legacy::layout) fn report_frame_mismatch(
    diagnostics: &dyn DiagnosticsReporting,
    window_id: LogicalWindowId,
    effect: LayoutEffect,
    live_frame: Option<Rect>,
    limits: Option<WindowLimits>,
    retry_streak: usize,
    report: &mut LayoutPassReport,
) {
    let message = if live_frame.is_none() {
        "window frame unreadable on consecutive passes"
    } else {
        "window frame not as requested on consecutive passes"
    };
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    fields.insert("expectedFrame".into(), format_rect(effect.frame()));
    fields.insert(
        "actualFrame".into(),
        live_frame
            .map(format_rect)
            .unwrap_or_else(|| "unreadable".into()),
    );
    fields.insert(
        "sizeLimits".into(),
        limits
            .map(format_limits)
            .unwrap_or_else(|| "unreadable".into()),
    );
    fields.insert("retryStreak".into(), retry_streak.to_string());
    fields.insert("giveUpReason".into(), "none".into());
    fields.insert("retryDecision".into(), "retry".into());
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        message,
        fields,
        BTreeMap::new(),
    ));
    report.errors += 1;
}

fn format_rect(rect: Rect) -> String {
    format!(
        "{:.1},{:.1},{:.1},{:.1}",
        rect.origin.x, rect.origin.y, rect.size.width, rect.size.height
    )
}

fn format_limits(limits: WindowLimits) -> String {
    format!(
        "min:{}x{},max:{}x{}",
        format_limit(limits.min_width, limits.min_width_known),
        format_limit(limits.min_height, limits.min_height_known),
        format_limit(limits.max_width, limits.max_width_known),
        format_limit(limits.max_height, limits.max_height_known)
    )
}

fn format_limit(value: Option<f64>, known: bool) -> String {
    match value {
        Some(value) => format!("{value:.1}"),
        None if known => "none".into(),
        None => "unknown".into(),
    }
}

pub(in crate::legacy::layout) fn report_error(
    diagnostics: &dyn DiagnosticsReporting,
    message: &str,
    window_id: LogicalWindowId,
    reason: String,
    title: Option<&str>,
    report: &mut LayoutPassReport,
) {
    emit_window_error(diagnostics, message, window_id, reason, title);
    report.errors += 1;
}

/// Emit one window-scoped error diagnostic without touching a pass report.
/// The settled preview runs before the report exists; its fact-read errors are
/// counted in [`SettledPreview::fact_read_errors`] and the landing adds them
/// to `report.errors`, keeping the count one per emitted diagnostic.
pub(in crate::legacy::layout) fn emit_window_error(
    diagnostics: &dyn DiagnosticsReporting,
    message: &str,
    window_id: LogicalWindowId,
    reason: String,
    title: Option<&str>,
) {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    if !reason.is_empty() {
        fields.insert("reason".into(), reason);
    }
    let mut private_fields = BTreeMap::new();
    if let Some(title) = title {
        private_fields.insert("title".into(), title.into());
    }
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        message,
        fields,
        private_fields,
    ));
}

pub(in crate::legacy::layout) fn report_standin_dismissal(
    report: &mut LayoutPassReport,
    window_id: LogicalWindowId,
) {
    if !report.standin_dismissals.contains(&window_id) {
        report.standin_dismissals.push(window_id);
    }
}
