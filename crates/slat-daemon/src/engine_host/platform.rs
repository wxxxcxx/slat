//! Temporary `slat-platform-api::Platform` adapter over the legacy desktop
//! and writer ports.
//!
//! Ticket 03 keeps the existing `WindowWriting` chain live while the engine
//! crate takes ownership of the ledger, settlement confirmer, timeline and
//! reconcile values. The real primitive seam arrives in tickets 06/07; this
//! adapter maps engine handles back to surfaces through the daemon's identity
//! registry and delegates raw window operations to the old ports.

use super::{EngineDesktop, WindowWriting};
use slat_core::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, MoveSpaceOutcome, Point, ProcessId, Rect,
    SpaceId, SpaceSwitchOutcome,
};
use slat_domain::{
    LiveWindow, SpaceSwitchAnimation, WindowId, WindowLimits, WriteAxes as DomainWriteAxes,
    WriteIntent,
};
use slat_platform_api::{
    Capabilities, DesktopCapabilities, FrameSample, HotkeyBinding, HotkeyConfigureReport,
    InputEvent, MoveWindowsOutcome, PermissionState, Permissions, PlaceRequest, Platform,
    PlatformError, PlatformWindow, SnapshotReadiness, SwitchMode,
};
use std::collections::BTreeMap;
use std::time::Instant;

/// Live facts and limits recorded during one layout pass, used to build the
/// self-consistent `WorldFacts` snapshot after the pass.
#[derive(Debug, Default)]
pub(super) struct WorldReadAccumulator {
    pub(super) live: BTreeMap<WindowId, LiveWindow>,
    pub(super) limits: BTreeMap<WindowId, WindowLimits>,
}

pub(super) struct HostPlatform<D, W> {
    pub(super) desktop: D,
    pub(super) writer: W,
    /// Injected `now` values delivered to `Platform::advance`, in order.
    pub(super) advanced: Vec<Instant>,
}

impl<D, W> HostPlatform<D, W>
where
    D: EngineDesktop,
    W: WindowWriting,
{
    fn surface(window: PlatformWindow) -> Option<WindowId> {
        u32::try_from(window.raw()).ok().map(WindowId)
    }
}

impl<D, W> Platform for HostPlatform<D, W>
where
    D: EngineDesktop,
    W: WindowWriting,
{
    fn prepare_snapshot(&mut self) {
        let _ = self.desktop.prepare_window_snapshot();
    }

    fn snapshot(&mut self) -> SnapshotReadiness {
        // Ticket 03 keeps the daemon's legacy snapshot gate; the async
        // `Snapshot` bridge arrives with the real implementation package.
        SnapshotReadiness::Pending
    }

    fn observe_frames(
        &mut self,
        windows: &[PlatformWindow],
    ) -> Result<Vec<FrameSample>, PlatformError> {
        let ids: Vec<WindowId> = windows.iter().filter_map(|w| Self::surface(*w)).collect();
        let alive = self
            .desktop
            .window_server_windows(&ids)
            .map_err(|error| PlatformError::Refused(error.to_string()))?;
        let mut frames = Vec::with_capacity(alive.len());
        for window in alive {
            let handle = windows
                .iter()
                .copied()
                .find(|handle| Self::surface(*handle) == Some(window.id));
            if let Some(handle) = handle {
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
        let axes = match request.axes {
            slat_platform_api::WriteAxes::Full => DomainWriteAxes::Full,
            slat_platform_api::WriteAxes::PositionOnly => DomainWriteAxes::PositionOnly,
            slat_platform_api::WriteAxes::SizeOnly => DomainWriteAxes::SizeOnly,
        };
        let _ = self.writer.write(
            surface,
            WriteIntent::place(request.frame, false).with_axes(axes),
        );
    }

    fn hide(&mut self, _window: PlatformWindow) {}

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
            SwitchMode::Instant => SpaceSwitchAnimation::Instant,
            SwitchMode::Slide => SpaceSwitchAnimation::Stretch,
            SwitchMode::Custom => SpaceSwitchAnimation::System,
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
        let ids: Vec<WindowId> = windows.iter().filter_map(|w| Self::surface(*w)).collect();
        match self.desktop.move_windows_to_space(&ids, space) {
            slat_domain::WindowSpaceMoveOutcome::Dispatched => MoveWindowsOutcome::Dispatched,
            slat_domain::WindowSpaceMoveOutcome::Unsupported => MoveWindowsOutcome::Unsupported,
            slat_domain::WindowSpaceMoveOutcome::Failed => MoveWindowsOutcome::Failed,
            slat_domain::WindowSpaceMoveOutcome::Indeterminate => MoveWindowsOutcome::Indeterminate,
        }
    }

    fn configure_hotkeys(&mut self, bindings: &[HotkeyBinding]) -> HotkeyConfigureReport {
        HotkeyConfigureReport {
            applied: bindings.len(),
            failures: Vec::new(),
        }
    }

    fn drain_input(&mut self) -> Vec<InputEvent> {
        Vec::new()
    }

    fn advance(&mut self, now: Instant) {
        self.advanced.push(now);
    }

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
        Permissions {
            accessibility: PermissionState::Granted,
            screen_recording: PermissionState::Granted,
        }
    }
}
