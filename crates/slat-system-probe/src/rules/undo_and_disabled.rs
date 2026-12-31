use super::common::{
    RULES_RPC_TIMEOUT, RULES_START_TIMEOUT, create_helper_window, live_spaces_of,
    log_rule_decisions, wait_for_initial_reconcile, wait_for_rule_window,
};
use super::explain::{rule_decision_logged, wait_for_dump_window};
use crate::focus_floating_probes::FrameInventory;
use crate::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_rule_probe_daemon, wait_for_child_exit,
    wait_for_live_socket, wait_for_log_stage,
};
use crate::*;

const UNDO_TITLE: &str = "Slat Rules Probe Undo";
const DISABLED_TITLE_ONE: &str = "Slat Rules Probe Disabled One";
const DISABLED_TITLE_TWO: &str = "Slat Rules Probe Disabled Two";
pub(super) const RULES_UNDO_RPC_TIMEOUT: Duration = Duration::from_secs(30);
pub(super) const RULES_MANAGED_TIMEOUT: Duration = Duration::from_secs(10);

/// The active display's first user Space that is not the current one, with its
/// 1-based ordinal in that display's own list.
fn rule_target_space(
    desktop: &SystemDesktop,
) -> Result<
    (
        SpaceId,
        SpaceId,
        usize,
        slat_platform_api::legacy::DisplayInfo,
    ),
    ProbeFailure,
> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    let display = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
        .cloned()
        .ok_or_else(|| ProbeFailure::Failed("no active display reported".into()))?;
    let source_space = display.current_space.ok_or_else(|| {
        ProbeFailure::Failed("the active display reported no current Space".into())
    })?;
    let Some(spaces) = display.spaces.as_ref() else {
        return Err(ProbeFailure::Failed(
            "the active display's Space inventory is unreadable".into(),
        ));
    };
    let Some((target_index, target_space)) = spaces
        .iter()
        .enumerate()
        .find(|(_, space)| space.kind == SpaceType::UserDesktop && space.id != source_space)
        .map(|(position, space)| (position + 1, space.id))
    else {
        return Err(ProbeFailure::Failed(format!(
            "multi-space: display {} lists no non-current user Space (source #{})",
            display.id.0, source_space.0
        )));
    };
    Ok((source_space, target_space, target_index, display))
}

/// RM-RULES-003: `rules undo` returns a window a rule moved to another Space
/// and clears its Decision.
pub(crate) fn probe_window_rule_undo(
    desktop: &SystemDesktop,
    fixture_window_ids: &[WindowId],
    helper_pid: ProcessId,
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    let (source_space, target_space, target_index, _display) = match rule_target_space(desktop) {
        Ok(target) => target,
        Err(ProbeFailure::Failed(reason)) if reason.starts_with("multi-space:") => {
            return Ok(ProbeOutcome::Skipped(reason));
        }
        Err(error) => return Err(error),
    };
    probe_log!(
        "rules_undo_target=index:{target_index} space:{} source:{}",
        target_space.0,
        source_space.0
    );
    let config = format!(
        concat!(
            "keys = []\n[windowRules]\n  rules = [\n",
            "    {{ name = \"rules-undo\", match = {{ title = \"{UNDO_TITLE}\" }}, ",
            "action = {{ space = {{ index = {target_index} }}, slot = 1 }} }},\n",
            "  ]\n",
        ),
        UNDO_TITLE = UNDO_TITLE,
        target_index = target_index,
    );
    fs::write(root.join("config.toml"), config)
        .map_err(|error| format!("write rules-undo config: {error}"))?;
    let socket = probe_socket_path("rules-undo");
    let daemon_path = std::env::var_os("SLAT_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SLAT_RUST_DAEMON_PATH is not set".into()))?;
    let mut daemon =
        spawn_rule_probe_daemon(&daemon_path, fixture_window_ids, helper_pid, root, &socket)?;

    let result = run_undo_phase(
        desktop,
        root,
        &socket,
        source_space,
        target_space,
        target_index,
    );

    let _ = send_probe_rpc(
        &socket,
        r#"{"id":"rules-undo-quit","method":"quit"}"#,
        RULES_RPC_TIMEOUT,
    );
    let _ = wait_for_child_exit(&mut daemon, Duration::from_secs(8));
    let _ = fs::remove_file(&socket);
    result
}

fn run_undo_phase(
    desktop: &SystemDesktop,
    root: &Path,
    socket: &Path,
    source_space: SpaceId,
    target_space: SpaceId,
    target_index: usize,
) -> Result<ProbeOutcome, ProbeFailure> {
    wait_for_live_socket(socket, RULES_START_TIMEOUT)?;
    wait_for_log_stage(
        &root.join("daemon.log"),
        "run_loop_enter",
        RULES_START_TIMEOUT,
    )?;
    wait_for_initial_reconcile(socket)?;

    let window_id = create_helper_window(root, UNDO_TITLE)?;
    probe_log!("rules_undo_window={}", window_id.0);
    let applied = match wait_for_rule_window(
        socket,
        window_id,
        source_space,
        Some((target_space, target_index)),
        false,
    ) {
        Ok(window) => window,
        Err(error) => {
            log_rule_decisions(root, window_id);
            return Err(error);
        }
    };
    probe_log!(
        "rules_undo_applied space:{} slot:{:?}",
        target_space.0,
        applied.get("slot").and_then(|slot| slot.as_u64())
    );

    let request = format!(
        r#"{{"id":"rules-undo","method":"rulesUndo","params":{{"windowId":"{}"}}}}"#,
        window_id.0
    );
    let response = send_probe_rpc(socket, &request, RULES_UNDO_RPC_TIMEOUT)?;
    let value: serde_json::Value = serde_json::from_str(&response)
        .map_err(|error| ProbeFailure::Failed(format!("parse rulesUndo: {error}: {response}")))?;
    if value.get("success").and_then(|success| success.as_bool()) != Some(true) {
        return Err(ProbeFailure::Failed(format!(
            "rulesUndo failed: {}",
            value
                .get("error")
                .and_then(|error| error.as_str())
                .unwrap_or("unknown error")
        )));
    }
    let data = value.get("data").unwrap_or(&value);
    let outcome = data
        .get("outcome")
        .and_then(|outcome| outcome.as_str())
        .unwrap_or_default();
    let undo_target = data.get("target_space").and_then(|space| space.as_u64());
    let cleared = data
        .get("cleared_decision")
        .and_then(|cleared| cleared.as_bool())
        .unwrap_or(false);
    if outcome != "moved" || undo_target != Some(source_space.0) || !cleared {
        return Err(ProbeFailure::Failed(format!(
            "rulesUndo returned outcome={outcome:?} target={undo_target:?} \
             clearedDecision={cleared}; expected moved to #{}",
            source_space.0
        )));
    }
    probe_log!("rules_undo_report=outcome:{outcome} target:{undo_target:?} cleared:{cleared}");

    let live_spaces = live_spaces_of(desktop, window_id)?;
    if !live_spaces.contains(&source_space) || live_spaces.contains(&target_space) {
        return Err(ProbeFailure::Failed(format!(
            "undo left window #{} with live Spaces {live_spaces:?}; expected #{} and not #{}",
            window_id.0, source_space.0, target_space.0
        )));
    }
    let active = desktop
        .active_space()
        .map_err(|error| ProbeFailure::Failed(format!("active Space read: {error}")))?;
    if active != Some(source_space) {
        return Err(ProbeFailure::Failed(format!(
            "undo changed the active Space: expected #{}, got {active:?}",
            source_space.0
        )));
    }

    // Undo is terminal in the Decision ledger: no rule is attached, the
    // application state is `undone`, and the window is managed in the visible
    // Space again. This is the same state `rules explain` reports.
    let window = wait_for_dump_window(socket, window_id)?;
    let space = window.get("space_id").and_then(|space| space.as_u64());
    let rule = window.get("rule").filter(|value| !value.is_null());
    let application = window
        .get("rule_application")
        .and_then(|value| value.as_str());
    if space != Some(source_space.0) || rule.is_some() || application != Some("undone") {
        return Err(ProbeFailure::Failed(format!(
            "undo left the wrong dump state: space={space:?} rule={rule:?} application={application:?}"
        )));
    }
    probe_log!(
        "rules_undo_cleared=space:{} live_spaces:{live_spaces:?} active:{}",
        source_space.0,
        source_space.0
    );
    Ok(ProbeOutcome::Passed)
}

/// RM-RULES-004: `windowRules.enabled = false` keeps a new window out of the
/// rule pipeline across a daemon restart.
pub(crate) fn probe_window_rule_disabled(
    desktop: &SystemDesktop,
    fixture_window_ids: &[WindowId],
    helper_pid: ProcessId,
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    let config = format!(
        r#"keys = []
[windowRules]
  enabled = false
  rules = [
    {{ name = "rules-disabled-one", match = {{ title = "{DISABLED_TITLE_ONE}" }}, action = {{ ignore = true }} }},
    {{ name = "rules-disabled-two", match = {{ title = "{DISABLED_TITLE_TWO}" }}, action = {{ ignore = true }} }},
  ]
"#
    );
    fs::write(root.join("config.toml"), config)
        .map_err(|error| format!("write rules-disabled config: {error}"))?;
    let daemon_path = std::env::var_os("SLAT_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SLAT_RUST_DAEMON_PATH is not set".into()))?;

    run_disabled_phase(
        desktop,
        &daemon_path,
        fixture_window_ids,
        helper_pid,
        root,
        root,
        "rules-disabled-one",
        DISABLED_TITLE_ONE,
        false,
    )?;

    // A second daemon process reads the same config: the switch is still off
    // after a restart. Keep its log/config in a child directory so both
    // phases have their own readable daemon.log.
    let restart_root = root.join("restart");
    fs::create_dir_all(&restart_root)
        .map_err(|error| format!("create rules-disabled restart dir: {error}"))?;
    fs::copy(root.join("config.toml"), restart_root.join("config.toml"))
        .map_err(|error| format!("copy rules-disabled config: {error}"))?;
    run_disabled_phase(
        desktop,
        &daemon_path,
        fixture_window_ids,
        helper_pid,
        root,
        &restart_root,
        "rules-disabled-two",
        DISABLED_TITLE_TWO,
        true,
    )?;
    Ok(ProbeOutcome::Passed)
}

#[allow(clippy::too_many_arguments)]
fn run_disabled_phase(
    desktop: &SystemDesktop,
    daemon_path: &Path,
    fixture_window_ids: &[WindowId],
    helper_pid: ProcessId,
    trigger_root: &Path,
    runtime_root: &Path,
    socket_name: &str,
    title: &str,
    restart: bool,
) -> Result<(), ProbeFailure> {
    let socket = probe_socket_path(socket_name);
    let mut daemon = spawn_rule_probe_daemon(
        daemon_path,
        fixture_window_ids,
        helper_pid,
        runtime_root,
        &socket,
    )?;
    let phase = if restart {
        "afterRestart"
    } else {
        "firstStart"
    };
    let result = (|| {
        wait_for_live_socket(&socket, RULES_START_TIMEOUT)?;
        wait_for_log_stage(
            &runtime_root.join("daemon.log"),
            "run_loop_enter",
            RULES_START_TIMEOUT,
        )?;
        wait_for_initial_reconcile(&socket)?;
        let window_id = create_helper_window(trigger_root, title)?;
        probe_log!("rules_disabled_window={} phase:{phase}", window_id.0);
        // The window becoming a managed dump row proves the daemon processed
        // it; an ignored window would never appear there.
        let window = wait_for_dump_window(&socket, window_id)?;
        thread::sleep(Duration::from_millis(300));
        if rule_decision_logged(runtime_root, window_id, "ignore") {
            return Err(ProbeFailure::Failed(format!(
                "windowRules.enabled=false still applied the ignore rule to window #{} ({phase})",
                window_id.0
            )));
        }
        let windows = desktop
            .frame_inventory()
            .map_err(|error| ProbeFailure::Failed(format!("window inventory: {error}")))?;
        if !windows.iter().any(|window| window.id == window_id) {
            return Err(ProbeFailure::Failed(format!(
                "window #{} disappeared instead of staying managed ({phase})",
                window_id.0
            )));
        }
        let layer = window
            .get("layer")
            .and_then(|layer| layer.as_str())
            .unwrap_or_default();
        probe_log!(
            "rules_disabled_managed=window:{} phase:{phase} layer:{layer}",
            window_id.0
        );
        Ok(())
    })();
    let _ = send_probe_rpc(
        &socket,
        &format!(r#"{{"id":"{socket_name}-quit","method":"quit"}}"#),
        RULES_RPC_TIMEOUT,
    );
    let _ = wait_for_child_exit(&mut daemon, Duration::from_secs(8));
    let _ = fs::remove_file(&socket);
    result
}
