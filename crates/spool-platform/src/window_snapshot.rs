//! Background CG/AX window snapshot shared by desktop readers.

use crate::accessibility::{self, AXWindowFacts};
use crate::cg;
use spool_domain::{
    LiveWindow, ProcessId, ReadError, RecentWindowSnapshot, Window, WindowFactAge, WindowId,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const INITIAL_SNAPSHOT_WAIT: Duration = Duration::from_millis(750);

/// Debug-only system-probe seam: hold every snapshot generation for this long
/// before it publishes.
///
/// The appeared-window fast path exists because one unresponsive application
/// can make a whole-session capture take over a second, during which the
/// reconcile gate stays shut. That state is not reproducible on demand -- it
/// needs a system process that stops answering Accessibility -- so the
/// real-machine check injects the same stall instead of waiting for it.
/// Compiled out of release builds; bounded so a typo cannot wedge a debug
/// daemon for a minute.
#[cfg(debug_assertions)]
const CAPTURE_STALL_ENV: &str = "SPOOL_SYSTEM_PROBE_SNAPSHOT_CAPTURE_STALL_MS";

#[cfg(debug_assertions)]
fn system_probe_capture_stall() -> Option<Duration> {
    let milliseconds = std::env::var(CAPTURE_STALL_ENV)
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()?;
    (1..=5_000)
        .contains(&milliseconds)
        .then(|| Duration::from_millis(milliseconds))
}

/// Shortest extent that still describes a real application window.
///
/// The WindowServer inventory also carries per-application helper windows
/// (a 1920×30 strip is common) and shadow records. Counting those as evidence
/// of a real window would make every accessory application look unenumerated.
const MIN_REAL_WINDOW_EXTENT: f64 = 50.0;

static SHARED: OnceLock<WindowSnapshotCache> = OnceLock::new();

thread_local! {
    static ACTIVE_RECONCILE_SNAPSHOT: RefCell<Option<Arc<WindowSnapshot>>> =
        const { RefCell::new(None) };
}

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

/// Skip `AXWindows` for applications the inventory proves have no on-screen
/// window.
///
/// Disabled until a real-machine comparison confirms CoreGraphics'
/// `kCGWindowIsOnscreen` agrees with what `AXWindows` would return (spec §6):
/// there is one contrary record from a CLI process, so the skip must stay an
/// independently revertible optimisation, never a correctness premise. Turn it
/// on only after the dual-display and cross-Space probe shows no counterexample.
/// Skipping does not change semantics: the skipped windows are not on-screen,
/// so they are never layout-writable, and their facts are retained either way.
const SKIP_OFFSCREEN_AX_ENUMERATION: bool = false;

/// Whether this application's `AXWindows` read is structurally guaranteed to be
/// empty and may be skipped.
///
/// Takes the gate as an argument so the disabled default can be tested without
/// turning it on.
fn skips_ax_enumeration(prefilter_enabled: bool, on_screen_windows: usize) -> bool {
    prefilter_enabled && on_screen_windows == 0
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

    fn failed(error: ReadError) -> Self {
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

    fn as_result(self: &Arc<Self>) -> Result<Arc<Self>, ReadError> {
        if let Some(error) = self.capture_error.clone() {
            Err(error)
        } else {
            Ok(Arc::clone(self))
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct RefreshRequest {
    id: u64,
    invalidation_epoch: u64,
    inventory_invalidation_epoch: u64,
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
    const fn changes_inventory(self) -> bool {
        matches!(self, Self::Inventory)
    }
}

/// How long an application whose Accessibility read timed out is left alone.
///
/// A single unresponsive process otherwise costs one full messaging timeout in
/// every generation. Real-machine measurement on 2026-11-25: one system XPC
/// service that never answers `AXHidden` or `AXWindows` made every generation
/// take 1.1 s while the other 48 applications together took ~35 ms.
const UNRESPONSIVE_BASE_COOLDOWN: Duration = Duration::from_secs(1);
const UNRESPONSIVE_MAX_COOLDOWN: Duration = Duration::from_secs(60);

/// Total time one capture generation may spend, inventory included.
///
/// Every application is read in turn on the snapshot worker, so one process
/// that never answers `AXWindows` holds the whole generation — and with it the
/// reconcile gate — for its messaging timeout. Real-machine measurement on
/// 2026-11-25: `CursorUIViewService` (251 WindowServer windows, none on-screen)
/// made every generation take 1.1 s while the other 48 applications together
/// took ~35 ms. The budget bounds that generation instead of letting one
/// application decide how long the gate stays closed.
///
/// The WindowServer inventory read is charged to the same budget even though it
/// cannot be interrupted (one synchronous `CGWindowListCopyWindowInfo` call):
/// it is part of what the gate waits on, so a slow inventory leaves less time
/// for the applications rather than being invisible to the budget.
const SNAPSHOT_GENERATION_BUDGET: Duration = Duration::from_millis(250);

/// Total Accessibility time one application may spend inside a generation.
///
/// The deadline is fixed when the application's first read starts, so
/// `AXHidden`, `AXWindows` and its window fact reads all draw from one slice.
/// Real-machine measurement on 2026-11-26: a responsive application costs
/// 12–27 ms, while `CursorUIViewService` answered neither attribute; without a
/// per-application ceiling one pid spent 117–219 ms of a 250 ms generation.
/// When the slice is gone the application's remaining reads are abandoned and
/// the generation moves on to the next one.
const SNAPSHOT_PID_BUDGET: Duration = Duration::from_millis(100);

/// Where a generation's remaining time is measured from.
#[derive(Debug, Clone, Copy)]
struct GenerationBudget {
    deadline: Instant,
}

impl GenerationBudget {
    fn new(now: Instant) -> Self {
        Self {
            deadline: now + SNAPSHOT_GENERATION_BUDGET,
        }
    }

    fn remaining(&self, now: Instant) -> Duration {
        self.deadline.saturating_duration_since(now)
    }

    fn expired(&self, now: Instant) -> bool {
        now >= self.deadline
    }
}

/// One application's slice inside a generation.
///
/// The deadline is fixed at the application's first read and never extended,
/// so a process cannot spend one slow attribute and then start a fresh timeout
/// for the next one. Every read takes the smaller of this slice's remaining
/// time and the generation's remaining time, so a late application cannot push
/// the generation past its deadline either.
#[derive(Debug, Clone, Copy)]
struct PidBudget {
    deadline: Instant,
}

impl PidBudget {
    fn new(now: Instant, generation: GenerationBudget) -> Self {
        Self {
            deadline: now + generation.remaining(now).min(SNAPSHOT_PID_BUDGET),
        }
    }

    fn remaining(&self, now: Instant) -> Duration {
        self.deadline.saturating_duration_since(now)
    }

    fn exhausted(&self, now: Instant) -> bool {
        now >= self.deadline
    }
}

/// The timeout one read may use: the smaller of the application's slice and
/// the generation's remaining time.
fn read_timeout(pid: PidBudget, generation: GenerationBudget, now: Instant) -> Duration {
    pid.remaining(now).min(generation.remaining(now))
}

/// Whether a timed-out read actually waited out the slice it was given.
///
/// Accessibility reports `kAXErrorCannotComplete` almost immediately for some
/// processes; those must stay on the normal retry path. A read only counts as
/// evidence of an unresponsive process when it used the whole timeout it was
/// handed.
fn waited_out_its_slice(waited: Duration, handed: Duration) -> bool {
    !handed.is_zero() && waited >= handed
}

/// Slow `AXWindows` timeouts in a row before an application is left alone.
///
/// One missed read is not evidence of an unresponsive process: an application
/// that is busy minimizing or launching can miss a single round trip and then
/// answer normally. The cooldown starts only when the *next* attempt times out
/// as well, which is what a process that never answers does.
const UNRESPONSIVE_TIMEOUT_STREAK: u32 = 2;

/// Cooldown after `consecutive_timeouts` failed reads, doubling to a bound.
///
/// The first cooldown is short on purpose: an application that is busy for two
/// reads and then answers again must not lose five seconds of freshness. A
/// process that keeps missing doubles to one probe per minute, so the cost of a
/// permanently unresponsive one stays negligible. Recovery is immediate on the
/// first successful read.
fn unresponsive_cooldown(consecutive_timeouts: u32) -> Duration {
    let doublings = consecutive_timeouts.saturating_sub(1).min(6);
    (UNRESPONSIVE_BASE_COOLDOWN * (1 << doublings)).min(UNRESPONSIVE_MAX_COOLDOWN)
}

#[derive(Debug, Clone, Copy)]
struct ResponsivenessEntry {
    consecutive_timeouts: u32,
    probe_after: Instant,
    /// Whether any `AXWindows` read of this application ever returned a window
    /// element in this session.
    ever_enumerated: bool,
    /// Skipped without a read until one of its real windows is on-screen.
    dormant: bool,
}

/// Applications whose Accessibility reads timed out recently.
///
/// This is not a cache of facts: it only decides when the next *attempt* is
/// worth its messaging timeout. A skipped application keeps its retained facts
/// and is reported as an enumeration gap, so a reader still learns that its
/// facts are old (ADR-0032's "a failed read is a missing fact").
///
/// It also remembers the applications that are not worth reading at all: a
/// process that has never answered `AXWindows`, has never enumerated a window
/// element, and whose WindowServer windows are all off-screen. `AXWindows`
/// only lists windows on the displayed Spaces, so such a read cannot return a
/// layout-writable window. The application becomes *dormant*: skipped without
/// an Accessibility round trip until the inventory shows one of its real
/// windows on-screen, which is the only event that makes the read meaningful.
#[derive(Debug, Default)]
struct ApplicationResponsiveness {
    entries: HashMap<ProcessId, ResponsivenessEntry>,
}

impl ApplicationResponsiveness {
    fn may_read(&self, pid: ProcessId, now: Instant) -> bool {
        self.entries
            .get(&pid)
            .is_none_or(|entry| entry.probe_after <= now)
    }

    fn is_dormant(&self, pid: ProcessId) -> bool {
        self.entries.get(&pid).is_some_and(|entry| entry.dormant)
    }

    /// Wake a dormant application when one of its windows becomes on-screen.
    ///
    /// The wake is also an immediate probe: the cooldown's only justification
    /// was that reading the application was structurally useless, and that
    /// premise just changed.
    fn wake_if_visible(&mut self, pid: ProcessId, on_screen_windows: usize, now: Instant) {
        if on_screen_windows == 0 {
            return;
        }
        if let Some(entry) = self.entries.get_mut(&pid)
            && entry.dormant
        {
            entry.dormant = false;
            entry.probe_after = now;
        }
    }

    fn record_timeout(&mut self, pid: ProcessId, now: Instant, on_screen_windows: usize) {
        let entry = self.entries.entry(pid).or_insert(ResponsivenessEntry {
            consecutive_timeouts: 0,
            probe_after: now,
            ever_enumerated: false,
            dormant: false,
        });
        entry.consecutive_timeouts = entry.consecutive_timeouts.saturating_add(1);
        // A process that has never yielded a window element while none of its
        // real windows is on-screen has nothing this read could return. Only
        // Accessibility could prove otherwise, and it just timed out.
        if on_screen_windows == 0 && !entry.ever_enumerated {
            entry.dormant = true;
        }
        if entry.consecutive_timeouts >= UNRESPONSIVE_TIMEOUT_STREAK {
            // The first strike only makes the next attempt happen now.
            entry.probe_after = now
                + unresponsive_cooldown(
                    entry.consecutive_timeouts - UNRESPONSIVE_TIMEOUT_STREAK + 1,
                );
        }
    }

    /// Remember that a read answered, and how many window elements it returned.
    ///
    /// The entry is kept rather than removed so a later timeout still knows
    /// whether the application has ever enumerated a window.
    fn record_success(&mut self, pid: ProcessId, enumerated_windows: usize, now: Instant) {
        let entry = self.entries.entry(pid).or_insert(ResponsivenessEntry {
            consecutive_timeouts: 0,
            probe_after: now,
            ever_enumerated: false,
            dormant: false,
        });
        entry.consecutive_timeouts = 0;
        entry.dormant = false;
        entry.probe_after = now;
        entry.ever_enumerated |= enumerated_windows > 0;
    }

    /// Forget applications that left the session so the map cannot grow.
    fn retain(&mut self, pids: &HashSet<ProcessId>) {
        self.entries.retain(|pid, _| pids.contains(pid));
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RecentWindowFact {
    pub(crate) frame: Option<spool_domain::Rect>,
    pub(crate) is_full_screen: bool,
    pub(crate) snapshot: RecentWindowSnapshot,
}

/// One window's Accessibility facts and the generation that read them.
///
/// This is the ledger ADR-0034 makes the only per-WindowID record of retained
/// facts: it advances only on an accepted generation, never on a failed one,
/// and its `pid` lets the publisher recognise a WindowID the system reused.
#[derive(Debug, Clone)]
struct RetainedWindowFacts {
    pid: ProcessId,
    facts: AXWindowFacts,
    read_generation: u64,
}

#[derive(Debug, Default)]
struct SnapshotCacheState {
    snapshot: Option<Arc<WindowSnapshot>>,
    /// Retained-fact ledger, keyed by WindowID.
    retained_window_facts: HashMap<WindowId, RetainedWindowFacts>,
    /// Projection of the ledger refreshed from the newest accepted
    /// generation's inventory. Kept separately so a failed generation, whose
    /// inventory is empty, cannot erase facts the user can still see.
    recent_window_facts: HashMap<WindowId, RecentWindowFact>,
    recent_focused: Option<RecentFocusedWindow>,
    /// Sequence of the newest focus read whose result was adopted. Sequences
    /// are handed out when a read *starts*, so a slower, older read cannot
    /// overwrite a newer answer that already landed.
    adopted_focus_read_seq: u64,
    next_focus_read_seq: u64,
    /// Every invalidation, whatever its scope. A generation whose facts were
    /// read before the newest entry is not the newest possible answer, so the
    /// Engine Loop still waits for the next one (see [`Self::prepare`]).
    latest_invalidation: u64,
    /// The newest invalidation whose scope can change the *inventory*: a Space
    /// or display change, or an application whose window set changed. Only
    /// these make a published generation unreadable, because only these can
    /// make a window exist or vanish behind the reader's back.
    latest_inventory_invalidation: u64,
    /// Invalidations that arrived since the in-flight generation was
    /// scheduled, with the sequence they were assigned. Publishing uses them to
    /// retire the facts that were read before the change instead of throwing
    /// away the whole generation.
    invalidation_log: Vec<(u64, InvalidationScope)>,
    next_request: u64,
    in_flight: Option<RefreshRequest>,
    completed_request: u64,
    completed_invalidation: u64,
    completed_inventory_invalidation: u64,
    consumed_request: u64,
}

impl SnapshotCacheState {
    fn schedule_refresh(&mut self) {
        if self.in_flight.is_none() {
            self.next_request += 1;
            self.in_flight = Some(RefreshRequest {
                id: self.next_request,
                invalidation_epoch: self.latest_invalidation,
                inventory_invalidation_epoch: self.latest_inventory_invalidation,
            });
            // Everything already recorded is covered by this request's epochs;
            // only changes that arrive while the pass runs matter to publish.
            self.invalidation_log.clear();
        }
    }

    fn prepare(&mut self) -> Option<Arc<WindowSnapshot>> {
        let has_fresh_unconsumed = self.snapshot.is_some()
            && self.completed_request > self.consumed_request
            && self.completed_invalidation >= self.latest_invalidation;
        if has_fresh_unconsumed {
            return self.snapshot.clone();
        }
        self.schedule_refresh();
        None
    }

    fn invalidate(&mut self, scope: InvalidationScope) {
        self.latest_invalidation += 1;
        if scope.changes_inventory() {
            self.latest_inventory_invalidation = self.latest_invalidation;
        }
        self.invalidation_log
            .push((self.latest_invalidation, scope));
        self.schedule_refresh();
    }

    fn consume(&mut self) {
        self.consumed_request = self.completed_request;
    }

    fn valid_snapshot(&self) -> Result<Arc<WindowSnapshot>, ReadError> {
        let Some(snapshot) = self.snapshot.as_ref() else {
            return Err(ReadError::Unavailable(
                "AX window snapshot is warming".into(),
            ));
        };
        if self.completed_inventory_invalidation < self.latest_inventory_invalidation {
            return Err(ReadError::Unavailable(
                "AX window snapshot was invalidated".into(),
            ));
        }
        Ok(Arc::clone(snapshot))
    }

    fn current(&self) -> Result<Arc<WindowSnapshot>, ReadError> {
        self.valid_snapshot()?.as_result()
    }

    fn next_refresh(&self) -> Option<RefreshRequest> {
        self.in_flight
    }

    fn recent_window_fact(&self, window_id: WindowId) -> Option<RecentWindowFact> {
        self.recent_window_facts.get(&window_id).cloned()
    }

    fn recent_focused_window(&self) -> Option<RecentFocusedWindow> {
        self.recent_focused.clone()
    }

    /// Reserve the ordering sequence for one focus read.
    ///
    /// Call this *before* the AX read. Only the moment a read starts orders it
    /// against another reader; a sequence taken while writing the result back
    /// would order the writes, not the facts they carry.
    fn reserve_focus_read_seq(&mut self) -> u64 {
        self.next_focus_read_seq += 1;
        self.next_focus_read_seq
    }

    /// Adopt one focus read unless the retained fact already came from a read
    /// that started later. A rejected result is dropped rather than queued:
    /// the retained fact stays as the newer read left it, and the next read
    /// reports the focus that is current by then.
    fn replace_recent_focused(&mut self, focused: Option<RecentFocusedWindow>, seq: u64) {
        if seq < self.adopted_focus_read_seq {
            return;
        }
        self.adopted_focus_read_seq = seq;
        self.recent_focused = focused;
    }

    fn replace_focused(
        &mut self,
        focused: Result<Option<FocusedWindowSnapshot>, ReadError>,
        seq: u64,
    ) {
        match focused {
            Ok(Some(focused)) => self.replace_recent_focused(
                Some(RecentFocusedWindow {
                    window: Window {
                        id: focused.window_id,
                        pid: focused.pid,
                        app_name: None,
                        layer: spool_domain::WindowLayer::Normal,
                        is_on_screen: true,
                        snapshot: None,
                        cg_bounds: None,
                    },
                    facts: focused.facts,
                    hidden: false,
                }),
                seq,
            ),
            Ok(None) => self.replace_recent_focused(None, seq),
            // A failed read is a missing fact, not an empty one: keep the
            // retained fact and let the next read report the focus.
            Err(_) => {}
        }
    }

    /// Publish one generation and advance the retained-fact ledger.
    ///
    /// Returns `false` when an inventory-scoped change arrived after this pass
    /// was scheduled; that case leaves the ledger, ages and projection
    /// untouched (ADR-0034). A change scoped to one application or window does
    /// not refuse the pass: it retires only the facts read before it. A failed generation (`capture_error`) is still published so
    /// `current()` can report the error, but its empty inventory never prunes
    /// the ledger: an unreadable inventory is not proof that every window is
    /// gone.
    fn publish(&mut self, request: RefreshRequest, mut snapshot: WindowSnapshot) -> bool {
        // Only an inventory-scoped change makes a finished pass unusable: its
        // window list may no longer describe the system. A change scoped to one
        // application or window is retired per fact instead of discarding the
        // work the pass already did.
        if request.inventory_invalidation_epoch < self.latest_inventory_invalidation {
            return false;
        }
        snapshot.request_id = request.id;
        snapshot.invalidation_epoch = request.invalidation_epoch;
        if snapshot.capture_error.is_none() {
            self.retire_superseded_facts(&mut snapshot, request.invalidation_epoch);
            self.refresh_retained_facts(request.id, &mut snapshot);
        }
        if let Ok(Some(focused)) = &snapshot.focused {
            let window = snapshot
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
            self.recent_focused = Some(RecentFocusedWindow {
                window,
                facts: focused.facts.clone(),
                hidden: snapshot
                    .hidden_by_pid
                    .get(&focused.pid)
                    .copied()
                    .unwrap_or(false),
            });
        } else if matches!(snapshot.focused, Ok(None)) {
            self.recent_focused = None;
        }
        self.snapshot = Some(Arc::new(snapshot));
        self.completed_request = request.id;
        self.completed_invalidation = request.invalidation_epoch;
        self.completed_inventory_invalidation = request.inventory_invalidation_epoch;
        self.in_flight = None;
        self.invalidation_log.clear();
        if request.invalidation_epoch < self.latest_invalidation {
            // A change arrived while this pass ran, so at least one fact was
            // retired above. Nothing else would read it again on a quiet
            // desktop: the daemon's next `prepare` would, but a command reader
            // (`spool status`, `live_window`) never schedules a refresh. Keep
            // one generation in flight until a pass covers every change.
            self.schedule_refresh();
        }
        true
    }

    /// Retire every fact that a change arriving during the pass has superseded.
    ///
    /// The fact is removed from `facts_by_window`, so `refresh_retained_facts`
    /// keeps the window on the retained ledger and marks it `Retained`: the
    /// older value stays visible to diagnostics but never reaches layout as a
    /// current fact (ADR-0034). Facts read after the change stay current, which
    /// is why the pass no longer has to be thrown away.
    fn retire_superseded_facts(&self, snapshot: &mut WindowSnapshot, since: u64) {
        let mut retired: HashSet<WindowId> = HashSet::new();
        for (seq, scope) in self.invalidation_log.iter().filter(|(seq, _)| *seq > since) {
            match scope {
                // An inventory change during the pass refuses the publish, so
                // there is nothing to age per fact here.
                InvalidationScope::Inventory => {}
                InvalidationScope::Application(pid) => {
                    for window in &snapshot.windows {
                        if window.pid == *pid && was_read_before(snapshot, window.id, *seq) {
                            retired.insert(window.id);
                        }
                    }
                }
                InvalidationScope::Window(window_id) => {
                    if was_read_before(snapshot, *window_id, *seq) {
                        retired.insert(*window_id);
                    }
                }
            }
        }
        for window_id in retired {
            snapshot.facts_by_window.remove(&window_id);
            snapshot.facts_read_seq.remove(&window_id);
        }
    }

    /// Advance the ledger, age every inventory window and rebuild the
    /// diagnostic projection for one accepted generation.
    ///
    /// The inventory read succeeded, so its absences are facts: a WindowID no
    /// longer in the inventory is deleted, and a WindowID now owned by another
    /// PID is treated as reuse and dropped rather than inheriting the previous
    /// window's title and frame. Everything this generation did not re-read is
    /// retained at its recorded generation.
    fn refresh_retained_facts(&mut self, generation: u64, snapshot: &mut WindowSnapshot) {
        let inventory: HashMap<WindowId, ProcessId> = snapshot
            .windows
            .iter()
            .map(|window| (window.id, window.pid))
            .collect();

        let mut ledger = HashMap::with_capacity(inventory.len());
        for (window_id, pid) in &inventory {
            if let Some(facts) = snapshot.facts_by_window.get(window_id) {
                ledger.insert(
                    *window_id,
                    RetainedWindowFacts {
                        pid: *pid,
                        facts: facts.clone(),
                        read_generation: generation,
                    },
                );
            } else if let Some(previous) = self.retained_window_facts.get(window_id) {
                // Same WindowID, same owner: the generation simply did not
                // enumerate it. A different owner means the system reused the
                // ID, which is not the same window.
                if previous.pid == *pid {
                    ledger.insert(*window_id, previous.clone());
                }
            }
        }
        // Replacing wholesale is what prunes: anything absent from the ledger
        // is absent from the successful inventory.
        self.retained_window_facts = ledger;

        snapshot.facts_age_by_window.clear();
        let mut projection = HashMap::with_capacity(self.retained_window_facts.len());
        for window in &snapshot.windows {
            let Some(retained) = self.retained_window_facts.get(&window.id) else {
                continue;
            };
            let facts_age = if snapshot.facts_by_window.contains_key(&window.id) {
                WindowFactAge::Current { generation }
            } else {
                WindowFactAge::Retained {
                    generation: retained.read_generation,
                }
            };
            snapshot.facts_age_by_window.insert(window.id, facts_age);
            let hidden = snapshot
                .hidden_by_pid
                .get(&window.pid)
                .copied()
                .unwrap_or(false);
            projection.insert(
                window.id,
                RecentWindowFact {
                    frame: retained.facts.frame,
                    is_full_screen: retained.facts.is_full_screen,
                    snapshot: RecentWindowSnapshot {
                        // Inventory and AppKit fields are refreshed from this
                        // generation; only the Accessibility fields can be old.
                        pid: window.pid,
                        app_name: window.app_name.clone(),
                        title: retained.facts.title.clone(),
                        frame: retained.facts.frame,
                        is_on_screen: window.is_on_screen,
                        is_minimized: retained.facts.is_minimized,
                        is_hidden: hidden,
                        facts_age,
                    },
                },
            );
        }
        self.recent_window_facts = projection;
    }

    fn abandon_stale_refresh(&mut self) {
        self.in_flight = None;
        self.schedule_refresh();
    }

    fn current_invalidation_seq(&self) -> u64 {
        self.latest_invalidation
    }
}

fn was_read_before(snapshot: &WindowSnapshot, window_id: WindowId, seq: u64) -> bool {
    snapshot
        .facts_read_seq
        .get(&window_id)
        .is_some_and(|read| *read < seq)
}

#[derive(Debug)]
struct SharedCache {
    state: Mutex<SnapshotCacheState>,
    ready: Condvar,
}

#[derive(Debug, Clone)]
pub(crate) struct WindowSnapshotCache {
    shared: Arc<SharedCache>,
}

impl WindowSnapshotCache {
    pub(crate) fn shared() -> Self {
        SHARED
            .get_or_init(|| {
                let cache = Self::start_worker();
                let _ = cache.prepare();
                cache
            })
            .clone()
    }

    pub(crate) fn invalidate_if_initialized(scope: InvalidationScope) {
        if let Some(cache) = SHARED.get() {
            cache.invalidate(scope);
        }
    }

    pub(crate) fn refresh_focused_if_initialized() {
        if let Some(cache) = SHARED.get() {
            cache.refresh_focused();
        }
    }

    /// Reserve the ordering sequence for one synchronous focus read.
    ///
    /// Take it before the AX read, then pass it to
    /// [`Self::note_live_focused`].
    pub(crate) fn reserve_focus_read_seq(&self) -> u64 {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.reserve_focus_read_seq()
    }

    /// Record a synchronous focus read as the retained background focus fact.
    ///
    /// Focus adoption may read the system focus directly — for example on the
    /// `ApplicationActivated` event — while the next snapshot generation is
    /// still being captured. Without this write-through the retained fact
    /// keeps naming the previous application, and the engine loop's pending
    /// fast path re-adopts it on the next tick, undoing the live answer.
    pub(crate) fn note_live_focused(&self, seq: u64, focused: Option<&LiveWindow>) {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.replace_recent_focused(
            focused.map(|live| RecentFocusedWindow {
                window: live.window.clone(),
                // The event-time read deliberately skips the remaining AX
                // facts; every consumer of the retained fact needs only the
                // identity.
                facts: AXWindowFacts::default(),
                hidden: live.is_hidden,
            }),
            seq,
        );
    }

    fn start_worker() -> Self {
        let cache = Self {
            shared: Arc::new(SharedCache {
                state: Mutex::new(SnapshotCacheState::default()),
                ready: Condvar::new(),
            }),
        };
        let worker_cache = cache.clone();
        thread::Builder::new()
            .name("spool-ax-window-snapshot".into())
            .spawn(move || worker_cache.run())
            .expect("AX window snapshot worker starts");
        cache
    }

    pub(crate) fn prepare(&self) -> bool {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let prepared = state.prepare();
        drop(state);
        if let Some(snapshot) = prepared {
            ACTIVE_RECONCILE_SNAPSHOT.with(|slot| *slot.borrow_mut() = Some(snapshot));
            true
        } else {
            self.shared.ready.notify_one();
            false
        }
    }

    pub(crate) fn ensure_ready(&self) {
        let already_pinned = ACTIVE_RECONCILE_SNAPSHOT.with(|slot| slot.borrow().is_some());
        if already_pinned {
            return;
        }
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Ok(snapshot) = state.valid_snapshot() {
            ACTIVE_RECONCILE_SNAPSHOT.with(|slot| *slot.borrow_mut() = Some(snapshot));
            return;
        }
        state.schedule_refresh();
        self.shared.ready.notify_one();
        let (state, _) = self
            .shared
            .ready
            .wait_timeout_while(state, INITIAL_SNAPSHOT_WAIT, |state| {
                state.snapshot.is_none() || state.completed_invalidation < state.latest_invalidation
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Ok(snapshot) = state.valid_snapshot() {
            ACTIVE_RECONCILE_SNAPSHOT.with(|slot| *slot.borrow_mut() = Some(snapshot));
        }
    }

    pub(crate) fn commit(&self) {
        ACTIVE_RECONCILE_SNAPSHOT.with(|slot| {
            *slot.borrow_mut() = None;
        });
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.consume();
    }

    pub(crate) fn invalidate(&self, scope: InvalidationScope) {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.invalidate(scope);
        drop(state);
        self.shared.ready.notify_all();
    }

    fn refresh_focused(&self) {
        let seq = self.reserve_focus_read_seq();
        let focused = capture_focused_within(accessibility::default_messaging_timeout());
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.replace_focused(focused, seq);
    }

    pub(crate) fn recent_window_fact(&self, window_id: WindowId) -> Option<RecentWindowFact> {
        let state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.recent_window_fact(window_id)
    }

    pub(crate) fn recent_window_snapshot(
        &self,
        window_id: WindowId,
    ) -> Option<RecentWindowSnapshot> {
        self.recent_window_fact(window_id).map(|fact| fact.snapshot)
    }

    pub(crate) fn recent_focused_window(&self) -> Option<RecentFocusedWindow> {
        let state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.recent_focused_window()
    }

    pub(crate) fn current(&self) -> Result<Arc<WindowSnapshot>, ReadError> {
        if let Some(snapshot) = ACTIVE_RECONCILE_SNAPSHOT.with(|slot| slot.borrow().clone()) {
            return snapshot.as_result();
        }
        let state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.current()
    }

    fn current_invalidation_seq(&self) -> u64 {
        let state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.current_invalidation_seq()
    }

    fn run(&self) {
        let mut responsiveness = ApplicationResponsiveness::default();
        // The application the previous generation ran out of time at, so the
        // next one resumes there instead of always starting at the lowest PID.
        let mut resume_at: Option<ProcessId> = None;
        loop {
            let request = {
                let mut state = self
                    .shared
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                loop {
                    if let Some(request) = state.next_refresh() {
                        break request;
                    }
                    state = self
                        .shared
                        .ready
                        .wait(state)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
            };

            let snapshot = capture(
                &|| self.current_invalidation_seq(),
                &mut responsiveness,
                &mut resume_at,
            )
            .unwrap_or_else(WindowSnapshot::failed);
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let accepted = state.publish(request, snapshot);
            if accepted {
                drop(state);
                self.shared.ready.notify_all();
            } else {
                state.abandon_stale_refresh();
            }
        }
    }
}

/// The Accessibility and AppKit reads one capture generation makes.
///
/// Behind a port so the generation's time budget and the dormancy policy can
/// be exercised deterministically: a fake can make one application time out
/// without a real Accessibility round trip or a real wall-clock wait, and the
/// injected clock makes the elapsed generation time an assertion rather than a
/// measurement.
trait GenerationReads {
    type Window;

    fn app_is_hidden(&mut self, pid: ProcessId) -> bool;
    fn bundle_identifier(&mut self, pid: ProcessId) -> Result<Option<String>, ReadError>;
    fn application_is_hidden(&mut self, pid: ProcessId, timeout: Duration) -> Option<bool>;
    fn window_elements(
        &mut self,
        pid: ProcessId,
        timeout: Duration,
    ) -> Result<Vec<Self::Window>, ReadError>;
    fn window_id(
        &mut self,
        window: &Self::Window,
        timeout: Duration,
    ) -> Result<Option<WindowId>, ReadError>;
    fn read_facts(
        &mut self,
        window: &Self::Window,
        timeout: Duration,
    ) -> Result<AXWindowFacts, ReadError>;
    fn focused(&mut self, timeout: Duration) -> Result<Option<FocusedWindowSnapshot>, ReadError>;
}

/// The real Accessibility and AppKit reads.
struct SystemReads;

impl GenerationReads for SystemReads {
    type Window = accessibility::WindowElement;

    fn app_is_hidden(&mut self, pid: ProcessId) -> bool {
        super::appkit::app_is_hidden(pid.0)
    }

    fn bundle_identifier(&mut self, pid: ProcessId) -> Result<Option<String>, ReadError> {
        super::appkit::bundle_identifier(pid.0).map_err(ReadError::Platform)
    }

    fn application_is_hidden(&mut self, pid: ProcessId, timeout: Duration) -> Option<bool> {
        accessibility::application_is_hidden_within(pid, timeout)
    }

    fn window_elements(
        &mut self,
        pid: ProcessId,
        timeout: Duration,
    ) -> Result<Vec<Self::Window>, ReadError> {
        accessibility::window_elements_within(pid, timeout)
    }

    fn window_id(
        &mut self,
        window: &Self::Window,
        timeout: Duration,
    ) -> Result<Option<WindowId>, ReadError> {
        accessibility::window_id_within(window, timeout)
    }

    fn read_facts(
        &mut self,
        window: &Self::Window,
        timeout: Duration,
    ) -> Result<AXWindowFacts, ReadError> {
        accessibility::read_facts_within(window, timeout)
    }

    fn focused(&mut self, timeout: Duration) -> Result<Option<FocusedWindowSnapshot>, ReadError> {
        capture_focused_within(timeout)
    }
}

fn capture(
    current_invalidation_seq: &dyn Fn() -> u64,
    responsiveness: &mut ApplicationResponsiveness,
    resume_at: &mut Option<ProcessId>,
) -> Result<WindowSnapshot, ReadError> {
    // Debug-only system-probe injection: emulate the generation whose
    // `AXWindows` read is stuck on an unresponsive process. The check is
    // compiled out of release builds.
    #[cfg(debug_assertions)]
    if let Some(stall) = system_probe_capture_stall() {
        thread::sleep(stall);
    }
    if !accessibility::accessibility_granted() {
        return Err(ReadError::AccessibilityDenied);
    }
    capture_with(
        cg::enumerate_all,
        &mut SystemReads,
        &|| Instant::now(),
        current_invalidation_seq,
        responsiveness,
        resume_at,
    )
}

/// One generation, with the WindowServer inventory read injected.
///
/// The generation's clock starts *before* the inventory, because that read is
/// part of what the reconcile gate waits on. It cannot be interrupted, so its
/// elapsed time is charged to [`SNAPSHOT_GENERATION_BUDGET`] and merely leaves
/// less time for the applications.
fn capture_with<W, F>(
    enumerate: F,
    reads: &mut impl GenerationReads<Window = W>,
    clock: &dyn Fn() -> Instant,
    current_invalidation_seq: &dyn Fn() -> u64,
    responsiveness: &mut ApplicationResponsiveness,
    resume_at: &mut Option<ProcessId>,
) -> Result<WindowSnapshot, ReadError>
where
    F: FnOnce() -> Result<Vec<Window>, ReadError>,
{
    let budget = GenerationBudget::new(clock());
    let inventory_started = clock();
    let windows = enumerate()?;
    let inventory_elapsed = clock().saturating_duration_since(inventory_started);
    let mut snapshot = capture_generation(
        windows,
        reads,
        clock,
        current_invalidation_seq,
        responsiveness,
        resume_at,
        budget,
    )?;
    snapshot.inventory_elapsed = inventory_elapsed;
    Ok(snapshot)
}

/// Read one generation's facts within [`SNAPSHOT_GENERATION_BUDGET`].
///
/// Applications are read in PID order, starting at `resume_at` (the
/// application a previous generation ran out of time at) and wrapping around,
/// so the applications late in the order cannot stay unread generation after
/// generation. Each application's reads are bounded by [`SNAPSHOT_PID_BUDGET`]
/// and by the generation's remaining time, so one unresponsive process can
/// neither hold the generation nor starve every application behind it. An
/// application whose read is abandoned keeps its retained facts and is reported
/// as an [`EnumerationGapReason::UnresponsiveRead`] gap; its window facts stay
/// in the ledger at their previous generation (ADR-0032/ADR-0034).
fn capture_generation<W>(
    windows: Vec<Window>,
    reads: &mut impl GenerationReads<Window = W>,
    clock: &dyn Fn() -> Instant,
    current_invalidation_seq: &dyn Fn() -> u64,
    responsiveness: &mut ApplicationResponsiveness,
    resume_at: &mut Option<ProcessId>,
    budget: GenerationBudget,
) -> Result<WindowSnapshot, ReadError> {
    let own_pid = ProcessId(std::process::id() as i32);
    let real_window_counts = real_window_counts(&windows, own_pid);
    let on_screen_window_counts = on_screen_window_counts(&windows, own_pid);
    let pids = windows
        .iter()
        .map(|window| window.pid)
        .filter(|pid| *pid != own_pid && pid.0 > 0)
        .collect::<HashSet<_>>();
    let mut facts_by_window = HashMap::new();
    let mut facts_read_seq = HashMap::new();
    let mut errors_by_window = HashMap::new();
    let mut errors_by_pid = HashMap::new();
    let mut enumeration_gaps = Vec::new();
    let mut hidden_by_pid = HashMap::new();
    let mut bundle_ids_by_pid = HashMap::new();
    responsiveness.retain(&pids);
    let mut pids = pids.into_iter().collect::<Vec<_>>();
    pids.sort();
    // Resume where the previous generation ran out of time and wrap around, so
    // a fixed PID order cannot leave the same applications unread generation
    // after generation.
    let start = resume_at
        .map(|previous| pids.partition_point(|pid| *pid < previous))
        .unwrap_or(0);
    pids.rotate_left(start);
    // The application this generation could not finish, carried to the next
    // one. `None` means every application was read.
    let mut next_resume: Option<ProcessId> = None;

    for pid in pids {
        // Taken before the first read so any invalidation that lands while
        // this application is being read retires its facts at publish.
        let read_seq = current_invalidation_seq();
        let real_windows = real_window_counts.get(&pid).copied().unwrap_or(0);
        let on_screen_windows = on_screen_window_counts.get(&pid).copied().unwrap_or(0);
        let appkit_hidden = reads.app_is_hidden(pid);
        // One AppKit read per pid per generation. This is the shared per-pid
        // application fact cache; rules and multi-display ownership both read
        // it through the `WindowReading` port (no second read path).
        bundle_ids_by_pid.insert(pid, reads.bundle_identifier(pid));

        // An application with no Normal-layer window of real extent anywhere
        // in the session has no layout-writable window, so per-window facts
        // cannot matter. This is a structural property of the session-wide
        // inventory (ADR-0034 §1), not the display-scoped on-screen flag the
        // disabled prefilter below depends on: menu-bar agents, status-item
        // owners and shadow-only helpers hit it, and each otherwise costs an
        // `AXWindows` round trip in every generation (21 of 49 applications on
        // the 2026-11-25 measurement host). `CursorUIViewService` does *not*
        // hit it — the inventory reports real windows for it — so it relies on
        // the dormancy rule below.
        if real_windows == 0 {
            hidden_by_pid.insert(pid, appkit_hidden);
            continue;
        }

        // One of its real windows is on-screen again, so the read that was
        // structurally pointless is worth another attempt.
        responsiveness.wake_if_visible(pid, on_screen_windows, clock());

        if responsiveness.is_dormant(pid) {
            // It has never yielded a window element and none of its real
            // windows is on-screen: `AXWindows` cannot return a layout-writable
            // window. Reading it would only spend the generation's budget.
            hidden_by_pid.insert(pid, appkit_hidden);
            enumeration_gaps.push(WindowEnumerationGap {
                pid,
                real_windows,
                on_screen_windows,
                enumerated_windows: 0,
                reason: EnumerationGapReason::UnresponsiveRead,
            });
            continue;
        }

        if !responsiveness.may_read(pid, clock()) {
            // A recent read burned its messaging timeout. Paying another one
            // in every generation is what let one unresponsive process
            // dominate the capture; its facts stay retained instead.
            hidden_by_pid.insert(pid, appkit_hidden);
            enumeration_gaps.push(WindowEnumerationGap {
                pid,
                real_windows,
                on_screen_windows,
                enumerated_windows: 0,
                reason: EnumerationGapReason::UnresponsiveRead,
            });
            continue;
        }

        // The generation is spent. An unread application is not unresponsive,
        // so it gets no gap: its facts simply stay retained for the next
        // generation, which starts as soon as this one publishes. It does
        // become the next generation's starting point.
        if budget.expired(clock()) {
            next_resume.get_or_insert(pid);
            break;
        }

        // The application's slice is fixed here, before its first read: a slow
        // attribute cannot buy it a second timeout for the next one. A slice
        // clipped by the generation's remaining time is not the application's
        // own fault, so it is never evidence of an unresponsive process.
        let pid_had_full_slice = budget.remaining(clock()) >= SNAPSHOT_PID_BUDGET;
        let pid_budget = PidBudget::new(clock(), budget);
        // A slow `AXHidden` alone is not enough to call the application
        // unresponsive: it is one attribute, and an application that is busy
        // minimizing may miss it while still enumerating its windows fine. The
        // AppKit value is the fallback the old code OR-ed in anyway.
        let hidden_timeout = read_timeout(pid_budget, budget, clock());
        let hidden_started = clock();
        let ax_hidden = reads.application_is_hidden(pid, hidden_timeout);
        let hidden_waited = clock().saturating_duration_since(hidden_started);
        hidden_by_pid.insert(pid, appkit_hidden || ax_hidden.unwrap_or(false));
        if skips_ax_enumeration(SKIP_OFFSCREEN_AX_ENUMERATION, on_screen_windows) {
            // The read would be structurally empty. These windows are on
            // another Space (or off-screen), so they are not layout-writable
            // and their facts stay retained either way.
            if let Some(gap) = enumeration_gap(pid, real_windows, on_screen_windows, 0) {
                enumeration_gaps.push(gap);
            }
            continue;
        }
        if budget.expired(clock()) {
            next_resume.get_or_insert(pid);
            break;
        }
        // The application spent its whole slice on `AXHidden` without
        // answering, so the reads that produce the facts cannot run. That is
        // the same evidence a timed-out `AXWindows` gives.
        if pid_budget.exhausted(clock()) {
            // A slice clipped by the generation is not evidence about the
            // application: it is simply this generation's last one, and the
            // next generation starts with it.
            if pid_had_full_slice {
                if waited_out_its_slice(hidden_waited, hidden_timeout) {
                    responsiveness.record_timeout(pid, clock(), on_screen_windows);
                }
                enumeration_gaps.push(WindowEnumerationGap {
                    pid,
                    real_windows,
                    on_screen_windows,
                    enumerated_windows: 0,
                    reason: EnumerationGapReason::UnresponsiveRead,
                });
            } else {
                next_resume.get_or_insert(pid);
            }
            continue;
        }
        let elements_timeout = read_timeout(pid_budget, budget, clock());
        let elements_started = clock();
        let elements = match reads.window_elements(pid, elements_timeout) {
            Ok(elements) => {
                responsiveness.record_success(pid, elements.len(), clock());
                elements
            }
            Err(error) => {
                // `AXWindows` is the read that produces the facts. A read is
                // only evidence of an unresponsive process when it used the
                // application's own remaining slice; a read cut short by the
                // generation's remaining time is not the application's fault,
                // and `kAXErrorCannotComplete` comes back in well under a
                // millisecond and stays on the normal retry path.
                let waited = clock().saturating_duration_since(elements_started);
                if matches!(error, ReadError::Timeout(_))
                    && pid_had_full_slice
                    && waited_out_its_slice(waited, elements_timeout)
                {
                    responsiveness.record_timeout(pid, clock(), on_screen_windows);
                    // The read was abandoned, so this generation has no fact
                    // for it. Say so once, with the same shape a skipped
                    // application gets, instead of leaving readers to infer it
                    // from a missing key.
                    enumeration_gaps.push(WindowEnumerationGap {
                        pid,
                        real_windows,
                        on_screen_windows,
                        enumerated_windows: 0,
                        reason: EnumerationGapReason::UnresponsiveRead,
                    });
                }
                if budget.expired(clock()) {
                    next_resume.get_or_insert(pid);
                }
                errors_by_pid.insert(pid, error);
                continue;
            }
        };
        if let Some(gap) = enumeration_gap(pid, real_windows, on_screen_windows, elements.len()) {
            enumeration_gaps.push(gap);
        }
        for element in elements {
            // The budget can run out between two windows of the same
            // application (an unresponsive window is expensive even when the
            // application element answered). Stop rather than overrun, and
            // resume this application next generation.
            let id_timeout = read_timeout(pid_budget, budget, clock());
            if id_timeout.is_zero() {
                next_resume.get_or_insert(pid);
                break;
            }
            match reads.window_id(&element, id_timeout) {
                Ok(Some(window_id)) => {
                    let facts_timeout = read_timeout(pid_budget, budget, clock());
                    if facts_timeout.is_zero() {
                        next_resume.get_or_insert(pid);
                        break;
                    }
                    match reads.read_facts(&element, facts_timeout) {
                        Ok(facts) => {
                            facts_by_window.insert(window_id, facts);
                            facts_read_seq.insert(window_id, read_seq);
                        }
                        Err(error) => {
                            errors_by_window.insert(window_id, error);
                        }
                    }
                }
                Ok(None) => {}
                // Without a window id the fact cannot be keyed; the read is
                // simply missing this generation.
                Err(_) => {}
            }
        }
    }
    // Carry the application this generation could not finish to the next one.
    *resume_at = next_resume;
    enumeration_gaps.sort_by_key(|gap| gap.pid);

    // Focus is one user-facing application and normally answers at once. It is
    // still bounded: if the generation has no time left, report a timeout so
    // the publisher keeps the previous focus fact instead of adopting an
    // unknown one.
    let focused = if budget.expired(clock()) {
        Err(ReadError::Timeout(
            "AX focus read after the capture generation budget".into(),
        ))
    } else {
        reads.focused(budget.remaining(clock()))
    };
    let windows_by_id = windows
        .iter()
        .cloned()
        .map(|window| (window.id, window))
        .collect();

    Ok(WindowSnapshot {
        captured_at: clock(),
        request_id: 0,
        invalidation_epoch: 0,
        windows,
        windows_by_id,
        facts_by_window,
        facts_read_seq,
        facts_age_by_window: HashMap::new(),
        errors_by_window,
        errors_by_pid,
        enumeration_gaps,
        hidden_by_pid,
        bundle_ids_by_pid,
        focused,
        capture_error: None,
        inventory_elapsed: Duration::ZERO,
    })
}

/// Real windows the WindowServer reports for each application.
///
/// Only normal-layer records with both extents at least
/// [`MIN_REAL_WINDOW_EXTENT`] count: a status-item strip or a shadow record is
/// not a window the user can see, and an application that owns only those is
/// genuinely windowless rather than unenumerated. Spool's own windows are
/// excluded, matching the rest of the capture.
fn real_window_counts(windows: &[Window], own_process: ProcessId) -> HashMap<ProcessId, usize> {
    let mut counts = HashMap::new();
    for window in windows {
        if window.pid == own_process || !is_real_window(window) {
            continue;
        }
        *counts.entry(window.pid).or_insert(0) += 1;
    }
    counts
}

/// Real windows the WindowServer reports on-screen right now.
///
/// `AXWindows` only covers this set; an application absent from it has no
/// layout-writable window this generation. Only `is_on_screen` is used, never a
/// Space attribution: which Space a window is on stays a live read.
fn on_screen_window_counts(
    windows: &[Window],
    own_process: ProcessId,
) -> HashMap<ProcessId, usize> {
    let mut counts = HashMap::new();
    for window in windows {
        if window.pid == own_process || !window.is_on_screen || !is_real_window(window) {
            continue;
        }
        *counts.entry(window.pid).or_insert(0) += 1;
    }
    counts
}

fn is_real_window(window: &Window) -> bool {
    window.layer == spool_domain::WindowLayer::Normal
        && window.cg_bounds.is_some_and(|bounds| {
            bounds.size.width >= MIN_REAL_WINDOW_EXTENT
                && bounds.size.height >= MIN_REAL_WINDOW_EXTENT
        })
}

/// Whether one application's successful `AXWindows` read covered fewer windows
/// than the inventory reports on-screen.
///
/// A gap is only recorded when the WindowServer still reports real windows for
/// the application; otherwise the application really has none and recording it
/// would bury the signal under menubar agents. The enumeration count is a
/// heuristic: `AXWindows` can list panels that are not real windows, so
/// [`EnumerationGapReason::PartialEnumeration`] is diagnostic only and never
/// deletes or downgrades a fact.
fn enumeration_gap(
    pid: ProcessId,
    real_windows: usize,
    on_screen_windows: usize,
    enumerated_windows: usize,
) -> Option<WindowEnumerationGap> {
    if real_windows == 0 {
        return None;
    }
    let reason = if enumerated_windows == 0 {
        if on_screen_windows == 0 {
            EnumerationGapReason::NoOnScreenWindow
        } else {
            EnumerationGapReason::EmptyOnScreenEnumeration
        }
    } else if enumerated_windows < on_screen_windows {
        EnumerationGapReason::PartialEnumeration
    } else {
        return None;
    };
    Some(WindowEnumerationGap {
        pid,
        real_windows,
        on_screen_windows,
        enumerated_windows,
        reason,
    })
}

fn capture_focused_within(timeout: Duration) -> Result<Option<FocusedWindowSnapshot>, ReadError> {
    let Some((window_id, pid, element)) = accessibility::focused_window_within(timeout)? else {
        return Ok(None);
    };
    Ok(Some(focused_snapshot(
        window_id,
        pid,
        accessibility::read_facts_within(&element, timeout),
    )))
}

/// Identifying the focused window and reading its facts are separate reads.
///
/// A failed fact read must not throw away the window the user is actually
/// looking at: that would freeze focus adoption on the previous owner even
/// though the system focus was read fine. Unknown facts degrade to empty; the
/// backdrop already treats unknown coverage as "show" rather than "hide".
fn focused_snapshot(
    window_id: WindowId,
    pid: ProcessId,
    facts: Result<AXWindowFacts, ReadError>,
) -> FocusedWindowSnapshot {
    FocusedWindowSnapshot {
        window_id,
        pid,
        facts: facts.unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AXWindowFacts, ApplicationResponsiveness, EnumerationGapReason, FocusedWindowSnapshot,
        GenerationBudget, GenerationReads, RecentFocusedWindow, RecentWindowFact,
        SNAPSHOT_GENERATION_BUDGET, SNAPSHOT_PID_BUDGET, SnapshotCacheState, WindowEnumerationGap,
        WindowSnapshot, capture_generation, capture_with, enumeration_gap, focused_snapshot,
        on_screen_window_counts, real_window_counts, skips_ax_enumeration,
    };
    #[cfg(debug_assertions)]
    use super::{CAPTURE_STALL_ENV, system_probe_capture_stall};

    /// The real-machine stuck-snapshot case has no on-demand reproduction, so
    /// the probe needs this seam. It must stay bounded: a debug daemon that
    /// wedges on a mistyped value would look like the bug it measures.
    #[cfg(debug_assertions)]
    #[test]
    fn the_capture_stall_seam_is_explicit_and_bounded() {
        // SAFETY: this test only writes the one variable it reads, and no other
        // test in this binary reads it.
        unsafe {
            std::env::set_var(CAPTURE_STALL_ENV, "1200");
        }
        assert_eq!(
            system_probe_capture_stall(),
            Some(std::time::Duration::from_millis(1200))
        );
        for invalid in ["", "0", "5001", "-5", "1.5", "soon"] {
            // SAFETY: see above.
            unsafe {
                std::env::set_var(CAPTURE_STALL_ENV, invalid);
            }
            assert_eq!(system_probe_capture_stall(), None, "{invalid:?}");
        }
        // SAFETY: see above.
        unsafe {
            std::env::remove_var(CAPTURE_STALL_ENV);
        }
        assert_eq!(system_probe_capture_stall(), None);
    }
    use spool_domain::{
        ProcessId, ReadError, RecentWindowSnapshot, Window, WindowFactAge, WindowId,
    };
    use std::cell::Cell;
    use std::collections::{HashMap, HashSet};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    /// The window identity and its AX facts are separate reads. A host whose
    /// AX can name the focused window but not read one of its attributes must
    /// still yield that window, or focus adoption freezes on the old owner.
    #[test]
    fn an_unreadable_focused_window_fact_keeps_the_window_identity() {
        let focused = focused_snapshot(
            WindowId(74),
            ProcessId(1019),
            Err(ReadError::Timeout("AX attribute AXTitle".into())),
        );
        assert_eq!(focused.window_id, WindowId(74));
        assert_eq!(focused.pid, ProcessId(1019));
        assert_eq!(
            focused.facts.frame, None,
            "unknown geometry must stay unknown, not be invented"
        );
    }

    fn snapshot() -> WindowSnapshot {
        WindowSnapshot {
            captured_at: std::time::Instant::now(),
            request_id: 0,
            invalidation_epoch: 0,
            windows: Vec::new(),
            windows_by_id: Default::default(),
            facts_by_window: Default::default(),
            facts_read_seq: Default::default(),
            facts_age_by_window: Default::default(),
            errors_by_window: Default::default(),
            errors_by_pid: Default::default(),
            enumeration_gaps: Vec::new(),
            hidden_by_pid: Default::default(),
            bundle_ids_by_pid: Default::default(),
            focused: Ok(None),
            capture_error: None,
            inventory_elapsed: Duration::ZERO,
        }
    }

    fn snapshot_with_recent_fact(
        window_id: WindowId,
        frame: spool_domain::Rect,
        full_screen: bool,
    ) -> WindowSnapshot {
        let mut snapshot = snapshot();
        snapshot.windows.push(Window {
            id: window_id,
            pid: ProcessId(1),
            app_name: None,
            layer: spool_domain::WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: None,
        });
        snapshot
            .windows_by_id
            .insert(window_id, snapshot.windows[0].clone());
        snapshot.facts_by_window.insert(
            window_id,
            crate::accessibility::AXWindowFacts {
                frame: Some(frame),
                is_full_screen: full_screen,
                ..Default::default()
            },
        );
        snapshot
    }

    fn snapshot_with_focused(window_id: WindowId) -> WindowSnapshot {
        let mut snapshot = snapshot_with_recent_fact(
            window_id,
            spool_domain::Rect::new(0.0, 0.0, 10.0, 10.0),
            false,
        );
        snapshot.focused = Ok(Some(FocusedWindowSnapshot {
            window_id,
            pid: ProcessId(1),
            facts: Default::default(),
        }));
        snapshot
    }

    fn retained_focused(window_id: WindowId) -> RecentFocusedWindow {
        RecentFocusedWindow {
            window: Window {
                id: window_id,
                pid: ProcessId(1),
                app_name: None,
                layer: spool_domain::WindowLayer::Normal,
                is_on_screen: true,
                snapshot: None,
                cg_bounds: None,
            },
            facts: Default::default(),
            hidden: false,
        }
    }

    fn retained_focus_id(state: &SnapshotCacheState) -> Option<WindowId> {
        state
            .recent_focused_window()
            .map(|focused| focused.window.id)
    }

    fn focused_window(window_id: WindowId) -> FocusedWindowSnapshot {
        FocusedWindowSnapshot {
            window_id,
            pid: ProcessId(1),
            facts: Default::default(),
        }
    }

    /// The event-time reader (`ApplicationActivated`) and the notification
    /// reader (`AXFocusedWindowChanged`) share one retained slot. The one that
    /// *started* its AX read later owns the answer, even when the older read
    /// finishes last: writing back a result must not resurrect what the user
    /// already moved away from.
    #[test]
    fn an_older_focus_read_cannot_replace_a_newer_retained_fact() {
        let mut state = SnapshotCacheState::default();
        let older = state.reserve_focus_read_seq();
        let newer = state.reserve_focus_read_seq();

        // The newer read finishes first and is adopted.
        state.replace_recent_focused(Some(retained_focused(WindowId(9))), newer);
        // The older read finishes last; its answer is stale and must be
        // discarded, not written back.
        state.replace_recent_focused(Some(retained_focused(WindowId(7))), older);
        assert_eq!(
            retained_focus_id(&state),
            Some(WindowId(9)),
            "the late write from the older read must not undo the newer focus fact"
        );
    }

    /// When the reads complete in the order they started, each newer read
    /// still wins — the gate must not turn into "first write sticks".
    #[test]
    fn a_newer_focus_read_replaces_the_retained_fact() {
        let mut state = SnapshotCacheState::default();
        let older = state.reserve_focus_read_seq();
        state.replace_recent_focused(Some(retained_focused(WindowId(7))), older);
        let newer = state.reserve_focus_read_seq();
        state.replace_recent_focused(Some(retained_focused(WindowId(9))), newer);
        assert_eq!(retained_focus_id(&state), Some(WindowId(9)));
    }

    /// `Ok(None)` means "no application holds focus" and clears the retained
    /// fact — but only when it comes from a read at least as new as the one
    /// the retained fact came from.
    #[test]
    fn an_older_empty_focus_read_cannot_clear_a_newer_retained_fact() {
        let mut state = SnapshotCacheState::default();
        let older = state.reserve_focus_read_seq();
        let newer = state.reserve_focus_read_seq();
        state.replace_focused(Ok(Some(focused_window(WindowId(9)))), newer);
        state.replace_focused(Ok(None), older);
        assert_eq!(
            retained_focus_id(&state),
            Some(WindowId(9)),
            "a stale empty read must not erase a newer focus fact"
        );

        let current = state.reserve_focus_read_seq();
        state.replace_focused(Ok(None), current);
        assert_eq!(
            retained_focus_id(&state),
            None,
            "an empty read at least as new as the retained fact clears it"
        );
    }

    /// The engine loop re-reads the retained focus fact on every tick while a
    /// snapshot generation is pending. A synchronous read (the
    /// `ApplicationActivated` fast path) must be able to replace that fact, or
    /// the loop re-adopts the previous application and undoes the live answer.
    #[test]
    fn a_live_focus_read_replaces_the_retained_fact_while_a_generation_is_pending() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(request, snapshot_with_focused(WindowId(7))));
        state.consume();
        assert_eq!(
            state
                .recent_focused_window()
                .map(|focused| focused.window.id),
            Some(WindowId(7)),
            "a published generation seeds the retained focus fact"
        );

        // The next generation is not ready yet.
        assert!(state.prepare().is_none());
        let seq = state.reserve_focus_read_seq();
        state.replace_recent_focused(Some(retained_focused(WindowId(9))), seq);
        assert_eq!(
            state
                .recent_focused_window()
                .map(|focused| focused.window.id),
            Some(WindowId(9)),
            "the live read must win over the older published fact"
        );
    }

    #[test]
    fn a_denied_capture_surfaces_as_a_global_accessibility_error() {
        let snapshot = std::sync::Arc::new(WindowSnapshot::failed(ReadError::AccessibilityDenied));
        assert_eq!(
            snapshot.as_result().unwrap_err(),
            ReadError::AccessibilityDenied,
            "the process losing Accessibility must still fail the whole read"
        );
    }

    #[test]
    fn prepare_consumes_one_generation_then_requests_the_next() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(request, snapshot()));
        let prepared = state.prepare().expect("fresh snapshot is ready");
        assert_eq!(prepared.request_id, request.id);
        assert_eq!(prepared.invalidation_epoch, 0);
        state.consume();
        assert!(state.prepare().is_none());
        assert_ne!(
            state.next_refresh().map(|request| request.id),
            Some(request.id)
        );
    }

    #[test]
    fn recent_window_fact_survives_snapshot_invalidation() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(
            request,
            snapshot_with_recent_fact(
                WindowId(7),
                spool_domain::Rect::new(10.0, 20.0, 30.0, 40.0),
                true
            )
        ));
        state.invalidate(super::InvalidationScope::Inventory);
        assert_eq!(
            state.recent_window_fact(WindowId(7)),
            Some(RecentWindowFact {
                frame: Some(spool_domain::Rect::new(10.0, 20.0, 30.0, 40.0)),
                is_full_screen: true,
                snapshot: RecentWindowSnapshot {
                    pid: ProcessId(1),
                    app_name: None,
                    title: None,
                    frame: Some(spool_domain::Rect::new(10.0, 20.0, 30.0, 40.0)),
                    is_on_screen: true,
                    is_minimized: false,
                    is_hidden: false,
                    facts_age: WindowFactAge::Current {
                        generation: request.id,
                    },
                },
            }),
            "the last known per-window fact must remain readable after invalidation"
        );
        assert!(matches!(state.current(), Err(ReadError::Unavailable(_))));
    }

    #[test]
    fn recent_window_fact_uses_the_latest_published_generation() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let first = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(
            first,
            snapshot_with_recent_fact(
                WindowId(7),
                spool_domain::Rect::new(10.0, 20.0, 30.0, 40.0),
                true
            )
        ));
        state.consume();
        assert!(state.prepare().is_none());
        let second = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(
            second,
            snapshot_with_recent_fact(
                WindowId(7),
                spool_domain::Rect::new(50.0, 60.0, 70.0, 80.0),
                false
            )
        ));
        assert_eq!(
            state.recent_window_fact(WindowId(7)),
            Some(RecentWindowFact {
                frame: Some(spool_domain::Rect::new(50.0, 60.0, 70.0, 80.0)),
                is_full_screen: false,
                snapshot: RecentWindowSnapshot {
                    pid: ProcessId(1),
                    app_name: None,
                    title: None,
                    frame: Some(spool_domain::Rect::new(50.0, 60.0, 70.0, 80.0)),
                    is_on_screen: true,
                    is_minimized: false,
                    is_hidden: false,
                    facts_age: WindowFactAge::Current {
                        generation: second.id,
                    },
                },
            }),
            "a newer published generation must replace the remembered fact"
        );
    }

    #[test]
    fn recent_window_fact_is_unknown_before_any_snapshot() {
        let state = SnapshotCacheState::default();
        assert_eq!(state.recent_window_fact(WindowId(7)), None);
    }

    fn inventory_window(window_id: WindowId, pid: ProcessId, is_on_screen: bool) -> Window {
        Window {
            id: window_id,
            pid,
            app_name: Some("Terminal".into()),
            layer: spool_domain::WindowLayer::Normal,
            is_on_screen,
            snapshot: None,
            cg_bounds: None,
        }
    }

    /// One generation whose inventory contains exactly these windows; only the
    /// windows in `enumerated` also carry facts, like a Space-scoped
    /// `AXWindows` read.
    fn generation_snapshot(
        windows: Vec<Window>,
        enumerated: &[(WindowId, spool_domain::Rect)],
        hidden: &[ProcessId],
    ) -> WindowSnapshot {
        let mut snapshot = snapshot();
        snapshot.windows_by_id = windows
            .iter()
            .cloned()
            .map(|window| (window.id, window))
            .collect();
        snapshot.windows = windows;
        for (window_id, frame) in enumerated {
            snapshot.facts_by_window.insert(
                *window_id,
                crate::accessibility::AXWindowFacts {
                    title: Some(format!("title {}", window_id.0)),
                    frame: Some(*frame),
                    is_minimized: true,
                    ..Default::default()
                },
            );
            // Read before any invalidation: the first invalidation this test
            // raises supersedes it.
            snapshot.facts_read_seq.insert(*window_id, 0);
        }
        snapshot.hidden_by_pid = hidden.iter().map(|pid| (*pid, true)).collect();
        snapshot
    }

    /// Publish one generation the way the worker loop does: prepare, take the
    /// request, publish, consume.
    fn publish_generation(
        state: &mut SnapshotCacheState,
        snapshot: WindowSnapshot,
    ) -> super::RefreshRequest {
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(request, snapshot));
        state.consume();
        request
    }

    /// ADR-0034: a window this generation did not enumerate keeps its
    /// Accessibility facts but every inventory/AppKit field is refreshed, so
    /// `dump` can no longer report a window on another Space as on-screen.
    #[test]
    fn a_retained_fact_refreshes_on_screen_and_hidden_from_the_current_generation() {
        let mut state = SnapshotCacheState::default();
        let rect = spool_domain::Rect::new(10.0, 20.0, 300.0, 400.0);
        let first = publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[(WindowId(7), rect)],
                &[],
            ),
        );
        let fact = state.recent_window_fact(WindowId(7)).expect("current fact");
        assert_eq!(
            fact.snapshot.facts_age,
            WindowFactAge::Current {
                generation: first.id
            }
        );
        assert!(fact.snapshot.is_on_screen);
        assert!(!fact.snapshot.is_hidden);

        let second = publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), false)],
                &[],
                &[ProcessId(1)],
            ),
        );
        assert!(second.id > first.id);
        let fact = state
            .recent_window_fact(WindowId(7))
            .expect("retained fact");
        assert_eq!(
            fact.snapshot.facts_age,
            WindowFactAge::Retained {
                generation: first.id
            },
            "the generation that actually read the AX facts is the one reported"
        );
        assert!(
            !fact.snapshot.is_on_screen,
            "on-screen must follow this generation's inventory, never the retained read"
        );
        assert!(
            fact.snapshot.is_hidden,
            "hidden is an AppKit fact refreshed every generation"
        );
        assert_eq!(fact.snapshot.title.as_deref(), Some("title 7"));
        assert_eq!(fact.snapshot.frame, Some(rect));
    }

    /// Only a successful inventory read may delete a retained fact.
    #[test]
    fn a_window_absent_from_a_successful_inventory_is_pruned() {
        let mut state = SnapshotCacheState::default();
        publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[(WindowId(7), spool_domain::Rect::new(0.0, 0.0, 10.0, 10.0))],
                &[],
            ),
        );
        publish_generation(&mut state, generation_snapshot(Vec::new(), &[], &[]));
        assert_eq!(
            state.recent_window_fact(WindowId(7)),
            None,
            "a window the WindowServer no longer lists anywhere must not keep its facts"
        );
        assert!(!state.retained_window_facts.contains_key(&WindowId(7)));
    }

    /// A failed generation is a missing read, not an empty world.
    #[test]
    fn a_failed_generation_neither_prunes_nor_ages_the_ledger() {
        let mut state = SnapshotCacheState::default();
        let rect = spool_domain::Rect::new(0.0, 0.0, 40.0, 50.0);
        let first = publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[(WindowId(7), rect)],
                &[],
            ),
        );

        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(
            request,
            WindowSnapshot::failed(ReadError::AccessibilityDenied)
        ));
        state.consume();
        assert!(
            state.recent_window_fact(WindowId(7)).is_some(),
            "losing Accessibility must not erase facts the user could still be looking at"
        );

        let recovered = publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[],
                &[],
            ),
        );
        assert!(recovered.id > request.id);
        assert_eq!(
            state
                .recent_window_fact(WindowId(7))
                .expect("retained fact")
                .snapshot
                .facts_age,
            WindowFactAge::Retained {
                generation: first.id
            },
            "the first recovered generation still reports the old read generation"
        );
    }

    /// A WindowID the system reused belongs to a different window; inheriting
    /// the previous title/frame would describe a window that no longer exists.
    #[test]
    fn a_reused_window_id_does_not_inherit_retained_facts() {
        let mut state = SnapshotCacheState::default();
        publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[(WindowId(7), spool_domain::Rect::new(0.0, 0.0, 10.0, 10.0))],
                &[],
            ),
        );
        publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(2), true)],
                &[],
                &[],
            ),
        );
        assert_eq!(
            state.recent_window_fact(WindowId(7)),
            None,
            "the same id under a new owner is a different window"
        );
    }

    /// Retained facts are diagnostic only: the snapshot's current-fact map must
    /// not grow an entry, because `live_window`/layout read exactly that map.
    #[test]
    fn retained_facts_never_enter_the_current_fact_map() {
        let mut state = SnapshotCacheState::default();
        publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[(WindowId(7), spool_domain::Rect::new(0.0, 0.0, 10.0, 10.0))],
                &[],
            ),
        );
        publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[],
                &[],
            ),
        );

        let snapshot = state.current().expect("published snapshot");
        assert!(
            !snapshot.facts_by_window.contains_key(&WindowId(7)),
            "a retained fact is not a current fact"
        );
        assert_eq!(
            snapshot.facts_age_by_window.get(&WindowId(7)),
            Some(&WindowFactAge::Retained { generation: 1 }),
            "the age map names the generation that read it"
        );
        assert!(state.recent_window_fact(WindowId(7)).is_some());
    }

    /// An older generation whose publish is rejected must not advance ages or
    /// prune: the newer invalidation already owns the ledger.
    #[test]
    fn a_rejected_older_generation_leaves_the_ledger_untouched() {
        let mut state = SnapshotCacheState::default();
        let first = publish_generation(
            &mut state,
            generation_snapshot(
                vec![inventory_window(WindowId(7), ProcessId(1), true)],
                &[(WindowId(7), spool_domain::Rect::new(0.0, 0.0, 10.0, 10.0))],
                &[],
            ),
        );
        let before = state.recent_window_fact(WindowId(7));

        // A refresh captured before the invalidation finishes afterwards with
        // an empty inventory; it must be discarded, not prune the window.
        assert!(state.prepare().is_none());
        let stale = state.next_refresh().expect("refresh is in flight");
        state.invalidate(super::InvalidationScope::Inventory);
        assert!(!state.publish(stale, generation_snapshot(Vec::new(), &[], &[])));

        assert_eq!(state.recent_window_fact(WindowId(7)), before);
        assert_eq!(
            state
                .retained_window_facts
                .get(&WindowId(7))
                .map(|f| f.read_generation),
            Some(first.id)
        );
    }

    #[test]
    fn focused_fact_refresh_does_not_require_a_full_snapshot_generation() {
        let mut state = SnapshotCacheState::default();
        let seq = state.reserve_focus_read_seq();
        state.replace_focused(
            Ok(Some(super::FocusedWindowSnapshot {
                window_id: WindowId(8),
                pid: ProcessId(2),
                facts: crate::accessibility::AXWindowFacts {
                    frame: Some(spool_domain::Rect::new(10.0, 20.0, 30.0, 40.0)),
                    ..Default::default()
                },
            })),
            seq,
        );
        let focused = state.recent_focused_window().expect("focused fact");
        assert_eq!(focused.window.id, WindowId(8));
        assert_eq!(
            focused.facts.frame,
            Some(spool_domain::Rect::new(10.0, 20.0, 30.0, 40.0))
        );
        assert!(
            state.next_refresh().is_none(),
            "an explicit focused refresh must not enqueue a full snapshot generation"
        );
    }

    #[test]
    fn focused_fact_refresh_keeps_the_last_known_focus_when_capture_fails() {
        let mut state = SnapshotCacheState::default();
        let seq = state.reserve_focus_read_seq();
        state.replace_focused(
            Ok(Some(super::FocusedWindowSnapshot {
                window_id: WindowId(8),
                pid: ProcessId(2),
                facts: crate::accessibility::AXWindowFacts::default(),
            })),
            seq,
        );
        let failed = state.reserve_focus_read_seq();
        state.replace_focused(
            Err(ReadError::Unavailable("synthetic refusal".into())),
            failed,
        );
        assert_eq!(
            state
                .recent_focused_window()
                .map(|focused| focused.window.id),
            Some(WindowId(8)),
            "a failed focused refresh must not erase a usable prior fact"
        );
    }

    #[test]
    fn focused_fact_invalidation_keeps_the_last_known_focus() {
        let mut state = SnapshotCacheState::default();
        let seq = state.reserve_focus_read_seq();
        state.replace_focused(
            Ok(Some(super::FocusedWindowSnapshot {
                window_id: WindowId(8),
                pid: ProcessId(2),
                facts: crate::accessibility::AXWindowFacts::default(),
            })),
            seq,
        );
        state.invalidate(super::InvalidationScope::Inventory);
        assert_eq!(
            state
                .recent_focused_window()
                .map(|focused| focused.window.id),
            Some(WindowId(8)),
            "snapshot invalidation must not erase the background focused fact"
        );
    }

    #[test]
    fn invalidation_rejects_the_published_snapshot_until_refresh() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(request, snapshot()));

        state.invalidate(super::InvalidationScope::Inventory);
        assert!(matches!(state.current(), Err(ReadError::Unavailable(_))));
        let scheduled = state
            .next_refresh()
            .expect("invalidation immediately schedules a refresh");
        assert_eq!(scheduled.invalidation_epoch, 1);
        assert!(state.prepare().is_none());
        let refresh = state.next_refresh().expect("invalidation keeps refresh");
        assert_eq!(refresh.id, scheduled.id);
        assert!(state.publish(refresh, snapshot()));
        let current = state.current().expect("refreshed snapshot is readable");
        assert_eq!(current.request_id, refresh.id);
        assert_eq!(current.invalidation_epoch, 1);
    }

    /// An *inventory* change still refuses the in-flight pass: its window list
    /// may no longer describe the system.
    #[test]
    fn invalidation_during_capture_discards_the_result_and_refreshes_again() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        state.invalidate(super::InvalidationScope::Inventory);

        assert!(!state.publish(request, snapshot()));
        state.abandon_stale_refresh();
        let refresh = state.next_refresh().expect("new refresh is in flight");
        assert_eq!(refresh.invalidation_epoch, 1);
        assert!(state.publish(refresh, snapshot()));
        assert!(state.current().is_ok());
    }

    fn two_window_generation() -> WindowSnapshot {
        generation_snapshot(
            vec![
                inventory_window(WindowId(7), ProcessId(1), true),
                inventory_window(WindowId(8), ProcessId(2), true),
            ],
            &[
                (WindowId(7), spool_domain::Rect::new(0.0, 0.0, 100.0, 100.0)),
                (
                    WindowId(8),
                    spool_domain::Rect::new(200.0, 0.0, 100.0, 100.0),
                ),
            ],
            &[],
        )
    }

    /// A window that moved while the pass ran says nothing about the other
    /// windows: the pass publishes and only that window's read is retired, so
    /// it keeps its previous retained fact instead of reaching layout as a
    /// current one (ADR-0034).
    #[test]
    fn a_window_invalidation_during_capture_publishes_and_retires_only_that_window() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        state.invalidate(super::InvalidationScope::Window(WindowId(7)));

        assert!(
            state.publish(request, two_window_generation()),
            "a fact-scoped change must not throw away the whole generation"
        );
        let published = state.snapshot.clone().expect("published");
        assert!(
            !published.facts_by_window.contains_key(&WindowId(7)),
            "the window that changed is no longer a current fact"
        );
        assert!(
            published.facts_by_window.contains_key(&WindowId(8)),
            "an untouched window keeps its current fact"
        );
        assert!(state.current().is_ok());
    }

    /// The published generation stays readable: the retired window is missing
    /// a *current* fact, not the whole inventory.
    /// The generation that retires a fact must schedule the one that reads it
    /// again; a command reader never calls `prepare` and would otherwise keep
    /// the retired fact forever on a quiet desktop.
    #[test]
    fn a_generation_that_retires_a_fact_schedules_the_next_read() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        state.invalidate(super::InvalidationScope::Window(WindowId(7)));

        assert!(state.publish(request, two_window_generation()));
        assert!(
            state.next_refresh().is_some(),
            "the retired window still needs a current fact"
        );
    }

    #[test]
    fn a_window_invalidation_does_not_make_the_published_generation_unreadable() {
        let mut state = SnapshotCacheState::default();
        let first = publish_generation(&mut state, two_window_generation());
        state.invalidate(super::InvalidationScope::Window(WindowId(7)));
        let current = state
            .current()
            .expect("a window-scoped change does not invalidate the inventory");
        assert_eq!(current.request_id, first.id);
    }

    #[test]
    fn an_application_invalidation_retires_only_that_applications_windows() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        state.invalidate(super::InvalidationScope::Application(ProcessId(1)));

        assert!(state.publish(request, two_window_generation()));
        let published = state.snapshot.clone().expect("published");
        assert!(!published.facts_by_window.contains_key(&WindowId(7)));
        assert!(published.facts_by_window.contains_key(&WindowId(8)));
    }

    /// A fact read *after* the change is newer than it, so it stays current:
    /// only reads that started before the change are retired.
    #[test]
    fn a_fact_read_after_the_invalidation_stays_current() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        state.invalidate(super::InvalidationScope::Window(WindowId(7)));
        let mut snapshot = two_window_generation();
        snapshot.facts_read_seq.insert(WindowId(7), 1);

        assert!(state.publish(request, snapshot));
        let published = state.snapshot.clone().expect("published");
        assert!(published.facts_by_window.contains_key(&WindowId(7)));
    }

    /// The reported failure: a change storm arriving faster than one capture
    /// used to make every generation stale, so nothing was ever published.
    /// Scoped changes now retire the affected window and let each pass through.
    #[test]
    fn a_scoped_invalidation_storm_still_publishes_every_generation() {
        let mut state = SnapshotCacheState::default();
        for _ in 0..20 {
            assert!(state.prepare().is_none());
            let request = state.next_refresh().expect("refresh is in flight");
            // An event lands while the pass is running.
            state.invalidate(super::InvalidationScope::Window(WindowId(7)));
            assert!(
                state.publish(request, two_window_generation()),
                "each pass publishes instead of being discarded"
            );
            state.consume();
        }
        assert!(state.current().is_ok());
    }

    #[test]
    fn unresponsive_cooldown_doubles_to_a_bound() {
        use super::{UNRESPONSIVE_MAX_COOLDOWN, unresponsive_cooldown};
        assert_eq!(unresponsive_cooldown(1), std::time::Duration::from_secs(1));
        assert_eq!(unresponsive_cooldown(2), std::time::Duration::from_secs(2));
        assert_eq!(unresponsive_cooldown(3), std::time::Duration::from_secs(4));
        assert_eq!(unresponsive_cooldown(4), std::time::Duration::from_secs(8));
        assert_eq!(unresponsive_cooldown(5), std::time::Duration::from_secs(16));
        assert_eq!(unresponsive_cooldown(6), std::time::Duration::from_secs(32));
        assert_eq!(unresponsive_cooldown(7), UNRESPONSIVE_MAX_COOLDOWN);
        assert_eq!(unresponsive_cooldown(9), UNRESPONSIVE_MAX_COOLDOWN);
    }

    /// One missed read is transient: the next attempt still happens. Only a
    /// process that misses again is left alone, and a success forgets it
    /// immediately.
    #[test]
    fn a_single_timeout_does_not_start_a_cooldown_but_a_streak_does() {
        use super::ApplicationResponsiveness;
        let mut responsiveness = ApplicationResponsiveness::default();
        let now = std::time::Instant::now();
        assert!(responsiveness.may_read(ProcessId(1), now));
        responsiveness.record_timeout(ProcessId(1), now, 1);
        assert!(
            responsiveness.may_read(ProcessId(1), now),
            "a busy application is retried on the next generation"
        );
        responsiveness.record_timeout(ProcessId(1), now, 1);
        assert!(
            !responsiveness.may_read(ProcessId(1), now),
            "a second consecutive timeout starts the cooldown"
        );
        let after_cooldown = now + std::time::Duration::from_secs(2);
        assert!(responsiveness.may_read(ProcessId(1), after_cooldown));
        responsiveness.record_timeout(ProcessId(1), after_cooldown, 1);
        assert!(
            !responsiveness.may_read(ProcessId(1), after_cooldown),
            "a third timeout backs off further"
        );
        assert!(responsiveness.may_read(
            ProcessId(1),
            after_cooldown + std::time::Duration::from_secs(3)
        ));
        responsiveness.record_success(ProcessId(1), 1, now);
        assert!(responsiveness.may_read(ProcessId(1), now));
    }

    #[test]
    fn failed_capture_surfaces_once_then_retries_on_next_prepare() {
        let mut state = SnapshotCacheState::default();
        assert!(state.prepare().is_none());
        let request = state.next_refresh().expect("refresh is in flight");
        assert!(state.publish(
            request,
            WindowSnapshot::failed(ReadError::Timeout("AXWindows".into()))
        ));

        assert!(matches!(state.current(), Err(ReadError::Timeout(_))));
        assert!(state.prepare().is_some());
        state.consume();
        assert!(state.prepare().is_none());
        let next = state.next_refresh().expect("next refresh scheduled");
        assert!(next.id > request.id);
    }

    #[test]
    fn prepare_pins_snapshot_across_mid_reconcile_invalidation_until_commit() {
        let cache = super::WindowSnapshotCache {
            shared: std::sync::Arc::new(super::SharedCache {
                state: std::sync::Mutex::new(SnapshotCacheState::default()),
                ready: std::sync::Condvar::new(),
            }),
        };
        assert!(!cache.prepare());
        let request = {
            let state = cache.shared.state.lock().expect("lock");
            state.next_refresh().expect("refresh scheduled")
        };
        assert!(
            cache
                .shared
                .state
                .lock()
                .expect("lock")
                .publish(request, snapshot())
        );

        assert!(cache.prepare());
        cache.invalidate(super::InvalidationScope::Inventory);
        assert!(
            cache.current().is_ok(),
            "pinned snapshot remains valid for the current reconcile pass"
        );
        cache.commit();
        assert!(
            matches!(cache.current(), Err(ReadError::Unavailable(_))),
            "after commit, subsequent reads observe the invalidation"
        );
    }

    fn cg_window(
        id: u32,
        pid: i32,
        layer: spool_domain::WindowLayer,
        bounds: spool_domain::Rect,
    ) -> Window {
        Window {
            id: WindowId(id),
            pid: ProcessId(pid),
            app_name: None,
            layer,
            is_on_screen: false,
            snapshot: None,
            cg_bounds: Some(bounds),
        }
    }

    /// `AXWindows` lists only the active Space's windows, so an application
    /// whose windows are elsewhere answers empty without an error. The
    /// generation must mark that application as unenumerated — but only when
    /// the WindowServer still shows it owns a real window, or every menubar
    /// agent would be reported on every snapshot.
    #[test]
    fn an_empty_enumeration_over_real_windows_is_recorded_as_unenumerated() {
        let mut on_screen = cg_window(
            1,
            7,
            spool_domain::WindowLayer::Normal,
            spool_domain::Rect::new(0.0, 0.0, 900.0, 600.0),
        );
        on_screen.is_on_screen = true;
        let windows = [
            on_screen,
            // A per-application helper strip, not a window the user sees.
            cg_window(
                2,
                8,
                spool_domain::WindowLayer::Normal,
                spool_domain::Rect::new(0.0, 0.0, 1920.0, 30.0),
            ),
            cg_window(
                3,
                9,
                spool_domain::WindowLayer::Floating,
                spool_domain::Rect::new(10.0, 10.0, 200.0, 200.0),
            ),
            cg_window(
                4,
                999,
                spool_domain::WindowLayer::Normal,
                spool_domain::Rect::new(0.0, 0.0, 500.0, 500.0),
            ),
        ];

        let counts = real_window_counts(&windows, ProcessId(999));
        assert_eq!(counts.get(&ProcessId(7)), Some(&1));
        assert!(
            !counts.contains_key(&ProcessId(8)),
            "a 1920×30 status strip is not evidence of a real window"
        );
        assert!(
            !counts.contains_key(&ProcessId(9)),
            "a non-normal layer is not a real application window"
        );
        assert!(
            !counts.contains_key(&ProcessId(999)),
            "Spool's own windows are excluded like everywhere else in the capture"
        );

        let on_screen = on_screen_window_counts(&windows, ProcessId(999));
        assert_eq!(on_screen.get(&ProcessId(7)), Some(&1));
        assert!(
            !on_screen.contains_key(&ProcessId(8)),
            "a helper strip is never an on-screen real window"
        );

        assert_eq!(
            enumeration_gap(ProcessId(7), 1, 1, 0),
            Some(WindowEnumerationGap {
                pid: ProcessId(7),
                real_windows: 1,
                on_screen_windows: 1,
                enumerated_windows: 0,
                reason: EnumerationGapReason::EmptyOnScreenEnumeration,
            }),
            "an empty AXWindows over an on-screen window is a gap, not a windowless application"
        );
        assert_eq!(
            enumeration_gap(ProcessId(7), 1, 1, 1),
            None,
            "enumerating every on-screen window proves the application was enumerated"
        );
        assert_eq!(
            enumeration_gap(ProcessId(8), 0, 0, 0),
            None,
            "an application the WindowServer gives no real window is genuinely windowless"
        );
    }

    #[test]
    fn gap_reasons_distinguish_off_screen_from_not_yet_enumerated() {
        assert_eq!(
            enumeration_gap(ProcessId(3), 2, 0, 0).map(|gap| gap.reason),
            Some(EnumerationGapReason::NoOnScreenWindow),
            "real windows but none on-screen means another Space (or minimized/hidden)"
        );
        assert_eq!(
            enumeration_gap(ProcessId(3), 2, 2, 0).map(|gap| gap.reason),
            Some(EnumerationGapReason::EmptyOnScreenEnumeration),
            "on-screen windows the enumeration has not caught up with are a different gap"
        );
        assert_eq!(
            enumeration_gap(ProcessId(3), 3, 3, 1).map(|gap| gap.reason),
            Some(EnumerationGapReason::PartialEnumeration),
            "fewer enumerated than on-screen is a partial enumeration signal"
        );
        assert_eq!(
            enumeration_gap(ProcessId(3), 3, 1, 1),
            None,
            "enumerating every on-screen window is not a gap even when the application owns more"
        );
    }

    #[test]
    fn offscreen_prefilter_is_disabled_until_real_machine_evidence() {
        assert!(
            !skips_ax_enumeration(super::SKIP_OFFSCREEN_AX_ENUMERATION, 0),
            "the prefilter stays off until a real-machine comparison confirms kCGWindowIsOnscreen"
        );
        assert!(
            !skips_ax_enumeration(super::SKIP_OFFSCREEN_AX_ENUMERATION, 2),
            "an application with on-screen windows is always read"
        );
        assert!(
            skips_ax_enumeration(true, 0),
            "when enabled, a pid without on-screen windows is skipped"
        );
        assert!(
            !skips_ax_enumeration(true, 1),
            "when enabled, one on-screen window still needs the AX read"
        );
    }

    /// A window element the fake reads back without Accessibility.
    #[derive(Clone)]
    struct FakeElement {
        window_id: WindowId,
        facts: AXWindowFacts,
    }

    /// Deterministic stand-in for the real Accessibility reads.
    ///
    /// A PID in `unresponsive` burns exactly the budget it is handed and times
    /// out, which is what the real long tail costs; the clock advances by the
    /// simulated read instead of sleeping, so a 1.1 s generation is proven in
    /// microseconds and the elapsed generation time is an assertion.
    struct FakeReads {
        clock: Rc<Cell<Instant>>,
        unresponsive: HashSet<ProcessId>,
        /// How long `AXHidden` takes when the application answers. A delay
        /// longer than the handed timeout times out instead.
        hidden_delay: HashMap<ProcessId, Duration>,
        /// How long `AXWindows` takes when the application answers.
        window_delay: HashMap<ProcessId, Duration>,
        elements: HashMap<ProcessId, Vec<FakeElement>>,
        window_reads: HashMap<ProcessId, usize>,
        hidden_reads: HashMap<ProcessId, usize>,
        /// The timeout each `AXWindows` call was handed.
        element_timeouts: HashMap<ProcessId, Duration>,
        read_order: Vec<ProcessId>,
    }

    impl FakeReads {
        fn new(clock: Rc<Cell<Instant>>) -> Self {
            Self {
                clock,
                unresponsive: HashSet::new(),
                hidden_delay: HashMap::new(),
                window_delay: HashMap::new(),
                elements: HashMap::new(),
                window_reads: HashMap::new(),
                hidden_reads: HashMap::new(),
                element_timeouts: HashMap::new(),
                read_order: Vec::new(),
            }
        }

        fn advance(&self, duration: Duration) {
            self.clock.set(self.clock.get() + duration);
        }

        fn timed_read(
            &self,
            delay: Option<Duration>,
            timeout: Duration,
            default: Duration,
        ) -> bool {
            match delay {
                Some(delay) => {
                    self.advance(delay.min(timeout));
                    delay > timeout
                }
                None => {
                    self.advance(default);
                    false
                }
            }
        }
    }

    impl GenerationReads for FakeReads {
        type Window = FakeElement;

        fn app_is_hidden(&mut self, _pid: ProcessId) -> bool {
            false
        }

        fn bundle_identifier(&mut self, _pid: ProcessId) -> Result<Option<String>, ReadError> {
            Ok(None)
        }

        fn application_is_hidden(&mut self, pid: ProcessId, timeout: Duration) -> Option<bool> {
            *self.hidden_reads.entry(pid).or_default() += 1;
            if self.unresponsive.contains(&pid) {
                self.advance(timeout);
                None
            } else {
                let timed_out = self.timed_read(
                    self.hidden_delay.get(&pid).copied(),
                    timeout,
                    Duration::from_micros(100),
                );
                (!timed_out).then_some(false)
            }
        }

        fn window_elements(
            &mut self,
            pid: ProcessId,
            timeout: Duration,
        ) -> Result<Vec<Self::Window>, ReadError> {
            *self.window_reads.entry(pid).or_default() += 1;
            self.element_timeouts.insert(pid, timeout);
            self.read_order.push(pid);
            if self.unresponsive.contains(&pid) {
                self.advance(timeout);
                return Err(ReadError::Timeout("AXWindows".into()));
            }
            let timed_out = self.timed_read(
                self.window_delay.get(&pid).copied(),
                timeout,
                Duration::from_micros(300),
            );
            if timed_out {
                return Err(ReadError::Timeout("AXWindows".into()));
            }
            Ok(self.elements.get(&pid).cloned().unwrap_or_default())
        }

        fn window_id(
            &mut self,
            window: &Self::Window,
            _timeout: Duration,
        ) -> Result<Option<WindowId>, ReadError> {
            self.advance(Duration::from_micros(100));
            Ok(Some(window.window_id))
        }

        fn read_facts(
            &mut self,
            window: &Self::Window,
            _timeout: Duration,
        ) -> Result<AXWindowFacts, ReadError> {
            self.advance(Duration::from_micros(300));
            Ok(window.facts.clone())
        }

        fn focused(
            &mut self,
            _timeout: Duration,
        ) -> Result<Option<FocusedWindowSnapshot>, ReadError> {
            self.advance(Duration::from_micros(100));
            Ok(None)
        }
    }

    /// One inventory window with the Normal layer and real extent the capture
    /// counts as layout-writable.
    fn real_inventory_window(window_id: WindowId, pid: ProcessId, is_on_screen: bool) -> Window {
        Window {
            id: window_id,
            pid,
            app_name: Some("App".into()),
            layer: spool_domain::WindowLayer::Normal,
            is_on_screen,
            snapshot: None,
            cg_bounds: Some(spool_domain::Rect::new(0.0, 0.0, 300.0, 200.0)),
        }
    }

    fn fake_element(window_id: WindowId) -> FakeElement {
        FakeElement {
            window_id,
            facts: AXWindowFacts::default(),
        }
    }

    fn run_generation(
        reads: &mut FakeReads,
        responsiveness: &mut ApplicationResponsiveness,
        windows: Vec<Window>,
    ) -> WindowSnapshot {
        run_generation_resuming(reads, responsiveness, &mut None, windows)
    }

    fn run_generation_resuming(
        reads: &mut FakeReads,
        responsiveness: &mut ApplicationResponsiveness,
        resume_at: &mut Option<ProcessId>,
        windows: Vec<Window>,
    ) -> WindowSnapshot {
        let clock = Rc::clone(&reads.clock);
        let now = move || clock.get();
        let seq = || 0_u64;
        let budget = GenerationBudget::new(now());
        capture_generation(
            windows,
            reads,
            &now,
            &seq,
            responsiveness,
            resume_at,
            budget,
        )
        .expect("the fake reads never fail the whole generation")
    }

    /// The real-machine long tail: one application that never answers
    /// `AXHidden`/`AXWindows`. Before the budget it paid a full messaging
    /// timeout per read and the whole generation — and the reconcile gate —
    /// waited on it. Now it is cut at its own slice, the generation still
    /// publishes every other application's facts, and the gap is reported once.
    #[test]
    fn an_unresponsive_application_cannot_hold_the_generation() {
        let start = Instant::now();
        let clock = Rc::new(Cell::new(start));
        let (good, bad) = (ProcessId(101), ProcessId(202));
        let mut reads = FakeReads::new(Rc::clone(&clock));
        reads.unresponsive.insert(bad);
        reads
            .elements
            .insert(good, vec![fake_element(WindowId(10))]);
        let windows = vec![
            real_inventory_window(WindowId(10), good, true),
            real_inventory_window(WindowId(20), bad, false),
        ];
        let mut responsiveness = ApplicationResponsiveness::default();

        let snapshot = run_generation(&mut reads, &mut responsiveness, windows);

        let elapsed = clock.get().saturating_duration_since(start);
        assert!(
            elapsed <= SNAPSHOT_GENERATION_BUDGET,
            "one unresponsive application must not outlive the generation budget: {elapsed:?}"
        );
        assert!(
            elapsed >= SNAPSHOT_PID_BUDGET,
            "the slow application was cut at its slice, not answered for free: {elapsed:?}"
        );
        assert!(
            snapshot.facts_by_window.contains_key(&WindowId(10)),
            "the responsive application's facts still made it into the generation"
        );
        let gaps = snapshot
            .enumeration_gaps
            .iter()
            .filter(|gap| gap.pid == bad)
            .collect::<Vec<_>>();
        assert_eq!(gaps.len(), 1, "one gap per application, not one per read");
        assert_eq!(gaps[0].reason, EnumerationGapReason::UnresponsiveRead);
    }

    /// The bounded generation still becomes the published one: readers see the
    /// responsive application's facts instead of waiting for the slow one.
    #[test]
    fn a_generation_with_an_unresponsive_application_still_publishes() {
        let clock = Rc::new(Cell::new(Instant::now()));
        let (good, bad) = (ProcessId(101), ProcessId(202));
        let mut reads = FakeReads::new(Rc::clone(&clock));
        reads.unresponsive.insert(bad);
        reads
            .elements
            .insert(good, vec![fake_element(WindowId(10))]);
        let windows = vec![
            real_inventory_window(WindowId(10), good, true),
            real_inventory_window(WindowId(20), bad, false),
        ];
        let mut responsiveness = ApplicationResponsiveness::default();
        let snapshot = run_generation(&mut reads, &mut responsiveness, windows);

        let mut state = SnapshotCacheState::default();
        state.schedule_refresh();
        let request = state.next_refresh().expect("a refresh is in flight");
        assert!(state.publish(request, snapshot), "the generation publishes");

        let published = state.current().expect("the bounded generation is readable");
        assert!(published.facts_by_window.contains_key(&WindowId(10)));
    }

    /// Recovery: an application that answers again replaces its missing facts
    /// on the next generation instead of staying stale.
    #[test]
    fn a_recovered_application_replaces_its_facts_next_generation() {
        let start = Instant::now();
        let clock = Rc::new(Cell::new(start));
        let (good, bad) = (ProcessId(101), ProcessId(202));
        let mut reads = FakeReads::new(Rc::clone(&clock));
        reads.unresponsive.insert(bad);
        reads
            .elements
            .insert(good, vec![fake_element(WindowId(10))]);
        // Both windows are on-screen, so the dormancy rule never applies.
        let windows = vec![
            real_inventory_window(WindowId(10), good, true),
            real_inventory_window(WindowId(20), bad, true),
        ];
        let mut responsiveness = ApplicationResponsiveness::default();
        let mut state = SnapshotCacheState::default();

        state.schedule_refresh();
        let first = state.next_refresh().expect("first refresh is in flight");
        let first_snapshot = run_generation(&mut reads, &mut responsiveness, windows.clone());
        assert!(!first_snapshot.facts_by_window.contains_key(&WindowId(20)));
        assert!(state.publish(first, first_snapshot));

        // The application answers again, and enough time passed for the
        // cooldown to expire.
        clock.set(clock.get() + Duration::from_secs(2));
        reads.unresponsive.clear();
        reads.elements.insert(bad, vec![fake_element(WindowId(20))]);
        state.schedule_refresh();
        let second = state.next_refresh().expect("second refresh is in flight");
        let second_snapshot = run_generation(&mut reads, &mut responsiveness, windows);
        assert!(second_snapshot.facts_by_window.contains_key(&WindowId(20)));
        assert!(state.publish(second, second_snapshot));

        let published = state.current().expect("second generation is readable");
        assert!(
            published.facts_by_window.contains_key(&WindowId(20)),
            "the recovered application's facts are current again"
        );
        assert!(matches!(
            published.facts_age_by_window.get(&WindowId(20)),
            Some(WindowFactAge::Current { .. })
        ));
    }

    /// An application with no on-screen window that has never yielded a window
    /// element is not worth an Accessibility round trip: `AXWindows` could not
    /// return a layout-writable window. It goes dormant after the first timeout
    /// and is read again only once one of its windows becomes on-screen.
    #[test]
    fn an_off_screen_application_that_never_enumerates_goes_dormant() {
        let clock = Rc::new(Cell::new(Instant::now()));
        let bad = ProcessId(202);
        let mut reads = FakeReads::new(Rc::clone(&clock));
        reads.unresponsive.insert(bad);
        let off_screen = vec![real_inventory_window(WindowId(20), bad, false)];
        let mut responsiveness = ApplicationResponsiveness::default();

        // First probe: `AXHidden` times out and uses the whole slice, which is
        // the only evidence available.
        let first = run_generation(&mut reads, &mut responsiveness, off_screen.clone());
        assert_eq!(reads.hidden_reads.get(&bad), Some(&1));
        assert_eq!(
            first.enumeration_gaps.first().map(|gap| gap.reason),
            Some(EnumerationGapReason::UnresponsiveRead)
        );

        // Second generation: no Accessibility round trip at all.
        clock.set(clock.get() + Duration::from_secs(2));
        let second = run_generation(&mut reads, &mut responsiveness, off_screen);
        assert_eq!(
            reads.hidden_reads.get(&bad),
            Some(&1),
            "a dormant application is not read"
        );
        assert_eq!(
            second.enumeration_gaps.first().map(|gap| gap.reason),
            Some(EnumerationGapReason::UnresponsiveRead),
            "the reader still learns its facts are stale"
        );

        // One of its windows becomes on-screen: the read is meaningful again.
        clock.set(clock.get() + Duration::from_secs(2));
        let on_screen = vec![real_inventory_window(WindowId(20), bad, true)];
        run_generation(&mut reads, &mut responsiveness, on_screen);
        assert_eq!(
            reads.hidden_reads.get(&bad),
            Some(&2),
            "an on-screen window wakes the application for a new probe"
        );
    }

    /// The conservative half of the rule: an application with an on-screen
    /// window is never made dormant, however many reads it misses.
    #[test]
    fn an_on_screen_application_that_times_out_is_never_dormant() {
        let clock = Rc::new(Cell::new(Instant::now()));
        let bad = ProcessId(202);
        let mut reads = FakeReads::new(Rc::clone(&clock));
        reads.unresponsive.insert(bad);
        let windows = vec![real_inventory_window(WindowId(20), bad, true)];
        let mut responsiveness = ApplicationResponsiveness::default();

        run_generation(&mut reads, &mut responsiveness, windows.clone());
        clock.set(clock.get() + Duration::from_secs(2));
        run_generation(&mut reads, &mut responsiveness, windows);
        assert_eq!(
            reads.hidden_reads.get(&bad),
            Some(&2),
            "an on-screen application is retried, never skipped permanently"
        );
        assert!(!responsiveness.is_dormant(bad));
    }

    /// The other conservative half: an application that has already answered
    /// `AXWindows` with a window element stays readable even once its windows
    /// are off-screen. The earlier enumeration is proof the read can return
    /// something, so a later timeout is not evidence the application is
    /// structurally useless.
    #[test]
    fn an_application_that_enumerated_before_is_never_dormant() {
        let clock = Rc::new(Cell::new(Instant::now()));
        let pid = ProcessId(202);
        let mut reads = FakeReads::new(Rc::clone(&clock));
        reads.elements.insert(pid, vec![fake_element(WindowId(20))]);
        let mut responsiveness = ApplicationResponsiveness::default();

        let on_screen = vec![real_inventory_window(WindowId(20), pid, true)];
        run_generation(&mut reads, &mut responsiveness, on_screen);
        assert!(!responsiveness.is_dormant(pid));

        // It stops answering while off-screen; the earlier success must keep
        // it on the regular read schedule.
        reads.unresponsive.insert(pid);
        let off_screen = vec![real_inventory_window(WindowId(20), pid, false)];
        clock.set(clock.get() + Duration::from_secs(2));
        run_generation(&mut reads, &mut responsiveness, off_screen);
        assert!(
            !responsiveness.is_dormant(pid),
            "an application that enumerated once is never assumed useless"
        );
    }

    /// The slice is one total per application, not one allowance per read: a
    /// slow `AXHidden` leaves only the rest of the slice to `AXWindows` instead
    /// of handing it a fresh 100 ms. Real measurement before this: one pid
    /// spent 117–219 ms of a 250 ms generation.
    #[test]
    fn a_slow_attribute_cannot_buy_the_application_a_second_slice() {
        let clock = Rc::new(Cell::new(Instant::now()));
        let (good, slow) = (ProcessId(101), ProcessId(202));
        let mut reads = FakeReads::new(Rc::clone(&clock));
        reads.hidden_delay.insert(slow, Duration::from_millis(60));
        reads.window_delay.insert(slow, Duration::from_secs(1));
        reads
            .elements
            .insert(good, vec![fake_element(WindowId(10))]);
        let windows = vec![
            real_inventory_window(WindowId(10), good, true),
            real_inventory_window(WindowId(20), slow, true),
        ];
        let mut responsiveness = ApplicationResponsiveness::default();
        let start = clock.get();

        let snapshot = run_generation(&mut reads, &mut responsiveness, windows);

        assert_eq!(
            reads.element_timeouts.get(&slow),
            Some(&Duration::from_millis(40)),
            "AXWindows only got what AXHidden left of the one slice"
        );
        let elapsed = clock.get().saturating_duration_since(start);
        assert!(
            elapsed <= SNAPSHOT_PID_BUDGET + Duration::from_millis(5),
            "the application stayed inside its slice: {elapsed:?}"
        );
        assert!(snapshot.facts_by_window.contains_key(&WindowId(10)));
        assert!(
            snapshot
                .enumeration_gaps
                .iter()
                .any(|gap| gap.pid == slow && gap.reason == EnumerationGapReason::UnresponsiveRead)
        );
    }

    /// A generation cut by the budget resumes at the application it was cut
    /// in, so a fixed PID order cannot leave the same applications unread
    /// generation after generation.
    #[test]
    fn a_generation_cut_by_the_budget_resumes_at_the_first_unread_application() {
        let clock = Rc::new(Cell::new(Instant::now()));
        let pids = (1..=6)
            .map(|offset| ProcessId(100 + offset))
            .collect::<Vec<_>>();
        let mut reads = FakeReads::new(Rc::clone(&clock));
        let mut windows = Vec::new();
        for (index, pid) in pids.iter().enumerate() {
            let window_id = WindowId(10 + index as u32);
            reads.elements.insert(*pid, vec![fake_element(window_id)]);
            // Four applications fit in the generation, the fifth is cut.
            reads.window_delay.insert(*pid, Duration::from_millis(60));
            windows.push(real_inventory_window(window_id, *pid, true));
        }
        windows.sort_by_key(|window| window.pid);
        let mut responsiveness = ApplicationResponsiveness::default();
        let mut resume_at = None;

        let first = run_generation_resuming(
            &mut reads,
            &mut responsiveness,
            &mut resume_at,
            windows.clone(),
        );
        assert_eq!(
            resume_at,
            Some(ProcessId(105)),
            "the generation stopped in the fifth application"
        );
        assert!(!first.facts_by_window.contains_key(&WindowId(14)));
        let reads_before_second = reads.read_order.len();

        let second =
            run_generation_resuming(&mut reads, &mut responsiveness, &mut resume_at, windows);
        assert_eq!(
            reads.read_order[reads_before_second],
            ProcessId(105),
            "the next generation starts at the application that was cut"
        );
        assert!(
            second.facts_by_window.contains_key(&WindowId(14)),
            "the cut application's facts arrive next generation"
        );
        assert_ne!(resume_at, Some(ProcessId(105)), "it moved past 105");
    }

    /// The WindowServer inventory is charged to the generation budget. It
    /// cannot be interrupted, so an inventory that uses the budget leaves the
    /// generation with nothing for the applications, and the snapshot records
    /// the inventory's cost so the engine can say why.
    #[test]
    fn the_windowserver_inventory_is_charged_to_the_generation_budget() {
        let start = Instant::now();
        let clock = Rc::new(Cell::new(start));
        let mut reads = FakeReads::new(Rc::clone(&clock));
        let pid = ProcessId(101);
        reads.elements.insert(pid, vec![fake_element(WindowId(10))]);
        let windows = vec![real_inventory_window(WindowId(10), pid, true)];
        let mut responsiveness = ApplicationResponsiveness::default();
        let mut resume_at = None;

        let inventory_clock = Rc::clone(&clock);
        let enumerate = move || {
            inventory_clock.set(inventory_clock.get() + Duration::from_millis(260));
            Ok(windows.clone())
        };
        let read_clock = Rc::clone(&clock);
        let now = move || read_clock.get();
        let seq = || 0_u64;
        let snapshot = capture_with(
            enumerate,
            &mut reads,
            &now,
            &seq,
            &mut responsiveness,
            &mut resume_at,
        )
        .expect("the fake inventory succeeds");

        assert_eq!(snapshot.inventory_elapsed, Duration::from_millis(260));
        assert!(snapshot.inventory_starved_pids());
        assert!(
            snapshot.facts_by_window.is_empty(),
            "the generation had no time left for any application"
        );
        assert!(reads.hidden_reads.is_empty(), "no application was read");
        assert_eq!(
            resume_at,
            Some(pid),
            "the next generation starts at the application that was never read"
        );
    }
}
