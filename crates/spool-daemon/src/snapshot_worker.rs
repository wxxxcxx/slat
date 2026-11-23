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
            title: None,
        }
    }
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
        reason: String,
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
    result: Result<(), String>,
    capture: &C,
    diagnostics: &G,
) -> Option<SnapshotWorkerEvent>
where
    C: Capture,
    G: DiagnosticsReporting,
{
    target.resize_requested = false;
    target.resized_ratio = Some(target.target.target_aspect_ratio);
    if let Err(reason) = result {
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
                "Screen Recording permission denied; stand-in degraded to icon-only",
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
                reason,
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
        result: Result<(), String>,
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
        result: Result<(), String>,
    ) {
        if let Some(sender) = &self.command_tx {
            let _ = sender.send(SnapshotCommand::ResizeResult {
                window_id,
                generation,
                result,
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
                result,
            }) => {
                let Some(target) = targets.get_mut(&window_id) else {
                    continue;
                };
                if target.generation != generation {
                    continue;
                }
                if let Some(event) = finish_resize(target, result, &capture, &diagnostics) {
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
    use super::{RefreshTarget, finish_resize, refresh_target};
    use spool_domain::{
        Capture, CaptureFailure, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting,
        LiveWindow, Point, ProcessId, ReadError, Rect, Size, SnapshotTarget, Window,
        WindowFilterOptions, WindowId, WindowLayer, WindowReading, WindowScreenshot,
    };
    use std::cell::RefCell;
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

        let event = finish_resize(&mut target, Ok(()), &capture, &diagnostics);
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
        let event = finish_resize(&mut target, Ok(()), &capture, &diagnostics);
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

        finish_resize(&mut target, Ok(()), &capture, &diagnostics);
        let second = refresh_target(&mut target, &desktop, &capture, &diagnostics);

        assert!(matches!(
            second,
            Some(super::SnapshotWorkerEvent::Ready { .. })
        ));
        assert_eq!(*capture.captures.borrow(), 2);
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
        worker.resize_completed(window_id, generation, Ok(()));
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
        let event = finish_resize(&mut target, Ok(()), &capture, &diagnostics);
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
