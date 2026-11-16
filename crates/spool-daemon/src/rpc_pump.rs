use spool_ipc::{RPCRequest, RPCResponse};
use spool_platform::{dispatch_after_to_main, dispatch_async_to_main};
use std::sync::mpsc::{Receiver, SyncSender};
use std::time::Duration;

pub(crate) struct MainThreadCall {
    pub request: RPCRequest,
    pub response: SyncSender<RPCResponse>,
}

pub(crate) fn start(
    calls: Receiver<MainThreadCall>,
    handler: impl FnMut(RPCRequest) -> RPCResponse + Send + 'static,
) {
    dispatch_async_to_main(move || pump(calls, handler));
}

fn pump(
    calls: Receiver<MainThreadCall>,
    mut handler: impl FnMut(RPCRequest) -> RPCResponse + Send + 'static,
) {
    loop {
        match calls.try_recv() {
            Ok(call) => {
                let response = handler(call.request);
                let _ = call.response.send(response);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => break,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
        }
    }
    dispatch_after_to_main(Duration::from_millis(10), move || pump(calls, handler));
}
