use super::gap_reporter::EnumerationGapReporter;
use crate::accessibility;
use crate::appkit;
use crate::skylight;
use crate::window_snapshot::{InvalidationScope, WindowSnapshot, WindowSnapshotCache};
use slat_platform_api::legacy::{
    DiagnosticsReporting, LiveWindow, ProcessId, ReadError, Window, WindowFilterOptions, WindowId,
    WindowLimits,
};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// Production adapter implementing every read-only desktop capability port.
#[derive(Debug, Clone)]
pub struct SystemDesktop {
    pub(super) snapshots: WindowSnapshotCache,
    /// When the composition root supplies a desktop sink, one diagnostic per
    /// application per snapshot generation records an `AXWindows` read that
    /// came back empty while the application still owns real windows. Only the
    /// engine's desktop gets one; the stand-in presenter and snapshot worker
    /// read the same shared cache.
    pub(super) enumeration_gap_reporter: Option<Arc<EnumerationGapReporter>>,
    /// Set by the daemon while a newer Space-switch request is waiting in the
    /// override slot (immediate redirection, ADR-0039 third revision). An
    /// in-flight switch's readback watches it and stops waiting so the
    /// superseding switch can chain its steps from this switch's target; the
    /// posted gesture itself is never truncated.
    pub(super) switch_interrupt: Option<Arc<AtomicBool>>,
}

impl Default for SystemDesktop {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemDesktop {
    /// Test-probe hook for proving real NSRunningApplication activation.
    pub fn activate_application(&self, process_id: ProcessId) -> bool {
        appkit::activate_application_for_probe(process_id.0)
    }

    pub fn application_is_active(&self, process_id: ProcessId) -> bool {
        appkit::app_is_active(process_id.0)
    }

    /// Test-probe hook for the real Accessibility application-hidden attribute.
    pub fn set_application_hidden(
        &self,
        process_id: ProcessId,
        hidden: bool,
    ) -> Result<(), String> {
        let ax_result = accessibility::set_application_hidden(process_id, hidden);
        if ax_result.is_ok() && appkit::app_is_hidden(process_id.0) == hidden {
            self.invalidate_window_snapshot(InvalidationScope::Application(process_id));
            return Ok(());
        }
        ax_result?;
        let appkit_result = appkit::set_application_hidden(process_id.0, hidden);
        self.invalidate_window_snapshot(InvalidationScope::Application(process_id));
        if appkit_result? {
            Ok(())
        } else {
            Err(format!(
                "AppKit did not change hidden state for pid {} to {hidden}",
                process_id.0
            ))
        }
    }

    /// Every WindowServer bounds record, including this process's own and
    /// off-screen windows.
    ///
    /// [`WindowReading::window_rects`] is the engine's inventory: on-screen
    /// only, own-process excluded, and ordered front to back for occlusion
    /// decisions. A probe fixture is the opposite case -- the probe owns the
    /// window and the case deliberately covers off-screen candidates -- and
    /// its assertion must not depend on the shared AX snapshot generation this
    /// probe's own observer keeps retiring.
    ///
    /// This is a separate read, not a wider `window_rects`: it is
    /// `OptionAll`, whose order is not the WindowServer's stacking order, so a
    /// pointer or drag decision must never read it as "what is above what".
    pub fn window_bounds_inventory(&self) -> Result<Vec<Window>, ReadError> {
        crate::cg::enumerate_all()
    }

    /// The WindowServer's on-screen window records with no managed-window size
    /// filter.
    ///
    /// [`WindowReading::window_rects`](crate::WindowReading::window_rects)
    /// intentionally hides anything under 50 pt, which also hides the
    /// per-Space menu bar (`layer` 24, ~24 pt tall). The animation probe has
    /// to sample exactly that window, so it needs the unfiltered on-screen
    /// list. This is a read: it never caches or mutates.
    pub fn on_screen_window_records(&self) -> Result<Vec<Window>, ReadError> {
        crate::cg::enumerate_on_screen()
    }

    /// One window's Accessibility facts, read directly for a window the caller
    /// already named.
    ///
    /// [`WindowReading::live_window`] answers from the shared snapshot
    /// generation, and that generation only publishes when no window-fact
    /// notification arrives while a whole-session AX capture runs (ADR-0034).
    /// A full capture measured 1.1-1.9s on the reference host, so a caller that
    /// already knows `(pid, WindowId)` -- a probe that just proved identity
    /// from the WindowServer record -- can be starved of every generation it
    /// did not need. This reads only the named application's `AXWindow`.
    ///
    /// This is a Live Fact read in the ADR-0032 sense: it names its target, it
    /// is never cached, and a failure is reported as a failure. It is not an
    /// inventory substitute: an application absent from the active Space's
    /// `AXWindows` publishes no element here except through the focused/main
    /// window fallback.
    pub fn live_window_facts(&self, window: &Window) -> Result<LiveWindow, ReadError> {
        let Some(element) = accessibility::locate_window(window.pid, window.id)? else {
            return Err(ReadError::Platform(format!(
                "application {} published no AXWindow for #{}",
                window.pid.0, window.id.0
            )));
        };
        let facts = accessibility::read_facts(&element)?;
        let hidden = appkit::app_is_hidden(window.pid.0);
        Ok(accessibility::live_window(
            window.clone(),
            Some(&facts),
            hidden,
        ))
    }

    /// The WindowServer's own minimum/maximum size for one window, with the
    /// application's AX attribute limits filling only what SkyLight leaves
    /// unknown.
    ///
    /// Generation-free for the same reason as [`Self::live_window_facts`]:
    /// SkyLight answers per `CGWindowID`, and the AX fill is one window's read
    /// rather than a whole-session capture.
    pub fn live_window_limits(&self, window: &Window) -> Result<WindowLimits, ReadError> {
        let mut limits = match skylight::constraints(window.id) {
            Ok(limits) => limits,
            Err(error) => {
                // Without Accessibility there is no second source to fall
                // back on, and the caller should see the real reason.
                if !accessibility::accessibility_granted() {
                    return Err(error);
                }
                WindowLimits::unknown()
            }
        };
        if limits.all_known() {
            return Ok(limits);
        }
        let Some(element) = accessibility::locate_window(window.pid, window.id)? else {
            return if limits.any_known() {
                Ok(limits)
            } else {
                Err(ReadError::Platform(format!(
                    "no size constraints for #{}: WindowServer reported none and application {} published no AXWindow",
                    window.id.0, window.pid.0
                )))
            };
        };
        let facts = accessibility::read_facts(&element)?;
        accessibility::apply_attribute_limits(&mut limits, &facts);
        if limits.any_known() {
            Ok(limits)
        } else {
            Err(ReadError::Platform(format!(
                "no size constraints for #{}",
                window.id.0
            )))
        }
    }
}

impl SystemDesktop {
    pub fn new() -> Self {
        Self {
            snapshots: WindowSnapshotCache::shared(),
            enumeration_gap_reporter: None,
            switch_interrupt: None,
        }
    }

    /// A desktop that records each snapshot generation's enumeration gaps and, once
    /// per application, a refused `AXEnhancedUserInterface` write.
    ///
    /// `AXWindows` answers with the active Space's windows only, so an
    /// application whose windows are elsewhere is silently unenumerated. The
    /// engine's desktop owns the `desktop` diagnostic category and is the one
    /// that reads every generation, so it is the one that reports them.
    pub fn with_diagnostics(diagnostics: Arc<dyn DiagnosticsReporting + Send + Sync>) -> Self {
        accessibility::install_enhanced_ui_diagnostics(Arc::clone(&diagnostics));
        Self {
            snapshots: WindowSnapshotCache::shared(),
            enumeration_gap_reporter: Some(Arc::new(EnumerationGapReporter::new(diagnostics))),
            switch_interrupt: None,
        }
    }

    /// Wire the daemon's "a newer switch request is pending" flag into this
    /// desktop's Space-switch readback. Without it the readback always rides
    /// out its full budget, which is correct for callers with no override
    /// path (probes, the CLI's own reads).
    pub fn set_switch_interrupt(&mut self, interrupt: Option<Arc<AtomicBool>>) {
        self.switch_interrupt = interrupt;
    }

    pub(super) fn invalidate_window_snapshot(&self, scope: InvalidationScope) {
        self.snapshots.invalidate(scope);
    }

    pub(super) fn report_enumeration_gaps(&self, snapshot: &WindowSnapshot) {
        if let Some(reporter) = &self.enumeration_gap_reporter {
            reporter.report(snapshot.request_id, &snapshot.enumeration_gaps);
            reporter.report_inventory(snapshot);
        }
    }
}

pub(super) fn snapshot_window_error(
    snapshot: &WindowSnapshot,
    window_id: WindowId,
    pid: ProcessId,
) -> Option<ReadError> {
    snapshot.error_for_window(window_id, pid).cloned()
}

/// Apply the standard-window filter within one published snapshot.
///
/// The caller has already checked `AXIsProcessTrusted`, and `capture` refuses
/// to publish a generation when that preflight fails. A denial recorded for one
/// PID or one window therefore describes that application's tree being closed
/// to this process, not the caller losing Accessibility. Those windows are
/// unreadable and are skipped while the rest of the inventory stays available;
/// `errors_by_pid` keeps one diagnostic fact per denied PID rather than one
/// error per window. Only a generation in which every candidate is denied still
/// reports the global error, because nothing then distinguishes it from a real
/// loss of permission.
pub(super) fn select_standard_windows(
    snapshot: &WindowSnapshot,
    candidates: Vec<Window>,
    filter: WindowFilterOptions,
    own_process: ProcessId,
) -> Result<Vec<Window>, ReadError> {
    let total = candidates.len();
    let check_denials = snapshot.has_accessibility_denials();
    let mut denied = 0usize;
    let mut selected = Vec::with_capacity(total);
    for window in candidates {
        if check_denials && snapshot.window_is_accessibility_denied(window.id, window.pid) {
            denied += 1;
            continue;
        }
        let facts = snapshot.facts_by_window.get(&window.id);
        let standard = facts.and_then(accessibility::is_standard_window);
        let accessibility_frame = facts.and_then(|facts| facts.frame);
        if filter.allows(&window, own_process, standard, accessibility_frame) {
            selected.push(window);
        }
    }
    if total > 0 && denied == total {
        return Err(ReadError::AccessibilityDenied);
    }
    Ok(selected)
}
