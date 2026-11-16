use spool_domain::{HotkeyAction, PointerEvent, SystemEvent, WindowFactChange};
use spool_ipc::{RPCRequest, RPCResponse};
use spool_platform::{dispatch_after_to_main, dispatch_async_to_main};
use std::cell::RefCell;
use std::sync::mpsc::{Receiver, Sender, SyncSender};
use std::time::Duration;

pub(crate) struct MainThreadCall {
    pub request: RPCRequest,
    pub response: SyncSender<RPCResponse>,
}

pub(crate) enum MainThreadInput {
    Rpc(MainThreadCall),
    Hotkey(HotkeyAction),
    WindowFact(WindowFactChange),
    SystemEvent(SystemEvent),
    Pointer(PointerEvent),
    ExitSignal(i32),
    Tick,
}

type InputHandler = Box<dyn FnMut(MainThreadInput)>;
type HandlerSlot = RefCell<Option<InputHandler>>;

thread_local! {
    static HANDLER: HandlerSlot = const { RefCell::new(None) };
}

pub(crate) fn start(
    inputs: Receiver<MainThreadInput>,
    input_tx: Sender<MainThreadInput>,
    handler: impl FnMut(MainThreadInput) + 'static,
) {
    HANDLER.with(|slot| *slot.borrow_mut() = Some(Box::new(handler)));
    let tick_tx = input_tx.clone();
    dispatch_async_to_main(move || pump(inputs, input_tx));
    schedule_tick(tick_tx);
}

fn pump(inputs: Receiver<MainThreadInput>, input_tx: Sender<MainThreadInput>) {
    loop {
        match inputs.try_recv() {
            Ok(input) => HANDLER.with(|slot| {
                if let Some(handler) = slot.borrow_mut().as_mut() {
                    handler(input);
                }
            }),
            Err(std::sync::mpsc::TryRecvError::Empty) => break,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
        }
    }
    let next_inputs = inputs;
    let next_tx = input_tx;
    dispatch_after_to_main(Duration::from_millis(10), move || {
        pump(next_inputs, next_tx)
    });
}

fn schedule_tick(input_tx: Sender<MainThreadInput>) {
    dispatch_after_to_main(Duration::from_millis(300), move || {
        let _ = input_tx.send(MainThreadInput::Tick);
        schedule_tick(input_tx);
    });
}
