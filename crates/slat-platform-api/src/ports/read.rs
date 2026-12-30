use super::types::{
    FrontmostApplication, LiveWindowRead, OffSpaceWindowFacts, PermissionStatus, ReadError,
    RecentWindowSnapshot, WindowControlState, WindowFact,
};
use crate::window::{
    LiveWindow, Window, WindowFilterOptions, WindowLimits, WindowLimitsAvailability,
};
use slat_core::{DisplayId, DisplayInfo, Point, ProcessId, Rect, SpaceId, WindowId, WindowLayer};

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
    /// explicit grab on Slat's own Slot Drag Handle. Only identity and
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

    /// Core AX facts for one window on a non-active Space, located through the
    /// bounded off-Space remote-token reader.
    ///
    /// `Ok(None)` means the adapter has no off-Space source or could not
    /// locate the window; `Err` is a visible read failure. The default keeps
    /// every existing fake compatible.
    fn off_space_window_facts(
        &self,
        _pid: ProcessId,
        _window_id: WindowId,
    ) -> Result<Option<OffSpaceWindowFacts>, ReadError> {
        Ok(None)
    }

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

    /// The display's current refresh rate in Hz: the frame-rate ceiling a
    /// per-frame animation moving windows on that display must respect
    /// (ADR-0046 §2).
    ///
    /// Reading the rate is a direct platform read of the display's active
    /// mode, never a retained fact: a mode change (a user picking 60 Hz, a
    /// display waking) must be visible on the next animation, not after the
    /// next reconcile. `None` means the adapter cannot answer, either because
    /// it has no such source or because the platform reported a value that
    /// cannot be a measurement (zero, negative, or implausibly large); the
    /// caller then falls back to the engine loop rate. This reads one
    /// display, so callers pass the display the animated windows sit on, not
    /// the main display.
    fn display_refresh_rate_hz(&self, _display: &DisplayId) -> Option<f64> {
        None
    }

    /// Batch WindowServer metadata lookup for an explicit set of window IDs,
    /// including windows that are off screen or on another Space.
    ///
    /// Returns only windows that WindowServer still knows about (destroyed
    /// windows are omitted). Independent of the AX snapshot generation.
    ///
    /// The default answers one [`Self::window_server_frame`] per ID, so only
    /// identity and CoreGraphics bounds are facts; adapters with a
    /// WindowServer description read override it to also report the owning
    /// process. Everything else in a default record is a placeholder, not a
    /// read: `pid` is `ProcessId(0)`, `layer` is `Normal` and `is_on_screen`
    /// is `true` regardless of the window. Callers that need those facts must
    /// not take them from a default record.
    fn window_server_windows(&self, window_ids: &[WindowId]) -> Result<Vec<Window>, ReadError> {
        let mut windows = Vec::new();
        for &window_id in window_ids {
            if let Some(frame) = self.window_server_frame(window_id) {
                windows.push(Window {
                    id: window_id,
                    pid: ProcessId(0),
                    app_name: None,
                    layer: WindowLayer::Normal,
                    is_on_screen: true,
                    snapshot: None,
                    cg_bounds: Some(frame),
                });
            }
        }
        Ok(windows)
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

    /// The application AppKit reports as frontmost right now (pid and bundle
    /// identifier). Does not require visible windows or Accessibility.
    /// `Ok(None)` means AppKit named no frontmost application; adapters that
    /// cannot answer keep the default.
    fn frontmost_application(&self) -> Result<Option<FrontmostApplication>, ReadError> {
        Ok(None)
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
