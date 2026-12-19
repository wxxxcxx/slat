//! Background thread executing off-Space AX hydration reads and background
//! pre-layout off-Space writes plus their compositor frame readbacks.
//!
//! The engine loop owns the state machine and consumes [`BgSpaceEvent`]s on
//! its tick boundary; the thread only performs the blocking platform calls.

use spool_domain::{
    OffSpaceWindowFacts, ProcessId, ReadError, Rect, SpaceId, WindowId, WindowReading,
    WindowWriteError, WindowWriting, WriteIntent,
};
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, Sender};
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
    pub(crate) fn new<D, W>(desktop: D, writer: W) -> Self
    where
        D: WindowReading + Send + 'static,
        W: WindowWriting + Send + 'static,
    {
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let spawn = thread::Builder::new()
            .name("spool-bg-space-worker".into())
            .spawn(move || run_worker(command_rx, event_tx, desktop, writer));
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
) where
    D: WindowReading,
    W: WindowWriting,
{
    while let Ok(command) = commands.recv() {
        match command {
            BgSpaceCommand::Hydrate(request) => {
                let result = desktop.off_space_window_facts(request.pid, request.window);
                if events
                    .send(BgSpaceEvent::Hydrated { request, result })
                    .is_err()
                {
                    break;
                }
            }
            BgSpaceCommand::LayoutWrites(request) => {
                let write_results = request
                    .writes
                    .iter()
                    .map(|write| (write.window, writer.write(write.window, write.intent)))
                    .collect();
                let server_frames = request
                    .place_targets
                    .keys()
                    .map(|window| (*window, desktop.window_server_frame(*window)))
                    .collect();
                if events
                    .send(BgSpaceEvent::LayoutApplied {
                        space: request.space,
                        place_targets: request.place_targets,
                        write_results,
                        server_frames,
                    })
                    .is_err()
                {
                    break;
                }
            }
        }
    }
}
