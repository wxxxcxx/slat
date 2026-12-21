//! Async background Space worker integration tests.

use super::super::*;
use crate::engine_host::space::bg_worker::{
    BackgroundSpaceWorker, BgHydrateRequest, BgLayoutWriteRequest, BgPlannedWrite, BgSpaceEvent,
    ThreadedBgSpaceWorker,
};
use spool_domain::{LogicalWindowId, OffSpaceWindowFacts};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

fn background_window(id: u32) -> LiveWindow {
    let mut live = live_window(WindowId(id));
    live.window.is_on_screen = false;
    live
}

fn standard_facts() -> OffSpaceWindowFacts {
    OffSpaceWindowFacts {
        role: Some("AXWindow".into()),
        subrole: Some("AXStandardWindow".into()),
        min_size: None,
        max_size: None,
        title: Some("Background".into()),
        frame: Some(Rect::new(40.0, 40.0, 500.0, 400.0)),
        has_titlebar: true,
        is_resizable: true,
        is_minimized: false,
        is_full_screen: false,
    }
}

#[derive(Default)]
struct FakeWorkerInner {
    hydrate_requests: Vec<BgHydrateRequest>,
    layout_requests: Vec<BgLayoutWriteRequest>,
    events: VecDeque<BgSpaceEvent>,
    reject_submissions: bool,
}

#[derive(Clone, Default)]
struct FakeAsyncBgSpaceWorker {
    state: Rc<RefCell<FakeWorkerInner>>,
}

impl BackgroundSpaceWorker for FakeAsyncBgSpaceWorker {
    fn submit_hydrate(&mut self, request: BgHydrateRequest) -> bool {
        let mut state = self.state.borrow_mut();
        if state.reject_submissions {
            return false;
        }
        state.hydrate_requests.push(request);
        true
    }

    fn submit_layout_writes(&mut self, request: BgLayoutWriteRequest) -> bool {
        let mut state = self.state.borrow_mut();
        if state.reject_submissions {
            return false;
        }
        state.layout_requests.push(request);
        true
    }

    fn drain_events(&mut self) -> Vec<BgSpaceEvent> {
        self.state.borrow_mut().events.drain(..).collect()
    }
}

fn async_background_host(
    windows: &[LiveWindow],
) -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    TestDiagnostics,
    FakeAsyncBgSpaceWorker,
) {
    let (host, world, diagnostics) = host_with_state();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
        for window in windows {
            world.windows.push(window.clone());
            world.spaces.insert(window.id(), vec![SpaceId(8)]);
            world
                .off_space_facts
                .insert((window.window.pid, window.id()), standard_facts());
        }
    }
    let fake = FakeAsyncBgSpaceWorker::default();
    let host = host.with_bg_worker(Box::new(fake.clone()));
    (host, world, diagnostics, fake)
}

fn admit_via_events(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    fake: &FakeAsyncBgSpaceWorker,
    now: Instant,
) -> Vec<BgHydrateRequest> {
    host.drain_background_space_discovery(now);
    let requests = fake.state.borrow().hydrate_requests.clone();
    for request in &requests {
        fake.state
            .borrow_mut()
            .events
            .push_back(BgSpaceEvent::Hydrated {
                request: request.clone(),
                result: Ok(Some(standard_facts())),
            });
    }
    host.drain_background_space_events(now);
    requests
}

#[test]
fn async_hydration_and_layout_never_call_main_thread_ax_and_apply_results() {
    let (mut host, world, diagnostics, fake) = async_background_host(&[background_window(3)]);
    host.start();
    let now = Instant::now();

    host.drain_background_space_discovery(now);
    assert!(
        world.borrow().off_space_reads.is_empty(),
        "async discovery submits to the worker instead of reading AX on the main thread"
    );
    let state = fake.state.borrow();
    assert_eq!(state.hydrate_requests.len(), 1);
    let request = state.hydrate_requests[0].clone();
    drop(state);
    assert!(
        host.background_space_discovery
            .in_flight_hydrations
            .contains(&(SpaceId(8), WindowId(3)))
    );

    // Re-enqueueing the same window while its request is in flight is a no-op.
    let displays = world.borrow().displays.clone();
    host.enqueue_background_space_windows(&displays, &BTreeSet::new());
    assert!(host.background_space_discovery.queue.is_empty());
    host.drain_background_space_discovery(now);
    assert_eq!(fake.state.borrow().hydrate_requests.len(), 1);

    fake.state
        .borrow_mut()
        .events
        .push_back(BgSpaceEvent::Hydrated {
            request,
            result: Ok(Some(standard_facts())),
        });
    host.drain_background_space_events(now);
    assert!(
        host.background_space_discovery
            .in_flight_hydrations
            .is_empty()
    );
    assert!(
        host.spaces
            .contains_window_in_space(SpaceId(8), LogicalWindowId(3))
    );
    assert!(
        host.background_space_discovery
            .bg_layout_dirty
            .contains(&SpaceId(8))
    );

    world.borrow_mut().limits_reads = 0;
    host.drain_background_space_layout_at(now);
    assert_eq!(
        world.borrow().limits_reads,
        0,
        "async layout uses hydrated facts even when max_size is None"
    );
    assert!(
        world.borrow().off_space_writes.is_empty(),
        "async layout queues writes instead of calling the main writer"
    );
    assert!(
        world
            .borrow()
            .write_intents
            .iter()
            .all(|(window, _)| *window != WindowId(3)),
        "the background target was never written on the main thread"
    );
    let layout_request = fake
        .state
        .borrow()
        .layout_requests
        .first()
        .cloned()
        .expect("layout request submitted");
    assert!(
        host.background_space_discovery
            .in_flight_layouts
            .contains(&SpaceId(8))
    );
    let target = layout_request.place_targets[&WindowId(3)];

    fake.state
        .borrow_mut()
        .events
        .push_back(BgSpaceEvent::LayoutApplied {
            space: SpaceId(8),
            place_targets: layout_request.place_targets.clone(),
            write_results: vec![(WindowId(3), Ok(()))],
            server_frames: BTreeMap::from([(WindowId(3), Some(target))]),
        });
    host.drain_background_space_events(now);
    assert!(host.background_space_discovery.in_flight_layouts.is_empty());
    assert_eq!(
        host.background_space_discovery
            .bg_layout_settle
            .retries_used(SpaceId(8)),
        0
    );
    assert!(diagnostics.0.borrow().iter().any(|event| event.message
        == "background Space pre-layout applied"
        && event.fields.get("space").map(String::as_str) == Some("8")));
    assert!(world.borrow().off_space_writes.is_empty());
}

#[test]
fn async_layout_applied_drives_settle_deviation_retry_after_150ms() {
    use crate::engine_host::space::bg_settle::BG_LAYOUT_SETTLE_RETRY_DELAY;
    let (mut host, world, diagnostics, fake) = async_background_host(&[background_window(3)]);
    host.start();
    let now = Instant::now();
    admit_via_events(&mut host, &fake, now);

    host.drain_background_space_layout_at(now);
    let first = fake
        .state
        .borrow()
        .layout_requests
        .first()
        .cloned()
        .expect("first layout request");
    let target = first.place_targets[&WindowId(3)];
    let stale = Rect::new(
        target.origin.x + 10.0,
        target.origin.y + 10.0,
        target.size.width,
        target.size.height,
    );
    fake.state
        .borrow_mut()
        .events
        .push_back(BgSpaceEvent::LayoutApplied {
            space: SpaceId(8),
            place_targets: first.place_targets.clone(),
            write_results: vec![(WindowId(3), Ok(()))],
            server_frames: BTreeMap::from([(WindowId(3), Some(stale))]),
        });
    host.drain_background_space_events(now);

    assert!(
        host.background_space_discovery
            .bg_layout_dirty
            .contains(&SpaceId(8)),
        "a deviated origin re-queues the Space"
    );
    assert_eq!(
        host.background_space_discovery
            .bg_layout_settle
            .retries_used(SpaceId(8)),
        1
    );
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "background Space pre-layout applied")
    );

    host.drain_background_space_layout_at(now + Duration::from_millis(50));
    assert_eq!(
        fake.state.borrow().layout_requests.len(),
        1,
        "cooling Space waits for the 150ms retry delay"
    );
    host.drain_background_space_layout_at(now + BG_LAYOUT_SETTLE_RETRY_DELAY);
    assert_eq!(fake.state.borrow().layout_requests.len(), 2);
    let second = fake
        .state
        .borrow()
        .layout_requests
        .last()
        .cloned()
        .expect("second layout request");
    let second_target = second.place_targets[&WindowId(3)];
    fake.state
        .borrow_mut()
        .events
        .push_back(BgSpaceEvent::LayoutApplied {
            space: SpaceId(8),
            place_targets: second.place_targets.clone(),
            write_results: vec![(WindowId(3), Ok(()))],
            server_frames: BTreeMap::from([(WindowId(3), Some(second_target))]),
        });
    host.drain_background_space_events(now + BG_LAYOUT_SETTLE_RETRY_DELAY);
    assert!(host.background_space_discovery.bg_layout_dirty.is_empty());
    assert_eq!(
        host.background_space_discovery
            .bg_layout_settle
            .retries_used(SpaceId(8)),
        0,
        "the settled LayoutApplied clears the retry state"
    );
    assert!(world.borrow().off_space_writes.is_empty());
}

#[test]
fn async_hydrated_event_rejects_nonstandard_and_cools_down_failures() {
    let (mut host, world, diagnostics, fake) =
        async_background_host(&[background_window(3), background_window(4)]);
    host.start();
    let now = Instant::now();
    host.drain_background_space_discovery(now);
    let requests = fake.state.borrow().hydrate_requests.clone();
    assert_eq!(requests.len(), 2);
    let dialog_request = requests
        .iter()
        .find(|request| request.window == WindowId(3))
        .cloned()
        .expect("window 3 request");
    let failed_request = requests
        .iter()
        .find(|request| request.window == WindowId(4))
        .cloned()
        .expect("window 4 request");
    let dialog = OffSpaceWindowFacts {
        subrole: Some("AXDialog".into()),
        ..standard_facts()
    };
    {
        let mut state = fake.state.borrow_mut();
        state.events.push_back(BgSpaceEvent::Hydrated {
            request: dialog_request,
            result: Ok(Some(dialog)),
        });
        state.events.push_back(BgSpaceEvent::Hydrated {
            request: failed_request,
            result: Err(ReadError::Platform("slow AX read".into())),
        });
    }
    host.drain_background_space_events(now);
    assert!(
        !host
            .spaces
            .contains_window_in_space(SpaceId(8), LogicalWindowId(3))
    );
    assert!(
        !host
            .spaces
            .contains_window_in_space(SpaceId(8), LogicalWindowId(4))
    );
    assert!(host.background_space_discovery.bg_layout_dirty.is_empty());
    assert_eq!(
        host.background_space_discovery.queue.len(),
        1,
        "the failed read stays queued for a cooled-down retry"
    );
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.message == "background window AX facts unreadable"
            && event.fields.get("window").map(String::as_str) == Some("4")
    }));

    host.drain_background_space_discovery(now);
    assert_eq!(
        fake.state.borrow().hydrate_requests.len(),
        2,
        "the failed item backs off instead of retrying immediately"
    );
    host.drain_background_space_discovery(now + Duration::from_secs(1));
    let state = fake.state.borrow();
    assert_eq!(state.hydrate_requests.len(), 3);
    assert_eq!(state.hydrate_requests[2].window, WindowId(4));
    assert_eq!(state.hydrate_requests[2].attempts, 1);
    drop(state);
    assert!(world.borrow().off_space_reads.is_empty());
}

#[test]
fn async_layout_applied_is_ignored_after_space_becomes_foreground() {
    let (mut host, world, diagnostics, fake) = async_background_host(&[background_window(3)]);
    host.start();
    let now = Instant::now();
    admit_via_events(&mut host, &fake, now);
    host.drain_background_space_layout_at(now);
    let request = fake
        .state
        .borrow()
        .layout_requests
        .first()
        .cloned()
        .expect("layout request");
    let target = request.place_targets[&WindowId(3)];
    let stale = Rect::new(
        target.origin.x + 10.0,
        target.origin.y + 10.0,
        target.size.width,
        target.size.height,
    );
    world.borrow_mut().displays[0].current_space = Some(SpaceId(8));
    fake.state
        .borrow_mut()
        .events
        .push_back(BgSpaceEvent::LayoutApplied {
            space: SpaceId(8),
            place_targets: request.place_targets.clone(),
            write_results: vec![(WindowId(3), Ok(()))],
            server_frames: BTreeMap::from([(WindowId(3), Some(stale))]),
        });
    host.drain_background_space_events(now);

    assert!(host.background_space_discovery.in_flight_layouts.is_empty());
    assert!(
        !host
            .background_space_discovery
            .bg_layout_dirty
            .contains(&SpaceId(8)),
        "a stale LayoutApplied for a foreground Space must be ignored"
    );
    assert_eq!(
        host.background_space_discovery
            .bg_layout_settle
            .retries_used(SpaceId(8)),
        0
    );
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "background Space pre-layout applied")
    );
}

#[derive(Clone)]
struct SlowDesktop {
    frames: Arc<Mutex<BTreeMap<WindowId, Rect>>>,
    read_delay: Duration,
    read_started: Arc<Mutex<Option<WindowId>>>,
}

impl WindowReading for SlowDesktop {
    fn windows(
        &self,
        _filter: WindowFilterOptions,
        _display: Option<&DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        Ok(Vec::new())
    }

    fn live_window(&self, _window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        Ok(None)
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        Ok(None)
    }

    fn size_limits(&self, _window_id: WindowId) -> Result<WindowLimits, ReadError> {
        Ok(WindowLimits::unknown())
    }

    fn off_space_window_facts(
        &self,
        _pid: ProcessId,
        window_id: WindowId,
    ) -> Result<Option<OffSpaceWindowFacts>, ReadError> {
        if let Ok(mut started) = self.read_started.lock() {
            started.get_or_insert(window_id);
        }
        std::thread::sleep(self.read_delay);
        Ok(Some(standard_facts()))
    }

    fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
        self.frames
            .lock()
            .ok()
            .and_then(|frames| frames.get(&window_id).copied())
    }

    fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
        Ok(Vec::new())
    }
}

#[derive(Clone)]
struct SlowWriter {
    frames: Arc<Mutex<BTreeMap<WindowId, Rect>>>,
    writes: Arc<Mutex<Vec<WindowId>>>,
    write_delay: Duration,
}

impl WindowWriting for SlowWriter {
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        std::thread::sleep(self.write_delay);
        if let Ok(mut writes) = self.writes.lock() {
            writes.push(window_id);
        }
        if let Ok(mut frames) = self.frames.lock() {
            frames.insert(window_id, intent.frame);
        }
        Ok(())
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(format!(
            "unexpected raise for {}",
            window_id.0
        )))
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        Err(WindowWriteError::Platform(format!(
            "unexpected activate for {}",
            window_id.0
        )))
    }

    fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }
}

#[test]
fn threaded_bg_worker_keeps_main_drains_fast_under_slow_ax() {
    let (host, world, diagnostics) = host_with_state();
    {
        let mut state = world.borrow_mut();
        state.displays = vec![single_display_with_spaces(7, 8)];
        let window = background_window(3);
        state
            .off_space_facts
            .insert((window.window.pid, window.id()), standard_facts());
        state.spaces.insert(window.id(), vec![SpaceId(8)]);
        state.windows.push(window);
    }
    let frames = Arc::new(Mutex::new(BTreeMap::new()));
    let writes = Arc::new(Mutex::new(Vec::new()));
    let desktop = SlowDesktop {
        frames: Arc::clone(&frames),
        read_delay: Duration::from_millis(150),
        read_started: Arc::new(Mutex::new(None)),
    };
    let writer = SlowWriter {
        frames: Arc::clone(&frames),
        writes: Arc::clone(&writes),
        write_delay: Duration::from_millis(150),
    };
    let mut host = host.with_bg_worker(Box::new(ThreadedBgSpaceWorker::new(desktop, writer)));
    host.start();

    let discover_started = Instant::now();
    host.drain_background_space_discovery(Instant::now());
    let discover_elapsed = discover_started.elapsed();
    assert!(
        discover_elapsed < Duration::from_millis(20),
        "async discovery blocked the main thread for {discover_elapsed:?}"
    );
    assert!(
        world.borrow().off_space_reads.is_empty(),
        "hydration ran on the worker, not the main desktop"
    );

    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        host.drain_background_space_events(Instant::now());
        if host
            .background_space_discovery
            .bg_layout_dirty
            .contains(&SpaceId(8))
        {
            break;
        }
        assert!(Instant::now() < deadline, "hydration event not consumed");
        std::thread::sleep(Duration::from_millis(5));
    }

    let layout_started = Instant::now();
    host.drain_background_space_layout_at(Instant::now());
    let layout_elapsed = layout_started.elapsed();
    assert!(
        layout_elapsed < Duration::from_millis(20),
        "async layout blocked the main thread for {layout_elapsed:?}"
    );
    assert!(
        world.borrow().off_space_writes.is_empty(),
        "off-Space writes ran on the worker, not the main writer"
    );

    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        host.drain_background_space_events(Instant::now());
        if host.background_space_discovery.in_flight_layouts.is_empty()
            && diagnostics.0.borrow().iter().any(|event| {
                event.message == "background Space pre-layout applied"
                    && event.fields.get("space").map(String::as_str) == Some("8")
            })
        {
            break;
        }
        assert!(Instant::now() < deadline, "layout event not consumed");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        writes
            .lock()
            .ok()
            .is_some_and(|writes| writes.contains(&WindowId(3))),
        "the worker executed the planned off-Space write"
    );
}

#[test]
fn threaded_bg_worker_prioritizes_layout_writes_over_queued_hydrates() {
    let frames = Arc::new(Mutex::new(BTreeMap::new()));
    let writes = Arc::new(Mutex::new(Vec::new()));
    let read_started = Arc::new(Mutex::new(None));
    let desktop = SlowDesktop {
        frames: Arc::clone(&frames),
        read_delay: Duration::from_millis(120),
        read_started: Arc::clone(&read_started),
    };
    let writer = SlowWriter {
        frames: Arc::clone(&frames),
        writes: Arc::clone(&writes),
        write_delay: Duration::from_millis(1),
    };
    let mut worker = ThreadedBgSpaceWorker::new(desktop, writer);
    let hydrate = |window: u32| BgHydrateRequest {
        space: SpaceId(8),
        window: WindowId(window),
        pid: ProcessId(9),
        screen_bounds: Rect::new(0.0, 0.0, 1000.0, 800.0),
        attempts: 0,
    };
    assert!(worker.submit_hydrate(hydrate(1)));
    let deadline = Instant::now() + Duration::from_secs(3);
    while !read_started
        .lock()
        .is_ok_and(|started| *started == Some(WindowId(1)))
    {
        assert!(Instant::now() < deadline, "first hydration never started");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(worker.submit_hydrate(hydrate(2)));
    assert!(worker.submit_hydrate(hydrate(3)));
    let target = Rect::new(10.0, 10.0, 300.0, 200.0);
    assert!(worker.submit_layout_writes(BgLayoutWriteRequest {
        space: SpaceId(8),
        writes: vec![BgPlannedWrite {
            window: WindowId(1),
            intent: WriteIntent::place(target, false),
        }],
        place_targets: BTreeMap::from([(WindowId(1), target)]),
    }));
    let mut order = Vec::new();
    while order.len() < 2 {
        assert!(
            Instant::now() < deadline,
            "worker events not drained: {order:?}"
        );
        for event in worker.drain_events() {
            order.push(match event {
                BgSpaceEvent::Hydrated { .. } => "hydrate",
                BgSpaceEvent::LayoutApplied { .. } => "layout",
            });
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        order,
        vec!["hydrate", "layout"],
        "the queued layout write must overtake the remaining hydrates"
    );
}

#[test]
fn async_write_failure_and_missing_frame_report_and_reschedule_settle() {
    let (mut host, _world, diagnostics, fake) = async_background_host(&[background_window(3)]);
    host.start();
    let now = Instant::now();
    admit_via_events(&mut host, &fake, now);

    host.drain_background_space_layout_at(now);
    let request = fake
        .state
        .borrow()
        .layout_requests
        .first()
        .cloned()
        .expect("layout request");
    let target = request.place_targets[&WindowId(3)];
    fake.state
        .borrow_mut()
        .events
        .push_back(BgSpaceEvent::LayoutApplied {
            space: SpaceId(8),
            place_targets: request.place_targets.clone(),
            write_results: vec![(
                WindowId(3),
                Err(WindowWriteError::Platform("AX write rejected".into())),
            )],
            server_frames: BTreeMap::from([(WindowId(3), Some(target))]),
        });
    host.drain_background_space_events(now);

    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.message == "background Space pre-layout write failed"
            && event.fields.get("window").map(String::as_str) == Some("3")
            && event.fields.get("error").map(String::as_str) == Some("AX write rejected")
    }));
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event
            .fields
            .get("reason")
            .is_some_and(|reason| reason.contains("writeFailed"))
    }));
    assert!(
        host.background_space_discovery
            .bg_layout_dirty
            .contains(&SpaceId(8))
    );
    assert_eq!(
        host.background_space_discovery
            .bg_layout_settle
            .retries_used(SpaceId(8)),
        1
    );
    assert!(
        !diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "background Space pre-layout applied")
    );

    // Next attempt: write succeeded but the compositor frame is missing.
    host.drain_background_space_layout_at(now + Duration::from_millis(200));
    let second = fake
        .state
        .borrow()
        .layout_requests
        .last()
        .cloned()
        .expect("second layout request");
    fake.state
        .borrow_mut()
        .events
        .push_back(BgSpaceEvent::LayoutApplied {
            space: SpaceId(8),
            place_targets: second.place_targets.clone(),
            write_results: vec![(WindowId(3), Ok(()))],
            server_frames: BTreeMap::from([(WindowId(3), None)]),
        });
    host.drain_background_space_events(now + Duration::from_millis(200));
    assert!(
        diagnostics.0.borrow().iter().any(|event| event
            .fields
            .get("reason")
            .is_some_and(|reason| reason.contains("frameMissing"))),
        "a missing readback frame reports a visible diagnostic"
    );
    assert_eq!(
        host.background_space_discovery
            .bg_layout_settle
            .retries_used(SpaceId(8)),
        2
    );
    assert!(
        host.background_space_discovery
            .bg_layout_dirty
            .contains(&SpaceId(8))
    );
}

#[test]
fn async_background_layout_submits_surface_window_ids_when_logical_id_differs() {
    let surface = WindowId(35_441);
    let (mut host, _world, diagnostics, fake) =
        async_background_host(&[background_window(surface.0)]);
    // Production allocates sequential logical ids (1, 2, ...) distinct from
    // macOS CGWindowIDs; pre-register through the production path so
    // `logical != surface`.
    let logical = host
        .identity
        .resolve_or_register(surface, ProcessId(100 + surface.0 as i32));
    assert_ne!(
        logical.0,
        u64::from(surface.0),
        "test must exercise divergent logical and surface ids"
    );
    host.start();
    let now = Instant::now();
    admit_via_events(&mut host, &fake, now);
    assert!(host.spaces.contains_window_in_space(SpaceId(8), logical));

    host.drain_background_space_layout_at(now);
    let request = fake
        .state
        .borrow()
        .layout_requests
        .first()
        .cloned()
        .expect("layout request submitted");
    assert_eq!(
        request.writes.iter().map(|w| w.window).collect::<Vec<_>>(),
        vec![surface],
        "planned writes must carry the platform surface CGWindowID, not LogicalWindowId"
    );
    assert!(
        request.place_targets.contains_key(&surface),
        "place_targets must be keyed by the platform surface CGWindowID"
    );
    assert!(
        !request
            .place_targets
            .contains_key(&WindowId(logical.0 as u32)),
        "place_targets must never carry the untranslated logical id"
    );

    let target = request.place_targets[&surface];
    fake.state
        .borrow_mut()
        .events
        .push_back(BgSpaceEvent::LayoutApplied {
            space: SpaceId(8),
            place_targets: request.place_targets.clone(),
            write_results: vec![(surface, Ok(()))],
            server_frames: BTreeMap::from([(surface, Some(target))]),
        });
    host.drain_background_space_events(now);
    assert!(diagnostics.0.borrow().iter().any(|event| event.message
        == "background Space pre-layout applied"
        && event.fields.get("space").map(String::as_str) == Some("8")));
}

#[test]
fn sync_background_layout_reads_surface_server_frame_when_logical_id_differs() {
    let surface = WindowId(35_442);
    let (mut host, world, diagnostics) = host_with_state();
    {
        let mut world = world.borrow_mut();
        world.displays = vec![single_display_with_spaces(7, 8)];
        let win = background_window(surface.0);
        world.windows.push(win.clone());
        world.spaces.insert(surface, vec![SpaceId(8)]);
        world
            .off_space_facts
            .insert((win.window.pid, surface), standard_facts());
    }
    let logical = host
        .identity
        .resolve_or_register(surface, ProcessId(100 + surface.0 as i32));
    assert_ne!(logical.0, u64::from(surface.0));
    host.start();
    let now = Instant::now();
    host.drain_background_space_discovery(now);
    assert!(host.spaces.contains_window_in_space(SpaceId(8), logical));

    host.drain_background_space_layout_at(now);
    assert!(
        world.borrow().off_space_writes.contains(&surface),
        "sync background write must target the real surface CGWindowID"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| event.message
            == "background Space pre-layout applied"
            && event.fields.get("space").map(String::as_str) == Some("8")),
        "sync settle check must read window_server_frame with the surface CGWindowID"
    );
}
