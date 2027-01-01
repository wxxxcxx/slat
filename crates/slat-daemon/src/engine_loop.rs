use crate::assembly::MainDispatch;
use crate::debug_seam::system_probe_engine_loop_stall;
use slat_core::KeyBinding;
use slat_engine::{TickInputs, next_loop_deadline, next_tick_deadline};
use slat_ipc::{EngineLoopStatus, RPCRequest, RPCResponse};
use slat_platform_api::legacy::{
    PointerEvent, StageManagerObservation, SystemEvent, WindowFactChange,
};
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::time::{Duration, Instant};

pub(crate) struct MainThreadCall {
    pub request: RPCRequest,
    pub response: SyncSender<RPCResponse>,
}

pub(crate) enum MainThreadInput {
    Rpc(MainThreadCall),
    Hotkey(KeyBinding),
    WindowFact(WindowFactChange),
    SystemEvent(SystemEvent),
    StageManager(StageManagerObservation),
    Pointer(PointerEvent),
    ExitSignal(i32),
    LoopBoundary,
}

/// Coalesced wake signal for the single tick scheduler. Event sources call
/// [`LoopWake::wake`] after queueing an input; the main queue then runs one
/// tick immediately, invalidating any pending scheduled wake.
pub(crate) struct LoopWake {
    dispatch: Arc<dyn MainDispatch>,
    dispatched: AtomicBool,
    requested: AtomicBool,
}

impl LoopWake {
    pub(crate) fn new(dispatch: Arc<dyn MainDispatch>) -> Arc<Self> {
        Arc::new(Self {
            dispatch,
            dispatched: AtomicBool::new(false),
            requested: AtomicBool::new(false),
        })
    }

    pub(crate) fn wake(self: &Arc<Self>) {
        self.requested.store(true, Ordering::Release);
        if !self.dispatched.swap(true, Ordering::AcqRel) {
            let wake = Arc::clone(self);
            self.dispatch.dispatch_async(Box::new(move || {
                wake.dispatched.store(false, Ordering::Release);
                if wake.requested.swap(false, Ordering::AcqRel) {
                    run_scheduled_tick();
                }
            }));
        }
    }
}

/// The one sender every daemon event source uses: it queues the input and
/// wakes the single tick scheduler so a sleeping loop advances immediately.
#[derive(Clone)]
pub(crate) struct InputSender {
    tx: Sender<MainThreadInput>,
    wake: Arc<LoopWake>,
}

impl InputSender {
    pub(crate) fn new(tx: Sender<MainThreadInput>, wake: Arc<LoopWake>) -> Self {
        Self { tx, wake }
    }

    pub(crate) fn send(
        &self,
        input: MainThreadInput,
    ) -> Result<(), mpsc::SendError<MainThreadInput>> {
        let result = self.tx.send(input);
        if result.is_ok() {
            self.wake.wake();
        }
        result
    }

    pub(crate) fn wake(&self) {
        self.wake.wake();
    }
}

/// What one loop batch tells the single tick scheduler about the next wake.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LoopDemand {
    pub(crate) engine_deadline: Option<Instant>,
    pub(crate) platform_deadline: Option<Instant>,
    pub(crate) host_deadline: Option<Instant>,
    pub(crate) dirty: bool,
}

impl LoopDemand {
    fn merge(&mut self, other: Self) {
        for (slot, candidate) in [
            (&mut self.engine_deadline, other.engine_deadline),
            (&mut self.platform_deadline, other.platform_deadline),
            (&mut self.host_deadline, other.host_deadline),
        ] {
            if let Some(candidate) = candidate {
                *slot = Some(slot.map_or(candidate, |current| current.min(candidate)));
            }
        }
        self.dirty |= other.dirty;
    }
}

fn coalesce_pointer_motion(inputs: Vec<MainThreadInput>) -> Vec<MainThreadInput> {
    let mut coalesced = Vec::with_capacity(inputs.len());
    for input in inputs {
        let MainThreadInput::Pointer(next_event) = input else {
            coalesced.push(input);
            continue;
        };
        if !matches!(
            next_event,
            PointerEvent::MouseMoved { .. } | PointerEvent::MouseDragged { .. }
        ) {
            coalesced.push(MainThreadInput::Pointer(next_event));
            continue;
        }
        if let Some(MainThreadInput::Pointer(previous_event)) = coalesced.last_mut()
            && matches!(
                previous_event,
                PointerEvent::MouseMoved { .. } | PointerEvent::MouseDragged { .. }
            )
        {
            *previous_event = next_event;
        } else {
            coalesced.push(MainThreadInput::Pointer(next_event));
        }
    }
    coalesced
}

fn dispatch_loop_batch(
    inputs: Vec<MainThreadInput>,
    engine_loop: &EngineLoopStatus,
    handler: &mut dyn FnMut(MainThreadInput, &EngineLoopStatus) -> LoopDemand,
) -> LoopDemand {
    let mut demand = LoopDemand::default();
    for input in coalesce_pointer_motion(inputs) {
        demand.merge(handler(input, engine_loop));
    }
    demand.merge(handler(MainThreadInput::LoopBoundary, engine_loop));
    demand
}

fn loop_interval(loop_hz: u32) -> Duration {
    Duration::from_secs_f64(1.0 / f64::from(loop_hz.clamp(1, 120)))
}

struct EngineLoopMetrics {
    target_hz: u32,
    observed_since: Instant,
    completed_loops: u64,
    overrun_loops: u64,
    last_frame_milliseconds: f64,
    max_frame_milliseconds: f64,
}

impl EngineLoopMetrics {
    fn new(target_hz: u32, observed_since: Instant) -> Self {
        Self {
            target_hz,
            observed_since,
            completed_loops: 0,
            overrun_loops: 0,
            last_frame_milliseconds: 0.0,
            max_frame_milliseconds: 0.0,
        }
    }

    fn record_completed(&mut self, duration: Duration) {
        let milliseconds = duration.as_secs_f64() * 1_000.0;
        self.completed_loops += 1;
        self.last_frame_milliseconds = milliseconds;
        self.max_frame_milliseconds = self.max_frame_milliseconds.max(milliseconds);
        if duration > loop_interval(self.target_hz) {
            self.overrun_loops += 1;
        }
    }

    fn status(&self, observed_at: Instant) -> EngineLoopStatus {
        let observed_seconds = observed_at
            .saturating_duration_since(self.observed_since)
            .as_secs_f64();
        EngineLoopStatus {
            target_hz: self.target_hz,
            actual_hz: if observed_seconds > 0.0 {
                self.completed_loops as f64 / observed_seconds
            } else {
                0.0
            },
            completed_loops: self.completed_loops,
            overrun_loops: self.overrun_loops,
            last_frame_milliseconds: self.last_frame_milliseconds,
            max_frame_milliseconds: self.max_frame_milliseconds,
            max_frame_milliseconds_scope: "daemonLifetime".into(),
            dirty_reason_counts: Default::default(),
            completed_reconciles: 0,
        }
    }
}

type InputHandler = Box<dyn FnMut(MainThreadInput, &EngineLoopStatus) -> LoopDemand>;
type HandlerSlot = RefCell<Option<InputHandler>>;

struct EngineLoopState {
    inputs: Receiver<MainThreadInput>,
    interval: Duration,
    metrics: EngineLoopMetrics,
    previous_frame_deadline: Option<Instant>,
    dispatch: Arc<dyn MainDispatch>,
}

thread_local! {
    static HANDLER: HandlerSlot = const { RefCell::new(None) };
    static LOOP_STATE: RefCell<Option<EngineLoopState>> = const { RefCell::new(None) };
    static LOOP_GENERATION: Cell<u64> = const { Cell::new(0) };
}

pub(crate) fn start(
    inputs: Receiver<MainThreadInput>,
    _input_tx: InputSender,
    loop_hz: u32,
    dispatch: Arc<dyn MainDispatch>,
    handler: impl FnMut(MainThreadInput, &EngineLoopStatus) -> LoopDemand + 'static,
) {
    HANDLER.with(|slot| *slot.borrow_mut() = Some(Box::new(handler)));
    let interval = loop_interval(loop_hz);
    let started_at = Instant::now();
    let metrics = EngineLoopMetrics::new(loop_hz, started_at);
    let wake_dispatch = Arc::clone(&dispatch);
    LOOP_STATE.with(|slot| {
        *slot.borrow_mut() = Some(EngineLoopState {
            inputs,
            interval,
            metrics,
            previous_frame_deadline: None,
            dispatch,
        });
    });
    wake_dispatch.dispatch_async(Box::new(run_scheduled_tick));
}

fn run_scheduled_tick() {
    let generation = LOOP_GENERATION.with(|generation| {
        let next = generation.get().wrapping_add(1);
        generation.set(next);
        next
    });
    let frame_started_at = Instant::now();
    if let Some(stall) = system_probe_engine_loop_stall() {
        // Debug-only system-probe injection. The environment check is compiled
        // out of release builds, so production scheduling is unchanged.
        std::thread::sleep(stall);
    }
    let mut batch = Vec::new();
    let connected = LOOP_STATE.with(|slot| {
        let borrow = slot.borrow();
        let Some(state) = borrow.as_ref() else {
            return false;
        };
        loop {
            match state.inputs.try_recv() {
                Ok(input) => batch.push(input),
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => return false,
            }
        }
    });
    if !connected {
        LOOP_STATE.with(|slot| *slot.borrow_mut() = None);
        return;
    }
    let engine_loop = LOOP_STATE.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|state| state.metrics.status(Instant::now()))
            .unwrap_or_else(|| EngineLoopMetrics::new(0, frame_started_at).status(frame_started_at))
    });
    let demand = HANDLER.with(|slot| {
        if let Some(handler) = slot.borrow_mut().as_mut() {
            dispatch_loop_batch(batch, &engine_loop, handler)
        } else {
            LoopDemand::default()
        }
    });
    let finished_at = Instant::now();
    let scheduled = LOOP_STATE.with(|slot| {
        let mut borrow = slot.borrow_mut();
        let state = borrow.as_mut()?;
        state
            .metrics
            .record_completed(finished_at.saturating_duration_since(frame_started_at));
        let dirty_frame_deadline = if demand.dirty {
            let base = state.previous_frame_deadline.unwrap_or(finished_at);
            let next = next_loop_deadline(base, finished_at, state.interval);
            state.previous_frame_deadline = Some(next);
            Some(next)
        } else {
            state.previous_frame_deadline = None;
            None
        };
        let next = next_tick_deadline(TickInputs {
            now: finished_at,
            engine_deadline: demand.engine_deadline,
            platform_deadline: demand.platform_deadline,
            host_deadline: demand.host_deadline,
            dirty_frame_deadline,
        });
        let delay = next.saturating_duration_since(finished_at);
        Some((delay, Arc::clone(&state.dispatch)))
    });
    if let Some((delay, dispatch)) = scheduled {
        dispatch.dispatch_after(
            delay,
            Box::new(move || {
                if LOOP_GENERATION.with(|generation| generation.get()) == generation {
                    run_scheduled_tick();
                }
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EngineLoopMetrics, LoopDemand, MainThreadInput, coalesce_pointer_motion,
        dispatch_loop_batch, loop_interval, next_loop_deadline,
    };
    use slat_platform_api::legacy::{
        Point, PointerEvent, PointerOrigin, WindowFactChange, WindowId,
    };

    fn engine_loop_status() -> slat_ipc::EngineLoopStatus {
        slat_ipc::EngineLoopStatus {
            target_hz: 60,
            actual_hz: 0.0,
            completed_loops: 0,
            overrun_loops: 0,
            last_frame_milliseconds: 0.0,
            max_frame_milliseconds: 0.0,
            max_frame_milliseconds_scope: "daemonLifetime".into(),
            dirty_reason_counts: Default::default(),
            completed_reconciles: 0,
        }
    }

    fn moved(x: f64) -> MainThreadInput {
        MainThreadInput::Pointer(PointerEvent::MouseMoved {
            origin: PointerOrigin::Global,
            point: Point::new(x, x),
        })
    }

    fn dragged(x: f64) -> MainThreadInput {
        MainThreadInput::Pointer(PointerEvent::MouseDragged {
            origin: PointerOrigin::Global,
            point: Point::new(x, x),
        })
    }

    fn pointer_point(input: &MainThreadInput) -> (bool, Option<Point>) {
        let MainThreadInput::Pointer(event) = input else {
            return (false, None);
        };
        match event {
            PointerEvent::MouseDown { point, .. }
            | PointerEvent::MouseDragged { point, .. }
            | PointerEvent::MouseMoved { point, .. }
            | PointerEvent::MouseUp { point, .. } => (true, Some(*point)),
        }
    }

    #[test]
    fn completed_loops_report_the_observed_rate_and_overrun_statistics() {
        use std::time::{Duration, Instant};

        let started_at = Instant::now();
        let mut metrics = EngineLoopMetrics::new(60, started_at);
        metrics.record_completed(Duration::from_millis(25));
        metrics.record_completed(Duration::from_millis(10));

        let status = metrics.status(started_at + Duration::from_secs(2));

        assert_eq!(status.target_hz, 60);
        assert_eq!(status.completed_loops, 2);
        assert_eq!(status.overrun_loops, 1);
        assert!((status.actual_hz - 1.0).abs() < 1e-9);
        assert!((status.last_frame_milliseconds - 10.0).abs() < 1e-9);
        assert!((status.max_frame_milliseconds - 25.0).abs() < 1e-9);
    }

    #[test]
    fn loop_hz_maps_to_the_configured_target_interval() {
        for loop_hz in [1, 60, 120] {
            let actual = loop_interval(loop_hz).as_secs_f64();
            let expected = 1.0 / f64::from(loop_hz);
            assert!((actual - expected).abs() < 1e-9, "{loop_hz}Hz: {actual}");
        }
    }

    #[test]
    fn overrun_starts_the_next_loop_immediately_without_catch_up_backlog() {
        use std::time::{Duration, Instant};

        let interval = Duration::from_millis(20);
        let previous_deadline = Instant::now();
        let on_time = next_loop_deadline(
            previous_deadline,
            previous_deadline + Duration::from_millis(5),
            interval,
        );
        assert_eq!(on_time, previous_deadline + interval);

        let overrun_finished_at = previous_deadline + Duration::from_millis(95);
        assert_eq!(
            next_loop_deadline(previous_deadline, overrun_finished_at, interval),
            overrun_finished_at
        );
    }

    #[test]
    fn every_loop_batch_has_exactly_one_dirty_check_boundary_after_its_inputs() {
        let mut handled = Vec::new();
        dispatch_loop_batch(
            vec![
                moved(1.0),
                moved(2.0),
                MainThreadInput::WindowFact(WindowFactChange::Appeared(WindowId(7))),
            ],
            &engine_loop_status(),
            &mut |input, _| {
                match input {
                    MainThreadInput::Pointer(_) => handled.push("pointer"),
                    MainThreadInput::WindowFact(_) => handled.push("fact"),
                    MainThreadInput::StageManager(_) => handled.push("stage-manager"),
                    MainThreadInput::LoopBoundary => handled.push("boundary"),
                    _ => unreachable!("the test batch contains no other inputs"),
                }
                LoopDemand::default()
            },
        );
        assert_eq!(handled, ["pointer", "fact", "boundary"]);

        handled.clear();
        dispatch_loop_batch(Vec::new(), &engine_loop_status(), &mut |input, _| {
            assert!(matches!(input, MainThreadInput::LoopBoundary));
            handled.push("boundary");
            LoopDemand::default()
        });
        assert_eq!(handled, ["boundary"]);
    }

    #[test]
    fn coalesces_only_contiguous_pointer_motion_and_preserves_control_boundaries() {
        let inputs = vec![
            moved(1.0),
            dragged(2.0),
            moved(3.0),
            MainThreadInput::WindowFact(WindowFactChange::Appeared(WindowId(7))),
            dragged(4.0),
            dragged(5.0),
            MainThreadInput::Pointer(PointerEvent::MouseDown {
                modifiers: Default::default(),
                origin: PointerOrigin::Global,
                point: Point::new(6.0, 6.0),
            }),
            moved(7.0),
            MainThreadInput::Pointer(PointerEvent::MouseUp {
                origin: PointerOrigin::Global,
                point: Point::new(8.0, 8.0),
            }),
        ];

        let coalesced = coalesce_pointer_motion(inputs);

        assert_eq!(coalesced.len(), 6);
        assert_eq!(pointer_point(&coalesced[0]).1, Some(Point::new(3.0, 3.0)));
        assert!(matches!(
            coalesced[1],
            MainThreadInput::WindowFact(WindowFactChange::Appeared(WindowId(7)))
        ));
        assert_eq!(pointer_point(&coalesced[2]).1, Some(Point::new(5.0, 5.0)));
        assert_eq!(pointer_point(&coalesced[3]).1, Some(Point::new(6.0, 6.0)));
        assert_eq!(pointer_point(&coalesced[4]).1, Some(Point::new(7.0, 7.0)));
        assert_eq!(pointer_point(&coalesced[5]).1, Some(Point::new(8.0, 8.0)));
    }
}
