use super::refresh::{finish_resize, refresh_target};
use super::types::{RefreshTarget, ResizeCompletion, SnapshotWorkerEvent};
use slat_platform_api::SnapshotWake;
use slat_platform_api::legacy::{
    Capture, DiagnosticsReporting, SnapshotTarget, WindowId, WindowReading,
};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

enum SnapshotCommand {
    Register {
        window_id: WindowId,
        generation: u64,
        target: SnapshotTarget,
    },
    Unregister {
        window_id: WindowId,
    },
    ResizeResult {
        window_id: WindowId,
        generation: u64,
        completion: ResizeCompletion,
    },
    /// The single tick scheduler's refresh beat; the worker thread performs
    /// the blocking capture off the main thread.
    Refresh,
}

struct SnapshotEventSender {
    events: Sender<SnapshotWorkerEvent>,
    wake: Option<Arc<dyn SnapshotWake>>,
}

impl SnapshotEventSender {
    fn send(&self, event: SnapshotWorkerEvent) {
        if self.events.send(event).is_ok()
            && let Some(wake) = &self.wake
        {
            wake.wake();
        }
    }
}

pub struct ThreadedSnapshotWorker<D, C, G> {
    desktop: D,
    capture: C,
    diagnostics: G,
    refresh_interval: Duration,
    command_tx: Option<Sender<SnapshotCommand>>,
    event_rx: Receiver<SnapshotWorkerEvent>,
    event_tx: Sender<SnapshotWorkerEvent>,
    wake: Option<Arc<dyn SnapshotWake>>,
    next_refresh: Cell<Option<Instant>>,
    join: Option<JoinHandle<()>>,
}

impl<D, C, G> ThreadedSnapshotWorker<D, C, G>
where
    D: WindowReading + Clone + Send + 'static,
    C: Capture + Clone + Send + 'static,
    G: DiagnosticsReporting + Clone + Send + 'static,
{
    pub fn new(refresh_interval_ms: i64, desktop: D, capture: C, diagnostics: G) -> Self {
        let (event_tx, event_rx) = mpsc::channel();
        Self {
            desktop,
            capture,
            diagnostics,
            refresh_interval: Duration::from_millis(refresh_interval_ms.max(50) as u64),
            command_tx: None,
            event_rx,
            event_tx,
            wake: None,
            next_refresh: Cell::new(None),
            join: None,
        }
    }

    pub fn with_wake(mut self, wake: Arc<dyn SnapshotWake>) -> Self {
        self.wake = Some(wake);
        self
    }

    pub(crate) fn start(&mut self) {
        if self.command_tx.is_some() {
            return;
        }
        let (command_tx, command_rx) = mpsc::channel();
        let desktop = self.desktop.clone();
        let capture = self.capture.clone();
        let diagnostics = self.diagnostics.clone();
        let events = SnapshotEventSender {
            events: self.event_tx.clone(),
            wake: self.wake.clone(),
        };
        self.join = Some(thread::spawn(move || {
            run_worker(command_rx, events, desktop, capture, diagnostics);
        }));
        self.command_tx = Some(command_tx);
    }

    /// Send the periodic refresh command when the tick clock reaches the
    /// configured interval. The first call arms the schedule.
    pub(crate) fn refresh_if_due(&self, now: Instant) {
        let Some(sender) = &self.command_tx else {
            return;
        };
        match self.next_refresh.get() {
            None => self.next_refresh.set(Some(now + self.refresh_interval)),
            Some(at) if now < at => {}
            Some(_) => {
                self.next_refresh.set(Some(now + self.refresh_interval));
                let _ = sender.send(SnapshotCommand::Refresh);
            }
        }
    }

    pub(crate) fn next_deadline(&self, now: Instant) -> Option<Instant> {
        self.command_tx.as_ref()?;
        Some(
            self.next_refresh
                .get()
                .unwrap_or(now + self.refresh_interval),
        )
    }

    pub(crate) fn stop(&mut self) {
        self.command_tx.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }

    pub(crate) fn register(&self, window_id: WindowId, generation: u64, target: SnapshotTarget) {
        if let Some(sender) = &self.command_tx {
            let _ = sender.send(SnapshotCommand::Register {
                window_id,
                generation,
                target,
            });
        }
    }

    pub(crate) fn unregister(&self, window_id: WindowId) {
        if let Some(sender) = &self.command_tx {
            let _ = sender.send(SnapshotCommand::Unregister { window_id });
        }
    }

    pub(crate) fn resize_completed(
        &self,
        window_id: WindowId,
        generation: u64,
        completion: ResizeCompletion,
    ) {
        if let Some(sender) = &self.command_tx {
            let _ = sender.send(SnapshotCommand::ResizeResult {
                window_id,
                generation,
                completion,
            });
        }
    }

    pub(crate) fn drain_events(&self) -> Vec<SnapshotWorkerEvent> {
        self.event_rx.try_iter().collect()
    }
}

fn run_worker<D, C, G>(
    commands: Receiver<SnapshotCommand>,
    events: SnapshotEventSender,
    desktop: D,
    capture: C,
    diagnostics: G,
) where
    D: WindowReading,
    C: Capture,
    G: DiagnosticsReporting,
{
    let mut targets = BTreeMap::<WindowId, RefreshTarget>::new();
    loop {
        match commands.recv() {
            Ok(SnapshotCommand::Register {
                window_id,
                generation,
                target,
            }) => {
                let mut target = RefreshTarget::with_target(window_id, generation, target);
                if let Some(event) = refresh_target(&mut target, &desktop, &capture, &diagnostics) {
                    events.send(event);
                }
                targets.insert(window_id, target);
            }
            Ok(SnapshotCommand::Unregister { window_id }) => {
                targets.remove(&window_id);
            }
            Ok(SnapshotCommand::ResizeResult {
                window_id,
                generation,
                completion,
            }) => {
                let Some(target) = targets.get_mut(&window_id) else {
                    continue;
                };
                if target.generation != generation {
                    continue;
                }
                if let Some(event) = finish_resize(target, completion, &capture, &diagnostics) {
                    events.send(event);
                }
            }
            Ok(SnapshotCommand::Refresh) => {
                refresh_all(&mut targets, &desktop, &capture, &diagnostics, &events);
            }
            Err(_) => break,
        }
    }
}

fn refresh_all<D, C, G>(
    targets: &mut BTreeMap<WindowId, RefreshTarget>,
    desktop: &D,
    capture: &C,
    diagnostics: &G,
    events: &SnapshotEventSender,
) where
    D: WindowReading,
    C: Capture,
    G: DiagnosticsReporting,
{
    let ids = targets.keys().copied().collect::<BTreeSet<_>>();
    for window_id in ids {
        let Some(target) = targets.get_mut(&window_id) else {
            continue;
        };
        if let Some(event) = refresh_target(target, desktop, capture, diagnostics) {
            events.send(event);
        }
    }
}
