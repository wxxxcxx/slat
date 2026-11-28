use super::window_snapshot::InvalidationScope;
use spool_domain::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayAndSpaceReading, DisplayId,
    DisplayInfo, LiveWindow, PermissionReading, PermissionStatus, PointerReading, PointerWriting,
    ProcessId, ReadError, SpaceId, SpaceInfo, SpaceSwitchOutcome, SpaceSwitching, Window,
    WindowFact, WindowFilterOptions, WindowId, WindowLimits, WindowLimitsAvailability,
    WindowReading, WindowSpaceMoveOutcome, WindowSpaceMoving,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Production adapter implementing every read-only desktop capability port.
#[derive(Debug, Clone)]
pub struct SystemDesktop {
    snapshots: super::window_snapshot::WindowSnapshotCache,
    /// When the composition root supplies a desktop sink, one diagnostic per
    /// application per snapshot generation records an `AXWindows` read that
    /// came back empty while the application still owns real windows. Only the
    /// engine's desktop gets one; the stand-in presenter and snapshot worker
    /// read the same shared cache.
    enumeration_gap_reporter: Option<Arc<EnumerationGapReporter>>,
    /// Set by the daemon while a newer Space-switch request is waiting in the
    /// override slot (immediate redirection, ADR-0039 third revision). An
    /// in-flight switch's readback watches it and stops waiting so the
    /// superseding switch can chain its steps from this switch's target; the
    /// posted gesture itself is never truncated.
    switch_interrupt: Option<Arc<AtomicBool>>,
}

/// Records the snapshot generations' `AXWindows` enumeration gaps.
///
/// A generation is read once per visible display, so the generation id is the
/// bound the diagnostic needs: one line per application per snapshot, never one
/// per read or per window.
struct EnumerationGapReporter {
    diagnostics: Arc<dyn DiagnosticsReporting + Send + Sync>,
    reported: Mutex<HashSet<(u64, ProcessId)>>,
    /// The newest generation whose WindowServer inventory cost was reported.
    inventory_reported: Mutex<Option<u64>>,
}

impl std::fmt::Debug for EnumerationGapReporter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EnumerationGapReporter")
            .finish_non_exhaustive()
    }
}

impl EnumerationGapReporter {
    fn new(diagnostics: Arc<dyn DiagnosticsReporting + Send + Sync>) -> Self {
        Self {
            diagnostics,
            reported: Mutex::new(HashSet::new()),
            inventory_reported: Mutex::new(None),
        }
    }

    /// One `Notice` for a generation whose WindowServer inventory read left
    /// less than one application's slice.
    ///
    /// The inventory read is synchronous and cannot be interrupted, so when it
    /// is slow it is charged to the generation budget and is the reason that
    /// generation read fewer applications. The line exists to explain that
    /// state instead of leaving the missing facts unexplained.
    fn report_inventory(&self, snapshot: &super::window_snapshot::WindowSnapshot) {
        if !snapshot.inventory_starved_pids() {
            return;
        }
        let mut reported = self
            .inventory_reported
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *reported == Some(snapshot.request_id) {
            return;
        }
        *reported = Some(snapshot.request_id);
        let mut fields = BTreeMap::new();
        fields.insert(
            "inventory_ms".into(),
            format!("{:.1}", snapshot.inventory_elapsed.as_secs_f64() * 1000.0),
        );
        self.diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            "WindowServer inventory spent the capture budget and cannot be interrupted",
            fields,
            BTreeMap::new(),
        ));
    }

    /// One aggregated `Notice` per generation, plus one `Debug` line per
    /// application that generation has not reported yet.
    ///
    /// Generations are event-driven (activation, launch, quit, hide, Space
    /// change, write invalidation), so staying on one Space used to repeat the
    /// same per-application `Notice` for every generation. The gap still
    /// explains where retained facts come from, but its value is the state
    /// change, not the repetition: the summary carries the count and PIDs, and
    /// per-application detail stays at `Debug`.
    fn report(
        &self,
        snapshot_generation: u64,
        gaps: &[super::window_snapshot::WindowEnumerationGap],
    ) {
        if gaps.is_empty() {
            return;
        }
        let mut reported = self
            .reported
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Only the newest generation can still be read; older entries can
        // never suppress a later report, so drop them instead of growing.
        reported.retain(|(generation, _)| *generation == snapshot_generation);
        let fresh = gaps
            .iter()
            .filter(|gap| reported.insert((snapshot_generation, gap.pid)))
            .collect::<Vec<_>>();
        if fresh.is_empty() {
            return;
        }

        let mut summary = BTreeMap::new();
        summary.insert("count".into(), fresh.len().to_string());
        summary.insert(
            "pids".into(),
            fresh
                .iter()
                .map(|gap| gap.pid.0.to_string())
                .collect::<Vec<_>>()
                .join(","),
        );
        self.diagnostics.report(DiagnosticEvent::new(
            DiagnosticLevel::Notice,
            "AXWindows left windows unenumerated: they are on another Space or the enumeration has not caught up",
            summary,
            BTreeMap::new(),
        ));

        for gap in fresh {
            let mut fields = BTreeMap::new();
            fields.insert("pid".into(), gap.pid.0.to_string());
            fields.insert("windows".into(), gap.real_windows.to_string());
            fields.insert("on_screen".into(), gap.on_screen_windows.to_string());
            fields.insert("enumerated".into(), gap.enumerated_windows.to_string());
            fields.insert("reason".into(), gap.reason.as_str().into());
            self.diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Debug,
                "AXWindows did not enumerate every on-screen window of this application",
                fields,
                BTreeMap::new(),
            ));
        }
    }
}

impl Default for SystemDesktop {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemDesktop {
    /// Test-probe hook for proving real NSRunningApplication activation.
    pub fn activate_application(&self, process_id: ProcessId) -> bool {
        super::appkit::activate_application_for_probe(process_id.0)
    }

    pub fn application_is_active(&self, process_id: ProcessId) -> bool {
        super::appkit::app_is_active(process_id.0)
    }

    /// Test-probe hook for the real Accessibility application-hidden attribute.
    pub fn set_application_hidden(
        &self,
        process_id: ProcessId,
        hidden: bool,
    ) -> Result<(), String> {
        let ax_result = super::accessibility::set_application_hidden(process_id, hidden);
        if ax_result.is_ok() && super::appkit::app_is_hidden(process_id.0) == hidden {
            self.invalidate_window_snapshot(InvalidationScope::Application(process_id));
            return Ok(());
        }
        ax_result?;
        let appkit_result = super::appkit::set_application_hidden(process_id.0, hidden);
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
        super::cg::enumerate_all()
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
        super::cg::enumerate_on_screen()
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
        let Some(element) = super::accessibility::locate_window(window.pid, window.id)? else {
            return Err(ReadError::Platform(format!(
                "application {} published no AXWindow for #{}",
                window.pid.0, window.id.0
            )));
        };
        let facts = super::accessibility::read_facts(&element)?;
        let hidden = super::appkit::app_is_hidden(window.pid.0);
        Ok(super::accessibility::live_window(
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
        let mut limits = match super::skylight::constraints(window.id) {
            Ok(limits) => limits,
            Err(error) => {
                // Without Accessibility there is no second source to fall
                // back on, and the caller should see the real reason.
                if !super::accessibility::accessibility_granted() {
                    return Err(error);
                }
                WindowLimits::unknown()
            }
        };
        if limits.all_known() {
            return Ok(limits);
        }
        let Some(element) = super::accessibility::locate_window(window.pid, window.id)? else {
            return if limits.any_known() {
                Ok(limits)
            } else {
                Err(ReadError::Platform(format!(
                    "no size constraints for #{}: WindowServer reported none and application {} published no AXWindow",
                    window.id.0, window.pid.0
                )))
            };
        };
        let facts = super::accessibility::read_facts(&element)?;
        super::accessibility::apply_attribute_limits(&mut limits, &facts);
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
            snapshots: super::window_snapshot::WindowSnapshotCache::shared(),
            enumeration_gap_reporter: None,
            switch_interrupt: None,
        }
    }

    /// A desktop that records each snapshot generation's enumeration gaps.
    ///
    /// `AXWindows` answers with the active Space's windows only, so an
    /// application whose windows are elsewhere is silently unenumerated. The
    /// engine's desktop owns the `desktop` diagnostic category and is the one
    /// that reads every generation, so it is the one that reports them.
    pub fn with_diagnostics(diagnostics: Arc<dyn DiagnosticsReporting + Send + Sync>) -> Self {
        Self {
            snapshots: super::window_snapshot::WindowSnapshotCache::shared(),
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

    fn invalidate_window_snapshot(&self, scope: InvalidationScope) {
        self.snapshots.invalidate(scope);
    }

    fn report_enumeration_gaps(&self, snapshot: &super::window_snapshot::WindowSnapshot) {
        if let Some(reporter) = &self.enumeration_gap_reporter {
            reporter.report(snapshot.request_id, &snapshot.enumeration_gaps);
            reporter.report_inventory(snapshot);
        }
    }
}

fn snapshot_window_error(
    snapshot: &super::window_snapshot::WindowSnapshot,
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
fn select_standard_windows(
    snapshot: &super::window_snapshot::WindowSnapshot,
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
        let standard = facts.and_then(super::accessibility::is_standard_window);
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

impl PermissionReading for SystemDesktop {
    fn permissions(&self) -> PermissionStatus {
        PermissionStatus {
            accessibility_granted: super::accessibility::accessibility_granted(),
            screen_capture_granted: super::cg::screen_capture_granted(),
        }
    }
}

impl WindowReading for SystemDesktop {
    fn windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        if !super::accessibility::accessibility_granted() {
            return Err(ReadError::AccessibilityDenied);
        }
        let display_bounds = match display {
            Some(display_id) => self
                .displays()?
                .into_iter()
                .find(|display| &display.id == display_id)
                .map(|display| display.frame),
            None => None,
        };
        let own_process = ProcessId(std::process::id() as i32);
        let snapshot = self.snapshots.current()?;
        self.report_enumeration_gaps(&snapshot);
        let candidates = snapshot
            .windows
            .iter()
            .filter(|window| {
                display_bounds.is_none_or(|bounds| rects_intersect(bounds, window.cg_bounds))
                    && filter.allows_metadata(window, own_process)
            })
            .cloned()
            .collect::<Vec<_>>();

        // Restore's broad inventory must stay a cheap WindowServer scan.
        if !filter.standard_windows_only {
            return Ok(candidates);
        }
        select_standard_windows(&snapshot, candidates, filter, own_process)
    }

    /// A broad inventory is a WindowServer scan, so it must not depend on the
    /// shared AX snapshot generation. The window writes and Space events that
    /// precede an explicit pointer press routinely invalidate that generation,
    /// and a background capture can take longer than any wait a press may
    /// afford. Enumerating CoreGraphics directly keeps the grab: only identity
    /// and bounds facts are needed to decide which window sits in front of a
    /// Slot.
    ///
    /// The order of these records is part of the contract: Slot Drag reads the
    /// list as the occlusion order ("everything before a Slot's window covers
    /// it"). It must therefore come from [`super::cg::enumerate_on_screen`],
    /// the one CoreGraphics list kept in front-to-back stacking order. The
    /// `OptionAll` list also contains off-screen windows and does not keep its
    /// on-screen entries in stacking order, so filtering it by `is_on_screen`
    /// cannot recover the order. A read that genuinely needs off-screen
    /// records belongs to [`Self::window_bounds_inventory`], never this port.
    fn window_rects(&self, display: Option<&DisplayId>) -> Result<Vec<Window>, ReadError> {
        if !super::accessibility::accessibility_granted() {
            return Err(ReadError::AccessibilityDenied);
        }
        let display_bounds = match display {
            Some(display_id) => self
                .displays()?
                .into_iter()
                .find(|display| &display.id == display_id)
                .map(|display| display.frame),
            None => None,
        };
        let own_process = ProcessId(std::process::id() as i32);
        let filter = WindowFilterOptions::on_screen_any_window();
        Ok(super::cg::enumerate_on_screen()?
            .into_iter()
            .filter(|window| {
                display_bounds.is_none_or(|bounds| rects_intersect(bounds, window.cg_bounds))
                    && filter.allows_metadata(window, own_process)
            })
            .collect())
    }

    /// A pointer hit test asks which window owns a press, so this process's own
    /// windows belong in the answer: the stand-in under the pointer is one of
    /// them. CoreGraphics metadata needs neither Accessibility nor a snapshot
    /// generation. The enumeration must be `OptionOnScreenOnly`: that is the
    /// CoreGraphics list whose order is the WindowServer's own front to back
    /// stacking, which is what "topmost under the pointer" means. `OptionAll`
    /// is not in that order -- an on-screen window can precede one that is
    /// actually in front of it -- so filtering it by `is_on_screen` does not
    /// recover the order.
    fn window_hit_test_order(&self) -> Result<Vec<Window>, ReadError> {
        Ok(super::cg::enumerate_on_screen()?
            .into_iter()
            .filter(|window| window.is_on_screen)
            .collect())
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        let snapshot = self.snapshots.current()?;
        let Some(window) = snapshot.windows_by_id.get(&window_id).cloned() else {
            return Ok(None);
        };
        if let Some(error) = snapshot_window_error(&snapshot, window_id, window.pid) {
            return Err(error);
        }
        let facts = snapshot.facts_by_window.get(&window.id);
        let hidden = snapshot
            .hidden_by_pid
            .get(&window.pid)
            .copied()
            .unwrap_or(false);
        Ok(Some(super::accessibility::live_window(
            window, facts, hidden,
        )))
    }

    /// The appeared-window fast path's read: identify the window from the
    /// WindowServer's own record, then read only that application's
    /// `AXWindow`.
    ///
    /// Deliberately independent of the shared snapshot generation. The
    /// `AXWindowCreated` notification that triggers this read invalidates that
    /// generation, and republishing it costs a whole-session `AXWindows`
    /// capture -- measured at 1.1-1.9s when one system XPC service stops
    /// answering. Waiting for it here would reproduce the very lag the fast
    /// path removes.
    ///
    /// The geometry the target is judged against is the WindowServer's bounds,
    /// not the Accessibility frame. Accessibility answers a write with the
    /// requested value before the compositor has committed it, so a frame read
    /// from it can claim a window is already in place while it is still
    /// visible where the application put it. ADR-0032 already sets this
    /// precedence for window size; the compositor is the truth for a decision
    /// whose whole purpose is to avoid a redundant or a missing write.
    fn live_window_read_now(
        &self,
        window_id: WindowId,
    ) -> Result<Option<spool_domain::LiveWindowRead>, ReadError> {
        let Some(window) = super::cg::window_record(window_id)
            .map_err(|error| ReadError::Platform(error.to_string()))?
        else {
            return Ok(None);
        };
        let mut live = SystemDesktop::live_window_facts(self, &window)?;
        if let Some(bounds) = window.cg_bounds {
            live.frame = Some(bounds);
        }
        // Layout falls back to unconstrained limits for an unreadable limit
        // read, so the fast path must compute the same target instead of
        // refusing to run.
        let limits = SystemDesktop::live_window_limits(self, &window)
            .unwrap_or_else(|_| WindowLimits::unconstrained());
        Ok(Some(spool_domain::LiveWindowRead { live, limits }))
    }

    fn latest_window_fact(&self, window_id: WindowId) -> Option<WindowFact> {
        self.snapshots
            .recent_window_fact(window_id)
            .map(|fact| WindowFact {
                frame: fact.frame,
                is_full_screen: fact.is_full_screen,
            })
    }

    fn recent_window_snapshot(
        &self,
        window_id: WindowId,
    ) -> Option<spool_domain::RecentWindowSnapshot> {
        self.snapshots.recent_window_snapshot(window_id)
    }

    fn recent_focused_window(&self) -> Option<LiveWindow> {
        self.snapshots.recent_focused_window().map(|focused| {
            super::accessibility::live_window(focused.window, Some(&focused.facts), focused.hidden)
        })
    }

    fn live_windows(
        &self,
        window_ids: &[WindowId],
    ) -> Vec<(WindowId, Result<Option<LiveWindow>, ReadError>)> {
        if !super::accessibility::accessibility_granted() {
            return window_ids
                .iter()
                .map(|window_id| (*window_id, Err(ReadError::AccessibilityDenied)))
                .collect();
        }
        let snapshot = match self.snapshots.current() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                return window_ids
                    .iter()
                    .map(|window_id| (*window_id, Err(error.clone())))
                    .collect();
            }
        };
        self.report_enumeration_gaps(&snapshot);
        window_ids
            .iter()
            .map(|window_id| {
                let Some(window) = snapshot.windows_by_id.get(window_id).cloned() else {
                    return (*window_id, Ok(None));
                };
                if let Some(error) = snapshot_window_error(&snapshot, *window_id, window.pid) {
                    return (*window_id, Err(error));
                }
                let facts = snapshot.facts_by_window.get(window_id);
                let hidden = snapshot
                    .hidden_by_pid
                    .get(&window.pid)
                    .copied()
                    .unwrap_or(false);
                let result = Ok(Some(super::accessibility::live_window(
                    window, facts, hidden,
                )));
                (*window_id, result)
            })
            .collect()
    }

    fn prepare_window_snapshot(&self) -> bool {
        self.snapshots.prepare()
    }

    fn ensure_window_snapshot(&self) {
        self.snapshots.ensure_ready();
    }

    /// The compositor's frame, read straight from CoreGraphics. Deliberately
    /// independent of the AX snapshot generation: restore needs this right
    /// after a write, when that generation is invalid, and it needs it for a
    /// window in another Space that AX cannot enumerate.
    fn window_server_frame(&self, window_id: WindowId) -> Option<spool_domain::Rect> {
        super::cg::window_by_id(window_id)
            .ok()
            .flatten()
            .and_then(|window| window.cg_bounds)
    }

    fn commit_window_snapshot(&self) {
        self.snapshots.commit();
    }

    /// A synchronous AX read, called only from the reconcile boundary. The
    /// WindowServer record supplies the owning process without waiting for a
    /// fresh AX snapshot generation.
    fn control_capabilities(
        &self,
        window_id: WindowId,
    ) -> Result<Option<spool_domain::StandInControlCapabilities>, ReadError> {
        let Some(pid) = super::cg::window_by_id(window_id)
            .map_err(|error| ReadError::Platform(error.to_string()))?
            .map(|window| window.pid)
        else {
            return Ok(None);
        };
        super::accessibility::control_capabilities(pid, window_id)
    }

    fn control_state(
        &self,
        window_id: WindowId,
    ) -> Result<Option<spool_domain::WindowControlState>, ReadError> {
        let Some(pid) = super::cg::window_by_id(window_id)
            .map_err(|error| ReadError::Platform(error.to_string()))?
            .map(|window| window.pid)
        else {
            return Ok(None);
        };
        super::accessibility::control_state(pid, window_id)
    }

    /// The size-limit source is a property of the AX attribute set, not of a
    /// snapshot, so it answers even before the first window is read. The
    /// answer starts `Unknown` and becomes `WindowServerOnly` once the first
    /// per-process probe has seen `kAXErrorAttributeUnsupported`.
    fn window_limits_availability(&self) -> WindowLimitsAvailability {
        super::accessibility::window_limits_availability()
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        let snapshot = self.snapshots.current()?;
        let Some(window) = snapshot.windows_by_id.get(&window_id) else {
            return Err(ReadError::Platform(format!(
                "window #{} no longer exists",
                window_id.0
            )));
        };
        if let Some(error) = snapshot_window_error(&snapshot, window_id, window.pid) {
            return Err(error);
        }
        let facts = snapshot
            .facts_by_window
            .get(&window_id)
            .cloned()
            .unwrap_or_default();
        match super::skylight::constraints(window_id) {
            Ok(mut limits) => {
                super::accessibility::apply_attribute_limits(&mut limits, &facts);
                Ok(limits)
            }
            Err(error) => {
                let mut limits = WindowLimits::unknown();
                super::accessibility::apply_attribute_limits(&mut limits, &facts);
                if !limits.any_known() {
                    Err(error)
                } else {
                    Ok(limits)
                }
            }
        }
    }

    /// Answers from the shared snapshot's per-pid generation.
    ///
    /// A pid the readable generation does not describe has no established
    /// fact, so this answers `Err`; only the application's own answer is
    /// `Ok(None)`.
    fn application_bundle_id(&self, pid: ProcessId) -> Result<Option<String>, ReadError> {
        let snapshot = self.snapshots.current()?;
        snapshot
            .bundle_ids_by_pid
            .get(&pid)
            .cloned()
            .unwrap_or_else(|| {
                Err(ReadError::Unavailable(format!(
                    "no application fact for pid {}",
                    pid.0
                )))
            })
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        let snapshot = self.snapshots.current()?;
        let Some(focused) = snapshot.focused.clone()? else {
            return Ok(None);
        };
        let mut window = snapshot
            .windows_by_id
            .get(&focused.window_id)
            .cloned()
            .unwrap_or(Window {
                id: focused.window_id,
                pid: focused.pid,
                app_name: None,
                layer: spool_domain::WindowLayer::Normal,
                is_on_screen: true,
                snapshot: None,
                cg_bounds: None,
            });
        window.pid = focused.pid;
        let hidden = snapshot
            .hidden_by_pid
            .get(&focused.pid)
            .copied()
            .unwrap_or(false);
        Ok(Some(super::accessibility::live_window(
            window,
            Some(&focused.facts),
            hidden,
        )))
    }

    /// The event-time focus fact bypasses the cached snapshot generation:
    /// `ApplicationActivated` arrives before the full inventory that carries
    /// `focused` is re-captured, so the two cheap AX reads are made directly.
    ///
    /// The read is written through to the retained background fact. The engine
    /// loop's pending-snapshot path reads that fact every tick; leaving it at
    /// the previous application would make the slow path undo this answer.
    fn focused_window_now(&self) -> Result<Option<LiveWindow>, ReadError> {
        // Reserve the sequence before the AX read: the notification reader
        // shares the retained fact, so the read that started later owns it.
        let seq = self.snapshots.reserve_focus_read_seq();
        let focused = super::accessibility::focused_live_window()?;
        self.snapshots.note_live_focused(seq, focused.as_ref());
        Ok(focused)
    }

    fn window_ids_at(&self, point: spool_domain::Point) -> Result<Vec<WindowId>, ReadError> {
        let snapshot = self.snapshots.current()?;
        Ok(snapshot
            .windows
            .iter()
            .filter(|window| {
                window
                    .cg_bounds
                    .is_some_and(|bounds| spool_domain::contains_point(bounds, point))
            })
            .map(|window| window.id)
            .collect())
    }
}

impl DisplayAndSpaceReading for SystemDesktop {
    fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
        let screens = super::appkit::displays().map_err(ReadError::Unavailable)?;
        let managed = super::skylight::managed_display_spaces().ok();
        let managed_by_id: HashMap<_, _> = managed
            .as_ref()
            .map(|entries| {
                entries
                    .iter()
                    .map(|entry| (entry.display_id.0.clone(), entry))
                    .collect()
            })
            .unwrap_or_default();
        Ok(screens
            .into_iter()
            .map(|screen| {
                let screen_id = screen.display_id.clone();
                let matched = screen_id
                    .as_ref()
                    .and_then(|id| managed_by_id.get(&id.0).copied())
                    .or_else(|| {
                        screen
                            .is_main
                            .then(|| managed_by_id.get("Main").copied())
                            .flatten()
                    });
                let spaces = matched.map(|entry| {
                    entry
                        .spaces
                        .iter()
                        .map(|(space_id, kind)| SpaceInfo {
                            id: *space_id,
                            kind: *kind,
                        })
                        .collect::<Vec<_>>()
                });
                DisplayInfo {
                    id: matched
                        .map(|entry| entry.display_id.clone())
                        .or(screen_id)
                        .unwrap_or_else(|| DisplayId(screen.name.clone())),
                    frame: screen.frame,
                    visible_frame: screen.visible_frame,
                    menu_bar_height: screen.menu_bar_height,
                    spaces,
                    current_space: matched.and_then(|entry| entry.current_space),
                    name: screen.name,
                    is_active: screen.is_main,
                }
            })
            .collect())
    }

    fn spaces(&self, display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        Ok(self
            .displays()?
            .into_iter()
            .find(|candidate| &candidate.id == display)
            .and_then(|candidate| {
                candidate
                    .spaces
                    .map(|spaces| spaces.into_iter().map(|space| space.id).collect())
            }))
    }

    fn current_space(&self, display: &DisplayId) -> Result<Option<SpaceId>, ReadError> {
        Ok(self
            .displays()?
            .into_iter()
            .find(|candidate| &candidate.id == display)
            .and_then(|candidate| candidate.current_space))
    }

    fn menu_bar_height(&self, display: &DisplayId) -> Result<Option<f64>, ReadError> {
        Ok(self
            .displays()?
            .into_iter()
            .find(|candidate| &candidate.id == display)
            .map(|candidate| candidate.menu_bar_height))
    }

    fn active_space(&self) -> Result<Option<SpaceId>, ReadError> {
        super::skylight::active_space().map(Some)
    }

    fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        super::skylight::spaces_for_window(window_id).map(Some)
    }
}

impl PointerReading for SystemDesktop {
    fn pointer_location(&self) -> Result<spool_domain::Point, ReadError> {
        super::appkit::pointer_location().map_err(ReadError::Unavailable)
    }
}

impl PointerWriting for SystemDesktop {
    fn warp_pointer(&self, point: spool_domain::Point) -> Result<(), ReadError> {
        let result = objc2_core_graphics::CGWarpMouseCursorPosition(
            objc2_core_foundation::CGPoint::new(point.x, point.y),
        );
        if result == objc2_core_graphics::CGError::Success {
            Ok(())
        } else {
            Err(ReadError::Platform(format!(
                "CGWarpMouseCursorPosition returned {result:?}"
            )))
        }
    }
}

impl WindowSpaceMoving for SystemDesktop {
    fn move_windows_to_space(
        &self,
        window_ids: &[WindowId],
        space: SpaceId,
    ) -> WindowSpaceMoveOutcome {
        let outcome = super::window_space_worker::move_windows_to_space(window_ids, space);
        self.invalidate_window_snapshot(InvalidationScope::Inventory);
        outcome
    }
}

impl SpaceSwitching for SystemDesktop {
    fn switch_space(
        &self,
        space: SpaceId,
        display: &DisplayId,
        mode: spool_domain::SpaceSwitchAnimation,
        duration_ms: u32,
        origin: Option<SpaceId>,
    ) -> SpaceSwitchOutcome {
        let outcome = match &self.switch_interrupt {
            Some(flag) => {
                super::skylight::switch_space(space, display, mode, duration_ms, origin, &|| {
                    flag.load(Ordering::Relaxed)
                })
            }
            None => {
                super::skylight::switch_space(space, display, mode, duration_ms, origin, &|| false)
            }
        };
        self.invalidate_window_snapshot(InvalidationScope::Inventory);
        outcome
    }
}

fn rects_intersect(display: spool_domain::Rect, window: Option<spool_domain::Rect>) -> bool {
    let Some(window) = window else {
        return false;
    };
    window.origin.x < display.origin.x + display.size.width
        && window.origin.x + window.size.width > display.origin.x
        && window.origin.y < display.origin.y + display.size.height
        && window.origin.y + window.size.height > display.origin.y
}

#[cfg(test)]
mod tests {
    use super::{EnumerationGapReporter, select_standard_windows};
    use crate::accessibility::AXWindowFacts;
    use crate::window_snapshot::{EnumerationGapReason, WindowEnumerationGap, WindowSnapshot};
    use spool_domain::{
        DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, ProcessId, ReadError, Rect, Window,
        WindowFilterOptions, WindowId, WindowLayer,
    };
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    fn window(id: u32, pid: i32) -> Window {
        Window {
            id: WindowId(id),
            pid: ProcessId(pid),
            app_name: None,
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(Rect::new(0.0, 0.0, 300.0, 200.0)),
        }
    }

    fn standard_facts() -> AXWindowFacts {
        AXWindowFacts {
            subrole: Some("AXStandardWindow".into()),
            ..Default::default()
        }
    }

    fn snapshot(
        windows: Vec<Window>,
        facts_by_window: HashMap<WindowId, AXWindowFacts>,
        errors_by_pid: HashMap<ProcessId, ReadError>,
        errors_by_window: HashMap<WindowId, ReadError>,
    ) -> WindowSnapshot {
        let windows_by_id = windows
            .iter()
            .cloned()
            .map(|window| (window.id, window))
            .collect();
        WindowSnapshot {
            captured_at: Instant::now(),
            request_id: 1,
            invalidation_epoch: 0,
            windows,
            windows_by_id,
            facts_by_window,
            facts_read_seq: HashMap::new(),
            facts_age_by_window: HashMap::new(),
            errors_by_window,
            errors_by_pid,
            enumeration_gaps: Vec::new(),
            hidden_by_pid: HashMap::new(),
            bundle_ids_by_pid: HashMap::new(),
            focused: Ok(None),
            capture_error: None,
            inventory_elapsed: std::time::Duration::ZERO,
        }
    }

    fn select(snapshot: &WindowSnapshot) -> Result<Vec<Window>, ReadError> {
        select_standard_windows(
            snapshot,
            snapshot.windows.clone(),
            WindowFilterOptions::standard_visible(),
            ProcessId(999),
        )
    }

    #[test]
    fn one_denied_pid_does_not_fail_the_standard_enumeration() {
        let readable = window(1, 11);
        let denied = window(2, 22);
        let denied_sibling = window(3, 22);
        let snapshot = snapshot(
            vec![readable.clone(), denied, denied_sibling],
            HashMap::from([(WindowId(1), standard_facts())]),
            HashMap::from([(ProcessId(22), ReadError::AccessibilityDenied)]),
            HashMap::new(),
        );

        assert_eq!(
            select(&snapshot).expect("a single denied PID must not fail the batch"),
            vec![readable],
            "windows owned by the denied PID are skipped; every readable window survives"
        );
        assert_eq!(
            snapshot.denied_pid_count(),
            1,
            "the denial is recorded once per PID"
        );
    }

    #[test]
    fn a_window_level_denial_is_skipped_not_fatal() {
        let readable = window(1, 11);
        let denied = window(2, 22);
        let snapshot = snapshot(
            vec![readable.clone(), denied],
            HashMap::from([(WindowId(1), standard_facts())]),
            HashMap::new(),
            HashMap::from([(WindowId(2), ReadError::AccessibilityDenied)]),
        );

        assert_eq!(
            select(&snapshot).expect("window denial must not fail the batch"),
            vec![readable]
        );
    }

    #[test]
    fn every_candidate_denied_still_reports_a_global_denial() {
        let snapshot = snapshot(
            vec![window(2, 22), window(3, 22)],
            HashMap::new(),
            HashMap::from([(ProcessId(22), ReadError::AccessibilityDenied)]),
            HashMap::new(),
        );

        assert_eq!(select(&snapshot), Err(ReadError::AccessibilityDenied));
    }

    #[test]
    fn a_non_denial_error_keeps_the_historical_layer_fallback() {
        let timed_out = window(1, 11);
        let snapshot = snapshot(
            vec![timed_out.clone()],
            HashMap::new(),
            HashMap::from([(ProcessId(11), ReadError::Timeout("AXWindows".into()))]),
            HashMap::new(),
        );

        assert_eq!(
            select(&snapshot).expect("a timeout is not a permission denial"),
            vec![timed_out],
            "an unreadable subrole still falls back to a normal WindowServer layer"
        );
    }

    #[test]
    fn an_empty_generation_is_not_a_denial() {
        let snapshot = snapshot(
            Vec::new(),
            HashMap::new(),
            HashMap::from([(ProcessId(22), ReadError::AccessibilityDenied)]),
            HashMap::new(),
        );

        assert_eq!(select(&snapshot), Ok(Vec::new()));
    }

    #[derive(Default)]
    struct Recorded(Arc<Mutex<Vec<DiagnosticEvent>>>);

    impl DiagnosticsReporting for Recorded {
        fn is_enabled(&self, _level: DiagnosticLevel) -> bool {
            true
        }

        fn report(&self, event: DiagnosticEvent) {
            self.0.lock().expect("diagnostics lock").push(event);
        }
    }

    fn gap(pid: i32, real: usize, on_screen: usize, enumerated: usize) -> WindowEnumerationGap {
        WindowEnumerationGap {
            pid: ProcessId(pid),
            real_windows: real,
            on_screen_windows: on_screen,
            enumerated_windows: enumerated,
            reason: EnumerationGapReason::NoOnScreenWindow,
        }
    }

    /// Generations are event-driven and one generation is read once per
    /// visible display, so the diagnostics must not repeat per read or per
    /// application: one aggregated `Notice` plus one `Debug` per application
    /// per generation.
    #[test]
    fn an_enumeration_gap_is_summarized_once_per_generation() {
        let recorded = Recorded::default();
        let events = Arc::clone(&recorded.0);
        let reporter = EnumerationGapReporter::new(Arc::new(recorded));
        let gaps = [gap(7, 3, 0, 0), gap(8, 1, 0, 0)];

        reporter.report(4, &gaps);
        reporter.report(4, &gaps);
        {
            let events = events.lock().expect("events");
            assert_eq!(
                events.len(),
                3,
                "one summary Notice plus one Debug line per application, once per generation"
            );
            assert_eq!(events[0].level, DiagnosticLevel::Notice);
            assert_eq!(events[0].fields.get("count").map(String::as_str), Some("2"));
            assert_eq!(
                events[0].fields.get("pids").map(String::as_str),
                Some("7,8")
            );
            assert_eq!(events[1].level, DiagnosticLevel::Debug);
            assert_eq!(
                events[1].fields.get("reason").map(String::as_str),
                Some("no_on_screen_window")
            );
            assert_eq!(
                events[1].fields.get("windows").map(String::as_str),
                Some("3")
            );
        }

        reporter.report(5, &gaps);
        assert_eq!(
            events.lock().expect("events").len(),
            6,
            "a later generation is a new fact and is reported again"
        );
    }

    /// The WindowServer inventory cannot be interrupted, so when it uses the
    /// generation's budget the engine says so: one Notice per generation, and
    /// nothing for an inventory that left the applications their slice.
    #[test]
    fn a_slow_windowserver_inventory_is_reported_once_per_generation() {
        let recorded = Recorded::default();
        let events = Arc::clone(&recorded.0);
        let reporter = EnumerationGapReporter::new(Arc::new(recorded));
        let mut snapshot = snapshot(Vec::new(), HashMap::new(), HashMap::new(), HashMap::new());

        snapshot.inventory_elapsed = std::time::Duration::from_millis(40);
        reporter.report_inventory(&snapshot);
        assert!(
            events.lock().expect("events").is_empty(),
            "an inventory that left a full slice is not reported"
        );

        snapshot.request_id = 9;
        snapshot.inventory_elapsed = std::time::Duration::from_millis(200);
        reporter.report_inventory(&snapshot);
        reporter.report_inventory(&snapshot);
        {
            let events = events.lock().expect("events");
            assert_eq!(events.len(), 1, "one line per generation");
            assert_eq!(events[0].level, DiagnosticLevel::Notice);
            assert_eq!(
                events[0].fields.get("inventory_ms").map(String::as_str),
                Some("200.0")
            );
        }

        snapshot.request_id = 10;
        reporter.report_inventory(&snapshot);
        assert_eq!(
            events.lock().expect("events").len(),
            2,
            "a later generation is a new fact and is reported again"
        );
    }
}
