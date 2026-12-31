use crate::*;

#[cfg(test)]
#[derive(Debug)]
pub(super) struct SplitSnapshot {
    pub(super) root: serde_json::Value,
    pub(super) window_ids: Vec<WindowId>,
}

#[cfg(test)]
pub(super) fn split_snapshot(
    payload: &serde_json::Value,
    space: slat_platform_api::legacy::SpaceId,
) -> Result<SplitSnapshot, ProbeFailure> {
    let root = space_tree(payload, space).ok_or_else(|| {
        ProbeFailure::Failed(format!("Space #{} has no split tree: {payload}", space.0))
    })?;
    if root["kind"] != "split" {
        return Err(ProbeFailure::Failed(format!(
            "Space #{} tree root is not a split: {root}",
            space.0
        )));
    }
    let children = root["children"]
        .as_array()
        .ok_or_else(|| ProbeFailure::Failed(format!("split tree root has no children: {root}")))?;
    if children.len() != 2 || children.iter().any(|child| child["kind"] != "leaf") {
        return Err(ProbeFailure::Failed(format!(
            "expected an exact two-leaf split, got: {root}"
        )));
    }
    let window_ids = children
        .iter()
        .map(|child| {
            child["windowId"]
                .as_str()
                .and_then(|value| value.parse::<u32>().ok())
                .map(WindowId)
                .ok_or_else(|| ProbeFailure::Failed(format!("split leaf has no WindowID: {child}")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut sorted_ids = window_ids.clone();
    sorted_ids.sort_unstable();
    sorted_ids.dedup();
    if sorted_ids.len() != window_ids.len() {
        return Err(ProbeFailure::Failed(format!(
            "split leaves repeat a WindowID: {root}"
        )));
    }
    Ok(SplitSnapshot {
        root: root.clone(),
        window_ids,
    })
}

pub(super) fn require_window_set(
    actual: &[WindowId],
    expected: &[WindowId; 2],
    label: &str,
) -> Result<(), ProbeFailure> {
    let mut actual = actual.to_vec();
    let mut expected = expected.to_vec();
    actual.sort_unstable();
    expected.sort_unstable();
    if actual == expected {
        Ok(())
    } else {
        Err(ProbeFailure::Failed(format!(
            "{label} windows mismatch: expected {expected:?}, got {actual:?}"
        )))
    }
}

pub(super) fn tree_window_ids(
    payload: &serde_json::Value,
    space: slat_platform_api::legacy::SpaceId,
) -> Result<Vec<WindowId>, ProbeFailure> {
    fn visit(node: &serde_json::Value, output: &mut Vec<WindowId>) {
        if let Some(window_id) = node["windowId"]
            .as_str()
            .and_then(|value| value.parse::<u32>().ok())
        {
            output.push(WindowId(window_id));
            return;
        }
        for child in node["children"].as_array().into_iter().flatten() {
            visit(child, output);
        }
    }

    let mut output = Vec::new();
    if let Some(tree) = space_tree(payload, space) {
        visit(tree, &mut output);
    }
    Ok(output)
}

pub(super) fn require_tree_windows(
    payload: &serde_json::Value,
    space: slat_platform_api::legacy::SpaceId,
    expected: &[WindowId],
    label: &str,
) -> Result<(), ProbeFailure> {
    let mut actual = tree_window_ids(payload, space)?;
    let mut expected = expected.to_vec();
    actual.sort_unstable();
    expected.sort_unstable();
    if actual == expected {
        Ok(())
    } else {
        Err(ProbeFailure::Failed(format!(
            "{label} window set mismatch: expected {expected:?}, got {actual:?}"
        )))
    }
}

#[cfg(test)]
fn without_focus(node: &serde_json::Value) -> serde_json::Value {
    let mut node = node.clone();
    if let Some(object) = node.as_object_mut() {
        object.remove("focused");
    }
    node
}

#[cfg(test)]
pub(super) fn require_split_inserted_without_retile(
    payload: &serde_json::Value,
    space: slat_platform_api::legacy::SpaceId,
    target_before: &serde_json::Value,
    incoming_split: &serde_json::Value,
) -> Result<(), ProbeFailure> {
    let root = space_tree(payload, space).ok_or_else(|| {
        ProbeFailure::Failed(format!(
            "Space #{} has no target tree after move: {payload}",
            space.0
        ))
    })?;
    let Some(children) = root["children"].as_array() else {
        return Err(ProbeFailure::Failed(format!(
            "target tree root is not the expected split: {root}"
        )));
    };
    if root["kind"] != "split"
        || root["ratios"] != serde_json::json!([0.5, 0.5])
        || children.len() != 2
    {
        return Err(ProbeFailure::Failed(format!(
            "target did not accept a 50/50 sibling split: {root}"
        )));
    }
    if without_focus(&children[0]) != without_focus(target_before) {
        return Err(ProbeFailure::Failed(format!(
            "target move retiled the existing target subtree: before={target_before} after={}",
            children[0]
        )));
    }
    if children[1] != *incoming_split {
        return Err(ProbeFailure::Failed(format!(
            "target move changed the incoming split subtree: expected={incoming_split} actual={}",
            children[1]
        )));
    }
    Ok(())
}

fn space_entry(
    payload: &serde_json::Value,
    space: slat_platform_api::legacy::SpaceId,
) -> Option<&serde_json::Value> {
    payload["spaces"].as_array()?.iter().find(|entry| {
        entry["spaceId"]
            .as_str()
            .and_then(|value| value.parse().ok())
            == Some(space.0)
    })
}

fn space_tree(
    payload: &serde_json::Value,
    space: slat_platform_api::legacy::SpaceId,
) -> Option<&serde_json::Value> {
    space_entry(payload, space)?
        .get("tree")
        .filter(|tree| !tree.is_null())
}

pub(super) fn require_space(
    payload: &serde_json::Value,
    space: slat_platform_api::legacy::SpaceId,
    current: bool,
    label: &str,
) -> Result<(), ProbeFailure> {
    let entry = space_entry(payload, space)
        .ok_or_else(|| ProbeFailure::Failed(format!("{label} is not initialized: {payload}")))?;
    if entry["current"] == current {
        Ok(())
    } else {
        Err(ProbeFailure::Failed(format!(
            "{label} current flag was not {current}: {entry}"
        )))
    }
}

pub(super) fn wait_for_moved_membership(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    source: slat_platform_api::legacy::SpaceId,
    target: slat_platform_api::legacy::SpaceId,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let memberships = window_ids
            .iter()
            .map(|window_id| {
                desktop.spaces_of_window(*window_id).map_err(|error| {
                    ProbeFailure::Failed(format!(
                        "window #{} Space membership: {error}",
                        window_id.0
                    ))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if memberships.iter().all(|spaces| {
            spaces
                .as_ref()
                .is_some_and(|spaces| spaces.contains(&target) && !spaces.contains(&source))
        }) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "batch membership did not move from Space #{} to #{}: {memberships:?}",
                source.0, target.0
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

pub(super) fn wait_for_active_space(
    desktop: &SystemDesktop,
    expected: slat_platform_api::legacy::SpaceId,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let active = desktop
            .active_space()
            .map_err(|error| ProbeFailure::Failed(format!("active Space readback: {error}")))?;
        if active == Some(expected) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "active Space did not become #{}; last observed {active:?}",
                expected.0
            )));
        }
        pump_main_loop(Duration::from_millis(50));
    }
}

pub(super) fn wait_for_rpc_count(
    log_path: &Path,
    method: &str,
    expected: usize,
    timeout: Duration,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + timeout;
    loop {
        let log = fs::read_to_string(log_path)
            .map_err(|error| format!("read daemon log {}: {error}", log_path.display()))?;
        let count = received_rpc_count(&log, method);
        if count == expected {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "daemon observed {count} {method} requests, expected {expected}: {log}"
            )));
        }
        thread::sleep(Duration::from_millis(25));
    }
}

pub(super) fn received_rpc_count(log: &str, method: &str) -> usize {
    log.lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| {
            let fields = event.get("fields").unwrap_or(event);
            event["stage"] == "rpc_received" && fields["method"].as_str() == Some(method)
        })
        .count()
}

pub(super) fn restore_window_membership_if_needed(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    source: slat_platform_api::legacy::SpaceId,
) {
    let needs_restore = window_ids.iter().any(|window_id| {
        desktop
            .spaces_of_window(*window_id)
            .ok()
            .flatten()
            .is_none_or(|spaces| !spaces.contains(&source))
    });
    if needs_restore {
        let _ = desktop.move_windows_to_space(window_ids, source);
    }
}
