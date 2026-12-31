use super::types::{
    DaemonDetails, DaemonHotkeyTap, DaemonStatus, LocalStatus, StatusDisplay, StatusWindow,
};
use slat_ipc::RPCResponse;
use slat_platform_api::legacy::{
    DisplayAndSpaceReading, PermissionReading, WindowFilterOptions, WindowReading,
};

pub(crate) fn collect_local<D>(desktop: &D) -> LocalStatus
where
    D: PermissionReading + WindowReading + DisplayAndSpaceReading,
{
    desktop.ensure_window_snapshot();
    let windows = desktop
        .windows(WindowFilterOptions::standard_visible(), None)
        .map(|windows| {
            windows
                .into_iter()
                .map(|window| {
                    let id = window.id;
                    StatusWindow {
                        id,
                        app_name: window.app_name,
                        layer: window.layer,
                        live: desktop.live_window(id),
                        limits: desktop.size_limits(id),
                    }
                })
                .collect()
        });
    desktop.commit_window_snapshot();

    let displays = desktop.displays().map(|displays| {
        displays
            .into_iter()
            .map(|display| {
                let display_id = display.id.clone();
                StatusDisplay {
                    spaces: desktop.spaces(&display_id),
                    current_space: desktop.current_space(&display_id),
                    display,
                }
            })
            .collect()
    });

    LocalStatus {
        permissions: desktop.permissions(),
        displays,
        windows,
    }
}

pub(crate) fn daemon_from_response(response: RPCResponse) -> DaemonStatus {
    if !response.success {
        return DaemonStatus::Active(Err(response
            .error
            .unwrap_or_else(|| "Unknown daemon error".into())));
    }
    let data = match response.data {
        Some(data) => data,
        None => return DaemonStatus::Active(Err("status returned no payload".into())),
    };
    let tiling_enabled = data
        .get("tilingEnabled")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let pause_reason = string_field(&data, "pauseReason").filter(|reason| reason != "none");
    let effective_tiling_enabled = data
        .get("effectiveTilingEnabled")
        .and_then(|value| value.as_bool())
        .unwrap_or(tiling_enabled && pause_reason.is_none());
    DaemonStatus::Active(Ok(Box::new(DaemonDetails {
        version: string_field(&data, "version").unwrap_or_else(|| "?".into()),
        schema: string_field(&data, "schema").unwrap_or_else(|| "?".into()),
        tiling_enabled,
        effective_tiling_enabled,
        pause_reason,
        managed_windows: string_field(&data, "managedWindows").unwrap_or_else(|| "0".into()),
        focused_window: string_field(&data, "focusedWindowID").unwrap_or_else(|| "none".into()),
        focus_display: data
            .get("focusDisplayID")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        engine_loop: data
            .get("engineLoop")
            .cloned()
            .and_then(|value| serde_json::from_value(value).ok()),
        hotkey_tap: data
            .get("hotkeyTapCreated")
            .and_then(serde_json::Value::as_bool)
            .map(|tap_created| DaemonHotkeyTap {
                tap_created,
                local_monitor_active: data
                    .get("hotkeyLocalMonitorActive")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                tap_error: string_field(&data, "hotkeyTapError"),
            }),
    })))
}

fn string_field(data: &serde_json::Value, key: &str) -> Option<String> {
    data.get(key).and_then(|value| match value {
        serde_json::Value::String(value) => Some(value.clone()),
        serde_json::Value::Number(value) => Some(value.to_string()),
        _ => None,
    })
}
