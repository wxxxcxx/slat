use spool_domain::{KeyBinding, PointerEvent, SystemEvent, WindowFactChange};
use spool_ipc::{RPCRequest, RPCResponse};
use spool_platform::{dispatch_after_to_main, dispatch_async_to_main};
use std::cell::RefCell;
use std::sync::mpsc::{Receiver, Sender, SyncSender};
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
    Pointer(PointerEvent),
    ExitSignal(i32),
    LoopBoundary,
}

fn next_loop_deadline(
    previous_deadline: std::time::Instant,
    finished_at: std::time::Instant,
    interval: Duration,
) -> std::time::Instant {
    (previous_deadline + interval).max(finished_at)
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

fn dispatch_loop_batch(inputs: Vec<MainThreadInput>, handler: &mut dyn FnMut(MainThreadInput)) {
    for input in coalesce_pointer_motion(inputs) {
        handler(input);
    }
    handler(MainThreadInput::LoopBoundary);
}

fn loop_interval(loop_hz: u32) -> Duration {
    Duration::from_secs_f64(1.0 / f64::from(loop_hz.clamp(1, 120)))
}

type InputHandler = Box<dyn FnMut(MainThreadInput)>;
type HandlerSlot = RefCell<Option<InputHandler>>;

thread_local! {
    static HANDLER: HandlerSlot = const { RefCell::new(None) };
}

pub(crate) fn start(
    inputs: Receiver<MainThreadInput>,
    input_tx: Sender<MainThreadInput>,
    loop_hz: u32,
    handler: impl FnMut(MainThreadInput) + 'static,
) {
    HANDLER.with(|slot| *slot.borrow_mut() = Some(Box::new(handler)));
    let interval = loop_interval(loop_hz);
    dispatch_async_to_main(move || run_engine_loop(inputs, input_tx, interval, Instant::now()));
}

fn run_engine_loop(
    inputs: Receiver<MainThreadInput>,
    _input_tx: Sender<MainThreadInput>,
    interval: Duration,
    previous_deadline: Instant,
) {
    let mut batch = Vec::new();
    let connected = loop {
        match inputs.try_recv() {
            Ok(input) => batch.push(input),
            Err(std::sync::mpsc::TryRecvError::Empty) => break true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => break false,
        }
    };
    if !connected {
        return;
    }

    HANDLER.with(|slot| {
        if let Some(handler) = slot.borrow_mut().as_mut() {
            dispatch_loop_batch(batch, handler);
        }
    });

    let finished_at = Instant::now();
    let next_deadline = next_loop_deadline(previous_deadline, finished_at, interval);
    let delay = next_deadline.saturating_duration_since(finished_at);
    dispatch_after_to_main(delay, move || {
        run_engine_loop(inputs, _input_tx, interval, next_deadline)
    });
}

#[cfg(test)]
mod tests {
    use super::{
        MainThreadInput, coalesce_pointer_motion, dispatch_loop_batch, loop_interval,
        next_loop_deadline,
    };
    use spool_domain::{Point, PointerEvent, PointerOrigin, WindowFactChange, WindowId};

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
            &mut |input| match input {
                MainThreadInput::Pointer(_) => handled.push("pointer"),
                MainThreadInput::WindowFact(_) => handled.push("fact"),
                MainThreadInput::LoopBoundary => handled.push("boundary"),
                _ => unreachable!("the test batch contains no other inputs"),
            },
        );
        assert_eq!(handled, ["pointer", "fact", "boundary"]);

        handled.clear();
        dispatch_loop_batch(Vec::new(), &mut |input| {
            assert!(matches!(input, MainThreadInput::LoopBoundary));
            handled.push("boundary");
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
