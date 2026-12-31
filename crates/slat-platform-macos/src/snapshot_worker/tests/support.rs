use slat_platform_api::legacy::{
    Capture, CaptureFailure, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting, LiveWindow,
    Point, ProcessId, ReadError, Rect, Window, WindowFilterOptions, WindowId, WindowLayer,
    WindowReading, WindowScreenshot,
};
use std::cell::RefCell;
use std::sync::{Arc, Condvar, Mutex};

pub(super) struct Desktop {
    pub(super) live: LiveWindow,
}

impl WindowReading for Desktop {
    fn windows(
        &self,
        _filter: WindowFilterOptions,
        _display: Option<&slat_platform_api::legacy::DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        Ok(vec![self.live.window.clone()])
    }

    fn live_window(&self, _window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        Ok(Some(self.live.clone()))
    }

    fn size_limits(
        &self,
        _window_id: WindowId,
    ) -> Result<slat_platform_api::legacy::WindowLimits, ReadError> {
        Ok(slat_platform_api::legacy::WindowLimits::unconstrained())
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        Ok(None)
    }

    fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
        Ok(Vec::new())
    }
}

pub(super) struct AbsentDesktop;

impl WindowReading for AbsentDesktop {
    fn windows(
        &self,
        _filter: WindowFilterOptions,
        _display: Option<&slat_platform_api::legacy::DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        Ok(Vec::new())
    }

    fn live_window(&self, _window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        Ok(None)
    }

    fn size_limits(
        &self,
        _window_id: WindowId,
    ) -> Result<slat_platform_api::legacy::WindowLimits, ReadError> {
        Ok(slat_platform_api::legacy::WindowLimits::unconstrained())
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        Ok(None)
    }

    fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
        Ok(Vec::new())
    }
}

pub(super) struct Shot {
    pub(super) outcome: Result<WindowScreenshot, CaptureFailure>,
    pub(super) captures: RefCell<usize>,
}

impl Capture for Shot {
    fn capture(&self, _window_id: WindowId) -> Result<WindowScreenshot, CaptureFailure> {
        *self.captures.borrow_mut() += 1;
        self.outcome.clone()
    }
}

#[derive(Default)]
pub(super) struct Diagnostics {
    pub(super) events: RefCell<Vec<DiagnosticEvent>>,
}

impl DiagnosticsReporting for Diagnostics {
    fn is_enabled(&self, level: DiagnosticLevel) -> bool {
        level != DiagnosticLevel::Debug
    }

    fn report(&self, event: DiagnosticEvent) {
        self.events.borrow_mut().push(event);
    }
}

pub(super) fn live(frame: Rect) -> LiveWindow {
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
        tab_group_hash: None,
    }
}

pub(super) fn screenshot() -> WindowScreenshot {
    WindowScreenshot {
        data: vec![1, 2, 3],
        pixel_width: 800,
        pixel_height: 400,
        decoded_rgba: None,
    }
}

/// A window whose Accessibility facts are readable but whose `AXFrame` is
/// not; WindowServer bounds still describe it (the live daemon observed this
/// shape for a parked window, `slat status` reported `Frame: unknown`).
pub(super) fn live_without_ax_frame(bounds: Rect) -> LiveWindow {
    let mut window = live(bounds);
    window.frame = None;
    window
}

/// A window with no geometry fact at all: neither `AXFrame` nor
/// CoreGraphics bounds.
pub(super) fn live_without_any_frame() -> LiveWindow {
    let mut window = live(Rect::new(0.0, 0.0, 0.0, 0.0));
    window.frame = None;
    window.window.cg_bounds = None;
    window
}

#[derive(Clone)]
pub(super) struct SendDesktop(pub(super) Arc<Mutex<LiveWindow>>);

impl WindowReading for SendDesktop {
    fn windows(
        &self,
        _filter: WindowFilterOptions,
        _display: Option<&slat_platform_api::legacy::DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        Ok(vec![self.0.lock().unwrap().window.clone()])
    }
    fn live_window(&self, _window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        Ok(Some(self.0.lock().unwrap().clone()))
    }
    fn size_limits(
        &self,
        _window_id: WindowId,
    ) -> Result<slat_platform_api::legacy::WindowLimits, ReadError> {
        Ok(slat_platform_api::legacy::WindowLimits::unconstrained())
    }
    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        Ok(None)
    }
    fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
        Ok(Vec::new())
    }
}

#[derive(Clone, Default)]
pub(super) struct SendDiagnostics;

impl DiagnosticsReporting for SendDiagnostics {
    fn is_enabled(&self, _level: DiagnosticLevel) -> bool {
        true
    }
    fn report(&self, _event: DiagnosticEvent) {}
}

#[derive(Clone)]
pub(super) struct BlockingCapture {
    pub(super) main_thread: std::thread::ThreadId,
    pub(super) started: Arc<(Mutex<bool>, Condvar)>,
    pub(super) release: Arc<(Mutex<bool>, Condvar)>,
    pub(super) captured_on_main: Arc<std::sync::atomic::AtomicBool>,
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
