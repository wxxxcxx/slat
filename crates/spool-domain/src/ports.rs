//! Capability ports for read-only desktop facts.

use crate::{
    DisplayId, DisplayInfo, LiveWindow, Point, ProcessId, Rect, SpaceId, SpaceSwitchAnimation,
    SpaceSwitchOutcome, Window, WindowFilterOptions, WindowId, WindowLimits,
    WindowLimitsAvailability,
};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionStatus {
    pub accessibility_granted: bool,
    pub screen_capture_granted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowFact {
    pub frame: Option<Rect>,
    pub is_full_screen: bool,
}

/// The two Accessibility facts a dispatched minimize or fullscreen action
/// confirms against.
///
/// This is deliberately smaller than [`crate::LiveWindow`]: the action only
/// needs the end state, and reading it must be cheap enough for the engine
/// loop to take it once after a bounded delay rather than waiting on the
/// write's own path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowControlState {
    pub is_minimized: bool,
    pub is_full_screen: bool,
}

/// One named window's facts and size limits, read directly rather than from a
/// snapshot generation. See [`WindowReading::live_window_read_now`].
#[derive(Debug, Clone, PartialEq)]
pub struct LiveWindowRead {
    pub live: LiveWindow,
    pub limits: WindowLimits,
}

/// Which snapshot generation read one window's Accessibility facts.
///
/// A generation is the snapshot's own monotonic publish sequence
/// (`WindowSnapshot::request_id`). `Current` means this generation re-read the
/// facts; `Retained` means `AXWindows` did not enumerate the window this
/// generation, so the facts come from an older one. Accessibility only
/// enumerates windows WindowServer reports on-screen on the displayed Spaces,
/// so a window on another Space, minimized or hidden keeps its last facts —
/// and must say how old they are instead of passing them off as current.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowFactAge {
    Current { generation: u64 },
    Retained { generation: u64 },
}

impl WindowFactAge {
    /// The generation the facts were read in, current or retained.
    pub const fn generation(self) -> u64 {
        match self {
            Self::Current { generation } | Self::Retained { generation } => generation,
        }
    }

    /// Whether this generation did not re-read the facts.
    pub const fn is_retained(self) -> bool {
        matches!(self, Self::Retained { .. })
    }
}

/// Last published facts about a window, retained independently of the full
/// snapshot generation. Read-only diagnostics use this instead of a live AX
/// read, so it can answer while a newer snapshot is still pending.
///
/// The first four fields come from the current WindowServer inventory and
/// AppKit and are refreshed every generation; the last three are Accessibility
/// facts and may be retained, which `facts_age` states. `is_on_screen` is
/// never retained: it is the field that made `dump` report a window on another
/// Space as on-screen.
#[derive(Debug, Clone, PartialEq)]
pub struct RecentWindowSnapshot {
    pub pid: ProcessId,
    pub app_name: Option<String>,
    pub title: Option<String>,
    pub frame: Option<Rect>,
    pub is_on_screen: bool,
    pub is_minimized: bool,
    pub is_hidden: bool,
    pub facts_age: WindowFactAge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    AccessibilityDenied,
    ScreenCaptureDenied,
    Timeout(String),
    Unavailable(String),
    Platform(String),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AccessibilityDenied => {
                write!(formatter, "Accessibility permission is not granted")
            }
            Self::ScreenCaptureDenied => {
                write!(formatter, "Screen Recording permission is not granted")
            }
            Self::Timeout(operation) => write!(formatter, "{operation} timed out"),
            Self::Unavailable(operation) => write!(formatter, "{operation} is unavailable"),
            Self::Platform(message) => formatter.write_str(message),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum WindowWriteError {
    AccessibilityDenied,
    WindowNotFound(WindowId),
    Platform(String),
}

impl std::fmt::Display for WindowWriteError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AccessibilityDenied => {
                write!(formatter, "Accessibility permission is not granted")
            }
            Self::WindowNotFound(window_id) => {
                write!(formatter, "window #{} no longer exists", window_id.0)
            }
            Self::Platform(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for WindowWriteError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiagnosticLevel {
    Fault,
    Error,
    Notice,
    Info,
    Debug,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticCategory {
    Engine,
    Desktop,
    Capture,
    Ipc,
    Diagnostics,
    StandinSpace,
}

impl DiagnosticCategory {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Engine => "engine",
            Self::Desktop => "desktop",
            Self::Capture => "capture",
            Self::Ipc => "ipc",
            Self::Diagnostics => "diagnostics",
            Self::StandinSpace => "standin-space",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticEvent {
    pub level: DiagnosticLevel,
    pub message: String,
    pub fields: BTreeMap<String, String>,
    pub private_fields: BTreeMap<String, String>,
}

impl DiagnosticEvent {
    pub fn new(
        level: DiagnosticLevel,
        message: impl Into<String>,
        fields: BTreeMap<String, String>,
        private_fields: BTreeMap<String, String>,
    ) -> Self {
        Self {
            level,
            message: message.into(),
            fields,
            private_fields,
        }
    }
}

pub trait DiagnosticsReporting {
    fn category(&self) -> DiagnosticCategory {
        DiagnosticCategory::Diagnostics
    }
    fn is_enabled(&self, level: DiagnosticLevel) -> bool;
    fn report(&self, event: DiagnosticEvent);
}

pub trait PermissionReading {
    fn permissions(&self) -> PermissionStatus;
}

pub trait WindowReading {
    fn windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError>;

    /// WindowServer-level bounds inventory for pointer hit tests.
    ///
    /// Unlike [`Self::windows`], an implementation must not wait for a fresh
    /// Accessibility snapshot generation. The invalidations that trail every
    /// window write otherwise outlive a synchronous wait, which would drop an
    /// explicit grab on Spool's own Slot Drag Handle. Only identity and
    /// CoreGraphics bounds facts are guaranteed; adapters without a cheaper
    /// source may fall back to [`Self::windows`].
    ///
    /// The records are in the WindowServer's front-to-back stacking order.
    /// Slot Drag reads a record's position as "every earlier record covers
    /// it", so an implementation must not serve this port from a list whose
    /// order is not stacking order. Off-screen records belong to a separate
    /// read (the platform adapter's `window_bounds_inventory`), never here.
    fn window_rects(&self, display: Option<&DisplayId>) -> Result<Vec<Window>, ReadError> {
        self.windows(WindowFilterOptions::on_screen_any_window(), display)
    }

    /// The WindowServer's on-screen window order, front to back, for deciding
    /// which window owns a pointer press.
    ///
    /// Unlike [`Self::window_rects`] this must keep this process's own windows:
    /// the window a press belongs to is often one of them, so an inventory that
    /// excludes them can never answer the question. Like `window_rects` an
    /// implementation must not wait for a fresh Accessibility snapshot
    /// generation -- the writes and Space events that precede a press keep it
    /// invalidated. Only identity, owner, layer, on-screen and CoreGraphics
    /// bounds facts are guaranteed.
    ///
    /// The default reports that the adapter cannot answer instead of falling
    /// back to an inventory without its own windows: a wrong "not topmost"
    /// answer is worse than an unreadable one, which callers handle explicitly.
    fn window_hit_test_order(&self) -> Result<Vec<Window>, ReadError> {
        Err(ReadError::Unavailable(
            "the adapter cannot report the WindowServer hit-test order".into(),
        ))
    }

    /// One window's current facts. Only Accessibility facts read in the newest
    /// accepted generation appear here; a window this generation did not
    /// enumerate degrades to the missing-fact shape instead of reusing older
    /// values. Retained facts belong to [`Self::recent_window_snapshot`].
    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError>;

    /// One window's facts and size limits, read directly by identity.
    ///
    /// [`Self::live_window`] answers from the shared snapshot generation, and
    /// that generation is invalidated by the very `AXWindowCreated`
    /// notification this read serves: a whole-session `AXWindows` capture must
    /// publish before the snapshot can answer again, and one unresponsive
    /// application can hold that capture for over a second. A caller that
    /// already knows which window it needs (the appeared-window fast path)
    /// must use this read instead, or it inherits exactly the lag it exists to
    /// remove.
    ///
    /// This is a Live Fact read in the ADR-0032 sense: it names its target, it
    /// is never cached, and a failure is reported as a failure. An adapter
    /// without a generation-free source may fall back to the snapshot read;
    /// `Ok(None)` still means the window cannot be read as an open window.
    fn live_window_read_now(
        &self,
        window_id: WindowId,
    ) -> Result<Option<LiveWindowRead>, ReadError> {
        let Some(live) = self.live_window(window_id)? else {
            return Ok(None);
        };
        // Layout treats an unreadable limit as unconstrained, so the fast path
        // must compute the same target instead of refusing to run.
        let limits = self
            .size_limits(window_id)
            .unwrap_or_else(|_| WindowLimits::unconstrained());
        Ok(Some(LiveWindowRead { live, limits }))
    }

    /// Latest background-maintained per-window fact. Unlike the full snapshot
    /// this remains readable when a newer snapshot is still pending, so it may
    /// be retained.
    fn latest_window_fact(&self, _window_id: WindowId) -> Option<WindowFact> {
        None
    }

    /// Last published identifying and geometry facts for one window, possibly
    /// retained. Unlike [`Self::live_window`] this never performs a synchronous
    /// AX read and is never a source of layout/geometry decisions: a retained
    /// frame must not resize a real window. `facts_age` says which generation
    /// read the Accessibility fields.
    fn recent_window_snapshot(&self, _window_id: WindowId) -> Option<RecentWindowSnapshot> {
        None
    }

    /// Latest background-maintained focused-window fact. Returns `None` when
    /// no usable fact is known yet (never captured, or capture failed).
    fn recent_focused_window(&self) -> Option<LiveWindow> {
        None
    }

    /// Read a set of live windows. Adapters may batch per-application work;
    /// the default preserves the single-window capability for fakes.
    fn live_windows(
        &self,
        window_ids: &[WindowId],
    ) -> Vec<(WindowId, Result<Option<LiveWindow>, ReadError>)> {
        window_ids
            .iter()
            .map(|window_id| (*window_id, self.live_window(*window_id)))
            .collect()
    }

    /// Request a fresh window snapshot for the next reconcile. Implementations
    /// without asynchronous snapshotting are always ready.
    fn prepare_window_snapshot(&self) -> bool {
        true
    }

    /// Ensure an un-invalidated window snapshot is ready for an explicit
    /// synchronous command or restore path.
    fn ensure_window_snapshot(&self) {}

    /// The WindowServer's frame for one window, including windows that are
    /// off screen or on another Space.
    ///
    /// Restore judges landing against this rather than the application's
    /// Accessibility frame: the WindowServer is the compositor's truth, it
    /// covers the off-screen window a Space-scoped `AXWindows` read cannot even
    /// describe, and reading it does not need an AX snapshot generation. The
    /// default reports that the adapter cannot answer; callers fall back to
    /// [`Self::live_window`].
    fn window_server_frame(&self, _window_id: WindowId) -> Option<Rect> {
        None
    }

    /// Acknowledge that the snapshot returned by the last successful prepare
    /// was consumed by a reconcile.
    fn commit_window_snapshot(&self) {}

    /// The traffic-light controls this window exposes through Accessibility.
    ///
    /// Read only at a reconcile boundary: a pointer path must never perform
    /// this AX read. `Ok(None)` means the adapter cannot answer (for example a
    /// fake), which draws the cluster disabled until the next reconcile
    /// publishes real capabilities.
    fn control_capabilities(
        &self,
        _window_id: WindowId,
    ) -> Result<Option<crate::StandInControlCapabilities>, ReadError> {
        Ok(None)
    }

    /// One window's minimize / fullscreen facts for confirming a dispatched
    /// control action.
    ///
    /// Unlike [`Self::live_window`] this must be a direct Accessibility read:
    /// the write that started the action is what invalidates the snapshot, so
    /// waiting for a fresh generation would report the very lag the engine is
    /// trying to bound. `Ok(None)` means the window cannot be read right now
    /// (another Space, mid-transition, gone); the caller treats that as
    /// "not confirmed" rather than as a failure.
    fn control_state(&self, _window_id: WindowId) -> Result<Option<WindowControlState>, ReadError> {
        Ok(None)
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError>;

    /// One application's bundle identifier, keyed by pid.
    ///
    /// This is a per-pid application fact, not a per-window one. Adapters that
    /// keep a per-pid fact cache must answer from it (the same cache and read
    /// generation multi-display window ownership uses), never open a second
    /// `NSRunningApplication` path.
    ///
    /// `Err` means the fact could not be established this pass and a rule that
    /// needs it stays unresolved; `Ok(None)` is the application's definite
    /// answer that it has no bundle identifier (ADR-0032).
    fn application_bundle_id(&self, _pid: ProcessId) -> Result<Option<String>, ReadError> {
        Err(ReadError::Unavailable(
            "the adapter cannot report per-application bundle identifiers".into(),
        ))
    }

    /// Which source can answer size limits on this host.
    ///
    /// Used only to record one diagnostic when Accessibility cannot report
    /// `AXMinSize` / `AXMaxSize`; layout keeps reading [`Self::size_limits`]
    /// and its existing unknown-constraint fallback. The default is
    /// [`WindowLimitsAvailability::Unknown`] so fakes never claim a source
    /// they did not probe.
    fn window_limits_availability(&self) -> WindowLimitsAvailability {
        WindowLimitsAvailability::Unknown
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError>;

    /// The system's focused window read directly, without waiting for a full
    /// snapshot generation.
    ///
    /// Focus adoption runs on the `ApplicationActivated` event, where a fresh
    /// inventory capture can take over a second. An adapter that can name the
    /// window with a cheap frontmost-application read overrides this; every
    /// other adapter answers from its usual focus read.
    ///
    /// An adapter that retains a background focus fact ([`Self::recent_focused_window`])
    /// must record this read as that fact. The engine loop re-reads the
    /// retained fact on every tick while the next snapshot generation is
    /// pending; a fact left naming the previous application would undo the
    /// live answer before the snapshot can confirm it.
    fn focused_window_now(&self) -> Result<Option<LiveWindow>, ReadError> {
        self.focused_window()
    }

    fn window_ids_at(&self, point: Point) -> Result<Vec<WindowId>, ReadError>;
}

pub trait DisplayAndSpaceReading {
    fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError>;
    fn spaces(&self, display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError>;
    fn current_space(&self, display: &DisplayId) -> Result<Option<SpaceId>, ReadError>;
    fn menu_bar_height(&self, display: &DisplayId) -> Result<Option<f64>, ReadError>;
    fn active_space(&self) -> Result<Option<SpaceId>, ReadError>;
    fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError>;
}

pub trait PointerReading {
    fn pointer_location(&self) -> Result<Point, ReadError>;
}

pub trait PointerWriting {
    fn warp_pointer(&self, point: Point) -> Result<(), ReadError>;
}

pub trait SpaceSwitching {
    /// Switch `display` to `space` using the configured transition mode and
    /// stretch duration in milliseconds.
    ///
    /// `origin` is the target of this process's own still-unconfirmed
    /// in-flight transition, if one exists (ADR-0039 third revision). The
    /// gesture transport is step-relative: a follow-up gesture must count its
    /// steps from the in-flight transition's target, never from the live
    /// `current_space`, which mid-transition still reads as the
    /// pre-transition Space — counting from there stacks the steps and lands
    /// past the target. `None` means no transition is in flight and the live
    /// current Space is the base.
    fn switch_space(
        &self,
        space: SpaceId,
        display: &DisplayId,
        mode: SpaceSwitchAnimation,
        duration_ms: u32,
        origin: Option<SpaceId>,
    ) -> SpaceSwitchOutcome;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowSpaceMoveOutcome {
    /// The dispatcher returned; membership still requires readback.
    Dispatched,
    /// No dispatch occurred because the platform capability is unavailable.
    Unsupported,
    /// No dispatch occurred because worker setup or preflight failed.
    Failed,
    /// Dispatch may have started, but its completion is unknown.
    ///
    /// Callers must treat this like [`Self::Dispatched`] and use membership
    /// readback before committing engine state.
    Indeterminate,
}

pub trait WindowSpaceMoving {
    fn move_windows_to_space(
        &self,
        window_ids: &[WindowId],
        space: SpaceId,
    ) -> WindowSpaceMoveOutcome;
}

pub trait WindowWriting {
    fn place(
        &self,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError>;
    /// Place a window that ordinary AX enumeration cannot locate.
    ///
    /// [`Self::place`] finds the element through `AXWindows`, which lists only
    /// the windows of the Space each display currently shows. A window that
    /// belongs to a background Space is absent from that list even though the
    /// window still exists and accepts a frame write. Restore uses this method
    /// to move such a window back onto its display without changing its Space
    /// membership (measured on macOS 27: CG bounds change, the application's
    /// `NSWindow` follows, Space membership is unchanged, no Space switch).
    ///
    /// The default is ordinary [`Self::place`]: an adapter without a second
    /// locator answers the same way, so a caller never mistakes "not supported"
    /// for a successful write.
    fn place_off_space(
        &self,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.place(window_id, frame, clamping)
    }
    /// Place a window whose owning process the caller already knows.
    ///
    /// [`Self::place`] has to ask the WindowServer which process owns the
    /// window, and on this platform that question is answered by enumerating
    /// the whole session's window list. A caller that just read the same
    /// window from the WindowServer already has the answer; passing it removes
    /// a redundant full-session enumeration from the latency-critical path.
    ///
    /// The default ignores `pid` and defers to [`Self::place`], so an adapter
    /// without a cheaper lookup changes no behaviour.
    fn place_for_pid(
        &self,
        _pid: ProcessId,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.place(window_id, frame, clamping)
    }
    /// Explicit instant write, used by park/restore and other off-screen legs.
    /// Defaults to ordinary `place`, which suppresses application animation.
    fn place_instant(
        &self,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.place(window_id, frame, clamping)
    }

    /// On-screen real→real write that may use the application's own frame
    /// animation. The default falls back to the ordinary instant `place` for
    /// adapters that do not distinguish animation intent; a caller emitting
    /// `Animated` never asks for an off-screen/park write through this method.
    fn place_animated(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.place(window_id, frame, false)
    }
    /// [`Self::place_animated`] with the owning process already known.
    fn place_animated_for_pid(
        &self,
        _pid: ProcessId,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        self.place_animated(window_id, frame)
    }
    /// Continuous on-screen real→real write that may use the application's
    /// own frame animation.
    fn place_interactive_animated(
        &self,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        self.place_animated(window_id, frame)
    }
    /// Explicit instant variant of [`Self::place_off_space`], used by restore.
    fn place_off_space_instant(
        &self,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.place_off_space(window_id, frame, clamping)
    }

    fn place_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.place(window_id, frame, false)
    }
    fn park(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.place(window_id, frame, false)
    }
    fn park_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        self.place_interactive(window_id, frame)
    }
    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError>;
    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError>;
    /// Issue the minimize request through the settable window attribute.
    ///
    /// This is a request, not a confirmation: the write is sub-millisecond and
    /// returns without waiting for the Dock animation or even for the attribute
    /// to reflect it. The caller confirms with [`WindowReading::control_state`]
    /// on a later engine-loop generation and falls back to
    /// [`Self::press_minimize_button`] only when the fact is still missing.
    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError>;
    /// Press the title-bar minimize button, bounded by the adapter's short
    /// control messaging timeout. The engine calls this from its loop, never
    /// from the pointer path.
    fn press_minimize_button(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(
            "this writer cannot press the minimize button".into(),
        ))
    }
    /// Close the real window through its title-bar close button.
    fn close(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(
            "this writer cannot close windows".into(),
        ))
    }
    /// Issue the native full-screen request through the settable window
    /// attribute. Like [`Self::minimize`] this does not wait for the system
    /// transition; the caller confirms later and falls back to
    /// [`Self::press_fullscreen_button`].
    fn enter_fullscreen(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(
            "this writer cannot enter full screen".into(),
        ))
    }
    /// Press the title-bar full-screen button with the short control timeout.
    fn press_fullscreen_button(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(
            "this writer cannot press the fullscreen button".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::ReadError;

    #[test]
    fn read_failures_have_distinguishable_messages() {
        assert_eq!(
            ReadError::AccessibilityDenied.to_string(),
            "Accessibility permission is not granted"
        );
        assert_eq!(
            ReadError::Timeout("window read".into()).to_string(),
            "window read timed out"
        );
        assert_eq!(
            ReadError::Unavailable("window constraints".into()).to_string(),
            "window constraints is unavailable"
        );
    }
}
