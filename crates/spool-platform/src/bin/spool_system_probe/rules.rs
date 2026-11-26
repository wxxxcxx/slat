//! RM-RULES-001: a real window rule places a newly created helper window into
//! a target Space and slot, and a rule that cannot resolve its target leaves
//! the window in place with a readable failure.

use super::focus_floating_probes::{FrameInventory, read_live_window_fact};
use super::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_rule_probe_daemon, wait_for_child_exit,
    wait_for_live_socket, wait_for_log_stage,
};
use super::*;
use spool_domain::WindowSpaceMoveOutcome;

const RULES_RPC_TIMEOUT: Duration = Duration::from_secs(5);
const RULES_RESULT_TIMEOUT: Duration = Duration::from_secs(30);
const RULES_START_TIMEOUT: Duration = Duration::from_secs(8);

const SUCCESS_TITLE: &str = "Spool Rules Probe Success";
const FAILURE_TITLE: &str = "Spool Rules Probe Failure";

/// The Space preparation every fixture case needs before it launches.
pub(super) enum ProbeSpacePrep {
    /// The desktop is on the canonical user Space; `original` is where it was.
    Ready { original: SpaceId },
    /// The environment cannot host the case; the runner records BLOCKED.
    Skip(String),
}

/// Put the desktop on a deterministic user Space before the fixture launches.
///
/// `AXWindows` only lists the active Space, and every per-Space AppKit surface
/// binds to whichever Space is frontmost when it first orders in (ADR-0024).
/// A case that creates helper windows therefore has to start from a known user
/// Space, and choosing "whatever Space the user left open" makes the core
/// suite's result depend on that starting Space. The canonical Space is the
/// active display's first user Space in its managed-Space order, so every run
/// begins from the same Space; the original is restored afterwards.
///
/// A display that cannot offer that Space, or a switch that does not read back,
/// is `Skip` — the runner records BLOCKED, never PASS.
pub(super) fn prepare_probe_space(
    desktop: &SystemDesktop,
    require_target: bool,
) -> Result<ProbeSpacePrep, ProbeFailure> {
    let displays = desktop
        .displays()
        .map_err(|error| ProbeFailure::Failed(format!("display enumeration: {error}")))?;
    let Some(display) = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
    else {
        return Ok(ProbeSpacePrep::Skip(
            "space-prep: no active display reported".into(),
        ));
    };
    let Some(spaces) = display.spaces.as_ref() else {
        return Ok(ProbeSpacePrep::Skip(
            "space-prep: the active display's Space inventory is unreadable".into(),
        ));
    };
    let Some(original) = display.current_space else {
        return Ok(ProbeSpacePrep::Skip(
            "space-prep: the active display reported no current Space".into(),
        ));
    };
    let required = if require_target { 2 } else { 1 };
    let prepared = match canonical_user_space(spaces, required) {
        Ok(prepared) => prepared,
        Err(reason) => {
            return Ok(ProbeSpacePrep::Skip(format!(
                "space-prep: display {} {reason}",
                display.id.0
            )));
        }
    };
    if original == prepared {
        emit_probe_event(&format!(
            "{{\"event\":\"space_preparation\",\"status\":\"PASS\",\"original\":{},\"prepared\":{},\"switched\":false}}",
            original.0, prepared.0
        ));
        probe_log!(
            "space_prepared=already space:{} user_spaces:{:?}",
            prepared.0,
            user_space_ids(spaces)
        );
        return Ok(ProbeSpacePrep::Ready { original });
    }
    let outcome = desktop.switch_space(
        prepared,
        &display.id,
        spool_domain::SpaceSwitchAnimation::System,
        spool_domain::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
    );
    pump_main_loop(Duration::from_millis(700));
    let landed = desktop.current_space(&display.id).ok().flatten() == Some(prepared)
        && desktop.active_space().ok().flatten() == Some(prepared);
    if !landed {
        // A switch can land on the display without becoming the active Space.
        // Put the user back before reporting BLOCKED instead of leaving the
        // desktop on a Space the case never ran from.
        restore_probe_space(desktop, original);
        return Ok(ProbeSpacePrep::Skip(format!(
            "space-prep: could not switch from Space #{} to canonical user Space #{} (switch {outcome:?})",
            original.0, prepared.0
        )));
    }
    emit_probe_event(&format!(
        "{{\"event\":\"space_preparation\",\"status\":\"PASS\",\"original\":{},\"prepared\":{},\"switched\":true}}",
        original.0, prepared.0
    ));
    probe_log!(
        "space_prepared=switched original:{} prepared:{} outcome:{outcome:?}",
        original.0,
        prepared.0
    );
    Ok(ProbeSpacePrep::Ready { original })
}

/// The user Spaces a display manages, in the display's own managed-Space order.
pub(super) fn user_space_ids(spaces: &[spool_domain::SpaceInfo]) -> Vec<SpaceId> {
    spaces
        .iter()
        .filter(|space| space.kind == SpaceType::UserDesktop)
        .map(|space| space.id)
        .collect()
}

/// The canonical fixture Space: the first user Space in managed-Space order.
///
/// The order is the display's, not a sorted id list, so the choice is the same
/// on every run without assuming low Space ids are user desktops.
pub(super) fn canonical_user_space(
    spaces: &[spool_domain::SpaceInfo],
    required: usize,
) -> Result<SpaceId, String> {
    let user_spaces = user_space_ids(spaces);
    if user_spaces.len() < required {
        return Err(format!(
            "lists {} user Space(s); {required} required",
            user_spaces.len()
        ));
    }
    Ok(user_spaces[0])
}

/// Best-effort return to the Space the user was on before the case.
pub(super) fn restore_probe_space(desktop: &SystemDesktop, original: SpaceId) {
    let Ok(displays) = desktop.displays() else {
        return;
    };
    let Some(display) = displays
        .iter()
        .find(|display| display.is_active)
        .or_else(|| displays.first())
    else {
        return;
    };
    if display.current_space == Some(original) {
        return;
    }
    let outcome = desktop.switch_space(
        original,
        &display.id,
        spool_domain::SpaceSwitchAnimation::System,
        spool_domain::SPACE_SWITCH_STRETCH_DURATION_DEFAULT_MS,
    );
    pump_main_loop(Duration::from_millis(700));
    probe_log!(
        "space_restored=space:{} outcome:{outcome:?} observed:{:?}",
        original.0,
        desktop.current_space(&display.id).ok().flatten()
    );
}

const IGNORE_TITLE: &str = "Spool Rules Probe Ignore";
const IGNORE_BUNDLE_ID: &str = "com.example.spool.system.probe";

/// RM-RULES-002: an `ignore` rule keeps a real helper window unmanaged, and
/// matching it by per-pid `bundleId` proves the real bundle-id read.
pub(super) fn probe_window_rule_ignore(
    desktop: &SystemDesktop,
    fixture_window_ids: &[WindowId],
    helper_pid: ProcessId,
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    let config = format!(
        r#"keys = {{}}
windowRules = {{
  rules = {{
    {{ name = "rules-ignore", match = {{ bundleId = "{IGNORE_BUNDLE_ID}", title = "{IGNORE_TITLE}" }}, action = {{ ignore = true }} }},
  }},
}}
"#
    );
    fs::write(root.join("init.lua"), config)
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

pub(super) fn probe_window_rules(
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
        r#"keys = {{}}
windowRules = {{
  rules = {{
    {{ name = "rules-success", match = {{ title = "{SUCCESS_TITLE}" }}, action = {{ space = {{ index = {target_index} }}, slot = 1 }} }},
    {{ name = "rules-failure", match = {{ title = "{FAILURE_TITLE}" }}, action = {{ space = {{ index = 99 }} }} }},
  }},
}}
"#
    );
    fs::write(root.join("init.lua"), config)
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

fn wait_for_initial_reconcile(socket: &Path) -> Result<(), ProbeFailure> {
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
fn create_helper_window(root: &Path, title: &str) -> Result<WindowId, ProbeFailure> {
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

fn live_spaces_of(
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
fn wait_for_rule_window(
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

fn dump_rule_fields(data: &serde_json::Value) -> Vec<(u64, Option<String>, Option<String>)> {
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

fn log_rule_decisions(root: &Path, window_id: WindowId) {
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

fn dump_space_ids(data: &serde_json::Value) -> Vec<u64> {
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

fn dump_window_ids(data: &serde_json::Value) -> Vec<u64> {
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

fn dump_window(data: &serde_json::Value, window_id: WindowId) -> Option<&serde_json::Value> {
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

const UNDO_TITLE: &str = "Spool Rules Probe Undo";
const DISABLED_TITLE_ONE: &str = "Spool Rules Probe Disabled One";
const DISABLED_TITLE_TWO: &str = "Spool Rules Probe Disabled Two";
const RULES_UNDO_RPC_TIMEOUT: Duration = Duration::from_secs(30);
const RULES_MANAGED_TIMEOUT: Duration = Duration::from_secs(10);

/// The active display's first user Space that is not the current one, with its
/// 1-based ordinal in that display's own list.
fn rule_target_space(
    desktop: &SystemDesktop,
) -> Result<(SpaceId, SpaceId, usize, spool_domain::DisplayInfo), ProbeFailure> {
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
pub(super) fn probe_window_rule_undo(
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
        r#"keys = {{}}
windowRules = {{
  rules = {{
    {{ name = "rules-undo", match = {{ title = "{UNDO_TITLE}" }}, action = {{ space = {{ index = {target_index} }}, slot = 1 }} }},
  }},
}}
"#
    );
    fs::write(root.join("init.lua"), config)
        .map_err(|error| format!("write rules-undo config: {error}"))?;
    let socket = probe_socket_path("rules-undo");
    let daemon_path = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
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
            "rulesUndo returned outcome={outcome:?} target={undo_target:?} clearedDecision={cleared}; expected moved to #{}",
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

// The helper's three default windows already exist before the daemon starts,
// which is exactly what `adoptExisting` needs. Reusing them keeps the managed
// window set the same size as the other rule cases, so the layout does not
// fall into Snapshot Proxy parking.
const ADOPT_VISIBLE_TITLE: &str = "Spool System Probe 1";
const ADOPT_DEFERRED_TITLE: &str = "Spool System Probe 2";
const ADOPT_OFFSPACE_TITLE: &str = "Spool System Probe 3";

/// RM-RULES-005: `adoptExisting = true` adopts the windows that were visible
/// when the daemon started, leaves a window on a non-visible Space alone, and
/// defers a minimized window until the user restores it.
///
/// All three windows exist before the daemon starts. The deferred window is
/// minimized by the fixture before startup, so the daemon cannot wake it: the
/// probe itself restores it afterwards and only then expects the move.
pub(super) fn probe_window_rule_adopt_existing(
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
    let Some(source_index) = spaces
        .iter()
        .position(|space| space.id == source_space)
        .map(|position| position + 1)
    else {
        return Ok(ProbeOutcome::Skipped(format!(
            "multi-space: display {} does not list its current Space #{}",
            display.id.0, source_space.0
        )));
    };
    probe_log!(
        "rules_adopt_target=index:{target_index} space:{} source:{} source_index:{source_index} display:{}",
        target_space.0,
        source_space.0,
        display.id.0
    );

    // The helper's existing windows are the startup windows this case needs.
    // The fixture minimizes one and the probe moves another before the daemon
    // starts, so Spool sees all three already in place.
    let Some((&visible, rest)) = fixture_window_ids.split_first() else {
        return Ok(ProbeOutcome::Skipped(
            "the fixture reported no helper windows".into(),
        ));
    };
    let Some((&deferred, rest)) = rest.split_first() else {
        return Ok(ProbeOutcome::Skipped(
            "the fixture reported fewer than three helper windows".into(),
        ));
    };
    let Some(&offspace) = rest.first() else {
        return Ok(ProbeOutcome::Skipped(
            "the fixture reported fewer than three helper windows".into(),
        ));
    };
    control_helper_window(root, &format!("minimize {}", deferred.0))?;
    wait_for_helper_minimized(desktop, deferred, true)?;
    let move_outcome = desktop.move_windows_to_space(&[offspace], target_space);
    if !matches!(
        move_outcome,
        WindowSpaceMoveOutcome::Dispatched | WindowSpaceMoveOutcome::Indeterminate
    ) {
        return Err(ProbeFailure::Failed(format!(
            "could not move the off-Space fixture window #{} to Space #{}: {move_outcome:?}",
            offspace.0, target_space.0
        )));
    }
    wait_for_live_spaces(desktop, offspace, &[target_space])?;
    probe_log!(
        "rules_adopt_windows=visible:{} deferred:{} offspace:{} minimized:true",
        visible.0,
        deferred.0,
        offspace.0
    );

    let config = format!(
        r#"keys = {{}}
windowRules = {{
  adoptExisting = true,
  rules = {{
    {{ name = "adopt-visible", match = {{ title = "{ADOPT_VISIBLE_TITLE}" }}, action = {{ space = {{ index = {target_index} }}, slot = 1 }} }},
    {{ name = "adopt-deferred", match = {{ title = "{ADOPT_DEFERRED_TITLE}" }}, action = {{ space = {{ index = {target_index} }} }} }},
    {{ name = "adopt-offspace", match = {{ title = "{ADOPT_OFFSPACE_TITLE}" }}, action = {{ space = {{ index = {source_index} }} }} }},
  }},
}}
"#
    );
    fs::write(root.join("init.lua"), config)
        .map_err(|error| format!("write adoptExisting config: {error}"))?;

    let socket = probe_socket_path("rules-adopt");
    let daemon_path = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;
    let mut daemon =
        spawn_rule_probe_daemon(&daemon_path, fixture_window_ids, helper_pid, root, &socket)?;

    let result = run_adopt_existing_phases(
        desktop,
        root,
        &socket,
        source_space,
        target_space,
        visible,
        deferred,
        offspace,
    );

    let _ = send_probe_rpc(
        &socket,
        r#"{"id":"rules-adopt-quit","method":"quit"}"#,
        RULES_RPC_TIMEOUT,
    );
    let _ = wait_for_child_exit(&mut daemon, Duration::from_secs(8));
    let _ = fs::remove_file(&socket);
    result
}

#[allow(clippy::too_many_arguments)]
fn run_adopt_existing_phases(
    desktop: &SystemDesktop,
    root: &Path,
    socket: &Path,
    source_space: SpaceId,
    target_space: SpaceId,
    visible: WindowId,
    deferred: WindowId,
    offspace: WindowId,
) -> Result<ProbeOutcome, ProbeFailure> {
    wait_for_live_socket(socket, RULES_START_TIMEOUT)?;
    wait_for_log_stage(
        &root.join("daemon.log"),
        "run_loop_enter",
        RULES_START_TIMEOUT,
    )?;
    wait_for_initial_reconcile(socket)?;

    // 1. A visible startup window is adopted exactly like a new window.
    let row = wait_for_rule_window(
        socket,
        visible,
        source_space,
        Some((target_space, 0)),
        false,
    )?;
    if row.get("rule_source").and_then(|value| value.as_str()) != Some("startup") {
        return Err(ProbeFailure::Failed(format!(
            "the adopted window #{} is not labelled ruleSource=startup: {row}",
            visible.0
        )));
    }
    let spaces = live_spaces_of(desktop, visible)?;
    if spaces != vec![target_space] {
        return Err(ProbeFailure::Failed(format!(
            "window #{} live Spaces are {spaces:?}, expected only Space #{}",
            visible.0, target_space.0
        )));
    }
    probe_log!(
        "rules_adopt_visible=applied window:{} source:startup space:{}",
        visible.0,
        target_space.0
    );

    // 2. A window that existed on a non-visible Space is not adopted, and a
    // later visit does not retroactively adopt it.
    let report = wait_for_explain(socket, offspace, "notAdopted")?;
    check_offspace_report(&report, offspace)?;
    let spaces = live_spaces_of(desktop, offspace)?;
    if spaces != vec![target_space] {
        return Err(ProbeFailure::Failed(format!(
            "off-Space window #{} live Spaces are {spaces:?}, expected Space #{} untouched",
            offspace.0, target_space.0
        )));
    }
    thread::sleep(Duration::from_millis(500));
    let again = send_rules_explain(socket, offspace)?;
    check_offspace_report(&again, offspace)?;
    let spaces_again = live_spaces_of(desktop, offspace)?;
    if spaces_again != spaces {
        return Err(ProbeFailure::Failed(format!(
            "off-Space window #{} moved after startup: {spaces:?} -> {spaces_again:?}",
            offspace.0
        )));
    }
    probe_log!(
        "rules_adopt_offspace=notAdopted window:{} source:startup spaces:{:?}",
        offspace.0,
        spaces
    );

    // 3. The minimized startup window is deferred, not woken. The probe
    // restores it; only then does the move dispatch and land.
    let report = wait_for_explain(socket, deferred, "deferred")?;
    let application = report
        .pointer("/decision/application")
        .and_then(|value| value.as_str());
    if application != Some("deferred") {
        return Err(ProbeFailure::Failed(format!(
            "minimized window #{} reported {application:?}, expected deferred: {report}",
            deferred.0
        )));
    }
    if report.get("source").and_then(|value| value.as_str()) != Some("startup") {
        return Err(ProbeFailure::Failed(format!(
            "minimized window #{} is not labelled source=startup: {report}",
            deferred.0
        )));
    }
    if report
        .pointer("/decision/detail")
        .and_then(|value| value.as_str())
        .is_none_or(|detail| !detail.contains("not writable"))
    {
        return Err(ProbeFailure::Failed(format!(
            "minimized window #{} has no readable not-writable detail: {report}",
            deferred.0
        )));
    }
    let live = helper_live_window(desktop, deferred)?;
    if !live.is_some_and(|live| live.is_minimized) {
        return Err(ProbeFailure::Failed(format!(
            "the daemon woke the minimized window #{} instead of deferring",
            deferred.0
        )));
    }
    probe_log!(
        "rules_adopt_deferred=deferred window:{} minimized:true",
        deferred.0
    );

    control_helper_window(root, &format!("restore {}", deferred.0))?;
    // The restored window may already have moved to a non-visible Space by the
    // time the rule applies, where AXWindows no longer lists it. The applied
    // decision plus live membership is the proof that it became writable;
    // do not turn a post-move AX gap into a failure.
    let row = wait_for_rule_applied(socket, deferred, target_space)?;
    if row.get("rule_source").and_then(|value| value.as_str()) != Some("startup") {
        return Err(ProbeFailure::Failed(format!(
            "the restored window #{} is not labelled ruleSource=startup: {row}",
            deferred.0
        )));
    }
    let spaces = live_spaces_of(desktop, deferred)?;
    if spaces != vec![target_space] {
        return Err(ProbeFailure::Failed(format!(
            "restored window #{} live Spaces are {spaces:?}, expected only Space #{}",
            deferred.0, target_space.0
        )));
    }
    probe_log!(
        "rules_adopt_deferred_applied=applied window:{} source:startup space:{}",
        deferred.0,
        target_space.0
    );
    Ok(ProbeOutcome::Passed)
}

fn check_offspace_report(
    report: &serde_json::Value,
    window_id: WindowId,
) -> Result<(), ProbeFailure> {
    let application = report
        .pointer("/decision/application")
        .and_then(|value| value.as_str());
    let rule = report.pointer("/decision/rule");
    let source = report.get("source").and_then(|value| value.as_str());
    let notes = report
        .get("notes")
        .and_then(|value| value.as_array())
        .map(|notes| {
            notes
                .iter()
                .filter_map(|note| note.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    if application != Some("notAdopted") || rule.is_some_and(|rule| !rule.is_null()) {
        return Err(ProbeFailure::Failed(format!(
            "off-Space window #{} was adopted: {report}",
            window_id.0
        )));
    }
    if source != Some("startup") {
        return Err(ProbeFailure::Failed(format!(
            "off-Space window #{} is not labelled source=startup: {report}",
            window_id.0
        )));
    }
    if !notes.contains("ADR-0034") {
        return Err(ProbeFailure::Failed(format!(
            "off-Space window #{} has no readable ADR-0034 reason: {report}",
            window_id.0
        )));
    }
    Ok(())
}

/// Write one request for the rule fixture and wait until it consumed it.
fn control_helper_window(root: &Path, request: &str) -> Result<(), ProbeFailure> {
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
fn helper_live_window(
    desktop: &SystemDesktop,
    window_id: WindowId,
) -> Result<Option<spool_domain::LiveWindow>, ProbeFailure> {
    let fact = read_live_window_fact(desktop, window_id)
        .map_err(|error| ProbeFailure::Failed(format!("window #{} facts: {error}", window_id.0)))?;
    Ok(fact.facts().cloned())
}

fn wait_for_helper_minimized(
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

fn wait_for_live_spaces(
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

fn send_rules_explain(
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

fn wait_for_explain(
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

fn wait_for_rule_applied(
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
pub(super) fn probe_window_rule_disabled(
    desktop: &SystemDesktop,
    fixture_window_ids: &[WindowId],
    helper_pid: ProcessId,
    root: &Path,
) -> Result<ProbeOutcome, ProbeFailure> {
    let config = format!(
        r#"keys = {{}}
windowRules = {{
  enabled = false,
  rules = {{
    {{ name = "rules-disabled-one", match = {{ title = "{DISABLED_TITLE_ONE}" }}, action = {{ ignore = true }} }},
    {{ name = "rules-disabled-two", match = {{ title = "{DISABLED_TITLE_TWO}" }}, action = {{ ignore = true }} }},
  }},
}}
"#
    );
    fs::write(root.join("init.lua"), config)
        .map_err(|error| format!("write rules-disabled config: {error}"))?;
    let daemon_path = std::env::var_os("SPOOL_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SPOOL_RUST_DAEMON_PATH is not set".into()))?;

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
    fs::copy(root.join("init.lua"), restart_root.join("init.lua"))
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

fn wait_for_dump_window(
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

fn rule_decision_logged(root: &Path, window_id: WindowId, action: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::{canonical_user_space, user_space_ids};
    use spool_domain::{SpaceId, SpaceInfo, SpaceType};

    fn space(id: u64, kind: SpaceType) -> SpaceInfo {
        SpaceInfo {
            id: SpaceId(id),
            kind,
        }
    }

    #[test]
    fn user_spaces_keep_managed_order_and_skip_fullscreen_spaces() {
        let spaces = [
            space(6627, SpaceType::FullscreenApp),
            space(3987, SpaceType::UserDesktop),
            space(1, SpaceType::UserDesktop),
        ];
        assert_eq!(user_space_ids(&spaces), vec![SpaceId(3987), SpaceId(1)]);
    }

    /// The canonical Space is the first user Space in the display's own order,
    /// not the lowest id: otherwise a Space-installation order change would
    /// silently move the fixture to a different desktop.
    #[test]
    fn the_canonical_space_is_the_first_user_space_not_the_lowest_id() {
        let spaces = [
            space(3987, SpaceType::UserDesktop),
            space(1, SpaceType::UserDesktop),
        ];
        assert_eq!(canonical_user_space(&spaces, 1), Ok(SpaceId(3987)));
    }

    #[test]
    fn the_canonical_space_requires_enough_user_spaces() {
        let spaces = [
            space(1, SpaceType::UserDesktop),
            space(2, SpaceType::FullscreenApp),
        ];
        assert_eq!(canonical_user_space(&spaces, 1), Ok(SpaceId(1)));
        let reason = canonical_user_space(&spaces, 2).unwrap_err();
        assert!(reason.contains("1 user Space(s); 2 required"), "{reason}");
    }

    #[test]
    fn the_canonical_space_needs_at_least_one_user_space() {
        let spaces = [space(2, SpaceType::FullscreenApp)];
        let reason = canonical_user_space(&spaces, 1).unwrap_err();
        assert!(reason.contains("0 user Space(s)"), "{reason}");
    }
}
