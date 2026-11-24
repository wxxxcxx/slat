//! AX implementation of the task-oriented WindowWriting port.

use spool_domain::{Rect, WindowId, WindowLimits, WindowReading, WindowWriteError, WindowWriting};

use super::SystemDesktop;

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemWindowWriter;

impl SystemWindowWriter {
    pub const fn new() -> Self {
        Self
    }

    fn window_pid(window_id: WindowId) -> Result<spool_domain::ProcessId, WindowWriteError> {
        super::cg::window_by_id(window_id)
            .map_err(|error| WindowWriteError::Platform(error.to_string()))?
            .map(|window| window.pid)
            .ok_or(WindowWriteError::WindowNotFound(window_id))
    }

    fn element_for_pid(
        pid: spool_domain::ProcessId,
        window_id: WindowId,
    ) -> Result<
        objc2_core_foundation::CFRetained<objc2_application_services::AXUIElement>,
        WindowWriteError,
    > {
        super::accessibility::locate_window(pid, window_id)
            .map_err(map_read_error)?
            .ok_or(WindowWriteError::WindowNotFound(window_id))
    }

    fn element(
        &self,
        window_id: WindowId,
    ) -> Result<
        objc2_core_foundation::CFRetained<objc2_application_services::AXUIElement>,
        WindowWriteError,
    > {
        let pid = Self::window_pid(window_id)?;
        Self::element_for_pid(pid, window_id)
    }

    fn run_protocol(
        element: &objc2_application_services::AXUIElement,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        super::accessibility::set_position(element, "AXPosition", frame.origin)?;
        super::accessibility::set_size(element, "AXSize", frame.size)?;
        super::accessibility::set_position(element, "AXPosition", frame.origin)
    }

    fn invalidate_snapshot() {
        super::window_snapshot::WindowSnapshotCache::shared().invalidate();
    }
}

impl WindowWriting for SystemWindowWriter {
    /// Issue the write request and return. The application decides when (and
    /// whether) the frame lands, so this reports only that the request was made.
    /// A frame the application ignores is found by the next layout pass, which
    /// compares the live frame against the recorded effect (ADR-0014 §4).
    fn place(
        &self,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        let pid = Self::window_pid(window_id)?;
        let element = Self::element_for_pid(pid, window_id)?;
        let target = if clamping {
            let limits = SystemDesktop::new()
                .size_limits(window_id)
                .unwrap_or(WindowLimits::unconstrained());
            Rect::new(
                frame.origin.x,
                frame.origin.y,
                clamp_axis(frame.size.width, limits.min_width, limits.max_width),
                clamp_axis(frame.size.height, limits.min_height, limits.max_height),
            )
        } else {
            frame
        };

        let result = super::accessibility::with_enhanced_ui_disabled(pid, || {
            Self::run_protocol(&element, target)
        });
        Self::invalidate_snapshot();
        result
    }

    fn place_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        let pid = Self::window_pid(window_id)?;
        let element = Self::element_for_pid(pid, window_id)?;
        // The interactive path skips readback for latency, but a proxy reveal
        // still moves a real window across the display. Keep the same
        // enhanced-UI no-animation scope as the settled path so AppKit's
        // automatic animation cannot reintroduce the flicker ADR-0021 forbids.
        let result = super::accessibility::with_enhanced_ui_disabled(pid, || {
            Self::run_protocol(&element, frame)
        });
        Self::invalidate_snapshot();
        result
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = self.element(window_id)?;
        let result = super::accessibility::perform_action(&element, "AXRaise");
        Self::invalidate_snapshot();
        result
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let pid = Self::window_pid(window_id)?;
        if !super::appkit::activate_application(pid.0) {
            return Err(WindowWriteError::Platform(format!(
                "application for window #{} refused activation",
                window_id.0
            )));
        }
        let element = match Self::element_for_pid(pid, window_id) {
            Ok(element) => element,
            Err(error) => {
                Self::invalidate_snapshot();
                return Err(error);
            }
        };
        let result = (|| {
            super::accessibility::perform_action(&element, "AXRaise")?;
            super::accessibility::set_boolean(&element, "AXMain", true)?;
            super::accessibility::set_boolean(&element, "AXFocused", true)
        })();
        Self::invalidate_snapshot();
        result
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = self.element(window_id)?;
        let result = match super::accessibility::set_boolean(&element, "AXMinimized", true) {
            Ok(()) => Ok(()),
            // Some applications expose a settable `AXMinimized` but refuse the
            // write until the window is frontmost; the title-bar button is the
            // native path those apps do honour. When both fail the diagnostic
            // keeps the attribute reason and the button's AX error.
            Err(primary) => super::accessibility::press_window_button(&element, "AXMinimizeButton")
                .map_err(|fallback| match primary {
                    WindowWriteError::Platform(reason) => {
                        WindowWriteError::Platform(format!("{reason}; {fallback}"))
                    }
                    other => other,
                }),
        };
        Self::invalidate_snapshot();
        result
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = self.element(window_id)?;
        let result = super::accessibility::press_window_button(&element, "AXCloseButton");
        Self::invalidate_snapshot();
        result
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = self.element(window_id)?;
        let result = super::accessibility::enter_fullscreen(&element);
        Self::invalidate_snapshot();
        result
    }
}

fn clamp_axis(value: f64, minimum: Option<f64>, maximum: Option<f64>) -> f64 {
    let mut value = value;
    if let Some(minimum) = minimum.filter(|minimum| *minimum > 0.0) {
        value = value.max(minimum);
    }
    if let Some(maximum) = maximum.filter(|maximum| *maximum > 0.0 && *maximum < 50_000.0) {
        value = value.min(maximum);
    }
    value
}

fn map_read_error(error: spool_domain::ReadError) -> WindowWriteError {
    match error {
        spool_domain::ReadError::AccessibilityDenied => WindowWriteError::AccessibilityDenied,
        other => WindowWriteError::Platform(other.to_string()),
    }
}
