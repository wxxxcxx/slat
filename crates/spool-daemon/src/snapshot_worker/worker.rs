use super::refresh::{finish_resize, refresh_target};
use super::types::{RefreshTarget, ResizeCompletion, SnapshotWorkerEvent};
use spool_domain::{Capture, DiagnosticsReporting, SnapshotTarget, WindowId, WindowReading};
use std::collections::{BTreeMap, BTreeSet};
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
}

pub(crate) struct ThreadedSnapshotWorker<D, C, G> {
    desktop: D,
    capture: C,
    diagnostics: G,
    refresh_interval: Duration,
    blur_radius_points: f64,
    command_tx: Option<Sender<SnapshotCommand>>,
    event_rx: Receiver<SnapshotWorkerEvent>,
    event_tx: Sender<SnapshotWorkerEvent>,
    join: Option<JoinHandle<()>>,
}

impl<D, C, G> ThreadedSnapshotWorker<D, C, G>
where
    D: WindowReading + Clone + Send + 'static,
    C: Capture + Clone + Send + 'static,
    G: DiagnosticsReporting + Clone + Send + 'static,
{
    pub(crate) fn new(
        refresh_interval_ms: i64,
        desktop: D,
        capture: C,
        diagnostics: G,
        blur_radius_points: f64,
    ) -> Self {
        let (event_tx, event_rx) = mpsc::channel();
        Self {
            desktop,
            capture,
            diagnostics,
            refresh_interval: Duration::from_millis(refresh_interval_ms.max(50) as u64),
            blur_radius_points,
            command_tx: None,
            event_rx,
            event_tx,
            join: None,
        }
    }

    pub(crate) fn start(&mut self) {
        if self.command_tx.is_some() {
            return;
        }
        let (command_tx, command_rx) = mpsc::channel();
        let desktop = self.desktop.clone();
        let capture = self.capture.clone();
        let diagnostics = self.diagnostics.clone();
        let events = self.event_tx.clone();
        let interval = self.refresh_interval;
        let blur_radius_points = self.blur_radius_points;
        self.join = Some(thread::spawn(move || {
            run_worker(
                command_rx,
                events,
                desktop,
                capture,
                diagnostics,
                interval,
                blur_radius_points,
            );
        }));
        self.command_tx = Some(command_tx);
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
    events: Sender<SnapshotWorkerEvent>,
    desktop: D,
    capture: C,
    diagnostics: G,
    interval: Duration,
    blur_radius_points: f64,
) where
    D: WindowReading,
    C: Capture,
    G: DiagnosticsReporting,
{
    let mut targets = BTreeMap::<WindowId, RefreshTarget>::new();
    let mut next_refresh = Instant::now() + Duration::from_millis(100);
    loop {
        let wait = next_refresh.saturating_duration_since(Instant::now());
        match commands.recv_timeout(wait) {
            Ok(SnapshotCommand::Register {
                window_id,
                generation,
                target,
            }) => {
                let mut target = RefreshTarget::with_target(window_id, generation, target);
                target.blur_radius_points = blur_radius_points;
                if let Some(event) = refresh_target(&mut target, &desktop, &capture, &diagnostics) {
                    let _ = events.send(event);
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
                    let _ = events.send(event);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                refresh_all(&mut targets, &desktop, &capture, &diagnostics, &events);
                next_refresh = Instant::now() + interval;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if Instant::now() >= next_refresh {
            refresh_all(&mut targets, &desktop, &capture, &diagnostics, &events);
            next_refresh = Instant::now() + interval;
        }
    }
}

fn refresh_all<D, C, G>(
    targets: &mut BTreeMap<WindowId, RefreshTarget>,
    desktop: &D,
    capture: &C,
    diagnostics: &G,
    events: &Sender<SnapshotWorkerEvent>,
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
            let _ = events.send(event);
        }
    }
}
