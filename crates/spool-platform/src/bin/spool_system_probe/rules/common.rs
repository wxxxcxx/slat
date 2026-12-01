use crate::restore_probes::send_probe_rpc;
use crate::*;

pub(super) const RULES_RPC_TIMEOUT: Duration = Duration::from_secs(5);
pub(super) const RULES_RESULT_TIMEOUT: Duration = Duration::from_secs(30);
pub(super) const RULES_START_TIMEOUT: Duration = Duration::from_secs(8);

pub(super) const SUCCESS_TITLE: &str = "Spool Rules Probe Success";
pub(super) const FAILURE_TITLE: &str = "Spool Rules Probe Failure";

pub(super) fn wait_for_initial_reconcile(socket: &Path) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + RULES_RESULT_TIMEOUT;
    while Instant::now() < deadline {
        let response = send_probe_rpc(
            socket,
            r#"{"id":"rules-initial-status","method":"status"}"#,
            RULES_RPC_TIMEOUT,
        )?;
        let value: serde_json::Value = serde_json::from_str(&response).map_err(|error| {
            ProbeFailure::Failed(format!("parse initial status: {error}: {response}"))
        })?;
        let data = value.get("data").unwrap_or(&value);
        let completed = data
            .pointer("/engineLoop/completedReconciles")
            .or_else(|| data.get("completedReconciles"))
            .and_then(|count| count.as_u64())
            .unwrap_or(0);
        if completed >= 1 {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err(ProbeFailure::Failed(
        "the rule daemon never completed its baseline reconcile".into(),
    ))
}

/// Ask the helper to create one window titled `title` and return its id.
pub(super) fn create_helper_window(root: &Path, title: &str) -> Result<WindowId, ProbeFailure> {
    let trigger = root.join("rule-create-window");
    let id_path = root.join("rule-new-window-id");
    let _ = fs::remove_file(&id_path);
    fs::write(&trigger, format!("{title}\n"))
        .map_err(|error| format!("write rule fixture trigger: {error}"))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Ok(text) = fs::read_to_string(&id_path) {
            let raw = text.trim();
            if let Ok(id) = raw.parse::<u32>() {
                let _ = fs::remove_file(&id_path);
                return Ok(WindowId(id));
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = fs::remove_file(&trigger);
    Err(ProbeFailure::Failed(format!(
        "the rule fixture helper did not create {title:?}"
    )))
}

pub(super) fn live_spaces_of(
    desktop: &SystemDesktop,
    window_id: WindowId,
) -> Result<Vec<SpaceId>, ProbeFailure> {
    match desktop.spaces_of_window(window_id) {
        Ok(Some(spaces)) => Ok(spaces),
        Ok(None) => Err(ProbeFailure::Failed(format!(
            "window #{} reported no Space membership",
            window_id.0
        ))),
        Err(error) => Err(ProbeFailure::Failed(format!(
            "window #{} Space membership read: {error}",
            window_id.0
        ))),
    }
}

/// Poll the daemon dump until the rule decision reaches the expected terminal
/// state. `target` is `(space, index)` for the success phase and `None` for
/// the failure phase, which only checks the decision and its detail.
pub(super) fn wait_for_rule_window(
    socket: &Path,
    window_id: WindowId,
    source_space: SpaceId,
    target: Option<(SpaceId, usize)>,
    expect_failed: bool,
) -> Result<serde_json::Value, ProbeFailure> {
    let deadline = Instant::now() + RULES_RESULT_TIMEOUT;
    let mut last = String::from("window absent from dump");
    let mut logged_sample = false;
    let mut logged_row = false;
    let mut last_row: Option<serde_json::Value> = None;
    while Instant::now() < deadline {
        let response = send_probe_rpc(
            socket,
            r#"{"id":"rules-dump","method":"dump"}"#,
            RULES_RPC_TIMEOUT,
        )?;
        let value: serde_json::Value = serde_json::from_str(&response).map_err(|error| {
            ProbeFailure::Failed(format!("parse rule dump: {error}: {response}"))
        })?;
        let data = value.get("data").unwrap_or(&value);
        if dump_window(data, window_id).is_none() {
            last = format!(
                "window absent; spaces:{:?} windows:{:?}",
                dump_space_ids(data),
                dump_window_ids(data)
            );
            if !logged_sample {
                logged_sample = true;
                let sample: String = response.chars().take(4000).collect();
                probe_log!("rules_dump_sample={sample}");
            }
        }
        if let Some(window) = dump_window(data, window_id) {
            let application = window
                .get("rule_application")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            let space = window.get("space_id").and_then(|value| value.as_u64());
            let slot = window.get("slot").and_then(|value| value.as_u64());
            let detail = window
                .get("rule_detail")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            last = format!(
                "application:{application} space:{space:?} slot:{slot:?} detail:{detail:?}"
            );
            if application.is_empty() && !logged_row {
                logged_row = true;
                probe_log!("rules_row_without_decision={window}");
                probe_log!("rules_decisions_at_row={:?}", dump_rule_fields(data));
            }
            last_row = Some(window.clone());
            match target {
                Some((target_space, _target_index))
                    if application == "applied"
                        && space == Some(target_space.0)
                        && slot == Some(0) =>
                {
                    return Ok(window.clone());
                }
                None if expect_failed
                    && application == "failed"
                    && space == Some(source_space.0) =>
                {
                    return Ok(window.clone());
                }
                Some(_) | None => {}
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
    if let Some(row) = &last_row {
        probe_log!("rules_last_row={row}");
    }
    Err(ProbeFailure::Failed(format!(
        "window #{} did not reach the expected rule decision; last dump row: {last}",
        window_id.0
    )))
}

pub(super) fn dump_rule_fields(
    data: &serde_json::Value,
) -> Vec<(u64, Option<String>, Option<String>)> {
    data.get("displays")
        .and_then(|displays| displays.as_array())
        .into_iter()
        .flatten()
        .flat_map(|display| {
            display
                .get("spaces")
                .and_then(|spaces| spaces.as_array())
                .into_iter()
                .flatten()
        })
        .flat_map(|space| {
            space
                .get("windows")
                .and_then(|windows| windows.as_array())
                .into_iter()
                .flatten()
        })
        .filter_map(|window| {
            Some((
                window.get("window_id")?.as_u64()?,
                window
                    .get("rule_application")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned),
                window
                    .get("rule_detail")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned),
            ))
        })
        .collect()
}

pub(super) fn log_rule_decisions(root: &Path, window_id: WindowId) {
    let Ok(log) = fs::read_to_string(root.join("daemon.log")) else {
        return;
    };
    let needle = format!("\"window\":\"{}\"", window_id.0);
    let lines = log
        .lines()
        .filter(|line| line.contains("window rule decision") || line.contains(&needle))
        .rev()
        .take(20)
        .collect::<Vec<_>>();
    for line in lines.into_iter().rev() {
        probe_log!("rules_daemon_line={line}");
    }
}

pub(super) fn dump_space_ids(data: &serde_json::Value) -> Vec<u64> {
    data.get("displays")
        .and_then(|displays| displays.as_array())
        .into_iter()
        .flatten()
        .flat_map(|display| {
            display
                .get("spaces")
                .and_then(|spaces| spaces.as_array())
                .into_iter()
                .flatten()
        })
        .filter_map(|space| space.get("id").and_then(|id| id.as_u64()))
        .collect()
}

pub(super) fn dump_window_ids(data: &serde_json::Value) -> Vec<u64> {
    data.get("displays")
        .and_then(|displays| displays.as_array())
        .into_iter()
        .flatten()
        .flat_map(|display| {
            display
                .get("spaces")
                .and_then(|spaces| spaces.as_array())
                .into_iter()
                .flatten()
        })
        .flat_map(|space| {
            space
                .get("windows")
                .and_then(|windows| windows.as_array())
                .into_iter()
                .flatten()
        })
        .filter_map(|window| window.get("window_id").and_then(|id| id.as_u64()))
        .collect()
}

pub(super) fn dump_window(
    data: &serde_json::Value,
    window_id: WindowId,
) -> Option<&serde_json::Value> {
    data.get("displays")?
        .as_array()?
        .iter()
        .flat_map(|display| {
            display
                .get("spaces")
                .and_then(|spaces| spaces.as_array())
                .into_iter()
                .flatten()
        })
        .flat_map(|space| {
            space
                .get("windows")
                .and_then(|windows| windows.as_array())
                .into_iter()
                .flatten()
        })
        .find(|window| {
            window.get("window_id").and_then(|id| id.as_u64()) == Some(window_id.0 as u64)
        })
}
