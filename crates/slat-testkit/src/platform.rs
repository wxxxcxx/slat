//! Deterministic fake `Platform` / `Presentation` seam for engine tests.

use slat_core::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, MoveSpaceOutcome, Point, ProcessId, Rect,
    SpaceId, SpaceSwitchOutcome,
};
use slat_platform_api::{
    Capabilities, DesktopCapabilities, FrameSample, HotkeyBinding, HotkeyConfigureReport,
    InputEvent, MoveWindowsOutcome, PermissionState, Permissions, PlaceRequest, Platform,
    PlatformError, PlatformWindow, Presentation, SnapshotReadiness, SwitchMode,
};
use std::time::Instant;

#[derive(Debug, Default)]
pub struct FakePlatform {
    pub now: Option<Instant>,
}

impl FakePlatform {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Platform for FakePlatform {
    fn prepare_snapshot(&mut self) {}
    fn snapshot(&mut self) -> SnapshotReadiness {
        SnapshotReadiness::Ready(slat_platform_api::Snapshot {
            windows: Vec::new(),
            focus: None,
            displays: Vec::new(),
            permissions: self.permissions(),
        })
    }
    fn observe_frames(
        &mut self,
        windows: &[PlatformWindow],
    ) -> Result<Vec<FrameSample>, PlatformError> {
        Ok(windows
            .iter()
            .map(|window| FrameSample {
                window: *window,
                visible_frame: None,
            })
            .collect())
    }
    fn place(&mut self, _window: PlatformWindow, _request: PlaceRequest) {}
    fn hide(&mut self, _window: PlatformWindow) {}
    fn show(&mut self, _window: PlatformWindow, _frame: Rect) {}
    fn raise(&mut self, _window: PlatformWindow) {}
    fn activate(&mut self, _window: PlatformWindow) {}
    fn focus(&mut self, _window: PlatformWindow) {}
    fn minimize(&mut self, _window: PlatformWindow) {}
    fn press_minimize_button(&mut self, _window: PlatformWindow) {}
    fn enter_fullscreen(&mut self, _window: PlatformWindow) {}
    fn exit_fullscreen(&mut self, _window: PlatformWindow) {}
    fn press_fullscreen_button(&mut self, _window: PlatformWindow) {}
    fn close(&mut self, _window: PlatformWindow) {}
    fn terminate_application(&mut self, _pid: ProcessId) {}
    fn warp_pointer(&mut self, _point: Point) -> Result<(), PlatformError> {
        Ok(())
    }
    fn switch_space(
        &mut self,
        _display: &DisplayId,
        _target: SpaceId,
        _mode: SwitchMode,
        _duration_ms: u32,
        _origin: Option<SpaceId>,
    ) -> SpaceSwitchOutcome {
        SpaceSwitchOutcome::Unsupported
    }
    fn create_space(&mut self, _display: &DisplayId) -> CreateSpaceOutcome {
        CreateSpaceOutcome::Unsupported
    }
    fn destroy_space(
        &mut self,
        _display: &DisplayId,
        _space: SpaceId,
        _index: usize,
    ) -> DestroySpaceOutcome {
        DestroySpaceOutcome::Unsupported
    }
    fn move_space(
        &mut self,
        _display: &DisplayId,
        _space: SpaceId,
        _target_index: usize,
    ) -> MoveSpaceOutcome {
        MoveSpaceOutcome::Unsupported
    }
    fn move_windows_to_space(
        &mut self,
        _windows: &[PlatformWindow],
        _space: SpaceId,
    ) -> MoveWindowsOutcome {
        MoveWindowsOutcome::Unsupported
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
        self.now = Some(now);
    }
    fn next_deadline(&self) -> Option<Instant> {
        None
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            external_window_management: true,
            hide_is_real: true,
            geometry_write_synchronous: true,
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

#[derive(Debug, Default)]
pub struct FakePresentation;

impl Presentation for FakePresentation {
    fn sync_backdrop(
        &mut self,
        _space: Option<SpaceId>,
        _surfaces: &[slat_platform_api::BackdropSurface],
    ) {
    }
    fn sync_slot_drag_handle(
        &mut self,
        _space: SpaceId,
        _placement: Option<slat_platform_api::SlotDragHandlePlacement>,
    ) {
    }
    fn sync_split_handles(
        &mut self,
        _space: SpaceId,
        _placements: &[slat_platform_api::SplitHandlePlacement],
    ) {
    }
    fn sync_toast_displays(&mut self, _displays: &[slat_platform_api::ToastDisplayAnchor]) {}
    fn clear_interaction(&mut self) {}
    fn retain_spaces(&mut self, _spaces: &std::collections::BTreeSet<SpaceId>) {}
    fn set_cursor(&mut self, _cursor: slat_platform_api::PointerCursor) {}
    fn present_toast(
        &mut self,
        _display: &DisplayId,
        _frame: slat_platform_api::ToastFrame,
        _text: &slat_platform_api::ToastText,
        _spec: &slat_platform_api::ToastSpec,
    ) {
    }
    fn set_standin_controls_enabled(&mut self, _enabled: bool) {}
}
