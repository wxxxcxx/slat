use slat_core::{
    DisplayId, DisplayInfo, ProcessId, Rect, SpaceId, SpaceInfo, SpaceSwitchOutcome, SpaceType,
    WindowId,
};
use slat_platform_api::{
    DisplayAndSpaceReading, LiveWindow, PermissionReading, PermissionStatus, PointerReading,
    PointerWriting, ReadError, SpaceSwitching, Window, WindowFilterOptions, WindowLimits,
    WindowReading, WindowSpaceMoveOutcome, WindowSpaceMoving,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Debug, Clone)]
pub struct ScriptedDesktopState {
    pub permissions: PermissionStatus,
    pub windows: Vec<LiveWindow>,
    pub window_spaces: BTreeMap<WindowId, Vec<SpaceId>>,
    pub limits: BTreeMap<WindowId, WindowLimits>,
    /// Per-pid application bundle facts. A pid with no entry answers
    /// `Ok(None)`: the scripted application has no bundle identifier. Insert
    /// `Err` to script an unreadable fact (rules stay unresolved that pass).
    pub bundle_ids: BTreeMap<ProcessId, Result<Option<String>, ReadError>>,
    /// One outcome per `move_windows_to_space` call, consumed in order; the
    /// call after the script runs out answers `Dispatched`. With the default
    /// empty script every move dispatches and no membership changes on its
    /// own, so a test can read back "not yet confirmed" first and then set
    /// `window_spaces` itself.
    pub move_space_outcomes: std::collections::VecDeque<WindowSpaceMoveOutcome>,
    /// Every Space move this desktop was asked to perform, in order.
    pub space_moves: Vec<(Vec<WindowId>, SpaceId)>,
    /// When true, a dispatched move immediately rewrites `window_spaces` to
    /// the target, as the platform eventually would.
    pub move_applies_membership: bool,
    /// Windows whose live Space membership read fails, for the "readback
    /// unreadable" branch.
    pub unreadable_window_spaces: std::collections::BTreeSet<WindowId>,
    /// Windows whose live fact read fails, for the "window facts unreadable"
    /// branch.
    pub unreadable_live_windows: std::collections::BTreeSet<WindowId>,
    /// The WindowServer's frame per window, injected to make the compositor's
    /// truth agree with — or contradict — the frame the scripted AX snapshot
    /// reports. A window with no entry answers `None`: the compositor is
    /// unreadable, the same default the production fake falls back to.
    pub window_server_frames: BTreeMap<WindowId, Rect>,
    /// Windows the batch WindowServer read omits even though the scripted
    /// application still lists them: the compositor forgot the window, which
    /// is the liveness poll's only evidence of death (Item #137 ticket 137b).
    /// Empty by default.
    pub window_server_dead: std::collections::BTreeSet<WindowId>,
    /// Whether the batch WindowServer read answers at all. `false` (the
    /// default) makes it fail, the same missing-fact answer the production
    /// adapter gives when the compositor is unreadable; a test that exercises
    /// liveness turns it on. Every existing scripted test keeps its previous
    /// behaviour this way: the liveness poll evicts nothing it was not told
    /// about.
    pub window_server_liveness_readable: bool,
    /// One outcome per `switch_space` call, consumed in order; the call after
    /// the script runs out answers `Switched`.
    pub space_switch_outcomes: std::collections::VecDeque<SpaceSwitchOutcome>,
    /// Transition modes passed to `switch_space`, in call order.
    pub space_switch_modes: Vec<slat_platform_api::SpaceSwitchAnimation>,
    /// In-flight origins passed to `switch_space`, in call order.
    pub space_switch_origins: Vec<Option<SpaceId>>,
    /// Stretch durations passed to `switch_space`, in call order (milliseconds).
    pub space_switch_durations_ms: Vec<u32>,
    /// When true the display-scoped `windows` query ignores Space membership,
    /// like a platform adapter that enumerates every window and leaves the
    /// Space decision to the caller.
    pub ignore_display_space_filter: bool,
    pub displays: Vec<DisplayInfo>,
    pub current_space: SpaceId,
    pub pointer: slat_core::Point,
    pub layer_order: Vec<WindowId>,
    pub focused: Option<LiveWindow>,
    pub reads: usize,
}

impl Default for ScriptedDesktopState {
    fn default() -> Self {
        Self {
            permissions: PermissionStatus {
                accessibility_granted: true,
                screen_capture_granted: true,
            },
            windows: Vec::new(),
            window_spaces: BTreeMap::new(),
            limits: BTreeMap::new(),
            bundle_ids: BTreeMap::new(),
            move_space_outcomes: std::collections::VecDeque::new(),
            space_moves: Vec::new(),
            move_applies_membership: false,
            unreadable_window_spaces: std::collections::BTreeSet::new(),
            unreadable_live_windows: std::collections::BTreeSet::new(),
            window_server_frames: BTreeMap::new(),
            window_server_dead: std::collections::BTreeSet::new(),
            window_server_liveness_readable: false,
            space_switch_outcomes: std::collections::VecDeque::new(),
            space_switch_modes: Vec::new(),
            space_switch_origins: Vec::new(),
            space_switch_durations_ms: Vec::new(),
            ignore_display_space_filter: false,
            displays: vec![DisplayInfo {
                id: DisplayId("scripted-display".into()),
                frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
                visible_frame: Rect::new(0.0, 25.0, 1440.0, 850.0),
                menu_bar_height: 25.0,
                spaces: Some(vec![
                    SpaceInfo {
                        id: SpaceId(1),
                        kind: SpaceType::UserDesktop,
                    },
                    SpaceInfo {
                        id: SpaceId(2),
                        kind: SpaceType::UserDesktop,
                    },
                ]),
                current_space: Some(SpaceId(1)),
                name: "Scripted Display".into(),
                is_active: true,
            }],
            current_space: SpaceId(1),
            pointer: slat_core::Point::new(0.0, 0.0),
            layer_order: Vec::new(),
            focused: None,
            reads: 0,
        }
    }
}

#[derive(Clone, Default)]
pub struct ScriptedDesktop(Rc<RefCell<ScriptedDesktopState>>);

impl ScriptedDesktop {
    pub fn new(state: ScriptedDesktopState) -> Self {
        Self(Rc::new(RefCell::new(state)))
    }

    pub fn state(&self) -> Rc<RefCell<ScriptedDesktopState>> {
        Rc::clone(&self.0)
    }
}

impl PermissionReading for ScriptedDesktop {
    fn permissions(&self) -> PermissionStatus {
        self.0.borrow().permissions
    }
}

impl WindowReading for ScriptedDesktop {
    fn windows(
        &self,
        filter: WindowFilterOptions,
        display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        let mut state = self.0.borrow_mut();
        state.reads += 1;
        let display_space = display.and_then(|display_id| {
            state
                .displays
                .iter()
                .find(|candidate| &candidate.id == display_id)
                .and_then(|candidate| candidate.current_space)
        });
        Ok(state
            .windows
            .iter()
            .filter(|window| {
                filter.allows_metadata(&window.window, ProcessId(i32::MAX))
                    && (state.ignore_display_space_filter
                        || display_space.is_none_or(|space| {
                            state
                                .window_spaces
                                .get(&window.id())
                                .is_none_or(|spaces| spaces.contains(&space))
                        }))
            })
            .map(|window| window.window.clone())
            .collect())
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        let state = self.0.borrow();
        if state.unreadable_live_windows.contains(&window_id) {
            return Err(ReadError::Timeout("live_window".into()));
        }
        Ok(state
            .windows
            .iter()
            .find(|window| window.id() == window_id)
            .cloned())
    }

    fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
        Ok(self
            .0
            .borrow()
            .limits
            .get(&window_id)
            .copied()
            .unwrap_or_else(WindowLimits::unconstrained))
    }

    fn application_bundle_id(&self, pid: ProcessId) -> Result<Option<String>, ReadError> {
        self.0
            .borrow()
            .bundle_ids
            .get(&pid)
            .cloned()
            .unwrap_or(Ok(None))
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        Ok(self.0.borrow().focused.clone())
    }

    fn window_ids_at(&self, _point: slat_core::Point) -> Result<Vec<WindowId>, ReadError> {
        Ok(self.0.borrow().layer_order.clone())
    }

    fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
        self.0
            .borrow()
            .window_server_frames
            .get(&window_id)
            .copied()
    }

    /// The batch read the liveness poll uses: alive means the scripted
    /// application still lists the window and no test marked it dead.
    fn window_server_windows(&self, window_ids: &[WindowId]) -> Result<Vec<Window>, ReadError> {
        let state = self.0.borrow();
        if !state.window_server_liveness_readable {
            return Err(ReadError::Unavailable(
                "scripted window liveness read".into(),
            ));
        }
        let mut windows = Vec::new();
        for window_id in window_ids {
            if state.window_server_dead.contains(window_id) {
                continue;
            }
            let Some(window) = state
                .windows
                .iter()
                .find(|window| window.id() == *window_id)
                .map(|window| window.window.clone())
            else {
                continue;
            };
            windows.push(Window {
                cg_bounds: state
                    .window_server_frames
                    .get(window_id)
                    .copied()
                    .or(window.cg_bounds),
                ..window
            });
        }
        Ok(windows)
    }
}

impl PointerWriting for ScriptedDesktop {
    fn warp_pointer(&self, point: slat_core::Point) -> Result<(), ReadError> {
        self.0.borrow_mut().pointer = point;
        Ok(())
    }
}

impl SpaceSwitching for ScriptedDesktop {
    fn switch_space(
        &self,
        space: SpaceId,
        display: &DisplayId,
        mode: slat_platform_api::SpaceSwitchAnimation,
        duration_ms: u32,
        origin: Option<SpaceId>,
    ) -> SpaceSwitchOutcome {
        let mut state = self.0.borrow_mut();
        state.space_switch_origins.push(origin);
        state.space_switch_modes.push(mode);
        state.space_switch_durations_ms.push(duration_ms);
        let outcome = state
            .space_switch_outcomes
            .pop_front()
            .unwrap_or(SpaceSwitchOutcome::Switched);
        if outcome != SpaceSwitchOutcome::Switched && outcome != SpaceSwitchOutcome::Noop {
            return outcome;
        }
        if let Some(target) = state
            .displays
            .iter_mut()
            .find(|candidate| &candidate.id == display)
        {
            target.current_space = Some(space);
        }
        state.current_space = space;
        outcome
    }
}

impl WindowSpaceMoving for ScriptedDesktop {
    fn move_windows_to_space(
        &self,
        window_ids: &[WindowId],
        space: SpaceId,
    ) -> WindowSpaceMoveOutcome {
        let mut state = self.0.borrow_mut();
        state.space_moves.push((window_ids.to_vec(), space));
        let outcome = state
            .move_space_outcomes
            .pop_front()
            .unwrap_or(WindowSpaceMoveOutcome::Dispatched);
        if outcome == WindowSpaceMoveOutcome::Dispatched && state.move_applies_membership {
            for window_id in window_ids {
                state.window_spaces.insert(*window_id, vec![space]);
            }
        }
        outcome
    }
}

impl DisplayAndSpaceReading for ScriptedDesktop {
    fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
        Ok(self.0.borrow().displays.clone())
    }

    fn spaces(&self, display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        Ok(self
            .0
            .borrow()
            .displays
            .iter()
            .find(|candidate| &candidate.id == display)
            .and_then(|candidate| {
                candidate
                    .spaces
                    .as_ref()
                    .map(|spaces| spaces.iter().map(|space| space.id).collect())
            }))
    }

    fn current_space(&self, display: &DisplayId) -> Result<Option<SpaceId>, ReadError> {
        Ok(self
            .0
            .borrow()
            .displays
            .iter()
            .find(|candidate| &candidate.id == display)
            .and_then(|candidate| candidate.current_space))
    }

    fn menu_bar_height(&self, display: &DisplayId) -> Result<Option<f64>, ReadError> {
        Ok(self
            .0
            .borrow()
            .displays
            .iter()
            .find(|candidate| &candidate.id == display)
            .map(|candidate| candidate.menu_bar_height))
    }

    fn active_space(&self) -> Result<Option<SpaceId>, ReadError> {
        Ok(Some(self.0.borrow().current_space))
    }

    fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        let state = self.0.borrow();
        if state.unreadable_window_spaces.contains(&window_id) {
            return Err(ReadError::Timeout("spaces_of_window".into()));
        }
        Ok(Some(
            state
                .window_spaces
                .get(&window_id)
                .cloned()
                .unwrap_or_else(|| vec![state.current_space]),
        ))
    }
}

impl PointerReading for ScriptedDesktop {
    fn pointer_location(&self) -> Result<slat_core::Point, ReadError> {
        Ok(self.0.borrow().pointer)
    }
}
