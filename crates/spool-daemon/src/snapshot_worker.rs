//! Background snapshot sizing and capture.

use spool_domain::WindowReading;
use spool_domain::{
    Capture, CaptureFailure, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, Rect,
    SnapshotTarget, WindowId, WindowScreenshot,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub(crate) struct RefreshTarget {
    window_id: WindowId,
    target: SnapshotTarget,
    generation: u64,
    last_captured_ratio: Option<f64>,
    resized_ratio: Option<f64>,
    resize_requested: bool,
    /// Whether this deferral episode was already diagnosed, so a grace period
    /// spanning several refreshes leaves one record instead of one per tick.
    deferred_reported: bool,
    title: Option<String>,
}

impl RefreshTarget {
    #[cfg(test)]
    pub(crate) fn new(
        window_id: WindowId,
        _proxy_rect: spool_domain::Rect,
        generation: u64,
        best_capture_size: spool_domain::Size,
    ) -> Self {
        let target = SnapshotTarget {
            target_aspect_ratio: if best_capture_size.height > 0.0 {
                best_capture_size.width / best_capture_size.height
            } else {
                1.0
            },
            best_capture_size,
        };
        Self::with_target(window_id, generation, target)
    }

    fn with_target(window_id: WindowId, generation: u64, target: SnapshotTarget) -> Self {
        Self {
            window_id,
            target,
            generation,
            last_captured_ratio: None,
            resized_ratio: None,
            resize_requested: false,
            deferred_reported: false,
            title: None,
        }
    }
}

/// What happened to a worker's resize request. The engine loop answers every
/// `ResizeRequest` with one of these; a skipped write is never `Completed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResizeCompletion {
    /// The park write was issued; the worker may capture the new geometry.
    Completed,
    /// The window's frame is owned by another action, so nothing was written.
    /// The old ratio stays and the next refresh asks again rather than
    /// treating the skipped write as reached (ADR-0032 constraint 3).
    Deferred,
    /// The park write was issued but the platform refused it.
    Refused(String),
}

#[derive(Debug, Clone)]
pub(crate) enum SnapshotWorkerEvent {
    ResizeRequest {
        window_id: WindowId,
        generation: u64,
        frame: Rect,
    },
    Ready {
        window_id: WindowId,
        generation: u64,
        screenshot: WindowScreenshot,
    },
    PermissionDenied {
        window_id: WindowId,
        generation: u64,
    },
    Unavailable {
        window_id: WindowId,
        generation: u64,
    },
}

impl SnapshotWorkerEvent {
    pub(crate) fn window_id(&self) -> WindowId {
        match self {
            Self::ResizeRequest { window_id, .. }
            | Self::Ready { window_id, .. }
            | Self::PermissionDenied { window_id, .. }
            | Self::Unavailable { window_id, .. } => *window_id,
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        match self {
            Self::ResizeRequest { generation, .. }
            | Self::Ready { generation, .. }
            | Self::PermissionDenied { generation, .. }
            | Self::Unavailable { generation, .. } => *generation,
        }
    }
}

pub(crate) fn refresh_target<D, C, G>(
    target: &mut RefreshTarget,
    desktop: &D,
    capture: &C,
    diagnostics: &G,
) -> Option<SnapshotWorkerEvent>
where
    D: WindowReading,
    C: Capture,
    G: DiagnosticsReporting,
{
    let live = desktop.live_window(target.window_id).ok().flatten()?;
    target.title = live.title.clone();
    let needs_resize = target
        .resized_ratio
        .is_none_or(|ratio| (ratio - target.target.target_aspect_ratio).abs() > 0.02);
    if needs_resize && !target.resize_requested {
        let origin = live.frame?.origin;
        target.resize_requested = true;
        return Some(SnapshotWorkerEvent::ResizeRequest {
            window_id: target.window_id,
            generation: target.generation,
            frame: Rect::new(
                origin.x,
                origin.y,
                target.target.best_capture_size.width,
                target.target.best_capture_size.height,
            ),
        });
    }
    if target.resize_requested {
        return None;
    }

    capture_target(target, capture, diagnostics)
}

pub(crate) fn finish_resize<C, G>(
    target: &mut RefreshTarget,
    completion: ResizeCompletion,
    capture: &C,
    diagnostics: &G,
) -> Option<SnapshotWorkerEvent>
where
    C: Capture,
    G: DiagnosticsReporting,
{
    target.resize_requested = false;
    if completion == ResizeCompletion::Deferred {
        // Nothing was written, so the old ratio still describes the window.
        // Leave one diagnosable record per deferral episode (a grace period
        // can span several refreshes); the next refresh re-issues the request.
        if !target.deferred_reported {
            target.deferred_reported = true;
            diagnostics.report(DiagnosticEvent::new(
                DiagnosticLevel::Info,
                "stand-in resize deferred; the snapshot keeps its previous ratio and retries",
                diagnostic_fields(target.window_id, Some("deferred")),
                BTreeMap::new(),
            ));
        }
        // A window whose resize is suppressed for a whole episode (ADR-0041
        // layout transitions, ADR-0040 drags) and never captured yet would
        // otherwise starve its stand-in of any frame — the cover renders as
        // blank glass. Let one old-ratio capture through; the presenter
        // stretches it, the accepted degraded look for a suppressed episode.
        // A failed capture keeps `last_captured_ratio` unset, so the next
        // deferral retries rather than silently dropping the attempt.
        if target.last_captured_ratio.is_none() {
            return capture_target(target, capture, diagnostics);
        }
        return None;
    }
    target.deferred_reported = false;
    target.resized_ratio = Some(target.target.target_aspect_ratio);
    if let ResizeCompletion::Refused(reason) = completion {
        report_write_refusal(
            diagnostics,
            target.window_id,
            &reason,
            target.title.as_deref(),
        );
    }
    capture_target(target, capture, diagnostics)
}

fn capture_target<C, G>(
    target: &mut RefreshTarget,
    capture: &C,
    diagnostics: &G,
) -> Option<SnapshotWorkerEvent>
where
    C: Capture,
    G: DiagnosticsReporting,
{
    match capture.capture(target.window_id) {
        Ok(screenshot) => {
            target.last_captured_ratio = Some(target.target.target_aspect_ratio);
            Some(SnapshotWorkerEvent::Ready {
                window_id: target.window_id,
                generation: target.generation,
                screenshot,
            })
        }
        Err(CaptureFailure::PermissionDenied) => {
            let event = DiagnosticEvent::new(
                DiagnosticLevel::Error,
                "Screen Recording permission denied; stand-in keeps its current content until a new snapshot arrives",
                diagnostic_fields(target.window_id, None),
                BTreeMap::new(),
            );
            diagnostics.report(event);
            Some(SnapshotWorkerEvent::PermissionDenied {
                window_id: target.window_id,
                generation: target.generation,
            })
        }
        Err(CaptureFailure::Unavailable(reason)) => {
            if diagnostics.is_enabled(DiagnosticLevel::Debug) {
                diagnostics.report(DiagnosticEvent::new(
                    DiagnosticLevel::Debug,
                    "window capture unavailable",
                    diagnostic_fields(target.window_id, Some(&reason)),
                    BTreeMap::new(),
                ));
            }
            Some(SnapshotWorkerEvent::Unavailable {
                window_id: target.window_id,
                generation: target.generation,
            })
        }
    }
}

fn report_write_refusal(
    diagnostics: &dyn DiagnosticsReporting,
    window_id: WindowId,
    reason: &str,
    title: Option<&str>,
) {
    let mut private_fields = BTreeMap::new();
    if let Some(title) = title {
        private_fields.insert("title".into(), title.into());
    }
    diagnostics.report(DiagnosticEvent::new(
        DiagnosticLevel::Error,
        "window write refused",
        diagnostic_fields(window_id, Some(reason)),
        private_fields,
    ));
}

fn diagnostic_fields(window_id: WindowId, reason: Option<&str>) -> BTreeMap<String, String> {
    let mut fields = BTreeMap::new();
    fields.insert("window".into(), window_id.0.to_string());
    if let Some(reason) = reason {
        fields.insert("reason".into(), reason.into());
    }
    fields
}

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
    pub(crate) fn new(refresh_interval_ms: i64, desktop: D, capture: C, diagnostics: G) -> Self {
        let (event_tx, event_rx) = mpsc::channel();
        Self {
            desktop,
            capture,
            diagnostics,
            refresh_interval: Duration::from_millis(refresh_interval_ms.max(50) as u64),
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
        self.join = Some(thread::spawn(move || {
            run_worker(command_rx, events, desktop, capture, diagnostics, interval);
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

#[cfg(test)]
mod tests {
    use super::{RefreshTarget, ResizeCompletion, finish_resize, refresh_target};
    use spool_domain::{
        Capture, CaptureFailure, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting,
        LiveWindow, Point, ProcessId, ReadError, Rect, Size, SnapshotTarget, Window,
        WindowFilterOptions, WindowId, WindowLayer, WindowReading, WindowScreenshot,
    };
    use std::cell::RefCell;
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    struct Desktop {
        live: LiveWindow,
    }

    impl WindowReading for Desktop {
        fn windows(
            &self,
            _filter: WindowFilterOptions,
            _display: Option<&spool_domain::DisplayId>,
        ) -> Result<Vec<Window>, ReadError> {
            Ok(vec![self.live.window.clone()])
        }

        fn live_window(&self, _window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
            Ok(Some(self.live.clone()))
        }

        fn size_limits(
            &self,
            _window_id: WindowId,
        ) -> Result<spool_domain::WindowLimits, ReadError> {
            Ok(spool_domain::WindowLimits::unconstrained())
        }

        fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
            Ok(None)
        }

        fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
            Ok(Vec::new())
        }
    }

    struct Shot {
        outcome: Result<WindowScreenshot, CaptureFailure>,
        captures: RefCell<usize>,
    }

    impl Capture for Shot {
        fn capture(&self, _window_id: WindowId) -> Result<WindowScreenshot, CaptureFailure> {
            *self.captures.borrow_mut() += 1;
            self.outcome.clone()
        }
    }

    #[derive(Default)]
    struct Diagnostics {
        events: RefCell<Vec<DiagnosticEvent>>,
    }

    impl DiagnosticsReporting for Diagnostics {
        fn is_enabled(&self, level: DiagnosticLevel) -> bool {
            level != DiagnosticLevel::Debug
        }

        fn report(&self, event: DiagnosticEvent) {
            self.events.borrow_mut().push(event);
        }
    }

    fn live(frame: Rect) -> LiveWindow {
        LiveWindow {
            window: Window {
                id: WindowId(7),
                pid: ProcessId(99),
                app_name: Some("Synthetic".into()),
                layer: WindowLayer::Normal,
                is_on_screen: true,
                snapshot: None,
                cg_bounds: Some(frame),
            },
            frame: Some(frame),
            title: Some("Synthetic".into()),
            subrole: Some("StandardWindow".into()),
            identifier: None,
            has_titlebar: true,
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        }
    }

    fn screenshot() -> WindowScreenshot {
        WindowScreenshot {
            data: vec![1, 2, 3],
            pixel_width: 800,
            pixel_height: 400,
        }
    }

    #[test]
    fn a_ratio_change_requests_a_main_thread_resize_before_capture() {
        let desktop = Desktop {
            live: live(Rect::new(1919.0, 1079.0, 800.0, 400.0)),
        };
        let capture = Shot {
            outcome: Ok(screenshot()),
            captures: RefCell::new(0),
        };
        let diagnostics = Diagnostics::default();
        let mut target = RefreshTarget::new(
            WindowId(7),
            Rect::new(100.0, 100.0, 400.0, 200.0),
            1,
            Size::new(800.0, 400.0),
        );

        let event = refresh_target(&mut target, &desktop, &capture, &diagnostics);

        assert!(matches!(
            event,
            Some(super::SnapshotWorkerEvent::ResizeRequest {
                ref frame,
                generation: 1,
                ..
            }) if *frame == Rect::new(1919.0, 1079.0, 800.0, 400.0)
        ));
        assert_eq!(*capture.captures.borrow(), 0);
        assert_eq!(target.last_captured_ratio, None);

        let event = finish_resize(
            &mut target,
            ResizeCompletion::Completed,
            &capture,
            &diagnostics,
        );
        assert!(matches!(
            event,
            Some(super::SnapshotWorkerEvent::Ready { .. })
        ));
        assert_eq!(*capture.captures.borrow(), 1);
        assert_eq!(target.last_captured_ratio, Some(2.0));
    }

    #[test]
    fn permission_denial_is_distinguishable_and_does_not_update_the_captured_ratio() {
        let desktop = Desktop {
            live: live(Rect::new(1919.0, 1079.0, 800.0, 400.0)),
        };
        let capture = Shot {
            outcome: Err(CaptureFailure::PermissionDenied),
            captures: RefCell::new(0),
        };
        let diagnostics = Diagnostics::default();
        let mut target = RefreshTarget::new(
            WindowId(7),
            Rect::new(100.0, 100.0, 400.0, 200.0),
            1,
            Size::new(800.0, 400.0),
        );

        let event = refresh_target(&mut target, &desktop, &capture, &diagnostics);

        assert!(matches!(
            event,
            Some(super::SnapshotWorkerEvent::ResizeRequest { .. })
        ));
        let event = finish_resize(
            &mut target,
            ResizeCompletion::Completed,
            &capture,
            &diagnostics,
        );
        assert!(matches!(
            event,
            Some(super::SnapshotWorkerEvent::PermissionDenied { generation: 1, .. })
        ));
        assert_eq!(target.last_captured_ratio, None);
        let events = diagnostics.events.borrow();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].level, DiagnosticLevel::Error);
        assert!(events[0].message.contains("Screen Recording"));
    }
    #[test]
    fn an_unchanged_ratio_does_not_resize_the_parked_window_again() {
        let desktop = Desktop {
            live: live(Rect::new(1919.0, 1079.0, 800.0, 400.0)),
        };
        let capture = Shot {
            outcome: Ok(screenshot()),
            captures: RefCell::new(0),
        };
        let diagnostics = Diagnostics::default();
        let mut target = RefreshTarget::new(
            WindowId(7),
            Rect::new(100.0, 100.0, 400.0, 200.0),
            1,
            Size::new(800.0, 400.0),
        );
        let first = refresh_target(&mut target, &desktop, &capture, &diagnostics);
        assert!(matches!(
            first,
            Some(super::SnapshotWorkerEvent::ResizeRequest { .. })
        ));
        assert_eq!(*capture.captures.borrow(), 0);

        finish_resize(
            &mut target,
            ResizeCompletion::Completed,
            &capture,
            &diagnostics,
        );
        let second = refresh_target(&mut target, &desktop, &capture, &diagnostics);

        assert!(matches!(
            second,
            Some(super::SnapshotWorkerEvent::Ready { .. })
        ));
        assert_eq!(*capture.captures.borrow(), 2);
    }

    #[test]
    fn a_deferred_resize_keeps_the_old_ratio_and_asks_again_on_the_next_refresh() {
        let desktop = Desktop {
            live: live(Rect::new(1919.0, 1079.0, 800.0, 400.0)),
        };
        let capture = Shot {
            outcome: Ok(screenshot()),
            captures: RefCell::new(0),
        };
        let diagnostics = Diagnostics::default();
        let mut target = RefreshTarget::new(
            WindowId(7),
            Rect::new(100.0, 100.0, 400.0, 200.0),
            1,
            Size::new(800.0, 400.0),
        );

        let first = refresh_target(&mut target, &desktop, &capture, &diagnostics);
        assert!(matches!(
            first,
            Some(super::SnapshotWorkerEvent::ResizeRequest { .. })
        ));
        let inflight = refresh_target(&mut target, &desktop, &capture, &diagnostics);
        assert!(
            inflight.is_none(),
            "an in-flight resize gates capture until the loop answers it"
        );
        assert_eq!(
            *capture.captures.borrow(),
            0,
            "no capture while the resize request is still open"
        );

        // The animation suppresses the resize (ADR-0041), so the first
        // deferral of an uncaptured window captures the old-ratio frame — the
        // new stand-in shows a stretched screenshot instead of blank glass.
        let deferred = finish_resize(
            &mut target,
            ResizeCompletion::Deferred,
            &capture,
            &diagnostics,
        );

        assert!(
            matches!(
                deferred,
                Some(super::SnapshotWorkerEvent::Ready { generation: 1, .. })
            ),
            "the first deferral of a never-captured window yields the old-ratio frame"
        );
        assert_eq!(
            target.resized_ratio, None,
            "a skipped write is not a reached ratio"
        );
        assert!(
            !target.resize_requested,
            "clearing the flag leaves the next refresh free to ask again"
        );
        assert_eq!(
            *capture.captures.borrow(),
            1,
            "exactly one old-ratio capture follows the first deferral"
        );
        assert!(
            diagnostics.events.borrow().iter().any(|event| {
                event.level == DiagnosticLevel::Info
                    && event.message.contains("resize deferred")
                    && event.fields.get("window").map(String::as_str) == Some("7")
            }),
            "a deferred resize is recorded instead of being swallowed as success"
        );

        let retried = refresh_target(&mut target, &desktop, &capture, &diagnostics);
        assert!(
            matches!(
                retried,
                Some(super::SnapshotWorkerEvent::ResizeRequest { generation: 1, .. })
            ),
            "the next refresh re-requests the resize this generation skipped"
        );
        let deferred_again = finish_resize(
            &mut target,
            ResizeCompletion::Deferred,
            &capture,
            &diagnostics,
        );
        assert!(
            deferred_again.is_none(),
            "later deferrals do not keep recapturing; the next refresh retries the resize"
        );
        assert_eq!(
            *capture.captures.borrow(),
            1,
            "the deferral episode leaves one old-ratio frame, however many deferrals it spans"
        );
        assert_eq!(
            diagnostics
                .events
                .borrow()
                .iter()
                .filter(|event| event.message.contains("resize deferred"))
                .count(),
            1,
            "one deferral episode leaves one record, however many refreshes it spans"
        );

        let ready = finish_resize(
            &mut target,
            ResizeCompletion::Completed,
            &capture,
            &diagnostics,
        );
        assert!(matches!(
            ready,
            Some(super::SnapshotWorkerEvent::Ready { generation: 1, .. })
        ));
        assert_eq!(
            target.resized_ratio,
            Some(2.0),
            "the ratio is recorded only once the write was issued"
        );
        assert_eq!(*capture.captures.borrow(), 2);
    }

    /// A window whose resize is deferred before it was ever captured
    /// still gets one old-ratio frame through the real worker thread — the
    /// animating stand-in must receive a `Ready` event, not stay blank.
    #[test]
    fn a_deferred_resize_still_yields_a_ready_event_through_the_worker_thread() {
        #[derive(Clone)]
        struct CountingCapture(Arc<AtomicUsize>);

        impl Capture for CountingCapture {
            fn capture(&self, _window_id: WindowId) -> Result<WindowScreenshot, CaptureFailure> {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(screenshot())
            }
        }

        let captures = Arc::new(AtomicUsize::new(0));
        let mut worker = super::ThreadedSnapshotWorker::new(
            10_000,
            SendDesktop(Arc::new(Mutex::new(live(Rect::new(
                0.0, 0.0, 800.0, 400.0,
            ))))),
            CountingCapture(captures.clone()),
            SendDiagnostics,
        );
        worker.start();
        worker.register(
            WindowId(7),
            1,
            SnapshotTarget {
                target_aspect_ratio: 2.0,
                best_capture_size: Size::new(800.0, 400.0),
            },
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut resize_request = None;
        while Instant::now() < deadline && resize_request.is_none() {
            resize_request = worker
                .drain_events()
                .into_iter()
                .find_map(|event| match event {
                    super::SnapshotWorkerEvent::ResizeRequest {
                        window_id,
                        generation,
                        ..
                    } => Some((window_id, generation)),
                    _ => None,
                });
            if resize_request.is_none() {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let (window_id, generation) =
            resize_request.expect("the worker asks for the resize before capturing");
        worker.resize_completed(window_id, generation, ResizeCompletion::Deferred);

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut ready = None;
        while Instant::now() < deadline && ready.is_none() {
            ready = worker
                .drain_events()
                .into_iter()
                .find_map(|event| match event {
                    super::SnapshotWorkerEvent::Ready { generation, .. } => Some(generation),
                    _ => None,
                });
            if ready.is_none() {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        worker.stop();
        assert_eq!(
            ready,
            Some(generation),
            "a deferred resize must not starve the stand-in of its first frame"
        );
        assert_eq!(
            captures.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the deferral captured exactly one old-ratio frame"
        );
    }

    #[derive(Clone)]
    struct SendDesktop(Arc<Mutex<LiveWindow>>);

    impl WindowReading for SendDesktop {
        fn windows(
            &self,
            _filter: WindowFilterOptions,
            _display: Option<&spool_domain::DisplayId>,
        ) -> Result<Vec<Window>, ReadError> {
            Ok(vec![self.0.lock().unwrap().window.clone()])
        }
        fn live_window(&self, _window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
            Ok(Some(self.0.lock().unwrap().clone()))
        }
        fn size_limits(
            &self,
            _window_id: WindowId,
        ) -> Result<spool_domain::WindowLimits, ReadError> {
            Ok(spool_domain::WindowLimits::unconstrained())
        }
        fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
            Ok(None)
        }
        fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
            Ok(Vec::new())
        }
    }

    #[derive(Clone, Default)]
    struct SendDiagnostics;

    impl DiagnosticsReporting for SendDiagnostics {
        fn is_enabled(&self, _level: DiagnosticLevel) -> bool {
            true
        }
        fn report(&self, _event: DiagnosticEvent) {}
    }

    #[derive(Clone)]
    struct BlockingCapture {
        main_thread: std::thread::ThreadId,
        started: Arc<(Mutex<bool>, Condvar)>,
        release: Arc<(Mutex<bool>, Condvar)>,
        captured_on_main: Arc<std::sync::atomic::AtomicBool>,
    }

    impl Capture for BlockingCapture {
        fn capture(&self, _window_id: WindowId) -> Result<WindowScreenshot, CaptureFailure> {
            if std::thread::current().id() == self.main_thread {
                self.captured_on_main
                    .store(true, std::sync::atomic::Ordering::SeqCst);
            }
            let (lock, condvar) = &*self.started;
            *lock.lock().unwrap() = true;
            condvar.notify_all();
            let (lock, condvar) = &*self.release;
            let mut released = lock.lock().unwrap();
            while !*released {
                released = condvar.wait(released).unwrap();
            }
            Ok(screenshot())
        }
    }

    #[test]
    fn capture_runs_off_the_calling_thread_and_returns_only_value_events() {
        let started = Arc::new((Mutex::new(false), Condvar::new()));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let captured_on_main = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let capture = BlockingCapture {
            main_thread: std::thread::current().id(),
            started: started.clone(),
            release: release.clone(),
            captured_on_main: captured_on_main.clone(),
        };
        let mut worker = super::ThreadedSnapshotWorker::new(
            10_000,
            SendDesktop(Arc::new(Mutex::new(live(Rect::new(
                0.0, 0.0, 800.0, 400.0,
            ))))),
            capture,
            SendDiagnostics,
        );
        worker.start();
        let register_started = Instant::now();
        worker.register(
            WindowId(7),
            1,
            SnapshotTarget {
                target_aspect_ratio: 2.0,
                best_capture_size: Size::new(800.0, 400.0),
            },
        );
        assert!(register_started.elapsed() < Duration::from_millis(100));
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut resize_request = None;
        while Instant::now() < deadline && resize_request.is_none() {
            resize_request = worker
                .drain_events()
                .into_iter()
                .find_map(|event| match event {
                    super::SnapshotWorkerEvent::ResizeRequest {
                        window_id,
                        generation,
                        frame,
                    } => Some((window_id, generation, frame)),
                    _ => None,
                });
            if resize_request.is_none() {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let (window_id, generation, frame) =
            resize_request.expect("resize request before background capture");
        worker.resize_completed(window_id, generation, ResizeCompletion::Completed);
        let (lock, condvar) = &*started;
        let mut began = lock.lock().unwrap();
        while !*began {
            began = condvar.wait(began).unwrap();
        }
        drop(began);
        assert!(
            worker.drain_events().is_empty(),
            "no callback may run on the main thread"
        );

        let (lock, condvar) = &*release;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut ready = false;
        while Instant::now() < deadline && !ready {
            ready = worker
                .drain_events()
                .into_iter()
                .any(|event| matches!(event, super::SnapshotWorkerEvent::Ready { .. }));
            if !ready {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        worker.stop();
        assert!(ready);
        assert!(!captured_on_main.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(frame, Rect::new(0.0, 0.0, 800.0, 400.0));
    }

    #[test]
    fn finish_resize_captures_immediately_without_post_write_readback() {
        let capture = Shot {
            outcome: Ok(screenshot()),
            captures: RefCell::new(0),
        };
        let diagnostics = Diagnostics::default();
        let mut target = RefreshTarget::new(
            WindowId(7),
            Rect::new(100.0, 100.0, 400.0, 200.0),
            1,
            Size::new(800.0, 400.0),
        );
        let started = Instant::now();
        let event = finish_resize(
            &mut target,
            ResizeCompletion::Completed,
            &capture,
            &diagnostics,
        );
        assert!(
            started.elapsed() < Duration::from_millis(50),
            "finish_resize must not sleep/poll for AX readback"
        );
        assert!(matches!(
            event,
            Some(super::SnapshotWorkerEvent::Ready { .. })
        ));
        assert_eq!(*capture.captures.borrow(), 1);
    }
}
