use slat_ipc::EngineLoopStatus;
use slat_platform_api::legacy::{
    DisplayInfo, LiveWindow, PermissionStatus, ReadError, SpaceId, WindowId, WindowLimits,
};

#[derive(Debug, Clone)]
pub(crate) struct LocalStatus {
    pub permissions: PermissionStatus,
    pub displays: Result<Vec<StatusDisplay>, ReadError>,
    pub windows: Result<Vec<StatusWindow>, ReadError>,
}

#[derive(Debug, Clone)]
pub(crate) struct StatusDisplay {
    pub display: DisplayInfo,
    pub spaces: Result<Option<Vec<SpaceId>>, ReadError>,
    pub current_space: Result<Option<SpaceId>, ReadError>,
}

#[derive(Debug, Clone)]
pub(crate) struct StatusWindow {
    pub id: WindowId,
    pub app_name: Option<String>,
    #[allow(dead_code)]
    pub layer: slat_platform_api::legacy::WindowLayer,
    pub live: Result<Option<LiveWindow>, ReadError>,
    pub limits: Result<WindowLimits, ReadError>,
}

#[derive(Debug, Clone)]
pub(crate) struct DaemonDetails {
    pub version: String,
    pub schema: String,
    pub tiling_enabled: bool,
    pub effective_tiling_enabled: bool,
    pub pause_reason: Option<String>,
    pub managed_windows: String,
    pub focused_window: String,
    /// The daemon's current focus display (`null`/missing means unreadable).
    pub focus_display: Option<String>,
    pub engine_loop: Option<EngineLoopStatus>,
    /// The daemon process's own global-hotkey tap state. The Accessibility
    /// line above describes this CLI's process; only this field says whether
    /// the daemon can intercept global chords. Absent for older daemons.
    pub hotkey_tap: Option<DaemonHotkeyTap>,
}

/// The daemon-reported hotkey tap state (`hotkeyTapCreated` & friends).
#[derive(Debug, Clone)]
pub(crate) struct DaemonHotkeyTap {
    pub tap_created: bool,
    pub local_monitor_active: bool,
    pub tap_error: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) enum DaemonStatus {
    NotRunning,
    Active(Result<Box<DaemonDetails>, String>),
}
