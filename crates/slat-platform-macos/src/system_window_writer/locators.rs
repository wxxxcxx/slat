//! Locating a window's AX element, split from the writer so the write paths
//! stay readable.

use slat_platform_api::legacy::{ProcessId, WindowId, WindowWriteError};

pub(super) type AXElement =
    objc2_core_foundation::CFRetained<objc2_application_services::AXUIElement>;

pub(super) fn window_pid(window_id: WindowId) -> Result<ProcessId, WindowWriteError> {
    super::super::cg::window_by_id(window_id)
        .map_err(|error| WindowWriteError::Platform(error.to_string()))?
        .map(|window| window.pid)
        .ok_or(WindowWriteError::WindowNotFound(window_id))
}

pub(super) fn element_for_pid(
    pid: ProcessId,
    window_id: WindowId,
) -> Result<AXElement, WindowWriteError> {
    element_for_pid_anywhere(pid, window_id, false)
}

/// `AXWindows` is the current Space's on-screen subset, so a window on a
/// background Space answers `WindowNotFound` there even though it exists.
/// This can instead fall through to the bounded remote-token scan, which finds
/// an off-Space element without switching Spaces.
pub(super) fn element_for_pid_anywhere(
    pid: ProcessId,
    window_id: WindowId,
    allow_off_space: bool,
) -> Result<AXElement, WindowWriteError> {
    match super::super::accessibility::locate_window(pid, window_id) {
        Ok(Some(element)) => Ok(element),
        Ok(None) if allow_off_space => {
            super::super::accessibility::locate_window_remotely(pid, window_id)
                .map_err(map_read_error)?
                .ok_or_else(|| {
                    // Not `WindowNotFound`: the window may still exist, we just
                    // could not reach it through either locator. Reporting
                    // "gone" here would hide a failed restore behind a false
                    // fact.
                    WindowWriteError::Platform(format!(
                        "window #{} could not be located through AXWindows \
                         or the off-Space AX token",
                        window_id.0
                    ))
                })
        }
        Ok(None) => Err(WindowWriteError::WindowNotFound(window_id)),
        Err(error) => Err(map_read_error(error)),
    }
}

pub(super) fn element(window_id: WindowId) -> Result<AXElement, WindowWriteError> {
    let pid = window_pid(window_id)?;
    element_for_pid(pid, window_id)
}

pub(super) fn map_read_error(error: slat_platform_api::legacy::ReadError) -> WindowWriteError {
    match error {
        slat_platform_api::legacy::ReadError::AccessibilityDenied => {
            WindowWriteError::AccessibilityDenied
        }
        other => WindowWriteError::Platform(other.to_string()),
    }
}
