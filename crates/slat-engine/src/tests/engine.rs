//! Fake-time convergence engine tests: settle outcomes, stable-deviation
//! suppression, and deterministic timeline interpolation.

use crate::{
    DesiredState, DesiredVisibility, DesiredWindow, DesiredWindowKind, DesiredWrite,
    DesiredWriteLeg, Engine, EngineConfig, FrameTimelineSpec, WakeReason, WriteOutcome,
};
use slat_core::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, MoveSpaceOutcome, Point, ProcessId, Rect,
    SpaceId, SpaceSwitchOutcome,
};
use slat_platform_api::{
    Capabilities, DesktopCapabilities, FrameSample, HotkeyBinding, HotkeyConfigureReport,
    InputEvent, MoveWindowsOutcome, PermissionState, Permissions, Phase, PlaceKind, PlaceRequest,
    Platform, PlatformError, PlatformWindow, Reach, SnapshotReadiness, SwitchMode, WriteAxes,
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
    last_places: BTreeMap<PlatformWindow, (Rect, Phase)>,
    sync_place_frames: bool,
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
            last_places: BTreeMap::new(),
            sync_place_frames: false,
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
        // Declarative idempotence: a repeat of the same target and phase is a
        // no-op and never restarts a transition.
        let key = (request.frame, request.phase);
        if state.last_places.get(&window) == Some(&key) {
            return;
        }
        state.last_places.insert(window, key);
        if state.sync_place_frames {
            state.frames.insert(window, request.frame);
        }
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
            write: DesiredWrite::default(),
            write_legs: Vec::new(),
        }],
        focus: None,
        intents: Vec::new(),
    }
}

fn desired_with_write(
    handle: PlatformWindow,
    frame: Rect,
    write: DesiredWrite,
    write_legs: Vec<DesiredWriteLeg>,
) -> DesiredState {
    DesiredState {
        windows: vec![DesiredWindow {
            id: handle,
            frame,
            visibility: DesiredVisibility::Shown,
            kind: DesiredWindowKind::Tiled,
            constrain: false,
            fullscreen: None,
            desktop: None,
            write,
            write_legs,
        }],
        focus: None,
        intents: Vec::new(),
    }
}

#[test]
fn place_request_carries_the_desired_write_intent() {
    let (mut engine, state) = engine(5);
    let handle = win(1);
    let target = rect(40.0, 50.0, 600.0, 400.0);
    let write = DesiredWrite {
        kind: PlaceKind::Place,
        axes: WriteAxes::PositionOnly,
        reach: Reach::OffSpace,
        interactive: true,
        pid: Some(ProcessId(42)),
    };
    let desired = desired_with_write(handle, target, write, Vec::new());
    let now = Instant::now();
    engine.converge(now, &desired);
    let recorded = state.borrow().places.last().copied().expect("place issued");
    assert_eq!(recorded.0, handle);
    assert_eq!(recorded.1.frame, target);
    assert_eq!(recorded.1.axes, WriteAxes::PositionOnly);
    assert_eq!(recorded.1.reach, Reach::OffSpace);
    assert!(recorded.1.interactive);
    assert_eq!(recorded.1.pid, Some(ProcessId(42)));
    assert_eq!(recorded.1.kind, PlaceKind::Place);
}

#[test]
fn write_legs_are_issued_in_order_before_the_final_placement() {
    let (mut engine, state) = engine(5);
    let handle = win(1);
    let target = rect(100.0, 100.0, 400.0, 300.0);
    let park_at = rect(1500.0, 900.0, 400.0, 300.0);
    let park = DesiredWrite {
        kind: PlaceKind::Park,
        ..DesiredWrite::default()
    };
    let unpark = DesiredWrite {
        kind: PlaceKind::Unpark,
        ..DesiredWrite::default()
    };
    let desired = desired_with_write(
        handle,
        target,
        unpark,
        vec![
            DesiredWriteLeg {
                frame: park_at,
                constrain: false,
                write: park,
            },
            DesiredWriteLeg {
                frame: target,
                constrain: false,
                write: unpark,
            },
        ],
    );
    engine.converge(Instant::now(), &desired);
    let places = state.borrow().places.clone();
    let recorded: Vec<(Rect, PlaceKind)> = places
        .iter()
        .filter(|(window, _)| *window == handle)
        .map(|(_, request)| (request.frame, request.kind))
        .collect();
    assert_eq!(
        recorded,
        vec![(park_at, PlaceKind::Park), (target, PlaceKind::Unpark)],
        "the park arm is issued before the unpark landing, not collapsed"
    );
}

fn engine(max_rounds: u32) -> (Engine<TestPlatform>, Rc<RefCell<FakePlatformState>>) {
    let (platform, state) = TestPlatform::new();
    let mut config = EngineConfig::new(ProcessId(999));
    config.max_settle_rounds = max_rounds;
    (Engine::with_config(platform, config), state)
}

fn timed_engine(duration_ms: u64) -> (Engine<TestPlatform>, Rc<RefCell<FakePlatformState>>) {
    let (platform, state) = TestPlatform::new();
    let mut config = EngineConfig::new(ProcessId(999));
    config.timeline = FrameTimelineSpec {
        duration: Duration::from_millis(duration_ms),
    };
    (Engine::with_config(platform, config), state)
}

fn assert_close(actual: f64, expected: f64, label: &str) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "{label}: {actual} != {expected}"
    );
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

#[test]
fn fake_time_engine_places_eased_moving_frames_and_lands_the_exact_endpoint() {
    let (mut engine, state) = timed_engine(100);
    let handle = win(20);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let target = rect(400.0, 0.0, 100.0, 100.0);
    {
        let mut fake = state.borrow_mut();
        fake.sync_place_frames = true;
        fake.frames.insert(handle, from);
    }
    let t0 = Instant::now();
    for step in 0..=6 {
        let now = t0 + Duration::from_millis(step * 20);
        let _ = engine.observe(now);
        let _ = engine.converge(now, &desired(handle, target));
    }
    let places = state.borrow().places.clone();
    assert_eq!(
        places.len(),
        6,
        "five moving ticks then one arrival: {places:?}"
    );
    let expected_x = [
        0.0,
        400.0 * 0.488,
        400.0 * 0.7814336893307299,
        400.0 * 0.9336872958228805,
        400.0 * 0.9914041416831615,
        400.0,
    ];
    for (index, ((window, request), expected)) in places.iter().zip(expected_x).enumerate() {
        assert_eq!(*window, handle);
        assert_close(request.frame.origin.x, expected, &format!("place {index}"));
        let expected_phase = if index == 5 {
            Phase::Arrived
        } else {
            Phase::Moving
        };
        assert_eq!(request.phase, expected_phase, "place {index}");
    }
    let last = places.last().expect("arrival");
    assert_eq!(last.1.frame, target, "arrival is the exact target frame");
}

#[test]
fn fake_time_engine_same_target_and_phase_is_noop_and_never_restarts() {
    let (mut engine, state) = timed_engine(100);
    let handle = win(21);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let target = rect(400.0, 0.0, 100.0, 100.0);
    {
        let mut fake = state.borrow_mut();
        fake.sync_place_frames = true;
        fake.frames.insert(handle, from);
    }
    let t0 = Instant::now();
    let _ = engine.observe(t0);
    engine.converge(t0, &desired(handle, target));
    let at_40 = t0 + Duration::from_millis(40);
    let _ = engine.observe(at_40);
    engine.converge(at_40, &desired(handle, target));
    let after_40 = state.borrow().places.len();
    assert_eq!(after_40, 2);

    // Repeating the same desired target at the same instant must not restart
    // the transition or re-place the same moving frame.
    engine.converge(at_40, &desired(handle, target));
    assert_eq!(state.borrow().places.len(), after_40);

    let at_60 = t0 + Duration::from_millis(60);
    let _ = engine.observe(at_60);
    engine.converge(at_60, &desired(handle, target));
    let at_100 = t0 + Duration::from_millis(100);
    let _ = engine.observe(at_100);
    engine.converge(at_100, &desired(handle, target));
    let places = state.borrow().places.clone();
    assert_close(
        places.last().expect("arrival").1.frame.origin.x,
        400.0,
        "landed at the target",
    );
    assert_eq!(places.last().expect("arrival").1.phase, Phase::Arrived);
    assert!(
        !places
            .iter()
            .skip(1)
            .any(|(_, request)| request.phase == Phase::Moving && request.frame == from)
    );

    // A repeat after the arrival is a no-op too: no second Arrived write.
    let arrivals_before = places
        .iter()
        .filter(|(_, request)| request.phase == Phase::Arrived)
        .count();
    engine.converge(at_100, &desired(handle, target));
    let at_120 = t0 + Duration::from_millis(120);
    let _ = engine.observe(at_120);
    engine.converge(at_120, &desired(handle, target));
    let after = state.borrow().places.clone();
    assert_eq!(
        after
            .iter()
            .filter(|(_, request)| request.phase == Phase::Arrived)
            .count(),
        arrivals_before,
        "same target and phase must not place again"
    );
    assert_eq!(after, places);
}

#[test]
fn fake_time_engine_retarget_continues_from_the_current_visible_frame() {
    let (mut engine, state) = timed_engine(100);
    let handle = win(22);
    let from = rect(0.0, 0.0, 100.0, 100.0);
    let first = rect(400.0, 0.0, 100.0, 100.0);
    let second = rect(0.0, 300.0, 100.0, 100.0);
    {
        let mut fake = state.borrow_mut();
        fake.sync_place_frames = true;
        fake.frames.insert(handle, from);
    }
    let t0 = Instant::now();
    for millis in [0, 20, 40, 50] {
        let now = t0 + Duration::from_millis(millis);
        let _ = engine.observe(now);
        engine.converge(now, &desired(handle, first));
    }
    let before_retarget = state.borrow().places.len();
    let half = state
        .borrow()
        .frames
        .get(&handle)
        .copied()
        .expect("visible frame");
    assert_close(half.origin.x, 400.0 * 0.8722017480412668, "half way");

    let retarget_at = t0 + Duration::from_millis(50);
    let _ = engine.observe(retarget_at);
    engine.converge(retarget_at, &desired(handle, second));
    {
        let fake = state.borrow();
        assert_eq!(
            fake.frames.get(&handle),
            Some(&half),
            "retarget keeps the visible frame"
        );
        assert_eq!(
            fake.places.len(),
            before_retarget,
            "the same moving frame is a no-op place"
        );
    }

    let at_70 = t0 + Duration::from_millis(70);
    let _ = engine.observe(at_70);
    engine.converge(at_70, &desired(handle, second));
    let moving = state.borrow().places.last().expect("moving").1;
    assert_eq!(moving.phase, Phase::Moving);
    assert!(moving.frame.origin.x < half.origin.x);
    assert!(moving.frame.origin.y > half.origin.y);
    assert_ne!(
        moving.frame, from,
        "retarget never jumps back to the origin"
    );

    let landed_at = retarget_at + Duration::from_millis(100);
    let _ = engine.observe(landed_at);
    engine.converge(landed_at, &desired(handle, second));
    let places = state.borrow().places.clone();
    let last = places.last().expect("arrival");
    assert_eq!(last.1.phase, Phase::Arrived);
    assert_eq!(last.1.frame, second, "lands the newest target exactly");
    assert!(
        !places
            .iter()
            .any(|(_, request)| request.phase == Phase::Arrived && request.frame == first),
        "the superseded target never lands"
    );
}

#[test]
fn fake_time_engine_frame_sequence_is_reproducible_for_identical_inputs() {
    fn run(t0: Instant) -> Vec<(PlatformWindow, PlaceRequest)> {
        let (mut engine, state) = timed_engine(100);
        let handle = win(23);
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let first = rect(400.0, 0.0, 100.0, 100.0);
        let second = rect(0.0, 300.0, 100.0, 100.0);
        {
            let mut fake = state.borrow_mut();
            fake.sync_place_frames = true;
            fake.frames.insert(handle, from);
        }
        for step in 0..=12 {
            let now = t0 + Duration::from_millis(step * 20);
            let target = if step < 4 { first } else { second };
            let _ = engine.observe(now);
            engine.converge(now, &desired(handle, target));
        }
        state.borrow().places.clone()
    }

    let t0 = Instant::now();
    let first = run(t0);
    let second = run(t0);
    assert_eq!(first, second, "identical input sequences reproduce exactly");
    let shifted = run(t0 + Duration::from_secs(7 * 60 * 60));
    assert_eq!(
        first, shifted,
        "injected absolute time must not change the frame sequence"
    );
}
