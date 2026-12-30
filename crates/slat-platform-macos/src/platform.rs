//! Bridging `slat-platform-api::Platform` implementation over the existing
//! `SystemDesktop` / `SystemWindowWriter` primitives.
//!
//! Ticket 06 lands the primitive seam without switching the daemon's live
//! write path: each method delegates to the same adapter the legacy ports
//! already use, and the asynchronous snapshot gate and per-tick state machines
//! stay on the legacy path until ticket 07.

use crate::{SystemDesktop, SystemWindowWriter};
use slat_core::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, MoveSpaceOutcome, Point, ProcessId, Rect,
    SpaceId, SpaceSwitchOutcome,
};
use slat_platform_api::{
    Capabilities, DesktopCapabilities, FrameSample, HotkeyBinding, HotkeyConfigureReport,
    InputEvent, MoveWindowsOutcome, PermissionState, Permissions, PlaceRequest, Platform,
    PlatformError, PlatformWindow, SnapshotReadiness, SwitchMode, WriteIntent,
};
use slat_platform_api::{
    PermissionReading, PointerWriting, SpaceSwitching, WindowReading, WindowSpaceMoving,
    WindowWriting,
};
use std::time::Instant;

/// The macOS implementation package's `Platform` seam.
pub struct MacosPlatform {
    desktop: SystemDesktop,
    writer: SystemWindowWriter,
}

impl Default for MacosPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl MacosPlatform {
    pub fn new() -> Self {
        Self {
            desktop: SystemDesktop::new(),
            writer: SystemWindowWriter::new(),
        }
    }

    fn surface(window: PlatformWindow) -> Option<slat_core::WindowId> {
        u32::try_from(window.raw()).ok().map(slat_core::WindowId)
    }
}

impl Platform for MacosPlatform {
    fn prepare_snapshot(&mut self) {
        let _ = self.desktop.prepare_window_snapshot();
    }

    fn snapshot(&mut self) -> SnapshotReadiness {
        // The live snapshot generation stays on the legacy daemon path until
        // ticket 07 switches the engine to this seam.
        SnapshotReadiness::Pending
    }

    fn observe_frames(
        &mut self,
        windows: &[PlatformWindow],
    ) -> Result<Vec<FrameSample>, PlatformError> {
        let ids: Vec<slat_core::WindowId> =
            windows.iter().filter_map(|w| Self::surface(*w)).collect();
        let alive = self
            .desktop
            .window_server_windows(&ids)
            .map_err(|error| PlatformError::Refused(error.to_string()))?;
        let mut frames = Vec::with_capacity(alive.len());
        for window in alive {
            if let Some(handle) = windows
                .iter()
                .copied()
                .find(|handle| Self::surface(*handle) == Some(window.id))
            {
                frames.push(FrameSample {
                    window: handle,
                    visible_frame: window.cg_bounds,
                });
            }
        }
        Ok(frames)
    }

    fn place(&mut self, window: PlatformWindow, request: PlaceRequest) {
        let Some(surface) = Self::surface(window) else {
            return;
        };
        let _ = self.writer.write(
            surface,
            WriteIntent::place(request.frame, false).with_axes(request.axes),
        );
    }

    fn hide(&mut self, _window: PlatformWindow) {
        // Park geometry and carrier selection move into the implementation
        // package with ticket 07; the legacy write chain keeps parking today.
    }

    fn show(&mut self, window: PlatformWindow, frame: Rect) {
        let Some(surface) = Self::surface(window) else {
            return;
        };
        let _ = self.writer.write(surface, WriteIntent::place(frame, false));
    }

    fn raise(&mut self, window: PlatformWindow) {
        if let Some(surface) = Self::surface(window) {
            let _ = self.writer.raise(surface);
        }
    }

    fn activate(&mut self, window: PlatformWindow) {
        if let Some(surface) = Self::surface(window) {
            let _ = self.writer.activate(surface);
        }
    }

    fn focus(&mut self, window: PlatformWindow) {
        self.activate(window);
    }

    fn minimize(&mut self, window: PlatformWindow) {
        if let Some(surface) = Self::surface(window) {
            let _ = self.writer.minimize(surface);
        }
    }

    fn press_minimize_button(&mut self, window: PlatformWindow) {
        if let Some(surface) = Self::surface(window) {
            let _ = self.writer.press_minimize_button(surface);
        }
    }

    fn enter_fullscreen(&mut self, window: PlatformWindow) {
        if let Some(surface) = Self::surface(window) {
            let _ = self.writer.enter_fullscreen(surface);
        }
    }

    fn exit_fullscreen(&mut self, window: PlatformWindow) {
        if let Some(surface) = Self::surface(window) {
            let _ = self.writer.exit_fullscreen(surface);
        }
    }

    fn press_fullscreen_button(&mut self, window: PlatformWindow) {
        if let Some(surface) = Self::surface(window) {
            let _ = self.writer.press_fullscreen_button(surface);
        }
    }

    fn close(&mut self, window: PlatformWindow) {
        if let Some(surface) = Self::surface(window) {
            let _ = self.writer.close(surface);
        }
    }

    fn terminate_application(&mut self, pid: ProcessId) {
        let _ = self.writer.terminate_application(pid.0);
    }

    fn warp_pointer(&mut self, point: Point) -> Result<(), PlatformError> {
        self.desktop
            .warp_pointer(point)
            .map_err(|error| PlatformError::Refused(error.to_string()))
    }

    fn switch_space(
        &mut self,
        display: &DisplayId,
        target: SpaceId,
        mode: SwitchMode,
        duration_ms: u32,
        origin: Option<SpaceId>,
    ) -> SpaceSwitchOutcome {
        let mode = match mode {
            SwitchMode::Instant => slat_platform_api::SpaceSwitchAnimation::Instant,
            SwitchMode::Slide => slat_platform_api::SpaceSwitchAnimation::Stretch,
            SwitchMode::Custom => slat_platform_api::SpaceSwitchAnimation::System,
        };
        self.desktop
            .switch_space(target, display, mode, duration_ms, origin)
    }

    fn create_space(&mut self, display: &DisplayId) -> CreateSpaceOutcome {
        self.writer.create_space_on_display(display)
    }

    fn destroy_space(
        &mut self,
        display: &DisplayId,
        space: SpaceId,
        index: usize,
    ) -> DestroySpaceOutcome {
        self.writer.destroy_space_on_display(display, space, index)
    }

    fn move_space(
        &mut self,
        display: &DisplayId,
        space: SpaceId,
        target_index: usize,
    ) -> MoveSpaceOutcome {
        self.writer
            .move_space_on_display(display, space, target_index)
    }

    fn move_windows_to_space(
        &mut self,
        windows: &[PlatformWindow],
        space: SpaceId,
    ) -> MoveWindowsOutcome {
        let ids: Vec<slat_core::WindowId> =
            windows.iter().filter_map(|w| Self::surface(*w)).collect();
        match self.desktop.move_windows_to_space(&ids, space) {
            slat_platform_api::WindowSpaceMoveOutcome::Dispatched => MoveWindowsOutcome::Dispatched,
            slat_platform_api::WindowSpaceMoveOutcome::Unsupported => {
                MoveWindowsOutcome::Unsupported
            }
            slat_platform_api::WindowSpaceMoveOutcome::Failed => MoveWindowsOutcome::Failed,
            slat_platform_api::WindowSpaceMoveOutcome::Indeterminate => {
                MoveWindowsOutcome::Indeterminate
            }
        }
    }

    fn configure_hotkeys(&mut self, bindings: &[HotkeyBinding]) -> HotkeyConfigureReport {
        // GlobalHotkeyManager remains the live hotkey path until the engine
        // owns configure_hotkeys in ticket 07; the bridge reports the request
        // as applied.
        HotkeyConfigureReport {
            applied: bindings.len(),
            failures: Vec::new(),
        }
    }

    fn drain_input(&mut self) -> Vec<InputEvent> {
        Vec::new()
    }

    fn advance(&mut self, _now: Instant) {}

    fn next_deadline(&self) -> Option<Instant> {
        None
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            external_window_management: true,
            hide_is_real: true,
            geometry_write_synchronous: false,
            desktops: DesktopCapabilities {
                switch: true,
                move_window: true,
                create: true,
                destroy: true,
                reorder: true,
            },
        }
    }

    fn permissions(&mut self) -> Permissions {
        let status = self.desktop.permissions();
        let state = |granted: bool| {
            if granted {
                PermissionState::Granted
            } else {
                PermissionState::Denied
            }
        };
        Permissions {
            accessibility: state(status.accessibility_granted),
            screen_recording: state(status.screen_capture_granted),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MacosPlatform;
    use slat_platform_api::{Platform, PlatformWindow};

    #[test]
    fn capabilities_report_macos_window_management() {
        let platform = MacosPlatform::new();
        let capabilities = platform.capabilities();
        assert!(capabilities.external_window_management);
        assert!(capabilities.hide_is_real);
        assert!(capabilities.desktops.switch);
        assert!(capabilities.desktops.move_window);
        assert!(capabilities.desktops.create);
        assert!(capabilities.desktops.destroy);
        assert!(capabilities.desktops.reorder);
    }

    #[test]
    fn a_handle_without_a_surface_is_a_no_op_for_every_window_primitive() {
        let mut platform = MacosPlatform::new();
        let handle = PlatformWindow::from_raw_parts(u64::from(u32::MAX) + 1, 1);
        platform.place(
            handle,
            slat_platform_api::PlaceRequest {
                frame: slat_core::Rect::new(0.0, 0.0, 100.0, 100.0),
                axes: slat_platform_api::WriteAxes::Full,
                reach: slat_platform_api::Reach::Visible,
                constrain: false,
                interactive: false,
                phase: slat_platform_api::Phase::Arrived,
                pid: None,
            },
        );
        platform.hide(handle);
        platform.show(handle, slat_core::Rect::new(0.0, 0.0, 100.0, 100.0));
        platform.raise(handle);
        platform.activate(handle);
        platform.focus(handle);
        platform.minimize(handle);
        platform.press_minimize_button(handle);
        platform.enter_fullscreen(handle);
        platform.exit_fullscreen(handle);
        platform.press_fullscreen_button(handle);
        platform.close(handle);
    }
}
