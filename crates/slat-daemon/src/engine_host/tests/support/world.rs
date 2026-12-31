use super::*;

#[derive(Clone)]
pub(crate) struct TestDesktop(pub(crate) Rc<RefCell<TestWorld>>);

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SpaceLifecycleRequest {
    Create(DisplayId),
    Destroy(DisplayId, SpaceId, usize),
    Move(DisplayId, SpaceId, usize),
}

pub(crate) struct TestWorld {
    pub(crate) windows: Vec<LiveWindow>,
    pub(crate) limits: HashMap<WindowId, WindowLimits>,
    /// What the fake adapter reports for its size-limit source. `Unknown` by
    /// default so the diagnostic stays off unless a test asks for it.
    pub(crate) window_limits_availability: slat_platform_api::legacy::WindowLimitsAvailability,
    pub(crate) frames: HashMap<WindowId, Rect>,
    /// Frames of the last pinned snapshot generation. While a generation is
    /// pinned, live reads answer from these frames instead of `frames`, the
    /// same way the shared AX snapshot answers every read between
    /// `ensure_window_snapshot` and `commit_window_snapshot`.
    pub(crate) pinned_frames: Option<HashMap<WindowId, Rect>>,
    pub(crate) spaces: HashMap<WindowId, Vec<SpaceId>>,
    pub(crate) space: SpaceId,
    pub(crate) reads: usize,
    pub(crate) live_read_ids: Vec<WindowId>,
    pub(crate) limits_reads: usize,
    pub(crate) writes: usize,
    pub(crate) interactive_writes: usize,
    pub(crate) fail_spaces_for: Option<WindowId>,
    pub(crate) fail_live_window_for: Option<WindowId>,
    /// Models the AX snapshot invalidation Maximize's own writes cause: every
    /// live read fails until a caller waits for a fresh generation.
    pub(crate) fail_live_until_snapshot_ensured: bool,
    pub(crate) fail_live_after_write_for: Option<WindowId>,
    /// Models the snapshot invalidation every Space move performs: live reads
    /// start failing with `AX window snapshot was invalidated` after the move.
    pub(crate) fail_live_after_space_move: bool,
    pub(crate) fail_displays: bool,
    /// Models one display's membership read failing while a sibling display's
    /// read succeeds, which leaves the pass unfinished without dropping the
    /// Spaces that were readable.
    pub(crate) fail_windows_for_display: Option<DisplayId>,
    /// Number of upcoming live display reads that fail before the inventory
    /// becomes readable again. Models one Space's exit losing the read while a
    /// sibling Space still sees it. A `Cell` keeps the read path on a shared
    /// borrow, so nested reads from one call stay legal.
    pub(crate) fail_displays_for_reads: Cell<usize>,
    pub(crate) fail_active_space: bool,
    pub(crate) fail_windows: bool,
    /// Models a background AX snapshot that was invalidated by the window
    /// writes preceding a press: the inventory is unreadable until a caller
    /// waits for a fresh generation with `ensure_window_snapshot`.
    pub(crate) fail_windows_until_snapshot_ensured: bool,
    /// Models a snapshot that is still invalidated after the first bounded
    /// wait: enumeration fails until this many `ensure_window_snapshot` calls
    /// have happened.
    pub(crate) fail_windows_until_ensure_count: usize,
    /// Models the WindowServer-only bounds inventory, which stays readable
    /// while the AX snapshot generation is invalidated.
    pub(crate) cg_inventory_readable: bool,
    pub(crate) clamp_frames_to: Option<Rect>,
    pub(crate) reject_writes_for: Option<WindowId>,
    pub(crate) reject_activation_for: Option<WindowId>,
    pub(crate) vanish_activation_for: Option<WindowId>,
    pub(crate) vanish_all_activations: bool,
    pub(crate) reject_pointer_writes: bool,
    pub(crate) ignore_space_filter_for_display_enumeration: bool,
    pub(crate) activated: Vec<WindowId>,
    pub(crate) raised: Vec<WindowId>,
    pub(crate) backdrop: Vec<Option<Vec<BackdropSurface>>>,
    /// Space each backdrop presentation was tagged with, aligned with `backdrop`.
    pub(crate) backdrop_spaces: Vec<Option<SpaceId>>,
    pub(crate) pointer: Point,
    /// The WindowServer's on-screen window order the z-order guard reads,
    /// front to back. Injected per test; empty means no window is on screen.
    pub(crate) hit_test_order: Vec<Window>,
    /// Models a WindowServer window-list read that fails, which is the
    /// adapter-level failure the guard must not mistake for "not topmost".
    pub(crate) fail_hit_test_order: bool,
    /// Number of display-inventory reads (`displays`).
    pub(crate) displays_reads: Cell<usize>,
    /// Number of WindowServer hit-test order reads (`window_hit_test_order`).
    pub(crate) hit_test_order_reads: Cell<usize>,
    pub(crate) displays: Vec<DisplayInfo>,
    pub(crate) focused_window: Option<WindowId>,
    pub(crate) fail_focused_window: bool,
    /// The live system focus, read without waiting for a snapshot generation.
    /// When unset the fake answers with `focused_window`, so only a test that
    /// models the snapshot lagging behind the click needs to set it.
    pub(crate) focused_now: Option<WindowId>,
    /// How many live focus reads (`focused_window_now`) the engine issued.
    /// Proves the 60 Hz tick path never asks the system for focus.
    pub(crate) live_focus_reads: usize,
    pub(crate) fail_focused_now: bool,
    pub(crate) latest_window_facts: HashMap<WindowId, slat_platform_api::legacy::WindowFact>,
    pub(crate) latest_focused: Option<WindowId>,
    pub(crate) window_move_outcome: WindowSpaceMoveOutcome,
    pub(crate) move_window_limit: Option<usize>,
    pub(crate) window_move_memberships: Option<HashMap<WindowId, Vec<SpaceId>>>,
    pub(crate) window_move_requests: Vec<(Vec<WindowId>, SpaceId)>,
    pub(crate) space_switch_requests: Vec<(SpaceId, DisplayId)>,
    /// The transition mode the daemon passed to the platform for each request.
    pub(crate) space_switch_modes: Vec<slat_platform_api::legacy::SpaceSwitchAnimation>,
    pub(crate) space_switch_origins: Vec<Option<SpaceId>>,
    pub(crate) space_switch_durations_ms: Vec<u32>,
    /// Ordered desktop actions so a test can prove a Space switch happened
    /// before the activation that followed it.
    pub(crate) activation_order: Vec<String>,
    pub(crate) switch_space_outcome: SpaceSwitchOutcome,
    pub(crate) snapshot_pending: bool,
    pub(crate) snapshot_prepares: usize,
    pub(crate) snapshot_ensures: usize,
    pub(crate) snapshot_commits: usize,
    /// WindowServer bounds readbacks, served without an AX snapshot.
    pub(crate) bounds_reads: usize,
    /// Models a window the WindowServer lists but Accessibility cannot
    /// describe (`facts: None` from the adapter, e.g. because `AXWindows` only
    /// enumerates the displayed Space's on-screen windows): every AX-derived
    /// field is at its default, including `is_movable == false` and no frame.
    pub(crate) ax_facts_missing: BTreeSet<WindowId>,
    /// Windows whose element `AXWindows` cannot enumerate even though the
    /// window exists: `place` answers `WindowNotFound` and only the bounded
    /// off-Space locator can write them.
    pub(crate) unlisted_windows: BTreeSet<WindowId>,
    /// Windows the off-Space locator cannot find either.
    pub(crate) unlocatable_windows: BTreeSet<WindowId>,
    /// Every off-Space write the restore path issued, in order.
    pub(crate) off_space_writes: Vec<WindowId>,
    /// WindowServer bounds override, for a frame that disagrees with the AX
    /// frame. Unset windows answer from `frames`, which every write updates.
    pub(crate) window_server_frames: HashMap<WindowId, Rect>,
    /// The display refresh rate the fake port answers, `None` when a test
    /// wants the engine to fall back to the loop rate. Not a retained fact:
    /// the adapter reads it fresh, so a test may change it between calls.
    pub(crate) display_refresh_rate_hz: Option<f64>,
    /// Windows whose WindowServer bounds read fails: the compositor frame is a
    /// missing fact (ADR-0032), never a disagreement, so the settled pass
    /// keeps judging by the AX snapshot (Item #145 ticket 3).
    pub(crate) window_server_unreadable: BTreeSet<WindowId>,
    /// Windows the batch WindowServer read omits: the compositor no longer
    /// knows them, which is the liveness poll's only evidence of death (Item
    /// #137 ticket 137b). Empty by default, so a test that never asks about
    /// liveness sees every window alive.
    pub(crate) window_server_dead: BTreeSet<WindowId>,
    /// The axes each visible placement asked for, in order (Item #145 ticket
    /// 2), so a test can tell a position leg from a size leg.
    pub(crate) write_axes: Vec<(WindowId, slat_platform_api::legacy::WriteAxes)>,
    /// A write that returns success without changing the frame, the way an
    /// application accepts AXSize/AXPosition while a native full-screen
    /// transition owns its geometry.
    pub(crate) ignore_writes: bool,
    /// Injected Accessibility control capabilities per real window.
    pub(crate) control_capabilities: HashMap<WindowId, StandInControlCapabilities>,
    /// Per-window override for the direct `control_state` read, modelling a live
    /// window record whose cached `is_full_screen` still says false.
    pub(crate) control_state_fullscreen: HashMap<WindowId, bool>,
    pub(crate) control_capability_reads: usize,
    /// Every `minimize` write the engine issued, including retries.
    pub(crate) minimize_attempts: Vec<WindowId>,
    /// Every `enter_fullscreen` write the engine issued.
    pub(crate) fullscreen_attempts: Vec<WindowId>,
    /// Every `exit_fullscreen` write the engine issued.
    pub(crate) fullscreen_exits: Vec<WindowId>,
    /// When set, a rejected fullscreen attribute write still leaves this state
    /// on the target window, modelling the system having already moved.
    pub(crate) fullscreen_on_failed_write: Option<bool>,
    /// Makes the title-bar button fallback fail (its bounded messaging timeout
    /// expired) without failing the attribute write.
    pub(crate) reject_presses_for: Option<WindowId>,
    pub(crate) closed: Vec<WindowId>,
    /// The fake AppKit frontmost-application answer.
    pub(crate) frontmost_application: Option<slat_platform_api::legacy::FrontmostApplication>,
    pub(crate) fail_frontmost_application: bool,
    /// Pids the fake writer was asked to terminate, in order.
    pub(crate) terminated_pids: Vec<i32>,
    pub(crate) reject_terminate: bool,
    pub(crate) events: Rc<RefCell<Vec<String>>>,
    pub(crate) space_lifecycle_requests: Vec<SpaceLifecycleRequest>,
    pub(crate) create_space_outcome: Option<CreateSpaceOutcome>,
    pub(crate) destroy_space_outcome: Option<DestroySpaceOutcome>,
    pub(crate) move_space_outcome: Option<MoveSpaceOutcome>,
    /// Off-Space AX facts the fake remote reader answers per `(pid, window)`.
    pub(crate) off_space_facts:
        HashMap<(ProcessId, WindowId), slat_platform_api::legacy::OffSpaceWindowFacts>,
    /// Windows whose off-Space read fails (cooldown/failure diagnostics tests).
    pub(crate) fail_off_space_for: BTreeSet<WindowId>,
    /// Every off-Space AX fact lookup the engine issued, in order.
    pub(crate) off_space_reads: Vec<WindowId>,
    /// Every layout write intent the engine issued, in order (for ticket 03 assertions).
    pub(crate) write_intents: Vec<(WindowId, WriteIntent)>,
}

impl Default for TestWorld {
    fn default() -> Self {
        Self {
            windows: Vec::new(),
            limits: HashMap::new(),
            window_limits_availability:
                slat_platform_api::legacy::WindowLimitsAvailability::Unknown,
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
            fail_live_after_space_move: false,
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
            displays_reads: Cell::new(0),
            hit_test_order_reads: Cell::new(0),
            fail_hit_test_order: false,
            displays: Vec::new(),
            focused_window: None,
            fail_focused_window: false,
            focused_now: None,
            live_focus_reads: 0,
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
            display_refresh_rate_hz: None,
            window_server_unreadable: BTreeSet::new(),
            window_server_dead: BTreeSet::new(),
            write_axes: Vec::new(),
            ignore_writes: false,
            control_capabilities: HashMap::new(),
            control_state_fullscreen: HashMap::new(),
            control_capability_reads: 0,
            minimize_attempts: Vec::new(),
            fullscreen_attempts: Vec::new(),
            fullscreen_exits: Vec::new(),
            fullscreen_on_failed_write: None,
            reject_presses_for: None,
            closed: Vec::new(),
            frontmost_application: None,
            fail_frontmost_application: false,
            terminated_pids: Vec::new(),
            reject_terminate: false,
            events: Rc::new(RefCell::new(Vec::new())),
            space_lifecycle_requests: Vec::new(),
            create_space_outcome: None,
            destroy_space_outcome: None,
            move_space_outcome: None,
            off_space_facts: HashMap::new(),
            fail_off_space_for: BTreeSet::new(),
            off_space_reads: Vec::new(),
            write_intents: Vec::new(),
        }
    }
}

impl TestDesktop {
    pub(crate) fn enumerate_windows(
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
