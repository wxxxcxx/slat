use slat_platform_api::legacy::WindowSpaceMoveOutcome;
use slat_window_space_worker_protocol::{
    MAX_PROTOCOL_BYTES, WorkerOutcome, WorkerReply, WorkerState,
};
use std::io::Read;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

pub(super) const OUTPUT_CHANNEL_CAPACITY: usize = 16;
pub(super) const READER_FINALIZATION_TIMEOUT: Duration = Duration::from_millis(250);

#[derive(Default)]
struct CapturedOutput {
    bytes: Vec<u8>,
    truncated: bool,
    read_failed: bool,
}

pub(super) enum OutputEvent {
    Stdout(Vec<u8>),
    StdoutFinished { truncated: bool, read_failed: bool },
    StderrFinished,
}

pub(super) struct OutputCollector {
    receiver: Receiver<OutputEvent>,
    captured: CapturedOutput,
    stdout_finished: bool,
    stderr_finished: bool,
}

impl OutputCollector {
    pub(super) fn new(receiver: Receiver<OutputEvent>) -> Self {
        Self {
            receiver,
            captured: CapturedOutput::default(),
            stdout_finished: false,
            stderr_finished: false,
        }
    }

    pub(super) fn drain_available(&mut self) {
        while let Ok(event) = self.receiver.try_recv() {
            self.apply(event);
        }
    }

    pub(super) fn wait_for_event_until(&mut self, deadline: Instant) -> bool {
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        match self.receiver.recv_timeout(deadline - now) {
            Ok(event) => {
                self.apply(event);
                true
            }
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => {
                self.stdout_finished = true;
                self.stderr_finished = true;
                true
            }
        }
    }

    pub(super) fn is_finished(&self) -> bool {
        self.stdout_finished && self.stderr_finished
    }

    pub(super) fn wait_for_readers_after_reap(&mut self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            self.drain_available();
            if self.is_finished() {
                return;
            }
            if !self.wait_for_event_until(deadline) && Instant::now() >= deadline {
                return;
            }
        }
    }

    fn apply(&mut self, event: OutputEvent) {
        match event {
            OutputEvent::Stdout(bytes) => self.captured.bytes.extend_from_slice(&bytes),
            OutputEvent::StdoutFinished {
                truncated,
                read_failed,
            } => {
                self.captured.truncated = truncated;
                self.captured.read_failed = read_failed;
                self.stdout_finished = true;
            }
            OutputEvent::StderrFinished => self.stderr_finished = true,
        }
    }

    pub(super) fn classify(&self, status_success: bool) -> WorkerOutcome {
        classify_output(&self.captured, status_success)
    }

    /// Whether the worker has already reported a clean `Started` -> `Dispatched`
    /// sequence, so the caller can return immediately while the worker lingers
    /// in the background to keep the asynchronous SkyLight operation alive.
    pub(super) fn has_dispatched_cleanly(&self) -> bool {
        !self.captured.truncated
            && !self.captured.read_failed
            && self.captured.bytes.ends_with(b"\n")
            && classify_output(&self.captured, true) == WorkerOutcome::Dispatched
    }
}

pub(super) fn capture_stdout(mut reader: impl Read, sender: SyncSender<OutputEvent>) {
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 4096];
    let mut truncated = false;
    let mut read_failed = false;
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                let count = {
                    #[cfg(test)]
                    {
                        super::hook::delay_stdout_reader_for_test(&mut buffer, count)
                    }
                    #[cfg(not(test))]
                    {
                        count
                    }
                };
                let remaining = MAX_PROTOCOL_BYTES.saturating_sub(bytes.len());
                if count > remaining {
                    if remaining > 0 {
                        bytes.extend_from_slice(&buffer[..remaining]);
                        if sender
                            .send(OutputEvent::Stdout(buffer[..remaining].to_vec()))
                            .is_err()
                        {
                            return;
                        }
                    }
                    truncated = true;
                    break;
                }
                bytes.extend_from_slice(&buffer[..count]);
                if sender
                    .send(OutputEvent::Stdout(buffer[..count].to_vec()))
                    .is_err()
                {
                    return;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                read_failed = true;
                break;
            }
        }
    }
    let _ = sender.send(OutputEvent::StdoutFinished {
        truncated,
        read_failed,
    });
}

pub(super) fn drain_stderr(mut reader: impl Read, sender: SyncSender<OutputEvent>) {
    let mut buffer = [0_u8; 4096];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    let _ = sender.send(OutputEvent::StderrFinished);
}

fn classify_output(output: &CapturedOutput, status_success: bool) -> WorkerOutcome {
    let mut state = WorkerState::new();
    if output.truncated || output.read_failed {
        state.reject_protocol();
    }
    for line in output
        .bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        let Ok(reply) = WorkerReply::decode(line) else {
            state.reject_protocol();
            break;
        };
        if state.apply(reply.event).is_err() {
            break;
        }
    }
    state.finish(status_success)
}

pub(super) fn map_outcome(outcome: WorkerOutcome) -> WindowSpaceMoveOutcome {
    match outcome {
        WorkerOutcome::Dispatched => WindowSpaceMoveOutcome::Dispatched,
        WorkerOutcome::Unsupported => WindowSpaceMoveOutcome::Unsupported,
        WorkerOutcome::Failed => WindowSpaceMoveOutcome::Failed,
        WorkerOutcome::Indeterminate => WindowSpaceMoveOutcome::Indeterminate,
    }
}
