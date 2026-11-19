//! AX implementation of the task-oriented WindowWriting port.

use spool_domain::{Rect, WindowId, WindowLimits, WindowReading, WindowWriteError, WindowWriting};
use std::thread;
use std::time::{Duration, Instant};

use super::SystemDesktop;

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemWindowWriter;

impl SystemWindowWriter {
    pub const fn new() -> Self {
        Self
    }

    fn element(
        &self,
        window_id: WindowId,
    ) -> Result<
        objc2_core_foundation::CFRetained<objc2_application_services::AXUIElement>,
        WindowWriteError,
    > {
        let window = super::cg::window_by_id(window_id)
            .map_err(|error| WindowWriteError::Platform(error.to_string()))?
            .ok_or(WindowWriteError::WindowNotFound(window_id))?;
        super::accessibility::locate_window(window.pid, window_id)
            .map_err(map_read_error)?
            .ok_or(WindowWriteError::WindowNotFound(window_id))
    }

    fn run_protocol(
        element: &objc2_application_services::AXUIElement,
        frame: Rect,
    ) -> Result<(), WindowWriteError> {
        super::accessibility::set_position(element, "AXPosition", frame.origin)?;
        super::accessibility::set_size(element, "AXSize", frame.size)?;
        super::accessibility::set_position(element, "AXPosition", frame.origin)
    }

    fn run_settled_protocol(
        element: &objc2_application_services::AXUIElement,
        frame: Rect,
        phase_delay: Duration,
    ) -> Result<(), WindowWriteError> {
        super::accessibility::set_position(element, "AXPosition", frame.origin)?;
        thread::sleep(phase_delay);
        super::accessibility::set_size(element, "AXSize", frame.size)?;
        thread::sleep(phase_delay);
        super::accessibility::set_position(element, "AXPosition", frame.origin)
    }

    fn wait_for_readback(
        window_id: WindowId,
        element: &objc2_application_services::AXUIElement,
        frame: Rect,
        timeout: Duration,
    ) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if readback_agrees(window_id, element, frame) {
                return true;
            }
            if Instant::now() >= deadline {
                return readback_agrees(window_id, element, frame);
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl WindowWriting for SystemWindowWriter {
    fn place(
        &self,
        window_id: WindowId,
        frame: Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        let window = super::cg::window_by_id(window_id)
            .map_err(|error| WindowWriteError::Platform(error.to_string()))?
            .ok_or(WindowWriteError::WindowNotFound(window_id))?;
        let element = self.element(window_id)?;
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

        super::accessibility::with_enhanced_ui_disabled(window.pid, || {
            Self::run_protocol(&element, target)?;
            if Self::wait_for_readback(window_id, &element, target, Duration::from_millis(50)) {
                return Ok(());
            }
            for _ in 0..2 {
                Self::run_settled_protocol(&element, target, Duration::from_millis(200))?;
                if Self::wait_for_readback(window_id, &element, target, Duration::from_millis(200))
                {
                    return Ok(());
                }
            }
            Err(WindowWriteError::NotApplied(target))
        })
    }

    fn place_interactive(&self, window_id: WindowId, frame: Rect) -> Result<(), WindowWriteError> {
        let element = self.element(window_id)?;
        Self::run_protocol(&element, frame)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = self.element(window_id)?;
        super::accessibility::perform_action(&element, "AXRaise")
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let window = super::cg::window_by_id(window_id)
            .map_err(|error| WindowWriteError::Platform(error.to_string()))?
            .ok_or(WindowWriteError::WindowNotFound(window_id))?;
        if !super::appkit::activate_application(window.pid.0) {
            return Err(WindowWriteError::Platform(format!(
                "application for window #{} refused activation",
                window_id.0
            )));
        }
        let element = self.element(window_id)?;
        super::accessibility::perform_action(&element, "AXRaise")?;
        super::accessibility::set_boolean(&element, "AXMain", true)?;
        super::accessibility::set_boolean(&element, "AXFocused", true)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        let element = self.element(window_id)?;
        super::accessibility::set_boolean(&element, "AXMinimized", true)
    }
}

fn readback_agrees(
    window_id: WindowId,
    element: &objc2_application_services::AXUIElement,
    frame: Rect,
) -> bool {
    let frame_agrees = |actual: Rect| {
        (actual.origin.x - frame.origin.x).abs() <= spool_domain::ORIGIN_TOLERANCE
            && (actual.origin.y - frame.origin.y).abs() <= spool_domain::ORIGIN_TOLERANCE
            && (actual.size.width - frame.size.width).abs() <= spool_domain::SIZE_TOLERANCE
            && (actual.size.height - frame.size.height).abs() <= spool_domain::SIZE_TOLERANCE
    };
    // WindowServer geometry avoids waiting for a slow application AX queue. AX
    // remains the fallback when the private/public window snapshot is absent.
    if let Ok(Some(window)) = super::cg::window_by_id(window_id)
        && window.cg_bounds.is_some_and(frame_agrees)
    {
        return true;
    }
    super::accessibility::read_facts(element)
        .ok()
        .and_then(|facts| facts.frame)
        .is_some_and(frame_agrees)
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
