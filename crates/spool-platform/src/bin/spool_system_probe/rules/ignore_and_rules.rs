use super::common::{
    FAILURE_TITLE, RULES_RESULT_TIMEOUT, RULES_RPC_TIMEOUT, RULES_START_TIMEOUT, SUCCESS_TITLE,
    create_helper_window, dump_window, live_spaces_of, log_rule_decisions,
    wait_for_initial_reconcile, wait_for_rule_window,
};
use crate::focus_floating_probes::FrameInventory;
use crate::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_rule_probe_daemon, wait_for_child_exit,
    wait_for_live_socket, wait_for_log_stage,
};
use crate::*;

const IGNORE_TITLE: &str = "Spool Rules Probe Ignore";
const IGNORE_BUNDLE_ID: &str = "com.example.spool.system.probe";

/// RM-RULES-002: an `ignore` rule keeps a real helper window unmanaged, and
/// matching it by per-pid `bundleId` proves the real bundle-id read.
pub(crate) fn probe_window_rule_ignore(
    desktop: &SystemDesktop,
    fixture_window_ids: &[WindowId],
    helper_pid: ProcessId,
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    let config = format!(
        concat!(
            "keys = []\n[windowRules]\n  rules = [\n",
            "    {{ name = \"rules-ignore\", match = {{ bundleId = \"{IGNORE_BUNDLE_ID}\", ",
            "title = \"{IGNORE_TITLE}\" }}, action = {{ ignore = true }} }},\n",
            "  ]\n",
        ),
        IGNORE_BUNDLE_ID = IGNORE_BUNDLE_ID,
        IGNORE_TITLE = IGNORE_TITLE,
    );
    fs::write(root.join("config.toml"), config)
        .map_err(|error| format!("write ignore rule config: {error}"))?;
    let socket = probe_socket_path("rules-ignore");
    let daemon_path = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let mut daemon =
        spawn_rule_probe_daemon(&daemon_path, fixture_window_ids, helper_pid, root, &socket)?;

    let result = run_ignore_phase(desktop, root, &socket);
    let _ = send_probe_rpc(
        &socket,
        r#"{"id":"rules-ignore-quit","method":"quit"}"#,
        RULES_RPC_TIMEOUT,
    );
    let _ = wait_for_child_exit(&mut daemon, Duration::from_secs(8));
    let _ = fs::remove_file(&socket);
    result
}

fn run_ignore_phase(
    desktop: &SystemDesktop,
    root: &Path,
    socket: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    wait_for_live_socket(socket, RULES_START_TIMEOUT)?;
    wait_for_log_stage(
        &root.join("daemon.log"),
        "run_loop_enter",
        RULES_START_TIMEOUT,
    )?;
    wait_for_initial_reconcile(socket)?;

    let window_id = create_helper_window(root, IGNORE_TITLE)?;
    probe_log!("rules_ignore_window={}", window_id.0);
    wait_for_rule_log(root, window_id, "ignore")?;
    probe_log!("rules_ignore_decision=applied window:{}", window_id.0);

    // The ignored window must never become a managed dump row, while the real
    // window stays open on its source Space.
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline {
        let response = send_probe_rpc(
            socket,
            r#"{"id":"rules-ignore-dump","method":"dump"}"#,
            RULES_RPC_TIMEOUT,
        )?;
        let value: serde_json::Value = serde_json::from_str(&response).map_err(|error| {
            ProbeFailure::Failed(format!("parse ignore dump: {error}: {response}"))
        })?;
        let data = value.get("data").unwrap_or(&value);
        if dump_window(data, window_id).is_some() {
            return Err(ProbeFailure::Failed(format!(
                "the ignore rule left window #{} managed in the dump",
                window_id.0
            )));
        }
        thread::sleep(Duration::from_millis(100));
    }
    // The single-window existence fact comes from the WindowServer inventory,
    // not the shared AX snapshot generation.
    let windows = desktop
        .frame_inventory()
        .map_err(|error| ProbeFailure::Failed(format!("window inventory: {error}")))?;
    if !windows.iter().any(|window| window.id == window_id) {
        return Err(ProbeFailure::Failed(
            "the ignored window disappeared instead of staying open".into(),
        ));
    }
    probe_log!("rules_ignore_window_still_open=true");
    Ok(ProbeOutcome::Passed)
}

fn wait_for_rule_log(root: &Path, window_id: WindowId, action: &str) -> Result<(), ProbeFailure> {
    let window_needle = format!("\"window\":\"{}\"", window_id.0);
    let action_needle = format!("\"action\":\"{action}\"");
    let deadline = Instant::now() + RULES_RESULT_TIMEOUT;
    while Instant::now() < deadline {
        if let Ok(log) = fs::read_to_string(root.join("daemon.log")) {
            let applied = log.lines().any(|line| {
                line.contains("window rule decision")
                    && line.contains(&window_needle)
                    && line.contains(&action_needle)
                    && line.contains("\"result\":\"applied\"")
            });
            if applied {
                return Ok(());
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(ProbeFailure::Failed(format!(
        "the daemon never recorded an applied {action} rule decision for window #{}",
        window_id.0
    )))
}

pub(crate) fn probe_window_rules(
    desktop: &SystemDesktop,
    fixture_window_ids: &[WindowId],
    helper_pid: ProcessId,
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    let display = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .ok_or_else(|| ProbeFailure::Failed("no active display reported".into()))?;
    let source_space = display.current_space.ok_or_else(|| {
        ProbeFailure::Failed("the active display reported no current Space".into())
    })?;
    let Some(spaces) = display.spaces.as_ref() else {
        return Ok(ProbeOutcome::Skipped(
            "multi-space: the active display's Space inventory is unreadable".into(),
        ));
    };
    // The first user desktop that is not the current Space, with its 1-based
    // ordinal in this display's own list. The rule's `index` resolves on the
    // window's Owner Display, so this is exactly the target it will name.
    let Some((target_index, target_space)) = spaces
        .iter()
        .enumerate()
        .find(|(_, space)| space.kind == SpaceType::UserDesktop && space.id != source_space)
        .map(|(position, space)| (position + 1, space.id))
    else {
        return Ok(ProbeOutcome::Skipped(format!(
            "multi-space: display {} lists no non-current user Space (source #{})",
            display.id.0, source_space.0
        )));
    };
    probe_log!(
        "rules_target=index:{target_index} space:{} source:{} display:{} spaces:{:?}",
        target_space.0,
        source_space.0,
        display.id.0,
        spaces.iter().map(|space| space.id.0).collect::<Vec<_>>()
    );

    let config = format!(
        concat!(
            "keys = []\n[windowRules]\n  rules = [\n",
            "    {{ name = \"rules-success\", match = {{ title = \"{SUCCESS_TITLE}\" }}, ",
            "action = {{ space = {{ index = {target_index} }}, slot = 1 }} }},\n",
            "    {{ name = \"rules-failure\", match = {{ title = \"{FAILURE_TITLE}\" }}, ",
            "action = {{ space = {{ index = 99 }} }} }},\n",
            "  ]\n",
        ),
        SUCCESS_TITLE = SUCCESS_TITLE,
        FAILURE_TITLE = FAILURE_TITLE,
        target_index = target_index,
    );
    fs::write(root.join("config.toml"), config)
        .map_err(|error| format!("write rule probe config: {error}"))?;

    let socket = probe_socket_path("rules");
    let daemon_path = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let mut daemon =
        spawn_rule_probe_daemon(&daemon_path, fixture_window_ids, helper_pid, root, &socket)?;

    let result = run_rule_phases(
        desktop,
        root,
        &socket,
        source_space,
        target_space,
        target_index,
        helper_pid,
    );

    let _ = send_probe_rpc(
        &socket,
        r#"{"id":"rules-quit","method":"quit"}"#,
        RULES_RPC_TIMEOUT,
    );
    let _ = wait_for_child_exit(&mut daemon, Duration::from_secs(8));
    let _ = fs::remove_file(&socket);
    result
}

#[allow(clippy::too_many_arguments)]
fn run_rule_phases(
    desktop: &SystemDesktop,
    root: &Path,
    socket: &Path,
    source_space: SpaceId,
    target_space: SpaceId,
    target_index: usize,
    _helper_pid: ProcessId,
) -> Result<ProbeOutcome, ProbeFailure> {
    wait_for_live_socket(socket, RULES_START_TIMEOUT)?;
    wait_for_log_stage(
        &root.join("daemon.log"),
        "run_loop_enter",
        RULES_START_TIMEOUT,
    )?;
    wait_for_initial_reconcile(socket)?;

    // Phase 1: a new helper window lands in the target Space at slot 1.
    let success_id = create_helper_window(root, SUCCESS_TITLE)?;
    probe_log!("rules_success_window={}", success_id.0);
    let applied = match wait_for_rule_window(
        socket,
        success_id,
        source_space,
        Some((target_space, target_index)),
        false,
    ) {
        Ok(window) => window,
        Err(error) => {
            log_rule_decisions(root, success_id);
            return Err(error);
        }
    };
    let live_spaces = live_spaces_of(desktop, success_id)?;
    if !live_spaces.contains(&target_space) || live_spaces.contains(&source_space) {
        return Err(ProbeFailure::Failed(format!(
            "rule-moved window #{} reports live Spaces {live_spaces:?}; expected #{} and not #{}",
            success_id.0, target_space.0, source_space.0
        )));
    }
    let active = desktop
        .active_space()
        .map_err(|error| ProbeFailure::Failed(format!("active Space read: {error}")))?;
    if active != Some(source_space) {
        return Err(ProbeFailure::Failed(format!(
            "a follow=false rule move changed the active Space: expected #{}, got {active:?}",
            source_space.0
        )));
    }
    probe_log!(
        "rules_success=applied space:{} slot:{:?} live_spaces:{live_spaces:?} active_space:{}",
        target_space.0,
        applied.get("slot").and_then(|slot| slot.as_u64()),
        source_space.0
    );

    // Phase 2: an out-of-range index fails, and the window stays put.
    let failure_id = create_helper_window(root, FAILURE_TITLE)?;
    probe_log!("rules_failure_window={}", failure_id.0);
    let failed = wait_for_rule_window(socket, failure_id, source_space, None, true)?;
    probe_log!("rules_failed_row={failed}");
    let detail = failed
        .get("rule_detail")
        .and_then(|detail| detail.as_str())
        .unwrap_or_default();
    if !detail.contains("out of range") {
        return Err(ProbeFailure::Failed(format!(
            "failed rule decision did not carry the readable out-of-range reason: {detail:?}"
        )));
    }
    let failure_spaces = live_spaces_of(desktop, failure_id)?;
    if !failure_spaces.contains(&source_space) {
        return Err(ProbeFailure::Failed(format!(
            "a failed rule move took window #{} off its source Space: live {failure_spaces:?}",
            failure_id.0
        )));
    }
    if failure_spaces.contains(&target_space) {
        return Err(ProbeFailure::Failed(format!(
            "a failed rule move still reached the target Space: live {failure_spaces:?}"
        )));
    }
    probe_log!(
        "rules_failure=failed space:{} detail:{detail:?} live_spaces:{failure_spaces:?}",
        source_space.0
    );

    Ok(ProbeOutcome::Passed)
}
