use super::cleanup::read_window_frame;
use super::tiled::call_probe_rpc;
use crate::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DaemonWindowSnapshot {
    focused_window_id: String,
    tiled_window_count: usize,
    floating_window_count: usize,
}

pub(super) struct FloatingRejectionState {
    frame: Rect,
    membership: Vec<slat_platform_api::legacy::SpaceId>,
    ax_focus: WindowId,
    daemon_windows: DaemonWindowSnapshot,
    tree: serde_json::Value,
    display_spaces: Vec<(
        slat_platform_api::legacy::DisplayId,
        Option<slat_platform_api::legacy::SpaceId>,
    )>,
}

pub(super) fn capture_floating_rejection_state(
    desktop: &SystemDesktop,
    socket: &Path,
    source_space: slat_platform_api::legacy::SpaceId,
    window_id: WindowId,
) -> Result<FloatingRejectionState, ProbeFailure> {
    let tree = call_probe_rpc(socket, "display-move-floating-baseline-tree", "tree", None)?;
    verify_floating_container(
        &tree,
        source_space,
        window_id,
        "floating rejection baseline",
    )?;
    let status = call_probe_rpc(
        socket,
        "display-move-floating-baseline-status",
        "status",
        None,
    )?;
    let frame = read_window_frame(desktop, window_id, "floating rejection baseline")?;
    let membership = desktop
        .spaces_of_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("floating membership: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed("floating membership is unreadable".into()))?;
    if membership.as_slice() != [source_space] {
        return Err(ProbeFailure::Failed(format!(
            "floating rejection baseline membership must be exactly Space #{}: {membership:?}",
            source_space.0
        )));
    }
    let ax_focus = desktop
        .focused_window()
        .map_err(|error| ProbeFailure::Failed(format!("floating AX focus: {error}")))?
        .map(|window| window.id())
        .ok_or_else(|| {
            ProbeFailure::Failed("floating rejection baseline has no AX focus".into())
        })?;
    if ax_focus != window_id {
        return Err(ProbeFailure::Failed(format!(
            "floating rejection baseline AX focus is {ax_focus:?}, expected #{}",
            window_id.0
        )));
    }
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("floating displays: {error}")))?;
    let display_spaces = displays
        .into_iter()
        .map(|display| (display.id, display.current_space))
        .collect::<Vec<_>>();
    if !display_spaces
        .iter()
        .any(|(_, current)| *current == Some(source_space))
    {
        return Err(ProbeFailure::Failed(format!(
            "floating rejection baseline has no display on source Space #{}: {display_spaces:?}",
            source_space.0
        )));
    }
    let daemon_windows = daemon_window_snapshot(&status)?;
    if daemon_windows.focused_window_id != window_id.0.to_string() {
        return Err(ProbeFailure::Failed(format!(
            "floating rejection baseline daemon focus is {:?}, expected #{}",
            daemon_windows.focused_window_id, window_id.0
        )));
    }
    Ok(FloatingRejectionState {
        frame,
        membership,
        ax_focus,
        daemon_windows,
        tree,
        display_spaces,
    })
}

fn daemon_window_snapshot(
    status: &serde_json::Value,
) -> Result<DaemonWindowSnapshot, ProbeFailure> {
    let focused_window_id = status["focusedWindowID"]
        .as_str()
        .ok_or_else(|| ProbeFailure::Failed("status has no focusedWindowID".into()))?
        .to_owned();
    let tiled_window_count = status["tiledWindows"]
        .as_str()
        .and_then(|count| count.parse().ok())
        .ok_or_else(|| ProbeFailure::Failed("status has invalid tiledWindows".into()))?;
    let floating_window_count = status["floatingWindows"]
        .as_str()
        .and_then(|count| count.parse().ok())
        .ok_or_else(|| ProbeFailure::Failed("status has invalid floatingWindows".into()))?;
    if tiled_window_count == 0 || floating_window_count == 0 {
        return Err(ProbeFailure::Failed(format!(
            "floating rejection baseline needs tiled and floating windows: \
             tiled={tiled_window_count}, floating={floating_window_count}"
        )));
    }
    Ok(DaemonWindowSnapshot {
        focused_window_id,
        tiled_window_count,
        floating_window_count,
    })
}

pub(super) fn verify_floating_rejection_unchanged(
    desktop: &SystemDesktop,
    socket: &Path,
    source_space: slat_platform_api::legacy::SpaceId,
    window_id: WindowId,
    label: &str,
    baseline: &FloatingRejectionState,
) -> Result<(), ProbeFailure> {
    let frame = read_window_frame(desktop, window_id, label)?;
    if !FloatingGeometry::rects_identical(frame, baseline.frame) {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed the floating frame: before={:?} after={:?}",
            baseline.frame, frame
        )));
    }
    let membership = desktop
        .spaces_of_window(window_id)
        .map_err(|error| ProbeFailure::Failed(format!("{label} membership: {error}")))?
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} membership is unreadable")))?;
    if membership != baseline.membership {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed Space membership: before={:?} after={:?}",
            baseline.membership, membership
        )));
    }
    let ax_focus = desktop
        .focused_window()
        .map_err(|error| ProbeFailure::Failed(format!("{label} AX focus: {error}")))?
        .map(|window| window.id())
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} has no AX focus")))?;
    if ax_focus != baseline.ax_focus {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed AX focus: before={:?} after={ax_focus:?}",
            baseline.ax_focus
        )));
    }
    let status = call_probe_rpc(socket, "display-move-floating-status", "status", None)?;
    let daemon_windows = daemon_window_snapshot(&status)?;
    if daemon_windows != baseline.daemon_windows {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed daemon window/focus facts: before={:?} after={daemon_windows:?}",
            baseline.daemon_windows
        )));
    }
    let tree = call_probe_rpc(socket, "display-move-floating-tree", "tree", None)?;
    verify_floating_container(&tree, source_space, window_id, label)?;
    if tree != baseline.tree {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed tree or focus ownership: before={} after={tree}",
            baseline.tree
        )));
    }
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("{label} displays: {error}")))?;
    let display_spaces = displays
        .into_iter()
        .map(|display| (display.id, display.current_space))
        .collect::<Vec<_>>();
    if display_spaces != baseline.display_spaces {
        return Err(ProbeFailure::Failed(format!(
            "{label} changed a display's current Space (follow state): before={:?} after={:?}",
            baseline.display_spaces, display_spaces
        )));
    }
    Ok(())
}

pub(super) fn verify_floating_container(
    tree: &serde_json::Value,
    expected_space: slat_platform_api::legacy::SpaceId,
    window_id: WindowId,
    label: &str,
) -> Result<(), ProbeFailure> {
    let target = space_entry(tree, expected_space, label)?;
    let window = window_id.0.to_string();
    let floating = target["floating"].as_array().is_some_and(|containers| {
        containers.iter().any(|container| {
            container["windowId"].as_str() == Some(window.as_str())
                && container["focused"].as_bool() == Some(true)
        })
    });
    if !floating
        || json_contains_window_id(&target["tree"], &window)
        || target["current"].as_bool() != Some(true)
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} did not leave the focused Floating Container current in Space #{}: {tree}",
            expected_space.0
        )));
    }
    Ok(())
}

pub(super) fn require_window_absent_from_space(
    tree: &serde_json::Value,
    space: slat_platform_api::legacy::SpaceId,
    window_id: WindowId,
    label: &str,
) -> Result<(), ProbeFailure> {
    let window = window_id.0.to_string();
    let entry = space_entry(tree, space, label)?;
    if json_contains_window_id(&entry["tree"], &window)
        || floating_contains_window(&entry["floating"], &window)
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} left window #{} in Space #{}: {tree}",
            window_id.0, space.0
        )));
    }
    Ok(())
}

pub(super) fn space_entry<'a>(
    tree: &'a serde_json::Value,
    expected_space: slat_platform_api::legacy::SpaceId,
    label: &str,
) -> Result<&'a serde_json::Value, ProbeFailure> {
    let space_id = expected_space.0.to_string();
    tree["spaces"]
        .as_array()
        .and_then(|spaces| {
            spaces
                .iter()
                .find(|space| space["spaceId"].as_str() == Some(space_id.as_str()))
        })
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "{label} tree does not contain Space #{}: {tree}",
                expected_space.0
            ))
        })
}

pub(super) fn tree_contains_focused_window(value: &serde_json::Value, window_id: &str) -> bool {
    json_contains_window(value, window_id, true)
}

pub(super) fn floating_contains_window(value: &serde_json::Value, window_id: &str) -> bool {
    value.as_array().is_some_and(|containers| {
        containers
            .iter()
            .any(|container| container["windowId"].as_str() == Some(window_id))
    })
}

pub(super) fn json_contains_window_id(value: &serde_json::Value, window_id: &str) -> bool {
    json_contains_window(value, window_id, false)
}

pub(super) fn tree_window_ids(value: &serde_json::Value) -> Vec<WindowId> {
    let mut window_ids = Vec::new();
    fn visit(value: &serde_json::Value, output: &mut Vec<WindowId>) {
        if let Some(window_id) = value["windowId"]
            .as_str()
            .and_then(|window| window.parse::<u32>().ok())
        {
            output.push(WindowId(window_id));
            return;
        }
        for child in value["children"].as_array().into_iter().flatten() {
            visit(child, output);
        }
    }
    visit(value, &mut window_ids);
    window_ids
}

fn json_contains_window(value: &serde_json::Value, window_id: &str, require_focused: bool) -> bool {
    match value {
        serde_json::Value::Object(object) => {
            let matches_window =
                object.get("windowId").and_then(|value| value.as_str()) == Some(window_id);
            let matches_focus = !require_focused
                || object.get("focused").and_then(|value| value.as_bool()) == Some(true);
            (matches_window && matches_focus)
                || object
                    .values()
                    .any(|value| json_contains_window(value, window_id, require_focused))
        }
        serde_json::Value::Array(values) => values
            .iter()
            .any(|value| json_contains_window(value, window_id, require_focused)),
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_) => false,
    }
}
