use super::budget::{SNAPSHOT_GENERATION_BUDGET, SNAPSHOT_PID_BUDGET};
use crate::accessibility::AXWindowFacts;
use slat_platform_api::legacy::{
    ProcessId, ReadError, RecentWindowSnapshot, Window, WindowFactAge, WindowId,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub(crate) struct FocusedWindowSnapshot {
    pub(crate) window_id: WindowId,
    pub(crate) pid: ProcessId,
    pub(crate) facts: AXWindowFacts,
}

/// Why one application's `AXWindows` read did not cover its on-screen windows.
///
/// `AXWindows` only lists windows WindowServer reports on-screen on the
/// displayed Spaces, so a missing window is never evidence that it is gone.
/// The reason only explains where the retained facts came from; no reason
/// deletes facts or guesses a Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EnumerationGapReason {
    /// The application owns real windows but none of them is on-screen this
    /// generation: they are on another Space, minimized, or hidden.
    NoOnScreenWindow,
    /// The application has on-screen windows and `AXWindows` succeeded with an
    /// empty array: the enumeration has not caught up with the Space yet.
    EmptyOnScreenEnumeration,
    /// `AXWindows` enumerated some, but fewer than the on-screen real windows
    /// the inventory reports. The count is a heuristic (Accessibility can list
    /// panels that are not real windows), so it is only a diagnostic signal.
    PartialEnumeration,
    /// A recent read of this application timed out and the bounded cooldown
    /// has not elapsed, so no Accessibility round trip was paid this
    /// generation. Its facts are retained; they are not current.
    UnresponsiveRead,
}

impl EnumerationGapReason {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::NoOnScreenWindow => "no_on_screen_window",
            Self::EmptyOnScreenEnumeration => "empty_on_screen_enumeration",
            Self::PartialEnumeration => "partial_enumeration",
            Self::UnresponsiveRead => "unresponsive_read",
        }
    }
}

/// One application `AXWindows` did not enumerate even though it owns windows.
///
/// Accessibility filters `AXWindows` to the windows WindowServer reports
/// on-screen on the *displayed* Spaces. An application whose windows are all on
/// another Space (or minimized) answers with an empty array and no error, so an
/// empty read is "not enumerated this generation", never "owns no window".
/// Keeping that apart from `errors_by_pid` preserves ADR-0032's rule that a
/// missing fact is not a failed read: the windows keep their degraded
/// `LiveWindow` shape instead of failing the whole batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowEnumerationGap {
    pub(crate) pid: ProcessId,
    /// Real windows the WindowServer still reports for this application across
    /// every Space.
    pub(crate) real_windows: usize,
    /// Real windows the WindowServer reports on-screen this generation.
    pub(crate) on_screen_windows: usize,
    /// Window elements the successful `AXWindows` read returned.
    pub(crate) enumerated_windows: usize,
    pub(crate) reason: EnumerationGapReason,
}

#[derive(Debug)]
pub(crate) struct WindowSnapshot {
    #[allow(dead_code)]
    pub(crate) captured_at: Instant,
    pub(crate) request_id: u64,
    pub(crate) invalidation_epoch: u64,
    pub(crate) windows: Vec<Window>,
    pub(crate) windows_by_id: HashMap<WindowId, Window>,
    pub(crate) facts_by_window: HashMap<WindowId, AXWindowFacts>,
    /// The invalidation sequence each fact was read at. `publish` retires a
    /// fact whose sequence is older than a matching invalidation that arrived
    /// during the pass, instead of discarding the whole pass.
    pub(crate) facts_read_seq: HashMap<WindowId, u64>,
    /// Age of every inventory window's facts. Filled by `publish`, not by
    /// `capture`: only the publisher knows the generation and the ledger.
    /// Current facts are in `facts_by_window`; retained ones are not, and must
    /// not reach layout.
    pub(crate) facts_age_by_window: HashMap<WindowId, WindowFactAge>,
    pub(crate) errors_by_window: HashMap<WindowId, ReadError>,
    pub(crate) errors_by_pid: HashMap<ProcessId, ReadError>,
    /// Applications `AXWindows` returned empty for while the WindowServer
    /// inventory still lists a real window. Sorted by PID.
    pub(crate) enumeration_gaps: Vec<WindowEnumerationGap>,
    pub(crate) hidden_by_pid: HashMap<ProcessId, bool>,
    /// Per-pid application facts read in this generation. `Err` means the read
    /// could not establish the fact; `Ok(None)` is the application's definite
    /// answer that it has no bundle identifier. Multi-display window ownership
    /// and window rules share this one cache and generation instead of opening
    /// a second `NSRunningApplication` path (ADR-0032: unreadable != absent).
    pub(crate) bundle_ids_by_pid: HashMap<ProcessId, Result<Option<String>, ReadError>>,
    pub(crate) focused: Result<Option<FocusedWindowSnapshot>, ReadError>,
    pub(crate) capture_error: Option<ReadError>,
    /// How long the WindowServer inventory read before this generation's
    /// Accessibility reads. Charged to [`SNAPSHOT_GENERATION_BUDGET`]: the
    /// inventory read cannot be interrupted, so its time is spoken for before
    /// the first application is read.
    pub(crate) inventory_elapsed: Duration,
}

#[derive(Debug, Clone)]
pub(crate) struct RecentFocusedWindow {
    pub(crate) window: Window,
    pub(crate) facts: AXWindowFacts,
    pub(crate) hidden: bool,
}

impl WindowSnapshot {
    /// The error recorded for one window, preferring a whole-PID failure when
    /// the application element itself was unreadable.
    pub(crate) fn error_for_window(
        &self,
        window_id: WindowId,
        pid: ProcessId,
    ) -> Option<&ReadError> {
        self.errors_by_pid
            .get(&pid)
            .or_else(|| self.errors_by_window.get(&window_id))
    }

    /// Whether one window's Accessibility tree was closed to this process.
    ///
    /// A denial recorded per PID or per window is *not* a statement about the
    /// caller's own permission: `capture` gates the whole generation on
    /// `AXIsProcessTrusted` and records that failure in `capture_error`
    /// instead. Callers must treat these windows as unreadable, not as a
    /// reason to fail an otherwise usable inventory.
    pub(crate) fn window_is_accessibility_denied(
        &self,
        window_id: WindowId,
        pid: ProcessId,
    ) -> bool {
        matches!(
            self.error_for_window(window_id, pid),
            Some(ReadError::AccessibilityDenied)
        )
    }

    /// How many PIDs refused Accessibility despite this process holding it.
    ///
    /// Denials are recorded once per PID in `errors_by_pid`, never once per
    /// window, so diagnostics can report an aggregate instead of one error for
    /// every window of an unreadable application.
    pub(crate) fn denied_pid_count(&self) -> usize {
        self.errors_by_pid
            .values()
            .filter(|error| matches!(error, ReadError::AccessibilityDenied))
            .count()
    }

    /// Whether any window in this generation is unreadable because its
    /// application refused Accessibility. One aggregate scan lets callers skip
    /// the per-window lookup entirely for the common, fully readable case.
    pub(crate) fn has_accessibility_denials(&self) -> bool {
        self.denied_pid_count() > 0
            || self
                .errors_by_window
                .values()
                .any(|error| matches!(error, ReadError::AccessibilityDenied))
    }

    pub(in crate::window_snapshot) fn failed(error: ReadError) -> Self {
        Self {
            captured_at: Instant::now(),
            request_id: 0,
            invalidation_epoch: 0,
            windows: Vec::new(),
            windows_by_id: HashMap::new(),
            facts_by_window: HashMap::new(),
            facts_read_seq: HashMap::new(),
            facts_age_by_window: HashMap::new(),
            errors_by_window: HashMap::new(),
            errors_by_pid: HashMap::new(),
            enumeration_gaps: Vec::new(),
            hidden_by_pid: HashMap::new(),
            bundle_ids_by_pid: HashMap::new(),
            focused: Ok(None),
            capture_error: Some(error),
            inventory_elapsed: Duration::ZERO,
        }
    }

    /// Whether the WindowServer inventory left less than one application's
    /// slice for the generation's Accessibility reads.
    ///
    /// The inventory read is synchronous and cannot be interrupted, so this is
    /// the point where it becomes the reason a generation read nothing.
    pub(crate) fn inventory_starved_pids(&self) -> bool {
        self.inventory_elapsed >= SNAPSHOT_GENERATION_BUDGET.saturating_sub(SNAPSHOT_PID_BUDGET)
    }

    pub(in crate::window_snapshot) fn as_result(self: &Arc<Self>) -> Result<Arc<Self>, ReadError> {
        if let Some(error) = self.capture_error.clone() {
            Err(error)
        } else {
            Ok(Arc::clone(self))
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(in crate::window_snapshot) struct RefreshRequest {
    pub(in crate::window_snapshot) id: u64,
    pub(in crate::window_snapshot) invalidation_epoch: u64,
    pub(in crate::window_snapshot) inventory_invalidation_epoch: u64,
}

/// How much of a published generation one fact change can contradict.
///
/// The scope is what lets a generation survive the events that arrive while it
/// runs. A window that moved says nothing about the other windows, so only its
/// own facts have to be retired; a Space or display change re-scopes
/// `AXWindows` itself, so the whole inventory has to be read again (ADR-0034).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InvalidationScope {
    /// The window set or the enumeration scope itself may have changed: an
    /// application launched, terminated, or changed Space, or a display did.
    Inventory,
    /// One application's facts changed (hidden state, window set).
    Application(ProcessId),
    /// One window's facts changed (moved, resized, minimized, restored).
    Window(WindowId),
}

impl InvalidationScope {
    pub(in crate::window_snapshot) const fn changes_inventory(self) -> bool {
        matches!(self, Self::Inventory)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RecentWindowFact {
    pub(crate) frame: Option<slat_platform_api::legacy::Rect>,
    pub(crate) is_full_screen: bool,
    pub(crate) snapshot: RecentWindowSnapshot,
}
