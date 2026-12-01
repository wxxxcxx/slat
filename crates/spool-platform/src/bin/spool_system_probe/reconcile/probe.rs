use super::observe::{
    ManualReconcileReply, completed_reconciles, current_tree_window_order, query_layout, query_rpc,
    wait_for_chain, wait_for_drift, wait_for_initial_reconcile, wait_for_reconcile_convergence,
    wait_for_reconcile_quiescence, wait_for_stable_frame,
};
use super::space::{capture_failure_dump, normalize_reconcile_space};
use crate::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_probe_daemon_with_windows, wait_for_child_exit,
    wait_for_live_socket, wait_for_log_stage,
};
use crate::*;

pub(super) const RECONCILE_RPC_TIMEOUT: Duration = Duration::from_secs(12);
pub(super) const RECONCILE_START_TIMEOUT: Duration = Duration::from_secs(6);
pub(super) const RECONCILE_CONVERGENCE_POLLS: usize = 40;
pub(super) const RECONCILE_CONVERGENCE_INTERVAL: Duration = Duration::from_millis(50);

pub(crate) fn probe_manual_reconcile(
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
    // The temporary daemon only chains the Space that is current when it
    // boots, so a fixture split across Spaces must be repaired or refused
    // before the daemon starts, not diagnosed after a six second wait.
    normalize_reconcile_space(desktop, window_ids)?;
    let socket = probe_socket_path("reconcile");
    let mut child = spawn_probe_daemon_with_windows(&daemon, window_ids, &daemon_root, &socket)?;

    let probe_result = run_manual_reconcile(desktop, window_ids, &daemon_root, &socket);
    if probe_result.is_err() {
        capture_failure_dump(&socket, &daemon_root);
    }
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

/// The single Space every helper belongs to, or the split that prevents one.
///
/// A helper with no readable Space, or helpers spread over more than one
/// Space, cannot be chained by a daemon that only knows its current Space, so
/// the caller must repair or refuse the fixture instead of waiting for
/// adoption.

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
    let initial_tree = wait_for_chain(desktop, socket, window_ids)?;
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
    let before_tree = wait_for_chain(desktop, socket, window_ids)?;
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
            "reconcile probe profileSet did not reach the Window Chain: \
             expected {expected_profile_weight}, got {current_root_ratio}: {before_tree}"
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
    // A Manual Reconcile only proves convergence when there was drift for it
    // to correct. The write is a request, so wait for the live frame to leave
    // the target before sending the request.
    wait_for_drift(desktop, window_ids[0], target)?;
    // A reconcile that already ran would make the correction unattributable:
    // the request must be the first reconcile after the drift.
    let drift_status = query_rpc(socket, "reconcile-status-drift", "status")?;
    if completed_reconciles(&drift_status)? != before_reconciles {
        return Err(ProbeFailure::Failed(format!(
            "helper drift was reconciled automatically before the Manual Reconcile: \
             before={before_status} drift={drift_status}"
        )));
    }

    let first_reply =
        ManualReconcileReply::parse(&query_rpc(socket, "reconcile-first", "reconcile")?, "first")?;
    let after_first = wait_for_reconcile_convergence(
        desktop,
        socket,
        window_ids[0],
        target,
        before_reconciles,
        "ManualReconcile first",
    )?;
    probe_log!(
        "manual_reconcile_first={} reconciles:+{} frame:{:.0}x{:.0} at {:.0},{:.0}",
        first_reply.as_str(),
        after_first.completed_reconciles - before_reconciles,
        after_first.frame.size.width,
        after_first.frame.size.height,
        after_first.frame.origin.x,
        after_first.frame.origin.y
    );

    let after_tree = query_rpc(socket, "reconcile-tree-after", "tree")?;
    if before_tree["data"]["spaces"] != after_tree["data"]["spaces"] {
        return Err(ProbeFailure::Failed(format!(
            "Manual Reconcile changed Window Chain or Slot Profile: before={before_tree} after={after_tree}"
        )));
    }

    let second_reply = ManualReconcileReply::parse(
        &query_rpc(socket, "reconcile-second", "reconcile")?,
        "second",
    )?;
    let converged = wait_for_reconcile_convergence(
        desktop,
        socket,
        window_ids[0],
        target,
        after_first.completed_reconciles,
        "ManualReconcile second",
    )?;
    let converged_tree = query_rpc(socket, "reconcile-tree-converged", "tree")?;
    if before_tree["data"]["spaces"] != converged_tree["data"]["spaces"] {
        return Err(ProbeFailure::Failed(format!(
            "converged Manual Reconcile changed Window Chain or Slot Profile: \
             before={before_tree} after={converged_tree}"
        )));
    }
    if before_status["data"]["focusedWindowID"] != converged.status["data"]["focusedWindowID"] {
        return Err(ProbeFailure::Failed(format!(
            "Manual Reconcile changed focus: before={before_status} after={}",
            converged.status
        )));
    }
    // Every request is finished by one completed reconcile: `ran` counts
    // itself, while `retrying` is finished by the next engine loop. Extra
    // passes are recorded instead of hidden: the judgment is the target frame,
    // not the count.
    let retrying = [first_reply, second_reply]
        .into_iter()
        .filter(|reply| reply.is_retrying())
        .count();
    probe_log!(
        "manual_reconcile=converged first:{} second:{} retrying:{} retries:{} reconciles:+{} \
         profile:preserved chain:preserved focus:preserved target:{:.0}x{:.0} at {:.0},{:.0}",
        first_reply.as_str(),
        second_reply.as_str(),
        retrying,
        converged.completed_reconciles - before_reconciles - 2,
        converged.completed_reconciles - before_reconciles,
        target.size.width,
        target.size.height,
        target.origin.x,
        target.origin.y
    );
    Ok(())
}
