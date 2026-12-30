//! Visible-frame convergence contract: declarative idempotent `place`,
//! invisible `None` semantics, missing-handle confirmation stop, stable
//! deviation suppression and Tiled/Floating drift rules.

use crate::{
    DesiredState, DesiredVisibility, DesiredWindow, DesiredWindowKind, DesiredWrite, Engine,
    EngineConfig, WakeReason, WriteOutcome,
};
use slat_core::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, MoveSpaceOutcome, Point, ProcessId, Rect,
    SpaceId, SpaceSwitchOutcome,
};
use slat_platform_api::{
    Capabilities, DesktopCapabilities, FrameSample, HotkeyBinding, HotkeyConfigureReport,
    InputEvent, MoveWindowsOutcome, PermissionState, Permissions, Phase, PlaceRequest, Platform,
    PlatformError, PlatformWindow, SnapshotReadiness, SwitchMode,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

fn frames_close(lhs: Rect, rhs: Rect) -> bool {
    (lhs.origin.x - rhs.origin.x).abs() <= 1.0
        && (lhs.origin.y - rhs.origin.y).abs() <= 1.0
        && (lhs.size.width - rhs.size.width).abs() <= 2.0
        && (lhs.size.height - rhs.size.height).abs() <= 2.0
}

fn win(id: u64) -> PlatformWindow {
    PlatformWindow::from_raw_parts(id, 1)
}

#[derive(Debug, Default)]
struct ContractState {
    /// Only handles present in this map appear in an `observe_frames` answer;
    /// `Some(rect)` is visible, `None` is invisible (not Gone).
    frames: BTreeMap<PlatformWindow, Option<Rect>>,
    places: Vec<(PlatformWindow, Rect, Phase)>,
    last_places: BTreeMap<PlatformWindow, (Rect, Phase)>,
    hides: Vec<PlatformWindow>,
    shows: Vec<(PlatformWindow, Rect)>,
    apply_places: bool,
}

#[derive(Debug, Clone, Default)]
struct ContractPlatform {
    state: Rc<RefCell<ContractState>>,
}

impl Platform for ContractPlatform {
    fn prepare_snapshot(&mut self) {}
    fn snapshot(&mut self) -> SnapshotReadiness {
        SnapshotReadiness::Ready(slat_platform_api::Snapshot {
            windows: Vec::new(),
            focus: None,
            displays: Vec::new(),
            permissions: self.permissions(),
        })
    }
    fn observe_frames(
        &mut self,
        windows: &[PlatformWindow],
    ) -> Result<Vec<FrameSample>, PlatformError> {
        let mut state = self.state.borrow_mut();
        // An observed sample that no longer matches the last placed frame
        // invalidates declarative place idempotence: a later re-place of the
        // same target and phase must write again.
        for window in windows {
            if let Some(Some(frame)) = state.frames.get(window).copied()
                && let Some((placed, _)) = state.last_places.get(window).copied()
                && !frames_close(placed, frame)
            {
                state.last_places.remove(window);
            }
        }
        Ok(windows
            .iter()
            .filter_map(|window| {
                state.frames.get(window).map(|visible_frame| FrameSample {
                    window: *window,
                    visible_frame: *visible_frame,
                })
            })
            .collect())
    }
    fn place(&mut self, window: PlatformWindow, request: PlaceRequest) {
        let mut state = self.state.borrow_mut();
        let key = (request.frame, request.phase);
        if state.last_places.get(&window) == Some(&key) {
            return;
        }
        state.last_places.insert(window, key);
        state.places.push((window, request.frame, request.phase));
        if state.apply_places {
            state.frames.insert(window, Some(request.frame));
        }
    }
    fn hide(&mut self, window: PlatformWindow) {
        self.state.borrow_mut().hides.push(window);
        self.state.borrow_mut().frames.insert(window, None);
    }
    fn show(&mut self, window: PlatformWindow, frame: Rect) {
        let mut state = self.state.borrow_mut();
        state.shows.push((window, frame));
        state.frames.insert(window, Some(frame));
    }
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
    fn advance(&mut self, _now: Instant) {}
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

fn desired_kind(handle: PlatformWindow, frame: Rect, kind: DesiredWindowKind) -> DesiredState {
    DesiredState {
        windows: vec![DesiredWindow {
            id: handle,
            frame,
            visibility: DesiredVisibility::Shown,
            kind,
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

fn desired(handle: PlatformWindow, frame: Rect) -> DesiredState {
    desired_kind(handle, frame, DesiredWindowKind::Tiled)
}

fn engine(max_rounds: u32) -> (Engine<ContractPlatform>, Rc<RefCell<ContractState>>) {
    let platform = ContractPlatform::default();
    let state = Rc::clone(&platform.state);
    let mut config = EngineConfig::new(ProcessId(999));
    config.max_settle_rounds = max_rounds;
    (Engine::with_config(platform, config), state)
}

fn settle_at(
    engine: &mut Engine<ContractPlatform>,
    state: &Rc<RefCell<ContractState>>,
    handle: PlatformWindow,
    target: Rect,
    t0: Instant,
) {
    let _ = engine.observe(t0);
    engine.converge(t0, &desired(handle, target));
    state.borrow_mut().frames.insert(handle, Some(target));
    let _ = engine.observe(t0 + Duration::from_millis(16));
    let report = engine.converge(t0 + Duration::from_millis(16), &desired(handle, target));
    assert!(matches!(
        report.settled.as_slice(),
        [(window, WriteOutcome::Landed(_))] if *window == handle
    ));
}

#[test]
fn frame_sample_has_only_window_and_visible_frame_fields() {
    let sample = FrameSample {
        window: win(1),
        visible_frame: Some(rect(0.0, 0.0, 10.0, 10.0)),
    };
    let FrameSample {
        window,
        visible_frame,
    } = sample;
    assert_eq!(window, win(1));
    assert!(visible_frame.is_some());
}

#[test]
fn place_is_idempotent_for_same_target_and_phase() {
    let (mut engine, state) = engine(4);
    let handle = win(1);
    let target = rect(10.0, 20.0, 300.0, 200.0);
    let t0 = Instant::now();
    let _ = engine.observe(t0);
    engine.converge(t0, &desired(handle, target));
    assert_eq!(state.borrow().places.len(), 1);
    // Repeating the same desired target while pending is a no-op.
    let _ = engine.observe(t0 + Duration::from_millis(16));
    engine.converge(t0 + Duration::from_millis(16), &desired(handle, target));
    assert_eq!(state.borrow().places.len(), 1);
    state.borrow_mut().frames.insert(handle, Some(target));
    let _ = engine.observe(t0 + Duration::from_millis(32));
    engine.converge(t0 + Duration::from_millis(32), &desired(handle, target));
    assert_eq!(state.borrow().places.len(), 1, "no re-place after landing");
}

#[test]
fn hidden_visibility_hides_once_and_show_restores_on_the_reverse_edge() {
    let (mut engine, state) = engine(4);
    let handle = win(2);
    let target = rect(0.0, 0.0, 200.0, 200.0);
    let t0 = Instant::now();
    settle_at(&mut engine, &state, handle, target, t0);
    let mut hidden = desired(handle, target);
    hidden.windows[0].visibility = DesiredVisibility::Hidden;
    let t1 = t0 + Duration::from_millis(40);
    let _ = engine.observe(t1);
    engine.converge(t1, &hidden);
    engine.converge(t1, &hidden);
    assert_eq!(state.borrow().hides, vec![handle], "hide is edge-triggered");

    let t2 = t0 + Duration::from_millis(60);
    let _ = engine.observe(t2);
    engine.converge(t2, &desired(handle, target));
    assert_eq!(
        state.borrow().shows.len(),
        1,
        "show fires on the reverse edge"
    );
    assert_eq!(state.borrow().shows[0].0, handle);
}

#[test]
fn invisible_visible_frame_none_is_not_gone_and_never_settles() {
    let (mut engine, state) = engine(2);
    let handle = win(3);
    let target = rect(100.0, 100.0, 200.0, 200.0);
    let t0 = Instant::now();
    let _ = engine.observe(t0);
    engine.converge(t0, &desired(handle, target));
    state.borrow_mut().frames.insert(handle, None);
    for step in 1..=6 {
        let now = t0 + Duration::from_millis(step * 16);
        let _ = engine.observe(now);
        let report = engine.converge(now, &desired(handle, target));
        assert!(
            report.settled.is_empty(),
            "an invisible window cannot settle"
        );
        assert!(
            engine.confirmer().is_pending(handle),
            "None must not spend the round budget or act as Gone"
        );
    }
    state.borrow_mut().frames.insert(handle, Some(target));
    let t1 = t0 + Duration::from_millis(200);
    let _ = engine.observe(t1);
    let report = engine.converge(t1, &desired(handle, target));
    assert_eq!(report.settled, vec![(handle, WriteOutcome::Landed(target))]);
}

#[test]
fn invisible_pending_write_does_not_block_convergence() {
    let (mut engine, state) = engine(4);
    let handle = win(9);
    let target = rect(100.0, 100.0, 200.0, 200.0);
    let t0 = Instant::now();
    let _ = engine.observe(t0);
    engine.converge(t0, &desired(handle, target));
    state.borrow_mut().frames.insert(handle, None);
    let t1 = t0 + Duration::from_millis(16);
    let _ = engine.observe(t1);
    let report = engine.converge(t1, &desired(handle, target));
    assert!(
        engine.confirmer().is_pending(handle),
        "an invisible window stays pending, never Gone"
    );
    assert!(
        report.converged,
        "an invisible pending window leaves the convergence set"
    );
    assert_eq!(
        state.borrow().places.len(),
        1,
        "no re-place while invisible"
    );
}

#[test]
fn missing_handle_stops_confirmation_without_removing_membership() {
    let (mut engine, state) = engine(4);
    let handle = win(4);
    let first = rect(0.0, 0.0, 200.0, 200.0);
    let second = rect(200.0, 0.0, 200.0, 200.0);
    let t0 = Instant::now();
    settle_at(&mut engine, &state, handle, first, t0);
    assert!(engine.ledger().entry(handle).is_some());

    let t1 = t0 + Duration::from_millis(40);
    let _ = engine.observe(t1);
    engine.converge(t1, &desired(handle, second));
    assert!(engine.confirmer().is_pending(handle));

    state.borrow_mut().frames.remove(&handle);
    let t2 = t0 + Duration::from_millis(60);
    let _ = engine.observe(t2);
    assert!(
        engine.confirmer().is_empty(),
        "a missing requested handle stops confirmation"
    );
    let report = engine.converge(t2, &desired(handle, second));
    assert!(report.settled.is_empty());
    assert!(
        engine.ledger().entry(handle).is_some(),
        "missing handle must not touch ledger membership"
    );
}

#[test]
fn stable_deviation_reissues_only_when_sample_changes_or_manual_reconcile() {
    let (mut engine, state) = engine(6);
    let handle = win(5);
    let target = rect(300.0, 50.0, 400.0, 600.0);
    let stable = rect(300.0, 80.0, 400.0, 600.0);
    let stable2 = rect(300.0, 120.0, 400.0, 600.0);
    let t0 = Instant::now();
    state
        .borrow_mut()
        .frames
        .insert(handle, Some(rect(0.0, 0.0, 400.0, 600.0)));
    let _ = engine.observe(t0);
    engine.converge(t0, &desired(handle, target));
    state.borrow_mut().frames.insert(handle, Some(stable));
    let _ = engine.observe(t0 + Duration::from_millis(16));
    engine.converge(t0 + Duration::from_millis(16), &desired(handle, target));
    let _ = engine.observe(t0 + Duration::from_millis(32));
    let report = engine.converge(t0 + Duration::from_millis(32), &desired(handle, target));
    assert_eq!(report.settled, vec![(handle, WriteOutcome::Stable(stable))]);
    let places_after_stable = state.borrow().places.len();
    for step in 3..=6 {
        let now = t0 + Duration::from_millis(step * 16);
        let _ = engine.observe(now);
        engine.converge(now, &desired(handle, target));
    }
    assert_eq!(state.borrow().places.len(), places_after_stable);

    // A changed sample starts a new episode.
    state.borrow_mut().frames.insert(handle, Some(stable2));
    let t1 = t0 + Duration::from_millis(200);
    let _ = engine.observe(t1);
    engine.converge(t1, &desired(handle, target));
    assert_eq!(state.borrow().places.len(), places_after_stable + 1);

    // A manual reconcile re-checks even an unchanged stable deviation.
    state.borrow_mut().frames.insert(handle, Some(stable2));
    let _ = engine.observe(t1 + Duration::from_millis(16));
    engine.converge(t1 + Duration::from_millis(16), &desired(handle, target));
    let _ = engine.observe(t1 + Duration::from_millis(32));
    engine.converge(t1 + Duration::from_millis(32), &desired(handle, target));
    let places_before_manual = state.borrow().places.len();
    engine.wake(WakeReason::ManualReconcile);
    let _ = engine.observe(t1 + Duration::from_millis(48));
    engine.converge(t1 + Duration::from_millis(48), &desired(handle, target));
    assert_eq!(state.borrow().places.len(), places_before_manual + 1);
}

#[test]
fn tiled_external_drift_pulls_back_once_then_waits_for_confirmation() {
    let (mut engine, state) = engine(4);
    let handle = win(6);
    let target = rect(100.0, 100.0, 300.0, 300.0);
    let drifted = rect(180.0, 100.0, 300.0, 300.0);
    let t0 = Instant::now();
    settle_at(&mut engine, &state, handle, target, t0);
    let places_before_drift = state.borrow().places.len();
    state.borrow_mut().frames.insert(handle, Some(drifted));
    let mut pulls = 0;
    for step in 1..=4 {
        let now = t0 + Duration::from_millis(40 + step * 16);
        let _ = engine.observe(now);
        engine.converge(now, &desired(handle, target));
        if state.borrow().places.len() > places_before_drift + pulls {
            pulls += 1;
        }
    }
    assert_eq!(
        state.borrow().places.len(),
        places_before_drift + 1,
        "Tiled drift issues one pullback place, not one per tick"
    );
}

#[test]
fn already_aligned_visible_frame_is_adopted_without_place() {
    let (mut engine, state) = engine(4);
    let handle = win(8);
    let target = rect(100.0, 100.0, 300.0, 300.0);
    state.borrow_mut().frames.insert(handle, Some(target));
    let t0 = Instant::now();
    let _ = engine.observe(t0);
    let report = engine.converge(t0, &desired(handle, target));
    assert!(
        state.borrow().places.is_empty(),
        "a frame already at the desired target needs no place"
    );
    assert_eq!(
        engine.ledger().entry(handle).map(|entry| entry.frame),
        Some(target),
        "the aligned frame is adopted as the settled entry"
    );
    assert!(report.converged);
}

#[test]
fn floating_external_move_is_accepted_without_place() {
    let (mut engine, state) = engine(4);
    let handle = win(7);
    let target = rect(100.0, 100.0, 300.0, 300.0);
    let moved = rect(320.0, 260.0, 300.0, 300.0);
    let t0 = Instant::now();
    let _ = engine.observe(t0);
    engine.converge(
        t0,
        &desired_kind(handle, target, DesiredWindowKind::Floating),
    );
    state.borrow_mut().frames.insert(handle, Some(target));
    let _ = engine.observe(t0 + Duration::from_millis(16));
    let report = engine.converge(
        t0 + Duration::from_millis(16),
        &desired_kind(handle, target, DesiredWindowKind::Floating),
    );
    assert_eq!(report.settled.len(), 1);
    let places = state.borrow().places.len();

    state.borrow_mut().frames.insert(handle, Some(moved));
    let t1 = t0 + Duration::from_millis(40);
    let _ = engine.observe(t1);
    let report = engine.converge(
        t1,
        &desired_kind(handle, target, DesiredWindowKind::Floating),
    );
    assert_eq!(state.borrow().places.len(), places, "no pullback place");
    assert_eq!(engine.ledger().entry(handle).unwrap().frame, moved);
    assert!(report.converged, "accepted floating move is converged");
}
