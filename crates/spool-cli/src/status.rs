use spool_domain::{
    DisplayAndSpaceReading, DisplayInfo, LiveWindow, PermissionReading, PermissionStatus,
    PointerReading, ReadError, WindowFilterOptions, WindowId, WindowLimits, WindowReading,
};
use spool_ipc::RPCResponse;
use std::fmt::Write;

#[derive(Debug, Clone)]
pub(super) struct LocalStatus {
    pub permissions: PermissionStatus,
    pub windows: Result<Vec<StatusWindow>, ReadError>,
    #[allow(dead_code)]
    pub displays: Result<Vec<DisplayInfo>, ReadError>,
    #[allow(dead_code)]
    pub focused_window: Result<Option<LiveWindow>, ReadError>,
    #[allow(dead_code)]
    pub pointer: Result<spool_domain::Point, ReadError>,
}

#[derive(Debug, Clone)]
pub(super) struct StatusWindow {
    pub id: WindowId,
    pub app_name: Option<String>,
    pub layer: spool_domain::WindowLayer,
    pub live: Result<Option<LiveWindow>, ReadError>,
    pub limits: Result<WindowLimits, ReadError>,
}

#[derive(Debug, Clone)]
pub(super) struct DaemonDetails {
    pub version: String,
    pub tiling_enabled: bool,
    pub managed_windows: String,
    pub focused_window: String,
}

#[derive(Debug, Clone)]
pub(super) enum DaemonStatus {
    NotRunning,
    Active(Result<DaemonDetails, String>),
}

pub(super) fn collect_local<D>(desktop: &D) -> LocalStatus
where
    D: PermissionReading + WindowReading + DisplayAndSpaceReading + PointerReading,
{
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

    LocalStatus {
        permissions: desktop.permissions(),
        windows,
        displays: desktop.displays(),
        focused_window: desktop.focused_window(),
        pointer: desktop.pointer_location(),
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
    DaemonStatus::Active(Ok(DaemonDetails {
        version: string_field(&data, "version").unwrap_or_else(|| "?".into()),
        tiling_enabled: data
            .get("tilingEnabled")
            .and_then(|value| value.as_bool())
            .unwrap_or(false),
        managed_windows: string_field(&data, "managedWindows").unwrap_or_else(|| "0".into()),
        focused_window: string_field(&data, "focusedWindowID").unwrap_or_else(|| "none".into()),
    }))
}

fn string_field(data: &serde_json::Value, key: &str) -> Option<String> {
    data.get(key).and_then(|value| match value {
        serde_json::Value::String(value) => Some(value.clone()),
        serde_json::Value::Number(value) => Some(value.to_string()),
        _ => None,
    })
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
            writeln!(
                output,
                "  - Tiling State:    {}",
                if details.tiling_enabled {
                    "Enabled"
                } else {
                    "Paused"
                }
            )
            .unwrap();
            writeln!(output, "  - Managed Windows: {}", details.managed_windows).unwrap();
            writeln!(output, "  - Focused Window:  #{}", details.focused_window).unwrap();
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

    writeln!(output, "\nActive System Displays:").unwrap();
    match &local.displays {
        Err(error) => {
            writeln!(output, "  (Display list unavailable: {error})").unwrap();
        }
        Ok(displays) if displays.is_empty() => {
            writeln!(output, "  (No active displays detected)").unwrap();
        }
        Ok(displays) => {
            for display in displays {
                writeln!(
                    output,
                    "  - [{}] {}: Frame: {} | Visible: {} | Menu bar: {}",
                    display.id.0,
                    display.name,
                    format_rect(display.frame),
                    format_rect(display.visible_frame),
                    display.menu_bar_height as i64
                )
                .unwrap();
                let spaces = display
                    .spaces
                    .as_ref()
                    .map(|spaces| {
                        spaces
                            .iter()
                            .map(|space| format!("#{}", space.0))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_else(|| "unavailable".into());
                writeln!(
                    output,
                    "    Current Space: {} | Spaces: {}",
                    display
                        .current_space
                        .map(|space| format!("#{}", space.0))
                        .unwrap_or_else(|| "none".into()),
                    spaces
                )
                .unwrap();
            }
        }
    }
    match &local.pointer {
        Ok(pointer) => writeln!(output, "Pointer: ({:.0}, {:.0})", pointer.x, pointer.y).unwrap(),
        Err(error) => writeln!(output, "Pointer: unavailable ({error})").unwrap(),
    }
    match &local.focused_window {
        Ok(Some(window)) => writeln!(
            output,
            "Focused Window: #{} {}: \"{}\" | Layer: {}",
            window.id().0,
            window.app_name().unwrap_or("Unknown"),
            window.title.as_deref().unwrap_or("<untitled>"),
            format_layer(window.layer())
        )
        .unwrap(),
        Ok(None) => writeln!(output, "Focused Window: none").unwrap(),
        Err(error) => writeln!(output, "Focused Window: unavailable ({error})").unwrap(),
    }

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
                        writeln!(output, "    Layer: {}", format_layer(window.layer)).unwrap();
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
                        writeln!(output, "    Layer: {}", format_layer(window.layer)).unwrap();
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
                        writeln!(output, "    Layer: {}", format_layer(window.layer)).unwrap();
                    }
                }
            }
        }
    }
    writeln!(output, "========================================\n").unwrap();
    output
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
            optional_dimension(limits.min_width),
            optional_dimension(limits.min_height),
            optional_dimension(limits.max_width),
            optional_dimension(limits.max_height)
        ),
        Err(error) => format!("Min/Max unavailable ({error})"),
    }
}

fn optional_dimension(value: Option<f64>) -> String {
    value
        .map(|value| format!("{}", value as i64))
        .unwrap_or_else(|| "none".into())
}

fn format_layer(layer: spool_domain::WindowLayer) -> String {
    match layer {
        spool_domain::WindowLayer::Normal => "normal".into(),
        spool_domain::WindowLayer::Floating => "floating".into(),
        spool_domain::WindowLayer::Dock => "dock".into(),
        spool_domain::WindowLayer::MainMenu => "main-menu".into(),
        spool_domain::WindowLayer::Desktop => "desktop".into(),
        spool_domain::WindowLayer::Other(raw) => format!("other({raw})"),
    }
}

#[cfg(test)]
mod tests {
    use super::{DaemonDetails, DaemonStatus, StatusWindow, collect_local, render_status};
    use serde_json::json;
    use spool_domain::{
        DisplayAndSpaceReading, DisplayId, DisplayInfo, LiveWindow, PermissionReading,
        PermissionStatus, Point, PointerReading, ProcessId, ReadError, Rect, SpaceId, Window,
        WindowFilterOptions, WindowId, WindowLayer, WindowLimits, WindowReading, WindowSnapshot,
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
            self.windows_result
                .as_ref()
                .map(|windows| windows.first().map(|(_, live, _)| live.clone()))
                .map_err(Clone::clone)
        }

        fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
            Ok(Vec::new())
        }
    }

    impl DisplayAndSpaceReading for FakeDesktop {
        fn displays(&self) -> Result<Vec<DisplayInfo>, ReadError> {
            Ok(vec![DisplayInfo {
                id: DisplayId("main".into()),
                frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
                visible_frame: Rect::new(0.0, 25.0, 1920.0, 1030.0),
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceId(1), SpaceId(2)]),
                current_space: Some(SpaceId(1)),
                name: "Main".into(),
                is_active: true,
            }])
        }

        fn spaces(&self, _display: &DisplayId) -> Result<Option<Vec<SpaceId>>, ReadError> {
            Ok(Some(vec![SpaceId(1)]))
        }

        fn current_space(&self, _display: &DisplayId) -> Result<Option<SpaceId>, ReadError> {
            Ok(Some(SpaceId(1)))
        }

        fn menu_bar_height(&self, _display: &DisplayId) -> Result<Option<f64>, ReadError> {
            Ok(Some(25.0))
        }

        fn active_space(&self) -> Result<Option<SpaceId>, ReadError> {
            Ok(Some(SpaceId(1)))
        }

        fn spaces_of_window(
            &self,
            _window_id: WindowId,
        ) -> Result<Option<Vec<SpaceId>>, ReadError> {
            Ok(Some(vec![SpaceId(1)]))
        }
    }

    impl PointerReading for FakeDesktop {
        fn pointer_location(&self) -> Result<Point, ReadError> {
            Ok(Point::new(100.0, 200.0))
        }
    }

    fn window() -> (Window, LiveWindow, WindowLimits) {
        let facts = Window {
            id: WindowId(42),
            pid: ProcessId(777),
            app_name: Some("Editor".into()),
            layer: WindowLayer::Normal,
            is_on_screen: true,
            snapshot: Some(WindowSnapshot {
                alpha: 1.0,
                sharing_state: 1,
                raw_layer: 0,
            }),
            cg_bounds: Some(Rect::new(10.0, 20.0, 900.0, 600.0)),
        };
        let live = LiveWindow {
            window: facts.clone(),
            frame: Some(Rect::new(10.0, 20.0, 900.0, 600.0)),
            title: Some("Notes".into()),
            subrole: Some("standard".into()),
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
        assert!(output.contains("Active System Displays:"));
        assert!(output.contains("[main] Main: Frame: 1920x1080 at (0, 0)"));
        assert!(output.contains("Current Space: #1 | Spaces: #1, #2"));
        assert!(output.contains("Pointer: (100, 200)"));
        assert!(output.contains("Focused Window: #42 Editor: \"Notes\" | Layer: normal"));
    }

    #[test]
    fn daemon_payload_is_merged_after_local_reads() {
        let (window, live, limits) = window();
        let desktop = FakeDesktop {
            windows_result: Ok(vec![(window, live, limits)]),
            accessibility: true,
        };
        let daemon = DaemonStatus::Active(Ok(DaemonDetails {
            version: "0.5.0".into(),
            tiling_enabled: true,
            managed_windows: "3".into(),
            focused_window: "42".into(),
        }));
        let output = render_status(&collect_local(&desktop), &daemon, "/tmp/spool.sock");
        assert!(output.contains("🟢 Active (/tmp/spool.sock)"));
        assert!(output.contains("Version:         0.5.0"));
        assert!(output.contains("Managed Windows: 3"));
        assert!(output.contains("[#42] Editor: \"Notes\""));
        assert!(output.contains("Layer: normal"));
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
}
