use super::{
    EngineHost, EngineHostDependencies, EngineUiPorts, FOCUS_READ_RETRY_LIMIT,
    GracefulRestoreRunner, INVISIBLE_AX_FOCUS_MESSAGE, LAYOUT_GEOMETRY_ECHO_BURST,
    LayoutGeometryEcho, WINDOW_LIMITS_UNAVAILABLE_MESSAGE,
};
use crate::snapshot_worker::{ResizeCompletion, SnapshotWorkerEvent};
use crate::standin_host::{EngineStandIns, ManagedStandIns, SnapshotRuntime};
use spool_domain::SystemEvent;
use spool_domain::{
    BackdropPresenting, BackdropState, BackdropSurface, BackdropSurfaceKey, ContainerSwapOutcome,
    ContainerSwapRejection, DiagnosticEvent, DiagnosticsReporting, DisplayAndSpaceReading,
    DisplayFocusOutcome, DisplayId, DisplayInfo, EngineCommand, EngineCommandResult, EngineState,
    FloatingMoveOutcome, FocusCommand, FocusDirection, FocusOwner, GeometryOutcome,
    InteractionPresenting, KnownSpaceView, LayoutConfig, LiveWindow, ManualReconcileOutcome,
    PauseReason, Point, PointerCursor, PointerEvent, PointerOrigin, PointerReading, PointerWriting,
    ProcessId, ReadError, ReconcileGate, Rect, Rect as DomainRect, RescueOutcome, RuleAction,
    RuleApplication, RuleDecision, RuleMatch, RuleRef, RuleSet, RuleSpaceTarget, SlotDragState,
    SnapshotTarget, SpaceId, SpaceInfo, SpaceSwitchCommandOutcome, SpaceSwitchOutcome,
    SpaceSwitching, SpaceType, SplitOrientation, StageManagerObservation, StageManagerObserving,
    StandIn, StandInContent, StandInControl, StandInControlCapabilities,
    StandInControlMenuPresentation, StandInControlState, StandInControlsPresentation,
    StandInPresenter, TitlePattern, Window, WindowClass, WindowFactChange, WindowFilterOptions,
    WindowId, WindowLayer, WindowLimits, WindowObservationFailure, WindowObserving, WindowReading,
    WindowRule, WindowScreenshot, WindowSnapshot, WindowSpaceMoveOutcome, WindowSpaceMoving,
    WindowWriteError, WindowWriting, frame_is_visible, is_offscreen,
};
use spool_testkit::{
    FakePointerInput, FakeStageManager, FakeSystemEvents, RecordingDiagnostics, ScriptedDesktop,
    ScriptedScenario, ScriptedWindowWriter,
};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Clone)]
struct TestDesktop(Rc<RefCell<TestWorld>>);

struct TestWorld {
    windows: Vec<LiveWindow>,
    limits: HashMap<WindowId, WindowLimits>,
    /// What the fake adapter reports for its size-limit source. `Unknown` by
    /// default so the diagnostic stays off unless a test asks for it.
    window_limits_availability: spool_domain::WindowLimitsAvailability,
    frames: HashMap<WindowId, Rect>,
    /// Frames of the last pinned snapshot generation. While a generation is
    /// pinned, live reads answer from these frames instead of `frames`, the
    /// same way the shared AX snapshot answers every read between
    /// `ensure_window_snapshot` and `commit_window_snapshot`.
    pinned_frames: Option<HashMap<WindowId, Rect>>,
    spaces: HashMap<WindowId, Vec<SpaceId>>,
    space: SpaceId,
    reads: usize,
    live_read_ids: Vec<WindowId>,
    limits_reads: usize,
    writes: usize,
    interactive_writes: usize,
    fail_spaces_for: Option<WindowId>,
    fail_live_window_for: Option<WindowId>,
    /// Models the AX snapshot invalidation Maximize's own writes cause: every
    /// live read fails until a caller waits for a fresh generation.
    fail_live_until_snapshot_ensured: bool,
    fail_live_after_write_for: Option<WindowId>,
    fail_displays: bool,
    /// Models one display's membership read failing while a sibling display's
    /// read succeeds, which leaves the pass unfinished without dropping the
    /// Spaces that were readable.
    fail_windows_for_display: Option<DisplayId>,
    /// Number of upcoming live display reads that fail before the inventory
    /// becomes readable again. Models one Space's exit losing the read while a
    /// sibling Space still sees it. A `Cell` keeps the read path on a shared
    /// borrow, so nested reads from one call stay legal.
    fail_displays_for_reads: Cell<usize>,
    fail_active_space: bool,
    fail_windows: bool,
    /// Models a background AX snapshot that was invalidated by the window
    /// writes preceding a press: the inventory is unreadable until a caller
    /// waits for a fresh generation with `ensure_window_snapshot`.
    fail_windows_until_snapshot_ensured: bool,
    /// Models a snapshot that is still invalidated after the first bounded
    /// wait: enumeration fails until this many `ensure_window_snapshot` calls
    /// have happened.
    fail_windows_until_ensure_count: usize,
    /// Models the WindowServer-only bounds inventory, which stays readable
    /// while the AX snapshot generation is invalidated.
    cg_inventory_readable: bool,
    clamp_frames_to: Option<Rect>,
    reject_writes_for: Option<WindowId>,
    reject_activation_for: Option<WindowId>,
    vanish_activation_for: Option<WindowId>,
    vanish_all_activations: bool,
    reject_pointer_writes: bool,
    ignore_space_filter_for_display_enumeration: bool,
    activated: Vec<WindowId>,
    raised: Vec<WindowId>,
    backdrop: Vec<Option<Vec<BackdropSurface>>>,
    /// Space each backdrop presentation was tagged with, aligned with `backdrop`.
    backdrop_spaces: Vec<Option<SpaceId>>,
    pointer: Point,
    /// The WindowServer's on-screen window order the z-order guard reads,
    /// front to back. Injected per test; empty means no window is on screen.
    hit_test_order: Vec<Window>,
    /// Models a WindowServer window-list read that fails, which is the
    /// adapter-level failure the guard must not mistake for "not topmost".
    fail_hit_test_order: bool,
    displays: Vec<DisplayInfo>,
    focused_window: Option<WindowId>,
    fail_focused_window: bool,
    /// The live system focus, read without waiting for a snapshot generation.
    /// When unset the fake answers with `focused_window`, so only a test that
    /// models the snapshot lagging behind the click needs to set it.
    focused_now: Option<WindowId>,
    fail_focused_now: bool,
    latest_window_facts: HashMap<WindowId, spool_domain::WindowFact>,
    latest_focused: Option<WindowId>,
    window_move_outcome: WindowSpaceMoveOutcome,
    move_window_limit: Option<usize>,
    window_move_memberships: Option<HashMap<WindowId, Vec<SpaceId>>>,
    window_move_requests: Vec<(Vec<WindowId>, SpaceId)>,
    space_switch_requests: Vec<(SpaceId, DisplayId)>,
    /// The transition mode the daemon passed to the platform for each request.
    space_switch_modes: Vec<spool_domain::SpaceSwitchAnimation>,
    space_switch_origins: Vec<Option<SpaceId>>,
    space_switch_durations_ms: Vec<u32>,
    /// Ordered desktop actions so a test can prove a Space switch happened
    /// before the activation that followed it.
    activation_order: Vec<String>,
    switch_space_outcome: SpaceSwitchOutcome,
    snapshot_pending: bool,
    snapshot_prepares: usize,
    snapshot_ensures: usize,
    snapshot_commits: usize,
    /// WindowServer bounds readbacks, served without an AX snapshot.
    bounds_reads: usize,
    /// Models a window the WindowServer lists but Accessibility cannot
    /// describe (`facts: None` from the adapter, e.g. because `AXWindows` only
    /// enumerates the displayed Space's on-screen windows): every AX-derived
    /// field is at its default, including `is_movable == false` and no frame.
    ax_facts_missing: BTreeSet<WindowId>,
    /// Windows whose element `AXWindows` cannot enumerate even though the
    /// window exists: `place` answers `WindowNotFound` and only the bounded
    /// off-Space locator can write them.
    unlisted_windows: BTreeSet<WindowId>,
    /// Windows the off-Space locator cannot find either.
    unlocatable_windows: BTreeSet<WindowId>,
    /// Every off-Space write the restore path issued, in order.
    off_space_writes: Vec<WindowId>,
    /// WindowServer bounds override, for a frame that disagrees with the AX
    /// frame. Unset windows answer from `frames`, which every write updates.
    window_server_frames: HashMap<WindowId, Rect>,
    /// A write that returns success without changing the frame, the way an
    /// application accepts AXSize/AXPosition while a native full-screen
    /// transition owns its geometry.
    ignore_writes: bool,
    /// Injected Accessibility control capabilities per real window.
    control_capabilities: HashMap<WindowId, StandInControlCapabilities>,
    control_capability_reads: usize,
    /// Every `minimize` write the engine issued, including retries.
    minimize_attempts: Vec<WindowId>,
    /// Every `enter_fullscreen` write the engine issued.
    fullscreen_attempts: Vec<WindowId>,
    /// Makes the title-bar button fallback fail (its bounded messaging timeout
    /// expired) without failing the attribute write.
    reject_presses_for: Option<WindowId>,
    closed: Vec<WindowId>,
    events: Rc<RefCell<Vec<String>>>,
}

impl Default for TestWorld {
    fn default() -> Self {
        Self {
            windows: Vec::new(),
            limits: HashMap::new(),
            window_limits_availability: spool_domain::WindowLimitsAvailability::Unknown,
            frames: HashMap::new(),
            spaces: HashMap::new(),
            space: SpaceId(0),
            reads: 0,
            live_read_ids: Vec::new(),
            limits_reads: 0,
            writes: 0,
            interactive_writes: 0,
            fail_spaces_for: None,
            fail_live_window_for: None,
            fail_live_until_snapshot_ensured: false,
            fail_live_after_write_for: None,
            fail_displays: false,
            fail_displays_for_reads: Cell::new(0),
            fail_windows_for_display: None,
            fail_active_space: false,
            fail_windows: false,
            fail_windows_until_snapshot_ensured: false,
            fail_windows_until_ensure_count: 0,
            cg_inventory_readable: false,
            clamp_frames_to: None,
            reject_writes_for: None,
            reject_activation_for: None,
            vanish_activation_for: None,
            vanish_all_activations: false,
            reject_pointer_writes: false,
            ignore_space_filter_for_display_enumeration: false,
            activated: Vec::new(),
            raised: Vec::new(),
            backdrop: Vec::new(),
            backdrop_spaces: Vec::new(),
            pointer: Point::new(0.0, 0.0),
            hit_test_order: Vec::new(),
            fail_hit_test_order: false,
            displays: Vec::new(),
            focused_window: None,
            fail_focused_window: false,
            focused_now: None,
            fail_focused_now: false,
            latest_window_facts: HashMap::new(),
            latest_focused: None,
            window_move_outcome: WindowSpaceMoveOutcome::Dispatched,
            move_window_limit: None,
            window_move_memberships: None,
            window_move_requests: Vec::new(),
            space_switch_requests: Vec::new(),
            space_switch_modes: Vec::new(),
            space_switch_origins: Vec::new(),
            space_switch_durations_ms: Vec::new(),
            activation_order: Vec::new(),
            switch_space_outcome: SpaceSwitchOutcome::Switched,
            snapshot_pending: false,
            snapshot_prepares: 0,
            snapshot_ensures: 0,
            snapshot_commits: 0,
            pinned_frames: None,
            bounds_reads: 0,
            ax_facts_missing: BTreeSet::new(),
            unlisted_windows: BTreeSet::new(),
            unlocatable_windows: BTreeSet::new(),
            off_space_writes: Vec::new(),
            window_server_frames: HashMap::new(),
            ignore_writes: false,
            control_capabilities: HashMap::new(),
            control_capability_reads: 0,
            minimize_attempts: Vec::new(),
            fullscreen_attempts: Vec::new(),
            reject_presses_for: None,
            closed: Vec::new(),
            events: Rc::new(RefCell::new(Vec::new())),
        }
    }
}

impl TestDesktop {
    fn enumerate_windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
        allow_when_ax_failed: bool,
    ) -> Result<Vec<Window>, ReadError> {
        let world = self.0.borrow();
        if !allow_when_ax_failed
            && (world.fail_windows
                || world.fail_windows_until_snapshot_ensured
                || world
                    .fail_windows_for_display
                    .as_ref()
                    .is_some_and(|failed| display == Some(failed))
                || (world.fail_windows_until_ensure_count > 0
                    && world.snapshot_ensures < world.fail_windows_until_ensure_count))
        {
            return Err(ReadError::Unavailable(
                "synthetic window enumeration".into(),
            ));
        }
        let current_space = display
            .and_then(|display_id| {
                world
                    .displays
                    .iter()
                    .find(|candidate| &candidate.id == display_id)
                    .and_then(|display| display.current_space)
            })
            .unwrap_or(world.space);
        Ok(world
            .windows
            .iter()
            .filter(|live| {
                filter.allows_metadata(&live.window, ProcessId(999))
                    && (display.is_none()
                        || world.ignore_space_filter_for_display_enumeration
                        || world
                            .spaces
                            .get(&live.id())
                            .is_some_and(|spaces| spaces.contains(&current_space)))
            })
            .map(|live| live.window.clone())
            .collect())
    }
}

impl WindowReading for TestDesktop {
    fn windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        self.0.borrow_mut().reads += 1;
        self.enumerate_windows(filter, display, false)
    }

    /// Models the WindowServer-only bounds inventory: it stays readable while
    /// the AX snapshot generation is invalidated. Bounds reflect the last write
    /// so an exit can verify what it placed the same way CoreGraphics would.
    fn window_rects(&self, display: Option<&DisplayId>) -> Result<Vec<Window>, ReadError> {
        self.0.borrow_mut().bounds_reads += 1;
        let readable = self.0.borrow().cg_inventory_readable;
        let frames = self.0.borrow().frames.clone();
        let mut windows = self.enumerate_windows(
            WindowFilterOptions::on_screen_any_window(),
            display,
            readable,
        )?;
        for window in &mut windows {
            if let Some(frame) = frames.get(&window.id).copied() {
                window.cg_bounds = Some(frame);
            }
        }
        Ok(windows)
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        let mut world = self.0.borrow_mut();
        world.live_read_ids.push(window_id);
        if world.fail_live_window_for == Some(window_id) || world.fail_live_until_snapshot_ensured {
            return Err(ReadError::Unavailable(
                "synthetic live-window refusal".into(),
            ));
        }
        let frames = world.pinned_frames.as_ref().unwrap_or(&world.frames);
        Ok(world
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .cloned()
            .map(|mut live| {
                live.frame = frames.get(&window_id).copied();
                if world.ax_facts_missing.contains(&window_id) {
                    // The adapter read no AX element for this window. Every
                    // AX-derived field is a missing fact, not an application
                    // answer: no frame, and `is_movable == false` only because
                    // `facts.is_some_and(..)` saw `None`.
                    live.frame = None;
                    live.title = None;
                    live.subrole = None;
                    live.identifier = None;
                    live.has_titlebar = false;
                    live.is_movable = false;
                    live.is_resizable = false;
                    live.is_minimized = false;
                    live.is_full_screen = false;
                }
                live
            }))
    }

    /// The WindowServer's frame: every write updates `frames`, and a test can
    /// inject a frame that disagrees with what Accessibility reports.
    fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
        let world = self.0.borrow();
        world
            .window_server_frames
            .get(&window_id)
            .copied()
            .or_else(|| world.frames.get(&window_id).copied())
    }

    /// The appeared-window fast path's read, modelled on the production
    /// adapter: it names one window, ignores the pinned snapshot generation,
    /// and judges geometry by the WindowServer's bounds when they exist.
    fn live_window_read_now(
        &self,
        window_id: WindowId,
    ) -> Result<Option<spool_domain::LiveWindowRead>, ReadError> {
        let mut world = self.0.borrow_mut();
        world.live_read_ids.push(window_id);
        // Deliberately ignores `fail_live_until_snapshot_ensured`: that flag
        // models a generation-gated read, and this path's whole point is that
        // it does not go through the generation.
        if world.fail_live_window_for == Some(window_id) {
            return Err(ReadError::Unavailable(
                "synthetic live-window refusal".into(),
            ));
        }
        let Some(mut live) = world
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .cloned()
        else {
            return Ok(None);
        };
        // The snapshot generation this path exists to bypass is the `frames`
        // map *as pinned*, never the live one: pinning `pinned_frames` while a
        // generation is outstanding is what makes the ordinary read stale.
        let frame = world
            .window_server_frames
            .get(&window_id)
            .copied()
            .or_else(|| world.frames.get(&window_id).copied());
        live.frame = frame;
        let limits = world
            .limits
            .get(&window_id)
            .copied()
            .unwrap_or_else(WindowLimits::unconstrained);
        Ok(Some(spool_domain::LiveWindowRead { live, limits }))
    }

    fn prepare_window_snapshot(&self) -> bool {
        let mut world = self.0.borrow_mut();
        world.snapshot_prepares += 1;
        !world.snapshot_pending
    }

    fn ensure_window_snapshot(&self) {
        let mut world = self.0.borrow_mut();
        world.snapshot_ensures += 1;
        // A waited-for generation publishes, so the next read is readable.
        world.fail_windows_until_snapshot_ensured = false;
        world.fail_live_until_snapshot_ensured = false;
        // The adapter pins the generation it waited for: every read until
        // `commit_window_snapshot` answers from the frames captured here.
        if world.pinned_frames.is_none() {
            world.pinned_frames = Some(world.frames.clone());
        }
    }

    fn commit_window_snapshot(&self) {
        let mut world = self.0.borrow_mut();
        world.snapshot_commits += 1;
        world.pinned_frames = None;
    }

    fn control_capabilities(
        &self,
        window_id: WindowId,
    ) -> Result<Option<StandInControlCapabilities>, ReadError> {
        let mut world = self.0.borrow_mut();
        world.control_capability_reads += 1;
        Ok(world.control_capabilities.get(&window_id).copied())
    }

    fn control_state(
        &self,
        window_id: WindowId,
    ) -> Result<Option<spool_domain::WindowControlState>, ReadError> {
        let world = self.0.borrow();
        Ok(world
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .map(|live| spool_domain::WindowControlState {
                is_minimized: live.is_minimized,
                is_full_screen: live.is_full_screen,
            }))
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        let mut world = self.0.borrow_mut();
        world.limits_reads += 1;
        Ok(world
            .limits
            .get(&window_id)
            .copied()
            .unwrap_or(WindowLimits::unconstrained()))
    }

    fn window_limits_availability(&self) -> spool_domain::WindowLimitsAvailability {
        self.0.borrow().window_limits_availability
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        let world = self.0.borrow();
        if world.fail_focused_window {
            return Err(ReadError::Unavailable(
                "synthetic focused-window refusal".into(),
            ));
        }
        let Some(window_id) = world.focused_window else {
            return Ok(None);
        };
        let mut live = world
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .cloned();
        if let Some(live) = live.as_mut() {
            live.frame = world.frames.get(&window_id).copied();
        }
        Ok(live)
    }

    /// The live read is a different source from the snapshot: a test sets
    /// `focused_now` to model macOS already naming the clicked window while
    /// the last snapshot generation still names the previous owner.
    fn focused_window_now(&self) -> Result<Option<LiveWindow>, ReadError> {
        let mut world = self.0.borrow_mut();
        if world.fail_focused_now {
            return Err(ReadError::Unavailable(
                "synthetic live focused-window refusal".into(),
            ));
        }
        // Only an explicitly modeled live source answers on its own; without
        // one the fake falls back to the snapshot fact, exactly like the
        // default port method.
        let live_source = world.focused_now;
        let Some(window_id) = live_source.or(world.focused_window) else {
            return Ok(None);
        };
        // Mirror the adapter contract: an authoritative live read replaces the
        // retained background fact, so the pending-snapshot fast path cannot
        // undo it.
        if live_source.is_some() {
            world.latest_focused = Some(window_id);
        }
        let mut live = world
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .cloned();
        if let Some(live) = live.as_mut() {
            live.frame = world.frames.get(&window_id).copied();
        }
        Ok(live)
    }

    fn latest_window_fact(&self, window_id: WindowId) -> Option<spool_domain::WindowFact> {
        self.0.borrow().latest_window_facts.get(&window_id).copied()
    }

    fn recent_window_snapshot(
        &self,
        window_id: WindowId,
    ) -> Option<spool_domain::RecentWindowSnapshot> {
        let world = self.0.borrow();
        let live = world.windows.iter().find(|live| live.id() == window_id)?;
        Some(spool_domain::RecentWindowSnapshot {
            pid: live.window.pid,
            app_name: live.window.app_name.clone(),
            title: live.title.clone(),
            frame: world.frames.get(&window_id).copied().or(live.frame),
            is_on_screen: live.window.is_on_screen,
            is_minimized: live.is_minimized,
            is_hidden: live.is_hidden,
            // The fake serves one synchronous world, so every fact it answers
            // with is as current as the read that produced it.
            facts_age: spool_domain::WindowFactAge::Current { generation: 0 },
        })
    }

    fn recent_focused_window(&self) -> Option<LiveWindow> {
        let world = self.0.borrow();
        let window_id = world.latest_focused?;
        world
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .cloned()
    }

    fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
        Ok(self
            .0
            .borrow()
            .hit_test_order
            .iter()
            .map(|window| window.id)
            .collect())
    }

    fn window_hit_test_order(&self) -> Result<Vec<Window>, ReadError> {
        let world = self.0.borrow();
        if world.fail_hit_test_order {
            return Err(ReadError::Unavailable(
                "synthetic window hit-test order".into(),
            ));
        }
        Ok(world.hit_test_order.clone())
    }
}

impl PointerReading for TestDesktop {
    fn pointer_location(&self) -> Result<Point, ReadError> {
        Ok(self.0.borrow().pointer)
    }
}

impl PointerWriting for TestDesktop {
    fn warp_pointer(&self, point: Point) -> Result<(), ReadError> {
        let mut world = self.0.borrow_mut();
        if world.reject_pointer_writes {
            return Err(ReadError::Unavailable("synthetic pointer refusal".into()));
        }
        world.pointer = point;
        Ok(())
    }
}

impl SpaceSwitching for TestDesktop {
    fn switch_space(
        &self,
        space: SpaceId,
        display: &DisplayId,
        mode: spool_domain::SpaceSwitchAnimation,
        duration_ms: u32,
        origin: Option<SpaceId>,
    ) -> SpaceSwitchOutcome {
        let mut world = self.0.borrow_mut();
        world.space_switch_requests.push((space, display.clone()));
        world.space_switch_origins.push(origin);
        world.space_switch_modes.push(mode);
        world.space_switch_durations_ms.push(duration_ms);
        world
            .activation_order
            .push(format!("switch_space:{}", space.0));
        let outcome = world.switch_space_outcome;
        if matches!(
            outcome,
            SpaceSwitchOutcome::Switched | SpaceSwitchOutcome::Noop
        ) {
            if let Some(target) = world
                .displays
                .iter_mut()
                .find(|candidate| &candidate.id == display)
            {
                target.current_space = Some(space);
            }
            world.space = space;
        }
        outcome
    }
}

impl WindowSpaceMoving for TestDesktop {
    fn move_windows_to_space(
        &self,
        window_ids: &[WindowId],
        space: SpaceId,
    ) -> WindowSpaceMoveOutcome {
        let mut world = self.0.borrow_mut();
        world
            .window_move_requests
            .push((window_ids.to_vec(), space));
        let outcome = world.window_move_outcome;
        if !matches!(
            outcome,
            WindowSpaceMoveOutcome::Dispatched | WindowSpaceMoveOutcome::Indeterminate
        ) {
            return outcome;
        }
        let limit = world.move_window_limit.unwrap_or(window_ids.len());
        if let Some(memberships) = world.window_move_memberships.clone() {
            for window_id in window_ids {
                if let Some(spaces) = memberships.get(window_id) {
                    world.spaces.insert(*window_id, spaces.clone());
                }
            }
        } else {
            for window_id in window_ids.iter().take(limit) {
                world.spaces.insert(*window_id, vec![space]);
            }
        }
        outcome
    }
}

impl DisplayAndSpaceReading for TestDesktop {
    fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
        let world = self.0.borrow();
        if world.fail_displays {
            return Err(ReadError::Unavailable("synthetic display read".into()));
        }
        let remaining_failures = world.fail_displays_for_reads.get();
        if remaining_failures > 0 {
            world.fail_displays_for_reads.set(remaining_failures - 1);
            return Err(ReadError::Unavailable(
                "synthetic transient display read".into(),
            ));
        }
        if !world.displays.is_empty() {
            return Ok(world.displays.clone());
        }
        Ok(vec![DisplayInfo {
            id: DisplayId("test".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: world.space,
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(world.space),
            name: "Test".into(),
            is_active: true,
        }])
    }

    fn spaces(&self, _display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        Ok(Some(vec![self.0.borrow().space]))
    }

    fn current_space(&self, _display: &DisplayId) -> Result<Option<SpaceId>, ReadError> {
        Ok(Some(self.0.borrow().space))
    }

    fn menu_bar_height(&self, _display: &DisplayId) -> Result<Option<f64>, ReadError> {
        Ok(Some(25.0))
    }

    fn active_space(&self) -> Result<Option<SpaceId>, ReadError> {
        let world = self.0.borrow();
        if world.fail_active_space {
            return Err(ReadError::Unavailable("synthetic active Space read".into()));
        }
        Ok(Some(world.space))
    }

    fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        let world = self.0.borrow();
        if world.fail_spaces_for == Some(window_id) {
            return Err(ReadError::Unavailable("synthetic Space read".into()));
        }
        Ok(world.spaces.get(&window_id).cloned())
    }
}

#[derive(Clone)]
struct TestWriter(Rc<RefCell<TestWorld>>);

impl WindowWriting for TestWriter {
    fn place(
        &self,
        window_id: WindowId,
        frame: Rect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.writes += 1;
        world
            .events
            .borrow_mut()
            .push(format!("write:{}", window_id.0));
        // `AXWindows` is scoped to the Space a display currently shows, so a
        // window on a background Space is absent from the ordinary locator.
        if world.unlisted_windows.contains(&window_id) {
            return Err(WindowWriteError::WindowNotFound(window_id));
        }
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform("synthetic refusal".into()));
        }
        if !world.ignore_writes {
            let stored_frame = world.clamp_frames_to.unwrap_or(frame);
            world.frames.insert(window_id, stored_frame);
        }
        if world.fail_live_after_write_for == Some(window_id) {
            world.fail_live_window_for = Some(window_id);
        }
        Ok(())
    }

    /// The bounded off-Space locator. It is the only path that can write a
    /// window `AXWindows` does not enumerate; a window it cannot find either
    /// answers a platform failure, never `WindowNotFound` (the window may
    /// still exist).
    fn place_off_space(
        &self,
        window_id: WindowId,
        frame: Rect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.writes += 1;
        world.off_space_writes.push(window_id);
        world
            .events
            .borrow_mut()
            .push(format!("off-space-write:{}", window_id.0));
        if world.unlocatable_windows.contains(&window_id) {
            return Err(WindowWriteError::Platform(format!(
                "window #{0} could not be located through AXWindows or the off-Space AX token",
                window_id.0
            )));
        }
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform("synthetic refusal".into()));
        }
        if !world.ignore_writes {
            let stored_frame = world.clamp_frames_to.unwrap_or(frame);
            world.frames.insert(window_id, stored_frame);
        }
        if world.fail_live_after_write_for == Some(window_id) {
            world.fail_live_window_for = Some(window_id);
        }
        Ok(())
    }

    fn place_animated(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.writes += 1;
        world
            .events
            .borrow_mut()
            .push(format!("animated-write:{}", window_id.0));
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform("synthetic refusal".into()));
        }
        if !world.ignore_writes {
            let stored_frame = world.clamp_frames_to.unwrap_or(frame);
            world.frames.insert(window_id, stored_frame);
        }
        if world.fail_live_after_write_for == Some(window_id) {
            world.fail_live_window_for = Some(window_id);
        }
        Ok(())
    }

    fn place_animated_for_pid(
        &self,
        _pid: spool_domain::ProcessId,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        self.place_animated(window_id, frame)
    }

    fn place_interactive_animated(
        &self,
        window_id: WindowId,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.interactive_writes += 1;
        world
            .events
            .borrow_mut()
            .push(format!("animated-write:{}", window_id.0));
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform("synthetic refusal".into()));
        }
        if !world.ignore_writes {
            let stored_frame = world.clamp_frames_to.unwrap_or(frame);
            world.frames.insert(window_id, stored_frame);
        }
        Ok(())
    }

    fn place_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.interactive_writes += 1;
        world
            .events
            .borrow_mut()
            .push(format!("write:{}", window_id.0));
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform("synthetic refusal".into()));
        }
        let stored_frame = world.clamp_frames_to.unwrap_or(frame);
        world.frames.insert(window_id, stored_frame);
        Ok(())
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.0.borrow_mut().raised.push(window_id);
        Ok(())
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        if world.vanish_all_activations || world.vanish_activation_for == Some(window_id) {
            return Err(WindowWriteError::WindowNotFound(window_id));
        }
        if world.reject_activation_for == Some(window_id) {
            return Err(WindowWriteError::Platform(
                "synthetic activation refusal".into(),
            ));
        }
        world.activated.push(window_id);
        world
            .activation_order
            .push(format!("activate:{}", window_id.0));
        world
            .events
            .borrow_mut()
            .push(format!("activate:{}", window_id.0));
        Ok(())
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.minimize_attempts.push(window_id);
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform(
                "synthetic minimize refusal".into(),
            ));
        }
        world
            .events
            .borrow_mut()
            .push(format!("minimize:{}", window_id.0));
        Ok(())
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.closed.push(window_id);
        world
            .events
            .borrow_mut()
            .push(format!("close:{}", window_id.0));
        Ok(())
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let mut world = self.0.borrow_mut();
        world.fullscreen_attempts.push(window_id);
        world
            .events
            .borrow_mut()
            .push(format!("fullscreen:{}", window_id.0));
        if world.reject_writes_for == Some(window_id) {
            return Err(WindowWriteError::Platform(
                "synthetic fullscreen refusal".into(),
            ));
        }
        Ok(())
    }

    fn press_minimize_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let world = self.0.borrow();
        world
            .events
            .borrow_mut()
            .push(format!("press-minimize:{}", window_id.0));
        if world.reject_presses_for == Some(window_id) {
            return Err(WindowWriteError::Platform(
                "synthetic minimize button timed out".into(),
            ));
        }
        Ok(())
    }

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let world = self.0.borrow();
        world
            .events
            .borrow_mut()
            .push(format!("press-fullscreen:{}", window_id.0));
        if world.reject_presses_for == Some(window_id) {
            return Err(WindowWriteError::Platform(
                "synthetic fullscreen button timed out".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone)]
struct TestBackdrop(Rc<RefCell<TestWorld>>);

impl BackdropPresenting for TestBackdrop {
    fn present(&mut self, space: Option<SpaceId>, surfaces: &[BackdropSurface]) {
        let mut world = self.0.borrow_mut();
        world
            .backdrop
            .push((!surfaces.is_empty()).then(|| surfaces.to_vec()));
        world.backdrop_spaces.push(space);
    }

    fn retain_spaces(&mut self, _spaces: &BTreeSet<SpaceId>) {}
}

struct NullBackdrop;

impl BackdropPresenting for NullBackdrop {
    fn present(&mut self, _space: Option<SpaceId>, _surfaces: &[BackdropSurface]) {}

    fn retain_spaces(&mut self, _spaces: &BTreeSet<SpaceId>) {}
}

#[derive(Default)]
struct TestInteraction;

impl InteractionPresenting for TestInteraction {
    fn update_split_handles(&mut self, _placements: &[spool_domain::SplitHandlePlacement]) {}
    fn set_cursor(&mut self, _cursor: PointerCursor) {}
}

#[derive(Clone, Default)]
struct RecordingInteraction {
    calls: Rc<RefCell<Vec<(SpaceId, usize)>>>,
    events: Rc<RefCell<Vec<String>>>,
    retained: Rc<RefCell<Vec<BTreeSet<SpaceId>>>>,
    placements: RecordedPlacements,
    /// Simulated layer identity per Space and per split boundary. The
    /// production presenter keys its layers the same way, so an unchanged key
    /// after an update is the seam-level proof that the layer was reused
    /// instead of destroyed and recreated.
    slot_handle_windows: Rc<RefCell<BTreeMap<SpaceId, u64>>>,
    split_handle_windows: SplitHandleWindows,
    next_handle_window: Rc<RefCell<u64>>,
}

type SplitHandleWindowKey = (SpaceId, spool_domain::NodeId, usize);
type SplitHandleWindows = Rc<RefCell<BTreeMap<SplitHandleWindowKey, u64>>>;

type RecordedPlacements = Rc<RefCell<Vec<(SpaceId, Vec<spool_domain::SplitHandlePlacement>)>>>;

impl RecordingInteraction {
    fn next_handle_window(&self) -> u64 {
        let mut next = self.next_handle_window.borrow_mut();
        *next += 1;
        *next
    }

    fn slot_handle_window(&self, space: SpaceId) -> Option<u64> {
        self.slot_handle_windows.borrow().get(&space).copied()
    }

    fn has_split_handles_for(&self, space: SpaceId) -> bool {
        self.split_handle_windows
            .borrow()
            .keys()
            .any(|key| key.0 == space)
    }
}

impl InteractionPresenting for RecordingInteraction {
    fn update_slot_drag_handle(
        &mut self,
        placement: Option<spool_domain::SlotDragHandlePlacement>,
    ) {
        match placement {
            Some(placement) => {
                let space = placement.space_id;
                self.update_slot_drag_handle_for_space(space, Some(placement));
            }
            None => self
                .events
                .borrow_mut()
                .push("slot-handle-hide:legacy".into()),
        }
    }

    fn update_slot_drag_handle_for_space(
        &mut self,
        space: SpaceId,
        placement: Option<spool_domain::SlotDragHandlePlacement>,
    ) {
        match placement {
            Some(placement) => {
                let window = {
                    let mut windows = self.slot_handle_windows.borrow_mut();
                    if let Some(window) = windows.get(&space) {
                        *window
                    } else {
                        let window = self.next_handle_window();
                        windows.insert(space, window);
                        window
                    }
                };
                self.events.borrow_mut().push(format!(
                    "slot-handle:{}:{}:{}:{}",
                    space.0, window, placement.source_window.0, placement.source_slot
                ));
            }
            None => self
                .events
                .borrow_mut()
                .push(format!("slot-handle-hide:{}", space.0)),
        }
    }

    fn update_split_handles(&mut self, placements: &[spool_domain::SplitHandlePlacement]) {
        self.calls.borrow_mut().push((SpaceId(0), placements.len()));
    }
    fn update_split_handles_for_space(
        &mut self,
        space: SpaceId,
        placements: &[spool_domain::SplitHandlePlacement],
    ) {
        let active: BTreeSet<_> = placements
            .iter()
            .map(|placement| (space, placement.split_id, placement.left_child_index))
            .collect();
        let removed: Vec<_> = self
            .split_handle_windows
            .borrow()
            .keys()
            .filter(|key| key.0 == space && !active.contains(*key))
            .copied()
            .collect();
        for key in removed {
            self.split_handle_windows.borrow_mut().remove(&key);
            self.events.borrow_mut().push(format!(
                "split-handle-destroy:{}:{}:{}",
                space.0, key.1.0, key.2
            ));
        }
        for placement in placements {
            let key = (space, placement.split_id, placement.left_child_index);
            if !self.split_handle_windows.borrow().contains_key(&key) {
                let window = self.next_handle_window();
                self.split_handle_windows.borrow_mut().insert(key, window);
            }
        }
        self.calls.borrow_mut().push((space, placements.len()));
        self.placements
            .borrow_mut()
            .push((space, placements.to_vec()));
    }
    fn clear_interaction_presentation(&mut self) {
        self.events.borrow_mut().push("clear-presentation".into());
    }

    fn retain_split_handle_spaces(&mut self, spaces: &BTreeSet<SpaceId>) {
        self.retained.borrow_mut().push(spaces.clone());
        self.events
            .borrow_mut()
            .push(format!("retain:{}", spaces.len()));
        let removed_slots: Vec<_> = self
            .slot_handle_windows
            .borrow()
            .keys()
            .filter(|space| !spaces.contains(space))
            .copied()
            .collect();
        for space in removed_slots {
            self.slot_handle_windows.borrow_mut().remove(&space);
            self.events
                .borrow_mut()
                .push(format!("slot-handle-destroy:{}", space.0));
        }
        let removed_splits: Vec<_> = self
            .split_handle_windows
            .borrow()
            .keys()
            .filter(|key| !spaces.contains(&key.0))
            .copied()
            .collect();
        for key in removed_splits {
            self.split_handle_windows.borrow_mut().remove(&key);
            self.events.borrow_mut().push(format!(
                "split-handle-destroy:{}:{}:{}",
                key.0.0, key.1.0, key.2
            ));
        }
    }
    fn set_cursor(&mut self, cursor: PointerCursor) {
        self.events.borrow_mut().push(format!("cursor:{cursor:?}"));
    }
}

#[derive(Clone, Default)]
struct TestObserver {
    calls: Rc<RefCell<Vec<Vec<ProcessId>>>>,
    starts: Rc<RefCell<usize>>,
    stops: Rc<RefCell<usize>>,
    reregisters: Rc<RefCell<usize>>,
    event_calls: Rc<RefCell<Vec<ProcessId>>>,
    event_failures: Rc<RefCell<BTreeMap<ProcessId, String>>>,
}

impl WindowObserving for TestObserver {
    fn set_on_change(&mut self, _on_change: Option<Box<dyn FnMut(WindowFactChange)>>) {}

    fn start(&mut self) -> Vec<WindowObservationFailure> {
        *self.starts.borrow_mut() += 1;
        Vec::new()
    }

    fn stop(&mut self) {
        *self.stops.borrow_mut() += 1;
    }

    fn observe_applications(&mut self, pids: &[ProcessId]) -> Vec<WindowObservationFailure> {
        self.calls.borrow_mut().push(pids.to_vec());
        Vec::new()
    }

    fn observe_application_event(&mut self, pid: ProcessId) -> Vec<WindowObservationFailure> {
        self.event_calls.borrow_mut().push(pid);
        self.event_failures
            .borrow()
            .get(&pid)
            .map(|reason| vec![WindowObservationFailure::new(pid, reason.clone())])
            .unwrap_or_default()
    }

    fn remove_application(&mut self, _pid: ProcessId) {}

    fn observed_application_count(&self) -> usize {
        0
    }

    fn reregister_windows(&mut self) {
        *self.reregisters.borrow_mut() += 1;
    }
}

#[derive(Clone)]
struct TestDiagnostics(
    Rc<RefCell<Vec<DiagnosticEvent>>>,
    spool_domain::DiagnosticCategory,
);

impl Default for TestDiagnostics {
    fn default() -> Self {
        Self(Rc::default(), spool_domain::DiagnosticCategory::Diagnostics)
    }
}

impl TestDiagnostics {
    fn with_category(category: spool_domain::DiagnosticCategory) -> Self {
        Self(Rc::default(), category)
    }
}

impl DiagnosticsReporting for TestDiagnostics {
    fn category(&self) -> spool_domain::DiagnosticCategory {
        self.1
    }

    fn is_enabled(&self, level: spool_domain::DiagnosticLevel) -> bool {
        level != spool_domain::DiagnosticLevel::Debug
    }

    fn report(&self, event: DiagnosticEvent) {
        self.0.borrow_mut().push(event);
    }
}

#[derive(Default)]
struct TestStandIns {
    stand_in: Option<(WindowId, Rect)>,
}

impl StandInPresenter for TestStandIns {
    fn present(&mut self, _stand_in: StandIn, _rect: DomainRect, _content: StandInContent) {}
    fn dismiss(&mut self, _stand_in: StandIn) {}
    fn register_snapshot(&mut self, _stand_in: StandIn, _target: SnapshotTarget) {}
    fn unregister_snapshot(&mut self, _stand_in: StandIn) {}
}

impl EngineStandIns for TestStandIns {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn drain_events(&mut self) {}
    fn dismiss_all(&mut self) {}
    fn retain_presented(&mut self, _keep: &BTreeSet<WindowId>) {}
    fn stand_in_at(&self, point: Point) -> Option<WindowId> {
        self.stand_in
            .filter(|(_, rect)| rect.contains(point))
            .map(|(window_id, _)| window_id)
    }
}

#[derive(Clone, Default)]
struct RecordingEngineStandIns {
    events: Rc<RefCell<Vec<String>>>,
    /// Engine window id → the platform window number Spool owns for its stand-in.
    presented: Rc<RefCell<BTreeMap<WindowId, WindowId>>>,
    presentations: Rc<RefCell<Vec<(WindowId, DomainRect, StandInContent)>>>,
    content: Rc<RefCell<BTreeMap<WindowId, StandInContent>>>,
    targets: Rc<RefCell<BTreeMap<WindowId, SnapshotTarget>>>,
    registered: Rc<RefCell<Vec<(WindowId, SnapshotTarget)>>>,
    frame_reads: Rc<RefCell<Vec<WindowId>>>,
    /// Injected Spool-owned platform window frames. A window absent here has
    /// no frame fact, so rect convergence skips it rather than guessing.
    frames: Rc<RefCell<BTreeMap<WindowId, DomainRect>>>,
    dismiss_all_calls: Rc<RefCell<usize>>,
    visible_windows: Rc<RefCell<Vec<BTreeSet<WindowId>>>>,
    rects: Rc<RefCell<BTreeMap<WindowId, DomainRect>>>,
    control_visibility: Rc<RefCell<Vec<(WindowId, bool)>>>,
    control_presentations: Rc<RefCell<Vec<(WindowId, StandInControlsPresentation)>>>,
    control_menus: Rc<RefCell<Vec<RecordedControlMenu>>>,
    control_grace: Rc<RefCell<BTreeSet<WindowId>>>,
    /// Every `set_resize_parking_suppressed` call, in order: the drag gesture
    /// arms the suppression at MouseDown and clears it at MouseUp or cancel.
    resize_parking_suppressed: Rc<RefCell<Vec<BTreeSet<WindowId>>>>,
}

type RecordedControlMenu = (WindowId, Option<StandInControlMenuPresentation>);

/// Stand-in platform window numbers are derived from the engine window so a
/// test can pin the stand-in's Space in the scripted desktop.
fn standin_window_number(stand_in: StandIn) -> WindowId {
    WindowId(stand_in.0 + 1_000)
}

impl StandInPresenter for RecordingEngineStandIns {
    fn present(&mut self, stand_in: StandIn, rect: DomainRect, content: StandInContent) {
        self.presentations
            .borrow_mut()
            .push((stand_in, rect, content.clone()));
        self.content.borrow_mut().insert(stand_in, content);
        self.rects.borrow_mut().insert(stand_in, rect);
        let mut presented = self.presented.borrow_mut();
        if presented
            .insert(stand_in, standin_window_number(stand_in))
            .is_none()
        {
            self.events
                .borrow_mut()
                .push(format!("present:{}", stand_in.0));
        }
    }

    fn dismiss(&mut self, stand_in: StandIn) {
        self.content.borrow_mut().remove(&stand_in);
        self.targets.borrow_mut().remove(&stand_in);
        if self.presented.borrow_mut().remove(&stand_in).is_some() {
            self.events
                .borrow_mut()
                .push(format!("dismiss:{}", stand_in.0));
        }
    }

    fn reveal_real(&mut self, stand_in: StandIn) {
        if self.presented.borrow().contains_key(&stand_in) {
            self.events
                .borrow_mut()
                .push(format!("raise:{}", stand_in.0));
        }
    }

    fn register_snapshot(&mut self, stand_in: StandIn, target: SnapshotTarget) {
        self.targets.borrow_mut().insert(stand_in, target);
        self.registered.borrow_mut().push((stand_in, target));
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        self.control_visibility
            .borrow_mut()
            .push((stand_in, visible));
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        self.control_presentations
            .borrow_mut()
            .push((stand_in, controls));
    }

    fn present_control_menu(
        &mut self,
        stand_in: StandIn,
        menu: Option<StandInControlMenuPresentation>,
    ) {
        self.control_menus.borrow_mut().push((stand_in, menu));
    }
}

impl EngineStandIns for RecordingEngineStandIns {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn drain_events(&mut self) {}
    fn dismiss_all(&mut self) {
        *self.dismiss_all_calls.borrow_mut() += 1;
        let ids = self.presented.borrow().keys().copied().collect::<Vec<_>>();
        for window_id in ids {
            self.dismiss(window_id);
        }
    }
    fn retain_presented(&mut self, keep: &BTreeSet<WindowId>) {
        let remove = self
            .presented
            .borrow()
            .keys()
            .copied()
            .filter(|window_id| !keep.contains(window_id))
            .collect::<Vec<_>>();
        for window_id in remove {
            self.dismiss(window_id);
        }
    }
    fn set_visible_windows(&mut self, visible: &BTreeSet<WindowId>) {
        self.visible_windows.borrow_mut().push(visible.clone());
    }
    fn stand_in_at(&self, point: Point) -> Option<WindowId> {
        self.rects
            .borrow()
            .iter()
            .find_map(|(window_id, rect)| rect.contains(point).then_some(*window_id))
    }
    fn stand_in_rect(&self, window_id: WindowId) -> Option<DomainRect> {
        self.rects.borrow().get(&window_id).copied()
    }
    fn standin_window_number(&self, window_id: WindowId) -> Option<WindowId> {
        self.presented.borrow().get(&window_id).copied()
    }
    fn presented_windows(&self) -> Vec<WindowId> {
        self.presented.borrow().keys().copied().collect()
    }
    fn set_control_grace(&mut self, windows: &BTreeSet<WindowId>) {
        *self.control_grace.borrow_mut() = windows.clone();
    }
    fn set_resize_parking_suppressed(&mut self, windows: &BTreeSet<WindowId>) {
        self.resize_parking_suppressed
            .borrow_mut()
            .push(windows.clone());
    }
    fn presented_standins(&self) -> Vec<(WindowId, WindowId)> {
        self.presented
            .borrow()
            .iter()
            .map(|(window_id, number)| (*window_id, *number))
            .collect()
    }
    fn standin_content(&self, window_id: WindowId) -> Option<StandInContent> {
        self.content.borrow().get(&window_id).cloned()
    }
    fn standin_snapshot_target(&self, window_id: WindowId) -> Option<SnapshotTarget> {
        self.targets.borrow().get(&window_id).copied()
    }
    fn standin_window_frame(&self, window_id: WindowId) -> Option<DomainRect> {
        self.frame_reads.borrow_mut().push(window_id);
        self.frames.borrow().get(&window_id).copied()
    }
}

fn live_window(id: WindowId) -> LiveWindow {
    LiveWindow {
        window: Window {
            id,
            pid: ProcessId(9),
            app_name: Some("Synthetic".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        },
        frame: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        title: Some("Synthetic".into()),
        subrole: Some(["AX", "StandardWindow"].concat()),
        identifier: None,
        has_titlebar: true,
        is_movable: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
    }
}

/// One entry of the injected WindowServer hit-test order.
///
/// `own` marks a window of Spool's own process, which is the process the fake
/// stand-ins belong to; every other window belongs to a synthetic application.
/// Dialogs and overlays opt into layers and alpha through the same record.
fn hit_test_window(id: WindowId, layer: WindowLayer, bounds: Rect, own: bool) -> Window {
    Window {
        id,
        pid: ProcessId(if own { 999 } else { 9 }),
        app_name: Some("Synthetic".into()),
        layer,
        is_on_screen: true,
        snapshot: None,
        cg_bounds: Some(bounds),
    }
}

fn host_with_state() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    host_with_state_and_stand_ins(Box::new(TestStandIns::default()))
}

fn host_with_state_and_stand_ins(
    stand_ins: Box<dyn EngineStandIns>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    host_with_state_components(stand_ins, Box::new(TestInteraction))
}

fn host_with_state_components(
    stand_ins: Box<dyn EngineStandIns>,
    interaction: Box<dyn InteractionPresenting>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    host_with_state_components_and_stage_manager(
        stand_ins,
        interaction,
        Box::new(FakeStageManager::default()),
    )
}

fn host_with_state_components_and_stage_manager(
    stand_ins: Box<dyn EngineStandIns>,
    interaction: Box<dyn InteractionPresenting>,
    stage_manager: Box<dyn StageManagerObserving>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    host_with_state_and_config(
        LayoutConfig {
            space_padding: spool_domain::LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            // The Floating overlay owns drag outlines; drag backdrop surfaces
            // exist only when a background tint is configured.
            backdrop: spool_domain::BackdropConfig {
                drag_source: spool_domain::BackdropStateConfig {
                    background: spool_domain::BackdropColor::Rgba(1, 2, 3, 255),
                    border: spool_domain::BackdropColor::None,
                },
                drag_target: spool_domain::BackdropStateConfig {
                    background: spool_domain::BackdropColor::Rgba(4, 5, 6, 255),
                    border: spool_domain::BackdropColor::None,
                },
                drag_target_active: spool_domain::BackdropStateConfig {
                    background: spool_domain::BackdropColor::Rgba(7, 8, 9, 255),
                    border: spool_domain::BackdropColor::None,
                },
                ..spool_domain::BackdropConfig::default()
            },
            ..LayoutConfig::default()
        },
        stand_ins,
        interaction,
        stage_manager,
    )
}

fn host_with_state_and_config(
    config: LayoutConfig,
    stand_ins: Box<dyn EngineStandIns>,
    interaction: Box<dyn InteractionPresenting>,
    stage_manager: Box<dyn StageManagerObserving>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (host, world, diagnostics, _) = host_with_state_and_config_and_observer(
        config,
        stand_ins,
        interaction,
        stage_manager,
        TestObserver::default(),
    );
    (host, world, diagnostics)
}

fn host_with_state_and_config_and_observer(
    config: LayoutConfig,
    stand_ins: Box<dyn EngineStandIns>,
    interaction: Box<dyn InteractionPresenting>,
    stage_manager: Box<dyn StageManagerObserving>,
    observer: TestObserver,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
    TestObserver,
) {
    let world = TestWorld {
        windows: vec![live_window(WindowId(1)), live_window(WindowId(2))],
        limits: HashMap::from([
            (WindowId(1), WindowLimits::unconstrained()),
            (WindowId(2), WindowLimits::unconstrained()),
        ]),
        window_limits_availability: spool_domain::WindowLimitsAvailability::Unknown,
        frames: HashMap::new(),
        spaces: HashMap::from([
            (WindowId(1), vec![SpaceId(7)]),
            (WindowId(2), vec![SpaceId(7)]),
        ]),
        space: SpaceId(7),
        reads: 0,
        live_read_ids: Vec::new(),
        limits_reads: 0,
        writes: 0,
        interactive_writes: 0,
        fail_spaces_for: None,
        fail_live_window_for: None,
        fail_live_until_snapshot_ensured: false,
        fail_live_after_write_for: None,
        fail_displays: false,
        fail_displays_for_reads: Cell::new(0),
        fail_windows_for_display: None,
        fail_active_space: false,
        fail_windows: false,
        fail_windows_until_snapshot_ensured: false,
        fail_windows_until_ensure_count: 0,
        cg_inventory_readable: false,
        clamp_frames_to: None,
        reject_writes_for: None,
        reject_activation_for: None,
        vanish_activation_for: None,
        vanish_all_activations: false,
        reject_pointer_writes: false,
        ignore_space_filter_for_display_enumeration: false,
        activated: Vec::new(),
        raised: Vec::new(),
        backdrop: Vec::new(),
        backdrop_spaces: Vec::new(),
        pointer: Point::new(0.0, 0.0),
        hit_test_order: Vec::new(),
        fail_hit_test_order: false,
        displays: Vec::new(),
        focused_window: None,
        fail_focused_window: false,
        focused_now: None,
        fail_focused_now: false,
        latest_focused: None,
        latest_window_facts: HashMap::new(),
        window_move_outcome: WindowSpaceMoveOutcome::Dispatched,
        move_window_limit: None,
        window_move_memberships: None,
        window_move_requests: Vec::new(),
        space_switch_requests: Vec::new(),
        space_switch_modes: Vec::new(),
        space_switch_origins: Vec::new(),
        space_switch_durations_ms: Vec::new(),
        activation_order: Vec::new(),
        switch_space_outcome: SpaceSwitchOutcome::Switched,
        snapshot_pending: false,
        snapshot_prepares: 0,
        snapshot_ensures: 0,
        snapshot_commits: 0,
        pinned_frames: None,
        bounds_reads: 0,
        ax_facts_missing: BTreeSet::new(),
        unlisted_windows: BTreeSet::new(),
        unlocatable_windows: BTreeSet::new(),
        off_space_writes: Vec::new(),
        window_server_frames: HashMap::new(),
        ignore_writes: false,
        control_capabilities: HashMap::new(),
        control_capability_reads: 0,
        minimize_attempts: Vec::new(),
        fullscreen_attempts: Vec::new(),
        reject_presses_for: None,
        closed: Vec::new(),
        events: Rc::new(RefCell::new(Vec::new())),
    };
    let state = Rc::new(RefCell::new(world));
    let diagnostics = TestDiagnostics::default();
    let observer_handle = observer.clone();
    let host = EngineHost::new(
        config,
        EngineHostDependencies {
            desktop: TestDesktop(state.clone()),
            writer: TestWriter(state.clone()),
            diagnostics: diagnostics.clone(),
            desktop_diagnostics: diagnostics.clone(),
            standin_diagnostics: diagnostics.clone(),
            observer: Box::new(observer),
            events: Box::new(FakeSystemEvents::default()),
            pointer: Box::new(FakePointerInput::default()),
            stage_manager,
            ui: EngineUiPorts::new(
                stand_ins,
                Box::new(TestBackdrop(state.clone())),
                interaction,
            ),
            profile_store: crate::profile_store::SlotProfileStore::default(),
        },
    );
    (host, state, diagnostics, observer_handle)
}

fn host() -> EngineHost<TestDesktop, TestWriter, TestDiagnostics> {
    host_with_state().0
}

/// Whether any presentation of the recorded run contained a drag surface.
fn presented_drag_state(world: &Rc<RefCell<TestWorld>>) -> bool {
    world
        .borrow()
        .backdrop
        .iter()
        .flatten()
        .flatten()
        .any(|surface| surface.state.is_drag())
}

fn presented_drag_state_of(world: &Rc<RefCell<TestWorld>>, state: BackdropState) -> bool {
    world
        .borrow()
        .backdrop
        .iter()
        .flatten()
        .flatten()
        .any(|surface| surface.state == state)
}

/// The surfaces of the most recent presentation.
fn last_backdrop_surfaces(world: &Rc<RefCell<TestWorld>>) -> Vec<BackdropSurface> {
    world
        .borrow()
        .backdrop
        .last()
        .cloned()
        .flatten()
        .unwrap_or_default()
}

/// Whether the most recent presentation still carries a drag surface.
fn last_backdrop_has_drag_state(world: &Rc<RefCell<TestWorld>>) -> bool {
    last_backdrop_surfaces(world)
        .iter()
        .any(|surface| surface.state.is_drag())
}

fn scripted_window(id: u32) -> LiveWindow {
    LiveWindow {
        window: Window {
            id: WindowId(id),
            pid: ProcessId(100 + id as i32),
            app_name: Some("Scripted".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(Rect::new(0.0, 25.0, 700.0, 500.0)),
        },
        frame: Some(Rect::new(0.0, 25.0, 700.0, 500.0)),
        title: Some(format!("Scripted {id}")),
        subrole: Some(["AX", "StandardWindow"].concat()),
        identifier: None,
        has_titlebar: true,
        is_movable: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
    }
}

fn scripted_scenario(window_ids: &[u32]) -> ScriptedScenario {
    let scenario = ScriptedScenario::default();
    let state = scenario.desktop.state();
    state.borrow_mut().windows = window_ids.iter().copied().map(scripted_window).collect();
    scenario
}

fn payload_window_ids(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    space: &str,
) -> Vec<WindowId> {
    fn collect(node: &serde_json::Value, output: &mut Vec<WindowId>) {
        if let Some(raw) = node["windowId"].as_str() {
            output.push(WindowId(raw.parse().expect("window id is numeric")));
            return;
        }
        for child in node["children"].as_array().into_iter().flatten() {
            collect(child, output);
        }
    }
    let payload = host.tree_payload();
    let tree = &payload["spaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["spaceId"] == space)
        .unwrap()["tree"];
    let mut ids = Vec::new();
    collect(tree, &mut ids);
    ids
}

fn host_with_scripted_store(
    scenario: ScriptedScenario,
    profile_store: crate::profile_store::SlotProfileStore,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    host_with_scripted_store_and_standins(
        scenario,
        profile_store,
        Box::new(TestStandIns::default()),
    )
}

fn host_with_scripted_store_and_standins(
    scenario: ScriptedScenario,
    profile_store: crate::profile_store::SlotProfileStore,
    stand_ins: Box<dyn EngineStandIns>,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    host_with_scripted_store_standins_and_interaction(
        scenario,
        profile_store,
        stand_ins,
        Box::new(TestInteraction),
    )
}

fn host_with_scripted_store_standins_and_interaction(
    scenario: ScriptedScenario,
    profile_store: crate::profile_store::SlotProfileStore,
    stand_ins: Box<dyn EngineStandIns>,
    interaction: Box<dyn InteractionPresenting>,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    let diagnostics = scenario.diagnostics.clone();
    EngineHost::new(
        LayoutConfig {
            space_padding: spool_domain::LayoutPadding {
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            },
            ..LayoutConfig::default()
        },
        EngineHostDependencies {
            desktop: scenario.desktop,
            writer: scenario.writer,
            diagnostics: scenario.diagnostics.clone(),
            desktop_diagnostics: diagnostics,
            standin_diagnostics: scenario.diagnostics.clone(),
            observer: Box::new(scenario.observer),
            events: Box::new(scenario.events),
            pointer: Box::new(scenario.pointer),
            stage_manager: Box::new(scenario.stage_manager),
            ui: EngineUiPorts::new(stand_ins, Box::new(NullBackdrop), interaction),
            profile_store,
        },
    )
}

#[test]
fn scripted_desktop_restores_only_the_profile_and_rebuilds_chain_order_from_the_new_session() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-restart-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let expected_profile = spool_domain::SlotProfile::from_ratios(vec![0.3]).unwrap();
    store
        .save(&std::collections::BTreeMap::from([(
            SpaceId(1),
            expected_profile.clone(),
        )]))
        .unwrap();

    let mut first = host_with_scripted_store(
        scripted_scenario(&[1, 2]),
        crate::profile_store::SlotProfileStore::at(&path),
    );
    first.start();
    assert_eq!(
        first
            .engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![WindowId(1), WindowId(2)]
    );
    assert_eq!(
        first.engine.current_space_view().unwrap().slot_profile(),
        &expected_profile
    );
    assert_eq!(first.focused_window_id(), Some(WindowId(2)));
    drop(first);

    let mut restarted = host_with_scripted_store(
        scripted_scenario(&[2, 1]),
        crate::profile_store::SlotProfileStore::at(&path),
    );
    restarted.start();
    let view = restarted.engine.current_space_view().unwrap();
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(2), WindowId(1)],
        "window order is rebuilt from the new desktop session"
    );
    assert_eq!(view.slot_profile(), &expected_profile);
    let persisted = std::fs::read_to_string(&path).unwrap();
    assert!(!persisted.contains("window"));
    assert!(!persisted.contains("chain"));
    assert!(!persisted.contains("focus"));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn corrupt_profile_store_uses_defaults_reports_diagnostics_and_still_starts() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-corrupt-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, br#"{"spaces":{"1":[2.0]}}"#).unwrap();
    let scenario = scripted_scenario(&[1, 2]);
    let diagnostics = scenario.diagnostics.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::at(&path));
    host.start();
    assert_eq!(host.tiled_window_count(), 2);
    assert_eq!(
        host.engine
            .current_space_view()
            .unwrap()
            .slot_profile()
            .ratio(0),
        spool_domain::DEFAULT_SLOT_RATIO
    );
    assert!(diagnostics.events().borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "slot profile store invalid; using defaults"
    }));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

// ---------------------------------------------------------------------------
// Test-only Known Space fixture
//
// An EngineHost scenario needs a representative Known Space world before it can
// exercise user-visible behaviour: specific ContainerIDs and ratios, a focused
// Container, recorded layout facts. Production offers those only through the
// behaviour operations on `EngineState`, so the tests below never build a world
// inline — they declare a `KnownSpaceWorld` and import it in one call. This
// section is compiled only inside `#[cfg(test)] mod tests` and is unreachable
// from production code.
// ---------------------------------------------------------------------------

/// One focus move of an imported world.
enum WorldFocus {
    /// Focus the Container that holds this window in the world's Tree.
    Window(WindowId),
    /// Focus the root Container of the world's Tree, which is how a
    /// cross-Space move picks up a whole Tree.
    TreeRoot,
}

/// A complete Known Space world for one scenario.
struct KnownSpaceWorld {
    /// The Known Space to create and activate; `None` keeps the current one.
    space: Option<SpaceId>,
    tree: Option<spool_domain::ContainerNode>,
    /// Focus moves applied in order after the Tree is installed. Each one is a
    /// user focus move, so the Tree's MRU order ends up as the sequence says.
    focus: Vec<WorldFocus>,
    /// Drop the Space's recorded layout facts after the import.
    forget_layout_facts: bool,
}

impl KnownSpaceWorld {
    /// The world of the Known Space the host already activated.
    fn current() -> Self {
        Self {
            space: None,
            tree: None,
            focus: Vec::new(),
            forget_layout_facts: false,
        }
    }

    /// The world of `space`, created and activated by the import.
    fn in_space(space: SpaceId) -> Self {
        Self {
            space: Some(space),
            ..Self::current()
        }
    }

    fn tiled(mut self, tree: spool_domain::ContainerNode) -> Self {
        self.tree = Some(tree);
        self
    }

    fn focused_on_window(mut self, window: WindowId) -> Self {
        self.focus.push(WorldFocus::Window(window));
        self
    }

    fn focused_on_root(mut self) -> Self {
        self.focus.push(WorldFocus::TreeRoot);
        self
    }

    /// Scenarios that reason about the writes a layout pass makes start from a
    /// Space with no layout facts, so nothing they assert was already settled.
    fn without_layout_facts(mut self) -> Self {
        self.forget_layout_facts = true;
        self
    }
}

/// Imports `world` in one call.
fn import_world(engine: &mut EngineState, world: KnownSpaceWorld) {
    if let Some(space) = world.space {
        engine.ensure_space(space);
        engine.switch_space(space);
    }
    if let Some(tree) = world.tree {
        engine.set_tree_root(Some(tree));
    }
    for focus in world.focus {
        let container = match focus {
            WorldFocus::Window(window) => {
                current_view(engine)
                    .spine_tree()
                    .find_leaf(window)
                    .expect("the imported Tree holds the window to focus")
                    .0
            }
            WorldFocus::TreeRoot => current_view(engine)
                .spine_tree()
                .root()
                .expect("a TreeRoot world imports a Tree")
                .id(),
        };
        engine.set_focused_node(Some(container));
    }
    if world.forget_layout_facts {
        engine.clear_layout_memory();
    }
}

/// Read-only projection of the host's current Known Space.
///
/// Every scenario below builds its world before it reads, so a missing Space is
/// a broken fixture rather than an expected state.
fn current_view(engine: &EngineState) -> KnownSpaceView<'_> {
    engine
        .current_space_view()
        .expect("the fixture left a Known Space active")
}

fn current_split_handles(
    host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
) -> Vec<spool_domain::SplitHandlePlacement> {
    let display = host
        .target_display()
        .expect("the fixture has a target display");
    let view = current_view(&host.engine);
    let tree = view.spine_tree();
    spool_domain::split_handle_placements(&tree, display.visible_frame)
}

#[test]
fn dump_snapshot_groups_tiling_and_floating_windows_without_live_reads() {
    let (mut host, world, _) = host_with_state();
    let floating = live_window(WindowId(3));
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    host.start();
    host.engine.add_floating_window(WindowId(3));
    host.engine.focus_floating_window(WindowId(3));
    world.borrow_mut().writes = 0;
    world.borrow_mut().live_read_ids.clear();
    world.borrow_mut().reads = 0;
    world.borrow_mut().limits_reads = 0;

    let snapshot = host.dump_snapshot();

    assert_eq!(snapshot.schema, spool_ipc::RPC_SCHEMA);
    assert_eq!(snapshot.displays.len(), 1);
    let windows = &snapshot.displays[0].spaces[0].windows;
    assert_eq!(windows.len(), 3);
    assert!(windows[0].slot.is_some());
    assert!(windows[1].slot.is_some());
    assert_eq!(windows[2].layer, spool_ipc::DumpLayer::Floating);
    assert_eq!(windows[2].window_id, 3);
    assert!(windows[2].focused);
    assert!(windows[2].onscreen);
    assert_eq!(windows[2].visible, Some(true));
    assert!(
        windows[2].layout.is_none(),
        "a new float has no remembered layout yet"
    );
    assert_eq!(world.borrow().live_read_ids, Vec::<WindowId>::new());
    assert_eq!(world.borrow().reads, 0);
    assert_eq!(world.borrow().limits_reads, 0);
    assert_eq!(world.borrow().writes, 0);
}

/// `kCGWindowIsOnscreen` is not Space-scoped: WindowServer can report a window
/// as on screen while the display shows a different Space. The dump must not
/// turn that into `visible`.
#[test]
fn dump_does_not_mark_a_window_on_another_space_as_visible() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    assert!(world.borrow().windows[0].window.is_on_screen);

    let snapshot = host.dump_snapshot();
    let rows = &snapshot.displays[0].spaces[0].windows;
    let window = rows.iter().find(|window| window.window_id == 1).unwrap();
    assert!(
        window.onscreen,
        "the Space-independent WindowServer fact stays readable: {window:?}"
    );
    assert_eq!(
        window.visible,
        Some(false),
        "a window on another Space is not visible here: {window:?}"
    );
}

/// The dump groups every Space under the display that owns it, using the same
/// rule as presentation and restore (ADR-0035). `left` only lists Space 7 next
/// to the Space it shows; `right` shows Space 7 and is active. The deleted
/// "first display that lists it" scan put Space 7 under `left`.
#[test]
fn dump_groups_a_shared_space_under_the_display_that_owns_it() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(8), SpaceId(7));
    displays[0].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(8),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        },
    ]);
    displays[0].is_active = false;
    displays[1].is_active = true;
    world.borrow_mut().displays = displays;
    host.start();

    let snapshot = host.dump_snapshot();
    let spaces_on = |display_id: &str| {
        snapshot
            .displays
            .iter()
            .find(|display| display.display_id == display_id)
            .map(|display| {
                display
                    .spaces
                    .iter()
                    .map(|space| space.id)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(|| panic!("no dump for {display_id}"))
    };
    assert_eq!(spaces_on("left"), vec![8]);
    assert_eq!(
        spaces_on("right"),
        vec![7],
        "the display showing Space 7 owns it"
    );
}

/// Two fake displays show one Space each, and `left` also lists a full-screen
/// Space it is not showing. The dump must name the owner, the per-display
/// current Space, the Space kind and the ownership tier, and every window must
/// repeat the same facts.
#[test]
fn dump_reports_two_display_ownership_current_kind_and_live_space() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    displays[0].is_active = true;
    displays[0].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(9),
            kind: SpaceType::FullscreenApp,
        },
    ]);
    world.borrow_mut().displays = displays;
    host.start();

    let snapshot = host.dump_snapshot();
    assert!(snapshot.displays_readable);
    assert!(snapshot.unowned_spaces.is_empty(), "{snapshot:?}");

    let display = |id: &str| {
        snapshot
            .displays
            .iter()
            .find(|display| display.display_id == id)
            .unwrap_or_else(|| panic!("no dump for {id}"))
    };
    fn find_space(display: &spool_ipc::DumpDisplay, id: u64) -> &spool_ipc::DumpSpace {
        display
            .spaces
            .iter()
            .find(|space| space.id == id)
            .unwrap_or_else(|| panic!("no Space #{id} under {}", display.display_id))
    }

    let left = display("left");
    assert_eq!(
        left.spaces.iter().map(|space| space.id).collect::<Vec<_>>(),
        vec![7, 9]
    );
    let seven = find_space(left, 7);
    assert!(seven.current, "left is showing Space 7: {seven:?}");
    assert!(seven.engine_current, "{seven:?}");
    assert_eq!(seven.display_id.as_deref(), Some("left"));
    assert_eq!(seven.kind, Some(spool_ipc::DumpSpaceKind::UserDesktop));
    assert_eq!(seven.owner_rule, Some(spool_ipc::DumpOwnerRule::Showing));

    let fullscreen = find_space(left, 9);
    assert!(!fullscreen.current, "{fullscreen:?}");
    assert!(!fullscreen.engine_current, "{fullscreen:?}");
    assert_eq!(
        fullscreen.kind,
        Some(spool_ipc::DumpSpaceKind::FullscreenApp),
        "the full-screen Space is marked even when it is not current"
    );
    assert_eq!(
        fullscreen.owner_rule,
        Some(spool_ipc::DumpOwnerRule::ListedOnly),
        "no display shows Space 9, so inventory order owns it"
    );

    let right = display("right");
    let eight = find_space(right, 8);
    assert!(eight.current, "right is showing Space 8: {eight:?}");
    assert!(
        !eight.engine_current,
        "the engine's current Space is still 7: {eight:?}"
    );
    assert_eq!(eight.owner_rule, Some(spool_ipc::DumpOwnerRule::Showing));

    let window = seven
        .windows
        .iter()
        .find(|window| window.window_id == 1)
        .expect("window 1 is managed in Space 7");
    assert_eq!(window.space_id, 7);
    assert_eq!(window.display_id.as_deref(), Some("left"));
    assert_eq!(window.owner_rule, Some(spool_ipc::DumpOwnerRule::Showing));
    assert_eq!(
        window.live_spaces,
        Some(vec![7]),
        "a readable live attribution is reported"
    );
}

/// A Known Space the display inventory no longer lists is reported as unowned
/// with its windows, not silently attached to the active display.
#[test]
fn dump_reports_a_known_space_no_display_lists_as_unowned() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let mut displays = side_by_side_displays(SpaceId(77), SpaceId(8));
    displays.truncate(1);
    world.borrow_mut().displays = displays;

    let snapshot = host.dump_snapshot();
    let unowned = snapshot
        .unowned_spaces
        .iter()
        .find(|space| space.id == 7)
        .unwrap_or_else(|| panic!("Space 7 is reported as unowned: {snapshot:?}"));
    assert!(unowned.display_id.is_none(), "{unowned:?}");
    assert!(unowned.kind.is_none(), "the kind is unknown, not desktop");
    assert!(unowned.owner_rule.is_none());
    assert!(!unowned.current);
    assert!(
        unowned.windows.iter().any(|window| window.window_id == 1),
        "its windows stay visible under the unowned Space"
    );
    assert!(
        unowned
            .windows
            .iter()
            .all(|window| window.display_id.is_none()),
        "no window claims a guessed display"
    );
}

/// A failed display read is `displays_readable = false`, not an empty machine.
#[test]
fn dump_says_the_display_inventory_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().fail_displays = true;

    let snapshot = host.dump_snapshot();
    assert!(!snapshot.displays_readable);
    assert!(snapshot.displays.is_empty());
    assert!(
        snapshot.unowned_spaces.iter().any(|space| space.id == 7),
        "known Spaces survive an unreadable inventory: {snapshot:?}"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "dump display inventory unreadable"
        }),
        "the dump records why the display list is empty"
    );
}

/// One display's unreadable Space inventory is stated on that display, not
/// rendered as a display that lists no Space.
#[test]
fn dump_marks_a_display_with_an_unreadable_space_inventory() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    displays[0].spaces = None;
    world.borrow_mut().displays = displays;

    let snapshot = host.dump_snapshot();
    let left = snapshot
        .displays
        .iter()
        .find(|display| display.display_id == "left")
        .unwrap();
    assert!(!left.spaces_readable, "{left:?}");
    let seven = left
        .spaces
        .iter()
        .find(|space| space.id == 7)
        .expect("the known current Space is still reported");
    assert!(
        seven.kind.is_none(),
        "an unreadable inventory cannot claim the Space kind: {seven:?}"
    );
    assert!(
        seven.current,
        "the display still shows Space 7 even when its inventory is unreadable"
    );
}

/// An unreadable Space membership is `unknown`, never a default `yes` or a
/// silent `no`; the dump records one diagnostic for the episode.
#[test]
fn dump_reports_unknown_visibility_when_space_membership_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().fail_spaces_for = Some(WindowId(1));

    let snapshot = host.dump_snapshot();
    let rows = &snapshot.displays[0].spaces[0].windows;
    let window = rows.iter().find(|window| window.window_id == 1).unwrap();
    assert_eq!(window.visible, None, "{window:?}");
    assert_eq!(
        window.live_spaces, None,
        "an unreadable live Space attribution is null, not guessed: {window:?}"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "dump window Space membership unreadable"
        }),
        "the dump records why visibility is unknown"
    );
}

#[test]
fn dump_snapshot_marks_parked_windows_with_offscreen_coordinates() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    world.borrow_mut().live_read_ids.clear();
    let snapshot = host.dump_snapshot();
    let rows = &snapshot.displays[0].spaces[0].windows;
    let parked = rows
        .iter()
        .find(|window| window.window_id == 2)
        .expect("window 2 is parked behind the maximized target");
    assert!(parked.parked, "{parked:?}");
    assert!(
        parked
            .real
            .is_some_and(|frame| frame.x >= display.origin.x + display.size.width - 1.0),
        "the real frame reports its offscreen parking coordinates: {parked:?}"
    );
    assert!(parked.parked_frame.is_some(), "{parked:?}");
    assert!(parked.layout.is_some(), "{parked:?}");
    assert_eq!(world.borrow().live_read_ids, Vec::<WindowId>::new());
}

/// Maximize's enter write invalidates the AX snapshot, so a dump taken right
/// after `entered` would otherwise report the old frame. The dump reads the
/// real frame from WindowServer bounds, which reflect the write immediately.
#[test]
fn dump_reports_the_maximized_frame_from_windowserver_bounds_before_ax_refreshes() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    world.borrow_mut().fail_live_until_snapshot_ensured = true;
    let ensures_before = world.borrow().snapshot_ensures;
    let snapshot = host.dump_snapshot();
    let target = snapshot.displays[0].spaces[0]
        .windows
        .iter()
        .find(|window| window.window_id == 1)
        .expect("the maximized target is dumped");
    let real = target.real.expect("the dump reports the real frame");
    assert!(
        (real.x - display.origin.x).abs() <= 1.0
            && (real.y - display.origin.y).abs() <= 1.0
            && (real.width - display.size.width).abs() <= 2.0
            && (real.height - display.size.height).abs() <= 2.0,
        "the dump reports the frame the enter write landed, not the stale AX one: {real:?}"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before,
        "the dump reads WindowServer bounds instead of waiting for an AX generation"
    );
}

#[test]
fn dump_snapshot_identifies_standin_proxies_and_their_real_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(1_500.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.start();

    let snapshot = host.dump_snapshot();
    let rows = &snapshot.displays[0].spaces[0].windows;
    let proxied = rows
        .iter()
        .find(|window| window.window_id == 1)
        .expect("window 1 has a stand-in proxy");
    assert!(proxied.standin, "{proxied:?}");
    assert_eq!(proxied.standin_real_window_id, Some(1));
    assert!(proxied.parked, "{proxied:?}");
    assert!(proxied.layout.is_some(), "{proxied:?}");
}

#[test]
fn maximize_hotkey_is_consumed_for_a_managed_focus_and_passed_through_otherwise() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    assert!(host.hotkey_should_consume(spool_domain::HotkeyAction::Maximize));
    assert!(host.focused_window_is_managed());

    world.borrow_mut().focused_window = Some(WindowId(99));
    assert!(!host.hotkey_should_consume(spool_domain::HotkeyAction::Maximize));
    assert!(!host.focused_window_is_managed());

    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    world.borrow_mut().focused_window = Some(WindowId(99));
    assert!(
        !host.hotkey_should_consume(spool_domain::HotkeyAction::Maximize),
        "an unmanaged front application keeps Alt+Enter while Maximize is active"
    );
    assert!(host.engine.is_maximizing());
    assert!(
        host.hotkey_should_consume(spool_domain::HotkeyAction::Reconcile),
        "only Maximize has a conditional consumption contract"
    );
}

#[test]
fn maximize_press_follows_focus_to_another_window_and_replaces_the_old_target() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let display = host.target_display().unwrap().visible_frame;
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(host.engine.maximize_target(), Some(WindowId(1)));
    assert_eq!(world.borrow().frames.get(&WindowId(1)), Some(&display));

    // The user activates a different managed window without leaving Maximize.
    // The press must act on that window, not on the recorded target.
    world.borrow_mut().focused_window = Some(WindowId(2));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        },
        "one press maximizes the newly focused window instead of exiting the old one"
    );
    assert_eq!(host.engine.maximize_target(), Some(WindowId(2)));
    assert_eq!(world.borrow().frames.get(&WindowId(2)), Some(&display));
    let previous_frame = world.borrow().frames[&WindowId(1)];
    assert!(
        !spool_domain::frame_is_visible(previous_frame, &[display]),
        "the previous target is parked behind the new one: {previous_frame:?}"
    );

    // Pressing again on the new target is the plain toggle-off, and the
    // previous target comes back to its chain frame.
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    assert_eq!(host.engine.maximize_target(), None);
    let tree = current_view(&host.engine).spine_tree();
    let layouts = tree.compute_layout(display);
    for window_id in [WindowId(1), WindowId(2)] {
        let node_id = tree
            .find_leaf(window_id)
            .map(|(node_id, _)| node_id)
            .expect("the toggled windows stay in the chain");
        assert_eq!(
            world.borrow().frames.get(&window_id),
            layouts.get(&node_id),
            "{window_id:?} returns to its chain frame"
        );
    }
}

#[test]
fn maximize_press_with_an_auxiliary_window_focused_still_exits() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let sheet_id = WindowId(31);
    let sheet_frame = Rect::new(260.0, 300.0, 420.0, 220.0);
    let mut sheet = live_window(sheet_id);
    sheet.frame = Some(sheet_frame);
    sheet.subrole = Some(["AX", "Sheet"].concat());
    world.borrow_mut().windows.push(sheet);
    world.borrow_mut().spaces.insert(sheet_id, vec![SpaceId(7)]);
    world.borrow_mut().frames.insert(sheet_id, sheet_frame);
    host.on_window_fact(WindowFactChange::Appeared(sheet_id));
    host.on_tick();
    world.borrow_mut().focused_window = Some(sheet_id);

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        },
        "an auxiliary sheet that briefly owns focus must not replace the Maximize target"
    );
    assert_eq!(host.engine.maximize_target(), None);
    assert_eq!(
        world.borrow().frames[&sheet_id],
        sheet_frame,
        "the sheet keeps the frame the user put it in"
    );
}

#[test]
fn maximize_entry_parks_other_windows_interactively_and_exit_rebuilds_them() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    let display = host.target_display().unwrap().visible_frame;
    let chain_before = layout_truth_snapshot(&host);
    let writes_before = world.borrow().writes;
    let interactive_before = world.borrow().interactive_writes;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(1),
        spool_domain::WindowFact {
            frame: Some(display),
            is_full_screen: true,
        },
    );

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the focused window owns the visible frame"
    );
    assert!(
        world.borrow().interactive_writes > interactive_before,
        "maximize writes must use the interactive, no-readback path"
    );
    assert_eq!(
        world.borrow().writes,
        writes_before,
        "maximize must not run the settled readback layout"
    );
    assert_eq!(host.engine.maximize_target(), Some(WindowId(1)));
    assert_eq!(host.engine.focus_owner(), FocusOwner::Tiling(WindowId(1)));
    let surfaces = last_backdrop_surfaces(&world);
    let maximized_surface = surfaces
        .iter()
        .find(|surface| surface.state == BackdropState::Maximized)
        .expect("maximize presents its state surface");
    assert_eq!(
        maximized_surface.key,
        BackdropSurfaceKey::Window(WindowId(1))
    );
    assert_eq!(
        maximized_surface.rect, display,
        "the maximized surface follows the applied visible frame"
    );
    assert_eq!(
        surfaces.len(),
        1,
        "parked windows must not keep a padding-band surface while maximizing"
    );

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    assert_eq!(host.engine.maximize_target(), None);
    assert_eq!(layout_truth_snapshot(&host), chain_before);
    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .all(|surface| surface.state != BackdropState::Maximized),
        "leaving maximize clears its surface"
    );
    let layouts = current_view(&host.engine)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.engine).spine_tree();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            assert_eq!(
                world.borrow().frames.get(&window),
                Some(&frame),
                "exit rebuilds window {window:?} from the current chain"
            );
        }
    }
    assert!(
        world.borrow().frames.contains_key(&WindowId(2)),
        "the parked window is pulled back into a real frame"
    );
}

/// Maximize leaves a ring so the `maximized` border, now a BelowNormal
/// Underlay layer, is not fully covered by the real window (ADR-0038 §6).
#[test]
fn maximize_insets_the_window_by_the_space_padding_ring_and_keeps_its_border_layer_visible() {
    let (mut host, world, _) = host_with_state_and_config(
        LayoutConfig {
            space_padding: spool_domain::LayoutPadding {
                top: 6.0,
                bottom: 6.0,
                left: 6.0,
                right: 6.0,
            },
            ..LayoutConfig::default()
        },
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    let display = host.target_display().unwrap().visible_frame;
    let target = spool_domain::maximize_target_rect(display, 6.0);
    let return_frame = world
        .borrow()
        .frames
        .get(&WindowId(1))
        .copied()
        .expect("the target starts with a frame");

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&target),
        "the real window is inset by the ring"
    );
    assert_ne!(
        target.size, display.size,
        "the ring is a real user-visible change, not a no-op"
    );
    let surfaces = last_backdrop_surfaces(&world);
    let border = surfaces
        .iter()
        .find(|surface| surface.state == BackdropState::Maximized)
        .expect("maximize presents its border surface");
    assert_eq!(
        border.rect, display,
        "the border layer is the window frame expanded by the ring"
    );
    assert!(
        border.rect.contains_rect(target),
        "the border layer contains the real window frame"
    );
    assert!(
        border.rect.size.width > target.size.width && border.rect.size.height > target.size.height,
        "the real window must not fully cover its border layer: \
         border={:?} window={target:?}",
        border.rect
    );

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&return_frame),
        "exit restores the pre-maximize frame"
    );
}

/// A Space in Maximize covers its own container geometry: the tiled Split
/// Handles, the Slot Drag Handle and the focus band would all draw container
/// rectangles the maximized window no longer shows. The handles are Floating
/// overlay layers, so leaving them in place paints them on top of the
/// maximized window (ADR-0023, ADR-0029).
#[test]
fn maximize_clears_tiled_split_and_slot_controls_and_exit_restores_them() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    host.present_current_interaction();

    assert!(
        interaction.has_split_handles_for(SpaceId(7)),
        "the tiled Space presents Split Handles before Maximize"
    );
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("slot-handle:7:")),
        "the focused tiled Slot presents its Slot Drag Handle before Maximize"
    );

    interaction.calls.borrow_mut().clear();
    interaction.events.borrow_mut().clear();

    let display = host.target_display().unwrap().visible_frame;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(1),
        spool_domain::WindowFact {
            frame: Some(display),
            is_full_screen: true,
        },
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    assert!(
        !interaction.has_split_handles_for(SpaceId(7)),
        "entering Maximize must retract the tiled Split Handles: {:?}",
        interaction.events.borrow()
    );
    assert!(
        interaction
            .calls
            .borrow()
            .iter()
            .filter(|(space, _)| *space == SpaceId(7))
            .all(|(_, count)| *count == 0),
        "no Split Handle placement is presented while maximizing: {:?}",
        interaction.calls.borrow()
    );
    assert!(
        !interaction
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("slot-handle:7:")),
        "no Slot Drag Handle is presented while maximizing: {:?}",
        interaction.events.borrow()
    );
    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .all(|surface| surface.state == BackdropState::Maximized),
        "only the maximized surface is presented while maximizing: {surfaces:?}"
    );

    // The next reconcile derives the same retracted presentation from the
    // still-tiled spine tree; it must not bring the handles back.
    interaction.calls.borrow_mut().clear();
    interaction.events.borrow_mut().clear();
    host.present_visible_space_handles(&[(SpaceId(7), host.target_display().unwrap())]);
    host.present_current_interaction();
    assert!(
        !interaction.has_split_handles_for(SpaceId(7)),
        "a reconcile pass must not re-present the tiled Split Handles: {:?}",
        interaction.events.borrow()
    );
    assert!(
        !interaction
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("slot-handle:7:")),
        "a reconcile pass must not re-present the Slot Drag Handle: {:?}",
        interaction.events.borrow()
    );

    // Exit rebuilds the layout, so the handles come back exactly once from the
    // current chain and profile.
    interaction.calls.borrow_mut().clear();
    interaction.events.borrow_mut().clear();
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    assert!(
        interaction.has_split_handles_for(SpaceId(7)),
        "exit restores the tiled Split Handles: {:?}",
        interaction.events.borrow()
    );
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| { event.starts_with("slot-handle:7:") || event == "slot-handle-hide:7" })
            || interaction
                .calls
                .borrow()
                .iter()
                .any(|(space, _)| *space == SpaceId(7)),
        "exit presents the restored tiled controls for the exited Space"
    );
    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .all(|surface| surface.state != BackdropState::Maximized),
        "exit clears the maximized surface: {surfaces:?}"
    );
}

#[test]
fn maximize_floating_target_returns_to_its_frame_without_touching_layer_order_or_recency() {
    let (mut host, world, _) = host_with_state();
    let floating = live_window(WindowId(3));
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    host.start();
    host.engine.add_floating_window(WindowId(3));
    host.engine.focus_floating_window(WindowId(3));
    world
        .borrow_mut()
        .frames
        .insert(WindowId(3), Rect::new(300.0, 200.0, 400.0, 300.0));
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(3))
        .unwrap()
        .frame = Some(Rect::new(300.0, 200.0, 400.0, 300.0));
    let layer_before = current_view(&host.engine).floating_layer().clone();
    world.borrow_mut().focused_window = Some(WindowId(3));
    let display = host.target_display().unwrap().visible_frame;

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(world.borrow().frames.get(&WindowId(3)), Some(&display));
    assert_eq!(host.engine.focus_owner(), FocusOwner::Floating(WindowId(3)));
    assert_eq!(current_view(&host.engine).floating_layer(), &layer_before);
    assert_eq!(
        current_view(&host.engine).user_floating(),
        &layer_before
            .order()
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
    );

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(3)),
        Some(&Rect::new(300.0, 200.0, 400.0, 300.0)),
        "a normal floating target returns to its pre-maximize frame"
    );
    assert_eq!(host.engine.focus_owner(), FocusOwner::Floating(WindowId(3)));
    assert_eq!(current_view(&host.engine).floating_layer(), &layer_before);
}

#[test]
fn maximize_proxy_target_reveals_writes_then_dismisses_on_the_next_frame() {
    let (mut host, world, events) = {
        let world = TestWorld {
            windows: vec![live_window(WindowId(1))],
            window_limits_availability: spool_domain::WindowLimitsAvailability::Unknown,
            limits: HashMap::from([(
                WindowId(1),
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            )]),
            frames: HashMap::from([(WindowId(1), Rect::new(0.0, 25.0, 640.0, 480.0))]),
            spaces: HashMap::from([(WindowId(1), vec![SpaceId(7)])]),
            space: SpaceId(7),
            reads: 0,
            live_read_ids: Vec::new(),
            limits_reads: 0,
            writes: 0,
            interactive_writes: 0,
            fail_spaces_for: None,
            fail_live_window_for: None,
            fail_live_until_snapshot_ensured: false,
            fail_live_after_write_for: None,
            fail_displays: false,
            fail_displays_for_reads: Cell::new(0),
            fail_windows_for_display: None,
            fail_active_space: false,
            fail_windows: false,
            fail_windows_until_snapshot_ensured: false,
            fail_windows_until_ensure_count: 0,
            cg_inventory_readable: false,
            clamp_frames_to: None,
            reject_writes_for: None,
            reject_activation_for: None,
            vanish_activation_for: None,
            vanish_all_activations: false,
            reject_pointer_writes: false,
            ignore_space_filter_for_display_enumeration: false,
            activated: Vec::new(),
            raised: Vec::new(),
            backdrop: Vec::new(),
            backdrop_spaces: Vec::new(),
            pointer: Point::new(0.0, 0.0),
            hit_test_order: Vec::new(),
            fail_hit_test_order: false,
            displays: Vec::new(),
            focused_window: None,
            fail_focused_window: false,
            focused_now: None,
            fail_focused_now: false,
            latest_focused: None,
            latest_window_facts: HashMap::new(),
            window_move_outcome: WindowSpaceMoveOutcome::Dispatched,
            move_window_limit: None,
            window_move_memberships: None,
            window_move_requests: Vec::new(),
            space_switch_requests: Vec::new(),
            space_switch_modes: Vec::new(),
            space_switch_origins: Vec::new(),
            space_switch_durations_ms: Vec::new(),
            activation_order: Vec::new(),
            switch_space_outcome: SpaceSwitchOutcome::Switched,
            snapshot_pending: false,
            snapshot_prepares: 0,
            snapshot_ensures: 0,
            snapshot_commits: 0,
            pinned_frames: None,
            bounds_reads: 0,
            ax_facts_missing: BTreeSet::new(),
            unlisted_windows: BTreeSet::new(),
            unlocatable_windows: BTreeSet::new(),
            off_space_writes: Vec::new(),
            window_server_frames: HashMap::new(),
            ignore_writes: false,
            control_capabilities: HashMap::new(),
            control_capability_reads: 0,
            minimize_attempts: Vec::new(),
            fullscreen_attempts: Vec::new(),
            reject_presses_for: None,
            closed: Vec::new(),
            events: Rc::new(RefCell::new(Vec::new())),
        };
        let state = Rc::new(RefCell::new(world));
        let standins = RecordingEngineStandIns::default();
        let events = standins.events.clone();
        let host = EngineHost::new(
            LayoutConfig {
                space_padding: spool_domain::LayoutPadding {
                    top: 0.0,
                    bottom: 0.0,
                    left: 0.0,
                    right: 0.0,
                },
                ..LayoutConfig::default()
            },
            EngineHostDependencies {
                desktop: TestDesktop(state.clone()),
                writer: TestWriter(state.clone()),
                diagnostics: TestDiagnostics::default(),
                desktop_diagnostics: TestDiagnostics::default(),
                standin_diagnostics: TestDiagnostics::default(),
                observer: Box::new(TestObserver::default()),
                events: Box::new(FakeSystemEvents::default()),
                pointer: Box::new(FakePointerInput::default()),
                stage_manager: Box::new(FakeStageManager::default()),
                ui: EngineUiPorts::new(
                    Box::new(standins.clone()),
                    Box::new(TestBackdrop(state.clone())),
                    Box::new(TestInteraction),
                ),
                profile_store: crate::profile_store::SlotProfileStore::default(),
            },
        );
        (host, state, events)
    };

    world.borrow_mut().events = events.clone();
    host.start();
    assert!(host.engine.parks_real_window(WindowId(1)));
    let baseline = events.borrow().len();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    let frame_events = events.borrow()[baseline..].to_vec();
    let raise = frame_events
        .iter()
        .position(|event| event == "raise:1")
        .expect("the real target is revealed");
    let write = frame_events
        .iter()
        .position(|event| event == "write:1")
        .expect("the target frame is written");
    assert!(
        raise < write,
        "reveal precedes the frame write: {frame_events:?}"
    );
    assert!(
        !frame_events.iter().any(|event| event == "dismiss:1"),
        "the stand-in is retained until the next frame: {frame_events:?}"
    );
    assert_eq!(world.borrow().frames.get(&WindowId(1)), Some(&display));

    host.apply_current_layout();
    let later = events.borrow().to_vec();
    let dismiss = later
        .iter()
        .position(|event| event == "dismiss:1")
        .expect("the next frame dismisses the stand-in");
    assert!(
        write < dismiss,
        "the dismiss follows the accepted write: {later:?}"
    );

    let exit_baseline = events.borrow().len();
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    let exit_events = events.borrow()[exit_baseline..].to_vec();
    assert!(
        exit_events.iter().any(|event| event == "present:1"),
        "a proxy target returns to its proxy presentation: {exit_events:?}"
    );
    assert!(
        world
            .borrow()
            .frames
            .get(&WindowId(1))
            .is_some_and(|frame| { is_offscreen(*frame, &[Rect::new(0.0, 25.0, 1_000.0, 750.0)]) }),
        "the proxy's real window returns offscreen: {:?}",
        world.borrow().frames.get(&WindowId(1))
    );
}

/// A stand-in covers a proxied window. On Maximize entry the real window is
/// revealed and written, but the cover is deliberately kept for one frame. That
/// dismissal must not wait for another Maximize layout pass: a reconcile can be
/// gated by an unreadable AX snapshot for seconds, leaving the stand-in on top
/// of the maximized window.
#[test]
fn maximize_proxy_target_dismisses_its_cover_on_the_next_tick_without_a_reconcile() {
    let standins = RecordingEngineStandIns::default();
    let events = standins.events.clone();
    let (mut host, world, _) = host_with_state_and_stand_ins(Box::new(standins.clone()));
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(1_500.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.start();
    assert!(
        host.engine.parks_real_window(WindowId(1)),
        "the focused window starts in stand-in state"
    );
    events.borrow_mut().clear();

    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the real window owns the visible frame"
    );
    assert!(
        !events.borrow().iter().any(|event| event == "dismiss:1"),
        "the cover stays for one frame: {:?}",
        events.borrow()
    );

    // The AX snapshot is invalid for this tick, so no reconcile can run.
    world.borrow_mut().snapshot_pending = true;
    host.on_tick();
    assert!(
        events.borrow().iter().any(|event| event == "dismiss:1"),
        "the engine loop dismisses the cover without a reconcile: {:?}",
        events.borrow()
    );
    assert!(
        !standins.presented.borrow().contains_key(&WindowId(1)),
        "the stand-in is gone"
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the real window stays maximized"
    );
}

/// Maximize's own writes invalidate the AX snapshot. The exit cannot wait for
/// the next generation (a full capture outlasts the command), so it resolves
/// every frame from the Window Chain and the constraints Layout Memory already
/// knows, writes them, and proves the visible ones with WindowServer bounds.
/// The parked neighbour must come back inside the same command.
#[test]
fn maximize_exit_restores_parked_neighbours_in_the_same_command_after_snapshot_invalidation() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(
        host.engine.parks_real_window(WindowId(2)),
        "the neighbour is parked"
    );

    let visible_frame = host.target_display().unwrap().visible_frame;
    let (expected_one, expected_two) = {
        let tree = current_view(&host.engine).spine_tree();
        let layouts = tree.compute_layout(visible_frame);
        (
            layouts[&tree.find_leaf(WindowId(1)).unwrap().0],
            layouts[&tree.find_leaf(WindowId(2)).unwrap().0],
        )
    };

    // The Maximize writes invalidated the snapshot the exit used to wait for.
    let ensures_before = world.borrow().snapshot_ensures;
    let bounds_before = world.borrow().bounds_reads;
    let activated_before = world.borrow().activated.len();
    world.borrow_mut().fail_live_until_snapshot_ensured = true;
    world.borrow().events.borrow_mut().clear();
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(2)),
        Some(&expected_two),
        "the parked neighbour comes back inside the exit command"
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&expected_one),
        "the target returns to its slot"
    );
    assert!(
        !host.engine.parks_real_window(WindowId(2)),
        "no neighbour is left parked"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before,
        "the exit must not wait for a new AX generation"
    );
    assert!(
        world.borrow().bounds_reads > bounds_before,
        "the exit proves its writes with WindowServer bounds instead of AX"
    );
    assert!(
        !host.layout_deferred(),
        "a WindowServer-verified exit is not a deferred layout"
    );
    assert_eq!(
        world.borrow().activated.last().copied(),
        Some(WindowId(1)),
        "exit hands focus back to the window that was maximized"
    );
    assert!(
        world.borrow().activated.len() > activated_before,
        "the exit activates the restored target explicitly"
    );
}

/// The exit plan must not place a window it already knows cannot fit its slot.
/// A known minimum larger than the container resolves straight to the parked
/// proxy presentation: one offscreen write behind a cover, never a visible
/// write to the slot followed by a second move.
#[test]
fn maximize_exit_parks_a_constrained_target_without_writing_the_slot_first() {
    let stand_ins = RecordingEngineStandIns::default();
    let (mut host, world, _) =
        host_with_state_components(Box::new(stand_ins.clone()), Box::new(TestInteraction));
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(1_500.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let display = host.target_display().unwrap().visible_frame;
    let slot = {
        let tree = current_view(&host.engine).spine_tree();
        tree.compute_layout(display)[&tree.find_leaf(WindowId(1)).unwrap().0]
    };
    let writes_before = world
        .borrow()
        .events
        .borrow()
        .iter()
        .filter(|event| event.as_str() == "write:1")
        .count();
    stand_ins.presentations.borrow_mut().clear();

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );

    let parked = world.borrow().frames[&WindowId(1)];
    assert!(
        !spool_domain::frame_is_visible(parked, &[display]),
        "the constrained target is parked offscreen: {parked:?}"
    );
    assert!(
        !spool_domain::rectangles_within_tolerance(slot, parked),
        "the target never lands in the slot it cannot fit"
    );
    let writes = world
        .borrow()
        .events
        .borrow()
        .iter()
        .filter(|event| event.as_str() == "write:1")
        .count()
        - writes_before;
    assert_eq!(
        writes, 1,
        "the exit parks the target once instead of placing it and moving it again"
    );
    let presented = stand_ins.presentations.borrow();
    assert!(
        presented
            .iter()
            .any(|(window_id, rect, _)| *window_id == WindowId(1)
                && spool_domain::rectangles_within_tolerance(slot, *rect)),
        "the cover takes the slot the real window cannot occupy"
    );
    assert!(
        host.engine.parks_real_window(WindowId(1)),
        "the parked presentation is recorded in Layout Memory"
    );
}

/// When the WindowServer readback cannot confirm a visible placement, the exit
/// keeps the honest fallback: mark the scheduler dirty and report the deferral
/// so the next reconcile retries. It is not the normal path.
#[test]
fn maximize_exit_marks_the_layout_deferred_when_windowserver_bounds_are_unreadable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    world.borrow_mut().fail_windows = true;
    world.borrow_mut().fail_windows_until_snapshot_ensured = true;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );

    assert!(
        host.layout_deferred(),
        "an unverified exit must report the deferral instead of claiming it landed"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::LayoutFactsUnreadable)),
        "the next reconcile retries the unverified write"
    );
}

/// A WindowServer frame that does not match yet is not a failed exit: the
/// write was accepted and the application applies geometry asynchronously. The
/// exit schedules a retry but must not report a deferred layout.
#[test]
fn maximize_exit_retries_a_mismatched_windowserver_frame_without_reporting_deferred() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    // The application ignores the requested geometry and reports a different
    // frame to the window server.
    world.borrow_mut().clamp_frames_to = Some(Rect::new(0.0, 25.0, 200.0, 200.0));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );

    assert!(
        !host.layout_deferred(),
        "an accepted write whose frame trails must not be reported as deferred"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::LayoutFactsUnreadable)),
        "the next reconcile retries the frame that did not land"
    );
}

/// A Maximize press right after an exit must not depend on a fresh AX focus
/// snapshot: the exit's own writes invalidate it. The engine's Focus Owner
/// still names a managed window, so the chord is consumed and the press enters.
#[test]
fn maximize_press_after_exit_uses_the_engine_focus_when_ax_focus_is_unreadable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );

    // The exit invalidated the AX snapshot the focus read comes from.
    world.borrow_mut().fail_focused_window = true;
    assert!(
        host.hotkey_should_consume(spool_domain::HotkeyAction::Maximize),
        "a stale AX focus read must not hand the chord to the app"
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        },
        "the engine Focus Owner still names the managed target"
    );
}

#[test]
fn maximize_proxy_target_keeps_the_standin_when_the_frame_write_is_refused() {
    let (mut host, world, events) = {
        let world = TestWorld {
            windows: vec![live_window(WindowId(1))],
            window_limits_availability: spool_domain::WindowLimitsAvailability::Unknown,
            limits: HashMap::from([(
                WindowId(1),
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            )]),
            frames: HashMap::from([(WindowId(1), Rect::new(0.0, 25.0, 640.0, 480.0))]),
            spaces: HashMap::from([(WindowId(1), vec![SpaceId(7)])]),
            space: SpaceId(7),
            reads: 0,
            live_read_ids: Vec::new(),
            limits_reads: 0,
            writes: 0,
            interactive_writes: 0,
            fail_spaces_for: None,
            fail_live_window_for: None,
            fail_live_until_snapshot_ensured: false,
            fail_live_after_write_for: None,
            fail_displays: false,
            fail_displays_for_reads: Cell::new(0),
            fail_windows_for_display: None,
            fail_active_space: false,
            fail_windows: false,
            fail_windows_until_snapshot_ensured: false,
            fail_windows_until_ensure_count: 0,
            cg_inventory_readable: false,
            clamp_frames_to: None,
            reject_writes_for: None,
            reject_activation_for: None,
            vanish_activation_for: None,
            vanish_all_activations: false,
            reject_pointer_writes: false,
            ignore_space_filter_for_display_enumeration: false,
            activated: Vec::new(),
            raised: Vec::new(),
            backdrop: Vec::new(),
            backdrop_spaces: Vec::new(),
            pointer: Point::new(0.0, 0.0),
            hit_test_order: Vec::new(),
            fail_hit_test_order: false,
            displays: Vec::new(),
            focused_window: None,
            fail_focused_window: false,
            focused_now: None,
            fail_focused_now: false,
            latest_focused: None,
            latest_window_facts: HashMap::new(),
            window_move_outcome: WindowSpaceMoveOutcome::Dispatched,
            move_window_limit: None,
            window_move_memberships: None,
            window_move_requests: Vec::new(),
            space_switch_requests: Vec::new(),
            space_switch_modes: Vec::new(),
            space_switch_origins: Vec::new(),
            space_switch_durations_ms: Vec::new(),
            activation_order: Vec::new(),
            switch_space_outcome: SpaceSwitchOutcome::Switched,
            snapshot_pending: false,
            snapshot_prepares: 0,
            snapshot_ensures: 0,
            snapshot_commits: 0,
            pinned_frames: None,
            bounds_reads: 0,
            ax_facts_missing: BTreeSet::new(),
            unlisted_windows: BTreeSet::new(),
            unlocatable_windows: BTreeSet::new(),
            off_space_writes: Vec::new(),
            window_server_frames: HashMap::new(),
            ignore_writes: false,
            control_capabilities: HashMap::new(),
            control_capability_reads: 0,
            minimize_attempts: Vec::new(),
            fullscreen_attempts: Vec::new(),
            reject_presses_for: None,
            closed: Vec::new(),
            events: Rc::new(RefCell::new(Vec::new())),
        };
        let state = Rc::new(RefCell::new(world));
        let standins = RecordingEngineStandIns::default();
        let events = standins.events.clone();
        let host = EngineHost::new(
            LayoutConfig {
                space_padding: spool_domain::LayoutPadding {
                    top: 0.0,
                    bottom: 0.0,
                    left: 0.0,
                    right: 0.0,
                },
                ..LayoutConfig::default()
            },
            EngineHostDependencies {
                desktop: TestDesktop(state.clone()),
                writer: TestWriter(state.clone()),
                diagnostics: TestDiagnostics::default(),
                desktop_diagnostics: TestDiagnostics::default(),
                standin_diagnostics: TestDiagnostics::default(),
                observer: Box::new(TestObserver::default()),
                events: Box::new(FakeSystemEvents::default()),
                pointer: Box::new(FakePointerInput::default()),
                stage_manager: Box::new(FakeStageManager::default()),
                ui: EngineUiPorts::new(
                    Box::new(standins.clone()),
                    Box::new(TestBackdrop(state.clone())),
                    Box::new(TestInteraction),
                ),
                profile_store: crate::profile_store::SlotProfileStore::default(),
            },
        );
        (host, state, events)
    };

    world.borrow_mut().events = events.clone();
    host.start();
    assert!(host.engine.parks_real_window(WindowId(1)));
    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    let baseline = events.borrow().len();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    let frame_events = events.borrow()[baseline..].to_vec();
    let _raise = frame_events
        .iter()
        .position(|event| event == "raise:1")
        .expect("the real target is revealed even when the write will fail");
    let _write = frame_events
        .iter()
        .position(|event| event == "write:1")
        .expect("the refused frame write is observed");
    assert!(
        !frame_events.iter().any(|event| event == "dismiss:1"),
        "a refused frame write must keep the stand-in: {frame_events:?}"
    );
}

#[test]
fn maximize_refused_target_is_retried_by_the_next_dirty_reconcile_without_readback_writes() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    let settled_writes_before = world.borrow().writes;

    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_ne!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the refused maximize write must not be recorded as applied"
    );
    assert!(
        host.engine.parks_real_window(WindowId(2)),
        "the rest of the Space still moves to its maximize parking positions"
    );
    let interactive_after_entry = world.borrow().interactive_writes;
    assert_eq!(
        world.borrow().writes,
        settled_writes_before,
        "the failed maximize write remains on the interactive path"
    );

    world.borrow_mut().reject_writes_for = None;
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.on_tick();

    assert_eq!(
        world.borrow().frames.get(&WindowId(1)),
        Some(&display),
        "the dirty reconcile retries the same idempotent maximize target"
    );
    assert!(
        world.borrow().interactive_writes > interactive_after_entry,
        "the retry uses the interactive write path"
    );
    assert_eq!(
        world.borrow().writes,
        settled_writes_before,
        "the retry must not switch to the settled layout/readback path"
    );
}

#[test]
fn maximize_parks_a_new_standard_window_but_leaves_sheets_and_file_panels_visible() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let standard_id = WindowId(31);
    let sheet_id = WindowId(32);
    let panel_id = WindowId(33);
    let dialog_id = WindowId(34);
    let standard_frame = Rect::new(120.0, 140.0, 500.0, 420.0);
    let sheet_frame = Rect::new(260.0, 300.0, 420.0, 220.0);
    let panel_frame = Rect::new(300.0, 240.0, 480.0, 300.0);
    let dialog_frame = Rect::new(280.0, 220.0, 440.0, 260.0);
    for (id, frame) in [
        (standard_id, standard_frame),
        (sheet_id, sheet_frame),
        (panel_id, panel_frame),
        (dialog_id, dialog_frame),
    ] {
        let mut live = live_window(id);
        live.frame = Some(frame);
        world.borrow_mut().windows.push(live);
        world.borrow_mut().spaces.insert(id, vec![SpaceId(7)]);
        world.borrow_mut().frames.insert(id, frame);
    }
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == sheet_id)
        .unwrap()
        .subrole = Some(["AX", "Sheet"].concat());
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == panel_id)
        .unwrap()
        .identifier = Some("save-panel".into());
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == dialog_id)
        .unwrap()
        .subrole = Some(["AX", "Dialog"].concat());
    world.borrow_mut().focused_window = Some(sheet_id);

    host.on_window_fact(WindowFactChange::Appeared(standard_id));
    host.on_window_fact(WindowFactChange::Appeared(sheet_id));
    host.on_window_fact(WindowFactChange::Appeared(panel_id));
    host.on_window_fact(WindowFactChange::Appeared(dialog_id));
    host.on_tick();

    assert!(
        host.engine
            .contains_window_in_space(SpaceId(7), standard_id),
        "a new standard window still joins the managed Space"
    );
    let standard = world.borrow().frames[&standard_id];
    assert!(
        !spool_domain::frame_is_visible(standard, &[display],),
        "a new standard window is parked offscreen: {standard:?}"
    );
    assert_eq!(
        world.borrow().frames[&sheet_id],
        sheet_frame,
        "a sheet keeps its frame"
    );
    assert_eq!(
        world.borrow().frames[&panel_id],
        panel_frame,
        "an open/save panel keeps its frame while Maximize is active"
    );
    assert_eq!(
        world.borrow().frames[&dialog_id],
        dialog_frame,
        "a dialog keeps its frame while Maximize is active"
    );
    assert_eq!(
        host.engine.maximize_target(),
        Some(WindowId(1)),
        "new windows never replace the maximized target"
    );
    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(1)),
        "a new sheet does not steal Focus Owner from the maximized window"
    );
    host.on_window_fact(WindowFactChange::Moved(sheet_id));
    host.on_tick();
    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(1)),
        "a later dirty focus check still keeps the maximized target as Focus Owner"
    );
    let parked_frame = host
        .engine
        .maximize_for_space(SpaceId(7))
        .and_then(|state| state.parked_return_frames.get(&standard_id).copied());
    assert_eq!(
        parked_frame,
        Some(standard_frame),
        "the park records the pre-maximize frame for exit"
    );

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    let layout = current_view(&host.engine)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.engine).spine_tree();
    let Some(node_id) = tree.find_leaf(standard_id).map(|(node_id, _)| node_id) else {
        panic!("the new standard window is in the chain");
    };
    assert_eq!(
        world.borrow().frames.get(&standard_id),
        layout.get(&node_id),
        "exit rebuilds the new window from the current chain"
    );
    assert_eq!(
        world.borrow().frames[&sheet_id],
        sheet_frame,
        "sheets are not moved back because they were never parked"
    );
    assert_eq!(
        world.borrow().frames[&dialog_id],
        dialog_frame,
        "dialogs are not moved back because they were never parked"
    );
    let panel_frame_after_exit = world.borrow().frames[&panel_id];
    assert!(
        spool_domain::frame_is_visible(panel_frame_after_exit, &[display]),
        "the file panel returns to a visible layout slot without an offscreen effect: {panel_frame_after_exit:?}"
    );
    assert!(
        !host.engine.parks_real_window(standard_id) && !host.engine.parks_real_window(panel_id),
        "exit leaves no offscreen park effect on the new windows"
    );
}

#[test]
fn maximize_does_not_park_a_new_window_that_belongs_to_an_invisible_known_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    host.engine.ensure_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let hidden_space_window = WindowId(35);
    let hidden_space_frame = Rect::new(120.0, 140.0, 500.0, 420.0);
    let mut live = live_window(hidden_space_window);
    live.frame = Some(hidden_space_frame);
    world.borrow_mut().windows.push(live);
    world
        .borrow_mut()
        .spaces
        .insert(hidden_space_window, vec![SpaceId(8)]);
    world
        .borrow_mut()
        .frames
        .insert(hidden_space_window, hidden_space_frame);
    let interactive_before = world.borrow().interactive_writes;
    let settled_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(hidden_space_window));
    host.on_tick();

    assert!(
        host.engine
            .contains_window_in_space(SpaceId(8), hidden_space_window),
        "the new window joins its initialized, non-visible Known Space"
    );
    assert!(
        !host
            .engine
            .contains_window_in_space(SpaceId(7), hidden_space_window),
        "the new window is not adopted into the visible Space"
    );
    assert_eq!(
        world.borrow().frames[&hidden_space_window],
        hidden_space_frame,
        "an invisible Space's new window keeps its frame until that Space is visible"
    );
    assert_eq!(
        world.borrow().interactive_writes,
        interactive_before,
        "Maximize does not park a window outside its visible Space"
    );
    assert_eq!(
        world.borrow().writes,
        settled_before,
        "the invisible Space defers layout instead of using the settled path"
    );
    assert_eq!(
        host.engine.maximize_target(),
        Some(WindowId(1)),
        "a hidden-Space window never replaces the maximized target"
    );
}

#[test]
fn maximize_retries_a_refused_new_window_park_without_reading_back() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    let settled_writes_before = world.borrow().writes;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let new_window = WindowId(36);
    let new_frame = Rect::new(120.0, 140.0, 500.0, 420.0);
    let mut live = live_window(new_window);
    live.frame = Some(new_frame);
    world.borrow_mut().windows.push(live);
    world
        .borrow_mut()
        .spaces
        .insert(new_window, vec![SpaceId(7)]);
    world.borrow_mut().frames.insert(new_window, new_frame);
    world.borrow_mut().reject_writes_for = Some(new_window);
    let interactive_before = world.borrow().interactive_writes;

    host.on_window_fact(WindowFactChange::Appeared(new_window));
    host.on_tick();

    assert_eq!(
        world.borrow().frames[&new_window],
        new_frame,
        "a refused park write leaves the new window visible for retry"
    );
    assert_eq!(
        world.borrow().interactive_writes,
        interactive_before + 1,
        "the first failed park uses one interactive write attempt"
    );
    assert_eq!(
        world.borrow().writes,
        settled_writes_before,
        "the failed park does not fall back to the settled readback layout"
    );
    assert!(
        !host.engine.parks_real_window(new_window),
        "a refused write is not recorded as an applied park effect"
    );

    world.borrow_mut().reject_writes_for = None;
    host.on_window_fact(WindowFactChange::Moved(new_window));
    host.on_tick();

    let retried = world.borrow().frames[&new_window];
    assert!(
        !spool_domain::frame_is_visible(retried, &[display]),
        "the next dirty reconcile retries the same offscreen park: {retried:?}"
    );
    assert!(
        world.borrow().interactive_writes > interactive_before + 1,
        "the retry uses the interactive writer"
    );
    assert_eq!(
        world.borrow().writes,
        settled_writes_before,
        "the retry never switches to the settled readback path"
    );
    assert!(
        host.engine.parks_real_window(new_window),
        "the accepted retry records the offscreen park effect"
    );
    assert_eq!(
        host.engine
            .maximize_for_space(SpaceId(7))
            .and_then(|state| state.parked_return_frames.get(&new_window).copied()),
        Some(new_frame),
        "retries keep the original return frame for exit"
    );
}

#[test]
fn maximize_exit_restores_a_parked_window_even_if_its_subrole_later_reads_as_a_dialog() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let window_id = WindowId(37);
    let frame = Rect::new(120.0, 140.0, 500.0, 420.0);
    let mut live = live_window(window_id);
    live.frame = Some(frame);
    world.borrow_mut().windows.push(live);
    world
        .borrow_mut()
        .spaces
        .insert(window_id, vec![SpaceId(7)]);
    world.borrow_mut().frames.insert(window_id, frame);

    host.on_window_fact(WindowFactChange::Appeared(window_id));
    host.on_tick();

    let parked = world.borrow().frames[&window_id];
    assert!(
        !spool_domain::frame_is_visible(parked, &[display]),
        "the standard window is parked while Maximize is active: {parked:?}"
    );
    assert!(
        host.engine.parks_real_window(window_id),
        "the accepted park is recorded in Layout Memory"
    );

    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == window_id)
        .unwrap()
        .subrole = Some(["AX", "Dialog"].concat());

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    let restored = world.borrow().frames[&window_id];
    assert!(
        spool_domain::frame_is_visible(restored, &[display]),
        "exit pulls the already-parked window back even after its subrole changed: {restored:?}"
    );
    assert!(
        !host.engine.parks_real_window(window_id),
        "exit leaves no residual offscreen park effect"
    );
}

/// Two displays side by side, each showing its own Space. Displays and Spaces
/// stay fixed; these tests only move parked frames and the display list around
/// them.
fn hotplug_pair() -> Vec<DisplayInfo> {
    vec![
        DisplayInfo {
            id: DisplayId("main".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![
                SpaceInfo {
                    id: SpaceId(7),
                    kind: SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(8),
                    kind: SpaceType::UserDesktop,
                },
            ]),
            current_space: Some(SpaceId(7)),
            name: "Main".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("second".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            menu_bar_height: 0.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(9),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(9)),
            name: "Second".into(),
            is_active: false,
        },
    ]
}

/// Puts the fixture on the two-display topology and parks window 2 on the
/// secondary display.
///
/// Each display shows its own Space, so startup adopts window 2 into Space 9.
/// Window 2 is then parked by an oversized minimum, exactly the way Maximize
/// parks a neighbour, which leaves it outside the secondary display's
/// bottom-right corner.
fn host_with_a_window_parked_on_the_secondary_display() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = hotplug_pair();
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(2), vec![SpaceId(9)]);
    host.start();
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(9)),
        "the secondary display's window is adopted into its own Known Space"
    );
    park_too_large(WindowId(2), &world);
    let display = world.borrow().displays[1].visible_frame;
    let report = host.engine.apply_layout_in_space(
        SpaceId(9),
        display,
        &host.desktop,
        &host.writer,
        &host.desktop_diagnostics,
        host.standins.as_mut(),
    );
    assert_eq!(report.writes, 1, "the oversized window is parked offscreen");
    assert!(host.engine.parks_real_window(WindowId(2)));
    (host, world, diagnostics)
}

#[test]
fn unplugging_the_display_that_holds_a_parked_window_reanchors_it_to_a_remaining_edge() {
    let (mut host, world, diagnostics) = host_with_a_window_parked_on_the_secondary_display();
    let before = diagnostics.0.borrow().len();
    let parked = world.borrow().frames[&WindowId(2)];
    assert!(
        is_offscreen(parked, &[world.borrow().displays[1].visible_frame]),
        "the fixture parks the window outside the secondary display: {parked:?}"
    );

    // The user unplugs the secondary display. Its Space survives in the engine
    // (Spec §5.4 / Q12) but no display lists it any more, so the owner rule has
    // no answer and the active display has to anchor the parked frame.
    world.borrow_mut().displays.remove(1);
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    let main = world.borrow().displays[0].visible_frame;
    let after = world.borrow().frames[&WindowId(2)];
    assert!(
        is_offscreen(after, &[main]),
        "the re-anchored park frame sits outside the remaining display: {after:?}"
    );
    assert_ne!(
        after, parked,
        "the frame was rewritten, not left on the gone edge"
    );
    assert_eq!(
        after.size, parked.size,
        "re-anchoring keeps the parked size"
    );
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(9)),
        "rescuing a parked window never changes its Known Space"
    );
    assert_eq!(
        world.borrow().spaces[&WindowId(2)],
        vec![SpaceId(9)],
        "the live Space membership is untouched: macOS owns it, not Spool"
    );
    assert!(
        diagnostics.0.borrow().iter().skip(before).all(|event| {
            event.fields.get("window") != Some(&"2".to_string())
                || event.level != spool_domain::DiagnosticLevel::Error
        }),
        "a successful rescue is not diagnosed as a failure: {:?}",
        diagnostics
            .0
            .borrow()
            .iter()
            .skip(before)
            .collect::<Vec<_>>()
    );
}

#[test]
fn the_parked_rescue_leaves_a_user_window_on_the_vanished_display_where_macos_put_it() {
    let (mut host, world, _) = host_with_a_window_parked_on_the_secondary_display();
    world.borrow_mut().displays[1].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(9),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(20),
            kind: SpaceType::UserDesktop,
        },
    ]);
    let user_frame = Rect::new(1200.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        // Back to the primary display's own Space, and the user window lives on
        // a background Space of the secondary display: no display shows it, so
        // Spool never adopts it and no frame write of its own can happen.
        world.displays[0].current_space = Some(SpaceId(7));
        world.space = SpaceId(7);
        world.windows.push(live_window(WindowId(5)));
        world.spaces.insert(WindowId(5), vec![SpaceId(20)]);
        world.frames.insert(WindowId(5), user_frame);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(5))
            .unwrap()
            .frame = Some(user_frame);
    }
    assert!(!host.engine.parks_real_window(WindowId(5)));
    assert_eq!(host.engine.window_space(WindowId(5)), None);

    world.borrow_mut().displays.remove(1);
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert_eq!(
        world.borrow().frames[&WindowId(5)],
        user_frame,
        "the hot-plug rescue must not write a window it did not park (Spec §5.1)"
    );
    assert_eq!(
        world.borrow().spaces[&WindowId(5)],
        vec![SpaceId(20)],
        "the vanished display's window keeps the Space macOS gave it"
    );
    assert_eq!(host.engine.window_space(WindowId(5)), None);
}

#[test]
fn a_parked_window_still_outside_a_current_display_is_not_rewritten() {
    let (mut host, world, _) = host_with_a_window_parked_on_the_secondary_display();
    let parked = world.borrow().frames[&WindowId(2)];
    let writes = world.borrow().writes;

    // The display list changes but the secondary display is still there: the
    // park edge belongs to a live display, so nothing is written.
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert_eq!(
        world.borrow().writes,
        writes,
        "a park frame that still sits outside a current display needs no write"
    );
    assert_eq!(
        world.borrow().frames[&WindowId(2)],
        parked,
        "the parked frame is untouched"
    );
}

#[test]
fn a_refused_parked_rescue_leaves_a_failure_diagnostic_and_keeps_the_old_frame() {
    let (mut host, world, diagnostics) = host_with_a_window_parked_on_the_secondary_display();
    let parked = world.borrow().frames[&WindowId(2)];
    world.borrow_mut().displays.remove(1);
    world.borrow_mut().reject_writes_for = Some(WindowId(2));
    let before = diagnostics.0.borrow().len();

    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert_eq!(
        world.borrow().frames[&WindowId(2)],
        parked,
        "a refused write does not move the window"
    );
    let events = diagnostics.0.borrow();
    let failure = events
        .iter()
        .skip(before)
        .find(|event| event.message == "parked window rescue refused")
        .expect("a rescue that could not be written is not reported as success");
    assert_eq!(failure.level, spool_domain::DiagnosticLevel::Error);
    assert_eq!(
        failure.fields.get("window"),
        Some(&"2".to_string()),
        "the diagnostic names the window that stayed offscreen"
    );
    assert!(
        host.engine.parks_real_window(WindowId(2)),
        "the memory entry keeps the old parked frame so a later change retries it"
    );
}

#[test]
fn a_parked_rescue_that_cannot_read_the_display_inventory_retries_and_reports_once() {
    let (mut host, world, diagnostics) = host_with_a_window_parked_on_the_secondary_display();
    let parked = world.borrow().frames[&WindowId(2)];
    world.borrow_mut().displays.remove(1);
    world.borrow_mut().fail_displays = true;
    let before = diagnostics.0.borrow().len();

    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert_eq!(
        world.borrow().frames[&WindowId(2)],
        parked,
        "an unreadable inventory is not 'nothing to rescue': no guess is written"
    );
    let failures = diagnostics
        .0
        .borrow()
        .iter()
        .skip(before)
        .filter(|event| event.message == "parked rescue deferred")
        .count();
    assert_eq!(failures, 1, "the deferred retry leaves one diagnostic");

    // The next dirty tick retries without a new topology change. A repeated
    // failure inside the same episode does not repeat the line.
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    let failures = diagnostics
        .0
        .borrow()
        .iter()
        .skip(before)
        .filter(|event| event.message == "parked rescue deferred")
        .count();
    assert_eq!(failures, 1, "one episode, one diagnostic");

    world.borrow_mut().fail_displays = false;
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert!(
        is_offscreen(
            world.borrow().frames[&WindowId(2)],
            &[world.borrow().displays[0].visible_frame]
        ),
        "the retried rescue lands the window outside the remaining display"
    );
    assert_ne!(world.borrow().frames[&WindowId(2)], parked);
}

#[test]
fn replugging_a_display_only_rereads_facts_and_restores_nothing() {
    let (mut host, world, _) = host_with_a_window_parked_on_the_secondary_display();
    world.borrow_mut().displays.remove(1);
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    let repaired = world.borrow().frames[&WindowId(2)];

    // The display comes back showing a Space of its own. No Space switch, no
    // focus restore, no frame write and no Space migration: Spool keeps no
    // display→Space or focus memory to restore from (Spec §5.3 / Q10 default A).
    //
    // The display deliberately comes back on Space 21 rather than Space 9: had
    // it shown Space 9, the ordinary layout pass for that Visible Space would
    // park the oversized window again — that is layout convergence, not this
    // rescue, and it would hide what the replug itself does.
    let switches = world.borrow().space_switch_requests.len();
    let activations = world.borrow().activated.len();
    let writes = world.borrow().writes;
    world.borrow_mut().displays = hotplug_pair();
    world.borrow_mut().displays[1].spaces = Some(vec![SpaceInfo {
        id: SpaceId(21),
        kind: SpaceType::UserDesktop,
    }]);
    world.borrow_mut().displays[1].current_space = Some(SpaceId(21));
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert_eq!(
        world.borrow().space_switch_requests.len(),
        switches,
        "a replug does not switch any Space"
    );
    assert_eq!(
        world.borrow().activated.len(),
        activations,
        "a replug does not restore focus"
    );
    assert_eq!(
        world.borrow().writes,
        writes,
        "a replug writes no frame: the parked window stays where the unplug left it"
    );
    assert_eq!(
        world.borrow().frames[&WindowId(2)],
        repaired,
        "the parked frame is not moved back to the display that returned"
    );
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(9)),
        "a replug does not migrate a window between Known Spaces"
    );
}

#[test]
fn a_vanished_space_keeps_its_known_state_and_index_switches_diagnose_the_focus_display() {
    let (mut host, world, diagnostics) = host_with_a_window_parked_on_the_secondary_display();
    let tree_before = host.engine.tree_for_space(SpaceId(9));
    assert!(tree_before.is_some());
    world.borrow_mut().displays.remove(1);
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert_eq!(
        host.engine.tree_for_space(SpaceId(9)),
        tree_before,
        "a Space no display shows keeps its Known Space state for the session (Spec §5.4)"
    );
    let reported = diagnostics.0.borrow().len();
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Index(4)),
        SpaceSwitchCommandOutcome::Failed
    );
    let events = diagnostics.0.borrow();
    let failure = events
        .iter()
        .skip(reported)
        .find(|event| event.message == "Space index out of range")
        .expect("alt+N past the live list is diagnosed, not clamped");
    assert_eq!(
        failure.fields.get("display"),
        Some(&"main".to_string()),
        "the out-of-range index names the focus display it was resolved against"
    );
    assert_eq!(
        failure.fields.get("availableSpaces"),
        Some(&"2".to_string()),
        "the count comes from the live Space list, not the retained Known Spaces"
    );
    assert!(
        world.borrow().space_switch_requests.is_empty(),
        "an out-of-range index switches nothing"
    );
}

#[test]
fn display_change_exits_maximize_before_rebuilding_the_current_chain() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    let changed = DisplayInfo {
        visible_frame: Rect::new(0.0, 25.0, 1_440.0, 875.0),
        frame: Rect::new(0.0, 0.0, 1_440.0, 900.0),
        ..single_display_with_spaces(7, 8)
    };
    world.borrow_mut().displays = vec![changed.clone()];
    host.on_system_event(SystemEvent::DisplaysChanged);
    assert_eq!(
        host.engine.maximize_target(),
        Some(WindowId(1)),
        "the state survives until its reconcile pass begins"
    );

    host.on_tick();
    assert_eq!(host.engine.maximize_target(), None);
    assert!(!host.engine.is_maximizing());
    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .all(|surface| surface.state != BackdropState::Maximized),
        "a display change clears the maximized surface"
    );
    assert!(
        surfaces
            .iter()
            .any(|surface| surface.state == BackdropState::Focus),
        "the focused window returns to its focus surface"
    );
    let layouts = current_view(&host.engine)
        .spine_tree()
        .compute_layout(changed.visible_frame);
    let tree = current_view(&host.engine).spine_tree();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            assert_eq!(
                world.borrow().frames.get(&window),
                Some(&frame),
                "display change rebuilds window {window:?} from the current chain"
            );
        }
    }
    assert!(
        !world
            .borrow()
            .frames
            .values()
            .any(|frame| { frame.origin.x >= 1_000.0 || frame.origin.y >= 900.0 }),
        "no window remains at the old display's offscreen corner"
    );
}

#[test]
fn closing_the_maximized_target_restores_parked_neighbours_and_chain_focus() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    let parked = world.borrow().frames[&WindowId(2)];
    assert!(host.engine.parks_real_window(WindowId(2)));

    world
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(1));
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(host.engine.maximize_target(), None);
    assert_eq!(host.engine.focus_owner(), FocusOwner::Tiling(WindowId(2)));
    assert!(
        last_backdrop_surfaces(&world)
            .iter()
            .all(|surface| surface.state != BackdropState::Maximized),
        "closing the maximized target clears its surface"
    );
    let expected = current_view(&host.engine)
        .spine_tree()
        .compute_layout(Rect::new(0.0, 25.0, 1_000.0, 750.0));
    let node = current_view(&host.engine)
        .spine_tree()
        .find_leaf(WindowId(2))
        .map(|(node_id, _)| node_id)
        .expect("Window 2 remains in the chain");
    assert_eq!(
        world.borrow().frames.get(&WindowId(2)),
        expected.get(&node),
        "the parked neighbour returns to its rebuilt chain slot"
    );
    assert!(
        !host.engine.parks_real_window(WindowId(2)),
        "closing the target leaves no residual offscreen effect for the neighbour"
    );
    assert!(
        spool_domain::frame_is_visible(
            world.borrow().frames[&WindowId(2)],
            &[Rect::new(0.0, 0.0, 1_000.0, 800.0)]
        ),
        "the neighbour is back on screen, not at the old park frame {parked:?}"
    );
}

#[test]
fn graceful_restore_moves_a_window_parked_by_maximize_back_on_screen() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(2)));
    let display = host.target_display().unwrap().visible_frame;

    assert_eq!(host.graceful_restore(), 0);
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "shutdown must pull Maximize's temporarily parked neighbour back on screen: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
}

#[test]
fn daemon_restart_does_not_reuse_maximize_state_and_startup_lays_out_all_windows() {
    let world = Rc::new(RefCell::new(TestWorld {
        windows: vec![live_window(WindowId(1)), live_window(WindowId(2))],
        window_limits_availability: spool_domain::WindowLimitsAvailability::Unknown,
        limits: HashMap::from([
            (WindowId(1), WindowLimits::unconstrained()),
            (WindowId(2), WindowLimits::unconstrained()),
        ]),
        frames: HashMap::new(),
        spaces: HashMap::from([
            (WindowId(1), vec![SpaceId(7)]),
            (WindowId(2), vec![SpaceId(7)]),
        ]),
        space: SpaceId(7),
        reads: 0,
        live_read_ids: Vec::new(),
        limits_reads: 0,
        writes: 0,
        interactive_writes: 0,
        fail_spaces_for: None,
        fail_live_window_for: None,
        fail_live_until_snapshot_ensured: false,
        fail_live_after_write_for: None,
        fail_displays: false,
        fail_displays_for_reads: Cell::new(0),
        fail_windows_for_display: None,
        fail_active_space: false,
        fail_windows: false,
        fail_windows_until_snapshot_ensured: false,
        fail_windows_until_ensure_count: 0,
        cg_inventory_readable: false,
        clamp_frames_to: None,
        reject_writes_for: None,
        reject_activation_for: None,
        vanish_activation_for: None,
        vanish_all_activations: false,
        reject_pointer_writes: false,
        ignore_space_filter_for_display_enumeration: false,
        activated: Vec::new(),
        raised: Vec::new(),
        backdrop: Vec::new(),
        backdrop_spaces: Vec::new(),
        pointer: Point::new(0.0, 0.0),
        hit_test_order: Vec::new(),
        fail_hit_test_order: false,
        displays: Vec::new(),
        focused_window: None,
        fail_focused_window: false,
        focused_now: None,
        fail_focused_now: false,
        latest_focused: None,
        latest_window_facts: HashMap::new(),
        window_move_outcome: WindowSpaceMoveOutcome::Dispatched,
        move_window_limit: None,
        window_move_memberships: None,
        window_move_requests: Vec::new(),
        space_switch_requests: Vec::new(),
        space_switch_modes: Vec::new(),
        space_switch_origins: Vec::new(),
        space_switch_durations_ms: Vec::new(),
        activation_order: Vec::new(),
        switch_space_outcome: SpaceSwitchOutcome::Switched,
        snapshot_pending: false,
        snapshot_prepares: 0,
        snapshot_ensures: 0,
        snapshot_commits: 0,
        pinned_frames: None,
        bounds_reads: 0,
        ax_facts_missing: BTreeSet::new(),
        unlisted_windows: BTreeSet::new(),
        unlocatable_windows: BTreeSet::new(),
        off_space_writes: Vec::new(),
        window_server_frames: HashMap::new(),
        ignore_writes: false,
        control_capabilities: HashMap::new(),
        control_capability_reads: 0,
        minimize_attempts: Vec::new(),
        fullscreen_attempts: Vec::new(),
        reject_presses_for: None,
        closed: Vec::new(),
        events: Rc::new(RefCell::new(Vec::new())),
    }));

    let make_host = || {
        EngineHost::new(
            LayoutConfig::default(),
            EngineHostDependencies {
                desktop: TestDesktop(world.clone()),
                writer: TestWriter(world.clone()),
                diagnostics: TestDiagnostics::default(),
                desktop_diagnostics: TestDiagnostics::default(),
                standin_diagnostics: TestDiagnostics::default(),
                observer: Box::new(TestObserver::default()),
                events: Box::new(FakeSystemEvents::default()),
                pointer: Box::new(FakePointerInput::default()),
                stage_manager: Box::new(FakeStageManager::default()),
                ui: EngineUiPorts::new(
                    Box::new(TestStandIns::default()),
                    Box::new(TestBackdrop(world.clone())),
                    Box::new(TestInteraction),
                ),
                profile_store: crate::profile_store::SlotProfileStore::default(),
            },
        )
    };

    {
        let mut before = make_host();
        before.start();
        world.borrow_mut().focused_window = Some(WindowId(1));
        before.engine.set_focused_window(Some(WindowId(1)));
        assert_eq!(
            before.execute(EngineCommand::Maximize),
            EngineCommandResult::Maximized {
                outcome: spool_domain::MaximizeOutcome::Entered,
            }
        );
    }

    world.borrow_mut().focused_window = None;
    let mut after = make_host();
    after.start();
    assert!(after.engine.maximize_target().is_none());
    assert!(!after.engine.is_maximizing());
    let display = after.target_display().unwrap().visible_frame;
    let layouts = current_view(&after.engine)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&after.engine).spine_tree();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            assert_eq!(
                world.borrow().frames.get(&window),
                Some(&frame),
                "restart rebuilds window {window:?} from the chain"
            );
        }
    }
}

#[test]
fn refused_maximize_exit_restore_is_retried_by_the_next_dirty_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    let parked = world.borrow().frames[&WindowId(2)];

    world.borrow_mut().reject_writes_for = Some(WindowId(2));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    assert!(
        world.borrow().frames.get(&WindowId(2)).is_none_or(
            |frame| !spool_domain::frame_is_visible(
                *frame,
                &[host.target_display().unwrap().visible_frame]
            )
        ),
        "the refused restore leaves the window outside the visible area"
    );
    assert!(
        host.engine.parks_real_window(WindowId(2)),
        "the refused restore retains the recorded offscreen park effect"
    );
    assert!(!host.engine.is_maximizing());

    world.borrow_mut().reject_writes_for = None;
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    host.on_tick();

    let display = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.engine).spine_tree();
    let node = tree
        .find_leaf(WindowId(2))
        .map(|(node_id, _)| node_id)
        .unwrap();
    let expected = tree.compute_layout(display)[&node];
    assert_eq!(
        world.borrow().frames.get(&WindowId(2)),
        Some(&expected),
        "the next dirty reconcile retries the chain target instead of keeping the park"
    );
    assert!(
        world.borrow().frames[&WindowId(2)].origin.y < parked.origin.y,
        "the retry writes a visible chain frame, not the old offscreen frame"
    );
    assert!(!host.engine.parks_real_window(WindowId(2)));
    assert_eq!(host.rescue(), RescueOutcome::new(2, 2, 0, 0));
}

#[test]
fn display_change_ends_maximize_in_every_space_not_only_the_current_one() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(2)));

    {
        let mut world = world.borrow_mut();
        world.space = SpaceId(8);
        world.windows.push(live_window(WindowId(3)));
        world.spaces.insert(WindowId(3), vec![SpaceId(8)]);
        world
            .frames
            .insert(WindowId(3), Rect::new(0.0, 25.0, 900.0, 700.0));
    }
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert!(
        host.engine.maximize_for_space(SpaceId(7)).is_some(),
        "the fixture parks Space 7 before switching away"
    );

    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    assert!(
        host.engine.maximize_for_space(SpaceId(7)).is_none(),
        "a display topology change ends Maximize even when its Space is not current"
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "Space 7's parked neighbour is restored onto the new visible area: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
}

#[test]
fn display_change_exit_retries_after_the_display_inventory_becomes_readable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(2)));

    world.borrow_mut().fail_displays = true;
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert!(
        host.engine.maximize_for_space(SpaceId(7)).is_some(),
        "an unreadable display inventory leaves Maximize state intact for retry"
    );

    world.borrow_mut().fail_displays = false;
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert!(
        host.engine.maximize_for_space(SpaceId(7)).is_none(),
        "the pending topology exit runs once the display inventory is readable"
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "the retried topology exit restores the parked neighbour: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
}

#[test]
fn display_change_without_a_maximize_does_not_cancel_one_entered_later() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();

    // A topology change while nothing is maximizing leaves no lifecycle work
    // behind: there is no Maximize of that moment for the exit to end.
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert!(host.engine.maximizing_spaces().is_empty());

    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    // Maximize activates its target, and later window facts mark the
    // reconcile dirty. Neither tick may apply the older topology change to
    // the Maximize the user entered after it.
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    host.on_window_fact(WindowFactChange::Appeared(WindowId(2)));
    host.on_tick();

    assert_eq!(
        host.engine.maximize_target(),
        Some(WindowId(1)),
        "a display change that predates the Maximize must not end it"
    );
}

#[test]
fn display_change_exit_does_not_touch_a_maximize_entered_after_it() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );

    // The Space was maximizing at the change, so the first dirty tick owns an
    // exit for it.
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert!(
        host.engine.maximize_for_space(SpaceId(7)).is_none(),
        "the topology exit ends the Maximize that existed at trigger time"
    );

    // The user presses Maximize again after the change. This state was never
    // part of the trigger snapshot, so later ticks must leave it alone.
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    host.on_window_fact(WindowFactChange::Appeared(WindowId(2)));
    host.on_tick();

    assert_eq!(
        host.engine
            .maximize_for_space(SpaceId(7))
            .map(|state| state.target),
        Some(WindowId(1)),
        "once the triggered exit ran, a later Maximize in the same Space stays"
    );
}

#[test]
fn display_change_exit_keeps_a_space_whose_display_read_failed() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(2)));

    {
        let mut world = world.borrow_mut();
        world.space = SpaceId(8);
        world.windows.push(live_window(WindowId(3)));
        world.windows.push(live_window(WindowId(4)));
        world.spaces.insert(WindowId(3), vec![SpaceId(8)]);
        world.spaces.insert(WindowId(4), vec![SpaceId(8)]);
        world
            .frames
            .insert(WindowId(3), Rect::new(0.0, 25.0, 500.0, 750.0));
        world
            .frames
            .insert(WindowId(4), Rect::new(500.0, 25.0, 500.0, 750.0));
    }
    host.on_window_fact(WindowFactChange::Appeared(WindowId(3)));
    host.on_window_fact(WindowFactChange::Appeared(WindowId(4)));
    host.on_tick();
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(3));
    host.engine.set_focused_window(Some(WindowId(3)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(4)));
    assert_eq!(
        host.engine.maximizing_spaces(),
        vec![SpaceId(7), SpaceId(8)]
    );

    // Both Spaces owe the topology exit, but the pass reads the display
    // inventory once per Space and the first read fails. Space 7 must stay
    // pending instead of being cleared by Space 8's success.
    host.on_system_event(SystemEvent::DisplaysChanged);
    world.borrow().fail_displays_for_reads.set(1);
    host.on_tick();
    assert!(
        host.engine.maximize_for_space(SpaceId(7)).is_some(),
        "a Space whose display facts were unreadable keeps its exit pending"
    );
    assert!(
        host.engine.maximize_for_space(SpaceId(8)).is_none(),
        "the Space whose display facts were readable still exits"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("maximize lifecycle exit")),
        "the deferred exit is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(4)], &[display]),
        "the readable Space's parked neighbour returns: {:?}",
        world.borrow().frames[&WindowId(4)]
    );

    // The next readable pass retries only the Space that still owes an exit.
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    assert!(
        host.engine.maximize_for_space(SpaceId(7)).is_none(),
        "the retained Space exits once its display facts become readable"
    );
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "the retried exit restores Space 7's parked neighbour: {:?}",
        world.borrow().frames[&WindowId(2)]
    );

    // Both exits are done, so the intent is gone: a Maximize entered now is
    // untouched by later dirty ticks.
    world.borrow_mut().focused_window = Some(WindowId(3));
    host.engine.set_focused_window(Some(WindowId(3)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    host.on_window_fact(WindowFactChange::Appeared(WindowId(4)));
    host.on_tick();
    assert!(
        host.engine.maximize_for_space(SpaceId(8)).is_some(),
        "once every triggered exit ran, later Maximize state is never retired"
    );
}

#[test]
fn toggling_tiling_off_restores_maximize_neighbours_before_dropping_layout_memory() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(2)));
    let display = host.target_display().unwrap().visible_frame;

    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false,
        }
    );
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "tiling off must pull the Maximize neighbour back before Layout Memory is dropped: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
    assert!(!host.engine.is_maximizing());
}

#[test]
fn toggling_tiling_off_exits_maximize_in_background_spaces_too() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(2)));

    {
        let mut world = world.borrow_mut();
        world.space = SpaceId(8);
        world.windows.push(live_window(WindowId(3)));
        world.windows.push(live_window(WindowId(4)));
        world.spaces.insert(WindowId(3), vec![SpaceId(8)]);
        world.spaces.insert(WindowId(4), vec![SpaceId(8)]);
        world
            .frames
            .insert(WindowId(3), Rect::new(0.0, 25.0, 500.0, 750.0));
        world
            .frames
            .insert(WindowId(4), Rect::new(500.0, 25.0, 500.0, 750.0));
    }
    host.on_window_fact(WindowFactChange::Appeared(WindowId(3)));
    host.on_window_fact(WindowFactChange::Appeared(WindowId(4)));
    host.on_tick();
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));

    world.borrow_mut().focused_window = Some(WindowId(3));
    host.engine.set_focused_window(Some(WindowId(3)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(4)));
    assert_eq!(
        host.engine.maximizing_spaces(),
        vec![SpaceId(7), SpaceId(8)]
    );
    let display = host.target_display().unwrap().visible_frame;

    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false,
        }
    );

    assert!(
        host.engine.maximizing_spaces().is_empty(),
        "tiling off ends Maximize in every Known Space before Layout Memory is cleared"
    );
    let view = host.engine.view(SpaceId(7)).unwrap();
    let tree = view.spine_tree();
    let node = tree
        .find_leaf(WindowId(1))
        .map(|(node_id, _)| node_id)
        .unwrap();
    let expected_target_frame = tree.compute_layout(display)[&node];
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        expected_target_frame,
        "the background Space's maximized target returns to its chain layout"
    );
    for parked in [WindowId(2), WindowId(4)] {
        assert!(
            spool_domain::frame_is_visible(world.borrow().frames[&parked], &[display]),
            "{parked:?} must return to the visible area: {:?}",
            world.borrow().frames[&parked]
        );
    }
}

#[test]
fn stage_manager_pause_after_maximize_restores_parked_neighbours_on_resume() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(2)));
    let display = host.target_display().unwrap().visible_frame;

    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    host.on_stage_manager_observation(StageManagerObservation::Enabled(false));
    host.on_tick();

    assert!(host.effective_tiling_enabled());
    assert!(!host.engine.is_maximizing());
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "Stage Manager resume rebuilds the parked neighbour from the chain: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
}

#[test]
fn stage_manager_pause_exits_maximize_in_background_spaces_too() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(2)));

    {
        let mut world = world.borrow_mut();
        world.space = SpaceId(8);
        world.windows.push(live_window(WindowId(3)));
        world.windows.push(live_window(WindowId(4)));
        world.spaces.insert(WindowId(3), vec![SpaceId(8)]);
        world.spaces.insert(WindowId(4), vec![SpaceId(8)]);
        world
            .frames
            .insert(WindowId(3), Rect::new(0.0, 25.0, 500.0, 750.0));
        world
            .frames
            .insert(WindowId(4), Rect::new(500.0, 25.0, 500.0, 750.0));
    }
    host.on_window_fact(WindowFactChange::Appeared(WindowId(3)));
    host.on_window_fact(WindowFactChange::Appeared(WindowId(4)));
    host.on_tick();
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));

    world.borrow_mut().focused_window = Some(WindowId(3));
    host.engine.set_focused_window(Some(WindowId(3)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(4)));
    assert_eq!(
        host.engine.maximizing_spaces(),
        vec![SpaceId(7), SpaceId(8)]
    );

    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    assert!(
        host.engine.maximizing_spaces().is_empty(),
        "Stage Manager pause must exit every Space, not only the current one"
    );

    let display = host.target_display().unwrap().visible_frame;
    host.on_stage_manager_observation(StageManagerObservation::Enabled(false));
    host.on_tick();
    for parked in [WindowId(2), WindowId(4)] {
        assert!(
            spool_domain::frame_is_visible(world.borrow().frames[&parked], &[display]),
            "{parked:?} must be restored before Stage Manager resumes: {:?}",
            world.borrow().frames[&parked]
        );
    }
}

#[test]
fn returning_to_maximized_space_still_restores_its_layout_and_parked_windows() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(2)));

    {
        let mut world = world.borrow_mut();
        world.windows.push(live_window(WindowId(3)));
        world.spaces.insert(WindowId(3), vec![SpaceId(8)]);
        world
            .frames
            .insert(WindowId(3), Rect::new(0.0, 25.0, 900.0, 700.0));
    }
    host.engine.ensure_space(SpaceId(8));
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert!(
        host.engine.maximize_for_space(SpaceId(7)).is_some(),
        "an ordinary Space switch keeps Maximize's transient state"
    );
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Exited,
        }
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "the Space's parked neighbour is restored on explicit exit: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
}

#[test]
fn hiding_the_maximized_target_restores_parked_neighbours() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert!(host.engine.parks_real_window(WindowId(2)));

    {
        let mut world = world.borrow_mut();
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .is_hidden = true;
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .is_on_screen = false;
    }
    host.on_system_event(SystemEvent::ApplicationHidden);
    host.on_tick();

    assert!(host.engine.maximize_for_space(SpaceId(7)).is_none());
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        spool_domain::frame_is_visible(world.borrow().frames[&WindowId(2)], &[display]),
        "hiding the maximized app restores its parked neighbours: {:?}",
        world.borrow().frames[&WindowId(2)]
    );
}

fn layout_truth_snapshot(
    host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
) -> (
    Vec<WindowId>,
    Vec<f64>,
    FocusOwner,
    Vec<WindowId>,
    Vec<WindowId>,
) {
    let view = current_view(&host.engine);
    (
        view.window_chain().window_ids(),
        view.slot_profile().ratios().to_vec(),
        view.focus_owner(),
        view.floating_layer().order().to_vec(),
        view.floating_layer().recency().to_vec(),
    )
}

/// The two-leaf world every Drag to Swap scenario starts from: windows 1 and 2
/// side by side under one horizontal split.
fn drag_tree() -> spool_domain::ContainerNode {
    spool_domain::ContainerNode::split(
        spool_domain::NodeId(3),
        SplitOrientation::Horizontal,
        vec![
            spool_domain::ContainerNode::leaf(spool_domain::NodeId(1), WindowId(1)),
            spool_domain::ContainerNode::leaf(spool_domain::NodeId(2), WindowId(2)),
        ],
        Some(vec![0.5, 0.5]),
    )
}

/// `AXWindows` only lists the active Space's windows, so an application first
/// observed on another Space has no window notifications. A Space change must
/// ask the observer to re-enumerate the tracked applications.
#[test]
fn a_space_change_reregisters_the_observed_applications() {
    let scenario = scripted_scenario(&[1]);
    let observer = scenario.observer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());

    host.on_system_event(SystemEvent::SpaceChanged);

    assert_eq!(
        observer.reregister_count(),
        1,
        "the active Space change is the moment the tracked applications' windows become enumerable"
    );
}

#[test]
fn scripted_desktop_orders_same_round_discoveries_and_focuses_the_last_new_window() {
    let mut host = host_with_scripted_store(
        scripted_scenario(&[3, 1, 2]),
        crate::profile_store::SlotProfileStore::default(),
    );
    host.start();
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(3), WindowId(1), WindowId(2)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
}

#[test]
fn scripted_desktop_inserts_new_windows_after_focus_and_moves_focus_to_each_new_window() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    assert_eq!(host.focused_window_id(), Some(WindowId(1)));

    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));

    assert!(matches!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Prev,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(WindowId(1)),
            ..
        }
    ));
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(3));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(3), WindowId(2)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
}

#[test]
fn scripted_desktop_uses_first_seen_order_not_snapshot_order_when_windows_return_together() {
    let scenario = scripted_scenario(&[1, 2]);
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(2));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(payload_window_ids(&host, "1"), vec![WindowId(1)]);

    desktop.state().borrow_mut().windows =
        vec![scripted_window(3), scripted_window(1), scripted_window(2)];
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3)],
        "window 2's earlier firstSeenSeq outranks window 3 despite snapshot order [3, 2]"
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
}

#[test]
fn scripted_split_handle_release_persists_the_slot_profile() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-drag-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let mut host = host_with_scripted_store(scripted_scenario(&[1, 2]), store.clone());
    host.start();
    assert_eq!(
        host.execute(EngineCommand::ResetSlotProfile),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.engine.view(SpaceId(1)).unwrap().spine_tree();
    let handle = spool_domain::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two windows expose one split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 50.0, start.y),
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 50.0, start.y),
    });
    let loaded = store.load();
    let profile = loaded
        .profiles
        .get(&SpaceId(1))
        .expect("successful handle release writes the profile");
    assert!(profile.ratio(0) > spool_domain::DEFAULT_SLOT_RATIO);
    assert_eq!(
        host.execute(EngineCommand::UndoSlotProfileReset),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::NoResetSnapshot,
        },
        "a successful handle drag invalidates the reset snapshot"
    );
    let persisted = profile.clone();
    drop(host);

    let mut restarted = host_with_scripted_store(
        scripted_scenario(&[1, 2]),
        crate::profile_store::SlotProfileStore::at(&path),
    );
    restarted.start();
    assert_eq!(
        restarted
            .engine
            .current_space_view()
            .unwrap()
            .slot_profile(),
        &persisted,
        "a handle-edited profile must survive daemon restart"
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn layout_ratio_shortcuts_edit_the_focused_split_and_apply_one_layout() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-ratio-shortcut-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let mut host = host_with_scripted_store(scenario, store.clone());
    host.start();
    assert_eq!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::First,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            command: FocusCommand::First,
            owner: FocusOwner::Tiling(WindowId(1)),
            focused_window: Some(WindowId(1)),
            changed: true,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.2,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );

    let writes_before = writer.writes().borrow().len();
    assert_eq!(
        host.execute(EngineCommand::AdjustLayoutRatio(
            spool_domain::LayoutRatioAction::Cycle
        )),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    assert!(
        writer.writes().borrow().len() > writes_before,
        "a ratio shortcut must write the layout it changed"
    );
    let first = store.load().profiles[&SpaceId(1)].ratio(0);
    assert!(
        (first - spool_domain::DEFAULT_RATIO_PRESETS[1]).abs() < 1e-12,
        "0.2 cycles to 1/3, got {first}"
    );

    assert_eq!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Last,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            command: FocusCommand::Last,
            owner: FocusOwner::Tiling(WindowId(3)),
            focused_window: Some(WindowId(3)),
            changed: true,
        }
    );
    assert_eq!(
        host.execute(EngineCommand::AdjustLayoutRatio(
            spool_domain::LayoutRatioAction::Grow
        )),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let inverted = store.load().profiles[&SpaceId(1)].ratio(1);
    assert!(
        (inverted - (spool_domain::DEFAULT_SLOT_RATIO - 0.05)).abs() < 1e-12,
        "growing the last window's share must store the complement, got {inverted}"
    );

    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_ratio_shortcut_without_a_neighbour_is_a_diagnosed_no_op() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-ratio-noop-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1]);
    let writer = scenario.writer.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_store(scenario, store);
    host.start();

    let writes_before = writer.writes().borrow().len();
    assert_eq!(
        host.execute(EngineCommand::AdjustLayoutRatio(
            spool_domain::LayoutRatioAction::Cycle
        )),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::NoRatioNeighbour,
        }
    );
    assert_eq!(writer.writes().borrow().len(), writes_before);
    assert!(diagnostics.events().borrow().iter().any(|event| {
        event.message == "layout ratio shortcut has no target"
            && event.level == spool_domain::DiagnosticLevel::Notice
            && event.fields.get("reason").map(String::as_str) == Some("noRatioNeighbour")
            && event.fields.get("action").map(String::as_str) == Some("cycle")
    }));

    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn scripted_window_minimum_only_constrains_the_frame_and_never_writes_back_profile() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-minimum-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1, 2, 3]);
    scenario.desktop.state().borrow_mut().limits.insert(
        WindowId(1),
        spool_domain::WindowLimits::from_sizes(Some(spool_domain::Size::new(350.0, 100.0)), None),
    );
    let writer = scenario.writer.clone();
    let mut host = host_with_scripted_store(scenario, store.clone());
    host.start();

    let writes_before = writer.writes().borrow().len();
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.25,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let constrained_frame = writer.writes().borrow()[writes_before..]
        .iter()
        .rev()
        .find(|write| {
            write.window_id == WindowId(1) && write.kind == spool_testkit::ScriptedWriteKind::Place
        })
        .and_then(|write| write.frame)
        .expect("minimum-constrained layout places the real window");
    assert!((constrained_frame.size.width - 350.0).abs() < 1e-9);
    assert_eq!(
        store.load().profiles[&SpaceId(1)].ratios(),
        &[0.25, spool_domain::DEFAULT_SLOT_RATIO]
    );

    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.engine.view(SpaceId(1)).unwrap().spine_tree();
    let handle = spool_domain::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("three windows expose a split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 50.0, start.y),
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 50.0, start.y),
    });

    let edited = store.load().profiles[&SpaceId(1)].ratio(0);
    assert!((edited - (0.25 + 50.0 / visible.size.width)).abs() < 1e-9);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// The center of the first Split Handle of the scripted Space's current tree.
fn scripted_first_handle_point(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
) -> Point {
    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.engine.view(SpaceId(1)).unwrap().spine_tree();
    let handle = spool_domain::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("the scripted Space exposes a split handle");
    Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    )
}

/// The last frame a `Place` write gave a window up to `end` (exclusive).
fn last_place_frame(
    writes: &[spool_testkit::ScriptedWrite],
    window_id: WindowId,
    end: usize,
) -> Rect {
    writes[..end]
        .iter()
        .rev()
        .find(|write| {
            write.window_id == window_id && write.kind == spool_testkit::ScriptedWriteKind::Place
        })
        .and_then(|write| write.frame)
        .expect("the layout wrote the window's frame")
}

/// The drag-follow minimal loop (ADR-0040): MouseDown covers the cascade
/// windows with stand-ins at their current frames and arms the resize-parking
/// suppression, every merged pointer tick presents each covered window
/// exactly once at the preview traversal's rect with zero writer calls, and
/// MouseUp lands exactly once — writing the real frames under the covers and
/// withdrawing them afterwards (ADR-0021), with the linkage resumed.
#[test]
fn split_handle_drag_follows_through_standins_without_writing_until_the_landing() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_store_and_standins(
        scenario,
        crate::profile_store::SlotProfileStore::default(),
        Box::new(standins.clone()),
    );
    host.start();
    let start = scripted_first_handle_point(&host);
    let writes_at_start = writer.writes().borrow().len();
    let presentations = || standins.presentations.borrow().clone();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });

    let at_mouse_down = presentations();
    assert_eq!(
        at_mouse_down
            .iter()
            .map(|presentation| presentation.0)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([WindowId(1), WindowId(2)]),
        "MouseDown presents exactly the cascade set: both leaves under the dragged Split"
    );
    assert_eq!(
        at_mouse_down.len(),
        2,
        "each cascade window is presented once: {at_mouse_down:?}"
    );
    for presentation in &at_mouse_down {
        let frame = last_place_frame(&writer.writes().borrow(), presentation.0, writes_at_start);
        assert_eq!(
            presentation.1, frame,
            "the cover sits on the window's current frame"
        );
        assert_eq!(
            presentation.2,
            StandInContent::Snapshot(None),
            "content is the glass+badge fallback until the refresh loop delivers the screenshot"
        );
    }
    assert_eq!(
        standins.resize_parking_suppressed.borrow().as_slice(),
        &[BTreeSet::from([WindowId(1), WindowId(2)])],
        "the aspect-drift parking linkage is suppressed for the covered windows"
    );

    for tick in 1..=3u32 {
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point: Point::new(start.x + 10.0 * tick as f64, start.y),
        });
        assert_eq!(
            writer.writes().borrow().len(),
            writes_at_start,
            "tick {tick} writes no real window"
        );
        assert_eq!(
            presentations().len(),
            2 + 2 * tick as usize,
            "tick {tick} presents each covered window exactly once"
        );
    }

    let mut preview_rects = BTreeMap::new();
    for (window_id, rect, _content) in presentations() {
        preview_rects.insert(window_id, rect);
    }

    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 30.0, start.y),
    });

    let landing_writes = writer.writes().borrow().len() - writes_at_start;
    assert_eq!(
        landing_writes, 2,
        "the landing writes each real window exactly once (one interactive layout)"
    );
    for (window_id, preview_rect) in preview_rects {
        let landing = writer.writes().borrow()[writes_at_start..]
            .iter()
            .rev()
            .find(|write| {
                write.window_id == window_id
                    && write.kind == spool_testkit::ScriptedWriteKind::Place
            })
            .cloned()
            .expect("the landing writes each covered window");
        assert_eq!(
            landing.frame,
            Some(preview_rect),
            "the landing frame equals the last preview rect: no second jump"
        );
    }
    assert!(
        standins.presented_windows().is_empty(),
        "every cover is withdrawn after the landing succeeded"
    );
    assert_eq!(
        standins.resize_parking_suppressed.borrow().last(),
        Some(&BTreeSet::new()),
        "the parking linkage resumes once the gesture ends"
    );
}

/// 票 06: the handle pill tracks the cursor tick for tick — including the
/// sub-threshold ticks the per-tick delta floor used to discard, so a slow
/// drag never leaves the handle behind. A merged batch (the engine loop
/// coalesces contiguous motion to its last point) lands on the same geometry
/// as the equivalent series of single-event ticks.
#[test]
fn split_handle_drag_tracks_the_cursor_through_sub_threshold_and_merged_ticks() {
    let scenario = scripted_scenario(&[1, 2]);
    let placements = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        placements: placements.clone(),
        ..Default::default()
    };
    let mut host = host_with_scripted_store_standins_and_interaction(
        scenario,
        crate::profile_store::SlotProfileStore::default(),
        Box::new(TestStandIns::default()),
        Box::new(interaction),
    );
    host.start();
    let start = scripted_first_handle_point(&host);
    placements.borrow_mut().clear();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });

    fn pill_center_x(placements: &[(SpaceId, Vec<spool_domain::SplitHandlePlacement>)]) -> f64 {
        let (space, set) = placements
            .last()
            .expect("the tick published handle geometry");
        assert_eq!(*space, SpaceId(1));
        let handle = set
            .first()
            .expect("the scripted Space exposes the dragged split handle");
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0
    }

    // The scripted visible frame is 1440pt wide, so 1pt per tick sits far
    // below the old `0.001 × 1440 = 1.44pt` per-tick floor.
    for tick in 1..=30u32 {
        let point = Point::new(start.x + f64::from(tick), start.y);
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point,
        });
        let center_x = pill_center_x(&placements.borrow());
        assert!(
            (center_x - point.x).abs() < 1e-6,
            "tick {tick}: the pill center tracks the cursor, {center_x} vs {}",
            point.x
        );
    }

    let merged = Point::new(start.x + 40.0, start.y);
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: merged,
    });
    let center_x = pill_center_x(&placements.borrow());
    assert!(
        (center_x - merged.x).abs() < 1e-6,
        "a merged batch lands the pill on the same projection: {center_x} vs {}",
        merged.x
    );
}

/// Cancel (Space leave, display change, app termination route through the same
/// path) withdraws the gesture's covers with zero writer calls and keeps the
/// dragged ratio preview (ADR-0022: no rollback).
#[test]
fn a_canceled_split_handle_drag_withdraws_its_covers_without_writing() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-drag-cancel-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let standins = RecordingEngineStandIns::default();
    let mut host =
        host_with_scripted_store_and_standins(scenario, store.clone(), Box::new(standins.clone()));
    host.start();
    let start = scripted_first_handle_point(&host);
    let writes_at_start = writer.writes().borrow().len();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 10.0, start.y),
    });
    host.cancel_pointer_interactions_not_visible(&BTreeSet::new());

    assert_eq!(
        writer.writes().borrow().len(),
        writes_at_start,
        "the whole cancel path writes no real window"
    );
    assert!(
        standins.presented_windows().is_empty(),
        "the gesture's covers are all dismissed"
    );
    assert_eq!(
        standins.resize_parking_suppressed.borrow().last(),
        Some(&BTreeSet::new()),
        "the parking linkage resumes after the cancel"
    );
    let ratio = store
        .load()
        .profiles
        .get(&SpaceId(1))
        .expect("the cancel persists the dragged profile")
        .ratio(0);
    assert!(
        ratio > spool_domain::DEFAULT_SLOT_RATIO,
        "the ratio preview is not rolled back (ADR-0022): {ratio}"
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// A window that already shows a stand-in keeps it: the gesture reuses the
/// cover instead of rebuilding it, updates its rect per tick, and restores
/// the pre-drag rect on cancel.
#[test]
fn a_split_handle_drag_reuses_a_preexisting_cover_and_restores_it_on_cancel() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_store_and_standins(
        scenario,
        crate::profile_store::SlotProfileStore::default(),
        Box::new(standins.clone()),
    );
    host.start();
    let start = scripted_first_handle_point(&host);
    let pre_rect = Rect::new(400.0, 25.0, 300.0, 500.0);
    let mut standins = standins;
    standins.present(WindowId(2), pre_rect, StandInContent::Snapshot(None));
    let writes_at_start = writer.writes().borrow().len();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    assert_eq!(
        standins
            .events
            .borrow()
            .iter()
            .filter(|event| event.as_str() == "present:2")
            .count(),
        1,
        "MouseDown reuses the pre-existing cover instead of creating a second one"
    );
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 10.0, start.y),
    });
    let followed = standins
        .presentations
        .borrow()
        .iter()
        .rev()
        .find(|presentation| presentation.0 == WindowId(2))
        .cloned()
        .expect("the tick updates the reused cover");
    assert_ne!(
        followed.1, pre_rect,
        "the reused cover follows the preview rect during the drag"
    );
    assert_eq!(
        standins.resize_parking_suppressed.borrow().last(),
        Some(&BTreeSet::from([WindowId(1), WindowId(2)])),
        "the reused cover's window is in the suppression set too"
    );

    host.cancel_pointer_interactions_not_visible(&BTreeSet::new());

    assert_eq!(
        writer.writes().borrow().len(),
        writes_at_start,
        "the cancel path writes no real window"
    );
    assert!(
        !standins.presented_windows().contains(&WindowId(1)),
        "the cover the gesture created is dismissed"
    );
    let restored = standins
        .presentations
        .borrow()
        .iter()
        .rev()
        .find(|presentation| presentation.0 == WindowId(2))
        .cloned()
        .expect("the reused cover is restored");
    assert_eq!(
        restored.1, pre_rect,
        "the reused cover goes back to its pre-drag rect"
    );
}

/// A landing write the application refuses leaves the cover standing on the
/// preview rect (ADR-0021; open question 3: the cover stays until reconcile
/// converges) while the successfully written windows' covers are withdrawn.
#[test]
fn a_refused_landing_write_keeps_the_drag_cover_for_reconcile() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_store_and_standins(
        scenario,
        crate::profile_store::SlotProfileStore::default(),
        Box::new(standins.clone()),
    );
    host.start();
    let start = scripted_first_handle_point(&host);

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 10.0, start.y),
    });
    writer.reject_window(WindowId(1));
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 10.0, start.y),
    });

    assert_eq!(
        standins.presented_windows(),
        vec![WindowId(1)],
        "the refused window keeps its cover; the written window's cover is withdrawn"
    );
    assert!(
        diagnostics
            .events()
            .borrow()
            .iter()
            .any(|event| event.message == "window write refused"),
        "the refusal is visible, never silent"
    );
}

/// A restore write the application refuses leaves the reused proxy cover
/// standing on the preview rect (ADR-0021 / follow-resize ticket 03: the
/// stand-in is the only covering surface until a later pass converges) while
/// the successfully landed sibling's cover is withdrawn, and the refusal is
/// visible in the diagnostics.
#[test]
fn a_refused_restore_keeps_the_preexisting_proxy_cover() {
    let scenario = scripted_scenario(&[1, 2]);
    let state = scenario.desktop.state();
    state.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(1200.0),
            min_height: Some(100.0),
            ..WindowLimits::unconstrained()
        },
    );
    state.borrow_mut().limits.insert(
        WindowId(2),
        WindowLimits {
            min_width: Some(300.0),
            min_height: Some(100.0),
            ..WindowLimits::unconstrained()
        },
    );
    drop(state);
    let writer = scenario.writer.clone();
    let standins = RecordingEngineStandIns::default();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_store_and_standins(
        scenario,
        crate::profile_store::SlotProfileStore::default(),
        Box::new(standins.clone()),
    );
    host.start();
    let start = scripted_first_handle_point(&host);

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 580.0, start.y),
    });
    writer.reject_window(WindowId(1));
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 580.0, start.y),
    });

    assert_eq!(
        standins.presented_windows(),
        vec![WindowId(1), WindowId(2)],
        "the refused restore keeps its cover; the sibling landed into the proxy state"
    );
    assert!(
        !standins
            .events
            .borrow()
            .iter()
            .any(|event| event.as_str() == "dismiss:1"),
        "a refused restore never dismisses the pre-existing cover"
    );
    assert!(
        diagnostics
            .events()
            .borrow()
            .iter()
            .any(|event| event.message == "window write refused"),
        "the refusal is visible, never silent"
    );
}

/// The pre-drag proxy crossing (follow-resize ticket 03): a window that
/// already rests in the Snapshot Proxy state keeps its stand-in through the
/// whole gesture — no rebuild, no destroy (ADR-0024 never enters), no
/// duplicate presentation at MouseDown — and the reused cover follows the
/// preview rect tick by tick, crossing back out of the proxy state mid-drag.
/// MouseUp writes the real window exactly once at the last preview rect and
/// only then dismisses the reused cover (ADR-0021), while the sibling that
/// crossed into the proxy state keeps its cover over the parked real window.
#[test]
fn a_preexisting_proxy_standin_follows_the_drag_out_and_lands_back_as_a_real_window() {
    let scenario = scripted_scenario(&[1, 2]);
    let state = scenario.desktop.state();
    state.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(1200.0),
            min_height: Some(100.0),
            ..WindowLimits::unconstrained()
        },
    );
    state.borrow_mut().limits.insert(
        WindowId(2),
        WindowLimits {
            min_width: Some(300.0),
            min_height: Some(100.0),
            ..WindowLimits::unconstrained()
        },
    );
    drop(state);
    let writer = scenario.writer.clone();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_store_and_standins(
        scenario,
        crate::profile_store::SlotProfileStore::default(),
        Box::new(standins.clone()),
    );
    host.start();
    assert_eq!(
        standins.events.borrow().as_slice(),
        ["present:1"],
        "the settled start pass parked window 1 under its proxy cover"
    );
    let start = scripted_first_handle_point(&host);
    let writes_at_start = writer.writes().borrow().len();
    let presentations_at_start = standins.presentations.borrow().len();
    let last_presentation_to = |standins: &RecordingEngineStandIns, window_id: WindowId| {
        standins
            .presentations
            .borrow()
            .iter()
            .rev()
            .find(|presentation| presentation.0 == window_id)
            .map(|presentation| presentation.1)
    };

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    assert_eq!(
        standins.events.borrow().as_slice(),
        ["present:1", "present:2"],
        "MouseDown reuses window 1's proxy stand-in and only covers window 2"
    );
    assert_eq!(
        standins.presentations.borrow().len(),
        presentations_at_start + 1,
        "no duplicate presentation for the reused cover"
    );
    assert_eq!(
        standins.resize_parking_suppressed.borrow().last(),
        Some(&BTreeSet::from([WindowId(1), WindowId(2)]))
    );

    // Tick 1: window 1's container is still under its minimum, so the reused
    // cover follows the preview's proxy rect.
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 20.0, start.y),
    });
    assert_eq!(
        writer.writes().borrow().len(),
        writes_at_start,
        "the tick writes no real window"
    );
    let visible = host.target_display().unwrap().visible_frame;
    let preview_effect_of =
        |host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
         window_id: WindowId| {
            let view = host.engine.view(SpaceId(1)).unwrap();
            let tree = view.spine_tree();
            let policy = spool_domain::OnScreenTransitionPolicy::new(visible, &tree.config);
            spool_domain::preview_interactive_layout(&tree, visible, view.layout_memory(), &policy)
                .entries
                .into_iter()
                .find(|entry| entry.window_id == window_id)
                .map(|entry| entry.effect)
                .expect("the window stays in the tree")
        };
    let spool_domain::LayoutEffect::SnapshotProxy {
        proxy_rect: first_proxy_rect,
        ..
    } = preview_effect_of(&host, WindowId(1))
    else {
        panic!("window 1 must still preview as a proxy on the first tick");
    };
    assert_eq!(
        last_presentation_to(&standins, WindowId(1)),
        Some(first_proxy_rect),
        "the reused cover follows the preview proxy rect"
    );

    // Tick 2: window 1's container crosses back over its minimum, so the same
    // traversal previews a restoring place; the sibling crosses into the
    // proxy state the same way.
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 580.0, start.y),
    });
    assert_eq!(
        writer.writes().borrow().len(),
        writes_at_start,
        "crossing the proxy boundary in either direction writes no real window"
    );
    assert!(
        !standins
            .events
            .borrow()
            .iter()
            .any(|event| event.as_str() == "dismiss:1"),
        "the reused cover is never destroyed mid-gesture"
    );
    let spool_domain::LayoutEffect::PlaceRealWindow(place_frame) =
        preview_effect_of(&host, WindowId(1))
    else {
        panic!("window 1 must preview a restoring place after crossing out");
    };
    let spool_domain::LayoutEffect::SnapshotProxy { offscreen_rect, .. } =
        preview_effect_of(&host, WindowId(2))
    else {
        panic!("the crushed sibling must preview as a proxy");
    };
    assert_eq!(
        last_presentation_to(&standins, WindowId(1)),
        Some(place_frame),
        "the reused cover follows the preview's restoring place"
    );

    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 580.0, start.y),
    });

    let landing_writes: Vec<_> = writer.writes().borrow()[writes_at_start..].to_vec();
    let restores = landing_writes
        .iter()
        .filter(|write| write.window_id == WindowId(1))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        restores.len(),
        1,
        "the landing restores window 1's real window exactly once: {restores:?}"
    );
    assert_eq!(
        restores[0].frame,
        Some(place_frame),
        "the real window lands exactly on the last preview rect: no second jump"
    );
    let parks = landing_writes
        .iter()
        .filter(|write| write.window_id == WindowId(2))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        parks.len(),
        1,
        "the landing parks the crushed sibling exactly once: {parks:?}"
    );
    assert_eq!(
        parks[0].frame,
        Some(offscreen_rect),
        "the sibling's park target is the previewed offscreen rect"
    );
    assert_eq!(
        standins.presented_windows(),
        vec![WindowId(2)],
        "the restored window's cover is dismissed; the sibling keeps its cover"
    );
    assert_eq!(
        standins.resize_parking_suppressed.borrow().last(),
        Some(&BTreeSet::new()),
        "the parking linkage resumes once the gesture ends"
    );
}

/// The drag tick crossing into the proxy state must preview exactly what the
/// landing parks (follow-resize ticket 03): each tick presents the shared
/// traversal's proxy rect with zero real-window writes, and MouseUp parks the
/// real window at the previewed offscreen target while the cover stays on the
/// previewed proxy rect — no jump, no rebuild — and the parking linkage
/// resumes with the refreshed snapshot registration.
#[test]
fn a_drag_tick_crossing_into_a_proxy_previews_the_proxy_the_landing_parks() {
    let scenario = scripted_scenario(&[1, 2]);
    let state = scenario.desktop.state();
    state.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(800.0),
            min_height: Some(100.0),
            ..WindowLimits::unconstrained()
        },
    );
    drop(state);
    let writer = scenario.writer.clone();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_store_and_standins(
        scenario,
        crate::profile_store::SlotProfileStore::default(),
        Box::new(standins.clone()),
    );
    host.start();
    let start = scripted_first_handle_point(&host);
    let writes_at_start = writer.writes().borrow().len();
    let last_presentation_to = |standins: &RecordingEngineStandIns, window_id: WindowId| {
        standins
            .presentations
            .borrow()
            .iter()
            .rev()
            .find(|presentation| presentation.0 == window_id)
            .map(|presentation| presentation.1)
    };

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    assert_eq!(
        standins.events.borrow().as_slice(),
        ["present:1", "present:2"],
        "MouseDown covers the cascade once each, before the drag gate opens"
    );

    // Tick 1: the container crosses under the minimum, so the traversal
    // previews the proxy state and the cover follows its rect.
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x - 160.0, start.y),
    });
    assert_eq!(
        writer.writes().borrow().len(),
        writes_at_start,
        "crossing into the proxy state writes no real window"
    );
    let visible = host.target_display().unwrap().visible_frame;
    let preview_effect_of =
        |host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
         window_id: WindowId| {
            let view = host.engine.view(SpaceId(1)).unwrap();
            let tree = view.spine_tree();
            let policy = spool_domain::OnScreenTransitionPolicy::new(visible, &tree.config);
            spool_domain::preview_interactive_layout(&tree, visible, view.layout_memory(), &policy)
                .entries
                .into_iter()
                .find(|entry| entry.window_id == window_id)
                .map(|entry| entry.effect)
                .expect("the window stays in the tree")
        };
    let spool_domain::LayoutEffect::SnapshotProxy {
        proxy_rect: first_proxy_rect,
        ..
    } = preview_effect_of(&host, WindowId(1))
    else {
        panic!("window 1 must preview as a proxy after the tick");
    };
    assert_eq!(
        last_presentation_to(&standins, WindowId(1)),
        Some(first_proxy_rect),
        "the cover follows the preview's proxy rect"
    );

    // Tick 2: still under the minimum; the proxy rect keeps following.
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x - 200.0, start.y),
    });
    let spool_domain::LayoutEffect::SnapshotProxy {
        proxy_rect: second_proxy_rect,
        offscreen_rect,
        best_capture_size,
        ..
    } = preview_effect_of(&host, WindowId(1))
    else {
        panic!("window 1 must still preview as a proxy");
    };
    assert_ne!(
        second_proxy_rect, first_proxy_rect,
        "the preview keeps following the shrunken container"
    );
    assert_eq!(
        last_presentation_to(&standins, WindowId(1)),
        Some(second_proxy_rect)
    );
    assert_eq!(
        writer.writes().borrow().len(),
        writes_at_start,
        "still zero real-window writes"
    );

    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x - 200.0, start.y),
    });

    let landing_writes: Vec<_> = writer.writes().borrow()[writes_at_start..].to_vec();
    let parks = landing_writes
        .iter()
        .filter(|write| write.window_id == WindowId(1))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        parks.len(),
        1,
        "the landing parks the real window exactly once (one interactive pass): {parks:?}"
    );
    assert_eq!(
        parks[0].frame,
        Some(offscreen_rect),
        "the park target is the preview's offscreen rect"
    );
    assert!(
        landing_writes
            .iter()
            .any(|write| write.window_id == WindowId(2)),
        "the sibling landed as a real window under its withdrawn cover"
    );
    assert_eq!(
        last_presentation_to(&standins, WindowId(1)),
        Some(second_proxy_rect),
        "the cover lands on the same proxy rect the last tick showed: no jump"
    );
    assert_eq!(
        standins.presented_windows(),
        vec![WindowId(1)],
        "the still-proxy container keeps its cover; the sibling's cover is withdrawn"
    );
    assert_eq!(
        standins
            .targets
            .borrow()
            .get(&WindowId(1))
            .map(|target| target.best_capture_size),
        Some(best_capture_size),
        "the landing re-registered the snapshot target the preview derived"
    );
    assert_eq!(
        standins.resize_parking_suppressed.borrow().last(),
        Some(&BTreeSet::new()),
        "the parking linkage resumes once the gesture ends"
    );
}

/// The min-container clamp binds the drag ticks and the landing identically
/// (follow-resize ticket 03, owner ruling 2026-11-28): saturating the clamp
/// freezes the previewed stand-in rect at the legal floor instead of shrinking
/// it further, and the landing writes exactly that rect — the stand-in never
/// shows an illegal size and never jumps on release. The dragged window's
/// small known minimum keeps it Normal at the floor; the unconstrained
/// sibling proves an unconstrained window's real frame also stays legal (no
/// zero-width write) because the clamp, not the limits, holds the floor.
#[test]
fn a_clamped_drag_previews_the_rect_the_landing_writes() {
    let scenario = scripted_scenario(&[1, 2]);
    let clamp_state = scenario.desktop.state();
    clamp_state.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(60.0),
            min_height: Some(60.0),
            ..WindowLimits::unconstrained()
        },
    );
    drop(clamp_state);
    let writer = scenario.writer.clone();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_store_and_standins(
        scenario,
        crate::profile_store::SlotProfileStore::default(),
        Box::new(standins.clone()),
    );
    host.start();
    let start = scripted_first_handle_point(&host);
    let writes_at_start = writer.writes().borrow().len();
    let last_presentation_to = |standins: &RecordingEngineStandIns, window_id: WindowId| {
        standins
            .presentations
            .borrow()
            .iter()
            .rev()
            .find(|presentation| presentation.0 == window_id)
            .map(|presentation| presentation.1)
    };

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });

    // One tick far past the clamp, then two more that cannot shrink it any
    // further: the clamp must freeze the previewed rect.
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x - 1200.0, start.y),
    });
    let clamped_rect = last_presentation_to(&standins, WindowId(1))
        .expect("the clamp tick follows the clamped container");
    assert!(
        clamped_rect.size.width >= 80.0 - 12.0 - 1e-9,
        "the stand-in never shows a size below the min-container clamp floor: {clamped_rect:?}"
    );
    let unconstrained_rect = last_presentation_to(&standins, WindowId(2))
        .expect("the unconstrained sibling follows its container");
    assert!(
        unconstrained_rect.size.width >= 80.0 - 12.0 - 1e-9,
        "the clamp also holds the floor for a window with no known limits: {unconstrained_rect:?}"
    );
    for tick in 1..=2u32 {
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point: Point::new(start.x - 1200.0 - 200.0 * tick as f64, start.y),
        });
        assert_eq!(
            writer.writes().borrow().len(),
            writes_at_start,
            "tick {tick} past the clamp writes no real window"
        );
        assert_eq!(
            last_presentation_to(&standins, WindowId(1)),
            Some(clamped_rect),
            "the clamp freezes the previewed rect; it never shrinks below the legal floor"
        );
    }

    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x - 1600.0, start.y),
    });

    let landing_place = writer.writes().borrow()[writes_at_start..]
        .iter()
        .filter(|write| {
            write.window_id == WindowId(1) && write.kind == spool_testkit::ScriptedWriteKind::Place
        })
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        landing_place.len(),
        1,
        "the landing writes the clamped window exactly once"
    );
    assert_eq!(
        landing_place[0].frame,
        Some(clamped_rect),
        "the landing writes exactly the clamped preview rect: no second jump"
    );
    assert!(
        standins.presented_windows().is_empty(),
        "both windows landed as real windows, so both covers are withdrawn"
    );
}

#[test]
fn clamped_handle_drag_does_not_rewrite_an_unchanged_profile() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-clamped-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let mut host = host_with_scripted_store(scripted_scenario(&[1, 2]), store);
    host.start();
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.999,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let sentinel = br#"{ "spaces": { "1": [0.999] } }"#;
    std::fs::write(&path, sentinel).unwrap();

    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.engine.view(SpaceId(1)).unwrap().spine_tree();
    let handle = spool_domain::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two windows expose a split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 50.0, start.y),
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 50.0, start.y),
    });

    assert_eq!(std::fs::read(&path).unwrap(), sentinel);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn canceled_handle_gesture_persists_the_ratio_it_already_changed() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-cancel-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let mut host = host_with_scripted_store(scripted_scenario(&[1, 2]), store.clone());
    host.start();
    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.engine.view(SpaceId(1)).unwrap().spine_tree();
    let handle = spool_domain::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two windows expose a split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 50.0, start.y),
    });

    host.cancel_all_pointer_interactions();

    let persisted = store.load().profiles[&SpaceId(1)].ratio(0);
    assert!(persisted > spool_domain::DEFAULT_SLOT_RATIO);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn scripted_profile_commands_reflow_persist_and_enforce_reset_undo_lifecycle() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-commands-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let store = crate::profile_store::SlotProfileStore::at(&path);
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let mut host = host_with_scripted_store(scenario, store.clone());
    host.start();

    let writes_before_set = writer.writes().borrow().len();
    let first_width_before = writer
        .writes()
        .borrow()
        .iter()
        .rev()
        .find(|write| {
            write.window_id == WindowId(1) && write.kind == spool_testkit::ScriptedWriteKind::Place
        })
        .and_then(|write| write.frame)
        .expect("initial layout places window 1")
        .size
        .width;
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.25,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let writes = writer.writes();
    let writes = writes.borrow();
    assert!(writes.len() > writes_before_set);
    let first_width_after = writes[writes_before_set..]
        .iter()
        .find(|write| {
            write.window_id == WindowId(1) && write.kind == spool_testkit::ScriptedWriteKind::Place
        })
        .and_then(|write| write.frame)
        .expect("profile set rewrites window 1")
        .size
        .width;
    assert!(first_width_after < first_width_before);
    drop(writes);
    assert_eq!(
        store.load().profiles[&SpaceId(1)].ratios(),
        &[0.25, spool_domain::DEFAULT_SLOT_RATIO]
    );

    let writes_before_reset = writer.writes().borrow().len();
    assert_eq!(
        host.execute(EngineCommand::ResetSlotProfile),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    assert!(writer.writes().borrow().len() > writes_before_reset);
    assert_eq!(
        store.load().profiles[&SpaceId(1)].ratios(),
        &[spool_domain::DEFAULT_SLOT_RATIO; 2]
    );
    assert_eq!(
        host.execute(EngineCommand::UndoSlotProfileReset),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    assert_eq!(store.load().profiles[&SpaceId(1)].ratios()[0], 0.25);
    assert_eq!(
        host.execute(EngineCommand::UndoSlotProfileReset),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::NoResetSnapshot,
        }
    );

    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.4,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let persisted = store.load().profiles[&SpaceId(1)].clone();
    let writes_before_invalid = writer.writes().borrow().len();
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 1.0,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::InvalidRatio,
        }
    );
    assert_eq!(store.load().profiles[&SpaceId(1)], persisted);
    assert_eq!(writer.writes().borrow().len(), writes_before_invalid);

    drop(host);
    let mut restarted = host_with_scripted_store(
        scripted_scenario(&[1, 2, 3]),
        crate::profile_store::SlotProfileStore::at(&path),
    );
    restarted.start();
    assert_eq!(
        restarted
            .engine
            .current_space_view()
            .unwrap()
            .slot_profile(),
        &persisted
    );
    assert_eq!(
        restarted.execute(EngineCommand::UndoSlotProfileReset),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::NoResetSnapshot,
        },
        "the in-memory undo snapshot must not survive daemon restart"
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn scripted_desktop_keeps_slot_profiles_isolated_per_known_space() {
    let path = std::env::temp_dir().join(format!(
        "spool-engine-profile-spaces-{}/profiles.json",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
    let one = spool_domain::SlotProfile::from_ratios(vec![0.2]).unwrap();
    let two = spool_domain::SlotProfile::from_ratios(vec![0.7]).unwrap();
    crate::profile_store::SlotProfileStore::at(&path)
        .save(&std::collections::BTreeMap::from([
            (SpaceId(1), one.clone()),
            (SpaceId(2), two.clone()),
        ]))
        .unwrap();

    let scenario = scripted_scenario(&[1, 2]);
    let state = scenario.desktop.state();
    state.borrow_mut().window_spaces = std::collections::BTreeMap::from([
        (WindowId(1), vec![SpaceId(1)]),
        (WindowId(2), vec![SpaceId(2)]),
    ]);
    state.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(1),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(1)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(2),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(2)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::at(&path));
    host.start();
    assert_eq!(host.engine.slot_profile_for_space(SpaceId(1)), Some(&one));
    assert_eq!(host.engine.slot_profile_for_space(SpaceId(2)), Some(&two));
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(1)),
        vec![WindowId(1)]
    );
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(2)),
        vec![WindowId(2)]
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn layer_toggle_moves_focus_immediately_and_the_next_hotkey_uses_the_new_domain() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    let floating_frame = host
        .desktop
        .live_window(WindowId(2))
        .unwrap()
        .unwrap()
        .frame
        .unwrap();

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    ));
    assert_eq!(
        current_view(&host.engine).focus_owner(),
        FocusOwner::Floating(WindowId(2))
    );
    let floating_chain = payload_window_ids(&host, "1");
    writer.writes().borrow_mut().clear();
    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Left),
        super::DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied)
    );
    assert_eq!(payload_window_ids(&host, "1"), floating_chain);
    assert_eq!(
        writer
            .writes()
            .borrow()
            .iter()
            .filter(|write| write.window_id == WindowId(2) && write.frame.is_some())
            .count(),
        1,
        "the first chord after alt+f must move the new floating focus once"
    );
    let moved_frame = host
        .desktop
        .live_window(WindowId(2))
        .unwrap()
        .unwrap()
        .frame
        .unwrap();
    assert_eq!(
        moved_frame.origin.x,
        floating_frame.origin.x - spool_domain::LayoutConfig::default().floating_move_step
    );

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Tiled)
        }
    ));
    assert_eq!(
        current_view(&host.engine).focus_owner(),
        FocusOwner::Tiling(WindowId(2))
    );
    let profile = current_view(&host.engine).slot_profile().clone();
    writer.writes().borrow_mut().clear();
    assert!(matches!(
        host.execute_directional_hotkey(FocusDirection::Left),
        super::DirectionalHotkeyOutcome::Swapped(ContainerSwapOutcome::Swapped { .. })
    ));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(2), WindowId(1)]
    );
    assert_eq!(current_view(&host.engine).slot_profile(), &profile);
}

fn assert_chain_geometry_matches_slots(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
) {
    let display = host
        .target_display()
        .expect("fixture has a target display")
        .visible_frame;
    let view = current_view(&host.engine);
    let layouts = view.spine_tree().compute_layout(display);
    for (slot, window_id) in view.window_chain().window_ids().into_iter().enumerate() {
        let frame = host
            .desktop
            .live_window(window_id)
            .expect("scripted desktop reads succeed")
            .expect("window remains live")
            .frame
            .expect("fixture windows have frames");
        assert_eq!(
            frame,
            layouts[&spool_domain::spine_leaf_id(slot)],
            "{window_id:?} must accept its recomputed chain-slot geometry"
        );
    }
}

#[test]
fn toggling_a_tiled_window_to_floating_reflows_the_chain() {
    let scenario = scripted_scenario(&[1, 2, 3, 4]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.engine.set_focused_window(Some(WindowId(2)));
    let floating_frame = host
        .desktop
        .live_window(WindowId(2))
        .unwrap()
        .unwrap()
        .frame
        .unwrap();
    writer.writes().borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    ));
    let view = current_view(&host.engine);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(1), WindowId(3), WindowId(4)]
    );
    assert_eq!(view.window_chain().position(WindowId(3)), Some(1));
    assert_eq!(view.window_chain().position(WindowId(4)), Some(2));
    assert!(view.floating_layer().contains(WindowId(2)));
    assert_eq!(
        host.desktop
            .live_window(WindowId(2))
            .unwrap()
            .unwrap()
            .frame,
        Some(floating_frame),
        "the floating window keeps its current frame"
    );
    assert_chain_geometry_matches_slots(&host);
}

#[test]
fn toggling_a_floating_window_back_to_tiling_restores_its_slot_or_appends() {
    let scenario = scripted_scenario(&[1, 2, 3, 4]);
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.engine.set_focused_window(Some(WindowId(3)));

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    ));
    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Tiled)
        }
    ));
    let view = current_view(&host.engine);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(1), WindowId(2), WindowId(3), WindowId(4)]
    );
    assert_eq!(view.window_chain().position(WindowId(3)), Some(2));
    assert_chain_geometry_matches_slots(&host);

    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    ));
    host.engine.remove_from_space(SpaceId(1), WindowId(1));
    host.engine.remove_from_space(SpaceId(1), WindowId(2));
    assert!(matches!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Tiled)
        }
    ));
    let view = current_view(&host.engine);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(4), WindowId(3)],
        "a departure slot past the shortened chain appends at the tail"
    );
    assert_eq!(view.window_chain().position(WindowId(3)), Some(1));
    assert_chain_geometry_matches_slots(&host);
}

#[test]
fn scripted_directional_focus_and_swap_stay_inside_the_window_chain() {
    let scenario = scripted_scenario(&[1, 2, 3, 99, 100]);
    {
        let desktop = scenario.desktop.state();
        let mut state = desktop.borrow_mut();
        state.windows[3].subrole = Some(["AX", "Dialog"].concat());
        state.windows[4].window.layer = WindowLayer::Dock;
    }
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    writer.writes().borrow_mut().clear();
    assert_eq!(host.tiled_window_count(), 3);

    assert!(host.engine.focus_floating_window(WindowId(99)));
    writer.writes().borrow_mut().clear();
    assert!(matches!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            focused_window: Some(WindowId(99)),
            ..
        }
    ));
    assert_eq!(host.focused_window_id(), Some(WindowId(99)));
    assert!(
        writer.writes().borrow().is_empty(),
        "a directional no-op must not activate or raise an already-current floating window"
    );

    host.engine.set_focused_window(Some(WindowId(1)));
    assert!(matches!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));

    host.engine.set_focused_window(Some(WindowId(1)));
    let profile_before = current_view(&host.engine).slot_profile().clone();
    let slots_before = current_view(&host.engine)
        .spine_tree()
        .compute_layout(host.target_display().unwrap().visible_frame);
    let outcome = host.execute(EngineCommand::Swap(FocusDirection::Right));
    assert!(matches!(
        outcome,
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(2), WindowId(1), WindowId(3)]
    );
    assert_eq!(current_view(&host.engine).slot_profile(), &profile_before);
    assert_eq!(
        current_view(&host.engine)
            .spine_tree()
            .compute_layout(host.target_display().unwrap().visible_frame),
        slots_before
    );
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .any(|write| write.window_id == WindowId(1) && write.frame.is_some())
    );
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .any(|write| write.window_id == WindowId(2) && write.frame.is_some())
    );

    host.engine.set_focused_window(Some(WindowId(1)));
    writer.writes().borrow_mut().clear();
    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Rejected(ContainerSwapRejection::NoNeighbour)
        }
    ));
    assert!(
        writer.writes().borrow().is_empty(),
        "a no-neighbour swap must not write windows"
    );
}

#[test]
fn directional_hotkey_swaps_in_tiling_domain_and_has_no_write_without_focus() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    writer.writes().borrow_mut().clear();
    let profile = current_view(&host.engine).slot_profile().clone();

    host.engine.set_focused_window(Some(WindowId(1)));
    assert!(matches!(
        host.execute_directional_hotkey(FocusDirection::Right),
        super::DirectionalHotkeyOutcome::Swapped(ContainerSwapOutcome::Swapped { .. })
    ));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(2), WindowId(1), WindowId(3)]
    );
    assert_eq!(current_view(&host.engine).slot_profile(), &profile);

    host.engine.set_focused_window(Some(WindowId(3)));
    writer.writes().borrow_mut().clear();
    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Right),
        super::DirectionalHotkeyOutcome::Swapped(ContainerSwapOutcome::Rejected(
            spool_domain::ContainerSwapRejection::NoNeighbour
        ))
    );
    assert!(writer.writes().borrow().is_empty());

    host.engine.set_focused_window(None);
    writer.writes().borrow_mut().clear();
    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Right),
        super::DirectionalHotkeyOutcome::NoFocus
    );
    assert!(writer.writes().borrow().is_empty());

    host.engine.add_floating_window(WindowId(99));
    assert!(host.engine.focus_floating_window(WindowId(99)));
    let chain = payload_window_ids(&host, "1");
    writer.writes().borrow_mut().clear();
    assert_eq!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Rejected(
                spool_domain::ContainerSwapRejection::UnsupportedContainer
            )
        }
    );
    assert_eq!(payload_window_ids(&host, "1"), chain);
    assert!(writer.writes().borrow().is_empty());
}

#[test]
fn directional_hotkey_surfaces_pause_without_panicking_or_writing() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    assert!(host.engine.set_stage_manager_enabled(true));
    writer.writes().borrow_mut().clear();

    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Right),
        super::DirectionalHotkeyOutcome::Paused(PauseReason::StageManager)
    );
    assert!(writer.writes().borrow().is_empty());
}

#[test]
fn scripted_insert_moves_content_to_an_exact_slot_without_changing_geometry() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    writer.writes().borrow_mut().clear();
    let profile_before = current_view(&host.engine).slot_profile().clone();
    let slots_before = current_view(&host.engine)
        .spine_tree()
        .compute_layout(host.target_display().unwrap().visible_frame);

    assert!(matches!(
        host.execute(EngineCommand::Insert {
            window_id: WindowId(3),
            slot: 0,
        }),
        EngineCommandResult::Inserted { outcome: Ok(0) }
    ));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(3), WindowId(1), WindowId(2)]
    );
    assert_eq!(current_view(&host.engine).slot_profile(), &profile_before);
    assert_eq!(
        current_view(&host.engine)
            .spine_tree()
            .compute_layout(host.target_display().unwrap().visible_frame),
        slots_before
    );
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .any(|write| write.window_id == WindowId(3) && write.frame.is_some())
    );

    writer.writes().borrow_mut().clear();
    assert!(matches!(
        host.execute(EngineCommand::Insert {
            window_id: WindowId(99),
            slot: 0,
        }),
        EngineCommandResult::Inserted {
            outcome: Err(spool_domain::WindowInsertError::UnknownWindow)
        }
    ));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(3), WindowId(1), WindowId(2)]
    );
    assert!(writer.writes().borrow().is_empty());
}

#[test]
fn engine_loop_status_includes_dirty_reason_counts_and_completed_reconciles() {
    let mut host = host();
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowAppeared);
    host.scheduler
        .mark_dirty(spool_domain::DirtyReason::WindowVanished);
    host.on_tick();

    let status = host.engine_loop_status(spool_ipc::EngineLoopStatus {
        target_hz: 60,
        actual_hz: 59.0,
        completed_loops: 10,
        overrun_loops: 0,
        last_frame_milliseconds: 1.0,
        max_frame_milliseconds: 2.0,
        max_frame_milliseconds_scope: "daemonLifetime".into(),
        dirty_reason_counts: Default::default(),
        completed_reconciles: 0,
    });

    assert_eq!(status.dirty_reason_counts.get("windowAppeared"), Some(&2));
    assert_eq!(status.dirty_reason_counts.get("windowVanished"), Some(&1));
    assert_eq!(status.completed_reconciles, 1);
}

#[test]
fn system_focus_can_adopt_a_window_on_another_visible_display() {
    let left = WindowId(51);
    let right = WindowId(52);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(left), live_window(right)];
    world.borrow_mut().spaces =
        HashMap::from([(left, vec![SpaceId(1)]), (right, vec![SpaceId(2)])]);
    let left_display = DisplayInfo {
        id: DisplayId("left".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(1)),
        name: "Left".into(),
        is_active: true,
    };
    let right_display = DisplayInfo {
        id: DisplayId("right".into()),
        frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
        visible_frame: Rect::new(1000.0, 0.0, 1200.0, 875.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(2)),
        name: "Right".into(),
        is_active: false,
    };
    world.borrow_mut().displays = vec![left_display.clone(), right_display.clone()];
    host.start();
    world.borrow_mut().focused_window = Some(right);

    host.on_tick();

    assert_eq!(host.engine.current_space(), Some(SpaceId(2)));
    assert_eq!(host.focused_window_id(), Some(right));
}

#[test]
fn session_window_set_poll_ignores_auxiliary_layers_and_tiny_windows() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.poll_session_window_set();
    let _ = host.scheduler.take_for_tick();

    let mut dock = live_window(WindowId(9));
    dock.window.layer = WindowLayer::Dock;
    dock.window.cg_bounds = Some(Rect::new(0.0, 900.0, 1000.0, 180.0));
    let mut tiny = live_window(WindowId(10));
    tiny.window.cg_bounds = Some(Rect::new(10.0, 10.0, 40.0, 40.0));
    world.borrow_mut().windows.extend([dock, tiny]);

    host.poll_session_window_set();

    assert!(
        host.scheduler.take_for_tick().is_none(),
        "Dock/menu surfaces and sub-50pt helper windows are not tiling candidates"
    );
}

#[test]
fn session_window_set_poll_marks_only_real_collection_changes() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();

    host.poll_session_window_set();
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("the first real snapshot establishes a baseline mark")
            .contains(spool_domain::DirtyReason::SessionWindowSetChanged)
    );
    host.poll_session_window_set();
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "an unchanged poll must stay idle"
    );

    world.borrow_mut().windows[0].window.is_on_screen = false;
    host.poll_session_window_set();
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("an on-screen membership change marks dirty")
            .contains(spool_domain::DirtyReason::SessionWindowSetChanged)
    );
}

fn two_display_visible_spaces() -> Vec<DisplayInfo> {
    let spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::UserDesktop,
        },
    ]);
    vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: spaces.clone(),
            current_space: Some(SpaceId(1)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 0.0, 1200.0, 875.0),
            menu_bar_height: 25.0,
            spaces,
            current_space: Some(SpaceId(2)),
            name: "Right".into(),
            is_active: false,
        },
    ]
}

/// A window whose WindowServer bounds sit on `display`, so the geometry hint
/// (used only when membership is unreadable) points there.
fn window_on_display(display: &DisplayInfo, id: WindowId) -> LiveWindow {
    let mut live = live_window(id);
    live.window.cg_bounds = Some(display.visible_frame);
    live.frame = Some(display.visible_frame);
    live
}

fn record_frames(world: &Rc<RefCell<TestWorld>>, live: &LiveWindow) {
    world
        .borrow_mut()
        .frames
        .insert(live.id(), live.frame.unwrap());
}

/// Adoption is decided by live Space membership: a window that belongs to the
/// inactive display's Visible Space joins that chain, and the engine's own
/// Space chain is untouched (§2.1, §2.3).
#[test]
fn a_new_window_joins_the_visible_space_its_live_membership_names() {
    let current = WindowId(41);
    let new_window = WindowId(42);
    let (mut host, world, _) = host_with_state();
    let displays = two_display_visible_spaces();
    world.borrow_mut().windows = vec![
        window_on_display(&displays[0], current),
        window_on_display(&displays[1], new_window),
    ];
    let first = world.borrow().windows[0].clone();
    let second = world.borrow().windows[1].clone();
    record_frames(&world, &first);
    record_frames(&world, &second);
    world.borrow_mut().spaces =
        HashMap::from([(current, vec![SpaceId(1)]), (new_window, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    // Model the real platform: a display enumerates by CG bounds, not by Space
    // ownership, so both displays report both windows.
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(
        host.engine.window_space(new_window),
        Some(SpaceId(2)),
        "the new window joins the Visible Space its live membership names"
    );
    assert_eq!(
        host.engine.window_space(current),
        Some(SpaceId(1)),
        "the pre-existing window keeps its own chain"
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(1))
            .map(|tree| tree.all_window_ids()),
        Some(vec![current]),
        "the engine's Space chain is unchanged by the new window"
    );
    let restored = world.borrow().frames[&new_window];
    let right = world.borrow().displays[1].visible_frame;
    assert!(
        frame_contains_point(
            right,
            Point::new(restored.origin.x + 1.0, restored.origin.y + 1.0)
        ),
        "the new window is laid out on the display that owns its Space: {restored:?}"
    );
}

/// A window whose bounds straddle both displays is reported by both platform
/// enumerations. Live membership names one Space, so it must appear in exactly
/// one chain.
#[test]
fn a_cross_display_window_joins_only_one_visible_space_chain() {
    let straddling = WindowId(43);
    let (mut host, world, _) = host_with_state();
    let displays = two_display_visible_spaces();
    let mut live = live_window(straddling);
    // 800..1400: overlaps the left frame and the right frame.
    live.window.cg_bounds = Some(Rect::new(800.0, 100.0, 600.0, 400.0));
    live.frame = live.window.cg_bounds;
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(straddling, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(host.engine.window_space(straddling), Some(SpaceId(2)));
    assert!(
        !host.engine.contains_window_in_space(SpaceId(1), straddling),
        "both displays report the window, but only its live Space may hold it"
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(1))
            .map(|tree| tree.all_window_ids())
            .unwrap_or_default(),
        Vec::<WindowId>::new()
    );
}

/// A window on a Space no display shows is left to macOS: no chain, no
/// geometry, and a diagnostic that says why.
#[test]
fn a_window_on_an_invisible_space_is_not_adopted_and_is_diagnosed() {
    let hidden = WindowId(44);
    let (mut host, world, diagnostics) = host_with_state();
    let displays = vec![single_display_with_spaces(1, 2)];
    let live = window_on_display(&displays[0], hidden);
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(hidden, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;
    let frame_before = world.borrow().frames[&hidden];

    host.start();

    assert_eq!(
        host.engine.window_space(hidden),
        None,
        "a background Space's window is not adopted by the visible Space"
    );
    assert_eq!(
        world.borrow().frames[&hidden],
        frame_before,
        "Spool does not move a window it did not adopt"
    );
    assert_eq!(
        world.borrow().writes,
        0,
        "adoption on an invisible Space writes no geometry"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "window on a Space that is not visible"
                && event.fields.get("window") == Some(&hidden.0.to_string())
        }),
        "the skipped window is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
}

/// An unreadable membership read is not evidence that the window has no Space
/// (ADR-0032). Geometry decides, and the diagnostic says it was a fallback.
#[test]
fn an_unreadable_membership_falls_back_to_geometry_and_says_so() {
    let fallback = WindowId(45);
    let (mut host, world, diagnostics) = host_with_state();
    let displays = two_display_visible_spaces();
    let live = window_on_display(&displays[1], fallback);
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(fallback, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world.borrow_mut().fail_spaces_for = Some(fallback);
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(
        host.engine.window_space(fallback),
        Some(SpaceId(2)),
        "the window joins the Visible Space of the display whose bounds hold it"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "window Space membership unreadable"
                && event.fields.get("window") == Some(&fallback.0.to_string())
                && event.fields.get("fallback") == Some(&"display geometry".into())
        }),
        "the fallback is labelled, not passed off as a membership fact: {:?}",
        diagnostics.0.borrow()
    );
}

/// First adoption does not correct the user's placement: a new window that
/// already sits where its owner display's layout puts it is not written, and
/// the layout is computed from that display's `visibleFrame` (§2.3).
#[test]
fn first_adoption_writes_no_geometry_and_uses_the_owner_display_frame() {
    let new_window = WindowId(46);
    let (mut host, world, _) = host_with_state();
    let displays = two_display_visible_spaces();
    // The owner display's layout target for a single window: its visible frame
    // inset by the Space padding (6).
    let right = displays[1].visible_frame;
    let target = Rect::new(
        right.origin.x + 6.0,
        right.origin.y + 6.0,
        right.size.width - 12.0,
        right.size.height - 12.0,
    );
    let mut live = live_window(new_window);
    live.window.cg_bounds = Some(right);
    live.frame = Some(target);
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(new_window, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(host.engine.window_space(new_window), Some(SpaceId(2)));
    assert_eq!(
        world.borrow().frames[&new_window],
        target,
        "the frame stays on the owning display instead of being pulled left"
    );
    assert_eq!(
        world.borrow().writes,
        0,
        "a window already at its owner display's layout target is not rewritten"
    );
}

/// Two passes over an unchanged owner must not move the window between chains
/// or write its geometry again.
#[test]
fn a_stable_owner_keeps_its_chain_and_geometry_across_passes() {
    let stable = WindowId(47);
    let (mut host, world, _) = host_with_state();
    let displays = two_display_visible_spaces();
    let live = window_on_display(&displays[1], stable);
    world.borrow_mut().windows = vec![live.clone()];
    record_frames(&world, &live);
    world.borrow_mut().spaces = HashMap::from([(stable, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays;
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;
    host.start();
    let writes_after_start = world.borrow().writes;
    let frame_after_start = world.borrow().frames[&stable];

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        host.engine.window_space(stable),
        Some(SpaceId(2)),
        "a stable owner never flips between the two Visible Spaces"
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(1))
            .map(|tree| tree.all_window_ids())
            .unwrap_or_default(),
        Vec::<WindowId>::new()
    );
    assert_eq!(
        world.borrow().writes,
        writes_after_start,
        "two more passes write nothing"
    );
    assert_eq!(world.borrow().frames[&stable], frame_after_start);
}

fn latest_placements(
    placements: &RecordedPlacements,
    space: SpaceId,
) -> Vec<spool_domain::SplitHandlePlacement> {
    placements
        .borrow()
        .iter()
        .rev()
        .find(|(published, _)| *published == space)
        .map(|(_, set)| set.clone())
        .unwrap_or_default()
}

fn handle_center(placement: &spool_domain::SplitHandlePlacement) -> Point {
    Point::new(
        placement.handle_rect.origin.x + placement.handle_rect.size.width / 2.0,
        placement.handle_rect.origin.y + placement.handle_rect.size.height / 2.0,
    )
}

fn cursor_after_moving_pointer(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    events: &RefCell<Vec<String>>,
    point: Point,
) -> PointerCursor {
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point,
    });
    let cursor = events.borrow().iter().rev().find_map(|event| {
        event
            .strip_prefix("cursor:")
            .and_then(pointer_cursor_from_debug)
    });
    cursor.expect("a pointer move presents a cursor")
}

fn pointer_cursor_from_debug(name: &str) -> Option<PointerCursor> {
    [
        PointerCursor::Arrow,
        PointerCursor::OpenHand,
        PointerCursor::ClosedHand,
        PointerCursor::HorizontalResize,
        PointerCursor::VerticalResize,
    ]
    .into_iter()
    .find(|cursor| format!("{cursor:?}") == name)
}

fn frame_contains_point(frame: Rect, point: Point) -> bool {
    spool_domain::contains_point(frame, point)
}

#[test]
fn each_display_current_visible_space_gets_a_full_layout() {
    let first = WindowId(41);
    let second = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(first), live_window(second)];
    world.borrow_mut().spaces =
        HashMap::from([(first, vec![SpaceId(1)]), (second, vec![SpaceId(2)])]);
    world.borrow_mut().displays = two_display_visible_spaces();

    host.start();

    assert!(world.borrow().frames.contains_key(&first));
    assert!(world.borrow().frames.contains_key(&second));
    assert!(host.engine.tree_for_space(SpaceId(1)).is_some());
    assert!(host.engine.tree_for_space(SpaceId(2)).is_some());
}

#[test]
fn visible_space_sync_restores_handles_for_the_active_space() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(2)]),
    ]);
    world.borrow_mut().displays = two_display_visible_spaces();

    host.start();

    assert_eq!(
        calls.borrow().last().map(|(space, _)| *space),
        Some(SpaceId(1)),
        "the active display Space is displayed last after multi-display sync"
    );
}

fn duplicate_space_displays() -> Vec<DisplayInfo> {
    let mut displays = two_display_visible_spaces();
    // The inactive display is listed first and reports the active display's
    // Space. Its frame is distinct so an owner mix-up is observable in the
    // published handle geometry.
    displays.swap(0, 1);
    displays[0].current_space = Some(SpaceId(1));
    displays[1].current_space = Some(SpaceId(1));
    displays
}

#[test]
fn a_space_reported_by_two_displays_publishes_only_the_active_owner_geometry() {
    let placements = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        placements: placements.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(1)]),
    ]);
    world.borrow_mut().displays = duplicate_space_displays();
    host.start();
    placements.borrow_mut().clear();

    host.sync_visible_spaces(false);

    let published = placements.borrow();
    let space_one: Vec<_> = published
        .iter()
        .filter(|(space, _)| *space == SpaceId(1))
        .collect();
    let active = world.borrow().displays[1].clone();
    let expected = spool_domain::split_handle_placements(
        &current_view(&host.engine).spine_tree(),
        active.visible_frame,
    );
    assert!(
        space_one.iter().all(|(_, set)| *set == expected),
        "the active display owns the Space, not the first listed display: {space_one:?}"
    );
    let mut distinct = space_one.iter().map(|(_, set)| set).collect::<Vec<_>>();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        1,
        "one Space must generate one geometry set: {space_one:?}"
    );

    let handle = expected.first().expect("two windows expose a split handle");
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        ),
    });
    assert_eq!(
        host.split_handle_drag.space_id(),
        Some(SpaceId(1)),
        "pointer hit-testing must use the same owner display as presentation"
    );
}

#[test]
fn a_duplicate_space_hits_handles_only_inside_the_active_owner_frame() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let events = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        events: events.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(1)]),
    ]);
    world.borrow_mut().displays = duplicate_space_displays();
    host.start();

    let active = world.borrow().displays[1].clone();
    let owned = spool_domain::split_handle_placements(
        &current_view(&host.engine).spine_tree(),
        active.visible_frame,
    )
    .into_iter()
    .next()
    .expect("two tiled windows expose one split handle");
    let inactive_frame = world.borrow().displays[0].visible_frame;
    let inactive_geometry = spool_domain::split_handle_placements(
        &current_view(&host.engine).spine_tree(),
        inactive_frame,
    )
    .into_iter()
    .next()
    .expect("the non-owner frame would yield a handle if used");

    assert_eq!(
        cursor_after_moving_pointer(&mut host, &events, handle_center(&owned)),
        PointerCursor::HorizontalResize,
        "the owner display's handle is hit-testable"
    );
    assert_eq!(
        cursor_after_moving_pointer(&mut host, &events, handle_center(&inactive_geometry)),
        PointerCursor::Arrow,
        "a non-owner display's projected handle must not be hit-testable"
    );
}

#[test]
fn a_duplicate_space_moves_its_owner_when_the_active_display_switches_away() {
    let placements = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        placements: placements.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(1)]),
    ]);
    let mut displays = duplicate_space_displays();
    displays[1].spaces.as_mut().unwrap().push(SpaceInfo {
        id: SpaceId(3),
        kind: SpaceType::UserDesktop,
    });
    world.borrow_mut().displays = displays;
    host.start();
    placements.borrow_mut().clear();

    world.borrow_mut().displays[1].current_space = Some(SpaceId(3));
    host.sync_visible_spaces(false);

    let remaining = world.borrow().displays[0].clone();
    let expected = host
        .engine
        .view(SpaceId(1))
        .map(|view| {
            spool_domain::split_handle_placements(&view.spine_tree(), remaining.visible_frame)
        })
        .unwrap_or_default();
    assert_eq!(
        latest_placements(&placements, SpaceId(1)),
        expected,
        "when the active display leaves the Space, the remaining current display becomes its owner"
    );
    assert!(
        latest_placements(&placements, SpaceId(3)).is_empty(),
        "the new active Space has no geometry in the fixture"
    );
}

#[test]
fn visible_handle_sync_updates_every_visible_space_without_running_layout() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let retained = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        retained: retained.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![
        live_window(WindowId(41)),
        live_window(WindowId(43)),
        live_window(WindowId(42)),
        live_window(WindowId(44)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(43), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(2)]),
        (WindowId(44), vec![SpaceId(2)]),
    ]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    calls.borrow_mut().clear();
    retained.borrow_mut().clear();

    host.sync_visible_spaces(false);

    assert!(
        calls.borrow().contains(&(SpaceId(1), 1)),
        "the left Visible Space must publish its one split handle: {:?}",
        calls.borrow()
    );
    assert!(
        calls.borrow().contains(&(SpaceId(2), 1)),
        "the right Visible Space must publish independently: {:?}",
        calls.borrow()
    );
    assert_eq!(
        retained.borrow().last(),
        Some(&BTreeSet::from([SpaceId(1), SpaceId(2)]))
    );
}

#[test]
fn two_screens_publish_owner_frame_geometry_and_one_switch_leaves_the_other_alone() {
    let placements = Rc::new(RefCell::new(Vec::new()));
    let retained = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        placements: placements.clone(),
        retained: retained.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![
        live_window(WindowId(41)),
        live_window(WindowId(43)),
        live_window(WindowId(42)),
        live_window(WindowId(44)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(43), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(2)]),
        (WindowId(44), vec![SpaceId(2)]),
    ]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    placements.borrow_mut().clear();

    host.sync_visible_spaces(false);

    let left = latest_placements(&placements, SpaceId(1));
    let right = latest_placements(&placements, SpaceId(2));
    let left_frame = world.borrow().displays[0].visible_frame;
    let right_frame = world.borrow().displays[1].visible_frame;
    assert_eq!(left.len(), 1, "left screen publishes its own split handle");
    assert_eq!(
        right.len(),
        1,
        "right screen publishes its own split handle"
    );
    assert!(
        frame_contains_point(left_frame, handle_center(&left[0])),
        "left handle geometry follows the left owner display: {left:?}"
    );
    assert!(
        frame_contains_point(right_frame, handle_center(&right[0])),
        "right handle geometry follows the right owner display: {right:?}"
    );
    assert_ne!(
        left[0].handle_rect, right[0].handle_rect,
        "the two screens must not share one geometry"
    );
    placements.borrow_mut().clear();

    world.borrow_mut().displays[1].current_space = Some(SpaceId(3));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(42), vec![SpaceId(3)]);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(44), vec![SpaceId(3)]);
    host.sync_visible_spaces(false);

    assert_eq!(
        latest_placements(&placements, SpaceId(1)),
        left,
        "switching the other screen's Space must not hide or move the left handles"
    );
    assert!(
        latest_placements(&placements, SpaceId(2)).is_empty(),
        "the departed Space must receive an empty set"
    );
    assert_eq!(
        retained.borrow().last(),
        Some(&BTreeSet::from([SpaceId(1), SpaceId(2), SpaceId(3)])),
        "the departed Space stays Known, so its resident handles survive the switch"
    );
}

#[test]
fn visible_handle_sync_clears_a_visible_space_without_tiled_boundaries() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(1)]),
    ]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    calls.borrow_mut().clear();

    host.sync_visible_spaces(false);

    assert!(
        calls.borrow().contains(&(SpaceId(2), 0)),
        "an empty or non-tiled Visible Space must explicitly clear its handle set: {:?}",
        calls.borrow()
    );
}

#[test]
fn empty_and_float_only_screens_publish_no_handles() {
    let placements = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        placements: placements.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![
        live_window(WindowId(41)),
        live_window(WindowId(43)),
        live_window(WindowId(45)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(43), vec![SpaceId(1)]),
        (WindowId(45), vec![SpaceId(2)]),
    ]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    placements.borrow_mut().clear();

    host.engine.add_floating_window(WindowId(45));
    host.sync_visible_spaces(false);

    assert_eq!(
        latest_placements(&placements, SpaceId(2)).len(),
        0,
        "a Space with only a floating window has no adjustable Split boundary"
    );
    world.borrow_mut().displays[1].current_space = Some(SpaceId(3));
    host.sync_visible_spaces(false);
    assert_eq!(
        latest_placements(&placements, SpaceId(3)).len(),
        0,
        "an empty Visible Space has no adjustable Split boundary"
    );
    assert_eq!(
        latest_placements(&placements, SpaceId(1)).len(),
        1,
        "the screen with two tiled windows keeps its handle"
    );
}

#[test]
fn explicit_space_switch_keeps_the_departed_space_handles_resident() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let retained = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        retained: retained.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![
        live_window(WindowId(41)),
        live_window(WindowId(43)),
        live_window(WindowId(42)),
        live_window(WindowId(44)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(7)]),
        (WindowId(43), vec![SpaceId(7)]),
        (WindowId(42), vec![SpaceId(8)]),
        (WindowId(44), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    calls.borrow_mut().clear();
    retained.borrow_mut().clear();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );

    assert!(
        calls.borrow().contains(&(SpaceId(8), 1)),
        "the target Space must immediately publish its handles: {:?}",
        calls.borrow()
    );
    assert_eq!(
        retained.borrow().last(),
        Some(&BTreeSet::from([SpaceId(7), SpaceId(8)])),
        "leaving Space 7 must not destroy its resident handles"
    );
    let space_seven_profile = host
        .engine
        .slot_profile_for_space(SpaceId(7))
        .unwrap()
        .clone();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(7))),
        SpaceSwitchCommandOutcome::Switched
    );

    assert!(
        calls.borrow().contains(&(SpaceId(7), 1)),
        "returning to Space 7 must publish its original handle set: {:?}",
        calls.borrow()
    );
    assert_eq!(
        retained.borrow().last(),
        Some(&BTreeSet::from([SpaceId(7), SpaceId(8)])),
        "returning to Space 7 still keeps both Known Spaces' resident handles"
    );
    assert_eq!(
        host.engine.slot_profile_for_space(SpaceId(7)).unwrap(),
        &space_seven_profile,
        "switching away and back must preserve Space 7's Slot Profile"
    );
}

#[test]
fn split_handle_drag_aborts_when_its_space_leaves_the_visible_set() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().windows = vec![
        live_window(WindowId(41)),
        live_window(WindowId(43)),
        live_window(WindowId(42)),
        live_window(WindowId(44)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(7)]),
        (WindowId(43), vec![SpaceId(7)]),
        (WindowId(42), vec![SpaceId(8)]),
        (WindowId(44), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    let handle = current_split_handles(&host)
        .into_iter()
        .next()
        .expect("Space 7 exposes a split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 40.0, start.y),
    });
    assert_eq!(host.split_handle_drag.space_id(), Some(SpaceId(7)));
    let ratio_after_preview = host
        .engine
        .slot_profile_for_space(SpaceId(7))
        .unwrap()
        .ratio(0);

    world.borrow_mut().space = SpaceId(8);
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert!(!host.split_handle_drag.is_active());
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(
        host.engine
            .slot_profile_for_space(SpaceId(8))
            .unwrap()
            .ratio(0),
        spool_domain::DEFAULT_SLOT_RATIO,
        "the canceled Space 7 gesture must not continue in Space 8"
    );
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 240.0, start.y),
    });
    assert_eq!(
        host.engine
            .slot_profile_for_space(SpaceId(7))
            .unwrap()
            .ratio(0),
        ratio_after_preview,
        "post-cancel pointer motion must not mutate the departed Space"
    );
}

#[test]
fn changing_one_visible_display_space_does_not_cancel_a_drag_on_another_display() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(Box::new(TestStandIns::default()), Box::new(interaction));
    world.borrow_mut().space = SpaceId(1);
    world.borrow_mut().windows = vec![
        live_window(WindowId(41)),
        live_window(WindowId(43)),
        live_window(WindowId(42)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(43), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(2)]),
    ]);
    let mut displays = two_display_visible_spaces();
    displays[1].spaces.as_mut().unwrap().push(SpaceInfo {
        id: SpaceId(3),
        kind: SpaceType::UserDesktop,
    });
    world.borrow_mut().displays = displays;
    host.start();
    let handle = current_split_handles(&host)
        .into_iter()
        .next()
        .expect("Space 1 exposes a split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });

    world.borrow_mut().displays[1].current_space = Some(SpaceId(3));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(42), vec![SpaceId(3)]);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        host.split_handle_drag.space_id(),
        Some(SpaceId(1)),
        "the drag's own Visible Space stayed visible on the other display"
    );
    assert!(host.split_handle_drag.is_active());
}

#[test]
fn focus_change_within_a_visible_space_does_not_cancel_its_split_handle_drag() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let handle = current_split_handles(&host)
        .into_iter()
        .next()
        .expect("two windows expose a split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    world.borrow_mut().focused_window = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert!(
        host.split_handle_drag.is_active(),
        "Focus Owner is not a Split Handle visibility gate"
    );
}

#[test]
fn an_unchanged_two_display_sync_does_not_rewrite_the_same_windows() {
    let first = WindowId(41);
    let second = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(first), live_window(second)];
    world.borrow_mut().spaces =
        HashMap::from([(first, vec![SpaceId(1)]), (second, vec![SpaceId(2)])]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    let writes_after_start = world.borrow().writes;
    assert!(writes_after_start > 0);
    let _ = host.scheduler.take_for_tick();

    host.on_window_fact(WindowFactChange::Moved(first));
    host.on_tick();

    assert_eq!(
        world.borrow().writes,
        writes_after_start,
        "switching visible Spaces for reconciliation must not discard layout memory"
    );
}

#[test]
fn startup_builds_the_window_chain_in_snapshot_order_and_focuses_the_last_discovery() {
    let mut host = host();
    host.start();
    assert_eq!(host.tiled_window_count(), 2);
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(1), WindowId(2)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
}

/// A background application opening a window must not become the Focus Owner
/// just because it was inserted last. The same pass reads the system focus
/// after the layout, so the window the user is actually using keeps focus.
#[test]
fn membership_change_keeps_the_system_focus_owner_over_the_new_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    assert_eq!(host.engine.focus_owner(), FocusOwner::Tiling(WindowId(1)));
    // Drain whatever the startup reconcile left behind so the assertion below
    // can only see a mark this pass produced.
    let _ = host.scheduler.take_for_tick();

    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);

    host.sync_visible_spaces(true);

    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(1)),
        "a newly appeared window must not steal focus from the system focus fact"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the adopted focus must be persistent state, not a correction left for another pass"
    );
}

/// The mirror case: when the system already focuses one of the new windows,
/// the pass must adopt that fact instead of the last-inserted derivation.
#[test]
fn membership_change_adopts_system_focus_that_already_moved_to_a_new_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    let _ = host.scheduler.take_for_tick();

    {
        let mut world = world.borrow_mut();
        world.windows.push(live_window(WindowId(3)));
        world.windows.push(live_window(WindowId(4)));
        world.spaces.insert(WindowId(3), vec![SpaceId(7)]);
        world.spaces.insert(WindowId(4), vec![SpaceId(7)]);
        // Insertion order would focus the last discovery (4); the system
        // focus fact already names the first of the two new windows.
        world.focused_window = Some(WindowId(3));
    }

    host.sync_visible_spaces(true);

    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(3)),
        "the system focus fact wins over the last-inserted derivation"
    );
}

/// An unreadable focus fact during a membership change keeps the derived owner
/// and reuses the existing bounded retry and one-diagnostic contract.
#[test]
fn membership_change_with_unreadable_focus_keeps_the_owner_and_schedules_one_retry() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    let _ = host.scheduler.take_for_tick();
    let unreadable_reports = || {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "focused window unreadable")
            .count()
    };
    let reported_before = unreadable_reports();

    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    world.borrow_mut().fail_focused_window = true;

    host.sync_visible_spaces(true);

    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(3)),
        "an unreadable fact is not evidence that focus moved, so the owner is retained"
    );
    assert_eq!(
        unreadable_reports(),
        reported_before + 1,
        "one failure episode reports one diagnostic"
    );
    assert_eq!(
        host.focus_read_retries, 1,
        "the unreadable fact schedules exactly one bounded retry"
    );
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::FocusUnreadable)
            .copied(),
        Some(1),
        "the retry is scheduled through the existing unreadable-focus reason"
    );
}

/// A vanished window's derived replacement must not beat the system focus fact
/// either: closing a window is a membership change like an appearance.
#[test]
fn membership_change_after_a_window_vanishes_adopts_the_system_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    assert_eq!(host.engine.focus_owner(), FocusOwner::Tiling(WindowId(1)));
    let _ = host.scheduler.take_for_tick();

    {
        let mut world = world.borrow_mut();
        world.windows.retain(|live| live.id() != WindowId(1));
        world.spaces.remove(&WindowId(1));
        // The chain replacement would pick window 2; the system focus landed
        // on window 3.
        world.focused_window = Some(WindowId(3));
    }

    host.sync_visible_spaces(true);

    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(3)),
        "a vanished window's derived replacement must not beat the system focus fact"
    );
}

#[test]
fn toggle_and_window_chain_share_the_engine_command_entry() {
    let mut host = host();
    host.start();

    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    assert!(!host.effective_tiling_enabled());
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: true
        }
    );
    assert!(host.effective_tiling_enabled());
}

#[test]
fn stage_manager_pause_hides_ui_keeps_dirty_facts_and_resumes_with_one_reconcile() {
    let standins = RecordingEngineStandIns::default();
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) =
        host_with_state_components(Box::new(standins.clone()), Box::new(interaction.clone()));
    host.start();
    host.engine.add_floating_window(WindowId(3));
    host.engine.focus_floating_window(WindowId(3));
    let chain = current_view(&host.engine).spine_tree().all_window_ids();
    let profile = current_view(&host.engine).slot_profile().clone();
    let focus = host.engine.focus_owner();
    let floating = host.floating_order();
    let completed_before = host.completed_reconciles;
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().writes = 0;
    world.borrow_mut().reads = 0;
    world.borrow_mut().backdrop.clear();
    interaction.calls.borrow_mut().clear();
    interaction.events.borrow_mut().clear();

    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));

    assert!(host.tiling_enabled());
    assert!(!host.effective_tiling_enabled());
    assert_eq!(host.pause_reason(), Some(PauseReason::StageManager));
    assert_eq!(*standins.dismiss_all_calls.borrow(), 1);
    assert_eq!(world.borrow().backdrop.last(), Some(&None));
    assert!(
        !last_backdrop_has_drag_state(&world),
        "stage-manager pause must clear Slot Drag feedback"
    );
    assert!(
        !interaction.slot_handle_windows.borrow().is_empty(),
        "stage-manager pause keeps the resident Slot Drag Handles"
    );
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == "clear-presentation"),
        "stage-manager pause clears layers and shape without destroying windows"
    );
    assert!(
        !interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == "retain:0"),
        "stage-manager pause is not a retirement"
    );

    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();
    assert_eq!(world.borrow().writes, 0, "pause must not write windows");
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        chain
    );
    assert_eq!(current_view(&host.engine).slot_profile(), &profile);
    assert_eq!(host.engine.focus_owner(), focus);
    assert_eq!(host.floating_order(), floating);
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("pause retains dirty facts")
            .contains(spool_domain::DirtyReason::WindowVanished)
    );
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Paused);
    assert_eq!(host.completed_reconciles, completed_before);

    let displaced = world
        .borrow()
        .frames
        .get(&WindowId(1))
        .copied()
        .expect("startup wrote the first window");
    world.borrow_mut().frames.insert(
        WindowId(1),
        Rect::new(
            displaced.origin.x + 25.0,
            displaced.origin.y,
            displaced.size.width,
            displaced.size.height,
        ),
    );
    host.on_stage_manager_observation(StageManagerObservation::Enabled(false));
    host.on_tick();
    assert!(host.effective_tiling_enabled());
    assert_eq!(host.completed_reconciles, completed_before + 1);
    assert!(world.borrow().reads > 0);
    assert!(world.borrow().writes > 0);
}

#[test]
fn stage_manager_resume_does_not_override_a_user_disabled_tiling_intent() {
    let mut host = host();
    host.start();
    let completed_before = host.completed_reconciles;
    let _ = host.scheduler.take_for_tick();
    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );

    host.on_stage_manager_observation(StageManagerObservation::Enabled(false));
    host.on_tick();

    assert!(!host.tiling_enabled());
    assert!(!host.effective_tiling_enabled());
    assert_eq!(host.completed_reconciles, completed_before);
}

#[test]
fn stage_manager_read_failure_keeps_the_last_stable_pause_state_and_reports_it() {
    let (observation_tx, observation_rx) = mpsc::channel();
    let mut fake = FakeStageManager::default();
    fake.set_on_change(Some(Box::new(move |observation| {
        let _ = observation_tx.send(observation);
    })));
    let (mut host, _world, diagnostics) = host_with_state_components_and_stage_manager(
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(fake.clone()),
    );
    fake.set_state(Err("defaults unavailable".into()));
    host.start();
    assert_eq!(host.pause_reason(), None);
    let events = diagnostics.0.borrow();
    assert!(
        events.iter().any(|event| {
            event.message == "stage manager state unreadable"
                && event.fields.get("reason") == Some(&"defaults unavailable".into())
        }),
        "{events:?}"
    );
    drop(events);

    fake.set_state(Ok(true));
    fake.emit_current();
    host.on_stage_manager_observation(observation_rx.recv().unwrap());
    assert_eq!(host.pause_reason(), Some(PauseReason::StageManager));

    fake.set_state(Ok(false));
    fake.emit_current();
    host.on_stage_manager_observation(observation_rx.recv().unwrap());
    assert_eq!(host.pause_reason(), None);
}

#[test]
fn shutdown_while_stage_manager_is_paused_still_restores_once() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), offscreen);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(offscreen);
    }
    let writes_before_shutdown = world.borrow().writes;

    let report = host.shutdown();

    assert!(report.restore_executed);
    assert_eq!(report.unrestored, 0);
    assert!(
        world.borrow().writes > writes_before_shutdown,
        "lifecycle restore is the explicit shutdown exception to paused layout writes"
    );
    assert!(!host.shutdown().restore_executed);
}

#[test]
fn manual_reconcile_corrects_geometry_before_returning_ran() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let leaf_id = current_view(&host.engine)
        .spine_tree()
        .find_leaf(WindowId(1))
        .unwrap()
        .0;
    let expected = current_view(&host.engine)
        .spine_tree()
        .compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&leaf_id];
    let displaced = Rect::new(
        expected.origin.x + 120.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), displaced);
    let writes_before = world.borrow().writes;

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(world.borrow().frames[&WindowId(1)], expected);
    assert_eq!(world.borrow().writes, writes_before + 1);
}

#[test]
fn manual_reconcile_on_a_converged_scripted_desktop_writes_nothing_and_preserves_chain_profile_and_focus()
 {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    assert_eq!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.32,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    );
    let chain_before = current_view(&host.engine).window_chain().clone();
    let profile_before = current_view(&host.engine).slot_profile().clone();
    let focus_before = host.engine.focus_owner();
    writer.writes().borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(writer.writes().borrow().is_empty());
    assert_eq!(current_view(&host.engine).window_chain(), &chain_before);
    assert_eq!(current_view(&host.engine).slot_profile(), &profile_before);
    assert_eq!(host.engine.focus_owner(), focus_before);
}

#[test]
fn scripted_reconcile_writes_only_an_externally_displaced_window_and_absorbs_the_echo() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    for window_id in [WindowId(1), WindowId(2), WindowId(3)] {
        host.on_window_fact(WindowFactChange::Moved(window_id));
        host.on_window_fact(WindowFactChange::Resized(window_id));
    }
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();
    let tree = current_view(&host.engine).spine_tree();
    let layouts = tree.compute_layout(host.target_display().unwrap().visible_frame);
    let target = layouts[&tree.find_leaf(WindowId(2)).unwrap().0];
    let displaced = Rect::new(17.0, 31.0, target.size.width, target.size.height);
    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .frame = Some(displaced);

    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    assert!(writer.writes().borrow().is_empty(), "facts only mark dirty");
    host.on_tick();

    let geometry_writes = writer
        .writes()
        .borrow()
        .iter()
        .filter(|write| {
            matches!(
                write.kind,
                spool_testkit::ScriptedWriteKind::Place | spool_testkit::ScriptedWriteKind::Park
            )
        })
        .map(|write| write.window_id)
        .collect::<Vec<_>>();
    assert_eq!(geometry_writes, vec![WindowId(2)]);
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    let dirty = host.scheduler.take_for_tick();
    assert!(
        dirty.is_none(),
        "Spool's own move echoes must not enqueue another reconcile: {:?}",
        dirty.map(|mark| mark.reasons().collect::<Vec<_>>())
    );
    host.on_window_fact(WindowFactChange::Resized(WindowId(2)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowResized)),
        "a move-only write must not swallow a later real resize"
    );
}

#[test]
fn scripted_resize_echo_does_not_swallow_a_later_real_move() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    for window_id in [WindowId(1), WindowId(2), WindowId(3)] {
        host.on_window_fact(WindowFactChange::Moved(window_id));
        host.on_window_fact(WindowFactChange::Resized(window_id));
    }
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();
    {
        let state = desktop.state();
        let mut state = state.borrow_mut();
        let window = state
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(2))
            .unwrap();
        let frame = window.frame.unwrap();
        window.frame = Some(Rect::new(
            frame.origin.x,
            frame.origin.y,
            frame.size.width - 40.0,
            frame.size.height,
        ));
    }

    host.on_window_fact(WindowFactChange::Resized(WindowId(2)));
    host.on_tick();

    assert_eq!(
        writer
            .writes()
            .borrow()
            .iter()
            .filter(|write| matches!(
                write.kind,
                spool_testkit::ScriptedWriteKind::Place | spool_testkit::ScriptedWriteKind::Park
            ))
            .map(|write| write.window_id)
            .collect::<Vec<_>>(),
        vec![WindowId(2)]
    );
    host.on_window_fact(WindowFactChange::Resized(WindowId(2)));
    host.on_window_fact(WindowFactChange::Resized(WindowId(2)));
    assert!(host.scheduler.take_for_tick().is_none());
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "a resize-only write must not swallow a later real move"
    );
}

#[test]
fn repeated_scripted_reconcile_has_zero_window_writes() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    writer.writes().borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        writer.writes().borrow().is_empty(),
        "repeated reconcile must not rewrite windows already at their target frames"
    );
}

/// A pass that could not read the display inventory read no membership fact,
/// so it is not a completed reconcile. Counting it would tell the user the
/// engine had converged while it is still retrying (ADR-0032 constraint 3).
/// The stable display failure still must not leave a membership retry mark:
/// the display/Space event sources own it.
#[test]
fn a_tick_without_a_readable_display_inventory_does_not_count_a_completed_reconcile() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;

    world.borrow_mut().fail_displays = true;
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles, completed_before,
        "a pass that read no membership fact is not a completed reconcile"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "visible display Spaces unreadable"),
        "the unreadable inventory is still diagnosed: {:?}",
        diagnostics.0.borrow()
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a stable display inventory failure must not schedule a membership retry"
    );
}

/// The complementary half: an unreadable membership read is a pass the engine
/// must retry, and it also must not count as completed.
#[test]
fn a_tick_with_unreadable_membership_facts_does_not_count_a_completed_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;

    world.borrow_mut().fail_windows = true;
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles, completed_before,
        "an unfinished pass is not a completed reconcile"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::ReconcileFactsUnreadable)),
        "an unreadable membership read still schedules the retry"
    );

    world.borrow_mut().fail_windows = false;
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles,
        completed_before + 1,
        "a readable pass counts"
    );
}

/// One Space's unreadable membership leaves the pass unfinished even though a
/// sibling Space was readable and still reconciled: the user must not be told
/// the whole pass converged, and the failed Space still owns the retry.
#[test]
fn a_tick_that_reads_only_some_visible_spaces_does_not_count_a_completed_reconcile() {
    let readable = WindowId(41);
    let unreadable = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(readable), live_window(unreadable)];
    world.borrow_mut().spaces =
        HashMap::from([(readable, vec![SpaceId(1)]), (unreadable, vec![SpaceId(2)])]);
    world.borrow_mut().displays = two_display_visible_spaces();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;
    let target = world.borrow().frames[&readable];

    world
        .borrow_mut()
        .frames
        .insert(readable, Rect::new(20.0, 40.0, 300.0, 220.0));
    world.borrow_mut().fail_windows_for_display = Some(DisplayId("right".into()));
    host.on_window_fact(WindowFactChange::Vanished(unreadable));
    host.on_tick();

    assert_eq!(
        host.completed_reconciles, completed_before,
        "a pass that read only some Spaces is not a completed reconcile"
    );
    assert_eq!(
        world.borrow().frames.get(&readable).copied(),
        Some(target),
        "the readable Space still reconciles its membership and layout"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::ReconcileFactsUnreadable)),
        "the unreadable Space still owns the retry"
    );
}

/// Manual Reconcile must not answer `ran` when the membership read failed.
/// The failed pass is deferred, not dropped: the scheduler keeps a retry mark
/// so the next engine loop re-reads through the snapshot gate, and the caller
/// is told the reconcile is retrying.
#[test]
fn manual_reconcile_retries_when_membership_facts_are_unreadable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();

    // Displace a window so a completed reconcile would have to write it.
    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(20.0, 40.0, 300.0, 220.0));
    world.borrow().events.borrow_mut().clear();
    world.borrow_mut().fail_windows = true;
    let reconciles_before = host.completed_reconciles;

    assert_eq!(
        host.request_reconcile(),
        ManualReconcileOutcome::Retrying,
        "an unreadable membership must not be reported as a completed reconcile"
    );
    assert_eq!(
        host.completed_reconciles, reconciles_before,
        "an unfinished pass must not count as a completed reconcile"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "write:1"),
        "no layout may run for a Space whose membership facts could not be read"
    );

    let mark = host
        .scheduler
        .take_for_tick()
        .expect("an incomplete manual reconcile must schedule the retry");
    assert!(mark.contains(spool_domain::DirtyReason::ReconcileFactsUnreadable));
    host.scheduler.requeue_for_tick(mark);

    world.borrow_mut().fail_windows = false;
    let retry_baseline = host.completed_reconciles;
    host.on_tick();
    assert_eq!(host.completed_reconciles, retry_baseline + 1);
    assert!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "write:1" || event == "animated-write:1"),
        "the retry reconciles membership and writes the displaced window"
    );
}

/// A Manual Reconcile that cannot read the display inventory never read a
/// membership fact either: it reports `Retrying` and leaves the completion
/// count alone, without scheduling a membership retry the stable display
/// failure does not own.
#[test]
fn manual_reconcile_without_a_readable_display_inventory_stays_retrying_and_uncounted() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let completed_before = host.completed_reconciles;

    world.borrow_mut().fail_displays = true;

    assert_eq!(
        host.request_reconcile(),
        ManualReconcileOutcome::Retrying,
        "a pass that read no membership fact did not finish"
    );
    assert_eq!(
        host.completed_reconciles, completed_before,
        "an unfinished pass must not count as a completed reconcile"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the stable display failure must not leave a membership retry mark"
    );
}

/// The RM-RECON-001 probe asserts that one Manual Reconcile request adds
/// exactly one completed reconcile. A manual pass therefore re-reads through
/// the snapshot gate inside the same request instead of leaving the retry for
/// the engine loop to count as another reconcile.
#[test]
fn manual_reconcile_rereads_membership_inside_the_request() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();

    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(20.0, 40.0, 300.0, 220.0));
    world.borrow().events.borrow_mut().clear();
    let visible_frame = host.target_display().unwrap().visible_frame;
    let expected = {
        let tree = current_view(&host.engine).spine_tree();
        let layouts = tree.compute_layout(visible_frame);
        let node_id = tree.find_leaf(WindowId(1)).unwrap().0;
        layouts[&node_id]
    };
    let ensures_before = world.borrow().snapshot_ensures;
    {
        let mut world = world.borrow_mut();
        // The first bounded wait still sees the invalidated generation; the
        // next one publishes before the read.
        world.fail_windows_until_ensure_count = ensures_before + 2;
    }

    let reconciles_before = host.completed_reconciles;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        host.completed_reconciles,
        reconciles_before + 1,
        "the retry stays inside the one manual request"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before + 2,
        "the manual request re-reads instead of trusting the invalidated generation"
    );
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)).copied(),
        Some(expected),
        "the successful re-read applies the displaced window at its target frame"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a manual re-read that succeeds must not leave an automatic retry mark"
    );
}

/// A Manual Reconcile whose first pass reads every fact it needs must stop
/// there: the bounded re-read exists only for an unfinished pass, so a healthy
/// request pays for exactly one snapshot generation.
#[test]
fn manual_reconcile_that_finishes_first_time_reads_one_snapshot_generation() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    let ensures_before = world.borrow().snapshot_ensures;
    let commits_before = world.borrow().snapshot_commits;
    let reconciles_before = host.completed_reconciles;

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before + 1,
        "a completed first pass must not spend a second bounded snapshot wait"
    );
    assert_eq!(
        world.borrow().snapshot_commits,
        commits_before + 1,
        "the request releases the one generation it read"
    );
    assert_eq!(host.completed_reconciles, reconciles_before + 1);
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a completed manual reconcile leaves no retry mark"
    );
}

#[test]
fn manual_reconcile_keeps_layout_facts_of_an_unrelated_known_space() {
    let (mut host, world, _) = host_with_state();
    host.start();
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(WindowId(1))
            .is_some()
    );

    for window_id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(window_id));
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(8)]);
    }
    world.borrow_mut().space = SpaceId(8);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    for window_id in [WindowId(3), WindowId(4)] {
        assert!(
            host.engine
                .layout_memory_for_space(SpaceId(8))
                .unwrap()
                .interaction_rect(window_id)
                .is_some()
        );
    }

    world.borrow_mut().space = SpaceId(7);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(8)),
        vec![WindowId(3), WindowId(4)],
        "Manual Reconcile must leave members of an unrelated Known Space alone"
    );
    for window_id in [WindowId(3), WindowId(4)] {
        assert!(
            host.engine
                .layout_memory_for_space(SpaceId(8))
                .unwrap()
                .interaction_rect(window_id)
                .is_some(),
            "Manual Reconcile must not clear an unrelated Known Space's layout facts"
        );
    }
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(WindowId(1))
            .is_some(),
        "the current Known Space keeps its own layout facts"
    );
}

#[test]
fn manual_reconcile_queues_behind_a_gate_and_disabled_does_no_work() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.set_gate(ReconcileGate::Dragging, false);
    let reads = world.borrow().reads;
    let writes = world.borrow().writes;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Queued);
    assert_eq!(world.borrow().reads, reads);
    assert_eq!(world.borrow().writes, writes);

    host.set_gate(ReconcileGate::Dragging, true);
    assert_eq!(
        host.execute(EngineCommand::Toggle),
        EngineCommandResult::Toggled {
            tiling_enabled: false
        }
    );
    let reads = world.borrow().reads;
    let writes = world.borrow().writes;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Disabled);
    assert_eq!(world.borrow().reads, reads);
    assert_eq!(world.borrow().writes, writes);
}

#[test]
fn window_facts_only_mark_dirty_until_the_next_tick() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let reads = world.borrow().reads;
    host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
    assert_eq!(
        world.borrow().reads,
        reads,
        "the event itself must not reconcile"
    );
    host.on_tick();
    assert!(
        world.borrow().reads > reads,
        "the next tick runs the sync pass"
    );
}

/// Insert one newly appeared window into the fake world: live facts, Space
/// membership and the frame the WindowServer reports before any write.
fn add_appeared_window(
    world: &Rc<RefCell<TestWorld>>,
    window_id: WindowId,
    frame: Rect,
    spaces: Vec<SpaceId>,
) {
    let mut live = live_window(window_id);
    live.frame = Some(frame);
    let mut world = world.borrow_mut();
    world.windows.push(live);
    world.spaces.insert(window_id, spaces);
    world.frames.insert(window_id, frame);
}

/// The frame the fast path will write for `window_id`, taken from the chain a
/// reconcile of this window would build.
fn expected_target_frame(engine: &EngineState, window_id: WindowId, display: Rect) -> Rect {
    let mut probe = engine.clone();
    probe.ensure_space(SpaceId(7));
    probe.retile(&[WindowId(1), WindowId(2), window_id], display);
    let tree = current_view(&probe).spine_tree();
    let (node, _) = tree.find_leaf(window_id).unwrap();
    tree.compute_layout(display)[&node]
}

fn writes_to_window(world: &Rc<RefCell<TestWorld>>, window_id: WindowId) -> usize {
    world
        .borrow()
        .events
        .borrow()
        .iter()
        .filter(|event| *event == &format!("write:{}", window_id.0))
        .count()
}

#[test]
fn appeared_window_is_placed_from_a_single_live_read_before_the_next_tick() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    let default_frame = Rect::new(250.0, 180.0, 720.0, 520.0);
    add_appeared_window(&world, window_id, default_frame, vec![SpaceId(7)]);
    let display = host.target_display().unwrap().visible_frame;
    let snapshot_reads_before = world.borrow().reads;
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before + 1,
        "the appearance itself writes the window, without waiting for a tick"
    );
    assert_eq!(
        world.borrow().reads,
        snapshot_reads_before,
        "the fast path reads one named window, never the snapshot inventory"
    );
    let tree = current_view(&host.engine).spine_tree();
    let node = tree
        .find_leaf(window_id)
        .map(|(node_id, _)| node_id)
        .expect("the new window joins the current chain");
    assert_eq!(
        world.borrow().frames[&window_id],
        tree.compute_layout(display)[&node],
        "the fast-path frame is exactly the chain's target for this window"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowAppeared)),
        "the settled pass is still scheduled as the correction"
    );
}

#[test]
fn the_settled_pass_after_a_fast_path_write_does_not_write_the_window_again() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );

    host.on_window_fact(WindowFactChange::Appeared(window_id));
    assert_eq!(writes_to_window(&world, window_id), 1);
    let writes_before_tick = world.borrow().writes;

    host.on_tick();

    assert_eq!(
        writes_to_window(&world, window_id),
        1,
        "the settled pass finds the window at the frame the fast path wrote"
    );
    // Neighbours still reflow: the single-window write does not pretend to
    // have moved the rest of the chain.
    assert!(
        world.borrow().writes > writes_before_tick,
        "the chain's other windows are written by the settled pass"
    );
}

#[test]
fn a_known_window_reannounced_as_appeared_is_not_written_again() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    let writes_before = world.borrow().writes;

    // A Space change re-registers observation and announces the windows that
    // became enumerable, including ones already at their target.
    host.on_window_fact(WindowFactChange::Appeared(WindowId(1)));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "an already-placed window owes no fast-path write"
    );
}

#[test]
fn an_unreadable_appeared_window_defers_to_the_reconcile() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world.borrow_mut().fail_live_window_for = Some(window_id);
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "a read failure never becomes a write attempt"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("appeared window fast path deferred")),
        "the fallback is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowAppeared)),
        "the reconcile still owns the window"
    );

    world.borrow_mut().fail_live_window_for = None;
    host.on_tick();

    assert!(
        host.engine.contains_window_in_space(SpaceId(7), window_id),
        "the fallback reconcile still adopts the window"
    );
    let display = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.engine).spine_tree();
    let node = tree
        .find_leaf(window_id)
        .map(|(node_id, _)| node_id)
        .unwrap();
    assert_eq!(
        world.borrow().frames[&window_id],
        tree.compute_layout(display)[&node],
        "the reconcile lands the same frame the fast path would have"
    );
}

#[test]
fn an_appeared_window_the_classifier_does_not_tile_is_never_written() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == window_id)
        .unwrap()
        .subrole = Some(["AX", "Dialog"].concat());
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "a floating window owes no tiled frame write"
    );
    assert!(
        host.engine.is_floating_container(window_id),
        "the same classification the reconcile would apply happened now"
    );
    assert!(
        !current_view(&host.engine)
            .window_chain()
            .contains(window_id),
        "a floating window never joins the Window Chain"
    );
}

#[test]
fn an_appeared_window_on_an_invisible_space_is_not_written() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(8)],
    );
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "a window whose Space no display shows is left alone"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| event
            .message
            .contains("window on a Space that is not visible")),
        "the skip is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn unreadable_membership_places_the_appeared_window_by_display_geometry() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world.borrow_mut().fail_spaces_for = Some(window_id);
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before + 1,
        "the largest-overlap display is the geometry fallback"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("window Space membership unreadable")),
        "the fallback is diagnosed: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn an_appeared_window_that_cannot_fit_is_parked_from_its_live_limits() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    // A Slot this narrow cannot hold the application's minimum width, so the
    // settled pass would cover it with a stand-in and park the real window.
    world.borrow_mut().limits.insert(
        window_id,
        WindowLimits {
            min_width: Some(900.0),
            min_height: Some(700.0),
            ..WindowLimits::unconstrained()
        },
    );
    let display = host.target_display().unwrap().visible_frame;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    let parked = world.borrow().frames[&window_id];
    assert!(
        !spool_domain::frame_is_visible(parked, &[display]),
        "the real window is parked instead of staying on its default frame: {parked:?}"
    );
    let view = current_view(&host.engine);
    let tree = view.spine_tree();
    let node = tree
        .find_leaf(window_id)
        .map(|(node_id, _)| node_id)
        .unwrap();
    let container = tree.compute_layout(display)[&node];
    assert!(
        container.size.width < 900.0,
        "the fixture really is below the application's minimum"
    );
}

#[test]
fn an_appeared_window_that_cannot_fit_is_covered_before_it_is_parked() {
    let stand_ins = RecordingEngineStandIns::default();
    let presentations = Rc::clone(&stand_ins.presentations);
    let registered = Rc::clone(&stand_ins.registered);
    let (mut host, world, _) = host_with_state_and_stand_ins(Box::new(stand_ins));
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world.borrow_mut().limits.insert(
        window_id,
        WindowLimits {
            min_width: Some(900.0),
            min_height: Some(700.0),
            ..WindowLimits::unconstrained()
        },
    );

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    let presented = presentations
        .borrow()
        .iter()
        .find(|(window, _, _)| *window == window_id)
        .cloned();
    let (_, cover_rect, _) =
        presented.expect("the Slot is covered before the real window is parked");
    assert!(
        spool_domain::frame_is_visible(cover_rect, &[host.target_display().unwrap().visible_frame]),
        "the cover sits in the Slot, not at the offscreen park frame: {cover_rect:?}"
    );
    assert!(
        registered
            .borrow()
            .iter()
            .any(|(window, _)| *window == window_id),
        "the cover is registered for a snapshot, as a settled pass would"
    );
    // Cover first, park second: a park before the cover would expose the Slot.
    assert!(
        presentations
            .borrow()
            .iter()
            .any(|(window, _, _)| *window == window_id),
        "the cover was presented in the same call as the park"
    );
}

#[test]
fn the_fast_path_judges_geometry_by_windowserver_bounds_not_the_ax_frame() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    // Accessibility already echoes the frame Spool is about to ask for, while
    // the compositor still shows the application's default frame. Judging by
    // the AX frame would conclude "already in place" and skip the write the
    // user needs; the WindowServer bounds are what the decision must use.
    //
    // The target is computed from the chain the fast path will create, so it
    // is the frame the write is about to request.
    let display = host.target_display().unwrap().visible_frame;
    let default_frame = Rect::new(250.0, 180.0, 720.0, 520.0);
    {
        let mut world = world.borrow_mut();
        world
            .windows
            .iter_mut()
            .find(|live| live.id() == window_id)
            .unwrap()
            .frame = Some(expected_target_frame(&host.engine, window_id, display));
        world.frames.insert(window_id, default_frame);
        world.window_server_frames.insert(window_id, default_frame);
    }
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before + 1,
        "the stale AX echo must not make the compositor's default frame look placed"
    );
}

#[test]
fn the_fast_path_runs_without_waiting_for_a_snapshot_generation() {
    let (mut host, world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    // A whole-session capture is outstanding: every generation-gated read
    // fails until a caller waits, which is the 1.1s tail this path exists to
    // bypass. The fast path must still place the window.
    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    world.borrow_mut().fail_live_until_snapshot_ensured = true;
    let ensures_before = world.borrow().snapshot_ensures;
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before,
        "the fast path never waits for the snapshot generation"
    );
    assert_eq!(
        world.borrow().writes,
        writes_before + 1,
        "the window is placed while the generation is still invalidated"
    );
}

#[test]
fn a_rule_that_claims_the_window_before_the_fast_path_keeps_it_out_of_the_chain() {
    let (mut host, world, _) = host_with_state();
    // Rules are installed before the first reconcile so the
    // `adoptExisting = false` baseline closes only the windows that already
    // existed. A rule installed later would treat the new window as existing
    // too, which is a different case (covered by the next test).
    host.set_rule_set(spool_domain::RuleSet {
        enabled: true,
        adopt_existing: false,
        rules: vec![spool_domain::WindowRule {
            name: Some("float synthetic".into()),
            matches: spool_domain::RuleMatch {
                app_name: Some("Synthetic".into()),
                ..Default::default()
            },
            action: spool_domain::RuleAction::Floating,
        }],
    });
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    add_appeared_window(
        &world,
        window_id,
        Rect::new(250.0, 180.0, 720.0, 520.0),
        vec![SpaceId(7)],
    );
    let writes_before = world.borrow().writes;

    host.on_window_fact(WindowFactChange::Appeared(window_id));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "a rule-floating window owes no tiled write, not even on the fast path"
    );
    assert!(
        host.engine.is_floating_container(window_id),
        "the rule's verdict is what classification saw"
    );
    assert!(
        !current_view(&host.engine)
            .window_chain()
            .contains(window_id),
        "the window never joins the Window Chain"
    );
}

#[test]
fn adopt_existing_false_keeps_a_pre_existing_window_out_of_the_fast_path() {
    let (mut host, world, _) = host_with_state();
    // The window exists before the daemon's rule baseline is taken, so
    // `adoptExisting = false` must leave it to the ordinary classifier rather
    // than let the fast path apply a rule to it on a re-announcement.
    host.set_rule_set(spool_domain::RuleSet {
        enabled: true,
        adopt_existing: false,
        rules: vec![spool_domain::WindowRule {
            name: Some("ignore".into()),
            matches: spool_domain::RuleMatch {
                app_name: Some("Synthetic".into()),
                ..Default::default()
            },
            action: spool_domain::RuleAction::Ignore,
        }],
    });
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    // Window 1 was in the startup inventory. Its second announcement is what a
    // Space change produces, not a new window.
    let writes_before = world.borrow().writes;
    host.on_window_fact(WindowFactChange::Appeared(WindowId(1)));

    assert_eq!(
        world.borrow().writes,
        writes_before,
        "an already-placed window owes no write"
    );
    assert!(
        !host.engine.is_floating_container(WindowId(1)),
        "the ignore rule never ran for a window the baseline already closed"
    );
    assert!(
        current_view(&host.engine)
            .window_chain()
            .contains(WindowId(1)),
        "the pre-existing window keeps its Chain slot"
    );
}

#[test]
fn external_geometry_membership_and_system_events_each_mark_dirty() {
    let (mut host, _world, _) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    for (fact, reason) in [
        (
            WindowFactChange::Moved(WindowId(1)),
            spool_domain::DirtyReason::WindowMoved,
        ),
        (
            WindowFactChange::Resized(WindowId(2)),
            spool_domain::DirtyReason::WindowResized,
        ),
        (
            WindowFactChange::Appeared(WindowId(3)),
            spool_domain::DirtyReason::WindowAppeared,
        ),
        (
            WindowFactChange::Vanished(WindowId(3)),
            spool_domain::DirtyReason::WindowVanished,
        ),
    ] {
        host.on_window_fact(fact);
        assert!(
            host.scheduler
                .take_for_tick()
                .is_some_and(|mark| mark.contains(reason))
        );
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| { mark.contains(spool_domain::DirtyReason::SpaceChanged) })
    );
}

#[test]
fn switching_spaces_keeps_each_tree_and_ratios_then_reconciles_new_members() {
    let (mut host, world, _) = host_with_state();
    host.start();
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    let space_one_tree = current_view(&host.engine).spine_tree().clone();

    for window_id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(window_id));
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(8)]);
    }
    world.borrow_mut().space = SpaceId(8);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(3), WindowId(4)]
    );

    let root = current_view(&host.engine)
        .spine_tree()
        .root()
        .unwrap()
        .clone();
    world.borrow_mut().windows.push(live_window(WindowId(5)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(5), vec![SpaceId(8)]);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        current_view(&host.engine).spine_tree().root().unwrap().id(),
        root.id()
    );
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(3), WindowId(4), WindowId(5)]
    );

    world.borrow_mut().space = SpaceId(7);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(current_view(&host.engine).spine_tree(), space_one_tree);
}

#[test]
fn reconcile_evicts_a_window_that_floats_in_a_background_known_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    // The window belongs to both Spaces, so the background Space keeps it in
    // its own membership. What reconcile must drop is the stale Floating Layer
    // entry: the window is showing in the current Space, not there.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(7), SpaceId(8)]);
    host.start();
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(1)]
    );

    host.engine.ensure_space(SpaceId(8));
    assert!(
        host.engine
            .insert_floating_into_initialized_space(SpaceId(8), WindowId(1))
    );
    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .is_some_and(|layer| layer.contains(WindowId(1)))
    );

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .is_some_and(|layer| !layer.contains(WindowId(1))),
        "a window reconciled into the current Known Space must not stay floating in a background one"
    );
    assert!(
        host.engine
            .contains_window_in_space(SpaceId(7), WindowId(1)),
        "the current Known Space keeps the window"
    );
}

#[test]
fn hidden_and_minimized_windows_release_their_slot_and_rejoin() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().windows[0].is_hidden = true;
    world.borrow_mut().windows[0].window.is_on_screen = false;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        !current_view(&host.engine)
            .spine_tree()
            .all_window_ids()
            .contains(&WindowId(1))
    );

    world.borrow_mut().windows[0].is_hidden = false;
    world.borrow_mut().windows[0].window.is_on_screen = true;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        current_view(&host.engine)
            .spine_tree()
            .all_window_ids()
            .contains(&WindowId(1))
    );

    world.borrow_mut().windows[0].is_minimized = true;
    world.borrow_mut().windows[0].window.is_on_screen = false;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        !current_view(&host.engine)
            .spine_tree()
            .all_window_ids()
            .contains(&WindowId(1))
    );
}

#[test]
fn scripted_desktop_restores_hidden_window_to_its_original_slot_and_activates_it() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();

    desktop.state().borrow_mut().windows[1].is_hidden = true;
    desktop.state().borrow_mut().windows[1].window.is_on_screen = false;
    let writes_before_hide = writer.writes().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(3)]
    );
    assert!(
        writer.writes().borrow()[writes_before_hide..]
            .iter()
            .all(|write| write.window_id != WindowId(2)),
        "a hidden window must not receive a layout write"
    );

    desktop.state().borrow_mut().windows[1].is_hidden = false;
    desktop.state().borrow_mut().windows[1].window.is_on_screen = true;
    let writes_before_restore = writer.writes().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert!(
        writer.writes().borrow()[writes_before_restore..]
            .iter()
            .any(|write| {
                write.window_id == WindowId(2)
                    && write.kind == spool_testkit::ScriptedWriteKind::Activate
            }),
        "the restored window must receive focus"
    );
}

#[test]
fn scripted_desktop_non_writable_window_states_leave_the_chain_without_layout_writes() {
    for state in [
        "hidden",
        "offscreen",
        "minimized",
        "fullscreen",
        "other-space",
    ] {
        let scenario = scripted_scenario(&[1, 2, 3]);
        let desktop = scenario.desktop.clone();
        let writer = scenario.writer.clone();
        let mut host =
            host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
        host.start();

        {
            let desktop_state = desktop.state();
            let mut desktop = desktop_state.borrow_mut();
            match state {
                "hidden" => desktop.windows[1].is_hidden = true,
                "offscreen" => desktop.windows[1].window.is_on_screen = false,
                "minimized" => desktop.windows[1].is_minimized = true,
                "fullscreen" => desktop.windows[1].is_full_screen = true,
                "other-space" => {
                    desktop.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
                }
                _ => unreachable!(),
            }
        }
        let writes_before = writer.writes().borrow().len();
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

        assert_eq!(
            payload_window_ids(&host, "1"),
            vec![WindowId(1), WindowId(3)],
            "{state} window must leave the Window Chain"
        );
        assert!(
            !host.engine.managed_window_ids().contains(&WindowId(2)),
            "{state} window must leave managed targets"
        );
        assert!(
            writer.writes().borrow()[writes_before..]
                .iter()
                .all(|write| write.window_id != WindowId(2)),
            "{state} window must not receive a layout write"
        );
    }
}

#[test]
fn scripted_desktop_hidden_window_leaves_a_background_known_space() {
    let scenario = scripted_scenario(&[1, 2]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    {
        let desktop_state = desktop.state();
        let mut desktop = desktop_state.borrow_mut();
        desktop.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
    }
    host.engine.ensure_space(SpaceId(2));
    assert!(host.engine.insert_into_initialized_space(
        SpaceId(2),
        WindowId(2),
        Rect::new(0.0, 25.0, 1440.0, 850.0),
    ));
    desktop.state().borrow_mut().windows[1].is_hidden = true;
    desktop.state().borrow_mut().windows[1].window.is_on_screen = false;
    let writes_before = writer.writes().borrow().len();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert!(
        !host
            .engine
            .window_ids_for_space(SpaceId(2))
            .contains(&WindowId(2)),
        "a hidden window must leave every Known Space it belonged to"
    );
    assert!(
        writer.writes().borrow()[writes_before..]
            .iter()
            .all(|write| write.window_id != WindowId(2))
    );
}

#[test]
fn scripted_desktop_closing_middle_window_reshapes_successor_with_the_slot_profile() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    let profile = spool_domain::SlotProfile::from_ratios(vec![0.3, 0.4]).unwrap();
    host.engine.set_slot_profile(SpaceId(1), profile.clone());
    host.engine.set_focused_window(Some(WindowId(2)));

    desktop
        .state()
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(2));
    let writes_before = writer.writes().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(3)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
    assert_eq!(
        host.engine.current_space_view().unwrap().slot_profile(),
        &profile,
        "the profile belongs to slots, not to the windows that occupy them"
    );
    let successor_frame = writer.writes().borrow()[writes_before..]
        .iter()
        .rev()
        .find(|write| {
            write.window_id == WindowId(3) && write.kind == spool_testkit::ScriptedWriteKind::Place
        })
        .and_then(|write| write.frame);
    let successor_frame = successor_frame.expect("the successor receives a new frame");
    assert!((successor_frame.origin.x - 438.0).abs() < 1e-9);
    assert!((successor_frame.origin.y - 31.0).abs() < 1e-9);
    assert!((successor_frame.size.width - 996.0).abs() < 1e-9);
    assert!((successor_frame.size.height - 838.0).abs() < 1e-9);
}

#[test]
fn scripted_desktop_focus_falls_back_to_successor_then_predecessor() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.engine.set_focused_window(Some(WindowId(2)));
    desktop.state().borrow_mut().windows[1].is_hidden = true;
    desktop.state().borrow_mut().windows[1].window.is_on_screen = false;

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));

    desktop.state().borrow_mut().windows[1].is_hidden = false;
    desktop.state().borrow_mut().windows[1].window.is_on_screen = true;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3)]
    );
    host.engine.set_focused_window(Some(WindowId(3)));
    desktop.state().borrow_mut().windows[2].is_hidden = true;
    desktop.state().borrow_mut().windows[2].window.is_on_screen = false;

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
}

#[test]
fn scripted_desktop_restores_a_window_to_its_original_slot_across_known_spaces() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();

    {
        let desktop_state = desktop.state();
        let mut desktop = desktop_state.borrow_mut();
        desktop.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        desktop.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
        desktop.window_spaces.insert(WindowId(3), vec![SpaceId(1)]);
        desktop.current_space = SpaceId(2);
        desktop.displays[0].current_space = Some(SpaceId(2));
    }
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(1)),
        vec![WindowId(1), WindowId(3)]
    );
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(2)),
        vec![WindowId(2)]
    );

    {
        let desktop_state = desktop.state();
        let mut desktop = desktop_state.borrow_mut();
        desktop.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        desktop.current_space = SpaceId(1);
        desktop.displays[0].current_space = Some(SpaceId(1));
    }
    let writes_before_return = writer.writes().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(host.engine.current_space(), Some(SpaceId(1)));
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert!(
        !host
            .engine
            .window_ids_for_space(SpaceId(2))
            .contains(&WindowId(2))
    );
    assert!(
        writer.writes().borrow()[writes_before_return..]
            .iter()
            .any(|write| {
                write.window_id == WindowId(2)
                    && write.kind == spool_testkit::ScriptedWriteKind::Activate
            })
    );
}

#[test]
fn scripted_desktop_appends_restored_window_when_its_old_slot_is_out_of_bounds() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();

    for index in [2, 1, 0] {
        desktop.state().borrow_mut().windows[index].is_hidden = true;
        desktop.state().borrow_mut().windows[index]
            .window
            .is_on_screen = false;
        assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    }
    assert!(payload_window_ids(&host, "1").is_empty());

    desktop.state().borrow_mut().windows[2].is_hidden = false;
    desktop.state().borrow_mut().windows[2].window.is_on_screen = true;
    let writes_before_restore = writer.writes().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(payload_window_ids(&host, "1"), vec![WindowId(3)]);
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
    assert!(
        writer.writes().borrow()[writes_before_restore..]
            .iter()
            .any(|write| {
                write.window_id == WindowId(3)
                    && write.kind == spool_testkit::ScriptedWriteKind::Activate
            })
    );
}

#[test]
fn scripted_desktop_restores_multiple_windows_in_stable_first_seen_order() {
    let scenario = scripted_scenario(&[1, 2, 3, 4]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();

    for index in [2, 1] {
        desktop.state().borrow_mut().windows[index].is_hidden = true;
        desktop.state().borrow_mut().windows[index]
            .window
            .is_on_screen = false;
    }
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(4)]
    );

    for index in [1, 2] {
        desktop.state().borrow_mut().windows[index].is_hidden = false;
        desktop.state().borrow_mut().windows[index]
            .window
            .is_on_screen = true;
    }
    let writes_before_restore = writer.writes().borrow().len();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        payload_window_ids(&host, "1"),
        vec![WindowId(1), WindowId(2), WindowId(3), WindowId(4)]
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
    let restored_activations = writer.writes().borrow()[writes_before_restore..]
        .iter()
        .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Activate)
        .map(|write| write.window_id)
        .collect::<Vec<_>>();
    assert_eq!(restored_activations, vec![WindowId(2), WindowId(3)]);
}

#[test]
fn scripted_desktop_preserves_multiple_background_slots_during_cross_space_restore() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    {
        let desktop_state = desktop.state();
        let mut desktop = desktop_state.borrow_mut();
        desktop.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        desktop.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
        desktop.window_spaces.insert(WindowId(3), vec![SpaceId(2)]);
    }
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.engine.ensure_space(SpaceId(2));
    assert!(host.engine.insert_into_initialized_space(
        SpaceId(2),
        WindowId(2),
        Rect::new(0.0, 25.0, 1440.0, 850.0),
    ));
    assert!(host.engine.insert_into_initialized_space(
        SpaceId(2),
        WindowId(3),
        Rect::new(0.0, 25.0, 1440.0, 850.0),
    ));

    {
        let desktop_state = desktop.state();
        let mut desktop = desktop_state.borrow_mut();
        desktop.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
        desktop.window_spaces.insert(WindowId(3), vec![SpaceId(1)]);
    }
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(1)),
        vec![WindowId(1), WindowId(2), WindowId(3)]
    );

    {
        let desktop_state = desktop.state();
        let mut desktop = desktop_state.borrow_mut();
        desktop.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
        desktop.window_spaces.insert(WindowId(3), vec![SpaceId(2)]);
        desktop.current_space = SpaceId(2);
        desktop.displays[0].current_space = Some(SpaceId(2));
    }
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    assert_eq!(
        payload_window_ids(&host, "2"),
        vec![WindowId(2), WindowId(3)],
        "windows moved from the same background chain must retain their original slots"
    );
}

#[test]
fn unreadable_visible_window_does_not_prevent_adopting_readable_windows() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().fail_live_window_for = Some(WindowId(1));

    host.start();

    let managed = host.engine.managed_window_ids();
    assert!(managed.contains(&WindowId(2)));
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window fact unreadable"
            && event.fields.get("window") == Some(&"1".into())
    }));
}

#[test]
fn unreadable_space_membership_is_diagnosed_not_treated_as_empty() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().fail_spaces_for = Some(WindowId(1));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        current_view(&host.engine)
            .spine_tree()
            .all_window_ids()
            .contains(&WindowId(1)),
        "a read failure is not evidence that the window left"
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.fields.get("window") == Some(&"1".into())
    }));
}

#[test]
fn manual_reconcile_preserves_tree_ratios_while_correcting_members_and_geometry() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let leaf_a = spool_domain::ContainerNode::leaf(spool_domain::NodeId(101), WindowId(1));
    let leaf_b = spool_domain::ContainerNode::leaf(spool_domain::NodeId(102), WindowId(2));
    let root = spool_domain::ContainerNode::Split {
        id: spool_domain::NodeId(103),
        orientation: SplitOrientation::Horizontal,
        children: vec![leaf_a.clone(), leaf_b],
        ratios: vec![0.35, 0.65],
    };
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().tiled(root.clone()),
    );
    let imported_tree = current_view(&host.engine).spine_tree();
    let imported_leaf = imported_tree.find_leaf(WindowId(1)).unwrap().0;
    let initial_expected =
        imported_tree.compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&imported_leaf];
    world.borrow_mut().frames.insert(
        WindowId(1),
        Rect::new(
            initial_expected.origin.x + 80.0,
            initial_expected.origin.y,
            initial_expected.size.width,
            initial_expected.size.height,
        ),
    );
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    let profile = current_view(&host.engine).slot_profile();
    assert!((profile.ratio(0) - 0.35).abs() < 1e-12);
    assert!(
        current_view(&host.engine)
            .spine_tree()
            .find_leaf(WindowId(3))
            .is_some()
    );
    let corrected_leaf = current_view(&host.engine)
        .spine_tree()
        .find_leaf(WindowId(1))
        .unwrap()
        .0;
    let corrected = current_view(&host.engine)
        .spine_tree()
        .compute_layout(Rect::new(0.0, 25.0, 1000.0, 750.0))[&corrected_leaf];
    assert_eq!(world.borrow().frames[&WindowId(1)], corrected);
}

#[test]
fn a_permanently_clamped_window_stops_being_rewritten_and_reports_once() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let expected = world.borrow().frames[&WindowId(1)];
    let clamped = Rect::new(
        expected.origin.x - 100.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), clamped);
    world.borrow_mut().clamp_frames_to = Some(clamped);

    // Every application answer arrives as a new `Moved` fact, exactly like the
    // write's own echo does in production, so the engine keeps reconciling.
    for _ in 0..12 {
        host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
        host.on_tick();
    }
    let writes_at_rest = world.borrow().writes;

    for _ in 0..5 {
        host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
        host.on_tick();
    }

    assert_eq!(
        world.borrow().writes,
        writes_at_rest,
        "a settled clamp must not keep rewriting the same target"
    );
    let events = diagnostics.0.borrow();
    let terminals = events
        .iter()
        .filter(|event| event.message == "window frame stays clamped after repeated writes")
        .collect::<Vec<_>>();
    assert_eq!(
        terminals.len(),
        1,
        "the give-up is one terminal line, not one per pass: {events:?}"
    );
    assert_eq!(
        terminals[0].fields.get("giveUpReason").map(String::as_str),
        Some("application-clamped")
    );
    assert_eq!(
        terminals[0].fields.get("retryDecision").map(String::as_str),
        Some("stop")
    );
    assert_eq!(
        terminals[0].fields.get("window").map(String::as_str),
        Some("1")
    );
    let retries = events
        .iter()
        .filter(|event| event.message == "window frame not as requested on consecutive passes")
        .map(|event| {
            event
                .fields
                .get("retryStreak")
                .and_then(|streak| streak.parse::<usize>().ok())
                .expect("every retry names its streak")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        retries,
        (1..4).collect::<Vec<_>>(),
        "the streak is bounded by CLAMPED_RETRY_LIMIT and never reaches the 54 seen on the real machine"
    );
    assert!(
        events
            .iter()
            .filter(|event| event.message.contains("frame"))
            .all(
                |event| event.message != "window frame stays clamped after repeated writes"
                    || event.fields.get("retryDecision").map(String::as_str) == Some("stop")
            ),
        "no retry line follows the terminal one"
    );
}

#[test]
fn a_queued_manual_reconcile_also_rearms_a_clamped_window() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let expected = world.borrow().frames[&WindowId(1)];
    let clamped = Rect::new(
        expected.origin.x + 100.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), clamped);
    world.borrow_mut().clamp_frames_to = Some(clamped);

    for _ in 0..8 {
        host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
        host.on_tick();
    }
    let writes_at_rest = world.borrow().writes;

    // The user asks for a reconcile while a gesture gate is closed: the pass
    // runs on the next engine loop, and it must still be the user's request.
    host.set_gate(ReconcileGate::Dragging, false);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Queued);
    world.borrow_mut().clamp_frames_to = None;
    host.set_gate(ReconcileGate::Dragging, true);
    host.on_tick();

    assert!(
        world.borrow().writes > writes_at_rest,
        "the queued manual reconcile rewrites the window the bound had silenced"
    );
    assert_eq!(world.borrow().frames[&WindowId(1)], expected);
    let events = diagnostics.0.borrow();
    assert!(
        events.iter().all(|event| event.message
            != "window frame not as requested on consecutive passes"
            || event.fields.get("retryStreak").map(String::as_str) != Some("5")),
        "a re-armed window starts a fresh bounded episode: {events:?}"
    );
}

#[test]
fn manual_reconcile_corrects_geometry_after_a_transient_clamp() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let expected = world.borrow().frames[&WindowId(1)];
    let clamped = Rect::new(
        expected.origin.x + 100.0,
        expected.origin.y,
        expected.size.width,
        expected.size.height,
    );
    world.borrow_mut().frames.insert(WindowId(1), clamped);
    world.borrow_mut().clamp_frames_to = Some(clamped);

    for _ in 0..2 {
        host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
        host.on_tick();
    }
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window frame not as requested on consecutive passes"
    }));
    world.borrow_mut().clamp_frames_to = None;
    let writes = world.borrow().writes;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(world.borrow().writes > writes);
    assert_eq!(world.borrow().frames[&WindowId(1)], expected);
}

#[test]
fn a_space_switch_preserves_each_spaces_stand_ins_for_reuse() {
    let first = WindowId(1);
    let second = WindowId(2);
    let world = TestWorld {
        windows: vec![live_window(first), live_window(second)],
        window_limits_availability: spool_domain::WindowLimitsAvailability::Unknown,
        limits: HashMap::from([
            (
                first,
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            ),
            (
                second,
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            ),
        ]),
        frames: HashMap::new(),
        spaces: HashMap::from([(first, vec![SpaceId(7)]), (second, vec![SpaceId(8)])]),
        space: SpaceId(7),
        reads: 0,
        live_read_ids: Vec::new(),
        limits_reads: 0,
        writes: 0,
        interactive_writes: 0,
        fail_spaces_for: None,
        fail_live_window_for: None,
        fail_live_until_snapshot_ensured: false,
        fail_live_after_write_for: None,
        fail_displays: false,
        fail_displays_for_reads: Cell::new(0),
        fail_windows_for_display: None,
        fail_active_space: false,
        fail_windows: false,
        fail_windows_until_snapshot_ensured: false,
        fail_windows_until_ensure_count: 0,
        cg_inventory_readable: false,
        clamp_frames_to: None,
        reject_writes_for: None,
        reject_activation_for: None,
        vanish_activation_for: None,
        vanish_all_activations: false,
        reject_pointer_writes: false,
        ignore_space_filter_for_display_enumeration: false,
        activated: Vec::new(),
        raised: Vec::new(),
        backdrop: Vec::new(),
        backdrop_spaces: Vec::new(),
        pointer: Point::new(0.0, 0.0),
        hit_test_order: Vec::new(),
        fail_hit_test_order: false,
        displays: Vec::new(),
        focused_window: None,
        fail_focused_window: false,
        focused_now: None,
        fail_focused_now: false,
        latest_focused: None,
        latest_window_facts: HashMap::new(),
        window_move_outcome: WindowSpaceMoveOutcome::Dispatched,
        move_window_limit: None,
        window_move_memberships: None,
        window_move_requests: Vec::new(),
        space_switch_requests: Vec::new(),
        space_switch_modes: Vec::new(),
        space_switch_origins: Vec::new(),
        space_switch_durations_ms: Vec::new(),
        activation_order: Vec::new(),
        switch_space_outcome: SpaceSwitchOutcome::Switched,
        snapshot_pending: false,
        snapshot_prepares: 0,
        snapshot_ensures: 0,
        snapshot_commits: 0,
        pinned_frames: None,
        bounds_reads: 0,
        ax_facts_missing: BTreeSet::new(),
        unlisted_windows: BTreeSet::new(),
        unlocatable_windows: BTreeSet::new(),
        off_space_writes: Vec::new(),
        window_server_frames: HashMap::new(),
        ignore_writes: false,
        control_capabilities: HashMap::new(),
        control_capability_reads: 0,
        minimize_attempts: Vec::new(),
        fullscreen_attempts: Vec::new(),
        reject_presses_for: None,
        closed: Vec::new(),
        events: Rc::new(RefCell::new(Vec::new())),
    };
    let state = Rc::new(RefCell::new(world));
    let standins = RecordingEngineStandIns::default();
    let events = standins.events.clone();
    let mut host = EngineHost::new(
        LayoutConfig {
            space_padding: spool_domain::LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            ..LayoutConfig::default()
        },
        EngineHostDependencies {
            desktop: TestDesktop(state.clone()),
            writer: TestWriter(state.clone()),
            diagnostics: TestDiagnostics::default(),
            desktop_diagnostics: TestDiagnostics::default(),
            standin_diagnostics: TestDiagnostics::default(),
            observer: Box::new(TestObserver::default()),
            events: Box::new(FakeSystemEvents::default()),
            pointer: Box::new(FakePointerInput::default()),
            stage_manager: Box::new(FakeStageManager::default()),
            ui: EngineUiPorts::new(
                Box::new(standins),
                Box::new(TestBackdrop(state.clone())),
                Box::new(TestInteraction),
            ),
            profile_store: crate::profile_store::SlotProfileStore::default(),
        },
    );

    host.start();
    state.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    state.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        events.borrow().as_slice(),
        &["present:1", "present:2"],
        "Space switches must reuse stand-ins instead of dismiss/recreate: {:?}",
        events.borrow()
    );
}

#[test]
fn space_switch_keeps_offscreen_inactive_space_standins_and_dismisses_only_on_vanish_restore_or_tiling_off()
 {
    let first = WindowId(1);
    let second = WindowId(2);
    let world = TestWorld {
        windows: vec![live_window(first), live_window(second)],
        window_limits_availability: spool_domain::WindowLimitsAvailability::Unknown,
        limits: HashMap::from([
            (
                first,
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            ),
            (
                second,
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            ),
        ]),
        frames: HashMap::new(),
        spaces: HashMap::from([(first, vec![SpaceId(7)]), (second, vec![SpaceId(8)])]),
        space: SpaceId(7),
        reads: 0,
        live_read_ids: Vec::new(),
        limits_reads: 0,
        writes: 0,
        interactive_writes: 0,
        fail_spaces_for: None,
        fail_live_window_for: None,
        fail_live_until_snapshot_ensured: false,
        fail_live_after_write_for: None,
        fail_displays: false,
        fail_displays_for_reads: Cell::new(0),
        fail_windows_for_display: None,
        fail_active_space: false,
        fail_windows: false,
        fail_windows_until_snapshot_ensured: false,
        fail_windows_until_ensure_count: 0,
        cg_inventory_readable: false,
        clamp_frames_to: None,
        reject_writes_for: None,
        reject_activation_for: None,
        vanish_activation_for: None,
        vanish_all_activations: false,
        reject_pointer_writes: false,
        ignore_space_filter_for_display_enumeration: false,
        activated: Vec::new(),
        raised: Vec::new(),
        backdrop: Vec::new(),
        backdrop_spaces: Vec::new(),
        pointer: Point::new(0.0, 0.0),
        hit_test_order: Vec::new(),
        fail_hit_test_order: false,
        displays: Vec::new(),
        focused_window: None,
        fail_focused_window: false,
        focused_now: None,
        fail_focused_now: false,
        latest_focused: None,
        latest_window_facts: HashMap::new(),
        window_move_outcome: WindowSpaceMoveOutcome::Dispatched,
        move_window_limit: None,
        window_move_memberships: None,
        window_move_requests: Vec::new(),
        space_switch_requests: Vec::new(),
        space_switch_modes: Vec::new(),
        space_switch_origins: Vec::new(),
        space_switch_durations_ms: Vec::new(),
        activation_order: Vec::new(),
        switch_space_outcome: SpaceSwitchOutcome::Switched,
        snapshot_pending: false,
        snapshot_prepares: 0,
        snapshot_ensures: 0,
        snapshot_commits: 0,
        pinned_frames: None,
        bounds_reads: 0,
        ax_facts_missing: BTreeSet::new(),
        unlisted_windows: BTreeSet::new(),
        unlocatable_windows: BTreeSet::new(),
        off_space_writes: Vec::new(),
        window_server_frames: HashMap::new(),
        ignore_writes: false,
        control_capabilities: HashMap::new(),
        control_capability_reads: 0,
        minimize_attempts: Vec::new(),
        fullscreen_attempts: Vec::new(),
        reject_presses_for: None,
        closed: Vec::new(),
        events: Rc::new(RefCell::new(Vec::new())),
    };
    let state = Rc::new(RefCell::new(world));
    let standins = RecordingEngineStandIns::default();
    let events = standins.events.clone();
    let visible_history = standins.visible_windows.clone();
    let mut host = EngineHost::new(
        LayoutConfig {
            space_padding: spool_domain::LayoutPadding {
                top: 0.0,
                bottom: 0.0,
                left: 0.0,
                right: 0.0,
            },
            ..LayoutConfig::default()
        },
        EngineHostDependencies {
            desktop: TestDesktop(state.clone()),
            writer: TestWriter(state.clone()),
            diagnostics: TestDiagnostics::default(),
            desktop_diagnostics: TestDiagnostics::default(),
            standin_diagnostics: TestDiagnostics::default(),
            observer: Box::new(TestObserver::default()),
            events: Box::new(FakeSystemEvents::default()),
            pointer: Box::new(FakePointerInput::default()),
            stage_manager: Box::new(FakeStageManager::default()),
            ui: EngineUiPorts::new(
                Box::new(standins),
                Box::new(TestBackdrop(state.clone())),
                Box::new(TestInteraction),
            ),
            profile_store: crate::profile_store::SlotProfileStore::default(),
        },
    );

    // Space 7 active: window 1 is on screen, window 2 is on inactive Space 8 (is_on_screen = false).
    state.borrow_mut().windows[1].window.is_on_screen = false;
    host.start();
    assert_eq!(events.borrow().as_slice(), &["present:1"]);
    assert_eq!(
        visible_history.borrow().last(),
        Some(&BTreeSet::from([first]))
    );

    // Switch to Space 8: WindowServer clears is_on_screen on Space 7 and sets it on Space 8.
    {
        let mut world = state.borrow_mut();
        world.space = SpaceId(8);
        world.windows[0].window.is_on_screen = false;
        world.windows[1].window.is_on_screen = true;
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        events.borrow().as_slice(),
        &["present:1", "present:2"],
        "inactive Space offscreen window must stay in its Space and keep its stand-in"
    );
    assert_eq!(
        visible_history.borrow().last(),
        Some(&BTreeSet::from([second]))
    );
    assert!(host.engine.contains_window_in_space(SpaceId(7), first));

    // Switch back to Space 7: neither Space's stand-in is dismissed or recreated.
    {
        let mut world = state.borrow_mut();
        world.space = SpaceId(7);
        world.windows[0].window.is_on_screen = true;
        world.windows[1].window.is_on_screen = false;
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(events.borrow().as_slice(), &["present:1", "present:2"]);
    assert_eq!(
        visible_history.borrow().last(),
        Some(&BTreeSet::from([first]))
    );

    // 1) Vanish real window on inactive Space 8 -> dismisses stand-in 2.
    state.borrow_mut().windows.retain(|w| w.id() != second);
    host.on_window_fact(WindowFactChange::Vanished(second));
    host.on_tick();
    assert_eq!(
        events.borrow().as_slice(),
        &["present:1", "present:2", "dismiss:2"]
    );

    // 2) Restore real window 1 -> places real window onscreen then dismisses stand-in 1.
    state
        .borrow_mut()
        .limits
        .insert(first, WindowLimits::unconstrained());
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert_eq!(
        events.borrow().as_slice(),
        &["present:1", "present:2", "dismiss:2", "dismiss:1"]
    );

    // Re-enter proxy and test 3) Tiling off -> restores parked window and dismisses stand-in.
    state.borrow_mut().limits.insert(
        first,
        WindowLimits {
            min_width: Some(1_500.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();
    assert_eq!(
        events.borrow().last().map(String::as_str),
        Some("present:1")
    );
    host.execute(EngineCommand::Toggle);
    assert_eq!(
        events.borrow().last().map(String::as_str),
        Some("dismiss:1")
    );
    let restored_frame = state.borrow().frames.get(&first).copied().unwrap();
    assert!(
        restored_frame.origin.x < 100.0,
        "tiling off must restore parked window onscreen: {restored_frame:?}"
    );
}

#[test]
fn toggling_a_parked_window_to_floating_restores_it_and_dismisses_its_standin() {
    let (mut host, world, standins) = {
        let first = WindowId(1);
        let world = TestWorld {
            windows: vec![live_window(first)],
            window_limits_availability: spool_domain::WindowLimitsAvailability::Unknown,
            limits: HashMap::from([(
                first,
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            )]),
            frames: HashMap::from([(first, Rect::new(20.0, 20.0, 1_500.0, 1_200.0))]),
            spaces: HashMap::from([(first, vec![SpaceId(7)])]),
            space: SpaceId(7),
            reads: 0,
            live_read_ids: Vec::new(),
            limits_reads: 0,
            writes: 0,
            interactive_writes: 0,
            fail_spaces_for: None,
            fail_live_window_for: None,
            fail_live_until_snapshot_ensured: false,
            fail_live_after_write_for: None,
            fail_displays: false,
            fail_displays_for_reads: Cell::new(0),
            fail_windows_for_display: None,
            fail_active_space: false,
            fail_windows: false,
            fail_windows_until_snapshot_ensured: false,
            fail_windows_until_ensure_count: 0,
            cg_inventory_readable: false,
            clamp_frames_to: None,
            reject_writes_for: None,
            reject_activation_for: None,
            vanish_activation_for: None,
            vanish_all_activations: false,
            reject_pointer_writes: false,
            ignore_space_filter_for_display_enumeration: false,
            activated: Vec::new(),
            raised: Vec::new(),
            backdrop: Vec::new(),
            backdrop_spaces: Vec::new(),
            pointer: Point::new(0.0, 0.0),
            hit_test_order: Vec::new(),
            fail_hit_test_order: false,
            displays: Vec::new(),
            focused_window: None,
            fail_focused_window: false,
            focused_now: None,
            fail_focused_now: false,
            latest_focused: None,
            latest_window_facts: HashMap::new(),
            window_move_outcome: WindowSpaceMoveOutcome::Dispatched,
            move_window_limit: None,
            window_move_memberships: None,
            window_move_requests: Vec::new(),
            space_switch_requests: Vec::new(),
            space_switch_modes: Vec::new(),
            space_switch_origins: Vec::new(),
            space_switch_durations_ms: Vec::new(),
            activation_order: Vec::new(),
            switch_space_outcome: SpaceSwitchOutcome::Switched,
            snapshot_pending: false,
            snapshot_prepares: 0,
            snapshot_ensures: 0,
            snapshot_commits: 0,
            pinned_frames: None,
            bounds_reads: 0,
            ax_facts_missing: BTreeSet::new(),
            unlisted_windows: BTreeSet::new(),
            unlocatable_windows: BTreeSet::new(),
            off_space_writes: Vec::new(),
            window_server_frames: HashMap::new(),
            ignore_writes: false,
            control_capabilities: HashMap::new(),
            control_capability_reads: 0,
            minimize_attempts: Vec::new(),
            fullscreen_attempts: Vec::new(),
            reject_presses_for: None,
            closed: Vec::new(),
            events: Rc::new(RefCell::new(Vec::new())),
        };
        let state = Rc::new(RefCell::new(world));
        let standins = RecordingEngineStandIns::default();
        let host = EngineHost::new(
            LayoutConfig::default(),
            EngineHostDependencies {
                desktop: TestDesktop(state.clone()),
                writer: TestWriter(state.clone()),
                diagnostics: TestDiagnostics::default(),
                desktop_diagnostics: TestDiagnostics::default(),
                standin_diagnostics: TestDiagnostics::default(),
                observer: Box::new(TestObserver::default()),
                events: Box::new(FakeSystemEvents::default()),
                pointer: Box::new(FakePointerInput::default()),
                stage_manager: Box::new(FakeStageManager::default()),
                ui: EngineUiPorts::new(
                    Box::new(standins.clone()),
                    Box::new(TestBackdrop(state.clone())),
                    Box::new(TestInteraction),
                ),
                profile_store: crate::profile_store::SlotProfileStore::default(),
            },
        );
        (host, state, standins)
    };

    host.start();
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
    assert!(host.engine.parks_real_window(WindowId(1)));

    let result = host.execute(EngineCommand::ToggleFloating);
    assert_eq!(
        result,
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    );
    assert!(!host.engine.parks_real_window(WindowId(1)));
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"]
    );
    let restored_frame = world.borrow().frames.get(&WindowId(1)).copied().unwrap();
    assert!(
        restored_frame.origin.x < 100.0,
        "floating toggle must restore parked window onscreen: {restored_frame:?}"
    );
}

#[test]
fn rescue_skips_the_engines_own_parked_window_and_moves_a_genuine_orphan() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(2_000.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.start();
    assert!(host.engine.parks_real_window(WindowId(1)));

    let orphan = live_window(WindowId(9));
    world.borrow_mut().windows.push(orphan);
    world
        .borrow_mut()
        .frames
        .insert(WindowId(9), Rect::new(2_000.0, 100.0, 500.0, 400.0));
    // The orphan is on the visible Space: rescue may move it.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);

    let outcome = host.rescue();
    assert_eq!(outcome, RescueOutcome::new(2, 2, 1, 1));
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        Rect::new(999.0, 774.0, 2000.0, 1_493.927_125_506_073)
    );
    assert!(world.borrow().frames[&WindowId(9)].origin.x < 1000.0);
    assert!(!diagnostics.0.borrow().iter().any(|event| {
        event.message == "window rescued from offscreen"
            && event.fields.get("window") == Some(&"1".to_string())
    }));
}

#[test]
fn startup_runs_orphan_rescue_before_the_initial_layout() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), offscreen);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(offscreen);
    }
    host.start();
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.message == "window rescued from offscreen"
            && event.fields.get("window") == Some(&"1".to_string())
    }));
}

#[test]
fn rescue_reports_an_unreadable_frame_instead_of_claiming_nothing_to_do() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().windows.push(live_window(WindowId(9)));
    let outcome = host.rescue();
    assert_eq!(outcome.scanned, 3);
    assert_eq!(outcome.unreadable(), 1);
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window frame unreadable during rescue"
            && event.fields.get("window") == Some(&"9".to_string())
    }));
}

#[test]
fn graceful_restore_counts_each_refused_window_exactly_once() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        for (window_id, frame) in [
            (WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0)),
            (WindowId(2), Rect::new(2_100.0, 100.0, 500.0, 400.0)),
        ] {
            world.frames.insert(window_id, frame);
            world
                .windows
                .iter_mut()
                .find(|window| window.id() == window_id)
                .unwrap()
                .window
                .cg_bounds = Some(frame);
        }
        world.reject_writes_for = Some(WindowId(2));
    }
    let before = diagnostics.0.borrow().len();
    assert_eq!(host.graceful_restore(), 1);
    assert_eq!(
        diagnostics
            .0
            .borrow()
            .iter()
            .skip(before)
            .filter(|event| {
                event.level == spool_domain::DiagnosticLevel::Error
                    && event.fields.get("window") == Some(&"2".to_string())
            })
            .count(),
        1
    );
    assert!(frame_is_visible(
        world.borrow().frames[&WindowId(1)],
        &[Rect::new(0.0, 25.0, 1000.0, 750.0)]
    ));
}

#[test]
fn graceful_restore_observes_the_writes_it_made_through_a_pinned_snapshot() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        for (window_id, frame) in [
            (WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0)),
            (WindowId(2), Rect::new(2_100.0, 100.0, 500.0, 400.0)),
        ] {
            world.frames.insert(window_id, frame);
            world
                .windows
                .iter_mut()
                .find(|window| window.id() == window_id)
                .unwrap()
                .window
                .cg_bounds = Some(frame);
        }
    }
    // Model the shutdown path pinning a generation before it restores: the
    // writes still land, but a readback through the pinned generation reports
    // the parked frames and every restored window is counted as unrestored.
    let pinned = world.borrow().frames.clone();
    world.borrow_mut().pinned_frames = Some(pinned);
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 0);

    let display = host.target_display().unwrap().visible_frame;
    for window_id in [WindowId(1), WindowId(2)] {
        let frame = world.borrow().frames[&window_id];
        assert!(
            frame_is_visible(frame, &[display]),
            "{window_id:?} is back on screen even though a generation was pinned first: {frame:?}"
        );
    }
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a restored window must not be reported as unrestored"
    );
}

/// Accessibility can fail to describe a window the WindowServer still knows
/// about while the window is on the visible Space (the snapshot is scoped to
/// what it enumerated, the generation may be stale, or permission is partial).
/// Landing must come from the WindowServer: waiting for an AX snapshot that
/// never describes the window would report every restored window as unrestored.
#[test]
fn graceful_restore_lands_a_parked_window_without_a_readable_ax_frame() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    assert_eq!(
        host.engine.parked_window_ids(),
        vec![WindowId(1)],
        "the oversized window is parked behind a stand-in"
    );
    // The WindowServer still reports the frame while Accessibility describes
    // nothing, even though restore's Space scope admits the window.
    world.borrow_mut().ax_facts_missing.insert(WindowId(1));
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 0);

    let display = host.target_display().unwrap().visible_frame;
    let frame = world.borrow().frames[&WindowId(1)];
    assert!(
        frame_is_visible(frame, &[display]),
        "the parked window is back on screen: {frame:?}"
    );
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a restored window must not be reported as unrestored"
    );
}

/// An application can accept a geometry write without updating its
/// Accessibility frame — a native full-screen transition owns the window while
/// the WindowServer already shows it on screen. Restore must judge the
/// user-visible WindowServer frame, not only the application's claim.
#[test]
fn graceful_restore_accepts_a_window_server_frame_the_application_did_not_report() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let on_screen = Rect::new(100.0, 100.0, 700.0, 500.0);
    {
        let mut world = world.borrow_mut();
        let parked = Rect::new(2_000.0, 100.0, 500.0, 400.0);
        world.frames.insert(WindowId(1), parked);
        let window = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap();
        window.frame = Some(parked);
        window.window.cg_bounds = Some(parked);
        world.ignore_writes = true;
        world.window_server_frames.insert(WindowId(1), on_screen);
    }
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 0);

    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a window the WindowServer shows on screen must not be reported as unrestored"
    );
}

/// Accessibility can report no frame and an immovable window while the
/// WindowServer still knows it exists, even for a window restore's Space scope
/// admits. Restore must attempt it and report the failure instead of dropping
/// it silently and exiting with a clean status.
#[test]
fn graceful_restore_reports_a_parked_window_accessibility_cannot_describe() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    assert_eq!(
        host.engine.parked_window_ids(),
        vec![WindowId(1)],
        "the oversized window is parked behind a stand-in"
    );
    {
        let mut world = world.borrow_mut();
        let parked = world.frames[&WindowId(1)];
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(parked);
        world.ax_facts_missing.insert(WindowId(1));
        world.ignore_writes = true;
    }
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 1);

    assert!(
        diagnostics.0.borrow().iter().skip(before).any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.fields.get("window") == Some(&"1".to_string())
        }),
        "a parked window Accessibility cannot describe must be reported, not skipped"
    );
}

/// A managed window can be offscreen without this engine having parked it:
/// the user or another process moved it there before the daemon adopted it.
/// `plan` selects it from the WindowServer inventory, and restore must attempt
/// the write even when Accessibility cannot describe the window. Reading the
/// adapter's default `is_movable == false` as an application refusal skipped
/// the window and reported `unrestored: 0` while it stayed offscreen
/// (ADR-0032: a skipped write is not a success). RM-RESTORE-001 reproduces
/// this on the real machine: the probe parks the helper before the daemon
/// starts, `AXWindows` cannot enumerate the offscreen window, and `quit`
/// printed a clean exit with the window still at the parked frame.
#[test]
fn graceful_restore_restores_a_managed_offscreen_window_without_ax_facts() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let parked = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), parked);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(parked);
        world.ax_facts_missing.insert(WindowId(1));
        // `AXWindows` cannot enumerate an offscreen window either: only the
        // bounded off-Space locator can write it.
        world.unlisted_windows.insert(WindowId(1));
    }
    assert!(
        host.engine.parked_window_ids().is_empty(),
        "the window is offscreen without this engine having parked it"
    );
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 0);

    let display = host.target_display().unwrap().visible_frame;
    let restored = world.borrow().frames[&WindowId(1)];
    assert!(
        frame_is_visible(restored, &[display]),
        "the managed offscreen window is back on screen: {restored:?}"
    );
    assert_eq!(
        world.borrow().off_space_writes,
        vec![WindowId(1)],
        "restore used the locator that can write an unenumerated window"
    );
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a restored window must not be reported as unrestored"
    );
}

/// The same window with a write that is accepted but never lands. Restore must
/// count it and report it, never exit cleanly as if the window came back.
#[test]
fn graceful_restore_counts_a_managed_offscreen_window_whose_write_does_not_land() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let parked = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), parked);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(parked);
        world.ax_facts_missing.insert(WindowId(1));
        world.unlisted_windows.insert(WindowId(1));
        world.ignore_writes = true;
    }
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 1);

    assert!(
        diagnostics.0.borrow().iter().skip(before).any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "window did not come back on screen"
                && event.fields.get("window") == Some(&"1".to_string())
        }),
        "a managed window that did not come back must be reported, not skipped"
    );
}

/// A minimized window is not restore's to move, but the shared snapshot can
/// stop describing it: `AXWindows` is scoped to the displayed Space's
/// on-screen windows, and a minimized window is not on-screen. Its AX fields
/// then sit at their defaults, so `is_minimized` reads false. Restore must ask
/// the window's owner directly before rewriting the frame — RM-RESTORE-001
/// caught this when the minimized boundary helper was moved to the centered
/// restore frame instead of being left alone.
#[test]
fn graceful_restore_leaves_a_minimized_window_the_snapshot_cannot_describe() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let parked = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), parked);
        let window = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap();
        window.frame = Some(parked);
        window.window.cg_bounds = Some(parked);
        // The application reports the window minimized; the snapshot cannot
        // enumerate it, so its AX defaults say otherwise.
        window.is_minimized = true;
        world.ax_facts_missing.insert(WindowId(1));
    }
    let writes = world.borrow().writes;
    let before = diagnostics.0.borrow().len();

    assert_eq!(host.graceful_restore(), 0);

    assert_eq!(
        world.borrow().writes,
        writes,
        "a minimized window must not be written"
    );
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        parked,
        "a minimized window must keep the frame its application owns"
    );
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "leaving a minimized window alone is not a failure"
    );
}

#[test]
fn a_managed_window_visible_on_a_secondary_display_is_left_alone() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("main".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Main".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("second".into()),
            frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
            menu_bar_height: 0.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Second".into(),
            is_active: false,
        },
    ];
    host.start();
    let secondary = Rect::new(1200.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(2), secondary);
        let window = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(2))
            .unwrap();
        window.frame = Some(secondary);
        window.window.cg_bounds = Some(secondary);
    }
    let writes = world.borrow().writes;
    let errors = diagnostics.0.borrow().len();
    assert_eq!(host.graceful_restore(), 0);
    assert_eq!(world.borrow().writes, writes);
    assert_eq!(world.borrow().frames[&WindowId(2)], secondary);
    assert_eq!(diagnostics.0.borrow().len(), errors);
}

#[test]
fn graceful_restore_includes_managed_floating_windows() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.add_floating_window(WindowId(2));
    let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(2), offscreen);
        let window = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(2))
            .unwrap();
        window.frame = Some(offscreen);
        window.window.cg_bounds = Some(offscreen);
    }
    assert_eq!(host.graceful_restore(), 0);
    assert!(frame_is_visible(
        world.borrow().frames[&WindowId(2)],
        &[Rect::new(0.0, 25.0, 1000.0, 750.0)]
    ));
}

#[test]
fn hidden_and_minimized_managed_windows_are_not_restored() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        let hidden = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap();
        hidden.is_hidden = true;
        hidden.frame = Some(Rect::new(2_000.0, 100.0, 500.0, 400.0));
        hidden.window.cg_bounds = hidden.frame;
        let minimized = world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(2))
            .unwrap();
        minimized.is_minimized = true;
        minimized.frame = Some(Rect::new(2_100.0, 100.0, 500.0, 400.0));
        minimized.window.cg_bounds = minimized.frame;
        world
            .frames
            .insert(WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0));
        world
            .frames
            .insert(WindowId(2), Rect::new(2_100.0, 100.0, 500.0, 400.0));
    }
    let before = diagnostics.0.borrow().len();
    assert_eq!(host.graceful_restore(), 0);
    assert_eq!(diagnostics.0.borrow().len(), before);
}

/// A window too large for its display is parked behind a stand-in proxy, which
/// is the observable fact rescue and shutdown-restore must not mistake for a
/// foreign orphan.
fn park_too_large(window_id: WindowId, world: &Rc<RefCell<TestWorld>>) {
    world.borrow_mut().limits.insert(
        window_id,
        WindowLimits {
            min_width: Some(2_000.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
}

/// Leaves the active display on a Known Space that owns no window, so every
/// parked window of the engine belongs to a background Known Space.
///
/// The engine switch and the desktop's visible Space move together: restore
/// scopes its candidates to the Spaces the fake display currently shows, so a
/// test that only changed the engine would leave the display reporting the old
/// Space.
fn switch_to_an_empty_background_space(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
) {
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    let mut world = world.borrow_mut();
    world.space = SpaceId(8);
    for display in &mut world.displays {
        display.current_space = Some(SpaceId(8));
    }
}

#[test]
fn rescue_skips_a_parked_window_that_belongs_to_a_background_known_space() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    assert!(host.engine.parks_real_window(WindowId(1)));
    let parked_frame = world.borrow().frames[&WindowId(1)];

    switch_to_an_empty_background_space(&mut host, &world);
    assert_eq!(
        host.engine.parked_window_ids(),
        vec![WindowId(1)],
        "a window parked by another Known Space is still this engine's own"
    );

    let outcome = host.rescue();
    assert_eq!(outcome, RescueOutcome::new(1, 1, 0, 0));
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        parked_frame,
        "rescue must not move a window the engine parked in another Known Space"
    );
    assert!(!diagnostics.0.borrow().iter().any(|event| {
        event.message == "window rescued from offscreen"
            && event.fields.get("window") == Some(&"1".to_string())
    }));
}

/// A parked window of a background Known Space is restored at quit, through
/// the adapter's off-Space locator. `AXWindows` cannot enumerate it (the window
/// is on a Space no display shows), so the ordinary write answers
/// `WindowNotFound`; the bounded locator finds the element and the frame write
/// is accepted without switching Spaces. Space membership is a read fact here:
/// the write must leave it exactly as it was.
#[test]
fn graceful_restore_restores_a_parked_window_of_a_background_space() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();

    switch_to_an_empty_background_space(&mut host, &world);
    assert_eq!(
        host.engine.parked_window_ids(),
        vec![WindowId(1)],
        "the parked window still belongs to the background Known Space"
    );
    // Model the production locators: AXWindows misses the window, the bounded
    // off-Space locator reaches it.
    world.borrow_mut().unlisted_windows.insert(WindowId(1));
    let before = diagnostics.0.borrow().len();

    assert_eq!(
        host.graceful_restore(),
        0,
        "a background-Space parked window is restored, not silently skipped"
    );

    assert_eq!(
        world.borrow().off_space_writes,
        vec![WindowId(1)],
        "the window was written through the off-Space locator"
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        frame_is_visible(world.borrow().frames[&WindowId(1)], &[display]),
        "the parked window is back on screen"
    );
    assert_eq!(
        world.borrow().spaces[&WindowId(1)],
        vec![SpaceId(7)],
        "a frame write must not change the window's Space membership"
    );
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "a restored window must not be reported as unrestored"
    );
}

/// `AXWindows` can miss a window that is on the visible Space too (a
/// multi-window application, a stale snapshot). The ordinary write answers
/// `WindowNotFound`; restore must ask the off-Space locator before counting the
/// window as unrestored.
#[test]
fn graceful_restore_uses_the_off_space_locator_when_axwindows_misses_a_visible_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    world.borrow_mut().unlisted_windows.insert(WindowId(1));
    let writes = world.borrow().writes;

    assert_eq!(host.graceful_restore(), 0);

    assert_eq!(
        world.borrow().off_space_writes,
        vec![WindowId(1)],
        "the locator must be the path that wrote the window"
    );
    assert!(
        world.borrow().writes > writes,
        "the ordinary attempt is made first and then falls back"
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(frame_is_visible(
        world.borrow().frames[&WindowId(1)],
        &[display]
    ));
}

/// When neither locator can find the window, the restore is not a clean exit:
/// it counts as unrestored and the diagnostic names both the window and the
/// Space it belongs to. Reporting `WindowNotFound` here would claim the window
/// is gone, which the WindowServer frame contradicts.
#[test]
fn graceful_restore_counts_a_window_neither_locator_can_find() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    switch_to_an_empty_background_space(&mut host, &world);
    {
        let mut world = world.borrow_mut();
        world.unlisted_windows.insert(WindowId(1));
        world.unlocatable_windows.insert(WindowId(1));
    }
    let parked = world.borrow().frames[&WindowId(1)];
    let before = diagnostics.0.borrow().len();

    assert_eq!(
        host.graceful_restore(),
        1,
        "a window no locator can reach is unrestored, not a clean quit"
    );

    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        parked,
        "a failed lookup must not move the window"
    );
    let reported = diagnostics.0.borrow().iter().skip(before).any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window write refused"
            && event.fields.get("window") == Some(&"1".to_string())
            && event.fields.get("spaces") == Some(&"7".to_string())
            && event
                .fields
                .get("reason")
                .is_some_and(|reason| reason.contains("off-Space AX token"))
    });
    assert!(
        reported,
        "the diagnostic must name the window, its Space and the failed locator"
    );
}

/// The restore target belongs to the display that owns the window's Space, not
/// to the active display. Centring a background-Space window on the wrong
/// display would leave it invisible the next time the user visits that Space.
#[test]
fn graceful_restore_centers_a_background_space_window_on_its_own_display() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    let active = Rect::new(0.0, 25.0, 1000.0, 750.0);
    let other = Rect::new(1000.0, 25.0, 800.0, 575.0);
    {
        let mut world = world.borrow_mut();
        world.displays = vec![
            DisplayInfo {
                id: DisplayId("active".into()),
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                visible_frame: active,
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(7),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(7)),
                name: "Active".into(),
                is_active: true,
            },
            DisplayInfo {
                id: DisplayId("other".into()),
                frame: Rect::new(1000.0, 0.0, 800.0, 600.0),
                visible_frame: other,
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(9),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(9)),
                name: "Other".into(),
                is_active: false,
            },
        ];
        // The window lives on the other display's Space.
        world.spaces.insert(WindowId(1), vec![SpaceId(9)]);
        world.unlisted_windows.insert(WindowId(1));
    }

    assert_eq!(host.graceful_restore(), 0);

    let expected = spool_domain::centered(spool_domain::RESTORE_SIZE, other);
    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        expected,
        "the window is centred on the display that owns its Space"
    );
    assert!(!spool_domain::frame_is_visible(
        world.borrow().frames[&WindowId(1)],
        &[active]
    ));
}

/// ADR-0032: a failed Space read is a missing fact, not "the window belongs
/// nowhere". The window is left untouched, the failure is diagnosed, and the
/// skipped write is not reported as success.
#[test]
fn graceful_restore_leaves_a_window_alone_when_its_space_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    let offscreen = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.frames.insert(WindowId(1), offscreen);
        world
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap()
            .window
            .cg_bounds = Some(offscreen);
        world.fail_spaces_for = Some(WindowId(1));
    }
    let writes = world.borrow().writes;
    let before = diagnostics.0.borrow().len();

    assert_eq!(
        host.graceful_restore(),
        1,
        "a window that was not moved because its Space is unreadable is unrestored"
    );

    assert_eq!(
        world.borrow().frames[&WindowId(1)],
        offscreen,
        "an unreadable Space must not be written through"
    );
    assert_eq!(world.borrow().writes, writes);
    assert!(
        diagnostics.0.borrow().iter().skip(before).any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "window Space unreadable during restore"
                && event.fields.get("window") == Some(&"1".to_string())
        }),
        "an unreadable Space membership must leave a diagnostic"
    );
}

/// Orphan rescue handles a genuine orphan parked offscreen on a background
/// Space the same way restore does: the frame is put back on the display that
/// owns that Space, through the bounded off-Space locator, and the Space
/// membership is untouched.
#[test]
fn rescue_restores_an_orphan_parked_in_a_background_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    let orphan_frame = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.windows.push(live_window(WindowId(9)));
        world.frames.insert(WindowId(9), orphan_frame);
        world.spaces.insert(WindowId(9), vec![SpaceId(8)]);
        world.unlisted_windows.insert(WindowId(9));
    }

    let outcome = host.rescue();

    assert_eq!(
        outcome,
        RescueOutcome::new(2, 2, 1, 1),
        "the background-Space orphan is readable and is written through the off-Space locator"
    );
    assert_eq!(
        world.borrow().off_space_writes,
        vec![WindowId(9)],
        "the orphan is reached through the off-Space locator, not the ordinary one"
    );
    let display = host.target_display().unwrap().visible_frame;
    assert!(
        !is_offscreen(world.borrow().frames[&WindowId(9)], &[display]),
        "the orphan is back inside the display"
    );
    assert_eq!(
        world.borrow().spaces[&WindowId(9)],
        vec![SpaceId(8)],
        "rescue must not change the orphan's Space membership"
    );
}

/// A background-Space orphan neither locator can find is not silently
/// dropped: it stays put, the write counts as attempted-and-refused, and the
/// diagnostic names the window and its Space.
#[test]
fn rescue_counts_an_orphan_neither_locator_can_find() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();
    let orphan_frame = Rect::new(2_000.0, 100.0, 500.0, 400.0);
    {
        let mut world = world.borrow_mut();
        world.windows.push(live_window(WindowId(9)));
        world.frames.insert(WindowId(9), orphan_frame);
        world.spaces.insert(WindowId(9), vec![SpaceId(8)]);
        world.unlisted_windows.insert(WindowId(9));
        world.unlocatable_windows.insert(WindowId(9));
    }

    let outcome = host.rescue();

    assert_eq!(outcome, RescueOutcome::new(2, 2, 1, 0));
    assert_eq!(
        world.borrow().frames[&WindowId(9)],
        orphan_frame,
        "a failed lookup must not move the orphan"
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.level == spool_domain::DiagnosticLevel::Error
            && event.message == "window write refused"
            && event.fields.get("window") == Some(&"9".to_string())
            && event.fields.get("spaces") == Some(&"8".to_string())
    }));
}

#[test]
fn shutdown_restores_once_and_reuses_the_same_result() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(2_000.0, 100.0, 500.0, 400.0));
    let first = host.shutdown();
    assert!(first.restore_executed);
    assert_eq!(first.unrestored, 0);
    let writes = world.borrow().writes;
    let diagnostics_after_first = diagnostics.0.borrow().len();
    let second = host.shutdown();
    assert!(!second.restore_executed);
    assert_eq!(second.unrestored, first.unrestored);
    assert_eq!(world.borrow().writes, writes);
    assert_eq!(diagnostics.0.borrow().len(), diagnostics_after_first);
}

/// A quit with an unreadable window inventory cannot claim a clean restore,
/// even when the engine has no parked windows to fall back on: the pass never
/// learned which managed windows still need moving. The failure must reach
/// `ShutdownReport`, which is the value the quit RPC hands to the CLI.
#[test]
fn shutdown_reports_an_unreadable_restore_inventory_as_incomplete() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    {
        let mut world = world.borrow_mut();
        // Snapshot waits cannot rescue this generation: the inventory stays
        // invalid for the whole pass, the way it did in the 0.77s quit run.
        world.fail_windows = true;
        world.fail_windows_until_snapshot_ensured = true;
    }

    let report = host.shutdown();

    assert!(report.restore_executed);
    assert!(
        report.unrestored > 0,
        "an unreadable inventory must not produce a clean quit: {report:?}"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "restore window enumeration failed"
                || event.message == "graceful restore incomplete"
        }),
        "the failure is visible in diagnostics as well as the RPC payload"
    );
}

#[test]
fn focus_command_activates_the_winner_and_presents_the_same_owner() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(_),
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2)))
    );

    host.execute(EngineCommand::Toggle);
    assert_eq!(world.borrow().backdrop.last(), Some(&None));
}

#[test]
fn disabled_backdrop_config_presents_no_focus_surface() {
    let zero_padding = spool_domain::LayoutPadding {
        top: 0.0,
        bottom: 0.0,
        left: 0.0,
        right: 0.0,
    };
    let (mut host, world, _) = host_with_state_and_config(
        LayoutConfig {
            space_padding: zero_padding,
            backdrop: spool_domain::BackdropConfig {
                enabled: false,
                ..spool_domain::BackdropConfig::default()
            },
            ..LayoutConfig::default()
        },
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "backdrop.enabled = false must stop presenting even a focused tiling window"
    );
}

#[test]
fn split_handle_drag_presents_one_resize_surface_until_release() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    host.apply_current_layout();
    let visible = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.engine).spine_tree();
    let handle = spool_domain::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two tiled windows expose one split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });

    let surfaces = last_backdrop_surfaces(&world);
    let resize = surfaces
        .iter()
        .find(|surface| surface.state == BackdropState::SplitResize)
        .expect("starting a Split Handle drag presents the resize surface");
    assert_eq!(resize.key, BackdropSurfaceKey::SplitResize);
    assert_eq!(resize.rect, handle.parent_rect);
    assert_eq!(
        surfaces
            .iter()
            .filter(|surface| surface.state == BackdropState::SplitResize)
            .count(),
        1,
        "the resized region owns exactly one surface"
    );
    assert!(
        surfaces
            .iter()
            .all(|surface| surface.state != BackdropState::Focus),
        "a band inside the resized region would stack a second colour"
    );

    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 20.0, start.y),
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: Point::new(start.x + 20.0, start.y),
    });

    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .all(|surface| surface.state != BackdropState::SplitResize),
        "releasing the handle clears the resize surface"
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    host.cancel_pointer_interactions_not_visible(&BTreeSet::new());
    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .all(|surface| surface.state != BackdropState::SplitResize),
        "an invisible Space cancels the gesture and clears its resize surface"
    );
}

#[test]
fn unreadable_displays_hide_every_space_backdrop_without_writing() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_displays = true;
    let writes_before = world.borrow().writes;

    host.present_backdrop();

    let world = world.borrow();
    assert_eq!(
        world.backdrop.last(),
        Some(&None),
        "an unreadable display inventory must hide every retained backdrop window"
    );
    assert_eq!(world.backdrop_spaces.last(), Some(&None));
    assert_eq!(
        world.writes, writes_before,
        "presenting a backdrop must never write a real window"
    );
}

#[test]
fn focus_command_presents_tree_geometry_before_known_full_screen_coverage() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .expect("winner is a live window")
        .is_full_screen = true;

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(_),
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "focus adoption must publish the new Focus Owner's tree geometry before coverage is known"
    );
}

#[test]
fn focus_command_presents_tree_geometry_while_snapshot_is_pending_and_live_read_fails() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_live_window_for = Some(WindowId(2));

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(_),
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "an invalidated snapshot and refused live read must not block tree placement"
    );
}

#[test]
fn focus_command_keeps_tree_geometry_when_coverage_fact_is_unknown() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_live_window_for = Some(WindowId(2));

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "an unknown coverage fact must not hide the new Focus Owner's bubble"
    );
}

#[test]
fn focus_command_hides_for_a_known_full_screen_fact() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: None,
            is_full_screen: true,
        },
    );

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "a known full-screen fact must keep the border from being drawn"
    );
}

#[test]
fn focus_command_hides_for_a_known_screen_covering_frame() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    let visible = host.target_display().expect("display").visible_frame;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: Some(visible),
            is_full_screen: false,
        },
    );

    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert_eq!(
        world.borrow().backdrop.last(),
        Some(&None),
        "a remembered frame that covers the visible frame must count as coverage"
    );
}

#[test]
fn focus_command_uses_the_latest_remembered_coverage_fact() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    let visible = host.target_display().expect("display").visible_frame;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: Some(visible),
            is_full_screen: true,
        },
    );
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert_eq!(world.borrow().backdrop.last(), Some(&None));
    world.borrow_mut().latest_window_facts.insert(
        WindowId(2),
        spool_domain::WindowFact {
            frame: Some(Rect::new(0.0, 25.0, 400.0, 300.0)),
            is_full_screen: false,
        },
    );
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Left,
        floating_entry: None,
    });
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "a newer non-covering fact must replace the earlier full-screen fact"
    );
}

#[test]
fn system_activation_adopts_background_focus_while_snapshot_is_pending() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(2)),
        "background focus facts must be adopted without waiting for a full snapshot"
    );
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "the backdrop must follow the adopted focus before the snapshot gate opens"
    );
}

/// The click that activates an application must move the Focus Owner and the
/// backdrop in the same event turn, not on the next reconcile after a full AX
/// inventory capture. The snapshot generation still names the previous owner
/// here; only the live read names the clicked window.
#[test]
fn application_activation_adopts_the_live_focus_without_waiting_for_a_tick() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(2));
    world.borrow_mut().backdrop.clear();

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(2)),
        "the live focus fact must be adopted in the event handler itself"
    );
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "the backdrop must follow the live fact before any reconcile runs"
    );
}

/// The engine loop keeps calling the pending-snapshot fast path for as long as
/// the next generation is being captured. That path must not re-adopt the
/// previous application's retained fact and undo the live answer.
#[test]
fn a_live_focus_adoption_is_not_undone_by_a_stale_background_fact() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().latest_focused = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(2));
    world.borrow_mut().snapshot_pending = true;

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));

    for _ in 0..3 {
        host.on_tick();
        assert_eq!(
            host.focused_window_id(),
            Some(WindowId(2)),
            "the retained fact must follow the live read, not revert to the old owner"
        );
    }
}

/// Maximize reads the same live fact as the event path. A press inside the
/// window where the snapshot still names the previous owner must park the
/// window the user just clicked.
#[test]
fn maximize_uses_the_live_focus_fact_instead_of_the_last_snapshot() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().focused_now = Some(WindowId(2));

    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    );
    assert_eq!(
        host.engine.maximize_target(),
        Some(WindowId(2)),
        "Maximize must act on the window the system focuses now, not the cached owner"
    );
}

/// A failed live read during a press must not turn the hotkey into a no-op:
/// the last published generation is the next best evidence of system focus.
#[test]
fn maximize_falls_back_to_the_cached_focus_when_the_live_read_fails() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(2));
    world.borrow_mut().fail_focused_now = true;

    assert_eq!(
        host.system_focused_managed_window(),
        Some(WindowId(2)),
        "the snapshot generation is the fallback when the live read fails"
    );
}

/// An unreadable live read must not steal focus; the reconcile the event
/// schedules still adopts the fresh fact.
#[test]
fn an_unreadable_live_focus_read_keeps_the_previous_owner_until_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_focused_now = true;
    world.borrow_mut().focused_window = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "an unreadable live read is not evidence that focus moved"
    );

    world.borrow_mut().fail_focused_now = false;
    host.on_tick();
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(2)),
        "the reconcile that follows adopts the readable fact"
    );
}

#[test]
fn system_activation_without_a_background_focus_fact_keeps_the_previous_owner() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "an unknown focus fact must never guess a new Focus Owner"
    );
}

#[test]
fn system_activation_fast_path_still_requeues_the_full_reconcile() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::ApplicationActivated)
            .copied(),
        Some(1),
        "the early focus adoption must not consume the dirty mark"
    );

    assert!(
        !host.scheduler.dirty_reason_counts().is_empty(),
        "the clock must retain the dirty mark while the snapshot is pending"
    );
    world.borrow_mut().snapshot_pending = false;
    host.on_tick();
    assert!(
        world.borrow_mut().snapshot_commits > 0,
        "the next snapshot must run the full reconcile and commit"
    );
}

#[test]
fn background_focus_adoption_respects_maximize_target() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    assert!(matches!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: spool_domain::MaximizeOutcome::Entered,
        }
    ));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "a transient auxiliary window must not steal the Maximize target's focus"
    );
}

#[test]
fn background_focus_adoption_follows_a_changed_focused_window() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(2)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(1));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "the early path must adopt the latest background focused fact"
    );
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(1)))
    );
}

#[test]
fn background_focus_adoption_raises_the_floating_layer_like_the_slow_path() {
    let (mut host, world, _, floating) = host_with_dialog();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().raised.clear();
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(floating);

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(host.focused_window_id(), Some(floating));
    assert!(
        world.borrow().raised.contains(&floating),
        "a floating focus adopted from background facts must still be raised"
    );
}

#[test]
fn background_focus_adoption_ignores_suppressed_system_focus_until_the_pointer_moves() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    host.suppressed_system_focus = Some((WindowId(2), world.borrow().pointer));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "a refused activation must not reclaim focus before the pointer moves"
    );
}

#[test]
fn background_focus_adoption_clears_suppression_when_a_new_focus_wins() {
    let (mut host, world, _) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    host.suppressed_system_focus = Some((WindowId(2), Point::new(50.0, 50.0)));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().latest_focused = Some(WindowId(2));

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.suppressed_system_focus, None,
        "adopting a new focus fact must release the stale suppression"
    );
}

/// An unreadable AX focus read must not freeze the Focus Owner silently.
///
/// The engine keeps the previous owner (an unreadable fact is not evidence
/// that focus moved), reports the failure once so it is diagnosable, and
/// schedules a bounded number of retries so a transient AX failure heals
/// without waiting for an unrelated system event.
#[test]
fn unreadable_focus_is_retried_a_bounded_number_of_times_and_reported_once() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_focused_window = true;

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    for _ in 0..12 {
        host.on_tick();
    }

    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "an unreadable focus read must never guess a new Focus Owner"
    );
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::FocusUnreadable)
            .copied(),
        Some(u64::from(FOCUS_READ_RETRY_LIMIT)),
        "the engine retries an unreadable focus read a bounded number of times"
    );
    assert_eq!(
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "focused window unreadable")
            .count(),
        1,
        "a persistent focus failure is reported once, not once per retry"
    );
}

/// The system focus can name a window whose representation is a parked
/// stand-in. Moving to a normal visible window must move the Focus Owner, the
/// backdrop, and the Maximize target together: all three read the same fact.
#[test]
fn focus_moves_from_a_parked_standin_to_a_visible_window_and_maximize_follows() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    while host.scheduler.take_for_tick().is_some() {
        host.on_tick();
    }
    // Window 1 is too large for its slot, so the layout holds a stand-in for
    // it; the system still reports it as the focused window.
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "focus may legitimately rest on a window shown through a stand-in"
    );

    // The user clicks the normal, visible window.
    world.borrow_mut().focused_window = Some(WindowId(2));
    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.system_focused_managed_window(),
        Some(WindowId(2)),
        "Maximize must read the same focus fact as the backdrop"
    );
    let last = world.borrow().backdrop.last().cloned().flatten();
    assert_eq!(
        last.as_ref()
            .and_then(|surfaces| surfaces.first())
            .map(|surface| surface.key),
        Some(BackdropSurfaceKey::Window(WindowId(2))),
        "the backdrop follows the adopted focus"
    );
}

fn dialog_window(id: WindowId) -> LiveWindow {
    let mut window = live_window(id);
    window.subrole = Some(["AX", "Dialog"].concat());
    window
}

fn host_with_dialog() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
    WindowId,
) {
    let (mut host, world, diagnostics) = host_with_state();
    let id = WindowId(3);
    world.borrow_mut().windows.push(dialog_window(id));
    world.borrow_mut().spaces.insert(id, vec![SpaceId(7)]);
    world
        .borrow_mut()
        .frames
        .insert(id, Rect::new(300.0, 200.0, 400.0, 300.0));
    host.start();
    let _ = host.execute(EngineCommand::Focus {
        command: FocusCommand::Floating,
        floating_entry: None,
    });
    assert_eq!(host.focused_window_id(), Some(id));
    (host, world, diagnostics, id)
}

#[test]
fn directional_hotkey_moves_a_floating_window_by_the_configured_step_in_all_four_directions() {
    let (mut host, world, _, id) = host_with_dialog();
    host.engine
        .update_layout_config(|config| config.floating_move_step = 13.5);
    let start = Rect::new(300.0, 200.0, 400.0, 300.0);

    for (direction, expected) in [
        (FocusDirection::Left, Rect::new(286.5, 200.0, 400.0, 300.0)),
        (FocusDirection::Right, Rect::new(313.5, 200.0, 400.0, 300.0)),
        (FocusDirection::Up, Rect::new(300.0, 186.5, 400.0, 300.0)),
        (FocusDirection::Down, Rect::new(300.0, 213.5, 400.0, 300.0)),
    ] {
        world.borrow_mut().frames.insert(id, start);
        world.borrow_mut().writes = 0;

        assert_eq!(
            host.execute_directional_hotkey(direction),
            super::DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied),
            "{direction:?}"
        );
        assert_eq!(world.borrow().writes, 1, "{direction:?}");
        assert_eq!(world.borrow().frames[&id], expected, "{direction:?}");
    }
}

#[test]
fn a_floating_directional_hotkey_does_not_inherit_a_previous_layout_deferral() {
    let (mut host, _world, _, _) = host_with_dialog();
    host.layout_deferred = true;

    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Right),
        super::DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied)
    );
    assert!(
        !host.layout_deferred(),
        "a command that runs no layout must not report the previous deferral"
    );
}

#[test]
fn repeated_keydowns_submit_one_independent_configured_floating_step_each() {
    let (mut host, world, _, id) = host_with_dialog();
    host.engine
        .update_layout_config(|config| config.floating_move_step = 17.0);
    let truth = layout_truth_snapshot(&host);
    let start = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;
    let _ = host.scheduler.take_for_tick();

    for keydown in 1..=3 {
        assert_eq!(
            host.execute_directional_hotkey(FocusDirection::Right),
            super::DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied),
            "keydown {keydown}"
        );
        assert_eq!(
            world.borrow().frames[&id],
            Rect::new(
                start.origin.x + 17.0 * keydown as f64,
                start.origin.y,
                start.size.width,
                start.size.height,
            ),
            "keydown {keydown}"
        );
        assert_eq!(layout_truth_snapshot(&host), truth, "keydown {keydown}");
    }

    assert_eq!(world.borrow().writes, 3);
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "fixed-step hotkey moves must not dirty layout truth"
    );
}

#[test]
fn directional_hotkey_floating_move_absorbs_its_echo_but_an_unrelated_move_stays_dirty() {
    let (mut host, world, _, id) = host_with_dialog();
    host.poll_session_window_set();
    let truth = layout_truth_snapshot(&host);
    let reconciles_before = host.completed_reconciles;
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().writes = 0;

    assert_eq!(
        host.execute_directional_hotkey(FocusDirection::Left),
        super::DirectionalHotkeyOutcome::FloatingMove(FloatingMoveOutcome::Applied)
    );
    assert_eq!(world.borrow().writes, 1);
    assert_eq!(layout_truth_snapshot(&host), truth);

    host.on_window_fact(WindowFactChange::Moved(id));
    host.on_window_fact(WindowFactChange::Resized(id));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the hotkey Floating Move's matching geometry echoes must be absorbed"
    );
    host.on_tick();
    assert_eq!(host.completed_reconciles, reconciles_before);
    assert_eq!(world.borrow().writes, 1);

    host.on_window_fact(WindowFactChange::Moved(WindowId(999)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "an unrelated window's real move must still mark layout dirty"
    );
}

#[test]
fn move_and_resize_use_the_focused_float_and_report_geometry_outcomes() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    let moved = host
        .move_floating(FocusDirection::Right)
        .expect("a focused float accepts a move");
    assert_eq!(moved, GeometryOutcome::Applied);
    let after_move = world.borrow().frames[&id];
    assert_eq!(
        after_move.origin.x,
        before.origin.x + spool_domain::MOVE_STEP
    );
    assert_eq!(after_move.origin.y, before.origin.y);

    let resized = host
        .resize_floating(FocusDirection::Down)
        .expect("a focused float accepts a resize");
    assert_eq!(resized, GeometryOutcome::Applied);
    let after_resize = world.borrow().frames[&id];
    assert_eq!(
        after_resize.size.height,
        after_move.size.height + spool_domain::RESIZE_STEP
    );
}

#[test]
fn a_refused_floating_write_is_an_outcome_not_a_transport_failure() {
    let (mut host, world, diagnostics, id) = host_with_dialog();
    world.borrow_mut().reject_writes_for = Some(id);
    assert_eq!(
        host.move_floating(FocusDirection::Left),
        Some(GeometryOutcome::Refused)
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.message == "floating geometry write refused"
            && event.fields.get("window") == Some(&id.0.to_string())
    }));
}

#[test]
fn a_partial_floating_write_is_reported_as_a_clamped_actual_frame() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    let clamped = Rect::new(
        before.origin.x + 10.0,
        before.origin.y,
        before.size.width,
        before.size.height,
    );
    world.borrow_mut().clamp_frames_to = Some(clamped);
    assert_eq!(
        host.move_floating(FocusDirection::Right),
        Some(GeometryOutcome::Clamped(clamped))
    );
}

#[test]
fn scripted_floating_move_preserves_layout_truth_and_absorbs_its_geometry_echo() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.start();
    host.execute(EngineCommand::SetSlotProfileRatio {
        slot: 0,
        ratio: 0.37,
    });
    host.engine.add_floating_window(WindowId(3));
    host.engine.focus_floating_window(WindowId(3));
    host.poll_session_window_set();
    let _ = host.scheduler.take_for_tick();

    let before_frame = desktop.state().borrow().windows[2].frame.unwrap();
    let before_view = current_view(&host.engine);
    let before_chain = before_view.window_chain().window_ids();
    let before_profile = before_view.slot_profile().clone();
    let before_order = before_view.floating_layer().order().to_vec();
    let before_recency = before_view.floating_layer().recency().to_vec();
    let before_focus = before_view.focus_owner();
    let reconciles_before = host.completed_reconciles;
    writer.writes().borrow_mut().clear();

    assert_eq!(
        host.move_floating_by(-24.0, -13.0),
        FloatingMoveOutcome::Applied
    );

    let writes = writer.writes().borrow().clone();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].window_id, WindowId(3));
    assert_eq!(writes[0].kind, spool_testkit::ScriptedWriteKind::Place);
    assert_eq!(
        writes[0].frame,
        Some(Rect::new(
            before_frame.origin.x - 24.0,
            before_frame.origin.y - 13.0,
            before_frame.size.width,
            before_frame.size.height,
        ))
    );

    let after_view = current_view(&host.engine);
    assert_eq!(after_view.window_chain().window_ids(), before_chain);
    assert_eq!(after_view.slot_profile(), &before_profile);
    assert_eq!(after_view.focus_owner(), before_focus);
    assert_eq!(after_view.floating_layer().order(), before_order);
    assert_eq!(after_view.floating_layer().recency(), before_recency);

    host.on_window_fact(WindowFactChange::Moved(WindowId(3)));
    host.on_window_fact(WindowFactChange::Resized(WindowId(3)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "the move's geometry echoes must not leave a Dirty Mark"
    );
    host.on_tick();
    assert_eq!(host.completed_reconciles, reconciles_before);
    assert_eq!(writer.writes().borrow().len(), 1);
}

#[test]
fn floating_move_reports_no_focus_refusal_and_unreadable_geometry_without_writes() {
    let (mut host, world, _, _) = host_with_dialog();
    world.borrow_mut().writes = 0;
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::NoFloatingFocus
    );
    host.engine.set_focused_window(None);
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::NoFloatingFocus
    );
    assert_eq!(world.borrow().writes, 0);

    let (mut host, world, _, id) = host_with_dialog();
    let truth = layout_truth_snapshot(&host);
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .is_movable = false;
    world.borrow_mut().writes = 0;
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Refused
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);

    world.borrow_mut().fail_live_window_for = Some(id);
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);
    world.borrow_mut().fail_live_window_for = None;
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .is_movable = true;
    world.borrow_mut().frames.remove(&id);
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .frame = None;
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);

    world
        .borrow_mut()
        .frames
        .insert(id, Rect::new(300.0, 200.0, 400.0, 300.0));
    world.borrow_mut().fail_displays = true;
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(layout_truth_snapshot(&host), truth);
}

#[test]
fn floating_move_reports_clamping_and_still_writes_the_target_once() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;

    assert_eq!(
        host.move_floating_by(1_000.0, 0.0),
        FloatingMoveOutcome::Clamped(Rect::new(600.0, 200.0, 400.0, 300.0))
    );
    assert_eq!(world.borrow().writes, 1);
    assert_eq!(world.borrow().frames[&id].size, before.size);
}

#[test]
fn floating_move_reports_a_platform_clamp_from_the_observed_frame() {
    let (mut host, world, _, id) = host_with_dialog();
    let actual = Rect::new(350.0, 200.0, 400.0, 300.0);
    world.borrow_mut().writes = 0;
    world.borrow_mut().clamp_frames_to = Some(actual);

    assert_eq!(
        host.move_floating_by(24.0, 0.0),
        FloatingMoveOutcome::Clamped(actual)
    );
    assert_eq!(world.borrow().writes, 1);
    assert_eq!(world.borrow().frames[&id], actual);
}

#[test]
fn floating_move_fails_when_the_target_becomes_unreadable_after_the_write() {
    let (mut host, world, _, id) = host_with_dialog();
    world.borrow_mut().writes = 0;
    world.borrow_mut().fail_live_after_write_for = Some(id);

    assert_eq!(
        host.move_floating_by(24.0, 0.0),
        FloatingMoveOutcome::Failed
    );
    assert_eq!(world.borrow().writes, 1);
    host.on_window_fact(WindowFactChange::Moved(id));
    host.on_window_fact(WindowFactChange::Resized(id));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a potentially applied write must suppress its geometry echoes even when readback failed"
    );
}

#[test]
fn subpoint_floating_moves_write_once_and_oversized_windows_keep_their_display() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;
    assert_eq!(
        host.move_floating_by(0.5, -0.25),
        FloatingMoveOutcome::Applied
    );
    assert_eq!(world.borrow().writes, 1);
    assert_eq!(
        world.borrow().frames[&id],
        Rect::new(
            before.origin.x + 0.5,
            before.origin.y - 0.25,
            before.size.width,
            before.size.height,
        )
    );

    world
        .borrow_mut()
        .frames
        .insert(id, Rect::new(-100.0, 25.0, 1_200.0, 900.0));
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == id)
        .unwrap()
        .frame = Some(Rect::new(-100.0, 25.0, 1_200.0, 900.0));
    world.borrow_mut().writes = 0;
    assert_eq!(
        host.move_floating_by(3_000.0, -3_000.0),
        FloatingMoveOutcome::Clamped(Rect::new(960.0, 25.0, 1_200.0, 900.0))
    );
    assert_eq!(
        host.move_floating_by(-24.0, -13.0),
        FloatingMoveOutcome::Clamped(Rect::new(936.0, 25.0, 1_200.0, 900.0))
    );
    assert_eq!(world.borrow().writes, 2);
}

#[test]
fn a_zero_floating_move_is_a_noop_and_a_platform_refusal_is_an_outcome() {
    let (mut host, world, _, id) = host_with_dialog();
    let before = world.borrow().frames[&id];
    world.borrow_mut().writes = 0;
    world.borrow_mut().fail_displays = true;
    assert_eq!(
        host.move_floating_by(0.0, 0.0),
        FloatingMoveOutcome::Applied
    );
    assert_eq!(world.borrow().writes, 0);
    assert_eq!(world.borrow().frames[&id], before);

    world.borrow_mut().fail_displays = false;
    world.borrow_mut().reject_writes_for = Some(id);
    assert_eq!(
        host.move_floating_by(10.0, 10.0),
        FloatingMoveOutcome::Refused
    );
}

#[test]
fn floating_move_echo_suppression_stays_window_scoped_typed_and_time_bounded() {
    let (mut host, _, _, id) = host_with_dialog();
    let _ = host.scheduler.take_for_tick();
    assert_eq!(
        host.move_floating_by(-10.0, 0.0),
        FloatingMoveOutcome::Applied
    );

    host.on_window_fact(WindowFactChange::Moved(WindowId(999)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "an unrelated window's real move must remain dirty"
    );
    host.on_window_fact(WindowFactChange::Resized(WindowId(998)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowResized)),
        "an unrelated window's real resize must remain dirty"
    );
    host.on_window_fact(WindowFactChange::Minimized(id));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMinimized)),
        "a different fact type must not be absorbed"
    );

    std::thread::sleep(LAYOUT_GEOMETRY_ECHO_BURST + Duration::from_millis(1));
    host.on_window_fact(WindowFactChange::Moved(id));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "an echo outside the suppression window must remain dirty"
    );
}

#[test]
fn floating_raise_is_bottom_to_top_and_active_float_is_activated() {
    let (mut host, world, _, id) = host_with_dialog();
    world.borrow_mut().raised.clear();
    world.borrow_mut().activated.clear();
    host.execute(EngineCommand::Focus {
        command: FocusCommand::Floating,
        floating_entry: None,
    });
    assert_eq!(world.borrow().activated, vec![id]);
    assert_eq!(host.floating_order(), vec![id]);
    assert!(world.borrow().raised.contains(&id));
}

#[test]
fn active_floating_settle_rejects_reentrant_focus_toggle_and_geometry() {
    let (mut host, _, _, id) = host_with_dialog();
    host.set_floating_geometry_settling_for_test(true);
    let focused_before = host.focused_window_id();
    let _ = host.execute(EngineCommand::Focus {
        command: FocusCommand::Tiling,
        floating_entry: None,
    });
    assert_eq!(host.focused_window_id(), focused_before);
    assert_eq!(
        host.execute(EngineCommand::ToggleFloating),
        EngineCommandResult::ToggledFloating { layer: None }
    );
    assert_eq!(host.move_floating(FocusDirection::Right), None);
    assert_eq!(host.focused_window_id(), Some(id));
    assert!(host.floating_order().contains(&id));
}

fn install_drag_tree(host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>) {
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
}

fn install_slot_drag_tree(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    windows: &[WindowId],
) -> spool_domain::SlotProfile {
    let config = current_view(&host.engine).spine_tree().config;
    let chain = spool_domain::WindowChain::from_entries(
        windows
            .iter()
            .enumerate()
            .map(|(index, window_id)| spool_domain::WindowChainEntry {
                window_id: *window_id,
                first_seen_seq: index as u64,
            })
            .collect(),
    );
    let profile = spool_domain::SlotProfile::from_ratios(vec![0.31, 0.47, 0.59]).unwrap();
    let tree = spool_domain::spine_tree(&chain, &profile, config);
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(tree.root().unwrap().clone())
            .focused_on_window(windows[0])
            .without_layout_facts(),
    );
    profile
}

fn slot_drag_handle(
    host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
) -> spool_domain::SlotDragHandlePlacement {
    let display = host.target_display().unwrap();
    let space = host.engine.current_space().unwrap();
    let view = current_view(&host.engine);
    SlotDragState::handle_placement(
        space,
        &view.spine_tree(),
        view.focus_owner(),
        display.visible_frame,
        spool_domain::InteractionPresentationSpec::default(),
    )
    .expect("the focused tiled Slot exposes a Slot Drag Handle")
}

/// A settled layout pass — including the one `start` runs before any test installs
/// its drag tree — makes every window it wrote report its own `WindowMoved` and
/// `WindowResized`. `on_window_fact` absorbs one of each per accepted write, so
/// spend those echoes here: the next geometry fact models genuine external input.
fn absorb_settled_layout_echoes(host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>) {
    let window_ids = current_view(&host.engine).spine_tree().all_window_ids();
    for _ in 0..2 {
        for window_id in &window_ids {
            host.on_window_fact(WindowFactChange::Moved(*window_id));
            host.on_window_fact(WindowFactChange::Resized(*window_id));
        }
    }
    host.layout_geometry_echoes.clear();
}

#[test]
fn a_split_handle_drag_reads_placements_and_ratios_of_the_current_known_space() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    // A second Known Space whose split sits at a quarter of the visible frame:
    // the same pointer is over its handle and over the background Space's first
    // window, so only a projection read of the current Space can find it.
    let first = spool_domain::ContainerNode::leaf(spool_domain::NodeId(21), WindowId(3));
    let second = spool_domain::ContainerNode::leaf(spool_domain::NodeId(22), WindowId(4));
    let current_root = spool_domain::ContainerNode::split(
        spool_domain::NodeId(23),
        SplitOrientation::Horizontal,
        vec![first, second],
        Some(vec![0.25, 0.75]),
    );
    import_world(
        &mut host.engine,
        KnownSpaceWorld::in_space(SpaceId(8)).tiled(current_root),
    );

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: pointer,
    });
    world.borrow_mut().pointer = Point::new(370.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: pointer,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: pointer,
    });

    assert!(
        !host.split_handle_drag.is_active(),
        "mouse-up ends the split-handle interaction"
    );
    let current_ratio = host
        .engine
        .slot_profile_for_space(SpaceId(8))
        .unwrap()
        .ratio(0);
    assert!(
        current_ratio > 0.25,
        "the ratio change lands in the current Known Space: {current_ratio}"
    );
    assert!(
        (host
            .engine
            .slot_profile_for_space(SpaceId(7))
            .unwrap()
            .ratio(0)
            - 0.5)
            .abs()
            < 1e-12,
        "a handle drag never adjusts a background Known Space's ratio"
    );
}

#[test]
fn settled_layout_writes_suppress_their_own_geometry_echo() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(20.0, 40.0, 300.0, 220.0));
    world
        .borrow_mut()
        .frames
        .insert(WindowId(2), Rect::new(30.0, 50.0, 320.0, 240.0));
    host.apply_current_layout();

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.on_window_fact(WindowFactChange::Resized(WindowId(2)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "settled layout writes must absorb their own geometry echoes"
    );

    host.on_window_fact(WindowFactChange::Moved(WindowId(999)));
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("unrelated geometry facts still schedule a reconcile")
            .contains(spool_domain::DirtyReason::WindowMoved)
    );
}

/// A command path that changes the Window Chain still applies its geometry in
/// the same Loop. When a window's facts are unreadable that pass must not
/// silently drop the write and report success: it defers the layout and marks
/// the scheduler dirty so the next reconcile writes the target once the facts
/// are readable.
#[test]
fn command_layout_retries_when_window_facts_are_unreadable() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().writes = 0;
    world.borrow().events.borrow_mut().clear();
    world.borrow_mut().fail_live_window_for = Some(WindowId(1));

    assert!(matches!(
        host.execute(EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.4,
        }),
        EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    ));
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == "write:1"),
        "an unreadable window must not be written"
    );
    assert!(
        host.layout_deferred(),
        "the command result must say the layout was deferred, not landed"
    );

    let mark = host
        .scheduler
        .take_for_tick()
        .expect("a skipped command layout must schedule the retry");
    assert!(mark.contains(spool_domain::DirtyReason::LayoutFactsUnreadable));
    host.scheduler.requeue_for_tick(mark);

    let visible_frame = host.target_display().unwrap().visible_frame;
    let expected = {
        let tree = current_view(&host.engine).spine_tree();
        let layouts = tree.compute_layout(visible_frame);
        let node_id = tree.find_leaf(WindowId(1)).unwrap().0;
        layouts[&node_id]
    };

    world.borrow_mut().fail_live_window_for = None;
    let reconciles_before = host.completed_reconciles;
    host.on_tick();
    assert_eq!(host.completed_reconciles, reconciles_before + 1);
    assert_eq!(
        world.borrow().frames.get(&WindowId(1)).copied(),
        Some(expected),
        "the retry writes the deferred target geometry once the facts are readable"
    );
}

#[test]
fn a_geometry_echo_expectation_expires_with_the_burst_window() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let from = Rect::new(0.0, 0.0, 100.0, 100.0);
    let to = Rect::new(20.0, 0.0, 100.0, 100.0);
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), to);
    host.layout_geometry_echoes.insert(
        WindowId(1),
        LayoutGeometryEcho::for_transition(
            std::time::Instant::now(),
            WindowId(1),
            1,
            spool_domain::FrameTransition {
                from: Some(from),
                to,
                kind: spool_domain::TransitionKind::Instant,
            },
        )
        .expect("a move arms a move echo"),
    );

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(host.scheduler.take_for_tick().is_none());
    std::thread::sleep(std::time::Duration::from_millis(120));
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved))
    );
}

fn absorbed_echo_diagnostics(diagnostics: &TestDiagnostics, skip: usize) -> Vec<DiagnosticEvent> {
    diagnostics
        .0
        .borrow()
        .iter()
        .skip(skip)
        .filter(|event| event.message == "layout geometry echo absorbed")
        .cloned()
        .collect()
}

fn move_and_resize_echo() -> LayoutGeometryEcho {
    LayoutGeometryEcho::for_transition(
        Instant::now(),
        WindowId(1),
        1,
        spool_domain::FrameTransition {
            from: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
            to: Rect::new(20.0, 0.0, 140.0, 100.0),
            kind: spool_domain::TransitionKind::Instant,
        },
    )
    .expect("a move and a resize arm both echo kinds")
}

#[test]
fn a_settled_on_screen_write_uses_animation_but_a_park_stays_instant() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    world.borrow_mut().events.borrow_mut().clear();
    // Both windows start on-screen inside the display; a settled layout writes
    // them through the animated port when the switch is on.
    let display = host.target_display().expect("a target display");
    let screen = display.visible_frame;
    for id in [WindowId(1), WindowId(2)] {
        world.borrow_mut().frames.insert(
            id,
            Rect::new(screen.origin.x, screen.origin.y, 200.0, 150.0),
        );
    }

    let report = host.engine.apply_layout(
        screen,
        &host.desktop,
        &host.writer,
        &host.desktop_diagnostics,
        host.standins.as_mut(),
    );
    assert!(
        report
            .window_results
            .iter()
            .any(|result| result.transition.kind == spool_domain::TransitionKind::Animated),
        "an on-screen real→real settled write carries animated intent"
    );
    assert!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("animated-write:")),
        "the animated port is used for the on-screen write"
    );

    // A window with a known off-screen frame is parked through the ordinary
    // instant port even with animation enabled.
    world.borrow_mut().events.borrow_mut().clear();
    world.borrow_mut().frames.insert(
        WindowId(1),
        Rect::new(screen.origin.x - 500.0, screen.origin.y, 200.0, 150.0),
    );
    let report = host.engine.apply_layout(
        screen,
        &host.desktop,
        &host.writer,
        &host.desktop_diagnostics,
        host.standins.as_mut(),
    );
    assert!(
        report
            .window_results
            .iter()
            .any(|result| result.transition.kind == spool_domain::TransitionKind::Instant),
        "a park is never animated"
    );
}

#[test]
fn an_animated_echo_absorbs_an_intermediate_frame_and_outlives_an_instant_burst() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    // An intermediate frame of the application's own animation: it contradicts
    // the requested final frame, so an instant round would call it a real move.
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), Rect::new(10.0, 0.0, 120.0, 100.0));
    host.layout_geometry_echoes.insert(
        WindowId(1),
        LayoutGeometryEcho::for_transition(
            Instant::now(),
            WindowId(1),
            1,
            spool_domain::FrameTransition {
                from: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
                to: Rect::new(20.0, 0.0, 140.0, 100.0),
                kind: spool_domain::TransitionKind::Animated,
            },
        )
        .expect("an animated move arms a move echo"),
    );
    let echo = host.layout_geometry_echoes.get(&WindowId(1)).unwrap();
    assert!(
        echo.animated && echo.suppress_until > Instant::now() + LAYOUT_GEOMETRY_ECHO_BURST,
        "an animated round suppresses intermediate frames for longer"
    );

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "an intermediate animation frame must not mark the layout dirty"
    );
}

#[test]
fn an_absorbed_layout_geometry_echo_leaves_one_info_diagnostic_per_round() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let before = diagnostics.0.borrow().len();
    // The round's expected frame, reported by the WindowServer, so the frame
    // comparison absorbs instead of rejecting the echo as a real change.
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), Rect::new(20.0, 0.0, 140.0, 100.0));

    host.layout_geometry_echoes
        .insert(WindowId(1), move_and_resize_echo());
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));

    let first_round = absorbed_echo_diagnostics(&diagnostics, before);
    assert_eq!(
        first_round.len(),
        1,
        "one line per window per suppression round folds the round's other echoes into the first"
    );
    assert_eq!(first_round[0].level, spool_domain::DiagnosticLevel::Info);
    assert_eq!(
        first_round[0].fields.get("window").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        first_round[0].fields.get("fact").map(String::as_str),
        Some("moved")
    );
    let remaining: u64 = first_round[0]
        .fields
        .get("suppression_remaining_ms")
        .expect("the line names the round's remaining budget")
        .parse()
        .expect("the remaining budget is whole milliseconds");
    assert!(
        remaining <= LAYOUT_GEOMETRY_ECHO_BURST.as_millis() as u64,
        "the remaining budget is bounded by the burst window"
    );

    // A later layout write re-arms the same window with a new round, which
    // gets its own line instead of staying silent for the rest of the epoch.
    host.layout_geometry_echoes
        .insert(WindowId(1), move_and_resize_echo());
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    let both_rounds = absorbed_echo_diagnostics(&diagnostics, before);
    assert_eq!(both_rounds.len(), 2);
    assert_eq!(
        both_rounds[1].fields.get("fact").map(String::as_str),
        Some("resized")
    );
}

#[test]
fn facts_that_are_not_absorbed_leave_no_echo_diagnostic() {
    let (mut host, _world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let before = diagnostics.0.borrow().len();

    host.layout_geometry_echoes.insert(
        WindowId(1),
        LayoutGeometryEcho::for_transition(
            Instant::now(),
            WindowId(1),
            1,
            spool_domain::FrameTransition {
                from: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
                to: Rect::new(20.0, 0.0, 100.0, 100.0),
                kind: spool_domain::TransitionKind::Instant,
            },
        )
        .expect("a move arms a move echo"),
    );

    // A different fact kind is never absorbed.
    host.on_window_fact(WindowFactChange::Minimized(WindowId(1)));
    // A fact kind this round does not expect is a genuine change and clears
    // the echo instead of being absorbed.
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    // Another window's move belongs to no echo round.
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "unabsorbed facts must not leave an absorption line"
    );

    // An expired round absorbs nothing, so it leaves no line either.
    host.layout_geometry_echoes
        .insert(WindowId(1), move_and_resize_echo());
    std::thread::sleep(LAYOUT_GEOMETRY_ECHO_BURST + Duration::from_millis(1));
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert_eq!(
        diagnostics.0.borrow().len(),
        before,
        "an expired echo is not absorbed and is not diagnosed"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "the expired echo's move stays a genuine Dirty Mark"
    );
}

/// Owner decision (`.scratch/wm-research/window-management-comparison.md`
/// §3.2): inside the suppression window the fact's frame decides. A frame the
/// write asked for, up to the layout tolerances, is the echo and is absorbed.
#[test]
fn an_echo_whose_window_server_frame_matches_the_write_is_absorbed() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let before = diagnostics.0.borrow().len();

    let expected = Rect::new(20.0, 0.0, 140.0, 100.0);
    host.layout_geometry_echoes.insert(
        WindowId(1),
        LayoutGeometryEcho::for_transition(
            Instant::now(),
            WindowId(1),
            7,
            spool_domain::FrameTransition {
                from: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
                to: expected,
                kind: spool_domain::TransitionKind::Instant,
            },
        )
        .expect("a move arms a move echo"),
    );
    // Within `rectangles_within_tolerance`: 1pt per origin coordinate and 2pt
    // per size dimension.
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), Rect::new(20.5, 0.0, 141.0, 100.0));

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a frame the write asked for is an echo, not a Dirty Mark"
    );

    let absorbed = absorbed_echo_diagnostics(&diagnostics, before);
    assert_eq!(absorbed.len(), 1);
    assert_eq!(
        absorbed[0].fields.get("evidence").map(String::as_str),
        Some("matched")
    );
    assert_eq!(
        absorbed[0]
            .fields
            .get("write_generation")
            .map(String::as_str),
        Some("7")
    );
}

/// A frame the write did not ask for is not an echo: the entry is dropped, the
/// fact marks dirty, and the mismatch is diagnosed apart from the `Info`
/// absorption line.
#[test]
fn an_echo_whose_window_server_frame_contradicts_the_write_is_a_real_change() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let before = diagnostics.0.borrow().len();

    host.layout_geometry_echoes.insert(
        WindowId(1),
        LayoutGeometryEcho::for_transition(
            Instant::now(),
            WindowId(1),
            9,
            spool_domain::FrameTransition {
                from: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
                to: Rect::new(20.0, 0.0, 140.0, 100.0),
                kind: spool_domain::TransitionKind::Instant,
            },
        )
        .expect("a move arms a move echo"),
    );
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), Rect::new(90.0, 0.0, 140.0, 100.0));

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "a frame the write did not ask for stays a genuine Dirty Mark"
    );

    let all: Vec<_> = diagnostics.0.borrow()[before..].to_vec();
    assert!(
        absorbed_echo_diagnostics(&diagnostics, before).is_empty(),
        "a contradicted echo must not leave the absorption line"
    );
    let mismatch = all
        .iter()
        .find(|event| event.message == "layout geometry echo did not match the write")
        .expect("the mismatch is diagnosed");
    assert_eq!(mismatch.level, spool_domain::DiagnosticLevel::Notice);
    assert_eq!(
        mismatch.fields.get("write_generation").map(String::as_str),
        Some("9")
    );
    assert_eq!(
        mismatch.fields.get("expected_frame").map(String::as_str),
        Some("20.0,0.0 140.0x100.0")
    );
    assert_eq!(
        mismatch.fields.get("observed_frame").map(String::as_str),
        Some("90.0,0.0 140.0x100.0")
    );
    assert!(
        !host.layout_geometry_echoes.contains_key(&WindowId(1)),
        "the contradicted round is done; later facts need a new write"
    );
}

/// A geometry fact for a window with no round of its own is untouched: it
/// marks dirty and leaves another window's round armed, exactly as before the
/// frame comparison.
#[test]
fn a_geometry_fact_outside_the_echo_round_is_untouched() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let before = diagnostics.0.borrow().len();
    world
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), Rect::new(20.0, 0.0, 140.0, 100.0));
    host.layout_geometry_echoes
        .insert(WindowId(1), move_and_resize_echo());

    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "a window with no round is a genuine Dirty Mark"
    );
    assert!(
        absorbed_echo_diagnostics(&diagnostics, before).is_empty(),
        "the outside fact leaves no absorption line"
    );
    assert!(
        host.layout_geometry_echoes.contains_key(&WindowId(1)),
        "another window's fact must not disarm this round"
    );
}

/// With no recorded write target there is no evidence either way. Absorbing is
/// the conservative side, but the line says the check had no expectation.
#[test]
fn an_echo_without_a_recorded_expectation_is_absorbed_with_a_diagnostic() {
    let (mut host, _world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let before = diagnostics.0.borrow().len();

    host.layout_geometry_echoes.insert(
        WindowId(1),
        LayoutGeometryEcho {
            suppress_until: Instant::now() + LAYOUT_GEOMETRY_ECHO_BURST,
            window: WindowId(1),
            generation: 3,
            expects_moved: true,
            expects_resized: true,
            expected_frame: None,
            diagnosed: false,
            animated: false,
        },
    );

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "missing expectation is not evidence of a user move"
    );
    let absorbed = absorbed_echo_diagnostics(&diagnostics, before);
    assert_eq!(absorbed.len(), 1);
    assert_eq!(
        absorbed[0].fields.get("evidence").map(String::as_str),
        Some("expectation-missing")
    );
}

/// An adapter that cannot report the WindowServer frame leaves the comparison
/// without evidence; that is absorbed too, and the line says so.
#[test]
fn an_echo_with_an_unreadable_window_server_frame_is_absorbed_with_a_diagnostic() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.layout_geometry_echoes.clear();
    let _ = host.scheduler.take_for_tick();
    let before = diagnostics.0.borrow().len();

    // The fixture answers `window_server_frame` from its injected map first and
    // from the written frames after; removing both leaves no observed frame.
    world.borrow_mut().window_server_frames.remove(&WindowId(1));
    world.borrow_mut().frames.remove(&WindowId(1));

    host.layout_geometry_echoes
        .insert(WindowId(1), move_and_resize_echo());

    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "an unreadable frame is not evidence of a user move"
    );
    let absorbed = absorbed_echo_diagnostics(&diagnostics, before);
    assert_eq!(absorbed.len(), 1);
    assert_eq!(
        absorbed[0].fields.get("evidence").map(String::as_str),
        Some("unreadable")
    );
}

#[test]
fn a_rejected_layout_write_does_not_seed_geometry_echo() {
    let (mut host, world, _) = host_with_state();
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    world
        .borrow_mut()
        .frames
        .insert(WindowId(1), Rect::new(20.0, 40.0, 300.0, 220.0));
    world.borrow_mut().reject_writes_for = Some(WindowId(1));

    host.apply_current_layout();
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));

    assert!(
        host.scheduler
            .take_for_tick()
            .expect("a refused write must not suppress the next genuine move")
            .contains(spool_domain::DirtyReason::WindowMoved)
    );
}

/// ADR-0038 accepted that a handle pixel covered by a normal window is
/// neither visible nor clickable. The panel's input shape no longer decides
/// that alone: a click the WindowServer delivers to a covering window arrives
/// as a Global event, and must not arm a Split Handle or Slot Drag gesture.
/// Only a click that actually reached Spool (Local) may start one.
#[test]
fn a_click_delivered_elsewhere_does_not_start_a_handle_gesture() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    host.engine
        .update_layout_config(|config| config.container_padding = 5.0);
    let _ = host.scheduler.take_for_tick();

    let split_point = Point::new(500.0, 400.0);
    let writes_before = world.borrow().writes;
    let interactive_before = world.borrow().interactive_writes;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point: split_point,
    });
    assert!(
        !host.split_handle_drag.is_active(),
        "a click the WindowServer delivered to another window must not arm the Split Handle"
    );
    assert!(
        host.slot_drag.is_none(),
        "a click the WindowServer delivered to another window must not arm the Slot Drag"
    );
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Global,
        point: split_point,
    });
    assert_eq!(
        world.borrow().writes,
        writes_before,
        "a refused handle click must write no geometry"
    );
    assert_eq!(
        world.borrow().interactive_writes,
        interactive_before,
        "a refused handle click must not take the interactive write path"
    );

    // The same pixel through Spool still arms the handle.
    let slot_rect = slot_drag_handle(&host).handle_rect;
    let slot_point = Point::new(
        slot_rect.origin.x + slot_rect.size.width / 2.0,
        slot_rect.origin.y + slot_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: slot_point,
    });
    assert!(
        host.slot_drag.is_some(),
        "a Local click on a visible handle still starts the Slot Drag"
    );
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: slot_point,
    });
}

#[test]
fn split_handle_drag_changes_only_the_adjacent_ratio_and_keeps_the_gate_until_mouse_up() {
    let (mut host, world, _) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    host.engine
        .update_layout_config(|config| config.container_padding = 5.0);
    let _ = host.scheduler.take_for_tick();

    let regular_writes_before = world.borrow().writes;
    let interactive_writes_before = world.borrow().interactive_writes;
    let reads_before = world.borrow().reads;
    world.borrow_mut().pointer = Point::new(500.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: pointer,
    });
    assert_eq!(
        world.borrow().reads,
        reads_before,
        "Split Handle MouseDown must not take a Slot Drag window snapshot"
    );
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Queued);

    world.borrow_mut().pointer = Point::new(600.0, 400.0);
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: pointer,
    });
    let ratio = current_view(&host.engine).slot_profile().ratio(0);
    assert!(
        ratio > 0.5,
        "the slot profile must follow the drag: {ratio}"
    );
    assert!(ratio < 1.0);

    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: pointer,
    });
    assert!(
        world.borrow().interactive_writes > interactive_writes_before,
        "mouse-up must use the no-readback interactive write path"
    );
    assert_eq!(
        world.borrow().writes,
        regular_writes_before,
        "mouse-up must not run a settled readback layout pass"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("the explicit queued manual reconcile survives the gate")
            .contains(spool_domain::DirtyReason::ManualReconcile)
    );

    host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(1)));
    host.on_window_fact(spool_domain::WindowFactChange::Resized(WindowId(2)));
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "interactive AX writes must not enqueue their own settled reconcile"
    );
    host.on_window_fact(spool_domain::WindowFactChange::Moved(WindowId(999)));
    assert!(
        host.scheduler
            .take_for_tick()
            .expect("unrelated geometry facts still schedule a reconcile")
            .contains(spool_domain::DirtyReason::WindowMoved)
    );
}

#[test]
fn slot_drag_swaps_only_source_and_target_and_commits_once_interactively() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world
        .borrow_mut()
        .windows
        .extend([scripted_window(3), scripted_window(4), scripted_window(5)]);
    for window_id in [WindowId(3), WindowId(4), WindowId(5)] {
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(7)]);
    }
    host.start();
    let _ = install_slot_drag_tree(
        &mut host,
        &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
    );
    let profile = current_view(&host.engine).slot_profile().clone();
    host.engine.add_floating_window(WindowId(5));
    let floating_before = (
        current_view(&host.engine).floating_layer().order().to_vec(),
        current_view(&host.engine)
            .floating_layer()
            .recency()
            .to_vec(),
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let display = host.target_display().unwrap();
    let tree_before = current_view(&host.engine).spine_tree();
    let layouts_before = tree_before.compute_layout(display.visible_frame);
    let leaf_nodes = tree_before.all_leaves();
    let source_node = leaf_nodes
        .iter()
        .find_map(|(node, window)| (*window == WindowId(1)).then_some(*node))
        .unwrap();
    let target_node = leaf_nodes
        .iter()
        .find_map(|(node, window)| (*window == WindowId(3)).then_some(*node))
        .unwrap();
    let source_rect = layouts_before[&source_node];
    let target_rect = layouts_before[&target_node];
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    let target_center = Point::new(
        target_rect.origin.x + target_rect.size.width / 2.0,
        target_rect.origin.y + target_rect.size.height / 2.0,
    );

    world.borrow_mut().activated.clear();
    world.borrow_mut().raised.clear();
    interaction.events.borrow_mut().clear();
    let regular_writes_before = world.borrow().writes;
    let interactive_writes_before = world.borrow().interactive_writes;
    let reads_before = world.borrow().reads;
    let bounds_reads_before = world.borrow().bounds_reads;
    let live_reads_before = world.borrow().live_read_ids.len();
    let limits_reads_before = world.borrow().limits_reads;

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    let reads_after_snapshot = world.borrow().reads;
    let bounds_reads_after_snapshot = world.borrow().bounds_reads;
    assert_eq!(
        bounds_reads_after_snapshot,
        bounds_reads_before + 1,
        "MouseDown snapshots the current display's WindowServer bounds once"
    );
    assert_eq!(
        reads_after_snapshot, reads_before,
        "MouseDown does not need a fresh AX inventory"
    );
    let surfaces = world
        .borrow()
        .backdrop
        .last()
        .cloned()
        .flatten()
        .expect("MouseDown presents the source and candidate target surfaces");
    assert_eq!(
        surfaces
            .iter()
            .filter(|surface| surface.state == BackdropState::DragTarget)
            .count(),
        3
    );
    assert!(
        surfaces
            .iter()
            .any(|surface| surface.state == BackdropState::DragSource
                && surface.key == BackdropSurfaceKey::Window(handle.source_window))
    );
    assert!(
        !surfaces
            .iter()
            .any(|surface| surface.state == BackdropState::DragTargetActive)
    );
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });

    let view = current_view(&host.engine);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(3), WindowId(2), WindowId(1), WindowId(4)],
        "only the source and target Slot contents exchange"
    );
    assert_eq!(view.slot_profile(), &profile);
    assert_eq!(view.focus_owner(), FocusOwner::Tiling(WindowId(1)));
    assert_eq!(
        (
            view.floating_layer().order().to_vec(),
            view.floating_layer().recency().to_vec(),
        ),
        floating_before,
        "Slot Drag does not change Floating Layer stack or MRU order"
    );
    assert!(world.borrow().activated.is_empty());
    assert!(world.borrow().raised.is_empty());
    assert_eq!(world.borrow().writes, regular_writes_before);
    assert_eq!(
        world.borrow().interactive_writes - interactive_writes_before,
        2,
        "one interactive layout writes only the two swapped windows"
    );
    assert_eq!(world.borrow().reads, reads_after_snapshot);
    assert_eq!(
        world.borrow().bounds_reads,
        bounds_reads_after_snapshot,
        "the drag commit reads no more WindowServer bounds"
    );
    assert_eq!(world.borrow().live_read_ids.len(), live_reads_before);
    assert_eq!(world.borrow().limits_reads, limits_reads_before);

    let tree_after = view.spine_tree();
    assert_eq!(
        tree_after.compute_layout(display.visible_frame),
        layouts_before,
        "the swap changes content, not any Slot rectangle"
    );
    assert_eq!(
        tree_after
            .all_leaves()
            .into_iter()
            .map(|(node, _)| node)
            .collect::<Vec<_>>(),
        leaf_nodes.iter().map(|(node, _)| *node).collect::<Vec<_>>(),
        "split direction and node identity remain in place"
    );
    assert_eq!(world.borrow().frames[&WindowId(1)], target_rect);
    assert_eq!(world.borrow().frames[&WindowId(3)], source_rect);
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "successful Slot Drag must not enqueue a settled reconcile"
    );
    assert!(
        presented_drag_state_of(&world, BackdropState::DragTargetActive),
        "the hovered target is painted as the active one"
    );
    assert!(
        !last_backdrop_has_drag_state(&world),
        "MouseUp clears every Slot feedback surface"
    );

    for window_id in [WindowId(1), WindowId(3)] {
        host.on_window_fact(WindowFactChange::Moved(window_id));
        host.on_window_fact(WindowFactChange::Resized(window_id));
    }
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "interactive Layout Geometry Echoes are absorbed"
    );
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::WindowMoved)),
        "unrelated geometry facts still dirty the scheduler"
    );
}

/// The bounds inventory carries system windows as well as app windows. The
/// Space under the pointer owns a backdrop at the display frame, and the Dock
/// owns one too; the WindowServer lists both ahead of every app window.
/// Counting them as occluders refuses every candidate Slot while the gesture
/// still arms and paints its Source/Target feedback: the pointer sees blue
/// targets it can never drop on.
#[test]
fn system_windowserver_windows_never_mask_a_slot_drag_target() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world.borrow_mut().windows.push(scripted_window(3));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    host.start();
    let _ = install_slot_drag_tree(&mut host, &[WindowId(1), WindowId(2), WindowId(3)]);
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let display = host.target_display().unwrap();
    let tree = current_view(&host.engine).spine_tree();
    let layouts = tree.compute_layout(display.visible_frame);
    let target_node = tree
        .all_leaves()
        .into_iter()
        .find_map(|(node, window)| (window == WindowId(3)).then_some(node))
        .unwrap();
    let target_rect = layouts[&target_node];
    let target_center = Point::new(
        target_rect.origin.x + target_rect.size.width / 2.0,
        target_rect.origin.y + target_rect.size.height / 2.0,
    );
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );

    // System windows: on screen, the whole display frame, first in the
    // WindowServer order, and not app windows.
    for (id, owner, layer) in [
        (900, "WindowManager", WindowLayer::Other(-2_147_483_603)),
        (901, "Dock", WindowLayer::Dock),
    ] {
        let mut system_window = scripted_window(id);
        system_window.window.pid = ProcessId(9);
        system_window.window.app_name = Some(owner.into());
        system_window.window.layer = layer;
        system_window.window.cg_bounds = Some(display.frame);
        system_window.frame = Some(display.frame);
        system_window.subrole = None;
        world.borrow_mut().windows.insert(0, system_window);
        world
            .borrow_mut()
            .spaces
            .insert(WindowId(id), vec![SpaceId(7)]);
    }

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    assert_eq!(
        host.slot_drag
            .as_ref()
            .expect("the focused Slot handle still arms Slot Drag")
            .target_slot(target_center),
        Some(2),
        "the backdrop must not mask the target Slot under the pointer"
    );
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });

    assert_eq!(
        current_view(&host.engine).window_chain().window_ids(),
        vec![WindowId(3), WindowId(2), WindowId(1)],
        "releasing over a target commits exactly one swap"
    );
    assert_eq!(
        current_view(&host.engine).focus_owner(),
        FocusOwner::Tiling(WindowId(1)),
        "the swap keeps focus following the dragged content"
    );
    assert!(
        presented_drag_state_of(&world, BackdropState::DragTargetActive),
        "the hovered target is painted as the active one"
    );
}

/// A window that is not in this Space's on-screen inventory cannot mask a
/// Slot Drag target. The bounds port reads the WindowServer's on-screen list,
/// which omits off-screen windows and the windows of other Spaces. An
/// inventory that kept them -- or that read the `OptionAll` list without an
/// on-screen filter -- would let a window the user cannot see refuse every
/// drop whose bounds it happens to cover.
#[test]
fn offscreen_and_other_space_windows_never_mask_a_slot_drag_target() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world.borrow_mut().windows.push(scripted_window(3));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    host.start();
    let _ = install_slot_drag_tree(&mut host, &[WindowId(1), WindowId(2), WindowId(3)]);
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let display = host.target_display().unwrap();
    let tree = current_view(&host.engine).spine_tree();
    let layouts = tree.compute_layout(display.visible_frame);
    let target_node = tree
        .all_leaves()
        .into_iter()
        .find_map(|(node, window)| (window == WindowId(3)).then_some(node))
        .unwrap();
    let target_rect = layouts[&target_node];
    let target_center = Point::new(
        target_rect.origin.x + target_rect.size.width / 2.0,
        target_rect.origin.y + target_rect.size.height / 2.0,
    );
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );

    // Both cover the target center exactly and are listed ahead of every app
    // window. One is off screen, the other belongs to another Known Space;
    // neither is part of this Space's on-screen inventory.
    let mut offscreen = scripted_window(40);
    offscreen.window.is_on_screen = false;
    offscreen.window.cg_bounds = Some(target_rect);
    offscreen.frame = Some(target_rect);
    world.borrow_mut().windows.insert(0, offscreen);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(40), vec![SpaceId(7)]);

    let mut other_space = scripted_window(41);
    other_space.window.cg_bounds = Some(target_rect);
    other_space.frame = Some(target_rect);
    world.borrow_mut().windows.insert(0, other_space);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(41), vec![SpaceId(8)]);

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    assert_eq!(
        host.slot_drag
            .as_ref()
            .expect("the focused Slot handle still arms Slot Drag")
            .target_slot(target_center),
        Some(2),
        "an off-screen or other-Space window cannot mask the target Slot"
    );
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });

    assert_eq!(
        current_view(&host.engine).window_chain().window_ids(),
        vec![WindowId(3), WindowId(2), WindowId(1)],
        "the release under an invisible occluder still commits the swap"
    );
}

/// The bounds inventory is read as the WindowServer's front-to-back order. A
/// Normal on-screen window listed before the target's own record covers the
/// pointer and must refuse the drop; a window listed after the target does not
/// mask it (pinned in `spool-domain::slot_drag`). This is the list-order
/// contract the Slot Drag gesture relies on.
#[test]
fn a_window_in_front_in_the_bounds_order_masks_a_slot_drag_target() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world.borrow_mut().windows.push(scripted_window(3));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    host.start();
    let _ = install_slot_drag_tree(&mut host, &[WindowId(1), WindowId(2), WindowId(3)]);
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let display = host.target_display().unwrap();
    let tree = current_view(&host.engine).spine_tree();
    let layouts = tree.compute_layout(display.visible_frame);
    let target_node = tree
        .all_leaves()
        .into_iter()
        .find_map(|(node, window)| (window == WindowId(3)).then_some(node))
        .unwrap();
    let target_rect = layouts[&target_node];
    let target_center = Point::new(
        target_rect.origin.x + target_rect.size.width / 2.0,
        target_rect.origin.y + target_rect.size.height / 2.0,
    );
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );

    let mut front = scripted_window(42);
    front.window.cg_bounds = Some(target_rect);
    front.frame = Some(target_rect);
    world.borrow_mut().windows.insert(0, front);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(42), vec![SpaceId(7)]);

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    assert_eq!(
        host.slot_drag
            .as_ref()
            .expect("the focused Slot handle still arms Slot Drag")
            .target_slot(target_center),
        None,
        "a window listed in front of the target covers the pointer"
    );
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });

    assert_eq!(
        current_view(&host.engine).window_chain().window_ids(),
        vec![WindowId(1), WindowId(2), WindowId(3)],
        "releasing over a covered Slot is a cancel, not a swap"
    );
}

#[test]
fn slot_drag_handle_follows_tiling_focus_and_disappears_for_floating_focus() {
    let interaction = RecordingInteraction::default();
    let (mut host, _, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    interaction.events.borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(WindowId(2)),
            ..
        }
    ));
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event.ends_with(":2:1"))
    );

    interaction.events.borrow_mut().clear();
    let _ = host.execute(EngineCommand::ToggleFloating);
    assert_eq!(
        interaction.events.borrow().last().map(String::as_str),
        Some("slot-handle-hide:7")
    );
}

fn resident_handle_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingInteraction,
) {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world.borrow_mut().windows = vec![live_window(WindowId(1)), live_window(WindowId(2))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(7)]),
    ]);
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    install_drag_tree(&mut host);
    host.present_current_interaction();
    (host, world, interaction)
}

fn handle_destroyed(events: &RefCell<Vec<String>>) -> bool {
    events.borrow().iter().any(|event| {
        event.starts_with("slot-handle-destroy:")
            || event.starts_with("split-handle-destroy:")
            || event == "retain:0"
    })
}

#[test]
fn a_space_switch_keeps_resident_handles_and_reuses_their_windows() {
    let (mut host, world, interaction) = resident_handle_host();
    let slot_window = interaction
        .slot_handle_window(SpaceId(7))
        .expect("Space 7 presents a resident Slot Drag Handle");
    assert!(
        interaction.has_split_handles_for(SpaceId(7)),
        "the split tree presents resident Split Handles"
    );
    interaction.events.borrow_mut().clear();

    world.borrow_mut().space = SpaceId(8);
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert!(
        !handle_destroyed(&interaction.events),
        "leaving a Space must not destroy its resident handles: {:?}",
        interaction.events.borrow()
    );
    assert_eq!(
        interaction.slot_handle_window(SpaceId(7)),
        Some(slot_window),
        "Space 7 keeps the same Slot Drag Handle window while it is off screen"
    );
    assert!(
        interaction.has_split_handles_for(SpaceId(7)),
        "Space 7 keeps its Split Handle windows while it is off screen"
    );
    assert!(
        interaction
            .retained
            .borrow()
            .iter()
            .all(|set| !set.is_empty()),
        "a Space switch never retires every handle"
    );

    world.borrow_mut().space = SpaceId(7);
    world.borrow_mut().displays[0].current_space = Some(SpaceId(7));
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        interaction.slot_handle_window(SpaceId(7)),
        Some(slot_window),
        "returning to Space 7 reuses the resident window instead of rebuilding it"
    );
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == &format!("slot-handle:7:{slot_window}:1:0")),
        "the returning Space is presented with the original window identity: {:?}",
        interaction.events.borrow()
    );
    assert!(
        !handle_destroyed(&interaction.events),
        "the A→B→A round trip never destroys a resident handle"
    );
}

#[test]
fn a_slot_handle_placement_change_moves_the_same_space_window() {
    let (mut host, _, interaction) = resident_handle_host();
    let slot_window = interaction
        .slot_handle_window(SpaceId(7))
        .expect("Space 7 presents a resident Slot Drag Handle");
    interaction.events.borrow_mut().clear();

    assert!(matches!(
        host.execute(EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        }),
        EngineCommandResult::Focused {
            owner: FocusOwner::Tiling(WindowId(2)),
            ..
        }
    ));

    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == &format!("slot-handle:7:{slot_window}:2:1")),
        "the handle follows the new focused Slot: {:?}",
        interaction.events.borrow()
    );
    assert_eq!(
        interaction.slot_handle_window(SpaceId(7)),
        Some(slot_window),
        "a placement change moves the existing window instead of replacing it"
    );
    assert!(!handle_destroyed(&interaction.events));
}

#[test]
fn a_vanished_container_destroys_only_its_split_handle() {
    let (mut host, world, interaction) = resident_handle_host();
    let slot_window = interaction
        .slot_handle_window(SpaceId(7))
        .expect("Space 7 presents a resident Slot Drag Handle");
    assert!(interaction.has_split_handles_for(SpaceId(7)));
    interaction.events.borrow_mut().clear();

    world
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(2));
    world.borrow_mut().spaces.remove(&WindowId(2));
    host.on_window_fact(WindowFactChange::Vanished(WindowId(2)));
    host.on_tick();

    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("split-handle-destroy:7:")),
        "the boundary that no longer exists is destroyed: {:?}",
        interaction.events.borrow()
    );
    assert!(!interaction.has_split_handles_for(SpaceId(7)));
    assert_eq!(
        interaction.slot_handle_window(SpaceId(7)),
        Some(slot_window),
        "losing a boundary must not destroy the Space's Slot Drag Handle"
    );
}

#[test]
fn daemon_shutdown_retires_every_resident_handle() {
    let (mut host, _, interaction) = resident_handle_host();
    assert!(interaction.slot_handle_window(SpaceId(7)).is_some());
    assert!(interaction.has_split_handles_for(SpaceId(7)));
    interaction.events.borrow_mut().clear();

    host.shutdown();

    assert!(
        interaction.slot_handle_windows.borrow().is_empty(),
        "shutdown destroys the resident Slot Drag Handles"
    );
    assert!(
        !interaction.has_split_handles_for(SpaceId(7)),
        "shutdown destroys the resident Split Handles"
    );
    assert_eq!(
        interaction.retained.borrow().last(),
        Some(&BTreeSet::new()),
        "shutdown retires every Space at once"
    );
    assert!(handle_destroyed(&interaction.events));
}

#[test]
fn slot_drag_does_not_arm_when_occlusion_inventory_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    install_drag_tree(&mut host);
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let chain_before = current_view(&host.engine).window_chain().window_ids();
    let writes_before = world.borrow().interactive_writes;
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    world.borrow_mut().fail_windows = true;

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });

    assert!(host.slot_drag.is_none());
    assert_eq!(
        current_view(&host.engine).window_chain().window_ids(),
        chain_before
    );
    assert_eq!(world.borrow().interactive_writes, writes_before);
    assert!(host.scheduler.take_for_tick().is_none());
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.message == "slot drag window inventory unreadable"
            && event
                .fields
                .get("reason")
                .is_some_and(|reason| reason.contains("synthetic window enumeration"))
    }));
    assert_eq!(
        host.request_reconcile(),
        ManualReconcileOutcome::Retrying,
        "the unreadable window inventory also defers the manual reconcile"
    );
}

/// The AX window snapshot is invalidated by the very window writes and Space
/// events that precede a press, so a mouse-down can land while the background
/// snapshot is between generations. A pointer gesture is not a reconcile pass:
/// it must wait for one fresh generation instead of dropping an explicit grab
/// on Spool's own Slot Drag Handle.
#[test]
fn a_slot_drag_handle_press_survives_an_invalidated_window_inventory() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    {
        let mut world = world.borrow_mut();
        world.fail_windows_until_snapshot_ensured = true;
        world.snapshot_ensures = 0;
        world.snapshot_commits = 0;
    }
    interaction.events.borrow_mut().clear();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });

    assert!(
        host.slot_drag.is_some(),
        "a stale AX inventory must not swallow the Slot Drag Handle press"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        1,
        "the pointer path waits for exactly one fresh snapshot generation"
    );
    assert_eq!(
        world.borrow().snapshot_commits,
        1,
        "the pointer path releases the pinned generation when it is done"
    );
    assert!(
        presented_drag_state(&world),
        "the drag starts with the source Slot presented"
    );
}

/// Occlusion only needs WindowServer bounds. Reading them must not depend on
/// an AX snapshot generation: a full AX capture outlasts any wait a mouse-down
/// can afford, so a press would be dropped even though the bounds inventory is
/// readily available.
#[test]
fn a_slot_drag_handle_press_reads_windowserver_bounds_without_waiting_for_ax() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    let _ = host.scheduler.take_for_tick();

    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    {
        let mut world = world.borrow_mut();
        world.fail_windows = true;
        world.fail_windows_until_snapshot_ensured = false;
        world.cg_inventory_readable = true;
        world.snapshot_ensures = 0;
        world.snapshot_commits = 0;
    }
    interaction.events.borrow_mut().clear();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });

    assert!(
        host.slot_drag.is_some(),
        "the WindowServer bounds inventory arms the drag while the AX snapshot is stale"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        0,
        "the press must not wait for an AX snapshot generation"
    );
    assert!(
        presented_drag_state(&world),
        "the drag starts with the source Slot presented"
    );
}

/// space-activation/03's stand-in Space guard runs after the Slot Drag and
/// Split Handle hit tests. A press on the handle must therefore own the
/// gesture even when a stand-in that the guard would refuse sits under it.
#[test]
fn a_stand_in_space_refusal_does_not_swallow_a_slot_drag_handle_press() {
    let standins = TestStandIns {
        stand_in: Some((WindowId(1), Rect::new(0.0, 25.0, 1000.0, 750.0))),
    };
    let (mut host, world, _) = host_with_state_and_stand_ins(Box::new(standins));
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(2))
            .without_layout_facts(),
    );
    // The stand-in's live membership is another Space, so a click at this point
    // is refused by the pointer Space guard unless a Spool gesture claims it.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    assert!(
        Rect::new(0.0, 25.0, 1000.0, 750.0).contains(handle_center),
        "the stand-in is under the handle, so the press reaches the guard only if no gesture claims it"
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });

    assert!(
        host.slot_drag.is_some(),
        "the Slot Drag Handle owns the press before the stand-in Space guard"
    );
    assert!(
        world.borrow().activated.is_empty(),
        "the refused stand-in is never activated"
    );
}

#[test]
fn invalid_slot_drag_release_has_no_effect_and_reopens_the_gate() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world
        .borrow_mut()
        .windows
        .extend([scripted_window(3), scripted_window(4)]);
    for window_id in [WindowId(3), WindowId(4)] {
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(7)]);
    }
    host.start();
    let _ = install_slot_drag_tree(
        &mut host,
        &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let view = current_view(&host.engine);
    let chain_before = view.window_chain().window_ids();
    let profile_before = view.slot_profile().clone();
    let focus_before = view.focus_owner();
    let frames_before = world.borrow().frames.clone();
    let writes_before = world.borrow().interactive_writes;
    let regular_writes_before = world.borrow().writes;
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    let source_center = Point::new(
        handle.slot_rect.origin.x + handle.slot_rect.size.width / 2.0,
        handle.slot_rect.origin.y + handle.slot_rect.size.height / 2.0,
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: source_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: source_center,
    });

    let view = current_view(&host.engine);
    assert_eq!(view.window_chain().window_ids(), chain_before);
    assert_eq!(view.slot_profile(), &profile_before);
    assert_eq!(view.focus_owner(), focus_before);
    assert_eq!(world.borrow().frames, frames_before);
    assert_eq!(world.borrow().interactive_writes, writes_before);
    assert_eq!(world.borrow().writes, regular_writes_before);
    assert!(host.scheduler.take_for_tick().is_none());
    assert_eq!(
        interaction.events.borrow().last().map(String::as_str),
        Some("cursor:Arrow")
    );
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
}

#[test]
fn slot_drag_without_a_target_cancels_and_reopens_the_gate() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    host.start();
    let config = current_view(&host.engine).spine_tree().config;
    let chain = spool_domain::WindowChain::from_entries(vec![spool_domain::WindowChainEntry {
        window_id: WindowId(1),
        first_seen_seq: 0,
    }]);
    let tree = spool_domain::spine_tree(&chain, &spool_domain::SlotProfile::default(), config);
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(tree.root().unwrap().clone())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let chain_before = current_view(&host.engine).window_chain().window_ids();
    let writes_before = world.borrow().interactive_writes;
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    let surfaces = last_backdrop_surfaces(&world);
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].state, BackdropState::DragSource);
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: handle_center,
    });

    assert!(host.slot_drag.is_none());
    assert_eq!(
        current_view(&host.engine).window_chain().window_ids(),
        chain_before
    );
    assert_eq!(world.borrow().interactive_writes, writes_before);
    assert!(host.scheduler.take_for_tick().is_none());
    assert_eq!(
        interaction.events.borrow().last().map(String::as_str),
        Some("cursor:OpenHand"),
        "an invalid release over the Handle restores its ordinary hover cursor"
    );
    assert!(!last_backdrop_has_drag_state(&world));
}

#[test]
fn a_screen_covering_source_keeps_its_drag_outline_surface() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let config = current_view(&host.engine).spine_tree().config;
    let chain = spool_domain::WindowChain::from_entries(vec![spool_domain::WindowChainEntry {
        window_id: WindowId(1),
        first_seen_seq: 0,
    }]);
    let tree = spool_domain::spine_tree(&chain, &spool_domain::SlotProfile::default(), config);
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(tree.root().unwrap().clone())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    let visible = host.target_display().expect("display").visible_frame;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(1),
        spool_domain::WindowFact {
            frame: Some(visible),
            is_full_screen: true,
        },
    );

    let handle = slot_drag_handle(&host);
    let center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: center,
    });
    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .any(|surface| surface.state == BackdropState::DragSource),
        "a covering window must keep its Floating drag outline: {surfaces:?}"
    );
}

#[test]
fn cancelling_an_invisible_space_slot_drag_clears_that_overlay() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let config = current_view(&host.engine).spine_tree().config;
    let chain = spool_domain::WindowChain::from_entries(vec![spool_domain::WindowChainEntry {
        window_id: WindowId(1),
        first_seen_seq: 0,
    }]);
    let tree = spool_domain::spine_tree(&chain, &spool_domain::SlotProfile::default(), config);
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(tree.root().unwrap().clone())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    let handle = slot_drag_handle(&host);
    let center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: center,
    });
    let canceled_space = host.engine.current_space().expect("current space");
    let presentations_before = world.borrow().backdrop.len();

    host.cancel_pointer_interactions_not_visible(&BTreeSet::new());

    let (cleared, presentations) = {
        let world = world.borrow();
        let cleared = world.backdrop[presentations_before..]
            .iter()
            .zip(&world.backdrop_spaces[presentations_before..])
            .any(|(surfaces, space)| surfaces.is_none() && *space == Some(canceled_space));
        (cleared, world.backdrop[presentations_before..].to_vec())
    };
    assert!(
        cleared,
        "canceling the invisible Space must clear its overlay before any repaint: {presentations:?}"
    );
}

#[test]
fn slot_drag_any_tracked_window_loss_cancels_before_release() {
    for (label, change) in [
        ("target vanished", WindowFactChange::Vanished(WindowId(3))),
        ("source minimized", WindowFactChange::Minimized(WindowId(1))),
    ] {
        let interaction = RecordingInteraction::default();
        let (mut host, world, _) = host_with_state_components(
            Box::new(TestStandIns::default()),
            Box::new(interaction.clone()),
        );
        world
            .borrow_mut()
            .windows
            .extend([scripted_window(3), scripted_window(4)]);
        for window_id in [WindowId(3), WindowId(4)] {
            world
                .borrow_mut()
                .spaces
                .insert(window_id, vec![SpaceId(7)]);
        }
        host.start();
        let _ = install_slot_drag_tree(
            &mut host,
            &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
        );
        host.apply_current_layout();
        absorb_settled_layout_echoes(&mut host);
        let _ = host.scheduler.take_for_tick();

        let chain_before = current_view(&host.engine).window_chain().window_ids();
        let writes_before = world.borrow().interactive_writes;
        let handle = slot_drag_handle(&host);
        let handle_center = Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        );
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Local,
            point: handle_center,
        });
        let target_rect = host
            .slot_drag
            .as_ref()
            .unwrap()
            .targets()
            .next()
            .unwrap()
            .slot_rect;
        let target_center = Point::new(
            target_rect.origin.x + target_rect.size.width / 2.0,
            target_rect.origin.y + target_rect.size.height / 2.0,
        );
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point: target_center,
        });

        host.on_window_fact(change);
        assert!(host.slot_drag.is_none(), "{label}");
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Local,
            point: target_center,
        });

        assert_eq!(
            current_view(&host.engine).window_chain().window_ids(),
            chain_before,
            "{label} must not reuse the frozen target"
        );
        assert_eq!(world.borrow().interactive_writes, writes_before);
        let _ = host.scheduler.take_for_tick();
    }
}

#[test]
fn slot_drag_profile_change_cancels_before_the_old_target_can_commit() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world
        .borrow_mut()
        .windows
        .extend([scripted_window(3), scripted_window(4)]);
    for window_id in [WindowId(3), WindowId(4)] {
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(7)]);
    }
    host.start();
    let _ = install_slot_drag_tree(
        &mut host,
        &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let chain_before = current_view(&host.engine).window_chain().window_ids();
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    let target_rect = host
        .slot_drag
        .as_ref()
        .unwrap()
        .targets()
        .next()
        .unwrap()
        .slot_rect;
    let target_center = Point::new(
        target_rect.origin.x + target_rect.size.width / 2.0,
        target_rect.origin.y + target_rect.size.height / 2.0,
    );

    assert!(matches!(
        host.execute(spool_domain::EngineCommand::SetSlotProfileRatio {
            slot: 0,
            ratio: 0.73,
        }),
        spool_domain::EngineCommandResult::SlotProfileEdited {
            outcome: spool_domain::SlotProfileEditOutcome::Applied,
        }
    ));
    assert!(host.slot_drag.is_none());
    let writes_after_profile_change = world.borrow().interactive_writes;

    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    assert_eq!(
        current_view(&host.engine).window_chain().window_ids(),
        chain_before
    );
    assert_eq!(
        world.borrow().interactive_writes,
        writes_after_profile_change
    );
}

#[test]
fn slot_drag_source_disappearance_cancels_without_commit_or_drag_dirty_mark() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world
        .borrow_mut()
        .windows
        .extend([scripted_window(3), scripted_window(4)]);
    for window_id in [WindowId(3), WindowId(4)] {
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(7)]);
    }
    host.start();
    let _ = install_slot_drag_tree(
        &mut host,
        &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let view = current_view(&host.engine);
    let chain_before = view.window_chain().window_ids();
    let profile_before = view.slot_profile().clone();
    let focus_before = view.focus_owner();
    let frames_before = world.borrow().frames.clone();
    let writes_before = world.borrow().interactive_writes;
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    let target_rect = host
        .slot_drag
        .as_ref()
        .unwrap()
        .targets()
        .next()
        .unwrap()
        .slot_rect;
    let target_center = Point::new(
        target_rect.origin.x + target_rect.size.width / 2.0,
        target_rect.origin.y + target_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    interaction.events.borrow_mut().clear();

    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    assert!(host.slot_drag.is_none());
    assert!(!last_backdrop_has_drag_state(&world));
    assert_eq!(
        interaction.events.borrow().last().map(String::as_str),
        Some("cursor:Arrow")
    );
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("source disappearance itself remains a reconcile reason");
    assert_eq!(
        mark.reasons().collect::<Vec<_>>(),
        vec![spool_domain::DirtyReason::WindowVanished]
    );

    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });

    let view = current_view(&host.engine);
    assert_eq!(view.window_chain().window_ids(), chain_before);
    assert_eq!(view.slot_profile(), &profile_before);
    assert_eq!(view.focus_owner(), focus_before);
    assert_eq!(world.borrow().frames, frames_before);
    assert_eq!(world.borrow().interactive_writes, writes_before);
    assert!(host.scheduler.take_for_tick().is_none());
}

#[test]
fn slot_drag_lifecycle_interruptions_cancel_and_release_the_gate() {
    for interruption in [
        "space",
        "display",
        "applicationHidden",
        "stageManager",
        "candidateAppeared",
    ] {
        let interaction = RecordingInteraction::default();
        let (mut host, world, _) = host_with_state_components(
            Box::new(TestStandIns::default()),
            Box::new(interaction.clone()),
        );
        world
            .borrow_mut()
            .windows
            .extend([scripted_window(3), scripted_window(4)]);
        for window_id in [WindowId(3), WindowId(4)] {
            world
                .borrow_mut()
                .spaces
                .insert(window_id, vec![SpaceId(7)]);
        }
        world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
        host.start();
        let _ = install_slot_drag_tree(
            &mut host,
            &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
        );
        host.apply_current_layout();
        absorb_settled_layout_echoes(&mut host);
        let _ = host.scheduler.take_for_tick();
        let chain_before = current_view(&host.engine).window_chain().window_ids();
        let writes_before = world.borrow().interactive_writes;
        let handle = slot_drag_handle(&host);
        let handle_center = Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        );
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Local,
            point: handle_center,
        });
        let target_rect = host
            .slot_drag
            .as_ref()
            .unwrap()
            .targets()
            .next()
            .unwrap()
            .slot_rect;
        let target_center = Point::new(
            target_rect.origin.x + target_rect.size.width / 2.0,
            target_rect.origin.y + target_rect.size.height / 2.0,
        );
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point: target_center,
        });

        match interruption {
            "space" => {
                world.borrow_mut().space = SpaceId(8);
                world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
                host.on_system_event(SystemEvent::SpaceChanged);
            }
            "display" => host.on_system_event(SystemEvent::DisplaysChanged),
            "applicationHidden" => host.on_system_event(SystemEvent::ApplicationHidden),
            "stageManager" => host
                .on_stage_manager_observation(spool_domain::StageManagerObservation::Enabled(true)),
            "candidateAppeared" => host.on_window_fact(WindowFactChange::Appeared(WindowId(9))),
            _ => unreachable!(),
        }

        assert!(host.slot_drag.is_none(), "{interruption}");
        assert!(
            !handle_destroyed(&interaction.events),
            "{interruption} must not retire resident handle windows"
        );
        assert!(
            !last_backdrop_has_drag_state(&world),
            "{interruption} clears Slot feedback"
        );
        assert!(
            interaction
                .events
                .borrow()
                .iter()
                .any(|event| event == "cursor:Arrow"),
            "{interruption} restores the cursor"
        );
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Local,
            point: target_center,
        });
        assert_eq!(
            current_view(&host.engine).window_chain().window_ids(),
            chain_before,
            "{interruption} cannot reuse the frozen target"
        );
        assert_eq!(world.borrow().interactive_writes, writes_before);
        let _ = host.scheduler.take_for_tick();
        assert_eq!(
            host.request_reconcile(),
            if interruption == "stageManager" {
                ManualReconcileOutcome::Paused
            } else {
                ManualReconcileOutcome::Ran
            }
        );
    }
}

#[test]
fn pointer_gestures_outside_the_slot_drag_handle_remain_unowned() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world
        .borrow_mut()
        .windows
        .extend([scripted_window(3), scripted_window(4)]);
    for window_id in [WindowId(3), WindowId(4)] {
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(7)]);
    }
    host.start();
    let _ = install_slot_drag_tree(
        &mut host,
        &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    interaction.events.borrow_mut().clear();

    let frames_before = world.borrow().frames.clone();
    let reads_before = world.borrow().reads;
    let writes_before = world.borrow().interactive_writes;
    let regular_writes_before = world.borrow().writes;
    let chain_before = current_view(&host.engine).window_chain().window_ids();
    let profile_before = current_view(&host.engine).slot_profile().clone();
    let focus_before = current_view(&host.engine).focus_owner();
    let handle = slot_drag_handle(&host);
    let content_point = Point::new(
        handle.slot_rect.origin.x + handle.slot_rect.size.width / 2.0,
        handle.slot_rect.origin.y + handle.slot_rect.size.height / 2.0,
    );
    let titlebar_point = Point::new(
        handle.slot_rect.origin.x + handle.slot_rect.size.width * 0.25,
        handle.slot_rect.origin.y + 10.0,
    );
    // Release over a *different* Slot: a native drag crossing another Slot must
    // not be armed, committed, or cancelled by Slot Drag.
    let target_frame = world.borrow().frames[&WindowId(3)];
    let target_point = Point::new(
        target_frame.origin.x + target_frame.size.width / 2.0,
        target_frame.origin.y + target_frame.size.height / 2.0,
    );
    assert!(!handle.slot_rect.contains(target_point));

    for start in [content_point, titlebar_point] {
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Local,
            point: start,
        });
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point: target_point,
        });
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Local,
            point: target_point,
        });
    }

    assert!(host.slot_drag.is_none(), "native drags never own Slot Drag");
    assert!(!host.split_handle_drag.is_active());
    assert_eq!(world.borrow().frames, frames_before);
    assert_eq!(world.borrow().interactive_writes, writes_before);
    assert_eq!(
        world.borrow().writes,
        regular_writes_before,
        "native drags crossing another Slot perform no settled layout"
    );
    assert_eq!(
        world.borrow().reads,
        reads_before,
        "native drags outside the Slot Drag Handle never snapshot windows"
    );
    let view = current_view(&host.engine);
    assert_eq!(view.window_chain().window_ids(), chain_before);
    assert_eq!(view.slot_profile(), &profile_before);
    assert_eq!(view.focus_owner(), focus_before);
    assert!(host.scheduler.take_for_tick().is_none());
    let events = interaction.events.borrow();
    assert!(!events.iter().any(|event| event == "cursor:ClosedHand"));
    assert!(
        !presented_drag_state(&world),
        "native drags never present a backdrop state"
    );
    assert!(
        !events
            .iter()
            .any(|event| event.starts_with("slot-handle:")
                && !event.starts_with("slot-handle-hide:")),
        "native drags never move or replace the Slot Drag Handle: {events:?}"
    );
}

/// Both cases are app windows at the Normal layer: a managed float and a
/// window Spool does not manage. Either one covers the target Slot, so the
/// drop is refused. System-level windows (the Space backdrop, the Dock, the
/// menu bar) are a different class and never occlude; see
/// `system_windowserver_windows_never_mask_a_slot_drag_target`.
#[test]
fn slot_drag_rejects_floating_and_ignored_window_occlusion() {
    for (occluder, floating) in [(WindowId(5), true), (WindowId(6), false)] {
        let interaction = RecordingInteraction::default();
        let (mut host, world, _) = host_with_state_components(
            Box::new(TestStandIns::default()),
            Box::new(interaction.clone()),
        );
        world
            .borrow_mut()
            .windows
            .insert(0, scripted_window(occluder.0));
        world
            .borrow_mut()
            .windows
            .extend([scripted_window(3), scripted_window(4)]);
        for window_id in [WindowId(3), WindowId(4), occluder] {
            world
                .borrow_mut()
                .spaces
                .insert(window_id, vec![SpaceId(7)]);
        }
        host.start();
        let _ = install_slot_drag_tree(
            &mut host,
            &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
        );
        if floating {
            host.engine.add_floating_window(occluder);
        }

        let display = host.target_display().unwrap();
        let tree = current_view(&host.engine).spine_tree();
        let target_node = tree
            .all_leaves()
            .into_iter()
            .find_map(|(node, window)| (window == WindowId(3)).then_some(node))
            .unwrap();
        let target_rect = tree.compute_layout(display.visible_frame)[&target_node];
        if let Some(window) = world
            .borrow_mut()
            .windows
            .iter_mut()
            .find(|window| window.id() == occluder)
        {
            window.window.cg_bounds = Some(target_rect);
            window.window.layer = WindowLayer::Normal;
            window.frame = Some(target_rect);
        }
        host.apply_current_layout();
        absorb_settled_layout_echoes(&mut host);
        let _ = host.scheduler.take_for_tick();
        interaction.events.borrow_mut().clear();

        let chain_before = current_view(&host.engine).window_chain().window_ids();
        let writes_before = world.borrow().interactive_writes;
        let handle = slot_drag_handle(&host);
        let handle_center = Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        );
        let target_center = Point::new(
            target_rect.origin.x + target_rect.size.width / 2.0,
            target_rect.origin.y + target_rect.size.height / 2.0,
        );

        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Local,
            point: handle_center,
        });
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point: target_center,
        });
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Local,
            point: target_center,
        });

        assert_eq!(
            current_view(&host.engine).window_chain().window_ids(),
            chain_before,
            "occluder {occluder:?} must prevent a Slot swap"
        );
        assert_eq!(world.borrow().interactive_writes, writes_before);
        assert!(!last_backdrop_has_drag_state(&world));
    }
}

#[test]
fn clicking_a_stand_in_focuses_and_activates_the_real_window() {
    let standins = TestStandIns {
        stand_in: Some((WindowId(1), Rect::new(0.0, 25.0, 500.0, 750.0))),
    };
    let (mut host, world, _) = host_with_state_and_stand_ins(Box::new(standins));
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1))
            .focused_on_window(WindowId(2)),
    );
    world.borrow_mut().activated.clear();
    let _ = host.scheduler.take_for_tick();

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().hit_test_order.clear();
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: pointer,
    });

    assert_eq!(host.focused_window_id(), Some(WindowId(1)));
    assert_eq!(world.borrow().activated, vec![WindowId(1)]);

    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: pointer,
    });
}

/// A host whose only stand-in covers `rect`, with the two-window drag tree
/// imported and the frame-zero activation log cleared. `displays_override` is
/// installed before the host starts, so the startup reconcile sees the same
/// inventory a test will click in; `None` keeps the single default display.
fn host_with_stand_in_click_target(
    rect: Rect,
    displays_override: Option<Vec<DisplayInfo>>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
) {
    let (host, world, _) = host_with_stand_in_click_target_and_diagnostics(rect, displays_override);
    (host, world)
}

/// Same host as [`host_with_stand_in_click_target`], keeping the engine
/// diagnostic sink so a test can pin the refusal's level and aggregation.
fn host_with_stand_in_click_target_and_diagnostics(
    rect: Rect,
    displays_override: Option<Vec<DisplayInfo>>,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let standins = TestStandIns {
        stand_in: Some((WindowId(1), rect)),
    };
    let (mut host, world, diagnostics) = host_with_state_and_stand_ins(Box::new(standins));
    if let Some(displays) = displays_override {
        world.borrow_mut().displays = displays;
    }
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1))
            .focused_on_window(WindowId(2)),
    );
    {
        let mut world = world.borrow_mut();
        world.activated.clear();
        world.raised.clear();
        world.backdrop.clear();
    }
    let _ = host.scheduler.take_for_tick();
    (host, world, diagnostics)
}

fn click_pointer_at(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
    point: Point,
) {
    world.borrow_mut().pointer = point;
    world.borrow_mut().hit_test_order.clear();
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point,
    });
}

/// A refused click is not a Spool interaction at all: no Window Activation, no
/// Focus Backdrop, no focus move, and no drag of either kind.
fn assert_click_was_not_a_spool_interaction(
    host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
) {
    assert!(
        world.borrow().activated.is_empty(),
        "a refused click must not activate"
    );
    assert!(world.borrow().backdrop.is_empty());
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert!(
        host.slot_drag.is_none(),
        "a refused click must not drag a slot"
    );
    assert!(
        !host.split_handle_drag.is_active(),
        "a refused click must not drag a Split Handle"
    );
}

#[test]
fn clicking_a_stand_in_outside_the_visible_space_does_not_activate() {
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(0.0, 25.0, 500.0, 750.0), None);
    // The engine still believes the stand-in's window is here; only the live
    // Space membership says it belongs elsewhere. A stale engine must not be
    // what keeps an activation on the pointer path safe.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_spool_interaction(&host, &world);
}

#[test]
fn clicking_a_stand_in_in_the_visible_space_activates_it_once() {
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(0.0, 25.0, 500.0, 750.0), None);

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
    assert_eq!(host.focused_window_id(), Some(WindowId(1)));
}

#[test]
fn clicking_a_stand_in_with_unreadable_space_membership_does_not_activate() {
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(0.0, 25.0, 500.0, 750.0), None);
    world.borrow_mut().fail_spaces_for = Some(WindowId(1));

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_spool_interaction(&host, &world);
}

#[test]
fn clicking_a_stand_in_while_no_space_is_readable_does_not_activate() {
    let display = DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: None,
        current_space: None,
        name: "Main".into(),
        is_active: true,
    };
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(0.0, 25.0, 500.0, 750.0), Some(vec![display]));
    world.borrow_mut().fail_active_space = true;

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_spool_interaction(&host, &world);
}

#[test]
fn clicking_a_stand_in_on_another_display_does_not_activate() {
    let (mut host, world) = host_with_stand_in_click_target(
        Rect::new(1000.0, 25.0, 500.0, 750.0),
        Some(side_by_side_displays(SpaceId(7), SpaceId(8))),
    );
    // Window 1 belongs to the left display's Space; the click is on the right
    // display, where another Space is visible.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(7)]);

    click_pointer_at(&mut host, &world, Point::new(1400.0, 400.0));

    assert_click_was_not_a_spool_interaction(&host, &world);
}

#[test]
fn clicking_a_stand_in_in_the_pointer_display_space_activates_it() {
    let (mut host, world) = host_with_stand_in_click_target(
        Rect::new(1000.0, 25.0, 500.0, 750.0),
        Some(side_by_side_displays(SpaceId(7), SpaceId(8))),
    );
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);

    click_pointer_at(&mut host, &world, Point::new(1400.0, 400.0));

    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
}

#[test]
fn clicking_a_stand_in_off_every_display_falls_back_to_the_active_space() {
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(2000.0, 25.0, 500.0, 750.0), None);

    click_pointer_at(&mut host, &world, Point::new(2200.0, 400.0));

    assert_eq!(
        world.borrow().activated,
        vec![WindowId(1)],
        "with no display under the pointer the active Space decides"
    );
}

#[test]
fn clicking_a_stand_in_on_a_display_without_a_current_space_uses_the_active_space() {
    let display = DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: None,
        name: "Main".into(),
        is_active: true,
    };
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(0.0, 25.0, 500.0, 750.0), Some(vec![display]));

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_eq!(
        world.borrow().activated,
        vec![WindowId(1)],
        "a display without a current Space falls back to the active Space"
    );
}

/// Repeated clicks the Space guard refuses because the hit stand-in belongs to
/// another Space are ordinary use, not failures. One pointer-Space episode
/// produces one aggregated `Notice` carrying the count; the episode ends when
/// the pointer's Space changes, so a new Space entry starts a new line.
#[test]
fn repeated_pointer_space_refusals_collapse_into_one_notice_per_space_entry() {
    let (mut host, world, diagnostics) =
        host_with_stand_in_click_target_and_diagnostics(Rect::new(0.0, 25.0, 500.0, 750.0), None);
    // The visible Space (#7) is not where the stand-in's window lives.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    let baseline = diagnostics.0.borrow().len();

    for _ in 0..3 {
        click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));
    }
    assert_eq!(
        diagnostics.0.borrow().len(),
        baseline,
        "three refusals in one Space entry must not write three lines: {:?}",
        &diagnostics.0.borrow()[baseline..]
    );

    // Leaving the pointer's Space ends the episode.
    world.borrow_mut().space = SpaceId(0);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let events = diagnostics.0.borrow()[baseline..].to_vec();
    let refusals = events
        .iter()
        .filter(|event| event.message == "pointer click refused across a Space boundary")
        .collect::<Vec<_>>();
    assert_eq!(refusals.len(), 1, "{events:?}");
    assert_eq!(refusals[0].level, spool_domain::DiagnosticLevel::Notice);
    assert_eq!(
        refusals[0].fields.get("window").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        refusals[0].fields.get("pointerSpace").map(String::as_str),
        Some("7"),
        "the line names the Space the click happened in"
    );
    assert_eq!(
        refusals[0].fields.get("count").map(String::as_str),
        Some("3"),
        "the single line carries how many refusals it absorbed"
    );
    assert!(
        !events
            .iter()
            .any(|event| event.level == spool_domain::DiagnosticLevel::Error
                && event.message.contains("Space boundary")),
        "an expected cross-Space click is never an Error: {events:?}"
    );

    // A new Space entry starts a new episode rather than reviving the old one.
    let baseline = diagnostics.0.borrow().len();
    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let refusals = diagnostics.0.borrow()[baseline..]
        .iter()
        .filter(|event| event.message == "pointer click refused across a Space boundary")
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert_eq!(
        refusals[0].fields.get("pointerSpace").map(String::as_str),
        Some("0")
    );
    assert_eq!(
        refusals[0].fields.get("count").map(String::as_str),
        Some("1")
    );
}

/// A guard that cannot read the Space cannot decide the click is expected, so
/// that case stays an `Error`: it is the anomaly the aggregation must not hide.
#[test]
fn an_unreadable_pointer_space_guard_still_reports_an_error() {
    let (mut host, world, diagnostics) =
        host_with_stand_in_click_target_and_diagnostics(Rect::new(0.0, 25.0, 500.0, 750.0), None);
    world.borrow_mut().fail_spaces_for = Some(WindowId(1));

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_spool_interaction(&host, &world);
    let events = diagnostics.0.borrow().clone();
    let refusals = events
        .iter()
        .filter(|event| event.message == "activation refused across a Space boundary")
        .collect::<Vec<_>>();
    assert_eq!(refusals.len(), 1, "{events:?}");
    assert_eq!(refusals[0].level, spool_domain::DiagnosticLevel::Error);
    assert!(
        !events
            .iter()
            .any(|event| event.message == "pointer click refused across a Space boundary"),
        "an unreadable membership is not the expected cross-Space click: {events:?}"
    );
}

/// The same rule when no Space is readable at all: still unreadable, still an
/// `Error`.
#[test]
fn an_unreadable_pointer_space_still_reports_an_error() {
    let display = DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: None,
        current_space: None,
        name: "Main".into(),
        is_active: true,
    };
    let (mut host, world, diagnostics) = host_with_stand_in_click_target_and_diagnostics(
        Rect::new(0.0, 25.0, 500.0, 750.0),
        Some(vec![display]),
    );
    world.borrow_mut().fail_active_space = true;

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_spool_interaction(&host, &world);
    let events = diagnostics.0.borrow().clone();
    let refusals = events
        .iter()
        .filter(|event| event.message == "activation refused across a Space boundary")
        .collect::<Vec<_>>();
    assert_eq!(refusals.len(), 1, "{events:?}");
    assert_eq!(refusals[0].level, spool_domain::DiagnosticLevel::Error);
}

#[test]
fn moving_a_window_to_a_hidden_space_keeps_focus_on_the_source_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(2)]
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(1)]
    );
    assert_eq!(host.engine.focus_owner(), FocusOwner::Tiling(WindowId(2)));
    assert_eq!(world.borrow().spaces[&WindowId(1)], vec![SpaceId(8)]);
    assert_eq!(world.borrow().spaces[&WindowId(2)], vec![SpaceId(7)]);
}

#[test]
fn a_cross_space_move_keeps_membership_and_layout_facts_straight_on_both_sides() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    let moved = WindowId(1);

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(7)),
        vec![WindowId(2)]
    );
    assert_eq!(host.engine.window_ids_for_space(SpaceId(8)), vec![moved]);
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(moved)
            .is_none(),
        "a window that left a Known Space keeps no layout fact there"
    );
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(8))
            .unwrap()
            .interaction_rect(moved)
            .is_none(),
        "the target forgets the rect the window had before it arrived"
    );

    world.borrow_mut().space = SpaceId(8);
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(8)),
        vec![moved],
        "the target's membership survives its first layout pass"
    );
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(8))
            .unwrap()
            .interaction_rect(moved)
            .is_some(),
        "the target's layout pass records the moved window"
    );
    assert!(
        host.engine
            .layout_memory_for_space(SpaceId(7))
            .unwrap()
            .interaction_rect(moved)
            .is_none(),
        "the source stays clean after the target lays the window out"
    );
}

/// RM-SPACE-002: a move to a *lower* numbered Space must read its source from
/// the moving window, not from the container id.
///
/// Tiling ContainerIDs are Spine leaf ids keyed by slot (`t:1` is slot 0), so
/// the same id exists in every Space with a window in that slot. Resolving the
/// source Space by scanning known Spaces in id order answers the lowest Space,
/// which for a high-to-low move is the target itself and reads as `Noop`.
#[test]
fn moving_a_container_to_a_lower_numbered_space_moves_instead_of_noop() {
    let (mut host, world, _) = host_with_state();
    let source_space = SpaceId(3987);
    let target_space = SpaceId(1);
    {
        let mut world = world.borrow_mut();
        world.space = target_space;
        world.spaces.insert(WindowId(1), vec![target_space]);
        world.spaces.insert(WindowId(2), vec![target_space]);
        world.displays = vec![single_display_with_spaces(target_space.0, source_space.0)];
    }
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));

    // Ascending move: Space 1 -> Space 3987 leaves one chain member in each
    // Space, so both now expose the slot-0 Spine leaf id `t:1`.
    assert_eq!(
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(source_space), false),
        spool_domain::ContainerMoveOutcome::Moved
    );

    world.borrow_mut().space = source_space;
    world.borrow_mut().displays[0].current_space = Some(source_space);
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    host.engine.set_focused_window(Some(WindowId(1)));
    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(target_space), false);

    assert_eq!(
        outcome,
        spool_domain::ContainerMoveOutcome::Moved,
        "moving from Space 3987 back to Space 1 must not read as already-in-target"
    );
    let mut target_windows = host.engine.window_ids_for_space(target_space);
    target_windows.sort_unstable();
    assert_eq!(target_windows, vec![WindowId(1), WindowId(2)]);
    assert!(
        host.engine
            .window_ids_for_space(source_space)
            .iter()
            .all(|window_id| *window_id != WindowId(1)),
        "the moved window left Space 3987"
    );
}

#[test]
fn moving_a_window_submits_exactly_that_window_once() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(
        world.borrow().window_move_requests,
        vec![(vec![WindowId(1)], SpaceId(8))]
    );
}

#[test]
fn moving_a_window_into_a_nonempty_target_chain_appends_after_its_focus_without_retiling() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(8)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    assert!(host.engine.insert_into_initialized_space(
        SpaceId(8),
        WindowId(3),
        Rect::new(0.0, 25.0, 1000.0, 750.0),
    ));
    host.engine.set_focused_window(Some(WindowId(1)));

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(2)]
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(3), WindowId(1)]
    );
}

#[test]
fn moving_a_window_with_desktop_io_disabled_does_not_adopt_unrelated_windows() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    host.disable_desktop_io_for_e2e();
    world.borrow_mut().windows.push(live_window(WindowId(3)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        vec![WindowId(2)]
    );
    assert!(
        !host
            .engine
            .window_ids_for_space(SpaceId(8))
            .contains(&WindowId(3))
    );
}

#[test]
fn moving_with_follow_switches_to_the_target_space_and_focuses_the_container() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    let focused = host.focused_window_id().unwrap();

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), true);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(host.focused_window_id(), Some(focused));
    assert!(
        current_view(&host.engine)
            .spine_tree()
            .all_window_ids()
            .contains(&focused)
    );
    assert_eq!(world.borrow().space, SpaceId(8));
}

#[test]
fn switch_space_platform_failures_do_not_mutate_engine_layout_or_focus() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();

    for outcome in [SpaceSwitchOutcome::Failed, SpaceSwitchOutcome::Unsupported] {
        let current_space = host.engine.current_space();
        let tree = current_view(&host.engine).spine_tree().clone();
        let activated = world.borrow().activated.clone();
        let writes = world.borrow().writes;
        let reported = diagnostics.0.borrow().len();
        world.borrow_mut().switch_space_outcome = outcome;

        assert_eq!(
            host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
            SpaceSwitchCommandOutcome::from(outcome)
        );
        assert_eq!(host.engine.current_space(), current_space);
        assert_eq!(current_view(&host.engine).spine_tree(), tree.clone());
        assert_eq!(world.borrow().activated, activated);
        assert_eq!(world.borrow().writes, writes);
        assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(7)));
        let events = diagnostics.0.borrow();
        let failure = events
            .iter()
            .skip(reported)
            .find(|event| event.message == "Space switch failed")
            .expect("a failed Space switch leaves a diagnostic");
        assert_eq!(failure.level, spool_domain::DiagnosticLevel::Error);
        assert_eq!(
            failure.fields.get("outcome"),
            Some(&outcome.as_str().to_string())
        );
        assert_eq!(failure.fields.get("space"), Some(&"8".to_string()));
        assert_eq!(failure.fields.get("display"), Some(&"main".to_string()));
    }
}

#[test]
fn unsupported_window_space_bridge_does_not_mutate_the_container_tree() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    let before = current_view(&host.engine).spine_tree().all_window_ids();
    world.borrow_mut().window_move_outcome = WindowSpaceMoveOutcome::Unsupported;

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Unsupported);
    assert_eq!(
        current_view(&host.engine).spine_tree().all_window_ids(),
        before
    );
}

#[test]
fn switch_space_target_updates_the_focus_display_space_and_can_be_a_noop() {
    let (mut host, world, _) = host_with_state();
    let display = DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            },
        ]),
        current_space: Some(SpaceId(7)),
        name: "Main".into(),
        is_active: true,
    };
    world.borrow_mut().displays = vec![display];
    host.start();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(8)));
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Noop
    );
}

/// A binding for the override slot, standing in for a tap callback press.
fn switch_binding(target: spool_domain::SpaceTarget) -> spool_domain::KeyBinding {
    spool_domain::KeyBinding {
        chord: spool_domain::KeyChord::parse("alt+2").unwrap(),
        command: spool_domain::HotkeyCommand::SwitchSpace(target),
    }
}

/// Latest target wins, revised (ADR-0039): the gesture transport is
/// step-relative, so a switch dispatched while another transition is still in
/// flight must not post a gesture of its own. The deterministic stand-in for
/// "the same binding pressed twice, the second press landing mid-readback":
/// the first switch completes and is confirmed, the second press waits in the
/// override slot, and the follow-up dispatch finds the display already at the
/// target — Noop, with no second gesture posted. Stacking two gestures here is
/// what landed one Space past the target on the real machine.
#[test]
fn same_binding_pressed_twice_posts_no_second_gesture() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    // The second press arrives while the first is still in flight and parks
    // in the slot; the first switch then completes with its readback confirmed.
    host.set_pending_switch_slot(std::rc::Rc::new(std::cell::RefCell::new(Some(
        switch_binding(spool_domain::SpaceTarget::Id(SpaceId(8))),
    ))));

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Noop,
        "the repeat press must find the display already at the target"
    );
    assert_eq!(
        world.borrow().space_switch_requests.len(),
        1,
        "the repeat press must not post a second gesture"
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
}

/// The tail skip is keyed on the pending request resolving to a *different*
/// Space: with a newer target waiting, the completed switch must not lay out
/// or activate a Space the user is already leaving.
#[test]
fn a_pending_different_target_skips_the_switch_tail() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(1)),
        live_window(WindowId(2)),
        live_window(WindowId(3)),
        live_window(WindowId(4)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(7)]),
        (WindowId(3), vec![SpaceId(8)]),
        (WindowId(4), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(9),
                kind: SpaceType::UserDesktop,
            },
        ]),
        current_space: Some(SpaceId(7)),
        name: "Main".into(),
        is_active: true,
    }];
    host.start();

    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    host.engine.retile(
        &[WindowId(3), WindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.engine.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    host.set_pending_switch_slot(std::rc::Rc::new(std::cell::RefCell::new(Some(
        switch_binding(spool_domain::SpaceTarget::Id(SpaceId(9))),
    ))));
    let activated_before_switch = world.borrow().activated.len();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        world.borrow().activated.len(),
        activated_before_switch,
        "a newer, different target must skip the activation tail of the Space it replaces"
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
}

/// A pending request for the *same* Space the switch just confirmed is a
/// repeat press of the same binding: the user is staying, so the tail (layout,
/// activation) must still run and the follow-up dispatch is a Noop.
#[test]
fn a_pending_same_target_keeps_the_switch_tail() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(1)),
        live_window(WindowId(2)),
        live_window(WindowId(3)),
        live_window(WindowId(4)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(7)]),
        (WindowId(3), vec![SpaceId(8)]),
        (WindowId(4), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();

    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    host.engine.retile(
        &[WindowId(3), WindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.engine.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    host.set_pending_switch_slot(std::rc::Rc::new(std::cell::RefCell::new(Some(
        switch_binding(spool_domain::SpaceTarget::Id(SpaceId(8))),
    ))));
    let activated_before_switch = world.borrow().activated.len();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        &world.borrow().activated[activated_before_switch..],
        &[WindowId(4)],
        "a repeat press of the same binding must keep the tail: the user stays here"
    );
}

/// Immediate redirection (ADR-0039 third revision): a switch whose readback
/// was cut short by a newer request hands its target to the next dispatch as
/// the gesture origin — the superseding gesture chains its steps from the
/// in-flight transition's target instead of the stale live current. Once a
/// switch confirms, the origin is cleared so nothing chains from it again.
#[test]
fn a_superseded_switch_hands_its_target_to_the_next_dispatch() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    // A display whose order contains 7, 8 and 9 for the redirect target.
    world.borrow_mut().displays = vec![DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(9),
                kind: SpaceType::UserDesktop,
            },
        ]),
        current_space: Some(SpaceId(7)),
        name: "Main".into(),
        is_active: true,
    }];
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Superseded;
    host.start();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Superseded,
        "the interrupted switch reports superseded, not a failure"
    );
    assert_eq!(world.borrow().space_switch_origins, vec![None]);
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Switched;

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(9))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        world.borrow().space_switch_origins[1],
        Some(SpaceId(8)),
        "the redirect must chain its steps from the in-flight target, \
         not the pre-transition Space"
    );

    // The redirect confirmed: nothing is in flight any more.
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        world.borrow().space_switch_origins[2],
        None,
        "a confirmed switch must clear the in-flight origin"
    );
}

/// Same hotkey pressed while its own switch is still in flight: the follow-up
/// dispatch chains with zero steps from the in-flight target — the gesture
/// already heads at the destination, so nothing new is posted and the landing
/// stays exact (the v1 drift cannot recur).
#[test]
fn same_key_mid_flight_chains_zero_steps_from_the_in_flight_target() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Superseded;
    host.start();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Superseded
    );
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Switched;

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched,
        "the follow-up dispatch confirms the in-flight landing"
    );
    assert_eq!(
        world.borrow().space_switch_origins[1],
        Some(SpaceId(8)),
        "the repeat dispatch must chain from the in-flight target"
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
}

#[test]
fn space_switch_passes_the_configured_mode_to_the_platform_and_updates_engine_state() {
    for (config, expected_mode) in [
        (
            LayoutConfig::default(),
            spool_domain::SpaceSwitchAnimation::System,
        ),
        (
            LayoutConfig {
                space_switch_animation: spool_domain::SpaceSwitchAnimation::Instant,
                ..LayoutConfig::default()
            },
            spool_domain::SpaceSwitchAnimation::Instant,
        ),
        (
            LayoutConfig {
                space_switch_animation: spool_domain::SpaceSwitchAnimation::Stretch,
                space_stretch_duration_ms: 120,
                ..LayoutConfig::default()
            },
            spool_domain::SpaceSwitchAnimation::Stretch,
        ),
    ] {
        let expected_duration_ms = config.space_stretch_duration_ms;
        let (mut host, world, _) = host_with_state_and_config(
            config,
            Box::new(TestStandIns::default()),
            Box::new(TestInteraction),
            Box::new(FakeStageManager::default()),
        );
        world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
        host.start();

        assert_eq!(
            host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
            SpaceSwitchCommandOutcome::Switched
        );
        assert_eq!(world.borrow().space_switch_requests.len(), 1);
        assert_eq!(world.borrow().space_switch_modes, vec![expected_mode]);
        assert_eq!(
            world.borrow().space_switch_durations_ms,
            vec![expected_duration_ms]
        );
        assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
        assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(8)));
        assert_eq!(
            host.focus_display_id,
            Some(world.borrow().displays[0].id.clone())
        );
    }
}

/// The mode is a user-visible choice made in config and carried through the
/// daemon's only platform seam. The fake records the exact mode/duration pair,
/// so a regression that re-routes a mode to another transport is caught here
/// without touching the WindowServer (the real transports are ticket 04).
#[test]
fn every_space_switch_mode_reaches_the_platform_with_its_configured_duration() {
    for (configured, mode, duration) in [
        // No new config keys: the default is the system transition.
        (None, spool_domain::SpaceSwitchAnimation::System, 250),
        (
            Some(spool_domain::SpaceSwitchAnimation::System),
            spool_domain::SpaceSwitchAnimation::System,
            400,
        ),
        (
            Some(spool_domain::SpaceSwitchAnimation::Stretch),
            spool_domain::SpaceSwitchAnimation::Stretch,
            120,
        ),
        (
            Some(spool_domain::SpaceSwitchAnimation::Instant),
            spool_domain::SpaceSwitchAnimation::Instant,
            250,
        ),
    ] {
        let config = match configured {
            Some(animation) => LayoutConfig {
                space_switch_animation: animation,
                space_stretch_duration_ms: duration,
                ..LayoutConfig::default()
            },
            None => LayoutConfig::default(),
        };
        let (mut host, world, _) = host_with_state_and_config(
            config,
            Box::new(TestStandIns::default()),
            Box::new(TestInteraction),
            Box::new(FakeStageManager::default()),
        );
        world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
        host.start();

        assert_eq!(
            host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
            SpaceSwitchCommandOutcome::Switched,
            "mode {mode:?}"
        );
        assert_eq!(
            world.borrow().space_switch_requests,
            vec![(SpaceId(8), DisplayId("main".into()))],
            "mode {mode:?}"
        );
        assert_eq!(
            world.borrow().space_switch_modes,
            vec![mode],
            "mode {mode:?}"
        );
        assert_eq!(
            world.borrow().space_switch_durations_ms,
            vec![duration],
            "mode {mode:?}"
        );
        assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
        assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(8)));
    }
}

/// `Unsupported` (no Accessibility / failed event construction) and `Failed`
/// (readback timeout) are terminal outcomes for every mode. The engine must
/// keep its own Space/Focus/layout untouched; only the diagnostic is emitted.
#[test]
fn failed_switches_do_not_mutate_engine_state_in_any_mode() {
    for mode in [
        spool_domain::SpaceSwitchAnimation::System,
        spool_domain::SpaceSwitchAnimation::Stretch,
        spool_domain::SpaceSwitchAnimation::Instant,
    ] {
        for outcome in [SpaceSwitchOutcome::Failed, SpaceSwitchOutcome::Unsupported] {
            let (mut host, world, diagnostics) = host_with_state_and_config(
                LayoutConfig {
                    space_switch_animation: mode,
                    space_stretch_duration_ms: 120,
                    ..LayoutConfig::default()
                },
                Box::new(TestStandIns::default()),
                Box::new(TestInteraction),
                Box::new(FakeStageManager::default()),
            );
            world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
            host.start();

            let current_space = host.engine.current_space();
            let tree = current_view(&host.engine).spine_tree().clone();
            let activated = world.borrow().activated.clone();
            let writes = world.borrow().writes;
            let reported = diagnostics.0.borrow().len();
            world.borrow_mut().switch_space_outcome = outcome;

            assert_eq!(
                host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
                SpaceSwitchCommandOutcome::from(outcome),
                "mode {mode:?}, outcome {outcome:?}"
            );
            assert_eq!(
                world.borrow().space_switch_modes,
                vec![mode],
                "the mode still reached the platform"
            );
            assert_eq!(host.engine.current_space(), current_space);
            assert_eq!(current_view(&host.engine).spine_tree(), tree);
            assert_eq!(world.borrow().activated, activated);
            assert_eq!(world.borrow().writes, writes);
            assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(7)));
            let events = diagnostics.0.borrow();
            let failure = events
                .iter()
                .skip(reported)
                .find(|event| event.message == "Space switch failed")
                .unwrap_or_else(|| panic!("mode {mode:?} outcome {outcome:?} has a diagnostic"));
            assert_eq!(failure.level, spool_domain::DiagnosticLevel::Error);
            assert_eq!(
                failure.fields.get("outcome"),
                Some(&outcome.as_str().to_string())
            );
        }
    }
}

#[test]
fn space_index_switches_to_the_nth_space_and_an_out_of_range_index_fails_loudly() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    let reported = diagnostics.0.borrow().len();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Index(2)),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(8)));

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Index(3)),
        SpaceSwitchCommandOutcome::Failed
    );
    assert_eq!(
        host.engine.current_space(),
        Some(SpaceId(8)),
        "an out-of-range index must not switch anywhere"
    );
    let events = diagnostics.0.borrow();
    let failure = events
        .iter()
        .skip(reported)
        .find(|event| event.message == "Space index out of range")
        .expect("an out-of-range Space index leaves a diagnostic");
    assert_eq!(failure.level, spool_domain::DiagnosticLevel::Error);
    assert_eq!(failure.fields.get("display"), Some(&"main".to_string()));
    assert_eq!(failure.fields.get("requestedIndex"), Some(&"3".to_string()));
    assert_eq!(
        failure.fields.get("availableSpaces"),
        Some(&"2".to_string())
    );
    assert_eq!(
        failure.fields.get("reason"),
        Some(&"display has only 2 Spaces; requested index 3".to_string())
    );
}

#[test]
fn switch_space_to_empty_secondary_space_keeps_focus_display_for_relative_targets() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(1000.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![
                SpaceInfo {
                    id: SpaceId(8),
                    kind: SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(9),
                    kind: SpaceType::UserDesktop,
                },
            ]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(9))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Step(
            spool_domain::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(world.borrow().displays[1].current_space, Some(SpaceId(8)));
}

#[test]
fn switch_space_target_activates_the_active_leaf_of_remembered_split_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(1)),
        live_window(WindowId(2)),
        live_window(WindowId(3)),
        live_window(WindowId(4)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(7)]),
        (WindowId(3), vec![SpaceId(8)]),
        (WindowId(4), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();

    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    host.engine.retile(
        &[WindowId(3), WindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.engine.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    assert!(matches!(
        host.engine.focus_owner(),
        FocusOwner::Tiling(WindowId(4))
    ));
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    let activated_before_switch = world.borrow().activated.len();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(
        &world.borrow().activated[activated_before_switch..],
        &[WindowId(4)]
    );

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(7))),
        SpaceSwitchCommandOutcome::Switched
    );
    world.borrow_mut().reject_activation_for = Some(WindowId(4));
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::SwitchedFocusFailed
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(8)));
}

#[test]
fn switch_space_platform_noop_commits_local_state_and_reports_switched() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Noop;

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
}

#[test]
fn focus_display_missing_exact_id_fails_without_side_effects() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let current_space = host.engine.current_space();
    let activated = world.borrow().activated.clone();
    let pointer = world.borrow().pointer;
    let writes = world.borrow().writes;

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Id(DisplayId("missing".into()))),
        DisplayFocusOutcome::Failed
    );
    assert_eq!(host.engine.current_space(), current_space);
    assert_eq!(world.borrow().activated, activated);
    assert_eq!(world.borrow().pointer, pointer);
    assert_eq!(world.borrow().writes, writes);
}

#[test]
fn focus_display_activates_a_window_on_the_directional_neighbour() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(WindowId(1)), live_window(WindowId(2))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
    ]);
    let left_display = DisplayInfo {
        id: DisplayId("left".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(7)),
        name: "Left".into(),
        is_active: true,
    };
    let right_display = DisplayInfo {
        id: DisplayId("right".into()),
        frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
        visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(8),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(8)),
        name: "Right".into(),
        is_active: false,
    };
    world.borrow_mut().displays = vec![left_display.clone(), right_display.clone()];
    host.start();

    let outcome = host.focus_display_target(spool_domain::DisplayTarget::Direction(
        FocusDirection::Right,
    ));

    assert_eq!(outcome, spool_domain::DisplayFocusOutcome::Focused);
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated.last(), Some(&WindowId(2)));

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Id(DisplayId("left".into()))),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Id(DisplayId("right".into()))),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
}

/// `focusDisplay` resolves relative directions from the focus display, and the
/// focus display takes its answer from the ownership rule (ADR-0035). Both
/// displays show the focused window's Space, so the active one owns it; the
/// deleted rule picked the first display in inventory order.
#[test]
fn focus_display_uses_the_owner_rule_when_two_displays_show_the_same_space() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(7));
    displays[0].is_active = false;
    displays[1].is_active = true;
    world.borrow_mut().displays = displays.clone();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));

    assert_eq!(
        host.focus_display(&displays).map(|display| display.id),
        Some(DisplayId("right".into())),
        "the active display showing the focused window's Space is the focus display"
    );
}

#[test]
fn focus_display_skips_wrong_space_and_unreadable_membership_candidates() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(9)),
        live_window(WindowId(8)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(8), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(10)]),
    ]);
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![
                SpaceInfo {
                    id: SpaceId(8),
                    kind: SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(10),
                    kind: SpaceType::UserDesktop,
                },
            ]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;
    world.borrow_mut().fail_spaces_for = Some(WindowId(8));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

#[test]
fn focus_display_skips_a_candidate_that_vanishes_before_activation() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(9)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().vanish_activation_for = Some(WindowId(9));
    let left_display = DisplayInfo {
        id: DisplayId("left".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(7)),
        name: "Left".into(),
        is_active: true,
    };
    let right_display = DisplayInfo {
        id: DisplayId("right".into()),
        frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
        visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(8),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(8)),
        name: "Right".into(),
        is_active: false,
    };
    world.borrow_mut().displays = vec![left_display.clone(), right_display.clone()];
    host.start();
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

#[test]
fn focus_display_skips_unreadable_windows_before_the_frontmost_managed_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(9)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().fail_live_window_for = Some(WindowId(9));
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

#[test]
fn focus_display_ignores_non_normal_layer_windows_in_front() {
    let (mut host, world, _) = host_with_state();
    let mut dock = live_window(WindowId(9));
    dock.window.layer = WindowLayer::Dock;
    world.borrow_mut().windows = vec![dock, live_window(WindowId(2)), live_window(WindowId(1))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

#[test]
fn focus_display_all_vanished_candidates_fall_back_to_pointer_only() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(9)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(9), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    world.borrow_mut().vanish_all_activations = true;
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(world.borrow().pointer, Point::new(1600.0, 450.0));
    assert!(world.borrow().activated.is_empty());
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(host.engine.focus_owner(), FocusOwner::None);
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .is_empty()
    );
    assert_eq!(world.borrow().focused_window, Some(WindowId(1)));
}

#[test]
fn focus_display_upserts_a_new_frontmost_window_into_an_existing_target_tree() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![
        live_window(WindowId(1)),
        live_window(WindowId(4)),
        live_window(WindowId(3)),
        live_window(WindowId(2)),
    ];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(3), vec![SpaceId(8)]),
        (WindowId(4), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    host.engine.retile(
        &[WindowId(2), WindowId(3)],
        Rect::new(1000.0, 25.0, 1200.0, 850.0),
    );
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(4)));
    assert_eq!(world.borrow().activated, vec![WindowId(4)]);
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .find_leaf(WindowId(4))
            .is_some()
    );
}

#[test]
fn focus_display_activates_the_frontmost_managed_window_in_the_target_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
        (WindowId(3), vec![SpaceId(8)]),
    ]);
    // CG window order is front-to-back; the first target-space window is latest.
    world.borrow_mut().windows = vec![
        live_window(WindowId(3)),
        live_window(WindowId(2)),
        live_window(WindowId(1)),
    ];
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    host.engine.retile(
        &[WindowId(2), WindowId(3)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        spool_domain::DisplayFocusOutcome::Focused
    );
    assert_eq!(host.focused_window_id(), Some(WindowId(3)));
    assert_eq!(world.borrow().activated, vec![WindowId(3)]);
}

#[test]
fn tree_payload_reports_remembered_focus_for_each_initialized_space() {
    fn focused_window(node: &serde_json::Value) -> Option<&str> {
        if node["focused"].as_bool() == Some(true) {
            return node["windowId"].as_str();
        }
        node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(focused_window)
    }

    let (mut host, _, _) = host_with_state();
    host.start();
    let _ = host.engine.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    host.engine.retile(
        &[WindowId(3), WindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.engine.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));

    let payload = host.tree_payload();
    let spaces = payload["spaces"].as_array().unwrap();
    let focused_in = |space_id: &str| {
        spaces
            .iter()
            .find(|space| space["spaceId"] == space_id)
            .and_then(|space| focused_window(&space["tree"]))
    };

    assert_eq!(focused_in("7"), Some("2"), "{payload}");
    assert_eq!(focused_in("8"), Some("4"), "{payload}");
}

#[test]
fn tree_payload_falls_back_when_hidden_space_focused_container_is_removed() {
    fn focused_window(node: &serde_json::Value) -> Option<&str> {
        if node["focused"].as_bool() == Some(true) {
            return node["windowId"].as_str();
        }
        node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(focused_window)
    }

    let (mut host, _, _) = host_with_state();
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    host.engine.retile(
        &[WindowId(3), WindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.engine.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    host.engine.remove_from_space(SpaceId(8), WindowId(4));

    let payload = host.tree_payload();
    let hidden_space = payload["spaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|space| space["spaceId"] == "8")
        .unwrap();

    assert_eq!(focused_window(&hidden_space["tree"]), Some("3"));
}

#[test]
fn tree_payload_exposes_namespaced_container_ids_and_structure() {
    let (mut host, _, _) = host_with_state();
    host.start();
    let payload = host.tree_payload();
    let space = &payload["spaces"][0];
    assert_eq!(space["spaceId"], "7");
    let root = &space["tree"];
    assert!(
        root["containerId"]
            .as_str()
            .is_some_and(|id| id.starts_with("t:"))
    );
    assert!(root.get("children").is_some());
}

fn single_display_with_spaces(current: u64, other: u64) -> DisplayInfo {
    DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(current),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(other),
                kind: SpaceType::UserDesktop,
            },
        ]),
        current_space: Some(SpaceId(current)),
        name: "Main".into(),
        is_active: true,
    }
}

fn side_by_side_displays(source_space: SpaceId, target_space: SpaceId) -> Vec<DisplayInfo> {
    vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: source_space,
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(source_space),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: target_space,
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(target_space),
            name: "Right".into(),
            is_active: false,
        },
    ]
}

/// Two displays show a Space each while a third, active display reports no
/// current Space. That is the half-read SkyLight case: the pass can still
/// traverse both Visible Spaces, but the active display cannot name the Space
/// to restore afterwards.
fn displays_with_an_active_display_reporting_no_current_space(
    left: SpaceId,
    right: SpaceId,
) -> Vec<DisplayInfo> {
    let mut displays = side_by_side_displays(left, right);
    displays[0].is_active = false;
    displays.push(DisplayInfo {
        id: DisplayId("active".into()),
        frame: Rect::new(2200.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(2200.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: None,
        current_space: None,
        name: "Active".into(),
        is_active: true,
    });
    displays
}

/// The active display reports no current Space and only `visible` is shown, so
/// the current Space from before the traversal is no longer Visible.
fn displays_where_only_one_space_is_visible_and_the_active_display_reports_none(
    visible: SpaceId,
) -> Vec<DisplayInfo> {
    let mut displays = side_by_side_displays(visible, visible);
    // The left display becomes the active one without a readable current
    // Space; the right display keeps showing `visible`.
    displays[0].current_space = None;
    displays[0].spaces = None;
    displays
}

fn assert_tiled_window_on_display(
    host: &EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
    window_id: WindowId,
    expected_space: SpaceId,
    expected_display: &DisplayId,
) {
    assert_eq!(host.engine.current_space(), Some(expected_space));
    assert_eq!(host.focus_display_id.as_ref(), Some(expected_display));
    assert_eq!(host.engine.focus_owner(), FocusOwner::Tiling(window_id));
    assert_eq!(world.borrow().spaces[&window_id], vec![expected_space]);
    assert!(
        host.engine
            .tree_for_space(expected_space)
            .unwrap()
            .all_window_ids()
            .contains(&window_id)
    );
}

#[test]
fn moving_a_floating_container_to_another_space_keeps_it_floating() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "Dialog"].concat());
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    host.start();
    host.engine.add_floating_window(WindowId(9));
    host.engine.focus_floating_window(WindowId(9));
    host.engine.focus_floating_window(WindowId(9));

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert!(
        !current_view(&host.engine)
            .floating_layer()
            .contains(WindowId(9))
    );
    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .is_none_or(|tree| !tree.all_window_ids().contains(&WindowId(9)))
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
}

#[test]
fn follow_failure_after_full_move_keeps_engine_on_source_and_reports_moved_follow_failed() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().switch_space_outcome = SpaceSwitchOutcome::Failed;
    host.start();

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), true);

    assert_eq!(
        outcome,
        spool_domain::ContainerMoveOutcome::MovedFollowFailed
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .len(),
        1
    );
    assert_eq!(
        current_view(&host.engine)
            .spine_tree()
            .all_window_ids()
            .len(),
        1,
        "source must retain only the windows that were not moved"
    );
}

#[test]
fn following_a_moved_split_container_activates_a_descendant_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::current().focused_on_root(),
    );
    world.borrow_mut().activated.clear();

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), true);

    assert_eq!(outcome, spool_domain::ContainerMoveOutcome::Moved);
    assert!(
        world
            .borrow()
            .activated
            .iter()
            .any(|window_id| [WindowId(1), WindowId(2)].contains(window_id)),
        "a split root must activate one of its descendant windows"
    );
}

#[test]
fn hidden_space_floating_containers_stay_out_of_the_tiling_tree_during_reconcile() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(WindowId(9)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.add_floating_window(WindowId(9));
    assert_eq!(
        host.engine.move_container_to_space(
            SpaceId(7),
            SpaceId(8),
            spool_domain::ContainerId::floating(WindowId(9)),
            Rect::new(1000.0, 25.0, 1000.0, 800.0),
            false,
        ),
        spool_domain::ContainerSpaceMoveOutcome::Moved
    );

    let _ = host.request_reconcile();

    assert!(
        !host
            .engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .contains(&WindowId(9))
    );
    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
}

#[test]
fn hidden_space_floating_containers_are_removed_when_their_window_closes() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(WindowId(9)));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.add_floating_window(WindowId(9));
    assert_eq!(
        host.engine.move_container_to_space(
            SpaceId(7),
            SpaceId(8),
            spool_domain::ContainerId::floating(WindowId(9)),
            Rect::new(1000.0, 25.0, 1000.0, 800.0),
            false,
        ),
        spool_domain::ContainerSpaceMoveOutcome::Moved
    );
    world
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(9));

    let _ = host.request_reconcile();

    assert!(
        !host
            .engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
}

#[test]
fn tree_payload_marks_only_the_active_floating_container_when_focus_leaves_the_tree() {
    let (mut host, _, _) = host_with_state();
    host.start();
    host.engine.add_floating_window(WindowId(77));
    host.engine.focus_floating_window(WindowId(77));

    let payload = host.tree_payload();
    let mut focused_tree_containers = Vec::new();
    fn collect_focused(node: &serde_json::Value, found: &mut Vec<String>) {
        if node["focused"].as_bool() == Some(true) {
            found.push(node["containerId"].as_str().unwrap_or("?").into());
        }
        for child in node["children"].as_array().into_iter().flatten() {
            collect_focused(child, found);
        }
    }
    collect_focused(&payload["spaces"][0]["tree"], &mut focused_tree_containers);

    assert!(focused_tree_containers.is_empty());
    assert_eq!(
        payload["spaces"][0]["floating"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|container| container["focused"] == true)
            .count(),
        1
    );
}

#[test]
fn relative_space_switch_steps_onto_a_fullscreen_neighbour() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(456),
                kind: SpaceType::FullscreenApp,
            },
        ]),
        current_space: Some(SpaceId(7)),
        name: "Main".into(),
        is_active: true,
    }];
    host.start();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Step(
            spool_domain::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(456)));
    assert_eq!(
        world.borrow().space_switch_requests,
        vec![(SpaceId(456), DisplayId("main".into()))],
        "a fullscreen Space is a real step, not a skipped entry"
    );
}

#[test]
fn returning_to_a_space_restores_its_floating_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(77), vec![SpaceId(7)]);
    host.start();
    host.engine.add_floating_window(WindowId(77));
    host.engine.focus_floating_window(WindowId(77));
    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Floating(WindowId(77))
    );

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    let activated_before_return = world.borrow().activated.len();
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(7))),
        SpaceSwitchCommandOutcome::Switched
    );

    assert_eq!(
        host.engine.focus_owner(),
        FocusOwner::Floating(WindowId(77))
    );
    assert_eq!(
        &world.borrow().activated[activated_before_return..],
        &[WindowId(77)]
    );
}

#[test]
fn focus_display_direction_on_single_display_returns_no_neighbour() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    let current_space = host.engine.current_space();
    let focus_owner = host.engine.focus_owner();
    let tree = current_view(&host.engine).spine_tree().clone();
    let activated = world.borrow().activated.clone();
    let pointer = world.borrow().pointer;
    let writes = world.borrow().writes;
    let displays = world.borrow().displays.clone();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::NoNeighbour
    );
    assert_eq!(host.engine.current_space(), current_space);
    assert_eq!(host.engine.focus_owner(), focus_owner);
    assert_eq!(current_view(&host.engine).spine_tree(), tree.clone());
    assert_eq!(world.borrow().activated, activated);
    assert_eq!(world.borrow().focused_window, Some(WindowId(1)));
    assert_eq!(world.borrow().pointer, pointer);
    assert_eq!(world.borrow().writes, writes);
    assert_eq!(world.borrow().displays, displays);
}

#[test]
fn focus_display_same_display_noop_does_not_store_focus_display() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Id(DisplayId("test".into()))),
        DisplayFocusOutcome::Noop
    );
    assert_eq!(host.focus_display_id, None);
    assert!(world.borrow().activated.is_empty());
}

#[test]
fn focus_display_empty_target_warps_pointer_and_persists_for_relative_space_switch() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![
                SpaceInfo {
                    id: SpaceId(8),
                    kind: SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(9),
                    kind: SpaceType::UserDesktop,
                },
            ]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    let activated_before_focus = world.borrow().activated.clone();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(host.engine.focus_owner(), FocusOwner::None);
    assert_eq!(world.borrow().focused_window, Some(WindowId(1)));
    assert_eq!(world.borrow().activated, activated_before_focus);
    assert_eq!(world.borrow().pointer, Point::new(1600.0, 450.0));

    let _ = host.request_reconcile();
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Step(
            spool_domain::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(9)));
    assert_eq!(world.borrow().displays[1].current_space, Some(SpaceId(9)));

    world.borrow_mut().pointer = Point::new(500.0, 400.0);
    let _ = host.request_reconcile();
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Step(
            spool_domain::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Noop
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
}

#[test]
fn focus_display_activation_and_pointer_failures_leave_local_state_unchanged() {
    for failure in ["activation", "pointer", "focused-read"] {
        let (mut host, world, _) = host_with_state();
        world.borrow_mut().windows = vec![live_window(WindowId(1)), live_window(WindowId(2))];
        world.borrow_mut().spaces = HashMap::from([
            (WindowId(1), vec![SpaceId(7)]),
            (WindowId(2), vec![SpaceId(8)]),
        ]);
        world.borrow_mut().displays = vec![
            DisplayInfo {
                id: DisplayId("left".into()),
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(7),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(7)),
                name: "Left".into(),
                is_active: true,
            },
            DisplayInfo {
                id: DisplayId("right".into()),
                frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
                visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(8),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(8)),
                name: "Right".into(),
                is_active: false,
            },
        ];
        host.start();
        match failure {
            "activation" => world.borrow_mut().reject_activation_for = Some(WindowId(2)),
            "pointer" => {
                world
                    .borrow_mut()
                    .windows
                    .retain(|window| window.id() != WindowId(2));
                world.borrow_mut().reject_pointer_writes = true;
            }
            "focused-read" => {
                world
                    .borrow_mut()
                    .windows
                    .retain(|window| window.id() != WindowId(2));
                world.borrow_mut().fail_focused_window = true;
            }
            _ => unreachable!(),
        }
        let current_space = host.engine.current_space();
        let focus_owner = host.engine.focus_owner();
        let tree = current_view(&host.engine).spine_tree().clone();
        let floating_order = current_view(&host.engine).floating_layer().order().to_vec();
        let remembered_focus = host
            .engine
            .initialized_spaces()
            .into_iter()
            .map(|space| (space, host.engine.focus_owner_for_space(space)))
            .collect::<Vec<_>>();
        let focus_display_id = host.focus_display_id.clone();
        let suppressed_system_focus = host.suppressed_system_focus;
        let pointer = world.borrow().pointer;
        let writes = world.borrow().writes;
        let activated = world.borrow().activated.clone();

        assert_eq!(
            host.focus_display_target(spool_domain::DisplayTarget::Direction(
                FocusDirection::Right,
            )),
            DisplayFocusOutcome::Failed
        );
        assert_eq!(host.engine.current_space(), current_space);
        assert_eq!(host.engine.focus_owner(), focus_owner);
        assert_eq!(current_view(&host.engine).spine_tree(), tree.clone());
        assert_eq!(
            current_view(&host.engine).floating_layer().order(),
            floating_order.as_slice()
        );
        assert_eq!(
            host.engine
                .initialized_spaces()
                .into_iter()
                .map(|space| (space, host.engine.focus_owner_for_space(space)))
                .collect::<Vec<_>>(),
            remembered_focus
        );
        assert_eq!(host.focus_display_id, focus_display_id);
        assert_eq!(host.suppressed_system_focus, suppressed_system_focus);
        assert_eq!(world.borrow().pointer, pointer);
        assert_eq!(world.borrow().writes, writes);
        assert_eq!(world.borrow().activated, activated);
    }
}

#[test]
fn focus_display_activates_floating_container_when_target_tree_is_empty() {
    let (mut host, world, _) = host_with_state();
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "Dialog"].concat());
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    host.engine.ensure_space(SpaceId(8));
    assert!(
        host.engine
            .insert_floating_into_initialized_space(SpaceId(8), WindowId(9))
    );
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        spool_domain::DisplayFocusOutcome::Focused
    );
    assert_eq!(host.engine.focus_owner(), FocusOwner::Floating(WindowId(9)));
    assert_eq!(world.borrow().activated.last(), Some(&WindowId(9)));
}

#[test]
fn floating_focus_rejects_display_move_without_side_effects() {
    let (mut host, world, _) = host_with_state();
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "Dialog"].concat());
    floating.frame = Some(Rect::new(700.0, 100.0, 400.0, 300.0));
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .frames
        .insert(WindowId(9), Rect::new(700.0, 100.0, 400.0, 300.0));
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.add_floating_window(WindowId(9));
    host.engine.focus_floating_window(WindowId(9));

    let memberships_before = world.borrow().spaces.clone();
    let frames_before = world.borrow().frames.clone();
    let live_reads_before = world.borrow().live_read_ids.len();
    let writes_before = world.borrow().writes;
    let interactive_writes_before = world.borrow().interactive_writes;
    let activated_before = world.borrow().activated.clone();
    let raised_before = world.borrow().raised.clone();
    let moves_before = world.borrow().window_move_requests.clone();
    let switches_before = world.borrow().space_switch_requests.clone();
    let display_spaces_before = world
        .borrow()
        .displays
        .iter()
        .map(|display| (display.id.clone(), display.current_space))
        .collect::<Vec<_>>();
    let chain_before = current_view(&host.engine).window_chain().clone();
    let profiles_before = host.engine.slot_profiles();
    let current_space_before = host.engine.current_space();
    let focus_display_before = host.focus_display_id.clone();
    let focus_owner_before = host.engine.focus_owner();
    let floating_order_before = current_view(&host.engine).floating_layer().order().to_vec();

    for target in [
        spool_domain::DisplayTarget::Direction(FocusDirection::Right),
        spool_domain::DisplayTarget::Id(DisplayId("right".into())),
    ] {
        assert_eq!(
            host.move_focused_container_to_display(target, true),
            spool_domain::ContainerMoveOutcome::RequiresTilingContainer
        );
    }

    assert_eq!(world.borrow().spaces, memberships_before);
    assert_eq!(world.borrow().frames, frames_before);
    assert_eq!(world.borrow().live_read_ids.len(), live_reads_before);
    assert_eq!(world.borrow().writes, writes_before);
    assert_eq!(world.borrow().interactive_writes, interactive_writes_before);
    assert_eq!(world.borrow().activated, activated_before);
    assert_eq!(world.borrow().raised, raised_before);
    assert_eq!(world.borrow().window_move_requests, moves_before);
    assert_eq!(world.borrow().space_switch_requests, switches_before);
    assert_eq!(
        world
            .borrow()
            .displays
            .iter()
            .map(|display| (display.id.clone(), display.current_space))
            .collect::<Vec<_>>(),
        display_spaces_before
    );
    assert_eq!(host.engine.current_space(), current_space_before);
    assert_eq!(host.focus_display_id, focus_display_before);
    assert_eq!(host.engine.focus_owner(), focus_owner_before);
    assert_eq!(current_view(&host.engine).window_chain(), &chain_before);
    assert_eq!(host.engine.slot_profiles(), profiles_before);
    assert_eq!(
        current_view(&host.engine).floating_layer().order(),
        floating_order_before
    );
}

#[test]
fn tiled_container_display_moves_follow_and_restore_by_direction_and_exact_id() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(1)));

    let left = DisplayId("left".into());
    let right = DisplayId("right".into());

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            true,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_tiled_window_on_display(&host, &world, WindowId(1), SpaceId(8), &right);
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(2)]
    );

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Left),
            true,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_tiled_window_on_display(&host, &world, WindowId(1), SpaceId(7), &left);

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Id(right.clone()),
            true,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_tiled_window_on_display(&host, &world, WindowId(1), SpaceId(8), &right);

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Id(left.clone()),
            true,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_tiled_window_on_display(&host, &world, WindowId(1), SpaceId(7), &left);
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(1), WindowId(2)]
    );
    assert_eq!(
        world.borrow().window_move_requests,
        vec![
            (vec![WindowId(1)], SpaceId(8)),
            (vec![WindowId(1)], SpaceId(7)),
            (vec![WindowId(1)], SpaceId(8)),
            (vec![WindowId(1)], SpaceId(7)),
        ]
    );
}

/// §4.1: the destination is whatever Space the target display is *showing*,
/// not a slot index, a Space-number offset, or a Space of the same name. The
/// right display's strip is [#7, #8] but it is showing #8, so moving right
/// must land in #8 even though #7 is also listed and is the lower id.
#[test]
fn a_display_move_lands_in_the_target_display_current_space_not_a_slot_or_id_offset() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    // Give the right display a two-entry strip and show the *second* entry.
    displays[1].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(8),
            kind: SpaceType::UserDesktop,
        },
    ]);
    displays[1].current_space = Some(SpaceId(8));
    world.borrow_mut().displays = displays;
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(1)));

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.engine.window_space(WindowId(1)),
        Some(SpaceId(8)),
        "the destination is the display's shown Space, not its first listed or lowest id"
    );
    assert_eq!(
        world.borrow().window_move_requests,
        vec![(vec![WindowId(1)], SpaceId(8))],
        "the platform is asked for exactly that shown Space"
    );
}

/// §4.3: the target Space's layout is computed from the *target* display's
/// `visibleFrame`, so a window that fits the source display is not left at a
/// source-sized frame on the new display. The target Space here has a
/// three-window chain so its layout is a real split, not a single full frame.
#[test]
fn a_display_move_lays_the_container_out_with_the_target_display_visible_frame() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(1)));
    for id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(id));
        world.borrow_mut().spaces.insert(id, vec![SpaceId(8)]);
        assert!(host.engine.insert_into_initialized_space(
            SpaceId(8),
            id,
            Rect::new(1000.0, 25.0, 1200.0, 850.0),
        ));
    }

    let right_visible = Rect::new(1000.0, 25.0, 1200.0, 850.0);
    let left_visible = Rect::new(0.0, 25.0, 1000.0, 750.0);
    let writes_before = world.borrow().writes;
    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            true,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );

    // Three windows in the target Space mean the pass writes every one of
    // them; the moved window is the one whose frame proves which display's
    // visibleFrame drove the split.
    assert!(
        world.borrow().writes > writes_before,
        "the target Space's layout actually ran"
    );
    let frame = world.borrow().frames[&WindowId(1)];
    assert!(
        right_visible.contains_rect(frame),
        "the moved window's written frame {frame:?} must sit inside the target display's \
         visibleFrame {right_visible:?}"
    );
    // The rectangular source/target displays share only the x=1000 edge, and
    // the focused window occupies the half of the target's split nearest that
    // edge. A layout computed from the 1000pt source display would land the
    // split (and this window) left of x=1000 — the failing probe in the
    // ticket Answer produced x=624. So containment inside the target
    // visibleFrame is exactly what tells the two displays' frames apart.
    assert!(
        frame.origin.x >= right_visible.origin.x,
        "a layout computed from the source display's visibleFrame lands left of x=1000; \
         got {frame:?}"
    );
    assert!(
        !left_visible.contains_rect(frame),
        "the frame is not the source display's layout: {frame:?}"
    );
}

/// §4.2: a tiled container lands immediately after the target Space's Current
/// Focused Container. With a focus there, the moved window takes the slot
/// right after it, so the target chain is [anchor, moved, tail] and not the
/// tail-append the same-Space move uses.
#[test]
fn a_display_move_inserts_after_the_target_space_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    // Seed the target Space with a three-window chain [3, 4, 5] and make 3 the
    // focused one, so "after the focus" lands the moved window at index 1.
    for id in [WindowId(3), WindowId(4), WindowId(5)] {
        world.borrow_mut().windows.push(live_window(id));
        world.borrow_mut().spaces.insert(id, vec![SpaceId(8)]);
    }
    for id in [WindowId(3), WindowId(4), WindowId(5)] {
        assert!(host.engine.insert_into_initialized_space(
            SpaceId(8),
            id,
            Rect::new(1000.0, 25.0, 1200.0, 850.0),
        ));
    }
    // Focus 3 in the target Space by switching to it and then back, so the
    // focus fact belongs to the target Space's own state, not the source.
    host.engine.switch_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(3)));
    host.engine.switch_space(SpaceId(7));
    host.engine.set_focused_window(Some(WindowId(1)));

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(3), WindowId(1), WindowId(4), WindowId(5)],
        "the moved window takes the slot right after the target Space's focus"
    );
}

/// §4.2 says "insert after the target focus". The generic tiling-insert path
/// first honours a *departure slot*: a window that has left this Known Space
/// before returns to the slot it departed from. That is the established
/// chain/restore contract (the same rule that returns a window from the
/// Floating Layer to its old slot), so a second move into the same Space
/// restores the earlier position instead of re-inserting after the current
/// focus. This test pins that observable behaviour so the two rules cannot
/// silently disagree: the first insertion follows the focus, a later
/// re-entry restores its departure slot even when the focus moved.
#[test]
fn a_second_display_move_into_the_same_space_restores_the_departure_slot() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    for id in [WindowId(3), WindowId(4), WindowId(5)] {
        world.borrow_mut().windows.push(live_window(id));
        world.borrow_mut().spaces.insert(id, vec![SpaceId(8)]);
        assert!(host.engine.insert_into_initialized_space(
            SpaceId(8),
            id,
            Rect::new(1000.0, 25.0, 1200.0, 850.0),
        ));
    }
    host.engine.switch_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(3)));
    host.engine.switch_space(SpaceId(7));
    host.engine.set_focused_window(Some(WindowId(1)));

    // First entry: after the target focus (3), i.e. index 1.
    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(3), WindowId(1), WindowId(4), WindowId(5)]
    );

    // Move back left, which records departure slot 1 in Space 8. The moving
    // window now lives in Space 8, so the engine has to be on Space 8 with it
    // focused for the command to find it.
    host.engine.switch_space(SpaceId(8));
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .contains(&WindowId(1)),
        "the moved window is a member of Space 8's chain"
    );
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Id(DisplayId("left".into())),
            false,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(3), WindowId(4), WindowId(5)],
        "the source Space keeps its remaining chain"
    );

    // Re-enter with the target Space's focus now on 5. The departure-slot
    // restore wins over "insert after the current focus", because the generic
    // insert path owns that rule for every return to a Known Space.
    host.engine.switch_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(5)));
    host.engine.switch_space(SpaceId(7));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.engine.focused_window_id(),
        Some(WindowId(1)),
        "the engine is on the source Space with the moving window focused"
    );
    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(3), WindowId(1), WindowId(4), WindowId(5)],
        "a re-entry restores the recorded departure slot, not the new focus"
    );
}

/// §4.2: with no Current Focused Container in the target Space, the moved
/// window appends to the chain tail.
#[test]
fn a_display_move_appends_to_the_target_chain_tail_when_it_has_no_focus() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    for id in [WindowId(3), WindowId(4)] {
        world.borrow_mut().windows.push(live_window(id));
        world.borrow_mut().spaces.insert(id, vec![SpaceId(8)]);
        assert!(host.engine.insert_into_initialized_space(
            SpaceId(8),
            id,
            Rect::new(1000.0, 25.0, 1200.0, 850.0),
        ));
    }
    // Clear the target Space's focus while leaving it a non-empty chain.
    host.engine.switch_space(SpaceId(8));
    host.engine.set_focused_window(None);
    host.engine.switch_space(SpaceId(7));
    host.engine.set_focused_window(Some(WindowId(1)));

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(3), WindowId(4), WindowId(1)],
        "no target focus appends at the tail"
    );
}

/// §4.4: when the platform accepts the dispatch but the 2s readback never
/// confirms membership, the command returns `failed` and leaves the engine
/// tree where it was — no half-migration, and no attempt to move the window
/// back.
#[test]
fn an_unconfirmed_display_move_reports_failed_and_does_not_commit_the_engine() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(1)));
    let source_tree = host
        .engine
        .tree_for_space(SpaceId(7))
        .unwrap()
        .all_window_ids();
    // The platform "accepts" the dispatch, but its membership read keeps
    // reporting the source Space, so the settle loop times out.
    world.borrow_mut().window_move_memberships =
        Some(HashMap::from([(WindowId(1), vec![SpaceId(7)])]));

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            true,
        ),
        spool_domain::ContainerMoveOutcome::Failed
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        source_tree,
        "an unconfirmed move leaves the source tree untouched"
    );
    assert_eq!(
        host.engine.window_space(WindowId(1)),
        Some(SpaceId(7)),
        "the window is still classified in its source Space"
    );
    assert_eq!(
        host.engine.current_space(),
        Some(SpaceId(7)),
        "follow never runs on a failed readback"
    );
    assert_eq!(
        world.borrow().space_switch_requests,
        Vec::new(),
        "a failed move writes no Space switch"
    );
    assert_eq!(
        world.borrow().window_move_requests,
        vec![(vec![WindowId(1)], SpaceId(8))],
        "exactly one dispatch was issued: the failure is not answered by moving the window back"
    );
}

/// §6.3 / Q11: a target display showing a native fullscreen Space refuses the
/// move with its own outcome and touches nothing. The full screen picture must
/// not gain a tiled window, and no Space, frame, focus or follow state moves.
#[test]
fn a_display_showing_a_fullscreen_space_refuses_the_move_without_side_effects() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    displays[1].spaces = Some(vec![SpaceInfo {
        id: SpaceId(8),
        kind: SpaceType::FullscreenApp,
    }]);
    displays[1].current_space = Some(SpaceId(8));
    world.borrow_mut().displays = displays;
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(1)));

    let source_tree = host
        .engine
        .tree_for_space(SpaceId(7))
        .unwrap()
        .all_window_ids();
    let target_tree_before = host.engine.tree_for_space(SpaceId(8));
    let writes_before = world.borrow().writes;
    let moves_before = world.borrow().window_move_requests.clone();
    let switches_before = world.borrow().space_switch_requests.clone();
    let memberships_before = world.borrow().spaces.clone();
    let current_space_before = host.engine.current_space();
    let focus_display_before = host.focus_display_id.clone();
    let focus_owner_before = host.engine.focus_owner();

    for target in [
        spool_domain::DisplayTarget::Direction(FocusDirection::Right),
        spool_domain::DisplayTarget::Id(DisplayId("right".into())),
    ] {
        assert_eq!(
            host.move_focused_container_to_display(target, true),
            spool_domain::ContainerMoveOutcome::TargetSpaceFullscreen
        );
    }

    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        source_tree
    );
    assert_eq!(host.engine.tree_for_space(SpaceId(8)), target_tree_before);
    assert_eq!(world.borrow().writes, writes_before);
    assert_eq!(world.borrow().window_move_requests, moves_before);
    assert_eq!(world.borrow().space_switch_requests, switches_before);
    assert_eq!(world.borrow().spaces, memberships_before);
    assert_eq!(host.engine.current_space(), current_space_before);
    assert_eq!(host.focus_display_id, focus_display_before);
    assert_eq!(host.engine.focus_owner(), focus_owner_before);
}

/// §4.4 / Q7: a confirmed move whose `--follow` activation fails returns
/// `movedFollowFailed` and leaves the window in the *target* Space. It must
/// not roll the window back to the source; the next reconcile converges.
#[test]
fn a_display_move_follow_failure_keeps_the_window_in_the_target_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().reject_activation_for = Some(WindowId(1));

    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            true,
        ),
        spool_domain::ContainerMoveOutcome::MovedFollowFailed
    );

    // The window stays where the platform and engine committed it: the target
    // Space. Follow failure does not undo the membership move.
    assert_eq!(
        world.borrow().spaces[&WindowId(1)],
        vec![SpaceId(8)],
        "the platform membership keeps the window in the target Space"
    );
    assert_eq!(host.engine.window_space(WindowId(1)), Some(SpaceId(8)));
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .contains(&WindowId(1)),
        "the engine commits the container into the target Space tree"
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(7))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(2)],
        "the source Space does not keep the moved window"
    );
    // The follow path tries to restore the *source display's* Space view after
    // the refused activation (ADR-0013); that is a Space switch on the source
    // display, not a rollback of the membership move.
    assert!(
        world
            .borrow()
            .space_switch_requests
            .iter()
            .any(|(space, _)| *space == SpaceId(7)),
        "follow failure returns the source display to the source Space"
    );
}

#[test]
fn follow_activation_failure_restores_source_space_and_reports_follow_failed() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    let focused = host.focused_window_id().unwrap();
    world.borrow_mut().reject_activation_for = Some(focused);

    let outcome =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), true);

    assert_eq!(
        outcome,
        spool_domain::ContainerMoveOutcome::MovedFollowFailed
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(world.borrow().space, SpaceId(7));
    assert_eq!(world.borrow().displays[0].current_space, Some(SpaceId(7)));
}

#[test]
fn focus_display_falls_back_to_the_next_live_window_after_the_frontmost_window_vanishes() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(WindowId(2)), live_window(WindowId(1))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(8)]),
        (WindowId(2), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    import_world(
        &mut host.engine,
        KnownSpaceWorld::in_space(SpaceId(8))
            .tiled(spool_domain::ContainerNode::split(
                spool_domain::NodeId(500),
                spool_domain::SplitOrientation::Horizontal,
                vec![
                    spool_domain::ContainerNode::leaf(spool_domain::NodeId(501), WindowId(1)),
                    spool_domain::ContainerNode::leaf(spool_domain::NodeId(502), WindowId(2)),
                ],
                Some(vec![0.5, 0.5]),
            ))
            .focused_on_window(WindowId(2)),
    );
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    world.borrow_mut().vanish_activation_for = Some(WindowId(2));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
    assert_eq!(host.focused_window_id(), Some(WindowId(1)));
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .find_node(spool_domain::NodeId(500))
            .is_none()
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .find_leaf(WindowId(2))
            .is_none()
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .find_leaf(WindowId(1))
            .is_some()
    );
}

#[test]
fn focus_display_activates_the_focused_window_in_the_target_chain() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    world.borrow_mut().windows = vec![live_window(WindowId(2)), live_window(WindowId(1))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(8)]),
        (WindowId(2), vec![SpaceId(8)]),
    ]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    import_world(
        &mut host.engine,
        KnownSpaceWorld::in_space(SpaceId(8))
            .tiled(spool_domain::ContainerNode::split(
                spool_domain::NodeId(500),
                spool_domain::SplitOrientation::Horizontal,
                vec![
                    spool_domain::ContainerNode::leaf(spool_domain::NodeId(501), WindowId(1)),
                    spool_domain::ContainerNode::leaf(spool_domain::NodeId(502), WindowId(2)),
                ],
                Some(vec![0.5, 0.5]),
            ))
            .focused_on_window(WindowId(2)),
    );
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        spool_domain::DisplayFocusOutcome::Focused
    );
    assert_eq!(host.engine.focus_owner(), FocusOwner::Tiling(WindowId(2)));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
}

/// Ticket 04, spec §3.3: `display focus` changes which display has the
/// keyboard, never which Space any display shows. Both target paths (a
/// direction and an exact DisplayID) must leave every display's
/// `current_space` equal item by item and issue no platform Space switch.
#[test]
fn focus_display_never_switches_any_display_space() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    // Give each display a second Space so a hidden switch would be visible.
    displays[0].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(17),
            kind: SpaceType::UserDesktop,
        },
    ]);
    displays[1].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(8),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(18),
            kind: SpaceType::UserDesktop,
        },
    ]);
    world.borrow_mut().displays = displays;
    host.start();
    world.borrow_mut().activated.clear();

    let targets = [
        spool_domain::DisplayTarget::Direction(FocusDirection::Right),
        spool_domain::DisplayTarget::Id(DisplayId("left".into())),
        spool_domain::DisplayTarget::Id(DisplayId("right".into())),
    ];
    for target in targets {
        let before = world
            .borrow()
            .displays
            .iter()
            .map(|display| (display.id.clone(), display.current_space))
            .collect::<Vec<_>>();
        let switches_before = world.borrow().space_switch_requests.len();

        let outcome = host.focus_display_target(target.clone());

        assert_eq!(
            outcome,
            DisplayFocusOutcome::Focused,
            "{target:?} focuses a display"
        );
        assert_eq!(
            world
                .borrow()
                .displays
                .iter()
                .map(|display| (display.id.clone(), display.current_space))
                .collect::<Vec<_>>(),
            before,
            "{target:?} must not change any display's current Space"
        );
        assert_eq!(
            world.borrow().space_switch_requests.len(),
            switches_before,
            "{target:?} must not call the platform Space switch"
        );
    }
}

/// Ticket 04: with a managed window on the target display, activation happens
/// and the engine's current Space points at the Space that display is showing
/// — the same Space the platform was left on, so nothing visibly switched.
#[test]
fn focus_display_activates_the_target_window_without_moving_the_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(WindowId(1)), live_window(WindowId(2))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(1), vec![SpaceId(7)]),
        (WindowId(2), vec![SpaceId(8)]),
    ]);
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    host.start();
    world.borrow_mut().activated.clear();
    let display_spaces_before = world
        .borrow()
        .displays
        .iter()
        .map(|display| display.current_space)
        .collect::<Vec<_>>();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(world.borrow().activated.last(), Some(&WindowId(2)));
    assert_eq!(host.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.engine.current_space(),
        Some(SpaceId(8)),
        "the engine points at the Space the target display is showing"
    );
    assert_eq!(
        world
            .borrow()
            .displays
            .iter()
            .map(|display| display.current_space)
            .collect::<Vec<_>>(),
        display_spaces_before
    );
    assert!(
        world.borrow().space_switch_requests.is_empty(),
        "activation is not a Space switch"
    );
}

/// Ticket 04: a target display showing nothing Spool manages gets the pointer
/// at its visible-frame centre, and the engine's current Space still points at
/// the Space that display is showing (not at a Space nobody shows).
#[test]
fn focus_display_on_an_empty_display_moves_only_the_pointer() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = Vec::new();
    world.borrow_mut().spaces = HashMap::new();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    host.start();
    world.borrow_mut().activated.clear();
    let switches_before = world.borrow().space_switch_requests.len();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert!(world.borrow().activated.is_empty());
    assert_eq!(
        world.borrow().pointer,
        Point::new(1600.0, 450.0),
        "the pointer lands at the target display's visible-frame centre"
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(host.engine.focus_owner(), FocusOwner::None);
    assert_eq!(world.borrow().space_switch_requests.len(), switches_before);
}

/// Ticket 04: an unreadable target Space is an explicit failure, never a
/// guess. Nothing may be activated, warped, or recorded as the focus display.
#[test]
fn focus_display_fails_when_the_target_space_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    displays[1].current_space = None;
    world.borrow_mut().displays = displays;
    host.start();
    world.borrow_mut().activated.clear();
    let current_space = host.engine.current_space();
    let focus_owner = host.engine.focus_owner();
    let pointer = world.borrow().pointer;
    let writes = world.borrow().writes;
    let switches_before = world.borrow().space_switch_requests.len();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Failed
    );
    assert_eq!(host.engine.current_space(), current_space);
    assert_eq!(host.engine.focus_owner(), focus_owner);
    assert!(world.borrow().activated.is_empty());
    assert_eq!(world.borrow().pointer, pointer);
    assert_eq!(world.borrow().writes, writes);
    assert_eq!(host.focus_display_id, None);
    assert_eq!(world.borrow().space_switch_requests.len(), switches_before);
    let events = diagnostics.0.borrow().clone();
    assert!(
        events.iter().any(
            |event| event.message == "display focus target Space unreadable"
                && event
                    .fields
                    .get("reason")
                    .is_some_and(|reason| reason.contains("right"))
        ),
        "the failure names the display it could not read: {events:?}"
    );
}

/// Ticket 04, spec §3.5: the focus-display chain is fixed. With no readable
/// focused window the remembered display answers over the active one, and the
/// role of "active" is never played by a display merely because it is first.
#[test]
fn focus_display_remembered_display_wins_over_the_active_one() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    displays[0].is_active = false;
    displays[1].is_active = false;
    world.borrow_mut().displays = displays.clone();
    host.start();
    host.engine.set_focused_window(None);
    host.focus_display_id = Some(DisplayId("right".into()));

    assert_eq!(
        host.focus_display(&displays).map(|display| display.id),
        Some(DisplayId("right".into())),
        "the remembered display answers before the inventory head"
    );

    // The remembered display disappears from inventory: the chain falls to
    // the first entry, which is the only remaining tier.
    assert_eq!(
        host.focus_display(&displays[..1]).map(|display| display.id),
        Some(DisplayId("left".into())),
        "an unplugged remembered display is not the focus display"
    );
}

#[test]
fn externally_moved_user_floating_container_stays_floating_in_known_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    let mut floating = live_window(WindowId(9));
    floating.subrole = Some(["AX", "StandardWindow"].concat());
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(7)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    host.engine.add_floating_window(WindowId(9));

    world
        .borrow_mut()
        .spaces
        .insert(WindowId(9), vec![SpaceId(8)]);
    let _ = host.request_reconcile();

    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(WindowId(9))
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .is_empty()
    );
    assert!(
        !current_view(&host.engine)
            .floating_layer()
            .contains(WindowId(9))
    );
}

/// RM-RECON-001, second admission path: a window that leaves the current
/// Space is re-inserted into the target Space's membership. A readable read
/// that says it cannot tile must send it to that Space's Floating Layer, not
/// its Window Chain.
///
/// Inserting it into the chain would grow the target chain by a Slot that a
/// later classification demotes, so the chain length would change twice for a
/// window that was never eligible. This is the release-build analogue of the
/// probe seed's boot-time defect.
#[test]
fn a_non_resizable_window_moving_to_another_space_joins_its_floating_layer() {
    let moved = WindowId(9);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    world.borrow_mut().windows.push(live_window(moved));
    world.borrow_mut().spaces.insert(moved, vec![SpaceId(7)]);
    host.start();
    host.engine.ensure_space(SpaceId(8));
    assert_eq!(host.engine.window_space(moved), Some(SpaceId(7)));
    assert!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .contains(moved),
        "the fixture starts as a chain member"
    );

    // The window leaves for Space 8 and reports that it cannot be resized.
    world.borrow_mut().spaces.insert(moved, vec![SpaceId(8)]);
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == moved)
        .unwrap()
        .is_resizable = false;

    let _ = host.request_reconcile();

    assert_eq!(host.engine.window_space(moved), Some(SpaceId(8)));
    assert!(
        host.engine
            .floating_layer_for_space(SpaceId(8))
            .unwrap()
            .contains(moved),
        "a non-resizable window joins the target's Floating Layer"
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .is_empty(),
        "it earns no Window Chain slot in the target Space"
    );
    assert_eq!(
        host.engine
            .slot_profile_for_space(SpaceId(8))
            .unwrap()
            .ratios()
            .len(),
        0,
        "the target chain never grows a ratio for the moved window"
    );
}

#[test]
fn dirty_tick_waits_for_window_snapshot_without_losing_or_recounting_dirty_reasons() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.on_tick();

    let reconciles_before = host.completed_reconciles;
    let prepares_before = world.borrow().snapshot_prepares;
    let reads_before = world.borrow().reads;
    let commits_before = world.borrow().snapshot_commits;
    world.borrow_mut().snapshot_pending = true;

    host.on_window_fact(WindowFactChange::Minimized(WindowId(1)));
    host.on_tick();
    assert_eq!(world.borrow().snapshot_prepares, prepares_before + 1);
    assert_eq!(host.completed_reconciles, reconciles_before);
    assert_eq!(world.borrow().reads, reads_before);
    assert_eq!(world.borrow().snapshot_commits, commits_before);
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::WindowMinimized)
            .copied(),
        Some(1)
    );

    host.on_tick();
    assert_eq!(world.borrow().snapshot_prepares, prepares_before + 2);
    assert_eq!(host.completed_reconciles, reconciles_before);
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::WindowMinimized)
            .copied(),
        Some(1)
    );

    world.borrow_mut().snapshot_pending = false;
    host.on_tick();
    assert_eq!(world.borrow().snapshot_prepares, prepares_before + 3);
    assert_eq!(host.completed_reconciles, reconciles_before + 1);
    assert!(world.borrow().reads > reads_before);
    assert!(world.borrow().snapshot_commits > commits_before);

    host.on_tick();
    assert_eq!(world.borrow().snapshot_prepares, prepares_before + 3);
    assert_eq!(host.completed_reconciles, reconciles_before + 1);

    let ensures_before = world.borrow().snapshot_ensures;
    let commits_before_manual = world.borrow().snapshot_commits;
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(world.borrow().snapshot_ensures > ensures_before);
    assert!(world.borrow().snapshot_commits > commits_before_manual);
}

// ---------------------------------------------------------------------------
// stand-in Space reconciliation (standin-space/01)
// ---------------------------------------------------------------------------

fn host_with_standin_space_probe(
    world: TestWorld,
    standins: RecordingEngineStandIns,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let state = Rc::new(RefCell::new(world));
    // Distinct sinks per layer: the stand-in Space events must land in their
    // own `standin-space` reporter, never in the engine's.
    let engine_diagnostics =
        TestDiagnostics::with_category(spool_domain::DiagnosticCategory::Engine);
    let desktop_diagnostics =
        TestDiagnostics::with_category(spool_domain::DiagnosticCategory::Desktop);
    let standin_diagnostics =
        TestDiagnostics::with_category(spool_domain::DiagnosticCategory::StandinSpace);
    let host = EngineHost::new(
        LayoutConfig {
            space_padding: spool_domain::LayoutPadding {
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            },
            ..LayoutConfig::default()
        },
        EngineHostDependencies {
            desktop: TestDesktop(state.clone()),
            writer: TestWriter(state.clone()),
            diagnostics: engine_diagnostics,
            desktop_diagnostics,
            standin_diagnostics: standin_diagnostics.clone(),
            observer: Box::new(TestObserver::default()),
            events: Box::new(FakeSystemEvents::default()),
            pointer: Box::new(FakePointerInput::default()),
            stage_manager: Box::new(FakeStageManager::default()),
            ui: EngineUiPorts::new(
                Box::new(standins),
                Box::new(TestBackdrop(state.clone())),
                Box::new(TestInteraction),
            ),
            profile_store: crate::profile_store::SlotProfileStore::default(),
        },
    );
    (host, state, standin_diagnostics)
}

/// Window 1 is too large for its container, so it is a snapshot proxy whose
/// stand-in the scripted desktop pins to `pinned_space`. Window 2 fills its
/// container normally.
fn proxied_window_world(pinned_space: SpaceId) -> TestWorld {
    TestWorld {
        windows: vec![live_window(WindowId(1)), live_window(WindowId(2))],
        limits: HashMap::from([
            (
                WindowId(1),
                WindowLimits {
                    min_width: Some(1_500.0),
                    min_height: Some(1_200.0),
                    ..WindowLimits::unconstrained()
                },
            ),
            (WindowId(2), WindowLimits::unconstrained()),
        ]),
        spaces: HashMap::from([
            (WindowId(1), vec![SpaceId(7)]),
            (WindowId(2), vec![SpaceId(7)]),
            (standin_window_number(WindowId(1)), vec![pinned_space]),
        ]),
        space: SpaceId(7),
        ..TestWorld::default()
    }
}

fn standin_space_events(diagnostics: &TestDiagnostics) -> Vec<DiagnosticEvent> {
    diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message.starts_with("stand-in Space"))
        .cloned()
        .collect()
}

#[test]
fn a_rule_move_dismisses_a_snapshot_proxy_and_rebuilds_it_in_the_target_visible_space() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    // The display lists both Spaces so `index = 2` can name the target.
    world.borrow_mut().displays = vec![DisplayInfo {
        id: DisplayId("test".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(8),
                kind: SpaceType::UserDesktop,
            },
        ]),
        current_space: Some(SpaceId(7)),
        name: "Test".into(),
        is_active: true,
    }];
    host.set_rule_set(RuleSet {
        enabled: true,
        adopt_existing: true,
        rules: vec![window_rule(
            RuleMatch {
                first_window_of_app: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )],
    });
    host.start();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "the proxied window starts out covered"
    );

    // The rule dispatches to Space #8; the platform then reports it.
    host.sync_windows();
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    host.sync_windows();
    assert_eq!(
        host.rule_decisions
            .get(WindowId(1))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        host.engine.window_space(WindowId(1)),
        Some(SpaceId(8)),
        "engine membership commits after readback"
    );
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"],
        "the source Space's proxy is dismissed before any rebuild"
    );

    // Make the target Space visible: the moved window is still too large for
    // its container there, so its proxy must be presented again. The platform
    // reports the new stand-in on the target Space, as a real present would.
    {
        let mut world = world.borrow_mut();
        world.space = SpaceId(8);
        world.displays[0].current_space = Some(SpaceId(8));
        world
            .spaces
            .insert(standin_window_number(WindowId(1)), vec![SpaceId(8)]);
    }
    host.sync_windows();
    host.sync_windows();

    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1", "present:1"],
        "the proxy is rebuilt in the target Visible Space"
    );
}

#[test]
fn a_misplaced_standin_is_dismissed_and_rebuilt_once_in_its_expected_space() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());

    host.start();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "the proxied window starts out covered"
    );
    let screenshot = WindowScreenshot {
        data: vec![7],
        pixel_width: 10,
        pixel_height: 5,
    };
    standins.content.borrow_mut().insert(
        WindowId(1),
        StandInContent::Snapshot(Some(screenshot.clone())),
    );
    let target = *standins
        .targets
        .borrow()
        .get(&WindowId(1))
        .expect("the proxy registered a snapshot target");
    let writes_before = world.borrow().writes;
    let live_reads_before = world.borrow().live_read_ids.len();

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1", "present:1"],
        "the misplaced stand-in is destroyed and presented again exactly once"
    );
    let presentations = standins.presentations.borrow();
    let original_rect = presentations[0].1;
    let (rebuilt_window, rebuilt_rect, rebuilt_content) =
        presentations.last().expect("a rebuild present");
    assert_eq!(*rebuilt_window, WindowId(1));
    assert_eq!(
        *rebuilt_rect, original_rect,
        "the rebuild reuses the layout rect Spool already remembers instead of a live frame"
    );
    assert_eq!(
        *rebuilt_content,
        StandInContent::Snapshot(Some(screenshot)),
        "the rebuild reuses the screenshot captured before dismiss cleared the cache"
    );
    assert_eq!(
        standins.registered.borrow().last(),
        Some(&(WindowId(1), target)),
        "the rebuild re-registers the target of the unchanged layout projection"
    );
    assert_eq!(
        world.borrow().writes,
        writes_before,
        "rebuilding a stand-in never writes a real window"
    );
    assert!(
        !world.borrow().live_read_ids[live_reads_before..]
            .contains(&standin_window_number(WindowId(1))),
        "rebuilding a stand-in never reads the real window's live frame"
    );
    assert!(
        standins.frame_reads.borrow().is_empty(),
        "the rebuild path does not need the stand-in's own frame"
    );

    assert_eq!(
        diagnostics.category(),
        spool_domain::DiagnosticCategory::StandinSpace,
        "stand-in Space events must use the presentation host's own reporter"
    );
    let notices = standin_space_events(&diagnostics);
    assert_eq!(notices.len(), 3, "{notices:?}");
    assert!(
        notices
            .iter()
            .all(|event| event.level == spool_domain::DiagnosticLevel::Notice)
    );
    let mismatch = &notices[0];
    assert_eq!(mismatch.fields.get("window").map(String::as_str), Some("1"));
    assert_eq!(
        mismatch.fields.get("expectedSpace").map(String::as_str),
        Some("7")
    );
    assert_eq!(
        mismatch.fields.get("actualSpaces").map(String::as_str),
        Some("8")
    );
    assert_eq!(
        mismatch.fields.get("standinWindow").map(String::as_str),
        Some("1001")
    );
    assert_eq!(
        mismatch.fields.get("rebuildCount").map(String::as_str),
        Some("0")
    );
    assert_eq!(
        mismatch.fields.get("abandoned").map(String::as_str),
        Some("false")
    );
}

#[test]
fn a_pending_rebuild_waits_for_the_target_space_and_then_presents_exactly_once() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);

    // The window's Space goes to the background and the stand-in follows the
    // new front Space, which is exactly the reported defect.
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(WindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"],
        "a background target Space must not be rebuilt behind the user's back"
    );
    assert_eq!(standins.presentations.borrow().len(), 1);

    // Returning to the target Space rebuilds the stand-in once.
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1", "present:1"],
        "the target Space becoming visible rebuilds once and only once"
    );
    assert_eq!(standins.presentations.borrow().len(), 2);
}

fn three_proxied_windows_world(pinned_space: SpaceId) -> TestWorld {
    TestWorld {
        windows: (1..=3).map(|id| live_window(WindowId(id))).collect(),
        limits: (1..=3)
            .map(|id| {
                (
                    WindowId(id),
                    WindowLimits {
                        min_width: Some(1_500.0),
                        min_height: Some(1_200.0),
                        ..WindowLimits::unconstrained()
                    },
                )
            })
            .collect(),
        spaces: (1..=3)
            .flat_map(|id| {
                [
                    (WindowId(id), vec![SpaceId(7)]),
                    (standin_window_number(WindowId(id)), vec![pinned_space]),
                ]
            })
            .collect(),
        space: SpaceId(7),
        ..TestWorld::default()
    }
}

#[test]
fn one_reconcile_rebuilds_at_most_two_standins_and_the_next_one_finishes_the_rest() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(three_proxied_windows_world(SpaceId(8)), standins.clone());
    host.start();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "present:2", "present:3"]
    );

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &[
            "present:1",
            "present:2",
            "present:3",
            "dismiss:1",
            "dismiss:2",
            "dismiss:3",
            "present:1",
            "present:2",
        ],
        "one reconcile rebuilds at most two stand-ins"
    );
    assert_eq!(
        host.scheduler
            .dirty_reason_counts()
            .get(&spool_domain::DirtyReason::StandinRebuildPending)
            .copied(),
        Some(1),
        "the stand-in left over the per-tick budget marks the next reconcile dirty"
    );

    // The two rebuilt stand-ins land in their expected Space; the third is
    // still waiting for the budget.
    for id in [1, 2] {
        world
            .borrow_mut()
            .spaces
            .insert(standin_window_number(WindowId(id)), vec![SpaceId(7)]);
    }
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &[
            "present:1",
            "present:2",
            "present:3",
            "dismiss:1",
            "dismiss:2",
            "dismiss:3",
            "present:1",
            "present:2",
            "present:3",
        ],
        "the next reconcile consumes the remaining pending rebuild"
    );
}

#[test]
fn three_failed_rebuilds_abandon_the_window_with_a_snapshotless_placeholder() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());
    host.start();
    let screenshot = WindowScreenshot {
        data: vec![3],
        pixel_width: 4,
        pixel_height: 2,
    };
    standins.content.borrow_mut().insert(
        WindowId(1),
        StandInContent::Snapshot(Some(screenshot.clone())),
    );

    for _ in 0..4 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    let (presentation_count, last_content) = {
        let presentations = standins.presentations.borrow();
        let rebuilds = presentations
            .iter()
            .filter(|(_, _, content)| {
                *content == StandInContent::Snapshot(Some(screenshot.clone()))
            })
            .count();
        assert_eq!(
            rebuilds, 3,
            "the stand-in is rebuilt three times, never four"
        );
        (
            presentations.len(),
            presentations.last().map(|(_, _, content)| content.clone()),
        )
    };
    assert_eq!(
        last_content,
        Some(StandInContent::Snapshot(None)),
        "abandoning draws one snapshot-less placeholder for the container"
    );

    let errors = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message.starts_with("stand-in Space")
        })
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].message, "stand-in Space rebuild abandoned");
    assert_eq!(
        errors[0].fields.get("abandoned").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        errors[0].fields.get("rebuildCount").map(String::as_str),
        Some("3")
    );
    assert!(errors[0].fields.contains_key("reason"));

    let events_after_abandon = standins.events.borrow().clone();
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        events_after_abandon.as_slice(),
        "an abandoned window is not touched again in this round"
    );
    assert_eq!(standins.presentations.borrow().len(), presentation_count);
}

#[test]
fn an_unreadable_or_empty_space_membership_never_destroys_the_standin() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());
    host.start();
    let standin_window = standin_window_number(WindowId(1));

    world.borrow_mut().fail_spaces_for = Some(standin_window);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "a transient Space read failure must not tear the stand-in down"
    );
    assert_eq!(standins.presentations.borrow().len(), 1);

    world.borrow_mut().fail_spaces_for = None;
    world.borrow_mut().spaces.insert(standin_window, Vec::new());
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
    assert_eq!(standins.presentations.borrow().len(), 1);

    let readable = standin_space_events(&diagnostics);
    let unreadable = readable
        .iter()
        .filter(|event| {
            event
                .message
                .starts_with("stand-in Space membership unreadable")
        })
        .collect::<Vec<_>>();
    assert_eq!(unreadable.len(), 2, "{readable:?}");
    assert!(
        unreadable
            .iter()
            .all(|event| event.level == spool_domain::DiagnosticLevel::Notice),
        "a newly presented stand-in whose Space is not listed yet is expected, not an Error"
    );
    assert!(
        unreadable
            .iter()
            .all(|event| event.message.contains("fail-closed")),
        "the wording names the fail-closed transient"
    );
    assert_eq!(
        unreadable[0]
            .fields
            .get("consecutiveFailures")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        unreadable[1]
            .fields
            .get("consecutiveFailures")
            .map(String::as_str),
        Some("2")
    );
    assert!(unreadable[0].fields.contains_key("reason"));
    assert!(unreadable[1].fields.contains_key("reason"));
}

#[test]
fn a_persistently_unreadable_standin_space_escalates_to_one_error() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins);
    host.start();
    world.borrow_mut().fail_spaces_for = Some(standin_window_number(WindowId(1)));

    // One reconcile per generation, six generations of an unreadable member.
    for _ in 0..6 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    let events = standin_space_events(&diagnostics);
    let transient = events
        .iter()
        .filter(|event| {
            event
                .message
                .starts_with("stand-in Space membership unreadable")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        transient.len(),
        3,
        "the transient is bounded to its threshold: {events:?}"
    );
    assert!(
        transient
            .iter()
            .all(|event| event.level == spool_domain::DiagnosticLevel::Notice)
    );
    let persistent = events
        .iter()
        .filter(|event| event.message == "stand-in Space membership persistently unreadable")
        .collect::<Vec<_>>();
    assert_eq!(persistent.len(), 1, "{events:?}");
    assert_eq!(
        persistent[0].level,
        spool_domain::DiagnosticLevel::Error,
        "a Space that stays unreadable past the transient bound is a real anomaly"
    );
    assert_eq!(
        persistent[0]
            .fields
            .get("consecutiveFailures")
            .map(String::as_str),
        Some("4")
    );
}

#[test]
fn a_correctly_placed_standin_stays_quiet_on_the_default_path() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let presentations_before = standins.presentations.borrow().len();

    for _ in 0..3 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    assert!(
        standin_space_events(&diagnostics).is_empty(),
        "a consistent stand-in is not logged on every reconcile"
    );
    assert_eq!(standins.presentations.borrow().len(), presentations_before);
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
}

#[test]
fn dismiss_all_and_stop_clear_pending_rebuilds() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    // Move the window's Space to the background; the stand-in follows the
    // front Space and a rebuild is now pending.
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(WindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"]
    );
    let presentations_before_pause = standins.presentations.borrow().len();

    // Stage Manager pause dismisses every stand-in and drops the table, so a
    // later reconcile cannot resurrect the dismissed stand-in.
    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));
    host.on_stage_manager_observation(StageManagerObservation::Enabled(false));
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.presentations.borrow().len(),
        presentations_before_pause,
        "dismiss_all must not leave a pending rebuild behind"
    );

    // `stop` clears the table as well: the next round starts from a zero
    // failure count instead of abandoning the window immediately.
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());
    host.start();
    for _ in 0..3 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }
    let failures_before_stop = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "stand-in Space mismatch detected")
        .filter_map(|event| event.fields.get("rebuildCount").cloned())
        .collect::<Vec<_>>();
    assert_eq!(failures_before_stop, ["0", "1", "2"]);

    host.shutdown();
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let events = diagnostics.0.borrow();
    assert!(
        !events.iter().any(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message.starts_with("stand-in Space")
        }),
        "stop must not leave a pending rebuild behind: {events:?}"
    );
    let last_failure = events
        .iter()
        .filter(|event| event.message == "stand-in Space mismatch detected")
        .filter_map(|event| event.fields.get("rebuildCount").cloned())
        .next_back();
    assert_eq!(
        last_failure.as_deref(),
        Some("0"),
        "the cleared table starts a new failure count"
    );
}

#[test]
fn a_target_space_visibility_flip_allows_a_new_rebuild_round() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());
    host.start();
    for _ in 0..4 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }
    let abandoned = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "stand-in Space rebuild abandoned")
        .count();
    assert_eq!(abandoned, 1, "the window abandons after three failures");

    // The target Space leaves the foreground and comes back: one visibility
    // flip clears the abandonment flag and allows a new round.
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let rebuild_counts = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "stand-in Space mismatch detected")
        .filter_map(|event| event.fields.get("rebuildCount").cloned())
        .collect::<Vec<_>>();
    assert_eq!(
        rebuild_counts.last().map(String::as_str),
        Some("0"),
        "the new round starts from a zero failure count: {rebuild_counts:?}"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "stand-in Space stand-in rebuilt"),
        "the flip allows one more rebuild attempt"
    );
}

#[test]
fn a_window_that_stops_being_a_proxy_drops_its_pending_rebuild() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(WindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"]
    );
    let presentations_before = standins.presentations.borrow().len();

    // The window now fits its container, so the layout memory records a real
    // window instead of a snapshot proxy.
    world
        .borrow_mut()
        .limits
        .insert(WindowId(1), WindowLimits::unconstrained());
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        standins.presentations.borrow().len(),
        presentations_before,
        "a window that is no longer a proxy must not get a stand-in back"
    );
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "stand-in Space stand-in rebuilt"),
        "the stale pending entry is dropped instead of rebuilt"
    );
}

#[test]
fn a_window_that_moved_while_pending_rebuilds_in_its_current_space() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(WindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"]
    );

    // The real window moves to another Known Space while its rebuild is
    // pending.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(9)]);
    world.borrow_mut().space = SpaceId(9);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let expected_spaces = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "stand-in Space mismatch detected")
        .filter_map(|event| event.fields.get("expectedSpace").cloned())
        .collect::<Vec<_>>();
    assert_eq!(
        expected_spaces.last().map(String::as_str),
        Some("9"),
        "the rebuild follows the window into its current Space: {expected_spaces:?}"
    );
    let rebuild_rect = standins.presentations.borrow().last().map(|entry| entry.1);
    assert_eq!(
        rebuild_rect,
        Some(DomainRect::new(6.0, 31.0, 988.0, 738.0)),
        "the rebuild uses the current Space's cached rect"
    );
}

#[test]
fn a_rebuild_after_a_display_change_registers_the_target_of_its_own_layout_projection() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, _diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
    let stale_target = *standins
        .targets
        .borrow()
        .get(&WindowId(1))
        .expect("the initial layout registered a snapshot target");
    let stale_rect = expected_standin_rect(&standins);

    // The stand-in follows the new front Space while the window's own Space
    // goes to the background, so the rebuild waits for Space 7 to return.
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(WindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1"],
        "the rebuild is pending while the target Space is hidden"
    );
    let registered_before_display_change = standins.registered.borrow().len();

    // The display shrinks while the rebuild is pending, and the stand-in's own
    // Space read is missing on the tick the rebuild runs: no live fact either
    // verifies or dismisses the stand-in, so the pending entry survives the
    // layout pass that lays the proxy out at its new size.
    let mut resized = single_display_with_spaces(7, 8);
    resized.frame = Rect::new(0.0, 0.0, 500.0, 800.0);
    resized.visible_frame = Rect::new(0.0, 25.0, 500.0, 750.0);
    resized.current_space = Some(SpaceId(7));
    world.borrow_mut().displays = vec![resized];
    world.borrow_mut().space = SpaceId(7);
    world.borrow_mut().fail_spaces_for = Some(standin_window_number(WindowId(1)));
    host.on_system_event(SystemEvent::DisplaysChanged);
    host.on_tick();

    let presentations = standins.presentations.borrow();
    let (rebuilt_window, rebuilt_rect, _) = presentations
        .last()
        .expect("the pending rebuild presents the stand-in again");
    assert_eq!(*rebuilt_window, WindowId(1));
    assert_ne!(
        *rebuilt_rect, stale_rect,
        "the display change moved the proxy rect"
    );
    let registered = standins.registered.borrow();
    let registered_after = &registered[registered_before_display_change..];
    assert_eq!(
        registered_after.len(),
        2,
        "the layout pass and the rebuild each register one target"
    );
    let rebuilt_target = registered_after[1].1;
    assert_ne!(
        rebuilt_target, stale_target,
        "the rebuild must not reuse the target captured when the stand-in was dismissed"
    );
    assert_ne!(
        rebuilt_target.best_capture_size, stale_target.best_capture_size,
        "the old best capture size must not survive a display change"
    );
    assert_eq!(
        registered_after[0].1, rebuilt_target,
        "the rebuild registers the same projection the layout pass just applied"
    );
    let rect_aspect = rebuilt_rect.size.width / rebuilt_rect.size.height;
    assert!(
        (rebuilt_target.target_aspect_ratio - rect_aspect).abs() < 1e-9,
        "the target aspect ratio follows the presented rect: {rebuilt_target:?} vs {rebuilt_rect:?}"
    );
    let capture_aspect =
        rebuilt_target.best_capture_size.width / rebuilt_target.best_capture_size.height;
    assert!(
        (capture_aspect - rect_aspect).abs() < 1e-9,
        "the capture size keeps the presented rect's proportions: {rebuilt_target:?}"
    );
}

// ---------------------------------------------------------------------------
// stand-in rect convergence (standin-space/02)
// ---------------------------------------------------------------------------

/// The layout rect the proxy was first presented with. Rect convergence uses
/// this cached `interaction_rect`, never a live read of the real window.
fn expected_standin_rect(standins: &RecordingEngineStandIns) -> DomainRect {
    standins.presentations.borrow()[0].1
}

fn standin_rect_events(diagnostics: &TestDiagnostics) -> Vec<DiagnosticEvent> {
    diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message.starts_with("stand-in rect"))
        .cloned()
        .collect()
}

#[test]
fn a_rect_mismatch_rewrites_the_standin_frame_once_and_never_dismisses() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let expected = expected_standin_rect(&standins);
    // The platform clamped the stand-in beyond the layout tolerance.
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            expected.origin.x,
            expected.origin.y,
            expected.size.width + 40.0,
            expected.size.height + 40.0,
        ),
    );
    let writes_before = world.borrow().writes;
    let live_reads_before = world.borrow().live_read_ids.len();

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "the first mismatch rewrites the frame in place instead of dismissing"
    );
    let presentations = standins.presentations.borrow();
    assert_eq!(
        presentations.len(),
        2,
        "the first mismatch rewrites exactly one frame"
    );
    assert_eq!(
        presentations[1].1, expected,
        "the rewrite uses the cached layout rect"
    );
    assert_eq!(
        world.borrow().writes,
        writes_before,
        "rewriting a stand-in frame never writes a real window"
    );
    assert!(
        !world.borrow().live_read_ids[live_reads_before..]
            .contains(&standin_window_number(WindowId(1))),
        "the comparison reads Spool's own frame, not the real window's live frame"
    );
    assert_eq!(
        standins.frame_reads.borrow().as_slice(),
        &[WindowId(1)],
        "rect convergence reads the Spool-owned stand-in frame exactly once"
    );

    let rect_events = standin_rect_events(&diagnostics);
    assert_eq!(rect_events.len(), 1, "{rect_events:?}");
    assert_eq!(rect_events[0].level, spool_domain::DiagnosticLevel::Notice);
    assert_eq!(
        diagnostics.category(),
        spool_domain::DiagnosticCategory::StandinSpace
    );
}

#[test]
fn a_second_rect_mismatch_dismisses_and_rebuilds_from_the_cached_rect() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let expected = expected_standin_rect(&standins);
    let screenshot = WindowScreenshot {
        data: vec![7],
        pixel_width: 10,
        pixel_height: 5,
    };
    standins.content.borrow_mut().insert(
        WindowId(1),
        StandInContent::Snapshot(Some(screenshot.clone())),
    );
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            expected.origin.x + 30.0,
            expected.origin.y + 30.0,
            expected.size.width,
            expected.size.height,
        ),
    );

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "the first observation only rewrites"
    );

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1", "present:1"],
        "the second observation takes the dismiss-and-rebuild path"
    );
    let presentations = standins.presentations.borrow();
    assert_eq!(
        presentations.len(),
        3,
        "one rewrite, then one rebuild from the pending table"
    );
    let (rebuilt_window, rebuilt_rect, rebuilt_content) = presentations
        .last()
        .expect("the pending rebuild presents the stand-in again");
    assert_eq!(*rebuilt_window, WindowId(1));
    assert_eq!(
        *rebuilt_rect, expected,
        "the rebuild uses the cached interaction rect"
    );
    assert_eq!(
        *rebuilt_content,
        StandInContent::Snapshot(Some(screenshot)),
        "the rebuild keeps the content captured before dismiss"
    );

    let rect_events = standin_rect_events(&diagnostics);
    assert_eq!(
        rect_events
            .iter()
            .filter(|event| event.message.contains("rewrote"))
            .count(),
        1,
        "{rect_events:?}"
    );
    assert_eq!(
        rect_events
            .iter()
            .filter(|event| event.message.contains("dismissed"))
            .count(),
        1,
        "{rect_events:?}"
    );
}

#[test]
fn a_persistently_clamped_rect_abandons_after_three_failed_rebuilds() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let expected = expected_standin_rect(&standins);
    // AppKit rejects the frame on every rebuild: without the 3-strike bound
    // this would rewrite and destroy forever.
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            expected.origin.x,
            expected.origin.y,
            expected.size.width + 40.0,
            expected.size.height + 40.0,
        ),
    );

    for _ in 0..8 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    let errors = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| {
            event.level == spool_domain::DiagnosticLevel::Error
                && event.message == "stand-in Space rebuild abandoned"
        })
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(
        errors[0].fields.get("abandoned").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        errors[0].fields.get("rebuildCount").map(String::as_str),
        Some("3"),
        "three failed rebuilds end the round"
    );
    assert!(
        errors[0]
            .fields
            .get("reason")
            .is_some_and(|reason| reason.contains("frame")),
        "{errors:?}"
    );
    let rewrites = standin_rect_events(&diagnostics)
        .iter()
        .filter(|event| event.message.contains("rewrote"))
        .count();
    assert_eq!(
        rewrites, 4,
        "one rewrite per presented stand-in, including each rebuild"
    );

    // The abandoned placeholder is left alone from here on.
    let events_after_abandon = standins.events.borrow().clone();
    let presentations_after_abandon = standins.presentations.borrow().len();
    let reads_after_abandon = standins.frame_reads.borrow().len();
    for _ in 0..2 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }
    assert_eq!(standins.events.borrow().as_slice(), events_after_abandon);
    assert_eq!(
        standins.presentations.borrow().len(),
        presentations_after_abandon,
        "an abandoned placeholder is not rewritten or rebuilt"
    );
    assert_eq!(
        standins.frame_reads.borrow().len(),
        reads_after_abandon,
        "an abandoned placeholder is not compared again"
    );
}

#[test]
fn rects_differing_exactly_at_the_tolerance_boundary_stay_untouched() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    let expected = expected_standin_rect(&standins);
    // 1pt of origin drift and exactly 2pt on each size dimension is inside the
    // tolerances, so the stand-in counts as consistent.
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            expected.origin.x + 1.0,
            expected.origin.y - 1.0,
            expected.size.width + 2.0,
            expected.size.height - 2.0,
        ),
    );

    for _ in 0..2 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    assert_eq!(standins.events.borrow().as_slice(), &["present:1"]);
    assert_eq!(
        standins.presentations.borrow().len(),
        1,
        "a frame inside the tolerance never triggers a rewrite"
    );
    assert_eq!(
        standins.frame_reads.borrow().len(),
        2,
        "the comparison runs on every reconcile even when it finds nothing"
    );
    assert!(standin_rect_events(&diagnostics).is_empty());
}

// ---------------------------------------------------------------------------
// Activation Space invariant: command path (ticket space-activation/02)
// ---------------------------------------------------------------------------

#[test]
fn directional_focus_never_switches_to_the_target_space() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    // The engine still holds Window 2 in Space 7's chain; the live desktop is
    // the authority, and it reports Window 2 on Space 8.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(2), vec![SpaceId(8)]);
    world.borrow_mut().activated.clear();
    world.borrow_mut().activation_order.clear();
    let diagnostics_before = diagnostics.0.borrow().len();

    let _ = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    let activated = world.borrow().activated.clone();
    let switch_requests = world.borrow().space_switch_requests.clone();
    let order = world.borrow().activation_order.clone();
    assert!(
        activated.is_empty(),
        "directional navigation must not activate a window outside the Visible Space: {activated:?}"
    );
    assert!(
        switch_requests.is_empty(),
        "directional navigation never switches Spaces: {switch_requests:?}"
    );
    assert!(
        order.is_empty(),
        "neither a Space switch nor an activation happened: {order:?}"
    );
    assert_eq!(
        diagnostics.0.borrow()[diagnostics_before..]
            .iter()
            .filter(|event| event.message == "activation refused across a Space boundary")
            .count(),
        1,
        "the refusal is diagnosed once"
    );
}

#[test]
fn focus_command_in_the_visible_space_activates_without_switching() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().activated.clear();

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    assert!(matches!(
        result,
        EngineCommandResult::Focused {
            focused_window: Some(WindowId(2)),
            ..
        }
    ));
    assert_eq!(world.borrow().activated, vec![WindowId(2)]);
    assert!(
        world.borrow().space_switch_requests.is_empty(),
        "a window already in the Visible Space needs no switch"
    );
}

#[test]
fn focus_command_refuses_activation_when_the_live_space_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().fail_spaces_for = Some(WindowId(2));
    world.borrow_mut().activated.clear();
    let diagnostics_before = diagnostics.0.borrow().len();

    let result = host.execute(EngineCommand::Focus {
        command: FocusCommand::Right,
        floating_entry: None,
    });

    assert!(matches!(result, EngineCommandResult::Focused { .. }));
    assert!(
        world.borrow().activated.is_empty(),
        "an unreadable live Space membership fails closed"
    );
    assert!(world.borrow().space_switch_requests.is_empty());
    assert_eq!(
        diagnostics.0.borrow()[diagnostics_before..]
            .iter()
            .filter(|event| event.message == "activation refused across a Space boundary")
            .count(),
        1,
        "the unreadable membership is diagnosed once"
    );
}

// ---------------------------------------------------------------------------
// Focus adoption only follows Visible Spaces (space-activation/04)
// ---------------------------------------------------------------------------

/// A host where Space 7 is the only visible Space, but AX focus sits on
/// window 2, which the engine knows lives in the hidden Space 8.
fn host_with_ax_focus_in_a_hidden_space() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
) {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    // Both windows start in Space 7. Move window 2 into the known but hidden
    // Space 8 so the engine's tree for Space 8 owns it.
    host.engine.set_focused_window(Some(WindowId(2)));
    let moved =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);
    assert_eq!(moved, spool_domain::ContainerMoveOutcome::Moved);
    // AX focus now lands on the window that lives in the hidden Space.
    world.borrow_mut().focused_window = Some(WindowId(2));
    (host, world, diagnostics)
}

#[test]
fn ax_focus_in_an_invisible_space_keeps_the_visible_space_and_backdrop() {
    let (mut host, world, _) = host_with_ax_focus_in_a_hidden_space();
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .expect("Space 8 is known")
            .all_window_ids(),
        vec![WindowId(2)]
    );
    world.borrow_mut().backdrop.clear();
    world.borrow_mut().backdrop_spaces.clear();
    let focus_before = host.engine.focused_window_id();

    host.sync_windows();

    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(
        host.engine.focused_window_id(),
        focus_before,
        "focus ownership must not move to the invisible Space"
    );
    assert!(
        !world.borrow().backdrop_spaces.contains(&Some(SpaceId(8))),
        "the focus backdrop must never be presented on the invisible Space"
    );
}

#[test]
fn space_change_never_presents_surfaces_for_a_space_no_display_shows() {
    let (mut host, world, _) = host_with_ax_focus_in_a_hidden_space();
    // The user just left Space 7; `SpaceChanged` reaches the daemon before the
    // next reconcile adopts the new Space, so the engine still names the Space
    // it is leaving.
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));
    world.borrow_mut().backdrop.clear();
    world.borrow_mut().backdrop_spaces.clear();

    host.on_system_event(SystemEvent::SpaceChanged);

    let world = world.borrow();
    let presented_on_the_invisible_space = world
        .backdrop_spaces
        .iter()
        .zip(&world.backdrop)
        .filter(|(space, surfaces)| **space == Some(SpaceId(8)) && surfaces.is_some())
        .count();
    assert_eq!(
        presented_on_the_invisible_space, 0,
        "a per-Space window binds to the frontmost Space on first order-in; \
         Space 8 must not receive surfaces while Space 7 is the only visible Space: {:?}",
        world.backdrop_spaces
    );
    assert!(
        world
            .backdrop_spaces
            .iter()
            .zip(&world.backdrop)
            .any(|(space, surfaces)| *space == Some(SpaceId(8)) && surfaces.is_none()),
        "the stale Space must be cleared, not left holding its last surfaces: {:?}",
        world.backdrop_spaces
    );
}

#[test]
fn background_focus_in_an_invisible_space_cannot_move_the_current_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    // Window 2 tiles in Space 7, then moves to the known but hidden Space 8.
    host.engine.set_focused_window(Some(WindowId(2)));
    let moved =
        host.move_focused_container_to_space(spool_domain::SpaceTarget::Id(SpaceId(8)), false);
    assert_eq!(moved, spool_domain::ContainerMoveOutcome::Moved);
    // Space 7 keeps a different Focus Owner, so only the background fact could
    // drag the current Space to 8.
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().latest_focused = Some(WindowId(2));
    world.borrow_mut().snapshot_pending = true;
    world.borrow_mut().fail_focused_window = true;
    world.borrow_mut().backdrop.clear();
    world.borrow_mut().backdrop_spaces.clear();

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(0)));
    host.on_tick();

    assert_eq!(
        host.engine.current_space(),
        Some(SpaceId(7)),
        "a background focus fact in a hidden Space must not move the current Space"
    );
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "focus ownership must stay on the visible Space"
    );
    let world = world.borrow();
    let presented_on_the_invisible_space = world
        .backdrop_spaces
        .iter()
        .zip(&world.backdrop)
        .filter(|(space, surfaces)| **space == Some(SpaceId(8)) && surfaces.is_some())
        .count();
    assert_eq!(
        presented_on_the_invisible_space, 0,
        "the background path must not present a hidden Space's backdrop: {:?}",
        world.backdrop_spaces
    );
}

#[test]
fn ax_focus_in_a_visible_space_still_updates_focus_and_its_display() {
    let (mut host, world, _) = host_with_state();
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(2));

    host.sync_windows();

    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
    assert_eq!(host.engine.focused_window_id(), Some(WindowId(2)));
    assert_eq!(
        host.focus_display_id,
        Some(DisplayId("test".into())),
        "a visible-Space focus still records the display that shows it"
    );
}

/// Reconciling every Visible Space adopts them in `BTreeMap` order, so the
/// model ends on whichever Space it visited last. When the active display
/// cannot name its current Space, that traversal residue must not become the
/// answer: the pass falls back to the current Space from before the traversal
/// (ADR-0032 constraint 1's boundary — no derived state without a fact behind
/// it). The active Space reader answers with Space 8 here, so only that
/// fallback can produce Space 7.
#[test]
fn multi_display_sync_restores_the_space_the_pass_started_on_when_the_active_display_reports_none()
{
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays =
        displays_with_an_active_display_reporting_no_current_space(SpaceId(7), SpaceId(8));
    host.start();
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    world.borrow_mut().space = SpaceId(8);
    world.borrow_mut().backdrop.clear();
    world.borrow_mut().backdrop_spaces.clear();

    host.sync_windows();

    assert_eq!(
        host.engine.current_space(),
        Some(SpaceId(7)),
        "the Space from before the traversal is still Visible, so it must win \
         over both the last Space the traversal adopted and the active Space reader"
    );
    assert_eq!(
        world.borrow().backdrop_spaces.last(),
        Some(&Some(SpaceId(7))),
        "the backdrop must be presented on the restored Space, not the \
         traversal residue: {:?}",
        world.borrow().backdrop_spaces
    );
}

/// The active display's report is a live fact and outranks the current Space
/// from before the traversal, which is only a remembered position.
#[test]
fn multi_display_sync_prefers_the_active_display_space_over_the_starting_space() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    host.start();
    // The model sits on Space 8 while the active display shows Space 7.
    host.engine.ensure_space(SpaceId(8));
    host.engine.switch_space(SpaceId(8));

    host.sync_windows();

    assert_eq!(
        host.engine.current_space(),
        Some(SpaceId(7)),
        "the active display's current Space outranks the starting Space"
    );
}

/// When the starting Space is no longer Visible it is not a usable fallback;
/// the dedicated active-Space reader answers instead. It reports Space 10,
/// which is neither the starting Space nor the traversal residue.
#[test]
fn multi_display_sync_falls_back_to_the_active_space_reader_when_the_starting_space_is_gone() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays =
        displays_where_only_one_space_is_visible_and_the_active_display_reports_none(SpaceId(8));
    host.start();
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    world.borrow_mut().space = SpaceId(10);

    host.sync_windows();

    assert_eq!(
        host.engine.current_space(),
        Some(SpaceId(10)),
        "a starting Space that is no longer Visible hands the decision to the \
         active Space reader"
    );
}

/// With every source exhausted the pass leaves the model where it is and the
/// reader's own diagnostic records the failure instead of silently keeping the
/// traversal residue (ADR-0032 constraint 3).
#[test]
fn multi_display_sync_diagnoses_a_restore_with_no_readable_space() {
    let (mut host, world, diagnostics) = host_with_state();
    world.borrow_mut().displays =
        displays_where_only_one_space_is_visible_and_the_active_display_reports_none(SpaceId(8));
    host.start();
    host.engine.ensure_space(SpaceId(7));
    host.engine.switch_space(SpaceId(7));
    world.borrow_mut().fail_active_space = true;
    diagnostics.0.borrow_mut().clear();

    host.sync_windows();

    assert_eq!(
        host.engine.current_space(),
        Some(SpaceId(8)),
        "no readable Space to restore leaves the model untouched"
    );
    assert_eq!(
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "active Space unreadable")
            .count(),
        1,
        "the failed restore is diagnosed exactly once: {:?}",
        diagnostics.0.borrow()
    );
}

#[test]
fn repeated_ax_focus_in_the_same_invisible_space_is_diagnosed_once() {
    let (mut host, _world, diagnostics) = host_with_ax_focus_in_a_hidden_space();
    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == INVISIBLE_AX_FOCUS_MESSAGE)
            .count()
    };

    host.sync_windows();
    assert_eq!(count(&diagnostics), 1, "the invisible focus is diagnosed");

    host.sync_windows();
    assert_eq!(
        count(&diagnostics),
        1,
        "the same (focused_space, current_space) pair is diagnosed only once"
    );
}

/// macOS 27 cannot answer `AXMinSize` / `AXMaxSize`, so every layout pass
/// would otherwise re-learn the same missing source. The platform adapter
/// probes once; the engine records that conclusion once, not once per
/// reconcile.
#[test]
fn a_missing_accessibility_size_limit_source_is_diagnosed_once() {
    let (mut host, world, diagnostics) = host_with_ax_focus_in_a_hidden_space();
    world.borrow_mut().window_limits_availability =
        spool_domain::WindowLimitsAvailability::WindowServerOnly;
    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == WINDOW_LIMITS_UNAVAILABLE_MESSAGE)
            .count()
    };

    host.sync_windows();
    assert_eq!(count(&diagnostics), 1, "the missing AX source is diagnosed");

    host.sync_windows();
    assert_eq!(
        count(&diagnostics),
        1,
        "later reconciles must not repeat the one-time capability line"
    );
}

/// A fake adapter that has not probed must not claim a source, and a host
/// where Accessibility does answer keeps the diagnostic off.
#[test]
fn an_unprobed_or_answering_accessibility_source_is_not_diagnosed() {
    let (mut host, world, diagnostics) = host_with_ax_focus_in_a_hidden_space();
    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == WINDOW_LIMITS_UNAVAILABLE_MESSAGE)
            .count()
    };

    world.borrow_mut().window_limits_availability = spool_domain::WindowLimitsAvailability::Unknown;
    host.sync_windows();
    assert_eq!(
        count(&diagnostics),
        0,
        "an unprobed source is not a finding"
    );

    world.borrow_mut().window_limits_availability =
        spool_domain::WindowLimitsAvailability::Accessibility;
    host.sync_windows();
    assert_eq!(
        count(&diagnostics),
        0,
        "an answering Accessibility source leaves the WindowServer as the secondary source"
    );
}

// ---------------------------------------------------------------------------
// Stand-in controls (ticket 01)
// ---------------------------------------------------------------------------

fn all_controls_enabled() -> StandInControlCapabilities {
    StandInControlCapabilities {
        close: spool_domain::ControlAvailability::available(),
        minimize: spool_domain::ControlAvailability::available(),
        fullscreen: spool_domain::ControlAvailability::available(),
        is_full_screen: false,
    }
}

/// A host with one presented stand-in at `(0, 0, 400, 300)`, a single display,
/// and injected capabilities. The pointer starts outside everything.
fn host_with_control_standin(
    config: LayoutConfig,
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingEngineStandIns,
    TestDiagnostics,
) {
    let standins = RecordingEngineStandIns::default();
    let mut observer = standins.clone();
    let (host, world, diagnostics) = host_with_state_and_config(
        config,
        Box::new(standins),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    observer.present(
        WindowId(1),
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        StandInContent::Snapshot(None),
    );
    prepare_control_world(&world);
    (host, world, observer, diagnostics)
}

/// The display, z-order and capability facts a control hover needs. Shared by
/// the recording stand-ins and by the production wrapper wired below.
fn prepare_control_world(world: &Rc<RefCell<TestWorld>>) {
    let mut world = world.borrow_mut();
    world.displays = vec![DisplayInfo {
        id: DisplayId("test-display".into()),
        frame: DomainRect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: DomainRect::new(0.0, 0.0, 1000.0, 800.0),
        menu_bar_height: 0.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(7)),
        name: "Test Display".into(),
        is_active: true,
    }];
    world.hit_test_order = vec![hit_test_window(
        standin_window_number(WindowId(1)),
        WindowLayer::Normal,
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        true,
    )];
    world
        .control_capabilities
        .insert(WindowId(1), all_controls_enabled());
}

fn control_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingEngineStandIns,
    TestDiagnostics,
) {
    host_with_control_standin(LayoutConfig::default())
}

fn control_diagnostic_count(diagnostics: &TestDiagnostics) -> usize {
    diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "standin control action")
        .count()
}

/// The platform-side presenter recorder. It stands in for
/// `SystemStandInPresenter`, so a call recorded here is the last hop before
/// AppKit draws.
#[derive(Clone, Default)]
struct RecordingPlatformPresenter {
    visibility: Rc<RefCell<Vec<(WindowId, bool)>>>,
    presentations: Rc<RefCell<Vec<(WindowId, StandInControlsPresentation)>>>,
}

impl StandInPresenter for RecordingPlatformPresenter {
    fn present(&mut self, _stand_in: StandIn, _rect: DomainRect, _content: StandInContent) {}

    fn dismiss(&mut self, _stand_in: StandIn) {}

    fn stand_in_window_number(&self, stand_in: StandIn) -> Option<WindowId> {
        Some(standin_window_number(stand_in))
    }

    fn set_controls_visible(&mut self, stand_in: StandIn, visible: bool) {
        self.visibility.borrow_mut().push((stand_in, visible));
    }

    fn present_controls(&mut self, stand_in: StandIn, controls: StandInControlsPresentation) {
        self.presentations.borrow_mut().push((stand_in, controls));
    }
}

struct NoopSnapshotRuntime;

impl SnapshotRuntime for NoopSnapshotRuntime {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn register(&self, _window_id: WindowId, _generation: u64, _target: SnapshotTarget) {}
    fn unregister(&self, _window_id: WindowId) {}
    fn resize_completed(
        &self,
        _window_id: WindowId,
        _generation: u64,
        _completion: ResizeCompletion,
    ) {
    }
    fn drain_events(&self) -> Vec<SnapshotWorkerEvent> {
        Vec::new()
    }
}

/// Snapshot worker stand-in for the full control → grace → resize chain: tests
/// queue the events the real worker would emit and read back how the engine
/// loop answered them.
#[derive(Default)]
struct RecordingSnapshotRuntime {
    events: RefCell<Vec<SnapshotWorkerEvent>>,
    registrations: RefCell<Vec<(WindowId, u64)>>,
    completions: RefCell<Vec<(WindowId, u64, ResizeCompletion)>>,
}

impl RecordingSnapshotRuntime {
    fn last_generation(&self, window_id: WindowId) -> Option<u64> {
        self.registrations
            .borrow()
            .iter()
            .rev()
            .find_map(|(window, generation)| (*window == window_id).then_some(*generation))
    }

    fn queue_resize_request(&self, window_id: WindowId, generation: u64, frame: DomainRect) {
        self.events
            .borrow_mut()
            .push(SnapshotWorkerEvent::ResizeRequest {
                window_id,
                generation,
                frame,
            });
    }
}

impl SnapshotRuntime for Rc<RefCell<RecordingSnapshotRuntime>> {
    fn start(&mut self) {}
    fn stop(&mut self) {}
    fn register(&self, window_id: WindowId, generation: u64, _target: SnapshotTarget) {
        self.borrow()
            .registrations
            .borrow_mut()
            .push((window_id, generation));
    }
    fn unregister(&self, _window_id: WindowId) {}
    fn resize_completed(&self, window_id: WindowId, generation: u64, completion: ResizeCompletion) {
        self.borrow()
            .completions
            .borrow_mut()
            .push((window_id, generation, completion));
    }
    fn drain_events(&self) -> Vec<SnapshotWorkerEvent> {
        std::mem::take(&mut *self.borrow().events.borrow_mut())
    }
}

/// The writer `ManagedStandIns` uses to park a real window before capture. The
/// engine's own `TestWriter` sits behind a separate path, so anything recorded
/// here is exactly the resize the snapshot worker asked for.
#[derive(Clone, Default)]
struct RecordingParkWriter {
    parks: Rc<RefCell<Vec<(WindowId, DomainRect)>>>,
}

impl WindowWriting for RecordingParkWriter {
    fn place(
        &self,
        window_id: WindowId,
        frame: DomainRect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
        self.parks.borrow_mut().push((window_id, frame));
        Ok(())
    }

    fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }
}

struct NoopWriter;

impl WindowWriting for NoopWriter {
    fn place(
        &self,
        _window_id: WindowId,
        _frame: DomainRect,
        _clamping: bool,
    ) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }
}

/// The engine only ever holds `Box<dyn EngineStandIns>`, and production puts
/// `ManagedStandIns` there. A recording `EngineStandIns` bypasses that wrapper,
/// so hover can look correct in tests while the platform never hears about it.
/// This test drives the real wrapper and asserts the platform-side presenter
/// records the fade and the hover/pressed presentation.
#[test]
fn hover_reaches_the_platform_presenter_through_the_production_standin_wrapper() {
    let platform = RecordingPlatformPresenter::default();
    let visibility = platform.visibility.clone();
    let presentations = platform.presentations.clone();
    let mut managed = ManagedStandIns::new(
        Box::new(platform),
        Box::new(NoopSnapshotRuntime),
        Box::new(NoopWriter),
        Box::new(ScriptedDesktop::default()),
        Box::new(ScriptedDesktop::default()),
        Box::new(TestDiagnostics::default()),
    );
    managed.present(
        WindowId(1),
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        StandInContent::Snapshot(None),
    );
    let (mut host, world, _diagnostics) = host_with_state_and_config(
        LayoutConfig::default(),
        Box::new(managed),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    prepare_control_world(&world);

    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert_eq!(
        visibility.borrow().last().copied(),
        Some((WindowId(1), true)),
        "the wrapper must forward the fade-in, not fall into the trait default"
    );
    let presentation = presentations
        .borrow()
        .last()
        .cloned()
        .expect("hover presents the controls to the platform");
    assert_eq!(presentation.0, WindowId(1));
    assert_eq!(presentation.1.hovered, Some(StandInControl::Close));

    host.update_standin_control_hover(Point::new(700.0, 700.0));
    assert_eq!(
        visibility.borrow().last().copied(),
        Some((WindowId(1), false)),
        "leaving the stand-in must reach the platform and hide the cluster"
    );
}

/// The control button opens a grace period that owns its window's frame. A
/// snapshot resize that lands inside it must come back as `Deferred` (not as a
/// written ratio), and the same stand-in must get its resize written once the
/// grace period is over.
#[test]
fn a_resize_deferred_by_a_control_action_grace_is_written_once_the_grace_ends() {
    let runtime = Rc::new(RefCell::new(RecordingSnapshotRuntime::default()));
    let writer = RecordingParkWriter::default();
    let parks = writer.parks.clone();
    let mut managed = ManagedStandIns::new(
        Box::new(RecordingPlatformPresenter::default()),
        Box::new(runtime.clone()),
        Box::new(writer),
        Box::new(ScriptedDesktop::default()),
        Box::new(ScriptedDesktop::default()),
        Box::new(TestDiagnostics::default()),
    );
    managed.present(
        WindowId(1),
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        StandInContent::Snapshot(None),
    );
    managed.register_snapshot(
        WindowId(1),
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: spool_domain::Size::new(800.0, 400.0),
        },
    );
    let (mut host, world, _diagnostics) = host_with_state_and_config(
        LayoutConfig::default(),
        Box::new(managed),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    prepare_control_world(&world);
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));
    assert!(
        host.controls_are_pending_for(WindowId(1)),
        "the minimize action owns the window until a fact or the timeout ends it"
    );

    host.set_standin_control_grace_deadline(WindowId(1), Instant::now() + Duration::from_secs(60));
    let frame = DomainRect::new(1919.0, 1079.0, 800.0, 400.0);
    let generation = runtime
        .borrow()
        .last_generation(WindowId(1))
        .expect("the stand-in has a registered snapshot target");
    runtime
        .borrow()
        .queue_resize_request(WindowId(1), generation, frame);

    // The two engine-loop boundary steps, without the unrelated reconcile: this
    // fixture's window is not a layout Snapshot Proxy, so a full sync would
    // dismiss the stand-in for reasons outside this ticket.
    host.expire_standin_control_actions();
    host.standins.drain_events();

    assert_eq!(
        runtime.borrow().completions.borrow().as_slice(),
        &[(WindowId(1), generation, ResizeCompletion::Deferred)],
        "a resize skipped by the grace period is never reported as written"
    );
    assert!(
        parks.borrow().is_empty(),
        "the grace period keeps the real window's frame untouched"
    );

    host.set_standin_control_grace_deadline(WindowId(1), Instant::now());
    // Drain the same two boundary steps `on_tick` runs, without the unrelated
    // reconcile: this fixture's window is not a layout Snapshot Proxy, so a
    // full sync would dismiss the stand-in for reasons outside this ticket.
    host.expire_standin_control_actions();
    assert!(
        !host.controls_are_pending_for(WindowId(1)),
        "the grace expires when no fact confirmed the action"
    );
    host.standins.drain_events();

    // The worker's next refresh asks again once the grace is over; the retry
    // itself is covered in `snapshot_worker`, here the engine must write it.
    let generation = runtime
        .borrow()
        .last_generation(WindowId(1))
        .expect("the stand-in still has its snapshot target");
    runtime
        .borrow()
        .queue_resize_request(WindowId(1), generation, frame);
    host.standins.drain_events();

    assert_eq!(
        parks.borrow().as_slice(),
        &[(WindowId(1), frame)],
        "after the grace the same stand-in's resize reaches the platform writer"
    );
    assert_eq!(
        runtime.borrow().completions.borrow().last(),
        Some(&(WindowId(1), generation, ResizeCompletion::Completed))
    );
}

#[test]
fn hovering_a_standin_reveals_the_cluster_and_leaving_hides_it() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();

    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true))
    );
    let presentation = standins
        .control_presentations
        .borrow()
        .last()
        .cloned()
        .expect("hover presents the controls");
    assert_eq!(presentation.0, WindowId(1));
    assert_eq!(
        presentation.1.controls,
        vec![
            StandInControlState {
                control: StandInControl::Close,
                enabled: true,
            },
            StandInControlState {
                control: StandInControl::Minimize,
                enabled: true,
            },
            StandInControlState {
                control: StandInControl::Fullscreen,
                enabled: true,
            },
        ],
        "all three wired controls draw enabled when the window supports them"
    );
    assert_eq!(presentation.1.hovered, Some(StandInControl::Close));

    host.update_standin_control_hover(Point::new(700.0, 700.0));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
}

#[test]
fn a_space_return_reuses_the_known_capabilities_instead_of_drawing_a_dead_cluster() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();

    // Leaving and returning to the Space hides the cluster. The real window's
    // capabilities did not change with the Space, so the engine must not throw
    // away what it already read.
    host.on_system_event(SystemEvent::SpaceChanged);

    // The pointer reaches the re-presented stand-in before the next reconcile
    // boundary can read Accessibility again.
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    let presentation = standins
        .control_presentations
        .borrow()
        .last()
        .cloned()
        .expect("the hovered cluster is presented");
    assert_eq!(presentation.0, WindowId(1));
    assert!(
        presentation.1.controls.iter().all(|state| state.enabled),
        "a stand-in whose capabilities were already read keeps its live cluster, got {:?}",
        presentation.1.controls
    );
}

#[test]
fn a_window_fact_keeps_the_last_known_cluster_until_the_next_read() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    // The window moved, so what was read for it is stale. The cluster keeps
    // drawing the last known state until the next boundary confirms it.
    host.on_window_fact(WindowFactChange::Moved(WindowId(1)));
    host.update_standin_control_hover(Point::new(700.0, 700.0));
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    let presentation = standins
        .control_presentations
        .borrow()
        .last()
        .cloned()
        .expect("re-entering the stand-in presents the cluster");
    assert!(
        presentation.1.controls.iter().all(|state| state.enabled),
        "a stale entry is confirmed by the next reconcile, not drawn dead meanwhile: {:?}",
        presentation.1.controls
    );
}

#[test]
fn a_cluster_with_no_capability_read_yet_is_never_drawn_dead() {
    let (mut host, _world, standins, _diagnostics) = control_host();

    // No capability read has landed for this window yet.
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(
        standins
            .control_presentations
            .borrow()
            .iter()
            .all(|(_, presentation)| presentation.controls.iter().all(|state| state.enabled)),
        "the cluster must wait for its capability read instead of drawing a row of dead buttons: {:?}",
        standins.control_presentations.borrow()
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false)),
        "nothing is revealed until the window's capabilities are known"
    );
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(spool_domain::DirtyReason::StandinCapabilityPending)),
        "the hover asks the next reconcile boundary to take the read"
    );

    // The read lands and the same hover now reveals a live cluster.
    host.refresh_standin_control_capabilities();
    let presentation = standins
        .control_presentations
        .borrow()
        .last()
        .cloned()
        .expect("the read presents the cluster");
    assert!(presentation.1.controls.iter().all(|state| state.enabled));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true))
    );
}

#[test]
fn hover_reveals_the_cluster_without_waiting_for_a_window_snapshot_generation() {
    let (mut host, world, standins, _diagnostics) = control_host();

    // The hovered stand-in has no capability read yet. The reconcile pass that
    // would take it is gated on a fresh AX snapshot generation, which is still
    // being captured; hovering must not wait for that capture to reveal the
    // cluster the user is already pointing at.
    world.borrow_mut().snapshot_pending = true;

    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false)),
        "nothing is revealed before the window's capabilities are known"
    );

    host.on_tick();

    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true)),
        "the hovered window takes its capability read at the engine-loop boundary, \
         so the reveal no longer waits for a snapshot-gated reconcile"
    );
    assert_eq!(
        world.borrow().control_capability_reads,
        1,
        "only the hovered stand-in is read on the pointer-driven boundary"
    );
}

#[test]
fn a_rebuilt_standin_reuses_the_capabilities_already_read_for_its_window() {
    let standins = RecordingEngineStandIns::default();
    let mut world = proxied_window_world(SpaceId(7));
    world
        .control_capabilities
        .insert(WindowId(1), all_controls_enabled());
    let (mut host, _world, _diagnostics) = host_with_standin_space_probe(world, standins.clone());

    host.start();
    host.refresh_standin_control_capabilities();
    let rect = *standins
        .rects
        .borrow()
        .get(&WindowId(1))
        .expect("the proxied window starts covered");
    let point = Point::new(rect.origin.x + 10.0, rect.origin.y + 10.0);
    host.update_standin_control_hover(point);
    assert!(
        standins
            .control_presentations
            .borrow()
            .last()
            .is_some_and(|(_, presentation)| presentation
                .controls
                .iter()
                .all(|state| state.enabled))
    );

    // The presented frame drifts from the remembered layout rect: the first
    // reconcile rewrites it, the second destroys and re-presents the stand-in.
    standins.frames.borrow_mut().insert(
        WindowId(1),
        DomainRect::new(
            rect.origin.x + 40.0,
            rect.origin.y,
            rect.size.width,
            rect.size.height,
        ),
    );
    host.sync_windows();
    let presentations_before_rebuild = standins.control_presentations.borrow().len();
    host.sync_windows();

    assert!(
        standins
            .events
            .borrow()
            .iter()
            .any(|event| event == "dismiss:1"),
        "the drifted stand-in is destroyed and re-presented: {:?}",
        standins.events.borrow()
    );
    let presentations = standins.control_presentations.borrow();
    assert!(
        presentations.len() > presentations_before_rebuild,
        "the re-presented stand-in re-pushes its cluster instead of leaving the new platform window blank"
    );
    let (window, presentation) = presentations.last().expect("a post-rebuild presentation");
    assert_eq!(*window, WindowId(1));
    assert!(
        presentation.controls.iter().all(|state| state.enabled),
        "the rebuild keeps the capabilities the engine already read, got {:?}",
        presentation.controls
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true)),
        "the pointer never left, so the rebuilt cluster stays revealed"
    );
}

#[test]
fn hovering_outside_the_pointer_space_keeps_the_cluster_hidden() {
    let (mut host, world, standins, _diagnostics) = control_host();
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    host.refresh_standin_control_capabilities();

    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(
        standins.control_visibility.borrow().is_empty()
            || standins
                .control_visibility
                .borrow()
                .iter()
                .all(|(_, visible)| !visible),
        "a stand-in in another Space must not reveal controls"
    );
}

#[test]
fn a_hidden_standin_click_never_starts_a_control_press() {
    let (mut host, _world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();

    // No hover yet: the cluster is not visible, so this is an ordinary click.
    assert!(!host.begin_standin_control_press(Point::new(10.0, 10.0)));
}

#[test]
fn clicking_the_red_light_dispatches_close_once_after_revealing_the_window() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(world.borrow().closed, vec![WindowId(1)]);
    assert_eq!(
        world.borrow().interactive_writes,
        1,
        "reveal-first places the real window"
    );
    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false)),
        "the cluster hides as soon as the action is dispatched"
    );
}

#[test]
fn dragging_off_the_button_cancels_the_press() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.update_standin_control_drag(Point::new(300.0, 200.0)));
    assert!(
        !host.finish_standin_control_press(Point::new(300.0, 200.0)),
        "the drag already consumed the press, so MouseUp has nothing to dispatch"
    );

    assert!(
        world.borrow().closed.is_empty(),
        "a drag out of the button cancels the action"
    );
    assert_eq!(world.borrow().interactive_writes, 0);
}

#[test]
fn the_z_order_guard_refuses_a_click_covered_by_another_window() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        // The covering window lives in the pointer's Visible Space, so it really
        // is in front of the stand-in on the Space the user is looking at.
        world.spaces.insert(WindowId(999), vec![SpaceId(7)]);
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(999),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert!(
        world.borrow().closed.is_empty(),
        "the stand-in is not topmost, so the click belongs to the window above it"
    );
    assert_eq!(world.borrow().interactive_writes, 0);
}

#[test]
fn the_z_order_guard_never_waits_for_an_ax_snapshot() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        // The AX inventory is invalidated for good, which is the state a press
        // almost always finds: the window writes and Space events before it
        // keep retiring the snapshot generation.
        world.fail_windows = true;
        world.fail_windows_until_snapshot_ensured = true;
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "the WindowServer order is readable, so the click dispatches"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        0,
        "the guard never waits for a fresh AX generation"
    );
}

#[test]
fn the_z_order_guard_ignores_spools_click_through_overlay() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        // The Floating interaction overlay covers the whole display at a higher
        // level than the stand-in, but its private WindowServer event shape
        // makes every pixel outside a handle click-through, so it cannot own
        // this press.
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(500),
                WindowLayer::Floating,
                DomainRect::new(0.0, 0.0, 1000.0, 800.0),
                true,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(world.borrow().closed, vec![WindowId(1)]);
}

#[test]
fn a_window_in_front_that_does_not_cover_the_pointer_never_masks() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        let stand_in = world.hit_test_order[0].clone();
        world.hit_test_order = vec![
            // In front of the stand-in in the WindowServer order, but nowhere
            // near the control the press lands on.
            hit_test_window(
                WindowId(999),
                WindowLayer::Normal,
                DomainRect::new(500.0, 400.0, 200.0, 100.0),
                false,
            ),
            stand_in,
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a window in front of the stand-in cannot own a press outside its own bounds"
    );
}

#[test]
fn a_lower_layer_window_listed_before_the_stand_in_does_not_mask() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        let stand_in = world.hit_test_order[0].clone();
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(999),
                WindowLayer::Other(-1),
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
            stand_in,
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a lower WindowServer level is below the stand-in whatever the list order"
    );
}

#[test]
fn a_window_behind_the_stand_in_does_not_mask_it() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        let stand_in = world.hit_test_order[0].clone();
        world.hit_test_order = vec![
            stand_in,
            hit_test_window(
                WindowId(999),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a window behind the stand-in owns no part of this press"
    );
}

#[test]
fn a_higher_layer_window_masks_the_stand_in_whatever_the_enumeration_order() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        world.spaces.insert(WindowId(999), vec![SpaceId(7)]);
        let stand_in = world.hit_test_order[0].clone();
        world.hit_test_order = vec![
            stand_in,
            hit_test_window(
                WindowId(999),
                WindowLayer::Floating,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert!(
        world.borrow().closed.is_empty(),
        "the WindowServer level dominates stacking, so a floating window above masks"
    );
}

#[test]
fn a_fully_transparent_window_does_not_mask_the_stand_in() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        let mut helper = hit_test_window(
            WindowId(999),
            WindowLayer::Normal,
            DomainRect::new(0.0, 0.0, 400.0, 300.0),
            false,
        );
        // Invisible helper windows are present in the list but the WindowServer
        // skips them when it hit tests.
        helper.snapshot = Some(WindowSnapshot {
            alpha: 0.0,
            sharing_state: 0,
            raw_layer: 0,
        });
        world.hit_test_order.insert(0, helper);
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(world.borrow().closed, vec![WindowId(1)]);
}

#[test]
fn the_z_order_guard_refuses_a_click_covered_by_another_stand_in() {
    let (mut host, world, mut standins, _diagnostics) = control_host();
    standins.present(
        WindowId(2),
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        StandInContent::Snapshot(None),
    );
    {
        let mut world = world.borrow_mut();
        world
            .spaces
            .insert(standin_window_number(WindowId(2)), vec![SpaceId(7)]);
        world.hit_test_order = vec![
            hit_test_window(
                standin_window_number(WindowId(2)),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                true,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert!(
        world.borrow().closed.is_empty(),
        "another presented stand-in is a Spool window that owns presses, so it masks"
    );
}

#[test]
fn an_own_process_window_that_is_not_a_stand_in_never_masks() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(500),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                true,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a Spool drawing window without a presented stand-in cannot own the press"
    );
}

#[test]
fn an_unreadable_window_order_fails_open_and_is_diagnosed_once() {
    let (mut host, world, _standins, diagnostics) = control_host();
    world.borrow_mut().fail_hit_test_order = true;
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));
    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "an unreadable order must not refuse a control the user pressed"
    );

    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "stand-in control z-order unreadable")
            .count()
    };
    assert_eq!(
        count(&diagnostics),
        1,
        "the fail-open decision is diagnosed"
    );

    // The grace period of the first action ends before the next press, and the
    // same window is not diagnosed a second time.
    host.expire_standin_control_actions();
    host.update_standin_control_hover(Point::new(10.0, 11.0));
    assert!(host.begin_standin_control_press(Point::new(10.0, 11.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 11.0)));
    assert_eq!(
        count(&diagnostics),
        1,
        "the same window is diagnosed once, not on every press"
    );
}

/// The WindowServer on-screen list is not Space-scoped: it also contains
/// windows that belong to other Spaces at their own stacking positions. A
/// window that covers the pointer from another Space cannot own this press, so
/// it must never mask the stand-in.
#[test]
fn a_window_in_another_space_never_masks_the_stand_in() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        // In front of the stand-in and covering the pointer, but pinned to a
        // Space the user is not looking at.
        world.spaces.insert(WindowId(999), vec![SpaceId(8)]);
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(999),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a window on a different Space owns no part of this press"
    );
}

/// An unreadable Space membership is not evidence that a candidate covers the
/// pointer on the visible Space. Fail open, like an unreadable window order,
/// and diagnose once per candidate window instead of on every press.
#[test]
fn an_unreadable_candidate_space_fails_open_and_is_diagnosed_once() {
    let (mut host, world, _standins, diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        world.fail_spaces_for = Some(WindowId(999));
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(999),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));
    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "an unreadable candidate Space must not refuse a control the user pressed"
    );

    let count = |diagnostics: &TestDiagnostics| {
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "stand-in control z-order Space unreadable")
            .count()
    };
    assert_eq!(count(&diagnostics), 1, "the fail-open is diagnosed");

    host.expire_standin_control_actions();
    host.update_standin_control_hover(Point::new(10.0, 11.0));
    assert!(host.begin_standin_control_press(Point::new(10.0, 11.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 11.0)));
    assert_eq!(
        count(&diagnostics),
        1,
        "the same candidate is diagnosed once, not on every press"
    );
}

#[test]
fn a_disabled_or_missing_close_button_never_dispatches_close() {
    for availability in [
        spool_domain::ControlAvailability::disabled(),
        spool_domain::ControlAvailability::missing(),
    ] {
        let (mut host, world, _standins, _diagnostics) = control_host();
        world.borrow_mut().control_capabilities.insert(
            WindowId(1),
            StandInControlCapabilities {
                close: availability,
                ..all_controls_enabled()
            },
        );
        host.refresh_standin_control_capabilities();
        host.update_standin_control_hover(Point::new(10.0, 10.0));

        let started = host.begin_standin_control_press(Point::new(10.0, 10.0));
        if availability.available {
            assert!(!started, "a disabled close button must not intercept");
        } else {
            // A hidden button leaves no gap: the now-leftmost minimize button
            // owns the first hit rect.
            assert!(
                started,
                "the missing close slot belongs to the next control"
            );
            assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));
        }
        assert!(
            world.borrow().closed.is_empty(),
            "{availability:?}: the close action never dispatches"
        );
    }
}

#[test]
fn capability_probing_is_bounded_and_never_runs_on_the_pointer_path() {
    let (mut host, world, mut standins, _diagnostics) = control_host();
    for window in [WindowId(2), WindowId(3)] {
        standins.present(
            window,
            DomainRect::new(500.0, 0.0, 400.0, 300.0),
            StandInContent::Snapshot(None),
        );
        world
            .borrow_mut()
            .control_capabilities
            .insert(window, all_controls_enabled());
    }

    host.refresh_standin_control_capabilities();
    assert!(
        world.borrow().control_capability_reads <= 2,
        "at most two capabilities per reconcile, got {}",
        world.borrow().control_capability_reads
    );

    let reads_before = world.borrow().control_capability_reads;
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    let _ = host.begin_standin_control_press(Point::new(10.0, 10.0));
    let _ = host.update_standin_control_drag(Point::new(11.0, 10.0));
    let _ = host.finish_standin_control_press(Point::new(11.0, 10.0));
    assert_eq!(
        world.borrow().control_capability_reads,
        reads_before,
        "pointer paths must never read Accessibility"
    );
}

#[test]
fn the_vanished_fact_clears_the_grace_period() {
    let (mut host, _world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.controls_are_pending_for(WindowId(1)));

    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));

    assert!(
        !host.controls_are_pending_for(WindowId(1)),
        "the confirming fact ends the grace period without waiting for the timeout"
    );
}

#[test]
fn an_unconfirmed_action_clears_on_timeout_and_is_diagnosed() {
    let (mut host, _world, _standins, diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.controls_are_pending_for(WindowId(1)));

    host.expire_standin_control_actions();

    assert!(!host.controls_are_pending_for(WindowId(1)));
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "standin control action"
                && event.fields.get("action").map(String::as_str) == Some("grace-expired")),
        "the timeout is diagnosed instead of silently dropping the action"
    );
    assert!(control_diagnostic_count(&diagnostics) >= 2);
}

#[test]
fn a_click_on_a_hidden_cluster_focuses_the_real_window() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::default(),
        origin: PointerOrigin::Local,
        point: Point::new(10.0, 10.0),
    });

    assert!(
        world.borrow().closed.is_empty(),
        "a click with no prior hover is not a control press"
    );
    assert_eq!(
        world.borrow().activated,
        vec![WindowId(1)],
        "it falls through to the existing stand-in focus path"
    );
}

#[test]
fn the_reveal_starts_centred_on_the_standin_when_the_capture_size_is_known() {
    let (mut host, world, mut standins, _diagnostics) = control_host();
    standins.register_snapshot(
        WindowId(1),
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: spool_domain::Size::new(800.0, 400.0),
        },
    );
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(
        world.borrow().frames.get(&WindowId(1)).copied(),
        Some(DomainRect::new(-200.0, -50.0, 800.0, 400.0)),
        "the 800x400 capture is centred on the 400x300 stand-in"
    );
}

#[test]
fn a_closed_window_dismisses_its_standin() {
    let (mut host, world, standins, _diagnostics) = control_host();
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(800.0),
            min_height: Some(600.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.sync_windows();
    assert!(standins.presented.borrow().contains_key(&WindowId(1)));

    world
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(1));
    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.sync_windows();

    assert!(
        !standins.presented.borrow().contains_key(&WindowId(1)),
        "membership reconcile dismisses the cover after the close landed"
    );
}

#[test]
fn disabling_the_feature_restores_the_plain_standin() {
    let config = LayoutConfig {
        standin_controls: spool_domain::StandInControlsConfig {
            enabled: false,
            blur: true,
        },
        ..LayoutConfig::default()
    };
    let (mut host, world, standins, _diagnostics) = host_with_control_standin(config);

    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert_eq!(
        world.borrow().control_capability_reads,
        0,
        "disabled controls do not probe Accessibility"
    );
    assert!(standins.control_visibility.borrow().is_empty());
    assert!(standins.control_presentations.borrow().is_empty());
}

#[test]
fn losing_the_pointer_space_hides_a_visible_cluster() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true))
    );

    // A Space switch clears hover immediately; the next pointer move over the
    // now-invisible Space keeps it hidden.
    host.on_system_event(SystemEvent::SpaceChanged);
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    host.update_standin_control_hover(Point::new(10.0, 10.0));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
}

// ---------------------------------------------------------------------------
// Stand-in controls (ticket 02: the minimize control minimizes the real window)
// ---------------------------------------------------------------------------

/// Centre of the minimize control, derived from the same layout the engine
/// hit-tests so a presentation-spec change cannot aim the test at a neighbour.
fn minimize_control_center() -> Point {
    let layout = spool_domain::standin_control_cluster(
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        &StandInControl::ALL,
        &spool_domain::StandInControlsPresentationSpec::default(),
    )
    .expect("the fixture stand-in fits the cluster");
    let button = layout
        .button(StandInControl::Minimize)
        .expect("the cluster lays out the minimize control");
    Point::new(
        button.origin.x + button.size.width / 2.0,
        button.origin.y + button.size.height / 2.0,
    )
}

#[test]
fn clicking_the_minimize_control_minimizes_without_moving_the_real_window() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());

    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));

    assert_eq!(
        world.borrow().minimize_attempts,
        vec![WindowId(1)],
        "the minimize control asks the real window to minimize once"
    );
    assert!(
        world.borrow().activated.is_empty(),
        "minimize needs no activation when the first write is accepted"
    );
    assert_eq!(
        world.borrow().interactive_writes,
        0,
        "minimize never reveals or places the real window"
    );
    assert!(
        !world.borrow().frames.contains_key(&WindowId(1)),
        "no frame write may accompany the minimize"
    );
    assert!(
        standins.control_grace.borrow().contains(&WindowId(1)),
        "the action holds layout writes for its window"
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false)),
        "the cluster hides as soon as the action is dispatched"
    );
}

#[test]
fn a_disabled_or_missing_minimize_button_never_dispatches() {
    for availability in [
        spool_domain::ControlAvailability::disabled(),
        spool_domain::ControlAvailability::missing(),
    ] {
        let (mut host, world, standins, _diagnostics) = control_host();
        world.borrow_mut().control_capabilities.insert(
            WindowId(1),
            StandInControlCapabilities {
                minimize: availability,
                ..all_controls_enabled()
            },
        );
        host.refresh_standin_control_capabilities();
        host.update_standin_control_hover(minimize_control_center());

        let presentation = standins
            .control_presentations
            .borrow()
            .last()
            .cloned()
            .expect("hover presents the controls");
        let shown = presentation
            .1
            .controls
            .iter()
            .any(|state| state.control == StandInControl::Minimize);
        assert_eq!(
            shown, availability.available,
            "{availability:?}: a missing minimize attribute hides the button"
        );
        // A disabled control still owns its slot but never intercepts; a
        // missing one leaves its slot to the next drawn control, so the old
        // coordinate may now belong to the green control. Either way the
        // minimize action never dispatches.
        let started = host.begin_standin_control_press(minimize_control_center());
        if started {
            assert!(host.finish_standin_control_press(minimize_control_center()));
        }
        assert!(
            world.borrow().minimize_attempts.is_empty(),
            "{availability:?}"
        );
    }
}

#[test]
fn a_minimize_write_returns_without_activating_or_pressing() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());

    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));

    assert_eq!(world.borrow().minimize_attempts, vec![WindowId(1)]);
    assert!(
        world.borrow().activated.is_empty(),
        "minimize never activates the window; a raise on a minimized window is what restores it"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("press-minimize:")),
        "the pointer path must not press the title-bar button"
    );
    assert!(host.controls_are_pending_for(WindowId(1)));
}

#[test]
fn a_refused_minimize_write_presses_the_button_from_the_engine_loop() {
    let (mut host, world, _standins, diagnostics) = control_host();
    world.borrow_mut().reject_writes_for = Some(WindowId(1));
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());

    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));

    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "stand-in control write failed"
                && event.fields.get("action").map(String::as_str) == Some("write")
        }),
        "the refused write is its own diagnostic, not an activation retry"
    );
    assert!(
        world.borrow().activated.is_empty(),
        "a refused write never activates the window"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("press-minimize:")),
        "the press belongs to the engine loop, never the pointer path"
    );

    host.confirm_pending_control_actions();
    host.confirm_pending_control_actions();
    assert_eq!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .filter(|event| event.starts_with("press-minimize:"))
            .count(),
        1,
        "the button fallback runs exactly once"
    );
}

#[test]
fn a_late_minimize_fact_confirms_without_pressing() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    world.borrow_mut().windows.push(live_window(WindowId(1)));
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));

    // The end state is already there even though its event never reached the
    // engine before the fallback deadline.
    world.borrow_mut().windows[0].is_minimized = true;
    host.set_standin_control_fallback_deadline(WindowId(1), Instant::now());
    host.confirm_pending_control_actions();

    assert!(
        !host.controls_are_pending_for(WindowId(1)),
        "the direct state read confirms the action"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("press-minimize:")),
        "a confirmed write never presses"
    );
}

#[test]
fn an_absent_minimize_fact_presses_once_and_is_diagnosed() {
    let (mut host, world, _standins, diagnostics) = control_host();
    world.borrow_mut().windows.push(live_window(WindowId(1)));
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));

    host.set_standin_control_fallback_deadline(WindowId(1), Instant::now());
    host.confirm_pending_control_actions();
    host.confirm_pending_control_actions();

    assert_eq!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .filter(|event| event.starts_with("press-minimize:"))
            .count(),
        1,
        "the button fallback runs at most once"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "standin control action"
                && event.fields.get("control").map(String::as_str) == Some("minimize")
                && event.fields.get("action").map(String::as_str) == Some("write")
                && event.fields.get("outcome").map(String::as_str) == Some("unconfirmed")
        }),
        "a write accepted but never reflected is its own diagnostic"
    );
    assert_eq!(
        world.borrow().minimize_attempts,
        vec![WindowId(1)],
        "the fallback presses the button instead of rewriting the attribute"
    );
}

#[test]
fn a_timed_out_button_is_diagnosed_once_and_does_not_block() {
    let (mut host, world, _standins, diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        world.windows.push(live_window(WindowId(1)));
        world.reject_presses_for = Some(WindowId(1));
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));

    host.set_standin_control_fallback_deadline(WindowId(1), Instant::now());
    host.confirm_pending_control_actions();
    host.confirm_pending_control_actions();

    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "stand-in control write failed"
                && event.fields.get("action").map(String::as_str) == Some("press")
                && event
                    .fields
                    .get("reason")
                    .is_some_and(|reason| reason.contains("timed out"))
        }),
        "the bounded button timeout is reported as a failure, not hidden"
    );
    assert_eq!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .filter(|event| event.starts_with("press-minimize:"))
            .count(),
        1,
        "a timed-out press is never retried"
    );
}

#[test]
fn an_unconfirmed_minimize_clears_on_timeout_and_is_diagnosed_as_a_notice() {
    let (mut host, world, standins, diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));
    assert!(host.controls_are_pending_for(WindowId(1)));

    host.expire_standin_control_actions();

    assert!(!host.controls_are_pending_for(WindowId(1)));
    assert!(standins.control_grace.borrow().is_empty());
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "standin control action"
                && event.fields.get("control").map(String::as_str) == Some("minimize")
                && event.fields.get("action").map(String::as_str) == Some("grace-expired")
                && event.level == spool_domain::DiagnosticLevel::Notice
        }),
        "a minimize no fact confirmed is a Notice, not an Error"
    );
    assert!(
        world.borrow().minimize_attempts == vec![WindowId(1)],
        "the timeout does not press again"
    );
}

#[test]
fn minimizing_clears_grace_and_dismisses_the_standin_then_restoring_rebuilds_it() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));
    assert!(host.controls_are_pending_for(WindowId(1)));

    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(800.0),
            min_height: Some(600.0),
            ..WindowLimits::unconstrained()
        },
    );
    world.borrow_mut().windows[0].is_minimized = true;
    host.on_window_fact(WindowFactChange::Minimized(WindowId(1)));

    assert!(
        !host.controls_are_pending_for(WindowId(1)),
        "the Minimized fact ends the grace period"
    );
    assert!(
        standins.control_grace.borrow().is_empty(),
        "the published grace set is cleared too"
    );

    host.sync_windows();
    assert!(
        !standins.presented.borrow().contains_key(&WindowId(1)),
        "membership reconcile removes the minimized window and dismisses its stand-in"
    );
    assert!(
        !host.engine.tiling_window_ids().contains(&WindowId(1)),
        "a minimized window is no longer layout writable"
    );

    let reads_before = world.borrow().control_capability_reads;
    world.borrow_mut().windows[0].is_minimized = false;
    host.on_window_fact(WindowFactChange::Restored(WindowId(1)));
    host.sync_windows();

    assert!(
        standins.presented.borrow().contains_key(&WindowId(1)),
        "restoring re-adds the window and the layout builds its stand-in again"
    );
    assert!(
        world.borrow().control_capability_reads > reads_before,
        "the rebuilt stand-in probes capabilities again instead of reusing stale ones"
    );
}

// ---------------------------------------------------------------------------
// Stand-in controls (ticket 03: the green control and its menu)
// ---------------------------------------------------------------------------

/// Centre of one control, derived from the same layout the engine hit-tests.
fn control_center(control: StandInControl) -> Point {
    let layout = spool_domain::standin_control_cluster(
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        &StandInControl::ALL,
        &spool_domain::StandInControlsPresentationSpec::default(),
    )
    .expect("the fixture stand-in fits the cluster");
    let button = layout
        .button(control)
        .expect("the cluster lays out the control");
    Point::new(
        button.origin.x + button.size.width / 2.0,
        button.origin.y + button.size.height / 2.0,
    )
}

fn fullscreen_control_center() -> Point {
    control_center(StandInControl::Fullscreen)
}

/// The single v1 menu, laid out against the fixture display.
fn fixture_menu_layout() -> spool_domain::StandInControlMenuLayout {
    let spec = spool_domain::StandInControlsPresentationSpec::default();
    let standin = DomainRect::new(0.0, 0.0, 400.0, 300.0);
    let cluster = spool_domain::standin_control_cluster(standin, &StandInControl::ALL, &spec)
        .expect("cluster");
    spool_domain::standin_control_menu_layout(
        &cluster,
        1,
        DomainRect::new(0.0, 0.0, 1000.0, 800.0),
        &spec,
    )
    .expect("the green control anchors a menu")
}

fn menu_item_center() -> Point {
    let item = fixture_menu_layout().item_rects[0];
    Point::new(
        item.origin.x + item.size.width / 2.0,
        item.origin.y + item.size.height / 2.0,
    )
}

fn last_presented_menu(
    standins: &RecordingEngineStandIns,
) -> Option<Option<StandInControlMenuPresentation>> {
    standins
        .control_menus
        .borrow()
        .last()
        .cloned()
        .map(|(_, menu)| menu)
}

/// Hover the green control and run the loop boundary that opens the menu.
fn open_control_menu(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    standins: &RecordingEngineStandIns,
) {
    host.controls.set_menu_open_delay(std::time::Duration::ZERO);
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    host.update_standin_control_menu();
    assert!(
        last_presented_menu(standins).is_some_and(|menu| menu.is_some()),
        "the green control's dwell opens the menu at the loop boundary"
    );
}

#[test]
fn clicking_the_green_control_enters_fullscreen_once_after_revealing_the_window() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());

    assert!(host.begin_standin_control_press(fullscreen_control_center()));
    assert!(host.finish_standin_control_press(fullscreen_control_center()));

    assert_eq!(
        world.borrow().fullscreen_attempts,
        vec![WindowId(1)],
        "the green control asks the real window to enter full screen exactly once"
    );
    assert_eq!(
        world.borrow().events.borrow().as_slice(),
        &["write:1", "activate:1", "fullscreen:1"],
        "reveal-first: place the real window, activate it, then press"
    );
    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
    assert_eq!(world.borrow().interactive_writes, 1);
    assert!(
        standins.control_grace.borrow().contains(&WindowId(1)),
        "the action holds layout writes for its window"
    );
    assert!(
        standins.presented.borrow().contains_key(&WindowId(1)),
        "the stand-in stays presented until a fact dismisses it"
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false)),
        "the cluster hides as soon as the action is dispatched"
    );
}

#[test]
fn a_disabled_or_missing_fullscreen_button_never_dispatches() {
    for availability in [
        spool_domain::ControlAvailability::disabled(),
        spool_domain::ControlAvailability::missing(),
    ] {
        let (mut host, world, standins, _diagnostics) = control_host();
        world.borrow_mut().control_capabilities.insert(
            WindowId(1),
            StandInControlCapabilities {
                fullscreen: availability,
                ..all_controls_enabled()
            },
        );
        host.refresh_standin_control_capabilities();
        host.update_standin_control_hover(fullscreen_control_center());

        let presentation = standins
            .control_presentations
            .borrow()
            .last()
            .cloned()
            .expect("hover presents the controls");
        let shown = presentation
            .1
            .controls
            .iter()
            .any(|state| state.control == StandInControl::Fullscreen);
        assert_eq!(
            shown, availability.available,
            "{availability:?}: a missing fullscreen attribute hides the green control"
        );
        let started = host.begin_standin_control_press(fullscreen_control_center());
        if started {
            assert!(host.finish_standin_control_press(fullscreen_control_center()));
        }
        assert!(
            world.borrow().fullscreen_attempts.is_empty(),
            "{availability:?}: no fullscreen dispatch"
        );
    }
}

#[test]
fn an_unconfirmed_fullscreen_clears_on_timeout_and_is_an_error() {
    let (mut host, _world, standins, diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    assert!(host.begin_standin_control_press(fullscreen_control_center()));
    assert!(host.finish_standin_control_press(fullscreen_control_center()));
    assert!(host.controls_are_pending_for(WindowId(1)));

    host.expire_standin_control_actions();

    assert!(!host.controls_are_pending_for(WindowId(1)));
    assert!(standins.control_grace.borrow().is_empty());
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "standin control action"
                && event.fields.get("control").map(String::as_str) == Some("fullscreen")
                && event.fields.get("action").map(String::as_str) == Some("grace-expired")
                && event.level == spool_domain::DiagnosticLevel::Error
        }),
        "a fullscreen no fact confirmed is an Error, unlike close or minimize"
    );
}

#[test]
fn an_absent_fullscreen_fact_presses_the_button_from_the_engine_loop() {
    let (mut host, world, _standins, diagnostics) = control_host();
    world.borrow_mut().windows.push(live_window(WindowId(1)));
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    assert!(host.begin_standin_control_press(fullscreen_control_center()));
    assert!(host.finish_standin_control_press(fullscreen_control_center()));

    // Reveal, activate and the attribute write happen on the input path; the
    // button press must not.
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event.starts_with("press-fullscreen:")),
        "the button fallback belongs to the engine loop"
    );

    host.set_standin_control_fallback_deadline(WindowId(1), Instant::now());
    host.confirm_pending_control_actions();
    host.confirm_pending_control_actions();

    assert_eq!(
        world
            .borrow()
            .events
            .borrow()
            .iter()
            .filter(|event| event.starts_with("press-fullscreen:"))
            .count(),
        1,
        "the full-screen button fallback runs at most once"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.message == "standin control action"
                && event.fields.get("control").map(String::as_str) == Some("fullscreen")
                && event.fields.get("action").map(String::as_str) == Some("write")
                && event.fields.get("outcome").map(String::as_str) == Some("unconfirmed")
        }),
        "the missing full-screen fact is diagnosed before the press"
    );
}

#[test]
fn the_is_full_screen_fact_confirms_and_clears_the_grace() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    assert!(host.begin_standin_control_press(fullscreen_control_center()));
    assert!(host.finish_standin_control_press(fullscreen_control_center()));
    assert!(host.controls_are_pending_for(WindowId(1)));

    world.borrow_mut().control_capabilities.insert(
        WindowId(1),
        StandInControlCapabilities {
            is_full_screen: true,
            ..all_controls_enabled()
        },
    );
    let reads_before = world.borrow().control_capability_reads;
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.refresh_standin_control_capabilities();

    assert!(
        world.borrow().control_capability_reads > reads_before,
        "the fact invalidated the capability cache and the reconcile re-read it"
    );
    assert!(
        !host.controls_are_pending_for(WindowId(1)),
        "is_full_screen is the fullscreen confirmation"
    );
    assert!(standins.control_grace.borrow().is_empty());
}

#[test]
fn fullscreen_removes_the_window_and_dismisses_the_standin_then_the_exit_rebuilds_it() {
    let (mut host, world, standins, _diagnostics) = control_host();
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(800.0),
            min_height: Some(600.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    assert!(host.begin_standin_control_press(fullscreen_control_center()));
    assert!(host.finish_standin_control_press(fullscreen_control_center()));
    assert!(host.controls_are_pending_for(WindowId(1)));

    world.borrow_mut().windows[0].is_full_screen = true;
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.sync_windows();

    assert!(
        !host.engine.tiling_window_ids().contains(&WindowId(1)),
        "a full-screen window is no longer layout writable"
    );
    assert!(
        !standins.presented.borrow().contains_key(&WindowId(1)),
        "membership reconcile dismisses the stand-in of the full-screen window"
    );
    assert!(
        !host.controls_are_pending_for(WindowId(1)),
        "the dismissed stand-in also ends the grace period"
    );

    let reads_before = world.borrow().control_capability_reads;
    world.borrow_mut().windows[0].is_full_screen = false;
    host.on_window_fact(WindowFactChange::Restored(WindowId(1)));
    host.sync_windows();

    assert!(
        standins.presented.borrow().contains_key(&WindowId(1)),
        "leaving full screen re-adds the window and rebuilds its stand-in"
    );
    assert!(
        world.borrow().control_capability_reads > reads_before,
        "the rebuilt stand-in probes capabilities again"
    );
}

#[test]
fn the_menu_waits_for_the_green_control_dwell() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    host.controls
        .set_menu_open_delay(std::time::Duration::from_secs(1));
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());

    host.update_standin_control_menu();

    assert!(
        last_presented_menu(&standins).is_none(),
        "the loop boundary before the dwell elapses opens nothing"
    );

    host.controls.set_menu_open_delay(std::time::Duration::ZERO);
    host.update_standin_control_menu();
    let menu = last_presented_menu(&standins)
        .flatten()
        .expect("the dwell elapsed and the menu opened");
    assert_eq!(menu.rect, fixture_menu_layout().rect);
    assert_eq!(menu.items.len(), 1);
    assert_eq!(menu.items[0].title, "进入全屏");
    assert!(menu.items[0].enabled);
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true)),
        "opening the menu keeps the cluster visible"
    );
}

#[test]
fn entering_the_menu_keeps_the_cluster_visible_and_leaving_the_union_closes_it() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    host.update_standin_control_hover(menu_item_center());

    assert!(
        last_presented_menu(&standins)
            .flatten()
            .expect("the menu stays open")
            .items[0]
            .hovered,
        "the row under the pointer highlights"
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), true)),
        "moving into the menu never fades the cluster"
    );

    // Still inside the stand-in (not the menu) keeps both open as well.
    host.update_standin_control_hover(Point::new(300.0, 200.0));
    assert!(last_presented_menu(&standins).flatten().is_some());

    host.update_standin_control_hover(Point::new(900.0, 700.0));

    assert_eq!(
        last_presented_menu(&standins),
        Some(None),
        "leaving the stand-in ∪ menu closes the menu"
    );
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
}

#[test]
fn a_click_outside_the_menu_closes_it_and_returns_to_the_ordinary_path() {
    let (mut host, world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    assert!(
        !host.begin_standin_control_press(Point::new(300.0, 200.0)),
        "a click on the stand-in but outside the menu is not a control press"
    );

    assert_eq!(last_presented_menu(&standins), Some(None));
    assert!(world.borrow().fullscreen_attempts.is_empty());
}

#[test]
fn choosing_the_menu_entry_enters_fullscreen_once() {
    let (mut host, world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    assert!(host.begin_standin_control_press(menu_item_center()));
    assert!(host.finish_standin_control_press(menu_item_center()));

    assert_eq!(world.borrow().fullscreen_attempts, vec![WindowId(1)]);
    assert_eq!(
        world.borrow().events.borrow().as_slice(),
        &["write:1", "activate:1", "fullscreen:1"],
        "a menu entry goes through the same reveal-first dispatch as the button"
    );
    assert_eq!(last_presented_menu(&standins), Some(None));
    assert!(host.controls_are_pending_for(WindowId(1)));
}

#[test]
fn dragging_off_a_menu_row_cancels_it() {
    let (mut host, world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    assert!(host.begin_standin_control_press(menu_item_center()));
    assert!(host.update_standin_control_drag(Point::new(900.0, 700.0)));
    assert!(
        !host.finish_standin_control_press(Point::new(900.0, 700.0)),
        "the drag already consumed the menu press"
    );
    assert!(world.borrow().fullscreen_attempts.is_empty());
}

#[test]
fn a_menu_entry_disabled_by_a_new_capability_read_never_dispatches() {
    let (mut host, world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    world.borrow_mut().control_capabilities.insert(
        WindowId(1),
        StandInControlCapabilities {
            fullscreen: spool_domain::ControlAvailability::disabled(),
            ..all_controls_enabled()
        },
    );
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.refresh_standin_control_capabilities();

    let menu = last_presented_menu(&standins)
        .flatten()
        .expect("the menu stays open");
    assert!(
        !menu.items[0].enabled,
        "a disabled capability greys the row"
    );

    assert!(host.begin_standin_control_press(menu_item_center()));
    assert!(host.finish_standin_control_press(menu_item_center()));
    assert!(world.borrow().fullscreen_attempts.is_empty());
}

#[test]
fn a_space_switch_and_a_dismissal_close_the_menu() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    host.on_system_event(SystemEvent::SpaceChanged);

    assert_eq!(last_presented_menu(&standins), Some(None));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
}

#[test]
fn the_menu_path_never_reads_accessibility() {
    let (mut host, world, standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.controls.set_menu_open_delay(std::time::Duration::ZERO);
    let reads_before = world.borrow().control_capability_reads;

    host.update_standin_control_hover(fullscreen_control_center());
    host.update_standin_control_menu();
    host.update_standin_control_hover(menu_item_center());
    let _ = host.begin_standin_control_press(menu_item_center());
    let _ = host.update_standin_control_drag(Point::new(900.0, 700.0));
    let _ = host.finish_standin_control_press(Point::new(900.0, 700.0));

    assert_eq!(
        world.borrow().control_capability_reads,
        reads_before,
        "hover, dwell, and menu clicks never read Accessibility"
    );
    assert!(
        standins.presented.borrow().contains_key(&WindowId(1)),
        "the menu path never touches the stand-in window"
    );
}

#[test]
fn a_control_action_outside_the_pointer_space_is_refused() {
    let (mut host, world, _standins, diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(fullscreen_control_center());
    assert!(host.begin_standin_control_press(fullscreen_control_center()));

    // The stand-in moves to another Space without a SpaceChanged event; the
    // action must still be refused at dispatch time.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    assert!(host.finish_standin_control_press(fullscreen_control_center()));

    assert!(
        world.borrow().fullscreen_attempts.is_empty(),
        "an action on a stand-in outside the pointer's Space never dispatches"
    );
    assert!(world.borrow().activated.is_empty());
    assert_eq!(world.borrow().interactive_writes, 0);
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message.contains("refused across a Space boundary")),
        "the refusal is aggregated, not written per click"
    );

    // Leaving the pointer's Space ends the episode and writes its one line.
    world.borrow_mut().space = SpaceId(8);
    if let Some(display) = world.borrow_mut().displays.first_mut() {
        display.current_space = Some(SpaceId(8));
    }
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    let events = diagnostics.0.borrow().clone();
    let refusals = events
        .iter()
        .filter(|event| event.message == "pointer click refused across a Space boundary")
        .collect::<Vec<_>>();
    assert_eq!(refusals.len(), 1, "{events:?}");
    assert_eq!(refusals[0].level, spool_domain::DiagnosticLevel::Notice);
    assert_eq!(
        refusals[0].fields.get("window").map(String::as_str),
        Some("1")
    );
}

#[test]
fn a_menu_click_outside_the_pointer_space_is_refused() {
    let (mut host, world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);
    assert!(host.begin_standin_control_press(menu_item_center()));

    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    assert!(host.finish_standin_control_press(menu_item_center()));

    assert!(world.borrow().fullscreen_attempts.is_empty());
}

#[test]
fn a_vanished_window_closes_its_menu() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.refresh_standin_control_capabilities();

    assert_eq!(last_presented_menu(&standins), Some(None));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
}

#[test]
fn stage_manager_pause_closes_the_menu() {
    let (mut host, _world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    host.on_stage_manager_observation(StageManagerObservation::Enabled(true));

    assert_eq!(last_presented_menu(&standins), Some(None));
    assert_eq!(
        standins.control_visibility.borrow().last().copied(),
        Some((WindowId(1), false))
    );
}

#[test]
fn a_missing_fullscreen_capability_closes_an_open_menu() {
    let (mut host, world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    world.borrow_mut().control_capabilities.insert(
        WindowId(1),
        StandInControlCapabilities {
            fullscreen: spool_domain::ControlAvailability::missing(),
            ..all_controls_enabled()
        },
    );
    host.on_window_fact(WindowFactChange::Resized(WindowId(1)));
    host.refresh_standin_control_capabilities();

    assert_eq!(
        last_presented_menu(&standins),
        Some(None),
        "a control that vanished from the window takes its menu row away"
    );
}

#[test]
fn clicking_a_button_while_the_menu_is_open_closes_the_menu_and_presses_the_button() {
    let (mut host, world, standins, _diagnostics) = control_host();
    open_control_menu(&mut host, &standins);

    assert!(host.begin_standin_control_press(fullscreen_control_center()));

    assert_eq!(
        last_presented_menu(&standins),
        Some(None),
        "the click outside the menu dismisses it without swallowing the press"
    );
    assert!(host.finish_standin_control_press(fullscreen_control_center()));
    assert_eq!(world.borrow().fullscreen_attempts, vec![WindowId(1)]);
}

/// A window whose CoreGraphics identity was read but whose Accessibility
/// element was not: the adapter's `facts: None` shape, which leaves every
/// AX-derived field at its default.
fn ax_pending(live: LiveWindow) -> LiveWindow {
    LiveWindow {
        frame: None,
        title: None,
        subrole: None,
        identifier: None,
        has_titlebar: false,
        is_movable: false,
        is_resizable: false,
        ..live
    }
}

/// ADR-0032: a Space switch leaves the arriving window facts unreadable for a
/// moment. The chain members that were already tiled must stay tiled — the
/// empty AX projection is a missing fact, not a window that says it floats.
#[test]
fn a_space_switch_with_unreadable_ax_facts_keeps_the_chain() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(43))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(7)]),
        (WindowId(43), vec![SpaceId(7)]),
    ]);
    world.borrow_mut().displays = vec![single_display_with_spaces(7, 8)];
    host.start();
    assert_eq!(
        host.engine.tiling_window_ids(),
        vec![WindowId(41), WindowId(43)]
    );

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(8))),
        SpaceSwitchCommandOutcome::Switched
    );
    host.sync_visible_spaces(true);
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Id(SpaceId(7))),
        SpaceSwitchCommandOutcome::Switched
    );
    // The switched-back read: WindowServer already lists both windows as
    // on-screen, Accessibility has not published their facts yet.
    world.borrow_mut().windows = vec![
        ax_pending(live_window(WindowId(41))),
        ax_pending(live_window(WindowId(43))),
    ];
    host.sync_visible_spaces(true);
    assert_eq!(
        host.engine.tiling_window_ids(),
        vec![WindowId(41), WindowId(43)],
        "an unreadable AX read must not demote a chain member to floating"
    );
    assert_eq!(
        host.engine
            .floating_layer_for_space(SpaceId(7))
            .map(|layer| layer.order().to_vec()),
        Some(Vec::new())
    );

    // Once the facts are readable the pass still holds the same chain.
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(43))];
    host.sync_visible_spaces(true);
    assert_eq!(
        host.engine.tiling_window_ids(),
        vec![WindowId(41), WindowId(43)]
    );
    assert_eq!(
        host.engine
            .floating_layer_for_space(SpaceId(7))
            .map(|layer| layer.order().to_vec()),
        Some(Vec::new())
    );
}

/// Shutdown restore is a seam: the production composition root installs the
/// per-application parallel runner, and every other host keeps the sequential
/// default. This proves the lifecycle calls whichever runner is installed
/// instead of hard-coding one strategy.
#[test]
fn shutdown_restore_dispatches_to_the_installed_runner() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows.truncate(1);
    park_too_large(WindowId(1), &world);
    host.start();

    let managed = host.engine.managed_window_ids();
    let parked = host.engine.parked_window_ids();
    assert_eq!(parked, vec![WindowId(1)]);

    type RestoreCalls = std::sync::Arc<std::sync::Mutex<Vec<(Vec<WindowId>, Vec<WindowId>)>>>;
    struct RecordingRunner(RestoreCalls);
    impl GracefulRestoreRunner for RecordingRunner {
        fn restore(&self, managed: &[WindowId], parked: &[WindowId]) -> usize {
            self.0
                .lock()
                .unwrap()
                .push((managed.to_vec(), parked.to_vec()));
            7
        }
    }

    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    host.restore_runner = Some(Box::new(RecordingRunner(std::sync::Arc::clone(&calls))));

    let report = host.shutdown();

    assert!(report.restore_executed);
    assert_eq!(
        report.unrestored, 7,
        "the installed runner's count is what quit reports"
    );
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        &[(managed, parked)],
        "the runner receives the engine's managed and parked projections"
    );
}

// ---- Window rules -------------------------------------------------------

fn window_rule(matches: RuleMatch, action: RuleAction) -> WindowRule {
    WindowRule {
        name: None,
        matches,
        action,
    }
}

fn named_rule(name: &str, matches: RuleMatch, action: RuleAction) -> WindowRule {
    WindowRule {
        name: Some(name.into()),
        matches,
        action,
    }
}

fn rule_set(rules: Vec<WindowRule>) -> RuleSet {
    RuleSet {
        enabled: true,
        adopt_existing: false,
        rules,
    }
}

fn startup_rule_set(rules: Vec<WindowRule>) -> RuleSet {
    RuleSet {
        enabled: true,
        adopt_existing: true,
        rules,
    }
}

fn host_with_scripted_rules(
    scenario: ScriptedScenario,
    rules: RuleSet,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    let mut host =
        host_with_scripted_store(scenario, crate::profile_store::SlotProfileStore::default());
    host.set_rule_set(rules);
    host
}

fn rule_diagnostics(diagnostics: &RecordingDiagnostics) -> Vec<spool_domain::DiagnosticEvent> {
    diagnostics
        .events()
        .borrow()
        .iter()
        .filter(|event| event.message == "window rule decision")
        .cloned()
        .collect()
}

fn managed_layers(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    window_id: WindowId,
) -> (bool, bool) {
    host.engine
        .current_space_view()
        .map_or((false, false), |view| {
            (
                view.window_chain().contains(window_id),
                view.floating_layer().contains(window_id),
            )
        })
}

#[test]
fn a_floating_rule_applies_once_to_a_new_window_and_the_user_toggle_wins() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "scripted-floats",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();

    // The window that existed at startup is never adopted (adoptExisting=false).
    assert!(managed_layers(&host, WindowId(1)).0);

    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();

    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    let decisions = rule_diagnostics(&diagnostics);
    assert_eq!(decisions.len(), 1, "{decisions:?}");
    assert_eq!(
        decisions[0].fields.get("rule").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        decisions[0].fields.get("name").map(String::as_str),
        Some("scripted-floats")
    );
    assert_eq!(
        decisions[0].fields.get("action").map(String::as_str),
        Some("floating")
    );
    assert_eq!(
        decisions[0].fields.get("result").map(String::as_str),
        Some("applied")
    );
    assert!(
        decisions[0]
            .fields
            .values()
            .all(|value| !value.contains("Scripted 2")),
        "window titles never enter diagnostic bodies"
    );

    let dump = host.dump_snapshot();
    let window = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 2)
        .expect("the rule-floated window is in the dump");
    let rule = window.rule.as_ref().expect("dump names the matched rule");
    assert_eq!(rule.index, 1);
    assert_eq!(rule.name.as_deref(), Some("scripted-floats"));
    assert_eq!(rule.action, "floating");
    assert_eq!(window.rule_application.as_deref(), Some("applied"));

    // Reconciles do not replay the rule.
    host.sync_windows();
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);

    // The user toggles it back to Tiled; the rule must not pull it back.
    assert!(host.engine.focus_floating_window(WindowId(2)));
    host.execute(EngineCommand::ToggleFloating);
    host.sync_windows();
    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
}

#[test]
fn an_ignore_rule_leaves_the_window_completely_unmanaged_with_no_geometry_write() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let writes = scenario.writer.writes();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Ignore,
        )]),
    );
    host.start();
    let writes_before = writes.borrow().len();

    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();

    assert_eq!(managed_layers(&host, WindowId(2)), (false, false));
    assert!(!host.engine.managed_window_ids().contains(&WindowId(2)));
    assert!(
        writes.borrow()[writes_before..]
            .iter()
            .all(|write| write.window_id != WindowId(2)),
        "an ignored window is never written: {:?}",
        &writes.borrow()[writes_before..]
    );
    assert_eq!(
        rule_diagnostics(&diagnostics)[0]
            .fields
            .get("action")
            .map(String::as_str),
        Some("ignore")
    );

    // Later reconciles do not let the classifier pull it back in, and the
    // decision is not replayed.
    host.sync_windows();
    host.sync_windows();
    assert_eq!(managed_layers(&host, WindowId(2)), (false, false));
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

#[test]
fn a_window_with_no_matching_rule_behaves_exactly_like_today() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                bundle_id: Some("com.example.never".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();

    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
    assert!(rule_diagnostics(&diagnostics).is_empty());
    assert!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .contains(WindowId(2))
    );
}

#[test]
fn the_first_matching_rule_wins_and_later_rules_do_not_apply() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let matcher = || RuleMatch {
        app_name: Some("Scripted".into()),
        ..Default::default()
    };
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![
            named_rule("first-ignores", matcher(), RuleAction::Ignore),
            named_rule("second-floats", matcher(), RuleAction::Floating),
        ]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();

    assert_eq!(managed_layers(&host, WindowId(2)), (false, false));
    let decisions = rule_diagnostics(&diagnostics);
    assert_eq!(decisions.len(), 1);
    assert_eq!(
        decisions[0].fields.get("rule").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        decisions[0].fields.get("name").map(String::as_str),
        Some("first-ignores")
    );
}

#[test]
fn an_unreadable_bundle_id_defers_the_decision_until_a_later_readable_pass() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                bundle_id: Some("com.example.rules".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    let pid = scripted_window(2).window.pid;
    desktop
        .state()
        .borrow_mut()
        .bundle_ids
        .insert(pid, Err(ReadError::Timeout("NSRunningApplication".into())));

    host.sync_windows();
    assert_eq!(
        managed_layers(&host, WindowId(2)),
        (true, false),
        "an unreadable fact keeps the conservative classification and records no decision"
    );
    assert!(!host.rule_decisions.contains(WindowId(2)));
    assert!(rule_diagnostics(&diagnostics).is_empty());

    desktop
        .state()
        .borrow_mut()
        .bundle_ids
        .insert(pid, Ok(Some("com.example.rules".into())));
    host.sync_windows();
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

#[test]
fn a_definite_absent_bundle_id_is_a_no_match_and_is_not_retried() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                bundle_id: Some("com.example.rules".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    let pid = scripted_window(2).window.pid;
    desktop
        .state()
        .borrow_mut()
        .bundle_ids
        .insert(pid, Ok(None));

    host.sync_windows();
    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
    assert!(matches!(
        host.rule_decisions.get(WindowId(2)),
        Some(RuleDecision::NoMatch)
    ));
    assert!(rule_diagnostics(&diagnostics).is_empty());
}

#[test]
fn first_window_of_app_is_the_first_window_observed_for_the_pid() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                first_window_of_app: Some(true),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    let mut first = scripted_window(3);
    let mut second = scripted_window(4);
    second.window.pid = first.window.pid;
    second.title = Some("Scripted second".into());
    first.title = Some("Scripted first".into());
    desktop.state().borrow_mut().windows = vec![first, second];

    host.sync_windows();
    assert_eq!(
        managed_layers(&host, WindowId(3)),
        (false, true),
        "the first observed window of the pid matches"
    );
    assert_eq!(managed_layers(&host, WindowId(4)), (true, false));
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

#[test]
fn a_vanished_window_drops_its_decision_and_class_override() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Ignore,
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    assert!(host.rule_decisions.contains(WindowId(2)));
    assert_eq!(
        host.engine.rule_class_override(WindowId(2)),
        Some(WindowClass::Ignored)
    );

    desktop
        .state()
        .borrow_mut()
        .windows
        .retain(|window| window.id() != WindowId(2));
    host.sync_windows();
    assert!(!host.rule_decisions.contains(WindowId(2)));
    assert_eq!(host.engine.rule_class_override(WindowId(2)), None);
}

#[test]
fn a_disabled_rule_set_evaluates_nothing() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        RuleSet {
            enabled: false,
            ..rule_set(vec![window_rule(
                RuleMatch {
                    app_name: Some("Scripted".into()),
                    ..Default::default()
                },
                RuleAction::Ignore,
            )])
        },
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();

    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
    assert!(rule_diagnostics(&diagnostics).is_empty());
    assert!(host.rule_decisions.get(WindowId(2)).is_none());
}

#[test]
fn a_user_toggle_adopts_a_rule_ignored_window_as_floating() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Ignore,
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    assert_eq!(managed_layers(&host, WindowId(2)), (false, false));

    // The user focuses the ignored window and presses the toggle chord.
    desktop.state().borrow_mut().focused = Some(scripted_window(2));
    let result = host.execute(EngineCommand::ToggleFloating);
    assert_eq!(
        result,
        EngineCommandResult::ToggledFloating {
            layer: Some(WindowClass::Floating)
        }
    );
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    assert_eq!(
        host.engine.rule_class_override(WindowId(2)),
        None,
        "the user's toggle clears the rule override"
    );
    assert_eq!(
        host.rule_decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::UserOverridden)
    );

    // A later reconcile keeps the user's choice and does not replay the rule.
    host.sync_windows();
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

#[test]
fn a_title_regex_rule_reads_only_current_facts() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                title_regex: Some(TitlePattern::new("^Scripted 2$").unwrap()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));

    // A different current title stops matching; the recorded decision keeps
    // the window where the user saw it (rules never replay).
    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .title = Some("Renamed".into());
    host.sync_windows();
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
}

#[test]
fn a_fullscreen_window_matches_now_and_a_class_action_applies_without_exiting_full_screen() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                fullscreen: Some(true),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();

    let mut fullscreen = scripted_window(2);
    fullscreen.is_full_screen = true;
    desktop.state().borrow_mut().windows.push(fullscreen);
    let writes_before = writer.writes().borrow().len();
    host.sync_windows();

    // Q16 and ticket 06: `ignore`/`floating` are class overrides, not window
    // writes, so they apply while the window is fullscreen. Spool never exits
    // full screen on its own to apply a rule.
    assert_eq!(
        host.rule_decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        host.engine.rule_class_override(WindowId(2)),
        Some(WindowClass::Floating)
    );
    assert_eq!(
        writer.writes().borrow().len(),
        writes_before,
        "a class override never writes the window"
    );
    assert!(
        desktop
            .state()
            .borrow()
            .windows
            .iter()
            .find(|window| window.id() == WindowId(2))
            .unwrap()
            .is_full_screen,
        "Spool never leaves full screen to satisfy a rule"
    );
    let decisions = rule_diagnostics(&diagnostics);
    assert_eq!(decisions.len(), 1);
    assert_eq!(
        decisions[0].fields.get("result").map(String::as_str),
        Some("applied")
    );

    // Once the user leaves full screen the recorded decision is not
    // re-evaluated; the classifier reads the override the rule wrote.
    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_full_screen = false;
    host.sync_windows();
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

// ---- Window rules: Space and Slot actions --------------------------------

fn slot(value: usize) -> std::num::NonZeroUsize {
    std::num::NonZeroUsize::new(value).expect("test slots are 1-based")
}

fn space_index_action(index: usize) -> RuleAction {
    RuleAction::Space {
        target: RuleSpaceTarget::Index(index),
        follow: false,
        floating: false,
    }
}

/// Read the rule application state from `dump_snapshot`, the same projection
/// `spool status --windows` prints, instead of the private ledger.
fn rule_application(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    window_id: WindowId,
) -> Option<RuleApplication> {
    let dump = host.dump_snapshot();
    let label = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == window_id.0)?
        .rule_application
        .clone()?;
    Some(match label.as_str() {
        "pending" => RuleApplication::Pending,
        "applied" => RuleApplication::Applied,
        "deferred" => RuleApplication::Deferred,
        "failed" => RuleApplication::Failed,
        "overridden" => RuleApplication::UserOverridden,
        other => panic!("unknown rule application label {other:?}"),
    })
}

/// Application state straight from the ledger, for windows that are not (yet)
/// a managed dump row (minimized, fullscreen, hidden).
fn decision_application(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    window_id: WindowId,
) -> Option<RuleApplication> {
    host.rule_decisions
        .get(window_id)
        .and_then(RuleDecision::application)
}

fn rule_diagnostic_reasons(diagnostics: &RecordingDiagnostics) -> Vec<String> {
    rule_diagnostics(diagnostics)
        .iter()
        .filter_map(|event| event.fields.get("reason").cloned())
        .collect()
}

/// The startup-adoption diagnostic the baseline emits once, if it ran.
fn startup_adoption_fields(
    diagnostics: &RecordingDiagnostics,
) -> Option<std::collections::BTreeMap<String, String>> {
    diagnostics
        .events()
        .borrow()
        .iter()
        .find(|event| event.message == "window rule startup adoption")
        .map(|event| event.fields.clone())
}

/// `ruleSource` from the same dump projection `spool status --windows` prints.
fn dump_rule_source(
    host: &EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    window_id: WindowId,
) -> Option<String> {
    let dump = host.dump_snapshot();
    dump.displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == window_id.0)?
        .rule_source
        .clone()
}

#[test]
fn a_space_index_rule_moves_a_new_window_only_after_membership_readback() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "send-to-two",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();

    // The first pass classified the window into the visible Space and
    // dispatched the platform move; nothing is committed before readback.
    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(1)));
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(2))],
        "one platform move for the window"
    );
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending)
    );
    assert!(
        rule_diagnostics(&diagnostics).is_empty(),
        "an unconfirmed move is not a decision line yet"
    );
    assert_eq!(
        desktop.state().borrow().current_space,
        SpaceId(1),
        "follow defaults to false; the user keeps their Space"
    );

    // The platform now reports the target Space. Engine membership may only
    // commit from this confirmed fact.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows();

    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(2)));
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    let decisions = rule_diagnostics(&diagnostics);
    assert_eq!(decisions.len(), 1, "{decisions:?}");
    assert_eq!(
        decisions[0].fields.get("result").map(String::as_str),
        Some("applied")
    );
    assert_eq!(
        decisions[0].fields.get("action").map(String::as_str),
        Some("space")
    );
    let dump = host.dump_snapshot();
    let window = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 2)
        .expect("the moved window is in the dump");
    assert_eq!(window.rule_application.as_deref(), Some("applied"));
    assert_eq!(window.space_id, 2);

    // Later passes never replay the action.
    host.sync_windows();
    assert_eq!(desktop.state().borrow().space_moves.len(), 1);
    assert_eq!(rule_diagnostics(&diagnostics).len(), 1);
}

#[test]
fn a_fullscreen_window_defers_a_space_move_until_it_is_writable() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    let mut fullscreen = scripted_window(2);
    fullscreen.is_full_screen = true;
    desktop.state().borrow_mut().windows.push(fullscreen);
    host.sync_windows();

    // Q16: the window matches, but a move waits for writability. Spool never
    // exits full screen on its own and never writes a Space move. An
    // unwritable window is not classified into a Space, so the dump has no row
    // for it yet; the decision is observable through its diagnostic.
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(!host.engine.managed_window_ids().contains(&WindowId(2)));
    assert_eq!(
        rule_diagnostics(&diagnostics)[0]
            .fields
            .get("result")
            .map(String::as_str),
        Some("deferred")
    );

    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_full_screen = false;
    host.sync_windows();

    // The writable pass dispatches exactly one move and waits for readback.
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(2))]
    );
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(2)));
}

#[test]
fn a_move_that_never_confirms_fails_after_three_ticks_and_leaves_the_window_in_place() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "send-to-two",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending)
    );

    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending),
        "a second unconfirmed readback is still pending"
    );
    host.sync_windows();

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed),
        "the bounded retry ends in a terminal failure"
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("3 reconcile ticks")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    let dump = host.dump_snapshot();
    let window = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 2)
        .expect("the failed window is still reported");
    assert_eq!(window.rule_application.as_deref(), Some("failed"));
    assert!(
        window
            .rule_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("3 reconcile ticks")),
        "{:?}",
        window.rule_detail
    );
    // The window is not hidden, parked, or pulled around: it stays where the
    // platform actually kept it.
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(1)),
        "engine membership was never committed"
    );
    assert!(managed_layers(&host, WindowId(2)).0);
    assert!(!host.engine.parked_window_ids().contains(&WindowId(2)));
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        1,
        "the write is dispatched once, only readback retries"
    );

    // Terminal: no further attempts.
    host.sync_windows();
    assert_eq!(desktop.state().borrow().space_moves.len(), 1);
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
}

#[test]
fn a_space_index_out_of_range_fails_with_a_diagnostic_and_no_write() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(3),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("out of range")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "an out-of-range index is never approximated by a nearby Space"
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(1)));
}

#[test]
fn an_unreadable_display_space_inventory_defers_the_index_resolution() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    desktop.state().borrow_mut().displays[0].spaces = None;

    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Deferred),
        "an unreadable Space inventory is not an out-of-range index"
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("no readable Space inventory")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );

    // Once the inventory is readable the same decision applies.
    desktop.state().borrow_mut().displays[0].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::UserDesktop,
        },
    ]);
    host.sync_windows();
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(2))]
    );
}

#[test]
fn a_rule_slot_is_one_based_and_clamps_to_the_chain_tail() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Slot { index: slot(1) },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();

    let view = host.engine.current_space_view().unwrap();
    assert_eq!(
        view.window_chain().window_ids(),
        vec![WindowId(2), WindowId(1)],
        "slot = 1 is the chain head"
    );
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "a slot in the current Space needs no platform Space move"
    );

    // The clamp is the same action path with an ordinal past the chain end.
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Slot { index: slot(99) },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    assert_eq!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![WindowId(1), WindowId(2)],
        "a slot past the chain end clamps to the tail"
    );
}

#[test]
fn a_slot_action_on_a_non_tiling_window_fails_the_whole_action() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Slot { index: slot(1) },
        )]),
    );
    host.start();
    let mut dialog = scripted_window(2);
    dialog.subrole = Some("AXDialog".into());
    dialog.has_titlebar = false;
    desktop.state().borrow_mut().windows.push(dialog);
    host.sync_windows();

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("tiling-eligible")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    let view = host.engine.current_space_view().unwrap();
    assert!(
        !view.window_chain().contains(WindowId(2)),
        "a non-tiling window is never forced into a slot"
    );
    assert!(view.floating_layer().contains(WindowId(2)));
}

#[test]
fn a_floating_window_migrates_as_a_floating_container() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    let mut panel = scripted_window(2);
    panel.subrole = Some("AXDialog".into());
    panel.has_titlebar = false;
    desktop.state().borrow_mut().windows.push(panel);
    host.sync_windows();
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows();

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(2)),
        "a floating window keeps its layer while changing Space"
    );
    assert!(
        host.engine
            .tree_for_space(SpaceId(2))
            .is_none_or(|tree| tree.all_window_ids().is_empty()),
        "a floating window never joins the target chain"
    );
}

#[test]
fn a_space_and_slot_rule_moves_and_inserts_in_one_atomic_action() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::SpaceAtSlot {
                target: RuleSpaceTarget::Index(2),
                slot: slot(1),
                follow: false,
            },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(3));
    host.sync_windows();
    assert_eq!(desktop.state().borrow().space_moves.len(), 2);

    // The platform reports the target Space; WindowServer also clears
    // on-screen for windows it moved to a background Space. Readback is the
    // only remaining fact, so the retry must not re-run the writability gate.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(3), vec![SpaceId(2)]);
    for window in &mut desktop.state().borrow_mut().windows {
        window.window.is_on_screen = false;
    }
    host.sync_windows();

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        rule_application(&host, WindowId(3)),
        Some(RuleApplication::Applied)
    );
    let tree = host
        .engine
        .tree_for_space(SpaceId(2))
        .expect("the target Space is now known");
    assert_eq!(
        tree.all_window_ids(),
        vec![WindowId(3), WindowId(2)],
        "each confirmed move inserts at slot 1, so the later window is first"
    );
}

#[test]
fn a_user_move_during_a_pending_rule_move_wins_and_the_rule_gives_up() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending)
    );

    // The user drags the window to a Space neither the rule nor the source
    // names while the rule is waiting for readback.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(9)]);
    host.sync_windows();

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::UserOverridden)
    );
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        1,
        "the rule never re-dispatches or pulls the window back"
    );
    assert!(rule_diagnostics(&diagnostics).is_empty());
}

#[test]
fn a_layer_switch_during_a_pending_move_wins_and_the_rule_gives_up() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    assert!(managed_layers(&host, WindowId(2)).0);

    // The user switches the window to floating while the rule waits for
    // readback. The container the move started from no longer exists.
    host.engine
        .set_rule_class_override(WindowId(2), WindowClass::Floating);
    host.sync_windows();

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::UserOverridden)
    );
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        1,
        "the rule neither re-dispatches nor forces the window back to tiling"
    );
    assert_eq!(managed_layers(&host, WindowId(2)), (false, true));
}

#[test]
fn follow_true_switches_the_display_only_after_the_move_is_confirmed() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Space {
                target: RuleSpaceTarget::Index(2),
                follow: true,
                floating: false,
            },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    assert_eq!(
        desktop.state().borrow().current_space,
        SpaceId(1),
        "follow waits for the confirmed move"
    );

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows();

    assert_eq!(desktop.state().borrow().current_space, SpaceId(2));
    assert_eq!(host.engine.current_space(), Some(SpaceId(2)));
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
}

#[test]
fn a_space_index_resolves_against_the_windows_owner_display() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(1),
        )]),
    );
    host.start();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.displays.push(DisplayInfo {
            id: DisplayId("second".into()),
            frame: Rect::new(1440.0, 0.0, 1440.0, 900.0),
            visible_frame: Rect::new(1440.0, 25.0, 1440.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![
                SpaceInfo {
                    id: SpaceId(8),
                    kind: SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(9),
                    kind: SpaceType::UserDesktop,
                },
            ]),
            current_space: Some(SpaceId(9)),
            name: "Second".into(),
            is_active: false,
        });
        state.windows.push(scripted_window(2));
        state.window_spaces.insert(WindowId(2), vec![SpaceId(9)]);
    }
    host.sync_windows();

    // Index 1 is resolved on the window's Owner Display (the second one), so
    // it names Space #8. The focus display would have named Space #1 instead.
    let state = desktop.state();
    assert_eq!(
        state.borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(8))]
    );
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(9)),
        "engine membership still waits for readback"
    );

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(8)]);
    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(8)));
}

#[test]
fn a_rule_space_id_that_no_display_lists_fails_instead_of_guessing() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Space {
                target: RuleSpaceTarget::Id(SpaceId(9)),
                follow: false,
                floating: false,
            },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("does not exist")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
}

#[test]
fn a_cross_display_rule_move_fails_with_the_multi_display_ticket_reference() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Space {
                target: RuleSpaceTarget::Id(SpaceId(9)),
                follow: false,
                floating: false,
            },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    desktop.state().borrow_mut().displays.push(DisplayInfo {
        id: DisplayId("second".into()),
        frame: Rect::new(1440.0, 0.0, 1440.0, 900.0),
        visible_frame: Rect::new(1440.0, 25.0, 1440.0, 850.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(9),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: Some(SpaceId(9)),
        name: "Second".into(),
        is_active: false,
    });
    host.sync_windows();

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("ticket 05")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
}

#[test]
fn an_unreadable_readback_still_runs_out_the_bounded_retry() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    desktop
        .state()
        .borrow_mut()
        .unreadable_window_spaces
        .insert(WindowId(2));

    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending)
    );
    host.sync_windows();

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed),
        "an unreadable readback still spends the bounded retry"
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("3 reconcile ticks")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(1)),
        "the window stays in the Space the engine held"
    );
}

#[test]
fn an_unreadable_membership_readback_defers_instead_of_failing() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    desktop
        .state()
        .borrow_mut()
        .unreadable_window_spaces
        .insert(WindowId(2));

    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending),
        "an unreadable readback is not evidence the move failed"
    );
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(1)),
        "engine membership stays uncommitted"
    );

    desktop
        .state()
        .borrow_mut()
        .unreadable_window_spaces
        .clear();
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(2)));
}

#[test]
fn a_minimized_window_matches_and_defers_until_restored() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                minimized: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    let mut minimized = scripted_window(2);
    minimized.is_minimized = true;
    minimized.window.is_on_screen = false;
    desktop.state().borrow_mut().windows.push(minimized);
    host.sync_windows();

    // Q16: a minimized window is still a match candidate; the move waits.
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason == "window is not writable yet")
    );
    assert!(!host.engine.managed_window_ids().contains(&WindowId(2)));

    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_minimized = false;
    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .window
        .is_on_screen = true;
    host.sync_windows();
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(2))],
        "restoring the window makes the deferred action dispatch"
    );

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
}

#[test]
fn a_refused_follow_keeps_the_confirmed_move_and_never_switches_the_user() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Space {
                target: RuleSpaceTarget::Index(2),
                follow: true,
                floating: false,
            },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    desktop
        .state()
        .borrow_mut()
        .space_switch_outcomes
        .push_back(SpaceSwitchOutcome::Unsupported);
    host.sync_windows();

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied),
        "the Space move is confirmed even when follow is refused"
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(2)));
    assert_eq!(
        desktop.state().borrow().current_space,
        SpaceId(1),
        "a refused switch never moves the user"
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(1)));
}

#[test]
fn a_space_id_target_moves_a_window_after_readback() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Space {
                target: RuleSpaceTarget::Id(SpaceId(2)),
                follow: false,
                floating: false,
            },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(2)], SpaceId(2))]
    );
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(2)));
}

#[test]
fn the_rule_display_falls_back_to_the_focus_display_when_no_owner_is_listed() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(scenario, RuleSet::empty());
    host.start();
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1), vec![SpaceId(99)]);
    let displays = desktop.state().borrow().displays.clone();

    // Space #99 is listed by no display and the engine Space is unknown, so
    // the focus display is the documented Q3 fallback.
    let display = host
        .rule_window_display(&displays, WindowId(1), SpaceId(99))
        .expect("the focus display answers");
    assert_eq!(display.id.0, "scripted-display");
}

#[test]
fn a_platform_refusal_or_unsupported_move_fails_the_action_once() {
    for (outcome, reason) in [
        (WindowSpaceMoveOutcome::Failed, "refused"),
        (WindowSpaceMoveOutcome::Unsupported, "cannot move"),
    ] {
        let scenario = scripted_scenario(&[1]);
        let desktop = scenario.desktop.clone();
        let diagnostics = scenario.diagnostics.clone();
        let mut host = host_with_scripted_rules(
            scenario,
            rule_set(vec![window_rule(
                RuleMatch {
                    app_name: Some("Scripted".into()),
                    ..Default::default()
                },
                space_index_action(2),
            )]),
        );
        host.start();
        desktop
            .state()
            .borrow_mut()
            .windows
            .push(scripted_window(2));
        desktop
            .state()
            .borrow_mut()
            .move_space_outcomes
            .push_back(outcome);
        host.sync_windows();

        assert_eq!(
            rule_application(&host, WindowId(2)),
            Some(RuleApplication::Failed),
            "{outcome:?}"
        );
        assert!(
            rule_diagnostic_reasons(&diagnostics)
                .iter()
                .any(|detail| detail.contains(reason)),
            "{outcome:?}: {:?}",
            rule_diagnostic_reasons(&diagnostics)
        );
        assert_eq!(
            host.engine.window_space(WindowId(2)),
            Some(SpaceId(1)),
            "a refused write never moves engine membership"
        );
        host.sync_windows();
        assert_eq!(desktop.state().borrow().space_moves.len(), 1);
    }
}

#[test]
fn an_indeterminate_dispatch_waits_for_readback_like_a_dispatch() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    desktop
        .state()
        .borrow_mut()
        .move_space_outcomes
        .push_back(WindowSpaceMoveOutcome::Indeterminate);
    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending)
    );

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
}

#[test]
fn a_platform_that_applies_membership_immediately_confirms_on_the_next_tick() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop.state().borrow_mut().move_applies_membership = true;
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Pending),
        "the dispatch tick still waits for the next reconcile's read"
    );

    host.sync_windows();
    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(2)));
}

#[test]
fn a_move_recorded_outside_the_sync_pass_marks_the_scheduler_dirty() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    // Establish the baseline with only the startup window present.
    host.sync_windows();
    let _ = host.scheduler.take_for_tick();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    let display = desktop.state().borrow().displays[0].clone();

    // The focus-display adoption path evaluates rules without a following
    // reconcile; the Pending move must still schedule its dispatch pass.
    host.apply_window_rules(&display);

    assert_eq!(
        host.rule_decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Pending)
    );
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("a pending move schedules a pass");
    assert!(
        mark.contains(spool_domain::DirtyReason::SpaceChanged),
        "{mark:?}"
    );
}

#[test]
fn an_unreadable_live_window_spends_the_bounded_retry_and_fails() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    // The write is already dispatched; the facts needed to read it back now
    // fail, which must still spend the bounded retry.
    desktop
        .state()
        .borrow_mut()
        .unreadable_live_windows
        .insert(WindowId(2));
    host.sync_windows();
    host.sync_windows();
    host.sync_windows();

    assert_eq!(
        host.rule_decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Failed),
        "a read that never succeeds still terminates"
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("window facts unreadable")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        1,
        "the write was dispatched once before the readback stopped answering"
    );
}

#[test]
fn a_window_without_a_container_spends_the_bounded_retry_and_fails() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(scenario, RuleSet::empty());
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    let rule = RuleRef {
        index: 1,
        name: None,
        action: space_index_action(2),
    };
    host.rule_decisions.insert(
        WindowId(2),
        RuleDecision::Matched {
            rule: rule.clone(),
            application: RuleApplication::Pending,
            detail: None,
        },
    );
    let displays = desktop.state().borrow().displays.clone();

    // The window exists and is writable, but no classification ever gave it a
    // container identity (the reachable Space-transition case).
    for _ in 0..3 {
        host.apply_pending_rule_move(WindowId(2), &rule, &displays);
    }

    assert_eq!(
        host.rule_decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Failed)
    );
    assert_eq!(
        host.rule_decisions
            .get(WindowId(2))
            .and_then(RuleDecision::detail),
        Some("window has no container identity yet; gave up after 3 reconcile ticks")
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
}

#[test]
fn an_unreadable_window_display_spends_the_bounded_retry_and_fails() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(scenario, RuleSet::empty());
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    assert!(host.engine.managed_window_ids().contains(&WindowId(2)));
    let rule = RuleRef {
        index: 1,
        name: None,
        action: RuleAction::Slot { index: slot(1) },
    };
    host.rule_decisions.insert(
        WindowId(2),
        RuleDecision::Matched {
            rule: rule.clone(),
            application: RuleApplication::Pending,
            detail: None,
        },
    );

    // No display inventory at all: the Slot target cannot name a display.
    for _ in 0..3 {
        host.apply_pending_rule_move(WindowId(2), &rule, &[]);
    }

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
    let detail = host
        .rule_decisions
        .get(WindowId(2))
        .and_then(RuleDecision::detail)
        .unwrap_or_default();
    assert!(detail.contains("display is unreadable"), "{detail}");
}

#[test]
fn an_unreadable_space_id_inventory_defers_and_a_readable_absence_fails() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Space {
                target: RuleSpaceTarget::Id(SpaceId(9)),
                follow: false,
                floating: false,
            },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    desktop.state().borrow_mut().displays[0].spaces = None;

    host.sync_windows();
    let decision = host.rule_decisions.get(WindowId(2)).unwrap();
    assert_eq!(decision.application(), Some(RuleApplication::Deferred));
    assert!(
        decision
            .detail()
            .is_some_and(|detail| detail.contains("unreadable")),
        "{:?}",
        decision.detail()
    );
    assert!(desktop.state().borrow().space_moves.is_empty());

    // A readable inventory that lists neither Space #9 is a real absence.
    desktop.state().borrow_mut().displays[0].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::UserDesktop,
        },
    ]);
    host.sync_windows();
    assert_eq!(
        host.rule_decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Failed)
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason.contains("does not exist")),
        "{:?}",
        rule_diagnostic_reasons(&diagnostics)
    );
}

#[test]
fn a_failed_space_and_floating_action_rolls_the_floating_override_back() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Space {
                target: RuleSpaceTarget::Index(9),
                follow: false,
                floating: true,
            },
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();

    assert_eq!(
        rule_application(&host, WindowId(2)),
        Some(RuleApplication::Failed)
    );
    assert_eq!(
        host.engine.rule_class_override(WindowId(2)),
        None,
        "a failed action leaves no part of itself behind"
    );

    // The next classification is the classifier's, not the rule's.
    host.sync_windows();
    assert_eq!(managed_layers(&host, WindowId(2)), (true, false));
}

#[test]
fn a_user_move_during_deferred_wins_before_the_window_becomes_writable() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    let mut fullscreen = scripted_window(2);
    fullscreen.is_full_screen = true;
    desktop.state().borrow_mut().windows.push(fullscreen);
    host.sync_windows();
    assert_eq!(
        host.rule_decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Deferred)
    );

    // The user moves the window to an unrelated Space while it is still
    // unwritable; the rule must not pull it to the target later.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(9)]);
    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_full_screen = false;
    host.sync_windows();

    assert_eq!(
        host.rule_decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::UserOverridden)
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "the deferred action never dispatches after the user move"
    );
}

#[test]
fn a_background_space_window_never_gets_a_decision_or_first_seen_claim() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                first_window_of_app: Some(true),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    let background = scripted_window(2);
    let shared_pid = background.window.pid;
    let mut visible = scripted_window(3);
    visible.window.pid = shared_pid;
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        // A platform adapter that enumerates every window and leaves the
        // Space decision to the caller.
        state.ignore_display_space_filter = true;
        state.windows.push(background);
        state.windows.push(visible);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
        state.window_spaces.insert(WindowId(3), vec![SpaceId(1)]);
    }
    host.sync_windows();

    assert!(
        !host.rule_decisions.contains(WindowId(2)),
        "a window on a background Space is not a rule candidate"
    );
    assert_eq!(
        host.first_window_by_pid.get(&shared_pid),
        Some(&WindowId(3)),
        "the background window never claims first-seen only to make the visible one miss"
    );
    assert_eq!(managed_layers(&host, WindowId(3)), (false, true));
}

#[test]
fn a_space_transition_does_not_make_an_untouched_rule_look_user_overridden() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    let mut fullscreen = scripted_window(2);
    fullscreen.is_full_screen = true;
    desktop.state().borrow_mut().windows.push(fullscreen);
    // A transition reports the leaving Space first, then the visible one.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2), SpaceId(1)]);
    host.sync_windows();
    assert_eq!(
        host.rule_decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::Deferred)
    );

    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_full_screen = false;
    host.sync_windows();

    assert_ne!(
        host.rule_decisions
            .get(WindowId(2))
            .and_then(RuleDecision::application),
        Some(RuleApplication::UserOverridden),
        "the leaving Space in a transition is not a user move"
    );
}

#[test]
fn a_follow_verification_failure_restores_the_source_space() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(scenario, RuleSet::empty());
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();

    // A confirmed move is already committed; only the follow verification
    // fails because the live membership read does not answer.
    let source_space = SpaceId(1);
    let target_space = SpaceId(2);
    host.engine.ensure_space(target_space);
    let (_, container) = host
        .engine
        .window_container_id(WindowId(2))
        .expect("the classified window has a container");
    let _ = host.engine.move_container_to_space(
        source_space,
        target_space,
        container,
        Rect::default(),
        false,
    );
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![target_space]);
    desktop
        .state()
        .borrow_mut()
        .unreadable_window_spaces
        .insert(WindowId(2));
    let display = desktop.state().borrow().displays[0].clone();

    let followed =
        host.follow_rule_move(WindowId(2), source_space, &display, target_space, &display);

    assert!(!followed, "the verification did not confirm the window");
    assert_eq!(
        desktop.state().borrow().current_space,
        source_space,
        "a failed follow verification restores the source display"
    );
    assert_eq!(host.engine.current_space(), Some(source_space));
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(target_space),
        "restoring the display never undoes the confirmed move"
    );
}

#[test]
fn rules_explain_reports_the_matched_rule_and_matches_the_dump() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "scripted-floats",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();

    let explain = host.explain_rule_window(WindowId(2));
    assert_eq!(explain.exists, Some(true));
    assert!(explain.managed);
    assert!(explain.rules_enabled);
    assert!(!explain.undone);
    let decision = explain.decision.expect("a decision was recorded");
    assert_eq!(
        decision.rule,
        Some(spool_ipc::DumpRule {
            index: 1,
            name: Some("scripted-floats".into()),
            action: "floating".into(),
        })
    );
    assert_eq!(decision.application.as_deref(), Some("applied"));
    let facts = explain.facts.expect("live facts are readable");
    assert_eq!(facts.app_name.value.as_deref(), Some("Scripted"));
    assert!(
        facts.bundle_id.known,
        "the scripted pid answers a readable (absent) bundle id"
    );
    assert_eq!(facts.bundle_id.value, None);

    // The `rule` field in `status --windows` is the same decision.
    let dump = host.dump_snapshot();
    let window = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 2)
        .expect("the floating window is in the dump");
    assert_eq!(window.rule, decision.rule);
    assert_eq!(
        window.rule_application.as_deref(),
        decision.application.as_deref()
    );
}

#[test]
fn rules_explain_distinguishes_no_match_unmanaged_not_found_and_unreadable() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![window_rule(
            RuleMatch {
                bundle_id: Some("com.example.never".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();

    // A window that existed at startup was never adopted: the Decision says
    // so, and `status --windows` prints the same terminal state.
    let existing = host.explain_rule_window(WindowId(1));
    assert!(matches!(
        &existing.decision,
        Some(spool_ipc::RuleDecisionReport {
            rule: None,
            application: Some(application),
            ..
        }) if application == "notAdopted"
    ));
    assert!(
        existing
            .notes
            .iter()
            .any(|note| note.contains("adoptExisting=false")),
        "{:?}",
        existing.notes
    );
    let dump = host.dump_snapshot();
    let existing_row = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 1)
        .expect("the baseline window is managed");
    assert_eq!(existing_row.rule_application.as_deref(), Some("notAdopted"));

    let evaluated = host.explain_rule_window(WindowId(2));
    assert!(matches!(
        &evaluated.decision,
        Some(spool_ipc::RuleDecisionReport {
            rule: None,
            application: None,
            ..
        })
    ));
    assert!(
        !evaluated
            .notes
            .iter()
            .any(|note| note.contains("adoptExisting=false")),
        "a new window was evaluated normally: {:?}",
        evaluated.notes
    );

    let missing = host.explain_rule_window(WindowId(999));
    assert_eq!(missing.exists, Some(false));
    assert!(!missing.managed);
    assert!(missing.facts.is_none());

    desktop
        .state()
        .borrow_mut()
        .unreadable_live_windows
        .insert(WindowId(2));
    let unreadable = host.explain_rule_window(WindowId(2));
    assert_eq!(unreadable.exists, None, "an unreadable read is not absence");
    assert!(unreadable.facts.is_none());
    assert!(
        unreadable
            .notes
            .iter()
            .any(|note| note.contains("unreadable")),
        "{:?}",
        unreadable.notes
    );
}

fn moved_window_host(
    scenario: ScriptedScenario,
    desktop: &ScriptedDesktop,
) -> EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics> {
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "send-to-two",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows();
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(2)),
        "fixture: the rule move is committed"
    );
    host
}

#[test]
fn rules_undo_moves_a_rule_moved_window_back_and_clears_its_state() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = moved_window_host(scenario, &desktop);
    assert!(host.rule_decisions.contains(WindowId(2)));
    desktop.state().borrow_mut().move_applies_membership = true;

    let report = host.undo_rule_window(WindowId(2));

    assert_eq!(report.outcome, "moved");
    assert_eq!(report.target_space, Some(1));
    assert_eq!(report.from_space, Some(2));
    assert!(report.cleared_decision);
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(1)),
        "engine membership follows the confirmed platform move"
    );
    assert_eq!(
        desktop.state().borrow().window_spaces.get(&WindowId(2)),
        Some(&vec![SpaceId(1)]),
        "the platform was asked to move the window back"
    );
    assert_eq!(
        host.rule_decisions.get(WindowId(2)),
        Some(&RuleDecision::Undone),
        "the Decision ledger owns the terminal undone state"
    );
    let explain = host.explain_rule_window(WindowId(2));
    assert!(explain.undone);
    assert_eq!(
        explain
            .decision
            .as_ref()
            .and_then(|decision| decision.application.as_deref()),
        Some("undone")
    );
    assert!(explain.decision.as_ref().is_some_and(|d| d.rule.is_none()));
    let dump = host.dump_snapshot();
    let row = dump
        .displays
        .iter()
        .flat_map(|display| &display.spaces)
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == 2)
        .expect("the returned window is managed");
    assert_eq!(row.rule_application.as_deref(), Some("undone"));
    assert!(row.rule.is_none());

    // A second undo is an explicit no-op instead of a second move.
    let moves_after_first = desktop.state().borrow().space_moves.len();
    let second = host.undo_rule_window(WindowId(2));
    assert_eq!(second.outcome, "alreadyVisible");
    assert!(!second.cleared_decision);
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        moves_after_first
    );

    // The still-matching rule must not move the window straight back.
    host.sync_windows();
    host.sync_windows();
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        moves_after_first
    );
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(1)));
}

#[test]
fn rules_undo_reports_partial_when_the_engine_commit_fails() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = moved_window_host(scenario, &desktop);
    // Make the engine believe the window is already home while the platform
    // still reports it on the target Space. The platform move then succeeds
    // but the same-Space engine commit is rejected.
    let (engine_space, container) = host
        .engine
        .window_container_id(WindowId(2))
        .expect("the rule move gave the window a container");
    assert_eq!(engine_space, SpaceId(2));
    let frame = desktop.state().borrow().displays[0].visible_frame;
    assert!(matches!(
        host.engine
            .move_container_to_space(SpaceId(2), SpaceId(1), container, frame, false),
        spool_domain::ContainerSpaceMoveOutcome::Moved
    ));
    desktop.state().borrow_mut().move_applies_membership = true;

    let report = host.undo_rule_window(WindowId(2));

    assert_eq!(
        report.outcome, "partial",
        "a failed engine commit is not a clean move: {report:?}"
    );
    assert!(
        report
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("engine membership")),
        "{report:?}"
    );
    assert_eq!(
        desktop.state().borrow().window_spaces.get(&WindowId(2)),
        Some(&vec![SpaceId(1)]),
        "the platform move itself did land"
    );
    assert_eq!(
        host.rule_decisions.get(WindowId(2)),
        Some(&RuleDecision::Undone)
    );
}

#[test]
fn rules_undo_does_not_need_a_session_decision() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = moved_window_host(scenario, &desktop);
    // Simulate a daemon restart: the Decision ledger is empty, the window is
    // still on another Space.
    host.rule_decisions.remove(WindowId(2));
    host.rule_move_attempts.remove(&WindowId(2));
    desktop.state().borrow_mut().move_applies_membership = true;

    let report = host.undo_rule_window(WindowId(2));

    assert_eq!(report.outcome, "moved");
    assert!(!report.cleared_decision);
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(1)));
    assert_eq!(
        host.rule_decisions.get(WindowId(2)),
        Some(&RuleDecision::Undone)
    );
}

#[test]
fn rules_undo_works_on_a_fresh_host_and_still_matching_rule() {
    // A fresh daemon (no Decision, no engine container) against the state a
    // previous session left: the window sits on another Space.
    let scenario = scripted_scenario(&[1, 2]);
    let desktop = scenario.desktop.clone();
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    desktop.state().borrow_mut().move_applies_membership = true;
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "send-to-two",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows();
    // adoptExisting=false leaves the pre-existing window unadopted.
    assert_eq!(
        host.rule_decisions.get(WindowId(2)),
        Some(&RuleDecision::NotAdopted)
    );

    let report = host.undo_rule_window(WindowId(2));

    assert_eq!(report.outcome, "moved");
    assert_eq!(
        desktop.state().borrow().window_spaces.get(&WindowId(2)),
        Some(&vec![SpaceId(1)])
    );
    assert_eq!(
        host.rule_decisions.get(WindowId(2)),
        Some(&RuleDecision::Undone)
    );
    // The rule still matches the window, but the terminal Undone state keeps
    // it from moving again after the reconcile adopts the visible Space.
    let moves = desktop.state().borrow().space_moves.len();
    host.sync_windows();
    host.sync_windows();
    assert_eq!(desktop.state().borrow().space_moves.len(), moves);
    assert_eq!(host.engine.window_space(WindowId(2)), Some(SpaceId(1)));
}

#[test]
fn rules_undo_clears_a_rule_class_override_without_moving_the_window() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "scripted-floats",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    assert_eq!(
        host.engine.rule_class_override(WindowId(2)),
        Some(WindowClass::Floating)
    );

    let report = host.undo_rule_window(WindowId(2));

    assert_eq!(report.outcome, "alreadyVisible");
    assert!(report.cleared_decision);
    assert!(report.cleared_class_override);
    assert_eq!(host.engine.rule_class_override(WindowId(2)), None);
    assert_eq!(
        host.rule_decisions.get(WindowId(2)),
        Some(&RuleDecision::Undone)
    );
}

// ---- Window rules: startup adoption (ticket 06) -------------------------

#[test]
fn adopt_existing_true_adopts_a_visible_startup_window_once() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![named_rule(
            "send-to-two",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows();

    // The window existed before the daemon started, and the rule dispatched a
    // move for it exactly like it would for a new window.
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(1)], SpaceId(2))]
    );
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Pending)
    );
    assert_eq!(
        dump_rule_source(&host, WindowId(1)).as_deref(),
        Some("startup")
    );
    let fields = startup_adoption_fields(&diagnostics).expect("baseline diagnostic");
    assert_eq!(
        fields.get("adoptExisting").map(String::as_str),
        Some("true")
    );
    assert_eq!(fields.get("evaluated").map(String::as_str), Some("1"));
    assert_eq!(fields.get("notAdopted").map(String::as_str), Some("0"));

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1), vec![SpaceId(2)]);
    host.sync_windows();
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.engine.window_space(WindowId(1)), Some(SpaceId(2)));

    // One Decision, never replayed: later ticks do not dispatch again.
    host.sync_windows();
    host.sync_windows();
    assert_eq!(desktop.state().borrow().space_moves.len(), 1);

    let explain = host.explain_rule_window(WindowId(1));
    assert_eq!(explain.source.as_deref(), Some("startup"));
    assert!(
        explain
            .notes
            .iter()
            .any(|note| note.contains("adopted at startup")),
        "{:?}",
        explain.notes
    );
}

#[test]
fn adopt_existing_false_leaves_startup_windows_to_the_classifier() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "ignore-scripted",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Ignore,
        )]),
    );
    host.start();
    host.sync_windows();

    // The safe default: an existing window never enters the rule pipeline.
    assert_eq!(
        host.rule_decisions.get(WindowId(1)),
        Some(&RuleDecision::NotAdopted)
    );
    assert_eq!(host.engine.rule_class_override(WindowId(1)), None);
    assert_eq!(managed_layers(&host, WindowId(1)), (true, false));
    assert_eq!(
        host.rule_decisions.get(WindowId(1)),
        Some(&RuleDecision::NotAdopted)
    );
    assert_eq!(
        dump_rule_source(&host, WindowId(1)).as_deref(),
        Some("startup")
    );

    // A window that appears afterwards is adjudicated normally.
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(2));
    host.sync_windows();
    assert_eq!(
        host.engine.rule_class_override(WindowId(2)),
        Some(WindowClass::Ignored)
    );
    assert_eq!(
        decision_application(&host, WindowId(2)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(
        host.explain_rule_window(WindowId(2)).source.as_deref(),
        Some("new"),
        "a window that appeared after startup is labelled as new"
    );
}

#[test]
fn adopt_existing_true_does_not_adopt_a_window_outside_the_visible_space() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        let mut background = scripted_window(2);
        background.window.is_on_screen = false;
        state.windows.push(background);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(2)]);
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![named_rule(
            "scripted-floats",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            RuleAction::Floating,
        )]),
    );
    host.start();
    host.sync_windows();

    assert_eq!(
        host.engine.rule_class_override(WindowId(1)),
        Some(WindowClass::Floating)
    );
    // ADR-0034: a window on another Space has no current AX facts, so the
    // startup pass does not adopt it and never guesses its Space.
    assert_eq!(
        host.rule_decisions.get(WindowId(2)),
        Some(&RuleDecision::NotAdopted)
    );
    assert_eq!(host.engine.rule_class_override(WindowId(2)), None);
    assert!(
        !host.engine.managed_window_ids().contains(&WindowId(2)),
        "a background-Space window is not managed on startup"
    );
    let fields = startup_adoption_fields(&diagnostics).expect("baseline diagnostic");
    assert_eq!(fields.get("evaluated").map(String::as_str), Some("1"));
    assert_eq!(fields.get("notAdopted").map(String::as_str), Some("1"));

    let explain = host.explain_rule_window(WindowId(2));
    assert_eq!(explain.source.as_deref(), Some("startup"));
    assert!(
        explain
            .notes
            .iter()
            .any(|note| note.contains("ADR-0034") && note.contains("not adopted")),
        "{:?}",
        explain.notes
    );

    // Visiting that Space later does not retroactively adopt it.
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.current_space = SpaceId(2);
        state.displays[0].current_space = Some(SpaceId(2));
        // WindowServer marks a window on-screen again when its Space becomes
        // visible; ADR-0034 gives it current facts at that point.
        state.windows[1].window.is_on_screen = true;
    }
    host.sync_windows();
    assert_eq!(
        host.rule_decisions.get(WindowId(2)),
        Some(&RuleDecision::NotAdopted)
    );
    assert_eq!(
        host.engine.window_space(WindowId(2)),
        Some(SpaceId(2)),
        "the window is classified normally once its Space is visible"
    );
    assert_eq!(
        host.engine.rule_class_override(WindowId(2)),
        None,
        "a normal classification never runs the rule that was not adopted"
    );
}

#[test]
fn adopt_existing_true_defers_a_minimized_startup_window_without_waking_it() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let diagnostics = scenario.diagnostics.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        let mut minimized = scripted_window(1);
        minimized.is_minimized = true;
        minimized.window.is_on_screen = false;
        state.windows.push(minimized);
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                minimized: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows();

    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Deferred)
    );
    assert!(
        rule_diagnostic_reasons(&diagnostics)
            .iter()
            .any(|reason| reason == "window is not writable yet")
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(
        writer.writes().borrow().is_empty(),
        "startup adoption never wakes, parks or writes a minimized window"
    );
    assert!(
        desktop.state().borrow().windows[0].is_minimized,
        "the rule never restores the minimized window itself"
    );

    // Restoring it makes the deferred action dispatch exactly once.
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.windows[0].is_minimized = false;
        state.windows[0].window.is_on_screen = true;
    }
    host.sync_windows();
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(1)], SpaceId(2))]
    );
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1), vec![SpaceId(2)]);
    host.sync_windows();
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Applied)
    );
    host.sync_windows();
    assert_eq!(
        desktop.state().borrow().space_moves.len(),
        1,
        "a restored window is retried once, not on every tick"
    );
}

#[test]
fn adopt_existing_true_defers_a_fullscreen_startup_window_without_exiting_it() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        let mut fullscreen = scripted_window(1);
        fullscreen.is_full_screen = true;
        state.windows.push(fullscreen);
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                fullscreen: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows();

    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Deferred)
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(
        writer.writes().borrow().is_empty(),
        "Spool never exits full screen or writes the window to satisfy a rule"
    );
    assert!(
        desktop.state().borrow().windows[0].is_full_screen,
        "the rule never leaves full screen on its own"
    );

    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.windows[0].is_full_screen = false;
    }
    host.sync_windows();
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(1)], SpaceId(2))]
    );
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1), vec![SpaceId(2)]);
    host.sync_windows();
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Applied)
    );
    host.sync_windows();
    assert_eq!(desktop.state().borrow().space_moves.len(), 1);
}

#[test]
fn a_fullscreen_startup_window_retries_after_leaving_its_fullscreen_space() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        let mut fullscreen = scripted_window(1);
        fullscreen.is_full_screen = true;
        state.windows.push(fullscreen);
        state.window_spaces.insert(WindowId(1), vec![SpaceId(3)]);
        // A real fullscreen window lives on its own fullscreen Space, which is
        // the display's current Space while it is fullscreen.
        state.displays[0].spaces = Some(vec![
            SpaceInfo {
                id: SpaceId(1),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(2),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(3),
                kind: SpaceType::FullscreenApp,
            },
        ]);
        state.displays[0].current_space = Some(SpaceId(3));
        state.current_space = SpaceId(3);
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                fullscreen: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows();
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Deferred)
    );
    assert!(desktop.state().borrow().space_moves.is_empty());

    // Leaving full screen returns the window to its user Space. That is the
    // transition the rule waited for, not a user move: the retry must land.
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.windows[0].is_full_screen = false;
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        state.displays[0].current_space = Some(SpaceId(1));
        state.current_space = SpaceId(1);
    }
    host.sync_windows();
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(1)], SpaceId(2))],
        "the deferred action retries once the fullscreen transition lands"
    );

    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1), vec![SpaceId(2)]);
    host.sync_windows();
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Applied)
    );
    assert_eq!(host.engine.window_space(WindowId(1)), Some(SpaceId(2)));
    host.sync_windows();
    assert_eq!(desktop.state().borrow().space_moves.len(), 1);
}

#[test]
fn a_startup_window_with_unreadable_membership_resolves_against_the_visible_space() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        for id in [1u32, 2] {
            let mut minimized = scripted_window(id);
            minimized.is_minimized = true;
            minimized.window.is_on_screen = false;
            state.windows.push(minimized);
        }
        // The baseline cannot read where either window lives.
        state.unreadable_window_spaces.insert(WindowId(1));
        state.unreadable_window_spaces.insert(WindowId(2));
        // The platform adapter enumerates every window and leaves the Space
        // decision to the caller, so the hidden window reaches the rule
        // candidate filter instead of being dropped by display scoping.
        state.ignore_display_space_filter = true;
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                minimized: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows();

    assert!(
        !host.rule_decisions.contains(WindowId(1)) && !host.rule_decisions.contains(WindowId(2)),
        "an unreadable startup membership records no Decision"
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
    let fields = startup_adoption_fields(&diagnostics).expect("baseline diagnostic");
    assert_eq!(
        fields.get("membershipUnreadable").map(String::as_str),
        Some("2")
    );

    // Once readable, each window resolves against the visible Space: the
    // hidden one closes as notAdopted even though it is minimized, the
    // visible one is adopted like any startup window.
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.unreadable_window_spaces.clear();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(2)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(1)]);
    }
    host.sync_windows();
    assert_eq!(
        host.rule_decisions.get(WindowId(1)),
        Some(&RuleDecision::NotAdopted)
    );
    assert_eq!(
        decision_application(&host, WindowId(2)),
        Some(RuleApplication::Deferred)
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "neither resolution may move a window that is still minimized"
    );
}

#[test]
fn adopt_existing_true_defers_a_hidden_startup_window_until_it_is_unhidden() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        let mut hidden = scripted_window(1);
        hidden.is_hidden = true;
        hidden.window.is_on_screen = false;
        state.windows.push(hidden);
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows();

    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Deferred)
    );
    assert!(desktop.state().borrow().space_moves.is_empty());
    assert!(
        writer.writes().borrow().is_empty(),
        "startup adoption never changes a hidden window's state to apply a rule"
    );

    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.windows[0].is_hidden = false;
        state.windows[0].window.is_on_screen = true;
    }
    host.sync_windows();
    assert_eq!(
        desktop.state().borrow().space_moves,
        vec![(vec![WindowId(1)], SpaceId(2))]
    );
}

#[test]
fn a_user_move_during_a_deferred_startup_adoption_wins() {
    let scenario = scripted_scenario(&[]);
    let desktop = scenario.desktop.clone();
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        let mut minimized = scripted_window(1);
        minimized.is_minimized = true;
        minimized.window.is_on_screen = false;
        state.windows.push(minimized);
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
    }
    let mut host = host_with_scripted_rules(
        scenario,
        startup_rule_set(vec![window_rule(
            RuleMatch {
                minimized: Some(true),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();
    host.sync_windows();
    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Deferred)
    );

    // The user acts on the window while the rule waits: it lands on a Space
    // neither the rule nor the startup origin names, then becomes writable.
    {
        let desktop_state = desktop.state();
        let mut state = desktop_state.borrow_mut();
        state.window_spaces.insert(WindowId(1), vec![SpaceId(9)]);
        state.windows[0].is_minimized = false;
        state.windows[0].window.is_on_screen = true;
    }
    host.sync_windows();

    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::UserOverridden)
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "the deferred startup adoption never overrides the user"
    );
}

#[test]
fn rule_diagnostics_emit_one_line_per_episode_and_never_a_title() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let mut host = host_with_scripted_rules(
        scenario,
        rule_set(vec![named_rule(
            "send-to-two",
            RuleMatch {
                app_name: Some("Scripted".into()),
                ..Default::default()
            },
            space_index_action(2),
        )]),
    );
    host.start();

    // Episode 1: deferred (fullscreen), then applied once writable.
    let mut fullscreen = scripted_window(2);
    fullscreen.is_full_screen = true;
    desktop.state().borrow_mut().windows.push(fullscreen);
    host.sync_windows();
    desktop
        .state()
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .is_full_screen = false;
    host.sync_windows();
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(2), vec![SpaceId(2)]);
    host.sync_windows();

    // Episode 2: a move that never confirms ends in exactly one failure.
    desktop
        .state()
        .borrow_mut()
        .windows
        .push(scripted_window(3));
    for _ in 0..3 {
        host.sync_windows();
    }
    // Repeated ticks add no diagnostic.
    host.sync_windows();
    host.sync_windows();

    let decisions = rule_diagnostics(&diagnostics);
    let rendered = decisions
        .iter()
        .map(|event| {
            (
                event.fields.get("window").cloned().unwrap_or_default(),
                event.fields.get("result").cloned().unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        rendered,
        vec![
            ("2".into(), "deferred".into()),
            ("2".into(), "applied".into()),
            ("3".into(), "failed".into()),
        ],
        "{decisions:?}"
    );
    for event in &decisions {
        assert!(
            event
                .fields
                .values()
                .all(|value| !value.contains("Scripted 2") && !value.contains("Scripted 3")),
            "window titles never enter diagnostic bodies: {event:?}"
        );
    }
}

#[test]
fn application_launch_attaches_observation_in_the_launch_batch() {
    let (mut host, _world, _diagnostics, observer) = host_with_state_and_config_and_observer(
        LayoutConfig::default(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
        TestObserver::default(),
    );

    host.on_system_event(SystemEvent::ApplicationLaunched(ProcessId(4242)));

    assert_eq!(
        *observer.event_calls.borrow(),
        vec![ProcessId(4242)],
        "a launch must attach the observer before the first window exists"
    );
    let mark = host
        .scheduler
        .take_for_tick()
        .expect("the launch still schedules the settled reconcile");
    assert!(
        mark.contains(spool_domain::DirtyReason::ApplicationLaunched),
        "registration must not replace the launch dirty mark"
    );
}

#[test]
fn application_activation_retries_observation() {
    let (mut host, _world, _diagnostics, observer) = host_with_state_and_config_and_observer(
        LayoutConfig::default(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
        TestObserver::default(),
    );

    host.on_system_event(SystemEvent::ApplicationActivated(ProcessId(4343)));

    assert_eq!(
        *observer.event_calls.borrow(),
        vec![ProcessId(4343)],
        "activation is the retry point for a failed launch registration"
    );
}

#[test]
fn failed_application_observation_is_diagnosed_with_its_polling_fallback() {
    let observer = TestObserver::default();
    observer
        .event_failures
        .borrow_mut()
        .insert(ProcessId(4242), "AXObserverCreate failed".into());
    let (mut host, _world, diagnostics, _observer) = host_with_state_and_config_and_observer(
        LayoutConfig::default(),
        Box::new(TestStandIns::default()),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
        observer,
    );

    host.on_system_event(SystemEvent::ApplicationLaunched(ProcessId(4242)));

    let events = diagnostics.0.borrow();
    let failure = events
        .iter()
        .find(|event| event.message == "window observation could not be established")
        .expect("a failed registration must be diagnosed");
    assert_eq!(failure.fields.get("pid").map(String::as_str), Some("4242"));
    assert_eq!(
        failure.fields.get("fallback").map(String::as_str),
        Some("sessionWindowSetPoll"),
        "the diagnostic must name how the application is still covered"
    );
}

#[test]
fn an_application_that_undoes_the_fast_path_write_is_reasserted_and_then_hands_off() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();

    let window_id = WindowId(3);
    let default_frame = Rect::new(250.0, 180.0, 720.0, 520.0);
    add_appeared_window(&world, window_id, default_frame, vec![SpaceId(7)]);
    let display = host.target_display().unwrap().visible_frame;
    host.on_window_fact(WindowFactChange::Appeared(window_id));
    let target = expected_target_frame(&host.engine, window_id, display);
    assert_eq!(world.borrow().frames.get(&window_id), Some(&target));
    let writes_after_fast_path = writes_to_window(&world, window_id);

    // A newly launched application's opening animation restores its default
    // frame after the fast-path write and posts no further notification.
    world.borrow_mut().frames.insert(window_id, default_frame);
    let mut clock = std::time::Instant::now();
    let mut later = || {
        clock += Duration::from_secs(1);
        clock
    };
    host.confirm_appeared_writes(later());
    assert_eq!(
        writes_to_window(&world, window_id),
        writes_after_fast_path + 1,
        "the confirmation re-asserts the settled target"
    );
    assert_eq!(world.borrow().frames.get(&window_id), Some(&target));

    // The first confirmation can still race the animation, so one more loss
    // gets one more attempt.
    world.borrow_mut().frames.insert(window_id, default_frame);
    host.confirm_appeared_writes(later());
    assert_eq!(
        writes_to_window(&world, window_id),
        writes_after_fast_path + 2
    );

    // A third loss is diagnosed and handed back to the reconcile instead of
    // rewriting the frame forever.
    world.borrow_mut().frames.insert(window_id, default_frame);
    host.confirm_appeared_writes(later());
    assert_eq!(
        writes_to_window(&world, window_id),
        writes_after_fast_path + 2,
        "confirmation attempts are bounded"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.fields.get("reason").map(String::as_str) == Some("frame not retained")
        }),
        "an application that keeps rejecting its target must be diagnosed"
    );
}

#[test]
fn a_deferred_window_that_becomes_writable_in_the_rule_target_space_is_applied() {
    let scenario = scripted_scenario(&[1]);
    let desktop = scenario.desktop.clone();
    let rule = window_rule(
        RuleMatch {
            app_name: Some("Scripted".into()),
            ..Default::default()
        },
        space_index_action(2),
    );
    let rule_ref = RuleRef {
        index: 0,
        name: rule.name.clone(),
        action: rule.action,
    };
    // Classify the window before the rule exists, so the deferred action has a
    // container and the setup itself never dispatches the rule's move.
    let mut host = host_with_scripted_rules(scenario, RuleSet::empty());
    host.start();
    host.sync_windows();
    assert_eq!(managed_layers(&host, WindowId(1)), (true, false));
    host.set_rule_set(startup_rule_set(vec![rule]));

    // The rule was decided while the window waited; the origin is the Space it
    // was managed in.
    host.rule_decisions.insert(
        WindowId(1),
        RuleDecision::Matched {
            rule: rule_ref.clone(),
            application: RuleApplication::Deferred,
            detail: None,
        },
    );
    host.remember_rule_move_origin(WindowId(1), Some(SpaceId(1)));

    // The window becomes writable already in the rule's target Space: the app
    // or the WindowServer restored it there, not this rule's dispatch.
    desktop
        .state()
        .borrow_mut()
        .window_spaces
        .insert(WindowId(1), vec![SpaceId(2)]);
    let displays = desktop.displays().unwrap();
    host.apply_pending_rule_move(WindowId(1), &rule_ref, &displays);

    assert_eq!(
        decision_application(&host, WindowId(1)),
        Some(RuleApplication::Applied),
        "a window restored straight into the rule's target Space satisfies the action"
    );
    assert!(
        desktop.state().borrow().space_moves.is_empty(),
        "the rule never needed to write a Space move"
    );
    assert_eq!(
        rule_application(&host, WindowId(1)),
        Some(RuleApplication::Applied)
    );
}
// ---------------------------------------------------------------------------
// Ticket 07: a native fullscreen Space takes over one display only.
//
// The fixture is two fake displays. The left one keeps a user desktop (Space
// 1); the right one is showing a native fullscreen Space (Space 2). The
// fullscreen Space is Visible — a display reports it as `current_space` — but
// it is not Managed: no adopt, no layout, no handles, no focus, no engine
// current Space.
// ---------------------------------------------------------------------------

/// The two-display fixture for ticket 07: `left` shows user desktop Space 1,
/// `right` shows native fullscreen Space 2 (and lists both, like SkyLight).
fn displays_with_a_fullscreen_sibling() -> Vec<DisplayInfo> {
    let mut displays = two_display_visible_spaces();
    displays[1].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(1),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(2),
            kind: SpaceType::FullscreenApp,
        },
    ]);
    displays[1].current_space = Some(SpaceId(2));
    displays
}

/// Checkbox 1 + 2: a window on the fullscreen Space joins no chain and no
/// floating layer, and the sibling display's own window is still adopted and
/// laid out on the sibling display's `visibleFrame`.
///
/// The fullscreen window deliberately does *not* report the per-window
/// full-screen flag: the Space's own kind is what must keep it out, so this
/// test fails if the adoption rule only leaned on `is_full_screen`.
#[test]
fn a_fullscreen_sibling_still_tiles_the_other_display() {
    let tiled = WindowId(51);
    let fullscreen = WindowId(52);
    let (mut host, world, diagnostics) = host_with_state();
    let displays = displays_with_a_fullscreen_sibling();
    let fullscreen_window = window_on_display(&displays[1], fullscreen);
    let tiled_window = window_on_display(&displays[0], tiled);
    world.borrow_mut().windows = vec![tiled_window.clone(), fullscreen_window.clone()];
    record_frames(&world, &tiled_window);
    record_frames(&world, &fullscreen_window);
    world.borrow_mut().spaces =
        HashMap::from([(tiled, vec![SpaceId(1)]), (fullscreen, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays.clone();
    // The platform enumerates by CG bounds, not by Space ownership (§2.1).
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;
    let fullscreen_frame_before = world.borrow().frames[&fullscreen];

    host.start();

    assert_eq!(
        host.engine.window_space(tiled),
        Some(SpaceId(1)),
        "the sibling display's user desktop still adopts its window"
    );
    assert_eq!(
        host.engine.window_space(fullscreen),
        None,
        "a window on a native fullscreen Space is never managed (§6.2)"
    );
    assert!(
        !host
            .engine
            .initialized_spaces()
            .into_iter()
            .any(|space| host.engine.contains_window_in_space(space, fullscreen)),
        "the fullscreen window appears in no chain and no floating layer"
    );
    let tiled_frame = world.borrow().frames[&tiled];
    assert!(
        frame_contains_point(
            displays[0].visible_frame,
            Point::new(tiled_frame.origin.x + 1.0, tiled_frame.origin.y + 1.0)
        ),
        "the sibling window is laid out inside the left display: {tiled_frame:?}"
    );
    assert_eq!(
        world.borrow().frames[&fullscreen],
        fullscreen_frame_before,
        "Spool writes no geometry for a fullscreen window it does not manage"
    );
    assert!(
        !diagnostics.0.borrow().iter().any(|event| {
            event.message == "window on a Space that is not visible"
                && event.fields.get("window") == Some(&fullscreen.0.to_string())
        }),
        "a window on a native fullscreen Space is excluded by design, not \
         diagnosed as an unmanaged window on every pass: {:?}",
        diagnostics.0.borrow()
    );
}

/// Checkbox 3: one display entering native fullscreen does not pause the
/// engine. Pause still comes only from the user switch or Stage Manager (Q8).
#[test]
fn one_display_in_fullscreen_does_not_pause_the_engine() {
    let (mut host, world, _) = host_with_state();
    let displays = displays_with_a_fullscreen_sibling();
    let window = window_on_display(&displays[0], WindowId(53));
    world.borrow_mut().windows = vec![window.clone()];
    record_frames(&world, &window);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(53), vec![SpaceId(1)]);
    world.borrow_mut().displays = displays;

    host.start();

    assert_eq!(
        host.engine.pause_reason(),
        None,
        "a fullscreen Space is a per-display fact, not a global pause (Q8)"
    );
    assert!(
        host.engine.effective_tiling_enabled(),
        "the engine keeps tiling the sibling display"
    );
}

/// Checkbox 4 + §6.4: `focusDisplay` aimed at a display showing a native
/// fullscreen Space moves only the pointer. It must not point the engine at
/// the fullscreen Space, activate anything, switch any display's Space, or
/// lay anything out.
#[test]
fn focus_display_on_a_fullscreen_sibling_moves_only_the_pointer() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().windows = Vec::new();
    world.borrow_mut().spaces = HashMap::new();
    world.borrow_mut().displays = displays_with_a_fullscreen_sibling();
    host.start();
    let engine_space_before = host.engine.current_space();
    let display_spaces_before = world
        .borrow()
        .displays
        .iter()
        .map(|display| display.current_space)
        .collect::<Vec<_>>();
    let switches_before = world.borrow().space_switch_requests.len();
    let writes_before = world.borrow().writes;
    world.borrow_mut().activated.clear();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused,
        "pointer-only focus still reports `focused` (§3.4)"
    );

    let target = world.borrow().displays[1].visible_frame;
    assert_eq!(
        world.borrow().pointer,
        Point::new(
            target.origin.x + target.size.width / 2.0,
            target.origin.y + target.size.height / 2.0
        ),
        "the pointer lands at the fullscreen display's visible-frame centre"
    );
    assert!(world.borrow().activated.is_empty(), "nothing is activated");
    assert_eq!(
        host.engine.current_space(),
        engine_space_before,
        "the engine's current Space is not pointed at the fullscreen Space"
    );
    assert_eq!(
        world
            .borrow()
            .displays
            .iter()
            .map(|display| display.current_space)
            .collect::<Vec<_>>(),
        display_spaces_before,
        "neither display's visible Space changes"
    );
    assert_eq!(
        world.borrow().space_switch_requests.len(),
        switches_before,
        "the command never switches a Space"
    );
    assert_eq!(world.borrow().writes, writes_before, "no window is written");
    assert_eq!(
        host.focus_display_id,
        Some(DisplayId("right".into())),
        "the focus display fact still records which display was aimed at"
    );
}

/// Checkbox 6: a fullscreen Space appearing or disappearing only changes that
/// display's Space strip and `alt+N` resolution. Leaving full screen re-adopts
/// the window by the existing unbind/rebind rule, and no sibling is disturbed.
#[test]
fn leaving_fullscreen_readopts_the_window_and_leaves_the_sibling_alone() {
    let tiled = WindowId(61);
    let returning = WindowId(62);
    let (mut host, world, _) = host_with_state();
    let mut displays = displays_with_a_fullscreen_sibling();
    let mut returning_window = window_on_display(&displays[1], returning);
    returning_window.is_full_screen = true;
    let tiled_window = window_on_display(&displays[0], tiled);
    world.borrow_mut().windows = vec![tiled_window.clone(), returning_window.clone()];
    record_frames(&world, &tiled_window);
    record_frames(&world, &returning_window);
    world.borrow_mut().spaces =
        HashMap::from([(tiled, vec![SpaceId(1)]), (returning, vec![SpaceId(2)])]);
    world.borrow_mut().displays = displays.clone();
    world
        .borrow_mut()
        .ignore_space_filter_for_display_enumeration = true;

    host.start();

    assert_eq!(host.engine.window_space(returning), None);
    assert_eq!(host.engine.window_space(tiled), Some(SpaceId(1)));
    // The fullscreen Space is a real entry in the display's own strip, so it
    // is a real `alt+N` step. The Space ids interleave, so index 2 on the
    // right display is the fullscreen Space, not "id 2".
    assert_eq!(
        spool_domain::space_at_index(&displays[1], 2),
        Some(SpaceId(2)),
        "the fullscreen Space stays in the strip while it exists"
    );

    // The user leaves full screen: the window returns to the right display's
    // user desktop (Space 1), and the right display shows Space 1 again.
    world.borrow_mut().windows[1].is_full_screen = false;
    world
        .borrow_mut()
        .spaces
        .insert(returning, vec![SpaceId(1)]);
    displays[1].current_space = Some(SpaceId(1));
    displays[1].spaces = Some(vec![SpaceInfo {
        id: SpaceId(1),
        kind: SpaceType::UserDesktop,
    }]);
    world.borrow_mut().displays = displays;
    host.sync_windows();

    assert_eq!(
        host.engine.window_space(returning),
        Some(SpaceId(1)),
        "leaving full screen re-adopts the window by the existing rule (§4.2)"
    );
    assert_eq!(
        host.engine.window_space(tiled),
        Some(SpaceId(1)),
        "the sibling display's window is untouched by the transition"
    );
    // Leaving full screen may move focus; what it must never do is leave the
    // Focus Owner naming a window outside every Known Space.
    let owner = host.engine.focus_owner();
    assert!(
        match owner {
            FocusOwner::None => true,
            FocusOwner::Tiling(window) | FocusOwner::Floating(window) => host
                .engine
                .initialized_spaces()
                .into_iter()
                .any(|space| host.engine.contains_window_in_space(space, window)),
        },
        "the transition never strands the Focus Owner outside every Known Space: {owner:?}"
    );
}

/// A fullscreen Space the *active* display shows must not become the engine's
/// current Space when the pass restores it afterwards: the engine keeps a
/// Owned Space (spec §6.4), even though the active display is the fullscreen
/// one. The model starts on Space 8 — a Visible but fullscreen Space — which is
/// exactly the residue a naive "active display wins" restore would keep.
#[test]
fn a_fullscreen_active_display_never_becomes_the_engine_current_space() {
    let tiled = WindowId(71);
    let (mut host, world, _) = host_with_state();
    let mut displays = displays_with_a_fullscreen_sibling();
    // Make the fullscreen display the active one: the trap this test targets.
    displays[0].is_active = false;
    displays[1].is_active = true;
    let window = window_on_display(&displays[0], tiled);
    world.borrow_mut().windows = vec![window.clone()];
    record_frames(&world, &window);
    world.borrow_mut().spaces.insert(tiled, vec![SpaceId(1)]);
    world.borrow_mut().displays = displays.clone();
    // The active-Space reader reports the fullscreen Space, the way a reader
    // that only looks at the frontmost display would. It must not be adopted.
    world.borrow_mut().space = SpaceId(2);
    host.start();
    // Sit the model on the fullscreen Space, as a traversal or a previous
    // focus could have left it.
    host.engine.ensure_space(SpaceId(2));
    host.engine.switch_space(SpaceId(2));

    host.sync_windows();

    assert_eq!(
        host.engine.current_space(),
        Some(SpaceId(1)),
        "the engine leaves the fullscreen Space for a Managed one"
    );
    assert_eq!(host.engine.window_space(tiled), Some(SpaceId(1)));
}

/// RM-RECON-001: a Fixed Floating Window (no `AXSize`) must never enter the
/// Window Chain.
///
/// The probe daemon seeds its chain from a named id set before any window
/// facts are read. When that set names a non-resizable window, the old seed
/// put it in a Slot: the chain was one slot long at boot, the first layout pass
/// wrote `AXSize` to it (refused with `AXError(-25200)`), and the reconcile that
/// followed demoted it. The chain length therefore changed mid-case, which is
/// the deterministic RM-RECON-001 failure. A non-resizable window is a Floating
/// Layer member from the first read, never a chain member.
#[test]
fn a_non_resizable_window_never_enters_the_window_chain() {
    let resizable = WindowId(41);
    let fixed = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(1, 2)];
    // The active-Space reader must name the Space the display shows, or the
    // seed would build its chain somewhere the assertions never look.
    world.borrow_mut().space = SpaceId(1);
    let fixed_live = LiveWindow {
        is_resizable: false,
        ..live_window(fixed)
    };
    world.borrow_mut().windows = vec![live_window(resizable), fixed_live];
    world.borrow_mut().spaces =
        HashMap::from([(resizable, vec![SpaceId(1)]), (fixed, vec![SpaceId(1)])]);

    host.seed_restore_probe_windows(&[resizable, fixed]);

    assert_eq!(
        host.engine.window_ids_for_space(SpaceId(1)),
        vec![resizable, fixed],
        "the seed accounts for every named window"
    );
    assert_eq!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![resizable],
        "only the resizable window earns a Window Chain slot"
    );
    assert_eq!(
        host.engine
            .floating_layer_for_space(SpaceId(1))
            .unwrap()
            .order(),
        &[fixed],
        "a non-resizable window is a Floating Layer member"
    );
    assert_eq!(
        host.engine
            .slot_profile_for_space(SpaceId(1))
            .unwrap()
            .ratios()
            .len(),
        0,
        "a one-slot chain has no slot ratios to grow"
    );

    // A real seeded Space is laid out next; the fixed window must receive no
    // write, and the chain must not shrink when classification reads it.
    host.sync_windows();

    assert_eq!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![resizable],
        "classification keeps the fixed window out of the chain"
    );
    assert!(
        !world
            .borrow()
            .events
            .borrow()
            .iter()
            .any(|event| event == &format!("write:{}", fixed.0)),
        "a non-resizable window is never written by a layout pass"
    );
}

/// The seed's demotion needs a readable fact. A window whose AX element could
/// not be read is a missing fact, not a window saying it cannot tile
/// (ADR-0032), so the seed keeps the chain membership the fixture was built
/// around and the next readable reconcile decides.
#[test]
fn an_unreadable_seed_window_keeps_its_chain_slot() {
    let resizable = WindowId(41);
    let unreadable = WindowId(42);
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![single_display_with_spaces(1, 2)];
    world.borrow_mut().space = SpaceId(1);
    world.borrow_mut().windows = vec![live_window(resizable), live_window(unreadable)];
    world.borrow_mut().spaces = HashMap::from([
        (resizable, vec![SpaceId(1)]),
        (unreadable, vec![SpaceId(1)]),
    ]);
    // Every AX-derived field is a default, the shape a failed element read
    // produces.
    world.borrow_mut().ax_facts_missing.insert(unreadable);

    host.seed_restore_probe_windows(&[resizable, unreadable]);

    assert_eq!(
        host.engine
            .current_space_view()
            .unwrap()
            .window_chain()
            .window_ids(),
        vec![resizable, unreadable],
        "a seed cannot demote a window on a missing read"
    );
}
