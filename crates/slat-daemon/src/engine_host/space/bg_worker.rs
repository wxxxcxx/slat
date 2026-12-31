//! Background thread executing off-Space AX hydration reads and compositor
//! frame readbacks for background Space pre-layout.
//!
//! The engine loop owns the state machine and consumes [`BgSpaceEvent`]s on
//! its tick boundary; the thread only performs the blocking platform calls.
//! Live background pre-layout writes are issued by Engine convergence
//! ([`BgLayoutWriteRequest::engine_owned`]); the in-worker write stays only as
//! the deterministic legacy test seam.

use crate::engine_loop::LoopWake;
use slat_platform_api::legacy::{
    OffSpaceWindowFacts, ProcessId, ReadError, Rect, SpaceId, WindowId, WindowReading,
    WindowWriteError, WindowWriting, WriteIntent,
};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;

/// One background window waiting for its off-Space AX facts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BgHydrateRequest {
    pub space: SpaceId,
    pub window: WindowId,
    pub pid: ProcessId,
    pub screen_bounds: Rect,
    pub attempts: u32,
}

/// One off-Space placement the background layout pass planned.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BgPlannedWrite {
    pub window: WindowId,
    pub intent: WriteIntent,
}

/// One Space's planned background pre-layout writes and their target frames.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BgLayoutWriteRequest {
    pub space: SpaceId,
    pub writes: Vec<BgPlannedWrite>,
    pub place_targets: BTreeMap<WindowId, Rect>,
    /// The live daemon already issued these writes through Engine
    /// convergence; the worker only reads back the compositor frames. The
    /// legacy in-worker write remains the deterministic test seam.
    pub engine_owned: bool,
}

/// Result event the background worker returns to the engine loop.
#[derive(Debug)]
pub(crate) enum BgSpaceEvent {
    Hydrated {
        request: BgHydrateRequest,
        result: Result<Option<OffSpaceWindowFacts>, ReadError>,
    },
    LayoutApplied {
        space: SpaceId,
        place_targets: BTreeMap<WindowId, Rect>,
        write_results: Vec<(WindowId, Result<(), WindowWriteError>)>,
        server_frames: BTreeMap<WindowId, Option<Rect>>,
    },
}

/// Seam between the engine host and its background Space worker.
pub(crate) trait BackgroundSpaceWorker {
    fn submit_hydrate(&mut self, request: BgHydrateRequest) -> bool;
    fn submit_layout_writes(&mut self, request: BgLayoutWriteRequest) -> bool;
    fn drain_events(&mut self) -> Vec<BgSpaceEvent>;
    /// One-shot startup failure report, surfaced by the engine diagnostics.
    fn take_startup_error(&mut self) -> Option<String> {
        None
    }
}

enum BgSpaceCommand {
    Hydrate(BgHydrateRequest),
    LayoutWrites(BgLayoutWriteRequest),
}

/// Production worker: one dedicated thread with a command channel and an
/// event channel.
pub(crate) struct ThreadedBgSpaceWorker {
    command_tx: Option<Sender<BgSpaceCommand>>,
    event_rx: Receiver<BgSpaceEvent>,
    startup_error: Option<String>,
}

impl ThreadedBgSpaceWorker {
    #[cfg(test)]
    pub(crate) fn new<D, W>(desktop: D, writer: W) -> Self
    where
        D: WindowReading + Send + 'static,
        W: WindowWriting + Send + 'static,
    {
        Self::spawn(desktop, writer, None)
    }

    /// Production worker that wakes the single tick scheduler when its results
    /// land, so the next frame advances without waiting for the idle fallback.
    pub(crate) fn new_with_wake<D, W>(desktop: D, writer: W, wake: Arc<LoopWake>) -> Self
    where
        D: WindowReading + Send + 'static,
        W: WindowWriting + Send + 'static,
    {
        Self::spawn(desktop, writer, Some(wake))
    }

    fn spawn<D, W>(desktop: D, writer: W, wake: Option<Arc<LoopWake>>) -> Self
    where
        D: WindowReading + Send + 'static,
        W: WindowWriting + Send + 'static,
    {
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let spawn = thread::Builder::new()
            .name("slat-bg-space-worker".into())
            .spawn(move || run_worker(command_rx, event_tx, desktop, writer, wake));
        let startup_error = spawn.err().map(|error| error.to_string());
        Self {
            command_tx: startup_error.is_none().then_some(command_tx),
            event_rx,
            startup_error,
        }
    }

    fn submit(&self, command: BgSpaceCommand) -> bool {
        self.command_tx
            .as_ref()
            .is_some_and(|sender| sender.send(command).is_ok())
    }
}

impl BackgroundSpaceWorker for ThreadedBgSpaceWorker {
    fn submit_hydrate(&mut self, request: BgHydrateRequest) -> bool {
        self.submit(BgSpaceCommand::Hydrate(request))
    }

    fn submit_layout_writes(&mut self, request: BgLayoutWriteRequest) -> bool {
        self.submit(BgSpaceCommand::LayoutWrites(request))
    }

    fn drain_events(&mut self) -> Vec<BgSpaceEvent> {
        self.event_rx.try_iter().collect()
    }

    fn take_startup_error(&mut self) -> Option<String> {
        self.startup_error.take()
    }
}

impl Drop for ThreadedBgSpaceWorker {
    fn drop(&mut self) {
        // Closing the command channel makes `recv` fail after any in-flight
        // command finishes; the thread exits on its own without blocking the
        // main thread with a join.
        self.command_tx.take();
    }
}

fn run_worker<D, W>(
    commands: Receiver<BgSpaceCommand>,
    events: Sender<BgSpaceEvent>,
    desktop: D,
    writer: W,
    wake: Option<Arc<LoopWake>>,
) where
    D: WindowReading,
    W: WindowWriting,
{
    let wake = wake.as_ref();
    let mut pending_layouts: VecDeque<BgLayoutWriteRequest> = VecDeque::new();
    let mut pending_hydrates: VecDeque<BgHydrateRequest> = VecDeque::new();
    loop {
        let mut disconnected = false;
        // Fold every command already waiting in the channel into the two
        // priority queues. `LayoutWrites` always outranks hydration so slow
        // off-Space AX scans cannot starve pre-layout writes.
        loop {
            match commands.try_recv() {
                Ok(BgSpaceCommand::LayoutWrites(request)) => pending_layouts.push_back(request),
                Ok(BgSpaceCommand::Hydrate(request)) => pending_hydrates.push_back(request),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if let Some(request) = pending_layouts.pop_front() {
            if !execute_layout(&desktop, &writer, &events, wake, request) {
                break;
            }
        } else if let Some(request) = pending_hydrates.pop_front() {
            if !execute_hydrate(&desktop, &events, wake, request) {
                break;
            }
        } else if disconnected {
            break;
        } else {
            match commands.recv() {
                Ok(BgSpaceCommand::LayoutWrites(request)) => {
                    if !execute_layout(&desktop, &writer, &events, wake, request) {
                        break;
                    }
                }
                Ok(BgSpaceCommand::Hydrate(request)) => {
                    if !execute_hydrate(&desktop, &events, wake, request) {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    }
}

/// Test adapter: executes off-Space hydration and pre-layout writes inline on
/// the calling thread and buffers the resulting [`BgSpaceEvent`]s for
/// `drain_events`, exercising the exact same state machine as production.
#[cfg(test)]
pub(crate) struct InlineBgSpaceWorker<D, W> {
    desktop: D,
    writer: W,
    events: Vec<BgSpaceEvent>,
}

#[cfg(test)]
impl<D, W> InlineBgSpaceWorker<D, W> {
    pub(crate) fn new(desktop: D, writer: W) -> Self {
        Self {
            desktop,
            writer,
            events: Vec::new(),
        }
    }
}

#[cfg(test)]
impl<D: WindowReading, W: WindowWriting> BackgroundSpaceWorker for InlineBgSpaceWorker<D, W> {
    fn submit_hydrate(&mut self, request: BgHydrateRequest) -> bool {
        self.events.push(run_hydrate(&self.desktop, request));
        true
    }

    fn submit_layout_writes(&mut self, request: BgLayoutWriteRequest) -> bool {
        self.events
            .push(run_layout(&self.desktop, &self.writer, request));
        true
    }

    fn drain_events(&mut self) -> Vec<BgSpaceEvent> {
        std::mem::take(&mut self.events)
    }
}

/// Placeholder worker used until `EngineHost::with_bg_worker` installs the
/// production or test adapter.
pub(crate) struct NoopBgSpaceWorker;

impl BackgroundSpaceWorker for NoopBgSpaceWorker {
    fn submit_hydrate(&mut self, _request: BgHydrateRequest) -> bool {
        false
    }

    fn submit_layout_writes(&mut self, _request: BgLayoutWriteRequest) -> bool {
        false
    }

    fn drain_events(&mut self) -> Vec<BgSpaceEvent> {
        Vec::new()
    }
}

fn run_hydrate<D: WindowReading>(desktop: &D, request: BgHydrateRequest) -> BgSpaceEvent {
    let result = desktop.off_space_window_facts(request.pid, request.window);
    BgSpaceEvent::Hydrated { request, result }
}

fn run_layout<D: WindowReading, W: WindowWriting>(
    desktop: &D,
    writer: &W,
    request: BgLayoutWriteRequest,
) -> BgSpaceEvent {
    let write_results = if request.engine_owned {
        request
            .writes
            .iter()
            .map(|write| (write.window, Ok(())))
            .collect()
    } else {
        request
            .writes
            .iter()
            .map(|write| (write.window, writer.write(write.window, write.intent)))
            .collect()
    };
    let server_frames = request
        .place_targets
        .keys()
        .map(|window| (*window, desktop.window_server_frame(*window)))
        .collect();
    BgSpaceEvent::LayoutApplied {
        space: request.space,
        place_targets: request.place_targets,
        write_results,
        server_frames,
    }
}

fn emit_event(
    events: &Sender<BgSpaceEvent>,
    wake: Option<&Arc<LoopWake>>,
    event: BgSpaceEvent,
) -> bool {
    let sent = events.send(event).is_ok();
    if sent && let Some(wake) = wake {
        wake.wake();
    }
    sent
}

fn execute_hydrate<D: WindowReading>(
    desktop: &D,
    events: &Sender<BgSpaceEvent>,
    wake: Option<&Arc<LoopWake>>,
    request: BgHydrateRequest,
) -> bool {
    emit_event(events, wake, run_hydrate(desktop, request))
}

fn execute_layout<D: WindowReading, W: WindowWriting>(
    desktop: &D,
    writer: &W,
    events: &Sender<BgSpaceEvent>,
    wake: Option<&Arc<LoopWake>>,
    request: BgLayoutWriteRequest,
) -> bool {
    emit_event(events, wake, run_layout(desktop, writer, request))
}
