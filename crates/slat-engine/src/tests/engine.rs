//! Fake-time convergence engine tests: settle outcomes, stable-deviation
//! suppression, and deterministic timeline interpolation.

use crate::{
    DesiredState, DesiredVisibility, DesiredWindow, DesiredWindowKind, Engine, EngineConfig,
    FrameTimelineSpec, WakeReason, WriteOutcome,
};
use slat_core::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, MoveSpaceOutcome, Point, ProcessId, Rect,
    SpaceId, SpaceSwitchOutcome,
};
use slat_platform_api::{
    Capabilities, DesktopCapabilities, FrameSample, HotkeyBinding, HotkeyConfigureReport,
    InputEvent, MoveWindowsOutcome, PermissionState, Permissions, PlaceRequest, Platform,
    PlatformError, PlatformWindow, SnapshotReadiness, SwitchMode,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

fn win(id: u64) -> PlatformWindow {
    PlatformWindow::from_raw_parts(id, 1)
}

#[derive(Debug, Clone)]
struct FakePlatformState {
    frames: BTreeMap<PlatformWindow, Rect>,
    places: Vec<(PlatformWindow, PlaceRequest)>,
    advanced: Vec<Instant>,
    snapshot_pending: bool,
}

#[derive(Debug, Clone)]
struct TestPlatform {
    state: Rc<RefCell<FakePlatformState>>,
}

impl TestPlatform {
    fn new() -> (Self, Rc<RefCell<FakePlatformState>>) {
        let state = Rc::new(RefCell::new(FakePlatformState {
            frames: BTreeMap::new(),
            places: Vec::new(),
            advanced: Vec::new(),
            snapshot_pending: false,
        }));
        (
            Self {
                state: Rc::clone(&state),
            },
            state,
        )
    }
}

impl Platform for TestPlatform {
    fn prepare_snapshot(&mut self) {}
    fn snapshot(&mut self) -> SnapshotReadiness {
        if self.state.borrow().snapshot_pending {
            SnapshotReadiness::Pending
        } else {
            SnapshotReadiness::Ready(slat_platform_api::Snapshot {
                windows: Vec::new(),
                focus: None,
                displays: Vec::new(),
                permissions: self.permissions(),
            })
        }
    }
    fn observe_frames(
        &mut self,
        windows: &[PlatformWindow],
    ) -> Result<Vec<FrameSample>, PlatformError> {
        let state = self.state.borrow();
        Ok(windows
            .iter()
            .map(|window| FrameSample {
                window: *window,
                visible_frame: state.frames.get(window).copied(),
            })
            .collect())
    }
    fn place(&mut self, window: PlatformWindow, request: PlaceRequest) {
        let mut state = self.state.borrow_mut();
        state.places.push((window, request));
    }
    fn hide(&mut self, _window: PlatformWindow) {}
    fn show(&mut self, _window: PlatformWindow, _frame: Rect) {}
    fn raise(&mut self, _window: PlatformWindow) {}
    fn activate(&mut self, _window: PlatformWindow) {}
    fn focus(&mut self, _window: PlatformWindow) {}
    fn minimize(&mut self, _window: PlatformWindow) {}
    fn press_minimize_button(&mut self, _window: PlatformWindow) {}
    fn enter_fullscreen(&mut self, _window: PlatformWindow) {}
    fn exit_fullscreen(&mut self, _window: PlatformWindow) {}
    fn press_fullscreen_button(&mut self, _window: PlatformWindow) {}
    fn close(&mut self, _window: PlatformWindow) {}
    fn terminate_application(&mut self, _pid: ProcessId) {}
    fn warp_pointer(&mut self, _point: Point) -> Result<(), PlatformError> {
        Ok(())
    }
    fn switch_space(
        &mut self,
        _display: &DisplayId,
        _target: SpaceId,
        _mode: SwitchMode,
        _duration_ms: u32,
        _origin: Option<SpaceId>,
    ) -> SpaceSwitchOutcome {
        SpaceSwitchOutcome::Unsupported
    }
    fn create_space(&mut self, _display: &DisplayId) -> CreateSpaceOutcome {
        CreateSpaceOutcome::Unsupported
    }
    fn destroy_space(
        &mut self,
        _display: &DisplayId,
        _space: SpaceId,
        _index: usize,
    ) -> DestroySpaceOutcome {
        DestroySpaceOutcome::Unsupported
    }
    fn move_space(
        &mut self,
        _display: &DisplayId,
        _space: SpaceId,
        _target_index: usize,
    ) -> MoveSpaceOutcome {
        MoveSpaceOutcome::Unsupported
    }
    fn move_windows_to_space(
        &mut self,
        _windows: &[PlatformWindow],
        _space: SpaceId,
    ) -> MoveWindowsOutcome {
        MoveWindowsOutcome::Unsupported
    }
    fn configure_hotkeys(&mut self, bindings: &[HotkeyBinding]) -> HotkeyConfigureReport {
        HotkeyConfigureReport {
            applied: bindings.len(),
            failures: Vec::new(),
        }
    }
    fn drain_input(&mut self) -> Vec<InputEvent> {
        Vec::new()
    }
    fn advance(&mut self, now: Instant) {
        self.state.borrow_mut().advanced.push(now);
    }
    fn next_deadline(&self) -> Option<Instant> {
        None
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            external_window_management: true,
            hide_is_real: true,
            geometry_write_synchronous: true,
            desktops: DesktopCapabilities {
                switch: true,
                move_window: true,
                create: true,
                destroy: true,
                reorder: true,
            },
        }
    }
    fn permissions(&mut self) -> Permissions {
        Permissions {
            accessibility: PermissionState::Granted,
            screen_recording: PermissionState::Granted,
        }
    }
}

fn desired(handle: PlatformWindow, frame: Rect) -> DesiredState {
    DesiredState {
        windows: vec![DesiredWindow {
            id: handle,
            frame,
            visibility: DesiredVisibility::Shown,
            kind: DesiredWindowKind::Tiled,
            constrain: false,
            fullscreen: None,
            desktop: None,
        }],
        focus: None,
        intents: Vec::new(),
    }
}

fn engine(max_rounds: u32) -> (Engine<TestPlatform>, Rc<RefCell<FakePlatformState>>) {
    let (platform, state) = TestPlatform::new();
    let mut config = EngineConfig::new(ProcessId(999));
    config.max_settle_rounds = max_rounds;
    (Engine::with_config(platform, config), state)
}

#[test]
fn fake_time_target_match_resolves_landed_on_first_round() {
    let (mut engine, state) = engine(5);
    let handle = win(1);
    let target = rect(100.0, 50.0, 600.0, 700.0);
    let t0 = Instant::now();
    let _ = engine.observe(t0);
    engine.converge(t0, &desired(handle, target));
    assert_eq!(state.borrow().places.len(), 1);
    state.borrow_mut().frames.insert(handle, target);
    let t1 = t0 + Duration::from_millis(16);
    let _ = engine.observe(t1);
    let report = engine.converge(t1, &desired(handle, target));
    assert_eq!(report.settled.len(), 1);
    assert!(matches!(report.settled[0].1, WriteOutcome::Landed(_)));
    assert_eq!(state.borrow().places.len(), 1, "no re-place after landing");
}

#[test]
fn fake_time_false_settlement_guard_keeps_pending_while_at_before_then_lands() {
    let (mut engine, state) = engine(6);
    let handle = win(2);
    let before = rect(0.0, 0.0, 500.0, 500.0);
    let target = rect(200.0, 50.0, 600.0, 700.0);
    state.borrow_mut().frames.insert(handle, before);
    let t0 = Instant::now();
    let _ = engine.observe(t0);
    engine.converge(t0, &desired(handle, target));

    for step in 1..=3 {
        let now = t0 + Duration::from_millis(step * 16);
        let _ = engine.observe(now);
        let report = engine.converge(now, &desired(handle, target));
        assert!(report.settled.is_empty(), "frame at before must not settle");
        assert_eq!(state.borrow().places.len(), 1, "no per-tick re-place");
    }
    state.borrow_mut().frames.insert(handle, target);
    let now = t0 + Duration::from_millis(64);
    let _ = engine.observe(now);
    let report = engine.converge(now, &desired(handle, target));
    assert_eq!(report.settled, vec![(handle, WriteOutcome::Landed(target))]);
}

#[test]
fn fake_time_stable_deviation_settles_stable_without_reissuing_place() {
    let (mut engine, state) = engine(6);
    let handle = win(3);
    let before = rect(0.0, 0.0, 500.0, 500.0);
    let target = rect(300.0, 50.0, 400.0, 600.0);
    let stable = rect(300.0, 80.0, 400.0, 600.0);
    state.borrow_mut().frames.insert(handle, before);
    let t0 = Instant::now();
    let _ = engine.observe(t0);
    engine.converge(t0, &desired(handle, target));

    state.borrow_mut().frames.insert(handle, stable);
    let mut settled = Vec::new();
    for step in 1..=2 {
        let now = t0 + Duration::from_millis(step * 16);
        let _ = engine.observe(now);
        settled.extend(engine.converge(now, &desired(handle, target)).settled);
    }
    assert_eq!(settled, vec![(handle, WriteOutcome::Stable(stable))]);
    assert_eq!(state.borrow().places.len(), 1);
    for step in 3..=6 {
        let now = t0 + Duration::from_millis(step * 16);
        let _ = engine.observe(now);
        engine.converge(now, &desired(handle, target));
    }
    assert_eq!(
        state.borrow().places.len(),
        1,
        "a stable deviation must not re-issue place every tick"
    );
}

#[test]
fn fake_time_budget_exhaustion_resolves_unstable() {
    let (mut engine, state) = engine(3);
    let handle = win(4);
    state
        .borrow_mut()
        .frames
        .insert(handle, rect(0.0, 0.0, 400.0, 400.0));
    let target = rect(300.0, 0.0, 400.0, 400.0);
    let t0 = Instant::now();
    let _ = engine.observe(t0);
    engine.converge(t0, &desired(handle, target));

    let mut settled = Vec::new();
    for (step, x) in [(1, 50.0), (2, 120.0), (3, 180.0)] {
        state
            .borrow_mut()
            .frames
            .insert(handle, rect(x, 0.0, 400.0, 400.0));
        let now = t0 + Duration::from_millis(step * 16);
        let _ = engine.observe(now);
        settled.extend(engine.converge(now, &desired(handle, target)).settled);
    }
    assert_eq!(settled.len(), 1);
    assert!(matches!(settled[0].1, WriteOutcome::Unstable(_)));
}

#[test]
fn fake_time_timeline_interpolates_and_lands_exact_target() {
    let (platform, state) = TestPlatform::new();
    let mut config = EngineConfig::new(ProcessId(999));
    config.timeline = FrameTimelineSpec {
        duration: Duration::from_millis(100),
    };
    let mut engine = Engine::with_config(platform, config);
    let handle = win(5);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let target = rect(400.0, 0.0, 100.0, 100.0);
    state.borrow_mut().frames.insert(handle, from);
    let t0 = Instant::now();
    let _ = engine.observe(t0);
    engine.converge(t0, &desired(handle, target));
    for step in 1..=6 {
        let now = t0 + Duration::from_millis(step * 20);
        let _ = engine.observe(now);
        engine.converge(now, &desired(handle, target));
    }
    let places = state.borrow().places.clone();
    assert!(places.len() >= 2);
    assert!(
        places
            .iter()
            .any(|(_, r)| matches!(r.phase, slat_platform_api::Phase::Moving))
    );
    let last = places.last().expect("landing write");
    assert_eq!(last.1.phase, slat_platform_api::Phase::Arrived);
    assert_eq!(last.1.frame, target);
}

#[test]
fn engine_calls_platform_advance_and_wake_marks_state() {
    let (mut engine, state) = engine(5);
    let t0 = Instant::now();
    let _ = engine.observe(t0);
    engine.converge(t0, &DesiredState::default());
    assert_eq!(state.borrow().advanced, vec![t0]);
    engine.wake(WakeReason::Input);
    assert!(engine.is_woken());
}
