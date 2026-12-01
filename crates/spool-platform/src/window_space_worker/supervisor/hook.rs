use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};

pub(super) const DELAYED_STDOUT_READER_MARKER: &str = "__SPOOL_TEST_DELAY_STDOUT__";

static DELAYED_STDOUT_READER_HOOK: Mutex<Option<Arc<DelayedStdoutReaderHook>>> = Mutex::new(None);

pub(super) struct DelayedStdoutReaderHook {
    started_sender: SyncSender<()>,
    started_receiver: Mutex<Receiver<()>>,
    release_sender: SyncSender<()>,
    release_receiver: Mutex<Receiver<()>>,
    reaped_sender: mpsc::Sender<()>,
    reaped_receiver: Mutex<Receiver<()>>,
}

pub(super) struct DelayedStdoutReaderHookGuard(Arc<DelayedStdoutReaderHook>);

impl DelayedStdoutReaderHookGuard {
    pub(super) fn install() -> Self {
        let (started_sender, started_receiver) = mpsc::sync_channel(0);
        let (release_sender, release_receiver) = mpsc::sync_channel(0);
        let (reaped_sender, reaped_receiver) = mpsc::channel();
        let hook = Arc::new(DelayedStdoutReaderHook {
            started_sender,
            started_receiver: Mutex::new(started_receiver),
            release_sender,
            release_receiver: Mutex::new(release_receiver),
            reaped_sender,
            reaped_receiver: Mutex::new(reaped_receiver),
        });
        *DELAYED_STDOUT_READER_HOOK.lock().unwrap() = Some(Arc::clone(&hook));
        Self(hook)
    }

    pub(super) fn wait_until_stdout_blocked(&self) {
        self.0.started_receiver.lock().unwrap().recv().unwrap();
    }

    pub(super) fn wait_until_process_reaped(&self) {
        self.0.reaped_receiver.lock().unwrap().recv().unwrap();
    }

    pub(super) fn release_stdout(&self) {
        self.0.release_sender.send(()).unwrap();
    }
}

impl Drop for DelayedStdoutReaderHookGuard {
    fn drop(&mut self) {
        *DELAYED_STDOUT_READER_HOOK.lock().unwrap() = None;
    }
}

pub(super) fn delay_stdout_reader_for_test(buffer: &mut [u8], count: usize) -> usize {
    let marker = DELAYED_STDOUT_READER_MARKER.as_bytes();
    if count < marker.len() || &buffer[..marker.len()] != marker {
        return count;
    }
    let hook = DELAYED_STDOUT_READER_HOOK.lock().unwrap().as_ref().cloned();
    let Some(hook) = hook else {
        return count;
    };
    hook.started_sender.send(()).unwrap();
    hook.release_receiver.lock().unwrap().recv().unwrap();
    buffer.copy_within(marker.len()..count, 0);
    count - marker.len()
}

pub(super) fn notify_delayed_stdout_reader_reaped() {
    let hook = DELAYED_STDOUT_READER_HOOK.lock().unwrap().as_ref().cloned();
    if let Some(hook) = hook {
        hook.reaped_sender.send(()).unwrap();
    }
}
