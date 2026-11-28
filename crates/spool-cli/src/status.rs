use spool_domain::{
    DisplayAndSpaceReading, DisplayInfo, LiveWindow, PermissionReading, PermissionStatus,
    ReadError, SpaceId, WindowFilterOptions, WindowId, WindowLimits, WindowReading,
};
use spool_ipc::{DumpSnapshot, EngineLoopStatus, RPCResponse};
use std::fmt::Write;

#[derive(Debug, Clone)]
pub(super) struct LocalStatus {
    pub permissions: PermissionStatus,
    pub displays: Result<Vec<StatusDisplay>, ReadError>,
    pub windows: Result<Vec<StatusWindow>, ReadError>,
}

#[derive(Debug, Clone)]
pub(super) struct StatusDisplay {
    pub display: DisplayInfo,
    pub spaces: Result<Option<Vec<SpaceId>>, ReadError>,
    pub current_space: Result<Option<SpaceId>, ReadError>,
}

#[derive(Debug, Clone)]
pub(super) struct StatusWindow {
    pub id: WindowId,
    pub app_name: Option<String>,
    #[allow(dead_code)]
    pub layer: spool_domain::WindowLayer,
    pub live: Result<Option<LiveWindow>, ReadError>,
    pub limits: Result<WindowLimits, ReadError>,
}

#[derive(Debug, Clone)]
pub(super) struct DaemonDetails {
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
pub(super) struct DaemonHotkeyTap {
    pub tap_created: bool,
    pub local_monitor_active: bool,
    pub tap_error: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) enum DaemonStatus {
    NotRunning,
    Active(Result<Box<DaemonDetails>, String>),
}

pub(super) fn collect_local<D>(desktop: &D) -> LocalStatus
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

pub(super) fn daemon_from_response(response: RPCResponse) -> DaemonStatus {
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

/// `status --windows` prints the `dump` RPC snapshot exactly as the removed
/// standalone command did; the renderer lives in `dump` because the RPC keeps
/// its name for probes and real-machine regression.
pub(super) fn render_windows(snapshot: &DumpSnapshot) -> String {
    crate::dump::render_dump(snapshot)
}

/// `status --json` keeps every daemon status key the RPC returns at the top
/// level. `--windows` adds the layout snapshot under `windows`, so the dump
/// JSON structure (displays, Spaces, windows, ownership) is unchanged inside
/// that value.
pub(super) fn render_status_json(
    daemon_payload: Option<serde_json::Value>,
    daemon: &DaemonStatus,
    windows: Option<&DumpSnapshot>,
) -> Result<serde_json::Value, serde_json::Error> {
    let mut object = match daemon {
        DaemonStatus::NotRunning => {
            let mut object = serde_json::Map::new();
            object.insert(
                "daemon".into(),
                serde_json::Value::String("notRunning".into()),
            );
            object
        }
        DaemonStatus::Active(error) => match daemon_payload {
            Some(serde_json::Value::Object(payload)) => payload,
            _ => {
                let mut object = serde_json::Map::new();
                object.insert("daemon".into(), serde_json::Value::String("running".into()));
                if let Err(error) = error {
                    object.insert(
                        "statusError".into(),
                        serde_json::Value::String(error.clone()),
                    );
                }
                object
            }
        },
    };
    if let Some(snapshot) = windows {
        object.insert("windows".into(), serde_json::to_value(snapshot)?);
    }
    Ok(serde_json::Value::Object(object))
}

pub(super) fn render_status(
    local: &LocalStatus,
    daemon: &DaemonStatus,
    socket_path: &str,
) -> String {
    let mut output = String::new();
    writeln!(output, "========================================").unwrap();
    writeln!(output, "  Spool System & Daemon Status          ").unwrap();
    writeln!(output, "========================================").unwrap();
    writeln!(
        output,
        "Accessibility Permission:    {}",
        if local.permissions.accessibility_granted {
            "✅ Granted"
        } else {
            "❌ Denied"
        }
    )
    .unwrap();
    writeln!(
        output,
        "Screen Recording Permission: {}",
        if local.permissions.screen_capture_granted {
            "✅ Granted"
        } else {
            "⚠️ Optional (Previews)"
        }
    )
    .unwrap();

    match daemon {
        DaemonStatus::NotRunning => {
            writeln!(
                output,
                "Daemon State (via Local IPC):      ⚪️ Not Running (start with 'spool run')"
            )
            .unwrap();
        }
        DaemonStatus::Active(Ok(details)) => {
            writeln!(
                output,
                "Daemon State (via Local IPC):      🟢 Active ({socket_path})"
            )
            .unwrap();
            writeln!(output, "  - Version:         {}", details.version).unwrap();
            writeln!(output, "  - Schema:          {}", details.schema).unwrap();
            writeln!(
                output,
                "  - User Tiling:     {}",
                if details.tiling_enabled {
                    "Enabled"
                } else {
                    "Disabled"
                }
            )
            .unwrap();
            writeln!(
                output,
                "  - Effective Tiling: {}",
                if details.effective_tiling_enabled {
                    "Enabled"
                } else {
                    "Paused"
                }
            )
            .unwrap();
            writeln!(
                output,
                "  - Pause Reason:    {}",
                details.pause_reason.as_deref().unwrap_or("none")
            )
            .unwrap();
            writeln!(output, "  - Managed Windows: {}", details.managed_windows).unwrap();
            writeln!(output, "  - Focused Window:  #{}", details.focused_window).unwrap();
            match &details.hotkey_tap {
                Some(tap) if tap.tap_created => {
                    writeln!(
                        output,
                        "  - Hotkey Tap:      ✅ created (global hotkeys active)"
                    )
                    .unwrap();
                }
                Some(tap) => {
                    let error = tap
                        .tap_error
                        .as_deref()
                        .unwrap_or("CGEventTap creation failed");
                    let fallback = if tap.local_monitor_active {
                        "local-monitor fallback active"
                    } else {
                        "no fallback"
                    };
                    writeln!(
                        output,
                        "  - Hotkey Tap:      ❌ not created ({error}, {fallback}) — global hotkeys are inert; grant Accessibility to the daemon binary, it recovers without a restart"
                    )
                    .unwrap();
                }
                None => {}
            }
            if let Some(engine_loop) = &details.engine_loop {
                writeln!(
                    output,
                    "  - Engine Loop:       {:.1} Hz target / {:.1} Hz actual",
                    f64::from(engine_loop.target_hz),
                    engine_loop.actual_hz
                )
                .unwrap();
                writeln!(
                    output,
                    "  - Loop Overruns:     {}",
                    engine_loop.overrun_loops
                )
                .unwrap();
                writeln!(
                    output,
                    "  - Max Loop Time:     {:.2} ms (daemon lifetime)",
                    engine_loop.max_frame_milliseconds
                )
                .unwrap();
                writeln!(
                    output,
                    "  - Completed Reconciles: {}",
                    engine_loop.completed_reconciles
                )
                .unwrap();
            }
        }
        DaemonStatus::Active(Err(error)) => {
            writeln!(
                output,
                "Daemon State (via Local IPC):      🟢 Active ({socket_path})"
            )
            .unwrap();
            writeln!(output, "  - Status query failed: {error}").unwrap();
        }
    }

    writeln!(output, "\nDisplays and Spaces:").unwrap();
    match &local.displays {
        Err(error) => {
            writeln!(output, "  (Display list unavailable: {error})").unwrap();
        }
        Ok(displays) if displays.is_empty() => {
            writeln!(output, "  (No displays reported)").unwrap();
        }
        Ok(displays) => {
            for display in displays {
                let active = if display.display.is_active {
                    " active"
                } else {
                    ""
                };
                writeln!(
                    output,
                    "  - {}{} [{}] {}",
                    display.display.name,
                    active,
                    display.display.id.0,
                    format_rect(display.display.frame)
                )
                .unwrap();
                let (spaces, count) = match &display.spaces {
                    Ok(Some(spaces)) => (
                        spaces
                            .iter()
                            .map(|space| space.0.to_string())
                            .collect::<Vec<_>>()
                            .join(", "),
                        spaces.len().to_string(),
                    ),
                    Ok(None) => ("unavailable".into(), "unavailable".into()),
                    Err(error) => (format!("unavailable ({error})"), "unavailable".into()),
                };
                let current = match &display.current_space {
                    Ok(Some(space)) => format!("#{}", space.0),
                    Ok(None) => "unknown".into(),
                    Err(error) => format!("unavailable ({error})"),
                };
                writeln!(
                    output,
                    "    Spaces ({}): [{}] | Current: {}",
                    count, spaces, current
                )
                .unwrap();
            }
        }
    }
    writeln!(
        output,
        "  Focus Display: {}",
        focus_display_label(daemon, &local.displays)
    )
    .unwrap();

    writeln!(output, "\nActive System Windows:").unwrap();
    match &local.windows {
        Err(ReadError::AccessibilityDenied) => {
            writeln!(
                output,
                "  (Window list unavailable: Accessibility permission is not granted)"
            )
            .unwrap();
        }
        Err(error) => {
            writeln!(output, "  (Window list unavailable: {error})").unwrap();
        }
        Ok(windows) if windows.is_empty() => {
            writeln!(output, "  (No visible application windows detected)").unwrap();
        }
        Ok(windows) => {
            for window in windows {
                let app = window.app_name.as_deref().unwrap_or("Unknown");
                match &window.live {
                    Ok(Some(live)) => {
                        let title = live.title.as_deref().unwrap_or("<untitled>");
                        let frame = live
                            .frame
                            .map(format_rect)
                            .unwrap_or_else(|| "unknown".into());
                        writeln!(output, "  - [#{}] {}: \"{}\"", window.id.0, app, title).unwrap();
                        writeln!(
                            output,
                            "    Frame: {} | {}",
                            frame,
                            format_limits(&window.limits)
                        )
                        .unwrap();
                    }
                    Ok(None) => {
                        writeln!(
                            output,
                            "  - [#{}] {}: \"<window unavailable>\"",
                            window.id.0, app
                        )
                        .unwrap();
                        writeln!(
                            output,
                            "    Frame: unknown | {}",
                            format_limits(&window.limits)
                        )
                        .unwrap();
                    }
                    Err(error) => {
                        writeln!(
                            output,
                            "  - [#{}] {}: \"<live facts unavailable: {}>\"",
                            window.id.0, app, error
                        )
                        .unwrap();
                        writeln!(
                            output,
                            "    Frame: unknown | {}",
                            format_limits(&window.limits)
                        )
                        .unwrap();
                    }
                }
            }
        }
    }
    writeln!(output, "========================================\n").unwrap();
    output
}

/// The daemon owns the focus-display answer (§3.5); the CLI only resolves its
/// name. An absent daemon answer is written as unavailable instead of falling
/// back to the main or active display.
fn focus_display_label(
    daemon: &DaemonStatus,
    local_displays: &Result<Vec<StatusDisplay>, ReadError>,
) -> String {
    let display_id = match daemon {
        DaemonStatus::NotRunning => return "unavailable (daemon is not running)".into(),
        DaemonStatus::Active(Err(_)) => return "unavailable (status query failed)".into(),
        DaemonStatus::Active(Ok(details)) => match &details.focus_display {
            Some(display_id) => display_id,
            None => return "unavailable (daemon reported no focus display)".into(),
        },
    };
    let name = local_displays
        .as_ref()
        .ok()
        .and_then(|displays| {
            displays
                .iter()
                .find(|display| &display.display.id.0 == display_id)
        })
        .map(|display| display.display.name.clone());
    match name {
        Some(name) => format!("{name} [{display_id}]"),
        None => format!("[{display_id}] (not in the current display inventory)"),
    }
}

fn format_rect(rect: spool_domain::Rect) -> String {
    format!(
        "{}x{} at ({}, {})",
        rect.size.width as i64, rect.size.height as i64, rect.origin.x as i64, rect.origin.y as i64
    )
}

fn format_limits(limits: &Result<WindowLimits, ReadError>) -> String {
    match limits {
        Ok(limits) => format!(
            "Min: {}x{} | Max: {}x{}",
            optional_dimension(limits.min_width, limits.min_width_known),
            optional_dimension(limits.min_height, limits.min_height_known),
            optional_dimension(limits.max_width, limits.max_width_known),
            optional_dimension(limits.max_height, limits.max_height_known)
        ),
        Err(error) => format!("Min/Max unavailable ({error})"),
    }
}

fn optional_dimension(value: Option<f64>, known: bool) -> String {
    if !known {
        return "unknown".into();
    }
    value
        .map(|value| format!("{}", value as i64))
        .unwrap_or_else(|| "none".into())
}

#[cfg(test)]
mod tests {
    use super::{
        DaemonDetails, DaemonStatus, LocalStatus, StatusDisplay, StatusWindow, collect_local,
        daemon_from_response, render_status, render_status_json, render_windows,
    };
    use crate::dump::tests::{dual_display_snapshot, floating_window, single_space, tiling_window};
    use serde_json::json;
    use spool_domain::{
        DisplayId, DisplayInfo, LiveWindow, PermissionReading, PermissionStatus, ReadError, Rect,
        SpaceId, SpaceInfo, SpaceType, Window, WindowFilterOptions, WindowId, WindowLayer,
        WindowLimits, WindowReading,
    };
    use spool_ipc::RPCResponse;

    struct FakeDesktop {
        windows_result: Result<Vec<(Window, LiveWindow, WindowLimits)>, ReadError>,
        accessibility: bool,
    }

    impl PermissionReading for FakeDesktop {
        fn permissions(&self) -> PermissionStatus {
            PermissionStatus {
                accessibility_granted: self.accessibility,
                screen_capture_granted: false,
            }
        }
    }

    impl WindowReading for FakeDesktop {
        fn windows(
            &self,
            _filter: WindowFilterOptions,
            _display: Option<&DisplayId>,
        ) -> Result<Vec<Window>, ReadError> {
            self.windows_result
                .as_ref()
                .map(|windows| {
                    windows
                        .iter()
                        .map(|(window, _, _)| window.clone())
                        .collect()
                })
                .map_err(Clone::clone)
        }

        fn live_window(&self, window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
            self.windows_result
                .as_ref()
                .map(|windows| {
                    windows
                        .iter()
                        .find(|(window, _, _)| window.id == window_id)
                        .map(|(_, live, _)| live.clone())
                })
                .map_err(Clone::clone)
        }

        fn size_limits(&self, window_id: WindowId) -> Result<WindowLimits, ReadError> {
            self.windows_result
                .as_ref()
                .map(|windows| {
                    windows
                        .iter()
                        .find(|(window, _, _)| window.id == window_id)
                        .map(|(_, _, limits)| *limits)
                        .unwrap_or_default()
                })
                .map_err(Clone::clone)
        }

        fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
            Ok(None)
        }

        fn window_ids_at(&self, _point: spool_domain::Point) -> Result<Vec<WindowId>, ReadError> {
            Ok(Vec::new())
        }
    }

    impl spool_domain::DisplayAndSpaceReading for FakeDesktop {
        fn displays(&self) -> Result<Vec<spool_domain::DisplayInfo>, ReadError> {
            Ok(vec![DisplayInfo {
                id: DisplayId("main-display".into()),
                frame: Rect::new(0.0, 0.0, 1440.0, 900.0),
                visible_frame: Rect::new(0.0, 25.0, 1440.0, 850.0),
                menu_bar_height: 25.0,
                spaces: Some(vec![
                    SpaceInfo {
                        id: SpaceId(7),
                        kind: SpaceType::UserDesktop,
                    },
                    SpaceInfo {
                        id: SpaceId(8),
                        kind: SpaceType::UserDesktop,
                    },
                ]),
                current_space: Some(SpaceId(7)),
                name: "Built-in Display".into(),
                is_active: true,
            }])
        }

        fn spaces(
            &self,
            _display: &DisplayId,
        ) -> Result<Option<Vec<spool_domain::SpaceId>>, ReadError> {
            Ok(Some(vec![SpaceId(7), SpaceId(8)]))
        }

        fn current_space(
            &self,
            _display: &DisplayId,
        ) -> Result<Option<spool_domain::SpaceId>, ReadError> {
            Ok(Some(SpaceId(7)))
        }

        fn active_space(&self) -> Result<Option<spool_domain::SpaceId>, ReadError> {
            Ok(Some(SpaceId(7)))
        }

        fn menu_bar_height(&self, _display: &DisplayId) -> Result<Option<f64>, ReadError> {
            Ok(None)
        }

        fn spaces_of_window(
            &self,
            _window: WindowId,
        ) -> Result<Option<Vec<spool_domain::SpaceId>>, ReadError> {
            Ok(None)
        }
    }

    impl spool_domain::PointerReading for FakeDesktop {
        fn pointer_location(&self) -> Result<spool_domain::Point, ReadError> {
            Ok(spool_domain::Point::new(100.0, 200.0))
        }
    }

    fn window() -> (Window, LiveWindow, WindowLimits) {
        let facts = Window {
            id: WindowId(42),
            pid: spool_domain::ProcessId(7),
            app_name: Some("Editor".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: Some(Rect::new(10.0, 20.0, 900.0, 600.0)),
        };
        let live = LiveWindow {
            window: facts.clone(),
            frame: Some(Rect::new(10.0, 20.0, 900.0, 600.0)),
            title: Some("Notes".into()),
            subrole: Some("standard".into()),
            identifier: None,
            has_titlebar: true,
            is_movable: true,
            is_resizable: true,
            is_minimized: false,
            is_full_screen: false,
            is_hidden: false,
        };
        (
            facts,
            live,
            WindowLimits {
                min_width: Some(320.0),
                min_height: Some(200.0),
                max_width: None,
                max_height: Some(1400.0),
                min_width_known: true,
                min_height_known: true,
                max_width_known: true,
                max_height_known: true,
            },
        )
    }

    #[test]
    fn daemon_absent_still_renders_local_permissions_and_windows() {
        let (window, live, limits) = window();
        let desktop = FakeDesktop {
            windows_result: Ok(vec![(window, live, limits)]),
            accessibility: true,
        };
        let output = render_status(
            &collect_local(&desktop),
            &DaemonStatus::NotRunning,
            "/tmp/test.sock",
        );
        assert!(output.contains("⚪️ Not Running"));
        assert!(output.contains("✅ Granted"));
        assert!(output.contains("⚠️ Optional (Previews)"));
        assert!(output.contains("[#42] Editor: \"Notes\""));
        assert!(output.contains("900x600 at (10, 20)"));
        assert!(output.contains("Min: 320x200 | Max: nonex1400"));
        assert!(output.contains("Displays and Spaces:"));
        assert!(output.contains("Built-in Display active [main-display]"));
        assert!(output.contains("Spaces (2): [7, 8] | Current: #7"));
        assert!(
            output.contains("Focus Display: unavailable (daemon is not running)"),
            "{output}"
        );
        assert!(!output.contains("Pointer:"));
    }

    #[test]
    fn daemon_payload_is_merged_after_local_reads() {
        let (window, live, limits) = window();
        let desktop = FakeDesktop {
            windows_result: Ok(vec![(window, live, limits)]),
            accessibility: true,
        };
        let daemon = DaemonStatus::Active(Ok(Box::new(DaemonDetails {
            version: "0.5.0".into(),
            schema: spool_ipc::RPC_SCHEMA.into(),
            tiling_enabled: true,
            effective_tiling_enabled: false,
            pause_reason: Some("stageManager".into()),
            managed_windows: "3".into(),
            focused_window: "42".into(),
            focus_display: Some("main-display".into()),
            engine_loop: None,
            hotkey_tap: None,
        })));
        let output = render_status(&collect_local(&desktop), &daemon, "/tmp/spool.sock");
        assert!(output.contains("🟢 Active (/tmp/spool.sock)"));
        assert!(output.contains("Version:         0.5.0"));
        assert!(output.contains("Schema:          spool-rpc-v1"));
        assert!(output.contains("Managed Windows: 3"));
        assert!(output.contains("User Tiling:     Enabled"));
        assert!(output.contains("Effective Tiling: Paused"));
        assert!(output.contains("Pause Reason:    stageManager"));
        assert!(
            output.contains("Focus Display: Built-in Display [main-display]"),
            "{output}"
        );
    }

    /// The daemon's own hotkey tap state decides whether global chords are
    /// intercepted at all; the CLI renders it instead of leaving the reader
    /// with the misleading local Accessibility line only.
    #[test]
    fn status_shows_the_daemon_side_hotkey_tap_state() {
        let desktop = FakeDesktop {
            windows_result: Ok(Vec::new()),
            accessibility: true,
        };
        let local = collect_local(&desktop);
        let payload_for = |tap_created: bool, with_tap_field: bool| {
            let mut data = json!({
                "version": "0.3.0",
                "schema": spool_ipc::RPC_SCHEMA,
                "tilingEnabled": true,
                "effectiveTilingEnabled": true,
                "managedWindows": "0",
                "focusedWindowID": "none",
            });
            if with_tap_field {
                data["hotkeyTapCreated"] = json!(tap_created);
                data["hotkeyLocalMonitorActive"] = json!(!tap_created);
                if !tap_created {
                    data["hotkeyTapError"] = json!("CGEventTap creation failed");
                }
            }
            data
        };

        let degraded = daemon_from_response(RPCResponse::success("1", payload_for(false, true)));
        let output = render_status(&local, &degraded, "/tmp/spool.sock");
        assert!(
            output.contains(
                "Hotkey Tap:      ❌ not created (CGEventTap creation failed, local-monitor fallback active)"
            ),
            "{output}"
        );
        assert!(output.contains("global hotkeys are inert"), "{output}");

        let healthy = daemon_from_response(RPCResponse::success("2", payload_for(true, true)));
        let output = render_status(&local, &healthy, "/tmp/spool.sock");
        assert!(output.contains("Hotkey Tap:      ✅ created"), "{output}");

        let older_daemon =
            daemon_from_response(RPCResponse::success("3", payload_for(true, false)));
        let output = render_status(&local, &older_daemon, "/tmp/spool.sock");
        assert!(!output.contains("Hotkey Tap:"), "{output}");
    }

    fn daemon_details(focus_display: Option<&str>) -> DaemonDetails {
        DaemonDetails {
            version: "0.5.0".into(),
            schema: spool_ipc::RPC_SCHEMA.into(),
            tiling_enabled: true,
            effective_tiling_enabled: true,
            pause_reason: None,
            managed_windows: "0".into(),
            focused_window: "none".into(),
            focus_display: focus_display.map(str::to_owned),
            engine_loop: None,
            hotkey_tap: None,
        }
    }

    /// The focus display comes from the daemon; an absent answer stays
    /// unavailable instead of being filled in with the main or active display.
    #[test]
    fn status_reports_the_daemon_focus_display_without_guessing() {
        let desktop = FakeDesktop {
            windows_result: Ok(Vec::new()),
            accessibility: true,
        };
        let local = collect_local(&desktop);

        let missing = DaemonStatus::Active(Ok(Box::new(daemon_details(None))));
        let output = render_status(&local, &missing, "/tmp/spool.sock");
        assert!(
            output.contains("Focus Display: unavailable (daemon reported no focus display)"),
            "{output}"
        );

        let unlisted = DaemonStatus::Active(Ok(Box::new(daemon_details(Some("gone")))));
        let output = render_status(&local, &unlisted, "/tmp/spool.sock");
        assert!(
            output.contains("Focus Display: [gone] (not in the current display inventory)"),
            "{output}"
        );
    }

    fn status_display(
        id: &str,
        name: &str,
        active: bool,
        current: u64,
        listed: Vec<u64>,
    ) -> StatusDisplay {
        StatusDisplay {
            display: DisplayInfo {
                id: DisplayId(id.into()),
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
                menu_bar_height: 25.0,
                spaces: Some(
                    listed
                        .iter()
                        .map(|id| SpaceInfo {
                            id: SpaceId(*id),
                            kind: SpaceType::UserDesktop,
                        })
                        .collect(),
                ),
                current_space: Some(SpaceId(current)),
                name: name.into(),
                is_active: active,
            },
            spaces: Ok(Some(listed.into_iter().map(SpaceId).collect())),
            current_space: Ok(Some(SpaceId(current))),
        }
    }

    /// Every display gets its own count and current Space, and the focus
    /// display is named from the daemon answer.
    #[test]
    fn status_summarizes_each_fake_display_and_names_the_focus_display() {
        let local = LocalStatus {
            permissions: PermissionStatus {
                accessibility_granted: true,
                screen_capture_granted: false,
            },
            displays: Ok(vec![
                status_display("left", "Left", true, 1, vec![1]),
                status_display("right", "Right", false, 2, vec![2, 3]),
            ]),
            windows: Ok(Vec::new()),
        };
        let daemon = DaemonStatus::Active(Ok(Box::new(daemon_details(Some("right")))));

        let output = render_status(&local, &daemon, "/tmp/spool.sock");
        assert!(output.contains("Left active [left]"), "{output}");
        assert!(output.contains("Spaces (1): [1] | Current: #1"), "{output}");
        assert!(output.contains("  - Right [right]"), "{output}");
        assert!(
            output.contains("Spaces (2): [2, 3] | Current: #2"),
            "{output}"
        );
        assert!(output.contains("Focus Display: Right [right]"), "{output}");
    }

    #[test]
    fn accessibility_denial_is_not_rendered_as_an_empty_window_list() {
        let desktop = FakeDesktop {
            windows_result: Err(ReadError::AccessibilityDenied),
            accessibility: false,
        };
        let output = render_status(
            &collect_local(&desktop),
            &DaemonStatus::NotRunning,
            "/tmp/spool.sock",
        );
        assert!(output.contains("❌ Denied"));
        assert!(
            output.contains("Window list unavailable: Accessibility permission is not granted")
        );
        assert!(!output.contains("No visible application windows detected"));
    }

    #[test]
    fn a_real_empty_window_list_keeps_its_original_message() {
        let desktop = FakeDesktop {
            windows_result: Ok(Vec::new()),
            accessibility: true,
        };
        let output = render_status(
            &collect_local(&desktop),
            &DaemonStatus::NotRunning,
            "/tmp/spool.sock",
        );
        assert!(output.contains("No visible application windows detected"));
        assert!(!output.contains("Window list unavailable"));
    }

    #[test]
    fn daemon_engine_loop_metrics_are_parsed_and_rendered() {
        let desktop = FakeDesktop {
            windows_result: Ok(Vec::new()),
            accessibility: true,
        };
        let response = RPCResponse::success(
            "status",
            json!({
                "version": "0.3.0",
                "schema": "spool-rpc-v1",
                "tilingEnabled": true,
                "managedWindows": "4",
                "focusedWindowID": "42",
                "engineLoop": {
                    "targetHz": 60,
                    "actualHz": 59.5,
                    "completedLoops": 120,
                    "overrunLoops": 3,
                    "lastFrameMilliseconds": 12.5,
                    "maxFrameMilliseconds": 31.25,
                    "maxFrameMillisecondsScope": "daemonLifetime",
                    "dirtyReasonCounts": {
                        "windowAppeared": 2,
                        "windowVanished": 1
                    },
                    "completedReconciles": 7
                }
            }),
        );

        let daemon = super::daemon_from_response(response);
        match &daemon {
            DaemonStatus::Active(Ok(details)) => {
                let engine_loop = details.engine_loop.as_ref().expect("engine loop metrics");
                assert_eq!(engine_loop.target_hz, 60);
                assert_eq!(engine_loop.actual_hz, 59.5);
                assert_eq!(engine_loop.completed_loops, 120);
                assert_eq!(engine_loop.overrun_loops, 3);
                assert_eq!(engine_loop.max_frame_milliseconds_scope, "daemonLifetime");
                assert_eq!(
                    engine_loop.dirty_reason_counts.get("windowAppeared"),
                    Some(&2)
                );
                assert_eq!(engine_loop.completed_reconciles, 7);
            }
            other => panic!("unexpected daemon status: {other:?}"),
        }

        let output = render_status(&collect_local(&desktop), &daemon, "/tmp/spool.sock");
        assert!(output.contains("Engine Loop:"));
        assert!(
            output.contains("60.0 Hz target / 59.5 Hz actual"),
            "{output}"
        );
        assert!(output.contains("Loop Overruns:"));
        assert!(output.contains("Max Loop Time:"));
        assert!(output.contains("31.25 ms"));
        assert!(output.contains("daemon lifetime"), "{output}");
        assert!(output.contains("Completed Reconciles: 7"), "{output}");
    }

    #[test]
    fn daemon_payload_without_engine_loop_still_renders_existing_status_fields() {
        let desktop = FakeDesktop {
            windows_result: Ok(Vec::new()),
            accessibility: true,
        };
        let response = RPCResponse::success(
            "status",
            json!({
                "version": "0.2.0",
                "schema": "spool-rpc-v1",
                "tilingEnabled": false,
                "managedWindows": "7",
                "focusedWindowID": "none"
            }),
        );

        let daemon = super::daemon_from_response(response);
        let output = render_status(&collect_local(&desktop), &daemon, "/tmp/spool.sock");

        assert!(output.contains("Version:         0.2.0"));
        assert!(output.contains("Managed Windows: 7"));
        assert!(output.contains("Effective Tiling: Paused"));
        assert!(output.contains("Pause Reason:    none"));
        assert!(!output.contains("Engine Loop:"));
    }

    #[test]
    fn stage_manager_pause_fields_preserve_the_user_tiling_intent() {
        let response = RPCResponse::success(
            "status",
            json!({
                "version": "0.3.0",
                "schema": "spool-rpc-v1",
                "tilingEnabled": true,
                "effectiveTilingEnabled": false,
                "pauseReason": "stageManager",
                "managedWindows": "2",
                "focusedWindowID": "none"
            }),
        );

        match super::daemon_from_response(response) {
            DaemonStatus::Active(Ok(details)) => {
                assert!(details.tiling_enabled);
                assert!(!details.effective_tiling_enabled);
                assert_eq!(details.pause_reason.as_deref(), Some("stageManager"));
            }
            other => panic!("unexpected daemon status: {other:?}"),
        }
    }

    #[test]
    fn older_engine_loop_payload_defaults_new_diagnostic_fields() {
        let response = RPCResponse::success(
            "status",
            json!({
                "version": "0.3.0",
                "tilingEnabled": true,
                "managedWindows": "4",
                "focusedWindowID": "none",
                "engineLoop": {
                    "targetHz": 60,
                    "actualHz": 59.5,
                    "completedLoops": 120,
                    "overrunLoops": 3,
                    "lastFrameMilliseconds": 12.5,
                    "maxFrameMilliseconds": 31.25
                }
            }),
        );

        match super::daemon_from_response(response) {
            DaemonStatus::Active(Ok(details)) => {
                let engine_loop = details.engine_loop.as_ref().expect("engine loop metrics");
                assert_eq!(engine_loop.max_frame_milliseconds_scope, "daemonLifetime");
                assert!(engine_loop.dirty_reason_counts.is_empty());
                assert_eq!(engine_loop.completed_reconciles, 0);
            }
            other => panic!("unexpected daemon status: {other:?}"),
        }
    }

    #[test]
    fn daemon_payload_parser_accepts_numeric_window_counts() {
        let response = RPCResponse::success(
            "status",
            json!({
                "version": "0.5.0",
                "tilingEnabled": false,
                "managedWindows": 7,
                "focusedWindowID": "none"
            }),
        );
        match super::daemon_from_response(response) {
            DaemonStatus::Active(Ok(details)) => {
                assert_eq!(details.managed_windows, "7");
                assert!(!details.tiling_enabled);
            }
            other => panic!("unexpected daemon status: {other:?}"),
        }
    }

    #[test]
    fn status_window_keeps_layer_and_app_facts_outside_output_helpers() {
        let (window, live, limits) = window();
        let status = StatusWindow {
            id: window.id,
            app_name: window.app_name.clone(),
            layer: window.layer,
            live: Ok(Some(live)),
            limits: Ok(limits),
        };
        assert_eq!(status.id, WindowId(42));
        assert_eq!(status.app_name.as_deref(), Some("Editor"));
        assert_eq!(status.live.unwrap().unwrap().layer(), WindowLayer::Normal);
    }

    #[test]
    fn status_windows_text_prints_the_single_display_layout() {
        let output = render_windows(&single_space(vec![
            tiling_window(4, 0, true),
            floating_window(9),
        ]));
        assert!(output.contains("Dump (schema spool-rpc-v1)"), "{output}");
        assert!(output.contains("Display main \"Main\""), "{output}");
        assert!(output.contains("Space #1"), "{output}");
        assert!(
            output.contains("#4") && output.contains("tiling"),
            "{output}"
        );
        assert!(
            output.contains("#9") && output.contains("floating"),
            "{output}"
        );
        assert!(output.contains("layout=0,25 960x1055"), "{output}");
    }

    #[test]
    fn status_windows_text_prints_both_fake_displays_and_unowned_spaces() {
        let output = render_windows(&dual_display_snapshot());
        assert!(output.contains("Display left \"Left\""), "{output}");
        assert!(output.contains("Display right \"Right\""), "{output}");
        assert!(output.contains("Space #1"), "{output}");
        assert!(output.contains("Space #2"), "{output}");
        assert!(
            output.contains("Unowned Spaces (no display lists them)"),
            "{output}"
        );
        assert!(output.contains("live=[]"), "{output}");
    }

    #[test]
    fn status_json_keeps_daemon_keys_and_appends_the_layout_snapshot() {
        let payload = json!({
            "daemon": "running",
            "version": "0.5.0",
            "schema": "spool-rpc-v1",
            "tilingEnabled": true,
            "managedWindows": "2",
            "focusedWindowID": "4",
            "focusDisplayID": "main",
        });
        let daemon = DaemonStatus::Active(Ok(Box::new(daemon_details(Some("main")))));

        let json = render_status_json(
            Some(payload.clone()),
            &daemon,
            Some(&single_space(vec![
                tiling_window(4, 0, true),
                floating_window(9),
            ])),
        )
        .unwrap();
        for (key, value) in payload.as_object().unwrap() {
            assert_eq!(&json[key], value, "status key '{key}' changed");
        }
        let windows = &json["windows"];
        assert_eq!(windows["schema"], "spool-rpc-v1");
        assert_eq!(windows["displays"][0]["display_id"], "main");
        assert_eq!(windows["displays"][0]["spaces"][0]["owner_rule"], "showing");
        assert_eq!(
            windows["displays"][0]["spaces"][0]["windows"][0]["window_id"],
            4
        );
        assert_eq!(
            windows["displays"][0]["spaces"][0]["windows"][1]["layer"],
            "floating"
        );
    }

    #[test]
    fn status_json_with_windows_reports_both_fake_displays_and_ownership() {
        let daemon = DaemonStatus::Active(Ok(Box::new(daemon_details(Some("left")))));
        let json = render_status_json(
            Some(json!({"daemon": "running"})),
            &daemon,
            Some(&dual_display_snapshot()),
        )
        .unwrap();
        let windows = &json["windows"];
        assert_eq!(windows["displays"].as_array().unwrap().len(), 2);
        assert_eq!(windows["displays"][0]["display_id"], "left");
        assert_eq!(windows["displays"][1]["display_id"], "right");
        assert_eq!(windows["unowned_spaces"].as_array().unwrap().len(), 1);
        assert!(windows["unowned_spaces"][0]["display_id"].is_null());
        assert!(
            windows["unowned_spaces"][0]["windows"][0]["live_spaces"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn status_json_without_windows_keeps_the_existing_status_payload() {
        let daemon = DaemonStatus::Active(Ok(Box::new(daemon_details(Some("main")))));
        let json = render_status_json(
            Some(json!({"daemon": "running", "version": "0.5.0"})),
            &daemon,
            None,
        )
        .unwrap();
        assert!(json.get("windows").is_none());
        assert_eq!(json["daemon"], "running");
        assert_eq!(json["version"], "0.5.0");
    }

    #[test]
    fn status_json_states_a_missing_or_failed_daemon_explicitly() {
        let not_running = render_status_json(None, &DaemonStatus::NotRunning, None).unwrap();
        assert_eq!(not_running["daemon"], "notRunning");

        let failed = render_status_json(
            None,
            &DaemonStatus::Active(Err("socket timeout".into())),
            None,
        )
        .unwrap();
        assert_eq!(failed["daemon"], "running");
        assert_eq!(failed["statusError"], "socket timeout");
    }
}
