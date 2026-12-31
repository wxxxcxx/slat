use serde_json::{Value, json};
use slat_ipc::{EngineLoopStatus, RPC_SCHEMA};
use slat_platform_api::HotkeyStartReport;

pub(crate) struct DaemonStatusSnapshot {
    pub(crate) version: String,
    pub(crate) tiling_enabled: bool,
    pub(crate) effective_tiling_enabled: bool,
    pub(crate) pause_reason: Option<slat_platform_api::legacy::PauseReason>,
    pub(crate) tiled_count: usize,
    pub(crate) floating_count: usize,
    pub(crate) focused_window_id: Option<slat_platform_api::legacy::WindowId>,
    /// The display the engine currently treats as the focus display (§3.5).
    /// `null` means the display inventory was unreadable, not "no display".
    pub(crate) focus_display_id: Option<slat_platform_api::legacy::DisplayId>,
    pub(crate) engine_loop: EngineLoopStatus,
    /// The daemon process's own global-hotkey tap state. This is the truth
    /// about whether global chords are intercepted: the CLI's local
    /// Accessibility read describes the CLI's process, not this daemon's.
    pub(crate) hotkey_tap: HotkeyStartReport,
}

pub(crate) fn status_payload(snapshot: DaemonStatusSnapshot) -> Value {
    let DaemonStatusSnapshot {
        version,
        tiling_enabled,
        effective_tiling_enabled,
        pause_reason,
        tiled_count,
        floating_count,
        focused_window_id,
        focus_display_id,
        engine_loop,
        hotkey_tap,
    } = snapshot;
    json!({
        "daemon": "running",
        "version": version,
        "schema": RPC_SCHEMA,
        "tilingEnabled": tiling_enabled,
        "effectiveTilingEnabled": effective_tiling_enabled,
        "pauseReason": pause_reason
            .map(slat_platform_api::legacy::PauseReason::as_str)
            .unwrap_or("none"),
        "managedWindows": (tiled_count + floating_count).to_string(),
        "tiledWindows": tiled_count.to_string(),
        "floatingWindows": floating_count.to_string(),
        "focusedWindowID": focused_window_id
            .map(|window_id| window_id.0.to_string())
            .unwrap_or_else(|| "none".into()),
        "focusDisplayID": focus_display_id.map(|display_id| display_id.0),
        "engineLoop": engine_loop,
        "hotkeyTapCreated": hotkey_tap.tap_created,
        "hotkeyLocalMonitorActive": hotkey_tap.local_monitor_active,
        "hotkeyTapError": hotkey_tap.tap_error,
    })
}
