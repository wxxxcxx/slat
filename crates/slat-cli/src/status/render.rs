use super::types::{DaemonStatus, LocalStatus, StatusDisplay};
use slat_ipc::DumpSnapshot;
use slat_platform_api::legacy::{ReadError, WindowLimits};
use std::fmt::Write;

/// `status --windows` prints the `dump` RPC snapshot exactly as the removed
/// standalone command did; the renderer lives in `dump` because the RPC keeps
/// its name for probes and real-machine regression.
pub(crate) fn render_windows(snapshot: &DumpSnapshot) -> String {
    crate::dump::render_dump(snapshot)
}

/// `status --json` keeps every daemon status key the RPC returns at the top
/// level. `--windows` adds the layout snapshot under `windows`, so the dump
/// JSON structure (displays, Spaces, windows, ownership) is unchanged inside
/// that value.
pub(crate) fn render_status_json(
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

pub(crate) fn render_status(
    local: &LocalStatus,
    daemon: &DaemonStatus,
    socket_path: &str,
) -> String {
    let mut output = String::new();
    writeln!(output, "========================================").unwrap();
    writeln!(output, "  Slat System & Daemon Status          ").unwrap();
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
                "Daemon State (via Local IPC):      ⚪️ Not Running (start with 'slat run')"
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
                        concat!(
                            "  - Hotkey Tap:      ❌ not created ({}, {}) — global ",
                            "hotkeys are inert; grant Accessibility to the daemon binary, it ",
                            "recovers without a restart",
                        ),
                        error, fallback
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

fn format_rect(rect: slat_platform_api::legacy::Rect) -> String {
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
