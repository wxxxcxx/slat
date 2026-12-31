use super::super::live_ax::{FrameInventory, LiveAxReading};
use slat_platform_api::legacy::{
    DisplayId, LiveWindow, Point, ProcessId, ReadError, Rect, Window, WindowFilterOptions,
    WindowId, WindowLayer, WindowLimits, WindowReading,
};
use std::cell::Cell;

/// Reproduces the two AX snapshot generations the probe kept losing: the
/// WindowServer inventory answer is generation-independent, while
/// `windows` / `live_window` stand in for the AX snapshot.
pub(super) struct FakeDesktop {
    pub(super) inventory: Vec<Window>,
    pub(super) inventory_error: Option<ReadError>,
    pub(super) snapshot_windows: Vec<Window>,
    pub(super) snapshot_error: Option<ReadError>,
    /// `None` with a `Some(snapshot_error)` means the read never settles.
    pub(super) snapshot_failures_before_success: Option<usize>,
    pub(super) live_window: Option<LiveWindow>,
    pub(super) live_error: Option<ReadError>,
    /// `None` with a `Some(live_error)` means the read never settles.
    pub(super) live_failures_before_success: Option<usize>,
    pub(super) limits: WindowLimits,
    pub(super) limits_error: Option<ReadError>,
    /// `None` with a `Some(limits_error)` means the read never settles.
    pub(super) limits_failures_before_success: Option<usize>,
    pub(super) snapshot_attempts: Cell<usize>,
    pub(super) live_attempts: Cell<usize>,
    pub(super) limits_attempts: Cell<usize>,
}

impl FakeDesktop {
    pub(super) fn new(inventory: Vec<Window>, live_window: Option<LiveWindow>) -> Self {
        Self {
            inventory,
            inventory_error: None,
            snapshot_windows: Vec::new(),
            snapshot_error: None,
            snapshot_failures_before_success: None,
            live_window,
            live_error: Some(ReadError::Unavailable(
                "AX window snapshot is warming".into(),
            )),
            live_failures_before_success: None,
            limits: WindowLimits::unconstrained(),
            limits_error: None,
            limits_failures_before_success: None,
            snapshot_attempts: Cell::new(0),
            live_attempts: Cell::new(0),
            limits_attempts: Cell::new(0),
        }
    }
}

pub(super) fn read_attempt<T: Clone>(
    attempts: &Cell<usize>,
    error: &Option<ReadError>,
    failures_before_success: Option<usize>,
    value: &T,
) -> Result<T, ReadError> {
    let attempt = attempts.get();
    attempts.set(attempt + 1);
    match error {
        Some(error) if failures_before_success.is_none_or(|failures| attempt < failures) => {
            Err(error.clone())
        }
        _ => Ok(value.clone()),
    }
}

impl WindowReading for FakeDesktop {
    fn windows(
        &self,
        _filter: WindowFilterOptions,
        _display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        read_attempt(
            &self.snapshot_attempts,
            &self.snapshot_error,
            self.snapshot_failures_before_success,
            &self.snapshot_windows,
        )
    }

    fn window_rects(&self, _display: Option<&DisplayId>) -> Result<Vec<Window>, ReadError> {
        match &self.inventory_error {
            Some(error) => Err(error.clone()),
            None => Ok(self.inventory.clone()),
        }
    }

    fn live_window(&self, _window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        read_attempt(
            &self.live_attempts,
            &self.live_error,
            self.live_failures_before_success,
            &self.live_window,
        )
    }

    fn size_limits(&self, _window_id: WindowId) -> Result<WindowLimits, ReadError> {
        read_attempt(
            &self.limits_attempts,
            &self.limits_error,
            self.limits_failures_before_success,
            &self.limits,
        )
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        Ok(None)
    }

    fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
        Ok(Vec::new())
    }
}

impl FrameInventory for FakeDesktop {
    fn frame_inventory(&self) -> Result<Vec<Window>, ReadError> {
        match &self.inventory_error {
            Some(error) => Err(error.clone()),
            None => Ok(self.inventory.clone()),
        }
    }
}

impl LiveAxReading for FakeDesktop {
    fn live_ax_facts(&self, _window: &Window) -> Result<LiveWindow, ReadError> {
        match read_attempt(
            &self.live_attempts,
            &self.live_error,
            self.live_failures_before_success,
            &self.live_window,
        )? {
            Some(live) => Ok(live),
            None => Err(ReadError::Platform(
                "the fake published no live window".into(),
            )),
        }
    }

    fn live_ax_limits(&self, _window: &Window) -> Result<WindowLimits, ReadError> {
        read_attempt(
            &self.limits_attempts,
            &self.limits_error,
            self.limits_failures_before_success,
            &self.limits,
        )
    }
}

pub(super) fn window(id: u32, pid: i32, cg_bounds: Option<Rect>) -> Window {
    Window {
        id: WindowId(id),
        pid: ProcessId(pid),
        app_name: None,
        layer: WindowLayer::Normal,
        is_on_screen: true,
        snapshot: None,
        cg_bounds,
    }
}

pub(super) fn live_window(id: u32, pid: i32, frame: Rect) -> LiveWindow {
    LiveWindow {
        window: window(id, pid, None),
        frame: Some(frame),
        title: None,
        subrole: None,
        identifier: None,
        has_titlebar: true,
        is_movable: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
        is_hidden: false,
        tab_group_hash: None,
    }
}

/// A direct (generation-free) AX reader whose failures are scripted.
pub(super) struct FakeLiveAx {
    pub(super) facts: LiveWindow,
    pub(super) facts_error: Option<ReadError>,
    pub(super) facts_failures_before_success: Option<usize>,
    pub(super) facts_attempts: Cell<usize>,
    pub(super) limits: WindowLimits,
    pub(super) limits_error: Option<ReadError>,
    pub(super) limits_attempts: Cell<usize>,
}

impl FakeLiveAx {
    pub(super) fn new() -> Self {
        Self {
            facts: live_window(2, 22, Rect::new(0.0, 0.0, 320.0, 200.0)),
            facts_error: None,
            facts_failures_before_success: None,
            facts_attempts: Cell::new(0),
            limits: WindowLimits::unconstrained(),
            limits_error: None,
            limits_attempts: Cell::new(0),
        }
    }
}

impl LiveAxReading for FakeLiveAx {
    fn live_ax_facts(&self, _window: &Window) -> Result<LiveWindow, ReadError> {
        read_attempt(
            &self.facts_attempts,
            &self.facts_error,
            self.facts_failures_before_success,
            &self.facts,
        )
    }

    fn live_ax_limits(&self, _window: &Window) -> Result<WindowLimits, ReadError> {
        self.limits_attempts.set(self.limits_attempts.get() + 1);
        match &self.limits_error {
            Some(error) => Err(error.clone()),
            None => Ok(self.limits),
        }
    }
}
