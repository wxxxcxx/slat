use super::common::{
    RULES_RPC_TIMEOUT, RULES_START_TIMEOUT, live_spaces_of, wait_for_initial_reconcile,
    wait_for_rule_window,
};
use super::explain::{
    control_helper_window, helper_live_window, send_rules_explain, wait_for_explain,
    wait_for_helper_minimized, wait_for_live_spaces, wait_for_rule_applied,
};
use crate::restore_probes::{
    probe_socket_path, send_probe_rpc, spawn_rule_probe_daemon, wait_for_child_exit,
    wait_for_live_socket, wait_for_log_stage,
};
use crate::*;
use slat_platform_api::legacy::WindowSpaceMoveOutcome;

// The helper's three default windows already exist before the daemon starts,
// which is exactly what `adoptExisting` needs. Reusing them keeps the managed
// window set the same size as the other rule cases, so the layout does not
// fall into Snapshot Proxy parking.
const ADOPT_VISIBLE_TITLE: &str = "Slat System Probe 1";
const ADOPT_DEFERRED_TITLE: &str = "Slat System Probe 2";
const ADOPT_OFFSPACE_TITLE: &str = "Slat System Probe 3";

/// RM-RULES-005: `adoptExisting = true` adopts the windows that were visible
/// when the daemon started, leaves a window on a non-visible Space alone, and
/// defers a minimized window until the user restores it.
///
/// All three windows exist before the daemon starts. The deferred window is
/// minimized by the fixture before startup, so the daemon cannot wake it: the
/// probe itself restores it afterwards and only then expects the move.
pub(crate) fn probe_window_rule_adopt_existing(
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
    // starts, so Slat sees all three already in place.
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
        concat!(
            "keys = []\n[windowRules]\n  adoptExisting = true\n  rules = [\n",
            "    {{ name = \"adopt-visible\", match = {{ title = \"{ADOPT_VISIBLE_TITLE}\" }}, ",
            "action = {{ space = {{ index = {target_index} }}, slot = 1 }} }},\n",
            "    {{ name = \"adopt-deferred\", match = {{ title = \"{ADOPT_DEFERRED_TITLE}\" }}, ",
            "action = {{ space = {{ index = {target_index} }} }} }},\n",
            "    {{ name = \"adopt-offspace\", match = {{ title = \"{ADOPT_OFFSPACE_TITLE}\" }}, ",
            "action = {{ space = {{ index = {source_index} }} }} }},\n",
            "  ]\n",
        ),
        ADOPT_VISIBLE_TITLE = ADOPT_VISIBLE_TITLE,
        ADOPT_DEFERRED_TITLE = ADOPT_DEFERRED_TITLE,
        ADOPT_OFFSPACE_TITLE = ADOPT_OFFSPACE_TITLE,
        target_index = target_index,
        source_index = source_index,
    );
    fs::write(root.join("config.toml"), config)
        .map_err(|error| format!("write adoptExisting config: {error}"))?;

    let socket = probe_socket_path("rules-adopt");
    let daemon_path = std::env::var_os("SLAT_RUST_DAEMON_PATH")
        .map(PathBuf::from)
        .ok_or_else(|| ProbeFailure::Failed("SLAT_RUST_DAEMON_PATH is not set".into()))?;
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
