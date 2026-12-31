//! Bridging `slat-platform-api::Platform` implementation over the existing
//! `SystemDesktop` / `SystemWindowWriter` primitives.
//!
//! Ticket 06 lands the primitive seam without switching the daemon's live
//! write path: each method delegates to the same adapter the legacy ports
//! already use, and the asynchronous snapshot gate and per-tick state machines
//! stay on the legacy path until ticket 07.

mod carrier;

use self::carrier::{PlaceDisposition, PlacementCarrier};
use crate::{SystemDesktop, SystemWindowWriter};
use slat_core::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, MoveSpaceOutcome, Point, ProcessId, Rect,
    SpaceId, SpaceSwitchOutcome,
};
use slat_platform_api::{
    Capabilities, DesktopCapabilities, DisplayAndSpaceReading, FrameSample, HotkeyBinding,
    HotkeyConfigureReport, InputEvent, MoveWindowsOutcome, PermissionState, Permissions, PlaceKind,
    PlaceRequest, Platform, PlatformError, PlatformWindow, SnapshotReadiness, SwitchMode,
    WriteIntent,
};
use slat_platform_api::{
    PermissionReading, PointerWriting, SpaceSwitching, WindowReading, WindowSpaceMoving,
    WindowWriting,
};
use std::time::Instant;

/// The stand-in carrier seam injected by the presentation side of the
/// implementation package. Primitives never name presentation types.
pub(crate) trait ProxyCarrier {
    fn present_proxy(
        &mut self,
        window: PlatformWindow,
        frame: Rect,
        already_presented: bool,
    ) -> bool;
    fn dismiss_proxy(&mut self, window: PlatformWindow);

    fn drain_control_actions(
        &mut self,
    ) -> Vec<(PlatformWindow, slat_platform_api::StandInControlAction)> {
        Vec::new()
    }
}

/// The macOS implementation package's `Platform` seam.
pub struct MacosPlatform {
    desktop: SystemDesktop,
    writer: SystemWindowWriter,
    carrier: PlacementCarrier,
    proxy: Option<Box<dyn ProxyCarrier>>,
    tick: crate::tick::MacosTickHub,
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
            carrier: PlacementCarrier::default(),
            proxy: None,
            tick: crate::tick::MacosTickHub::new(),
        }
    }

    pub(crate) fn with_tick_hub(mut self, tick: crate::tick::MacosTickHub) -> Self {
        self.tick = tick;
        self
    }

    pub(crate) fn with_proxy_carrier(mut self, proxy: Box<dyn ProxyCarrier>) -> Self {
        self.proxy = Some(proxy);
        self
    }

    fn surface(window: PlatformWindow) -> Option<slat_core::WindowId> {
        u32::try_from(window.raw()).ok().map(slat_core::WindowId)
    }

    fn park_frame(&self, frame: Rect) -> Rect {
        let displays = self.desktop.displays().unwrap_or_default();
        let display = displays
            .iter()
            .find(|display| display.is_active)
            .or_else(|| displays.first());
        match display {
            Some(display) => Rect::new(
                display.frame.origin.x + display.frame.size.width - 1.0,
                display.frame.origin.y + display.frame.size.height - 1.0,
                frame.size.width,
                frame.size.height,
            ),
            None => Rect::new(-10_000.0, -10_000.0, frame.size.width, frame.size.height),
        }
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
        let alive_by_id: std::collections::BTreeMap<slat_core::WindowId, Option<Rect>> = alive
            .into_iter()
            .map(|window| {
                let on_screen = window.cg_bounds.filter(|_| window.is_on_screen);
                (window.id, on_screen)
            })
            .collect();
        let mut frames = Vec::with_capacity(windows.len());
        for handle in windows.iter().copied() {
            let Some(surface) = Self::surface(handle) else {
                continue;
            };
            // A handle omitted by WindowServer is Gone: omit it from the
            // answer. A present handle keeps its sample, with `None` meaning
            // invisible only.
            let Some(real) = alive_by_id.get(&surface).copied() else {
                continue;
            };
            let visible_frame = self.carrier.visible_frame(handle, real);
            frames.push(FrameSample {
                window: handle,
                visible_frame,
            });
        }
        Ok(frames)
    }

    fn place(&mut self, window: PlatformWindow, request: PlaceRequest) {
        let Some(surface) = Self::surface(window) else {
            return;
        };
        let constraints = self
            .desktop
            .size_limits(surface)
            .map(|limits| limits.to_core_constraints())
            .unwrap_or_default();
        // The request's kind restores the legacy write contract exactly: a
        // park keeps the park frame order and `AXEnhancedUserInterface`
        // suppression, an unpark keeps its placement order with suppression,
        // and an ordinary place keeps its narrowed axes, off-Space reach,
        // clamping, pid hint and interactive route.
        let intent = WriteIntent::from_place_request(&request);
        match self.carrier.place(
            window,
            request.frame,
            request.phase,
            request.kind,
            constraints,
        ) {
            PlaceDisposition::NoOp => {}
            PlaceDisposition::WriteReal(frame) => {
                let _ = self.writer.write(surface, WriteIntent { frame, ..intent });
            }
            PlaceDisposition::PresentProxy {
                frame,
                already_presented,
            } if request.kind == PlaceKind::Place && !request.interactive => {
                let presented = self
                    .proxy
                    .as_mut()
                    .is_some_and(|proxy| proxy.present_proxy(window, frame, already_presented));
                if presented {
                    let _ = self
                        .writer
                        .write(surface, WriteIntent::park(self.park_frame(frame)));
                } else {
                    self.carrier.fallback_real(window, frame);
                    let _ = self.writer.write(surface, WriteIntent { frame, ..intent });
                }
            }
            PlaceDisposition::PresentProxy { frame, .. } => {
                // Park, unpark and interactive legs write the real window with
                // their own contract even when the frame falls below a binding
                // minimum: the pointer path and the park/unpark arms never
                // hand off to a stand-in carrier.
                self.carrier.fallback_real(window, frame);
                let _ = self.writer.write(surface, WriteIntent { frame, ..intent });
            }
        }
    }

    fn hide(&mut self, window: PlatformWindow) {
        let Some(surface) = Self::surface(window) else {
            return;
        };
        let frame = self.carrier.last_frame(window).unwrap_or_default();
        if self.carrier.hide(window)
            && let Some(proxy) = self.proxy.as_mut()
        {
            proxy.dismiss_proxy(window);
        }
        let _ = self
            .writer
            .write(surface, WriteIntent::park(self.park_frame(frame)));
    }

    fn show(&mut self, window: PlatformWindow, frame: Rect) {
        let Some(surface) = Self::surface(window) else {
            return;
        };
        if self.carrier.show(window, frame)
            && let Some(proxy) = self.proxy.as_mut()
        {
            proxy.dismiss_proxy(window);
        }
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
        let Some(proxy) = self.proxy.as_mut() else {
            return Vec::new();
        };
        proxy
            .drain_control_actions()
            .into_iter()
            .map(|(window, action)| InputEvent::ControlAction { window, action })
            .collect()
    }

    fn advance(&mut self, now: Instant) {
        self.tick.advance(now);
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.tick.next_deadline()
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
        for kind in [
            slat_platform_api::PlaceKind::Place,
            slat_platform_api::PlaceKind::Park,
            slat_platform_api::PlaceKind::Unpark,
        ] {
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
                    kind,
                },
            );
        }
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
