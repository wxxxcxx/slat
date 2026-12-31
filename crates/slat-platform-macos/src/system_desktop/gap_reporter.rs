use crate::window_snapshot::{WindowEnumerationGap, WindowSnapshot};
use slat_platform_api::legacy::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, ProcessId,
};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

/// Records the snapshot generations' `AXWindows` enumeration gaps.
///
/// A generation is read once per visible display, so the generation id is the
/// bound the diagnostic needs: one line per application per snapshot, never one
/// per read or per window.
pub(super) struct EnumerationGapReporter {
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
    pub(super) fn new(diagnostics: Arc<dyn DiagnosticsReporting + Send + Sync>) -> Self {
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
    pub(super) fn report_inventory(&self, snapshot: &WindowSnapshot) {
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
    pub(super) fn report(&self, snapshot_generation: u64, gaps: &[WindowEnumerationGap]) {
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
