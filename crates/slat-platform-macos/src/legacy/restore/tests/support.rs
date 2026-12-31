use crate::legacy::{
    DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, DisplayAndSpaceReading, DisplayId,
    DisplayInfo, LiveWindow, LogicalWindowId, Point, ProcessId, ReadError, Rect, SpaceId,
    SpaceInfo, SpaceType, Window, WindowFilterOptions, WindowId, WindowLayer, WindowLimits,
    WindowReading, WindowWriteError, WindowWriting, WriteIntent, ids::legacy_surface_to_logical,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

pub(super) const VISIBLE: Rect = Rect::new(0.0, 25.0, 1000.0, 700.0);
pub(super) const OFFSCREEN: Rect = Rect::new(2000.0, 100.0, 500.0, 400.0);

/// What one fake write saw.
#[derive(Debug)]
pub(super) struct WriteRecord {
    pub(super) window: LogicalWindowId,
    pub(super) pid: ProcessId,
    pub(super) thread: thread::ThreadId,
}

#[derive(Default)]
pub(super) struct FakeWorld {
    pub(super) windows: Vec<Window>,
    pub(super) frames: BTreeMap<LogicalWindowId, Rect>,
    pub(super) spaces: BTreeMap<LogicalWindowId, Vec<SpaceId>>,
    /// Overrides the default single fake display when a test needs a
    /// multi-display topology.
    pub(super) displays: Option<Vec<DisplayInfo>>,
    pub(super) writes: Vec<WriteRecord>,
    pub(super) refused: BTreeSet<LogicalWindowId>,
    pub(super) fail_enumerations: usize,
    /// Windows whose live read reports the application keeping them out
    /// of the way (minimized), for the leave-alone boundary.
    pub(super) minimized: BTreeSet<LogicalWindowId>,
    /// Windows whose live read reports `is_movable == false` while still
    /// carrying Accessibility facts.
    pub(super) immovable: BTreeSet<LogicalWindowId>,
    /// Windows whose live read answers `Ok(None)`, as when the inventory
    /// lists a window its Accessibility element cannot describe.
    pub(super) unreadable: BTreeSet<LogicalWindowId>,
    /// Writes in flight per application, to detect same-app overlap.
    pub(super) active_by_pid: BTreeMap<ProcessId, usize>,
    /// Writes in flight across all applications, to detect overlap.
    pub(super) active_total: usize,
    pub(super) same_app_overlaps: usize,
    pub(super) cross_app_overlaps: usize,
    /// Windows whose write call models a slow application.
    pub(super) slow: BTreeMap<LogicalWindowId, Duration>,
    /// Windows whose live read reports them hidden by their application.
    pub(super) hidden: BTreeSet<LogicalWindowId>,
    /// Windows whose live read reports them in macOS full screen.
    pub(super) full_screen: BTreeSet<LogicalWindowId>,
    /// Windows whose snapshot read carried no Accessibility element, as for a
    /// window of a background Space. `live_window_read_now` still answers.
    pub(super) ax_facts_missing: BTreeSet<LogicalWindowId>,
    /// Windows whose Space membership cannot be read at all.
    pub(super) space_unreadable: BTreeSet<LogicalWindowId>,
    /// Windows whose direct (`read_now`) read fails, as a transient AX fault.
    pub(super) read_now_error: BTreeSet<LogicalWindowId>,
    /// The error every enumeration returns once `fail_enumerations` ran out.
    pub(super) enumeration_error: Option<ReadError>,
}

fn pid_of(world: &FakeWorld, window_id: LogicalWindowId) -> ProcessId {
    world
        .windows
        .iter()
        .find(|window| legacy_surface_to_logical(window.id) == window_id)
        .map(|window| window.pid)
        .unwrap_or(ProcessId(-1))
}

#[derive(Default)]
struct RendezvousState {
    arrived: BTreeSet<ProcessId>,
    timeouts: usize,
}

/// Makes the first write of every application wait until every application
/// has arrived. A concurrent restore always passes; a sequential one times
/// out, which is what makes the overlap assertion deterministic.
#[derive(Clone)]
pub(super) struct Rendezvous {
    state: Arc<(Mutex<RendezvousState>, Condvar)>,
    expected: usize,
}

impl Rendezvous {
    fn new(expected: usize) -> Self {
        Self {
            state: Arc::new((Mutex::new(RendezvousState::default()), Condvar::new())),
            expected,
        }
    }

    fn arrive(&self, pid: ProcessId) {
        if self.expected < 2 {
            return;
        }
        let (lock, condvar) = &*self.state;
        let mut state = lock.lock().unwrap();
        if state.arrived.contains(&pid) {
            return;
        }
        state.arrived.insert(pid);
        condvar.notify_all();
        let (mut state, timed_out) = condvar
            .wait_timeout_while(state, Duration::from_secs(2), |state| {
                state.arrived.len() < self.expected
            })
            .unwrap();
        if timed_out.timed_out() && state.arrived.len() < self.expected {
            state.timeouts += 1;
        }
    }

    pub(super) fn arrived(&self) -> usize {
        self.state.0.lock().unwrap().arrived.len()
    }

    pub(super) fn timeouts(&self) -> usize {
        self.state.0.lock().unwrap().timeouts
    }
}

#[derive(Clone)]
pub(super) struct FakeDesktop(pub(super) Arc<Mutex<FakeWorld>>);

#[derive(Clone)]
pub(super) struct FakeWriter {
    world: Arc<Mutex<FakeWorld>>,
    rendezvous: Rendezvous,
}

#[derive(Clone, Default)]
pub(super) struct FakeDiagnostics(Arc<Mutex<Vec<DiagnosticEvent>>>);

impl FakeDiagnostics {
    pub(super) fn events(&self) -> Vec<DiagnosticEvent> {
        self.0.lock().unwrap().clone()
    }
}

impl DiagnosticsReporting for FakeDiagnostics {
    fn is_enabled(&self, level: DiagnosticLevel) -> bool {
        level != DiagnosticLevel::Debug
    }

    fn report(&self, event: DiagnosticEvent) {
        self.0.lock().unwrap().push(event);
    }
}

fn window(id: u32, pid: i32, cg_bounds: Rect) -> Window {
    Window {
        id: WindowId(id),
        pid: ProcessId(pid),
        app_name: Some(format!("app-{pid}")),
        layer: WindowLayer::Normal,
        is_on_screen: true,
        snapshot: None,
        cg_bounds: Some(cg_bounds),
    }
}

fn live(window: &Window, frame: Option<Rect>) -> LiveWindow {
    LiveWindow {
        window: window.clone(),
        frame,
        title: Some(format!("window {}", window.id.0)),
        subrole: Some("StandardWindow".into()),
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

pub(super) fn fake(
    windows: &[(u32, i32)],
    refused: &[u32],
    fail_enumerations: usize,
    expected_pids: usize,
) -> (FakeDesktop, FakeWriter, FakeDiagnostics, Rendezvous) {
    let world = Arc::new(Mutex::new(FakeWorld {
        windows: windows
            .iter()
            .map(|(id, pid)| window(*id, *pid, OFFSCREEN))
            .collect(),
        ..FakeWorld::default()
    }));
    {
        let mut world = world.lock().unwrap();
        for (id, _) in windows {
            world
                .frames
                .insert(LogicalWindowId(u64::from(*id)), OFFSCREEN);
            world
                .spaces
                .insert(LogicalWindowId(u64::from(*id)), vec![SpaceId(1)]);
        }
        world.fail_enumerations = fail_enumerations;
        for id in refused {
            world.refused.insert(LogicalWindowId(u64::from(*id)));
        }
    }
    let rendezvous = Rendezvous::new(expected_pids);
    (
        FakeDesktop(Arc::clone(&world)),
        FakeWriter {
            world,
            rendezvous: rendezvous.clone(),
        },
        FakeDiagnostics::default(),
        rendezvous,
    )
}

impl WindowReading for FakeDesktop {
    fn windows(
        &self,
        _filter: WindowFilterOptions,
        _display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        let mut world = self.0.lock().unwrap();
        if world.fail_enumerations > 0 {
            world.fail_enumerations -= 1;
            return Err(world
                .enumeration_error
                .clone()
                .unwrap_or(ReadError::Unavailable(
                    "AX window snapshot was invalidated".into(),
                )));
        }
        Ok(world.windows.clone())
    }

    fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        let window_id = legacy_surface_to_logical(window_id);
        let world = self.0.lock().unwrap();
        if world.unreadable.contains(&window_id) {
            return Ok(None);
        }
        Ok(world
            .windows
            .iter()
            .find(|window| legacy_surface_to_logical(window.id) == window_id)
            .map(|window| {
                let mut live = live(window, world.frames.get(&window_id).copied());
                if world.minimized.contains(&window_id) {
                    live.is_minimized = true;
                }
                if world.immovable.contains(&window_id) {
                    live.is_movable = false;
                }
                if world.hidden.contains(&window_id) {
                    live.is_hidden = true;
                }
                if world.full_screen.contains(&window_id) {
                    live.is_full_screen = true;
                }
                if world.ax_facts_missing.contains(&window_id) {
                    live.title = None;
                    live.subrole = None;
                    live.identifier = None;
                    live.has_titlebar = false;
                    live.is_movable = false;
                    live.is_resizable = false;
                }
                live
            }))
    }

    /// The generation-free read: unlike `live_window` it always carries the
    /// Accessibility facts the snapshot may have missed.
    fn live_window_read_now(
        &self,
        window_id: WindowId,
    ) -> Result<Option<crate::legacy::LiveWindowRead>, ReadError> {
        let window_id = legacy_surface_to_logical(window_id);
        let world = self.0.lock().unwrap();
        if world.read_now_error.contains(&window_id) {
            return Err(ReadError::Platform("synthetic direct read failure".into()));
        }
        if world.unreadable.contains(&window_id) {
            return Ok(None);
        }
        let live = world
            .windows
            .iter()
            .find(|window| legacy_surface_to_logical(window.id) == window_id)
            .map(|window| {
                let mut live = live(window, world.frames.get(&window_id).copied());
                if world.minimized.contains(&window_id) {
                    live.is_minimized = true;
                }
                if world.hidden.contains(&window_id) {
                    live.is_hidden = true;
                }
                if world.full_screen.contains(&window_id) {
                    live.is_full_screen = true;
                }
                live
            });
        Ok(live.map(|live| crate::legacy::LiveWindowRead {
            live,
            limits: WindowLimits::unconstrained(),
        }))
    }

    fn size_limits(&self, _window_id: WindowId) -> Result<WindowLimits, ReadError> {
        Ok(WindowLimits::unconstrained())
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        Ok(None)
    }

    fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
        Ok(Vec::new())
    }

    fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
        let window_id = legacy_surface_to_logical(window_id);
        self.0.lock().unwrap().frames.get(&window_id).copied()
    }
}

impl DisplayAndSpaceReading for FakeDesktop {
    fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
        if let Some(displays) = self.0.lock().unwrap().displays.clone() {
            return Ok(displays);
        }
        Ok(vec![DisplayInfo {
            id: DisplayId("fake".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: VISIBLE,
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(1),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(1)),
            name: "Fake".into(),
            is_active: true,
        }])
    }

    fn spaces(&self, _display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        Ok(Some(vec![SpaceId(1)]))
    }

    fn current_space(&self, _display: &DisplayId) -> Result<Option<SpaceId>, ReadError> {
        Ok(Some(SpaceId(1)))
    }

    fn menu_bar_height(&self, _display: &DisplayId) -> Result<Option<f64>, ReadError> {
        Ok(Some(25.0))
    }

    fn active_space(&self) -> Result<Option<SpaceId>, ReadError> {
        Ok(Some(SpaceId(1)))
    }

    fn spaces_of_window(&self, window_id: WindowId) -> Result<Option<Vec<SpaceId>>, ReadError> {
        let window_id = legacy_surface_to_logical(window_id);
        let world = self.0.lock().unwrap();
        if world.space_unreadable.contains(&window_id) {
            return Ok(None);
        }
        Ok(world.spaces.get(&window_id).cloned())
    }
}

impl WindowWriting for FakeWriter {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        let window_id = legacy_surface_to_logical(window_id);
        let frame = intent.frame;
        let slow = self.world.lock().unwrap().slow.get(&window_id).copied();
        if let Some(duration) = slow {
            // Models an application whose main thread takes this long to
            // answer. The lock is released first, exactly like a real AX
            // call: other applications must keep running.
            thread::sleep(duration);
        }
        let pid = {
            let mut world = self.world.lock().unwrap();
            // A write counts as in flight from the moment it enters the
            // port, so the rendezvous below is observed as overlap.
            let pid = pid_of(&world, window_id);
            *world.active_by_pid.entry(pid).or_default() += 1;
            world.active_total += 1;
            if world.active_by_pid[&pid] > 1 {
                world.same_app_overlaps += 1;
            }
            if world.active_total > 1 {
                world.cross_app_overlaps += 1;
            }
            world.writes.push(WriteRecord {
                window: window_id,
                pid,
                thread: thread::current().id(),
            });
            pid
        };
        self.rendezvous.arrive(pid);
        let mut world = self.world.lock().unwrap();
        let refused = world.refused.contains(&window_id);
        if !refused {
            world.frames.insert(window_id, frame);
        }
        *world.active_by_pid.get_mut(&pid).unwrap() -= 1;
        world.active_total -= 1;
        if refused {
            Err(WindowWriteError::Platform("synthetic refusal".into()))
        } else {
            Ok(())
        }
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

pub(super) fn managed_and_parked(
    windows: &[(u32, i32)],
) -> (Vec<LogicalWindowId>, Vec<LogicalWindowId>) {
    let ids = windows
        .iter()
        .map(|(id, _)| LogicalWindowId(u64::from(*id)))
        .collect::<Vec<_>>();
    (ids.clone(), ids)
}

/// One failed restore per refused window, in deterministic order.
pub(super) fn failed_windows(events: &[DiagnosticEvent]) -> Vec<String> {
    events
        .iter()
        .filter(|event| event.message == "window write refused")
        .filter_map(|event| event.fields.get("window").cloned())
        .collect()
}
