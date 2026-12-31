use super::floating::{
    floating_contains_window, json_contains_window_id, require_window_absent_from_space,
    space_entry, tree_contains_focused_window, tree_window_ids,
};
use super::probe::DisplayMoveTarget;
use crate::restore_probes::send_probe_rpc;
use crate::*;

pub(super) struct TiledDisplayMoveCycle<'a> {
    pub(super) label: &'a str,
    pub(super) target_request_id: &'a str,
    pub(super) restore_request_id: &'a str,
    pub(super) target: DisplayMoveTarget<'a>,
    pub(super) restore_target: DisplayMoveTarget<'a>,
    pub(super) source_display: &'a slat_platform_api::legacy::DisplayInfo,
    pub(super) target_display: &'a slat_platform_api::legacy::DisplayInfo,
    pub(super) daemon_log: &'a Path,
    pub(super) source_space: slat_platform_api::legacy::SpaceId,
    pub(super) target_space: slat_platform_api::legacy::SpaceId,
}

pub(super) fn display_move_parameters(
    target: DisplayMoveTarget<'_>,
    follow: bool,
) -> serde_json::Value {
    match target {
        DisplayMoveTarget::Direction(direction) => serde_json::json!({
            "direction": direction.as_str(),
            "follow": follow.to_string(),
        }),
        DisplayMoveTarget::Id(display_id) => serde_json::json!({
            "displayId": display_id.0,
            "follow": follow.to_string(),
        }),
    }
}

pub(super) fn call_probe_rpc(
    socket: &Path,
    id: &str,
    method: &str,
    params: Option<serde_json::Value>,
) -> Result<serde_json::Value, ProbeFailure> {
    let mut request = serde_json::json!({"id": id, "method": method});
    if let Some(params) = params {
        request["params"] = params;
    }
    let payload = serde_json::to_string(&request)
        .map_err(|error| ProbeFailure::Failed(format!("encode {method} RPC: {error}")))?;
    let response = send_probe_rpc(socket, &payload, Duration::from_secs(12))?;
    let value: serde_json::Value = serde_json::from_str(&response).map_err(|error| {
        ProbeFailure::Failed(format!(
            "{method} returned malformed RPC JSON: {error}: {response}"
        ))
    })?;
    if value["success"].as_bool() != Some(true) {
        return Err(ProbeFailure::Failed(format!(
            "{method} RPC failed: {} ({response})",
            value["error"].as_str().unwrap_or("unknown error")
        )));
    }
    Ok(value["data"].clone())
}

pub(super) fn require_outcome(
    data: &serde_json::Value,
    expected: &str,
    operation: &str,
) -> Result<(), ProbeFailure> {
    if data["outcome"].as_str() == Some(expected) {
        return Ok(());
    }
    Err(ProbeFailure::Failed(format!(
        "{operation} returned {} instead of {expected}: {data}",
        data["outcome"]
    )))
}

pub(super) fn run_tiled_display_move_cycle(
    desktop: &SystemDesktop,
    socket: &Path,
    window_id: WindowId,
    sibling_window_id: WindowId,
    cycle: TiledDisplayMoveCycle<'_>,
) -> Result<(), ProbeFailure> {
    let target_label = format!("{} target", cycle.label);
    let moved = call_probe_rpc(
        socket,
        cycle.target_request_id,
        "moveContainerToDisplay",
        Some(display_move_parameters(cycle.target, true)),
    )
    .map_err(|error| with_daemon_log(error, cycle.daemon_log))?;
    require_outcome(&moved, "moved", &target_label)?;
    wait_for_follow_agreement(
        desktop,
        socket,
        window_id,
        cycle.target_space,
        &target_label,
    )?;
    let target_tree = call_probe_rpc(
        socket,
        &format!("{}-tree", cycle.target_request_id),
        "tree",
        None,
    )?;
    verify_tiled_window_chain(
        &target_tree,
        cycle.target_space,
        &[window_id],
        window_id,
        &target_label,
    )?;
    require_window_absent_from_space(&target_tree, cycle.source_space, window_id, &target_label)?;
    require_window_in_tiled_space(
        &target_tree,
        cycle.source_space,
        sibling_window_id,
        &target_label,
    )?;

    let restore_label = format!("{} restore", cycle.label);
    let restored = call_probe_rpc(
        socket,
        cycle.restore_request_id,
        "moveContainerToDisplay",
        Some(display_move_parameters(cycle.restore_target, true)),
    )
    .map_err(|error| with_daemon_log(error, cycle.daemon_log))?;
    require_outcome(&restored, "moved", &restore_label)?;
    wait_for_follow_agreement(
        desktop,
        socket,
        window_id,
        cycle.source_space,
        &restore_label,
    )?;
    let restore_tree = call_probe_rpc(
        socket,
        &format!("{}-tree", cycle.restore_request_id),
        "tree",
        None,
    )?;
    verify_tiled_window_chain(
        &restore_tree,
        cycle.source_space,
        &[window_id, sibling_window_id],
        window_id,
        &restore_label,
    )?;
    require_window_absent_from_space(&restore_tree, cycle.target_space, window_id, &restore_label)?;

    let active = desktop
        .active_space()
        .map_err(|error| ProbeFailure::Failed(format!("{restore_label} active Space: {error}")))?;
    if active != Some(cycle.source_space) {
        return Err(ProbeFailure::Failed(format!(
            "{restore_label} left active Space {:?} instead of #{}",
            active, cycle.source_space.0
        )));
    }
    let source_display_id = &cycle.source_display.id;
    let target_display_id = &cycle.target_display.id;
    probe_log!(
        "container_display_move_cycle=passed label:{} window:{} source:{} target:{} \
         reverse:{} source_display:{} target_display:{}",
        cycle.label,
        window_id.0,
        cycle.source_space.0,
        cycle.target_space.0,
        matches!(cycle.restore_target, DisplayMoveTarget::Direction(_)),
        source_display_id.0,
        target_display_id.0
    );
    Ok(())
}

fn with_daemon_log(error: ProbeFailure, daemon_log: &Path) -> ProbeFailure {
    let log = fs::read_to_string(daemon_log).unwrap_or_default();
    ProbeFailure::Failed(format!("{error:?}; daemon log: {log}"))
}

fn wait_for_follow_agreement(
    desktop: &SystemDesktop,
    socket: &Path,
    window_id: WindowId,
    expected_space: slat_platform_api::legacy::SpaceId,
    label: &str,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let expected_id = window_id.0.to_string();
    loop {
        let actual_focus = desktop
            .focused_window()
            .map_err(|error| ProbeFailure::Failed(format!("{label} AX focus readback: {error}")))?
            .map(|window| window.id());
        let membership = desktop
            .spaces_of_window(window_id)
            .map_err(|error| ProbeFailure::Failed(format!("window Space readback: {error}")))?;
        let status = call_probe_rpc(socket, "display-move-status", "status", None)?;
        let daemon_focus = status["focusedWindowID"].as_str();
        let in_expected_space = membership
            .as_ref()
            .is_some_and(|spaces| spaces.as_slice() == [expected_space]);
        if actual_focus == Some(window_id)
            && in_expected_space
            && daemon_focus == Some(expected_id.as_str())
        {
            probe_log!(
                "container_display_move_follow=passed label:{} window:{} space:{} ax_focus:{} daemon_focus:{}",
                label,
                window_id.0,
                expected_space.0,
                window_id.0,
                expected_id
            );
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "{label} did not agree on focus: expected window #{} exclusively in Space #{}, \
                 actual AX focus={actual_focus:?}, membership={membership:?}, daemon status={status}",
                window_id.0, expected_space.0
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

pub(super) fn verify_tiled_window_chain(
    tree: &serde_json::Value,
    expected_space: slat_platform_api::legacy::SpaceId,
    window_ids: &[WindowId],
    focused_window_id: WindowId,
    label: &str,
) -> Result<(), ProbeFailure> {
    let target = space_entry(tree, expected_space, label)?;
    let focused = focused_window_id.0.to_string();
    let current = target["current"].as_bool() == Some(true);
    if !current || !tree_contains_focused_window(&target["tree"], &focused) {
        return Err(ProbeFailure::Failed(format!(
            "{label} must leave window #{} focused in Space #{}'s current Window Chain: {tree}",
            focused_window_id.0, expected_space.0
        )));
    }
    for window_id in window_ids {
        let window = window_id.0.to_string();
        if !json_contains_window_id(&target["tree"], &window)
            || floating_contains_window(&target["floating"], &window)
        {
            return Err(ProbeFailure::Failed(format!(
                "{label} must keep window #{} in Space #{}'s tiled Window Chain: {tree}",
                window_id.0, expected_space.0
            )));
        }
    }
    let actual_order = tree_window_ids(&target["tree"]);
    if actual_order != window_ids {
        return Err(ProbeFailure::Failed(format!(
            "{label} restored the wrong Window Chain order: expected {window_ids:?}, got {actual_order:?}: {tree}"
        )));
    }
    Ok(())
}

pub(super) fn require_window_in_tiled_space(
    tree: &serde_json::Value,
    expected_space: slat_platform_api::legacy::SpaceId,
    window_id: WindowId,
    label: &str,
) -> Result<(), ProbeFailure> {
    let entry = space_entry(tree, expected_space, label)?;
    let window = window_id.0.to_string();
    if !json_contains_window_id(&entry["tree"], &window)
        || floating_contains_window(&entry["floating"], &window)
    {
        return Err(ProbeFailure::Failed(format!(
            "{label} did not leave window #{} in Space #{}'s tiled Window Chain: {tree}",
            window_id.0, expected_space.0
        )));
    }
    Ok(())
}
