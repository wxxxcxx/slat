#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Pure platform primitive seam: `Platform` and `Presentation` traits plus
//! opaque platform handle and observation types. Depends only on `slat-core`.

#![forbid(unsafe_code)]

#[forbid(unsafe_code)]
pub mod legacy;

mod capture;
mod control_grace;
mod controls;
mod key_modifiers;
mod observation;
mod pointer;
mod ports;
mod presentation;
mod snapshot;
mod space_switch;
mod standin;
mod standin_host;
mod standin_host_forwarding;
mod standin_host_forwarding_rc;
mod toast_text;
mod window;

pub use capture::{Capture, CaptureFailure, RgbaPixels, WindowScreenshot};
pub use control_grace::{ControlFallback, ControlGrace, PendingControlAction};
pub use controls::{ControlAvailability, StandInControl, StandInControlCapabilities};
pub use key_modifiers::KeyModifiers;
pub use observation::{
    FOCUS_CHANGE_DEBOUNCE, PointerEventObserving, StageManagerObservation, StageManagerObserving,
    SystemEvent, SystemEventObserving, WindowFactChange, WindowObservationFailure, WindowObserving,
};
pub use pointer::{PointerEvent, PointerOrigin};
pub use ports::{
    DiagnosticCategory, DiagnosticEvent, DiagnosticLevel, DiagnosticsReporting,
    DisplayAndSpaceReading, FrontmostApplication, LiveWindowRead, OffSpaceWindowFacts,
    PermissionReading, PermissionStatus, PointerReading, PointerWriting, ReadError,
    RecentWindowSnapshot, SpaceSwitching, WindowControlState, WindowFact, WindowFactAge,
    WindowReading, WindowSpaceMoveOutcome, WindowSpaceMoving, WindowWriteError, WindowWriting,
    WriteIntent, WriteKind,
};
pub use presentation::{
    BackdropState, BackdropSurface, BackdropSurfaceKey, PointerCursor, Presentation,
    SlotDragHandlePlacement, SplitDividerState, SplitHandlePlacement, ToastColor,
    ToastDisplayAnchor, ToastEasing, ToastFrame, ToastLevel, ToastPosition, ToastShadowSpec,
    ToastSpec, ToastStrokeSpec, ToastText, visible_rect_difference,
};
pub use snapshot::{ResizeCompletion, SnapshotRuntime, SnapshotWake, SnapshotWorkerEvent};
pub use space_switch::SpaceSwitchAnimation;
pub use standin::{
    PresentedStandIn, ProxyFacts, ProxyInventory, SnapshotTarget, StandIn, StandInContent,
    StandInControlState, StandInControlsPresentation, StandInLanding, StandInMode, StandInWrite,
};
pub use standin_host::{
    BackgroundPresentationGate, ParkingSuppressionOwner, SpaceReconcileOutcome, StandInHostPort,
    StandInPresentationSuppression, StandInSpaceFacts, StandInSpaceRelocation, StandInTeardown,
};
pub use toast_text::{
    TOAST_FLOATING, TOAST_MAXIMIZE_OFF, TOAST_MAXIMIZE_ON, TOAST_REASON_STAGE_MANAGER,
    TOAST_SHARE_DECIMALS, TOAST_TILING, TOAST_TILING_OFF, TOAST_TILING_ON, TOAST_TILING_PAUSED,
};
pub use window::{
    LiveWindow, Window, WindowFilterOptions, WindowLimits, WindowLimitsAvailability,
    WindowSnapshot, contains_point, fill_missing_sizes,
};

extern crate self as slat_platform_api;

use slat_core::{
    CreateSpaceOutcome, DestroySpaceOutcome, DisplayId, MoveSpaceOutcome, Point, ProcessId, Rect,
    SizeConstraints, SpaceId, SpaceSwitchOutcome, WindowLayer,
};
use std::time::Instant;

/// Opaque platform window handle. Only the implementation package constructs
/// or interprets its private payload; upper layers never parse its layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlatformWindow {
    raw: u64,
    generation: u32,
}

impl PlatformWindow {
    /// Implementation-package constructor. The generation separates a reused
    /// OS window id from an older handle; stale handles never compare equal to
    /// the new window and must be treated as no-ops by the implementation.
    pub const fn from_raw_parts(raw: u64, generation: u32) -> Self {
        Self { raw, generation }
    }

    pub const fn raw(self) -> u64 {
        self.raw
    }

    pub const fn generation(self) -> u32 {
        self.generation
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformError {
    Unsupported,
    PermissionDenied,
    TargetGone,
    Refused(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum SnapshotReadiness {
    Ready(Snapshot),
    Pending,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub windows: Vec<ObservedWindow>,
    pub focus: Option<PlatformWindow>,
    pub displays: Vec<slat_core::DisplaySpaces>,
    pub permissions: Permissions,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ObservedWindow {
    pub handle: PlatformWindow,
    pub pid: ProcessId,
    pub space: Option<SpaceId>,
    pub bundle_id: Option<String>,
    pub app_name: Option<String>,
    pub title: Option<String>,
    pub subrole: Option<String>,
    pub layer: WindowLayer,
    pub is_standard: bool,
    pub is_resizable: bool,
    pub has_titlebar: bool,
    pub is_minimized: bool,
    pub is_full_screen: bool,
    pub is_hidden: bool,
    pub constraints: SizeConstraints,
}

/// Actual visible frame sample (real window or stand-in); `None` means
/// invisible only, never Gone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameSample {
    pub window: PlatformWindow,
    pub visible_frame: Option<Rect>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaceRequest {
    pub frame: Rect,
    pub axes: WriteAxes,
    pub reach: Reach,
    pub constrain: bool,
    pub interactive: bool,
    pub phase: Phase,
    pub pid: Option<ProcessId>,
    pub kind: PlaceKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Moving,
    Arrived,
}

/// Which legacy write contract one placement request carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaceKind {
    /// An ordinary placement; never suppresses `AXEnhancedUserInterface`.
    #[default]
    Place,
    /// A park leg: the park frame order and `AXEnhancedUserInterface`
    /// suppression, with geometry always written as one whole frame.
    Park,
    /// An unpark leg: the placement order with the park's suppression
    /// contract for the changing write.
    Unpark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WriteAxes {
    #[default]
    Full,
    PositionOnly,
    SizeOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Visible,
    OffSpace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub external_window_management: bool,
    pub hide_is_real: bool,
    pub geometry_write_synchronous: bool,
    pub desktops: DesktopCapabilities,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesktopCapabilities {
    pub switch: bool,
    pub move_window: bool,
    pub create: bool,
    pub destroy: bool,
    pub reorder: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionState {
    Granted,
    Denied,
    NotDetermined,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permissions {
    pub accessibility: PermissionState,
    pub screen_recording: PermissionState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoftHintPolicy {
    /// Report only binding constraints; adapter-filtered soft hints stay `None`.
    Ignore,
    /// Ask the adapter to respect its soft hints (Linux/Windows resize hints).
    Respect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchMode {
    Instant,
    Slide,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveWindowsOutcome {
    Dispatched,
    Unsupported,
    Failed,
    Indeterminate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArrowKey {
    Left,
    Right,
    Up,
    Down,
}

/// Platform-neutral physical key identity; the implementation package maps it
/// to its OS key code table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PhysicalKey {
    Letter(char),
    Digit(u8),
    Function(u8),
    Arrow(ArrowKey),
    Return,
    Escape,
    Tab,
    Space,
    Other(u32),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct HotkeyModifiers {
    pub super_key: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HotkeyChord {
    pub key: PhysicalKey,
    pub modifiers: HotkeyModifiers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeyBinding {
    pub id: u32,
    pub chord: HotkeyChord,
    pub consume: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyBindingFailure {
    pub id: u32,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HotkeyConfigureReport {
    pub applied: usize,
    pub failures: Vec<HotkeyBindingFailure>,
}

/// What happened when the daemon requested global-hotkey registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyStartReport {
    pub tap_created: bool,
    pub local_monitor_active: bool,
    pub tap_error: Option<String>,
    pub local_monitor_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerPhase {
    Down,
    Drag,
    Move,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerInputEvent {
    pub phase: PointerPhase,
    pub button: PointerButton,
    pub point: Point,
    pub modifiers: HotkeyModifiers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandInControlAction {
    Minimize,
    Fullscreen,
    Close,
}

impl StandInControlAction {
    pub const fn control(self) -> crate::controls::StandInControl {
        match self {
            Self::Close => crate::controls::StandInControl::Close,
            Self::Minimize => crate::controls::StandInControl::Minimize,
            Self::Fullscreen => crate::controls::StandInControl::Fullscreen,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    Hotkey {
        id: u32,
    },
    Pointer(PointerInputEvent),
    ControlAction {
        window: PlatformWindow,
        action: StandInControlAction,
    },
}

/// Pure OS primitive seam. Implementations own no convergence state.
pub trait Platform {
    fn prepare_snapshot(&mut self);
    fn snapshot(&mut self) -> SnapshotReadiness;
    fn observe_frames(
        &mut self,
        windows: &[PlatformWindow],
    ) -> Result<Vec<FrameSample>, PlatformError>;
    fn place(&mut self, window: PlatformWindow, request: PlaceRequest);
    fn hide(&mut self, window: PlatformWindow);
    fn show(&mut self, window: PlatformWindow, frame: Rect);
    fn raise(&mut self, window: PlatformWindow);
    fn activate(&mut self, window: PlatformWindow);
    fn focus(&mut self, window: PlatformWindow);
    fn minimize(&mut self, window: PlatformWindow);
    fn press_minimize_button(&mut self, window: PlatformWindow);
    fn enter_fullscreen(&mut self, window: PlatformWindow);
    fn exit_fullscreen(&mut self, window: PlatformWindow);
    fn press_fullscreen_button(&mut self, window: PlatformWindow);
    fn close(&mut self, window: PlatformWindow);
    fn terminate_application(&mut self, pid: ProcessId);
    fn warp_pointer(&mut self, point: Point) -> Result<(), PlatformError>;
    fn switch_space(
        &mut self,
        display: &DisplayId,
        target: SpaceId,
        mode: SwitchMode,
        duration_ms: u32,
        origin: Option<SpaceId>,
    ) -> SpaceSwitchOutcome;
    fn create_space(&mut self, display: &DisplayId) -> CreateSpaceOutcome;
    fn destroy_space(
        &mut self,
        display: &DisplayId,
        space: SpaceId,
        index: usize,
    ) -> DestroySpaceOutcome;
    fn move_space(
        &mut self,
        display: &DisplayId,
        space: SpaceId,
        target_index: usize,
    ) -> MoveSpaceOutcome;
    fn move_windows_to_space(
        &mut self,
        windows: &[PlatformWindow],
        space: SpaceId,
    ) -> MoveWindowsOutcome;
    fn configure_hotkeys(&mut self, bindings: &[HotkeyBinding]) -> HotkeyConfigureReport;
    fn drain_input(&mut self) -> Vec<InputEvent>;
    fn advance(&mut self, now: Instant);
    fn next_deadline(&self) -> Option<Instant>;
    fn capabilities(&self) -> Capabilities;
    fn permissions(&mut self) -> Permissions;
    fn soft_hint_policy(&self) -> SoftHintPolicy {
        SoftHintPolicy::Ignore
    }
}

#[cfg(test)]
mod tests {
    use super::PlatformWindow;

    #[test]
    fn reused_os_id_with_new_generation_is_a_distinct_handle() {
        let old = PlatformWindow::from_raw_parts(42, 1);
        let new = PlatformWindow::from_raw_parts(42, 2);
        assert_ne!(old, new);
        assert_eq!(old.raw(), new.raw());
        assert_ne!(old.generation(), new.generation());
    }
}
