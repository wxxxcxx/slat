use super::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_probe_daemon_with_windows, wait_for_child_exit,
    wait_for_live_socket, wait_for_log_stage,
};
use super::*;

const RECONCILE_RPC_TIMEOUT: Duration = Duration::from_secs(12);
const RECONCILE_START_TIMEOUT: Duration = Duration::from_secs(6);

pub(super) fn probe_manual_reconcile(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    root: &Path,
) -> Result<(), ProbeFailure> {
    let daemon = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let daemon_root = root.join("daemon-reconcile");
    fs::create_dir_all(&daemon_root)
        .map_err(|error| format!("create reconcile daemon dir: {error}"))?;
    let socket = probe_socket_path("reconcile");
    let mut child = spawn_probe_daemon_with_windows(&daemon, window_ids, &daemon_root, &socket)?;

    let probe_result = run_manual_reconcile(desktop, window_ids, &daemon_root, &socket);
    let quit_result = send_probe_rpc(
        &socket,
        r#"{"id":"reconcile-quit","method":"quit"}"#,
        RECONCILE_RPC_TIMEOUT,
    )
    .and_then(|response| {
        if response.contains(r#""success":true"#) {
            wait_for_child_exit(&mut child, Duration::from_secs(8))
        } else {
            Err(ProbeFailure::Failed(format!(
                "reconcile daemon quit failed: {response}"
            )))
        }
    });
    if quit_result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    probe_result.and(quit_result)
}

fn run_manual_reconcile(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    daemon_root: &Path,
    socket: &Path,
) -> Result<(), ProbeFailure> {
    wait_for_live_socket(socket, RECONCILE_START_TIMEOUT)?;
    wait_for_log_stage(
        &daemon_root.join("daemon.log"),
        "run_loop_enter",
        RECONCILE_START_TIMEOUT,
    )?;
    wait_for_initial_reconcile(socket)?;
    let initial_tree = wait_for_chain(socket, window_ids)?;
    let initial_frame =
        wait_for_stable_frame(desktop, window_ids[0], None, RECONCILE_START_TIMEOUT)?;
    let profile_set = query_layout(
        socket,
        "reconcile-profile-set",
        serde_json::json!({"operation": "profileSet", "slot": "0", "ratio": "0.37"}),
    )?;
    if profile_set["data"]["status"].as_str() != Some("applied") {
        return Err(ProbeFailure::Failed(format!(
            "reconcile probe could not set a non-default Slot Profile: {profile_set}"
        )));
    }
    let initial_order = current_tree_window_order(&initial_tree)?;
    let target_slot = if initial_order.first() == Some(&window_ids[0]) {
        window_ids.len().saturating_sub(1)
    } else {
        0
    };
    let insert = query_layout(
        socket,
        "reconcile-chain-insert",
        serde_json::json!({
            "operation": "insert",
            "windowId": window_ids[0].0.to_string(),
            "slot": target_slot.to_string(),
        }),
    )?;
    if insert["data"]["status"].as_str() != Some("inserted") {
        return Err(ProbeFailure::Failed(format!(
            "reconcile probe could not establish a non-default Window Chain order: {insert}"
        )));
    }
    let target = wait_for_stable_frame(
        desktop,
        window_ids[0],
        Some(initial_frame),
        RECONCILE_START_TIMEOUT,
    )?;
    wait_for_reconcile_quiescence(socket, Duration::from_millis(500))?;
    let before_tree = wait_for_chain(socket, window_ids)?;
    if current_tree_window_order(&before_tree)? == initial_order {
        return Err(ProbeFailure::Failed(format!(
            "reconcile probe Window Chain order did not change: {before_tree}"
        )));
    }
    let expected_profile_weight = 0.37 / (1.0 - 0.37);
    let current_root_ratio = before_tree["data"]["spaces"]
        .as_array()
        .and_then(|spaces| {
            spaces
                .iter()
                .find(|space| space["current"].as_bool() == Some(true))
        })
        .and_then(|space| space["tree"]["ratios"][0].as_f64())
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "reconcile probe could not read the non-default profile ratio: {before_tree}"
            ))
        })?;
    if (current_root_ratio - expected_profile_weight).abs() > 1e-6 {
        return Err(ProbeFailure::Failed(format!(
            "reconcile probe profileSet did not reach the Window Chain: expected {expected_profile_weight}, got {current_root_ratio}: {before_tree}"
        )));
    }
    let before_status = query_rpc(socket, "reconcile-status-before", "status")?;
    let before_reconciles = completed_reconciles(&before_status)?;
    let displaced = Rect::new(
        target.origin.x + 60.0,
        target.origin.y + 30.0,
        (target.size.width - 80.0).clamp(MIN_SIZE, MAX_SIZE),
        (target.size.height - 60.0).clamp(200.0, 700.0),
    );
    SystemWindowWriter::new()
        .place(window_ids[0], displaced, false)
        .map_err(|error| ProbeFailure::Failed(format!("set up reconcile drift: {error}")))?;

    let first = query_rpc(socket, "reconcile-first", "reconcile")?;
    require_reconcile_ran(&first, "first")?;
    if !settle_frame(desktop, window_ids[0], target, "ManualReconcile")? {
        let observed = observed_frame(desktop, window_ids[0], "ManualReconcile")?;
        return Err(ProbeFailure::Failed(format!(
            "Manual Reconcile left window #{} at {observed:?} instead of {target:?}",
            window_ids[0].0
        )));
    }

    let after_tree = query_rpc(socket, "reconcile-tree-after", "tree")?;
    if before_tree["data"]["spaces"] != after_tree["data"]["spaces"] {
        return Err(ProbeFailure::Failed(format!(
            "Manual Reconcile changed Window Chain or Slot Profile: before={before_tree} after={after_tree}"
        )));
    }
    let after_status = query_rpc(socket, "reconcile-status-after", "status")?;
    if completed_reconciles(&after_status)? != before_reconciles + 1 {
        return Err(ProbeFailure::Failed(format!(
            "helper drift was reconciled automatically or the Manual Reconcile did not run exactly once: before={before_status} after={after_status}"
        )));
    }

    let second = query_rpc(socket, "reconcile-second", "reconcile")?;
    require_reconcile_ran(&second, "second")?;
    let converged_tree = query_rpc(socket, "reconcile-tree-converged", "tree")?;
    if before_tree["data"]["spaces"] != converged_tree["data"]["spaces"] {
        return Err(ProbeFailure::Failed(format!(
            "converged Manual Reconcile changed Window Chain or Slot Profile: before={before_tree} after={converged_tree}"
        )));
    }
    let converged_status = query_rpc(socket, "reconcile-status-converged", "status")?;
    if completed_reconciles(&converged_status)? != before_reconciles + 2 {
        return Err(ProbeFailure::Failed(format!(
            "second Manual Reconcile did not run exactly once: before={before_status} after={converged_status}"
        )));
    }
    if before_status["data"]["focusedWindowID"] != converged_status["data"]["focusedWindowID"] {
        return Err(ProbeFailure::Failed(format!(
            "Manual Reconcile changed focus: before={before_status} after={converged_status}"
        )));
    }
    probe_log!(
        "manual_reconcile=ran first:ran second:ran profile:preserved chain:preserved focus:preserved target:{:.0}x{:.0} at {:.0},{:.0}",
        target.size.width,
        target.size.height,
        target.origin.x,
        target.origin.y
    );
    Ok(())
}

fn wait_for_initial_reconcile(socket: &Path) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + RECONCILE_START_TIMEOUT;
    loop {
        let status = query_rpc(socket, "reconcile-status-start", "status")?;
        if status["data"]["engineLoop"]["completedReconciles"]
            .as_u64()
            .is_some_and(|count| count > 0)
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "daemon did not complete its initial reconcile: {status}"
            )));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn wait_for_reconcile_quiescence(socket: &Path, stable_for: Duration) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + RECONCILE_START_TIMEOUT;
    let initial =
        completed_reconciles(&query_rpc(socket, "reconcile-status-quiescent", "status")?)?;
    let mut last_count = initial;
    let mut stable_since = Instant::now();
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
        let current =
            completed_reconciles(&query_rpc(socket, "reconcile-status-quiescent", "status")?)?;
        if current != last_count {
            last_count = current;
            stable_since = Instant::now();
        } else if stable_since.elapsed() >= stable_for {
            return Ok(());
        }
    }
    Err(ProbeFailure::Failed(format!(
        "daemon reconciles did not remain quiescent for {stable_for:?}"
    )))
}

fn wait_for_chain(
    socket: &Path,
    window_ids: &[WindowId],
) -> Result<serde_json::Value, ProbeFailure> {
    let deadline = Instant::now() + RECONCILE_START_TIMEOUT;
    loop {
        let tree = query_rpc(socket, "reconcile-tree-before", "tree")?;
        if window_ids
            .iter()
            .all(|window_id| json_contains_window_id(&tree["data"], &window_id.0.to_string()))
        {
            return Ok(tree);
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "daemon never adopted reconcile helper windows: {tree}"
            )));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn wait_for_stable_frame(
    desktop: &SystemDesktop,
    window_id: WindowId,
    rejected_frame: Option<Rect>,
    timeout: Duration,
) -> Result<Rect, ProbeFailure> {
    let deadline = Instant::now() + timeout;
    let mut previous = None;
    let mut stable_samples = 0;
    loop {
        let frame = observed_frame(desktop, window_id, "ManualReconcile target")?;
        if rejected_frame != Some(frame) && previous == Some(frame) {
            stable_samples += 1;
            if stable_samples >= 2 {
                return Ok(frame);
            }
        } else {
            previous = Some(frame);
            stable_samples = 0;
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "reconcile helper frame did not settle before timeout: {frame:?}"
            )));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn query_rpc(socket: &Path, id: &str, method: &str) -> Result<serde_json::Value, ProbeFailure> {
    let payload = format!(r#"{{"id":"{id}","method":"{method}"}}"#);
    let response = send_probe_rpc(socket, &payload, RECONCILE_RPC_TIMEOUT)?;
    let value: serde_json::Value = serde_json::from_str(&response).map_err(|error| {
        ProbeFailure::Failed(format!(
            "{method} RPC returned malformed JSON: {error}: {response}"
        ))
    })?;
    if value["success"].as_bool() != Some(true) {
        return Err(ProbeFailure::Failed(format!(
            "{method} RPC failed: {response}"
        )));
    }
    Ok(value)
}

fn query_layout(
    socket: &Path,
    id: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value, ProbeFailure> {
    let payload = serde_json::json!({"id": id, "method": "layout", "params": params}).to_string();
    let response = send_probe_rpc(socket, &payload, RECONCILE_RPC_TIMEOUT)?;
    let value: serde_json::Value = serde_json::from_str(&response).map_err(|error| {
        ProbeFailure::Failed(format!(
            "layout RPC returned malformed JSON: {error}: {response}"
        ))
    })?;
    if value["success"].as_bool() != Some(true) {
        return Err(ProbeFailure::Failed(format!(
            "layout RPC failed: {response}"
        )));
    }
    Ok(value)
}

fn completed_reconciles(status: &serde_json::Value) -> Result<u64, ProbeFailure> {
    status["data"]["engineLoop"]["completedReconciles"]
        .as_u64()
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "status omitted numeric engineLoop.completedReconciles: {status}"
            ))
        })
}

fn require_reconcile_ran(response: &serde_json::Value, label: &str) -> Result<(), ProbeFailure> {
    if response["data"]["status"].as_str() == Some("ran") {
        Ok(())
    } else {
        Err(ProbeFailure::Failed(format!(
            "{label} Manual Reconcile did not report ran: {response}"
        )))
    }
}

fn json_contains_window_id(value: &serde_json::Value, window_id: &str) -> bool {
    match value {
        serde_json::Value::Object(object) => object.iter().any(|(key, value)| {
            (key == "windowId" && value.as_str() == Some(window_id))
                || json_contains_window_id(value, window_id)
        }),
        serde_json::Value::Array(values) => values
            .iter()
            .any(|value| json_contains_window_id(value, window_id)),
        _ => false,
    }
}

fn current_tree_window_order(tree: &serde_json::Value) -> Result<Vec<WindowId>, ProbeFailure> {
    let root = tree["data"]["spaces"]
        .as_array()
        .and_then(|spaces| {
            spaces
                .iter()
                .find(|space| space["current"].as_bool() == Some(true))
        })
        .and_then(|space| space["tree"].as_object())
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "reconcile probe tree omitted the current Window Chain: {tree}"
            ))
        })?;
    let mut order = Vec::new();
    collect_tree_window_order(root, &mut order)?;
    Ok(order)
}

fn collect_tree_window_order(
    node: &serde_json::Map<String, serde_json::Value>,
    order: &mut Vec<WindowId>,
) -> Result<(), ProbeFailure> {
    if node.get("kind").and_then(serde_json::Value::as_str) == Some("leaf") {
        let window_id = node
            .get("windowId")
            .and_then(serde_json::Value::as_str)
            .and_then(|window_id| window_id.parse().ok())
            .map(WindowId)
            .ok_or_else(|| ProbeFailure::Failed("Window Chain leaf omitted windowId".into()))?;
        order.push(window_id);
        return Ok(());
    }
    let children = node
        .get("children")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| ProbeFailure::Failed("Window Chain split omitted children".into()))?;
    for child in children {
        let child = child
            .as_object()
            .ok_or_else(|| ProbeFailure::Failed("Window Chain child was not an object".into()))?;
        collect_tree_window_order(child, order)?;
    }
    Ok(())
}
