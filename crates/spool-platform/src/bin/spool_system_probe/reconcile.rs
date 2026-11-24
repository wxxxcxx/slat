use super::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_probe_daemon_with_windows, wait_for_child_exit,
    wait_for_live_socket, wait_for_log_stage,
};
use super::*;

const RECONCILE_RPC_TIMEOUT: Duration = Duration::from_secs(12);
const RECONCILE_START_TIMEOUT: Duration = Duration::from_secs(6);
const SPACE_PRECONDITION_TIMEOUT: Duration = Duration::from_secs(3);
const SPACE_PRECONDITION_INTERVAL: Duration = Duration::from_millis(100);
const FAILURE_DUMP_ARTIFACT: &str = "reconcile-failure-dump.json";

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
fn shared_helper_space(
    membership: &[(WindowId, Vec<spool_domain::SpaceId>)],
) -> Result<spool_domain::SpaceId, String> {
    let mut spaces = Vec::new();
    for (window_id, window_spaces) in membership {
        if window_spaces.is_empty() {
            return Err(format!("helper #{} reported no Space", window_id.0));
        }
        for space in window_spaces {
            if !spaces.contains(space) {
                spaces.push(*space);
            }
        }
    }
    match spaces.as_slice() {
        [space] => Ok(*space),
        [] => Err("no helper reported a Space".into()),
        _ => Err(format!(
            "helpers are split across Spaces: {}",
            membership
                .iter()
                .map(|(window_id, window_spaces)| {
                    format!("#{} -> {:?}", window_id.0, window_spaces)
                })
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn helper_space_membership(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
) -> Result<Vec<(WindowId, Vec<spool_domain::SpaceId>)>, ProbeFailure> {
    window_ids
        .iter()
        .map(|window_id| {
            desktop
                .spaces_of_window(*window_id)
                .map(|spaces| (*window_id, spaces.unwrap_or_default()))
                .map_err(|error| {
                    ProbeFailure::Failed(format!(
                        "reconcile helper #{} Space read: {error}",
                        window_id.0
                    ))
                })
        })
        .collect()
}

fn wait_for_helper_membership(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
    accept: impl Fn(&[(WindowId, Vec<spool_domain::SpaceId>)]) -> bool,
) -> Result<Vec<(WindowId, Vec<spool_domain::SpaceId>)>, ProbeFailure> {
    let deadline = Instant::now() + SPACE_PRECONDITION_TIMEOUT;
    loop {
        let membership = helper_space_membership(desktop, window_ids)?;
        if accept(&membership) {
            return Ok(membership);
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "reconcile helper Space precondition did not settle: {membership:?}"
            )));
        }
        pump_main_loop(SPACE_PRECONDITION_INTERVAL);
    }
}

/// Make every reconcile helper live in the Space the daemon will adopt.
///
/// The helpers are created by a separate AppKit process whose
/// orderFront/activate can move the desktop to another Space mid-creation, and
/// a helper created before that switch stays behind. Normalize instead of
/// reporting "never adopted" six seconds later: activate the Space the helpers
/// share, or move a split fixture back onto the active Space.
fn normalize_reconcile_space(
    desktop: &SystemDesktop,
    window_ids: &[WindowId],
) -> Result<(), ProbeFailure> {
    let display = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("reconcile display read: {error}")))?
        .into_iter()
        .find(|display| display.is_active)
        .ok_or_else(|| ProbeFailure::Failed("reconcile probe had no active display".into()))?;
    let membership = wait_for_helper_membership(desktop, window_ids, |membership| {
        membership
            .iter()
            .all(|(_, window_spaces)| !window_spaces.is_empty())
    })?;
    match shared_helper_space(&membership) {
        Ok(target) => {
            let current = desktop
                .current_space(&display.id)
                .map_err(|error| ProbeFailure::Failed(format!("reconcile current Space: {error}")))?
                .ok_or_else(|| {
                    ProbeFailure::Failed("reconcile display reported no current Space".into())
                })?;
            if current == target {
                probe_log!(
                    "reconcile_space=current space:{} helpers:{}",
                    target.0,
                    window_ids.len()
                );
                return Ok(());
            }
            probe_log!(
                "reconcile_space=switching from:{} to:{}",
                current.0,
                target.0
            );
            match desktop.switch_space(target, &display.id) {
                SpaceSwitchOutcome::Switched | SpaceSwitchOutcome::Noop => {}
                outcome => {
                    return Err(ProbeFailure::Failed(format!(
                        "reconcile helper Space switch to #{} was {}",
                        target.0,
                        outcome.as_str()
                    )));
                }
            }
            let deadline = Instant::now() + SPACE_PRECONDITION_TIMEOUT;
            loop {
                let current = desktop.current_space(&display.id).ok().flatten();
                let active = desktop.active_space().ok().flatten();
                if current == Some(target) && active == Some(target) {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(ProbeFailure::Failed(format!(
                        "reconcile helper Space switch to #{} did not settle: current={current:?} active={active:?}",
                        target.0
                    )));
                }
                pump_main_loop(SPACE_PRECONDITION_INTERVAL);
            }
            Ok(())
        }
        Err(split) => {
            let active = desktop
                .active_space()
                .map_err(|error| ProbeFailure::Failed(format!("reconcile active Space: {error}")))?
                .ok_or_else(|| {
                    ProbeFailure::Failed("reconcile probe had no active Space".into())
                })?;
            probe_log!(
                "reconcile_space=repairing split:{} target:{}",
                split,
                active.0
            );
            match desktop.move_windows_to_space(window_ids, active) {
                spool_domain::WindowSpaceMoveOutcome::Dispatched
                | spool_domain::WindowSpaceMoveOutcome::Indeterminate => {}
                outcome => {
                    return Err(ProbeFailure::Failed(format!(
                        "reconcile helper Space split could not be repaired ({outcome:?}): {split}"
                    )));
                }
            }
            wait_for_helper_membership(
                desktop,
                window_ids,
                |membership| matches!(shared_helper_space(membership), Ok(space) if space == active),
            )?;
            probe_log!("reconcile_space=repaired space:{}", active.0);
            Ok(())
        }
    }
}

/// Persist a failure-time `dump` so the next reader can tell a daemon that
/// never chained the window from a layout command that never wrote a frame.
fn capture_failure_dump(socket: &Path, daemon_root: &Path) {
    let directory = std::env::var_os(EVIDENCE_DIR_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| daemon_root.to_path_buf());
    let response = send_probe_rpc(
        socket,
        r#"{"id":"reconcile-failure-dump","method":"dump"}"#,
        RECONCILE_RPC_TIMEOUT,
    );
    match response.and_then(|response| {
        write_failure_dump(&directory, &response)
            .map_err(|error| ProbeFailure::Failed(format!("write failure dump: {error}")))
    }) {
        Ok(path) => probe_log!("reconcile_failure_dump={}", path.display()),
        Err(error) => probe_log!("reconcile_failure_dump=unavailable error:{error:?}"),
    }
}

fn write_failure_dump(directory: &Path, contents: &str) -> std::io::Result<PathBuf> {
    fs::create_dir_all(directory)?;
    let path = directory.join(FAILURE_DUMP_ARTIFACT);
    fs::write(&path, contents)?;
    Ok(path)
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
    desktop: &SystemDesktop,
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
            // A helper left in another Space looks identical to a daemon that
            // never adopted it; name the Space facts so the next reader can
            // tell the precondition apart from an adoption defect.
            let membership = helper_space_membership(desktop, window_ids).unwrap_or_default();
            let active = desktop.active_space().ok().flatten();
            return Err(ProbeFailure::Failed(format!(
                "daemon never adopted reconcile helper windows: {tree}; active space: {active:?}; helper spaces: {membership:?}"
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

#[cfg(test)]
mod tests {
    use super::{FAILURE_DUMP_ARTIFACT, shared_helper_space, write_failure_dump};
    use spool_domain::{SpaceId, WindowId};

    #[test]
    fn helpers_in_one_space_share_it() {
        let membership = [
            (WindowId(1), vec![SpaceId(7)]),
            (WindowId(2), vec![SpaceId(7)]),
        ];

        assert_eq!(shared_helper_space(&membership), Ok(SpaceId(7)));
    }

    #[test]
    fn a_split_fixture_names_every_helper_and_space() {
        let membership = [
            (WindowId(184897), vec![SpaceId(3794)]),
            (WindowId(184898), vec![SpaceId(1)]),
        ];

        let error = shared_helper_space(&membership).unwrap_err();
        assert!(error.contains("#184897 -> [SpaceId(3794)]"), "{error}");
        assert!(error.contains("#184898 -> [SpaceId(1)]"), "{error}");
    }

    #[test]
    fn an_unreadable_helper_space_is_not_assumed() {
        let membership = [(WindowId(1), Vec::new())];

        let error = shared_helper_space(&membership).unwrap_err();
        assert!(error.contains("helper #1 reported no Space"), "{error}");
    }

    #[test]
    fn the_failure_dump_lands_in_the_evidence_directory() {
        let directory = std::env::temp_dir().join(format!(
            "spool-reconcile-dump-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default()
        ));

        let path = write_failure_dump(&directory, r#"{"success":true}"#).unwrap();

        assert_eq!(path, directory.join(FAILURE_DUMP_ARTIFACT));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            r#"{"success":true}"#
        );
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
