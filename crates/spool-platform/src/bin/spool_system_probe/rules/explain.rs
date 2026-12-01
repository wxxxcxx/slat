use super::common::{
    RULES_RESULT_TIMEOUT, RULES_RPC_TIMEOUT, dump_space_ids, dump_window, dump_window_ids,
    live_spaces_of,
};
use super::undo_and_disabled::RULES_MANAGED_TIMEOUT;
use crate::focus_floating_probes::read_live_window_fact;
use crate::restore_probes::send_probe_rpc;
use crate::*;

/// Write one request for the rule fixture and wait until it consumed it.
pub(super) fn control_helper_window(root: &Path, request: &str) -> Result<(), ProbeFailure> {
    let trigger = root.join("rule-create-window");
    fs::write(&trigger, format!("{request}\n"))
        .map_err(|error| format!("write rule fixture request {request:?}: {error}"))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if !trigger.exists() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err(ProbeFailure::Failed(format!(
        "the rule fixture never consumed {request:?}"
    )))
}

/// One helper window's current AX facts without waiting for the shared
/// snapshot generation.
///
/// The probe creates windows after its last snapshot commit, so
/// `WindowReading::live_window` would report them absent. The CG inventory
/// plus `live_window_facts` is the generation-free read the daemon's appeared
/// fast path uses.
pub(super) fn helper_live_window(
    desktop: &SystemDesktop,
    window_id: WindowId,
) -> Result<Option<spool_domain::LiveWindow>, ProbeFailure> {
    let fact = read_live_window_fact(desktop, window_id)
        .map_err(|error| ProbeFailure::Failed(format!("window #{} facts: {error}", window_id.0)))?;
    Ok(fact.facts().cloned())
}

pub(super) fn wait_for_helper_minimized(
    desktop: &SystemDesktop,
    window_id: WindowId,
    expected: bool,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last = String::from("no readable window facts");
    while Instant::now() < deadline {
        let fact = read_live_window_fact(desktop, window_id).map_err(|error| {
            ProbeFailure::Failed(format!("window #{} facts: {error}", window_id.0))
        })?;
        match fact.facts() {
            Some(live) if live.is_minimized == expected => return Ok(()),
            Some(live) => last = format!("is_minimized={}", live.is_minimized),
            None if !fact.exists() => last = "window is absent".into(),
            None => last = "the application did not answer Accessibility".into(),
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(ProbeFailure::Failed(format!(
        "window #{} never reported minimized={expected}; last: {last}",
        window_id.0
    )))
}

pub(super) fn wait_for_live_spaces(
    desktop: &SystemDesktop,
    window_id: WindowId,
    expected: &[SpaceId],
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last = Vec::new();
    while Instant::now() < deadline {
        match live_spaces_of(desktop, window_id) {
            Ok(spaces) if spaces == expected => return Ok(()),
            Ok(spaces) => last = spaces,
            Err(_) => {}
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(ProbeFailure::Failed(format!(
        "window #{} live Spaces are {last:?}, expected {expected:?}",
        window_id.0
    )))
}

pub(super) fn send_rules_explain(
    socket: &Path,
    window_id: WindowId,
) -> Result<serde_json::Value, ProbeFailure> {
    let request = format!(
        r#"{{"id":"rules-explain-{}","method":"rulesExplain","params":{{"windowId":"{}"}}}}"#,
        window_id.0, window_id.0
    );
    let response = send_probe_rpc(socket, &request, RULES_RPC_TIMEOUT)?;
    let value: serde_json::Value = serde_json::from_str(&response).map_err(|error| {
        ProbeFailure::Failed(format!("parse rules explain: {error}: {response}"))
    })?;
    Ok(value.get("data").cloned().unwrap_or(value))
}

pub(super) fn wait_for_explain(
    socket: &Path,
    window_id: WindowId,
    expected: &str,
) -> Result<serde_json::Value, ProbeFailure> {
    let deadline = Instant::now() + RULES_RESULT_TIMEOUT;
    let mut last = String::from("no report");
    while Instant::now() < deadline {
        let report = send_rules_explain(socket, window_id)?;
        let application = report
            .pointer("/decision/application")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_owned();
        if application == expected {
            return Ok(report);
        }
        last = format!("application={application:?} report={report}");
        thread::sleep(Duration::from_millis(100));
    }
    Err(ProbeFailure::Failed(format!(
        "window #{} never reported rule application {expected:?}; last: {last}",
        window_id.0
    )))
}

pub(super) fn wait_for_rule_applied(
    socket: &Path,
    window_id: WindowId,
    target_space: SpaceId,
) -> Result<serde_json::Value, ProbeFailure> {
    let deadline = Instant::now() + RULES_RESULT_TIMEOUT;
    let mut last = String::from("window absent from dump");
    while Instant::now() < deadline {
        let response = send_probe_rpc(
            socket,
            r#"{"id":"rules-adopt-dump","method":"dump"}"#,
            RULES_RPC_TIMEOUT,
        )?;
        let value: serde_json::Value = serde_json::from_str(&response).map_err(|error| {
            ProbeFailure::Failed(format!("parse adopt dump: {error}: {response}"))
        })?;
        let data = value.get("data").unwrap_or(&value);
        if let Some(window) = dump_window(data, window_id) {
            let application = window
                .get("rule_application")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            let space = window.get("space_id").and_then(|value| value.as_u64());
            last = format!("application:{application} space:{space:?}");
            if application == "applied" && space == Some(target_space.0) {
                return Ok(window.clone());
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(ProbeFailure::Failed(format!(
        "window #{} never reached applied in Space #{}; last: {last}",
        window_id.0, target_space.0
    )))
}

/// RM-RULES-004: `windowRules.enabled = false` keeps a new window out of the
/// rule pipeline across a daemon restart.

pub(super) fn wait_for_dump_window(
    socket: &Path,
    window_id: WindowId,
) -> Result<serde_json::Value, ProbeFailure> {
    let deadline = Instant::now() + RULES_MANAGED_TIMEOUT;
    let mut last = String::from("window absent from dump");
    while Instant::now() < deadline {
        let response = send_probe_rpc(
            socket,
            r#"{"id":"rules-dump-window","method":"dump"}"#,
            RULES_RPC_TIMEOUT,
        )?;
        let value: serde_json::Value = serde_json::from_str(&response).map_err(|error| {
            ProbeFailure::Failed(format!("parse rule dump: {error}: {response}"))
        })?;
        let data = value.get("data").unwrap_or(&value);
        if let Some(window) = dump_window(data, window_id) {
            return Ok(window.clone());
        }
        last = format!(
            "window absent; spaces:{:?} windows:{:?}",
            dump_space_ids(data),
            dump_window_ids(data)
        );
        thread::sleep(Duration::from_millis(100));
    }
    Err(ProbeFailure::Failed(format!(
        "window #{} never became a managed dump row; last dump: {last}",
        window_id.0
    )))
}

pub(super) fn rule_decision_logged(root: &Path, window_id: WindowId, action: &str) -> bool {
    let Ok(log) = fs::read_to_string(root.join("daemon.log")) else {
        return false;
    };
    let window_needle = format!("\"window\":\"{}\"", window_id.0);
    let action_needle = format!("\"action\":\"{action}\"");
    log.lines().any(|line| {
        line.contains("window rule decision")
            && line.contains(&window_needle)
            && line.contains(&action_needle)
    })
}
